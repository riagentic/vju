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
        let summary = if gzipped { format!("{} · SVGZ", fmt.label()) } else { fmt.label().to_string() };
        let doc = doc.summary(summary);
        let doc = if gzipped { doc.note("unzipped for the window") } else { doc };
        return Ok(doc.body(Body::Image { src, width: w, height: h, frames: 1 }));
    }
    // `image` 0.25 ships a DDS decoder but turns its loader off; call the
    // decoder directly. A DDS neither it nor the header can read still
    // says what it is, and shows its bytes under that.
    if id == "dds"
        && let Some((w, h)) = dims_of(path, &id)
    {
        doc = doc.meta("dimensions", format!("{w} × {h}"));
        if (w as u64) * (h as u64) > PIXEL_CAP {
            return Ok(doc.body(Body::unsupported(past_cap(w, h, fmt.label()))));
        }
        return Ok(match decoded(path) {
            Ok(png) => doc
                .summary(format!("{} · {w} × {h} · decoded", fmt.label()))
                .note("decoded to PNG for the window")
                .body(Body::Image { src: aio_local(&png), width: w, height: h, frames: 1 }),
            Err(e) => doc.note(format!("cannot read its pixels: {e}")).body(Body::unsupported(format!(
                "{}: no preview is available ({e})",
                fmt.label()
            ))),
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
                    let src = aio_local(path);
                    return Ok(doc.summary(format!("{} · {w} × {h}", fmt.label())).body(Body::Image {
                        src,
                        width: w,
                        height: h,
                        frames: frames(path, &id),
                    }));
                }
                if (w as u64) * (h as u64) > PIXEL_CAP {
                    return Ok(doc.body(Body::unsupported(past_cap(w, h, fmt.label()))));
                }
                match decoded(path) {
                    Ok(png) => {
                        let src = aio_local(&png);
                        return Ok(doc
                            .summary(format!("{} · {w} × {h} · decoded", fmt.label()))
                            .note("decoded to PNG for the window")
                            .body(Body::Image { src, width: w, height: h, frames: frames(path, &id) }));
                    }
                    Err(e) => {
                        return Ok(doc.body(Body::unsupported(format!("cannot decode {}: {e}", fmt.label()))));
                    }
                }
            }
            Err(e) => doc = doc.note(format!("cannot read its pixels: {e}")),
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
fn decoded(path: &Path) -> Result<std::path::PathBuf, String> {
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
        let png = decode_png(path)?;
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
    let at = |at: usize| -> u32 { b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).unwrap_or(0) };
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

fn decode_png(path: &Path) -> Result<Vec<u8>, String> {
    let dds = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds"));
    let img = if dds {
        dds_image(path)?
    } else {
        image::ImageReader::open(path)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .decode()
            .map_err(|e| e.to_string())?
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

/// How many frames a GIF has, else 1. The file streams past: a giant
/// animation costs no more memory than its largest block.
fn frames(path: &Path, id: &str) -> u32 {
    if id != "gif" {
        return 1;
    }
    let Ok(f) = std::fs::File::open(path) else { return 1 };
    gif_frames(&mut std::io::BufReader::new(f))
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
                skip_bytes(r, table(desc[8])).is_err()
                    || skip_bytes(r, 1).is_err()
                    || skip_blocks(r).is_err()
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

/// An SVG's width and height from its opening tag, when they are numbers.
fn svg_size(text: &str) -> Option<(u32, u32)> {
    let tag = text.get(..text.find('>')?)?;
    let attr = |name: &str| -> Option<u32> {
        let at = tag.find(name)?;
        let rest = &tag[at..];
        let start = rest.find('"')? + 1;
        let end = rest[start..].find('"')? + start;
        rest[start..end].trim().trim_end_matches("px").parse().ok()
    };
    Some((attr("width=")?, attr("height=")?))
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
        g.extend(std::iter::repeat(0x2c).take(255));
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
        let copy = decoded(&p).unwrap();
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
        let copy = decoded(&p).unwrap();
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
