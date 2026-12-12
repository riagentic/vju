//! Camera RAW files: the largest JPEG preview the camera kept inside
//! is shown, upright, with what the camera wrote of the shot (Exif). The
//! sensor data itself is not developed here.

use crate::img_pic::*;

/// One JPEG found inside a file: where it is, and its size.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Jpeg {
    pub start: usize,
    pub end: usize,
    pub w: usize,
    pub h: usize,
}

/// Every whole, drawable JPEG inside `b`: found by its start mark, walked
/// segment by segment to its end mark. A lossless JPEG (a sensor's own
/// data) is passed over; a JPEG's own thumbnail is part of it, not
/// another one.
pub fn jpegs(b: &[u8]) -> Vec<Jpeg> {
    let mut out = Vec::new();
    let mut i = 0;
    while out.len() < 64
        && let Some(found) = b.get(i + 1..).and_then(|rest| {
            // Its start mark — whose first byte some cameras blank out in
            // a preview — then a segment a JPEG may open with.
            rest.windows(3)
                .position(|w| w[0] == 0xd8 && w[1] == 0xff && matches!(w[2], 0xc0 | 0xc4 | 0xdb | 0xe0..=0xef | 0xfe))
        })
    {
        let start = i + found;
        match jpeg_at(b, start) {
            Some(j) => {
                i = j.end;
                if j.w > 0 {
                    out.push(j);
                }
            }
            None => i = start + 1,
        }
    }
    out
}

/// The JPEG that starts at `start`, if its segments lead to an end mark.
/// A width of 0 marks one that is whole but not drawable (lossless).
fn jpeg_at(b: &[u8], start: usize) -> Option<Jpeg> {
    let (mut p, mut w, mut h, mut drawable) = (start + 2, 0, 0, false);
    // A JPEG has a few dozen segments; a thousand bounds a file that lies.
    for _ in 0..1000 {
        if *b.get(p)? != 0xff {
            return None;
        }
        let marker = *b.get(p + 1)?;
        match marker {
            0xd9 => return (h > 0).then_some(Jpeg { start, end: p + 2, w: if drawable { w } else { 0 }, h }),
            0xff => p += 1,
            0x01 | 0xd0..=0xd7 => p += 2,
            0x00 | 0xd8 => return None,
            _ => {
                let len = be16(b, p + 2).ok()?;
                if len < 2 {
                    return None;
                }
                if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
                    (h, w) = (be16(b, p + 5).ok()?, be16(b, p + 7).ok()?);
                    drawable = matches!(marker, 0xc0..=0xc2);
                }
                p += 2 + len;
                if marker == 0xda {
                    // The coded picture: to the next mark that is not a
                    // stuffed zero or a restart.
                    loop {
                        p += b.get(p..)?.iter().position(|c| *c == 0xff)?;
                        match *b.get(p + 1)? {
                            0x00 | 0xd0..=0xd7 => p += 2,
                            0xff => p += 1,
                            _ => break,
                        }
                    }
                }
            }
        }
    }
    None
}

/// The TIFF block a RAW file keeps its Exif in, and whether it is the
/// Exif directory alone: the file itself for the TIFF-based ones, a
/// block inside for Minolta and Canon CR3.
fn tiff_of(b: &[u8]) -> Option<(&[u8], bool)> {
    let find = |name: &[u8]| b[..b.len().min(1 << 20)].windows(name.len()).position(|w| w == name);
    if b.starts_with(b"II") || b.starts_with(b"MM") {
        return Some((b, false));
    }
    if b.starts_with(b"\0MRM") {
        // Minolta: blocks of (name, length); `TTW` is the TIFF one.
        return find(b"\0TTW").and_then(|at| b.get(at + 8..)).map(|t| (t, false));
    }
    if b.get(4..12) == Some(b"ftypcrx ") {
        // Canon CR3: `CMT1` is the camera's directory, `CMT2` the shot's.
        return find(b"CMT1").and_then(|at| b.get(at + 4..)).map(|t| (t, false));
    }
    None
}

/// Canon CR3's second block: the shot's own directory (exposure, lens).
fn cr3_shot(b: &[u8]) -> Option<&[u8]> {
    if b.get(4..12) != Some(b"ftypcrx ") {
        return None;
    }
    let at = b[..b.len().min(1 << 20)].windows(4).position(|w| w == b"CMT2")?;
    b.get(at + 4..)
}

/// Turn decoded pixels the way an Exif orientation (2 to 8) says.
fn turned(img: image::DynamicImage, orientation: u16) -> image::DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// A RAW file of any maker: its Exif facts, and its largest embedded
/// JPEG, turned upright when the JPEG does not say how it is held.
pub fn raw(b: &[u8]) -> Res {
    let (mut facts, mut turn) = (Vec::new(), 1);
    if let Some((tiff, _)) = tiff_of(b) {
        (facts, turn) = crate::img::exif_tiff(tiff, false);
    }
    if let Some(shot) = cr3_shot(b) {
        facts.extend(crate::img::exif_tiff(shot, true).0);
    }
    let (sigma, plain) = if b.starts_with(b"FOVb") { x3f(b) } else { (Vec::new(), thumbnail(b)) };
    facts.extend(sigma);
    let found = jpegs(b);
    let Some(best) = found.iter().max_by_key(|j| j.w * j.h).copied() else {
        let mut pic = match plain {
            // Held on its side: turned as the file says.
            Some(Pic { shown: Shown::Rgba { w, h, px }, notes, .. }) if turn > 1 => {
                let img = image::RgbaImage::from_raw(w, h, px).ok_or_else(cut)?;
                let img = turned(image::DynamicImage::ImageRgba8(img), turn).to_rgba8();
                let mut pic = Pic::rgba(img.width() as usize, img.height() as usize, img.into_raw());
                pic.notes = notes;
                pic
            }
            Some(pic) => pic,
            None => Pic::none("it holds no preview this reader finds, and its sensor data is not developed here"),
        };
        pic.facts.extend(facts);
        return Ok(pic);
    };
    // A preview whose first byte the camera blanked is a JPEG again.
    let mut jpeg = b[best.start..best.end].to_vec();
    jpeg[0] = 0xff;
    let jpeg = &jpeg[..];
    // A camera with no TIFF block of its own (Fuji, Sigma) wrote its
    // facts into the preview.
    let (own, own_turn) = crate::img::jpeg_exif(&jpeg[..jpeg.len().min(1 << 18)]);
    if facts.is_empty() {
        facts = own;
        turn = own_turn;
    }
    let (mut w, mut h, mut bytes) = (best.w, best.h, jpeg.to_vec());
    let mut notes = vec![format!(
        "its embedded preview is shown ({w} × {h} JPEG, the largest of {}); the sensor data itself is not developed",
        found.len()
    )];
    // The window turns a JPEG that says how it is held; one that does
    // not is turned here, by the RAW file's own word.
    if own_turn == 1 && turn > 1 {
        if (w * h) as u64 > PIXEL_CAP {
            notes.push("the preview is too large to turn upright: it is shown as stored".into());
        } else if let Ok(img) = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg) {
            let img = turned(img, turn).to_rgb8();
            let mut out = Vec::new();
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
            if img.write_with_encoder(enc).is_ok() {
                (w, h, bytes) = (img.width() as usize, img.height() as usize, out);
            }
        }
    } else if own_turn > 4 {
        (w, h) = (h, w);
    }
    let mut pic = Pic::file(w as u32, h as u32, "jpg", "image/jpeg", bytes);
    pic.facts = facts;
    pic.notes = notes;
    Ok(pic)
}

/// The largest plain picture a TIFF-based RAW keeps beside its sensor
/// data: a directory (the first, or one of its sub-directories) of
/// uncompressed RGB, 8 or 16 bits, in strips. The sensor's own data is
/// a colour filter array, never RGB.
fn thumbnail(b: &[u8]) -> Option<Pic> {
    let little = b.starts_with(b"II");
    if !little && !b.starts_with(b"MM") {
        return None;
    }
    let first = u32e(b, 4, little).ok()?;
    // A tag's values in the directory at `dir`: 16- or 32-bit numbers.
    let values = |dir: usize, want: usize| -> Vec<usize> {
        let n = u16e(b, dir, little).unwrap_or(0).min(256);
        let Some(e) = (0..n).map(|i| dir + 2 + i * 12).find(|e| u16e(b, *e, little).ok() == Some(want)) else {
            return Vec::new();
        };
        let (kind, count) = (u16e(b, e + 2, little).unwrap_or(0), u32e(b, e + 4, little).unwrap_or(0).min(65536));
        let wide = if kind == 3 { 2 } else { 4 };
        let at = if wide * count <= 4 { e + 8 } else { u32e(b, e + 8, little).unwrap_or(usize::MAX) };
        (0..count)
            .map_while(|i| {
                if kind == 3 {
                    u16e(b, at.checked_add(i * 2)?, little).ok()
                } else {
                    u32e(b, at.checked_add(i * 4)?, little).ok()
                }
            })
            .collect()
    };
    let one = |dir: usize, want: usize| values(dir, want).first().copied();
    let mut dirs = vec![first];
    dirs.extend(values(first, 0x14a).into_iter().take(16));
    let mut best: Option<(usize, usize, usize, usize)> = None;
    for dir in dirs {
        let (Some(w), Some(h)) = (one(dir, 0x100), one(dir, 0x101)) else { continue };
        let bits = one(dir, 0x102).unwrap_or(0);
        let plain = one(dir, 0x106) == Some(2)
            && matches!(bits, 8 | 16)
            && one(dir, 0x103).unwrap_or(1) == 1
            && one(dir, 0x115) == Some(3)
            && one(dir, 0x11c).unwrap_or(1) == 1;
        if plain && dims(w, h).is_ok() && best.is_none_or(|(_, bw, bh, _)| w * h > bw * bh) {
            best = Some((dir, w, h, bits));
        }
    }
    let (dir, w, h, bits) = best?;
    // The strips, end to end, are the rows.
    let bytes = bits / 8;
    let mut samples = Vec::with_capacity(w * h * 3);
    for (at, len) in values(dir, 0x111).into_iter().zip(values(dir, 0x117)) {
        let strip = b.get(at..at.checked_add(len)?)?;
        samples.extend(strip.chunks_exact(bytes).take(w * h * 3 - samples.len()).map(|s| match (bytes, little) {
            (1, _) => s[0] as u16,
            (_, true) => u16::from_le_bytes([s[0], s[1]]),
            _ => u16::from_be_bytes([s[0], s[1]]),
        }));
    }
    // 16-bit thumbnails (Kodak) are the sensor's linear light: shown
    // against their own brightest sample, with a display gamma.
    let top = samples.iter().copied().max().unwrap_or(1).max(1) as f32;
    let mut px = canvas(w, h);
    for (k, v) in samples.iter().enumerate() {
        px[k / 3 * 4 + k % 3] = if bytes == 1 { *v as u8 } else { unit((*v as f32 / top).powf(1.0 / 2.2)) };
    }
    let mut pic = Pic::rgba(w, h, px).note(format!(
        "its thumbnail is shown ({w} × {h}): it holds no JPEG preview, and the sensor data itself is not developed"
    ));
    if bytes == 2 {
        pic = pic.note("the thumbnail is 16-bit linear light: brightened to its own white, with a display gamma");
    }
    Some(pic)
}

/// A Sigma X3F's facts and plain preview: its directory (found from the
/// file's last four bytes) lists a property list of UTF-16 names and
/// values, and pictures, one of them uncompressed RGB.
fn x3f(b: &[u8]) -> (Vec<(&'static str, String)>, Option<Pic>) {
    let (mut facts, mut pic) = (Vec::new(), None);
    let Some(dir) = b.len().checked_sub(4).and_then(|at| le32(b, at).ok()) else { return (facts, pic) };
    if b.get(dir..dir + 4) != Some(b"SECd") {
        return (facts, pic);
    }
    for i in 0..le32(b, dir + 8).unwrap_or(0).min(64) {
        let Ok(at) = le32(b, dir + 12 + i * 12) else { break };
        match b.get(at..at + 4) {
            Some(b"SECp") => {
                // Pairs of offsets (in characters) into the text that follows.
                let n = le32(b, at + 8).unwrap_or(0).min(256);
                let chars = at + 24 + n * 8;
                let word = |off: usize| -> String {
                    let units = (0..128).map_while(|k| le16(b, chars + (off + k) * 2).ok().filter(|u| *u != 0));
                    char::decode_utf16(units.map(|u| u as u16)).filter_map(Result::ok).collect()
                };
                for k in 0..n {
                    let (Ok(name), Ok(value)) = (le32(b, at + 24 + k * 8), le32(b, at + 28 + k * 8)) else { break };
                    let value = word(value);
                    let fact = match word(name).as_str() {
                        "CAMMANUF" => ("camera make", value),
                        "CAMMODEL" => ("camera", value),
                        "ISO" => ("ISO", value),
                        "FLENGTH" => ("focal length", format!("{value} mm")),
                        "APERTURE" => match value.parse::<f64>() {
                            Ok(f) if f > 0.0 => ("aperture", format!("f/{f:.1}")),
                            _ => continue,
                        },
                        // Microseconds, in the first cameras' files.
                        "EXPTIME" => match value.parse::<f64>() {
                            Ok(us) if us > 0.0 && us < 1e6 => ("exposure", format!("1/{:.0} s", 1e6 / us)),
                            Ok(us) if us > 0.0 => ("exposure", format!("{} s", us / 1e6)),
                            _ => continue,
                        },
                        "SHUTTER" => match value.parse::<f64>() {
                            Ok(s) if s > 0.0 && s < 1.0 => ("exposure", format!("1/{:.0} s", 1.0 / s)),
                            _ => ("exposure", format!("{value} s")),
                        },
                        _ => continue,
                    };
                    facts.push(fact);
                }
            }
            // A picture section: type 2 is a preview, format 3 plain RGB.
            Some(b"SECi") if le32(b, at + 8) == Ok(2) && le32(b, at + 12) == Ok(3) => {
                let (Ok(w), Ok(h), Ok(row)) = (le32(b, at + 16), le32(b, at + 20), le32(b, at + 24)) else { continue };
                let Ok((w, h)) = dims(w, h) else { continue };
                // The largest of its previews.
                if matches!(&pic, Some(Pic { shown: Shown::Rgba { w: pw, h: ph, .. }, .. }) if (*pw * *ph) as usize >= w * h)
                {
                    continue;
                }
                let row = row.max(w * 3);
                let mut px = canvas(w, h);
                for (k, out) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let from = at + 28 + (k / w) * row + (k % w) * 3;
                    (0..3).for_each(|c| out[c] = px8(b, from + c));
                }
                pic = Some(
                    Pic::rgba(w, h, px)
                        .note(format!("its preview is shown ({w} × {h}); the sensor data itself is not developed")),
                );
            }
            _ => {}
        }
    }
    (facts, pic)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tiny real JPEG of `w` × `h`, one colour.
    pub fn jpeg(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
        let mut out = Vec::new();
        img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)).unwrap();
        out
    }

    /// A little-endian TIFF block: a directory of (tag, type, count, value).
    pub fn tiff(entries: &[(u16, u16, u32, u32)]) -> Vec<u8> {
        let mut t = b"II*\0\x08\0\0\0".to_vec();
        t.extend((entries.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in entries {
            t.extend(tag.to_le_bytes());
            t.extend(kind.to_le_bytes());
            t.extend(count.to_le_bytes());
            t.extend(value.to_le_bytes());
        }
        t.extend([0u8; 4]);
        t
    }

    #[test]
    fn embedded_jpegs_are_found_whole() {
        let (small, big) = (jpeg(8, 8, [9, 9, 9]), jpeg(40, 24, [200, 0, 0]));
        let mut b = b"junk \xff\xd8\xff\xe0 junk".to_vec();
        let at = b.len();
        b.extend(&small);
        b.extend(b"between");
        b.extend(&big);
        b.extend(b"\xff\xd8\xff\xe0\0\x04ab cut short");
        let found = jpegs(&b);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0], Jpeg { start: at, end: at + small.len(), w: 8, h: 8 });
        assert_eq!((found[1].w, found[1].h, found[1].end - found[1].start), (40, 24, big.len()));
        // A lossless JPEG (the sensor's data) is no preview.
        let mut lossless = small.clone();
        let sof = lossless.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        lossless[sof + 1] = 0xc3;
        assert!(jpegs(&lossless).is_empty());
        for end in 0..b.len() {
            jpegs(&b[..end]);
        }
    }

    #[test]
    fn a_raw_file_shows_its_largest_preview_upright() {
        // A TIFF-based RAW: the camera's model, held on its side (6),
        // then a thumbnail and a preview.
        let mut b = tiff(&[(0x0110, 2, 4, 0x00303044), (0x0112, 3, 1, 6)]);
        b.extend(jpeg(8, 8, [0, 0, 0]));
        b.extend(jpeg(32, 16, [0, 0, 250]));
        let pic = raw(&b).unwrap();
        assert_eq!(pic.get("camera"), Some("D00"));
        let Shown::File { w, h, bytes, ext, .. } = &pic.shown else { panic!("{:?}", pic.shown) };
        assert_eq!((*w, *h, *ext), (16, 32, "jpg"), "turned a quarter");
        let img = image::load_from_memory(bytes).unwrap().to_rgb8();
        assert_eq!(img.dimensions(), (16, 32));
        let px = img.get_pixel(3, 20).0;
        assert!(px[2] > 240 && px[0] < 12, "{px:?}");
        assert!(pic.notes[0].contains("32 × 16 JPEG, the largest of 2"), "{:?}", pic.notes);
        // Upright already: the preview is kept byte for byte.
        let mut b = tiff(&[(0x0112, 3, 1, 1)]);
        let preview = jpeg(32, 16, [0, 250, 0]);
        b.extend(&preview);
        let pic = raw(&b).unwrap();
        assert_eq!(pic.shown, Shown::File { w: 32, h: 16, ext: "jpg", mime: "image/jpeg", bytes: preview });
        // No preview at all: said, with the facts.
        let pic = raw(&tiff(&[(0x0110, 2, 4, 0x00303044)])).unwrap();
        assert!(matches!(&pic.shown, Shown::None(why) if why.contains("no preview")));
        assert_eq!(pic.get("camera"), Some("D00"));
        for end in 0..b.len().min(400) {
            _ = raw(&b[..end]);
        }
    }

    #[test]
    fn a_raw_file_with_no_jpeg_shows_its_plain_thumbnail() {
        // A directory of 2 × 1 RGB in one strip at 200, held upright.
        let mut b = tiff(&[
            (0x100, 3, 1, 2),
            (0x101, 3, 1, 1),
            (0x102, 3, 1, 8),
            (0x103, 3, 1, 1),
            (0x106, 3, 1, 2),
            (0x111, 4, 1, 200),
            (0x115, 3, 1, 3),
            (0x117, 4, 1, 6),
        ]);
        b.resize(200, 0);
        b.extend([255, 0, 0, 0, 0, 255]);
        let pic = raw(&b).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [[255, 0, 0, 255], [0, 0, 255, 255]]);
        assert!(pic.notes[0].contains("thumbnail"), "{:?}", pic.notes);
        // The sensor's own data (a colour filter array) is no thumbnail.
        b[10 + 4 * 12 + 8] = 0x23;
        b[10 + 4 * 12 + 9] = 0x80;
        assert!(matches!(raw(&b).unwrap().shown, Shown::None(_)));
        for end in 0..b.len() {
            _ = raw(&b[..end]);
        }
    }

    #[test]
    fn a_sigma_file_lists_its_properties_and_preview() {
        let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let mut b = b"FOVb\0\0\x02\0".to_vec();
        b.resize(40, 0);
        // A property list: CAMMODEL = SD9.
        let prop = b.len() as u32;
        b.extend(b"SECp\0\0\x02\0");
        for n in [1u32, 0, 0, 13, 0, 9] {
            b.extend(n.to_le_bytes());
        }
        b.extend(utf16("CAMMODEL\0SD9\0"));
        // A preview of 1 × 2 plain RGB.
        let image = b.len() as u32;
        b.extend(b"SECi\0\0\x02\0");
        for n in [2u32, 3, 1, 2, 3] {
            b.extend(n.to_le_bytes());
        }
        b.extend([0, 255, 0, 0, 0, 255]);
        let dir = b.len() as u32;
        b.extend(b"SECd\0\0\x02\0");
        b.extend(2u32.to_le_bytes());
        for (at, kind) in [(prop, b"PROP"), (image, b"IMA2")] {
            b.extend(at.to_le_bytes());
            b.extend(0u32.to_le_bytes());
            b.extend(kind);
        }
        b.extend(dir.to_le_bytes());
        let pic = raw(&b).unwrap();
        assert_eq!(pic.get("camera"), Some("SD9"));
        assert_eq!([pic.px(0, 0), pic.px(0, 1)], [[0, 255, 0, 255], [0, 0, 255, 255]]);
        for end in 0..b.len() {
            _ = raw(&b[..end]);
        }
    }

    #[test]
    fn a_quarter_turn_is_the_right_way_round() {
        // Orientation 6: the stored top row is the picture's right side.
        let mut img = image::RgbImage::new(2, 1);
        img.put_pixel(0, 0, image::Rgb([255, 0, 0]));
        let out = turned(image::DynamicImage::ImageRgb8(img), 6).to_rgb8();
        assert_eq!(out.dimensions(), (1, 2));
        assert_eq!(out.get_pixel(0, 0).0, [255, 0, 0]);
    }
}
