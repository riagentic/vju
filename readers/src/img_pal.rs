//! Colour palettes, drawn as a sheet of swatches: GIMP's (.gpl) and
//! Adobe's three (.aco swatches, .ase exchange, .act colour table).

use crate::img_pic::*;

/// No palette is drawn past this many colours.
const MOST: usize = 4096;
/// A swatch's side on the sheet, in pixels.
const CELL: usize = 24;

/// Colours as a sheet of square swatches, `columns` across (16 when the
/// file does not say), a pixel of space around each.
fn sheet(colours: &[[u8; 3]], columns: usize) -> Pic {
    if colours.is_empty() {
        return Pic::none("it lists no colour");
    }
    let shown = &colours[..colours.len().min(MOST)];
    let columns = if (1..=64).contains(&columns) { columns } else { 16 }.min(shown.len());
    let (w, h) = (columns * CELL, shown.len().div_ceil(columns) * CELL);
    let mut px = vec![0u8; w * h * 4];
    for (n, c) in shown.iter().enumerate() {
        let (x0, y0) = (n % columns * CELL, n / columns * CELL);
        for y in y0 + 1..y0 + CELL - 1 {
            for x in x0 + 1..x0 + CELL - 1 {
                px[(y * w + x) * 4..][..4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
    }
    let pic = Pic::rgba(w, h, px).fact("colours", colours.len().to_string());
    if colours.len() > MOST {
        pic.note(format!("the first {MOST} of its {} colours are shown", colours.len()))
    } else {
        pic
    }
}

/// Hue (in turns), saturation and brightness as RGB.
fn hsb(h: f64, s: f64, v: f64) -> [u8; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let (i, f) = (h.floor() as usize % 6, h - h.floor());
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let rgb = [[v, t, p], [q, v, p], [p, v, t], [p, q, v], [t, p, v], [v, p, q]][i];
    rgb.map(|c| unit(c as f32))
}

/// Ink amounts (0 to 1) as RGB, with no profile: each colour dimmed by
/// its ink and by the black.
fn cmyk(c: f64, m: f64, y: f64, k: f64) -> [u8; 3] {
    [c, m, y].map(|ink| unit(((1.0 - ink) * (1.0 - k)) as f32))
}

/// CIE L*a*b* (D50) as sRGB.
fn lab(l: f64, a: f64, b: f64) -> [u8; 3] {
    let fy = (l + 16.0) / 116.0;
    let back = |t: f64| if t > 6.0 / 29.0 { t * t * t } else { 3.0 * (6.0f64 / 29.0).powi(2) * (t - 4.0 / 29.0) };
    let (x, y, z) = (0.9642 * back(fy + a / 500.0), back(fy), 0.8249 * back(fy - b / 200.0));
    // XYZ under D50 to linear sRGB (Bradford-adapted), then the display curve.
    let linear = [
        3.133_856_1 * x - 1.616_866_7 * y - 0.490_614_6 * z,
        -0.978_768_4 * x + 1.916_141_5 * y + 0.033_454 * z,
        0.071_945_3 * x - 0.228_991_4 * y + 1.405_242_7 * z,
    ];
    linear.map(|v| unit(if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.max(0.0).powf(1.0 / 2.4) - 0.055 } as f32))
}

/// A GIMP palette (.gpl): text — a mark, a name, how many columns, then
/// a colour a line, `red green blue name`.
pub fn gpl(b: &[u8]) -> Res {
    let text = String::from_utf8_lossy(b);
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("GIMP Palette") {
        return Err("not a GIMP palette".into());
    }
    let (mut name, mut columns, mut colours) = (None, 0, Vec::new());
    for line in lines.map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some(v) = line.strip_prefix("Name:") {
            name = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("Columns:") {
            columns = v.trim().parse().unwrap_or(0);
        } else {
            let mut parts = line.split_whitespace().map(|p| p.parse::<u32>().ok());
            if let (Some(Some(r)), Some(Some(g)), Some(Some(b))) = (parts.next(), parts.next(), parts.next()) {
                colours.push([r, g, b].map(|v| v.min(255) as u8));
            }
        }
    }
    let mut pic = sheet(&colours, columns);
    pic.facts.extend(name.filter(|n| !n.is_empty()).map(|n| ("name", n)));
    Ok(pic)
}

/// An Adobe colour table (.act): 256 colours of three bytes; four more
/// bytes may say how many count and which is see-through.
pub fn act(b: &[u8]) -> Res {
    if !matches!(b.len(), 768 | 772) {
        return Err(format!("a colour table is 768 or 772 bytes, not {}", b.len()));
    }
    let count = if b.len() == 772 { be16(b, 768)? } else { 0 };
    let count = if (1..=256).contains(&count) { count } else { 256 };
    let colours: Vec<[u8; 3]> = b[..count * 3].as_chunks::<3>().0.to_vec();
    let mut pic = sheet(&colours, 16);
    if b.len() == 772 && be16(b, 770)? < 256 {
        pic = pic.fact("see-through colour", format!("number {}", be16(b, 770)?));
    }
    Ok(pic)
}

/// Adobe swatches (.aco): a count, then each colour as a space and four
/// 16-bit values; version 2 follows each with its name.
pub fn aco(b: &[u8]) -> Res {
    let (version, count) = (be16(b, 0)?, be16(b, 2)?);
    if !matches!(version, 1 | 2) {
        return Err("not an Adobe swatch file".into());
    }
    let (mut colours, mut unknown) = (Vec::new(), 0);
    let mut i = 4;
    for _ in 0..count {
        let v: [f64; 4] = [be16(b, i + 2)?, be16(b, i + 4)?, be16(b, i + 6)?, be16(b, i + 8)?].map(|v| v as f64);
        let signed = |v: f64| (v as u16 as i16) as f64 / 100.0;
        colours.push(match be16(b, i)? {
            0 => [v[0], v[1], v[2]].map(|v| unit((v / 65535.0) as f32)),
            1 => hsb(v[0] / 65536.0, v[1] / 65535.0, v[2] / 65535.0),
            // Inks are kept the other way round: 0 is all of it.
            2 => cmyk(1.0 - v[0] / 65535.0, 1.0 - v[1] / 65535.0, 1.0 - v[2] / 65535.0, 1.0 - v[3] / 65535.0),
            7 => lab(v[0] / 100.0, signed(v[1]), signed(v[2])),
            8 => [unit((v[0] / 10000.0) as f32); 3],
            // A colour book's number: no colour can be told from it.
            _ => {
                unknown += 1;
                [128; 3]
            }
        });
        i += 10;
        if version == 2 {
            i += 4 + be32(b, i)? * 2;
        }
    }
    let mut pic = sheet(&colours, 16).fact("version", version.to_string());
    if unknown > 0 {
        pic = pic.note(format!("{unknown} colours name a colour book (Pantone and its kin) and are drawn grey"));
    }
    Ok(pic)
}

/// An Adobe swatch exchange file (.ase): blocks — groups, and colours
/// with a name, a model and its values as floats.
pub fn ase(b: &[u8]) -> Res {
    if !b.starts_with(b"ASEF") {
        return Err("not an Adobe swatch exchange file".into());
    }
    let float = |b: &[u8], i: usize| at(b, i, 4).map(|s| f32::from_be_bytes([s[0], s[1], s[2], s[3]]) as f64);
    let (mut colours, mut groups, mut unknown) = (Vec::new(), 0, 0);
    let mut i = 12;
    for _ in 0..be32(b, 8)? {
        let (Ok(kind), Ok(len)) = (be16(b, i), be32(b, i + 2)) else { break };
        let Ok(body) = at(b, i + 6, len) else { break };
        i += 6 + len;
        match kind {
            0xc001 => groups += 1,
            1 => {
                let v = 2 + be16(body, 0)? * 2;
                colours.push(match at(body, v, 4)? {
                    b"RGB " => [float(body, v + 4)?, float(body, v + 8)?, float(body, v + 12)?].map(|c| unit(c as f32)),
                    b"CMYK" => {
                        cmyk(float(body, v + 4)?, float(body, v + 8)?, float(body, v + 12)?, float(body, v + 16)?)
                    }
                    b"LAB " => lab(float(body, v + 4)? * 100.0, float(body, v + 8)?, float(body, v + 12)?),
                    b"Gray" => [unit(float(body, v + 4)? as f32); 3],
                    _ => {
                        unknown += 1;
                        [128; 3]
                    }
                });
            }
            _ => {}
        }
    }
    let mut pic = sheet(&colours, 16);
    if groups > 0 {
        pic = pic.fact("groups", groups.to_string());
    }
    if unknown > 0 {
        pic = pic.note(format!("{unknown} colours are in a model this reader does not know and are drawn grey"));
    }
    Ok(pic)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The colour in the middle of swatch `n` of a sheet 16 across.
    fn swatch(pic: &Pic, n: usize, columns: usize) -> [u8; 4] {
        pic.px(n % columns * CELL + CELL / 2, n / columns * CELL + CELL / 2)
    }

    #[test]
    fn a_gimp_palette_is_a_sheet_of_its_colours() {
        let pic =
            gpl(b"GIMP Palette\nName: Two\nColumns: 1\n#\n255 0 0\tred\n  0   0 255 blue\nnot a colour\n").unwrap();
        assert_eq!(pic.size(), (24, 48));
        assert_eq!(
            [swatch(&pic, 0, 1), swatch(&pic, 1, 1), pic.px(0, 0)],
            [[255, 0, 0, 255], [0, 0, 255, 255], [0; 4]]
        );
        assert_eq!((pic.get("name"), pic.get("colours")), (Some("Two"), Some("2")));
        assert!(gpl(b"GIMP Gradient\n").is_err());
        assert!(matches!(gpl(b"GIMP Palette\n").unwrap().shown, Shown::None(_)));
    }

    #[test]
    fn adobe_tables_and_swatches_are_read() {
        let mut table = vec![0u8; 772];
        table[3..6].copy_from_slice(&[1, 2, 3]);
        table[768..].copy_from_slice(&[0, 2, 0, 1]);
        let pic = act(&table).unwrap();
        assert_eq!((pic.size(), swatch(&pic, 1, 2)), ((48, 24), [1, 2, 3, 255]));
        assert_eq!(pic.get("see-through colour"), Some("number 1"));
        assert_eq!(act(&table[..768]).unwrap().get("colours"), Some("256"));
        assert!(act(&table[..700]).is_err());
        // Swatches: red as RGB, as HSB, as inks, as Lab; mid grey; a book colour.
        let mut b = vec![0, 2, 0, 6];
        for (space, v) in [
            (0u16, [65535u16, 0, 0, 0]),
            (1, [0, 65535, 65535, 0]),
            (2, [65535, 0, 0, 65535]),
            (7, [5329, 8009, 6720, 0]),
            (8, [5000, 0, 0, 0]),
            (3, [1, 2, 3, 4]),
        ] {
            b.extend(space.to_be_bytes());
            v.iter().for_each(|n| b.extend(n.to_be_bytes()));
            b.extend([0, 0, 0, 1, 0, 0]);
        }
        let pic = aco(&b).unwrap();
        let got: Vec<[u8; 4]> = (0..6).map(|n| swatch(&pic, n, 6)).collect();
        assert_eq!(got[..3], [[255, 0, 0, 255]; 3]);
        assert!(got[3][0] > 250 && got[3][1] < 8 && got[3][2] < 8, "{:?}", got[3]);
        assert_eq!(got[4..], [[128, 128, 128, 255]; 2]);
        assert!(pic.notes[0].contains("1 colours name a colour book"), "{:?}", pic.notes);
        for end in 0..b.len() {
            _ = aco(&b[..end]);
        }
    }

    #[test]
    fn a_swatch_exchange_file_reads_its_models() {
        let block =
            |kind: u16, body: &[u8]| [&kind.to_be_bytes()[..], &(body.len() as u32).to_be_bytes(), body].concat();
        let colour = |model: &[u8; 4], values: &[f32]| {
            let mut c = vec![0, 2, 0, b'a', 0, 0];
            c.extend(model);
            values.iter().for_each(|v| c.extend(v.to_be_bytes()));
            c.extend([0, 2]);
            block(1, &c)
        };
        let blocks = [
            block(0xc001, &[0, 1, 0, 0]),
            colour(b"RGB ", &[0.0, 1.0, 0.0]),
            colour(b"CMYK", &[0.0, 1.0, 1.0, 0.0]),
            colour(b"Gray", &[1.0]),
            colour(b"LAB ", &[1.0, 0.0, 0.0]),
            block(0xc002, &[]),
        ];
        let b = [&b"ASEF\0\x01\0\0\0\0\0\x06"[..], &blocks.concat()].concat();
        let pic = ase(&b).unwrap();
        let got: Vec<[u8; 4]> = (0..4).map(|n| swatch(&pic, n, 4)).collect();
        assert_eq!(got[..3], [[0, 255, 0, 255], [255, 0, 0, 255], [255, 255, 255, 255]]);
        assert!(got[3].iter().all(|c| *c > 252), "{:?}", got[3]);
        assert_eq!((pic.get("colours"), pic.get("groups")), (Some("4"), Some("1")));
        for end in 0..b.len() {
            _ = ase(&b[..end]);
        }
    }
}
