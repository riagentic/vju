//! Elevation grids drawn as shaded relief (SRTM `.hgt`, ESRI ASCII
//! grids, Surfer grids), and the small files that place a picture on
//! the earth: a coordinate system in WKT (`.prj`) and a world file.

use crate::geo_bin::{refused, titled};
use crate::plot::{self, Frame, num, rd};
use crate::schema::{Body, Doc, Node};
use crate::sci::Src;

/// The most cells one grid is read to: past it the header's facts stand
/// and the picture is not drawn.
const CELL_CAP: usize = 16_000_000;

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    match id {
        "hgt" => hgt(doc, src),
        "asciigrid" => asciigrid(doc, &src.text()),
        "surfer" => surfer(doc, src.bytes),
        "prj" => prj(doc, &src.text()),
        _ => worldfile(doc, &src.text()),
    }
}

/// Where a grid lies: the values at its left, right, top and bottom
/// edges, and what the two axes are called.
struct Extent {
    x: (f64, f64),
    y: (f64, f64),
    labels: (&'static str, &'static str),
}

/// A grid of heights (rows from the top) as shaded relief inside its
/// axes, with its size, its range and its empty cells said.
fn relief(mut doc: Doc, width: usize, height: usize, values: &[f64], extent: Option<Extent>, title: &str) -> Doc {
    let empty = values.iter().filter(|v| !v.is_finite()).count();
    doc = doc.meta("grid", format!("{width} × {height} cells"));
    if empty > 0 {
        doc = doc.meta(
            "cells with no data",
            format!("{empty} ({}%)", num((empty as f64 / values.len().max(1) as f64 * 1000.0).round() / 10.0)),
        );
    }
    let Some((w, h, px, lo, hi)) = plot::relief(width, height, values) else {
        return refused(doc, "every cell of the grid is empty: nothing to draw");
    };
    doc = doc.meta("values", format!("{} … {}", num(lo), num(hi)));
    let extent =
        extent.unwrap_or(Extent { x: (0.0, width as f64), y: (0.0, height as f64), labels: ("column", "row") });
    let frame = Frame {
        title: format!("{title}: {} … {}", num(lo), num(hi)),
        x_label: extent.labels.0.into(),
        y_label: extent.labels.1.into(),
        x: extent.x,
        y: extent.y,
        fill: false,
    };
    match frame.body(w, h, px, 3) {
        Some(body) => doc.body(body),
        None => refused(doc, "the grid could not be drawn"),
    }
}

// ---- SRTM ----

/// The south-west corner an SRTM tile's name states: `N47E010` is
/// `(10, 47)`.
fn hgt_corner(name: &str) -> Option<(f64, f64)> {
    let n = name.to_ascii_uppercase();
    let b = n.as_bytes();
    if b.len() < 7 || !matches!(b[0], b'N' | b'S') || !matches!(b[3], b'E' | b'W') {
        return None;
    }
    let lat: f64 = n.get(1..3)?.parse().ok()?;
    let lon: f64 = n.get(4..7)?.parse().ok()?;
    Some((if b[3] == b'W' { -lon } else { lon }, if b[0] == b'S' { -lat } else { lat }))
}

/// An SRTM tile: a square of big-endian 16-bit heights, north row
/// first, one degree a side.
fn hgt(mut doc: Doc, src: &Src) -> Doc {
    let side = ((src.bytes.len() / 2) as f64).sqrt() as usize;
    if side < 2 || side * side * 2 != src.bytes.len() || src.cut {
        return refused(
            doc,
            "an SRTM tile is a square of 16-bit heights (1201 or 3601 a side): this file's size is no such square",
        );
    }
    let values: Vec<f64> = src
        .bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| match i16::from_be_bytes(*c) {
            i16::MIN => f64::NAN,
            v => f64::from(v),
        })
        .collect();
    let corner = src.path.file_stem().and_then(|s| hgt_corner(&s.to_string_lossy()));
    doc = doc.meta(
        "resolution",
        match side {
            3601 => "1 arc-second (about 30 m)".to_string(),
            1201 => "3 arc-seconds (about 90 m)".to_string(),
            n => format!("1/{} of a degree", n - 1),
        },
    );
    let extent = corner.map(|(lon, lat)| Extent {
        x: (lon, lon + 1.0),
        y: (lat + 1.0, lat),
        labels: ("longitude (°)", "latitude (°)"),
    });
    match corner {
        Some(c) => {
            doc = doc.meta(
                "tile",
                format!("{} … {}", crate::geo_map::place(c), crate::geo_map::place((c.0 + 1.0, c.1 + 1.0))),
            )
        }
        None => doc = doc.note("the file's name does not say which tile it is (N47E010): the axes count cells"),
    }
    relief(titled(doc, format!("{side} × {side}")), side, side, &values, extent, "Elevation (m)")
}

// ---- ESRI ASCII grid ----

/// An ESRI ASCII grid: a header of `key value` lines, then the rows
/// from the north.
fn asciigrid(mut doc: Doc, text: &str) -> Doc {
    let mut head: Vec<(String, f64)> = Vec::new();
    let mut rest = text;
    // The header ends at the first line that does not open with a word.
    while let Some(line) = rest.lines().next() {
        let mut words = line.split_whitespace();
        let (Some(key), Some(value)) = (words.next(), words.next().and_then(|v| v.parse::<f64>().ok())) else { break };
        if !key.starts_with(|c: char| c.is_ascii_alphabetic()) || head.len() >= 12 {
            break;
        }
        head.push((key.to_ascii_lowercase(), value));
        rest = &rest[(line.len() + 1).min(rest.len())..];
        rest = rest.strip_prefix('\n').unwrap_or(rest);
    }
    let get = |k: &str| head.iter().find(|(key, _)| key == k).map(|(_, v)| *v);
    let (Some(cols), Some(rows)) = (get("ncols").map(|v| v as usize), get("nrows").map(|v| v as usize)) else {
        return refused(doc, "no ncols and nrows in its header");
    };
    let (dx, dy) = (get("cellsize").or(get("dx")).unwrap_or(1.0), get("cellsize").or(get("dy")).unwrap_or(1.0));
    // A corner is a cell's edge; a centre lies half a cell inside.
    let x0 = get("xllcorner").or(get("xllcenter").map(|x| x - dx / 2.0));
    let y0 = get("yllcorner").or(get("yllcenter").map(|y| y - dy / 2.0));
    let nodata = get("nodata_value").unwrap_or(-9999.0);
    doc = doc.meta("cell size", if dx == dy { num(dx) } else { format!("{} × {}", num(dx), num(dy)) });
    if let (Some(x0), Some(y0)) = (x0, y0) {
        doc = doc.meta("lower left corner", format!("{}, {}", num(x0), num(y0)));
    }
    doc = doc.meta("no-data value", num(nodata));
    let cells = match cols.checked_mul(rows) {
        Some(n) if n > 0 && n <= CELL_CAP => n,
        _ => {
            return refused(
                doc.meta("grid", format!("{cols} × {rows} cells")),
                "the grid is empty or too large to draw",
            );
        }
    };
    let mut values: Vec<f64> = rest
        .split_ascii_whitespace()
        .take(cells)
        .map(|v| v.parse::<f64>().ok().filter(|v| *v != nodata).unwrap_or(f64::NAN))
        .collect();
    if values.len() < cells {
        doc = doc.note(format!("the file ends after {} of its {cells} cells: the rest is drawn empty", values.len()));
        values.resize(cells, f64::NAN);
    }
    let extent = x0.zip(y0).map(|(x0, y0)| {
        // A grid inside ±180 × ±90 is taken as degrees.
        let (x1, y1) = (x0 + cols as f64 * dx, y0 + rows as f64 * dy);
        let degrees = x0 >= -180.0 && x1 <= 360.0 && y0 >= -90.0 && y1 <= 90.0;
        Extent {
            x: (x0, x1),
            y: (y1, y0),
            labels: if degrees { ("longitude (°)", "latitude (°)") } else { ("x", "y") },
        }
    });
    relief(titled(doc, format!("{cols} × {rows}")), cols, rows, &values, extent, "Values")
}

// ---- Surfer ----

/// A Surfer 6 grid, text (`DSAA`) or binary (`DSBB`): its rows run from
/// the south, so they are turned for the picture.
fn surfer(mut doc: Doc, b: &[u8]) -> Doc {
    /// Columns, rows, x range, y range, values from the south-west.
    type Grid = (usize, usize, (f64, f64), (f64, f64), Vec<f64>);
    let (cols, rows, x, y, mut values): Grid = if b.starts_with(b"DSBB") {
        let (Some(nx), Some(ny)) = (rd::u16(b, 4, true), rd::u16(b, 6, true)) else {
            return refused(doc, "the header ends early");
        };
        let f = |at: usize| rd::f64(b, at, true).unwrap_or(f64::NAN);
        let data = b.get(56..).unwrap_or_default();
        doc = doc.meta("encoding", "binary (DSBB)");
        (
            nx as usize,
            ny as usize,
            (f(8), f(16)),
            (f(24), f(32)),
            data.as_chunks::<4>().0.iter().map(|c| f64::from(f32::from_le_bytes(*c))).collect(),
        )
    } else {
        let text = String::from_utf8_lossy(b);
        let mut words = text.split_ascii_whitespace().skip(1);
        let mut next = || words.next().and_then(|w| w.parse::<f64>().ok());
        let (Some(nx), Some(ny), Some(x0), Some(x1), Some(y0), Some(y1), Some(_), Some(_)) =
            (next(), next(), next(), next(), next(), next(), next(), next())
        else {
            return refused(doc, "the header ends early");
        };
        doc = doc.meta("encoding", "text (DSAA)");
        let cells = (nx as usize).saturating_mul(ny as usize).min(CELL_CAP);
        (
            nx as usize,
            ny as usize,
            (x0, x1),
            (y0, y1),
            words.take(cells).map(|w| w.parse().unwrap_or(f64::NAN)).collect(),
        )
    };
    let cells = match cols.checked_mul(rows) {
        Some(n) if n > 0 && n <= CELL_CAP => n,
        _ => {
            return refused(
                doc.meta("grid", format!("{cols} × {rows} cells")),
                "the grid is empty or too large to draw",
            );
        }
    };
    if values.len() < cells {
        doc = doc.note(format!("the file ends after {} of its {cells} cells: the rest is drawn empty", values.len()));
    }
    values.resize(cells, f64::NAN);
    // Surfer blanks a cell with 1.70141e38.
    let top_down: Vec<f64> =
        values.chunks_exact(cols).rev().flatten().map(|v| if v.abs() >= 1.0e38 { f64::NAN } else { *v }).collect();
    doc = doc.meta("x", format!("{} … {}", num(x.0), num(x.1))).meta("y", format!("{} … {}", num(y.0), num(y.1)));
    // The stated edges are the outer nodes: half a cell lies beyond each.
    let (hx, hy) = ((x.1 - x.0) / (cols.max(2) - 1) as f64 / 2.0, (y.1 - y.0) / (rows.max(2) - 1) as f64 / 2.0);
    let extent = Extent { x: (x.0 - hx, x.1 + hx), y: (y.1 + hy, y.0 - hy), labels: ("x", "y") };
    relief(titled(doc, format!("{cols} × {rows}")), cols, rows, &top_down, Some(extent), "Values")
}

// ---- coordinate systems ----

/// One WKT node: `KEYWORD[arg, arg, CHILD[…]]`.
struct Wkt {
    key: String,
    /// The plain arguments: quoted names and numbers, as written.
    args: Vec<String>,
    kids: Vec<Wkt>,
}

/// The most nodes one coordinate system is read to, and how deep.
const WKT_NODES: usize = 2_000;
const WKT_DEPTH: usize = 24;

/// The node at `*i` of `s`; `None` when the text is no WKT there.
fn wkt_node(s: &[u8], i: &mut usize, depth: usize, budget: &mut usize) -> Option<Wkt> {
    let skip = |i: &mut usize| {
        while s.get(*i).is_some_and(u8::is_ascii_whitespace) {
            *i += 1;
        }
    };
    skip(i);
    let start = *i;
    while s.get(*i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
        *i += 1;
    }
    let key = String::from_utf8_lossy(&s[start..*i]).into_owned();
    skip(i);
    if key.is_empty() || !matches!(s.get(*i), Some(b'[' | b'(')) || depth > WKT_DEPTH || *budget == 0 {
        return None;
    }
    *budget -= 1;
    *i += 1;
    let mut node = Wkt { key, args: Vec::new(), kids: Vec::new() };
    loop {
        skip(i);
        match s.get(*i)? {
            b']' | b')' => {
                *i += 1;
                return Some(node);
            }
            b',' => *i += 1,
            b'"' => {
                let end = s[*i + 1..].iter().position(|c| *c == b'"')? + *i + 1;
                node.args.push(String::from_utf8_lossy(&s[*i + 1..end]).into_owned());
                *i = end + 1;
            }
            _ => {
                // A number or a bare word — or a child, when a bracket follows it.
                let at = *i;
                while s.get(*i).is_some_and(|c| !matches!(c, b',' | b']' | b')' | b'[' | b'(' | b'"')) {
                    *i += 1;
                }
                if matches!(s.get(*i), Some(b'[' | b'(')) {
                    *i = at;
                    node.kids.push(wkt_node(s, i, depth + 1, budget)?);
                } else if *i == at {
                    return None;
                } else {
                    node.args.push(String::from_utf8_lossy(&s[at..*i]).trim().to_string());
                }
            }
        }
    }
}

impl Wkt {
    /// The first node named one of `keys`, this one or below it.
    fn find(&self, keys: &[&str]) -> Option<&Wkt> {
        if keys.iter().any(|k| self.key.eq_ignore_ascii_case(k)) {
            return Some(self);
        }
        self.kids.iter().find_map(|k| k.find(keys))
    }

    fn name(&self) -> &str {
        self.args.first().map_or("", String::as_str)
    }

    fn tree(&self, depth: usize, out: &mut Vec<Node>) {
        out.push(Node::new(depth, self.key.clone(), self.args.join(", ")));
        for k in &self.kids {
            k.tree(depth + 1, out);
        }
    }
}

/// A coordinate system's name, and whether it is projected (metres on a
/// plane, not degrees).
pub(crate) fn crs_name(text: &str) -> Option<(String, bool)> {
    let root = wkt_node(text.as_bytes(), &mut 0, 0, &mut WKT_NODES.clone())?;
    let key = root.key.to_ascii_uppercase();
    (key.ends_with("CS") || key.ends_with("CRS")).then(|| (root.name().to_string(), key.starts_with("PROJ")))
}

/// A coordinate system in WKT: what it is called and built on, and its
/// whole definition as a tree.
fn prj(mut doc: Doc, text: &str) -> Doc {
    let Some(root) = wkt_node(text.as_bytes(), &mut 0, 0, &mut WKT_NODES.clone()) else {
        return refused(doc, "it is no coordinate system in WKT");
    };
    let projected = root.key.to_ascii_uppercase().starts_with("PROJ");
    doc = doc.meta("name", root.name()).meta("kind", if projected { "projected" } else { "geographic" });
    if let Some(n) = root.find(&["DATUM", "TRF"]) {
        doc = doc.meta("datum", n.name());
    }
    if let Some(n) = root.find(&["SPHEROID", "ELLIPSOID"]) {
        let (a, f) = (n.args.get(1).map_or("", String::as_str), n.args.get(2).map_or("", String::as_str));
        doc = doc.meta("ellipsoid", format!("{} (a = {a} m, 1/f = {f})", n.name()));
    }
    if let Some(n) = root.find(&["PROJECTION", "METHOD"]).filter(|_| projected) {
        doc = doc.meta("projection", n.name());
    }
    // The system's own unit is the last one at its top; an angle's lies deeper.
    if let Some(n) = root
        .kids
        .iter()
        .rev()
        .find(|k| ["UNIT", "LENGTHUNIT", "ANGLEUNIT"].iter().any(|u| k.key.eq_ignore_ascii_case(u)))
        .or_else(|| root.find(&["UNIT", "LENGTHUNIT", "ANGLEUNIT"]))
    {
        doc = doc.meta("unit", n.name());
    }
    if let Some(n) =
        root.kids.iter().find(|k| k.key.eq_ignore_ascii_case("AUTHORITY") || k.key.eq_ignore_ascii_case("ID"))
    {
        doc = doc.meta("code", n.args.join(":"));
    }
    let mut nodes = Vec::new();
    root.tree(0, &mut nodes);
    titled(doc, root.name().to_string()).body(Body::Tree { nodes })
}

// ---- world files ----

/// A world file: six numbers that place a picture's pixels on a map.
fn worldfile(mut doc: Doc, text: &str) -> Doc {
    let v: Vec<f64> = text.split_ascii_whitespace().take(7).map_while(|w| w.replace(',', ".").parse().ok()).collect();
    if v.len() != 6 || text.split_ascii_whitespace().count() != 6 {
        return refused(doc, "a world file is six numbers, one a line: this is not");
    }
    const MEANING: [&str; 6] = [
        "A: width of a pixel, in map units",
        "D: rotation about the y axis (0 when north is up)",
        "B: rotation about the x axis (0 when north is up)",
        "E: height of a pixel, in map units (negative: rows run south)",
        "C: x of the centre of the upper-left pixel",
        "F: y of the centre of the upper-left pixel",
    ];
    let rows = (0..6).map(|i| vec![(i + 1).to_string(), v[i].to_string(), MEANING[i].to_string()]).collect();
    doc = doc
        .meta("pixel size", format!("{} × {} map units", num(v[0].abs()), num(v[3].abs())))
        .meta("upper-left pixel centre", format!("{}, {}", v[4], v[5]))
        .meta(
            "rotation",
            if v[1] == 0.0 && v[2] == 0.0 {
                "none: north is up".to_string()
            } else {
                format!("{}, {}", num(v[1]), num(v[2]))
            },
        );
    doc.body(Body::Table {
        columns: vec!["line".into(), "value".into(), "meaning".into()],
        rows,
        total: 6,
        mono: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sci::lab::{id, meta, open, svg, table};

    const UTM: &str = r#"PROJCS["WGS 84 / UTM zone 33N",GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563,AUTHORITY["EPSG","7030"]],AUTHORITY["EPSG","6326"]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["central_meridian",15],PARAMETER["scale_factor",0.9996],UNIT["metre",1],AUTHORITY["EPSG","32633"]]"#;

    #[test]
    fn an_srtm_tile_is_shaded_relief_on_its_degree() {
        // A 3 × 3 tile: a ramp to the east, one void.
        let cells: [i16; 9] = [100, 200, 300, 110, i16::MIN, 310, 120, 220, 320];
        let bytes: Vec<u8> = cells.iter().flat_map(|c| c.to_be_bytes()).collect();
        let doc = open("N47E010.hgt", &bytes);
        assert_eq!(doc.format, "hgt");
        assert_eq!((meta(&doc, "grid"), meta(&doc, "values")), ("3 × 3 cells", "100 … 320"));
        assert_eq!(meta(&doc, "cells with no data"), "1 (11.1%)");
        assert_eq!(meta(&doc, "tile"), "47.00000° N, 10.00000° E … 48.00000° N, 11.00000° E");
        let svg = svg(&doc);
        assert!(
            svg.contains("longitude (°)") && svg.contains("Elevation (m): 100 … 320") && svg.contains(">10.4<"),
            "{svg}"
        );
        assert_eq!(hgt_corner("s33w071"), Some((-71.0, -33.0)));
        let doc = open("tile.hgt", &bytes);
        assert!(doc.notes.iter().any(|n| n.contains("does not say which tile")));
        assert!(matches!(open("N47E010.hgt", &bytes[..7]).body, Body::Unsupported { .. }));
    }

    #[test]
    fn an_ascii_grid_reads_its_header_and_rows() {
        let text = "ncols 4\nnrows 2\nxllcorner 10.0\nyllcorner 47.0\ncellsize 0.5\nNODATA_value -9999\n1 2 3 4\n5 -9999 7 8\n";
        let doc = open("dem.asc", text);
        assert_eq!(doc.format, "asciigrid");
        assert_eq!(
            (meta(&doc, "grid"), meta(&doc, "values"), meta(&doc, "cell size")),
            ("4 × 2 cells", "1 … 8", "0.5")
        );
        assert_eq!(meta(&doc, "cells with no data"), "1 (12.5%)");
        assert!(svg(&doc).contains("latitude (°)"));
        // A PGP block under the same extension stays one.
        assert_eq!(id("key.asc", "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nxsBN\n"), "pgp");
        let doc = open("cut.asc", "ncols 4\nnrows 2\nxllcenter 0\nyllcenter 0\ncellsize 100\n1 2 3\n");
        assert!(doc.notes.iter().any(|n| n.contains("after 3 of its 8 cells")));
        assert!(matches!(open("big.asc", "ncols 99999999\nnrows 99999999\n1 2").body, Body::Unsupported { .. }));
    }

    #[test]
    fn surfer_grids_read_text_and_binary_from_the_south() {
        let text = "DSAA\n3 2\n0 20\n0 10\n1 6\n1 2 3\n4 5 1.70141e38\n";
        let doc = open("field.grd", text);
        assert_eq!(doc.format, "surfer");
        assert_eq!((meta(&doc, "grid"), meta(&doc, "values"), meta(&doc, "x")), ("3 × 2 cells", "1 … 5", "0 … 20"));
        assert_eq!(meta(&doc, "cells with no data"), "1 (16.7%)");
        let mut b = b"DSBB".to_vec();
        b.extend(3u16.to_le_bytes());
        b.extend(2u16.to_le_bytes());
        for v in [0.0f64, 20.0, 0.0, 10.0, 1.0, 6.0] {
            b.extend(v.to_le_bytes());
        }
        for v in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
            b.extend(v.to_le_bytes());
        }
        let doc = open("field.bin", &b);
        assert_eq!(
            (doc.format.as_str(), meta(&doc, "values"), meta(&doc, "encoding")),
            ("surfer", "1 … 6", "binary (DSBB)")
        );
        assert!(matches!(open("cut.grd", "DSAA\n3").body, Body::Unsupported { .. }));
    }

    #[test]
    fn a_coordinate_system_says_what_it_is_built_on() {
        let doc = open("roads.prj", UTM);
        assert_eq!(doc.format, "prj");
        for (k, v) in [
            ("name", "WGS 84 / UTM zone 33N"),
            ("kind", "projected"),
            ("datum", "WGS_1984"),
            ("ellipsoid", "WGS 84 (a = 6378137 m, 1/f = 298.257223563)"),
            ("projection", "Transverse_Mercator"),
            ("unit", "metre"),
            ("code", "EPSG:32633"),
        ] {
            assert_eq!(meta(&doc, k), v);
        }
        let Body::Tree { nodes } = &doc.body else { panic!("a tree") };
        assert_eq!(nodes.len(), 13);
        assert_eq!((nodes[1].depth, nodes[1].label.as_str(), nodes[1].value.as_str()), (1, "GEOGCS", "WGS 84"));
        assert_eq!(crs_name(UTM), Some(("WGS 84 / UTM zone 33N".to_string(), true)));
        assert_eq!(crs_name(r#"GEOGCS["WGS 84",DATUM["WGS_1984"]]"#), Some(("WGS 84".to_string(), false)));
        assert_eq!(id("crs.txt", UTM), "prj");
        for bad in ["PROJCS[", "PROJCS[\"x\",", "", "[[[[", &"A[".repeat(100)] {
            assert_eq!(crs_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_world_file_explains_its_six_numbers() {
        let doc = open("photo.tfw", "0.5\n0.0\n0.0\n-0.5\n500000.25\n5400000.75\n");
        assert_eq!(doc.format, "worldfile");
        assert_eq!(meta(&doc, "pixel size"), "0.5 × 0.5 map units");
        assert_eq!(meta(&doc, "rotation"), "none: north is up");
        let (_, rows, total) = table(&doc);
        assert_eq!(total, 6);
        assert_eq!(rows[4][..2], ["5".to_string(), "500000.25".to_string()]);
        assert!(matches!(open("bad.tfw", "1\n2\nthree\n").body, Body::Unsupported { .. }));
    }
}
