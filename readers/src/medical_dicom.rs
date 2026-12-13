//! DICOM: what the picture is and how it was made, and the picture
//! itself. What names a patient, a study, a physician or a place — and
//! every date and free-text description — is never read out of the
//! file: only the elements listed here are.

use crate::plot::{self, num, rd};
use crate::schema::{Body, Doc};
use crate::sci::Src;

const ROOT: &str = "1.2.840.10008.1.2";
const SYNTAX: [(&str, &str); 17] = [
    (".4.201", "High-Throughput JPEG 2000 Lossless"),
    (".4.202", "High-Throughput JPEG 2000 Lossless (RPCL)"),
    (".4.203", "High-Throughput JPEG 2000"),
    (".8.1", "Deflated Image Frame Compression"),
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
    /// A palette: its entries, the value its first entry stands for,
    /// the bits of an entry; then the red, green and blue tables.
    /// Pixels stored as floats: the bytes of one (4 or 8), else 0.
    float: usize,
    palette: Option<[usize; 3]>,
    tables: [Option<&'a [u8]>; 3],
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
        let pixel_data = depth == 0 && matches!(tag, 0x7fe0_0008..=0x7fe0_0010);
        if pixel_data && tag != 0x7fe0_0010 {
            k.float = if tag == 0x7fe0_0008 { 4 } else { 8 };
        }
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
            } else if tag == 0x0028_1101 {
                let n = |i: usize| rd::u16(value, 2 * i, le).map(usize::from);
                // No entries said means all 65536 of them.
                k.palette =
                    n(0).zip(n(1)).zip(n(2)).map(|((n, first), bits)| [if n == 0 { 65_536 } else { n }, first, bits]);
            } else if matches!(tag, 0x0028_1201..=0x0028_1203) {
                k.tables[(tag - 0x0028_1201) as usize] = Some(value);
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
    let bits = if k.float > 0 { k.float * 8 } else { k.int(0x0028_0100).unwrap_or(16) };
    let stored = k.int(0x0028_0101).unwrap_or(bits).clamp(1, bits.max(1));
    let signed = k.int(0x0028_0103) == Some(1);
    let photometric = k.get(0x0028_0004).unwrap_or("MONOCHROME2").to_string();
    let planar = k.int(0x0028_0006) == Some(1);
    let bytes = bits / 8;
    // Two pixels share their colour: Y Y Cb Cr.
    let halved = samples == 3 && photometric == "YBR_FULL_422" && bits == 8;
    if !matches!(bits, 1 | 8 | 16 | 32 | 64)
        || !matches!(samples, 1 | 3)
        || (bits == 1 && samples != 1)
        || (bits == 64 && k.float == 0)
    {
        return doc
            .note(format!("its picture ({samples} × {bits}-bit samples a pixel) is not one this reader draws"))
            .body(Body::None);
    }
    // A frame's length in bits: frames of single bits are not padded to bytes.
    let Some(frame_bits) = w.checked_mul(h).and_then(|n| n.checked_mul(if halved { 16 } else { samples * bits }))
    else {
        return doc.note("its picture's size overflows: not drawn").body(Body::None);
    };
    let Some(start) = frame
        .checked_mul(frame_bits)
        .filter(|at| at.checked_add(frame_bits).is_some_and(|end| end.div_ceil(8) <= data.len()))
    else {
        return doc.note("its pixel data ends before its picture does: not drawn").body(Body::None);
    };
    let frame_data = &data[start / 8..];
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
    // The stored sample `i` of the frame, as it lies.
    let raw = |i: usize| -> u32 {
        match bytes {
            0 => {
                let bit = start % 8 + i;
                u32::from(frame_data[bit / 8] >> (bit % 8) & 1)
            }
            1 => u32::from(frame_data[i]),
            2 => u32::from(rd::u16(frame_data, 2 * i, le).unwrap_or(0)),
            _ => rd::u32(frame_data, 4 * i, le).unwrap_or(0),
        }
    };
    let pixels = (0..h).step_by(step).flat_map(|y| (0..w).step_by(step).map(move |x| (x, y)));
    if samples == 3 {
        // A colour of more than eight bits keeps its highest eight.
        let down = stored.saturating_sub(8) as u32;
        let mut out = Vec::with_capacity(ow * oh * 3);
        for (x, y) in pixels {
            let [a, b, c] = if halved {
                let pair = (y * w + x) / 2 * 4;
                [raw(pair + (y * w + x) % 2), raw(pair + 2), raw(pair + 3)]
            } else {
                [0, 1, 2].map(|c| (if planar { raw(c * w * h + y * w + x) } else { raw((y * w + x) * 3 + c) }) >> down)
            }
            .map(f64::from);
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
        return match plot::png_body(ow, oh, out, 3) {
            Some(body) => doc.meta("shown", "the picture in its own colours").body(body),
            None => doc.note("its picture could not be drawn").body(Body::None),
        };
    }
    if photometric == "PALETTE COLOR" {
        if let (Some([entries, first, depth]), [Some(r), Some(g), Some(b)]) = (k.palette, k.tables) {
            // An entry is a 16-bit word, or a byte in an old file; of a
            // word's 16 bits the high byte is the colour.
            let wide = r.len() >= 2 * entries;
            let colour = |table: &[u8], i: usize| -> u8 {
                if !wide {
                    return table.get(i).copied().unwrap_or(0);
                }
                let v = rd::u16(table, 2 * i, le).unwrap_or(0);
                if depth > 8 { (v >> 8) as u8 } else { v as u8 }
            };
            let mut out = Vec::with_capacity(ow * oh * 3);
            for (x, y) in pixels {
                let i = (raw(y * w + x) as usize).saturating_sub(first).min(entries.saturating_sub(1));
                out.extend([colour(r, i), colour(g, i), colour(b, i)]);
            }
            return match plot::png_body(ow, oh, out, 3) {
                Some(body) => doc.meta("shown", "the picture in its palette's colours").body(body),
                None => doc.note("its picture could not be drawn").body(Body::None),
            };
        }
        doc = doc.note("its colour table is not one this reader applies: the stored values are drawn in grey");
    }
    let (slope, intercept) =
        (k.real(0x0028_1053).filter(|s| *s != 0.0).unwrap_or(1.0), k.real(0x0028_1052).unwrap_or(0.0));
    let shift = (32 - stored.min(32)) as u32;
    let values: Vec<f64> = pixels
        .map(|(x, y)| {
            let i = y * w + x;
            let v = match k.float {
                4 => f64::from(rd::f32(frame_data, 4 * i, le).unwrap_or(f32::NAN)),
                8 => rd::f64(frame_data, 8 * i, le).unwrap_or(f64::NAN),
                // Only the stored bits are the value; a signed one keeps its sign.
                _ if signed => f64::from(((raw(i) << shift) as i32) >> shift),
                _ => f64::from((raw(i) << shift) >> shift),
            };
            v * slope + intercept
        })
        .collect();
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
    // An old file has no preamble: its elements begin at once.
    let bare = b.get(128..132) != Some(b"DICM");
    // The file's own group: always explicit and little-endian.
    let (mut at, mut uid, mut class) = (if bare { 0usize } else { 132 }, String::new(), String::new());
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
    // Types are there when two capitals follow the first tag, whatever
    // the syntax says; with no syntax said, the byte order is the one
    // that makes the first group small.
    let typed = set.get(4..6).is_some_and(|vr| vr.iter().all(u8::is_ascii_uppercase));
    let (implicit, le) = if uid.is_empty() {
        (!typed, rd::u16(set, 0, true).is_some_and(|g| g < 0x100))
    } else {
        (uid == ROOT || !typed, rest != Some(".2"))
    };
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
        let why =
            if k.whole { "it holds no picture" } else { "its pixel data is out of reach: only its facts are shown" };
        return doc.note(why).body(Body::None);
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
        // Frames deflated one by one.
        Some(".8.1") => {
            use std::io::Read as _;
            let mut data = Vec::new();
            let part = parts.get(frame.min(parts.len().saturating_sub(1))).copied().unwrap_or_default();
            _ = flate2::read::DeflateDecoder::new(part).take(crate::sci::LOAD_CAP as u64).read_to_end(&mut data);
            if frames > 1 {
                doc = doc.note(format!("frame {} of its {frames} is drawn", frame + 1));
            }
            draw(doc, &k, &data, true, w, h, 0, 1)
        }
        // The other JPEG kinds are decoded by an installed tool.
        Some(".4.51" | ".4.57" | ".4.70" | ".4.80" | ".4.81" | ".4.90" | ".4.91") => {
            let one: Vec<u8> = if frames > 1 && parts.len() >= frames { parts[frame].to_vec() } else { parts.concat() };
            let name = named.unwrap_or("JPEG");
            let j2k = matches!(rest, Some(".4.90" | ".4.91"));
            match by_tool(&one, if j2k { "jp2" } else { "jls" }) {
                Ok((tw, th, samples, mut data)) => {
                    // A JPEG 2000 tool spreads the stored bits over all 16
                    // and lifts signed values by half the range: undone.
                    if j2k && samples == 1 {
                        // The codestream's own depth and sign (its SIZ
                        // marker) say how; the elements stand in for them.
                        let ssiz =
                            one.windows(4).position(|m| m == [0xff, 0x4f, 0xff, 0x51]).and_then(|at| one.get(at + 42));
                        let (p, signed) = match ssiz {
                            Some(s) => (u32::from(s & 0x7f) + 1, s & 0x80 != 0),
                            None => (k.int(0x0028_0101).unwrap_or(16) as u32, k.int(0x0028_0103) == Some(1)),
                        };
                        let p = p.clamp(1, 16);
                        let lift = if signed { 1u16 << (p - 1) } else { 0 };
                        for v in data.as_chunks_mut::<2>().0 {
                            let stored = (u16::from_le_bytes([v[0], v[1]]) >> (16 - p)).wrapping_sub(lift);
                            v.copy_from_slice(&stored.to_le_bytes());
                        }
                    }
                    if frames > 1 {
                        doc = doc.note(format!(
                            "frame {} of its {frames} is drawn",
                            if parts.len() >= frames { frame + 1 } else { 1 }
                        ));
                    }
                    // What the tool hands back is plain samples: bytes of
                    // colour, or 16-bit words of grey.
                    let mut plain =
                        Kept { text: k.text.clone(), palette: k.palette, tables: k.tables, ..Kept::default() };
                    plain.text.retain(|(t, _)| {
                        !matches!(*t, 0x0028_0002 | 0x0028_0006 | 0x0028_0100) && !(samples == 3 && *t == 0x0028_0004)
                    });
                    plain.text.push((0x0028_0002, samples.to_string()));
                    plain.text.push((0x0028_0100, if samples == 3 { "8" } else { "16" }.to_string()));
                    if samples == 3 {
                        plain.text.push((0x0028_0004, "RGB".into()));
                        plain.text.retain(|(t, _)| *t != 0x0028_0101);
                    }
                    draw(
                        doc.meta("decoded", format!("{name}, by an installed tool")),
                        &plain,
                        &data,
                        true,
                        tw,
                        th,
                        0,
                        1,
                    )
                }
                Err(why) => doc.note(format!("its picture is compressed ({name}): {why}")).body(Body::None),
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

/// A compressed frame as plain samples, by the first installed tool
/// that decodes it: its width, height, samples a pixel, and the samples
/// — bytes of colour, or little-endian 16-bit words of grey.
fn by_tool(frame: &[u8], id: &str) -> Result<(usize, usize, usize, Vec<u8>), String> {
    let dir = std::env::temp_dir().join("view-img");
    let path = dir.join(format!("dicom-{}.{}", std::process::id(), if id == "jp2" { "j2k" } else { "jpg" }));
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(&path, frame))
        .map_err(|_| "no room to decode it in".to_string())?;
    let png = crate::img_tool::convert(&path, id);
    _ = std::fs::remove_file(&path);
    let img = image::load_from_memory_with_format(&png?, image::ImageFormat::Png)
        .map_err(|_| "the tool's picture does not open".to_string())?;
    let (w, h) = (img.width() as usize, img.height() as usize);
    Ok(if img.color().has_color() {
        (w, h, 3, img.into_rgb8().into_raw())
    } else {
        (w, h, 1, img.into_luma16().into_raw().into_iter().flat_map(u16::to_le_bytes).collect())
    })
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
    fn palettes_single_bits_and_bare_data_sets_are_drawn() {
        let us = |n: u16| n.to_le_bytes().to_vec();
        let picture =
            |photometric: &[u8], bits: u16, more: Vec<(u16, u16, &'static [u8], Vec<u8>)>, pixels: Vec<u8>| {
                let mut extra = vec![
                    (0x28, 0x02, &b"US"[..], us(1)),
                    (0x28, 0x04, b"CS", photometric.to_vec()),
                    (0x28, 0x10, b"US", us(2)),
                    (0x28, 0x11, b"US", us(4)),
                    (0x28, 0x100, b"US", us(bits)),
                    (0x28, 0x101, b"US", us(bits)),
                    (0x28, 0x103, b"US", us(0)),
                ];
                extra.extend(more);
                extra.push((0x7fe0, 0x10, b"OW", pixels));
                file("1.2.840.10008.1.2.1", &extra, None)
            };
        // A palette of two entries: red, then blue.
        let table = |a: u16, b: u16| [a.to_le_bytes(), b.to_le_bytes()].concat();
        let desc = [us(2), us(0), us(16)].concat();
        let f = picture(
            b"PALETTE COLOR",
            8,
            vec![
                (0x28, 0x1101, b"US", desc),
                (0x28, 0x1201, b"OW", table(0xff00, 0)),
                (0x28, 0x1202, b"OW", table(0, 0)),
                (0x28, 0x1203, b"OW", table(0, 0xff00)),
            ],
            vec![0, 1, 0, 1, 1, 1, 0, 0],
        );
        let doc = lab::open("palette.dcm", &f);
        assert_eq!((lab::png(&doc), lab::meta(&doc, "shown")), ((4, 2), "the picture in its palette's colours"));
        let Body::Image { src, .. } = &doc.body else { panic!() };
        let png = crate::util::unbase64(src.strip_prefix("data:image/png;base64,").unwrap()).unwrap();
        let png = image::load_from_memory(&png).unwrap().into_rgb8();
        assert_eq!((png.get_pixel(0, 0).0, png.get_pixel(1, 0).0), ([255, 0, 0], [0, 0, 255]));
        // Single bits, the lowest of a byte first.
        let doc = lab::open("mask.dcm", picture(b"MONOCHROME2", 1, vec![], vec![0b1010_0101, 0]));
        assert_eq!((lab::png(&doc), lab::meta(&doc, "shown")), ((4, 2), "black 0 to white 1 (1st to 99th percentile)"));
        // No preamble and no syntax: the elements begin at once.
        let whole = file("1.2.840.10008.1.2.1", &[], Some(ramp(false)));
        let meta_end = 132 + 8 + 26 + 8 + 20;
        let doc = crate::sci::read(&crate::scratch::file("bare.dcm", &whole[meta_end..]), Some("dcm")).unwrap();
        assert_eq!((lab::meta(&doc, "modality"), lab::png(&doc)), ("CT", (4, 3)));
        assert!(!serde_json::to_string(&doc).unwrap().contains("DOE"));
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
