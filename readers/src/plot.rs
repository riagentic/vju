//! Drawing for the `geo` and `sci` readers: a chart with axes, a raster
//! stretched to grey, and the small things both need (numbers a person
//! reads, XML-safe text, bytes read at a checked offset).
//!
//! A drawing is an SVG or a PNG handed to the window as a `data:` URL
//! (`Body::Image`), bounded: a chart draws at most two points per pixel
//! column, a raster at most [`RASTER_SIDE`] pixels a side.

use crate::schema::Body;
use crate::util;

/// The series colours, in order (dark enough on the white page).
pub const PALETTE: [&str; 8] = ["#1565c0", "#c62828", "#2e7d32", "#6a1b9a", "#ef6c00", "#00838f", "#ad1457", "#4e342e"];

/// The longest side a raster is sent at: a bigger one is averaged down.
pub const RASTER_SIDE: usize = 1024;

/// Text safe inside SVG.
pub fn esc(s: &str) -> String {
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

/// A number as a person reads it: six significant digits at most, no
/// trailing zeros, an exponent only when it is very large or small.
pub fn num(v: f64) -> String {
    if !v.is_finite() {
        return if v.is_nan() {
            "NaN".into()
        } else if v > 0.0 {
            "∞".into()
        } else {
            "−∞".into()
        };
    }
    if v == 0.0 {
        return "0".into();
    }
    let a = v.abs();
    if !(1e-4..1e9).contains(&a) {
        let s = format!("{v:.3e}");
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
        return format!("{m}e{e}");
    }
    let digits = (5 - a.log10().floor() as i32).clamp(0, 9) as usize;
    let s = format!("{v:.digits$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// An SVG as the window's picture.
pub fn svg_body(svg: &str, width: u32, height: u32) -> Body {
    Body::Image { src: util::data_url("image/svg+xml", svg.as_bytes()), width, height, frames: 1 }
}

/// A raster as the window's picture: `pixels` is `width × height` grey
/// bytes (`channels` 1) or RGB triples (3), row by row from the top.
pub fn png_body(width: usize, height: usize, pixels: Vec<u8>, channels: usize) -> Option<Body> {
    let src = png_url(width, height, pixels, channels)?;
    Some(Body::Image { src, width: width as u32, height: height as u32, frames: 1 })
}

/// The same raster as a PNG `data:` URL.
pub fn png_url(width: usize, height: usize, pixels: Vec<u8>, channels: usize) -> Option<String> {
    let (w, h) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
    if w == 0 || h == 0 || pixels.len() != width.checked_mul(height)?.checked_mul(channels)? {
        return None;
    }
    let img = match channels {
        1 => image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, pixels)?),
        3 => image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, pixels)?),
        _ => return None,
    };
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(util::data_url("image/png", out.get_ref()))
}

/// The axes a raster is drawn inside: what it shows, and the values at
/// its edges.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    /// The values at the raster's left and right edges.
    pub x: (f64, f64),
    /// The values at the raster's top and bottom edges.
    pub y: (f64, f64),
    /// The raster fills the plot whatever its own shape is (traces by
    /// samples); otherwise its pixels stay square (a grid of the earth).
    pub fill: bool,
}

impl Frame {
    /// A raster (see [`png_body`]) drawn inside these axes: a density
    /// plot, a sparsity pattern, a grid with its coordinates.
    pub fn body(&self, width: usize, height: usize, pixels: Vec<u8>, channels: usize) -> Option<Body> {
        let url = png_url(width, height, pixels, channels)?;
        let (left, right, top, bottom) = (78.0, 18.0, 40.0, 48.0);
        let (plot_w, plot_h) = if self.fill {
            (804.0, 480.0)
        } else {
            let k = (804.0 / width as f64).min(640.0 / height as f64);
            ((width as f64 * k).round().max(120.0), (height as f64 * k).round().max(60.0))
        };
        let (w, h) = (left + plot_w + right, top + plot_h + bottom);
        let mut o = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" \
             font-family=\"sans-serif\" font-size=\"12\"><rect width=\"{w}\" height=\"{h}\" fill=\"#fff\"/>\
             <text x=\"{}\" y=\"22\" font-size=\"15\" font-weight=\"bold\" text-anchor=\"middle\" fill=\"#222\">{}</text>\
             <image x=\"{left}\" y=\"{top}\" width=\"{plot_w}\" height=\"{plot_h}\" preserveAspectRatio=\"none\" \
             style=\"image-rendering:pixelated\" xlink:href=\"{url}\"/>",
            left + plot_w / 2.0,
            esc(&self.title)
        );
        // Ticks at round values, placed by where each falls between the edges.
        let between = |v: f64, (a, b): (f64, f64)| if b == a { 0.5 } else { (v - a) / (b - a) };
        for t in ticks(self.x.0.min(self.x.1), self.x.0.max(self.x.1), 8) {
            let x = left + plot_w * between(t, self.x);
            o.push_str(&format!(
                "<line x1=\"{x:.1}\" y1=\"{:.1}\" x2=\"{x:.1}\" y2=\"{:.1}\" stroke=\"#555\"/>\
                 <text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#444\">{}</text>",
                top + plot_h,
                top + plot_h + 5.0,
                top + plot_h + 18.0,
                num(t)
            ));
        }
        for t in ticks(self.y.0.min(self.y.1), self.y.0.max(self.y.1), 6) {
            let y = top + plot_h * between(t, self.y);
            o.push_str(&format!(
                "<line x1=\"{:.1}\" y1=\"{y:.1}\" x2=\"{left}\" y2=\"{y:.1}\" stroke=\"#555\"/>\
                 <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"#444\">{}</text>",
                left - 5.0,
                left - 8.0,
                y + 4.0,
                num(t)
            ));
        }
        o.push_str(&format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#222\">{}</text>\
             <text transform=\"translate(16 {:.1}) rotate(-90)\" text-anchor=\"middle\" fill=\"#222\">{}</text>\
             <rect x=\"{left}\" y=\"{top}\" width=\"{plot_w}\" height=\"{plot_h}\" fill=\"none\" stroke=\"#555\"/></svg>",
            left + plot_w / 2.0,
            h - 10.0,
            esc(&self.x_label),
            top + plot_h / 2.0,
            esc(&self.y_label)
        ));
        Some(svg_body(&o, w as u32, h as u32))
    }
}

/// A grid of values averaged down until neither side passes `side`:
/// `(width, height, values)`. Values that are not finite are left out of
/// each average (a cell of none stays NaN).
pub fn shrink(width: usize, height: usize, values: &[f64], side: usize) -> (usize, usize, Vec<f64>) {
    if width == 0 || height == 0 || values.len() < width * height {
        return (0, 0, Vec::new());
    }
    let k = width.max(height).div_ceil(side.max(1)).max(1);
    if k == 1 {
        return (width, height, values[..width * height].to_vec());
    }
    let (w, h) = (width.div_ceil(k), height.div_ceil(k));
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (mut sum, mut n) = (0.0, 0u32);
            for yy in y * k..((y + 1) * k).min(height) {
                for v in &values[yy * width + x * k..yy * width + ((x + 1) * k).min(width)] {
                    if v.is_finite() {
                        sum += v;
                        n += 1;
                    }
                }
            }
            out.push(if n == 0 { f64::NAN } else { sum / f64::from(n) });
        }
    }
    (w, h, out)
}

/// The values at the `lo` and `hi` fractions of the sorted finite ones
/// (`0.01, 0.99`: what a picture's stretch cuts at). `None` when there
/// is no finite value.
pub fn percentiles(values: &[f64], lo: f64, hi: f64) -> Option<(f64, f64)> {
    // A sample is enough for a cut, and bounds the sort.
    let step = (values.len() / 200_000).max(1);
    let mut v: Vec<f64> = values.iter().step_by(step).copied().filter(|v| v.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_unstable_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q.clamp(0.0, 1.0)).round() as usize];
    Some((at(lo), at(hi)))
}

/// Values as grey bytes: `lo` is black, `hi` white, linear between, what
/// is not finite black.
pub fn grey(values: &[f64], lo: f64, hi: f64) -> Vec<u8> {
    let span = if hi > lo { hi - lo } else { 1.0 };
    values.iter().map(|v| if v.is_finite() { ((v - lo) / span * 255.0).clamp(0.0, 255.0) as u8 } else { 0 }).collect()
}

/// A grid drawn as a grey picture, stretched between its 1st and 99th
/// percentiles: the picture, and the two values it was cut at.
pub fn grey_body(width: usize, height: usize, values: &[f64]) -> Option<(Body, f64, f64)> {
    let (w, h, v) = shrink(width, height, values, RASTER_SIDE);
    let (lo, hi) = percentiles(&v, 0.01, 0.99)?;
    Some((png_body(w, h, grey(&v, lo, hi), 1)?, lo, hi))
}

/// A height as a map's colour: green lowlands through ochre to white
/// peaks, `t` from 0 to 1.
pub fn terrain(t: f64) -> [u8; 3] {
    const STOPS: [(f64, [f64; 3]); 6] = [
        (0.0, [38.0, 115.0, 77.0]),
        (0.2, [120.0, 171.0, 92.0]),
        (0.45, [222.0, 214.0, 143.0]),
        (0.7, [176.0, 124.0, 80.0]),
        (0.88, [150.0, 140.0, 135.0]),
        (1.0, [255.0, 255.0, 255.0]),
    ];
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    let i = STOPS.iter().rposition(|(at, _)| *at <= t).unwrap_or(0).min(STOPS.len() - 2);
    let ((a, ca), (b, cb)) = (STOPS[i], STOPS[i + 1]);
    let k = (t - a) / (b - a);
    [0, 1, 2].map(|c| (ca[c] + (cb[c] - ca[c]) * k) as u8)
}

/// An elevation grid as a shaded relief picture: height as colour, lit
/// from the north-west. A cell that is not finite (no data) is grey.
pub fn relief_body(width: usize, height: usize, values: &[f64]) -> Option<(Body, f64, f64)> {
    let (w, h, px, lo, hi) = relief(width, height, values)?;
    Some((png_body(w, h, px, 3)?, lo, hi))
}

/// The same relief as RGB pixels (to draw inside a [`Frame`]): the
/// raster's size after shrinking, its pixels, the lowest and highest value.
pub fn relief(width: usize, height: usize, values: &[f64]) -> Option<(usize, usize, Vec<u8>, f64, f64)> {
    let (w, h, v) = shrink(width, height, values, RASTER_SIDE);
    let (lo, hi) = percentiles(&v, 0.0, 1.0)?;
    let span = if hi > lo { hi - lo } else { 1.0 };
    let at = |x: usize, y: usize| v[y.min(h - 1) * w + x.min(w - 1)];
    let mut px = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let z = at(x, y);
            if !z.is_finite() {
                px.extend([200, 200, 200]);
                continue;
            }
            let (l, u) = (at(x.saturating_sub(1), y), at(x, y.saturating_sub(1)));
            // The slope toward the light, scaled so a grid's own relief
            // spans the shade whatever its units are.
            let slope =
                if l.is_finite() && u.is_finite() { ((z - l) + (z - u)) / span * w.max(h) as f64 / 12.0 } else { 0.0 };
            let shade = (1.0 + slope.clamp(-1.0, 1.0) * 0.35).clamp(0.55, 1.35);
            px.extend(terrain((z - lo) / span).map(|c| (f64::from(c) * shade).clamp(0.0, 255.0) as u8));
        }
    }
    Some((w, h, px, lo, hi))
}

/// Round tick values across `lo..hi`, about `n` of them.
pub fn ticks(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    if !(lo.is_finite() && hi.is_finite()) || hi <= lo {
        return vec![lo];
    }
    let raw = (hi - lo) / n.max(1) as f64;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * mag).find(|s| *s >= raw).unwrap_or(mag * 10.0);
    let first = (lo / step).ceil();
    (0..=n * 3).map(|i| (first + i as f64) * step).take_while(|t| *t <= hi + step * 1e-9).collect()
}

/// One line of a chart: its name (shown when there are several) and its
/// points, in the data's own units.
#[derive(Clone, Debug, Default)]
pub struct Series {
    pub name: String,
    pub points: Vec<(f64, f64)>,
}

impl Series {
    /// The series of `ys` over `x0, x0 + dx, …`.
    pub fn evenly(name: impl Into<String>, x0: f64, dx: f64, ys: impl IntoIterator<Item = f64>) -> Self {
        Self { name: name.into(), points: ys.into_iter().enumerate().map(|(i, y)| (x0 + i as f64 * dx, y)).collect() }
    }
}

/// How a chart draws its series.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    /// Lines over one shared pair of axes.
    #[default]
    Line,
    /// A vertical stick from zero per point (a mass spectrum's peaks).
    Sticks,
    /// One lane per series under each other, each with its own scale,
    /// over one shared x axis (biosignal channels, seismic traces).
    Lanes,
}

/// A chart: a title, both axes named with their units, its series.
#[derive(Clone, Debug, Default)]
pub struct Chart {
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    pub series: Vec<Series>,
    pub kind: Kind,
    /// The x axis runs from high to low (an infrared spectrum's custom).
    pub x_reversed: bool,
}

/// The chart's width in pixels.
const CHART_W: f64 = 900.0;

impl Chart {
    /// The chart as an SVG with its pixel size; `None` when no series
    /// has a finite point.
    pub fn svg(&self) -> Option<(String, u32, u32)> {
        let series: Vec<Vec<(f64, f64)>> = self
            .series
            .iter()
            .map(|s| s.points.iter().copied().filter(|(x, y)| x.is_finite() && y.is_finite()).collect())
            .collect();
        let all = || series.iter().flatten();
        all().next()?;
        let (mut x0, mut x1) = all().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (x, _)| (a.min(*x), b.max(*x)));
        if x1 <= x0 {
            (x0, x1) = (x0 - 0.5, x1 + 0.5);
        }
        let lanes = self.kind == Kind::Lanes;
        let n = series.len();
        let (left, right, top, bottom) = (if lanes { 120.0 } else { 78.0 }, 18.0, 40.0, 48.0);
        let plot_w = CHART_W - left - right;
        let plot_h = if lanes { (n as f64 * 70.0).clamp(140.0, 1400.0) } else { 380.0 };
        let (w, h) = (CHART_W, top + plot_h + bottom);
        let sx = |x: f64| {
            let t = (x - x0) / (x1 - x0);
            left + plot_w * if self.x_reversed { 1.0 - t } else { t }
        };
        let mut o = String::with_capacity(8192);
        o.push_str(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" \
             font-family=\"sans-serif\" font-size=\"12\"><rect width=\"{w}\" height=\"{h}\" fill=\"#fff\"/>\
             <text x=\"{}\" y=\"22\" font-size=\"15\" font-weight=\"bold\" text-anchor=\"middle\" fill=\"#222\">{}</text>",
            left + plot_w / 2.0,
            esc(&self.title)
        ));
        // The x axis: ticks, their values, its name.
        for t in ticks(x0, x1, 8) {
            let x = sx(t);
            o.push_str(&format!(
                "<line x1=\"{x:.1}\" y1=\"{top}\" x2=\"{x:.1}\" y2=\"{:.1}\" stroke=\"#e0e0e0\"/>\
                 <text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#444\">{}</text>",
                top + plot_h,
                top + plot_h + 16.0,
                num(t)
            ));
        }
        o.push_str(&format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#222\">{}</text>",
            left + plot_w / 2.0,
            h - 10.0,
            esc(&self.x_label)
        ));
        if lanes {
            let lane_h = plot_h / n as f64;
            for (i, points) in series.iter().enumerate() {
                let y_top = top + i as f64 * lane_h;
                let (lo, hi) = span(points.iter().map(|p| p.1));
                let sy = |y: f64| y_top + lane_h * (0.08 + 0.84 * (1.0 - (y - lo) / (hi - lo)));
                let color = PALETTE[i % PALETTE.len()];
                o.push_str(&format!(
                    "<line x1=\"{left}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#e0e0e0\"/>\
                     <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"#222\">{}</text>\
                     <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"#777\" font-size=\"10\">{} … {}</text>",
                    y_top + lane_h,
                    left + plot_w,
                    y_top + lane_h,
                    left - 8.0,
                    y_top + lane_h / 2.0,
                    esc(&clip(&self.series[i].name, 16)),
                    left - 8.0,
                    y_top + lane_h / 2.0 + 13.0,
                    num(lo),
                    num(hi)
                ));
                path(&mut o, points, &sx, &sy, plot_w, color);
            }
        } else {
            let (mut lo, mut hi) = span(all().map(|p| p.1));
            if self.kind == Kind::Sticks {
                lo = lo.min(0.0);
                hi = hi.max(0.0);
            }
            let pad = (hi - lo) * 0.04;
            let (lo, hi) = (if self.kind == Kind::Sticks && lo == 0.0 { 0.0 } else { lo - pad }, hi + pad);
            let sy = |y: f64| top + plot_h * (1.0 - (y - lo) / (hi - lo));
            for t in ticks(lo, hi, 6) {
                let y = sy(t);
                o.push_str(&format!(
                    "<line x1=\"{left}\" y1=\"{y:.1}\" x2=\"{:.1}\" y2=\"{y:.1}\" stroke=\"#e0e0e0\"/>\
                     <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"#444\">{}</text>",
                    left + plot_w,
                    left - 6.0,
                    y + 4.0,
                    num(t)
                ));
            }
            o.push_str(&format!(
                "<text transform=\"translate(16 {:.1}) rotate(-90)\" text-anchor=\"middle\" fill=\"#222\">{}</text>",
                top + plot_h / 2.0,
                esc(&self.y_label)
            ));
            for (i, points) in series.iter().enumerate() {
                let color = PALETTE[i % PALETTE.len()];
                if self.kind == Kind::Sticks {
                    // The tallest sticks, when there are more than a
                    // picture can tell apart.
                    let mut p: Vec<&(f64, f64)> = points.iter().collect();
                    if p.len() > STICK_CAP {
                        p.sort_unstable_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
                        p.truncate(STICK_CAP);
                    }
                    o.push_str(&format!("<path stroke=\"{color}\" stroke-width=\"1\" d=\""));
                    for (x, y) in p {
                        o.push_str(&format!("M{:.1} {:.1}V{:.1}", sx(*x), sy(0.0), sy(*y)));
                    }
                    o.push_str("\"/>");
                } else {
                    path(&mut o, points, &sx, &sy, plot_w, color);
                }
                if n > 1 && i < 12 {
                    let y = top + 14.0 + i as f64 * 15.0;
                    o.push_str(&format!(
                        "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"{color}\" stroke-width=\"2\"/>\
                         <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"#222\">{}</text>",
                        left + plot_w - 24.0,
                        y - 4.0,
                        left + plot_w - 6.0,
                        y - 4.0,
                        left + plot_w - 30.0,
                        y,
                        esc(&clip(&self.series[i].name, 28))
                    ));
                }
            }
        }
        if lanes {
            o.push_str(&format!(
                "<text transform=\"translate(14 {:.1}) rotate(-90)\" text-anchor=\"middle\" fill=\"#222\">{}</text>",
                top + plot_h / 2.0,
                esc(&self.y_label)
            ));
        }
        o.push_str(&format!(
            "<rect x=\"{left}\" y=\"{top}\" width=\"{plot_w}\" height=\"{plot_h}\" fill=\"none\" stroke=\"#555\"/></svg>"
        ));
        Some((o, w as u32, h as u32))
    }

    /// The chart as the window's picture.
    pub fn body(&self) -> Option<Body> {
        self.svg().map(|(svg, w, h)| svg_body(&svg, w, h))
    }
}

/// The most sticks one chart draws.
const STICK_CAP: usize = 4000;

/// The low and high of values, widened when they are one value.
fn span(values: impl Iterator<Item = f64>) -> (f64, f64) {
    let (lo, hi) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    if !lo.is_finite() {
        (0.0, 1.0)
    } else if hi <= lo {
        (lo - 0.5, hi + 0.5)
    } else {
        (lo, hi)
    }
}

/// At most `n` chars of a label, an ellipsis when it was longer.
fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

/// One series as a path: every point when they are few, else each pixel
/// column's low and high, so a million samples draw like two thousand.
fn path(
    o: &mut String,
    points: &[(f64, f64)],
    sx: &dyn Fn(f64) -> f64,
    sy: &dyn Fn(f64) -> f64,
    plot_w: f64,
    color: &str,
) {
    o.push_str(&format!("<path fill=\"none\" stroke=\"{color}\" stroke-width=\"1.2\" stroke-linejoin=\"round\" d=\""));
    let mut pen = 'M';
    let mut put = |o: &mut String, x: f64, y: f64| {
        o.push_str(&format!("{pen}{x:.1} {y:.1}"));
        pen = 'L';
    };
    if points.len() as f64 <= plot_w * 2.0 {
        for (x, y) in points {
            put(o, sx(*x), sy(*y));
        }
    } else {
        // (column, first, low, high, last) of the column being filled.
        let mut col: Option<(i64, f64, f64, f64, f64)> = None;
        let flush = |o: &mut String, c: (i64, f64, f64, f64, f64), put: &mut dyn FnMut(&mut String, f64, f64)| {
            let x = c.0 as f64;
            put(o, x, c.1);
            if c.2 != c.3 {
                put(o, x, c.2);
                put(o, x, c.3);
            }
            put(o, x, c.4);
        };
        for (x, y) in points {
            let (c, y) = (sx(*x).round() as i64, sy(*y));
            match &mut col {
                Some(k) if k.0 == c => {
                    k.2 = k.2.max(y);
                    k.3 = k.3.min(y);
                    k.4 = y;
                }
                _ => {
                    if let Some(k) = col.take() {
                        flush(o, k, &mut put);
                    }
                    col = Some((c, y, y, y, y));
                }
            }
        }
        if let Some(k) = col {
            flush(o, k, &mut put);
        }
    }
    o.push_str("\"/>");
}

/// Bytes read at an offset that may be anywhere: `None` past the end.
pub mod rd {
    /// `n` bytes at `at`.
    pub fn bytes(b: &[u8], at: usize, n: usize) -> Option<&[u8]> {
        b.get(at..at.checked_add(n)?)
    }

    fn arr<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
        bytes(b, at, N)?.try_into().ok()
    }

    pub fn u8(b: &[u8], at: usize) -> Option<u8> {
        b.get(at).copied()
    }

    macro_rules! int {
        ($($name:ident: $t:ty),*) => {$(
            /// The value at `at`, little-endian when `le`.
            pub fn $name(b: &[u8], at: usize, le: bool) -> Option<$t> {
                arr(b, at).map(|a| if le { <$t>::from_le_bytes(a) } else { <$t>::from_be_bytes(a) })
            }
        )*};
    }
    int!(u16: u16, i16: i16, u32: u32, i32: i32, u64: u64, i64: i64, f32: f32, f64: f64);

    /// Fixed-width text at `at`: its bytes as Latin-1, NULs and the
    /// space around it dropped.
    pub fn text(b: &[u8], at: usize, n: usize) -> String {
        let s = bytes(b, at, n).unwrap_or_default();
        let s = s.split(|c| *c == 0).next().unwrap_or_default();
        s.iter().map(|c| *c as char).collect::<String>().trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_like_a_person_writes_them() {
        for (v, s) in [
            (0.0, "0"),
            (1.0, "1"),
            (1234.5, "1234.5"),
            (0.125, "0.125"),
            (123456.789, "123457"),
            (1.0e-7, "1e-7"),
            (2.5e12, "2.5e12"),
            (-9.87654321, "-9.87654"),
        ] {
            assert_eq!(num(v), s);
        }
    }

    #[test]
    fn ticks_are_round_and_inside() {
        assert_eq!(ticks(0.0, 10.0, 5), [0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);
        let t = ticks(0.13, 0.94, 6);
        assert!(t.iter().all(|v| (0.13..=0.94).contains(v)) && t.len() >= 4, "{t:?}");
        assert_eq!(ticks(1.0, 1.0, 5), [1.0]);
    }

    #[test]
    fn a_chart_has_a_title_axes_and_one_path_per_series() {
        let c = Chart {
            title: "Signal".into(),
            x_label: "time (s)".into(),
            y_label: "level (V)".into(),
            series: vec![
                Series::evenly("a", 0.0, 0.5, [1.0, 3.0, 2.0]),
                Series::evenly("b", 0.0, 0.5, [0.0, f64::NAN, 1.0]),
            ],
            ..Chart::default()
        };
        let (svg, w, h) = c.svg().unwrap();
        assert_eq!((w, h), (900, 468));
        assert_eq!(svg.matches("<path").count(), 2);
        for word in ["Signal", "time (s)", "level (V)", ">a<", ">b<"] {
            assert!(svg.contains(word), "{word}");
        }
        assert!(Chart::default().svg().is_none(), "no points, no chart");
    }

    #[test]
    fn a_long_series_draws_two_points_a_column() {
        let s = Series::evenly("", 0.0, 1.0, (0..1_000_000).map(|i| f64::from(i % 97)));
        let (svg, ..) = Chart { series: vec![s], ..Chart::default() }.svg().unwrap();
        assert!(svg.len() < 80_000, "{}", svg.len());
    }

    #[test]
    fn lanes_and_sticks_draw() {
        let s = |n: &str| Series::evenly(n, 0.0, 1.0, [0.0, 5.0, 1.0]);
        let (svg, _, h) =
            Chart { series: vec![s("EEG Fp1"), s("EEG Fp2"), s("ECG")], kind: Kind::Lanes, ..Chart::default() }
                .svg()
                .unwrap();
        assert_eq!(svg.matches("<path").count(), 3);
        assert!(svg.contains("EEG Fp1") && h > 200);
        let (svg, ..) = Chart { series: vec![s("")], kind: Kind::Sticks, ..Chart::default() }.svg().unwrap();
        assert_eq!(svg.matches('V').count(), 3);
    }

    #[test]
    fn a_raster_shrinks_and_stretches() {
        let v: Vec<f64> = (0..4000 * 10).map(|i| f64::from(i % 4000)).collect();
        let (w, h, small) = shrink(4000, 10, &v, 1000);
        assert_eq!((w, h, small.len()), (1000, 3, 3000));
        assert_eq!(small[0], 1.5);
        let (lo, hi) = percentiles(&[0.0, 1.0, 2.0, 3.0, f64::NAN, 100.0], 0.0, 1.0).unwrap();
        assert_eq!((lo, hi), (0.0, 100.0));
        assert_eq!(grey(&[0.0, 50.0, 100.0, f64::NAN, 500.0], 0.0, 100.0), [0, 127, 255, 0, 255]);
        let (Body::Image { src, width, height, .. }, ..) = grey_body(2, 2, &[0.0, 1.0, 2.0, 3.0]).unwrap() else {
            panic!("a picture")
        };
        assert!(src.starts_with("data:image/png;base64,") && (width, height) == (2, 2));
        assert!(grey_body(2, 2, &[f64::NAN; 4]).is_none());
        assert!(relief_body(3, 2, &[0.0, 1.0, 2.0, 3.0, f64::NAN, 5.0]).is_some());
    }

    #[test]
    fn a_raster_in_a_frame_has_its_axes() {
        let f = Frame {
            title: "Density".into(),
            x_label: "trace".into(),
            y_label: "time (ms)".into(),
            x: (1.0, 100.0),
            y: (0.0, 2000.0),
            fill: true,
        };
        let Body::Image { src, width, height, .. } = f.body(2, 2, vec![0, 255, 255, 0], 1).unwrap() else { panic!() };
        assert_eq!((width, height), (900, 568));
        let svg = String::from_utf8(util::unbase64(src.strip_prefix("data:image/svg+xml;base64,").unwrap()).unwrap())
            .unwrap();
        for word in ["Density", "trace", "time (ms)", "xlink:href=\"data:image/png;base64,", ">2000<", ">100<"] {
            assert!(svg.contains(word), "{word}");
        }
        assert!(f.body(2, 2, vec![0; 3], 1).is_none(), "pixels that do not fill the raster");
    }

    #[test]
    fn reads_past_the_end_are_none() {
        let b = [1u8, 2, 3, 4];
        assert_eq!(rd::u16(&b, 0, true), Some(0x0201));
        assert_eq!(rd::u32(&b, 0, false), Some(0x0102_0304));
        assert_eq!(rd::u32(&b, 1, true), None);
        assert_eq!(rd::bytes(&b, usize::MAX, 2), None);
        assert_eq!(rd::text(b"ab \0zz", 0, 6), "ab");
        assert_eq!(rd::text(b"ab", 1, 9), "");
    }
}
