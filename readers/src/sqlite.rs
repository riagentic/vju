//! SQLite databases: tables, their schemas and row counts, read directly
//! from the file (no link to libsqlite3: the header and the schema table
//! are what a viewer needs).

use crate::registry;
use crate::schema::{Body, Doc, Entry};
use crate::util;
use std::path::Path;

/// Read a database's tables and views.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("sqlite").unwrap());
    let bytes = crate::read_file(path)?;
    if !bytes.starts_with(b"SQLite format 3\x00") {
        return Err("not a SQLite database: its header is missing".into());
    }
    // The 100-byte header holds every field below: a file cut inside it is
    // named, never indexed past its end.
    let head = bytes.get(..100).ok_or("its header is cut: the database is shorter than 100 bytes")?;
    let page_size = match u16::from_be_bytes([head[16], head[17]]) {
        1 => 65536,
        n if n.is_power_of_two() => n as usize,
        _ => return Err("its header has no valid page size".into()),
    };
    let write_version = head[18];
    let read_version = head[19];
    let change_counter = u32::from_be_bytes([head[24], head[25], head[26], head[27]]);
    let pages = u32::from_be_bytes([head[28], head[29], head[30], head[31]]);
    let user_version = u32::from_be_bytes([head[60], head[61], head[62], head[63]]);
    let encoding = match u32::from_be_bytes([head[56], head[57], head[58], head[59]]) as u16 {
        1 => "UTF-8",
        2 => "UTF-16 LE",
        3 => "UTF-16 BE",
        _ => "—",
    };
    let mut doc = fmt
        .doc(path)
        .meta("size", util::size(bytes.len() as u64))
        .meta("page size", page_size.to_string())
        .meta("pages", pages.to_string())
        .meta("journal mode", if write_version == 2 { "WAL (write ahead log)" } else { "rollback journal" })
        .meta("schema version", change_counter.to_string())
        .meta("user version", user_version.to_string())
        .meta("encoding", encoding);
    if read_version != write_version {
        doc = doc.note("the read and write versions differ: the file may be a copy of a WAL database");
    }
    let objects = schema(&bytes, page_size);
    let tables: Vec<Entry> = objects
        .iter()
        .map(|(kind, name, sql, root)| {
            let count =
                if kind == "table" && !name.starts_with("sqlite_") { count_rows(&bytes, page_size, *root) } else { 0 };
            Entry {
                name: format!("{kind}  {name}"),
                size: count,
                packed: 0,
                method: "rows".into(),
                note: sql.chars().take(300).collect(),
            }
        })
        .collect();
    let n_tables = objects.iter().filter(|(k, ..)| *k == "table").count();
    let n_views = objects.iter().filter(|(k, ..)| *k == "view").count();
    Ok(doc
        .summary(format!(
            "{} · {} · {}",
            fmt.label(),
            util::counted(n_tables, "table", "tables"),
            util::counted(n_views, "view", "views")
        ))
        .body(Body::Archive { entries: tables, peek: None }))
}

/// Every `sqlite_schema` row: its kind, name and SQL, in creation order.
fn schema(bytes: &[u8], page_size: usize) -> Vec<(String, String, String, usize)> {
    let mut out = Vec::new();
    // The schema's root is page 1, whose first bytes after the 100-byte
    // header are the `sqlite_schema` table's b-tree page (a leaf, in every
    // database small enough to read here).
    let at = 100usize;
    let _ = page_size;
    if at + 8 > bytes.len() || !matches!(bytes[at], 0x0d | 0x05 | 0x0a) {
        return out;
    }
    let rows = u16::from_be_bytes([bytes[at + 3], bytes[at + 4]]) as usize;
    let header = if bytes[at] == 0x05 { 12 } else { 8 };
    let mut cell_at = at + header;
    for _ in 0..rows {
        if cell_at + 2 > bytes.len() {
            break;
        }
        let ptr = u16::from_be_bytes([bytes[cell_at], bytes[cell_at + 1]]) as usize;
        if ptr >= bytes.len() {
            break;
        }
        if let Some((k, n, sql, root)) = schema_row(bytes, ptr) {
            out.push((k.to_string(), n, sql, root));
        }
        cell_at += 2;
    }
    out
}

/// One schema row: `(type, name, sql)` from a serial-type record.
fn schema_row(bytes: &[u8], at: usize) -> Option<(&'static str, String, String, usize)> {
    // A table leaf cell: varint payload length, varint rowid, then the record.
    let (len, used) = varint(bytes, at)?;
    let start = at + used + 1; // + rowid (small in every schema row)
    let end = (start + len).min(bytes.len());
    let rec = &bytes[start..end];
    let (hdr_len, hdr_used) = varint(rec, 0)?;
    let mut kinds = Vec::new();
    let mut p = hdr_used;
    while p < hdr_len {
        let (s, n) = varint(rec, p)?;
        kinds.push(s);
        p += n;
    }
    let mut values: Vec<String> = Vec::new();
    let mut v = hdr_len;
    for s in kinds {
        let (n, size) = serial(s as u64)?;
        if v + n > rec.len() {
            return None;
        }
        let raw = &rec[v..v + n];
        values.push(match size {
            Size::Int => match n {
                1 => (raw[0] as i8).to_string(),
                2 => i16::from_be_bytes([raw[0], raw[1]]).to_string(),
                3 | 4 | 6 | 8 => int_be(raw).to_string(),
                _ => String::new(),
            },
            Size::Text => String::from_utf8_lossy(raw).into_owned(),
            Size::Null => String::new(),
            Size::Real => "real".into(),
            Size::Blob => format!("{} bytes", n),
        });
        v += n;
    }
    let kind = match values.first().map(String::as_str) {
        Some("table") => "table",
        Some("view") => "view",
        Some("index") => "index",
        Some("trigger") => "trigger",
        _ => return None,
    };
    let root = values.get(3).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    Some((kind, values.get(1).cloned().unwrap_or_default(), values.get(4).cloned().unwrap_or_default(), root))
}

fn int_be(raw: &[u8]) -> i64 {
    match raw.len() {
        1 => raw[0] as i64,
        2 => i16::from_be_bytes([raw[0], raw[1]]) as i64,
        3 => (raw[0] as i64) << 16 | (raw[1] as i64) << 8 | raw[2] as i64,
        4 => i32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]) as i64,
        6 => {
            (raw[0] as i64) << 40
                | (raw[1] as i64) << 32
                | (raw[2] as i64) << 24
                | (raw[3] as i64) << 16
                | (raw[4] as i64) << 8
                | raw[5] as i64
        }
        8 => i64::from_be_bytes([raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7]]),
        _ => 0,
    }
}

enum Size {
    Null,
    Int,
    Real,
    Text,
    Blob,
}

fn serial(s: u64) -> Option<(usize, Size)> {
    Some(match s {
        0 => (0, Size::Null),
        1 => (1, Size::Int),
        2 => (2, Size::Int),
        3 => (3, Size::Int),
        4 => (4, Size::Int),
        5 => (6, Size::Int),
        6 => (8, Size::Int),
        7 => (8, Size::Real),
        8 => (0, Size::Int),
        9 => (0, Size::Int),
        // 12 and up: `(s - 12) / 2` bytes; odd is text, even is a blob.
        n if n >= 12 => (((n - 12) / 2) as usize, if n % 2 == 0 { Size::Blob } else { Size::Text }),
        _ => return None,
    })
}

fn varint(b: &[u8], at: usize) -> Option<(usize, usize)> {
    let mut v = 0usize;
    for i in 0..9 {
        let byte = *b.get(at + i)?;
        if i == 8 {
            return Some((v << 8 | byte as usize, 9));
        }
        v = v << 7 | (byte & 0x7f) as usize;
        if byte & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

/// A table's rows: every leaf cell under its b-tree's root. An interior
/// page names its children instead of holding rows, so the walk follows
/// those (a viewer's count, not a query).
fn count_rows(bytes: &[u8], page_size: usize, root: usize) -> u64 {
    let mut total = 0u64;
    let mut todo = vec![root];
    // A broken file can point at the same page twice: each is walked once.
    let mut seen = std::collections::HashSet::new();
    while let Some(page) = todo.pop() {
        if page == 0 || !seen.insert(page) {
            continue;
        }
        let Some((leaf, cells, kids)) = btree_page(bytes, page_size, page) else { continue };
        if leaf {
            total += cells as u64;
        }
        todo.extend(kids);
    }
    total
}

/// One b-tree page: `(is_leaf, its cells, its children)`. Page 1 starts
/// after the 100-byte file header; every other page at `(n - 1) * size`.
fn btree_page(bytes: &[u8], page_size: usize, page: usize) -> Option<(bool, usize, Vec<usize>)> {
    let at = if page == 1 { 100 } else { (page - 1) * page_size };
    let head = bytes.get(at..at + 12)?;
    let leaf = match head[0] {
        0x0d => true,
        0x02 | 0x05 => false,
        _ => return None,
    };
    let cells = u16::from_be_bytes([head[3], head[4]]) as usize;
    if leaf {
        return Some((true, cells, Vec::new()));
    }
    let mut kids = Vec::with_capacity(cells + 1);
    for i in 0..cells {
        // A page's cell pointers are 2-byte offsets, in the page itself.
        let cell_at = at + 12 + i * 2;
        let ptr = at + u16::from_be_bytes([*bytes.get(cell_at)?, *bytes.get(cell_at + 1)?]) as usize;
        let child =
            u32::from_be_bytes([*bytes.get(ptr)?, *bytes.get(ptr + 1)?, *bytes.get(ptr + 2)?, *bytes.get(ptr + 3)?])
                as usize;
        kids.push(child);
    }
    let right = u32::from_be_bytes([head[8], head[9], head[10], head[11]]) as usize;
    kids.push(right);
    Some((false, 0, kids))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_cut_before_its_fields_is_named_not_indexed_past() {
        let p = crate::scratch::file("cut.sqlite", b"SQLite format 3\x00");
        let e = read(&p, Some("sqlite")).unwrap_err();
        assert!(e.contains("header is cut"), "{e}");
    }

    #[test]
    fn a_header_with_no_page_size_is_refused() {
        let mut b = b"SQLite format 3\x00".to_vec();
        b.resize(100, 0);
        let p = crate::scratch::file("zero.sqlite", &b);
        let e = read(&p, Some("sqlite")).unwrap_err();
        assert!(e.contains("page size"), "{e}");
    }
}
