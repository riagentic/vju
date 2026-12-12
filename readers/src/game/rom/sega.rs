//! Sega's cartridge systems: Master System and Game Gear (`TMR SEGA`),
//! Mega Drive / Genesis and 32X (the header at 0x100).

use super::{checked, kv, lead, sum16};
use crate::game::{Src, ascii, be, get, sjis};
use crate::schema::Doc;
use crate::util;

/// Where a ROM's `TMR SEGA` header lies: 16 bytes before the end of its
/// first 32, 16 or 8 KB.
pub(super) fn tmr(b: &[u8]) -> Option<usize> {
    [0x7ff0, 0x3ff0, 0x1ff0].into_iter().find(|at| get(b, *at, 16).is_some_and(|h| h.starts_with(b"TMR SEGA")))
}

/// A Master System or Game Gear ROM: the header says which.
pub(super) fn sms(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let at = tmr(b)?;
    let h = &b[at..at + 16];
    let (region, code) = (h[15] >> 4, h[15] & 15);
    let (id, system) = if region >= 5 { ("gg", "Game Gear") } else { ("sms", "Master System") };
    let region = match region {
        3 | 5 => "Japan",
        4 | 6 => "export",
        7 => "international",
        _ => "",
    };
    let mut doc = src.doc(id).meta("system", system);
    doc = kv(doc, "region", region);
    let extra = if h[14] >> 4 != 0 { (h[14] >> 4).to_string() } else { String::new() };
    doc = doc.meta("product code", format!("{extra}{:02x}{:02x}", h[13], h[12]));
    doc = doc.meta("version", (h[14] & 15).to_string());
    let rom = match code {
        0xa => 8,
        0xb => 16,
        0xc => 32,
        0xd => 48,
        0xe => 64,
        0xf => 128,
        0 => 256,
        1 => 512,
        2 => 1024,
        _ => 0,
    } * 1024usize;
    let stored = u64::from(u16::from_le_bytes([h[10], h[11]]));
    // The sum covers the ROM the size code names, without the header's
    // own 16 bytes. Only the export Master System's BIOS checks it.
    doc = if rom != 0 && b.len() >= rom {
        let first = rom.min(0x8000) - 16;
        let sum = sum16(&b[..first]).wrapping_add(sum16(b.get(0x8000..rom).unwrap_or(&[])));
        doc.meta("checksummed size", util::size(rom as u64)).meta("checksum", checked(stored, u64::from(sum), 4))
    } else {
        doc.meta("checksum", format!("0x{stored:04X} (not checked: the size code names more than the file holds)"))
    };
    doc = doc.note("only the export Master System checks this sum: a Japanese or Game Gear game may leave it unset");
    Some(lead(doc, &[region]))
}

/// Whether `h` opens an interleaved Mega Drive dump (`.smd`): the
/// copier's marks, and `SEGA` split between the block's two halves.
pub(super) fn smd(h: &[u8]) -> bool {
    get(h, 8, 2) == Some(&[0xaa, 0xbb])
        && get(h, 512 + 0x80, 2) == Some(b"EA")
        && get(h, 512 + 0x2080, 2) == Some(b"SG")
}

/// An interleaved dump put back in order: after the 512-byte header,
/// each 16 KB block holds its odd bytes, then its even ones.
fn deinterleave(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    for block in b.get(512..).unwrap_or(&[]).as_chunks::<16384>().0.iter() {
        let (odd, even) = block.split_at(8192);
        out.extend(even.iter().zip(odd).flat_map(|(e, o)| [*e, *o]));
    }
    out
}

/// A Mega Drive / Genesis or 32X ROM.
pub(super) fn genesis(src: &Src) -> Option<Doc> {
    let decoded;
    let (b, dump) = if smd(&src.head) {
        decoded = deinterleave(&src.head);
        (&decoded[..], "interleaved (.smd): put in order to read")
    } else {
        (&src.head[..], "")
    };
    let h = get(b, 0x100, 0x100).filter(|h| h.starts_with(b"SEGA") || h[1..5] == *b"SEGA")?;
    let console = ascii(&h[..16]);
    let id = if console.contains("32X") { "32x" } else { "genesis" };
    let (domestic, _) = sjis(&h[0x20..0x50]);
    let overseas = ascii(&h[0x50..0x80]);
    let squeeze = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let (domestic, overseas) = (squeeze(&domestic), squeeze(&overseas));
    let mut doc = src.doc(id).meta("system", console);
    doc = kv(doc, "dump", dump);
    doc = kv(doc, "copyright", ascii(&h[0x10..0x20]));
    doc = kv(doc, "domestic title", domestic.clone());
    doc = kv(doc, "overseas title", overseas.clone());
    doc = kv(doc, "serial", ascii(&h[0x80..0x8e]));
    let field = ascii(&h[0xf0..0xf3]);
    let region = if !field.is_empty() && field.chars().all(|c| "JUE".contains(c)) {
        let name = |c| match c {
            'J' => "Japan",
            'U' => "Americas",
            _ => "Europe",
        };
        field.chars().map(name).collect::<Vec<_>>().join(", ")
    } else if let Some(bits) = field.chars().next().and_then(|c| c.to_digit(16)) {
        // The newer form: one hex digit of flags.
        [(1, "Japan"), (4, "Americas"), (8, "Europe")]
            .iter()
            .filter(|(bit, _)| bits & bit != 0)
            .map(|(_, name)| *name)
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        String::new()
    };
    doc = kv(doc, "region", region.clone());
    let io: Vec<&str> = h[0x90..0xa0]
        .iter()
        .filter_map(|c| {
            Some(match c {
                b'J' => "3-button pad",
                b'6' => "6-button pad",
                b'0' => "Master System pad",
                b'A' => "analog joystick",
                b'4' => "multitap",
                b'G' => "light gun",
                b'L' => "Activator",
                b'M' => "mouse",
                b'B' => "trackball",
                b'T' => "tablet",
                b'V' => "paddle",
                b'K' => "keyboard",
                b'R' => "RS-232",
                b'P' => "printer",
                b'C' => "CD-ROM",
                b'F' => "floppy drive",
                b'D' => "download",
                _ => return None,
            })
        })
        .collect();
    doc = kv(doc, "i/o support", io.join(", "));
    let (start, end) = (be(h, 0xa0, 4)?, be(h, 0xa4, 4)?);
    doc = doc
        .meta("rom addresses", format!("0x{start:06X} to 0x{end:06X} ({})", util::size(end.saturating_sub(start) + 1)));
    if h[0xb0..0xb2] == *b"RA" {
        let (start, end) = (be(h, 0xb4, 4)?, be(h, 0xb8, 4)?);
        let kept = if h[0xb2] & 0x40 != 0 { "battery-backed" } else { "not kept" };
        doc = doc.meta("extra ram", format!("0x{start:06X} to 0x{end:06X}, {kept}"));
    }
    // The sum of every big-endian word from 0x200 to the ROM's end.
    let stored = be(h, 0x8e, 2)?;
    doc = if src.whole() {
        let sum = b
            .get(0x200..)
            .unwrap_or(&[])
            .chunks(2)
            .fold(0u16, |s, w| s.wrapping_add(u16::from(w[0]) << 8 | u16::from(w.get(1).copied().unwrap_or(0))));
        doc.meta("checksum", checked(stored, u64::from(sum), 4))
    } else {
        doc.meta("checksum", format!("0x{stored:04X}"))
    };
    let title = if overseas.is_empty() { &domestic } else { &overseas };
    Some(lead(doc, &[title, &region]))
}

#[cfg(test)]
mod tests {
    use super::super::tests::cuts;
    use super::*;
    use crate::game::probe::{meta, view};

    fn put(b: &mut [u8], at: usize, v: &[u8]) {
        b[at..at + v.len()].copy_from_slice(v);
    }

    #[test]
    fn a_master_system_rom_has_its_checksum_verified() {
        let mut b = vec![3u8; 0x10000];
        put(&mut b, 0x7ff0, b"TMR SEGA\0\0\0\0\x76\x70\x01\x4e");
        let sum = sum16(&b[..0x7ff0]).wrapping_add(sum16(&b[0x8000..]));
        put(&mut b, 0x7ffa, &sum.to_le_bytes());
        let (id, doc) = view("a.sms", &b);
        assert_eq!(id, "sms");
        assert_eq!(doc.summary, "Sega Master System ROM · export");
        assert_eq!(meta(&doc, "product code"), "7076");
        assert_eq!(meta(&doc, "version"), "1");
        assert!(meta(&doc, "checksum").ends_with("(valid)"), "{}", meta(&doc, "checksum"));
        b[5] = 0;
        assert!(meta(&view("a.sms", &b).1, "checksum").contains("invalid"));
        // A Game Gear header under no name; a size code past the file.
        b[0x7fff] = 0x70;
        let (id, doc) = view("noname", &b);
        assert_eq!(id, "gg");
        assert_eq!(doc.summary, "Sega Game Gear ROM · international");
        assert!(meta(&doc, "checksum").contains("not checked"));
        assert!(view("bare.sms", &[0u8; 0x8000]).1.notes.iter().any(|n| n.contains("TMR SEGA")));
        cuts("a.sms", &b);
    }

    fn mega_drive(console: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 0x8000];
        put(&mut b, 0x100, &[b' '; 0x100]);
        put(&mut b, 0x100, console);
        put(&mut b, 0x110, b"(C)TEST 2024.JAN");
        put(&mut b, 0x120, b"\x83\x65\x83\x58\x83\x67");
        put(&mut b, 0x150, b"TEST   GAME");
        put(&mut b, 0x180, b"GM 00000000-00");
        put(&mut b, 0x190, b"J6");
        put(&mut b, 0x1a0, &[0, 0, 0, 0, 0, 0, 0x7f, 0xff]);
        put(&mut b, 0x1b0, b"RA\xf8\x20\x00\x20\x00\x01\x00\x20\x3f\xff");
        put(&mut b, 0x1f0, b"JUE");
        put(&mut b, 0x200, &[1, 2, 3, 4, 5]);
        let sum = b[0x200..].chunks(2).fold(0u16, |s, w| s.wrapping_add(u16::from(w[0]) << 8 | u16::from(w[1])));
        put(&mut b, 0x18e, &sum.to_be_bytes());
        b
    }

    #[test]
    fn a_mega_drive_rom_reads_plain_and_interleaved() {
        let b = mega_drive(b"SEGA MEGA DRIVE");
        let (id, doc) = view("a.gen", &b);
        assert_eq!(id, "genesis");
        assert_eq!(doc.summary, "Sega Mega Drive / Genesis ROM · TEST GAME · Japan, Americas, Europe");
        assert_eq!(meta(&doc, "domestic title"), "テスト");
        assert_eq!(meta(&doc, "serial"), "GM 00000000-00");
        assert_eq!(meta(&doc, "i/o support"), "3-button pad, 6-button pad");
        assert_eq!(meta(&doc, "rom addresses"), "0x000000 to 0x007FFF (32.0 KB)");
        assert_eq!(meta(&doc, "extra ram"), "0x200001 to 0x203FFF, battery-backed");
        assert!(meta(&doc, "checksum").ends_with("(valid)"), "{}", meta(&doc, "checksum"));
        // Named like Markdown or like nothing: the header decides.
        assert_eq!(view("a.md", &b).0, "genesis");
        // The copier's interleaved form says the same.
        let mut smd = vec![0u8; 512];
        smd[0] = 2;
        put(&mut smd, 8, &[0xaa, 0xbb]);
        for block in b.chunks(16384) {
            smd.extend(block.iter().skip(1).step_by(2));
            smd.extend(block.iter().step_by(2));
        }
        let (id, doc) = view("noname", &smd);
        assert_eq!(id, "genesis");
        assert!(meta(&doc, "dump").starts_with("interleaved"));
        assert_eq!(meta(&doc, "overseas title"), "TEST GAME");
        assert!(meta(&doc, "checksum").ends_with("(valid)"));
        let mut bad = b.clone();
        bad[0x300] = 1;
        assert!(meta(&view("a.gen", &bad).1, "checksum").contains("invalid"));
        // A 32X game, and the newer region digit.
        let mut x = mega_drive(b"SEGA 32X");
        put(&mut x, 0x1f0, b"4  ");
        let (id, doc) = view("a.32x", &x);
        assert_eq!(id, "32x");
        assert_eq!(meta(&doc, "region"), "Americas");
        cuts("a.gen", &b);
        cuts("a.smd", &smd);
    }
}
