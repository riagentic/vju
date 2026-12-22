//! Astronomy and physics: FITS, VOTable, ROOT files and orbital
//! elements.
//!
//! A FITS file lists every HDU and draws its first image (a spectrum as
//! a line), else shows its first table, else its header cards; a
//! VOTable is its first table; a ROOT file its header and key list; a
//! TLE set one row per satellite with the orbit its elements describe.

use crate::plot::{self, Chart, Series, num, rd};
use crate::schema::{Body, Doc, Node, ROW_CAP};
use crate::sci::{self, Src};
use crate::scixml::{self, Ev};

/// The formats this module reads.
pub(crate) const IDS: &[&str] = &["fits", "votable", "root", "tle", "ecsv"];

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    match id {
        "fits" => fits(doc, src),
        "votable" => votable(doc, &src.text()),
        "root" => root(doc, src),
        "ecsv" => ecsv(doc, &src.text()),
        _ => tle(doc, &src.text()),
    }
}

// ---- FITS ----

/// One table column: name, start in the row, width, binary code and
/// repeat, zero, scale.
type Column = (String, usize, usize, char, usize, Option<f64>, Option<f64>);

/// A FITS block: headers and data are padded to it.
const BLOCK: usize = 2880;
/// The most HDUs one file is walked for.
const HDU_CAP: usize = 2000;
/// The most HDUs that get a line of their own.
const HDU_LINES: usize = 40;
/// The longest side an image is sampled at before it is averaged down.
const SAMPLE_SIDE: usize = 2048;
/// The most header cards a tree shows.
const CARD_CAP: usize = 5000;

/// One header card: keyword, value (a string without its quotes), comment.
type Card = (String, String, String);

/// One header-data unit.
pub(crate) struct Hdu {
    cards: Vec<Card>,
    /// Where its data starts, and how many bytes the header says it is.
    pub(crate) data: usize,
    len: u64,
}

impl Hdu {
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.cards.iter().find(|c| c.0 == key).map(|c| c.1.as_str())
    }

    pub(crate) fn int(&self, key: &str) -> Option<i64> {
        self.get(key)?.trim().parse().ok()
    }

    pub(crate) fn real(&self, key: &str) -> Option<f64> {
        self.get(key)?.trim().replace(['D', 'd'], "E").parse().ok().filter(|v: &f64| v.is_finite())
    }

    /// The axis lengths, `NAXIS1` first.
    fn axes(&self) -> Vec<u64> {
        let n = self.int("NAXIS").unwrap_or(0).clamp(0, 999);
        (1..=n).map(|i| self.int(&format!("NAXIS{i}")).unwrap_or(0).max(0) as u64).collect()
    }

    /// `IMAGE`, `TABLE`, `BINTABLE`…; the primary HDU is an image.
    fn kind(&self) -> &str {
        self.get("XTENSION").map(str::trim).unwrap_or("IMAGE")
    }

    /// An image with pixels to draw: its width, height and planes.
    fn image(&self) -> Option<(usize, usize, u64)> {
        let a = self.axes();
        if self.kind() != "IMAGE" || a.is_empty() || a.contains(&0) {
            return None;
        }
        let (w, h) = (a[0] as usize, a.get(1).copied().unwrap_or(1) as usize);
        Some((w, h, a.iter().skip(2).product()))
    }

    fn name(&self) -> String {
        self.get("EXTNAME").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_default()
    }

    /// What the HDU holds, in a line.
    fn line(&self) -> String {
        let a = self.axes();
        let bits = match self.int("BITPIX").unwrap_or(0) {
            8 => "8-bit",
            16 => "16-bit integer",
            32 => "32-bit integer",
            64 => "64-bit integer",
            -32 => "32-bit float",
            -64 => "64-bit float",
            _ => "unknown sample",
        };
        let what = match self.kind() {
            _ if self.get("ZIMAGE").is_some_and(|z| z.trim() == "T") => format!(
                "tile-compressed image {} ({})",
                (1..=self.int("ZNAXIS").unwrap_or(0).clamp(0, 9))
                    .map(|i| self.int(&format!("ZNAXIS{i}")).unwrap_or(0).to_string())
                    .collect::<Vec<_>>()
                    .join(" × "),
                self.get("ZCMPTYPE").unwrap_or("?").trim()
            ),
            "IMAGE" if a.is_empty() || a.contains(&0) => "no data".to_string(),
            "IMAGE" => format!("image {} · {bits}", a.iter().map(u64::to_string).collect::<Vec<_>>().join(" × ")),
            k @ ("TABLE" | "BINTABLE") => format!(
                "{} {} columns × {} rows",
                if k == "TABLE" { "text table" } else { "binary table" },
                self.int("TFIELDS").unwrap_or(0),
                a.get(1).copied().unwrap_or(0)
            ),
            other => format!("{other} extension"),
        };
        let name = self.name();
        if name.is_empty() { what } else { format!("{name} · {what}") }
    }
}

/// One 80-byte card, or `None` for a blank one.
fn card(c: &[u8]) -> Option<Card> {
    let s: String = c.iter().map(|b| if b.is_ascii_graphic() || *b == b' ' { *b as char } else { ' ' }).collect();
    let key = s.get(..8)?.trim().to_string();
    let rest = s.get(8..)?;
    if key.is_empty() && rest.trim().is_empty() {
        return None;
    }
    let Some(v) = rest.strip_prefix("= ").or_else(|| (key == "CONTINUE").then_some(rest)) else {
        // COMMENT, HISTORY and their like: the text is the value.
        return Some((key, rest.trim().to_string(), String::new()));
    };
    let v = v.trim_start();
    if let Some(q) = v.strip_prefix('\'') {
        // A string ends at a quote that is not doubled.
        let mut out = String::new();
        let mut chars = q.char_indices().peekable();
        let mut end = q.len();
        while let Some((i, ch)) = chars.next() {
            if ch == '\'' {
                if chars.peek().is_some_and(|(_, n)| *n == '\'') {
                    out.push('\'');
                    chars.next();
                } else {
                    end = i + 1;
                    break;
                }
            } else {
                out.push(ch);
            }
        }
        let comment =
            q.get(end..).and_then(|r| r.split_once('/')).map(|(_, c)| c.trim().to_string()).unwrap_or_default();
        return Some((key, out.trim_end().to_string(), comment));
    }
    let (value, comment) = v.split_once('/').unwrap_or((v, ""));
    Some((key, value.trim().to_string(), comment.trim().to_string()))
}

/// The HDUs of a FITS file, as far as its bytes go.
fn hdus(b: &[u8]) -> Vec<Hdu> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while out.len() < HDU_CAP {
        let lead = b.get(at..at + 8).unwrap_or_default();
        if lead != b"SIMPLE  " && lead != b"XTENSION" {
            break;
        }
        let mut cards: Vec<Card> = Vec::new();
        let mut ended = false;
        while let Some(c) = b.get(at..at + 80) {
            at += 80;
            if c.starts_with(b"END     ") {
                ended = true;
                break;
            }
            match card(c) {
                // A long string goes on in the next card.
                Some((k, v, _)) if k == "CONTINUE" && cards.last().is_some_and(|l| l.1.ends_with('&')) => {
                    let last = cards.last_mut().unwrap();
                    last.1.pop();
                    last.1.push_str(&v);
                }
                Some(c) => cards.push(c),
                None => {}
            }
        }
        if !ended {
            if !cards.is_empty() {
                out.push(Hdu { cards, data: b.len(), len: 0 });
            }
            break;
        }
        at = at.div_ceil(BLOCK) * BLOCK;
        let mut h = Hdu { cards, data: at, len: 0 };
        let axes = h.axes();
        // Random groups keep a zero first axis; every other product is plain.
        let cells: Option<u64> = match axes.split_first() {
            None => Some(0),
            Some((0, rest)) if h.get("GROUPS").is_some_and(|g| g.trim() == "T") => {
                rest.iter().try_fold(1u64, |p, n| p.checked_mul(*n))
            }
            _ => axes.iter().try_fold(1u64, |p, n| p.checked_mul(*n)),
        };
        let unit = h.int("BITPIX").unwrap_or(8).unsigned_abs() / 8;
        let (pcount, gcount) = (h.int("PCOUNT").unwrap_or(0).max(0) as u64, h.int("GCOUNT").unwrap_or(1).max(0) as u64);
        let Some(len) = cells
            .and_then(|c| c.checked_add(pcount))
            .and_then(|c| c.checked_mul(gcount))
            .and_then(|c| c.checked_mul(unit))
        else {
            out.push(h);
            break;
        };
        h.len = len;
        out.push(h);
        let Some(next) = usize::try_from(len).ok().and_then(|l| at.checked_add(l.div_ceil(BLOCK).checked_mul(BLOCK)?))
        else {
            break;
        };
        at = next;
    }
    out
}

/// One sample of `bitpix` at `at` as a number, big-endian as FITS is.
fn sample(b: &[u8], at: usize, bitpix: i64) -> Option<f64> {
    Some(match bitpix {
        8 => f64::from(rd::u8(b, at)?),
        16 => f64::from(rd::i16(b, at, false)?),
        32 => f64::from(rd::i32(b, at, false)?),
        64 => rd::i64(b, at, false)? as f64,
        -32 => f64::from(rd::f32(b, at, false)?),
        -64 => rd::f64(b, at, false)?,
        _ => return None,
    })
}

fn fits(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let hdus = hdus(b);
    if hdus.is_empty() {
        return doc.note("no FITS header in it").body(Body::None);
    }
    doc = doc.meta("HDUs", hdus.len().to_string());
    for (i, h) in hdus.iter().enumerate().take(HDU_LINES) {
        doc = doc.meta(format!("HDU {}", i + 1), h.line());
    }
    if hdus.len() > HDU_LINES {
        doc = doc.note(format!("the first {HDU_LINES} of {} HDUs are listed", hdus.len()));
    }
    // What the observation was, from the first header that says it.
    for (key, label) in [
        ("OBJECT", "object"),
        ("TELESCOP", "telescope"),
        ("INSTRUME", "instrument"),
        ("FILTER", "filter"),
        ("DATE-OBS", "observed"),
        ("EXPTIME", "exposure (s)"),
        ("ORIGIN", "origin"),
        ("DATE", "written"),
    ] {
        if let Some(v) = hdus.iter().find_map(|h| h.get(key)).map(str::trim).filter(|v| !v.is_empty()) {
            doc = doc.meta(label, v);
        }
    }
    let tiled = |h: &Hdu| h.get("ZIMAGE").is_some_and(|z| z.trim() == "T");
    if let Some((i, h)) = hdus.iter().enumerate().find(|(_, h)| h.image().is_some() || tiled(h)) {
        if tiled(h) {
            // A tile-compressed image: unpacked, then drawn as any other.
            match crate::astro_tile::plane(h, b) {
                Ok((w, hgt, planes, values)) => {
                    let packing = h.get("ZCMPTYPE").unwrap_or("").trim().to_string();
                    let doc = doc.meta("unpacked", format!("from tiles packed as {packing}"));
                    return draw_plane(doc, i, h, w, hgt, planes, &|x, y| values[y * w + x]);
                }
                Err(why) => doc = doc.note(format!("HDU {}'s tile-compressed image is not drawn: {why}", i + 1)),
            }
        } else if let Some(d) = fits_image(doc.clone(), i, h, b) {
            return d;
        } else {
            doc = doc.note(format!("HDU {}'s pixels are past what was read: not drawn", i + 1));
        }
    }
    if let Some((i, h)) =
        hdus.iter().enumerate().find(|(_, h)| matches!(h.kind(), "TABLE" | "BINTABLE") && h.get("ZIMAGE").is_none())
    {
        return fits_table(doc, i, h, b);
    }
    // No picture, no table: the headers themselves.
    let mut nodes = Vec::new();
    let total: usize = hdus.iter().map(|h| h.cards.len()).sum();
    for (i, h) in hdus.iter().enumerate() {
        nodes.push(Node::new(0, format!("HDU {}", i + 1), h.line()));
        for (k, v, c) in h.cards.iter().take(CARD_CAP.saturating_sub(nodes.len())) {
            nodes.push(Node::new(1, k.as_str(), if c.is_empty() { v.clone() } else { format!("{v}  / {c}") }));
        }
    }
    if total + hdus.len() > nodes.len() {
        doc = doc.note(format!("the first {CARD_CAP} of {total} header cards are shown"));
    }
    doc.summary("FITS data · its header cards").body(Body::Tree { nodes })
}

/// The image of HDU `i` drawn: its first plane, north up; a single row
/// as a line. `None` when its pixels are not in `b`.
fn fits_image(doc: Doc, i: usize, h: &Hdu, b: &[u8]) -> Option<Doc> {
    let (w, hgt, planes) = h.image()?;
    let bitpix = h.int("BITPIX")?;
    let unit = (bitpix.unsigned_abs() / 8) as usize;
    let plane = w.checked_mul(hgt)?.checked_mul(unit)?;
    let data = b.get(h.data..h.data.checked_add(plane)?)?;
    let (zero, scale) = (h.real("BZERO").unwrap_or(0.0), h.real("BSCALE").unwrap_or(1.0));
    let blank = h.int("BLANK").filter(|_| bitpix > 0).map(|v| v as f64);
    let value = |x: usize, y: usize| match sample(data, (y * w + x) * unit, bitpix) {
        Some(v) if Some(v) != blank => zero + scale * v,
        _ => f64::NAN,
    };
    Some(draw_plane(doc, i, h, w, hgt, planes, &value))
}

/// One plane of HDU `i` drawn from its values, first row at the bottom;
/// a single row as a line over its world axis.
fn draw_plane(
    mut doc: Doc,
    i: usize,
    h: &Hdu,
    w: usize,
    hgt: usize,
    planes: u64,
    value: &dyn Fn(usize, usize) -> f64,
) -> Doc {
    let unit_name = h.get("BUNIT").map(str::trim).filter(|u| !u.is_empty());
    let hdu = format!("HDU {}{}", i + 1, if h.name().is_empty() { String::new() } else { format!(" ({})", h.name()) });
    if planes > 1 {
        doc = doc.note(format!("{hdu} is a cube of {planes} planes: the first is drawn"));
    }
    if hgt == 1 {
        // A spectrum: over its world axis when the header gives one.
        let (x0, dx, at) = (h.real("CRVAL1"), h.real("CDELT1").or(h.real("CD1_1")), h.real("CRPIX1").unwrap_or(1.0));
        let (x0, dx, label) = match (x0, dx) {
            (Some(v), Some(d)) if d != 0.0 => {
                let name = h.get("CTYPE1").map(str::trim).filter(|c| !c.is_empty()).unwrap_or("axis 1");
                let unit = h.get("CUNIT1").map(str::trim).filter(|c| !c.is_empty());
                (v - (at - 1.0) * d, d, unit.map_or(name.to_string(), |u| format!("{name} ({u})")))
            }
            _ => (1.0, 1.0, "pixel".to_string()),
        };
        let chart = Chart {
            title: format!("{hdu}: {w} samples"),
            x_label: label,
            y_label: unit_name.unwrap_or("value").to_string(),
            series: vec![Series::evenly("", x0, dx, (0..w).map(|x| value(x, 0)))],
            ..Chart::default()
        };
        return match chart.body() {
            Some(body) => doc.summary("FITS data · a spectrum").body(body),
            None => doc.note(format!("{hdu} holds no finite value: nothing to draw")).body(Body::None),
        };
    }
    // A huge frame is sampled before it is averaged: the picture stays
    // bounded whatever the detector's size.
    let k = w.max(hgt).div_ceil(SAMPLE_SIDE).max(1);
    let (sw, sh) = (w.div_ceil(k), hgt.div_ceil(k));
    let mut values = Vec::with_capacity(sw * sh);
    for y in (0..sh).rev() {
        for x in 0..sw {
            values.push(value((x * k).min(w - 1), (y * k).min(hgt - 1)));
        }
    }
    let Some((body, lo, hi)) = plot::grey_body(sw, sh, &values) else {
        return doc.note(format!("{hdu} holds no finite pixel: nothing to draw")).body(Body::None);
    };
    let range = format!("{} … {}{}", num(lo), num(hi), unit_name.map(|u| format!(" {u}")).unwrap_or_default());
    doc = doc
        .meta("drawn", format!("{hdu}, {w} × {hgt} px, first row at the bottom"))
        .meta("grey scale", format!("{range} (1st to 99th percentile)"));
    if k > 1 {
        doc = doc.note(format!("the picture is drawn from every {k}. pixel"));
    }
    doc.summary(format!("FITS data · {w} × {hgt} px")).body(body)
}

/// A binary table column: its code, repeat count and byte width.
pub(crate) fn bin_form(form: &str) -> Option<(char, usize, usize)> {
    let form = form.trim();
    let digits = form.bytes().take_while(u8::is_ascii_digit).count();
    let repeat: usize = if digits == 0 { 1 } else { form[..digits].parse().ok()? };
    let code = form[digits..].chars().next()?;
    let width = match code {
        'L' | 'B' | 'A' => repeat,
        'X' => repeat.div_ceil(8),
        'I' => repeat.checked_mul(2)?,
        'J' | 'E' => repeat.checked_mul(4)?,
        'K' | 'D' | 'C' => repeat.checked_mul(8)?,
        'M' => repeat.checked_mul(16)?,
        'P' => repeat.min(1) * 8,
        'Q' => repeat.min(1) * 16,
        _ => return None,
    };
    Some((code, repeat, width))
}

/// The most values of one array cell that are written out.
const CELL_VALUES: usize = 8;

/// One binary table cell as text.
fn bin_cell(c: &[u8], code: char, repeat: usize, zero: Option<f64>, scale: Option<f64>) -> String {
    let scaled = |v: f64, int: bool| match (zero, scale) {
        (None, None) if int => format!("{v:.0}"),
        (None, None) => num(v),
        (z, s) => num(z.unwrap_or(0.0) + s.unwrap_or(1.0) * v),
    };
    let many = |unit: usize, f: &dyn Fn(usize) -> Option<String>| {
        let mut out: Vec<String> = (0..repeat.min(CELL_VALUES)).filter_map(|i| f(i * unit)).collect();
        if repeat > CELL_VALUES {
            out.push(format!("… {repeat} in all"));
        }
        out.join(", ")
    };
    match code {
        'A' => rd::text(c, 0, c.len()),
        'L' => many(1, &|at| {
            rd::u8(c, at).map(|v| {
                (if v == b'T' {
                    "T"
                } else if v == b'F' {
                    "F"
                } else {
                    ""
                })
                .to_string()
            })
        }),
        'X' => c.iter().map(|b| format!("{b:08b}")).collect::<String>().chars().take(repeat).collect(),
        'B' => many(1, &|at| rd::u8(c, at).map(|v| scaled(f64::from(v), true))),
        'I' => many(2, &|at| rd::i16(c, at, false).map(|v| scaled(f64::from(v), true))),
        'J' => many(4, &|at| rd::i32(c, at, false).map(|v| scaled(f64::from(v), true))),
        'K' => many(8, &|at| {
            rd::i64(c, at, false)
                .map(|v| if zero.is_none() && scale.is_none() { v.to_string() } else { scaled(v as f64, true) })
        }),
        'E' => many(4, &|at| rd::f32(c, at, false).map(|v| scaled(f64::from(v), false))),
        'D' => many(8, &|at| rd::f64(c, at, false).map(|v| scaled(v, false))),
        'C' => many(8, &|at| {
            Some(format!(
                "{} + {}i",
                num(f64::from(rd::f32(c, at, false)?)),
                num(f64::from(rd::f32(c, at + 4, false)?))
            ))
        }),
        'M' => many(16, &|at| Some(format!("{} + {}i", num(rd::f64(c, at, false)?), num(rd::f64(c, at + 8, false)?)))),
        'P' => rd::u32(c, 0, false).map(|n| format!("array of {n}")).unwrap_or_default(),
        'Q' => rd::u64(c, 0, false).map(|n| format!("array of {n}")).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The table of HDU `i`: its columns named with their units, its first
/// rows decoded.
fn fits_table(mut doc: Doc, i: usize, h: &Hdu, b: &[u8]) -> Doc {
    let axes = h.axes();
    let (row_len, rows) = (axes.first().copied().unwrap_or(0) as usize, axes.get(1).copied().unwrap_or(0) as usize);
    let fields = h.int("TFIELDS").unwrap_or(0).clamp(0, 999) as usize;
    let binary = h.kind() == "BINTABLE";
    let mut cols: Vec<Column> = Vec::new();
    let mut at = 0usize;
    for n in 1..=fields {
        let form = h.get(&format!("TFORM{n}")).unwrap_or("").trim().to_string();
        let name = h
            .get(&format!("TTYPE{n}"))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map_or(format!("column {n}"), str::to_string);
        let name = match h.get(&format!("TUNIT{n}")).map(str::trim).filter(|u| !u.is_empty()) {
            Some(u) => format!("{name} ({u})"),
            None => name,
        };
        let (zero, scale) = (h.real(&format!("TZERO{n}")), h.real(&format!("TSCAL{n}")));
        if binary {
            let Some((code, repeat, width)) = bin_form(&form) else { break };
            cols.push((name, at, width, code, repeat, zero, scale));
            at = at.saturating_add(width);
        } else {
            // A text table says where each field starts (from 1) and how wide.
            let start = h.int(&format!("TBCOL{n}")).unwrap_or(1).max(1) as usize - 1;
            let width: usize =
                form.get(1..).unwrap_or("").split('.').next().and_then(|w| w.trim().parse().ok()).unwrap_or(0);
            cols.push((name, start, width, 'A', width, None, None));
        }
    }
    let hdu = format!("HDU {}{}", i + 1, if h.name().is_empty() { String::new() } else { format!(" ({})", h.name()) });
    doc = doc.meta("table", format!("{hdu}: {} columns × {rows} rows", cols.len()));
    if cols.len() < fields {
        doc = doc.note(format!(
            "{hdu}: column {} has a form this reader does not know; the columns before it are shown",
            cols.len() + 1
        ));
    }
    let mut out = Vec::new();
    for r in 0..rows.min(ROW_CAP) {
        let Some(row) = r.checked_mul(row_len).and_then(|o| rd::bytes(b, h.data.checked_add(o)?, row_len)) else {
            doc = doc.note(format!("{hdu}: its rows end at row {r}, before the {rows} its header counts"));
            break;
        };
        out.push(
            cols.iter()
                .map(|(_, start, width, code, repeat, zero, scale)| match rd::bytes(row, *start, *width) {
                    Some(c) => bin_cell(c, *code, *repeat, *zero, *scale),
                    None => String::new(),
                })
                .collect(),
        );
    }
    let names: Vec<&str> = cols.iter().map(|c| c.0.as_str()).collect();
    sci::table(doc.summary(format!("FITS data · a table of {rows} rows")), &names, out, rows, "rows")
}

// ---- VOTable ----

/// The most parameters and notes of a VOTable kept as facts.
const PARAM_CAP: usize = 24;

fn votable(mut doc: Doc, xml: &str) -> Doc {
    // (name, datatype, unit, ucd, description) of the first table's fields.
    let mut fields: Vec<[String; 5]> = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut tables, mut total, mut params) = (0usize, 0usize, 0usize);
    let mut stream: Option<&str> = None;
    let mut path: Vec<&str> = Vec::new();
    let mut row: Option<Vec<String>> = None;
    let mut cell: Option<String> = None;
    let mut described = false;
    for ev in scixml::events(xml) {
        match ev {
            Ev::Open { name, attrs, empty } => {
                let get = |k: &str| scixml::attr(attrs, k).unwrap_or_default();
                let first = tables == 1;
                match name {
                    "VOTABLE" => {
                        if let Some(v) = scixml::attr(attrs, "version") {
                            doc = doc.meta("version", v);
                        }
                    }
                    "RESOURCE" | "TABLE" => {
                        if name == "TABLE" {
                            tables += 1;
                        }
                        let n = get("name");
                        if !n.is_empty() && (name == "RESOURCE" || tables == 1) {
                            doc = doc.meta(if name == "TABLE" { "table" } else { "resource" }, n);
                        }
                    }
                    "FIELD" if first => {
                        fields.push([get("name"), get("datatype"), get("unit"), get("ucd"), String::new()])
                    }
                    "PARAM" | "INFO" => {
                        params += 1;
                        let (n, v, u) = (get("name"), get("value"), get("unit"));
                        if params <= PARAM_CAP && !n.is_empty() {
                            doc = doc.meta(n, if u.is_empty() { v } else { format!("{v} {u}") });
                        }
                    }
                    "BINARY" | "BINARY2" | "FITS" if first => stream = Some(name),
                    "TR" if first => row = Some(Vec::new()),
                    "TD" if row.is_some() => cell = Some(String::new()),
                    _ => {}
                }
                if !empty {
                    path.push(name);
                } else if name == "TD"
                    && let (Some(r), Some(c)) = (row.as_mut(), cell.take())
                {
                    r.push(c);
                }
            }
            Ev::Text(t) => {
                if let Some(c) = cell.as_mut() {
                    c.push_str(&scixml::unescape(t));
                } else if path.last() == Some(&"DESCRIPTION") {
                    let text = scixml::unescape(t).split_whitespace().collect::<Vec<_>>().join(" ");
                    match path.iter().rev().nth(1) {
                        Some(&"FIELD") if tables == 1 => {
                            if let Some(f) = fields.last_mut() {
                                f[4] = text;
                            }
                        }
                        Some(&("VOTABLE" | "RESOURCE" | "TABLE")) if !described => {
                            described = true;
                            doc = doc.meta("description", text);
                        }
                        _ => {}
                    }
                }
            }
            Ev::Close(name) => {
                if let Some(at) = path.iter().rposition(|p| *p == name) {
                    path.truncate(at);
                }
                match name {
                    "TD" => {
                        if let (Some(r), Some(c)) = (row.as_mut(), cell.take()) {
                            r.push(c.trim().to_string());
                        }
                    }
                    "TR" => {
                        if let Some(r) = row.take() {
                            total += 1;
                            if rows.len() < ROW_CAP {
                                rows.push(r);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    doc = doc.meta("tables", tables.to_string()).meta("columns", fields.len().to_string());
    if params > PARAM_CAP {
        doc = doc.note(format!("the first {PARAM_CAP} of {params} parameters are listed"));
    }
    if tables > 1 {
        doc = doc.note(format!("the first of {tables} tables is shown"));
    }
    if let Some(kind) = stream.filter(|_| rows.is_empty()) {
        // The rows are an encoded stream: the columns say what it holds.
        doc = doc.note(format!("the rows are a {kind} stream, not decoded: the columns are listed"));
        let rows = fields.iter().map(|f| f.to_vec()).collect();
        return sci::table(
            doc.summary("VOTable · its columns"),
            &["name", "datatype", "unit", "ucd", "description"],
            rows,
            0,
            "columns",
        );
    }
    let names: Vec<String> = fields
        .iter()
        .enumerate()
        .map(|(i, f)| match (f[0].is_empty(), f[2].is_empty()) {
            (true, _) => format!("column {}", i + 1),
            (false, true) => f[0].clone(),
            (false, false) => format!("{} ({})", f[0], f[2]),
        })
        .collect();
    doc = doc.meta("rows", total.to_string());
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    sci::table(doc.summary(format!("VOTable · {total} rows")), &names, rows, total, "rows")
}

// ---- ECSV ----

/// One delimited line's cells: a cell in double quotes may hold the
/// delimiter, and a doubled quote is one.
fn ecsv_cells(line: &str, delimiter: char) -> Vec<String> {
    let (mut cells, mut cell, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == delimiter && !quoted => cells.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    cells.push(cell);
    // Columns set apart by spaces may be padded with more of them.
    if delimiter == ' ' {
        cells.retain(|c| !c.is_empty());
    }
    cells
}

/// ECSV: a YAML header in comment lines that names each column's type
/// and unit, then the table as delimited text.
fn ecsv(mut doc: Doc, text: &str) -> Doc {
    let mut delimiter = ' ';
    // Each column's unit and type, by its name.
    let mut columns: Vec<(String, String, String)> = Vec::new();
    let (mut in_types, mut version) = (false, String::new());
    let mut lines = text.lines();
    let mut names: Vec<String> = Vec::new();
    for l in lines.by_ref() {
        let Some(h) = l.strip_prefix('#') else {
            if !l.trim().is_empty() {
                names = ecsv_cells(l, delimiter);
                break;
            }
            continue;
        };
        let h = h.strip_prefix(' ').unwrap_or(h);
        let t = h.trim();
        let unquote = |v: &str| v.trim().trim_matches(['\'', '"']).to_string();
        if let Some(v) = t.strip_prefix("%ECSV") {
            version = v.trim().to_string();
        } else if let Some(v) = t.strip_prefix("delimiter:") {
            delimiter = unquote(v).chars().next().unwrap_or(' ');
        } else if !h.starts_with([' ', '-']) {
            // A key at the left margin opens a section.
            in_types = t.starts_with("datatype:");
            if in_types {
                // The flow form: `datatype: [{name: a, unit: m}, …]` on lines below.
                continue;
            }
        } else if in_types {
            // `- {name: a, unit: m, datatype: float64}` or the same over lines.
            for part in t.trim_start_matches('-').trim().trim_matches(['{', '}']).split(',') {
                let Some((k, v)) = part.split_once(':') else { continue };
                match k.trim() {
                    "name" => columns.push((unquote(v), String::new(), String::new())),
                    "unit" => {
                        if let Some(c) = columns.last_mut() {
                            c.1 = unquote(v);
                        }
                    }
                    "datatype" => {
                        if let Some(c) = columns.last_mut() {
                            c.2 = unquote(v);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if names.is_empty() {
        return doc.note("it has no row of column names").body(Body::None);
    }
    let mut rows = Vec::new();
    let mut total = 0usize;
    for l in lines.filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        total += 1;
        if rows.len() < ROW_CAP {
            let mut cells = ecsv_cells(l, delimiter);
            cells.resize(names.len(), String::new());
            rows.push(cells);
        }
    }
    // A column's heading says its unit.
    let unit = |name: &str| columns.iter().find(|c| c.0 == name).map(|c| c.1.as_str()).filter(|u| !u.is_empty());
    let headings: Vec<String> = names.iter().map(|n| unit(n).map_or(n.clone(), |u| format!("{n} ({u})"))).collect();
    let types: Vec<String> =
        columns.iter().filter(|c| !c.2.is_empty()).take(40).map(|c| format!("{} {}", c.0, c.2)).collect();
    if !version.is_empty() {
        doc = doc.meta("ECSV version", version);
    }
    doc = doc.meta("columns", names.len().to_string()).meta("rows", total.to_string());
    if !types.is_empty() {
        doc = doc.meta("types", types.join(", "));
    }
    let headings: Vec<&str> = headings.iter().map(String::as_str).collect();
    sci::table(doc.summary(format!("ECSV table · {total} rows")), &headings, rows, total, "rows")
}

// ---- ROOT ----

/// The most keys of a directory that are read.
const KEY_CAP: usize = ROW_CAP;

/// A ROOT date and time, packed in 32 bits, as text.
fn root_time(d: u32) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        (d >> 26) + 1995,
        (d >> 22) & 15,
        (d >> 17) & 31,
        (d >> 12) & 31,
        (d >> 6) & 63,
        d & 63
    )
}

/// A ROOT string at `at`: one length byte (255: four more), then bytes.
fn root_str(b: &[u8], at: &mut usize) -> Option<String> {
    let mut n = usize::from(rd::u8(b, *at)?);
    *at += 1;
    if n == 255 {
        n = rd::u32(b, *at, false)? as usize;
        *at += 4;
    }
    let s = rd::bytes(b, *at, n)?;
    *at += n;
    Some(String::from_utf8_lossy(s).into_owned())
}

/// One key record at `at`: `[name, class, title, cycle, size, on disk,
/// written]`, and where the next starts.
fn root_key(b: &[u8], at: usize) -> Option<(Vec<String>, usize)> {
    let nbytes = rd::i32(b, at, false)?;
    let version = rd::i16(b, at + 4, false)?;
    let obj_len = rd::u32(b, at + 6, false)?;
    let time = rd::u32(b, at + 10, false)?;
    let key_len = usize::try_from(rd::i16(b, at + 14, false)?).ok()?;
    let cycle = rd::i16(b, at + 16, false)?;
    // Seek positions are 64-bit in a key of a file past 2 GB.
    let mut s = at + 18 + if version > 1000 { 16 } else { 8 };
    let (class, name, title) = (root_str(b, &mut s)?, root_str(b, &mut s)?, root_str(b, &mut s)?);
    let row = vec![
        name,
        class,
        title,
        cycle.to_string(),
        crate::util::size(u64::from(obj_len)),
        crate::util::size(u64::from(nbytes.max(0) as u32).saturating_sub(key_len as u64)),
        root_time(time),
    ];
    Some((row, at.checked_add(key_len.max(18))?))
}

fn root(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let (Some(version), Some(begin)) = (rd::i32(b, 4, false), rd::i32(b, 8, false)) else {
        return doc.note("its header is cut short").body(Body::None);
    };
    let big = version >= 1_000_000;
    let v = version % 1_000_000;
    let (end, compress, name_bytes) = if big {
        (rd::u64(b, 12, false), rd::i32(b, 41, false), rd::i32(b, 36, false))
    } else {
        (rd::u32(b, 12, false).map(u64::from), rd::i32(b, 33, false), rd::i32(b, 28, false))
    };
    doc = doc.meta("written by", format!("ROOT {}.{:02}/{:02}", v / 10000, v / 100 % 100, v % 100));
    if let Some(end) = end {
        doc = doc.meta("data ends at", crate::util::size(end));
        if end > src.size {
            doc = doc.note("the file is shorter than its header says: it was cut");
        }
    }
    if let Some(c) = compress {
        let algorithm = match c / 100 {
            0 | 1 => "zlib",
            2 => "LZMA",
            3 => "the old ROOT algorithm",
            4 => "LZ4",
            5 => "Zstandard",
            _ => "an unknown algorithm",
        };
        doc = doc.meta(
            "compression",
            if c % 100 == 0 { "none".to_string() } else { format!("{algorithm}, level {}", c % 100) },
        );
    }
    if big {
        doc = doc.meta("offsets", "64-bit (a file past 2 GB)");
    }
    // The top directory sits after its own key and name; it says where
    // its list of keys is.
    let keys = (|| {
        let dir = usize::try_from(begin).ok()?.checked_add(usize::try_from(name_bytes?).ok()?)?;
        let dir_version = rd::i16(b, dir, false)?;
        let seek = if dir_version > 1000 {
            usize::try_from(rd::u64(b, dir + 34, false)?).ok()?
        } else {
            rd::u32(b, dir + 26, false)? as usize
        };
        let (_, mut at) = root_key(b, seek)?;
        let n = usize::try_from(rd::i32(b, at, false)?).ok()?;
        at += 4;
        let mut rows = Vec::new();
        for _ in 0..n.min(KEY_CAP) {
            let Some((row, next)) = root_key(b, at) else { break };
            rows.push(row);
            at = next;
        }
        Some((rows, n))
    })();
    match keys {
        Some((rows, n)) => {
            if rows.len() < n.min(KEY_CAP) {
                doc = doc.note(format!("its key list ends after {} of {n} keys", rows.len()));
            }
            doc = doc.meta("keys", n.to_string());
            sci::table(
                doc.summary(format!("ROOT file · {}", crate::util::counted(n, "key", "keys"))),
                &["name", "class", "title", "cycle", "size", "on disk", "written"],
                rows,
                n,
                "keys",
            )
        }
        None => {
            doc.note("its key list is past what was read, or broken: the header's facts are shown").body(Body::None)
        }
    }
}

// ---- TLE ----

/// The earth's gravitational parameter (km³/s²) and equatorial radius (km).
const MU: f64 = 398_600.441_8;
const EARTH_RADIUS: f64 = 6378.137;

/// Whether a TLE line's last digit is its checksum: the digits' sum, a
/// minus sign counting one, modulo 10.
pub(crate) fn tle_checksum(line: &str) -> bool {
    let b = line.as_bytes();
    if b.len() < 69 || !b.is_ascii() {
        return false;
    }
    let sum: u32 =
        b[..68].iter().map(|c| if c.is_ascii_digit() { u32::from(c - b'0') } else { u32::from(*c == b'-') }).sum();
    b[68].is_ascii_digit() && sum % 10 == u32::from(b[68] - b'0')
}

/// One satellite's row from its two lines, or `None` when they are not
/// element lines.
fn tle_row(name: &str, l1: &str, l2: &str) -> Option<Vec<String>> {
    let f = |l: &str, a: usize, z: usize| l.get(a - 1..z).map(|s| s.trim().to_string());
    let n = |l: &str, a: usize, z: usize| f(l, a, z)?.parse::<f64>().ok();
    let (yy, day) = (n(l1, 19, 20)?, n(l1, 21, 32)?);
    // Two-digit years: 57 and later are the 1900s (the first launch).
    let year = if yy < 57.0 { 2000.0 + yy } else { 1900.0 + yy } as i64;
    let epoch = crate::geo_map::days_from_civil(year, 1, 1) as f64 * 86400.0 + (day - 1.0) * 86400.0;
    let (incl, raan, argp, anomaly, motion) =
        (n(l2, 9, 16)?, n(l2, 18, 25)?, n(l2, 35, 42)?, n(l2, 44, 51)?, n(l2, 53, 63)?);
    let ecc: f64 = format!("0.{}", f(l2, 27, 33)?.replace(' ', "0")).parse().ok()?;
    // Kepler's third law: the mean motion gives the orbit's size.
    let (period, axis) = if motion > 0.0 {
        (1440.0 / motion, (MU / (motion * std::f64::consts::TAU / 86400.0).powi(2)).cbrt())
    } else {
        (f64::NAN, f64::NAN)
    };
    let r1 = |v: f64| if v.is_finite() { format!("{v:.1}") } else { String::new() };
    Some(vec![
        name.to_string(),
        f(l1, 3, 7)?,
        f(l1, 10, 17)?,
        vju_doc::utc(epoch as i64),
        format!("{incl:.4}"),
        format!("{raan:.4}"),
        format!("{ecc:.7}"),
        format!("{argp:.4}"),
        format!("{anomaly:.4}"),
        format!("{motion:.8}"),
        r1(period),
        r1(axis * (1.0 - ecc) - EARTH_RADIUS),
        r1(axis * (1.0 + ecc) - EARTH_RADIUS),
        (if tle_checksum(l1) && tle_checksum(l2) { "ok" } else { "wrong" }).to_string(),
    ])
}

fn tle(mut doc: Doc, text: &str) -> Doc {
    let mut rows = Vec::new();
    let (mut total, mut wrong) = (0usize, 0usize);
    let mut name = "";
    let mut first: Option<&str> = None;
    for line in text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()) {
        match first {
            Some(l1) if line.starts_with("2 ") => {
                first = None;
                if let Some(row) = tle_row(name, l1, line) {
                    total += 1;
                    wrong += usize::from(row[13] != "ok");
                    if rows.len() < ROW_CAP {
                        rows.push(row);
                    }
                }
                name = "";
            }
            _ if line.starts_with("1 ") && line.len() >= 68 => first = Some(line),
            // A name line, with or without the `0 ` of the three-line form.
            _ => {
                first = None;
                name = line.strip_prefix("0 ").unwrap_or(line).trim();
            }
        }
    }
    doc = doc.meta("satellites", total.to_string());
    if wrong > 0 {
        doc = doc.note(format!("{wrong} of {total} element sets have a wrong checksum: a digit was changed"));
    }
    if let Some(r) = rows.first().filter(|_| total == 1) {
        doc = doc
            .meta("epoch", r[3].clone())
            .meta("period", format!("{} min", r[10]))
            .meta("altitude", format!("{} … {} km (perigee … apogee, above the equator's radius)", r[11], r[12]));
    }
    sci::table(
        doc.summary(format!("Orbital elements · {}", crate::util::counted(total, "satellite", "satellites"))),
        &[
            "name",
            "NORAD id",
            "designator",
            "epoch",
            "inclination (°)",
            "RAAN (°)",
            "eccentricity",
            "arg. of perigee (°)",
            "mean anomaly (°)",
            "revs per day",
            "period (min)",
            "perigee (km)",
            "apogee (km)",
            "checksum",
        ],
        rows,
        total,
        "satellites",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sci::lab;

    /// A header of `cards` (`KEY = value` lines), padded to a block.
    fn header(cards: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for c in cards.iter().chain(&["END"]) {
            let (k, v) = c.split_once('=').map_or((*c, None), |(k, v)| (k.trim(), Some(v.trim())));
            let line = match v {
                Some(v) if v.starts_with('\'') => format!("{k:<8}= {v}"),
                Some(v) => format!("{k:<8}= {v:>20}"),
                None => k.to_string(),
            };
            out.extend(format!("{line:<80}").bytes());
        }
        out.resize(out.len().div_ceil(BLOCK) * BLOCK, b' ');
        out
    }

    fn padded(mut data: Vec<u8>) -> Vec<u8> {
        data.resize(data.len().div_ceil(BLOCK) * BLOCK, 0);
        data
    }

    fn image_fits() -> Vec<u8> {
        let mut f = header(&[
            "SIMPLE = T",
            "BITPIX = 16",
            "NAXIS = 2",
            "NAXIS1 = 4",
            "NAXIS2 = 3",
            "BZERO = 32768",
            "BSCALE = 1",
            "OBJECT = 'M 31    '",
            "TELESCOP= 'It''s a scope'",
            "BUNIT = 'adu     '",
        ]);
        f.extend(padded((0..12i32).flat_map(|v| ((v * 100 - 32768) as i16).to_be_bytes()).collect()));
        f
    }

    #[test]
    fn a_fits_image_is_drawn_and_its_hdus_listed() {
        let mut f = image_fits();
        f.extend(header(&[
            "XTENSION= 'IMAGE   '",
            "BITPIX = -32",
            "NAXIS = 2",
            "NAXIS1 = 2",
            "NAXIS2 = 2",
            "PCOUNT = 0",
            "GCOUNT = 1",
            "EXTNAME = 'ERR     '",
        ]));
        f.extend(padded([1.0f32, 2.0, 3.0, 4.0].iter().flat_map(|v| v.to_be_bytes()).collect()));
        // `.fit` is a Garmin activity's name: the content still says FITS.
        for name in ["m31.fits", "m31.fit", "m31"] {
            let doc = lab::open(name, &f);
            assert_eq!(doc.format, "fits", "{name}");
            assert_eq!(lab::png(&doc), (4, 3));
            assert_eq!(lab::meta(&doc, "HDUs"), "2");
            assert_eq!(lab::meta(&doc, "HDU 1"), "image 4 × 3 · 16-bit integer");
            assert_eq!(lab::meta(&doc, "HDU 2"), "ERR · image 2 × 2 · 32-bit float");
            assert_eq!(lab::meta(&doc, "object"), "M 31");
            assert_eq!(lab::meta(&doc, "telescope"), "It's a scope");
            // BZERO makes the stored integers unsigned: 0 … 1100 adu.
            assert!(lab::meta(&doc, "grey scale").starts_with("0 … 1100 adu"), "{}", lab::meta(&doc, "grey scale"));
        }
    }

    #[test]
    fn fits_samples_and_cards_decode() {
        assert_eq!(sample(&(-2i32).to_be_bytes(), 0, 32), Some(-2.0));
        assert_eq!(sample(&1.5f64.to_be_bytes(), 0, -64), Some(1.5));
        assert_eq!(sample(&[200], 0, 8), Some(200.0));
        assert_eq!(sample(&[0; 3], 0, 32), None);
        let c = card(format!("{:<80}", "EXPTIME =                120.5 / seconds").as_bytes()).unwrap();
        assert_eq!(c, ("EXPTIME".into(), "120.5".into(), "seconds".into()));
        let c = card(format!("{:<80}", "NAME    = 'a / b'  / the name").as_bytes()).unwrap();
        assert_eq!(c, ("NAME".into(), "a / b".into(), "the name".into()));
        assert_eq!(card(&[b' '; 80]), None);
        assert_eq!(bin_form("16A"), Some(('A', 16, 16)));
        assert_eq!(bin_form("E"), Some(('E', 1, 4)));
        assert_eq!(bin_form("3D"), Some(('D', 3, 24)));
        assert_eq!(bin_form("1PE(12)"), Some(('P', 1, 8)));
        assert_eq!(bin_form("?"), None);
    }

    #[test]
    fn a_fits_spectrum_is_a_line_over_its_wavelengths() {
        let mut f = header(&[
            "SIMPLE = T",
            "BITPIX = -32",
            "NAXIS = 1",
            "NAXIS1 = 5",
            "CRVAL1 = 4000.0",
            "CDELT1 = 2.0",
            "CRPIX1 = 1",
            "CTYPE1 = 'WAVE    '",
            "CUNIT1 = 'Angstrom'",
        ]);
        f.extend(padded([1.0f32, 5.0, 2.0, 8.0, 3.0].iter().flat_map(|v| v.to_be_bytes()).collect()));
        let svg = lab::svg(&lab::open("star.fits", &f));
        assert_eq!(svg.matches("<path").count(), 1);
        assert!(svg.contains("WAVE (Angstrom)") && svg.contains(">4008<"), "{svg}");
    }

    #[test]
    fn a_fits_binary_table_shows_its_rows() {
        let mut f = header(&["SIMPLE = T", "BITPIX = 8", "NAXIS = 0", "EXTEND = T"]);
        f.extend(header(&[
            "XTENSION= 'BINTABLE'",
            "BITPIX = 8",
            "NAXIS = 2",
            "NAXIS1 = 18",
            "NAXIS2 = 2",
            "PCOUNT = 0",
            "GCOUNT = 1",
            "TFIELDS = 4",
            "TTYPE1 = 'NAME    '",
            "TFORM1 = '4A      '",
            "TTYPE2 = 'FLUX    '",
            "TFORM2 = 'E       '",
            "TUNIT2 = 'Jy      '",
            "TTYPE3 = 'COUNT   '",
            "TFORM3 = 'I       '",
            "TZERO3 = 32768",
            "TTYPE4 = 'POS     '",
            "TFORM4 = '2J      '",
        ]));
        let mut rows = Vec::new();
        for (name, flux, count, pos) in [("Vega", 1.5f32, -32768i16, [1i32, -2]), ("Deneb", 0.25, 0, [3, 4])] {
            rows.extend(format!("{name:<4.4}").bytes());
            rows.extend(flux.to_be_bytes());
            rows.extend(count.to_be_bytes());
            rows.extend(pos.iter().flat_map(|p| p.to_be_bytes()));
        }
        f.extend(padded(rows));
        let doc = lab::open("stars.fits", &f);
        let (cols, rows, total) = lab::table(&doc);
        assert_eq!(cols, ["NAME", "FLUX (Jy)", "COUNT", "POS"]);
        assert_eq!(total, 2);
        assert_eq!(rows[0], ["Vega", "1.5", "0", "1, -2"]);
        assert_eq!(rows[1], ["Dene", "0.25", "32768", "3, 4"]);
        assert_eq!(lab::meta(&doc, "HDU 2"), "binary table 4 columns × 2 rows");
    }

    #[test]
    fn a_fits_text_table_and_a_bare_header_open() {
        let mut f = header(&["SIMPLE = T", "BITPIX = 8", "NAXIS = 0"]);
        f.extend(header(&[
            "XTENSION= 'TABLE   '",
            "BITPIX = 8",
            "NAXIS = 2",
            "NAXIS1 = 12",
            "NAXIS2 = 2",
            "PCOUNT = 0",
            "GCOUNT = 1",
            "TFIELDS = 2",
            "TTYPE1 = 'ID      '",
            "TBCOL1 = 1",
            "TFORM1 = 'A4      '",
            "TTYPE2 = 'MAG     '",
            "TBCOL2 = 6",
            "TFORM2 = 'F7.3    '",
        ]));
        f.extend(padded(b"a1     1.250b2    12.500".to_vec()));
        let doc = lab::open("cat.fits", &f);
        assert_eq!(lab::table(&doc).1, [["a1", "1.250"], ["b2", "12.500"]]);
        // A header alone: its cards as a tree.
        let doc = lab::open("empty.fits", header(&["SIMPLE = T", "BITPIX = 8", "NAXIS = 0", "COMMENT made by hand"]));
        let Body::Tree { nodes } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(nodes[0].label, "HDU 1");
        assert!(nodes.iter().any(|n| n.label == "COMMENT" && n.value == "made by hand"));
    }

    #[test]
    fn a_tile_compressed_image_is_unpacked_and_drawn() {
        use std::io::Write as _;
        // Two rows of four 16-bit pixels, each row a gzipped tile.
        let tiles: Vec<Vec<u8>> = [[0i16, 100, 200, 300], [400, 500, 600, 700]]
            .iter()
            .map(|row| {
                let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
                z.write_all(&row.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>()).unwrap();
                z.finish().unwrap()
            })
            .collect();
        let heap: Vec<u8> = tiles.concat();
        let mut table = Vec::new();
        let mut at = 0u32;
        for t in &tiles {
            table.extend((t.len() as u32).to_be_bytes());
            table.extend(at.to_be_bytes());
            at += t.len() as u32;
        }
        table.extend(&heap);
        let pcount = format!("PCOUNT = {}", heap.len());
        let mut f = header(&["SIMPLE = T", "BITPIX = 8", "NAXIS = 0", "EXTEND = T"]);
        f.extend(header(&[
            "XTENSION= 'BINTABLE'",
            "BITPIX = 8",
            "NAXIS = 2",
            "NAXIS1 = 8",
            "NAXIS2 = 2",
            &pcount,
            "GCOUNT = 1",
            "TFIELDS = 1",
            "TTYPE1 = 'COMPRESSED_DATA'",
            "TFORM1 = '1PB(40)'",
            "ZIMAGE = T",
            "ZCMPTYPE= 'GZIP_1'",
            "ZBITPIX = 16",
            "ZNAXIS = 2",
            "ZNAXIS1 = 4",
            "ZNAXIS2 = 2",
            "BZERO = 1000",
        ]));
        f.extend(padded(table));
        let doc = lab::open("tiles.fits", &f);
        assert_eq!(lab::png(&doc), (4, 2));
        assert_eq!(lab::meta(&doc, "unpacked"), "from tiles packed as GZIP_1");
        assert_eq!(lab::meta(&doc, "grey scale"), "1000 … 1700 (1st to 99th percentile)");
        // A packing this reader does not undo is named, and the cards shown.
        let other = String::from_utf8_lossy(&f).replace("'GZIP_1'", "'HCOMP1'").into_bytes();
        let doc = lab::open("other.fits", &other);
        assert!(doc.notes.iter().any(|n| n.contains("HCOMP1 is not a packing")), "{:?}", doc.notes);
        for cut in [2880 * 2, 2880 * 2 + 10, f.len() - 2870] {
            _ = crate::sci::read(&crate::scratch::file("cut.fits", &f[..cut]), Some("fits")).unwrap();
        }
    }

    #[test]
    fn broken_fits_files_hold() {
        let f = image_fits();
        for cut in [0, 9, 80, 2879, 2880, 2890] {
            let cut = crate::scratch::file("cut.fits", &f[..cut]);
            _ = crate::sci::read(&cut, Some("fits")).unwrap();
        }
        // A header that claims more than any file holds.
        let huge = header(&[
            "SIMPLE = T",
            "BITPIX = -64",
            "NAXIS = 3",
            "NAXIS1 = 999999999",
            "NAXIS2 = 999999999",
            "NAXIS3 = 999999999",
        ]);
        let doc = lab::open("huge.fits", &huge);
        assert!(doc.notes.iter().any(|n| n.contains("past what was read")), "{:?}", doc.notes);
        let mut noise = f.clone();
        for (i, b) in noise.iter_mut().enumerate().skip(80) {
            *b = (i * 37 % 251) as u8;
        }
        _ = lab::open("noise.fits", &noise);
    }

    const VOTABLE: &str = r#"<?xml version="1.0"?>
<VOTABLE version="1.4" xmlns="http://www.ivoa.net/xml/VOTable/v1.3">
 <RESOURCE name="catalogue">
  <DESCRIPTION>Bright   stars</DESCRIPTION>
  <INFO name="QUERY_STATUS" value="OK"/>
  <TABLE name="stars">
   <PARAM name="epoch" datatype="double" value="2000" unit="yr"/>
   <FIELD name="name" datatype="char" arraysize="*"/>
   <FIELD name="ra" datatype="double" unit="deg" ucd="pos.eq.ra"><DESCRIPTION>Right ascension</DESCRIPTION></FIELD>
   <FIELD name="mag" datatype="float" unit="mag"/>
   <DATA><TABLEDATA>
    <TR><TD>Vega &amp; co</TD><TD>279.2347</TD><TD>0.03</TD></TR>
    <TR><TD>Sirius</TD><TD>101.2872</TD><TD/></TR>
   </TABLEDATA></DATA>
  </TABLE>
  <TABLE name="other"><FIELD name="x" datatype="int"/></TABLE>
 </RESOURCE>
</VOTABLE>"#;

    #[test]
    fn a_votable_is_its_first_table() {
        for name in ["stars.vot", "stars.xml", "stars"] {
            let doc = lab::open(name, VOTABLE);
            assert_eq!(doc.format, "votable", "{name}");
            let (cols, rows, total) = lab::table(&doc);
            assert_eq!(cols, ["name", "ra (deg)", "mag (mag)"]);
            assert_eq!(total, 2);
            assert_eq!(rows, [["Vega & co", "279.2347", "0.03"], ["Sirius", "101.2872", ""]]);
            assert_eq!(lab::meta(&doc, "description"), "Bright stars");
            assert_eq!(lab::meta(&doc, "epoch"), "2000 yr");
            assert_eq!(lab::meta(&doc, "tables"), "2");
        }
        let binary =
            VOTABLE.replace("<TABLEDATA>", "<BINARY><STREAM>AAAA</STREAM></BINARY><!--").replace("</TABLEDATA>", "-->");
        let doc = lab::open("b.vot", binary);
        assert_eq!(lab::table(&doc).1[1], ["ra", "double", "deg", "pos.eq.ra", "Right ascension"]);
        _ = lab::open("cut.vot", &VOTABLE[..300]);
    }

    /// A ROOT file with one directory and `keys` in it, laid out as
    /// ROOT writes it (32-bit offsets).
    fn root_file(keys: &[(&str, &str, &str)]) -> Vec<u8> {
        fn s(v: &mut Vec<u8>, t: &str) {
            v.push(t.len() as u8);
            v.extend(t.bytes());
        }
        fn key(class: &str, name: &str, title: &str, obj_len: u32, packed: u32) -> Vec<u8> {
            let mut strings = Vec::new();
            for t in [class, name, title] {
                s(&mut strings, t);
            }
            let key_len = (26 + strings.len()) as i16;
            let mut k = Vec::new();
            k.extend((packed as i32 + i32::from(key_len)).to_be_bytes());
            k.extend(4i16.to_be_bytes());
            k.extend(obj_len.to_be_bytes());
            // 2024-05-06 07:08:09
            k.extend((29u32 << 26 | 5 << 22 | 6 << 17 | 7 << 12 | 8 << 6 | 9).to_be_bytes());
            k.extend(key_len.to_be_bytes());
            k.extend(1i16.to_be_bytes());
            k.extend([0u8; 8]);
            k.extend(strings);
            k
        }
        let begin = 100usize;
        let top = key("TFile", "f.root", "", 0, 0);
        let mut name = Vec::new();
        s(&mut name, "f.root");
        s(&mut name, "");
        let name_bytes = top.len() + name.len();
        let seek_keys = begin + name_bytes + 60;
        let mut f = b"root".to_vec();
        f.extend(62406i32.to_be_bytes());
        f.extend((begin as i32).to_be_bytes());
        f.extend(2000i32.to_be_bytes());
        f.extend([0u8; 12]);
        f.extend((name_bytes as i32).to_be_bytes());
        f.push(4);
        f.extend(505i32.to_be_bytes());
        f.resize(begin, 0);
        f.extend(&top);
        f.extend(&name);
        // The directory: version, two times, two sizes, three seeks.
        f.extend(5i16.to_be_bytes());
        f.extend([0u8; 16]);
        f.extend((begin as i32).to_be_bytes());
        f.extend(0i32.to_be_bytes());
        f.extend((seek_keys as i32).to_be_bytes());
        f.resize(seek_keys, 0);
        f.extend(key("TFile", "f.root", "", 0, 0));
        f.extend((keys.len() as i32).to_be_bytes());
        for (class, name, title) in keys {
            f.extend(key(class, name, title, 4096, 1024));
        }
        f
    }

    #[test]
    fn a_root_file_lists_its_keys() {
        let f = root_file(&[("TTree", "events", "Collision events"), ("TH1F", "pt", "Transverse momentum")]);
        for name in ["run.root", "run"] {
            let doc = lab::open(name, &f);
            assert_eq!(doc.format, "root", "{name}");
            assert_eq!(lab::meta(&doc, "written by"), "ROOT 6.24/06");
            assert_eq!(lab::meta(&doc, "compression"), "Zstandard, level 5");
            let (_, rows, total) = lab::table(&doc);
            assert_eq!(total, 2);
            assert_eq!(
                rows[0],
                ["events", "TTree", "Collision events", "1", "4.0 KB", "1.0 KB", "2024-05-06 07:08:09"]
            );
            assert_eq!(rows[1][..2], ["pt", "TH1F"]);
        }
        for cut in [4, 20, 60, 130, 200, f.len() - 5] {
            let cut = crate::scratch::file("cut.root", &f[..cut]);
            _ = crate::sci::read(&cut, Some("root")).unwrap();
        }
        let doc = lab::open("cut.root", &f[..150]);
        assert!(doc.notes.iter().any(|n| n.contains("key list")), "{:?}", doc.notes);
    }

    const ISS: &str = "ISS (ZARYA)\n\
        1 25544U 98067A   08264.51782528 -.00002182  00000-0 -11606-4 0  2927\n\
        2 25544  51.6416 247.4627 0006703 130.5360 325.0288 15.72125391563537\n";

    #[test]
    fn an_ecsv_is_its_table_with_units() {
        let text = "# %ECSV 1.0\n# ---\n# datatype:\n# - {name: name, datatype: string}\n# - {name: flux, unit: mJy, datatype: float64}\n\
            # -\n#   name: z\n#   datatype: float32\n# meta: !!omap\n# - {note: x}\n# schema: astropy-2.0\nname flux z\n\"M 31\" 1.5 0.001\nNGC1 2.5 0.02\n";
        let doc = lab::open("sources.ecsv", text);
        assert_eq!(doc.format, "ecsv");
        assert_eq!(
            (lab::meta(&doc, "ECSV version"), lab::meta(&doc, "columns"), lab::meta(&doc, "rows")),
            ("1.0", "3", "2")
        );
        assert_eq!(lab::meta(&doc, "types"), "name string, flux float64, z float32");
        let (columns, rows, _) = lab::table(&doc);
        assert_eq!(columns, ["name", "flux (mJy)", "z"]);
        assert_eq!(rows[0], ["M 31", "1.5", "0.001"]);
        let comma = "# %ECSV 0.9\n# ---\n# delimiter: ','\n# datatype:\n# - {name: a, datatype: int64}\n# - {name: b, datatype: string}\na,b\n1,\"x, y\"\n";
        assert_eq!(lab::table(&lab::open("comma.ecsv", comma)).1[0], ["1", "x, y"]);
        assert_eq!(lab::id("table.txt", text), "ecsv");
    }

    #[test]
    fn a_tle_is_one_row_a_satellite_with_its_orbit() {
        for name in ["iss.tle", "iss.txt", "iss"] {
            let doc = lab::open(name, ISS);
            assert_eq!(doc.format, "tle", "{name}");
            let (cols, rows, total) = lab::table(&doc);
            assert_eq!((cols.len(), total), (14, 1));
            let r = &rows[0];
            assert_eq!(r[..3], ["ISS (ZARYA)", "25544", "98067A"]);
            // Day 264.51782528 of 2008.
            assert_eq!(r[3], "2008-09-20 12:25:40 UTC");
            assert_eq!(r[4..10], ["51.6416", "247.4627", "0.0006703", "130.5360", "325.0288", "15.72125391"]);
            // 1440 / 15.72125391 min; a = (μ / n²)^⅓ = 6730.96 km.
            assert_eq!(r[10], "91.6");
            assert_eq!(r[11..], ["348.3", "357.3", "ok"]);
        }
        let two = format!("{ISS}{}", ISS.replace("ISS (ZARYA)", "0 COPY").replace("51.6416", "51.6417"));
        let doc = lab::open("two.tle", two);
        assert_eq!(lab::table(&doc).2, 2);
        assert_eq!(lab::table(&doc).1[1][0], "COPY");
        assert!(doc.notes[0].contains("1 of 2 element sets have a wrong checksum"), "{:?}", doc.notes);
        assert!(tle_checksum(ISS.lines().nth(1).unwrap()));
        assert!(!tle_checksum("1 25544U"));
        assert_ne!(lab::id("notes.txt", "1 first point\n2 second point\n"), "tle");
    }
}
