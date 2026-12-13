//! FITS tile-compressed images: a binary table whose rows are the
//! image's tiles, each packed by Rice coding, gzip or the IRAF pixel
//! list, and — for a float image — quantized to integers with a dither
//! that is taken back out. The first plane is unpacked to its values.

use crate::astro::{Hdu, bin_form};
use crate::plot::rd;

/// The most pixels one plane is unpacked to.
const PIXEL_CAP: usize = 1 << 26;

/// Bits read from the most significant end of each byte.
struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let v = self.b.get(self.at / 8)? >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(u32::from(v))
    }

    fn take(&mut self, n: usize) -> Option<u32> {
        (0..n).try_fold(0u32, |v, _| Some(v << 1 | self.bit()?))
    }
}

/// A Rice-coded tile of `n` pixels of `bytepix` bytes, coded in blocks
/// of `block`: the first pixel as it is, then the differences.
pub(crate) fn rice(c: &[u8], n: usize, bytepix: usize, block: usize) -> Option<Vec<i32>> {
    let (fsbits, fsmax, width) = match bytepix {
        1 => (3, 6, 8),
        2 => (4, 14, 16),
        4 => (5, 25, 32),
        _ => return None,
    };
    let mut last = c.get(..bytepix)?.iter().fold(0u32, |v, b| v << 8 | u32::from(*b));
    let mut bits = Bits { b: c.get(bytepix..)?, at: 0 };
    // A value keeps the sign its width gives it.
    let signed = |v: u32| match bytepix {
        1 => i32::from(v as u8),
        2 => i32::from(v as u16 as i16),
        _ => v as i32,
    };
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let fs = bits.take(fsbits)? as i32 - 1;
        for _ in 0..block.max(1).min(n - out.len()) {
            let diff = match fs {
                f if f < 0 => 0,
                f if f == fsmax => bits.take(width)?,
                f => {
                    let mut zeros = 0u32;
                    while bits.bit()? == 0 {
                        zeros += 1;
                    }
                    zeros.checked_shl(f as u32)? | bits.take(f as usize)?
                }
            };
            // Differences are folded: even ones are positive, odd negative.
            let diff = if diff & 1 == 1 { !(diff >> 1) } else { diff >> 1 };
            last = last.wrapping_add(diff);
            out.push(signed(last));
        }
    }
    Some(out)
}

/// An IRAF pixel list of 16-bit words unpacked to `n` pixels.
pub(crate) fn plio(c: &[u8], n: usize) -> Option<Vec<i32>> {
    let word = |i: usize| rd::i16(c, 2 * i, false).map(i32::from);
    // The list's length and first instruction: an old header, or a new.
    let (len, first) = if word(2)? > 0 {
        (word(2)? as usize, 3)
    } else {
        ((word(4)? as usize) << 15 | word(3)? as usize, word(1)? as usize)
    };
    let mut out = Vec::with_capacity(n);
    let (mut value, mut at) = (1i32, first);
    while at < len.min(c.len() / 2) && out.len() < n {
        let w = word(at)? as u16;
        let (op, data) = (w >> 12, i32::from(w & 0xfff));
        at += 1;
        match op {
            // A run of zeros, of the value, or of zeros that ends in it.
            0 | 4 | 5 => {
                let run = (data as usize).min(n - out.len());
                out.extend(std::iter::repeat_n(if op == 4 { value } else { 0 }, run));
                if op == 5 && run == data as usize && run > 0 {
                    *out.last_mut()? = value;
                }
            }
            1 => {
                value = word(at)? << 12 | data;
                at += 1;
            }
            2 => value += data,
            3 => value -= data,
            6 | 7 => {
                value += if op == 6 { data } else { -data };
                out.push(value);
            }
            _ => return None,
        }
    }
    out.resize(n, 0);
    Some(out)
}

/// The standard's 10 000 random numbers a dither is drawn from.
fn randoms() -> Vec<f32> {
    let (a, m) = (16_807.0f64, 2_147_483_647.0f64);
    let mut seed = 1.0f64;
    (0..10_000)
        .map(|_| {
            let t = a * seed;
            seed = t - m * (t / m).floor();
            (seed / m) as f32
        })
        .collect()
}

/// How a tile's numbers are packed.
#[derive(Clone, Copy, PartialEq)]
enum Packing {
    Rice,
    Gzip { shuffled: bool },
    Plio,
}

/// A tile-compressed image's first plane: its width, height, planes and
/// values (NaN where blank), row by row from the first. `Err` says why
/// it is not unpacked.
pub(crate) fn plane(h: &Hdu, b: &[u8]) -> Result<(usize, usize, u64, Vec<f64>), String> {
    let int = |k: &str| h.int(k);
    let axes: Vec<usize> = (1..=int("ZNAXIS").unwrap_or(0).clamp(0, 9))
        .map(|i| int(&format!("ZNAXIS{i}")).unwrap_or(0).max(0) as usize)
        .collect();
    let (Some(&w), false) = (axes.first(), axes.contains(&0)) else { return Err("it names no axes".into()) };
    let hgt = axes.get(1).copied().unwrap_or(1);
    if w.checked_mul(hgt).is_none_or(|n| n > PIXEL_CAP) {
        return Err("its plane is too large to unpack".into());
    }
    let kind = h.get("ZCMPTYPE").unwrap_or("").trim().to_string();
    let packing = match kind.as_str() {
        "RICE_1" | "RICE_ONE" => Packing::Rice,
        "GZIP_1" => Packing::Gzip { shuffled: false },
        "GZIP_2" => Packing::Gzip { shuffled: true },
        "PLIO_1" => Packing::Plio,
        other => return Err(format!("{other} is not a packing this reader undoes")),
    };
    let zbitpix = int("ZBITPIX").unwrap_or(0);
    // A parameter of the packing, by its name.
    let param = |name: &str| {
        (1..=9)
            .find(|i| h.get(&format!("ZNAME{i}")).is_some_and(|n| n.trim() == name))
            .and_then(|i| int(&format!("ZVAL{i}")))
    };
    let (block, bytepix) =
        (param("BLOCKSIZE").unwrap_or(32).clamp(1, 1 << 16) as usize, param("BYTEPIX").unwrap_or(4) as usize);
    // A tile's size along each axis: a row of the image unless said.
    let tile: Vec<usize> = axes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            int(&format!("ZTILE{}", i + 1)).map_or(if i == 0 { *n } else { 1 }, |t| t.clamp(1, *n as i64) as usize)
        })
        .collect();
    let (tw, th) = (tile[0], tile.get(1).copied().unwrap_or(1));
    let (across, down) = (w.div_ceil(tw), hgt.div_ceil(th));
    // The table: its columns by name, its rows, then the heap.
    let (row_len, rows) = (int("NAXIS1").unwrap_or(0).max(0) as usize, int("NAXIS2").unwrap_or(0).max(0) as usize);
    let mut columns: Vec<(String, usize, char, char)> = Vec::new();
    let mut at = 0usize;
    for i in 1..=int("TFIELDS").unwrap_or(0).clamp(0, 999) {
        let form = h.get(&format!("TFORM{i}")).unwrap_or("").trim().to_string();
        let (code, _, width) = bin_form(&form).ok_or("its table has a column this reader cannot place")?;
        // The type of a variable array's elements follows its `P` or `Q`.
        let of = form.chars().skip_while(|c| !matches!(c, 'P' | 'Q')).nth(1).unwrap_or(code);
        columns.push((h.get(&format!("TTYPE{i}")).unwrap_or("").trim().to_string(), at, code, of));
        at += width;
    }
    let table = b.get(h.data..).unwrap_or_default();
    let heap = int("THEAP").map_or(row_len.saturating_mul(rows), |t| t.max(0) as usize);
    let column = |name: &str| columns.iter().find(|c| c.0 == name);
    // A row's variable array: its bytes in the heap, and its elements' type.
    let array = |row: usize, name: &str| -> Option<(&[u8], char)> {
        let (_, at, code, of) = column(name)?;
        let cell = row.checked_mul(row_len)?.checked_add(*at)?;
        let (count, offset) = match code {
            'P' => (rd::u32(table, cell, false)? as usize, rd::u32(table, cell + 4, false)? as usize),
            'Q' => (rd::u64(table, cell, false)? as usize, rd::u64(table, cell + 8, false)? as usize),
            _ => return None,
        };
        let size = if *of == 'I' { 2 } else { 1 };
        Some((rd::bytes(table, heap.checked_add(offset)?, count.checked_mul(size)?)?, *of))
    };
    let real = |row: usize, name: &str| -> Option<f64> {
        match column(name) {
            Some((_, at, 'D', _)) => rd::f64(table, row * row_len + at, false),
            Some((_, at, 'E', _)) => rd::f32(table, row * row_len + at, false).map(f64::from),
            Some((_, at, 'J', _)) => rd::i32(table, row * row_len + at, false).map(f64::from),
            _ => h.real(name),
        }
    };
    let float = zbitpix < 0;
    let method = h.get("ZQUANTIZ").unwrap_or("").trim().to_string();
    let dithered = float && method.starts_with("SUBTRACTIVE_DITHER");
    let randoms = if dithered { randoms() } else { Vec::new() };
    let seed = int("ZDITHER0").unwrap_or(1).max(1) as usize;
    let (bzero, bscale) = (h.real("BZERO").unwrap_or(0.0), h.real("BSCALE").unwrap_or(1.0));
    let inflate = |c: &[u8], cap: usize| crate::sci::gunzip(c, cap).0;
    let mut out = vec![f64::NAN; w * hgt];
    // The first plane's tiles are the first `across × down` rows.
    for t in 0..(across * down).min(rows) {
        let (tx, ty) = (t % across, t / across);
        let (cw, ch) = (tw.min(w - tx * tw), th.min(hgt - ty * th));
        // A tile deeper than one plane holds the first plane first.
        let n = cw * ch;
        let whole = tile.iter().skip(2).product::<usize>().saturating_mul(n).min(PIXEL_CAP);
        let mut put = |i: usize, v: f64| out[(ty * th + i / cw) * w + tx * tw + i % cw] = v;
        let Some((c, of)) = array(t, "COMPRESSED_DATA").filter(|(c, _)| !c.is_empty()) else {
            // A float tile that would not quantize is gzipped as it is.
            if let Some((c, _)) = array(t, "GZIP_COMPRESSED_DATA").filter(|(c, _)| !c.is_empty()) {
                let size = (zbitpix.unsigned_abs() / 8) as usize;
                let raw = inflate(c, whole * size);
                for i in 0..n {
                    let v = match zbitpix {
                        -32 => rd::f32(&raw, i * 4, false).map(f64::from),
                        -64 => rd::f64(&raw, i * 8, false),
                        16 => rd::i16(&raw, i * 2, false).map(f64::from),
                        32 => rd::i32(&raw, i * 4, false).map(f64::from),
                        _ => rd::u8(&raw, i).map(f64::from),
                    };
                    put(i, v.unwrap_or(f64::NAN));
                }
            }
            continue;
        };
        // The tile's integers (or, gzipped and not quantized, its floats).
        let plain_float = float && method == "NONE";
        let ints: Vec<f64> = match packing {
            Packing::Rice => rice(c, whole, bytepix, block)
                .ok_or("a Rice-coded tile does not unpack")?
                .into_iter()
                .map(f64::from)
                .collect(),
            Packing::Plio if of == 'I' => {
                plio(c, whole).ok_or("a pixel-list tile does not unpack")?.into_iter().map(f64::from).collect()
            }
            Packing::Plio => return Err("its pixel lists are not 16-bit words".into()),
            Packing::Gzip { shuffled } => {
                // A writer may widen 16-bit pixels to 32: what inflates
                // says how wide a sample is.
                let mut raw = inflate(c, whole.saturating_mul(8));
                let said = if float && !plain_float { 4 } else { (zbitpix.unsigned_abs() / 8) as usize };
                let size = match raw.len() / whole.max(1) {
                    wide @ (1 | 2 | 4 | 8) if raw.len() == wide * whole => wide,
                    _ => said.max(1),
                };
                if shuffled {
                    // Every sample's first bytes, then its second: woven back.
                    let count = raw.len() / size;
                    raw = (0..count * size).map(|i| raw[i % size * count + i / size]).collect();
                }
                (0..raw.len() / size.max(1))
                    .map(|i| {
                        match (size, plain_float) {
                            (4, true) => rd::f32(&raw, i * 4, false).map(f64::from),
                            (8, true) => rd::f64(&raw, i * 8, false),
                            (1, _) => rd::u8(&raw, i).map(f64::from),
                            (2, _) => rd::i16(&raw, i * 2, false).map(f64::from),
                            (4, _) => rd::i32(&raw, i * 4, false).map(f64::from),
                            _ => rd::i64(&raw, i * 8, false).map(|v| v as f64),
                        }
                        .unwrap_or(f64::NAN)
                    })
                    .collect()
            }
        };
        if float && !plain_float {
            // Quantized: integer × scale + zero, the dither taken back out.
            let (scale, zero) = (real(t, "ZSCALE").unwrap_or(1.0), real(t, "ZZERO").unwrap_or(0.0));
            let blank = real(t, "ZBLANK");
            let mut i0 = (seed - 1 + t) % 10_000;
            let mut i1 = if dithered { (randoms[i0] * 500.0) as usize } else { 0 };
            for (i, v) in ints.iter().take(n).enumerate() {
                let value = if Some(*v) == blank {
                    f64::NAN
                } else if dithered && method.ends_with('2') && *v == -2_147_483_646.0 {
                    0.0
                } else if dithered {
                    (v - f64::from(randoms[i1]) + 0.5) * scale + zero
                } else {
                    v * scale + zero
                };
                put(i, value);
                if dithered {
                    i1 += 1;
                    if i1 == 10_000 {
                        i0 = (i0 + 1) % 10_000;
                        i1 = (randoms[i0] * 500.0) as usize;
                    }
                }
            }
        } else {
            let blank = int("ZBLANK").or(int("BLANK")).filter(|_| !float).map(|v| v as f64);
            for (i, v) in ints.iter().take(n).enumerate() {
                put(
                    i,
                    if Some(*v) == blank {
                        f64::NAN
                    } else if float {
                        *v
                    } else {
                        bzero + bscale * v
                    },
                );
            }
        }
    }
    Ok((w, hgt, axes.iter().skip(2).map(|n| *n as u64).product(), out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rice_blocks_unpack_in_their_three_ways() {
        // 16-bit pixels, blocks of 4. First pixel 100; then a block of
        // zero differences (fs field 0), a block coded with fs = 1
        // (field 2) and differences +1 -1 +2 0, and a block kept as it
        // is (field 15: 16 bits a difference).
        let mut bits = String::new();
        bits += "0000";
        bits += "0010";
        // Folded differences 2, 1, 4, 0 with one low bit each: the high
        // part in unary zeros before a one, then the low bit.
        bits += "010";
        bits += "11";
        bits += "0010";
        bits += "10";
        bits += "1111";
        bits += &format!("{:016b}", 2000u16);
        while !bits.len().is_multiple_of(8) {
            bits.push('0');
        }
        let mut c = vec![0u8, 100];
        c.extend((0..bits.len() / 8).map(|i| u8::from_str_radix(&bits[i * 8..i * 8 + 8], 2).unwrap()));
        assert_eq!(rice(&c, 9, 2, 4), Some(vec![100, 100, 100, 100, 101, 100, 102, 102, 1102]));
        // Cut, it stops; an unknown width is refused.
        assert_eq!(rice(&c[..3], 9, 2, 4), None);
        assert_eq!(rice(&c, 9, 3, 4), None);
    }

    #[test]
    fn a_pixel_list_unpacks_runs_and_values() {
        // Header (new style: length in words 4 and 5, first instruction
        // at word 2's count), then: 3 zeros, set value high+low, 2 of
        // the value, step up by 5 and put, 2 zeros ending in the value.
        let words: [u16; 13] = [0, 7, 0, 13, 0, 0, 0, 3, 0x1000 | 9, 0, 0x4000 | 2, 0x6000 | 5, 0x5000 | 2];
        let c: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
        assert_eq!(plio(&c, 10), Some(vec![0, 0, 0, 9, 9, 14, 0, 14, 0, 0]));
        assert_eq!(plio(&c[..6], 10), None);
    }

    #[test]
    fn the_dither_s_random_numbers_are_the_standard_s() {
        let r = randoms();
        // The standard's check: the seed after 10 000 steps.
        assert!((f64::from(r[9999]) - 1_043_618_065.0 / 2_147_483_647.0).abs() < 1e-6);
    }
}
