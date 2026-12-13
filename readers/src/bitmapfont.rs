//! Fonts that are not sfnt, Type 1 or CFF: bitmap fonts drawn as a glyph
//! sheet, and the files that describe a font (metrics, sources,
//! descriptors — `font_misc.rs`). This module is their door: what the
//! detector asks and what a file of theirs reads as. Every offset, count
//! and size comes from the file and is checked: a cut or lying font reads
//! as less, never as a panic.

use crate::font_misc as misc;
use crate::registry::{self, Format};
use crate::schema::{Body, Doc};
use crate::sig::Hit;
use crate::util;
use std::path::Path;

/// The glyphs kept from one font, the glyphs drawn on its sheet, the
/// longest side of a glyph that is drawn, the fonts listed from one
/// `.fon`, and the most a sheet's SVG weighs.
const MAX_GLYPHS: usize = 4096;
const SHEET: usize = 512;
const MAX_SIDE: usize = 256;
const MAX_FONTS: usize = 64;
const SVG_CAP: usize = 4 * 1024 * 1024;
/// The most a gzipped font inflates to.
const GZ_CAP: u64 = 32 * 1024 * 1024;

/// A code no character has: a glyph nothing maps to.
const NO_CODE: u32 = u32::MAX;

pub(crate) fn u16le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

pub(crate) fn u32le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

pub(crate) fn u16be(b: &[u8], at: usize) -> Option<u16> {
    u16le(b, at).map(u16::swap_bytes)
}

pub(crate) fn u32be(b: &[u8], at: usize) -> Option<u32> {
    u32le(b, at).map(u32::swap_bytes)
}

/// `len` bytes of `b` from `off`, when the file holds them all.
pub(crate) fn part(b: &[u8], off: usize, len: usize) -> Option<&[u8]> {
    b.get(off..off.checked_add(len)?)
}

/// A NUL-ended (or whole) run of bytes as text, Latin-1, trimmed.
pub(crate) fn cstr(b: &[u8]) -> String {
    b.iter().take_while(|c| **c != 0).map(|c| *c as char).collect::<String>().trim().to_string()
}

// ---- the door ----

/// By signature, when no core signature matched (see `sig/sec.rs`).
pub(crate) fn sig_magic(head: &[u8]) -> Option<Hit> {
    let id = binary_kind(head, false).or_else(|| text_kind(&String::from_utf8_lossy(&head[..head.len().min(4096)])))?;
    Some(match id {
        "pcf" => (id, "PCF font header"),
        "psfont" => (id, "PC Screen Font header"),
        "bmfont" => (id, "BMFont header"),
        "winfnt" => (id, "Windows font resource header"),
        "pfmetrics" => (id, "Type 1 metrics header"),
        "bdffont" => (id, "BDF font header"),
        "afm" => (id, "Adobe font metrics header"),
        "flf" => (id, "FIGlet font header"),
        "tlf" => (id, "TOIlet font header"),
        "unihex" => (id, "Unifont glyph lines"),
        _ => (id, "font source header"),
    })
}

/// A closer look at what the core named `id`: a gzipped PCF or PSF, a
/// Windows `.fon` (an executable holding only fonts), a BMFont or a
/// designspace in XML.
pub(crate) fn sig_refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "gzip" => match binary_kind(&gunzip(head, 4096)?, true)? {
            "pcf" => Some(("pcf", "a gzipped PCF font")),
            "psfont" => Some(("psfont", "a gzipped PC Screen Font")),
            _ => None,
        },
        "exe" => (!fon_fonts(head).0.is_empty()).then_some(("winfnt", "font resources and no code")),
        "xml" => match xml_kind(&String::from_utf8_lossy(&head[..head.len().min(4096)]))? {
            "bmfont" => Some(("bmfont", "a BMFont descriptor in XML")),
            id => Some((id, "a designspace document")),
        },
        _ => None,
    }
}

/// A text file with no core lead; `true` marks a weak lead.
pub(crate) fn sig_text(text: &str) -> Option<(Hit, bool)> {
    text_kind(text).map(|id| ((id, "its first lines say so"), false))
}

/// What `b` is by its first bytes, when it is a binary of this module's
/// (`head`: only the file's head is in hand, so sizes are not checked).
fn binary_kind(b: &[u8], head: bool) -> Option<&'static str> {
    let whole = |claimed: u32| claimed as usize == b.len() || (b.len() >= 1 << 20 && claimed as usize > b.len());
    match b {
        [1, b'f', b'c', b'p', ..] => Some("pcf"),
        [0x72, 0xb5, 0x4a, 0x86, ..] => Some("psfont"),
        [0x36, 0x04, mode, size, ..]
            if *mode <= 7
                && (1..=64).contains(size)
                && (head || b.len() >= 4 + usize::from(*size) * if mode & 1 == 1 { 512 } else { 256 }) =>
        {
            Some("psfont")
        }
        [b'B', b'M', b'F', 3, ..] => Some("bmfont"),
        [0, 2 | 3, ..] if b.len() >= 118 && whole(u32le(b, 2)?) && u16le(b, 66)? & !1 == 0 => Some("winfnt"),
        [0, 1, ..] if b.len() >= 117 && whole(u32le(b, 2)?) && u16le(b, 66)? == 0x81 => Some("pfmetrics"),
        _ => None,
    }
}

/// What a text is by its first lines, when it is a text of this module's.
fn text_kind(text: &str) -> Option<&'static str> {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    let starts = |p: &str| t.starts_with(p);
    if starts("STARTFONT ") {
        Some("bdffont")
    } else if starts("StartFontMetrics") || starts("StartCompFontMetrics") || starts("StartMasterFontMetrics") {
        Some("afm")
    } else if starts("flf2a") {
        Some("flf")
    } else if starts("tlf2a") {
        Some("tlf")
    } else if starts("info face=") {
        Some("bmfont")
    } else if unihex_lines(t) {
        Some("unihex")
    } else {
        None
    }
}

/// What an XML document is by its root, when it is one of this module's.
fn xml_kind(text: &str) -> Option<&'static str> {
    if text.contains("<designspace") {
        Some("designspace")
    } else if text.contains("<font") && text.contains("<info ") && text.contains("face=") {
        Some("bmfont")
    } else {
        None
    }
}

/// Whether the first lines are Unifont's: a code, a colon, a glyph of 32
/// or 64 hex digits — at least three, and nothing else.
fn unihex_lines(t: &str) -> bool {
    let mut lines = t.lines().take(8).map(str::trim_end).peekable();
    let line = |l: &str| {
        l.split_once(':').is_some_and(|(code, bits)| {
            (4..=6).contains(&code.len())
                && matches!(bits.len(), 32 | 64)
                && code.bytes().chain(bits.bytes()).all(|c| c.is_ascii_hexdigit())
        })
    };
    let mut n = 0;
    while let Some(l) = lines.next() {
        // The last of the head's lines may be cut.
        if !line(l) && lines.peek().is_some() {
            return false;
        }
        n += usize::from(line(l));
    }
    n >= 3
}

/// The first `cap` bytes a gzip stream inflates to (fewer when it is
/// cut): `None` when it is no gzip stream at all.
fn gunzip(b: &[u8], cap: u64) -> Option<Vec<u8>> {
    use std::io::Read as _;
    if !b.starts_with(&[0x1f, 0x8b]) {
        return None;
    }
    let mut out = Vec::new();
    // A stream cut short still gave its head: what was read stands.
    _ = flate2::read::GzDecoder::new(b).take(cap).read_to_end(&mut out);
    (!out.is_empty()).then_some(out)
}

/// The whole file, when it is one of this module's, by its content or —
/// content saying nothing — by the id it was opened as. `None` is "not
/// mine".
pub(crate) fn read(fmt: &'static Format, path: &Path, bytes: &[u8]) -> Option<Doc> {
    let inflated = gunzip(bytes, GZ_CAP + 1);
    let gz = inflated.is_some();
    let b = inflated.as_deref().unwrap_or(bytes);
    let text = String::from_utf8_lossy(&b[..b.len().min(4096)]);
    let mine = |id: &str| registry::by_id(id).is_some_and(|f| crate::registry::Family::Font == f.family) && is_mine(id);
    let id = binary_kind(b, false)
        .or_else(|| text_kind(&text))
        .or_else(|| xml_kind(&text))
        .or_else(|| (!fon_fonts(b).0.is_empty()).then_some("winfnt"))
        .or_else(|| Some(fmt.id).filter(|id| mine(id)))?;
    let fmt = registry::by_id(id).unwrap_or(fmt);
    let mut doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    if gz {
        doc = doc.meta("packed", format!("gzip, {} inside", util::size(b.len() as u64)));
        if b.len() as u64 > GZ_CAP {
            return Some(doc.body(Body::unsupported("the gzipped font inflates past 32 MB: not read")));
        }
    }
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let read = match id {
        "bdffont" => bdf(&String::from_utf8_lossy(b)).map(|f| sheet_doc(doc.clone(), f)),
        "pcf" => pcf(b).map(|f| sheet_doc(doc.clone(), f)),
        "psfont" => psf(b).map(|f| sheet_doc(doc.clone(), f)),
        "unihex" => Some(sheet_doc(doc.clone(), unihex(&String::from_utf8_lossy(b)))),
        "winfnt" => fon(doc.clone(), b),
        "bmfont" => misc::bmfont(doc.clone(), b),
        "flf" | "tlf" => misc::figlet(doc.clone(), b, &name),
        "afm" => misc::afm(doc.clone(), &String::from_utf8_lossy(b)),
        "pfmetrics" => misc::pfm(doc.clone(), b),
        "designspace" => misc::designspace(doc.clone(), &String::from_utf8_lossy(b)),
        _ => None,
    };
    Some(read.unwrap_or_else(|| {
        let why = format!("{}: its content does not read as one", fmt.label());
        // Named as one of these and not one: words are still shown as words.
        match std::str::from_utf8(b) {
            Ok(raw) => {
                let (text, cut) = util::cap_text(raw);
                let doc = if cut { doc.note("only the first 2 MB are shown") } else { doc };
                doc.note(format!("{why}; shown as text")).body(Body::Text {
                    text,
                    lang: Some("text".into()),
                    mono: true,
                    lines: raw.lines().count(),
                })
            }
            Err(_) => doc.summary(format!("{} · not read", fmt.label())).body(Body::unsupported(why)),
        }
    }))
}

/// The ids this module reads.
fn is_mine(id: &str) -> bool {
    matches!(
        id,
        "bdffont"
            | "pcf"
            | "psfont"
            | "unihex"
            | "winfnt"
            | "bmfont"
            | "flf"
            | "tlf"
            | "afm"
            | "pfmetrics"
            | "designspace"
    )
}

// ---- a bitmap font, and its sheet ----

/// One glyph: the character it is for, its bitmap (rows of
/// `(w + 7) / 8` bytes, the leftmost pixel the top bit), where the
/// bitmap sits from the pen (`left`) and above the baseline (`top`), and
/// how far the pen moves.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Glyph {
    pub code: u32,
    pub w: usize,
    pub h: usize,
    pub bits: Vec<u8>,
    pub left: i32,
    pub top: i32,
    pub adv: i32,
}

impl Glyph {
    fn get(&self, x: usize, y: usize) -> bool {
        self.bits.get(y * self.w.div_ceil(8) + x / 8).is_some_and(|b| b & (0x80 >> (x % 8)) != 0)
    }
}

/// A bitmap font: its names, its metadata, the glyphs kept (at most
/// [`MAX_GLYPHS`]) of the `total` it holds, and its line: `ascent` above
/// the baseline, `descent` below.
#[derive(Debug, Default)]
pub(crate) struct Face {
    pub name: String,
    pub style: String,
    pub meta: Vec<(String, String)>,
    pub notes: Vec<String>,
    pub glyphs: Vec<Glyph>,
    pub total: usize,
    pub ascent: i32,
    pub descent: i32,
    /// Code 32 is no space (a TeX font): the sample's gaps are blank.
    pub tex: bool,
}

impl Face {
    fn meta(&mut self, k: &str, v: impl Into<String>) {
        let v = v.into();
        if !v.trim().is_empty() {
            self.meta.push((k.to_string(), v));
        }
    }
}

/// The lines a sheet opens with, when the font has their letters.
const SAMPLE: [&str; 2] =
    ["The quick brown fox jumps over the lazy dog", "0123456789 .,:;!? ABCDEFGHIJKLMNOPQRSTUVWXYZ"];

/// `doc` with the font's facts and its sheet as the picture.
pub(crate) fn sheet_doc(mut doc: Doc, face: Face) -> Doc {
    let counted = util::counted(face.total, "glyph", "glyphs");
    let parts = [face.name.clone(), face.style.clone(), counted];
    let summary = parts.iter().filter(|p| !p.is_empty()).map(|p| &**p).collect::<Vec<_>>().join(" · ");
    doc = doc.summary(summary);
    for (k, v) in &face.meta {
        doc = doc.meta(k.clone(), v.clone());
    }
    for n in &face.notes {
        doc = doc.note(n.clone());
    }
    match sheet(&face) {
        Some((svg, width, height, drawn)) => {
            if drawn < face.total {
                doc = doc.note(format!("the sheet shows the first {drawn} of {} glyphs", face.total));
            }
            doc.body(Body::Image { src: util::data_url("image/svg+xml", svg.as_bytes()), width, height, frames: 1 })
        }
        None => doc.note("the font holds no bitmap that can be drawn"),
    }
}

/// The sheet: the sample lines set in the font (when it has the
/// letters), then its glyphs in rows, each row led by its first code.
/// The SVG, its size in pixels, and how many glyphs it shows.
fn sheet(face: &Face) -> Option<(String, u32, u32, usize)> {
    let mut glyphs: Vec<&Glyph> = face.glyphs.iter().filter(|g| g.w <= MAX_SIDE && g.h <= MAX_SIDE).collect();
    glyphs.sort_by_key(|g| g.code);
    if !glyphs.iter().any(|g| g.w > 0 && g.h > 0) {
        return None;
    }
    let shown = &glyphs[..glyphs.len().min(SHEET)];
    // The line every cell shares: the font's own, grown to hold a glyph
    // that leaves it.
    let side = |v: i32| v.clamp(-(MAX_SIDE as i32), MAX_SIDE as i32);
    let asc = shown.iter().map(|g| side(g.top)).max().unwrap_or(0).max(side(face.ascent)).max(1);
    let desc = shown.iter().map(|g| g.h as i32 - side(g.top)).max().unwrap_or(0).max(side(face.descent)).max(0);
    let cell_h = asc + desc;
    let cell_w = shown.iter().map(|g| side(g.adv).max(side(g.left).max(0) + g.w as i32)).max().unwrap_or(1).max(1);
    let cols: i32 = match cell_w {
        ..=12 => 32,
        13..=40 => 16,
        _ => 8,
    };
    let gap = 2 + cell_w / 8;
    let label = cell_h.clamp(6, 14);
    let margin = label * 5;
    let find = |c: char| glyphs.binary_search_by_key(&(c as u32), |g| g.code).ok().map(|i| glyphs[i]);
    let space = find(' ').filter(|_| !face.tex).map_or((cell_w / 2).max(1), |g| side(g.adv).max(1));
    // A sample line is set only in a font that has (nearly) all of it.
    let lines: Vec<&str> = SAMPLE
        .into_iter()
        .filter(|l| {
            let letters = l.chars().filter(|c| *c != ' ');
            letters.clone().filter(|c| find(*c).is_some()).count() * 10 >= letters.count() * 9
        })
        .collect();
    let line_w =
        |l: &str| l.chars().map(|c| if c == ' ' { space } else { find(c).map_or(space, |g| side(g.adv)) }).sum();
    let rows = shown.len().div_ceil(cols as usize) as i32;
    let grid_w = margin + cols * (cell_w + gap);
    let width = lines.iter().map(|l| line_w(l)).max().map_or(grid_w, |w: i32| (w + 2 * gap).max(grid_w));
    let top = lines.len() as i32 * (cell_h + gap) + if lines.is_empty() { 0 } else { 2 * gap };
    let height = top + rows * (cell_h + gap) + gap;
    let (mut ink, mut cells, mut text) = (String::new(), String::new(), String::new());
    let draw = |ink: &mut String, g: &Glyph, x0: i32, base: i32| {
        for y in 0..g.h {
            let mut x = 0;
            while x < g.w {
                let start = x;
                while x < g.w && g.get(x, y) {
                    x += 1;
                }
                if x > start {
                    let (px, py) = (x0 + side(g.left) + start as i32, base - side(g.top) + y as i32);
                    ink.push_str(&format!("M{px} {py}h{}v1h-{}z", x - start, x - start));
                }
                x += 1;
            }
        }
    };
    for (i, l) in lines.iter().enumerate() {
        let (mut x, base) = (gap, gap + i as i32 * (cell_h + gap) + asc);
        for c in l.chars() {
            match find(c).filter(|_| c != ' ') {
                Some(g) => {
                    draw(&mut ink, g, x, base);
                    x += side(g.adv);
                }
                None => x += space,
            }
        }
    }
    let mut drawn = 0;
    for (i, g) in shown.iter().enumerate() {
        let (col, row) = ((i % cols as usize) as i32, (i / cols as usize) as i32);
        let (x, y) = (margin + col * (cell_w + gap), top + row * (cell_h + gap));
        if col == 0 {
            let code = if g.code == NO_CODE { "—".to_string() } else { format!("{:04X}", g.code) };
            text.push_str(&format!("<text x=\"{}\" y=\"{}\">{code}</text>", gap, y + asc.min(cell_h)));
        }
        cells.push_str(&format!("M{x} {y}h{cell_w}v{cell_h}h-{cell_w}z"));
        // A sheet of noise would weigh megabytes: it stops, and says so.
        if ink.len() > SVG_CAP {
            break;
        }
        draw(&mut ink, g, x, y + asc);
        drawn += 1;
    }
    let ink = if ink.len() > SVG_CAP + (1 << 20) { String::new() } else { ink };
    // Small pixels are shown larger; a wide sheet as it is.
    let zoom = (1100 / width.max(1)).clamp(1, 4);
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {width} {height}\" \
         shape-rendering=\"crispEdges\"><rect width=\"{width}\" height=\"{height}\" fill=\"#fff\"/>\
         <path d=\"{cells}\" fill=\"#f1f1f1\"/><path d=\"{ink}\" fill=\"#000\"/>\
         <g font-family=\"monospace\" font-size=\"{label}\" fill=\"#888\">{text}</g></svg>",
        width * zoom,
        height * zoom
    );
    Some((svg, (width * zoom) as u32, (height * zoom) as u32, drawn))
}

/// Hex digits as bytes, the last odd digit a high nibble; a character
/// that is no digit ends them.
fn unhex(s: &str) -> Vec<u8> {
    let digits: Vec<u8> = s.bytes().map_while(|c| (c as char).to_digit(16).map(|d| d as u8)).collect();
    digits.chunks(2).map(|c| c[0] << 4 | c.get(1).copied().unwrap_or(0)).collect()
}

// ---- BDF ----

/// A BDF font: its properties, then each `STARTCHAR`'s code, advance,
/// box and rows of hex.
fn bdf(text: &str) -> Option<Face> {
    if !text.trim_start().starts_with("STARTFONT") {
        return None;
    }
    let mut face = Face::default();
    let mut props: Vec<(&str, String)> = Vec::new();
    let mut lines = text.lines().map(str::trim);
    let (mut bbox, mut g) = ([0i32; 4], None::<Glyph>);
    let nums = |s: &str| -> Vec<i32> { s.split_whitespace().take(8).filter_map(|n| n.parse().ok()).collect() };
    while let Some(line) = lines.next() {
        let (key, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(k, r)| (k, r.trim()));
        match key {
            "FONTBOUNDINGBOX" => {
                for (b, n) in bbox.iter_mut().zip(nums(rest)) {
                    *b = n;
                }
            }
            "STARTCHAR" => {
                face.total += 1;
                g = Some(Glyph {
                    code: NO_CODE,
                    w: bbox[0].max(0) as usize,
                    h: bbox[1].max(0) as usize,
                    left: bbox[2],
                    top: bbox[1].saturating_add(bbox[3]),
                    adv: bbox[0],
                    ..Glyph::default()
                });
            }
            "ENCODING" => {
                if let (Some(g), Some(code)) = (g.as_mut(), nums(rest).first().filter(|c| **c >= 0)) {
                    g.code = *code as u32;
                }
            }
            "DWIDTH" => {
                if let (Some(g), Some(dx)) = (g.as_mut(), nums(rest).first()) {
                    g.adv = *dx;
                }
            }
            "BBX" => {
                if let (Some(g), [w, h, x, y, ..]) = (g.as_mut(), &nums(rest)[..]) {
                    (g.w, g.h, g.left, g.top) = (*w.max(&0) as usize, *h.max(&0) as usize, *x, h.saturating_add(*y));
                }
            }
            "BITMAP" => {
                let Some(mut g) = g.take() else { continue };
                let keep = g.w <= MAX_SIDE && g.h <= MAX_SIDE && face.glyphs.len() < MAX_GLYPHS;
                let stride = g.w.div_ceil(8);
                for _ in 0..g.h.min(4 * MAX_SIDE) {
                    let Some(row) = lines.next().filter(|l| *l != "ENDCHAR") else { break };
                    if keep {
                        let mut row = unhex(row);
                        row.resize(stride, 0);
                        g.bits.extend(row);
                    }
                }
                if keep {
                    g.bits.resize(stride * g.h, 0);
                    face.glyphs.push(g);
                }
            }
            "FONT" if face.name.is_empty() => face.name = rest.to_string(),
            "COMMENT" | "STARTFONT" | "SIZE" | "CHARS" | "STARTPROPERTIES" | "ENDPROPERTIES" | "ENDCHAR"
            | "ENDFONT" | "SWIDTH" | "" => {
                if key == "SIZE"
                    && let [pt, x, y, ..] = &nums(rest)[..]
                {
                    face.meta("point size", format!("{pt} pt at {x}×{y} dpi"));
                }
            }
            _ if g.is_none() && props.len() < 128 => props.push((key, rest.trim_matches('"').to_string())),
            _ => {}
        }
    }
    let prop = |k: &str| props.iter().find(|p| p.0 == k).map(|p| p.1.clone()).unwrap_or_default();
    xlfd_facts(&mut face, &prop, bbox);
    Some(face)
}

/// What an X font's properties say, for BDF and PCF alike: its family
/// and style, its maker, its character set, its line.
fn xlfd_facts(face: &mut Face, prop: &dyn Fn(&str) -> String, bbox: [i32; 4]) {
    let logical = std::mem::take(&mut face.name);
    let family = prop("FAMILY_NAME");
    let slant = match prop("SLANT").as_str() {
        "I" => "Italic",
        "O" => "Oblique",
        _ => "",
    };
    face.style =
        [prop("WEIGHT_NAME"), slant.to_string()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    if !logical.is_empty() && logical != family {
        face.meta("logical name", logical.clone());
    }
    face.name = if family.is_empty() { logical } else { family };
    face.meta("foundry", prop("FOUNDRY"));
    let pixels = prop("PIXEL_SIZE");
    if !pixels.is_empty() {
        face.meta("pixel size", pixels);
    }
    if bbox[0] > 0 {
        face.meta("bounding box", format!("{}×{}", bbox[0], bbox[1]));
    }
    face.meta(
        "spacing",
        match prop("SPACING").as_str() {
            "C" => "character cell",
            "M" => "monospaced",
            "P" => "proportional",
            _ => "",
        },
    );
    let charset = [prop("CHARSET_REGISTRY"), prop("CHARSET_ENCODING")];
    face.meta("character set", charset.iter().filter(|s| !s.is_empty()).map(|s| &**s).collect::<Vec<_>>().join("-"));
    face.meta("copyright", prop("COPYRIGHT"));
    let line = |k: &str, or: i32| prop(k).parse::<i32>().unwrap_or(or);
    (face.ascent, face.descent) =
        (line("FONT_ASCENT", bbox[1].saturating_add(bbox[3])), line("FONT_DESCENT", bbox[3].saturating_neg()));
    face.meta("ascent / descent", format!("{} / {}", face.ascent, face.descent));
}

// ---- PCF ----

/// A PCF font: its tables by kind — properties, metrics, bitmaps,
/// encodings — each in the byte and bit order its own format word says.
fn pcf(b: &[u8]) -> Option<Face> {
    if !b.starts_with(b"\x01fcp") {
        return None;
    }
    let count = (u32le(b, 4)? as usize).min(64);
    // A table of kind `ty`: its format word and its bytes.
    let table = |ty: u32| -> Option<(u32, &[u8])> {
        let e = (0..count).map(|i| 8 + 16 * i).find(|e| u32le(b, *e) == Some(ty))?;
        let t = b.get(u32le(b, e + 12)? as usize..)?;
        let t = &t[..t.len().min(u32le(b, e + 8)? as usize)];
        Some((u32le(t, 0)?, t))
    };
    let r32 = |t: &[u8], at: usize, f: u32| if f & 4 != 0 { u32be(t, at) } else { u32le(t, at) }.map(|v| v as i32);
    let r16 = |t: &[u8], at: usize, f: u32| if f & 4 != 0 { u16be(t, at) } else { u16le(t, at) };
    let mut face = Face::default();
    // Properties: (name offset, is a string, value), then the strings.
    let mut props: Vec<(String, String)> = Vec::new();
    if let Some((f, t)) = table(1) {
        let n = (r32(t, 4, f).unwrap_or(0).max(0) as usize).min(256);
        let strings = (8 + 9 * n).next_multiple_of(4) + 4;
        let string = |at: i32| cstr(t.get(strings.saturating_add(at.max(0) as usize)..).unwrap_or(&[]));
        for i in 0..n {
            let e = 8 + 9 * i;
            let (Some(name), Some(is_string), Some(value)) = (r32(t, e, f), t.get(e + 4), r32(t, e + 5, f)) else {
                break;
            };
            props.push((string(name), if *is_string != 0 { string(value) } else { value.to_string() }));
        }
    }
    let prop = |k: &str| props.iter().find(|p| p.0 == k).map(|p| p.1.clone()).unwrap_or_default();
    face.name = prop("FONT");
    // Metrics: (left bearing, right bearing, width, ascent, descent).
    let (f, t) = table(4)?;
    let metrics: Vec<[i32; 5]> = if f & 0x100 != 0 {
        let n = usize::from(r16(t, 4, f)?);
        t.get(6..)?.as_chunks::<5>().0.iter().take(n).map(|m| m.map(|v| i32::from(v) - 0x80)).collect()
    } else {
        let n = (r32(t, 4, f)?.max(0) as usize).min(1 << 16);
        let rows = t.get(8..)?.as_chunks::<12>().0.iter().take(n);
        rows.map(|m| [0, 2, 4, 6, 8].map(|at| i32::from(r16(m, at, f).unwrap_or(0) as i16))).collect()
    };
    face.total = metrics.len();
    // Encodings: the glyph of each (high byte, low byte), 0xFFFF for none.
    let mut codes = vec![NO_CODE; metrics.len()];
    if let Some((f, t)) = table(32) {
        let v = |at: usize| r16(t, at, f).map(usize::from);
        let (lo2, hi2, lo1, hi1) = (v(4)?, v(6)?, v(8)?, v(10)?);
        if lo2 <= hi2 && lo1 <= hi1 && hi2 < 256 && hi1 < 256 {
            let cols = hi2 - lo2 + 1;
            for (i, g) in t.get(14..)?.as_chunks::<2>().0.iter().take(cols * (hi1 - lo1 + 1)).enumerate() {
                let g = usize::from(if f & 4 != 0 { u16::from_be_bytes(*g) } else { u16::from_le_bytes(*g) });
                if let Some(code) = codes.get_mut(g).filter(|c| **c == NO_CODE) {
                    *code = ((lo1 + i / cols) << 8 | (lo2 + i % cols)) as u32;
                }
            }
        }
    }
    // Bitmaps: an offset per glyph, four sizes (one per padding), the rows.
    if let Some((f, t)) = table(8) {
        let n = (r32(t, 4, f)?.max(0) as usize).min(metrics.len());
        let data = t.get(8usize.checked_add(4 * (r32(t, 4, f)?.max(0) as usize))?.checked_add(16)?..).unwrap_or(&[]);
        let (pad, unit) = (1usize << (f & 3), 1usize << (f >> 4 & 3));
        // Bytes within a scan unit are swapped when the byte order is not
        // the bit order; bits are turned when the lowest comes first.
        let (swap, turn) = ((f & 4 != 0) != (f & 8 != 0), f & 8 == 0);
        let mut order: Vec<usize> = (0..n).filter(|i| codes[*i] != NO_CODE).collect();
        order.sort_by_key(|i| codes[*i]);
        order.extend((0..n).filter(|i| codes[*i] == NO_CODE));
        for i in order.into_iter().take(MAX_GLYPHS) {
            let [lsb, rsb, adv, asc, desc] = metrics[i];
            let (w, h) = ((rsb - lsb).max(0) as usize, (asc + desc).max(0) as usize);
            let mut g = Glyph { code: codes[i], w, h, left: lsb, top: asc, adv, ..Glyph::default() };
            if w <= MAX_SIDE && h <= MAX_SIDE {
                let (stride, row) = (w.div_ceil(8).next_multiple_of(pad), w.div_ceil(8));
                let at = r32(t, 8 + 4 * i, f).unwrap_or(0).max(0) as usize;
                for y in 0..h {
                    for x in 0..row {
                        let p = if swap { x / unit * unit + (unit - 1 - x % unit) } else { x };
                        let byte = data.get(at.saturating_add(y * stride + p)).copied().unwrap_or(0);
                        g.bits.push(if turn { byte.reverse_bits() } else { byte });
                    }
                }
            }
            face.glyphs.push(g);
        }
    }
    let ink = metrics.iter().fold([0i32; 4], |b, m| [b[0].max(m[1] - m[0]), b[1].max(m[3] + m[4]), 0, b[3].min(-m[4])]);
    xlfd_facts(&mut face, &prop, ink);
    // The accelerators hold the font's line when no property does.
    if let Some((f, t)) = table(2).or_else(|| table(256)).filter(|_| prop("FONT_ASCENT").is_empty()) {
        (face.ascent, face.descent) = (r32(t, 12, f).unwrap_or(face.ascent), r32(t, 16, f).unwrap_or(face.descent));
    }
    Some(face)
}

// ---- PSF ----

/// A PC Screen Font, version 1 or 2: glyphs of one size, then — when the
/// header says so — the characters each glyph stands for.
fn psf(b: &[u8]) -> Option<Face> {
    let mut face = Face::default();
    let (v2, count, w, h, size, at, table) = if b.starts_with(&[0x72, 0xb5, 0x4a, 0x86]) {
        let v = |at: usize| u32le(b, at).map(|v| v as usize);
        (true, v(16)?, v(28)?, v(24)?, v(20)?, v(8)?, v(12)? & 1 != 0)
    } else if b.starts_with(&[0x36, 0x04]) {
        let (mode, h) = (*b.get(2)?, usize::from(*b.get(3)?));
        (false, if mode & 1 != 0 { 512 } else { 256 }, 8, h, h, 4, mode & 6 != 0)
    } else {
        return None;
    };
    let stride = w.div_ceil(8);
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || size < stride * h || count > 1 << 16 {
        return None;
    }
    face.total = count;
    let mut codes: Vec<u32> = (0..count as u32).collect();
    let end = at.checked_add(count.checked_mul(size)?)?;
    if table {
        // Per glyph: its characters, then (after a marker) sequences of
        // them, then an end mark. The first character names the glyph.
        codes.fill(NO_CODE);
        let mut t = b.get(end..).unwrap_or(&[]);
        for code in codes.iter_mut() {
            if v2 {
                let len = t.iter().position(|c| *c == 0xff).unwrap_or(t.len());
                let own = &t[..t[..len].iter().position(|c| *c == 0xfe).unwrap_or(len)];
                *code = String::from_utf8_lossy(own).chars().next().map_or(NO_CODE, |c| c as u32);
                t = t.get(len + 1..).unwrap_or(&[]);
            } else {
                let units = t.as_chunks::<2>().0.iter().map(|u| u16::from_le_bytes(*u));
                let len = units.clone().position(|u| u == 0xffff).unwrap_or(t.len() / 2);
                *code = units.take(len).next().filter(|u| *u != 0xfffe).map_or(NO_CODE, u32::from);
                t = t.get(2 * len + 2..).unwrap_or(&[]);
            }
        }
    }
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|i| codes[*i]);
    for i in order.into_iter().take(MAX_GLYPHS) {
        let bits = part(b, at + i * size, stride * h).map(<[u8]>::to_vec).unwrap_or_else(|| vec![0; stride * h]);
        face.glyphs.push(Glyph { code: codes[i], w, h, bits, left: 0, top: h as i32, adv: w as i32 });
    }
    face.name = format!("PC Screen Font {w}×{h}");
    face.meta("version", if v2 { "PSF2" } else { "PSF1" });
    face.meta("glyph size", format!("{w}×{h}"));
    face.meta("Unicode table", if table { "yes" } else { "no: a glyph's number is its code" });
    (face.ascent, face.descent) = (h as i32, 0);
    Some(face)
}

// ---- Unifont .hex ----

/// Unifont's glyph lines: `code:hex`, 16 rows of 8 or 16 pixels.
fn unihex(text: &str) -> Face {
    let mut face = Face { name: "Unifont glyphs".into(), ascent: 14, descent: 2, ..Face::default() };
    let mut wide = 0;
    for line in text.lines() {
        let Some((code, bits)) = line.trim().split_once(':') else { continue };
        let Ok(code) = u32::from_str_radix(code, 16) else { continue };
        let w = match bits.len() {
            32 => 8,
            64 => 16,
            _ => continue,
        };
        face.total += 1;
        wide += usize::from(w == 16);
        if face.glyphs.len() < MAX_GLYPHS {
            let mut bits = unhex(bits);
            bits.resize(w / 8 * 16, 0);
            face.glyphs.push(Glyph { code, w, h: 16, bits, left: 0, top: 14, adv: w as i32 });
        }
    }
    face.meta("glyph size", format!("8×16 ({}) and 16×16 ({wide})", face.total - wide));
    let (first, last) = (face.glyphs.iter().map(|g| g.code).min(), face.glyphs.iter().map(|g| g.code).max());
    if let (Some(a), Some(z)) = (first, last) {
        face.meta("codes", format!("U+{a:04X} – U+{z:04X}"));
    }
    face
}

// ---- Windows FNT and FON ----

/// The fonts (`FNT` resources) of a Windows `.fon`, and which wrapper
/// holds them: a 16-bit NE module, or a PE image with no entry point.
fn fon_fonts(b: &[u8]) -> (Vec<&[u8]>, &'static str) {
    let none = (Vec::new(), "");
    if !b.starts_with(b"MZ") {
        return none;
    }
    let Some(at) = u32le(b, 0x3c).map(|v| v as usize) else { return none };
    let mut fonts = Vec::new();
    if part(b, at, 2) == Some(b"NE") {
        // The resource table: a shift, then per type its entries
        // (offset and length in shifted units); type 0x8008 is a font.
        let (Some(table), _) = (u16le(b, at + 0x24).map(|t| at + usize::from(t)), 0) else { return none };
        let shift = u32::from(u16le(b, table).unwrap_or(0)).min(16);
        let mut e = table + 2;
        for _ in 0..64 {
            let (Some(ty), Some(n)) = (u16le(b, e), u16le(b, e + 2)) else { break };
            if ty == 0 {
                break;
            }
            for i in 0..usize::from(n) {
                let r = e + 8 + 12 * i;
                let (Some(off), Some(len)) = (u16le(b, r), u16le(b, r + 2)) else { break };
                if ty == 0x8008 && fonts.len() < MAX_FONTS {
                    fonts.extend(part(b, (off as usize) << shift, (len as usize) << shift));
                }
            }
            e += 8 + 12 * usize::from(n);
        }
        return (fonts, "NE (16-bit) font resource");
    }
    if part(b, at, 4) != Some(b"PE\0\0") {
        return none;
    }
    let pe = || -> Option<Vec<&[u8]>> {
        let (sections, opt) = (usize::from(u16le(b, at + 6)?), at + 24);
        // Code that runs makes it a program, whatever fonts it carries.
        if u32le(b, opt + 16)? != 0 {
            return None;
        }
        let dirs = opt + if u16le(b, opt)? == 0x20b { 112 } else { 96 };
        let rsrc = u32le(b, dirs + 16)?;
        let table = opt + usize::from(u16le(b, at + 20)?);
        // A file offset for an address in the loaded image.
        let file = |rva: u32| -> Option<usize> {
            (0..sections.min(96)).map(|i| table + 40 * i).find_map(|s| {
                let (va, raw) = (u32le(b, s + 12)?, u32le(b, s + 20)?);
                (rva >= va && rva - va < u32le(b, s + 16)?.max(u32le(b, s + 8)?)).then(|| (rva - va + raw) as usize)
            })
        };
        let root = file(rsrc)?;
        // A resource directory's entries: (id, offset; top bit: a directory).
        let entries = |dir: usize| -> Vec<(u32, usize)> {
            let n = usize::from(u16le(b, dir + 12).unwrap_or(0)) + usize::from(u16le(b, dir + 14).unwrap_or(0));
            let e = (0..n.min(256)).map_while(|i| Some((u32le(b, dir + 16 + 8 * i)?, u32le(b, dir + 20 + 8 * i)?)));
            e.map(|(id, off)| (id, root.saturating_add((off & 0x7fff_ffff) as usize))).collect()
        };
        let mut out = Vec::new();
        for (_, names) in entries(root).into_iter().filter(|e| e.0 == 8) {
            for (_, langs) in entries(names) {
                for (_, data) in entries(langs).into_iter().take(1) {
                    if out.len() < MAX_FONTS {
                        out.extend(part(b, file(u32le(b, data)?)?, u32le(b, data + 4)? as usize));
                    }
                }
            }
        }
        Some(out)
    };
    (pe().unwrap_or_default(), "PE (32-bit) font resource")
}

/// One Windows `FNT`: its header's facts and, for a raster font, its
/// glyphs — stored a column of bytes at a time.
fn winfnt(b: &[u8]) -> Option<Face> {
    let version = u16le(b, 0)?;
    if !matches!(version, 0x200 | 0x300) || b.len() < 118 {
        return None;
    }
    let (v16, v8) = (|at: usize| u16le(b, at).unwrap_or(0), |at: usize| b.get(at).copied().unwrap_or(0));
    let mut face = Face { name: cstr(b.get(u32le(b, 105)? as usize..).unwrap_or(&[])), ..Face::default() };
    let weight = v16(83);
    let style = [(weight >= 600).then_some("Bold"), (v8(80) != 0).then_some("Italic")];
    face.style = style.into_iter().flatten().collect::<Vec<_>>().join(" ");
    face.meta("version", format!("{}.0", version >> 8));
    face.meta("kind", if v16(66) & 1 != 0 { "vector (strokes)" } else { "raster" });
    face.meta("point size", format!("{} pt at {}×{} dpi", v16(68), v16(72), v16(70)));
    face.meta("weight", weight.to_string());
    face.meta(
        "character set",
        match v8(85) {
            0 => "ANSI (Windows-1252)".to_string(),
            2 => "Symbol".to_string(),
            128 => "Shift JIS".to_string(),
            255 => "OEM (DOS code page)".to_string(),
            n => n.to_string(),
        },
    );
    face.meta("pitch", if v8(90) & 1 != 0 { "proportional" } else { "fixed" });
    let (first, last, h) = (usize::from(v8(95)), usize::from(v8(96)), usize::from(v16(88)));
    face.meta("characters", format!("{first}–{last}"));
    face.meta("copyright", cstr(part(b, 6, 60)?));
    (face.ascent, face.descent) = (i32::from(v16(74)), h as i32 - i32::from(v16(74)));
    face.meta("height / ascent", format!("{h} / {}", face.ascent));
    if v16(66) & 1 != 0 {
        face.notes.push("a vector font: its strokes are not drawn".into());
        return Some(face);
    }
    if last < first || h == 0 || h > MAX_SIDE {
        return Some(face);
    }
    face.total = last - first + 1;
    let (table, entry) = if version == 0x200 { (118, 4) } else { (148, 6) };
    for i in 0..face.total {
        let e = table + entry * i;
        let (Some(w), Some(at)) =
            (u16le(b, e), if entry == 4 { u16le(b, e + 2).map(u32::from) } else { u32le(b, e + 2) })
        else {
            break;
        };
        let (w, at) = (usize::from(w), at as usize);
        let mut g =
            Glyph { code: (first + i) as u32, w, h, left: 0, top: face.ascent, adv: w as i32, ..Glyph::default() };
        if w <= MAX_SIDE {
            let cols = w.div_ceil(8);
            g.bits = (0..h * cols)
                .map(|p| b.get(at.saturating_add(p % cols * h + p / cols)).copied().unwrap_or(0))
                .collect();
        }
        face.glyphs.push(g);
    }
    Some(face)
}

/// A `.fon` or a bare `.fnt`: every font it holds named, the first
/// raster one drawn.
fn fon(mut doc: Doc, b: &[u8]) -> Option<Doc> {
    let (fonts, wrapper) = fon_fonts(b);
    let faces: Vec<Face> = if fonts.is_empty() {
        winfnt(b).into_iter().collect()
    } else {
        fonts.iter().filter_map(|f| winfnt(f)).collect()
    };
    if faces.is_empty() {
        return None;
    }
    if !wrapper.is_empty() {
        doc = doc.meta("container", wrapper).meta("fonts", faces.len().to_string());
        for (i, f) in faces.iter().enumerate() {
            let size = f.meta.iter().find(|m| m.0 == "point size").map_or("", |m| m.1.as_str());
            doc = doc.meta(
                format!("font {}", i + 1),
                [f.name.as_str(), f.style.as_str(), size].join(" ").replace("  ", " "),
            );
        }
    }
    let n = faces.len();
    let at = faces.iter().position(|f| !f.glyphs.is_empty()).unwrap_or(0);
    let face = faces.into_iter().nth(at)?;
    if n > 1 {
        doc = doc.note(format!("font {} of {n} is drawn", at + 1));
    }
    Some(sheet_doc(doc, face))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_name;

    /// A three-glyph font written by hand, and the PCF `bdftopcf` made of
    /// it (gzipped, as X11 ships its fonts).
    const BDF: &str = "STARTFONT 2.1\n\
FONT -Test-Tiny-Medium-R-Normal--8-80-75-75-C-60-ISO10646-1\n\
SIZE 8 75 75\n\
FONTBOUNDINGBOX 6 8 0 -2\n\
STARTPROPERTIES 6\n\
FAMILY_NAME \"Tiny\"\n\
WEIGHT_NAME \"Medium\"\n\
FOUNDRY \"Test\"\n\
FONT_ASCENT 6\n\
FONT_DESCENT 2\n\
COPYRIGHT \"Made for a test\"\n\
ENDPROPERTIES\n\
CHARS 3\n\
STARTCHAR A\n\
ENCODING 65\n\
SWIDTH 600 0\n\
DWIDTH 6 0\n\
BBX 5 6 0 0\n\
BITMAP\n\
20\n\
50\n\
88\n\
F8\n\
88\n\
88\n\
ENDCHAR\n\
STARTCHAR g\n\
ENCODING 103\n\
SWIDTH 600 0\n\
DWIDTH 6 0\n\
BBX 5 6 0 -2\n\
BITMAP\n\
78\n\
88\n\
88\n\
78\n\
08\n\
70\n\
ENDCHAR\n\
STARTCHAR T\n\
ENCODING 84\n\
SWIDTH 600 0\n\
DWIDTH 6 0\n\
BBX 5 6 0 0\n\
BITMAP\n\
F8\n\
20\n\
20\n\
20\n\
20\n\
20\n\
ENDCHAR\n\
ENDFONT\n\
";
    const PCF_GZ: &str = "H4sIAAAAAAACA61SMU/CUBA+WiBqjNHEwcWkg6MvKYkiiYsEijRCi1CkqEklgoYEhCAmuhGCDYOTk+7+Af+AcXP3N/AjHEz0jr5Kg5gweO3X++7d1757vfOdnTZnAcCHWECkkDygFyhGXkY/QO/n8Qr6JCZnuL6HOMF40ZMfYCzx/DHiE+MdHi8jTBGgw2PS1USnAHe/O9HJoc0Dr43IEpFVxBqRdUSIyDZij3QZxAGtHCHuaWUO8UjkHPEEXPjskhcidLI3IkHEeyKaVlNFS4umFTCqFzdQUNTdpOEspCvl6lUdEnpei2eLYFQu2xDTM8UsSSBdKleks0ZLKkltymR0VTOsnHqo4BuaAYz0jD7KnA+xLNMarXqpxliERWS2tUl3jIVlpub0kBzeCLMQLwCySk5P5Q1V1zzUMr1BEUwr6aj389G4VVDjRpL3xTc0cM8pOL8XOV3CLx5A5ueagGf9T6M9QOzYtt0dPeCnjyKXUbtpFGhMZBodxKvEe9dHfHDfn7DHtSdHnGawyd+RJmCstlvb7uCj1x0yt7bocDaG9jWFgTCVyjc6t2C6GPsXAh++IJVg/GOfvgFY12l41AMAAA==";

    const A: [u8; 8] = [0x18, 0x24, 0x42, 0x7E, 0x42, 0x42, 0x42, 0x00];

    /// The file `name` holding `bytes`, detected and read as the window would.
    fn open(name: &str, bytes: &[u8]) -> (String, Doc) {
        let id = detect_name(bytes, name).format.id;
        let f = crate::scratch::file(name, bytes);
        (id.to_string(), crate::font::read(&f, Some(id)).unwrap())
    }

    fn meta<'a>(doc: &'a Doc, k: &str) -> &'a str {
        doc.meta.iter().find(|m| m.k == k).map_or("", |m| m.v.as_str())
    }

    /// The drawing a sheet is, as its SVG text.
    fn svg(doc: &Doc) -> String {
        let Body::Image { src, .. } = &doc.body else { panic!("{:?}", doc.body) };
        String::from_utf8(util::unbase64(src.split_once(',').unwrap().1).unwrap()).unwrap()
    }

    /// 256 glyphs of 8×8, the letter A alone drawn.
    fn console_glyphs() -> Vec<u8> {
        let mut g = vec![0; 256 * 8];
        g[65 * 8..66 * 8].copy_from_slice(&A);
        g
    }

    /// A Windows FNT version 2: A and B, 8 by 8, named Tiny.
    fn fnt() -> Vec<u8> {
        let (first, last, h) = (65u8, 66u8, 8usize);
        let n = usize::from(last - first) + 2;
        let (bits_at, face_at) = (118 + 4 * n, 118 + 4 * n + n * h);
        let mut hdr = vec![0u8; 118];
        hdr[..2].copy_from_slice(&0x200u16.to_le_bytes());
        hdr[2..6].copy_from_slice(&(face_at as u32 + 5).to_le_bytes());
        hdr[6..21].copy_from_slice(b"Made for a test");
        for (at, v) in
            [(68, 8u16), (70, 96), (72, 96), (74, 7), (83, 400), (86, 8), (88, h as u16), (91, 8), (93, 8), (99, 2)]
        {
            hdr[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        hdr[90] = 0x30;
        (hdr[95], hdr[96]) = (first, last);
        hdr[105..109].copy_from_slice(&(face_at as u32).to_le_bytes());
        hdr[113..117].copy_from_slice(&(bits_at as u32).to_le_bytes());
        for i in 0..n {
            hdr.extend([8u16, (bits_at + i * h) as u16].iter().flat_map(|v| v.to_le_bytes()));
        }
        hdr.extend(A);
        hdr.extend([0x7C, 0x42, 0x42, 0x7C, 0x42, 0x42, 0x7C, 0]);
        hdr.extend([0; 8]);
        hdr.extend(b"Tiny\0");
        hdr
    }

    /// A FIGlet font whose every character is itself, twice, two lines high.
    fn flf() -> String {
        let mut out = String::from("flf2a$ 2 2 4 -1 1\nMade for a test\n");
        for c in (32u8..127).chain([196, 214, 220, 228, 246, 252, 223]) {
            let ch = match c {
                32 => '$',
                b'@' | 127.. => '#',
                c => c as char,
            };
            out.push_str(&format!("{ch}{ch}$@\n{ch}{ch}$@@\n"));
        }
        out
    }

    const AFM: &str = "StartFontMetrics 4.1\nFontName Tiny-Bold\nFullName Tiny Bold\nFamilyName Tiny\nWeight Bold\n\
        FontBBox -10 -200 900 800\nCapHeight 700\nStartCharMetrics 2\nC 32 ; WX 250 ; N space ; B 0 0 0 0 ;\n\
        C 65 ; WX 700 ; N A ; B 10 0 690 700 ;\nEndCharMetrics\nStartKernData\nStartKernPairs 1\nKPX A space -40\n\
        EndKernPairs\nEndKernData\nEndFontMetrics\n";
    const BMFONT: &str = "info face=\"Tiny\" size=32 bold=1 italic=0 unicode=1\ncommon lineHeight=36 base=29 scaleW=256 \
        scaleH=256 pages=1\npage id=0 file=\"tiny_0.png\"\nchars count=1\nchar id=65 x=0 y=0 width=20 height=24 \
        xoffset=0 yoffset=5 xadvance=21 page=0 chnl=15\n";
    const BMFONT_XML: &str = "<?xml version=\"1.0\"?>\n<font>\n<info face=\"Tiny\" size=\"32\" bold=\"0\" italic=\"1\"/>\n\
        <common lineHeight=\"36\" base=\"29\" scaleW=\"256\" scaleH=\"256\" pages=\"1\"/>\n\
        <pages><page id=\"0\" file=\"tiny_0.png\"/></pages>\n<chars count=\"1\"><char id=\"65\" x=\"0\" y=\"0\" \
        width=\"20\" height=\"24\" xoffset=\"0\" yoffset=\"5\" xadvance=\"21\" page=\"0\"/></chars>\n</font>\n";
    const DESIGNSPACE: &str = "<?xml version='1.0' encoding='UTF-8'?>\n<designspace format=\"4.1\">\n<axes>\
        <axis tag=\"wght\" name=\"Weight\" minimum=\"100\" maximum=\"900\" default=\"400\"/></axes>\n<sources>\
        <source filename=\"Tiny-Light.ufo\" familyname=\"Tiny\" stylename=\"Light\"><location>\
        <dimension name=\"Weight\" xvalue=\"100\"/></location></source></sources>\n<instances>\
        <instance familyname=\"Tiny\" stylename=\"Regular\" filename=\"Tiny-Regular.ufo\"><location>\
        <dimension name=\"Weight\" xvalue=\"400\"/></location></instance></instances>\n</designspace>\n";
    const UNIHEX: &str = "0041:0000000018242442427E424242420000\n0042:000000007C4242427C424242427C0000\n\
        4E00:0000000000000000000000000000000000007FFE000000000000000000000000\n";

    fn psf1() -> Vec<u8> {
        [&[0x36, 0x04, 0, 8][..], &console_glyphs()].concat()
    }

    fn psf2() -> Vec<u8> {
        let head = [0x864a_b572u32, 0, 32, 0, 256, 8, 8, 8].map(u32::to_le_bytes).concat();
        [head, console_glyphs()].concat()
    }

    fn pfm() -> Vec<u8> {
        let mut b = vec![0; 130];
        b[..6].copy_from_slice(&[0, 1, 130, 0, 0, 0]);
        b[6..21].copy_from_slice(b"Made for a test");
        (b[66], b[105]) = (0x81, 117);
        b[117..121].copy_from_slice(b"C059");
        b
    }

    /// A BDF and the PCF the X tools make of it are the same font: the
    /// same names, the same glyphs, the same drawing.
    #[test]
    fn a_bdf_and_its_pcf_draw_the_same_sheet() {
        let (id, bdf) = open("tiny.bdf", BDF.as_bytes());
        assert_eq!((id.as_str(), bdf.summary.as_str()), ("bdffont", "Tiny · Medium · 3 glyphs"));
        assert_eq!(meta(&bdf, "copyright"), "Made for a test");
        assert_eq!(meta(&bdf, "ascent / descent"), "6 / 2");
        let gz = util::unbase64(PCF_GZ).unwrap();
        // Gzipped under any name: the stream's own head says what it holds.
        let (id, pcf) = open("tiny.pcf.gz", &gz);
        assert_eq!((id.as_str(), pcf.summary.as_str()), ("pcf", "Tiny · Medium · 3 glyphs"));
        assert!(meta(&pcf, "packed").starts_with("gzip"), "{:?}", pcf.meta);
        assert_eq!(svg(&bdf), svg(&pcf), "one font, one drawing");
        // The T's bar: five pixels in its top row, drawn as one run.
        assert!(svg(&bdf).contains("h5v1h-5z"), "{}", svg(&bdf));
    }

    #[test]
    fn console_fonts_of_both_versions_draw_their_glyphs() {
        let (id, one) = open("a.psf", &psf1());
        let (_, two) = open("b.psfu", &psf2());
        assert_eq!((id.as_str(), one.summary.as_str()), ("psfont", "PC Screen Font 8×8 · 256 glyphs"));
        assert_eq!((meta(&one, "version"), meta(&two, "version")), ("PSF1", "PSF2"));
        assert_eq!(svg(&one), svg(&two), "the same glyphs under either header");
        // The A's crossbar: six pixels.
        assert!(svg(&one).contains("h6v1h-6z"));
    }

    #[test]
    fn a_windows_font_and_unifont_lines_draw_their_glyphs() {
        let (id, doc) = open("tiny.fnt", &fnt());
        assert_eq!((id.as_str(), doc.summary.as_str()), ("winfnt", "Tiny · 2 glyphs"));
        assert_eq!((meta(&doc, "characters"), meta(&doc, "copyright")), ("65–66", "Made for a test"));
        assert!(svg(&doc).contains("h6v1h-6z"));
        // `.hex` is Intel HEX's name: these lines are told by what they are.
        let (id, doc) = open("glyphs.hex", UNIHEX.as_bytes());
        assert_eq!((id.as_str(), doc.summary.as_str()), ("unihex", "Unifont glyphs · 3 glyphs"));
        assert_eq!(meta(&doc, "glyph size"), "8×16 (2) and 16×16 (1)");
        assert!(svg(&doc).contains("h14v1h-14z"), "the wide glyph's one stroke");
    }

    #[test]
    fn metrics_and_descriptors_say_what_they_measure() {
        let (id, doc) = open("tiny.afm", AFM.as_bytes());
        assert_eq!((id.as_str(), doc.summary.as_str()), ("afm", "Tiny Bold · Adobe font metrics · 2 characters"));
        assert_eq!((meta(&doc, "kerning pairs"), meta(&doc, "cap height")), ("1", "700"));
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[1], ["65", "A", "700", "10 0 690 700"]);
        let (id, doc) = open("c059.pfm", &pfm());
        assert_eq!((id.as_str(), doc.summary.as_str()), ("pfmetrics", "C059 · Type 1 font metrics"));
        assert_eq!(meta(&doc, "copyright"), "Made for a test");
        // A BMFont descriptor, as text and as XML, under the name Windows fonts own.
        for (text, kind, style) in
            [(BMFONT, "BMFont descriptor (text)", "bold"), (BMFONT_XML, "BMFont descriptor (XML)", "italic")]
        {
            let (id, doc) = open("tiny.fnt", text.as_bytes());
            assert_eq!((id.as_str(), doc.summary.as_str()), ("bmfont", "Tiny · 32 px · 1 character"));
            assert_eq!((meta(&doc, "kind"), meta(&doc, "style"), meta(&doc, "page 0")), (kind, style, "tiny_0.png"));
            let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
            assert_eq!(rows[0][..3], ["65", "A", "0"]);
        }
        let (id, doc) = open("tiny.designspace", DESIGNSPACE.as_bytes());
        assert_eq!(
            (id.as_str(), doc.summary.as_str()),
            ("designspace", "Designspace · 1 axis · 1 source · 1 instance")
        );
        let Body::Tree { nodes } = &doc.body else { panic!("{:?}", doc.body) };
        assert!(nodes.iter().any(|n| n.label == "Weight (wght)" && n.value == "100 – 900 (default 400)"), "{nodes:?}");
        assert!(nodes.iter().any(|n| n.label == "Tiny Regular" && n.value == "Tiny-Regular.ufo"), "{nodes:?}");
    }

    /// A FIGlet font sets a sample in itself: text art, not a description.
    #[test]
    fn a_figlet_font_sets_a_sample_in_itself() {
        let (id, doc) = open("tiny.flf", flf().as_bytes());
        assert_eq!((id.as_str(), doc.summary.as_str()), ("flf", "FIGlet font · 2 lines high · 102 characters"));
        let Body::Text { text, mono, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert!(*mono && text.starts_with("tt ii nn yy\ntt ii nn yy\n"), "{text}");
        assert!(text.contains("TT hh ee    qq uu ii cc kk"), "the hardblank is a space: {text}");
        let (id, _) = open("tiny.tlf", flf().replace("flf2a", "tlf2a").as_bytes());
        assert_eq!(id, "tlf");
    }

    /// Words under one of these names are shown as the words they are.
    #[test]
    fn a_misnamed_text_is_shown_as_text() {
        let (id, doc) = open("notes.afm", b"just some notes\n");
        assert_eq!(id, "afm");
        assert!(matches!(&doc.body, Body::Text { text, .. } if text == "just some notes\n"), "{:?}", doc.body);
        assert!(doc.notes[0].contains("shown as text"), "{:?}", doc.notes);
    }

    /// Cut anywhere, or with every length a lie: read as less, never a panic.
    #[test]
    fn a_cut_or_lying_font_never_panics() {
        let fmt = |id: &str| registry::by_id(id).unwrap();
        let p = Path::new("x");
        let pcf = gunzip(&util::unbase64(PCF_GZ).unwrap(), GZ_CAP).unwrap();
        let samples: [(&str, Vec<u8>); 12] = [
            ("bdffont", BDF.as_bytes().to_vec()),
            ("pcf", pcf),
            ("psfont", psf1()[..300].to_vec()),
            ("psfont", psf2()[..300].to_vec()),
            ("winfnt", fnt()),
            ("unihex", UNIHEX.as_bytes().to_vec()),
            ("afm", AFM.as_bytes().to_vec()),
            ("pfmetrics", pfm()),
            ("bmfont", BMFONT.as_bytes().to_vec()),
            ("bmfont", BMFONT_XML.as_bytes().to_vec()),
            ("flf", flf().as_bytes()[..400].to_vec()),
            ("designspace", DESIGNSPACE.as_bytes().to_vec()),
        ];
        for (id, bytes) in &samples {
            for cut in 0..bytes.len() {
                read(fmt(id), p, &bytes[..cut]);
                sig_magic(&bytes[..cut]);
                sig_refine("gzip", &bytes[..cut]);
                sig_refine("exe", &bytes[..cut]);
            }
            // Each byte in turn made 0xFF: counts, sizes and offsets that lie.
            for at in 0..bytes.len().min(160) {
                let mut lie = bytes.clone();
                lie[at] = 0xFF;
                read(fmt(id), p, &lie);
            }
        }
    }
}
