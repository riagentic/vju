//! 2D drawings and exchange files: a DXF's entities drawn on a sheet
//! (blocks, arrays, hatches and dimensions expanded, layers in their
//! colours); a DWG's own preview picture and header; what a STEP, IFC or
//! IGES file says of itself.

use crate::cad;
use crate::draw2d::{self, Sheet, Style, arc_points, bulge_points};
use crate::schema::{Body, Doc, Node};
use crate::util;
use std::collections::{BTreeMap, HashMap};

/// The formats this module reads.
pub const IDS: &[&str] = &["dxf", "dwg", "step", "ifc", "iges", "hpgl"];

/// Read one of [`IDS`].
pub fn read_as(id: &str, doc: Doc, bytes: &[u8], _path: &std::path::Path) -> Doc {
    match id {
        "dxf" => dxf(doc, bytes),
        "dwg" => dwg(doc, bytes),
        "iges" => iges(doc, bytes),
        "hpgl" => hpgl(doc, bytes),
        _ => step(doc, bytes, id == "ifc"),
    }
}

// ---- DXF ----

/// One DXF group: its code and value.
type Pair = (i32, String);

/// The sentinel a binary DXF starts with.
pub(crate) const BINARY_DXF: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\0";

/// The most shapes one drawing expands to: block arrays multiply.
const EXPAND_CAP: usize = 150_000;

/// A text DXF's groups: a code line, then a value line.
fn text_pairs(text: &str) -> Vec<Pair> {
    let mut out = Vec::new();
    let mut lines = text.lines();
    while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
        if let Ok(code) = code.trim().parse::<i32>() {
            out.push((code, value.trim().to_string()));
        }
    }
    out
}

/// A binary DXF's groups, each value in the type its code's range says.
/// Codes are two bytes — one in the first binary DXFs, told by the
/// `SECTION` that must follow the first.
fn binary_pairs(b: &[u8]) -> Vec<Pair> {
    let mut out = Vec::new();
    let mut at = BINARY_DXF.len();
    let short = b.get(at + 1) == Some(&b'S');
    loop {
        let code = if short {
            match b.get(at) {
                Some(255) => {
                    at += 3;
                    cad::i16le(b, at - 2).map(i32::from)
                }
                Some(c) => {
                    at += 1;
                    Some(i32::from(*c))
                }
                None => None,
            }
        } else {
            at += 2;
            cad::i16le(b, at - 2).map(i32::from)
        };
        let Some(code) = code else { break };
        let value = match code {
            10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => cad::f64le(b, at).map(|v| (v.to_string(), 8)),
            60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => {
                cad::i16le(b, at).map(|v| (v.to_string(), 2))
            }
            90..=99 | 420..=429 | 440..=459 | 1071 => cad::i32le(b, at).map(|v| (v.to_string(), 4)),
            160..=169 => cad::i64le(b, at).map(|v| (v.to_string(), 8)),
            290..=299 => b.get(at).map(|v| (v.to_string(), 1)),
            // A chunk of bytes: its length, then the bytes.
            310..=319 | 1004 => b.get(at).map(|n| (String::new(), 1 + usize::from(*n))),
            _ => {
                let rest = b.get(at..).unwrap_or_default();
                rest.iter().position(|c| *c == 0).map(|end| (util::decode(&rest[..end]).0, end + 1))
            }
        };
        let Some((value, len)) = value else { break };
        at += len;
        out.push((code, value));
    }
    out
}

fn num(e: &[Pair], code: i32) -> Option<f64> {
    e.iter().find(|p| p.0 == code)?.1.parse().ok()
}

fn word(e: &[Pair], code: i32) -> Option<&str> {
    e.iter().find(|p| p.0 == code).map(|p| p.1.as_str())
}

fn point(e: &[Pair], x: i32) -> Option<[f64; 2]> {
    Some([num(e, x)?, num(e, x + 10)?])
}

/// The groups split into entities: each starts at a code 0.
fn entities(pairs: &[Pair]) -> Vec<&[Pair]> {
    let starts: Vec<usize> = pairs.iter().enumerate().filter(|(_, p)| p.0 == 0).map(|(i, _)| i).collect();
    starts.iter().enumerate().map(|(k, s)| &pairs[*s..starts.get(k + 1).copied().unwrap_or(pairs.len())]).collect()
}

/// A 2D affine transform: where a block's own coordinates land.
#[derive(Clone, Copy)]
struct Xf([f64; 6]);

impl Xf {
    const ID: Xf = Xf([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// A block inserted at `at`, scaled, turned `rot` radians, its own
    /// base point at `base`.
    fn insert(at: [f64; 2], sx: f64, sy: f64, rot: f64, base: [f64; 2]) -> Xf {
        let (sin, cos) = rot.sin_cos();
        let (a, b, c, d) = (cos * sx, sin * sx, -sin * sy, cos * sy);
        Xf([a, b, c, d, at[0] - (a * base[0] + c * base[1]), at[1] - (b * base[0] + d * base[1])])
    }

    /// `self` after `child`: a point goes through `child` first.
    fn then(self, child: Xf) -> Xf {
        let (m, n) = (self.0, child.0);
        Xf([
            m[0] * n[0] + m[2] * n[1],
            m[1] * n[0] + m[3] * n[1],
            m[0] * n[2] + m[2] * n[3],
            m[1] * n[2] + m[3] * n[3],
            m[0] * n[4] + m[2] * n[5] + m[4],
            m[1] * n[4] + m[3] * n[5] + m[5],
        ])
    }

    fn at(&self, p: [f64; 2]) -> [f64; 2] {
        let m = self.0;
        [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]
    }

    /// How much a length grows.
    fn scale(&self) -> f64 {
        (self.0[0] * self.0[3] - self.0[1] * self.0[2]).abs().sqrt()
    }

    /// How far the x axis is turned, in degrees.
    fn angle(&self) -> f64 {
        self.0[1].atan2(self.0[0]).to_degrees()
    }
}

/// An AutoCAD colour index as a colour.
fn aci(i: i32) -> u32 {
    match i {
        1 => 0xff0000,
        2 => 0xffff00,
        3 => 0x00ff00,
        4 => 0x00ffff,
        5 => 0x0000ff,
        6 => 0xff00ff,
        8 => 0x808080,
        9 => 0xc0c0c0,
        // 10 to 249: twenty-four hues, each in five shades, full and pale.
        10..=249 => {
            let hue = ((i - 10) / 10) as f32 * 15.0;
            let value = [1.0, 0.8, 0.6, 0.5, 0.3][(i % 10 / 2) as usize];
            let low = if i % 2 == 0 { 0.0 } else { 0.5 } * value;
            let ch = |n: f32| {
                let k = (n + hue / 60.0).rem_euclid(6.0);
                value - (value - low) * k.min(4.0 - k).clamp(0.0, 1.0)
            };
            cad::rgb_f(ch(5.0), ch(3.0), ch(1.0))
        }
        250..=255 => 0x333333 + 0x282828 * (i - 250) as u32,
        // 7 is white on a black screen, black on paper.
        _ => 0,
    }
}

/// A colour that shows on white paper: a light one is darkened.
fn on_paper(c: u32) -> u32 {
    if draw2d::luma(c) > 170 { crate::render3d::mix(c, 0, 0.4) } else { c }
}

fn unit_name(code: &str) -> &'static str {
    const UNITS: [&str; 21] = [
        "", "in", "ft", "mi", "mm", "cm", "m", "km", "µin", "mil", "yd", "Å", "nm", "µm", "dm", "dam", "hm", "Gm",
        "AU", "ly", "pc",
    ];
    code.trim().parse::<usize>().ok().and_then(|i| UNITS.get(i)).copied().unwrap_or("")
}

/// MTEXT's inline formatting removed, and `\U+XXXX` read.
fn plain_text(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('P') => out.push('\n'),
                Some('~') => out.push(' '),
                Some('U') if chars.peek() == Some(&'+') => {
                    chars.next();
                    let hex: String = chars.by_ref().take(4).collect();
                    out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
                }
                // A setting that runs to its `;`: font, height, colour…
                Some('f' | 'F' | 'H' | 'h' | 'C' | 'c' | 'T' | 'Q' | 'W' | 'A' | 'p') => {
                    for c in chars.by_ref() {
                        if c == ';' {
                            break;
                        }
                    }
                }
                Some('\\') => out.push('\\'),
                Some('{') => out.push('{'),
                Some('}') => out.push('}'),
                _ => {}
            },
            '{' | '}' => {}
            '%' if chars.peek() == Some(&'%') => {
                chars.next();
                match chars.next().map(|c| c.to_ascii_lowercase()) {
                    Some('d') => out.push('°'),
                    Some('p') => out.push('±'),
                    Some('c') => out.push('⌀'),
                    _ => {}
                }
            }
            _ => out.push(c),
        }
    }
    out.trim().to_string()
}

/// Points along a spline of `degree` over `ctrl` (with `weights`, when
/// it is rational) and `knots`; the control polygon when the knots do
/// not fit.
fn spline(degree: usize, knots: &[f64], ctrl: &[[f64; 2]], weights: &[f64]) -> Vec<[f64; 2]> {
    let n = ctrl.len();
    if degree == 0 || n <= degree || knots.len() != n + degree + 1 || knots.windows(2).any(|k| k[1] < k[0]) {
        return ctrl.to_vec();
    }
    let w = |i: usize| weights.get(i).copied().filter(|w| *w > 0.0 && weights.len() == n).unwrap_or(1.0);
    let (from, to) = (knots[degree], knots[n]);
    let steps = (n * 8).clamp(16, 600);
    let mut out = Vec::with_capacity(steps + 1);
    for step in 0..=steps {
        let t = from + (to - from) * step as f64 / steps as f64;
        // The span whose basis functions are not zero at `t`.
        let k = (degree..n).rev().find(|k| knots[*k] <= t).unwrap_or(degree);
        let mut d: Vec<[f64; 3]> = (0..=degree)
            .map(|j| {
                [
                    ctrl[j + k - degree][0] * w(j + k - degree),
                    ctrl[j + k - degree][1] * w(j + k - degree),
                    w(j + k - degree),
                ]
            })
            .collect();
        for r in 1..=degree {
            for j in (r..=degree).rev() {
                let (lo, hi) = (knots[j + k - degree], knots[j + 1 + k - r]);
                let a = if hi > lo { (t - lo) / (hi - lo) } else { 0.0 };
                d[j] = [0, 1, 2].map(|i| (1.0 - a) * d[j - 1][i] + a * d[j][i]);
            }
        }
        out.push([d[degree][0] / d[degree][2], d[degree][1] / d[degree][2]]);
    }
    out
}

/// A shape ready for the sheet, in the drawing's own units.
struct Shape {
    pts: Vec<[f64; 2]>,
    closed: bool,
    style: Style,
    /// Text at `pts[0]`: its words, height and angle.
    text: Option<(String, f64, f64)>,
}

struct Layer {
    color: u32,
    hidden: bool,
}

/// A drawing being expanded.
struct Drawing<'a> {
    blocks: HashMap<String, ([f64; 2], Vec<&'a [Pair]>)>,
    layers: HashMap<String, Layer>,
    shapes: Vec<Shape>,
    /// Entities drawn, by kind and by layer; and not drawn, by kind.
    kinds: BTreeMap<String, usize>,
    on_layer: BTreeMap<String, usize>,
    skipped: BTreeMap<String, usize>,
    hidden: usize,
    paper: usize,
    over: usize,
}

impl<'a> Drawing<'a> {
    /// The entity's colour: its own, its layer's, or the colour of the
    /// insert that placed its block.
    fn color(&self, e: &[Pair], by_block: u32) -> u32 {
        if let Some(rgb) = num(e, 420) {
            return on_paper(rgb as u32 & 0xff_ffff);
        }
        match num(e, 62).map_or(256, |c| c as i32) {
            0 => by_block,
            256 => self.layers.get(word(e, 8).unwrap_or("0")).map_or(0, |l| l.color),
            c => on_paper(aci(c.abs())),
        }
    }

    fn push(&mut self, pts: Vec<[f64; 2]>, closed: bool, style: Style, xf: Xf) {
        if !pts.is_empty() {
            self.shapes.push(Shape { pts: pts.iter().map(|p| xf.at(*p)).collect(), closed, style, text: None });
        }
    }

    /// Draw `ents` through `xf`; an INSERT draws its block through its
    /// own transform after it, a few levels deep.
    fn draw(&mut self, ents: &[&'a [Pair]], xf: Xf, depth: usize, by_block: u32) {
        let mut i = 0;
        while i < ents.len() {
            let e = ents[i];
            i += 1;
            let kind = e[0].1.as_str();
            if matches!(kind, "SEQEND" | "ATTDEF" | "VERTEX" | "VIEWPORT") {
                continue;
            }
            if num(e, 67) == Some(1.0) {
                self.paper += 1;
                continue;
            }
            let layer = word(e, 8).unwrap_or("0");
            if depth == 0 && self.layers.get(layer).is_some_and(|l| l.hidden) || num(e, 60) == Some(1.0) {
                self.hidden += 1;
                continue;
            }
            if self.shapes.len() >= EXPAND_CAP {
                self.over += 1;
                continue;
            }
            let color = self.color(e, by_block);
            let ink = Style::stroke(color);
            // An entity drawn in a plane seen from below is mirrored.
            let xf = if num(e, 230).is_some_and(|z| z < 0.0) && !matches!(kind, "LINE" | "POINT" | "SPLINE" | "ELLIPSE")
            {
                xf.then(Xf([-1.0, 0.0, 0.0, 1.0, 0.0, 0.0]))
            } else {
                xf
            };
            match kind {
                "LINE" => {
                    if let (Some(a), Some(b)) = (point(e, 10), point(e, 11)) {
                        self.push(vec![a, b], false, ink, xf);
                    }
                }
                "CIRCLE" | "ARC" => {
                    if let (Some(c), Some(r)) = (point(e, 10), num(e, 40)) {
                        let (from, to) = if kind == "ARC" {
                            (num(e, 50).unwrap_or(0.0), num(e, 51).unwrap_or(360.0))
                        } else {
                            (0.0, 360.0)
                        };
                        self.push(arc_points(c, r.abs(), from, to), false, ink, xf);
                    }
                }
                "ELLIPSE" => {
                    if let (Some(c), Some(major)) = (point(e, 10), point(e, 11)) {
                        let ratio = num(e, 40).unwrap_or(1.0);
                        let (from, mut to) = (num(e, 41).unwrap_or(0.0), num(e, 42).unwrap_or(std::f64::consts::TAU));
                        if to <= from {
                            to += std::f64::consts::TAU;
                        }
                        let steps = (((to - from) / 0.09).ceil() as usize).clamp(4, 72);
                        let pts = (0..=steps)
                            .map(|k| {
                                let (sin, cos) = (from + (to - from) * k as f64 / steps as f64).sin_cos();
                                [
                                    c[0] + major[0] * cos - major[1] * ratio * sin,
                                    c[1] + major[1] * cos + major[0] * ratio * sin,
                                ]
                            })
                            .collect();
                        self.push(pts, false, ink, xf);
                    }
                }
                "LWPOLYLINE" | "POLYLINE" => {
                    // Vertices with their bulges: in the entity itself,
                    // or in the VERTEX entities that follow it.
                    let mut v: Vec<([f64; 2], f64)> = Vec::new();
                    let flags = num(e, 70).unwrap_or(0.0) as i64;
                    if kind == "LWPOLYLINE" {
                        for (code, value) in e {
                            let value = value.parse().unwrap_or(0.0);
                            match (code, v.last_mut()) {
                                (10, _) => v.push(([value, 0.0], 0.0)),
                                (20, Some(last)) => last.0[1] = value,
                                (42, Some(last)) => last.1 = value,
                                _ => {}
                            }
                        }
                    } else {
                        while let Some(vertex) = ents.get(i).filter(|n| n[0].1 == "VERTEX") {
                            i += 1;
                            // A spline's frame points and a mesh's faces
                            // are no vertices of the line.
                            let kind = num(vertex, 70).unwrap_or(0.0) as i64;
                            if let Some(p) =
                                point(vertex, 10).filter(|_| kind & 16 == 0 && !(kind & 128 != 0 && kind & 64 == 0))
                            {
                                v.push((p, num(vertex, 42).unwrap_or(0.0)));
                            }
                        }
                    }
                    if flags & 64 != 0 && kind == "POLYLINE" {
                        *self.skipped.entry("POLYLINE mesh".into()).or_insert(0) += 1;
                        continue;
                    }
                    let closed = flags & 1 == 1;
                    let mut pts: Vec<[f64; 2]> = Vec::new();
                    for (k, (p, bulge)) in v.iter().enumerate() {
                        match v.get(k + 1).or(v.first().filter(|_| closed)) {
                            Some(next) if *bulge != 0.0 => {
                                let arc = bulge_points(*p, next.0, *bulge);
                                pts.extend(&arc[..arc.len() - 1]);
                            }
                            _ => pts.push(*p),
                        }
                    }
                    if pts.len() >= 2 {
                        self.push(pts, closed, ink, xf);
                    }
                }
                "SPLINE" => {
                    let all = |code: i32| e.iter().filter(move |p| p.0 == code).filter_map(|p| p.1.parse::<f64>().ok());
                    let pair = |x: i32| all(x).zip(all(x + 10)).map(|(x, y)| [x, y]).collect::<Vec<_>>();
                    let (ctrl, fit) = (pair(10), pair(11));
                    let knots: Vec<f64> = all(40).collect();
                    let weights: Vec<f64> = all(41).collect();
                    let degree = num(e, 71).unwrap_or(3.0) as usize;
                    let pts = if ctrl.len() > degree && knots.len() == ctrl.len() + degree + 1 {
                        spline(degree, &knots, &ctrl, &weights)
                    } else if fit.len() >= 2 {
                        fit
                    } else {
                        ctrl
                    };
                    self.push(pts, false, ink, xf);
                }
                "SOLID" | "TRACE" | "3DFACE" => {
                    let c: Vec<[f64; 2]> = [10, 11, 12, 13].iter().filter_map(|x| point(e, *x)).collect();
                    // A solid's corners zigzag: 1, 2, 4, 3.
                    let order: &[usize] = if kind == "3DFACE" { &[0, 1, 2, 3] } else { &[0, 1, 3, 2] };
                    let mut pts: Vec<[f64; 2]> = order.iter().filter_map(|k| c.get(*k).copied()).collect();
                    pts.dedup();
                    let style = if kind == "3DFACE" { ink } else { Style::fill(color).alpha(0.55) };
                    if pts.len() >= 3 {
                        self.push(pts, true, style, xf);
                    }
                }
                "POINT" => {
                    if let Some(p) = point(e, 10) {
                        self.push(vec![p], false, ink, xf);
                    }
                }
                "LEADER" => {
                    let all = |code: i32| e.iter().filter(move |p| p.0 == code).filter_map(|p| p.1.parse::<f64>().ok());
                    self.push(all(10).zip(all(20)).map(|(x, y)| [x, y]).collect(), false, ink, xf);
                }
                "TEXT" | "MTEXT" | "ATTRIB" => {
                    let raw: String = e
                        .iter()
                        .filter(|p| p.0 == 3)
                        .chain(e.iter().filter(|p| p.0 == 1))
                        .map(|p| p.1.as_str())
                        .collect();
                    let (text, h) = (plain_text(&raw), num(e, 40).unwrap_or(1.0).abs());
                    // A justified TEXT stands on its second point.
                    let justified =
                        kind != "MTEXT" && (num(e, 72).unwrap_or(0.0) != 0.0 || num(e, 73).unwrap_or(0.0) != 0.0);
                    let at = point(e, 11).filter(|_| justified).or(point(e, 10));
                    let mut angle = num(e, 50).unwrap_or(0.0);
                    if let (Some(d), "MTEXT") = (point(e, 11), kind) {
                        angle = d[1].atan2(d[0]).to_degrees();
                    }
                    if let Some(at) = at.filter(|_| !text.is_empty()) {
                        let (sin, cos) = angle.to_radians().sin_cos();
                        // MTEXT hangs from its top; each line under the last.
                        let top = if kind == "MTEXT" { 1.0 } else { 0.0 };
                        for (row, line) in text.lines().take(40).enumerate() {
                            let down = h * (top + row as f64 * 1.6);
                            let p = xf.at([at[0] + sin * down, at[1] - cos * down]);
                            self.shapes.push(Shape {
                                pts: vec![p],
                                closed: false,
                                style: ink,
                                text: Some((line.to_string(), h * xf.scale(), angle + xf.angle())),
                            });
                        }
                    }
                }
                "HATCH" => {
                    let solid = num(e, 70) == Some(1.0);
                    let rings = hatch_rings(e);
                    if !rings.is_empty() {
                        let pts: Vec<Vec<[f64; 2]>> =
                            rings.iter().map(|r| r.iter().map(|p| xf.at(*p)).collect()).collect();
                        // Kept as one shape of several rings: `closed` with
                        // breaks marked by a NaN point.
                        let mut joined = Vec::new();
                        for r in pts {
                            joined.extend(r);
                            joined.push([f64::NAN, f64::NAN]);
                        }
                        let style = if solid { Style::fill(color).alpha(0.35) } else { ink };
                        self.shapes.push(Shape { pts: joined, closed: true, style, text: None });
                    }
                }
                "INSERT" | "DIMENSION" => {
                    let name = word(e, 2).unwrap_or("").to_ascii_uppercase();
                    let Some((base, block)) = self.blocks.get(&name).filter(|_| depth < 8).cloned() else {
                        *self.skipped.entry(format!("{kind} of a missing block")).or_insert(0) += 1;
                        continue;
                    };
                    if kind == "DIMENSION" {
                        // A dimension's picture is a block in the
                        // drawing's own coordinates.
                        self.draw(&block, xf, depth + 1, color);
                    } else {
                        let at = point(e, 10).unwrap_or([0.0; 2]);
                        let (sx, sy) = (num(e, 41).unwrap_or(1.0), num(e, 42).unwrap_or(1.0));
                        let rot = num(e, 50).unwrap_or(0.0).to_radians();
                        let (cols, rows) =
                            (num(e, 70).unwrap_or(1.0).max(1.0) as usize, num(e, 71).unwrap_or(1.0).max(1.0) as usize);
                        let (dx, dy) = (num(e, 44).unwrap_or(0.0), num(e, 45).unwrap_or(0.0));
                        let (sin, cos) = rot.sin_cos();
                        'array: for row in 0..rows.min(10_000) {
                            for col in 0..cols.min(10_000) {
                                if self.shapes.len() >= EXPAND_CAP {
                                    self.over += 1;
                                    break 'array;
                                }
                                let (ox, oy) = (col as f64 * dx, row as f64 * dy);
                                let place = [at[0] + ox * cos - oy * sin, at[1] + ox * sin + oy * cos];
                                self.draw(&block, xf.then(Xf::insert(place, sx, sy, rot, base)), depth + 1, color);
                            }
                        }
                    }
                }
                other => {
                    *self.skipped.entry(other.to_string()).or_insert(0) += 1;
                    continue;
                }
            }
            if depth == 0 {
                *self.kinds.entry(kind.to_string()).or_insert(0) += 1;
                *self.on_layer.entry(layer.to_string()).or_insert(0) += 1;
            }
        }
    }
}

/// A hatch's boundary loops: polylines with bulges, or chains of line,
/// arc, ellipse and spline edges, read in the file's own order.
fn hatch_rings(e: &[Pair]) -> Vec<Vec<[f64; 2]>> {
    let Some(start) = e.iter().position(|p| p.0 == 91) else { return Vec::new() };
    let mut at = start + 1;
    // The value of the next group when it has this code.
    let mut take = |code: i32| -> Option<f64> {
        let p = e.get(at).filter(|p| p.0 == code)?;
        at += 1;
        p.1.parse().ok()
    };
    let mut rings = Vec::new();
    while let Some(flags) = take(92) {
        let mut ring: Vec<[f64; 2]> = Vec::new();
        if flags as i64 & 2 != 0 {
            let bulges = take(72) == Some(1.0);
            let closed = take(73) == Some(1.0);
            let n = take(93).unwrap_or(0.0) as usize;
            let mut v = Vec::new();
            for _ in 0..n.min(e.len()) {
                let (Some(x), Some(y)) = (take(10), take(20)) else { break };
                v.push(([x, y], if bulges { take(42).unwrap_or(0.0) } else { 0.0 }));
            }
            for (k, (p, bulge)) in v.iter().enumerate() {
                match v.get(k + 1).or(v.first().filter(|_| closed)) {
                    Some(next) if *bulge != 0.0 => {
                        let arc = bulge_points(*p, next.0, *bulge);
                        ring.extend(&arc[..arc.len() - 1]);
                    }
                    _ => ring.push(*p),
                }
            }
        } else {
            let n = take(93).unwrap_or(0.0) as usize;
            for _ in 0..n.min(e.len()) {
                let Some(kind) = take(72) else { break };
                match kind as i64 {
                    1 => {
                        let (Some(x1), Some(y1), Some(x2), Some(y2)) = (take(10), take(20), take(11), take(21)) else {
                            break;
                        };
                        ring.extend([[x1, y1], [x2, y2]]);
                    }
                    2 => {
                        let (Some(x), Some(y), Some(r), Some(a), Some(b)) =
                            (take(10), take(20), take(40), take(50), take(51))
                        else {
                            break;
                        };
                        // Clockwise arcs give their angles mirrored.
                        if take(73) == Some(0.0) {
                            ring.extend(arc_points([x, y], r, -b, -a).into_iter().rev());
                        } else {
                            ring.extend(arc_points([x, y], r, a, b));
                        }
                    }
                    3 => {
                        let (Some(x), Some(y), Some(mx), Some(my), Some(ratio), Some(a), Some(b)) =
                            (take(10), take(20), take(11), take(21), take(40), take(50), take(51))
                        else {
                            break;
                        };
                        let ccw = take(73) != Some(0.0);
                        let (a, b) = if ccw {
                            (a, if b <= a { b + 360.0 } else { b })
                        } else {
                            (-a, if b >= a { -b } else { -b - 360.0 })
                        };
                        ring.extend((0..=36).map(|k| {
                            let (sin, cos) = (a + (b - a) * f64::from(k) / 36.0).to_radians().sin_cos();
                            [x + mx * cos - my * ratio * sin, y + my * cos + mx * ratio * sin]
                        }));
                    }
                    4 => {
                        let degree = take(94).unwrap_or(3.0) as usize;
                        let rational = take(73) == Some(1.0);
                        take(74);
                        let (nk, nc) = (take(95).unwrap_or(0.0) as usize, take(96).unwrap_or(0.0) as usize);
                        let knots: Vec<f64> = (0..nk.min(e.len())).map_while(|_| take(40)).collect();
                        let (mut ctrl, mut weights) = (Vec::new(), Vec::new());
                        for _ in 0..nc.min(e.len()) {
                            let (Some(x), Some(y)) = (take(10), take(20)) else { break };
                            ctrl.push([x, y]);
                            if rational {
                                weights.push(take(42).unwrap_or(1.0));
                            }
                        }
                        let fits = take(97).unwrap_or(0.0) as usize;
                        for _ in 0..fits.min(e.len()) {
                            take(11);
                            take(21);
                        }
                        for code in [12, 22, 13, 23] {
                            take(code);
                        }
                        ring.extend(spline(degree, &knots, &ctrl, &weights));
                    }
                    _ => break,
                }
            }
        }
        // The objects the loop was made from: a count, then handles.
        let sources = take(97).unwrap_or(0.0) as usize;
        for _ in 0..sources.min(e.len()) {
            take(330);
        }
        if ring.len() >= 3 {
            rings.push(ring);
        }
    }
    rings
}

/// A DXF, text or binary, as one drawing of its model space.
fn dxf(doc: Doc, bytes: &[u8]) -> Doc {
    let binary = bytes.starts_with(BINARY_DXF);
    let pairs = if binary { binary_pairs(bytes) } else { text_pairs(&util::decode(bytes).0) };
    let all = entities(&pairs);
    let mut d = Drawing {
        blocks: HashMap::new(),
        layers: HashMap::new(),
        shapes: Vec::new(),
        kinds: BTreeMap::new(),
        on_layer: BTreeMap::new(),
        skipped: BTreeMap::new(),
        hidden: 0,
        paper: 0,
        over: 0,
    };
    // The header's variables: a name (code 9), then its value.
    let var = |name: &str| {
        pairs.iter().position(|p| p.0 == 9 && p.1 == name).and_then(|i| pairs.get(i + 1)).map(|p| p.1.as_str())
    };
    let mut section = "";
    let mut model: Vec<&[Pair]> = Vec::new();
    // The block being read: its name, base point and entities.
    type Block<'a> = (String, [f64; 2], Vec<&'a [Pair]>);
    let mut block: Option<Block> = None;
    for (k, e) in all.iter().enumerate() {
        match (e[0].1.as_str(), section) {
            ("SECTION", _) => section = word(e, 2).unwrap_or(""),
            ("ENDSEC", _) => section = "",
            ("LAYER", "TABLES") => {
                let color = num(e, 62).unwrap_or(7.0) as i32;
                let rgb = num(e, 420).map_or_else(|| aci(color.abs()), |c| c as u32 & 0xff_ffff);
                let hidden = color < 0 || num(e, 70).unwrap_or(0.0) as i64 & 1 == 1;
                d.layers.insert(word(e, 2).unwrap_or("").to_string(), Layer { color: on_paper(rgb), hidden });
            }
            ("BLOCK", "BLOCKS") => {
                block =
                    Some((word(e, 2).unwrap_or("").to_ascii_uppercase(), point(e, 10).unwrap_or([0.0; 2]), Vec::new()))
            }
            ("ENDBLK", "BLOCKS") => {
                if let Some((name, base, ents)) = block.take() {
                    d.blocks.insert(name, (base, ents));
                }
            }
            (_, "BLOCKS") => {
                if let Some(b) = block.as_mut() {
                    b.2.push(all[k]);
                }
            }
            (_, "ENTITIES") => model.push(all[k]),
            _ => {}
        }
    }
    let named_blocks = d.blocks.keys().filter(|n| !n.starts_with('*')).count();
    d.draw(&model, Xf::ID, 0, 0);
    let version = match var("$ACADVER") {
        Some(v) => format!("DXF {}", dwg_version(v).map_or(v.to_string(), |n| format!("{n} ({v})"))),
        None => "DXF".to_string(),
    };
    let unit = var("$INSUNITS").map_or("", unit_name);
    let drawn: usize = d.kinds.values().sum();
    let mut doc = doc.meta("version", &version).meta("encoding", if binary { "binary" } else { "text" });
    if let Some(page) = var("$DWGCODEPAGE") {
        doc = doc.meta("code page", page);
    }
    let list = |m: &BTreeMap<String, usize>| {
        let mut v: Vec<(&String, &usize)> = m.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        let shown = v.iter().take(16).map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", ");
        if v.len() > 16 { format!("{shown}, … ({} in all)", v.len()) } else { shown }
    };
    doc = doc.meta("entities", format!("{drawn} ({})", list(&d.kinds)));
    if !d.on_layer.is_empty() {
        doc = doc.meta("layers", format!("{} ({})", d.layers.len().max(d.on_layer.len()), list(&d.on_layer)));
    }
    if named_blocks > 0 {
        doc = doc.meta("blocks", named_blocks.to_string());
    }
    if !unit.is_empty() {
        doc = doc.meta("units", unit);
    }
    for (n, what) in [
        (d.hidden, "on layers that are off or frozen, or invisible: not drawn"),
        (d.paper, "in paper space (the layouts): the model space is drawn"),
        (d.over, "past the drawing's size limit: not drawn"),
    ] {
        if n > 0 {
            doc = doc.note(format!("{} {what}", util::counted(n, "entity is", "entities are")));
        }
    }
    if !d.skipped.is_empty() {
        let n: usize = d.skipped.values().sum();
        doc = doc.note(format!(
            "{} of kinds this reader does not draw: {}",
            util::counted(n, "entity is", "entities are"),
            list(&d.skipped)
        ));
    }
    if d.shapes.is_empty() {
        return doc.summary(format!("{version} · nothing to draw")).body(Body::unsupported(
            "this DXF holds no 2D entities in its model space to draw; what it says is above",
        ));
    }
    // A stray entity far from all the others would shrink the drawing
    // to a dot: what lies twenty times the middle 80 %'s width away is
    // left out.
    let centre = |s: &Shape, axis: usize| s.pts.iter().find(|p| p[0].is_finite()).map_or(f64::NAN, |p| p[axis]);
    let mut keep = [(f64::NEG_INFINITY, f64::INFINITY); 2];
    if d.shapes.len() >= 10 {
        for (axis, k) in keep.iter_mut().enumerate() {
            let mut v: Vec<f64> = d.shapes.iter().map(|s| centre(s, axis)).filter(|v| v.is_finite()).collect();
            v.sort_by(f64::total_cmp);
            if let (Some(lo), Some(hi)) = (v.get(v.len() / 10), v.get(v.len() - 1 - v.len() / 10))
                && hi > lo
            {
                *k = (lo - 20.0 * (hi - lo), hi + 20.0 * (hi - lo));
            }
        }
    }
    let mut sheet = Sheet::new(0xffffff);
    let mut strays = 0usize;
    for s in &d.shapes {
        if (0..2).any(|axis| !(keep[axis].0..=keep[axis].1).contains(&centre(s, axis))) {
            strays += 1;
            continue;
        }
        match &s.text {
            Some((text, h, angle)) => sheet.text(s.pts[0], *h, *angle, text, s.style.stroke.unwrap_or(0)),
            None if s.pts.len() == 1 => sheet.circle(s.pts[0], 0.0, Style::fill(s.style.stroke.unwrap_or(0))),
            None if s.pts.iter().any(|p| p[0].is_nan()) => {
                let rings: Vec<Vec<[f64; 2]>> =
                    s.pts.split(|p| p[0].is_nan()).filter(|r| !r.is_empty()).map(<[_]>::to_vec).collect();
                sheet.rings(&rings, s.style);
            }
            None if !s.closed && s.pts.len() == 2 => sheet.line(s.pts[0], s.pts[1], s.style),
            None => sheet.poly(&s.pts, s.closed, s.style),
        }
    }
    if strays > 0 {
        doc = doc.note(format!(
            "{} far from the rest of the drawing and left out, so the rest can be seen",
            util::counted(strays, "shape lies", "shapes lie")
        ));
    }
    if let Some((lo, hi)) = sheet.bounds() {
        let size = format!("{} × {}", crate::render3d::length(hi[0] - lo[0]), crate::render3d::length(hi[1] - lo[1]));
        doc = doc.meta(
            "extents",
            if unit.is_empty() { format!("{size} (the file names no unit)") } else { format!("{size} {unit}") },
        );
    }
    draw2d::show(doc.summary(format!("{version} · {}", util::counted(drawn, "entity", "entities"))), &sheet)
}

// ---- DWG ----

/// The AutoCAD release a version code names.
fn dwg_version(code: &str) -> Option<&'static str> {
    Some(match code {
        "MC0.0" => "AutoCAD 1.0",
        "AC1.2" => "AutoCAD 1.2",
        "AC1.40" => "AutoCAD 1.4",
        "AC1.50" => "AutoCAD 2.0",
        "AC2.10" => "AutoCAD 2.10",
        "AC1002" => "AutoCAD 2.5",
        "AC1003" => "AutoCAD 2.6",
        "AC1004" => "AutoCAD R9",
        "AC1006" => "AutoCAD R10",
        "AC1009" => "AutoCAD R11/R12",
        "AC1012" => "AutoCAD R13",
        "AC1014" => "AutoCAD R14",
        "AC1015" => "AutoCAD 2000",
        "AC1018" => "AutoCAD 2004",
        "AC1021" => "AutoCAD 2007",
        "AC1024" => "AutoCAD 2010",
        "AC1027" => "AutoCAD 2013",
        "AC1032" => "AutoCAD 2018",
        _ => return None,
    })
}

/// The sentinel before a DWG's preview pictures.
const DWG_PREVIEW: &[u8] = b"\x1f\x25\x6d\x07\xd4\x36\x28\x28\x9d\x57\xca\x3f\x9d\x44\x10\x2b";

/// A DWG: what its header says, and the preview picture the drawing
/// program saved in it. Its geometry is not read.
fn dwg(doc: Doc, b: &[u8]) -> Doc {
    let code = String::from_utf8_lossy(&b[..b.len().min(6)]).to_string();
    let Some(release) = dwg_version(&code) else {
        return doc.body(Body::unsupported("not a DWG drawing: its version header is missing"));
    };
    let mut doc = doc.summary(format!("DWG drawing · {release}")).meta("version", format!("{release} ({code})"));
    let modern = code.as_str() >= "AC1012" && code.starts_with("AC10");
    if modern {
        if let Some(m) = b.get(0x0b) {
            doc = doc.meta("maintenance release", m.to_string());
        }
        if let Some(page) = cad::u16le(b, 0x13) {
            doc = doc.meta("code page", if page == 30 { "30 (ANSI_1252)".to_string() } else { page.to_string() });
        }
    }
    // The header points at the preview; its sentinel confirms the place.
    let at = cad::u32le(b, 0x0d).map(|a| a as usize).filter(|a| modern && b.get(*a..*a + 16) == Some(DWG_PREVIEW));
    let mut shown = None;
    let mut kinds = Vec::new();
    if let Some(at) = at {
        // A size, a count, then entries: a kind, where it starts, its size.
        let count = usize::from(b.get(at + 20).copied().unwrap_or(0));
        for k in 0..count.min(8) {
            let entry = at + 21 + k * 9;
            let (Some(kind), Some(start), Some(size)) =
                (b.get(entry), cad::u32le(b, entry + 1), cad::u32le(b, entry + 5))
            else {
                break;
            };
            let Some(data) = b.get(start as usize..(start as usize).saturating_add(size as usize)) else { continue };
            match kind {
                2 => {
                    kinds.push("bitmap");
                    // A bitmap without its file header: the header is put
                    // back, pointing past the palette at the pixels.
                    let (Some(head), Some(bits)) = (cad::u32le(data, 0), cad::u16le(data, 14)) else { continue };
                    let used = cad::u32le(data, 32).unwrap_or(0);
                    let palette = if bits <= 8 { if used > 0 { used } else { 1 << bits } } else { 0 };
                    let offset = 14u32.saturating_add(head).saturating_add(palette.saturating_mul(4));
                    let file =
                        [&b"BM"[..], &(data.len() as u32 + 14).to_le_bytes(), &[0; 4], &offset.to_le_bytes(), data]
                            .concat();
                    shown = shown.or_else(|| cad::embedded(&file));
                }
                6 => {
                    kinds.push("PNG");
                    shown = cad::embedded(data).or(shown);
                }
                3 => kinds.push("Windows metafile"),
                _ => {}
            }
        }
    }
    match shown {
        Some((body, size)) => doc
            .meta("preview", format!("{size}, saved in the file by the drawing program"))
            .note("this is the preview picture the file carries; the drawing's own geometry is not read")
            .body(body),
        None => {
            let why = if kinds.contains(&"Windows metafile") {
                "the file's preview is a Windows metafile, which the window cannot draw, and DWG geometry is not read: what the header says is above"
            } else {
                "the file carries no preview picture, and DWG geometry is not read: what the header says is above"
            };
            doc.body(Body::unsupported(why))
        }
    }
}

// ---- STEP and IFC ----

/// The arguments of one STEP record, split at its top-level commas:
/// strings without their quotes, lists and typed values as written.
fn step_args(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth, mut quoted) = (Vec::new(), String::new(), 0usize, false);
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' if quoted && chars.peek() == Some(&'\'') => {
                chars.next();
                cur.push('\'');
            }
            '\'' => {
                quoted = !quoted;
                if depth > 0 {
                    cur.push(c);
                }
            }
            _ if quoted => cur.push(c),
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' if depth > 0 => {
                depth -= 1;
                cur.push(c);
            }
            ')' => break,
            ',' if depth == 0 => out.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    out.push(cur.trim().to_string());
    out
}

/// A list argument `('a','b')` as its strings joined; `$` and empty
/// strings as nothing.
fn step_text(arg: &str) -> String {
    let inner = arg.trim().trim_start_matches('(').trim_end_matches(')');
    let parts: Vec<&str> =
        inner.split("','").map(|p| p.trim_matches('\'').trim()).filter(|p| !p.is_empty() && *p != "$").collect();
    parts.join(", ")
}

/// A STEP physical file (ISO 10303-21) — a CAD exchange model, or a
/// building as IFC: what its header says, the products or the building
/// it describes, and its records counted by type.
fn step(doc: Doc, b: &[u8], ifc: bool) -> Doc {
    let (text, _) = util::decode(b);
    let data_at = text.find("DATA;").unwrap_or(text.len());
    let header = &text[..data_at];
    // A header record's arguments.
    let record = |name: &str| {
        header.find(name).and_then(|i| header[i + name.len()..].trim_start().strip_prefix('(')).map(step_args)
    };
    let mut nodes = vec![Node::new(0, "File", "")];
    let fact = |nodes: &mut Vec<Node>, k: &str, v: String| {
        if !v.is_empty() {
            nodes.push(Node::new(1, k, v));
        }
    };
    let schema = record("FILE_SCHEMA").and_then(|a| a.first().map(|s| step_text(s))).unwrap_or_default();
    let protocol = match schema.to_ascii_uppercase().as_str() {
        s if s.starts_with("IFC") => "Industry Foundation Classes",
        s if s.contains("AP242") => "AP242 (managed model-based 3D engineering)",
        s if s.contains("AP214") || s.starts_with("AUTOMOTIVE_DESIGN") => "AP214 (automotive design)",
        s if s.contains("AP203") || s.starts_with("CONFIG_CONTROL_DESIGN") => {
            "AP203 (configuration-controlled 3D design)"
        }
        s if s.starts_with("STRUCTURAL_ANALYSIS_DESIGN") => "AP209 (structural analysis)",
        _ => "",
    };
    fact(&mut nodes, "schema", schema.clone());
    fact(&mut nodes, "application protocol", protocol.to_string());
    if let Some(d) = record("FILE_DESCRIPTION") {
        fact(&mut nodes, "description", d.first().map(|s| step_text(s)).unwrap_or_default());
    }
    if let Some(n) = record("FILE_NAME") {
        for (i, k) in
            ["name", "written", "author", "organization", "preprocessor", "originating system", "authorization"]
                .iter()
                .enumerate()
        {
            fact(&mut nodes, k, n.get(i).map(|s| step_text(s)).unwrap_or_default());
        }
    }
    // The data: `#12=TYPE(arguments);` records, counted by type; a few
    // types are read for what they name.
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let (mut products, mut places, mut storeys): (Vec<String>, Vec<(String, String)>, Vec<String>) = Default::default();
    let mut unit = String::new();
    let mut total = 0usize;
    let data = &text[data_at..];
    let mut rest = data;
    while let Some(eq) = rest.find('=') {
        let after = rest[eq + 1..].trim_start();
        let name_len = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(after.len());
        let name = &after[..name_len];
        // A record's own `=` follows its `#number`; any other is text.
        let is_record =
            rest[..eq].trim_end().rsplit(|c: char| !c.is_ascii_digit()).next().is_some_and(|d| !d.is_empty())
                && rest[..eq].trim_end().trim_end_matches(|c: char| c.is_ascii_digit()).ends_with('#');
        rest = &after[name_len..];
        if !is_record {
            continue;
        }
        total += 1;
        if name.is_empty() {
            *counts.entry("(several types in one record)").or_insert(0) += 1;
            continue;
        }
        *counts.entry(name).or_insert(0) += 1;
        let args = || rest.strip_prefix('(').map(step_args).unwrap_or_default();
        match name {
            "PRODUCT" if products.len() < 200 => {
                let a = args();
                let (id, label) = (a.first().cloned().unwrap_or_default(), a.get(1).cloned().unwrap_or_default());
                products.push(if label.is_empty() || label == id { id } else { format!("{label} ({id})") });
            }
            "IFCPROJECT" | "IFCSITE" | "IFCBUILDING" if places.len() < 50 => {
                let a = args();
                let label = a.get(2).filter(|n| *n != "$").or(a.get(7)).cloned().unwrap_or_default();
                places.push((name[3..].to_ascii_lowercase(), label));
            }
            "IFCBUILDINGSTOREY" if storeys.len() < 200 => {
                let a = args();
                let label = a.get(2).filter(|n| *n != "$").cloned().unwrap_or_else(|| "(unnamed)".into());
                storeys.push(match a.get(9).and_then(|e| e.parse::<f64>().ok()) {
                    Some(elevation) => format!("{label} · elevation {}", crate::render3d::length(elevation)),
                    None => label,
                });
            }
            "SI_UNIT" | "IFCSIUNIT" if unit.is_empty() => {
                let a = args().join(",");
                if a.contains(".METRE.") {
                    let prefix = [".MILLI.", ".CENTI.", ".DECI.", ".KILO.", ".MICRO."].iter().find(|p| a.contains(**p));
                    unit =
                        format!("{}metre", prefix.map_or(String::new(), |p| p.trim_matches('.').to_ascii_lowercase()));
                }
            }
            "CONVERSION_BASED_UNIT" if unit.is_empty() => {
                let a = args();
                if a.first().is_some_and(|n| n.eq_ignore_ascii_case("INCH")) {
                    unit = "inch".into();
                }
            }
            _ => {}
        }
    }
    fact(&mut nodes, "length unit", unit);
    for (kind, label) in &places {
        nodes.push(Node::new(0, kind.as_str(), label.as_str()));
    }
    if !storeys.is_empty() {
        nodes.push(Node::new(0, "Storeys", counts.get("IFCBUILDINGSTOREY").copied().unwrap_or(0).to_string()));
        nodes.extend(storeys.iter().map(|s| Node::new(1, "storey", s.as_str())));
    }
    if !products.is_empty() {
        nodes.push(Node::new(0, "Products", counts.get("PRODUCT").copied().unwrap_or(0).to_string()));
        nodes.extend(products.iter().map(|p| Node::new(1, "product", p.as_str())));
    }
    let mut by_count: Vec<(&str, usize)> = counts.iter().map(|(k, n)| (*k, *n)).collect();
    by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    nodes.push(Node::new(0, "Records", format!("{total} of {} types", by_count.len())));
    nodes.extend(by_count.iter().take(60).map(|(k, n)| Node::new(1, *k, n.to_string())));
    if by_count.len() > 60 {
        nodes.push(Node::new(1, "…", format!("{} more types", by_count.len() - 60)));
    }
    let label = if ifc { "IFC building model" } else { "STEP model" };
    let named = if ifc { places.first().map(|p| p.1.clone()) } else { products.first().cloned() };
    let summary = [
        Some(label.to_string()),
        Some(schema).filter(|s| !s.is_empty()),
        named.filter(|n| !n.is_empty()),
        Some(util::counted(total, "record", "records")),
    ];
    let said = if ifc {
        "The file's header, its project, site, building and storeys, and its records by type are shown; the building's geometry is not drawn."
    } else {
        "The file's header, the products it names and its records by type are shown; the model's geometry is not drawn."
    };
    cad::facts(doc.summary(summary.into_iter().flatten().collect::<Vec<_>>().join(" · ")), said, nodes)
}

// ---- IGES ----

/// What an IGES entity type number means.
fn iges_type(n: u32) -> &'static str {
    match n {
        100 => "circular arc",
        102 => "composite curve",
        104 => "conic arc",
        106 => "copious data",
        108 => "plane",
        110 => "line",
        112 => "parametric spline curve",
        114 => "parametric spline surface",
        116 => "point",
        118 => "ruled surface",
        120 => "surface of revolution",
        122 => "tabulated cylinder",
        124 => "transformation matrix",
        126 => "rational B-spline curve",
        128 => "rational B-spline surface",
        130 => "offset curve",
        140 => "offset surface",
        141 => "boundary",
        142 => "curve on a parametric surface",
        143 => "bounded surface",
        144 => "trimmed surface",
        186 => "manifold solid B-rep",
        212 => "general note",
        214 => "leader",
        216 => "linear dimension",
        308 => "subfigure definition",
        314 => "colour definition",
        402 => "associativity instance",
        406 => "property",
        408 => "subfigure instance",
        502 => "vertex list",
        504 => "edge list",
        508 => "loop",
        510 => "face",
        514 => "shell",
        _ => "",
    }
}

/// An IGES file: 80-column records, each marked in column 73 with its
/// section. The global section says who wrote it and in what units; the
/// directory lists every entity by type.
fn iges(doc: Doc, b: &[u8]) -> Doc {
    let (text, _) = util::decode(b);
    let (mut start, mut global) = (String::new(), String::new());
    let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
    let mut directory = 0usize;
    for line in text.lines() {
        let Some(section) = line.as_bytes().get(72).filter(|_| line.is_char_boundary(72) && line.is_char_boundary(8))
        else {
            continue;
        };
        match section {
            b'S' if start.len() < 2000 => {
                start.push_str(line[..72].trim_end());
                start.push(' ');
            }
            b'G' if global.len() < 20_000 => global.push_str(&line[..72]),
            b'D' => {
                // Two lines an entity: the first begins with its type.
                directory += 1;
                if directory % 2 == 1
                    && let Ok(kind) = line[..8].trim().parse::<u32>()
                {
                    *counts.entry(kind).or_insert(0) += 1;
                }
            }
            _ => {}
        }
    }
    if global.is_empty() && counts.is_empty() {
        return doc.body(Body::unsupported("not an IGES file: its 80-column sections are missing"));
    }
    // The global section's values: `nHtext` strings and numbers between
    // the delimiter, which the first value may redefine.
    let mut fields: Vec<String> = Vec::new();
    let (mut delim, mut end) = (',', ';');
    let g: Vec<char> = global.chars().collect();
    let mut at = 0;
    while at < g.len() && fields.len() < 30 {
        while g.get(at) == Some(&' ') {
            at += 1;
        }
        let digits = g[at..].iter().take_while(|c| c.is_ascii_digit()).count();
        let value: String = if digits > 0 && g.get(at + digits) == Some(&'H') {
            let n: usize = g[at..at + digits].iter().collect::<String>().parse().unwrap_or(0);
            let from = at + digits + 1;
            at = (from + n).min(g.len());
            g[from..at].iter().collect()
        } else {
            let from = at;
            while at < g.len() && g[at] != delim && g[at] != end {
                at += 1;
            }
            g[from..at].iter().collect::<String>().trim().to_string()
        };
        match fields.len() {
            0 if value.chars().count() == 1 => delim = value.chars().next().unwrap_or(','),
            1 if value.chars().count() == 1 => end = value.chars().next().unwrap_or(';'),
            _ => {}
        }
        fields.push(value);
        if g.get(at) == Some(&end) {
            break;
        }
        at += 1;
    }
    let field = |i: usize| fields.get(i - 1).map(String::as_str).unwrap_or("").trim().to_string();
    let mut nodes = vec![Node::new(0, "File", "")];
    let unit = match field(15).as_str() {
        "" => match field(14).as_str() {
            "1" => "inch".to_string(),
            "2" => "mm".to_string(),
            "4" => "ft".to_string(),
            "6" => "m".to_string(),
            "10" => "cm".to_string(),
            _ => String::new(),
        },
        name => name.to_ascii_lowercase(),
    };
    for (k, v) in [
        ("start section", start.trim().to_string()),
        ("product", field(3)),
        ("file name", field(4)),
        ("written by", field(5)),
        ("preprocessor", field(6)),
        ("product for the receiver", field(12)),
        ("units", unit.clone()),
        ("model scale", field(13)),
        ("written", field(18)),
        ("author", field(21)),
        ("organization", field(22)),
    ] {
        if !v.is_empty() {
            nodes.push(Node::new(1, k, v));
        }
    }
    let total: usize = counts.values().sum();
    nodes.push(Node::new(0, "Entities", format!("{total} of {} types", counts.len())));
    let mut by_count: Vec<(u32, usize)> = counts.into_iter().collect();
    by_count.sort_by_key(|b| std::cmp::Reverse(b.1));
    for (kind, n) in by_count.iter().take(60) {
        let name = iges_type(*kind);
        nodes.push(Node::new(
            1,
            if name.is_empty() { kind.to_string() } else { format!("{kind} {name}") },
            n.to_string(),
        ));
    }
    let product = field(3);
    let summary = [
        Some("IGES model".to_string()),
        Some(product).filter(|p| !p.is_empty()),
        Some(util::counted(total, "entity", "entities")),
    ];
    cad::facts(
        doc.summary(summary.into_iter().flatten().collect::<Vec<_>>().join(" · ")),
        "The file's global section and its entities by type are shown; the model's geometry is not drawn.",
        nodes,
    )
}

// ---- HP-GL ----

/// A plotter's pens as they were most often loaded; `PC` renames one.
const PENS: [u32; 8] = [0x202020, 0xd32f2f, 0x2e7d32, 0xb8860b, 0x1565c0, 0xad1457, 0x00838f, 0xe65100];

/// An HP-GL instruction: its two letters and its numbers (or, for a
/// label, its text).
fn hpgl_words(text: &str) -> Vec<(String, Vec<f64>, String)> {
    let b = text.as_bytes();
    let (mut out, mut at, mut end_label) = (Vec::new(), 0, 3u8);
    while at < b.len() {
        // A device or printer escape: to its closing capital or bracket.
        if b[at] == 0x1b {
            at += 1;
            while at < b.len() && !(b[at].is_ascii_uppercase() || matches!(b[at], b'(' | b')' | b':')) {
                at += 1;
            }
            at += 1;
            continue;
        }
        if !(b[at].is_ascii_alphabetic() && b.get(at + 1).is_some_and(u8::is_ascii_alphabetic)) {
            at += 1;
            continue;
        }
        let name = text[at..at + 2].to_ascii_uppercase();
        at += 2;
        if name == "LB" {
            let end = b[at..].iter().position(|c| *c == end_label).map_or(b.len(), |i| at + i);
            out.push((name, Vec::new(), String::from_utf8_lossy(&b[at..end]).into_owned()));
            at = end + 1;
            continue;
        }
        if name == "DT" {
            end_label = b.get(at).copied().filter(|c| *c != b';').unwrap_or(3);
            at += 1;
            continue;
        }
        let end = b[at..]
            .iter()
            .position(|c| *c == b';' || c.is_ascii_alphabetic() || *c == 0x1b)
            .map_or(b.len(), |i| at + i);
        let nums = cad::numbers(&text[at..end]).collect();
        out.push((name, nums, String::new()));
        at = end;
    }
    out
}

/// An HP-GL plot: what the pen draws while down, each pen its colour.
fn hpgl(doc: Doc, b: &[u8]) -> Doc {
    let (text, _) = util::decode(b);
    let words = hpgl_words(&text);
    let mut sheet = Sheet::new(0xffffff);
    let mut colors: HashMap<i64, u32> = HashMap::new();
    let mut widths: HashMap<i64, f64> = HashMap::new();
    let (mut pos, mut down, mut relative, mut pen) = ([0f64; 2], false, false, 1i64);
    let mut path: Vec<[f64; 2]> = Vec::new();
    let mut used: BTreeMap<i64, usize> = BTreeMap::new();
    // Labels: a character's height in plotter units, and its direction.
    let (mut char_h, mut angle, mut labels, mut scaled) = (0.27 * 400.0, 0.0f64, Vec::<String>::new(), false);
    let (mut strokes, mut polygon) = (0usize, false);
    let ink = |pen: i64, colors: &HashMap<i64, u32>, widths: &HashMap<i64, f64>| {
        let color = colors.get(&pen).copied().unwrap_or(PENS[(pen.max(1) as usize - 1) % PENS.len()]);
        Style::wide(color, widths.get(&pen).copied().unwrap_or(0.35) * 40.0)
    };
    for (name, n, label) in &words {
        let flush = |path: &mut Vec<[f64; 2]>, sheet: &mut Sheet, style: Style| {
            if path.len() >= 2 {
                sheet.poly(path, false, style);
            }
            path.clear();
        };
        let style = ink(pen, &colors, &widths);
        match name.as_str() {
            "PU" | "PD" | "PA" | "PR" => {
                match name.as_str() {
                    "PU" => {
                        flush(&mut path, &mut sheet, style);
                        down = false;
                    }
                    "PD" => down = true,
                    "PA" => relative = false,
                    _ => relative = true,
                }
                if down && pen != 0 && path.is_empty() {
                    path.push(pos);
                }
                for p in n.as_chunks::<2>().0 {
                    pos = if relative { [pos[0] + p[0], pos[1] + p[1]] } else { [p[0], p[1]] };
                    if down && pen != 0 {
                        path.push(pos);
                        strokes += 1;
                        *used.entry(pen).or_insert(0) += 1;
                    }
                }
            }
            "SP" => {
                flush(&mut path, &mut sheet, style);
                pen = n.first().map_or(0, |v| *v as i64);
            }
            "IN" | "DF" => {
                flush(&mut path, &mut sheet, style);
                (down, relative) = (false, false);
            }
            "CI" if pen != 0 => {
                if let Some(r) = n.first() {
                    sheet.circle(pos, r.abs(), style);
                    *used.entry(pen).or_insert(0) += 1;
                    strokes += 1;
                }
            }
            // An arc about a centre, by so many degrees counter-clockwise.
            "AA" | "AR" if n.len() >= 3 => {
                let c = if name == "AR" { [pos[0] + n[0], pos[1] + n[1]] } else { [n[0], n[1]] };
                let (r, from) =
                    ((pos[0] - c[0]).hypot(pos[1] - c[1]), (pos[1] - c[1]).atan2(pos[0] - c[0]).to_degrees());
                let sweep = n[2].clamp(-360.0, 360.0);
                let pts: Vec<[f64; 2]> = if sweep >= 0.0 {
                    arc_points(c, r, from, from + sweep)
                } else {
                    arc_points(c, r, from + sweep, from).into_iter().rev().collect()
                };
                if let Some(last) = pts.last() {
                    pos = *last;
                }
                if down && pen != 0 {
                    if path.is_empty() {
                        path.push(pts[0]);
                    }
                    path.extend(pts.iter().skip(1));
                    strokes += 1;
                    *used.entry(pen).or_insert(0) += 1;
                }
            }
            // A rectangle from here to a corner: outlined or filled.
            "EA" | "ER" | "RA" | "RR" if n.len() >= 2 && pen != 0 => {
                let to =
                    if matches!(name.as_str(), "ER" | "RR") { [pos[0] + n[0], pos[1] + n[1]] } else { [n[0], n[1]] };
                let pts = [pos, [to[0], pos[1]], to, [pos[0], to[1]]];
                let fill = Style::fill(style.stroke.unwrap_or(0)).alpha(0.5);
                sheet.poly(&pts, true, if name.starts_with('R') { fill } else { style });
                *used.entry(pen).or_insert(0) += 1;
                strokes += 1;
            }
            "PM" => polygon = true,
            "SC" => scaled |= n.len() >= 4,
            "SI" if n.len() >= 2 => char_h = n[1].abs() * 400.0,
            "DI" => angle = if n.len() >= 2 { n[1].atan2(n[0]).to_degrees() } else { 0.0 },
            "PC" if n.len() >= 4 => {
                colors.insert(
                    n[0] as i64,
                    cad::rgb(n[1].clamp(0.0, 255.0) as u8, n[2].clamp(0.0, 255.0) as u8, n[3].clamp(0.0, 255.0) as u8),
                );
            }
            "PW" => match n[..] {
                [w] => {
                    widths.insert(pen, w);
                }
                [w, p, ..] => {
                    widths.insert(p as i64, w);
                }
                _ => {}
            },
            "LB" if pen != 0 => {
                let words = label.trim_matches(|c: char| c.is_control());
                if !words.is_empty() {
                    sheet.text(pos, char_h, angle, words, style.stroke.unwrap_or(0));
                    if labels.len() < 12 {
                        labels.push(words.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    if path.len() >= 2 {
        sheet.poly(&path, false, ink(pen, &colors, &widths));
    }
    sheet.legend =
        used.keys().take(12).map(|p| (format!("pen {p}"), ink(*p, &colors, &widths).stroke.unwrap_or(0))).collect();
    let mut doc = doc
        .meta("instructions", words.len().to_string())
        .meta("strokes", strokes.to_string())
        .meta("pens used", used.iter().map(|(p, n)| format!("{p} × {n}")).collect::<Vec<_>>().join(", "));
    if !labels.is_empty() {
        doc = doc.meta("labels", labels.join(" · "));
    }
    if let Some((lo, hi)) = sheet.bounds() {
        // A plotter unit is a fortieth of a millimetre.
        let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
        doc = doc.meta(
            "extent",
            if scaled {
                format!("{} × {} of the plot's own units", cad_len(w), cad_len(h))
            } else {
                format!("{} × {} mm", cad_len(w / 40.0), cad_len(h / 40.0))
            },
        );
    }
    if polygon {
        doc = doc.note("the plot fills polygons: their outlines are drawn, not their fill");
    }
    let summary = format!(
        "HP-GL plot · {} · {}",
        util::counted(strokes, "stroke", "strokes"),
        util::counted(used.len(), "pen", "pens")
    );
    draw2d::show(doc.summary(summary), &sheet)
}

/// A length in a drawing's units, with no more digits than say something.
fn cad_len(v: f64) -> String {
    crate::render3d::length(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::read;
    use crate::detect::detect_name;

    fn meta(doc: &Doc, k: &str) -> String {
        doc.meta.iter().find(|m| m.k == k).map(|m| m.v.clone()).unwrap_or_default()
    }

    fn svg(doc: &Doc) -> String {
        let Body::Image { src, .. } = &doc.body else { panic!("{:?}", doc.body) };
        String::from_utf8(util::unbase64(src.split_once(";base64,").unwrap().1).unwrap()).unwrap()
    }

    fn dxf_of(body: &str) -> String {
        format!("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n{body}0\nEOF\n")
    }

    #[test]
    fn a_dxf_draws_its_lines_arcs_and_layers() {
        let dxf = dxf_of(
            "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nwalls\n62\n1\n0\nLAYER\n2\nhidden\n62\n-3\n0\nENDTAB\n0\nENDSEC\n\
             0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nwalls\n10\n0\n20\n0\n11\n100\n21\n0\n\
             0\nCIRCLE\n8\n0\n10\n50\n20\n50\n40\n25\n0\nARC\n62\n5\n10\n0\n20\n0\n40\n10\n50\n0\n51\n90\n\
             0\nLINE\n8\nhidden\n10\n0\n20\n0\n11\n900\n21\n900\n0\nLINE\n67\n1\n10\n0\n20\n0\n11\n1\n21\n1\n\
             0\nTEXT\n10\n0\n20\n60\n40\n5\n1\nPlan %%d\n0\nWIPEOUT\n0\nENDSEC\n",
        );
        assert_eq!(detect_name(dxf.as_bytes(), "x.txt").format.id, "dxf");
        let p = crate::scratch::file("a.dxf", &dxf);
        let doc = read(&p, Some("dxf")).unwrap();
        assert_eq!(doc.summary, "DXF AutoCAD 2000 (AC1015) · 4 entities");
        assert_eq!((meta(&doc, "units"), meta(&doc, "extents")), ("mm".into(), "100 × 75 mm".into()));
        assert!(meta(&doc, "layers").contains("walls 1"), "{}", meta(&doc, "layers"));
        let notes = doc.notes.join(" | ");
        assert!(
            notes.contains("1 entity is on layers that are off")
                && notes.contains("paper space")
                && notes.contains("WIPEOUT 1"),
            "{notes}"
        );
        let svg = svg(&doc);
        // The wall in its layer's red, the arc in its own blue, text.
        assert!(
            svg.contains("stroke=\"#ff0000\"") && svg.contains("stroke=\"#0000ff\"") && svg.contains(">Plan °<"),
            "{svg}"
        );
        for end in (0..dxf.len()).step_by(3) {
            let p = crate::scratch::file("cut.dxf", &dxf[..end]);
            read(&p, Some("dxf")).unwrap();
        }
    }

    /// An insert is drawn where it is placed — scaled, turned, repeated
    /// in its rows and columns — and a bulge bends a polyline.
    #[test]
    fn blocks_arrays_and_bulges_are_expanded() {
        let dxf = dxf_of(
            "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\ndoor\n10\n0\n20\n0\n0\nLINE\n10\n0\n20\n0\n11\n10\n21\n0\n0\nENDBLK\n0\nENDSEC\n\
             0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\nDOOR\n10\n100\n20\n50\n41\n2\n50\n90\n70\n3\n44\n30\n\
             0\nLWPOLYLINE\n90\n2\n70\n0\n10\n0\n20\n0\n42\n1\n10\n20\n20\n0\n0\nENDSEC\n",
        );
        let p = crate::scratch::file("b.dxf", &dxf);
        let doc = read(&p, Some("dxf")).unwrap();
        assert_eq!(
            (doc.summary.as_str(), meta(&doc, "blocks").as_str()),
            ("DXF AutoCAD 2000 (AC1015) · 2 entities", "1")
        );
        // Three doors, each 20 long after scaling, standing up, 30 apart
        // along the turned x axis (up); the half circle dips 10 below.
        assert_eq!(meta(&doc, "extents"), "100 × 140 mm");
        assert_eq!(svg(&doc).matches("<path").count(), 2);
    }

    #[test]
    fn a_binary_dxf_reads_as_the_same_drawing() {
        let mut b = BINARY_DXF.to_vec();
        let mut s = |code: i16, v: &str| {
            b.extend(code.to_le_bytes());
            b.extend(v.as_bytes());
            b.push(0);
        };
        s(0, "SECTION");
        s(2, "ENTITIES");
        s(0, "LINE");
        for (code, v) in [(10i16, 0.0f64), (20, 0.0), (11, 30.0), (21, 40.0)] {
            b.extend(code.to_le_bytes());
            b.extend(v.to_le_bytes());
        }
        b.extend(62i16.to_le_bytes());
        b.extend(1i16.to_le_bytes());
        b.extend([0, 0]);
        b.extend(b"ENDSEC\0\0\0EOF\0");
        assert_eq!(detect_name(&b, "x.bin").format.id, "dxf");
        let p = crate::scratch::file("a.dxf", &b);
        let doc = read(&p, Some("dxf")).unwrap();
        assert_eq!(
            (meta(&doc, "encoding"), meta(&doc, "extents")),
            ("binary".into(), "30 × 40 (the file names no unit)".into())
        );
        for end in 0..b.len() {
            let p = crate::scratch::file("cut.dxf", &b[..end]);
            read(&p, Some("dxf")).unwrap();
        }
    }

    #[test]
    fn splines_and_hatches_follow_their_definitions() {
        // A clamped quadratic through (0,0) (1,2) (2,0) peaks at (1,1).
        let pts = spline(2, &[0., 0., 0., 1., 1., 1.], &[[0., 0.], [1., 2.], [2., 0.]], &[]);
        let mid = pts[pts.len() / 2];
        assert!((mid[0] - 1.0).abs() < 1e-9 && (mid[1] - 1.0).abs() < 1e-9, "{mid:?}");
        assert_eq!((pts[0], pts[pts.len() - 1]), ([0., 0.], [2., 0.]));
        assert_eq!(spline(2, &[0., 1.], &[[0., 0.], [1., 2.], [2., 0.]], &[]).len(), 3);
        let pairs = text_pairs(
            "0\nHATCH\n70\n1\n91\n1\n92\n2\n72\n0\n73\n1\n93\n3\n10\n0\n20\n0\n10\n4\n20\n0\n10\n0\n20\n3\n97\n0\n",
        );
        assert_eq!(hatch_rings(&pairs), [vec![[0., 0.], [4., 0.], [0., 3.]]]);
        assert_eq!((aci(1), aci(7), aci(10), aci(250)), (0xff0000, 0, 0xff0000, 0x333333));
        assert_eq!(plain_text("{\\fArial|b0;A}\\PB\\U+00e9"), "A\nBé");
    }

    /// A DWG shows the preview its program saved: a bitmap without its
    /// file header gets one back.
    #[test]
    fn a_dwg_shows_its_own_preview_and_names_its_version() {
        let mut b = b"AC1015\0\0\0\0\0\x05\x01".to_vec();
        b.extend(0x40u32.to_le_bytes());
        b.extend([0, 0]);
        b.extend(30u16.to_le_bytes());
        b.resize(0x40, 0);
        // A 2 × 2 picture of 24 bits: a 40-byte header and 16 bytes.
        let mut dib =
            [&40u32.to_le_bytes()[..], &2i32.to_le_bytes(), &2i32.to_le_bytes(), &[1, 0, 24, 0], &[0; 24]].concat();
        dib.extend([255u8; 16]);
        b.extend(DWG_PREVIEW);
        b.extend(0u32.to_le_bytes());
        b.push(1);
        b.push(2);
        b.extend((0x40u32 + 16 + 4 + 1 + 9).to_le_bytes());
        b.extend((dib.len() as u32).to_le_bytes());
        b.extend(&dib);
        assert_eq!(detect_name(&b, "x.bin").format.id, "dwg");
        let p = crate::scratch::file("a.dwg", &b);
        let doc = read(&p, Some("dwg")).unwrap();
        assert_eq!(doc.summary, "DWG drawing · AutoCAD 2000");
        assert_eq!((meta(&doc, "maintenance release"), meta(&doc, "code page")), ("5".into(), "30 (ANSI_1252)".into()));
        assert!(meta(&doc, "preview").starts_with("2 × 2 BMP") && doc.notes[0].contains("geometry is not read"));
        let Body::Image { src, .. } = &doc.body else { panic!("{:?}", doc.body) };
        let bmp = util::unbase64(src.split_once(";base64,").unwrap().1).unwrap();
        assert_eq!(image::load_from_memory(&bmp).unwrap().to_rgb8().get_pixel(0, 0).0, [255, 255, 255]);
        for end in 0..b.len() {
            let p = crate::scratch::file("cut.dwg", &b[..end]);
            read(&p, Some("dwg")).unwrap();
        }
        let p = crate::scratch::file("old.dwg", b"AC1009 and then binary");
        let doc = read(&p, Some("dwg")).unwrap();
        assert!(doc.summary.contains("R11/R12") && matches!(doc.body, Body::Unsupported { .. }));
    }

    #[test]
    fn a_step_file_says_its_header_products_and_records() {
        let step = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('a bracket'),'2;1');\n\
            FILE_NAME('bracket.stp','2024-05-01T10:00:00',('A. Author'),('Works'),'pre 1.0','CAD 9','');\n\
            FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n\
            #1=PRODUCT('B-1','Bracket; it''s = ok','',(#2));\n#2=PRODUCT_CONTEXT('',#3,'mechanical');\n\
            #5=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n#6=CARTESIAN_POINT('',(0.,0.,0.));\n#7=CARTESIAN_POINT('',(1.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n";
        assert_eq!(detect_name(step.as_bytes(), "x.txt").format.id, "step");
        let p = crate::scratch::file("a.step", step);
        let doc = read(&p, Some("step")).unwrap();
        assert!(
            doc.summary.starts_with("STEP model · AUTOMOTIVE_DESIGN") && doc.summary.ends_with("5 records"),
            "{}",
            doc.summary
        );
        let Body::Tree { nodes } = &doc.body else { panic!("{:?}", doc.body) };
        let get = |k: &str| nodes.iter().find(|n| n.label == k).map(|n| n.value.as_str()).unwrap_or("");
        assert_eq!((get("author"), get("originating system"), get("CARTESIAN_POINT")), ("A. Author", "CAD 9", "2"));
        assert_eq!(
            (get("product"), get("application protocol")),
            ("Bracket; it's = ok (B-1)", "AP214 (automotive design)")
        );
        assert!(doc.notes[0].contains("geometry is not drawn"));
        let ifc = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1=IFCPROJECT('g',#2,'Tower',$,$,$,$,(#3),#4);\n\
            #9=IFCBUILDINGSTOREY('g',#2,'Level 1',$,$,#5,$,$,.ELEMENT.,3000.);\n#10=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\nENDSEC;\n";
        assert_eq!(detect_name(ifc.as_bytes(), "x.txt").format.id, "ifc");
        let p = crate::scratch::file("a.ifc", ifc);
        let doc = read(&p, Some("ifc")).unwrap();
        assert_eq!(doc.summary, "IFC building model · IFC4 · Tower · 3 records");
        let Body::Tree { nodes } = &doc.body else { panic!() };
        assert!(nodes.iter().any(|n| n.label == "storey" && n.value == "Level 1 · elevation 3000"), "{nodes:?}");
        for end in 0..step.len() {
            let p = crate::scratch::file("cut.step", &step[..end]);
            read(&p, Some("step")).unwrap();
        }
    }

    #[test]
    fn an_iges_file_says_its_global_section_and_entities() {
        let line = |body: &str, section: char, n: usize| format!("{body:<72}{section}{n:>7}\n");
        let iges = [
            line("made by hand", 'S', 1),
            line("1H,,1H;,7Hbracket,11Hbracket.igs,6HCAD 12,5Hpre 3,32,38,6,308,15,", 'G', 1),
            line("7Hbracket,1.,2,2HMM,1,0.01,15H20240501.100000,0.001,100.,6HAuthor,", 'G', 2),
            line("5HWorks,11,0;", 'G', 3),
            line("     110       1       0       0       0       0       0       000000000", 'D', 1),
            line("     110       0       0       1       0", 'D', 2),
            line("     126       2       0       0       0       0       0       000000000", 'D', 3),
            line("     126       0       0       1       0", 'D', 4),
            line("110,0.,0.,0.,1.,0.,0.;", 'P', 1),
            line("S      1G      2D      4P      1", 'T', 1),
        ]
        .concat();
        assert_eq!(detect_name(iges.as_bytes(), "x.txt").format.id, "iges");
        let p = crate::scratch::file("a.igs", &iges);
        let doc = read(&p, Some("iges")).unwrap();
        assert_eq!(doc.summary, "IGES model · bracket · 2 entities");
        let Body::Tree { nodes } = &doc.body else { panic!("{:?}", doc.body) };
        let get = |k: &str| nodes.iter().find(|n| n.label == k).map(|n| n.value.as_str()).unwrap_or("");
        assert_eq!(
            (get("written by"), get("units"), get("author"), get("organization")),
            ("CAD 12", "mm", "Author", "Works")
        );
        assert_eq!(
            (get("110 line"), get("126 rational B-spline curve"), get("written")),
            ("1", "1", "20240501.100000")
        );
        for end in 0..iges.len() {
            let p = crate::scratch::file("cut.igs", &iges[..end]);
            read(&p, Some("iges")).unwrap();
        }
    }

    /// A plot: a square with pen 1, a circle and an arc with pen 2, a
    /// label; relative moves add up.
    #[test]
    fn an_hpgl_plot_draws_what_the_pen_does() {
        let plot = "IN;SP1;PU0,0;PD4000,0,4000,4000,0,4000,0,0;PU;SP2;PA2000,2000;CI1000;PU6000,0;PD;PR0,2000;AA5000,2000,180;PU0,5000;LBHello\u{3}SP0;";
        assert_eq!(detect_name(plot.as_bytes(), "x.txt").format.id, "hpgl");
        let words = hpgl_words(plot);
        assert_eq!(words[2], ("PU".into(), vec![0.0, 0.0], String::new()));
        assert!(words.iter().any(|w| w.0 == "LB" && w.2 == "Hello"));
        let p = crate::scratch::file("a.plt", plot);
        let doc = read(&p, Some("hpgl")).unwrap();
        let get = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.clone()).unwrap_or_default();
        assert_eq!(doc.summary, "HP-GL plot · 7 strokes · 2 pens");
        assert_eq!((get("pens used"), get("labels")), ("1 × 4, 2 × 3".into(), "Hello".into()));
        // The arc turns half round (5000, 2000) from (6000, 2000) to
        // (4000, 2000), over the top: the plot is 6000 units wide.
        assert!(get("extent").starts_with("150.") && get("extent").ends_with(" mm"), "{}", get("extent"));
        for end in 0..plot.len() {
            let p = crate::scratch::file("cut.plt", &plot[..end]);
            read(&p, Some("hpgl")).unwrap();
        }
    }
}
