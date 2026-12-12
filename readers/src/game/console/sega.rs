//! Sega's discs — Sega CD, Saturn, Dreamcast — by the boot sector every
//! one opens with (`IP.BIN`), and the images they are kept in: GDI track
//! lists, DiscJuggler images, MAME's compressed hunks.

use super::{b32, b64, kv, l16, l32, lead};
use crate::game::{Src, ascii, get, hex, sjis, table};
use crate::schema::{Body, Doc};
use crate::sig::Hit;
use crate::util;

/// Where a disc's first sector starts in the file: at once (2048-byte
/// sectors), or behind a raw sector's sync and header (mode 1: 16 bytes,
/// mode 2: 24).
const BASES: [(usize, &str); 3] =
    [(0, "2048-byte sectors"), (16, "raw 2352-byte sectors"), (24, "raw 2352-byte sectors (mode 2)")];

/// The system a boot sector names, and where the sector starts.
fn boot(h: &[u8]) -> Option<(&'static str, usize, &'static str)> {
    BASES.iter().find_map(|(at, layout)| {
        let id = match get(h, *at, 16)? {
            b"SEGA SEGASATURN " => "saturn",
            b"SEGA SEGAKATANA " => "dreamcast",
            b"SEGADISCSYSTEM  " | b"SEGABOOTDISC    " | b"SEGADISC        " | b"SEGADATADISC    " => "segacd",
            _ => return None,
        };
        Some((id, *at, *layout))
    })
}

pub(super) fn magic(h: &[u8]) -> Option<Hit> {
    if h.starts_with(b"MComprHD") {
        return Some(("chd", "CHD header"));
    }
    Some(match boot(h)?.0 {
        "saturn" => ("saturn", "Saturn boot sector"),
        "dreamcast" => ("dreamcast", "Dreamcast boot sector"),
        _ => ("segacd", "Sega CD boot sector"),
    })
}

pub(super) fn read(id: &str, src: &Src) -> Option<Doc> {
    Some(match id {
        "segacd" | "saturn" | "dreamcast" => disc(id, src),
        "gdi" => gdi(src),
        "cdi" => cdi(src),
        "chd" => chd(src),
        _ => return None,
    })
}

/// `YYYYMMDD` as `YYYY-MM-DD`; anything else as it is written.
fn date(s: &str) -> String {
    if s.len() == 8 && s.bytes().all(|c| c.is_ascii_digit()) {
        format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..])
    } else {
        s.to_string()
    }
}

/// Area letters with their names (`JUE` → `Japan, North America, Europe`).
fn areas(s: &str, saturn: bool) -> String {
    let names: Vec<&str> = s
        .chars()
        .filter_map(|c| {
            Some(match c {
                'J' => "Japan",
                'U' => "North America",
                'E' => "Europe",
                'T' if saturn => "Asia (NTSC)",
                'B' if saturn => "Brazil",
                'K' if saturn => "Korea",
                'A' if saturn => "Asia (PAL)",
                'L' if saturn => "Latin America",
                _ => return None,
            })
        })
        .collect();
    names.join(", ")
}

fn disc(id: &str, src: &Src) -> Doc {
    let doc = src.doc(id);
    let Some((kind, at, layout)) = boot(&src.head).filter(|b| b.0 == id) else {
        return src.bytes_view(doc.note("no Sega boot sector at its start"));
    };
    let h = &src.head[at..];
    let f = |o: usize, n: usize| get(h, o, n).map(ascii).unwrap_or_default();
    let doc = doc.meta("hardware id", f(0, 16)).meta("sectors", layout);
    match kind {
        "saturn" => {
            let (title, product, region) = (f(0x60, 112), f(0x20, 10), areas(&f(0x40, 10), true));
            let doc = doc
                .meta("title", &title)
                .meta("maker", f(0x10, 16))
                .meta("product number", &product)
                .meta("version", f(0x2a, 6))
                .meta("date", date(&f(0x30, 8)))
                .meta("device", f(0x38, 8));
            let doc = kv(kv(doc, "areas", &region), "peripherals", f(0x50, 16));
            lead(doc, &[&title, &product, &region])
        }
        "dreamcast" => {
            let (title, product, region) = (f(0x80, 128), f(0x40, 10), areas(&f(0x30, 8), false));
            let doc = doc
                .meta("title", &title)
                .meta("maker", f(0x10, 16))
                .meta("product number", &product)
                .meta("version", f(0x4a, 6))
                .meta("date", date(&f(0x50, 8)))
                .meta("device", f(0x20, 16));
            let doc = kv(kv(doc, "areas", &region), "peripherals", f(0x38, 8));
            let doc = kv(kv(doc, "boot file", f(0x60, 16)), "company", f(0x70, 16));
            lead(doc, &[&title, &product, &region])
        }
        _ => {
            // The game's own header sits one block in: a Mega Drive header.
            let home = get(h, 0x120, 48).map(|t| sjis(t).0).unwrap_or_default();
            let (abroad, serial, region) = (f(0x150, 48), f(0x180, 14), f(0x1f0, 16));
            let title = if abroad.is_empty() { &home } else { &abroad };
            let named = areas(&region, false);
            let doc = kv(doc, "volume", f(0x10, 11)).meta("system", f(0x100, 16));
            let doc = kv(kv(doc, "copyright", f(0x110, 16)), "domestic title", &home);
            let doc = kv(kv(doc, "overseas title", &abroad), "serial", &serial);
            let doc = kv(doc, "regions", if named.is_empty() { region.clone() } else { format!("{region} ({named})") });
            lead(doc, &[title, &serial, &named])
        }
    }
    .body(Body::None)
}

fn gdi(src: &Src) -> Doc {
    let doc = src.doc("gdi");
    let text = String::from_utf8_lossy(&src.head[..src.head.len().min(64 * 1024)]).into_owned();
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let Some(count) = lines.next().and_then(|l| l.parse::<u32>().ok()) else {
        return doc.note("its first line is no track count").body(Body::Text {
            lines: text.lines().count(),
            text,
            lang: None,
            mono: true,
        });
    };
    // `track lba type sector-size file offset`: the file's name may hold
    // spaces, inside quotes.
    let rows: Vec<Vec<String>> = lines
        .filter_map(|l| {
            let t: Vec<&str> = l.split_whitespace().collect();
            if t.len() < 6 {
                return None;
            }
            let kind = match t[2] {
                "0" => "audio",
                "4" => "data",
                other => other,
            };
            let file = t[4..t.len() - 1].join(" ").trim_matches('"').to_string();
            Some(vec![t[0].into(), t[1].into(), kind.into(), t[3].into(), file, t[t.len() - 1].into()])
        })
        .take(999)
        .collect();
    let data = rows.iter().filter(|r| r[2] == "data").count();
    let doc = doc.meta("tracks", count.to_string()).meta("data tracks", data.to_string());
    let doc = if rows.len() as u32 == count {
        doc
    } else {
        doc.note(format!("it says {count} tracks and lists {}", rows.len()))
    };
    lead(doc, &[&util::counted(count as usize, "track", "tracks")])
        .body(table(&["track", "start sector", "type", "sector size", "file", "offset"], rows))
}

fn cdi(src: &Src) -> Doc {
    let doc = src.doc("cdi");
    let t = src.tail(8);
    let (Some(version), Some(off)) = (l32(&t, 0), l32(&t, 4)) else {
        return src.bytes_view(doc.note("too short for a DiscJuggler trailer"));
    };
    let name = match version {
        0x8000_0004 => "DiscJuggler 2",
        0x8000_0005 => "DiscJuggler 3",
        0x8000_0006 => "DiscJuggler 3.5 or later",
        _ => {
            return src
                .bytes_view(doc.note("its last bytes name no DiscJuggler version: the image's layout is not known"));
        }
    };
    // The descriptor sits at the end: counted from the start, or (3.5) back from the end.
    let at = if version == 0x8000_0006 { src.size.checked_sub(off.into()) } else { Some(off.into()) };
    let sessions = at.and_then(|a| src.at(a, 2)).and_then(|s| l16(&s, 0));
    let doc = doc.meta("version", name);
    let doc = kv(doc, "sessions", sessions.map(|s| s.to_string()).unwrap_or_default());
    let doc = kv(doc, "descriptor", at.map(|a| format!("{} at the end", util::size(src.size - a))).unwrap_or_default());
    lead(doc, &[name]).body(Body::None)
}

/// A hash, or nothing when it is all zero (no parent, not computed).
fn sha(b: Option<&[u8]>) -> String {
    b.filter(|b| b.iter().any(|c| *c != 0)).map(hex).unwrap_or_default()
}

fn chd(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("chd");
    let Some(version) = b32(h, 12) else { return doc };
    let doc = doc.meta("version", version.to_string());
    let old = |c: u32| match c {
        0 => "none",
        1 => "zlib",
        2 => "zlib+",
        3 => "A/V",
        _ => "unknown",
    };
    let (doc, logical, meta_at, how) = match version {
        1 | 2 => {
            let unit = if version == 2 { b32(h, 76).unwrap_or(512) } else { 512 };
            let geo = [32, 36, 40].map(|o| u64::from(b32(h, o).unwrap_or(0)));
            let how = old(b32(h, 20).unwrap_or(9));
            let doc = doc
                .meta("compression", how)
                .meta("geometry", format!("{} cylinders, {} heads, {} sectors", geo[0], geo[1], geo[2]));
            let doc = kv(kv(doc, "MD5", sha(get(h, 44, 16))), "parent MD5", sha(get(h, 60, 16)));
            (doc, geo[0] * geo[1] * geo[2] * u64::from(unit), None, how.to_string())
        }
        3 | 4 => {
            let how = old(b32(h, 20).unwrap_or(9));
            let (hunk, sha_at) = if version == 3 { (76, 80) } else { (44, 48) };
            let doc = doc.meta("compression", how).meta("hunk size", util::size(b32(h, hunk).unwrap_or(0).into()));
            let doc = kv(kv(doc, "SHA-1", sha(get(h, sha_at, 20))), "parent SHA-1", sha(get(h, sha_at + 20, 20)));
            let doc = if version == 4 { kv(doc, "raw SHA-1", sha(get(h, 88, 20))) } else { doc };
            (doc, b64(h, 28).unwrap_or(0), b64(h, 36), how.to_string())
        }
        5 => {
            let codecs: Vec<String> =
                (0..4).filter_map(|i| get(h, 16 + i * 4, 4)).filter(|c| c.iter().any(|b| *b != 0)).map(ascii).collect();
            let how = if codecs.is_empty() { "none".to_string() } else { codecs.join(", ") };
            let doc = doc
                .meta("compression", &how)
                .meta("hunk size", util::size(b32(h, 56).unwrap_or(0).into()))
                .meta("unit size", util::size(b32(h, 60).unwrap_or(0).into()));
            let doc = kv(kv(doc, "SHA-1", sha(get(h, 84, 20))), "raw SHA-1", sha(get(h, 64, 20)));
            (kv(doc, "parent SHA-1", sha(get(h, 104, 20))), b64(h, 32).unwrap_or(0), b64(h, 48), how)
        }
        _ => return doc.note("a CHD version this reader does not know").body(Body::None),
    };
    let doc = doc.meta("logical size", util::size(logical));
    // What the hunks hold is said in the metadata chain: tracks of a
    // disc, or a hard disk's geometry.
    let (mut rows, mut media, mut at) = (Vec::new(), "", meta_at.unwrap_or(0));
    while at != 0 && rows.len() < 256 {
        let Some(e) = src.at(at, 16) else { break };
        let (tag, len) = (ascii(&e[..4]), (b32(&e, 4).unwrap_or(0) & 0xff_ffff) as usize);
        media = match tag.as_str() {
            "GDDD" => "hard disk",
            "CHCD" | "CHTR" | "CHT2" => "CD-ROM",
            "CHGT" | "CHGD" => "GD-ROM",
            "DVD" => "DVD",
            "AVAV" | "AVLD" => "LaserDisc",
            _ => media,
        };
        let data = src.at(at + 16, len.min(256)).unwrap_or_default();
        let said = if tag == "CHCD" { format!("{} of track table", util::size(len as u64)) } else { ascii(&data) };
        rows.push(vec![tag, said]);
        at = b64(&e, 8).filter(|n| *n > at).unwrap_or(0);
    }
    let doc = kv(doc, "media", media);
    let doc = lead(doc, &[&format!("version {version}"), media, &util::size(logical), &how]);
    if rows.is_empty() { doc.body(Body::None) } else { doc.body(table(&["tag", "says"], rows)) }
}

#[cfg(test)]
mod tests {
    use super::super::cuts;
    use super::*;
    use crate::game::probe::{meta, view};

    fn put(b: &mut [u8], at: usize, v: &[u8]) {
        b[at..at + v.len()].copy_from_slice(v);
    }

    #[test]
    fn a_saturn_disc_reads_its_boot_sector() {
        let mut s = vec![b' '; 0x100];
        put(&mut s, 0, b"SEGA SEGASATURN SEGA TP T-999   T-99901G  V1.003");
        put(&mut s, 0x30, b"19960822CD-1/1  JTUE");
        put(&mut s, 0x60, b"TEST QUEST");
        // Raw sectors: sync and header first, and an ISO volume further in.
        let mut raw = vec![0u8; 16];
        raw.extend(&s);
        let (id, doc) = view("disc.bin", &raw);
        assert_eq!(id, "saturn");
        assert_eq!(doc.summary, "Sega Saturn disc · TEST QUEST · T-99901G · Japan, Asia (NTSC), North America, Europe");
        assert_eq!((meta(&doc, "date"), meta(&doc, "version")), ("1996-08-22".into(), "V1.003".into()));
        assert_eq!(meta(&doc, "sectors"), "raw 2352-byte sectors");
        s.resize(0x8800, 0);
        put(&mut s, 0x8001, b"CD001");
        let (id, doc) = view("disc.iso", &s);
        assert_eq!(id, "saturn");
        assert_eq!(meta(&doc, "maker"), "SEGA TP T-999");
        cuts("disc.iso", "saturn", &s);
    }

    #[test]
    fn a_dreamcast_and_a_sega_cd_disc_read_theirs() {
        let mut d = vec![b' '; 0x100];
        put(&mut d, 0, b"SEGA SEGAKATANA SEGA ENTERPRISES1234 GD-ROM1/1  JUE     E000F10 T-1234N   V1.00119991231");
        put(&mut d, 0x60, b"1ST_READ.BIN    HOMEBREW CO     DREAM TEST");
        let (id, doc) = view("track03.bin", &d);
        assert_eq!(id, "dreamcast");
        assert_eq!(doc.summary, "Dreamcast disc · DREAM TEST · T-1234N · Japan, North America, Europe");
        assert_eq!((meta(&doc, "boot file"), meta(&doc, "date")), ("1ST_READ.BIN".into(), "1999-12-31".into()));
        assert_eq!(meta(&doc, "company"), "HOMEBREW CO");
        cuts("track03.bin", "dreamcast", &d);

        let mut c = vec![b' '; 0x200];
        put(&mut c, 0, b"SEGADISCSYSTEM  TESTDISC   ");
        put(&mut c, 0x100, b"SEGA MEGA DRIVE (C)T-00 1993.JAN");
        put(&mut c, 0x120, b"\x83\x65\x83\x58\x83\x67");
        put(&mut c, 0x150, b"TEST CD");
        put(&mut c, 0x180, b"GM T-12345 -00");
        put(&mut c, 0x1f0, b"JU");
        let (id, doc) = view("cd.bin", &c);
        assert_eq!(id, "segacd");
        assert_eq!(doc.summary, "Sega CD disc · TEST CD · GM T-12345 -00 · Japan, North America");
        assert_eq!(meta(&doc, "domestic title"), "テスト");
        assert_eq!(meta(&doc, "regions"), "JU (Japan, North America)");
        cuts("cd.bin", "segacd", &c);
    }

    #[test]
    fn a_gdi_lists_its_tracks() {
        let t = "3\n1 0 4 2352 track01.bin 0\n2 756 0 2352 track02.raw 0\n3 45000 4 2352 \"track 03.bin\" 0\n";
        let (id, doc) = view("disc.gdi", t.as_bytes());
        assert_eq!(id, "gdi");
        assert_eq!(doc.summary, "Dreamcast GD-ROM index · 3 tracks");
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[2], ["3", "45000", "data", "2352", "track 03.bin", "0"]);
        assert_eq!(rows[1][2], "audio");
        let (_, doc) = view("bad.gdi", b"hello\n");
        assert!(doc.notes[0].contains("no track count"));
    }

    #[test]
    fn a_discjuggler_image_says_its_version() {
        let mut c = vec![0u8; 64];
        c.extend([2, 0, 9, 9]);
        c.extend(0x8000_0006u32.to_le_bytes());
        c.extend(12u32.to_le_bytes());
        let (id, doc) = view("a.cdi", &c);
        assert_eq!(id, "cdi");
        assert_eq!(doc.summary, "DiscJuggler image · DiscJuggler 3.5 or later");
        assert_eq!(meta(&doc, "sessions"), "2");
        let (_, doc) = view("b.cdi", &[1u8; 64]);
        assert!(doc.notes[0].contains("no DiscJuggler version"));
        cuts("a.cdi", "cdi", &c);
    }

    #[test]
    fn a_chd_says_its_hunks_hashes_and_tracks() {
        let mut c = b"MComprHD".to_vec();
        c.extend(124u32.to_be_bytes());
        c.extend(5u32.to_be_bytes());
        c.extend(b"cdlzcdzlcdfl\0\0\0\0");
        c.extend((700u64 << 20).to_be_bytes());
        c.extend(0u64.to_be_bytes());
        c.extend(124u64.to_be_bytes());
        c.extend(19584u32.to_be_bytes());
        c.extend(2448u32.to_be_bytes());
        c.extend([0x11; 20]);
        c.extend([0x22; 20]);
        c.extend([0; 20]);
        assert_eq!(c.len(), 124);
        let track = b"TRACK:1 TYPE:MODE1_RAW SUBTYPE:NONE FRAMES:1000\0";
        c.extend(b"CHT2");
        c.extend((1u32 << 24 | track.len() as u32).to_be_bytes());
        c.extend(0u64.to_be_bytes());
        c.extend(track);
        let (id, doc) = view("game.chd", &c);
        assert_eq!(id, "chd");
        assert_eq!(doc.summary, "MAME compressed disc · version 5 · CD-ROM · 700.0 MB · cdlz, cdzl, cdfl");
        assert_eq!(meta(&doc, "SHA-1"), "22".repeat(20));
        assert_eq!(meta(&doc, "raw SHA-1"), "11".repeat(20));
        assert_eq!(meta(&doc, "parent SHA-1"), "");
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[0], ["CHT2", "TRACK:1 TYPE:MODE1_RAW SUBTYPE:NONE FRAMES:1000"]);
        cuts("game.chd", "chd", &c);
        // Version 3: a hard disk, zlib, its hashes elsewhere.
        let mut v3 = b"MComprHD".to_vec();
        v3.extend(120u32.to_be_bytes());
        v3.extend(3u32.to_be_bytes());
        v3.resize(120, 0);
        put(&mut v3, 20, &1u32.to_be_bytes());
        put(&mut v3, 28, &(1u64 << 30).to_be_bytes());
        put(&mut v3, 76, &4096u32.to_be_bytes());
        put(&mut v3, 80, &[0x33; 20]);
        let (_, doc) = view("hd.chd", &v3);
        assert_eq!(doc.summary, "MAME compressed disc · version 3 · 1.0 GB · zlib");
        assert_eq!(meta(&doc, "SHA-1"), "33".repeat(20));
    }
}
