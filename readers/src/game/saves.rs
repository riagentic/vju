//! Saves, worlds and patches: what a game wrote, and what changes one.

mod minecraft;
mod patch;
#[cfg(test)]
mod tests;

use super::{Src, ascii, be, get, le, table, valid};
use crate::schema::{Body, Doc, utc};
use crate::sig::Hit;
use crate::util;

/// A place in some bytes, read field by field; a field past the end is
/// `None` and moves nothing.
pub(super) struct Cur<'a> {
    pub b: &'a [u8],
    pub at: usize,
}

impl<'a> Cur<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, at: 0 }
    }

    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = get(self.b, self.at, n)?;
        self.at += n;
        Some(s)
    }

    pub fn le(&mut self, n: usize) -> Option<u64> {
        let v = le(self.b, self.at, n)?;
        self.at += n;
        Some(v)
    }

    pub fn be(&mut self, n: usize) -> Option<u64> {
        let v = be(self.b, self.at, n)?;
        self.at += n;
        Some(v)
    }
}

/// By signature: the file's first bytes (up to 1 MB).
pub(super) fn magic(head: &[u8]) -> Option<Hit> {
    patch::magic(head).or_else(|| minecraft::magic(head)).or_else(|| match head {
        [0x55, 0xaa, 0x55, 0xaa, ..] if d2s_sized(head) => Some(("d2s", "Diablo II save header")),
        [b'D', b'B', b'P', b'F', 1..=3, 0, 0, 0, 0..=9, 0, 0, 0, ..] if head.len() >= 96 => {
            Some(("dbpf", "DBPF header"))
        }
        [b'O', b'T', b'T', b'D' | b'N' | b'Z' | b'X' | b'S', _, _, 0, 0, ..]
            if (1..=2000).contains(&be(head, 4, 2).unwrap_or(0)) =>
        {
            Some(("openttd-save", "OpenTTD savegame tag"))
        }
        [_, _, 0, 0, b'r', b'e', b'l', b'o', b'g', b'i', b'c', 2, ..] => {
            Some(("terraria-world", "Terraria world header"))
        }
        _ if gen3_slot(head).is_some() => Some(("pokemon-gen3-save", "14 signed save sections")),
        _ => None,
    })
}

/// A closer look at what the core named `id`.
pub(super) fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "gzip" => minecraft::refine(id, head),
        _ => None,
    }
}

/// A ZIP the core could not name, by its members' names.
pub(super) fn zip(names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    minecraft::zip(names)
}

/// A text file with no core lead; `true` marks a weak one.
pub(super) fn text(text: &str) -> Option<(Hit, bool)> {
    patch::text(text)
}

/// The view of a file of format `id`; `None` when the id is not this
/// module's.
pub(super) fn read(id: &str, src: &Src) -> Option<Result<Doc, String>> {
    if let Some(doc) = patch::read(id, src) {
        return Some(doc);
    }
    let plain: fn(&Src, Doc) -> Option<Doc> = match id {
        "nbt" | "mc-level" | "mc-servers" | "mc-schematic" | "mc-litematic" | "mc-player" => {
            return Some(minecraft::nbt(src, id));
        }
        "mc-region" => return Some(minecraft::region(src)),
        "mc-world" | "mc-pack" => return Some(minecraft::archive(src, id)),
        "nbs" => return Some(minecraft::nbs(src)),
        "d2s" => d2s,
        "dbpf" => dbpf,
        "openttd-save" => openttd,
        "terraria-world" => terraria,
        "pokemon-gen3-save" => gen3,
        _ => return None,
    };
    let unread = || src.bytes_view(src.doc(id).note("its header does not read as this format"));
    Some(Ok(plain(src, src.doc(id)).unwrap_or_else(unread)))
}

/// `doc`, its summary led by the label and then `facts`.
fn led(doc: Doc, facts: &[String]) -> Doc {
    let lead: Vec<&str> = std::iter::once(doc.summary.as_str()).chain(facts.iter().map(String::as_str)).collect();
    let lead = lead.join(" · ");
    doc.summary(lead)
}

/// Whether a Diablo II save's size field is the size of the file in hand.
fn d2s_sized(head: &[u8]) -> bool {
    le(head, 8, 4).is_some_and(|n| n >= 335 && (n as usize == head.len() || head.len() >= 1 << 20)) || {
        // Before 1.09 the header held no size: the version says so.
        matches!(le(head, 4, 4), Some(71 | 87 | 89)) && head.len() >= 130
    }
}

fn d2s(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    let version = le(b, 4, 4)?;
    let release = match version {
        71 => "1.00 to 1.06",
        87 => "1.07 or 1.08 (expansion)",
        89 => "1.08",
        92 => "1.09",
        96 => "1.10 to 1.14",
        97.. => "Resurrected",
        _ => "unknown",
    };
    let doc = doc.meta("version", format!("{version} ({release})"));
    if version < 92 {
        return Some(led(doc.note("a save from before 1.09: its header is laid out differently and is not read"), &[]));
    }
    let h = get(b, 0, 172)?;
    // Resurrected moved the name out of its 16 bytes.
    let name = match ascii(&h[20..36]) {
        n if n.is_empty() && version >= 98 => {
            get(b, 267, 48).map(|n| util::decode(&n[..n.iter().position(|c| *c == 0).unwrap_or(48)]).0)?
        }
        n => n,
    };
    const CLASSES: [&str; 7] = ["Amazon", "Sorceress", "Necromancer", "Paladin", "Barbarian", "Druid", "Assassin"];
    let class = CLASSES.get(usize::from(h[40])).copied().unwrap_or("unknown class");
    let (status, level) = (h[36], h[43]);
    let flags: Vec<&str> = [(0x04, "hardcore"), (0x08, "has died"), (0x20, "expansion"), (0x40, "ladder")]
        .iter()
        .filter(|(bit, _)| status & bit != 0)
        .map(|(_, n)| *n)
        .collect();
    let mut doc = doc.meta("name", &name).meta("class", class).meta("level", level.to_string());
    if !flags.is_empty() {
        doc = doc.meta("character", flags.join(", "));
    }
    // One byte per difficulty: the one in play has its top bit set.
    let playing = ["normal", "nightmare", "hell"]
        .iter()
        .zip(&h[168..171])
        .find(|(_, v)| **v & 0x80 != 0)
        .map(|(n, v)| format!("{n}, act {}", (v & 7) + 1));
    if let Some(p) = playing {
        doc = doc.meta("playing", p);
    }
    if let Some(t) = le(h, 48, 4).filter(|t| *t > 0) {
        doc = doc.meta("last played", utc(t as i64));
    }
    let size = le(h, 8, 4)?;
    doc = doc.meta(
        "size in header",
        format!("{size} B ({})", if size == src.size { "the file's" } else { "not the file's" }),
    );
    // The checksum: every byte added to the sum rotated left by one, the
    // checksum's own four bytes taken as zero.
    let stored = le(h, 12, 4)?;
    if src.whole() {
        let sum = b.iter().enumerate().fold(0u32, |sum, (i, c)| {
            sum.rotate_left(1).wrapping_add(if (12..16).contains(&i) { 0 } else { u32::from(*c) })
        });
        let ok = u64::from(sum) == stored;
        doc = doc.meta("checksum", format!("{stored:08x} ({})", valid(ok)));
        if !ok {
            doc = doc.note("the checksum does not match the file's bytes: the game would refuse this save");
        }
    }
    Some(led(doc.body(Body::None), &[name, format!("level {level} {class}")]))
}

fn dbpf(src: &Src, doc: Doc) -> Option<Doc> {
    let h = get(&src.head, 0, 96)?;
    let (major, minor) = (le(h, 4, 4)?, le(h, 8, 4)?);
    let used = match (major, minor) {
        (1, 0) => "likely SimCity 4 or The Sims Online",
        (1, _) => "likely The Sims 2",
        (2, 0) => "likely Spore or The Sims 3",
        (2, _) => "likely The Sims 4",
        _ => "an unknown game",
    };
    let (count, size) = (le(h, 36, 4)?, le(h, 44, 4)?);
    let at = if major >= 2 { le(h, 64, 8).filter(|o| *o > 0).or(le(h, 40, 4))? } else { le(h, 40, 4)? };
    let mut doc = doc.meta("version", format!("{major}.{minor}")).meta("used by", used);
    if major == 1 {
        for (k, at) in [("created", 24), ("modified", 28)] {
            if let Some(t) = le(h, at, 4).filter(|t| *t > 0) {
                doc = doc.meta(k, utc(t as i64));
            }
        }
    }
    doc = doc.meta("resources", count.to_string()).meta("index", format!("{} at {at}", util::size(size)));
    // The index: one record per resource, its type first. Version 2
    // says once whatever all records share.
    let index = usize::try_from(size).ok().filter(|n| *n as u64 <= super::WHOLE).and_then(|n| src.at(at, n));
    let types: Option<Vec<u32>> = index.as_ref().and_then(|ix| {
        let n = usize::try_from(count).ok().filter(|n| *n > 0)?;
        if major == 1 {
            let entry = ix.len() / n;
            (ix.len().is_multiple_of(n) && matches!(entry, 20 | 24))
                .then(|| ix.chunks_exact(entry).map(|e| le(e, 0, 4).unwrap_or(0) as u32).collect())
        } else {
            let flags = le(ix, 0, 4)?;
            let shared = (flags & 7).count_ones() as usize;
            let entry = 4 * (3 - shared) + 20;
            let body =
                get(ix, 4 + 4 * shared, n.checked_mul(entry)?).filter(|_| ix.len() == 4 + 4 * shared + n * entry)?;
            Some(if flags & 1 != 0 {
                vec![le(ix, 4, 4)? as u32; n]
            } else {
                body.chunks_exact(entry).map(|e| le(e, 0, 4).unwrap_or(0) as u32).collect()
            })
        }
    });
    let doc = led(doc, &[format!("version {major}.{minor}"), util::counted(count as usize, "resource", "resources")]);
    Some(match types {
        Some(types) => {
            let mut counts = std::collections::HashMap::new();
            types.iter().for_each(|t| *counts.entry(*t).or_insert(0usize) += 1);
            let mut rows: Vec<(u32, usize)> = counts.into_iter().collect();
            rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let doc = doc.meta("resource types", rows.len().to_string());
            doc.body(table(
                &["type id", "resources"],
                rows.iter().map(|(t, n)| vec![format!("{t:08X}"), n.to_string()]).collect(),
            ))
        }
        None if count == 0 => doc.body(Body::None),
        None => doc
            .note("the index is outside the file or of a layout not read: its resources are not counted by type")
            .body(Body::None),
    })
}

fn openttd(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    let packing = match get(b, 0, 4)? {
        b"OTTD" => "LZO",
        b"OTTN" => "none",
        b"OTTZ" => "zlib",
        b"OTTX" => "LZMA",
        b"OTTS" => "Zstandard",
        _ => return None,
    };
    let version = be(b, 4, 2)?;
    let doc = doc.meta("savegame version", version.to_string()).meta("compression", packing);
    Some(led(doc.body(Body::None), &[format!("savegame version {version}"), format!("{packing} compression")]))
}

fn terraria(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    let version = le(b, 0, 4)?;
    // A string: its length in 7-bit groups, then UTF-8.
    fn string(c: &mut Cur) -> Option<String> {
        let (mut n, mut shift) = (0usize, 0);
        loop {
            let x = c.le(1)? as usize;
            n |= (x & 0x7f) << shift;
            shift += 7;
            if x & 0x80 == 0 || shift > 21 {
                break;
            }
        }
        Some(String::from_utf8_lossy(c.take(n)?).into_owned())
    }
    let mut c = Cur::new(b);
    let mut doc = doc.meta("version", version.to_string());
    if get(b, 4, 7) == Some(b"relogic") {
        if b.get(11) != Some(&2) {
            return None;
        }
        doc = doc.meta("revision", le(b, 12, 4)?.to_string());
        let sections = le(b, 24, 2)?;
        doc = doc.meta("sections", sections.to_string());
        c.at = usize::try_from(le(b, 26, 4).filter(|_| sections > 0)?).ok()?;
    } else if (1..135).contains(&version) {
        c.at = 4;
    } else {
        return None;
    }
    let name = string(&mut c).filter(|n| !n.is_empty() && !n.chars().any(char::is_control))?;
    doc = doc.meta("world name", &name);
    let mut facts = vec![name];
    // The fields between the name and the size came one release at a time.
    let rest = (|| {
        let seed = match version {
            179 => Some(c.le(4)?.to_string()),
            180.. => Some(string(&mut c)?),
            _ => None,
        };
        if version >= 179 {
            c.le(8)?;
        }
        if version >= 181 {
            c.take(16)?;
        }
        c.le(4)?;
        c.take(16)?;
        let (height, width) = (c.le(4)?, c.le(4)?);
        ((100..=20_000).contains(&height) && (100..=20_000).contains(&width)).then_some((seed, width, height))
    })();
    if let Some((seed, width, height)) = rest {
        if let Some(seed) = seed.filter(|s| !s.is_empty()) {
            doc = doc.meta("seed", seed);
        }
        let class = match (width, height) {
            (4200, 1200) => " (small)",
            (6400, 1800) => " (medium)",
            (8400, 2400) => " (large)",
            _ => "",
        };
        doc = doc.meta("world size", format!("{width} × {height} tiles{class}"));
        facts.push(format!("{width} × {height} tiles"));
    }
    Some(led(doc.body(Body::None), &facts))
}

/// The bytes of each section of a Generation III save that its checksum
/// covers, by section id.
const GEN3_SIZES: [usize; 14] = [3884, 3968, 3968, 3968, 3848, 3968, 3968, 3968, 3968, 3968, 3968, 3968, 3968, 2000];
const GEN3_MARK: u64 = 0x0801_2025;

/// A save slot (0 or 1) whose 14 sections all carry the signature and
/// 14 different ids: the one saved last, when both do.
fn gen3_slot(b: &[u8]) -> Option<usize> {
    if !(0x2_0000..=0x2_0010).contains(&b.len()) {
        return None;
    }
    let index = |slot: usize| {
        let base = slot * 0xe000;
        let mut seen = 0u16;
        for s in 0..14 {
            let at = base + s * 0x1000;
            let id = le(b, at + 0xff4, 2)?;
            if id >= 14 || le(b, at + 0xff8, 4)? != GEN3_MARK {
                return None;
            }
            seen |= 1 << id;
        }
        (seen == 0x3fff).then(|| le(b, base + 0xffc, 4)).flatten()
    };
    match (index(0), index(1)) {
        (Some(a), Some(z)) => Some(usize::from(z > a)),
        (Some(_), None) => Some(0),
        (None, Some(_)) => Some(1),
        (None, None) => None,
    }
}

fn gen3(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    let slot = gen3_slot(b)?;
    let (mut good, mut trainer) = (0, None);
    for s in 0..14 {
        let sec = get(b, slot * 0xe000 + s * 0x1000, 0x1000)?;
        let id = le(sec, 0xff4, 2)? as usize;
        // The checksum: the covered bytes as 32-bit words, summed, the
        // sum's two halves added.
        let sum =
            sec[..GEN3_SIZES[id]].as_chunks::<4>().0.iter().fold(0u32, |s, w| s.wrapping_add(u32::from_le_bytes(*w)));
        good += usize::from(u64::from((sum >> 16).wrapping_add(sum) as u16) == le(sec, 0xff6, 2)?);
        if id == 0 {
            trainer = Some(sec);
        }
    }
    let t = trainer?;
    let name: Option<String> = t[..8]
        .iter()
        .take_while(|c| **c != 0xff)
        .map(|c| match c {
            0xbb..=0xd4 => Some(char::from(b'A' + (c - 0xbb))),
            0xd5..=0xee => Some(char::from(b'a' + (c - 0xd5))),
            0xa1..=0xaa => Some(char::from(b'0' + (c - 0xa1))),
            0x00 => Some(' '),
            0xab => Some('!'),
            0xac => Some('?'),
            0xad => Some('.'),
            0xae => Some('-'),
            _ => None,
        })
        .collect();
    let name = name.unwrap_or_else(|| "(not in the Western letter set)".into());
    let game = match le(t, 0xac, 4)? {
        0 => "Ruby or Sapphire",
        1 => "FireRed or LeafGreen",
        _ => "Emerald",
    };
    let time = format!("{}:{:02}:{:02}", le(t, 0xe, 2)?, t[0x10], t[0x11]);
    let mut doc = doc
        .meta("game", format!("{game} (by its game code field)"))
        .meta("trainer name", &name)
        .meta("gender", if t[8] == 0 { "boy" } else { "girl" })
        .meta("trainer id", le(t, 0xa, 2)?.to_string())
        .meta("play time", &time)
        .meta("save slot", format!("{} (save number {})", ["A", "B"][slot], le(b, slot * 0xe000 + 0xffc, 4)?))
        .meta("section checksums", format!("{good} of 14 valid"));
    if good < 14 {
        doc = doc.note("a section's checksum does not match: the game would fall back to the other slot");
    }
    Some(led(doc.body(Body::None), &[game.to_string(), name, format!("played {time}")]))
}
