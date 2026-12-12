//! Home computers: tapes, disks, snapshots, programs and screens.
//!
//! One module per maker; this file is their door and what they share:
//! a FAT12 root directory (an MSX disk is a FAT12 floppy) and the
//! names several systems gave one extension (`.dsk`, `.tap`, `.sna`,
//! `.prg`), told apart by content.

mod amiga;
mod c64;
mod cpc;
mod zx;

use super::{Src, get, le, table};
use crate::schema::{Body, Doc};
use crate::sig::Hit;

/// By signature: the file's first bytes (up to 1 MB).
pub(super) fn magic(head: &[u8]) -> Option<Hit> {
    zx::magic(head).or_else(|| c64::magic(head)).or_else(|| amiga::magic(head)).or_else(|| cpc::magic(head))
}

/// A closer look at what the core named `id`: nothing here has a core
/// container (a gzipped UEF is named by its name).
pub(super) fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// A ZIP the core could not name, by its members' names.
pub(super) fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead; `true` marks a weak one.
pub(super) fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

/// The view of a file of format `id`; `None` when the id is not this
/// module's.
pub(super) fn read(id: &str, src: &Src) -> Option<Result<Doc, String>> {
    let b = &src.head[..];
    Some(Ok(match id {
        "tap" => zx::tape(src),
        "tzx" => zx::tzx(src),
        "sna" if b.starts_with(b"MV - SNA") => cpc::sna(src),
        "sna" => zx::sna(src),
        "z80" => zx::z80(src),
        "szx" => zx::szx(src),
        "zx-scr" => zx::scr(src),
        "zx81" => zx::zx81(src),
        "prg" if is_gemdos(b) => gemdos(src),
        "prg" => c64::prg(src),
        "cbm-disk" => c64::disk(src),
        "t64" => c64::t64(src),
        "c64-crt" => c64::crt(src),
        "g64" => c64::g64(src),
        "koala" => c64::koala(src),
        "doodle" => c64::doodle(src),
        "adf" => amiga::adf(src),
        "amiga-hunk" => amiga::hunk(src),
        "dsk" => dsk(src),
        _ => return None,
    }))
}

/// A `.dsk`: the name a dozen systems gave a disk image. The content
/// says whose: an Amstrad CPC header, or a FAT boot sector (MSX, PC).
fn dsk(src: &Src) -> Doc {
    let b = &src.head[..];
    let doc = src.doc("dsk");
    if cpc::is_dsk(b) {
        return cpc::dsk(src, doc);
    }
    if let Some(fat) = Fat::of(b) {
        let doc = doc.summary("Disk image · FAT12 (MSX-DOS or PC)").meta("system", "FAT12 disk (MSX-DOS or PC)");
        return fat.listed(b, doc);
    }
    src.bytes_view(
        doc.note("no disk structure this reader knows (Amstrad CPC, FAT12) was found: another system's disk"),
    )
}

/// Whether a `.prg` is an Atari ST program: GEMDOS's `0x601A` and
/// segment sizes that fit the file.
fn is_gemdos(b: &[u8]) -> bool {
    let n = |at| super::be(b, at, 4).unwrap_or(u64::MAX);
    b.starts_with(&[0x60, 0x1a])
        && b.len() >= 28
        && n(2).saturating_add(n(6)).saturating_add(n(14)) <= b.len() as u64 - 28
}

/// An Atari ST program (GEMDOS): its segments.
fn gemdos(src: &Src) -> Doc {
    let b = &src.head[..];
    let n = |at| super::be(b, at, 4).unwrap_or(0);
    let (text, data, bss, symbols) = (n(2), n(6), n(10), n(14));
    let doc = src
        .doc("prg")
        .meta("system", "Atari ST (GEMDOS program)")
        .meta("text", crate::util::size(text))
        .meta("data", crate::util::size(data))
        .meta("bss", crate::util::size(bss))
        .meta("symbols", crate::util::size(symbols))
        .meta("relocation", if super::be(b, 26, 2) == Some(0) { "relocatable" } else { "absolute" });
    let lead = format!("Atari ST program · {} code · {} data", crate::util::size(text), crate::util::size(data));
    doc.summary(lead).body(Body::None)
}

/// A FAT12/16 volume's boot sector fields, when they are sane.
pub(super) struct Fat {
    pub bps: usize,
    pub spc: usize,
    reserved: usize,
    fats: usize,
    root: usize,
    pub total: usize,
    pub media: u8,
    spf: usize,
    pub spt: usize,
    pub heads: usize,
}

impl Fat {
    /// The BIOS parameter block at offset 11, if every field is one a
    /// floppy could have and the volume fits the image.
    pub fn of(b: &[u8]) -> Option<Fat> {
        let n = |at, len| le(b, at, len).map(|v| v as usize);
        let f = Fat {
            bps: n(0x0b, 2)?,
            spc: n(0x0d, 1)?,
            reserved: n(0x0e, 2)?,
            fats: n(0x10, 1)?,
            root: n(0x11, 2)?,
            total: n(0x13, 2)?,
            media: *b.get(0x15)?,
            spf: n(0x16, 2)?,
            spt: n(0x18, 2)?,
            heads: n(0x1a, 2)?,
        };
        let sane = matches!(f.bps, 256 | 512 | 1024)
            && f.spc.is_power_of_two()
            && f.spc <= 16
            && (1..=16).contains(&f.reserved)
            && (1..=2).contains(&f.fats)
            && (1..=1024).contains(&f.root)
            && f.total >= 16
            && (1..=64).contains(&f.spf)
            && (1..=63).contains(&f.spt)
            && (1..=2).contains(&f.heads)
            && f.total * f.bps <= b.len()
            && f.total * f.bps >= b.len() / 2;
        sane.then_some(f)
    }

    /// The geometry in words: `80 tracks · 2 sides · 9 sectors of 512 B`.
    pub fn geometry(&self) -> String {
        let tracks = self.total / (self.spt * self.heads);
        format!(
            "{tracks} tracks · {} · {} sectors of {} B",
            if self.heads == 1 { "1 side" } else { "2 sides" },
            self.spt,
            self.bps
        )
    }

    /// `doc` with the geometry in its meta and the root directory as
    /// its body.
    pub fn listed(&self, b: &[u8], doc: Doc) -> Doc {
        let at = (self.reserved + self.fats * self.spf) * self.bps;
        let (mut rows, mut label) = (Vec::new(), String::new());
        for i in 0..self.root {
            let Some(e) = get(b, at + 32 * i, 32) else { break };
            match (e[0], e[11]) {
                (0, _) => break,
                (0xe5, _) | (_, 0x0f) => continue,
                (_, a) if a & 8 != 0 => label = dos_text(&e[..11]),
                (_, a) => {
                    let (name, ext) = (dos_text(&e[..8]), dos_text(&e[8..11]));
                    let name = if ext.is_empty() { name } else { format!("{name}.{ext}") };
                    let (time, date) = (le(e, 22, 2).unwrap_or(0), le(e, 24, 2).unwrap_or(0));
                    let when = if date == 0 {
                        String::new()
                    } else {
                        format!(
                            "{:04}-{:02}-{:02} {:02}:{:02}",
                            1980 + (date >> 9),
                            date >> 5 & 15,
                            date & 31,
                            time >> 11,
                            time >> 5 & 63
                        )
                    };
                    let dir = a & 0x10 != 0;
                    let size = if dir { String::new() } else { le(e, 28, 4).unwrap_or(0).to_string() };
                    rows.push(vec![name, if dir { "folder" } else { "file" }.into(), size, when]);
                }
            }
        }
        let mut doc = doc.meta("geometry", self.geometry()).meta("media byte", format!("0x{:02X}", self.media));
        if !label.is_empty() {
            doc = doc.meta("volume label", label);
        }
        doc.meta("root entries", rows.len().to_string()).body(table(&["name", "kind", "size", "modified"], rows))
    }
}

/// An 8.3 name field: its padding trimmed, bytes past ASCII shown as `.`.
fn dos_text(b: &[u8]) -> String {
    b.iter().map(|c| if (0x21..0x7f).contains(c) { char::from(*c) } else { ' ' }).collect::<String>().trim().to_string()
}

/// A PETSCII name as a Commodore directory shows it in its upper-case
/// mode: letters and digits as they are, shifted letters as the same
/// letters, the `0xA0` padding dropped, graphics as `.`.
pub(super) fn petscii(b: &[u8]) -> String {
    let end = b.iter().rposition(|c| *c != 0xa0 && *c != 0).map_or(0, |p| p + 1);
    b[..end]
        .iter()
        .map(|c| match *c {
            0x20..=0x5a => char::from(*c),
            0x5b => '[',
            0x5c => '£',
            0x5d => ']',
            0x5e => '↑',
            0x5f => '←',
            0x61..=0x7a => char::from(*c - 0x20),
            0xc1..=0xda => char::from(*c - 0x80),
            0xa0 => ' ',
            _ => '.',
        })
        .collect()
}

/// A table body, or nothing when there are no rows to show.
pub(super) fn rows_or_none(columns: &[&str], rows: Vec<Vec<String>>) -> Body {
    if rows.is_empty() { Body::None } else { table(columns, rows) }
}

/// `$C000`: an address as these machines' manuals write it.
pub(super) fn addr(v: u64) -> String {
    format!("${v:04X}")
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::game::probe::{meta, view};

    /// Every cut of a sample is read without a panic, under its own name.
    pub fn cuts(name: &str, bytes: &[u8]) {
        let step = (bytes.len() / 37).max(1);
        for cut in (0..bytes.len()).step_by(step).chain([1, 2, 3, 7, 17, 100, 300]) {
            let p = crate::scratch::file(name, &bytes[..cut.min(bytes.len())]);
            let ext = name.rsplit('.').next().unwrap();
            let id = crate::registry::by_ext(ext).map(|f| f.id);
            _ = crate::game::read(&p, id);
            _ = crate::detect::detect(&p);
        }
    }

    /// A 720 KB FAT12 floppy with one file and a label.
    pub fn fat_disk() -> Vec<u8> {
        let mut b = vec![0u8; 720 * 1024];
        b[0x0b..0x0d].copy_from_slice(&512u16.to_le_bytes());
        b[0x0d] = 2;
        b[0x0e] = 1;
        b[0x10] = 2;
        b[0x11] = 112;
        b[0x13..0x15].copy_from_slice(&1440u16.to_le_bytes());
        b[0x15] = 0xf9;
        b[0x16] = 3;
        b[0x18] = 9;
        b[0x1a] = 2;
        let root = 7 * 512;
        b[root..root + 11].copy_from_slice(b"MYDISK     ");
        b[root + 11] = 8;
        b[root + 32..root + 43].copy_from_slice(b"GAME    BAS");
        b[root + 32 + 24..root + 32 + 26].copy_from_slice(&((5u16 << 9) | (3 << 5) | 9).to_le_bytes());
        b[root + 32 + 22..root + 32 + 24].copy_from_slice(&((12u16 << 11) | (30 << 5)).to_le_bytes());
        b[root + 32 + 28..root + 32 + 32].copy_from_slice(&1234u32.to_le_bytes());
        b
    }

    /// An MSX `.dsk` is a FAT12 floppy: its root directory is listed.
    #[test]
    fn a_fat_dsk_lists_its_root() {
        let (id, doc) = view("a.dsk", &fat_disk());
        assert_eq!(id, "dsk");
        assert_eq!(meta(&doc, "geometry"), "80 tracks · 2 sides · 9 sectors of 512 B");
        assert_eq!(meta(&doc, "volume label"), "MYDISK");
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[0], ["GAME.BAS", "file", "1234", "1985-03-09 12:30"]);
        cuts("a.dsk", &fat_disk());
    }

    /// A `.dsk` of nothing known says so over its bytes.
    #[test]
    fn an_unknown_dsk_says_so() {
        let (_, doc) = view("a.dsk", &[0x11u8; 4000]);
        assert!(doc.notes[0].contains("no disk structure"), "{:?}", doc.notes);
    }

    #[test]
    fn petscii_names_read_as_the_directory_shows_them() {
        assert_eq!(petscii(b"HELLO 64\xa0\xa0"), "HELLO 64");
        assert_eq!(petscii(b"\xc1B\x5c\x12"), "AB£.");
    }
}
