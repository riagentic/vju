//! How the formats of `geo_bin.rs` and `geo_grid.rs` are told from
//! their content.

use super::{Hit, starts};
use crate::plot::rd;

/// By signature: the file's first bytes.
pub fn magic(head: &[u8]) -> Option<Hit> {
    // FIT: the header's own size, then `.FIT` at 8.
    if matches!(head.first(), Some(12 | 14)) && starts(head, 8, b".FIT") {
        return Some(("fit", "FIT header"));
    }
    if starts(head, 0, b"PMTiles\x03") {
        return Some(("pmtiles", "PMTiles header"));
    }
    if starts(head, 0, b"LASF") && rd::u16(head, 94, true).is_none_or(|n| n >= 227) {
        return Some(("las", "LAS header"));
    }
    // An OSM PBF opens with a small blob header naming `OSMHeader`.
    if rd::u32(head, 0, false).is_some_and(|n| (10..65536).contains(&n)) && starts(head, 4, b"\x0a\x09OSMHeader") {
        return Some(("osmpbf", "OSM PBF header blob"));
    }
    if starts(head, 0, b"DSBB") {
        return Some(("surfer", "Surfer binary grid header"));
    }
    // WKB has no signature: a byte order, a geometry type, and bytes
    // that are whole geometries to the file's end.
    if matches!(head.first(), Some(0 | 1)) && (9..1 << 20).contains(&head.len()) {
        let kind = rd::u32(head, 1, head[0] == 1).unwrap_or(0) & 0x1fff_ffff;
        if matches!(kind % 1000, 1..=7) && kind < 4000 {
            let (_, n, used) = crate::geo_bin::wkb_read(head);
            if n > 0 && used == head.len() {
                return Some(("wkb", "WKB geometries to the file's end"));
            }
        }
    }
    None
}

/// An XML document, by its root element's local name.
pub fn xml(_root: &str, _text: &str) -> Option<Hit> {
    None
}

/// A JSON document's first 64 KB.
pub fn json(_text: &str) -> Option<Hit> {
    None
}

/// A ZIP, by its members' names.
pub fn zip(_names: &[&str]) -> Option<Hit> {
    None
}

/// Plain text (its first 64 KB, leading white space trimmed). `true`
/// marks a weak lead, one a named text format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    let first = text.lines().next()?.trim();
    let lower = first.get(..first.len().min(40)).unwrap_or("").to_ascii_lowercase();
    // An ESRI grid: `ncols 4` then `nrows 3`.
    let number_after = |l: &str, key: &str| l.strip_prefix(key).is_some_and(|r| r.trim().parse::<u32>().is_ok());
    if number_after(&lower, "ncols")
        && text.lines().nth(1).is_some_and(|l| number_after(&l.trim().to_ascii_lowercase(), "nrows"))
    {
        return Some((("asciigrid", "an ESRI ASCII grid header"), false));
    }
    if first == "DSAA" {
        return Some((("surfer", "Surfer ASCII grid header"), false));
    }
    // A coordinate system as WKT: its root keyword, then a quoted name.
    if ["PROJCS[", "GEOGCS[", "PROJCRS[", "GEOGCRS[", "GEODCRS[", "COMPD_CS[", "COMPOUNDCRS[", "LOCAL_CS[", "BOUNDCRS["]
        .iter()
        .any(|k| first.to_ascii_uppercase().replace(' ', "").starts_with(k))
    {
        return Some((("prj", "a coordinate system in WKT"), false));
    }
    // Hex WKB: a byte order, a geometry type, nothing but hex digits.
    if first.len() >= 18
        && first.len() % 2 == 0
        && (first.starts_with("01") || first.starts_with("00"))
        && first.bytes().all(|c| c.is_ascii_hexdigit())
        && text.trim().lines().count() == 1
        && crate::geo_bin::unhex(first.as_bytes()).is_some_and(|b| crate::geo_bin::wkb_read(&b).1 > 0)
    {
        return Some((("wkb", "a WKB geometry in hex"), false));
    }
    // A world file: six numbers, a pixel's width first and its height,
    // counted downwards, fourth.
    let rows: Vec<Option<f64>> = text.trim_end().lines().take(7).map(|l| l.trim().parse().ok()).collect();
    if let [Some(x), Some(_), Some(_), Some(y), Some(_), Some(_)] = rows[..]
        && x > 0.0
        && y < 0.0
    {
        return Some((("worldfile", "six numbers that place a picture"), true));
    }
    None
}
