//! Sinclair machines: Spectrum tapes (TAP, TZX), snapshots (SNA, Z80,
//! SZX) with the screen drawn from their memory, screen dumps, and
//! ZX81 programs listed. The `.tap` other makers used (C64 raw pulses,
//! Oric, Jupiter Ace) is told apart here.

use super::super::{Src, ascii, get, le, picture, valid};
use super::{addr, c64, rows_or_none};
use crate::schema::{Body, Doc};
use crate::sig::Hit;
use crate::util;

/// A Spectrum display file: 6144 bytes of pixels, 768 of attributes.
const SCREEN: usize = 6912;

pub(super) fn magic(b: &[u8]) -> Option<Hit> {
    if b.starts_with(b"ZXTape!\x1a") {
        return Some(("tzx", "TZX tape header"));
    }
    if b.starts_with(b"ZXST") {
        return Some(("szx", "SZX snapshot header"));
    }
    if b.starts_with(b"C64-TAPE-RAW") {
        return Some(("tap", "C64 raw tape header"));
    }
    if b.starts_with(&[0x16, 0x16, 0x16]) && b.iter().find(|c| **c != 0x16) == Some(&0x24) {
        return Some(("tap", "Oric tape synchronisation bytes"));
    }
    // A screen dump has no header: its exact size, and attributes that
    // repeat as a drawn screen's do (noise would use most of the 256).
    if b.len() == SCREEN {
        let mut seen = [false; 256];
        b[6144..].iter().for_each(|a| seen[usize::from(*a)] = true);
        if seen.iter().filter(|s| **s).count() <= 64 {
            return Some(("zx-scr", "6912 bytes: a ZX Spectrum screen dump, by its size"));
        }
    }
    // A 48K snapshot: its exact size and header fields in their ranges.
    if b.len() == 49179 && b[19] & !4 == 0 && b[25] <= 2 && b[26] <= 7 && le(b, 23, 2)? >= 0x4000 {
        return Some(("sna", "49179 bytes and a sane register block: a ZX Spectrum 48K snapshot"));
    }
    if zx81_layout(b).is_some() {
        return Some(("zx81", "ZX81 system variables that fit the file"));
    }
    // A tape has no signature: one that opens with a header block whose
    // check holds, its blocks reaching the file's very end, is a tape
    // (`.tap` is G-code's name too).
    let opens = b.starts_with(&[0x13, 0, 0]) && b.get(3).is_some_and(|kind| *kind <= 3);
    if opens && tap_blocks(b).is_some_and(|t| t.whole && t.rows.len() >= 2 && t.rows[0][5] == "valid") {
        return Some(("tap", "ZX Spectrum tape blocks, the first header's checksum valid"));
    }
    if ace_blocks(b).is_some_and(|(rows, bad)| rows.len() >= 2 && bad == 0) {
        return Some(("tap", "Jupiter Ace tape blocks with valid checksums"));
    }
    None
}

/// The eight Spectrum colours, by their number.
const COLOURS: [&str; 8] = ["black", "blue", "red", "magenta", "green", "cyan", "yellow", "white"];

/// A display file drawn: 256×192, each 8×8 cell in its own ink and
/// paper, bright cells bright; a flashing cell is shown in its first
/// phase (ink on paper).
fn screen(mem: &[u8]) -> Option<Body> {
    let mem = get(mem, 0, SCREEN)?;
    let rgb = |c: u8, bright: bool| {
        let v = if bright { 0xff } else { 0xd7 };
        [if c & 2 != 0 { v } else { 0 }, if c & 4 != 0 { v } else { 0 }, if c & 1 != 0 { v } else { 0 }, 0xff]
    };
    let mut px = Vec::with_capacity(256 * 192 * 4);
    for y in 0..192usize {
        for x in 0..256usize {
            let bits = mem[(y & 0xc0) << 5 | (y & 7) << 8 | (y & 0x38) << 2 | x >> 3];
            let a = mem[6144 + (y / 8) * 32 + x / 8];
            let on = bits & (0x80 >> (x & 7)) != 0;
            px.extend(rgb(if on { a & 7 } else { a >> 3 & 7 }, a & 0x40 != 0));
        }
    }
    picture(256, 192, &px, 2)
}

/// A snapshot's Z80 state as meta: `pairs` are the 16-bit registers by
/// name, in the order to read them.
fn cpu(doc: Doc, pc: Option<u64>, sp: u64, pairs: &[(&str, u64)], bytes: (u8, u8), iff: bool, im: u8) -> Doc {
    let doc = match pc {
        Some(pc) => doc.meta("PC", addr(pc)),
        None => doc,
    };
    let regs = pairs.iter().map(|(n, v)| format!("{n} {v:04X}")).collect::<Vec<_>>().join(" · ");
    doc.meta("SP", addr(sp))
        .meta("registers", format!("{regs} · I {:02X} · R {:02X}", bytes.0, bytes.1))
        .meta("interrupts", format!("{}, mode {im}", if iff { "enabled" } else { "disabled" }))
}

fn border(doc: Doc, c: u8) -> Doc {
    doc.meta("border", COLOURS[usize::from(c & 7)])
}

/// `doc` with the screen drawn from `mem` (the display file's bytes),
/// or a note that the snapshot holds none.
fn with_screen(doc: Doc, mem: Option<&[u8]>) -> Doc {
    match mem.and_then(screen) {
        Some(body) => doc.meta("screen", "256×192, drawn from the snapshot's memory").body(body),
        None => doc.note("the snapshot's screen memory is missing or cut short").body(Body::None),
    }
}

/// A `.scr`: the display file alone.
pub(super) fn scr(src: &Src) -> Doc {
    let doc = src.doc("zx-scr");
    match screen(&src.head) {
        Some(body) if src.size == SCREEN as u64 => doc.summary("ZX Spectrum screen · 256×192").body(body),
        _ => src.bytes_view(doc.note("a Spectrum screen dump is exactly 6912 bytes")),
    }
}

/// A `.sna`: 27 bytes of registers, then the RAM from 0x4000 (48K), or
/// the 128K layout with its paged banks after.
pub(super) fn sna(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("sna"));
    let w = |at| le(b, at, 2).unwrap_or(0);
    if b.len() < 27 || !matches!(src.size, 49179 | 131103 | 147487) {
        return src
            .bytes_view(doc.note("not a Spectrum snapshot's size (49179 bytes for 48K, 131103 or 147487 for 128K)"));
    }
    let big = src.size != 49179;
    let model = if big { "ZX Spectrum 128K" } else { "ZX Spectrum 48K" };
    let sp = w(23);
    // 48K: the program counter was pushed on the stack; 128K stores it.
    let pc = if big { le(b, 49179, 2) } else { sp.checked_sub(0x4000).and_then(|at| le(b, 27 + at as usize, 2)) };
    let mut doc = doc.summary(format!("Snapshot · {model}")).meta("machine", model);
    doc = cpu(
        doc,
        pc,
        sp,
        &[
            ("AF", w(21)),
            ("BC", w(13)),
            ("DE", w(11)),
            ("HL", w(9)),
            ("IX", w(17)),
            ("IY", w(15)),
            ("AF'", w(7)),
            ("BC'", w(5)),
            ("DE'", w(3)),
            ("HL'", w(1)),
        ],
        (b[0], b[20]),
        b[19] & 4 != 0,
        b[25],
    );
    doc = border(doc, b[26]);
    let mut at = 27;
    if big {
        let port = b.get(49181).copied().unwrap_or(0);
        let paged = port & 7;
        doc = doc.meta("paged RAM bank", paged.to_string());
        if b.get(49182).is_some_and(|t| *t != 0) {
            doc = doc.meta("TR-DOS ROM", "paged in");
        }
        // The shadow screen is bank 7: the third block when it is the
        // paged one, else among the banks that follow in number order.
        if port & 8 != 0 {
            doc = doc.meta("shown screen", "bank 7 (shadow)");
            at = if paged == 7 {
                27 + 32768
            } else {
                let rest = [0u8, 1, 3, 4, 6, 7].into_iter().filter(|n| *n != paged);
                49183 + 16384 * rest.take_while(|n| *n != 7).count()
            };
        }
    }
    with_screen(doc, b.get(at..))
}

/// The `ED ED n v` run-length packing of a `.z80` block, unpacked to at
/// most `want` bytes.
fn z80_unpack(s: &[u8], want: usize) -> Vec<u8> {
    let (mut out, mut i) = (Vec::with_capacity(want), 0);
    while i < s.len() && out.len() < want {
        if s[i] == 0xed && s.get(i + 1) == Some(&0xed) && i + 3 < s.len() {
            let n = usize::from(s[i + 2]).min(want - out.len());
            out.resize(out.len() + n, s[i + 3]);
            i += 4;
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    out
}

/// The machine a `.z80` of `version` (2 or 3) names by its hardware byte.
fn z80_machine(version: u8, hw: u8) -> (String, bool) {
    let name = match (version, hw) {
        (_, 0) => "ZX Spectrum 48K",
        (_, 1) => "ZX Spectrum 48K + Interface 1",
        (_, 2) => "ZX Spectrum 48K + SamRam",
        (2, 3) => "ZX Spectrum 128K",
        (2, 4) => "ZX Spectrum 128K + Interface 1",
        (3, 3) => "ZX Spectrum 48K + MGT",
        (3, 4) => "ZX Spectrum 128K",
        (3, 5) => "ZX Spectrum 128K + Interface 1",
        (3, 6) => "ZX Spectrum 128K + MGT",
        (_, 7 | 8) => "ZX Spectrum +3",
        (_, 9) => "Pentagon 128K",
        (_, 10) => "Scorpion 256K",
        (_, 11) => "Didaktik-Kompakt",
        (_, 12) => "ZX Spectrum +2",
        (_, 13) => "ZX Spectrum +2A",
        (_, 14) => "Timex TC2048",
        (_, 15) => "Timex TC2068",
        (_, 128) => "Timex TS2068",
        _ => return (format!("hardware {hw}"), false),
    };
    let small = hw <= 2 || (version == 3 && hw == 3) || matches!(hw, 14 | 15 | 128);
    (name.to_string(), !small)
}

/// A `.z80`: version 1 is 30 bytes of registers and 48K of RAM;
/// versions 2 and 3 add a longer header and the RAM page by page.
pub(super) fn z80(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("z80"));
    if b.len() < 30 {
        return src.bytes_view(doc.note("shorter than a Z80 snapshot's 30-byte header"));
    }
    let w = |at| le(b, at, 2).unwrap_or(0);
    let flags = if b[12] == 255 { 1 } else { b[12] };
    let extra = if w(6) == 0 { w(30) as usize } else { 0 };
    let (version, machine, big, pc, mem);
    if extra == 0 {
        (version, machine, big, pc) = (1, "ZX Spectrum 48K".to_string(), false, w(6));
        let ram = &b[30..];
        mem = Some(if flags & 0x20 != 0 { z80_unpack(ram, 49152) } else { ram[..ram.len().min(49152)].to_vec() });
    } else {
        version = if extra == 23 { 2 } else { 3 };
        let hw = b.get(34).copied().unwrap_or(0);
        (machine, big) = z80_machine(version, hw);
        pc = w(32);
        // The shown screen: page 8 (0x4000 on a 48K, bank 5 on a 128K),
        // or page 10 (bank 7) when a 128K shows its shadow screen.
        let want = if big && b.get(35).is_some_and(|p| p & 8 != 0) { 10 } else { 8 };
        let (mut at, mut found) = (32 + extra, None);
        while let (Some(len), Some(page)) = (le(b, at, 2), b.get(at + 2)) {
            let (len, packed) = if len == 0xffff { (16384, false) } else { (len as usize, true) };
            let data = &b[(at + 3).min(b.len())..(at + 3 + len).min(b.len())];
            if *page == want {
                found = Some(if packed { z80_unpack(data, 16384) } else { data.to_vec() });
                break;
            }
            at += 3 + len;
        }
        mem = found;
    }
    let mut doc = doc
        .summary(format!("Z80 snapshot · {machine} · version {version}"))
        .meta("machine", machine)
        .meta("snapshot version", version.to_string());
    doc = cpu(
        doc,
        Some(pc),
        w(8),
        &[
            ("AF", u64::from(b[0]) << 8 | u64::from(b[1])),
            ("BC", w(2)),
            ("DE", w(13)),
            ("HL", w(4)),
            ("IX", w(25)),
            ("IY", w(23)),
            ("AF'", u64::from(b[21]) << 8 | u64::from(b[22])),
            ("BC'", w(15)),
            ("DE'", w(17)),
            ("HL'", w(19)),
        ],
        (b[10], b[11] & 0x7f | (flags & 1) << 7),
        b[27] != 0,
        b[29] & 3,
    );
    doc = border(doc, flags >> 1);
    if big && let Some(port) = b.get(35) {
        doc = doc.meta("paged RAM bank", (port & 7).to_string());
    }
    with_screen(doc, mem.as_deref())
}

/// An `.szx`: a header, then tagged blocks; the registers, the border
/// and the RAM pages (zlib-packed) are read.
pub(super) fn szx(src: &Src) -> Doc {
    const MACHINES: [&str; 17] = [
        "ZX Spectrum 16K",
        "ZX Spectrum 48K",
        "ZX Spectrum 128K",
        "ZX Spectrum +2",
        "ZX Spectrum +2A",
        "ZX Spectrum +3",
        "ZX Spectrum +3e",
        "Pentagon 128",
        "Timex TC2048",
        "Timex TC2068",
        "Scorpion ZS-256",
        "ZX Spectrum SE",
        "Timex TS2068",
        "Pentagon 512",
        "Pentagon 1024",
        "ZX Spectrum 48K (NTSC)",
        "ZX Spectrum 128Ke",
    ];
    let (b, doc) = (&src.head[..], src.doc("szx"));
    let Some(h) = get(b, 0, 8).filter(|h| h.starts_with(b"ZXST")) else {
        return src.bytes_view(doc.note("no SZX header"));
    };
    let machine = MACHINES.get(usize::from(h[6])).map_or(format!("machine {}", h[6]), |m| m.to_string());
    let mut doc = doc
        .summary(format!("SZX snapshot · {machine}"))
        .meta("machine", machine)
        .meta("snapshot version", format!("{}.{}", h[4], h[5]));
    let (mut at, mut blocks, mut port, mut pages) = (8, Vec::new(), 0u8, Vec::new());
    while let (Some(id), Some(len)) = (get(b, at, 4), le(b, at + 4, 4)) {
        let data = &b[(at + 8).min(b.len())..(at + 8).saturating_add(len as usize).min(b.len())];
        blocks.push(ascii(id));
        let w = |at| le(data, at, 2).unwrap_or(0);
        match id {
            b"Z80R" if data.len() >= 29 => {
                doc = cpu(
                    doc,
                    Some(w(22)),
                    w(20),
                    &[
                        ("AF", w(0)),
                        ("BC", w(2)),
                        ("DE", w(4)),
                        ("HL", w(6)),
                        ("IX", w(16)),
                        ("IY", w(18)),
                        ("AF'", w(8)),
                        ("BC'", w(10)),
                        ("DE'", w(12)),
                        ("HL'", w(14)),
                    ],
                    (data[24], data[25]),
                    data[26] != 0,
                    data[28],
                );
            }
            b"SPCR" if data.len() >= 2 => {
                doc = border(doc, data[0]);
                port = data[1];
            }
            b"CRTR" if data.len() >= 36 => {
                doc = doc.meta("written by", format!("{} {}.{}", ascii(&data[..32]), w(32), w(34)));
            }
            b"RAMP" if data.len() >= 3 => pages.push((data[2], w(0) & 1 != 0, at + 11, data.len() - 3)),
            _ => {}
        }
        at = at.saturating_add(8).saturating_add(len as usize);
    }
    doc = doc.meta("blocks", blocks.len().to_string()).meta("block kinds", {
        blocks.dedup();
        blocks.truncate(40);
        blocks.join(" ")
    });
    let want = if port & 8 != 0 { 7 } else { 5 };
    let mem = pages.iter().find(|p| p.0 == want).and_then(|&(_, packed, at, len)| {
        let data = get(b, at, len)?;
        if packed {
            use std::io::Read as _;
            let mut out = Vec::new();
            flate2::read::ZlibDecoder::new(data).take(16384).read_to_end(&mut out).ok()?;
            Some(out)
        } else {
            Some(data.to_vec())
        }
    });
    with_screen(doc, mem.as_deref())
}

/// A Spectrum TAP walked: one row per block, and how the walk went.
struct Tap {
    rows: Vec<Vec<String>>,
    names: Vec<String>,
    headers: usize,
    bad: usize,
    /// The blocks end exactly where the file does.
    whole: bool,
}

/// What a standard header block (flag 0, 17 bytes) says: kind, name, detail.
fn zx_header(h: &[u8]) -> (String, String, String) {
    let (len, p1, p2) = (le(h, 11, 2).unwrap_or(0), le(h, 13, 2).unwrap_or(0), le(h, 15, 2).unwrap_or(0));
    let kind = ["Program", "Number array", "Character array", "Bytes"].get(usize::from(h[0]));
    let detail = match h[0] {
        0 if p1 < 32768 => format!("{len} bytes, runs from line {p1}"),
        0 => format!("{len} bytes, {p2} of program"),
        3 if (p1, len) == (16384, 6912) => "a screen (16384, 6912)".to_string(),
        3 => format!("{len} bytes for address {p1}"),
        _ => format!("{len} bytes"),
    };
    (
        kind.map_or(format!("header type {}", h[0]), |k| format!("header: {k}")),
        ascii(&h[1..11]).replace('.', " ").trim().to_string(),
        detail,
    )
}

/// The blocks of a Spectrum TAP (length word, flag, data, XOR check),
/// or `None` when the first block is none.
fn tap_blocks(b: &[u8]) -> Option<Tap> {
    let mut t = Tap { rows: Vec::new(), names: Vec::new(), headers: 0, bad: 0, whole: false };
    let mut at = 0;
    while let Some(len) = le(b, at, 2).map(|l| l as usize) {
        let Some(block) = get(b, at + 2, len).filter(|_| len >= 2) else {
            if t.rows.is_empty() {
                return None;
            }
            t.rows.push(vec![(t.rows.len() + 1).to_string(), "cut short".into(), String::new(), len.to_string()]);
            return Some(t);
        };
        let ok = block.iter().fold(0, |x, c| x ^ c) == 0;
        t.bad += usize::from(!ok);
        let (kind, name, detail) = if block[0] == 0 && len == 19 {
            t.headers += 1;
            let h = zx_header(&block[1..18]);
            t.names.push(h.1.clone());
            h
        } else {
            (if block[0] == 0xff { "data".to_string() } else { format!("data (flag {})", block[0]) }, String::new(), {
                String::new()
            })
        };
        t.rows.push(vec![
            (t.rows.len() + 1).to_string(),
            kind,
            name,
            (len - 2).to_string(),
            detail,
            valid(ok).to_string(),
        ]);
        at += 2 + len;
    }
    t.whole = at == b.len();
    (!t.rows.is_empty()).then_some(t)
}

/// A Jupiter Ace tape: the same length-word blocks without a flag byte;
/// a 25-byte header (kind, name, length, address) and its check.
fn ace_blocks(b: &[u8]) -> Option<(Vec<Vec<String>>, usize)> {
    let first = get(b, 2, 26).filter(|h| le(b, 0, 2) == Some(26) && matches!(h[0], 0 | 0x20))?;
    if first.iter().fold(0, |x, c| x ^ c) != 0 {
        return None;
    }
    let (mut rows, mut at, mut bad) = (Vec::new(), 0, 0);
    while let Some(block) = le(b, at, 2).and_then(|len| get(b, at + 2, len as usize)).filter(|k| !k.is_empty()) {
        let ok = block.iter().fold(0, |x, c| x ^ c) == 0;
        bad += usize::from(!ok);
        let (kind, name, detail) = if block.len() == 26 {
            let kind = if block[0] == 0 { "header: dictionary" } else { "header: bytes" };
            let (len, at) = (le(block, 11, 2).unwrap_or(0), le(block, 13, 2).unwrap_or(0));
            (kind, ascii(&block[1..11]), format!("{len} bytes for address {at}"))
        } else {
            ("data", String::new(), String::new())
        };
        rows.push(vec![
            (rows.len() + 1).to_string(),
            kind.into(),
            name,
            (block.len() - 1).to_string(),
            detail,
            valid(ok).into(),
        ]);
        at += 2 + block.len();
    }
    Some((rows, bad))
}

const TAP_COLUMNS: [&str; 6] = ["#", "block", "name", "bytes", "says", "checksum"];

fn checks(doc: Doc, blocks: usize, bad: usize) -> Doc {
    doc.meta("blocks", blocks.to_string())
        .meta("checksums", if bad == 0 { "all valid".to_string() } else { format!("{bad} of {blocks} invalid") })
}

/// A `.tap`: whose tape it is by its content, then its blocks.
pub(super) fn tape(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("tap"));
    if b.starts_with(b"C64-TAPE-RAW") {
        return c64::raw_tape(b, doc);
    }
    if b.starts_with(&[0x16, 0x16]) {
        return oric(b, doc);
    }
    if let Some((rows, bad)) = ace_blocks(b) {
        let doc = doc.summary(format!("Tape image · Jupiter Ace · {}", util::counted(rows.len(), "block", "blocks")));
        return checks(doc.meta("system", "Jupiter Ace"), rows.len(), bad).body(rows_or_none(&TAP_COLUMNS, rows));
    }
    let Some(t) = tap_blocks(b) else {
        return src.bytes_view(doc.note("no tape blocks this reader knows (ZX Spectrum, C64 raw, Oric, Jupiter Ace)"));
    };
    let mut doc = doc
        .summary(format!("Tape image · ZX Spectrum · {}", util::counted(t.rows.len(), "block", "blocks")))
        .meta("system", "ZX Spectrum");
    doc = checks(doc, t.rows.len(), t.bad);
    if !t.names.is_empty() {
        doc = doc.meta("files", t.names.join(", "));
    }
    if !t.whole {
        doc = doc.note("the last block is cut short or bytes follow the last block");
    }
    doc.body(rows_or_none(&TAP_COLUMNS, t.rows))
}

/// An Oric tape: synchronisation bytes, then one program's header.
fn oric(b: &[u8], doc: Doc) -> Doc {
    let start = b.iter().position(|c| *c != 0x16).unwrap_or(b.len());
    let Some(h) = get(b, start + 1, 9).filter(|_| b.get(start) == Some(&0x24)) else {
        return doc
            .summary("Tape image · Oric")
            .meta("system", "Oric")
            .note("the tape ends inside its header")
            .body(Body::None);
    };
    let kind = if h[2] & 0x80 != 0 { "machine code" } else { "BASIC program" };
    let (end, begin) = (u64::from(h[4]) << 8 | u64::from(h[5]), u64::from(h[6]) << 8 | u64::from(h[7]));
    let name = ascii(b.get(start + 10..).unwrap_or_default().split(|c| *c == 0).next().unwrap_or_default());
    let doc = doc
        .meta("system", "Oric")
        .meta("program", if name.is_empty() { "(unnamed)" } else { &name })
        .meta("kind", kind)
        .meta("runs when loaded", if h[3] != 0 { "yes" } else { "no" })
        .meta("loads at", format!("{} to {}", addr(begin), addr(end)))
        .meta("length", util::size(end.saturating_sub(begin) + 1));
    doc.summary(format!(
        "Tape image · Oric · {kind}{}",
        if name.is_empty() { String::new() } else { format!(" · {name}") }
    ))
    .body(Body::None)
}

/// A TZX (or Amstrad CDT) tape: its blocks by kind, the archive info
/// it carries, and what each standard block's header says.
pub(super) fn tzx(src: &Src) -> Doc {
    const INFO: [&str; 9] =
        ["title", "publisher", "author", "year", "language", "type", "price", "protection", "origin"];
    let (b, doc) = (&src.head[..], src.doc("tzx"));
    if !b.starts_with(b"ZXTape!\x1a") || b.len() < 10 {
        return src.bytes_view(doc.note("no TZX header"));
    }
    let mut doc = doc.meta("TZX version", format!("{}.{:02}", b[8], b[9]));
    let (mut at, mut rows, mut title) = (10, Vec::new(), String::new());
    while let Some(&id) = b.get(at) {
        let p = at + 1;
        let n = |o, len| le(b, p + o, len).map(|v| v as usize);
        // The block's kind, its whole body length, and where its data
        // (if it carries any) starts.
        let known: Option<(&str, usize, Option<usize>)> = (|| {
            Some(match id {
                0x10 => ("standard speed data", 4 + n(2, 2)?, Some(4)),
                0x11 => ("turbo speed data", 0x12 + n(0x0f, 3)?, Some(0x12)),
                0x12 => ("pure tone", 4, None),
                0x13 => ("pulse sequence", 1 + 2 * n(0, 1)?, None),
                0x14 => ("pure data", 0x0a + n(7, 3)?, Some(0x0a)),
                0x15 => ("direct recording", 8 + n(5, 3)?, None),
                0x18 => ("CSW recording", 4 + n(0, 4)?, None),
                0x19 => ("generalized data", 4 + n(0, 4)?, None),
                0x20 if n(0, 2)? == 0 => ("stop the tape", 2, None),
                0x20 => ("pause", 2, None),
                0x21 => ("group start", 1 + n(0, 1)?, None),
                0x22 => ("group end", 0, None),
                0x23 => ("jump", 2, None),
                0x24 => ("loop start", 2, None),
                0x25 => ("loop end", 0, None),
                0x26 => ("call sequence", 2 + 2 * n(0, 2)?, None),
                0x27 => ("return", 0, None),
                0x28 => ("select", 2 + n(0, 2)?, None),
                0x2a => ("stop the tape if 48K", 4, None),
                0x2b => ("set signal level", 5, None),
                0x30 => ("text description", 1 + n(0, 1)?, None),
                0x31 => ("message", 2 + n(1, 1)?, None),
                0x32 => ("archive info", 2 + n(0, 2)?, None),
                0x33 => ("hardware type", 1 + 3 * n(0, 1)?, None),
                0x35 => ("custom info", 0x14 + n(0x10, 4)?, None),
                0x5a => ("glue", 9, None),
                _ => ("unknown", 4 + n(0, 4)?, None),
            })
        })();
        let Some((kind, len, data)) = known.filter(|k| p + k.1 <= b.len()) else {
            doc = doc.note(format!("block {} (id 0x{id:02X}) is cut short", rows.len() + 1));
            break;
        };
        let body = &b[p..p + len];
        let mut says = String::new();
        match id {
            0x10 | 0x11 | 0x14 => {
                let d = &body[data.unwrap_or(0)..];
                says = match d {
                    [0, h @ ..] if d.len() == 19 => {
                        let (k, name, detail) = zx_header(&h[..17]);
                        format!("{k} “{name}”, {detail}")
                    }
                    _ => String::new(),
                };
                if id == 0x10 && !d.is_empty() {
                    let ok = d.iter().fold(0, |x, c| x ^ c) == 0;
                    says = format!("{says}{}checksum {}", if says.is_empty() { "" } else { " · " }, valid(ok));
                }
            }
            0x20 => says = format!("{} ms", n(0, 2).unwrap_or(0)),
            0x12 => says = format!("{} pulses of {} T-states", n(2, 2).unwrap_or(0), n(0, 2).unwrap_or(0)),
            0x21 | 0x30 => says = ascii(&body[1..]),
            0x31 => says = ascii(&body[2..]),
            0x32 => {
                let (mut q, count) = (3, usize::from(*body.get(2).unwrap_or(&0)));
                for _ in 0..count {
                    let (Some(&k), Some(&l)) = (body.get(q), body.get(q + 1)) else { break };
                    let Some(text) = get(body, q + 2, usize::from(l)) else { break };
                    let text = String::from_utf8_lossy(text).replace(['\r', '\n'], " ").trim().to_string();
                    let key = INFO.get(usize::from(k)).copied().unwrap_or("comment");
                    if k == 0 {
                        title = text.clone();
                    }
                    doc = doc.meta(key, text);
                    q += 2 + usize::from(l);
                }
            }
            _ => {}
        }
        let size = data.map_or(String::new(), |d| (len - d).to_string());
        rows.push(vec![(rows.len() + 1).to_string(), format!("0x{id:02X} {kind}"), size, says]);
        at = p + len;
    }
    let count = util::counted(rows.len(), "block", "blocks");
    let summary =
        if title.is_empty() { format!("TZX tape · {count}") } else { format!("TZX tape · {title} · {count}") };
    doc.summary(summary)
        .meta("blocks", rows.len().to_string())
        .body(rows_or_none(&["#", "block", "data bytes", "says"], rows))
}

/// A ZX81 `.p` is the machine's memory from 0x4009: system variables
/// whose pointers are in order and whose end is the file's. Where the
/// display file starts, as an offset.
fn zx81_layout(b: &[u8]) -> Option<usize> {
    let (d_file, vars, e_line) = (le(b, 3, 2)?, le(b, 7, 2)?, le(b, 11, 2)?);
    let ok = b[0] == 0
        && b.len() < 0x10000
        && 0x407d <= d_file
        && d_file <= vars
        && vars < e_line
        && e_line - 0x4009 == b.len() as u64
        && b.get(d_file as usize - 0x4009) == Some(&0x76);
    ok.then(|| d_file as usize - 0x4009)
}

/// The ZX81's keywords, from code 0xC0.
const ZX81_WORDS: [&str; 64] = [
    "\"\"", "AT", "TAB", "?", "CODE", "VAL", "LEN", "SIN", "COS", "TAN", "ASN", "ACS", "ATN", "LN", "EXP", "INT",
    "SQR", "SGN", "ABS", "PEEK", "USR", "STR$", "CHR$", "NOT", "**", "OR", "AND", "<=", ">=", "<>", "THEN", "TO",
    "STEP", "LPRINT", "LLIST", "STOP", "SLOW", "FAST", "NEW", "SCROLL", "CONT", "DIM", "REM", "FOR", "GOTO", "GOSUB",
    "INPUT", "LOAD", "LIST", "LET", "PAUSE", "NEXT", "POKE", "PRINT", "PLOT", "RUN", "SAVE", "RAND", "IF", "CLS",
    "UNPLOT", "CLEAR", "RETURN", "COPY",
];

/// One ZX81 character code as text: its own character set, not ASCII.
/// Inverse-video letters read as lower case, inverse digits and signs
/// as themselves; block graphics as the nearest block element.
fn zx81_char(c: u8, out: &mut String) {
    const SET: &str = " ▘▝▀▖▌▞▛▒▒▒\"£$:?()><=+-*/;,.0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const INVERSE: &str = "█▟▙▄▜▐▚▗▒▒▒";
    match c {
        0x00..=0x3f => out.push(SET.chars().nth(usize::from(c)).unwrap_or('?')),
        0x40 => out.push_str("RND"),
        0x41 => out.push_str("INKEY$"),
        0x42 => out.push_str("PI"),
        0x80..=0x8a => out.push(INVERSE.chars().nth(usize::from(c - 0x80)).unwrap_or('?')),
        0x8b..=0xbf => {
            let ch = SET.chars().nth(usize::from(c - 0x80)).unwrap_or('?');
            out.push(ch.to_ascii_lowercase());
        }
        0xc0 => out.push_str("\"\""),
        0xc1..=0xff => {
            let word = ZX81_WORDS[usize::from(c - 0xc0)];
            // Words that join two operands keep a space before them.
            if matches!(c, 0xd9 | 0xda | 0xde..=0xe0) && !out.ends_with(' ') {
                out.push(' ');
            }
            out.push_str(word);
            if word.len() > 2 || matches!(c, 0xc1 | 0xd9 | 0xdf | 0xfa | 0xcd) {
                out.push(' ');
            }
        }
        _ => out.push('?'),
    }
}

/// A ZX81 program: its BASIC listed in the machine's own words.
pub(super) fn zx81(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("zx81"));
    let Some(end) = zx81_layout(b) else {
        return src.bytes_view(doc.note("the ZX81 system variables do not fit this file"));
    };
    let (mut at, mut text, mut lines) = (0x74, String::new(), 0);
    while at + 4 <= end {
        let (no, len) = (super::super::be(b, at, 2).unwrap_or(0), le(b, at + 2, 2).unwrap_or(0) as usize);
        let Some(body) = get(b, at + 4, len).filter(|_| no < 10000 && at + 4 + len <= end) else { break };
        text.push_str(&format!("{no:4} "));
        let mut i = 0;
        while i < body.len() && body[i] != 0x76 {
            // A number's five hidden bytes follow its marker.
            if body[i] == 0x7e {
                i += 6;
                continue;
            }
            zx81_char(body[i], &mut text);
            i += 1;
        }
        text.truncate(text.trim_end().len());
        text.push('\n');
        lines += 1;
        at += 4 + len;
    }
    let doc = doc
        .summary(format!("ZX81 program · {}", util::counted(lines, "line", "lines")))
        .meta("program lines", lines.to_string())
        .meta("program", util::size((at - 0x74) as u64))
        .meta("variables", util::size((b.len() - (le(b, 7, 2).unwrap_or(0) as usize - 0x4009).min(b.len())) as u64));
    if lines == 0 {
        return doc.body(Body::None);
    }
    doc.body(Body::Text { text, lang: None, mono: true, lines })
}

#[cfg(test)]
mod tests {
    use super::super::tests::cuts;
    use super::*;
    use crate::game::probe::{meta, pixels, view};

    /// A display file with a cell of each kind: pixels set in the top
    /// left 8×8 (ink blue on yellow paper), a bright cell, a low row.
    pub fn display() -> Vec<u8> {
        let mut s = vec![0u8; SCREEN];
        s[6144..].fill(0x38); // black ink on white paper
        s[0] = 0xf0; // row 0: left half of cell 0 is ink
        s[6144] = 0x31; // blue ink, yellow paper
        s[0x0100] = 0xff; // row 1 of cell 0, all ink
        s[6145] = 0x78; // cell 1: bright white paper
        s[0x1000] = 0x80; // y = 128: third of the screen, row 0
        s[6144 + 16 * 32] = 0x02 | 0x80; // red ink on black, flashing
        s
    }

    fn at(px: &[u8], x: usize, y: usize) -> [u8; 3] {
        let i = (y * 2 * 512 + x * 2) * 4;
        [px[i], px[i + 1], px[i + 2]]
    }

    fn drawn_right(doc: &Doc) {
        let (w, h, px) = pixels(doc);
        crate::game::probe::keep_png(doc, "zx-screen");
        assert_eq!((w, h), (512, 384));
        assert_eq!(at(&px, 0, 0), [0, 0, 0xd7], "ink: blue");
        assert_eq!(at(&px, 4, 0), [0xd7, 0xd7, 0], "paper: yellow");
        assert_eq!(at(&px, 7, 1), [0, 0, 0xd7], "the second pixel row");
        assert_eq!(at(&px, 8, 0), [0xff, 0xff, 0xff], "bright white");
        assert_eq!(at(&px, 16, 0), [0xd7, 0xd7, 0xd7], "white");
        assert_eq!(at(&px, 0, 128), [0xd7, 0, 0], "red ink, low third");
        assert_eq!(at(&px, 1, 128), [0, 0, 0]);
    }

    #[test]
    fn a_screen_dump_is_drawn() {
        let (id, doc) = view("title.scr", &display());
        assert_eq!(id, "zx-scr");
        drawn_right(&doc);
        // The same size of noise is no screen.
        let noise: Vec<u8> = (0..SCREEN as u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        assert!(magic(&noise).is_none());
    }

    #[test]
    fn a_48k_sna_shows_its_registers_and_screen() {
        let mut s = vec![0u8; 49179];
        s[27..27 + SCREEN].copy_from_slice(&display());
        s[23..25].copy_from_slice(&0xff00u16.to_le_bytes());
        s[27 + 0xff00 - 0x4000..][..2].copy_from_slice(&0x8123u16.to_le_bytes());
        s[25] = 1;
        s[26] = 5;
        s[19] = 4;
        let (id, doc) = view("game.sna", &s);
        assert_eq!(id, "sna");
        assert_eq!(doc.summary, "Snapshot · ZX Spectrum 48K");
        assert_eq!((meta(&doc, "PC"), meta(&doc, "SP")), ("$8123".into(), "$FF00".into()));
        assert_eq!(meta(&doc, "interrupts"), "enabled, mode 1");
        assert_eq!(meta(&doc, "border"), "cyan");
        drawn_right(&doc);
        assert_eq!(crate::detect::detect_bytes(&s, None).format.id, "sna");
        cuts("game.sna", &s);
    }

    /// A 128K snapshot that shows its shadow screen: bank 7 is found
    /// among the banks after the header's three.
    #[test]
    fn a_128k_sna_draws_the_shown_screen() {
        let mut s = vec![0u8; 131103];
        s[49181] = 8; // bank 0 paged, shadow screen shown
        // Banks after: 1, 3, 4, 6, 7.
        s[49183 + 4 * 16384..][..SCREEN].copy_from_slice(&display());
        let (_, doc) = view("game.sna", &s);
        assert_eq!(meta(&doc, "machine"), "ZX Spectrum 128K");
        assert_eq!(meta(&doc, "shown screen"), "bank 7 (shadow)");
        drawn_right(&doc);
    }

    /// The `ED ED` packing of one page, as a `.z80` writer does it.
    fn pack(d: &[u8]) -> Vec<u8> {
        let (mut out, mut i) = (Vec::new(), 0);
        while i < d.len() {
            let n = d[i..].iter().take(255).take_while(|c| **c == d[i]).count();
            if n >= 5 || d[i] == 0xed {
                out.extend([0xed, 0xed, n as u8, d[i]]);
            } else {
                out.extend(&d[i..i + n]);
            }
            i += n;
        }
        out
    }

    #[test]
    fn a_z80_of_each_version_unpacks_its_screen() {
        let mut ram = vec![0u8; 49152];
        ram[..SCREEN].copy_from_slice(&display());
        // Version 1, compressed.
        let mut v1 = vec![0u8; 30];
        v1[6..8].copy_from_slice(&0x6000u16.to_le_bytes());
        v1[12] = 0x20 | 3 << 1;
        v1.extend(pack(&ram));
        v1.extend([0, 0xed, 0xed, 0]);
        let (id, doc) = view("a.z80", &v1);
        assert_eq!(id, "z80");
        assert_eq!(doc.summary, "Z80 snapshot · ZX Spectrum 48K · version 1");
        assert_eq!((meta(&doc, "PC"), meta(&doc, "border")), ("$6000".into(), "magenta".into()));
        drawn_right(&doc);
        // Version 3, a 128K: page 8 is bank 5, after another page.
        let mut v3 = vec![0u8; 30 + 2 + 54];
        v3[30] = 54;
        v3[32..34].copy_from_slice(&0x7000u16.to_le_bytes());
        v3[34] = 4;
        for (page, data) in [(3u8, vec![1u8; 16384]), (8, ram[..16384].to_vec())] {
            let p = pack(&data);
            v3.extend((p.len() as u16).to_le_bytes());
            v3.push(page);
            v3.extend(p);
        }
        let (_, doc) = view("b.z80", &v3);
        assert_eq!(doc.summary, "Z80 snapshot · ZX Spectrum 128K · version 3");
        assert_eq!(meta(&doc, "PC"), "$7000");
        drawn_right(&doc);
        cuts("b.z80", &v3);
        cuts("a.z80", &v1);
    }

    #[test]
    fn an_szx_reads_its_blocks_and_draws_page_five() {
        use std::io::Write as _;
        let mut s = b"ZXST\x01\x04\x02\x00".to_vec();
        let mut block = |id: &[u8], data: &[u8]| {
            s.extend(id);
            s.extend((data.len() as u32).to_le_bytes());
            s.extend(data);
        };
        let mut regs = vec![0u8; 37];
        regs[22..24].copy_from_slice(&0x9abcu16.to_le_bytes());
        regs[28] = 2;
        block(b"Z80R", &regs);
        block(b"SPCR", &[6, 0, 0, 0, 0, 0, 0, 0]);
        let mut page = display();
        page.resize(16384, 0);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&page).unwrap();
        let mut ramp = vec![1, 0, 5];
        ramp.extend(z.finish().unwrap());
        block(b"RAMP", &ramp);
        let (id, doc) = view("a.szx", &s);
        assert_eq!(id, "szx");
        assert_eq!(doc.summary, "SZX snapshot · ZX Spectrum 128K");
        assert_eq!((meta(&doc, "PC"), meta(&doc, "border")), ("$9ABC".into(), "yellow".into()));
        assert_eq!(meta(&doc, "interrupts"), "disabled, mode 2");
        drawn_right(&doc);
        cuts("a.szx", &s);
    }

    /// A tape block: its length word, flag, data and XOR check.
    pub fn block(flag: u8, data: &[u8]) -> Vec<u8> {
        let mut b = ((data.len() + 2) as u16).to_le_bytes().to_vec();
        b.push(flag);
        b.extend(data);
        b.push(data.iter().fold(flag, |x, c| x ^ c));
        b
    }

    pub fn header(kind: u8, name: &[u8; 10], len: u16, p1: u16) -> Vec<u8> {
        let mut h = vec![kind];
        h.extend(name);
        h.extend(len.to_le_bytes());
        h.extend(p1.to_le_bytes());
        h.extend(len.to_le_bytes());
        block(0, &h)
    }

    #[test]
    fn a_spectrum_tap_lists_its_blocks_and_checks() {
        let mut t = header(0, b"LOADER    ", 5, 10);
        t.extend(block(0xff, b"hello"));
        t.extend(header(3, b"PICTURE   ", 6912, 16384));
        let mut bad = block(0xff, &[1, 2, 3]);
        *bad.last_mut().unwrap() ^= 0x55;
        t.extend(bad);
        // Nameless: the content says whose tape it is only while every check holds.
        assert_eq!(magic(&t[..t.len() - 7]).unwrap().0, "tap");
        let (id, doc) = view("game.tap", &t);
        assert_eq!(id, "tap");
        assert_eq!(doc.summary, "Tape image · ZX Spectrum · 4 blocks");
        assert_eq!(meta(&doc, "checksums"), "1 of 4 invalid");
        assert_eq!(meta(&doc, "files"), "LOADER, PICTURE");
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[0], ["1", "header: Program", "LOADER", "17", "5 bytes, runs from line 10", "valid"]);
        assert_eq!(rows[1][1..], ["data", "", "5", "", "valid"]);
        assert_eq!(rows[2][4], "a screen (16384, 6912)");
        assert_eq!(rows[3][5], "invalid");
        cuts("game.tap", &t);
    }

    #[test]
    fn a_jupiter_ace_tap_is_told_from_a_spectrum_one() {
        let mut h = vec![0u8];
        h.extend(b"FORTH     ");
        h.extend(300u16.to_le_bytes());
        h.extend(0x3c51u16.to_le_bytes());
        h.resize(25, 0x20);
        let mut t = 26u16.to_le_bytes().to_vec();
        t.extend(&h);
        t.push(h.iter().fold(0, |x, c| x ^ c));
        t.extend([3, 0, 7, 7, 0]);
        let (_, doc) = view("a.tap", &t);
        assert_eq!(doc.summary, "Tape image · Jupiter Ace · 2 blocks");
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[0][1..3], ["header: dictionary", "FORTH"]);
        assert_eq!(meta(&doc, "checksums"), "all valid");
    }

    #[test]
    fn a_tzx_lists_its_blocks_and_archive_info() {
        let mut t = b"ZXTape!\x1a\x01\x14".to_vec();
        let info = [&[0u8, 9][..], b"Test Game", &[2, 3], b"Amy"].concat();
        t.push(0x32);
        t.extend(((info.len() + 1) as u16).to_le_bytes());
        t.push(2);
        t.extend(&info);
        t.push(0x10);
        t.extend(1000u16.to_le_bytes());
        t.extend(&header(0, b"TEST      ", 20, 1));
        t.extend([0x20, 0, 0]);
        t.extend([0x12, 0x78, 0x08, 0x10, 0x00]);
        let (id, doc) = view("a.tzx", &t);
        assert_eq!(id, "tzx");
        assert_eq!(doc.summary, "TZX tape · Test Game · 4 blocks");
        assert_eq!((meta(&doc, "title"), meta(&doc, "author")), ("Test Game".into(), "Amy".into()));
        assert_eq!(meta(&doc, "TZX version"), "1.20");
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[1][1..3], ["0x10 standard speed data", "19"]);
        assert!(rows[1][3].starts_with("header: Program “TEST”") && rows[1][3].ends_with("checksum valid"));
        assert_eq!(rows[2][1], "0x20 stop the tape");
        assert_eq!(rows[3][3], "16 pulses of 2168 T-states");
        assert_eq!(crate::detect::detect_bytes(&t, Some("cdt")).format.id, "tzx");
        cuts("a.tzx", &t);
    }

    /// `10 PRINT AT 1,2;"HI"` and `20 GOTO 10`, as a ZX81 keeps them.
    #[test]
    fn a_zx81_program_is_listed_in_its_own_characters() {
        let mut p = vec![0u8; 0x74];
        let num = |d: &[u8]| [d, &[0x7e, 0, 0, 0, 0, 0]].concat();
        let l1 =
            [&[0xf5, 0xc1][..], &num(&[0x1d]), &[0x1a], &num(&[0x1e]), &[0x19, 0x0b, 0x2d, 0x2e, 0x0b, 0x76]].concat();
        let l2 = [&[0xec][..], &num(&[0x1d, 0x1c]), &[0x76]].concat();
        for (no, l) in [(10u16, &l1), (20, &l2)] {
            p.extend(no.to_be_bytes());
            p.extend((l.len() as u16).to_le_bytes());
            p.extend(l);
        }
        let d_file = 0x4009 + p.len() as u16;
        p.extend([0x76; 25]);
        let vars = 0x4009 + p.len() as u16;
        p.push(0x80);
        let e_line = 0x4009 + p.len() as u16;
        p[3..5].copy_from_slice(&d_file.to_le_bytes());
        p[7..9].copy_from_slice(&vars.to_le_bytes());
        p[11..13].copy_from_slice(&e_line.to_le_bytes());
        let (id, doc) = view("prog.81", &p);
        assert_eq!(id, "zx81");
        assert_eq!(crate::detect::detect_bytes(&p, Some("p")).format.id, "zx81");
        let Body::Text { text, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(text, "  10 PRINT AT 1,2;\"HI\"\n  20 GOTO 10\n");
        assert_eq!(doc.summary, "ZX81 program · 2 lines");
        cuts("prog.81", &p);
    }
}
