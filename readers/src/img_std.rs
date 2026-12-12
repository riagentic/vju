//! More of the common formats than a bare decode gives: every page of a
//! TIFF and what its tags say (compression, colour, georeferencing),
//! every size in an icon, an animated cursor's frames.

use crate::img_old::PAGES;
use crate::img_pic::*;

/// A TIFF's directories, classic or BigTIFF, in either byte order.
struct Tiff<'a> {
    b: &'a [u8],
    little: bool,
    big: bool,
}

impl Tiff<'_> {
    fn open(b: &[u8]) -> Option<Tiff<'_>> {
        let little = match b.get(..2)? {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        match u16e(b, 2, little).ok()? {
            42 => Some(Tiff { b, little, big: false }),
            43 => Some(Tiff { b, little, big: true }),
            _ => None,
        }
    }

    /// An offset or a count: 32 bits, or BigTIFF's 64 (whose high half
    /// no file here can use).
    fn word(&self, i: usize) -> Option<usize> {
        if !self.big {
            return u32e(self.b, i, self.little).ok();
        }
        let (a, b) = (u32e(self.b, i, self.little).ok()?, u32e(self.b, i + 4, self.little).ok()?);
        let (low, high) = if self.little { (a, b) } else { (b, a) };
        (high == 0).then_some(low)
    }

    /// Where each directory starts, in order: each ends with the next
    /// one's offset. A loop or a thousand pages ends the walk.
    fn dirs(&self) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        let mut next = self.word(if self.big { 8 } else { 4 });
        while let Some(dir) = next.filter(|d| *d != 0 && !out.contains(d) && out.len() < 1000) {
            let Some(n) = self.count(dir) else { break };
            out.push(dir);
            next = self.word(dir + if self.big { 8 + n * 20 } else { 2 + n * 12 });
        }
        out
    }

    fn count(&self, dir: usize) -> Option<usize> {
        if self.big { self.word(dir) } else { u16e(self.b, dir, self.little).ok() }
    }

    /// The entry for `tag` in the directory at `dir`: its type, its
    /// count, and where its values are.
    fn entry(&self, dir: usize, tag: usize) -> Option<(usize, usize, usize)> {
        let (first, step) = if self.big { (dir + 8, 20) } else { (dir + 2, 12) };
        let e = (0..self.count(dir)?.min(4096))
            .map(|i| first + i * step)
            .find(|e| u16e(self.b, *e, self.little).ok() == Some(tag))?;
        let kind = u16e(self.b, e + 2, self.little).ok()?;
        let count = self.word(e + 4)?;
        let unit = [1, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8, 4, 1, 1, 8, 8, 8].get(kind).copied().unwrap_or(1);
        // Values that fit the slot sit in it.
        let (slot, room) = if self.big { (e + 12, 8) } else { (e + 8, 4) };
        let at = if unit * count <= room { slot } else { self.word(slot)? };
        Some((kind, count, at))
    }

    /// A tag's values as numbers (bytes, shorts, longs, doubles).
    fn numbers(&self, dir: usize, tag: usize) -> Vec<f64> {
        let Some((kind, count, at)) = self.entry(dir, tag) else { return Vec::new() };
        (0..count.min(4096))
            .map_while(|i| match kind {
                1 | 6 | 7 => self.b.get(at + i).map(|v| *v as f64),
                3 | 8 => u16e(self.b, at + i * 2, self.little).ok().map(|v| v as f64),
                4 | 9 | 13 => u32e(self.b, at + i * 4, self.little).ok().map(|v| v as f64),
                5 | 10 => {
                    let (n, d) =
                        (u32e(self.b, at + i * 8, self.little).ok()?, u32e(self.b, at + i * 8 + 4, self.little).ok()?);
                    Some(n as f64 / d.max(1) as f64)
                }
                12 => {
                    let s: [u8; 8] = self.b.get(at + i * 8..at + i * 8 + 8)?.try_into().ok()?;
                    Some(if self.little { f64::from_le_bytes(s) } else { f64::from_be_bytes(s) })
                }
                16..=18 => self.word(at + i * 8).map(|v| v as f64),
                _ => None,
            })
            .collect()
    }

    fn number(&self, dir: usize, tag: usize) -> Option<usize> {
        self.numbers(dir, tag).first().map(|v| *v as usize)
    }

    fn ascii(&self, dir: usize, tag: usize) -> Option<String> {
        let (kind, count, at) = self.entry(dir, tag)?;
        let s = text(self.b.get(at..at.checked_add(count.min(400))?)?);
        (kind == 2 && !s.is_empty()).then_some(s)
    }
}

fn compression(code: usize) -> String {
    match code {
        1 => "none",
        2 => "CCITT run-length",
        3 => "CCITT Group 3 fax",
        4 => "CCITT Group 4 fax",
        5 => "LZW",
        6 => "JPEG (old style)",
        7 => "JPEG",
        8 | 32946 => "Deflate",
        32773 => "PackBits",
        34712 => "JPEG 2000",
        34887 => "LERC",
        34925 => "LZMA",
        50000 => "Zstandard",
        50001 => "WebP",
        50002 => "JPEG XL",
        n => return format!("code {n}"),
    }
    .to_string()
}

/// A pixel whose colours were multiplied by its alpha, with them whole.
fn straight([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let whole = |c: u8| match u32::from(a) {
        0 | 255 => c,
        a => ((u32::from(c) * 255 + a / 2) / a).min(255) as u8,
    };
    [whole(r), whole(g), whole(b), a]
}

/// A TIFF: its first page's tags as facts, and every page (to a cap)
/// decoded — a file of several pages is shown page by page.
pub fn tiff(b: &[u8]) -> Res {
    let t = Tiff::open(b).ok_or("not a TIFF file")?;
    let dirs = t.dirs();
    let first = *dirs.first().ok_or("it has no directory: no picture")?;
    let mut facts: Vec<(&'static str, String)> = Vec::new();
    let bits = t.numbers(first, 258).first().map_or(1, |v| *v as usize);
    let samples = t.number(first, 277).unwrap_or(1);
    let colour = match t.number(first, 262).unwrap_or(1) {
        0 | 1 if bits == 1 => "black and white".to_string(),
        0 | 1 => "greyscale".to_string(),
        2 if samples > 3 => "RGB with alpha".to_string(),
        2 => "RGB".to_string(),
        3 => "palette".to_string(),
        4 => "transparency mask".to_string(),
        5 => "CMYK".to_string(),
        6 => "YCbCr".to_string(),
        8 => "CIE L*a*b*".to_string(),
        32803 => "colour filter array (a sensor's raw data)".to_string(),
        n => format!("photometric {n}"),
    };
    let float = if t.number(first, 339) == Some(3) { " float" } else { "" };
    facts.push(("colour", format!("{bits}-bit{float} {colour}")));
    facts.push(("compression", compression(t.number(first, 259).unwrap_or(1))));
    if t.big {
        facts.push(("variant", "BigTIFF (64-bit offsets)".into()));
    }
    if let (Some(w), Some(h)) = (t.number(first, 322), t.number(first, 323)) {
        facts.push(("tiles", format!("{w} × {h}")));
    }
    if let (Some(x), Some(y)) = (t.numbers(first, 282).first(), t.numbers(first, 283).first())
        && *x > 0.0
    {
        let unit = if t.number(first, 296) == Some(3) { "per cm" } else { "dpi" };
        facts.push(("resolution", format!("{x:.0} × {y:.0} {unit}")));
    }
    for (name, tag) in [("software", 305), ("changed", 306), ("description", 270), ("artist", 315)] {
        facts.extend(t.ascii(first, tag).map(|v| (name, v)));
    }
    // GeoTIFF: a pixel's size on the ground, where the corner is, and
    // the coordinate system's EPSG code from the key directory.
    let scale = t.numbers(first, 33550);
    let tie = t.numbers(first, 33922);
    let keys = t.numbers(first, 34735);
    if !keys.is_empty() || !scale.is_empty() {
        let code = keys
            .as_chunks::<4>()
            .0
            .iter()
            .skip(1)
            .find(|k| matches!(k[0] as usize, 3072 | 2048) && k[1] == 0.0 && k[3] > 0.0);
        let system = code.map_or("no EPSG code".to_string(), |k| format!("EPSG:{}", k[3] as usize));
        facts.push(("georeferenced", system));
        if let [x, y, ..] = scale[..] {
            facts.push(("pixel size", format!("{x} × {y} ground units")));
        }
        if let [_, _, _, x, y, ..] = tie[..] {
            facts.push(("origin", format!("{x}, {y}")));
        }
        facts.extend(t.ascii(first, 42113).map(|v| ("no-data value", v)));
    }
    // A page is decoded by pointing the header at its directory. A
    // palette page, which the decoder does not take, is read as grey
    // (its photometric tag rewritten) and coloured by its own map.
    let mut copy = if dirs.len() > 1 || t.number(first, 262) == Some(3) { b.to_vec() } else { Vec::new() };
    let mut page = |dir: usize| -> Result<(u32, u32, Vec<u8>), String> {
        let (w, h) = (t.number(dir, 256).unwrap_or(0), t.number(dir, 257).unwrap_or(0));
        dims(w, h)?;
        let (bits, map) = (t.number(dir, 258).unwrap_or(1), t.numbers(dir, 320));
        let palette = t.number(dir, 262) == Some(3) && bits <= 8 && map.len() >= 3 << bits;
        let whole = if copy.is_empty() {
            b
        } else {
            let field = if t.big { 8..16 } else { 4..8 };
            let mut offset = (dir as u64).to_le_bytes()[..field.len()].to_vec();
            if !t.little {
                offset.reverse();
            }
            copy[field].copy_from_slice(&offset);
            if let (true, Some((3, 1, at))) = (palette, t.entry(dir, 262)) {
                copy[at..at + 2].copy_from_slice(&if t.little { 1u16.to_le_bytes() } else { 1u16.to_be_bytes() });
            }
            &copy[..]
        };
        let img = image::load_from_memory_with_format(whole, image::ImageFormat::Tiff).map_err(|e| e.to_string())?;
        if palette {
            // Grey samples are indexes spread over 0..=255: brought
            // back, then looked up (the map is 16-bit: reds, greens, blues).
            let (n, top) = (1usize << bits, (1usize << bits) - 1);
            let grey = img.to_luma8();
            let px = grey
                .as_raw()
                .iter()
                .flat_map(|v| {
                    let i = (*v as usize * top + 127) / 255;
                    [
                        (map[i] as usize >> 8) as u8,
                        (map[n + i] as usize >> 8) as u8,
                        (map[2 * n + i] as usize >> 8) as u8,
                        255,
                    ]
                })
                .collect();
            return Ok((grey.width(), grey.height(), px));
        }
        let mut img = img.to_rgba8();
        // Its extra channel says whether the colours were already
        // multiplied by their alpha: those are divided back.
        if t.number(dir, 338) == Some(1) {
            img.pixels_mut().for_each(|p| p.0 = straight(p.0));
        }
        Ok((img.width(), img.height(), img.into_raw()))
    };
    let mut pic = if dirs.len() == 1 {
        match page(first) {
            Ok((w, h, px)) => Pic::new(Shown::Rgba { w, h, px }),
            Err(e) => Pic::none(format!("no preview is available ({e})")),
        }
    } else {
        // Pages that decode are shown; the first that does not ends them.
        let mut pages = Vec::new();
        let mut why = None;
        for dir in dirs.iter().take(PAGES) {
            match page(*dir) {
                Ok(p) => pages.push(p),
                Err(e) => {
                    why = Some(format!("page {} is not decoded ({e})", pages.len() + 1));
                    break;
                }
            }
        }
        let mut pic = if pages.is_empty() {
            Pic::none(format!("no preview is available: {}", why.take().unwrap_or_default()))
        } else {
            Pic::new(Shown::Pages(pages))
        };
        pic = pic.frames(dirs.len());
        facts.insert(0, ("pages", dirs.len().to_string()));
        if let Some(why) = why {
            pic = pic.note(why);
        } else if dirs.len() > PAGES {
            pic = pic.note(format!("the first {PAGES} of its {} pages are shown", dirs.len()));
        }
        pic
    };
    pic.facts = facts;
    Ok(pic)
}

/// An icon or cursor file: every size it holds is listed, and the
/// largest (the deepest, among equals) is shown — a PNG as it is, a
/// bitmap as an icon file of that one picture.
pub fn ico(b: &[u8]) -> Res {
    let (kind, n) = (le16(b, 2)?, le16(b, 4)?);
    if le16(b, 0)? != 0 || !matches!(kind, 1 | 2) || n == 0 {
        return Err("not an icon file".into());
    }
    let cursor = kind == 2;
    // (width, height, bits, the entry, its picture's bytes)
    let mut icons = Vec::new();
    for i in 0..n.min(256) {
        let e = at(b, 6 + i * 16, 16)?;
        let side = |v: u8| if v == 0 { 256 } else { v as usize };
        let Ok(data) = at(b, le32(e, 12)?, le32(e, 8)?) else { continue };
        let png = data.starts_with(b"\x89PNG\r\n\x1a\n");
        // A PNG says its own size and depth; a bitmap's header its depth.
        let (w, h, bits) = if png {
            (be32(data, 16).unwrap_or(0), be32(data, 20).unwrap_or(0), 32)
        } else {
            (side(e[0]), side(e[1]), le16(data, 14).unwrap_or(0))
        };
        icons.push((w, h, bits, e, data, png));
    }
    let best = icons.iter().max_by_key(|i| (i.0 * i.1, i.2)).ok_or("it lists no picture that is whole")?;
    let (w, h, _, entry, data, png) = *best;
    let mut pic = if png {
        Pic::file(w as u32, h as u32, "png", "image/png", data.to_vec())
    } else {
        let mut one = vec![0, 0, kind as u8, 0, 1, 0];
        one.extend(&entry[..12]);
        one.extend(22u32.to_le_bytes());
        one.extend(data);
        Pic::file(w as u32, h as u32, "ico", "image/x-icon", one)
    };
    let list: Vec<String> = icons
        .iter()
        .take(32)
        .map(|(w, h, bits, .., png)| format!("{w} × {h} ({bits}-bit{})", if *png { " PNG" } else { "" }))
        .collect();
    pic = pic.kind(if cursor { "Cursor" } else { "Icon" }).fact("sizes", list.join(", "));
    if cursor {
        pic = pic.fact("hot spot", format!("{}, {}", le16(entry, 4)?, le16(entry, 6)?));
    }
    if icons.len() > 1 {
        pic = pic.note(format!("the largest of its {} pictures is shown", icons.len()));
    }
    Ok(pic)
}

/// An Apple icon file: the same picture at several sizes, each an entry
/// (a type, a length, a body). The largest that can be drawn is shown —
/// a PNG as it is, an old packed bitmap (`is32`, `il32`, `ih32`, `it32`)
/// unpacked and given its mask's transparency — and every entry is listed.
pub fn icns(b: &[u8]) -> Res {
    if !b.starts_with(b"icns") {
        return Err("not an Apple icon file".into());
    }
    let mut entries: Vec<(&[u8], &[u8])> = Vec::new();
    let mut i = 8;
    while entries.len() < 256
        && let (Ok(kind), Ok(len)) = (at(b, i, 4), be32(b, i + 4))
        && len >= 8
    {
        entries.push((kind, &b[i + 8..i.saturating_add(len).min(b.len())]));
        i = i.saturating_add(len);
    }
    // What can be drawn: (side, is a PNG, the entry's body, its mask's type).
    let mut drawn: Vec<(usize, bool, &[u8], &[u8; 4])> = Vec::new();
    let mut list = Vec::new();
    for (kind, body) in &entries {
        let packed = match *kind {
            b"is32" => Some((16, b"s8mk")),
            b"il32" => Some((32, b"l8mk")),
            b"ih32" => Some((48, b"h8mk")),
            b"it32" => Some((128, b"t8mk")),
            _ => None,
        };
        if body.starts_with(b"\x89PNG\r\n\x1a\n") {
            let (w, h) = (be32(body, 16).unwrap_or(0), be32(body, 20).unwrap_or(0));
            list.push(format!("{w} × {h} (PNG)"));
            drawn.push((w, true, body, b"    "));
        } else if body.get(4..8) == Some(b"jP  ") || body.starts_with(b"\xff\x4f\xff\x51") {
            // Its size is the one its type stands for.
            let side = match *kind {
                b"ic07" => 128,
                b"ic08" | b"ic13" => 256,
                b"ic09" | b"ic14" => 512,
                b"ic10" => 1024,
                b"ic11" => 32,
                b"ic12" => 64,
                _ => 0,
            };
            list.push(if side > 0 { format!("{side} × {side} (JPEG 2000)") } else { "JPEG 2000".to_string() });
        } else if let Some((side, mask)) = packed {
            list.push(format!("{side} × {side} (packed)"));
            drawn.push((side, false, body, mask));
        }
    }
    let other = entries
        .iter()
        .filter(|(k, _)| {
            matches!(
                *k,
                b"ICON"
                    | b"ICN#"
                    | b"ics#"
                    | b"ich#"
                    | b"icm#"
                    | b"icl4"
                    | b"icl8"
                    | b"ics4"
                    | b"ics8"
                    | b"ich4"
                    | b"ich8"
                    | b"icm4"
                    | b"icm8"
            )
        })
        .count();
    let best = drawn.iter().max_by_key(|d| (d.0, d.1));
    let mut pic = match best {
        Some((side, true, png, _)) => {
            let h = be32(png, 20).unwrap_or(0);
            Pic::file(*side as u32, h as u32, "png", "image/png", png.to_vec())
        }
        Some((side, false, body, mask)) => {
            let n = side * side;
            // The largest starts with four empty bytes. Each channel in
            // turn is run-length packed (a file may keep it plain).
            let data = if *side == 128 { body.get(4..).unwrap_or_default() } else { body };
            let mut planes = Vec::with_capacity(n * 3);
            if data.len() == n * 3 {
                planes.extend(data);
            } else {
                let mut p = 0;
                for channel in 1..=3 {
                    while planes.len() < n * channel {
                        let Some(code) = data.get(p) else { return Err(cut()) };
                        let room = n * channel - planes.len();
                        if code & 0x80 != 0 {
                            let v = *data.get(p + 1).ok_or_else(cut)?;
                            planes.resize(planes.len() + (*code as usize - 125).min(room), v);
                            p += 2;
                        } else {
                            let run = at(data, p + 1, *code as usize + 1)?;
                            planes.extend(&run[..run.len().min(room)]);
                            p += 1 + run.len();
                        }
                    }
                }
            }
            let alpha = entries.iter().find(|(k, body)| k == mask && body.len() >= n).map(|(_, body)| *body);
            let px = (0..n)
                .flat_map(|i| [planes[i], planes[n + i], planes[2 * n + i], alpha.map_or(255, |a| a[i])])
                .collect();
            Pic::rgba(*side, *side, px)
        }
        None if list.is_empty() => {
            Pic::none("it holds only the oldest kinds of icon (1, 4 and 8-bit), which are not drawn here")
        }
        None => Pic::none("its pictures are JPEG 2000, which is not decoded here"),
    };
    if !list.is_empty() {
        pic = pic.fact("icons", list.join(", "));
    }
    if other > 0 {
        pic = pic.fact("older icons", format!("{other} of 1, 4 or 8 bits"));
    }
    if drawn.len() > 1 {
        pic = pic.note(format!("the largest of its {} pictures is shown", list.len()));
    }
    Ok(pic)
}

/// An animated cursor: a RIFF file of icon frames. The first frame is
/// shown; the header says how many there are and how fast they turn.
pub fn ani(b: &[u8]) -> Res {
    if !b.starts_with(b"RIFF") || b.get(8..12) != Some(b"ACON") {
        return Err("not an animated cursor".into());
    }
    let (mut head, mut first, mut frames) = (None, None, 0);
    let mut names = Vec::new();
    // Chunks, and the chunks inside its lists (one level is all it has).
    let mut walk = vec![(12, b.len())];
    while let Some((mut i, end)) = walk.pop() {
        while let (Ok(id), Ok(len)) = (at(b, i, 4), le32(b, i + 4))
            && i < end
            && names.len() < 64
        {
            let body = &b[i + 8..(i + 8).saturating_add(len).min(b.len())];
            match id {
                b"anih" => head = Some(body),
                b"LIST" => walk.push((i + 12, (i + 8).saturating_add(len))),
                b"icon" => {
                    frames += 1;
                    first = first.or(Some(body));
                }
                b"INAM" => names.push(("title", text(body))),
                b"IART" => names.push(("artist", text(body))),
                _ => {}
            }
            i = (i + 8).saturating_add(len + (len & 1));
        }
    }
    let head = head.ok_or("it has no header chunk")?;
    let (steps, rate) = (le32(head, 8)?, le32(head, 28)?);
    let mut pic = match first {
        Some(icon) => ico(icon)?,
        None => Pic::none("its frames are raw bitmaps, not icons: not drawn here"),
    };
    pic.facts.insert(0, ("frames", format!("{frames} pictures in {steps} steps")));
    // A step lasts `rate` sixtieths of a second unless a rate chunk says otherwise.
    pic.facts.insert(1, ("speed", format!("{:.2} s a step", rate as f64 / 60.0)));
    pic.facts.extend(names);
    pic.notes = vec![format!("its first frame is shown; the animation has {steps} steps")];
    Ok(pic.kind("Animated cursor").frames(steps))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A little-endian TIFF of pages, each one RGB pixel of that colour.
    fn tiff_file(pages: &[[u8; 3]], extra: &[(u16, u16, u32, u32)]) -> Vec<u8> {
        let mut b = b"II*\0\x08\0\0\0".to_vec();
        for (n, rgb) in pages.iter().enumerate() {
            let dir = b.len();
            let mut entries = vec![
                (256u16, 3u16, 1u32, 1u32),
                (257, 3, 1, 1),
                (258, 3, 1, 8),
                (259, 3, 1, 1),
                (262, 3, 1, 2),
                (273, 4, 1, 0),
                (277, 3, 1, 3),
                (278, 3, 1, 1),
                (279, 4, 1, 3),
            ];
            entries.extend(extra);
            let data = dir + 2 + entries.len() * 12 + 4;
            entries[5].3 = data as u32;
            b.extend((entries.len() as u16).to_le_bytes());
            for (tag, kind, count, value) in &entries {
                b.extend(tag.to_le_bytes());
                b.extend(kind.to_le_bytes());
                b.extend(count.to_le_bytes());
                b.extend(value.to_le_bytes());
            }
            let next = if n + 1 < pages.len() { data + 3 + (data + 3) % 2 } else { 0 };
            b.extend((next as u32).to_le_bytes());
            b.extend(rgb);
            b.resize(b.len() + b.len() % 2, 0);
        }
        b
    }

    /// Colours stored multiplied by their alpha come back whole.
    #[test]
    fn a_premultiplied_pixel_is_made_straight() {
        assert_eq!(straight([50, 25, 0, 128]), [100, 50, 0, 128]);
        assert_eq!(straight([9, 200, 3, 255]), [9, 200, 3, 255]);
        assert_eq!(straight([7, 7, 7, 0]), [7, 7, 7, 0]);
        assert_eq!(straight([200, 0, 0, 10]), [255, 0, 0, 10]);
    }

    #[test]
    fn a_tiff_shows_every_page() {
        let one = tiff_file(&[[255, 0, 0]], &[]);
        let pic = tiff(&one).unwrap();
        assert_eq!(pic.px(0, 0), [255, 0, 0, 255]);
        assert_eq!((pic.get("colour"), pic.get("compression")), (Some("8-bit RGB"), Some("none")));
        let three = tiff_file(&[[255, 0, 0], [0, 255, 0], [0, 0, 255]], &[]);
        let pic = tiff(&three).unwrap();
        let Shown::Pages(pages) = &pic.shown else { panic!("{:?}", pic.shown) };
        assert_eq!(
            pages.iter().map(|p| p.2[..3].to_vec()).collect::<Vec<_>>(),
            [[255, 0, 0], [0, 255, 0], [0, 0, 255]]
        );
        assert_eq!((pic.frames, pic.get("pages")), (3, Some("3")));
        for end in 0..three.len() {
            _ = tiff(&three[..end]);
        }
        // A directory that points back at itself ends the walk.
        let mut looped = one.clone();
        let next = looped.len() - 4 - 4;
        looped[next..next + 4].copy_from_slice(&8u32.to_le_bytes());
        assert_eq!(Tiff::open(&looped).unwrap().dirs(), [8]);
    }

    #[test]
    fn a_geotiff_says_where_it_is() {
        // The key directory in the value slot would not fit: both tags
        // point past the file's one page.
        let mut b = tiff_file(&[[1, 2, 3]], &[(33550, 12, 3, 0), (34735, 3, 8, 0)]);
        let (scale, keys) = (b.len() as u32, b.len() as u32 + 24);
        for v in [30.0f64, 30.0, 0.0] {
            b.extend(v.to_le_bytes());
        }
        for v in [1u16, 1, 0, 1, 3072, 0, 1, 32633] {
            b.extend(v.to_le_bytes());
        }
        let dir = 8 + 2;
        b[dir + 9 * 12 + 8..][..4].copy_from_slice(&scale.to_le_bytes());
        b[dir + 10 * 12 + 8..][..4].copy_from_slice(&keys.to_le_bytes());
        let pic = tiff(&b).unwrap();
        assert_eq!(pic.get("georeferenced"), Some("EPSG:32633"));
        assert_eq!(pic.get("pixel size"), Some("30 × 30 ground units"));
    }

    fn icon_file(kind: u16, pictures: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut b = [0u16, kind, pictures.len() as u16].iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
        let mut at = 6 + 16 * pictures.len();
        for (side, data) in pictures {
            b.extend([*side, *side, 0, 0, 3, 0, 4, 0]);
            b.extend((data.len() as u32).to_le_bytes());
            b.extend((at as u32).to_le_bytes());
            at += data.len();
        }
        pictures.iter().for_each(|(_, data)| b.extend(data));
        b
    }

    /// A 1 × 1 bitmap as an icon keeps it: a header, one BGRA pixel, a mask row.
    fn dib(bgra: [u8; 4]) -> Vec<u8> {
        let mut d = Vec::new();
        for n in [40u32, 1, 2] {
            d.extend(n.to_le_bytes());
        }
        d.extend([1, 0, 32, 0]);
        d.extend([0u8; 24]);
        d.extend(bgra);
        d.extend([0u8; 4]);
        d
    }

    #[test]
    fn an_apple_icon_shows_its_largest_picture() {
        let entry = |kind: &[u8; 4], body: &[u8]| [&kind[..], &(body.len() as u32 + 8).to_be_bytes(), body].concat();
        let file = |body: Vec<u8>| [&b"icns"[..], &(body.len() as u32 + 8).to_be_bytes(), &body].concat();
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(64, 64, image::Rgba([0, 0, 255, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        // A packed 16 × 16: red by a run of 256 (two codes), green
        // literal zeros, blue a run; its mask half see-through.
        let mut packed = vec![0xff, 200, 0xfe, 200];
        packed.extend([[127u8; 1].to_vec(), vec![0; 128]].concat().repeat(2));
        packed.extend([0xff, 7, 0xfe, 7]);
        let old = file([entry(b"is32", &packed), entry(b"s8mk", &[128; 256]), entry(b"ICN#", &[0; 8])].concat());
        let pic = icns(&old).unwrap();
        assert_eq!((pic.size(), pic.px(0, 0), pic.px(15, 15)), ((16, 16), [200, 0, 7, 128], [200, 0, 7, 128]));
        assert_eq!((pic.get("icons"), pic.get("older icons")), (Some("16 × 16 (packed)"), Some("1 of 1, 4 or 8 bits")));
        // A PNG beside it is larger: shown as it is.
        let both = file([entry(b"is32", &packed), entry(b"icp6", &png), entry(b"ic08", b"\0\0\0\x0cjP  ")].concat());
        let pic = icns(&both).unwrap();
        assert_eq!(pic.shown, Shown::File { w: 64, h: 64, ext: "png", mime: "image/png", bytes: png });
        assert_eq!(pic.get("icons"), Some("16 × 16 (packed), 64 × 64 (PNG), 256 × 256 (JPEG 2000)"));
        // Only JPEG 2000: said, not drawn. A zero length ends the walk.
        let pic = icns(&file(entry(b"ic08", b"\0\0\0\x0cjP  "))).unwrap();
        assert!(matches!(&pic.shown, Shown::None(why) if why.contains("JPEG 2000")));
        assert!(matches!(icns(b"icns\0\0\0\x10\0\0\0\0\0\0\0\0").unwrap().shown, Shown::None(_)));
        for end in 0..old.len() {
            _ = icns(&old[..end]);
        }
    }

    #[test]
    fn an_icon_lists_its_sizes_and_shows_the_largest() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(48, 48, image::Rgba([0, 0, 255, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let b = icon_file(1, &[(1, dib([0, 0, 255, 255])), (48, png.clone())]);
        let pic = ico(&b).unwrap();
        assert_eq!(pic.get("sizes"), Some("1 × 1 (32-bit), 48 × 48 (32-bit PNG)"));
        assert_eq!(pic.shown, Shown::File { w: 48, h: 48, ext: "png", mime: "image/png", bytes: png });
        // A bitmap alone is shown as an icon file of that one picture.
        let b = icon_file(2, &[(1, dib([0, 0, 255, 255]))]);
        let pic = ico(&b).unwrap();
        let Shown::File { bytes, ext: "ico", .. } = &pic.shown else { panic!("{:?}", pic.shown) };
        let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Ico).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!((pic.kind.as_deref(), pic.get("hot spot")), (Some("Cursor"), Some("3, 4")));
        for end in 0..b.len() {
            _ = ico(&b[..end]);
        }
    }

    #[test]
    fn an_animated_cursor_counts_its_frames() {
        let chunk = |id: &[u8; 4], body: &[u8]| {
            let mut c = [&id[..], &(body.len() as u32).to_le_bytes(), body].concat();
            c.resize(c.len() + c.len() % 2, 0);
            c
        };
        let frame = icon_file(2, &[(1, dib([0, 255, 0, 255]))]);
        let mut anih = Vec::new();
        for n in [36u32, 2, 3, 0, 0, 0, 0, 6, 1] {
            anih.extend(n.to_le_bytes());
        }
        let frames = [&b"fram"[..], &chunk(b"icon", &frame), &chunk(b"icon", &frame)].concat();
        let info = [&b"INFO"[..], &chunk(b"INAM", b"Busy\0")].concat();
        let body = [&b"ACON"[..], &chunk(b"LIST", &info), &chunk(b"anih", &anih), &chunk(b"LIST", &frames)].concat();
        let b = [&b"RIFF"[..], &(body.len() as u32).to_le_bytes(), &body].concat();
        let pic = ani(&b).unwrap();
        assert_eq!(pic.get("frames"), Some("2 pictures in 3 steps"));
        assert_eq!((pic.get("speed"), pic.get("title"), pic.frames), (Some("0.10 s a step"), Some("Busy"), 3));
        assert!(matches!(pic.shown, Shown::File { w: 1, h: 1, .. }));
        for end in 0..b.len() {
            _ = ani(&b[..end]);
        }
    }
}
