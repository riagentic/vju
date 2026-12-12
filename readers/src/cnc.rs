//! Machine files: a G-code program's toolpath drawn — a print's layers
//! in depth, a mill's or a laser's cuts from above — with what the
//! program and its slicer's comments say.

use crate::cad;
use crate::draw2d::{self, Sheet, Style};
use crate::render3d::{self, Scene, Up, length};
use crate::schema::{Body, Doc};
use crate::util;
use std::collections::BTreeSet;

/// The formats this module reads.
pub const IDS: &[&str] = &["gcode", "dst", "pes"];

/// Read one of [`IDS`].
pub fn read_as(id: &str, doc: Doc, bytes: &[u8], _path: &std::path::Path) -> Doc {
    match id {
        "gcode" => gcode(doc, bytes),
        _ => embroidery(doc, bytes, id),
    }
}

// ---- G-code ----

/// What kind of move a segment is.
#[derive(Clone, Copy, PartialEq)]
enum Move {
    /// A rapid, or a print head moving without extruding.
    Travel,
    /// A cut, or an extrusion.
    Work,
}

/// What a walk through a program found besides its moves.
#[derive(Default)]
struct Program {
    /// Filament pushed out, in the program's units of E.
    extruded: f64,
    /// Whether any move extrudes: a print, not a cut.
    prints: bool,
    inches: bool,
    tools: BTreeSet<i64>,
    feed: Option<(f64, f64)>,
    spindle: Option<(f64, f64)>,
    /// Arcs outside the XY plane, drawn as straight moves.
    tilted_arcs: usize,
}

/// The words of one line: a letter and its number, comments and the
/// line number and checksum left out. `G1X10Y5` is three words.
fn words(line: &str) -> Vec<(char, f64)> {
    let mut out = Vec::new();
    let code = line.split(';').next().unwrap_or("");
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '(' => {
                for c in chars.by_ref() {
                    if c == ')' {
                        break;
                    }
                }
            }
            '*' => break,
            c if c.is_ascii_alphabetic() => {
                let mut number = String::new();
                while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit() || matches!(d, '.' | '-' | '+' | ' ')) {
                    if *d != ' ' {
                        number.push(*d);
                    } else if !number.is_empty() {
                        break;
                    }
                    chars.next();
                }
                if let Ok(v) = number.parse::<f64>() {
                    out.push((c.to_ascii_uppercase(), v));
                }
            }
            _ => {}
        }
    }
    if out.first().is_some_and(|w| w.0 == 'N') {
        out.remove(0);
    }
    out
}

/// Walk a program: every move is given to `emit` as its two ends and
/// its kind — in a program that `prints`, a move that pushes no
/// filament is travel. Positions are absolute or relative as the program says
/// (G90/G91, M82/M83, G92); arcs (G2/G3, by centre or radius) are given
/// as short straight moves.
fn walk(text: &str, prints: bool, mut emit: impl FnMut([f64; 3], [f64; 3], Move)) -> Program {
    let mut p = Program::default();
    let (mut pos, mut e) = ([0f64; 3], 0f64);
    let (mut absolute, mut absolute_e, mut mode, mut plane) = (true, true, 0i64, 17i64);
    for line in text.lines() {
        let w = words(line);
        if w.is_empty() {
            continue;
        }
        let get = |letter: char| w.iter().find(|x| x.0 == letter).map(|x| x.1);
        let mut moves = false;
        for (letter, v) in &w {
            match (letter, *v as i64) {
                ('G', 0..=3) if v.fract() == 0.0 => {
                    mode = *v as i64;
                    moves = true;
                }
                ('G', 17..=19) => plane = *v as i64,
                ('G', 20) => p.inches = true,
                ('G', 21) => p.inches = false,
                ('G', 90) => (absolute, absolute_e) = (true, true),
                ('G', 91) => (absolute, absolute_e) = (false, false),
                ('G', 92) => {
                    for (i, axis) in ['X', 'Y', 'Z'].iter().enumerate() {
                        pos[i] = get(*axis).unwrap_or(pos[i]);
                    }
                    e = get('E').unwrap_or(e);
                    moves = false;
                }
                ('G', 28) => {
                    // Home: the named axes, or all of them.
                    let named = ['X', 'Y', 'Z'].map(|a| get(a).is_some());
                    for i in 0..3 {
                        if named[i] || named == [false; 3] {
                            pos[i] = 0.0;
                        }
                    }
                    moves = false;
                }
                ('M', 82) => absolute_e = true,
                ('M', 83) => absolute_e = false,
                ('T', t) => _ = p.tools.insert(t),
                ('F', _) => p.feed = Some(p.feed.map_or((*v, *v), |(lo, hi)| (lo.min(*v), hi.max(*v)))),
                ('S', _)
                    if get('M').is_some_and(|m| m == 3.0 || m == 4.0) || get('M').is_none() && get('G').is_none() =>
                {
                    p.spindle = Some(p.spindle.map_or((*v, *v), |(lo, hi)| (lo.min(*v), hi.max(*v))))
                }
                _ => {}
            }
        }
        // A line of coordinates alone moves in the mode still in force.
        let coords = ['X', 'Y', 'Z'].map(get);
        if !(moves || coords.iter().any(Option::is_some) && get('G').is_none() && get('M').is_none()) {
            continue;
        }
        let mut to = pos;
        for i in 0..3 {
            if let Some(v) = coords[i] {
                to[i] = if absolute { v } else { pos[i] + v };
            }
        }
        let pushed = match get('E') {
            Some(v) if absolute_e => {
                let d = v - e;
                e = v;
                d
            }
            Some(v) => v,
            None => 0.0,
        };
        if pushed > 0.0 {
            p.extruded += pushed;
            p.prints = true;
        }
        let kind = if mode == 0 || prints && pushed <= 0.0 { Move::Travel } else { Move::Work };
        let centre = match (get('I'), get('J'), get('R')) {
            _ if mode < 2 => None,
            (None, None, Some(r)) => {
                // The centre `r` from both ends, on the side the turn
                // and the radius' sign choose.
                let (dx, dy) = (to[0] - pos[0], to[1] - pos[1]);
                let chord = dx.hypot(dy);
                let h =
                    (r * r - chord * chord / 4.0).max(0.0).sqrt() * if (mode == 2) == (r > 0.0) { -1.0 } else { 1.0 };
                (chord > 0.0).then(|| [pos[0] + dx / 2.0 - dy / chord * h, pos[1] + dy / 2.0 + dx / chord * h])
            }
            (None, None, None) => None,
            (i, j, _) => Some([pos[0] + i.unwrap_or(0.0), pos[1] + j.unwrap_or(0.0)]),
        };
        if to == pos && centre.is_none() {
            continue;
        }
        match centre {
            Some(c) if plane == 17 => {
                let r = (pos[0] - c[0]).hypot(pos[1] - c[1]);
                let from = (pos[1] - c[1]).atan2(pos[0] - c[0]);
                let mut sweep = (to[1] - c[1]).atan2(to[0] - c[0]) - from;
                // Clockwise for G2; the same end twice is a full turn.
                if mode == 2 && sweep >= 0.0 {
                    sweep -= std::f64::consts::TAU;
                } else if mode == 3 && sweep <= 0.0 {
                    sweep += std::f64::consts::TAU;
                }
                let steps = ((sweep.abs() / 0.15).ceil() as usize).clamp(1, 48);
                let mut last = pos;
                for k in 1..=steps {
                    let t = k as f64 / steps as f64;
                    let a = from + sweep * t;
                    let next = if k == steps {
                        to
                    } else {
                        [c[0] + r * a.cos(), c[1] + r * a.sin(), pos[2] + (to[2] - pos[2]) * t]
                    };
                    emit(last, next, kind);
                    last = next;
                }
            }
            centre => {
                p.tilted_arcs += usize::from(centre.is_some());
                emit(pos, to, kind);
            }
        }
        pos = to;
    }
    p
}

/// What the slicer wrote in the program's comments, for the keys known
/// to mean what they say: `(key as shown, value)`.
fn slicer_facts(text: &str) -> Vec<(String, String)> {
    const KEYS: [&str; 22] = [
        "estimated printing time (normal mode)",
        "filament used [mm]",
        "filament used [g]",
        "filament used [cm3]",
        "filament cost",
        "total filament used [g]",
        "filament_type",
        "printer_model",
        "printer_settings_id",
        "nozzle_diameter",
        "layer_height",
        "first_layer_height",
        "fill_density",
        "temperature",
        "bed_temperature",
        "total layers count",
        "TIME",
        "Filament used",
        "LAYER_COUNT",
        "Layer height",
        "FLAVOR",
        "TARGET_MACHINE.NAME",
    ];
    let mut out: Vec<(String, String)> = Vec::new();
    let mut thumbnails = 0usize;
    // Slicers write their facts at both ends of the file.
    let edge = 400_000.min(text.len());
    let (mut head, mut tail) = (edge, text.len() - edge);
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    let parts = if tail <= head { vec![text] } else { vec![&text[..head], &text[tail..]] };
    for line in parts.iter().flat_map(|p| p.lines()) {
        let Some(comment) = line.trim_start().strip_prefix(';') else { continue };
        let comment = comment.trim();
        let lower = comment.to_ascii_lowercase();
        if lower.starts_with("thumbnail") && lower.contains("begin") {
            thumbnails += 1;
        } else if (lower.contains("generated by")
            || lower.starts_with("generated with")
            || lower.starts_with("sliced by"))
            && !out.iter().any(|o| o.0 == "written by")
        {
            out.insert(0, ("written by".into(), comment.to_string()));
        } else if let Some((key, value)) = comment.split_once(['=', ':']) {
            let (key, value) = (key.trim(), value.trim());
            if KEYS.contains(&key) && !value.is_empty() && !out.iter().any(|o| o.0 == key) {
                let value = match (key, value.parse::<u64>()) {
                    ("TIME", Ok(seconds)) => util::duration(seconds * 1000),
                    _ => value.to_string(),
                };
                out.push((key.to_string(), value));
            }
        }
    }
    if thumbnails > 0 {
        out.push((
            "thumbnails".into(),
            format!("{thumbnails} embedded by the slicer (the picture here is the toolpath)"),
        ));
    }
    out
}

/// A G-code program: a print drawn in depth, its layers coloured by
/// height; any other program drawn from above, its cuts coloured by
/// depth and its rapids pale.
fn gcode(doc: Doc, b: &[u8]) -> Doc {
    let (text, _) = util::decode(b);
    // Once to count and measure, once to keep an even sample.
    let (mut work, mut travel) = (0u64, 0u64);
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let (mut cut_length, mut layers) = (0f64, BTreeSet::new());
    let prints = walk(&text, false, |_, _, _| {}).prints;
    let program = walk(&text, prints, |a, to, kind| match kind {
        Move::Work => {
            work += 1;
            // A plunge starts at the height of the rapid before it: the
            // depth of a cut is where it ends.
            for (p, axes) in [(a, 2), (to, 3)] {
                for i in 0..axes {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            }
            cut_length += ((to[0] - a[0]).powi(2) + (to[1] - a[1]).powi(2) + (to[2] - a[2]).powi(2)).sqrt();
            if layers.len() < 100_000 && a[2] == to[2] {
                layers.insert((to[2] * 1000.0).round() as i64);
            }
        }
        Move::Travel => travel += 1,
    });
    let unit = if program.inches { "in" } else { "mm" };
    let mut doc = doc;
    for (k, v) in slicer_facts(&text) {
        doc = doc.meta(k, v);
    }
    if work == 0 {
        return doc
            .summary("G-code · no moves that cut or print")
            .body(Body::unsupported("the program makes no cutting or printing move to draw; its text is under `s`"));
    }
    let size = format!("{} × {} × {} {unit}", length(hi[0] - lo[0]), length(hi[1] - lo[1]), length(hi[2] - lo[2]));
    doc =
        doc.meta("moves", format!("{work} that {}, {travel} travelling", if program.prints { "print" } else { "cut" }));
    doc = doc.meta("work envelope", &size).meta("units", if program.inches { "inches (G20)" } else { "millimetres" });
    if let Some((lo, hi)) = program.feed {
        doc = doc.meta("feed rate", if lo == hi { length(lo) } else { format!("{} to {}", length(lo), length(hi)) });
    }
    if let Some((lo, hi)) = program.spindle {
        doc = doc.meta(
            "spindle or power (S)",
            if lo == hi { length(lo) } else { format!("{} to {}", length(lo), length(hi)) },
        );
    }
    if !program.tools.is_empty() {
        doc = doc.meta("tools", program.tools.iter().take(20).map(|t| format!("T{t}")).collect::<Vec<_>>().join(", "));
    }
    if program.tilted_arcs > 0 {
        doc = doc.note(format!(
            "{} outside the XY plane drawn as straight moves",
            util::counted(program.tilted_arcs, "arc is", "arcs are")
        ));
    }
    let height = |z: f64| ((z - lo[2]) / (hi[2] - lo[2]).max(1e-12)) as f32;
    if program.prints {
        // The print in depth: what was extruded, each layer its colour.
        let stride = Scene::stride(work, 1_500_000);
        let mut s = Scene::new(Up::Z);
        let mut n = 0u64;
        walk(&text, true, |a, to, kind| {
            if kind == Move::Work {
                if n.is_multiple_of(stride) {
                    let (i, j) = (s.vert(a.map(|v| v as f32)), s.vert(to.map(|v| v as f32)));
                    s.line(i, j, cad::ramp(height(to[2])));
                }
                n += 1;
            }
        });
        s.line_total = work;
        let steps: Vec<i64> = layers.iter().zip(layers.iter().skip(1)).map(|(a, b)| b - a).collect();
        let mut sorted = steps.clone();
        sorted.sort_unstable();
        doc = doc.meta("layers", layers.len().to_string());
        if let Some(step) = sorted.get(sorted.len() / 2) {
            doc = doc.meta(
                "layer height",
                format!("{} {unit} (the usual step between layers)", length(*step as f64 / 1000.0)),
            );
        }
        doc = doc.meta("filament", format!("{} {unit} pushed through the nozzle", length(program.extruded)));
        doc = doc.meta("view", "the extruded paths in depth, coloured by height from blue (first layer) to red (last); travel moves are left out");
        let summary = format!("G-code · 3D print · {} · {size}", util::counted(layers.len(), "layer", "layers"));
        return render3d::show(doc.summary(summary), &s, unit);
    }
    // From above: rapids first, pale, then the cuts over them.
    let (work_stride, travel_stride) = (Scene::stride(work, 100_000), Scene::stride(travel, 20_000));
    let mut sheet = Sheet::new(0xffffff);
    let flat = hi[2] - lo[2] < 1e-9;
    for pass in [Move::Travel, Move::Work] {
        let mut n = 0u64;
        walk(&text, false, |a, to, kind| {
            if kind != pass {
                return;
            }
            n += 1;
            let (a2, b2) = ([a[0], a[1]], [to[0], to[1]]);
            match kind {
                Move::Travel if n.is_multiple_of(travel_stride) => {
                    sheet.line(a2, b2, Style::stroke(0xb0bec5).alpha(0.6))
                }
                Move::Work if n.is_multiple_of(work_stride) && a2 != b2 => {
                    // Ten shades of depth, so paths of one depth join.
                    let shade = (height(to[2]) * 9.0).round() / 9.0;
                    sheet.line(a2, b2, Style::stroke(if flat { 0x1565c0 } else { cad::ramp(1.0 - shade) }));
                }
                _ => {}
            }
        });
    }
    if !flat {
        sheet.legend = vec![
            (format!("deepest, Z {}", length(lo[2])), cad::ramp(1.0)),
            (format!("highest cut, Z {}", length(hi[2])), cad::ramp(0.0)),
            ("rapid moves".into(), 0xb0bec5),
        ];
    }
    if work_stride > 1 || travel_stride > 1 {
        doc = doc.note(format!("one move in {work_stride} is drawn, sampled evenly through the whole program"));
    }
    doc = doc.meta("cutting length", format!("{} {unit}", length(cut_length)));
    doc = doc.meta("view", "from above: cuts coloured by depth, rapid moves pale");
    draw2d::show(
        doc.summary(format!(
            "G-code · toolpath · {} · {size}",
            util::counted(work as usize, "cutting move", "cutting moves")
        )),
        &sheet,
    )
}

// ---- embroidery ----

/// One thread: its colour, when the file names one, and its runs of
/// stitches.
type Thread = (Option<u32>, Vec<Vec<[f64; 2]>>);

/// A design as stitched: for each thread, its colour (when the file
/// names one) and its runs of stitches, in tenths of a millimetre.
#[derive(Default)]
struct Design {
    threads: Vec<Thread>,
    stitches: usize,
    jumps: usize,
}

impl Design {
    /// The needle goes to `to`: sewing there, or carried over.
    fn step(&mut self, to: [f64; 2], sew: bool) {
        if self.threads.is_empty() {
            self.threads.push((None, vec![vec![[0.0; 2]]]));
        }
        let runs = &mut self.threads.last_mut().expect("a thread was just pushed").1;
        if sew {
            self.stitches += 1;
            runs.last_mut().expect("a thread has a run").push(to);
        } else {
            self.jumps += 1;
            // A run of one point is where the needle only passed.
            match runs.last_mut().filter(|r| r.len() <= 1) {
                Some(r) => *r = vec![to],
                None => runs.push(vec![to]),
            }
        }
    }

    /// The next thread, starting where the last one stopped.
    fn change(&mut self, at: [f64; 2]) {
        self.threads.push((None, vec![vec![at]]));
    }
}

/// Brother's thread chart, which a PEC block's colour numbers index.
const PEC_THREADS: [u32; 64] = [
    0x1a0a94, 0x0f75ff, 0x00934c, 0xbabdfe, 0xec0000, 0xe4995a, 0xcc48ab, 0xfdc4fa, 0xdd84cd, 0x6bd38a, 0xe4a945,
    0xffbd42, 0xffe600, 0x6cd900, 0xc1a941, 0xb5ad97, 0xba9c5f, 0xfaf59e, 0x808080, 0x000000, 0x001cdf, 0xdf00b8,
    0x626262, 0x69260d, 0xff0060, 0xbf8200, 0xf39178, 0xff6805, 0xf0f0f0, 0xc832cd, 0xb0bf9b, 0x65bfeb, 0xffba04,
    0xfff06c, 0xfeca15, 0xf38101, 0x37a923, 0x23465f, 0xa6a695, 0xcebfa6, 0x96aa02, 0xffe3c6, 0xff99d7, 0x007004,
    0xedccfb, 0xc089d8, 0xe7d9b4, 0xe90e86, 0xcf6829, 0x408615, 0xdb1797, 0xffa704, 0xb9ffff, 0x228927, 0xb612cd,
    0x00aa00, 0xfea9dc, 0xfed510, 0x0097df, 0xffff84, 0xcfe774, 0xffc864, 0xffc8c8, 0xffc8c8,
];

/// A Tajima DST: a text header, then three bytes a stitch, each bit a
/// step of 1, 3, 9, 27 or 81 tenths of a millimetre.
fn dst(b: &[u8]) -> (Design, Vec<(String, String)>) {
    let header = util::decode(b.get(..512.min(b.len())).unwrap_or_default()).0;
    let field = |key: &str| {
        header
            .split(['\r', '\n'])
            .find_map(|l| l.trim().strip_prefix(key))
            .map(|v| v.trim().trim_end_matches('\u{1a}').trim().to_string())
    };
    let mut facts = Vec::new();
    for (key, name) in
        [("LA:", "label"), ("ST:", "stitches the header counts"), ("CO:", "colour changes the header counts")]
    {
        if let Some(v) = field(key).filter(|v| !v.is_empty()) {
            facts.push((name.to_string(), v.trim_start_matches('0').to_string()));
        }
    }
    let mut d = Design::default();
    let mut pos = [0f64; 2];
    for s in b.get(512..).unwrap_or_default().as_chunks::<3>().0 {
        if s[2] & 0xf3 == 0xf3 {
            break;
        }
        let bit = |byte: u8, n: u8| f64::from(byte >> n & 1);
        let x = bit(s[0], 0) - bit(s[0], 1)
            + 9.0 * (bit(s[0], 2) - bit(s[0], 3))
            + 3.0 * (bit(s[1], 0) - bit(s[1], 1))
            + 27.0 * (bit(s[1], 2) - bit(s[1], 3))
            + 81.0 * (bit(s[2], 2) - bit(s[2], 3));
        let y = bit(s[0], 7) - bit(s[0], 6)
            + 9.0 * (bit(s[0], 5) - bit(s[0], 4))
            + 3.0 * (bit(s[1], 7) - bit(s[1], 6))
            + 27.0 * (bit(s[1], 5) - bit(s[1], 4))
            + 81.0 * (bit(s[2], 5) - bit(s[2], 4));
        pos = [pos[0] + x, pos[1] + y];
        match (s[2] & 0x80 != 0, s[2] & 0x40 != 0) {
            // Both bits: the machine stops for the next thread.
            (true, true) => d.change(pos),
            (true, false) => d.step(pos, false),
            _ => d.step(pos, true),
        }
    }
    (d, facts)
}

/// A Brother PES or PEC: the PEC block's stitches — a short step in
/// one byte, a long one in two — and its thread numbers.
fn pes(b: &[u8]) -> (Design, Vec<(String, String)>) {
    let mut facts = Vec::new();
    let pec = if b.starts_with(b"#PEC") {
        8
    } else {
        facts.push((
            "PES version".to_string(),
            String::from_utf8_lossy(b.get(4..8).unwrap_or_default()).trim_start_matches('0').to_string(),
        ));
        cad::u32le(b, 8).unwrap_or(0) as usize
    };
    let at = |i: usize| b.get(pec.saturating_add(i)).copied();
    let label = cad::cstr(b.get(pec..pec.saturating_add(19)).unwrap_or_default());
    if let Some(name) = label.strip_prefix("LA:").map(str::trim).filter(|n| !n.is_empty()) {
        facts.push(("label".to_string(), name.to_string()));
    }
    let count = at(48).map_or(0, |n| usize::from(n) + 1);
    let colors: Vec<u32> = (0..count)
        .filter_map(|i| at(49 + i))
        .map(|n| PEC_THREADS[(usize::from(n).max(1) - 1) % PEC_THREADS.len()])
        .collect();
    let mut d = Design::default();
    let (mut pos, mut i, mut thread) = ([0f64; 2], pec.saturating_add(532), 0usize);
    d.change(pos);
    d.threads[0].0 = colors.first().copied();
    // One coordinate: seven bits signed, or twelve with flags above.
    let coordinate = |i: &mut usize| -> Option<(f64, bool)> {
        let v = *b.get(*i)?;
        if v & 0x80 == 0 {
            *i += 1;
            return Some((if v > 63 { f64::from(v) - 128.0 } else { f64::from(v) }, false));
        }
        let low = *b.get(*i + 1)?;
        *i += 2;
        let n = i32::from(v & 0x0f) << 8 | i32::from(low);
        Some((f64::from(if n & 0x800 != 0 { n - 0x1000 } else { n }), v & 0x30 != 0))
    };
    while let (Some(a), Some(c)) = (b.get(i).copied(), b.get(i + 1).copied()) {
        if a == 0xff {
            break;
        }
        if a == 0xfe && c == 0xb0 {
            i += 3;
            thread += 1;
            d.change(pos);
            d.threads.last_mut().expect("just pushed").0 = colors.get(thread).copied();
            continue;
        }
        let (Some((x, jx)), Some((y, jy))) = (coordinate(&mut i), coordinate(&mut i)) else { break };
        // The file's y runs down the hoop.
        pos = [pos[0] + x, pos[1] - y];
        d.step(pos, !(jx || jy));
    }
    (d, facts)
}

/// An embroidery design drawn as its stitches, thread by thread.
fn embroidery(doc: Doc, b: &[u8], id: &str) -> Doc {
    let (design, facts) = if id == "dst" { dst(b) } else { pes(b) };
    let mut sheet = Sheet::new(0xf4f1ea);
    let named = design.threads.iter().any(|t| t.0.is_some());
    let threads: Vec<&Thread> = design.threads.iter().filter(|t| t.1.iter().any(|r| r.len() > 1)).collect();
    for (n, (color, runs)) in threads.iter().enumerate() {
        let color = color.unwrap_or(cad::tint(n));
        for run in runs.iter().filter(|r| r.len() > 1) {
            // Tenths of a millimetre become millimetres; thread is
            // about a third of one wide.
            let pts: Vec<[f64; 2]> = run.iter().map(|p| [p[0] / 10.0, p[1] / 10.0]).collect();
            sheet.poly(&pts, false, Style::wide(color, 0.3));
        }
        if n < 12 {
            sheet.legend.push((format!("thread {}", n + 1), color));
        }
    }
    let mut doc = doc;
    for (k, v) in facts {
        doc = doc.meta(k, v);
    }
    doc = doc
        .meta("stitches", design.stitches.to_string())
        .meta("jumps", design.jumps.to_string())
        .meta("threads", threads.len().to_string());
    if let Some((lo, hi)) = sheet.bounds() {
        doc = doc.meta("extent", format!("{} × {} mm", length(hi[0] - lo[0]), length(hi[1] - lo[1])));
    }
    if !named && !threads.is_empty() {
        doc =
            doc.note("the file names no thread colours: each thread is drawn in a colour of its own, not the design's");
    }
    let kind = if id == "dst" { "Tajima" } else { "Brother" };
    let summary = format!(
        "{kind} embroidery · {} · {}",
        util::counted(design.stitches, "stitch", "stitches"),
        util::counted(threads.len(), "thread", "threads")
    );
    draw2d::show(doc.summary(summary), &sheet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::read;
    use crate::detect::detect_name;

    fn meta(doc: &Doc, k: &str) -> String {
        doc.meta.iter().find(|m| m.k == k).map(|m| m.v.clone()).unwrap_or_default()
    }

    #[test]
    fn words_and_moves_are_read_as_a_machine_reads_them() {
        assert_eq!(
            words("N10 G1X10Y-5.5 F1200 (fast) E.5*71 ; go"),
            [('G', 1.0), ('X', 10.0), ('Y', -5.5), ('F', 1200.0), ('E', 0.5)]
        );
        // Relative moves, a mode that stays in force, a quarter arc by
        // its centre and the same by its radius.
        let mut ends = Vec::new();
        let p = walk(
            "G91\nG1 X10\nX5\nG90\nG0 X0 Y0\nG3 X10 Y10 I0 J10\nG2 X20 Y0 R10\nT2 M6\nM3 S9000\n",
            false,
            |_, to, kind| ends.push((to.map(|v| v.round() as i64), kind == Move::Work)),
        );
        assert_eq!(ends[..3], [([10, 0, 0], true), ([15, 0, 0], true), ([0, 0, 0], false)]);
        assert_eq!(ends.last(), Some(&([20, 0, 0], true)));
        // The arc by centre bulges through (7, 3): right of the chord.
        assert!(ends.contains(&([10, 10, 0], true)) && ends.len() > 12, "{ends:?}");
        assert_eq!((p.tools.len(), p.spindle, p.prints), (1, Some((9000.0, 9000.0)), false));
    }

    /// A print: its layers counted, its filament summed across a reset,
    /// its slicer's comments read; drawn in depth.
    #[test]
    fn a_print_is_drawn_in_depth_with_its_slicers_facts() {
        let g = "; generated by PrusaSlicer 2.7.1 on 2024-05-01\n; thumbnail begin 16x16 100\n; AAAA\n; thumbnail end\nM82\nG28\nG1 Z0.2 F3000\n\
                 G1 X0 Y0\nG1 X10 Y0 E1\nG1 X10 Y10 E2\nG92 E0\nG1 Z0.4\nG1 X0 Y10 E1\nG1 X0 Y0 E2.5\n\
                 ; estimated printing time (normal mode) = 1h 2m\n; filament_type = PETG\n; secret_key = 1\n";
        assert_eq!(detect_name(g.as_bytes(), "x.gcode").format.id, "gcode");
        assert_eq!(detect_name(g.as_bytes(), "x.txt").format.id, "gcode");
        let p = crate::scratch::file("a.gcode", g);
        let doc = read(&p, Some("gcode")).unwrap();
        assert_eq!(doc.summary, "G-code · 3D print · 2 layers · 10 × 10 × 0.2 mm");
        assert_eq!(
            (meta(&doc, "filament"), meta(&doc, "filament_type")),
            ("4.5 mm pushed through the nozzle".into(), "PETG".into())
        );
        assert_eq!(meta(&doc, "estimated printing time (normal mode)"), "1h 2m");
        assert!(meta(&doc, "written by").contains("PrusaSlicer 2.7.1") && meta(&doc, "thumbnails").starts_with("1 "));
        assert!(meta(&doc, "secret_key").is_empty() && meta(&doc, "layer height").starts_with("0.2 mm"));
        assert!(matches!(doc.body, Body::Image { .. }));
    }

    /// A milling program is drawn from above; text that is no program
    /// is not G-code, and neither are a Gerber or a drill file.
    #[test]
    fn a_cut_is_drawn_from_above() {
        let g = "%\nO1000 (POCKET)\nG21 G90 G17\nT1 M6\nS12000 M3\nG0 X0 Y0 Z5\nG1 Z-1 F200\nG1 X20 F600\nG2 X20 Y10 I0 J5\nG1 X0\nG1 Z-2\nG1 Y0\nG0 Z5\nM30\n%\n";
        assert_eq!(detect_name(g.as_bytes(), "x.nc").format.id, "gcode");
        assert!(detect_name(g.as_bytes(), "x.nc").mismatch().is_none());
        for other in [
            "Dear G,\nM is here\nX marks the spot\n",
            "G04 a Gerber*\n%FSLAX24Y24*%\nG01X1Y1D01*\n",
            "M48\nT1C0.8\n%\nT1\nX1Y1\nM30\n",
        ] {
            assert_ne!(detect_name(other.as_bytes(), "x.txt").format.id, "gcode", "{other}");
        }
        let p = crate::scratch::file("a.nc", g);
        let doc = read(&p, Some("gcode")).unwrap();
        assert!(
            doc.summary.starts_with("G-code · toolpath · ") && doc.summary.ends_with("20 × 10 × 1 mm"),
            "{}",
            doc.summary
        );
        assert_eq!((meta(&doc, "tools"), meta(&doc, "spindle or power (S)")), ("T1".into(), "12000".into()));
        let Body::Image { src, .. } = &doc.body else { panic!("{:?}", doc.body) };
        let svg = String::from_utf8(util::unbase64(src.split_once(";base64,").unwrap().1).unwrap()).unwrap();
        assert!(svg.contains("deepest, Z -2") && svg.contains("rapid moves"), "{svg}");
        for end in 0..g.len() {
            let p = crate::scratch::file("cut.nc", &g[..end]);
            read(&p, Some("gcode")).unwrap();
        }
    }

    /// Three DST stitches right, a jump up, a thread change, then one
    /// left: steps add up bit by bit.
    #[test]
    fn a_dst_design_is_drawn_stitch_by_stitch() {
        let mut file = format!("LA:{:<16}\rST:{:>7}\rCO:{:>3}\r", "ROSE", 5, 1).into_bytes();
        file.resize(512, b' ');
        // +10 x three times (9 + 1), a jump of +81 y, a stop, -30 x (-27 - 3).
        file.extend([0x05, 0, 0x03, 0x05, 0, 0x03, 0x05, 0, 0x03, 0, 0, 0xa3, 0, 0, 0xc3, 0, 0x0a, 0x03, 0, 0, 0xf3]);
        assert_eq!(detect_name(&file, "x.bin").format.id, "dst");
        let p = crate::scratch::file("a.dst", &file);
        let doc = read(&p, Some("dst")).unwrap();
        assert_eq!(doc.summary, "Tajima embroidery · 4 stitches · 2 threads");
        assert_eq!(
            (meta(&doc, "label"), meta(&doc, "jumps"), meta(&doc, "stitches the header counts")),
            ("ROSE".into(), "1".into(), "5".into())
        );
        // 3 mm across and 0 high, then 3 mm back 8.1 mm above; thread 0.3 wide.
        assert_eq!(meta(&doc, "extent"), "3.3 × 8.4 mm");
        assert!(doc.notes[0].contains("names no thread colours"));
        for end in (0..file.len()).step_by(3) {
            let p = crate::scratch::file("cut.dst", &file[..end]);
            read(&p, Some("dst")).unwrap();
        }
    }

    /// A PES points at its PEC block: threads by Brother's numbers,
    /// short and long steps, a colour change.
    #[test]
    fn a_pes_design_sews_in_its_thread_colours() {
        let mut file = b"#PES0001".to_vec();
        file.extend(100u32.to_le_bytes());
        file.resize(100, 0);
        let mut pec = format!("LA:{:<16}\r", "LEAF").into_bytes();
        pec.resize(48, b' ');
        // Two threads: red (5), then black (20).
        pec.extend([1, 5, 20]);
        pec.resize(532, 0x20);
        // +20 x; a long +200 x; change; a jump -100 y (up); +10 y; end.
        pec.extend([20, 0, 0x80, 200, 0, 0xfe, 0xb0, 1, 0, 0x9f, 0x9c, 0, 10, 0xff]);
        file.extend(&pec);
        assert_eq!(detect_name(&file, "x.bin").format.id, "pes");
        let p = crate::scratch::file("a.pes", &file);
        let doc = read(&p, Some("pes")).unwrap();
        assert_eq!(doc.summary, "Brother embroidery · 3 stitches · 2 threads");
        assert_eq!(
            (meta(&doc, "label"), meta(&doc, "jumps"), meta(&doc, "PES version")),
            ("LEAF".into(), "1".into(), "1".into())
        );
        // 22 mm across; the jump goes 10 mm up, the stitch 1 mm back down.
        assert_eq!(meta(&doc, "extent"), "22.3 × 10.3 mm");
        let Body::Image { src, .. } = &doc.body else { panic!() };
        let svg = String::from_utf8(util::unbase64(src.split_once(";base64,").unwrap().1).unwrap()).unwrap();
        assert!(svg.contains("#ec0000") && svg.contains("#000000") && doc.notes.is_empty(), "{svg}");
        for end in (0..file.len()).step_by(5) {
            let p = crate::scratch::file("cut.pes", &file[..end]);
            read(&p, Some("pes")).unwrap();
        }
    }
}
