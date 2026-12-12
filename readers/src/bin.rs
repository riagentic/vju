//! Executables and binary containers: ELF, PE, Mach-O, Java class, OLE2 and
//! a plain hexdump for everything else.

use crate::registry;
use crate::schema::{Body, Doc, Section};
use crate::util;
use std::path::Path;

/// Read a binary: its header's own fields, then a hexdump of the first
/// kilobytes.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let head = crate::detect::read_head(path, 1 << 20)?;
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut doc = fmt.doc(path).meta("size", util::size(size));
    let mut sections: Vec<Section> = Vec::new();
    let mut extra = Vec::new();
    match id.as_str() {
        "elf" => {
            elf(&head, &mut extra, &mut sections);
        }
        "exe" => {
            pe(&head, &mut extra, &mut sections);
        }
        "macho" => {
            macho(&head, &mut extra);
        }
        "class" => {
            java_class(&head, &mut extra);
        }
        _ => {}
    }
    for (k, v) in extra {
        doc = doc.meta(k, v);
    }
    // The first type or machine that adds to the label: a Java class's
    // "type" is its own label, and repeating it says nothing.
    let summary = doc
        .meta
        .iter()
        .filter(|m| m.k == "type" || m.k == "machine")
        .find(|m| m.v != fmt.label())
        .map(|m| format!("{} · {}", fmt.label(), m.v))
        .unwrap_or_else(|| fmt.label().to_string());
    // The hexdump is the body for anything without sections of its own.
    if !sections.is_empty() {
        return Ok(doc.summary(summary).body(Body::Sections { sections }));
    }
    let lines = util::hexdump(&head[..head.len().min(4096)], 0, 512);
    Ok(doc.summary(summary).body(Body::Hex { lines, start: 0, total: size }).note(if size > 4096 {
        "the first 4 KB of the file"
    } else {
        "the whole file"
    }))
}

fn elf(b: &[u8], out: &mut Vec<(String, String)>, sections: &mut Vec<Section>) {
    if b.len() < 20 {
        return;
    }
    let class = match b[4] {
        1 => "32-bit",
        2 => "64-bit",
        _ => "unknown class",
    };
    let endian = if b[5] == 2 { "big-endian" } else { "little-endian" };
    let (kind, machine) = if b[5] == 2 {
        (u16::from_be_bytes([b[16], b[17]]), u16::from_be_bytes([b[18], b[19]]))
    } else {
        (u16::from_le_bytes([b[16], b[17]]), u16::from_le_bytes([b[18], b[19]]))
    };
    out.push((
        "type".into(),
        match kind {
            1 => "relocatable object",
            2 => "executable",
            3 => "shared object",
            4 => "core dump",
            _ => "ELF",
        }
        .into(),
    ));
    out.push((
        "machine".into(),
        match machine {
            3 => "x86",
            62 => "x86-64",
            183 => "AArch64",
            40 => "ARM",
            243 => "RISC-V",
            21 => "PowerPC64",
            22 => "s390x",
            _ => "unknown",
        }
        .into(),
    ));
    out.push(("class".into(), format!("{class}, {endian}")));
    // The entry point, when the header carries it: a file cut before byte 32
    // shows zero, never an index past its end.
    let entry = b.get(24..32).map_or([0u8; 8], |s| s.try_into().unwrap_or([0; 8]));
    out.push((
        "entry".into(),
        format!(
            "0x{:x}",
            if b[5] == 2 { u64::from_be_bytes(entry) } else { u64::from_le_bytes(entry) }
        ),
    ));
    // Section headers: the 64-bit layout, whose `sh_name` indexes a string
    // table. Every offset a corrupt header could lie about is clamped or
    // saturated, so a cut or flipped file shows fewer sections, never panics.
    if b[4] == 2 && b.len() >= 64 {
        let shoff = u64::from_le_bytes(b[40..48].try_into().unwrap_or([0; 8])) as usize;
        let shentsize = u16::from_le_bytes([b[58], b[59]]) as usize;
        let shnum = u16::from_le_bytes([b[60], b[61]]) as usize;
        let shstrndx = u16::from_le_bytes([b[62], b[63]]) as usize;
        let strtab = if shstrndx < shnum && shentsize >= 64 {
            let h = shoff.saturating_add(shstrndx.saturating_mul(shentsize));
            let off = u64::from_le_bytes(
                b.get(h.saturating_add(24)..h.saturating_add(32)).unwrap_or(&[0; 8]).try_into().unwrap_or([0; 8]),
            ) as usize;
            let len = u64::from_le_bytes(
                b.get(h.saturating_add(32)..h.saturating_add(40)).unwrap_or(&[0; 8]).try_into().unwrap_or([0; 8]),
            ) as usize;
            let off = off.min(b.len());
            Some((off, off.saturating_add(len).min(b.len())))
        } else {
            None
        };
        for i in 0..shnum.min(64) {
            let h = shoff.saturating_add(i.saturating_mul(shentsize));
            let Some(row) = b.get(h..h.saturating_add(64)) else { break };
            let name_at = u32::from_le_bytes(row[0..4].try_into().unwrap()) as usize;
            let kind = u32::from_le_bytes(row[4..8].try_into().unwrap());
            let size = u64::from_le_bytes(row[32..40].try_into().unwrap());
            let off = u64::from_le_bytes(row[24..32].try_into().unwrap());
            let name = strtab.map(|(a, z)| cstr(&b[a.saturating_add(name_at).min(z)..z])).unwrap_or_default();
            sections.push(Section {
                name: if name.is_empty() { format!("#{i}") } else { name },
                offset: off,
                size,
                note: shkind(kind).into(),
            });
        }
    }
}

fn shkind(k: u32) -> &'static str {
    match k {
        1 => "program data",
        2 => "symbol table",
        3 => "strings",
        8 => "no data (.bss)",
        11 => "dynamic",
        14 => "note",
        _ => "section",
    }
}

fn pe(b: &[u8], out: &mut Vec<(String, String)>, sections: &mut Vec<Section>) -> bool {
    let Some(pe) = find(b, b"PE\x00\x00") else {
        out.push(("type".into(), "DOS executable (no PE header)".into()));
        return true;
    };
    let coff = pe + 4;
    if coff + 20 > b.len() {
        return true;
    }
    let machine = u16::from_le_bytes([b[coff], b[coff + 1]]);
    let count = u16::from_le_bytes([b[coff + 2], b[coff + 3]]) as usize;
    let opt_size = u16::from_le_bytes([b[coff + 16], b[coff + 17]]) as usize;
    let chars = u16::from_le_bytes([b[coff + 18], b[coff + 19]]);
    out.push(("type".into(), if chars & 0x2000 != 0 { "DLL library".into() } else { "Windows executable".into() }));
    out.push((
        "machine".into(),
        match machine {
            0x8664 => "x86-64",
            0x14c => "x86",
            0xaa64 => "ARM64",
            0x1c0 => "ARM",
            _ => "unknown",
        }
        .into(),
    ));
    out.push(("sections".into(), count.to_string()));
    let magic_at = coff + 20;
    if magic_at + 2 <= b.len() {
        let magic = u16::from_le_bytes([b[magic_at], b[magic_at + 1]]);
        out.push(("subsystem".into(), if magic == 0x20b { "PE32+".into() } else { "PE32".into() }));
    }
    let table = coff + 20 + opt_size;
    for i in 0..count.min(32) {
        let h = table + i * 40;
        let Some(row) = b.get(h..h + 40) else { break };
        let name = cstr(&row[0..8]);
        let size = u32::from_le_bytes(row[16..20].try_into().unwrap()) as u64;
        let off = u32::from_le_bytes(row[20..24].try_into().unwrap()) as u64;
        let flags = u32::from_le_bytes(row[36..40].try_into().unwrap());
        let mut note = Vec::new();
        if flags & 0x2000_0000 != 0 {
            note.push("executable");
        }
        if flags & 0x4000_0000 != 0 {
            note.push("readable");
        }
        if flags & 0x8000_0000 != 0 {
            note.push("writable");
        }
        sections.push(Section { name, offset: off, size, note: note.join(", ") });
    }
    true
}

fn macho(b: &[u8], out: &mut Vec<(String, String)>) -> bool {
    if b.len() < 8 {
        return false;
    }
    let magic = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    let (cpu, _) = match magic {
        0xfeedfacf => (u32::from_le_bytes([b[4], b[5], b[6], b[7]]), "64"),
        0xcffaedfe => (u32::from_le_bytes([b[4], b[5], b[6], b[7]]), "64-le"),
        _ => return true,
    };
    out.push((
        "machine".into(),
        match cpu {
            0x0100_0007 => "x86-64",
            0x0100_000c => "ARM64",
            7 => "x86",
            12 => "ARM",
            _ => "unknown",
        }
        .into(),
    ));
    out.push(("type".into(), "Mach-O binary".into()));
    true
}

fn java_class(b: &[u8], out: &mut Vec<(String, String)>) -> bool {
    if b.len() < 10 {
        return false;
    }
    let minor = u16::from_be_bytes([b[4], b[5]]);
    let major = u16::from_be_bytes([b[6], b[7]]);
    out.push(("type".into(), "Java class".into()));
    out.push(("class format".into(), format!("{major}.{minor}")));
    out.push(("java version".into(), format!("Java {}", major.saturating_sub(43))));
    true
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_elf_header_names_its_machine() {
        let mut b = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&62u16.to_le_bytes());
        b.resize(64, 0);
        let mut out = Vec::new();
        let mut sections = Vec::new();
        elf(&b, &mut out, &mut sections);
        assert_eq!(out.iter().find(|(k, _)| k == "machine").unwrap().1, "x86-64");
        assert!(out.iter().any(|(k, v)| k == "type" && v == "executable"));
    }

    /// An ELF cut between its 20-byte guard and its 32-byte entry point: the
    /// entry shows zero, never a read past the cut (the sweep's first find).
    #[test]
    fn a_cut_elf_shows_a_zero_entry_and_never_reads_past_its_end() {
        for len in [20usize, 24, 28, 31] {
            let mut b = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            b.extend_from_slice(&2u16.to_le_bytes());
            b.extend_from_slice(&62u16.to_le_bytes());
            b.resize(len, 0);
            let mut out = Vec::new();
            let mut sections = Vec::new();
            elf(&b, &mut out, &mut sections);
            let entry = out.iter().find(|(k, _)| k == "entry").map(|(_, v)| v.clone()).unwrap_or_default();
            assert_eq!(entry, "0x0", "a {len}-byte ELF's entry");
            assert!(sections.is_empty(), "a {len}-byte ELF has no section table to walk");
        }
    }

    /// A 64-bit ELF whose section header lies — `shoff` past the file, a
    /// `sh_name` outside the string table: the walk shows what it can and
    /// never indexes or slices out of bounds.
    #[test]
    fn an_elf_with_lying_section_offsets_walks_nothing_out_of_bounds() {
        let mut b = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        b.extend_from_slice(&2u16.to_le_bytes()); // e_type
        b.extend_from_slice(&62u16.to_le_bytes()); // e_machine
        b.resize(64, 0);
        // shoff = 0xFFFF... (past any file), shentsize = 64, shnum = 3, shstrndx = 1.
        b[40..48].copy_from_slice(&u64::MAX.to_le_bytes());
        b[58..60].copy_from_slice(&64u16.to_le_bytes());
        b[60..62].copy_from_slice(&3u16.to_le_bytes());
        b[62..64].copy_from_slice(&1u16.to_le_bytes());
        let mut out = Vec::new();
        let mut sections = Vec::new();
        elf(&b, &mut out, &mut sections);
        // The entry is present; no section row is reachable, so none is pushed.
        assert!(out.iter().any(|(k, v)| k == "entry"), "{out:?}");
        assert!(sections.is_empty(), "an unreachable shoff yields no sections, got {sections:?}");
    }

    #[test]
    fn a_pe_finds_its_coff_header() {
        let mut b = vec![b'M', b'Z', 0, 0];
        b.extend_from_slice(&[0; 60]);
        b.extend_from_slice(b"PE\x00\x00");
        b.extend_from_slice(&0x8664u16.to_le_bytes());
        b.extend_from_slice(&3u16.to_le_bytes());
        b.extend_from_slice(&[0; 12]);
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&[0; 32]);
        let mut out = Vec::new();
        let mut sections = Vec::new();
        assert!(pe(&b, &mut out, &mut sections));
        assert_eq!(out.iter().find(|(k, _)| k == "machine").unwrap().1, "x86-64");
    }
}
