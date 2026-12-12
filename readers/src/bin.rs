//! Executables and binary containers: ELF, PE, Mach-O and Java class here,
//! every other format's header in [`crate::binfmt`], and a plain hexdump
//! for whatever has no parts of its own.

use crate::binfmt::{self, Bytes, Facts, be, find, le, named, num, pick, text};
use crate::registry;
use crate::schema::{Body, Doc, Section, utc};
use crate::util;
use std::path::Path;

/// Read a binary: its header's own fields, then its parts — or, without
/// any, a hexdump of the first kilobytes.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let head = crate::detect::read_head(path, 1 << 20)?;
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let tail = if size > head.len() as u64 { tail(path, size) } else { Vec::new() };
    let file = if tail.is_empty() { Bytes::of(&head) } else { Bytes { head: &head, tail: &tail, size } };
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let mut f = Facts::default();
    // The meta keys an executable's summary leads with.
    let mut lead: &[&str] = &[];
    match id.as_str() {
        "elf" | "appimage" => {
            elf(file, &mut f.meta, &mut f.sections);
            lead = &["type", "machine"];
            // An AppImage is an ELF whose padding says which payload follows.
            if let Some(kind) = head.get(8..11).filter(|m| id == "appimage" && m.starts_with(b"AI")) {
                let payload =
                    pick(&[(1, "type 1 (ISO 9660 payload)"), (2, "type 2 (squashfs payload)")], kind[2].into(), "type");
                f.meta.insert(0, ("appimage".into(), payload));
                lead = &["appimage", "machine"];
            }
        }
        "exe" => {
            pe(&head, &mut f.meta, &mut f.sections);
            // A library's subsystem is its host's business, not a first fact.
            let dll = f.meta.first().is_some_and(|(_, v)| v == "DLL library");
            lead = if dll { &["type", "machine"] } else { &["type", "machine", "subsystem"] };
        }
        "macho" => {
            macho(&head, &mut f);
        }
        "class" => {
            class(&head, &mut f);
        }
        _ => f = binfmt::facts(&id, file, &ext),
    }
    for key in lead {
        if let Some((_, v)) = f.meta.iter().find(|(k, v)| k == key && v != fmt.label()) {
            f.lead.push(v.clone());
        }
    }
    // Nothing recognised: one look at the bytes themselves.
    if f.meta.is_empty() && f.lead.is_empty() {
        f.lead.extend(binfmt::hint(&head).map(str::to_string));
    }
    let mut summary = vec![f.label.unwrap_or(fmt.label()).to_string()];
    summary.append(&mut f.lead);
    let mut doc = fmt.doc(path).meta("size", util::size(size)).summary(summary.join(" · "));
    for (k, v) in f.meta {
        doc = doc.meta(k, v);
    }
    // The hexdump is the body for anything without sections of its own.
    if !f.sections.is_empty() {
        return Ok(doc.body(Body::Sections { sections: f.sections }));
    }
    let lines = util::hexdump(&head[..head.len().min(4096)], 0, 512);
    Ok(doc.body(Body::Hex { lines, start: 0, total: size }).note(if size > 4096 {
        "the first 4 KB of the file"
    } else {
        "the whole file"
    }))
}

/// The last bytes of a file longer than its head (nothing, if they cannot
/// be read whole: a reader then sees the head alone).
fn tail(path: &Path, size: u64) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let want = size.min(binfmt::TAIL as u64);
    let mut buf = Vec::new();
    if let Ok(mut f) = std::fs::File::open(path)
        && f.seek(SeekFrom::Start(size - want)).is_ok()
        && f.take(want).read_to_end(&mut buf).is_ok_and(|n| n as u64 == want)
    {
        return buf;
    }
    Vec::new()
}

fn put(out: &mut Vec<(String, String)>, k: &str, v: impl Into<String>) {
    out.push((k.into(), v.into()));
}

const ELF_MACHINES: [(u64, &str); 17] = [
    (2, "SPARC"),
    (3, "x86"),
    (8, "MIPS"),
    (20, "PowerPC"),
    (21, "PowerPC64"),
    (22, "s390x"),
    (40, "ARM"),
    (42, "SuperH"),
    (43, "SPARC64"),
    (50, "IA-64"),
    (62, "x86-64"),
    (83, "AVR"),
    (94, "Xtensa"),
    (183, "AArch64"),
    (243, "RISC-V"),
    (247, "BPF"),
    (258, "LoongArch"),
];

/// An ELF header in either width and byte order: what it is and runs on,
/// its interpreter and linking from the program headers, then its section
/// table — which sits at the file's end, so the tail is read for it.
fn elf(f: Bytes, out: &mut Vec<(String, String)>, sections: &mut Vec<Section>) {
    let b = f.head;
    if b.len() < 20 {
        return;
    }
    let (wide, big) = (b[4] == 2, b[5] == 2);
    // A field the file is cut before reads zero, never past its end.
    let n = |at: usize, len: usize| num(b, at, len, big).unwrap_or(0);
    let row = |r: &[u8], at: usize, len: usize| num(r, at, len, big).unwrap_or(0);
    let word = if wide { 8 } else { 4 };
    let (kind, machine, entry) = (n(16, 2), n(18, 2), n(24, word));
    let (phoff, shoff, counts) = (n(24 + word, word), n(24 + 2 * word, word), 30 + 3 * word);
    let (phentsize, phnum, shentsize, shnum, shstrndx) =
        (n(counts, 2), n(counts + 2, 2), n(counts + 4, 2), n(counts + 6, 2), n(counts + 8, 2));
    // Program headers: the interpreter's path, and whether anything is
    // linked at run time.
    let (mut interp, mut dynamic, mut seen) = (None, false, 0);
    for i in 0..phnum.min(64) {
        let Some(r) = f.at(phoff.saturating_add(i * phentsize), if wide { 56 } else { 32 }) else { break };
        seen += 1;
        let (off, len) = if wide { (row(r, 8, 8), row(r, 32, 8)) } else { (row(r, 4, 4), row(r, 16, 4)) };
        match row(r, 0, 4) {
            2 => dynamic = true,
            3 => interp = f.at(off, len.min(256) as usize).map(text),
            _ => {}
        }
    }
    put(
        out,
        "type",
        match kind {
            1 => "relocatable object",
            2 => "executable",
            3 if interp.is_some() => "position-independent executable",
            3 => "shared object",
            4 => "core dump",
            _ => "ELF",
        },
    );
    put(out, "machine", named(&ELF_MACHINES, machine).unwrap_or("unknown"));
    let class = match b[4] {
        1 => "32-bit",
        2 => "64-bit",
        _ => "unknown class",
    };
    put(out, "class", format!("{class}, {}", if big { "big-endian" } else { "little-endian" }));
    put(out, "entry", format!("0x{entry:x}"));
    if let Some(interp) = interp {
        put(out, "interpreter", interp);
        put(out, "linking", "dynamic");
    } else if matches!(kind, 2 | 3) && seen > 0 && seen == phnum {
        put(out, "linking", if dynamic { "dynamic" } else { "static" });
    }
    // Section headers, whose `sh_name` indexes a string table. Every
    // offset a corrupt header could lie about is checked, so a cut or
    // flipped file shows fewer sections, never panics.
    let size = if wide { 64 } else { 40 };
    let header =
        |i: u64| f.at(shoff.saturating_add(i.saturating_mul(shentsize)), size).filter(|_| shentsize >= size as u64);
    let span = |r: &[u8]| if wide { (row(r, 24, 8), row(r, 32, 8)) } else { (row(r, 16, 4), row(r, 20, 4)) };
    let names = header(shstrndx).filter(|_| shstrndx < shnum).and_then(|r| {
        let (off, len) = span(r);
        f.at(off, len.min(1 << 16) as usize)
    });
    let mut symbols = false;
    for i in 0..shnum.min(256) {
        let Some(r) = header(i) else { break };
        let (name_at, kind, (off, size)) = (row(r, 0, 4) as usize, row(r, 4, 4), span(r));
        symbols |= kind == 2;
        let name = names.and_then(|s| s.get(name_at..)).map(cstr).unwrap_or_default();
        sections.push(Section {
            name: if name.is_empty() { format!("#{i}") } else { name },
            offset: off,
            size,
            note: shkind(kind as u32).into(),
        });
    }
    if shnum > 0 {
        put(out, "sections", shnum.to_string());
    }
    // Stripped is said only of a table read whole: a missing symbol table
    // in half a table proves nothing.
    if !sections.is_empty() && sections.len() as u64 == shnum {
        put(out, "symbols", if symbols { "not stripped" } else { "stripped" });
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

const PE_MACHINES: [(u64, &str); 10] = [
    (0x14c, "x86"),
    (0x8664, "x86-64"),
    (0x1c0, "ARM"),
    (0x1c4, "ARM (Thumb-2)"),
    (0xaa64, "ARM64"),
    (0x200, "Itanium"),
    (0xebc, "EFI byte code"),
    (0x5032, "RISC-V 32"),
    (0x5064, "RISC-V 64"),
    (0x6264, "LoongArch64"),
];

const SUBSYSTEMS: [(u64, &str); 12] = [
    (1, "native"),
    (2, "Windows GUI"),
    (3, "Windows console"),
    (5, "OS/2 console"),
    (7, "POSIX console"),
    (9, "Windows CE GUI"),
    (10, "EFI application"),
    (11, "EFI boot service driver"),
    (12, "EFI runtime driver"),
    (13, "EFI ROM"),
    (14, "Xbox"),
    (16, "Windows boot application"),
];

/// A Windows executable: the COFF header the DOS stub points at, the
/// optional header's format and subsystem, then the section table. An
/// `MZ` file without a PE header says which older kind it is.
fn pe(b: &[u8], out: &mut Vec<(String, String)>, sections: &mut Vec<Section>) -> bool {
    let stub = le(b, 0x3c, 4).map(|at| at as usize);
    let signed = |at: &usize, sig: &[u8]| b.get(*at..at.saturating_add(sig.len())) == Some(sig);
    // The stub's own pointer first; else a look through the headers'
    // first kilobytes, never the whole file.
    let Some(pe) = stub.filter(|at| signed(at, b"PE\0\0")).or_else(|| find(&b[..b.len().min(4096)], b"PE\0\0")) else {
        put(
            out,
            "type",
            match stub {
                _ if !b.starts_with(b"MZ") => "DOS program or raw code (no MZ header)",
                Some(at) if signed(&at, b"NE") => "16-bit Windows executable (NE)",
                Some(at) if signed(&at, b"LE") || signed(&at, b"LX") => "OS/2 or VxD executable (LE/LX)",
                _ => "DOS executable (no PE header)",
            },
        );
        return true;
    };
    let coff = pe + 4;
    let Some(h) = b.get(coff..coff.saturating_add(20)) else { return true };
    let field = |at: usize, len: usize| le(h, at, len).unwrap_or(0);
    let (machine, count, stamp, opt_size, chars) =
        (field(0, 2), field(2, 2), field(4, 4), field(16, 2) as usize, field(18, 2));
    // The optional header, as much of it as the file holds.
    let opt = &b[coff + 20..(coff + 20 + opt_size).min(b.len())];
    let (magic, subsystem) = (le(opt, 0, 2), le(opt, 68, 2));
    let plus = magic == Some(0x20b);
    // .NET: the 15th data directory (the CLR header) is present and set.
    let (dirs, clr) = if plus { (108, 224) } else { (92, 208) };
    let dotnet = le(opt, dirs, 4).is_some_and(|n| n > 14) && le(opt, clr, 4).is_some_and(|rva| rva != 0);
    put(
        out,
        "type",
        match subsystem {
            _ if chars & 0x2000 != 0 => "DLL library",
            Some(1) => "Windows driver or native executable",
            Some(10..=13) => "EFI executable",
            _ => "Windows executable",
        },
    );
    put(out, "machine", named(&PE_MACHINES, machine).unwrap_or("unknown"));
    if let Some(magic) = magic {
        put(
            out,
            "format",
            pick(&[(0x10b, "PE32"), (0x20b, "PE32+ (64-bit)"), (0x107, "ROM image")], magic, "optional header"),
        );
    }
    if let Some(s) = subsystem {
        put(out, "subsystem", pick(&SUBSYSTEMS, s, "subsystem"));
    }
    put(out, "sections", count.to_string());
    if stamp != 0 {
        put(out, "link timestamp", utc(stamp as i64));
    }
    if dotnet {
        put(out, "runtime", ".NET (CLR)");
    }
    let table = coff + 20 + opt_size;
    for i in 0..(count as usize).min(96) {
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

const CPUS: [(u64, &str); 7] = [
    (7, "x86"),
    (0x0100_0007, "x86-64"),
    (12, "ARM"),
    (0x0100_000c, "ARM64"),
    (0x0200_000c, "ARM64 (32-bit pointers)"),
    (18, "PowerPC"),
    (0x0100_0012, "PowerPC64"),
];

const MACHO_KINDS: [(u64, &str); 12] = [
    (1, "object"),
    (2, "executable"),
    (3, "fixed VM shared library"),
    (4, "core dump"),
    (5, "preloaded executable"),
    (6, "dynamic library"),
    (7, "dynamic linker"),
    (8, "bundle"),
    (9, "dynamic library stub"),
    (10, "debug symbols (dSYM)"),
    (11, "kernel extension"),
    (12, "file set"),
];

/// A Mach-O binary in either width and byte order: its kind, its machine,
/// its load commands, and each segment as a part.
fn macho(b: &[u8], f: &mut Facts) -> Option<()> {
    let (wide, big) = match be(b, 0, 4)? {
        0xfeed_face => (false, true),
        0xcefa_edfe => (false, false),
        0xfeed_facf => (true, true),
        0xcffa_edfe => (true, false),
        0xcafe_babe | 0xcafe_babf => return universal(b, f),
        _ => return None,
    };
    let n = |at: usize, len: usize| num(b, at, len, big);
    f.both("type", pick(&MACHO_KINDS, n(12, 4)?, "file type"));
    f.both("machine", pick(&CPUS, n(4, 4)?, "cpu"));
    let class =
        format!("{}, {}", if wide { "64-bit" } else { "32-bit" }, if big { "big-endian" } else { "little-endian" });
    f.kv("class", class);
    let commands = n(16, 4)?;
    f.kv("load commands", commands.to_string());
    if n(24, 4)? & 0x20_0000 != 0 {
        f.kv("position independent", "yes");
    }
    let mut at = if wide { 32usize } else { 28 };
    for _ in 0..commands.min(256) {
        let (cmd, size) = (n(at, 4)?, n(at + 4, 4)?);
        let span = match cmd {
            1 => Some((n(at + 32, 4)?, n(at + 36, 4)?)),
            0x19 => Some((n(at + 40, 8)?, n(at + 48, 8)?)),
            _ => None,
        };
        if let Some((off, len)) = span {
            f.part(text(b.get(at + 8..at + 24)?), off, len, "segment");
        }
        at = at.checked_add(usize::try_from(size).ok().filter(|s| *s >= 8)?)?;
    }
    Some(())
}

/// A universal binary: one Mach-O per architecture, each a part. Its
/// magic is a Java class's too — the count after it tells them apart.
fn universal(b: &[u8], f: &mut Facts) -> Option<()> {
    let (wide, count) = (be(b, 0, 4)? == 0xcafe_babf, be(b, 4, 4)?);
    if count == 0 || count >= 40 {
        return None;
    }
    f.label = Some("Mach-O universal binary");
    let mut names = Vec::new();
    for i in 0..count as usize {
        let at = 8 + i * if wide { 32 } else { 20 };
        let (Some(cpu), Some(off), Some(size)) = (
            be(b, at, 4),
            be(b, at + 8, if wide { 8 } else { 4 }),
            be(b, at + if wide { 16 } else { 12 }, if wide { 8 } else { 4 }),
        ) else {
            break;
        };
        names.push(pick(&CPUS, cpu, "cpu"));
        f.part(names[i].clone(), off, size, "architecture");
    }
    f.kv("type", "universal binary");
    f.lead(util::counted(count as usize, "architecture", "architectures"));
    f.both("architectures", names.join(", "));
    Some(())
}

/// A Java class: the format version and the Java release it names.
fn class(b: &[u8], f: &mut Facts) -> Option<()> {
    if be(b, 0, 4)? != 0xcafe_babe {
        return None;
    }
    // A class's major version is 45 or more; a universal binary's count
    // of architectures, in the same four bytes, is a handful.
    if be(b, 4, 4)? < 40 {
        return universal(b, f);
    }
    let (minor, major) = (be(b, 4, 2)?, be(b, 6, 2)?);
    f.kv("class format", format!("{major}.{minor}"));
    match major {
        45 => f.both("java version", "Java 1.1"),
        46..=48 => f.both("java version", format!("Java 1.{}", major - 44)),
        49.. => f.both("java version", format!("Java {}", major - 44)),
        _ => {}
    }
    f.kv("constant pool count", be(b, 8, 2)?.to_string());
    Some(())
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
        elf(Bytes::of(&b), &mut out, &mut sections);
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
            elf(Bytes::of(&b), &mut out, &mut sections);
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
        elf(Bytes::of(&b), &mut out, &mut sections);
        // The entry is present; no section row is reachable, so none is pushed.
        assert!(out.iter().any(|(k, _)| k == "entry"), "{out:?}");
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

    fn kv<'a>(out: &'a [(String, String)], k: &str) -> &'a str {
        out.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or_else(|| panic!("no {k}: {out:?}"))
    }

    /// A 32-bit big-endian ELF: one `PT_INTERP`, then a string table and a
    /// symbol table in its section headers.
    fn elf32_be() -> Vec<u8> {
        let mut b = vec![0x7f, b'E', b'L', b'F', 1, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        b.extend_from_slice(&3u16.to_be_bytes()); // ET_DYN
        b.extend_from_slice(&8u16.to_be_bytes()); // MIPS
        b.resize(300, 0);
        b[24..28].copy_from_slice(&0x400u32.to_be_bytes()); // entry
        b[28..32].copy_from_slice(&52u32.to_be_bytes()); // phoff
        b[32..36].copy_from_slice(&180u32.to_be_bytes()); // shoff
        for (at, v) in [(42, 32u16), (44, 1), (46, 40), (48, 3), (50, 1)] {
            b[at..at + 2].copy_from_slice(&v.to_be_bytes());
        }
        // The program header: PT_INTERP, 13 bytes at 100.
        for (at, v) in [(52, 3u32), (56, 100), (68, 13)] {
            b[at..at + 4].copy_from_slice(&v.to_be_bytes());
        }
        b[100..113].copy_from_slice(b"/lib/ld.so.1\0");
        b[120..138].copy_from_slice(b"\0.shstrtab\0.symtab");
        // Section 1: the names (type 3) at 120; section 2: symbols (type 2).
        for (at, v) in [(220, 1u32), (224, 3), (236, 120), (240, 19), (260, 11), (264, 2), (276, 140), (280, 16)] {
            b[at..at + 4].copy_from_slice(&v.to_be_bytes());
        }
        b
    }

    #[test]
    fn a_32_bit_big_endian_elf_says_as_much_as_a_64_bit_one() {
        let (mut out, mut sections) = (Vec::new(), Vec::new());
        elf(Bytes::of(&elf32_be()), &mut out, &mut sections);
        assert_eq!((kv(&out, "type"), kv(&out, "machine")), ("position-independent executable", "MIPS"));
        assert_eq!((kv(&out, "class"), kv(&out, "entry")), ("32-bit, big-endian", "0x400"));
        assert_eq!((kv(&out, "interpreter"), kv(&out, "linking")), ("/lib/ld.so.1", "dynamic"));
        assert_eq!(kv(&out, "symbols"), "not stripped");
        let names: Vec<_> = sections.iter().map(|s| (s.name.as_str(), s.offset, s.size)).collect();
        assert_eq!(names, [("#0", 0, 0), (".shstrtab", 120, 19), (".symtab", 140, 16)]);
    }

    /// A long ELF keeps its section table past the head: the tail has it.
    #[test]
    fn an_elf_s_section_table_is_read_from_the_file_s_tail() {
        let b = elf32_be();
        let file = Bytes { head: &b[..60], tail: &b[100..], size: 300 };
        let (mut out, mut sections) = (Vec::new(), Vec::new());
        elf(file, &mut out, &mut sections);
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[2].name, ".symtab");
        // Every cut of it: fewer facts, never a panic.
        for cut in 0..b.len() {
            elf(Bytes::of(&b[..cut]), &mut Vec::new(), &mut Vec::new());
        }
    }

    /// A PE32+ console program for .NET, linked 2026-12-04 09:30:00 UTC.
    fn pe_sample() -> Vec<u8> {
        let mut b = vec![0u8; 0x80 + 24 + 240 + 40];
        b[..2].copy_from_slice(b"MZ");
        b[0x3c] = 0x80;
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        let coff = 0x84;
        b[coff..coff + 2].copy_from_slice(&0xaa64u16.to_le_bytes());
        b[coff + 2] = 1;
        b[coff + 4..coff + 8].copy_from_slice(&1_796_376_600u32.to_le_bytes());
        b[coff + 16] = 240;
        let opt = coff + 20;
        b[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        b[opt + 68] = 3;
        b[opt + 108] = 16;
        b[opt + 224] = 0x20;
        b[opt + 240..opt + 245].copy_from_slice(b".text");
        b[opt + 240 + 39] = 0x60;
        b
    }

    #[test]
    fn a_pe_says_its_format_and_its_subsystem_apart() {
        let (mut out, mut sections) = (Vec::new(), Vec::new());
        pe(&pe_sample(), &mut out, &mut sections);
        assert_eq!((kv(&out, "type"), kv(&out, "machine")), ("Windows executable", "ARM64"));
        assert_eq!((kv(&out, "format"), kv(&out, "subsystem")), ("PE32+ (64-bit)", "Windows console"));
        assert_eq!((kv(&out, "link timestamp"), kv(&out, "runtime")), ("2026-12-04 09:30:00 UTC", ".NET (CLR)"));
        assert_eq!((sections[0].name.as_str(), sections[0].note.as_str()), (".text", "executable, readable"));
        // An EFI driver and a DLL are named by what they are.
        let mut efi = pe_sample();
        efi[0x84 + 20 + 68] = 11;
        pe(&efi, &mut out, &mut sections);
        assert_eq!(out.iter().rev().find(|(k, _)| k == "subsystem").unwrap().1, "EFI boot service driver");
        for cut in 0..efi.len() {
            pe(&efi[..cut], &mut Vec::new(), &mut Vec::new());
        }
    }

    #[test]
    fn an_mz_without_a_pe_header_says_which_older_kind_it_is() {
        let kind = |b: &[u8]| {
            let mut out = Vec::new();
            pe(b, &mut out, &mut Vec::new());
            out[0].1.clone()
        };
        let mut b = vec![0u8; 0x90];
        b[..2].copy_from_slice(b"MZ");
        assert_eq!(kind(&b), "DOS executable (no PE header)");
        b[0x3c] = 0x80;
        b[0x80..0x82].copy_from_slice(b"NE");
        assert_eq!(kind(&b), "16-bit Windows executable (NE)");
        assert_eq!(kind(b"\xe9\x00\x01 a .com program"), "DOS program or raw code (no MZ header)");
    }

    #[test]
    fn a_macho_says_its_kind_in_either_width_and_byte_order() {
        // 64-bit little-endian ARM64 dylib with one segment.
        let mut b = vec![0u8; 32 + 72];
        b[..4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]);
        for (at, v) in [(4, 0x0100_000cu32), (12, 6), (16, 1), (24, 0x20_0000), (32, 0x19), (36, 72)] {
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        b[40..46].copy_from_slice(b"__TEXT");
        b[80..88].copy_from_slice(&4096u64.to_le_bytes());
        let mut f = Facts::default();
        macho(&b, &mut f);
        assert_eq!(f.lead, ["dynamic library", "ARM64"]);
        assert_eq!(f.meta[2].1, "64-bit, little-endian");
        assert_eq!((f.sections[0].name.as_str(), f.sections[0].size), ("__TEXT", 4096));
        for cut in 0..b.len() {
            macho(&b[..cut], &mut Facts::default());
        }
        // 32-bit big-endian PowerPC executable.
        let mut b = vec![0u8; 28];
        for (at, v) in [(0, 0xfeed_faceu32), (4, 18), (12, 2)] {
            b[at..at + 4].copy_from_slice(&v.to_be_bytes());
        }
        let mut f = Facts::default();
        macho(&b, &mut f);
        assert_eq!(f.lead, ["executable", "PowerPC"]);
        assert_eq!(f.meta[2].1, "32-bit, big-endian");
    }

    #[test]
    fn cafebabe_is_a_java_class_or_a_universal_binary() {
        let mut f = Facts::default();
        class(b"\xca\xfe\xba\xbe\0\0\0\x34\0\x10rest", &mut f);
        assert_eq!(f.lead, ["Java 8"]);
        assert_eq!(f.meta[0].1, "52.0");
        assert_eq!(f.meta[2], ("constant pool count".to_string(), "16".to_string()));
        for (major, java) in [(45u8, "Java 1.1"), (48, "Java 1.4"), (49, "Java 5"), (65, "Java 21")] {
            let mut f = Facts::default();
            class(&[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, major, 0, 1], &mut f);
            assert_eq!(f.lead, [java]);
        }
        let mut b = b"\xca\xfe\xba\xbe\0\0\0\x02".to_vec();
        for (cpu, off, size) in [(0x0100_0007u32, 4096u32, 100u32), (0x0100_000c, 8192, 200)] {
            for v in [cpu, 3, off, size, 12] {
                b.extend_from_slice(&v.to_be_bytes());
            }
        }
        let mut f = Facts::default();
        class(&b, &mut f);
        assert_eq!(f.label, Some("Mach-O universal binary"));
        assert_eq!(f.lead, ["2 architectures", "x86-64, ARM64"]);
        assert_eq!((f.sections[1].name.as_str(), f.sections[1].offset, f.sections[1].size), ("ARM64", 8192, 200));
        for cut in 0..b.len() {
            class(&b[..cut], &mut Facts::default());
        }
    }

    /// The whole reader over real files: a summary that leads with the
    /// facts, a body of parts where there are any, else the hexdump.
    #[test]
    fn a_file_reads_as_its_summary_its_meta_and_its_body() {
        let p = crate::scratch::file("a.nes", b"NES\x1a\x02\x01\x10\x00\0\0\0\0\0\0\0\0");
        let doc = read(&p, Some("rom")).unwrap();
        assert_eq!(doc.summary, "ROM image · NES · 32.0 KB PRG · mapper 1");
        assert!(matches!(doc.body, Body::Hex { .. }));
        assert_eq!(doc.notes, ["the whole file"]);
        let p = crate::scratch::file("a.so", elf32_be());
        let doc = read(&p, Some("elf")).unwrap();
        assert_eq!(doc.summary, "ELF binary · position-independent executable · MIPS");
        assert!(matches!(doc.body, Body::Sections { ref sections } if sections.len() == 3));
        let p = crate::scratch::file("a.bin", [0u8; 64]);
        assert_eq!(read(&p, Some("bin")).unwrap().summary, "Binary data · mostly zero");
        // A fixed VHD keeps its footer in the last 512 bytes of a file far
        // longer than the head: the tail is what finds it.
        let mut vhd = vec![0u8; (1 << 20) + 4096];
        let at = vhd.len() - 512;
        vhd[at..at + 8].copy_from_slice(b"conectix");
        vhd[at + 48..at + 56].copy_from_slice(&(1u64 << 20).to_be_bytes());
        vhd[at + 60..at + 64].copy_from_slice(&2u32.to_be_bytes());
        let p = crate::scratch::file("a.vhd", vhd);
        assert_eq!(read(&p, Some("vhd")).unwrap().summary, "Virtual disk · VHD · 1.0 MB");
    }
}
