//! Pictures: the window shows the common ones itself (from the file's
//! path, through `aio://app/file/…`); the rest are decoded to PNG here.

use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::path::Path;

/// Formats the shared window serves directly (`file/…`): no copy is made.
const DIRECT: &[&str] = &["png", "jpeg", "gif", "webp", "bmp", "ico", "svg", "avif"];

/// Read an image: dimensions always, a displayable source when one exists.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let mut doc = fmt.doc(path).meta("size", util::size(doc_size(path)));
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
                match decoded(path) {
                    Ok(png) => {
                        let src = aio_local(&png);
                        return Ok(doc
                            .summary(format!("{} · {w} × {h} · decoded", fmt.label()))
                            .note("decoded to PNG for the window")
                            .body(Body::Image { src, width: w, height: h, frames: frames(path, &id) }));
                    }
                    Err(e) => {
                        return Ok(doc.body(Body::Unsupported { why: format!("cannot decode {}: {e}", fmt.label()) }));
                    }
                }
            }
            Err(e) => doc = doc.note(format!("cannot read its pixels: {e}")),
        },
        Err(e) => doc = doc.note(format!("not an image this reader decodes: {e}")),
    }
    // SVG: text, and the window renders it, but there is no pixel size.
    if id == "svg" {
        let src = aio_local(path);
        let (w, h) = svg_size(path).unwrap_or((0, 0));
        return Ok(doc.summary(fmt.label().to_string()).body(Body::Image { src, width: w, height: h, frames: 1 }));
    }
    Ok(doc.body(Body::Unsupported {
        why: format!("{}: no preview is available (the format is not decodable here)", fmt.label()),
    }))
}

/// The URL the aio window serves this file at (its own origin only).
fn aio_local(path: &Path) -> String {
    util::file_url(&path.to_string_lossy())
}

/// A PNG copy of `path` the window can show, made once per version of the
/// file: kept in the system's temp folder, named by the file's path, size
/// and time, so opening it again costs no decode.
fn decoded(path: &Path) -> Result<std::path::PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let md = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (std::path::absolute(path).map_err(|e| e.to_string())?, md.len(), md.modified().ok()).hash(&mut h);
    let dir = std::env::temp_dir().join("view-img");
    let out = dir.join(format!("{:016x}.png", h.finish()));
    if !out.is_file() {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // Written aside, then renamed: a half-written copy is never shown.
        let part = out.with_extension(format!("{}.part", std::process::id()));
        std::fs::write(&part, decode_png(path)?).map_err(|e| e.to_string())?;
        std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

fn decode_png(path: &Path) -> Result<Vec<u8>, String> {
    let img = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    // A very large picture is shown smaller: the view scales it anyway, and
    // a 100 MP PNG as a data URL would weigh more than the file.
    let img = if img.width() > 4096 || img.height() > 4096 { img.thumbnail(4096, 4096) } else { img };
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// How many frames a GIF has, else 1.
fn frames(path: &Path, id: &str) -> u32 {
    if id != "gif" {
        return 1;
    }
    std::fs::read(path).map(|b| gif_frames(&b)).unwrap_or(1)
}

/// A GIF's image descriptors, counted by walking its blocks (a `0x2c` byte
/// inside pixel data is no frame).
fn gif_frames(b: &[u8]) -> u32 {
    // Skips data sub-blocks (a length byte, then that many bytes) to the
    // 0 that ends them; the index after it.
    let skip_blocks = |mut at: usize| {
        while let Some(&n) = b.get(at) {
            at += 1 + n as usize;
            if n == 0 {
                return Some(at);
            }
        }
        None
    };
    let table = |flags: u8| if flags & 0x80 != 0 { 3usize << ((flags & 7) + 1) } else { 0 };
    let Some(&flags) = b.get(10) else { return 1 };
    let mut at = 13 + table(flags);
    let mut n = 0;
    while let Some(&tag) = b.get(at) {
        let next = match tag {
            0x2c => {
                n += 1;
                let Some(&local) = b.get(at + 9) else { break };
                skip_blocks(at + 10 + table(local) + 1)
            }
            0x21 => skip_blocks(at + 2),
            _ => None,
        };
        match next {
            Some(a) => at = a,
            None => break,
        }
    }
    n.max(1)
}

/// An SVG's width and height from its opening tag, when they are numbers.
fn svg_size(path: &Path) -> Option<(u32, u32)> {
    let head = crate::detect::read_head(path, 4096).ok()?;
    let text = String::from_utf8_lossy(&head);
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

fn doc_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(gif_frames(&g), 2);
        assert_eq!(gif_frames(b"GIF"), 1);
    }

    #[test]
    fn a_format_the_window_lacks_is_decoded_once_to_a_file() {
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
}
