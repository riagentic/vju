//! Amiga: a floppy image's volume and root directory, and an
//! executable's hunks.

use crate::game::{Src, be, get, valid};
use crate::schema::{Body, Doc, Section, utc};
use crate::sig::Hit;
use crate::util;

/// A double- or high-density floppy, in bytes.
const SIZES: [u64; 2] = [901_120, 1_802_240];

pub(super) fn magic(b: &[u8]) -> Option<Hit> {
    if b.starts_with(&[0, 0, 3, 0xf3]) && hunks(b).is_some() {
        return Some(("amiga-hunk", "Amiga hunk header"));
    }
    // The head is at most 1 MB: a double-density disk whole, or the
    // start of a high-density one.
    let sized = b.len() as u64 == SIZES[0] || b.len() == 1 << 20;
    (sized && b.starts_with(b"DOS") && b[3] <= 7).then_some(("adf", "an Amiga floppy's size and DOS boot block"))
}

/// A block's 32-bit words summed (the checksum field included): zero
/// for a block whose checksum holds.
fn block_sum(block: &[u8]) -> u32 {
    block.as_chunks::<4>().0.iter().fold(0u32, |s, w| s.wrapping_add(u32::from_be_bytes(*w)))
}

/// The boot block's sum, carries added back in: all ones when it holds.
fn boot_sum(boot: &[u8]) -> u32 {
    boot.as_chunks::<4>().0.iter().fold(0u32, |s, w| {
        let (sum, carry) = s.overflowing_add(u32::from_be_bytes(*w));
        sum.wrapping_add(u32::from(carry))
    })
}

/// A block's name: a length byte, then up to 30 Latin-1 characters.
fn name(block: &[u8]) -> String {
    let n = usize::from(block[432]).min(30);
    block[433..433 + n].iter().map(|c| char::from(*c)).collect()
}

/// Days since 1978, minutes and ticks (a fiftieth of a second) as a date.
fn stamp(block: &[u8], at: usize) -> String {
    let (days, mins, ticks) =
        (be(block, at, 4).unwrap_or(0), be(block, at + 4, 4).unwrap_or(0), be(block, at + 8, 4).unwrap_or(0));
    if days > 100_000 || mins >= 1440 {
        return String::new();
    }
    utc((252_460_800 + days * 86_400 + mins * 60 + ticks / 50) as i64).trim_end_matches(" UTC").to_string()
}

pub(super) fn adf(src: &Src) -> Doc {
    let doc = src.doc("adf");
    let Some(boot) = src.at(0, 1024) else {
        return src.bytes_view(doc.note("shorter than a boot block"));
    };
    let density = match src.size {
        901_120 => "double density (880 KB)",
        1_802_240 => "high density (1.76 MB)",
        _ => "",
    };
    let mut doc = if density.is_empty() {
        doc.note("not the size of an Amiga floppy (880 KB or 1.76 MB): the root block is looked for in its middle all the same")
    } else {
        doc.meta("disk", density)
    };
    if !boot.starts_with(b"DOS") || boot[3] > 7 {
        let doc = doc.meta("filesystem", "none (no DOS boot block)");
        let doc =
            doc.note("no AmigaDOS boot block: a disk in a loader's own format (many games), its files not listed");
        return doc.summary("Amiga disk image · no AmigaDOS filesystem").body(Body::None);
    }
    let flags = boot[3];
    let fs = format!(
        "{}{}{}",
        if flags & 1 != 0 { "FFS (Fast File System)" } else { "OFS (Old File System)" },
        if flags & 2 != 0 { ", international" } else { "" },
        if flags & 4 != 0 { ", directory cache" } else { "" }
    );
    doc = doc.meta("filesystem", &fs);
    let bootable = boot_sum(&boot) == 0xffff_ffff;
    doc = doc.meta("boot block checksum", format!("{:08x} ({})", be(&boot, 4, 4).unwrap_or(0), valid(bootable)));
    doc = doc.meta(
        "bootable",
        if bootable && boot[12..].iter().any(|c| *c != 0) { "yes (boot code present)" } else { "no" },
    );
    // The root block lies in the middle of the disk.
    let blocks = src.size / 512;
    let root = src.at(blocks / 2 * 512, 512).filter(|r| be(r, 0, 4) == Some(2) && be(r, 508, 4) == Some(1));
    let Some(root) = root else {
        return doc
            .summary(format!("Amiga disk image · {fs}"))
            .note("no root block in the middle of the disk: its files are not listed")
            .body(Body::None);
    };
    let volume = name(&root);
    doc = doc
        .meta("volume", &volume)
        .meta("root block checksum", valid(block_sum(&root) == 0))
        .meta("created", stamp(&root, 484))
        .meta("last changed", stamp(&root, 472));
    // The root's hash table: 72 chains of header blocks.
    let (mut rows, mut seen, mut bad) = (Vec::new(), std::collections::HashSet::new(), 0usize);
    for slot in 0..72 {
        let mut at = be(&root, 24 + slot * 4, 4).unwrap_or(0);
        while at != 0 && at < blocks && seen.insert(at) && rows.len() < 4096 {
            let Some(h) = src.at(at * 512, 512).filter(|h| be(h, 0, 4) == Some(2)) else {
                bad += 1;
                break;
            };
            let kind = match be(&h, 508, 4).unwrap_or(0) as u32 as i32 {
                -3 => "file",
                2 => "folder",
                3 => "soft link",
                -4 => "hard link (file)",
                4 => "hard link (folder)",
                _ => "unknown",
            };
            let size = if kind == "file" { be(&h, 324, 4).unwrap_or(0).to_string() } else { String::new() };
            rows.push(vec![name(&h), kind.to_string(), size, stamp(&h, 420)]);
            at = be(&h, 496, 4).unwrap_or(0);
        }
    }
    rows.sort_by(|a, b| a[0].to_lowercase().cmp(&b[0].to_lowercase()));
    if bad > 0 {
        doc = doc.note(format!("{} of the root's chains point at no header block: the disk is damaged", bad));
    }
    let lead = format!(
        "Amiga disk image · {volume} · {} · {}",
        if flags & 1 != 0 { "FFS" } else { "OFS" },
        util::counted(rows.len(), "entry", "entries")
    );
    doc.meta("root entries", rows.len().to_string())
        .summary(lead)
        .body(super::rows_or_none(&["name", "kind", "size", "changed"], rows))
}

/// An executable's hunks as its header counts them: their sizes in the
/// file's own table, and where the first one starts.
fn hunks(b: &[u8]) -> Option<(Vec<u64>, usize)> {
    let mut at = 4;
    // Resident library names: none since Kickstart 2, but each is skipped.
    loop {
        let n = be(b, at, 4)?;
        at += 4;
        if n == 0 {
            break;
        }
        at = at.checked_add(usize::try_from(n).ok().filter(|n| *n < 64)? * 4)?;
    }
    let (count, first, last) = (be(b, at, 4)?, be(b, at + 4, 4)?, be(b, at + 8, 4)?);
    let n = last.checked_sub(first)? + 1;
    if count == 0 || count > 1 << 16 || n > count {
        return None;
    }
    let sizes = (0..n as usize).map(|i| be(b, at + 12 + i * 4, 4)).collect::<Option<Vec<u64>>>()?;
    Some((sizes, at + 12 + n as usize * 4))
}

pub(super) fn hunk(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("amiga-hunk"));
    let Some((sizes, mut at)) = hunks(b).filter(|_| b.starts_with(&[0, 0, 3, 0xf3])) else {
        return src.bytes_view(doc.note("no hunk header (0x3F3) with a table of sizes"));
    };
    // Each hunk's kind is said where its content starts.
    let mut kinds = vec![""; sizes.len()];
    let (mut i, mut symbols, mut debug, mut steps) = (0usize, false, false, 0);
    while let (Some(id), true) = (be(b, at, 4), steps < 100_000) {
        steps += 1;
        at += 4;
        let longs = |at: usize| be(b, at, 4).and_then(|n| usize::try_from(n & 0x3fff_ffff).ok()?.checked_mul(4));
        let next = match id & 0x3fff_ffff {
            kind @ (0x3e9 | 0x3ea | 0x3f1) => {
                match (kind, kinds.get_mut(i)) {
                    (0x3e9, Some(k)) => *k = "code",
                    (0x3ea, Some(k)) => *k = "data",
                    (0x3f1, _) => debug = true,
                    _ => {}
                }
                longs(at).and_then(|n| at.checked_add(4 + n))
            }
            0x3eb => {
                if let Some(k) = kinds.get_mut(i) {
                    *k = "bss";
                }
                Some(at + 4)
            }
            0x3ec => (|| {
                let mut at = at;
                loop {
                    let n = longs(at)?;
                    at += 4;
                    if n == 0 {
                        return Some(at);
                    }
                    at = at.checked_add(4 + n)?;
                    get(b, at, 0)?;
                }
            })(),
            0x3f0 => (|| {
                symbols = true;
                let mut at = at;
                loop {
                    let n = longs(at)?;
                    at += 4;
                    if n == 0 {
                        return Some(at);
                    }
                    at = at.checked_add(n + 4)?;
                    get(b, at, 0)?;
                }
            })(),
            0x3f2 => {
                i += 1;
                Some(at)
            }
            _ => None,
        };
        match next.filter(|n| *n <= b.len()) {
            Some(n) => at = n,
            None => break,
        }
    }
    let sections: Vec<Section> = sizes
        .iter()
        .zip(&kinds)
        .enumerate()
        .map(|(i, (size, kind))| {
            let memory = match size >> 30 {
                1 => "chip memory",
                2 => "fast memory",
                _ => "any memory",
            };
            let name = if kind.is_empty() { format!("hunk {i}") } else { format!("hunk {i}: {kind}") };
            Section { name, offset: 0, size: (size & 0x3fff_ffff) * 4, note: memory.to_string() }
        })
        .collect();
    let total: u64 = sections.iter().map(|s| s.size).sum();
    let doc = doc
        .meta("hunks", sections.len().to_string())
        .meta("size in memory", util::size(total))
        .meta("symbols", if symbols { "yes" } else { "no" })
        .meta("debug data", if debug { "yes" } else { "no" })
        .note("a section's size is the memory its hunk takes when loaded");
    let lead = format!(
        "{} · {} · {} in memory",
        doc.summary,
        util::counted(sections.len(), "hunk", "hunks"),
        util::size(total)
    );
    doc.summary(lead).body(Body::Sections { sections })
}

/// What a table body is for a test.
#[cfg(test)]
fn rows_of(doc: &Doc) -> Vec<Vec<String>> {
    match &doc.body {
        Body::Table { rows, .. } => rows.clone(),
        other => panic!("no table: {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::cuts;
    use super::*;
    use crate::game::probe::{meta, view};

    fn put(b: &mut [u8], at: usize, v: u32) {
        b[at..at + 4].copy_from_slice(&v.to_be_bytes());
    }

    /// A header block named `name`, summed so its checksum holds.
    fn header(disk: &mut [u8], block: usize, name: &str, kind: i32, size: u32, chain: u32) {
        let b = &mut disk[block * 512..(block + 1) * 512];
        put(b, 0, 2);
        put(b, 324, size);
        put(b, 420, 5000);
        put(b, 424, 61);
        b[432] = name.len() as u8;
        b[433..433 + name.len()].copy_from_slice(name.as_bytes());
        put(b, 496, chain);
        put(b, 508, kind as u32);
        let sum = block_sum(b);
        put(b, 20, 0u32.wrapping_sub(sum));
    }

    fn disk() -> Vec<u8> {
        let mut d = vec![0u8; 901_120];
        d[..4].copy_from_slice(b"DOS\x01");
        d[12..16].copy_from_slice(b"code");
        let sum = boot_sum(&d[..1024]);
        put(&mut d, 4, !sum);
        // The root: two chains, one of them two entries long.
        let root = 880 * 512;
        put(&mut d, root + 24, 882);
        put(&mut d, root + 24 + 4 * 7, 883);
        put(&mut d, root + 484, 4000);
        header(&mut d, 880, "Workbench", 1, 0, 0);
        header(&mut d, 882, "Startup-Sequence", -3, 321, 884);
        header(&mut d, 883, "Devs", 2, 0, 0);
        header(&mut d, 884, "c", 2, 0, 0);
        d
    }

    #[test]
    fn an_adf_lists_its_root_and_checks_its_boot_block() {
        let d = disk();
        let (id, doc) = view("wb.adf", &d);
        assert_eq!(id, "adf");
        assert_eq!(doc.summary, "Amiga disk image · Workbench · FFS · 3 entries");
        assert_eq!(meta(&doc, "filesystem"), "FFS (Fast File System)");
        assert!(meta(&doc, "boot block checksum").ends_with("(valid)"));
        assert_eq!(meta(&doc, "bootable"), "yes (boot code present)");
        assert_eq!(meta(&doc, "root block checksum"), "valid");
        assert_eq!(meta(&doc, "created"), "1988-12-14 00:00:00");
        assert_eq!(
            rows_of(&doc),
            [
                ["c", "folder", "", "1991-09-10 01:01:00"],
                ["Devs", "folder", "", "1991-09-10 01:01:00"],
                ["Startup-Sequence", "file", "321", "1991-09-10 01:01:00"]
            ]
        );
        // Under any name: its size and its DOS boot block.
        assert_eq!(view("wb.bin", &d).0, "adf");
        // A changed boot block no longer boots; a game's own format says so.
        let mut bad = d.clone();
        bad[100] = 1;
        assert!(meta(&view("wb.adf", &bad).1, "boot block checksum").ends_with("(invalid)"));
        let mut ndos = d.clone();
        ndos[..4].copy_from_slice(b"GAME");
        assert_eq!(view("g.adf", &ndos).1.summary, "Amiga disk image · no AmigaDOS filesystem");
        // A chain that loops is walked once.
        let mut looped = d.clone();
        header(&mut looped, 884, "c", 2, 0, 882);
        assert_eq!(rows_of(&view("wb.adf", &looped).1).len(), 3);
        cuts("wb.adf", &d[..2048]);
    }

    #[test]
    fn an_executable_lists_its_hunks() {
        let words: Vec<u32> = vec![
            0x3f3,
            0,
            3,
            0,
            2,
            2,
            0x4000_0001,
            1, // header: three hunks, the second in chip memory
            0x3e9,
            2,
            0x4e71_4e75,
            0,
            0x3ec,
            1,
            1,
            0,
            0,
            0x3f2, // code, one relocation
            0x3ea,
            1,
            7,
            0x3f0,
            1,
            0x5f6d_6169,
            0,
            0,
            0x3f2, // data, a symbol
            0x3eb,
            1,
            0x3f2, // bss
        ];
        let b: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
        let (id, doc) = view("tool", &b);
        assert_eq!(id, "amiga-hunk");
        assert_eq!(doc.summary, "Amiga executable · 3 hunks · 16 B in memory");
        assert_eq!(meta(&doc, "symbols"), "yes");
        let Body::Sections { sections } = &doc.body else { panic!("{:?}", doc.body) };
        let got: Vec<_> = sections.iter().map(|s| (s.name.as_str(), s.size, s.note.as_str())).collect();
        assert_eq!(
            got,
            [("hunk 0: code", 8, "any memory"), ("hunk 1: data", 4, "chip memory"), ("hunk 2: bss", 4, "any memory")]
        );
        cuts("tool.exe", &b);
    }
}
