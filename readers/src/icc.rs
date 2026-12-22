//! ICC colour profiles (`.icc`, `.icm`): the header's facts, the tags by
//! name, the description and copyright in the profile's own words, the
//! white point, the tone curves, and — for a profile that says its
//! primaries — its gamut drawn on the CIE 1931 chromaticity diagram.

use crate::binkit::{Out, READ_CAP, Src, be, pick, text};
use crate::sig::Hit;
use crate::util;

/// By signature: `acsp` at byte 36, and a size and tag count that fit.
pub fn magic(head: &[u8]) -> Option<Hit> {
    let ok = head.get(36..40)? == b"acsp" && be(head, 0, 4)? >= 132 && be(head, 128, 4)? <= 1024;
    ok.then_some(("icc", "ICC profile signature"))
}

/// A four-letter code as a number.
const fn sig(s: &[u8; 4]) -> u64 {
    u32::from_be_bytes(*s) as u64
}

const CLASSES: [(u64, &str); 7] = [
    (sig(b"scnr"), "input device (scanner, camera)"),
    (sig(b"mntr"), "display"),
    (sig(b"prtr"), "output device (printer)"),
    (sig(b"link"), "device link"),
    (sig(b"spac"), "colour space conversion"),
    (sig(b"abst"), "abstract"),
    (sig(b"nmcl"), "named colours"),
];
const SPACES: [(u64, &str); 12] = [
    (sig(b"XYZ "), "XYZ"),
    (sig(b"Lab "), "Lab"),
    (sig(b"Luv "), "Luv"),
    (sig(b"YCbr"), "YCbCr"),
    (sig(b"Yxy "), "Yxy"),
    (sig(b"RGB "), "RGB"),
    (sig(b"GRAY"), "grey"),
    (sig(b"HSV "), "HSV"),
    (sig(b"HLS "), "HLS"),
    (sig(b"CMYK"), "CMYK"),
    (sig(b"CMY "), "CMY"),
    (sig(b"6CLR"), "six colours"),
];
const PLATFORMS: [(u64, &str); 5] = [
    (sig(b"APPL"), "Apple"),
    (sig(b"MSFT"), "Microsoft"),
    (sig(b"SGI "), "Silicon Graphics"),
    (sig(b"SUNW"), "Sun"),
    (sig(b"*nix"), "Unix"),
];
const INTENTS: [(u64, &str); 4] =
    [(0, "perceptual"), (1, "relative colorimetric"), (2, "saturation"), (3, "absolute colorimetric")];
const TAGS: [(u64, &str); 30] = [
    (sig(b"desc"), "description"),
    (sig(b"cprt"), "copyright"),
    (sig(b"wtpt"), "media white point"),
    (sig(b"bkpt"), "media black point"),
    (sig(b"rXYZ"), "red primary"),
    (sig(b"gXYZ"), "green primary"),
    (sig(b"bXYZ"), "blue primary"),
    (sig(b"rTRC"), "red tone curve"),
    (sig(b"gTRC"), "green tone curve"),
    (sig(b"bTRC"), "blue tone curve"),
    (sig(b"kTRC"), "grey tone curve"),
    (sig(b"chad"), "chromatic adaptation"),
    (sig(b"chrm"), "chromaticity"),
    (sig(b"dmnd"), "device maker"),
    (sig(b"dmdd"), "device model"),
    (sig(b"lumi"), "luminance"),
    (sig(b"meas"), "measurement"),
    (sig(b"tech"), "technology"),
    (sig(b"vued"), "viewing conditions, described"),
    (sig(b"view"), "viewing conditions"),
    (sig(b"A2B0"), "device to connection space, perceptual"),
    (sig(b"A2B1"), "device to connection space, colorimetric"),
    (sig(b"A2B2"), "device to connection space, saturation"),
    (sig(b"B2A0"), "connection space to device, perceptual"),
    (sig(b"B2A1"), "connection space to device, colorimetric"),
    (sig(b"B2A2"), "connection space to device, saturation"),
    (sig(b"gamt"), "gamut check"),
    (sig(b"vcgt"), "video card gamma"),
    (sig(b"meta"), "metadata"),
    (sig(b"ncl2"), "named colours"),
];

/// A four-letter code as text, or as hex when it is not letters.
fn code(b: &[u8]) -> String {
    if b.iter().all(|c| (0x20..0x7f).contains(c)) && b.iter().any(|c| *c != b' ') {
        String::from_utf8_lossy(b).trim_end().to_string()
    } else if b.iter().all(|c| *c == 0) {
        String::new()
    } else {
        format!("0x{}", crate::binkit::hex(b))
    }
}

/// A signed 15.16 fixed-point number.
fn fixed(b: &[u8], at: usize) -> Option<f64> {
    Some(f64::from(be(b, at, 4)? as u32 as i32) / 65536.0)
}

/// An XYZ tag's three numbers.
fn xyz(tag: &[u8]) -> Option<[f64; 3]> {
    tag.strip_prefix(b"XYZ ")?;
    Some([fixed(tag, 8)?, fixed(tag, 12)?, fixed(tag, 16)?])
}

/// Where a colour lies on the chromaticity diagram.
fn xy(c: [f64; 3]) -> Option<(f64, f64)> {
    let sum = c[0] + c[1] + c[2];
    (sum > 1e-6 && c.iter().all(|v| v.is_finite())).then(|| (c[0] / sum, c[1] / sum))
}

/// A text tag in either form: `desc` (ASCII), `text`, or `mluc`
/// (UTF-16 records, the first — or the English one — read).
fn words(tag: &[u8]) -> Option<String> {
    let said = match tag.get(..4)? {
        b"desc" => text(tag.get(12..12 + (be(tag, 8, 4)? as usize).min(tag.len().saturating_sub(12)))?),
        b"text" => text(tag.get(8..)?),
        b"mluc" => {
            let (count, size) = (be(tag, 8, 4)?.min(256) as usize, be(tag, 12, 4)? as usize);
            let record = |i: usize| tag.get(16 + i * size.max(12)..).filter(|r| r.len() >= 12);
            let pick = (0..count).find(|i| record(*i).is_some_and(|r| &r[..2] == b"en")).unwrap_or(0);
            let r = record(pick)?;
            let (len, at) = (be(r, 4, 4)? as usize, be(r, 8, 4)? as usize);
            let units: Vec<u16> =
                tag.get(at..at.checked_add(len)?)?.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
            String::from_utf16_lossy(&units)
        }
        _ => return None,
    };
    let said = said.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
    (!said.is_empty()).then_some(said)
}

/// A tone curve in words: a gamma, a named function, or a table.
fn curve(tag: &[u8]) -> Option<String> {
    match tag.get(..4)? {
        b"curv" => {
            let n = be(tag, 8, 4)? as usize;
            Some(match n {
                0 => "linear".into(),
                1 => format!("gamma {:.2}", be(tag, 12, 2)? as f64 / 256.0),
                _ => {
                    // The gamma a table comes nearest to, by its middle point.
                    let mid = be(tag, 12 + 2 * (n / 2), 2)? as f64 / 65535.0;
                    let x = (n / 2) as f64 / (n - 1) as f64;
                    let near = if mid > 0.0 && mid < 1.0 {
                        format!(", near gamma {:.2}", mid.ln() / x.ln())
                    } else {
                        String::new()
                    };
                    format!("a table of {n} points{near}")
                }
            })
        }
        b"para" => {
            let kind = be(tag, 8, 2)?;
            let p = |i: usize| fixed(tag, 12 + 4 * i);
            let g = p(0)?;
            Some(match kind {
                0 => format!("gamma {g:.2}"),
                3 | 4 => {
                    let (a, c, d) = (p(1)?, p(3)?, p(4)?);
                    let srgb =
                        (g - 2.4).abs() < 0.01 && (a - 1.0 / 1.055).abs() < 0.001 && (c - 1.0 / 12.92).abs() < 0.001;
                    if srgb {
                        "the sRGB curve (gamma 2.4 with a linear toe)".into()
                    } else {
                        format!("gamma {g:.2} with a linear part below {d:.4}")
                    }
                }
                _ => format!("a parametric curve of type {kind}, gamma {g:.2}"),
            })
        }
        _ => None,
    }
}

/// The spectral locus of the CIE 1931 2° observer: (nm, x, y).
const LOCUS: [(u16, f64, f64); 25] = [
    (380, 0.1741, 0.0050),
    (400, 0.1733, 0.0048),
    (420, 0.1714, 0.0051),
    (440, 0.1644, 0.0109),
    (450, 0.1566, 0.0177),
    (460, 0.1440, 0.0297),
    (470, 0.1241, 0.0578),
    (480, 0.0913, 0.1327),
    (490, 0.0454, 0.2950),
    (500, 0.0082, 0.5384),
    (510, 0.0139, 0.7502),
    (520, 0.0743, 0.8338),
    (530, 0.1547, 0.8059),
    (540, 0.2296, 0.7543),
    (550, 0.3016, 0.6923),
    (560, 0.3731, 0.6245),
    (570, 0.4441, 0.5547),
    (580, 0.5125, 0.4866),
    (590, 0.5752, 0.4242),
    (600, 0.6270, 0.3725),
    (610, 0.6658, 0.3340),
    (620, 0.6915, 0.3083),
    (640, 0.7190, 0.2809),
    (660, 0.7300, 0.2700),
    (700, 0.7347, 0.2653),
];

/// The chromaticity diagram: the visible colours' outline, the profile's
/// gamut as a triangle on it, and its white point.
fn diagram(primaries: &[(f64, f64); 3], white: Option<(f64, f64)>) -> (String, u32, u32) {
    let (w, h, pad) = (560.0, 600.0, 40.0);
    // x runs 0–0.8 left to right, y 0–0.9 bottom to top.
    let at = |(x, y): (f64, f64)| (pad + x / 0.8 * (w - 2.0 * pad), h - pad - y / 0.9 * (h - 2.0 * pad));
    let path = |points: &mut dyn Iterator<Item = (f64, f64)>| -> String {
        points
            .map(at)
            .enumerate()
            .map(|(i, (x, y))| format!("{}{x:.1} {y:.1}", if i == 0 { "M" } else { "L" }))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" font-family=\"sans-serif\" font-size=\"11\"><rect width=\"100%\" height=\"100%\" fill=\"#fff\"/>"
    );
    for i in 0..=8 {
        let v = f64::from(i) / 10.0;
        let ((x, _), (_, y)) = (at((v, 0.0)), at((0.0, v)));
        s += &format!("<path d=\"M{x:.1} {pad} V{:.1} M{pad} {y:.1} H{:.1}\" stroke=\"#e4e4e4\"/>", h - pad, w - pad);
        s += &format!(
            "<text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#666\">{v:.1}</text>",
            h - pad + 16.0
        );
        s += &format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"#666\">{v:.1}</text>",
            pad - 6.0,
            y + 4.0
        );
    }
    s += &format!(
        "<path d=\"{} Z\" fill=\"#f3f3f3\" stroke=\"#555\" stroke-width=\"1.5\"/>",
        path(&mut LOCUS.iter().map(|l| (l.1, l.2)))
    );
    for (nm, x, y) in LOCUS.iter().filter(|l| matches!(l.0, 460 | 480 | 500 | 520 | 540 | 560 | 580 | 600 | 620)) {
        let (px, py) = at((*x, *y));
        // The label goes outward, away from the white point's side.
        let (dx, dy) = (if *x < 0.3 { -8.0 } else { 8.0 }, if *y > 0.6 { -6.0 } else { 4.0 });
        s += &format!("<circle cx=\"{px:.1}\" cy=\"{py:.1}\" r=\"2\" fill=\"#555\"/>");
        s += &format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"{}\" fill=\"#555\">{nm}</text>",
            px + dx,
            py + dy,
            if dx < 0.0 { "end" } else { "start" }
        );
    }
    s += &format!(
        "<path d=\"{} Z\" fill=\"#4a7bd0\" fill-opacity=\"0.18\" stroke=\"#1f4fa3\" stroke-width=\"2\"/>",
        path(&mut primaries.iter().copied())
    );
    for (p, (name, fill)) in primaries.iter().zip([("R", "#d0342c"), ("G", "#2a9d4a"), ("B", "#2c5fd0")]) {
        let (x, y) = at(*p);
        s += &format!("<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"5\" fill=\"{fill}\" stroke=\"#fff\"/>");
        s += &format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" font-weight=\"bold\" fill=\"{fill}\">{name}</text>",
            x + 8.0,
            y + 4.0
        );
    }
    if let Some(white) = white {
        let (x, y) = at(white);
        s += &format!(
            "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"4\" fill=\"#fff\" stroke=\"#000\" stroke-width=\"1.5\"/>"
        );
        s += &format!("<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#000\">white</text>", x + 8.0, y + 4.0);
    }
    s +=
        &format!("<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"#333\">CIE 1931 x</text>", w - pad, h - 6.0);
    s += &format!("<text x=\"{pad}\" y=\"{:.1}\" fill=\"#333\">y</text></svg>", pad - 12.0);
    (s, w as u32, h as u32)
}

/// The view of a profile.
pub fn read(src: &Src) -> Option<Out> {
    let b = src.upto(0, READ_CAP.min(8 << 20));
    magic(&b)?;
    let mut o = Out::default();
    let tag_count = be(&b, 128, 4)? as usize;
    // The tag table: signature, offset, size.
    let tags: Vec<(u64, &[u8], usize)> = (0..tag_count)
        .filter_map(|i| {
            let e = b.get(132 + i * 12..144 + i * 12)?;
            let (at, len) = (be(e, 4, 4)? as usize, be(e, 8, 4)? as usize);
            Some((be(e, 0, 4)?, b.get(at..at.checked_add(len)?).unwrap_or_default(), len))
        })
        .collect();
    let tag = |name: &[u8; 4]| tags.iter().find(|t| t.0 == sig(name)).map(|t| t.1).filter(|t| !t.is_empty());

    if let Some(d) = tag(b"desc").and_then(words) {
        o.both("description", d);
    }
    let class = pick(&CLASSES, be(&b, 12, 4)?, "class");
    let space = pick(&SPACES, be(&b, 16, 4)?, "space");
    o.both("class", format!("{space} {class}"));
    o.kv("colour space", space);
    o.kv("connection space", pick(&SPACES, be(&b, 20, 4)?, "space"));
    o.both("version", format!("ICC v{}.{}", b[8], b[9] >> 4));
    o.kv("rendering intent", pick(&INTENTS, be(&b, 64, 4)?, "intent"));
    let n = |at: usize| be(&b, at, 2).unwrap_or(0);
    if (1..=12).contains(&n(26)) && (1..=31).contains(&n(28)) {
        o.kv("made", format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", n(24), n(26), n(28), n(30), n(32), n(34)));
    }
    for (key, at) in [("module", 4), ("maker", 48), ("model", 52), ("creator", 80)] {
        let v = code(&b[at..at + 4]);
        if !v.is_empty() {
            o.kv(key, v);
        }
    }
    if be(&b, 40, 4)? != 0 {
        o.kv("platform", pick(&PLATFORMS, be(&b, 40, 4)?, "platform"));
    }
    if let Some(c) = tag(b"cprt").and_then(words) {
        o.kv("copyright", c);
    }
    for (key, name) in [("device maker", b"dmnd"), ("device model", b"dmdd")] {
        if let Some(v) = tag(name).and_then(words) {
            o.kv(key, v);
        }
    }
    let point =
        |c: [f64; 3]| xy(c).map(|(x, y)| format!("x {x:.4}, y {y:.4} (XYZ {:.4} {:.4} {:.4})", c[0], c[1], c[2]));
    let white = tag(b"wtpt").and_then(xyz);
    if let Some(v) = white.and_then(point) {
        o.kv("white point", v);
    }
    let primaries: Vec<[f64; 3]> =
        [b"rXYZ", b"gXYZ", b"bXYZ"].into_iter().filter_map(|t| tag(t).and_then(xyz)).collect();
    for (key, c) in ["red", "green", "blue"].iter().zip(&primaries) {
        if let Some(v) = point(*c) {
            o.kv(key, v);
        }
    }
    // The curves: said once when the three channels share one.
    let curves: Vec<(&str, String)> = [("red", b"rTRC"), ("green", b"gTRC"), ("blue", b"bTRC"), ("grey", b"kTRC")]
        .into_iter()
        .filter_map(|(k, t)| Some((k, curve(tag(t)?)?)))
        .collect();
    match curves.as_slice() {
        [(_, a), (_, b), (_, c)] if a == b && b == c => o.kv("tone curve", a.clone()),
        many => many.iter().for_each(|(k, v)| o.kv(&format!("{k} tone curve"), v.clone())),
    }
    if tag(b"vcgt").is_some() {
        o.kv("video card gamma", "carried (a display calibration loaded at login)");
    }
    if be(&b, 0, 4)? != src.size() {
        o.note(format!("the header says {}; the file is {}", util::size(be(&b, 0, 4)?), util::size(src.size())));
    }
    let listed = tags.iter().map(|(name, data, len)| {
        let name_bytes = (*name as u32).to_be_bytes();
        vec![
            code(&name_bytes),
            crate::binkit::named(&TAGS, *name).unwrap_or_default().to_string(),
            code(data.get(..4).unwrap_or_default()),
            util::size(*len as u64),
        ]
    });
    let rows: Vec<Vec<String>> = listed.collect();
    o.kv("tags", rows.iter().map(|r| r[0].as_str()).collect::<Vec<_>>().join(" "));
    let corners: Vec<(f64, f64)> = primaries.iter().filter_map(|c| xy(*c)).collect();
    if let [r, g, bl] = corners.as_slice() {
        let (svg, w, h) = diagram(&[*r, *g, *bl], white.and_then(xy));
        o.body = Some(crate::plot::svg_body(&svg, w, h));
        if be(&b, 20, 4)? == sig(b"XYZ ") {
            o.note("the gamut is drawn as the profile keeps it: adapted to the D50 white of the connection space");
        }
    } else {
        let total = rows.len();
        o.table(&["tag", "holds", "type", "size"], rows, total);
    }
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Body;

    /// A profile with the given tags, each `(signature, data)`.
    fn profile(space: &[u8; 4], tags: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut b = vec![0u8; 128];
        b[8..10].copy_from_slice(&[4, 0x30]);
        b[12..16].copy_from_slice(b"mntr");
        b[16..20].copy_from_slice(space);
        b[20..24].copy_from_slice(b"XYZ ");
        for (i, v) in [2026u16, 12, 4, 9, 30, 0].into_iter().enumerate() {
            b[24 + i * 2..26 + i * 2].copy_from_slice(&v.to_be_bytes());
        }
        b[36..40].copy_from_slice(b"acsp");
        b.extend((tags.len() as u32).to_be_bytes());
        let mut at = 132 + tags.len() * 12;
        for (name, data) in tags {
            b.extend(*name);
            b.extend((at as u32).to_be_bytes());
            b.extend((data.len() as u32).to_be_bytes());
            at += data.len();
        }
        tags.iter().for_each(|(_, data)| b.extend(data));
        let len = b.len() as u32;
        b[..4].copy_from_slice(&len.to_be_bytes());
        b
    }

    fn xyz_tag(c: [f64; 3]) -> Vec<u8> {
        let mut t = b"XYZ \0\0\0\0".to_vec();
        c.iter().for_each(|v| t.extend(((v * 65536.0).round() as i32).to_be_bytes()));
        t
    }

    #[test]
    fn a_display_profile_says_its_facts_and_draws_its_gamut() {
        let mut desc = b"desc\0\0\0\0\0\0\0\x05sRGB\0".to_vec();
        desc.resize(100, 0);
        let gamma = [&b"curv\0\0\0\0\0\0\0\x01"[..], &[2, 0x33]].concat();
        let b = profile(
            b"RGB ",
            &[
                (b"desc", desc),
                (b"wtpt", xyz_tag([0.9642, 1.0, 0.8249])),
                (b"rXYZ", xyz_tag([0.4361, 0.2225, 0.0139])),
                (b"gXYZ", xyz_tag([0.3851, 0.7169, 0.0971])),
                (b"bXYZ", xyz_tag([0.1431, 0.0606, 0.7141])),
                (b"rTRC", gamma.clone()),
                (b"gTRC", gamma.clone()),
                (b"bTRC", gamma),
            ],
        );
        assert_eq!(crate::detect::detect_name(&b, "screen.icc").format.id, "icc");
        let o = read(&Src::mem(&b)).unwrap();
        assert_eq!(o.lead, ["sRGB", "RGB display", "ICC v4.3"]);
        assert_eq!((o.get("made"), o.get("tone curve")), (Some("2026-12-04 09:30:00"), Some("gamma 2.20")));
        assert_eq!(o.get("red"), Some("x 0.6485, y 0.3309 (XYZ 0.4361 0.2225 0.0139)"));
        assert_eq!(o.get("tags"), Some("desc wtpt rXYZ gXYZ bXYZ rTRC gTRC bTRC"));
        assert!(matches!(&o.body, Some(Body::Image { src, .. }) if src.starts_with("data:image/svg+xml")));
        for cut in 0..b.len() {
            read(&Src::mem(&b[..cut]));
        }
        for at in 0..b.len() {
            let mut bad = b.clone();
            bad[at] ^= 0xff;
            read(&Src::mem(&bad));
        }
    }

    #[test]
    fn a_profile_without_primaries_lists_its_tags() {
        let mut mluc = b"mluc\0\0\0\0\0\0\0\x01\0\0\0\x0cenUS\0\0\0\x08\0\0\0\x1c".to_vec();
        mluc.extend("Coat".encode_utf16().flat_map(u16::to_be_bytes));
        let para = [
            &b"para\0\0\0\0\0\x03\0\0"[..],
            &[0, 2, 0x66, 0x66],
            &[0, 0, 0xf2, 0xa7],
            &[0, 0, 0x0d, 0x59],
            &[0, 0, 0x13, 0xd0],
            &[0, 0, 0x0a, 0x5b],
        ]
        .concat();
        let b = profile(b"CMYK", &[(b"desc", mluc), (b"A2B0", b"mft2\0\0\0\0rest".to_vec()), (b"kTRC", para)]);
        let o = read(&Src::mem(&b)).unwrap();
        assert_eq!(o.lead, ["Coat", "CMYK display", "ICC v4.3"]);
        assert_eq!(o.get("grey tone curve"), Some("the sRGB curve (gamma 2.4 with a linear toe)"));
        let Some(Body::Table { rows, .. }) = &o.body else { panic!("no table") };
        assert_eq!(rows[1], ["A2B0", "device to connection space, perceptual", "mft2", "12 B"]);
    }
}
