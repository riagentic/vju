//! The one renderer all 2D line work goes through: a sheet of paths,
//! circles and text in the file's own units (y up), written as one SVG
//! fitted to the window. A drawing, a toolpath, a board and a stitch
//! pattern are all a sheet.

use crate::schema::{Body, Doc};
use crate::util;

/// The most points one sheet keeps: what is past it is counted, not
/// drawn, so the SVG stays a few megabytes whatever the file holds.
pub const POINT_CAP: usize = 250_000;

/// The most separate shapes one sheet keeps.
pub const SHAPE_CAP: usize = 60_000;

/// The longest side of the picture, in pixels.
const SIDE: f64 = 1000.0;

/// How a shape is drawn. A `width` of 0 is a hairline: one that stays
/// thin however large the drawing is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub stroke: Option<u32>,
    pub fill: Option<u32>,
    /// The stroke's width in the sheet's units.
    pub width: f64,
    pub alpha: f32,
}

impl Style {
    /// A hairline of `color`.
    pub fn stroke(color: u32) -> Self {
        Self { stroke: Some(color), fill: None, width: 0.0, alpha: 1.0 }
    }

    /// A line of `color`, `width` of the sheet's units wide.
    pub fn wide(color: u32, width: f64) -> Self {
        Self { stroke: Some(color), fill: None, width, alpha: 1.0 }
    }

    /// A shape filled with `color`, no outline.
    pub fn fill(color: u32) -> Self {
        Self { stroke: None, fill: Some(color), width: 0.0, alpha: 1.0 }
    }

    pub fn alpha(mut self, alpha: f32) -> Self {
        self.alpha = alpha;
        self
    }
}

enum Item {
    /// Subpaths (`starts` are their first points' indices), all closed
    /// or all open.
    Path {
        pts: Vec<[f64; 2]>,
        starts: Vec<usize>,
        closed: bool,
        style: Style,
    },
    Circle {
        c: [f64; 2],
        r: f64,
        style: Style,
    },
    Text {
        at: [f64; 2],
        h: f64,
        angle: f64,
        text: String,
        color: u32,
    },
}

/// A drawing being collected.
pub struct Sheet {
    /// The paper's colour.
    pub bg: u32,
    /// What each colour means, drawn under the picture: a layer, a tool.
    pub legend: Vec<(String, u32)>,
    /// Shapes left out past the caps.
    pub dropped: usize,
    items: Vec<Item>,
    points: usize,
    lo: [f64; 2],
    hi: [f64; 2],
}

impl Sheet {
    /// An empty sheet of paper coloured `bg`.
    pub fn new(bg: u32) -> Self {
        Self {
            bg,
            legend: Vec::new(),
            dropped: 0,
            items: Vec::new(),
            points: 0,
            lo: [f64::INFINITY; 2],
            hi: [f64::NEG_INFINITY; 2],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// How many shapes are kept.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the caps leave room for more.
    pub fn has_room(&self) -> bool {
        self.points < POINT_CAP && self.items.len() < SHAPE_CAP
    }

    /// The corners of the box around everything kept.
    pub fn bounds(&self) -> Option<([f64; 2], [f64; 2])> {
        (self.lo[0] <= self.hi[0]).then_some((self.lo, self.hi))
    }

    fn grow(&mut self, p: [f64; 2], pad: f64) {
        self.lo = [self.lo[0].min(p[0] - pad), self.lo[1].min(p[1] - pad)];
        self.hi = [self.hi[0].max(p[0] + pad), self.hi[1].max(p[1] + pad)];
    }

    /// Whether `n` more points of finite places may be kept; counts the
    /// shape as dropped when not.
    fn admit(&mut self, pts: &[[f64; 2]], extra: &[f64]) -> bool {
        let finite = pts.iter().all(|p| p[0].is_finite() && p[1].is_finite()) && extra.iter().all(|v| v.is_finite());
        if !finite || self.points + pts.len() > POINT_CAP || self.items.len() >= SHAPE_CAP {
            self.dropped += 1;
            return false;
        }
        true
    }

    /// A segment. Segments of one style that follow each other are one
    /// path, so a toolpath of a hundred thousand moves stays small.
    pub fn line(&mut self, a: [f64; 2], b: [f64; 2], style: Style) {
        if !self.admit(&[a, b], &[style.width]) {
            return;
        }
        let pad = style.width / 2.0;
        self.grow(a, pad);
        self.grow(b, pad);
        if let Some(Item::Path { pts, starts, closed: false, style: s }) = self.items.last_mut()
            && *s == style
            && pts.len() < 20_000
        {
            if pts.last() != Some(&a) {
                starts.push(pts.len());
                pts.push(a);
                self.points += 1;
            }
            pts.push(b);
            self.points += 1;
            return;
        }
        self.points += 2;
        self.items.push(Item::Path { pts: vec![a, b], starts: vec![0], closed: false, style });
    }

    /// A polyline, or a polygon when `closed`.
    pub fn poly(&mut self, pts: &[[f64; 2]], closed: bool, style: Style) {
        if pts.len() < 2 || !self.admit(pts, &[style.width]) {
            return;
        }
        for p in pts {
            self.grow(*p, style.width / 2.0);
        }
        self.points += pts.len();
        self.items.push(Item::Path { pts: pts.to_vec(), starts: vec![0], closed, style });
    }

    /// Closed rings drawn as one shape: where an odd number of them
    /// overlap is filled, so a ring inside another is a hole.
    pub fn rings(&mut self, rings: &[Vec<[f64; 2]>], style: Style) {
        let pts: Vec<[f64; 2]> = rings.iter().filter(|r| r.len() >= 2).flatten().copied().collect();
        if pts.is_empty() || !self.admit(&pts, &[style.width]) {
            return;
        }
        let mut starts = Vec::new();
        let mut at = 0;
        for r in rings.iter().filter(|r| r.len() >= 2) {
            starts.push(at);
            at += r.len();
        }
        for p in &pts {
            self.grow(*p, style.width / 2.0);
        }
        self.points += pts.len();
        self.items.push(Item::Path { pts, starts, closed: true, style });
    }

    pub fn circle(&mut self, c: [f64; 2], r: f64, style: Style) {
        if !self.admit(&[c], &[r, style.width]) {
            return;
        }
        let pad = r.abs() + style.width / 2.0;
        self.grow(c, pad);
        self.points += 1;
        self.items.push(Item::Circle { c, r: r.abs(), style });
    }

    /// An arc of the circle at `c`, counter-clockwise from `from` to `to`
    /// degrees (a whole turn when they are equal).
    pub fn arc(&mut self, c: [f64; 2], r: f64, from: f64, to: f64, style: Style) {
        self.poly(&arc_points(c, r, from, to), false, style);
    }

    /// Text `h` high whose baseline starts at `at`, turned `angle`
    /// degrees counter-clockwise.
    pub fn text(&mut self, at: [f64; 2], h: f64, angle: f64, text: &str, color: u32) {
        if text.trim().is_empty() || !self.admit(&[at], &[h, angle]) {
            return;
        }
        let text: String = text.chars().take(200).collect();
        // The box a line of text covers, roughly: its letters are about
        // 0.6 of its height wide.
        let long = h.abs() * 0.6 * text.chars().count() as f64;
        let (sin, cos) = angle.to_radians().sin_cos();
        self.grow(at, 0.0);
        self.grow([at[0] + long * cos - h.abs() * sin, at[1] + long * sin + h.abs() * cos], 0.0);
        self.grow([at[0] + long * cos, at[1] + long * sin], 0.0);
        self.points += 1 + text.len() / 12;
        self.items.push(Item::Text { at, h: h.abs(), angle, text, color });
    }

    /// The sheet as an SVG, and the size in pixels it is drawn at.
    pub fn svg(&self) -> (String, u32, u32) {
        let (lo, hi) = self.bounds().unwrap_or(([0.0; 2], [1.0; 2]));
        let (w, h) = ((hi[0] - lo[0]).max(1e-300), (hi[1] - lo[1]).max(1e-300));
        let margin = 16.0;
        let scale = ((SIDE - 2.0 * margin) / w).min((SIDE - 2.0 * margin) / h);
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        // A line alone is still a picture: no side is thinner than this.
        let (px, py) = ((w * scale + 2.0 * margin).max(240.0), (h * scale + 2.0 * margin).max(160.0));
        let (ox, oy) = ((px - w * scale) / 2.0, (py - h * scale) / 2.0);
        let x = |v: f64| ox + (v - lo[0]) * scale;
        let y = |v: f64| oy + (hi[1] - v) * scale;
        let legend = self.legend.iter().take(12).collect::<Vec<_>>();
        let rows = legend.len().div_ceil(4);
        let total = py + rows as f64 * 20.0;
        let ink = if luma(self.bg) < 128 { 0xe0_e0e0 } else { 0x21_2121 };
        let mut out = String::with_capacity(1024 + self.points * 14);
        out.push_str(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{px:.0}\" height=\"{total:.0}\" \
             viewBox=\"0 0 {px:.0} {total:.0}\"><rect width=\"100%\" height=\"100%\" fill=\"{}\"/>\
             <g fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\">",
            hex(self.bg)
        ));
        let paint = |out: &mut String, style: &Style| {
            if let Some(c) = style.fill {
                out.push_str(&format!(" fill=\"{}\"", hex(c)));
            }
            if let Some(c) = style.stroke {
                let width = (style.width * scale).max(0.8);
                out.push_str(&format!(" stroke=\"{}\" stroke-width=\"{}\"", hex(c), n1(width)));
            }
            if style.alpha < 1.0 {
                out.push_str(&format!(" opacity=\"{:.2}\"", style.alpha.clamp(0.0, 1.0)));
            }
        };
        for item in &self.items {
            match item {
                Item::Path { pts, starts, closed, style } => {
                    out.push_str("<path d=\"");
                    let mut next = starts.iter().copied().peekable();
                    for (i, p) in pts.iter().enumerate() {
                        let first = next.peek() == Some(&i);
                        if first {
                            next.next();
                            if i > 0 && *closed {
                                out.push('Z');
                            }
                        }
                        out.push(if first { 'M' } else { 'L' });
                        out.push_str(&n1(x(p[0])));
                        out.push(' ');
                        out.push_str(&n1(y(p[1])));
                    }
                    if *closed {
                        out.push('Z');
                    }
                    out.push('"');
                    if starts.len() > 1 && style.fill.is_some() {
                        out.push_str(" fill-rule=\"evenodd\"");
                    }
                    paint(&mut out, style);
                    out.push_str("/>");
                }
                Item::Circle { c, r, style } => {
                    out.push_str(&format!(
                        "<circle cx=\"{}\" cy=\"{}\" r=\"{}\"",
                        n1(x(c[0])),
                        n1(y(c[1])),
                        n1((r * scale).max(0.4))
                    ));
                    paint(&mut out, style);
                    out.push_str("/>");
                }
                Item::Text { at, h, angle, text, color } => {
                    out.push_str(&format!(
                        "<text transform=\"translate({} {}) rotate({})\" font-family=\"sans-serif\" \
                         font-size=\"{}\" fill=\"{}\">{}</text>",
                        n1(x(at[0])),
                        n1(y(at[1])),
                        n1(-angle),
                        n1((h * scale).max(0.5)),
                        hex(*color),
                        escape(text)
                    ));
                }
            }
        }
        out.push_str("</g>");
        for (i, (name, color)) in legend.iter().enumerate() {
            let (lx, ly) = (margin + (i % 4) as f64 * (px - 2.0 * margin) / 4.0, py + (i / 4) as f64 * 20.0);
            let name: String = name.chars().take(26).collect();
            out.push_str(&format!(
                "<rect x=\"{lx:.0}\" y=\"{:.0}\" width=\"10\" height=\"10\" fill=\"{}\"/>\
                 <text x=\"{:.0}\" y=\"{:.0}\" font-family=\"sans-serif\" font-size=\"11\" fill=\"{}\">{}</text>",
                ly - 2.0,
                hex(*color),
                lx + 15.0,
                ly + 7.0,
                hex(ink),
                escape(&name)
            ));
        }
        out.push_str("</svg>");
        (out, px.round() as u32, total.round() as u32)
    }
}

/// The points of an arc of the circle at `c`, counter-clockwise from
/// `from` to `to` degrees — a whole circle when they are a turn apart or
/// equal — close enough together to look round.
pub fn arc_points(c: [f64; 2], r: f64, from: f64, to: f64) -> Vec<[f64; 2]> {
    if ![c[0], c[1], r, from, to].iter().all(|v| v.is_finite()) {
        return Vec::new();
    }
    let mut sweep = (to - from).rem_euclid(360.0);
    if sweep == 0.0 {
        sweep = 360.0;
    }
    let steps = ((sweep / 6.0).ceil() as usize).clamp(2, 60);
    (0..=steps)
        .map(|i| {
            let a = (from + sweep * i as f64 / steps as f64).to_radians();
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

/// The points of the arc from `a` to `b` whose `bulge` is the tangent of
/// a quarter of its angle (DXF's polyline bulge): positive turns
/// counter-clockwise on the way from `a` to `b`. Both ends are included.
pub fn bulge_points(a: [f64; 2], b: [f64; 2], bulge: f64) -> Vec<[f64; 2]> {
    let chord = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    if !bulge.is_finite() || bulge.abs() < 1e-9 || chord < 1e-300 || !chord.is_finite() {
        return vec![a, b];
    }
    let angle = 4.0 * bulge.atan();
    let r = chord / (2.0 * (angle / 2.0).sin().abs());
    // The centre is left of the chord for a left bend shorter than a
    // half turn, right of it past that.
    let d = r * (angle / 2.0).cos() * bulge.signum();
    let (mx, my) = ((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
    let (nx, ny) = (-(b[1] - a[1]) / chord, (b[0] - a[0]) / chord);
    let c = [mx + nx * d, my + ny * d];
    let start = (a[1] - c[1]).atan2(a[0] - c[0]);
    let steps = ((angle.abs().to_degrees() / 6.0).ceil() as usize).clamp(2, 60);
    let mut out: Vec<[f64; 2]> = (0..=steps)
        .map(|i| {
            let t = start + angle * i as f64 / steps as f64;
            [c[0] + r * t.cos(), c[1] + r * t.sin()]
        })
        .collect();
    // The ends are the file's own, to the last digit.
    out[0] = a;
    out[steps] = b;
    out
}

/// A colour as SVG writes it.
pub fn hex(rgb: u32) -> String {
    format!("#{:06x}", rgb & 0xff_ffff)
}

/// How light a colour is, 0 to 255.
pub fn luma(rgb: u32) -> u32 {
    ((rgb >> 16 & 0xff) * 299 + (rgb >> 8 & 0xff) * 587 + (rgb & 0xff) * 114) / 1000
}

/// A number with one decimal, no `.0`.
fn n1(v: f64) -> String {
    let s = format!("{v:.1}");
    match s.strip_suffix(".0") {
        Some(whole) => whole.to_string(),
        None => s,
    }
}

/// Text made safe inside SVG.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // XML allows no other control characters.
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// The sheet as the document's picture; shapes past the caps are said
/// in a note. An empty sheet says so instead.
pub fn show(doc: Doc, sheet: &Sheet) -> Doc {
    if sheet.is_empty() {
        return doc.body(Body::unsupported("the file holds nothing this reader can draw; what it says is above"));
    }
    let (svg, width, height) = sheet.svg();
    let mut doc = doc;
    if sheet.dropped > 0 {
        doc = doc.note(format!(
            "{} left out of the drawing: past its size limit, or with no finite place",
            util::counted(sheet.dropped, "shape is", "shapes are")
        ));
    }
    doc.body(Body::Image { src: util::data_url("image/svg+xml", svg.as_bytes()), width, height, frames: 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines that follow each other are one path; y is up; a hairline
    /// stays thin and a real width scales with the drawing.
    #[test]
    fn a_sheet_is_one_fitted_svg() {
        let mut s = Sheet::new(0xffffff);
        let ink = Style::stroke(0x112233);
        s.line([0.0, 0.0], [100.0, 0.0], ink);
        s.line([100.0, 0.0], [100.0, 50.0], ink);
        s.line([0.0, 50.0], [0.0, 0.0], ink);
        s.poly(&[[10.0, 10.0], [20.0, 10.0], [20.0, 20.0]], true, Style::fill(0xff0000).alpha(0.5));
        s.circle([50.0, 25.0], 5.0, Style::wide(0x00ff00, 2.0));
        s.text([10.0, 0.0], 5.0, 90.0, "a<b", 0);
        s.legend.push(("top & bottom".into(), 0xff0000));
        let (svg, w, h) = s.svg();
        assert_eq!((s.len(), s.bounds()), (4, Some(([0.0, 0.0], [100.0, 50.0]))));
        assert_eq!((w, h), (1000, 516 + 20));
        // One path of two subpaths: the third line does not start where
        // the second ended.
        assert_eq!(svg.matches("<path").count(), 2, "{svg}");
        assert!(svg.contains("M16 500L984 500L984 16M16 16L16 500\" stroke=\"#112233\" stroke-width=\"0.8\""), "{svg}");
        assert!(svg.contains("Z\" fill=\"#ff0000\" opacity=\"0.50\""), "{svg}");
        assert!(svg.contains("stroke-width=\"19.4\""), "{svg}");
        assert!(svg.contains("rotate(-90)") && svg.contains("a&lt;b") && svg.contains("top &amp; bottom"), "{svg}");
    }

    /// Shapes with no finite place, and those past the cap, are counted
    /// and left out; an empty sheet is no picture.
    #[test]
    fn a_sheet_is_bounded() {
        let mut s = Sheet::new(0);
        s.line([f64::NAN, 0.0], [1.0, 1.0], Style::stroke(0));
        s.circle([0.0, 0.0], f64::INFINITY, Style::stroke(0));
        assert!(s.is_empty() && s.dropped == 2);
        assert!(matches!(show(Doc::default(), &s).body, Body::Unsupported { .. }));
        for i in 0..POINT_CAP {
            s.line([i as f64, 0.0], [i as f64, 1.0], Style::stroke(0));
        }
        assert!(!s.has_room());
        let doc = show(Doc::default(), &s);
        assert!(doc.notes[0].contains("left out"), "{:?}", doc.notes);
        let Body::Image { src, .. } = doc.body else { panic!() };
        assert!(src.len() < 8 << 20, "{} bytes", src.len());
    }

    #[test]
    fn arcs_are_round_and_end_where_they_should() {
        let quarter = arc_points([0.0, 0.0], 1.0, 0.0, 90.0);
        let (first, last) = (quarter[0], quarter[quarter.len() - 1]);
        assert!((first[0] - 1.0).abs() < 1e-9 && last[0].abs() < 1e-9 && (last[1] - 1.0).abs() < 1e-9);
        assert_eq!(arc_points([0.0, 0.0], 1.0, 10.0, 10.0).len(), 61);
        // A bulge of 1 is a half circle, counter-clockwise: from (0,0) to
        // (2,0) it dips to (1,-1).
        let half = bulge_points([0.0, 0.0], [2.0, 0.0], 1.0);
        let mid = half[half.len() / 2];
        assert!((mid[0] - 1.0).abs() < 1e-9 && (mid[1] + 1.0).abs() < 1e-9, "{mid:?}");
        assert_eq!((half[0], half[half.len() - 1]), ([0.0, 0.0], [2.0, 0.0]));
        assert_eq!(bulge_points([0.0, 0.0], [2.0, 0.0], 0.0).len(), 2);
    }
}
