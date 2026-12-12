//! Chiptunes and console sound files: each format's own tags (title,
//! author, game, subtunes, system).
//!
//! These files hold a program for a sound chip, or a log of what was
//! written to one, with a header that names the tune. A length is told
//! only where the file says one (SPC, VGM, NSFe, SAP, SNDH, the PSF
//! family's `length` tag).

use crate::probe::{Info, be, cut, latin, le, part, read_at};
use crate::schema::Body;
use crate::sig::Hit;
use crate::util;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// The formats of this module ffmpeg is asked to convert, and whether
/// each is sound only: `(id, audio)`. Each is one its libgme plays.
pub const CONVERT: &[(&str, bool)] = &[
    ("nsf", true),
    ("nsfe", true),
    ("spc", true),
    ("gbs", true),
    ("vgm", true),
    ("vgz", true),
    ("ay", true),
    ("sap", true),
    ("hes", true),
    ("kss", true),
    ("gym", true),
];

/// The most one read past the head takes.
const FAR: u64 = 1 << 16;
/// The most of a compressed VGM that is expanded to read its header and tags.
const VGZ: u64 = 32 << 20;
/// The most rows a table of subtunes holds.
const TUNES: usize = 256;

/// The PSF family: the version byte after `PSF`, the format id, the
/// name its files go by and the machine whose sound it is.
const PSF: &[(u8, &str, &str, &str)] = &[
    (0x01, "psf", "PSF", "PlayStation"),
    (0x02, "psf2", "PSF2", "PlayStation 2"),
    (0x11, "ssf", "SSF", "Sega Saturn"),
    (0x12, "dcsf", "DSF", "Sega Dreamcast"),
    (0x21, "n64usf", "USF", "Nintendo 64"),
    (0x22, "gsf", "GSF", "Game Boy Advance"),
    (0x23, "snsf", "SNSF", "Super Nintendo"),
    (0x24, "2sf", "2SF", "Nintendo DS"),
    (0x25, "ncsf", "NCSF", "Nintendo DS (Nitro Composer)"),
    (0x41, "qsf", "QSF", "Capcom QSound"),
];

/// By signature, when no core signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    let at = |at: usize, sig: &[u8]| head.get(at..at + sig.len()) == Some(sig);
    // A short signature also opens words: none of these is plain text.
    let binary = || !crate::detect::is_text(head);
    Some(if (at(0, b"PSID") || at(0, b"RSID")) && matches!(be(head, 4, 2), Some(1..=4)) {
        ("sid", "SID tune header")
    } else if at(0, b"NESM\x1a") {
        ("nsf", "NES Sound Format header")
    } else if at(0, b"NSFE") && at(8, b"INFO") {
        ("nsfe", "extended NES Sound Format header")
    } else if at(0, b"SNES-SPC700 Sound File Data") {
        ("spc", "SPC700 sound file header")
    } else if at(0, b"GBS\x01") {
        ("gbs", "Game Boy Sound header")
    } else if at(0, b"Vgm ") && binary() {
        ("vgm", "Video Game Music header")
    } else if at(0, b"ZXAYEMUL") {
        ("ay", "ZX Spectrum AY header")
    } else if at(0, b"SAP\r\n") || at(0, b"SAP\n") {
        ("sap", "Slight Atari Player header")
    } else if at(0, b"HESM") && at(16, b"DATA") {
        ("hes", "Home Entertainment System sound header")
    } else if (at(0, b"KSCC") || at(0, b"KSSX")) && binary() {
        ("kss", "KSS music header")
    } else if at(0, b"GYMX") {
        ("gym", "Genesis YM2612 log header")
    } else if at(12, b"SNDH") {
        ("sndh", "Atari ST SNDH header")
    } else if at(0, b"S98") && matches!(head.get(3), Some(b'0'..=b'3')) && binary() {
        ("s98", "S98 sound log header")
    } else if at(0, b"PSF") && binary() {
        let (_, id, ..) = PSF.iter().find(|p| Some(&p.0) == head.get(3))?;
        (id, "Portable Sound Format header")
    } else {
        return None;
    })
}

/// A closer look at what the core named `id`: a gzip stream that
/// begins a VGM is a VGZ, whatever its name.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    let mut first = [0; 4];
    (id == "gzip" && flate2::read::GzDecoder::new(head).read_exact(&mut first).is_ok() && &first == b"Vgm ")
        .then_some(("vgz", "a gzipped Video Game Music file"))
}

/// What the header of a chiptune says: `None` when `id` is none.
pub fn probe(f: &mut File, id: &str, head: &[u8], _size: u64) -> Option<Info> {
    parse(f, id, head).map(|t| t.0)
}

/// A chiptune's subtunes as a table, when the file says something of
/// each (a name, a length).
pub fn detail(f: &mut File, id: &str, head: &[u8]) -> Option<Body> {
    parse(f, id, head)?.1
}

/// The facts and, when there is one, the table of subtunes.
fn parse(f: &mut File, id: &str, head: &[u8]) -> Option<(Info, Option<Body>)> {
    let mut info = Info { video: Some(false), ..Info::default() };
    let mut s = Src { f: Some(f), head };
    let table = match id {
        "sid" => sid(head, &mut info),
        "nsf" => nsf(head, &mut info),
        "nsfe" => nsfe(&mut s, &mut info),
        "spc" => spc(head, &mut info),
        "gbs" => gbs(head, &mut info),
        "vgm" => vgm(&mut s, &mut info),
        "vgz" => {
            // The header is at the start and the tags at the end: the
            // whole stream is expanded, to a cap.
            let mut whole = Vec::new();
            if let Some(f) = s.f.take()
                && f.seek(SeekFrom::Start(0)).is_ok()
            {
                _ = flate2::read::GzDecoder::new(f).take(VGZ).read_to_end(&mut whole);
            }
            vgm(&mut Src { f: None, head: &whole }, &mut info)
        }
        "ay" => ay(head, &mut info),
        "sap" => sap(head, &mut info),
        "hes" => hes(head, &mut info),
        "kss" => kss(head, &mut info),
        "gym" => gym(head, &mut info),
        "sndh" => sndh(head, &mut info),
        "s98" => s98(&mut s, &mut info),
        _ if PSF.iter().any(|p| p.1 == id) => psf(&mut s, &mut info),
        _ => return None,
    };
    Some((info, table))
}

/// A file's bytes: its head in hand, the rest by seeking (no file: the
/// head is all of it).
struct Src<'a> {
    f: Option<&'a mut File>,
    head: &'a [u8],
}

impl Src<'_> {
    /// Up to `n` bytes at `at`: what is really there, never more than
    /// [`FAR`] past the head.
    fn get(&mut self, at: u64, n: u64) -> Vec<u8> {
        match (cut(self.head, at, n), &mut self.f) {
            (Some(b), _) => b.to_vec(),
            (None, Some(f)) => read_at(f, at, n.min(FAR)),
            (None, None) => part(self.head, at, n).to_vec(),
        }
    }
}

/// A little-endian number, 0 when the bytes are not there.
fn l(b: &[u8], at: u64, n: u64) -> u64 {
    le(b, at, n).unwrap_or(0)
}

/// A big-endian number, 0 when the bytes are not there.
fn b(b: &[u8], at: u64, n: u64) -> u64 {
    be(b, at, n).unwrap_or(0)
}

/// The text of a fixed field.
fn txt(b: &[u8], at: u64, n: u64) -> String {
    latin(part(b, at, n))
}

/// The text at `at` up to its NUL (or 256 bytes).
fn cstr(b: &[u8], at: u64) -> String {
    latin(part(b, at, 256))
}

/// `3 (starts at 2)`: how many tunes a file holds and which plays first.
fn subtunes(info: &mut Info, count: u64, first: u64) {
    if count > 1 {
        info.tags.push(("subtunes", format!("{count} (starts at {first})")));
    } else if count == 1 {
        info.tags.push(("subtunes", "1".into()));
    }
}

/// A table of subtunes, when it has a row.
fn table(columns: &[&str], rows: Vec<Vec<String>>) -> Option<Body> {
    let total = rows.len();
    (total > 0).then(|| Body::Table {
        columns: columns.iter().map(|c| c.to_string()).collect(),
        rows,
        total,
        mono: false,
    })
}

/// `1:23.5`, `83`, `1:02:03` as milliseconds.
fn clock(s: &str) -> Option<u64> {
    let mut secs = 0.0;
    for p in s.trim().split(':') {
        secs = secs * 60.0 + p.trim().replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0)?;
    }
    Some((secs * 1000.0).round() as u64)
}

// ── Commodore 64, NES, Game Boy ─────────────────────────────────────────

/// SID: the PSID/RSID header — names, tunes, addresses, and from
/// version 2 the clock and the chip the tune was written for.
fn sid(h: &[u8], info: &mut Info) -> Option<Body> {
    info.acodec = "SID".into();
    let (ver, data) = (b(h, 4, 2), b(h, 6, 2));
    info.tag("title", txt(h, 22, 32));
    info.tag("artist", txt(h, 54, 32));
    info.tag("released", txt(h, 86, 32));
    subtunes(info, b(h, 14, 2), b(h, 16, 2));
    info.tag("format", format!("{} version {ver}", txt(h, 0, 4)));
    if ver >= 2 {
        let flags = b(h, 118, 2);
        info.tag("clock", ["", "PAL", "NTSC", "PAL and NTSC"][(flags >> 2 & 3) as usize]);
        info.tag("model", ["", "MOS 6581", "MOS 8580", "MOS 6581 and 8580"][(flags >> 4 & 3) as usize]);
    }
    // A load address of zero: the data's first two bytes say it.
    let load = match b(h, 8, 2) {
        0 => l(h, data, 2),
        at => at,
    };
    info.tag("addresses", format!("load ${load:04X} · init ${:04X} · play ${:04X}", b(h, 10, 2), b(h, 12, 2)));
    None
}

/// The chips an NSF's (or NSFe's) expansion byte names, after the
/// console's own.
fn nes_chips(bits: u64) -> String {
    let names = ["VRC6", "VRC7", "FDS", "MMC5", "Namco 163", "Sunsoft 5B"];
    let extra = names.iter().enumerate().filter(|(i, _)| bits >> i & 1 != 0).map(|(_, n)| *n);
    ["2A03"].into_iter().chain(extra).collect::<Vec<_>>().join(" + ")
}

/// PAL, NTSC or both, from an NSF's region bits.
fn nes_region(bits: u64) -> &'static str {
    match bits & 3 {
        0 => "NTSC",
        1 => "PAL",
        _ => "NTSC and PAL",
    }
}

/// NSF: the fixed header — names, tunes, region, expansion chips.
fn nsf(h: &[u8], info: &mut Info) -> Option<Body> {
    info.acodec = "NSF".into();
    info.tag("title", txt(h, 14, 32));
    info.tag("artist", txt(h, 46, 32));
    info.tag("copyright", txt(h, 78, 32));
    subtunes(info, l(h, 6, 1), l(h, 7, 1));
    if h.len() >= 124 {
        info.tag("region", nes_region(l(h, 122, 1)));
        info.tag("sound chips", nes_chips(l(h, 123, 1)));
        info.tag(
            "addresses",
            format!("load ${:04X} · init ${:04X} · play ${:04X}", l(h, 8, 2), l(h, 10, 2), l(h, 12, 2)),
        );
    }
    None
}

/// NSFe: its chunks — `INFO` (tunes, region, chips), `auth` (four
/// names), `tlbl` (a name a tune), `time` and `fade` (milliseconds a tune).
fn nsfe(s: &mut Src, info: &mut Info) -> Option<Body> {
    info.acodec = "NSFe".into();
    let (mut names, mut times, mut fades, mut first) = (Vec::new(), Vec::new(), Vec::new(), 0);
    let mut at = 4;
    for _ in 0..64 {
        let c = s.get(at, 8);
        let (Some(n), Some(kind)) = (le(&c, 0, 4), cut(&c, 4, 4)) else { break };
        let body = s.get(at + 8, n);
        at = at.saturating_add(8 + n);
        let numbers = || body.as_chunks::<4>().0.iter().map(|c| i32::from_le_bytes(*c)).take(TUNES).collect::<Vec<_>>();
        match kind {
            b"INFO" => {
                first = l(&body, 9, 1);
                subtunes(info, l(&body, 8, 1), first + 1);
                info.tag("region", nes_region(l(&body, 6, 1)));
                info.tag("sound chips", nes_chips(l(&body, 7, 1)));
            }
            b"auth" => {
                let mut fields = body.split(|c| *c == 0).map(latin);
                for k in ["game", "artist", "copyright", "ripped by"] {
                    info.tag(k, fields.next().unwrap_or_default());
                }
            }
            b"tlbl" => names = body.split(|c| *c == 0).map(latin).take(TUNES).collect(),
            b"time" => times = numbers(),
            b"fade" => fades = numbers(),
            b"NEND" => break,
            _ => {}
        }
    }
    let ms = |list: &[i32], i: usize| list.get(i).filter(|t| **t > 0).map(|t| *t as u64);
    info.ms = ms(&times, first as usize).unwrap_or(0);
    let rows = (0..names.len().max(times.len()))
        .map(|i| {
            vec![
                (i + 1).to_string(),
                names.get(i).cloned().unwrap_or_default(),
                ms(&times, i).map(util::duration).unwrap_or_default(),
                ms(&fades, i).map(util::duration).unwrap_or_default(),
            ]
        })
        .filter(|r| r[1..].iter().any(|c| !c.is_empty()))
        .collect();
    table(&["#", "name", "length", "fade"], rows)
}

/// GBS: the fixed header — names, tunes, addresses.
fn gbs(h: &[u8], info: &mut Info) -> Option<Body> {
    info.acodec = "GBS".into();
    info.tag("title", txt(h, 16, 32));
    info.tag("artist", txt(h, 48, 32));
    info.tag("copyright", txt(h, 80, 32));
    subtunes(info, l(h, 4, 1), l(h, 5, 1));
    if h.len() >= 16 {
        info.tag(
            "addresses",
            format!("load ${:04X} · init ${:04X} · play ${:04X}", l(h, 6, 2), l(h, 8, 2), l(h, 10, 2)),
        );
    }
    None
}

// ── SNES ────────────────────────────────────────────────────────────────

/// SPC: the ID666 tag after the signature, in its text form or its
/// binary one (told apart by the length field: digits, or a number).
fn spc(h: &[u8], info: &mut Info) -> Option<Body> {
    info.acodec = "SPC".into();
    if h.get(0x23) != Some(&26) {
        return None;
    }
    info.tag("title", txt(h, 0x2e, 32));
    info.tag("game", txt(h, 0x4e, 32));
    let text = part(h, 0xa9, 7).iter().all(|c| *c == 0 || c.is_ascii_digit());
    let digits = |at, n| txt(h, at, n).parse::<u64>().unwrap_or(0);
    let (secs, fade, artist, emulator) = if text {
        (digits(0xa9, 3), digits(0xac, 5), txt(h, 0xb1, 32), l(h, 0xd2, 1))
    } else {
        (l(h, 0xa9, 3), l(h, 0xac, 4), txt(h, 0xb0, 32), l(h, 0xd1, 1))
    };
    info.tag("artist", artist);
    info.tag("dumped by", txt(h, 0x6e, 16));
    info.tag("comment", txt(h, 0x7e, 32));
    if text {
        info.tag("date", txt(h, 0x9e, 11));
    } else if l(h, 0xa0, 2) > 0 {
        info.tag("date", format!("{:04}-{:02}-{:02}", l(h, 0xa0, 2), l(h, 0x9f, 1), l(h, 0x9e, 1)));
    }
    // A length no player would wait for is a field left as garbage.
    info.ms = if secs < 6000 { secs * 1000 } else { 0 };
    if fade > 0 && fade < 600_000 {
        info.tag("fade", util::duration(fade));
    }
    info.tag(
        "emulator",
        match emulator {
            1 | 0x31 => "ZSNES",
            2 | 0x32 => "Snes9x",
            _ => "",
        },
    );
    None
}

// ── VGM, GYM, S98: logs of what was written to the chips ────────────────

/// The chips a VGM header gives a clock: where the clock is, the chip's
/// name, and the version (in BCD) whose header first has it.
const VGM_CHIPS: &[(u64, &str, u64)] = &[
    (0x0c, "SN76489", 0x100),
    (0x10, "YM2413", 0x100),
    (0x2c, "YM2612", 0x110),
    (0x30, "YM2151", 0x110),
    (0x38, "Sega PCM", 0x151),
    (0x40, "RF5C68", 0x151),
    (0x44, "YM2203", 0x151),
    (0x48, "YM2608", 0x151),
    (0x4c, "YM2610", 0x151),
    (0x50, "YM3812", 0x151),
    (0x54, "YM3526", 0x151),
    (0x58, "Y8950", 0x151),
    (0x5c, "YMF262", 0x151),
    (0x60, "YMF278B", 0x151),
    (0x64, "YMF271", 0x151),
    (0x68, "YMZ280B", 0x151),
    (0x6c, "RF5C164", 0x151),
    (0x70, "PWM", 0x151),
    (0x74, "AY8910", 0x151),
    (0x80, "Game Boy DMG", 0x161),
    (0x84, "NES APU", 0x161),
    (0x88, "MultiPCM", 0x161),
    (0x8c, "uPD7759", 0x161),
    (0x90, "OKIM6258", 0x161),
    (0x98, "OKIM6295", 0x161),
    (0x9c, "K051649", 0x161),
    (0xa0, "K054539", 0x161),
    (0xa4, "HuC6280", 0x161),
    (0xa8, "C140", 0x161),
    (0xac, "K053260", 0x161),
    (0xb0, "Pokey", 0x161),
    (0xb4, "QSound", 0x161),
];

/// VGM: the header (version, length in samples at 44.1 kHz, loop, each
/// chip's clock) and the GD3 tag it points at.
fn vgm(s: &mut Src, info: &mut Info) -> Option<Body> {
    info.acodec = "VGM".into();
    let h = s.get(0, 0x100);
    if !h.starts_with(b"Vgm ") || h.len() < 0x40 {
        return None;
    }
    let ver = l(&h, 8, 4);
    // The header ends where the data starts: at 0x40 before version 1.50.
    let data = if ver >= 0x150 && l(&h, 0x34, 4) > 0 { 0x34 + l(&h, 0x34, 4) } else { 0x40 };
    info.ms = l(&h, 0x18, 4) * 1000 / 44100;
    let gd3 = match l(&h, 0x14, 4) {
        0 => Vec::new(),
        at => {
            let g = s.get(at + 0x14, 12);
            if g.starts_with(b"Gd3 ") { s.get(at + 0x20, l(&g, 8, 4)) } else { Vec::new() }
        }
    };
    // Eleven strings, each ended by a zero unit; a name in Latin letters
    // comes before the same in Japanese.
    let units: Vec<u16> = gd3.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    let fields: Vec<String> = units.split(|u| *u == 0).map(String::from_utf16_lossy).collect();
    let field = |i: usize| fields.get(i).map_or("", |f| f.trim());
    let either = |i: usize| if field(i).is_empty() { field(i + 1) } else { field(i) };
    info.tag("title", either(0));
    info.tag("game", either(2));
    info.tag("system", either(4));
    info.tag("artist", either(6));
    info.tag("date", field(8));
    info.tag("dumped by", field(9));
    info.tag("comment", field(10));
    info.tag("format", format!("VGM {:x}.{:02x}", ver >> 8, ver & 0xff));
    let chips: Vec<String> = VGM_CHIPS
        .iter()
        .filter(|(at, _, since)| ver >= *since && at + 4 <= data)
        .filter_map(|(at, name, _)| {
            let clock = l(&h, *at, 4) & 0x3fff_ffff;
            (clock > 0).then(|| format!("{name} {:.2} MHz", clock as f64 / 1e6))
        })
        .collect();
    info.tag("sound chips", chips.join(", "));
    if l(&h, 0x20, 4) > 0 {
        info.tag("loop", format!("the last {}", util::duration(l(&h, 0x20, 4) * 1000 / 44100)));
    }
    if ver >= 0x101 && l(&h, 0x24, 4) > 0 {
        info.tag("rate", format!("{} Hz", l(&h, 0x24, 4)));
    }
    None
}

/// GYM: the tagged header some logs carry — song, game, who dumped it.
fn gym(h: &[u8], info: &mut Info) -> Option<Body> {
    info.acodec = "GYM".into();
    info.tag("title", txt(h, 4, 32));
    info.tag("game", txt(h, 36, 32));
    info.tag("copyright", txt(h, 68, 32));
    info.tag("emulator", txt(h, 100, 32));
    info.tag("dumped by", txt(h, 132, 32));
    info.tag("comment", txt(h, 164, 256));
    if l(h, 420, 4) > 0 {
        info.tag("loop", format!("from frame {}", l(h, 420, 4)));
    }
    None
}

/// The lines of a `key=value` tag block (PSF's `[TAG]`, S98's `[S98]`):
/// each key lowercase with its value; a key said again adds a line to
/// its value.
fn tag_lines(block: &[u8]) -> Vec<(String, String)> {
    let text = match std::str::from_utf8(block) {
        Ok(t) => t.trim_start_matches('\u{feff}').to_string(),
        Err(_) => block.iter().map(|c| *c as char).collect(),
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.split('\n').take(512) {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim_matches(|c: char| c.is_whitespace() || c == '\0'));
        match out.iter_mut().find(|t| t.0 == k) {
            Some(t) => t.1 = format!("{}\n{v}", t.1),
            None => out.push((k, v.to_string())),
        }
    }
    out
}

/// The tags both tag blocks share, told under the keys the other
/// formats use; `by` is the key that names who made the file.
fn common_tags(tags: &[(String, String)], by: &str, info: &mut Info) {
    let get = |k: &str| tags.iter().find(|t| t.0 == k).map_or("", |t| t.1.as_str());
    for (key, k) in [
        ("title", "title"),
        ("artist", "artist"),
        ("game", "game"),
        ("system", "system"),
        ("date", "year"),
        ("genre", "genre"),
        ("comment", "comment"),
        ("copyright", "copyright"),
        ("ripped by", by),
    ] {
        info.tag(key, get(k));
    }
}

/// S98: the header (version, the timer, the chips and their clocks)
/// and the tag block it points at.
fn s98(s: &mut Src, info: &mut Info) -> Option<Body> {
    info.acodec = "S98".into();
    let h = s.get(0, 0x20);
    let ver = h.get(3).filter(|_| h.starts_with(b"S98"))?.checked_sub(b'0')?;
    info.tag("format", format!("S98 version {}", ver.max(1)));
    let tags = s.get(l(&h, 0x10, 4), FAR);
    if l(&h, 0x10, 4) == 0 {
    } else if let Some(block) = tags.strip_prefix(b"[S98]") {
        common_tags(&tag_lines(block.split(|c| *c == 0).next().unwrap_or_default()), "s98by", info);
    } else {
        // Before version 3 the tag is the title alone.
        info.tag("title", latin(&tags));
    }
    let names = [
        "",
        "YM2149",
        "YM2203",
        "YM2612",
        "YM2608",
        "YM2151",
        "YM2413",
        "YM3526",
        "YM3812",
        "YMF262",
        "",
        "",
        "",
        "",
        "",
        "AY-3-8910",
        "SN76489",
    ];
    let chips: Vec<String> = (0..if ver >= 3 { l(&h, 0x1c, 4).min(64) } else { 0 })
        .filter_map(|i| {
            let d = s.get(0x20 + 16 * i, 8);
            let name = names.get(l(&d, 0, 4) as usize).filter(|n| !n.is_empty())?;
            Some(format!("{name} {:.2} MHz", l(&d, 4, 4) as f64 / 1e6))
        })
        .collect();
    // A log that names no chip is one of the PC-98's own.
    info.tag("sound chips", if chips.is_empty() { "YM2608".into() } else { chips.join(", ") });
    let (num, den) = (l(&h, 4, 4).max(if l(&h, 4, 4) == 0 { 10 } else { 1 }), l(&h, 8, 4));
    info.tag("timer", format!("{num}/{} s", if den == 0 { 1000 } else { den }));
    None
}

// ── ZX Spectrum, Atari, PC Engine, MSX ──────────────────────────────────

/// AY: the header's relative pointers — the author, a note, and each
/// song's name.
fn ay(h: &[u8], info: &mut Info) -> Option<Body> {
    info.acodec = "AY".into();
    // A pointer counts from its own place; a signed 16 bits.
    let ptr = |at: u64| be(h, at, 2).and_then(|p| at.checked_add_signed(i64::from(p as u16 as i16)));
    let text = |at: u64| ptr(at).map(|p| cstr(h, p)).unwrap_or_default();
    info.tag("artist", text(12));
    info.tag("comment", text(14));
    let count = l(h, 16, 1) + 1;
    let names: Vec<String> = (0..count).map(|i| ptr(18).map(|s| text(s + 4 * i)).unwrap_or_default()).collect();
    if count == 1 {
        info.tag("title", &names[0]);
    }
    if h.len() > 17 {
        subtunes(info, count, l(h, 17, 1) + 1);
    }
    let rows = names.iter().enumerate().filter(|(_, n)| count > 1 && !n.is_empty());
    table(&["#", "name"], rows.map(|(i, n)| vec![(i + 1).to_string(), n.clone()]).collect())
}

/// SAP: the text header before the first `FF FF` — a line a fact, and
/// one `TIME` a song.
fn sap(h: &[u8], info: &mut Info) -> Option<Body> {
    info.acodec = "SAP".into();
    let end = h.windows(2).position(|w| w == [0xff, 0xff]).unwrap_or(h.len()).min(1 << 16);
    let (mut songs, mut first, mut times) = (1, 0, Vec::new());
    for line in latin_lines(&h[..end]).iter().skip(1).take(256) {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        // `<?>` is the format's own word for "not known".
        let value = value.trim().trim_matches('"').trim();
        let value = if value == "<?>" { "" } else { value };
        match key {
            "AUTHOR" => info.tag("artist", value),
            "NAME" => info.tag("title", value),
            "DATE" => info.tag("date", value),
            "SONGS" => songs = value.parse().unwrap_or(1),
            "DEFSONG" => first = value.parse().unwrap_or(0),
            "TYPE" => info.tag("player type", value),
            "STEREO" => info.tag("sound chips", "two POKEY (stereo)"),
            "NTSC" => info.tag("region", "NTSC"),
            "TIME" if times.len() < TUNES => times.push(value.to_string()),
            _ => {}
        }
    }
    subtunes(info, songs, first + 1);
    let time = |t: &String| clock(t.split(' ').next().unwrap_or(""));
    info.ms = times.get(first as usize).and_then(time).unwrap_or(0);
    let rows = times.iter().enumerate().filter(|_| times.len() > 1).map(|(i, t)| {
        let length = time(t).map(util::duration).unwrap_or_default();
        vec![(i + 1).to_string(), length, if t.ends_with("LOOP") { "loops".into() } else { String::new() }]
    });
    table(&["#", "length", ""], rows.collect())
}

/// Header bytes as lines of Latin-1 text, each trimmed.
fn latin_lines(b: &[u8]) -> Vec<String> {
    b.split(|c| *c == b'\n')
        .map(|l| l.iter().filter(|c| **c >= 0x20).map(|c| *c as char).collect::<String>().trim().to_string())
        .collect()
}

/// HES: the header's few facts — the first tune and where the code goes.
fn hes(h: &[u8], info: &mut Info) -> Option<Body> {
    info.acodec = "HES".into();
    if h.len() >= 28 {
        info.tag("format", format!("HES version {}", l(h, 4, 1)));
        info.tags.push(("first tune", (l(h, 5, 1) + 1).to_string()));
        info.tag("addresses", format!("load ${:04X} · init ${:04X}", l(h, 24, 4), l(h, 6, 2)));
        info.tag("data", util::size(l(h, 20, 4)));
    }
    None
}

/// KSS: the header — the addresses, the chips its flags name, and a
/// KSSX's range of tunes.
fn kss(h: &[u8], info: &mut Info) -> Option<Body> {
    info.acodec = "KSS".into();
    if h.len() < 16 {
        return None;
    }
    info.tag("format", txt(h, 0, 4));
    let flags = h[15];
    let mut chips = if flags & 2 != 0 { vec!["SN76489"] } else { vec!["AY-3-8910", "SCC"] };
    if flags & 1 != 0 {
        chips.push("YM2413");
    }
    if flags & 2 == 0 && flags & 8 != 0 {
        chips.push("Y8950 (MSX-AUDIO)");
    }
    info.tag("sound chips", chips.join(" + "));
    info.tag("system", if flags & 2 != 0 { "Sega Master System or Game Gear" } else { "MSX" });
    if h.starts_with(b"KSSX") && h[14] >= 0x10 && h.len() >= 28 {
        let (first, last) = (l(h, 24, 2), l(h, 26, 2));
        subtunes(info, (last + 1).saturating_sub(first), first);
    }
    info.tag("addresses", format!("load ${:04X} · init ${:04X} · play ${:04X}", l(h, 4, 2), l(h, 8, 2), l(h, 10, 2)));
    None
}

/// SNDH: the tags after the signature — four letters a tag, its text
/// after it — up to `HDNS` or the first tag not known.
fn sndh(h: &[u8], info: &mut Info) -> Option<Body> {
    info.acodec = "SNDH".into();
    let (mut at, mut count, mut times) = (16u64, 1, Vec::new());
    for _ in 0..32 {
        // Text ends with a zero, and a zero more to an even place.
        while h.get(at as usize) == Some(&0) {
            at += 1;
        }
        let tag = part(h, at, 4);
        let text = |skip| cstr(h, at + skip);
        let key = match tag {
            b"TITL" => "title",
            b"COMM" => "artist",
            b"RIPP" => "ripped by",
            b"CONV" => "converted by",
            b"YEAR" => "date",
            b"TIME" => {
                times = (0..count.min(TUNES as u64)).map(|i| b(h, at + 4 + 2 * i, 2)).collect();
                at += 4 + 2 * count;
                continue;
            }
            [b'#', b'#', ..] => {
                count = text(2).parse().unwrap_or(1).max(1);
                at += 4;
                continue;
            }
            [b'!', b'#', ..] => {
                at += 4;
                continue;
            }
            [b'T', b'A' | b'B' | b'C' | b'D', ..] | [b'!', b'V', ..] => {
                let hz = text(2);
                let timer =
                    if tag[0] == b'!' { "the vertical blank".into() } else { format!("timer {}", tag[1] as char) };
                info.tag("replay", format!("{hz} Hz, by {timer}"));
                at += 2 + hz.len() as u64;
                continue;
            }
            _ => break,
        };
        let value = text(4);
        at += 4 + value.len() as u64;
        info.tag(key, value);
    }
    subtunes(info, count, 1);
    info.ms = times.first().map_or(0, |t| t * 1000);
    let rows = times.iter().enumerate().filter(|_| times.len() > 1);
    table(&["#", "length"], rows.map(|(i, t)| vec![(i + 1).to_string(), util::duration(t * 1000)]).collect())
}

// ── The PSF family ──────────────────────────────────────────────────────

/// PSF and its kin: the version byte (which machine), and the `[TAG]`
/// block after the reserved area and the compressed program.
fn psf(s: &mut Src, info: &mut Info) -> Option<Body> {
    let h = s.get(0, 16);
    let (_, _, kind, system) = PSF.iter().find(|p| Some(&p.0) == h.get(3) && h.starts_with(b"PSF"))?;
    info.acodec = (*kind).into();
    let block = s.get(16 + l(&h, 4, 4) + l(&h, 8, 4), FAR);
    let tags = block.strip_prefix(b"[TAG]").map(tag_lines).unwrap_or_default();
    let get = |k: &str| tags.iter().find(|t| t.0 == k).map_or("", |t| t.1.as_str());
    // Who ripped it is said under the format's own key: `psfby`, `ssfby`…
    let by = tags.iter().find(|t| t.0.ends_with("by")).map_or("", |t| t.0.as_str()).to_string();
    common_tags(&tags, &by, info);
    info.tag("system", system);
    info.ms = clock(get("length")).unwrap_or(0);
    if let Some(fade) = clock(get("fade")).filter(|f| *f > 0) {
        info.tag("fade", util::duration(fade));
    }
    // A mini file is a few bytes that point at the library with the program.
    info.tag("library", get("_lib"));
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detected(bytes: &[u8], name: &str) -> &'static str {
        crate::detect::detect_name(bytes, name).format.id
    }

    /// What `probe` and `detail` say of `bytes` read as `id`.
    fn read(bytes: &[u8], id: &str) -> (Info, Vec<Vec<String>>) {
        let p = crate::scratch::file("c.bin", bytes);
        let head = crate::detect::read_head(&p, 1 << 20).unwrap();
        let info = probe(&mut File::open(&*p).unwrap(), id, &head, bytes.len() as u64).unwrap();
        let rows = match detail(&mut File::open(&*p).unwrap(), id, &head) {
            Some(Body::Table { rows, .. }) => rows,
            _ => Vec::new(),
        };
        (info, rows)
    }

    fn tag<'a>(info: &'a Info, k: &str) -> &'a str {
        info.tags.iter().find(|t| t.0 == k).map_or("", |t| t.1.as_str())
    }

    /// `bytes` written into `b` at `at`, the buffer grown to hold them.
    fn put(b: &mut Vec<u8>, at: usize, bytes: &[u8]) {
        if b.len() < at + bytes.len() {
            b.resize(at + bytes.len(), 0);
        }
        b[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn le32(n: u32) -> [u8; 4] {
        n.to_le_bytes()
    }

    #[test]
    fn a_sid_tells_its_names_tunes_clock_and_chip() {
        let mut m = b"PSID\0\x02\0\x7c\0\0\x10\0\x10\x03\0\x03\0\x02".to_vec();
        put(&mut m, 22, b"Commando");
        put(&mut m, 54, b"Rob Hubbard");
        put(&mut m, 86, b"1985 Elite");
        put(&mut m, 118, &[0, 0x14]);
        put(&mut m, 124, &[0, 0x10, 0x4c]);
        assert_eq!(detected(&m, "a.sid"), "sid");
        let (info, rows) = read(&m, "sid");
        assert_eq!((info.acodec.as_str(), info.ms, rows.len()), ("SID", 0, 0));
        assert_eq!(
            (tag(&info, "title"), tag(&info, "artist"), tag(&info, "released")),
            ("Commando", "Rob Hubbard", "1985 Elite")
        );
        assert_eq!(
            (tag(&info, "subtunes"), tag(&info, "clock"), tag(&info, "model")),
            ("3 (starts at 2)", "PAL", "MOS 6581")
        );
        assert_eq!(tag(&info, "addresses"), "load $1000 · init $1000 · play $1003");
        assert_eq!(tag(&info, "format"), "PSID version 2");
    }

    /// An NSFe chunk: its size, its tag, its body.
    fn chunk(tag: &[u8], body: &[u8]) -> Vec<u8> {
        [&le32(body.len() as u32), tag, body].concat()
    }

    #[test]
    fn nes_files_tell_their_names_chips_and_each_tune() {
        let mut m = b"NESM\x1a\x01\x04\x02\0\x80\0\x80\x03\x80".to_vec();
        put(&mut m, 14, b"Mega Man 2");
        put(&mut m, 46, b"Takashi Tateishi");
        put(&mut m, 78, b"1988 Capcom");
        put(&mut m, 122, &[0, 0b10_0001]);
        m.resize(128, 0);
        assert_eq!(detected(&m, "a.nsf"), "nsf");
        let (info, _) = read(&m, "nsf");
        assert_eq!(
            (info.acodec.as_str(), tag(&info, "title"), tag(&info, "artist")),
            ("NSF", "Mega Man 2", "Takashi Tateishi")
        );
        assert_eq!((tag(&info, "copyright"), tag(&info, "subtunes")), ("1988 Capcom", "4 (starts at 2)"));
        assert_eq!((tag(&info, "region"), tag(&info, "sound chips")), ("NTSC", "2A03 + VRC6 + Sunsoft 5B"));

        let m = [
            b"NSFE".to_vec(),
            chunk(b"INFO", &[0, 0x80, 0, 0x80, 3, 0x80, 1, 4, 2, 1]),
            chunk(b"auth", b"Gimmick!\0Masashi Kageyama\0Sunsoft\0someone\0"),
            chunk(b"tlbl", b"Good Morning\0Happy Birthday\0"),
            chunk(b"time", &[le32(61_000), le32(95_500)].concat()),
            chunk(b"fade", &[le32(5000), le32(0)].concat()),
            chunk(b"DATA", &[0; 8]),
            chunk(b"NEND", b""),
        ]
        .concat();
        assert_eq!(detected(&m, "a.nsfe"), "nsfe");
        let (info, rows) = read(&m, "nsfe");
        assert_eq!(
            (tag(&info, "game"), tag(&info, "artist"), tag(&info, "ripped by")),
            ("Gimmick!", "Masashi Kageyama", "someone")
        );
        assert_eq!(
            (tag(&info, "subtunes"), tag(&info, "region"), tag(&info, "sound chips")),
            ("2 (starts at 2)", "PAL", "2A03 + FDS")
        );
        // The tune that plays first gives the length.
        assert_eq!(info.ms, 95_500);
        assert_eq!(rows, [["1", "Good Morning", "1:01", "5.000 s"], ["2", "Happy Birthday", "1:35", ""]]);
    }

    /// An SPC header with an ID666 tag, in its text form or its binary one.
    fn an_spc(text: bool) -> Vec<u8> {
        let mut m = b"SNES-SPC700 Sound File Data v0.30\x1a\x1a\x1a\x1e".to_vec();
        put(&mut m, 0x2e, b"Corridors of Time");
        put(&mut m, 0x4e, b"Chrono Trigger");
        put(&mut m, 0x6e, b"a dumper");
        if text {
            put(&mut m, 0x9e, b"01/02/1999");
            put(&mut m, 0xa9, b"185");
            put(&mut m, 0xac, b"8000");
            put(&mut m, 0xb1, b"Yasunori Mitsuda");
            put(&mut m, 0xd2, &[0x32]);
        } else {
            put(&mut m, 0x9e, &[2, 1, 0xcf, 0x07]);
            put(&mut m, 0xa9, &[185, 0, 0]);
            put(&mut m, 0xac, &le32(8000));
            put(&mut m, 0xb0, b"Yasunori Mitsuda");
            put(&mut m, 0xd1, &[2]);
        }
        m.resize(0x100, 0);
        m
    }

    #[test]
    fn an_spc_reads_its_id666_tag_in_both_forms() {
        for (text, date) in [(true, "01/02/1999"), (false, "1999-01-02")] {
            let m = an_spc(text);
            assert_eq!(detected(&m, "a.spc"), "spc");
            let (info, _) = read(&m, "spc");
            assert_eq!((info.acodec.as_str(), info.ms), ("SPC", 185_000), "text: {text}");
            assert_eq!((tag(&info, "title"), tag(&info, "game")), ("Corridors of Time", "Chrono Trigger"));
            assert_eq!((tag(&info, "artist"), tag(&info, "dumped by")), ("Yasunori Mitsuda", "a dumper"));
            assert_eq!((tag(&info, "date"), tag(&info, "fade"), tag(&info, "emulator")), (date, "8.000 s", "Snes9x"));
        }
        // No tag (the marker says so): only the format stands.
        let mut bare = an_spc(true);
        bare[0x23] = 27;
        assert!(read(&bare, "spc").0.tags.is_empty());
    }

    #[test]
    fn a_gbs_tells_its_names_and_tunes() {
        let mut m = b"GBS\x01\x0c\x01\0\x40\0\x40\x03\x40".to_vec();
        put(&mut m, 16, b"Tetris");
        put(&mut m, 48, b"Hirokazu Tanaka");
        put(&mut m, 80, b"1989 Nintendo");
        m.resize(112, 0);
        assert_eq!(detected(&m, "a.gbs"), "gbs");
        let (info, _) = read(&m, "gbs");
        assert_eq!(
            (info.acodec.as_str(), tag(&info, "title"), tag(&info, "artist")),
            ("GBS", "Tetris", "Hirokazu Tanaka")
        );
        assert_eq!((tag(&info, "subtunes"), tag(&info, "copyright")), ("12 (starts at 1)", "1989 Nintendo"));
        assert_eq!(tag(&info, "addresses"), "load $4000 · init $4000 · play $4003");
    }

    /// A VGM 1.51 of two seconds for a Mega Drive, with a GD3 tag.
    fn a_vgm() -> Vec<u8> {
        let mut m = b"Vgm ".to_vec();
        put(&mut m, 8, &le32(0x151));
        put(&mut m, 0x0c, &le32(3_579_545));
        put(&mut m, 0x18, &le32(88_200));
        put(&mut m, 0x20, &le32(44_100));
        put(&mut m, 0x24, &le32(60));
        put(&mut m, 0x2c, &le32(7_670_453));
        put(&mut m, 0x34, &le32(0x4c));
        m.resize(0x80, 0);
        m.push(0x66);
        let fields = [
            "Green Hill Zone",
            "",
            "Sonic the Hedgehog",
            "",
            "Sega Mega Drive",
            "",
            "Masato Nakamura",
            "",
            "1991",
            "me",
            "",
        ];
        let text: Vec<u8> = fields
            .iter()
            .flat_map(|f| f.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<_>>())
            .collect();
        let at = m.len() as u32;
        put(&mut m, 0x14, &le32(at - 0x14));
        m.extend_from_slice(&[b"Gd3 ".to_vec(), le32(0x100).to_vec(), le32(text.len() as u32).to_vec(), text].concat());
        let end = m.len() as u32;
        put(&mut m, 4, &le32(end - 4));
        m
    }

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(bytes).unwrap();
        z.finish().unwrap()
    }

    #[test]
    fn a_vgm_tells_its_length_chips_and_gd3_tags_gzipped_or_not() {
        let m = a_vgm();
        assert_eq!(detected(&m, "a.vgm"), "vgm");
        let z = gzip(&m);
        // Gzipped, it is a VGZ under any name; another gzip stream is not.
        assert_eq!(detected(&z, "a.vgz"), "vgz");
        assert_eq!(detected(&z, "a.vgm"), "vgz");
        assert_eq!(detected(&gzip(b"hello"), "a.gz"), "gzip");
        for (bytes, id) in [(&m, "vgm"), (&z, "vgz")] {
            let (info, _) = read(bytes, id);
            assert_eq!((info.acodec.as_str(), info.ms), ("VGM", 2000), "{id}");
            assert_eq!((tag(&info, "title"), tag(&info, "game")), ("Green Hill Zone", "Sonic the Hedgehog"));
            assert_eq!((tag(&info, "system"), tag(&info, "artist")), ("Sega Mega Drive", "Masato Nakamura"));
            assert_eq!((tag(&info, "date"), tag(&info, "dumped by"), tag(&info, "format")), ("1991", "me", "VGM 1.51"));
            assert_eq!(tag(&info, "sound chips"), "SN76489 3.58 MHz, YM2612 7.67 MHz");
            assert_eq!((tag(&info, "loop"), tag(&info, "rate")), ("the last 1.000 s", "60 Hz"));
        }
    }

    #[test]
    fn the_home_computer_formats_read_their_headers() {
        // AY: two songs, an author and a note, each by a pointer from its own place.
        let mut m = b"ZXAYEMUL\x03\0\0\0".to_vec();
        put(&mut m, 12, &[0, 20, 0, 30, 1, 0, 0, 2]);
        put(&mut m, 20, &[0, 40, 0, 0, 0, 50, 0, 0]);
        put(&mut m, 32, b"Tim Follin\0");
        put(&mut m, 44, b"ripped 1997\0");
        put(&mut m, 60, b"Title\0");
        put(&mut m, 74, b"In Game\0");
        assert_eq!(detected(&m, "a.ay"), "ay");
        let (info, rows) = read(&m, "ay");
        assert_eq!(
            (info.acodec.as_str(), tag(&info, "artist"), tag(&info, "comment")),
            ("AY", "Tim Follin", "ripped 1997")
        );
        assert_eq!(tag(&info, "subtunes"), "2 (starts at 1)");
        assert_eq!(rows, [["1", "Title"], ["2", "In Game"]]);

        // SAP: a text header, then the program after FF FF.
        let m = b"SAP\r\nAUTHOR \"Adam Gilmore\"\r\nNAME \"Zybex\"\r\nDATE \"1988\"\r\nSONGS 2\r\nDEFSONG 1\r\nTYPE B\r\nTIME 01:30.50\r\nTIME 02:05 LOOP\r\n\xff\xff\x00\x20";
        assert_eq!(detected(m, "a.sap"), "sap");
        let (info, rows) = read(m, "sap");
        assert_eq!((info.acodec.as_str(), info.ms), ("SAP", 125_000));
        assert_eq!((tag(&info, "title"), tag(&info, "artist"), tag(&info, "date")), ("Zybex", "Adam Gilmore", "1988"));
        assert_eq!((tag(&info, "subtunes"), tag(&info, "player type")), ("2 (starts at 2)", "B"));
        assert_eq!(rows, [["1", "1:30", ""], ["2", "2:05", "loops"]]);

        // HES: the first tune and where its code loads.
        let mut m = b"HESM\0\x02\0\x40".to_vec();
        put(&mut m, 16, b"DATA");
        put(&mut m, 20, &[le32(8192), le32(0x4000)].concat());
        assert_eq!(detected(&m, "a.hes"), "hes");
        let (info, _) = read(&m, "hes");
        assert_eq!((info.acodec.as_str(), tag(&info, "first tune"), tag(&info, "data")), ("HES", "3", "8.0 KB"));
        assert_eq!(tag(&info, "addresses"), "load $4000 · init $4000");

        // KSS: an MSX tune with FM-PAC; a KSSX says its range of tunes.
        let mut m = b"KSSX\0\x80\0\x10\0\x80\x03\x80\0\0\x10\x01".to_vec();
        put(&mut m, 24, &[0, 0, 9, 0]);
        m.resize(32, 0);
        assert_eq!(detected(&m, "a.kss"), "kss");
        let (info, _) = read(&m, "kss");
        assert_eq!(
            (info.acodec.as_str(), tag(&info, "system"), tag(&info, "subtunes")),
            ("KSS", "MSX", "10 (starts at 0)")
        );
        assert_eq!(tag(&info, "sound chips"), "AY-3-8910 + SCC + YM2413");

        // SNDH: tags after the signature, two tunes with their seconds.
        let mut m = vec![0x60, 0, 0, 0x10, 0x60, 0, 0, 0x20, 0x60, 0, 0, 0x30];
        m.extend_from_slice(
            b"SNDHTITLWings of Death\0COMMJochen Hippel\0\0YEAR1990\0\0##02\0\0TC50\0\0TIME\0\x5a\0\xb4HDNS",
        );
        assert_eq!(detected(&m, "a.sndh"), "sndh");
        let (info, rows) = read(&m, "sndh");
        assert_eq!((info.acodec.as_str(), info.ms), ("SNDH", 90_000));
        assert_eq!(
            (tag(&info, "title"), tag(&info, "artist"), tag(&info, "date")),
            ("Wings of Death", "Jochen Hippel", "1990")
        );
        assert_eq!((tag(&info, "subtunes"), tag(&info, "replay")), ("2 (starts at 1)", "50 Hz, by timer C"));
        assert_eq!(rows, [["1", "1:30"], ["2", "3:00"]]);
    }

    #[test]
    fn the_chip_logs_read_their_tags() {
        // GYM: fixed text fields.
        let mut m = b"GYMX".to_vec();
        put(&mut m, 4, b"Stage 1");
        put(&mut m, 36, b"Streets of Rage");
        put(&mut m, 68, b"1991 Sega");
        put(&mut m, 132, b"a dumper");
        m.resize(428, 0);
        assert_eq!(detected(&m, "a.gym"), "gym");
        let (info, _) = read(&m, "gym");
        assert_eq!(
            (info.acodec.as_str(), tag(&info, "title"), tag(&info, "game")),
            ("GYM", "Stage 1", "Streets of Rage")
        );
        assert_eq!((tag(&info, "copyright"), tag(&info, "dumped by")), ("1991 Sega", "a dumper"));

        // S98 version 3: one chip with its clock, and a tag block.
        let mut m = b"S983".to_vec();
        put(&mut m, 4, &[le32(10), le32(1000), le32(0), le32(0x40), le32(0x30), le32(0), le32(1)].concat());
        put(&mut m, 0x20, &[le32(4), le32(7_987_200)].concat());
        put(&mut m, 0x30, &[0xfd; 16]);
        put(&mut m, 0x40, b"[S98]title=Opening\nartist=Yuzo Koshiro\ngame=Ys\nyear=1987\ns98by=someone\n\0");
        assert_eq!(detected(&m, "a.s98"), "s98");
        let (info, _) = read(&m, "s98");
        assert_eq!(
            (info.acodec.as_str(), tag(&info, "title"), tag(&info, "artist")),
            ("S98", "Opening", "Yuzo Koshiro")
        );
        assert_eq!((tag(&info, "game"), tag(&info, "date"), tag(&info, "ripped by")), ("Ys", "1987", "someone"));
        assert_eq!((tag(&info, "sound chips"), tag(&info, "timer")), ("YM2608 7.99 MHz", "10/1000 s"));
        // Words that begin `S98` are not a log.
        assert_eq!(detected(b"S983 is the model number of the part\n", "a.txt"), "txt");
    }

    #[test]
    fn the_psf_family_reads_its_tag_block_past_the_program() {
        for (ver, id, ext, kind, system) in [
            (0x01, "psf", "a.psf", "PSF", "PlayStation"),
            (0x02, "psf2", "a.psf2", "PSF2", "PlayStation 2"),
            (0x11, "ssf", "a.minissf", "SSF", "Sega Saturn"),
            (0x12, "dcsf", "a.dsf", "DSF", "Sega Dreamcast"),
            (0x21, "n64usf", "a.miniusf", "USF", "Nintendo 64"),
            (0x22, "gsf", "a.gsf", "GSF", "Game Boy Advance"),
            (0x23, "snsf", "a.snsf", "SNSF", "Super Nintendo"),
            (0x24, "2sf", "a.mini2sf", "2SF", "Nintendo DS"),
            (0x25, "ncsf", "a.ncsf", "NCSF", "Nintendo DS (Nitro Composer)"),
            (0x41, "qsf", "a.qsf", "QSF", "Capcom QSound"),
        ] {
            // Four reserved bytes, six of program, then the tags.
            let mut m =
                [b"PSF".to_vec(), vec![ver], le32(4).to_vec(), le32(6).to_vec(), le32(0).to_vec(), vec![0xee; 10]]
                    .concat();
            m.extend_from_slice(b"[TAG]title=Prelude\nartist=Nobuo Uematsu\ngame=Final Fantasy VII\nyear=1997\n");
            m.extend_from_slice(
                b"length=3:05.5\nfade=10\nrippedby=someone\n_lib=ff7.psflib\ncomment=one\ncomment=two\n",
            );
            assert_eq!(detected(&m, ext), id);
            let (info, _) = read(&m, id);
            assert_eq!((info.acodec.as_str(), info.ms, tag(&info, "system")), (kind, 185_500, system));
            assert_eq!(
                (tag(&info, "title"), tag(&info, "artist"), tag(&info, "game")),
                ("Prelude", "Nobuo Uematsu", "Final Fantasy VII")
            );
            assert_eq!(
                (tag(&info, "date"), tag(&info, "fade"), tag(&info, "ripped by")),
                ("1997", "10.000 s", "someone")
            );
            assert_eq!((tag(&info, "library"), tag(&info, "comment")), ("ff7.psflib", "one\ntwo"));
        }
        // A version no member of the family has is not one of them.
        assert_eq!(detected(b"PSF\x7f\0\0\0\0\0\0\0\0\0\0\0\0", "a.bin"), "bin");
    }

    #[test]
    fn lengths_are_read_in_each_way_they_are_written() {
        assert_eq!((clock("83"), clock("1:23.5"), clock("1:02:03")), (Some(83_000), Some(83_500), Some(3_723_000)));
        assert_eq!((clock("1:02,5"), clock(""), clock("soon"), clock("-1")), (Some(62_500), None, None, None));
    }

    /// Every parser, over cut, empty and lying files: none panics, and
    /// none reads forever.
    #[test]
    fn hostile_chiptunes_never_panic() {
        let ids: Vec<&str> =
            ["sid", "nsf", "nsfe", "spc", "gbs", "vgm", "vgz", "ay", "sap", "hes", "kss", "gym", "sndh", "s98"]
                .into_iter()
                .chain(PSF.iter().map(|p| p.1))
                .collect();
        let mut files: Vec<Vec<u8>> =
            vec![Vec::new(), vec![0xff; 4096], a_vgm(), gzip(&a_vgm()), an_spc(true), an_spc(false)];
        for sig in [
            &b"PSID\0\x02"[..],
            b"NESM\x1a",
            b"NSFE\xff\xff\xff\xffINFO",
            b"SNES-SPC700 Sound File Data v0.30\x1a\x1a\x1a",
            b"GBS\x01",
            b"Vgm ",
            b"ZXAYEMUL",
            b"SAP\r\n",
            b"HESM",
            b"KSSX",
            b"GYMX",
            b"\0\0\0\0\0\0\0\0\0\0\0\0SNDH##99TIME",
            b"S983",
            b"PSF\x01\xff\xff\xff\xff\xff\xff\xff\xff",
            b"\x1f\x8b\x08\0",
        ] {
            files.push(sig.to_vec());
            let mut lying = vec![0xff; 2048];
            lying[..sig.len()].copy_from_slice(sig);
            files.push(lying);
        }
        for bytes in &files {
            _ = magic(bytes);
            _ = refine("gzip", bytes);
            let p = crate::scratch::file("c.bin", bytes);
            for cut in [bytes.len(), bytes.len() / 2, 37, 5] {
                let head = &bytes[..cut.min(bytes.len())];
                for id in &ids {
                    _ = probe(&mut File::open(&*p).unwrap(), id, head, bytes.len() as u64);
                    _ = detail(&mut File::open(&*p).unwrap(), id, head);
                }
            }
        }
    }
}
