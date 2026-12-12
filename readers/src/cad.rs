//! CAD drawings and 3D models: a DXF's 2D entities and an STL, OBJ, PLY
//! or 3DS mesh as an SVG the window draws; DWG is named by its header
//! (its geometry needs the vendor's libraries).

use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::collections::HashMap;
use std::path::Path;

/// One DXF group pair: its code and value.
type Pair = (i32, String);
/// One entity: its `(code, value)` pairs, in file order.
type Entity = Vec<Pair>;
/// A POLYLINE being collected: its points, whether it closes, its colour.
type Poly = (Vec<(f64, f64)>, bool, String);

/// The most shapes one drawing sends (a huge survey still opens).
const SHAPE_CAP: usize = 50_000;

/// The most triangles one mesh draws.
const MESH_CAP: usize = 3_000;

/// Read a drawing or model.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("dxf").unwrap());
    let bytes = crate::read_file(path)?;
    let doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    Ok(match id.as_str() {
        "dxf" => dxf(doc, &bytes),
        "dwg" => dwg(doc, &bytes),
        "stl" => stl(doc, &bytes),
        "obj" => obj(doc, &bytes),
        "ply" => ply(doc, &bytes),
        _ => three_ds(doc, &bytes),
    })
}

// ---- DXF ----

/// A 2D entity, in the drawing's own units (y up).
enum Shape {
    Line(f64, f64, f64, f64, String),
    Circle(f64, f64, f64, String),
    Arc(f64, f64, f64, f64, f64, String),
    Ellipse(f64, f64, f64, f64, f64, String),
    Poly(Vec<(f64, f64)>, bool, String),
    Solid(Vec<(f64, f64)>, String),
    Text(f64, f64, f64, f64, String),
    Point(f64, f64, String),
}

impl Shape {
    fn color(&self) -> &str {
        match self {
            Shape::Line(.., c)
            | Shape::Circle(.., c)
            | Shape::Arc(.., c)
            | Shape::Ellipse(.., c)
            | Shape::Poly(.., c)
            | Shape::Solid(.., c)
            | Shape::Text(.., c)
            | Shape::Point(.., c) => c,
        }
    }
}

struct Drawing {
    shapes: Vec<Shape>,
    skipped: usize,
    min: (f64, f64),
    max: (f64, f64),
    units: String,
    version: String,
}

impl Drawing {
    fn new() -> Self {
        Self {
            shapes: Vec::new(),
            skipped: 0,
            min: (f64::INFINITY, f64::INFINITY),
            max: (f64::NEG_INFINITY, f64::NEG_INFINITY),
            units: String::new(),
            version: String::new(),
        }
    }

    fn point(&mut self, x: f64, y: f64) {
        self.min = (self.min.0.min(x), self.min.1.min(y));
        self.max = (self.max.0.max(x), self.max.1.max(y));
    }

    fn push(&mut self, shape: Shape) {
        if self.shapes.len() >= SHAPE_CAP {
            self.skipped += 1;
            return;
        }
        match &shape {
            Shape::Line(x1, y1, x2, y2, _) => {
                self.point(*x1, *y1);
                self.point(*x2, *y2);
            }
            Shape::Circle(cx, cy, r, _) => {
                self.point(cx - r, cy - r);
                self.point(cx + r, cy + r);
            }
            Shape::Arc(cx, cy, r, ..) => {
                self.point(cx - r, cy - r);
                self.point(cx + r, cy + r);
            }
            Shape::Ellipse(cx, cy, rx, ry, _, _) => {
                let r = (*rx).max(*ry);
                self.point(cx - r, cy - r);
                self.point(cx + r, cy + r);
            }
            Shape::Poly(points, _, _) | Shape::Solid(points, _) => {
                for (x, y) in points {
                    self.point(*x, *y);
                }
            }
            Shape::Text(x, y, h, _, _) => {
                self.point(*x, *y);
                self.point(*x, *y - h);
            }
            Shape::Point(x, y, _) => self.point(*x, *y),
        }
        self.shapes.push(shape);
    }

    fn empty(&self) -> bool {
        self.shapes.is_empty()
    }
}

/// A DXF's entities as one drawing.
fn dxf(doc: Doc, bytes: &[u8]) -> Doc {
    let (text, _) = util::decode(bytes);
    let pairs = dxf_pairs(&text);
    let mut d = Drawing::new();
    // The header says the drawing's version and units.
    for (i, (code, value)) in pairs.iter().enumerate() {
        if *code == 9 {
            match value.as_str() {
                "$ACADVER" => d.version = pairs.get(i + 1).map(|p| p.1.clone()).unwrap_or_default(),
                "$INSUNITS" => {
                    d.units = pairs.get(i + 1).map(|p| unit_name(&p.1)).unwrap_or_default();
                }
                _ => {}
            }
        }
    }
    // The BLOCKS section (drawings often use blocks for everything) and
    // the ENTITIES section: every INSERT is expanded into its block.
    let (blocks, entities) = dxf_sections(&pairs);
    let mut flat = Vec::new();
    for e in &entities {
        flatten_inserts(e, Xf::identity(), &blocks, 0, &mut flat, &mut d.skipped);
    }
    let mut poly: Option<Poly> = None;
    for e in &flat {
        entity_of(&mut d, e, &mut poly);
    }
    if let Some((points, closed, color)) = poly.take()
        && points.len() >= 2
    {
        d.push(Shape::Poly(points, closed, color));
    }
    if d.version.is_empty() {
        d.version = "DXF".into();
    } else {
        d.version = format!("DXF {}", d.version.trim_start_matches("AC"));
    }
    if d.empty() {
        return doc
            .summary(format!("{} · no 2D entities", "DXF drawing"))
            .body(Body::unsupported("this DXF holds no 2D entities the window can draw (3D, blocks or only tables)"));
    }
    let (svg, width, height) = dxf_svg(&d);
    let summary =
        format!("{} · {} · {width} × {height}", d.version, util::counted(d.shapes.len(), "entity", "entities"));
    let mut doc = doc
        .summary(summary)
        .meta("entities", d.shapes.len().to_string())
        .meta("bounds", format!("{:.2} × {:.2}", d.max.0 - d.min.0, d.max.1 - d.min.1));
    if !d.units.is_empty() {
        doc = doc.meta("units", d.units.clone());
    }
    if d.skipped > 0 {
        doc = doc.note(format!(
            "{} {} not drawn (missing blocks, 3D entities, or beyond the window's limit)",
            util::counted(d.skipped, "entity", "entities"),
            if d.skipped == 1 { "is" } else { "are" }
        ));
    }
    doc.body(Body::Image { src: util::data_url("image/svg+xml", svg.as_bytes()), width, height, frames: 1 })
}

fn dxf_pairs(text: &str) -> Entity {
    let mut out = Vec::new();
    let mut lines = text.lines();
    while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
        if let Ok(code) = code.trim().parse::<i32>() {
            out.push((code, value.trim_end_matches('\r').trim().to_string()));
        }
    }
    out
}

/// A block of entities, and the point its coordinates are relative to.
struct Block {
    base: (f64, f64),
    entities: Vec<Entity>,
}

/// A drawing's BLOCKS and ENTITIES, each entity with its group pairs.
fn dxf_sections(pairs: &[Pair]) -> (HashMap<String, Block>, Vec<Entity>) {
    let mut blocks = HashMap::new();
    let mut entities = Vec::new();
    let mut section = String::new();
    let mut cur: Option<Entity> = None;
    let mut block: Option<Block> = None;
    let mut block_name = String::new();
    let mut at = 0usize;
    while at < pairs.len() {
        let (code, value) = &pairs[at];
        if *code == 0 && value == "SECTION" {
            section = pairs.get(at + 1).map(|p| p.1.clone()).unwrap_or_default();
            at += 2;
            continue;
        }
        if *code == 0 && value == "ENDSEC" {
            if let Some(e) = cur.take() {
                push_entity(&mut entities, &mut block, &section, e);
            }
            section.clear();
            at += 1;
            continue;
        }
        if *code == 0 && value == "BLOCK" {
            if let Some(e) = cur.take() {
                push_entity(&mut entities, &mut block, &section, e);
            }
            // The header pairs name the block and its base point.
            let (mut name, mut base) = (String::new(), (0.0, 0.0));
            let mut j = at + 1;
            while j < pairs.len() && pairs[j].0 != 0 {
                match pairs[j].0 {
                    2 => name = pairs[j].1.clone(),
                    10 => base.0 = pairs[j].1.parse().unwrap_or(0.0),
                    20 => base.1 = pairs[j].1.parse().unwrap_or(0.0),
                    _ => {}
                }
                j += 1;
            }
            block = Some(Block { base, entities: Vec::new() });
            block_name = name;
            at = j;
            continue;
        }
        if *code == 0 && value == "ENDBLK" {
            if let Some(e) = cur.take() {
                push_entity(&mut entities, &mut block, &section, e);
            }
            if let Some(b) = block.take()
                && !block_name.is_empty()
            {
                blocks.insert(block_name.clone(), b);
            }
            at += 1;
            continue;
        }
        if *code == 0 {
            if let Some(e) = cur.take() {
                push_entity(&mut entities, &mut block, &section, e);
            }
            cur = Some(vec![(0, value.clone())]);
            at += 1;
            continue;
        }
        if let Some(e) = cur.as_mut() {
            e.push((*code, value.clone()));
        }
        at += 1;
    }
    if let Some(e) = cur.take() {
        push_entity(&mut entities, &mut block, &section, e);
    }
    (blocks, entities)
}

fn push_entity(entities: &mut Vec<Entity>, block: &mut Option<Block>, section: &str, e: Entity) {
    if section == "ENTITIES" {
        entities.push(e);
    } else if section == "BLOCKS"
        && let Some(b) = block.as_mut()
    {
        b.entities.push(e);
    }
}

/// A 2D affine transform: scale, rotate, translate (a block's insertion).
#[derive(Clone, Copy)]
struct Xf {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

impl Xf {
    fn identity() -> Self {
        Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 }
    }

    fn insert(at: (f64, f64), sx: f64, sy: f64, rot: f64, base: (f64, f64)) -> Self {
        let (sin, cos) = rot.sin_cos();
        let (a, b, c, d) = (cos * sx, sin * sx, -sin * sy, cos * sy);
        Self { a, b, c, d, e: at.0 - (a * base.0 + c * base.1), f: at.1 - (b * base.0 + d * base.1) }
    }

    /// `self` after `child`: a point goes through `child`, then `self`.
    fn compose(self, child: Self) -> Self {
        Self {
            a: self.a * child.a + self.c * child.b,
            b: self.b * child.a + self.d * child.b,
            c: self.a * child.c + self.c * child.d,
            d: self.b * child.c + self.d * child.d,
            e: self.a * child.e + self.c * child.f + self.e,
            f: self.b * child.e + self.d * child.f + self.f,
        }
    }

    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    fn vector(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y, self.b * x + self.d * y)
    }

    /// The average length change of a radius.
    fn scale(&self) -> f64 {
        (self.a * self.d - self.b * self.c).abs().sqrt().max(1e-9)
    }

    /// The rotation of the x-axis, in degrees.
    fn angle(&self) -> f64 {
        self.b.atan2(self.a).to_degrees()
    }
}

/// Expand a block reference into the block's entities (a few levels deep),
/// transforming each; a missing block is counted, never fatal.
fn flatten_inserts(
    e: &[Pair],
    xf: Xf,
    blocks: &HashMap<String, Block>,
    depth: usize,
    out: &mut Vec<Entity>,
    skipped: &mut usize,
) {
    if val(e, 0) == Some("INSERT") {
        if depth >= 4 {
            *skipped += 1;
            return;
        }
        let name = val(e, 2).unwrap_or("");
        let Some(b) = blocks.get(name) else {
            *skipped += 1;
            return;
        };
        let at = (num(e, 10).unwrap_or(0.0), num(e, 20).unwrap_or(0.0));
        let sx = num(e, 41).unwrap_or(1.0);
        let sy = num(e, 42).unwrap_or(1.0);
        let rot = num(e, 50).unwrap_or(0.0).to_radians();
        let all = xf.compose(Xf::insert(at, sx, sy, rot, b.base));
        for child in &b.entities {
            flatten_inserts(child, all, blocks, depth + 1, out, skipped);
        }
        return;
    }
    out.push(transform_entity(e, xf));
}

/// An entity's point fields moved by `xf` (an ellipse's axis as a vector,
/// its angles and a radius changed with the scale).
fn transform_entity(e: &[Pair], xf: Xf) -> Entity {
    let kind = val(e, 0).unwrap_or("").to_string();
    let mut out = e.to_vec();
    if kind == "ELLIPSE" {
        if let (Some(cx), Some(cy)) = (num(e, 10), num(e, 20)) {
            let (x, y) = xf.point(cx, cy);
            set(&mut out, 10, x);
            set(&mut out, 20, y);
        }
        if let (Some(mx), Some(my)) = (num(e, 11), num(e, 21)) {
            let (x, y) = xf.vector(mx, my);
            set(&mut out, 11, x);
            set(&mut out, 21, y);
        }
    } else {
        for (x_code, y_code) in [(10, 20), (11, 21), (12, 22), (13, 23)] {
            if let (Some(x), Some(y)) = (num(e, x_code), num(e, y_code)) {
                let (x, y) = xf.point(x, y);
                set(&mut out, x_code, x);
                set(&mut out, y_code, y);
            }
        }
    }
    if kind != "ELLIPSE"
        && let Some(r) = num(e, 40)
    {
        set(&mut out, 40, r * xf.scale());
    }
    if let Some(a) = num(e, 50) {
        set(&mut out, 50, a + xf.angle());
    }
    if let Some(a) = num(e, 51) {
        set(&mut out, 51, a + xf.angle());
    }
    out
}

fn set(e: &mut [Pair], code: i32, v: f64) {
    if let Some(p) = e.iter_mut().find(|(c, _)| *c == code) {
        p.1 = format!("{v:.6}");
    }
}

fn unit_name(code: &str) -> String {
    match code.trim() {
        "0" => "unitless",
        "1" => "inches",
        "2" => "feet",
        "4" => "millimetres",
        "5" => "centimetres",
        "6" => "metres",
        "8" => "microinches",
        "9" => "mils",
        "10" => "yards",
        _ => "",
    }
    .to_string()
}

fn val(entity: &[Pair], code: i32) -> Option<&str> {
    entity.iter().find(|(c, _)| *c == code).map(|(_, v)| v.as_str())
}

fn num(entity: &[Pair], code: i32) -> Option<f64> {
    val(entity, code)?.trim().parse().ok()
}

fn color_of(entity: &[Pair]) -> String {
    let aci = num(entity, 62).unwrap_or(7.0) as i32;
    match aci {
        1 => "#d32f2f",
        2 => "#c79100",
        3 => "#2e7d32",
        4 => "#00838f",
        5 => "#1565c0",
        6 => "#8e24aa",
        8 => "#757575",
        9 => "#9e9e9e",
        _ => "#212121",
    }
    .into()
}

/// One entity's pairs to a shape; POLYLINE/VERTEX/SEQEND run over several.
fn entity_of(d: &mut Drawing, entity: &[Pair], poly: &mut Option<Poly>) {
    let Some(kind) = val(entity, 0).map(str::to_string) else { return };
    let paper = num(entity, 67).unwrap_or(0.0) == 1.0;
    if paper {
        return;
    }
    let color = color_of(entity);
    match kind.as_str() {
        "LINE" => {
            if let (Some(x1), Some(y1), Some(x2), Some(y2)) =
                (num(entity, 10), num(entity, 20), num(entity, 11), num(entity, 21))
            {
                d.push(Shape::Line(x1, y1, x2, y2, color));
            }
        }
        "CIRCLE" => {
            if let (Some(cx), Some(cy), Some(r)) = (num(entity, 10), num(entity, 20), num(entity, 40)) {
                d.push(Shape::Circle(cx, cy, r.abs(), color));
            }
        }
        "ARC" => {
            if let (Some(cx), Some(cy), Some(r), Some(start), Some(end)) =
                (num(entity, 10), num(entity, 20), num(entity, 40), num(entity, 50), num(entity, 51))
            {
                d.push(Shape::Arc(cx, cy, r.abs(), start, end, color));
            }
        }
        "ELLIPSE" => {
            if let (Some(cx), Some(cy), Some(mx), Some(my)) =
                (num(entity, 10), num(entity, 20), num(entity, 11), num(entity, 21))
            {
                let rx = mx.hypot(my);
                let ry = rx * num(entity, 40).unwrap_or(1.0).abs();
                let angle = my.atan2(mx).to_degrees();
                d.push(Shape::Ellipse(cx, cy, rx, ry, angle, color));
            } else {
                d.skipped += 1;
            }
        }
        "LWPOLYLINE" | "POLYLINE" => {
            let mut points = Vec::new();
            for (code, value) in entity {
                match code {
                    10 => {
                        if let Ok(x) = value.parse::<f64>() {
                            points.push((x, 0.0));
                        }
                    }
                    20 => {
                        if let Ok(y) = value.parse::<f64>()
                            && let Some(last) = points.last_mut()
                        {
                            last.1 = y;
                        }
                    }
                    _ => {}
                }
            }
            let closed = num(entity, 70).unwrap_or(0.0) as i64 & 1 == 1;
            if kind == "POLYLINE" {
                *poly = Some((points, closed, color));
            } else if points.len() >= 2 {
                d.push(Shape::Poly(points, closed, color));
            }
        }
        "VERTEX" => {
            if let (Some(poly), Some(x), Some(y)) = (poly.as_mut(), num(entity, 10), num(entity, 20)) {
                poly.0.push((x, y));
            }
        }
        "SEQEND" => {
            if let Some((points, closed, color)) = poly.take()
                && points.len() >= 2
            {
                d.push(Shape::Poly(points, closed, color));
            }
        }
        "SOLID" | "3DFACE" => {
            let mut points = Vec::new();
            for (x, y) in [(10, 20), (11, 21), (12, 22), (13, 23)] {
                if let (Some(a), Some(b)) = (num(entity, x), num(entity, y)) {
                    let p = (a, b);
                    if points.last() != Some(&p) {
                        points.push(p);
                    }
                }
            }
            if points.len() >= 3 {
                d.push(Shape::Solid(points, color));
            }
        }
        "TEXT" | "MTEXT" | "ATTRIB" => {
            if let (Some(x), Some(y), Some(h)) = (num(entity, 10), num(entity, 20), num(entity, 40)) {
                let mut text = String::new();
                for (code, value) in entity {
                    if *code == 1 || *code == 3 {
                        text.push_str(value);
                    }
                }
                let text = mtext_plain(&text);
                if !text.is_empty() {
                    d.push(Shape::Text(x, y, h.max(0.1), num(entity, 50).unwrap_or(0.0), text));
                }
            }
        }
        "POINT" => {
            if let (Some(x), Some(y)) = (num(entity, 10), num(entity, 20)) {
                d.push(Shape::Point(x, y, color));
            }
        }
        _ => d.skipped += 1,
    }
}

/// MTEXT's inline formatting removed: its text as a person reads it.
fn mtext_plain(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('P') => out.push('\n'),
                Some('~') => out.push(' '),
                Some('U') | Some('O') | Some('L') | Some('K') => {
                    if chars.peek() == Some(&'+') {
                        chars.next();
                        chars.next();
                    }
                }
                Some(_) => {}
                None => {}
            },
            '{' | '}' => {}
            _ => out.push(c),
        }
    }
    out.trim().to_string()
}

/// The drawing as an SVG (y up inside, flipped once for the page) and the
/// pixel size the window opens at.
fn dxf_svg(d: &Drawing) -> (String, u32, u32) {
    let (mut minx, mut miny) = d.min;
    let (mut maxx, mut maxy) = d.max;
    if !minx.is_finite() || !maxx.is_finite() {
        (minx, miny, maxx, maxy) = (0.0, 0.0, 1.0, 1.0);
    }
    let (w, h) = ((maxx - minx).max(0.001), (maxy - miny).max(0.001));
    let margin = w.max(h) * 0.03;
    minx -= margin;
    miny -= margin;
    maxx += margin;
    maxy += margin;
    let (w, h) = (maxx - minx, maxy - miny);
    let scale = 900.0 / w.max(h);
    let (px, py) = ((w * scale).round().max(1.0) as u32, (h * scale).round().max(1.0) as u32);
    let stroke = (w.max(h) / 800.0).max(f64::MIN_POSITIVE);
    let mut out = String::with_capacity(4096 + d.shapes.len() * 80);
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{px}\" height=\"{py}\" viewBox=\"{:.3} {:.3} {:.3} {:.3}\">\
         <rect x=\"{:.3}\" y=\"{:.3}\" width=\"{w:.3}\" height=\"{h:.3}\" fill=\"#fff\"/>\
         <g transform=\"translate(0 {:.3}) scale(1 -1)\" stroke-width=\"{stroke:.4}\" fill=\"none\">",
        minx,
        miny,
        w,
        h,
        minx,
        miny,
        miny + maxy
    ));
    for shape in &d.shapes {
        let color = shape.color();
        match shape {
            Shape::Line(x1, y1, x2, y2, _) => {
                out.push_str(&format!(
                    "<line x1=\"{x1:.3}\" y1=\"{y1:.3}\" x2=\"{x2:.3}\" y2=\"{y2:.3}\" stroke=\"{color}\"/>"
                ));
            }
            Shape::Circle(cx, cy, r, _) => {
                out.push_str(&format!("<circle cx=\"{cx:.3}\" cy=\"{cy:.3}\" r=\"{r:.3}\" stroke=\"{color}\"/>"));
            }
            Shape::Arc(cx, cy, r, start, end, _) => {
                let sweep = (end - start).rem_euclid(360.0);
                let (sx, sy) = (cx + r * start.to_radians().cos(), cy + r * start.to_radians().sin());
                let (ex, ey) = (cx + r * end.to_radians().cos(), cy + r * end.to_radians().sin());
                out.push_str(&format!(
                    "<path d=\"M {sx:.3} {sy:.3} A {r:.3} {r:.3} 0 {} 0 {ex:.3} {ey:.3}\" stroke=\"{color}\"/>",
                    u8::from(sweep > 180.0)
                ));
            }
            Shape::Ellipse(cx, cy, rx, ry, angle, _) => {
                out.push_str(&format!(
                    "<ellipse cx=\"{cx:.3}\" cy=\"{cy:.3}\" rx=\"{rx:.3}\" ry=\"{ry:.3}\" stroke=\"{color}\" \
                     transform=\"rotate({angle:.3} {cx:.3} {cy:.3})\"/>"
                ));
            }
            Shape::Poly(points, closed, _) => {
                let tag = if *closed { "polygon" } else { "polyline" };
                out.push_str(&format!("<{tag} points=\""));
                for (x, y) in points {
                    out.push_str(&format!("{x:.3},{y:.3} "));
                }
                out.push_str(&format!("\" stroke=\"{color}\" fill=\"none\"/>"));
            }
            Shape::Solid(points, _) => {
                out.push_str("<polygon points=\"");
                for (x, y) in points {
                    out.push_str(&format!("{x:.3},{y:.3} "));
                }
                out.push_str(&format!("\" fill=\"{color}\" fill-opacity=\"0.25\" stroke=\"{color}\"/>"));
            }
            Shape::Text(x, y, h, angle, text) => {
                out.push_str(&format!(
                    "<text transform=\"translate({x:.3} {y:.3}) rotate({angle:.3}) scale(1 -1)\" \
                     font-size=\"{h:.3}\" fill=\"{color}\" stroke=\"none\">{}</text>",
                    escape(text)
                ));
            }
            Shape::Point(x, y, _) => {
                let r = stroke * 2.0;
                out.push_str(&format!("<circle cx=\"{x:.3}\" cy=\"{y:.3}\" r=\"{r:.3}\" fill=\"{color}\"/>"));
            }
        }
    }
    out.push_str("</g></svg>");
    (out, px, py)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

// ---- DWG and 3DS ----

fn dwg(doc: Doc, bytes: &[u8]) -> Doc {
    let version = String::from_utf8_lossy(&bytes[..bytes.len().min(6)]).trim().to_string();
    let name = match version.as_str() {
        "AC1006" => "AutoCAD R10",
        "AC1009" => "AutoCAD R11/12",
        "AC1012" => "AutoCAD R13",
        "AC1014" => "AutoCAD R14",
        "AC1015" => "AutoCAD 2000",
        "AC1018" => "AutoCAD 2004",
        "AC1021" => "AutoCAD 2007",
        "AC1024" => "AutoCAD 2010",
        "AC1027" => "AutoCAD 2013",
        "AC1032" => "AutoCAD 2018",
        _ => "DWG",
    };
    let doc = doc.summary(format!("DWG drawing · {name}")).meta("version", format!("{name} ({version})"));
    if !version.starts_with("AC10") {
        return doc.body(Body::unsupported("not a DWG file: its version header is missing"));
    }
    doc.body(Body::unsupported(
        "DWG is a proprietary binary: its geometry needs the vendor's libraries; the file's details are above",
    ))
}

/// A 3D Studio scene: a tree of chunks (an id, a length, a body), where
/// each object keeps its own vertices and the faces that index them.
fn three_ds(doc: Doc, bytes: &[u8]) -> Doc {
    #[derive(Default)]
    struct Scene {
        version: Option<u32>,
        objects: Vec<String>,
        /// The vertices of the object being read: its faces index these.
        current: Vec<Vertex>,
        faces: usize,
        mesh: Option<Mesh>,
    }
    fn walk(b: &[u8], depth: usize, scene: &mut Scene) {
        let mut at = 0usize;
        while depth < 8
            && let Some(h) = b.get(at..at + 6)
        {
            let id = u16::from_le_bytes([h[0], h[1]]);
            let len = u32::from_le_bytes([h[2], h[3], h[4], h[5]]) as usize;
            if len < 6 {
                break;
            }
            // A length past the file is cut to what is there.
            let body = &b[at + 6..at.saturating_add(len).min(b.len())];
            let count = body.get(..2).map_or(0, |n| u16::from_le_bytes([n[0], n[1]]) as usize);
            match id {
                0x4d4d | 0x3d3d | 0x4100 => walk(body, depth + 1, scene),
                0x0002 => scene.version = body.get(..4).map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]])),
                // An object: its name, then its own chunks.
                0x4000 => {
                    let end = body.iter().position(|c| *c == 0).unwrap_or(body.len());
                    scene.objects.push(String::from_utf8_lossy(&body[..end]).into_owned());
                    walk(body.get(end + 1..).unwrap_or_default(), depth + 1, scene);
                }
                0x4110 => {
                    let f = |v: &[u8]| f64::from(f32::from_le_bytes([v[0], v[1], v[2], v[3]]));
                    let points = body.get(2..).unwrap_or_default().as_chunks::<12>().0;
                    scene.current = points
                        .iter()
                        .take(count)
                        .map(|v| Vertex { x: f(&v[..4]), y: f(&v[4..8]), z: f(&v[8..]) })
                        .collect();
                    let mesh = scene.mesh.get_or_insert_with(Mesh::new);
                    mesh.vertices += scene.current.len();
                }
                0x4120 => {
                    let mesh = scene.mesh.get_or_insert_with(Mesh::new);
                    for face in body.get(2..).unwrap_or_default().as_chunks::<8>().0.iter().take(count) {
                        scene.faces += 1;
                        let corner =
                            |i: usize| scene.current.get(u16::from_le_bytes([face[i], face[i + 1]]) as usize).copied();
                        match (corner(0), corner(2), corner(4)) {
                            (Some(a), Some(b), Some(c)) if mesh.triangles.len() < MESH_CAP => {
                                mesh.triangles.push([a, b, c])
                            }
                            (Some(_), Some(_), Some(_)) => mesh.cut = true,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            at = at.saturating_add(len);
        }
    }
    let mut scene = Scene::default();
    walk(bytes, 0, &mut scene);
    let mut doc = doc;
    if let Some(v) = scene.version {
        doc = doc.meta("version", v.to_string());
    }
    if !scene.objects.is_empty() {
        let names = scene.objects.iter().take(20).cloned().collect::<Vec<_>>().join(", ");
        doc = doc.meta("objects", format!("{} ({names})", scene.objects.len()));
    }
    let Some(mesh) = scene.mesh.filter(|m| !m.triangles.is_empty()) else {
        return doc
            .summary("3D Studio model · no mesh")
            .body(Body::unsupported("the 3DS scene holds no mesh this reader can draw; the file's details are above"));
    };
    let Some((svg, width, height)) = mesh_svg(&mesh, "3D Studio model") else {
        return doc.body(Body::unsupported("the model's vertices are not numbers"));
    };
    doc = doc
        .summary(format!(
            "3D Studio model · {} · {}",
            util::counted(scene.objects.len(), "object", "objects"),
            util::counted(scene.faces, "face", "faces")
        ))
        .meta("vertices", mesh.vertices.to_string())
        .meta("faces", scene.faces.to_string());
    if mesh.cut {
        doc = doc.note(format!("only the first {} faces are drawn", mesh.triangles.len()));
    }
    image(doc, svg, width, height)
}

/// A PLY model: its header's counts always; an ASCII mesh is drawn too.
fn ply(doc: Doc, bytes: &[u8]) -> Doc {
    let (text, _) = util::decode(bytes);
    let mut header = 0usize;
    let (mut vertices, mut faces) = (0usize, 0usize);
    let mut ascii = false;
    for (i, line) in text.lines().enumerate() {
        let l = line.trim();
        if i == 0 && l != "ply" {
            return doc.body(Body::unsupported("not a PLY model: its header is missing"));
        }
        if let Some(rest) = l.strip_prefix("format ") {
            ascii = rest.starts_with("ascii");
        }
        if let Some(rest) = l.strip_prefix("element vertex ") {
            vertices = rest.trim().parse().unwrap_or(0);
        }
        if let Some(rest) = l.strip_prefix("element face ") {
            faces = rest.trim().parse().unwrap_or(0);
        }
        if l == "end_header" {
            header = i + 1;
            break;
        }
    }
    let doc = doc
        .summary(format!(
            "PLY model · {} · {}",
            util::counted(vertices, "vertex", "vertices"),
            util::counted(faces, "face", "faces")
        ))
        .meta("vertices", vertices.to_string())
        .meta("faces", faces.to_string());
    if !ascii {
        return doc.body(Body::unsupported("binary PLY: only its counts can be read here"));
    }
    // ASCII: the vertices after the header, then the faces.
    let mut mesh = Mesh::new();
    let body: Vec<&str> = text.lines().skip(header).collect();
    let points: Vec<Vertex> = body
        .iter()
        .take(vertices)
        .filter_map(|l| {
            let mut p = l.split_whitespace();
            let (x, y, z) = (p.next()?, p.next()?, p.next()?);
            Some(Vertex { x: x.parse().ok()?, y: y.parse().ok()?, z: z.parse().ok()? })
        })
        .collect();
    for line in body.iter().skip(vertices).take(faces) {
        let mut p = line.split_whitespace();
        let Some(n) = p.next().and_then(|n| n.parse::<usize>().ok()) else { continue };
        let face: Vec<Vertex> = p.take(n).filter_map(|i| points.get(i.parse::<usize>().ok()?)).copied().collect();
        for i in 1..face.len().saturating_sub(1) {
            mesh.triangles.push([face[0], face[i], face[i + 1]]);
            if mesh.triangles.len() >= MESH_CAP {
                mesh.cut = true;
                break;
            }
        }
        if mesh.cut {
            break;
        }
    }
    mesh.vertices = points.len();
    if mesh.triangles.is_empty() {
        return doc.body(Body::unsupported("the PLY holds no faces the window can draw"));
    }
    match mesh_svg(&mesh, "PLY model") {
        Some((svg, width, height)) => image(doc, svg, width, height),
        None => doc.body(Body::unsupported("the PLY's vertices are not numbers")),
    }
}

// ---- meshes ----

#[derive(Clone, Copy)]
struct Vertex {
    x: f64,
    y: f64,
    z: f64,
}

struct Mesh {
    triangles: Vec<[Vertex; 3]>,
    vertices: usize,
    cut: bool,
}

impl Mesh {
    fn new() -> Self {
        Self { triangles: Vec::new(), vertices: 0, cut: false }
    }

    fn bounds(&self) -> Option<([f64; 3], [f64; 3])> {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for t in &self.triangles {
            for v in t {
                lo = [lo[0].min(v.x), lo[1].min(v.y), lo[2].min(v.z)];
                hi = [hi[0].max(v.x), hi[1].max(v.y), hi[2].max(v.z)];
            }
        }
        lo[0].is_finite().then_some((lo, hi))
    }
}

fn mesh_svg(mesh: &Mesh, title: &str) -> Option<(String, u32, u32)> {
    mesh.bounds()?;
    // Isometric: a person sees depth, and up stays up on the page.
    let project = |v: Vertex| {
        let c = 0.866_025_4;
        let x = (v.x - v.y) * c;
        let y = -(v.z + (v.x + v.y) * 0.5);
        (x, y)
    };
    let points: Vec<Vec<(f64, f64)>> = mesh.triangles.iter().map(|t| t.iter().map(|v| project(*v)).collect()).collect();
    let (mut minx, mut miny, mut maxx, mut maxy) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for t in &points {
        for (x, y) in t {
            minx = minx.min(*x);
            miny = miny.min(*y);
            maxx = maxx.max(*x);
            maxy = maxy.max(*y);
        }
    }
    let margin = (maxx - minx).max(maxy - miny).max(0.001) * 0.03;
    minx -= margin;
    miny -= margin;
    maxx += margin;
    maxy += margin;
    let (w, h) = (maxx - minx, maxy - miny);
    let scale = 900.0 / w.max(h);
    let (px, py) = ((w * scale).round().max(1.0) as u32, (h * scale).round().max(1.0) as u32);
    let mut out = String::with_capacity(256 + points.len() * 160);
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{px}\" height=\"{py}\" \
         viewBox=\"{minx:.3} {miny:.3} {w:.3} {h:.3}\"><title>{}</title>\
         <rect x=\"{minx:.3}\" y=\"{miny:.3}\" width=\"{w:.3}\" height=\"{h:.3}\" fill=\"#fff\"/>",
        escape(title)
    ));
    for t in &points {
        out.push_str("<polygon points=\"");
        for (x, y) in t {
            out.push_str(&format!("{x:.3},{y:.3} "));
        }
        out.push_str("\" fill=\"#90a4ae\" fill-opacity=\"0.12\" stroke=\"#37474f\" stroke-width=\"0.7\"/>");
    }
    out.push_str("</svg>");
    Some((out, px, py))
}

fn image(doc: Doc, svg: String, width: u32, height: u32) -> Doc {
    doc.body(Body::Image { src: util::data_url("image/svg+xml", svg.as_bytes()), width, height, frames: 1 })
}

fn stl(doc: Doc, bytes: &[u8]) -> Doc {
    // ASCII STL says `solid` and holds `facet`; a binary one is a header
    // and 50 bytes a triangle (and may begin with anything, `solid` too).
    let ascii = bytes.starts_with(b"solid") && (bytes.len() < 84 || bytes.windows(5).any(|w| w == b"facet"));
    let mut mesh = Mesh::new();
    if ascii {
        let (text, _) = util::decode(bytes);
        let mut triangle = Vec::new();
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            if parts.next() == Some("vertex")
                && let (Some(x), Some(y), Some(z)) = (parts.next(), parts.next(), parts.next())
                && let (Ok(x), Ok(y), Ok(z)) = (x.parse(), y.parse(), z.parse())
            {
                triangle.push(Vertex { x, y, z });
                mesh.vertices += 1;
                if triangle.len() == 3 {
                    mesh.triangles.push([triangle[0], triangle[1], triangle[2]]);
                    triangle.clear();
                    if mesh.triangles.len() >= MESH_CAP {
                        mesh.cut = true;
                        break;
                    }
                }
            }
        }
    } else {
        if bytes.len() < 84 {
            return doc.body(Body::unsupported("not an STL model: its header is cut"));
        }
        let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        let have = (bytes.len() - 84) / 50;
        let n = count.min(have).min(MESH_CAP);
        mesh.cut = count > n;
        for i in 0..n {
            let at = 84 + i * 50;
            let f = |o: usize| {
                f64::from(f32::from_le_bytes([bytes[at + o], bytes[at + o + 1], bytes[at + o + 2], bytes[at + o + 3]]))
            };
            let v = |o: usize| Vertex { x: f(o + 12), y: f(o + 16), z: f(o + 20) };
            mesh.triangles.push([v(0), v(12), v(24)]);
        }
        mesh.vertices = count * 3;
    }
    let Some((svg, width, height)) = mesh_svg(&mesh, "STL model") else {
        return doc.body(Body::unsupported("the STL holds no triangles"));
    };
    let mut doc = doc
        .summary(format!("STL model · {}", util::counted(mesh.triangles.len(), "triangle", "triangles")))
        .meta("triangles", mesh.triangles.len().to_string())
        .meta("vertices", mesh.vertices.to_string());
    if mesh.cut {
        doc = doc.note(format!(
            "only the first {} {} drawn",
            util::counted(mesh.triangles.len(), "triangle", "triangles"),
            if mesh.triangles.len() == 1 { "is" } else { "are" }
        ));
    }
    image(doc, svg, width, height)
}

fn obj(doc: Doc, bytes: &[u8]) -> Doc {
    let (text, _) = util::decode(bytes);
    let mut vertices: Vec<Vertex> = Vec::new();
    let mut mesh = Mesh::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("v") => {
                if let (Some(x), Some(y), Some(z)) = (parts.next(), parts.next(), parts.next())
                    && let (Ok(x), Ok(y), Ok(z)) = (x.parse(), y.parse(), z.parse())
                {
                    vertices.push(Vertex { x, y, z });
                }
            }
            Some("f") => {
                let mut face = Vec::new();
                for part in parts {
                    let index: i64 = part.split('/').next().unwrap_or("").parse().unwrap_or(0);
                    if index == 0 {
                        continue;
                    }
                    let at =
                        if index > 0 { (index - 1) as usize } else { vertices.len().saturating_sub((-index) as usize) };
                    if let Some(v) = vertices.get(at) {
                        face.push(*v);
                    }
                }
                for i in 1..face.len().saturating_sub(1) {
                    mesh.triangles.push([face[0], face[i], face[i + 1]]);
                    if mesh.triangles.len() >= MESH_CAP {
                        mesh.cut = true;
                        break;
                    }
                }
            }
            _ => {}
        }
        if mesh.cut {
            break;
        }
    }
    mesh.vertices = vertices.len();
    if mesh.triangles.is_empty() {
        let why = if vertices.is_empty() {
            "not a Wavefront OBJ the window can draw"
        } else {
            "the OBJ holds no faces (points and lines only)"
        };
        return doc.summary("Wavefront model · no faces").body(Body::unsupported(why));
    }
    let Some((svg, width, height)) = mesh_svg(&mesh, "Wavefront model") else {
        return doc.body(Body::unsupported("the model's vertices are not numbers"));
    };
    let mut doc = doc
        .summary(format!("Wavefront model · {}", util::counted(mesh.triangles.len(), "face", "faces")))
        .meta("vertices", mesh.vertices.to_string())
        .meta("faces", mesh.triangles.len().to_string());
    if mesh.cut {
        doc = doc.note(format!(
            "only the first {} {} drawn",
            util::counted(mesh.triangles.len(), "face", "faces"),
            if mesh.triangles.len() == 1 { "is" } else { "are" }
        ));
    }
    image(doc, svg, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3DS scene: one object, three vertices, one face — drawn; a
    /// chunk whose length lies is cut to the file, never read past.
    #[test]
    fn a_3ds_scene_draws_its_meshes() {
        let chunk =
            |id: u16, body: &[u8]| [&id.to_le_bytes()[..], &(body.len() as u32 + 6).to_le_bytes(), body].concat();
        let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let vertices = [&3u16.to_le_bytes()[..], &floats(&[0., 0., 0., 1., 0., 0., 0., 1., 0.])].concat();
        let faces = [&1u16.to_le_bytes()[..], &[0, 0, 1, 0, 2, 0, 0, 0]].concat();
        let mesh = chunk(0x4100, &[chunk(0x4110, &vertices), chunk(0x4120, &faces)].concat());
        let object = chunk(0x4000, &[&b"Cube\0"[..], &mesh].concat());
        let scene = chunk(0x4d4d, &[chunk(0x0002, &3u32.to_le_bytes()), chunk(0x3d3d, &object)].concat());
        let p = crate::scratch::file("a.3ds", &scene);
        let doc = read(&p, Some("3ds")).unwrap();
        assert_eq!(doc.summary, "3D Studio model · 1 object · 1 face");
        assert!(doc.meta.iter().any(|m| m.k == "version" && m.v == "3"), "{:?}", doc.meta);
        assert!(doc.meta.iter().any(|m| m.k == "objects" && m.v == "1 (Cube)"), "{:?}", doc.meta);
        assert!(matches!(doc.body, Body::Image { .. }));
        for end in 0..scene.len() {
            let p = crate::scratch::file("cut.3ds", &scene[..end]);
            read(&p, Some("3ds")).unwrap();
        }
    }

    #[test]
    fn a_dxf_draws_its_lines_and_arcs() {
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n100\n21\n0\n\
                   0\nCIRCLE\n10\n50\n20\n50\n40\n25\n0\nARC\n10\n0\n20\n0\n40\n10\n50\n0\n51\n90\n\
                   0\nENDSEC\n0\nEOF\n";
        let p = crate::scratch::file("a.dxf", dxf);
        let doc = read(&p, Some("dxf")).unwrap();
        let Body::Image { src, width, height, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert!(src.starts_with("data:image/svg+xml;base64,"));
        assert!(width > 10 && height > 0);
        assert!(doc.meta.iter().any(|m| m.k == "entities" && m.v == "3"), "{:?}", doc.meta);
    }

    #[test]
    fn a_binary_stl_draws_its_triangles() {
        let mut b = vec![0u8; 80];
        b.extend_from_slice(&1u32.to_le_bytes());
        for v in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            b.extend_from_slice(&0f32.to_le_bytes());
            for f in v {
                b.extend_from_slice(&f.to_le_bytes());
            }
        }
        b.extend_from_slice(&0u16.to_le_bytes());
        let p = crate::scratch::file("a.stl", &b);
        let doc = read(&p, Some("stl")).unwrap();
        assert!(matches!(doc.body, Body::Image { .. }), "{:?}", doc.body);
        assert!(doc.summary.contains("1 triangle"), "{}", doc.summary);
    }

    #[test]
    fn an_obj_with_faces_draws_them() {
        let obj = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        let p = crate::scratch::file("a.obj", obj);
        let doc = read(&p, Some("obj")).unwrap();
        assert!(matches!(doc.body, Body::Image { .. }), "{:?}", doc.body);
    }

    #[test]
    fn a_dwg_names_its_version() {
        let p = crate::scratch::file("a.dwg", b"AC1032and then binary");
        let doc = read(&p, Some("dwg")).unwrap();
        assert!(doc.summary.contains("2018"), "{}", doc.summary);
        assert!(matches!(doc.body, Body::Unsupported { .. }));
    }

    #[test]
    fn a_block_insert_is_drawn_where_it_is_placed() {
        let dxf = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\ndoor\n10\n0\n20\n0\n0\nLINE\n\
                   10\n0\n20\n0\n11\n10\n21\n0\n0\nENDBLK\n0\nENDSEC\n\
                   0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\ndoor\n10\n100\n20\n50\n0\nENDSEC\n0\nEOF\n";
        let p = crate::scratch::file("block.dxf", dxf);
        let doc = read(&p, Some("dxf")).unwrap();
        assert_eq!(doc.meta.iter().find(|m| m.k == "entities").unwrap().v, "1");
        assert_eq!(doc.meta.iter().find(|m| m.k == "bounds").unwrap().v, "10.00 × 0.00");
    }
}
