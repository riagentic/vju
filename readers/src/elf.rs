//! ELF binaries in either width and byte order: what `readelf` is asked
//! first — what it is and runs on, how it is linked and hardened, its
//! sections and segments, what it imports and exports, its notes — and,
//! for a core dump or a kernel module, what that one is about. Read from
//! the file's own tables, each offset checked; nothing is ever loaded or
//! run.

use crate::binkit::{LIST, Out, READ_CAP, Src, find, flags, group, hex, named, num, pick, strz, text};
use crate::schema::Node;
use crate::util;
use std::borrow::Cow;

const MACHINES: [(u64, &str); 34] = [
    (2, "SPARC"),
    (3, "x86"),
    (4, "m68k"),
    (8, "MIPS"),
    (15, "PA-RISC"),
    (18, "SPARC32+"),
    (20, "PowerPC"),
    (21, "PowerPC64"),
    (22, "s390x"),
    (40, "ARM"),
    (42, "SuperH"),
    (43, "SPARC64"),
    (50, "IA-64"),
    (62, "x86-64"),
    (76, "CRIS"),
    (83, "AVR"),
    (88, "M32R"),
    (92, "OpenRISC"),
    (93, "ARC"),
    (94, "Xtensa"),
    (105, "MSP430"),
    (106, "Blackfin"),
    (113, "Nios II"),
    (164, "Hexagon"),
    (183, "AArch64"),
    (185, "AVR32"),
    (189, "MicroBlaze"),
    (195, "ARCv2"),
    (243, "RISC-V"),
    (247, "BPF"),
    (252, "C-SKY"),
    (258, "LoongArch"),
    (0x9026, "Alpha"),
    (0xbaab, "MicroBlaze (old)"),
];

const OSABI: [(u64, &str); 9] = [
    (0, "System V"),
    (2, "NetBSD"),
    (3, "Linux"),
    (6, "Solaris"),
    (9, "FreeBSD"),
    (12, "OpenBSD"),
    (64, "ARM EABI"),
    (97, "ARM"),
    (255, "standalone"),
];

const SECTION_KINDS: [(u64, &str); 24] = [
    (0, "NULL"),
    (1, "PROGBITS"),
    (2, "SYMTAB"),
    (3, "STRTAB"),
    (4, "RELA"),
    (5, "HASH"),
    (6, "DYNAMIC"),
    (7, "NOTE"),
    (8, "NOBITS"),
    (9, "REL"),
    (11, "DYNSYM"),
    (14, "INIT_ARRAY"),
    (15, "FINI_ARRAY"),
    (16, "PREINIT_ARRAY"),
    (17, "GROUP"),
    (18, "SYMTAB_SHNDX"),
    (19, "RELR"),
    (0x6fff_4c03, "LLVM_ADDRSIG"),
    (0x6fff_fff5, "GNU_ATTRIBUTES"),
    (0x6fff_fff6, "GNU_HASH"),
    (0x6fff_fffd, "VERDEF"),
    (0x6fff_fffe, "VERNEED"),
    (0x6fff_ffff, "VERSYM"),
    (0x7000_0003, "ARM_ATTRIBUTES"),
];

const SEGMENT_KINDS: [(u64, &str); 12] = [
    (0, "NULL"),
    (1, "LOAD"),
    (2, "DYNAMIC"),
    (3, "INTERP"),
    (4, "NOTE"),
    (5, "SHLIB"),
    (6, "PHDR"),
    (7, "TLS"),
    (0x6474_e550, "GNU_EH_FRAME"),
    (0x6474_e551, "GNU_STACK"),
    (0x6474_e552, "GNU_RELRO"),
    (0x6474_e553, "GNU_PROPERTY"),
];

const SECTION_FLAGS: [(u64, &str); 12] = [
    (1, "W"),
    (2, "A"),
    (4, "X"),
    (0x10, "M"),
    (0x20, "S"),
    (0x40, "I"),
    (0x80, "L"),
    (0x100, "O"),
    (0x200, "G"),
    (0x400, "T"),
    (0x800, "C"),
    (0x8000_0000, "E"),
];

const SIGNALS: [&str; 32] = [
    "",
    "SIGHUP",
    "SIGINT",
    "SIGQUIT",
    "SIGILL",
    "SIGTRAP",
    "SIGABRT",
    "SIGBUS",
    "SIGFPE",
    "SIGKILL",
    "SIGUSR1",
    "SIGSEGV",
    "SIGUSR2",
    "SIGPIPE",
    "SIGALRM",
    "SIGTERM",
    "SIGSTKFLT",
    "SIGCHLD",
    "SIGCONT",
    "SIGSTOP",
    "SIGTSTP",
    "SIGTTIN",
    "SIGTTOU",
    "SIGURG",
    "SIGXCPU",
    "SIGXFSZ",
    "SIGVTALRM",
    "SIGPROF",
    "SIGWINCH",
    "SIGIO",
    "SIGPWR",
    "SIGSYS",
];

/// The most rows of a section or program header table that are read.
const ROWS: u64 = 4096;

/// One section header.
#[derive(Clone, Default)]
struct Sec {
    name: String,
    kind: u64,
    flags: u64,
    addr: u64,
    off: u64,
    size: u64,
    link: u64,
    entsize: u64,
}

/// One program header.
#[derive(Clone, Copy, Default)]
struct Seg {
    kind: u64,
    flags: u64,
    off: u64,
    vaddr: u64,
    filesz: u64,
    memsz: u64,
    align: u64,
}

/// The file, and how its numbers are read.
struct Elf<'a> {
    src: &'a Src<'a>,
    wide: bool,
    big: bool,
    machine: u64,
    segs: Vec<Seg>,
    secs: Vec<Sec>,
}

impl Elf<'_> {
    fn n(&self, b: &[u8], at: usize, len: usize) -> u64 {
        num(b, at, len, self.big).unwrap_or(0)
    }

    /// The word (4 or 8 bytes) at `at`.
    fn w(&self, b: &[u8], at: usize) -> u64 {
        self.n(b, at, if self.wide { 8 } else { 4 })
    }

    fn word(&self) -> usize {
        if self.wide { 8 } else { 4 }
    }

    /// The bytes of a section or segment: as many as the file has, never
    /// more than one bounded read.
    fn bytes(&self, off: u64, size: u64) -> Cow<'_, [u8]> {
        self.src.upto(off, size.min(READ_CAP as u64) as usize)
    }

    fn sec(&self, name: &str) -> Option<&Sec> {
        self.secs.iter().find(|s| s.name == name && s.kind != 8)
    }

    fn sec_bytes(&self, name: &str) -> Option<Cow<'_, [u8]>> {
        self.sec(name).map(|s| self.bytes(s.off, s.size))
    }

    /// The file offset a loaded address is kept at.
    fn offset_of(&self, vaddr: u64) -> Option<u64> {
        self.segs
            .iter()
            .find(|s| s.kind == 1 && vaddr >= s.vaddr && vaddr - s.vaddr < s.filesz)
            .and_then(|s| s.off.checked_add(vaddr - s.vaddr))
    }
}

/// A complete table of `count` rows of `size` bytes at `off`: the rows the
/// file really holds, at most [`ROWS`].
fn table<'a>(src: &'a Src, off: u64, size: u64, count: u64, least: usize) -> Vec<Cow<'a, [u8]>> {
    if size < least as u64 || off == 0 {
        return Vec::new();
    }
    let all = src.upto(off, (count.min(ROWS) * size) as usize);
    match all {
        Cow::Borrowed(b) => b.chunks_exact(size as usize).map(Cow::Borrowed).collect(),
        Cow::Owned(b) => b.chunks_exact(size as usize).map(|c| Cow::Owned(c.to_vec())).collect(),
    }
}

/// Read an ELF file (`id` is `elf` or `appimage`).
pub fn read(src: &Src, id: &str) -> Option<Out> {
    let b = src.head();
    if b.len() < 20 || !b.starts_with(b"\x7fELF") {
        return None;
    }
    let (wide, big) = (b[4] == 2, b[5] == 2);
    let mut e = Elf { src, wide, big, machine: 0, segs: Vec::new(), secs: Vec::new() };
    let word = e.word();
    // A field the file is cut before reads zero, never past its end.
    let (kind, machine, entry) = (e.n(b, 16, 2), e.n(b, 18, 2), e.w(b, 24));
    e.machine = machine;
    let (phoff, shoff, eflags) = (e.w(b, 24 + word), e.w(b, 24 + 2 * word), e.n(b, 24 + 3 * word, 4));
    let counts = 30 + 3 * word;
    let (phentsize, mut phnum, shentsize, mut shnum, mut shstrndx) =
        (e.n(b, counts, 2), e.n(b, counts + 2, 2), e.n(b, counts + 4, 2), e.n(b, counts + 6, 2), e.n(b, counts + 8, 2));
    // Counts too big for their fields live in section 0.
    let sh_least = if wide { 64 } else { 40 };
    if let Some(zero) = src.at(shoff, sh_least).filter(|_| shoff != 0 && shentsize >= sh_least as u64) {
        if shnum == 0 {
            shnum = e.w(&zero, if wide { 32 } else { 20 });
        }
        if shstrndx == 0xffff {
            shstrndx = e.n(&zero, if wide { 40 } else { 24 }, 4);
        }
        if phnum == 0xffff {
            phnum = e.n(&zero, if wide { 44 } else { 28 }, 4);
        }
    }
    for r in table(src, phoff, phentsize, phnum, if wide { 56 } else { 32 }) {
        e.segs.push(if wide {
            Seg {
                kind: e.n(&r, 0, 4),
                flags: e.n(&r, 4, 4),
                off: e.n(&r, 8, 8),
                vaddr: e.n(&r, 16, 8),
                filesz: e.n(&r, 32, 8),
                memsz: e.n(&r, 40, 8),
                align: e.n(&r, 48, 8),
            }
        } else {
            Seg {
                kind: e.n(&r, 0, 4),
                off: e.n(&r, 4, 4),
                vaddr: e.n(&r, 8, 4),
                filesz: e.n(&r, 16, 4),
                memsz: e.n(&r, 20, 4),
                flags: e.n(&r, 24, 4),
                align: e.n(&r, 28, 4),
            }
        });
    }
    // Section headers, whose names index a string table. Every offset a
    // corrupt header could lie about is checked: a cut or flipped file
    // shows fewer sections, never panics.
    let rows = table(src, shoff, shentsize, shnum, sh_least);
    let raw: Vec<(u64, Sec)> = rows
        .iter()
        .map(|r| {
            let (flags, addr, off, size) = (e.w(r, 8), e.w(r, 8 + word), e.w(r, 8 + 2 * word), e.w(r, 8 + 3 * word));
            let (link, entsize) = (e.n(r, 8 + 4 * word, 4), e.w(r, 16 + 5 * word));
            (e.n(r, 0, 4), Sec { name: String::new(), kind: e.n(r, 4, 4), flags, addr, off, size, link, entsize })
        })
        .collect();
    let names = raw
        .get(shstrndx as usize)
        .filter(|(_, s)| s.kind == 3)
        .map(|(_, s)| e.bytes(s.off, s.size.min(1 << 20)))
        .unwrap_or_default();
    e.secs = raw.into_iter().map(|(at, s)| Sec { name: strz(&names, at as usize), ..s }).collect();
    let all_segs = !e.segs.is_empty() && e.segs.len() as u64 == phnum;
    let all_secs = !e.secs.is_empty() && e.secs.len() as u64 == shnum;

    let interp = e.segs.iter().find(|s| s.kind == 3).map(|s| text(&e.bytes(s.off, s.filesz.min(256))));
    let dynamic = dynamic(&e);
    let notes = notes(&e, kind == 4);
    let modinfo = e.sec_bytes(".modinfo").map(|b| modinfo(&b)).unwrap_or_default();
    let get = |k: &str| modinfo.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());

    let mut o = Out::default();
    // What it is, said plainly.
    // A library may name an interpreter too (libc runs): its soname says
    // it is one, unless the linker marked it a PIE outright.
    let pie = dynamic.flags1 & 0x0800_0000 != 0 || (interp.is_some() && dynamic.soname.is_none());
    let what = match kind {
        1 if !modinfo.is_empty() => "kernel module",
        1 => "relocatable object",
        2 => "executable",
        3 if pie => "position-independent executable",
        3 if all_segs && !dynamic.present => "static position-independent executable",
        3 => "shared object",
        4 => "core dump",
        _ => "ELF",
    };
    o.both("type", what);
    o.both("machine", named(&MACHINES, machine).map_or_else(|| format!("machine {machine}"), str::to_string));
    let class = match b[4] {
        1 => "32-bit",
        2 => "64-bit",
        _ => "unknown class",
    };
    o.kv("class", format!("{class}, {}", if big { "big-endian" } else { "little-endian" }));
    let abi = pick(&OSABI, b[7].into(), "OS ABI");
    o.kv("ABI", if b[8] == 0 { abi } else { format!("{abi}, version {}", b[8]) });
    if let Some(f) = machine_flags(machine, eflags) {
        o.kv("machine flags", f);
    }
    if kind != 4 && kind != 1 {
        o.kv("entry", format!("0x{entry:x}"));
    }
    if let Some(interp) = &interp {
        o.kv("interpreter", interp.clone());
    }
    if matches!(kind, 2 | 3) && all_segs {
        let linking = if dynamic.present { "dynamic" } else { "static" };
        o.kv("linking", linking);
        if kind == 2 || pie {
            o.lead(format!("{linking}ally linked"));
        }
    }
    if let Some(soname) = &dynamic.soname {
        o.both("soname", soname.clone());
    }
    if !dynamic.needed.is_empty() {
        o.kv("needs", dynamic.needed.join(", "));
    }
    for (k, v) in [("rpath", &dynamic.rpath), ("runpath", &dynamic.runpath)] {
        if let Some(v) = v {
            o.kv(k, v.clone());
        }
    }
    for (k, v) in &notes.facts {
        o.kv(k, v.clone());
    }

    // Symbols: the dynamic table says what is imported and exported, the
    // full one whether the file was stripped.
    let dynsym = symbols(&e, ".dynsym");
    let symtab = symbols(&e, ".symtab");
    let debug = e.secs.iter().any(|s| s.name == ".debug_info" || s.name == ".zdebug_info");
    if all_secs {
        let said = match (symtab.is_some(), debug) {
            (true, true) => "not stripped, with debug info",
            (true, false) => "not stripped",
            (false, true) => "stripped of symbols, with debug info",
            (false, false) => "stripped",
        };
        o.kv("symbols", said);
        if kind != 4 {
            o.lead(said);
        }
        if let Some(link) = e.sec_bytes(".gnu_debuglink") {
            o.kv("debug link", text(&link));
        }
        if e.sec(".gnu_debugdata").is_some() {
            o.kv("mini debug info", "present (.gnu_debugdata)");
        }
    }
    if matches!(kind, 2 | 3) && all_segs {
        o.kv("hardening", hardening(&e, kind, pie, &dynamic, &notes));
    }
    toolchain(&e, &mut o);
    if kind == 1 && !modinfo.is_empty() {
        let name = get("name").map(str::to_string);
        let version = get("version").map(|v| format!(" {v}")).unwrap_or_default();
        if let Some(name) = name {
            o.lead(format!("{name}{version}"));
        }
        for key in ["description", "license", "author", "version", "srcversion", "depends", "vermagic", "intree"] {
            if let Some(v) = get(key).filter(|v| !v.is_empty()) {
                o.kv(key, v);
            }
        }
        o.lead.extend(get("license").map(str::to_string));
    }
    if kind == 4 {
        o.lead.extend(notes.process.clone());
        o.lead.extend(notes.signal.clone());
    }
    if id == "appimage"
        && let Some(v) = b.get(10)
    {
        let payload = pick(&[(1, "type 1 (ISO 9660 payload)"), (2, "type 2 (squashfs payload)")], (*v).into(), "type");
        o.meta.insert(0, ("appimage".into(), payload.clone()));
        o.lead.insert(0, payload);
        // What the runtime carries for its updater and its signer.
        if let Some(info) = e.sec_bytes(".upd_info").map(|b| text(&b)).filter(|s| !s.is_empty()) {
            o.kv("update information", info);
        }
        if e.sec_bytes(".sha256_sig").is_some_and(|b| b.iter().any(|c| *c != 0)) {
            o.kv("signature", "present (an embedded GPG signature, not verified here)");
        }
    }

    // The body: every table a person asks for, each under its own title.
    let mut nodes = notes.core;
    group(&mut nodes, "module", modinfo.len(), modinfo.iter().cloned());
    group(
        &mut nodes,
        "needed libraries",
        dynamic.needed.len(),
        dynamic.needed.iter().map(|n| (n.clone(), String::new())),
    );
    group(&mut nodes, "notes", notes.rows.len(), notes.rows.iter().cloned());
    let sec_rows = e.secs.iter().skip(1).map(|s| {
        let mut v = vec![section_kind(machine, s.kind)];
        if s.addr != 0 {
            v.push(format!("addr 0x{:x}", s.addr));
        }
        v.push(format!("off 0x{:x}", s.off));
        v.push(util::size(s.size));
        let f = flags(s.flags & 0x8000_0ff7, &SECTION_FLAGS).replace(", ", "");
        if !f.is_empty() {
            v.push(f);
        }
        (if s.name.is_empty() { "(unnamed)".to_string() } else { s.name.clone() }, v.join(" · "))
    });
    group(&mut nodes, "sections", (shnum as usize).saturating_sub(1), sec_rows);
    let seg_rows = e.segs.iter().map(|s| {
        let rwx: String =
            [(4, 'R'), (2, 'W'), (1, 'X')].iter().map(|(m, c)| if s.flags & m != 0 { *c } else { '-' }).collect();
        let v = format!(
            "off 0x{:x} · vaddr 0x{:x} · file {} · mem {} · {rwx} · align 0x{:x}",
            s.off,
            s.vaddr,
            util::size(s.filesz),
            util::size(s.memsz),
            s.align
        );
        (segment_kind(machine, s.kind), v)
    });
    group(&mut nodes, "program headers", phnum as usize, seg_rows);
    if let Some(s) = &dynsym {
        group(&mut nodes, "imported symbols", s.imports, s.imported.iter().cloned());
        group(&mut nodes, "exported symbols", s.exports, s.exported.iter().cloned());
    }
    if let Some(s) = &symtab {
        let mut note = format!("{} in .symtab", s.total);
        if s.cut {
            note.push_str(" (counted in its first 16 MB)");
        }
        nodes.push(Node::new(0, "symbol table", note));
        nodes.push(Node::new(1, "functions", s.funcs.to_string()));
        nodes.push(Node::new(1, "objects", s.objects.to_string()));
        nodes.push(Node::new(1, "undefined", s.imports.to_string()));
        nodes.push(Node::new(1, "source files", s.files.join(", ")));
    }
    o.tree(nodes);
    if shnum > 0 && !all_secs {
        o.note(format!("the section table is cut: {} of {shnum} sections could be read", e.secs.len()));
    }
    Some(o)
}

fn section_kind(machine: u64, k: u64) -> String {
    match (machine, k) {
        (40, 0x7000_0001) => "ARM_EXIDX".into(),
        (62, 0x7000_0001) => "X86_64_UNWIND".into(),
        (8, 0x7000_0006) => "MIPS_REGINFO".into(),
        (243, 0x7000_0003) => "RISCV_ATTRIBUTES".into(),
        _ => named(&SECTION_KINDS, k).map_or_else(|| format!("type 0x{k:x}"), str::to_string),
    }
}

fn segment_kind(machine: u64, k: u64) -> String {
    match (machine, k) {
        (40, 0x7000_0001) => "ARM_EXIDX".into(),
        (243, 0x7000_0003) => "RISCV_ATTRIBUTES".into(),
        (8, 0x7000_0000) => "MIPS_REGINFO".into(),
        (8, 0x7000_0003) => "MIPS_ABIFLAGS".into(),
        _ => named(&SEGMENT_KINDS, k).map_or_else(|| format!("type 0x{k:x}"), str::to_string),
    }
}

/// What a machine's header flags say, for the machines that say something
/// a person asks: the ARM EABI and float ABI, RISC-V's extensions.
fn machine_flags(machine: u64, f: u64) -> Option<String> {
    let mut out = Vec::new();
    match machine {
        40 => {
            if f >> 24 != 0 {
                out.push(format!("EABI version {}", f >> 24));
            }
            out.extend(
                [(0x400, "hard-float ABI"), (0x200, "soft-float ABI")]
                    .iter()
                    .filter(|(m, _)| f & m != 0)
                    .map(|(_, n)| n.to_string()),
            );
        }
        243 => {
            out.push(
                ["soft-float ABI", "single-float ABI", "double-float ABI", "quad-float ABI"][(f >> 1 & 3) as usize]
                    .to_string(),
            );
            out.extend(
                [(1, "compressed instructions (RVC)"), (8, "RV32E")]
                    .iter()
                    .filter(|(m, _)| f & m != 0)
                    .map(|(_, n)| n.to_string()),
            );
        }
        8 => {
            out.extend(
                [(0x1000, "O32 ABI"), (0x20, "N32 ABI"), (2, "PIC"), (4, "CPIC")]
                    .iter()
                    .filter(|(m, _)| f & m != 0)
                    .map(|(_, n)| n.to_string()),
            );
        }
        _ => {}
    }
    (!out.is_empty()).then(|| out.join(", "))
}

/// What the dynamic section says.
#[derive(Default)]
struct Dynamic {
    present: bool,
    needed: Vec<String>,
    soname: Option<String>,
    rpath: Option<String>,
    runpath: Option<String>,
    flags: u64,
    flags1: u64,
    /// The dynamic string table: where a hardening hint looks for names.
    strings: Vec<u8>,
}

/// The dynamic segment's entries, their strings read through the string
/// table's address.
fn dynamic(e: &Elf) -> Dynamic {
    let mut d = Dynamic::default();
    let Some(seg) = e.segs.iter().find(|s| s.kind == 2) else { return d };
    d.present = true;
    let b = e.bytes(seg.off, seg.filesz.min(1 << 20));
    let step = 2 * e.word();
    let entries: Vec<(u64, u64)> =
        b.chunks_exact(step).map(|r| (e.w(r, 0), e.w(r, e.word()))).take_while(|(tag, _)| *tag != 0).collect();
    let val = |tag: u64| entries.iter().find(|(t, _)| *t == tag).map(|(_, v)| *v);
    if let (Some(addr), Some(size)) = (val(5), val(10))
        && let Some(off) = e.offset_of(addr)
    {
        d.strings = e.bytes(off, size.min(8 << 20)).into_owned();
    }
    let s = |v: u64| strz(&d.strings, v as usize);
    d.needed = entries.iter().filter(|(t, _)| *t == 1).take(LIST * 4).map(|(_, v)| s(*v)).collect();
    d.soname = val(14).map(s).filter(|v| !v.is_empty());
    d.rpath = val(15).map(s).filter(|v| !v.is_empty());
    d.runpath = val(29).map(s).filter(|v| !v.is_empty());
    d.flags = val(30).unwrap_or(0);
    d.flags1 = val(0x6fff_fffb).unwrap_or(0);
    d
}

/// What the notes say: facts for the metadata, a row each for the body,
/// and a core dump's own story.
#[derive(Default)]
struct Notes {
    facts: Vec<(String, String)>,
    rows: Vec<(String, String)>,
    /// A core dump's process, threads and mapped files, as tree rows.
    core: Vec<Node>,
    process: Option<String>,
    signal: Option<String>,
    /// Control-flow protection a GNU property note declares.
    cet: Vec<&'static str>,
}

/// Every note of the note segments (or, in an object, the note sections).
fn notes(e: &Elf, core: bool) -> Notes {
    let mut out = Notes::default();
    let mut spans: Vec<(u64, u64, u64)> =
        e.segs.iter().filter(|s| s.kind == 4).map(|s| (s.off, s.filesz, s.align)).collect();
    if spans.is_empty() {
        spans = e.secs.iter().filter(|s| s.kind == 7).map(|s| (s.off, s.size, 4)).collect();
    }
    let (mut threads, mut seen) = (Vec::new(), 0);
    let mut files = Vec::new();
    for (off, size, align) in spans.into_iter().take(64) {
        let b = e.bytes(off, size);
        // Name and description each end on the segment's alignment.
        let pad = |n: usize| n.checked_next_multiple_of(if align == 8 { 8 } else { 4 });
        let mut at = 0usize;
        while let (Some(namesz), Some(descsz), Some(kind)) =
            (num(&b, at, 4, e.big), num(&b, at + 4, 4, e.big), num(&b, at + 8, 4, e.big))
        {
            let name_at = at + 12;
            let Some(desc_at) = name_at.checked_add(namesz as usize).and_then(pad) else { break };
            let (Some(name), Some(desc)) = (
                b.get(name_at..name_at.saturating_add(namesz as usize)),
                b.get(desc_at..desc_at.saturating_add(descsz as usize)),
            ) else {
                break;
            };
            seen += 1;
            if seen > 4096 {
                break;
            }
            note(e, &text(name), kind, desc, core, &mut out, &mut threads, &mut files);
            let Some(next) = desc_at.checked_add(descsz as usize).and_then(pad) else { break };
            at = next;
        }
    }
    if core {
        if !threads.is_empty() {
            out.facts.push(("threads".into(), threads.len().to_string()));
            group(&mut out.core, "threads", threads.len(), threads);
        }
        group(&mut out.core, "mapped files", files.len(), files);
    }
    out
}

/// One note, by who wrote it and its type.
#[allow(clippy::too_many_arguments)]
fn note(
    e: &Elf,
    name: &str,
    kind: u64,
    d: &[u8],
    core: bool,
    out: &mut Notes,
    threads: &mut Vec<(String, String)>,
    files: &mut Vec<(String, String)>,
) {
    let n = |at: usize, len: usize| num(d, at, len, e.big).unwrap_or(0);
    let mut row = |k: &str, v: String, fact: bool| {
        if fact {
            out.facts.push((k.into(), v.clone()));
        }
        out.rows.push((k.into(), v));
    };
    match (name, kind) {
        ("GNU", 1) if !core => {
            let os =
                pick(&[(0, "Linux"), (1, "GNU Hurd"), (2, "Solaris"), (3, "FreeBSD"), (4, "NetBSD")], n(0, 4), "OS");
            row("built for", format!("{os} {}.{}.{}", n(4, 4), n(8, 4), n(12, 4)), true);
        }
        ("GNU", 3) => row("build id", hex(&d[..d.len().min(64)]), true),
        ("GNU", 4) => row("gold version", text(d), false),
        ("GNU", 5) => {
            // Properties: type, size, data padded to the word.
            let (mut at, step) = (0usize, e.word());
            while let (Some(kind), Some(size)) = (num(d, at, 4, e.big), num(d, at + 4, 4, e.big)) {
                let bits = n(at + 8, 4);
                match kind {
                    0xc000_0002 => out
                        .cet
                        .extend([(1, "IBT"), (2, "SHSTK")].iter().filter(|(m, _)| bits & m != 0).map(|(_, s)| *s)),
                    0xc000_0000 => {
                        out.cet.extend([(1, "BTI"), (2, "PAC")].iter().filter(|(m, _)| bits & m != 0).map(|(_, s)| *s))
                    }
                    _ => {}
                }
                let Some(next) = at.checked_add(8 + (size as usize).next_multiple_of(step)) else { break };
                at = next;
            }
            if !out.cet.is_empty() {
                out.rows.push(("GNU property".into(), out.cet.join(", ")));
            }
        }
        ("Go", 4) => row("go build id", text(d), true),
        ("Android", 1) => row("android api level", n(0, 4).to_string(), true),
        ("FreeBSD", 1) => row("built for", format!("FreeBSD {}", n(0, 4)), true),
        ("NetBSD", 1) => row("built for", format!("NetBSD {}", n(0, 4)), true),
        ("OpenBSD", 1) => row("built for", "OpenBSD".into(), true),
        ("FDO", 0xcafe_1a7e) => row("package metadata", text(d), true),
        ("stapsdt", 3) => {}
        ("CORE", 3) if core => {
            // prpsinfo: the command's name and its arguments.
            let (fname, args) = if e.wide { (40, 56) } else { (28, 44) };
            let comm = d.get(fname..fname + 16).map(text).unwrap_or_default();
            let args = d.get(args..(args + 80).min(d.len())).map(text).unwrap_or_default();
            let pid = n(if e.wide { 24 } else { 12 }, 4);
            out.core.push(Node::new(0, "process", comm.clone()));
            out.core.push(Node::new(1, "command line", args.clone()));
            out.core.push(Node::new(1, "pid", pid.to_string()));
            out.facts.push(("process".into(), comm.clone()));
            out.facts.push(("command line".into(), args));
            out.process = Some(comm).filter(|c| !c.is_empty());
        }
        ("CORE", 1) if core => {
            // prstatus: one per thread — the signal, then the registers.
            let (pid, regs) = if e.wide { (32, 112) } else { (24, 72) };
            let sig = n(12, 2);
            let mut said = vec![signal(sig)];
            // Where the program counter and the stack pointer sit in the
            // register block, for the machines whose layout is fixed.
            let at = match e.machine {
                62 => Some((16, 19, "rip", "rsp")),
                3 => Some((12, 15, "eip", "esp")),
                183 => Some((32, 31, "pc", "sp")),
                40 => Some((15, 13, "pc", "sp")),
                243 => Some((0, 2, "pc", "sp")),
                _ => None,
            };
            if let Some((pc, sp, pc_name, sp_name)) = at {
                let w = e.word();
                if d.len() >= regs + (pc.max(sp) + 1) * w {
                    said.push(format!("{pc_name} 0x{:x}", e.w(d, regs + pc * w)));
                    said.push(format!("{sp_name} 0x{:x}", e.w(d, regs + sp * w)));
                }
            }
            if threads.is_empty() && sig != 0 {
                out.facts.push(("signal".into(), signal(sig)));
                out.signal = Some(signal(sig));
            }
            if threads.len() < LIST {
                threads.push((format!("thread {}", n(pid, 4)), said.join(" · ")));
            }
        }
        ("CORE", 0x5349_4749) if core => {
            // siginfo: the signal, its code and, for a fault, the address.
            let (sig, code) = (n(0, 4), n(8, 4) as u32 as i32);
            let mut v = format!("{} (code {code})", signal(sig));
            if matches!(sig, 4 | 5 | 7 | 8 | 11) {
                v.push_str(&format!(" at address 0x{:x}", e.w(d, if e.wide { 16 } else { 12 })));
            }
            out.facts.push(("fault".into(), v));
        }
        ("CORE", 0x4649_4c45) if core => {
            // The mapped files: a count, a page size, three words a
            // mapping, then the names in the same order.
            let w = e.word();
            let count = e.w(d, 0).min((d.len() / (3 * w).max(1)) as u64) as usize;
            let mut names = d.get(2 * w + count * 3 * w..).unwrap_or_default().split(|c| *c == 0);
            let mut last = String::new();
            for i in 0..count {
                let Some(name) = names.next() else { break };
                let name = text(name);
                let (start, end) = (e.w(d, (2 + 3 * i) * w), e.w(d, (3 + 3 * i) * w));
                if name != last && files.len() < LIST * 4 {
                    files.push((name.clone(), format!("0x{start:x}–0x{end:x}")));
                }
                last = name;
            }
        }
        _ if core => {}
        _ => row(&format!("{name} note type {kind}"), util::size(d.len() as u64), false),
    }
}

fn signal(n: u64) -> String {
    SIGNALS.get(n as usize).filter(|s| !s.is_empty()).map_or_else(|| format!("signal {n}"), |s| s.to_string())
}

/// What a symbol table holds: its counts, and its first names by side.
struct Symbols {
    total: usize,
    cut: bool,
    imports: usize,
    exports: usize,
    funcs: usize,
    objects: usize,
    imported: Vec<(String, String)>,
    exported: Vec<(String, String)>,
    files: Vec<String>,
}

/// The symbol table section `name` and the strings it links to.
fn symbols(e: &Elf, name: &str) -> Option<Symbols> {
    let sec = e.sec(name)?;
    let step = if e.wide { 24 } else { 16 };
    let entsize = if sec.entsize as usize >= step { sec.entsize as usize } else { step };
    let b = e.bytes(sec.off, sec.size);
    let strings =
        e.secs.get(sec.link as usize).filter(|s| s.kind == 3).map(|s| e.bytes(s.off, s.size)).unwrap_or_default();
    let total = (sec.size / entsize as u64) as usize;
    let mut s = Symbols {
        total: total.saturating_sub(1),
        cut: (b.len() as u64) < sec.size,
        imports: 0,
        exports: 0,
        funcs: 0,
        objects: 0,
        imported: Vec::new(),
        exported: Vec::new(),
        files: Vec::new(),
    };
    for r in b.chunks_exact(entsize).skip(1) {
        let (name_at, info, shndx, value, size) = if e.wide {
            (e.n(r, 0, 4), r[4], e.n(r, 6, 2), e.n(r, 8, 8), e.n(r, 16, 8))
        } else {
            (e.n(r, 0, 4), r[12], e.n(r, 14, 2), e.n(r, 4, 4), e.n(r, 8, 4))
        };
        let (bind, kind) = (info >> 4, info & 15);
        let kind_name = ["NOTYPE", "OBJECT", "FUNC", "SECTION", "FILE", "COMMON", "TLS"]
            .get(kind as usize)
            .copied()
            .unwrap_or("OTHER");
        match kind {
            2 | 10 => s.funcs += 1,
            1 | 5 | 6 => s.objects += 1,
            4 if s.files.len() < 12 => {
                let file = strz(&strings, name_at as usize);
                if !file.is_empty() && !s.files.contains(&file) {
                    s.files.push(file);
                }
            }
            _ => {}
        }
        if name_at == 0 || kind == 3 || kind == 4 {
            continue;
        }
        if shndx == 0 {
            s.imports += 1;
            if s.imported.len() < LIST {
                let weak = if bind == 2 { " · weak" } else { "" };
                s.imported.push((strz(&strings, name_at as usize), format!("{kind_name}{weak}")));
            }
        } else if matches!(bind, 1 | 2) {
            s.exports += 1;
            if s.exported.len() < LIST {
                let weak = if bind == 2 { " · weak" } else { "" };
                let v = format!("{kind_name} · 0x{value:x} · {}{weak}", util::size(size));
                s.exported.push((strz(&strings, name_at as usize), v));
            }
        }
    }
    Some(s)
}

/// The hardening a loader and a compiler leave marks of: PIE, RELRO, a
/// non-executable stack, stack canaries, fortified calls, control-flow
/// protection. Each is a hint read from the file, not a proof.
fn hardening(e: &Elf, kind: u64, pie: bool, d: &Dynamic, notes: &Notes) -> String {
    let mut out = Vec::new();
    out.push(
        if kind == 3 && pie {
            "PIE"
        } else if kind == 3 {
            "position-independent"
        } else {
            "no PIE"
        }
        .to_string(),
    );
    let now = d.flags & 8 != 0 || d.flags1 & 1 != 0;
    out.push(
        match (e.segs.iter().any(|s| s.kind == 0x6474_e552), now) {
            (true, true) => "full RELRO",
            (true, false) => "partial RELRO",
            _ => "no RELRO",
        }
        .to_string(),
    );
    out.push(
        match e.segs.iter().find(|s| s.kind == 0x6474_e551) {
            Some(s) if s.flags & 1 == 0 => "NX stack",
            Some(_) => "executable stack",
            None => "no stack marking",
        }
        .to_string(),
    );
    // The names a canary and a fortified call import — in the dynamic
    // strings, or a static binary's own symbol names.
    let strtab = e.sec_bytes(".strtab").unwrap_or_default();
    let has = |needle: &[u8]| find(&d.strings, needle).is_some() || find(&strtab, needle).is_some();
    if has(b"__stack_chk_fail") || has(b"__stack_chk_guard") {
        out.push("stack canary".into());
    }
    if [&b"__memcpy_chk"[..], b"__sprintf_chk", b"__printf_chk", b"__strcpy_chk", b"__fprintf_chk", b"__snprintf_chk"]
        .iter()
        .any(|n| has(n))
    {
        out.push("fortified".into());
    }
    if !notes.cet.is_empty() {
        out.push(notes.cet.join("+"));
    }
    out.join(" · ")
}

/// Who built it: the compilers' own words in `.comment`, Go's build
/// information, Rust's marks.
fn toolchain(e: &Elf, o: &mut Out) {
    let comment = e.sec_bytes(".comment").unwrap_or_default();
    let mut said: Vec<String> = Vec::new();
    for s in comment.split(|c| *c == 0).map(text).filter(|s| !s.is_empty()) {
        if !said.contains(&s) && said.len() < 8 {
            said.push(s);
        }
    }
    if !said.is_empty() {
        o.kv("compiler", said.join("; "));
    }
    if let Some((version, module)) = e.sec_bytes(".go.buildinfo").and_then(|b| go(&b)) {
        o.kv("go version", version.clone());
        o.lead(format!("Go {}", version.trim_start_matches("go")));
        for (k, v) in module {
            o.kv(&k, v);
        }
    } else if let Some(v) = said.iter().find_map(|s| s.strip_prefix("rustc version ")) {
        o.lead(format!("Rust {}", v.split(' ').next().unwrap_or(v)));
    } else if e.sec(".rustc").is_some()
        || e.sec_bytes(".strtab").is_some_and(|s| find(&s, b"rust_begin_unwind").is_some())
    {
        o.kv("language", "Rust");
    }
}

/// Go's build information (Go 1.18 and later keep it inline): the
/// toolchain version, then the module's own lines.
fn go(b: &[u8]) -> Option<(String, Vec<(String, String)>)> {
    if !b.starts_with(b"\xff Go buildinf:") || b.get(15)? & 2 == 0 {
        return None;
    }
    let mut at = 32usize;
    let mut string = || {
        let mut len = 0usize;
        for i in 0..5 {
            let c = *b.get(at)?;
            at += 1;
            len |= usize::from(c & 0x7f) << (7 * i);
            if c & 0x80 == 0 {
                break;
            }
        }
        let s = b.get(at..at.checked_add(len)?)?;
        at += len;
        Some(s)
    };
    let version = text(string()?);
    let info = string().unwrap_or_default();
    // The module text sits between two 16-byte sentinels.
    let info = String::from_utf8_lossy(info.get(16..info.len().saturating_sub(16)).unwrap_or_default()).into_owned();
    let (mut out, mut deps) = (Vec::new(), 0);
    for line in info.lines() {
        let mut f = line.split('\t');
        match (f.next(), f.next(), f.next()) {
            (Some("path"), Some(p), _) => out.push(("go package".to_string(), p.to_string())),
            (Some("mod"), Some(m), v) => {
                out.push(("go module".to_string(), format!("{m} {}", v.unwrap_or_default()).trim().to_string()))
            }
            (Some("dep"), ..) => deps += 1,
            (Some("build"), Some(kv), _) => {
                if let Some((k, v)) = kv.split_once('=')
                    && matches!(
                        k,
                        "GOOS" | "GOARCH" | "CGO_ENABLED" | "vcs.revision" | "vcs.time" | "vcs.modified" | "-compiler"
                    )
                {
                    out.push((format!("go {}", k.trim_start_matches('-')), v.to_string()));
                }
            }
            _ => {}
        }
    }
    if deps > 0 {
        out.push(("go dependencies".into(), deps.to_string()));
    }
    Some((version, out))
}

/// A kernel module's `.modinfo`: `key=value` strings; the many aliases
/// and parameters are counted, not listed.
fn modinfo(b: &[u8]) -> Vec<(String, String)> {
    let (mut out, mut alias, mut parm): (Vec<(String, String)>, usize, usize) = (Vec::new(), 0, 0);
    for s in b.split(|c| *c == 0).filter(|s| !s.is_empty()).take(1 << 16) {
        let s = text(s);
        let Some((k, v)) = s.split_once('=') else { continue };
        match k {
            "alias" => alias += 1,
            "parm" | "parmtype" => parm += usize::from(k == "parm"),
            _ if out.len() < 64 => out.push((k.to_string(), v.to_string())),
            _ => {}
        }
    }
    if alias > 0 {
        out.push(("aliases".into(), alias.to_string()));
    }
    if parm > 0 {
        out.push(("parameters".into(), parm.to_string()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Body;

    /// A little ELF builder: sections by name, segments, in either width
    /// and byte order.
    struct BuildSec {
        name: String,
        kind: u32,
        flags: u64,
        addr: u64,
        bytes: Vec<u8>,
        link: u32,
    }

    pub(crate) struct Build {
        wide: bool,
        big: bool,
        kind: u16,
        machine: u16,
        secs: Vec<BuildSec>,
        /// type, flags, section index whose bytes it covers (0: none), vaddr
        segs: Vec<(u32, u32, usize, u64)>,
    }

    impl Build {
        pub fn new(wide: bool, big: bool, kind: u16, machine: u16) -> Self {
            Self { wide, big, kind, machine, secs: Vec::new(), segs: Vec::new() }
        }

        /// Add a section; its index (1-based: 0 is the null section).
        pub fn sec(&mut self, name: &str, kind: u32, flags: u64, addr: u64, bytes: &[u8], link: u32) -> usize {
            self.secs.push(BuildSec { name: name.into(), kind, flags, addr, bytes: bytes.to_vec(), link });
            self.secs.len()
        }

        pub fn seg(&mut self, kind: u32, flags: u32, sec: usize, vaddr: u64) {
            self.segs.push((kind, flags, sec, vaddr));
        }

        fn put(&self, b: &mut Vec<u8>, v: u64, len: usize) {
            let le = v.to_le_bytes();
            if self.big { b.extend(le[..len].iter().rev()) } else { b.extend(&le[..len]) }
        }

        fn word(&self, b: &mut Vec<u8>, v: u64) {
            self.put(b, v, if self.wide { 8 } else { 4 });
        }

        pub fn sym(&self, name: u32, info: u8, shndx: u16, value: u64, size: u64) -> Vec<u8> {
            let mut b = Vec::new();
            self.put(&mut b, name.into(), 4);
            if self.wide {
                b.extend([info, 0]);
                self.put(&mut b, shndx.into(), 2);
                self.put(&mut b, value, 8);
                self.put(&mut b, size, 8);
            } else {
                self.put(&mut b, value, 4);
                self.put(&mut b, size, 4);
                b.extend([info, 0]);
                self.put(&mut b, shndx.into(), 2);
            }
            b
        }

        pub fn dynent(&self, tag: u64, val: u64) -> Vec<u8> {
            let mut b = Vec::new();
            self.word(&mut b, tag);
            self.word(&mut b, val);
            b
        }

        pub fn note(&self, name: &str, kind: u32, desc: &[u8]) -> Vec<u8> {
            let mut b = Vec::new();
            self.put(&mut b, name.len() as u64 + 1, 4);
            self.put(&mut b, desc.len() as u64, 4);
            self.put(&mut b, kind.into(), 4);
            b.extend(name.as_bytes());
            b.push(0);
            b.resize(b.len().next_multiple_of(4), 0);
            b.extend(desc);
            b.resize(b.len().next_multiple_of(4), 0);
            b
        }

        /// The file: header, program headers, section bytes, then the
        /// section names and the section header table.
        pub fn done(mut self) -> Vec<u8> {
            let mut names = vec![0u8];
            let mut name_at = Vec::new();
            for s in &self.secs {
                name_at.push(names.len() as u32);
                names.extend(s.name.as_bytes());
                names.push(0);
            }
            name_at.push(names.len() as u32);
            names.extend(b".shstrtab\0");
            self.secs.push(BuildSec { name: ".shstrtab".into(), kind: 3, flags: 0, addr: 0, bytes: names, link: 0 });
            let (ehsize, phsize, shsize) = if self.wide { (64, 56, 64) } else { (52, 32, 40) };
            let mut at = ehsize + phsize * self.segs.len();
            let offs: Vec<usize> = self
                .secs
                .iter()
                .map(|s| {
                    let off = at;
                    at += s.bytes.len();
                    off
                })
                .collect();
            let shoff = at;
            let mut b = vec![0x7f, b'E', b'L', b'F', if self.wide { 2 } else { 1 }, if self.big { 2 } else { 1 }, 1, 0];
            b.resize(16, 0);
            self.put(&mut b, self.kind.into(), 2);
            self.put(&mut b, self.machine.into(), 2);
            self.put(&mut b, 1, 4);
            self.word(&mut b, 0x1000);
            self.word(&mut b, if self.segs.is_empty() { 0 } else { ehsize as u64 });
            self.word(&mut b, shoff as u64);
            self.put(&mut b, 0, 4);
            for v in [ehsize, phsize, self.segs.len(), shsize, self.secs.len() + 1, self.secs.len()] {
                self.put(&mut b, v as u64, 2);
            }
            for (kind, flags, sec, vaddr) in &self.segs {
                let (off, len) =
                    if *sec == 0 { (0, 0) } else { (offs[sec - 1] as u64, self.secs[sec - 1].bytes.len() as u64) };
                self.put(&mut b, (*kind).into(), 4);
                if self.wide {
                    self.put(&mut b, (*flags).into(), 4);
                    for v in [off, *vaddr, *vaddr, len, len, 0x1000] {
                        self.put(&mut b, v, 8);
                    }
                } else {
                    for v in [off, *vaddr, *vaddr, len, len, u64::from(*flags), 0x1000] {
                        self.put(&mut b, v, 4);
                    }
                }
            }
            for s in &self.secs {
                b.extend(&s.bytes);
            }
            b.resize(b.len() + shsize, 0);
            for (i, s) in self.secs.iter().enumerate() {
                self.put(&mut b, name_at[i].into(), 4);
                self.put(&mut b, s.kind.into(), 4);
                for v in [s.flags, s.addr, offs[i] as u64, s.bytes.len() as u64] {
                    self.word(&mut b, v);
                }
                self.put(&mut b, s.link.into(), 4);
                self.put(&mut b, 0, 4);
                self.word(&mut b, 1);
                // A symbol table's rows have the width's own size.
                self.word(&mut b, if matches!(s.kind, 2 | 11) { if self.wide { 24 } else { 16 } } else { 0 });
            }
            b
        }
    }

    fn rows(o: &Out) -> Vec<(usize, String, String)> {
        match &o.body {
            Some(Body::Tree { nodes }) => nodes.iter().map(|n| (n.depth, n.label.clone(), n.value.clone())).collect(),
            other => panic!("no tree: {other:?}"),
        }
    }

    fn has(o: &Out, label: &str, value: &str) -> bool {
        rows(o).iter().any(|(_, l, v)| l == label && v.contains(value))
    }

    /// A dynamically linked PIE: interpreter, needed libraries, RELRO and
    /// a stack marking, an import and an export, a build id.
    fn pie(wide: bool, big: bool) -> Vec<u8> {
        let mut b = Build::new(wide, big, 3, if wide { 62 } else { 8 });
        let interp = b.sec(".interp", 1, 2, 0x200, b"/lib/ld.so.1\0", 0);
        let dynstr = b"\0libc.so.6\0libm.so.6\0puts\0greet\0__stack_chk_fail\0/opt/lib\0";
        let strs = b.sec(".dynstr", 3, 2, 0x300, dynstr, 0);
        let mut syms = b.sym(0, 0, 0, 0, 0);
        syms.extend(b.sym(21, 0x12, 0, 0, 0)); // puts: undefined function
        syms.extend(b.sym(26, 0x12, 5, 0x1000, 24)); // greet: defined function
        b.sec(".dynsym", 11, 2, 0x400, &syms, strs as u32);
        let mut d = Vec::new();
        for (tag, val) in [
            (1, 1),
            (1, 11),
            (5, 0x300),
            (10, dynstr.len() as u64),
            (29, 49),
            (30, 8),
            (0x6fff_fffb, 0x0800_0001),
            (0, 0),
        ] {
            d.extend(b.dynent(tag, val));
        }
        let dynamic = b.sec(".dynamic", 6, 3, 0x500, &d, strs as u32);
        let note = b.note("GNU", 3, &[0xab, 0xcd, 0xef, 0x01]);
        let notes = b.sec(".note.gnu.build-id", 7, 2, 0x600, &note, 0);
        b.sec(".comment", 1, 0x30, 0, b"GCC: (GNU) 14.2.0\0rustc version 1.90.0 (abc 2026-01-01)\0", 0);
        b.seg(3, 4, interp, 0x200);
        b.seg(1, 5, strs, 0x300);
        b.seg(2, 6, dynamic, 0x500);
        b.seg(4, 4, notes, 0x600);
        b.seg(0x6474_e551, 6, 0, 0);
        b.seg(0x6474_e552, 4, 0, 0);
        b.done()
    }

    #[test]
    fn an_executable_says_how_it_is_linked_hardened_and_built() {
        for (wide, big) in [(true, false), (false, true), (false, false), (true, true)] {
            let bytes = pie(wide, big);
            assert_eq!(crate::detect::detect_name(&bytes, "prog").format.id, "elf");
            let o = read(&Src::mem(&bytes), "elf").unwrap();
            let machine = if wide { "x86-64" } else { "MIPS" };
            assert_eq!(
                o.lead,
                ["position-independent executable", machine, "dynamically linked", "stripped", "Rust 1.90.0"]
            );
            let class = format!(
                "{}, {}",
                if wide { "64-bit" } else { "32-bit" },
                if big { "big-endian" } else { "little-endian" }
            );
            assert_eq!(o.get("class"), Some(class.as_str()));
            assert_eq!((o.get("interpreter"), o.get("linking")), (Some("/lib/ld.so.1"), Some("dynamic")));
            assert_eq!((o.get("needs"), o.get("runpath")), (Some("libc.so.6, libm.so.6"), Some("/opt/lib")));
            assert_eq!(o.get("build id"), Some("abcdef01"));
            assert_eq!(o.get("hardening"), Some("PIE · full RELRO · NX stack · stack canary"));
            assert_eq!(o.get("compiler"), Some("GCC: (GNU) 14.2.0; rustc version 1.90.0 (abc 2026-01-01)"));
            assert_eq!(o.get("entry"), Some("0x1000"));
            assert!(has(&o, "imported symbols", "1") && has(&o, "puts", "FUNC"), "{:?}", rows(&o));
            assert!(has(&o, "greet", "FUNC · 0x1000 · 24 B"));
            assert!(has(&o, ".dynsym", "DYNSYM · addr 0x400") && has(&o, ".dynamic", "WA"), "{:?}", rows(&o));
            assert!(has(&o, "INTERP", "vaddr 0x200") && has(&o, "GNU_STACK", "RW-"));
            assert!(has(&o, "needed libraries", "2") && has(&o, "build id", "abcdef01"));
            // Every cut of it: fewer facts, never a panic.
            for cut in 0..bytes.len() {
                read(&Src::mem(&bytes[..cut]), "elf");
            }
        }
    }

    #[test]
    fn a_shared_object_an_object_and_a_static_program_are_told_apart() {
        let mut b = Build::new(true, false, 3, 183);
        let strs = b.sec(".dynstr", 3, 2, 0x300, b"\0libgreet.so.1\0", 0);
        let mut d = b.dynent(14, 1);
        d.extend(b.dynent(5, 0x300));
        d.extend(b.dynent(10, 15));
        d.extend(b.dynent(0, 0));
        let dynamic = b.sec(".dynamic", 6, 3, 0x500, &d, strs as u32);
        b.seg(1, 5, strs, 0x300);
        b.seg(2, 6, dynamic, 0x500);
        let o = read(&Src::mem(&b.done()), "elf").unwrap();
        assert_eq!(o.lead, ["shared object", "AArch64", "libgreet.so.1", "stripped"]);
        assert_eq!(o.get("hardening"), Some("position-independent · no RELRO · no stack marking"));

        let mut b = Build::new(true, false, 1, 243);
        let strs = b.sec(".strtab", 3, 0, 0, b"\0main.c\0main\0", 0);
        let mut syms = b.sym(0, 0, 0, 0, 0);
        syms.extend(b.sym(1, 4, 0xfff1, 0, 0));
        syms.extend(b.sym(8, 0x12, 1, 0, 40));
        b.sec(".symtab", 2, 0, 0, &syms, strs as u32);
        b.sec(".debug_info", 1, 0, 0, b"dwarf", 0);
        let o = read(&Src::mem(&b.done()), "elf").unwrap();
        assert_eq!(o.lead, ["relocatable object", "RISC-V", "not stripped, with debug info"]);
        assert!(o.get("entry").is_none(), "an object has no entry");
        assert!(has(&o, "symbol table", "2 in .symtab") && has(&o, "source files", "main.c"));

        let mut b = Build::new(true, false, 2, 62);
        let text = b.sec(".text", 1, 6, 0x401000, b"\xc3", 0);
        b.seg(1, 5, text, 0x401000);
        let o = read(&Src::mem(&b.done()), "elf").unwrap();
        assert_eq!(o.lead, ["executable", "x86-64", "statically linked", "stripped"]);
        assert!(o.get("hardening").unwrap().starts_with("no PIE"));
    }

    #[test]
    fn a_core_dump_says_who_crashed_and_how() {
        let mut b = Build::new(true, false, 4, 62);
        let mut psinfo = vec![0u8; 136];
        psinfo[24..28].copy_from_slice(&4242u32.to_le_bytes());
        psinfo[40..43].copy_from_slice(b"app");
        psinfo[56..67].copy_from_slice(b"app --serve");
        let mut status = vec![0u8; 336];
        status[12..14].copy_from_slice(&11u16.to_le_bytes());
        status[32..36].copy_from_slice(&4242u32.to_le_bytes());
        status[112 + 16 * 8..112 + 17 * 8].copy_from_slice(&0x40_1234u64.to_le_bytes());
        status[112 + 19 * 8..112 + 20 * 8].copy_from_slice(&0x7ffd_0000u64.to_le_bytes());
        let mut siginfo = vec![0u8; 128];
        siginfo[0..4].copy_from_slice(&11u32.to_le_bytes());
        siginfo[8..12].copy_from_slice(&1u32.to_le_bytes());
        siginfo[16..24].copy_from_slice(&0xdeadu64.to_le_bytes());
        let mut files = Vec::new();
        for v in [2u64, 4096, 0x40_0000, 0x40_1000, 0, 0x7f00_0000, 0x7f00_2000, 0] {
            files.extend(v.to_le_bytes());
        }
        files.extend(b"/usr/bin/app\0/usr/lib/libc.so.6\0");
        let mut notes = b.note("CORE", 3, &psinfo);
        notes.extend(b.note("CORE", 1, &status));
        notes.extend(b.note("CORE", 0x5349_4749, &siginfo));
        notes.extend(b.note("CORE", 0x4649_4c45, &files));
        let n = b.sec("note0", 7, 0, 0, &notes, 0);
        b.seg(4, 4, n, 0);
        let o = read(&Src::mem(&b.done()), "elf").unwrap();
        assert_eq!(o.lead, ["core dump", "x86-64", "app", "SIGSEGV"]);
        assert_eq!((o.get("command line"), o.get("signal")), (Some("app --serve"), Some("SIGSEGV")));
        assert_eq!(o.get("fault"), Some("SIGSEGV (code 1) at address 0xdead"));
        assert!(has(&o, "thread 4242", "SIGSEGV · rip 0x401234 · rsp 0x7ffd0000"), "{:?}", rows(&o));
        assert!(has(&o, "mapped files", "2") && has(&o, "/usr/lib/libc.so.6", "0x7f000000–0x7f002000"));
    }

    #[test]
    fn a_kernel_module_and_a_go_program_say_their_own() {
        let mut b = Build::new(true, false, 1, 62);
        b.sec(".modinfo", 1, 2, 0, b"license=GPL\0description=A test driver\0name=testdrv\0version=1.2\0alias=pci:v1\0alias=pci:v2\0depends=\0", 0);
        let o = read(&Src::mem(&b.done()), "elf").unwrap();
        assert_eq!(o.lead, ["kernel module", "x86-64", "stripped", "testdrv 1.2", "GPL"]);
        assert_eq!((o.get("description"), o.get("license")), (Some("A test driver"), Some("GPL")));
        assert!(has(&o, "aliases", "2"));

        let mut info = b"\xff Go buildinf:\x08\x02".to_vec();
        info.resize(32, 0);
        info.extend(b"\x08go1.22.3");
        let module = b"0123456789abcdefpath\texample.com/app\nmod\texample.com/app\tv1.0.0\th1:x\ndep\ta\tv1\nbuild\tGOOS=linux\nfedcba9876543210";
        info.push(module.len() as u8);
        info.extend(module);
        let mut b = Build::new(true, false, 2, 62);
        b.sec(".go.buildinfo", 1, 3, 0x1000, &info, 0);
        let o = read(&Src::mem(&b.done()), "elf").unwrap();
        assert!(o.lead.contains(&"Go 1.22.3".to_string()), "{:?}", o.lead);
        assert_eq!(
            (o.get("go package"), o.get("go module")),
            (Some("example.com/app"), Some("example.com/app v1.0.0"))
        );
        assert_eq!((o.get("go GOOS"), o.get("go dependencies")), (Some("linux"), Some("1")));
    }

    /// A header that lies — offsets past the file, counts in the
    /// thousands, a string table that is no string table: fewer facts,
    /// nothing out of bounds.
    #[test]
    fn a_lying_elf_walks_nothing_out_of_bounds() {
        let good = pie(true, false);
        for at in 0..64 {
            let mut b = good.clone();
            for v in [0xffu8, 0x80, 0] {
                b[at] = v;
                read(&Src::mem(&b), "elf");
            }
        }
        let mut b = good.clone();
        b[40..48].copy_from_slice(&u64::MAX.to_le_bytes());
        let o = read(&Src::mem(&b), "elf").unwrap();
        assert!(o.get("symbols").is_none(), "an unreachable section table says nothing of symbols");
        assert_eq!(o.notes, ["the section table is cut: 0 of 8 sections could be read"]);
        assert!(
            read(&Src::mem(b"\x7fELF"), "elf").is_none()
                && read(&Src::mem(b"not an elf at all, really"), "elf").is_none()
        );
    }
}
