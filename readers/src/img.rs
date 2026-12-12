//! Pictures: the window shows the common ones itself (from the file's
//! path, through `aio://app/file/…`); the rest are decoded to PNG here.

use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::io::BufRead;
use std::path::Path;

/// Formats the shared window serves directly (`file/…`): no copy is made.
const DIRECT: &[&str] = &["png", "jpeg", "gif", "webp", "bmp", "ico"];

/// The most pixels a picture's are decoded here: past it, the picture is
/// described by its dimensions and its bytes, but its pixels are not
/// decoded — a giant decode costs more memory than a preview is worth.
const PIXEL_CAP: u64 = 64_000_000;

/// The reason a picture past [`PIXEL_CAP`] is not decoded.
fn past_cap(w: u32, h: u32, label: &str) -> String {
    format!("{label}: no preview is available ({} × {} is past the {} MP pixel cap)", w, h, PIXEL_CAP / 1_000_000)
}

/// Read an image: dimensions always, a displayable source when one exists.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let mut doc = fmt.doc(path).meta("size", util::size(doc_size(path)));
    // SVG is text the window draws itself (SVGZ: the same, gzipped).
    if id == "svg" {
        let bytes = crate::read_file(path)?;
        let (svg, gzipped) = if bytes.starts_with(b"\x1f\x8b") {
            (crate::zip::gunzip(&bytes).map_err(|e| format!("cannot unzip its SVG: {e}"))?, true)
        } else {
            (bytes, false)
        };
        let text = String::from_utf8_lossy(&svg);
        let (w, h) = svg_size(&text).unwrap_or((0, 0));
        let src = if gzipped { util::data_url("image/svg+xml", &svg) } else { aio_local(path) };
        let mut summary = fmt.label().to_string();
        if w > 0 && h > 0 {
            doc = doc.meta("dimensions", format!("{w} × {h}"));
            summary = format!("{summary} · {w} × {h}");
        }
        if gzipped {
            summary.push_str(" · SVGZ");
        }
        let doc = doc.summary(summary);
        let doc = if gzipped { doc.note("unzipped for the window") } else { doc };
        return Ok(doc.body(Body::Image { src, width: w, height: h, frames: 1 }));
    }
    // `image` 0.25 ships a DDS decoder but turns its loader off, and has
    // none for Photoshop: both are decoded here ([`dds_image`],
    // [`psd_image`]). One neither can read still says what it is, and
    // shows its bytes under that.
    if matches!(id.as_str(), "dds" | "psd")
        && let Some((w, h)) = dims_of(path, &id)
    {
        doc = doc.meta("dimensions", format!("{w} × {h}"));
        if (w as u64) * (h as u64) > PIXEL_CAP {
            return Ok(doc.body(Body::unsupported(past_cap(w, h, fmt.label()))));
        }
        return Ok(match decoded(path, &id) {
            Ok(png) => doc
                .summary(format!("{} · {w} × {h} · decoded", fmt.label()))
                .note("decoded to PNG for the window")
                .body(Body::Image { src: aio_local(&png), width: w, height: h, frames: 1 }),
            Err(e) => doc
                .note(format!("cannot read its pixels: {e}"))
                .body(Body::unsupported(format!("{}: no preview is available ({e})", fmt.label()))),
        });
    }
    // An Apple icon holds the same picture at several sizes: the largest
    // PNG among them is shown as it is.
    if id == "icns" {
        let bytes = crate::read_file(path)?;
        let icons = icns(&bytes);
        let Some((w, h, _)) = icons.iter().max_by_key(|(w, ..)| *w).copied() else {
            return Ok(doc.summary(format!("{} · no PNG inside", fmt.label())).body(Body::unsupported(format!(
                "{}: it holds only the old packed bitmaps, which this reader does not draw",
                fmt.label()
            ))));
        };
        let sizes = icons.iter().map(|(w, h, _)| format!("{w} × {h}")).collect::<Vec<_>>().join(", ");
        doc = doc.meta("dimensions", format!("{w} × {h}")).meta("icons", sizes);
        return Ok(match decoded(path, &id) {
            Ok(png) => doc
                .summary(format!("{} · {w} × {h} · {}", fmt.label(), util::counted(icons.len(), "size", "sizes")))
                .body(Body::Image { src: aio_local(&png), width: w, height: h, frames: 1 }),
            Err(e) => doc.body(Body::unsupported(format!("{}: no preview is available ({e})", fmt.label()))),
        });
    }
    // AVIF is the browser's to decode: the window serves the file as it is.
    if id == "avif" {
        let (w, h) = dims_of(path, &id).unwrap_or((0, 0));
        let summary = if w > 0 { format!("{} · {w} × {h}", fmt.label()) } else { fmt.label().to_string() };
        return Ok(doc.summary(summary).body(Body::Image { src: aio_local(path), width: w, height: h, frames: 1 }));
    }
    // `image` reads the formats the window cannot: a PNG copy is made for
    // those; a broken or exotic one is still described, never fatal.
    match image::ImageReader::open(path).and_then(|r| r.with_guessed_format()) {
        Ok(reader) => match reader.into_dimensions() {
            Ok((w, h)) => {
                doc = doc
                    .meta("dimensions", format!("{w} × {h}"))
                    .meta("megapixels", format!("{:.2}", (w as f64 * h as f64) / 1e6));
                if DIRECT.contains(&id.as_str()) {
                    let head = crate::detect::read_head(path, 1 << 18).unwrap_or_default();
                    let (facts, turned) = match id.as_str() {
                        "jpeg" => exif(&head),
                        "png" => (png_kind(&head).into_iter().collect(), false),
                        _ => Default::default(),
                    };
                    for (k, v) in facts {
                        doc = doc.meta(k, v);
                    }
                    // The window draws a photo the way its camera was held:
                    // a picture turned on its side is as wide as it is tall.
                    let (w, h) = if turned { (h, w) } else { (w, h) };
                    let frames = frames(path, &id, &head);
                    let mut summary = format!("{} · {w} × {h}", fmt.label());
                    if frames > 1 {
                        doc = doc.meta("frames", frames.to_string());
                        summary = format!("{summary} · {frames} frames");
                    }
                    return Ok(doc.summary(summary).body(Body::Image {
                        src: aio_local(path),
                        width: w,
                        height: h,
                        frames,
                    }));
                }
                if (w as u64) * (h as u64) > PIXEL_CAP {
                    return Ok(doc.body(Body::unsupported(past_cap(w, h, fmt.label()))));
                }
                match decoded(path, &id) {
                    Ok(png) => {
                        let src = aio_local(&png);
                        return Ok(doc
                            .summary(format!("{} · {w} × {h} · decoded", fmt.label()))
                            .note("decoded to PNG for the window")
                            .body(Body::Image { src, width: w, height: h, frames: 1 }));
                    }
                    Err(e) => {
                        return Ok(doc.body(Body::unsupported(format!("cannot decode {}: {e}", fmt.label()))));
                    }
                }
            }
            // A format with no decoder here (XCF, HEIC, JPEG XL) says so
            // below, once; a format that has one says what went wrong.
            Err(e) if dims_of(path, &id).is_none() => doc = doc.note(format!("cannot read its pixels: {e}")),
            Err(_) => {}
        },
        Err(e) => doc = doc.note(format!("not an image this reader decodes: {e}")),
    }
    // A format no decoder here opens: its header still names its size, so
    // the window says what it is, and how big (and shows its bytes under it).
    if let Some((w, h)) = dims_of(path, &id) {
        doc = doc.meta("dimensions", format!("{w} × {h}"));
        return Ok(doc.summary(format!("{} · {w} × {h}", fmt.label())).body(Body::unsupported(format!(
            "{}: no preview is available (the format is not decodable here)",
            fmt.label()
        ))));
    }
    Ok(doc.body(Body::unsupported(format!(
        "{}: no preview is available (the format is not decodable here)",
        fmt.label()
    ))))
}

/// The URL the aio window serves this file at (its own origin only).
fn aio_local(path: &Path) -> String {
    util::file_url(&path.to_string_lossy())
}

/// Keep the decoded previews under 512 MB: the oldest go first, never the
/// one just made.
const IMG_CACHE_MAX: u64 = 512 * 1024 * 1024;

/// A PNG copy of `path` the window can show, made once per version of the
/// file: kept in the system's temp folder, named by the file's path, size
/// and time, so opening it again costs no decode. The folder and its copies
/// are kept to their owner, and a planted symlink is never taken for a copy.
fn decoded(path: &Path, id: &str) -> Result<std::path::PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let md = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (std::path::absolute(path).map_err(|e| e.to_string())?, md.len(), md.modified().ok()).hash(&mut h);
    let dir = std::env::temp_dir().join("view-img");
    let out = dir.join(format!("{:016x}.png", h.finish()));
    // A regular file with data in it is a copy; anything else — a planted
    // symlink above all — is made afresh.
    let kept = std::fs::symlink_metadata(&out).map(|m| m.is_file() && m.len() > 0).unwrap_or(false);
    if !kept {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        util::private(&dir, true);
        // Written aside, then renamed: a half-written copy is never shown.
        // Made fresh only, so a planted file is refused, never written through.
        let part = out.with_extension(format!("{}.part", std::process::id()));
        let png = decode_png(path, id)?;
        let mut made = std::fs::OpenOptions::new().write(true).create_new(true).open(&part);
        if let Err(e) = &made
            && e.kind() == std::io::ErrorKind::AlreadyExists
        {
            let _ = std::fs::remove_file(&part);
            made = std::fs::OpenOptions::new().write(true).create_new(true).open(&part);
        }
        use std::io::Write as _;
        let mut f = made.map_err(|e| e.to_string())?;
        f.write_all(&png).map_err(|e| e.to_string())?;
        drop(f);
        std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
        util::private(&out, false);
        util::prune_dir(&dir, IMG_CACHE_MAX, Some(&out));
    }
    Ok(out)
}

/// A DirectDraw surface: `image`'s decoder for the DXT kinds (its loader
/// skips DDS), and the masks for an uncompressed one.
fn dds_image(path: &Path) -> Result<image::DynamicImage, String> {
    let b = crate::read_file(path)?;
    if b.len() < 128 || &b[..4] != b"DDS " {
        return Err("not a DDS file".into());
    }
    let at =
        |at: usize| -> u32 { b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).unwrap_or(0) };
    let fourcc = &b[84..88];
    if matches!(fourcc, b"DXT1" | b"DXT3" | b"DXT5" | b"DX10") {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let decoder = image::codecs::dds::DdsDecoder::new(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
        return image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string());
    }
    let (width, height, bpp) = (at(16), at(12), at(88) as usize);
    if width == 0 || height == 0 || !(bpp == 24 || bpp == 32) {
        return Err(format!("its pixels are {bpp}-bit with no readable mask"));
    }
    let bytes = bpp / 8;
    let masks = [at(92), at(96), at(100), at(104)];
    let pitch = (at(20) as usize).max(width as usize * bytes);
    let mut img = image::RgbaImage::new(width, height);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let base = 128 + y * pitch + x * bytes;
            let Some(px) = b.get(base..base + bytes) else { continue };
            let mut v = 0u32;
            for (i, byte) in px.iter().enumerate() {
                v |= (*byte as u32) << (8 * i);
            }
            let mut out = [0u8; 4];
            for (c, mask) in masks.iter().enumerate() {
                if *mask == 0 {
                    out[c] = 255;
                    continue;
                }
                let shift = mask.trailing_zeros();
                let max = mask >> shift;
                let val = (v & mask) >> shift;
                out[c] = ((val as u64 * 255 + max as u64 / 2) / max as u64) as u8;
            }
            img.put_pixel(x as u32, y as u32, image::Rgba(out));
        }
    }
    Ok(image::DynamicImage::ImageRgba8(img))
}

fn decode_png(path: &Path, id: &str) -> Result<Vec<u8>, String> {
    if id == "icns" {
        // The largest PNG it holds, as it is: nothing to decode.
        let bytes = crate::read_file(path)?;
        let largest = icns(&bytes).into_iter().max_by_key(|(w, ..)| *w).ok_or("it holds no PNG")?;
        return Ok(largest.2.to_vec());
    }
    let img = match id {
        "dds" => dds_image(path)?,
        "psd" => psd_image(&crate::read_file(path)?)?,
        _ => image::ImageReader::open(path)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .decode()
            .map_err(|e| e.to_string())?,
    };
    // A very large picture is shown smaller: the view scales it anyway, and
    // a 100 MP PNG as a data URL would weigh more than the file.
    let img = if img.width() > 4096 || img.height() > 4096 { img.thumbnail(4096, 4096) } else { img };
    // Float pictures (HDR, EXR) have no PNG encoder of their own: their
    // pixels are written as 8-bit RGBA.
    let img = image::DynamicImage::ImageRgba8(img.to_rgba8());
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// A Photoshop document's flattened picture: the composite it keeps
/// after its layers, one plane per channel, raw or PackBits rows. RGB,
/// greyscale and CMYK at 8 or 16 bits; extra channels (saved selections,
/// spot colours) are not transparency and are left out.
fn psd_image(b: &[u8]) -> Result<image::DynamicImage, String> {
    let cut = || "the file is cut".to_string();
    let be16 = |at: usize| b.get(at..at + 2).map(|s| u16::from_be_bytes([s[0], s[1]]) as usize).ok_or_else(cut);
    let be32 =
        |at: usize| b.get(at..at + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize).ok_or_else(cut);
    if b.get(..4) != Some(b"8BPS") {
        return Err("not a Photoshop file".into());
    }
    // Version 2 is the large-document format (PSB): the same, with wider lengths.
    let big = be16(4)? == 2;
    let (channels, height, width, depth, mode) = (be16(12)?, be32(14)?, be32(18)?, be16(22)?, be16(24)?);
    let planes = match mode {
        1 | 8 => 1,
        3 => 3,
        4 => 4,
        _ => return Err(format!("its colour mode ({mode}) is not one this reader draws")),
    };
    if !matches!(depth, 8 | 16) || channels < planes {
        return Err(format!("its pixels are {depth}-bit in {channels} channels"));
    }
    if width == 0 || height == 0 || (width as u64) * (height as u64) > PIXEL_CAP {
        return Err("its size is not one this reader draws".into());
    }
    // Past the colour table, the resources and the layers: each section
    // says its own length.
    let mut at = 26usize;
    for section in 0..3 {
        let len = if section == 2 && big { be32(at)? << 32 | be32(at + 4)? } else { be32(at)? };
        at = at.checked_add(len + if section == 2 && big { 8 } else { 4 }).ok_or_else(cut)?;
    }
    let packed = match be16(at)? {
        0 => false,
        1 => true,
        n => return Err(format!("its composite is compressed in a way ({n}) this reader does not open")),
    };
    at += 2;
    let row = width * depth / 8;
    // PackBits: every row of every channel says its packed length first.
    let wide = if big { 4 } else { 2 };
    let mut data = at + if packed { channels * height * wide } else { 0 };
    let mut pixels = vec![255u8; width * height * 4];
    let mut line = vec![0u8; row];
    for plane in 0..planes {
        for y in 0..height {
            if packed {
                let count = at + (plane * height + y) * wide;
                let len = if big { be32(count)? } else { be16(count)? };
                unpack_bits(b.get(data..data.checked_add(len).ok_or_else(cut)?).ok_or_else(cut)?, &mut line);
                data += len;
            } else {
                line.copy_from_slice(b.get(data..data + row).ok_or_else(cut)?);
                data += row;
            }
            // A 16-bit sample's high byte is its 8-bit value.
            for (x, v) in line.iter().step_by(depth / 8).enumerate() {
                let px = &mut pixels[(y * width + x) * 4..][..4];
                match (planes, plane) {
                    (1, _) => px[..3].fill(*v),
                    // CMYK is kept inverted (255 is no ink): each colour
                    // is its own plane dimmed by the black one.
                    (4, 3) => px[..3].iter_mut().for_each(|c| *c = (u16::from(*c) * u16::from(*v) / 255) as u8),
                    _ => px[plane] = *v,
                }
            }
        }
    }
    image::RgbaImage::from_raw(width as u32, height as u32, pixels)
        .map(image::DynamicImage::ImageRgba8)
        .ok_or_else(|| "its size is not one this reader draws".into())
}

/// One PackBits row into `out`: a count byte, then that many bytes as
/// they are, or one byte that many times. A row that ends early leaves
/// the rest of `out` as it was.
fn unpack_bits(b: &[u8], out: &mut [u8]) {
    let (mut at, mut to) = (0usize, 0usize);
    while to < out.len() && at < b.len() {
        let n = b[at] as i8;
        at += 1;
        if n >= 0 {
            let len = (n as usize + 1).min(out.len() - to).min(b.len() - at);
            out[to..to + len].copy_from_slice(&b[at..at + len]);
            at += n as usize + 1;
            to += len;
        } else if n != -128 {
            let len = (1 - n as isize) as usize;
            let Some(v) = b.get(at) else { return };
            let end = (to + len).min(out.len());
            out[to..end].fill(*v);
            at += 1;
            to = end;
        }
    }
}

/// The PNG pictures of an Apple icon file — `(width, height, the PNG)` —
/// from its entries (a type, a length, a body). The old packed bitmaps
/// and JPEG 2000 entries are passed over.
fn icns(b: &[u8]) -> Vec<(u32, u32, &[u8])> {
    let mut out = Vec::new();
    let mut at = 8usize;
    while out.len() < 64
        && let Some(h) = b.get(at..at + 8)
    {
        let len = u32::from_be_bytes([h[4], h[5], h[6], h[7]]) as usize;
        if len < 8 {
            break;
        }
        let body = &b[at + 8..at.saturating_add(len).min(b.len())];
        if body.starts_with(b"\x89PNG\r\n\x1a\n")
            && let Some(size) = body.get(16..24)
        {
            let be = |s: &[u8]| u32::from_be_bytes([s[0], s[1], s[2], s[3]]);
            out.push((be(&size[..4]), be(&size[4..]), body));
        }
        at = at.saturating_add(len);
    }
    out
}

/// A PNG's own kind, from its header: its bit depth and what its pixels
/// hold.
fn png_kind(head: &[u8]) -> Option<(&'static str, String)> {
    let (depth, kind) = (head.get(24)?, head.get(25)?);
    let kind = match kind {
        0 => "greyscale",
        2 => "RGB",
        3 => "palette",
        4 => "greyscale with alpha",
        6 => "RGBA",
        _ => return None,
    };
    Some(("colour", format!("{depth}-bit {kind}")))
}

/// What a camera wrote into a JPEG (its Exif block): the camera, the
/// lens, when and how the picture was taken, where — and whether it is
/// kept on its side (the window draws it upright, so its width and height
/// swap). Every offset is the file's word and is checked; a damaged block
/// gives fewer facts, never a panic.
fn exif(head: &[u8]) -> (Vec<(&'static str, String)>, bool) {
    let mut facts = Vec::new();
    // The APP1 segment that starts `Exif\0\0`: a TIFF header follows.
    let mut at = 2usize;
    let tiff = loop {
        let Some(seg) = head.get(at..at + 4) else { return (facts, false) };
        if seg[0] != 0xff || matches!(seg[1], 0xda | 0xd9) {
            return (facts, false);
        }
        let len = u16::from_be_bytes([seg[2], seg[3]]) as usize;
        let body = head.get(at + 4..(at + 2 + len).min(head.len())).unwrap_or_default();
        if seg[1] == 0xe1 && body.starts_with(b"Exif\0\0") {
            break &body[6..];
        }
        at += 2 + len.max(2);
    };
    let little = tiff.starts_with(b"II");
    let u16_at = |at: usize| {
        tiff.get(at..at + 2)
            .map(|s| if little { u16::from_le_bytes([s[0], s[1]]) } else { u16::from_be_bytes([s[0], s[1]]) })
    };
    let u32_at = |at: usize| {
        let s: [u8; 4] = tiff.get(at..at + 4)?.try_into().ok()?;
        Some(if little { u32::from_le_bytes(s) } else { u32::from_be_bytes(s) })
    };
    // One directory's entries: (tag, type, count, where its value is).
    let entries = |dir: usize| -> Vec<(u16, u16, usize, usize)> {
        let n = u16_at(dir).unwrap_or(0).min(256) as usize;
        (0..n)
            .filter_map(|i| {
                let e = dir + 2 + i * 12;
                let (kind, count) = (u16_at(e + 2)?, u32_at(e + 4)? as usize);
                let unit = [1, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8][kind.min(10) as usize];
                // A value of four bytes or fewer sits in the entry itself.
                let value = if unit * count <= 4 { e + 8 } else { u32_at(e + 8)? as usize };
                Some((u16_at(e)?, kind, count, value))
            })
            .collect()
    };
    let text = |at: usize, count: usize| {
        let raw = tiff.get(at..at.checked_add(count.min(200))?)?;
        let s = String::from_utf8_lossy(raw.split(|c| *c == 0).next()?).trim().to_string();
        (!s.is_empty()).then_some(s)
    };
    let ratio = |at: usize| Some(f64::from(u32_at(at)?) / f64::from(u32_at(at + 4)?.max(1)));
    let mut turned = false;
    let (mut sub, mut gps) = (None, None);
    for (tag, _, count, value) in entries(u32_at(4).unwrap_or(0) as usize) {
        match tag {
            0x010f => facts.extend(text(value, count).map(|v| ("camera make", v))),
            0x0110 => facts.extend(text(value, count).map(|v| ("camera", v))),
            0x0131 => facts.extend(text(value, count).map(|v| ("software", v))),
            0x0132 => facts.extend(text(value, count).map(|v| ("changed", v))),
            0x0112 => turned = matches!(u16_at(value), Some(5..=8)),
            0x8769 => sub = u32_at(value),
            0x8825 => gps = u32_at(value),
            _ => {}
        }
    }
    for (tag, _, count, value) in sub.map(|at| entries(at as usize)).unwrap_or_default() {
        match tag {
            0x9003 => facts.extend(text(value, count).map(|v| ("taken", v))),
            0xa434 => facts.extend(text(value, count).map(|v| ("lens", v))),
            0x829a => facts.extend(
                ratio(value)
                    .filter(|s| *s > 0.0)
                    .map(|s| ("exposure", if s < 1.0 { format!("1/{:.0} s", 1.0 / s) } else { format!("{s} s") })),
            ),
            0x829d => facts.extend(ratio(value).map(|f| ("aperture", format!("f/{f:.1}")))),
            0x8827 => facts.extend(u16_at(value).map(|iso| ("ISO", iso.to_string()))),
            0x920a => facts.extend(ratio(value).map(|mm| ("focal length", format!("{mm:.0} mm")))),
            _ => {}
        }
    }
    // Where: degrees, minutes and seconds, south and west negative.
    let place = gps.map(|at| entries(at as usize)).unwrap_or_default();
    let degrees = |tag: u16, reference: u16| -> Option<f64> {
        let (_, _, _, at) = *place.iter().find(|e| e.0 == tag && e.2 == 3)?;
        let d = ratio(at)? + ratio(at + 8)? / 60.0 + ratio(at + 16)? / 3600.0;
        let (_, _, _, r) = *place.iter().find(|e| e.0 == reference)?;
        Some(if matches!(tiff.get(r)?, b'S' | b'W') { -d } else { d })
    };
    if let (Some(lat), Some(lon)) = (degrees(2, 1), degrees(4, 3)) {
        facts.push(("position", format!("{lat:.5}, {lon:.5}")));
    }
    (facts, turned)
}

/// How many frames an animation has — a GIF's, an animated PNG's, an
/// animated WebP's — else 1. A GIF and a WebP stream past: a giant
/// animation costs no more memory than its largest block.
fn frames(path: &Path, id: &str, head: &[u8]) -> u32 {
    let open = || std::fs::File::open(path).map(std::io::BufReader::new);
    match id {
        "gif" => open().map_or(1, |mut f| gif_frames(&mut f)),
        "png" => apng_frames(head),
        "webp" => open().map_or(1, |mut f| webp_frames(&mut f)),
        _ => 1,
    }
}

/// An animated PNG's frame count: its `acTL` chunk, which comes before
/// the pixels. A plain PNG has none: one picture.
fn apng_frames(head: &[u8]) -> u32 {
    let mut at = 8usize;
    while let Some(chunk) = head.get(at..at + 12) {
        let len = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as usize;
        match &chunk[4..8] {
            b"acTL" => return u32::from_be_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]).max(1),
            b"IDAT" => break,
            _ => at = at.saturating_add(12 + len),
        }
    }
    1
}

/// An animated WebP's frames: its `ANMF` chunks, counted by walking the
/// RIFF's chunk headers. A still has none: one picture.
fn webp_frames<R: BufRead + std::io::Seek>(r: &mut R) -> u32 {
    let mut head = [0u8; 12];
    if r.read_exact(&mut head).is_err() || &head[..4] != b"RIFF" || &head[8..] != b"WEBP" {
        return 1;
    }
    let mut n = 0u32;
    let mut chunk = [0u8; 8];
    // A million chunks bound the walk of a file that lies about itself.
    for _ in 0..1_000_000 {
        if r.read_exact(&mut chunk).is_err() {
            break;
        }
        n += u32::from(&chunk[..4] == b"ANMF");
        let len = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        if r.seek_relative(i64::from(len) + i64::from(len & 1)).is_err() {
            break;
        }
    }
    n.max(1)
}

/// Reads and throws away `n` bytes of `r` (a sub-block's pixels, a colour
/// table): the walk needs their place, not their content.
fn skip_bytes<R: BufRead>(r: &mut R, n: usize) -> std::io::Result<()> {
    let mut buf = [0u8; 256];
    let mut left = n;
    while left > 0 {
        let take = left.min(buf.len());
        r.read_exact(&mut buf[..take])?;
        left -= take;
    }
    Ok(())
}

/// A GIF's image descriptors, counted by walking its blocks as they stream
/// past (a `0x2c` byte inside pixel data is no frame). A file that ends
/// mid-walk counts what it held: the walk stops where the bytes stop.
fn gif_frames<R: BufRead>(r: &mut R) -> u32 {
    // Skips data sub-blocks (a length byte, then that many bytes) to the
    // 0 that ends them.
    let skip_blocks = |r: &mut R| -> std::io::Result<()> {
        loop {
            let mut len = [0u8; 1];
            r.read_exact(&mut len)?;
            skip_bytes(r, len[0] as usize)?;
            if len[0] == 0 {
                return Ok(());
            }
        }
    };
    let table = |flags: u8| if flags & 0x80 != 0 { 3usize << ((flags & 7) + 1) } else { 0 };
    let mut head = [0u8; 13];
    if r.read_exact(&mut head).is_err() {
        return 1; // too short to be a GIF: one picture
    }
    if skip_bytes(r, table(head[10])).is_err() {
        return 1; // the global colour table is not whole: one picture
    }
    let mut n = 0usize;
    let mut tag = [0u8; 1];
    while r.read(&mut tag).unwrap_or(0) == 1 {
        let stopped = match tag[0] {
            0x2c => {
                n += 1;
                let mut desc = [0u8; 9];
                if r.read_exact(&mut desc).is_err() {
                    break;
                }
                // The local colour table, then the LZW minimum code size,
                // then the pixels' sub-blocks to their 0.
                skip_bytes(r, table(desc[8])).is_err() || skip_bytes(r, 1).is_err() || skip_blocks(r).is_err()
            }
            0x21 => skip_bytes(r, 1).is_err() || skip_blocks(r).is_err(), // the label, then its sub-blocks
            _ => break,
        };
        if stopped {
            break;
        }
    }
    n.max(1) as u32
}

/// An SVG's width and height from its `<svg>` tag (not the XML
/// declaration before it): the two attributes when they are plain
/// numbers or pixels, else the `viewBox`'s size.
fn svg_size(text: &str) -> Option<(u32, u32)> {
    let tag = &text[text.find("<svg")?..];
    let tag = tag.get(..tag.find('>')?)?;
    let attr = |name: &str| -> Option<&str> {
        // The attribute itself, not one that ends with its name (`stroke-width=`).
        let at = tag.match_indices(name).find(|(i, _)| tag[..*i].ends_with(char::is_whitespace))?.0;
        let rest = tag[at + name.len()..].trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        rest[1..].split(quote).next()
    };
    let px =
        |v: &str| v.trim().trim_end_matches("px").parse::<f64>().ok().filter(|n| *n >= 1.0).map(|n| n.round() as u32);
    if let (Some(w), Some(h)) = (attr("width=").and_then(px), attr("height=").and_then(px)) {
        return Some((w, h));
    }
    let mut parts = attr("viewBox=")?.split([' ', ',']).filter(|p| !p.is_empty()).skip(2).map(px);
    Some((parts.next()??, parts.next()??))
}

/// A picture's pixel size from its own header, for the formats the `image`
/// crate has no decoder for: PSD, XCF, HEIC/AVIF and JPEG XL's container.
fn dims_of(path: &Path, id: &str) -> Option<(u32, u32)> {
    let head = crate::detect::read_head(path, 1 << 20).ok()?;
    let be = |at: usize| -> Option<u32> { head.get(at..at + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]])) };
    let le = |at: usize| -> Option<u32> { head.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])) };
    match id {
        "dds" if head.len() >= 20 => Some((le(16)?, le(12)?)),
        "psd" if head.len() >= 22 => Some((be(18)?, be(14)?)),
        "xcf" if head.len() >= 22 => Some((be(14)?, be(18)?)),
        "heic" | "avif" | "jxl" => ispe(&head),
        _ => None,
    }
}

/// The first `ispe` box's width and height (ISO BMFF: AVIF, HEIC, JXL).
fn ispe(b: &[u8]) -> Option<(u32, u32)> {
    let at = b.windows(4).position(|w| w == b"ispe")?;
    let be = |at: usize| -> Option<u32> { b.get(at..at + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]])) };
    Some((be(at + 8)?, be(at + 12)?))
}

fn doc_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The two tests below decode into the one shared cache folder and then
    /// remove it; a lock keeps one from deleting it under the other.
    static CACHE: Mutex<()> = Mutex::new(());

    #[test]
    fn a_path_becomes_a_file_url_with_escapes() {
        assert_eq!(util::file_url("/srv/a b.png"), "aio://app/file/srv/a%20b.png");
        assert_eq!(util::file_url("/a/é#1.png"), "aio://app/file/a/%C3%A9%231.png");
    }

    #[test]
    fn a_gif_counts_its_frames_not_its_comma_bytes() {
        // Header, 1×1 screen with a 2-colour table, then two frames whose
        // pixel data holds 0x2c bytes, then the trailer.
        let mut g = b"GIF89a\x01\x00\x01\x00\x80\x00\x00".to_vec();
        g.extend([0, 0, 0, 0x2c, 0x2c, 0x2c]);
        for _ in 0..2 {
            g.extend([0x21, 0xf9, 4, 0, 0, 0, 0, 0]);
            g.extend([0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 3, 0x2c, 0x2c, 0x2c, 0]);
        }
        g.push(0x3b);
        assert_eq!(gif_frames(&mut std::io::Cursor::new(g)), 2);
        assert_eq!(gif_frames(&mut std::io::Cursor::new(&b"GIF"[..])), 1);
    }

    /// A file that ends mid-walk counts what it held: the walk stops where
    /// the bytes stop, never past them.
    #[test]
    fn a_truncated_gif_counts_what_it_held() {
        let mut g = b"GIF89a\x01\x00\x01\x00\x80\x00\x00".to_vec();
        g.extend([0, 0, 0, 0x2c, 0x2c, 0x2c]);
        // One whole frame, then a second whose pixels are cut short.
        g.extend([0x21, 0xf9, 4, 0, 0, 0, 0, 0]);
        g.extend([0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 3, 0x2c, 0x2c, 0x2c, 0]);
        g.extend([0x21, 0xf9, 4, 0, 0, 0, 0, 0]);
        g.extend([0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 5, 0x2c]);
        assert_eq!(gif_frames(&mut std::io::Cursor::new(g)), 2, "the whole frame counts; the cut one is walked to");
        // A header with no frames at all: one picture.
        let head = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00".to_vec();
        assert_eq!(gif_frames(&mut std::io::Cursor::new(head)), 1);
    }

    /// Sub-blocks of the largest length a length byte names (255) walk the
    /// same: their pixels are skipped, not parsed, and their 0x2c bytes are
    /// no frames.
    #[test]
    fn a_gif_walks_its_largest_sub_blocks() {
        let mut g = b"GIF89a\x01\x00\x01\x00\x80\x00\x00".to_vec();
        g.extend([0, 0, 0, 0x2c, 0x2c, 0x2c]);
        g.extend([0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 0xff]);
        g.extend(std::iter::repeat_n(0x2c, 255));
        g.push(0); // the sub-block terminator
        g.push(0x3b);
        assert_eq!(gif_frames(&mut std::io::Cursor::new(g)), 1);
    }

    #[test]
    fn skipping_reads_and_forgets() {
        let mut r = std::io::Cursor::new(vec![1u8, 2, 3, 4, 5]);
        skip_bytes(&mut r, 3).unwrap();
        assert_eq!(r.position(), 3);
        skip_bytes(&mut r, 300).unwrap_err(); // the file ends: the walk stops
        assert!(skip_bytes(&mut r, 0).is_ok());
        let mut r = std::io::Cursor::new(vec![7u8; 600]);
        skip_bytes(&mut r, 600).unwrap(); // more than one buffer: it chunks
        assert_eq!(r.position(), 600);
    }

    #[test]
    fn a_format_the_window_lacks_is_decoded_once_to_a_file() {
        let _cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let p = crate::scratch::file("dot.tiff", b"");
        image::RgbImage::new(2, 3).save(&*p).unwrap();
        let src = |d: Doc| match d.body {
            Body::Image { src, width, height, .. } => {
                assert_eq!((width, height), (2, 3));
                src
            }
            other => panic!("{other:?}"),
        };
        let first = src(read(&p, Some("tiff")).unwrap());
        assert!(first.starts_with("aio://app/file/") && first.ends_with(".png"), "{first}");
        assert_eq!(src(read(&p, Some("tiff")).unwrap()), first, "the copy is reused");
        let copy = decoded(&p, "tiff").unwrap();
        std::fs::remove_file(&copy).unwrap();
        // The shared cache folder goes too, when nothing else is in it.
        _ = std::fs::remove_dir(copy.parent().unwrap());
    }

    #[test]
    fn an_uncompressed_dds_is_decoded_from_its_masks() {
        let _cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let dds = |w: u32, h: u32, px: &[u8]| -> Vec<u8> {
            let mut b = b"DDS ".to_vec();
            for n in [124u32, 0x100f, h, w, w * 3, 0, 0] {
                b.extend(n.to_le_bytes());
            }
            b.extend([0u8; 44]); // reserved
            for n in [32u32, 0x40, 0, 24, 0xff0000, 0x00ff00, 0x0000ff, 0] {
                b.extend(n.to_le_bytes());
            }
            b.extend(0x1000u32.to_le_bytes()); // caps
            b.extend([0u8; 12]); // caps 2..4
            b.extend(0u32.to_le_bytes()); // reserved 2
            b.extend(px);
            b
        };
        let p = crate::scratch::file("dot.dds", &dds(2, 1, &[0, 0, 255, 0, 255, 0]));
        let doc = read(&p, Some("dds")).unwrap();
        let Body::Image { width, height, src, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert_eq!((width, height), (2, 1));
        assert!(src.ends_with(".png"), "{src}");
        let copy = decoded(&p, "dds").unwrap();
        std::fs::remove_file(&copy).unwrap();
        _ = std::fs::remove_dir(copy.parent().unwrap());
    }

    #[test]
    fn a_png_is_shown_from_its_path_at_once() {
        // A 1×1 PNG, written by hand: no fixture file.
        const PNG: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0,
            1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 13, b'I', b'D', b'A', b'T', 8, 0x1d, 0x63, 0x60, 0x60,
            0x60, 0x00, 0x00, 0x00, 0x06, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0, 0, 0, 0, b'I',
            b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
        ];
        let p = crate::scratch::file("dot.png", PNG);
        let doc = read(&p, Some("png")).unwrap();
        match doc.body {
            Body::Image { src, width, height, .. } => {
                assert_eq!((width, height), (1, 1));
                assert!(src.starts_with("aio://app/file/"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_svg_is_sized_by_its_own_tag() {
        assert_eq!(svg_size("<?xml version=\"1.0\"?>\n<svg width=\"40\" height=\"30\">"), Some((40, 30)));
        assert_eq!(svg_size("<svg stroke-width='2' width='40px' height='30.4'>"), Some((40, 30)));
        assert_eq!(svg_size("<svg width=\"100%\" viewBox=\"0 0 24 12.2\">"), Some((24, 12)));
        assert_eq!(svg_size("<svg xmlns=\"x\">"), None);
        assert_eq!(svg_size("<p>"), None);
    }

    /// A 2 × 2 Photoshop composite, raw and PackBits, RGB and CMYK: the
    /// same pixels come out; a cut one is refused, never read past.
    #[test]
    fn a_photoshop_composite_is_decoded() {
        let psd = |channels: u16, mode: u16, compression: u16, data: &[u8]| {
            let mut b = b"8BPS\x00\x01\0\0\0\0\0\0".to_vec();
            b.extend(channels.to_be_bytes());
            b.extend(2u32.to_be_bytes());
            b.extend(2u32.to_be_bytes());
            b.extend(8u16.to_be_bytes());
            b.extend(mode.to_be_bytes());
            b.extend([0u8; 12]); // three empty sections
            b.extend(compression.to_be_bytes());
            b.extend(data);
            b
        };
        let px = |img: &image::DynamicImage, x, y| img.to_rgba8().get_pixel(x, y).0;
        let raw = psd(3, 3, 0, &[255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 0]);
        let img = psd_image(&raw).unwrap();
        assert_eq!(
            (px(&img, 0, 0), px(&img, 1, 0), px(&img, 0, 1)),
            ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255])
        );
        // The same, packed: each row's length, then the rows — two bytes
        // as they are (`1, a, b`) or one byte twice (`0xff, a`).
        let mut packed = [3u16, 2, 3, 2, 2, 3].iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<u8>>();
        packed.extend([1, 255, 0, 0xff, 0, 1, 0, 255, 0xff, 0, 0xff, 0, 1, 255, 0]);
        assert_eq!(psd_image(&psd(3, 3, 1, &packed)).unwrap(), img);
        // CMYK: no ink is white, full black is black.
        let cmyk = psd(4, 4, 0, &[255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 255, 255]);
        let img = psd_image(&cmyk).unwrap();
        assert_eq!((px(&img, 0, 0), px(&img, 1, 0)), ([255, 255, 255, 255], [0, 0, 0, 255]));
        assert!(psd_image(&raw[..raw.len() - 1]).is_err());
        assert!(psd_image(&psd(3, 9, 0, &[])).unwrap_err().contains("colour mode"));
    }

    #[test]
    fn an_apple_icon_gives_its_largest_png() {
        let png = |w: u32| {
            let mut p = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
            p.extend(w.to_be_bytes());
            p.extend(w.to_be_bytes());
            p
        };
        let entry = |kind: &[u8; 4], body: &[u8]| [&kind[..], &(body.len() as u32 + 8).to_be_bytes(), body].concat();
        let body = [entry(b"is32", &[1, 2, 3]), entry(b"ic07", &png(128)), entry(b"ic10", &png(1024))].concat();
        let file = [&b"icns"[..], &(body.len() as u32 + 8).to_be_bytes(), &body].concat();
        let icons = icns(&file);
        assert_eq!(icons.iter().map(|(w, h, _)| (*w, *h)).collect::<Vec<_>>(), [(128, 128), (1024, 1024)]);
        for end in 0..file.len() {
            icns(&file[..end]);
        }
        assert!(icns(b"icns\0\0\0\x10\0\0\0\0\0\0\0\0").is_empty(), "a zero length ends the walk");
    }

    #[test]
    fn animations_count_their_frames() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(b"\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\0\0\0\0");
        assert_eq!(apng_frames(&png), 1);
        assert_eq!(png_kind(&png), Some(("colour", "8-bit RGBA".into())));
        png.extend(b"\0\0\0\x08acTL\0\0\0\x03\0\0\0\0\0\0\0\0");
        assert_eq!(apng_frames(&png), 3);
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0".to_vec();
        webp.extend([0u8; 10]);
        for _ in 0..2 {
            webp.extend(b"ANMF\x03\0\0\0abc\0"); // an odd length is padded
        }
        assert_eq!(webp_frames(&mut std::io::Cursor::new(webp)), 2);
        assert_eq!(webp_frames(&mut std::io::Cursor::new(b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0".to_vec())), 1);
    }

    /// A camera's block: the camera, the exposure, the place — and a
    /// picture kept on its side. A cut or lying block gives fewer facts.
    #[test]
    fn a_photo_says_what_its_camera_wrote() {
        // TIFF (big-endian): IFD0 with Model, Orientation 6, an Exif IFD
        // and a GPS IFD; values past the directories.
        let mut t = b"MM\0\x2a\0\0\0\x08".to_vec();
        let entry = |tag: u16, kind: u16, count: u32, value: [u8; 4]| {
            [&tag.to_be_bytes()[..], &kind.to_be_bytes(), &count.to_be_bytes(), &value].concat()
        };
        t.extend(4u16.to_be_bytes());
        t.extend(entry(0x0110, 2, 5, 200u32.to_be_bytes())); // "X100" at 200
        t.extend(entry(0x0112, 3, 1, [0, 6, 0, 0]));
        t.extend(entry(0x8769, 4, 1, 100u32.to_be_bytes()));
        t.extend(entry(0x8825, 4, 1, 130u32.to_be_bytes()));
        t.resize(100, 0);
        t.extend(1u16.to_be_bytes());
        t.extend(entry(0x829a, 5, 1, 210u32.to_be_bytes())); // 1/250 at 210
        t.resize(130, 0);
        t.extend(4u16.to_be_bytes());
        t.extend(entry(1, 2, 2, *b"S\0\0\0"));
        t.extend(entry(2, 5, 3, 220u32.to_be_bytes()));
        t.extend(entry(3, 2, 2, *b"E\0\0\0"));
        t.extend(entry(4, 5, 3, 244u32.to_be_bytes()));
        t.resize(200, 0);
        t.extend(b"X100\0");
        t.resize(210, 0);
        for n in [1u32, 250] {
            t.extend(n.to_be_bytes());
        }
        t.resize(220, 0);
        for n in [33u32, 1, 30, 1, 0, 1, 151, 1, 15, 1, 0, 1] {
            t.extend(n.to_be_bytes());
        }
        let mut jpeg = b"\xff\xd8\xff\xe1".to_vec();
        jpeg.extend((t.len() as u16 + 8).to_be_bytes());
        jpeg.extend(b"Exif\0\0");
        jpeg.extend(&t);
        let (facts, turned) = exif(&jpeg);
        let get = |k: &str| facts.iter().find(|f| f.0 == k).map(|f| f.1.as_str());
        assert!(turned);
        assert_eq!(get("camera"), Some("X100"));
        assert_eq!(get("exposure"), Some("1/250 s"));
        assert_eq!(get("position"), Some("-33.50000, 151.25000"));
        // Cut anywhere, or with no Exif at all: no panic.
        for end in 0..jpeg.len() {
            exif(&jpeg[..end]);
        }
        assert_eq!(exif(b"\xff\xd8\xff\xdb\0\x04\0\0"), (Vec::new(), false));
    }

    #[test]
    fn a_gzipped_svg_is_unzipped_for_the_window() {
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"30\"/>";
        let mut gz = Vec::new();
        {
            use std::io::Write as _;
            let mut w = flate2::write::GzEncoder::new(&mut gz, flate2::Compression::fast());
            w.write_all(svg).unwrap();
            w.finish().unwrap();
        }
        let p = crate::scratch::file("a.svgz", &gz);
        let doc = read(&p, Some("svg")).unwrap();
        match doc.body {
            Body::Image { src, width, height, .. } => {
                assert!(src.starts_with("data:image/svg+xml;base64,"), "{src}");
                assert_eq!((width, height), (40, 30));
            }
            other => panic!("{other:?}"),
        }
    }
}
