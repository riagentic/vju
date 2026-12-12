//! What a binary container says about itself: one small reader per format,
//! each a pure function over the bytes already read — the file's head and,
//! where a format keeps its header at the end, its last bytes. Nothing here
//! opens a file, and no offset or length a file claims is trusted: a cut or
//! lying header yields fewer facts, never a panic.

use crate::schema::{Section, utc};
use crate::util;

/// The most of a file's end a reader is handed.
pub const TAIL: usize = 64 << 10;

/// The most parts (chunks, streams, records) one reader walks or lists.
const ROWS: usize = 256;

/// The bytes read of a file: its head and its last bytes (the same bytes,
/// for a file the head holds whole).
#[derive(Clone, Copy)]
pub struct Bytes<'a> {
    pub head: &'a [u8],
    pub tail: &'a [u8],
    pub size: u64,
}

impl<'a> Bytes<'a> {
    /// A file held whole.
    pub fn of(b: &'a [u8]) -> Self {
        Self { head: b, tail: &b[b.len().saturating_sub(TAIL)..], size: b.len() as u64 }
    }

    /// The `n` bytes at `off`, when the head or the tail holds them all.
    pub fn at(&self, off: u64, n: usize) -> Option<&'a [u8]> {
        let end = off.checked_add(n as u64)?;
        if end <= self.head.len() as u64 {
            return self.head.get(off as usize..end as usize);
        }
        let s = usize::try_from(off.checked_sub(self.size.checked_sub(self.tail.len() as u64)?)?).ok()?;
        self.tail.get(s..s.checked_add(n)?)
    }
}

/// What one header said: the facts that lead the summary, the metadata in
/// reading order, and the file's parts when it has any.
#[derive(Debug, Default)]
pub struct Facts {
    /// What the file turned out to be, when that is not its format's label.
    pub label: Option<&'static str>,
    pub lead: Vec<String>,
    pub meta: Vec<(String, String)>,
    pub sections: Vec<Section>,
}

impl Facts {
    pub fn kv(&mut self, k: &str, v: impl Into<String>) {
        self.meta.push((k.into(), v.into()));
    }

    pub fn lead(&mut self, v: impl Into<String>) {
        self.lead.push(v.into());
    }

    /// A fact that is both metadata and one of the first a person wants.
    pub fn both(&mut self, k: &str, v: impl Into<String>) {
        let v = v.into();
        self.lead(v.clone());
        self.kv(k, v);
    }

    pub fn part(&mut self, name: impl Into<String>, offset: u64, size: u64, note: impl Into<String>) {
        self.sections.push(Section { name: name.into(), offset, size, note: note.into() });
    }
}

/// The `n`-byte (at most 8) integer at `at`, in either byte order.
pub fn num(b: &[u8], at: usize, n: usize, big: bool) -> Option<u64> {
    let s = b.get(at..at.checked_add(n)?)?;
    let join = |v: u64, c: &u8| v << 8 | u64::from(*c);
    Some(if big { s.iter().fold(0, join) } else { s.iter().rev().fold(0, join) })
}

pub fn le(b: &[u8], at: usize, n: usize) -> Option<u64> {
    num(b, at, n, false)
}

pub fn be(b: &[u8], at: usize, n: usize) -> Option<u64> {
    num(b, at, n, true)
}

/// The `n` bytes at `at`, `n` being a length the file claimed.
fn span(b: &[u8], at: usize, n: u64) -> Option<&[u8]> {
    b.get(at..at.checked_add(usize::try_from(n).ok()?)?)
}

/// A header's text field: up to its first NUL, without control characters.
pub fn text(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    let s: String = String::from_utf8_lossy(&b[..end]).chars().filter(|c| !c.is_control()).collect();
    s.trim().to_string()
}

pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The name `k` has in `table`.
pub fn named(table: &[(u64, &'static str)], k: u64) -> Option<&'static str> {
    table.iter().find(|(n, _)| *n == k).map(|(_, s)| *s)
}

/// The name `k` has in `table`, or `what` and its number.
pub fn pick(table: &[(u64, &'static str)], k: u64, what: &str) -> String {
    named(table, k).map_or_else(|| format!("{what} {k}"), str::to_string)
}

/// A base-128 varint (protobuf, Avro), advancing `at`.
fn varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..10 {
        let c = *b.get(*at)?;
        *at += 1;
        v |= u64::from(c & 0x7f) << (7 * i);
        if c & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// The facts of a file of format `id` (extension `ext`, lowercase).
pub fn facts(id: &str, f: Bytes) -> Facts {
    let (b, mut o) = (f.head, Facts::default());
    let _ = match id {
        "luac" => luac(b, &mut o),
        "mdb" | "vsd" | "pub" | "one" | "max" => office(b, f.tail, &mut o),
        "3dm" => rhino(b, &mut o),
        "djvu" => djvu(b, &mut o),
        "chm" => chm(b, &mut o),
        "lit" => lit(b, &mut o),
        "parquet" => parquet(b, f.tail, &mut o),
        "avro" => avro(b, &mut o),
        "orc" => orc(b, f.tail, &mut o),
        "pcap" => pcap(b, f.size, &mut o),
        "dcm" => dcm(b, &mut o),
        _ => None,
    };
    o
}

/// What unknown bytes look like, when one look can tell: nothing but
/// zeros, the flat spread of compressed or encrypted data, or text.
pub fn hint(b: &[u8]) -> Option<&'static str> {
    let s = &b[..b.len().min(1 << 16)];
    if s.is_empty() {
        return Some("empty");
    }
    let mut seen = [0u32; 256];
    s.iter().for_each(|c| seen[usize::from(*c)] += 1);
    let len = s.len() as f64;
    let share = |n: u32| f64::from(n) / len;
    let entropy: f64 = seen.iter().filter(|n| **n > 0).map(|n| -share(*n) * share(*n).log2()).sum();
    if share(seen[0]) >= 0.9 {
        Some("mostly zero")
    } else if s.len() >= 2048 && entropy > 7.5 {
        Some("looks compressed or encrypted")
    } else if share(seen[0x20..0x7f].iter().sum()) >= 0.3 {
        Some("has readable strings")
    } else {
        None
    }
}

/// Lua bytecode: the version byte, and 5.1/5.2's own description of the
/// machine it was compiled for.
fn luac(b: &[u8], f: &mut Facts) -> Option<()> {
    if b.starts_with(b"\x1bLJ") {
        f.both("lua", "LuaJIT");
        f.kv("bytecode version", b.get(3)?.to_string());
        return Some(());
    }
    let v = *b.strip_prefix(b"\x1bLua")?.first()?;
    f.both("lua", format!("Lua {}.{}", v >> 4, v & 15));
    let format = *b.get(5)?;
    f.kv("format", if format == 0 { "official".to_string() } else { format!("custom ({format})") });
    if matches!(v, 0x51 | 0x52) {
        let s = b.get(6..12)?;
        f.kv("byte order", if s[0] == 1 { "little-endian" } else { "big-endian" });
        f.kv("sizes", format!("int {}, size_t {}, instruction {}, number {} bytes", s[1], s[2], s[3], s[4]));
        f.kv("numbers", if s[5] == 0 { "floating point" } else { "integral" });
    }
    Some(())
}

/// A ZIP package: only that it is one, and how many members its end says.
fn zip(tail: &[u8], f: &mut Facts) {
    f.both("container", "a ZIP package");
    let end = tail.windows(4).rposition(|w| w == b"PK\x05\x06");
    if let Some(n) = end.and_then(|at| le(tail, at + 10, 2)).filter(|n| *n != 0xffff) {
        f.kv("members", n.to_string());
    }
}

/// The Office family's own containers: an OLE2 compound file's streams, a
/// ZIP package, an Access database's engine, a OneNote file's kind.
fn office(b: &[u8], tail: &[u8], f: &mut Facts) -> Option<()> {
    const ONE: [u8; 16] =
        [0xe4, 0x52, 0x5c, 0x7b, 0x8c, 0xd8, 0xa7, 0x4d, 0xae, 0xb1, 0x53, 0x78, 0xd0, 0x29, 0x96, 0xd3];
    const TOC: [u8; 16] =
        [0xa1, 0x2f, 0xff, 0x43, 0xd9, 0xef, 0x76, 0x4c, 0x9e, 0xe2, 0x10, 0xea, 0x57, 0x22, 0x76, 0x5f];
    const JET: [&str; 7] = [
        "Jet 3 (Access 97)",
        "Jet 4 (Access 2000–2003)",
        "ACE (Access 2007)",
        "ACE (Access 2010)",
        "ACE (Access 2013)",
        "ACE (Access 2016)",
        "ACE (Access 2019)",
    ];
    if b.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
        f.both("container", "OLE2 compound file");
        // The sector shifts are checked here: the compound-file reader
        // shifts by them before it looks at them.
        if !(9..=12).contains(&le(b, 30, 2)?) || le(b, 32, 2)? > 12 {
            return None;
        }
        let ole = crate::ole::Ole::open(b)?;
        for s in ole.streams().iter().take(ROWS) {
            let name: String = s.name.chars().filter(|c| !c.is_control()).collect();
            f.part(name, 0, s.size, "stream");
        }
        let n = ole.streams().len();
        f.both("streams", util::counted(n, "stream", "streams"));
    } else if b.starts_with(b"PK\x03\x04") {
        zip(tail, f);
    } else if b.starts_with(&ONE) {
        f.both("kind", "notebook section");
    } else if b.starts_with(&TOC) {
        f.both("kind", "notebook table of contents");
    } else if matches!(b.get(4..19)?, b"Standard Jet DB" | b"Standard ACE DB") {
        f.kv("engine", text(&b[4..19]));
        let v = usize::from(*b.get(0x14)?);
        f.both("version", JET.get(v).map_or_else(|| format!("unknown ({v})"), |s| s.to_string()));
    }
    Some(())
}

/// A Rhino model: the archive version after its fixed first line.
fn rhino(b: &[u8], f: &mut Facts) -> Option<()> {
    let v: u32 = text(b.strip_prefix(b"3D Geometry File Format ")?.get(..8)?).parse().ok()?;
    f.both("saved for", format!("Rhino {}", if v >= 50 { v / 10 } else { v }));
    f.kv("archive version", v.to_string());
    Some(())
}

/// A DjVu document: one page or many, the first page's size, its chunks.
fn djvu(b: &[u8], f: &mut Facts) -> Option<()> {
    b.strip_prefix(b"AT&TFORM")?;
    let form = |at: usize| (b.get(at..at + 4)? == b"FORM").then(|| b.get(at + 8..at + 12)).flatten();
    let mut page = None;
    match b.get(12..16)? {
        b"DJVU" => {
            f.both("kind", "single page");
            page = Some(4);
        }
        b"DJVM" if b.get(16..20)? == b"DIRM" => {
            let (bundled, n) = (*b.get(24)? & 0x80 != 0, be(b, 25, 2)? as usize);
            f.kv("kind", if bundled { "multi-page, bundled" } else { "multi-page, indirect" });
            // A bundled document lists where each component starts: the
            // pages are the components that are `DJVU` forms, when the
            // bytes read reach every one of them.
            let at: Vec<usize> = (0..n).map_while(|i| be(b, 27 + 4 * i, 4)).map(|o| o as usize).collect();
            let kinds: Vec<&[u8]> = at.iter().map_while(|o| form(*o)).collect();
            if bundled && n > 0 && kinds.len() == n {
                let pages = kinds.iter().filter(|k| **k == b"DJVU").count();
                f.both("pages", util::counted(pages, "page", "pages"));
                page = at.iter().zip(&kinds).find(|(_, k)| **k == b"DJVU").map(|(o, _)| *o);
            } else {
                f.both("component files", util::counted(n, "component file", "component files"));
            }
        }
        b"DJVM" => f.both("kind", "multi-page"),
        b"DJVI" => f.both("kind", "shared data"),
        b"THUM" => f.both("kind", "thumbnails"),
        _ => return None,
    }
    if let Some(at) = page.filter(|at| b.get(at + 12..at + 16) == Some(b"INFO")) {
        f.kv("page size", format!("{} × {} px", be(b, at + 20, 2)?, be(b, at + 22, 2)?));
        f.kv("resolution", format!("{} dpi", le(b, at + 26, 2)?));
    }
    let mut at = 16usize;
    for _ in 0..ROWS {
        let (Some(id), Some(len)) = (b.get(at..at + 4), be(b, at + 4, 4)) else { break };
        if !id.iter().all(u8::is_ascii_alphanumeric) {
            break;
        }
        let kind = form(at).map(|k| format!(" ({})", text(k))).unwrap_or_default();
        f.part(format!("{}{kind}", text(id)), at as u64 + 8, len, "");
        at = usize::try_from(at as u64 + 8 + len + (len & 1)).ok()?;
    }
    Some(())
}

/// Compiled HTML help: the `ITSF` header.
fn chm(b: &[u8], f: &mut Facts) -> Option<()> {
    const LANGS: [(u64, &str); 14] = [
        (0x404, "Chinese, Traditional"),
        (0x407, "German"),
        (0x409, "English, United States"),
        (0x40a, "Spanish"),
        (0x40c, "French"),
        (0x410, "Italian"),
        (0x411, "Japanese"),
        (0x412, "Korean"),
        (0x413, "Dutch"),
        (0x415, "Polish"),
        (0x416, "Portuguese, Brazil"),
        (0x419, "Russian"),
        (0x804, "Chinese, Simplified"),
        (0x809, "English, United Kingdom"),
    ];
    b.strip_prefix(b"ITSF")?;
    f.both("version", format!("ITSF version {}", le(b, 4, 4)?));
    let lang = le(b, 20, 4)?;
    let name = named(&LANGS, lang).map(|n| format!(" ({n})")).unwrap_or_default();
    f.kv("language", format!("0x{lang:04x}{name}"));
    Some(())
}

/// A Microsoft Reader book: only its header's version.
fn lit(b: &[u8], f: &mut Facts) -> Option<()> {
    b.strip_prefix(b"ITOLITLS")?;
    f.both("version", format!("version {}", le(b, 8, 4)?));
    Some(())
}

/// A Parquet footer's `created_by`: the length-prefixed text around the
/// word "version" — found only when its own length says where it ends.
fn created_by(foot: &[u8]) -> Option<String> {
    const WORD: &[u8] = b" version ";
    let printable = |c: &&u8| (0x20..0x7f).contains(*c);
    let at = foot.windows(WORD.len()).rposition(|w| w == WORD)?;
    let start = at - foot[..at].iter().rev().take_while(printable).count();
    let end = at + foot[at..].iter().take_while(printable).count();
    (start.max(1)..at).find(|p| p + usize::from(foot[p - 1]) == end).map(|p| text(&foot[p..end]))
}

/// A Parquet table: the magic at both ends, the footer's length and who
/// wrote it.
fn parquet(b: &[u8], tail: &[u8], f: &mut Facts) -> Option<()> {
    b.strip_prefix(b"PAR1")?;
    let end = tail.len().checked_sub(8)?;
    match &tail[end + 4..] {
        b"PAR1" => {}
        b"PARE" => f.kv("footer", "encrypted"),
        _ => {
            f.both("footer", "missing: the file is cut or still being written");
            return None;
        }
    }
    let len = le(tail, end, 4)?;
    f.kv("footer length", util::size(len));
    let foot = &tail[end.saturating_sub(usize::try_from(len).ok()?)..end];
    f.both("written by", created_by(foot)?);
    Some(())
}

/// An Avro value: its zigzag length, then its bytes.
fn avro_bytes<'a>(b: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    let n = varint(b, at)?;
    let s = span(b, *at, n >> 1).filter(|_| n & 1 == 0)?;
    *at += s.len();
    Some(s)
}

/// An Avro container: the header's metadata map — its codec, and its
/// schema's record and field names.
fn avro(b: &[u8], f: &mut Facts) -> Option<()> {
    b.strip_prefix(b"Obj\x01")?;
    let (mut at, mut codec, mut schema) = (4usize, "none".to_string(), None);
    'map: for _ in 0..16 {
        // A block's count, zigzag: a negative one is followed by its size.
        let n = varint(b, &mut at)?;
        if n == 0 {
            break;
        }
        let n = if n & 1 == 1 {
            varint(b, &mut at)?;
            (n >> 1) + 1
        } else {
            n >> 1
        };
        for i in 0..n {
            if i as usize == ROWS {
                break 'map;
            }
            let (key, value) = (avro_bytes(b, &mut at)?, avro_bytes(b, &mut at)?);
            match key {
                b"avro.codec" if value != b"null" => codec = text(value),
                b"avro.schema" => schema = serde_json::from_slice::<serde_json::Value>(value).ok(),
                _ => {}
            }
        }
    }
    if let Some(schema) = schema {
        match schema["name"].as_str() {
            Some(name) => f.both("record", name),
            None => f.kv("schema", schema["type"].as_str().or(schema.as_str()).unwrap_or("a union or nested type")),
        }
        if let Some(fields) = schema["fields"].as_array() {
            f.lead(util::counted(fields.len(), "field", "fields"));
            let names: Vec<&str> = fields.iter().take(64).filter_map(|x| x["name"].as_str()).collect();
            f.kv("fields", names.join(", "));
        }
    }
    if codec == "none" {
        f.kv("compression", codec);
    } else {
        f.both("compression", codec);
    }
    Some(())
}

/// An ORC table: the postscript before the file's last byte, which is its
/// length.
fn orc(b: &[u8], tail: &[u8], f: &mut Facts) -> Option<()> {
    const PACK: [(u64, &str); 6] = [(0, "none"), (1, "zlib"), (2, "snappy"), (3, "LZO"), (4, "LZ4"), (5, "zstd")];
    b.strip_prefix(b"ORC")?;
    let (n, end) = (usize::from(*tail.last()?), tail.len() - 1);
    let ps = tail.get(end.checked_sub(n)?..end).filter(|ps| ps.ends_with(b"ORC"))?;
    f.kv("postscript", util::size(n as u64));
    // Protobuf: a varint tag, then a varint or a length-prefixed value.
    let mut at = 0usize;
    for _ in 0..32 {
        let Some(tag) = varint(ps, &mut at) else { break };
        let v = varint(ps, &mut at)?;
        match (tag >> 3, tag & 7) {
            (1, 0) => f.kv("footer length", util::size(v)),
            (2, 0) => f.both("compression", pick(&PACK, v, "method")),
            (_, 0) => {}
            (_, 2) => at = at.checked_add(usize::try_from(v).ok()?)?,
            _ => break,
        }
    }
    Some(())
}

const LINKS: [(u64, &str); 15] = [
    (0, "BSD loopback"),
    (1, "Ethernet"),
    (9, "PPP"),
    (101, "Raw IP"),
    (105, "IEEE 802.11"),
    (108, "OpenBSD loopback"),
    (113, "Linux cooked"),
    (127, "802.11 radiotap"),
    (189, "USB (Linux)"),
    (195, "IEEE 802.15.4"),
    (220, "USB (Linux, mmapped)"),
    (228, "Raw IPv4"),
    (229, "Raw IPv6"),
    (251, "Bluetooth LE"),
    (276, "Linux cooked v2"),
];

/// How many packets the bytes read hold: said exactly for a whole file,
/// as a floor for a longer one.
fn packets(f: &mut Facts, n: u64, whole: bool) {
    let said = if n == 1 { "1 packet".to_string() } else { format!("{n} packets") };
    f.lead(if whole { said } else { format!("{said} in the first {}", util::size(1 << 20)) });
    f.kv(if whole { "packets" } else { "packets (in the bytes read)" }, n.to_string());
}

/// A packet capture: the global header, then every record header the
/// bytes read hold — a count and the first and last times, no payload.
fn pcap(b: &[u8], size: u64, f: &mut Facts) -> Option<()> {
    let (big, nanos) = match b.get(..4)? {
        [0xa1, 0xb2, 0xc3, 0xd4] => (true, false),
        [0xd4, 0xc3, 0xb2, 0xa1] => (false, false),
        [0xa1, 0xb2, 0x3c, 0x4d] => (true, true),
        [0x4d, 0x3c, 0xb2, 0xa1] => (false, true),
        [0x0a, 0x0d, 0x0d, 0x0a] => return pcapng(b, size, f),
        _ => return None,
    };
    let n = |at: usize, len: usize| num(b, at, len, big);
    f.kv("format", format!("pcap {}.{}", n(4, 2)?, n(6, 2)?));
    f.kv("byte order", if big { "big-endian" } else { "little-endian" });
    f.kv("timestamps", if nanos { "nanoseconds" } else { "microseconds" });
    f.kv("snapshot length", format!("{} bytes", n(16, 4)?));
    let link = pick(&LINKS, n(20, 4)? & 0x0fff_ffff, "link type");
    f.kv("link type", link.clone());
    let (mut at, mut count, mut times) = (24usize, 0u64, None);
    while let (Some(secs), Some(len)) = (n(at, 4), n(at + 8, 4)) {
        let Some(next) = usize::try_from(at as u64 + 16 + len).ok().filter(|next| *next <= b.len()) else { break };
        times = Some((times.map_or(secs, |(first, _)| first), secs));
        count += 1;
        at = next;
    }
    packets(f, count, b.len() as u64 == size);
    f.lead(link);
    if let Some((first, last)) = times {
        f.kv("first packet", utc(first as i64));
        f.kv("last packet", utc(last as i64));
    }
    Some(())
}

/// A pcapng capture: the section header, each interface as a part, and a
/// count of the packet blocks in the bytes read.
fn pcapng(b: &[u8], size: u64, f: &mut Facts) -> Option<()> {
    let big = match b.get(8..12)? {
        [0x1a, 0x2b, 0x3c, 0x4d] => true,
        [0x4d, 0x3c, 0x2b, 0x1a] => false,
        _ => return None,
    };
    let n = |at: usize, len: usize| num(b, at, len, big);
    f.kv("format", format!("pcapng {}.{}", n(12, 2)?, n(14, 2)?));
    f.kv("byte order", if big { "big-endian" } else { "little-endian" });
    // The section header's options: 4 is the application that wrote it.
    let (mut at, end) = (24usize, (n(4, 4)? as usize).saturating_sub(4));
    while let (Some(code), Some(len)) = (n(at, 2), n(at + 2, 2)) {
        if code == 0 || at + 4 > end {
            break;
        }
        if code == 4 {
            f.kv("written by", text(b.get(at + 4..at + 4 + len as usize)?));
        }
        at += 4 + (len as usize).next_multiple_of(4);
    }
    let (mut at, mut count, mut links) = (0usize, 0u64, Vec::new());
    while let (Some(kind), Some(len)) = (n(at, 4), n(at + 4, 4)) {
        let Some(next) = at.checked_add(len as usize).filter(|next| len >= 12 && *next <= b.len()) else { break };
        match kind {
            1 if links.len() < ROWS => {
                let link = pick(&LINKS, n(at + 8, 2).unwrap_or(0), "link type");
                let note = format!("{link} · snapshot length {} bytes", n(at + 12, 4).unwrap_or(0));
                f.part(format!("interface {}", links.len()), at as u64, len, note);
                links.push(link);
            }
            2 | 3 | 6 => count += 1,
            // Another section may change byte order: this one ends here.
            0x0a0d_0d0a if at > 0 => break,
            _ => {}
        }
        at = next;
    }
    f.kv("interfaces", links.len().to_string());
    packets(f, count, b.len() as u64 == size);
    links.dedup();
    f.lead(links.join(", "));
    Some(())
}

/// A DICOM file: its transfer syntax, modality and image size — only
/// those three elements are ever read. Nothing that names a patient is
/// looked at, let alone shown.
fn dcm(b: &[u8], f: &mut Facts) -> Option<()> {
    const ROOT: &str = "1.2.840.10008.1.2";
    const SYNTAX: [(&str, &str); 13] = [
        ("", "Implicit VR Little Endian"),
        (".1", "Explicit VR Little Endian"),
        (".1.99", "Deflated Explicit VR Little Endian"),
        (".2", "Explicit VR Big Endian"),
        (".4.50", "JPEG Baseline"),
        (".4.51", "JPEG Extended"),
        (".4.57", "JPEG Lossless"),
        (".4.70", "JPEG Lossless (first-order prediction)"),
        (".4.80", "JPEG-LS Lossless"),
        (".4.81", "JPEG-LS Near-lossless"),
        (".4.90", "JPEG 2000 Lossless"),
        (".4.91", "JPEG 2000"),
        (".5", "RLE Lossless"),
    ];
    const UNDEFINED: u64 = 0xffff_ffff;
    if b.get(128..132)? != b"DICM" {
        return None;
    }
    let long = |vr: &[u8]| {
        matches!(
            vr,
            b"OB" | b"OD" | b"OF" | b"OL" | b"OV" | b"OW" | b"SQ" | b"SV" | b"UC" | b"UN" | b"UR" | b"UT" | b"UV"
        )
    };
    // `implicit`: the data set has no VRs. `walk`: it can be walked as it
    // lies (not deflated, not big-endian). `depth`: inside a sequence of
    // undefined length, whose elements are another object's, not this one's.
    let (mut at, mut depth, mut implicit, mut walk, mut rows) = (132usize, 0u32, false, true, None);
    for _ in 0..4096 {
        let (group, el) = (le(b, at, 2)?, le(b, at + 2, 2)?);
        if group != 2 && (!walk || (depth == 0 && group > 0x28)) {
            break;
        }
        let (len, body) = if group == 0xfffe || (implicit && group != 2) {
            (le(b, at + 4, 4)?, at + 8)
        } else {
            match b.get(at + 4..at + 6)? {
                vr if long(vr) => (le(b, at + 8, 4)?, at + 12),
                vr if vr.iter().all(u8::is_ascii_uppercase) => (le(b, at + 6, 2)?, at + 8),
                _ => break,
            }
        };
        if len == UNDEFINED {
            depth += 1;
            at = body;
            continue;
        }
        match (depth, group, el) {
            (_, 0xfffe, 0xe00d | 0xe0dd) => depth = depth.saturating_sub(1),
            (0, 2, 0x10) => {
                let uid = text(span(b, body, len)?);
                let name = uid.strip_prefix(ROOT).and_then(|rest| SYNTAX.iter().find(|(s, _)| *s == rest));
                implicit = uid == ROOT;
                walk = !matches!(uid.strip_prefix(ROOT), Some(".1.99" | ".2"));
                f.kv("transfer syntax", name.map_or(uid.clone(), |(_, n)| format!("{n} ({uid})")));
            }
            (0, 8, 0x60) => f.both("modality", text(span(b, body, len)?)),
            (0, 0x28, 0x10) => rows = le(b, body, 2),
            (0, 0x28, 0x11) => f.both("image size", format!("{} × {} px", le(b, body, 2)?, rows?)),
            _ => {}
        }
        at = body.checked_add(len as usize)?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(id: &str, b: &[u8]) -> Facts {
        facts(id, Bytes::of(b))
    }

    fn kv<'a>(f: &'a Facts, k: &str) -> &'a str {
        f.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or_else(|| panic!("no {k}: {f:?}"))
    }

    /// `bytes` with each `(offset, value)` written over it.
    fn patch(len: usize, at: &[(usize, &[u8])]) -> Vec<u8> {
        let mut b = vec![0u8; len];
        for (o, v) in at {
            b[*o..*o + v.len()].copy_from_slice(v);
        }
        b
    }

    #[test]
    fn lua_bytecode_names_its_version() {
        let f = of("luac", b"\x1bLua\x51\x00\x01\x04\x08\x04\x08\x00");
        assert_eq!(f.lead, ["Lua 5.1"]);
        assert_eq!(kv(&f, "byte order"), "little-endian");
        assert_eq!(kv(&f, "sizes"), "int 4, size_t 8, instruction 4, number 8 bytes");
        assert_eq!(of("luac", b"\x1bLua\x54\x00\x19\x93\r\n\x1a\n").lead, ["Lua 5.4"]);
        assert_eq!(of("luac", b"\x1bLua\x51").meta.len(), 1, "a cut header says its version alone");
    }

    #[test]
    fn the_office_containers_say_what_holds_them() {
        let jet = patch(32, &[(0, &[0, 1, 0, 0]), (4, b"Standard Jet DB"), (0x14, &[1])]);
        assert_eq!(of("mdb", &jet).lead, ["Jet 4 (Access 2000–2003)"]);
        let ace = patch(32, &[(0, &[0, 1, 0, 0]), (4, b"Standard ACE DB"), (0x14, &[3])]);
        assert_eq!(of("mdb", &ace).lead, ["ACE (Access 2010)"]);
        let mut zip = b"PK\x03\x04".to_vec();
        zip.extend_from_slice(&patch(22, &[(0, b"PK\x05\x06"), (10, &7u16.to_le_bytes())]));
        let f = of("vsd", &zip);
        assert_eq!((f.lead[0].as_str(), kv(&f, "members")), ("a ZIP package", "7"));
        let one =
            [0xe4, 0x52, 0x5c, 0x7b, 0x8c, 0xd8, 0xa7, 0x4d, 0xae, 0xb1, 0x53, 0x78, 0xd0, 0x29, 0x96, 0xd3, 0, 0, 0];
        assert_eq!(of("one", &one).lead, ["notebook section"]);
        // A compound file whose tables lie (a sector shift of 65535) is
        // named and no more: nothing shifts by what the file claims.
        let lying = patch(1024, &[(0, b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"), (30, &[0xff, 0xff])]);
        let f = of("pub", &lying);
        assert_eq!(f.lead, ["OLE2 compound file"]);
        assert!(f.sections.is_empty());
    }

    /// A one-sector-FAT compound file with a root and one stream.
    fn ole_sample(stream: &str) -> Vec<u8> {
        let mut b = patch(512 * 3, &[(0, b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"), (30, &[9, 0]), (32, &[6, 0])]);
        b[44..48].copy_from_slice(&1u32.to_le_bytes()); // one FAT sector
        b[48..52].copy_from_slice(&1u32.to_le_bytes()); // the directory: sector 1
        b[56..60].copy_from_slice(&4096u32.to_le_bytes());
        b[60..64].copy_from_slice(&0xffff_fffeu32.to_le_bytes()); // no mini FAT
        b[68..72].copy_from_slice(&0xffff_fffeu32.to_le_bytes()); // no DIFAT
        b[76..80].copy_from_slice(&0u32.to_le_bytes()); // the FAT: sector 0
        b[80..76 + 109 * 4].fill(0xff);
        b[512..1024].fill(0xff);
        b[512..516].copy_from_slice(&0xffff_fffdu32.to_le_bytes());
        b[516..520].copy_from_slice(&0xffff_fffeu32.to_le_bytes());
        for (i, (name, kind, size)) in [("Root Entry", 5u8, 0u64), (stream, 2, 77)].into_iter().enumerate() {
            let at = 1024 + i * 128;
            let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            b[at..at + units.len()].copy_from_slice(&units);
            b[at + 64..at + 66].copy_from_slice(&(units.len() as u16 + 2).to_le_bytes());
            b[at + 66] = kind;
            b[at + 116..at + 120].copy_from_slice(&0xffff_fffeu32.to_le_bytes());
            b[at + 120..at + 128].copy_from_slice(&size.to_le_bytes());
        }
        b
    }

    #[test]
    fn a_compound_file_lists_its_streams() {
        let f = of("pub", &ole_sample("\u{5}SummaryInformation"));
        assert_eq!(f.lead, ["OLE2 compound file", "1 stream"]);
        assert_eq!((f.sections[0].name.as_str(), f.sections[0].size), ("SummaryInformation", 77));
    }

    /// A bundled two-page DjVu: the directory, then each page's form.
    fn djvu_sample() -> Vec<u8> {
        let mut b = b"AT&TFORM\0\0\0\0DJVMDIRM\0\0\0\x0b\x81\0\x02".to_vec();
        b.extend_from_slice(&[0, 0, 0, 36, 0, 0, 0, 66, 0]); // offsets, then padding
        for _ in 0..2 {
            b.extend_from_slice(b"FORM\0\0\0\x16DJVUINFO\0\0\0\x0a");
            b.extend_from_slice(&[0x09, 0xf6, 0x0c, 0xe4, 24, 0, 0x2c, 0x01, 22, 1]);
        }
        b
    }

    #[test]
    fn a_djvu_counts_its_pages() {
        let f = of("djvu", &djvu_sample());
        assert_eq!(f.lead, ["2 pages"]);
        assert_eq!((kv(&f, "page size"), kv(&f, "resolution")), ("2550 × 3300 px", "300 dpi"));
        assert_eq!(
            f.sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["DIRM", "FORM (DJVU)", "FORM (DJVU)"]
        );
        // Cut before its second page: the directory's count is all it says.
        assert_eq!(of("djvu", &djvu_sample()[..70]).lead, ["2 component files"]);
        let one = b"AT&TFORM\0\0\0\x16DJVUINFO\0\0\0\x0a\0\x64\0\xc8\x18\0\x96\0\x16\x01";
        let f = of("djvu", one);
        assert_eq!((f.lead[0].as_str(), kv(&f, "page size")), ("single page", "100 × 200 px"));
    }

    fn parquet_sample() -> Vec<u8> {
        let by = b"parquet-cpp-arrow version 14.0.1";
        let mut b = b"PAR1data".to_vec();
        b.extend_from_slice(&[0x15, 2, 0x28, by.len() as u8]);
        b.extend_from_slice(by);
        b.extend_from_slice(&[0x19, 0]);
        b.extend_from_slice(&(by.len() as u32 + 6).to_le_bytes());
        b.extend_from_slice(b"PAR1");
        b
    }

    fn avro_sample() -> Vec<u8> {
        let schema = br#"{"type":"record","name":"User","fields":[{"name":"id","type":"long"},{"name":"email","type":"string"}]}"#;
        let mut b = b"Obj\x01\x04\x14avro.codec\x0csnappy\x16avro.schema".to_vec();
        b.extend_from_slice(&[((schema.len() * 2) & 0x7f) as u8 | 0x80, ((schema.len() * 2) >> 7) as u8]);
        b.extend_from_slice(schema);
        b.extend_from_slice(&[0; 17]);
        b
    }

    #[test]
    fn the_table_formats_say_who_wrote_them_and_what_they_hold() {
        let f = of("parquet", &parquet_sample());
        assert_eq!(f.lead, ["parquet-cpp-arrow version 14.0.1"]);
        assert_eq!(kv(&f, "footer length"), "38 B");
        assert_eq!(of("parquet", b"PAR1 no footer yet").lead, ["missing: the file is cut or still being written"]);

        let f = of("avro", &avro_sample());
        assert_eq!(f.lead, ["User", "2 fields", "snappy"]);
        assert_eq!(kv(&f, "fields"), "id, email");

        let mut orc = b"ORC data ".to_vec();
        orc.extend_from_slice(&[0x08, 0xac, 0x02, 0x10, 0x05, 0x22, 0x02, 0x00, 0x0c, 0x82, 0xf4, 0x03, 0x03]);
        orc.extend_from_slice(b"ORC\x10");
        let f = of("orc", &orc);
        assert_eq!(f.lead, ["zstd"]);
        assert_eq!((kv(&f, "footer length"), kv(&f, "postscript")), ("300 B", "16 B"));
        assert!(of("orc", b"ORC\0\0\0\0").meta.is_empty(), "no postscript, no facts");
    }

    fn pcap_sample() -> Vec<u8> {
        let mut b =
            patch(24, &[(0, &[0xd4, 0xc3, 0xb2, 0xa1]), (4, &[2, 0, 4, 0]), (16, &[0xff, 0xff, 0, 0]), (20, &[1])]);
        for secs in [1_796_376_600u32, 1_796_376_660] {
            b.extend_from_slice(&secs.to_le_bytes());
            b.extend_from_slice(&[0, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0, 1, 2, 3, 4]);
        }
        b
    }

    fn pcapng_sample() -> Vec<u8> {
        let mut b = Vec::new();
        let mut block = |kind: u32, body: &[u8]| {
            let len = body.len() as u32 + 12;
            b.extend_from_slice(&kind.to_le_bytes());
            b.extend_from_slice(&len.to_le_bytes());
            b.extend_from_slice(body);
            b.extend_from_slice(&len.to_le_bytes());
        };
        block(0x0a0d_0d0a, b"\x4d\x3c\x2b\x1a\x01\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff\x04\0\x07\0dumpcap\0\0\0\0\0");
        block(1, &[1, 0, 0, 0, 0, 0, 4, 0]);
        block(6, &[0; 20]);
        block(6, &[0; 20]);
        b
    }

    #[test]
    fn a_capture_counts_its_packets() {
        let f = of("pcap", &pcap_sample());
        assert_eq!(f.lead, ["2 packets", "Ethernet"]);
        assert_eq!((kv(&f, "format"), kv(&f, "timestamps")), ("pcap 2.4", "microseconds"));
        assert_eq!(
            (kv(&f, "first packet"), kv(&f, "last packet")),
            ("2026-12-04 09:30:00 UTC", "2026-12-04 09:31:00 UTC")
        );
        // A longer file than the bytes read: the count is a floor, and says so.
        let b = pcap_sample();
        let f = facts("pcap", Bytes { head: &b, tail: &[], size: 1 << 30 });
        assert_eq!(f.lead[0], "2 packets in the first 1.0 MB");
        // A record that claims more than the file holds ends the walk.
        let mut lying = pcap_sample();
        lying[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(kv(&of("pcap", &lying), "packets"), "0");

        let f = of("pcap", &pcapng_sample());
        assert_eq!(f.lead, ["2 packets", "Ethernet"]);
        assert_eq!((kv(&f, "format"), kv(&f, "written by"), kv(&f, "interfaces")), ("pcapng 1.0", "dumpcap", "1"));
        assert_eq!(f.sections[0].note, "Ethernet · snapshot length 262144 bytes");
    }

    /// A DICOM file with a patient's name in it, as real ones have.
    fn dcm_sample(syntax: &str) -> Vec<u8> {
        let mut b = patch(132, &[(128, b"DICM")]);
        let el = |b: &mut Vec<u8>, group: u16, el: u16, vr: &[u8], v: &[u8]| {
            b.extend_from_slice(&group.to_le_bytes());
            b.extend_from_slice(&el.to_le_bytes());
            if group != 2 && syntax == "1.2.840.10008.1.2" {
                b.extend_from_slice(&(v.len() as u32).to_le_bytes());
            } else {
                b.extend_from_slice(vr);
                b.extend_from_slice(&(v.len() as u16).to_le_bytes());
            }
            b.extend_from_slice(v);
        };
        el(&mut b, 2, 0x10, b"UI", syntax.as_bytes());
        el(&mut b, 8, 0x60, b"CS", b"CT");
        el(&mut b, 0x10, 0x10, b"PN", b"DOE^JANE");
        el(&mut b, 0x10, 0x20, b"LO", b"ID1234");
        el(&mut b, 0x28, 0x10, b"US", &512u16.to_le_bytes());
        el(&mut b, 0x28, 0x11, b"US", &256u16.to_le_bytes());
        b
    }

    #[test]
    fn a_dicom_says_its_image_and_never_its_patient() {
        for (uid, name) in
            [("1.2.840.10008.1.2.1", "Explicit VR Little Endian"), ("1.2.840.10008.1.2", "Implicit VR Little Endian")]
        {
            let f = of("dcm", &dcm_sample(uid));
            assert_eq!(f.lead, ["CT", "256 × 512 px"], "{uid}");
            assert_eq!(kv(&f, "transfer syntax"), format!("{name} ({uid})"));
            let said = format!("{f:?}");
            assert!(!said.contains("DOE") && !said.contains("ID1234"), "a patient is never shown: {said}");
        }
        // A deflated data set is not walked: its syntax is all that is said.
        let f = of("dcm", &dcm_sample("1.2.840.10008.1.2.1.99"));
        assert_eq!((f.meta.len(), f.lead.len()), (1, 0));
        assert!(of("dcm", &[0u8; 200]).meta.is_empty());
    }

    /// A sequence of undefined length holds another object's elements: its
    /// modality is not this file's.
    #[test]
    fn a_dicom_sequence_is_not_the_file_s_own_elements() {
        let mut b = patch(132, &[(128, b"DICM")]);
        b.extend_from_slice(b"\x08\0\x40\x11SQ\0\0\xff\xff\xff\xff\xfe\xff\0\xe0\xff\xff\xff\xff");
        b.extend_from_slice(b"\x08\0\x60\0CS\x02\0MR\xfe\xff\x0d\xe0\0\0\0\0\xfe\xff\xdd\xe0\0\0\0\0");
        b.extend_from_slice(b"\x28\0\x10\0US\x02\0\x08\0\x28\0\x11\0US\x02\0\x10\0");
        assert_eq!(of("dcm", &b).lead, ["16 × 8 px"]);
    }

    #[test]
    fn unknown_bytes_get_one_honest_hint() {
        assert_eq!(hint(&[]), Some("empty"));
        assert_eq!(hint(&[0u8; 4096]), Some("mostly zero"));
        assert_eq!(hint(b"plain words in a file nobody named"), Some("has readable strings"));
        // A flat spread of every byte value: what compression leaves.
        let mut x = 1u32;
        let noise: Vec<u8> = (0..8192)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect();
        assert_eq!(hint(&noise), Some("looks compressed or encrypted"));
        assert_eq!(hint(&[0xea; 64]), None);
    }

    /// Every reader, on every prefix of a file it knows and on that file
    /// with each byte in turn turned to 0xff: fewer facts, never a panic.
    #[test]
    fn no_reader_panics_on_a_cut_or_lying_file() {
        let samples: Vec<(&str, Vec<u8>)> = vec![
            ("luac", b"\x1bLua\x51\x00\x01\x04\x08\x04\x08\x00".to_vec()),
            ("pub", ole_sample("Contents")),
            ("djvu", djvu_sample()),
            ("parquet", parquet_sample()),
            ("avro", avro_sample()),
            ("pcap", pcap_sample()),
            ("pcap", pcapng_sample()),
            ("dcm", dcm_sample("1.2.840.10008.1.2.1")),
            ("dcm", dcm_sample("1.2.840.10008.1.2")),
        ];
        for (id, b) in &samples {
            for cut in 0..=b.len() {
                of(id, &b[..cut]);
            }
            for at in 0..b.len() {
                let mut lying = b.clone();
                lying[at] = 0xff;
                of(id, &lying);
            }
        }
        // Each magic over bytes that say nothing true, at every length.
        let magics: [(&str, &[u8]); 5] = [
            ("3dm", b"3D Geometry File Format "),
            ("chm", b"ITSF"),
            ("lit", b"ITOLITLS"),
            ("orc", b"ORC"),
            ("mdb", b"\0\x01\0\0Standard Jet DB"),
        ];
        for (id, magic) in magics {
            for fill in [0u8, 0xff, 0x41] {
                let mut b = magic.to_vec();
                b.resize(1100, fill);
                for cut in 0..=b.len() {
                    of(id, &b[..cut]);
                }
            }
        }
    }
}
