//! Textures as graphics cards keep them: a DirectDraw surface's block
//! compression (BC1 to BC5, the DXT and ATI kinds) and its plain pixels
//! by their masks. Only the largest picture is drawn: the smaller copies
//! (mipmaps) and a cube's other faces are counted.

use crate::img_pic::*;

/// A 5:6:5 colour as RGB, each field's high bits repeated into its low.
fn rgb565(c: usize) -> [u8; 3] {
    let (r, g, b) = (c >> 11 & 31, c >> 5 & 63, c & 31);
    [(r << 3 | r >> 2) as u8, (g << 2 | g >> 4) as u8, (b << 3 | b >> 2) as u8]
}

/// A colour block: two 5:6:5 colours and sixteen 2-bit picks between
/// them. With `punch` (BC1), a first colour not above the second means
/// three colours and a see-through fourth.
fn colour_block(block: &[u8], punch: bool) -> [[u8; 4]; 16] {
    let (c0, c1) = (block[0] as usize | (block[1] as usize) << 8, block[2] as usize | (block[3] as usize) << 8);
    let (a, b) = (rgb565(c0), rgb565(c1));
    let mix =
        |wa: u16, wb: u16, of: u16| [0, 1, 2].map(|i| ((a[i] as u16 * wa + b[i] as u16 * wb + of / 2) / of) as u8);
    let solid = |c: [u8; 3]| [c[0], c[1], c[2], 255];
    let table = if c0 > c1 || !punch {
        [solid(a), solid(b), solid(mix(2, 1, 3)), solid(mix(1, 2, 3))]
    } else {
        [solid(a), solid(b), solid(mix(1, 1, 2)), [0; 4]]
    };
    std::array::from_fn(|i| table[(block[4 + i / 4] >> (i % 4 * 2) & 3) as usize])
}

/// An interpolated block (BC3's alpha, BC4, each half of BC5): two
/// values and sixteen 3-bit picks; a first value not above the second
/// means four steps between and the two ends, 0 and 255.
fn value_block(block: &[u8]) -> [u8; 16] {
    let (a, b) = (block[0] as u16, block[1] as u16);
    let mut table = [a as u8, b as u8, 0, 0, 0, 0, 0, 255];
    if a > b {
        (1..7).for_each(|i| table[i as usize + 1] = (((7 - i) * a + i * b + 3) / 7) as u8);
    } else {
        (1..5).for_each(|i| table[i as usize + 1] = (((5 - i) * a + i * b + 2) / 5) as u8);
    }
    let bits = block[2..8].iter().rev().fold(0u64, |v, byte| v << 8 | *byte as u64);
    std::array::from_fn(|i| table[(bits >> (i * 3) & 7) as usize])
}

/// The block-compressed kinds drawn here.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Bc {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc5,
}

/// A block-compressed picture: 4 × 4 blocks, row by row; a size that is
/// no multiple of four keeps only the part of its last blocks it needs.
fn blocks(data: &[u8], w: usize, h: usize, kind: Bc) -> Result<Vec<u8>, String> {
    let size = if matches!(kind, Bc::Bc1 | Bc::Bc4) { 8 } else { 16 };
    let across = w.div_ceil(4);
    let mut px = vec![0u8; w * h * 4];
    for by in 0..h.div_ceil(4) {
        for bx in 0..across {
            let block = at(data, (by * across + bx) * size, size)?;
            let cells: [[u8; 4]; 16] = match kind {
                Bc::Bc1 => colour_block(block, true),
                Bc::Bc2 => {
                    let mut cells = colour_block(&block[8..], false);
                    // Four bits of alpha a pixel, spread to eight.
                    (0..16).for_each(|i| cells[i][3] = (block[i / 2] >> (i % 2 * 4) & 15) * 17);
                    cells
                }
                Bc::Bc3 => {
                    let (mut cells, alpha) = (colour_block(&block[8..], false), value_block(block));
                    (0..16).for_each(|i| cells[i][3] = alpha[i]);
                    cells
                }
                Bc::Bc4 => value_block(block).map(|v| [v, v, v, 255]),
                // Two channels: red and green (a normal map's x and y).
                Bc::Bc5 => {
                    let (r, g) = (value_block(block), value_block(&block[8..]));
                    std::array::from_fn(|i| [r[i], g[i], 0, 255])
                }
            };
            for (i, cell) in cells.iter().enumerate() {
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                if x < w && y < h {
                    px[(y * w + x) * 4..][..4].copy_from_slice(cell);
                }
            }
        }
    }
    Ok(px)
}

/// A DirectDraw surface (.dds): BC1 to BC5 under their old and new
/// names, and plain pixels of 8 to 32 bits by their masks. The kinds not
/// drawn (BC6H, BC7, signed and float formats) are named.
pub fn dds(b: &[u8]) -> Res {
    if !b.starts_with(b"DDS ") || b.len() < 128 {
        return Err("not a DDS file".into());
    }
    let (w, h) = dims(le32(b, 16)?, le32(b, 12)?)?;
    let (mips, flags, caps) = (le32(b, 28)?, le32(b, 80)?, le32(b, 112)?);
    let fourcc = at(b, 84, 4)?;
    // The newer header names the format by number, after the old one.
    let dx10 = if fourcc == b"DX10" { Some(le32(b, 128)?) } else { None };
    let start = if dx10.is_some() { 148 } else { 128 };
    let data = b.get(start..).ok_or_else(cut)?;
    let kind = match (fourcc, dx10) {
        (b"DXT1", _) | (_, Some(70..=72)) => Ok(("BC1 (DXT1)", Bc::Bc1)),
        (b"DXT2" | b"DXT3", _) | (_, Some(73..=75)) => Ok(("BC2 (DXT3)", Bc::Bc2)),
        (b"DXT4" | b"DXT5", _) | (_, Some(76..=78)) => Ok(("BC3 (DXT5)", Bc::Bc3)),
        (b"ATI1" | b"BC4U", _) | (_, Some(79 | 80)) => Ok(("BC4 (one channel)", Bc::Bc4)),
        (b"ATI2" | b"BC5U", _) | (_, Some(82 | 83)) => Ok(("BC5 (two channels)", Bc::Bc5)),
        (b"BC4S", _) | (_, Some(81)) => Err("signed BC4".to_string()),
        (b"BC5S", _) | (_, Some(84)) => Err("signed BC5".to_string()),
        (_, Some(94..=96)) => Err("BC6H (high dynamic range)".to_string()),
        (_, Some(97..=99)) => Err("BC7".to_string()),
        (_, Some(28 | 29 | 87 | 88 | 91 | 93)) => Err(String::new()),
        (_, Some(n)) => Err(format!("DXGI format {n}")),
        _ if flags & 4 != 0 => Err(format!("the '{}' format", text(fourcc))),
        _ => Err(String::new()),
    };
    let mut pic = match kind {
        Ok((name, kind)) => Pic::rgba(w, h, blocks(data, w, h, kind)?).fact("compression", name),
        Err(name) if !name.is_empty() => {
            Pic::none(format!("its pixels are kept as {name}, which is not decoded here")).fact("compression", name)
        }
        // Plain pixels: each channel where its mask says (the newer
        // header's few plain formats have fixed ones).
        Err(_) => {
            let (bits, masks) = match dx10 {
                Some(28 | 29) => (32, [0xff, 0xff00, 0xff_0000, 0xff00_0000]),
                Some(87 | 91) => (32, [0xff_0000, 0xff00, 0xff, 0xff00_0000]),
                Some(_) => (32, [0xff_0000, 0xff00, 0xff, 0]),
                None => (le32(b, 88)?, [le32(b, 92)?, le32(b, 96)?, le32(b, 100)?, le32(b, 104)?]),
            };
            if !matches!(bits, 8 | 16 | 24 | 32) || masks[..3] == [0; 3] && masks[3] == 0 {
                return Err(format!("its pixels are {bits}-bit with no readable mask"));
            }
            let bytes = bits / 8;
            // One mask alone is a grey picture (luminance) or alpha only.
            let grey = flags & 0x2_0000 != 0 || masks[1] == 0 && masks[2] == 0 && masks[0] != 0;
            // Rows are as long as the header's pitch, when it gives one.
            let pitch = if le32(b, 8)? & 8 != 0 { le32(b, 20)?.max(w * bytes) } else { w * bytes };
            let mut px = vec![255u8; w * h * 4];
            for y in 0..h {
                let row = at(data, y * pitch, pitch)?;
                for x in 0..w {
                    let v = row[x * bytes..][..bytes].iter().rev().fold(0usize, |v, byte| v << 8 | *byte as usize);
                    let channel = |mask: usize| match mask {
                        0 => None,
                        mask => {
                            let max = mask >> mask.trailing_zeros();
                            Some((((v & mask) >> mask.trailing_zeros()) * 255 + max / 2) / max)
                        }
                    };
                    let out = &mut px[(y * w + x) * 4..][..4];
                    for c in 0..4 {
                        let mask = if grey && c < 3 { masks[0] } else { masks[c] };
                        out[c] = match channel(mask) {
                            Some(v) => v as u8,
                            None if c == 3 => 255,
                            None => 0,
                        };
                    }
                }
            }
            Pic::rgba(w, h, px).fact("compression", format!("none ({bits}-bit)"))
        }
    };
    if mips > 1 {
        pic = pic.fact("mipmaps", mips.to_string());
    }
    if caps & 0x200 != 0 {
        pic = pic.fact("kind", "cube map").note("its first face is shown");
    } else if caps & 0x20_0000 != 0 {
        pic = pic.fact("kind", format!("volume, {} deep", le32(b, 24)?)).note("its first slice is shown");
    }
    Ok(pic)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(w: u32, h: u32, fourcc: &[u8; 4], bits: u32, masks: [u32; 4], data: &[u8]) -> Vec<u8> {
        let mut b = b"DDS ".to_vec();
        for n in [124, 0x1007, h, w, 0, 0, 1] {
            b.extend(n.to_le_bytes());
        }
        b.resize(76, 0);
        b.extend(32u32.to_le_bytes());
        b.extend(if fourcc == &[0; 4] { 0x41u32 } else { 4 }.to_le_bytes());
        b.extend(fourcc);
        b.extend(bits.to_le_bytes());
        masks.iter().for_each(|m| b.extend(m.to_le_bytes()));
        b.resize(128, 0);
        b.extend(data);
        b
    }

    #[test]
    fn plain_pixels_follow_their_masks() {
        let masks = [0xff_0000, 0xff00, 0xff, 0];
        let b = file(2, 1, &[0; 4], 24, masks, &[0, 0, 255, 0, 255, 0]);
        let pic = dds(&b).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [[255, 0, 0, 255], [0, 255, 0, 255]]);
        // 5:6:5 in sixteen bits; one mask alone is grey.
        let b = file(2, 1, &[0; 4], 16, [0xf800, 0x07e0, 0x001f, 0], &[0x00, 0xf8, 0x1f, 0x00]);
        assert_eq!(dds(&b).unwrap().px(1, 0), [0, 0, 255, 255]);
        let b = file(2, 1, &[0; 4], 8, [0xff, 0, 0, 0], &[7, 200]);
        assert_eq!(dds(&b).unwrap().px(1, 0), [200, 200, 200, 255]);
        assert!(dds(&file(2, 1, &[0; 4], 24, masks, &[0; 5])).is_err());
    }

    #[test]
    fn blocks_are_decoded_and_cut_to_the_size() {
        // BC1: red and blue ends; picks 0, 1, 2, 3 along the first row.
        let block = [0x00, 0xf8, 0x1f, 0x00, 0b1110_0100, 0, 0, 0];
        let pic = dds(&file(3, 2, b"DXT1", 0, [0; 4], &block)).unwrap();
        assert_eq!(pic.size(), (3, 2));
        assert_eq!([pic.px(0, 0), pic.px(1, 0), pic.px(2, 0)], [[255, 0, 0, 255], [0, 0, 255, 255], [170, 0, 85, 255]]);
        // The ends the other way round: the fourth pick is see-through.
        let punch = [0x1f, 0x00, 0x00, 0xf8, 0b1110_0100, 0, 0, 0];
        let pic = dds(&file(4, 4, b"DXT1", 0, [0; 4], &punch)).unwrap();
        assert_eq!([pic.px(2, 0), pic.px(3, 0)], [[128, 0, 128, 255], [0, 0, 0, 0]]);
        // BC3: alpha 255 and 0, picks 0, 1 and the first step between.
        let alpha = [255, 0, 0b1000_1000, 0, 0, 0, 0, 0];
        let pic = dds(&file(4, 4, b"DXT5", 0, [0; 4], &[&alpha[..], &block].concat())).unwrap();
        assert_eq!([pic.px(0, 0)[3], pic.px(1, 0)[3], pic.px(2, 0)[3]], [255, 0, 219]);
        // BC2: four bits of alpha a pixel.
        let pic =
            dds(&file(4, 4, b"DXT3", 0, [0; 4], &[&[0xf0, 0x08, 0, 0, 0, 0, 0, 0][..], &block].concat())).unwrap();
        assert_eq!([pic.px(0, 0)[3], pic.px(1, 0)[3], pic.px(2, 0)[3]], [0, 255, 136]);
        // BC4 and BC5: one and two channels.
        let pic = dds(&file(4, 4, b"ATI1", 0, [0; 4], &alpha)).unwrap();
        assert_eq!([pic.px(0, 0), pic.px(1, 0)], [[255, 255, 255, 255], [0, 0, 0, 255]]);
        let pic = dds(&file(4, 4, b"ATI2", 0, [0; 4], &[alpha, alpha].concat())).unwrap();
        assert_eq!(pic.px(0, 0), [255, 255, 0, 255]);
        // A kind not drawn is named; a cut file is refused.
        let mut bc7 = file(4, 4, b"DX10", 0, [0; 4], &[0; 36]);
        bc7[128] = 98;
        let pic = dds(&bc7).unwrap();
        assert!(matches!(&pic.shown, Shown::None(why) if why.contains("BC7")), "{:?}", pic.shown);
        assert_eq!(pic.get("compression"), Some("BC7"));
        assert!(dds(&file(8, 8, b"DXT1", 0, [0; 4], &block)).is_err());
        let b = file(4, 4, b"DXT5", 0, [0; 4], &[&alpha[..], &block].concat());
        for end in 0..b.len() {
            _ = dds(&b[..end]);
        }
    }
}
