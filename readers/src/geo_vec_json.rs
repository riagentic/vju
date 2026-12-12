//! Maps written as JSON: GeoJSON (one document, or a sequence of
//! features a line or a record separator apart) and TopoJSON (shapes
//! stitched from shared, delta-encoded arcs).

use crate::geo_map::P;
use crate::geo_vec::{Kinds, Names, Tally, fact};
use crate::schema::Doc;
use serde_json::Value;

/// The most property keys one fact lists.
const KEY_KEEP: usize = 40;
/// Geometry collections nest; past this depth they are not followed.
const DEPTH: usize = 32;

/// A position: its first two numbers.
fn position(v: &Value) -> Option<P> {
    let a = v.as_array()?;
    Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
}

fn path(v: &Value) -> Vec<P> {
    v.as_array().map(|a| a.iter().filter_map(position).collect()).unwrap_or_default()
}

fn rings(v: &Value) -> Vec<Vec<P>> {
    v.as_array().map(|a| a.iter().map(path).collect()).unwrap_or_default()
}

/// What a walk over features gathers.
#[derive(Default)]
struct Walk {
    tally: Tally,
    kinds: Kinds,
    names: Names,
    keys: Vec<String>,
    features: usize,
}

impl Walk {
    /// One geometry object, drawn under `name`.
    fn geometry(&mut self, g: &Value, name: &str, depth: usize) {
        let Some(kind) = g.get("type").and_then(Value::as_str) else { return };
        let c = g.get("coordinates").unwrap_or(&Value::Null);
        self.kinds.add(kind);
        match kind {
            "Point" => {
                if let Some(p) = position(c) {
                    self.tally.pin(p, name);
                }
            }
            "MultiPoint" => path(c).into_iter().for_each(|p| self.tally.pin(p, name)),
            "LineString" => self.tally.line(path(c), 0),
            "MultiLineString" => rings(c).into_iter().for_each(|l| self.tally.line(l, 0)),
            "Polygon" => self.tally.area(rings(c), 0),
            "MultiPolygon" => {
                for poly in c.as_array().into_iter().flatten() {
                    self.tally.area(rings(poly), 0);
                }
            }
            "GeometryCollection" if depth < DEPTH => {
                for inner in g.get("geometries").and_then(Value::as_array).into_iter().flatten() {
                    self.geometry(inner, name, depth + 1);
                }
            }
            _ => {}
        }
    }

    /// The name a feature's properties give it, and their keys noted.
    fn properties(&mut self, props: Option<&Value>) -> String {
        let Some(map) = props.and_then(Value::as_object) else { return String::new() };
        for k in map.keys() {
            if self.keys.len() < KEY_KEEP && !self.keys.iter().any(|have| have == k) {
                self.keys.push(crate::geo_vec::clip(k, 40));
            }
        }
        let name = ["name", "NAME", "Name", "title", "label", "id"]
            .iter()
            .find_map(|k| match map.get(*k)? {
                Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
                Value::Number(n) if *k == "id" => Some(n.to_string()),
                _ => None,
            })
            .unwrap_or_default();
        self.names.add(&name);
        name
    }

    /// A GeoJSON object of any kind.
    fn object(&mut self, v: &Value) {
        match v.get("type").and_then(Value::as_str) {
            Some("FeatureCollection") => {
                for f in v.get("features").and_then(Value::as_array).into_iter().flatten() {
                    self.object(f);
                }
            }
            Some("Feature") => {
                self.features += 1;
                let name = self.properties(v.get("properties"));
                if let Some(g) = v.get("geometry").filter(|g| g.is_object()) {
                    self.geometry(g, &name, 0);
                }
            }
            Some(_) => self.geometry(v, "", 0),
            None => {}
        }
    }

    fn finish(self, mut doc: Doc) -> Doc {
        if self.features > 0 {
            doc = doc.meta("features", self.features.to_string());
        }
        doc = self.kinds.fact(doc, "geometry");
        doc = self.names.fact(doc, "names");
        if !self.keys.is_empty() {
            doc = doc.meta("properties", self.keys.join(", "));
        }
        self.tally.finish(doc)
    }
}

/// A GeoJSON document, or a sequence of them.
pub(crate) fn geojson(mut doc: Doc, text: &str) -> Doc {
    let mut walk = Walk::default();
    match serde_json::from_str::<Value>(text) {
        Ok(v) => {
            if let Some(t) = v.get("type").and_then(Value::as_str) {
                doc = doc.meta("type", t);
            }
            if let Some(crs) = v.pointer("/crs/properties/name").and_then(Value::as_str) {
                doc = doc.meta("coordinate system", crs);
            }
            walk.object(&v);
        }
        Err(whole) => {
            // A sequence: one object a line, or each after a record separator.
            let (mut records, mut bad) = (0usize, 0usize);
            for part in text.split(['\u{1e}', '\n']).map(str::trim).filter(|p| !p.is_empty()) {
                match serde_json::from_str::<Value>(part) {
                    Ok(v) => {
                        records += 1;
                        walk.object(&v);
                    }
                    Err(_) => bad += 1,
                }
            }
            if records == 0 {
                return doc.note(format!("it does not parse as JSON: {whole}"));
            }
            doc = doc.meta("type", "GeoJSON sequence").meta("records", records.to_string());
            if bad > 0 {
                doc = doc.note(format!("{bad} lines of it are not JSON"));
            }
        }
    }
    walk.finish(doc)
}

/// A TopoJSON topology: its arcs decoded, its objects stitched from them.
pub(crate) fn topojson(mut doc: Doc, text: &str) -> Doc {
    let v: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return doc.note(format!("it does not parse as JSON: {e}")),
    };
    let pair = |key: &str| v.pointer(key).and_then(position);
    let transform = pair("/transform/scale").zip(pair("/transform/translate"));
    let place = |(x, y): P| match transform {
        Some(((sx, sy), (tx, ty))) => (x * sx + tx, y * sy + ty),
        None => (x, y),
    };
    // With a transform, an arc's positions are steps from the one before.
    let arcs: Vec<Vec<P>> = v
        .get("arcs")
        .and_then(Value::as_array)
        .map(|arcs| {
            arcs.iter()
                .map(|arc| {
                    let (mut x, mut y) = (0.0, 0.0);
                    path(arc)
                        .into_iter()
                        .map(|(dx, dy)| {
                            if transform.is_some() {
                                x += dx;
                                y += dy;
                                place((x, y))
                            } else {
                                (dx, dy)
                            }
                        })
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default();
    // A line of arcs: each by its index (`~i` is arc `i` backwards), the
    // point two arcs share kept once.
    let stitch = |indexes: &Value| -> Vec<P> {
        let mut out: Vec<P> = Vec::new();
        for i in indexes.as_array().into_iter().flatten().filter_map(Value::as_i64) {
            let Some(arc) = arcs.get(if i < 0 { !i } else { i } as usize) else { continue };
            let skip = usize::from(!out.is_empty());
            if i < 0 {
                out.extend(arc.iter().rev().skip(skip));
            } else {
                out.extend(arc.iter().skip(skip));
            }
        }
        out
    };
    let lines =
        |v: &Value| -> Vec<Vec<P>> { v.as_array().map(|a| a.iter().map(&stitch).collect()).unwrap_or_default() };

    let mut walk = Walk::default();
    let mut objects = Names::default();
    fn shape(
        g: &Value,
        depth: usize,
        walk: &mut Walk,
        place: &dyn Fn(P) -> P,
        stitch: &dyn Fn(&Value) -> Vec<P>,
        lines: &dyn Fn(&Value) -> Vec<Vec<P>>,
    ) {
        let Some(kind) = g.get("type").and_then(Value::as_str) else { return };
        if kind == "GeometryCollection" {
            if depth < DEPTH {
                for inner in g.get("geometries").and_then(Value::as_array).into_iter().flatten() {
                    shape(inner, depth + 1, walk, place, stitch, lines);
                }
            }
            return;
        }
        walk.features += 1;
        walk.kinds.add(kind);
        let name = walk.properties(g.get("properties"));
        let (c, a) = (g.get("coordinates").unwrap_or(&Value::Null), g.get("arcs").unwrap_or(&Value::Null));
        match kind {
            "Point" => {
                if let Some(p) = position(c) {
                    walk.tally.pin(place(p), &name);
                }
            }
            "MultiPoint" => path(c).into_iter().for_each(|p| walk.tally.pin(place(p), &name)),
            "LineString" => walk.tally.line(stitch(a), 0),
            "MultiLineString" => lines(a).into_iter().for_each(|l| walk.tally.line(l, 0)),
            "Polygon" => walk.tally.area(lines(a), 0),
            "MultiPolygon" => {
                for poly in a.as_array().into_iter().flatten() {
                    walk.tally.area(lines(poly), 0);
                }
            }
            _ => {}
        }
    }
    for (name, object) in v.get("objects").and_then(Value::as_object).into_iter().flatten() {
        objects.add(name);
        shape(object, 0, &mut walk, &place, &stitch, &lines);
    }
    doc = objects.fact(doc, "objects").meta("arcs", arcs.len().to_string());
    doc = fact(
        doc,
        "quantized",
        if transform.is_some() { "yes: arcs are steps on a grid, scaled and moved" } else { "" },
    );
    walk.finish(doc)
}

#[cfg(test)]
mod tests {
    use crate::sci::lab::{id, meta, open, svg};

    const COLLECTION: &str = r#"{"type":"FeatureCollection","features":[
 {"type":"Feature","properties":{"name":"Eiffel Tower","height":330},"geometry":{"type":"Point","coordinates":[2.2945,48.8584]}},
 {"type":"Feature","properties":{"name":"Seine"},"geometry":{"type":"LineString","coordinates":[[2.25,48.84],[2.30,48.86],[2.36,48.85]]}},
 {"type":"Feature","properties":{"name":"Park"},"geometry":{"type":"Polygon","coordinates":[[[2.30,48.87],[2.32,48.87],[2.32,48.88],[2.30,48.88],[2.30,48.87]]]}},
 {"type":"Feature","properties":null,"geometry":{"type":"GeometryCollection","geometries":[{"type":"MultiPoint","coordinates":[[2.31,48.85],[2.33,48.85]]}]}},
 {"type":"Feature","properties":{},"geometry":null}
]}"#;

    #[test]
    fn a_geojson_collection_is_drawn_with_its_names() {
        let doc = open("places.geojson", COLLECTION);
        assert_eq!(doc.format, "geojson");
        assert_eq!(meta(&doc, "features"), "5");
        assert_eq!((meta(&doc, "points"), meta(&doc, "lines"), meta(&doc, "areas")), ("3", "1", "1"));
        assert_eq!(meta(&doc, "names"), "Eiffel Tower, Seine, Park");
        assert_eq!(meta(&doc, "properties"), "name, height");
        assert!(meta(&doc, "geometry").starts_with("Point 1, LineString 1, Polygon 1, GeometryCollection 1"));
        let svg = svg(&doc);
        assert_eq!(svg.matches("fill-rule=\"evenodd\"").count(), 1);
        assert_eq!(svg.matches("r=\"4\"").count(), 3);
        assert!(svg.contains("Eiffel Tower"));
        // Content decides, whatever the name says.
        assert_eq!(id("places.json", COLLECTION), "geojson");
        assert_eq!(id("places", COLLECTION), "geojson");
        assert_eq!(id("plain.json", r#"{"type":"module","name":"x"}"#), "json");
    }

    #[test]
    fn a_bare_geometry_and_a_sequence_read() {
        let doc = open("a.geojson", r#"{"type":"LineString","coordinates":[[0,0],[1,1]]}"#);
        assert_eq!(meta(&doc, "lines"), "1");
        let seq = "\u{1e}{\"type\":\"Feature\",\"properties\":{\"name\":\"A\"},\"geometry\":{\"type\":\"Point\",\"coordinates\":[13.4,52.5]}}\n\
                   \u{1e}{\"type\":\"Feature\",\"properties\":{\"name\":\"B\"},\"geometry\":{\"type\":\"Point\",\"coordinates\":[2.35,48.85]}}\nnot json\n";
        let doc = open("cities.geojsonl", seq);
        assert_eq!(doc.format, "geojson");
        assert_eq!((meta(&doc, "records"), meta(&doc, "points"), meta(&doc, "names")), ("2", "2", "A, B"));
        assert!(doc.notes.iter().any(|n| n.contains("1 lines")));
    }

    #[test]
    fn broken_geojson_opens_as_its_text() {
        for bad in
            ["{\"type\":\"FeatureCollection\",\"features\":[", "{\"type\":\"FeatureCollection\",\"features\":7}", "[]"]
        {
            let doc = open("bad.geojson", bad);
            assert!(matches!(doc.body, crate::schema::Body::Text { .. }), "{bad}");
        }
    }

    #[test]
    fn a_topojson_is_stitched_from_its_arcs() {
        // A unit square from two arcs sharing their ends, quantized: the
        // grid's steps are scaled by 0.5 and moved to (10, 50).
        let topo = r#"{"type":"Topology","transform":{"scale":[0.5,0.5],"translate":[10,50]},
 "objects":{"land":{"type":"GeometryCollection","geometries":[
   {"type":"Polygon","arcs":[[0,1]],"properties":{"name":"Square"}},
   {"type":"LineString","arcs":[-2]},
   {"type":"Point","coordinates":[1,1],"properties":{"name":"Middle"}}]}},
 "arcs":[[[0,0],[2,0],[0,2]],[[2,2],[-2,0],[0,-2]]]}"#;
        let doc = open("land.topojson", topo);
        assert_eq!(doc.format, "topojson");
        assert_eq!((meta(&doc, "arcs"), meta(&doc, "objects"), meta(&doc, "features")), ("2", "land", "3"));
        assert_eq!((meta(&doc, "points"), meta(&doc, "lines"), meta(&doc, "areas")), ("1", "1", "1"));
        // The square spans 10…11 east and 50…51 north.
        assert_eq!(meta(&doc, "bounds"), "50.00000° N, 10.00000° E … 51.00000° N, 11.00000° E");
        assert!(svg(&doc).contains("Middle"));
        assert_eq!(id("land.json", topo), "topojson");
        let doc =
            open("bad.topojson", r#"{"type":"Topology","objects":{"a":{"type":"Polygon","arcs":[[9,-99]]}},"arcs":7}"#);
        assert!(matches!(doc.body, crate::schema::Body::Text { .. }));
    }
}
