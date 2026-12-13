//! 3D models: each format's own parser fills one `render3d::Scene` —
//! every triangle, in its own colour where the file has one — and the
//! renderer draws it.

use crate::cad::{self, f32le, u16le, u32le};
use crate::draw2d::{self, Sheet, Style};
use crate::render3d::{self, CLAY, POINT_CAP, Scene, TRI_CAP, Up};
use crate::schema::{Body, Doc};
use crate::util;
use std::collections::HashMap;
use std::path::Path;

/// The formats this module reads.
pub const IDS: &[&str] =
    &["stl", "obj", "mtl", "ply", "3ds", "off", "glb", "gltf", "3mf", "amf3d", "dae", "x3d", "vrml"];

/// Read one of [`IDS`].
pub fn read_as(id: &str, doc: Doc, bytes: &[u8], path: &Path) -> Doc {
    match id {
        "stl" => stl(doc, bytes),
        "obj" => obj(doc, bytes, path),
        "mtl" => mtl(doc, bytes),
        "ply" => ply(doc, bytes),
        "off" => off(doc, bytes),
        "glb" => gltf(doc, bytes, path, true),
        "gltf" => gltf(doc, bytes, path, false),
        "3mf" => three_mf(doc, bytes),
        "amf3d" => amf(doc, bytes),
        "dae" => collada(doc, bytes),
        "x3d" => x3d(doc, bytes, true),
        "vrml" => x3d(doc, bytes, false),
        _ => three_ds(doc, bytes),
    }
}

/// The scene as the document's picture, its summary the format's name
/// and what was counted.
fn done(doc: Doc, label: &str, scene: &Scene, unit: &str) -> Doc {
    let mut parts = vec![label.to_string()];
    for (n, one, many) in [
        (scene.tri_total, "triangle", "triangles"),
        (scene.line_total, "line", "lines"),
        (scene.point_total, "point", "points"),
    ] {
        if n > 0 {
            parts.push(util::counted(n as usize, one, many));
        }
    }
    render3d::show(doc.summary(parts.join(" · ")), scene, unit)
}

/// The colour most of a face's corners agree on: their average.
fn blend(colors: &[Option<u32>], corners: &[u32]) -> Option<u32> {
    let mut sum = [0u32; 3];
    let mut n = 0;
    for c in corners.iter().filter_map(|i| colors.get(*i as usize).copied().flatten()) {
        sum = [sum[0] + (c >> 16 & 255), sum[1] + (c >> 8 & 255), sum[2] + (c & 255)];
        n += 1;
    }
    (n > 0).then(|| (sum[0] / n) << 16 | (sum[1] / n) << 8 | (sum[2] / n))
}

/// A triangle in a texture: each corner, and its place in the picture.
type Dressed = [(u32, [f32; 2]); 3];

/// A texture: the picture a surface wears, small enough that one of its
/// pixels is what a piece of a triangle shows.
struct Skin {
    img: image::RgbImage,
    /// The colour the material multiplies it by, as shares of one.
    tint: [f32; 3],
}

impl Skin {
    fn of(bytes: &[u8]) -> Option<Skin> {
        let reader = || image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok();
        let (w, h) = reader()?.into_dimensions().ok()?;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 64_000_000 {
            return None;
        }
        let img = reader()?.decode().ok()?;
        let img = if w.max(h) > 1024 { img.thumbnail(1024, 1024) } else { img };
        Some(Skin { img: img.to_rgb8(), tint: [1.0; 3] })
    }

    /// A picture beside the model at `path`: its bare name, or below its
    /// folder, never above it.
    fn beside(path: &Path, name: &str) -> Option<Skin> {
        let name = name.replace('\\', "/");
        let inside = !name.split('/').any(|part| part == "..") && !Path::new(&name).is_absolute();
        let small = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() < 64 << 20);
        let file = path.parent().filter(|_| inside).map(|dir| dir.join(name)).filter(|p| small(p))?;
        Skin::of(&std::fs::read(file).ok()?)
    }

    /// Its colour at `u`, `v` (from its top left), repeated past its edges.
    fn at(&self, [u, v]: [f32; 2]) -> u32 {
        let pick = |t: f32, n: u32| ((t.rem_euclid(1.0) * n as f32) as u32).min(n - 1);
        let px = self.img.get_pixel(pick(u, self.img.width()), pick(v, self.img.height())).0;
        let [r, g, b] = [0, 1, 2].map(|c| (f32::from(px[c]) * self.tint[c].clamp(0.0, 1.0)) as u32);
        r << 16 | g << 8 | b
    }

    /// How many pieces a side a triangle is cut into, for a model of
    /// `faces` to show its texture and stay quick to draw.
    fn cuts(faces: usize) -> usize {
        ((400_000 / faces.max(1)) as f32).sqrt().clamp(1.0, 24.0) as usize
    }

    /// A triangle wearing this texture: cut into `cuts` pieces a side,
    /// each in the colour under its middle.
    fn wrap(&self, s: &mut Scene, t: [u32; 3], uv: [[f32; 2]; 3], cuts: usize) {
        let corners = t.map(|i| s.verts[i as usize]);
        let n = cuts as f32;
        // The point a share `i` of the way to the second corner and `j`
        // to the third, in space or on the texture.
        let mid = |c: [f32; 2], i: f32, j: f32, k: f32| k + (c[0] - k) * i + (c[1] - k) * j;
        let place = |i: usize, j: usize| {
            [0, 1, 2].map(|k| mid([corners[1][k], corners[2][k]], i as f32 / n, j as f32 / n, corners[0][k]))
        };
        let color = |i: f32, j: f32| self.at([0, 1].map(|k| mid([uv[1][k], uv[2][k]], i / n, j / n, uv[0][k])));
        let total = s.tri_total + 1;
        for i in 0..cuts {
            for j in 0..cuts - i {
                let (a, b, c) = (place(i, j), place(i + 1, j), place(i, j + 1));
                let (x, y) = (i as f32, j as f32);
                s.soup(a, b, c, color(x + 1.0 / 3.0, y + 1.0 / 3.0));
                if i + j + 1 < cuts {
                    s.soup(b, place(i + 1, j + 1), c, color(x + 2.0 / 3.0, y + 2.0 / 3.0));
                }
            }
        }
        // It is one triangle of the file's, however many pieces draw it.
        s.tri_total = total;
    }
}

/// `doc` saying how many of its textures could not be drawn.
fn unworn(doc: Doc, n: usize) -> Doc {
    match n {
        0 => doc,
        _ => doc.note(format!(
            "{} not beside the model, or of a kind this reader does not open: plain colours stand for them",
            util::counted(n, "texture is", "textures are")
        )),
    }
}

/// Names for the metadata: the first twenty, and how many there are.
fn names(all: &[String]) -> String {
    let shown = all.iter().take(20).map(String::as_str).collect::<Vec<_>>().join(", ");
    if all.len() > 20 { format!("{} ({shown}, …)", all.len()) } else { format!("{} ({shown})", all.len()) }
}

// ---- STL ----

/// An STL: binary when its size is its header's count (a binary file
/// may begin with `solid` too), else ASCII facets.
fn stl(doc: Doc, b: &[u8]) -> Doc {
    let count = u32le(b, 80).map_or(0, |n| n as usize);
    let sized = b.len() >= 84 && count.saturating_mul(50).saturating_add(84) == b.len();
    let mut s = Scene::new(Up::Z);
    if !sized && b.starts_with(b"solid") {
        let (text, _) = util::decode(b);
        let (mut tri, mut n, mut solids) = ([[0f32; 3]; 3], 0, 0usize);
        for line in text.lines() {
            let mut w = line.split_whitespace();
            match w.next() {
                Some("vertex") => {
                    let p: Vec<f32> = w.take(3).filter_map(|v| v.parse().ok()).collect();
                    if p.len() == 3 {
                        tri[n] = [p[0], p[1], p[2]];
                        n += 1;
                        if n == 3 {
                            s.soup(tri[0], tri[1], tri[2], CLAY);
                            n = 0;
                        }
                    }
                }
                Some("solid") => solids += 1,
                _ => {}
            }
        }
        return done(doc.meta("encoding", "ASCII").meta("solids", solids.to_string()), "STL model", &s, "");
    }
    if b.len() < 84 {
        return doc.body(Body::unsupported("not an STL model: its 84-byte header is cut"));
    }
    let n = count.min((b.len() - 84) / 50);
    let attr = |i: usize| u16le(b, 84 + i * 50 + 48).unwrap_or(0);
    // Two colour conventions live in the facet's last two bytes; each is
    // trusted only when its own mark is there.
    let materialise = b[..80].windows(6).position(|w| w == b"COLOR=");
    let viscam = materialise.is_none() && n > 0 && (0..n).all(|i| attr(i) & 0x8000 != 0);
    let five = |v: u16| u32::from(v & 31) * 255 / 31;
    let base = materialise.and_then(|at| b.get(at + 6..at + 9)).map_or(CLAY, |c| cad::rgb(c[0], c[1], c[2]));
    let stride = Scene::stride(n as u64, TRI_CAP) as usize;
    for i in (0..n).step_by(stride) {
        let at = 84 + i * 50;
        let v = |o: usize| [0, 4, 8].map(|k| f32le(b, at + o + k).unwrap_or(f32::NAN));
        let a = attr(i);
        let color = match (materialise.is_some(), viscam) {
            (true, _) if a & 0x8000 == 0 => five(a) << 16 | five(a >> 5) << 8 | five(a >> 10),
            (true, _) => base,
            (_, true) => five(a >> 10) << 16 | five(a >> 5) << 8 | five(a),
            _ => CLAY,
        };
        s.soup(v(12), v(24), v(36), color);
    }
    s.tri_total = n as u64;
    let mut doc = doc.meta("encoding", "binary");
    let header = cad::cstr(&b[..80]);
    if header.chars().filter(|c| c.is_alphanumeric()).count() >= 3 && !header.chars().any(char::is_control) {
        doc = doc.meta("header", header);
    }
    if materialise.is_some() || viscam {
        doc = doc.meta("colours", if viscam { "per facet (VisCAM/SolidView)" } else { "per facet (Materialise)" });
    }
    if count > n {
        doc = doc.note(format!("the header counts {count} triangles, the file holds {n}: it is cut"));
    }
    done(doc, "STL model", &s, "")
}

// ---- OBJ and MTL ----

/// One material of an MTL library.
#[derive(Default, Clone)]
struct Material {
    name: String,
    /// Diffuse, ambient and specular colours.
    kd: Option<u32>,
    ka: Option<u32>,
    ks: Option<u32>,
    /// The picture its surface wears (`map_Kd`).
    map: Option<String>,
    /// What else it says, as written: `Ns 250`, `map_Kd wood.png`.
    other: Vec<String>,
}

fn materials(text: &str) -> Vec<Material> {
    let mut out: Vec<Material> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let (key, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        if key == "newmtl" {
            out.push(Material { name: rest.trim().to_string(), ..Material::default() });
            continue;
        }
        let Some(m) = out.last_mut() else { continue };
        let color = || {
            let v: Vec<f64> = cad::numbers(rest).take(3).collect();
            (v.len() == 3).then(|| cad::rgb_f(v[0] as f32, v[1] as f32, v[2] as f32))
        };
        // Options (`-s 1 1 1`) come before the name.
        if key == "map_Kd" {
            m.map = if rest.trim().starts_with('-') { rest.split_whitespace().last() } else { Some(rest.trim()) }
                .filter(|name| !name.is_empty())
                .map(str::to_string);
        }
        match key {
            "Kd" => m.kd = color(),
            "Ka" => m.ka = color(),
            "Ks" => m.ks = color(),
            "" => {}
            k if k.starts_with('#') => {}
            _ if m.other.len() < 12 => m.other.push(line.to_string()),
            _ => {}
        }
    }
    out
}

/// A material library: every material as a swatch of its diffuse colour
/// with its name and what it says.
fn mtl(doc: Doc, b: &[u8]) -> Doc {
    let all = materials(&util::decode(b).0);
    let mut sheet = Sheet::new(0xffffff);
    for (i, m) in all.iter().take(200).enumerate() {
        let y = -(i as f64) * 14.0;
        let color = m.kd.unwrap_or(CLAY);
        sheet.poly(
            &[[0.0, y], [20.0, y], [20.0, y - 10.0], [0.0, y - 10.0]],
            true,
            Style { stroke: Some(0x424242), ..Style::fill(color) },
        );
        let kd = m.kd.map_or("no Kd".to_string(), draw2d::hex);
        let other: String = m.other.join(" · ").chars().take(70).collect();
        sheet.text([24.0, y - 4.5], 4.0, 0.0, &m.name, 0x212121);
        sheet.text([24.0, y - 9.5], 3.0, 0.0, &format!("{kd}  {other}"), 0x616161);
        // The widest line sets the sheet's width: keep rows readable.
        sheet.line([0.0, y - 12.0], [150.0, y - 12.0], Style::stroke(0xeeeeee));
    }
    let mut doc = doc
        .summary(format!("Material library · {}", util::counted(all.len(), "material", "materials")))
        .meta("materials", names(&all.iter().map(|m| m.name.clone()).collect::<Vec<_>>()));
    if all.len() > 200 {
        doc = doc.note(format!("the first 200 of {} materials are drawn", all.len()));
    }
    draw2d::show(doc, &sheet)
}

/// A Wavefront model: faces of any size, lines and points, each in its
/// material's diffuse colour when the library named by `mtllib` sits
/// beside the file.
fn obj(doc: Doc, b: &[u8], path: &Path) -> Doc {
    let (text, _) = util::decode(b);
    let mut s = Scene::new(Up::Y);
    let mut colors: Vec<Option<u32>> = Vec::new();
    let mut library: HashMap<String, Material> = HashMap::new();
    let mut skins: HashMap<String, Option<Skin>> = HashMap::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    // Faces that wear a texture: drawn last, for the pieces they are cut
    // into bring corners that are no vertices of the file's.
    let mut dressed: Vec<(String, Dressed)> = Vec::new();
    let mut worn: Option<String> = None;
    let (mut libs, mut missing, mut used) = (Vec::new(), Vec::new(), Vec::new());
    let (mut objects, mut groups, mut faces) = (0usize, 0usize, 0u64);
    let mut current: Option<u32> = None;
    let mut joined = String::new();
    for raw in text.lines() {
        // A line ending in `\` goes on in the next.
        let line = match raw.trim_end().strip_suffix('\\') {
            Some(part) => {
                joined.push_str(part);
                joined.push(' ');
                continue;
            }
            None if joined.is_empty() => raw.trim().to_string(),
            None => std::mem::take(&mut joined) + raw,
        };
        let (key, rest) = line.split_once(char::is_whitespace).unwrap_or((&line, ""));
        let rest = rest.trim();
        // An index counts from 1, or back from the last vertex.
        let index = |w: &str, n: usize| -> Option<u32> {
            let i: i64 = w.split('/').next()?.parse().ok()?;
            let at = if i > 0 { i - 1 } else { n as i64 + i };
            (i != 0 && at >= 0 && (at as usize) < n).then_some(at as u32)
        };
        match key {
            "v" => {
                let v: Vec<f64> = cad::numbers(rest).collect();
                if v.len() >= 3 {
                    s.vert([v[0] as f32, v[1] as f32, v[2] as f32]);
                    colors.push((v.len() >= 6).then(|| cad::rgb_f(v[3] as f32, v[4] as f32, v[5] as f32)));
                }
            }
            "vt" => {
                let v: Vec<f64> = cad::numbers(rest).collect();
                // Its height counts from the picture's bottom.
                uvs.push([v.first().map_or(0.0, |u| *u as f32), v.get(1).map_or(0.0, |v| 1.0 - *v as f32)]);
            }
            "f" | "l" => {
                let n = s.verts.len();
                // Each corner's place on the texture, when all have one.
                if let Some(material) = worn.as_ref().filter(|_| key == "f") {
                    let uv = |w: &str| Some(uvs[index(w.split('/').nth(1)?, uvs.len())? as usize]);
                    let corners: Option<Vec<(u32, [f32; 2])>> =
                        rest.split_whitespace().map(|w| Some((index(w, n)?, uv(w)?))).collect();
                    if let Some(c) = corners.filter(|c| c.len() >= 3 && dressed.len() < render3d::TRI_CAP) {
                        faces += 1;
                        dressed.extend((1..c.len() - 1).map(|i| (material.clone(), [c[0], c[i], c[i + 1]])));
                        continue;
                    }
                }
                let corners: Vec<u32> = rest.split_whitespace().filter_map(|w| index(w, n)).collect();
                let color = current.or_else(|| blend(&colors, &corners)).unwrap_or(CLAY);
                if key == "f" {
                    faces += 1;
                    s.face(&corners, color);
                } else {
                    for pair in corners.windows(2) {
                        s.line(pair[0], pair[1], current.unwrap_or(0x37474f));
                    }
                }
            }
            "p" => {
                let n = s.verts.len();
                for i in rest.split_whitespace().filter_map(|w| index(w, n)).collect::<Vec<_>>() {
                    let p = s.verts[i as usize];
                    s.point(p, current.or(colors[i as usize]).unwrap_or(0x37474f));
                }
            }
            "o" => objects += 1,
            "g" => groups += 1,
            "usemtl" => {
                let material = library.get(rest);
                current = material.map(|m| m.kd.unwrap_or(CLAY));
                worn = None;
                if let Some(map) = material.and_then(|m| m.map.as_ref()) {
                    let skin = skins.entry(rest.to_string()).or_insert_with(|| Skin::beside(path, map));
                    worn = skin.is_some().then(|| rest.to_string());
                }
                if !used.iter().any(|u| u == rest) {
                    used.push(rest.to_string());
                }
            }
            "mtllib" => {
                // Only a file beside this one, by its bare name.
                let beside = Path::new(rest).file_name().and_then(|name| Some(path.parent()?.join(name)));
                let small = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() < 32 << 20);
                match beside.filter(|p| small(p)).and_then(|p| std::fs::read(p).ok()) {
                    Some(bytes) => {
                        for m in materials(&util::decode(&bytes).0) {
                            library.insert(m.name.clone(), m);
                        }
                        libs.push(rest.to_string());
                    }
                    None => missing.push(rest.to_string()),
                }
            }
            _ => {}
        }
    }
    let cuts = Skin::cuts(dressed.len());
    for (material, c) in &dressed {
        if let Some(Some(skin)) = skins.get(material) {
            skin.wrap(&mut s, c.map(|c| c.0), c.map(|c| c.1), cuts);
        }
    }
    let mut doc = doc.meta("faces", faces.to_string());
    for (k, n) in [("objects", objects), ("groups", groups)] {
        if n > 0 {
            doc = doc.meta(k, n.to_string());
        }
    }
    if !used.is_empty() {
        doc = doc.meta("materials", names(&used));
    }
    if !libs.is_empty() {
        doc = doc.meta("material library", libs.join(", "));
    }
    if !missing.is_empty() {
        doc = doc.note(format!(
            "its material library {} is not beside the file: the faces are drawn without their colours",
            missing.join(", ")
        ));
    }
    doc = unworn(doc, skins.values().filter(|s| s.is_none()).count());
    done(doc, "Wavefront model", &s, "")
}

// ---- PLY ----

/// A PLY scalar type.
#[derive(Clone, Copy, PartialEq)]
enum Ty {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Ty {
    fn of(name: &str) -> Option<Ty> {
        Some(match name {
            "char" | "int8" => Ty::I8,
            "uchar" | "uint8" => Ty::U8,
            "short" | "int16" => Ty::I16,
            "ushort" | "uint16" => Ty::U16,
            "int" | "int32" => Ty::I32,
            "uint" | "uint32" => Ty::U32,
            "float" | "float32" => Ty::F32,
            "double" | "float64" => Ty::F64,
            _ => return None,
        })
    }

    fn real(self) -> bool {
        matches!(self, Ty::F32 | Ty::F64)
    }
}

/// Where a PLY's values come from: words, or bytes of either order.
enum Values<'a> {
    Words(std::str::SplitAsciiWhitespace<'a>),
    Bytes { b: &'a [u8], at: usize, big: bool },
}

impl Values<'_> {
    fn next(&mut self, ty: Ty) -> Option<f64> {
        match self {
            Values::Words(w) => w.next()?.parse().ok(),
            Values::Bytes { b, at, big } => {
                macro_rules! get {
                    ($t:ty, $n:expr) => {{
                        let raw = cad::bytes_at::<$n>(b, *at)?;
                        *at += $n;
                        (if *big { <$t>::from_be_bytes(raw) } else { <$t>::from_le_bytes(raw) }) as f64
                    }};
                }
                Some(match ty {
                    Ty::I8 => get!(i8, 1),
                    Ty::U8 => get!(u8, 1),
                    Ty::I16 => get!(i16, 2),
                    Ty::U16 => get!(u16, 2),
                    Ty::I32 => get!(i32, 4),
                    Ty::U32 => get!(u32, 4),
                    Ty::F32 => get!(f32, 4),
                    Ty::F64 => get!(f64, 8),
                })
            }
        }
    }
}

/// A PLY model, ASCII or binary of either byte order: its faces in their
/// vertices' or their own colours; with no faces, its vertices as a
/// point cloud.
fn ply(doc: Doc, b: &[u8]) -> Doc {
    let head_end = b.windows(10).position(|w| w == b"end_header").unwrap_or(b.len());
    let body_at = b[head_end..].iter().position(|c| *c == b'\n').map_or(b.len(), |i| head_end + i + 1);
    let header = String::from_utf8_lossy(&b[..head_end]);
    if !header.starts_with("ply") || body_at >= b.len() && head_end == b.len() {
        return doc.body(Body::unsupported("not a PLY model: its header is missing or cut"));
    }
    // (name, count, properties: (name, type, a list's count type))
    type Prop = (String, Ty, Option<Ty>);
    let mut elements: Vec<(String, usize, Vec<Prop>)> = Vec::new();
    let (mut format, mut comments) = (String::new(), Vec::new());
    for line in header.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.as_slice() {
            ["format", kind, ..] => format = kind.to_string(),
            ["comment" | "obj_info", ..] if comments.len() < 8 => comments.push(w[1..].join(" ")),
            ["element", name, n] => elements.push((name.to_string(), n.parse().unwrap_or(0), Vec::new())),
            ["property", "list", count, ty, name] => {
                if let (Some(e), Some(c), Some(t)) = (elements.last_mut(), Ty::of(count), Ty::of(ty)) {
                    e.2.push((name.to_string(), t, Some(c)));
                }
            }
            ["property", ty, name] => {
                if let (Some(e), Some(t)) = (elements.last_mut(), Ty::of(ty)) {
                    e.2.push((name.to_string(), t, None));
                }
            }
            _ => {}
        }
    }
    let text;
    let mut values = match format.as_str() {
        "ascii" => {
            text = String::from_utf8_lossy(&b[body_at..]);
            Values::Words(text.split_ascii_whitespace())
        }
        "binary_little_endian" | "binary_big_endian" => {
            Values::Bytes { b, at: body_at, big: format == "binary_big_endian" }
        }
        _ => return doc.body(Body::unsupported("not a PLY model this reader knows: its format line is missing")),
    };
    let count = |name: &str| elements.iter().find(|e| e.0 == name).map_or(0, |e| e.1);
    let (vertices, faces) = (count("vertex"), count("face"));
    let mut s = Scene::new(Up::Z);
    let mut colors: Vec<Option<u32>> = Vec::new();
    let face_stride = Scene::stride(faces as u64, TRI_CAP / 2) as usize;
    let mut corners: Vec<u32> = Vec::new();
    'all: for (name, n, props) in &elements {
        let at = |want: &[&str]| props.iter().position(|p| want.contains(&p.0.as_str()));
        let xyz = [at(&["x"]), at(&["y"]), at(&["z"])];
        let rgb = [
            at(&["red", "diffuse_red", "r"]),
            at(&["green", "diffuse_green", "g"]),
            at(&["blue", "diffuse_blue", "b"]),
        ];
        let list = at(&["vertex_indices", "vertex_index"]);
        let mut row = vec![0f64; props.len()];
        for i in 0..*n {
            for (k, (_, ty, list_of)) in props.iter().enumerate() {
                match list_of {
                    None => match values.next(*ty) {
                        Some(v) => row[k] = v,
                        None => break 'all,
                    },
                    Some(count_ty) => {
                        let Some(len) = values.next(*count_ty).filter(|l| (0.0..=65_536.0).contains(l)) else {
                            break 'all;
                        };
                        let keep = list == Some(k);
                        if keep {
                            corners.clear();
                        }
                        for _ in 0..len as usize {
                            let Some(v) = values.next(*ty) else { break 'all };
                            if keep && v >= 0.0 {
                                corners.push(v as u32);
                            }
                        }
                    }
                }
            }
            // A colour is bytes, or reals from 0 to 1.
            let color = match rgb {
                [Some(r), Some(g), Some(bl)] => {
                    let ch = |k: usize| if props[k].1.real() { row[k] as f32 } else { row[k] as f32 / 255.0 };
                    Some(cad::rgb_f(ch(r), ch(g), ch(bl)))
                }
                _ => None,
            };
            match (name.as_str(), xyz) {
                ("vertex", [Some(x), Some(y), Some(z)]) => {
                    s.vert([row[x] as f32, row[y] as f32, row[z] as f32]);
                    colors.push(color);
                }
                ("face", _) if list.is_some() && i % face_stride == 0 => {
                    s.face(&corners, color.or_else(|| blend(&colors, &corners)).unwrap_or(CLAY));
                }
                _ => {}
            }
        }
    }
    if face_stride > 1 {
        s.tri_total = s.tri_total.saturating_mul(face_stride as u64);
    }
    if s.tris.is_empty() {
        // A cloud: its own colours, else its height.
        let (lo, hi) = s.verts.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| {
            if p[2].is_finite() { (lo.min(p[2]), hi.max(p[2])) } else { (lo, hi) }
        });
        let stride = Scene::stride(s.verts.len() as u64, POINT_CAP) as usize;
        for i in (0..s.verts.len()).step_by(stride) {
            let p = s.verts[i];
            s.point(p, colors[i].unwrap_or_else(|| cad::ramp((p[2] - lo) / (hi - lo).max(1e-30))));
        }
        s.point_total = s.verts.len() as u64;
    }
    let mut doc = doc
        .meta("encoding", format.replace('_', " "))
        .meta("header", format!("{vertices} vertices, {faces} faces"))
        .meta("colours", if colors.iter().any(Option::is_some) { "per vertex" } else { "none" });
    if !comments.is_empty() {
        doc = doc.meta("comments", comments.join(" · "));
    }
    if s.verts.len() < vertices {
        doc = doc.note(format!("the header counts {vertices} vertices, the file holds {}: it is cut", s.verts.len()));
    }
    done(doc, if s.tris.is_empty() { "PLY point cloud" } else { "PLY model" }, &s, "")
}

// ---- OFF ----

/// An Object File Format mesh: `OFF`, with `C` for vertex colours, `N`
/// for normals, `ST` for texture coordinates before it; faces of any
/// size, each with its own colour when it has one.
fn off(doc: Doc, b: &[u8]) -> Doc {
    let (text, _) = util::decode(b);
    let mut lines = text.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty());
    let Some(first) = lines.next() else {
        return doc.body(Body::unsupported("not an OFF mesh: the file is empty"));
    };
    let (kind, rest) = first.split_once(char::is_whitespace).unwrap_or((first, ""));
    if !kind.ends_with("OFF") || kind.contains('4') || kind.contains('n') {
        return doc.body(Body::unsupported("an OFF file of more than three dimensions: this reader draws 3D meshes"));
    }
    // The counts follow the keyword, on its line or the next.
    let counts: Vec<f64> = if rest.trim().is_empty() {
        cad::numbers(lines.next().unwrap_or("")).collect()
    } else {
        cad::numbers(rest).collect()
    };
    let (Some(nv), Some(nf)) = (counts.first().map(|v| *v as usize), counts.get(1).map(|v| *v as usize)) else {
        return doc.body(Body::unsupported("not an OFF mesh: its vertex and face counts are missing"));
    };
    let skip = 3 + if kind.contains('N') { 3 } else { 0 };
    // Colours are whole numbers to 255 or reals to 1, said by a point.
    let color = |words: &[&str]| -> Option<u32> {
        let v: Vec<f32> = words.iter().take(3).filter_map(|w| w.parse().ok()).collect();
        let scale = if words.iter().take(3).any(|w| w.contains('.')) { 1.0 } else { 255.0 };
        (v.len() == 3).then(|| cad::rgb_f(v[0] / scale, v[1] / scale, v[2] / scale))
    };
    let mut s = Scene::new(Up::Z);
    let mut colors = Vec::new();
    for line in lines.by_ref().take(nv) {
        let w: Vec<&str> = line.split_whitespace().collect();
        let p: Vec<f32> = w.iter().take(3).filter_map(|v| v.parse().ok()).collect();
        if p.len() == 3 {
            s.vert([p[0], p[1], p[2]]);
            colors.push(if kind.contains('C') { color(w.get(skip..).unwrap_or_default()) } else { None });
        }
    }
    let mut faces = 0usize;
    for line in lines.take(nf) {
        let w: Vec<&str> = line.split_whitespace().collect();
        let Some(n) = w.first().and_then(|n| n.parse::<usize>().ok()).filter(|n| *n < w.len()) else { continue };
        let corners: Vec<u32> = w[1..=n].iter().filter_map(|i| i.parse().ok()).collect();
        let own = color(&w[n + 1..]);
        s.face(&corners, own.or_else(|| blend(&colors, &corners)).unwrap_or(CLAY));
        faces += 1;
    }
    let mut doc = doc.meta("header", format!("{kind}: {nv} vertices, {nf} faces"));
    if s.verts.len() < nv || faces < nf {
        doc = doc.note(format!("the file holds {} vertices and {faces} faces of those: it is cut", s.verts.len()));
    }
    done(doc, "OFF mesh", &s, "")
}

// ---- 3DS ----

/// A 3D Studio scene: a tree of chunks (an id, a length, a body). Each
/// object keeps its own vertices — already placed in the scene — and the
/// faces that index them; a face list names the material of its faces.
fn three_ds(doc: Doc, bytes: &[u8]) -> Doc {
    #[derive(Default)]
    struct Found {
        version: Option<u32>,
        objects: Vec<String>,
        /// Materials' names and diffuse colours.
        materials: Vec<(String, u32)>,
        /// Where the object being read starts among the scene's vertices.
        base: u32,
        /// The object's faces, to colour when its material lists come.
        faces: Vec<[u32; 3]>,
    }
    /// The chunks of `b`: `(id, body)`, a length past the end cut to it.
    fn chunks(b: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
        let mut at = 0usize;
        std::iter::from_fn(move || {
            let (id, len) = (u16le(b, at)?, u32le(b, at + 2)? as usize);
            if len < 6 {
                return None;
            }
            let body = &b[at + 6..at.saturating_add(len).min(b.len())];
            at = at.saturating_add(len);
            Some((id, body))
        })
    }
    fn color(b: &[u8]) -> Option<u32> {
        chunks(b).find_map(|(id, c)| match id {
            0x0011 | 0x0012 => Some(cad::rgb(*c.first()?, *c.get(1)?, *c.get(2)?)),
            0x0010 | 0x0013 => Some(cad::rgb_f(f32le(c, 0)?, f32le(c, 4)?, f32le(c, 8)?)),
            _ => None,
        })
    }
    fn walk(b: &[u8], depth: usize, f: &mut Found, s: &mut Scene, pass: u8) {
        if depth > 8 {
            return;
        }
        for (id, body) in chunks(b) {
            let count = u16le(body, 0).map_or(0, usize::from);
            match id {
                0x4d4d | 0x3d3d | 0x4100 => walk(body, depth + 1, f, s, pass),
                0x0002 => f.version = u32le(body, 0),
                0xafff if pass == 0 => {
                    let name = chunks(body).find(|c| c.0 == 0xa000).map(|c| cad::cstr(c.1)).unwrap_or_default();
                    let diffuse = chunks(body).find(|c| c.0 == 0xa020).and_then(|c| color(c.1));
                    f.materials.push((name, diffuse.unwrap_or(CLAY)));
                }
                0x4000 if pass == 1 => {
                    let end = body.iter().position(|c| *c == 0).unwrap_or(body.len());
                    f.objects.push(cad::cstr(body));
                    walk(body.get(end + 1..).unwrap_or_default(), depth + 1, f, s, pass);
                }
                0x4110 if pass == 1 => {
                    f.base = s.verts.len() as u32;
                    for v in body.get(2..).unwrap_or_default().as_chunks::<12>().0.iter().take(count) {
                        s.vert([0, 4, 8].map(|k| f32le(v, k).unwrap_or(f32::NAN)));
                    }
                }
                0x4120 if pass == 1 => {
                    let list = body.get(2..).unwrap_or_default().as_chunks::<8>().0;
                    let n = list.len().min(count);
                    f.faces = list[..n]
                        .iter()
                        .map(|face| [0, 2, 4].map(|k| f.base.saturating_add(u32::from(u16le(face, k).unwrap_or(0)))))
                        .collect();
                    // Each material list after the faces colours its own.
                    let mut colors = vec![CLAY; n];
                    for (_, m) in chunks(body.get(2 + n * 8..).unwrap_or_default()).filter(|c| c.0 == 0x4130) {
                        let end = m.iter().position(|c| *c == 0).unwrap_or(m.len());
                        let (name, rest) = (cad::cstr(m), m.get(end + 1..).unwrap_or_default());
                        let Some(color) = f.materials.iter().find(|x| x.0 == name).map(|x| x.1) else { continue };
                        for i in rest.get(2..).unwrap_or_default().as_chunks::<2>().0.iter().take(count) {
                            if let Some(c) = colors.get_mut(usize::from(u16::from_le_bytes(*i))) {
                                *c = color;
                            }
                        }
                    }
                    for (t, c) in f.faces.iter().zip(colors) {
                        s.tri(t[0], t[1], t[2], c);
                    }
                }
                _ => {}
            }
        }
    }
    let mut found = Found::default();
    let mut s = Scene::new(Up::Z);
    for pass in 0..2 {
        walk(bytes, 0, &mut found, &mut s, pass);
    }
    let mut doc = doc;
    if let Some(v) = found.version {
        doc = doc.meta("version", v.to_string());
    }
    if !found.objects.is_empty() {
        doc = doc.meta("objects", names(&found.objects));
    }
    if !found.materials.is_empty() {
        doc = doc.meta("materials", names(&found.materials.iter().map(|m| m.0.clone()).collect::<Vec<_>>()));
    }
    done(doc, "3D Studio model", &s, "")
}

// ---- glTF ----

/// A glTF scene, as JSON beside its buffers or as one binary file: its
/// nodes walked from the scene's roots, each mesh placed by the
/// transforms above it, in its material's base colour.
fn gltf(doc: Doc, b: &[u8], path: &Path, binary: bool) -> Doc {
    use serde_json::Value;
    let (json, bin) = if binary {
        // A header of twelve bytes, then chunks: a length, a type, data.
        let mut at = 12usize;
        let (mut json, mut bin) = (&b[..0], None);
        while let (Some(len), Some(kind)) = (u32le(b, at), b.get(at + 4..at + 8)) {
            let data = b.get(at + 8..(at + 8).saturating_add(len as usize).min(b.len())).unwrap_or_default();
            match kind {
                b"JSON" => json = data,
                b"BIN\0" if bin.is_none() => bin = Some(data),
                _ => {}
            }
            at = (at + 8).saturating_add(len as usize);
        }
        (json, bin)
    } else {
        (b, None)
    };
    let Ok(v) = serde_json::from_slice::<Value>(json) else {
        return doc.body(Body::unsupported("its JSON does not parse: the file is cut or is no glTF"));
    };
    let list = |key: &str| v[key].as_array().map_or(&[][..], Vec::as_slice);
    // Each buffer's bytes: the binary chunk, a data URL, or a file
    // beside this one (never above its folder).
    let mut missing = Vec::new();
    let buffers: Vec<Vec<u8>> = list("buffers")
        .iter()
        .take(64)
        .map(|buffer| match buffer["uri"].as_str() {
            None => bin.map(<[u8]>::to_vec).unwrap_or_default(),
            Some(uri) if uri.starts_with("data:") => {
                uri.split_once(',').and_then(|(_, data)| util::unbase64(data)).unwrap_or_default()
            }
            Some(uri) => {
                let inside = !uri.split(['/', '\\']).any(|part| part == "..") && !Path::new(uri).is_absolute();
                let beside = path.parent().filter(|_| inside).map(|dir| dir.join(uri));
                let small = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= util::EXPAND_CAP);
                beside.filter(|p| small(p)).and_then(|p| std::fs::read(p).ok()).unwrap_or_else(|| {
                    missing.push(uri.to_string());
                    Vec::new()
                })
            }
        })
        .collect();
    // An accessor's numbers, row by row: `(columns, values)`.
    let accessor = |index: &Value| -> Option<(usize, Vec<f64>)> {
        let a = list("accessors").get(index.as_u64()? as usize)?;
        let view = list("bufferViews").get(a["bufferView"].as_u64()? as usize)?;
        let bytes = buffers.get(view["buffer"].as_u64()? as usize)?;
        let columns = match a["type"].as_str()? {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            _ => return None,
        };
        let kind = a["componentType"].as_u64()?;
        let size = match kind {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return None,
        };
        let count = usize::try_from(a["count"].as_u64()?).ok()?;
        let offset =
            usize::try_from(view["byteOffset"].as_u64().unwrap_or(0) + a["byteOffset"].as_u64().unwrap_or(0)).ok()?;
        let stride = view["byteStride"].as_u64().map_or(columns * size, |s| s as usize).max(columns * size);
        // Every row must lie inside the buffer before one is read.
        let last = count.checked_sub(1)?.checked_mul(stride)?.checked_add(offset)?.checked_add(columns * size)?;
        if last > bytes.len() {
            return None;
        }
        let mut out = Vec::with_capacity(count * columns);
        for row in 0..count {
            for col in 0..columns {
                let at = offset + row * stride + col * size;
                out.push(match kind {
                    5120 => f64::from(bytes[at] as i8),
                    5121 => f64::from(bytes[at]),
                    5122 => f64::from(cad::i16le(bytes, at)?),
                    5123 => f64::from(u16le(bytes, at)?),
                    5125 => f64::from(u32le(bytes, at)?),
                    _ => f64::from(f32le(bytes, at)?),
                });
            }
        }
        Some((columns, out))
    };
    let floats = |value: &Value, n: usize| -> Option<Vec<f32>> {
        let a = value.as_array().filter(|a| a.len() == n)?;
        a.iter().map(|x| x.as_f64().map(|x| x as f32)).collect()
    };
    // Each material's texture: the picture in a buffer, a data URL, or a
    // file beside this one.
    let mut lost = 0usize;
    let skins: Vec<Option<(Skin, String)>> = list("materials")
        .iter()
        .take(256)
        .map(|m| {
            let pbr = &m["pbrMetallicRoughness"];
            let old = &m["extensions"]["KHR_materials_pbrSpecularGlossiness"];
            let map = [&pbr["baseColorTexture"], &old["diffuseTexture"]].into_iter().find(|t| !t.is_null())?;
            let image = list("textures").get(map["index"].as_u64()? as usize)?["source"].as_u64();
            let image = image.and_then(|i| list("images").get(i as usize));
            let skin = image.and_then(|image| match image["uri"].as_str() {
                Some(uri) if uri.starts_with("data:") => Skin::of(&util::unbase64(uri.split_once(',')?.1)?),
                Some(uri) => Skin::beside(path, &uri.replace("%20", " ")),
                None => {
                    let view = list("bufferViews").get(image["bufferView"].as_u64()? as usize)?;
                    let at = view["byteOffset"].as_u64().unwrap_or(0) as usize;
                    let end = at.checked_add(view["byteLength"].as_u64()? as usize)?;
                    Skin::of(buffers.get(view["buffer"].as_u64()? as usize)?.get(at..end)?)
                }
            });
            lost += usize::from(skin.is_none());
            let mut skin = skin?;
            if let Some(f) = floats(&pbr["baseColorFactor"], 4) {
                skin.tint = [f[0], f[1], f[2]];
            }
            Some((skin, format!("TEXCOORD_{}", map["texCoord"].as_u64().unwrap_or(0))))
        })
        .collect();
    let faces: f64 = list("meshes")
        .iter()
        .flat_map(|m| m["primitives"].as_array().map_or(&[][..], Vec::as_slice))
        .filter_map(|p| list("accessors").get(p["indices"].as_u64()? as usize)?["count"].as_f64())
        .sum();
    let cuts = Skin::cuts(faces as usize / 3);
    let mut s = Scene::new(Up::Y);
    let (mut compressed, mut unread) = (0usize, 0usize);
    let mut draw = |s: &mut Scene, mesh: &Value, place: &render3d::Mat| {
        for prim in mesh["primitives"].as_array().map_or(&[][..], Vec::as_slice) {
            if !prim["extensions"]["KHR_draco_mesh_compression"].is_null() {
                compressed += 1;
                continue;
            }
            let Some((3, points)) = accessor(&prim["attributes"]["POSITION"]) else {
                unread += 1;
                continue;
            };
            let material = prim["material"].as_u64().and_then(|m| list("materials").get(m as usize));
            let factor = material.and_then(|m| floats(&m["pbrMetallicRoughness"]["baseColorFactor"], 4));
            let color = factor.map_or(CLAY, |c| cad::rgb_f(c[0], c[1], c[2]));
            let base = s.verts.len() as u32;
            for p in points.as_chunks::<3>().0 {
                s.vert(place.apply([p[0] as f32, p[1] as f32, p[2] as f32]));
            }
            let n = (points.len() / 3) as u32;
            let index: Vec<u32> = match accessor(&prim["indices"]) {
                Some((1, i)) => i.iter().map(|i| *i as u32).filter(|i| *i < n).map(|i| base + i).collect(),
                _ => (base..base + n).collect(),
            };
            // Where each corner lies on the material's texture: numbers as
            // they are, or whole ones for shares of one.
            let worn =
                prim["material"].as_u64().and_then(|m| skins.get(m as usize)?.as_ref()).and_then(|(skin, set)| {
                    let at = &prim["attributes"][set.as_str()];
                    let (2, uv) = accessor(at)? else { return None };
                    let kind = list("accessors").get(at.as_u64()? as usize)?["componentType"].as_u64()?;
                    let whole = match kind {
                        5121 => 255.0,
                        5123 => 65535.0,
                        _ => 1.0,
                    };
                    (uv.len() / 2 == n as usize).then_some((skin, uv, whole))
                });
            if let (Some((skin, uv, whole)), 4 | 5) = (&worn, prim["mode"].as_u64().unwrap_or(4)) {
                let on = |i: u32| [0, 1].map(|k| (uv[(i - base) as usize * 2 + k] / whole) as f32);
                let mut wear = |t: &[u32]| skin.wrap(s, [t[0], t[1], t[2]], [on(t[0]), on(t[1]), on(t[2])], cuts);
                match prim["mode"].as_u64() {
                    Some(5) => index.windows(3).for_each(&mut wear),
                    _ => index.as_chunks::<3>().0.iter().for_each(|t| wear(t)),
                }
                continue;
            }
            match prim["mode"].as_u64().unwrap_or(4) {
                0 => index.iter().for_each(|i| s.point(s.verts[*i as usize], color)),
                1 => index.as_chunks::<2>().0.iter().for_each(|l| s.line(l[0], l[1], color)),
                2 | 3 => index.windows(2).for_each(|l| s.line(l[0], l[1], color)),
                4 => index.as_chunks::<3>().0.iter().for_each(|t| s.tri(t[0], t[1], t[2], color)),
                5 => index.windows(3).for_each(|t| s.tri(t[0], t[1], t[2], color)),
                6 => s.face(&index, color),
                _ => unread += 1,
            }
        }
    };
    // From the scene's roots down; a node visited too deep or too often
    // (a cycle) ends the walk.
    let nodes = list("nodes");
    let children = |n: &Value| -> Vec<usize> {
        n["children"]
            .as_array()
            .map_or(Vec::new(), |c| c.iter().filter_map(|i| i.as_u64().map(|i| i as usize)).collect())
    };
    let scene = v["scene"].as_u64().unwrap_or(0) as usize;
    let mut stack: Vec<(usize, render3d::Mat, usize)> = match list("scenes").get(scene) {
        Some(sc) => children(&serde_json::json!({ "children": sc["nodes"] })),
        None => {
            let below: Vec<usize> = nodes.iter().flat_map(&children).collect();
            (0..nodes.len()).filter(|i| !below.contains(i)).collect()
        }
    }
    .into_iter()
    .map(|i| (i, render3d::Mat::ID, 0))
    .collect();
    let mut visits = 0usize;
    while let Some((i, above, depth)) = stack.pop() {
        visits += 1;
        let Some(node) = nodes.get(i).filter(|_| depth < 64 && visits < 200_000) else { continue };
        let own = match floats(&node["matrix"], 16) {
            Some(m) => render3d::Mat(m.try_into().unwrap_or(render3d::Mat::ID.0)),
            None => {
                let t = floats(&node["translation"], 3).map_or([0.0; 3], |t| [t[0], t[1], t[2]]);
                let r = floats(&node["rotation"], 4).map_or([0.0, 0.0, 0.0, 1.0], |r| [r[0], r[1], r[2], r[3]]);
                let sc = floats(&node["scale"], 3).map_or([1.0; 3], |s| [s[0], s[1], s[2]]);
                render3d::Mat::trs(t, r, sc)
            }
        };
        let place = above.mul(&own);
        if let Some(mesh) = node["mesh"].as_u64().and_then(|m| list("meshes").get(m as usize)) {
            draw(&mut s, mesh, &place);
        }
        stack.extend(children(node).into_iter().map(|c| (c, place, depth + 1)));
    }
    let mut doc = doc;
    for (k, value) in [("glTF version", &v["asset"]["version"]), ("generator", &v["asset"]["generator"])] {
        if let Some(text) = value.as_str() {
            doc = doc.meta(k, text);
        }
    }
    let counts: Vec<String> = [
        ("scenes", "scene"),
        ("nodes", "node"),
        ("meshes", "mesh"),
        ("materials", "material"),
        ("textures", "texture"),
        ("animations", "animation"),
        ("skins", "skin"),
        ("cameras", "camera"),
    ]
    .iter()
    .filter(|(many, _)| !list(many).is_empty())
    .map(|(many, one)| util::counted(list(many).len(), one, many))
    .collect();
    if !counts.is_empty() {
        doc = doc.meta("holds", counts.join(", "));
    }
    let extensions: Vec<&str> = list("extensionsUsed").iter().filter_map(Value::as_str).take(24).collect();
    if !extensions.is_empty() {
        doc = doc.meta("extensions", extensions.join(", "));
    }
    if !missing.is_empty() {
        doc = doc.note(format!(
            "its buffer {} is not beside the file: the meshes it holds are not drawn",
            missing.join(", ")
        ));
    }
    doc = unworn(doc, lost);
    if compressed > 0 {
        doc = doc.note(format!(
            "{} Draco-compressed and not drawn",
            util::counted(compressed, "mesh part is", "mesh parts are")
        ));
    }
    if unread > 0 {
        doc = doc
            .note(format!("{} could not be read and are not drawn", util::counted(unread, "mesh part", "mesh parts")));
    }
    done(doc, if binary { "glTF binary model" } else { "glTF model" }, &s, "m")
}

// ---- 3MF and AMF ----

/// One object of a 3MF model: a mesh of its own, or other objects placed.
#[derive(Default)]
struct Part {
    verts: Vec<[f32; 3]>,
    tris: Vec<([u32; 3], u32)>,
    /// `(model path, object id, transform)`.
    components: Vec<(String, String, render3d::Mat)>,
}

/// A 3MF transform: twelve numbers, the rows of a 4 × 3 matrix whose
/// last row is the translation.
fn transform_3mf(attrs: &str) -> render3d::Mat {
    let m: Vec<f32> =
        cad::attr(attrs, "transform").map_or(Vec::new(), |t| cad::numbers(&t).map(|v| v as f32).collect());
    if m.len() != 12 {
        return render3d::Mat::ID;
    }
    render3d::Mat([m[0], m[1], m[2], 0.0, m[3], m[4], m[5], 0.0, m[6], m[7], m[8], 0.0, m[9], m[10], m[11], 1.0])
}

/// `#RRGGBB` or `#RRGGBBAA` as a colour.
fn hex_color(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim().strip_prefix('#')?.get(..6)?, 16).ok()
}

/// A 3MF package: the objects of its model part — and of the parts those
/// name — placed by its build items, in their base materials' colours.
fn three_mf(doc: Doc, b: &[u8]) -> Doc {
    let Some(members) = cad::zip_members(b) else {
        return doc.body(Body::unsupported("not a 3MF package: its ZIP directory is missing or cut"));
    };
    let has = |name: &str| members.iter().any(|m| m.name.eq_ignore_ascii_case(name));
    let Some(root) = members.iter().find(|m| m.name.starts_with("3D/") && m.name.ends_with(".model")) else {
        return doc.body(Body::unsupported("the package holds no 3D model part"));
    };
    let root = root.name.clone();
    let mut parts: HashMap<(String, String), Part> = HashMap::new();
    let mut items: Vec<(String, String, render3d::Mat)> = Vec::new();
    let (mut unit, mut facts) = (String::from("millimeter"), Vec::new());
    // The root model, then each part a component or an item names.
    let mut queue = vec![root.clone()];
    let mut read = 0;
    while let Some(model) = queue.pop() {
        read += 1;
        let Some(bytes) = cad::zip_read(b, &model) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        let mut colors: HashMap<String, Vec<u32>> = HashMap::new();
        let (mut group, mut object, mut pid) = (String::new(), String::new(), (String::new(), 0usize));
        let mut meta_name: Option<String> = None;
        for token in cad::xml(&text) {
            match token {
                cad::Xml::Open { name, attrs, .. } => {
                    let get = |k: &str| cad::attr(attrs, k);
                    let index = |k: &str| get(k).and_then(|v| v.parse::<u32>().ok());
                    // A part named by `p:path` lives in another model.
                    let elsewhere = || get("p:path").map(|p| p.trim_start_matches('/').to_string());
                    match cad::local(name) {
                        "model" if model == root => unit = get("unit").unwrap_or(unit),
                        "metadata" => meta_name = get("name"),
                        "basematerials" | "colorgroup" => group = get("id").unwrap_or_default(),
                        "base" | "color" => {
                            let c = get("displaycolor").or_else(|| get("color")).and_then(|c| hex_color(&c));
                            colors.entry(group.clone()).or_default().push(c.unwrap_or(CLAY));
                        }
                        "object" => {
                            object = get("id").unwrap_or_default();
                            pid = (get("pid").unwrap_or_default(), index("pindex").unwrap_or(0) as usize);
                            parts.entry((model.clone(), object.clone())).or_default();
                        }
                        "vertex" => {
                            let p = ["x", "y", "z"].map(|k| cad::attr_f(attrs, k).unwrap_or(f64::NAN) as f32);
                            if let Some(part) = parts.get_mut(&(model.clone(), object.clone())) {
                                part.verts.push(p);
                            }
                        }
                        "triangle" => {
                            let (group, at) = (
                                get("pid").unwrap_or_else(|| pid.0.clone()),
                                index("p1").map_or(pid.1, |i| i as usize),
                            );
                            let color = colors.get(&group).and_then(|c| c.get(at)).copied().unwrap_or(CLAY);
                            if let (Some(a), Some(b), Some(c), Some(part)) =
                                (index("v1"), index("v2"), index("v3"), parts.get_mut(&(model.clone(), object.clone())))
                            {
                                part.tris.push(([a, b, c], color));
                            }
                        }
                        "component" | "item" => {
                            let target = elsewhere().unwrap_or_else(|| model.clone());
                            if target != model && !parts.keys().any(|k| k.0 == target) && read + queue.len() < 64 {
                                queue.push(target.clone());
                            }
                            let placed = (target, get("objectid").unwrap_or_default(), transform_3mf(attrs));
                            match (cad::local(name), parts.get_mut(&(model.clone(), object.clone()))) {
                                ("component", Some(part)) => part.components.push(placed),
                                ("item", _) => items.push(placed),
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
                cad::Xml::Text(t) => {
                    if let Some(name) = meta_name.take().filter(|_| facts.len() < 12 && !t.trim().is_empty()) {
                        facts.push((name, cad::unescape(t.trim())));
                    }
                }
                cad::Xml::Close(_) => {}
            }
        }
    }
    // Place: an object's own mesh, and the objects it is made of.
    let mut s = Scene::new(Up::Z);
    let mut stack: Vec<(String, String, render3d::Mat, usize)> =
        items.iter().map(|(m, o, t)| (m.clone(), o.clone(), *t, 0)).collect();
    let mut placed = 0usize;
    while let Some((model, id, place, depth)) = stack.pop() {
        placed += 1;
        let Some(part) = parts.get(&(model, id)).filter(|_| depth < 16 && placed < 100_000) else { continue };
        let base = s.verts.len() as u32;
        for p in &part.verts {
            s.vert(place.apply(*p));
        }
        for (t, color) in &part.tris {
            s.tri(base.saturating_add(t[0]), base.saturating_add(t[1]), base.saturating_add(t[2]), *color);
        }
        stack.extend(part.components.iter().map(|(m, o, t)| (m.clone(), o.clone(), place.mul(t), depth + 1)));
    }
    let mut doc = doc.meta("objects", parts.len().to_string()).meta("build items", items.len().to_string());
    for (k, v) in facts {
        doc = doc.meta(k, v);
    }
    if let Some(thumb) = members.iter().find(|m| m.name.to_ascii_lowercase().contains("thumbnail")) {
        doc = doc
            .meta("thumbnail", format!("{} ({}), not shown: the model is drawn", thumb.name, util::size(thumb.size)));
    }
    for (member, what) in [
        ("Metadata/Slic3r_PE.config", "PrusaSlicer project"),
        ("Metadata/project_settings.config", "Bambu Studio / OrcaSlicer project"),
        ("Cura/version.ini", "Cura project"),
    ] {
        if has(member) {
            doc = doc.meta("project", what);
        }
    }
    done(doc, "3MF model", &s, &unit)
}

/// An Additive Manufacturing File, as XML or as the ZIP that holds it:
/// each object's volumes in their materials' colours.
fn amf(doc: Doc, b: &[u8]) -> Doc {
    let inner;
    let xml = if b.starts_with(b"PK") {
        let name = cad::zip_members(b).and_then(|m| m.into_iter().find(|m| m.name.ends_with(".amf")));
        match name.and_then(|m| cad::zip_read(b, &m.name)) {
            Some(bytes) => {
                inner = bytes;
                &inner[..]
            }
            _ => return doc.body(Body::unsupported("the ZIP holds no AMF part this reader can open")),
        }
    } else {
        b
    };
    let text = String::from_utf8_lossy(xml);
    let mut s = Scene::new(Up::Z);
    let (mut unit, mut objects, mut volumes) = (String::new(), 0usize, 0usize);
    let mut materials: HashMap<String, u32> = HashMap::new();
    let mut facts: Vec<(String, String)> = Vec::new();
    // Where the walk is: the open elements, innermost last.
    let mut open: Vec<&str> = Vec::new();
    let (mut base, mut point, mut tri, mut rgb) = (0u32, [f32::NAN; 3], [u32::MAX; 3], [0f32; 3]);
    let (mut material, mut color, mut meta_name) = (String::new(), CLAY, None);
    for token in cad::xml(&text) {
        match token {
            cad::Xml::Open { name, attrs, empty } => {
                match cad::local(name) {
                    "amf" => unit = cad::attr(attrs, "unit").unwrap_or_default(),
                    "object" => {
                        objects += 1;
                        base = s.verts.len() as u32;
                    }
                    "material" => material = cad::attr(attrs, "id").unwrap_or_default(),
                    "volume" => {
                        volumes += 1;
                        color = cad::attr(attrs, "materialid").and_then(|m| materials.get(&m).copied()).unwrap_or(CLAY);
                    }
                    "metadata" => meta_name = cad::attr(attrs, "type"),
                    _ => {}
                }
                if !empty {
                    open.push(cad::local(name));
                }
            }
            cad::Xml::Text(t) => {
                let value = t.trim().parse::<f64>().unwrap_or(f64::NAN);
                match open.last().copied().unwrap_or("") {
                    "x" => point[0] = value as f32,
                    "y" => point[1] = value as f32,
                    "z" => point[2] = value as f32,
                    "v1" => tri[0] = value as u32,
                    "v2" => tri[1] = value as u32,
                    "v3" => tri[2] = value as u32,
                    "r" => rgb[0] = value as f32,
                    "g" => rgb[1] = value as f32,
                    "b" => rgb[2] = value as f32,
                    "metadata" => {
                        if let Some(name) = meta_name.take().filter(|_| facts.len() < 12 && open.len() <= 3) {
                            facts.push((name, cad::unescape(t.trim())));
                        }
                    }
                    _ => {}
                }
            }
            cad::Xml::Close(name) => {
                let name = cad::local(name);
                match name {
                    "coordinates" => {
                        s.vert(point);
                    }
                    "triangle" => s.tri(
                        base.saturating_add(tri[0]),
                        base.saturating_add(tri[1]),
                        base.saturating_add(tri[2]),
                        color,
                    ),
                    // A colour belongs to what it is written in.
                    "color" => match open.iter().rev().nth(1).copied() {
                        Some("material") => _ = materials.insert(material.clone(), cad::rgb_f(rgb[0], rgb[1], rgb[2])),
                        Some("volume" | "object") => color = cad::rgb_f(rgb[0], rgb[1], rgb[2]),
                        _ => {}
                    },
                    _ => {}
                }
                if let Some(at) = open.iter().rposition(|o| *o == name) {
                    open.truncate(at);
                }
            }
        }
    }
    let mut doc = doc.meta("objects", objects.to_string()).meta("volumes", volumes.to_string());
    if !materials.is_empty() {
        doc = doc.meta("materials", materials.len().to_string());
    }
    for (k, v) in facts {
        doc = doc.meta(k, v);
    }
    done(doc, "AMF model", &s, &unit)
}

// ---- COLLADA ----

/// A COLLADA scene: its geometries placed by the visual scene's nodes,
/// each part in the diffuse colour of the material bound to it.
fn collada(doc: Doc, b: &[u8]) -> Doc {
    use render3d::Mat;
    let text = String::from_utf8_lossy(b);
    let id_of = |attrs: &str, key: &str| cad::attr(attrs, key).unwrap_or_default().trim_start_matches('#').to_string();
    /// One `<triangles>`, `<polylist>` or `<polygons>`: its material
    /// symbol, the source of its positions, its triangles.
    struct Prim {
        material: String,
        source: String,
        tris: Vec<u32>,
        lines: bool,
    }
    let mut sources: HashMap<String, Vec<f32>> = HashMap::new();
    let mut vertices: HashMap<String, String> = HashMap::new();
    let mut geometries: Vec<(String, Vec<Prim>)> = Vec::new();
    let (mut effects, mut materials): (HashMap<String, u32>, HashMap<String, String>) = Default::default();
    // (geometry, where, material symbol → material)
    let mut placed: Vec<(String, Mat, HashMap<String, String>)> = Vec::new();
    let mut open: Vec<&str> = Vec::new();
    let mut nodes: Vec<Mat> = Vec::new();
    let (mut source, mut verts, mut effect, mut material) =
        (String::new(), String::new(), String::new(), String::new());
    // The primitive being read: its stride, its vertex offset, counts.
    let (mut stride, mut offset, mut vcount, mut prim): (usize, usize, Vec<usize>, Option<Prim>) =
        (1, 0, Vec::new(), None);
    let (mut up, mut unit, mut tool) = (Up::Y, String::new(), String::new());
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for token in cad::xml(&text) {
        match token {
            cad::Xml::Open { name, attrs, empty } => {
                let name = cad::local(name);
                let parent = open.last().copied().unwrap_or("");
                match name {
                    "unit" => unit = cad::attr(attrs, "name").unwrap_or_default(),
                    "source" if parent == "mesh" => source = id_of(attrs, "id"),
                    "vertices" => verts = id_of(attrs, "id"),
                    "input" if parent == "vertices" && cad::attr(attrs, "semantic").as_deref() == Some("POSITION") => {
                        vertices.insert(verts.clone(), id_of(attrs, "source"));
                    }
                    "geometry" => geometries.push((id_of(attrs, "id"), Vec::new())),
                    "triangles" | "polylist" | "polygons" | "lines" | "linestrips" => {
                        (stride, offset, vcount) = (1, 0, Vec::new());
                        prim = Some(Prim {
                            material: cad::attr(attrs, "material").unwrap_or_default(),
                            source: String::new(),
                            tris: Vec::new(),
                            lines: name.starts_with("line"),
                        });
                    }
                    "input" => {
                        let at = cad::attr(attrs, "offset").and_then(|o| o.parse::<usize>().ok()).unwrap_or(0);
                        stride = stride.max(at + 1).min(64);
                        if let (Some(p), Some("VERTEX")) = (prim.as_mut(), cad::attr(attrs, "semantic").as_deref()) {
                            p.source = vertices.get(&id_of(attrs, "source")).cloned().unwrap_or_default();
                            offset = at;
                        }
                    }
                    "effect" => effect = id_of(attrs, "id"),
                    "material" if parent == "library_materials" => material = id_of(attrs, "id"),
                    "instance_effect" => _ = materials.insert(material.clone(), id_of(attrs, "url")),
                    "node" if open.contains(&"library_visual_scenes") => {
                        nodes.push(nodes.last().copied().unwrap_or(Mat::ID))
                    }
                    "instance_geometry" if !nodes.is_empty() => {
                        placed.push((id_of(attrs, "url"), nodes.last().copied().unwrap_or(Mat::ID), HashMap::new()))
                    }
                    "instance_material" => {
                        if let Some(p) = placed.last_mut() {
                            p.2.insert(cad::attr(attrs, "symbol").unwrap_or_default(), id_of(attrs, "target"));
                        }
                    }
                    _ => {}
                }
                if matches!(name, "geometry" | "material" | "animation" | "camera" | "light" | "image" | "controller")
                    && parent.starts_with("library_")
                {
                    *counts.entry(name).or_insert(0) += 1;
                }
                if !empty {
                    open.push(name);
                } else if name == "node" && open.contains(&"library_visual_scenes") {
                    nodes.pop();
                }
            }
            cad::Xml::Text(t) => {
                let numbers = || cad::numbers(t).map(|v| v as f32).collect::<Vec<f32>>();
                let inside = |name: &str| open.len() >= 2 && open[open.len() - 2] == name;
                match open.last().copied().unwrap_or("") {
                    "up_axis" => up = if t.trim() == "Z_UP" { Up::Z } else { Up::Y },
                    "authoring_tool" => tool = cad::unescape(t.trim()),
                    "float_array" => _ = sources.insert(source.clone(), numbers()),
                    "color" if inside("diffuse") => {
                        let c = numbers();
                        if c.len() >= 3 {
                            effects.insert(effect.clone(), cad::rgb_f(c[0], c[1], c[2]));
                        }
                    }
                    "vcount" => vcount = cad::numbers(t).map(|v| v as usize).collect(),
                    "p" => {
                        if let Some(p) = prim.as_mut() {
                            // Each corner is `stride` indices; the vertex's
                            // is the one at its offset.
                            let corners: Vec<u32> =
                                cad::numbers(t).skip(offset).step_by(stride).map(|v| v as u32).collect();
                            let mut face = |f: &[u32]| {
                                for i in 1..f.len().saturating_sub(1) {
                                    p.tris.extend([f[0], f[i], f[i + 1]]);
                                }
                            };
                            match open.get(open.len().saturating_sub(2)).copied() {
                                Some("triangles") => p.tris.extend(&corners[..corners.len() / 3 * 3]),
                                Some("polylist") => {
                                    let mut at = 0;
                                    for n in &vcount {
                                        let Some(f) = corners.get(at..at + n) else { break };
                                        face(f);
                                        at += n;
                                    }
                                }
                                Some("polygons") => face(&corners),
                                Some("lines") => p.tris.extend(&corners[..corners.len() / 2 * 2]),
                                Some("linestrips") => p.tris.extend(corners.windows(2).flatten()),
                                _ => {}
                            }
                        }
                    }
                    // A node's transforms apply in the order written.
                    kind @ ("matrix" | "translate" | "rotate" | "scale") if inside("node") => {
                        let v = numbers();
                        let m = match (kind, v.len()) {
                            ("matrix", 16) => Mat::rows(v.try_into().unwrap_or(Mat::ID.0)),
                            ("translate", 3) => Mat::translate([v[0], v[1], v[2]]),
                            ("rotate", 4) => Mat::axis_angle([v[0], v[1], v[2]], v[3].to_radians()),
                            ("scale", 3) => Mat::scale([v[0], v[1], v[2]]),
                            _ => Mat::ID,
                        };
                        if let Some(top) = nodes.last_mut() {
                            *top = top.mul(&m);
                        }
                    }
                    _ => {}
                }
            }
            cad::Xml::Close(name) => {
                let name = cad::local(name);
                if let Some(at) = open.iter().rposition(|o| *o == name) {
                    open.truncate(at);
                }
                match name {
                    "triangles" | "polylist" | "polygons" | "lines" | "linestrips" => {
                        if let (Some(p), Some(g)) = (prim.take(), geometries.last_mut()) {
                            g.1.push(p);
                        }
                    }
                    "node" if open.contains(&"library_visual_scenes") => _ = nodes.pop(),
                    _ => {}
                }
            }
        }
    }
    // A file with no scene still shows its geometries, where they are.
    if placed.is_empty() {
        placed = geometries.iter().map(|g| (g.0.clone(), Mat::ID, HashMap::new())).collect();
    }
    let mut s = Scene::new(up);
    for (id, place, bound) in placed.iter().take(100_000) {
        let Some((_, prims)) = geometries.iter().find(|g| g.0 == *id) else { continue };
        for p in prims {
            let Some(points) = sources.get(&p.source) else { continue };
            let effect = bound.get(&p.material).or(Some(&p.material)).and_then(|m| materials.get(m));
            let color = effect.and_then(|e| effects.get(e)).copied().unwrap_or(CLAY);
            let base = s.verts.len() as u32;
            for v in points.as_chunks::<3>().0 {
                s.vert(place.apply(*v));
            }
            let n = (points.len() / 3) as u32;
            if p.lines {
                p.tris
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .filter(|l| l.iter().all(|i| *i < n))
                    .for_each(|l| s.line(base + l[0], base + l[1], color));
            } else {
                p.tris
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .filter(|t| t.iter().all(|i| *i < n))
                    .for_each(|t| s.tri(base + t[0], base + t[1], base + t[2], color));
            }
        }
    }
    let mut doc = doc;
    if !tool.is_empty() {
        doc = doc.meta("written by", tool);
    }
    let plural = |k: &str| if k == "geometry" { "geometries".to_string() } else { format!("{k}s") };
    let mut held: Vec<String> = counts.iter().map(|(k, n)| util::counted(*n, k, &plural(k))).collect();
    held.sort();
    if !held.is_empty() {
        doc = doc.meta("libraries", held.join(", "));
    }
    done(doc, "COLLADA scene", &s, &unit)
}

// ---- X3D and VRML ----

/// A node of an X3D or VRML scene: its type, its fields as written, the
/// nodes inside it.
#[derive(Clone, Default)]
struct VNode {
    kind: String,
    fields: Vec<(String, String)>,
    kids: Vec<VNode>,
}

impl VNode {
    fn field(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|f| f.0 == name).map(|f| f.1.as_str())
    }

    fn floats(&self, name: &str) -> Vec<f32> {
        self.field(name).map_or(Vec::new(), |v| cad::numbers(v).map(|x| x as f32).collect())
    }

    fn kid(&self, kind: &str) -> Option<&VNode> {
        self.kids.iter().find(|k| k.kind == kind)
    }
}

/// An X3D document's elements as nodes, attributes as fields.
fn x3d_nodes(text: &str) -> VNode {
    let mut stack = vec![VNode::default()];
    for token in cad::xml(text) {
        match token {
            cad::Xml::Open { name, attrs, empty } => {
                let mut node = VNode { kind: cad::local(name).to_string(), ..VNode::default() };
                let mut rest = attrs;
                while let Some(eq) = rest.find('=') {
                    let key = rest[..eq].trim();
                    let after = rest[eq + 1..].trim_start();
                    let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else { break };
                    let Some(end) = after[1..].find(quote) else { break };
                    node.fields.push((key.to_string(), cad::unescape(&after[1..1 + end])));
                    rest = &after[end + 2..];
                }
                if empty {
                    if let Some(top) = stack.last_mut() {
                        top.kids.push(node);
                    }
                } else if stack.len() < 64 {
                    stack.push(node);
                }
            }
            cad::Xml::Close(_) if stack.len() > 1 => {
                let node = stack.pop().unwrap_or_default();
                if let Some(top) = stack.last_mut() {
                    top.kids.push(node);
                }
            }
            _ => {}
        }
    }
    while stack.len() > 1 {
        let node = stack.pop().unwrap_or_default();
        if let Some(top) = stack.last_mut() {
            top.kids.push(node);
        }
    }
    stack.pop().unwrap_or_default()
}

/// A VRML text's nodes: `DEF name Type { field value … }`, values being
/// numbers, strings, lists or nodes.
fn vrml_nodes(text: &str) -> VNode {
    // Words, quoted strings and the four brackets.
    let mut tokens: Vec<&str> = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
            let Some(first) = rest.chars().next() else { break };
            let len = match first {
                '#' => break,
                '{' | '}' | '[' | ']' => 1,
                '"' => rest[1..].find('"').map_or(rest.len(), |e| e + 2),
                _ => rest
                    .find(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | '}' | '[' | ']' | '#'))
                    .unwrap_or(rest.len()),
            };
            tokens.push(&rest[..len]);
            rest = &rest[len..];
        }
    }
    fn is_node(t: &str) -> bool {
        matches!(t, "DEF" | "USE")
            || t.starts_with(|c: char| c.is_ascii_uppercase()) && !matches!(t, "TRUE" | "FALSE" | "NULL")
    }
    fn node(t: &[&str], at: &mut usize, depth: usize) -> VNode {
        let mut n = VNode::default();
        if t.get(*at) == Some(&"USE") {
            n.kind = "USE".into();
            n.fields.push(("USE".into(), t.get(*at + 1).unwrap_or(&"").to_string()));
            *at += 2;
            return n;
        }
        if t.get(*at) == Some(&"DEF") {
            n.fields.push(("DEF".into(), t.get(*at + 1).unwrap_or(&"").to_string()));
            *at += 2;
        }
        n.kind = t.get(*at).unwrap_or(&"").to_string();
        *at += 1;
        if t.get(*at) != Some(&"{") || depth > 48 {
            return n;
        }
        *at += 1;
        while let Some(name) = t.get(*at).copied() {
            // VRML 1.0 writes a node's children straight inside it.
            if is_node(name) && (matches!(name, "DEF" | "USE") || t.get(*at + 1) == Some(&"{")) {
                n.kids.push(node(t, at, depth + 1));
                continue;
            }
            *at += 1;
            if name == "}" {
                break;
            }
            match t.get(*at).copied() {
                Some("[") => {
                    *at += 1;
                    let mut raw = String::new();
                    while let Some(v) = t.get(*at).copied().filter(|v| *v != "]") {
                        if is_node(v) {
                            n.kids.push(node(t, at, depth + 1));
                        } else {
                            raw.push_str(v);
                            raw.push(' ');
                            *at += 1;
                        }
                    }
                    *at += 1;
                    n.fields.push((name.to_string(), raw));
                }
                Some(v) if is_node(v) => n.kids.push(node(t, at, depth + 1)),
                _ => {
                    let mut raw = String::new();
                    while let Some(v) = t.get(*at).copied().filter(|v| {
                        v.starts_with('"') || v.parse::<f64>().is_ok() || matches!(*v, "TRUE" | "FALSE" | "NULL")
                    }) {
                        raw.push_str(v);
                        raw.push(' ');
                        *at += 1;
                    }
                    n.fields.push((name.to_string(), raw));
                }
            }
        }
        n
    }
    let mut root = VNode::default();
    let mut at = 0;
    while at < tokens.len() {
        match tokens[at] {
            // A route joins fields: `ROUTE a.b TO c.d`.
            "ROUTE" => at += 4,
            t if is_node(t) => root.kids.push(node(&tokens, &mut at, 0)),
            _ => at += 1,
        }
    }
    root
}

/// A surface of revolution about the Y axis through `profile`'s
/// `(radius, height)` points: a sphere, a cylinder, a cone.
fn revolve(s: &mut Scene, place: &render3d::Mat, profile: &[(f32, f32)], color: u32) {
    const AROUND: u32 = 32;
    let base = s.verts.len() as u32;
    for (r, y) in profile {
        for k in 0..AROUND {
            let a = k as f32 / AROUND as f32 * std::f32::consts::TAU;
            s.vert(place.apply([r * a.cos(), *y, -r * a.sin()]));
        }
    }
    for ring in 0..profile.len().saturating_sub(1) as u32 {
        for k in 0..AROUND {
            let at = |ring: u32, k: u32| base + ring * AROUND + k % AROUND;
            s.face(&[at(ring, k), at(ring + 1, k), at(ring + 1, k + 1), at(ring, k + 1)], color);
        }
    }
}

/// An X3D or VRML scene: its shapes — indexed face, triangle and line
/// sets, point sets, boxes, spheres, cylinders and cones — placed by the
/// transforms around them, in their materials' diffuse colours.
fn x3d(doc: Doc, b: &[u8], xml: bool) -> Doc {
    use render3d::Mat;
    let (text, _) = util::decode(b);
    if b.starts_with(b"\x1f\x8b") {
        return doc.body(Body::unsupported("a gzip-compressed VRML world: unpack it to see the scene"));
    }
    let root = if xml { x3d_nodes(&text) } else { vrml_nodes(&text) };
    /// What the walk carries: the nodes named by DEF, and VRML 1.0's
    /// running coordinates and colour.
    struct Walk<'a> {
        defs: HashMap<String, &'a VNode>,
        s: Scene,
        visits: usize,
        shapes: usize,
        skipped: usize,
    }
    fn walk<'a>(n: &'a VNode, place: Mat, state: &mut (Vec<f32>, u32), w: &mut Walk<'a>, depth: usize) {
        w.visits += 1;
        if depth > 48 || w.visits > 2_000_000 {
            return;
        }
        if let Some(name) = n.field("DEF") {
            w.defs.entry(name.trim().to_string()).or_insert(n);
        }
        if let Some(target) = n.field("USE").and_then(|u| w.defs.get(u.trim()).copied()) {
            return walk(target, place, state, w, depth + 1);
        }
        let v3 = |name: &str, or: [f32; 3]| n.floats(name).get(..3).map_or(or, |v| [v[0], v[1], v[2]]);
        let rotation =
            |name: &str| n.floats(name).get(..4).map_or(Mat::ID, |r| Mat::axis_angle([r[0], r[1], r[2]], r[3]));
        let coords =
            |n: &VNode, state: &(Vec<f32>, u32)| n.kid("Coordinate").map_or(state.0.clone(), |c| c.floats("point"));
        // Index lists end each face or line with -1.
        let lists = |name: &str| -> Vec<Vec<u32>> {
            let all: Vec<f64> = n.field(name).map_or(Vec::new(), |v| cad::numbers(v).collect());
            all.split(|i| *i < 0.0).filter(|f| !f.is_empty()).map(|f| f.iter().map(|i| *i as u32).collect()).collect()
        };
        let add = |w: &mut Walk, points: &[f32]| -> (u32, u32) {
            let base = w.s.verts.len() as u32;
            for p in points.as_chunks::<3>().0 {
                w.s.vert(place.apply(*p));
            }
            (base, (points.len() / 3) as u32)
        };
        let color = state.1;
        match n.kind.as_str() {
            "Shape" => {
                let diffuse = n.kid("Appearance").and_then(|a| a.kid("Material")).map(|m| m.floats("diffuseColor"));
                let mut inner =
                    (state.0.clone(), diffuse.filter(|c| c.len() >= 3).map_or(CLAY, |c| cad::rgb_f(c[0], c[1], c[2])));
                w.shapes += 1;
                for k in n.kids.iter().filter(|k| k.kind != "Appearance") {
                    walk(k, place, &mut inner, w, depth + 1);
                }
            }
            "IndexedFaceSet" | "IndexedLineSet" => {
                let (base, count) = add(w, &coords(n, state));
                for f in lists("coordIndex").iter().filter(|f| f.iter().all(|i| *i < count)) {
                    let f: Vec<u32> = f.iter().map(|i| base + i).collect();
                    if n.kind == "IndexedFaceSet" {
                        w.s.face(&f, color);
                    } else {
                        f.windows(2).for_each(|l| w.s.line(l[0], l[1], color));
                    }
                }
            }
            "IndexedTriangleSet" | "TriangleSet" => {
                let (base, count) = add(w, &coords(n, state));
                let index: Vec<u32> = if n.kind == "TriangleSet" {
                    (0..count).collect()
                } else {
                    n.floats("index").iter().map(|i| *i as u32).collect()
                };
                for t in index.as_chunks::<3>().0.iter().filter(|t| t.iter().all(|i| *i < count)) {
                    w.s.tri(base + t[0], base + t[1], base + t[2], color);
                }
            }
            "PointSet" => {
                for p in coords(n, state).as_chunks::<3>().0 {
                    w.s.point(place.apply(*p), color);
                }
            }
            "Box" | "Cube" => {
                let size = if n.kind == "Box" {
                    v3("size", [2.0; 3])
                } else {
                    [n.floats("width"), n.floats("height"), n.floats("depth")]
                        .map(|v| v.first().copied().unwrap_or(2.0))
                };
                let corners: Vec<f32> = (0..8)
                    .flat_map(|i| [0, 1, 2].map(|a| if i >> a & 1 == 1 { size[a] / 2.0 } else { -size[a] / 2.0 }))
                    .collect();
                let (base, _) = add(w, &corners);
                for q in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
                    w.s.face(&q.map(|i| base + i), color);
                }
            }
            "Sphere" => {
                let r = n.floats("radius").first().copied().unwrap_or(1.0);
                let profile: Vec<(f32, f32)> = (0..=16)
                    .map(|k| (std::f32::consts::PI * k as f32 / 16.0).sin_cos())
                    .map(|(sin, cos)| (r * sin, r * cos))
                    .collect();
                revolve(&mut w.s, &place, &profile, color);
            }
            "Cylinder" | "Cone" => {
                let h = n.floats("height").first().copied().unwrap_or(2.0) / 2.0;
                let bottom =
                    n.floats(if n.kind == "Cone" { "bottomRadius" } else { "radius" }).first().copied().unwrap_or(1.0);
                let top = if n.kind == "Cone" { 0.0 } else { bottom };
                revolve(&mut w.s, &place, &[(0.0, h), (top, h), (bottom, -h), (0.0, -h)], color);
            }
            // VRML 1.0 sets coordinates, colour and place as it goes.
            "Coordinate3" => state.0 = n.floats("point"),
            "Material" => {
                let c = n.floats("diffuseColor");
                if c.len() >= 3 {
                    state.1 = cad::rgb_f(c[0], c[1], c[2]);
                }
            }
            "Inline" | "ElevationGrid" | "Extrusion" | "Text" | "NurbsPatchSurface" => w.skipped += 1,
            _ => {
                // A grouping node: its own transform, then its children,
                // each seeing what the ones before it set.
                let own = Mat::translate(v3("translation", [0.0; 3]))
                    .mul(&rotation("rotation"))
                    .mul(&Mat::scale(v3("scale", v3("scaleFactor", [1.0; 3]))));
                let mut place = place.mul(&own);
                let mut inner = state.clone();
                for k in &n.kids {
                    // VRML 1.0's moves apply to what follows them.
                    match k.kind.as_str() {
                        "Translation" | "Rotation" | "Scale" => {
                            let kv3 =
                                |name: &str, or: [f32; 3]| k.floats(name).get(..3).map_or(or, |v| [v[0], v[1], v[2]]);
                            let turn = k
                                .floats("rotation")
                                .get(..4)
                                .map_or(Mat::ID, |r| Mat::axis_angle([r[0], r[1], r[2]], r[3]));
                            place = place
                                .mul(&Mat::translate(kv3("translation", [0.0; 3])))
                                .mul(&turn)
                                .mul(&Mat::scale(kv3("scaleFactor", [1.0; 3])));
                        }
                        _ => walk(k, place, &mut inner, w, depth + 1),
                    }
                }
            }
        }
    }
    let mut w = Walk { defs: HashMap::new(), s: Scene::new(Up::Y), visits: 0, shapes: 0, skipped: 0 };
    walk(&root, Mat::ID, &mut (Vec::new(), CLAY), &mut w, 0);
    let mut doc = doc;
    let first = text.lines().next().unwrap_or("").trim();
    if !xml && first.starts_with('#') {
        doc = doc.meta("header", first.trim_start_matches('#'));
    }
    if w.shapes > 0 {
        doc = doc.meta("shapes", w.shapes.to_string());
    }
    if w.skipped > 0 {
        doc = doc.note(format!(
            "{} of kinds this reader does not draw (inlined files, grids, extrusions, text)",
            util::counted(w.skipped, "node is", "nodes are")
        ));
    }
    done(doc, if xml { "X3D scene" } else { "VRML world" }, &w.s, "m")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::read;
    use crate::detect::detect_name;

    fn meta(doc: &Doc, k: &str) -> String {
        doc.meta.iter().find(|m| m.k == k).map(|m| m.v.clone()).unwrap_or_default()
    }

    /// The picture's pixels, and whether any is close to `rgb`.
    fn has_color(doc: &Doc, rgb: [u8; 3]) -> bool {
        let Body::Image { src, .. } = &doc.body else { panic!("{:?}", doc.body) };
        let png = util::unbase64(src.split_once(";base64,").unwrap().1).unwrap();
        let near = |p: &image::Rgb<u8>| (0..3).all(|i| p.0[i].abs_diff(rgb[i]) < 40);
        image::load_from_memory(&png).unwrap().to_rgb8().pixels().any(near)
    }

    /// A 3DS scene: one object, three vertices, one face in its
    /// material's colour — drawn; a chunk whose length lies is cut to
    /// the file, never read past.
    #[test]
    fn a_3ds_scene_draws_its_meshes_in_their_materials() {
        let chunk =
            |id: u16, body: &[u8]| [&id.to_le_bytes()[..], &(body.len() as u32 + 6).to_le_bytes(), body].concat();
        let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let vertices = [&3u16.to_le_bytes()[..], &floats(&[0., 0., 0., 1., 0., 0., 0., 1., 0.])].concat();
        let uses = chunk(0x4130, b"Red\0\x01\0\0\0");
        let faces = [&1u16.to_le_bytes()[..], &[0, 0, 1, 0, 2, 0, 0, 0], &uses].concat();
        let mesh = chunk(0x4100, &[chunk(0x4110, &vertices), chunk(0x4120, &faces)].concat());
        let object = chunk(0x4000, &[&b"Cube\0"[..], &mesh].concat());
        let material = chunk(0xafff, &[chunk(0xa000, b"Red\0"), chunk(0xa020, &chunk(0x0011, &[255, 0, 0]))].concat());
        let scene =
            chunk(0x4d4d, &[chunk(0x0002, &3u32.to_le_bytes()), chunk(0x3d3d, &[object, material].concat())].concat());
        assert_eq!(detect_name(&scene, "a.bin").format.id, "3ds");
        let p = crate::scratch::file("a.3ds", &scene);
        let doc = read(&p, Some("3ds")).unwrap();
        assert_eq!(doc.summary, "3D Studio model · 1 triangle");
        assert_eq!(
            (meta(&doc, "version"), meta(&doc, "objects"), meta(&doc, "materials")),
            ("3".into(), "1 (Cube)".into(), "1 (Red)".into())
        );
        assert!(has_color(&doc, [200, 0, 0]));
        for end in 0..scene.len() {
            let p = crate::scratch::file("cut.3ds", &scene[..end]);
            read(&p, Some("3ds")).unwrap();
        }
    }

    fn binary_stl(header: &[u8], facets: &[u16]) -> Vec<u8> {
        let mut b = header.to_vec();
        b.resize(80, 0);
        b.extend_from_slice(&(facets.len() as u32).to_le_bytes());
        for attr in facets {
            for v in [[0.0f32; 3], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
                b.extend(v.iter().flat_map(|f| f.to_le_bytes()));
            }
            b.extend_from_slice(&attr.to_le_bytes());
        }
        b
    }

    /// A binary STL is told by its size, even when it begins `solid`; a
    /// facet colour is read only under its convention's own mark; the
    /// file names no unit and the view says so.
    #[test]
    fn an_stl_is_binary_by_its_size_and_ascii_by_its_words() {
        let p = crate::scratch::file("a.stl", binary_stl(b"solid but binary", &[0]));
        let doc = read(&p, Some("stl")).unwrap();
        assert_eq!((doc.summary.as_str(), meta(&doc, "encoding").as_str()), ("STL model · 1 triangle", "binary"));
        assert!(meta(&doc, "dimensions").ends_with("(the file names no unit)") && meta(&doc, "colours").is_empty());
        assert!(!has_color(&doc, [0, 0, 220]));
        // VisCAM: bit 15 set on every facet, blue in the low bits.
        let p = crate::scratch::file("c.stl", binary_stl(b"", &[0x8000 | 31]));
        let doc = read(&p, Some("stl")).unwrap();
        assert!(meta(&doc, "colours").contains("VisCAM") && has_color(&doc, [0, 0, 220]));
        let ascii = "solid a\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid a\n";
        assert_eq!(detect_name(ascii.as_bytes(), "x.txt").format.id, "stl");
        let p = crate::scratch::file("b.stl", ascii);
        let doc = read(&p, Some("stl")).unwrap();
        assert_eq!((doc.summary.as_str(), meta(&doc, "encoding").as_str()), ("STL model · 1 triangle", "ASCII"));
        let whole = binary_stl(b"", &[0, 0]);
        for end in 0..whole.len() {
            let p = crate::scratch::file("cut.stl", &whole[..end]);
            read(&p, Some("stl")).unwrap();
        }
    }

    /// An OBJ's quad is two triangles, a negative index counts back, and
    /// a face wears the diffuse colour of its material when the library
    /// is beside the file — and says so when it is not.
    #[test]
    fn an_obj_draws_its_faces_in_their_materials() {
        let obj = "mtllib look.mtl\no box\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nusemtl green\nf 1/1 2/2 -2/3 \\\n -1/4\nl 1 3\n";
        let p = crate::scratch::file("a.obj", obj);
        let doc = read(&p, Some("obj")).unwrap();
        assert_eq!(doc.summary, "Wavefront model · 2 triangles · 1 line");
        assert!(doc.notes.iter().any(|n| n.contains("look.mtl is not beside")), "{:?}", doc.notes);
        std::fs::write(p.parent().unwrap().join("look.mtl"), "newmtl green\nKd 0 0.8 0\nNs 10\n").unwrap();
        let doc = read(&p, Some("obj")).unwrap();
        assert_eq!((meta(&doc, "materials"), meta(&doc, "objects")), ("1 (green)".into(), "1".into()));
        assert!(has_color(&doc, [0, 170, 0]) && doc.notes.is_empty(), "{:?}", doc.notes);
        // The library by itself is its swatches.
        let lib = "newmtl green\nKd 0 0.8 0\nNs 10\nnewmtl bare\n";
        assert_eq!(detect_name(lib.as_bytes(), "x.txt").format.id, "mtl");
        let p = crate::scratch::file("look.mtl", lib);
        let doc = read(&p, Some("mtl")).unwrap();
        assert_eq!(doc.summary, "Material library · 2 materials");
        let Body::Image { src, .. } = &doc.body else { panic!() };
        let svg = String::from_utf8(util::unbase64(src.split_once(";base64,").unwrap().1).unwrap()).unwrap();
        assert!(svg.contains("fill=\"#00cc00\"") && svg.contains(">green<") && svg.contains("no Kd"), "{svg}");
    }

    fn ply_sample(format: &str) -> Vec<u8> {
        let header = format!(
            "ply\nformat {format} 1.0\ncomment made by hand\nelement vertex 3\nproperty float x\nproperty float y\n\
             property float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nelement face 1\n\
             property list uchar int vertex_indices\nend_header\n"
        );
        let mut b = header.into_bytes();
        let points = [[0f32, 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        match format {
            "ascii" => b.extend(b"0 0 0 255 0 0\n1 0 0 255 0 0\n0 1 0 255 0 0\n3 0 1 2\n"),
            _ => {
                let big = format == "binary_big_endian";
                for p in points {
                    b.extend(p.iter().flat_map(|f| if big { f.to_be_bytes() } else { f.to_le_bytes() }));
                    b.extend([255, 0, 0]);
                }
                b.push(3);
                for i in 0..3i32 {
                    b.extend(if big { i.to_be_bytes() } else { i.to_le_bytes() });
                }
            }
        }
        b
    }

    /// A PLY reads the same as words and as bytes of either order, in
    /// its vertices' colours; without faces it is a point cloud.
    #[test]
    fn a_ply_is_read_in_every_encoding() {
        for format in ["ascii", "binary_little_endian", "binary_big_endian"] {
            let whole = ply_sample(format);
            assert_eq!(detect_name(&whole, "x.bin").format.id, "ply");
            let p = crate::scratch::file("a.ply", &whole);
            let doc = read(&p, Some("ply")).unwrap();
            assert_eq!(doc.summary, "PLY model · 1 triangle", "{format}");
            assert_eq!((meta(&doc, "colours"), meta(&doc, "comments")), ("per vertex".into(), "made by hand".into()));
            assert!(has_color(&doc, [200, 0, 0]), "{format}");
            for end in (0..whole.len()).step_by(3) {
                let p = crate::scratch::file("cut.ply", &whole[..end]);
                read(&p, Some("ply")).unwrap();
            }
        }
        let cloud = "ply\nformat ascii 1.0\nelement vertex 2\nproperty float x\nproperty float y\nproperty float z\nend_header\n0 0 0\n1 1 1\n";
        let p = crate::scratch::file("c.ply", cloud);
        assert_eq!(read(&p, Some("ply")).unwrap().summary, "PLY point cloud · 2 points");
    }

    /// An OFF mesh: counts on the keyword's line or the next, comments
    /// skipped, a face's own colour after its corners.
    #[test]
    fn an_off_mesh_draws_its_faces_in_their_colours() {
        let off = "OFF\n# a square\n4 1 4\n0 0 0\n1 0 0\n1 1 0\n0 1 0\n4 0 1 2 3 0 0 255\n";
        assert_eq!(detect_name(off.as_bytes(), "x.txt").format.id, "off");
        assert_eq!(detect_name(b"OFFICE hours\n", "x.txt").format.id, "txt");
        let p = crate::scratch::file("a.off", off);
        let doc = read(&p, Some("off")).unwrap();
        assert_eq!(doc.summary, "OFF mesh · 2 triangles");
        assert!(has_color(&doc, [0, 0, 200]));
        let coff = "COFF 3 1 0\n0 0 0 1.0 0.0 0.0 1.0\n1 0 0 1.0 0.0 0.0 1.0\n0 1 0 1.0 0.0 0.0 1.0\n3 0 1 2\n";
        let p = crate::scratch::file("b.off", coff);
        let doc = read(&p, Some("off")).unwrap();
        assert!(has_color(&doc, [200, 0, 0]));
        for end in 0..off.len() {
            let p = crate::scratch::file("cut.off", &off[..end]);
            read(&p, Some("off")).unwrap();
        }
    }

    /// One red triangle as glTF: positions and indices in one buffer, a
    /// node that moves its mesh, a material's base colour.
    fn gltf_sample(uri: &str) -> (String, Vec<u8>) {
        let mut bin: Vec<u8> =
            [[0f32, 0., 0.], [1., 0., 0.], [0., 1., 0.]].iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        bin.extend([0u8, 0, 1, 0, 2, 0]);
        let json = format!(
            r#"{{"asset":{{"version":"2.0","generator":"by hand"}},"scene":0,"scenes":[{{"nodes":[0]}}],
            "nodes":[{{"children":[1],"translation":[10,0,0]}},{{"mesh":0,"scale":[2,2,2]}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"material":0}}]}}],
            "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,0,0,1]}}}}],
            "buffers":[{{{uri}"byteLength":42}}],
            "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":6}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                         {{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}}]}}"#
        );
        (json, bin)
    }

    /// A glTF's mesh is drawn where its nodes put it, in its material's
    /// colour — from a binary file's own chunk, from a data URL, from a
    /// buffer beside the file; a missing buffer is said.
    #[test]
    fn a_gltf_draws_its_scene_from_its_buffers() {
        let (json, bin) = gltf_sample("");
        let mut glb = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
        for (kind, data) in [(b"JSON", json.as_bytes()), (b"BIN\0", &bin[..])] {
            glb.extend([&(data.len() as u32).to_le_bytes()[..], kind, data].concat());
        }
        assert_eq!(detect_name(&glb, "x.bin").format.id, "glb");
        let p = crate::scratch::file("a.glb", &glb);
        let doc = read(&p, Some("glb")).unwrap();
        assert_eq!(doc.summary, "glTF binary model · 1 triangle");
        assert_eq!(meta(&doc, "dimensions"), "2 × 2 × 0 m");
        assert!(meta(&doc, "holds").contains("2 nodes") && meta(&doc, "generator") == "by hand");
        assert!(has_color(&doc, [200, 0, 0]));
        for end in (0..glb.len()).step_by(7) {
            let p = crate::scratch::file("cut.glb", &glb[..end]);
            read(&p, Some("glb")).unwrap();
        }
        let (json, _) = gltf_sample("\"uri\":\"tri.bin\",");
        assert_eq!(detect_name(json.as_bytes(), "x.json").format.id, "gltf");
        assert_eq!(detect_name(b"{\"asset\": 1}", "x.gltf").format.id, "gltf");
        let p = crate::scratch::file("a.gltf", &json);
        let doc = read(&p, Some("gltf")).unwrap();
        assert!(doc.notes.iter().any(|n| n.contains("tri.bin is not beside")), "{:?}", doc.notes);
        std::fs::write(p.parent().unwrap().join("tri.bin"), &bin).unwrap();
        assert_eq!(read(&p, Some("gltf")).unwrap().summary, "glTF model · 1 triangle");
    }

    /// A picture of two halves, red and blue, as PNG.
    fn two_halves() -> Vec<u8> {
        let img = image::RgbImage::from_fn(8, 8, |x, _| image::Rgb(if x < 4 { [255, 0, 0] } else { [0, 0, 255] }));
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        png.into_inner()
    }

    /// A model wears its texture: each half of a square in its colour,
    /// and it is still the file's two triangles.
    #[test]
    fn a_texture_colours_what_wears_it() {
        let obj = "mtllib a.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
                   usemtl skin\nf 1/1 2/2 3/3 4/4\nusemtl gone\nf 1/1 2/2 3/3\nf 4 3 2\n";
        let p = crate::scratch::file("a.obj", obj);
        let dir = p.parent().unwrap();
        std::fs::write(dir.join("a.mtl"), "newmtl skin\nmap_Kd -s 1 1 1 skin.png\nnewmtl gone\nmap_Kd ../up.png\n")
            .unwrap();
        std::fs::write(dir.join("skin.png"), two_halves()).unwrap();
        let doc = read(&p, Some("obj")).unwrap();
        assert_eq!(doc.summary, "Wavefront model · 4 triangles");
        assert!(has_color(&doc, [200, 0, 0]) && has_color(&doc, [0, 0, 200]));
        assert!(doc.notes.iter().any(|n| n.starts_with("1 texture is not beside")), "{:?}", doc.notes);

        let skin = Skin::of(&two_halves()).unwrap();
        assert_eq!((skin.at([0.2, 0.5]), skin.at([0.8, 0.5]), skin.at([1.2, -3.5])), (0xff0000, 0xff, 0xff0000));
        assert!(Skin::of(b"no picture").is_none());

        let (json, _) = gltf_sample("");
        let mut bin: Vec<u8> =
            [[0f32, 0., 0.], [1., 0., 0.], [0., 1., 0.]].iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        bin.extend([0u8, 0, 1, 0, 2, 0, 0, 0]);
        bin.extend([0u8, 0, 255, 0, 0, 255]);
        bin.extend([0u8; 2]);
        let png = two_halves();
        bin.extend(&png);
        let json = json
            .replace("\"POSITION\":0", "\"POSITION\":0,\"TEXCOORD_0\":2")
            .replace("\"baseColorFactor\":[1,0,0,1]", "\"baseColorTexture\":{\"index\":0}")
            .replace("\"byteLength\":42", &format!("\"byteLength\":{}", bin.len()))
            .replace(
                "\"byteOffset\":36,\"byteLength\":6}",
                &format!(
                    "\"byteOffset\":36,\"byteLength\":6}},{{\"buffer\":0,\"byteOffset\":44,\"byteLength\":6}},\
                 {{\"buffer\":0,\"byteOffset\":52,\"byteLength\":{}}}",
                    png.len()
                ),
            )
            .replace(
                "\"type\":\"SCALAR\"}",
                "\"type\":\"SCALAR\"},{\"bufferView\":2,\"componentType\":5121,\"count\":3,\"type\":\"VEC2\"}",
            )
            .replace("\"scene\":0,", "\"scene\":0,\"textures\":[{\"source\":0}],\"images\":[{\"bufferView\":3}],");
        let mut glb = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
        for (kind, data) in [(b"JSON", json.as_bytes()), (b"BIN\0", &bin[..])] {
            glb.extend([&(data.len() as u32).to_le_bytes()[..], kind, data].concat());
        }
        let doc = read(&crate::scratch::file("skin.glb", &glb), Some("glb")).unwrap();
        assert_eq!(doc.summary, "glTF binary model · 1 triangle");
        assert!(has_color(&doc, [200, 0, 0]) && has_color(&doc, [0, 0, 200]), "{:?}", doc.notes);
    }

    /// A 3MF's build item places an object made of another, each with
    /// its transform; the unit is the model's; colours are its base
    /// materials'.
    #[test]
    fn a_3mf_places_its_objects_and_an_amf_colours_its_volumes() {
        let model = r##"<?xml version="1.0"?><model unit="inch" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
          <metadata name="Title">Bracket</metadata>
          <resources><basematerials id="1"><base name="blue" displaycolor="#0000FF"/></basematerials>
          <object id="2" type="model" pid="1" pindex="0"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/>
          <vertex x="0" y="1" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>
          <object id="3"><components><component objectid="2" transform="1 0 0 0 1 0 0 0 1 5 0 0"/><component objectid="2"/></components></object>
          </resources><build><item objectid="3" transform="2 0 0 0 2 0 0 0 2 0 0 0"/></build></model>"##;
        let zip = cad::zip_of(&[("[Content_Types].xml", b"<Types/>"), ("3D/3dmodel.model", model.as_bytes())]);
        assert_eq!(detect_name(&zip, "x.zip").format.id, "3mf");
        let p = crate::scratch::file("a.3mf", &zip);
        let doc = read(&p, Some("3mf")).unwrap();
        assert_eq!(doc.summary, "3MF model · 2 triangles");
        assert_eq!((meta(&doc, "dimensions"), meta(&doc, "Title")), ("12 × 2 × 0 inch".into(), "Bracket".into()));
        assert!(has_color(&doc, [0, 0, 200]));
        for end in (0..zip.len()).step_by(7) {
            let p = crate::scratch::file("cut.3mf", &zip[..end]);
            read(&p, Some("3mf")).unwrap();
        }
        let amf = r#"<?xml version="1.0"?><amf unit="millimeter"><metadata type="name">Part</metadata>
          <material id="1"><color><r>0</r><g>1</g><b>0</b></color></material>
          <object id="0"><mesh><vertices>
          <vertex><coordinates><x>0</x><y>0</y><z>0</z></coordinates></vertex>
          <vertex><coordinates><x>3</x><y>0</y><z>0</z></coordinates></vertex>
          <vertex><coordinates><x>0</x><y>3</y><z>0</z></coordinates></vertex></vertices>
          <volume materialid="1"><triangle><v1>0</v1><v2>1</v2><v3>2</v3></triangle></volume></mesh></object></amf>"#;
        assert_eq!(detect_name(amf.as_bytes(), "x.amf").format.id, "amf3d");
        assert!(detect_name(amf.as_bytes(), "x.amf").mismatch().is_none());
        let zipped = cad::zip_of(&[("part.amf", amf.as_bytes())]);
        assert_eq!(detect_name(&zipped, "x.zip").format.id, "amf3d");
        for bytes in [amf.as_bytes(), &zipped[..]] {
            let p = crate::scratch::file("a.amf", bytes);
            let doc = read(&p, Some("amf3d")).unwrap();
            assert_eq!((doc.summary.as_str(), meta(&doc, "name").as_str()), ("AMF model · 1 triangle", "Part"));
            assert!(meta(&doc, "dimensions").ends_with("millimeter") && has_color(&doc, [0, 200, 0]));
        }
        for end in (0..amf.len()).step_by(13) {
            let p = crate::scratch::file("cut.amf", &amf[..end]);
            read(&p, Some("amf3d")).unwrap();
        }
    }

    /// A COLLADA node places its geometry — moved, then turned — in the
    /// diffuse colour of the material bound to it, Z up as the file says.
    #[test]
    fn a_collada_scene_places_its_geometry() {
        let dae = r##"<?xml version="1.0"?><COLLADA version="1.4.1"><asset><unit name="inch" meter="0.0254"/><up_axis>Z_UP</up_axis></asset>
          <library_effects><effect id="fx"><profile_COMMON><technique><phong><diffuse><color>0 0 1 1</color></diffuse></phong></technique></profile_COMMON></effect></library_effects>
          <library_materials><material id="blue"><instance_effect url="#fx"/></material></library_materials>
          <library_geometries><geometry id="g"><mesh><source id="p"><float_array count="9">0 0 0 1 0 0 0 1 0</float_array></source>
          <vertices id="v"><input semantic="POSITION" source="#p"/></vertices>
          <triangles material="m" count="1"><input semantic="VERTEX" source="#v" offset="0"/><input semantic="NORMAL" source="#n" offset="1"/><p>0 0 1 0 2 0</p></triangles></mesh></geometry></library_geometries>
          <library_visual_scenes><visual_scene><node><translate>10 0 0</translate><rotate>0 0 1 90</rotate>
          <instance_geometry url="#g"><bind_material><technique_common><instance_material symbol="m" target="#blue"/></technique_common></bind_material></instance_geometry>
          </node></visual_scene></library_visual_scenes></COLLADA>"##;
        assert_eq!(detect_name(dae.as_bytes(), "x.xml").format.id, "dae");
        let p = crate::scratch::file("a.dae", dae);
        let doc = read(&p, Some("dae")).unwrap();
        assert_eq!(doc.summary, "COLLADA scene · 1 triangle");
        assert_eq!((meta(&doc, "up axis"), meta(&doc, "libraries")), ("Z".into(), "1 geometry, 1 material".into()));
        // Turned a quarter about Z at x = 10: from x 9 to 10, y 0 to 1.
        assert!(
            meta(&doc, "dimensions").starts_with("1 × 1 × 0 inch") && has_color(&doc, [0, 0, 200]),
            "{}",
            meta(&doc, "dimensions")
        );
        for end in (0..dae.len()).step_by(41) {
            let p = crate::scratch::file("cut.dae", &dae[..end]);
            read(&p, Some("dae")).unwrap();
        }
    }

    /// X3D and VRML say the same scene two ways: a box moved up, a
    /// shape named once and used again, an indexed face set.
    #[test]
    fn x3d_and_vrml_draw_the_same_scene() {
        let x3d = r#"<?xml version="1.0"?><X3D version="3.3"><Scene>
          <Transform translation="0 5 0"><Shape DEF="B"><Appearance><Material diffuseColor="1 0 0"/></Appearance><Box size="2 2 2"/></Shape></Transform>
          <Transform translation="10 0 0"><Shape USE="B"/></Transform>
          <Shape><IndexedFaceSet coordIndex="0 1 2 3 -1"><Coordinate point="0 0 0 1 0 0 1 0 1 0 0 1"/></IndexedFaceSet></Shape></Scene></X3D>"#;
        let vrml = "#VRML V2.0 utf8\nTransform { translation 0 5 0 children [ DEF B Shape { appearance Appearance { material Material { diffuseColor 1 0 0 } }\n\
          geometry Box { size 2 2 2 } } ] } # the first\nTransform { translation 10 0 0 children USE B }\n\
          Shape { geometry IndexedFaceSet { coord Coordinate { point [ 0 0 0, 1 0 0, 1 0 1, 0 0 1 ] } coordIndex [ 0, 1, 2, 3, -1 ] } }\n";
        assert_eq!(detect_name(x3d.as_bytes(), "x.xml").format.id, "x3d");
        assert_eq!(detect_name(vrml.as_bytes(), "x.txt").format.id, "vrml");
        for (name, id, text, label) in [("a.x3d", "x3d", x3d, "X3D scene"), ("a.wrl", "vrml", vrml, "VRML world")] {
            let p = crate::scratch::file(name, text);
            let doc = read(&p, Some(id)).unwrap();
            assert_eq!(doc.summary, format!("{label} · 26 triangles"));
            assert_eq!((meta(&doc, "dimensions"), meta(&doc, "shapes")), ("12 × 7 × 2 m".into(), "3".into()));
            assert!(has_color(&doc, [200, 0, 0]));
            for end in (0..text.len()).step_by(23) {
                let p = crate::scratch::file(name, &text[..end]);
                read(&p, Some(id)).unwrap();
            }
        }
        // VRML 1.0 sets its coordinates before the faces that use them.
        let v1 = "#VRML V1.0 ascii\nSeparator { Material { diffuseColor 0 1 0 } Translation { translation 5 0 0 }\n\
          Coordinate3 { point [ 0 0 0, 1 0 0, 0 1 0 ] } IndexedFaceSet { coordIndex [ 0, 1, 2, -1 ] } }\n";
        let p = crate::scratch::file("old.wrl", v1);
        let doc = read(&p, Some("vrml")).unwrap();
        assert!(doc.summary.ends_with("1 triangle") && has_color(&doc, [0, 200, 0]), "{}", doc.summary);
    }
}
