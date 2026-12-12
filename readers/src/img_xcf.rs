//! GIMP's own format, flattened here: every visible layer, bottom to
//! top, at its place, through its mask, at its opacity. Tiles raw,
//! run-length or zlib; RGB, grey or indexed; any precision. A layer whose
//! blend mode is not "normal" is laid on as normal, and the view says so.

use crate::img_pic::*;

/// What a sample is, from the file's precision code.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Precision {
    /// Bytes a sample.
    bytes: usize,
    float: bool,
    /// Linear light (else the display's curve already).
    linear: bool,
}

impl Precision {
    fn of(version: usize, code: usize) -> Option<Precision> {
        let p = |bytes, float, linear| Some(Precision { bytes, float, linear });
        match (version, code) {
            (..=3, _) => p(1, false, false),
            // Versions 4 to 6 numbered the five kinds they had.
            (4..=6, 0) => p(1, false, false),
            (4..=6, 1) => p(2, false, false),
            (4..=6, 2) => p(4, false, true),
            (4..=6, 3) => p(2, true, true),
            (4..=6, 4) => p(4, true, true),
            (7.., 100..=799) => {
                let linear = code.is_multiple_of(100);
                match code / 100 {
                    1 => p(1, false, linear),
                    2 => p(2, false, linear),
                    3 => p(4, false, linear),
                    5 => p(2, true, linear),
                    6 => p(4, true, linear),
                    7 => p(8, true, linear),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn name(&self) -> String {
        format!(
            "{}-bit {}{}",
            self.bytes * 8,
            if self.float { "float" } else { "integer" },
            if self.linear { ", linear light" } else { "" }
        )
    }

    /// One big-endian sample as 0.0..=1.0.
    fn value(&self, s: &[u8]) -> f32 {
        match (self.bytes, self.float) {
            (1, _) => s[0] as f32 / 255.0,
            (2, false) => u16::from_be_bytes([s[0], s[1]]) as f32 / 65535.0,
            (4, false) => (u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as f64 / u32::MAX as f64) as f32,
            (2, true) => half(u16::from_be_bytes([s[0], s[1]])),
            (4, true) => f32::from_be_bytes([s[0], s[1], s[2], s[3]]),
            _ => f64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]) as f32,
        }
    }
}

/// A half float's value.
fn half(v: u16) -> f32 {
    let (exp, frac) = ((v >> 10 & 31) as i32, (v & 0x3ff) as f32);
    let m = match exp {
        0 => frac / 1024.0 * 2f32.powi(-14),
        31 => f32::INFINITY,
        e => (1.0 + frac / 1024.0) * 2f32.powi(e - 15),
    };
    if v >> 15 == 1 { -m } else { m }
}

/// Linear light to the display's curve (sRGB), and back.
fn to_display(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn to_linear(v: f32) -> f32 {
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// The file being read: its bytes and how it writes pointers and tiles.
struct File<'a> {
    b: &'a [u8],
    /// Version 11 on: 64-bit pointers.
    wide: bool,
    compression: usize,
    precision: Precision,
}

impl<'a> File<'a> {
    fn pointer(&self, i: &mut usize) -> Result<usize, String> {
        let at = *i;
        *i += if self.wide { 8 } else { 4 };
        if self.wide {
            // No file here is past 2 GB: the high half must be zero.
            if be32(self.b, at)? != 0 {
                return Err("an offset is past the file".into());
            }
            be32(self.b, at + 4)
        } else {
            be32(self.b, at)
        }
    }

    /// The properties at `i`: `(kind, payload)` to the end mark.
    fn properties(&self, i: &mut usize) -> Result<Vec<(usize, &'a [u8])>, String> {
        let b: &'a [u8] = self.b;
        let mut out = Vec::new();
        while out.len() < 4096 {
            let (kind, len) = (be32(b, *i)?, be32(b, *i + 4)?);
            let data = at(b, *i + 8, len)?;
            *i += 8 + len;
            if kind == 0 {
                break;
            }
            out.push((kind, data));
        }
        Ok(out)
    }

    /// A length-prefixed, NUL-ended name at `i`.
    fn name(&self, i: &mut usize) -> Result<String, String> {
        let len = be32(self.b, *i)?;
        let name = text(at(self.b, *i + 4, len)?);
        *i += 4 + len;
        Ok(name)
    }

    /// A hierarchy's first level, its 64 × 64 tiles laid into one buffer
    /// of `channels` values a pixel, each 0.0..=1.0 as stored.
    fn pixels(&self, hierarchy: usize) -> Result<(usize, usize, usize, Vec<f32>), String> {
        let b = self.b;
        let (w, h, bpp) = (be32(b, hierarchy)?, be32(b, hierarchy + 4)?, be32(b, hierarchy + 8)?);
        let (w, h) = dims(w, h)?;
        let bytes = self.precision.bytes;
        if bpp == 0 || bpp % bytes != 0 || bpp / bytes > 4 {
            return Err(format!("a layer of {bpp} bytes a pixel does not fit its precision"));
        }
        let channels = bpp / bytes;
        let mut i = hierarchy + 12;
        let level = self.pointer(&mut i)?;
        let mut tiles = level + 8;
        let mut out = vec![0f32; w * h * channels];
        let mut tile = vec![0u8; 64 * 64 * bpp];
        for ty in 0..h.div_ceil(64) {
            for tx in 0..w.div_ceil(64) {
                let at = self.pointer(&mut tiles)?;
                if at == 0 {
                    return Err(cut());
                }
                let (tw, th) = ((w - tx * 64).min(64), (h - ty * 64).min(64));
                let n = tw * th;
                let tile = &mut tile[..n * bpp];
                match self.compression {
                    0 => tile.iter_mut().enumerate().for_each(|(k, v)| *v = px8(b, at + k)),
                    1 => rle(b, at, tile, n, bpp),
                    2 => {
                        use std::io::Read as _;
                        let packed = b.get(at..).ok_or_else(cut)?;
                        let mut z = flate2::read::ZlibDecoder::new(packed).take((n * bpp) as u64);
                        let mut raw = Vec::with_capacity(n * bpp);
                        z.read_to_end(&mut raw).map_err(|e| format!("a tile does not unzip: {e}"))?;
                        tile.iter_mut().enumerate().for_each(|(k, v)| *v = px8(&raw, k));
                    }
                    c => return Err(format!("its tile compression ({c}) is not one this reader opens")),
                }
                for y in 0..th {
                    for x in 0..tw {
                        for c in 0..channels {
                            // Run-length tiles keep each byte of a pixel in
                            // a plane of its own; the others are woven.
                            let mut sample = [0u8; 8];
                            for (k, v) in sample.iter_mut().enumerate().take(bytes) {
                                let byte = c * bytes + k;
                                *v = tile[if self.compression == 1 {
                                    byte * n + y * tw + x
                                } else {
                                    (y * tw + x) * bpp + byte
                                }];
                            }
                            out[((ty * 64 + y) * w + tx * 64 + x) * channels + c] =
                                self.precision.value(&sample[..bytes]);
                        }
                    }
                }
            }
        }
        Ok((w, h, channels, out))
    }
}

/// One run-length tile: for each of `bpp` byte planes, runs until `n`
/// bytes are made. A count under 128 repeats the next byte (count + 1
/// times), one over it copies (256 - count) bytes; 127 and 128 mean a
/// 16-bit count follows.
fn rle(b: &[u8], mut i: usize, tile: &mut [u8], n: usize, bpp: usize) {
    for plane in tile.chunks_mut(n).take(bpp) {
        let mut to = 0;
        while to < n && i < b.len() {
            let code = b[i] as usize;
            i += 1;
            let (mut count, copy) = if code >= 128 { (256 - code, true) } else { (code + 1, false) };
            if count == 128 {
                count = (px8(b, i) as usize) << 8 | px8(b, i + 1) as usize;
                i += 2;
            }
            let end = (to + count).min(n);
            if copy {
                plane[to..end].iter_mut().enumerate().for_each(|(k, v)| *v = px8(b, i + k));
                i += count;
            } else {
                plane[to..end].fill(px8(b, i));
                i += 1;
            }
            to = end;
        }
    }
}

/// Flatten a GIMP image.
pub fn xcf(b: &[u8]) -> Res {
    if !b.starts_with(b"gimp xcf ") {
        return Err("not a GIMP image".into());
    }
    let version = match at(b, 9, 5)? {
        b"file\0" => 0,
        [b'v', a, b, c, 0] => text(&[*a, *b, *c]).parse::<usize>().map_err(|_| "its version is not a number")?,
        _ => return Err("its version is not one this reader knows".into()),
    };
    let (w, h, base) = (be32(b, 14)?, be32(b, 18)?, be32(b, 22)?);
    let (w, h) = dims(w, h)?;
    let mut i = 26;
    let code = if version >= 4 { (be32(b, i)?, i += 4).0 } else { 0 };
    let precision =
        Precision::of(version, code).ok_or_else(|| format!("its precision ({code}) is not one this reader knows"))?;
    let mut file = File { b, wide: version >= 11, compression: 0, precision };
    let mut palette: &[u8] = &[];
    for (kind, data) in file.properties(&mut i)? {
        match kind {
            1 => palette = data.get(4..).unwrap_or_default(),
            17 => file.compression = px8(data, 0) as usize,
            _ => {}
        }
    }
    let mut layers = Vec::new();
    while layers.len() < 4096 {
        match file.pointer(&mut i)? {
            0 => break,
            at => layers.push(at),
        }
    }
    // The canvas: straight RGBA, colour on the display's curve.
    let mut canvas = vec![0f32; w * h * 4];
    let (mut drawn, mut hidden, mut modes) = (0, 0, Vec::new());
    for layer in layers.iter().rev() {
        let mut i = *layer;
        let (lw, lh, kind) = (be32(b, i)?, be32(b, i + 4)?, be32(b, i + 8)?);
        i += 12;
        file.name(&mut i)?;
        let (mut opacity, mut visible, mut mode, mut masked, mut nested, mut floating) =
            (1.0f32, true, 0, false, false, false);
        let (mut ox, mut oy) = (0i64, 0i64);
        for (prop, data) in file.properties(&mut i)? {
            let n = be32(data, 0).unwrap_or(0);
            match prop {
                5 => floating = true,
                6 => opacity = n.min(255) as f32 / 255.0,
                33 => opacity = f32::from_bits(n as u32).clamp(0.0, 1.0),
                7 => mode = n,
                8 => visible = n != 0,
                11 => masked = n != 0,
                15 => (ox, oy) = (n as u32 as i32 as i64, be32(data, 4).unwrap_or(0) as u32 as i32 as i64),
                // A layer inside a group: the group's own pixels hold it.
                30 => nested = data.len() > 4,
                _ => {}
            }
        }
        if nested || floating {
            continue;
        }
        if !visible {
            hidden += 1;
            continue;
        }
        let hierarchy = file.pointer(&mut i)?;
        let mask = file.pointer(&mut i)?;
        dims(lw.max(1), lh.max(1))?;
        let (pw, ph, channels, px) = file.pixels(hierarchy)?;
        let mask = if masked && mask != 0 {
            // A channel: its size, its name, its properties, its pixels.
            let mut m = mask + 8;
            file.name(&mut m)?;
            file.properties(&mut m)?;
            Some(file.pixels(file.pointer(&mut m)?)?)
        } else {
            None
        };
        // 0 is the old normal mode, 28 the new one. The old modes (to 22)
        // blend on the display's curve, the new ones in linear light.
        if !matches!(mode, 0 | 28) && !modes.contains(&mode) {
            modes.push(mode);
        }
        let linear = mode > 22;
        let alpha_at = if kind % 2 == 1 { Some(channels - 1) } else { None };
        for y in 0..ph {
            let cy = oy + y as i64;
            if cy < 0 || cy >= h as i64 {
                continue;
            }
            for x in 0..pw {
                let cx = ox + x as i64;
                if cx < 0 || cx >= w as i64 {
                    continue;
                }
                let s = &px[(y * pw + x) * channels..][..channels];
                let mut a = alpha_at.map_or(1.0, |c| s[c]) * opacity;
                if let Some((mw, mh, mc, m)) = &mask {
                    a *= if x < *mw && y < *mh { m[(y * mw + x) * mc] } else { 0.0 };
                }
                if a <= 0.0 {
                    continue;
                }
                // The layer's colour, on the display's curve.
                let show = |v: f32| if precision.linear { to_display(v.clamp(0.0, 1.0)) } else { v.clamp(0.0, 1.0) };
                let rgb = match base {
                    0 => [show(s[0]), show(s[1]), show(s[2])],
                    1 => [show(s[0]); 3],
                    _ => {
                        let at = (s[0] * 255.0 + 0.5) as usize * 3;
                        [0, 1, 2].map(|c| px8(palette, at + c) as f32 / 255.0)
                    }
                };
                let d = &mut canvas[(cy as usize * w + cx as usize) * 4..][..4];
                let out = a + d[3] * (1.0 - a);
                for c in 0..3 {
                    let (sc, dc) = if linear { (to_linear(rgb[c]), to_linear(d[c])) } else { (rgb[c], d[c]) };
                    let v = (sc * a + dc * d[3] * (1.0 - a)) / out;
                    d[c] = if linear { to_display(v) } else { v };
                }
                d[3] = out;
            }
        }
        drawn += 1;
    }
    let px = canvas.iter().map(|v| unit(*v)).collect();
    let mut pic = Pic::rgba(w, h, px)
        .fact("colour", ["RGB", "greyscale", "indexed"].get(base).copied().unwrap_or("unknown"))
        .fact("precision", precision.name())
        .fact("layers", layers.len().to_string())
        .fact("compression", ["none", "run-length", "zlib"].get(file.compression).copied().unwrap_or("unknown"))
        .fact("version", version.to_string());
    if base == 2 {
        pic = pic.fact("palette", format!("{} colours", palette.len() / 3));
    }
    pic = pic.note(format!("flattened here from {drawn} of its {} layers", layers.len()));
    if hidden > 0 {
        pic = pic.note(format!("{hidden} hidden layers are left out"));
    }
    if !modes.is_empty() {
        modes.sort_unstable();
        let list = modes.iter().map(|m| m.to_string()).collect::<Vec<_>>().join(", ");
        pic = pic.note(format!("layers with blend modes other than normal (mode {list}) are laid on as normal"));
    }
    Ok(pic)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A version 1 image of 2 × 1: layers of (type, opacity, visible,
    /// x offset, bytes a pixel, run-length tile).
    #[allow(clippy::type_complexity)]
    fn image(layers: &[(u32, u32, bool, i32, u32, &[u8])]) -> Vec<u8> {
        let be = |n: u32| n.to_be_bytes();
        let mut b = b"gimp xcf v001\0".to_vec();
        for n in [2, 1, 0, 17, 1] {
            b.extend(be(n));
        }
        b.extend([1, 0, 0, 0, 0, 0, 0, 0, 0]); // compression: run-length; end
        let table = b.len();
        b.resize(table + (layers.len() + 2) * 4, 0);
        for (n, (kind, opacity, visible, x, bpp, tile)) in layers.iter().enumerate() {
            let at = b.len() as u32;
            b[table + n * 4..][..4].copy_from_slice(&be(at));
            for v in [2, 1, *kind, 2] {
                b.extend(be(v));
            }
            b.extend(b"L\0");
            for v in [6, 4, *opacity, 8, 4, u32::from(*visible), 15, 8, *x as u32, 0, 0, 0] {
                b.extend(be(v));
            }
            let hierarchy = b.len() as u32 + 8;
            for v in [hierarchy, 0, 2, 1, *bpp, hierarchy + 20, 0, 2, 1, hierarchy + 36, 0] {
                b.extend(be(v));
            }
            b.extend(*tile);
        }
        b
    }

    #[test]
    fn layers_are_laid_bottom_to_top_at_their_place() {
        // The top layer (first) is one green pixel wide at x = 1; under
        // it, a red and blue RGB layer; a hidden white one is left out.
        let top = [1u8, 0, 1, 255, 1, 0, 1, 255];
        let bottom = [254u8, 255, 0, 1, 0, 254, 0, 255];
        let hidden = [1u8, 255, 1, 255, 1, 255];
        let b = image(&[(1, 255, true, 1, 4, &top), (0, 255, false, 0, 3, &hidden), (0, 255, true, 0, 3, &bottom)]);
        let pic = xcf(&b).unwrap();
        assert_eq!(pic.size(), (2, 1));
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [[255, 0, 0, 255], [0, 255, 0, 255]]);
        assert_eq!((pic.get("layers"), pic.get("compression")), (Some("3"), Some("run-length")));
        assert!(pic.notes.iter().any(|n| n.contains("1 hidden")), "{:?}", pic.notes);
        // Half opacity over nothing: the colour, half see-through.
        let b = image(&[(0, 128, true, 0, 3, &bottom)]);
        assert_eq!(xcf(&b).unwrap().px(0, 0), [255, 0, 0, 128]);
        for end in 0..b.len() {
            _ = xcf(&b[..end]);
        }
        for at in 14..b.len() {
            let mut bad = b.clone();
            bad[at] = 0xff;
            _ = xcf(&bad);
        }
    }

    #[test]
    fn zlib_and_raw_tiles_are_woven_pixels() {
        use std::io::Write as _;
        let pixels = [255u8, 0, 0, 0, 0, 255];
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&pixels).unwrap();
        let zipped = z.finish().unwrap();
        for (compression, tile) in [(0u8, &pixels[..]), (2, &zipped[..])] {
            let mut b = image(&[(0, 255, true, 0, 3, tile)]);
            b[34] = compression;
            let pic = xcf(&b).unwrap();
            assert_eq!([pic.px(0, 0), pic.px(1, 0)], [[255, 0, 0, 255], [0, 0, 255, 255]], "{compression}");
        }
        let mut b = image(&[(0, 255, true, 0, 3, &pixels)]);
        b[34] = 9;
        assert!(xcf(&b).unwrap_err().contains("compression (9)"));
    }

    #[test]
    fn run_length_tiles_have_long_runs_and_precisions_have_names() {
        // A run of 300 (127: a 16-bit count follows), then 2 copied.
        let mut tile = vec![0u8; 302];
        rle(&[127, 1, 44, 7, 254, 8, 9], 0, &mut tile, 302, 1);
        assert_eq!((tile[0], tile[299], tile[300], tile[301]), (7, 7, 8, 9));
        assert_eq!(Precision::of(12, 150).unwrap().name(), "8-bit integer");
        assert_eq!(Precision::of(12, 600).unwrap().name(), "32-bit float, linear light");
        assert_eq!(Precision::of(12, 250).unwrap().value(&[0x80, 0]), 32768.0 / 65535.0);
        assert!(Precision::of(12, 400).is_none());
        assert!((to_display(to_linear(0.5)) - 0.5).abs() < 1e-5);
    }
}
