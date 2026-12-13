//! A molecule drawn as a chemist draws it: a skeletal formula. Carbons
//! are the corners of the lines, hetero atoms are written with the
//! hydrogens they carry, double and triple bonds are parallel lines, an
//! aromatic bond a solid and a dashed one, a charge a small sign.
//!
//! Flat coordinates are drawn as they are; a 3D structure is laid on
//! the plane it spreads widest in. Hydrogens bound to one heavy atom
//! fold into that atom's label (or vanish, on a carbon).

use crate::chem::Mol;
use crate::plot::esc;

/// Pixels a typical bond is drawn at, and the label's font size.
const BOND: f64 = 42.0;
const FONT: f64 = 16.0;
/// The longest side of a drawing.
const SIDE: f64 = 1000.0;

/// The element's colour, as molecular viewers use (dark enough on white).
fn color(el: &str) -> &'static str {
    match el {
        "O" => "#d32f2f",
        "N" => "#1a56c4",
        "S" => "#a67c00",
        "P" => "#d9730d",
        "F" | "Cl" => "#1b8a3a",
        "Br" => "#8d3b1f",
        "I" => "#6a1b9a",
        _ => "#222",
    }
}

/// The two directions a cloud of positions spreads widest in.
pub(crate) fn plane(points: &[[f64; 3]]) -> ([f64; 3], [f64; 3]) {
    let n = points.len().max(1) as f64;
    let mean = [0, 1, 2].map(|k| points.iter().map(|p| p[k]).sum::<f64>() / n);
    let mut c = [[0.0f64; 3]; 3];
    for p in points {
        for i in 0..3 {
            for j in 0..3 {
                c[i][j] += (p[i] - mean[i]) * (p[j] - mean[j]);
            }
        }
    }
    let mul = |c: &[[f64; 3]; 3], v: [f64; 3]| [0, 1, 2].map(|i| c[i][0] * v[0] + c[i][1] * v[1] + c[i][2] * v[2]);
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let unit = |v: [f64; 3]| {
        let l = dot(v, v).sqrt();
        (l > 1e-12).then(|| v.map(|x| x / l))
    };
    // The leading direction by power iteration; `None` when nothing spreads.
    let lead = |c: &[[f64; 3]; 3], start: [f64; 3]| {
        let mut v = start;
        for _ in 0..60 {
            v = unit(mul(c, v))?;
        }
        Some(v)
    };
    let v1 = lead(&c, [0.62, 0.55, 0.56]).unwrap_or([1.0, 0.0, 0.0]);
    let l1 = dot(v1, mul(&c, v1));
    let mut d = c;
    for i in 0..3 {
        for j in 0..3 {
            d[i][j] -= l1 * v1[i] * v1[j];
        }
    }
    // The second, kept square to the first; any square direction when the
    // molecule is a line.
    let square = |v: [f64; 3]| {
        let k = dot(v, v1);
        unit([v[0] - k * v1[0], v[1] - k * v1[1], v[2] - k * v1[2]])
    };
    let v2 = lead(&d, [0.3, -0.7, 0.64])
        .and_then(square)
        .or_else(|| square([0.0, 1.0, 0.0]))
        .or_else(|| square([0.0, 0.0, 1.0]))
        .unwrap_or([0.0, 1.0, 0.0]);
    (v1, v2)
}

/// One label's pieces: `(text, small)` — small ones are a count below
/// the line or a charge above it.
struct Label {
    /// Written before the element (hydrogens of an atom whose bonds leave to the right).
    before: String,
    before_count: String,
    el: String,
    after: String,
    after_count: String,
    charge: String,
}

impl Label {
    fn width(&self) -> f64 {
        let big =
            (self.before.chars().count() + self.el.chars().count() + self.after.chars().count()) as f64 * FONT * 0.62;
        let small =
            (self.before_count.len() + self.after_count.len() + self.charge.chars().count()) as f64 * FONT * 0.42;
        big + small
    }
}

/// The molecule as an SVG with its pixel size; `None` when its atoms
/// have no coordinates to draw from.
pub(crate) fn draw(mol: &Mol) -> Option<(String, u32, u32)> {
    let n = mol.atoms.len();
    if n == 0 || mol.atoms.iter().any(|a| a.p.iter().any(|v| !v.is_finite())) {
        return None;
    }
    let first = mol.atoms[0].p;
    if n > 1 && mol.atoms.iter().all(|a| a.p == first) {
        return None;
    }
    let bonds: Vec<_> = mol.bonds.iter().filter(|b| b.a < n && b.b < n && b.a != b.b).collect();
    let mut degree = vec![0usize; n];
    for b in &bonds {
        degree[b.a] += 1;
        degree[b.b] += 1;
    }
    // Hydrogens on one heavy atom fold into it.
    let mut hidden = vec![false; n];
    let mut hydrogens = mol.implicit_h();
    hydrogens.resize(n, 0);
    for b in &bonds {
        for (h, heavy) in [(b.a, b.b), (b.b, b.a)] {
            let is_h = |i: usize| matches!(mol.atoms[i].el.as_str(), "H" | "D" | "T");
            if is_h(h) && degree[h] == 1 && !is_h(heavy) && mol.atoms[h].charge == 0 && !hidden[h] {
                hidden[h] = true;
                hydrogens[heavy] += 1;
            }
        }
    }
    let shown: Vec<_> = bonds.iter().filter(|b| !hidden[b.a] && !hidden[b.b]).collect();
    let mut links = vec![0usize; n];
    for b in &shown {
        links[b.a] += 1;
        links[b.b] += 1;
    }

    // Onto the page: flat as it is, 3D on its widest plane; y grows down.
    let flat = mol.atoms.iter().all(|a| a.p[2].abs() < 1e-6);
    let xy: Vec<(f64, f64)> = if flat {
        mol.atoms.iter().map(|a| (a.p[0], -a.p[1])).collect()
    } else {
        let kept: Vec<[f64; 3]> = mol.atoms.iter().zip(&hidden).filter(|(_, h)| !**h).map(|(a, _)| a.p).collect();
        let (u, v) = plane(&kept);
        let on = |p: [f64; 3], d: [f64; 3]| p[0] * d[0] + p[1] * d[1] + p[2] * d[2];
        mol.atoms.iter().map(|a| (on(a.p, u), -on(a.p, v))).collect()
    };
    let visible: Vec<usize> = (0..n).filter(|i| !hidden[*i]).collect();
    let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for i in &visible {
        (x0, y0, x1, y1) = (x0.min(xy[*i].0), y0.min(xy[*i].1), x1.max(xy[*i].0), y1.max(xy[*i].1));
    }
    // A typical bond is `BOND` pixels; without bonds, the atoms keep a small page.
    let mut lengths: Vec<f64> = shown
        .iter()
        .map(|b| ((xy[b.a].0 - xy[b.b].0).powi(2) + (xy[b.a].1 - xy[b.b].1).powi(2)).sqrt())
        .filter(|l| *l > 1e-9)
        .collect();
    lengths.sort_unstable_by(f64::total_cmp);
    let span = (x1 - x0).max(y1 - y0);
    let mut scale = match lengths.get(lengths.len() / 2) {
        Some(median) => BOND / median,
        None if span > 1e-9 => 180.0 / span,
        None => 1.0,
    };
    let margin = 44.0;
    if span * scale > SIDE - 2.0 * margin {
        scale = (SIDE - 2.0 * margin) / span;
    }
    // The page fits what is drawn: a lone atom gets a small one.
    let (w, h) = (((x1 - x0) * scale + 2.0 * margin).max(120.0), ((y1 - y0) * scale + 2.0 * margin).max(90.0));
    // Centred on the page.
    let (ox, oy) = ((w - (x1 - x0) * scale) / 2.0, (h - (y1 - y0) * scale) / 2.0);
    let at = |i: usize| (ox + (xy[i].0 - x0) * scale, oy + (xy[i].1 - y0) * scale);
    // Small drawings keep their line weight; crowded ones thin it.
    // With no bond drawn there is nothing to crowd: labels at full size.
    let weight = if lengths.is_empty() { 1.0 } else { scale / BOND };
    let stroke = (weight * 1.8).clamp(0.6, 1.8);
    let font = (FONT * weight.clamp(0.45, 1.0)).max(7.0);

    // The labels: every hetero atom, and a carbon with no bond drawn.
    let label = |i: usize| -> Option<Label> {
        let a = &mol.atoms[i];
        if a.el == "C" && links[i] > 0 && a.charge == 0 {
            return None;
        }
        let count = hydrogens[i];
        let (hs, hn) = match count {
            0 => (String::new(), String::new()),
            1 => ("H".to_string(), String::new()),
            k => ("H".to_string(), k.to_string()),
        };
        // Hydrogens go on the side the bonds do not leave from.
        let (px, _) = at(i);
        let pull: f64 = shown
            .iter()
            .filter_map(|b| {
                if b.a == i {
                    Some(b.b)
                } else if b.b == i {
                    Some(b.a)
                } else {
                    None
                }
            })
            .map(|j| at(j).0 - px)
            .sum();
        let left = pull > 1.0;
        let charge = match a.charge {
            0 => String::new(),
            1 => "+".into(),
            -1 => "−".into(),
            q if q > 0 => format!("{q}+"),
            q => format!("{}−", -q),
        };
        let (before, before_count, after, after_count) =
            if left { (hs, hn, String::new(), String::new()) } else { (String::new(), String::new(), hs, hn) };
        Some(Label { before, before_count, el: a.el.clone(), after, after_count, charge })
    };
    let labels: Vec<Option<Label>> = (0..n).map(|i| if hidden[i] { None } else { label(i) }).collect();

    let mut o = String::with_capacity(512 + shown.len() * 160 + n * 80);
    o.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{h:.0}\" viewBox=\"0 0 {w:.0} {h:.0}\" \
         font-family=\"sans-serif\" font-size=\"{font:.1}\"><rect width=\"{w:.0}\" height=\"{h:.0}\" fill=\"#fff\"/>\
         <g stroke=\"#222\" stroke-width=\"{stroke:.2}\" stroke-linecap=\"round\">"
    ));
    let gap = font * 0.62;
    for b in &shown {
        let ((ax, ay), (bx, by)) = (at(b.a), at(b.b));
        let (dx, dy) = (bx - ax, by - ay);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-6 {
            continue;
        }
        let (ux, uy) = (dx / len, dy / len);
        // A bond stops short of a label, so the letters stay clear.
        let trim = |i: usize| if labels[i].is_some() { gap.min(len * 0.3) } else { 0.0 };
        let (ax, ay, bx, by) = (ax + ux * trim(b.a), ay + uy * trim(b.a), bx - ux * trim(b.b), by - uy * trim(b.b));
        let (nx, ny) = (-uy, ux);
        let off = (font * 0.17).max(1.4);
        let line = |o: &mut String, k: f64, dashed: bool| {
            o.push_str(&format!(
                "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\"{}/>",
                ax + nx * k,
                ay + ny * k,
                bx + nx * k,
                by + ny * k,
                if dashed { " stroke-dasharray=\"3 3\"" } else { "" }
            ));
        };
        match (b.order, b.stereo) {
            (2, _) => {
                line(&mut o, off, false);
                line(&mut o, -off, false);
            }
            (3, _) => {
                line(&mut o, 0.0, false);
                line(&mut o, off * 1.9, false);
                line(&mut o, -off * 1.9, false);
            }
            (4, _) => {
                line(&mut o, off, false);
                line(&mut o, -off, true);
            }
            // A wedge widens toward the reader; a hashed one is bars across it.
            (_, 1) => o.push_str(&format!(
                "<polygon fill=\"#222\" stroke=\"none\" points=\"{ax:.1},{ay:.1} {:.1},{:.1} {:.1},{:.1}\"/>",
                bx + nx * off * 1.6,
                by + ny * off * 1.6,
                bx - nx * off * 1.6,
                by - ny * off * 1.6
            )),
            (_, 6) => {
                o.push_str("<path fill=\"none\" d=\"");
                for s in 1..=6 {
                    let t = f64::from(s) / 6.0;
                    let (cx, cy, half) = (ax + (bx - ax) * t, ay + (by - ay) * t, off * 1.6 * t);
                    o.push_str(&format!(
                        "M{:.1} {:.1}L{:.1} {:.1}",
                        cx + nx * half,
                        cy + ny * half,
                        cx - nx * half,
                        cy - ny * half
                    ));
                }
                o.push_str("\"/>");
            }
            _ => line(&mut o, 0.0, false),
        }
    }
    o.push_str("</g>");
    for (i, l) in labels.iter().enumerate() {
        let Some(l) = l else { continue };
        let (x, y) = at(i);
        // The element's own letters are centred on the atom.
        let el_w = l.el.chars().count() as f64 * font * 0.62;
        let before_w = l.before.chars().count() as f64 * font * 0.62 + l.before_count.len() as f64 * font * 0.42;
        let start = x - el_w / 2.0 - before_w;
        let width = l.width() / FONT * font;
        let small = font * 0.7;
        o.push_str(&format!(
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"#fff\"/>\
             <text x=\"{start:.1}\" y=\"{:.1}\" fill=\"{}\" font-weight=\"bold\">",
            start - 1.0,
            y - font * 0.55,
            width + 2.0,
            font * 1.1,
            y + font * 0.36,
            color(&l.el)
        ));
        // A count sits below the line and a charge above it: the piece
        // after either comes back to the line.
        let mut shift = 0.0;
        let mut piece = |o: &mut String, text: &str, dy: f64, size: Option<f64>| {
            if text.is_empty() {
                return;
            }
            let back = dy - shift;
            shift = dy;
            o.push_str("<tspan");
            if back != 0.0 {
                o.push_str(&format!(" dy=\"{back:.1}\""));
            }
            if let Some(s) = size {
                o.push_str(&format!(" font-size=\"{s:.1}\""));
            }
            o.push_str(&format!(">{}</tspan>", esc(text)));
        };
        piece(&mut o, &l.before, 0.0, None);
        piece(&mut o, &l.before_count, font * 0.25, Some(small));
        piece(&mut o, &l.el, 0.0, None);
        piece(&mut o, &l.after, 0.0, None);
        piece(&mut o, &l.after_count, font * 0.25, Some(small));
        piece(&mut o, &l.charge, -font * 0.45, Some(small));
        o.push_str("</text>");
    }
    o.push_str("</svg>");
    Some((o, w.round() as u32, h.round() as u32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chem::{Atom, Bond};

    fn atom(el: &str, p: [f64; 3]) -> Atom {
        Atom { el: el.into(), p, ..Atom::default() }
    }

    #[test]
    fn a_tilted_ring_is_laid_flat_on_its_own_plane() {
        // A hexagon in the plane x = z: on the page its six bonds are equal.
        let ring: Vec<Atom> = (0..6)
            .map(|k| {
                let t = f64::from(k) * std::f64::consts::FRAC_PI_3;
                atom(
                    "C",
                    [t.cos() * std::f64::consts::FRAC_1_SQRT_2, t.sin(), t.cos() * std::f64::consts::FRAC_1_SQRT_2],
                )
            })
            .collect();
        let bonds = (0..6).map(|k| Bond { a: k, b: (k + 1) % 6, order: 4, stereo: 0 }).collect();
        let (svg, w, h) = draw(&Mol { name: String::new(), atoms: ring, bonds, implicit: true }).unwrap();
        assert_eq!(svg.matches("<line").count(), 12);
        assert_eq!(svg.matches("stroke-dasharray").count(), 6);
        // A regular hexagon of 42 px bonds is 84 across its corners and 73
        // across its sides, however it is turned in its plane.
        assert!((160..=173).contains(&w) && (160..=173).contains(&h), "{w}×{h}");
    }

    #[test]
    fn atoms_with_nowhere_to_stand_are_not_drawn() {
        let same = vec![atom("C", [0.0; 3]), atom("O", [0.0; 3])];
        assert!(draw(&Mol { atoms: same, ..Mol::default() }).is_none());
        assert!(draw(&Mol::default()).is_none());
        let nan = vec![atom("C", [f64::NAN, 0.0, 0.0])];
        assert!(draw(&Mol { atoms: nan, ..Mol::default() }).is_none());
        // A bond that names no atom is passed over; a lone atom is its label.
        let one = Mol {
            atoms: vec![atom("Na", [1.0, 2.0, 0.0])],
            bonds: vec![Bond { a: 0, b: 9, order: 1, stereo: 0 }],
            ..Mol::default()
        };
        let (svg, ..) = draw(&one).unwrap();
        assert!(svg.contains(">Na<") && !svg.contains("<line"));
    }
}
