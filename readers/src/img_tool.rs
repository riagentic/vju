//! The pictures no decoder here opens — HEIC, JPEG XL, JPEG 2000,
//! JPEG-LS: their own headers say what they hold, and an installed tool
//! (`heif-dec`, `djxl`, `opj_decompress`, `ffmpeg`, ImageMagick) turns
//! them into a PNG, once, kept beside the other decoded copies. With no
//! tool the facts still stand, and the view says what would decode it.

use crate::img_pic::*;

/// What a header said: the picture's size, if it gave one, and its facts.
type Said = (Option<(usize, usize)>, Vec<(&'static str, String)>);

/// What a file's header says of it: its size when the header gives one,
/// and its facts. Nothing is decoded.
pub fn facts(id: &str, b: &[u8]) -> Said {
    match id {
        "heic" => heic(b),
        "jxl" => jxl(b),
        "jp2" => jp2(b),
        "jls" => jls(b),
        _ => (None, Vec::new()),
    }
}

/// The boxes in `b`: `(type, body)`, each a 32-bit size (1: a 64-bit one
/// follows; 0: to the end) and four letters. Ends at the first box that
/// does not fit.
fn boxes(b: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    let mut i = 0;
    while out.len() < 4096
        && let (Ok(size), Ok(kind)) = (be32(b, i), at(b, i + 4, 4))
    {
        let (head, size) = match size {
            0 => (8, b.len() - i),
            1 => match (be32(b, i + 8), be32(b, i + 12)) {
                (Ok(0), Ok(low)) => (16, low),
                _ => break,
            },
            n => (8, n),
        };
        let Some(body) = i.checked_add(size).and_then(|end| b.get(i + head..end)) else { break };
        out.push((kind, body));
        i += size.max(head);
    }
    out
}

/// The first box of that type among `list`.
fn find<'a>(list: &[(&'a [u8], &'a [u8])], kind: &[u8; 4]) -> Option<&'a [u8]> {
    list.iter().find(|(k, _)| k == kind).map(|(_, body)| *body)
}

/// What a colour code of ISO 23091 names: primaries, then transfer.
fn nclx(primaries: usize, transfer: usize) -> String {
    let p = match primaries {
        1 => "BT.709",
        9 => "BT.2020",
        11 | 12 => "Display P3",
        _ => "",
    };
    let t = match transfer {
        1 | 6 | 14 | 15 => "",
        8 => " (linear)",
        13 => " (sRGB curve)",
        16 => " (PQ, HDR)",
        18 => " (HLG, HDR)",
        _ => "",
    };
    if p.is_empty() { format!("primaries {primaries}, transfer {transfer}") } else { format!("{p}{t}") }
}

/// A HEIF file (HEIC, and AVIF's container): its brand, the size and
/// depth of its picture, how it is coded and tiled, its colour, and the
/// Exif block a camera wrote.
fn heic(b: &[u8]) -> Said {
    let mut facts = Vec::new();
    let top = boxes(b);
    if let Some(ftyp) = find(&top, b"ftyp") {
        facts.push(("brand", text(ftyp.get(..4).unwrap_or_default())));
    }
    let meta = find(&top, b"meta").and_then(|m| m.get(4..)).map(boxes).unwrap_or_default();
    // The item list: each entry names what one item is.
    let mut kinds: Vec<(String, usize)> = Vec::new();
    if let Some(iinf) = find(&meta, b"iinf") {
        let wide = px8(iinf, 0) != 0;
        for (kind, infe) in boxes(iinf.get(if wide { 8 } else { 6 }..).unwrap_or_default()) {
            let at = match px8(infe, 0) {
                2 => 8,
                3 => 10,
                _ => continue,
            };
            if let (b"infe", Some(item)) = (kind, infe.get(at..at + 4)) {
                let name = text(item);
                match kinds.iter_mut().find(|(k, _)| *k == name) {
                    Some((_, n)) => *n += 1,
                    None => kinds.push((name, 1)),
                }
            }
        }
    }
    let count = |kind: &str| kinds.iter().find(|(k, _)| k == kind).map_or(0, |(_, n)| *n);
    let coded = [("hvc1", "HEVC"), ("av01", "AV1"), ("avc1", "AVC"), ("j2k1", "JPEG 2000"), ("jpeg", "JPEG")]
        .into_iter()
        .find(|(kind, _)| count(kind) > 0);
    if let Some((kind, name)) = coded {
        facts.push(("codec", name.to_string()));
        match (count("grid"), count(kind)) {
            (0, 1) => {}
            (0, n) => facts.push(("images", n.to_string())),
            (_, n) => facts.push(("tiles", format!("{n}, joined in a grid"))),
        }
    }
    // The properties, and which of them the primary item (the picture
    // itself, not a tile or a thumbnail) has: the association box lists,
    // for each item, indexes into the property list.
    let iprp = find(&meta, b"iprp").map(boxes).unwrap_or_default();
    let all = find(&iprp, b"ipco").map(boxes).unwrap_or_default();
    let primary = find(&meta, b"pitm").and_then(|p| if px8(p, 0) == 0 { be16(p, 4).ok() } else { be32(p, 4).ok() });
    let mut props = Vec::new();
    if let (Some(primary), Some(ipma)) = (primary, find(&iprp, b"ipma")) {
        let (wide_id, wide_index) = (px8(ipma, 0) != 0, px8(ipma, 3) & 1 != 0);
        let mut i = 8;
        for _ in 0..be32(ipma, 4).unwrap_or(0).min(4096) {
            let Ok(item) = (if wide_id { be32(ipma, i) } else { be16(ipma, i) }) else { break };
            i += if wide_id { 4 } else { 2 };
            let n = px8(ipma, i) as usize;
            i += 1;
            for _ in 0..n {
                let index = if wide_index { be16(ipma, i).unwrap_or(0) & 0x7fff } else { px8(ipma, i) as usize & 0x7f };
                i += if wide_index { 2 } else { 1 };
                if let (true, Some(prop)) = (item == primary, index.checked_sub(1).and_then(|k| all.get(k))) {
                    props.push(*prop);
                }
            }
        }
    }
    // No association read: every property, the largest size standing
    // for the picture's.
    let associated = !props.is_empty();
    if !associated {
        props = all;
    }
    let mut size = None;
    for (kind, body) in &props {
        match *kind {
            b"ispe" => {
                if let (Ok(w), Ok(h)) = (be32(body, 4), be32(body, 8))
                    && size.is_none_or(|(sw, sh)| !associated && w * h > sw * sh)
                {
                    size = Some((w, h));
                }
            }
            // A clean aperture: the part of the coded picture that is shown.
            b"clap" => {
                if let (Ok(w), Ok(wd), Ok(h), Ok(hd)) = (be32(body, 0), be32(body, 4), be32(body, 8), be32(body, 12))
                    && wd > 0
                    && hd > 0
                {
                    size = Some((w / wd, h / hd));
                }
            }
            b"pixi" if !facts.iter().any(|f| f.0 == "depth") => {
                let n = px8(body, 4) as usize;
                let bits: Vec<String> = (0..n.min(4)).map(|c| px8(body, 5 + c).to_string()).collect();
                facts.push(("depth", format!("{} bits, {n} channels", bits.first().cloned().unwrap_or_default())));
            }
            b"colr" if !facts.iter().any(|f| f.0 == "colour space") => match body.get(..4) {
                Some(b"nclx") => {
                    let (p, t) = (be16(body, 4).unwrap_or(0), be16(body, 6).unwrap_or(0));
                    facts.push(("colour space", nclx(p, t)));
                }
                Some(b"prof" | b"rICC") => {
                    // An ICC profile names itself in its `desc` tag.
                    let name = crate::img_pic::icc_name(&body[4..]).unwrap_or_default();
                    facts.push(("colour space", format!("ICC profile {name}").trim().to_string()));
                }
                _ => {}
            },
            b"irot" if px8(body, 0) & 3 != 0 => {
                facts.push(("rotation", format!("{}° anticlockwise", (px8(body, 0) & 3) as usize * 90)));
                if px8(body, 0) & 1 == 1 {
                    size = size.map(|(w, h)| (h, w));
                }
            }
            _ => {}
        }
    }
    if find(&top, b"moov").is_some() {
        facts.push(("sequence", "it holds an image sequence".into()));
    }
    // The camera's block: `Exif`, two zeros, then a TIFF header.
    if let Some(at) = b.windows(10).position(|w| w == b"Exif\0\0II*\0" || w == b"Exif\0\0MM\0*") {
        facts.extend(crate::img::exif_tiff(&b[at + 6..], false).0);
    }
    (size, facts)
}

/// Bits of a JPEG XL codestream, the low bit of each byte first.
struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn take(&mut self, n: usize) -> usize {
        let mut v = 0;
        for k in 0..n {
            v |= ((px8(self.b, self.at / 8) >> (self.at % 8) & 1) as usize) << k;
            self.at += 1;
        }
        v
    }

    /// One of four ways to write a number, chosen by two bits.
    fn pick(&mut self, bits: [usize; 4]) -> usize {
        let n = bits[self.take(2)];
        self.take(n)
    }
}

/// A JPEG XL file: bare codestream or boxed. Its size is the first thing
/// the codestream says.
fn jxl(b: &[u8]) -> Said {
    let mut facts = Vec::new();
    let stream = if b.starts_with(&[0xff, 0x0a]) {
        facts.push(("container", "bare codestream".to_string()));
        Some(b)
    } else {
        let top = boxes(b);
        facts.push(("container", "ISO boxes".to_string()));
        if find(&top, b"jbrd").is_some() {
            facts.push(("holds", "a JPEG, recompressed without loss".into()));
        }
        if find(&top, b"Exif").is_some() {
            facts.push(("metadata", "Exif".into()));
        }
        // Whole in `jxlc`, or in parts: the first `jxlp` (after its
        // counter) opens it.
        find(&top, b"jxlc").or_else(|| find(&top, b"jxlp").and_then(|p| p.get(4..)))
    };
    let Some(stream) = stream.filter(|s| s.starts_with(&[0xff, 0x0a])) else { return (None, facts) };
    let mut bits = Bits { b: stream, at: 16 };
    let small = bits.take(1) == 1;
    let side = |bits: &mut Bits| if small { (bits.take(5) + 1) * 8 } else { bits.pick([9, 13, 18, 30]) + 1 };
    let h = side(&mut bits);
    let w = match bits.take(3) {
        0 => side(&mut bits),
        ratio => {
            let (n, d) = [(1, 1), (12, 10), (4, 3), (3, 2), (16, 9), (5, 4), (2, 1)][ratio - 1];
            h * n / d
        }
    };
    (Some((w, h)), facts)
}

/// A JPEG 2000 file (boxed JP2/JPX, or a bare codestream): size, depth,
/// components, tiles and whether its wavelet loses anything.
fn jp2(b: &[u8]) -> Said {
    let mut facts = Vec::new();
    let mut size = None;
    let stream = if b.starts_with(&[0xff, 0x4f, 0xff, 0x51]) {
        facts.push(("container", "bare codestream".to_string()));
        Some(b)
    } else {
        let top = boxes(b);
        if let Some(ftyp) = find(&top, b"ftyp") {
            facts.push(("brand", text(ftyp.get(..4).unwrap_or_default())));
        }
        let head = find(&top, b"jp2h").map(boxes).unwrap_or_default();
        if let Some(colr) = find(&head, b"colr") {
            let space = match (px8(colr, 0), be32(colr, 3).unwrap_or(0)) {
                (1, 16) => "sRGB".to_string(),
                (1, 17) => "greyscale".to_string(),
                (1, 18) => "sYCC".to_string(),
                (1, n) => format!("enumerated ({n})"),
                _ => "ICC profile".to_string(),
            };
            facts.push(("colour space", space));
        }
        find(&top, b"jp2c")
    };
    // The codestream's SIZ segment, then its coding style (COD).
    if let Some(s) = stream.filter(|s| s.starts_with(&[0xff, 0x4f, 0xff, 0x51])) {
        let f = |i: usize| be32(s, i).unwrap_or(0);
        let (w, h) = (f(8).saturating_sub(f(16)), f(12).saturating_sub(f(20)));
        size = Some((w, h));
        let parts = be16(s, 40).unwrap_or(0);
        let depth = px8(s, 42);
        facts.push((
            "depth",
            format!(
                "{} bits{}, {parts} components",
                (depth & 0x7f) + 1,
                if depth & 0x80 != 0 { " signed" } else { "" }
            ),
        ));
        let (tw, th) = (f(24).max(1), f(28).max(1));
        let tiles = (f(8).saturating_sub(f(32))).div_ceil(tw) * (f(12).saturating_sub(f(36))).div_ceil(th);
        if tiles > 1 {
            facts.push(("tiles", format!("{tiles} of {tw} × {th}")));
        }
        let mut i = 4 + be16(s, 4).unwrap_or(0);
        for _ in 0..64 {
            let (Ok(mark), Ok(len)) = (be16(s, i), be16(s, i + 2)) else { break };
            if mark == 0xff52 {
                facts.push(("layers", be16(s, i + 6).unwrap_or(0).to_string()));
                facts.push(("resolution levels", (px8(s, i + 9) as usize + 1).to_string()));
                let wavelet = if px8(s, i + 13) == 1 { "lossless (5/3 wavelet)" } else { "lossy (9/7 wavelet)" };
                facts.push(("compression", wavelet.into()));
                break;
            }
            if mark == 0xff90 || mark >> 8 != 0xff {
                break;
            }
            i += 2 + len;
        }
    }
    (size, facts)
}

/// A JPEG-LS file: its frame header (size, depth, components) and how
/// near to lossless its scan is.
fn jls(b: &[u8]) -> Said {
    let mut facts = Vec::new();
    let mut size = None;
    let mut i = 2;
    for _ in 0..64 {
        let (Ok(mark), Ok(len)) = (be16(b, i), be16(b, i + 2)) else { break };
        match mark {
            0xfff7 => {
                size = Some((be16(b, i + 7).unwrap_or(0), be16(b, i + 5).unwrap_or(0)));
                facts.push(("depth", format!("{} bits, {} components", px8(b, i + 4), px8(b, i + 9))));
            }
            0xffda => {
                let near = px8(b, i + 5 + px8(b, i + 4) as usize * 2);
                let how = if near == 0 { "lossless".to_string() } else { format!("near-lossless (±{near})") };
                facts.push(("compression", how));
                break;
            }
            _ if mark >> 8 != 0xff => break,
            _ => {}
        }
        i += 2 + len;
    }
    (size, facts)
}

/// The tools that decode `id`, in the order they are tried: the
/// program, then its arguments (`{in}` and `{out}` are the two paths).
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
fn tools(id: &str) -> Vec<&'static [&'static str]> {
    const FFMPEG: &[&str] = &["ffmpeg", "-v", "error", "-nostdin", "-y", "-i", "{in}", "-frames:v", "1", "{out}"];
    const MAGICK: &[&str] = &["magick", "{in}[0]", "{out}"];
    const CONVERT: &[&str] = &["convert", "{in}[0]", "{out}"];
    let mut tools: Vec<&[&str]> = match id {
        "heic" => vec![&["heif-dec", "{in}", "{out}"], &["heif-convert", "{in}", "{out}"], FFMPEG, MAGICK, CONVERT],
        "jxl" => vec![&["djxl", "{in}", "{out}"], FFMPEG, MAGICK, CONVERT],
        "jp2" => vec![&["opj_decompress", "-i", "{in}", "-o", "{out}"], FFMPEG, MAGICK, CONVERT],
        _ => vec![FFMPEG, MAGICK, CONVERT],
    };
    // Windows' own `convert` changes a disk's file system.
    if cfg!(windows) {
        tools.retain(|t| t[0] != CONVERT[0]);
    }
    tools
}

/// `path` as a PNG, by the first installed tool that decodes it: each
/// gets 30 seconds and a file of its own to write, which is read and
/// removed. No tool, or none that could: the reason names them.
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
pub fn convert(path: &std::path::Path, id: &str) -> Result<Vec<u8>, String> {
    use std::time::{Duration, Instant};
    let input = std::path::absolute(path).map_err(|e| e.to_string())?;
    let dir = crate::util::cache_dir("img");
    let out = dir.join(format!("tool-{}.png", std::process::id()));
    let (mut tried, mut failed) = (Vec::new(), Vec::new());
    for tool in tools(id) {
        let mut cmd = crate::util::tool(&tool[..1]);
        for arg in &tool[1..] {
            cmd.arg(arg.replace("{in}", &input.to_string_lossy()).replace("{out}", &out.to_string_lossy()));
        }
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        // A file planted at the tool's output name is cleared first.
        _ = std::fs::remove_file(&out);
        tried.push(tool[0]);
        let budget = Duration::from_secs(30);
        let ran = crate::util::run_with_timeout(cmd, Instant::now() + budget, budget, tool[0]);
        let png = std::fs::read(&out).ok().filter(|p| p.starts_with(b"\x89PNG\r\n\x1a\n"));
        _ = std::fs::remove_file(&out);
        match (ran, png) {
            (Ok(status), Some(png)) if status.success() => return Ok(png),
            (Err(e), _) if e.starts_with("cannot run") => {}
            _ => failed.push(tool[0]),
        }
    }
    Err(if failed.is_empty() {
        format!("no tool that decodes it is installed (one of: {})", tried.join(", "))
    } else {
        format!("the installed {} could not decode it", failed.join(" and "))
    })
}

/// No tool can be run here (a browser tab, a phone, a test).
#[cfg(any(test, target_arch = "wasm32", target_os = "android"))]
pub fn convert(_path: &std::path::Path, _id: &str) -> Result<Vec<u8>, String> {
    Err("it needs a decoding tool, and none can be run here".into())
}

/// A PNG's size, from its header.
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    png.starts_with(b"\x89PNG\r\n\x1a\n").then_some(())?;
    Some((be32(png, 16).ok()? as u32, be32(png, 20).ok()? as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
    }

    fn get<'a>(facts: &'a [(&'static str, String)], k: &str) -> Option<&'a str> {
        facts.iter().find(|f| f.0 == k).map(|f| f.1.as_str())
    }

    #[test]
    fn a_heic_says_its_size_depth_and_tiles() {
        let infe = |kind: &[u8; 4]| boxed(b"infe", &[&[2, 0, 0, 0, 0, 1, 0, 0][..], kind, b"\0"].concat());
        let iinf = boxed(b"iinf", &[&[0, 0, 0, 0, 0, 3][..], &infe(b"hvc1"), &infe(b"hvc1"), &infe(b"grid")].concat());
        let ispe = |w: u32, h: u32| boxed(b"ispe", &[&[0u8; 4][..], &w.to_be_bytes(), &h.to_be_bytes()].concat());
        let colr = boxed(b"colr", b"nclx\0\x0c\0\x0d\0\x06\x80");
        let ipco = boxed(
            b"ipco",
            &[ispe(512, 512), ispe(4032, 3024), ispe(320, 240), boxed(b"pixi", &[0, 0, 0, 0, 3, 10, 10, 10]), colr]
                .concat(),
        );
        // Item 1 is the picture: properties 2 (its size), 4 and 5.
        let pitm = boxed(b"pitm", &[0, 0, 0, 0, 0, 1]);
        let ipma = boxed(b"ipma", &[0, 0, 0, 0, 0, 0, 0, 2, 0, 2, 1, 1, 0, 1, 3, 2, 0x84, 5]);
        let iprp = boxed(b"iprp", &[ipco.clone(), ipma].concat());
        let meta = boxed(b"meta", &[&[0u8; 4][..], &pitm, &iinf, &iprp].concat());
        let file = [boxed(b"ftyp", b"heic\0\0\0\0mif1heic"), meta].concat();
        let (size, facts) = heic(&file);
        assert_eq!(size, Some((4032, 3024)));
        assert_eq!(get(&facts, "brand"), Some("heic"));
        assert_eq!(get(&facts, "codec"), Some("HEVC"));
        assert_eq!(get(&facts, "tiles"), Some("2, joined in a grid"));
        assert_eq!(get(&facts, "depth"), Some("10 bits, 3 channels"));
        assert_eq!(get(&facts, "colour space"), Some("Display P3 (sRGB curve)"));
        for end in 0..file.len() {
            heic(&file[..end]);
        }
        // With no association to read, the largest size stands.
        let meta = boxed(b"meta", &[&[0u8; 4][..], &boxed(b"iprp", &ipco)].concat());
        assert_eq!(heic(&[boxed(b"ftyp", b"heic"), meta].concat()).0, Some((4032, 3024)));
    }

    #[test]
    fn a_jpeg_xl_says_its_size_first() {
        // Small: (h / 8 - 1) in five bits, ratio 0, then the width's five.
        let small = |w: usize, h: usize| {
            let v = 1 | (h / 8 - 1) << 1 | (w / 8 - 1) << 9;
            vec![0xff, 0x0a, v as u8, (v >> 8) as u8]
        };
        assert_eq!(jxl(&small(64, 32)).0, Some((64, 32)));
        // Large: a 13-bit height less one, then ratio 3 (3:2).
        let v: u32 = 1 << 1 | 1999 << 3 | 4 << 16;
        let large = [&[0xff, 0x0a][..], &v.to_le_bytes()].concat();
        assert_eq!(jxl(&large).0, Some((3000, 2000)));
        // Boxed: the codestream's first part.
        let file = [
            boxed(b"JXL ", b"\r\n\x87\n"),
            boxed(b"ftyp", b"jxl \0\0\0\0jxl "),
            boxed(b"jxlp", &[&[0u8; 4][..], &small(8, 8)].concat()),
        ]
        .concat();
        let (size, facts) = jxl(&file);
        assert_eq!((size, get(&facts, "container")), (Some((8, 8)), Some("ISO boxes")));
        for end in 0..file.len() {
            jxl(&file[..end]);
        }
    }

    #[test]
    fn a_jpeg_2000_says_its_size_tiles_and_wavelet() {
        let mut s = vec![0xff, 0x4f, 0xff, 0x51, 0, 47, 0, 0];
        for n in [640u32, 480, 0, 0, 256, 256, 0, 0] {
            s.extend(n.to_be_bytes());
        }
        s.extend([0, 3, 7, 1, 1, 7, 1, 1, 7, 1, 1]);
        s.extend([0xff, 0x52, 0, 12, 0, 0, 0, 1, 1, 5, 4, 4, 0, 1]);
        let (size, facts) = jp2(&s);
        assert_eq!(size, Some((640, 480)));
        assert_eq!(get(&facts, "depth"), Some("8 bits, 3 components"));
        assert_eq!(get(&facts, "tiles"), Some("6 of 256 × 256"));
        assert_eq!(get(&facts, "compression"), Some("lossless (5/3 wavelet)"));
        assert_eq!(get(&facts, "resolution levels"), Some("6"));
        let colr = boxed(b"colr", &[1, 0, 0, 0, 0, 0, 16]);
        let file = [boxed(b"jP  ", b"\r\n\x87\n"), boxed(b"jp2h", &colr), boxed(b"jp2c", &s)].concat();
        let (size, facts) = jp2(&file);
        assert_eq!((size, get(&facts, "colour space")), (Some((640, 480)), Some("sRGB")));
        for end in 0..file.len() {
            jp2(&file[..end]);
        }
    }

    #[test]
    fn a_jpeg_ls_says_its_frame() {
        let b = [
            &[0xff, 0xd8, 0xff, 0xf7, 0, 11, 8, 0, 30, 0, 40, 1, 1, 0x11, 0][..],
            &[0xff, 0xda, 0, 8, 1, 1, 0, 2, 0, 0],
        ]
        .concat();
        let (size, facts) = jls(&b);
        assert_eq!(size, Some((40, 30)));
        assert_eq!(get(&facts, "depth"), Some("8 bits, 1 components"));
        assert_eq!(get(&facts, "compression"), Some("near-lossless (±2)"));
        for end in 0..b.len() {
            jls(&b[..end]);
        }
    }
}
