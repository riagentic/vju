//! GameCube, Wii and Switch: discs and the wrappers emulators keep them
//! in, packages, executables and saves.

use super::{b16, b32, b64, kv, l32, l64, lead};
use crate::game::{Members, Src, ascii, embedded, get, hex, picture, printable, sjis, table};
use crate::schema::{Body, Doc, Section, utc};
use crate::sig::Hit;
use crate::util;

/// The words every GameCube (at 0x1C) and Wii (at 0x18) disc carries.
const GC_WORD: u32 = 0xC233_9F3D;
const WII_WORD: u32 = 0x5D1C_9EA3;

/// The system a disc header names: a six-letter game id and a magic word.
fn disc_kind(h: &[u8]) -> Option<&'static str> {
    if !get(h, 0, 6)?.iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    if b32(h, 0x1c) == Some(GC_WORD) {
        Some("GameCube")
    } else if b32(h, 0x18) == Some(WII_WORD) {
        Some("Wii")
    } else {
        None
    }
}

/// A GameCube CISO: a block size, then a map of ones and zeros (a PSP
/// CSO, which opens with the same four letters, keeps its header size
/// there).
fn gc_ciso(h: &[u8]) -> bool {
    h.starts_with(b"CISO")
        && l32(h, 4).is_some_and(|b| b.is_power_of_two() && b >= 0x8000)
        && get(h, 8, 64).is_some_and(|m| m.iter().all(|c| *c <= 1))
}

/// A game card's size, by its header's size byte.
fn xci_size(code: u8) -> Option<&'static str> {
    Some(match code {
        0xfa => "1 GB",
        0xf8 => "2 GB",
        0xf0 => "4 GB",
        0xe0 => "8 GB",
        0xe1 => "16 GB",
        0xe2 => "32 GB",
        _ => return None,
    })
}

pub(super) fn magic(h: &[u8]) -> Option<Hit> {
    match disc_kind(h) {
        Some("GameCube") => return Some(("gamecube", "GameCube disc header")),
        Some(_) => return Some(("wii", "Wii disc header")),
        None => {}
    }
    if h.starts_with(b"WBFS") && matches!(h.get(8), Some(9..=16)) {
        Some(("wbfs", "WBFS header"))
    } else if h.starts_with(b"RVZ\x01") || h.starts_with(b"WIA\x01") {
        Some(("rvz", "RVZ / WIA header"))
    } else if gc_ciso(h) {
        Some(("gc-ciso", "CISO header and block map"))
    } else if l32(h, 0) == Some(0xB10B_C001) && l32(h, 4).is_some_and(|t| t <= 1) {
        Some(("gcz", "GCZ header"))
    } else if b32(h, 0) == Some(0x20) && matches!(get(h, 4, 4), Some(b"Is\0\0" | b"ib\0\0" | b"Bk\0\0")) {
        Some(("wii-wad", "Wii WAD header"))
    } else if get(h, 0x10, 4) == Some(b"NRO0") {
        Some(("nro", "NRO header"))
    } else if h.starts_with(b"NSO0") {
        Some(("nso", "NSO header"))
    } else if h.starts_with(b"PFS0") {
        Some(("nsp", "PFS0 header"))
    } else if get(h, 0x100, 4) == Some(b"HEAD") && h.get(0x10d).is_some_and(|c| xci_size(*c).is_some()) {
        Some(("xci", "game card header"))
    } else if matches!(get(h, 0x200, 4), Some(b"NCA3" | b"NCA2")) {
        Some(("nca", "decrypted NCA header"))
    } else {
        None
    }
}

pub(super) fn read(id: &str, src: &Src) -> Option<Doc> {
    Some(match id {
        "gamecube" => gamecube(src),
        "wii" => wii(src),
        "wbfs" => wbfs(src),
        "rvz" => rvz(src),
        "gc-ciso" => ciso(src),
        "gcz" => gcz(src),
        "wii-wad" => wad(src),
        "dol" => dol(src),
        "rel" => rel(src),
        "gci" => gci(src),
        "nro" => nro(src),
        "nso" => nso(src),
        "nsp" => nsp(src),
        "xci" => xci(src),
        "nca" => nca(src),
        _ => return None,
    })
}

/// A maker code with its name, where the code is a well-known one.
fn maker(code: &str) -> String {
    let name = match code {
        "01" => "Nintendo",
        "08" => "Capcom",
        "41" => "Ubisoft",
        "4F" => "Eidos",
        "51" => "Acclaim",
        "52" => "Activision",
        "5D" => "Midway",
        "5G" => "Hudson",
        "64" => "LucasArts",
        "69" => "Electronic Arts",
        "78" => "THQ",
        "8P" => "Sega",
        "A4" => "Konami",
        "AF" => "Namco",
        "B2" => "Bandai",
        "E9" => "Natsume",
        "EB" => "Atlus",
        "GD" => "Square Enix",
        _ => return code.to_string(),
    };
    format!("{code} ({name})")
}

/// The region a game id's fourth letter names.
fn region_of(c: u8) -> &'static str {
    match c {
        b'E' => "USA",
        b'P' => "Europe",
        b'J' => "Japan",
        b'K' => "Korea",
        b'W' => "Taiwan",
        b'D' => "Germany",
        b'F' => "France",
        b'S' => "Spain",
        b'I' => "Italy",
        b'U' => "Australia",
        _ => "",
    }
}

/// What a GameCube or Wii disc's first bytes say of the game: `h` is the
/// disc header, as far as its wrapper keeps it plain.
fn disc(doc: Doc, h: &[u8]) -> Doc {
    let Some(kind) = disc_kind(h) else {
        return doc.note("no plain disc header inside: the game is not named");
    };
    let id = ascii(&h[..6]);
    let title = sjis(get(h, 0x20, 0x60).or(h.get(0x20..)).unwrap_or_default()).0;
    let region = region_of(h[3]);
    let doc = doc.meta("system", kind).meta("title", &title).meta("game id", &id).meta("maker", maker(&id[4..6]));
    let doc =
        kv(doc, "region", region).meta("disc", (u32::from(h[6]) + 1).to_string()).meta("revision", h[7].to_string());
    lead(doc, &[&title, &id, region])
}

fn gamecube(src: &Src) -> Doc {
    let h = &src.head;
    let doc = disc(src.doc("gamecube"), h);
    let date = get(h, 0x2440, 10).filter(|d| printable(d)).map(ascii).unwrap_or_default();
    let doc = kv(doc, "apploader date", date);
    let (Some(off), Some(len)) = (b32(h, 0x424), b32(h, 0x428)) else { return doc };
    let listing = src.at(off.into(), len as usize).filter(|_| len <= 16 << 20).and_then(|fst| fst_listing(&fst));
    match listing {
        Some(m) => m.listed(doc, ("file", "files")),
        None => doc.note("the disc's file table could not be read"),
    }
}

/// A GameCube file system table as a listing: twelve bytes an entry (a
/// folder says where it ends), then the names.
fn fst_listing(fst: &[u8]) -> Option<Members> {
    let n = b32(fst, 8)? as usize;
    let names = n.checked_mul(12).filter(|s| n > 0 && *s <= fst.len())?;
    let (mut m, mut dirs) = (Members::default(), Vec::<(usize, String)>::new());
    for i in 1..n {
        while dirs.last().is_some_and(|d| d.0 <= i) {
            dirs.pop();
        }
        let e = &fst[i * 12..i * 12 + 12];
        let raw = fst.get(names + (b32(e, 0)? & 0xff_ffff) as usize..)?;
        let name = sjis(&raw[..raw.len().min(256)]).0;
        let path = format!("{}{name}", dirs.last().map_or("", |d| d.1.as_str()));
        let v = b32(e, 8)?;
        if e[0] == 0 {
            m.push(path, v.into(), v.into(), "");
        } else if dirs.len() < 64 {
            dirs.push((v as usize, path + "/"));
        }
    }
    Some(m)
}

fn wii(src: &Src) -> Doc {
    let doc = disc(src.doc("wii"), &src.head);
    let mut kinds = Vec::new();
    for g in 0..4u64 {
        let Some(t) = src.at(0x40000 + g * 8, 8) else { break };
        let (n, off) = (b32(&t, 0).unwrap_or(0).min(16), u64::from(b32(&t, 4).unwrap_or(0)) << 2);
        for e in src.at(off, n as usize * 8).unwrap_or_default().as_chunks::<8>().0.iter() {
            kinds.push(match b32(e, 4) {
                Some(0) => "data",
                Some(1) => "update",
                Some(2) => "channel",
                _ => "other",
            });
        }
    }
    let doc = kv(doc, "partitions", kinds.join(", "));
    let region = match src.at(0x4e000, 4).and_then(|r| b32(&r, 0)) {
        Some(0) => "Japan",
        Some(1) => "USA",
        Some(2) => "Europe",
        Some(4) => "Korea",
        _ => "",
    };
    let doc = kv(doc, "disc region", region);
    if src.head.get(0x61).is_some_and(|c| *c != 0) {
        doc.meta("encryption", "off")
    } else {
        doc.note("its partitions are encrypted: the files inside are not listed")
    }
}

fn wbfs(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("wbfs");
    let (Some(sectors), Some(&hd), Some(&wb)) = (b32(h, 4), h.get(8), h.get(9)) else { return doc };
    if !(9..=16).contains(&hd) || wb > 40 {
        return doc.note("the WBFS header's sector sizes make no sense");
    }
    let at = 1usize << hd;
    let discs = get(h, 12, at - 12).map_or(0, |t| t.iter().filter(|c| **c != 0).count());
    let doc = doc
        .meta("device size", util::size(u64::from(sectors) << hd))
        .meta("WBFS sector", util::size(1u64 << wb))
        .meta("discs", discs.to_string());
    disc(doc, get(h, at, 0x100).unwrap_or_default())
}

fn rvz(src: &Src) -> Doc {
    let h = &src.head;
    let kind = if h.starts_with(b"RVZ") { "RVZ" } else { "WIA" };
    let doc = src.doc("rvz").meta("container", kind);
    let (Some(size), Some(method), Some(chunk)) = (b64(h, 0x24), b32(h, 0x4c), b32(h, 0x54)) else { return doc };
    let method = match method {
        0 => "none",
        1 => "purge",
        2 => "bzip2",
        3 => "LZMA",
        4 => "LZMA2",
        5 => "Zstandard",
        _ => "unknown",
    };
    let doc = doc
        .meta("disc size", util::size(size))
        .meta("compression", method)
        .meta("chunk size", util::size(chunk.into()))
        .meta("disc SHA-1", hex(get(h, 0x10, 20).unwrap_or_default()));
    disc(doc, get(h, 0x58, 0x80).unwrap_or_default())
}

fn ciso(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("gc-ciso");
    let (Some(block), Some(map)) = (l32(h, 4), get(h, 8, 0x7ff8)) else { return doc };
    let used = map.iter().filter(|c| **c == 1).count();
    let doc = doc
        .meta("block size", util::size(block.into()))
        .meta("blocks stored", format!("{used} ({})", util::size(used as u64 * u64::from(block))));
    // The first block, when it is stored, opens with the disc header.
    disc(doc, if map[0] == 1 { get(h, 0x8000, 0x100).unwrap_or_default() } else { &[] })
}

fn gcz(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("gcz");
    let (Some(kind), Some(packed), Some(size), Some(block), Some(n)) =
        (l32(h, 4), l64(h, 8), l64(h, 16), l32(h, 24), l32(h, 28))
    else {
        return doc;
    };
    let doc = doc
        .meta("disc size", util::size(size))
        .meta("compressed size", util::size(packed))
        .meta("block size", util::size(block.into()))
        .meta("blocks", n.to_string())
        .meta("system", if kind == 1 { "Wii" } else { "GameCube" });
    // The first block holds the disc header: plain when its pointer's top
    // bit is set, else a zlib stream.
    let first = l64(h, 32).and_then(|p| {
        let at = 32u64.checked_add(u64::from(n).checked_mul(12)?)?.checked_add(p & !(1 << 63))?;
        let raw = src.at(at, 0x400.min(src.size.saturating_sub(at)) as usize)?;
        if p >> 63 == 1 {
            return Some(raw);
        }
        use std::io::Read;
        let mut out = Vec::new();
        // A cut stream still gives the bytes before the cut.
        let _ = flate2::read::ZlibDecoder::new(&raw[..]).take(0x100).read_to_end(&mut out);
        Some(out)
    });
    let h = first.unwrap_or_default();
    // The system is said above: the inner header adds the game.
    let mut inner = disc(doc, &h);
    if let Some(i) = inner.meta.iter().rposition(|m| m.k == "system") {
        inner.meta.remove(i);
    }
    inner
}

/// `n` rounded up to the 64 bytes a WAD's parts are aligned to.
fn align64(n: u64) -> u64 {
    n.div_ceil(64) * 64
}

fn wad(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("wii-wad");
    let kind = match get(h, 4, 2) {
        Some(b"Is") => "installable title",
        Some(b"ib") => "boot2 image",
        _ => "backup",
    };
    let doc = doc.meta("type", kind);
    let (Some(certs), Some(ticket), Some(tmd_len), Some(data)) = (b32(h, 8), b32(h, 0x10), b32(h, 0x14), b32(h, 0x18))
    else {
        return doc;
    };
    let doc = doc
        .meta("certificates", util::size(certs.into()))
        .meta("ticket", util::size(ticket.into()))
        .meta("title metadata", util::size(tmd_len.into()))
        .meta("data", util::size(data.into()));
    let at = 0x40 + align64(certs.into()) + align64(ticket.into());
    // An RSA-2048 signature: the metadata proper starts 0x140 in.
    let Some(t) = src.at(at, (tmd_len as usize).min(1 << 20)).filter(|t| b32(t, 0) == Some(0x10001)) else {
        return doc.note("its title metadata is not the signed kind this reader knows");
    };
    let (Some(ios), Some(title), Some(region), Some(version), Some(n)) =
        (b64(&t, 0x184), b64(&t, 0x18c), b16(&t, 0x19c), b16(&t, 0x1dc), b16(&t, 0x1de))
    else {
        return doc;
    };
    let low = (title as u32).to_be_bytes();
    let code = if printable(&low) { format!(" ({})", ascii(&low)) } else { String::new() };
    let class = match title >> 32 {
        0x1 => "system title",
        0x1_0000 => "disc game data",
        0x1_0001 => "channel",
        0x1_0002 => "system channel",
        0x1_0004 => "game channel",
        0x1_0005 => "downloadable content",
        0x1_0008 => "hidden channel",
        _ => "",
    };
    let region = match region {
        0 => "Japan",
        1 => "USA",
        2 => "Europe",
        3 => "region free",
        4 => "Korea",
        _ => "",
    };
    let id = format!("{:08x}-{:08x}{code}", title >> 32, title as u32);
    let doc = kv(doc.meta("title id", &id), "title kind", class);
    let doc = kv(doc, "region", region).meta("title version", version.to_string());
    let doc = if ios >> 32 == 1 { doc.meta("needs", format!("IOS {}", ios as u32)) } else { doc };
    let rows: Vec<Vec<String>> = (0..usize::from(n))
        .map_while(|i| get(&t, 0x1e4 + i * 36, 36))
        .map(|c| {
            let kind = match b16(c, 6) {
                Some(1) => "normal".to_string(),
                Some(0x8001) => "shared".to_string(),
                Some(0x4001) => "downloadable".to_string(),
                k => format!("0x{:04x}", k.unwrap_or(0)),
            };
            vec![
                b16(c, 4).unwrap_or(0).to_string(),
                format!("{:08x}", b32(c, 0).unwrap_or(0)),
                kind,
                util::size(b64(c, 8).unwrap_or(0)),
                hex(&c[16..36]),
            ]
        })
        .collect();
    let doc = doc.meta("contents", n.to_string());
    lead(doc, &[kind, &id, region]).body(table(&["index", "content id", "type", "size", "SHA-1"], rows))
}

/// Whether a head holds a DOL's section table: every used section
/// lies past the header and loads into the console's RAM, and the
/// entry point is inside one of the code sections.
pub(super) fn dol_like(h: &[u8]) -> bool {
    let (Some(_), Some(entry)) = (get(h, 0, 0x100), b32(h, 0xe0)) else { return false };
    let section =
        |i: usize| (b32(h, i * 4).unwrap_or(0), b32(h, 0x48 + i * 4).unwrap_or(0), b32(h, 0x90 + i * 4).unwrap_or(0));
    let used: Vec<(usize, (u32, u32, u32))> = (0..18).map(|i| (i, section(i))).filter(|(_, s)| s.2 != 0).collect();
    let sane = used
        .iter()
        .all(|(_, (off, addr, size))| *off >= 0x100 && off % 4 == 0 && addr >> 24 == 0x80 && *size < 1 << 26);
    let runs = used
        .iter()
        .any(|(i, (_, addr, size))| *i < 7 && entry >= *addr && u64::from(entry) < u64::from(*addr) + u64::from(*size));
    !used.is_empty() && sane && runs && h[0xe4..0x100].iter().all(|c| *c == 0)
}

fn dol(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("dol");
    let mut sections = Vec::new();
    for i in 0..18 {
        let (Some(off), Some(addr), Some(size)) = (b32(h, i * 4), b32(h, 0x48 + i * 4), b32(h, 0x90 + i * 4)) else {
            return src.bytes_view(doc.note("shorter than a DOL header"));
        };
        if size == 0 {
            continue;
        }
        // Code and data load into the console's RAM, from the file's own bytes.
        if u64::from(off) + u64::from(size) > src.size || off < 0x100 || addr >> 28 != 8 {
            return src
                .bytes_view(doc.note("its section table points outside the file or the console's memory: no DOL"));
        }
        let name = if i < 7 { format!("text{i}") } else { format!("data{}", i - 7) };
        sections.push(Section { name, offset: off.into(), size: size.into(), note: format!("loads at 0x{addr:08x}") });
    }
    let (bss, bss_len, entry) = (b32(h, 0xd8).unwrap_or(0), b32(h, 0xdc).unwrap_or(0), b32(h, 0xe0).unwrap_or(0));
    let doc = doc
        .meta("entry point", format!("0x{entry:08x}"))
        .meta("bss", format!("{} at 0x{bss:08x}", util::size(bss_len.into())))
        .meta("sections", sections.len().to_string());
    lead(doc, &[&util::counted(sections.len(), "section", "sections")]).body(Body::Sections { sections })
}

fn rel(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("rel");
    let (Some(id), Some(n), Some(table_at), Some(version), Some(bss)) =
        (b32(h, 0), b32(h, 0xc), b32(h, 0x10), b32(h, 0x1c), b32(h, 0x20))
    else {
        return src.bytes_view(doc.note("shorter than a REL header"));
    };
    if !(1..=3).contains(&version) || n > 256 || u64::from(table_at) + u64::from(n) * 8 > src.size {
        return src.bytes_view(doc.note("its header names no REL version or a section table outside the file"));
    }
    let sections = (0..n as usize)
        .filter_map(|i| {
            let (off, size) = (b32(h, table_at as usize + i * 8)?, b32(h, table_at as usize + i * 8 + 4)?);
            let note = match (off, off & 1) {
                (0, _) => "no bytes in the file (bss)",
                (_, 1) => "code",
                _ => "data",
            };
            (size > 0).then(|| Section {
                name: format!("section {i}"),
                offset: (off & !1).into(),
                size: size.into(),
                note: note.into(),
            })
        })
        .collect::<Vec<_>>();
    let doc = doc
        .meta("module id", id.to_string())
        .meta("version", version.to_string())
        .meta("bss", util::size(bss.into()))
        .meta("sections", sections.len().to_string());
    lead(doc, &[&format!("module {id}"), &format!("version {version}")]).body(Body::Sections { sections })
}

/// A GameCube colour: 15-bit RGB when its top bit is set, else 4-bit
/// RGB with three bits of alpha.
fn rgb5a3(v: u16) -> [u8; 4] {
    let s = |c: u16, max: u16| (u32::from(c & max) * 255 / u32::from(max)) as u8;
    if v & 0x8000 != 0 {
        [s(v >> 10, 31), s(v >> 5, 31), s(v, 31), 255]
    } else {
        [s(v >> 8, 15), s(v >> 4, 15), s(v, 15), s(v >> 12, 7)]
    }
}

/// A save's 96×32 banner as RGBA: `fmt` 1 is 8-bit indices in 8×4 tiles
/// with a palette after them, 2 is colours in 4×4 tiles.
fn banner(data: &[u8], fmt: u8) -> Option<Vec<u8>> {
    const W: usize = 96;
    const H: usize = 32;
    let (tw, pal) = match fmt & 3 {
        1 => (8, Some(get(data, W * H, 512)?)),
        2 => (4, None),
        _ => return None,
    };
    let mut out = vec![0u8; W * H * 4];
    let mut i = 0;
    for by in (0..H).step_by(4) {
        for bx in (0..W).step_by(tw) {
            for y in 0..4 {
                for x in 0..tw {
                    let c = match pal {
                        Some(p) => b16(p, usize::from(*data.get(i)?) * 2)?,
                        None => b16(data, i * 2)?,
                    };
                    i += 1;
                    out[((by + y) * W + bx + x) * 4..][..4].copy_from_slice(&rgb5a3(c));
                }
            }
        }
    }
    Some(out)
}

fn gci(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("gci");
    let ok = get(h, 0, 0x40).is_some_and(|d| printable(&d[..6]) && d[6] == 0xff);
    if !ok {
        return src.bytes_view(doc.note("its first bytes are no GameCube save's directory entry"));
    }
    let id = ascii(&h[..6]);
    let name = sjis(&h[8..0x28]).0;
    let region = region_of(h[3]);
    let blocks = b16(h, 0x38).unwrap_or(0);
    let stamp = i64::from(b32(h, 0x28).unwrap_or(0)) + 946_684_800;
    let doc = doc.meta("game id", &id).meta("maker", maker(&id[4..6]));
    let doc = kv(doc, "region", region)
        .meta("file name", &name)
        .meta("modified", utc(stamp))
        .meta("blocks", format!("{blocks} ({})", util::size(u64::from(blocks) * 0x2000)))
        .meta("copies", h[0x35].to_string());
    let data = &h[0x40..];
    let comment = |n: usize| {
        let at = (b32(h, 0x3c).unwrap_or(u32::MAX) as usize).checked_add(n * 32)?;
        Some(sjis(get(data, at, 32)?).0)
    };
    let (title, about) = (comment(0).unwrap_or_default(), comment(1).unwrap_or_default());
    let doc = kv(kv(doc, "comment", &title), "comment 2", &about);
    let doc = lead(doc, &[&title, &id, region]);
    let fmt = h[7];
    let drawn = data.get(b32(h, 0x2c).unwrap_or(u32::MAX) as usize..).and_then(|d| banner(d, fmt));
    match drawn.and_then(|px| picture(96, 32, &px, 4)) {
        Some(body) => {
            doc.meta("banner", if fmt & 3 == 1 { "96×32, 256 colours" } else { "96×32, direct colour" }).body(body)
        }
        None => doc.meta("banner", "none"),
    }
}

/// A UTF-8 field up to its first NUL.
fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

fn nro(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("nro");
    let (Some(size), Some(text), Some(ro), Some(data), Some(bss)) =
        (l32(h, 0x18), l32(h, 0x24), l32(h, 0x2c), l32(h, 0x34), l32(h, 0x38))
    else {
        return doc;
    };
    let doc = doc
        .meta("code", util::size(text.into()))
        .meta("read-only data", util::size(ro.into()))
        .meta("data", util::size(data.into()))
        .meta("bss", util::size(bss.into()))
        .meta("build id", hex(get(h, 0x40, 0x20).unwrap_or_default()));
    // What a homebrew menu shows sits after the program: an icon, the
    // title block (NACP) and a file system.
    let base = u64::from(size);
    let Some(a) = src.at(base, 0x38).filter(|a| a.starts_with(b"ASET")) else {
        return doc.meta("assets", "none");
    };
    let part = |at: usize, cap: u64| {
        let (off, len) = (l64(&a, at)?, l64(&a, at + 8)?);
        src.at(base.checked_add(off)?, len.min(cap) as usize).filter(|_| len > 0)
    };
    let mut doc = doc;
    let mut facts = Vec::new();
    if let Some(n) = part(0x18, 0x4000) {
        // Sixteen languages, each a name and an author: the first one filled.
        let named = (0..16).find_map(|l| Some(l * 0x300).filter(|at| n.get(*at).is_some_and(|c| *c != 0)));
        if let Some(at) = named {
            let (title, author) =
                (cstr(get(&n, at, 0x200).unwrap_or_default()), cstr(get(&n, at + 0x200, 0x100).unwrap_or_default()));
            doc = kv(kv(doc, "title", &title), "author", &author);
            facts.extend([title, author]);
        }
        let version = cstr(get(&n, 0x3060, 0x10).unwrap_or_default());
        doc = kv(doc, "version", &version);
        facts.push(version);
    }
    if let Some(len) = l64(&a, 0x30).filter(|l| *l > 0) {
        doc = doc.meta("file system", util::size(len));
    }
    let doc = lead(doc, &facts.iter().map(String::as_str).collect::<Vec<_>>());
    match part(8, 8 << 20).and_then(|icon| embedded(&icon)) {
        Some(body) => doc.meta("icon", "shown").body(body),
        None => doc.meta("icon", "none"),
    }
}

fn nso(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("nso");
    let Some(flags) = l32(h, 0xc) else { return doc };
    let mut sections = Vec::new();
    for (i, name) in ["text", "rodata", "data"].iter().enumerate() {
        let (Some(off), Some(mem), Some(size), Some(packed)) =
            (l32(h, 0x10 + i * 16), l32(h, 0x14 + i * 16), l32(h, 0x18 + i * 16), l32(h, 0x60 + i * 4))
        else {
            return doc;
        };
        let how = if flags >> i & 1 == 1 { "LZ4" } else { "stored" };
        let note = format!("{} in memory at 0x{mem:x}, {how}", util::size(size.into()));
        sections.push(Section { name: name.to_string(), offset: off.into(), size: packed.into(), note });
    }
    let doc = doc
        .meta("bss", util::size(l32(h, 0x3c).unwrap_or(0).into()))
        .meta("build id", hex(get(h, 0x40, 0x20).unwrap_or_default()))
        .meta("compressed", if flags & 7 != 0 { "yes (LZ4)" } else { "no" });
    doc.body(Body::Sections { sections })
}

/// A partition file system's members (`PFS0`: 24 bytes an entry; `HFS0`:
/// 64), names from the string table after the entries.
fn pfs(h: &[u8], entry: usize) -> Option<Members> {
    let (n, names_len) = (l32(h, 4)? as usize, l32(h, 8)? as usize);
    let names_at = n.checked_mul(entry)?.checked_add(16)?;
    let names = get(h, names_at, names_len).or(h.get(names_at..))?;
    let mut m = Members::default();
    for i in 0..n {
        let e = get(h, 16 + i * entry, entry)?;
        let name = cstr(names.get(l32(e, 16)? as usize..).unwrap_or_default());
        let size = l64(e, 8)?;
        m.push(name, size, size, "");
    }
    Some(m)
}

fn nsp(src: &Src) -> Doc {
    let doc = src.doc("nsp");
    match pfs(&src.head, 24) {
        Some(m) => {
            let n = util::counted(m.count, "file", "files");
            m.listed(lead(doc, &[&n]), ("file", "files"))
        }
        None => doc.note("its file table is cut short"),
    }
}

fn xci(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("xci");
    let (Some(&code), Some(end), Some(fs_at), Some(fs_len)) =
        (h.get(0x10d), l32(h, 0x118), l64(h, 0x130), l64(h, 0x138))
    else {
        return doc;
    };
    let card = xci_size(code).unwrap_or("unknown size");
    let doc = doc
        .meta("card size", card)
        .meta("used", util::size((u64::from(end) + 1) * 0x200))
        .meta("package id", format!("{:016x}", l64(h, 0x110).unwrap_or(0)));
    let doc = lead(doc, &[&format!("{card} card")]);
    let root = src.at(fs_at, fs_len.min(1 << 20) as usize).filter(|r| r.starts_with(b"HFS0"));
    match root.and_then(|r| pfs(&r, 64)) {
        Some(m) => m.listed(doc, ("partition", "partitions")),
        None => doc.note("its partition table could not be read"),
    }
}

fn nca(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("nca");
    let Some(magic) = get(h, 0x200, 4).filter(|m| matches!(*m, b"NCA3" | b"NCA2")) else {
        return doc
            .meta("header", "encrypted")
            .note("its header is encrypted with the console's keys: nothing inside is named")
            .body(Body::None);
    };
    let kind = match h.get(0x205) {
        Some(0) => "program",
        Some(1) => "meta",
        Some(2) => "control",
        Some(3) => "manual",
        Some(4) => "data",
        Some(5) => "public data",
        _ => "unknown",
    };
    let from = if h.get(0x204) == Some(&1) { "game card" } else { "download" };
    let id = format!("{:016x}", l64(h, 0x210).unwrap_or(0));
    let doc = doc
        .meta("header", format!("decrypted ({})", ascii(magic)))
        .meta("content", kind)
        .meta("distribution", from)
        .meta("title id", &id)
        .meta("content size", util::size(l64(h, 0x208).unwrap_or(0)));
    lead(doc, &[kind, &id])
}

#[cfg(test)]
mod tests {
    use super::super::cuts;
    use super::*;
    use crate::game::probe::{meta, pixels, view};

    /// A disc header: id, disc, revision, a magic word, a title.
    fn header(id: &[u8; 6], word: u32, at: usize, title: &str) -> Vec<u8> {
        let mut h = vec![0u8; 0x100];
        h[..6].copy_from_slice(id);
        h[6] = 1;
        h[7] = 2;
        h[at..at + 4].copy_from_slice(&word.to_be_bytes());
        h[0x20..0x20 + title.len()].copy_from_slice(title.as_bytes());
        h
    }

    fn put(b: &mut Vec<u8>, at: usize, v: &[u8]) {
        if b.len() < at + v.len() {
            b.resize(at + v.len(), 0);
        }
        b[at..at + v.len()].copy_from_slice(v);
    }

    #[test]
    fn a_gamecube_disc_names_its_game_and_lists_its_files() {
        let mut d = header(b"GTSE01", GC_WORD, 0x1c, "Test Game");
        put(&mut d, 0x2440, b"2001/11/14");
        // A table of root, a folder holding one file, and one file after.
        let names = b"\0data\0a.bin\0boot.txt\0";
        let mut fst = Vec::new();
        for (flag, name, a, b) in [(1u32, 0u32, 0u32, 4u32), (1, 1, 0, 3), (0, 6, 0x9000, 77), (0, 12, 0xa000, 5)] {
            fst.extend((flag << 24 | name).to_be_bytes());
            fst.extend(a.to_be_bytes());
            fst.extend(b.to_be_bytes());
        }
        fst.extend(names);
        put(&mut d, 0x424, &0x3000u32.to_be_bytes());
        put(&mut d, 0x428, &(fst.len() as u32).to_be_bytes());
        put(&mut d, 0x3000, &fst);
        let (id, doc) = view("game.iso", &d);
        assert_eq!(id, "gamecube");
        assert_eq!(doc.summary, "GameCube disc · Test Game · GTSE01 · USA");
        assert_eq!(meta(&doc, "maker"), "01 (Nintendo)");
        assert_eq!((meta(&doc, "disc"), meta(&doc, "revision")), ("2".into(), "2".into()));
        assert_eq!(meta(&doc, "apploader date"), "2001/11/14");
        let Body::Archive { entries, .. } = &doc.body else { panic!("{:?}", doc.body) };
        let got: Vec<_> = entries.iter().map(|e| (e.name.as_str(), e.size)).collect();
        assert_eq!(got, [("data/a.bin", 77), ("boot.txt", 5)]);
        cuts("game.gcm", "gamecube", &d);
    }

    #[test]
    fn a_wii_disc_says_its_partitions_and_that_they_are_locked() {
        let mut d = header(b"RTSP01", WII_WORD, 0x18, "Wii Test");
        put(&mut d, 0x40000, &2u32.to_be_bytes());
        put(&mut d, 0x40004, &(0x40020u32 >> 2).to_be_bytes());
        put(&mut d, 0x40020, &[0, 1, 0, 0, 0, 0, 0, 1, 0, 2, 0, 0, 0, 0, 0, 0]);
        put(&mut d, 0x4e000, &2u32.to_be_bytes());
        let (id, doc) = view("game.iso", &d);
        assert_eq!(id, "wii");
        assert_eq!(doc.summary, "Wii disc · Wii Test · RTSP01 · Europe");
        assert_eq!(meta(&doc, "partitions"), "update, data");
        assert_eq!(meta(&doc, "disc region"), "Europe");
        assert!(doc.notes.iter().any(|n| n.contains("encrypted")));
        cuts("game.iso", "wii", &d);
    }

    #[test]
    fn disc_wrappers_name_the_game_inside() {
        let inner = header(b"RTSJ8P", WII_WORD, 0x18, "Inside");
        // WBFS: the disc header's copy one device sector in.
        let mut w = b"WBFS".to_vec();
        w.extend(1000u32.to_be_bytes());
        w.extend([9, 21, 0, 0, 1]);
        put(&mut w, 0x200, &inner);
        let (id, doc) = view("a.wbfs", &w);
        assert_eq!(id, "wbfs");
        assert_eq!(doc.summary, "Wii WBFS disc · Inside · RTSJ8P · Japan");
        assert_eq!((meta(&doc, "discs"), meta(&doc, "maker")), ("1".into(), "8P (Sega)".into()));
        cuts("a.wbfs", "wbfs", &w);
        // RVZ: the first 128 bytes of the disc in its second header.
        let mut r = b"RVZ\x01".to_vec();
        put(&mut r, 0x24, &(4u64 << 30).to_be_bytes());
        put(&mut r, 0x4c, &5u32.to_be_bytes());
        put(&mut r, 0x54, &0x20000u32.to_be_bytes());
        put(&mut r, 0x58, &inner[..0x80]);
        let (id, doc) = view("a.rvz", &r);
        assert_eq!(id, "rvz");
        assert_eq!((meta(&doc, "compression"), meta(&doc, "disc size")), ("Zstandard".into(), "4.0 GB".into()));
        assert_eq!(meta(&doc, "title"), "Inside");
        cuts("a.rvz", "rvz", &r);
        // CISO: a block map, the first block stored.
        let gc = header(b"GTSE01", GC_WORD, 0x1c, "Cube");
        let mut c = b"CISO".to_vec();
        c.extend(0x200000u32.to_le_bytes());
        c.extend([1, 0, 1]);
        put(&mut c, 0x8000, &gc);
        let (id, doc) = view("a.ciso", &c);
        assert_eq!(id, "gc-ciso");
        assert_eq!((meta(&doc, "blocks stored"), meta(&doc, "title")), ("2 (4.0 MB)".into(), "Cube".into()));
        cuts("a.ciso", "gc-ciso", &c);
        // GCZ: the first block a zlib stream.
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&gc).unwrap();
        let z = z.finish().unwrap();
        let mut g = 0xB10B_C001u32.to_le_bytes().to_vec();
        g.extend(0u32.to_le_bytes());
        g.extend((z.len() as u64).to_le_bytes());
        g.extend(0x100u64.to_le_bytes());
        g.extend(0x100u32.to_le_bytes());
        g.extend(1u32.to_le_bytes());
        g.extend(0u64.to_le_bytes());
        g.extend(0u32.to_le_bytes());
        g.extend(&z);
        let (id, doc) = view("a.gcz", &g);
        assert_eq!(id, "gcz");
        assert_eq!(doc.summary, "Dolphin GCZ disc · Cube · GTSE01 · USA");
        assert_eq!(doc.meta.iter().filter(|m| m.k == "system").count(), 1);
        cuts("a.gcz", "gcz", &g);
    }

    #[test]
    fn a_wii_wad_says_its_title_and_contents() {
        let mut w = vec![0u8; 0x40];
        w[..8].copy_from_slice(b"\0\0\0\x20Is\0\0");
        let mut tmd = vec![0u8; 0x1e4 + 36];
        tmd[..4].copy_from_slice(&0x10001u32.to_be_bytes());
        tmd[0x184..0x18c].copy_from_slice(&0x1_0000_0024u64.to_be_bytes());
        tmd[0x18c..0x194].copy_from_slice(&0x0001_0001_4841_4445u64.to_be_bytes());
        tmd[0x19c..0x19e].copy_from_slice(&1u16.to_be_bytes());
        tmd[0x1dc..0x1de].copy_from_slice(&3u16.to_be_bytes());
        tmd[0x1de..0x1e0].copy_from_slice(&1u16.to_be_bytes());
        tmd[0x1e4 + 6..0x1e4 + 8].copy_from_slice(&1u16.to_be_bytes());
        tmd[0x1e4 + 8..0x1e4 + 16].copy_from_slice(&2048u64.to_be_bytes());
        w[8..12].copy_from_slice(&0x30u32.to_be_bytes());
        w[0x10..0x14].copy_from_slice(&0x50u32.to_be_bytes());
        w[0x14..0x18].copy_from_slice(&(tmd.len() as u32).to_be_bytes());
        put(&mut w, 0x40 + 0x40 + 0x80, &tmd);
        let (id, doc) = view("a.wad", &w);
        assert_eq!(id, "wii-wad");
        assert_eq!(doc.summary, "Wii WAD package · installable title · 00010001-48414445 (HADE) · USA");
        assert_eq!((meta(&doc, "title kind"), meta(&doc, "needs")), ("channel".into(), "IOS 36".into()));
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[0][..4], ["0", "00000000", "normal", "2.0 KB"]);
        cuts("a.wad", "wii-wad", &w);
    }

    #[test]
    fn executables_list_their_sections() {
        let mut d = vec![0u8; 0x300];
        d[..4].copy_from_slice(&0x100u32.to_be_bytes());
        d[0x48..0x4c].copy_from_slice(&0x8000_3100u32.to_be_bytes());
        d[0x90..0x94].copy_from_slice(&0x200u32.to_be_bytes());
        d[0xe0..0xe4].copy_from_slice(&0x8000_3100u32.to_be_bytes());
        let (id, doc) = view("boot.dol", &d);
        assert_eq!(id, "dol");
        assert_eq!(meta(&doc, "entry point"), "0x80003100");
        let Body::Sections { sections } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!((sections[0].name.as_str(), sections[0].offset, sections[0].size), ("text0", 0x100, 0x200));
        // A file that is no DOL says so and shows its bytes.
        let (_, doc) = view("x.dol", &[0xffu8; 0x200]);
        assert!(matches!(doc.body, Body::Hex { .. }) && doc.notes[0].contains("no DOL"));
        cuts("boot.dol", "dol", &d);
        let mut r = vec![0u8; 0x80];
        r[..4].copy_from_slice(&7u32.to_be_bytes());
        r[0xc..0x10].copy_from_slice(&2u32.to_be_bytes());
        r[0x10..0x14].copy_from_slice(&0x40u32.to_be_bytes());
        r[0x1c..0x20].copy_from_slice(&3u32.to_be_bytes());
        r[0x48..0x4c].copy_from_slice(&0x61u32.to_be_bytes());
        r[0x4c..0x50].copy_from_slice(&0x10u32.to_be_bytes());
        let (id, doc) = view("m.rel", &r);
        assert_eq!(id, "rel");
        assert_eq!(doc.summary, "GameCube / Wii module · module 7 · version 3");
        let Body::Sections { sections } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!((sections[0].offset, sections[0].note.as_str()), (0x60, "code"));
        cuts("m.rel", "rel", &r);
    }

    #[test]
    fn a_gamecube_save_draws_its_banner() {
        let mut s = vec![0u8; 0x40 + 0x2000];
        s[..6].copy_from_slice(b"GTSP01");
        s[6] = 0xff;
        s[7] = 2;
        s[8..16].copy_from_slice(b"save.dat");
        s[0x28..0x2c].copy_from_slice(&86_400u32.to_be_bytes());
        s[0x2c..0x30].copy_from_slice(&0x40u32.to_be_bytes());
        s[0x38..0x3a].copy_from_slice(&1u16.to_be_bytes());
        s[0x3c..0x40].copy_from_slice(&0u32.to_be_bytes());
        s[0x40..0x49].copy_from_slice(b"Test Save");
        s[0x60..0x66].copy_from_slice(b"File 1");
        // Direct colour: the first 4×4 tile red, the second half-clear green.
        for i in 0..96 * 32 {
            let v: u16 = if i < 16 {
                0x8000 | 31 << 10
            } else if i < 32 {
                0x30f0
            } else {
                0x8000 | 31
            };
            s[0x80 + i * 2..0x82 + i * 2].copy_from_slice(&v.to_be_bytes());
        }
        let (id, doc) = view("save.gci", &s);
        assert_eq!(id, "gci");
        assert_eq!(doc.summary, "GameCube save · Test Save · GTSP01 · Europe");
        assert_eq!((meta(&doc, "comment 2"), meta(&doc, "file name")), ("File 1".into(), "save.dat".into()));
        assert_eq!(meta(&doc, "modified"), "2000-01-02 00:00:00 UTC");
        crate::game::probe::keep_png(&doc, "gc-1");
        let (w, h, px) = pixels(&doc);
        assert_eq!((w, h), (384, 128));
        let at = |x: usize, y: usize| px[(y * 384 + x) * 4..][..4].to_vec();
        assert_eq!(at(0, 0), [255, 0, 0, 255]);
        assert_eq!(at(15, 15), [255, 0, 0, 255]);
        assert_eq!(at(16, 0), [0, 255, 0, 109]);
        assert_eq!(at(32, 0), [0, 0, 255, 255]);
        assert_eq!(at(0, 16), [0, 0, 255, 255]);
        // Indexed: every pixel entry 1 of the palette after the pixels.
        s[7] = 1;
        s[0x80..0x80 + 96 * 32].fill(1);
        let pal = 0x80 + 96 * 32;
        s[pal + 2..pal + 4].copy_from_slice(&(0x8000u16 | 31 << 5).to_be_bytes());
        let (_, doc) = view("save.gci", &s);
        assert_eq!(pixels(&doc).2[..4], [0, 255, 0, 255]);
        cuts("save.gci", "gci", &s);
    }

    #[test]
    fn a_switch_homebrew_shows_its_icon_and_title() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([9, 8, 7, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        // The icon is a JPEG in a real file: any picture the window knows is shown.
        let mut n = vec![0u8; 0x100];
        n[0x10..0x14].copy_from_slice(b"NRO0");
        n[0x18..0x1c].copy_from_slice(&0x100u32.to_le_bytes());
        n[0x24..0x28].copy_from_slice(&0x80u32.to_le_bytes());
        let mut nacp = vec![0u8; 0x4000];
        nacp[0x300..0x308].copy_from_slice(b"My Brew\0");
        nacp[0x500..0x503].copy_from_slice(b"Dev");
        nacp[0x3060..0x3065].copy_from_slice(b"1.2.0");
        let mut aset = b"ASET\0\0\0\0".to_vec();
        aset.extend(0x38u64.to_le_bytes());
        aset.extend((png.len() as u64).to_le_bytes());
        aset.extend((0x38 + png.len() as u64).to_le_bytes());
        aset.extend(0x4000u64.to_le_bytes());
        aset.extend([0u8; 16]);
        n.extend(&aset);
        n.extend(&png);
        n.extend(&nacp);
        let (id, doc) = view("brew.nro", &n);
        assert_eq!(id, "nro");
        assert_eq!(doc.summary, "Switch homebrew (NRO) · My Brew · Dev · 1.2.0");
        assert_eq!(meta(&doc, "code"), "128 B");
        assert!(matches!(doc.body, Body::Image { width: 4, height: 4, .. }));
        cuts("brew.nro", "nro", &n);
        let (_, doc) = view("bare.nro", &n[..0x100]);
        assert_eq!(meta(&doc, "assets"), "none");
    }

    #[test]
    fn switch_packages_list_what_they_hold() {
        let mut p = b"PFS0".to_vec();
        p.extend(2u32.to_le_bytes());
        p.extend(12u32.to_le_bytes());
        p.extend(0u32.to_le_bytes());
        for (off, size, name) in [(0u64, 100u64, 0u32), (100, 50, 6)] {
            p.extend(off.to_le_bytes());
            p.extend(size.to_le_bytes());
            p.extend(name.to_le_bytes());
            p.extend(0u32.to_le_bytes());
        }
        p.extend(b"a.nca\0b.tik\0");
        let (id, doc) = view("game.nsp", &p);
        assert_eq!(id, "nsp");
        assert_eq!(doc.summary, "Switch package (NSP) · 2 files");
        let Body::Archive { entries, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!((entries[1].name.as_str(), entries[1].size), ("b.tik", 50));
        cuts("game.nsp", "nsp", &p);

        let mut x = vec![0u8; 0x400];
        x[0x100..0x104].copy_from_slice(b"HEAD");
        x[0x10d] = 0xe0;
        x[0x118..0x11c].copy_from_slice(&0xfffu32.to_le_bytes());
        x[0x130..0x138].copy_from_slice(&0x200u64.to_le_bytes());
        x[0x138..0x140].copy_from_slice(&0x60u64.to_le_bytes());
        let mut hfs = b"HFS0".to_vec();
        hfs.extend(1u32.to_le_bytes());
        hfs.extend(7u32.to_le_bytes());
        hfs.extend(0u32.to_le_bytes());
        let mut e = vec![0u8; 0x40];
        e[8..16].copy_from_slice(&0x8000u64.to_le_bytes());
        hfs.extend(&e);
        hfs.extend(b"secure\0");
        put(&mut x, 0x200, &hfs);
        let (id, doc) = view("game.xci", &x);
        assert_eq!(id, "xci");
        assert_eq!(doc.summary, "Switch game card · 8 GB card");
        assert_eq!(meta(&doc, "used"), "2.0 MB");
        let Body::Archive { entries, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("secure", 0x8000));
        cuts("game.xci", "xci", &x);

        let mut s = b"NSO0".to_vec();
        s.resize(0x100, 0);
        s[0xc] = 1;
        s[0x10..0x14].copy_from_slice(&0x100u32.to_le_bytes());
        s[0x18..0x1c].copy_from_slice(&0x4000u32.to_le_bytes());
        s[0x60..0x64].copy_from_slice(&0x1000u32.to_le_bytes());
        let (id, doc) = view("main.nso", &s);
        assert_eq!(id, "nso");
        let Body::Sections { sections } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!((sections[0].size, sections[0].note.as_str()), (0x1000, "16.0 KB in memory at 0x0, LZ4"));
        assert_eq!(sections[1].note, "0 B in memory at 0x0, stored");
        cuts("main.nso", "nso", &s);

        // An NCA as it ships says only that it is locked; a decrypted one, what it is.
        let (id, doc) = view("x.nca", &[0x9au8; 0x400]);
        assert_eq!(id, "nca");
        assert_eq!(meta(&doc, "header"), "encrypted");
        let mut c = vec![0u8; 0x400];
        c[0x200..0x204].copy_from_slice(b"NCA3");
        c[0x205] = 2;
        c[0x210..0x218].copy_from_slice(&0x0100_0000_0000_1000u64.to_le_bytes());
        let (id, doc) = view("plain", &c);
        assert_eq!(id, "nca");
        assert_eq!(doc.summary, "Switch content archive · control · 0100000000001000");
        cuts("x.nca", "nca", &c);
    }
}
