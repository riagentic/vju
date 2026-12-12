//! Maps written as text: GPX, KML and KMZ, GeoJSON and TopoJSON, GML,
//! OpenStreetMap XML, TCX, WKT, IGC, NMEA and OziExplorer files.
//!
//! Each reader walks the file once, hands its geometry to a [`Tally`]
//! (which keeps what a map can draw and counts the rest) and says what
//! the file holds beside its shapes: names, lengths, times. The XML
//! ones are here; `geo_vec_json` and `geo_vec_text` hold the others.

use crate::geo_map::{Fix, Journey, Map, P, haversine_km, iso_time, km};
use crate::plot::num;
use crate::schema::{Body, Doc};
use crate::sci::Src;
use crate::scixml::{self, Ev, attr, attr_num, unescape};
use crate::util::counted;
use std::collections::HashMap;

/// The formats this module reads.
pub(crate) const IDS: &[&str] =
    &["gpx", "kml", "kmz", "geojson", "topojson", "gml", "osm", "tcx", "wkt", "igc", "nmea", "ozi"];

/// The most shapes one map keeps; the file's true counts are said.
pub(crate) const SHAPE_KEEP: usize = 200_000;
/// The most vertices and track fixes one read keeps.
pub(crate) const VERTEX_KEEP: usize = 4_000_000;
/// The most names one fact lists.
const NAME_KEEP: usize = 12;

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    let text = src.text();
    let doc = match id {
        "gpx" => gpx(doc, &text),
        "kml" => kml(doc, &text),
        "kmz" => kmz(doc, src),
        "gml" => gml(doc, &text),
        "osm" => osm(doc, &text),
        "tcx" => tcx(doc, &text),
        "geojson" => crate::geo_vec_json::geojson(doc, &text),
        "topojson" => crate::geo_vec_json::topojson(doc, &text),
        "wkt" => crate::geo_vec_text::wkt(doc, &text),
        "igc" => crate::geo_vec_text::igc(doc, &text),
        "nmea" => crate::geo_vec_text::nmea(doc, &text),
        _ => crate::geo_vec_text::ozi(doc, &text),
    };
    // A file with nothing to draw still opens: as its own text.
    if matches!(doc.body, Body::None) && id != "kmz" {
        let (shown, cut) = crate::util::cap_text(&text);
        let lang = match id {
            "geojson" | "topojson" => Some("json".to_string()),
            "gpx" | "kml" | "gml" | "osm" | "tcx" => Some("xml".to_string()),
            _ => None,
        };
        let doc = if cut { doc.note("only the first 2 MB of its text are shown") } else { doc };
        return doc.body(Body::Text { text: shown, lang, mono: true, lines: text.lines().count() });
    }
    doc
}

/// A file's geometry as it is read: what the map keeps, and the true
/// counts of what the file holds.
#[derive(Default)]
pub(crate) struct Tally {
    pub map: Map,
    /// `(points, lines, areas)` seen, kept or not.
    pub seen: (usize, usize, usize),
    vertices: usize,
}

impl Tally {
    fn room(&self, n: usize) -> bool {
        self.map.pins.len() + self.map.lines.len() + self.map.areas.len() < SHAPE_KEEP
            && self.vertices + n <= VERTEX_KEEP
    }

    pub fn pin(&mut self, at: P, name: &str) {
        if !(at.0.is_finite() && at.1.is_finite()) {
            return;
        }
        self.seen.0 += 1;
        if self.room(1) {
            self.vertices += 1;
            self.map.pin(at, clip(name.trim(), 64));
        }
    }

    pub fn line(&mut self, points: Vec<P>, tone: usize) {
        let points: Vec<P> = points.into_iter().filter(|p| p.0.is_finite() && p.1.is_finite()).collect();
        match points.len() {
            0 => {}
            1 => self.pin(points[0], ""),
            n => {
                self.seen.1 += 1;
                if self.room(n) {
                    self.vertices += n;
                    self.map.line(points, tone);
                }
            }
        }
    }

    pub fn area(&mut self, rings: Vec<Vec<P>>, tone: usize) {
        let rings: Vec<Vec<P>> = rings
            .into_iter()
            .map(|r| r.into_iter().filter(|p| p.0.is_finite() && p.1.is_finite()).collect::<Vec<P>>())
            .filter(|r| r.len() >= 3)
            .collect();
        let n: usize = rings.iter().map(Vec::len).sum();
        if n == 0 {
            return;
        }
        self.seen.2 += 1;
        if self.room(n) {
            self.vertices += n;
            self.map.area(rings, tone);
        }
    }

    /// `doc` with the map drawn and its true counts said.
    pub fn finish(mut self, doc: Doc) -> Doc {
        self.map.total = Some(self.seen);
        self.map.finish(doc)
    }
}

/// Names as they are met: the first few kept, all counted.
#[derive(Default)]
pub(crate) struct Names {
    first: Vec<String>,
    pub total: usize,
}

impl Names {
    pub fn add(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.total += 1;
        if self.first.len() < NAME_KEEP {
            self.first.push(clip(name, 48));
        }
    }

    /// The names as one fact `key`: the first few, and how many in all.
    pub fn fact(&self, doc: Doc, key: &str) -> Doc {
        match self.total {
            0 => doc,
            n if n > self.first.len() => doc.meta(key, format!("{}, … ({n} in all)", self.first.join(", "))),
            _ => doc.meta(key, self.first.join(", ")),
        }
    }
}

/// Counts by kind, said as `Point 3, Polygon 1` in the order met.
#[derive(Default)]
pub(crate) struct Kinds(Vec<(String, usize)>);

impl Kinds {
    pub fn add(&mut self, kind: &str) {
        match self.0.iter().position(|(k, _)| k == kind) {
            Some(i) => self.0[i].1 += 1,
            None if self.0.len() < 64 => self.0.push((clip(kind, 40), 1)),
            None => {}
        }
    }

    pub fn fact(&self, doc: Doc, key: &str) -> Doc {
        if self.0.is_empty() {
            return doc;
        }
        doc.meta(key, self.0.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", "))
    }
}

/// At most `n` chars of `s`.
pub(crate) fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

/// The length of a path of longitude/latitude positions.
pub(crate) fn path_km(points: &[P]) -> f64 {
    points.windows(2).map(|w| haversine_km(w[0], w[1])).sum()
}

/// A fact, when its value is not empty.
pub(crate) fn fact(doc: Doc, k: &str, v: &str) -> Doc {
    let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
    if v.is_empty() { doc } else { doc.meta(k, v) }
}

/// The document's events, an empty element as its open and its close.
fn events(xml: &str) -> impl Iterator<Item = Ev<'_>> {
    scixml::events(xml)
        .flat_map(|e| match e {
            Ev::Open { name, attrs, empty: true } => {
                [Some(Ev::Open { name, attrs, empty: false }), Some(Ev::Close(name))]
            }
            e => [Some(e), None],
        })
        .flatten()
}

/// Close `name`: the stack loses it and what was left open inside it.
fn pop<'a>(stack: &mut Vec<&'a str>, name: &str) -> &'a str {
    while let Some(top) = stack.pop() {
        if top == name {
            break;
        }
    }
    stack.last().copied().unwrap_or("")
}

// ---- GPX ----

fn gpx(mut doc: Doc, xml: &str) -> Doc {
    let mut t = Tally::default();
    t.map.journeys = true;
    let (mut stack, mut text) = (Vec::new(), String::new());
    let mut segs: Vec<Vec<Fix>> = Vec::new();
    let mut route: Vec<P> = Vec::new();
    let mut cur: Option<(Fix, String)> = None;
    let (mut tracks, mut routes, mut waypoints) = (Names::default(), Names::default(), Names::default());
    let (mut n_tracks, mut n_routes, mut fixes, mut kept, mut route_km) = (0usize, 0usize, 0usize, 0usize, 0.0);
    let mut head: Vec<(&str, String)> = Vec::new();
    for ev in events(xml) {
        match ev {
            Ev::Open { name, attrs, .. } => {
                match name {
                    "gpx" if stack.is_empty() => {
                        head.extend(attr(attrs, "creator").map(|v| ("creator", v)));
                        head.extend(attr(attrs, "version").map(|v| ("GPX version", v)));
                    }
                    "trk" => n_tracks += 1,
                    "rte" => {
                        n_routes += 1;
                        route.clear();
                    }
                    "trkseg" => segs.push(Vec::new()),
                    "wpt" | "trkpt" | "rtept" => {
                        let at =
                            (attr_num(attrs, "lon").unwrap_or(f64::NAN), attr_num(attrs, "lat").unwrap_or(f64::NAN));
                        cur = Some((Fix { at, ..Fix::default() }, String::new()));
                    }
                    _ => {}
                }
                stack.push(name);
                text.clear();
            }
            Ev::Text(s) => text.push_str(&unescape(s)),
            Ev::Close(name) => {
                let parent = pop(&mut stack, name);
                let value = text.trim();
                match (name, parent) {
                    ("ele", "wpt" | "trkpt" | "rtept") => {
                        if let Some(c) = &mut cur {
                            c.0.ele = value.parse().ok();
                        }
                    }
                    ("time", "wpt" | "trkpt" | "rtept") => {
                        if let Some(c) = &mut cur {
                            c.0.time = iso_time(value);
                        }
                    }
                    ("name", "wpt" | "rtept") => {
                        if let Some(c) = &mut cur {
                            c.1 = value.to_string();
                        }
                    }
                    ("name", "trk") => tracks.add(value),
                    ("name", "rte") => routes.add(value),
                    ("name", "metadata" | "gpx") => head.push(("name", value.to_string())),
                    ("desc", "metadata" | "gpx") => head.push(("description", value.to_string())),
                    ("time", "metadata" | "gpx") => head.push(("written", value.to_string())),
                    ("wpt", _) => {
                        if let Some((f, name)) = cur.take() {
                            waypoints.add(&name);
                            t.pin(f.at, &name);
                        }
                    }
                    ("trkpt", _) => {
                        if let Some((f, _)) = cur.take().filter(|(f, _)| f.at.0.is_finite() && f.at.1.is_finite()) {
                            fixes += 1;
                            if kept < VERTEX_KEEP {
                                kept += 1;
                                if segs.is_empty() {
                                    segs.push(Vec::new());
                                }
                                segs.last_mut().unwrap().push(f);
                            }
                        }
                    }
                    ("rtept", _) => {
                        if let Some((f, _)) = cur.take() {
                            route.push(f.at);
                        }
                    }
                    ("rte", _) => {
                        route_km += path_km(&route);
                        t.line(std::mem::take(&mut route), 1);
                    }
                    _ => {}
                }
                text.clear();
            }
        }
    }
    for (k, v) in &head {
        doc = fact(doc, k, v);
    }
    if n_tracks > 0 {
        doc = doc.meta("tracks", n_tracks.to_string());
        doc = tracks.fact(doc, "track names");
    }
    if n_routes > 0 {
        doc = doc.meta("routes", format!("{n_routes} · {}", km(route_km)));
        doc = routes.fact(doc, "route names");
    }
    doc = waypoints.fact(doc, "waypoint names");
    let journey = Journey::of(segs.iter().map(Vec::as_slice));
    doc = journey.facts(doc);
    if fixes > kept {
        doc = doc.note(format!("the track's facts are of its first {kept} of {fixes} points"));
    }
    for seg in &segs {
        t.line(seg.iter().map(|f| f.at).collect(), 0);
    }
    let summary = if journey.fixes > 0 {
        format!("GPX track · {}", km(journey.km))
    } else if n_routes > 0 {
        format!("GPX route · {}", km(route_km))
    } else {
        format!("GPX · {}", counted(t.seen.0, "waypoint", "waypoints"))
    };
    t.finish(doc.summary(summary))
}

// ---- KML and KMZ ----

/// What one placemark holds, drawn when it closes: its name may follow
/// its geometry.
#[derive(Default)]
struct Placemark {
    name: String,
    pins: Vec<P>,
    lines: Vec<Vec<P>>,
    areas: Vec<Vec<Vec<P>>>,
}

/// A KML `coordinates` text: `lon,lat[,alt]` tuples.
fn kml_coords(s: &str) -> Vec<P> {
    s.split_whitespace()
        .filter_map(|t| {
            let mut c = t.split(',').map(|v| v.parse::<f64>().ok());
            Some((c.next()??, c.next()??))
        })
        .collect()
}

fn kml(mut doc: Doc, xml: &str) -> Doc {
    let mut t = Tally::default();
    let (mut stack, mut text) = (Vec::<&str>::new(), String::new());
    let mut pm: Option<Placemark> = None;
    let mut rings: Vec<Vec<P>> = Vec::new();
    let (mut track, mut whens): (Vec<P>, Vec<Option<f64>>) = (Vec::new(), Vec::new());
    let mut journeys: Vec<Vec<Fix>> = Vec::new();
    let (mut names, mut folders) = (Names::default(), Names::default());
    let (mut placemarks, mut links, mut overlays, mut paths_km) = (0usize, 0usize, 0usize, 0.0);
    let (mut title, mut about) = (String::new(), String::new());
    let mut flush = |pm: Placemark, t: &mut Tally| {
        names.add(&pm.name);
        for p in pm.pins {
            t.pin(p, &pm.name);
        }
        for l in pm.lines {
            paths_km += path_km(&l);
            t.line(l, 0);
        }
        for a in pm.areas {
            t.area(a, 1);
        }
    };
    for ev in events(xml) {
        match ev {
            Ev::Open { name, .. } => {
                match name {
                    "Placemark" => {
                        placemarks += 1;
                        if let Some(old) = pm.replace(Placemark::default()) {
                            flush(old, &mut t);
                        }
                    }
                    "Polygon" => rings.clear(),
                    "Track" => {
                        track.clear();
                        whens.clear();
                    }
                    "NetworkLink" => links += 1,
                    "GroundOverlay" | "ScreenOverlay" | "PhotoOverlay" => overlays += 1,
                    _ => {}
                }
                stack.push(name);
                text.clear();
            }
            Ev::Text(s) => text.push_str(&unescape(s)),
            Ev::Close(name) => {
                let above = stack.len().checked_sub(3).map(|i| stack[i]).unwrap_or("");
                let in_polygon = stack.contains(&"Polygon");
                let parent = pop(&mut stack, name);
                let value = text.trim();
                let geom = pm.get_or_insert_with(Placemark::default);
                match (name, parent) {
                    ("name", "Placemark") => geom.name = value.to_string(),
                    ("name", "Document" | "kml") if title.is_empty() => title = value.to_string(),
                    ("name", "Folder") => folders.add(value),
                    ("description", "Document") if about.is_empty() => about = clip(value, 300),
                    ("coordinates", "Point") => geom.pins.extend(kml_coords(value).into_iter().take(1)),
                    ("coordinates", "LineString") => geom.lines.push(kml_coords(value)),
                    ("coordinates", "LinearRing") => {
                        if in_polygon && matches!(above, "outerBoundaryIs" | "innerBoundaryIs") {
                            rings.push(kml_coords(value));
                        } else {
                            geom.lines.push(kml_coords(value));
                        }
                    }
                    ("Polygon", _) => geom.areas.push(std::mem::take(&mut rings)),
                    ("when", "Track") => whens.push(iso_time(value)),
                    ("coord", "Track") => {
                        let mut c = value.split_whitespace().map(|v| v.parse::<f64>().ok());
                        if let (Some(Some(lon)), Some(Some(lat))) = (c.next(), c.next()) {
                            track.push((lon, lat));
                        }
                    }
                    ("Track", _) => {
                        journeys.push(
                            track
                                .iter()
                                .enumerate()
                                .map(|(i, at)| Fix { at: *at, ele: None, time: whens.get(i).copied().flatten() })
                                .collect(),
                        );
                        geom.lines.push(std::mem::take(&mut track));
                    }
                    ("Placemark", _) => {
                        if let Some(done) = pm.take() {
                            flush(done, &mut t);
                        }
                    }
                    _ => {}
                }
                text.clear();
            }
        }
    }
    if let Some(rest) = pm.take() {
        flush(rest, &mut t);
    }
    doc = fact(doc, "name", &title);
    doc = fact(doc, "description", &about);
    doc = doc.meta("placemarks", placemarks.to_string());
    doc = names.fact(doc, "placemark names");
    doc = folders.fact(doc, "folders");
    if journeys.is_empty() {
        if paths_km > 0.0 {
            doc = doc.meta("paths length", km(paths_km));
        }
    } else {
        t.map.journeys = true;
        doc = Journey::of(journeys.iter().map(Vec::as_slice)).facts(doc);
    }
    if overlays > 0 {
        doc = doc.meta("overlays", format!("{overlays} (pictures laid on the map: not drawn)"));
    }
    if links > 0 {
        doc = doc.note(format!("{} to other files are not followed", counted(links, "network link", "network links")));
    }
    let summary = format!("{} · {}", doc.summary, counted(placemarks, "placemark", "placemarks"));
    t.finish(doc.summary(summary))
}

fn kmz(doc: Doc, src: &Src) -> Doc {
    let members = match crate::zip::zip_members(src.bytes) {
        Ok(d) => d,
        Err(why) => return doc.note(format!("its ZIP directory does not read: {why}")).body(Body::None),
    };
    let is_kml = |n: &str| n.to_ascii_lowercase().ends_with(".kml");
    // The main document: `doc.kml`, else the first KML at the top, else any.
    let main = members
        .members
        .iter()
        .find(|m| m.name.eq_ignore_ascii_case("doc.kml"))
        .or_else(|| members.members.iter().find(|m| is_kml(&m.name) && !m.name.contains('/')))
        .or_else(|| members.members.iter().find(|m| is_kml(&m.name)));
    let Some(main) = main else {
        return doc
            .meta("members", members.count.to_string())
            .note("no KML document among its members")
            .body(Body::None);
    };
    let others = members.members.iter().filter(|m| is_kml(&m.name)).count() - 1;
    let doc = doc.meta("members", members.count.to_string()).meta("document", main.name.clone());
    let doc = if others > 0 {
        doc.note(format!("{} more inside are not drawn", counted(others, "KML document", "KML documents")))
    } else {
        doc
    };
    match crate::zip::zip_read(src.bytes, &main.name) {
        Ok(bytes) => kml(doc, &String::from_utf8_lossy(&bytes)),
        Err(why) => doc.note(format!("{} does not read: {why}", main.name)).body(Body::None),
    }
}

// ---- GML ----

/// How a GML coordinate reference system orders and measures: whether
/// latitude comes first, and whether it is projected.
fn gml_srs(srs: &str) -> (bool, bool) {
    let lower = srs.to_ascii_lowercase();
    if lower.contains("crs84") {
        return (false, false);
    }
    let code: Option<u32> = lower.rsplit([':', '/', '#']).next().and_then(|c| c.parse().ok());
    let geographic = matches!(code, Some(4326 | 4258 | 4269 | 4283 | 4617 | 4979 | 4167 | 4619));
    // The long forms (`urn:ogc:def:crs:EPSG::4326`, an opengis.net URL)
    // keep the authority's axis order: latitude first.
    (geographic && (lower.starts_with("urn:") || lower.starts_with("http")), !geographic)
}

fn gml(mut doc: Doc, xml: &str) -> Doc {
    let mut t = Tally::default();
    let mut stack: Vec<&str> = Vec::new();
    // Beside each open element: the system and the dimension it declares.
    let mut decl: Vec<(Option<String>, Option<usize>)> = Vec::new();
    let mut text = String::new();
    let mut pts: Vec<P> = Vec::new();
    let mut rings: Vec<Vec<P>> = Vec::new();
    let (mut kinds, mut names) = (Kinds::default(), Names::default());
    let (mut features, mut feature_name) = (0usize, String::new());
    let (mut first_srs, mut first_dim) = (None::<String>, None::<usize>);
    let mut swapped = false;
    for ev in events(xml) {
        match ev {
            Ev::Open { name, attrs, .. } => {
                let parent = stack.last().copied().unwrap_or("");
                if matches!(parent, "featureMember" | "featureMembers" | "member") {
                    features += 1;
                    kinds.add(name);
                    feature_name.clear();
                }
                let srs = attr(attrs, "srsName");
                let dim =
                    attr(attrs, "srsDimension").and_then(|d| d.trim().parse().ok()).filter(|d| (2..=4).contains(d));
                first_srs = first_srs.or_else(|| srs.clone());
                first_dim = first_dim.or(dim);
                match name {
                    "Point" | "LineString" | "LinearRing" | "LineStringSegment" => pts.clear(),
                    "Polygon" | "PolygonPatch" | "Triangle" | "Rectangle" => rings.clear(),
                    _ => {}
                }
                stack.push(name);
                decl.push((srs, dim));
                text.clear();
            }
            Ev::Text(s) => text.push_str(&unescape(s)),
            Ev::Close(name) => {
                let srs = decl.iter().rev().find_map(|d| d.0.clone()).or(first_srs.clone()).unwrap_or_default();
                let srs = srs.as_str();
                let dim = decl.iter().rev().find_map(|d| d.1).or(first_dim);
                let boxed = stack.iter().any(|s| matches!(*s, "Envelope" | "Box" | "boundedBy"));
                let ringed = stack.iter().any(|s| matches!(*s, "Polygon" | "PolygonPatch" | "Triangle" | "Rectangle"));
                pop(&mut stack, name);
                decl.truncate(stack.len());
                let value = text.trim();
                let (lat_first, projected) = if srs.is_empty() { (false, false) } else { gml_srs(srs) };
                match name {
                    "pos" | "posList" | "coordinates" if !boxed => {
                        let tuples: Vec<P> = if name == "coordinates" {
                            kml_coords(value)
                        } else {
                            let v: Vec<f64> = value.split_whitespace().filter_map(|n| n.parse().ok()).collect();
                            let dim = dim.unwrap_or(if name == "pos" { v.len().clamp(2, 4) } else { 2 });
                            v.chunks_exact(dim).map(|c| (c[0], c[1])).collect()
                        };
                        t.map.projected |= projected;
                        swapped |= lat_first;
                        pts.extend(tuples.into_iter().map(|(a, b)| if lat_first { (b, a) } else { (a, b) }));
                    }
                    "Point" => {
                        if let Some(p) = pts.first() {
                            t.pin(*p, &feature_name);
                        }
                        pts.clear();
                    }
                    "LinearRing" if ringed => rings.push(std::mem::take(&mut pts)),
                    "LineString" | "LineStringSegment" | "LinearRing" => t.line(std::mem::take(&mut pts), 0),
                    "Polygon" | "PolygonPatch" | "Triangle" | "Rectangle" => t.area(std::mem::take(&mut rings), 1),
                    "name" | "NAME" | "Name" if features > 0 && !value.is_empty() && feature_name.is_empty() => {
                        feature_name = value.to_string();
                        names.add(value);
                    }
                    _ => {}
                }
                text.clear();
            }
        }
    }
    if features > 0 {
        doc = doc.meta("features", features.to_string());
        doc = kinds.fact(doc, "feature types");
    }
    doc = names.fact(doc, "names");
    if let Some(srs) = &first_srs {
        doc = doc.meta("coordinate system", srs.clone());
    }
    if swapped {
        doc = doc.meta("axis order", "latitude first, as its coordinate system says: swapped to draw");
    }
    let summary = format!("{} · {}", doc.summary, counted(features, "feature", "features"));
    t.finish(doc.summary(summary))
}

// ---- OpenStreetMap XML ----

/// The most nodes whose position is kept for the ways to find.
const NODE_KEEP: usize = 3_000_000;

/// A way's palette tone and whether it is an area, by its tags.
fn osm_style(tags: &[(String, String)], closed: bool) -> (usize, bool) {
    let has = |k: &str| tags.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
    if has("building").is_some() {
        (7, closed)
    } else if has("waterway").is_some() || has("natural") == Some("water") || has("water").is_some() {
        (5, closed && has("waterway").is_none())
    } else if has("landuse").is_some() || has("leisure").is_some() || has("natural").is_some() {
        (2, closed)
    } else if has("highway").is_some() {
        (0, closed && has("area") == Some("yes"))
    } else if has("railway").is_some() {
        (3, false)
    } else {
        (4, closed && (has("area") == Some("yes") || has("amenity").is_some() || has("place").is_some()))
    }
}

fn osm(mut doc: Doc, xml: &str) -> Doc {
    let mut t = Tally::default();
    let mut nodes: HashMap<i64, P> = HashMap::new();
    let (mut n_nodes, mut n_ways, mut n_relations, mut missing) = (0usize, 0usize, 0usize, 0usize);
    let mut keys: HashMap<String, usize> = HashMap::new();
    let mut names = Names::default();
    let mut tags: Vec<(String, String)> = Vec::new();
    let mut refs: Vec<i64> = Vec::new();
    let mut node_at: Option<P> = None;
    let mut inside = "";
    let mut head: Vec<(&str, String)> = Vec::new();
    for ev in events(xml) {
        match ev {
            Ev::Open { name, attrs, .. } => match name {
                "osm" => {
                    head.extend(attr(attrs, "generator").map(|v| ("written by", v)));
                    head.extend(attr(attrs, "version").map(|v| ("OSM version", v)));
                }
                "node" => {
                    n_nodes += 1;
                    inside = "node";
                    tags.clear();
                    let at = (attr_num(attrs, "lon").unwrap_or(f64::NAN), attr_num(attrs, "lat").unwrap_or(f64::NAN));
                    node_at = Some(at);
                    if nodes.len() < NODE_KEEP
                        && let Some(id) = attr(attrs, "id").and_then(|i| i.parse().ok())
                    {
                        nodes.insert(id, at);
                    }
                }
                "way" => {
                    n_ways += 1;
                    inside = "way";
                    tags.clear();
                    refs.clear();
                }
                "relation" => {
                    n_relations += 1;
                    inside = "relation";
                    tags.clear();
                }
                "nd" if inside == "way" => refs.extend(attr(attrs, "ref").and_then(|r| r.parse::<i64>().ok())),
                "tag" if !inside.is_empty() => {
                    if let (Some(k), Some(v)) = (attr(attrs, "k"), attr(attrs, "v")) {
                        if keys.len() < 5000 || keys.contains_key(&k) {
                            *keys.entry(k.clone()).or_default() += 1;
                        }
                        if tags.len() < 64 {
                            tags.push((k, v));
                        }
                    }
                }
                _ => {}
            },
            Ev::Close(name) if name == inside => {
                let named = tags.iter().find(|(k, _)| k == "name").map(|(_, v)| v.as_str());
                match name {
                    "node" => {
                        // A node is drawn when it is a place of its own,
                        // not when it is only a way's vertex.
                        if let (Some(at), Some(n)) = (node_at.take(), named) {
                            names.add(n);
                            t.pin(at, n);
                        }
                    }
                    "way" => {
                        let points: Vec<P> = refs.iter().filter_map(|r| nodes.get(r).copied()).collect();
                        missing += refs.len() - points.len();
                        let closed = refs.len() > 3 && refs.first() == refs.last();
                        let (tone, area) = osm_style(&tags, closed);
                        if area {
                            t.area(vec![points], tone);
                        } else {
                            t.line(points, tone);
                        }
                        names.add(named.unwrap_or(""));
                    }
                    _ => {}
                }
                inside = "";
            }
            _ => {}
        }
    }
    // A file of nodes alone: they are its content, so each is drawn.
    if n_ways == 0 && t.seen.0 == 0 {
        for at in nodes.values() {
            t.pin(*at, "");
        }
    }
    for (k, v) in &head {
        doc = fact(doc, k, v);
    }
    doc = doc
        .meta("nodes", n_nodes.to_string())
        .meta("ways", n_ways.to_string())
        .meta("relations", n_relations.to_string());
    let mut top: Vec<(&String, &usize)> = keys.iter().collect();
    top.sort_unstable_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    if !top.is_empty() {
        let line: Vec<String> = top.iter().take(12).map(|(k, n)| format!("{} {n}", clip(k, 32))).collect();
        doc = doc.meta("tags", format!("{}{}", line.join(", "), if top.len() > 12 { ", …" } else { "" }));
    }
    doc = names.fact(doc, "names");
    if missing > 0 {
        doc = doc.note(format!("{missing} way vertices name nodes this file does not hold: those are left out"));
    }
    if n_nodes > NODE_KEEP {
        doc = doc.note(format!("ways are drawn from its first {NODE_KEEP} nodes"));
    }
    let summary =
        format!("{} · {} · {}", doc.summary, counted(n_nodes, "node", "nodes"), counted(n_ways, "way", "ways"));
    t.finish(doc.summary(summary))
}

// ---- Garmin TCX ----

fn tcx(mut doc: Doc, xml: &str) -> Doc {
    let mut t = Tally::default();
    t.map.journeys = true;
    let (mut stack, mut text) = (Vec::<&str>::new(), String::new());
    let mut segs: Vec<Vec<Fix>> = Vec::new();
    let mut cur = Fix::default();
    let (mut laps, mut points, mut unplaced) = (0usize, 0usize, 0usize);
    let (mut seconds, mut metres, mut calories) = (0.0, 0.0, 0.0);
    let (mut hr_sum, mut hr_n, mut hr_max) = (0.0, 0usize, 0.0f64);
    let (mut sport, mut started, mut device, mut course) = (String::new(), String::new(), String::new(), String::new());
    for ev in events(xml) {
        match ev {
            Ev::Open { name, attrs, .. } => {
                match name {
                    "Activity" | "MultiSportSession" if sport.is_empty() => {
                        sport = attr(attrs, "Sport").unwrap_or_default()
                    }
                    "Lap" => laps += 1,
                    "Track" => segs.push(Vec::new()),
                    "Trackpoint" => cur = Fix { at: (f64::NAN, f64::NAN), ..Fix::default() },
                    _ => {}
                }
                stack.push(name);
                text.clear();
            }
            Ev::Text(s) => text.push_str(&unescape(s)),
            Ev::Close(name) => {
                let in_point = stack.contains(&"Trackpoint");
                let parent = pop(&mut stack, name);
                let value = text.trim();
                let number = value.parse::<f64>().ok().filter(|v| v.is_finite());
                match (name, parent) {
                    ("Time", "Trackpoint") => cur.time = iso_time(value),
                    ("LatitudeDegrees", "Position") if in_point => cur.at.1 = number.unwrap_or(f64::NAN),
                    ("LongitudeDegrees", "Position") if in_point => cur.at.0 = number.unwrap_or(f64::NAN),
                    ("AltitudeMeters", "Trackpoint") => cur.ele = number,
                    ("Value", "HeartRateBpm") if in_point => {
                        if let Some(v) = number {
                            hr_sum += v;
                            hr_n += 1;
                            hr_max = hr_max.max(v);
                        }
                    }
                    ("TotalTimeSeconds", "Lap") => seconds += number.unwrap_or(0.0),
                    ("DistanceMeters", "Lap") => metres += number.unwrap_or(0.0),
                    ("Calories", "Lap") => calories += number.unwrap_or(0.0),
                    ("Id", "Activity") if started.is_empty() => started = value.to_string(),
                    ("Name", "Creator") if device.is_empty() => device = value.to_string(),
                    ("Name", "Course") if course.is_empty() => course = value.to_string(),
                    ("Trackpoint", _) => {
                        points += 1;
                        if !(cur.at.0.is_finite() && cur.at.1.is_finite()) {
                            unplaced += 1;
                        } else if points - unplaced <= VERTEX_KEEP {
                            if segs.is_empty() {
                                segs.push(Vec::new());
                            }
                            segs.last_mut().unwrap().push(cur);
                        }
                    }
                    _ => {}
                }
                text.clear();
            }
        }
    }
    doc = fact(doc, "sport", &sport);
    doc = fact(doc, "course", &course);
    doc = fact(doc, "activity", &started);
    doc = fact(doc, "device", &device);
    if laps > 0 {
        doc = doc.meta("laps", laps.to_string());
        if metres > 0.0 {
            doc = doc.meta("recorded distance", km(metres / 1000.0));
        }
        if seconds > 0.0 {
            doc = doc.meta("recorded time", crate::util::duration((seconds * 1000.0) as u64));
        }
        if calories > 0.0 {
            doc = doc.meta("calories", num(calories));
        }
    }
    if hr_n > 0 {
        doc = doc.meta(
            "heart rate",
            format!("{} average, {} highest (bpm)", num((hr_sum / hr_n as f64).round()), num(hr_max)),
        );
    }
    let journey = Journey::of(segs.iter().map(Vec::as_slice));
    doc = journey.facts(doc);
    if unplaced > 0 {
        doc = doc
            .note(format!("{unplaced} of {points} track points have no position (recorded indoors or before a fix)"));
    }
    for seg in &segs {
        t.line(seg.iter().map(|f| f.at).collect(), 0);
    }
    let mut summary = doc.summary.clone();
    if !sport.is_empty() {
        summary = format!("{summary} · {}", clip(&sport, 24));
    }
    if journey.fixes > 0 {
        summary = format!("{summary} · {}", km(journey.km));
    }
    t.finish(doc.summary(summary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sci::lab::{id, meta, open, svg};

    /// Lines drawn in the map's first colour (tracks, paths).
    fn lines(svg: &str, color: &str) -> usize {
        svg.matches(&format!("<path fill=\"none\" stroke=\"{color}\"")).count()
    }

    const GPX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" creator="Sample Logger" xmlns="http://www.topografix.com/GPX/1/1">
 <metadata><name>Paris walk</name><time>2024-05-01T08:00:00Z</time></metadata>
 <wpt lat="48.8584" lon="2.2945"><ele>35</ele><name>Eiffel Tower</name></wpt>
 <wpt lat="48.8606" lon="2.3376"><name>Louvre &amp; gardens</name></wpt>
 <rte><name>Plan</name><rtept lat="48.8584" lon="2.2945"/><rtept lat="48.8606" lon="2.3376"/></rte>
 <trk><name>Morning</name>
  <trkseg>
   <trkpt lat="48.8584" lon="2.2945"><ele>35</ele><time>2024-05-01T08:00:00Z</time></trkpt>
   <trkpt lat="48.8684" lon="2.2945"><ele>36</ele><time>2024-05-01T08:10:00Z</time></trkpt>
   <trkpt lat="48.8784" lon="2.2945"><ele>85</ele><time>2024-05-01T08:20:00Z</time></trkpt>
  </trkseg>
  <trkseg><trkpt lat="48.8800" lon="2.3000"/><trkpt lat="48.8810" lon="2.3010"/></trkseg>
 </trk>
</gpx>"#;

    #[test]
    fn a_gpx_draws_its_track_route_and_waypoints() {
        let doc = open("walk.gpx", GPX);
        assert_eq!(doc.format, "gpx");
        assert_eq!(id("walk.xml", GPX), "gpx", "the root element decides");
        assert_eq!(id("walk", GPX.replace("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n", "")), "gpx");
        let svg = svg(&doc);
        assert_eq!(lines(&svg, "#1565c0"), 2, "two segments");
        assert_eq!(lines(&svg, "#c62828"), 1, "one route");
        assert_eq!(svg.matches("r=\"4\"").count(), 2, "two waypoints");
        assert!(svg.contains("Louvre &amp; gardens"));
        assert_eq!(meta(&doc, "name"), "Paris walk");
        assert_eq!(meta(&doc, "creator"), "Sample Logger");
        assert_eq!(meta(&doc, "track names"), "Morning");
        assert_eq!(meta(&doc, "waypoint names"), "Eiffel Tower, Louvre & gardens");
        assert_eq!(meta(&doc, "track points"), "5");
        // 2 × 0.01° of latitude, and the short second segment; never the gap.
        let second = haversine_km((2.3, 48.88), (2.301, 48.881));
        let want = 2.0 * 1.11195 + second;
        assert_eq!(meta(&doc, "length"), km(want));
        assert_eq!(meta(&doc, "climb"), "50 m up, 0 m down");
        assert_eq!(meta(&doc, "duration"), "20:00");
        assert_eq!(meta(&doc, "start"), "2024-05-01 08:00:00 UTC");
        assert!(doc.summary.starts_with("GPX track · 2.3"), "{}", doc.summary);
    }

    const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2" xmlns:gx="http://www.google.com/kml/ext/2.2"><Document>
 <name>London sights</name><description><![CDATA[<b>Three</b> places]]></description>
 <Folder><name>Landmarks</name>
  <Placemark><name>Big Ben</name><Point><coordinates>-0.1246,51.5007,0</coordinates></Point></Placemark>
  <Placemark><Point><coordinates>-0.0759,51.5081</coordinates></Point><name>Tower of London</name></Placemark>
 </Folder>
 <Placemark><name>Thames path</name><LineString><coordinates>
   -0.1246,51.5007,0 -0.1000,51.5080,0
   -0.0759,51.5081,0 </coordinates></LineString></Placemark>
 <Placemark><name>Hyde Park</name><MultiGeometry><Polygon>
   <outerBoundaryIs><LinearRing><coordinates>-0.19,51.50 -0.15,51.50 -0.15,51.51 -0.19,51.51 -0.19,51.50</coordinates></LinearRing></outerBoundaryIs>
   <innerBoundaryIs><LinearRing><coordinates>-0.18,51.503 -0.16,51.503 -0.17,51.508 -0.18,51.503</coordinates></LinearRing></innerBoundaryIs>
  </Polygon></MultiGeometry></Placemark>
 <Placemark><name>Ride</name><gx:Track>
   <when>2024-06-01T10:00:00Z</when><when>2024-06-01T10:30:00Z</when>
   <gx:coord>-0.20 51.52 10</gx:coord><gx:coord>-0.10 51.52 12</gx:coord></gx:Track></Placemark>
 <NetworkLink><name>More</name></NetworkLink>
</Document></kml>"#;

    #[test]
    fn a_kml_draws_its_placemarks() {
        let doc = open("sights.kml", KML);
        assert_eq!(doc.format, "kml");
        assert_eq!(id("sights.xml", KML), "kml");
        let svg = svg(&doc);
        assert_eq!(lines(&svg, "#1565c0"), 2, "a path and a track");
        assert_eq!(svg.matches("fill-rule=\"evenodd\"").count(), 1);
        assert_eq!(svg.matches("r=\"4\"").count(), 2);
        assert!(svg.contains("Tower of London"), "a name after its geometry still labels it");
        assert_eq!(meta(&doc, "name"), "London sights");
        assert_eq!(meta(&doc, "placemarks"), "5");
        assert_eq!(meta(&doc, "placemark names"), "Big Ben, Tower of London, Thames path, Hyde Park, Ride");
        assert_eq!(meta(&doc, "folders"), "Landmarks");
        assert_eq!(meta(&doc, "duration"), "30:00");
        assert_eq!(meta(&doc, "length"), km(haversine_km((-0.2, 51.52), (-0.1, 51.52))));
        assert!(doc.notes.iter().any(|n| n.contains("1 network link")), "{:?}", doc.notes);
    }

    #[test]
    fn a_kmz_draws_the_kml_it_packs() {
        let zip = crate::zip::tests::stored_members(&[("files/icon.png", b"\x89PNG"), ("doc.kml", KML.as_bytes())]);
        let doc = open("sights.kmz", &zip);
        assert_eq!(doc.format, "kmz");
        assert_eq!(id("sights.zip", &zip), "kmz", "a ZIP holding a KML is a KMZ");
        assert_eq!(meta(&doc, "document"), "doc.kml");
        assert_eq!(meta(&doc, "placemarks"), "5");
        assert_eq!(lines(&svg(&doc), "#1565c0"), 2);
        let none = crate::zip::tests::stored_members(&[("a.txt", b"x")]);
        let doc = crate::geo::read(&crate::scratch::file("empty.kmz", &none), Some("kmz")).unwrap();
        assert!(doc.notes.iter().any(|n| n.contains("no KML document")), "{:?}", doc.notes);
    }

    const GML: &str = r#"<?xml version="1.0"?>
<wfs:FeatureCollection xmlns:wfs="http://www.opengis.net/wfs" xmlns:gml="http://www.opengis.net/gml" xmlns:app="http://example.org/app">
 <gml:boundedBy><gml:Envelope srsName="urn:ogc:def:crs:EPSG::4326"><gml:lowerCorner>40.0 -75.0</gml:lowerCorner><gml:upperCorner>41.0 -73.0</gml:upperCorner></gml:Envelope></gml:boundedBy>
 <gml:featureMember><app:city><app:name>New York</app:name>
   <app:geom><gml:Point srsName="urn:ogc:def:crs:EPSG::4326"><gml:pos>40.7128 -74.0060</gml:pos></gml:Point></app:geom></app:city></gml:featureMember>
 <gml:featureMember><app:road>
   <app:geom><gml:LineString srsName="urn:ogc:def:crs:EPSG::4326"><gml:posList>40.70 -74.02 40.75 -73.98 40.80 -73.95</gml:posList></gml:LineString></app:geom></app:road></gml:featureMember>
 <gml:featureMember><app:park><app:name>Central Park</app:name>
   <app:geom><gml:Polygon srsName="urn:ogc:def:crs:EPSG::4326"><gml:exterior><gml:LinearRing>
     <gml:posList srsDimension="2">40.764 -73.973 40.768 -73.981 40.800 -73.958 40.797 -73.949 40.764 -73.973</gml:posList>
   </gml:LinearRing></gml:exterior></gml:Polygon></app:geom></app:park></gml:featureMember>
</wfs:FeatureCollection>"#;

    #[test]
    fn a_gml_draws_its_features_latitude_first_when_its_system_says_so() {
        let doc = open("city.gml", GML);
        assert_eq!(doc.format, "gml");
        assert_eq!(id("city.xml", GML), "gml");
        let svg = svg(&doc);
        assert_eq!((lines(&svg, "#1565c0"), svg.matches("fill-rule=\"evenodd\"").count()), (1, 1));
        assert!(svg.contains("New York") && svg.contains("°W"), "longitude is the horizontal axis");
        assert_eq!(meta(&doc, "features"), "3");
        assert_eq!(meta(&doc, "feature types"), "city 1, road 1, park 1");
        assert_eq!(meta(&doc, "names"), "New York, Central Park");
        assert!(meta(&doc, "bounds").starts_with("40.70000° N, 74.02000° W"), "{}", meta(&doc, "bounds"));
        assert!(meta(&doc, "axis order").contains("latitude first"));
        // GML 2: `coordinates`, longitude first, a projected system.
        let old = r#"<gml:FeatureCollection xmlns:gml="http://www.opengis.net/gml"><gml:featureMember><road>
          <gml:LineString srsName="EPSG:32633"><gml:coordinates>500000,5400000 500100,5400200</gml:coordinates></gml:LineString>
          </road></gml:featureMember></gml:FeatureCollection>"#;
        let doc = open("old.gml", old);
        assert_eq!(meta(&doc, "bounds"), "x 500000 … 500100, y 5400000 … 5400200");
        assert_eq!(gml_srs("http://www.opengis.net/def/crs/OGC/1.3/CRS84"), (false, false));
        assert_eq!(gml_srs("EPSG:4326"), (false, false));
        assert_eq!(gml_srs("http://www.opengis.net/def/crs/EPSG/0/4326"), (true, false));
    }

    const OSM: &str = r#"<?xml version='1.0' encoding='UTF-8'?>
<osm version="0.6" generator="sample writer">
 <bounds minlat="52.515" minlon="13.375" maxlat="52.520" maxlon="13.382"/>
 <node id="1" lat="52.5163" lon="13.3777"><tag k="name" v="Brandenburg Gate"/><tag k="tourism" v="attraction"/></node>
 <node id="2" lat="52.5160" lon="13.3760"/>
 <node id="3" lat="52.5165" lon="13.3800"/>
 <node id="4" lat="52.5180" lon="13.3760"/>
 <node id="5" lat="52.5180" lon="13.3770"/>
 <node id="6" lat="52.5186" lon="13.3770"/>
 <node id="7" lat="52.5186" lon="13.3760"/>
 <way id="10"><nd ref="2"/><nd ref="1"/><nd ref="3"/><nd ref="99"/><tag k="highway" v="primary"/><tag k="name" v="Unter den Linden"/></way>
 <way id="11"><nd ref="4"/><nd ref="5"/><nd ref="6"/><nd ref="7"/><nd ref="4"/><tag k="building" v="yes"/></way>
 <relation id="20"><member type="way" ref="10" role=""/><tag k="type" v="route"/></relation>
</osm>"#;

    #[test]
    fn an_osm_file_draws_its_ways_and_named_nodes() {
        let doc = open("gate.osm", OSM);
        assert_eq!(doc.format, "osm");
        assert_eq!(id("gate.xml", OSM), "osm");
        let svg = svg(&doc);
        assert_eq!(lines(&svg, "#1565c0"), 1, "the road");
        assert_eq!(svg.matches("fill-rule=\"evenodd\"").count(), 1, "the building");
        assert_eq!(svg.matches("r=\"4\"").count(), 1, "only the named node is a place");
        assert_eq!((meta(&doc, "nodes"), meta(&doc, "ways"), meta(&doc, "relations")), ("7", "2", "1"));
        assert_eq!(meta(&doc, "tags"), "name 2, building 1, highway 1, tourism 1, type 1");
        assert_eq!(meta(&doc, "names"), "Brandenburg Gate, Unter den Linden");
        assert_eq!(meta(&doc, "written by"), "sample writer");
        assert!(doc.notes.iter().any(|n| n.starts_with("1 way vertices")), "{:?}", doc.notes);
        // Nodes alone are the content: each is drawn.
        let bare =
            "<osm version=\"0.6\"><node id=\"1\" lat=\"1\" lon=\"2\"/><node id=\"2\" lat=\"1.1\" lon=\"2.1\"/></osm>";
        assert_eq!(meta(&open("n.osm", bare), "points"), "2");
    }

    const TCX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<TrainingCenterDatabase xmlns="http://www.garmin.com/xmlschemas/TrainingCenterDatabase/v2">
 <Activities><Activity Sport="Running"><Id>2024-03-10T07:00:00Z</Id>
  <Lap StartTime="2024-03-10T07:00:00Z"><TotalTimeSeconds>600</TotalTimeSeconds><DistanceMeters>2000</DistanceMeters><Calories>120</Calories>
   <AverageHeartRateBpm><Value>999</Value></AverageHeartRateBpm>
   <Track>
    <Trackpoint><Time>2024-03-10T07:00:00Z</Time><Position><LatitudeDegrees>40.7680</LatitudeDegrees><LongitudeDegrees>-73.9819</LongitudeDegrees></Position><AltitudeMeters>20</AltitudeMeters><HeartRateBpm><Value>120</Value></HeartRateBpm></Trackpoint>
    <Trackpoint><Time>2024-03-10T07:05:00Z</Time><HeartRateBpm><Value>140</Value></HeartRateBpm></Trackpoint>
    <Trackpoint><Time>2024-03-10T07:10:00Z</Time><Position><LatitudeDegrees>40.7780</LatitudeDegrees><LongitudeDegrees>-73.9819</LongitudeDegrees></Position><AltitudeMeters>30</AltitudeMeters><HeartRateBpm><Value>160</Value></HeartRateBpm></Trackpoint>
   </Track></Lap>
  <Lap StartTime="2024-03-10T07:10:00Z"><TotalTimeSeconds>300</TotalTimeSeconds><DistanceMeters>1000</DistanceMeters><Calories>60</Calories></Lap>
  <Creator><Name>Sample Watch</Name></Creator>
 </Activity></Activities></TrainingCenterDatabase>"#;

    #[test]
    fn a_tcx_draws_its_activity() {
        let doc = open("run.tcx", TCX);
        assert_eq!(doc.format, "tcx");
        assert_eq!(id("run.xml", TCX), "tcx");
        assert_eq!(lines(&svg(&doc), "#1565c0"), 1);
        assert_eq!(meta(&doc, "sport"), "Running");
        assert_eq!(meta(&doc, "laps"), "2");
        assert_eq!(meta(&doc, "recorded distance"), "3 km");
        assert_eq!(meta(&doc, "recorded time"), "15:00");
        assert_eq!(meta(&doc, "calories"), "180");
        assert_eq!(meta(&doc, "heart rate"), "140 average, 160 highest (bpm)", "a lap's average is no sample");
        assert_eq!(meta(&doc, "device"), "Sample Watch");
        assert_eq!(meta(&doc, "length"), "1.11 km");
        assert_eq!(meta(&doc, "climb"), "10 m up, 0 m down");
        assert!(doc.notes.iter().any(|n| n.starts_with("1 of 3 track points have no position")));
        assert_eq!(doc.summary, "Garmin TCX activity · Running · 1.11 km");
    }

    #[test]
    fn broken_and_empty_documents_open_as_their_text() {
        for (name, body) in [
            ("a.gpx", "<gpx><trk><trkseg><trkpt lat=\"x\" lon=\""),
            ("b.kml", "<kml><Placemark><Point><coordinates>1,"),
            ("c.gml", "<gml:FeatureCollection xmlns:gml=\"http://www.opengis.net/gml\"><gml:posList>1 2 3"),
            ("d.osm", "<osm><way><nd ref=\"1\"/></way><node id=\"z\""),
            ("e.tcx", "<TrainingCenterDatabase><Trackpoint></Lap></Trackpoint>"),
        ] {
            let doc = open(name, body);
            assert!(matches!(doc.body, Body::Text { .. }), "{name}: {:?}", doc.body);
            assert!(doc.notes.iter().any(|n| n.contains("nothing to draw")), "{name}: {:?}", doc.notes);
        }
    }

    #[test]
    fn a_tally_keeps_what_fits_and_counts_everything() {
        let mut t = Tally::default();
        for i in 0..SHAPE_KEEP + 10 {
            t.pin((f64::from(i as u32) * 1e-5, 1.0), "");
        }
        t.line(vec![(0.0, 0.0), (f64::NAN, 1.0)], 0);
        t.area(vec![vec![(0.0, 0.0), (1.0, 1.0)]], 0);
        assert_eq!(t.seen, (SHAPE_KEEP + 11, 0, 0), "a line of one finite point is a point; a ring of two is nothing");
        let doc = t.finish(Doc::default());
        assert!(doc.notes.iter().any(|n| n.contains(&format!("first {SHAPE_KEEP} of {} shapes", SHAPE_KEEP + 11))));
    }
}
