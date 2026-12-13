//! Glyph outlines drawn as an SVG sheet: what the window's engine cannot
//! set a sample in (a Type 1 font, a bare CFF) or would set in another
//! font (one with no Latin letters) is drawn here from its own outlines —
//! a sample line when the font has the letters, then a grid of glyphs,
//! each over its name or code point. TrueType's `glyf` outlines are read
//! here too. Every count is capped and every offset checked.

/// One step of an outline, in font units, y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Seg {
    M(f32, f32),
    L(f32, f32),
    /// A quadratic curve: its control point, its end.
    Q(f32, f32, f32, f32),
    /// A cubic curve: its two control points, its end.
    C(f32, f32, f32, f32, f32, f32),
    Z,
}

/// One glyph: its outline and how far it advances the pen.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Glyph {
    pub path: Vec<Seg>,
    pub advance: f32,
}

/// The most glyphs one sheet draws, the columns of its grid, and the
/// most outline steps one sheet holds (its SVG travels in the answer).
pub(crate) const SHEET_GLYPHS: usize = 256;
const COLUMNS: usize = 16;
const SHEET_SEGS: usize = 400_000;
/// A cell's width and height and the size its glyph is set at, in pixels.
const CELL: (f32, f32) = (60.0, 74.0);
const GLYPH_PX: f32 = 36.0;
/// The sample line's size and the sheet's margin.
const SAMPLE_PX: f32 = 44.0;
const MARGIN: f32 = 16.0;

/// A font's vertical measures, for setting its glyphs on a line.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Metrics {
    pub upem: f32,
    pub ascent: f32,
    pub descent: f32,
}

impl Metrics {
    /// Measures a font did not give or gave wrongly, made usable: an em
    /// of 1000, an ascent of 0.8 em, a descent of 0.2.
    pub fn sane(upem: f32, ascent: f32, descent: f32) -> Self {
        let upem = if upem.is_finite() && (16.0..=65536.0).contains(&upem) { upem } else { 1000.0 };
        let ok = |v: f32| v.is_finite() && v.abs() <= 4.0 * upem;
        let ascent = if ok(ascent) && ascent > 0.0 { ascent } else { 0.8 * upem };
        let descent = if ok(descent) && descent < 0.0 { descent } else { -0.2 * upem };
        Self { upem, ascent, descent }
    }
}

/// A number as SVG path data: at most one decimal, no trailing zero.
fn num(v: f32) -> String {
    let v = if v.is_finite() { v.clamp(-1e6, 1e6) } else { 0.0 };
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

/// An outline as SVG path data.
fn path_data(path: &[Seg]) -> String {
    let mut d = String::with_capacity(path.len() * 12);
    for seg in path {
        let (op, v): (char, &[f32]) = match seg {
            Seg::M(x, y) => ('M', &[*x, *y]),
            Seg::L(x, y) => ('L', &[*x, *y]),
            Seg::Q(a, b, x, y) => ('Q', &[*a, *b, *x, *y]),
            Seg::C(a, b, c, e, x, y) => ('C', &[*a, *b, *c, *e, *x, *y]),
            Seg::Z => ('Z', &[]),
        };
        d.push(op);
        d.push_str(&v.iter().map(|n| num(*n)).collect::<Vec<_>>().join(" "));
    }
    d
}

/// Text made safe inside SVG.
fn esc(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// A label that fits under a cell: its head and an ellipsis when long.
fn label(s: &str) -> String {
    if s.chars().count() <= 10 { s.to_string() } else { s.chars().take(9).chain(['…']).collect() }
}

/// A sheet of glyphs as SVG, with its width and height in pixels: the
/// `sample` glyphs set as one line (none: no line), then `cells` — a
/// label and a glyph each — in a grid, the first [`SHEET_GLYPHS`] of
/// them. Dark on white, like every drawing the readers make.
pub(crate) fn sheet(m: Metrics, sample: &[&Glyph], cells: &[(String, Glyph)]) -> (String, u32, u32) {
    let cells = &cells[..cells.len().min(SHEET_GLYPHS)];
    let width = MARGIN * 2.0 + CELL.0 * COLUMNS as f32;
    let line = (m.ascent - m.descent) / m.upem;
    let sample_h = if sample.is_empty() { 0.0 } else { SAMPLE_PX * line + MARGIN };
    let rows = cells.len().div_ceil(COLUMNS);
    let height = MARGIN * 2.0 + sample_h + rows as f32 * CELL.1;
    let mut out = String::with_capacity(1 << 16);
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\"><rect width=\"{width}\" height=\"{height}\" fill=\"#fff\"/>\
         <g fill=\"#111\">"
    ));
    let mut budget = SHEET_SEGS;
    // One glyph at `(x, y)` (its origin on the baseline), `px` to the em.
    let mut place = |out: &mut String, g: &Glyph, x: f32, y: f32, px: f32| {
        if g.path.is_empty() || g.path.len() > budget {
            return;
        }
        budget -= g.path.len();
        let s = px / m.upem;
        out.push_str(&format!(
            "<path transform=\"matrix({s:.5} 0 0 {:.5} {} {})\" d=\"{}\"/>",
            -s,
            num(x),
            num(y),
            path_data(&g.path)
        ));
    };
    if !sample.is_empty() {
        // The line is shrunk to the sheet's width when it is longer.
        let advance: f32 = sample.iter().map(|g| g.advance.max(0.0)).sum();
        let px = SAMPLE_PX.min((width - 2.0 * MARGIN) * m.upem / advance.max(1.0));
        let mut x = MARGIN;
        for g in sample {
            place(&mut out, g, x, MARGIN + SAMPLE_PX * m.ascent / m.upem, px);
            x += g.advance.max(0.0) * px / m.upem;
        }
    }
    let top = MARGIN + sample_h;
    for (i, (_, g)) in cells.iter().enumerate() {
        let (cx, cy) = (MARGIN + (i % COLUMNS) as f32 * CELL.0, top + (i / COLUMNS) as f32 * CELL.1);
        // Centred on its advance; a glyph wider than its cell is shrunk.
        let adv = g.advance.clamp(0.0, 4.0 * m.upem);
        let px = GLYPH_PX.min((CELL.0 - 6.0) * m.upem / adv.max(1.0)).min(GLYPH_PX * 0.92 / line.max(0.1));
        let x = cx + (CELL.0 - adv * px / m.upem) / 2.0;
        let y = cy + 6.0 + px * m.ascent / m.upem + (GLYPH_PX - px * line).max(0.0) / 2.0;
        place(&mut out, g, x, y, px);
    }
    out.push_str("</g><g fill=\"#777\" font-family=\"sans-serif\" font-size=\"9\" text-anchor=\"middle\">");
    for (i, (name, _)) in cells.iter().enumerate() {
        let (cx, cy) = (MARGIN + (i % COLUMNS) as f32 * CELL.0, top + (i / COLUMNS) as f32 * CELL.1);
        out.push_str(&format!(
            "<text x=\"{}\" y=\"{}\">{}</text>",
            num(cx + CELL.0 / 2.0),
            num(cy + CELL.1 - 10.0),
            esc(&label(name))
        ));
    }
    out.push_str("</g></svg>");
    (out, width as u32, height.ceil() as u32)
}

// ---- TrueType outlines ----

/// The most components one composite glyph is built of, nested or not,
/// how deep they nest, and the most points of one simple glyph.
const MAX_COMPONENTS: usize = 64;
const MAX_DEPTH: usize = 6;
const MAX_POINTS: usize = 20_000;

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn i16_at(b: &[u8], at: usize) -> Option<f32> {
    be16(b, at).map(|v| f32::from(v as i16))
}

/// A TrueType font's outlines: its `glyf` and `loca` tables (`long`:
/// `loca` holds 32-bit offsets, as `head` says).
pub(crate) struct Glyf<'a> {
    pub glyf: &'a [u8],
    pub loca: &'a [u8],
    pub long: bool,
}

impl Glyf<'_> {
    /// The bytes of glyph `gid`: empty for a glyph with no outline.
    fn data(&self, gid: usize) -> Option<&[u8]> {
        let at = |i: usize| -> Option<usize> {
            if self.long {
                let b = self.loca.get(i.checked_mul(4)?..)?.get(..4)?;
                Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
            } else {
                Some(usize::from(be16(self.loca, i.checked_mul(2)?)?) * 2)
            }
        };
        let (from, to) = (at(gid)?, at(gid.checked_add(1)?)?);
        self.glyf.get(from..to.max(from))
    }

    /// The outline of glyph `gid`, its composites put together. `None`
    /// when the glyph is not in the tables or is broken.
    pub fn outline(&self, gid: usize) -> Option<Vec<Seg>> {
        let mut out = Vec::new();
        let mut left = MAX_COMPONENTS;
        self.add(gid, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 0, &mut left, &mut out)?;
        Some(out)
    }

    /// Glyph `gid` under the transform `t` (`[a b c d dx dy]`), added to `out`.
    fn add(&self, gid: usize, t: [f32; 6], depth: usize, left: &mut usize, out: &mut Vec<Seg>) -> Option<()> {
        let g = self.data(gid)?;
        if g.is_empty() {
            return Some(());
        }
        let contours = be16(g, 0)? as i16;
        if contours >= 0 {
            return simple(g, contours as usize, t, out);
        }
        if depth >= MAX_DEPTH {
            return None;
        }
        let mut at = 10;
        loop {
            *left = left.checked_sub(1)?;
            let (flags, child) = (be16(g, at)?, usize::from(be16(g, at + 2)?));
            at += 4;
            // The arguments: two words or two bytes, an offset when the
            // flags say so (a point match otherwise: placed at the origin).
            let (dx, dy) = if flags & 1 != 0 {
                at += 4;
                (i16_at(g, at - 4)?, i16_at(g, at - 2)?)
            } else {
                at += 2;
                (f32::from(*g.get(at - 2)? as i8), f32::from(*g.get(at - 1)? as i8))
            };
            let (dx, dy) = if flags & 2 != 0 { (dx, dy) } else { (0.0, 0.0) };
            let f2 = |at: usize| i16_at(g, at).map(|v| v / 16384.0);
            let (a, b, c, d) = if flags & 0x08 != 0 {
                at += 2;
                let s = f2(at - 2)?;
                (s, 0.0, 0.0, s)
            } else if flags & 0x40 != 0 {
                at += 4;
                (f2(at - 4)?, 0.0, 0.0, f2(at - 2)?)
            } else if flags & 0x80 != 0 {
                at += 8;
                (f2(at - 8)?, f2(at - 6)?, f2(at - 4)?, f2(at - 2)?)
            } else {
                (1.0, 0.0, 0.0, 1.0)
            };
            // The child's transform, then this glyph's.
            let m = [
                a * t[0] + b * t[2],
                a * t[1] + b * t[3],
                c * t[0] + d * t[2],
                c * t[1] + d * t[3],
                dx * t[0] + dy * t[2] + t[4],
                dx * t[1] + dy * t[3] + t[5],
            ];
            // A component that is missing leaves the rest standing.
            _ = self.add(child, m, depth + 1, left, out);
            if flags & 0x20 == 0 {
                return Some(());
            }
        }
    }
}

/// A simple glyph's contours: end points, instructions, flags (with
/// repeats), then the x and the y deltas; a point off the curve is a
/// quadratic's control, and two of them in a row imply a point between.
fn simple(g: &[u8], contours: usize, t: [f32; 6], out: &mut Vec<Seg>) -> Option<()> {
    let ends: Vec<usize> = (0..contours).map(|i| be16(g, 10 + i * 2).map(usize::from)).collect::<Option<_>>()?;
    let points = ends.last().map_or(0, |e| e + 1);
    if points > MAX_POINTS {
        return None;
    }
    let mut at = 10 + contours * 2;
    at = at.checked_add(2 + usize::from(be16(g, at)?))?;
    let mut flags = Vec::with_capacity(points);
    while flags.len() < points {
        let f = *g.get(at)?;
        at += 1;
        let repeat = if f & 8 != 0 {
            at += 1;
            usize::from(*g.get(at - 1)?)
        } else {
            0
        };
        flags.extend(std::iter::repeat_n(f, (repeat + 1).min(points - flags.len())));
    }
    // One axis' coordinates: a byte with its sign in the flags, a word,
    // or the same as the last point.
    let mut axis = |short: u8, same: u8| -> Option<Vec<f32>> {
        let mut v = 0f32;
        flags
            .iter()
            .map(|f| {
                if f & short != 0 {
                    let d = f32::from(*g.get(at)?);
                    at += 1;
                    v += if f & same != 0 { d } else { -d };
                } else if f & same == 0 {
                    v += i16_at(g, at)?;
                    at += 2;
                }
                Some(v)
            })
            .collect()
    };
    let xs = axis(2, 16)?;
    let ys = axis(4, 32)?;
    let pt = |i: usize| (xs[i] * t[0] + ys[i] * t[2] + t[4], xs[i] * t[1] + ys[i] * t[3] + t[5], flags[i] & 1 != 0);
    let mid = |a: (f32, f32, bool), b: (f32, f32, bool)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, true);
    let mut start = 0;
    for end in ends {
        if end < start || end >= points {
            return None;
        }
        let n = end - start + 1;
        let p = |i: usize| pt(start + i % n);
        // Begin on a point of the curve: the first one, or between two controls.
        let first = (0..n).find(|i| p(*i).2);
        let (origin, base) = match first {
            Some(i) => (p(i), i),
            None => (mid(p(n - 1), p(0)), n - 1),
        };
        out.push(Seg::M(origin.0, origin.1));
        let mut ctrl: Option<(f32, f32, bool)> = None;
        for k in 1..=n {
            let q = if k == n && first.is_none() { origin } else { p(base + k) };
            match (ctrl, q.2) {
                (None, true) => out.push(Seg::L(q.0, q.1)),
                (None, false) => ctrl = Some(q),
                (Some(c), true) => {
                    out.push(Seg::Q(c.0, c.1, q.0, q.1));
                    ctrl = None;
                }
                (Some(c), false) => {
                    let m = mid(c, q);
                    out.push(Seg::Q(c.0, c.1, m.0, m.1));
                    ctrl = Some(q);
                }
            }
        }
        if let Some(c) = ctrl {
            out.push(Seg::Q(c.0, c.1, origin.0, origin.1));
        }
        out.push(Seg::Z);
        start = end + 1;
    }
    Some(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A simple glyph: a triangle whose third point is off the curve.
    pub(crate) fn triangle() -> Vec<u8> {
        let mut g = vec![0, 1, 0, 0, 0, 0, 0, 100, 0, 100, 0, 2, 0, 0];
        // Flags: on (x and y words), on, off; then x deltas, y deltas.
        g.extend([1, 1, 0]);
        for v in [0i16, 100, -50, 0, 0, 100] {
            g.extend(v.to_be_bytes());
        }
        g
    }

    #[test]
    fn a_simple_glyph_and_a_composite_become_outlines() {
        let tri = triangle();
        // Glyph 1 is glyph 0 moved by (10, 20) and halved.
        let mut comp = vec![0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0];
        comp.extend([0x00, 0x0b, 0, 0, 0, 10, 0, 20, 0x20, 0x00]);
        let glyf = [tri.clone(), comp.clone()].concat();
        let loca: Vec<u8> =
            [0u32, tri.len() as u32, (tri.len() + comp.len()) as u32].iter().flat_map(|v| v.to_be_bytes()).collect();
        let font = Glyf { glyf: &glyf, loca: &loca, long: true };
        let a = font.outline(0).unwrap();
        assert_eq!(a, [Seg::M(0.0, 0.0), Seg::L(100.0, 0.0), Seg::Q(50.0, 100.0, 0.0, 0.0), Seg::Z]);
        let b = font.outline(1).unwrap();
        assert_eq!(b, [Seg::M(10.0, 20.0), Seg::L(60.0, 20.0), Seg::Q(35.0, 70.0, 10.0, 20.0), Seg::Z]);
        assert!(font.outline(2).is_none(), "a glyph past the table");
        // Cut anywhere: less or nothing, never a panic.
        for cut in 0..glyf.len() {
            let font = Glyf { glyf: &glyf[..cut], loca: &loca, long: true };
            font.outline(0);
            font.outline(1);
        }
        // A composite of itself ends at the depth cap.
        let mut own = vec![0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0];
        own.extend([0x00, 0x23, 0, 0, 0, 0, 0, 0, 0x00, 0x03, 0, 0, 0, 0, 0, 0]);
        let loca: Vec<u8> = [0u32, own.len() as u32].iter().flat_map(|v| v.to_be_bytes()).collect();
        Glyf { glyf: &own, loca: &loca, long: true }.outline(0);
    }

    #[test]
    fn a_sheet_is_svg_with_a_line_and_a_grid() {
        let g = Glyph { path: vec![Seg::M(0.0, 0.0), Seg::L(500.0, 700.5), Seg::Z], advance: 600.0 };
        let cells: Vec<(String, Glyph)> = (0..300).map(|i| (format!("a<{i}>&verylongname"), g.clone())).collect();
        let (svg, w, h) = sheet(Metrics::sane(1000.0, 800.0, -200.0), &[&g, &g], &cells);
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
        assert_eq!(svg.matches("<path").count(), 2 + SHEET_GLYPHS, "the line, then the first 256 cells");
        assert!(svg.contains("M0 0L500 700.5Z") && svg.contains("a&lt;0&gt;&amp;very…"), "{}", &svg[..600]);
        assert!(w == 992 && h > 1000, "{w}x{h}");
        // Measures that lie are replaced; numbers that are not are zero.
        let m = Metrics::sane(0.0, f32::NAN, 9e9);
        assert_eq!((m.upem, m.ascent, m.descent), (1000.0, 800.0, -200.0));
        assert_eq!((num(f32::NAN), num(1.25), num(-3.0)), ("0".to_string(), "1.2".to_string(), "-3".to_string()));
    }
}
