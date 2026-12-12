//! The raster formats of older systems, each decoded here to RGBA: PC
//! Paintbrush, Amiga IFF, Silicon Graphics, Sun, X11, Macintosh, Atari
//! ST, the film and float formats, and the small ones a tool still writes.

use crate::img_pic::*;

/// PC Paintbrush: a 128-byte header, then run-length rows of 1 to 4
/// planes of 1, 2, 4 or 8 bits.
pub fn pcx(b: &[u8]) -> Res {
    if b.len() < 128 || b[0] != 0x0a {
        return Err("not a PCX file".into());
    }
    let (bits, planes, line) = (b[3] as usize, b[65] as usize, le16(b, 66)?);
    let (w, h) = ((le16(b, 8)? + 1).saturating_sub(le16(b, 4)?), (le16(b, 10)? + 1).saturating_sub(le16(b, 6)?));
    let (w, h) = dims(w, h)?;
    let kind = match (bits, planes) {
        (1, 1) => "1-bit",
        (1, 2..=4) | (2, 1) | (4, 1) => "16-colour palette",
        (8, 1) => "8-bit palette",
        (8, 3) => "24-bit RGB",
        (8, 4) => "32-bit RGBA",
        _ => return Err(format!("{bits} bits in {planes} planes is no PCX kind this reader draws")),
    };
    // The 256-colour palette sits at the file's end, after a 0x0c byte.
    let tail = b.len().checked_sub(769).filter(|t| *t >= 128 && b[*t] == 0x0c).map(|t| &b[t + 1..]);
    let pal = |i: usize| -> [u8; 3] {
        match tail {
            Some(t) if bits == 8 => [t[i * 3], t[i * 3 + 1], t[i * 3 + 2]],
            None if bits == 8 => [i as u8; 3],
            // Two colours with no palette of their own: black and white.
            _ if bits * planes == 1 && b[16..22] == [0; 6] => [i as u8 * 255; 3],
            _ => [b[16 + i * 3], b[17 + i * 3], b[18 + i * 3]],
        }
    };
    let mut px = canvas(w, h);
    let mut row = vec![0u8; line * planes];
    let mut i = 128;
    for y in 0..h {
        // A row: runs (a count in the low six bits of a 11xxxxxx byte,
        // then the byte to repeat) and single bytes.
        let mut to = 0;
        while to < row.len() && i < b.len() {
            let run = b[2] == 1 && b[i] >= 0xc0;
            let (n, v) = if run { (b[i] as usize & 0x3f, px8(b, i + 1)) } else { (1, b[i]) };
            i += if run { 2 } else { 1 };
            let end = (to + n).min(row.len());
            row[to..end].fill(v);
            to = end;
        }
        for x in 0..w {
            let out = &mut px[(y * w + x) * 4..][..4];
            match (bits, planes) {
                (8, 3 | 4) => (0..planes).for_each(|p| out[p] = px8(&row, p * line + x)),
                (8, 1) => out[..3].copy_from_slice(&pal(row[x.min(line.saturating_sub(1))] as usize)),
                (1, _) => {
                    let v = (0..planes).fold(0, |v, p| v | (bit(&row[(p * line).min(row.len())..], x) as usize) << p);
                    out[..3].copy_from_slice(&pal(v));
                }
                _ => {
                    let v = px8(&row, x * bits / 8) >> (8 - bits - x * bits % 8) & ((1 << bits) - 1);
                    out[..3].copy_from_slice(&pal(v as usize));
                }
            }
        }
    }
    let mut pic = Pic::rgba(w, h, px).fact("colour", kind).fact("version", b[1].to_string());
    pic = pic.fact("compression", if b[2] == 1 { "run-length" } else { "none" });
    if le16(b, 12)? > 0 {
        pic = pic.fact("resolution", format!("{} × {} dpi", le16(b, 12)?, le16(b, 14)?));
    }
    Ok(pic)
}

/// A DCX: up to 1023 PCX pictures behind a table of their offsets.
pub fn dcx(b: &[u8]) -> Res {
    if b.get(..4) != Some(&[0xb1, 0x68, 0xde, 0x3a]) {
        return Err("not a DCX file".into());
    }
    let offsets: Vec<usize> = (0..1023).map_while(|i| le32(b, 4 + i * 4).ok().filter(|o| *o != 0)).collect();
    let mut pages = Vec::new();
    let mut facts = Vec::new();
    for o in offsets.iter().take(PAGES) {
        // A page ends where the next one starts: its palette is at its own end.
        let end = offsets.iter().copied().filter(|n| n > o).min().unwrap_or(b.len()).min(b.len());
        let page = pcx(b.get(*o..end).ok_or_else(cut)?)?;
        if facts.is_empty() {
            facts = page.facts;
        }
        if let Shown::Rgba { w, h, px } = page.shown {
            pages.push((w, h, px));
        }
    }
    let mut pic = Pic::new(Shown::Pages(pages)).frames(offsets.len()).fact("pages", offsets.len().to_string());
    pic.facts.extend(facts);
    if offsets.len() > PAGES {
        pic = pic.note(format!("the first {PAGES} of its {} pages are shown", offsets.len()));
    }
    Ok(pic)
}

/// The most pages of one file that are decoded.
pub const PAGES: usize = 16;

/// An IFF picture: ILBM (bitplanes: palette, EHB, HAM6, HAM8, 24- and
/// 32-bit) or PBM (one byte a pixel), raw or ByteRun1.
pub fn ilbm(b: &[u8]) -> Res {
    let kind = b.get(8..12).ok_or_else(cut)?;
    if !b.starts_with(b"FORM") || !matches!(kind, b"ILBM" | b"PBM ") {
        return Err("not an IFF picture".into());
    }
    let (mut head, mut cmap, mut body, mut camg) = (None, &[][..], None, 0);
    let mut i = 12;
    while let (Ok(id), Ok(len)) = (at(b, i, 4), be32(b, i + 4)) {
        let data = &b[i + 8..(i + 8).saturating_add(len).min(b.len())];
        match id {
            b"BMHD" => head = Some(data),
            b"CMAP" => cmap = data,
            b"CAMG" => camg = be32(data, 0).unwrap_or(0),
            b"BODY" => body = Some(data),
            _ => {}
        }
        if body.is_some() {
            break;
        }
        i = (i + 8).saturating_add(len + (len & 1));
    }
    let head = head.ok_or("it has no BMHD header")?;
    let (w, h) = dims(be16(head, 0)?, be16(head, 2)?)?;
    let (planes, masking, packed, clear) = (u8at(head, 8)?, u8at(head, 9)?, u8at(head, 10)?, be16(head, 12)?);
    if packed > 1 {
        return Err(format!("its compression ({packed}) is not one this reader opens"));
    }
    let chunky = kind == b"PBM ";
    if planes == 0 || planes > 32 || (chunky && planes != 8) {
        return Err(format!("{planes} bitplanes is no kind this reader draws"));
    }
    let body = body.ok_or("it has no BODY: a palette alone")?;
    // One row: every plane's bits (and the mask's), each padded to 16 bits.
    let plane_row = w.div_ceil(16) * 2;
    let row_len = if chunky { w + (w & 1) } else { plane_row * (planes + usize::from(masking == 1)) };
    let mut row = vec![0u8; row_len];
    let ham = camg & 0x800 != 0 && matches!(planes, 6 | 8);
    let colour = |i: usize| -> [u8; 3] {
        // Extra-halfbrite: the upper 32 colours are the lower 32, dimmed.
        let (i, dim) = if camg & 0x80 != 0 && planes == 6 && i >= 32 { (i - 32, 1) } else { (i, 0) };
        // HAM6 is the old chip set's: four bits a colour, the palette's too.
        let nibble = |v: u8| if ham && planes == 6 { (v >> 4) * 17 } else { v };
        [0, 1, 2].map(|c| nibble(px8(cmap, i * 3 + c)) >> dim)
    };
    let mut px = canvas(w, h);
    let mut at = 0;
    for y in 0..h {
        if packed == 1 {
            packbits(body, &mut at, &mut row);
        } else {
            row.iter_mut().enumerate().for_each(|(k, v)| *v = px8(body, at + k));
            at += row_len;
        }
        let mut held = [0u8; 3];
        for x in 0..w {
            let v = if chunky {
                row[x] as usize
            } else {
                (0..planes).fold(0, |v, p| v | (bit(&row[p * plane_row..], x) as usize) << p)
            };
            let out = &mut px[(y * w + x) * 4..][..4];
            let rgb = if ham {
                // Hold-and-modify: the top two bits keep the last pixel
                // and change one of its colours, or pick a palette entry.
                let bits = planes - 2;
                let data = v & ((1 << bits) - 1);
                let full = if bits == 4 { data * 17 } else { data << 2 | data >> 4 } as u8;
                match v >> bits {
                    0 => held = colour(data),
                    1 => held[2] = full,
                    2 => held[0] = full,
                    _ => held[1] = full,
                }
                held
            } else if planes >= 24 {
                out[3] = if planes == 32 { (v >> 24) as u8 } else { 255 };
                [v as u8, (v >> 8) as u8, (v >> 16) as u8]
            } else if cmap.is_empty() {
                [scale(v, planes as u32); 3]
            } else {
                colour(v)
            };
            out[..3].copy_from_slice(&rgb);
            if (masking == 2 && planes <= 8 && !ham && v == clear)
                || (masking == 1 && !chunky && bit(&row[planes * plane_row..], x) == 0)
            {
                out[3] = 0;
            }
        }
    }
    let colours = match (ham, planes) {
        (true, 6) => "HAM6 (4096 colours)".to_string(),
        (true, _) => "HAM8 (262144 colours)".to_string(),
        (_, 24) => "24-bit RGB".to_string(),
        (_, 32) => "32-bit RGBA".to_string(),
        (_, 6) if camg & 0x80 != 0 => "64 colours (extra-halfbrite)".to_string(),
        _ => format!("{} colours", 1usize << planes),
    };
    Ok(Pic::rgba(w, h, px)
        .kind(if chunky { "IFF PBM picture" } else { "IFF ILBM picture" })
        .fact("colour", colours)
        .fact("bitplanes", planes.to_string())
        .fact("compression", if packed == 1 { "ByteRun1" } else { "none" }))
}

/// Silicon Graphics: 1 to 4 channel planes of 8 or 16 bits, bottom row
/// first, raw or run-length with a table of row offsets.
pub fn sgi(b: &[u8]) -> Res {
    if be16(b, 0)? != 474 || b.len() < 512 {
        return Err("not an SGI picture".into());
    }
    let (rle, bpc, zsize) = (b[2] == 1, b[3] as usize, be16(b, 10)?.max(1));
    let (w, h) = dims(be16(b, 6)?, if be16(b, 4)? == 1 { 1 } else { be16(b, 8)? })?;
    if !matches!(bpc, 1 | 2) || zsize > 4 {
        return Err(format!("{zsize} channels of {bpc} bytes is no SGI kind this reader draws"));
    }
    let mut px = canvas(w, h);
    let mut row = vec![0u8; w * bpc];
    for z in 0..zsize {
        for y in 0..h {
            if rle {
                // A row's runs: the low seven bits count, the top bit says
                // "as they are"; a zero count ends the row.
                let mut i = be32(b, 512 + (z * h + y) * 4)?;
                let mut to = 0;
                while to < w {
                    let n = px8(b, i + bpc - 1) as usize;
                    i += bpc;
                    if n & 0x7f == 0 || i > b.len() {
                        break;
                    }
                    for _ in 0..(n & 0x7f).min(w - to) {
                        row[to * bpc] = px8(b, i);
                        to += 1;
                        i += if n & 0x80 != 0 { bpc } else { 0 };
                    }
                    i += if n & 0x80 != 0 { 0 } else { bpc };
                }
            } else {
                let i = 512 + (z * h + y) * w * bpc;
                (0..w).for_each(|x| row[x * bpc] = px8(b, i + x * bpc));
            }
            for x in 0..w {
                // A 16-bit sample's high byte is its 8-bit value.
                let (v, out) = (row[x * bpc], &mut px[((h - 1 - y) * w + x) * 4..][..4]);
                match (zsize, z) {
                    (1 | 2, 0) => out[..3].fill(v),
                    (2, 1) => out[3] = v,
                    _ => out[z] = v,
                }
            }
        }
    }
    let colour = ["greyscale", "greyscale with alpha", "RGB", "RGBA"][zsize - 1];
    let mut pic = Pic::rgba(w, h, px)
        .fact("colour", format!("{}-bit {colour}", bpc * 8))
        .fact("compression", if rle { "run-length" } else { "none" });
    let name = text(&b[24..104]);
    if !name.is_empty() && name != "no name" {
        pic = pic.fact("name", name);
    }
    Ok(pic)
}

/// A Sun raster: 1, 8, 24 or 32 bits, rows padded to 16 bits, raw or
/// byte-encoded, with an optional colour map.
pub fn sunras(b: &[u8]) -> Res {
    if be32(b, 0)? != 0x59a6_6a95 {
        return Err("not a Sun raster".into());
    }
    let (w, h) = dims(be32(b, 4)?, be32(b, 8)?)?;
    let (depth, kind, maptype, maplen) = (be32(b, 12)?, be32(b, 20)?, be32(b, 24)?, be32(b, 28)?);
    if !matches!(depth, 1 | 8 | 24 | 32) || kind > 3 {
        return Err(format!("{depth} bits of type {kind} is no Sun raster this reader draws"));
    }
    let map = if maptype == 1 { at(b, 32, maplen)? } else { &[] };
    let line = (w * depth).div_ceil(16) * 2;
    let data = b.get(32usize.saturating_add(maplen)..).ok_or_else(cut)?;
    // Byte-encoded: 0x80 n v is v, n + 1 times; 0x80 0 is one 0x80.
    let data = if kind == 2 {
        let mut out = Vec::with_capacity((line * h).min(1 << 24));
        let mut i = 0;
        while i < data.len() && out.len() < line * h {
            match (data[i], data.get(i + 1)) {
                (0x80, Some(0)) => {
                    out.push(0x80);
                    i += 2;
                }
                (0x80, Some(n)) => {
                    out.resize(out.len() + *n as usize + 1, px8(data, i + 2));
                    i += 3;
                }
                (v, _) => {
                    out.push(v);
                    i += 1;
                }
            }
        }
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(data)
    };
    let n = map.len() / 3;
    let mut px = canvas(w, h);
    for y in 0..h {
        let row = data.get(y * line..).unwrap_or_default();
        // No data is left: the rows after this one stay black.
        if row.is_empty() {
            break;
        }
        for x in 0..w {
            let out = &mut px[(y * w + x) * 4..][..4];
            let rgb = match depth {
                1 => [255 - bit(row, x) * 255; 3],
                8 if n > 0 => {
                    let v = px8(row, x) as usize;
                    [px8(map, v), px8(map, n + v), px8(map, 2 * n + v)]
                }
                8 => [px8(row, x); 3],
                // Blue first, unless the type says RGB; 32 bits lead with a pad byte.
                _ => {
                    let at = x * depth / 8 + depth / 8 - 3;
                    let v = [px8(row, at), px8(row, at + 1), px8(row, at + 2)];
                    if kind == 3 { v } else { [v[2], v[1], v[0]] }
                }
            };
            out[..3].copy_from_slice(&rgb);
        }
    }
    let colour = match depth {
        1 => "1-bit".to_string(),
        8 if n > 0 => format!("8-bit palette ({n} colours)"),
        8 => "8-bit greyscale".to_string(),
        d => format!("{d}-bit RGB"),
    };
    Ok(Pic::rgba(w, h, px).fact("colour", colour).fact("compression", if kind == 2 { "run-length" } else { "none" }))
}

/// The numbers a C array holds, decimal or `0x` hex, after `from`.
fn c_numbers(text: &str) -> impl Iterator<Item = usize> + '_ {
    text.split(|c: char| !c.is_ascii_alphanumeric()).filter_map(|t| {
        match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            Some(hex) => usize::from_str_radix(hex, 16).ok(),
            None => t.parse().ok(),
        }
    })
}

/// An X bitmap: C source — `#define x_width`, `x_height`, then an array
/// of bytes (X10: 16-bit words), each row's first pixel in the low bit.
pub fn xbm(b: &[u8]) -> Res {
    let text = String::from_utf8_lossy(b);
    let define = |what: &str| -> Option<usize> {
        text.lines().find_map(|l| {
            let mut t = l.strip_prefix("#define")?.split_whitespace();
            t.next()?.ends_with(what).then(|| t.next()?.parse().ok())?
        })
    };
    let (w, h) = (define("width").ok_or("it has no width")?, define("height").ok_or("it has no height")?);
    let (w, h) = dims(w, h)?;
    let array = text.find('{').map(|i| &text[i..]).ok_or("it has no array of bits")?;
    // X10 bitmaps are arrays of shorts: two bytes a number, low one first.
    let wide = text[..text.len() - array.len()].contains("short");
    let bytes: Vec<u8> = c_numbers(array)
        .take(w.div_ceil(8) * h + 1)
        .flat_map(|n| if wide { vec![n as u8, (n >> 8) as u8] } else { vec![n as u8] })
        .collect();
    let line = if wide { w.div_ceil(16) * 2 } else { w.div_ceil(8) };
    let mut px = canvas(w, h);
    for y in 0..h {
        for x in 0..w {
            let ink = px8(&bytes, y * line + x / 8) >> (x % 8) & 1;
            px[(y * w + x) * 4..][..3].fill(255 - ink * 255);
        }
    }
    let mut pic = Pic::rgba(w, h, px).fact("colour", "1-bit");
    if let (Some(x), Some(y)) = (define("x_hot"), define("y_hot")) {
        pic = pic.fact("hot spot", format!("{x}, {y}"));
    }
    Ok(pic)
}

/// An X11 colour by its name: the few a pixmap is commonly written with.
fn x11_colour(name: &str) -> Option<[u8; 3]> {
    let name = name.to_ascii_lowercase().replace(' ', "");
    if let Some(n) = name.strip_prefix("gray").or(name.strip_prefix("grey")).and_then(|n| n.parse::<u32>().ok()) {
        return (n <= 100).then(|| [((n * 255 + 50) / 100) as u8; 3]);
    }
    Some(match name.as_str() {
        "black" => [0, 0, 0],
        "white" => [255, 255, 255],
        "red" => [255, 0, 0],
        "green" => [0, 255, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "cyan" => [0, 255, 255],
        "magenta" => [255, 0, 255],
        "gray" | "grey" => [190, 190, 190],
        "orange" => [255, 165, 0],
        "brown" => [165, 42, 42],
        "pink" => [255, 192, 203],
        "purple" => [160, 32, 240],
        "navy" => [0, 0, 128],
        _ => return None,
    })
}

/// An X pixmap (XPM 3): C strings — the size line, a colour per
/// character code, then the rows of codes.
pub fn xpm(b: &[u8]) -> Res {
    let text = String::from_utf8_lossy(b);
    if text.trim_start().starts_with("! XPM2") {
        return Err("it is an XPM 2 file (not C source): only XPM 3 is drawn".into());
    }
    // Every string literal, in order; the file holds nothing else of use.
    let mut strings = text.split('"').skip(1).step_by(2);
    let head: Vec<usize> =
        strings.next().ok_or("it has no size line")?.split_whitespace().map_while(|t| t.parse().ok()).collect();
    let [w, h, colours, cpp, ..] = head[..] else { return Err("its size line is not four numbers".into()) };
    let (w, h) = dims(w, h)?;
    if cpp == 0 || cpp > 8 || colours > b.len() {
        return Err(format!("{colours} colours of {cpp} characters is no pixmap"));
    }
    let mut table = std::collections::HashMap::with_capacity(colours);
    let mut unnamed = Vec::new();
    for _ in 0..colours {
        let line = strings.next().ok_or_else(cut)?;
        let code = line.get(..cpp).ok_or("a colour line is too short")?;
        // `c` is the colour key (`g` grey, `m` mono are the fallbacks);
        // its value runs to the next key.
        let words: Vec<&str> = line[cpp..].split_whitespace().collect();
        let key = |k: &str| -> Option<String> {
            let at = words.iter().position(|w| *w == k)?;
            let end = words[at + 1..].iter().position(|w| matches!(*w, "c" | "g" | "g4" | "m" | "s"));
            Some(words[at + 1..end.map_or(words.len(), |e| at + 1 + e)].join(" "))
        };
        let value = key("c").or_else(|| key("g")).or_else(|| key("m")).unwrap_or_default();
        let rgba = if value.eq_ignore_ascii_case("none") {
            [0, 0, 0, 0]
        } else if let Some(hex) = value.strip_prefix('#').filter(|h| h.len() % 3 == 0 && h.is_ascii()) {
            // #RGB, #RRGGBB, #RRRRGGGGBBBB: the first two digits of each.
            let n = hex.len() / 3;
            let c = |i: usize| {
                u8::from_str_radix(&hex[i * n..i * n + n.min(2)], 16).unwrap_or(0) * if n == 1 { 17 } else { 1 }
            };
            [c(0), c(1), c(2), 255]
        } else if let Some([r, g, b]) = x11_colour(&value) {
            [r, g, b, 255]
        } else {
            unnamed.push(value);
            [255, 0, 255, 255]
        };
        table.insert(code, rgba);
    }
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        let row = strings.next().unwrap_or_default();
        for x in 0..w {
            if let Some(rgba) = row.get(x * cpp..(x + 1) * cpp).and_then(|code| table.get(code)) {
                px[(y * w + x) * 4..][..4].copy_from_slice(rgba);
            }
        }
    }
    let mut pic = Pic::rgba(w, h, px).fact("colours", colours.to_string());
    if let [.., x, y] = head[..]
        && head.len() >= 6
    {
        pic = pic.fact("hot spot", format!("{x}, {y}"));
    }
    if !unnamed.is_empty() {
        unnamed.dedup();
        pic = pic.note(format!("colour names this reader does not know are drawn magenta: {}", unnamed.join(", ")));
    }
    Ok(pic)
}

/// A wireless bitmap: type 0, the size as multi-byte integers, then
/// rows of bits (1 is white).
pub fn wbmp(b: &[u8]) -> Res {
    if b.get(..2) != Some(&[0, 0]) {
        return Err("not a type 0 wireless bitmap".into());
    }
    let mut i = 2;
    let mut int = || -> Result<usize, String> {
        let mut v = 0usize;
        loop {
            let byte = u8at(b, i)?;
            i += 1;
            v = v << 7 | (byte & 0x7f);
            if byte & 0x80 == 0 || v > 1 << 24 {
                return Ok(v);
            }
        }
    };
    let (w, h) = dims(int()?, int()?)?;
    let mut px = canvas(w, h);
    for y in 0..h {
        let row = b.get(i + y * w.div_ceil(8)..).unwrap_or_default();
        (0..w).for_each(|x| px[(y * w + x) * 4..][..3].fill(bit(row, x) * 255));
    }
    Ok(Pic::rgba(w, h, px).fact("colour", "1-bit"))
}

/// farbfeld: `farbfeld`, the size, then 16-bit RGBA.
pub fn farbfeld(b: &[u8]) -> Res {
    if !b.starts_with(b"farbfeld") {
        return Err("not a farbfeld picture".into());
    }
    let (w, h) = dims(be32(b, 8)?, be32(b, 12)?)?;
    let px = (0..w * h * 4).map(|i| px8(b, 16 + i * 2)).collect();
    Ok(Pic::rgba(w, h, px).fact("colour", "16-bit RGBA"))
}

/// An X window dump (version 7, ZPixmap): 1 or 8 bits through its colour
/// map, 16 to 32 bits through its masks.
pub fn xwd(b: &[u8]) -> Res {
    let f = |i: usize| be32(b, i * 4);
    if f(1)? != 7 || f(0)? < 100 {
        return Err("not a version 7 X window dump".into());
    }
    let (w, h) = dims(f(4)?, f(5)?)?;
    let (format, depth, bpp, line, colours) = (f(2)?, f(3)?, f(11)?, f(12)?, f(19)?);
    let (little, low_bit_first) = (f(7)? == 0, f(9)? == 0);
    if (format != 2 && depth != 1) || !matches!(bpp, 1 | 8 | 16 | 24 | 32) {
        return Err(format!("its pixmap format {format} at {bpp} bits is not one this reader draws"));
    }
    let masks = [f(14)?, f(15)?, f(16)?];
    let map = f(0)?;
    let data = map.saturating_add(colours.min(65536) * 12);
    // A map entry: the pixel, then 16-bit red, green and blue.
    let colour = |v: usize| [0, 1, 2].map(|c| px8(b, map + v * 12 + 4 + c * 2));
    let mut px = canvas(w, h);
    for y in 0..h {
        let row = b.get(data.saturating_add(y * line)..).unwrap_or_default();
        // No data is left: the rows after this one stay black.
        if row.is_empty() {
            break;
        }
        for x in 0..w {
            let rgb = match bpp {
                1 => {
                    let v = if low_bit_first { px8(row, x / 8) >> (x % 8) & 1 } else { bit(row, x) };
                    if colours >= 2 { colour(v as usize) } else { [255 - v * 255; 3] }
                }
                8 if colours > 0 => colour(px8(row, x) as usize),
                8 => [px8(row, x); 3],
                _ => {
                    let n = bpp / 8;
                    let v = (0..n).fold(0usize, |v, k| {
                        v | (px8(row, x * n + k) as usize) << (8 * if little { k } else { n - 1 - k })
                    });
                    masks.map(|m| if m == 0 { 0 } else { scale((v & m) >> m.trailing_zeros(), m.count_ones()) })
                }
            };
            px[(y * w + x) * 4..][..3].copy_from_slice(&rgb);
        }
    }
    let mut pic = Pic::rgba(w, h, px).fact(
        "colour",
        if bpp <= 8 && colours > 0 { format!("{bpp}-bit palette ({colours} colours)") } else { format!("{bpp}-bit") },
    );
    let name = text(b.get(100..map).unwrap_or_default());
    if !name.is_empty() {
        pic = pic.fact("window", name);
    }
    Ok(pic)
}

/// MacPaint: 576 × 720 in two colours, PackBits rows behind a 512-byte
/// header of patterns (and, from a Mac, a 128-byte MacBinary one).
pub fn macpaint(b: &[u8]) -> Res {
    let binary = b.get(65..69) == Some(b"PNTG");
    let mut i = 512 + if binary { 128 } else { 0 };
    if b.len() < i + 2 {
        return Err(cut());
    }
    let (w, h) = (576, 720);
    let mut px = canvas(w, h);
    let mut row = [0u8; 72];
    for y in 0..h {
        packbits(b, &mut i, &mut row);
        (0..w).for_each(|x| px[(y * w + x) * 4..][..3].fill(255 - bit(&row, x) * 255));
    }
    let mut pic = Pic::rgba(w, h, px).fact("colour", "1-bit").fact("compression", "PackBits");
    if binary {
        pic = pic.fact("name", text(&b[2..2 + (b[1] as usize).min(63)]));
    }
    Ok(pic)
}

/// A QuickDraw picture: its bitmaps and pixmaps (indexed, 16- and 32-bit
/// direct, packed or not) painted where they say, or the JPEG a
/// QuickTime record holds. Lines, shapes and text are not drawn.
pub fn pict(b: &[u8]) -> Res {
    // The 512-byte application header is usually there; the version
    // opcode after the frame says where the picture starts.
    let v2 = |i: usize| b.get(i + 10..i + 14) == Some(&[0, 0x11, 2, 0xff]);
    let v1 = |i: usize| b.get(i + 10..i + 12) == Some(&[0x11, 1]);
    let start = [512, 0].into_iter().find(|i| v2(*i) || v1(*i)).ok_or("not a QuickDraw picture")?;
    let two = v2(start);
    let frame = rect(b, start + 2)?;
    let (w, h) = dims((frame[3] - frame[1]).max(0) as usize, (frame[2] - frame[0]).max(0) as usize)?;
    let mut px = vec![255u8; w * h * 4];
    let (mut drawn, mut skipped) = (0, 0);
    let mut i = start + if two { 14 } else { 12 };
    for _ in 0..100_000 {
        if two {
            i += i & 1;
        }
        let Ok(op) = (if two { be16(b, i) } else { u8at(b, i) }) else { break };
        i += if two { 2 } else { 1 };
        // What follows each opcode: a fixed size, or a length it carries.
        let len16 = |i: usize| be16(b, i).unwrap_or(0);
        i += match op {
            0x90 | 0x91 | 0x98 | 0x99 | 0x9a | 0x9b => {
                let end = pict_bits(b, i, op, &frame, w, h, &mut px)?;
                drawn += 1;
                end - i
            }
            0x8200 => {
                // QuickTime: an image description, then the codec's own
                // bytes — a JPEG is shown as it is.
                let len = be32(b, i)?;
                let data = at(b, i + 4, len)?;
                if let Some(jpeg) = data.windows(3).position(|w| w == [0xff, 0xd8, 0xff]) {
                    let jpeg = data[jpeg..].to_vec();
                    return Ok(Pic::file(w as u32, h as u32, "jpg", "image/jpeg", jpeg)
                        .fact("version", "2")
                        .fact("holds", "a QuickTime JPEG"));
                }
                skipped += 1;
                4 + len
            }
            0xff => break,
            0x00 | 0x1c | 0x1e | 0x38..=0x3f | 0x48..=0x4f | 0x58..=0x5f | 0x78..=0x7f | 0x88..=0x8f => 0,
            0x17..=0x19 | 0xb0..=0xcf | 0x8000..=0x80ff => 0,
            0x04 | 0x11 => 1,
            0x03 | 0x05 | 0x08 | 0x0d | 0x15 | 0x16 | 0x23 | 0xa0 | 0x0100..=0x01ff => 2,
            0x06 | 0x07 | 0x0b | 0x0c | 0x0e | 0x0f | 0x21 | 0x68..=0x6f => 4,
            0x1a | 0x1b | 0x1d | 0x1f | 0x22 => 6,
            0x02 | 0x09 | 0x0a | 0x10 | 0x20 | 0x30..=0x37 | 0x40..=0x47 | 0x50..=0x57 => 8,
            0x60..=0x67 => 12,
            0x0c00 => 24,
            0x01 | 0x70..=0x77 | 0x80..=0x87 => len16(i).max(2),
            0x24..=0x27 | 0x2c..=0x2f | 0x92..=0x97 | 0x9c..=0x9f | 0xa2..=0xaf => 2 + len16(i),
            0x28 => 5 + px8(b, i + 4) as usize,
            0x29 | 0x2a => 2 + px8(b, i + 1) as usize,
            0x2b => 3 + px8(b, i + 2) as usize,
            0xa1 => 4 + len16(i + 2),
            0xd0..=0xfe | 0x8100..=0xffff => 4 + be32(b, i).unwrap_or(0),
            0x0200..=0x7eff => (op >> 8) * 2,
            // A pixel pattern's length is in its own pixmap: the walk ends.
            _ => break,
        };
        skipped += usize::from(matches!(op, 0x20..=0x23 | 0x28..=0x2b | 0x30..=0x8f));
    }
    if drawn == 0 {
        return Ok(Pic::none("it holds no bitmap: its lines, shapes and text are not drawn here")
            .fact("dimensions", format!("{w} × {h}"))
            .fact("version", if two { "2" } else { "1" }));
    }
    let mut pic = Pic::rgba(w, h, px).fact("version", if two { "2" } else { "1" }).fact("bitmaps", drawn.to_string());
    if skipped > 0 {
        pic = pic.note(format!("{skipped} drawing records (lines, shapes, text) are not drawn: only its bitmaps are"));
    }
    Ok(pic)
}

/// A QuickDraw rectangle: top, left, bottom, right.
fn rect(b: &[u8], i: usize) -> Result<[i32; 4], String> {
    at(b, i, 8).map(|s| [0, 2, 4, 6].map(|k| i16::from_be_bytes([s[k], s[k + 1]]) as i32))
}

/// One PICT bitmap record at `i`, painted into `px`; where it ends.
fn pict_bits(
    b: &[u8],
    mut i: usize,
    op: usize,
    frame: &[i32; 4],
    w: usize,
    h: usize,
    px: &mut [u8],
) -> Result<usize, String> {
    let direct = op >= 0x9a;
    i += if direct { 4 } else { 0 }; // the base address
    let row_bytes = be16(b, i)?;
    let bounds = rect(b, i + 2)?;
    let (bw, bh) = ((bounds[3] - bounds[1]).max(0) as usize, (bounds[2] - bounds[0]).max(0) as usize);
    dims(bw.max(1), bh.max(1))?;
    let pixmap = direct || row_bytes & 0x8000 != 0;
    let row_bytes = row_bytes & 0x3fff;
    let (mut pack, mut bits, mut parts) = (0, 1, 1);
    let mut table: Vec<[u8; 3]> = Vec::new();
    i += 10;
    if pixmap {
        (pack, bits, parts) = (be16(b, i + 2)?, be16(b, i + 18)?, be16(b, i + 20)?);
        // No packing named: words for 16 bits, planes for 32.
        if direct && pack == 0 {
            pack = if bits == 16 { 3 } else { 4 };
        }
        i += 36;
        if !direct {
            // The colour table: a seed, flags, a count less one, then
            // (index, red, green, blue), 16 bits each.
            let n = be16(b, i + 6)? + 1;
            let flags = be16(b, i + 4)?;
            table = vec![[0; 3]; 256];
            for k in 0..n.min(256) {
                let e = at(b, i + 8 + k * 8, 8)?;
                let index = if flags & 0x8000 != 0 { k } else { u16::from_be_bytes([e[0], e[1]]) as usize };
                if let Some(slot) = table.get_mut(index) {
                    *slot = [e[2], e[4], e[6]];
                }
            }
            i += 8 + n * 8;
        }
    }
    let dst = rect(b, i + 8)?;
    i += 18;
    if matches!(op, 0x91 | 0x99 | 0x9b) {
        i += be16(b, i)?.max(2); // the mask region
    }
    if !matches!(bits, 1 | 2 | 4 | 8 | 16 | 32) {
        return Err(format!("a {bits}-bit pixmap is not one this reader draws"));
    }
    // A row as stored: 32-bit packed rows are one plane per component.
    let planar = direct && bits == 32 && pack == 4;
    // Pack type 2 drops the pad byte: three bytes a pixel.
    let stored = match pack {
        _ if planar => parts.clamp(3, 4) * bw,
        2 if direct => bw * 3,
        _ => row_bytes,
    };
    let mut row = vec![0u8; stored];
    for y in 0..bh {
        if row_bytes < 8 || (direct && pack <= 2) {
            row.copy_from_slice(at(b, i, stored)?);
            i += stored;
        } else {
            let len = if row_bytes > 250 { be16(b, i)? } else { u8at(b, i)? };
            i += if row_bytes > 250 { 2 } else { 1 };
            let packed = at(b, i, len)?;
            if direct && bits == 16 {
                // 16-bit pixels are packed a word at a time.
                let (mut k, mut to) = (0, 0);
                while to + 1 < stored && k < packed.len() {
                    let n = packed[k] as i8;
                    k += 1;
                    let (count, run) = if n >= 0 { (n as usize + 1, false) } else { ((1 - n as isize) as usize, true) };
                    for c in 0..count {
                        if to + 1 >= stored {
                            break;
                        }
                        let src = if run { k } else { k + c * 2 };
                        row[to] = px8(packed, src);
                        row[to + 1] = px8(packed, src + 1);
                        to += 2;
                    }
                    k += if run { 2 } else { count * 2 };
                }
            } else {
                packbits(packed, &mut 0, &mut row);
            }
            i += len;
        }
        let ty = dst[0] - frame[0] + y as i32;
        if ty < 0 || ty as usize >= h {
            continue;
        }
        for x in 0..bw {
            let tx = dst[1] - frame[1] + x as i32;
            if tx < 0 || tx as usize >= w {
                continue;
            }
            let rgb = match bits {
                32 if planar => {
                    let first = (stored / bw.max(1)).saturating_sub(3);
                    [0, 1, 2].map(|c| px8(&row, (first + c) * bw + x))
                }
                32 if pack == 2 => [0, 1, 2].map(|c| px8(&row, x * 3 + c)),
                32 => [1, 2, 3].map(|c| px8(&row, x * 4 + c)),
                16 => {
                    let v = (px8(&row, x * 2) as usize) << 8 | px8(&row, x * 2 + 1) as usize;
                    [scale(v >> 10 & 31, 5), scale(v >> 5 & 31, 5), scale(v & 31, 5)]
                }
                _ => {
                    let v = (px8(&row, x * bits / 8) >> (8 - bits - x * bits % 8)) as usize & ((1 << bits) - 1);
                    if pixmap { table.get(v).copied().unwrap_or_default() } else { [255 - v as u8 * 255; 3] }
                }
            };
            px[(ty as usize * w + tx as usize) * 4..][..3].copy_from_slice(&rgb);
        }
    }
    Ok(i)
}

/// An Atari ST colour word: three bits a colour (0x0RGB), or the STE's
/// four with the low bit kept on top.
fn st_palette(b: &[u8], i: usize) -> Vec<[u8; 3]> {
    let words: Vec<usize> = (0..16).map(|k| be16(b, i + k * 2).unwrap_or(0)).collect();
    let ste = words.iter().any(|w| w & 0x888 != 0);
    let level = |n: usize| if ste { (((n & 7) << 1 | n >> 3 & 1) * 17) as u8 } else { scale(n & 7, 3) };
    words.iter().map(|w| [level(w >> 8 & 15), level(w >> 4 & 15), level(w & 15)]).collect()
}

/// An Atari ST screen's 32000 bytes: words of interleaved bitplanes.
fn st_screen(screen: &[u8], res: usize, pal: &[[u8; 3]]) -> Result<(usize, usize, Vec<u8>), String> {
    let (w, h, planes) = match res {
        0 => (320, 200, 4),
        1 => (640, 200, 2),
        2 => (640, 400, 1),
        _ => return Err(format!("its resolution ({res}) is none of the ST's three")),
    };
    let mut px = canvas(w, h);
    for y in 0..h {
        for x in 0..w {
            let word = (y * (w / 16) + x / 16) * planes * 2;
            let v = (0..planes)
                .fold(0, |v, p| v | (bit(&screen[(word + p * 2).min(screen.len())..], x % 16) as usize) << p);
            // High resolution is black ink on a white screen.
            let rgb = if planes == 1 { [255 - v as u8 * 255; 3] } else { pal[v] };
            px[(y * w + x) * 4..][..3].copy_from_slice(&rgb);
        }
    }
    Ok((w, h, px))
}

/// A Degas picture: the resolution, 16 colours, the screen — as it is
/// (PI1–PI3) or PackBits by bitplane row (PC1–PC3).
pub fn degas(b: &[u8]) -> Res {
    let res = be16(b, 0)?;
    let (packed, res) = (res & 0x8000 != 0, res & 0x7fff);
    let pal = st_palette(b, 2);
    let mut screen = vec![0u8; 32000];
    if packed {
        let (lines, planes, line) = [(200, 4, 40), (200, 2, 80), (400, 1, 80)].get(res).copied().unwrap_or((0, 0, 0));
        let mut i = 34;
        let mut row = vec![0u8; line];
        for y in 0..lines {
            for p in 0..planes {
                packbits(b, &mut i, &mut row);
                // Plane rows are stored one after another: woven back
                // into the screen's words.
                for (k, pair) in row.chunks(2).enumerate() {
                    let at = y * line * planes + (k * planes + p) * 2;
                    screen[at..at + 2].copy_from_slice(pair);
                }
            }
        }
    } else {
        screen.copy_from_slice(at(b, 34, 32000)?);
    }
    let (w, h, px) = st_screen(&screen, res, &pal)?;
    Ok(Pic::rgba(w, h, px)
        .fact("colour", ["16 colours", "4 colours", "1-bit"][res])
        .fact("compression", if packed { "PackBits" } else { "none" }))
}

/// A NEOchrome picture: a 128-byte header (resolution, 16 colours),
/// then the screen.
pub fn neo(b: &[u8]) -> Res {
    let res = be16(b, 2)?;
    let (w, h, px) = st_screen(at(b, 128, 32000)?, res, &st_palette(b, 4))?;
    Ok(Pic::rgba(w, h, px).fact("colour", ["16 colours", "4 colours", "1-bit"][res]))
}

/// Microsoft Paint of Windows 1 and 2: two colours; version 2 packs each
/// row behind a table of row lengths.
pub fn msp(b: &[u8]) -> Res {
    let v2 = b.starts_with(b"LinS");
    if !v2 && !b.starts_with(b"DanM") {
        return Err("not a Microsoft Paint file".into());
    }
    let (w, h) = dims(le16(b, 4)?, le16(b, 6)?)?;
    let line = w.div_ceil(8);
    let mut px = canvas(w, h);
    let mut row = vec![0u8; line];
    let mut i = 32 + if v2 { h * 2 } else { 0 };
    for y in 0..h {
        if v2 {
            // A row: `0 n v` is v, n times; `n …` is n bytes as they are.
            let end = i + le16(b, 32 + y * 2)?;
            let mut to = 0;
            row.fill(0xff);
            while i < end.min(b.len()) && to < line {
                let (n, run) = if b[i] == 0 { (px8(b, i + 1) as usize, true) } else { (b[i] as usize, false) };
                i += if run { 2 } else { 1 };
                for k in 0..n.min(line - to) {
                    row[to + k] = px8(b, if run { i } else { i + k });
                }
                to += n.min(line - to);
                i += if run { 1 } else { n };
            }
            i = end;
        } else {
            row.iter_mut().enumerate().for_each(|(k, v)| *v = px8(b, i + k));
            i += line;
        }
        (0..w).for_each(|x| px[(y * w + x) * 4..][..3].fill(bit(&row, x) * 255));
    }
    Ok(Pic::rgba(w, h, px).fact("colour", "1-bit").fact("version", if v2 { "2 (run-length)" } else { "1" }))
}

/// What a film transfer characteristic code says (DPX).
fn transfer(code: usize) -> &'static str {
    match code {
        1 => "printing density",
        2 => "linear",
        3 => "logarithmic",
        5 => "SMPTE 240M",
        6 => "ITU-R 709",
        7 | 8 => "ITU-R 601",
        _ => "not said",
    }
}

/// Samples of `bits` bits, `parts` to a pixel, packed the way film
/// files pack them: bytes, 16-bit words, or three 10-bit samples in the
/// top of a 32-bit word. One row's pixel as 8-bit values.
fn film_px(b: &[u8], row: usize, x: usize, parts: usize, bits: usize, little: bool) -> [u8; 4] {
    let mut out = [0, 0, 0, 255];
    for (c, v) in out.iter_mut().enumerate().take(parts) {
        let n = x * parts + c;
        *v = match bits {
            8 => px8(b, row + n),
            10 => {
                let word = u32e(b, row + n / 3 * 4, little).unwrap_or(0);
                scale(word >> (22 - 10 * (n % 3)) & 0x3ff, 10)
            }
            // 12 bits sit in the top of a 16-bit word.
            _ => (u16e(b, row + n * 2, little).unwrap_or(0) >> 8) as u8,
        };
    }
    if parts == 1 {
        out[1] = out[0];
        out[2] = out[0];
    }
    out
}

/// DPX: the first element — luma, RGB or RGBA at 8, 10, 12 or 16 bits,
/// in either byte order.
pub fn dpx(b: &[u8]) -> Res {
    let little = match b.get(..4) {
        Some(b"SDPX") => false,
        Some(b"XPDS") => true,
        _ => return Err("not a DPX file".into()),
    };
    let u32at = |i: usize| u32e(b, i, little);
    let (w, h) = dims(u32at(772)?, u32at(776)?)?;
    let (descriptor, bits) = (u8at(b, 800)?, u8at(b, 803)?);
    let (packing, encoding) = (u16e(b, 804, little)?, u16e(b, 806, little)?);
    let parts = match descriptor {
        1..=4 | 6 => 1,
        50 => 3,
        51 | 52 => 4,
        d => return Err(format!("its pixels (descriptor {d}) are not luma, RGB or RGBA")),
    };
    if encoding != 0 || !matches!(bits, 8 | 10 | 12 | 16) || (matches!(bits, 10 | 12) && packing == 0) {
        let how = if encoding != 0 { "run-length encoded" } else { "bit-packed with no padding" };
        return Err(format!("its {bits}-bit samples are {how}: not a packing this reader draws"));
    }
    let data = match u32at(808)? {
        0 | 0xffff_ffff => u32at(4)?,
        at => at,
    };
    // A row is padded to whole 32-bit words — but some writers leave
    // 16-bit rows unpadded: a file too short for the padding has none.
    let line = match bits {
        8 => (w * parts).div_ceil(4) * 4,
        10 => (w * parts).div_ceil(3) * 4,
        _ if data.saturating_add((w * parts * 2).div_ceil(4) * 4 * h) > b.len() => w * parts * 2,
        _ => (w * parts * 2).div_ceil(4) * 4,
    };
    let mut px = canvas(w, h);
    for y in 0..h {
        // No data is left: the rows after this one stay black.
        if data.saturating_add(y * line) >= b.len() {
            break;
        }
        for x in 0..w {
            let mut v = film_px(b, data.saturating_add(y * line), x, parts, bits, little);
            if descriptor == 52 {
                v.reverse();
            }
            px[(y * w + x) * 4..][..4].copy_from_slice(&v);
        }
    }
    let colour = ["", "luma", "", "RGB", "RGBA"][parts];
    let mut pic = Pic::rgba(w, h, px)
        .fact("colour", format!("{bits}-bit {colour}"))
        .fact("transfer", transfer(u8at(b, 801)?))
        .fact("byte order", if little { "little-endian" } else { "big-endian" });
    for (k, at, len) in [("creator", 160, 100), ("created", 136, 24), ("project", 260, 200)] {
        let v = text(b.get(at..at + len).unwrap_or_default());
        if !v.is_empty() {
            pic = pic.fact(k, v);
        }
    }
    if u8at(b, 801)? == 1 || u8at(b, 801)? == 3 {
        pic = pic.note("its values are film densities (logarithmic), shown as they are stored: flatter than the print");
    }
    Ok(pic)
}

/// Cineon: 8- or 10-bit film scans, one or three channels, big-endian.
pub fn cineon(b: &[u8]) -> Res {
    let little = match b.get(..4) {
        Some([0x80, 0x2a, 0x5f, 0xd7]) => false,
        Some([0xd7, 0x5f, 0x2a, 0x80]) => true,
        _ => return Err("not a Cineon file".into()),
    };
    let (parts, bits) = (u8at(b, 193)?, u8at(b, 198)?);
    let (w, h) = dims(u32e(b, 200, little)?, u32e(b, 204, little)?)?;
    if !matches!(parts, 1 | 3) || !matches!(bits, 8 | 10) {
        return Err(format!("{parts} channels of {bits} bits is no Cineon kind this reader draws"));
    }
    let data = u32e(b, 4, little)?;
    let line = if bits == 8 { (w * parts).div_ceil(4) * 4 } else { (w * parts).div_ceil(3) * 4 };
    let mut px = canvas(w, h);
    for y in 0..h {
        // No data is left: the rows after this one stay black.
        if data.saturating_add(y * line) >= b.len() {
            break;
        }
        for x in 0..w {
            let v = film_px(b, data.saturating_add(y * line), x, parts, bits, little);
            px[(y * w + x) * 4..][..4].copy_from_slice(&v);
        }
    }
    let mut pic = Pic::rgba(w, h, px)
        .fact("colour", format!("{bits}-bit {}", if parts == 1 { "luma" } else { "RGB" }))
        .note("its values are film densities (logarithmic), shown as they are stored: flatter than the print");
    let name = text(b.get(32..132).unwrap_or_default());
    if !name.is_empty() {
        pic = pic.fact("name", name);
    }
    Ok(pic)
}

/// A half float's value.
fn half(v: u16) -> f32 {
    let (sign, exp, frac) = (v >> 15, (v >> 10 & 31) as i32, (v & 0x3ff) as f32);
    let m = match exp {
        0 => frac / 1024.0 * 2f32.powi(-14),
        31 => f32::INFINITY,
        e => (1.0 + frac / 1024.0) * 2f32.powi(e - 15),
    };
    if sign == 1 { -m } else { m }
}

/// A portable float map: `PF` (RGB) or `Pf` (grey) floats, `PH`/`Ph`
/// half floats; bottom row first; a negative scale is little-endian.
pub fn pfm(b: &[u8]) -> Res {
    let (parts, wide) = match b.get(..2) {
        Some(b"PF") => (3, 4),
        Some(b"Pf") => (1, 4),
        Some(b"PH") => (3, 2),
        Some(b"Ph") => (1, 2),
        _ => return Err("not a portable float map".into()),
    };
    // Three numbers in text, then one white-space byte, then the floats.
    let mut i = 2;
    let mut number = || -> Result<f64, String> {
        while b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        let from = i;
        while b.get(i).is_some_and(|c| !c.is_ascii_whitespace()) && i - from < 32 {
            i += 1;
        }
        std::str::from_utf8(&b[from..i])
            .ok()
            .and_then(|t| t.parse().ok())
            .ok_or_else(|| "its header is not three numbers".into())
    };
    let (w, h, scale_by) = (number()? as usize, number()? as usize, number()?);
    let (w, h) = dims(w, h)?;
    let (data, little) = (i + 1, scale_by < 0.0);
    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
    let mut px = canvas(w, h);
    for y in 0..h {
        // No data is left: the rows after this one stay black.
        if data + y * w * parts * wide >= b.len() {
            break;
        }
        for x in 0..w {
            for c in 0..parts {
                let at = data + ((y * w + x) * parts + c) * wide;
                let v = match (wide, b.get(at..at + wide)) {
                    (4, Some(s)) if little => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                    (4, Some(s)) => f32::from_be_bytes([s[0], s[1], s[2], s[3]]),
                    (_, Some(s)) if little => half(u16::from_le_bytes([s[0], s[1]])),
                    (_, Some(s)) => half(u16::from_be_bytes([s[0], s[1]])),
                    _ => 0.0,
                };
                (low, high) = (low.min(v), high.max(v));
                let out = &mut px[((h - 1 - y) * w + x) * 4..][..4];
                if parts == 1 { out[..3].fill(unit(v)) } else { out[c] = unit(v) }
            }
        }
    }
    let mut pic = Pic::rgba(w, h, px)
        .fact("colour", format!("{}-bit float {}", wide * 8, if parts == 1 { "greyscale" } else { "RGB" }))
        .fact("byte order", if little { "little-endian" } else { "big-endian" })
        .fact("range", format!("{low} to {high}"));
    if high > 1.0 {
        pic = pic.note("values past 1.0 are shown as white: no tone mapping is applied");
    }
    Ok(pic)
}

/// The sixteen colours a sixel terminal starts with (VT340).
const SIXEL_COLOURS: [[u8; 3]; 16] = [
    [0, 0, 0],
    [51, 51, 204],
    [204, 33, 33],
    [51, 204, 51],
    [204, 51, 204],
    [51, 204, 204],
    [204, 204, 51],
    [135, 135, 135],
    [66, 66, 66],
    [84, 84, 153],
    [153, 66, 66],
    [84, 153, 84],
    [153, 84, 153],
    [84, 153, 153],
    [153, 153, 84],
    [204, 204, 204],
];

/// Hue, lightness, saturation (degrees with blue at 0, percent, percent)
/// as the colour a sixel terminal makes of it.
fn hls(h: usize, l: usize, s: usize) -> [u8; 3] {
    let (h, l, s) = (((h + 240) % 360) as f32 / 60.0, l.min(100) as f32 / 100.0, s.min(100) as f32 / 100.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = [(c, x, 0.0), (x, c, 0.0), (0.0, c, x), (0.0, x, c), (x, 0.0, c), (c, 0.0, x)][(h as usize).min(5)];
    [r, g, b].map(|v| unit(v + l - c / 2.0))
}

/// Sixel graphics: a terminal's picture — six rows of pixels a
/// character, in the colours the stream defines as it goes.
pub fn sixel(b: &[u8]) -> Res {
    // After the device control string's `q`; to the string terminator.
    let start = b.iter().take(64).position(|c| *c == b'q').ok_or("it has no sixel data")? + 1;
    let (mut w, mut h) = (0usize, 0usize);
    let mut rows: Vec<Vec<u16>> = Vec::new();
    let mut colours: Vec<[u8; 3]> = SIXEL_COLOURS.to_vec();
    let (mut x, mut band, mut colour, mut repeat) = (0usize, 0usize, 0usize, 1usize);
    let mut i = start;
    // The numbers after a command character, `;` between them.
    let numbers = |i: &mut usize| -> Vec<usize> {
        let from = *i;
        while b.get(*i).is_some_and(|c| c.is_ascii_digit() || *c == b';') {
            *i += 1;
        }
        String::from_utf8_lossy(&b[from..*i]).split(';').map(|n| n.parse().unwrap_or(0)).collect()
    };
    while let Some(c) = b.get(i).copied() {
        i += 1;
        match c {
            0x1b | 0x9c => break,
            b'"' => {
                let n = numbers(&mut i);
                if let [_, _, pw, ph, ..] = n[..] {
                    dims(pw.max(1), ph.max(1))?;
                    (w, h) = (pw, ph);
                }
            }
            b'#' => {
                let n = numbers(&mut i);
                colour = n[0].min(1023);
                if colours.len() <= colour {
                    colours.resize(colour + 1, [0; 3]);
                }
                if let [_, kind, c1, c2, c3, ..] = n[..] {
                    // Percent: red, green, blue — or hue, lightness, saturation.
                    colours[colour] = if kind == 1 {
                        hls(c1, c2, c3)
                    } else {
                        [c1, c2, c3].map(|v| ((v.min(100) * 255 + 50) / 100) as u8)
                    };
                }
            }
            b'!' => repeat = numbers(&mut i)[0].max(1),
            b'$' => x = 0,
            b'-' => (x, band) = (0, band + 1),
            b'?'..=b'~' => {
                let bits = c - b'?';
                let end = x.saturating_add(repeat);
                dims(end.max(1), (band + 1) * 6)?;
                for k in 0..6 {
                    if bits >> k & 1 == 1 {
                        let y = band * 6 + k;
                        if rows.len() <= y {
                            rows.resize(y + 1, Vec::new());
                        }
                        if rows[y].len() < end {
                            rows[y].resize(end, 0);
                        }
                        rows[y][x..end].fill(colour as u16 + 1);
                    }
                }
                (w, x, repeat) = (w.max(end), end, 1);
            }
            _ => {}
        }
    }
    let (w, h) = dims(w, h.max(rows.len()))?;
    let mut px = vec![0u8; w * h * 4];
    for (y, row) in rows.iter().enumerate().take(h) {
        for (x, v) in row.iter().enumerate().take(w) {
            if *v > 0 {
                let c = colours[*v as usize - 1];
                px[(y * w + x) * 4..][..4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
    }
    Ok(Pic::rgba(w, h, px).fact("colours", colours.len().to_string()))
}

/// A Khoros VIFF picture: bytes, one band (grey, or through its
/// map) or three (RGB), band after band.
pub fn viff(b: &[u8]) -> Res {
    if b.len() < 1024 || b[0] != 0xab || b[1] != 1 {
        return Err("not a VIFF picture".into());
    }
    let little = b[4] == 8;
    let f = |i: usize| u32e(b, i, little);
    let (w, h) = dims(f(520)?, f(524)?)?;
    let (bands, storage, encoding, map_scheme) = (f(560)?, f(564)?, f(568)?, f(572)?);
    let (map_rows, map_cols) = (f(580)?, f(584)?);
    if encoding != 0 || storage != 1 || !matches!(bands, 1 | 3) {
        let samples =
            ["single bits", "bytes", "16-bit", "", "32-bit", "floats"].get(storage).unwrap_or(&"complex or double");
        return Err(format!(
            "{bands} bands of {samples} samples (encoding {encoding}) is no VIFF kind this reader draws: only bytes, raw, in 1 or 3 bands"
        ));
    }
    let mapped = map_scheme != 0 && f(576)? == 1 && map_cols > 0;
    let map = &b[1024..];
    let data = 1024 + if map_scheme != 0 { map_rows.saturating_mul(map_cols) } else { 0 };
    let plane = w * h;
    let mut px = canvas(w, h);
    for y in 0..h {
        for x in 0..w {
            let v = [0, 1, 2].map(|c| {
                let band = data.saturating_add(c.min(bands - 1) * plane);
                px8(b, band + y * w + x)
            });
            let rgb = if mapped && bands == 1 {
                [0, 1, 2].map(|c| px8(map, c.min(map_rows.saturating_sub(1)) * map_cols + v[0] as usize))
            } else {
                v
            };
            px[(y * w + x) * 4..][..3].copy_from_slice(&rgb);
        }
    }
    let colour = match (storage, bands, mapped) {
        (_, 1, true) => format!("8-bit palette ({map_cols} colours)"),
        (_, 1, _) => "8-bit greyscale".to_string(),
        _ => "24-bit RGB".to_string(),
    };
    let mut pic = Pic::rgba(w, h, px).fact("colour", colour);
    let comment = text(&b[8..520]);
    if !comment.is_empty() {
        pic = pic.fact("comment", comment);
    }
    Ok(pic)
}

/// The MTV ray tracer's picture: `width height` and a new line, then RGB.
pub fn mtv(b: &[u8]) -> Res {
    let end = b.iter().take(32).position(|c| *c == b'\n').ok_or("not an MTV picture")?;
    let head = String::from_utf8_lossy(&b[..end]);
    let mut n = head.split_whitespace().map(|t| t.parse::<usize>().ok());
    let (Some(Some(w)), Some(Some(h)), None) = (n.next(), n.next(), n.next()) else {
        return Err("not an MTV picture: its first line is not a width and a height".into());
    };
    let (w, h) = dims(w, h)?;
    let mut px = canvas(w, h);
    for (k, out) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        (0..3).for_each(|c| out[c] = px8(b, end + 1 + k * 3 + c));
    }
    Ok(Pic::rgba(w, h, px).fact("colour", "24-bit RGB"))
}

/// A Nokia over-the-air bitmap: a size in one or two bytes each, then
/// rows of bits (1 is black).
pub fn otb(b: &[u8]) -> Res {
    let wide = u8at(b, 0)? & 0x10 != 0;
    let (w, h, depth, data) =
        if wide { (be16(b, 1)?, be16(b, 3)?, u8at(b, 5)?, 6) } else { (u8at(b, 1)?, u8at(b, 2)?, u8at(b, 3)?, 4) };
    if depth != 1 {
        return Err(format!("its depth is {depth}: only two-colour bitmaps exist"));
    }
    let (w, h) = dims(w, h)?;
    let mut px = canvas(w, h);
    for y in 0..h {
        let row = b.get(data + y * w.div_ceil(8)..).unwrap_or_default();
        (0..w).for_each(|x| px[(y * w + x) * 4..][..3].fill(255 - bit(row, x) * 255));
    }
    Ok(Pic::rgba(w, h, px).fact("colour", "1-bit"))
}

/// PGX, JPEG 2000's test format: `PG ML + 8 w h`, then grey samples.
pub fn pgx(b: &[u8]) -> Res {
    let end = b.iter().take(64).position(|c| *c == b'\n').ok_or("not a PGX picture")?;
    let head = String::from_utf8_lossy(&b[..end]);
    let t: Vec<&str> = head.split_whitespace().collect();
    // The sign may stand alone or lead the depth (`+ 8`, `+8`, `8`).
    let (order, rest) = match &t[..] {
        ["PG", order, rest @ ..] => (*order, rest.join(" ")),
        _ => return Err("not a PGX picture".into()),
    };
    let signed = rest.starts_with('-');
    let n: Vec<usize> = rest.trim_start_matches(['+', '-', ' ']).split(' ').map_while(|v| v.parse().ok()).collect();
    let [bits, w, h] = n[..] else { return Err("its header is not a depth, a width and a height".into()) };
    let (w, h) = dims(w, h)?;
    if bits == 0 || bits > 32 {
        return Err(format!("{bits} bits is no depth"));
    }
    let bytes = bits.div_ceil(8).next_power_of_two();
    let mut px = canvas(w, h);
    for (k, out) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let at = end + 1 + k * bytes;
        let v = (0..bytes)
            .fold(0usize, |v, i| v | (px8(b, at + i) as usize) << (8 * if order == "LM" { i } else { bytes - 1 - i }));
        // A signed sample's zero is mid-grey.
        let v = if signed { (v + (1 << (bits - 1))) & ((1 << bits) - 1) } else { v };
        out[..3].fill(scale(v, bits as u32));
    }
    Ok(Pic::rgba(w, h, px).fact("colour", format!("{bits}-bit {}greyscale", if signed { "signed " } else { "" })))
}

/// Alias PIX: the size, then runs of (count, blue, green, red) — or
/// (count, grey) at 8 bits.
pub fn alias_pix(b: &[u8]) -> Res {
    let (w, h) = dims(be16(b, 0)?, be16(b, 2)?)?;
    let bits = be16(b, 8)?;
    if !matches!(bits, 8 | 24) {
        return Err(format!("{bits} bits is no Alias PIX depth"));
    }
    let mut px = canvas(w, h);
    let (mut i, mut k) = (10, 0);
    while k < w * h && i < b.len() {
        let n = b[i] as usize;
        let rgb = if bits == 24 { [px8(b, i + 3), px8(b, i + 2), px8(b, i + 1)] } else { [px8(b, i + 1); 3] };
        i += 1 + bits / 8;
        for out in px[k * 4..].as_chunks_mut::<4>().0.iter_mut().take(n) {
            out[..3].copy_from_slice(&rgb);
        }
        k += n.max(1);
    }
    Ok(Pic::rgba(w, h, px)
        .fact("colour", if bits == 24 { "24-bit RGB" } else { "8-bit greyscale" })
        .fact("compression", "run-length"))
}

/// A Photo CD image pack's base picture (768 × 512): luma rows in pairs,
/// each pair followed by its two half-width colour rows; turned as the
/// pack says.
pub fn pcd(b: &[u8]) -> Res {
    if b.get(2048..2055) != Some(b"PCD_IPI") {
        return Err("not a Photo CD image pack".into());
    }
    let (w, h) = (768usize, 512usize);
    let base = 0x30000;
    if b.len() <= base {
        return Err(cut());
    }
    let mut px = canvas(w, h);
    for y in 0..h {
        let pair = base + (y / 2) * (w * 3);
        for x in 0..w {
            let l = 1.3584 * px8(b, pair + (y & 1) * w + x) as f32;
            let c1 = 2.2179 * (px8(b, pair + 2 * w + x / 2) as f32 - 156.0);
            let c2 = 1.8215 * (px8(b, pair + 2 * w + w / 2 + x / 2) as f32 - 137.0);
            let rgb = [l + c2, l - 0.194 * c1 - 0.509 * c2, l + c1].map(|v| v.clamp(0.0, 255.0) as u8);
            px[(y * w + x) * 4..][..3].copy_from_slice(&rgb);
        }
    }
    // Kept on its side: a quarter turn either way.
    let turn = px8(b, 0x0e02) & 3;
    let (w, h, px) = match turn {
        1 | 3 => {
            let mut out = canvas(h, w);
            for y in 0..h {
                for x in 0..w {
                    let (tx, ty) = if turn == 1 { (y, w - 1 - x) } else { (h - 1 - y, x) };
                    out[(ty * h + tx) * 4..][..4].copy_from_slice(&px[(y * w + x) * 4..][..4]);
                }
            }
            (h, w, out)
        }
        _ => (w, h, px),
    };
    Ok(Pic::rgba(w, h, px)
        .fact("colour", "PhotoYCC, 8 bits")
        .note("its base picture (768 × 512) is shown; the larger ones are Huffman-coded differences, not decoded"))
}

/// A PlayStation TIM texture: 4- or 8-bit through its colour table, or
/// 15- or 24-bit direct. The all-zero colour is see-through.
pub fn tim(b: &[u8]) -> Res {
    if le32(b, 0)? != 0x10 {
        return Err("not a TIM texture".into());
    }
    let flags = le32(b, 4)?;
    let (mode, has_clut) = (flags & 7, flags & 8 != 0);
    let mut i = 8;
    let colour = |v: usize| -> [u8; 4] {
        // Five bits to eight by repeating the top bits, as the console's
        // tools do.
        let c = |n: usize| ((n & 31) << 3 | (n & 31) >> 2) as u8;
        [c(v), c(v >> 5), c(v >> 10), if v == 0 { 0 } else { 255 }]
    };
    let (mut clut, mut tables) = (0, 0);
    if has_clut {
        clut = i + 12;
        tables = le16(b, i + 10)?;
        i = i.saturating_add(le32(b, i)?.max(12));
    }
    let (words, h) = (le16(b, i + 8)?, le16(b, i + 10)?);
    let w = match mode {
        0 => words * 4,
        1 => words * 2,
        2 => words,
        3 => words * 2 / 3,
        m => return Err(format!("its pixel mode ({m}) is the mixed one, which this reader does not draw")),
    };
    let (w, h) = dims(w, h)?;
    let data = i + 12;
    let mut px = canvas(w, h);
    for (k, out) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (k % w, k / w);
        let v = match mode {
            0 => colour(
                le16(b, clut + (px8(b, data + y * words * 2 + x / 2) >> (x % 2 * 4) & 15) as usize * 2).unwrap_or(0),
            ),
            1 => colour(le16(b, clut + px8(b, data + k) as usize * 2).unwrap_or(0)),
            2 => colour(le16(b, data + k * 2).unwrap_or(0)),
            _ => {
                let at = data + y * words * 2 + x * 3;
                [px8(b, at), px8(b, at + 1), px8(b, at + 2), 255]
            }
        };
        out.copy_from_slice(&v);
    }
    let mut pic = Pic::rgba(w, h, px).fact("colour", ["4-bit palette", "8-bit palette", "15-bit", "24-bit RGB"][mode]);
    if tables > 1 {
        pic = pic.fact("colour tables", tables.to_string()).note("drawn with the first of its colour tables");
    }
    Ok(pic)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const BLACK: [u8; 4] = [0, 0, 0, 255];

    /// Every decoder, fed every prefix of a file and its bytes turned
    /// over: an answer or a refusal, never a panic.
    pub fn hostile(decode: fn(&[u8]) -> Res, file: &[u8]) {
        for end in 0..file.len().min(600) {
            _ = decode(&file[..end]);
        }
        for i in 0..file.len().min(300) {
            let mut bad = file.to_vec();
            bad[i] = 0xff;
            _ = decode(&bad);
            bad[i] = 0x7f;
            _ = decode(&bad);
        }
    }

    fn pcx_file(bits: u8, planes: u8, line: u16, w: u16, h: u16, data: &[u8]) -> Vec<u8> {
        let mut b = vec![0x0a, 5, 1, bits];
        for n in [0, 0, w - 1, h - 1, 72, 72] {
            b.extend(n.to_le_bytes());
        }
        b.extend([0u8; 48]);
        b.extend([0, planes]);
        b.extend(line.to_le_bytes());
        b.resize(128, 0);
        b.extend(data);
        b
    }

    #[test]
    fn a_pcx_is_decoded_plane_by_plane() {
        // 2 × 2 RGB: a run of two reds (plane by plane), then green, blue.
        let rgb = pcx_file(8, 3, 2, 2, 2, &[0xc2, 255, 0xc4, 0, 0, 0, 0xc1, 255, 0, 0, 0xc1, 255]);
        let pic = pcx(&rgb).unwrap();
        assert_eq!(pic.size(), (2, 2));
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(0, 1), pic.px(1, 1)], [RED, RED, GREEN, BLUE]);
        assert_eq!(pic.get("colour"), Some("24-bit RGB"));
        // 8-bit with the palette at the end: index 1 is blue.
        let mut pal = pcx_file(8, 1, 2, 2, 1, &[1, 0, 0x0c]);
        pal.extend([9, 9, 9, 0, 0, 255]);
        pal.resize(pal.len() + 762, 0);
        let pic = pcx(&pal).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [BLUE, [9, 9, 9, 255]]);
        // Two colours with no palette: black and white, top bit first.
        let pic = pcx(&pcx_file(1, 1, 2, 3, 1, &[0b1010_0000, 0])).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(2, 0)], [WHITE, BLACK, WHITE]);
        assert!(pcx(&pcx_file(3, 1, 2, 2, 1, &[])).unwrap_err().contains("3 bits"));
        hostile(pcx, &rgb);
        hostile(pcx, &pal);
    }

    #[test]
    fn a_dcx_holds_pcx_pages() {
        let page = pcx_file(8, 3, 1, 1, 1, &[0xc1, 255, 0, 0]);
        let mut b = vec![0xb1, 0x68, 0xde, 0x3a];
        b.extend(16u32.to_le_bytes());
        b.extend((16 + page.len() as u32).to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend(&page);
        b.extend(&page);
        let pic = dcx(&b).unwrap();
        let Shown::Pages(pages) = &pic.shown else { panic!("{:?}", pic.shown) };
        assert_eq!((pages.len(), pic.frames), (2, 2));
        assert_eq!(pages[1], (1, 1, RED.to_vec()));
        hostile(dcx, &b);
    }

    fn iff(kind: &[u8; 4], chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut body = kind.to_vec();
        for (id, data) in chunks {
            body.extend(*id);
            body.extend((data.len() as u32).to_be_bytes());
            body.extend(data);
            body.extend(vec![0; data.len() & 1]);
        }
        [&b"FORM"[..], &(body.len() as u32).to_be_bytes(), &body].concat()
    }

    fn bmhd(w: u16, h: u16, planes: u8, masking: u8, packed: u8) -> Vec<u8> {
        let mut b = [w.to_be_bytes(), h.to_be_bytes(), [0, 0], [0, 0]].concat();
        b.extend([planes, masking, packed, 0, 0, 0, 1, 1, 0, 0, 0, 0]);
        b
    }

    #[test]
    fn an_ilbm_weaves_its_bitplanes() {
        // 2 colours a plane, 2 planes: pixels 1, 2, 3, 0 of red, green, blue.
        let cmap = vec![0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];
        let body = vec![0b1010_0000, 0, 0b0110_0000, 0];
        let raw = iff(b"ILBM", &[(b"BMHD", bmhd(4, 1, 2, 0, 0)), (b"CMAP", cmap.clone()), (b"BODY", body)]);
        let pic = ilbm(&raw).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(2, 0), pic.px(3, 0)], [RED, GREEN, BLUE, BLACK]);
        // The same, ByteRun1: each plane row as two literal bytes.
        let body = vec![1, 0b1010_0000, 0, 1, 0b0110_0000, 0];
        let packed = iff(b"ILBM", &[(b"BMHD", bmhd(4, 1, 2, 0, 1)), (b"CMAP", cmap.clone()), (b"BODY", body)]);
        assert_eq!(ilbm(&packed).unwrap().shown, pic.shown);
        // PBM: a byte a pixel, rows padded to even.
        let pbm = iff(b"PBM ", &[(b"BMHD", bmhd(3, 1, 8, 0, 0)), (b"CMAP", cmap), (b"BODY", vec![3, 1, 2, 0])]);
        let pic = ilbm(&pbm).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(2, 0)], [BLUE, RED, GREEN]);
        assert_eq!(pic.kind.as_deref(), Some("IFF PBM picture"));
        hostile(ilbm, &raw);
        hostile(ilbm, &packed);
    }

    #[test]
    fn a_ham_picture_holds_and_modifies() {
        // HAM6: palette entry 1 (dark red, its top four bits), then blue raised to 15.
        let cmap = vec![0, 0, 0, 0x80, 0, 0];
        let mut planes = [0u8; 12];
        for (x, v) in [0b00_0001u8, 0b01_1111].into_iter().enumerate() {
            (0..6).filter(|p| v >> p & 1 == 1).for_each(|p| planes[p * 2] |= 0x80 >> x);
        }
        let camg = 0x800u32.to_be_bytes().to_vec();
        let b = iff(
            b"ILBM",
            &[(b"BMHD", bmhd(2, 1, 6, 0, 0)), (b"CMAP", cmap), (b"CAMG", camg), (b"BODY", planes.to_vec())],
        );
        let pic = ilbm(&b).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [[0x88, 0, 0, 255], [0x88, 0, 255, 255]]);
        assert_eq!(pic.get("colour"), Some("HAM6 (4096 colours)"));
    }

    #[test]
    fn an_sgi_picture_is_read_bottom_up() {
        let head = |rle: u8, w: u16, h: u16, z: u16| {
            let mut b = vec![1, 0xda, rle, 1, 0, 3];
            for n in [w, h, z] {
                b.extend(n.to_be_bytes());
            }
            b.resize(512, 0);
            b
        };
        // Raw, 1 × 2 RGB: the stored first row is the bottom one.
        let mut raw = head(0, 1, 2, 3);
        raw.extend([0, 255, 0, 0, 255, 0]);
        let pic = sgi(&raw).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(0, 1)], [RED, BLUE]);
        // Run-length, 3 × 1 grey: a run of two, then one literal.
        let mut rle = head(1, 3, 1, 1);
        rle.extend(520u32.to_be_bytes());
        rle.extend(5u32.to_be_bytes());
        rle.extend([2, 200, 0x81, 7, 0]);
        let pic = sgi(&rle).unwrap();
        assert_eq!(
            [pic.px(0, 0), pic.px(1, 0), pic.px(2, 0)],
            [[200, 200, 200, 255], [200, 200, 200, 255], [7, 7, 7, 255]]
        );
        hostile(sgi, &raw);
        hostile(sgi, &rle);
    }

    #[test]
    fn a_sun_raster_is_blue_first_and_padded() {
        let file = |depth: u32, kind: u32, map: &[u8], data: &[u8]| {
            let mut b = Vec::new();
            for n in [0x59a66a95, 1, 2, depth, 0, kind, u32::from(!map.is_empty()), map.len() as u32] {
                b.extend(n.to_be_bytes());
            }
            b.extend(map);
            b.extend(data);
            b
        };
        // 1 × 2, 24 bits: blue, green, red, a pad byte to 16 bits.
        let bgr = file(24, 1, &[], &[0, 0, 255, 0, 255, 0, 0, 0]);
        let pic = sunras(&bgr).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(0, 1)], [RED, BLUE]);
        // Byte-encoded with a map: index 1 twice (a run), red then blue planes.
        let rle = file(8, 2, &[0, 255, 0, 0, 0, 0], &[0x80, 3, 1]);
        let pic = sunras(&rle).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(0, 1)], [RED, RED]);
        assert_eq!(pic.get("compression"), Some("run-length"));
        hostile(sunras, &bgr);
        hostile(sunras, &rle);
    }

    #[test]
    fn x_bitmaps_and_pixmaps_are_read_from_their_source() {
        let src = b"#define a_width 3\n#define a_height 2\nstatic char a_bits[] = {\n 0x05, 0x02 };\n";
        let pic = xbm(src).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(2, 0), pic.px(1, 1)], [BLACK, WHITE, BLACK, BLACK]);
        hostile(xbm, src);
        let src = b"/* XPM */\nstatic char *a[] = {\n\"2 2 3 1\",\n\"  c None\",\n\". c #FF0000\",\n\"X c blue\",\n\". \",\n\"X.\"};\n";
        let pic = xpm(src).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(0, 1), pic.px(1, 1)], [RED, [0, 0, 0, 0], BLUE, RED]);
        hostile(xpm, src);
        assert!(xpm(b"! XPM2\n1 1 1 1\n").unwrap_err().contains("XPM 2"));
    }

    #[test]
    fn small_bitmaps_are_read_bit_by_bit() {
        // WBMP 3 × 1: 1 is white.
        let pic = wbmp(&[0, 0, 3, 1, 0b0100_0000]).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(2, 0)], [BLACK, WHITE, BLACK]);
        // A width past 127 takes two bytes.
        assert_eq!(wbmp(&[0, 0, 0x81, 0x00, 1]).unwrap().size(), (128, 1));
        hostile(wbmp, &[0, 0, 3, 1, 0b0100_0000]);
        // OTB 3 × 1: 1 is black.
        let pic = otb(&[0, 3, 1, 1, 0b0100_0000]).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [WHITE, BLACK]);
        hostile(otb, &[0, 3, 1, 1, 0b0100_0000]);
        // MSP version 1, 3 × 1: 1 is white.
        let mut v1 = b"DanM\x03\0\x01\0".to_vec();
        v1.resize(32, 0);
        v1.push(0b1010_0000);
        let pic = msp(&v1).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(2, 0)], [WHITE, BLACK, WHITE]);
        // Version 2, 16 × 1: a run of one 0xf0, a literal 0x0f.
        let mut v2 = b"LinS\x10\0\x01\0".to_vec();
        v2.resize(32, 0);
        v2.extend([5, 0, 0, 1, 0xf0, 1, 0x0f]);
        let pic = msp(&v2).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(4, 0), pic.px(11, 0), pic.px(12, 0)], [WHITE, BLACK, BLACK, WHITE]);
        hostile(msp, &v2);
    }

    #[test]
    fn farbfeld_and_mtv_are_plain_pixels() {
        let mut ff = b"farbfeld\0\0\0\x02\0\0\0\x01".to_vec();
        ff.extend([255, 255, 0, 0, 0, 0, 255, 255, 0, 0, 0, 0, 255, 255, 128, 0]);
        let pic = farbfeld(&ff).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [RED, [0, 0, 255, 128]]);
        hostile(farbfeld, &ff);
        let pic = mtv(b"2 1\n\xff\0\0\0\0\xff").unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [RED, BLUE]);
        assert!(mtv(b"hello\n").is_err());
        hostile(mtv, b"2 1\n\xff\0\0\0\0\xff");
    }

    #[test]
    fn an_x_window_dump_is_read_through_its_masks() {
        let file = |bpp: u32, line: u32, colours: &[[u16; 3]], data: &[u8]| {
            let mut b = Vec::new();
            let fields = [
                104,
                7,
                2,
                24,
                2,
                1,
                0,
                0,
                32,
                0,
                32,
                bpp,
                line,
                4,
                0xff0000,
                0xff00,
                0xff,
                8,
                256,
                colours.len() as u32,
                2,
                1,
                0,
                0,
                0,
            ];
            for n in fields {
                b.extend(n.to_be_bytes());
            }
            b.extend(b"win\0");
            for (i, c) in colours.iter().enumerate() {
                b.extend((i as u32).to_be_bytes());
                c.iter().for_each(|v| b.extend(v.to_be_bytes()));
                b.extend([7, 0]);
            }
            b.extend(data);
            b
        };
        // 32 bits, little-endian bytes: blue, green, red, pad.
        let direct = file(32, 8, &[], &[0, 0, 255, 0, 255, 0, 0, 0]);
        let pic = xwd(&direct).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [RED, BLUE]);
        assert_eq!(pic.get("window"), Some("win"));
        let mapped = file(8, 2, &[[0, 0, 0], [0, 0xffff, 0]], &[1, 0]);
        let pic = xwd(&mapped).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [GREEN, BLACK]);
        hostile(xwd, &direct);
        hostile(xwd, &mapped);
    }

    #[test]
    fn macpaint_rows_are_packbits() {
        let mut b = vec![0u8; 512];
        // The first row: 0x80 then 71 zeros; the rest runs of zero.
        b.extend([0, 0x80, (257 - 71) as u8, 0]);
        for _ in 1..720 {
            b.extend([(257 - 72) as u8, 0]);
        }
        let pic = macpaint(&b).unwrap();
        assert_eq!(pic.size(), (576, 720));
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(0, 1)], [BLACK, WHITE, WHITE]);
        hostile(macpaint, &b[..600]);
    }

    /// A version 2 picture with one PackBitsRect pixmap of 8 bits.
    #[test]
    fn a_pict_paints_its_pixmaps() {
        let mut b = vec![0u8; 512];
        b.extend([0, 0, 0, 0, 0, 0, 0, 1, 0, 2]); // size, frame 0,0,1,2
        b.extend([0, 0x11, 2, 0xff, 0x0c, 0]);
        b.extend([0u8; 24]);
        b.extend([0, 0x1e]); // an opcode with no data
        b.extend([0, 0x98, 0x80, 2, 0, 0, 0, 0, 0, 1, 0, 2]); // rowBytes 2 | pixmap, bounds
        b.extend([0, 0, 0, 0, 0, 0, 0, 0, 0, 72, 0, 0, 0, 72, 0, 0, 0, 0, 0, 8, 0, 1, 0, 8]);
        b.extend([0u8; 12]);
        b.extend([0, 0, 0, 0, 0, 0, 0, 1]); // colour table: 2 entries
        b.extend([0, 0, 0xff, 0xff, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0xff, 0xff]);
        b.extend([0, 0, 0, 0, 0, 1, 0, 2, 0, 0, 0, 0, 0, 1, 0, 2, 0, 0]); // src, dst, mode
        b.extend([0, 1]); // rowBytes < 8: the row as it is
        b.extend([0, 0xff]);
        let pic = pict(&b).unwrap();
        assert_eq!(pic.size(), (2, 1));
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [RED, BLUE]);
        hostile(pict, &b[512..]);
        assert!(pict(&[0u8; 600]).is_err());
    }

    #[test]
    fn atari_screens_weave_their_planes() {
        // Low resolution: pixel 0 is colour 1 (red), pixel 1 colour 2.
        let mut b = vec![0, 0, 0, 0, 0x07, 0x00, 0x00, 0x70];
        b.resize(34, 0);
        let mut screen = vec![0u8; 32000];
        screen[0] = 0x80;
        screen[2] = 0x40;
        b.extend(&screen);
        let pic = degas(&b).unwrap();
        assert_eq!(pic.size(), (320, 200));
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(2, 0)], [RED, GREEN, BLACK]);
        // The same screen, packed: four plane rows a line.
        let mut packed = b[..34].to_vec();
        packed[0] = 0x80;
        packed.extend([0, 0x80, (257 - 39) as u8, 0, 0, 0x40, (257 - 39) as u8, 0]);
        for _ in 0..798 {
            packed.extend([(257 - 40) as u8, 0]);
        }
        assert_eq!(degas(&packed).unwrap().shown, pic.shown);
        // NEOchrome: the same screen behind a longer header.
        let mut n = vec![0, 0, 0, 0, 0, 0, 0x07, 0x00, 0x00, 0x70];
        n.resize(128, 0);
        n.extend(&screen);
        assert_eq!(neo(&n).unwrap().shown, pic.shown);
        hostile(degas, &packed[..200]);
        assert!(degas(&[0, 9, 0]).is_err());
    }

    #[test]
    fn film_scans_unpack_ten_bits() {
        let mut b = b"SDPX".to_vec();
        b.resize(2048, 0);
        b[4..8].copy_from_slice(&2048u32.to_be_bytes());
        b[772..776].copy_from_slice(&2u32.to_be_bytes());
        b[776..780].copy_from_slice(&1u32.to_be_bytes());
        (b[800], b[801], b[803], b[805]) = (50, 2, 10, 1);
        // Red 1023, then blue 1023: ten bits each from the top.
        b.extend((1023u32 << 22).to_be_bytes());
        b.extend((1023u32 << 2).to_be_bytes());
        let pic = dpx(&b).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [RED, BLUE]);
        assert_eq!(pic.get("colour"), Some("10-bit RGB"));
        hostile(dpx, &b[..1000]);
        let mut c = vec![0x80, 0x2a, 0x5f, 0xd7];
        c.resize(1024, 0);
        c[4..8].copy_from_slice(&1024u32.to_be_bytes());
        (c[193], c[198]) = (3, 10);
        c[200..204].copy_from_slice(&1u32.to_be_bytes());
        c[204..208].copy_from_slice(&1u32.to_be_bytes());
        c.extend((1023u32 << 12).to_be_bytes());
        assert_eq!(cineon(&c).unwrap().px(0, 0), GREEN);
        hostile(cineon, &c[..400]);
    }

    #[test]
    fn a_float_map_is_bottom_up_and_clamped() {
        let mut b = b"PF\n1 2\n-1.0\n".to_vec();
        for v in [0.0f32, 0.0, 4.0, 1.0, 0.0, 0.0] {
            b.extend(v.to_le_bytes());
        }
        let pic = pfm(&b).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(0, 1)], [RED, BLUE]);
        assert_eq!(pic.get("range"), Some("0 to 4"));
        let mut h = b"Ph\n1 1\n1.0\n".to_vec();
        h.extend(0x3800u16.to_be_bytes()); // 0.5
        assert_eq!(pfm(&h).unwrap().px(0, 0), [128, 128, 128, 255]);
        hostile(pfm, &b);
    }

    #[test]
    fn sixels_are_six_rows_a_character() {
        // Colour 1 is red: `~` is all six rows, twice; then one blue
        // pixel on the next band.
        let b = b"\x1bPq\"1;1;2;7#1;2;100;0;0#2;2;0;0;100#1!2~-#2@\x1b\\";
        let pic = sixel(b).unwrap();
        assert_eq!(pic.size(), (2, 7));
        assert_eq!([pic.px(0, 0), pic.px(1, 5), pic.px(0, 6), pic.px(1, 6)], [RED, RED, BLUE, [0, 0, 0, 0]]);
        hostile(sixel, b);
    }

    #[test]
    fn a_viff_is_band_after_band() {
        let mut b = vec![0xab, 1, 1, 0, 2];
        b.resize(1024, 0);
        for (at, v) in [(520, 2u32), (524, 1), (560, 3), (564, 1)] {
            b[at..at + 4].copy_from_slice(&v.to_be_bytes());
        }
        b.extend([255, 0, 0, 0, 0, 255]);
        let pic = viff(&b).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [RED, BLUE]);
        hostile(viff, &b[..700]);
    }

    #[test]
    fn test_formats_and_runs() {
        let pic = pgx(b"PG ML + 8 2 1\n\xff\x00").unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [WHITE, BLACK]);
        let pic = pgx(b"PG LM 16 1 1\n\x00\x80").unwrap();
        assert_eq!(pic.px(0, 0), [128, 128, 128, 255]);
        hostile(pgx, b"PG ML + 8 2 1\n\xff\x00");
        // Alias PIX 3 × 1: two reds, one blue (count, blue, green, red).
        let b = [0, 3, 0, 1, 0, 0, 0, 0, 0, 24, 2, 0, 0, 255, 1, 255, 0, 0];
        let pic = alias_pix(&b).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(2, 0)], [RED, RED, BLUE]);
        hostile(alias_pix, &b);
    }

    #[test]
    fn a_photo_cd_base_picture_is_converted_from_ycc() {
        let mut b = vec![0u8; 0x30000 + 768 * 512 * 3 / 2];
        b[2048..2055].copy_from_slice(b"PCD_IPI");
        // Neutral chroma, a luma of 100 at the first pixel: grey.
        b[0x30000] = 100;
        b[0x30000 + 1536..0x30000 + 1536 + 768]
            .iter_mut()
            .enumerate()
            .for_each(|(i, v)| *v = if i < 384 { 156 } else { 137 });
        let pic = pcd(&b).unwrap();
        assert_eq!(pic.size(), (768, 512));
        assert_eq!(pic.px(0, 0), [135, 135, 135, 255]);
        b[0x0e02] = 1;
        assert_eq!(pcd(&b).unwrap().size(), (512, 768));
        assert!(pcd(&b[..3000]).is_err());
    }

    #[test]
    fn a_tim_texture_reads_its_colour_table() {
        // 4-bit, a table of two colours (see-through, red), 4 × 1.
        let mut b = Vec::new();
        for n in [0x10u32, 8, 12 + 32] {
            b.extend(n.to_le_bytes());
        }
        b.extend([0, 0, 0, 0, 16, 0, 1, 0]);
        b.extend([0, 0, 31, 0]);
        b.extend([0u8; 28]);
        b.extend(14u32.to_le_bytes());
        b.extend([0, 0, 0, 0, 1, 0, 1, 0]);
        b.extend([0x01, 0x10]);
        let pic = tim(&b).unwrap();
        assert_eq!(pic.size(), (4, 1));
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(2, 0), pic.px(3, 0)], [RED, [0, 0, 0, 0], [0, 0, 0, 0], RED]);
        // 15-bit direct: blue is the top five bits.
        let mut d = Vec::new();
        for n in [0x10u32, 2, 14] {
            d.extend(n.to_le_bytes());
        }
        d.extend([0, 0, 0, 0, 1, 0, 1, 0, 0, 0x7c]);
        assert_eq!(tim(&d).unwrap().px(0, 0), BLUE);
        hostile(tim, &b);
    }
}
