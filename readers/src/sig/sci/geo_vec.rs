//! How the formats of `geo_vec.rs` are told from their content.

use super::Hit;

/// By signature: none of these has one.
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// An XML document, by its root element's local name (`text` is the
/// document's first 64 KB).
pub fn xml(root: &str, text: &str) -> Option<Hit> {
    match root {
        "gpx" => Some(("gpx", "a GPX document")),
        "kml" => Some(("kml", "a KML document")),
        "osm" => Some(("osm", "an OpenStreetMap document")),
        "TrainingCenterDatabase" => Some(("tcx", "a Garmin training document")),
        // GML has no one root: a feature collection in its namespace.
        _ if text.contains("http://www.opengis.net/gml")
            && (root == "FeatureCollection" || text.contains("featureMember")) =>
        {
            Some(("gml", "GML features"))
        }
        _ => None,
    }
}

/// The value of a document's top-level `"type"`, wherever it stands
/// among the first keys.
fn json_type(text: &str) -> Option<&str> {
    let at = text.find("\"type\"")?;
    let rest = text[at + 6..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    rest.split('"').next()
}

/// A JSON document's first 64 KB.
pub fn json(text: &str) -> Option<Hit> {
    let head = text.get(..text.len().min(4096)).unwrap_or(text);
    if head.contains("\"Topology\"") && text.contains("\"arcs\"") && json_type(head) == Some("Topology") {
        return Some(("topojson", "a TopoJSON topology"));
    }
    // A feature collection may say its `type` after its features: the
    // key is looked for in all of the head.
    let collection = text.contains("\"FeatureCollection\"") && text.contains("\"features\"");
    let feature = text.contains("\"Feature\"") && text.contains("\"geometry\"");
    let geometry = matches!(
        json_type(head),
        Some(
            "Point"
                | "MultiPoint"
                | "LineString"
                | "MultiLineString"
                | "Polygon"
                | "MultiPolygon"
                | "GeometryCollection"
        )
    ) && (text.contains("\"coordinates\"") || text.contains("\"geometries\""));
    (collection || feature || geometry).then_some(("geojson", "GeoJSON features"))
}

/// A ZIP, by its members' names: a KMZ packs a KML at its top.
pub fn zip(names: &[&str]) -> Option<Hit> {
    names
        .iter()
        .any(|n| !n.contains('/') && n.to_ascii_lowercase().ends_with(".kml"))
        .then_some(("kmz", "a ZIP holding a KML document"))
}

/// Plain text (its first 64 KB, leading white space trimmed). `true`
/// marks a weak lead, one a named text format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    let mut lines = text.lines();
    let first = lines.next()?.trim();
    // WKT: a geometry's keyword, then its coordinates in brackets.
    let upper = first.get(..first.len().min(64)).unwrap_or("").to_ascii_uppercase();
    let wkt = upper.strip_prefix("SRID=").and_then(|s| s.split_once(';')).map_or(upper.as_str(), |(_, g)| g);
    if ["POINT", "LINESTRING", "POLYGON", "MULTIPOINT", "MULTILINESTRING", "MULTIPOLYGON", "GEOMETRYCOLLECTION"]
        .iter()
        .any(|k| {
            wkt.strip_prefix(k).is_some_and(|r| {
                let r = r.trim_start().trim_start_matches(['Z', 'M']).trim_start();
                r.starts_with('(') || r.starts_with("EMPTY")
            })
        })
    {
        return Some((("wkt", "a WKT geometry"), false));
    }
    if text.lines().take(8).filter(|l| crate::geo_vec_text::nmea_sentence(l)).count() >= 2 {
        return Some((("nmea", "NMEA sentences with their checksums"), false));
    }
    if first.starts_with("OziExplorer Track Point File") || first.starts_with("OziExplorer Waypoint File") {
        return Some((("ozi", "an OziExplorer file"), false));
    }
    // IGC: the logger's `A` record, then `H` header records.
    if first.len() >= 4
        && first.starts_with('A')
        && first[1..4].bytes().all(|c| c.is_ascii_alphanumeric())
        && text.lines().skip(1).take(4).any(|l| l.starts_with("HF") || l.starts_with("HP") || l.starts_with("HO"))
    {
        return Some((("igc", "an IGC flight log"), false));
    }
    None
}
