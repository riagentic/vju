//! Commodore 8-bit machines: programs (BASIC listed), 1541/1571/1581
//! disk images, T64 tape archives, raw tapes, cartridges, G64 disks and
//! Koala/Doodle pictures drawn.

use super::super::{Src, ascii, be, get, le, picture};
use super::{addr, petscii, rows_or_none};
use crate::schema::{Body, Doc, Section};
use crate::sig::Hit;
use crate::util;

pub(super) fn magic(b: &[u8]) -> Option<Hit> {
    if b.starts_with(b"C64 tape image file") || b.starts_with(b"C64S tape") {
        return Some(("t64", "T64 tape archive header"));
    }
    if b.starts_with(b"C64 CARTRIDGE   ") {
        return Some(("c64-crt", "C64 cartridge header"));
    }
    if b.starts_with(b"GCR-1541") {
        return Some(("g64", "G64 disk header"));
    }
    if b.len() == 10003 && b.starts_with(&[0x00, 0x60]) {
        return Some(("koala", "10003 bytes loading at $6000: a Koala picture"));
    }
    if b.len() == 9218 && b.starts_with(&[0x00, 0x5c]) {
        return Some(("doodle", "9218 bytes loading at $5C00: a Doodle picture"));
    }
    Kind::of(b).filter(|k| k.header(b).is_some()).map(|k| match k {
        Kind::D64(_) => ("cbm-disk", "a 1541 disk's size and its directory header on track 18"),
        Kind::D71 => ("cbm-disk", "a 1571 disk's size and its directory header on track 18"),
        Kind::D81 => ("cbm-disk", "a 1581 disk's size and its header on track 40"),
    })
}

/// BASIC V2's keywords, from token 0x80.
const BASIC: [&str; 76] = [
    "END", "FOR", "NEXT", "DATA", "INPUT#", "INPUT", "DIM", "READ", "LET", "GOTO", "RUN", "IF", "RESTORE", "GOSUB",
    "RETURN", "REM", "STOP", "ON", "WAIT", "LOAD", "SAVE", "VERIFY", "DEF", "POKE", "PRINT#", "PRINT", "CONT", "LIST",
    "CLR", "CMD", "SYS", "OPEN", "CLOSE", "GET", "NEW", "TAB(", "TO", "FN", "SPC(", "THEN", "NOT", "STEP", "+", "-",
    "*", "/", "^", "AND", "OR", ">", "=", "<", "SGN", "INT", "ABS", "USR", "FRE", "POS", "SQR", "RND", "LOG", "EXP",
    "COS", "SIN", "TAN", "ATN", "PEEK", "LEN", "STR$", "VAL", "ASC", "CHR$", "LEFT$", "RIGHT$", "MID$", "GO",
];

/// The machine whose BASIC programs load at `load`.
fn basic_start(load: u64) -> Option<&'static str> {
    Some(match load {
        0x0801 => "C64",
        0x1c01 => "C128",
        0x1001 => "VIC-20 or C16/Plus4",
        0x1201 => "VIC-20 (expanded)",
        0x0401 => "PET or VIC-20 (3K)",
        _ => return None,
    })
}

/// A tokenised BASIC program listed: its text, its lines, and where
/// the bytes after it start. A line runs to its zero byte: its link is
/// only asked to be an address (the machine rewrites the links on
/// loading, and many a stub before machine code carries stale ones).
fn basic(b: &[u8]) -> Option<(String, usize, usize)> {
    let (mut at, mut text, mut lines) = (2, String::new(), 0);
    loop {
        let next = le(b, at, 2)? as usize;
        if next == 0 {
            break;
        }
        if next < 0x100 {
            return None;
        }
        let len = b.get(at + 4..)?.iter().take(256).position(|c| *c == 0)?;
        let end = at + 4 + len + 1;
        let body = &b[at + 4..end];
        text.push_str(&format!("{} ", le(b, at + 2, 2)?));
        let (mut quoted, mut rem) = (false, false);
        for &c in &body[..body.len() - 1] {
            match c {
                b'"' => {
                    quoted = !quoted;
                    text.push('"');
                }
                0x80..=0xcb if !quoted && !rem => {
                    text.push_str(BASIC[usize::from(c - 0x80)]);
                    rem = c == 0x8f;
                }
                0xff if !quoted => text.push('π'),
                0x20..=0x5a => text.push(char::from(c)),
                0x5b => text.push('['),
                0x5c => text.push('£'),
                0x5d => text.push(']'),
                0x5e => text.push('↑'),
                0x5f => text.push('←'),
                // A control or graphics character: its code, as listings write it.
                _ => text.push_str(&format!("{{${c:02x}}}")),
            }
        }
        text.push('\n');
        lines += 1;
        at = end;
    }
    (lines > 0).then_some((text, lines, at + 2))
}

/// The three vectors a 6502 program ROM ends in (NMI, reset, IRQ), when
/// its reset points into the ROM as it sits at the top of memory.
fn rom_vectors(b: &[u8]) -> Option<[u64; 3]> {
    let at = b.len().checked_sub(6)?;
    let v = [le(b, at, 2)?, le(b, at + 2, 2)?, le(b, at + 4, 2)?];
    let base = 0x10000u64.saturating_sub(b.len() as u64).max(0x8000);
    (v[1] >= base).then_some(v)
}

/// A `.prg`: two bytes of load address, then the program. BASIC is
/// listed; machine code says where it loads. A file that would not fit
/// the memory above its load address, or a whole power of two long, is
/// no Commodore program but a raw dump (a cartridge's program ROM).
pub(super) fn prg(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("prg"));
    let Some(load) = le(b, 0, 2).filter(|_| b.len() > 2) else {
        return src.bytes_view(doc.note("shorter than a load address"));
    };
    let end = load + b.len() as u64 - 3;
    let listing = basic_start(load).and_then(|m| basic(b).map(|l| (m, l)));
    let raw = b.len() >= 1024 && b.len().is_power_of_two() && src.size == b.len() as u64;
    if listing.is_none() && (raw || end > 0xffff || src.size > b.len() as u64) {
        let doc = doc.meta("kind", "raw program data: no Commodore program with a load address");
        let doc = match rom_vectors(b).filter(|_| raw) {
            Some([nmi, reset, irq]) => doc
                .summary(format!("Raw PRG data · {} · 6502 ROM, reset at {}", util::size(src.size), addr(reset)))
                .meta("reset vector", addr(reset))
                .meta("nmi vector", addr(nmi))
                .meta("irq vector", addr(irq)),
            None => doc.summary(format!("Raw PRG data · {}", util::size(src.size))),
        };
        return src.bytes_view(doc);
    }
    let doc = doc
        .meta("load address", addr(load))
        .meta("end address", addr(end))
        .meta("program", util::size(b.len() as u64 - 2));
    match listing {
        Some((machine, (text, lines, after))) => {
            let code = b.len().saturating_sub(after);
            let doc = doc
                .summary(format!("Commodore program · BASIC ({machine}) · {}", util::counted(lines, "line", "lines")))
                .meta("kind", format!("BASIC program, loads at the {machine} BASIC start"))
                .meta("BASIC lines", lines.to_string());
            let doc = if code > 0 {
                doc.meta("after the BASIC", format!("{} of machine code or data", util::size(code as u64)))
            } else {
                doc
            };
            doc.body(Body::Text { text, lang: None, mono: true, lines })
        }
        None => doc
            .summary(format!("Commodore program · machine code at {}–{}", addr(load), addr(end)))
            .meta("kind", "machine code or data (no BASIC line links)")
            .body(Body::None),
    }
}

/// A Commodore disk image, by its size: a 1541 disk of 35 or 40 tracks,
/// a double-sided 1571, a 3.5" 1581. Each may carry one error byte per
/// sector after the sectors.
#[derive(Clone, Copy)]
enum Kind {
    D64(usize),
    D71,
    D81,
}

/// Sectors on 1541 track `t` (1-based): the four speed zones.
fn zone(t: usize) -> usize {
    match t {
        1..=17 => 21,
        18..=24 => 19,
        25..=30 => 18,
        _ => 17,
    }
}

impl Kind {
    fn of(b: &[u8]) -> Option<Kind> {
        Some(match b.len() {
            174848 | 175531 => Kind::D64(35),
            196608 | 197376 => Kind::D64(40),
            349696 | 351062 => Kind::D71,
            819200 | 822400 => Kind::D81,
            _ => return None,
        })
    }

    fn tracks(self) -> usize {
        match self {
            Kind::D64(t) => t,
            Kind::D71 => 70,
            Kind::D81 => 80,
        }
    }

    /// The sector at track `t` (from 1), sector `s`.
    fn sector(self, b: &[u8], t: usize, s: usize) -> Option<&[u8]> {
        if t == 0 || t > self.tracks() {
            return None;
        }
        let before = match self {
            Kind::D81 => (s < 40).then_some((t - 1) * 40)?,
            _ => {
                let side = |t: usize| if t > 35 && matches!(self, Kind::D71) { t - 35 } else { t };
                (s < zone(side(t))).then_some((1..t).map(|x| zone(side(x))).sum::<usize>())?
            }
        };
        get(b, (before + s) * 256, 256)
    }

    /// The header sector, when it is one: the directory track's link
    /// and the DOS version byte the drive writes.
    fn header(self, b: &[u8]) -> Option<&[u8]> {
        match self {
            Kind::D81 => self.sector(b, 40, 0).filter(|h| h[..3] == [40, 3, b'D']),
            _ => self.sector(b, 18, 0).filter(|h| h[0] == 18 && h[1] <= 1 && h[2] == b'A'),
        }
    }
}

/// A `.d64`, `.d71` or `.d81`: the disk's name and id, its free blocks
/// from the allocation map, and the directory as the drive lists it.
pub(super) fn disk(src: &Src) -> Doc {
    const TYPES: [&str; 8] = ["DEL", "SEQ", "PRG", "USR", "REL", "CBM", "?", "?"];
    let (b, doc) = (&src.head[..], src.doc("cbm-disk"));
    let Some((kind, h)) = Kind::of(b).and_then(|k| Some((k, k.header(b)?))) else {
        return src.bytes_view(doc.note("no Commodore disk of a known size with a directory header"));
    };
    let (drive, name, id, dos, free, first) = match kind {
        Kind::D81 => {
            // Two map sectors, 40 tracks each: six bytes a track, the
            // first its free count. Track 40 is the directory's.
            let free = (0..80usize)
                .filter(|t| *t != 39)
                .filter_map(|t| kind.sector(b, 40, 1 + t / 40).map(|m| usize::from(m[0x10 + 6 * (t % 40)])))
                .sum::<usize>();
            ("1581", &h[4..20], &h[0x16..0x18], &h[0x19..0x1b], free, (40, 3))
        }
        _ => {
            let mut free = (1..=35usize).filter(|t| *t != 18).map(|t| usize::from(h[4 * t])).sum::<usize>();
            let double = matches!(kind, Kind::D71) && h[3] & 0x80 != 0;
            if double {
                free += (36..=70usize).filter(|t| *t != 53).map(|t| usize::from(h[0xdd + t - 36])).sum::<usize>();
            }
            let drive = match kind {
                Kind::D71 if double => "1571, double-sided",
                Kind::D71 => "1571, one side in use",
                Kind::D64(40) => "1541, 40 tracks",
                _ => "1541",
            };
            (drive, &h[0x90..0xa0], &h[0xa2..0xa4], &h[0xa5..0xa7], free, (18, 1))
        }
    };
    let errors = b.len() % 256 != 0;
    let (mut rows, mut at, mut seen) = (Vec::new(), first, std::collections::HashSet::new());
    // The directory chain: bounded by the sectors a disk has.
    while let Some(s) = kind.sector(b, at.0, at.1).filter(|_| seen.insert(at)) {
        for e in s.as_chunks::<32>().0.iter().filter(|e| e[2] != 0) {
            let kind = format!(
                "{}{}{}",
                TYPES[usize::from(e[2] & 7)],
                if e[2] & 0x80 == 0 { "*" } else { "" },
                if e[2] & 0x40 != 0 { "<" } else { "" }
            );
            rows.push(vec![le(e, 0x1e, 2).unwrap_or(0).to_string(), petscii(&e[5..21]), kind]);
        }
        at = (usize::from(s[0]), usize::from(s[1]));
    }
    let name = petscii(name);
    let mut doc = doc
        .summary(format!(
            "Commodore disk · {drive} · “{name}” · {} · {free} blocks free",
            util::counted(rows.len(), "file", "files")
        ))
        .meta("drive", drive)
        .meta("disk name", name)
        .meta("disk id", petscii(id))
        .meta("DOS type", petscii(dos))
        .meta("files", rows.len().to_string())
        .meta("blocks free", free.to_string());
    if errors {
        doc = doc.meta("error bytes", "one per sector, after the sectors");
    }
    doc.body(rows_or_none(&["blocks", "name", "type"], rows))
}

/// A `.t64`: a tape archive's directory of files with their addresses.
pub(super) fn t64(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("t64"));
    let Some(h) = get(b, 0, 64) else { return src.bytes_view(doc.note("shorter than a T64 header")) };
    let (max, used) = (le(h, 0x22, 2).unwrap_or(0) as usize, le(h, 0x24, 2).unwrap_or(0));
    let mut rows = Vec::new();
    for e in (0..max).map_while(|i| get(b, 64 + 32 * i, 32)).filter(|e| e[0] != 0) {
        let (start, end, at) = (le(e, 2, 2).unwrap_or(0), le(e, 4, 2).unwrap_or(0), le(e, 8, 4).unwrap_or(0));
        let kind = match (e[0], e[1]) {
            (3, _) => "memory snapshot".to_string(),
            (_, t) if t & 7 != 0 && t >= 0x80 => {
                ["DEL", "SEQ", "PRG", "USR", "REL"].get(usize::from(t & 7)).unwrap_or(&"?").to_string()
            }
            _ => "tape file".to_string(),
        };
        let size = end.saturating_sub(start);
        let stored = if at + size <= b.len() as u64 { "" } else { "cut short" };
        rows.push(vec![
            petscii(&e[16..32]).trim().to_string(),
            kind,
            addr(start),
            addr(end),
            size.to_string(),
            stored.into(),
        ]);
    }
    let name = ascii(&h[0x28..0x40]);
    doc.summary(format!("C64 tape archive · “{name}” · {}", util::counted(rows.len(), "file", "files")))
        .meta("tape name", name)
        .meta("tape version", format!("0x{:04X}", le(h, 0x20, 2).unwrap_or(0)))
        .meta("directory slots", format!("{used} used of {max}"))
        .body(rows_or_none(&["name", "type", "start", "end", "bytes", ""], rows))
}

/// A raw `.tap`: the pulses a datasette read, as cycle counts.
pub(super) fn raw_tape(b: &[u8], doc: Doc) -> Doc {
    let Some(h) = get(b, 0, 20) else { return doc.note("the raw tape header is cut short").body(Body::None) };
    let (version, said, data) = (h[12], le(h, 16, 4).unwrap_or(0), &b[20..]);
    let machine = ["C64", "VIC-20", "C16/Plus4"].get(usize::from(h[13])).copied().unwrap_or("unknown machine");
    let video = if h[14] == 1 { "NTSC" } else { "PAL" };
    // A zero byte is an overflow: in version 1 its length follows in
    // three bytes; in version 0 it stands for a long pause.
    let (mut pulses, mut cycles, mut i) = (0u64, 0u64, 0);
    while i < data.len() {
        pulses += 1;
        if data[i] == 0 && version >= 1 {
            cycles += le(data, i + 1, 3).unwrap_or(0);
            i += 4;
        } else {
            cycles += u64::from(data[i]).max(256 * u64::from(data[i] == 0)) * 8;
            i += 1;
        }
    }
    let clock = if h[14] == 1 { 1_022_727 } else { 985_248 };
    let length = crate::schema::duration(cycles * 1000 / clock);
    doc.summary(format!("Tape image · {machine} raw pulses · about {length}"))
        .meta("system", format!("{machine} ({video}), raw datasette pulses"))
        .meta("TAP version", version.to_string())
        .meta("pulses", pulses.to_string())
        .meta("playing time", format!("about {length}"))
        .meta(
            "data size",
            format!(
                "{said} bytes said, {} — {}",
                data.len(),
                if said == data.len() as u64 { "matches" } else { "differs" }
            ),
        )
        .body(Body::None)
}

/// The hardware a `.crt` names by its type number.
const CARTS: [&str; 61] = [
    "Normal cartridge",
    "Action Replay",
    "KCS Power Cartridge",
    "Final Cartridge III",
    "Simons' BASIC",
    "Ocean type 1",
    "Expert Cartridge",
    "Fun Play / Power Play",
    "Super Games",
    "Atomic Power",
    "Epyx Fastload",
    "Westermann Learning",
    "Rex Utility",
    "Final Cartridge I",
    "Magic Formel",
    "C64 Game System (System 3)",
    "Warp Speed",
    "Dinamic",
    "Zaxxon / Super Zaxxon",
    "Magic Desk / Domark / HES Australia",
    "Super Snapshot V5",
    "Comal-80",
    "Structured BASIC",
    "Ross",
    "Dela EP64",
    "Dela EP7x8",
    "Dela EP256",
    "Rex EP256",
    "Mikro Assembler",
    "Final Cartridge Plus",
    "Action Replay 4",
    "Stardos",
    "EasyFlash",
    "EasyFlash Xbank",
    "Capture",
    "Action Replay 3",
    "Retro Replay",
    "MMC64",
    "MMC Replay",
    "IDE64",
    "Super Snapshot V4",
    "IEEE-488",
    "Game Killer",
    "Prophet64",
    "EXOS",
    "Freeze Frame",
    "Freeze Machine",
    "Snapshot64",
    "Super Explode V5.0",
    "Magic Voice",
    "Action Replay 2",
    "MACH 5",
    "Diashow-Maker",
    "Pagefox",
    "Kingsoft",
    "Silverrock 128K",
    "Formel 64",
    "RGCD",
    "RR-Net MK3",
    "EasyCalc",
    "GMod2",
];

/// A `.crt`: the cartridge's name and hardware, then its CHIP packets.
pub(super) fn crt(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("c64-crt"));
    let Some(h) = get(b, 0, 0x40) else { return src.bytes_view(doc.note("shorter than a cartridge header")) };
    let (hlen, kind) = (be(h, 0x10, 4).unwrap_or(0x40), be(h, 0x16, 2).unwrap_or(0));
    let hardware = CARTS.get(kind as usize).map_or(format!("type {kind}"), |n| format!("{n} (type {kind})"));
    let name = ascii(&h[0x20..0x40]);
    let (mut at, mut sections, mut rom) = (hlen.max(0x40) as usize, Vec::new(), 0u64);
    while let Some(p) = get(b, at, 16).filter(|p| p.starts_with(b"CHIP")) {
        let (len, chip, bank, load, size) = (
            be(p, 4, 4).unwrap_or(0),
            be(p, 8, 2).unwrap_or(0),
            be(p, 10, 2).unwrap_or(0),
            be(p, 12, 2).unwrap_or(0),
            be(p, 14, 2).unwrap_or(0),
        );
        let chip = ["ROM", "RAM", "Flash ROM"].get(chip as usize).copied().unwrap_or("chip");
        rom += size;
        sections.push(Section {
            name: format!("{chip} bank {bank} at {}", addr(load)),
            offset: at as u64 + 16,
            size,
            note: if at as u64 + 16 + size > b.len() as u64 { "cut short".into() } else { String::new() },
        });
        if len < 16 {
            break;
        }
        at = at.saturating_add(len as usize);
    }
    let doc = doc
        .summary(format!("C64 cartridge · {name} · {hardware} · {}", util::size(rom)))
        .meta("name", name)
        .meta("hardware", hardware)
        .meta("format version", format!("{}.{:02}", h[0x14], h[0x15]))
        .meta("EXROM / GAME lines", format!("{} / {}", h[0x18], h[0x19]))
        .meta("chip packets", sections.len().to_string())
        .meta("chip data", util::size(rom));
    if sections.is_empty() { doc.body(Body::None) } else { doc.body(Body::Sections { sections }) }
}

/// A `.g64`: a 1541 disk as its raw GCR tracks.
pub(super) fn g64(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("g64"));
    let Some(h) = get(b, 0, 12) else { return src.bytes_view(doc.note("shorter than a G64 header")) };
    let (slots, max) = (usize::from(h[9]), le(h, 10, 2).unwrap_or(0));
    let stored = (0..slots).filter(|i| le(b, 12 + 4 * i, 4).is_some_and(|o| o != 0)).count();
    doc.summary(format!("C64 GCR disk · {stored} tracks stored"))
        .meta("format version", h[8].to_string())
        .meta("half-track slots", slots.to_string())
        .meta("tracks stored", stored.to_string())
        .meta("longest track", format!("{max} bytes"))
        .body(Body::None)
}

/// The C64's sixteen colours (the Pepto measurements).
const PALETTE: [[u8; 3]; 16] = [
    [0x00, 0x00, 0x00],
    [0xff, 0xff, 0xff],
    [0x68, 0x37, 0x2b],
    [0x70, 0xa4, 0xb2],
    [0x6f, 0x3d, 0x86],
    [0x58, 0x8d, 0x43],
    [0x35, 0x28, 0x79],
    [0xb8, 0xc7, 0x6f],
    [0x6f, 0x4f, 0x25],
    [0x43, 0x39, 0x00],
    [0x9a, 0x67, 0x59],
    [0x44, 0x44, 0x44],
    [0x6c, 0x6c, 0x6c],
    [0x9a, 0xd2, 0x84],
    [0x6c, 0x5e, 0xb5],
    [0x95, 0x95, 0x95],
];

/// 320×200 pixels from a bitmap, each pixel's colour number chosen by
/// `colour(cell, x in cell, bitmap byte)`.
fn bitmap(bits: &[u8], colour: impl Fn(usize, usize, u8) -> u8) -> Option<Body> {
    let mut px = Vec::with_capacity(320 * 200 * 4);
    for y in 0..200 {
        for x in 0..320 {
            let cell = (y / 8) * 40 + x / 8;
            let c = PALETTE[usize::from(colour(cell, x & 7, bits[cell * 8 + (y & 7)]) & 15)];
            px.extend([c[0], c[1], c[2], 0xff]);
        }
    }
    picture(320, 200, &px, 2)
}

/// A Koala Painter picture: a multicolour bitmap (160×200, wide
/// pixels), screen and colour memory, the background colour.
pub(super) fn koala(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("koala"));
    if b.len() != 10003 {
        return src.bytes_view(doc.note("a Koala picture is exactly 10003 bytes"));
    }
    let (bits, screen, ram, back) = (&b[2..8002], &b[8002..9002], &b[9002..10002], b[10002]);
    let body = bitmap(bits, |cell, x, byte| match byte >> (6 - (x & 6)) & 3 {
        0 => back,
        1 => screen[cell] >> 4,
        2 => screen[cell],
        _ => ram[cell],
    });
    doc.summary("Koala picture · C64 multicolour 160×200")
        .meta("load address", addr(le(b, 0, 2).unwrap_or(0)))
        .meta("mode", "multicolour bitmap, 160×200 (drawn with wide pixels)")
        .body(body.unwrap_or(Body::None))
}

/// A Doodle picture: colours first, then a hires bitmap (320×200).
pub(super) fn doodle(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("doodle"));
    if b.len() != 9218 {
        return src.bytes_view(doc.note("a Doodle picture is exactly 9218 bytes"));
    }
    let (screen, bits) = (&b[2..1002], &b[1026..9026]);
    let body = bitmap(bits, |cell, x, byte| if byte & (0x80 >> x) != 0 { screen[cell] >> 4 } else { screen[cell] });
    doc.summary("Doodle picture · C64 hires 320×200")
        .meta("load address", addr(le(b, 0, 2).unwrap_or(0)))
        .meta("mode", "hires bitmap, 320×200")
        .body(body.unwrap_or(Body::None))
}

#[cfg(test)]
mod tests {
    use super::super::tests::cuts;
    use super::*;
    use crate::game::probe::{meta, pixels, view};

    /// `10 PRINT "HI":GOTO 10` and `20 REM END` at the C64's BASIC start.
    #[test]
    fn a_basic_prg_is_listed() {
        let l1 = [&[0x99][..], b" \"HI\":", &[0x89], b" 10", &[0]].concat();
        let l2 = [&[0x8f][..], b" END\x80", &[0]].concat();
        let mut p = vec![0x01, 0x08];
        let mut a = 0x0801;
        for (no, l) in [(10u16, &l1), (20, &l2)] {
            a += 4 + l.len() as u16;
            p.extend(a.to_le_bytes());
            p.extend(no.to_le_bytes());
            p.extend(l);
        }
        p.extend([0, 0]);
        let (id, doc) = view("hello.prg", &p);
        assert_eq!(id, "prg");
        assert_eq!(doc.summary, "Commodore program · BASIC (C64) · 2 lines");
        let Body::Text { text, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(text, "10 PRINT \"HI\":GOTO 10\n20 REM END{$80}\n");
        assert_eq!(meta(&doc, "load address"), "$0801");
        cuts("hello.prg", &p);
        // Machine code: where it loads, and no listing.
        let (_, doc) = view("code.prg", &[0x00, 0xc0, 0xa9, 0x00, 0x60]);
        assert_eq!(doc.summary, "Commodore program · machine code at $C000–$C002");
        assert_eq!(doc.body, Body::None);
        // A link that is no address is no listing.
        let (_, doc) = view("bad.prg", &[0x01, 0x08, 0x07, 0x00, 1, 0, 0x99, 0]);
        assert_eq!(doc.body, Body::None);
        // A stub before machine code, its link stale: `2024 SYS2061`,
        // and what follows it.
        let stub = [&[0x01, 0x08, 0x0a, 0x08, 0xe8, 0x07, 0x9e][..], b"2061\0\0\0", &[0xa9, 0x5a, 0x60]].concat();
        let (_, doc) = view("stub.prg", &stub);
        assert!(matches!(&doc.body, Body::Text { text, .. } if text == "2024 SYS2061\n"), "{:?}", doc.body);
        assert_eq!(meta(&doc, "after the BASIC"), "3 B of machine code or data");
    }

    /// A program ROM dumped under the same extension is no Commodore
    /// program: it has no load address, and says so.
    #[test]
    fn a_raw_program_rom_is_not_a_commodore_program() {
        let mut rom = vec![0xeau8; 8192];
        rom[..2].copy_from_slice(&[0xd8, 0xa2]);
        rom[8186..].copy_from_slice(&[0xec, 0xe0, 0x00, 0xe0, 0x00, 0xe0]);
        let (id, doc) = view("mapper.prg", &rom);
        assert_eq!(id, "prg");
        assert_eq!(doc.summary, "Raw PRG data \u{b7} 8.0 KB \u{b7} 6502 ROM, reset at $E000");
        assert_eq!(meta(&doc, "nmi vector"), "$E0EC");
        assert_eq!(meta(&doc, "load address"), "");
        assert!(matches!(doc.body, Body::Hex { .. }), "{:?}", doc.body);
        // One that would run past the end of memory is none either.
        let mut over = vec![0x90u8; 3000];
        over[..2].copy_from_slice(&[0x00, 0xfc]);
        assert_eq!(view("over.prg", &over).1.summary, "Raw PRG data \u{b7} 2.9 KB");
    }

    /// A 1541 image: header and one directory sector.
    pub fn d64() -> Vec<u8> {
        let mut d = vec![0u8; 174848];
        let at = 357 * 256; // 17 tracks of 21 sectors before track 18
        d[at..at + 3].copy_from_slice(&[18, 1, b'A']);
        for t in 1..=35 {
            d[at + 4 * t] = if t == 18 { 17 } else { zone(t) as u8 };
        }
        d[at + 4] = 10;
        d[at + 0x90..at + 0xa0].copy_from_slice(b"MY DISK\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0");
        d[at + 0xa2..at + 0xa7].copy_from_slice(b"01\xa02A");
        let dir = at + 256;
        d[dir + 1] = 0xff;
        d[dir + 2] = 0x82;
        d[dir + 5..dir + 21].copy_from_slice(b"GAME\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0");
        d[dir + 0x1e] = 42;
        d[dir + 32 + 2] = 0x01;
        d[dir + 32 + 5..dir + 32 + 21].copy_from_slice(b"NOTES\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0");
        d[dir + 32 + 0x1e] = 3;
        d
    }

    #[test]
    fn a_d64_lists_its_directory() {
        let d = d64();
        let (id, doc) = view("disk.d64", &d);
        assert_eq!(id, "cbm-disk");
        assert_eq!(crate::detect::detect_bytes(&d, None).format.id, "cbm-disk");
        let free: usize = (1..=35).filter(|t| *t != 18).map(zone).sum::<usize>() - 11;
        assert_eq!(doc.summary, format!("Commodore disk · 1541 · “MY DISK” · 2 files · {free} blocks free"));
        assert_eq!((meta(&doc, "disk id"), meta(&doc, "DOS type")), ("01".into(), "2A".into()));
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[0], ["42", "GAME", "PRG"]);
        assert_eq!(rows[1], ["3", "NOTES", "SEQ*"]);
        // A directory that links to itself ends.
        let mut looped = d.clone();
        looped[358 * 256] = 18;
        looped[358 * 256 + 1] = 1;
        assert_eq!(meta(&view("loop.d64", &looped).1, "files"), "2");
        cuts("disk.d64", &d);
    }

    #[test]
    fn a_d81_reads_its_header_on_track_40() {
        let mut d = vec![0u8; 819200];
        let at = 39 * 40 * 256;
        d[at..at + 3].copy_from_slice(&[40, 3, b'D']);
        d[at + 4..at + 20].copy_from_slice(b"BIG\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0\xa0");
        d[at + 0x16..at + 0x1b].copy_from_slice(b"81\xa03D");
        d[at + 256 + 0x10] = 40;
        d[at + 512 + 0x10 + 6] = 30;
        let dir = at + 3 * 256;
        d[dir + 2] = 0x82;
        d[dir + 5..dir + 8].copy_from_slice(b"ONE");
        let (id, doc) = view("disk.d81", &d);
        assert_eq!(id, "cbm-disk");
        assert_eq!(doc.summary, "Commodore disk · 1581 · “BIG” · 1 file · 70 blocks free");
        assert_eq!(meta(&doc, "DOS type"), "3D");
    }

    #[test]
    fn a_t64_lists_its_files() {
        let mut t = b"C64 tape image file".to_vec();
        t.resize(64 + 64, 0);
        t[0x20..0x22].copy_from_slice(&0x0101u16.to_le_bytes());
        t[0x22] = 2;
        t[0x24] = 1;
        t[0x28..0x30].copy_from_slice(b"DEMOTAPE");
        t[64..68].copy_from_slice(&[1, 0x82, 0x01, 0x08]);
        t[68..70].copy_from_slice(&0x0811u16.to_le_bytes());
        t[72..76].copy_from_slice(&128u32.to_le_bytes());
        t[80..84].copy_from_slice(b"INTR");
        t.extend([0u8; 16]);
        let (id, doc) = view("a.t64", &t);
        assert_eq!(id, "t64");
        assert_eq!(doc.summary, "C64 tape archive · “DEMOTAPE” · 1 file");
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[0], ["INTR", "PRG", "$0801", "$0811", "16", ""]);
        cuts("a.t64", &t);
    }

    #[test]
    fn a_raw_tape_counts_its_pulses() {
        let mut t = b"C64-TAPE-RAW\x01\x00\x00\x00".to_vec();
        t.extend(6u32.to_le_bytes());
        // Two short pulses and one long one of 985248 cycles: a second.
        t.extend([0x30, 0x30, 0x00, 0xa0, 0x08, 0x0f]);
        let (id, doc) = view("a.tap", &t);
        assert_eq!(id, "tap");
        assert_eq!(meta(&doc, "pulses"), "3");
        assert_eq!(meta(&doc, "playing time"), "about 1.000 s");
        assert_eq!(meta(&doc, "data size"), "6 bytes said, 6 — matches");
        assert!(doc.summary.starts_with("Tape image · C64 raw pulses"));
        cuts("a.tap", &t);
    }

    #[test]
    fn a_cartridge_names_its_hardware_and_chips() {
        let mut c = b"C64 CARTRIDGE   ".to_vec();
        c.extend(0x40u32.to_be_bytes());
        c.extend([1, 0, 0, 5, 0, 1]);
        c.resize(0x20, 0);
        c.extend(b"SPACE GAME");
        c.resize(0x40, 0);
        for bank in 0..2u16 {
            c.extend(b"CHIP");
            c.extend(0x2010u32.to_be_bytes());
            c.extend([0, 0]);
            c.extend(bank.to_be_bytes());
            c.extend(0x8000u16.to_be_bytes());
            c.extend(0x2000u16.to_be_bytes());
            c.extend(vec![0u8; 0x2000]);
        }
        let (id, doc) = view("game.crt", &c);
        assert_eq!(id, "c64-crt");
        assert_eq!(doc.summary, "C64 cartridge · SPACE GAME · Ocean type 1 (type 5) · 16.0 KB");
        let Body::Sections { sections } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!((sections.len(), sections[1].name.as_str(), sections[1].size), (2, "ROM bank 1 at $8000", 0x2000));
        cuts("game.crt", &c);
    }

    #[test]
    fn a_g64_counts_its_tracks() {
        let mut g = b"GCR-1541\x00\x54".to_vec();
        g.extend(7928u16.to_le_bytes());
        g.extend([0u8; 84 * 8]);
        g[12..16].copy_from_slice(&0x2acu32.to_le_bytes());
        g[20..24].copy_from_slice(&0x2000u32.to_le_bytes());
        let (id, doc) = view("a.g64", &g);
        assert_eq!(id, "g64");
        assert_eq!(doc.summary, "C64 GCR disk · 2 tracks stored");
        assert_eq!(meta(&doc, "longest track"), "7928 bytes");
    }

    fn at(px: &[u8], x: usize, y: usize) -> [u8; 3] {
        let i = (y * 2 * 640 + x * 2) * 4;
        [px[i], px[i + 1], px[i + 2]]
    }

    /// One cell with all four multicolour sources, one below the first row.
    #[test]
    fn a_koala_picture_is_drawn_from_its_four_colour_sources() {
        let mut k = vec![0u8; 10003];
        k[1] = 0x60;
        k[2] = 0b00_01_10_11;
        k[8002] = 0x25; // red, green
        k[9002] = 0x07; // yellow
        k[10002] = 6; // blue background
        k[2 + 41 * 8 + 3] = 0b11_00_00_00; // cell (1,1), row 3
        k[9002 + 41] = 1;
        let (id, doc) = view("pic.koa", &k);
        assert_eq!(id, "koala");
        crate::game::probe::keep_png(&doc, "c64-koala");
        let (w, h, px) = pixels(&doc);
        assert_eq!((w, h), (640, 400));
        assert_eq!(at(&px, 0, 0), PALETTE[6]);
        assert_eq!(at(&px, 2, 0), PALETTE[2]);
        assert_eq!(at(&px, 5, 0), PALETTE[5]);
        assert_eq!(at(&px, 6, 0), PALETTE[7]);
        assert_eq!(at(&px, 9, 11), PALETTE[1]);
        assert_eq!(at(&px, 10, 11), PALETTE[6]);
        cuts("pic.koa", &k);
    }

    #[test]
    fn a_doodle_picture_is_drawn_in_hires() {
        let mut d = vec![0u8; 9218];
        d[1] = 0x5c;
        d[2] = 0x1e; // white on light blue
        d[1026] = 0b1000_0001;
        let (id, doc) = view("pic.dd", &d);
        assert_eq!(id, "doodle");
        crate::game::probe::keep_png(&doc, "c64-doodle");
        let (_, _, px) = pixels(&doc);
        assert_eq!(at(&px, 0, 0), PALETTE[1]);
        assert_eq!(at(&px, 1, 0), PALETTE[14]);
        assert_eq!(at(&px, 7, 0), PALETTE[1]);
        assert_eq!(at(&px, 8, 0), PALETTE[0]);
    }
}
