//! The one renderer every mesh, point cloud and skeleton goes through: a
//! scene of triangles, lines and points, drawn by a depth buffer into a
//! PNG. Every triangle is drawn — hidden surfaces are hidden by depth, not
//! by an order — so a model of millions of faces costs a picture of the
//! same size as a cube's.
//!
//! The view is fixed: from the front right, a little above, the file's
//! own up axis up; flat shading, the light over the viewer's left
//! shoulder; creases and outlines darkened, so a box reads as a box.

use crate::schema::{Body, Doc};
use crate::util;
use std::collections::HashMap;

/// Which of the file's axes points up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Up {
    Y,
    Z,
}

/// The colour of a face its file gives none.
pub const CLAY: u32 = 0xb4bcc4;

/// The most triangles a scene keeps. A parser that knows its count first
/// samples evenly ([`Scene::stride`]); one that does not stops keeping
/// here and still counts.
pub const TRI_CAP: usize = 8_000_000;

/// The most points a scene keeps (see [`TRI_CAP`]).
pub const POINT_CAP: usize = 8_000_000;

/// The most line segments a scene keeps.
pub const LINE_CAP: usize = 4_000_000;

/// The longest side of the picture, in pixels. Small under test, where
/// a debug build draws slowly.
fn side() -> f32 {
    if cfg!(test) { 300.0 } else { 960.0 }
}

/// Samples per pixel side: the picture is drawn larger and averaged.
const SS: usize = 2;
/// The most pixel tests one picture spends: a file of screen-filling
/// triangles stops here, said in a note, instead of drawing for minutes.
const WORK: u64 = if cfg!(test) { 20_000_000 } else { 1_500_000_000 };

/// What a model file holds, as the renderer draws it.
pub struct Scene {
    pub up: Up,
    pub verts: Vec<[f32; 3]>,
    /// Triangles: three indices into `verts` and a colour, `0xRRGGBB`.
    pub tris: Vec<([u32; 3], u32)>,
    /// Line segments: two indices into `verts` and a colour.
    pub lines: Vec<([u32; 2], u32)>,
    /// Points, each with its colour.
    pub points: Vec<([f32; 3], u32)>,
    /// The triangles the file holds, kept or not.
    pub tri_total: u64,
    /// The points the file holds, kept or not.
    pub point_total: u64,
    /// The line segments the file holds, kept or not.
    pub line_total: u64,
}

impl Scene {
    pub fn new(up: Up) -> Self {
        Self {
            up,
            verts: Vec::new(),
            tris: Vec::new(),
            lines: Vec::new(),
            points: Vec::new(),
            tri_total: 0,
            point_total: 0,
            line_total: 0,
        }
    }

    /// Keep one in how many, for `total` items to fit `cap` sampled
    /// evenly: 1 when they all fit.
    pub fn stride(total: u64, cap: usize) -> u64 {
        total.div_ceil(cap.max(1) as u64).max(1)
    }

    /// A vertex; its index.
    pub fn vert(&mut self, p: [f32; 3]) -> u32 {
        self.verts.push(p);
        (self.verts.len() - 1).min(u32::MAX as usize) as u32
    }

    /// A triangle over three vertices already added.
    pub fn tri(&mut self, a: u32, b: u32, c: u32, color: u32) {
        self.tri_total += 1;
        if self.tris.len() < TRI_CAP {
            self.tris.push(([a, b, c], color));
        }
    }

    /// A triangle with corners of its own (an STL's facet).
    pub fn soup(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], color: u32) {
        self.tri_total += 1;
        if self.tris.len() < TRI_CAP {
            let i = self.vert(a);
            self.vert(b);
            self.vert(c);
            self.tris.push(([i, i.saturating_add(1), i.saturating_add(2)], color));
        }
    }

    /// A polygon over vertices already added, as a fan of triangles (a
    /// quad is two; a convex n-gon is exact, a concave one approximate).
    pub fn face(&mut self, corners: &[u32], color: u32) {
        for i in 1..corners.len().saturating_sub(1) {
            self.tri(corners[0], corners[i], corners[i + 1], color);
        }
    }

    /// A line segment between two vertices already added.
    pub fn line(&mut self, a: u32, b: u32, color: u32) {
        self.line_total += 1;
        if self.lines.len() < LINE_CAP {
            self.lines.push(([a, b], color));
        }
    }

    /// A point of a cloud.
    pub fn point(&mut self, p: [f32; 3], color: u32) {
        self.point_total += 1;
        if self.points.len() < POINT_CAP {
            self.points.push((p, color));
        }
    }

    /// Whether there is anything to draw.
    pub fn is_empty(&self) -> bool {
        self.tris.is_empty() && self.lines.is_empty() && self.points.is_empty()
    }

    /// The corners of the box around everything drawn, in the file's own
    /// axes; `None` when nothing drawn has a finite place.
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut b = Bounds::new();
        self.each_point(|p| b.add(p));
        b.get()
    }

    /// Every point something drawn stands on.
    fn each_point(&self, mut f: impl FnMut([f32; 3])) {
        let v = |i: u32| self.verts.get(i as usize).copied();
        for (t, _) in &self.tris {
            if let (Some(a), Some(b), Some(c)) = (v(t[0]), v(t[1]), v(t[2])) {
                f(a);
                f(b);
                f(c);
            }
        }
        for (l, _) in &self.lines {
            if let (Some(a), Some(b)) = (v(l[0]), v(l[1])) {
                f(a);
                f(b);
            }
        }
        for (p, _) in &self.points {
            f(*p);
        }
    }

    /// How many edges do not join exactly two triangles, of how many:
    /// `(0, n)` is a closed surface. Corners at the same place are one
    /// corner, so a triangle soup is judged as the solid it describes.
    /// `None` when the scene is too large to judge cheaply, was sampled,
    /// or is no triangle mesh.
    pub fn open_edges(&self) -> Option<(usize, usize)> {
        if self.tris.len() < 4 || self.tris.len() > 400_000 || self.tri_total != self.tris.len() as u64 {
            return None;
        }
        let mut welded: HashMap<[u32; 3], u32> = HashMap::new();
        let mut id = |i: u32| -> Option<u32> {
            let p = self.verts.get(i as usize)?;
            // -0.0 and 0.0 are one place.
            let key = [(p[0] + 0.0).to_bits(), (p[1] + 0.0).to_bits(), (p[2] + 0.0).to_bits()];
            let next = welded.len() as u32;
            Some(*welded.entry(key).or_insert(next))
        };
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        for (t, _) in &self.tris {
            let (a, b, c) = (id(t[0])?, id(t[1])?, id(t[2])?);
            if a == b || b == c || a == c {
                continue;
            }
            for (p, q) in [(a, b), (b, c), (c, a)] {
                *edges.entry((p.min(q), p.max(q))).or_insert(0) += 1;
            }
        }
        Some((edges.values().filter(|n| **n != 2).count(), edges.len()))
    }

    /// The scene as a picture; `None` when nothing in it has a finite
    /// place.
    pub fn render(&self) -> Option<Picture> {
        let up = self.up;
        // The file's axes with Z up, then the camera's: x right, y up, z
        // towards the viewer.
        const D: [f32; 3] = [0.520, -0.742, 0.423];
        let right = norm(cross([0.0, 0.0, 1.0], D));
        let top = cross(D, right);
        let view = move |p: [f32; 3]| -> [f32; 3] {
            let p = match up {
                Up::Z => p,
                Up::Y => [p[0], -p[2], p[1]],
            };
            [dot(p, right), dot(p, top), dot(p, D)]
        };
        let mut b = Bounds::new();
        self.each_point(|p| b.add(view(p)));
        let (lo, hi) = b.get()?;
        let (ex, ey, ez) = ((hi[0] - lo[0]).max(1e-12), (hi[1] - lo[1]).max(1e-12), (hi[2] - lo[2]).max(1e-12));
        let side = side();
        let margin = side / 40.0;
        let scale = ((side - 2.0 * margin) / ex).min((side * 0.8 - 2.0 * margin) / ey);
        if !scale.is_finite() {
            return None;
        }
        let width = ((ex * scale + 2.0 * margin).round() as usize).clamp(side as usize / 3, side as usize);
        let height = ((ey * scale + 2.0 * margin).round() as usize).clamp(side as usize / 4, side as usize);
        let (w, h) = (width * SS, height * SS);
        let s = scale * SS as f32;
        let (ox, oy) = ((w as f32 - ex * s) / 2.0, (h as f32 - ey * s) / 2.0);
        // Screen: x right, y down, in samples; z keeps its depth.
        let screen = move |p: [f32; 3]| -> [f32; 3] {
            let v = view(p);
            [ox + (v[0] - lo[0]) * s, oy + (hi[1] - v[1]) * s, v[2]]
        };
        let mut c = Canvas { w, h, depth: vec![f32::NEG_INFINITY; w * h], color: vec![0; w * h], work: 0 };
        let finite = |p: &[f32; 3]| p.iter().all(|v| v.is_finite());
        let at = |i: u32| self.verts.get(i as usize).filter(|p| finite(p)).map(|p| screen(*p));
        // A sampled mesh's triangles stand for their dropped neighbours.
        let splat = if self.tri_total > self.tris.len() as u64 { 2 } else { 1 };
        for (t, color) in &self.tris {
            if c.work > WORK {
                break;
            }
            if let (Some(p0), Some(p1), Some(p2)) = (at(t[0]), at(t[1]), at(t[2])) {
                c.triangle(p0, p1, p2, *color, s, splat);
            }
        }
        let bias = ez * 0.004;
        for (l, color) in &self.lines {
            if c.work > WORK {
                break;
            }
            if let (Some(a), Some(b)) = (at(l[0]), at(l[1])) {
                c.line(a, b, *color, bias);
            }
        }
        let dot_size = if self.points.len() > 150_000 { 2 } else { 3 };
        for (p, color) in &self.points {
            if finite(p) {
                let p = screen(*p);
                c.block(p[0] as isize, p[1] as isize, dot_size, p[2] + bias, pack(*color, FLAT));
            }
        }
        let cut = c.work > WORK;
        let rgb = c.resolve(ez * 0.02);
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_raw(width as u32, height as u32, rgb)?
            .write_to(&mut png, image::ImageFormat::Png)
            .ok()?;
        Some(Picture { png: png.into_inner(), width: width as u32, height: height as u32, cut })
    }
}

/// A rendered scene.
pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The drawing stopped at its work budget: some triangles are missing.
    pub cut: bool,
}

/// A sample's tag, in its colour's high byte: nothing drawn, a lit
/// surface (its normal's octant and tilt follow), or a line or point.
const EMPTY: u32 = 0;
const FLAT: u32 = 0xff;

fn pack(rgb: u32, tag: u32) -> u32 {
    (tag << 24) | (rgb & 0xff_ffff)
}

struct Canvas {
    w: usize,
    h: usize,
    depth: Vec<f32>,
    /// `tag << 24 | rgb`, the colour already lit.
    color: Vec<u32>,
    work: u64,
}

impl Canvas {
    /// One flat-shaded triangle, lit from the viewer's upper left, both
    /// of its sides alike (a file's winding is not to be trusted).
    fn triangle(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], rgb: u32, s: f32, splat: isize) {
        // The normal in the camera's axes: screen y runs down, and the
        // screen's x and y are `s` times the camera's.
        let (u, v) = ([b[0] - a[0], a[1] - b[1], (b[2] - a[2]) * s], [c[0] - a[0], a[1] - c[1], (c[2] - a[2]) * s]);
        let mut n = cross(u, v);
        let len = dot(n, n).sqrt();
        if len.is_nan() || len < 1e-20 {
            return;
        }
        if n[2] < 0.0 {
            n = [-n[0], -n[1], -n[2]];
        }
        let n = [n[0] / len, n[1] / len, n[2] / len];
        // The light, and a little from the viewer so no side is black.
        const LIGHT: [f32; 3] = [-0.30, 0.68, 0.67];
        let lit = 0.42 + 0.48 * dot(n, LIGHT).max(0.0) + 0.14 * n[2];
        let ch = |shift: u32| (((rgb >> shift) & 0xff) as f32 * lit).min(255.0) as u32;
        // The tag carries the normal coarsely: a crease is where it turns.
        let q = |v: f32| ((v * 0.5 + 0.5) * 5.0).round() as u32;
        let tag = 1 + q(n[0]) * 36 + q(n[1]) * 6 + q(n[2]);
        let value = pack(ch(16) << 16 | ch(8) << 8 | ch(0), tag);
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        let (minx, maxx) = (a[0].min(b[0]).min(c[0]).floor().max(0.0), a[0].max(b[0]).max(c[0]).ceil());
        let (miny, maxy) = (a[1].min(b[1]).min(c[1]).floor().max(0.0), a[1].max(b[1]).max(c[1]).ceil());
        // The centre is always drawn: a triangle smaller than a sample
        // still shows.
        let (cx, cy, cz) = ((a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0, (a[2] + b[2] + c[2]) / 3.0);
        self.block(cx as isize, cy as isize, splat, cz, value);
        if area.abs() < 1e-9 || !area.is_finite() {
            return;
        }
        let (x0, x1) = (minx as usize, (maxx as usize).min(self.w.saturating_sub(1)));
        let (y0, y1) = (miny as usize, (maxy as usize).min(self.h.saturating_sub(1)));
        if x0 > x1 || y0 > y1 {
            return;
        }
        self.work += ((x1 - x0 + 1) * (y1 - y0 + 1)) as u64 + 8;
        let inv = 1.0 / area;
        // Depth is a plane over the screen.
        let dzdx = ((b[2] - a[2]) * (c[1] - a[1]) - (c[2] - a[2]) * (b[1] - a[1])) * inv;
        let dzdy = ((c[2] - a[2]) * (b[0] - a[0]) - (b[2] - a[2]) * (c[0] - a[0])) * inv;
        let sign = area.signum();
        let edge =
            |p: [f32; 3], q: [f32; 3], x: f32, y: f32| ((q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0])) * sign;
        for y in y0..=y1 {
            let py = y as f32 + 0.5;
            let row = y * self.w;
            for x in x0..=x1 {
                let px = x as f32 + 0.5;
                if edge(a, b, px, py) >= 0.0 && edge(b, c, px, py) >= 0.0 && edge(c, a, px, py) >= 0.0 {
                    let z = a[2] + dzdx * (px - a[0]) + dzdy * (py - a[1]);
                    if z > self.depth[row + x] {
                        self.depth[row + x] = z;
                        self.color[row + x] = value;
                    }
                }
            }
        }
    }

    /// A square of `size` samples whose corner is `(x, y)`.
    fn block(&mut self, x: isize, y: isize, size: isize, z: f32, value: u32) {
        for yy in y..y + size {
            for xx in x..x + size {
                if xx >= 0 && yy >= 0 && (xx as usize) < self.w && (yy as usize) < self.h {
                    let i = yy as usize * self.w + xx as usize;
                    if z > self.depth[i] {
                        self.depth[i] = z;
                        self.color[i] = value;
                    }
                }
            }
        }
    }

    /// A line one pixel wide, a little towards the viewer so it shows on
    /// the surface it lies on.
    fn line(&mut self, a: [f32; 3], b: [f32; 3], rgb: u32, bias: f32) {
        let steps = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil();
        if !steps.is_finite() {
            return;
        }
        let steps = (steps as usize).clamp(1, 4 * (self.w + self.h));
        self.work += steps as u64 * 4;
        let value = pack(rgb, FLAT);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let (x, y, z) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t);
            self.block(x as isize, y as isize, SS as isize, z + bias, value);
        }
    }

    /// The samples averaged into pixels, on white; a surface's outline
    /// and its creases darkened: where a sample meets the background, a
    /// jump in depth past `jump`, or a normal that turns.
    fn resolve(&self, jump: f32) -> Vec<u8> {
        let (w, h) = (self.w, self.h);
        let tag = |i: usize| self.color[i] >> 24;
        let edge = |i: usize, j: usize| -> bool {
            let (a, b) = (tag(i), tag(j));
            if a == FLAT || b == FLAT {
                return false;
            }
            if a == EMPTY || b == EMPTY {
                return a != b;
            }
            if (self.depth[i] - self.depth[j]).abs() > jump {
                return true;
            }
            // Tags are the normal in sixths per axis: more than one step
            // apart on an axis is a turn of 25° or more.
            let (a, b) = (a - 1, b - 1);
            let far = |x: u32, y: u32| x.abs_diff(y) > 1;
            far(a / 36, b / 36) || far(a / 6 % 6, b / 6 % 6) || far(a % 6, b % 6)
        };
        let mut out = Vec::with_capacity(w / SS * (h / SS) * 3);
        for y in (0..h).step_by(SS) {
            for x in (0..w).step_by(SS) {
                let mut sum = [0u32; 3];
                for sy in 0..SS {
                    for sx in 0..SS {
                        let i = (y + sy) * w + x + sx;
                        let mut rgb = if tag(i) == EMPTY { 0xff_ffff } else { self.color[i] & 0xff_ffff };
                        let dark = (x + sx + 1 < w && edge(i, i + 1)) || (y + sy + 1 < h && edge(i, i + w));
                        if dark {
                            rgb = mix(rgb, 0x26_3238, 0.7);
                        }
                        sum[0] += rgb >> 16;
                        sum[1] += (rgb >> 8) & 0xff;
                        sum[2] += rgb & 0xff;
                    }
                }
                let n = (SS * SS) as u32;
                out.extend([(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8]);
            }
        }
        out
    }
}

/// `a` moved `t` of the way to `b`, channel by channel.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| {
        let (x, y) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32).min(255) << shift
    };
    ch(16) | ch(8) | ch(0)
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    [a[0] / l, a[1] / l, a[2] / l]
}

/// The box around the finite points it is shown.
pub struct Bounds {
    lo: [f32; 3],
    hi: [f32; 3],
}

impl Default for Bounds {
    fn default() -> Self {
        Self::new()
    }
}

impl Bounds {
    pub fn new() -> Self {
        Self { lo: [f32::INFINITY; 3], hi: [f32::NEG_INFINITY; 3] }
    }

    pub fn add(&mut self, p: [f32; 3]) {
        if p.iter().all(|v| v.is_finite()) {
            for (i, v) in p.into_iter().enumerate() {
                self.lo[i] = self.lo[i].min(v);
                self.hi[i] = self.hi[i].max(v);
            }
        }
    }

    pub fn get(&self) -> Option<([f32; 3], [f32; 3])> {
        (self.lo[0] <= self.hi[0]).then_some((self.lo, self.hi))
    }
}

/// A 4 × 4 transform, column-major (glTF's order): a node's place in its
/// parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat(pub [f32; 16]);

impl Mat {
    pub const ID: Mat = Mat([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);

    /// From sixteen numbers written row by row (COLLADA, X files' text).
    pub fn rows(m: [f32; 16]) -> Mat {
        let mut out = [0.0; 16];
        for r in 0..4 {
            for c in 0..4 {
                out[c * 4 + r] = m[r * 4 + c];
            }
        }
        Mat(out)
    }

    pub fn translate(t: [f32; 3]) -> Mat {
        let mut m = Mat::ID;
        m.0[12..15].copy_from_slice(&t);
        m
    }

    pub fn scale(s: [f32; 3]) -> Mat {
        let mut m = Mat::ID;
        (m.0[0], m.0[5], m.0[10]) = (s[0], s[1], s[2]);
        m
    }

    /// A rotation by the quaternion `(x, y, z, w)`.
    pub fn rotate(q: [f32; 4]) -> Mat {
        let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
        if l.is_nan() || l < 1e-12 {
            return Mat::ID;
        }
        let (x, y, z, w) = (q[0] / l, q[1] / l, q[2] / l, q[3] / l);
        Mat([
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + z * w),
            2.0 * (x * z - y * w),
            0.0,
            2.0 * (x * y - z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + x * w),
            0.0,
            2.0 * (x * z + y * w),
            2.0 * (y * z - x * w),
            1.0 - 2.0 * (x * x + y * y),
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ])
    }

    /// A rotation of `angle` radians about `axis`.
    pub fn axis_angle(axis: [f32; 3], angle: f32) -> Mat {
        let l = dot(axis, axis).sqrt();
        if l.is_nan() || l < 1e-12 {
            return Mat::ID;
        }
        let (s, c) = (angle / 2.0).sin_cos();
        Mat::rotate([axis[0] / l * s, axis[1] / l * s, axis[2] / l * s, c])
    }

    /// Translation, then rotation, then scale — a glTF node's three parts.
    pub fn trs(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> Mat {
        Mat::translate(t).mul(&Mat::rotate(q)).mul(&Mat::scale(s))
    }

    /// `self × other`: a point goes through `other` first, then `self`.
    pub fn mul(&self, other: &Mat) -> Mat {
        let (a, b) = (&self.0, &other.0);
        let mut out = [0.0; 16];
        for c in 0..4 {
            for r in 0..4 {
                out[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
            }
        }
        Mat(out)
    }

    /// The point `p` moved by this transform.
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        [
            m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
            m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
            m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
        ]
    }
}

/// A length as a person reads it: four significant digits, no trailing
/// zeros.
pub fn length(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return if v == 0.0 { "0".into() } else { v.to_string() };
    }
    let digits = (3 - v.abs().log10().floor() as i32).clamp(0, 9) as usize;
    let s = format!("{v:.digits$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// A box's sides, `x × y × z`, with the unit the file names — or the
/// plain words that it names none.
pub fn dimensions(lo: [f32; 3], hi: [f32; 3], unit: &str) -> String {
    let side = |i: usize| length(f64::from(hi[i]) - f64::from(lo[i]));
    let sides = format!("{} × {} × {}", side(0), side(1), side(2));
    if unit.is_empty() { format!("{sides} (the file names no unit)") } else { format!("{sides} {unit}") }
}

/// The scene as the document's picture, with what it holds said in the
/// metadata: its counts, its box in the file's own axes and `unit` (empty
/// when the file names none), whether its surface closes — and, in a
/// note, anything that was sampled or left out. A scene with nothing to
/// draw says so instead.
pub fn show(doc: Doc, scene: &Scene, unit: &str) -> Doc {
    let mut doc = doc;
    if !scene.verts.is_empty() {
        doc = doc.meta("vertices", scene.verts.len().to_string());
    }
    for (k, total) in [("triangles", scene.tri_total), ("lines", scene.line_total), ("points", scene.point_total)] {
        if total > 0 {
            doc = doc.meta(k, total.to_string());
        }
    }
    if let Some((lo, hi)) = scene.bounds() {
        doc = doc.meta("dimensions", dimensions(lo, hi, unit));
        doc = doc.meta(
            "up axis",
            match scene.up {
                Up::Y => "Y",
                Up::Z => "Z",
            },
        );
    }
    match scene.open_edges() {
        Some((0, _)) => doc = doc.meta("surface", "closed: every edge joins two triangles"),
        Some((open, all)) => {
            doc = doc.meta("surface", format!("open: {open} of {all} edges do not join exactly two triangles"))
        }
        None => {}
    }
    for (kept, total, one, many) in [
        (scene.tris.len(), scene.tri_total, "triangle", "triangles"),
        (scene.lines.len(), scene.line_total, "line", "lines"),
        (scene.points.len(), scene.point_total, "point", "points"),
    ] {
        if (kept as u64) < total {
            doc = doc
                .note(format!("{} of {total} are drawn, a sample of the whole model", util::counted(kept, one, many)));
        }
    }
    let Some(picture) = scene.render() else {
        return doc.body(Body::unsupported("the file holds no geometry with a place to draw; what it says is above"));
    };
    if picture.cut {
        doc = doc.note("the drawing stopped at its work budget: some triangles are missing from the picture");
    }
    doc.body(Body::Image {
        src: util::data_url("image/png", &picture.png),
        width: picture.width,
        height: picture.height,
        frames: 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> Scene {
        let mut s = Scene::new(Up::Z);
        for i in 0..8u32 {
            s.vert([(i & 1) as f32, (i >> 1 & 1) as f32, (i >> 2 & 1) as f32]);
        }
        for quad in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
            s.face(&quad, CLAY);
        }
        s
    }

    fn pixels(p: &Picture) -> image::RgbImage {
        image::load_from_memory(&p.png).unwrap().to_rgb8()
    }

    /// A cube is twelve triangles and a closed surface; its picture has
    /// the model in the middle, white at the corners, and three sides of
    /// three different shades — the top the lightest.
    #[test]
    fn a_cube_is_drawn_shaded_and_closed() {
        let s = cube();
        assert_eq!((s.tri_total, s.open_edges()), (12, Some((0, 18))));
        let p = s.render().unwrap();
        let img = pixels(&p);
        assert_eq!((img.width(), img.height()), (p.width, p.height));
        assert_eq!(img.get_pixel(2, 2).0, [255, 255, 255]);
        let (cx, cy) = (p.width / 2, p.height / 2);
        let top = img.get_pixel(cx, cy - p.height / 4).0;
        let left = img.get_pixel(cx - p.width / 6, cy + p.height / 6).0;
        let right = img.get_pixel(cx + p.width / 4, cy + p.height / 8).0;
        assert!(top[0] > left[0] && left[0] > right[0], "{top:?} {left:?} {right:?}");
        // The document says what was drawn.
        let doc = show(Doc::default(), &s, "mm");
        let get = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.clone()).unwrap_or_default();
        assert_eq!(get("triangles"), "12");
        assert_eq!(get("dimensions"), "1 × 1 × 1 mm");
        assert!(get("surface").starts_with("closed"));
        assert!(matches!(doc.body, Body::Image { .. }));
        // An open box says how open it is; no unit is said plainly.
        let mut open = cube();
        open.tris.truncate(10);
        open.tri_total = 10;
        assert_eq!(open.open_edges(), Some((4, 17)));
        assert!(dimensions([0.0; 3], [1.0, 2.0, 3.0], "").ends_with("(the file names no unit)"));
    }

    /// Y-up and Z-up files stand the same way up: a tall box is tall in
    /// both pictures.
    #[test]
    fn up_is_up_whatever_the_axis() {
        for up in [Up::Y, Up::Z] {
            let mut s = Scene::new(up);
            let tall = |x: f32, y: f32, t: f32| if up == Up::Y { [x, t, y] } else { [x, y, t] };
            let a = s.vert(tall(0.0, 0.0, 0.0));
            let b = s.vert(tall(1.0, 0.0, 0.0));
            let c = s.vert(tall(0.0, 0.0, 10.0));
            s.tri(a, b, c, CLAY);
            let p = s.render().unwrap();
            assert!(p.height > p.width, "{up:?}: {} × {}", p.width, p.height);
        }
    }

    /// Nothing in a hostile scene panics or draws forever: indices past
    /// the vertices, places that are no numbers, a million screen-filling
    /// triangles.
    #[test]
    fn a_hostile_scene_is_bounded() {
        let mut s = Scene::new(Up::Z);
        s.vert([f32::NAN, 0.0, 0.0]);
        s.tri(0, 7, 9, CLAY);
        s.line(0, 99, 0);
        s.point([f32::INFINITY, 0.0, 0.0], 0);
        assert!(s.render().is_none() && s.bounds().is_none());
        assert!(matches!(show(Doc::default(), &s, "").body, Body::Unsupported { .. }));
        let mut s = Scene::new(Up::Z);
        let (a, b, c) = (s.vert([0.0, 0.0, 0.0]), s.vert([1e30, 0.0, 0.0]), s.vert([0.0, 0.0, 1e30]));
        for _ in 0..3000 {
            s.tri(a, b, c, CLAY);
        }
        s.point([0.5e30, 0.0, 0.5e30], 0xff0000);
        s.line(a, b, 0);
        let p = s.render().unwrap();
        assert!(p.cut, "three thousand full-screen triangles are past the budget");
        assert_eq!(Scene::stride(10, 4), 3);
        assert_eq!(Scene::stride(4, 4), 1);
    }

    #[test]
    fn transforms_compose_in_order() {
        let m = Mat::translate([1.0, 0.0, 0.0]).mul(&Mat::scale([2.0, 2.0, 2.0]));
        assert_eq!(m.apply([1.0, 1.0, 1.0]), [3.0, 2.0, 2.0]);
        let quarter = Mat::axis_angle([0.0, 0.0, 1.0], std::f32::consts::FRAC_PI_2).apply([1.0, 0.0, 0.0]);
        assert!(quarter[0].abs() < 1e-6 && (quarter[1] - 1.0).abs() < 1e-6, "{quarter:?}");
        let rows = Mat::rows([1.0, 0.0, 0.0, 5.0, 0.0, 1.0, 0.0, 6.0, 0.0, 0.0, 1.0, 7.0, 0.0, 0.0, 0.0, 1.0]);
        assert_eq!(rows.apply([0.0; 3]), [5.0, 6.0, 7.0]);
        assert_eq!(Mat::trs([1.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0], [1.0; 3]).apply([0.0; 3]), [1.0, 2.0, 3.0]);
        assert_eq!(
            (length(12.3456), length(0.001234), length(1500.0), length(0.0)),
            ("12.35".into(), "0.001234".into(), "1500".into(), "0".into())
        );
    }
}
