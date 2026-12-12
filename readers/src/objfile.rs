//! Object files and libraries: a COFF object's sections, symbols and
//! relocation counts (the `.obj` a Windows compiler writes, MinGW's
//! `.o`), and a static library's members with its symbol index.

use crate::binkit::{LIST, Out, READ_CAP, Src, be, group, le, named, strz, text, unix_time};
use crate::sig::Hit;
use crate::util;

const MACHINES: [(u64, &str); 9] = [
    (0x14c, "x86"),
    (0x8664, "x86-64"),
    (0x1c0, "ARM"),
    (0x1c2, "ARM (Thumb)"),
    (0x1c4, "ARM (Thumb-2)"),
    (0xaa64, "ARM64"),
    (0xa641, "ARM64EC"),
    (0x5064, "RISC-V 64"),
    (0x200, "Itanium"),
];

/// The class id that marks a big object (`/bigobj`: more than 65 279 sections).
const BIGOBJ: [u8; 16] =
    [0xc7, 0xa1, 0xba, 0xd1, 0xee, 0xba, 0xa9, 0x4b, 0xaf, 0x20, 0xfa, 0xf6, 0x6a, 0xa4, 0xdc, 0xb8];

/// A COFF object's header, whichever of the two it has.
struct Coff {
    big: bool,
    machine: u64,
    stamp: u64,
    sections: u64,
    symtab: u64,
    symbols: u64,
    /// Where the section table starts.
    table: u64,
}

/// The header of a COFF object, when the bytes are one: a machine that
/// exists, no optional header, and a symbol table that follows the
/// section table.
fn coff(b: &[u8]) -> Option<Coff> {
    let c = if le(b, 0, 2)? == 0 && le(b, 2, 2)? == 0xffff {
        if le(b, 4, 2)? < 2 || b.get(12..28)? != BIGOBJ {
            return None;
        }
        Coff {
            big: true,
            machine: le(b, 6, 2)?,
            stamp: le(b, 8, 4)?,
            sections: le(b, 44, 4)?,
            symtab: le(b, 48, 4)?,
            symbols: le(b, 52, 4)?,
            table: 56,
        }
    } else {
        // No optional header: that is what tells an object from an image.
        if le(b, 16, 2)? != 0 {
            return None;
        }
        Coff {
            big: false,
            machine: le(b, 0, 2)?,
            stamp: le(b, 4, 4)?,
            sections: le(b, 2, 2)?,
            symtab: le(b, 8, 4)?,
            symbols: le(b, 12, 4)?,
            table: 20,
        }
    };
    let end = c.table + 40 * c.sections;
    let fits = c.sections >= 1 && (c.symtab == 0 && c.symbols == 0 || c.symtab >= end && c.symbols > 0);
    // The first section's name is text, and its bytes lie past the headers.
    let first = b.get(c.table as usize..c.table as usize + 40)?;
    let texty = first[0] != 0 && first[..8].iter().all(|ch| *ch == 0 || ch.is_ascii_graphic());
    let raw = le(first, 20, 4)?;
    (named(&MACHINES, c.machine).is_some() && fits && texty && (raw == 0 || raw >= end)).then_some(c)
}

/// By signature: the file's first bytes (up to 1 MB), when no core
/// signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    coff(head).map(|c| ("coff", if c.big { "COFF big object header" } else { "COFF object header" }))
}

/// A closer look at what the core named `id`: an `ar` archive whose first
/// member is a symbol index is a library of objects.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    let first = head.get(8..24)?;
    let bsd = crate::binkit::find(&head[..head.len().min(120)], b"__.SYMDEF").is_some();
    (id == "ar" && (first.starts_with(b"/ ") || first.starts_with(b"/SYM64/ ") || bsd))
        .then_some(("staticlib", "an ar archive that opens with a symbol index"))
}

/// The view of a file of format `id`: nothing when the id is not this
/// module's, or the bytes are not what it says.
pub fn read(id: &str, src: &Src, _name: &str) -> Option<Out> {
    match id {
        "coff" => object(src),
        "staticlib" => library(src),
        _ => None,
    }
}

/// A COFF object: its machine and time, each section with its size,
/// relocations and kind, then the symbols it defines and the ones it
/// asks the linker for.
fn object(src: &Src) -> Option<Out> {
    let c = coff(src.head())?;
    let mut o = Out::default();
    o.both("machine", named(&MACHINES, c.machine)?);
    if c.big {
        o.kv("format", "big object (/bigobj)");
    }
    match unix_time(c.stamp) {
        Some(t) => o.kv("time stamp", t),
        None => o.kv(
            "time stamp",
            if c.stamp == 0 { "none (a reproducible build)".to_string() } else { format!("0x{:08x}", c.stamp) },
        ),
    }
    // The string table follows the symbols: long section and symbol names.
    let step = if c.big { 20 } else { 18 };
    let strings_at = c.symtab + step as u64 * c.symbols;
    let strings = if c.symtab == 0 {
        Default::default()
    } else {
        src.upto(strings_at, le(&src.upto(strings_at, 4), 0, 4).unwrap_or(0).min(READ_CAP as u64) as usize)
    };
    let table = src.upto(c.table, (c.sections as usize).min(4096) * 40);
    let (mut rows, mut relocs, mut code, mut data, mut debug) = (Vec::new(), 0u64, 0u64, 0u64, Vec::new());
    let mut names = Vec::new();
    for r in table.as_chunks::<40>().0 {
        let n = |at: usize, len: usize| le(r, at, len).unwrap_or(0);
        let short = text(&r[..8]);
        let name = match short.strip_prefix('/').and_then(|at| at.parse::<usize>().ok()) {
            Some(at) => strz(&strings, at),
            None => short,
        };
        let (size, raw, nreloc, f) = (n(16, 4), n(20, 4), n(32, 2), n(36, 4));
        relocs += nreloc;
        let kind = match f {
            _ if f & 0x20 != 0 => {
                code += size;
                "code"
            }
            _ if f & 0x80 != 0 => "uninitialised data",
            _ if f & 0x200 != 0 => "linker directives",
            _ if f & 0x0200_0000 != 0 => "debug (discardable)",
            _ if f & 0x40 != 0 => {
                data += size;
                "data"
            }
            _ => "section",
        };
        match name.as_str() {
            ".debug$S" | ".debug$T" if !debug.contains(&"CodeView") => debug.push("CodeView"),
            ".debug_info" => debug.push("DWARF"),
            ".drectve" => o.kv("linker directives", text(&src.upto(raw, size.min(1024) as usize))),
            _ => {}
        }
        let mut v = format!("{kind} · {} at 0x{raw:x}", util::size(size));
        if nreloc > 0 {
            v.push_str(&format!(" · {}", util::counted(nreloc as usize, "relocation", "relocations")));
        }
        if f & 0x1000 != 0 {
            v.push_str(" · COMDAT");
        }
        let align = f >> 20 & 15;
        if align > 0 {
            v.push_str(&format!(" · align {}", 1u32 << (align - 1)));
        }
        names.push(name.clone());
        rows.push((name, v));
    }
    o.kv("sections", c.sections.to_string());
    o.kv("code", util::size(code));
    o.kv("data", util::size(data));
    o.kv("relocations", relocs.to_string());
    if !debug.is_empty() {
        o.kv("debug info", debug.join(", "));
    }
    // Symbols: each may be followed by auxiliary records that are not symbols.
    let syms = src.upto(c.symtab, (c.symbols as usize).saturating_mul(step).min(READ_CAP));
    let (mut defined, mut undefined, mut ndef, mut nundef, mut skip) = (Vec::new(), Vec::new(), 0usize, 0usize, 0u64);
    let records: Vec<&[u8]> = syms.chunks_exact(step).collect();
    for (i, r) in records.iter().enumerate() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        let (value, section) = (le(r, 8, 4).unwrap_or(0), le(r, 12, if c.big { 4 } else { 2 }).unwrap_or(0));
        let (class, aux) = (r[step - 2], r[step - 1]);
        skip = u64::from(aux);
        let name = if r[..4] == [0; 4] { strz(&strings, le(r, 4, 4).unwrap_or(0) as usize) } else { text(&r[..8]) };
        match (class, section) {
            // The compiler's own mark: its product and build numbers.
            (3, _) if name == "@comp.id" => {
                o.kv("compiler", format!("Microsoft toolchain, product {} build {}", value >> 16, value & 0xffff))
            }
            // A file symbol's name is its auxiliary record.
            (103, _) if aux > 0 && o.get("source file").is_none() => {
                o.kv("source file", text(records.get(i + 1).copied().unwrap_or_default()));
            }
            (2 | 105, 0) => {
                nundef += 1;
                if undefined.len() < LIST {
                    undefined.push((name, if class == 105 { "weak".into() } else { String::new() }));
                }
            }
            (2, s) => {
                ndef += 1;
                if defined.len() < LIST {
                    let place = names.get((s as usize).wrapping_sub(1)).cloned().unwrap_or_else(|| "absolute".into());
                    defined.push((name, format!("{place} + 0x{value:x}")));
                }
            }
            _ => {}
        }
    }
    o.kv("symbols", format!("{} records: {ndef} defined, {nundef} undefined", c.symbols));
    o.lead(util::counted(c.sections as usize, "section", "sections"));
    o.lead(format!("{ndef} defined, {nundef} undefined symbols"));
    let mut nodes = Vec::new();
    group(&mut nodes, "defined symbols", ndef, defined);
    group(&mut nodes, "undefined symbols", nundef, undefined);
    group(&mut nodes, "sections", c.sections as usize, rows);
    o.tree(nodes);
    Some(o)
}

/// What an archive member is, by its first bytes.
fn member_kind(b: &[u8]) -> String {
    if b.starts_with(b"\x7fELF") {
        let machine = if b.get(5) == Some(&2) { be(b, 18, 2) } else { le(b, 18, 2) }.unwrap_or(0);
        let name = match machine {
            3 => "x86",
            62 => "x86-64",
            40 => "ARM",
            183 => "AArch64",
            243 => "RISC-V",
            8 => "MIPS",
            _ => "",
        };
        return format!("ELF object {name}").trim().to_string();
    }
    if let Some(c) = coff(b) {
        return format!("COFF object {}", named(&MACHINES, c.machine).unwrap_or_default());
    }
    match b {
        [0xcf, 0xfa, 0xed, 0xfe, ..] | [0xce, 0xfa, 0xed, 0xfe, ..] => "Mach-O object".into(),
        [b'B', b'C', 0xc0, 0xde, ..] => "LLVM bitcode".into(),
        // A short import record: it names a DLL's function, holds no code.
        [0, 0, 0xff, 0xff, ..] => "import record".into(),
        _ => "data".into(),
    }
}

/// A static library: the `ar` members walked (their names through the
/// long-name table), what each is, and the symbol index — how many
/// symbols it offers, and the first of them with the member they live in.
fn library(src: &Src) -> Option<Out> {
    if !src.head().starts_with(b"!<arch>\n") {
        return None;
    }
    let mut o = Out::default();
    let (mut at, mut long, mut rows, mut total, mut kinds) =
        (8u64, Vec::new(), Vec::new(), 0usize, Vec::<(String, usize)>::new());
    let (mut index, mut symbols): (Vec<(String, String)>, usize) = (Vec::new(), 0);
    // Where each member starts, to name the member a symbol lives in.
    let mut starts: Vec<(u64, String)> = Vec::new();
    let mut pending: Vec<(String, u64)> = Vec::new();
    let mut bytes = 0u64;
    for _ in 0..1_000_000 {
        let Some(h) = src.at(at, 60).filter(|h| h.ends_with(b"`\n")) else { break };
        let field = |a: usize, b: usize| String::from_utf8_lossy(&h[a..b]).trim().to_string();
        let size: u64 = field(48, 58).parse().unwrap_or(0);
        let raw = field(0, 16);
        let (mut body, mut len) = (at + 60, size);
        let name = if let Some(n) = raw.strip_prefix("#1/").and_then(|n| n.parse::<u64>().ok()) {
            // BSD: the name is the first bytes of the member.
            let name = text(&src.upto(body, n.min(1024) as usize));
            body += n;
            len = len.saturating_sub(n);
            name
        } else if let Some(off) = raw.strip_prefix('/').and_then(|n| n.parse::<usize>().ok()) {
            let s = long.get(off..).unwrap_or_default();
            let end = s.iter().position(|c| *c == b'\n' || *c == 0).unwrap_or(s.len());
            String::from_utf8_lossy(&s[..end]).trim_end_matches('/').to_string()
        } else if raw == "/" || raw == "//" || raw == "/SYM64/" {
            raw.clone()
        } else {
            raw.trim_end_matches('/').to_string()
        };
        match name.as_str() {
            // The index: a count, that many member offsets, then the names.
            "/" | "/SYM64/" if symbols == 0 => {
                let w = if name == "/" { 4 } else { 8 };
                let b = src.upto(body, len.min(READ_CAP as u64) as usize);
                let count = be(&b, 0, w).unwrap_or(0) as usize;
                let mut names = b.get(w + count.saturating_mul(w)..).unwrap_or_default().split(|c| *c == 0);
                for i in 0..count.min(b.len() / w) {
                    let Some(n) = names.next() else { break };
                    if pending.len() < LIST {
                        pending.push((text(n), be(&b, w + i * w, w).unwrap_or(0)));
                    }
                }
                symbols = count;
            }
            "/" => {}
            "//" => long = src.upto(body, len.min(READ_CAP as u64) as usize).into_owned(),
            "__.SYMDEF" | "__.SYMDEF SORTED" | "__.SYMDEF_64" => {
                // BSD: a byte count of (name offset, member offset) pairs, then the strings.
                let b = src.upto(body, len.min(READ_CAP as u64) as usize);
                let pairs = le(&b, 0, 4).unwrap_or(0) as usize / 8;
                let strings = b.get(8 + pairs * 8..).unwrap_or_default();
                symbols = pairs;
                for i in 0..pairs.min(LIST) {
                    pending.push((
                        strz(strings, le(&b, 4 + i * 8, 4).unwrap_or(0) as usize),
                        le(&b, 8 + i * 8, 4).unwrap_or(0),
                    ));
                }
            }
            _ => {
                total += 1;
                bytes += len;
                let kind = member_kind(&src.upto(body, 64));
                match kinds.iter_mut().find(|(k, _)| *k == kind) {
                    Some(k) => k.1 += 1,
                    None => kinds.push((kind.clone(), 1)),
                }
                starts.push((at, name.clone()));
                if rows.len() < crate::schema::ROW_CAP {
                    rows.push(vec![
                        name,
                        kind,
                        util::size(len),
                        field(16, 28).parse().ok().and_then(unix_time).unwrap_or_default(),
                    ]);
                }
            }
        }
        at = (at + 60).checked_add(size + (size & 1))?;
    }
    for (name, off) in pending {
        let member = starts.iter().find(|(at, _)| *at == off).map(|(_, n)| n.clone()).unwrap_or_default();
        index.push((name, member));
    }
    kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
    o.lead(util::counted(total, "member", "members"));
    o.kv("members", total.to_string());
    if let Some((kind, _)) = kinds.first() {
        o.lead(kind.clone());
    }
    o.kv("holds", kinds.iter().map(|(k, n)| format!("{n} × {k}")).collect::<Vec<_>>().join(", "));
    o.kv("members' bytes", util::size(bytes));
    if symbols > 0 {
        o.lead(util::counted(symbols, "symbol", "symbols"));
        o.kv("symbol index", format!("{symbols} symbols"));
        let first: Vec<String> =
            index.iter().take(12).map(|(n, m)| if m.is_empty() { n.clone() } else { format!("{n} ({m})") }).collect();
        o.kv("first symbols", first.join(", "));
    } else {
        o.kv("symbol index", "empty");
    }
    o.table(&["member", "kind", "size", "modified"], rows, total);
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Body;

    /// An x86-64 COFF object: `.text` with a relocation and a section
    /// whose long name lives in the string table, one defined and one
    /// undefined symbol.
    pub(crate) fn obj() -> Vec<u8> {
        let mut b = vec![0u8; 20 + 80];
        let put =
            |b: &mut Vec<u8>, at: usize, v: u32, len: usize| b[at..at + len].copy_from_slice(&v.to_le_bytes()[..len]);
        put(&mut b, 0, 0x8664, 2);
        put(&mut b, 2, 2, 2);
        put(&mut b, 4, 1_796_376_600, 4);
        put(&mut b, 8, 116, 4);
        put(&mut b, 12, 3, 4);
        b[20..25].copy_from_slice(b".text");
        put(&mut b, 36, 16, 4);
        put(&mut b, 40, 100, 4);
        put(&mut b, 52, 1, 2);
        put(&mut b, 56, 0x6050_0020, 4);
        b[60..62].copy_from_slice(b"/4");
        put(&mut b, 96, 0x4210_0040, 4);
        b.extend([0x90; 16]);
        let sym = |name: &[u8], value: u32, section: u16, class: u8| {
            let mut s = vec![0u8; 18];
            s[..name.len()].copy_from_slice(name);
            s[8..12].copy_from_slice(&value.to_le_bytes());
            s[12..14].copy_from_slice(&section.to_le_bytes());
            s[16] = class;
            s
        };
        b.extend(sym(b"main", 4, 1, 2));
        b.extend(sym(b"puts", 0, 0, 2));
        b.extend(sym(b"@comp.id", 0x0105_7a1c, 0xffff, 3));
        b.extend(18u32.to_le_bytes());
        b.extend(b".debug_frame\0\0");
        b
    }

    fn ar(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut b = b"!<arch>\n".to_vec();
        for (name, body) in members {
            b.extend(format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", 1_796_376_600, 0, 0, 644, body.len()).bytes());
            b.extend(*body);
            if body.len() % 2 == 1 {
                b.push(b'\n');
            }
        }
        b
    }

    #[test]
    fn a_coff_object_lists_its_sections_and_symbols() {
        let b = obj();
        assert_eq!(crate::detect::detect_name(&b, "main.obj").format.id, "coff");
        assert_eq!(crate::detect::detect_name(&b, "main.o").format.id, "coff");
        let o = read("coff", &Src::mem(&b), "main.obj").unwrap();
        assert_eq!(o.lead, ["x86-64", "2 sections", "1 defined, 1 undefined symbols"]);
        assert_eq!((o.get("time stamp"), o.get("relocations")), (Some("2026-12-04 09:30:00 UTC"), Some("1")));
        assert_eq!(o.get("compiler"), Some("Microsoft toolchain, product 261 build 31260"));
        assert_eq!((o.get("code"), o.get("debug info")), (Some("16 B"), None));
        let Some(Body::Tree { nodes }) = &o.body else { panic!("no tree") };
        let row = |l: &str| nodes.iter().find(|n| n.label == l).map(|n| n.value.as_str());
        assert_eq!(row(".text"), Some("code · 16 B at 0x64 · 1 relocation · align 16"));
        assert_eq!(row(".debug_frame"), Some("debug (discardable) · 0 B at 0x0 · align 1"));
        assert_eq!((row("main"), row("puts")), (Some(".text + 0x4"), Some("")));
        // Words, an image and a cut object are no object.
        assert!(coff(b"just some words, nothing more than that, really nothing").is_none());
        for cut in 0..b.len() {
            read("coff", &Src::mem(&b[..cut]), "");
        }
        for at in 0..100 {
            let mut bad = b.clone();
            bad[at] = 0xff;
            read("coff", &Src::mem(&bad), "");
        }
    }

    #[test]
    fn a_big_object_is_a_coff_object_too() {
        let mut b = vec![0u8; 56 + 40];
        b[2..4].copy_from_slice(&[0xff, 0xff]);
        b[4] = 2;
        b[6..8].copy_from_slice(&0xaa64u16.to_le_bytes());
        b[12..28].copy_from_slice(&BIGOBJ);
        b[44] = 1;
        b[56..61].copy_from_slice(b".data");
        b[56 + 36] = 0x40;
        assert_eq!(crate::detect::detect_name(&b, "big.obj").format.id, "coff");
        let o = read("coff", &Src::mem(&b), "").unwrap();
        assert_eq!((o.lead[0].as_str(), o.get("format")), ("ARM64", Some("big object (/bigobj)")));
    }

    #[test]
    fn a_static_library_lists_its_members_and_its_symbol_index() {
        let object = obj();
        // The index names `main` in the member at offset 8 + 60 + 16 + 60 + 22.
        let mut index = 1u32.to_be_bytes().to_vec();
        index.extend(166u32.to_be_bytes());
        index.extend(b"main\0\0\0\0");
        let lib = ar(&[
            ("/", &index),
            ("//", b"a_long_member_name.o/\n"),
            ("/0", &object),
            ("b.o/", b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x01\0\x3e\0"),
        ]);
        assert_eq!(crate::detect::detect_name(&lib, "libx.a").format.id, "staticlib");
        let o = read("staticlib", &Src::mem(&lib), "libx.a").unwrap();
        assert_eq!(o.lead, ["2 members", "COFF object x86-64", "1 symbol"]);
        assert_eq!(o.get("holds"), Some("1 × COFF object x86-64, 1 × ELF object x86-64"));
        assert_eq!(o.get("first symbols"), Some("main (a_long_member_name.o)"));
        let Some(Body::Table { rows, total, .. }) = &o.body else { panic!("no table") };
        assert_eq!(*total, 2);
        assert_eq!((rows[0][0].as_str(), rows[0][1].as_str()), ("a_long_member_name.o", "COFF object x86-64"));
        assert_eq!(rows[0][2], util::size(object.len() as u64));
        assert_eq!((rows[1][0].as_str(), rows[1][3].as_str()), ("b.o", "2026-12-04 09:30:00 UTC"));
        // A plain ar archive stays the archive reader's.
        assert_eq!(crate::detect::detect_name(&ar(&[("notes.txt/", b"hello")]), "x.a").format.id, "ar");
        for cut in 0..lib.len() {
            read("staticlib", &Src::mem(&lib[..cut]), "");
        }
    }
}
