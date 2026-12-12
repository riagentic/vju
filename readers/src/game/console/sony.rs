//! PlayStation, from the first console to the PS4 and the handhelds:
//! executables, memory cards and saves, packages and their parameters.

use super::{b16, b32, b64, kv, l16, l32, l64, lead};
use crate::game::{Members, Src, ascii, embedded, get, hex, picture, printable, sjis, table, valid};
use crate::schema::{Body, Doc};
use crate::sig::Hit;
use crate::util;

/// A raw memory card: `MC`, zeros, and the frame's XOR checksum.
fn raw_card(h: &[u8]) -> bool {
    h.len() >= 0x2000 && h.starts_with(b"MC") && h[2..0x7f].iter().all(|c| *c == 0) && h[0x7f] == 0x0e
}

pub(super) fn magic(h: &[u8]) -> Option<Hit> {
    if h.starts_with(b"PS-X EXE") {
        Some(("psx-exe", "PS-X EXE header"))
    } else if raw_card(h) {
        Some(("ps1-memcard", "memory card header frame"))
    } else if h.starts_with(b"123-456-STD") {
        Some(("ps1-memcard", "DexDrive header"))
    } else if h.starts_with(b"\0PMV") {
        Some(("ps1-memcard", "PSP virtual memory card header"))
    } else if h.starts_with(b"CFU\0") {
        Some(("ps2-save", "CodeBreaker save header"))
    } else if h.starts_with(b"Ps2PowerSave") {
        Some(("ps2-save", "Action Replay Max save header"))
    } else if h.starts_with(b"\0PBP") {
        Some(("pbp", "PBP header"))
    } else if h.starts_with(b"\0PSF") {
        Some(("sfo", "SFO header"))
    } else if h.starts_with(b"CISO") && l32(h, 16).is_some_and(|b| b.is_power_of_two() && b >= 512) {
        Some(("cso", "CSO header"))
    } else if h.starts_with(b"\x7fPKG") || h.starts_with(b"\x7fCNT") {
        Some(("ps-pkg", "PlayStation package header"))
    } else if h.starts_with(b"SCE\0") || h.starts_with(b"\x4f\x15\x3d\x1d") {
        Some(("self", "signed executable header"))
    } else {
        None
    }
}

pub(super) fn read(id: &str, src: &Src) -> Option<Doc> {
    Some(match id {
        "psx-exe" => exe(src),
        "ps1-memcard" => memcard(src),
        "ps2-save" => ps2_save(src),
        "pbp" => pbp(src),
        "sfo" => sfo_file(src),
        "cso" => cso(src),
        "ps-pkg" => pkg(src),
        "self" => self_file(src),
        _ => return None,
    })
}

fn exe(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("psx-exe");
    let (Some(pc), Some(load), Some(len), Some(stack)) = (l32(h, 0x10), l32(h, 0x18), l32(h, 0x1c), l32(h, 0x30))
    else {
        return doc;
    };
    // The licence line names the region the executable was built for.
    let marker = get(h, 0x4c, 0x60).map(ascii).unwrap_or_default();
    let region = ["Japan", "North America", "Europe"].into_iter().find(|r| marker.contains(r)).unwrap_or("");
    let doc = doc
        .meta("entry point", format!("0x{pc:08x}"))
        .meta("loads at", format!("0x{load:08x}"))
        .meta("code and data", util::size(len.into()))
        .meta("stack", format!("0x{stack:08x}"));
    let doc = kv(kv(doc, "region", region), "marker", &marker);
    let whole = u64::from(len) + 0x800 == src.size;
    let doc = if whole {
        doc
    } else {
        doc.note(format!(
            "its header counts {} after the header, the file holds {}",
            util::size(len.into()),
            util::size(src.size.saturating_sub(0x800))
        ))
    };
    lead(doc, &[region, &util::size(len.into())]).body(Body::None)
}

/// A save's file name as its region and product code: `BASLUS-00000GAME`
/// is America's `SLUS-00000`.
fn product(name: &str) -> (String, &'static str) {
    let region = match name.as_bytes().get(..2) {
        Some(b"BI") => "Japan",
        Some(b"BA") => "America",
        Some(b"BE") => "Europe",
        _ => "",
    };
    (name.get(2..12).filter(|c| c.as_bytes()[4] == b'-').unwrap_or("").to_string(), region)
}

/// The XOR of a 128-byte frame's first 127 bytes: its last byte.
fn frame_ok(f: &[u8]) -> bool {
    f.len() == 0x80 && f[..0x7f].iter().fold(0, |x, c| x ^ c) == f[0x7f]
}

/// A save's 16×16 icon as RGBA: sixteen 15-bit colours, a nibble a
/// pixel (the low one first); an all-zero colour is clear.
fn icon(block: &[u8]) -> Option<Vec<u8>> {
    let (pal, px) = (get(block, 0x60, 32)?, get(block, 0x80, 128)?);
    let mut out = Vec::with_capacity(16 * 16 * 4);
    for i in 0..256 {
        let n = usize::from(px[i / 2] >> (i % 2 * 4) & 15);
        let c = l16(pal, n * 2)?;
        let s = |v: u16| ((v & 31) * 255 / 31) as u8;
        out.extend([s(c), s(c >> 5), s(c >> 10), if c == 0 { 0 } else { 255 }]);
    }
    Some(out)
}

fn memcard(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("ps1-memcard");
    let (base, wrap) = if h.starts_with(b"123-456-STD") {
        (3904, "DexDrive image")
    } else if h.starts_with(b"\0PMV") {
        (0x80, "PSP virtual card")
    } else {
        (0, "raw card")
    };
    let Some(card) = h.get(base..).filter(|c| c.len() >= 0x2000 && c.starts_with(b"MC")) else {
        return src.bytes_view(doc.note("no memory card header (`MC`) where one belongs"));
    };
    let mut doc = doc.meta("image", wrap).meta("header checksum", valid(frame_ok(&card[..0x80])));
    let (mut icons, mut free, mut used, mut first) = (Vec::new(), 0, 0, String::new());
    for slot in 1..16 {
        let d = &card[slot * 0x80..][..0x80];
        match l32(d, 0) {
            Some(0xa0) => free += 1,
            Some(0x51) => {
                let name = ascii(&d[0x0a..0x1e]);
                let (code, region) = product(&name);
                let blocks = (l32(d, 4).unwrap_or(0) as usize).div_ceil(0x2000);
                used += blocks;
                let block = get(card, slot * 0x2000, 0x2000).filter(|b| b.starts_with(b"SC"));
                let title = block.map(|b| sjis(&b[4..0x44]).0).unwrap_or_else(|| "(no save header)".into());
                let mut line = vec![title.clone(), if code.is_empty() { name } else { code }, region.to_string()];
                line.push(format!(
                    "{} ({})",
                    util::counted(blocks, "block", "blocks"),
                    util::size(blocks as u64 * 0x2000)
                ));
                if !frame_ok(d) {
                    line.push("directory checksum invalid".into());
                }
                line.retain(|p| !p.is_empty());
                doc = doc.meta(format!("slot {slot}"), line.join(" · "));
                if first.is_empty() {
                    first = title;
                }
                icons.push(block.and_then(icon).unwrap_or_else(|| vec![0; 1024]));
            }
            _ => {}
        }
    }
    let saves = icons.len();
    let doc = doc.meta("saves", saves.to_string()).meta("blocks", format!("{used} used, {free} free of 15"));
    let more = if saves > 1 { format!("and {} more", saves - 1) } else { String::new() };
    let doc = lead(doc, &[&util::counted(saves, "save", "saves"), &first, &more]);
    if saves == 0 {
        return doc.body(Body::None);
    }
    // One sheet of the icons, in slot order, five a row.
    const CELL: usize = 18;
    let (cols, rows) = (saves.min(5), saves.div_ceil(5));
    let (w, hgt) = (cols * CELL, rows * CELL);
    let mut sheet = vec![0u8; w * hgt * 4];
    for (i, px) in icons.iter().enumerate() {
        let (ox, oy) = (i % 5 * CELL + 1, i / 5 * CELL + 1);
        for y in 0..16 {
            sheet[((oy + y) * w + ox) * 4..][..64].copy_from_slice(&px[y * 64..y * 64 + 64]);
        }
    }
    match picture(w as u32, hgt as u32, &sheet, 8) {
        Some(body) => doc.note("the saves' icons, in slot order").body(body),
        None => doc,
    }
}

/// A PS2 directory time (`0, sec, min, hour, day, month, year`).
fn stamp(b: &[u8]) -> String {
    match (get(b, 0, 8), l16(b, 6)) {
        (Some(t), Some(y)) if y > 0 => format!("{y:04}-{:02}-{:02} {:02}:{:02}:{:02}", t[5], t[4], t[3], t[2], t[1]),
        _ => String::new(),
    }
}

fn ps2_save(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("ps2-save");
    if h.starts_with(b"CFU\0") {
        let name = get(h, 0x14, 32).map(ascii).unwrap_or_default();
        let title = get(h, 0x5c, 72).map(|t| sjis(t).0).unwrap_or_default();
        let (code, region) = product(&name);
        let doc = doc.meta("kind", "CodeBreaker save").meta("folder", &name);
        let doc = kv(kv(kv(doc, "product code", &code), "region", region), "title", &title);
        let doc = kv(doc, "created", stamp(h.get(0x34..).unwrap_or_default()));
        let doc = kv(doc, "modified", stamp(h.get(0x3c..).unwrap_or_default()))
            .meta("size", util::size(l32(h, 0xc).unwrap_or(0).into()))
            .meta("compressed", util::size(l32(h, 0x10).unwrap_or(0).into()))
            .note("its files are encrypted and compressed: they are not listed");
        return lead(doc, &[&name, region]).body(Body::None);
    }
    if h.starts_with(b"Ps2PowerSave") {
        let name = get(h, 0x10, 32).map(ascii).unwrap_or_default();
        let (code, region) = product(&name);
        let doc = doc.meta("kind", "Action Replay Max save").meta("folder", &name);
        let doc = kv(kv(doc, "product code", &code), "region", region)
            .meta("icon file", get(h, 0x30, 32).map(ascii).unwrap_or_default())
            .meta("files", l32(h, 0x54).unwrap_or(0).to_string())
            .meta("size", util::size(l32(h, 0x58).unwrap_or(0).into()))
            .meta("compressed", util::size(l32(h, 0x50).unwrap_or(0).into()))
            .note("its files are compressed (LZARI): they are not listed");
        return lead(doc, &[&name, region]).body(Body::None);
    }
    // A PSU: 512-byte directory entries, a file's bytes after its entry,
    // padded to 1024.
    let entry = |at: usize| {
        let e = get(h, at, 512)?;
        let mode = l32(e, 0)?;
        (mode & 0x8000 != 0 && mode & 0x30 != 0)
            .then(|| (mode & 0x20 != 0, l32(e, 4).unwrap_or(0), ascii(&e[0x40..0x40 + 32]), e))
    };
    let Some((true, count, name, e)) = entry(0) else {
        return src.bytes_view(doc.note("its first bytes are no PS2 save folder entry"));
    };
    let (code, region) = product(&name);
    let doc = doc.meta("kind", "EMS adapter save (PSU)").meta("folder", &name);
    let doc = kv(kv(doc, "product code", &code), "region", region);
    let doc = kv(kv(doc, "created", stamp(&e[8..])), "modified", stamp(&e[0x18..]));
    let (mut m, mut at) = (Members::default(), 512usize);
    for _ in 0..count.min(4096) {
        let Some((dir, size, name, e)) = entry(at) else { break };
        at += 512;
        if !dir {
            m.push(name, size.into(), size.into(), &stamp(&e[0x18..]));
            at = at.saturating_add((size as usize).div_ceil(1024) * 1024);
        }
    }
    let n = util::counted(m.count, "file", "files");
    m.listed(lead(doc, &[&name, region, &n]), ("file", "files"))
}

/// A parameter file's keys and values, in the file's order, with each
/// value's kind.
fn sfo(b: &[u8]) -> Option<Vec<[String; 3]>> {
    if !b.starts_with(b"\0PSF") {
        return None;
    }
    let (keys, data, n) = (l32(b, 8)? as usize, l32(b, 12)? as usize, l32(b, 16)? as usize);
    let mut out = Vec::new();
    for i in 0..n.min(1024) {
        let e = get(b, 20 + i * 16, 16)?;
        let tail = b.get(keys.checked_add(l16(e, 0)?.into())?..)?;
        let key = ascii(&tail[..tail.len().min(64)]);
        let (fmt, len) = (l16(e, 2)?, l32(e, 4)? as usize);
        let raw = get(b, data.checked_add(l32(e, 12)? as usize)?, len)?;
        let (value, kind) = match fmt {
            0x0404 => (l32(raw, 0).map(|v| v.to_string()).unwrap_or_default(), "number"),
            0x0204 | 0x0004 => {
                let end = raw.iter().position(|c| *c == 0).unwrap_or(raw.len());
                (String::from_utf8_lossy(&raw[..end]).into_owned(), "text")
            }
            _ => (hex(&raw[..raw.len().min(32)]), "bytes"),
        };
        out.push([key, value, kind.to_string()]);
    }
    Some(out)
}

/// The parameters a person reads first, as meta and summary facts.
fn sfo_facts(mut doc: Doc, params: &[[String; 3]]) -> Doc {
    let find = |k: &str| params.iter().find(|p| p[0] == k).map(|p| p[1].replace('\n', " ")).unwrap_or_default();
    let category = match find("CATEGORY").as_str() {
        "UG" => "UG (UMD game)".to_string(),
        "EG" => "EG (downloaded game)".to_string(),
        "MG" => "MG (memory stick game)".to_string(),
        "MS" => "MS (save data)".to_string(),
        "ME" => "ME (PlayStation game)".to_string(),
        "DG" => "DG (disc game)".to_string(),
        "HG" => "HG (hard disk game)".to_string(),
        "SD" => "SD (save data)".to_string(),
        "gd" => "gd (game)".to_string(),
        "gp" => "gp (patch)".to_string(),
        "ac" => "ac (additional content)".to_string(),
        other => other.to_string(),
    };
    let id = [find("DISC_ID"), find("TITLE_ID")].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
    let version = [find("DISC_VERSION"), find("APP_VER"), find("VERSION")]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    doc = kv(doc, "title", find("TITLE"));
    doc = kv(doc, "title id", &id);
    doc = kv(doc, "category", &category);
    doc = kv(doc, "version", &version);
    doc = kv(doc, "needs system", [find("PSP_SYSTEM_VER"), find("PS3_SYSTEM_VER")].concat());
    doc = kv(doc, "content id", find("CONTENT_ID"));
    doc = kv(doc, "save title", find("SAVEDATA_TITLE"));
    doc = kv(doc, "save detail", find("SAVEDATA_DETAIL"));
    lead(doc, &[&find("TITLE"), &id, &version])
}

fn sfo_table(params: Vec<[String; 3]>) -> Body {
    table(&["key", "value", "kind"], params.into_iter().map(Vec::from).collect())
}

fn sfo_file(src: &Src) -> Doc {
    let doc = src.doc("sfo");
    match sfo(&src.head) {
        Some(params) => {
            let doc = sfo_facts(doc, &params).meta("parameters", params.len().to_string());
            doc.body(sfo_table(params))
        }
        None => src.bytes_view(doc.note("its parameter table is cut short")),
    }
}

fn pbp(src: &Src) -> Doc {
    const PARTS: [&str; 8] =
        ["PARAM.SFO", "ICON0.PNG", "ICON1.PMF", "PIC0.PNG", "PIC1.PNG", "SND0.AT3", "DATA.PSP", "DATA.PSAR"];
    let h = &src.head;
    let doc = src.doc("pbp");
    let Some(offs) = (0..8).map(|i| l32(h, 8 + i * 4).map(u64::from)).collect::<Option<Vec<_>>>() else { return doc };
    let part = |i: usize| {
        let end = offs.get(i + 1).copied().unwrap_or(src.size);
        (offs[i], end.saturating_sub(offs[i]))
    };
    let mut doc = doc;
    for (i, name) in PARTS.iter().enumerate() {
        if part(i).1 > 0 {
            doc = doc.meta(*name, util::size(part(i).1));
        }
    }
    let params = src.at(part(0).0, part(0).1.min(1 << 20) as usize).and_then(|b| sfo(&b));
    if let Some(p) = &params {
        doc = sfo_facts(doc, p);
    }
    let icon = src.at(part(1).0, part(1).1.min(8 << 20) as usize).and_then(|b| embedded(&b));
    match (icon, params) {
        (Some(body), _) => doc.note("its icon (ICON0.PNG)").body(body),
        (None, Some(p)) => doc.body(sfo_table(p)),
        (None, None) => doc.body(Body::None),
    }
}

fn cso(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("cso");
    let (Some(total), Some(block), Some(&version)) = (l64(h, 8), l32(h, 16), h.get(20)) else { return doc };
    let blocks = total.div_ceil(u64::from(block.max(1)));
    let doc = doc
        .meta("disc size", util::size(total))
        .meta("block size", util::size(block.into()))
        .meta("blocks", blocks.to_string())
        .meta("version", version.to_string())
        .meta("ratio", format!("{:.0}% of the disc", src.size as f64 * 100.0 / total.max(1) as f64));
    lead(doc, &[&format!("{} disc", util::size(total))]).body(Body::None)
}

fn pkg(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("ps-pkg");
    let id_at = |at: usize| get(h, at, 36).filter(|c| printable(c)).map(ascii).unwrap_or_default();
    if h.starts_with(b"\x7fCNT") {
        let kind = match b32(h, 0x74) {
            Some(0x1a) => "game",
            Some(0x1b) => "additional content",
            Some(0x1c) => "additional content without data",
            Some(0x1e) => "patch",
            _ => "",
        };
        let id = id_at(0x40);
        let doc = kv(kv(doc.meta("system", "PlayStation 4"), "content id", &id), "content", kind);
        let doc = doc.meta("table entries", b32(h, 0x10).unwrap_or(0).to_string());
        return lead(doc, &["PlayStation 4", &id, kind]).body(Body::None);
    }
    let (Some(rev), Some(kind), Some(items), Some(total), Some(data)) =
        (b16(h, 4), b16(h, 6), b32(h, 0x14), b64(h, 0x18), b64(h, 0x28))
    else {
        return doc;
    };
    let system = match kind {
        1 => "PlayStation 3",
        2 => "PSP / PS Vita",
        _ => "",
    };
    let id = id_at(0x30);
    let doc = kv(doc, "system", system).meta("build", if rev & 0x8000 != 0 { "retail (signed)" } else { "debug" });
    let doc = kv(doc, "content id", &id)
        .meta("items", items.to_string())
        .meta("package size", util::size(total))
        .meta("data", util::size(data))
        .meta("digest", hex(get(h, 0x60, 16).unwrap_or_default()));
    let doc = if total == src.size {
        doc
    } else {
        doc.note(format!("its header counts {}, the file holds {}", util::size(total), util::size(src.size)))
    };
    lead(doc, &[system, &id]).note("its items are encrypted: they are not listed").body(Body::None)
}

fn self_file(src: &Src) -> Doc {
    let h = &src.head;
    let doc = src.doc("self");
    if h.starts_with(b"\x4f\x15\x3d\x1d") {
        let doc = doc
            .meta("system", "PlayStation 4")
            .meta("file size", util::size(l64(h, 0x10).unwrap_or(0)))
            .meta("segments", l16(h, 0x18).unwrap_or(0).to_string());
        return lead(doc, &["PlayStation 4"]).body(Body::None);
    }
    // The PS3 writes its header big-endian, the Vita little-endian.
    let (system, kind, head_len, data_len) = match (b32(h, 4), l32(h, 4)) {
        (Some(2), _) => ("PlayStation 3", b16(h, 0xa), b64(h, 0x10), b64(h, 0x18)),
        (_, Some(3)) => ("PS Vita", l16(h, 0xa), l64(h, 0x10), l64(h, 0x18)),
        _ => return doc.note("a signed-file version this reader does not know").body(Body::None),
    };
    let kind = match kind {
        Some(1) => "executable (SELF)",
        Some(2) => "revocation list",
        Some(3) => "system package",
        Some(4) => "security policy profile",
        _ => "",
    };
    let doc = kv(doc.meta("system", system), "kind", kind)
        .meta("header", util::size(head_len.unwrap_or(0)))
        .meta("data", util::size(data_len.unwrap_or(0)));
    lead(doc, &[system, kind]).note("its code is encrypted: no sections are shown").body(Body::None)
}

#[cfg(test)]
mod tests {
    use super::super::cuts;
    use super::*;
    use crate::game::probe::{meta, pixels, view};

    fn put(b: &mut [u8], at: usize, v: &[u8]) {
        b[at..at + v.len()].copy_from_slice(v);
    }

    fn seal(frame: &mut [u8]) {
        frame[0x7f] = frame[..0x7f].iter().fold(0, |x, c| x ^ c);
    }

    /// A card with two saves: slot 1 (two blocks, a red icon with a clear
    /// corner) and slot 3 (one block, a kana title).
    fn card() -> Vec<u8> {
        let mut c = vec![0u8; 0x20000];
        put(&mut c, 0, b"MC");
        seal(&mut c[..0x80]);
        for slot in 1..16 {
            put(&mut c, slot * 0x80, &0xa0u32.to_le_bytes());
            put(&mut c, slot * 0x80 + 8, &[0xff, 0xff]);
        }
        for (slot, state, size, name) in
            [(1, 0x51u32, 0x4000u32, &b"BASLUS-00001GAME"[..]), (2, 0x53, 0, b""), (3, 0x51, 0x2000, b"BISLPS-00002X")]
        {
            let d = slot * 0x80;
            put(&mut c, d, &state.to_le_bytes());
            put(&mut c, d + 4, &size.to_le_bytes());
            put(&mut c, d + 0x0a, name);
        }
        for slot in 1..16 {
            seal(&mut c[slot * 0x80..slot * 0x80 + 0x80]);
        }
        let b = 0x2000;
        put(&mut c, b, b"SC\x11\x02");
        put(&mut c, b + 4, b"MY SAVE");
        put(&mut c, b + 0x62, &31u16.to_le_bytes());
        c[b + 0x80..b + 0x100].fill(0x11);
        c[b + 0x80] = 0x10;
        let b = 0x6000;
        put(&mut c, b, b"SC\x11\x01");
        put(&mut c, b + 4, b"\x83\x5a\x81\x5b\x83\x75");
        put(&mut c, b + 0x64, &(31u16 << 10).to_le_bytes());
        c[b + 0x80..b + 0x100].fill(0x22);
        c
    }

    #[test]
    fn a_memory_card_lists_its_saves_and_draws_their_icons() {
        let c = card();
        let (id, doc) = view("card.mcr", &c);
        assert_eq!(id, "ps1-memcard");
        assert_eq!(doc.summary, "PlayStation memory card · 2 saves · MY SAVE · and 1 more");
        assert_eq!(meta(&doc, "header checksum"), "valid");
        assert_eq!(meta(&doc, "slot 1"), "MY SAVE · SLUS-00001 · America · 2 blocks (16.0 KB)");
        assert_eq!(meta(&doc, "slot 3"), "セーブ · SLPS-00002 · Japan · 1 block (8.0 KB)");
        assert_eq!(meta(&doc, "blocks"), "3 used, 12 free of 15");
        crate::game::probe::keep_png(&doc, "ps1-card-1");
        let (w, h, px) = pixels(&doc);
        assert_eq!((w, h), (2 * 18 * 8, 18 * 8));
        let at = |x: usize, y: usize| px[(y * w as usize + x) * 4..][..4].to_vec();
        assert_eq!(at(0, 0), [0, 0, 0, 0]);
        assert_eq!(at(8, 8), [0, 0, 0, 0]);
        assert_eq!(at(16, 8), [255, 0, 0, 255]);
        assert_eq!(at(18 * 8 + 8, 8), [0, 0, 255, 255]);
        // A broken directory frame is said.
        let mut bad = c.clone();
        bad[0x80 + 0x7f] ^= 1;
        assert!(meta(&view("card.mcd", &bad).1, "slot 1").ends_with("directory checksum invalid"));
        // The same card behind a DexDrive header, named as a raw memory dump.
        let mut gme = b"123-456-STD".to_vec();
        gme.resize(3904, 0);
        gme.extend(&c);
        let (id, doc) = view("card.mem", &gme);
        assert_eq!(id, "ps1-memcard");
        assert_eq!((meta(&doc, "image"), meta(&doc, "saves")), ("DexDrive image".into(), "2".into()));
        cuts("card.mcr", "ps1-memcard", &c);
        let (_, doc) = view("no.mcd", &[0u8; 0x3000]);
        assert!(doc.notes[0].contains("no memory card header"));
    }

    #[test]
    fn a_playstation_executable_says_where_it_loads() {
        let mut e = vec![0u8; 0x800 + 0x1000];
        put(&mut e, 0, b"PS-X EXE");
        put(&mut e, 0x10, &0x8001_0000u32.to_le_bytes());
        put(&mut e, 0x18, &0x8001_0000u32.to_le_bytes());
        put(&mut e, 0x1c, &0x1000u32.to_le_bytes());
        put(&mut e, 0x30, &0x801f_fff0u32.to_le_bytes());
        put(&mut e, 0x4c, b"Sony Computer Entertainment Inc. for Europe area");
        let (id, doc) = view("game.exe", &e);
        assert_eq!(id, "psx-exe");
        assert_eq!(doc.summary, "PlayStation executable · Europe · 4.0 KB");
        assert_eq!(meta(&doc, "loads at"), "0x80010000");
        assert!(doc.notes.is_empty(), "{:?}", doc.notes);
        cuts("game.exe", "psx-exe", &e);
    }

    fn sfo_bytes() -> Vec<u8> {
        let keys = b"CATEGORY\0DISC_ID\0PARENTAL_LEVEL\0TITLE\0\0\0";
        let mut b = b"\0PSF\x01\x01\0\0".to_vec();
        let data_at = 20 + 4 * 16 + keys.len();
        b.extend((20u32 + 4 * 16).to_le_bytes());
        b.extend((data_at as u32).to_le_bytes());
        b.extend(4u32.to_le_bytes());
        for (key, fmt, len, off) in
            [(0u16, 0x204u16, 3u32, 0u32), (9, 0x204, 10, 4), (17, 0x404, 4, 16), (32, 0x204, 10, 20)]
        {
            b.extend(key.to_le_bytes());
            b.extend(fmt.to_le_bytes());
            b.extend(len.to_le_bytes());
            b.extend(len.next_multiple_of(4).to_le_bytes());
            b.extend(off.to_le_bytes());
        }
        b.extend(keys);
        b.extend(b"MG\0\0TEST00001\0\0\0");
        b.extend(5u32.to_le_bytes());
        b.extend(b"Test Game\0\0\0");
        b
    }

    #[test]
    fn psp_parameters_read_as_a_table_and_a_package_shows_its_icon() {
        let s = sfo_bytes();
        let (id, doc) = view("PARAM.SFO", &s);
        assert_eq!(id, "sfo");
        assert_eq!(doc.summary, "PlayStation parameters (SFO) · Test Game · TEST00001");
        assert_eq!(meta(&doc, "category"), "MG (memory stick game)");
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[2], ["PARENTAL_LEVEL", "5", "number"]);
        assert_eq!(rows[3], ["TITLE", "Test Game", "text"]);
        cuts("PARAM.SFO", "sfo", &s);

        let mut png = Vec::new();
        image::RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mut p = b"\0PBP\0\0\x01\0".to_vec();
        let (a, b) = (40u32, 40 + s.len() as u32);
        let end = b + png.len() as u32;
        for off in [a, b, end, end, end, end, end, end] {
            p.extend(off.to_le_bytes());
        }
        p.extend(&s);
        p.extend(&png);
        p.extend([0u8; 16]);
        let (id, doc) = view("EBOOT.PBP", &p);
        assert_eq!(id, "pbp");
        assert_eq!(doc.summary, "PSP package (PBP) · Test Game · TEST00001");
        assert_eq!(meta(&doc, "DATA.PSAR"), "16 B");
        assert!(matches!(doc.body, Body::Image { width: 3, height: 2, .. }));
        cuts("EBOOT.PBP", "pbp", &p);
    }

    #[test]
    fn a_ps2_save_lists_its_files() {
        let entry = |mode: u32, len: u32, name: &str| {
            let mut e = vec![0u8; 512];
            put(&mut e, 0, &mode.to_le_bytes());
            put(&mut e, 4, &len.to_le_bytes());
            put(&mut e, 0x18, &[0, 30, 15, 12, 24, 12]);
            put(&mut e, 0x1e, &2004u16.to_le_bytes());
            put(&mut e, 0x40, name.as_bytes());
            e
        };
        let mut p = entry(0x8427, 4, "BESLES-50000SAVE");
        p.extend(entry(0x8427, 0, "."));
        p.extend(entry(0x8427, 0, ".."));
        p.extend(entry(0x8497, 1500, "icon.sys"));
        p.extend(vec![0u8; 2048]);
        p.extend(entry(0x8497, 10, "data.bin"));
        p.extend(vec![0u8; 1024]);
        let (id, doc) = view("save.psu", &p);
        assert_eq!(id, "ps2-save");
        assert_eq!(doc.summary, "PlayStation 2 save · BESLES-50000SAVE · Europe · 2 files");
        assert_eq!(
            (meta(&doc, "product code"), meta(&doc, "modified")),
            ("SLES-50000".into(), "2004-12-24 12:15:30".into())
        );
        let Body::Archive { entries, .. } = &doc.body else { panic!("{:?}", doc.body) };
        let got: Vec<_> = entries.iter().map(|e| (e.name.as_str(), e.size)).collect();
        assert_eq!(got, [("icon.sys", 1500), ("data.bin", 10)]);
        cuts("save.psu", "ps2-save", &p);

        let mut m = b"Ps2PowerSave".to_vec();
        m.resize(0x5c, 0);
        put(&mut m, 0x10, b"BASLUS-20000DATA");
        put(&mut m, 0x30, b"icon.sys");
        put(&mut m, 0x54, &3u32.to_le_bytes());
        put(&mut m, 0x58, &4096u32.to_le_bytes());
        let (id, doc) = view("save.max", &m);
        assert_eq!(id, "ps2-save");
        assert_eq!(doc.summary, "PlayStation 2 save · BASLUS-20000DATA · America");
        assert_eq!((meta(&doc, "files"), meta(&doc, "kind")), ("3".into(), "Action Replay Max save".into()));

        let mut c = b"CFU\0".to_vec();
        c.resize(0x128, 0);
        put(&mut c, 0x14, b"BISLPS-20000");
        put(&mut c, 0x5c, b"My Title");
        let (id, doc) = view("save.cbs", &c);
        assert_eq!(id, "ps2-save");
        assert_eq!((meta(&doc, "title"), meta(&doc, "region")), ("My Title".into(), "Japan".into()));
        cuts("save.cbs", "ps2-save", &c);
    }

    #[test]
    fn packages_discs_and_signed_files_say_their_headers() {
        let mut p = b"\x7fPKG\x80\0\0\x01".to_vec();
        p.resize(0x80, 0);
        put(&mut p, 0x14, &7u32.to_be_bytes());
        put(&mut p, 0x18, &0x80u64.to_be_bytes());
        put(&mut p, 0x30, b"UP0001-NPUB00000_00-0000000000000000");
        let (id, doc) = view("game.pkg", &p);
        assert_eq!(id, "ps-pkg");
        assert_eq!(doc.summary, "PlayStation package · PlayStation 3 · UP0001-NPUB00000_00-0000000000000000");
        assert_eq!((meta(&doc, "build"), meta(&doc, "items")), ("retail (signed)".into(), "7".into()));
        assert_eq!(doc.notes.len(), 1);
        cuts("game.pkg", "ps-pkg", &p);
        let mut p4 = b"\x7fCNT".to_vec();
        p4.resize(0x80, 0);
        put(&mut p4, 0x40, b"EP0001-CUSA00000_00-0000000000000000");
        put(&mut p4, 0x74, &0x1au32.to_be_bytes());
        let (_, doc) = view("ps4.pkg", &p4);
        assert_eq!(doc.summary, "PlayStation package · PlayStation 4 · EP0001-CUSA00000_00-0000000000000000 · game");

        let mut c = b"CISO".to_vec();
        c.extend(0x18u32.to_le_bytes());
        c.extend((1u64 << 30).to_le_bytes());
        c.extend(2048u32.to_le_bytes());
        c.extend([1, 0, 0, 0]);
        let (id, doc) = view("game.cso", &c);
        assert_eq!(id, "cso");
        assert_eq!(doc.summary, "Compressed PSP disc (CSO) · 1.0 GB disc");
        assert_eq!(meta(&doc, "blocks"), "524288");
        cuts("game.cso", "cso", &c);

        let mut s = b"SCE\0\0\0\0\x02\0\0\0\x01".to_vec();
        s.resize(0x20, 0);
        put(&mut s, 0x10, &0x400u64.to_be_bytes());
        let (id, doc) = view("EBOOT.BIN", &s);
        assert_eq!(id, "self");
        assert_eq!(doc.summary, "PlayStation signed executable · PlayStation 3 · executable (SELF)");
        assert_eq!(meta(&doc, "header"), "1.0 KB");
        cuts("EBOOT.BIN", "self", &s);
    }
}
