//! Voxels, point clouds and motion: a MagicaVoxel model drawn as its
//! exposed faces in its palette's colours, a PCD cloud's points, a BVH
//! capture's skeleton.

use crate::cad::{self, i32le, u32le};
use crate::render3d::{self, Scene, Up};
use crate::schema::{Body, Doc};
use crate::util;
use std::collections::HashMap;

/// The formats this module reads.
pub const IDS: &[&str] = &["vox", "pcdcloud", "bvh"];

/// Read one of [`IDS`].
pub fn read_as(id: &str, doc: Doc, bytes: &[u8], _path: &std::path::Path) -> Doc {
    match id {
        "vox" => vox(doc, bytes),
        "pcdcloud" => pcd(doc, bytes),
        _ => bvh(doc, bytes),
    }
}

// ---- MagicaVoxel ----

/// One model of a `.vox` file: its size and its voxels, `x y z colour`.
struct Model<'a> {
    size: [i32; 3],
    voxels: &'a [[u8; 4]],
}

/// A model's voxels as the faces that show: a face between two filled
/// cells is hidden and left out. `at` is where the model's corner is.
fn voxel_faces(s: &mut Scene, m: &Model, at: [f32; 3], palette: &dyn Fn(u8) -> u32) {
    let [sx, sy, sz] = m.size.map(|v| v.clamp(0, 256) as usize);
    let mut filled = vec![false; sx * sy * sz];
    let cell = |x: usize, y: usize, z: usize| (z * sy + y) * sx + x;
    for v in m.voxels {
        let (x, y, z) = (usize::from(v[0]), usize::from(v[1]), usize::from(v[2]));
        if x < sx && y < sy && z < sz {
            filled[cell(x, y, z)] = true;
        }
    }
    // Each side: the way out of the cell, and its four corners.
    const SIDES: [([i32; 3], [[f32; 3]; 4]); 6] = [
        ([1, 0, 0], [[1., 0., 0.], [1., 1., 0.], [1., 1., 1.], [1., 0., 1.]]),
        ([-1, 0, 0], [[0., 0., 0.], [0., 0., 1.], [0., 1., 1.], [0., 1., 0.]]),
        ([0, 1, 0], [[0., 1., 0.], [0., 1., 1.], [1., 1., 1.], [1., 1., 0.]]),
        ([0, -1, 0], [[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 1.]]),
        ([0, 0, 1], [[0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]]),
        ([0, 0, -1], [[0., 0., 0.], [0., 1., 0.], [1., 1., 0.], [1., 0., 0.]]),
    ];
    for v in m.voxels {
        let p = [i32::from(v[0]), i32::from(v[1]), i32::from(v[2])];
        if (0..3).any(|i| p[i] >= [sx, sy, sz][i] as i32) {
            continue;
        }
        for (out, corners) in SIDES {
            let n = [p[0] + out[0], p[1] + out[1], p[2] + out[2]];
            let inside = (0..3).all(|i| n[i] >= 0 && n[i] < [sx, sy, sz][i] as i32);
            if inside && filled[cell(n[0] as usize, n[1] as usize, n[2] as usize)] {
                continue;
            }
            let quad = corners
                .map(|c| s.vert([at[0] + p[0] as f32 + c[0], at[1] + p[1] as f32 + c[1], at[2] + p[2] as f32 + c[2]]));
            s.face(&quad, palette(v[3]));
        }
    }
}

/// A MagicaVoxel file: chunks of an id, a size and children. Its models
/// are placed by the scene graph's translations when it has one, and
/// coloured by its palette.
fn vox(doc: Doc, b: &[u8]) -> Doc {
    if !b.starts_with(b"VOX ") {
        return doc.body(Body::unsupported("not a MagicaVoxel file: its header is missing"));
    }
    let version = i32le(b, 4).unwrap_or(0);
    let mut models: Vec<Model> = Vec::new();
    let mut size = [0i32; 3];
    let mut palette: Option<&[u8]> = None;
    // The scene graph: a transform's child and move, a group's
    // children, a shape's models.
    let mut moves: HashMap<i32, (i32, [f32; 3])> = HashMap::new();
    let (mut groups, mut shapes): (HashMap<i32, Vec<i32>>, HashMap<i32, Vec<i32>>) = Default::default();
    let mut turned = false;
    // A dictionary: a count, then pairs of length-prefixed strings.
    let dict = |c: &[u8], at: &mut usize| -> Vec<(String, String)> {
        let n = i32le(c, *at).unwrap_or(0).clamp(0, 64);
        *at += 4;
        let text = |at: &mut usize| {
            let len = i32le(c, *at).unwrap_or(0).max(0) as usize;
            let s = c
                .get(*at + 4..(*at + 4).saturating_add(len))
                .map(|s| String::from_utf8_lossy(s).into_owned())
                .unwrap_or_default();
            *at = (*at + 4).saturating_add(len);
            s
        };
        (0..n).map(|_| (text(at), text(at))).collect()
    };
    let mut at = 20;
    while let (Some(id), Some(n), Some(kids)) = (b.get(at..at + 4), u32le(b, at + 4), u32le(b, at + 8)) {
        let c = b.get(at + 12..(at + 12).saturating_add(n as usize).min(b.len())).unwrap_or_default();
        match id {
            b"SIZE" => size = [0, 4, 8].map(|k| i32le(c, k).unwrap_or(0)),
            b"XYZI" => {
                let count = u32le(c, 0).unwrap_or(0) as usize;
                let all = c.get(4..).unwrap_or_default().as_chunks::<4>().0;
                models.push(Model { size, voxels: &all[..count.min(all.len())] });
            }
            b"RGBA" => palette = Some(c),
            b"nTRN" => {
                let mut p = 4;
                dict(c, &mut p);
                let child = i32le(c, p).unwrap_or(-1);
                p += 16;
                let frame = dict(c, &mut p);
                let t: Vec<f32> = frame
                    .iter()
                    .find(|f| f.0 == "_t")
                    .map_or(Vec::new(), |f| cad::numbers(&f.1).map(|v| v as f32).collect());
                turned |= frame.iter().any(|f| f.0 == "_r" && f.1.trim() != "4");
                moves.insert(i32le(c, 0).unwrap_or(-1), (child, [0, 1, 2].map(|i| t.get(i).copied().unwrap_or(0.0))));
            }
            b"nGRP" | b"nSHP" => {
                let mut p = 4;
                dict(c, &mut p);
                let count = i32le(c, p).unwrap_or(0).clamp(0, 100_000) as usize;
                p += 4;
                let mut ids = Vec::new();
                for _ in 0..count {
                    let Some(v) = i32le(c, p) else { break };
                    ids.push(v);
                    p += 4;
                    if id == b"nSHP" {
                        dict(c, &mut p);
                    }
                }
                if id == b"nGRP" { &mut groups } else { &mut shapes }.insert(i32le(c, 0).unwrap_or(-1), ids);
            }
            _ => {}
        }
        // The main chunk's children follow its (empty) content.
        at = (at + 12).saturating_add(n as usize).saturating_add(if id == b"MAIN" { 0 } else { kids as usize });
    }
    let colors = |i: u8| -> u32 {
        match palette.and_then(|p| p.get((usize::from(i).max(1) - 1) * 4..)) {
            Some([r, g, b, ..]) => cad::rgb(*r, *g, *b),
            // No palette in the file: a colour per index, so parts differ.
            _ => cad::ramp(f32::from(i) / 255.0),
        }
    };
    let mut s = Scene::new(Up::Z);
    let mut placed = 0usize;
    // From the root transform down: a model's centre lands on the sum
    // of the moves above it.
    let mut stack = vec![(0i32, [0f32; 3], 0usize)];
    while let Some((node, at, depth)) = stack.pop().filter(|_| !moves.is_empty()) {
        placed += 1;
        if depth > 64 || placed > 100_000 {
            continue;
        }
        if let Some((child, t)) = moves.get(&node) {
            stack.push((*child, [at[0] + t[0], at[1] + t[1], at[2] + t[2]], depth + 1));
        } else if let Some(kids) = groups.get(&node) {
            stack.extend(kids.iter().map(|k| (*k, at, depth + 1)));
        } else if let Some(ids) = shapes.get(&node) {
            for m in ids.iter().filter_map(|i| models.get(*i as usize)) {
                let corner = [0, 1, 2].map(|i| at[i] - (m.size[i] / 2) as f32);
                voxel_faces(&mut s, m, corner, &colors);
            }
        }
    }
    if s.is_empty() {
        // No scene graph: the first model, where it is.
        for m in models.iter().take(1) {
            voxel_faces(&mut s, m, [0.0; 3], &colors);
        }
    }
    let voxels: usize = models.iter().map(|m| m.voxels.len()).sum();
    let sizes: Vec<String> =
        models.iter().take(8).map(|m| format!("{} × {} × {}", m.size[0], m.size[1], m.size[2])).collect();
    let mut doc = doc
        .summary(format!(
            "MagicaVoxel model · {} · {}",
            util::counted(models.len(), "model", "models"),
            util::counted(voxels, "voxel", "voxels")
        ))
        .meta("version", version.to_string())
        .meta("models", format!("{} ({})", models.len(), sizes.join(", ")))
        .meta("voxels", voxels.to_string());
    if palette.is_none() {
        doc = doc.note("the file carries no palette: the colours drawn only tell its colour indexes apart");
    }
    if turned {
        doc = doc.note("some models are turned in the file's scene: they are drawn where they stand, not turned");
    }
    if moves.is_empty() && models.len() > 1 {
        doc = doc.note(format!("the first of {} models is drawn", models.len()));
    }
    render3d::show(doc, &s, "voxels")
}

// ---- PCD ----

/// LZF, as a compressed PCD packs its points: literal runs and
/// back-references, to at most `want` bytes.
fn lzf(src: &[u8], want: usize) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(want.min(1 << 24));
    let mut at = 0;
    while at < src.len() && out.len() < want {
        let ctrl = usize::from(src[at]);
        at += 1;
        if ctrl < 32 {
            let Some(run) = src.get(at..at + ctrl + 1) else { break };
            out.extend_from_slice(run);
            at += ctrl + 1;
        } else {
            let mut len = ctrl >> 5;
            if len == 7 {
                let Some(more) = src.get(at) else { break };
                len += usize::from(*more);
                at += 1;
            }
            let Some(low) = src.get(at) else { break };
            at += 1;
            let back = ((ctrl & 0x1f) << 8 | usize::from(*low)) + 1;
            if back > out.len() {
                break;
            }
            let from = out.len() - back;
            for i in 0..len + 2 {
                out.push(out[from + i]);
            }
        }
    }
    out.truncate(want);
    out
}

/// A Point Cloud Library file: a text header naming each point's
/// fields, then the points as text, as bytes or as packed columns.
fn pcd(doc: Doc, b: &[u8]) -> Doc {
    let mut fields: Vec<String> = Vec::new();
    let (mut sizes, mut kinds, mut counts): (Vec<usize>, Vec<char>, Vec<usize>) = Default::default();
    let (mut width, mut height, mut points, mut data, mut version) = (0u64, 1u64, None::<u64>, "", String::new());
    let mut at = 0;
    // The header ends with its DATA line; no header is this long.
    while at < b.len().min(8192) {
        let end = b[at..].iter().position(|c| *c == b'\n').map_or(b.len(), |i| at + i);
        let line = std::str::from_utf8(&b[at..end]).unwrap_or("").trim();
        at = end + 1;
        let (key, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let numbers = || rest.split_whitespace().filter_map(|v| v.parse::<usize>().ok()).collect::<Vec<_>>();
        match key {
            "VERSION" => version = rest.trim().to_string(),
            "FIELDS" | "COLUMNS" => fields = rest.split_whitespace().take(64).map(str::to_string).collect(),
            "SIZE" => sizes = numbers(),
            "TYPE" => kinds = rest.split_whitespace().filter_map(|v| v.chars().next()).collect(),
            "COUNT" => counts = numbers(),
            "WIDTH" => width = rest.trim().parse().unwrap_or(0),
            "HEIGHT" => height = rest.trim().parse().unwrap_or(1),
            "POINTS" => points = rest.trim().parse().ok(),
            "DATA" => {
                data = match rest.trim() {
                    "ascii" => "ascii",
                    "binary" => "binary",
                    "binary_compressed" => "binary_compressed",
                    _ => "",
                };
                break;
            }
            _ => {}
        }
    }
    let total = points.unwrap_or(width.saturating_mul(height));
    let n = fields.len();
    sizes.resize(n, 4);
    kinds.resize(n, 'F');
    counts.resize(n, 1);
    // Each field's place in a point's bytes, and among a line's words.
    let mut offsets = Vec::with_capacity(n);
    let (mut bytes, mut words) = (0usize, 0usize);
    for i in 0..n {
        offsets.push((bytes, words));
        bytes = bytes.saturating_add(sizes[i].saturating_mul(counts[i]));
        words = words.saturating_add(counts[i]);
    }
    let col = |name: &str| fields.iter().position(|f| f == name);
    let (x, y, z) = (col("x"), col("y"), col("z"));
    let color = col("rgb").or(col("rgba"));
    let mut s = Scene::new(Up::Z);
    let stride = Scene::stride(total, render3d::POINT_CAP);
    let mut raw: Vec<([f32; 3], Option<u32>)> = Vec::new();
    let body = b.get(at..).unwrap_or_default();
    // One number of a point stored as bytes: `row` is the point's bytes
    // (or, packed, the field's own column).
    let number = |cell: &[u8], kind: char| -> f64 {
        match (kind, cell.len()) {
            ('F', 4) => f64::from(f32::from_le_bytes([cell[0], cell[1], cell[2], cell[3]])),
            ('F', 8) => f64::from_le_bytes(cell.try_into().unwrap_or_default()),
            ('I', 1) => f64::from(cell[0] as i8),
            ('I', 2) => f64::from(i16::from_le_bytes([cell[0], cell[1]])),
            ('I', 4) => f64::from(i32::from_le_bytes([cell[0], cell[1], cell[2], cell[3]])),
            ('U', 1) => f64::from(cell[0]),
            ('U', 2) => f64::from(u16::from_le_bytes([cell[0], cell[1]])),
            ('U', 4) => f64::from(u32::from_le_bytes([cell[0], cell[1], cell[2], cell[3]])),
            _ => 0.0,
        }
    };
    // A packed colour: three bytes in a float's or an integer's bits.
    let packed = |cell: &[u8]| (cell.len() >= 3).then(|| cad::rgb(cell[2], cell[1], cell[0]));
    match data {
        "ascii" => {
            let (text, _) = util::decode(body);
            for (i, line) in text.lines().enumerate().filter(|(i, _)| (*i as u64).is_multiple_of(stride)) {
                if i as u64 >= total {
                    break;
                }
                let w: Vec<&str> = line.split_whitespace().collect();
                let get = |c: Option<usize>| c.and_then(|c| w.get(offsets[c].1)).and_then(|v| v.parse::<f64>().ok());
                let tint = color.and_then(|c| {
                    let v = w.get(offsets[c].1)?;
                    // Written as the float whose bits are the colour, or as the integer.
                    let bits = if kinds[c] == 'F' {
                        (v.parse::<f32>().ok()?).to_bits()
                    } else {
                        v.parse::<f64>().ok()? as u32
                    };
                    packed(&bits.to_le_bytes())
                });
                if let (Some(x), Some(y), Some(z)) = (get(x), get(y), get(z)) {
                    raw.push(([x as f32, y as f32, z as f32], tint));
                }
            }
        }
        "binary" | "binary_compressed" if bytes > 0 => {
            let unpacked;
            let (store, columns) = if data == "binary" {
                (body, false)
            } else {
                // Two sizes, then the points column by column, packed.
                let (packed_len, whole) = (u32le(body, 0).unwrap_or(0) as usize, u32le(body, 4).unwrap_or(0) as usize);
                let src = body.get(8..8usize.saturating_add(packed_len).min(body.len())).unwrap_or_default();
                unpacked = lzf(src, whole.min(1 << 30));
                (unpacked.as_slice(), true)
            };
            let have = (store.len() / bytes) as u64;
            let cell = |i: u64, c: usize| -> &[u8] {
                let start = if columns {
                    offsets[c].0 as u64 * total.min(have) + i * sizes[c] as u64 * counts[c] as u64
                } else {
                    i * bytes as u64 + offsets[c].0 as u64
                };
                usize::try_from(start).ok().and_then(|s| store.get(s..s.checked_add(sizes[c])?)).unwrap_or_default()
            };
            let mut i = 0;
            while i < total.min(have) {
                if let (Some(x), Some(y), Some(z)) = (x, y, z) {
                    let p = [x, y, z].map(|c| number(cell(i, c), kinds[c]) as f32);
                    raw.push((p, color.and_then(|c| packed(cell(i, c)))));
                }
                i += stride;
            }
        }
        _ => {}
    }
    // A sensor's missing returns are written as NaN.
    raw.retain(|p| p.0.iter().all(|v| v.is_finite()));
    let (lo, hi) = raw.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |a, p| (a.0.min(p.0[2]), a.1.max(p.0[2])));
    for (p, tint) in &raw {
        s.point(*p, tint.unwrap_or_else(|| cad::ramp((p[2] - lo) / (hi - lo).max(1e-30))));
    }
    s.point_total = total;
    let mut doc = doc
        .summary(format!("Point cloud · {}", util::counted(total as usize, "point", "points")))
        .meta("PCD version", version)
        .meta("fields", fields.join(" "))
        .meta("stored as", if data.is_empty() { "a way the header does not name" } else { data })
        .meta("layout", if height > 1 { format!("organised, {width} × {height}") } else { "unorganised".to_string() });
    if x.is_none() || y.is_none() || z.is_none() {
        doc = doc.note("the cloud has no x, y and z fields: there is nothing to place");
    } else if color.is_none() && !raw.is_empty() {
        doc = doc.note("the points carry no colour: they are coloured by height");
    }
    render3d::show(doc, &s, "")
}

// ---- BVH ----

/// A BVH motion capture: the skeleton's joints, each an offset from
/// its parent, drawn in its rest pose; the motion is counted.
fn bvh(doc: Doc, b: &[u8]) -> Doc {
    let (text, _) = util::decode(b);
    let mut words = text.split_whitespace();
    let mut s = Scene::new(Up::Y);
    // The joints open above this one: each one's vertex and position.
    let mut open: Vec<(u32, [f32; 3])> = Vec::new();
    let (mut joints, mut names, mut channels, mut ends) = (0usize, Vec::<String>::new(), 0usize, 0usize);
    let (mut pending, mut frames, mut frame_time) = (None::<String>, 0u64, 0f64);
    let mut knobs: Vec<([f32; 3], bool)> = Vec::new();
    while let Some(w) = words.next() {
        match w {
            "ROOT" | "JOINT" => {
                pending = words.next().map(str::to_string);
                joints += 1;
            }
            "End" => {
                words.next();
                pending = Some(String::new());
                ends += 1;
            }
            "OFFSET" => {
                let o = [0; 3].map(|_| words.next().and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0));
                let parent = open.last().copied();
                let at = parent.map_or(o, |p| [p.1[0] + o[0], p.1[1] + o[1], p.1[2] + o[2]]);
                let v = s.vert(at);
                if let Some((pv, _)) = parent {
                    s.line(pv, v, 0x37474f);
                }
                knobs.push((at, parent.is_none()));
                if let Some(name) = pending.take().filter(|n| !n.is_empty() && names.len() < 60) {
                    names.push(name);
                }
                if open.len() < 256 {
                    open.push((v, at));
                }
            }
            "}" => {
                open.pop();
            }
            "CHANNELS" => channels += words.next().and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(16),
            "Frames:" => frames = words.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "Time:" => {
                frame_time = words.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                break;
            }
            _ => {}
        }
        if s.verts.len() > 100_000 {
            break;
        }
    }
    // Each joint a small knob, sized to the skeleton; the root larger.
    let span = (0..3)
        .map(|i| knobs.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |a, k| (a.0.min(k.0[i]), a.1.max(k.0[i]))))
        .map(|(lo, hi)| hi - lo)
        .fold(0f32, f32::max);
    for (at, root) in &knobs {
        let r = span.max(1e-6) * if *root { 0.02 } else { 0.011 };
        let tips = [[r, 0., 0.], [-r, 0., 0.], [0., r, 0.], [0., -r, 0.], [0., 0., r], [0., 0., -r]]
            .map(|d: [f32; 3]| s.vert([at[0] + d[0], at[1] + d[1], at[2] + d[2]]));
        for (x, y, z) in [(0, 2, 4), (2, 1, 4), (1, 3, 4), (3, 0, 4), (2, 0, 5), (1, 2, 5), (3, 1, 5), (0, 3, 5)] {
            s.tri(tips[x], tips[y], tips[z], if *root { 0xd32f2f } else { 0x1565c0 });
        }
    }
    let mut doc = doc
        .summary(format!(
            "Motion capture · {} · {}",
            util::counted(joints, "joint", "joints"),
            util::counted(frames as usize, "frame", "frames")
        ))
        .meta("joints", format!("{joints} ({ends} end sites)"))
        .meta("joint names", names.join(", "))
        .meta("channels", channels.to_string())
        .meta("frames", frames.to_string());
    if frame_time > 0.0 && frame_time.is_finite() {
        doc = doc
            .meta("frame rate", format!("{} a second", render3d::length(1.0 / frame_time)))
            .meta("duration", format!("{} s", render3d::length(frames as f64 * frame_time)));
    }
    doc = doc.note("the skeleton is drawn in its rest pose, a knob at each joint and the root in red: the motion itself is not played");
    // The box is the skeleton's, not the knobs' drawn round its joints;
    // nor are they the file's triangles.
    let lo = [0, 1, 2].map(|i| knobs.iter().fold(f32::INFINITY, |a, k| a.min(k.0[i])));
    let hi = [0, 1, 2].map(|i| knobs.iter().fold(f32::NEG_INFINITY, |a, k| a.max(k.0[i])));
    let mut doc = render3d::show(doc, &s, "");
    doc.meta.retain(|m| !matches!(m.k.as_str(), "vertices" | "triangles" | "surface"));
    if let Some(m) = doc.meta.iter_mut().find(|m| m.k == "dimensions").filter(|_| !knobs.is_empty()) {
        m.v = render3d::dimensions(lo, hi, "");
    }
    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::read;
    use crate::detect::detect_name;

    fn chunk(id: &[u8], content: &[u8], kids: &[u8]) -> Vec<u8> {
        [id, &(content.len() as u32).to_le_bytes(), &(kids.len() as u32).to_le_bytes(), content, kids].concat()
    }

    /// Two voxels side by side show ten faces, not twelve: the two
    /// between them are hidden. Colours are the palette's.
    #[test]
    fn a_vox_model_is_its_exposed_faces_in_its_palette() {
        let size = [2i32, 1, 1].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let xyzi = [&2u32.to_le_bytes()[..], &[0, 0, 0, 1], &[1, 0, 0, 1]].concat();
        let mut rgba = vec![0u8; 1024];
        rgba[..4].copy_from_slice(&[255, 0, 0, 255]);
        let kids = [chunk(b"SIZE", &size, &[]), chunk(b"XYZI", &xyzi, &[]), chunk(b"RGBA", &rgba, &[])].concat();
        let file = [&b"VOX "[..], &150i32.to_le_bytes(), &chunk(b"MAIN", &[], &kids)].concat();
        assert_eq!(detect_name(&file, "x.bin").format.id, "vox");
        let p = crate::scratch::file("a.vox", &file);
        let doc = read(&p, Some("vox")).unwrap();
        assert_eq!(doc.summary, "MagicaVoxel model · 1 model · 2 voxels");
        let get = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.clone()).unwrap_or_default();
        assert_eq!(
            (get("triangles"), get("dimensions"), get("models")),
            ("20".into(), "2 × 1 × 1 voxels".into(), "1 (2 × 1 × 1)".into())
        );
        assert!(get("surface").starts_with("closed") && doc.notes.is_empty(), "{:?}", doc.notes);
        let Body::Image { src, .. } = &doc.body else { panic!() };
        let png = util::unbase64(src.split_once(";base64,").unwrap().1).unwrap();
        assert!(image::load_from_memory(&png).unwrap().to_rgb8().pixels().any(|p| p.0[0] > 150 && p.0[1] == 0));
        for end in (0..file.len().min(200)).step_by(3) {
            let p = crate::scratch::file("cut.vox", &file[..end]);
            read(&p, Some("vox")).unwrap();
        }
    }

    fn meta(doc: &Doc, k: &str) -> String {
        doc.meta.iter().find(|m| m.k == k).map(|m| m.v.clone()).unwrap_or_default()
    }

    /// The same three points three ways — text, bytes, packed columns —
    /// are the same cloud, in the colours packed into each point.
    #[test]
    fn a_pcd_cloud_reads_all_three_storages() {
        assert_eq!(lzf(&[2, b'a', b'b', b'c', 0x20, 2, 0, b'd'], 99), b"abcabcd");
        assert_eq!(lzf(&[0x40, 9], 99), b"", "a reference before the start is refused");
        let head = |data: &str| {
            format!(
                "# .PCD v0.7 - Point Cloud Data file format\nVERSION 0.7\nFIELDS x y z rgb\nSIZE 4 4 4 4\nTYPE F F F U\nCOUNT 1 1 1 1\nWIDTH 3\nHEIGHT 1\nVIEWPOINT 0 0 0 1 0 0 0\nPOINTS 3\nDATA {data}\n"
            )
        };
        let pts: [([f32; 3], u32); 3] =
            [([0.0, 0.0, 0.0], 0xff0000), ([1.0, 0.0, 0.0], 0x00ff00), ([0.0, 2.0, 3.0], 0x0000ff)];
        let ascii = format!(
            "{}{}",
            head("ascii"),
            pts.iter().map(|(p, c)| format!("{} {} {} {c}\n", p[0], p[1], p[2])).collect::<String>()
        );
        let rows: Vec<u8> = pts
            .iter()
            .flat_map(|(p, c)| [p[0].to_le_bytes(), p[1].to_le_bytes(), p[2].to_le_bytes(), c.to_le_bytes()].concat())
            .collect();
        let binary = [head("binary").as_bytes(), &rows].concat();
        // Column by column, as one literal run each.
        let columns: Vec<u8> = (0..4)
            .flat_map(|f| pts.iter().flat_map(move |(p, c)| if f < 3 { p[f].to_le_bytes() } else { c.to_le_bytes() }))
            .collect();
        let lz: Vec<u8> = columns.chunks(16).flat_map(|c| [&[c.len() as u8 - 1][..], c].concat()).collect();
        let packed = [
            head("binary_compressed").as_bytes(),
            &(lz.len() as u32).to_le_bytes(),
            &(columns.len() as u32).to_le_bytes(),
            &lz,
        ]
        .concat();
        for (name, file) in [("ascii", ascii.into_bytes()), ("binary", binary), ("binary_compressed", packed)] {
            assert_eq!(detect_name(&file, "x.bin").format.id, "pcdcloud", "{name}");
            let p = crate::scratch::file("a.pcd", &file);
            let doc = read(&p, Some("pcdcloud")).unwrap();
            assert_eq!(doc.summary, "Point cloud · 3 points", "{name}");
            assert_eq!(
                (meta(&doc, "stored as"), meta(&doc, "fields"), meta(&doc, "points")),
                (name.to_string(), "x y z rgb".into(), "3".into()),
                "{name}"
            );
            assert!(
                meta(&doc, "dimensions").starts_with("1 × 2 × 3") && doc.notes.is_empty(),
                "{name}: {} {:?}",
                meta(&doc, "dimensions"),
                doc.notes
            );
            for end in (0..file.len()).step_by(3) {
                let p = crate::scratch::file("cut.pcd", &file[..end]);
                read(&p, Some("pcdcloud")).unwrap();
            }
        }
    }

    /// A skeleton of a hip, a spine and its end: offsets add up.
    #[test]
    fn a_bvh_skeleton_stands_in_its_rest_pose() {
        let bvh = "HIERARCHY\nROOT Hips\n{\n OFFSET 0 10 0\n CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation\n JOINT Spine\n {\n  OFFSET 0 5 0\n  CHANNELS 3 Zrotation Xrotation Yrotation\n  End Site\n  {\n   OFFSET 2 5 0\n  }\n }\n}\nMOTION\nFrames: 2\nFrame Time: 0.04\n0 10 0 0 0 0 0 0 0\n0 10 0 0 0 0 0 0 0\n";
        assert_eq!(detect_name(bvh.as_bytes(), "x.txt").format.id, "bvh");
        let p = crate::scratch::file("a.bvh", bvh);
        let doc = read(&p, Some("bvh")).unwrap();
        assert_eq!(doc.summary, "Motion capture · 2 joints · 2 frames");
        assert_eq!(
            (meta(&doc, "joints"), meta(&doc, "joint names"), meta(&doc, "channels")),
            ("2 (1 end sites)".into(), "Hips, Spine".into(), "9".into())
        );
        assert_eq!((meta(&doc, "frame rate"), meta(&doc, "duration")), ("25 a second".into(), "0.08 s".into()));
        // From the hip at y 10 to the end site at y 20, 2 to the side.
        assert!(meta(&doc, "dimensions").starts_with("2 × 10 × 0"), "{}", meta(&doc, "dimensions"));
        for end in (0..bvh.len()).step_by(3) {
            let p = crate::scratch::file("cut.bvh", &bvh[..end]);
            read(&p, Some("bvh")).unwrap();
        }
    }
}
