//! Windows and DOS programs: PE images (exe, dll, sys, efi…) by their
//! own tables — what they import and export, their version resource,
//! who signed them, their .NET metadata, their debug record — and the
//! older MZ, NE and LE/LX programs by their headers. Every RVA goes
//! through the section table and every read is checked; nothing is run.

use crate::binkit::{LIST, Out, Src, entropy, find, flags, guid, le, named, pick, text, unix_time, utf16le};
use crate::schema::Node;
use crate::util;
use std::borrow::Cow;

const MACHINES: [(u64, &str); 14] = [
    (0x14c, "x86"),
    (0x8664, "x86-64"),
    (0x1c0, "ARM"),
    (0x1c2, "ARM (Thumb)"),
    (0x1c4, "ARM (Thumb-2)"),
    (0xaa64, "ARM64"),
    (0xa641, "ARM64EC"),
    (0x200, "Itanium"),
    (0xebc, "EFI byte code"),
    (0x5032, "RISC-V 32"),
    (0x5064, "RISC-V 64"),
    (0x6264, "LoongArch64"),
    (0x166, "MIPS"),
    (0x1f0, "PowerPC"),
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

const RESOURCE_TYPES: [(u64, &str); 20] = [
    (1, "cursor"),
    (2, "bitmap"),
    (3, "icon"),
    (4, "menu"),
    (5, "dialog"),
    (6, "string table"),
    (7, "font directory"),
    (8, "font"),
    (9, "accelerators"),
    (10, "raw data"),
    (11, "message table"),
    (12, "cursor group"),
    (14, "icon group"),
    (16, "version"),
    (17, "dialog include"),
    (19, "plug and play"),
    (20, "VxD"),
    (21, "animated cursor"),
    (22, "animated icon"),
    (24, "manifest"),
];

const DLL_FLAGS: [(u64, &str); 7] = [
    (0x40, "ASLR"),
    (0x20, "high-entropy VA"),
    (0x100, "DEP"),
    (0x4000, "control flow guard"),
    (0x80, "forced integrity"),
    (0x1000, "AppContainer"),
    (0x400, "no SEH"),
];

/// Section names only a packer writes.
const PACKERS: [(&str, &str); 9] = [
    ("UPX0", "UPX"),
    ("UPX1", "UPX"),
    (".aspack", "ASPack"),
    (".themida", "Themida"),
    (".vmp0", "VMProtect"),
    (".MPRESS1", "MPRESS"),
    (".petite", "Petite"),
    (".nsp0", "NsPack"),
    (".enigma1", "Enigma"),
];

/// One section: where it loads and where the file keeps it.
struct Sec {
    name: String,
    vaddr: u64,
    vsize: u64,
    raw: u64,
    rawsize: u64,
    flags: u64,
}

/// A PE image and how its addresses are found in the file.
struct Pe<'a> {
    src: &'a Src<'a>,
    secs: Vec<Sec>,
    plus: bool,
    /// The optional header's end: an RVA below it is the headers' own.
    headers: u64,
}

impl Pe<'_> {
    /// The file offset of a loaded address.
    fn off(&self, rva: u64) -> Option<u64> {
        if rva < self.headers {
            return Some(rva);
        }
        self.secs
            .iter()
            .find(|s| rva >= s.vaddr && rva - s.vaddr < s.rawsize)
            .and_then(|s| s.raw.checked_add(rva - s.vaddr))
    }

    /// Up to `n` bytes at a loaded address.
    fn at(&self, rva: u64, n: usize) -> Cow<'_, [u8]> {
        self.off(rva).map(|off| self.src.upto(off, n)).unwrap_or_default()
    }

    /// The C string at a loaded address.
    fn str(&self, rva: u64) -> String {
        text(&self.at(rva, 256))
    }
}

/// Read a Windows or DOS program named `name` (lowercase).
pub fn read(src: &Src, name: &str) -> Option<Out> {
    let b = src.head();
    let mut o = Out::default();
    if !b.starts_with(b"MZ") && !b.starts_with(b"ZM") {
        // A .com program is raw 16-bit code loaded at 0x100: no header at all.
        if !name.ends_with(".com") || b.is_empty() || src.size() > 0xff00 {
            return None;
        }
        o.label = Some("DOS program (.com)".into());
        o.kv("type", "DOS .com program: raw 16-bit code, loaded at 0100h");
        o.kv("code size", util::size(src.size()));
        o.kv(
            "starts with",
            match b[0] {
                0xe9 | 0xeb => "a jump over its data",
                0xb4 | 0xb8 | 0xba => "a register load (a DOS call follows)",
                _ => "code",
            },
        );
        return Some(o);
    }
    let lfanew = le(b, 0x3c, 4).unwrap_or(0);
    let sig = src.upto(lfanew, 4);
    match &sig[..sig.len().min(2)] {
        b"PE" if sig.starts_with(b"PE\0\0") && lfanew >= 0x40 => pe(src, lfanew + 4, &mut o),
        b"NE" if lfanew >= 0x40 => ne(src, lfanew, &mut o),
        b"LE" | b"LX" if lfanew >= 0x40 => lx(src, lfanew, &mut o),
        _ => mz(b, src.size(), &mut o),
    };
    Some(o)
}

/// A plain DOS program: what its MZ header says of its load.
fn mz(b: &[u8], size: u64, o: &mut Out) -> Option<()> {
    o.label = Some("DOS executable".into());
    o.kv("type", "DOS executable (MZ)");
    let n = |at: usize| le(b, at, 2).unwrap_or(0);
    let (last, pages) = (n(2), n(4));
    let image = (pages * 512).saturating_sub(if last == 0 { 0 } else { 512u64.saturating_sub(last) });
    o.kv("load image", util::size(image.saturating_sub(n(8) * 16)));
    o.kv("header", util::size(n(8) * 16));
    o.kv("relocations", n(6).to_string());
    o.kv("entry", format!("{:04x}:{:04x}", n(0x16), n(0x14)));
    o.kv("stack", format!("{:04x}:{:04x}", n(0x0e), n(0x10)));
    o.kv("memory needed", format!("{} beyond the image", util::size(n(0x0a) * 16)));
    if size > image && image > 0 {
        o.kv("overlay", format!("{} after the load image", util::size(size - image)));
    }
    for (needle, what) in [(&b"PKLITE"[..], "PKLITE"), (b"LZ91", "LZEXE"), (b"LZ09", "LZEXE"), (b"diet", "DIET")] {
        if find(&b[..b.len().min(512)], needle).is_some() {
            o.both("packed by", what);
        }
    }
    Some(())
}

/// A 16-bit Windows or OS/2 program: its module name and description,
/// its target, its segments.
fn ne(src: &Src, at: u64, o: &mut Out) -> Option<()> {
    let h = src.upto(at, 0x40);
    let n = |off: usize, len: usize| le(&h, off, len).unwrap_or(0);
    let os = pick(
        &[(1, "OS/2"), (2, "Windows"), (3, "DOS 4"), (4, "Windows 386"), (5, "Borland OS Services")],
        n(0x36, 1),
        "OS",
    );
    let dll = n(0x0c, 2) & 0x8000 != 0;
    o.label = Some(format!("16-bit {os} {}", if dll { "library" } else { "executable" }));
    o.kv("type", format!("16-bit {os} {} (NE)", if dll { "library" } else { "executable" }));
    // The resident names table opens with the module's own name; the
    // non-resident one with its description.
    let pascal = |b: &[u8]| b.split_first().map(|(len, s)| text(&s[..s.len().min(*len as usize)])).unwrap_or_default();
    let module = pascal(&src.upto(at + n(0x26, 2), 256));
    if !module.is_empty() {
        o.both("module", module);
    }
    let said = pascal(&src.upto(n(0x2c, 4), 256));
    if !said.is_empty() {
        o.both("description", said);
    }
    o.kv("linker", format!("{}.{}", n(2, 1), n(3, 1)));
    if n(0x3e, 2) != 0 {
        o.kv("expects", format!("{os} {}.{}", n(0x3f, 1), n(0x3e, 1)));
    }
    o.kv("entry", format!("{:04x}:{:04x}", n(0x16, 2), n(0x14, 2)));
    let (count, shift) = (n(0x1c, 2), n(0x32, 2).min(16));
    o.kv("segments", count.to_string());
    let table = src.upto(at + n(0x22, 2), (count as usize).min(LIST) * 8);
    let rows = table.as_chunks::<8>().0.iter().enumerate().map(|(i, r)| {
        let (sector, len, f) = (le(r, 0, 2).unwrap_or(0), le(r, 2, 2).unwrap_or(0), le(r, 4, 2).unwrap_or(0));
        let kind = if f & 1 != 0 { "data" } else { "code" };
        (format!("segment {}", i + 1), format!("{kind} · off 0x{:x} · {}", sector << shift, util::size(len)))
    });
    let mut nodes = Vec::new();
    crate::binkit::group(&mut nodes, "segments", count as usize, rows);
    o.tree(nodes);
    Some(())
}

/// An OS/2 or VxD linear executable: its module, its machine, its objects.
fn lx(src: &Src, at: u64, o: &mut Out) -> Option<()> {
    let h = src.upto(at, 0xb0);
    let n = |off: usize, len: usize| le(&h, off, len).unwrap_or(0);
    let lx = h.starts_with(b"LX");
    let os = pick(&[(1, "OS/2"), (2, "Windows"), (3, "DOS 4"), (4, "Windows 386 (VxD)")], n(0x0a, 2), "OS");
    o.label = Some(format!("{os} linear executable"));
    o.kv("type", format!("{os} linear executable ({})", if lx { "LX" } else { "LE" }));
    o.both("machine", pick(&[(1, "80286"), (2, "80386"), (3, "80486"), (4, "Pentium")], n(0x08, 2), "cpu"));
    let names = src.upto(at + n(0x58, 4), 256);
    if let Some((len, s)) = names.split_first() {
        let module = text(&s[..s.len().min(*len as usize)]);
        if !module.is_empty() {
            o.both("module", module);
        }
    }
    o.kv("module version", n(0x0c, 4).to_string());
    o.kv("kind", if n(0x10, 4) & 0x8000 != 0 { "library" } else { "program" });
    o.kv("pages", format!("{} of {}", n(0x14, 4), util::size(n(0x28, 4))));
    o.kv("objects", n(0x44, 4).to_string());
    o.kv("entry", format!("object {} + 0x{:x}", n(0x18, 4), n(0x1c, 4)));
    Some(())
}

/// A PE image, its COFF header at `coff`.
fn pe(src: &Src, coff: u64, o: &mut Out) -> Option<()> {
    let h = src.upto(coff, 20);
    let n = |b: &[u8], at: usize, len: usize| le(b, at, len).unwrap_or(0);
    let (machine, count, stamp, opt_size, chars) = (n(&h, 0, 2), n(&h, 2, 2), n(&h, 4, 4), n(&h, 16, 2), n(&h, 18, 2));
    let opt = src.upto(coff + 20, opt_size as usize);
    let magic = n(&opt, 0, 2);
    let plus = magic == 0x20b;
    let subsystem = n(&opt, 68, 2);
    let dll_flags = n(&opt, 70, 2);
    // The data directories: (RVA, size) pairs after the fixed fields.
    let dirs_at = if plus { 112 } else { 96 };
    let dir_count = n(&opt, dirs_at - 4, 4).min(16) as usize;
    let dir = |i: usize| {
        (i < dir_count).then(|| (n(&opt, dirs_at + 8 * i, 4), n(&opt, dirs_at + 8 * i + 4, 4))).filter(|d| d.0 != 0)
    };
    let table = src.upto(coff + 20 + opt_size, (count as usize).min(96) * 40);
    // A GNU linker keeps a COFF symbol table after the sections, and in
    // its string table the section names longer than eight bytes (`/4`).
    let (symtab, symbols) = (n(&h, 8, 4), n(&h, 12, 4));
    let strtab = symtab + 18 * symbols;
    let symtab_len = if symtab != 0 { 18 * symbols + le(&src.upto(strtab, 4), 0, 4).unwrap_or(0) } else { 0 };
    let long_name = |r: &[u8]| {
        let short = text(&r[..8]);
        match short.strip_prefix('/').and_then(|at| at.parse::<u64>().ok()) {
            Some(at) if symtab != 0 => text(&src.upto(strtab + at, 64)),
            _ => short,
        }
    };
    let secs: Vec<Sec> = table
        .as_chunks::<40>()
        .0
        .iter()
        .map(|r| Sec {
            name: long_name(r),
            vsize: n(r, 8, 4),
            vaddr: n(r, 12, 4),
            rawsize: n(r, 16, 4),
            raw: n(r, 20, 4),
            flags: n(r, 36, 4),
        })
        .collect();
    let p = Pe { src, secs, plus, headers: n(&opt, 60, 4).max(coff + 20 + opt_size) };

    let kind = match subsystem {
        _ if chars & 0x2000 != 0 => "DLL library",
        1 => "Windows driver or native executable",
        10..=13 => "EFI executable",
        _ => "Windows executable",
    };
    o.kv("type", kind);
    if !matches!(subsystem, 2 | 3 | 10..=13) || chars & 0x2000 != 0 {
        o.lead(kind);
    }
    o.both("machine", named(&MACHINES, machine).map_or_else(|| format!("machine 0x{machine:x}"), str::to_string));
    if !opt.is_empty() {
        o.kv(
            "format",
            pick(&[(0x10b, "PE32"), (0x20b, "PE32+ (64-bit)"), (0x107, "ROM image")], magic, "optional header"),
        );
        let sub = pick(&SUBSYSTEMS, subsystem, "subsystem");
        o.kv("subsystem", sub.clone());
        if chars & 0x2000 == 0 && subsystem != 1 {
            o.lead(
                sub.trim_start_matches("Windows ").replace("GUI", "GUI program").replace("console", "console program"),
            );
        }
        let word = if plus { 8 } else { 4 };
        o.kv("image base", format!("0x{:x}", n(&opt, if plus { 24 } else { 28 }, word)));
        o.kv("entry", format!("RVA 0x{:x}", n(&opt, 16, 4)));
        o.kv("linker", format!("{}.{}", n(&opt, 2, 1), n(&opt, 3, 1)));
        if n(&opt, 40, 2) != 0 {
            o.kv("needs", format!("Windows {}.{}", n(&opt, 48, 2).max(n(&opt, 40, 2)), n(&opt, 50, 2)));
        }
        // The loader's hardening flags mean something to Windows alone.
        if !matches!(subsystem, 10..=13) {
            let hard = flags(dll_flags & 0x55e0, &DLL_FLAGS);
            o.kv("hardening", if hard.is_empty() { "none declared".into() } else { hard });
        }
    }
    // A reproducible build keeps a hash where the time would be.
    let repro = debug(&p, dir(6), o);
    match unix_time(stamp) {
        Some(t) if !repro => o.kv("link timestamp", t),
        _ if stamp != 0 => o.kv("link timestamp", format!("0x{stamp:08x} (a build hash, not a time)")),
        _ => {}
    }
    let mut nodes = Vec::new();
    let managed = dotnet(&p, dir(14), o, &mut nodes);
    if managed {
        o.lead(".NET");
    }
    let signer = signature(&p, dir(4), o, &mut nodes);
    let version = resources(&p, dir(2), o, &mut nodes);
    match (&signer, dir(4).is_some()) {
        (Some(s), _) => o.lead(format!("signed by {s}")),
        (None, true) => o.lead("signed"),
        _ => {}
    }
    o.lead.extend(version);
    imports(&p, dir(1), dir(13), o, &mut nodes);
    exports(&p, dir(0), o, &mut nodes);

    // Sections, each with how random its bytes look: packed or encrypted
    // data is near 8 bits a byte.
    let mut packers: Vec<&str> = Vec::new();
    nodes.push(Node::new(0, "sections", count.to_string()));
    let mut end = p.headers;
    for s in &p.secs {
        if let Some((_, packer)) = PACKERS.iter().find(|(n, _)| *n == s.name).filter(|(_, pk)| !packers.contains(pk)) {
            packers.push(packer);
        }
        if s.rawsize > 0 {
            end = end.max(s.raw.saturating_add(s.rawsize));
        }
        let rwx: String = [(0x4000_0000, 'R'), (0x8000_0000, 'W'), (0x2000_0000, 'X')]
            .iter()
            .map(|(m, c)| if s.flags & m != 0 { *c } else { '-' })
            .collect();
        let mut v = format!(
            "RVA 0x{:x} · {} in memory · {} at 0x{:x} · {rwx}",
            s.vaddr,
            util::size(s.vsize),
            util::size(s.rawsize),
            s.raw
        );
        if s.rawsize > 0 {
            let e = entropy(&src.upto(s.raw, s.rawsize.min(256 << 10) as usize));
            v.push_str(&format!(" · entropy {e:.2}"));
            if e > 7.2 && s.rawsize >= 16 << 10 {
                v.push_str(" (compressed or encrypted)");
            }
        }
        nodes.push(Node::new(1, if s.name.is_empty() { "(unnamed)" } else { &s.name }, v));
    }
    if (count as usize) > p.secs.len() {
        nodes.push(Node::new(1, "…", format!("and {} more", count as usize - p.secs.len())));
    }
    if !packers.is_empty() {
        o.both("packed by", packers.join(", "));
    }
    // What follows the last section and is no signature: an installer's
    // payload, a self-extractor's archive.
    let sig_at = dir(4).map_or(u64::MAX, |d| d.0);
    if symtab_len > 0 && symtab >= end {
        o.kv("symbols", format!("{symbols} in a COFF symbol table of {}", util::size(symtab_len)));
        end = symtab.saturating_add(symtab_len);
    }
    let overlay = src.size().min(sig_at).saturating_sub(end);
    if overlay > 0 && !p.secs.is_empty() {
        o.kv("overlay", format!("{} after the last section, at 0x{end:x}", util::size(overlay)));
    }
    o.tree(nodes);
    Some(())
}

/// The debug directory: the PDB a debugger asks for. `true` when the
/// build is marked reproducible.
fn debug(p: &Pe, dir: Option<(u64, u64)>, o: &mut Out) -> bool {
    let Some((rva, size)) = dir else { return false };
    let b = p.at(rva, (size as usize).min(28 * 16));
    let mut repro = false;
    for r in b.as_chunks::<28>().0.iter() {
        let (kind, len, at) = (le(r, 12, 4).unwrap_or(0), le(r, 16, 4).unwrap_or(0), le(r, 24, 4).unwrap_or(0));
        repro |= kind == 16;
        if kind != 2 {
            continue;
        }
        let cv = p.src.upto(at, (len as usize).min(1024));
        if cv.starts_with(b"RSDS") && cv.len() > 24 {
            o.kv("pdb", text(&cv[24..]));
            if let Some(g) = guid(&cv[4..]) {
                o.kv("pdb id", format!("{g}, age {}", le(&cv, 20, 4).unwrap_or(0)));
            }
        } else if cv.starts_with(b"NB10") && cv.len() > 16 {
            o.kv("pdb", text(&cv[16..]));
        }
    }
    repro
}

/// The import table: each DLL and the functions asked of it, then the
/// DLLs loaded on first use.
fn imports(p: &Pe, dir: Option<(u64, u64)>, delay: Option<(u64, u64)>, o: &mut Out, nodes: &mut Vec<Node>) {
    let word = if p.plus { 8 } else { 4 };
    let (mut dlls, mut total, mut shown) = (Vec::new(), 0usize, 0usize);
    let mut rows = Vec::new();
    // (table RVA, row size, name field, thunk fields, said)
    for (dir, step, name_at, thunks, said) in
        [(dir, 20, 12, [0usize, 16], ""), (delay, 32, 4, [16, 12], " (delay-loaded)")]
    {
        let Some((rva, _)) = dir else { continue };
        let table = p.at(rva, step * 512);
        for r in table.chunks_exact(step) {
            let name_rva = le(r, name_at, 4).unwrap_or(0);
            if name_rva == 0 || r.iter().all(|c| *c == 0) {
                break;
            }
            let dll = p.str(name_rva);
            // The lookup table names the functions; the address table
            // stands in for it in a file bound without one.
            let lookup = thunks.iter().filter_map(|t| le(r, *t, 4).filter(|v| *v != 0)).next().unwrap_or(0);
            let entries = p.at(lookup, word * 4096);
            let names: Vec<u64> =
                entries.chunks_exact(word).map(|e| le(e, 0, word).unwrap_or(0)).take_while(|v| *v != 0).collect();
            total += names.len();
            rows.push(Node::new(1, format!("{dll}{said}"), names.len().to_string()));
            for v in names.iter().take(if shown < 4 * LIST { 64 } else { 0 }) {
                let name = if v >> (word * 8 - 1) != 0 {
                    format!("ordinal {}", v & 0xffff)
                } else {
                    text(p.at(v & 0x7fff_ffff, 258).get(2..).unwrap_or_default())
                };
                rows.push(Node::new(2, name, ""));
                shown += 1;
            }
            if names.len() > 64 {
                rows.push(Node::new(2, "…", format!("and {} more", names.len() - 64)));
            }
            dlls.push(dll);
        }
    }
    if dlls.is_empty() {
        return;
    }
    o.kv(
        "imports",
        format!("{} from {}", util::counted(total, "function", "functions"), util::counted(dlls.len(), "DLL", "DLLs")),
    );
    o.kv("needs DLLs", dlls.join(", "));
    nodes.push(Node::new(0, "imports", format!("{total} from {}", util::counted(dlls.len(), "DLL", "DLLs"))));
    nodes.append(&mut rows);
}

/// The export table: the name the DLL was built under, and its functions.
fn exports(p: &Pe, dir: Option<(u64, u64)>, o: &mut Out, nodes: &mut Vec<Node>) {
    let Some((rva, _)) = dir else { return };
    let d = p.at(rva, 40);
    if d.len() < 40 {
        return;
    }
    let n = |at: usize| le(&d, at, 4).unwrap_or(0);
    let (funcs, named_count) = (n(20), n(24));
    let dll = p.str(n(12));
    if !dll.is_empty() {
        o.kv("export name", dll);
    }
    o.kv("exports", format!("{funcs} ({named_count} by name)"));
    let table = p.at(n(32), 4 * (named_count as usize).min(LIST));
    let rows = table.as_chunks::<4>().0.iter().map(|r| (p.str(le(r, 0, 4).unwrap_or(0)), String::new()));
    crate::binkit::group(nodes, "exports", (named_count as usize).max(table.len() / 4), rows);
}

/// The resource tree: what kinds it holds, and what the version
/// resource, the manifest and the icon group say. Returns the product
/// and version for the summary.
fn resources(p: &Pe, dir: Option<(u64, u64)>, o: &mut Out, nodes: &mut Vec<Node>) -> Option<String> {
    let (base, size) = dir?;
    let b = p.at(base, (size as usize).min(4 << 20));
    // One directory level: (id or name, offset, is a subdirectory).
    let level = |at: usize| -> Vec<(Result<u64, String>, usize, bool)> {
        let count = le(&b, at + 12, 2).unwrap_or(0) + le(&b, at + 14, 2).unwrap_or(0);
        (0..count.min(1024) as usize)
            .filter_map(|i| {
                let (id, to) = (le(&b, at + 16 + 8 * i, 4)?, le(&b, at + 20 + 8 * i, 4)?);
                let name = if id >> 31 != 0 {
                    let s = (id & 0x7fff_ffff) as usize;
                    let len = le(&b, s, 2)? as usize;
                    Err(utf16le(b.get(s + 2..(s + 2).checked_add(len * 2)?)?))
                } else {
                    Ok(id)
                };
                Some((name, (to & 0x7fff_ffff) as usize, to >> 31 != 0))
            })
            .collect()
    };
    let (mut kinds, mut walked) = (Vec::new(), 0usize);
    let (mut version, mut manifest, mut icons) = (None, None, None);
    for (kind, at, sub) in level(0) {
        let (mut count, mut bytes) = (0usize, 0u64);
        for (_, at, sub) in if sub { level(at) } else { Vec::new() } {
            for (_, at, sub) in if sub { level(at) } else { Vec::new() } {
                walked += 1;
                if sub || walked > 8192 {
                    continue;
                }
                let (rva, len) = (le(&b, at, 4).unwrap_or(0), le(&b, at + 4, 4).unwrap_or(0));
                count += 1;
                bytes += len;
                let slot = match kind {
                    Ok(16) => &mut version,
                    Ok(24) => &mut manifest,
                    Ok(14) => &mut icons,
                    _ => continue,
                };
                if slot.is_none() {
                    *slot = Some(p.at(rva, (len as usize).min(64 << 10)).into_owned());
                }
            }
        }
        let name = match kind {
            Ok(k) => pick(&RESOURCE_TYPES, k, "type"),
            Err(s) => format!("\"{s}\""),
        };
        kinds.push((name, format!("{count} · {}", util::size(bytes))));
    }
    if kinds.is_empty() {
        return None;
    }
    let mut lead = None;
    if let Some(v) = version {
        let info = crate::osart::version_info(&v);
        let get =
            |k: &str| info.iter().find(|(key, v)| key == k && !v.trim().is_empty()).map(|(_, v)| v.trim().to_string());
        let product = get("ProductName").or_else(|| get("FileDescription"));
        let number = get("ProductVersion").or_else(|| get("FileVersion")).or_else(|| get("product version"));
        lead = product.map(|p| format!("{p} {}", number.unwrap_or_default()).trim().to_string());
        nodes.push(Node::new(0, "version", lead.clone().unwrap_or_default()));
        for (k, v) in info {
            if !v.trim().is_empty() {
                nodes.push(Node::new(1, k.clone(), v.trim().to_string()));
                o.kv(&k, v.trim());
            }
        }
    }
    if let Some(m) = manifest {
        let tags = crate::osart::tags(&String::from_utf8_lossy(&m));
        let attr = |tag: &str, a: &str| tags.iter().find(|t| t.name == tag).and_then(|t| t.attr(a));
        if let Some(level) = attr("requestedExecutionLevel", "level") {
            o.kv("runs as", level);
        }
        if let Some(name) = attr("assemblyIdentity", "name") {
            o.kv("manifest identity", format!("{name} {}", attr("assemblyIdentity", "version").unwrap_or("")).trim());
        }
    }
    if let Some(g) = icons {
        // An icon group: a count, then 14 bytes a picture.
        let count = le(&g, 4, 2).unwrap_or(0) as usize;
        let best = g.get(6..).unwrap_or_default().as_chunks::<14>().0.iter().take(count).map(|e| {
            let side = |v: u8| if v == 0 { 256 } else { u32::from(v) };
            (side(e[0]), side(e[1]), le(e, 6, 2).unwrap_or(0))
        });
        if let Some((w, h, bits)) = best.max_by_key(|(w, h, bits)| (w * h, *bits)) {
            o.kv(
                "icon",
                format!(
                    "{} in its first group, the largest {w}×{h}, {bits}-bit",
                    util::counted(count, "size", "sizes")
                ),
            );
        }
    }
    crate::binkit::group(nodes, "resources", kinds.len(), kinds);
    lead
}

/// .NET: the CLR header and the metadata root it points at — the
/// runtime the assembly was built for, its module's name, its streams.
fn dotnet(p: &Pe, dir: Option<(u64, u64)>, o: &mut Out, nodes: &mut Vec<Node>) -> bool {
    let Some((rva, _)) = dir else { return false };
    let h = p.at(rva, 72);
    if h.len() < 24 {
        return false;
    }
    let n = |b: &[u8], at: usize, len: usize| le(b, at, len).unwrap_or(0);
    let f = n(&h, 16, 4);
    let said = flags(
        f & 0x1000b,
        &[(1, "IL only"), (2, "32-bit required"), (8, "strong-name signed"), (0x10000, "native entry point")],
    );
    o.kv(
        "runtime",
        format!(
            ".NET (CLR header {}.{}){}",
            n(&h, 4, 2),
            n(&h, 6, 2),
            if said.is_empty() { String::new() } else { format!(": {said}") }
        ),
    );
    let meta = p.at(n(&h, 8, 4), (n(&h, 12, 4) as usize).min(8 << 20));
    if !meta.starts_with(b"BSJB") {
        return true;
    }
    let len = n(&meta, 12, 4) as usize;
    let version = text(meta.get(16..16usize.saturating_add(len)).unwrap_or_default());
    o.kv("metadata version", version.clone());
    nodes.push(Node::new(0, ".NET metadata", version));
    // The stream headers: offset, size, a name padded to four bytes.
    let (mut at, mut strings, mut tables) = (20 + len, None, None);
    for _ in 0..n(&meta, at - 2, 2).min(16) {
        let (off, size) = (n(&meta, at, 4) as usize, n(&meta, at + 4, 4) as usize);
        let name = text(meta.get(at + 8..(at + 40).min(meta.len())).unwrap_or_default());
        let body = meta.get(off..off.saturating_add(size));
        match name.as_str() {
            "#Strings" => strings = body,
            "#~" | "#-" => tables = body,
            _ => {}
        }
        nodes.push(Node::new(1, name.clone(), util::size(size as u64)));
        at += 8 + (name.len() + 1).next_multiple_of(4);
    }
    // The Module table comes first: its one row names the module.
    if let (Some(t), Some(strings)) = (tables, strings) {
        let valid = n(t, 8, 8);
        let rows = 24 + 4 * valid.count_ones() as usize;
        let wide = n(t, 6, 1) & 1 != 0;
        if valid & 1 != 0 {
            let name = n(t, rows + 2, if wide { 4 } else { 2 }) as usize;
            let module = crate::binkit::strz(strings, name);
            if !module.is_empty() {
                o.kv("module", module);
            }
        }
        if valid >> 0x20 & 1 != 0 {
            o.kv("assembly", "yes (it carries an assembly manifest)");
        }
    }
    // The framework it targets is an attribute's plain string.
    for needle in [&b".NETCoreApp,Version="[..], b".NETFramework,Version=", b".NETStandard,Version="] {
        if let Some(at) = find(&meta, needle) {
            let s: String =
                meta[at..].iter().take(48).take_while(|c| c.is_ascii_graphic()).map(|c| *c as char).collect();
            o.kv("target framework", s);
            break;
        }
    }
    true
}

/// One DER element at `at`: its tag, where its content starts and ends.
fn der(b: &[u8], at: usize) -> Option<(u8, usize, usize)> {
    let (tag, first) = (*b.get(at)?, *b.get(at + 1)?);
    let (len, start) = if first < 0x80 {
        (usize::from(first), at + 2)
    } else {
        let n = usize::from(first & 0x7f);
        if n == 0 || n > 4 {
            return None;
        }
        (b.get(at + 2..at + 2 + n)?.iter().fold(0usize, |v, c| v << 8 | usize::from(*c)), at + 2 + n)
    };
    let end = start.checked_add(len).filter(|end| *end <= b.len())?;
    Some((tag, start, end))
}

/// The elements inside `start..end`, at most 64.
fn der_children(b: &[u8], start: usize, end: usize) -> Vec<(u8, usize, usize)> {
    let (mut out, mut at) = (Vec::new(), start);
    while at < end && out.len() < 64 {
        let Some(e) = der(&b[..end], at) else { break };
        at = e.2;
        out.push(e);
    }
    out
}

/// A distinguished name's common name — or, without one, its organisation.
fn der_name(b: &[u8], start: usize, end: usize) -> String {
    let mut org = String::new();
    for (_, s, e) in der_children(b, start, end) {
        for (_, s, e) in der_children(b, s, e) {
            let kv = der_children(b, s, e);
            let (Some(oid), Some(val)) = (kv.first(), kv.get(1)) else { continue };
            let value = match val.0 {
                0x1e => String::from_utf16_lossy(
                    &b[val.1..val.2].as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect::<Vec<_>>(),
                ),
                _ => String::from_utf8_lossy(&b[val.1..val.2]).into_owned(),
            };
            match &b[oid.1..oid.2] {
                [0x55, 4, 3] => return value,
                [0x55, 4, 10] => org = value,
                _ => {}
            }
        }
    }
    org
}

/// The Authenticode signature: the PKCS#7 blob's certificates, and the
/// one the signer's serial number names. Its validity is not checked —
/// that takes the system's trust store; this says who claims to sign.
fn signature(p: &Pe, dir: Option<(u64, u64)>, o: &mut Out, nodes: &mut Vec<Node>) -> Option<String> {
    let (at, size) = dir?;
    // The security directory holds a file offset, not an RVA.
    let b = p.src.upto(at, (size as usize).min(1 << 20));
    o.kv("signature", format!("Authenticode, {} (not verified here)", util::size(size)));
    if le(&b, 6, 2)? != 2 {
        return None;
    }
    let b = b.get(8..)?;
    // ContentInfo { oid, [0] { SignedData { version, digests, content, [0] certificates, …, signerInfos } } }
    let (_, s, e) = der(b, 0)?;
    let wrap = der_children(b, s, e);
    let (_, s, e) = *wrap.get(1)?;
    let (_, s, e) = der(&b[..e], s)?;
    let data = der_children(b, s, e);
    let certs = data.iter().find(|c| c.0 == 0xa0)?;
    let mut chain = Vec::new();
    for (_, s, e) in der_children(b, certs.1, certs.2) {
        let Some((_, s, e)) = der(&b[..e], s) else { continue };
        let tbs: Vec<_> = der_children(b, s, e).into_iter().filter(|c| c.0 != 0xa0).collect();
        let (Some(serial), Some(issuer), Some(subject)) = (tbs.first(), tbs.get(2), tbs.get(4)) else { continue };
        chain.push((&b[serial.1..serial.2], der_name(b, subject.1, subject.2), der_name(b, issuer.1, issuer.2)));
    }
    // SignerInfo { version, IssuerAndSerialNumber { issuer, serial }, … }
    let signer = data.last().filter(|c| c.0 == 0x31).and_then(|set| {
        let (_, s, e) = der(&b[..set.2], set.1)?;
        let info = der_children(b, s, e);
        let ias = info.get(1)?;
        let serial = *der_children(b, ias.1, ias.2).get(1)?;
        chain.iter().find(|c| c.0 == &b[serial.1..serial.2]).map(|c| c.1.clone())
    });
    if let Some(s) = &signer {
        o.kv("signer", s.clone());
    }
    crate::binkit::group(
        nodes,
        "certificates",
        chain.len(),
        chain.iter().map(|c| (c.1.clone(), format!("issued by {}", c.2))),
    );
    signer.filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Body;

    fn put(b: &mut [u8], at: usize, v: u64, len: usize) {
        b[at..at + len].copy_from_slice(&v.to_le_bytes()[..len]);
    }

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    /// A version resource node: length, value length, type, key, value, children.
    fn vnode(key: &str, value: &[u8], text: bool, children: &[Vec<u8>]) -> Vec<u8> {
        let mut b = vec![0u8; 6];
        b.extend(utf16(key));
        b.extend([0, 0]);
        b.resize(b.len().next_multiple_of(4), 0);
        b.extend(value);
        for c in children {
            b.resize(b.len().next_multiple_of(4), 0);
            b.extend(c);
        }
        let (len, vlen) = (b.len() as u64, if text { value.len() / 2 } else { value.len() } as u64);
        put(&mut b, 0, len, 2);
        put(&mut b, 2, vlen, 2);
        put(&mut b, 4, u64::from(text), 2);
        b
    }

    fn der_el(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut b = vec![tag];
        if body.len() < 0x80 {
            b.push(body.len() as u8);
        } else {
            b.extend([0x82, (body.len() >> 8) as u8, body.len() as u8]);
        }
        b.extend(body);
        b
    }

    fn name(cn: &str) -> Vec<u8> {
        let attr = der_el(0x30, &[der_el(6, &[0x55, 4, 3]), der_el(0x0c, cn.as_bytes())].concat());
        der_el(0x30, &der_el(0x31, &attr))
    }

    fn cert(serial: u8, subject: &str, issuer: &str) -> Vec<u8> {
        let tbs = [
            der_el(0xa0, &der_el(2, &[2])),
            der_el(2, &[serial]),
            der_el(0x30, &[]),
            name(issuer),
            der_el(0x30, &[]),
            name(subject),
        ]
        .concat();
        der_el(0x30, &der_el(0x30, &tbs))
    }

    /// A PE32+ GUI program for x86-64: one section at RVA 0x1000 holding
    /// imports, exports, a debug record, resources (version, manifest,
    /// icon group) and .NET metadata; a signature after it.
    fn sample() -> Vec<u8> {
        const RAW: usize = 0x400;
        const VA: usize = 0x1000;
        let mut s = vec![0u8; 0x1000];
        let rva = |at: usize| (VA + at) as u64;
        // Imports at 0: one descriptor for KERNEL32.dll with two names.
        put(&mut s, 0, rva(0x40), 4);
        put(&mut s, 12, rva(0x60), 4);
        put(&mut s, 16, rva(0x40), 4);
        put(&mut s, 0x40, rva(0x70), 8);
        put(&mut s, 0x48, rva(0x80), 8);
        s[0x60..0x6c].copy_from_slice(b"KERNEL32.dll");
        s[0x72..0x7d].copy_from_slice(b"ExitProcess");
        s[0x82..0x8d].copy_from_slice(b"CreateFileW");
        // Exports at 0x100: named app.dll, one function by name.
        put(&mut s, 0x100 + 12, rva(0x130), 4);
        put(&mut s, 0x100 + 20, 1, 4);
        put(&mut s, 0x100 + 24, 1, 4);
        put(&mut s, 0x100 + 32, rva(0x140), 4);
        s[0x130..0x137].copy_from_slice(b"app.dll");
        put(&mut s, 0x140, rva(0x148), 4);
        s[0x148..0x14d].copy_from_slice(b"Greet");
        // Debug at 0x180: a CodeView record at file offset RAW + 0x1a0.
        put(&mut s, 0x180 + 12, 2, 4);
        put(&mut s, 0x180 + 16, 40, 4);
        put(&mut s, 0x180 + 24, (RAW + 0x1a0) as u64, 4);
        s[0x1a0..0x1a4].copy_from_slice(b"RSDS");
        put(&mut s, 0x1a0 + 20, 3, 4);
        s[0x1b8..0x1c4].copy_from_slice(b"C:\\b\\app.pdb");
        // Resources at 0x200: three types, each one name, one language.
        let fixed = {
            let mut f = vec![0u8; 52];
            put(&mut f, 0, 0xfeef_04bd, 4);
            put(&mut f, 8, 0x0001_0002, 4);
            put(&mut f, 12, 0x0003_0004, 4);
            put(&mut f, 16, 0x0001_0002, 4);
            f
        };
        let strings = vnode(
            "StringFileInfo",
            &[],
            true,
            &[vnode(
                "040904b0",
                &[],
                true,
                &[
                    vnode("CompanyName", &utf16("Example Corp\0"), true, &[]),
                    vnode("ProductName", &utf16("Example App\0"), true, &[]),
                    vnode("ProductVersion", &utf16("1.2.3\0"), true, &[]),
                ],
            )],
        );
        let version = vnode("VS_VERSION_INFO", &fixed, false, &[strings]);
        let manifest = b"<assembly><assemblyIdentity name='Example.App' version='1.2.3.0'/><requestedExecutionLevel level='asInvoker'/></assembly>";
        let mut group = vec![0u8; 6 + 28];
        put(&mut group, 4, 2, 2);
        group[6] = 32;
        group[7] = 32;
        put(&mut group, 12, 32, 2);
        put(&mut group, 20 + 6, 32, 2);
        let r = 0x200;
        put(&mut s, r + 14, 3, 2);
        for (i, (kind, data)) in [(14u64, &group[..]), (16, &version[..]), (24, &manifest[..])].into_iter().enumerate()
        {
            let (l2, l3, entry, bytes) = (0x40 + 0x18 * i, 0x100 + 0x18 * i, 0x180 + 0x10 * i, 0x300 + 0x200 * i);
            put(&mut s, r + 16 + 8 * i, kind, 4);
            put(&mut s, r + 20 + 8 * i, 0x8000_0000 | l2 as u64, 4);
            put(&mut s, r + l2 + 14, 1, 2);
            put(&mut s, r + l2 + 16, 1, 4);
            put(&mut s, r + l2 + 20, 0x8000_0000 | l3 as u64, 4);
            put(&mut s, r + l3 + 14, 1, 2);
            put(&mut s, r + l3 + 16, 0x409, 4);
            put(&mut s, r + l3 + 20, entry as u64, 4);
            put(&mut s, r + entry, rva(r + bytes), 4);
            put(&mut s, r + entry + 4, data.len() as u64, 4);
            s[r + bytes..r + bytes + data.len()].copy_from_slice(data);
        }
        // .NET at 0xc00: the CLR header, then the metadata root at 0xc80.
        let c = 0xc00;
        put(&mut s, c, 72, 4);
        put(&mut s, c + 4, 2, 2);
        put(&mut s, c + 6, 5, 2);
        put(&mut s, c + 8, rva(0xc80), 4);
        put(&mut s, c + 12, 0x200, 4);
        put(&mut s, c + 16, 1, 4);
        let m = 0xc80;
        s[m..m + 4].copy_from_slice(b"BSJB");
        put(&mut s, m + 12, 12, 4);
        s[m + 16..m + 26].copy_from_slice(b"v4.0.30319");
        put(&mut s, m + 30, 2, 2);
        put(&mut s, m + 32, 0x60, 4);
        put(&mut s, m + 36, 0x40, 4);
        s[m + 40..m + 42].copy_from_slice(b"#~");
        put(&mut s, m + 44, 0xa0, 4);
        put(&mut s, m + 48, 0x20, 4);
        s[m + 52..m + 60].copy_from_slice(b"#Strings");
        put(&mut s, m + 0x60 + 8, 1, 8);
        put(&mut s, m + 0x60 + 24, 1, 4);
        put(&mut s, m + 0x60 + 28 + 2, 1, 2);
        s[m + 0xa1..m + 0xa8].copy_from_slice(b"App.dll");
        s[m + 0x100..m + 0x11c].copy_from_slice(b".NETCoreApp,Version=v8.0\x01\0\0\0");

        let mut b = vec![0u8; RAW];
        b[..2].copy_from_slice(b"MZ");
        b[0x3c] = 0x80;
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        let coff = 0x84;
        put(&mut b, coff, 0x8664, 2);
        put(&mut b, coff + 2, 1, 2);
        put(&mut b, coff + 4, 1_796_376_600, 4);
        put(&mut b, coff + 16, 240, 2);
        put(&mut b, coff + 18, 0x22, 2);
        let opt = coff + 20;
        put(&mut b, opt, 0x20b, 2);
        b[opt + 2] = 14;
        put(&mut b, opt + 16, 0x1000, 4);
        put(&mut b, opt + 24, 0x1_4000_0000, 8);
        put(&mut b, opt + 60, RAW as u64, 4);
        put(&mut b, opt + 68, 2, 2);
        put(&mut b, opt + 70, 0x8160, 2);
        put(&mut b, opt + 108, 16, 4);
        for (i, at, len) in [
            (0, rva(0x100), 40),
            (1, rva(0), 40),
            (2, rva(0x200), 0xa00),
            (4, (RAW + 0x1000) as u64, 0),
            (6, rva(0x180), 28),
            (14, rva(0xc00), 72),
        ] {
            put(&mut b, opt + 112 + 8 * i, at, 4);
            put(&mut b, opt + 116 + 8 * i, len, 4);
        }
        let sec = opt + 240;
        b[sec..sec + 5].copy_from_slice(b".text");
        put(&mut b, sec + 8, 0x1000, 4);
        put(&mut b, sec + 12, VA as u64, 4);
        put(&mut b, sec + 16, 0x1000, 4);
        put(&mut b, sec + 20, RAW as u64, 4);
        put(&mut b, sec + 36, 0x6000_0020, 4);
        b.extend(s);
        // The signature: a WIN_CERTIFICATE around a PKCS#7 SignedData.
        let certs =
            der_el(0xa0, &[cert(1, "Example Root", "Example Root"), cert(7, "Example Corp", "Example Root")].concat());
        let signer =
            der_el(0x30, &[der_el(2, &[1]), der_el(0x30, &[name("Example Root"), der_el(2, &[7])].concat())].concat());
        let signed = der_el(
            0x30,
            &[der_el(2, &[1]), der_el(0x31, &[]), der_el(0x30, &[]), certs, der_el(0x31, &signer)].concat(),
        );
        let p7 =
            der_el(0x30, &[der_el(6, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 2]), der_el(0xa0, &signed)].concat());
        let mut wc = vec![0u8; 8];
        put(&mut wc, 0, 8 + p7.len() as u64, 4);
        put(&mut wc, 4, 0x200, 2);
        put(&mut wc, 6, 2, 2);
        wc.extend(&p7);
        put(&mut b, opt + 116 + 8 * 4, wc.len() as u64, 4);
        b.extend(wc);
        b
    }

    fn has(o: &Out, depth: usize, label: &str, value: &str) -> bool {
        match &o.body {
            Some(Body::Tree { nodes }) => {
                nodes.iter().any(|n| n.depth == depth && n.label == label && n.value.contains(value))
            }
            _ => false,
        }
    }

    #[test]
    fn a_pe_says_what_it_imports_who_signed_it_and_what_product_it_is() {
        let bytes = sample();
        assert_eq!(crate::detect::detect_name(&bytes, "app.exe").format.id, "exe");
        let o = read(&Src::mem(&bytes), "app.exe").unwrap();
        assert_eq!(o.lead, ["x86-64", "GUI program", ".NET", "signed by Example Corp", "Example App 1.2.3"]);
        assert_eq!((o.get("format"), o.get("subsystem")), (Some("PE32+ (64-bit)"), Some("Windows GUI")));
        assert_eq!((o.get("image base"), o.get("entry")), (Some("0x140000000"), Some("RVA 0x1000")));
        assert_eq!(o.get("hardening"), Some("ASLR, high-entropy VA, DEP"));
        assert_eq!(o.get("link timestamp"), Some("2026-12-04 09:30:00 UTC"));
        assert_eq!(
            (o.get("pdb"), o.get("pdb id")),
            (Some("C:\\b\\app.pdb"), Some("00000000-0000-0000-0000-000000000000, age 3"))
        );
        assert_eq!(o.get("imports"), Some("2 functions from 1 DLL"));
        assert!(has(&o, 1, "KERNEL32.dll", "2") && has(&o, 2, "CreateFileW", ""), "{:?}", o.body);
        assert_eq!((o.get("export name"), o.get("exports")), (Some("app.dll"), Some("1 (1 by name)")));
        assert!(has(&o, 1, "Greet", ""));
        assert_eq!((o.get("CompanyName"), o.get("file version")), (Some("Example Corp"), Some("1.2.3.4")));
        assert_eq!((o.get("runs as"), o.get("manifest identity")), (Some("asInvoker"), Some("Example.App 1.2.3.0")));
        assert_eq!(o.get("icon"), Some("2 sizes in its first group, the largest 256×256, 32-bit"));
        assert!(has(&o, 1, "version", "1 ·") && has(&o, 1, "manifest", "1 ·") && has(&o, 1, "icon group", "1 ·"));
        assert_eq!((o.get("metadata version"), o.get("module")), (Some("v4.0.30319"), Some("App.dll")));
        assert_eq!(o.get("target framework"), Some(".NETCoreApp,Version=v8.0"));
        assert!(o.get("runtime").unwrap().ends_with("IL only"));
        assert_eq!(o.get("signer"), Some("Example Corp"));
        assert!(has(&o, 1, "Example Corp", "issued by Example Root") && has(&o, 0, "certificates", "2"));
        assert!(has(&o, 1, ".text", "RVA 0x1000 · 4.0 KB in memory · 4.0 KB at 0x400 · R-X · entropy"));
        assert!(o.get("overlay").is_none(), "a signature is no overlay");
        // Every cut and every flipped header byte: fewer facts, never a panic.
        for cut in (0..bytes.len()).step_by(7) {
            read(&Src::mem(&bytes[..cut]), "app.exe");
        }
        for at in 0x80..0x400 {
            let mut b = bytes.clone();
            b[at] = 0xff;
            read(&Src::mem(&b), "app.exe");
        }
    }

    #[test]
    fn a_dll_a_driver_and_a_packed_program_are_named() {
        let mut b = sample();
        put(&mut b, 0x84 + 18, 0x2022, 2);
        assert_eq!(read(&Src::mem(&b), "a.dll").unwrap().lead[..2], ["DLL library", "x86-64"]);
        let mut b = sample();
        b[0x84 + 20 + 68] = 11;
        let o = read(&Src::mem(&b), "a.efi").unwrap();
        assert_eq!(
            (o.lead[..2].join(" · ").as_str(), o.get("type")),
            ("x86-64 · EFI boot service driver", Some("EFI executable"))
        );
        let mut b = sample();
        let sec = 0x84 + 20 + 240;
        b[sec..sec + 8].copy_from_slice(b"UPX0\0\0\0\0");
        b.extend([7u8; 100]);
        put(&mut b, 0x84 + 20 + 112 + 8 * 4, 0, 8);
        let o = read(&Src::mem(&b), "a.exe").unwrap();
        assert_eq!(o.get("packed by"), Some("UPX"));
        assert_eq!(o.get("overlay"), Some("311 B after the last section, at 0x1400"));
    }

    #[test]
    fn the_older_dos_and_16_bit_programs_say_which_they_are() {
        let mut b = vec![0u8; 0x200];
        b[..2].copy_from_slice(b"MZ");
        put(&mut b, 2, 0x100, 2);
        put(&mut b, 4, 2, 2);
        put(&mut b, 8, 4, 2);
        put(&mut b, 0x14, 0x10, 2);
        let o = read(&Src::mem(&b), "a.exe").unwrap();
        assert_eq!(o.label.as_deref(), Some("DOS executable"));
        assert_eq!((o.get("entry"), o.get("load image")), (Some("0000:0010"), Some("704 B")));
        // A 16-bit Windows program: its module name and its description.
        b[0x3c] = 0x80;
        b[0x80..0x82].copy_from_slice(b"NE");
        b[0x80 + 0x36] = 2;
        put(&mut b, 0x80 + 0x26, 0x50, 2);
        b[0xd0..0xd5].copy_from_slice(b"\x04CALC");
        put(&mut b, 0x80 + 0x2c, 0x100, 4);
        b[0x100..0x10b].copy_from_slice(b"\x0aCalculator");
        put(&mut b, 0x80 + 0x1c, 1, 2);
        put(&mut b, 0x80 + 0x22, 0x60, 2);
        let o = read(&Src::mem(&b), "calc.exe").unwrap();
        assert_eq!(o.label.as_deref(), Some("16-bit Windows executable"));
        assert_eq!(o.lead, ["CALC", "Calculator"]);
        assert!(has(&o, 1, "segment 1", "code"));
        b[0x80..0x82].copy_from_slice(b"LE");
        put(&mut b, 0x88, 2, 2);
        put(&mut b, 0x8a, 4, 2);
        let o = read(&Src::mem(&b), "a.386").unwrap();
        assert_eq!(o.label.as_deref(), Some("Windows 386 (VxD) linear executable"));
        // A .com program has no header: it is named by its name alone.
        let o = read(&Src::mem(b"\xe9\x00\x01 a program"), "hello.com").unwrap();
        assert_eq!(o.label.as_deref(), Some("DOS program (.com)"));
        assert!(read(&Src::mem(b"\xe9\x00\x01 a program"), "hello.exe").is_none());
        for cut in 0..b.len() {
            read(&Src::mem(&b[..cut]), "a.exe");
        }
    }

    /// A header whose last page holds more than a page counts it whole.
    #[test]
    fn a_dos_header_that_lies_of_its_last_page_is_read() {
        let mut b = vec![0u8; 0x200];
        b[..6].copy_from_slice(b"MZ\xff\xff\x02\0");
        let o = read(&Src::mem(&b), "a.exe").unwrap();
        assert_eq!(o.get("load image"), Some("1.0 KB"));
    }
}
