//! The map every geodata reader draws: points, lines and areas in
//! longitude/latitude (or a projected system's own units) as one SVG,
//! fitted to its bounds, with a graticule, a scale bar and a few names.
//!
//! Longitude/latitude is drawn in Web Mercator up to 85° and
//! equirectangular past it; projected coordinates as they are, north up.
//! A map of millions of vertices is sampled down to [`VERTEX_CAP`], and
//! says so.

use crate::plot::{self, PALETTE, esc, num};
use crate::schema::{Body, Doc};

/// A position: `(x, y)` — longitude and latitude in degrees, or easting
/// and northing.
pub type P = (f64, f64);

/// The most line and ring vertices one map draws.
pub const VERTEX_CAP: usize = 60_000;
/// The most points one map draws.
pub const PIN_CAP: usize = 8_000;
/// The most names one map writes beside its points.
pub const LABEL_CAP: usize = 24;

/// One named point.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pin {
    pub at: P,
    pub name: String,
}

/// What a file's geometry adds up to.
#[derive(Clone, Debug, Default)]
pub struct Map {
    pub pins: Vec<Pin>,
    /// Open paths: tracks, routes, roads. With each, its palette index.
    pub lines: Vec<(Vec<P>, usize)>,
    /// Areas: each a list of rings (the first its outline, the rest its
    /// holes). With each, its palette index.
    pub areas: Vec<(Vec<Vec<P>>, usize)>,
    /// The coordinates are projected, not longitude/latitude.
    pub projected: bool,
    /// Lines are journeys: each gets a start and an end mark.
    pub journeys: bool,
    /// The true counts, when the reader kept fewer shapes than the file
    /// holds: `(points, lines, areas)`.
    pub total: Option<(usize, usize, usize)>,
}

fn finite(p: &P) -> bool {
    p.0.is_finite() && p.1.is_finite()
}

impl Map {
    /// A point, kept when its position is finite.
    pub fn pin(&mut self, at: P, name: impl Into<String>) {
        if finite(&at) {
            self.pins.push(Pin { at, name: name.into() });
        }
    }

    /// A path of two or more finite positions (one alone is a point).
    pub fn line(&mut self, points: impl IntoIterator<Item = P>, tone: usize) {
        let points: Vec<P> = points.into_iter().filter(finite).collect();
        match points.len() {
            0 => {}
            1 => self.pin(points[0], ""),
            _ => self.lines.push((points, tone)),
        }
    }

    /// An area by its rings; a ring of fewer than three positions is no
    /// ring.
    pub fn area(&mut self, rings: impl IntoIterator<Item = Vec<P>>, tone: usize) {
        let rings: Vec<Vec<P>> = rings
            .into_iter()
            .map(|r| r.into_iter().filter(finite).collect::<Vec<P>>())
            .filter(|r| r.len() >= 3)
            .collect();
        if !rings.is_empty() {
            self.areas.push((rings, tone));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pins.is_empty() && self.lines.is_empty() && self.areas.is_empty()
    }

    fn positions(&self) -> impl Iterator<Item = &P> {
        self.pins
            .iter()
            .map(|p| &p.at)
            .chain(self.lines.iter().flat_map(|l| &l.0))
            .chain(self.areas.iter().flat_map(|a| a.0.iter().flatten()))
    }

    /// `(west, south, east, north)` of everything, or `None` of nothing.
    pub fn bounds(&self) -> Option<(f64, f64, f64, f64)> {
        self.positions().fold(None, |b, (x, y)| {
            let (w, s, e, n) = b.unwrap_or((*x, *y, *x, *y));
            Some((w.min(*x), s.min(*y), e.max(*x), n.max(*y)))
        })
    }

    /// Whether the positions can be longitude/latitude at all.
    pub fn in_degrees(&self) -> bool {
        !self.projected
            && self
                .bounds()
                .is_some_and(|(w, s, e, n)| w >= -180.0001 && e <= 360.0001 && s >= -90.0001 && n <= 90.0001)
    }

    /// The map as an SVG with its pixel size, and a note when it was
    /// sampled; `None` when it holds nothing.
    pub fn svg(&self) -> Option<(String, u32, u32, Option<String>)> {
        let (mut w, mut s, mut e, mut n) = self.bounds()?;
        let degrees = self.in_degrees();
        let mercator = degrees && s > -85.0 && n < 85.0;
        // A point or a straight line still gets a frame around it.
        let least = if degrees { 0.002 } else { ((e - w).max(n - s) * 0.02).max(1e-9) };
        if e - w < least {
            (w, e) = ((w + e) / 2.0 - least / 2.0, (w + e) / 2.0 + least / 2.0);
        }
        if n - s < least {
            (s, n) = ((s + n) / 2.0 - least / 2.0, (s + n) / 2.0 + least / 2.0);
        }
        let project = move |(x, y): P| -> P {
            if mercator {
                (x.to_radians(), (std::f64::consts::FRAC_PI_4 + y.to_radians() / 2.0).tan().ln())
            } else if degrees {
                // Equirectangular, true at the middle latitude.
                (x.to_radians() * ((s + n) / 2.0).to_radians().cos().max(0.05), y.to_radians())
            } else {
                (x, y)
            }
        };
        let ((px0, py0), (px1, py1)) = (project((w, s)), project((e, n)));
        let (mut gx, mut gy) = (px1 - px0, py1 - py0);
        // No sliver: the short side is at least a third of the long one.
        let (cx, cy) = ((px0 + px1) / 2.0, (py0 + py1) / 2.0);
        gx = gx.max(gy / 3.0);
        gy = gy.max(gx / 3.0);
        let (left, top, right, bottom) = (64.0, 12.0, 14.0, 30.0);
        let scale = (840.0 / gx).min(760.0 / gy) * 0.94;
        let (plot_w, plot_h) = ((gx * scale / 0.94).round(), (gy * scale / 0.94).round());
        let (width, height) = (left + plot_w + right, top + plot_h + bottom);
        let at = move |p: P| -> P {
            let (x, y) = project(p);
            (left + plot_w / 2.0 + (x - cx) * scale, top + plot_h / 2.0 - (y - cy) * scale)
        };

        let vertices: usize = self.lines.iter().map(|l| l.0.len()).sum::<usize>()
            + self.areas.iter().flat_map(|a| &a.0).map(Vec::len).sum::<usize>();
        let stride = vertices.div_ceil(VERTEX_CAP).max(1);
        let pin_stride = self.pins.len().div_ceil(PIN_CAP).max(1);
        let mut o = String::with_capacity(4096 + vertices / stride * 14 + self.pins.len() / pin_stride * 60);
        o.push_str(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\" \
             font-family=\"sans-serif\" font-size=\"11\"><rect width=\"{width}\" height=\"{height}\" fill=\"#fff\"/>\
             <rect x=\"{left}\" y=\"{top}\" width=\"{plot_w}\" height=\"{plot_h}\" fill=\"#f4f7fa\"/>\
             <clipPath id=\"m\"><rect x=\"{left}\" y=\"{top}\" width=\"{plot_w}\" height=\"{plot_h}\"/></clipPath>"
        ));
        // The graticule, over what the frame really shows.
        let inverse_x = |px: f64| w + (px - at((w, s)).0) / (at((e, s)).0 - at((w, s)).0) * (e - w);
        let (vw, ve) = (inverse_x(left), inverse_x(left + plot_w));
        let degree = |v: f64, pos: char, neg: char| match (degrees, v == 0.0) {
            (true, true) => "0°".to_string(),
            (true, false) => format!("{}°{}", num(v.abs()), if v < 0.0 { neg } else { pos }),
            (false, _) => num(v),
        };
        for t in plot::ticks(vw, ve, 5) {
            let x = at((t, s)).0;
            o.push_str(&format!(
                "<line x1=\"{x:.1}\" y1=\"{top}\" x2=\"{x:.1}\" y2=\"{:.1}\" stroke=\"#d5dde5\"/>\
                 <text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#555\">{}</text>",
                top + plot_h,
                top + plot_h + 15.0,
                degree(t, 'E', 'W')
            ));
        }
        // Latitude lines by search: Mercator is not linear in latitude.
        let span_y = (n - s) * plot_h / (at((w, s)).1 - at((w, n)).1).max(1e-9);
        let mid = (s + n) / 2.0;
        for t in plot::ticks(mid - span_y / 2.0, mid + span_y / 2.0, 5) {
            let y = at((w, t)).1;
            if !(top..=top + plot_h).contains(&y) {
                continue;
            }
            o.push_str(&format!(
                "<line x1=\"{left}\" y1=\"{y:.1}\" x2=\"{:.1}\" y2=\"{y:.1}\" stroke=\"#d5dde5\"/>\
                 <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"#555\">{}</text>",
                left + plot_w,
                left - 5.0,
                y + 4.0,
                degree(t, 'N', 'S')
            ));
        }

        o.push_str("<g clip-path=\"url(#m)\">");
        let trace = |o: &mut String, ring: &[P], close: bool| {
            let last = ring.len() - 1;
            for (i, p) in ring.iter().enumerate().filter(|(i, _)| i % stride == 0 || *i == last) {
                let (x, y) = at(*p);
                o.push_str(&format!("{}{x:.1} {y:.1}", if i == 0 { 'M' } else { 'L' }));
            }
            if close {
                o.push('Z');
            }
        };
        for (rings, tone) in &self.areas {
            let c = PALETTE[tone % PALETTE.len()];
            o.push_str(&format!(
                "<path fill=\"{c}\" fill-opacity=\"0.18\" fill-rule=\"evenodd\" stroke=\"{c}\" stroke-width=\"1\" stroke-linejoin=\"round\" d=\""
            ));
            for ring in rings {
                trace(&mut o, ring, true);
            }
            o.push_str("\"/>");
        }
        let thick = if self.lines.len() > 200 { 1.0 } else { 2.0 };
        for (points, tone) in &self.lines {
            let c = PALETTE[tone % PALETTE.len()];
            o.push_str(&format!(
                "<path fill=\"none\" stroke=\"{c}\" stroke-width=\"{thick}\" stroke-linejoin=\"round\" stroke-linecap=\"round\" d=\""
            ));
            trace(&mut o, points, false);
            o.push_str("\"/>");
        }
        if self.journeys && self.lines.len() <= 12 {
            for (points, _) in &self.lines {
                let ((ax, ay), (bx, by)) = (at(points[0]), at(points[points.len() - 1]));
                o.push_str(&format!(
                    "<circle cx=\"{ax:.1}\" cy=\"{ay:.1}\" r=\"5\" fill=\"#2e7d32\" stroke=\"#fff\" stroke-width=\"1.5\"/>\
                     <rect x=\"{:.1}\" y=\"{:.1}\" width=\"9\" height=\"9\" fill=\"#c62828\" stroke=\"#fff\" stroke-width=\"1.5\"/>",
                    bx - 4.5,
                    by - 4.5
                ));
            }
        }
        let dense = self.pins.len() / pin_stride > 1500;
        for pin in self.pins.iter().step_by(pin_stride) {
            let (x, y) = at(pin.at);
            if dense {
                o.push_str(&format!("<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"1.6\" fill=\"#c62828\"/>"));
            } else {
                o.push_str(&format!(
                    "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"4\" fill=\"#c62828\" stroke=\"#fff\" stroke-width=\"1.2\"/>"
                ));
            }
        }
        // The boxes of the names written so far: one that would cover
        // another is left out, so no two are a smear.
        let mut written: Vec<(f64, f64, f64)> = Vec::new();
        for pin in self.pins.iter().filter(|p| !p.name.trim().is_empty()) {
            if written.len() >= LABEL_CAP {
                break;
            }
            let (x, y) = at(pin.at);
            // A name near the right edge is written to the left of its point.
            let (dx, anchor) = if x > left + plot_w * 0.75 { (-7.0, "end") } else { (7.0, "start") };
            let wide = short(pin.name.trim(), 32).chars().count() as f64 * 6.2;
            let (x0, x1) = if dx < 0.0 { (x - 7.0 - wide, x) } else { (x, x + 7.0 + wide) };
            if written.iter().any(|(a, b, wy)| x0 < *b && *a < x1 && (y - wy).abs() < 13.0) {
                continue;
            }
            written.push((x0, x1, y));
            o.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"{anchor}\" fill=\"#222\" stroke=\"#fff\" stroke-width=\"3\" \
                 paint-order=\"stroke\">{}</text>",
                x + dx,
                y + 4.0,
                esc(&short(pin.name.trim(), 32))
            ));
        }
        o.push_str("</g>");
        // A scale bar: a round length near a fifth of the width, true at
        // the middle latitude. A map of a continent has no one scale.
        if degrees && n - s < 30.0 {
            let km_per_px = 111.195 * mid.to_radians().cos() * (ve - vw) / plot_w;
            let want = km_per_px * plot_w / 5.0;
            if want.is_finite() && want > 0.0 {
                let mag = 10f64.powf(want.log10().floor());
                let km = [5.0, 2.0, 1.0].into_iter().map(|m| m * mag).find(|k| *k <= want).unwrap_or(mag);
                let (x, y, len) = (left + 12.0, top + plot_h - 12.0, km / km_per_px);
                let label = if km >= 1.0 { format!("{} km", num(km)) } else { format!("{} m", num(km * 1000.0)) };
                o.push_str(&format!(
                    "<path d=\"M{x:.1} {:.1}V{y:.1}H{:.1}V{:.1}\" fill=\"none\" stroke=\"#222\" stroke-width=\"1.5\"/>\
                     <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#222\" stroke=\"#fff\" stroke-width=\"3\" \
                     paint-order=\"stroke\">{label}</text>",
                    y - 5.0,
                    x + len,
                    y - 5.0,
                    x + len / 2.0,
                    y - 6.0
                ));
            }
        }
        o.push_str(&format!(
            "<rect x=\"{left}\" y=\"{top}\" width=\"{plot_w}\" height=\"{plot_h}\" fill=\"none\" stroke=\"#78909c\"/></svg>"
        ));
        let note = match (stride > 1, pin_stride > 1) {
            (false, false) => None,
            (lines, pins) => Some(format!(
                "the map is sampled: {}{}{}",
                if lines { format!("every {stride}. of {vertices} vertices") } else { String::new() },
                if lines && pins { ", " } else { "" },
                if pins { format!("every {pin_stride}. of {} points", self.pins.len()) } else { String::new() },
            )),
        };
        Some((o, width as u32, height as u32, note))
    }

    /// `doc` with the map as its body and what it holds as facts: its
    /// bounds and its counts. A file with no position says so.
    pub fn finish(self, mut doc: Doc) -> Doc {
        let (pins, lines, areas) = self.total.unwrap_or((self.pins.len(), self.lines.len(), self.areas.len()));
        for (k, n) in [("points", pins), ("lines", lines), ("areas", areas)] {
            if n > 0 {
                doc = doc.meta(k, n.to_string());
            }
        }
        if self.total.is_some_and(|t| t != (self.pins.len(), self.lines.len(), self.areas.len())) {
            doc = doc.note(format!(
                "the map draws the first {} of {} shapes",
                self.pins.len() + self.lines.len() + self.areas.len(),
                pins + lines + areas
            ));
        }
        let Some((w, s, e, n)) = self.bounds() else {
            return doc.note("no coordinates in it: nothing to draw").body(Body::None);
        };
        doc = if self.in_degrees() {
            doc.meta("bounds", format!("{} … {}", place((w, s)), place((e, n))))
        } else {
            doc.meta("bounds", format!("x {} … {}, y {} … {}", num(w), num(e), num(s), num(n)))
                .meta("coordinates", "projected: drawn in the file's own units")
        };
        match self.svg() {
            Some((svg, width, height, note)) => {
                if let Some(note) = note {
                    doc = doc.note(note);
                }
                doc.body(plot::svg_body(&svg, width, height))
            }
            None => doc.body(Body::None),
        }
    }
}

/// At most `n` chars of a name.
fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

/// A position as a person reads it: `48.8584° N, 2.2945° E`.
pub fn place((lon, lat): P) -> String {
    format!(
        "{:.5}° {}, {:.5}° {}",
        lat.abs(),
        if lat < 0.0 { 'S' } else { 'N' },
        lon.abs(),
        if lon < 0.0 { 'W' } else { 'E' }
    )
}

/// The great-circle distance between two longitude/latitude positions.
pub fn haversine_km(a: P, b: P) -> f64 {
    let (la, lb) = (a.1.to_radians(), b.1.to_radians());
    let (dlat, dlon) = (lb - la, (b.0 - a.0).to_radians());
    let h = (dlat / 2.0).sin().powi(2) + la.cos() * lb.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * 6371.0088 * h.sqrt().min(1.0).asin()
}

/// One recorded position of a journey.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fix {
    pub at: P,
    /// Metres above sea level.
    pub ele: Option<f64>,
    /// Seconds since 1970 (UTC).
    pub time: Option<f64>,
}

/// What a journey's fixes add up to.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Journey {
    pub fixes: usize,
    pub km: f64,
    /// Metres climbed and descended, steps under [`CLIMB_STEP`] ignored.
    pub gain: f64,
    pub loss: f64,
    pub low: Option<f64>,
    pub high: Option<f64>,
    pub start: Option<f64>,
    pub end: Option<f64>,
}

/// A height change smaller than this is a receiver's noise, not a climb.
pub const CLIMB_STEP: f64 = 3.0;

impl Journey {
    /// The journey of `segments`: lengths add inside a segment, never
    /// across the gap between two.
    pub fn of<'a>(segments: impl IntoIterator<Item = &'a [Fix]>) -> Self {
        let mut j = Journey::default();
        for seg in segments {
            let mut level: Option<f64> = None;
            for (i, f) in seg.iter().enumerate() {
                j.fixes += 1;
                if i > 0 {
                    j.km += haversine_km(seg[i - 1].at, f.at);
                }
                if let Some(e) = f.ele.filter(|e| e.is_finite()) {
                    j.low = Some(j.low.map_or(e, |l| l.min(e)));
                    j.high = Some(j.high.map_or(e, |h| h.max(e)));
                    match level {
                        Some(l) if e - l >= CLIMB_STEP => {
                            j.gain += e - l;
                            level = Some(e);
                        }
                        Some(l) if l - e >= CLIMB_STEP => {
                            j.loss += l - e;
                            level = Some(e);
                        }
                        None => level = Some(e),
                        _ => {}
                    }
                }
                if let Some(t) = f.time.filter(|t| t.is_finite()) {
                    j.start = Some(j.start.map_or(t, |s| s.min(t)));
                    j.end = Some(j.end.map_or(t, |e| e.max(t)));
                }
            }
        }
        j
    }

    /// The journey as facts on `doc`: length, climb, heights, times, speed.
    pub fn facts(&self, mut doc: Doc) -> Doc {
        if self.fixes == 0 {
            return doc;
        }
        doc = doc.meta("track points", self.fixes.to_string()).meta("length", km(self.km));
        if let (Some(lo), Some(hi)) = (self.low, self.high) {
            doc = doc
                .meta("elevation", format!("{} … {} m", num(lo.round()), num(hi.round())))
                .meta("climb", format!("{} m up, {} m down", num(self.gain.round()), num(self.loss.round())));
        }
        if let (Some(s), Some(e)) = (self.start, self.end) {
            doc = doc.meta("start", view_doc::utc(s as i64));
            // Under a second apart there is no duration to speak of.
            if e - s >= 1.0 {
                doc = doc
                    .meta("end", view_doc::utc(e as i64))
                    .meta("duration", crate::util::duration(((e - s) * 1000.0) as u64))
                    .meta(
                        "average speed",
                        format!("{} km/h", num((self.km / ((e - s) / 3600.0) * 10.0).round() / 10.0)),
                    );
            }
        }
        doc
    }
}

/// A length for a person: metres under a kilometre.
pub fn km(v: f64) -> String {
    if v < 1.0 {
        format!("{} m", num((v * 1000.0).round()))
    } else {
        format!("{} km", num((v * 100.0).round() / 100.0))
    }
}

/// An ISO 8601 instant (`2024-05-01T10:00:00Z`, with a fraction or an
/// offset) as seconds since 1970, UTC. A time with no zone is taken as UTC.
pub fn iso_time(s: &str) -> Option<f64> {
    let s = s.trim();
    let (date, time) = s.split_once(['T', 't', ' ']).unwrap_or((s, "00:00:00"));
    let mut d = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || !(0..=9999).contains(&y) {
        return None;
    }
    // The zone: `Z`, `+02:00`, `-0530`, or none.
    let (clock, offset) = match time.rfind(['Z', 'z', '+', '-']) {
        Some(i) if matches!(&time[i..i + 1], "Z" | "z") => (&time[..i], 0.0),
        Some(i) => {
            let z = time[i + 1..].replace(':', "");
            let (h, min) =
                (z.get(..2)?.parse::<f64>().ok()?, z.get(2..4).and_then(|m| m.parse::<f64>().ok()).unwrap_or(0.0));
            (&time[..i], (h * 3600.0 + min * 60.0) * if &time[i..i + 1] == "-" { -1.0 } else { 1.0 })
        }
        None => (time, 0.0),
    };
    let mut c = clock.splitn(3, ':').map(|p| p.parse::<f64>().ok());
    let (h, min, sec) = (c.next()??, c.next().flatten().unwrap_or(0.0), c.next().flatten().unwrap_or(0.0));
    if !(0.0..24.0).contains(&h) || !(0.0..60.0).contains(&min) || !(0.0..61.0).contains(&sec) {
        return None;
    }
    Some(days_from_civil(y, m, day) as f64 * 86400.0 + h * 3600.0 + min * 60.0 + sec - offset)
}

/// Days from 1970-01-01 to a Gregorian date.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARIS: P = (2.2945, 48.8584);
    const LONDON: P = (-0.1276, 51.5072);

    #[test]
    fn distances_and_times_are_true() {
        let d = haversine_km(PARIS, LONDON);
        assert!((d - 340.9).abs() < 1.0, "{d}");
        assert_eq!(iso_time("1970-01-02T00:00:00Z"), Some(86400.0));
        assert_eq!(iso_time("2024-05-01T12:00:00+02:00"), iso_time("2024-05-01T10:00:00Z"));
        assert_eq!(iso_time("2024-05-01T10:00:00.5Z").map(|t| t.fract()), Some(0.5));
        assert_eq!(iso_time("2000-03-01"), Some(951_868_800.0));
        for bad in ["", "yesterday", "2024-13-01T00:00:00Z", "2024-01-01T25:00:00Z"] {
            assert_eq!(iso_time(bad), None, "{bad}");
        }
        assert_eq!(place(PARIS), "48.85840° N, 2.29450° E");
    }

    #[test]
    fn a_journey_adds_up() {
        let fix = |at: P, ele: f64, time: f64| Fix { at, ele: Some(ele), time: Some(time) };
        let seg = [fix(PARIS, 35.0, 0.0), fix((2.2945, 48.8684), 36.0, 600.0), fix((2.2945, 48.8784), 85.0, 1200.0)];
        let j = Journey::of([&seg[..]]);
        assert!((j.km - 2.224).abs() < 0.01, "{}", j.km);
        assert_eq!((j.gain, j.loss, j.low, j.high), (50.0, 0.0, Some(35.0), Some(85.0)));
        let doc = j.facts(Doc::default());
        let get = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!(get("length"), Some("2.22 km"));
        assert_eq!(get("duration"), Some("20:00"));
        assert_eq!(get("average speed"), Some("6.7 km/h"));
        assert_eq!(get("climb"), Some("50 m up, 0 m down"));
    }

    #[test]
    fn a_map_draws_what_it_holds() {
        let mut m = Map { journeys: true, ..Map::default() };
        m.pin(PARIS, "Eiffel <Tower>");
        m.pin((f64::NAN, 1.0), "nowhere");
        m.line([PARIS, LONDON], 0);
        m.area(
            [vec![(0.0, 49.0), (1.0, 49.0), (1.0, 50.0), (0.0, 50.0)], vec![(0.2, 49.2), (0.4, 49.2), (0.4, 49.4)]],
            1,
        );
        m.area([vec![(0.0, 0.0), (1.0, 1.0)]], 0);
        assert_eq!((m.pins.len(), m.lines.len(), m.areas.len()), (1, 1, 1));
        let (svg, w, h, note) = m.svg().unwrap();
        assert!(note.is_none());
        assert!(w <= 920 && h <= 810, "{w}×{h}");
        assert_eq!(svg.matches("<path fill=\"none\" stroke=\"#1565c0\"").count(), 1, "one line");
        assert_eq!(svg.matches("fill-rule=\"evenodd\"").count(), 1, "one area");
        assert_eq!(svg.matches("r=\"4\"").count(), 1, "one pin");
        assert!(svg.contains("Eiffel &lt;Tower&gt;") && svg.contains(" km</text>") && svg.contains("°N"));
        let doc = m.finish(Doc::default());
        assert!(doc.meta.iter().any(|m| m.k == "bounds" && m.v.contains("° N")));
        assert!(matches!(doc.body, Body::Image { .. }));
    }

    #[test]
    fn a_huge_map_is_sampled_and_says_so() {
        let mut m = Map::default();
        m.line((0..500_000).map(|i| (f64::from(i) * 1e-5, (f64::from(i) * 0.01).sin())), 0);
        for i in 0..20_000 {
            m.pin((f64::from(i) * 1e-4, 0.5), "");
        }
        let (svg, _, _, note) = m.svg().unwrap();
        assert!(svg.len() < 2_000_000, "{}", svg.len());
        let note = note.unwrap();
        assert!(note.contains("every 9. of 500000 vertices") && note.contains("every 3. of 20000 points"), "{note}");
    }

    #[test]
    fn projected_single_and_empty_maps_hold() {
        let mut m = Map { projected: true, ..Map::default() };
        m.pin((500_000.0, 5_400_000.0), "one");
        let doc = m.clone().finish(Doc::default());
        assert!(doc.meta.iter().any(|m| m.k == "coordinates"));
        assert!(matches!(doc.body, Body::Image { .. }));
        let doc = Map::default().finish(Doc::default());
        assert!(matches!(doc.body, Body::None) && doc.notes[0].contains("nothing to draw"));
        // Past 85°: equirectangular, still finite.
        let mut polar = Map::default();
        polar.line([(0.0, -90.0), (180.0, 90.0)], 0);
        let (svg, ..) = polar.svg().unwrap();
        assert!(!svg.contains("NaN") && !svg.contains("inf"));
    }
}
