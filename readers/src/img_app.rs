//! The files of drawing programs and the kin of PNG and JPEG: Aseprite
//! sprites (first frame, flattened), OpenRaster and Krita documents
//! (their merged picture), GIMP brushes and patterns, MNG and JNG, and
//! the multi-picture JPEG (MPO).

use crate::img_old::PAGES;
use crate::img_pic::*;

/// The picture a ZIP document keeps of itself, merged: OpenRaster's and
/// Krita's `mergedimage.png`. `index` is the member that lists the
/// layers (`stack.xml`, `maindoc.xml`).
fn merged(b: &[u8], index: &str, layer_tag: &str) -> Res {
    let xml = crate::zip::zip_read(b, index).map(|x| String::from_utf8_lossy(&x).into_owned()).unwrap_or_default();
    let layers = xml.matches(layer_tag).count();
    // The merged picture at full size; failing that, the small preview.
    let found = ["mergedimage.png", "preview.png", "Thumbnails/thumbnail.png"]
        .iter()
        .find_map(|name| crate::zip::zip_read(b, name).ok().map(|png| (*name, png)));
    let (name, png) =
        found.ok_or("it holds no merged picture and no preview, and its layers are not composited here")?;
    let (w, h) = crate::img_tool::png_size(&png).ok_or("the picture it keeps of itself is not a PNG")?;
    let mut pic = Pic::file(w, h, "png", "image/png", png);
    if layers > 0 {
        pic = pic.fact("layers", layers.to_string());
    }
    Ok(pic.note(if name == "mergedimage.png" {
        "its merged picture is shown, as the program saved it"
    } else {
        "it keeps no merged picture: its small preview is shown, not its full size"
    }))
}

/// An OpenRaster document: a ZIP of layers, their stack, and the merged picture.
pub fn ora(b: &[u8]) -> Res {
    merged(b, "stack.xml", "<layer ")
}

/// A Krita document: the same idea, its layers listed in `maindoc.xml`.
pub fn kra(b: &[u8]) -> Res {
    let mut pic = merged(b, "maindoc.xml", "<layer ")?;
    let xml =
        crate::zip::zip_read(b, "maindoc.xml").map(|x| String::from_utf8_lossy(&x).into_owned()).unwrap_or_default();
    // The image's colour space: `colorspacename="RGBA"` on its element.
    if let Some(space) = xml.split("colorspacename=\"").nth(1).and_then(|s| s.split('"').next()) {
        pic = pic.fact("colour", space.to_string());
    }
    Ok(pic)
}

/// A file's PNG-style chunks after its 8-byte signature: `(type, body)`.
fn chunks(b: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    let mut i = 8;
    while out.len() < 100_000
        && let (Ok(len), Ok(kind)) = (be32(b, i), at(b, i + 4, 4))
    {
        let Ok(body) = at(b, i + 8, len) else { break };
        out.push((kind, body));
        i += 12 + len;
    }
    out
}

/// Chunks as a PNG file: the signature, then each with its length and
/// checksum.
fn png_of(list: &[(&[u8], &[u8])]) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, body) in list {
        png.extend((body.len() as u32).to_be_bytes());
        png.extend(*kind);
        png.extend(*body);
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(body);
        png.extend(crc.sum().to_be_bytes());
    }
    png
}

/// A JPEG Network Graphics picture: JPEG data in `JDAT` chunks, and an
/// optional alpha channel kept apart — as PNG data (`IDAT`) or a second
/// JPEG (`JDAA`).
pub fn jng(b: &[u8]) -> Res {
    if !b.starts_with(b"\x8bJNG\r\n\x1a\n") {
        return Err("not a JNG picture".into());
    }
    jng_chunks(&chunks(b))
}

fn jng_chunks(list: &[(&[u8], &[u8])]) -> Res {
    let head = list.iter().find(|(k, _)| k == b"JHDR").map(|(_, body)| *body).ok_or("it has no JHDR header")?;
    let (w, h) = dims(be32(head, 0)?, be32(head, 4)?)?;
    let (colour, alpha_bits, alpha_kind) = (u8at(head, 8)?, u8at(head, 12)?, u8at(head, 13)?);
    let join = |kind: &[u8; 4]| {
        list.iter().filter(|(k, _)| k == kind).flat_map(|(_, body)| body.iter().copied()).collect::<Vec<u8>>()
    };
    let jpeg = join(b"JDAT");
    let facts = |pic: Pic| {
        pic.fact("colour", if colour & 2 != 0 { "colour JPEG" } else { "greyscale JPEG" }).fact(
            "alpha",
            match (colour & 4 != 0, alpha_kind) {
                (false, _) => "none".to_string(),
                (_, 0) => format!("{alpha_bits}-bit, kept as PNG data"),
                _ => format!("{alpha_bits}-bit, kept as a JPEG"),
            },
        )
    };
    if colour & 4 == 0 {
        return Ok(facts(Pic::file(w as u32, h as u32, "jpg", "image/jpeg", jpeg)));
    }
    // With alpha: both halves are decoded and joined.
    let img =
        image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).map_err(|e| e.to_string())?.to_rgba8();
    let alpha = if alpha_kind == 0 {
        let mut ihdr = [(w as u32).to_be_bytes(), (h as u32).to_be_bytes()].concat();
        ihdr.extend([alpha_bits as u8, 0, 0, 0, 0]);
        let idat = join(b"IDAT");
        let png = png_of(&[(b"IHDR", &ihdr), (b"IDAT", &idat), (b"IEND", &[])]);
        image::load_from_memory_with_format(&png, image::ImageFormat::Png)
    } else {
        image::load_from_memory_with_format(&join(b"JDAA"), image::ImageFormat::Jpeg)
    }
    .map_err(|e| format!("its alpha channel does not decode: {e}"))?
    .to_luma8();
    if img.dimensions() != (w as u32, h as u32) || alpha.dimensions() != img.dimensions() {
        return Err("its colour and its alpha are not the size its header says".into());
    }
    let mut px = img.into_raw();
    px.iter_mut().skip(3).step_by(4).zip(alpha.as_raw()).for_each(|(a, v)| *a = *v);
    Ok(facts(Pic::rgba(w, h, px)))
}

/// A Multiple-image Network Graphics animation: its header's counts,
/// and its first frame — the first PNG (or JNG) it embeds, shown as it is.
pub fn mng(b: &[u8]) -> Res {
    if !b.starts_with(b"\x8aMNG\r\n\x1a\n") {
        return Err("not an MNG animation".into());
    }
    let list = chunks(b);
    let head = list.iter().find(|(k, _)| k == b"MHDR").map(|(_, body)| *body).ok_or("it has no MHDR header")?;
    let (w, h, ticks) = (be32(head, 0)?, be32(head, 4)?, be32(head, 8)?);
    let pictures = list.iter().filter(|(k, _)| matches!(*k, b"IHDR" | b"JHDR")).count();
    let frames = match be32(head, 16)? {
        0 => pictures,
        n => n,
    };
    let first = list.iter().position(|(k, _)| matches!(*k, b"IHDR" | b"JHDR"));
    let mut pic = match first {
        None => Pic::none("it embeds no picture: its frames are drawn from objects this reader does not follow"),
        Some(at) if list[at].0 == b"JHDR" => {
            let end = list[at..].iter().position(|(k, _)| k == b"IEND").map_or(list.len(), |e| at + e + 1);
            jng_chunks(&list[at..end])?
        }
        Some(at) => {
            let end = list[at..].iter().position(|(k, _)| k == b"IEND").map_or(list.len(), |e| at + e + 1);
            let mut own: Vec<(&[u8], &[u8])> = list[at..end].to_vec();
            // A picture may leave its palette empty to use the file's own.
            let global = list[..at].iter().find(|(k, _)| k == b"PLTE").copied();
            if let (Some(global), Some(empty)) =
                (global, own.iter_mut().find(|(k, body)| k == b"PLTE" && body.is_empty()))
            {
                *empty = global;
            }
            let png = png_of(&own);
            let (pw, ph) = crate::img_tool::png_size(&png).unwrap_or((0, 0));
            dims(pw as usize, ph as usize)?;
            Pic::file(pw, ph, "png", "image/png", png)
        }
    };
    pic = pic.frames(frames).fact("frames", frames.to_string()).fact("canvas", format!("{w} × {h}"));
    if ticks > 0 && be32(head, 20)? > 0 {
        pic = pic.fact("duration", format!("{:.2} s", be32(head, 20)? as f64 / ticks as f64));
    }
    if frames > 1 {
        pic = pic.note("its first frame is shown: the animation is not played");
    }
    Ok(pic)
}

/// A multi-picture JPEG (MPO): several JPEGs end to end — a stereo
/// pair, a burst, a panorama's parts. The first is shown as it is.
pub fn mpo(b: &[u8]) -> Res {
    let found = crate::img_raw::jpegs(b);
    let first = found.first().ok_or("it holds no whole JPEG")?;
    let jpeg = &b[first.start..first.end];
    let (facts, turn) = crate::img::jpeg_exif(&jpeg[..jpeg.len().min(1 << 18)]);
    let (w, h) = if turn > 4 { (first.h, first.w) } else { (first.w, first.h) };
    let mut pic =
        Pic::file(w as u32, h as u32, "jpg", "image/jpeg", jpeg.to_vec()).fact("pictures", found.len().to_string());
    pic.facts.extend(facts);
    if found.len() > 1 {
        let sizes: Vec<String> = found.iter().take(8).map(|j| format!("{} × {}", j.w, j.h)).collect();
        pic = pic.fact("sizes", sizes.join(", ")).note(format!("the first of its {} pictures is shown", found.len()));
    }
    Ok(pic)
}

/// One GIMP brush at `i`: a header (its length, a version, the size,
/// bytes a pixel, then `GIMP` and a spacing in version 2), a name, the
/// pixels. A one-byte brush is a mask of ink: drawn black on white.
fn brush(b: &[u8], i: usize) -> Result<(usize, usize, Vec<u8>, String, usize), String> {
    let (head, version, bytes) = (be32(b, i)?, be32(b, i + 4)?, be32(b, i + 16)?);
    let (w, h) = dims(be32(b, i + 8)?, be32(b, i + 12)?)?;
    let fixed = match version {
        1 => 20,
        2 if at(b, i + 20, 4)? == b"GIMP" => 28,
        v => return Err(format!("brush version {v} is not one this reader knows")),
    };
    if !matches!(bytes, 1 | 4) || head < fixed {
        return Err(format!("a brush of {bytes} bytes a pixel is not one this reader draws"));
    }
    let name = text(at(b, i + fixed, head - fixed)?);
    let data = at(b, i + head, w * h * bytes)?;
    let px =
        if bytes == 4 { data.to_vec() } else { data.iter().flat_map(|v| [255 - v, 255 - v, 255 - v, 255]).collect() };
    Ok((w, h, px, name, i + head + w * h * bytes))
}

/// A GIMP brush (.gbr).
pub fn gbr(b: &[u8]) -> Res {
    let (w, h, px, name, _) = brush(b, 0)?;
    let colour = if be32(b, 16)? == 4 { "RGBA" } else { "greyscale mask (ink drawn black)" };
    let mut pic = Pic::rgba(w, h, px).fact("name", name).fact("colour", colour);
    if be32(b, 4)? == 2 {
        pic = pic.fact("spacing", format!("{}%", be32(b, 24)?));
    }
    Ok(pic)
}

/// A GIMP brush pipe (.gih): a name, a line of counts and placement
/// rules, then that many brushes — shown one a page.
pub fn gih(b: &[u8]) -> Res {
    let mut lines = b.splitn(3, |c| *c == b'\n');
    let (Some(name), Some(rules), Some(_)) = (lines.next(), lines.next(), lines.next()) else {
        return Err("not a brush pipe: no name and count lines".into());
    };
    let rules = String::from_utf8_lossy(rules);
    let count: usize =
        rules.split_whitespace().next().and_then(|n| n.parse().ok()).ok_or("its brush count is not a number")?;
    let mut i = name.len() + rules.len() + 2;
    let mut pages = Vec::new();
    for _ in 0..count.min(PAGES) {
        let (w, h, px, _, next) = brush(b, i)?;
        pages.push((w as u32, h as u32, px));
        i = next;
    }
    let mut pic =
        Pic::new(Shown::Pages(pages)).frames(count).fact("name", text(name)).fact("brushes", count.to_string());
    if count > PAGES {
        pic = pic.note(format!("the first {PAGES} of its {count} brushes are shown"));
    }
    Ok(pic)
}

/// A GIMP pattern (.pat): a header like a brush's, `GPAT`, a name, then
/// grey, grey with alpha, RGB or RGBA pixels.
pub fn gpat(b: &[u8]) -> Res {
    if b.get(20..24) != Some(b"GPAT") {
        return Err("not a GIMP pattern".into());
    }
    let (head, bytes) = (be32(b, 0)?, be32(b, 16)?);
    let (w, h) = dims(be32(b, 8)?, be32(b, 12)?)?;
    if !(1..=4).contains(&bytes) || head < 24 {
        return Err(format!("a pattern of {bytes} bytes a pixel is not one this reader draws"));
    }
    let data = at(b, head, w * h * bytes)?;
    let px = data
        .chunks_exact(bytes)
        .flat_map(|p| match bytes {
            1 => [p[0], p[0], p[0], 255],
            2 => [p[0], p[0], p[0], p[1]],
            3 => [p[0], p[1], p[2], 255],
            _ => [p[0], p[1], p[2], p[3]],
        })
        .collect();
    Ok(Pic::rgba(w, h, px)
        .fact("name", text(at(b, 24, head - 24)?))
        .fact("colour", ["greyscale", "greyscale with alpha", "RGB", "RGBA"][bytes - 1]))
}

/// Aseprite's 8-bit multiply and divide, rounded its way.
fn mul8(a: i32, b: i32) -> i32 {
    let t = a * b + 0x80;
    ((t >> 8) + t) >> 8
}

fn div8(a: i32, b: i32) -> i32 {
    (a * 255 + b / 2) / b
}

/// `src` over `back` (straight RGBA) as Aseprite rounds it.
fn ase_normal(back: [u8; 4], src: [u8; 4], opacity: i32) -> [u8; 4] {
    let (ba, sa) = (back[3] as i32, src[3] as i32);
    if ba == 0 {
        return [src[0], src[1], src[2], mul8(sa, opacity) as u8];
    }
    if sa == 0 {
        return back;
    }
    let sa = mul8(sa, opacity);
    let ra = sa + ba - mul8(ba, sa);
    let ch = |c: usize| (back[c] as i32 + (src[c] as i32 - back[c] as i32) * sa / ra) as u8;
    [ch(0), ch(1), ch(2), ra as u8]
}

/// A step from `back` towards `src`, alpha included.
fn ase_merge(back: [u8; 4], src: [u8; 4], opacity: i32) -> [u8; 4] {
    let (ba, sa) = (back[3] as i32, src[3] as i32);
    let ra = ba + mul8(sa - ba, opacity);
    let ch = |c: usize| match (ba, sa) {
        (0, _) => src[c],
        (_, 0) => back[c],
        _ => (back[c] as i32 + mul8(src[c] as i32 - back[c] as i32, opacity)) as u8,
    };
    if ra == 0 { [0; 4] } else { [ch(0), ch(1), ch(2), ra as u8] }
}

/// One channel of a separable blend mode (Aseprite's numbering).
fn ase_channel(mode: usize, b: i32, s: i32) -> i32 {
    let multiply = |b: i32, s: i32| mul8(b, s);
    let screen = |b: i32, s: i32| b + s - mul8(b, s);
    let hard = |b: i32, s: i32| if s < 128 { multiply(b, s << 1) } else { screen(b, (s << 1) - 255) };
    match mode {
        1 => multiply(b, s),
        2 => screen(b, s),
        3 => hard(s, b),
        4 => b.min(s),
        5 => b.max(s),
        // Colour dodge and burn.
        6 if b == 0 => 0,
        6 if b >= 255 - s => 255,
        6 => div8(b, 255 - s),
        7 if b == 255 => 255,
        7 if 255 - b >= s => 0,
        7 => 255 - div8(255 - b, s),
        8 => hard(b, s),
        // Soft light, in real numbers.
        9 => {
            let (b, s) = (b as f64 / 255.0, s as f64 / 255.0);
            let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
            let r = if s <= 0.5 { b - (1.0 - 2.0 * s) * b * (1.0 - b) } else { b + (2.0 * s - 1.0) * (d - b) };
            (r * 255.0 + 0.5) as i32
        }
        10 => (b - s).abs(),
        11 => b + s - 2 * mul8(b, s),
        16 => (b + s).min(255),
        17 => (b - s).max(0),
        // Divide.
        18 if b == 0 => 0,
        18 if b >= s => 255,
        18 => div8(b, s),
        _ => s,
    }
}

/// The hue, saturation, colour and luminosity modes: one colour's
/// lightness or saturation given to the other.
fn ase_hsl(mode: usize, back: [u8; 4], src: [u8; 4]) -> [u8; 3] {
    let real = |c: [u8; 4]| [c[0] as f64 / 255.0, c[1] as f64 / 255.0, c[2] as f64 / 255.0];
    let lum = |c: [f64; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    let sat = |c: [f64; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    let set_lum = |c: [f64; 3], l: f64| {
        let d = l - lum(c);
        let c = c.map(|v| v + d);
        let (l, n, x) = (lum(c), c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
        let c = if n < 0.0 { c.map(|v| l + (v - l) * l / (l - n)) } else { c };
        if x > 1.0 { c.map(|v| l + (v - l) * (1.0 - l) / (x - l)) } else { c }
    };
    // The least, middle and greatest channel are picked the way
    // Aseprite's own comparisons break ties, so equal channels agree.
    let set_sat = |mut c: [f64; 3], s: f64| {
        let low = if c[1] < c[2] { 1 } else { 2 };
        let min = if c[0] < c[low] { 0 } else { low };
        let high = if c[1] > c[2] { 1 } else { 2 };
        let max = if c[0] > c[high] { 0 } else { high };
        let mid = match (c[0] > c[1], c[1] > c[2]) {
            (true, true) => 1,
            (true, false) => {
                if c[0] > c[2] {
                    2
                } else {
                    0
                }
            }
            (false, true) => {
                if c[2] > c[0] {
                    2
                } else {
                    0
                }
            }
            (false, false) => 1,
        };
        if c[max] > c[min] {
            c[mid] = (c[mid] - c[min]) * s / (c[max] - c[min]);
            c[max] = s;
        } else {
            c[mid] = 0.0;
            c[max] = 0.0;
        }
        c[min] = 0.0;
        c
    };
    let (b, s) = (real(back), real(src));
    let out = match mode {
        12 => set_lum(set_sat(s, sat(b)), lum(b)),
        13 => set_lum(set_sat(b, sat(s)), lum(b)),
        14 => set_lum(s, lum(b)),
        _ => set_lum(b, lum(s)),
    };
    out.map(|v| (255.0 * v) as u8)
}

/// A cel: its layer, z-index, place, opacity, size and pixels.
type Cel = (usize, i32, i32, i32, usize, usize, usize, Vec<u8>);

/// `src` laid on `back` in a layer's blend mode, at `opacity`.
fn ase_blend(mode: usize, back: [u8; 4], src: [u8; 4], opacity: i32) -> [u8; 4] {
    let normal = ase_normal(back, src, opacity);
    if mode == 0 || mode > 18 || back[3] == 0 {
        return normal;
    }
    let mixed = match mode {
        12..=15 => ase_hsl(mode, back, src),
        _ => [0, 1, 2].map(|c| ase_channel(mode, back[c] as i32, src[c] as i32) as u8),
    };
    let blend = ase_normal(back, [mixed[0], mixed[1], mixed[2], src[3]], opacity);
    // Where the backdrop is thin, the mode fades into a plain overlay.
    let ba = back[3] as i32;
    let towards = ase_merge(normal, blend, ba);
    ase_merge(towards, blend, mul8(ba, mul8(src[3] as i32, opacity)))
}

/// An Aseprite sprite: its first frame, flattened — each visible layer's
/// cel laid on in order, at its place, opacity and blend mode, tilemaps
/// drawn from their tilesets. RGBA, greyscale and indexed; raw and zlib
/// cels. (An indexed sprite has no blending: a pixel replaces what is
/// under it, as in Aseprite.)
pub fn aseprite(b: &[u8]) -> Res {
    if le16(b, 4)? != 0xa5e0 {
        return Err("not an Aseprite sprite".into());
    }
    let (frames, depth, flags) = (le16(b, 6)?, le16(b, 12)?, le32(b, 14)?);
    let (w, h) = dims(le16(b, 8)?, le16(b, 10)?)?;
    let clear = u8at(b, 28)?;
    let bytes = match depth {
        32 => 4,
        16 => 2,
        8 => 1,
        d => return Err(format!("a colour depth of {d} bits is not one Aseprite writes")),
    };
    let inflate = |data: &[u8], len: usize| {
        use std::io::Read as _;
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(data).take(len as u64).read_to_end(&mut raw).ok().map(|_| raw)
    };
    // (visible, blend mode, opacity, kind, child level, flags, tileset)
    let mut layers: Vec<(bool, usize, usize, usize, usize, usize, usize)> = Vec::new();
    // (id, tile width, tile height, every tile's pixels)
    let mut tilesets: Vec<(usize, usize, usize, Vec<u8>)> = Vec::new();
    let mut palette = vec![[0u8, 0, 0, 255]; 256];
    // The first frame's cels: (layer, z, x, y, opacity, width, height, pixels).
    let mut cels: Vec<Cel> = Vec::new();
    let (mut duration, mut skipped, mut flipped) = (0, 0, false);
    // The old palette chunk, kept beside the new one for old readers, has
    // no alpha to offer: it counts only alone.
    let mut new_palette = false;
    let mut at_frame = 128;
    for frame in 0..frames {
        let Ok(size) = le32(b, at_frame) else { break };
        if le16(b, at_frame + 4) != Ok(0xf1fa) {
            break;
        }
        duration += le16(b, at_frame + 8).unwrap_or(0);
        let count = match le32(b, at_frame + 12).unwrap_or(0) {
            0 => le16(b, at_frame + 6).unwrap_or(0),
            n => n,
        };
        // Only the first frame's content is drawn; the rest are counted.
        let mut i = at_frame + 16;
        for _ in 0..if frame == 0 { count.min(65536) } else { 0 } {
            let (Ok(len), Ok(kind)) = (le32(b, i), le16(b, i + 4)) else { break };
            let c = at(b, i + 6, len.saturating_sub(6)).unwrap_or_default();
            let short = |at: usize| le16(c, at).unwrap_or(0);
            match kind {
                0x2004 => {
                    let tileset = le32(c, 18 + short(16)).unwrap_or(0);
                    layers.push((
                        short(0) & 1 != 0,
                        short(10),
                        px8(c, 12) as usize,
                        short(2),
                        short(4),
                        short(0),
                        tileset,
                    ));
                }
                0x2005 => {
                    let (layer, kind) = (short(0), short(7));
                    let signed = |at: usize| short(at) as u16 as i16 as i32;
                    let (cw, ch) = (short(16), short(18));
                    let px = match kind {
                        0 => c.get(20..).map(<[u8]>::to_vec),
                        2 if dims(cw.max(1), ch.max(1)).is_ok() => {
                            inflate(c.get(20..).unwrap_or_default(), cw * ch * bytes)
                        }
                        // A tilemap: a grid of tile numbers into its layer's tileset.
                        3 => (|| {
                            let set = layers.get(layer).map(|l| l.6)?;
                            let (_, tw, th, tiles) = tilesets.iter().find(|t| t.0 == set)?;
                            dims((cw * tw).max(1), (ch * th).max(1)).ok()?;
                            let (id_mask, flips) =
                                (le32(c, 22).ok()?, le32(c, 26).ok()? | le32(c, 30).ok()? | le32(c, 34).ok()?);
                            let grid = inflate(c.get(48..)?, cw * ch * 4)?;
                            let mut px = vec![0u8; cw * tw * ch * th * bytes];
                            for (n, tile) in grid.as_chunks::<4>().0.iter().enumerate() {
                                let tile = u32::from_le_bytes(*tile) as usize;
                                flipped |= tile & flips != 0;
                                let (gx, gy, from) = (n % cw, n / cw, (tile & id_mask) * tw * th * bytes);
                                for row in 0..*th {
                                    let Some(line) = tiles.get(from + row * tw * bytes..from + (row + 1) * tw * bytes)
                                    else {
                                        break;
                                    };
                                    px[((gy * th + row) * cw * tw + gx * tw) * bytes..][..tw * bytes]
                                        .copy_from_slice(line);
                                }
                            }
                            Some((cw * tw, ch * th, px))
                        })()
                        .map(|(pw, ph, px)| {
                            cels.push((layer, signed(9), signed(2), signed(4), px8(c, 6) as usize, pw, ph, px));
                            Vec::new()
                        }),
                        _ => None,
                    };
                    match px {
                        Some(px) if kind != 3 => {
                            cels.push((layer, signed(9), signed(2), signed(4), px8(c, 6) as usize, cw, ch, px))
                        }
                        Some(_) => {}
                        None => skipped += 1,
                    }
                }
                0x2019 => {
                    new_palette = true;
                    let (first, last) = (le32(c, 4).unwrap_or(0), le32(c, 8).unwrap_or(0));
                    let mut p = 20;
                    for n in first..=last.min(first + 65535) {
                        let named = short(p) & 1 != 0;
                        if let (Some(slot), Some(rgba)) = (palette.get_mut(n), c.get(p + 2..p + 6)) {
                            slot.copy_from_slice(rgba);
                        }
                        p += 6 + if named { 2 + short(p + 6) } else { 0 };
                    }
                }
                // The old palette chunks: packets of (skip, count, colours).
                0x0004 | 0x0011 if !new_palette => {
                    let (mut p, mut n) = (2, 0);
                    for _ in 0..short(0) {
                        n += px8(c, p) as usize;
                        let count = if px8(c, p + 1) == 0 { 256 } else { px8(c, p + 1) as usize };
                        p += 2;
                        for _ in 0..count {
                            if let (Some(slot), Some(rgb)) = (palette.get_mut(n), c.get(p..p + 3)) {
                                let wide = |v: u8| if kind == 0x0011 { v << 2 | v >> 4 } else { v };
                                *slot = [wide(rgb[0]), wide(rgb[1]), wide(rgb[2]), 255];
                            }
                            (n, p) = (n + 1, p + 3);
                        }
                    }
                }
                // A tileset kept in the file: its tiles one under another.
                0x2023 => {
                    let (id, kind, count) = (le32(c, 0).unwrap_or(0), le32(c, 4).unwrap_or(0), le32(c, 8).unwrap_or(0));
                    let (tw, th) = (short(12), short(14));
                    let mut p = 34 + short(32);
                    if kind & 1 != 0 {
                        p += 8;
                    }
                    if kind & 2 != 0
                        && dims(tw.max(1), (th * count).max(1)).is_ok()
                        && let Some(px) = inflate(c.get(p + 4..).unwrap_or_default(), tw * th * count * bytes)
                    {
                        tilesets.push((id, tw, th, px));
                    }
                }
                _ => {}
            }
            i += len.max(6);
        }
        at_frame += size.max(16);
    }
    // A layer shows when it and every group above it are visible.
    // Cels are laid in layer order, moved by their own z-index.
    let mut shown = [true; 64];
    let mut order = Vec::new();
    for (n, layer) in layers.iter().enumerate() {
        let level = layer.4.min(62);
        let on = layer.0 && shown[level];
        shown[level + 1] = on;
        // Groups hold no pixels; a reference layer is not part of the picture.
        if on && layer.3 != 1 && layer.5 & 64 == 0 {
            order.extend(cels.iter().filter(|c| c.0 == n).map(|c| (n as i32 + c.1, c.1, c)));
        }
    }
    order.sort_by_key(|o| (o.0, o.1));
    let mut canvas = vec![0u8; w * h * 4];
    for (_, _, (n, _, cx, cy, cel_opacity, cw, ch, px)) in order {
        let (_, blend, opacity, _, _, layer_flags, _) = layers[*n];
        // The layer's own opacity counts only when the header says it does.
        let opacity = mul8(*cel_opacity as i32, if flags & 1 != 0 { opacity as i32 } else { 255 });
        for y in 0..*ch {
            for x in 0..*cw {
                let (tx, ty) = (cx + x as i32, cy + y as i32);
                let Some(p) = px.get((y * cw + x) * bytes..(y * cw + x + 1) * bytes) else { continue };
                if tx < 0 || ty < 0 || tx as usize >= w || ty as usize >= h {
                    continue;
                }
                let dst = &mut canvas[(ty as usize * w + tx as usize) * 4..][..4];
                let back = [dst[0], dst[1], dst[2], dst[3]];
                dst.copy_from_slice(&match bytes {
                    4 => ase_blend(blend, back, [p[0], p[1], p[2], p[3]], opacity),
                    2 => ase_blend(blend, back, [p[0], p[0], p[0], p[1]], opacity),
                    // The see-through index is solid on the background layer.
                    _ if p[0] as usize == clear && layer_flags & 8 == 0 => back,
                    _ => palette[p[0] as usize],
                });
            }
        }
    }
    let mut pic = Pic::rgba(w, h, canvas)
        .frames(frames)
        .fact("colour", ["indexed", "greyscale", "", "RGBA"][bytes - 1])
        .fact("frames", frames.to_string())
        .fact("layers", layers.len().to_string());
    if !tilesets.is_empty() {
        pic = pic.fact("tilesets", tilesets.len().to_string());
    }
    if frames > 1 {
        pic = pic.fact("duration", format!("{:.2} s", duration as f64 / 1000.0)).note("its first frame is shown");
    }
    if flipped {
        pic = pic.note("flipped tiles are drawn unflipped");
    }
    if skipped > 0 {
        pic = pic.note(format!("{skipped} cels of a kind this reader does not draw are left out"));
    }
    Ok(pic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip::tests::stored_zip;

    fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::from_pixel(w, h, image::Rgba(rgba))
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn a_layered_document_shows_its_merged_picture() {
        let merged = png(3, 2, [9, 8, 7, 255]);
        let pic = ora(&stored_zip("mergedimage.png", &merged)).unwrap();
        assert_eq!(pic.shown, Shown::File { w: 3, h: 2, ext: "png", mime: "image/png", bytes: merged.clone() });
        assert_eq!(pic.size(), (3, 2));
        let err = kra(&stored_zip("maindoc.xml", b"<DOC/>")).unwrap_err();
        assert!(err.contains("no merged picture"), "{err}");
        // Only a preview: shown, and said to be small.
        let pic = kra(&stored_zip("preview.png", &merged)).unwrap();
        assert!(pic.notes[0].contains("small preview"), "{:?}", pic.notes);
        assert!(ora(b"PK\x03\x04 cut").is_err());
    }

    fn chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32).to_be_bytes()[..], kind, body, &[0u8; 4]].concat()
    }

    #[test]
    fn an_mng_shows_its_first_png_and_counts_its_frames() {
        let frame = png(2, 2, [255, 0, 0, 255]);
        let mut mhdr = Vec::new();
        for n in [2u32, 2, 10, 2, 2, 20, 1] {
            mhdr.extend(n.to_be_bytes());
        }
        let b = [&b"\x8aMNG\r\n\x1a\n"[..], &chunk(b"MHDR", &mhdr), &frame[8..], &frame[8..], &chunk(b"MEND", &[])]
            .concat();
        let pic = mng(&b).unwrap();
        let Shown::File { bytes, w: 2, h: 2, .. } = &pic.shown else { panic!("{:?}", pic.shown) };
        // The checksums are made afresh: the picture decodes.
        let img = image::load_from_memory(bytes).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(1, 1).0, [255, 0, 0, 255]);
        assert_eq!((pic.frames, pic.get("duration")), (2, Some("2.00 s")));
        for end in 0..b.len() {
            _ = mng(&b[..end]);
        }
    }

    #[test]
    fn a_jng_joins_its_jpeg_and_its_alpha() {
        let jpeg = crate::img_raw::tests::jpeg(2, 2, [0, 0, 250]);
        // Alpha as PNG data: one grey row a pixel pair, filter byte 0.
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut z, &[0, 255, 0, 0, 128, 64]).unwrap();
        let idat = z.finish().unwrap();
        let mut jhdr = [2u32.to_be_bytes(), 2u32.to_be_bytes()].concat();
        jhdr.extend([14, 8, 8, 0, 8, 0, 0, 0]);
        let b = [
            &b"\x8bJNG\r\n\x1a\n"[..],
            &chunk(b"JHDR", &jhdr),
            &chunk(b"IDAT", &idat),
            &chunk(b"JDAT", &jpeg[..10]),
            &chunk(b"JDAT", &jpeg[10..]),
            &chunk(b"IEND", &[]),
        ]
        .concat();
        let pic = jng(&b).unwrap();
        let (p0, p1, p2) = (pic.px(0, 0), pic.px(1, 0), pic.px(1, 1));
        assert!(p0[2] > 240 && p0[0] < 12, "{p0:?}");
        assert_eq!((p0[3], p1[3], p2[3]), (255, 0, 64));
        assert_eq!(pic.get("alpha"), Some("8-bit, kept as PNG data"));
        // No alpha: the JPEG as it is.
        jhdr[8] = 10;
        let plain = [&b"\x8bJNG\r\n\x1a\n"[..], &chunk(b"JHDR", &jhdr), &chunk(b"JDAT", &jpeg)].concat();
        assert_eq!(jng(&plain).unwrap().shown, Shown::File { w: 2, h: 2, ext: "jpg", mime: "image/jpeg", bytes: jpeg });
        for end in 0..b.len() {
            _ = jng(&b[..end]);
        }
    }

    #[test]
    fn a_multi_picture_jpeg_shows_its_first() {
        let (a, c) = (crate::img_raw::tests::jpeg(4, 2, [250, 0, 0]), crate::img_raw::tests::jpeg(2, 2, [0, 0, 0]));
        let pic = mpo(&[&a[..], &c].concat()).unwrap();
        assert_eq!(pic.shown, Shown::File { w: 4, h: 2, ext: "jpg", mime: "image/jpeg", bytes: a });
        assert_eq!((pic.get("pictures"), pic.get("sizes")), (Some("2"), Some("4 × 2, 2 × 2")));
        assert!(mpo(b"\xff\xd8\xff\xe0").is_err());
    }

    fn brush_file(bytes: u32, name: &[u8], data: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        for n in [28 + name.len() as u32, 2, 2, 1, bytes] {
            b.extend(n.to_be_bytes());
        }
        b.extend(b"GIMP");
        b.extend(25u32.to_be_bytes());
        b.extend(name);
        b.extend(data);
        b
    }

    #[test]
    fn gimp_brushes_and_patterns_are_read() {
        let mask = brush_file(1, b"dot\0", &[255, 0]);
        let pic = gbr(&mask).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [[0, 0, 0, 255], [255, 255, 255, 255]]);
        assert_eq!((pic.get("name"), pic.get("spacing")), (Some("dot"), Some("25%")));
        let colour = brush_file(4, b"c\0", &[255, 0, 0, 255, 0, 0, 255, 128]);
        assert_eq!(gbr(&colour).unwrap().px(1, 0), [0, 0, 255, 128]);
        // A pipe of the two.
        let pipe = [&b"pipe\n2 ncells:2\n"[..], &mask, &colour].concat();
        let pic = gih(&pipe).unwrap();
        let Shown::Pages(pages) = &pic.shown else { panic!("{:?}", pic.shown) };
        assert_eq!((pages.len(), &pages[1].2[4..8]), (2, &[0, 0, 255, 128][..]));
        // A pattern: the same header with its own mark, three bytes a pixel.
        let mut pat = brush_file(3, b"p\0", &[255, 0, 0, 0, 0, 255]);
        pat[20..24].copy_from_slice(b"GPAT");
        pat.drain(24..28);
        pat[3] -= 4;
        let pic = gpat(&pat).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [[255, 0, 0, 255], [0, 0, 255, 255]]);
        for file in [&mask, &pipe, &pat] {
            for end in 0..file.len() {
                _ = gbr(&file[..end]);
                _ = gih(&file[..end]);
                _ = gpat(&file[..end]);
            }
        }
    }

    /// A sprite of 2 × 1: chunks for one frame, behind the two headers.
    fn sprite(depth: u16, frames: u16, chunks: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (kind, data) in chunks {
            body.extend((data.len() as u32 + 6).to_le_bytes());
            body.extend(kind.to_le_bytes());
            body.extend(data);
        }
        let mut b = vec![0u8; 4];
        for n in [0xa5e0u16, frames, 2, 1, depth, 1, 0] {
            b.extend(n.to_le_bytes());
        }
        b.resize(128, 0);
        for f in 0..frames {
            let own = if f == 0 { &body[..] } else { &[] };
            b.extend((own.len() as u32 + 16).to_le_bytes());
            b.extend([0xfa, 0xf1, 0, 0, 100, 0, 0, 0]);
            b.extend(if f == 0 { chunks.len() as u32 } else { 0 }.to_le_bytes());
            b.extend(own);
        }
        b
    }

    fn layer(flags: u16, opacity: u8) -> (u16, Vec<u8>) {
        let mut c = [flags, 0, 0, 0, 0, 0].iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
        c.extend([opacity, 0, 0, 0, 1, 0, b'L']);
        (0x2004, c)
    }

    fn cel(layer: u16, x: i16, kind: u16, w: u16, data: &[u8]) -> (u16, Vec<u8>) {
        let mut c = [layer.to_le_bytes(), x.to_le_bytes(), 0i16.to_le_bytes()].concat();
        c.push(255);
        c.extend(kind.to_le_bytes());
        c.extend([0u8; 7]);
        c.extend(w.to_le_bytes());
        c.extend(1u16.to_le_bytes());
        c.extend(data);
        (0x2005, c)
    }

    #[test]
    fn an_aseprite_frame_is_flattened_from_its_cels() {
        // Red and blue below; above, one half-opaque green pixel at x = 1;
        // above that, a hidden white layer.
        let b = sprite(
            32,
            3,
            &[
                layer(1, 255),
                layer(1, 128),
                layer(0, 255),
                cel(0, 0, 0, 2, &[255, 0, 0, 255, 0, 0, 255, 255]),
                cel(1, 1, 0, 1, &[0, 255, 0, 255]),
                cel(2, 0, 0, 2, &[255; 8]),
            ],
        );
        let pic = aseprite(&b).unwrap();
        assert_eq!(pic.size(), (2, 1));
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [[255, 0, 0, 255], [0, 128, 127, 255]]);
        assert_eq!((pic.get("frames"), pic.get("layers"), pic.get("duration")), (Some("3"), Some("3"), Some("0.30 s")));
        // Indexed, a zlib cel: index 0 is see-through, 1 is red by the palette.
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut z, &[1, 0]).unwrap();
        let mut pal = vec![0u8; 20];
        pal[4..12].copy_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
        pal.extend([0, 0, 255, 0, 0, 255]);
        let b = sprite(8, 1, &[(0x2019, pal), layer(1, 255), cel(0, 0, 2, 2, &z.finish().unwrap())]);
        let pic = aseprite(&b).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [[255, 0, 0, 255], [0, 0, 0, 0]]);
        // Blend modes, on solid colours: multiply and screen by channel.
        assert_eq!(ase_blend(1, [200, 100, 0, 255], [128, 255, 10, 255], 255), [100, 100, 0, 255]);
        assert_eq!(ase_blend(2, [200, 100, 0, 255], [128, 255, 10, 255], 255), [228, 255, 10, 255]);
        // On nothing, a mode is a plain overlay.
        assert_eq!(ase_blend(1, [0; 4], [128, 255, 10, 200], 255), [128, 255, 10, 200]);
        for end in 0..b.len() {
            _ = aseprite(&b[..end]);
        }
        for at in 128..b.len() {
            let mut bad = b.clone();
            bad[at] = 0xff;
            _ = aseprite(&bad);
        }
    }
}
