//! DICOM: what the picture is and how it was made, and the picture
//! itself. What names a patient, a study, a physician or a place — and
//! every date and free-text description — is never read out of the
//! file: only the elements listed here are.

use crate::plot::{self, num, rd};
use crate::schema::{Body, Doc};
use crate::sci::Src;

const ROOT: &str = "1.2.840.10008.1.2";
const SYNTAX: [(&str, &str); 13] = [
    ("", "Implicit VR Little Endian"),
    (".1", "Explicit VR Little Endian"),
    (".1.99", "Deflated Explicit VR Little Endian"),
    (".2", "Explicit VR Big Endian"),
    (".4.50", "JPEG Baseline"),
    (".4.51", "JPEG Extended"),
    (".4.57", "JPEG Lossless"),
    (".4.70", "JPEG Lossless (first-order prediction)"),
    (".4.80", "JPEG-LS Lossless"),
    (".4.81", "JPEG-LS Near-lossless"),
    (".4.90", "JPEG 2000 Lossless"),
    (".4.91", "JPEG 2000"),
    (".5", "RLE Lossless"),
];

/// What a storage class holds, by the end of its UID under
/// `1.2.840.10008.5.1.4.1.1.`.
const CLASSES: [(&str, &str); 16] = [
    ("1", "Computed radiography"),
    ("1.1", "Digital X-ray"),
    ("1.2", "Digital mammography"),
    ("2", "CT image"),
    ("2.1", "Enhanced CT image"),
    ("4", "MR image"),
    ("4.1", "Enhanced MR image"),
    ("6.1", "Ultrasound image"),
    ("3.1", "Ultrasound multi-frame image"),
    ("7", "Secondary capture"),
    ("12.1", "X-ray angiography"),
    ("20", "Nuclear medicine image"),
    ("128", "PET image"),
    ("481.1", "Radiotherapy image"),
    ("77.1.4", "Visible light photograph"),
    ("88.11", "Structured report"),
];

const UNDEFINED: u32 = 0xffff_ffff;
/// The most elements one file is walked for.
const ELEMENT_CAP: usize = 200_000;
/// The longest side a picture is sampled at.
const SIDE: usize = 2048;
/// The most compressed bytes handed to the window as they are.
const JPEG_CAP: usize = 48 << 20;

/// The elements this reader keeps: everything a view says comes from
/// these, so nothing about a person can.
#[derive(Default)]
struct Kept<'a> {
    text: Vec<(u32, String)>,
    /// The pixel data: its bytes when stored plainly, its fragments
    /// when encapsulated.
    pixels: Option<&'a [u8]>,
    fragments: Vec<&'a [u8]>,
    burned_in: bool,
    whole: bool,
}

/// The label of each element a view may say, in the order said.
const SAID: [(u32, &str); 14] = [
    (0x0008_0060, "modality"),
    (0x0008_0016, "kind"),
    (0x0008_0008, "image type"),
    (0x0018_0015, "body part"),
    (0x0008_0070, "manufacturer"),
    (0x0008_1090, "model"),
    (0x0018_0050, "slice thickness (mm)"),
    (0x0028_0030, "pixel spacing (mm)"),
    (0x0018_0060, "tube voltage (kV)"),
    (0x0018_0087, "field strength (T)"),
    (0x0018_0080, "repetition time (ms)"),
    (0x0018_0081, "echo time (ms)"),
    (0x0028_1050, "window centre"),
    (0x0028_1051, "window width"),
];

/// The numbers the picture is decoded by.
const NUMBERS: [u32; 11] = [
    0x0028_0002, // samples per pixel
    0x0028_0004, // photometric interpretation
    0x0028_0006, // planar configuration
    0x0028_0008, // frames
    0x0028_0010, // rows
    0x0028_0011, // columns
    0x0028_0100, // bits allocated
    0x0028_0101, // bits stored
    0x0028_0103, // pixel representation
    0x0028_1052, // rescale intercept
    0x0028_1053, // rescale slope
];

impl Kept<'_> {
    fn get(&self, tag: u32) -> Option<&str> {
        self.text.iter().find(|(t, _)| *t == tag).map(|(_, v)| v.as_str())
    }

    fn int(&self, tag: u32) -> Option<usize> {
        self.get(tag)?.split('\\').next()?.trim().parse().ok()
    }

    fn real(&self, tag: u32) -> Option<f64> {
        self.get(tag)?.split('\\').next()?.trim().parse().ok().filter(|v: &f64| v.is_finite())
    }
}

/// A kept element's text — empty for a value longer than such an
/// element may be or one holding anything but text: a damaged length
/// must not let one element swallow its neighbours.
fn said(value: &[u8]) -> String {
    let v = match value.iter().rposition(|c| !matches!(c, 0 | b' ')) {
        Some(end) => &value[..=end],
        None => return String::new(),
    };
    if v.len() > 64 || v.iter().any(|c| *c < 0x20 || *c == 0x7f) {
        return String::new();
    }
    String::from_utf8_lossy(v).trim().to_string()
}

/// The data set's elements at its top level: those of sequences belong
/// to other objects and are passed over.
fn walk(b: &[u8], implicit: bool, le: bool) -> Kept<'_> {
    let mut k = Kept::default();
    let (mut at, mut depth) = (0usize, 0u32);
    for _ in 0..ELEMENT_CAP {
        if at >= b.len() {
            k.whole = true;
            break;
        }
        let (Some(group), Some(el)) = (rd::u16(b, at, le), rd::u16(b, at + 2, le)) else { break };
        let tag = u32::from(group) << 16 | u32::from(el);
        let explicit = !implicit && group != 0xfffe;
        let vr = if explicit { rd::bytes(b, at + 4, 2).unwrap_or(b"  ") } else { b"  " };
        let (len, body) = if !explicit {
            (rd::u32(b, at + 4, le), at + 8)
        } else if matches!(
            vr,
            b"OB" | b"OD" | b"OF" | b"OL" | b"OV" | b"OW" | b"SQ" | b"SV" | b"UC" | b"UN" | b"UR" | b"UT" | b"UV"
        ) {
            (rd::u32(b, at + 8, le), at + 12)
        } else if vr.iter().all(u8::is_ascii_uppercase) {
            (rd::u16(b, at + 6, le).map(u32::from), at + 8)
        } else {
            break;
        };
        let Some(len) = len else { break };
        let pixel_data = depth == 0 && tag == 0x7fe0_0010;
        if len == UNDEFINED {
            depth += 1;
            at = body;
            // Encapsulated pixel data: its fragments, to the delimiter.
            if pixel_data {
                for _ in 0..ELEMENT_CAP {
                    let (Some(g), Some(e), Some(n)) =
                        (rd::u16(b, at, le), rd::u16(b, at + 2, le), rd::u32(b, at + 4, le))
                    else {
                        return k;
                    };
                    if (g, e) != (0xfffe, 0xe000) || n == UNDEFINED {
                        break;
                    }
                    let Some(f) = rd::bytes(b, at + 8, n as usize) else { return k };
                    if k.fragments.len() < 100_000 {
                        k.fragments.push(f);
                    }
                    at += 8 + n as usize;
                }
            }
            continue;
        }
        // A delimiter ends what an undefined length opened; an item of
        // known length is passed over whole.
        if group == 0xfffe && matches!(el, 0xe00d | 0xe0dd) {
            depth = depth.saturating_sub(1);
        }
        let Some(value) = rd::bytes(b, body, len as usize) else { break };
        if depth == 0 {
            if pixel_data {
                k.pixels = Some(value);
            } else if tag == 0x0028_0301 {
                k.burned_in = value.starts_with(b"YES");
            } else if SAID.iter().any(|(t, _)| *t == tag) || NUMBERS.contains(&tag) {
                // A binary unsigned short, or text: by the element's own
                // nature, since an implicit data set names no types.
                let short = matches!(
                    tag,
                    0x0028_0002 | 0x0028_0006 | 0x0028_0010 | 0x0028_0011 | 0x0028_0100 | 0x0028_0101 | 0x0028_0103
                );
                let v =
                    if short { rd::u16(value, 0, le).map(|v| v.to_string()).unwrap_or_default() } else { said(value) };
                if !v.is_empty() && k.get(tag).is_none() {
                    k.text.push((tag, v));
                }
            }
        }
        at = body + len as usize;
    }
    k
}

/// One frame of plain pixel data as a picture.
#[allow(clippy::too_many_arguments)]
fn draw(doc: Doc, k: &Kept, data: &[u8], le: bool, w: usize, h: usize, frame: usize, frames: usize) -> Doc {
    let samples = k.int(0x0028_0002).unwrap_or(1);
    let bits = k.int(0x0028_0100).unwrap_or(16);
    let stored = k.int(0x0028_0101).unwrap_or(bits).clamp(1, bits.max(1));
    let signed = k.int(0x0028_0103) == Some(1);
    let photometric = k.get(0x0028_0004).unwrap_or("MONOCHROME2").to_string();
    let planar = k.int(0x0028_0006) == Some(1);
    let bytes = bits / 8;
    if !matches!(bits, 8 | 16 | 32) || !matches!(samples, 1 | 3) || (samples == 3 && bits != 8) {
        return doc
            .note(format!("its picture ({samples} × {bits}-bit samples a pixel) is not one this reader draws"))
            .body(Body::None);
    }
    let Some(frame_len) = w.checked_mul(h).and_then(|n| n.checked_mul(samples * bytes)) else {
        return doc.note("its picture's size overflows: not drawn").body(Body::None);
    };
    let Some(data) = frame.checked_mul(frame_len).and_then(|at| data.get(at..)).filter(|d| d.len() >= frame_len) else {
        return doc.note("its pixel data ends before its picture does: not drawn").body(Body::None);
    };
    // Every `step`th pixel of a picture larger than the window needs.
    let step = w.max(h).div_ceil(SIDE).max(1);
    let (ow, oh) = (w.div_ceil(step), h.div_ceil(step));
    let mut doc = doc;
    if frames > 1 {
        doc = doc.note(format!("frame {} of its {frames} is drawn", frame + 1));
    }
    if step > 1 {
        doc = doc.note(format!("drawn at every {step}th pixel"));
    }
    if samples == 3 {
        let mut out = Vec::with_capacity(ow * oh * 3);
        for y in (0..h).step_by(step) {
            for x in (0..w).step_by(step) {
                let at = |c: usize| if planar { data[c * w * h + y * w + x] } else { data[(y * w + x) * 3 + c] };
                let (a, b, c) = (f64::from(at(0)), f64::from(at(1)), f64::from(at(2)));
                if photometric.starts_with("YBR") {
                    let rgb = [
                        a + 1.402 * (c - 128.0),
                        a - 0.344_136 * (b - 128.0) - 0.714_136 * (c - 128.0),
                        a + 1.772 * (b - 128.0),
                    ];
                    out.extend(rgb.map(|v| v.round().clamp(0.0, 255.0) as u8));
                } else {
                    out.extend([a as u8, b as u8, c as u8]);
                }
            }
        }
        return match plot::png_body(ow, oh, out, 3) {
            Some(body) => doc.meta("shown", "the picture in its own colours").body(body),
            None => doc.note("its picture could not be drawn").body(Body::None),
        };
    }
    if photometric == "PALETTE COLOR" {
        doc = doc.note("its colour table is not applied: the stored values are drawn in grey");
    }
    let (slope, intercept) =
        (k.real(0x0028_1053).filter(|s| *s != 0.0).unwrap_or(1.0), k.real(0x0028_1052).unwrap_or(0.0));
    let shift = (32 - stored.min(32)) as u32;
    let mut values = Vec::with_capacity(ow * oh);
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let at = (y * w + x) * bytes;
            let raw = match bytes {
                1 => u32::from(data[at]),
                2 => u32::from(rd::u16(data, at, le).unwrap_or(0)),
                _ => rd::u32(data, at, le).unwrap_or(0),
            };
            // Only the stored bits are the value; a signed one keeps its sign.
            let v =
                if signed { f64::from(((raw << shift) as i32) >> shift) } else { f64::from((raw << shift) >> shift) };
            values.push(v * slope + intercept);
        }
    }
    let Some((lo, hi)) = plot::percentiles(&values, 0.01, 0.99) else {
        return doc.note("its picture holds no values").body(Body::None);
    };
    let mut grey = plot::grey(&values, lo, hi);
    let inverted = photometric == "MONOCHROME1";
    if inverted {
        grey.iter_mut().for_each(|g| *g = 255 - *g);
    }
    let (black, white) = if inverted { (hi, lo) } else { (lo, hi) };
    match plot::png_body(ow, oh, grey, 1) {
        Some(body) => doc
            .meta("shown", format!("black {} to white {} (1st to 99th percentile)", num(black), num(white)))
            .body(body),
        None => doc.note("its picture could not be drawn").body(Body::None),
    }
}

/// One RLE frame unpacked: its byte planes, most significant first,
/// woven into little-endian samples.
fn unrle(frame: &[u8], pixels: usize, bytes: usize) -> Option<Vec<u8>> {
    let segments = rd::u32(frame, 0, true)? as usize;
    if segments == 0 || segments > 15 || segments != bytes {
        return None;
    }
    let mut out = vec![0u8; pixels.checked_mul(bytes)?];
    for s in 0..segments {
        let start = rd::u32(frame, 4 + 4 * s, true)? as usize;
        let end = if s + 1 < segments { rd::u32(frame, 8 + 4 * s, true)? as usize } else { frame.len() };
        let seg = frame.get(start..end)?;
        // PackBits: a count, then that many bytes or one byte repeated.
        let (mut i, mut n) = (0usize, 0usize);
        let plane = bytes - 1 - s;
        while i < seg.len() && n < pixels {
            let c = seg[i] as i8;
            i += 1;
            if c >= 0 {
                let run = c as usize + 1;
                for v in seg.get(i..i + run)?.iter().take(pixels - n) {
                    out[n * bytes + plane] = *v;
                    n += 1;
                }
                i += run;
            } else if c != -128 {
                let v = *seg.get(i)?;
                i += 1;
                for _ in 0..(1 - c as isize).min((pixels - n) as isize) {
                    out[n * bytes + plane] = v;
                    n += 1;
                }
            }
        }
    }
    Some(out)
}

/// A DICOM file.
pub(crate) fn dicom(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    if b.get(128..132) != Some(b"DICM") {
        return doc.note("it has no DICOM preamble: nothing to show").body(Body::None);
    }
    // The file's own group: always explicit and little-endian.
    let (mut at, mut uid, mut class) = (132usize, String::new(), String::new());
    for _ in 0..64 {
        if rd::u16(b, at, true) != Some(2) {
            break;
        }
        let (Some(el), Some(vr)) = (rd::u16(b, at + 2, true), rd::bytes(b, at + 4, 2)) else { break };
        let (len, body) = if matches!(vr, b"OB" | b"UN" | b"UT" | b"SQ") {
            (rd::u32(b, at + 8, true).map(|n| n as usize), at + 12)
        } else {
            (rd::u16(b, at + 6, true).map(usize::from), at + 8)
        };
        let Some(value) = len.and_then(|n| rd::bytes(b, body, n)) else { break };
        // A UID is digits and dots: nothing else is ever said as one.
        let text =
            || Some(said(value)).filter(|v| v.bytes().all(|c| c.is_ascii_digit() || c == b'.')).unwrap_or_default();
        match el {
            0x02 => class = text(),
            0x10 => uid = text(),
            _ => {}
        }
        at = body + value.len();
    }
    let rest = uid.strip_prefix(ROOT);
    let named = rest.and_then(|r| SYNTAX.iter().find(|(s, _)| *s == r)).map(|(_, n)| *n);
    if !uid.is_empty() {
        doc = doc.meta("transfer syntax", named.map_or(uid.clone(), |n| format!("{n} ({uid})")));
    }
    // A deflated data set is inflated first, never past the load cap.
    let inflated;
    let set: &[u8] = if rest == Some(".1.99") {
        use std::io::Read as _;
        let mut out = Vec::new();
        _ = flate2::read::DeflateDecoder::new(b.get(at..).unwrap_or_default())
            .take(crate::sci::LOAD_CAP as u64)
            .read_to_end(&mut out);
        inflated = out;
        &inflated
    } else {
        b.get(at..).unwrap_or_default()
    };
    let (implicit, le) = (uid == ROOT || uid.is_empty(), rest != Some(".2"));
    let mut k = walk(set, implicit, le);
    if k.get(0x0008_0016).is_none() && !class.is_empty() {
        k.text.push((0x0008_0016, class));
    }
    for (tag, label) in SAID {
        let Some(v) = k.get(tag) else { continue };
        let v = match tag {
            0x0008_0016 => {
                match v.strip_prefix("1.2.840.10008.5.1.4.1.1.").and_then(|e| CLASSES.iter().find(|(c, _)| *c == e)) {
                    Some((_, name)) => (*name).to_string(),
                    None => continue,
                }
            }
            _ => v.replace('\\', if tag == 0x0028_0030 { " × " } else { ", " }),
        };
        doc = doc.meta(label, v);
    }
    let (w, h) = (k.int(0x0028_0011).unwrap_or(0), k.int(0x0028_0010).unwrap_or(0));
    let frames = k.int(0x0028_0008).unwrap_or(1).max(1);
    if w > 0 && h > 0 {
        let size = format!("{w} × {h} px");
        doc = doc.meta("image size", if frames > 1 { format!("{size} · {frames} frames") } else { size.clone() });
        if let (Some(bits), Some(stored)) = (k.int(0x0028_0100), k.int(0x0028_0101)) {
            let colour = k.get(0x0028_0004).unwrap_or("");
            doc = doc.meta(
                "samples",
                format!("{stored} of {bits} bits{}{colour}", if colour.is_empty() { "" } else { " · " }),
            );
        }
        doc.summary = format!("{} · {size}", doc.summary);
    }
    doc = doc.note(
        "what names the patient, the study, its physicians and its place, and every date and description, is withheld",
    );
    if k.burned_in {
        doc = doc.note("the file says text is burned into its picture: that may name the patient");
    }
    if !k.whole && k.pixels.is_none() && k.fragments.is_empty() {
        doc = doc.note("its elements could not be walked to the end");
    }
    if w == 0 || h == 0 {
        return doc.note("it holds no picture").body(Body::None);
    }
    let frame = (frames - 1) / 2;
    if let Some(data) = k.pixels {
        return draw(doc, &k, data, le, w, h, frame, frames);
    }
    if k.fragments.is_empty() {
        return doc.note("its pixel data is out of reach: only its facts are shown").body(Body::None);
    }
    // Encapsulated: the first fragment is a table of offsets, the rest
    // the frames.
    let parts = &k.fragments[1..];
    match rest {
        Some(".5") => {
            let bytes = k.int(0x0028_0100).unwrap_or(16) / 8 * k.int(0x0028_0002).unwrap_or(1);
            let one =
                parts.get(frame.min(parts.len().saturating_sub(1))).and_then(|f| unrle(f, w.checked_mul(h)?, bytes));
            match one {
                // The planes are woven most significant last: little-endian
                // samples, colours pixel by pixel.
                Some(data) if k.int(0x0028_0002).unwrap_or(1) == 1 => draw(doc, &k, &data, true, w, h, 0, 1),
                Some(mut data) => {
                    // Colour planes came out reversed (the last sample first).
                    data.chunks_exact_mut(bytes).for_each(<[u8]>::reverse);
                    let mut plain = Kept { text: k.text.clone(), ..Kept::default() };
                    plain.text.retain(|(t, _)| *t != 0x0028_0006);
                    draw(doc, &plain, &data, true, w, h, 0, 1)
                }
                None => doc.note("its run-length data does not unpack: not drawn").body(Body::None),
            }
        }
        // A baseline JPEG is a picture the window draws itself.
        Some(".4.50") if k.int(0x0028_0100).unwrap_or(8) == 8 => {
            // A single frame may lie in several fragments; of many
            // frames each is one.
            let jpeg: Vec<u8> =
                if frames > 1 && parts.len() >= frames { parts[frame].to_vec() } else { parts.concat() };
            if jpeg.starts_with(&[0xff, 0xd8]) && jpeg.len() <= JPEG_CAP {
                if frames > 1 {
                    doc = doc.note(format!(
                        "frame {} of its {frames} is drawn",
                        if parts.len() >= frames { frame + 1 } else { 1 }
                    ));
                }
                doc.meta("shown", "the picture as its JPEG stores it").body(Body::Image {
                    src: crate::util::data_url("image/jpeg", &jpeg),
                    width: w as u32,
                    height: h as u32,
                    frames: 1,
                })
            } else {
                doc.note("its JPEG data is not a whole picture: not drawn").body(Body::None)
            }
        }
        _ => doc
            .note(format!(
                "its picture is compressed ({}): this reader does not decode it",
                named.unwrap_or("an unnamed transfer syntax")
            ))
            .body(Body::None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sci::lab;

    /// A DICOM file: the elements in `syntax`, a patient among them.
    fn file(syntax: &str, extra: &[(u16, u16, &[u8], Vec<u8>)], pixels: Option<Vec<u8>>) -> Vec<u8> {
        let implicit = syntax == ROOT;
        let big = syntax.ends_with(".1.2.2");
        let mut b = vec![0u8; 128];
        b.extend(b"DICM");
        let mut el = |group: u16, el: u16, vr: &[u8], v: &[u8]| {
            let mut v = v.to_vec();
            if v.len() % 2 == 1 {
                v.push(if vr == b"UI" { 0 } else { b' ' });
            }
            let be = big && group != 2;
            let u16b = |n: u16| if be { n.to_be_bytes() } else { n.to_le_bytes() };
            let u32b = |n: u32| if be { n.to_be_bytes() } else { n.to_le_bytes() };
            b.extend(u16b(group));
            b.extend(u16b(el));
            if group != 2 && implicit {
                b.extend(u32b(v.len() as u32));
            } else if matches!(vr, b"OB" | b"OW" | b"SQ") {
                b.extend(vr);
                b.extend([0, 0]);
                b.extend(u32b(v.len() as u32));
            } else {
                b.extend(vr);
                b.extend(u16b(v.len() as u16));
            }
            b.extend(v);
        };
        let us = |n: u16| if big { n.to_be_bytes().to_vec() } else { n.to_le_bytes().to_vec() };
        el(2, 0x02, b"UI", b"1.2.840.10008.5.1.4.1.1.2");
        el(2, 0x10, b"UI", syntax.as_bytes());
        el(8, 0x20, b"DA", b"20240131");
        el(8, 0x60, b"CS", b"CT");
        el(8, 0x70, b"LO", b"Acme Imaging");
        el(8, 0x80, b"LO", b"Saint Elsewhere Hospital");
        el(8, 0x90, b"PN", b"WELBY^MARCUS");
        el(8, 0x1030, b"LO", b"CHEST FOR DOE JANE");
        el(0x10, 0x10, b"PN", b"DOE^JANE");
        el(0x10, 0x20, b"LO", b"ID1234");
        el(0x10, 0x30, b"DA", b"19700101");
        el(0x18, 0x50, b"DS", b"2.5");
        for (g, e, vr, v) in extra {
            el(*g, *e, vr, v);
        }
        if let Some(p) = pixels {
            el(0x28, 0x02, b"US", &us(1));
            el(0x28, 0x04, b"CS", b"MONOCHROME2");
            el(0x28, 0x10, b"US", &us(3));
            el(0x28, 0x11, b"US", &us(4));
            el(0x28, 0x30, b"DS", b"0.5\\0.5");
            el(0x28, 0x100, b"US", &us(16));
            el(0x28, 0x101, b"US", &us(12));
            el(0x28, 0x103, b"US", &us(0));
            el(0x28, 0x1052, b"DS", b"-1024");
            el(0x28, 0x1053, b"DS", b"1");
            el(0x7fe0, 0x10, b"OW", &p);
        }
        b
    }

    /// Twelve 16-bit values, 0, 100, …, in the syntax's byte order.
    fn ramp(big: bool) -> Vec<u8> {
        (0..12u16).flat_map(|v| if big { (v * 100).to_be_bytes() } else { (v * 100).to_le_bytes() }).collect()
    }

    #[test]
    fn a_dicom_is_drawn_and_never_names_its_patient() {
        for (uid, name) in [
            ("1.2.840.10008.1.2.1", "Explicit VR Little Endian"),
            ("1.2.840.10008.1.2", "Implicit VR Little Endian"),
            ("1.2.840.10008.1.2.2", "Explicit VR Big Endian"),
        ] {
            let doc = lab::open("slice.dcm", file(uid, &[], Some(ramp(uid.ends_with(".1.2.2")))));
            assert_eq!(doc.format, "dcm", "{uid}");
            for (k, v) in [
                ("transfer syntax", format!("{name} ({uid})")),
                ("modality", "CT".into()),
                ("kind", "CT image".into()),
                ("manufacturer", "Acme Imaging".into()),
                ("slice thickness (mm)", "2.5".into()),
                ("pixel spacing (mm)", "0.5 × 0.5".into()),
                ("image size", "4 × 3 px".into()),
                ("samples", "12 of 16 bits · MONOCHROME2".into()),
                ("shown", "black -1024 to white 76 (1st to 99th percentile)".into()),
            ] {
                assert_eq!(lab::meta(&doc, k), v, "{uid} {k}");
            }
            assert_eq!(lab::png(&doc), (4, 3));
            let said = serde_json::to_string(&doc).unwrap();
            for secret in ["DOE", "JANE", "ID1234", "1970", "2024", "WELBY", "Elsewhere", "CHEST"] {
                assert!(!said.contains(secret), "{secret} must not be shown ({uid})");
            }
            assert!(doc.notes.iter().any(|n| n.contains("withheld")));
        }
    }

    #[test]
    fn a_sequence_s_elements_are_not_the_file_s_own() {
        // A sequence of undefined length whose item says another modality.
        let mut seq = Vec::new();
        seq.extend(b"\xfe\xff\x00\xe0\xff\xff\xff\xff\x08\x00\x60\x00CS\x02\x00MR\xfe\xff\x0d\xe0\0\0\0\0");
        let mut b = file("1.2.840.10008.1.2.1", &[], None);
        b.extend(b"\x08\x00\x40\x11SQ\0\0\xff\xff\xff\xff");
        b.extend(&seq);
        b.extend(b"\xfe\xff\xdd\xe0\0\0\0\0");
        b.extend(b"\x18\x00\x60\x00DS\x04\x00120 ");
        let doc = lab::open("seq.dcm", &b);
        assert_eq!((lab::meta(&doc, "modality"), lab::meta(&doc, "tube voltage (kV)")), ("CT", "120"));
        assert!(doc.notes.iter().any(|n| n.contains("no picture")));
    }

    #[test]
    fn compressed_pictures_are_unpacked_handed_on_or_named() {
        let head = |syntax: &str| {
            let us = |n: u16| n.to_le_bytes().to_vec();
            file(
                syntax,
                &[
                    (0x28, 0x02, b"US", us(1)),
                    (0x28, 0x04, b"CS", b"MONOCHROME2".to_vec()),
                    (0x28, 0x10, b"US", us(2)),
                    (0x28, 0x11, b"US", us(4)),
                    (0x28, 0x100, b"US", us(8)),
                    (0x28, 0x101, b"US", us(8)),
                    (0x28, 0x103, b"US", us(0)),
                ],
                None,
            )
        };
        let capsule = |b: &mut Vec<u8>, frame: &[u8]| {
            b.extend(b"\xe0\x7f\x10\x00OB\0\0\xff\xff\xff\xff\xfe\xff\x00\xe0\0\0\0\0\xfe\xff\x00\xe0");
            b.extend((frame.len() as u32).to_le_bytes());
            b.extend(frame);
            b.extend(b"\xfe\xff\xdd\xe0\0\0\0\0");
        };
        // RLE: one segment at offset 64 — four literal bytes, then a run of four.
        let mut rle = vec![0u8; 64];
        rle[0] = 1;
        rle[4] = 64;
        rle.extend([3, 0, 50, 100, 150, 0xfd, 200]);
        rle.push(0);
        let mut b = head("1.2.840.10008.1.2.5");
        capsule(&mut b, &rle);
        let doc = lab::open("rle.dcm", &b);
        assert_eq!(lab::png(&doc), (4, 2));
        assert_eq!(lab::meta(&doc, "shown"), "black 0 to white 200 (1st to 99th percentile)");
        // A baseline JPEG goes to the window as it is.
        let mut b = head("1.2.840.10008.1.2.4.50");
        capsule(&mut b, &[0xff, 0xd8, 0xff, 0xd9]);
        let doc = lab::open("jpeg.dcm", &b);
        let Body::Image { src, width: 4, height: 2, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert!(src.starts_with("data:image/jpeg;base64,"));
        // JPEG 2000 is named, not decoded.
        let mut b = head("1.2.840.10008.1.2.4.90");
        capsule(&mut b, &[0, 0, 0, 12]);
        let doc = lab::open("j2k.dcm", &b);
        assert!(matches!(doc.body, Body::None));
        assert!(doc.notes.iter().any(|n| n.contains("JPEG 2000 Lossless")), "{:?}", doc.notes);
    }

    #[test]
    fn cut_and_lying_files_hold() {
        let f = file("1.2.840.10008.1.2.1", &[], Some(ramp(false)));
        for cut in 132..f.len() {
            _ = lab::open("cut.dcm", &f[..cut]);
        }
        for i in 132..f.len() {
            let mut bad = f.clone();
            bad[i] = 0xff;
            let doc = lab::open("bad.dcm", &bad);
            let said = serde_json::to_string(&doc).unwrap();
            assert!(!said.contains("DOE") && !said.contains("ID1234"), "byte {i}");
        }
    }
}
