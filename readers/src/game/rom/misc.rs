//! The other cartridge systems: Atari, NEC, SNK, Bandai, Coleco,
//! Mattel, GCE, Magnavox, Fairchild, MSX — and Arduboy and CHIP-8
//! programs. Half of them carry no header at all: their views say the
//! size, what the size implies, and no more.

use super::{checked, kv, lead, part, parts, sum16};
use crate::game::{Src, ascii, be, get, le, printable};
use crate::schema::{Body, Doc, Peek};
use crate::util;

/// A cartridge with no header: its size, the `facts` its bytes do
/// give, and the bytes themselves.
fn bare(src: &Src, id: &str, system: &str, facts: &[(&str, String)]) -> Doc {
    let mut doc = src.doc(id).meta("system", system);
    for (k, v) in facts {
        doc = kv(doc, k, v.clone());
    }
    let doc = lead(doc, &[&util::size(src.size)]);
    src.bytes_view(doc.note(format!("a {system} cartridge image carries no header: its title is not in the file")))
}

/// A PC Engine / TurboGrafx-16 HuCard.
pub(super) fn pce(src: &Src) -> Option<Doc> {
    let skip = if src.size % 8192 == 512 { 512 } else { 0 };
    let facts = [
        ("rom size", util::size(src.size - skip)),
        ("copier header", if skip != 0 { "512 bytes".into() } else { "none".into() }),
    ];
    Some(bare(src, "pce", "PC Engine / TurboGrafx-16", &facts))
}

/// An Atari 2600 cartridge: its size says how it likely switches banks.
pub(super) fn a26(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let banks = match src.size {
        2048 => "none (2 KB, mirrored)",
        4096 => "none (4 KB)",
        8192 => "likely F8 (two 4 KB banks), by the size",
        12288 => "likely FA (three 4 KB banks), by the size",
        16384 => "likely F6 (four 4 KB banks), by the size",
        32768 => "likely F4 (eight 4 KB banks), by the size",
        _ => "unknown: an unusual size",
    };
    // A plain cartridge ends with the 6507's vectors: reset at $FFFC.
    let reset = le(b, b.len().wrapping_sub(4), 2).filter(|_| matches!(src.size, 2048 | 4096));
    let facts = [
        ("bank switching", banks.to_string()),
        ("reset vector", reset.map(|v| format!("${v:04X}")).unwrap_or_default()),
    ];
    Some(bare(src, "a26", "Atari 2600", &facts))
}

/// An Atari 5200 cartridge: its last 24 bytes are the logo screen's
/// title (in screen codes), a year and the start address.
pub(super) fn a52(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let mut facts = Vec::new();
    if let Some(t) = get(b, b.len().wrapping_sub(24), 24).filter(|_| src.whole()) {
        let text: String = t[..20].iter().map(|c| char::from((c & 0x3f) + 0x20)).collect();
        let text = text.trim().to_string();
        if text.chars().filter(|c| c.is_ascii_alphanumeric()).count() >= 3 && t[21] != 0xff {
            facts.push(("title", text));
        }
        if t[21] == 0xff {
            facts.push(("logo screen", "skipped (a diagnostic cartridge)".into()));
        }
        facts.push(("start address", format!("${:04X}", u16::from_le_bytes([t[22], t[23]]))));
    }
    let mut doc = src.doc("a52").meta("system", "Atari 5200");
    for (k, v) in &facts {
        doc = doc.meta(*k, v.clone());
    }
    let title = facts.iter().find(|f| f.0 == "title").map(|f| f.1.clone()).unwrap_or_default();
    Some(src.bytes_view(lead(doc, &[&title, &util::size(src.size)])))
}

/// An Atari 7800 cartridge behind its `.a78` header.
pub(super) fn a78(src: &Src) -> Option<Doc> {
    const KINDS: [&str; 16] = [
        "POKEY at $4000",
        "SuperGame bank switching",
        "SuperGame RAM at $4000",
        "ROM at $4000",
        "bank 6 at $4000",
        "banked RAM",
        "POKEY at $450",
        "mirror RAM at $4000",
        "Activision banking",
        "Absolute banking",
        "POKEY at $440",
        "YM2151 at $460",
        "SOUPER",
        "banksets",
        "halt banked RAM",
        "POKEY at $800",
    ];
    const PADS: [&str; 10] = [
        "none",
        "7800 joystick",
        "light gun",
        "paddle",
        "trakball",
        "2600 joystick",
        "2600 driving",
        "2600 keypad",
        "ST mouse",
        "Amiga mouse",
    ];
    let h = get(&src.head, 0, 128).filter(|h| h[1..10] == *b"ATARI7800")?;
    let title = ascii(&h[17..49]);
    let rom = be(h, 49, 4)?;
    let bits = be(h, 53, 2)?;
    let kinds: Vec<&str> = KINDS.iter().enumerate().filter(|(i, _)| bits >> i & 1 != 0).map(|(_, k)| *k).collect();
    let pad = |c: u8| PADS.get(usize::from(c)).map_or_else(|| format!("type {c}"), |p| p.to_string());
    let region = if h[57] & 1 != 0 { "PAL" } else { "NTSC" };
    let mut doc = src.doc("a78").meta("system", "Atari 7800").meta("header version", h[0].to_string());
    doc = kv(doc, "title", title.clone());
    doc = doc.meta("rom size", util::size(rom));
    doc = doc.meta("cartridge", if kinds.is_empty() { "plain ROM".to_string() } else { kinds.join(", ") });
    doc = doc.meta("controller 1", pad(h[55])).meta("controller 2", pad(h[56])).meta("tv system", region);
    let save = [(1, "High Score Cartridge"), (2, "SaveKey / AtariVox")];
    let save: Vec<&str> = save.iter().filter(|(bit, _)| h[58] & bit != 0).map(|(_, s)| *s).collect();
    doc = kv(doc, "save device", save.join(", "));
    let doc = lead(doc, &[&title, region]);
    Some(parts(doc, src, vec![part("header", 0, 128, ""), part("ROM", 128, rom, "")]))
}

/// An Atari Lynx cartridge behind its `LYNX` header.
pub(super) fn lynx(src: &Src) -> Option<Doc> {
    let h = get(&src.head, 0, 64).filter(|h| h.starts_with(b"LYNX"))?;
    let (name, maker) = (ascii(&h[10..42]), ascii(&h[42..58]));
    let bank = |at| le(h, at, 2).unwrap_or(0) * 256;
    let mut doc = src.doc("lynx").meta("system", "Atari Lynx");
    doc = kv(doc, "name", name.clone());
    doc = kv(doc, "manufacturer", maker.clone());
    doc = doc
        .meta("bank 0", util::size(bank(4)))
        .meta("bank 1", if bank(6) == 0 { "none".into() } else { util::size(bank(6)) });
    doc = doc.meta("header version", le(h, 8, 2)?.to_string());
    doc = doc.meta("rotation", ["none", "left", "right"].get(usize::from(h[58])).copied().unwrap_or("unknown"));
    let doc = lead(doc, &[&name, &maker]);
    let mut sections = vec![part("header", 0, 64, ""), part("bank 0", 64, bank(4), "")];
    if bank(6) != 0 {
        sections.push(part("bank 1", 64 + bank(4), bank(6), ""));
    }
    Some(parts(doc, src, sections))
}

/// An Atari Jaguar cartridge.
pub(super) fn jaguar(src: &Src) -> Option<Doc> {
    Some(bare(src, "jaguar", "Atari Jaguar", &[]))
}

/// A Neo Geo game in the NEO container: its name, and each ROM region.
pub(super) fn neo(src: &Src) -> Option<Doc> {
    let h = get(&src.head, 0, 4096).filter(|h| h.starts_with(b"NEO\x01"))?;
    let (name, maker) = (ascii(&h[44..77]), ascii(&h[77..94]));
    let mut doc = src.doc("neogeo").meta("system", "Neo Geo");
    doc = kv(doc, "name", name.clone());
    doc = kv(doc, "manufacturer", maker.clone());
    doc = doc.meta("year", le(h, 28, 4)?.to_string()).meta("ngh number", format!("{:X}", le(h, 40, 4)?));
    let mut sections = vec![part("header", 0, 4096, "")];
    let mut at = 4096u64;
    for (i, name) in ["P (program)", "S (fix layer)", "M (Z80 program)", "V1 (samples)", "V2 (samples)", "C (sprites)"]
        .iter()
        .enumerate()
    {
        let len = le(h, 4 + i * 4, 4)?;
        if len != 0 {
            sections.push(part(name, at, len, ""));
            at += len;
        }
    }
    Some(parts(lead(doc, &[&name, &maker]), src, sections))
}

/// A Neo Geo Pocket ROM.
pub(super) fn ngp(src: &Src) -> Option<Doc> {
    let h = get(&src.head, 0, 0x30).filter(|h| h[..28].ends_with(b"BY SNK CORPORATION"))?;
    let title = ascii(&h[0x24..0x30]);
    let system = if h[0x23] == 0x10 { "Neo Geo Pocket Color" } else { "Neo Geo Pocket" };
    let mut doc = src.doc("ngp").meta("system", system);
    doc = kv(doc, "title", title.clone());
    doc = doc.meta("licence", ascii(&h[..28]));
    doc = doc.meta("game id", format!("{:04X}", le(h, 0x20, 2)?)).meta("version", h[0x22].to_string());
    doc = doc.meta("entry point", format!("0x{:06X}", le(h, 0x1c, 4)?));
    Some(lead(doc, &[&title, system]))
}

/// A WonderSwan ROM: its header is the file's last ten bytes.
pub(super) fn wonderswan(src: &Src) -> Option<Doc> {
    const SIZES: [u64; 10] = [128, 256, 512, 1024, 2048, 3072, 4096, 6144, 8192, 16384];
    let b = &src.head;
    // No signature: the reset vector's far jump sits just before it.
    let f = get(b, b.len().checked_sub(16)?, 16).filter(|f| src.whole() && f[0] == 0xea)?;
    let f = &f[6..];
    let system = if f[1] & 1 != 0 { "WonderSwan Color" } else { "WonderSwan" };
    let mut doc = src.doc("wonderswan").meta("system", system);
    doc = doc.meta("publisher id", if f[0] == 1 { "0x01 (Bandai)".to_string() } else { format!("0x{:02X}", f[0]) });
    doc = doc.meta("game id", format!("0x{:02X}", f[2])).meta("version", f[3].to_string());
    if let Some(kb) = SIZES.get(usize::from(f[4])) {
        doc = doc.meta("rom size", util::size(kb * 1024));
    }
    let save = match f[5] {
        0 => "none",
        1 => "8 KB RAM",
        2 => "32 KB RAM",
        3 => "128 KB RAM",
        4 => "256 KB RAM",
        5 => "512 KB RAM",
        0x10 => "1 kbit EEPROM",
        0x20 => "16 kbit EEPROM",
        0x50 => "8 kbit EEPROM",
        _ => "",
    };
    doc = kv(doc, "save", save);
    doc = doc.meta("orientation", if f[6] & 1 != 0 { "vertical" } else { "horizontal" });
    doc = doc.meta("real-time clock", if f[7] != 0 { "yes" } else { "no" });
    let stored = u64::from(u16::from_le_bytes([f[8], f[9]]));
    doc = doc.meta("checksum", checked(stored, u64::from(sum16(&b[..b.len() - 2])), 4));
    Some(lead(doc, &[system]))
}

/// A ColecoVision cartridge: its first two bytes, and the title screen's text.
pub(super) fn coleco(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let screen = match get(b, 0, 2)? {
        [0xaa, 0x55] => "shown",
        [0x55, 0xaa] => "skipped",
        _ => return None,
    };
    let mut doc = src.doc("coleco").meta("system", "ColecoVision").meta("title screen", screen);
    doc = doc.meta("start address", format!("${:04X}", le(b, 10, 2)?));
    // The title screen's lines, `/` between them, end with the year.
    let text = get(b, 0x24, 60.min(b.len().saturating_sub(0x24))).unwrap_or(&[]);
    let text = ascii(&text[..text.iter().position(|c| !(0x20..0x7f).contains(c)).unwrap_or(text.len())]);
    let title = if screen == "shown" && text.contains('/') { text.replace('/', " / ") } else { String::new() };
    doc = kv(doc, "title screen text", title.clone());
    Some(src.bytes_view(lead(doc, &[&title, &util::size(src.size)])))
}

/// An Intellivision ROM: big-endian words; the header's title pointer
/// leads to the year and the name.
pub(super) fn intv(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let word = |i: usize| be(b, i.checked_mul(2)?, 2);
    let titled = || {
        // The cartridge is mapped at $5000; words $500A and $500B hold
        // the address of the year (from 1900) and the title after it.
        let addr = (word(10)? & 0xff | (word(11)? & 0xff) << 8) as usize;
        let at = addr.checked_sub(0x5000)?;
        let year = word(at)?.checked_add(1900).filter(|y| (1978..2100).contains(y))?;
        let title: Vec<u8> =
            (1..=40).map_while(|i| word(at + i).filter(|c| *c != 0)).map(|c| c.min(255) as u8).collect();
        (title.len() >= 2 && printable(&title)).then(|| (year, ascii(&title)))
    };
    let mut doc = src.doc("intv").meta("system", "Intellivision").meta("words", (src.size / 2).to_string());
    let mut title = String::new();
    if let Some((year, name)) = titled() {
        doc = doc.meta("title", name.clone()).meta("year", year.to_string());
        title = name;
    } else {
        doc = doc.note("the header's title pointer leads to no text: only the size is known");
    }
    Some(src.bytes_view(lead(doc, &[&title, &util::size(src.size)])))
}

/// A Vectrex cartridge: the copyright line, then the title's lines.
pub(super) fn vectrex(src: &Src) -> Option<Doc> {
    let b = &src.head;
    get(b, 0, 6).filter(|h| *h == b"g GCE ")?;
    let end = b.iter().take(32).position(|c| *c == 0x80)?;
    let copyright = ascii(&b[2..end]);
    // After the music's address: lines of size, position and text, each
    // text closed by 0x80, the list by a zero.
    let (mut at, mut lines) = (end + 3, Vec::new());
    while lines.len() < 8 && b.get(at).is_some_and(|c| *c != 0) {
        let Some(text) = b.get(at + 4..) else { break };
        let Some(len) = text.iter().take(64).position(|c| *c == 0x80) else { break };
        lines.push(ascii(&text[..len]));
        at += 4 + len + 1;
    }
    let title = lines.join(" / ");
    let mut doc = src.doc("vectrex").meta("system", "Vectrex");
    doc = kv(doc, "title", title.clone());
    doc = doc.meta("copyright", copyright.clone());
    Some(src.bytes_view(lead(doc, &[&title, &copyright])))
}

/// A Magnavox Odyssey² / Videopac cartridge.
pub(super) fn o2(src: &Src) -> Option<Doc> {
    Some(bare(src, "o2", "Odyssey² / Videopac", &[]))
}

/// A Fairchild Channel F cartridge: it opens with the byte 0x55.
pub(super) fn chf(src: &Src) -> Option<Doc> {
    let mark = if src.head.first() == Some(&0x55) { "present (0x55)" } else { "absent" };
    Some(bare(src, "chf", "Channel F", &[("cartridge mark", mark.into())]))
}

/// Where an MSX ROM's `AB` header lies: at its start, or at its second
/// 16 KB page.
pub(super) fn msx_at(b: &[u8]) -> Option<usize> {
    [0, 0x4000].into_iter().find(|at| get(b, *at, 16).is_some_and(|h| h.starts_with(b"AB")))
}

/// An MSX cartridge ROM: the `AB` header's entry points.
pub(super) fn msx(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let at = msx_at(b)?;
    let mut doc = src.doc("msx-rom").meta("system", "MSX").meta("header at", format!("0x{at:04X}"));
    for (i, name) in ["init routine", "statement handler", "device handler", "basic program"].iter().enumerate() {
        let v = le(b, at + 2 + i * 2, 2)?;
        if v != 0 {
            doc = doc.meta(*name, format!("0x{v:04X}"));
        }
    }
    doc = doc.meta(
        "mapper",
        if src.size > 0x10000 {
            "a MegaROM: its mapper is not written in the file"
        } else {
            "none needed: the ROM fits the address space"
        },
    );
    Some(src.bytes_view(lead(doc, &["MSX", &util::size(src.size)])))
}

/// An Arduboy package: a ZIP of the program and its `info.json`.
pub(super) fn arduboy(src: &Src) -> Option<Doc> {
    let listing = crate::zip::zip_entries(&src.head).ok().filter(|_| src.whole())?;
    let text = crate::zip::zip_read(&src.head, "info.json").ok()?;
    let text = String::from_utf8_lossy(&text[..text.len().min(64 * 1024)]).into_owned();
    let info: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let field = |k: &str| info[k].as_str().unwrap_or("").to_string();
    let (title, author) = (field("title"), field("author"));
    let mut doc = src.doc("arduboy").meta("system", "Arduboy");
    for k in ["title", "author", "version", "date", "genre", "description"] {
        doc = kv(doc, k, field(k));
    }
    doc = doc.meta("members", listing.members.to_string());
    let peek = Some(Peek { name: "info.json".into(), text });
    Some(lead(doc, &[&title, &author]).body(Body::Archive { entries: listing.entries, peek }))
}

/// One CHIP-8 instruction as its usual mnemonic.
fn chip8_op(op: u16) -> String {
    let (x, y, n, kk, nnn) = (op >> 8 & 15, op >> 4 & 15, op & 15, op & 0xff, op & 0xfff);
    match (op >> 12, n, kk) {
        (0, _, 0xe0) if op == 0x00e0 => "CLS".into(),
        (0, _, 0xee) if op == 0x00ee => "RET".into(),
        (0, ..) => format!("SYS  0x{nnn:03X}"),
        (1, ..) => format!("JP   0x{nnn:03X}"),
        (2, ..) => format!("CALL 0x{nnn:03X}"),
        (3, ..) => format!("SE   V{x:X}, 0x{kk:02X}"),
        (4, ..) => format!("SNE  V{x:X}, 0x{kk:02X}"),
        (5, 0, _) => format!("SE   V{x:X}, V{y:X}"),
        (6, ..) => format!("LD   V{x:X}, 0x{kk:02X}"),
        (7, ..) => format!("ADD  V{x:X}, 0x{kk:02X}"),
        (8, 0, _) => format!("LD   V{x:X}, V{y:X}"),
        (8, 1, _) => format!("OR   V{x:X}, V{y:X}"),
        (8, 2, _) => format!("AND  V{x:X}, V{y:X}"),
        (8, 3, _) => format!("XOR  V{x:X}, V{y:X}"),
        (8, 4, _) => format!("ADD  V{x:X}, V{y:X}"),
        (8, 5, _) => format!("SUB  V{x:X}, V{y:X}"),
        (8, 6, _) => format!("SHR  V{x:X}"),
        (8, 7, _) => format!("SUBN V{x:X}, V{y:X}"),
        (8, 0xe, _) => format!("SHL  V{x:X}"),
        (9, 0, _) => format!("SNE  V{x:X}, V{y:X}"),
        (0xa, ..) => format!("LD   I, 0x{nnn:03X}"),
        (0xb, ..) => format!("JP   V0, 0x{nnn:03X}"),
        (0xc, ..) => format!("RND  V{x:X}, 0x{kk:02X}"),
        (0xd, ..) => format!("DRW  V{x:X}, V{y:X}, {n}"),
        (0xe, _, 0x9e) => format!("SKP  V{x:X}"),
        (0xe, _, 0xa1) => format!("SKNP V{x:X}"),
        (0xf, _, 0x07) => format!("LD   V{x:X}, DT"),
        (0xf, _, 0x0a) => format!("LD   V{x:X}, K"),
        (0xf, _, 0x15) => format!("LD   DT, V{x:X}"),
        (0xf, _, 0x18) => format!("LD   ST, V{x:X}"),
        (0xf, _, 0x1e) => format!("ADD  I, V{x:X}"),
        (0xf, _, 0x29) => format!("LD   F, V{x:X}"),
        (0xf, _, 0x33) => format!("LD   B, V{x:X}"),
        (0xf, _, 0x55) => format!("LD   [I], V{x:X}"),
        (0xf, _, 0x65) => format!("LD   V{x:X}, [I]"),
        _ => format!("DW   0x{op:04X}"),
    }
}

/// A CHIP-8 program: loaded at 0x200, read two bytes at a time. Data
/// and code share the file, so sprite bytes read as odd instructions.
pub(super) fn chip8(src: &Src) -> Option<Doc> {
    const SHOWN: usize = 1024;
    let b = &src.head;
    let text: Vec<String> = b
        .as_chunks::<2>()
        .0
        .iter()
        .take(SHOWN)
        .enumerate()
        .map(|(i, w)| {
            let op = u16::from_be_bytes([w[0], w[1]]);
            format!("{:03X}  {op:04X}  {}", 0x200 + i * 2, chip8_op(op))
        })
        .collect();
    let mut doc = src.doc("chip8").meta("system", "CHIP-8").meta("load address", "0x200");
    doc = doc.meta("instructions", (b.len() / 2).to_string());
    doc = doc
        .meta("fits", if src.size <= 4096 - 0x200 { "the original 4 KB machine" } else { "an extended machine only" });
    doc = doc.note("every two bytes are read as an instruction: sprite data reads as odd ones");
    if b.len() / 2 > SHOWN {
        doc = doc.note(format!("the first {SHOWN} instructions are listed"));
    }
    let lines = text.len();
    let doc = lead(doc, &[&util::size(src.size)]);
    Some(doc.body(Body::Text { text: text.join("\n"), lang: None, mono: true, lines }))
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
    fn headerless_cartridges_say_only_their_size() {
        let (id, doc) = view("a.pce", &vec![1u8; 8192 * 4 + 512]);
        assert_eq!(id, "pce");
        assert_eq!(doc.summary, "PC Engine / TurboGrafx-16 ROM · 32.5 KB");
        assert_eq!(meta(&doc, "copier header"), "512 bytes");
        assert_eq!(meta(&doc, "rom size"), "32.0 KB");
        assert!(doc.notes[0].contains("no header"), "{:?}", doc.notes);

        let mut a26 = vec![0u8; 4096];
        put(&mut a26, 4092, &[0x00, 0xf0]);
        let (id, doc) = view("a.a26", &a26);
        assert_eq!(id, "a26");
        assert_eq!(meta(&doc, "bank switching"), "none (4 KB)");
        assert_eq!(meta(&doc, "reset vector"), "$F000");
        let doc = view("b.a26", &vec![0u8; 8192]).1;
        assert!(meta(&doc, "bank switching").starts_with("likely F8"));
        assert_eq!(meta(&doc, "reset vector"), "");

        assert_eq!(view("a.j64", &[0x90u8; 64]).0, "jaguar");
        assert_eq!(view("a.o2", &[0x90u8; 64]).0, "o2");
        let (id, doc) = view("a.chf", &[0x55, 1, 2]);
        assert_eq!(id, "chf");
        assert_eq!(meta(&doc, "cartridge mark"), "present (0x55)");
        cuts("a.a26", &a26);
        cuts("a.pce", &[1u8; 700]);
    }

    #[test]
    fn an_atari_5200_cartridge_says_its_logo_title() {
        let mut b = vec![0u8; 0x4000];
        let at = b.len() - 24;
        // Screen codes: ASCII less 0x20, the colour in the top bits.
        let title: Vec<u8> = b"     TEST GAME      ".iter().map(|c| (c - 0x20) | 0x40).collect();
        put(&mut b, at, &title);
        put(&mut b, at + 20, &[0x19, 0x18, 0x00, 0x40]);
        let (id, doc) = view("a.a52", &b);
        assert_eq!(id, "a52");
        assert_eq!(doc.summary, "Atari 5200 ROM · TEST GAME · 16.0 KB");
        assert_eq!(meta(&doc, "start address"), "$4000");
        assert_eq!(meta(&view("z.a52", &[0u8; 100]).1, "title"), "");
        cuts("a.a52", &b);
    }

    #[test]
    fn an_atari_7800_header_names_its_hardware() {
        let mut b = vec![0u8; 128 + 0x8000];
        put(&mut b, 0, b"\x03ATARI7800       Test Seventy");
        put(&mut b, 49, &[0, 0, 0x80, 0, 0, 3, 1, 2, 1, 2]);
        put(&mut b, 100, b"ACTUAL CART DATA STARTS HERE");
        let (id, doc) = view("a.a78", &b);
        assert_eq!(id, "a78");
        assert_eq!(doc.summary, "Atari 7800 ROM · Test Seventy · PAL");
        assert_eq!(meta(&doc, "cartridge"), "POKEY at $4000, SuperGame bank switching");
        assert_eq!(meta(&doc, "controller 2"), "light gun");
        assert_eq!(meta(&doc, "save device"), "SaveKey / AtariVox");
        assert_eq!(meta(&doc, "rom size"), "32.0 KB");
        assert_eq!(view("noname", &b).0, "a78");
        assert!(doc.notes.is_empty());
        cuts("a.a78", &b);
    }

    #[test]
    fn a_lynx_header_names_the_game() {
        let mut b = vec![0u8; 64 + 0x8000];
        put(&mut b, 0, b"LYNX\x80\x00\x00\x00\x01\x00Test Lynx");
        put(&mut b, 42, b"Homebrew");
        b[58] = 1;
        let (id, doc) = view("a.lnx", &b);
        assert_eq!(id, "lynx");
        assert_eq!(doc.summary, "Atari Lynx ROM · Test Lynx · Homebrew");
        assert_eq!(meta(&doc, "bank 0"), "32.0 KB");
        assert_eq!(meta(&doc, "rotation"), "left");
        assert_eq!(view("noname", &b).0, "lynx");
        cuts("a.lnx", &b);
    }

    #[test]
    fn the_snk_systems_say_their_names() {
        let mut neo = vec![0u8; 4096 + 0x300];
        put(&mut neo, 0, b"NEO\x01");
        for (i, v) in [0x100u32, 0x80, 0x40, 0x100, 0, 0x40, 1994, 2, 0, 0x55].iter().enumerate() {
            put(&mut neo, 4 + i * 4, &v.to_le_bytes());
        }
        put(&mut neo, 44, b"Test Fighter");
        put(&mut neo, 77, b"Nobody");
        let (id, doc) = view("a.neo", &neo);
        assert_eq!(id, "neogeo");
        assert_eq!(doc.summary, "Neo Geo ROM (NEO) · Test Fighter · Nobody");
        assert_eq!(meta(&doc, "year"), "1994");
        assert_eq!(meta(&doc, "ngh number"), "55");
        let Body::Sections { sections } = &doc.body else { panic!() };
        assert_eq!((sections[5].name.as_str(), sections[5].offset), ("C (sprites)", 4096 + 0x2c0));
        assert!(doc.notes.is_empty(), "{:?}", doc.notes);
        cuts("a.neo", &neo);

        let mut ngp = vec![0u8; 0x100];
        put(&mut ngp, 0, b" LICENSED BY SNK CORPORATION\x00\x00\x20\x00\x34\x12\x05\x10TEST POCKET\0");
        let (id, doc) = view("a.ngc", &ngp);
        assert_eq!(id, "ngp");
        assert_eq!(doc.summary, "Neo Geo Pocket ROM · TEST POCKET · Neo Geo Pocket Color");
        assert_eq!(meta(&doc, "game id"), "1234");
        assert_eq!(meta(&doc, "entry point"), "0x200000");
        cuts("a.ngp", &ngp);
    }

    #[test]
    fn a_wonderswan_footer_has_its_checksum_verified() {
        let mut b = vec![7u8; 0x20000];
        let at = b.len() - 16;
        put(&mut b, at, &[0xea, 0, 0, 0, 0xf0, 0, 1, 1, 0x42, 3, 0, 2, 5, 1, 0, 0]);
        let sum = sum16(&b[..b.len() - 2]);
        put(&mut b, at + 14, &sum.to_le_bytes());
        let (id, doc) = view("a.wsc", &b);
        assert_eq!(id, "wonderswan");
        assert_eq!(doc.summary, "WonderSwan ROM · WonderSwan Color");
        assert_eq!(meta(&doc, "publisher id"), "0x01 (Bandai)");
        assert_eq!(meta(&doc, "rom size"), "128.0 KB");
        assert_eq!(meta(&doc, "save"), "32 KB RAM");
        assert_eq!(meta(&doc, "orientation"), "vertical");
        assert!(meta(&doc, "checksum").ends_with("(valid)"));
        b[3] = 0;
        assert!(meta(&view("a.ws", &b).1, "checksum").contains("invalid"));
        cuts("a.ws", &b);
    }

    #[test]
    fn coleco_mattel_and_gce_cartridges_say_their_titles() {
        let mut col = vec![0u8; 0x2000];
        put(&mut col, 0, &[0xaa, 0x55]);
        put(&mut col, 10, &[0x24, 0x80]);
        put(&mut col, 0x24, b"TEST GAME/PRESENTS NOBODY'S/2024\x00");
        let (id, doc) = view("a.col", &col);
        assert_eq!(id, "coleco");
        assert_eq!(doc.summary, "ColecoVision ROM · TEST GAME / PRESENTS NOBODY'S / 2024 · 8.0 KB");
        assert_eq!(meta(&doc, "title screen"), "shown");
        assert!(view("b.col", &[1, 2, 3]).1.notes.iter().any(|n| n.contains("no ColecoVision")));
        cuts("a.col", &col);

        let mut int = vec![0u8; 0x200];
        put(&mut int, 20, &[0, 0x20, 0, 0x50]);
        let words: Vec<u8> =
            std::iter::once(124u16).chain("Test Game".bytes().map(u16::from)).flat_map(u16::to_be_bytes).collect();
        put(&mut int, 0x40, &words);
        let (id, doc) = view("a.int", &int);
        assert_eq!(id, "intv");
        assert_eq!(doc.summary, "Intellivision ROM · Test Game · 512 B");
        assert_eq!(meta(&doc, "year"), "2024");
        assert!(view("b.int", &[0u8; 64]).1.notes.iter().any(|n| n.contains("no text")));
        cuts("a.int", &int);

        let mut vec = b"g GCE 2024\x80\xfd\x0d\xf8\x50\x20\xc0TEST\x80\xf8\x50\x00\xc0GAME\x80\x00".to_vec();
        vec.resize(0x1000, 0);
        let (id, doc) = view("noname", &vec);
        assert_eq!(id, "vectrex");
        assert_eq!(doc.summary, "Vectrex ROM · TEST / GAME · GCE 2024");
        cuts("a.vec", &vec);
    }

    #[test]
    fn an_arduboy_package_shows_its_info() {
        let info = br#"{"title":"Test Boy","author":"Nobody","version":"1.0"}"#;
        let zip = crate::zip::tests::stored_members(&[("info.json", info), ("game.hex", b":00000001FF\n")]);
        for name in ["a.arduboy", "noname.zip"] {
            let (id, doc) = view(name, &zip);
            assert_eq!(id, "arduboy", "{name}");
            assert_eq!(doc.summary, "Arduboy game package · Test Boy · Nobody");
            let Body::Archive { entries, peek } = &doc.body else { panic!() };
            assert_eq!(entries.len(), 2);
            assert!(peek.as_ref().unwrap().text.contains("Test Boy"));
        }
        cuts("a.arduboy", &zip);
    }

    #[test]
    fn a_chip8_program_is_disassembled() {
        let (id, doc) = view("a.ch8", &[0x00, 0xe0, 0xa2, 0x2a, 0x60, 0x0c, 0xd0, 0x1f, 0x12, 0x00, 0xff, 0xff, 0x01]);
        assert_eq!(id, "chip8");
        assert_eq!(meta(&doc, "instructions"), "6");
        let Body::Text { text, .. } = &doc.body else { panic!() };
        let want = "200  00E0  CLS\n202  A22A  LD   I, 0x22A\n204  600C  LD   V0, 0x0C\n206  D01F  DRW  V0, V1, 15\n\
                    208  1200  JP   0x200\n20A  FFFF  DW   0xFFFF";
        assert_eq!(text, want);
        cuts("a.ch8", &[0x00, 0xe0, 0xa2]);
    }
}
