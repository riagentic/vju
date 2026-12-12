//! Electronics design: a Gerber layer and an Excellon drill file drawn
//! as the plotter and the drill would make them.

use crate::cad;
use crate::draw2d::{self, Sheet, Style};
use crate::render3d::length;
use crate::schema::Doc;
use crate::util;
use std::collections::HashMap;

/// The formats this module reads.
pub const IDS: &[&str] = &["gerber", "excellon", "kicadpcb", "kicadmod", "gds"];

/// Read one of [`IDS`].
pub fn read_as(id: &str, doc: Doc, bytes: &[u8], path: &std::path::Path) -> Doc {
    match id {
        "gerber" => gerber(doc, bytes, path),
        "kicadpcb" => kicad_pcb(doc, bytes, false),
        "kicadmod" => kicad_pcb(doc, bytes, true),
        "gds" => gds(doc, bytes),
        _ => excellon(doc, bytes),
    }
}

/// The colour of a board's bare paper: masks and copper read on dark.
const BOARD: u32 = 0x101418;

/// The letters of a statement with their numbers as written:
/// `X1000Y-20D01` is `[('X', "1000"), ('Y', "-20"), ('D', "01")]`.
fn letters(s: &str) -> Vec<(char, &str)> {
    let mut out = Vec::new();
    let mut at = 0;
    let b = s.as_bytes();
    while at < b.len() {
        if b[at].is_ascii_alphabetic() {
            let from = at + 1;
            let mut end = from;
            while end < b.len() && (b[end].is_ascii_digit() || matches!(b[end], b'.' | b'-' | b'+')) {
                end += 1;
            }
            out.push((b[at].to_ascii_uppercase() as char, &s[from..end]));
            at = end;
        } else {
            at += 1;
        }
    }
    out
}

/// The points of an arc from `from` to `to` about `c`, clockwise or
/// not; the same point twice is a whole circle when `whole` allows it.
fn arc(from: [f64; 2], to: [f64; 2], c: [f64; 2], clockwise: bool, whole: bool) -> Vec<[f64; 2]> {
    let r = (from[0] - c[0]).hypot(from[1] - c[1]);
    let a0 = (from[1] - c[1]).atan2(from[0] - c[0]);
    let a1 = (to[1] - c[1]).atan2(to[0] - c[0]);
    let tau = std::f64::consts::TAU;
    let mut sweep = if clockwise { -(a0 - a1).rem_euclid(tau) } else { (a1 - a0).rem_euclid(tau) };
    if sweep.abs() < 1e-12 && whole {
        sweep = if clockwise { -tau } else { tau };
    }
    let steps = ((sweep.abs() / 0.1).ceil() as usize).clamp(1, 90);
    let mut out: Vec<[f64; 2]> = (0..=steps)
        .map(|k| {
            let a = a0 + sweep * k as f64 / steps as f64;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect();
    out[steps] = to;
    out
}

// ---- Gerber ----

/// An aperture: the shape a flash leaves and a draw drags.
#[derive(Clone)]
enum Aperture {
    Circle(f64),
    Rect(f64, f64),
    Obround(f64, f64),
    /// Diameter, corners, rotation in degrees.
    Polygon(f64, usize, f64),
    /// A macro's statements and the numbers given to it.
    Macro(Vec<String>, Vec<f64>),
}

/// A macro's arithmetic: numbers, `$n` variables, `+ - x /`, brackets.
fn evaluate(expr: &str, vars: &HashMap<u32, f64>) -> f64 {
    fn factor(b: &[u8], at: &mut usize, vars: &HashMap<u32, f64>, depth: usize) -> f64 {
        while b.get(*at) == Some(&b' ') {
            *at += 1;
        }
        match b.get(*at) {
            Some(b'-') => {
                *at += 1;
                -factor(b, at, vars, depth)
            }
            Some(b'+') => {
                *at += 1;
                factor(b, at, vars, depth)
            }
            Some(b'(') if depth < 32 => {
                *at += 1;
                let v = sum(b, at, vars, depth + 1);
                *at += usize::from(b.get(*at) == Some(&b')'));
                v
            }
            Some(b'$') => {
                let from = *at + 1;
                *at = from + b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
                std::str::from_utf8(&b[from..*at])
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .and_then(|n: u32| vars.get(&n))
                    .copied()
                    .unwrap_or(0.0)
            }
            _ => {
                let from = *at;
                *at += b[from..].iter().take_while(|c| c.is_ascii_digit() || **c == b'.').count();
                std::str::from_utf8(&b[from..*at]).ok().and_then(|n| n.parse().ok()).unwrap_or(0.0)
            }
        }
    }
    fn product(b: &[u8], at: &mut usize, vars: &HashMap<u32, f64>, depth: usize) -> f64 {
        let mut v = factor(b, at, vars, depth);
        while let Some(op) = b.get(*at).filter(|c| matches!(c, b'x' | b'X' | b'/')) {
            *at += 1;
            let rhs = factor(b, at, vars, depth);
            v = if *op == b'/' { v / rhs } else { v * rhs };
        }
        v
    }
    fn sum(b: &[u8], at: &mut usize, vars: &HashMap<u32, f64>, depth: usize) -> f64 {
        let mut v = product(b, at, vars, depth);
        while let Some(op) = b.get(*at).filter(|c| matches!(c, b'+' | b'-')) {
            *at += 1;
            let rhs = product(b, at, vars, depth);
            v = if *op == b'-' { v - rhs } else { v + rhs };
        }
        v
    }
    let clean: Vec<u8> = expr.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    sum(&clean, &mut 0, vars, 0)
}

/// What a walk through a Gerber file keeps.
struct Plot {
    sheet: Sheet,
    ink: u32,
    draws: usize,
    flashes: usize,
    regions: usize,
}

impl Plot {
    fn fill(&self, dark: bool) -> Style {
        Style::fill(if dark { self.ink } else { BOARD })
    }

    /// The aperture's shape left at `at`.
    fn flash(&mut self, a: &Aperture, at: [f64; 2], dark: bool) {
        let fill = self.fill(dark);
        let ngon = |d: f64, n: usize, rot: f64, c: [f64; 2]| -> Vec<[f64; 2]> {
            (0..n)
                .map(|k| (rot.to_radians() + std::f64::consts::TAU * k as f64 / n as f64).sin_cos())
                .map(|(sin, cos)| [c[0] + d / 2.0 * cos, c[1] + d / 2.0 * sin])
                .collect()
        };
        match a {
            Aperture::Circle(d) => self.sheet.circle(at, d / 2.0, fill),
            Aperture::Rect(w, h) => {
                let (x, y) = (w / 2.0, h / 2.0);
                self.sheet.poly(
                    &[[at[0] - x, at[1] - y], [at[0] + x, at[1] - y], [at[0] + x, at[1] + y], [at[0] - x, at[1] + y]],
                    true,
                    fill,
                )
            }
            // A line as long as the difference of its sides, round-ended.
            Aperture::Obround(w, h) => {
                let (dx, dy) = if w > h { ((w - h) / 2.0, 0.0) } else { (0.0, (h - w) / 2.0) };
                let ink = fill.fill.unwrap_or(self.ink);
                self.sheet.line([at[0] - dx, at[1] - dy], [at[0] + dx, at[1] + dy], Style::wide(ink, w.min(*h)));
                self.sheet.circle(at, w.min(*h) / 2.0, fill);
            }
            Aperture::Polygon(d, n, rot) => self.sheet.poly(&ngon(*d, (*n).clamp(3, 12), *rot, at), true, fill),
            Aperture::Macro(body, params) => {
                let mut vars: HashMap<u32, f64> = params.iter().enumerate().map(|(i, v)| (i as u32 + 1, *v)).collect();
                for statement in body.iter().take(200) {
                    // `$4=$1x2` sets a variable; `0 …` is a comment.
                    if let Some((name, expr)) = statement.strip_prefix('$').and_then(|s| s.split_once('=')) {
                        let v = evaluate(expr, &vars);
                        vars.insert(name.trim().parse().unwrap_or(0), v);
                        continue;
                    }
                    let v: Vec<f64> = statement.split(',').map(|e| evaluate(e, &vars)).collect();
                    let code = v.first().map_or(0, |c| *c as i64);
                    // Every primitive turns about the macro's origin by
                    // its last number, then lands on the flash.
                    let turn = |p: [f64; 2], deg: f64| {
                        let (sin, cos) = deg.to_radians().sin_cos();
                        [at[0] + p[0] * cos - p[1] * sin, at[1] + p[0] * sin + p[1] * cos]
                    };
                    let style = |exposure: f64| self.fill(dark == (exposure != 0.0));
                    match (code, v.len()) {
                        (1, 5..) => self.sheet.circle(
                            turn([v[3], v[4]], v.get(5).copied().unwrap_or(0.0)),
                            v[2] / 2.0,
                            style(v[1]),
                        ),
                        (20 | 2, 8..) => {
                            let (dx, dy) = (v[5] - v[3], v[6] - v[4]);
                            let len = dx.hypot(dy).max(1e-300);
                            let (nx, ny) = (-dy / len * v[2] / 2.0, dx / len * v[2] / 2.0);
                            let pts = [
                                [v[3] + nx, v[4] + ny],
                                [v[5] + nx, v[6] + ny],
                                [v[5] - nx, v[6] - ny],
                                [v[3] - nx, v[4] - ny],
                            ];
                            self.sheet.poly(&pts.map(|p| turn(p, v[7])), true, style(v[1]));
                        }
                        (21, 7..) => {
                            let (x, y) = (v[2] / 2.0, v[3] / 2.0);
                            let pts = [
                                [v[4] - x, v[5] - y],
                                [v[4] + x, v[5] - y],
                                [v[4] + x, v[5] + y],
                                [v[4] - x, v[5] + y],
                            ];
                            self.sheet.poly(&pts.map(|p| turn(p, v[6])), true, style(v[1]));
                        }
                        (4, 5..) => {
                            let n = (v[2].max(0.0) as usize + 1).min((v.len() - 3) / 2);
                            let rot = v.get(3 + 2 * n).copied().unwrap_or(0.0);
                            let pts: Vec<[f64; 2]> = (0..n).map(|k| turn([v[3 + 2 * k], v[4 + 2 * k]], rot)).collect();
                            self.sheet.poly(&pts, true, style(v[1]));
                        }
                        (5, 6..) => {
                            let rot = v.get(6).copied().unwrap_or(0.0);
                            let pts: Vec<[f64; 2]> = ngon(v[5], (v[2].max(3.0) as usize).min(12), 0.0, [v[3], v[4]])
                                .iter()
                                .map(|p| turn(*p, rot))
                                .collect();
                            self.sheet.poly(&pts, true, style(v[1]));
                        }
                        // A thermal, as the ring it is cut from.
                        (7, 5..) => {
                            let c = turn([v[1], v[2]], 0.0);
                            let ring = |d: f64| draw2d::arc_points(c, d / 2.0, 0.0, 360.0);
                            self.sheet.rings(&[ring(v[3]), ring(v[4])], self.fill(dark));
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// The aperture dragged along `path`.
    fn draw(&mut self, a: &Aperture, path: &[[f64; 2]], dark: bool) {
        let width = match a {
            Aperture::Circle(d) | Aperture::Polygon(d, ..) => *d,
            Aperture::Rect(w, h) | Aperture::Obround(w, h) => w.min(*h),
            Aperture::Macro(..) => 0.0,
        };
        let ink = if dark { self.ink } else { BOARD };
        match path {
            [a, b] => self.sheet.line(*a, *b, Style::wide(ink, width)),
            _ => self.sheet.poly(path, false, Style::wide(ink, width)),
        }
    }
}

/// What a layer is for, from its X2 file function or its extension, and
/// the colour it is drawn in.
fn layer_look(function: &str) -> u32 {
    let f = function.to_ascii_lowercase();
    match () {
        _ if f.contains("copper") => 0xd9833b,
        _ if f.contains("soldermask") || f.contains("mask") => 0x43a047,
        _ if f.contains("legend") || f.contains("silk") => 0xf5f5f5,
        _ if f.contains("paste") => 0xb0bec5,
        _ if f.contains("profile") || f.contains("outline") || f.contains("keep-out") => 0xfdd835,
        _ => 0xd9833b,
    }
}

/// A Gerber layer (RS-274X): its draws, flashes and regions made with
/// its apertures, in the units and number format it states.
fn gerber(doc: Doc, b: &[u8], path: &std::path::Path) -> Doc {
    let (text, _) = util::decode(b);
    // Statements end with `*`; those between `%` are the extended ones.
    let mut statements: Vec<(bool, &str)> = Vec::new();
    let mut extended = false;
    for part in text.split_inclusive(['*', '%']) {
        let body = part.trim_end_matches(['*', '%']).trim();
        if !body.is_empty() {
            statements.push((extended, body));
        }
        if part.ends_with('%') {
            extended = !extended;
        }
    }
    let (mut unit, mut digits, mut trailing) = ("", (2usize, 4usize), false);
    let mut apertures: HashMap<u32, Aperture> = HashMap::new();
    let mut macros: HashMap<String, Vec<String>> = HashMap::new();
    let mut open_macro: Option<String> = None;
    let mut attrs: Vec<(String, String)> = Vec::new();
    let (mut function, mut repeats) = (String::new(), 0usize);
    // The first pass reads the settings, so the ink is known.
    for (ext, s) in statements.iter().filter(|s| s.0) {
        let _ = ext;
        if let Some(rest) = s.strip_prefix("TF.") {
            let (k, v) = rest.split_once(',').unwrap_or((rest, ""));
            if k == "FileFunction" {
                function = v.replace(',', " ");
            }
            if attrs.len() < 12 {
                attrs.push((k.to_string(), v.replace(',', " ")));
            }
        }
    }
    let guessed = function.is_empty();
    if guessed {
        function = match path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
            Some("gtl") => "Copper Top",
            Some("gbl") => "Copper Bottom",
            Some("g1" | "g2" | "g3" | "g4") => "Copper Inner",
            Some("gto") => "Legend Top",
            Some("gbo") => "Legend Bottom",
            Some("gts") => "Soldermask Top",
            Some("gbs") => "Soldermask Bottom",
            Some("gtp") => "Paste Top",
            Some("gbp") => "Paste Bottom",
            Some("gko" | "gm1" | "gml") => "Profile",
            _ => "",
        }
        .to_string();
    }
    let mut plot = Plot { sheet: Sheet::new(BOARD), ink: layer_look(&function), draws: 0, flashes: 0, regions: 0 };
    let (mut pos, mut mode, mut multi, mut dark) = ([0f64; 2], 1u32, true, true);
    let mut current: Option<u32> = None;
    let mut region: Option<Vec<Vec<[f64; 2]>>> = None;
    let mut deprecated = false;
    for (ext, s) in &statements {
        if *ext {
            // A macro's body is every statement after its name, to the `%`.
            if let Some(name) = s.strip_prefix("AM") {
                open_macro = Some(name.to_string());
                macros.insert(name.to_string(), Vec::new());
                continue;
            }
            // Its statements begin with a number or a `$`; `0 …` is a
            // comment.
            if let Some(body) = open_macro
                .as_ref()
                .and_then(|m| macros.get_mut(m))
                .filter(|_| s.starts_with(|c: char| c.is_ascii_digit() || c == '$'))
            {
                if body.len() < 500 && !s.starts_with("0 ") && *s != "0" {
                    body.push(s.to_string());
                }
                continue;
            }
            open_macro = None;
            if let Some(f) = s.strip_prefix("FS") {
                trailing = f.starts_with('T');
                if let Some(d) = letters(f).iter().find(|l| l.0 == 'X').filter(|l| l.1.len() == 2) {
                    digits = (usize::from(d.1.as_bytes()[0] - b'0'), usize::from(d.1.as_bytes()[1] - b'0').min(9));
                }
            } else if let Some(m) = s.strip_prefix("MO") {
                unit = if m.starts_with("IN") { "in" } else { "mm" };
            } else if let Some(def) = s.strip_prefix("ADD") {
                let end = def.find(|c: char| !c.is_ascii_digit()).unwrap_or(def.len());
                let (code, rest) = (def[..end].parse::<u32>().unwrap_or(0), &def[end..]);
                let (name, params) = rest.split_once(',').unwrap_or((rest, ""));
                let p: Vec<f64> = params.split('X').filter_map(|v| v.trim().parse().ok()).collect();
                let get = |i: usize| p.get(i).copied().unwrap_or(0.0);
                let aperture = match name {
                    "C" => Aperture::Circle(get(0)),
                    "R" => Aperture::Rect(get(0), get(1)),
                    "O" => Aperture::Obround(get(0), get(1)),
                    "P" => Aperture::Polygon(get(0), get(1) as usize, get(2)),
                    _ => Aperture::Macro(macros.get(name).cloned().unwrap_or_default(), p),
                };
                apertures.insert(code, aperture);
            } else if let Some(p) = s.strip_prefix("LP") {
                dark = !p.starts_with('C');
            } else if s.starts_with("SR") && s.len() > 2 && !s.starts_with("SRX1Y1") {
                repeats += 1;
            }
            continue;
        }
        let l = letters(s);
        // A coordinate in the stated format: so many decimals implied,
        // zeros left out at one end.
        let coordinate = |raw: &str| -> f64 {
            if raw.contains('.') {
                return raw.parse().unwrap_or(0.0);
            }
            let (sign, body) = raw.strip_prefix('-').map_or((1.0, raw.trim_start_matches('+')), |b| (-1.0, b));
            let mut body = body.to_string();
            while trailing && body.len() < digits.0 + digits.1 {
                body.push('0');
            }
            sign * body.parse::<f64>().unwrap_or(0.0) / 10f64.powi(digits.1 as i32)
        };
        let get = |c: char| l.iter().find(|x| x.0 == c).map(|x| coordinate(x.1));
        let mut op = None;
        for (letter, raw) in &l {
            let n = raw.parse::<u32>().unwrap_or(u32::MAX);
            match (letter, n) {
                ('G', 1..=3) => mode = n,
                ('G', 4) => break,
                ('G', 36) => region = Some(vec![Vec::new()]),
                ('G', 37) => {
                    if let Some(rings) = region.take() {
                        let rings: Vec<Vec<[f64; 2]>> = rings.into_iter().filter(|r| r.len() >= 3).collect();
                        if !rings.is_empty() {
                            plot.regions += 1;
                            let style = plot.fill(dark);
                            plot.sheet.rings(&rings, style);
                        }
                    }
                }
                ('G', 74) => multi = false,
                ('G', 75) => multi = true,
                ('G', 70) => (unit, deprecated) = ("in", true),
                ('G', 71) => (unit, deprecated) = ("mm", true),
                ('D', 1..=3) => op = Some(n),
                ('D', 10..) if n != u32::MAX => current = Some(n),
                _ => {}
            }
        }
        if s.starts_with("G04") || s.starts_with("G4 ") {
            continue;
        }
        let to = [get('X').unwrap_or(pos[0]), get('Y').unwrap_or(pos[1])];
        // A coordinate alone repeats the last operation: an old habit.
        let op = op.or((get('X').is_some() || get('Y').is_some()).then_some(if region.is_some() || plot.draws > 0 {
            1
        } else {
            2
        }));
        let aperture = current.and_then(|c| apertures.get(&c)).cloned();
        match op {
            Some(1) => {
                let line = if mode == 1 {
                    vec![pos, to]
                } else {
                    let (i, j) = (get('I').unwrap_or(0.0), get('J').unwrap_or(0.0));
                    // In single-quadrant mode the offsets carry no sign:
                    // the centre is the one both ends are as far from.
                    let centre = if multi {
                        [pos[0] + i, pos[1] + j]
                    } else {
                        let all = [[i, j], [-i, j], [i, -j], [-i, -j]].map(|o| [pos[0] + o[0], pos[1] + o[1]]);
                        let off = |c: &[f64; 2]| {
                            ((pos[0] - c[0]).hypot(pos[1] - c[1]) - (to[0] - c[0]).hypot(to[1] - c[1])).abs()
                        };
                        let quarter = |c: &[f64; 2]| arc(pos, to, *c, mode == 2, false).len() <= 17;
                        *all.iter().filter(|c| quarter(c)).min_by(|a, b| off(a).total_cmp(&off(b))).unwrap_or(&all[0])
                    };
                    arc(pos, to, centre, mode == 2, multi)
                };
                match (region.as_mut().and_then(|r| r.last_mut()), &aperture) {
                    (Some(ring), _) => {
                        if ring.is_empty() {
                            ring.push(pos);
                        }
                        ring.extend(&line[1..]);
                    }
                    (None, Some(a)) => {
                        plot.draws += 1;
                        plot.draw(a, &line, dark);
                    }
                    _ => {}
                }
            }
            Some(2) => {
                if let Some(r) = region.as_mut().filter(|r| r.last().is_some_and(|l| !l.is_empty())) {
                    r.push(Vec::new());
                }
            }
            Some(3) => {
                if let Some(a) = &aperture {
                    plot.flashes += 1;
                    plot.flash(a, to, dark);
                }
            }
            _ => {}
        }
        pos = to;
    }
    let side = |f: &str| if f.is_empty() { "layer".to_string() } else { f.to_ascii_lowercase() };
    let mut doc = doc.meta(
        "layer function",
        if function.is_empty() {
            "not stated".to_string()
        } else if guessed {
            format!("{function} (guessed from the file's name)")
        } else {
            function.clone()
        },
    );
    for (k, v) in attrs.iter().filter(|a| a.0 != "FileFunction") {
        doc = doc.meta(k.trim_start_matches('.'), v);
    }
    doc = doc
        .meta("units", if unit.is_empty() { "not stated".into() } else { unit.to_string() })
        .meta(
            "number format",
            format!(
                "{}.{} digits, {} zeros left out",
                digits.0,
                digits.1,
                if trailing { "trailing" } else { "leading" }
            ),
        )
        .meta(
            "apertures",
            format!(
                "{} ({} from macros)",
                apertures.len(),
                apertures.values().filter(|a| matches!(a, Aperture::Macro(..))).count()
            ),
        )
        .meta("operations", format!("{} draws, {} flashes, {} regions", plot.draws, plot.flashes, plot.regions));
    if let Some((lo, hi)) = plot.sheet.bounds() {
        doc = doc.meta("extent", format!("{} × {} {unit}", length(hi[0] - lo[0]), length(hi[1] - lo[1])));
    }
    if repeats > 0 {
        doc = doc.note(format!(
            "{} in the file: the pattern is drawn once, not repeated",
            util::counted(repeats, "step-and-repeat block is", "step-and-repeat blocks are")
        ));
    }
    if deprecated {
        doc = doc.note("the file sets its units the old way (G70/G71)");
    }
    let summary = format!(
        "Gerber {} · {} draws · {} flashes · {} regions",
        side(&function),
        plot.draws,
        plot.flashes,
        plot.regions
    );
    draw2d::show(doc.summary(summary), &plot.sheet)
}

// ---- Excellon ----

/// An Excellon drill file: each hole a circle of its tool's diameter,
/// each tool its own colour.
fn excellon(doc: Doc, b: &[u8]) -> Doc {
    let (text, _) = util::decode(b);
    // (number, diameter, holes, slots)
    let mut tools: Vec<(u32, f64, usize, usize)> = Vec::new();
    let (mut metric, mut leading_kept, mut decimals, mut stated) = (false, true, None::<usize>, false);
    let (mut header, mut current, mut pos) = (true, None::<usize>, [0f64; 2]);
    let (mut routing, mut down) = (false, false);
    let mut sheet = Sheet::new(BOARD);
    let mut notes: Vec<String> = Vec::new();
    let mut function = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(comment) = line.strip_prefix(';') {
            // KiCad writes the file's function in a comment; others the
            // number format.
            if let Some(f) = comment.trim().strip_prefix("#@! TF.FileFunction,") {
                function = f.replace(',', " ");
            }
            if let Some(f) = comment.split("FORMAT={").nth(1) {
                let digits = f.split(['/', '}']).next().unwrap_or("");
                if let Some((_, dec)) = digits.split_once(':') {
                    decimals = dec.trim().parse().ok().or(decimals);
                }
            }
            continue;
        }
        if line.is_empty() || line == "M48" {
            continue;
        }
        if line == "%" || line == "M95" {
            header = false;
            continue;
        }
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("INCH") || upper.starts_with("METRIC") {
            metric = upper.starts_with("METRIC");
            stated = true;
            for part in upper.split(',').skip(1) {
                match part {
                    "LZ" => leading_kept = true,
                    "TZ" => leading_kept = false,
                    // `000.000`: the digits either side of the point.
                    p if p.contains('.') && p.chars().all(|c| c == '0' || c == '.') => {
                        decimals = p.split('.').nth(1).map(str::len)
                    }
                    _ => {}
                }
            }
            continue;
        }
        let l = letters(line);
        let Some((first, _)) = l.first() else { continue };
        // A tool: defined with its diameter, or chosen by its number.
        if *first == 'T' {
            let number = l[0].1.parse::<u32>().unwrap_or(0);
            if let Some(d) = l.iter().find(|x| x.0 == 'C').and_then(|x| x.1.parse::<f64>().ok())
                && tools.len() < 1000
                && !tools.iter().any(|t| t.0 == number)
            {
                tools.push((number, d, 0, 0));
            }
            if !header || !l.iter().any(|x| x.0 == 'C') {
                current = tools.iter().position(|t| t.0 == number);
            }
            continue;
        }
        if header && !line.starts_with(['X', 'Y']) {
            continue;
        }
        let dec = decimals.unwrap_or(if metric { 3 } else { 4 });
        let whole = if metric { 3 } else { 2 };
        let coordinate = |raw: &str| -> f64 {
            if raw.contains('.') {
                return raw.parse().unwrap_or(0.0);
            }
            let (sign, body) = raw.strip_prefix('-').map_or((1.0, raw.trim_start_matches('+')), |b| (-1.0, b));
            let mut body = body.to_string();
            while leading_kept && body.len() < whole + dec {
                body.push('0');
            }
            sign * body.parse::<f64>().unwrap_or(0.0) / 10f64.powi(dec as i32)
        };
        // The coordinates before and after a G85 are a slot's two ends.
        let points: Vec<[f64; 2]> = line
            .split("G85")
            .map(|part| {
                let l = letters(part);
                let get = |c: char| l.iter().find(|x| x.0 == c).map(|x| coordinate(x.1));
                [get('X').unwrap_or(pos[0]), get('Y').unwrap_or(pos[1])]
            })
            .collect();
        let code = |c: char, n: &str| {
            l.iter().any(|x| x.0 == c && x.1.trim_start_matches('0') == n.trim_start_matches('0') && !x.1.is_empty())
        };
        if code('M', "30") || code('M', "00") && l.len() == 1 {
            break;
        }
        let has_xy = l.iter().any(|x| x.0 == 'X' || x.0 == 'Y');
        if code('M', "15") {
            down = true;
        } else if code('M', "16") || code('M', "17") {
            down = false;
        }
        if code('G', "00") {
            routing = true;
        } else if code('G', "05") {
            routing = false;
        }
        let Some(tool) = current.and_then(|c| tools.get_mut(c)) else {
            if has_xy {
                pos = *points.last().unwrap_or(&pos);
            }
            continue;
        };
        let color = cad::tint(current.unwrap_or(0));
        if points.len() == 2 {
            tool.3 += 1;
            sheet.line(points[0], points[1], Style::wide(color, tool.1));
        } else if has_xy && routing {
            // A routed move cuts while the tool is down.
            if down && (code('G', "01") || code('G', "02") || code('G', "03") || !code('G', "00")) {
                tool.3 += 1;
                sheet.line(pos, points[0], Style::wide(color, tool.1));
            }
        } else if has_xy {
            tool.2 += 1;
            sheet.circle(points[0], tool.1 / 2.0, Style::fill(color));
        }
        if has_xy {
            pos = *points.last().unwrap_or(&pos);
        }
    }
    let unit = if metric { "mm" } else { "in" };
    let holes: usize = tools.iter().map(|t| t.2).sum();
    let slots: usize = tools.iter().map(|t| t.3).sum();
    for (i, t) in tools.iter().enumerate().filter(|t| t.1.2 + t.1.3 > 0).take(12) {
        sheet.legend.push((format!("T{} ⌀{} {unit} × {}", t.0, length(t.1), t.2 + t.3), cad::tint(i)));
    }
    if !stated {
        notes.push("the file does not state its units: inches are assumed".into());
    }
    if decimals.is_none() && text.lines().any(|l| l.starts_with(['X', 'Y']) && !l.contains('.')) {
        notes.push(format!(
            "the file does not state its number format: {}.{} digits are assumed",
            if metric { 3 } else { 2 },
            if metric { 3 } else { 4 }
        ));
    }
    let table: Vec<String> =
        tools.iter().take(40).map(|t| format!("T{} ⌀{} × {}", t.0, length(t.1), t.2 + t.3)).collect();
    let mut doc = doc
        .meta("units", if metric { "millimetres" } else { "inches" })
        .meta("tools", format!("{} ({})", tools.len(), table.join(", ")))
        .meta("holes", holes.to_string())
        .meta("slots and routes", slots.to_string());
    if !function.is_empty() {
        doc = doc.meta("function", function);
    }
    if let Some((lo, hi)) = sheet.bounds() {
        doc = doc.meta("extent", format!("{} × {} {unit}", length(hi[0] - lo[0]), length(hi[1] - lo[1])));
    }
    for n in notes {
        doc = doc.note(n);
    }
    let summary = format!(
        "Drill file · {} · {}",
        util::counted(holes, "hole", "holes"),
        util::counted(tools.len(), "tool", "tools")
    );
    draw2d::show(doc.summary(summary), &sheet)
}

// ---- KiCad ----

/// An s-expression: a word, or a list of them.
#[derive(Debug, PartialEq)]
enum Sx {
    Atom(String),
    List(Vec<Sx>),
}

impl Sx {
    /// A list's first word: what it is.
    fn name(&self) -> &str {
        match self {
            Sx::List(l) => l.first().map_or("", Sx::text),
            Sx::Atom(_) => "",
        }
    }

    fn text(&self) -> &str {
        match self {
            Sx::Atom(a) => a,
            Sx::List(_) => "",
        }
    }

    /// What follows the name.
    fn rest(&self) -> &[Sx] {
        match self {
            Sx::List(l) => l.get(1..).unwrap_or_default(),
            Sx::Atom(_) => &[],
        }
    }

    /// The lists inside this one called `name`.
    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Sx> {
        self.rest().iter().filter(move |k| k.name() == name)
    }

    fn get(&self, name: &str) -> Option<&Sx> {
        self.rest().iter().find(|k| k.name() == name)
    }

    /// The numbers after the name.
    fn nums(&self) -> Vec<f64> {
        self.rest().iter().filter_map(|a| a.text().parse().ok()).collect()
    }

    /// The first two numbers of the list called `name`: a point.
    fn xy(&self, name: &str) -> Option<[f64; 2]> {
        let n = self.get(name)?.nums();
        Some([*n.first()?, *n.get(1)?])
    }

    /// The first word after the name of the list called `name`.
    fn word(&self, name: &str) -> &str {
        self.get(name).and_then(|l| l.rest().first()).map_or("", Sx::text)
    }
}

/// A text of s-expressions as one list of its top-level items; nesting
/// past 200 levels is flattened, never followed down the stack.
fn sexpr(text: &str) -> Sx {
    let mut stack: Vec<Vec<Sx>> = vec![Vec::new()];
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '(' if stack.len() < 200 => stack.push(Vec::new()),
            ')' if stack.len() > 1 => {
                let done = stack.pop().unwrap_or_default();
                if let Some(top) = stack.last_mut() {
                    top.push(Sx::List(done));
                }
            }
            '(' | ')' => {}
            '"' => {
                let mut s = String::new();
                while let Some((_, c)) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some((_, 'n')) => s.push('\n'),
                            Some((_, c)) => s.push(c),
                            None => {}
                        },
                        c => s.push(c),
                    }
                }
                if let Some(top) = stack.last_mut() {
                    top.push(Sx::Atom(s));
                }
            }
            c if c.is_whitespace() => {}
            _ => {
                let mut end = at + c.len_utf8();
                while let Some((i, c)) =
                    chars.peek().copied().filter(|(_, c)| !c.is_whitespace() && !matches!(c, '(' | ')' | '"'))
                {
                    end = i + c.len_utf8();
                    chars.next();
                }
                if let Some(top) = stack.last_mut() {
                    top.push(Sx::Atom(text[at..end].to_string()));
                }
            }
        }
    }
    while stack.len() > 1 {
        let done = stack.pop().unwrap_or_default();
        if let Some(top) = stack.last_mut() {
            top.push(Sx::List(done));
        }
    }
    Sx::List([vec![Sx::Atom(String::new())], stack.pop().unwrap_or_default()].concat())
}

impl Clone for Sx {
    fn clone(&self) -> Self {
        match self {
            Sx::Atom(a) => Sx::Atom(a.clone()),
            Sx::List(l) => Sx::List(l.clone()),
        }
    }
}

/// The arc through three points, as points.
fn arc3(a: [f64; 2], m: [f64; 2], b: [f64; 2]) -> Vec<[f64; 2]> {
    let d = 2.0 * (a[0] * (m[1] - b[1]) + m[0] * (b[1] - a[1]) + b[0] * (a[1] - m[1]));
    if d.abs() < 1e-12 || !d.is_finite() {
        return vec![a, m, b];
    }
    let sq = |p: [f64; 2]| p[0] * p[0] + p[1] * p[1];
    let c = [
        (sq(a) * (m[1] - b[1]) + sq(m) * (b[1] - a[1]) + sq(b) * (a[1] - m[1])) / d,
        (sq(a) * (b[0] - m[0]) + sq(m) * (a[0] - b[0]) + sq(b) * (m[0] - a[0])) / d,
    ];
    // The turn from a to the middle point says which way round.
    let clockwise = (m[0] - a[0]) * (b[1] - a[1]) - (m[1] - a[1]) * (b[0] - a[0]) < 0.0;
    arc(a, b, c, clockwise, true)
}

/// A KiCad layer's colour and its place in the stack: higher is drawn
/// later, over the others.
fn kicad_layer(name: &str) -> (u32, u8) {
    match name {
        "Edge.Cuts" => (0xffd54f, 90),
        "F.Cu" => (0xc83434, 50),
        "B.Cu" => (0x4d7fc4, 20),
        "F.SilkS" | "F.Silkscreen" => (0xf2eda1, 70),
        "B.SilkS" | "B.Silkscreen" => (0xe8b2a7, 15),
        "F.Fab" => (0x9e9e9e, 60),
        "B.Fab" => (0x607d8b, 12),
        "F.CrtYd" | "F.Courtyard" => (0xd81b60, 58),
        "B.CrtYd" | "B.Courtyard" => (0x26a69a, 11),
        l if l.ends_with(".Cu") => (0x7fc87f, 30),
        _ => (0x546e7a, 10),
    }
}

/// One thing to draw on a board, kept until all are known so layers
/// stack in order.
struct Ink {
    rank: u8,
    pts: Vec<[f64; 2]>,
    closed: bool,
    style: Style,
    /// A circle's radius at `pts[0]`, or text there: words, height, angle.
    radius: Option<f64>,
    text: Option<(String, f64, f64)>,
}

/// A board or footprint being collected.
#[derive(Default)]
struct Board {
    inks: Vec<Ink>,
    counts: [usize; 6],
    layers: std::collections::BTreeMap<String, usize>,
}

impl Board {
    fn push(&mut self, layer: &str, pts: Vec<[f64; 2]>, closed: bool, width: f64, fill: bool) {
        let (color, rank) = kicad_layer(layer);
        *self.layers.entry(layer.to_string()).or_insert(0) += 1;
        let style = if fill { Style::fill(color).alpha(0.4) } else { Style::wide(color, width) };
        // The sheet's y runs up, KiCad's down.
        let pts = pts.iter().map(|p| [p[0], -p[1]]).collect();
        self.inks.push(Ink { rank: rank - u8::from(fill), pts, closed, style, radius: None, text: None });
    }

    /// The drawing items of a board or of a footprint placed by `place`:
    /// `gr_line`, `fp_arc`, `gr_text`…
    fn graphic(&mut self, g: &Sx, place: &dyn Fn([f64; 2]) -> [f64; 2]) {
        let kind = g.name().trim_start_matches("gr_").trim_start_matches("fp_");
        let layer = g.word("layer");
        let width = g
            .get("stroke")
            .map_or_else(
                || g.get("width").and_then(|w| w.nums().first().copied()),
                |s| s.get("width").and_then(|w| w.nums().first().copied()),
            )
            .unwrap_or(0.0);
        let p = |name: &str| g.xy(name).map(place);
        let filled =
            g.get("fill").is_some_and(|f| !matches!(f.rest().first().map_or("", Sx::text), "none" | "no" | ""));
        match kind {
            "line" => {
                if let (Some(a), Some(b)) = (p("start"), p("end")) {
                    self.push(layer, vec![a, b], false, width, false);
                }
            }
            "rect" => {
                if let (Some(a), Some(b)) = (g.xy("start"), g.xy("end")) {
                    let pts = [a, [b[0], a[1]], b, [a[0], b[1]]].map(place).to_vec();
                    if filled {
                        self.push(layer, pts.clone(), true, 0.0, true);
                    }
                    self.push(layer, pts, true, width, false);
                }
            }
            "circle" => {
                if let (Some(c), Some(e)) = (p("center"), p("end")) {
                    let (color, rank) = kicad_layer(layer);
                    let r = (e[0] - c[0]).hypot(e[1] - c[1]);
                    self.inks.push(Ink {
                        rank,
                        pts: vec![[c[0], -c[1]]],
                        closed: false,
                        style: Style::wide(color, width),
                        radius: Some(r),
                        text: None,
                    });
                }
            }
            "arc" => {
                match (g.xy("start"), g.xy("mid"), g.xy("end"), g.get("angle").and_then(|a| a.nums().first().copied()))
                {
                    (Some(a), Some(m), Some(b), _) => {
                        self.push(layer, arc3(place(a), place(m), place(b)), false, width, false)
                    }
                    // The old way: a centre, a start and a turn in degrees.
                    (Some(c), None, Some(from), Some(angle)) => {
                        let (sin, cos) = angle.to_radians().sin_cos();
                        let d = [from[0] - c[0], from[1] - c[1]];
                        let to = [c[0] + d[0] * cos - d[1] * sin, c[1] + d[0] * sin + d[1] * cos];
                        let half = (angle / 2.0).to_radians().sin_cos();
                        let mid = [c[0] + d[0] * half.1 - d[1] * half.0, c[1] + d[0] * half.0 + d[1] * half.1];
                        self.push(layer, arc3(place(from), place(mid), place(to)), false, width, false);
                    }
                    _ => {}
                }
            }
            "poly" => {
                let pts: Vec<[f64; 2]> = g.get("pts").map_or(Vec::new(), |l| {
                    l.all("xy").filter_map(|xy| Some([*xy.nums().first()?, *xy.nums().get(1)?])).map(place).collect()
                });
                if pts.len() >= 2 {
                    if filled || g.name().starts_with("fp_") {
                        self.push(layer, pts.clone(), true, 0.0, true);
                    }
                    self.push(layer, pts, true, width, false);
                }
            }
            "text" => {
                // `(gr_text "words" …)`, `(fp_text reference "R1" …)`.
                let words = g
                    .rest()
                    .iter()
                    .map(Sx::text)
                    .find(|w| !w.is_empty() && !matches!(*w, "reference" | "value" | "user"))
                    .unwrap_or("");
                let hidden = g.rest().iter().any(|a| a.text() == "hide")
                    || g.get("effects").is_some_and(|e| e.rest().iter().any(|a| a.text() == "hide"));
                let Some(at) = g.get("at").map(Sx::nums).filter(|a| a.len() >= 2 && !hidden && !words.is_empty())
                else {
                    return;
                };
                let h = g
                    .get("effects")
                    .and_then(|e| e.get("font"))
                    .and_then(|f| f.get("size"))
                    .and_then(|s| s.nums().first().copied())
                    .unwrap_or(1.0);
                // A text's angle already includes its footprint's.
                let angle = at.get(2).copied().unwrap_or(0.0);

                let (color, rank) = kicad_layer(layer);
                // KiCad centres text on its point.
                let half = words.chars().count() as f64 * h * 0.3;
                let (sin, cos) = angle.to_radians().sin_cos();
                let c = place([at[0], at[1]]);
                let start = [c[0] - half * cos, -c[1] - half * sin - h * 0.35 * cos];
                self.inks.push(Ink {
                    rank: rank + 1,
                    pts: vec![start],
                    closed: false,
                    style: Style::stroke(color),
                    radius: None,
                    text: Some((words.to_string(), h, angle)),
                });
            }
            _ => {}
        }
    }

    /// A footprint: its graphics and pads, placed and turned as it is.
    fn footprint(&mut self, f: &Sx) {
        let at = f.get("at").map(Sx::nums).unwrap_or_default();
        let (origin, turn) = (
            [at.first().copied().unwrap_or(0.0), at.get(1).copied().unwrap_or(0.0)],
            at.get(2).copied().unwrap_or(0.0),
        );
        // A footprint's angle turns it counter-clockwise on the screen,
        // where y runs down.
        let (sin, cos) = turn.to_radians().sin_cos();
        let place = move |p: [f64; 2]| [origin[0] + p[0] * cos + p[1] * sin, origin[1] - p[0] * sin + p[1] * cos];
        self.counts[0] += 1;
        for item in f.rest() {
            match item.name() {
                "fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly" | "fp_text" => self.graphic(item, &place),
                "pad" => {
                    self.counts[1] += 1;
                    let (Some(p), Some(size)) =
                        (item.get("at").map(Sx::nums).filter(|a| a.len() >= 2), item.xy("size"))
                    else {
                        continue;
                    };
                    let c = place([p[0], p[1]]);
                    // A pad's own angle already includes its footprint's.
                    let (sin, cos) = p.get(2).copied().unwrap_or(0.0).to_radians().sin_cos();
                    let corner = |x: f64, y: f64| [c[0] + x * cos + y * sin, -(c[1] - x * sin + y * cos)];
                    let layers: Vec<&str> =
                        item.get("layers").map_or(Vec::new(), |l| l.rest().iter().map(Sx::text).collect());
                    let through = layers.iter().any(|l| l.starts_with("*."));
                    let (color, rank) = match layers.iter().find(|l| l.ends_with(".Cu")) {
                        Some(_) if through => (0xc2a23a, 55),
                        Some(l) => (kicad_layer(l).0, kicad_layer(l).1 + 2),
                        None => (0x8d6e63, 13),
                    };
                    let shape = item.rest().get(2).map_or("", Sx::text);
                    let (w, h) = (size[0] / 2.0, size[1] / 2.0);
                    let mut ink = Ink {
                        rank,
                        pts: vec![[c[0], -c[1]]],
                        closed: true,
                        style: Style::fill(color),
                        radius: None,
                        text: None,
                    };
                    match shape {
                        "circle" => ink.radius = Some(w),
                        "oval" => {
                            let (dx, dy) = if w > h { (w - h, 0.0) } else { (0.0, h - w) };
                            ink.pts = vec![corner(-dx, -dy), corner(dx, dy)];
                            (ink.closed, ink.style) = (false, Style::wide(color, 2.0 * w.min(h)));
                        }
                        _ => ink.pts = vec![corner(-w, -h), corner(w, -h), corner(w, h), corner(-w, h)],
                    }
                    self.inks.push(ink);
                    if let Some(d) = item.get("drill").and_then(|d| d.nums().first().copied()) {
                        self.inks.push(Ink {
                            rank: 95,
                            pts: vec![[c[0], -c[1]]],
                            closed: false,
                            style: Style::fill(BOARD),
                            radius: Some(d / 2.0),
                            text: None,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    fn sheet(mut self) -> Sheet {
        self.inks.sort_by_key(|i| i.rank);
        let mut sheet = Sheet::new(BOARD);
        for i in &self.inks {
            match (&i.text, i.radius) {
                (Some((words, h, angle)), _) => {
                    sheet.text(i.pts[0], *h, *angle, words, i.style.stroke.unwrap_or(0xffffff))
                }
                (None, Some(r)) => sheet.circle(i.pts[0], r, i.style),
                (None, None) if i.pts.len() == 2 && !i.closed => sheet.line(i.pts[0], i.pts[1], i.style),
                (None, None) => sheet.poly(&i.pts, i.closed, i.style),
            }
        }
        let mut layers: Vec<(&String, &usize)> = self.layers.iter().collect();
        layers.sort_by_key(|l| std::cmp::Reverse(kicad_layer(l.0).1));
        sheet.legend = layers.iter().take(12).map(|l| (l.0.clone(), kicad_layer(l.0).0)).collect();
        sheet
    }
}

/// A KiCad board: its outline, tracks, vias, zones and footprints with
/// their pads, layer over layer; or one footprint from a library.
fn kicad_pcb(doc: Doc, b: &[u8], footprint: bool) -> Doc {
    let (text, _) = util::decode(b);
    let top = sexpr(&text);
    let Some(root) = top.rest().iter().find(|r| matches!(r.name(), "kicad_pcb" | "footprint" | "module")) else {
        return doc
            .body(crate::schema::Body::unsupported("not a KiCad board or footprint: its first list is another kind"));
    };
    let mut board = Board::default();
    let own = |p: [f64; 2]| p;
    if root.name() != "kicad_pcb" {
        // A library footprint stands at its own origin.
        let mut alone = root.clone();
        if let Sx::List(l) = &mut alone {
            l.retain(|k| k.name() != "at");
        }
        board.footprint(&alone);
    }
    for item in root.rest().iter().filter(|_| root.name() == "kicad_pcb") {
        match item.name() {
            "footprint" | "module" => board.footprint(item),
            "segment" => {
                board.counts[2] += 1;
                if let (Some(a), Some(b)) = (item.xy("start"), item.xy("end")) {
                    board.push(
                        item.word("layer"),
                        vec![a, b],
                        false,
                        item.get("width").and_then(|w| w.nums().first().copied()).unwrap_or(0.2),
                        false,
                    );
                }
            }
            "arc" => {
                board.counts[2] += 1;
                if let (Some(a), Some(m), Some(b)) = (item.xy("start"), item.xy("mid"), item.xy("end")) {
                    board.push(
                        item.word("layer"),
                        arc3(a, m, b),
                        false,
                        item.get("width").and_then(|w| w.nums().first().copied()).unwrap_or(0.2),
                        false,
                    );
                }
            }
            "via" => {
                board.counts[3] += 1;
                if let (Some(at), Some(size)) =
                    (item.xy("at"), item.get("size").and_then(|s| s.nums().first().copied()))
                {
                    let hole = item.get("drill").and_then(|d| d.nums().first().copied()).unwrap_or(size / 2.0);
                    for (r, color, rank) in [(size / 2.0, 0xc2a23a, 56), (hole / 2.0, BOARD, 95)] {
                        board.inks.push(Ink {
                            rank,
                            pts: vec![[at[0], -at[1]]],
                            closed: false,
                            style: Style::fill(color),
                            radius: Some(r),
                            text: None,
                        });
                    }
                }
            }
            "zone" => {
                board.counts[4] += 1;
                let ring = |l: &Sx| -> Vec<[f64; 2]> {
                    l.get("pts").map_or(Vec::new(), |p| {
                        p.all("xy").filter_map(|xy| Some([*xy.nums().first()?, *xy.nums().get(1)?])).collect()
                    })
                };
                let fills: Vec<&Sx> = item.all("filled_polygon").collect();
                for f in &fills {
                    let layer = if f.word("layer").is_empty() { item.word("layer") } else { f.word("layer") };
                    board.push(layer, ring(f), true, 0.0, true);
                }
                // An unfilled zone shows its outline.
                for outline in item.all("polygon").filter(|_| fills.is_empty()) {
                    let layer = if item.word("layer").is_empty() {
                        item.get("layers").and_then(|l| l.rest().first()).map_or("", Sx::text)
                    } else {
                        item.word("layer")
                    };
                    board.push(layer, ring(outline), true, 0.1, false);
                }
            }
            "net" => board.counts[5] += 1,
            k if k.starts_with("gr_") => board.graphic(item, &own),
            _ => {}
        }
    }
    let [footprints, pads, tracks, vias, zones, nets] = board.counts;
    let mut doc = doc;
    if !root.word("version").is_empty() {
        doc = doc.meta("file version", root.word("version"));
    }
    let generator = [root.word("generator"), root.word("generator_version"), root.word("host")]
        .iter()
        .filter(|w| !w.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    if !generator.is_empty() {
        doc = doc.meta("written by", generator);
    }
    let name = root.rest().first().map_or("", Sx::text).to_string();
    let summary = if footprint || root.name() != "kicad_pcb" {
        doc = doc.meta("footprint", &name).meta("pads", pads.to_string());
        format!("KiCad footprint · {name} · {}", util::counted(pads, "pad", "pads"))
    } else {
        doc = doc.meta(
            "board holds",
            format!(
                "{footprints} footprints, {pads} pads, {tracks} track segments, {vias} vias, {zones} zones, {} nets",
                nets.saturating_sub(1)
            ),
        );
        format!(
            "KiCad board · {} · {}",
            util::counted(footprints, "footprint", "footprints"),
            util::counted(tracks, "track segment", "track segments")
        )
    };
    let layers = board.layers.keys().cloned().collect::<Vec<_>>().join(", ");
    let sheet = board.sheet();
    if let Some((lo, hi)) = sheet.bounds() {
        doc = doc.meta("extent", format!("{} × {} mm", length(hi[0] - lo[0]), length(hi[1] - lo[1])));
    }
    draw2d::show(doc.meta("layers drawn", layers).summary(summary), &sheet)
}

// ---- GDSII ----

/// A GDSII real: a sign, an exponent of 16 over 64, a 56-bit fraction.
fn gds_real(b: &[u8]) -> f64 {
    let Some(raw) = b.first_chunk::<8>() else { return 0.0 };
    let mantissa = u64::from_be_bytes(*raw) & 0x00ff_ffff_ffff_ffff;
    let value = mantissa as f64 / 2f64.powi(56) * 16f64.powi(i32::from(raw[0] & 0x7f) - 64);
    if raw[0] & 0x80 != 0 { -value } else { value }
}

/// One element of a GDSII cell, in database units.
enum GdsShape {
    Boundary(Vec<[f64; 2]>),
    Path(Vec<[f64; 2]>, f64),
    Text(String),
}

/// A cell placed in another: where, how turned, how many times.
struct GdsRef {
    cell: String,
    at: [f64; 2],
    reflect: bool,
    mag: f64,
    angle: f64,
    /// Columns and rows, and the step to the next of each.
    array: Option<(u16, u16, [f64; 2], [f64; 2])>,
}

#[derive(Default)]
struct GdsCell {
    shapes: Vec<(i16, GdsShape)>,
    refs: Vec<GdsRef>,
}

/// How many shapes a cell draws once its references are followed;
/// `seen` remembers each cell's answer, and guards a cell that holds
/// itself.
fn gds_weight(name: &str, cells: &HashMap<String, GdsCell>, seen: &mut HashMap<String, u64>, depth: usize) -> u64 {
    if let Some(n) = seen.get(name) {
        return *n;
    }
    let Some(cell) = cells.get(name).filter(|_| depth < 64) else { return 0 };
    seen.insert(name.to_string(), 0);
    let mut total = cell.shapes.len() as u64;
    for r in &cell.refs {
        let copies = r.array.map_or(1, |a| u64::from(a.0.max(1)) * u64::from(a.1.max(1)));
        total = total.saturating_add(copies.saturating_mul(gds_weight(&r.cell, cells, seen, depth + 1)));
    }
    seen.insert(name.to_string(), total);
    total
}

/// A placement: `p` turned, scaled, mirrored and moved.
#[derive(Clone, Copy)]
struct Place {
    m: [f64; 4],
    t: [f64; 2],
}

impl Place {
    fn apply(&self, p: [f64; 2]) -> [f64; 2] {
        [self.m[0] * p[0] + self.m[1] * p[1] + self.t[0], self.m[2] * p[0] + self.m[3] * p[1] + self.t[1]]
    }

    /// This placement after `r`'s own, at `at`.
    fn then(&self, r: &GdsRef, at: [f64; 2]) -> Place {
        let (sin, cos) = r.angle.to_radians().sin_cos();
        let flip = if r.reflect { -1.0 } else { 1.0 };
        // Mirror about x first, then scale and turn.
        let m = [r.mag * cos, -r.mag * sin * flip, r.mag * sin, r.mag * cos * flip];
        let s = self.m;
        Place {
            m: [
                s[0] * m[0] + s[1] * m[2],
                s[0] * m[1] + s[1] * m[3],
                s[2] * m[0] + s[3] * m[2],
                s[2] * m[1] + s[3] * m[3],
            ],
            t: self.apply(at),
        }
    }
}

/// What may still be drawn: a hierarchy can name more shapes than any
/// file could hold.
const GDS_BUDGET: usize = 150_000;

fn gds_draw(
    name: &str,
    cells: &HashMap<String, GdsCell>,
    place: Place,
    sheet: &mut Sheet,
    left: &mut usize,
    used: &mut std::collections::BTreeMap<i16, usize>,
    depth: usize,
) {
    let Some(cell) = cells.get(name).filter(|_| depth < 64) else { return };
    for (layer, shape) in &cell.shapes {
        if *left == 0 {
            return;
        }
        *left -= 1;
        *used.entry(*layer).or_insert(0) += 1;
        let color = cad::tint(*layer as usize);
        let scale = (place.m[0] * place.m[3] - place.m[1] * place.m[2]).abs().sqrt();
        match shape {
            GdsShape::Boundary(pts) => sheet.poly(
                &pts.iter().map(|p| place.apply(*p)).collect::<Vec<_>>(),
                true,
                Style::fill(color).alpha(0.55),
            ),
            GdsShape::Path(pts, width) => sheet.poly(
                &pts.iter().map(|p| place.apply(*p)).collect::<Vec<_>>(),
                false,
                Style::wide(color, width * scale).alpha(0.55),
            ),
            GdsShape::Text(..) => {}
        }
    }
    for r in &cell.refs {
        let (cols, rows, dx, dy) = r.array.unwrap_or((1, 1, [0.0; 2], [0.0; 2]));
        for row in 0..rows.max(1) {
            for col in 0..cols.max(1) {
                if *left == 0 {
                    return;
                }
                let at = [
                    r.at[0] + f64::from(col) * dx[0] + f64::from(row) * dy[0],
                    r.at[1] + f64::from(col) * dx[1] + f64::from(row) * dy[1],
                ];
                gds_draw(&r.cell, cells, place.then(r, at), sheet, left, used, depth + 1);
            }
        }
    }
}

/// A GDSII layout: the top cell with every cell it places followed
/// down, each layer its own colour.
fn gds(doc: Doc, b: &[u8]) -> Doc {
    let mut cells: HashMap<String, GdsCell> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let (mut library, mut version, mut units) = (String::new(), 0i16, (0.0f64, 0.0f64));
    let (mut cell, mut kind) = (None::<String>, 0u8);
    // The element being read.
    let (mut layer, mut width, mut xy, mut string, mut sname) =
        (0i16, 0.0f64, Vec::<[f64; 2]>::new(), String::new(), String::new());
    let (mut strans, mut mag, mut angle, mut colrow) = (0u16, 1.0f64, 0.0f64, (1u16, 1u16));
    let text = |d: &[u8]| String::from_utf8_lossy(d).trim_end_matches('\0').to_string();
    let (mut at, mut whole) = (0usize, false);
    while let (Some(len), Some(&record)) = (cad::u16be(b, at), b.get(at + 2)) {
        let len = usize::from(len);
        if len < 4 {
            break;
        }
        let d = b.get(at + 4..at + len).unwrap_or_else(|| b.get(at + 4..).unwrap_or_default());
        let int = |i: usize| cad::u16be(d, i * 2).map_or(0, |v| v as i16);
        match record {
            0x00 => version = int(0),
            0x02 => library = text(d),
            0x03 => units = (gds_real(d), gds_real(d.get(8..).unwrap_or_default())),
            0x04 => {
                whole = true;
                break;
            }
            0x06 => {
                let name = text(d);
                if !cells.contains_key(&name) {
                    order.push(name.clone());
                }
                cells.entry(name.clone()).or_default();
                cell = Some(name);
            }
            0x07 => cell = None,
            // An element opens: boundary, path, reference, array, text, box.
            0x08..=0x0c | 0x2d => {
                kind = record;
                (layer, width, strans, mag, angle, colrow) = (0, 0.0, 0, 1.0, 0.0, (1, 1));
                xy.clear();
                string.clear();
                sname.clear();
            }
            0x0d => layer = int(0),
            0x0f => width = f64::from(cad::i32be(d, 0).unwrap_or(0).unsigned_abs()),
            0x10 => {
                xy = d
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|c| [0, 4].map(|i| f64::from(i32::from_be_bytes([c[i], c[i + 1], c[i + 2], c[i + 3]]))))
                    .collect()
            }
            0x12 => sname = text(d),
            0x13 => colrow = (int(0).max(1) as u16, int(1).max(1) as u16),
            0x19 => string = text(d),
            0x1a => strans = int(0) as u16,
            0x1b => mag = gds_real(d),
            0x1c => angle = gds_real(d),
            0x11 => {
                if let Some(c) = cell.as_ref().and_then(|c| cells.get_mut(c)) {
                    let pts = std::mem::take(&mut xy);
                    match kind {
                        0x08 | 0x2d if pts.len() >= 3 => c.shapes.push((layer, GdsShape::Boundary(pts))),
                        0x09 if pts.len() >= 2 => c.shapes.push((layer, GdsShape::Path(pts, width))),
                        0x0c if !pts.is_empty() => c.shapes.push((layer, GdsShape::Text(std::mem::take(&mut string)))),
                        0x0a | 0x0b if !pts.is_empty() => {
                            let array = (kind == 0x0b && pts.len() >= 3).then(|| {
                                let step = |to: [f64; 2], n: u16| {
                                    [(to[0] - pts[0][0]) / f64::from(n), (to[1] - pts[0][1]) / f64::from(n)]
                                };
                                (colrow.0, colrow.1, step(pts[1], colrow.0), step(pts[2], colrow.1))
                            });
                            c.refs.push(GdsRef {
                                cell: std::mem::take(&mut sname),
                                at: pts[0],
                                reflect: strans & 0x8000 != 0,
                                mag: if mag > 0.0 { mag } else { 1.0 },
                                angle,
                                array,
                            });
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        at += len;
    }
    // A top cell is one no other places; of several, the fullest.
    let placed: std::collections::HashSet<&str> =
        cells.values().flat_map(|c| c.refs.iter().map(|r| r.cell.as_str())).collect();
    let mut seen = HashMap::new();
    let tops: Vec<&String> = order.iter().filter(|n| !placed.contains(n.as_str())).collect();
    let top = tops.iter().max_by_key(|n| gds_weight(n, &cells, &mut seen, 0)).copied().or(order.first());
    let total = top.map_or(0, |t| gds_weight(t, &cells, &mut seen, 0));
    // Database units to user units (most often microns).
    let user = if units.0 > 0.0 && units.0.is_finite() { units.0 } else { 1.0 };
    let unit = match units.1 / user {
        m if (m - 1e-6).abs() < 1e-9 => "µm",
        m if (m - 1e-3).abs() < 1e-6 => "mm",
        m if (m - 1e-9).abs() < 1e-12 => "nm",
        _ => "user units",
    };
    let mut sheet = Sheet::new(BOARD);
    let (mut left, mut used) = (GDS_BUDGET, std::collections::BTreeMap::new());
    if let Some(top) = top {
        gds_draw(top, &cells, Place { m: [user, 0.0, 0.0, user], t: [0.0; 2] }, &mut sheet, &mut left, &mut used, 0);
    }
    sheet.legend = used.iter().take(12).map(|(l, _)| (format!("layer {l}"), cad::tint(*l as usize))).collect();
    let texts: Vec<&str> = cells
        .values()
        .flat_map(|c| &c.shapes)
        .filter_map(|s| if let GdsShape::Text(t) = &s.1 { Some(t.as_str()) } else { None })
        .filter(|t| !t.is_empty())
        .take(12)
        .collect();
    let mut doc = doc
        .meta("library", &library)
        .meta("stream version", version.to_string())
        .meta(
            "database unit",
            if units.1 > 0.0 {
                format!("{} m ({} per user unit)", length(units.1), length(1.0 / user))
            } else {
                "not stated".into()
            },
        )
        .meta("cells", format!("{} ({})", cells.len(), order.iter().take(10).cloned().collect::<Vec<_>>().join(", ")))
        .meta("top cell", top.cloned().unwrap_or_default())
        .meta("shapes", format!("{total} once every placed cell is followed"))
        .meta("layers", used.iter().map(|(l, n)| format!("{l} × {n}")).collect::<Vec<_>>().join(", "));
    if !texts.is_empty() {
        doc = doc.meta("labels", texts.join(", "));
    }
    if let Some((lo, hi)) = sheet.bounds() {
        doc = doc.meta("extent", format!("{} × {} {unit}", length(hi[0] - lo[0]), length(hi[1] - lo[1])));
    }
    if tops.len() > 1 {
        doc = doc.note(format!(
            "{} cells stand at the top: the fullest, {}, is drawn",
            tops.len(),
            top.cloned().unwrap_or_default()
        ));
    }
    if left == 0 {
        doc = doc.note(format!("the first {GDS_BUDGET} of {total} shapes are drawn"));
    }
    if !whole {
        doc = doc.note("the file ends before its library does: what was read is drawn");
    }
    let summary = format!(
        "GDSII layout · {} · {}",
        util::counted(cells.len(), "cell", "cells"),
        util::counted(total as usize, "shape", "shapes")
    );
    draw2d::show(doc.summary(summary), &sheet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::read;
    use crate::detect::detect_name;
    use crate::schema::Body;

    fn meta(doc: &Doc, k: &str) -> String {
        doc.meta.iter().find(|m| m.k == k).map(|m| m.v.clone()).unwrap_or_default()
    }

    fn svg(doc: &Doc) -> String {
        let Body::Image { src, .. } = &doc.body else { panic!("{:?}", doc.body) };
        String::from_utf8(util::unbase64(src.split_once(";base64,").unwrap().1).unwrap()).unwrap()
    }

    #[test]
    fn macros_compute_and_arcs_turn_the_right_way() {
        let vars: HashMap<u32, f64> = [(1, 2.0), (2, 0.5)].into();
        assert_eq!(evaluate("$1x2+$2", &vars), 4.5);
        assert_eq!(evaluate("($1-$2)/3", &vars), 0.5);
        assert_eq!(evaluate("-$1+1.5", &vars), -0.5);
        // A quarter from (1,0) to (0,1) about the origin: counter-
        // clockwise passes (0.7, 0.7), clockwise goes the long way.
        let ccw = arc([1.0, 0.0], [0.0, 1.0], [0.0, 0.0], false, true);
        let mid = ccw[ccw.len() / 2];
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!((mid[0] - half).abs() < 0.01 && (mid[1] - half).abs() < 0.01, "{mid:?}");
        let cw = arc([1.0, 0.0], [0.0, 1.0], [0.0, 0.0], true, true);
        assert!(cw[cw.len() / 2][0] < 0.0 && cw.len() > ccw.len());
        assert_eq!(arc([1.0, 0.0], [1.0, 0.0], [0.0, 0.0], false, true).len(), 64);
        assert_eq!(letters("G01X-12Y3.5D01"), [('G', "01"), ('X', "-12"), ('Y', "3.5"), ('D', "01")]);
    }

    /// A copper layer: a track with a round aperture, a pad flashed, a
    /// filled region, in the format and units it states.
    #[test]
    fn a_gerber_layer_is_drawn_as_plotted() {
        let g = "G04 a layer*\n%TF.GenerationSoftware,by hand*%\n%TF.FileFunction,Copper,L1,Top*%\n%FSLAX24Y24*%\n%MOMM*%\n\
                 %ADD10C,0.25*%\n%ADD11R,1.5X1*%\n%AMBOX*21,1,$1,$2,0,0,45*%\n%ADD12BOX,2X1*%\nG01*\nD10*\nX0Y0D02*\nX100000Y0D01*\n\
                 G75*\nG03X150000Y50000I0J50000D01*\nD11*\nX200000Y100000D03*\nD12*\nX0Y100000D03*\n\
                 G36*\nX50000Y50000D02*\nX80000Y50000D01*\nX80000Y80000D01*\nX50000Y50000D01*\nG37*\nM02*\n";
        assert_eq!(detect_name(g.as_bytes(), "x.txt").format.id, "gerber");
        let p = crate::scratch::file("a.gbr", g);
        let doc = read(&p, Some("gerber")).unwrap();
        assert_eq!(doc.summary, "Gerber copper l1 top · 2 draws · 2 flashes · 1 regions");
        assert_eq!((meta(&doc, "units"), meta(&doc, "apertures")), ("mm".into(), "3 (1 from macros)".into()));
        assert_eq!(meta(&doc, "number format"), "2.4 digits, leading zeros left out");
        assert_eq!(meta(&doc, "GenerationSoftware"), "by hand");
        // 0 to 20 mm plus half the pad each side, and the turned box.
        assert!(
            meta(&doc, "extent").ends_with("mm") && meta(&doc, "extent").starts_with("21."),
            "{}",
            meta(&doc, "extent")
        );
        let svg = svg(&doc);
        assert!(
            svg.contains("fill=\"#101418\"") && svg.contains("stroke=\"#d9833b\"") && svg.contains("fill=\"#d9833b\""),
            "{svg}"
        );
        for end in (0..g.len()).step_by(3) {
            let p = crate::scratch::file("cut.gbr", &g[..end]);
            read(&p, Some("gerber")).unwrap();
        }
        // A name says what a layer is for when the file does not.
        let p = crate::scratch::file(
            "board.gto",
            "%FSLAX24Y24*%\n%MOIN*%\n%ADD10C,0.01*%\nD10*\nX0Y0D02*\nX10000Y0D01*\nM02*\n",
        );
        let doc = read(&p, Some("gerber")).unwrap();
        assert_eq!(meta(&doc, "layer function"), "Legend Top (guessed from the file's name)");
        assert_eq!(meta(&doc, "extent"), "1.01 × 0.01 in");
    }

    /// A drill file: holes by tool at their true size, a slot, the
    /// number format read from the header.
    #[test]
    fn a_drill_file_draws_its_holes_by_tool() {
        let d = "M48\n; #@! TF.FileFunction,Plated,1,2,PTH\nMETRIC,TZ\nT1C0.800\nT2C3.200\n%\nG90\nG05\nT1\nX10000Y10000\nX20000Y10000\nT2\nX-5.5Y2.25\nX30000Y0G85X35000Y0\nM30\nX99999Y99999\n";
        assert_eq!(detect_name(d.as_bytes(), "x.txt").format.id, "excellon");
        let p = crate::scratch::file("a.drl", d);
        let doc = read(&p, Some("excellon")).unwrap();
        assert_eq!(doc.summary, "Drill file · 3 holes · 2 tools");
        assert_eq!(meta(&doc, "tools"), "2 (T1 ⌀0.8 × 2, T2 ⌀3.2 × 2)");
        assert_eq!((meta(&doc, "slots and routes"), meta(&doc, "function")), ("1".into(), "Plated 1 2 PTH".into()));
        // From the hole at x -5.5 to the slot's end at 35, plus radii.
        assert_eq!(meta(&doc, "extent"), "43.7 × 12 mm");
        assert!(
            svg(&doc).contains("T2 ⌀3.2 mm × 2") && doc.notes[0].contains("3.3 digits are assumed"),
            "{:?}",
            doc.notes
        );
        // Inches with leading zeros kept: `0123` is 01.23.
        let p = crate::scratch::file("b.drl", "M48\nINCH,LZ\nT1C0.04\n%\nT1\nX0123Y0\nX0223Y0\nM30\n");
        let doc = read(&p, Some("excellon")).unwrap();
        assert_eq!(meta(&doc, "extent"), "1.04 × 0.04 in");
        assert!(doc.notes[0].contains("2.4 digits are assumed"), "{:?}", doc.notes);
        for end in 0..d.len() {
            let p = crate::scratch::file("cut.drl", &d[..end]);
            read(&p, Some("excellon")).unwrap();
        }
    }

    #[test]
    fn s_expressions_nest_quote_and_end_early() {
        let top = sexpr(r#"(a "b \"c\" (d)" (e 1.5 -2) (f"#);
        let a = &top.rest()[0];
        assert_eq!((a.name(), a.rest()[0].text()), ("a", "b \"c\" (d)"));
        assert_eq!(
            (a.get("e").unwrap().nums(), a.xy("e"), a.get("f").is_some()),
            (vec![1.5, -2.0], Some([1.5, -2.0]), true)
        );
        // Depth is bounded, whatever the file says.
        assert!(matches!(sexpr(&"(".repeat(100_000)), Sx::List(_)));
        // Half a circle through the top: every point a radius from the centre.
        let half = arc3([-1.0, 0.0], [0.0, 1.0], [1.0, 0.0]);
        assert!(
            half.len() > 8 && half.iter().all(|p| (p[0].hypot(p[1]) - 1.0).abs() < 1e-9 && p[1] > -1e-9),
            "{half:?}"
        );
    }

    /// A board: its outline, a track, a via, a zone and a turned
    /// footprint whose pads land where the turn puts them.
    #[test]
    fn a_kicad_board_stacks_its_layers() {
        let pcb = r#"(kicad_pcb (version 20221018) (generator pcbnew) (net 0 "") (net 1 "A")
          (gr_line (start 0 0) (end 40 0) (stroke (width 0.1)) (layer "Edge.Cuts"))
          (gr_text "HELLO" (at 20 5) (layer "F.SilkS") (effects (font (size 1 1))))
          (footprint "R_0805" (layer "F.Cu") (at 10 10 90)
            (fp_text reference "R1" (at 0 -2 90) (layer "F.SilkS"))
            (fp_text value "10k" (at 0 2) (layer "F.Fab") hide)
            (pad "1" smd rect (at -1 0 90) (size 1 1.4) (layers "F.Cu"))
            (pad "2" thru_hole circle (at 30 0 90) (size 2 2) (drill 1) (layers "*.Cu")))
          (segment (start 10 11) (end 20 11) (width 0.25) (layer "F.Cu") (net 1))
          (via (at 20 11) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net 1))
          (zone (layer "B.Cu") (polygon (pts (xy 0 20) (xy 40 20) (xy 40 30))) (filled_polygon (layer "B.Cu") (pts (xy 0 20) (xy 40 20) (xy 40 30)))))"#;
        assert_eq!(detect_name(pcb.as_bytes(), "x.txt").format.id, "kicadpcb");
        let p = crate::scratch::file("a.kicad_pcb", pcb);
        let doc = read(&p, Some("kicadpcb")).unwrap();
        assert_eq!(doc.summary, "KiCad board · 1 footprint · 1 track segment");
        assert_eq!(meta(&doc, "board holds"), "1 footprints, 2 pads, 1 track segments, 1 vias, 1 zones, 1 nets");
        assert_eq!(meta(&doc, "layers drawn"), "B.Cu, Edge.Cuts, F.Cu");
        // Turned a quarter, the pad 30 mm along the footprint's x stands
        // 30 mm above it: the drawing reaches from y -21 (pad top) to 30.
        assert_eq!(meta(&doc, "extent"), "40.1 × 51 mm");
        let svg = svg(&doc);
        assert!(svg.contains("HELLO") && svg.contains("R1") && !svg.contains("10k"), "{svg}");
        for end in (0..pcb.len()).step_by(7) {
            let p = crate::scratch::file("cut.kicad_pcb", &pcb[..end]);
            read(&p, Some("kicadpcb")).unwrap();
        }
        // A library footprint is drawn alone, at its own origin; the
        // old `module` name is the same thing.
        let module = r#"(module "TO-92" (layer F.Cu) (fp_circle (center 0 0) (end 2 0) (layer F.SilkS) (width 0.12))
          (pad 1 thru_hole oval (at -1.27 0) (size 1 1.5) (drill 0.6) (layers *.Cu *.Mask)))"#;
        // (`(module` is WebAssembly text's opening too: the layer tells them apart.)
        assert_eq!(detect_name(module.as_bytes(), "x.txt").format.id, "kicadmod");
        assert_eq!(detect_name(b"(module (func))", "x.txt").format.id, "wat");
        assert_eq!(detect_name(b"(footprint \"R\" (layer \"F.Cu\"))", "x.txt").format.id, "kicadmod");
        let p = crate::scratch::file("a.kicad_mod", module);
        let doc = read(&p, Some("kicadmod")).unwrap();
        assert_eq!(doc.summary, "KiCad footprint · TO-92 · 1 pad");
        assert_eq!(meta(&doc, "extent"), "4.12 × 4.12 mm");
    }

    /// A GDSII record: its length, its kind and data type, its bytes.
    fn rec(kind: u8, data_type: u8, data: &[u8]) -> Vec<u8> {
        [&(data.len() as u16 + 4).to_be_bytes()[..], &[kind, data_type], data].concat()
    }

    fn real(v: f64) -> [u8; 8] {
        // Exact for the powers of ten a layout's units are.
        let (mut e, mut m) = (64i32, v);
        while m >= 1.0 {
            m /= 16.0;
            e += 1;
        }
        while m < 1.0 / 16.0 {
            m *= 16.0;
            e -= 1;
        }
        let mut out = ((m * 2f64.powi(56)) as u64).to_be_bytes();
        out[0] = e as u8;
        out
    }

    /// A cell with a square, placed twice in a row by an array in the
    /// top cell, which adds a path: the array is followed and counted.
    #[test]
    fn a_gds_layout_follows_its_placed_cells() {
        assert!((gds_real(&real(1e-3)) - 1e-3).abs() < 1e-18 && (gds_real(&real(1e-9)) - 1e-9).abs() < 1e-24);
        assert_eq!(gds_real(&[0xc1, 0x10, 0, 0, 0, 0, 0, 0]), -1.0);
        let ints = |v: &[i32]| v.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<u8>>();
        let shorts = |v: &[i16]| v.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<u8>>();
        let file = [
            rec(0x00, 2, &shorts(&[600])),
            rec(0x01, 2, &[0; 24]),
            rec(0x02, 6, b"LIB\0"),
            rec(0x03, 5, &[real(1e-3), real(1e-9)].concat()),
            rec(0x05, 2, &[0; 24]),
            rec(0x06, 6, b"UNIT"),
            rec(0x08, 0, &[]),
            rec(0x0d, 2, &shorts(&[1])),
            rec(0x0e, 2, &shorts(&[0])),
            rec(0x10, 3, &ints(&[0, 0, 1000, 0, 1000, 1000, 0, 1000, 0, 0])),
            rec(0x11, 0, &[]),
            rec(0x07, 0, &[]),
            rec(0x05, 2, &[0; 24]),
            rec(0x06, 6, b"TOP\0"),
            rec(0x0b, 0, &[]),
            rec(0x12, 6, b"UNIT"),
            rec(0x13, 2, &shorts(&[2, 1])),
            rec(0x10, 3, &ints(&[0, 0, 6000, 0, 0, 3000])),
            rec(0x11, 0, &[]),
            rec(0x09, 0, &[]),
            rec(0x0d, 2, &shorts(&[2])),
            rec(0x0f, 3, &ints(&[200])),
            rec(0x10, 3, &ints(&[0, 2000, 4000, 2000])),
            rec(0x11, 0, &[]),
            rec(0x07, 0, &[]),
            rec(0x04, 0, &[]),
        ]
        .concat();
        assert_eq!(detect_name(&file, "x.bin").format.id, "gds");
        let p = crate::scratch::file("a.gds", &file);
        let doc = read(&p, Some("gds")).unwrap();
        assert_eq!(doc.summary, "GDSII layout · 2 cells · 3 shapes");
        assert_eq!(
            (meta(&doc, "top cell"), meta(&doc, "library"), meta(&doc, "layers")),
            ("TOP".into(), "LIB".into(), "1 × 2, 2 × 1".into())
        );
        // Two 1 µm squares 3 µm apart, and a path 0.2 µm wide at y = 2
        // (its width counted round its ends too).
        assert_eq!(meta(&doc, "extent"), "4.2 × 2.1 µm");
        assert!(doc.notes.is_empty(), "{:?}", doc.notes);
        for end in 0..file.len() {
            let p = crate::scratch::file("cut.gds", &file[..end]);
            read(&p, Some("gds")).unwrap();
        }
    }
}
