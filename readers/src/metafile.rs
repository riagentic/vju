//! Windows metafiles (WMF, EMF): a list of drawing calls, played into an
//! SVG the window draws — shapes, lines, curves, text and bitmaps, with
//! the pens, brushes and fonts the file selects.

use crate::office_kit::{cp1252, esc, utf16le};
use crate::schema::{Body, Doc};
use crate::sig::Hit;
use crate::util;

/// The most SVG one metafile becomes, and the most bitmap bytes it carries.
const SVG_CAP: usize = 6 * 1024 * 1024;
const BITMAP_CAP: usize = 8 * 1024 * 1024;

/// Which metafile `bytes` are: `"wmf"`, `"emf"`, or neither.
pub fn kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x01, 0, 0, 0, ..] if bytes.get(40..44) == Some(b" EMF") => Some("emf"),
        [0xd7, 0xcd, 0xc6, 0x9a, ..] => Some("wmf"),
        // A bare header: its type (memory or disk), its size of 9 words, a version.
        [0x01 | 0x02, 0x00, 0x09, 0x00, 0x00, 0x01 | 0x03, ..] => Some("wmf"),
        _ => None,
    }
}

/// What a played metafile is: its drawing, its size in pixels, and what
/// the drawing leaves out.
#[derive(Debug, Default)]
pub struct Drawing {
    pub svg: String,
    pub width: f64,
    pub height: f64,
    pub records: usize,
    /// Calls this player does not draw, by name.
    pub skipped: Vec<&'static str>,
    pub cut: bool,
}

/// A metafile as an SVG document (`None`: not a metafile, or one that
/// draws nothing this player knows).
pub fn svg(bytes: &[u8]) -> Option<Drawing> {
    let drawing = match kind(bytes)? {
        "emf" => emf(bytes)?,
        _ => wmf(bytes)?,
    };
    (drawing.svg.contains("<path") || drawing.svg.contains("<text") || drawing.svg.contains("<image"))
        .then_some(drawing)
}

/// What the drawing leaves out, in a sentence (`None`: nothing).
pub fn left_out(d: &Drawing) -> Option<String> {
    let mut said = Vec::new();
    if !d.skipped.is_empty() {
        said.push(format!("not drawn: {}", d.skipped.join(", ")));
    }
    if d.cut {
        said.push("the drawing is cut at its size cap".to_string());
    }
    (!said.is_empty()).then(|| said.join("; "))
}

/// A metafile on its own (gzipped or not): the drawing it plays.
pub fn read(doc: Doc, bytes: &[u8]) -> Result<Doc, String> {
    let label = doc.summary.clone();
    let gzipped = bytes.starts_with(b"\x1f\x8b");
    let plain = if gzipped {
        crate::zip::gunzip(bytes).map_err(|e| format!("{label}: cannot unzip it: {e}"))?
    } else {
        bytes.to_vec()
    };
    let what = kind(&plain).ok_or_else(|| format!("{label}: its header is not a metafile's"))?;
    let Some(d) = svg(&plain) else {
        return Ok(doc.body(Body::unsupported(format!("{label}: none of its calls is one this reader draws"))));
    };
    let (w, h) = (d.width.round() as u32, d.height.round() as u32);
    let mut doc = doc
        .meta("dimensions", format!("{w} × {h}"))
        .meta("records", d.records.to_string())
        .summary(format!("{label} · {w} × {h} · {}", util::counted(d.records, "record", "records")))
        .note(format!("drawn from its {} calls as a vector picture", what.to_uppercase()));
    if gzipped {
        doc = doc.note("unzipped for the window");
    }
    if let Some(note) = left_out(&d) {
        doc = doc.note(note);
    }
    Ok(doc.body(Body::Image { src: util::data_url("image/svg+xml", d.svg.as_bytes()), width: w, height: h, frames: 1 }))
}

/// By signature, when no core signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    match kind(head)? {
        "emf" => Some(("emf", "an EMF header")),
        _ => Some(("wmf", "a WMF header")),
    }
}

/// A gzip stream that holds a metafile (`.wmz`, `.emz`).
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    use std::io::Read as _;
    if id != "gzip" {
        return None;
    }
    let mut start = Vec::new();
    // A cut stream still gives its first bytes.
    let _ = flate2::read::GzDecoder::new(head).take(64).read_to_end(&mut start);
    match kind(&start)? {
        "emf" => Some(("emf", "a gzipped EMF header")),
        _ => Some(("wmf", "a gzipped WMF header")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pen {
    colour: u32,
    width: f64,
    /// A dash pattern in pen widths, when the pen has one.
    dash: &'static str,
}

#[derive(Clone, Debug)]
struct Font {
    height: f64,
    bold: bool,
    italic: bool,
    /// Tenths of a degree, counter-clockwise.
    turn: f64,
    face: String,
}

#[derive(Clone, Debug)]
enum Object {
    Pen(Option<Pen>),
    Brush(Option<u32>),
    Font(Font),
    Other,
}

/// The drawing state a file saves and restores.
#[derive(Clone, Debug)]
struct State {
    pen: Option<Pen>,
    brush: Option<u32>,
    font: Font,
    text: u32,
    align: u32,
    even_odd: bool,
    at: (f64, f64),
    window: (f64, f64, f64, f64),
    viewport: (f64, f64, f64, f64),
    /// The world transform: `x' = a·x + c·y + e`, `y' = b·x + d·y + f`.
    world: [f64; 6],
}

impl State {
    fn new() -> Self {
        Self {
            pen: Some(Pen { colour: 0, width: 0.0, dash: "" }),
            brush: Some(0xFF_FFFF),
            font: Font { height: 12.0, bold: false, italic: false, turn: 0.0, face: String::new() },
            text: 0,
            align: 0,
            even_odd: true,
            at: (0.0, 0.0),
            window: (0.0, 0.0, 1.0, 1.0),
            viewport: (0.0, 0.0, 1.0, 1.0),
            world: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        }
    }

    /// How much the window is stretched into the viewport.
    fn stretch(&self) -> (f64, f64) {
        let ratio = |view: f64, window: f64| if window == 0.0 { 1.0 } else { view / window };
        (ratio(self.viewport.2, self.window.2), ratio(self.viewport.3, self.window.3))
    }

    /// A point of the file in the drawing's own space.
    fn map(&self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.world;
        let (wx, wy) = (a * x + c * y + e, b * x + d * y + f);
        let (sx, sy) = self.stretch();
        ((wx - self.window.0) * sx + self.viewport.0, (wy - self.window.1) * sy + self.viewport.1)
    }

    /// How long one unit of the file is in the drawing.
    fn scale(&self) -> f64 {
        let [a, b, c, d, ..] = self.world;
        let (sx, sy) = self.stretch();
        ((a * d - b * c).abs().sqrt() * (sx * sy).abs().sqrt()).max(1e-9)
    }
}

/// A number as SVG writes it: short, never `NaN`.
fn n(v: f64) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let r = (v * 100.0).round() / 100.0;
    if r == r.trunc() { format!("{}", r as i64) } else { format!("{r}") }
}

/// A COLORREF (`0x00BBGGRR`) as `#rrggbb`.
fn colour(c: u32) -> String {
    format!("#{:02x}{:02x}{:02x}", c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF)
}

/// The player: the state, the objects the file made, the SVG so far.
struct Player {
    out: String,
    st: State,
    saved: Vec<State>,
    objects: Vec<Option<Object>>,
    /// An open path (EMF): drawing calls add to it instead of drawing.
    path: Option<String>,
    done: String,
    bitmaps: usize,
    skipped: Vec<&'static str>,
    cut: bool,
}

impl Player {
    fn new() -> Self {
        Self {
            out: String::new(),
            st: State::new(),
            saved: Vec::new(),
            objects: Vec::new(),
            path: None,
            done: String::new(),
            bitmaps: 0,
            skipped: Vec::new(),
            cut: false,
        }
    }

    fn room(&mut self) -> bool {
        self.cut |= self.out.len() > SVG_CAP;
        !self.cut
    }

    fn skip(&mut self, what: &'static str) {
        if !self.skipped.contains(&what) && self.skipped.len() < 12 {
            self.skipped.push(what);
        }
    }

    /// `M x y L …` through the mapped points; `close` ends it with `Z`.
    fn poly(&self, points: &[(f64, f64)], close: bool) -> String {
        let mut d = String::new();
        for (i, (x, y)) in points.iter().enumerate() {
            let (x, y) = self.st.map(*x, *y);
            d.push_str(&format!("{}{} {}", if i == 0 { "M" } else { "L" }, n(x), n(y)));
        }
        if close && !points.is_empty() {
            d.push('Z');
        }
        d
    }

    /// Bezier curves: a start, then three points a curve.
    fn bezier(&self, points: &[(f64, f64)], start: bool) -> String {
        let mut d = String::new();
        let mut rest = points;
        if start {
            let Some(((x, y), after)) = points.split_first() else { return d };
            let (x, y) = self.st.map(*x, *y);
            d.push_str(&format!("M{} {}", n(x), n(y)));
            rest = after;
        }
        for curve in rest.as_chunks::<3>().0 {
            d.push('C');
            for (x, y) in curve {
                let (x, y) = self.st.map(*x, *y);
                d.push_str(&format!("{} {} ", n(x), n(y)));
            }
        }
        d
    }

    /// An ellipse in the box `l, t, r, b`.
    fn ellipse(&self, l: f64, t: f64, r: f64, b: f64) -> String {
        let (x0, y0) = self.st.map(l, (t + b) / 2.0);
        let (x1, y1) = self.st.map(r, (t + b) / 2.0);
        let (_, ty) = self.st.map(l, t);
        let (_, by) = self.st.map(l, b);
        let (rx, ry) = ((x1 - x0).abs() / 2.0, (by - ty).abs() / 2.0);
        format!(
            "M{} {}A{} {} 0 1 0 {} {}A{} {} 0 1 0 {} {}Z",
            n(x0),
            n(y0),
            n(rx),
            n(ry),
            n(x1),
            n(y1),
            n(rx),
            n(ry),
            n(x0),
            n(y0)
        )
    }

    /// An arc of the ellipse in `rect`, counter-clockwise from the ray to
    /// `start` to the ray to `end`; `how` closes it as a pie or a chord.
    fn arc(&self, rect: [f64; 4], start: (f64, f64), end: (f64, f64), how: &str) -> String {
        let (l, t) = self.st.map(rect[0], rect[1]);
        let (r, b) = self.st.map(rect[2], rect[3]);
        let (cx, cy, rx, ry) = ((l + r) / 2.0, (t + b) / 2.0, (r - l).abs() / 2.0, (b - t).abs() / 2.0);
        if rx <= 0.0 || ry <= 0.0 {
            return String::new();
        }
        let angle = |p: (f64, f64)| {
            let (x, y) = self.st.map(p.0, p.1);
            ((y - cy) / ry).atan2((x - cx) / rx)
        };
        let (a0, a1) = (angle(start), angle(end));
        // Counter-clockwise on a screen is a falling angle.
        let mut sweep = a0 - a1;
        if sweep <= 0.0 {
            sweep += std::f64::consts::TAU;
        }
        let at = |a: f64| (cx + rx * a.cos(), cy + ry * a.sin());
        let ((x0, y0), (x1, y1)) = (at(a0), at(a1));
        let large = u8::from(sweep > std::f64::consts::PI);
        let curve = format!("M{} {}A{} {} 0 {large} 0 {} {}", n(x0), n(y0), n(rx), n(ry), n(x1), n(y1));
        match how {
            "pie" => format!("{curve}L{} {}Z", n(cx), n(cy)),
            "chord" => format!("{curve}Z"),
            _ => curve,
        }
    }

    /// A shape: added to the open path, or drawn with the pen and brush.
    fn shape(&mut self, d: String, fill: bool) {
        if d.is_empty() || !self.room() {
            return;
        }
        match &mut self.path {
            Some(path) => path.push_str(&d),
            None => self.paint(&d, fill, true),
        }
    }

    /// `d` painted: filled with the brush, stroked with the pen.
    fn paint(&mut self, d: &str, fill: bool, stroke: bool) {
        let fill = self.st.brush.filter(|_| fill);
        let pen = self.st.pen.filter(|_| stroke);
        if (fill.is_none() && pen.is_none()) || d.is_empty() || !self.room() {
            return;
        }
        self.out.push_str(&format!("<path d=\"{d}\" fill=\"{}\"", fill.map_or("none".to_string(), colour)));
        if fill.is_some() && self.st.even_odd {
            self.out.push_str(" fill-rule=\"evenodd\"");
        }
        if let Some(pen) = pen {
            let width = pen.width * self.st.scale();
            self.out.push_str(&format!(" stroke=\"{}\" stroke-linejoin=\"round\"", colour(pen.colour)));
            // A pen of no width is one device pixel, whatever the size.
            match width > 0.0 {
                true => self.out.push_str(&format!(" stroke-width=\"{}\"", n(width.max(0.01)))),
                false => self.out.push_str(" stroke-width=\"1\" vector-effect=\"non-scaling-stroke\""),
            }
            if !pen.dash.is_empty() {
                let unit = if width > 0.0 { width } else { 1.0 };
                let dashes: Vec<String> =
                    pen.dash.split(' ').filter_map(|d| d.parse::<f64>().ok()).map(|d| n(d * unit)).collect();
                self.out.push_str(&format!(" stroke-dasharray=\"{}\"", dashes.join(" ")));
            }
        }
        self.out.push_str("/>");
    }

    /// A line of text at `x, y` of the file.
    fn text(&mut self, x: f64, y: f64, text: &str) {
        let text = text.trim_end_matches('\0');
        if text.trim().is_empty() || !self.room() {
            return;
        }
        let (px, py) = self.st.map(x, y);
        let size = (self.st.font.height.abs() * self.st.scale()).max(0.1);
        // The reference point is the text's top unless the file says its
        // baseline (24) or its bottom (8).
        let dy = match self.st.align & 24 {
            24 => 0.0,
            8 => -size * 0.2,
            _ => size * 0.8,
        };
        let anchor = match self.st.align & 6 {
            6 => " text-anchor=\"middle\"",
            2 => " text-anchor=\"end\"",
            _ => "",
        };
        let mut attrs = format!(
            "x=\"{}\" y=\"{}\" font-size=\"{}\" fill=\"{}\"{anchor}",
            n(px),
            n(py + dy),
            n(size),
            colour(self.st.text)
        );
        if !self.st.font.face.is_empty() {
            attrs.push_str(&format!(
                " font-family=\"{}, sans-serif\"",
                esc(&self.st.font.face.replace(['"', '\'', ','], ""))
            ));
        }
        if self.st.font.bold {
            attrs.push_str(" font-weight=\"bold\"");
        }
        if self.st.font.italic {
            attrs.push_str(" font-style=\"italic\"");
        }
        if self.st.font.turn != 0.0 {
            attrs.push_str(&format!(" transform=\"rotate({} {} {})\"", n(-self.st.font.turn / 10.0), n(px), n(py)));
        }
        self.out.push_str(&format!("<text {attrs} xml:space=\"preserve\">{}</text>", esc(text)));
    }

    /// A bitmap (a DIB's header and bits) stretched into `x, y, w, h`.
    fn bitmap(&mut self, header: &[u8], bits: &[u8], rect: (f64, f64, f64, f64)) {
        let u32_at = |at: usize| header.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
        let (Some(size), Some(depth)) = (u32_at(0), header.get(14..16).map(|s| u16::from_le_bytes([s[0], s[1]])))
        else {
            return self.skip("a bitmap with no header");
        };
        if size < 40 || header.len() + bits.len() > BITMAP_CAP.saturating_sub(self.bitmaps) || !self.room() {
            return self.skip("a bitmap past the budget");
        }
        // A file's header comes first: where the bits start, past the palette.
        let colours = match (depth, u32_at(32).unwrap_or(0)) {
            (1..=8, 0) => 1usize << depth,
            (1..=8, used) => used as usize,
            _ => 0,
        };
        let masks = if size == 40 && u32_at(16) == Some(3) { 12 } else { 0 };
        let offset = 14 + size as usize + masks + colours * 4;
        // Header and bits in one run have the palette between them already.
        let offset = offset.min(14 + header.len());
        let mut file = Vec::with_capacity(14 + header.len() + bits.len());
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&((14 + header.len() + bits.len()) as u32).to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&(offset as u32).to_le_bytes());
        file.extend_from_slice(header);
        file.extend_from_slice(bits);
        self.bitmaps += file.len();
        let (x0, y0) = self.st.map(rect.0, rect.1);
        let (x1, y1) = self.st.map(rect.0 + rect.2, rect.1 + rect.3);
        self.out.push_str(&format!(
            "<image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\" href=\"{}\"/>",
            n(x0.min(x1)),
            n(y0.min(y1)),
            n((x1 - x0).abs()),
            n((y1 - y0).abs()),
            util::data_url("image/bmp", &file)
        ));
    }

    /// The object in slot `index` becomes the pen, the brush or the font.
    fn select(&mut self, index: usize) {
        match self.objects.get(index).cloned().flatten() {
            Some(Object::Pen(pen)) => self.st.pen = pen,
            Some(Object::Brush(brush)) => self.st.brush = brush,
            Some(Object::Font(font)) => self.st.font = font,
            _ => {}
        }
    }

    fn save(&mut self) {
        if self.saved.len() < 256 {
            self.saved.push(self.st.clone());
        }
    }

    /// The whole SVG: `view` is its box, `width` and `height` its size.
    /// A metafile is drawn for white paper: the picture brings its own.
    fn finish(self, view: (f64, f64, f64, f64), width: f64, height: f64, records: usize) -> Drawing {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"{} {} {} {}\" style=\"background:#fff\">{}</svg>",
            n(width),
            n(height),
            n(view.0),
            n(view.1),
            n(view.2),
            n(view.3),
            self.out
        );
        Drawing { svg, width, height, records, skipped: self.skipped, cut: self.cut }
    }
}

/// A pen's dash pattern by its style: dash, dot, dash-dot, dash-dot-dot.
fn dash(style: u32) -> &'static str {
    match style & 0xF {
        1 => "6 3",
        2 => "1 2",
        3 => "6 2 1 2",
        4 => "6 2 1 2 1 2",
        _ => "",
    }
}

/// A size that fits a page: at most 1200 pixels wide, its shape kept.
fn fit(width: f64, height: f64) -> (f64, f64) {
    let (width, height) = (width.abs().max(1.0), height.abs().max(1.0));
    let shrink = (1200.0 / width).min(1.0);
    (width * shrink, height * shrink)
}

/// A WMF: 16-bit records, each a size in words, a function, its words
/// (the last argument first).
fn wmf(b: &[u8]) -> Option<Drawing> {
    let i16_at = |at: usize| b.get(at..at + 2).map(|s| f64::from(i16::from_le_bytes([s[0], s[1]])));
    let u16_at = |at: usize| b.get(at..at + 2).map(|s| u16::from_le_bytes([s[0], s[1]]));
    let u32_at = |at: usize| b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    // A placeable header says the picture's box and its units an inch.
    let placed = b.starts_with(&[0xd7, 0xcd, 0xc6, 0x9a]);
    let frame =
        placed.then(|| Some((i16_at(6)?, i16_at(8)?, i16_at(10)?, i16_at(12)?, f64::from(u16_at(14)?)))).flatten();
    let start = if placed { 22 } else { 0 };
    let header = usize::from(u16_at(start + 2)?) * 2;
    let mut p = Player::new();
    let mut window: Option<(f64, f64, f64, f64)> = None;
    if let Some((l, t, r, btm, _)) = frame {
        p.st.window = (l, t, r - l, btm - t);
        p.st.viewport = (0.0, 0.0, (r - l).abs(), (btm - t).abs());
    }
    let (mut at, mut records) = (start + header, 0usize);
    while let (Some(size), Some(function)) = (u32_at(at), u16_at(at + 4)) {
        let size = size as usize * 2;
        if size < 6 || function == 0 || !p.room() {
            break;
        }
        let Some(rec) = b.get(at..at + size) else { break };
        at += size;
        records += 1;
        // The record's words, from its first argument.
        let w = |i: usize| rec.get(6 + i * 2..8 + i * 2).map_or(0.0, |s| f64::from(i16::from_le_bytes([s[0], s[1]])));
        let u = |i: usize| rec.get(6 + i * 2..8 + i * 2).map_or(0u32, |s| u32::from(u16::from_le_bytes([s[0], s[1]])));
        let words = (size - 6) / 2;
        let points = |from: usize, count: usize| -> Vec<(f64, f64)> {
            (0..count.min(words.saturating_sub(from) / 2)).map(|i| (w(from + i * 2), w(from + i * 2 + 1))).collect()
        };
        let make = |p: &mut Player, object: Object| match p.objects.iter().position(Option::is_none) {
            Some(free) => p.objects[free] = Some(object),
            None if p.objects.len() < 65_536 => p.objects.push(Some(object)),
            None => {}
        };
        match function {
            0x020B => (p.st.window.1, p.st.window.0) = (w(0), w(1)),
            0x020C => {
                (p.st.window.3, p.st.window.2) = (w(0), w(1));
                // The first window is the picture's own space.
                if window.is_none() {
                    window = Some(p.st.window);
                    p.st.viewport = (0.0, 0.0, p.st.window.2.abs(), p.st.window.3.abs());
                }
            }
            0x001E => p.save(),
            0x0127 => {
                if let Some(state) = p.saved.pop() {
                    p.st = state;
                }
            }
            0x0106 => p.st.even_odd = u(0) != 2,
            0x012E => p.st.align = u(0),
            0x0209 => p.st.text = u(0) | u(1) << 16,
            0x02FA => {
                let style = u(0);
                let pen = Pen { colour: u(3) | u(4) << 16, width: w(1).abs(), dash: dash(style) };
                make(&mut p, Object::Pen((style & 0xF != 5).then_some(pen)));
            }
            0x02FC => make(&mut p, Object::Brush((u(0) != 1).then_some(u(1) | u(2) << 16))),
            0x02FB => {
                let face = rec
                    .get(6 + 18..)
                    .map(|f| cp1252(f.split(|c| *c == 0).next().unwrap_or_default()))
                    .unwrap_or_default();
                let italic = rec.get(6 + 10).is_some_and(|i| *i != 0);
                make(&mut p, Object::Font(Font { height: w(0), bold: w(4) >= 600.0, italic, turn: w(2), face }));
            }
            // Objects this player does not use still take their slot.
            0x00F7 | 0x01F9 | 0x0142 | 0x06FF => make(&mut p, Object::Other),
            0x012D => p.select(u(0) as usize),
            0x01F0 => {
                if let Some(slot) = p.objects.get_mut(u(0) as usize) {
                    *slot = None;
                }
            }
            0x0214 => p.st.at = (w(1), w(0)),
            0x0213 => {
                let d = p.poly(&[p.st.at, (w(1), w(0))], false);
                p.shape(d, false);
                p.st.at = (w(1), w(0));
            }
            0x0324 => {
                let d = p.poly(&points(1, u(0) as usize), true);
                p.shape(d, true);
            }
            0x0325 => {
                let d = p.poly(&points(1, u(0) as usize), false);
                p.shape(d, false);
            }
            0x0538 => {
                let count = (u(0) as usize).min(words);
                let mut from = 1 + count;
                let mut d = String::new();
                for i in 0..count {
                    let len = u(1 + i) as usize;
                    d.push_str(&p.poly(&points(from, len), true));
                    from += len * 2;
                }
                p.shape(d, true);
            }
            0x041B => {
                let d = p.poly(&[(w(3), w(2)), (w(1), w(2)), (w(1), w(0)), (w(3), w(0))], true);
                p.shape(d, true);
            }
            0x061C => {
                // Round corners are drawn square: the box is right, its corners near.
                let d = p.poly(&[(w(5), w(4)), (w(3), w(4)), (w(3), w(2)), (w(5), w(2))], true);
                p.shape(d, true);
            }
            0x0418 => {
                let d = p.ellipse(w(3), w(2), w(1), w(0));
                p.shape(d, true);
            }
            0x0817 | 0x081A | 0x0830 => {
                let how = match function {
                    0x081A => "pie",
                    0x0830 => "chord",
                    _ => "arc",
                };
                let d = p.arc([w(7), w(6), w(5), w(4)], (w(3), w(2)), (w(1), w(0)), how);
                p.shape(d, how != "arc");
            }
            0x0521 => {
                let len = u(0) as usize;
                let text = cp1252(rec.get(8..8 + len).unwrap_or_default());
                let after = 1 + len.div_ceil(2);
                p.text(w(after + 1), w(after), &text);
            }
            0x0A32 => {
                let (len, options) = (u(2) as usize, u(3));
                let from = 6 + 8 + if options & 6 != 0 { 8 } else { 0 };
                let text = cp1252(rec.get(from..from + len).unwrap_or_default());
                p.text(w(1), w(0), &text);
            }
            0x0F43 | 0x0B41 | 0x0940 => {
                // The bitmap's box, then the bitmap itself.
                let (rect, from) = match function {
                    0x0F43 => ((w(10), w(9), w(8), w(7)), 6 + 22),
                    0x0B41 => ((w(9), w(8), w(7), w(6)), 6 + 20),
                    _ => ((w(7), w(6), w(5), w(4)), 6 + 16),
                };
                p.bitmap(rec.get(from..).unwrap_or_default(), &[], rect);
            }
            // State this player has no use for.
            0x0102 | 0x0104 | 0x0107 | 0x0103 | 0x0201 | 0x0416 | 0x0415 | 0x0234 | 0x0035 | 0x0037 | 0x020A
            | 0x0108 | 0x0105 | 0x012C | 0x0626 | 0x0228 | 0x0149 => {}
            0x061D => p.skip("pattern fills"),
            0x0419 | 0x0548 => p.skip("flood fills"),
            _ => p.skip("some calls"),
        }
    }
    let view = (0.0, 0.0, p.st.viewport.2.max(1.0), p.st.viewport.3.max(1.0));
    let view = window.map_or(view, |w| (0.0, 0.0, w.2.abs().max(1.0), w.3.abs().max(1.0)));
    // The size on a page: by the placeable header's units, else the box itself.
    let (width, height) = match frame {
        Some((l, t, r, btm, inch)) if inch > 0.0 => fit((r - l) / inch * 96.0, (btm - t) / inch * 96.0),
        _ => fit(view.2, view.3),
    };
    Some(p.finish(view, width, height, records))
}

/// An EMF: 32-bit records, each a type, a size in bytes, its fields.
fn emf(b: &[u8]) -> Option<Drawing> {
    let i32_at =
        |at: usize| b.get(at..at.checked_add(4)?).map(|s| f64::from(i32::from_le_bytes([s[0], s[1], s[2], s[3]])));
    let u32_at = |at: usize| b.get(at..at.checked_add(4)?).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    let f32_at =
        |at: usize| b.get(at..at.checked_add(4)?).map(|s| f64::from(f32::from_le_bytes([s[0], s[1], s[2], s[3]])));
    let bounds = (i32_at(8)?, i32_at(12)?, i32_at(16)?, i32_at(20)?);
    let frame = (i32_at(24)?, i32_at(28)?, i32_at(32)?, i32_at(36)?);
    let mut p = Player::new();
    let (mut at, mut records) = (0usize, 0usize);
    // What the file itself draws on: the first viewport and window it sets.
    while let (Some(kind), Some(size)) = (u32_at(at), u32_at(at + 4)) {
        let size = size as usize;
        if size < 8 || !size.is_multiple_of(4) || !p.room() {
            break;
        }
        let Some(rec) = b.get(at..at.checked_add(size)?) else { break };
        at += size;
        records += 1;
        if kind == 14 {
            break;
        }
        let i = |n: usize| {
            rec.get(8 + n * 4..12 + n * 4).map_or(0.0, |s| f64::from(i32::from_le_bytes([s[0], s[1], s[2], s[3]])))
        };
        let u =
            |n: usize| rec.get(8 + n * 4..12 + n * 4).map_or(0u32, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
        // Points after the record's bounds: 32-bit pairs, or 16-bit ones.
        let points = |from: usize, count: usize, short: bool| -> Vec<(f64, f64)> {
            let step = if short { 4 } else { 8 };
            let count = count.min(rec.len().saturating_sub(from) / step);
            (0..count)
                .map(|n| {
                    let at = from + n * step;
                    match short {
                        true => (
                            f64::from(i16::from_le_bytes([rec[at], rec[at + 1]])),
                            f64::from(i16::from_le_bytes([rec[at + 2], rec[at + 3]])),
                        ),
                        false => (
                            f64::from(i32::from_le_bytes([rec[at], rec[at + 1], rec[at + 2], rec[at + 3]])),
                            f64::from(i32::from_le_bytes([rec[at + 4], rec[at + 5], rec[at + 6], rec[at + 7]])),
                        ),
                    }
                })
                .collect()
        };
        let set = |p: &mut Player, index: usize, object: Object| {
            if index < 65_536 {
                if p.objects.len() <= index {
                    p.objects.resize(index + 1, None);
                }
                p.objects[index] = Some(object);
            }
        };
        match kind {
            1 => {}
            9 => (p.st.window.2, p.st.window.3) = (i(0), i(1)),
            10 => (p.st.window.0, p.st.window.1) = (i(0), i(1)),
            11 => (p.st.viewport.2, p.st.viewport.3) = (i(0), i(1)),
            12 => (p.st.viewport.0, p.st.viewport.1) = (i(0), i(1)),
            // Text mode: a unit is a pixel, whatever the extents said.
            17 if u(0) == 1 => (p.st.window.2, p.st.window.3, p.st.viewport.2, p.st.viewport.3) = (1.0, 1.0, 1.0, 1.0),
            19 => p.st.even_odd = u(0) != 2,
            22 => p.st.align = u(0),
            24 => p.st.text = u(0),
            27 => {
                p.st.at = (i(0), i(1));
                if let Some(path) = &mut p.path {
                    let (x, y) = p.st.map(i(0), i(1));
                    path.push_str(&format!("M{} {}", n(x), n(y)));
                }
            }
            33 => p.save(),
            34 => {
                // Back by a count, or to a place in the stack.
                let back = i(0);
                let keep = if back < 0.0 {
                    p.saved.len().saturating_sub(-back as usize)
                } else {
                    (back as usize).saturating_sub(1)
                };
                if keep < p.saved.len() {
                    p.saved.truncate(keep + 1);
                    if let Some(state) = p.saved.pop() {
                        p.st = state;
                    }
                }
            }
            35 | 36 => {
                let m: Vec<f64> = (0..6).map(|n| f32_at(at - size + 8 + n * 4).unwrap_or(0.0)).collect();
                let m = [m[0], m[1], m[2], m[3], m[4], m[5]];
                let [a, b2, c, d, e, f] = p.st.world;
                // `first` then `then`, as one transform.
                let join = |first: [f64; 6], then: [f64; 6]| {
                    [
                        first[0] * then[0] + first[1] * then[2],
                        first[0] * then[1] + first[1] * then[3],
                        first[2] * then[0] + first[3] * then[2],
                        first[2] * then[1] + first[3] * then[3],
                        first[4] * then[0] + first[5] * then[2] + then[4],
                        first[4] * then[1] + first[5] * then[3] + then[5],
                    ]
                };
                p.st.world = match (kind, u(6)) {
                    (35, _) | (36, 4) => m,
                    (36, 1) => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    (36, 2) => join(m, [a, b2, c, d, e, f]),
                    _ => join([a, b2, c, d, e, f], m),
                };
            }
            37 => {
                let index = u(0);
                match index {
                    0x8000_0000 => p.st.brush = Some(0xFF_FFFF),
                    0x8000_0001 => p.st.brush = Some(0xC0_C0C0),
                    0x8000_0002 => p.st.brush = Some(0x80_8080),
                    0x8000_0003 => p.st.brush = Some(0x40_4040),
                    0x8000_0004 => p.st.brush = Some(0),
                    0x8000_0005 => p.st.brush = None,
                    0x8000_0006 => p.st.pen = Some(Pen { colour: 0xFF_FFFF, width: 0.0, dash: "" }),
                    0x8000_0007 => p.st.pen = Some(Pen { colour: 0, width: 0.0, dash: "" }),
                    0x8000_0008 => p.st.pen = None,
                    index if index & 0x8000_0000 != 0 => {}
                    index => p.select(index as usize),
                }
            }
            38 => {
                let style = u(1);
                let pen = Pen { colour: u(4), width: i(2).abs(), dash: dash(style) };
                set(&mut p, u(0) as usize, Object::Pen((style & 0xF != 5).then_some(pen)));
            }
            95 => {
                let style = u(5);
                let pen = Pen { colour: u(8), width: f64::from(u(6)), dash: dash(style) };
                set(&mut p, u(0) as usize, Object::Pen((style & 0xF != 5).then_some(pen)));
            }
            39 => set(&mut p, u(0) as usize, Object::Brush((u(1) != 1).then_some(u(2)))),
            82 => {
                let face = utf16le(rec.get(12 + 28..(12 + 28 + 64).min(rec.len())).unwrap_or_default());
                let face = face.split('\0').next().unwrap_or_default().to_string();
                let italic = rec.get(12 + 20).is_some_and(|v| *v != 0);
                set(
                    &mut p,
                    u(0) as usize,
                    Object::Font(Font { height: i(1), bold: i(5) >= 600.0, italic, turn: i(3), face }),
                );
            }
            // Other objects still take their slot.
            93 | 94 | 40 | 49 | 99 => set(&mut p, u(0) as usize, Object::Other),
            42 => {
                let d = p.ellipse(i(0), i(1), i(2), i(3));
                p.shape(d, true);
            }
            43 | 44 => {
                let d = p.poly(&[(i(0), i(1)), (i(2), i(1)), (i(2), i(3)), (i(0), i(3))], true);
                p.shape(d, true);
            }
            45..=47 => {
                let how = ["arc", "chord", "pie"][(kind - 45) as usize];
                let d = p.arc([i(0), i(1), i(2), i(3)], (i(4), i(5)), (i(6), i(7)), how);
                p.shape(d, how != "arc");
            }
            54 => {
                let to = (i(0), i(1));
                match &mut p.path {
                    Some(path) => {
                        let (x, y) = p.st.map(to.0, to.1);
                        path.push_str(&format!("L{} {}", n(x), n(y)));
                    }
                    None => {
                        let d = p.poly(&[p.st.at, to], false);
                        p.shape(d, false);
                    }
                }
                p.st.at = to;
            }
            // Polygons, polylines and curves; the 16-bit kinds are 85 to 89.
            2..=6 | 85..=89 => {
                let short = kind >= 85;
                let what = if short { kind - 83 } else { kind };
                let pts = points(8 + 20, u(4) as usize, short);
                let Some(last) = pts.last().copied() else { continue };
                let d = match what {
                    2 => p.bezier(&pts, true),
                    3 => p.poly(&pts, true),
                    4 => p.poly(&pts, false),
                    // The "to" kinds go on from where the pen is.
                    5 => p.bezier(&pts, false),
                    _ => p.poly(&pts, false).replacen('M', "L", 1),
                };
                match (&mut p.path, what) {
                    (Some(path), _) => path.push_str(&d),
                    (None, 5 | 6) => {
                        let (x, y) = p.st.map(p.st.at.0, p.st.at.1);
                        let d = format!("M{} {}{d}", n(x), n(y));
                        p.shape(d, false);
                    }
                    (None, _) => p.shape(d, what == 3),
                }
                if matches!(what, 5 | 6) {
                    p.st.at = last;
                }
            }
            7 | 8 | 90 | 91 => {
                let short = kind >= 90;
                let closed = matches!(kind, 8 | 91);
                let count = (u(4) as usize).min(rec.len() / 4);
                let mut from = 8 + 24 + count * 4;
                let mut d = String::new();
                for n in 0..count {
                    let len = u(6 + n) as usize;
                    d.push_str(&p.poly(&points(from, len, short), closed));
                    from = from.saturating_add(len.saturating_mul(if short { 4 } else { 8 }));
                }
                p.shape(d, closed);
            }
            59 => p.path = Some(String::new()),
            60 => p.done = p.path.take().unwrap_or_default(),
            61 => {
                if let Some(path) = &mut p.path {
                    path.push('Z');
                }
            }
            68 => (p.path, p.done) = (None, String::new()),
            62..=64 => {
                let d = std::mem::take(&mut p.done);
                p.paint(&d, kind != 64, kind != 62);
            }
            83 | 84 => {
                let (x, y, len, offset) = (i(7), i(8), u(9) as usize, u(10) as usize);
                let text = match kind {
                    84 => utf16le(
                        rec.get(offset..offset.saturating_add(len.saturating_mul(2)).min(rec.len()))
                            .unwrap_or_default(),
                    ),
                    _ => cp1252(rec.get(offset..offset.saturating_add(len).min(rec.len())).unwrap_or_default()),
                };
                // The reference point, or the pen's place when the file says so.
                let (x, y) = if p.st.align & 1 != 0 { p.st.at } else { (x, y) };
                p.text(x, y, &text);
            }
            81 => {
                let (header, header_len, bits, bits_len) =
                    (u(10) as usize, u(11) as usize, u(12) as usize, u(13) as usize);
                let part = |from: usize, len: usize| rec.get(from..from.checked_add(len)?);
                match (part(header, header_len), part(bits, bits_len)) {
                    (Some(header), Some(bits)) if header_len >= 40 => {
                        p.bitmap(header, bits, (i(4), i(5), i(16), i(17)))
                    }
                    _ => p.skip("a bitmap with no header"),
                }
            }
            // State this player has no use for, and comments (EMF+ lives there).
            13
            | 15
            | 16
            | 17
            | 18
            | 20
            | 21
            | 23
            | 25
            | 26
            | 28..=32
            | 48
            | 50..=53
            | 57
            | 58
            | 67
            | 70
            | 73
            | 75
            | 98
            | 115 => {}
            76..=80 | 114 | 116 => p.skip("bitmaps drawn through a raster operation"),
            118 => p.skip("gradient fills"),
            _ => p.skip("some calls"),
        }
    }
    // The picture's box: what it drew on in pixels; its size from its frame
    // in hundredths of a millimetre.
    let view = (bounds.0, bounds.1, (bounds.2 - bounds.0 + 1.0).max(1.0), (bounds.3 - bounds.1 + 1.0).max(1.0));
    let (width, height) = match (frame.2 - frame.0, frame.3 - frame.1) {
        (w, h) if w > 0.0 && h > 0.0 => fit(w / 2540.0 * 96.0, h / 2540.0 * 96.0),
        _ => fit(view.2, view.3),
    };
    Some(p.finish(view, width, height, records))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec16(function: u16, words: &[i16]) -> Vec<u8> {
        let mut out = ((3 + words.len()) as u32).to_le_bytes().to_vec();
        out.extend(function.to_le_bytes());
        out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
        out
    }

    /// A placeable WMF: its box and units, then a header of 9 words.
    fn wmf_file(records: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0xd7, 0xcd, 0xc6, 0x9a, 0, 0];
        for v in [0i16, 0, 2880, 1440, 1440, 0, 0, 0] {
            out.extend(v.to_le_bytes());
        }
        out.extend([1, 0, 9, 0, 0, 3]);
        out.extend([0; 12]);
        for r in records {
            out.extend(r);
        }
        out.extend(rec16(0, &[]));
        out
    }

    /// A WMF's shapes come out in its window's space with the pen and
    /// brush selected when they were drawn: a slot freed is used again,
    /// a null brush fills nothing, a saved state comes back.
    #[test]
    fn a_wmf_plays_its_shapes_with_the_selected_pen_and_brush() {
        let file = wmf_file(&[
            rec16(0x020B, &[10, 100]),
            rec16(0x020C, &[-500, 1000]),
            rec16(0x02FC, &[0, 0x00FF, 0x0000, 0]),
            rec16(0x02FA, &[0, 4, 0, 0x0000, 0x00FF]),
            rec16(0x012D, &[0]),
            rec16(0x012D, &[1]),
            rec16(0x0324, &[3, 100, 10, 600, 10, 600, -240]),
            rec16(0x001E, &[]),
            rec16(0x01F0, &[0]),
            rec16(0x02FC, &[1, 0, 0, 0]),
            rec16(0x012D, &[0]),
            rec16(0x041B, &[-90, 300, 10, 100]),
            rec16(0x0127, &[]),
            rec16(0x0325, &[2, 100, 10, 1100, -490]),
            rec16(0x0538, &[2, 3, 3, 0, 0, 10, 0, 10, 10, 20, 20, 30, 20, 30, 30]),
            rec16(0x0209, &[0x00FF, 0x0000]),
            rec16(0x0521, &[3, 0x6948, 0x0021, -100, 200]),
            rec16(0x0418, &[-200, 400, -100, 200]),
            rec16(0x9999u16, &[1, 2]),
        ]);
        assert_eq!(kind(&file), Some("wmf"));
        let d = svg(&file).unwrap();
        assert!(
            d.svg.starts_with(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"192\" height=\"96\" viewBox=\"0 0 1000 500\" style=\"background:#fff\">"
            ),
            "{}",
            d.svg
        );
        // The y axis points up in this file: its -240 is 250 below the top.
        assert!(d.svg.contains("<path d=\"M0 0L500 0L500 250Z\" fill=\"#ff0000\" fill-rule=\"evenodd\" stroke=\"#0000ff\" stroke-linejoin=\"round\" stroke-width=\"4\"/>"), "{}", d.svg);
        assert!(d.svg.contains("<path d=\"M0 0L200 0L200 100L0 100Z\" fill=\"none\" stroke=\"#0000ff\""), "{}", d.svg);
        assert!(d.svg.contains("<path d=\"M0 0L1000 500\" fill=\"none\" stroke=\"#0000ff\""), "{}", d.svg);
        assert!(d.svg.contains("d=\"M-100 10L-90 10L-90 0ZM-80 -10L-70 -10L-70 -20Z\" fill=\"#ff0000\""), "{}", d.svg);
        assert!(
            d.svg.contains(
                "<text x=\"100\" y=\"119.6\" font-size=\"12\" fill=\"#ff0000\" xml:space=\"preserve\">Hi!</text>"
            ),
            "{}",
            d.svg
        );
        assert!(d.svg.contains("A100 50 0 1 0 300 160"), "an ellipse is two arcs: {}", d.svg);
        assert_eq!((d.records, d.skipped.as_slice()), (19, &["some calls"][..]));
        // Cut anywhere, it plays what is whole.
        for cut in 0..file.len() {
            let _ = svg(&file[..cut]);
        }
        assert!(svg(b"\xd7\xcd\xc6\x9a").is_none() && svg(b"plain").is_none());
    }

    fn rec32(kind: u32, fields: &[i32]) -> Vec<u8> {
        let mut out = kind.to_le_bytes().to_vec();
        out.extend(((8 + fields.len() * 4) as u32).to_le_bytes());
        out.extend(fields.iter().flat_map(|f| f.to_le_bytes()));
        out
    }

    fn emf_file(records: &[Vec<u8>]) -> Vec<u8> {
        // The header: bounds in pixels, the frame in 0.01 mm, the signature.
        let mut head = vec![0i32; 20];
        (head[0], head[1], head[2], head[3]) = (0, 0, 199, 99);
        (head[4], head[5], head[6], head[7]) = (0, 0, 5292, 2646);
        head[8] = i32::from_le_bytes(*b" EMF");
        let mut out = rec32(1, &head);
        for r in records {
            out.extend(r);
        }
        out.extend(rec32(14, &[0, 0, 20]));
        out
    }

    /// An EMF's calls go through its window, viewport and world
    /// transform; a path is filled when the file says; text is UTF-16
    /// with the font it selected; a stock object needs no slot.
    #[test]
    fn an_emf_plays_through_its_transforms_paths_and_text() {
        let text: Vec<u8> = "Añ".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let mut out_text = rec32(84, &[0, 0, 0, 0, 1, 0, 0, 10, 20, 2, 76, 0, 0, 0, 0, 0, 0]);
        out_text.extend(&text);
        let size = out_text.len() as u32;
        out_text[4..8].copy_from_slice(&size.to_le_bytes());
        let mut font = rec32(82, &[2, -40, 0, 0, 0, 700]);
        font.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        font.extend("Arial\0".encode_utf16().flat_map(|u| u.to_le_bytes()));
        font.extend([0; 4]);
        let size = font.len() as u32;
        font[4..8].copy_from_slice(&size.to_le_bytes());
        let half = 0.5f32.to_bits() as i32;
        let file = emf_file(&[
            rec32(9, &[400, 200]),
            rec32(11, &[200, 100]),
            rec32(39, &[1, 0, 0x00_00FF00, 0]),
            rec32(38, &[3, 0, 2, 0, 0x00_FF0000]),
            rec32(37, &[1]),
            rec32(37, &[3]),
            rec32(
                86,
                &[
                    0,
                    0,
                    0,
                    0,
                    3,
                    i32::from_le_bytes([0, 0, 0, 0]),
                    i32::from_le_bytes([144, 1, 0, 0]),
                    i32::from_le_bytes([144, 1, 200, 0]),
                ],
            ),
            rec32(37, &[0x8000_0008u32 as i32]),
            rec32(59, &[]),
            rec32(27, &[0, 0]),
            rec32(54, &[100, 0]),
            rec32(
                88,
                &[
                    0,
                    0,
                    0,
                    0,
                    3,
                    i32::from_le_bytes([100, 0, 50, 0]),
                    i32::from_le_bytes([50, 0, 100, 0]),
                    i32::from_le_bytes([0, 0, 100, 0]),
                ],
            ),
            rec32(61, &[]),
            rec32(60, &[]),
            rec32(62, &[0, 0, 0, 0]),
            rec32(36, &[half, 0, 0, half, 0, 0, 2]),
            rec32(43, &[0, 0, 400, 200]),
            rec32(37, &[2]),
            out_text,
            font,
            rec32(118, &[0]),
        ]);
        assert_eq!(kind(&file), Some("emf"));
        let d = svg(&file).unwrap();
        assert!(d.svg.contains("width=\"200.01\" height=\"100.01\" viewBox=\"0 0 200 100\""), "{}", d.svg);
        assert!(d.svg.contains("<path d=\"M0 0L200 0L200 100Z\" fill=\"#00ff00\" fill-rule=\"evenodd\" stroke=\"#0000ff\" stroke-linejoin=\"round\" stroke-width=\"1\"/>"), "{}", d.svg);
        assert!(
            d.svg.contains("<path d=\"M0 0L50 0C50 25 25 50 0 50 Z\" fill=\"#00ff00\" fill-rule=\"evenodd\"/>"),
            "{}",
            d.svg
        );
        assert!(
            d.svg.contains("<path d=\"M0 0L100 0L100 50L0 50Z\" fill=\"#00ff00\""),
            "the world transform halves it: {}",
            d.svg
        );
        assert!(d.svg.contains("font-size=\"3\"") && d.svg.contains(">Añ</text>"), "{}", d.svg);
        assert_eq!(d.skipped, ["gradient fills"]);
        for cut in 0..file.len() {
            let _ = svg(&file[..cut]);
        }
    }

    /// A metafile on its own is named by its header, gzipped or not, and
    /// shown as the drawing it plays; in a document it is a picture.
    #[test]
    fn a_metafile_is_named_and_drawn_alone_gzipped_or_in_a_document() {
        use std::io::Write as _;
        let wmf = wmf_file(&[rec16(0x020C, &[100, 100]), rec16(0x041B, &[90, 90, 10, 10])]);
        let emf = emf_file(&[rec32(43, &[0, 0, 50, 50])]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&emf).unwrap();
        let gz = gz.finish().unwrap();
        let named = |bytes: &[u8], name: &str| crate::detect::detect_name(bytes, name).format.id;
        assert_eq!((named(&wmf, "x"), named(&emf, "x.bin"), named(&gz, "x.gz")), ("wmf", "emf", "emf"));
        // A bare header, with no placeable one before it.
        assert_eq!(named(&wmf[22..], "x"), "wmf");
        for (name, bytes, id) in [("a.wmf", &wmf, "wmf"), ("a.emz", &gz, "emf")] {
            let doc = crate::img::read(&crate::scratch::file(name, bytes), Some(id)).unwrap();
            let Body::Image { src, width, height, .. } = &doc.body else { panic!("{:?}", doc.body) };
            assert!(src.starts_with("data:image/svg+xml;base64,") && *width > 0 && *height > 0, "{src}");
            assert_eq!(doc.notes.iter().any(|n| n == "unzipped for the window"), id == "emf");
        }
        let empty = wmf_file(&[rec16(0x020C, &[100, 100])]);
        let doc = crate::img::read(&crate::scratch::file("e.wmf", &empty), Some("wmf")).unwrap();
        assert!(matches!(doc.body, Body::Unsupported { .. }), "{:?}", doc.body);
        let mut pics = crate::office_kit::Pics::default();
        assert!(pics.img(&wmf, "logo").starts_with("<img src=\"data:image/svg+xml;base64,"));
        assert!(pics.img(&empty, "").contains("cannot draw it"));
        assert_eq!((pics.shown, pics.cut), (1, 1));
    }
}
