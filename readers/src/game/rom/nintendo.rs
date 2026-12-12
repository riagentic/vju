//! Nintendo's systems: NES and Famicom Disk System, SNES, Game Boy,
//! Game Boy Advance, DS, 3DS, Nintendo 64, Virtual Boy, Pokémon Mini.

use super::{be32, checked, kv, le32, lead, maker, part, parts, region, sum16};
use crate::game::{Members, Src, ascii, be, get, le, picture, printable, sjis, utf16, valid};
use crate::schema::Doc;
use crate::util;

/// The boards behind the mapper numbers most cartridges use.
fn mapper_name(n: u32) -> &'static str {
    match n {
        0 => "NROM",
        1 => "MMC1",
        2 => "UxROM",
        3 => "CNROM",
        4 => "MMC3",
        5 => "MMC5",
        7 => "AxROM",
        9 => "MMC2",
        10 => "MMC4",
        11 => "Color Dreams",
        19 => "Namco 163",
        24 | 26 => "VRC6",
        66 => "GxROM",
        69 => "Sunsoft FME-7",
        71 => "Camerica",
        85 => "VRC7",
        _ => "",
    }
}

/// An iNES or NES 2.0 file: the header's facts, and where each part lies.
pub(super) fn nes(src: &Src) -> Option<Doc> {
    let h = get(&src.head, 0, 16).filter(|h| h.starts_with(b"NES\x1a"))?;
    let nes2 = h[7] & 0x0c == 0x08;
    // An old dump's bytes 7–15 may hold a ripper's signature: then
    // only the mapper's low half can be believed.
    let clean = nes2 || h[12..16] == [0; 4];
    let mapper = u32::from(h[6] >> 4)
        | if clean { u32::from(h[7] & 0xf0) } else { 0 }
        | if nes2 { u32::from(h[8] & 0x0f) << 8 } else { 0 };
    // NES 2.0: a high nibble of 15 is the exponent form, 2^E × (2M + 1).
    let size = |lo: u8, hi: u8, unit: u64| {
        if nes2 && hi == 0x0f {
            1u64.checked_shl(u32::from(lo >> 2)).unwrap_or(0).saturating_mul(u64::from(lo & 3) * 2 + 1)
        } else {
            (u64::from(if nes2 { hi } else { 0 }) << 8 | u64::from(lo)) * unit
        }
    };
    let (prg, chr) = (size(h[4], h[9] & 0x0f, 16384), size(h[5], h[9] >> 4, 8192));
    let trainer = if h[6] & 4 != 0 { 512 } else { 0 };
    let name = mapper_name(mapper);
    let mapper_said = if name.is_empty() { mapper.to_string() } else { format!("{mapper} ({name})") };
    let mut doc = src
        .doc("nes")
        .meta("system", if nes2 { "NES (NES 2.0 header)" } else { "NES (iNES header)" })
        .meta("mapper", mapper_said)
        .meta("program rom", util::size(prg))
        .meta("character rom", if chr == 0 { "none (uses RAM)".to_string() } else { util::size(chr) })
        .meta(
            "mirroring",
            match h[6] & 9 {
                0 => "horizontal",
                1 => "vertical",
                _ => "four-screen",
            },
        )
        .meta("battery", if h[6] & 2 != 0 { "yes" } else { "no" });
    if !clean {
        doc = doc.note("bytes 12 to 15 are not zero (an old dump's signature): only the mapper's low half is read");
    }
    if trainer != 0 {
        doc = doc.meta("trainer", "512 bytes");
    }
    if clean && h[7] & 3 != 0 {
        doc = doc.meta("console", ["", "Vs. System", "PlayChoice-10", "extended type"][usize::from(h[7] & 3)]);
    }
    if nes2 {
        let ram = |n: u8| if n == 0 { String::new() } else { util::size(64 << n) };
        doc = doc.meta("submapper", (h[8] >> 4).to_string());
        doc = kv(doc, "program ram", ram(h[10] & 0x0f));
        doc = kv(doc, "save ram", ram(h[10] >> 4));
        doc = kv(doc, "character ram", ram(h[11] & 0x0f));
        doc = doc.meta("tv system", ["NTSC", "PAL", "NTSC and PAL", "Dendy"][usize::from(h[12] & 3)]);
    } else if clean && h[9] & 1 != 0 {
        doc = doc.meta("tv system", "PAL");
    }
    let doc = lead(doc, &["NES", &format!("{} PRG", util::size(prg)), &format!("mapper {mapper}")]);
    let mut sections = vec![part("header", 0, 16, if nes2 { "NES 2.0" } else { "iNES" })];
    let mut at = 16;
    for (name, len) in [("trainer", trainer), ("program ROM", prg), ("character ROM", chr)] {
        if len != 0 {
            sections.push(part(name, at, len, ""));
            at = at.saturating_add(len);
        }
    }
    if src.size > at {
        sections.push(part("after the ROMs", at, src.size - at, ""));
    }
    Some(parts(doc, src, sections))
}

/// A UNIF file: its board's name, and its chunks.
pub(super) fn unif(src: &Src) -> Option<Doc> {
    let b = &src.head;
    get(b, 0, 32).filter(|h| h.starts_with(b"UNIF"))?;
    let mut doc = src.doc("unif").meta("system", "NES (UNIF)").meta("revision", le32(b, 4)?.to_string());
    let (mut at, mut sections, mut board, mut name) = (32usize, Vec::new(), String::new(), String::new());
    while let (Some(id), Some(len)) = (get(b, at, 4), le32(b, at + 4)) {
        if sections.len() >= 4096 {
            break;
        }
        let id = ascii(id);
        let data = get(b, at + 8, usize::try_from(len).ok()?.min(b.len().saturating_sub(at + 8))).unwrap_or(&[]);
        let first = data.first().copied().unwrap_or(255);
        let note = match id.as_str() {
            "MAPR" => {
                board = ascii(data);
                board.clone()
            }
            "NAME" => {
                name = ascii(data);
                name.clone()
            }
            "READ" | "DINF" => ascii(&data[..data.len().min(100)]),
            "TVCI" => ["NTSC", "PAL", "NTSC and PAL"].get(usize::from(first)).unwrap_or(&"").to_string(),
            "BATR" => "battery".into(),
            "MIRR" => [
                "horizontal",
                "vertical",
                "one screen (page 0)",
                "one screen (page 1)",
                "four-screen",
                "mapper-controlled",
            ]
            .get(usize::from(first))
            .unwrap_or(&"")
            .to_string(),
            _ if id.starts_with("PRG") => "program ROM".into(),
            _ if id.starts_with("CHR") => "character ROM".into(),
            _ => String::new(),
        };
        sections.push(part(&id, at as u64 + 8, len, &note));
        at = at.checked_add(8)?.checked_add(usize::try_from(len).ok()?)?;
    }
    doc = kv(doc, "name", name.clone());
    doc = kv(doc, "board", board.clone());
    doc = doc.meta("chunks", sections.len().to_string());
    Some(parts(lead(doc, &[&name, &board]), src, sections))
}

/// A Famicom Disk System image: each side's disk header, and the files
/// its blocks hold.
pub(super) fn fds(src: &Src) -> Option<Doc> {
    const SIDE: usize = 65500;
    let b = &src.head;
    let skip = if b.starts_with(b"FDS\x1a") { 16 } else { 0 };
    get(b, skip, 56).filter(|h| h.starts_with(b"\x01*NINTENDO-HVC*"))?;
    let sides = (b.len() - skip).div_ceil(SIDE).min(64);
    let mut doc = src.doc("fds").meta("system", "Famicom Disk System");
    doc = doc.meta("header", if skip != 0 { "fwNES (16 bytes)" } else { "none: bare disk sides" });
    if skip != 0 {
        doc = doc.meta("sides in header", b[4].to_string());
    }
    doc = doc.meta("sides", sides.to_string());
    let h = &b[skip..];
    let name = ascii(&h[16..19]);
    doc = kv(doc, "game name", name.clone());
    doc = doc.meta("maker code", format!("0x{:02X}", h[15])).meta("version", h[20].to_string());
    // The date is BCD; its year counts from the Showa era's 1925.
    let bcd = |c: u8| (c >> 4 < 10 && c & 15 < 10).then(|| u32::from(c >> 4) * 10 + u32::from(c & 15));
    if let (Some(y), Some(m), Some(d)) = (bcd(h[31]), bcd(h[32]), bcd(h[33]))
        && (1..=12).contains(&m)
        && (1..=31).contains(&d)
    {
        doc = doc.meta("made", format!("{}-{m:02}-{d:02}", 1925 + y));
    }
    let mut files = Members::default();
    for side in 0..sides {
        let Some(s) = get(b, skip + side * SIDE, SIDE.min(b.len() - skip - side * SIDE)) else { break };
        if s.len() < 56 || !s.starts_with(b"\x01*NINTENDO-HVC*") {
            continue;
        }
        let label = format!("disk {} side {}", u32::from(s[22]) + 1, if s[21] == 0 { "A" } else { "B" });
        // Block 2 counts the files; blocks 3 and 4 are a file's header and data.
        let mut at = 56;
        let Some(count) = get(s, at, 2).filter(|c| c[0] == 2).map(|c| c[1]) else { continue };
        at += 2;
        for _ in 0..count {
            let Some(f) = get(s, at, 16).filter(|f| f[0] == 3) else { break };
            let size = usize::from(u16::from_le_bytes([f[13], f[14]]));
            let kind = ["program", "characters", "name table"].get(usize::from(f[15])).copied().unwrap_or("data");
            files.push(format!("{label}/{}", ascii(&f[3..11])), size as u64, size as u64, kind);
            at += 16 + 1 + size;
        }
    }
    let doc = lead(doc, &[&name, &util::counted(sides, "side", "sides")]);
    Some(files.listed(doc, ("file", "files")))
}

/// A SNES header found in a ROM: where, under which mapping, and how
/// much speaks for it.
pub(super) struct Snes {
    /// The copier header's length before the ROM (0 or 512).
    skip: usize,
    /// The header's offset in the file.
    at: usize,
    map: &'static str,
    /// The checksum and its complement agree.
    pub pair: bool,
    /// What else fits (at most 5): the mapping byte, the title, the
    /// size, the reset vector.
    pub points: u32,
}

/// The likeliest SNES header of `b`: at the LoROM, HiROM or ExHiROM
/// place, with or without a copier's 512 bytes before the ROM.
pub(super) fn snes_header(b: &[u8]) -> Option<Snes> {
    let mut best: Option<Snes> = None;
    for skip in [0usize, 512] {
        for (base, map, kinds) in
            [(0x7fc0usize, "LoROM", &[0u8, 2, 3][..]), (0xffc0, "HiROM", &[1][..]), (0x40ffc0, "ExHiROM", &[5][..])]
        {
            let at = base + skip;
            let Some(h) = get(b, at, 0x40) else { continue };
            let pair = u16::from_le_bytes([h[0x1c], h[0x1d]]) ^ u16::from_le_bytes([h[0x1e], h[0x1f]]) == 0xffff;
            let mut points = 0;
            if h[0x15] & 0xe0 == 0x20 && kinds.contains(&(h[0x15] & 0x0f)) {
                points += 2;
            }
            points += u32::from(h[..21].iter().all(|c| matches!(c, 0x20..=0x7e | 0xa1..=0xdf)));
            points += u32::from((7..=13).contains(&h[0x17]));
            points += u32::from(u16::from_le_bytes([h[0x3c], h[0x3d]]) >= 0x8000);
            let rank = |pair: bool, points: u32| u32::from(pair) * 4 + points;
            if best.as_ref().is_none_or(|s| rank(pair, points) > rank(s.pair, s.points)) {
                best = Some(Snes { skip, at, map, pair, points });
            }
        }
    }
    best.filter(|s| s.pair || s.points >= 4)
}

/// The sum a SNES ROM's checksum holds: every byte, a ROM that is no
/// power of two long mirrored up to the next one.
fn snes_sum(d: &[u8]) -> u32 {
    let plain = |d: &[u8]| d.iter().fold(0u32, |s, c| s.wrapping_add(u32::from(*c)));
    if d.is_empty() || d.len().is_power_of_two() {
        return plain(d);
    }
    let whole = 1usize << d.len().ilog2();
    let rest = &d[whole..];
    let times = (whole / rest.len().next_power_of_two()) as u32;
    plain(&d[..whole]).wrapping_add(snes_sum(rest).wrapping_mul(times))
}

/// A SNES ROM: its header, wherever the mapping puts it.
pub(super) fn snes(src: &Src) -> Option<Doc> {
    const REGIONS: [&str; 18] = [
        "Japan",
        "North America",
        "Europe",
        "Scandinavia",
        "Finland",
        "Denmark",
        "France",
        "Netherlands",
        "Spain",
        "Germany",
        "Italy",
        "China",
        "Indonesia",
        "South Korea",
        "",
        "Canada",
        "Brazil",
        "Australia",
    ];
    const CHIPS: [&str; 6] = ["DSP", "Super FX", "OBC1", "SA-1", "S-DD1", "S-RTC"];
    let b = &src.head;
    let s = snes_header(b)?;
    let h = get(b, s.at, 0x40)?;
    let (title, _) = sjis(&h[..21]);
    let mut doc = src.doc("snes").meta("system", "SNES");
    doc = kv(doc, "title", title.clone());
    doc = doc.meta("mapping", if h[0x15] & 0x10 != 0 { format!("{}, fast", s.map) } else { s.map.to_string() });
    doc = doc.meta("copier header", if s.skip != 0 { "512 bytes" } else { "none" });
    let kind = h[0x16];
    let mut cart = match kind & 0x0f {
        0 => "ROM",
        1 => "ROM + RAM",
        2 => "ROM + RAM + battery",
        3 => "ROM + coprocessor",
        4 => "ROM + coprocessor + RAM",
        5 => "ROM + coprocessor + RAM + battery",
        6 => "ROM + coprocessor + battery",
        _ => "",
    }
    .to_string();
    if kind & 0x0f >= 3
        && let Some(chip) = CHIPS.get(usize::from(kind >> 4))
    {
        cart = cart.replace("coprocessor", chip);
    }
    doc = doc.meta("cartridge", if cart.is_empty() { format!("type 0x{kind:02X}") } else { cart });
    if h[0x17] <= 16 {
        doc = doc.meta("rom size", util::size(1024 << h[0x17]));
    }
    doc = doc.meta("ram size", if (1..=16).contains(&h[0x18]) { util::size(1024 << h[0x18]) } else { "none".into() });
    let region = REGIONS.get(usize::from(h[0x19])).copied().unwrap_or("");
    doc = kv(doc, "region", region);
    // Developer 0x33 means the newer header: a maker and a game code
    // in the 16 bytes before this one.
    if h[0x1a] == 0x33 {
        if let Some(x) = get(b, s.at - 16, 6).filter(|x| printable(x)) {
            doc = doc.meta("maker code", maker(&ascii(&x[..2]))).meta("game code", ascii(&x[2..]));
        }
    } else {
        doc = doc.meta("developer id", format!("0x{:02X}", h[0x1a]));
    }
    doc = doc.meta("version", format!("1.{}", h[0x1b]));
    let (not, sum) = (u16::from_le_bytes([h[0x1c], h[0x1d]]), u16::from_le_bytes([h[0x1e], h[0x1f]]));
    doc = doc.meta("checksum complement", format!("0x{not:04X} ({})", valid(s.pair)));
    doc = if src.whole() {
        doc.meta("checksum", checked(u64::from(sum), u64::from(snes_sum(&b[s.skip..]) & 0xffff), 4))
    } else {
        doc.meta("checksum", format!("0x{sum:04X}"))
    };
    Some(lead(doc, &[&title, s.map, region]))
}

/// The logo every Game Boy cartridge must carry at 0x104.
const GB_LOGO: [u8; 48] = [
    0xce, 0xed, 0x66, 0x66, 0xcc, 0x0d, 0x00, 0x0b, 0x03, 0x73, 0x00, 0x83, 0x00, 0x0c, 0x00, 0x0d, 0x00, 0x08, 0x11,
    0x1f, 0x88, 0x89, 0x00, 0x0e, 0xdc, 0xcc, 0x6e, 0xe6, 0xdd, 0xdd, 0xd9, 0x99, 0xbb, 0xbb, 0x67, 0x63, 0x6e, 0x0e,
    0xec, 0xcc, 0xdd, 0xdc, 0x99, 0x9f, 0xbb, 0xb9, 0x33, 0x3e,
];

/// Whether the Game Boy logo is where the boot ROM looks for it.
pub(super) fn gb_logo(b: &[u8]) -> bool {
    get(b, 0x104, 48) == Some(&GB_LOGO)
}

/// The Game Boy header checksum the bytes 0x134 to 0x14C give.
pub(super) fn gb_header_sum(b: &[u8]) -> Option<u8> {
    Some(get(b, 0x134, 0x19)?.iter().fold(0u8, |x, c| x.wrapping_sub(*c).wrapping_sub(1)))
}

/// A Game Boy or Game Boy Color ROM.
pub(super) fn gb(src: &Src) -> Option<Doc> {
    const CARTS: [(u8, &str); 28] = [
        (0x00, "ROM only"),
        (0x01, "MBC1"),
        (0x02, "MBC1 + RAM"),
        (0x03, "MBC1 + RAM + battery"),
        (0x05, "MBC2"),
        (0x06, "MBC2 + battery"),
        (0x08, "ROM + RAM"),
        (0x09, "ROM + RAM + battery"),
        (0x0b, "MMM01"),
        (0x0c, "MMM01 + RAM"),
        (0x0d, "MMM01 + RAM + battery"),
        (0x0f, "MBC3 + timer + battery"),
        (0x10, "MBC3 + timer + RAM + battery"),
        (0x11, "MBC3"),
        (0x12, "MBC3 + RAM"),
        (0x13, "MBC3 + RAM + battery"),
        (0x19, "MBC5"),
        (0x1a, "MBC5 + RAM"),
        (0x1b, "MBC5 + RAM + battery"),
        (0x1c, "MBC5 + rumble"),
        (0x1d, "MBC5 + rumble + RAM"),
        (0x1e, "MBC5 + rumble + RAM + battery"),
        (0x20, "MBC6"),
        (0x22, "MBC7 + sensor + rumble + RAM + battery"),
        (0xfc, "Pocket Camera"),
        (0xfd, "Bandai TAMA5"),
        (0xfe, "HuC3"),
        (0xff, "HuC1 + RAM + battery"),
    ];
    let b = &src.head;
    let h = get(b, 0, 0x150)?;
    let logo = gb_logo(b);
    let sum = gb_header_sum(b)?;
    // Without the logo, only a header whose checksum holds is believed.
    if !logo && (sum != h[0x14d] || h[0x134..0x150].iter().all(|c| *c == h[0x134])) {
        return None;
    }
    let cgb = h[0x143];
    let system = match cgb {
        0xc0 => "Game Boy Color",
        0x80 => "Game Boy (Color enhanced)",
        _ => "Game Boy",
    };
    let title = ascii(&h[0x134..if cgb & 0x80 != 0 { 0x13f } else { 0x144 }]);
    let mut doc = src.doc("gb").meta("system", system);
    doc = kv(doc, "title", title.clone());
    if cgb & 0x80 != 0 && printable(&h[0x13f..0x143]) {
        doc = doc.meta("manufacturer code", ascii(&h[0x13f..0x143]));
    }
    let cart =
        CARTS.iter().find(|c| c.0 == h[0x147]).map_or_else(|| format!("type 0x{:02X}", h[0x147]), |c| c.1.into());
    doc = doc.meta("cartridge", cart.clone());
    if h[0x148] <= 8 {
        doc = doc.meta("rom size", util::size(32768 << h[0x148]));
    }
    if let Some(kb) = [0u64, 0, 8, 32, 128, 64].get(usize::from(h[0x149])) {
        doc = doc.meta("ram size", if *kb == 0 { "none".to_string() } else { util::size(kb * 1024) });
    }
    doc = doc.meta("super game boy", if h[0x146] == 3 { "supported" } else { "no" });
    doc = doc.meta("destination", if h[0x14a] == 0 { "Japan" } else { "overseas" });
    doc = doc.meta(
        "licensee",
        if h[0x14b] == 0x33 { maker(&ascii(&h[0x144..0x146])) } else { maker(&format!("{:02X}", h[0x14b])) },
    );
    doc = doc.meta("version", h[0x14c].to_string());
    doc = doc.meta("logo", valid(logo));
    doc = doc.meta("header checksum", checked(u64::from(h[0x14d]), u64::from(sum), 2));
    let stored = u16::from_be_bytes([h[0x14e], h[0x14f]]);
    doc = if src.whole() {
        let all = sum16(b).wrapping_sub(u16::from(h[0x14e])).wrapping_sub(u16::from(h[0x14f]));
        doc.meta("global checksum", checked(u64::from(stored), u64::from(all), 4))
    } else {
        doc.meta("global checksum", format!("0x{stored:04X}"))
    };
    Some(lead(doc, &[system, &title, &cart]))
}

/// The Game Boy Advance header check the bytes 0xA0 to 0xBC give.
pub(super) fn gba_sum(b: &[u8]) -> Option<u8> {
    Some(get(b, 0xa0, 0x1d)?.iter().fold(0u8, |x, c| x.wrapping_sub(*c)).wrapping_sub(0x19))
}

/// A Game Boy Advance ROM.
pub(super) fn gba(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let h = get(b, 0, 0xc0)?;
    let sum = gba_sum(b)?;
    if h[0xb2] != 0x96 && (sum != h[0xbd] || h[0xa0..0xc0].iter().all(|c| *c == 0)) {
        return None;
    }
    let (title, code) = (ascii(&h[0xa0..0xac]), ascii(&h[0xac..0xb0]));
    let region = region(h[0xaf]);
    let mut doc = src.doc("gba").meta("system", "Game Boy Advance");
    doc = kv(doc, "title", title.clone());
    doc = kv(doc, "game code", code);
    doc = kv(doc, "region", region);
    doc = kv(doc, "maker code", maker(&ascii(&h[0xb0..0xb2])));
    doc = doc.meta("version", h[0xbc].to_string());
    doc = doc.meta("fixed byte", valid(h[0xb2] == 0x96));
    doc = doc.meta("header checksum", checked(u64::from(h[0xbd]), u64::from(sum), 2));
    Some(lead(doc, &[&title, region]))
}

/// CRC-16 as the DS header uses it (reflected 0xA001, from 0xFFFF).
pub(super) fn crc16(b: &[u8]) -> u16 {
    b.iter().fold(0xffff, |mut crc, c| {
        crc ^= u16::from(*c);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { crc >> 1 ^ 0xa001 } else { crc >> 1 };
        }
        crc
    })
}

/// A Nintendo DS ROM: its header, and its banner — the icon drawn, the
/// titles in each language.
pub(super) fn nds(src: &Src) -> Option<Doc> {
    const LANGS: [&str; 8] = ["Japanese", "English", "French", "German", "Italian", "Spanish", "Chinese", "Korean"];
    let b = &src.head;
    let h = get(b, 0, 0x160)?;
    let (stored, crc) = (le(h, 0x15e, 2)?, u64::from(crc16(&h[..0x15e])));
    if h[0x15c..0x15e] != [0x56, 0xcf] && stored != crc {
        return None;
    }
    let system = match h[0x12] {
        2 => "Nintendo DS (DSi enhanced)",
        3 => "Nintendo DSi",
        _ => "Nintendo DS",
    };
    let (title, code) = (ascii(&h[..12]), ascii(&h[12..16]));
    let region = region(h[15]);
    let mut doc = src.doc("nds").meta("system", system);
    doc = kv(doc, "title", title.clone());
    doc = kv(doc, "game code", code);
    doc = kv(doc, "region", region);
    doc = kv(doc, "maker code", maker(&ascii(&h[16..18])));
    if h[0x14] <= 16 {
        doc = doc.meta("capacity", util::size(131_072 << h[0x14]));
    }
    doc = doc.meta("version", h[0x1e].to_string());
    let mut sections = vec![part("header", 0, le32(h, 0x84)?, "")];
    for (name, at) in [("ARM9 program", 0x20), ("ARM7 program", 0x30)] {
        let (off, entry, size) = (le32(h, at)?, le32(h, at + 4)?, le32(h, at + 12)?);
        doc = doc.meta(name.to_lowercase(), format!("{} at 0x{off:X}, entry 0x{entry:08X}", util::size(size)));
        sections.push(part(name, off, size, &format!("entry 0x{entry:08X}")));
    }
    sections.push(part("file name table", le32(h, 0x40)?, le32(h, 0x44)?, ""));
    sections.push(part(
        "file allocation table",
        le32(h, 0x48)?,
        le32(h, 0x4c)?,
        &format!("{} files", le32(h, 0x4c)? / 8),
    ));
    doc = doc.meta("used rom size", util::size(le32(h, 0x80)?));
    doc = doc.meta("logo checksum", checked(le(h, 0x15c, 2)?, u64::from(crc16(&h[0xc0..0x15c])), 4));
    doc = doc.meta("header checksum", checked(stored, crc, 4));
    let doc = lead(doc, &[&title, region]);
    // The banner: a version, its checksum, a 32×32 icon of 4×4 tiles
    // at 4 bits a pixel, 16 colours, then one title per language.
    let at = usize::try_from(le32(h, 0x68)?).ok()?;
    let Some(banner) = get(b, at, 0x840).filter(|_| at != 0) else {
        return Some(parts(doc, src, sections));
    };
    let version = le(banner, 0, 2)?;
    let mut doc = doc.meta("banner checksum", checked(le(banner, 2, 2)?, u64::from(crc16(&banner[0x20..])), 4));
    let langs = match version {
        2 => 7,
        3.. => 8,
        _ => 6,
    };
    for (i, lang) in LANGS.iter().enumerate().take(langs) {
        if let Some(t) = get(b, at + 0x240 + i * 0x100, 0x100) {
            let t = utf16(t, true).replace('\n', " / ");
            doc = kv(doc, &format!("title ({lang})"), t);
        }
    }
    let palette: Vec<[u8; 4]> = banner[0x220..0x240]
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let v = u16::from_le_bytes([c[0], c[1]]);
            let up = |c: u16| ((c & 31) << 3 | (c & 31) >> 2) as u8;
            // Colour 0 is the transparent one.
            [up(v), up(v >> 5), up(v >> 10), if i == 0 { 0 } else { 255 }]
        })
        .collect();
    let mut rgba = vec![0u8; 32 * 32 * 4];
    for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i % 32, i / 32);
        let byte = banner[0x20 + (y / 8 * 4 + x / 8) * 32 + y % 8 * 4 + x % 8 / 2];
        px.copy_from_slice(&palette[usize::from(if x % 2 == 0 { byte & 15 } else { byte >> 4 })]);
    }
    match picture(32, 32, &rgba, 8) {
        Some(icon) => Some(doc.meta("icon", "32×32, 16 colours, from the banner").body(icon)),
        None => Some(parts(doc, src, sections)),
    }
}

/// A 3DS cartridge image (NCSD): its partitions, and the first one's
/// product code.
pub(super) fn ncsd(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let h = get(b, 0x100, 0x100).filter(|h| h.starts_with(b"NCSD"))?;
    let unit = 0x200u64;
    let mut doc = src.doc("n3ds").meta("system", "Nintendo 3DS");
    doc = doc.meta("image size", util::size(le32(h, 4)? * unit));
    doc = doc.meta("title id", format!("{:016X}", le(h, 8, 8)?));
    const NAMES: [&str; 8] =
        ["game", "manual", "download play", "partition 4", "partition 5", "partition 6", "New 3DS update", "update"];
    let mut sections = vec![part("NCSD header", 0, 0x200, "")];
    let mut product = String::new();
    for (i, name) in NAMES.iter().enumerate() {
        let (off, size) = (le32(h, 0x20 + i * 8)? * unit, le32(h, 0x24 + i * 8)? * unit);
        if size == 0 {
            continue;
        }
        let code = src.at(off + 0x100, 0x100).filter(|n| n.starts_with(b"NCCH")).map(|n| ascii(&n[0x50..0x60]));
        if i == 0 {
            product = code.clone().unwrap_or_default();
        }
        sections.push(part(name, off, size, &code.unwrap_or_default()));
    }
    doc = kv(doc, "product code", product.clone());
    doc = doc.meta("partitions", (sections.len() - 1).to_string());
    Some(parts(lead(doc, &[&product]), src, sections))
}

/// A 3DS content container (NCCH): its ids, and its regions.
pub(super) fn ncch(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let h = get(b, 0x100, 0x100).filter(|h| h.starts_with(b"NCCH"))?;
    let unit = 0x200u64;
    let product = ascii(&h[0x50..0x60]);
    let flags = &h[0x88..0x90];
    let mut doc = src.doc("ncch").meta("system", "Nintendo 3DS");
    doc = kv(doc, "product code", product.clone());
    doc = doc.meta("title id", format!("{:016X}", le(h, 0x18, 8)?));
    doc = doc.meta("partition id", format!("{:016X}", le(h, 8, 8)?));
    doc = kv(doc, "maker code", maker(&ascii(&h[0x10..0x12])));
    doc = doc.meta("content size", util::size(le32(h, 4)? * unit));
    doc = doc.meta("content", if flags[5] & 2 != 0 { "executable" } else { "data" });
    doc = doc.meta("encrypted", if flags[7] & 4 != 0 { "no" } else { "yes" });
    let mut sections = vec![part("NCCH header", 0, 0x200, "")];
    let exheader = le32(h, 0x80)?;
    if exheader != 0 {
        sections.push(part("extended header", 0x200, exheader, ""));
    }
    for (name, at) in [("plain region", 0x90), ("logo", 0x98), ("ExeFS", 0xa0), ("RomFS", 0xb0)] {
        let (off, size) = (le32(h, at)? * unit, le32(h, at + 4)? * unit);
        if size != 0 {
            sections.push(part(name, off, size, ""));
        }
    }
    Some(parts(lead(doc, &[&product]), src, sections))
}

/// A CIA's header fields when `b` opens with one: the lengths of its
/// certificate chain, ticket, title metadata, meta and content.
pub(super) fn cia_header(b: &[u8]) -> Option<[u64; 5]> {
    let fixed = le32(b, 0)? == 0x2020 && le(b, 4, 4)? == 0 && le32(b, 8)? == 0xa00;
    fixed.then_some([le32(b, 8)?, le32(b, 12)?, le32(b, 16)?, le32(b, 20)?, le(b, 24, 8)?])
}

/// A CIA (an installable 3DS title): its parts, and the title id its
/// metadata names.
pub(super) fn cia(src: &Src) -> Option<Doc> {
    let [cert, ticket, tmd, meta, content] = cia_header(&src.head)?;
    let align = |n: u64| n.div_ceil(64) * 64;
    let mut doc = src.doc("cia").meta("system", "Nintendo 3DS");
    let mut sections = vec![part("header", 0, 0x2020, "")];
    let mut at = align(0x2020);
    let mut tmd_at = 0;
    for (name, len) in
        [("certificate chain", cert), ("ticket", ticket), ("title metadata", tmd), ("content", content), ("meta", meta)]
    {
        if len != 0 {
            if name == "title metadata" {
                tmd_at = at;
            }
            sections.push(part(name, at, len, ""));
            at = align(at.checked_add(len)?);
        }
    }
    // Behind an RSA-2048 signature (type 0x10004) the metadata's own
    // header starts 0x140 in: the title id, its version, its contents.
    let mut id = String::new();
    if let Some(t) = src.at(tmd_at, 0x1e4).filter(|t| tmd_at != 0 && be32(t, 0) == Some(0x10004)) {
        id = format!("{:016X}", be(&t, 0x18c, 8)?);
        doc = doc.meta("title id", id.clone());
        doc = doc.meta("title version", be(&t, 0x1dc, 2)?.to_string());
        doc = doc.meta("contents", be(&t, 0x1de, 2)?.to_string());
    }
    doc = doc.meta("content size", util::size(content));
    Some(parts(lead(doc, &[&id]), src, sections))
}

/// How a Nintendo 64 dump orders its bytes: the unit to reverse (1 is
/// none) and its name, by the header's first word.
pub(super) fn n64_order(b: &[u8]) -> Option<(usize, &'static str)> {
    match b.get(..4)? {
        [0x80, 0x37, 0x12, 0x40] => Some((1, "big-endian (.z64)")),
        [0x37, 0x80, 0x40, 0x12] => Some((2, "byte-swapped (.v64)")),
        [0x40, 0x12, 0x37, 0x80] => Some((4, "little-endian (.n64)")),
        _ => None,
    }
}

/// A Nintendo 64 ROM, its bytes put in order first.
pub(super) fn n64(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let (unit, order) = n64_order(b)?;
    let boot = &b[..b.len().min(0x1000) / 4 * 4];
    let h: Vec<u8> = boot.chunks(unit).flat_map(|c| c.iter().rev().copied()).collect();
    get(&h, 0, 0x40)?;
    let (title, code) = (ascii(&h[0x20..0x34]), ascii(&h[0x3b..0x3f]));
    let region = region(h[0x3e]);
    let mut doc = src.doc("n64").meta("system", "Nintendo 64").meta("byte order", order);
    doc = kv(doc, "title", title.clone());
    doc = kv(doc, "game code", code);
    doc = kv(doc, "region", region);
    doc = doc.meta("version", format!("1.{}", h[0x3f]));
    doc = doc.meta("entry point", format!("0x{:08X}", be32(&h, 8)?));
    doc = doc.meta("crc 1", format!("0x{:08X} (as stored)", be32(&h, 0x10)?));
    doc = doc.meta("crc 2", format!("0x{:08X} (as stored)", be32(&h, 0x14)?));
    // The boot code (0x40 to 0x1000) is the lockout chip's partner:
    // its CRC-32 names the chip.
    if h.len() == 0x1000 {
        let mut crc = flate2::Crc::new();
        crc.update(&h[0x40..]);
        let cic = match crc.sum() {
            0x6170_a4a1 => "6101",
            0x90bb_6cb5 => "6102",
            0x0b05_0ee0 => "6103",
            0x98bc_2c86 => "6105",
            0xacc8_580a => "6106",
            _ => "",
        };
        doc = kv(
            doc,
            "lockout chip",
            if cic.is_empty() { String::new() } else { format!("CIC-NUS-{cic} (by its boot code)") },
        );
        doc = doc.meta("boot code crc-32", format!("0x{:08X}", crc.sum()));
    }
    Some(lead(doc, &[&title, region]))
}

/// A Virtual Boy ROM: its header sits 0x220 before the end.
pub(super) fn vboy(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let h = get(b, b.len().checked_sub(0x220)?, 0x20).filter(|_| src.whole())?;
    // No signature: a title, a maker and a game code that are text.
    if !printable(&h[0x19..0x1f]) || h[..20].iter().all(|c| *c == h[0]) {
        return None;
    }
    let (title, _) = sjis(&h[..20]);
    let mut doc = src.doc("vboy").meta("system", "Virtual Boy");
    doc = kv(doc, "title", title.clone());
    doc = doc.meta("maker code", maker(&ascii(&h[0x19..0x1b]))).meta("game code", ascii(&h[0x1b..0x1f]));
    doc = kv(doc, "region", region(h[0x1e]));
    doc = doc.meta("version", format!("1.{}", h[0x1f]));
    Some(lead(doc, &[&title]))
}

/// A Pokémon Mini ROM.
pub(super) fn pokemini(src: &Src) -> Option<Doc> {
    let b = &src.head;
    let h = get(b, 0x2100, 0xd0).filter(|h| h.starts_with(b"MN") && h[0xa4..0xac] == *b"NINTENDO")?;
    let (title, _) = sjis(&h[0xb0..0xbc]);
    let mut doc = src.doc("pokemini").meta("system", "Pokémon Mini");
    doc = kv(doc, "title", title.clone());
    doc = kv(doc, "game code", ascii(&h[0xac..0xb0]));
    doc = kv(doc, "region", region(h[0xaf]));
    Some(lead(doc, &[&title]))
}

#[cfg(test)]
mod tests {
    use super::super::tests::cuts;
    use super::*;
    use crate::game::probe::{meta, pixels, view};
    use crate::schema::Body;

    fn put(b: &mut [u8], at: usize, v: &[u8]) {
        b[at..at + v.len()].copy_from_slice(v);
    }

    #[test]
    fn a_nes_rom_says_its_mapper_and_parts() {
        let mut b = b"NES\x1a\x02\x01\x13\x00\0\0\0\0\0\0\0\0".to_vec();
        b.extend(vec![0xea; 2 * 16384 + 8192]);
        let (id, doc) = view("a.nes", &b);
        assert_eq!(id, "nes");
        assert_eq!(doc.summary, "NES ROM · NES · 32.0 KB PRG · mapper 1");
        assert_eq!(meta(&doc, "mapper"), "1 (MMC1)");
        assert_eq!(meta(&doc, "battery"), "yes");
        let Body::Sections { sections } = &doc.body else { panic!() };
        assert_eq!(
            (sections[2].name.as_str(), sections[2].offset, sections[2].size),
            ("character ROM", 16 + 32768, 8192)
        );
        assert!(doc.notes.is_empty(), "{:?}", doc.notes);
        // NES 2.0: mapper 256 + 4, exponent sizes; a short file is said cut.
        let (_, doc) = view("b.nes", b"NES\x1a\x01\x01\x40\x08\x01\x00\x07\0\x01\0\0\0");
        assert_eq!(meta(&doc, "mapper"), "260");
        assert_eq!(meta(&doc, "program ram"), "8.0 KB");
        assert_eq!(meta(&doc, "tv system"), "PAL");
        assert!(doc.notes[0].contains("cut"), "{:?}", doc.notes);
        // A ripper's signature leaves only the low mapper nibble.
        assert_eq!(meta(&view("c.nes", b"NES\x1a\x01\x00\x40DiskDude!").1, "mapper"), "4 (MMC3)");
        assert_eq!(view("noname", &b).0, "nes");
        cuts("a.nes", &b);
    }

    #[test]
    fn a_unif_file_lists_its_chunks() {
        let mut b = b"UNIF\x07\0\0\0".to_vec();
        b.resize(32, 0);
        for (id, data) in
            [(b"MAPR", &b"NES-NROM-128\0"[..]), (b"NAME", b"Demo\0"), (b"PRG0", &[0; 64]), (b"MIRR", &[1])]
        {
            b.extend_from_slice(id);
            b.extend((data.len() as u32).to_le_bytes());
            b.extend_from_slice(data);
        }
        let (id, doc) = view("a.unf", &b);
        assert_eq!(id, "unif");
        assert_eq!(doc.summary, "NES ROM (UNIF) · Demo · NES-NROM-128");
        let Body::Sections { sections } = &doc.body else { panic!() };
        assert_eq!(sections.len(), 4);
        assert_eq!(sections[3].note, "vertical");
        assert_eq!(view("x", &b).0, "unif");
        cuts("a.unf", &b);
    }

    #[test]
    fn a_famicom_disk_lists_its_files() {
        let mut side = vec![0u8; 65500];
        put(&mut side, 0, b"\x01*NINTENDO-HVC*\x01DEM \x00\x00\x00");
        put(&mut side, 31, &[0x61, 0x02, 0x21]);
        put(&mut side, 56, &[2, 2]);
        let mut at = 58;
        for (name, size, kind) in [(b"KYODAKU-", 5u16, 2u8), (b"MAIN    ", 300, 0)] {
            let mut f = vec![3, 0, 0];
            f.extend_from_slice(name);
            f.extend([0, 0x60]);
            f.extend(size.to_le_bytes());
            f.push(kind);
            put(&mut side, at, &f);
            side[at + 16] = 4;
            at += 17 + usize::from(size);
        }
        let mut b = b"FDS\x1a\x01".to_vec();
        b.resize(16, 0);
        b.extend(&side);
        let (id, doc) = view("a.fds", &b);
        assert_eq!(id, "fds");
        assert_eq!(doc.summary, "Famicom Disk System disk · DEM · 1 side");
        assert_eq!(meta(&doc, "made"), "1986-02-21");
        let Body::Archive { entries, .. } = &doc.body else { panic!() };
        assert_eq!(entries.len(), 2);
        assert_eq!(
            (entries[1].name.as_str(), entries[1].size, entries[1].method.as_str()),
            ("disk 1 side A/MAIN", 300, "program")
        );
        // Without the fwNES header the sides are bare.
        let (id, doc) = view("b", &side);
        assert_eq!(id, "fds");
        assert_eq!(meta(&doc, "files"), "2");
        cuts("a.fds", &b);
    }

    fn snes_rom(base: usize, mode: u8, len: usize) -> Vec<u8> {
        let mut b = vec![0u8; len];
        put(&mut b, base, b"SYNTHETIC TEST GAME  ");
        put(&mut b, base + 0x15, &[mode, 2, 9, 3, 1, 0x33, 0]);
        put(&mut b, base - 16, b"01ABCE");
        put(&mut b, base + 0x3c, &[0x00, 0x80]);
        put(&mut b, base + 0x1c, &[0xff, 0xff, 0, 0]);
        let sum = (snes_sum(&b) & 0xffff) as u16;
        put(&mut b, base + 0x1c, &(!sum).to_le_bytes());
        put(&mut b, base + 0x1e, &sum.to_le_bytes());
        b
    }

    #[test]
    fn a_snes_rom_is_found_under_each_mapping() {
        let lo = snes_rom(0x7fc0, 0x20, 0x80000);
        let (id, doc) = view("a.sfc", &lo);
        assert_eq!(id, "snes");
        assert_eq!(doc.summary, "SNES ROM · SYNTHETIC TEST GAME · LoROM · North America");
        assert_eq!(meta(&doc, "cartridge"), "ROM + RAM + battery");
        assert_eq!(meta(&doc, "ram size"), "8.0 KB");
        assert_eq!(meta(&doc, "maker code"), "01 (Nintendo)");
        assert_eq!(meta(&doc, "game code"), "ABCE");
        assert!(meta(&doc, "checksum").ends_with("(valid)"), "{}", meta(&doc, "checksum"));
        assert!(meta(&doc, "checksum complement").ends_with("(valid)"));
        // HiROM behind a copier's header, under no name at all.
        let mut hi = vec![0u8; 512];
        hi.extend(snes_rom(0xffc0, 0x31, 0x100000));
        let (id, doc) = view("noname", &hi);
        assert_eq!(id, "snes");
        assert_eq!(meta(&doc, "mapping"), "HiROM, fast");
        assert_eq!(meta(&doc, "copier header"), "512 bytes");
        assert!(meta(&doc, "checksum").ends_with("(valid)"));
        // A changed byte: the stored sum no longer holds.
        let mut bad = lo.clone();
        bad[0x100] = 9;
        assert!(meta(&view("a.sfc", &bad).1, "checksum").contains("invalid"));
        // A ROM that is no power of two long is summed mirrored.
        assert_eq!(snes_sum(&[1, 1, 1, 1, 2, 2]), 4 + 2 * 4);
        assert!(view("zero.sfc", &vec![0u8; 0x10000]).1.notes.iter().any(|n| n.contains("no SNES header")));
        cuts("a.sfc", &lo);
    }

    fn gb_rom() -> Vec<u8> {
        let mut b = vec![0u8; 0x8000];
        put(&mut b, 0x104, &GB_LOGO);
        put(&mut b, 0x134, b"TESTGAME\0\0\0ABCE\x80");
        put(&mut b, 0x144, b"01\x03\x1b\x00\x03\x01\x33\x02");
        b[0x14d] = gb_header_sum(&b).unwrap();
        let sum = sum16(&b);
        put(&mut b, 0x14e, &sum.to_be_bytes());
        b
    }

    #[test]
    fn a_game_boy_rom_has_its_three_checks_verified() {
        let b = gb_rom();
        let (id, doc) = view("a.gbc", &b);
        assert_eq!(id, "gb");
        assert_eq!(doc.summary, "Game Boy ROM · Game Boy (Color enhanced) · TESTGAME · MBC5 + RAM + battery");
        assert_eq!(meta(&doc, "licensee"), "01 (Nintendo)");
        assert_eq!(meta(&doc, "super game boy"), "supported");
        assert_eq!(meta(&doc, "ram size"), "32.0 KB");
        assert_eq!(meta(&doc, "logo"), "valid");
        assert!(meta(&doc, "header checksum").ends_with("(valid)"));
        assert!(meta(&doc, "global checksum").ends_with("(valid)"), "{}", meta(&doc, "global checksum"));
        assert_eq!(view("noname", &b).0, "gb");
        let mut bad = b.clone();
        bad[0x4000] = 1;
        let doc = view("a.gb", &bad).1;
        assert!(meta(&doc, "global checksum").contains("invalid"));
        bad[0x134] = b'X';
        // The header no longer sums: content alone does not name it.
        assert_ne!(view("noname", &bad).0, "gb");
        assert!(meta(&view("a.gb", &bad).1, "header checksum").contains("invalid"));
        cuts("a.gb", &b);
    }

    #[test]
    fn a_game_boy_advance_rom_has_its_header_verified() {
        let mut b = vec![0u8; 0x200];
        put(&mut b, 4, &[0x24, 0xff, 0xae, 0x51]);
        put(&mut b, 0xa0, b"TEST ADVANCEATSP01\x96");
        b[0xbd] = gba_sum(&b).unwrap();
        let (id, doc) = view("a.gba", &b);
        assert_eq!(id, "gba");
        assert_eq!(doc.summary, "Game Boy Advance ROM · TEST ADVANCE · Europe");
        assert_eq!(meta(&doc, "game code"), "ATSP");
        assert!(meta(&doc, "header checksum").ends_with("(valid)"));
        assert_eq!(view("noname", &b).0, "gba");
        b[0xa0] = b'B';
        assert!(meta(&view("a.gba", &b).1, "header checksum").contains("invalid"));
        assert_ne!(view("noname", &b).0, "gba");
        cuts("a.gba", &b);
    }

    fn nds_rom() -> Vec<u8> {
        let mut b = vec![0u8; 0x2000];
        put(&mut b, 0, b"TESTDS\0\0\0\0\0\0ATDE01");
        b[0x14] = 7;
        for (at, v) in [(0x20u32, 0x200u32), (0x24, 0x0200_0000), (0x2c, 0x100), (0x30, 0x300), (0x34, 0x0238_0000)] {
            put(&mut b, at as usize, &v.to_le_bytes());
        }
        put(&mut b, 0x3c, &0x80u32.to_le_bytes());
        put(&mut b, 0x68, &0x1000u32.to_le_bytes());
        put(&mut b, 0x80, &0x2000u32.to_le_bytes());
        put(&mut b, 0x84, &0x4000u32.to_le_bytes());
        put(&mut b, 0x15c, &[0x56, 0xcf]);
        let crc = crc16(&b[..0x15e]);
        put(&mut b, 0x15e, &crc.to_le_bytes());
        // The banner: tile 0 all colour 1 (red), tile 15 colour 2
        // (blue), the icon's first pixel colour 3 (green).
        let at = 0x1000;
        b[at] = 1;
        put(&mut b, at + 0x20, &[0x11; 32]);
        put(&mut b, at + 0x20 + 15 * 32, &[0x22; 32]);
        b[at + 0x20] = 0x13;
        put(&mut b, at + 0x220, &[0, 0, 0x1f, 0, 0x00, 0x7c, 0xe0, 0x03]);
        for (i, t) in ["Tesuto", "Test\nGame"].iter().enumerate() {
            let w: Vec<u8> = t.encode_utf16().flat_map(u16::to_le_bytes).collect();
            put(&mut b, at + 0x240 + i * 0x100, &w);
        }
        let crc = crc16(&b[at + 0x20..at + 0x840]);
        put(&mut b, at + 2, &crc.to_le_bytes());
        b
    }

    #[test]
    fn a_ds_rom_draws_its_banner_icon() {
        let b = nds_rom();
        let (id, doc) = view("a.nds", &b);
        assert_eq!(id, "nds");
        assert_eq!(doc.summary, "Nintendo DS ROM · TESTDS · North America");
        assert_eq!(meta(&doc, "capacity"), "16.0 MB");
        assert_eq!(meta(&doc, "title (English)"), "Test / Game");
        assert_eq!(meta(&doc, "arm9 program"), "256 B at 0x200, entry 0x02000000");
        for k in ["header checksum", "banner checksum"] {
            assert!(meta(&doc, k).ends_with("(valid)"), "{k}: {}", meta(&doc, k));
        }
        crate::game::probe::keep_png(&doc, "nds-icon");
        let (w, h, px) = pixels(&doc);
        assert_eq!((w, h), (256, 256));
        let at = |x: usize, y: usize| px[(y * 256 + x) * 4..][..4].to_vec();
        assert_eq!(at(0, 0), [0, 255, 0, 255]);
        assert_eq!(at(8, 0), [255, 0, 0, 255]);
        assert_eq!(at(255, 255), [0, 0, 255, 255]);
        assert_eq!(at(100, 100)[3], 0);
        assert_eq!(view("noname", &b).0, "nds");
        // No banner: the header's parts are the view.
        let mut bare = b.clone();
        put(&mut bare, 0x68, &[0; 4]);
        let crc = crc16(&bare[..0x15e]);
        put(&mut bare, 0x15e, &crc.to_le_bytes());
        assert!(matches!(view("a.nds", &bare).1.body, Body::Sections { .. }));
        cuts("a.nds", &b);
    }

    #[test]
    fn the_3ds_containers_say_their_ids() {
        let mut ncch = vec![0u8; 0x400];
        put(&mut ncch, 0x100, b"NCCH");
        put(&mut ncch, 0x104, &2u32.to_le_bytes());
        put(&mut ncch, 0x110, b"01");
        put(&mut ncch, 0x118, &0x0004_0000_0012_3400u64.to_le_bytes());
        put(&mut ncch, 0x150, b"CTR-P-TEST");
        ncch[0x18d] = 2;
        ncch[0x18f] = 4;
        put(&mut ncch, 0x1a0, &[1, 0, 0, 0, 1, 0, 0, 0]);
        let (id, doc) = view("a.cxi", &ncch);
        assert_eq!(id, "ncch");
        assert_eq!(doc.summary, "Nintendo 3DS content (NCCH) · CTR-P-TEST");
        assert_eq!(meta(&doc, "title id"), "0004000000123400");
        assert_eq!(meta(&doc, "encrypted"), "no");
        let Body::Sections { sections } = &doc.body else { panic!() };
        assert_eq!((sections[1].name.as_str(), sections[1].offset), ("ExeFS", 0x200));
        cuts("a.cxi", &ncch);

        let mut ncsd = vec![0u8; 0x4000];
        put(&mut ncsd, 0x100, b"NCSD");
        put(&mut ncsd, 0x104, &0x20u32.to_le_bytes());
        put(&mut ncsd, 0x108, &0x0004_0000_0012_3400u64.to_le_bytes());
        put(&mut ncsd, 0x120, &[0x10, 0, 0, 0, 2, 0, 0, 0]);
        put(&mut ncsd, 0x2000, &ncch);
        // Named like a 3D Studio model, a cartridge by its content.
        let (id, doc) = view("a.3ds", &ncsd);
        assert_eq!(id, "n3ds");
        assert_eq!(doc.summary, "Nintendo 3DS cartridge image · CTR-P-TEST");
        assert_eq!(meta(&doc, "partitions"), "1");
        cuts("a.cci", &ncsd);

        let mut cia = vec![0u8; 0x2040 + 0xa00 + 0x380 + 0xb40];
        for (at, v) in [(0u32, 0x2020u32), (8, 0xa00), (12, 0x350), (16, 0xb34), (24, 0x1000)] {
            put(&mut cia, at as usize, &v.to_le_bytes());
        }
        let tmd = 0x2040 + 0xa00 + 0x380;
        put(&mut cia, tmd, &0x10004u32.to_be_bytes());
        put(&mut cia, tmd + 0x18c, &0x0004_0000_0012_3400u64.to_be_bytes());
        put(&mut cia, tmd + 0x1dc, &[0, 16, 0, 1]);
        let (id, doc) = view("a.cia", &cia);
        assert_eq!(id, "cia");
        assert_eq!(doc.summary, "Nintendo 3DS title (CIA) · 0004000000123400");
        assert_eq!(meta(&doc, "contents"), "1");
        assert_eq!(view("noname", &cia).0, "cia");
        cuts("a.cia", &cia);
    }

    #[test]
    fn a_nintendo_64_rom_reads_the_same_in_every_byte_order() {
        let mut z = vec![0u8; 0x1000];
        put(&mut z, 0, &[0x80, 0x37, 0x12, 0x40]);
        put(&mut z, 8, &0x8000_0400u32.to_be_bytes());
        put(&mut z, 0x10, &0x1234_5678u32.to_be_bytes());
        put(&mut z, 0x20, b"TEST SIXTYFOUR      ");
        put(&mut z, 0x3b, b"NTSP\x01");
        let v: Vec<u8> = z.chunks(2).flat_map(|c| [c[1], c[0]]).collect();
        let n: Vec<u8> = z.chunks(4).flat_map(|c| [c[3], c[2], c[1], c[0]]).collect();
        for (name, b, order) in
            [("a.z64", &z, "big-endian"), ("a.v64", &v, "byte-swapped"), ("noname", &n, "little-endian")]
        {
            let (id, doc) = view(name, b);
            assert_eq!(id, "n64");
            assert_eq!(doc.summary, "Nintendo 64 ROM · TEST SIXTYFOUR · Europe");
            assert!(meta(&doc, "byte order").starts_with(order));
            assert_eq!(meta(&doc, "game code"), "NTSP");
            assert_eq!(meta(&doc, "crc 1"), "0x12345678 (as stored)");
            assert_eq!(meta(&doc, "version"), "1.1");
            // A made-up boot code names no lockout chip.
            assert_eq!(meta(&doc, "lockout chip"), "");
            assert!(meta(&doc, "boot code crc-32").starts_with("0x"));
        }
        cuts("a.v64", &v);
    }

    #[test]
    fn the_small_nintendo_systems_say_their_titles() {
        let mut vb = vec![0u8; 0x4000];
        let at = vb.len() - 0x220;
        put(&mut vb, at, b"TEST VB GAME\0\0\0\0\0\0\0\0");
        put(&mut vb, at + 0x19, b"01VTBE\x00");
        let (id, doc) = view("a.vboy", &vb);
        assert_eq!(id, "vboy");
        assert_eq!(doc.summary, "Virtual Boy ROM · TEST VB GAME");
        assert_eq!(meta(&doc, "region"), "North America");
        assert!(view("zero.vboy", &[0u8; 0x400]).1.notes.iter().any(|n| n.contains("no Virtual Boy")));
        cuts("a.vboy", &vb);

        let mut min = vec![0u8; 0x2200];
        put(&mut min, 0x2100, b"MN");
        put(&mut min, 0x21a4, b"NINTENDOMTSTTest Mini\0\0\0");
        let (id, doc) = view("a.min", &min);
        assert_eq!(id, "pokemini");
        assert_eq!(doc.summary, "Pokémon Mini ROM · Test Mini");
        assert_eq!(meta(&doc, "game code"), "MTST");
        assert_eq!(view("noname", &min).0, "pokemini");
        cuts("a.min", &min);
    }

    #[test]
    fn digests_are_the_known_ones() {
        // CRC-16/MODBUS of "123456789".
        assert_eq!(crc16(b"123456789"), 0x4b37);
    }
}
