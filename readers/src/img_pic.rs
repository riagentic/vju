//! A decoded picture and what its file said of itself: what every
//! decoder of the `img` pack answers (`img_old.rs`, `img_tex.rs`,
//! `img_app.rs`, …). Decoders are pure: bytes in, a [`Pic`] out. Every
//! offset is the file's word and is checked; a size is capped before a
//! pixel is allocated; no loop runs past the bytes it reads.

/// The most pixels one picture is decoded to (see `img.rs`).
pub const PIXEL_CAP: u64 = 64_000_000;

/// What the window is given to draw.
#[derive(Debug, PartialEq)]
pub enum Shown {
    /// Pixels: RGBA, 8 bits each, rows top to bottom.
    Rgba { w: u32, h: u32, px: Vec<u8> },
    /// A file the window draws itself (a PNG, a JPEG, an icon, an SVG),
    /// kept inside the one read.
    File { w: u32, h: u32, ext: &'static str, mime: &'static str, bytes: Vec<u8> },
    /// Several pictures, each a page.
    Pages(Vec<(u32, u32, Vec<u8>)>),
    /// Nothing: why.
    None(String),
}

/// One decoded file.
#[derive(Debug)]
pub struct Pic {
    pub shown: Shown,
    /// What the file's own header says: `(name, value)`, in order.
    pub facts: Vec<(&'static str, String)>,
    pub notes: Vec<String>,
    /// Frames of an animation, pages, pictures in the file (1: a still).
    pub frames: u32,
    /// What the file is, when the format holds several kinds.
    pub kind: Option<String>,
}

pub type Res = Result<Pic, String>;

impl Pic {
    pub fn new(shown: Shown) -> Pic {
        Pic { shown, facts: Vec::new(), notes: Vec::new(), frames: 1, kind: None }
    }

    pub fn rgba(w: usize, h: usize, px: Vec<u8>) -> Pic {
        Pic::new(Shown::Rgba { w: w as u32, h: h as u32, px })
    }

    pub fn file(w: u32, h: u32, ext: &'static str, mime: &'static str, bytes: Vec<u8>) -> Pic {
        Pic::new(Shown::File { w, h, ext, mime, bytes })
    }

    pub fn none(why: impl Into<String>) -> Pic {
        Pic::new(Shown::None(why.into()))
    }

    pub fn fact(mut self, k: &'static str, v: impl Into<String>) -> Pic {
        self.facts.push((k, v.into()));
        self
    }

    pub fn note(mut self, n: impl Into<String>) -> Pic {
        self.notes.push(n.into());
        self
    }

    pub fn frames(mut self, n: usize) -> Pic {
        self.frames = n.clamp(1, u32::MAX as usize) as u32;
        self
    }

    pub fn kind(mut self, k: impl Into<String>) -> Pic {
        self.kind = Some(k.into());
        self
    }

    /// The pixel at `(x, y)` of a decoded picture (tests assert these).
    #[cfg(test)]
    pub fn px(&self, x: usize, y: usize) -> [u8; 4] {
        match &self.shown {
            Shown::Rgba { w, px, .. } => px[(y * *w as usize + x) * 4..][..4].try_into().unwrap(),
            other => panic!("no pixels: {other:?}"),
        }
    }

    #[cfg(test)]
    pub fn size(&self) -> (u32, u32) {
        match &self.shown {
            Shown::Rgba { w, h, .. } | Shown::File { w, h, .. } => (*w, *h),
            other => panic!("no size: {other:?}"),
        }
    }

    #[cfg(test)]
    pub fn get(&self, k: &str) -> Option<&str> {
        self.facts.iter().find(|f| f.0 == k).map(|f| f.1.as_str())
    }
}

pub fn cut() -> String {
    "the file is cut".into()
}

/// `n` bytes at `i`, or the file is cut.
pub fn at(b: &[u8], i: usize, n: usize) -> Result<&[u8], String> {
    b.get(i..i.checked_add(n).ok_or_else(cut)?).ok_or_else(cut)
}

pub fn u8at(b: &[u8], i: usize) -> Result<usize, String> {
    b.get(i).map(|v| *v as usize).ok_or_else(cut)
}

pub fn be16(b: &[u8], i: usize) -> Result<usize, String> {
    at(b, i, 2).map(|s| u16::from_be_bytes([s[0], s[1]]) as usize)
}

pub fn le16(b: &[u8], i: usize) -> Result<usize, String> {
    at(b, i, 2).map(|s| u16::from_le_bytes([s[0], s[1]]) as usize)
}

pub fn be32(b: &[u8], i: usize) -> Result<usize, String> {
    at(b, i, 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize)
}

pub fn le32(b: &[u8], i: usize) -> Result<usize, String> {
    at(b, i, 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
}

/// 16 or 32 bits in the file's own byte order.
pub fn u16e(b: &[u8], i: usize, little: bool) -> Result<usize, String> {
    if little { le16(b, i) } else { be16(b, i) }
}

pub fn u32e(b: &[u8], i: usize, little: bool) -> Result<usize, String> {
    if little { le32(b, i) } else { be32(b, i) }
}

/// The byte at `i`, 0 past the end: pixel data that stops early leaves
/// the rest of its picture black, never a refusal.
pub fn px8(b: &[u8], i: usize) -> u8 {
    b.get(i).copied().unwrap_or(0)
}

/// A picture's size, checked before anything is allocated for it.
pub fn dims(w: usize, h: usize) -> Result<(usize, usize), String> {
    if w == 0 || h == 0 {
        return Err(format!("its size is {w} × {h}: no picture"));
    }
    if (w as u64).saturating_mul(h as u64) > PIXEL_CAP {
        return Err(format!("{w} × {h} is past the {} MP pixel cap", PIXEL_CAP / 1_000_000));
    }
    Ok((w, h))
}

/// An opaque black canvas of `w` × `h` (alpha 255, colour 0).
pub fn canvas(w: usize, h: usize) -> Vec<u8> {
    let mut px = vec![0u8; w * h * 4];
    px.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    px
}

/// PackBits from `b[*i..]` into `out`: a count byte, then that many
/// bytes as they are, or one byte that many times. Stops when `out` is
/// full or the bytes end; `i` is left past what was read.
pub fn packbits(b: &[u8], i: &mut usize, out: &mut [u8]) {
    let mut to = 0;
    while to < out.len() && *i < b.len() {
        let n = b[*i] as i8;
        *i += 1;
        if n >= 0 {
            let len = n as usize + 1;
            for k in 0..len.min(out.len() - to) {
                out[to + k] = px8(b, *i + k);
            }
            *i += len;
            to += len.min(out.len() - to);
        } else if n != -128 {
            let end = (to + (1 - n as isize) as usize).min(out.len());
            out[to..end].fill(px8(b, *i));
            *i += 1;
            to = end;
        }
    }
}

/// Bit `x` of a row of bits, the first pixel in each byte's top bit.
pub fn bit(row: &[u8], x: usize) -> u8 {
    px8(row, x / 8) >> (7 - x % 8) & 1
}

/// A value of `bits` bits spread over 0..=255.
pub fn scale(v: usize, bits: u32) -> u8 {
    if bits == 0 || bits > 31 {
        return 0;
    }
    let max = (1usize << bits) - 1;
    ((v.min(max) * 255 + max / 2) / max) as u8
}

/// A float sample (1.0 is white) as 8 bits, clamped: no tone mapping.
pub fn unit(v: f32) -> u8 {
    if v.is_nan() { 0 } else { (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 }
}

/// A NUL-ended (or whole) run of bytes as text, trimmed.
pub fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or_default()).trim().to_string()
}

/// `src` over `dst`, both straight RGBA, `src`'s alpha scaled by
/// `opacity` (0..=255).
pub fn over(dst: &mut [u8], src: [u8; 4], opacity: u32) {
    let a = src[3] as u32 * opacity / 255;
    if a == 0 {
        return;
    }
    let da = dst[3] as u32;
    let out = a + da * (255 - a) / 255;
    for c in 0..3 {
        dst[c] = ((src[c] as u32 * a + dst[c] as u32 * da * (255 - a) / 255) / out.max(1)) as u8;
    }
    dst[3] = out as u8;
}

/// The name an ICC colour profile gives itself: its `desc` tag, in
/// either of the two forms profiles write it (plain text, or a table of
/// UTF-16 strings by language — the first is taken).
pub fn icc_name(p: &[u8]) -> Option<String> {
    let n = be32(p, 128).ok()?.min(256);
    let tag = (0..n).map(|i| 132 + i * 12).find(|e| p.get(*e..*e + 4) == Some(b"desc"))?;
    let t = at(p, be32(p, tag + 4).ok()?, be32(p, tag + 8).ok()?).ok()?;
    let name = match t.get(..4)? {
        b"desc" => text(at(t, 12, be32(t, 8).ok()?).ok()?),
        b"mluc" => {
            let s = at(t, be32(t, 24).ok()?, be32(t, 20).ok()?).ok()?;
            char::decode_utf16(s.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)))
                .filter_map(Result::ok)
                .collect::<String>()
                .trim_matches('\0')
                .trim()
                .to_string()
        }
        _ => return None,
    };
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packbits_stops_at_either_end() {
        let mut out = [9u8; 5];
        let mut i = 0;
        packbits(&[1, 7, 8, 0xfe, 3], &mut i, &mut out);
        assert_eq!((out, i), ([7, 8, 3, 3, 3], 5));
        // A run past the row is cut to it; bytes that end leave the rest.
        let mut out = [9u8; 2];
        packbits(&[0x81, 4], &mut 0, &mut out);
        assert_eq!(out, [4, 4]);
        let mut out = [9u8; 3];
        packbits(&[5, 1], &mut 0, &mut out);
        assert_eq!(out, [1, 0, 0]);
    }

    #[test]
    fn a_colour_profile_names_itself() {
        let profile = |tag: &[u8]| {
            let mut p = vec![0u8; 128];
            p.extend([0, 0, 0, 1]);
            p.extend(b"desc");
            p.extend(144u32.to_be_bytes());
            p.extend((tag.len() as u32).to_be_bytes());
            p.extend(tag);
            p
        };
        let old = profile(b"desc\0\0\0\0\0\0\0\x05sRGB\0");
        assert_eq!(icc_name(&old).as_deref(), Some("sRGB"));
        let new = profile(b"mluc\0\0\0\0\0\0\0\x01\0\0\0\x0cenUS\0\0\0\x04\0\0\0\x1c\0P\x003");
        assert_eq!(icc_name(&new).as_deref(), Some("P3"));
        for end in 0..new.len() {
            icc_name(&new[..end]);
        }
    }

    #[test]
    fn sizes_and_samples_are_bounded() {
        assert!(dims(0, 4).is_err());
        assert!(dims(100_000, 100_000).unwrap_err().contains("pixel cap"));
        assert_eq!(dims(3, 2), Ok((3, 2)));
        assert_eq!((scale(31, 5), scale(0, 5), scale(1, 1), scale(1023, 10)), (255, 0, 255, 255));
        assert_eq!((unit(2.0), unit(-1.0), unit(f32::NAN), unit(0.5)), (255, 0, 0, 128));
        assert!(at(&[1, 2], usize::MAX, 2).is_err());
        let mut px = [0, 0, 0, 255];
        over(&mut px, [255, 255, 255, 255], 128);
        assert_eq!(px, [128, 128, 128, 255]);
    }
}
