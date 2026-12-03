//! Fonts: the name table, the units per em, glyph count and style.

use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::path::Path;

/// Read a font's tables and the names inside `name`.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("ttf").unwrap());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut doc = fmt.doc(path).meta("size", util::size(size));
    if bytes.len() < 12 {
        return Err("too short to be a font".into());
    }
    let tag = String::from_utf8_lossy(&bytes[0..4]).into_owned();
    if tag == "ttcf" {
        let count = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        doc = doc.meta("fonts in the collection", count.to_string());
        return Ok(doc.body(Body::Font { families: vec![], style: "collection".into(), glyphs: 0, upem: 0 }));
    }
    if tag == "wOFF" || tag == "wOF2" {
        // WOFF's header holds the flavor, then the table directory follows.
        let flavor = String::from_utf8_lossy(&bytes[4..8]).into_owned();
        doc = doc.meta("flavor", flavor);
    }
    let num_tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    doc = doc.meta("tables", num_tables.to_string());
    let mut tables: Vec<String> = Vec::new();
    let base = if tag == "wOFF" { 44 } else { 12 };
    for i in 0..num_tables.min(64) {
        let at = base + i * 16;
        if at + 4 > bytes.len() {
            break;
        }
        tables.push(String::from_utf8_lossy(&bytes[at..at + 4]).into_owned());
    }
    if !tables.is_empty() {
        doc = doc.meta("table tags", tables.join(" "));
    }
    // `head` gives unitsPerEm; `maxp` the glyph count; `name` the names.
    let mut upem = 0u16;
    let mut glyphs = 0u32;
    let mut families = Vec::new();
    let mut style = String::new();
    if let Some(offset) = table_offset(&bytes, num_tables, b"head", base) {
        if offset + 18 <= bytes.len() {
            upem = u16::from_be_bytes([bytes[offset + 18], bytes[offset + 19]]);
        }
    }
    if let Some(offset) = table_offset(&bytes, num_tables, b"maxp", base) {
        if offset + 6 <= bytes.len() {
            glyphs = u16::from_be_bytes([bytes[offset + 4], bytes[offset + 5]]) as u32;
        }
    }
    if let Some(offset) = table_offset(&bytes, num_tables, b"name", base) {
        if let Some(names) = name_table(&bytes, offset) {
            families = names.0;
            style = names.1;
        }
    }
    let summary =
        if families.is_empty() { fmt.label().to_string() } else { format!("{} · {}", families.join(", "), style) };
    let mut d = doc.summary(summary).body(Body::Font { families, style: style.clone(), glyphs, upem });
    if upem == 0 {
        d = d.note("the font's `head` table was not found: it may be a PostScript or a broken file");
    }
    Ok(d)
}

fn table_offset(bytes: &[u8], tables: usize, want: &[u8; 4], base: usize) -> Option<usize> {
    for i in 0..tables.min(64) {
        let at = base + i * 16;
        if at + 16 > bytes.len() {
            return None;
        }
        if &bytes[at..at + 4] == want {
            return Some(u32::from_be_bytes([bytes[at + 8], bytes[at + 9], bytes[at + 10], bytes[at + 11]]) as usize);
        }
    }
    None
}

/// The family (name id 1) and subfamily (id 2) names from the `name` table.
fn name_table(bytes: &[u8], at: usize) -> Option<(Vec<String>, String)> {
    if at + 6 > bytes.len() {
        return None;
    }
    let count = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
    let strings_at = at + u16::from_be_bytes([bytes[at + 4], bytes[at + 5]]) as usize;
    let mut families = Vec::new();
    let mut style = String::new();
    for i in 0..count {
        let rec = at + 6 + i * 12;
        if rec + 12 > bytes.len() {
            break;
        }
        let platform = u16::from_be_bytes([bytes[rec], bytes[rec + 1]]);
        let name_id = u16::from_be_bytes([bytes[rec + 6], bytes[rec + 7]]);
        let len = u16::from_be_bytes([bytes[rec + 8], bytes[rec + 9]]) as usize;
        let off = u16::from_be_bytes([bytes[rec + 10], bytes[rec + 11]]) as usize;
        let start = strings_at + off;
        if start + len > bytes.len() || len > 512 {
            continue;
        }
        let raw = &bytes[start..start + len];
        let text = if platform == 0 || platform == 3 {
            let mut s = String::new();
            for c in raw.chunks_exact(2) {
                s.push(char::from_u32(u16::from_be_bytes([c[0], c[1]]) as u32).unwrap_or('?'));
            }
            s
        } else {
            String::from_utf8_lossy(raw).into_owned()
        };
        match name_id {
            1 if !families.contains(&text) => families.push(text),
            2 if style.is_empty() => style = text,
            _ => {}
        }
    }
    Some((families, style))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_non_font_fails_kindly() {
        let d = std::env::temp_dir().join(format!("view-font-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.ttf");
        std::fs::write(&p, b"not a font at all").unwrap();
        // The tag is unknown, so it reads as a broken TrueType: a doc, not an Err.
        let doc = read(&p, Some("ttf")).unwrap();
        assert!(doc.notes.iter().any(|n| n.contains("head")), "{:?}", doc.notes);
    }
}
