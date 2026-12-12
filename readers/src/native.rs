//! CAD applications' own files: the preview picture a Blender, FreeCAD,
//! SketchUp or SolidWorks file carries, with what its header says; an
//! FBX scene's meshes drawn.

use crate::cad::{self, i32le, u32le, u64le};
use crate::render3d::{self, Scene, Up};
use crate::schema::{Body, Doc};
use crate::util;
use std::collections::BTreeMap;

/// The formats this module reads.
pub const IDS: &[&str] = &["blend", "fbx", "skp", "fcstd", "sldprt"];

/// Read one of [`IDS`].
pub fn read_as(id: &str, doc: Doc, bytes: &[u8], _path: &std::path::Path) -> Doc {
    match id {
        "blend" => blend(doc, bytes),
        "fbx" => fbx(doc, bytes),
        "skp" => skp(doc, bytes),
        "fcstd" => fcstd(doc, bytes),
        _ => solidworks(doc, bytes),
    }
}

/// The document showing the preview `picture` its file carries — or,
/// with none, saying that nothing of the model can be shown.
fn preview(doc: Doc, picture: Option<(Body, String)>, app: &str) -> Doc {
    match picture {
        Some((body, size)) => doc
            .meta("preview", size)
            .note(format!("this is the preview picture {app} saved in the file; the model's own geometry is not read"))
            .body(body),
        None => doc.body(Body::unsupported(format!(
            "the file carries no preview picture, and {app}'s own geometry is not read: only what its header says is shown"
        ))),
    }
}

// ---- Blender ----

/// What a Blender data block's two-letter code holds.
fn blend_kind(code: &[u8]) -> Option<&'static str> {
    Some(match code {
        b"OB" => "objects",
        b"ME" => "meshes",
        b"MA" => "materials",
        b"SC" => "scenes",
        b"CA" => "cameras",
        b"LA" => "lights",
        b"IM" => "images",
        b"TE" => "textures",
        b"WO" => "worlds",
        b"CU" | b"CV" => "curves",
        b"AR" => "armatures",
        b"AC" => "actions",
        b"GR" => "collections",
        b"NT" => "node trees",
        b"TX" => "texts",
        b"MB" => "metaballs",
        b"LT" => "lattices",
        b"GD" => "grease pencils",
        b"VF" => "fonts",
        b"SO" => "sounds",
        b"LI" => "linked libraries",
        _ => return None,
    })
}

/// A `.blend` file: its header, then blocks of a code, a size and
/// data. The thumbnail block is the picture; the data blocks are
/// counted by kind and the objects named.
fn blend(doc: Doc, b: &[u8]) -> Doc {
    if !b.starts_with(b"BLENDER") {
        return doc.body(Body::unsupported("not a Blender file: its header is missing"));
    }
    // `BLENDER-v293`: pointer size, byte order, version. Blender 5
    // writes a longer header and larger block headers.
    let (pointer, little, version, mut at, wide) = match b.get(7) {
        Some(b'_' | b'-') => {
            let digits = String::from_utf8_lossy(b.get(9..12).unwrap_or_default()).to_string();
            (if b[7] == b'_' { 4 } else { 8 }, b.get(8) == Some(&b'v'), digits, 12, false)
        }
        _ => {
            let digits = String::from_utf8_lossy(b.get(13..17).unwrap_or_default()).to_string();
            (8, true, digits, 17, true)
        }
    };
    let version = match version.trim_start_matches('0') {
        v if v.len() >= 3 && v.is_char_boundary(v.len() - 2) => format!("{}.{}", &v[..v.len() - 2], &v[v.len() - 2..]),
        v => v.to_string(),
    };
    let int = |at: usize| if little { i32le(b, at) } else { cad::i32be(b, at) };
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut objects, mut picture, mut blocks, mut whole) = (Vec::<String>::new(), None, 0usize, false);
    while let Some(code) = b.get(at..at + 4) {
        // Blender 5: code, struct, address, then 64-bit size and count.
        let (size, head) = if wide {
            (u64le(b, at + 16).map(|n| n.min(usize::MAX as u64) as usize), 32)
        } else {
            (int(at + 4).map(|n| n.max(0) as usize), 16 + pointer)
        };
        let Some(size) = size else { break };
        let data = b.get(at + head..(at + head).saturating_add(size).min(b.len())).unwrap_or_default();
        blocks += 1;
        if code == b"ENDB" {
            whole = true;
            break;
        }
        if code == b"TEST" {
            // Width, height, then pixels from the bottom row up.
            let (w, h) = (int(at + head).unwrap_or(0).max(0) as usize, int(at + head + 4).unwrap_or(0).max(0) as usize);
            if (1..=2048).contains(&w) && (1..=2048).contains(&h) && data.len() >= 8 + w * h * 4 {
                let rows: Vec<u8> = data[8..8 + w * h * 4].chunks_exact(w * 4).rev().flatten().copied().collect();
                picture = cad::pixels(w as u32, h as u32, rows).map(|body| (body, format!("{w} × {h} pixels")));
            }
        } else if let Some(kind) = code.get(..2).filter(|_| code[2..] == [0, 0]).and_then(blend_kind) {
            *counts.entry(kind).or_insert(0) += 1;
            // A block's name follows its links, and begins with its code.
            let name = [4 * pointer, 5 * pointer, 5 * pointer + 8]
                .iter()
                .filter_map(|off| data.get(*off..))
                .find(|d| d.starts_with(&code[..2]) && d.get(2).is_some_and(|c| c.is_ascii_graphic()))
                .map(|d| cad::cstr(&d[2..d.len().min(66)]));
            if let Some(name) = name.filter(|_| code.starts_with(b"OB") && objects.len() < 40) {
                objects.push(name);
            }
        }
        at = (at + head).saturating_add(size);
    }
    let held: Vec<String> = counts.iter().map(|(k, n)| format!("{n} {k}")).collect();
    let mut doc = doc
        .summary(format!(
            "Blender {version} scene · {}",
            util::counted(counts.get("objects").copied().unwrap_or(0), "object", "objects")
        ))
        .meta("saved by", format!("Blender {version}"))
        .meta(
            "pointers",
            format!("{}-bit, {} byte order", pointer * 8, if little { "little-endian" } else { "big-endian" }),
        )
        .meta("blocks", blocks.to_string());
    if !held.is_empty() {
        doc = doc.meta("holds", held.join(", "));
    }
    if !objects.is_empty() {
        doc = doc.meta("objects", objects.join(", "));
    }
    if !whole {
        doc = doc.note("the file ends before its last block: what was read is counted");
    }
    preview(doc, picture, "Blender")
}

// ---- FBX ----

/// One property of an FBX node, as far as this reader uses it.
enum Prop {
    Text(String),
    Numbers(Vec<f64>),
    Other,
}

/// The properties of the node whose property list starts at `at`:
/// `count` of them. Arrays are inflated under a cap.
fn fbx_props(b: &[u8], mut at: usize, count: usize, arrays: bool) -> Vec<Prop> {
    let mut out = Vec::new();
    for _ in 0..count.min(64) {
        let Some(&kind) = b.get(at) else { break };
        at += 1;
        let fixed = match kind {
            b'Y' => 2,
            b'C' => 1,
            b'I' | b'F' => 4,
            b'D' | b'L' => 8,
            _ => 0,
        };
        match kind {
            b'Y' | b'C' | b'I' | b'F' | b'D' | b'L' => {
                let v = match kind {
                    b'I' => i32le(b, at).map(f64::from),
                    b'D' => cad::f64le(b, at),
                    b'F' => cad::f32le(b, at).map(f64::from),
                    b'L' => cad::i64le(b, at).map(|v| v as f64),
                    _ => None,
                };
                out.push(v.map_or(Prop::Other, |v| Prop::Numbers(vec![v])));
                at += fixed;
            }
            b'S' | b'R' => {
                let len = u32le(b, at).unwrap_or(0) as usize;
                let data = b.get(at + 4..(at + 4).saturating_add(len)).unwrap_or_default();
                // A name and its class are one string, split by 0, 1.
                let name = data.split(|c| *c == 0).next().unwrap_or_default();
                out.push(if kind == b'S' {
                    Prop::Text(String::from_utf8_lossy(name).into_owned())
                } else {
                    Prop::Other
                });
                at = (at + 4).saturating_add(len);
            }
            b'f' | b'd' | b'l' | b'i' | b'b' => {
                let (Some(n), Some(encoding), Some(packed)) = (u32le(b, at), u32le(b, at + 4), u32le(b, at + 8)) else {
                    break;
                };
                let data = b.get(at + 12..(at + 12).saturating_add(packed as usize)).unwrap_or_default();
                let width = match kind {
                    b'f' | b'i' => 4,
                    b'b' => 1,
                    _ => 8,
                };
                let want = (n as usize).saturating_mul(width);
                let numbers = (arrays && matches!(kind, b'd' | b'f' | b'i') && want <= 256 << 20).then(|| {
                    let raw = if encoding == 1 {
                        util::expand(
                            std::io::Read::take(flate2::read::ZlibDecoder::new(data), want as u64),
                            "an FBX array",
                        )
                        .unwrap_or_default()
                    } else {
                        data.to_vec()
                    };
                    raw.chunks_exact(width)
                        .map(|c| match kind {
                            b'd' => f64::from_le_bytes(c.try_into().unwrap_or_default()),
                            b'f' => f64::from(f32::from_le_bytes(c.try_into().unwrap_or_default())),
                            _ => f64::from(i32::from_le_bytes(c.try_into().unwrap_or_default())),
                        })
                        .collect()
                });
                out.push(numbers.map_or(Prop::Other, Prop::Numbers));
                at = (at + 12).saturating_add(packed as usize);
            }
            _ => break,
        }
    }
    out
}

/// A binary FBX file: nested nodes of a name, properties and children.
/// The scene's objects are counted and its models named; each mesh's
/// polygons are drawn.
fn fbx(doc: Doc, b: &[u8]) -> Doc {
    if !b.starts_with(b"Kaydara FBX Binary") {
        // The text form is the same tree, written out.
        let (text, _) = util::decode(&b[..b.len().min(4096)]);
        let version =
            text.lines().find_map(|l| l.trim().strip_prefix("FBXVersion:")).map(str::trim).unwrap_or("").to_string();
        let doc = doc.summary("FBX scene, written as text").meta("FBX version", version);
        return doc.body(Body::unsupported("an FBX scene written as text: only its binary form is drawn"));
    }
    let version = u32le(b, 23).unwrap_or(0);
    let wide = version >= 7500;
    // A node's header: where it ends, how many properties, their bytes.
    let header = |at: usize| -> Option<(usize, usize, usize, usize)> {
        if wide {
            Some((u64le(b, at)? as usize, u64le(b, at + 8)? as usize, u64le(b, at + 16)? as usize, at + 24))
        } else {
            Some((u32le(b, at)? as usize, u32le(b, at + 4)? as usize, u32le(b, at + 8)? as usize, at + 12))
        }
    };
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let (mut models, mut creator, mut up) = (Vec::<String>::new(), String::new(), None::<f64>);
    let mut scale = None::<f64>;
    let mut scene = Scene::new(Up::Y);
    let (mut meshes, mut pending): (usize, Option<Vec<f64>>) = (0, None);
    // The nodes still open: each one's name and where it ends.
    let mut open: Vec<(String, usize)> = Vec::new();
    let (mut at, mut seen) = (27usize, 0usize);
    while let Some((end, count, props_len, name_at)) = header(at) {
        seen += 1;
        if seen > 4_000_000 {
            break;
        }
        while open.last().is_some_and(|o| at >= o.1) {
            open.pop();
        }
        if end == 0 {
            // An empty record closes a list of children.
            // (At the top it closes the file: a footer follows.)
            if open.is_empty() {
                break;
            }
            at = name_at + 1;
            continue;
        }
        let name_len = usize::from(b.get(name_at).copied().unwrap_or(0));
        let name = String::from_utf8_lossy(b.get(name_at + 1..name_at + 1 + name_len).unwrap_or_default()).into_owned();
        let props_at = name_at + 1 + name_len;
        if end <= at || end > b.len() || open.len() > 32 {
            break;
        }
        let parent = open.last().map_or("", |o| o.0.as_str());
        let wanted = matches!(name.as_str(), "Vertices" | "PolygonVertexIndex") && parent == "Geometry";
        let props = fbx_props(b, props_at, count, wanted);
        let text = |i: usize| match props.get(i) {
            Some(Prop::Text(t)) => t.as_str(),
            _ => "",
        };
        match (parent, name.as_str()) {
            ("Objects", _) => {
                *counts.entry(name.clone()).or_insert(0) += 1;
                if name == "Model" && models.len() < 40 {
                    let kind = if text(2).is_empty() { String::new() } else { format!(" ({})", text(2)) };
                    models.push(format!("{}{kind}", text(1)));
                }
            }
            ("FBXHeaderExtension", "Creator") => creator = text(0).to_string(),
            ("Properties70", "P") if text(0) == "UnitScaleFactor" => {
                scale =
                    props.iter().rev().find_map(|p| if let Prop::Numbers(n) = p { n.first().copied() } else { None });
            }
            ("Properties70", "P") if text(0) == "UpAxis" => {
                up = props.iter().rev().find_map(|p| if let Prop::Numbers(n) = p { n.first().copied() } else { None });
            }
            ("Geometry", "Vertices") => {
                pending = props.into_iter().find_map(|p| if let Prop::Numbers(n) = p { Some(n) } else { None })
            }
            ("Geometry", "PolygonVertexIndex") => {
                let index = props
                    .into_iter()
                    .find_map(|p| if let Prop::Numbers(n) = p { Some(n) } else { None })
                    .unwrap_or_default();
                if let Some(points) = pending.take() {
                    let base = scene.verts.len() as u32;
                    for p in points.as_chunks::<3>().0 {
                        scene.vert([p[0] as f32, p[1] as f32, p[2] as f32]);
                    }
                    let n = (scene.verts.len() as u32 - base) as i64;
                    let color = if meshes == 0 { render3d::CLAY } else { cad::tint(meshes) };
                    let mut corners: Vec<u32> = Vec::new();
                    for raw in index {
                        // A negative index ends its polygon: it is the
                        // corner's, complemented.
                        let (i, last) = if raw < 0.0 { (!(raw as i64), true) } else { (raw as i64, false) };
                        if (0..n).contains(&i) {
                            corners.push(base + i as u32);
                        }
                        if last {
                            scene.face(&corners, color);
                            corners.clear();
                        }
                    }
                    meshes += 1;
                }
            }
            _ => {}
        }
        // Children follow the properties; without any, the next node.
        let children = props_at.saturating_add(props_len);
        if children < end {
            open.push((name, end));
            at = children;
        } else {
            at = end;
        }
    }
    let held: Vec<String> = counts.iter().map(|(k, n)| format!("{n} {k}")).collect();
    let mut doc = doc
        .summary(format!(
            "FBX scene · {} · {}",
            util::counted(models.len(), "model", "models"),
            util::counted(meshes, "mesh", "meshes")
        ))
        .meta("FBX version", format!("{}.{}", version / 1000, version % 1000 / 100));
    if !creator.is_empty() {
        doc = doc.meta("written by", creator);
    }
    if !held.is_empty() {
        doc = doc.meta("holds", held.join(", "));
    }
    if !models.is_empty() {
        doc = doc.meta("models", models.join(", "));
    }
    if up == Some(2.0) {
        scene.up = Up::Z;
    }
    if meshes > 1 || models.len() > 1 {
        doc = doc.note(
            "each mesh is drawn where its own points put it, in a colour of its own: the scene's placing of its models and its materials are not applied",
        );
    }
    // The scale factor counts centimetres to a unit.
    let unit = match scale {
        Some(s) if (s - 1.0).abs() < 1e-9 => "cm",
        Some(s) if (s - 100.0).abs() < 1e-6 => "m",
        Some(s) if (s - 0.1).abs() < 1e-9 => "mm",
        Some(s) if (s - 2.54).abs() < 1e-9 => "in",
        _ => "",
    };
    render3d::show(doc, &scene, unit)
}

// ---- SketchUp ----

/// A SketchUp model: its version from the header, and the thumbnail
/// the application keeps inside.
fn skp(doc: Doc, b: &[u8]) -> Doc {
    // UTF-16 strings, each after a length: `SketchUp Model`, `{21.0.1}`.
    let wide = |from: usize, len: usize| -> String {
        let units: Vec<u16> = b
            .get(from..from.saturating_add(len * 2))
            .unwrap_or_default()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    };
    let head = wide(4, 60);
    let version =
        head.split_once('{').and_then(|(_, v)| v.split_once('}')).map(|(v, _)| v.to_string()).unwrap_or_default();
    let doc = doc
        .summary(if version.is_empty() {
            "SketchUp model".to_string()
        } else {
            format!("SketchUp model · saved by version {version}")
        })
        .meta(
            "saved by",
            if version.is_empty() {
                "a version the header does not name".to_string()
            } else {
                format!("SketchUp {version}")
            },
        );
    preview(doc, cad::find_png(b, 0).and_then(cad::embedded), "SketchUp")
}

// ---- FreeCAD ----

/// A FreeCAD document: a ZIP of `Document.xml`, its shapes and a
/// thumbnail. The thumbnail is shown; the document's objects are named.
fn fcstd(doc: Doc, b: &[u8]) -> Doc {
    let members = cad::zip_members(b).unwrap_or_default();
    let xml = cad::zip_read(b, "Document.xml").map(|x| util::decode(&x).0).unwrap_or_default();
    let (mut objects, mut kinds): (Vec<String>, BTreeMap<String, usize>) = Default::default();
    let mut facts: Vec<(String, String)> = Vec::new();
    let (mut property, mut in_objects) = (String::new(), false);
    for token in cad::xml(&xml) {
        match token {
            cad::Xml::Open { name, attrs, .. } => match name {
                "Document" => {
                    for (key, label) in [("ProgramVersion", "saved by"), ("SchemaVersion", "schema")] {
                        if let Some(v) = cad::attr(attrs, key) {
                            facts.push((
                                label.to_string(),
                                if key == "ProgramVersion" { format!("FreeCAD {v}") } else { v.to_string() },
                            ));
                        }
                    }
                }
                "Objects" => in_objects = true,
                // The first `Objects` list declares each object's type.
                "Object" if in_objects => {
                    if let (Some(kind), Some(name)) = (cad::attr(attrs, "type"), cad::attr(attrs, "name")) {
                        *kinds.entry(kind.to_string()).or_insert(0) += 1;
                        if objects.len() < 40 {
                            objects.push(format!("{name} ({kind})"));
                        }
                    }
                }
                "Property" => property = cad::attr(attrs, "name").unwrap_or_default().to_string(),
                "String"
                    if matches!(
                        property.as_str(),
                        "Label" | "CreatedBy" | "CreationDate" | "LastModifiedDate" | "Company" | "License"
                    ) && facts.len() < 12 =>
                {
                    if let Some(v) = cad::attr(attrs, "value").filter(|v| !v.is_empty()) {
                        let key = property.to_ascii_lowercase();
                        if !facts.iter().any(|f| f.0 == key) {
                            facts.push((key, v.to_string()));
                        }
                    }
                }
                _ => {}
            },
            cad::Xml::Close("Objects") => {
                if in_objects && !objects.is_empty() {
                    break;
                }
                in_objects = false;
            }
            _ => {}
        }
    }
    let total: usize = kinds.values().sum();
    let mut doc = doc.summary(format!("FreeCAD document · {}", util::counted(total, "object", "objects")));
    for (k, v) in facts {
        doc = doc.meta(k, v);
    }
    if !objects.is_empty() {
        doc = doc.meta("objects", objects.join(", "));
    }
    let shapes = members.iter().filter(|m| m.name.ends_with(".brp") || m.name.ends_with(".brep")).count();
    doc = doc.meta("members", format!("{} ({shapes} shapes)", members.len()));
    let picture = cad::zip_read(b, "thumbnails/Thumbnail.png").and_then(|p| cad::embedded(&p));
    preview(doc, picture, "FreeCAD")
}

// ---- SolidWorks ----

/// A SolidWorks part, assembly or drawing: the preview picture kept in
/// its compound file, or (in the newer container) the first PNG inside.
fn solidworks(doc: Doc, b: &[u8]) -> Doc {
    let ole = crate::ole::Ole::open(b);
    let picture = match &ole {
        Some(ole) => ole.stream("PreviewPNG").and_then(|p| cad::embedded(&p)),
        None => cad::find_png(b, 0).and_then(cad::embedded),
    };
    let mut doc = doc.summary("SolidWorks document").meta(
        "container",
        if ole.is_some() { "compound file (SolidWorks 2014 and earlier)" } else { "SolidWorks' own (2015 and later)" },
    );
    if let Some(ole) = &ole {
        doc = doc.meta("streams", ole.streams().len().to_string());
    }
    preview(doc, picture, "SolidWorks")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::read;
    use crate::detect::detect_name;

    fn meta(doc: &Doc, k: &str) -> String {
        doc.meta.iter().find(|m| m.k == k).map(|m| m.v.clone()).unwrap_or_default()
    }

    /// A 2 × 1 PNG: red, then blue.
    fn dot() -> Vec<u8> {
        cad::png(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap()
    }

    /// A Blender file's blocks are counted by kind, its objects named,
    /// and its thumbnail — stored bottom row first — shown upright.
    #[test]
    fn a_blend_file_shows_its_thumbnail_and_counts_its_blocks() {
        let block = |code: &[u8; 4], data: &[u8]| {
            [&code[..], &(data.len() as i32).to_le_bytes(), &[0; 8], &0i32.to_le_bytes(), &1i32.to_le_bytes(), data]
                .concat()
        };
        let id = |name: &str| [&[0u8; 32][..], name.as_bytes(), &[0; 8]].concat();
        // 1 × 2: the bottom row (green) comes first, then the top (red).
        let thumb = [&1i32.to_le_bytes()[..], &2i32.to_le_bytes(), &[0, 255, 0, 255], &[255, 0, 0, 255]].concat();
        let file = [
            &b"BLENDER-v293"[..],
            &block(b"TEST", &thumb),
            &block(b"OB\0\0", &id("OBCube")),
            &block(b"OB\0\0", &id("OBLamp")),
            &block(b"ME\0\0", &id("MECube")),
            &block(b"DNA1", b"SDNA"),
            &block(b"ENDB", &[]),
        ]
        .concat();
        assert_eq!(detect_name(&file, "x.bin").format.id, "blend");
        let p = crate::scratch::file("a.blend", &file);
        let doc = read(&p, Some("blend")).unwrap();
        assert_eq!(doc.summary, "Blender 2.93 scene · 2 objects");
        assert_eq!(
            (meta(&doc, "holds"), meta(&doc, "objects"), meta(&doc, "preview")),
            ("1 meshes, 2 objects".into(), "Cube, Lamp".into(), "1 × 2 pixels".into())
        );
        let Body::Image { src, width: 1, height: 2, .. } = &doc.body else { panic!("{:?}", doc.body) };
        let png = util::unbase64(src.split_once(";base64,").unwrap().1).unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().to_rgba8().get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert!(doc.notes[0].contains("preview picture Blender saved") && doc.notes.len() == 1, "{:?}", doc.notes);
        for end in 0..file.len() {
            let p = crate::scratch::file("cut.blend", &file[..end]);
            read(&p, Some("blend")).unwrap();
        }
    }

    /// One FBX node: its end, properties and children, the old 32-bit way.
    fn node(at: usize, name: &str, props: &[Vec<u8>], kids: &[u8]) -> Vec<u8> {
        let plist: Vec<u8> = props.concat();
        let len = 13 + name.len() + plist.len() + kids.len();
        [
            &((at + len) as u32).to_le_bytes()[..],
            &(props.len() as u32).to_le_bytes(),
            &(plist.len() as u32).to_le_bytes(),
            &[name.len() as u8],
            name.as_bytes(),
            &plist,
            kids,
        ]
        .concat()
    }

    /// A plate of two triangles sharing its points, in a zlib-packed
    /// array: the mesh is drawn and the model named.
    #[test]
    fn an_fbx_scene_draws_its_meshes() {
        use std::io::Write as _;
        let text = |s: &str| [&b"S"[..], &(s.len() as u32).to_le_bytes(), s.as_bytes()].concat();
        let doubles = |v: &[f64]| {
            let raw: Vec<u8> = v.iter().flat_map(|n| n.to_le_bytes()).collect();
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(&raw).unwrap();
            let packed = z.finish().unwrap();
            [
                &b"d"[..],
                &(v.len() as u32).to_le_bytes(),
                &1u32.to_le_bytes(),
                &(packed.len() as u32).to_le_bytes(),
                &packed,
            ]
            .concat()
        };
        let ints = |v: &[i32]| {
            let raw: Vec<u8> = v.iter().flat_map(|n| n.to_le_bytes()).collect();
            [&b"i"[..], &(v.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &(raw.len() as u32).to_le_bytes(), &raw]
                .concat()
        };
        // A node names where it ends, so each is built at its place.
        let build = |base: usize| -> Vec<u8> {
            let header = |at: usize| {
                node(
                    at,
                    "FBXHeaderExtension",
                    &[],
                    &[node(at + 13 + 18, "Creator", &[text("by hand")], &[]), vec![0; 13]].concat(),
                )
            };
            let h = header(base);
            let objects = |at: usize| {
                let geometry = |at: usize| {
                    let inner = at + 13 + 8;
                    let v = node(
                        inner,
                        "Vertices",
                        &[doubles(&[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 2.0, 3.0, 0.0, 0.0, 3.0, 0.0])],
                        &[],
                    );
                    let i = node(inner + v.len(), "PolygonVertexIndex", &[ints(&[0, 1, -3, 0, 2, -4])], &[]);
                    node(at, "Geometry", &[], &[v, i, vec![0; 13]].concat())
                };
                let inner = at + 13 + 7;
                let g = geometry(inner);
                let model_props = [vec![b'L', 1, 0, 0, 0, 0, 0, 0, 0], text("Plate\0\u{1}Model"), text("Mesh")];
                let m = node(inner + g.len(), "Model", &model_props, &[]);
                node(at, "Objects", &[], &[g, m, vec![0; 13]].concat())
            };
            let o = objects(base + h.len());
            [h, o, vec![0; 13]].concat()
        };
        let mut file = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
        file.extend(7400u32.to_le_bytes());
        file.extend(build(27));
        assert_eq!(detect_name(&file, "x.bin").format.id, "fbx");
        let p = crate::scratch::file("a.fbx", &file);
        let doc = read(&p, Some("fbx")).unwrap();
        assert_eq!(doc.summary, "FBX scene · 1 model · 1 mesh");
        assert_eq!(
            (meta(&doc, "FBX version"), meta(&doc, "written by"), meta(&doc, "models")),
            ("7.4".into(), "by hand".into(), "Plate (Mesh)".into())
        );
        assert_eq!(
            (meta(&doc, "triangles"), meta(&doc, "dimensions"), meta(&doc, "holds")),
            ("2".into(), "2 × 3 × 0 (the file names no unit)".into(), "1 Geometry, 1 Model".into())
        );
        assert!(matches!(doc.body, Body::Image { .. }) && doc.notes.is_empty(), "{:?}", doc.notes);
        for end in 0..file.len() {
            let p = crate::scratch::file("cut.fbx", &file[..end]);
            read(&p, Some("fbx")).unwrap();
        }
    }

    /// SketchUp, FreeCAD: the picture inside is the view, and its
    /// absence is said.
    #[test]
    fn previews_are_shown_and_their_absence_said() {
        let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let skp = [
            &[0xff, 0xfe, 0xff, 0x0e][..],
            &wide("SketchUp Model"),
            &[0xff, 0xfe, 0xff, 0x0a],
            &wide("{21.0.339}"),
            &[1, 2, 3],
            &dot(),
            &[9; 40],
        ]
        .concat();
        assert_eq!(detect_name(&skp, "x.bin").format.id, "skp");
        let p = crate::scratch::file("a.skp", &skp);
        let doc = read(&p, Some("skp")).unwrap();
        assert_eq!(
            (doc.summary.as_str(), meta(&doc, "preview")),
            ("SketchUp model · saved by version 21.0.339", "2 × 1 PNG".into())
        );
        assert!(matches!(doc.body, Body::Image { width: 2, height: 1, .. }));
        let p = crate::scratch::file("b.skp", &skp[..60]);
        let doc = read(&p, Some("skp")).unwrap();
        assert!(
            matches!(&doc.body, Body::Unsupported { why, .. } if why.contains("no preview picture")),
            "{:?}",
            doc.body
        );

        let xml = br#"<?xml version='1.0' encoding='utf-8'?><Document SchemaVersion="4" ProgramVersion="0.21R33771" FileVersion="1">
          <Properties Count="2"><Property name="Label" type="App::PropertyString"><String value="Bracket"/></Property></Properties>
          <Objects Count="2"><Object type="Part::Box" name="Box"/><Object type="Part::Cylinder" name="Hole"/></Objects>
          <ObjectData Count="2"><Object name="Box"><Properties/></Object></ObjectData></Document>"#;
        let zip = cad::zip_of(&[("Document.xml", xml), ("thumbnails/Thumbnail.png", &dot()), ("Box.Shape.brp", b"x")]);
        assert_eq!(detect_name(&zip, "x.bin").format.id, "fcstd");
        let p = crate::scratch::file("a.FCStd", &zip);
        let doc = read(&p, Some("fcstd")).unwrap();
        assert_eq!(doc.summary, "FreeCAD document · 2 objects");
        assert_eq!(
            (meta(&doc, "objects"), meta(&doc, "saved by"), meta(&doc, "label")),
            ("Box (Part::Box), Hole (Part::Cylinder)".into(), "FreeCAD 0.21R33771".into(), "Bracket".into())
        );
        assert_eq!((meta(&doc, "members"), meta(&doc, "preview")), ("3 (1 shapes)".into(), "2 × 1 PNG".into()));
        for end in (0..zip.len()).step_by(7) {
            let p = crate::scratch::file("cut.FCStd", &zip[..end]);
            read(&p, Some("fcstd")).unwrap();
        }
        // A newer SolidWorks file is no compound file: the first PNG in it.
        let part = [&b"\0\0\0\0junk"[..], &dot(), &[7; 10]].concat();
        let p = crate::scratch::file("a.sldprt", &part);
        let doc = read(&p, Some("sldprt")).unwrap();
        assert!(matches!(doc.body, Body::Image { .. }) && meta(&doc, "container").contains("2015"), "{:?}", doc.body);
    }
}
