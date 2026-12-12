//! Cartridge ROMs: each system's own header, its checks verified.
//!
//! A system whose cartridges carry a signature or a checked header is
//! named by its content; one whose cartridges are bare code (Atari 2600,
//! PC Engine…) by its extension, and its view says only what is true.

mod misc;
mod nintendo;
mod sega;

use super::{Src, be, get, le};
use crate::schema::{Body, Doc, Section};
use crate::sig::Hit;

/// One format of this module: its id, its view (`None` when the file
/// holds no header of it), and what is said then.
type Reader = (&'static str, fn(&Src) -> Option<Doc>, &'static str);

const READERS: &[Reader] = &[
    ("nes", nintendo::nes, "no iNES header"),
    ("unif", nintendo::unif, "no UNIF header"),
    ("fds", nintendo::fds, "no Famicom Disk System disk header"),
    ("snes", nintendo::snes, "no SNES header whose checksum and complement agree"),
    ("gb", nintendo::gb, "no Game Boy header: the logo is not there"),
    ("gba", nintendo::gba, "no Game Boy Advance header"),
    ("nds", nintendo::nds, "no Nintendo DS header"),
    ("n3ds", nintendo::ncsd, "no NCSD header"),
    ("ncch", nintendo::ncch, "no NCCH header"),
    ("cia", nintendo::cia, "no CIA header"),
    ("n64", nintendo::n64, "no Nintendo 64 header"),
    ("vboy", nintendo::vboy, "no Virtual Boy header at the end of the ROM"),
    ("pokemini", nintendo::pokemini, "no Pokémon Mini header"),
    ("sms", sega::sms, "no `TMR SEGA` header: only its size is known"),
    ("gg", sega::sms, "no `TMR SEGA` header: only its size is known"),
    ("genesis", sega::genesis, "no Sega header at 0x100"),
    ("32x", sega::genesis, "no Sega header at 0x100"),
    ("pce", misc::pce, ""),
    ("neogeo", misc::neo, "no NEO header"),
    ("ngp", misc::ngp, "no SNK header"),
    ("wonderswan", misc::wonderswan, "no WonderSwan footer"),
    ("a26", misc::a26, ""),
    ("a52", misc::a52, ""),
    ("a78", misc::a78, "no `ATARI7800` header"),
    ("lynx", misc::lynx, "no `LYNX` header: a bare cartridge image"),
    ("jaguar", misc::jaguar, ""),
    ("coleco", misc::coleco, "no ColecoVision cartridge header (`AA 55` or `55 AA`)"),
    ("intv", misc::intv, ""),
    ("vectrex", misc::vectrex, "no `g GCE` header"),
    ("o2", misc::o2, ""),
    ("chf", misc::chf, ""),
    ("msx-rom", misc::msx, "no MSX `AB` header"),
    ("arduboy", misc::arduboy, "no Arduboy package: not a ZIP with an info.json"),
    ("chip8", misc::chip8, ""),
];

/// By signature: the file's first bytes (up to 1 MB). Only a real
/// signature or a verified check names a system here.
pub(super) fn magic(h: &[u8]) -> Option<Hit> {
    let at = |at: usize, sig: &[u8]| get(h, at, sig.len()) == Some(sig);
    if at(0, b"UNIF") && h.len() >= 32 {
        return Some(("unif", "UNIF header"));
    }
    if at(0, b"FDS\x1a") || at(0, b"\x01*NINTENDO-HVC*") {
        return Some(("fds", "Famicom Disk System header"));
    }
    if nintendo::n64_order(h).is_some() && h.len() >= 0x40 {
        return Some(("n64", "Nintendo 64 header"));
    }
    if at(0, b"LYNX") && h.len() >= 64 {
        return Some(("lynx", "Lynx cartridge header"));
    }
    if at(1, b"ATARI7800") {
        return Some(("a78", "Atari 7800 header"));
    }
    if at(0, b"NEO\x01") && h.len() >= 4096 {
        return Some(("neogeo", "NEO header"));
    }
    if at(0, b" COPYRIGHT BY SNK CORPORATION") || at(0, b" LICENSED BY SNK CORPORATION") {
        return Some(("ngp", "SNK cartridge header"));
    }
    if at(0, b"g GCE ") {
        return Some(("vectrex", "Vectrex cartridge header"));
    }
    if at(0x100, b"NCSD") {
        return Some(("n3ds", "NCSD header"));
    }
    if at(0x100, b"NCCH") {
        return Some(("ncch", "NCCH header"));
    }
    if nintendo::cia_header(h).is_some() {
        return Some(("cia", "CIA header"));
    }
    if nintendo::gb_logo(h) && nintendo::gb_header_sum(h) == h.get(0x14d).copied() {
        return Some(("gb", "Game Boy logo and header checksum"));
    }
    if at(4, &[0x24, 0xff, 0xae, 0x51]) && h.get(0xb2) == Some(&0x96) && nintendo::gba_sum(h) == h.get(0xbd).copied() {
        return Some(("gba", "Game Boy Advance header checksum"));
    }
    if at(0x15c, &[0x56, 0xcf]) && nintendo::crc16(get(h, 0, 0x15e)?) as u64 == le(h, 0x15e, 2)? {
        return Some(("nds", "Nintendo DS header checksum"));
    }
    if at(0x100, b"SEGA 32X") {
        return Some(("32x", "Sega 32X header"));
    }
    if at(0x100, b"SEGA") || at(0x101, b"SEGA") || sega::smd(h) {
        return Some(("genesis", "Sega Mega Drive header"));
    }
    if at(0x2100, b"MN") && at(0x21a4, b"NINTENDO") {
        return Some(("pokemini", "Pokémon Mini header"));
    }
    if let Some(at) = sega::tmr(h) {
        // The region's nibble says which machine: 5 to 7 are Game Gear's.
        return Some(if h[at + 15] >> 4 >= 5 { ("gg", "`TMR SEGA` header") } else { ("sms", "`TMR SEGA` header") });
    }
    if nintendo::snes_header(h).is_some_and(|s| s.pair && s.points >= 4) {
        return Some(("snes", "SNES header: checksum and complement agree"));
    }
    None
}

/// A closer look at what the core named `id`: its `rom` is an iNES file.
pub(super) fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    (id == "rom" && head.starts_with(b"NES\x1a")).then_some(("nes", "iNES header"))
}

/// A ZIP the core could not name: an Arduboy package holds its
/// `info.json` and a `.hex` program.
pub(super) fn zip(names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    (names.contains(&"info.json") && names.iter().any(|n| n.ends_with(".hex")))
        .then_some(("arduboy", "info.json and a .hex program"))
}

/// A text file with no core lead: none is a cartridge.
pub(super) fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

/// The view of a file of format `id`; `None` when the id is not this
/// module's. The bare `rom` is whatever system its content says.
pub(super) fn read(id: &str, src: &Src) -> Option<Result<Doc, String>> {
    let id = if id == "rom" {
        let known = refine("rom", &src.head)
            .or_else(|| magic(&src.head))
            .map(|hit| hit.0)
            .or_else(|| misc::msx_at(&src.head).map(|_| "msx-rom"));
        let Some(known) = known else {
            let doc = src.doc("rom").note("no header of a system this reader knows: the bytes are shown");
            return Some(Ok(src.bytes_view(doc)));
        };
        known
    } else {
        id
    };
    let (_, view, why) = READERS.iter().find(|r| r.0 == id)?;
    Some(Ok(view(src).unwrap_or_else(|| src.bytes_view(src.doc(id).note(*why)))))
}

/// `doc` with `facts` after its label in the summary (empty ones left out).
fn lead(doc: Doc, facts: &[&str]) -> Doc {
    let summary = std::iter::once(doc.summary.as_str())
        .chain(facts.iter().copied().filter(|f| !f.is_empty()))
        .collect::<Vec<_>>();
    let summary = summary.join(" · ");
    doc.summary(summary)
}

/// `doc` with a fact, unless its value is empty.
fn kv(doc: Doc, k: &str, v: impl Into<String>) -> Doc {
    let v = v.into();
    if v.is_empty() { doc } else { doc.meta(k, v) }
}

/// The 16-bit sum of bytes.
fn sum16(b: &[u8]) -> u16 {
    b.iter().fold(0u16, |s, c| s.wrapping_add(u16::from(*c)))
}

/// A stored check beside what the bytes give: `0x1234 (valid)`, or the
/// value it should be.
fn checked(stored: u64, computed: u64, digits: usize) -> String {
    if stored == computed {
        format!("0x{stored:0digits$X} (valid)")
    } else {
        format!("0x{stored:0digits$X} (invalid: the bytes give 0x{computed:0digits$X})")
    }
}

/// A part of the file, for a sections body.
fn part(name: &str, offset: u64, size: u64, note: &str) -> Section {
    Section { name: name.into(), offset, size, note: note.into() }
}

/// `doc` with its parts as the body, and a note when the file ends
/// before the last of them.
fn parts(doc: Doc, src: &Src, sections: Vec<Section>) -> Doc {
    let end = sections.iter().map(|s| s.offset.saturating_add(s.size)).max().unwrap_or(0);
    let doc = if end > src.size {
        doc.note(format!("the header describes {} bytes, the file holds {}: it is cut", end, src.size))
    } else {
        doc
    };
    doc.body(Body::Sections { sections })
}

/// The region a Nintendo game code's last letter names.
fn region(code: u8) -> &'static str {
    match code {
        b'J' => "Japan",
        b'E' => "North America",
        b'P' | b'X' | b'Y' => "Europe",
        b'D' => "Germany",
        b'F' => "France",
        b'I' => "Italy",
        b'S' => "Spain",
        b'K' => "Korea",
        b'U' => "Australia",
        b'C' => "China",
        b'H' => "Netherlands",
        b'B' => "Brazil",
        b'A' => "all regions",
        _ => "",
    }
}

/// A two-character licensee code with the company it names, when it is
/// one of the well-known ones.
fn maker(code: &str) -> String {
    const MAKERS: &[(&str, &str)] = &[
        ("01", "Nintendo"),
        ("08", "Capcom"),
        ("13", "Electronic Arts"),
        ("18", "Hudson Soft"),
        ("34", "Konami"),
        ("41", "Ubisoft"),
        ("4F", "Eidos"),
        ("51", "Acclaim"),
        ("52", "Activision"),
        ("5D", "Midway"),
        ("64", "LucasArts"),
        ("69", "Electronic Arts"),
        ("78", "THQ"),
        ("8P", "Sega"),
        ("A4", "Konami"),
        ("AF", "Namco"),
        ("B2", "Bandai"),
        ("E9", "Natsume"),
        ("EB", "Atlus"),
        ("GD", "Square Enix"),
    ];
    match MAKERS.iter().find(|m| m.0 == code) {
        Some((_, name)) => format!("{code} ({name})"),
        None => code.to_string(),
    }
}

/// A big-endian 32-bit field at `at`, as a number.
fn be32(b: &[u8], at: usize) -> Option<u64> {
    be(b, at, 4)
}

/// A little-endian 32-bit field at `at`, as a number.
fn le32(b: &[u8], at: usize) -> Option<u64> {
    le(b, at, 4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::probe::{meta, view};

    /// Every sample of this module, cut anywhere, still answers.
    pub(super) fn cuts(name: &str, bytes: &[u8]) {
        let n = bytes.len();
        for cut in [0, 1, 3, 15, 16, 63, 64, 0x100, 0x150, 0x1ff, n / 3, n / 2, n.saturating_sub(1)] {
            view(name, &bytes[..cut.min(n)]);
        }
    }

    /// A `.rom` is whatever its content says; one that says nothing
    /// shows its bytes.
    #[test]
    fn a_bare_rom_is_named_by_its_content() {
        let mut msx = vec![0u8; 0x4000];
        msx[..4].copy_from_slice(b"AB\x10\x40");
        let (id, doc) = view("game.rom", &msx);
        assert_eq!(id, "rom");
        assert_eq!(doc.format, "msx-rom");
        assert_eq!(meta(&doc, "init routine"), "0x4010");
        let (_, doc) = view("x.rom", &[1, 2, 3]);
        assert!(doc.notes.iter().any(|n| n.contains("no header")), "{:?}", doc.notes);
    }

    #[test]
    fn checks_say_what_the_bytes_give() {
        assert_eq!(checked(0x12, 0x12, 2), "0x12 (valid)");
        assert_eq!(checked(0x12, 0x34, 4), "0x0012 (invalid: the bytes give 0x0034)");
        assert_eq!(maker("01"), "01 (Nintendo)");
        assert_eq!(maker("ZZ"), "ZZ");
    }
}
