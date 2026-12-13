//! Minecraft: NBT in all its wrappers (gzip, zlib, raw; Java's big-endian
//! and Bedrock's little-endian), region files, world and pack archives,
//! Note Block Studio songs.

use super::Cur;
use crate::game::{Src, be, get, le, picture};
use crate::schema::{Body, Doc, Node, Peek, ROW_CAP, utc};
use crate::sig::Hit;
use crate::util;
use std::collections::HashMap;
use std::io::Read;

/// One NBT value. An array stays where it is in the file: its kind
/// (7 bytes, 11 ints, 12 longs), offset and count.
#[derive(Debug, PartialEq)]
pub(super) enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Str(String),
    Array(u8, usize, usize),
    /// Element kind, the length the file says, the elements kept.
    List(u8, usize, Vec<Tag>),
    Compound(Vec<(String, Tag)>),
}

impl Tag {
    fn get(&self, key: &str) -> Option<&Tag> {
        match self {
            Tag::Compound(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn path(&self, keys: &[&str]) -> Option<&Tag> {
        keys.iter().try_fold(self, |t, k| t.get(k))
    }

    fn str(&self) -> Option<&str> {
        match self {
            Tag::Str(s) => Some(s),
            _ => None,
        }
    }

    fn int(&self) -> Option<i64> {
        match self {
            Tag::Byte(v) => Some(i64::from(*v)),
            Tag::Short(v) => Some(i64::from(*v)),
            Tag::Int(v) => Some(i64::from(*v)),
            Tag::Long(v) => Some(*v),
            _ => None,
        }
    }

    fn list(&self) -> &[Tag] {
        match self {
            Tag::List(_, _, items) => items,
            _ => &[],
        }
    }
}

/// The most values one parse keeps, and the deepest it nests (the game
/// itself stops at 512; a view needs far less).
const VALUE_CAP: usize = 1_000_000;
const DEPTH_CAP: usize = 128;
/// The elements kept of a list of plain numbers; the rest are skipped
/// by their size.
const NUMBERS_KEPT: usize = 64;

/// One NBT document as it was parsed.
pub(super) struct Nbt {
    pub name: String,
    pub root: Tag,
    /// The data ended early, or the parse stopped at a cap.
    pub cut: bool,
    /// The bytes are not NBT: an unknown tag, a list of nothing.
    pub bad: bool,
    /// Where the root's value ended.
    pub end: usize,
    pub little: bool,
    /// Bedrock's network form: little-endian, with lengths, ints and
    /// longs as variable-length integers.
    pub net: bool,
}

struct Parser<'a> {
    b: &'a [u8],
    at: usize,
    little: bool,
    net: bool,
    left: usize,
    cut: bool,
    bad: bool,
}

impl Parser<'_> {
    fn stopped(&self) -> bool {
        self.cut || self.bad
    }

    fn num(&mut self, n: usize) -> Option<u64> {
        if self.stopped() {
            return None;
        }
        let v = if self.little { le(self.b, self.at, n) } else { be(self.b, self.at, n) };
        match v {
            Some(_) => self.at += n,
            None => self.cut = true,
        }
        v
    }

    /// A variable-length integer: seven bits a byte, the low ones first.
    fn varint(&mut self) -> Option<u64> {
        if self.stopped() {
            return None;
        }
        let mut v = 0u64;
        for i in 0..10 {
            let Some(c) = self.b.get(self.at) else {
                self.cut = true;
                return None;
            };
            self.at += 1;
            v |= u64::from(c & 0x7f) << (7 * i);
            if c & 0x80 == 0 {
                return Some(v);
            }
        }
        self.bad = true;
        None
    }

    /// A signed number of `n` bytes, or the network form's zigzag
    /// variable-length one.
    fn int(&mut self, n: usize) -> Option<i64> {
        if self.net {
            return self.varint().map(|v| (v >> 1) as i64 ^ -((v & 1) as i64));
        }
        self.num(n).map(|v| if n == 4 { i64::from(v as u32 as i32) } else { v as i64 })
    }

    /// A length: a signed 32-bit count, a negative one read as none.
    fn len(&mut self) -> Option<usize> {
        self.int(4).map(|v| i32::try_from(v).ok().and_then(|v| usize::try_from(v).ok()).unwrap_or(0))
    }

    fn string(&mut self) -> Option<String> {
        let n = if self.net { self.varint()?.min(u64::from(u32::MAX)) } else { self.num(2)? } as usize;
        let Some(s) = get(self.b, self.at, n) else {
            self.cut = true;
            return None;
        };
        self.at += n;
        Some(mutf8(s))
    }

    /// `n` elements of `size` bytes, skipped: where they began.
    fn skip(&mut self, n: usize, size: usize) -> Option<usize> {
        let at = self.at;
        match n.checked_mul(size).and_then(|bytes| at.checked_add(bytes)).filter(|end| *end <= self.b.len()) {
            Some(end) => {
                self.at = end;
                Some(at)
            }
            None => {
                self.cut = true;
                None
            }
        }
    }

    fn value(&mut self, kind: u8, depth: usize) -> Option<Tag> {
        if self.left == 0 || depth > DEPTH_CAP {
            self.cut = true;
            return None;
        }
        self.left -= 1;
        Some(match kind {
            1 => Tag::Byte(self.num(1)? as i8),
            2 => Tag::Short(self.num(2)? as i16),
            3 => Tag::Int(self.int(4)? as i32),
            4 => Tag::Long(self.int(8)?),
            5 => Tag::Float(f32::from_bits(self.num(4)? as u32)),
            6 => Tag::Double(f64::from_bits(self.num(8)?)),
            11 | 12 if self.net => {
                // No fixed size to skip by: the numbers are walked, the
                // first of them kept, as a list of them.
                let (n, of) = (self.len()?, if kind == 11 { 3 } else { 4 });
                let mut items = Vec::new();
                for i in 0..n {
                    let Some(v) = self.int(8) else { break };
                    if i < NUMBERS_KEPT {
                        items.push(if of == 3 { Tag::Int(v as i32) } else { Tag::Long(v) });
                    }
                }
                Tag::List(of, n, items)
            }
            7 | 11 | 12 => {
                let n = self.len()?;
                Tag::Array(kind, self.skip(n, [1, 4, 8][usize::from(kind == 11) + 2 * usize::from(kind == 12)])?, n)
            }
            8 => Tag::Str(self.string()?),
            9 => {
                let of = self.num(1)? as u8;
                let n = self.len()?;
                if of > 12 || (of == 0 && n > 0) {
                    self.bad = true;
                    return None;
                }
                let mut items = Vec::new();
                let size = [0, 1, 2, 4, 8, 4, 8].get(usize::from(of)).copied().unwrap_or(0);
                let walked = self.net && matches!(of, 3 | 4);
                for i in 0..n {
                    if walked && i >= NUMBERS_KEPT {
                        if self.int(8).is_none() {
                            break;
                        }
                        continue;
                    }
                    if size > 0 && i == NUMBERS_KEPT {
                        self.skip(n - i, size);
                        break;
                    }
                    let Some(v) = self.value(of, depth + 1) else { break };
                    items.push(v);
                }
                Tag::List(of, n, items)
            }
            10 => {
                let mut items = Vec::new();
                while let Some(k) = self.num(1) {
                    if k == 0 {
                        break;
                    }
                    if k > 12 {
                        self.bad = true;
                        break;
                    }
                    let Some(name) = self.string() else { break };
                    let Some(v) = self.value(k as u8, depth + 1) else { break };
                    items.push((name, v));
                }
                Tag::Compound(items)
            }
            _ => {
                self.bad = true;
                return None;
            }
        })
    }
}

/// Java's "modified UTF-8" (a NUL as two bytes, a character past the
/// basic plane as two surrogates of three bytes each) as text; Bedrock's
/// plain UTF-8 passes as it is.
fn mutf8(b: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_string();
    }
    let (mut units, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let c = u16::from(b[i]);
        let next = |k: usize| b.get(i + k).map(|t| u16::from(*t) & 0x3f);
        let (unit, used) = match (c, next(1), next(2)) {
            (0xc0..=0xdf, Some(t), _) => ((c & 0x1f) << 6 | t, 2),
            (0xe0..=0xef, Some(t), Some(u)) => ((c & 0x0f) << 12 | t << 6 | u, 3),
            (0..=0x7f, ..) => (c, 1),
            _ => (0xfffd, 1),
        };
        units.push(unit);
        i += used;
    }
    String::from_utf16_lossy(&units)
}

/// The NBT document at `at` of `b`, at most `cap` values of it.
pub(super) fn parse(b: &[u8], at: usize, little: bool, cap: usize) -> Nbt {
    parse_as(b, at, little, false, cap)
}

fn parse_as(b: &[u8], at: usize, little: bool, net: bool, cap: usize) -> Nbt {
    let mut p = Parser { b, at, little, net, left: cap, cut: false, bad: false };
    let kind = p.num(1).unwrap_or(0) as u8;
    // A document is a compound (Bedrock also writes a bare list).
    p.bad |= !p.cut && kind != 10 && kind != 9;
    let name = p.string().unwrap_or_default();
    let root = p.value(kind, 0).unwrap_or(Tag::Compound(Vec::new()));
    Nbt { name, root, cut: p.cut, bad: p.bad, end: p.at, little, net }
}

/// A stream decoded as far as it goes (at most `cap` bytes), and whether
/// it ended as a stream should.
fn expand_some<R: Read>(r: R, cap: u64) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let ok = r.take(cap + 1).read_to_end(&mut out).is_ok() && out.len() as u64 <= cap;
    out.truncate(cap as usize);
    (out, ok)
}

fn is_zlib(b: &[u8]) -> bool {
    matches!(b, [0x78, f, ..] if (0x7800 + u32::from(*f)) % 31 == 0)
}

/// Whether a parse reads as a real document: no broken tag, a compound
/// with a named entry or a list with an element (or a whole one of
/// nothing).
fn sane(n: &Nbt, total: usize) -> bool {
    let filled = match &n.root {
        Tag::Compound(items) => !items.is_empty() || (!n.cut && n.end == total),
        Tag::List(_, _, items) => !items.is_empty(),
        _ => false,
    };
    !n.bad && filled && n.name.len() <= 64 && n.name.chars().all(|c| !c.is_control())
}

/// Raw NBT in `b`, however it is laid: Java's big-endian, Bedrock's
/// little-endian behind its 8-byte header (a version and the length of
/// what follows) or bare, or Bedrock's network form. The Bedrock
/// header's version, when it is there. Documents written one after
/// another are read as a list of them.
fn raw(b: &[u8], cap: usize) -> Option<(Nbt, Option<u64>)> {
    let (mut first, storage) = raw_one(b, cap)?;
    let follows = |n: &Nbt| !n.cut && !n.bad && storage.is_none() && b.get(n.end) == Some(&10);
    if !follows(&first) {
        return Some((first, storage));
    }
    let (little, net) = (first.little, first.net);
    let (mut docs, mut left, mut end, mut cut) = (Vec::new(), cap, first.end, false);
    let count = |t: &Tag| -> usize {
        fn values(t: &Tag) -> usize {
            1 + match t {
                Tag::Compound(items) => items.iter().map(|(_, v)| values(v)).sum(),
                Tag::List(_, _, items) => items.iter().map(values).sum(),
                _ => 0,
            }
        }
        values(t)
    };
    left = left.saturating_sub(count(&first.root));
    docs.push(std::mem::replace(&mut first.root, Tag::Compound(Vec::new())));
    while b.get(end) == Some(&10) && left > 0 {
        let next = parse_as(b, end, little, net, left);
        if next.bad || (next.cut && docs.len() < 2) {
            // What follows is no document: the first stands alone.
            cut = true;
            break;
        }
        left = left.saturating_sub(count(&next.root));
        (end, cut) = (next.end, next.cut);
        docs.push(next.root);
        if cut {
            break;
        }
    }
    let n = docs.len();
    Some((Nbt { root: Tag::List(10, n, docs), cut: cut || end < b.len(), end, ..first }, storage))
}

fn raw_one(b: &[u8], cap: usize) -> Option<(Nbt, Option<u64>)> {
    let big = parse(b, 0, false, cap);
    if sane(&big, b.len()) && !(big.cut && cap == VALUE_CAP && big.end < b.len()) {
        return Some((big, None));
    }
    if b.len() >= 12 && le(b, 4, 4).is_some_and(|n| n as usize <= b.len() - 8 && n > 0) {
        let n = parse(b, 8, true, cap);
        if sane(&n, b.len()) {
            return Some((n, le(b, 0, 4)));
        }
    }
    let n = parse(b, 0, true, cap);
    if sane(&n, b.len()) {
        return Some((n, None));
    }
    let n = parse_as(b, 0, true, true, cap);
    if sane(&n, b.len()) && !n.cut {
        return Some((n, None));
    }
    sane(&big, b.len()).then_some((big, None))
}

/// Which kind of Minecraft file a document is, by what it holds.
fn kind(n: &Nbt) -> &'static str {
    let r = &n.root;
    let has = |k: &str| r.get(k).is_some();
    if r.path(&["Data", "LevelName"]).is_some() || has("LevelName") {
        "mc-level"
    } else if matches!(r.get("servers"), Some(Tag::List(..))) {
        "mc-servers"
    } else if has("Regions") && (has("Metadata") || has("MinecraftDataVersion")) {
        "mc-litematic"
    } else if n.name == "Schematic" || has("Schematic") || (has("Width") && has("Height") && has("Length")) {
        "mc-schematic"
    } else if has("Inventory") && has("Pos") {
        "mc-player"
    } else {
        "nbt"
    }
}

/// The same question for detection, over a document's first bytes
/// (decoded, big-endian): the names a kind's entries carry.
fn kind_of_prefix(b: &[u8]) -> &'static str {
    let has = |needle: &[u8]| b.windows(needle.len()).any(|w| w == needle);
    if has(b"\x08\x00\x09LevelName") {
        "mc-level"
    } else if has(b"\x09\x00\x07servers") {
        "mc-servers"
    } else if has(b"\x00\x14MinecraftDataVersion") || has(b"\x0a\x00\x07Regions") {
        "mc-litematic"
    } else if b.get(..12) == Some(b"\x0a\x00\x09Schematic")
        || has(b"\x0a\x00\x09Schematic")
        || has(b"\x00\x09BlockData")
    {
        "mc-schematic"
    } else if has(b"\x09\x00\x09Inventory") {
        "mc-player"
    } else {
        "nbt"
    }
}

const WHY: &[(&str, &str)] = &[
    ("mc-level", "NBT with a level name"),
    ("mc-servers", "NBT with a server list"),
    ("mc-litematic", "NBT with Litematica regions"),
    ("mc-schematic", "NBT with a schematic"),
    ("mc-player", "NBT with a player's inventory"),
    ("nbt", "an NBT compound"),
];

fn hit(id: &'static str) -> Hit {
    (id, WHY.iter().find(|(k, _)| *k == id).map_or("NBT", |(_, why)| why))
}

/// Raw NBT by its structure: the head parses as one document, whole when
/// the head is the whole file.
pub(super) fn magic(head: &[u8]) -> Option<Hit> {
    if !matches!(head.first(), Some(0x0a)) && !(head.len() > 8 && head[8] == 0x0a && head[1..4] == [0, 0, 0]) {
        return None;
    }
    let (n, _) = raw(head, 4096)?;
    // A whole small file must end where its document does; a cut one
    // (a head of 1 MB, a parse stopped at its cap) only has to hold up.
    let whole = !n.cut && head.len() - n.end <= 8;
    let long = n.cut && (head.len() >= 1 << 20 || n.end > 512);
    if !(whole || long) {
        return None;
    }
    Some(hit(if n.little && n.root.get("LevelName").is_some() { "mc-level" } else { kind(&n) }))
}

/// A gzip stream whose first bytes decode to an NBT compound.
pub(super) fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    if id != "gzip" {
        return None;
    }
    let (b, _) = expand_some(flate2::read::GzDecoder::new(head), 64 * 1024);
    let n = be(&b, 1, 2)? as usize;
    let name = get(&b, 3, n)?;
    // The root compound's name is empty or a word; an entry follows it.
    let entry = *b.get(3 + n)?;
    let named = n <= 32 && name.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_');
    if b[0] != 0x0a || !named || !(1..=12).contains(&entry) || !sane(&parse(&b, 0, false, 256), usize::MAX) {
        return None;
    }
    Some(hit(kind_of_prefix(&b)))
}

/// A world archive by its members: Bedrock's `levelname.txt` beside its
/// `level.dat`.
pub(super) fn zip(names: &[&str]) -> Option<Hit> {
    (names.contains(&"levelname.txt") && (names.contains(&"level.dat") || names.iter().any(|n| n.starts_with("db/"))))
        .then_some(("mc-world", "a Bedrock world's members"))
}

/// A value as Minecraft itself writes it (`1b`, `2s`, `3L`, `0.5f`).
fn show(t: &Tag, b: &[u8], little: bool) -> String {
    match t {
        Tag::Byte(v) => format!("{v}b"),
        Tag::Short(v) => format!("{v}s"),
        Tag::Int(v) => v.to_string(),
        Tag::Long(v) => format!("{v}L"),
        Tag::Float(v) => format!("{v}f"),
        Tag::Double(v) => format!("{v}d"),
        Tag::Str(s) => s.clone(),
        Tag::Array(kind, at, n) => {
            let (size, what) = match kind {
                7 => (1, ("byte", "bytes")),
                11 => (4, ("int", "ints")),
                _ => (8, ("long", "longs")),
            };
            let first: Vec<String> = (0..(*n).min(8))
                .filter_map(|i| if little { le(b, at + i * size, size) } else { be(b, at + i * size, size) })
                .map(|v| match size {
                    1 => (v as i8).to_string(),
                    4 => (v as i32).to_string(),
                    _ => (v as i64).to_string(),
                })
                .collect();
            let more = if *n > 8 { ", …" } else { "" };
            format!("[{}] {}{more}", util::counted(*n, what.0, what.1), first.join(", ")).trim_end().to_string()
        }
        Tag::List(of, n, _) => {
            const KINDS: [&str; 13] = [
                "end",
                "byte",
                "short",
                "int",
                "long",
                "float",
                "double",
                "byte array",
                "string",
                "list",
                "compound",
                "int array",
                "long array",
            ];
            if *n == 0 { "empty list".into() } else { format!("{n} × {}", KINDS[usize::from(*of).min(12)]) }
        }
        Tag::Compound(items) => util::counted(items.len(), "entry", "entries"),
    }
}

/// The tree's rows, at most the row cap of them; whether any were left out.
fn rows(n: &Nbt, b: &[u8]) -> (Vec<Node>, bool) {
    fn walk(out: &mut Vec<Node>, depth: usize, label: String, t: &Tag, b: &[u8], little: bool) -> bool {
        if out.len() >= ROW_CAP {
            return true;
        }
        out.push(Node::new(depth, label, show(t, b, little)));
        match t {
            Tag::Compound(items) => {
                items.iter().fold(false, |cut, (k, v)| cut | walk(out, depth + 1, k.clone(), v, b, little))
            }
            Tag::List(_, len, items) => {
                let cut = items
                    .iter()
                    .enumerate()
                    .fold(false, |cut, (i, v)| cut | walk(out, depth + 1, format!("[{i}]"), v, b, little));
                if *len > items.len() && out.len() < ROW_CAP {
                    out.push(Node::new(depth + 1, "…", format!("{} more", len - items.len())));
                }
                cut
            }
            _ => false,
        }
    }
    let mut out = Vec::new();
    let label = if n.name.is_empty() { "(root)".to_string() } else { n.name.clone() };
    let cut = walk(&mut out, 0, label, &n.root, b, n.little);
    (out, cut)
}

/// A count per name as `stone × 120, dirt × 30, …`: the most frequent
/// first, at most eight said.
fn tally(counts: HashMap<String, u64>) -> String {
    let mut v: Vec<(String, u64)> = counts.into_iter().filter(|(_, n)| *n > 0).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let more = v.len().saturating_sub(8);
    let head: Vec<String> = v.iter().take(8).map(|(k, n)| format!("{k} × {n}")).collect();
    if more > 0 { format!("{}, and {more} more kinds", head.join(", ")) } else { head.join(", ") }
}

fn game_mode(v: i64, hardcore: bool) -> String {
    let mode = ["survival", "creative", "adventure", "spectator"].get(v as usize).copied().unwrap_or("unknown mode");
    if hardcore { format!("{mode} (hardcore)") } else { mode.to_string() }
}

/// What a world's `level.dat` says, Java's or Bedrock's.
fn level(mut doc: Doc, n: &Nbt, lead: &mut Vec<String>) -> Doc {
    let bedrock = n.root.get("LevelName").is_some();
    let d = if bedrock { &n.root } else { n.root.get("Data").unwrap_or(&n.root) };
    let int = |k: &str| d.get(k).and_then(Tag::int);
    doc = doc.meta("edition", if bedrock { "Bedrock" } else { "Java" });
    if let Some(name) = d.get("LevelName").and_then(Tag::str) {
        doc = doc.meta("world name", name);
        lead.push(name.to_string());
    }
    let version = if bedrock {
        let v: Vec<String> = d
            .get("lastOpenedWithVersion")
            .map(Tag::list)
            .unwrap_or_default()
            .iter()
            .filter_map(Tag::int)
            .map(|v| v.to_string())
            .collect();
        (!v.is_empty()).then(|| v.join("."))
    } else {
        d.path(&["Version", "Name"]).and_then(Tag::str).map(str::to_string)
    };
    if let Some(v) = version {
        doc = doc.meta("game version", &v);
        lead.push(v);
    }
    if let Some(v) = int("DataVersion") {
        doc = doc.meta("data version", v.to_string());
    }
    if let Some(v) = int("GameType") {
        let mode = game_mode(v, int("hardcore") == Some(1));
        doc = doc.meta("game mode", &mode);
        lead.push(mode);
    }
    if let Some(v) = int("Difficulty") {
        let names = ["peaceful", "easy", "normal", "hard"];
        doc = doc.meta("difficulty", names.get(v as usize).copied().unwrap_or("unknown"));
    }
    if let Some(seed) = d.path(&["WorldGenSettings", "seed"]).and_then(Tag::int).or(int("RandomSeed")) {
        doc = doc.meta("seed", seed.to_string());
    }
    if let Some(v) = int("LastPlayed").filter(|v| *v > 0) {
        // Java counts milliseconds, Bedrock seconds.
        doc = doc.meta("last played", utc(if bedrock { v } else { v / 1000 }));
    }
    if let Some(ticks) = int("Time").filter(|v| *v >= 0) {
        doc = doc.meta("time played", format!("{} ({ticks} ticks)", util::duration(ticks as u64 * 50)));
    }
    if let (Some(x), Some(y), Some(z)) = (int("SpawnX"), int("SpawnY"), int("SpawnZ")) {
        doc = doc.meta("spawn", format!("{x}, {y}, {z}"));
    }
    doc
}

/// What a player's data says.
fn player(mut doc: Doc, n: &Nbt, b: &[u8]) -> Doc {
    let r = &n.root;
    let pos: Vec<String> =
        r.get("Pos").map(Tag::list).unwrap_or_default().iter().map(|t| show(t, b, n.little)).collect();
    if pos.len() == 3 {
        doc = doc.meta("position", pos.iter().map(|p| p.trim_end_matches(['d', 'f'])).collect::<Vec<_>>().join(", "));
    }
    if let Some(dim) = r.get("Dimension") {
        doc = doc.meta("dimension", show(dim, b, n.little));
    }
    if let Some(h) = r.get("Health") {
        doc = doc.meta("health", show(h, b, n.little).trim_end_matches(['f', 's']).to_string());
    }
    if let Some(v) = r.get("XpLevel").and_then(Tag::int) {
        doc = doc.meta("experience level", v.to_string());
    }
    if let Some(v) = r.get("playerGameType").and_then(Tag::int) {
        doc = doc.meta("game mode", game_mode(v, false));
    }
    if let Some(Tag::List(_, len, _)) = r.get("Inventory") {
        doc = doc.meta("inventory", util::counted(*len, "stack", "stacks"));
    }
    doc
}

/// LEB128 numbers (a Sponge schematic's block data), each counted by
/// the palette entry it names.
fn varint_counts(data: &[u8], kinds: usize) -> Vec<u64> {
    let (mut counts, mut v, mut shift) = (vec![0u64; kinds], 0usize, 0u32);
    for c in data {
        v |= usize::from(c & 0x7f).checked_shl(shift).unwrap_or(0);
        shift += 7;
        if c & 0x80 == 0 {
            if let Some(n) = counts.get_mut(v) {
                *n += 1;
            }
            (v, shift) = (0, 0);
        }
    }
    counts
}

/// The most blocks one count walks.
const VOLUME_CAP: u64 = 64 * 1024 * 1024;

fn size_of(x: i64, y: i64, z: i64) -> (String, u64) {
    let (x, y, z) = (x.unsigned_abs(), y.unsigned_abs(), z.unsigned_abs());
    (format!("{x} × {y} × {z}"), x.saturating_mul(y).saturating_mul(z))
}

/// What a schematic says: MCEdit's classic one, Sponge's three versions.
fn schematic(mut doc: Doc, n: &Nbt, b: &[u8], lead: &mut Vec<String>) -> Doc {
    let r = n.root.get("Schematic").unwrap_or(&n.root);
    let int = |k: &str| r.get(k).and_then(Tag::int);
    let version = int("Version");
    let kind = match (version, r.get("Materials").and_then(Tag::str)) {
        (Some(v), _) => format!("Sponge schematic version {v}"),
        (None, Some(m)) => format!("MCEdit schematic ({m} materials)"),
        (None, None) => "MCEdit schematic".to_string(),
    };
    doc = doc.meta("kind", kind);
    if let Some(v) = int("DataVersion") {
        doc = doc.meta("data version", v.to_string());
    }
    let (Some(w), Some(h), Some(l)) = (int("Width"), int("Height"), int("Length")) else { return doc };
    // The dimensions are unsigned shorts written as signed ones.
    let (size, volume) = size_of(w & 0xffff, h & 0xffff, l & 0xffff);
    doc = doc.meta("size", format!("{size} blocks (width × height × length)"));
    lead.push(size);
    let blocks = r.get("Blocks");
    let (palette, data) = match version {
        Some(3..) => (blocks.and_then(|t| t.get("Palette")), blocks.and_then(|t| t.get("Data"))),
        Some(_) => (r.get("Palette"), r.get("BlockData")),
        None => (None, blocks),
    };
    let bytes = match data {
        Some(Tag::Array(7, at, len)) => get(b, *at, *len),
        _ => None,
    };
    match (palette, bytes) {
        (Some(Tag::Compound(names)), Some(bytes)) => {
            doc = doc.meta("palette", util::counted(names.len(), "block state", "block states"));
            let top = names.iter().filter_map(|(_, id)| id.int()).max().unwrap_or(0);
            if (0..1 << 20).contains(&top) && volume <= VOLUME_CAP {
                let counts = varint_counts(bytes, top as usize + 1);
                let named = names
                    .iter()
                    .filter_map(|(k, id)| Some((k.clone(), *counts.get(usize::try_from(id.int()?).ok()?)?)))
                    .collect();
                doc = doc.meta("blocks", tally(named));
            }
        }
        (None, Some(bytes)) if version.is_none() => {
            let solid = bytes.iter().filter(|c| **c != 0).count();
            let mut seen = [false; 256];
            bytes.iter().for_each(|c| seen[usize::from(*c)] = true);
            let ids = seen.iter().filter(|s| **s).count();
            doc = doc.meta("blocks", format!("{solid} of {volume} are not air; {ids} block ids used"));
        }
        _ => {}
    }
    for (key, what) in
        [("TileEntities", "block entities"), ("BlockEntities", "block entities"), ("Entities", "entities")]
    {
        if let Some(Tag::List(_, len, _)) = r.get(key).or(blocks.and_then(|t| t.get(key))) {
            doc = doc.meta(what, len.to_string());
        }
    }
    doc
}

/// What a Litematica schematic says; its blocks are counted from each
/// region's packed states.
fn litematic(mut doc: Doc, n: &Nbt, b: &[u8], lead: &mut Vec<String>) -> Doc {
    let r = &n.root;
    let m = r.get("Metadata");
    let text = |k: &str| m.and_then(|m| m.get(k)).and_then(Tag::str).filter(|s| !s.is_empty());
    let int = |t: Option<&Tag>, k: &str| t.and_then(|t| t.get(k)).and_then(Tag::int);
    for (key, label) in [("Name", "name"), ("Author", "author"), ("Description", "description")] {
        if let Some(v) = text(key) {
            doc = doc.meta(label, v);
            if key == "Name" {
                lead.push(v.to_string());
            }
        }
    }
    if let Some(v) = int(Some(r), "Version") {
        doc = doc.meta("litematic version", v.to_string());
    }
    if let Some(v) = int(Some(r), "MinecraftDataVersion") {
        doc = doc.meta("data version", v.to_string());
    }
    let xyz = |t: Option<&Tag>| Some(size_of(int(t, "x")?, int(t, "y")?, int(t, "z")?));
    if let Some((size, _)) = xyz(m.and_then(|m| m.get("EnclosingSize"))) {
        doc = doc.meta("size", format!("{size} blocks (x × y × z)"));
        lead.push(size);
    }
    if let Some(v) = int(m, "TotalBlocks") {
        doc = doc.meta("total blocks", v.to_string());
    }
    if let Some(v) = int(m, "TimeCreated").filter(|v| *v > 0) {
        doc = doc.meta("created", utc(v / 1000));
    }
    let Some(Tag::Compound(regions)) = r.get("Regions") else { return doc };
    doc = doc.meta("regions", regions.len().to_string());
    let (mut counts, mut counted, mut walked) = (HashMap::new(), true, 0u64);
    for (_, region) in regions {
        let names: Vec<&str> = region
            .get("BlockStatePalette")
            .map(Tag::list)
            .unwrap_or_default()
            .iter()
            .filter_map(|p| p.get("Name")?.str())
            .collect();
        let (Some((_, volume)), Some(Tag::Array(12, at, longs))) = (xyz(region.get("Size")), region.get("BlockStates"))
        else {
            counted = false;
            continue;
        };
        // Each state takes the bits its palette needs (two at least),
        // packed end to end across the longs, lowest bits first.
        let bits = (usize::BITS - names.len().saturating_sub(1).leading_zeros()).max(2) as u64;
        walked = walked.saturating_add(volume);
        if names.is_empty() || walked > VOLUME_CAP || volume.saturating_mul(bits) > *longs as u64 * 64 {
            counted = false;
            continue;
        }
        let long = |i: u64| be(b, at + i as usize * 8, 8).unwrap_or(0);
        let mut per = vec![0u64; names.len()];
        for i in 0..volume {
            let (word, shift) = (i * bits / 64, i * bits % 64);
            let mut v = long(word) >> shift;
            if shift + bits > 64 {
                v |= long(word + 1) << (64 - shift);
            }
            if let Some(c) = per.get_mut((v & ((1 << bits) - 1)) as usize) {
                *c += 1;
            }
        }
        for (name, c) in names.iter().zip(per) {
            *counts.entry(name.to_string()).or_insert(0) += c;
        }
    }
    if counted && !counts.is_empty() {
        doc = doc.meta("blocks", tally(counts));
    }
    doc
}

/// What a saved structure (a structure block's `.nbt`) says.
fn structure(mut doc: Doc, n: &Nbt, lead: &mut Vec<String>) -> Doc {
    let r = &n.root;
    let (Some(Tag::List(_, _, palette)), Some(Tag::List(_, len, blocks))) = (r.get("palette"), r.get("blocks")) else {
        return doc;
    };
    doc = doc.meta("kind", "structure");
    if let [x, y, z] = r.get("size").map(Tag::list).unwrap_or_default()
        && let (Some(x), Some(y), Some(z)) = (x.int(), y.int(), z.int())
    {
        let (size, _) = size_of(x, y, z);
        doc = doc.meta("size", format!("{size} blocks (x × y × z)"));
        lead.push(size);
    }
    if let Some(v) = r.get("DataVersion").and_then(Tag::int) {
        doc = doc.meta("data version", v.to_string());
    }
    doc = doc.meta("palette", util::counted(palette.len(), "block state", "block states"));
    // Every block names its palette entry; a list cut short is not counted.
    if blocks.len() == *len {
        let mut counts = HashMap::new();
        for block in blocks {
            let name = block
                .get("state")
                .and_then(Tag::int)
                .and_then(|i| palette.get(usize::try_from(i).ok()?)?.get("Name")?.str());
            if let Some(name) = name {
                *counts.entry(name.to_string()).or_insert(0) += 1;
            }
        }
        doc = doc.meta("blocks", tally(counts));
    } else {
        doc = doc.meta("blocks", len.to_string());
    }
    if let Some(Tag::List(_, len, _)) = r.get("entities") {
        doc = doc.meta("entities", len.to_string());
    }
    doc
}

/// The multiplayer server list as a table.
fn servers(doc: Doc, n: &Nbt) -> Doc {
    let Some(Tag::List(_, len, list)) = n.root.get("servers") else { return doc };
    let text = |s: &Tag, k: &str| s.get(k).and_then(Tag::str).unwrap_or_default().to_string();
    let rows = list
        .iter()
        .map(|s| {
            let hidden = if s.get("hidden").and_then(Tag::int) == Some(1) { "yes" } else { "" };
            let icon = if s.get("icon").is_some() { "yes" } else { "" };
            vec![text(s, "name"), text(s, "ip"), icon.into(), hidden.into()]
        })
        .collect();
    doc.meta("servers", len.to_string()).body(crate::game::table(&["name", "address", "icon", "hidden"], rows))
}

/// The view of bytes that hold NBT (wrapped or raw), for a file opened
/// as `id`; the kind its content says wins over the id.
pub(super) fn nbt_doc(src: &Src, id: &str, file: &[u8]) -> Result<Doc, String> {
    let (bytes, wrapper, ended) = if file.starts_with(&[0x1f, 0x8b]) {
        let (b, ok) = expand_some(flate2::read::GzDecoder::new(file), util::EXPAND_CAP);
        (b, "gzip", ok)
    } else if is_zlib(file) {
        let (b, ok) = expand_some(flate2::read::ZlibDecoder::new(file), util::EXPAND_CAP);
        (b, "zlib", ok)
    } else {
        (file.to_vec(), "none", true)
    };
    let b = &bytes[..];
    let (n, storage) = raw(b, VALUE_CAP).ok_or("no NBT document is in it")?;
    let found = kind(&n);
    let label = |id: &str| crate::registry::by_id(id).map(|f| f.label()).unwrap_or_default();
    let mut doc = src.doc(if found == "nbt" && label(id) == label("nbt") { id } else { found });
    let mut lead = vec![label(&doc.format).to_string()];
    let order = match (n.net, n.little) {
        (true, _) => "little-endian, lengths and integers of variable length (Bedrock's network form)",
        (_, true) => "little-endian",
        _ => "big-endian",
    };
    doc = doc.meta("compression", wrapper).meta("byte order", order);
    if let (Tag::List(10, count, _), true) = (&n.root, n.name.is_empty() && found == "nbt") {
        doc = doc.meta("documents", count.to_string());
    }
    if wrapper != "none" {
        doc = doc.meta("unpacked", util::size(b.len() as u64));
    }
    if let Some(v) = storage {
        doc = doc.meta("storage version", v.to_string());
    }
    doc = match found {
        "mc-level" => level(doc, &n, &mut lead),
        "mc-player" => player(doc, &n, b),
        "mc-schematic" => schematic(doc, &n, b, &mut lead),
        "mc-litematic" => litematic(doc, &n, b, &mut lead),
        "mc-servers" => servers(doc, &n),
        _ => structure(doc, &n, &mut lead),
    };
    if !ended {
        doc = doc.note(format!("the {wrapper} stream is cut or broken: what decoded is shown"));
    }
    if n.cut {
        doc = doc.note("the data ends inside a tag, or holds more values than are read: the tree stops there");
    } else if n.bad {
        doc = doc.note("a tag of no known kind stops the tree");
    }
    let doc = doc.summary(lead.join(" · "));
    if matches!(doc.body, Body::Table { .. }) {
        return Ok(doc);
    }
    let (nodes, cut) = rows(&n, b);
    let doc = if cut { doc.note(format!("the first {ROW_CAP} rows of the tree are shown")) } else { doc };
    Ok(doc.body(Body::Tree { nodes }))
}

/// The whole file's bytes, whatever its size (a reader's one whole read).
fn whole<'s>(src: &'s Src) -> Result<std::borrow::Cow<'s, [u8]>, String> {
    if src.whole() { Ok((&src.head[..]).into()) } else { crate::read_file(src.path).map(Into::into) }
}

/// A file of an NBT kind; one that holds no NBT shows its bytes.
pub(super) fn nbt(src: &Src, id: &str) -> Result<Doc, String> {
    nbt_doc(src, id, &whole(src)?)
        .or_else(|why| Ok(src.bytes_view(src.doc(id).note(format!("{why}: the bytes are shown")))))
}

/// A region file: 32×32 chunks, each present or not — drawn as that map.
pub(super) fn region(src: &Src) -> Result<Doc, String> {
    let mut doc = src.doc("mc-region");
    let Some(table) = get(&src.head, 0, 8192) else {
        return Ok(src.bytes_view(doc.note("shorter than a region's 8 KB of tables: no chunk can be in it")));
    };
    // `r.<x>.<z>.mca` says where in the world the region lies.
    let name = src.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut parts = name.split('.');
    if let (Some("r"), Some(Ok(x)), Some(Ok(z))) =
        (parts.next(), parts.next().map(str::parse::<i32>), parts.next().map(str::parse::<i32>))
    {
        let (bx, bz) = (i64::from(x) * 512, i64::from(z) * 512);
        doc = doc
            .meta("region", format!("{x}, {z}"))
            .meta("covers", format!("blocks x {bx} to {}, z {bz} to {}", bx + 511, bz + 511));
    }
    const KINDS: [(u64, &str); 5] = [(1, "gzip"), (2, "zlib"), (3, "uncompressed"), (4, "LZ4"), (127, "custom")];
    let (mut rgba, mut present, mut broken) = (Vec::with_capacity(1024 * 4), 0usize, 0usize);
    let (mut times, mut kinds, mut external, mut first) = (Vec::new(), [0usize; 5], 0usize, None);
    for i in 0..1024 {
        let (sector, sectors) = (be(table, i * 4, 3).unwrap_or(0), u64::from(table[i * 4 + 3]));
        if sector == 0 && sectors == 0 {
            rgba.extend([38, 38, 44, 255]);
            continue;
        }
        // A chunk lies past the two tables and inside the file, and says
        // its own length and compression.
        let head = src.at(sector * 4096, 5).filter(|_| sector >= 2);
        let kind = head.as_ref().and_then(|h| {
            let (len, kind) = (be(h, 0, 4)?, u64::from(h[4]));
            (len >= 1 && len <= sectors * 4096).then_some(kind)
        });
        let Some(kind) = kind else {
            broken += 1;
            rgba.extend([214, 69, 65, 255]);
            continue;
        };
        present += 1;
        rgba.extend([88, 172, 92, 255]);
        external += usize::from(kind & 0x80 != 0);
        if let Some(k) = KINDS.iter().position(|(id, _)| *id == kind & 0x7f) {
            kinds[k] += 1;
        }
        if first.is_none() && kind == 2 {
            first = Some(sector * 4096);
        }
        times.extend(be(table, 4096 + i * 4, 4).filter(|t| *t > 0));
    }
    doc = doc.meta("chunks", format!("{present} of 1024"));
    if broken > 0 {
        doc = doc.meta("broken chunks", broken.to_string()).note(format!(
            "{} whose place is outside the file or whose length is wrong: drawn red",
            util::counted(broken, "chunk has an entry", "chunks have an entry")
        ));
    }
    let said: Vec<String> =
        KINDS.iter().zip(kinds).filter(|(_, n)| *n > 0).map(|((_, k), n)| format!("{k} × {n}")).collect();
    if !said.is_empty() {
        doc = doc.meta("compression", said.join(", "));
    }
    if external > 0 {
        doc = doc.meta("chunks kept outside", format!("{external} (in .mcc files)"));
    }
    if let (Some(old), Some(new)) = (times.iter().min(), times.iter().max()) {
        doc = doc.meta("oldest chunk", utc(*old as i64)).meta("newest chunk", utc(*new as i64));
    }
    // The first zlib chunk says which version of the game wrote it.
    let version = first.and_then(|at| {
        let len = be(&src.at(at, 4)?, 0, 4)? as usize;
        let packed = src.at(at + 5, len.checked_sub(1)?.min(1 << 20))?;
        let (b, _) = expand_some(flate2::read::ZlibDecoder::new(&packed[..]), 64 * 1024);
        let n = parse(&b, 0, false, 4096);
        n.root.get("DataVersion").and_then(Tag::int)
    });
    if let Some(v) = version {
        doc = doc.meta("data version", v.to_string());
    }
    if !src.size.is_multiple_of(4096) {
        doc = doc.note("the file is not a whole number of 4 KB sectors: it may be cut");
    }
    let doc = doc.summary(format!("Minecraft region · {present} of 1024 chunks"));
    Ok(match picture(32, 32, &rgba, 12) {
        Some(body) => {
            doc.body(body).note("each square is one chunk, north at the top: green is saved, dark is not generated")
        }
        None => doc,
    })
}

/// A Bedrock world, template, pack or add-on: a ZIP, listed, with the
/// member that explains it.
pub(super) fn archive(src: &Src, id: &str) -> Result<Doc, String> {
    let bytes = whole(src)?;
    // The directory's end record is 22 bytes at least.
    let tail = &bytes[bytes.len().saturating_sub(66_000)..];
    if !tail.windows(4).rposition(|w| w == b"PK\x05\x06").is_some_and(|at| tail.len() - at >= 22) {
        return Err("no ZIP central directory: the file is cut or not a ZIP".into());
    }
    let listing = crate::zip::zip_entries(&bytes)?;
    let mut doc = src.doc(id).meta("members", listing.members.to_string()).meta("unpacked", util::size(listing.size));
    let mut lead = vec![doc.summary.clone()];
    let member = |name: &str| crate::zip::zip_read(&bytes, name).ok();
    if let Some(name) = member("levelname.txt") {
        let name = String::from_utf8_lossy(&name).trim().to_string();
        doc = doc.meta("world name", &name);
        lead.push(name);
    }
    if let Some(n) = member("level.dat").and_then(|b| raw(&b, VALUE_CAP)).map(|(n, _)| n) {
        let mut said = Vec::new();
        let had = doc.meta.iter().any(|m| m.k == "world name");
        doc = level(doc, &n, &mut said);
        if had {
            // The name is said once: `levelname.txt` already gave it.
            let at = doc.meta.iter().rposition(|m| m.k == "world name").unwrap_or(0);
            doc.meta.remove(at);
            said.remove(0);
        }
        lead.extend(said);
    }
    // The manifest nearest the root: a pack's own, or an add-on's first pack's.
    let manifest = listing
        .entries
        .iter()
        .filter(|e| e.name == "manifest.json" || e.name.ends_with("/manifest.json"))
        .min_by_key(|e| e.name.matches('/').count())
        .and_then(|e| Some((e.name.clone(), member(&e.name).filter(|b| b.len() <= 1 << 20)?)));
    let mut peek = None;
    if let Some((name, text)) = manifest {
        let text = String::from_utf8_lossy(&text).into_owned();
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
            let header = &json["header"];
            let dotted = |v: &serde_json::Value| match v {
                serde_json::Value::Array(a) => Some(a.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(".")),
                serde_json::Value::String(s) => Some(s.clone()),
                _ => None,
            };
            if let Some(v) = header["name"].as_str() {
                doc = doc.meta("pack name", v);
                if lead.len() == 1 {
                    lead.push(v.to_string());
                }
            }
            if let Some(v) = header["description"].as_str() {
                doc = doc.meta("description", v);
            }
            if let Some(v) = dotted(&header["version"]) {
                doc = doc.meta("pack version", v);
            }
            if let Some(v) = dotted(&header["min_engine_version"]) {
                doc = doc.meta("needs game version", v);
            }
            let kinds: Vec<&str> =
                json["modules"].as_array().into_iter().flatten().filter_map(|m| m["type"].as_str()).collect();
            if !kinds.is_empty() {
                doc = doc.meta("modules", kinds.join(", "));
            }
        }
        peek = Some(Peek { name, text });
    }
    let doc = if listing.members > listing.entries.len() {
        doc.note(format!("{} of {} members are listed", listing.entries.len(), listing.members))
    } else {
        doc
    };
    Ok(doc.summary(lead.join(" · ")).body(Body::Archive { entries: listing.entries, peek }))
}

/// A Note Block Studio song: its header, the classic one and OpenNBS's.
pub(super) fn nbs(src: &Src) -> Result<Doc, String> {
    let b = &src.head[..];
    let doc = src.doc("nbs");
    let parsed = (|| {
        let mut c = Cur::new(b);
        // The classic format opens with the song's length; OpenNBS with
        // a zero there, then its version (the length came back in 3).
        let first = c.le(2)?;
        let (version, ticks) = if first == 0 {
            let version = c.le(1)?;
            c.le(1)?;
            (version, if version >= 3 { c.le(2)? } else { 0 })
        } else {
            (0, first)
        };
        let layers = c.le(2)?;
        let mut texts = Vec::new();
        for _ in 0..4 {
            let n = usize::try_from(c.le(4)?).ok()?;
            texts.push(util::decode(c.take(n)?).0);
        }
        let tempo = c.le(2)?;
        c.le(2)?;
        let signature = c.le(1)?;
        let minutes = c.le(4)?;
        c.le(8)?;
        let (added, removed) = (c.le(4)?, c.le(4)?);
        Some((version, ticks, layers, texts, tempo, signature, minutes, added, removed))
    })();
    let Some((version, ticks, layers, texts, tempo, signature, minutes, added, removed)) = parsed else {
        return Ok(src.not_a("nbs"));
    };
    if !(1..=6000).contains(&tempo) || version > 16 || !(1..=16).contains(&signature) {
        return Ok(src.not_a("nbs"));
    }
    let mut lead = vec![doc.summary.clone()];
    let mut doc =
        doc.meta("format", if version == 0 { "classic".to_string() } else { format!("OpenNBS version {version}") });
    for (text, key) in texts.iter().zip(["song name", "author", "original author", "description"]) {
        if !text.trim().is_empty() {
            doc = doc.meta(key, text.trim());
            if key == "song name" {
                lead.push(text.trim().to_string());
            }
        }
    }
    let tps = tempo as f64 / 100.0;
    if ticks > 0 {
        let length = util::duration((ticks as f64 / tps * 1000.0) as u64);
        lead.push(length.clone());
        doc = doc.meta("length", format!("{length} ({ticks} ticks)"));
    }
    doc = doc
        .meta("tempo", format!("{tps} ticks a second"))
        .meta("time signature", format!("{signature}/4"))
        .meta("layers", layers.to_string())
        .meta("time spent", format!("{minutes} min"))
        .meta("blocks added", added.to_string())
        .meta("blocks removed", removed.to_string());
    Ok(doc.summary(lead.join(" · ")).body(Body::None))
}
