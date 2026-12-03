//! Tables: CSV, TSV and pipe-separated files with real quoting, a header
//! guessed when there is one, and a cell count that says what it costs.

use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::path::Path;

/// The most rows one table sends.
const ROW_CAP: usize = 20_000;

/// Read a delimited table. The delimiter follows the format; the first
/// row is a header when it alone is all text over numeric columns.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let id = crate::format_of(path, format);
    let doc = registry::by_id(&id).unwrap_or_else(|| registry::by_id("csv").unwrap()).for_file(
        path.to_string_lossy().into_owned(),
        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        bytes.len() as u64,
    );
    core(&doc, &id, &bytes)
}

/// The table reader's own work, for bytes in hand.
pub fn core(doc: &Doc, id: &str, bytes: &[u8]) -> Result<Doc, String> {
    let fmt = registry::by_id(id).unwrap_or_else(|| registry::by_id("csv").unwrap());
    let delim = match id {
        "tsv" => b'\t',
        "psv" => b'|',
        _ => b',',
    };
    let (text, encoding) = util::decode(bytes);
    let mut rows = parse(&text, delim);
    if rows.is_empty() {
        return Ok(doc.clone().note("the file holds no rows").summary(format!("{} · empty", fmt.label())));
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let total = rows.len();
    rows.truncate(ROW_CAP);
    let ragged = rows.iter().filter(|r| r.len() != width).count();
    let header = looks_like_header(&rows);
    let columns: Vec<String> = if header {
        (0..width).map(|i| rows[0].get(i).cloned().unwrap_or_default()).collect()
    } else {
        (0..width).map(|i| format!("col {}", i + 1)).collect()
    };
    let body_rows: Vec<Vec<String>> = if header { rows.into_iter().skip(1).collect() } else { rows };
    let mut doc = doc
        .clone()
        .meta("size", util::size(bytes.len() as u64))
        .meta("encoding", encoding)
        .meta("columns", width.to_string())
        .meta("rows", (total - usize::from(header)).to_string())
        .meta("header", if header { "first row" } else { "none (columns numbered)" });
    if ragged > 0 {
        doc = doc.note(format!("{ragged} rows have fewer than {width} columns"));
    }
    if total > ROW_CAP {
        doc = doc.note(format!("more than {ROW_CAP} rows: only the first are shown"));
    }
    Ok(doc
        .summary(format!("{} · {} rows × {width} columns", fmt.label(), total - usize::from(header)))
        .body(Body::Table { columns, rows: body_rows, total: total - usize::from(header), mono: id != "csv" }))
}

/// Split `text` into rows on `delim`, honouring `"…"` quotes (a doubled
/// quote inside one is a quote) and both line endings.
pub fn parse(text: &str, delim: u8) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    quoted = false;
                }
            } else {
                cell.push(c);
            }
            continue;
        }
        match c {
            '"' if cell.is_empty() => quoted = true,
            '\n' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            _ if c as u32 == delim as u32 => {
                row.push(std::mem::take(&mut cell));
            }
            _ => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    // A trailing empty line is not a row.
    while rows.last().is_some_and(|r| r.len() == 1 && r[0].is_empty()) {
        rows.pop();
    }
    rows
}

/// Is the first row all words over columns that are mostly numbers?
pub fn looks_like_header(rows: &[Vec<String>]) -> bool {
    let Some((first, rest)) = rows.split_first() else { return false };
    if rest.is_empty() {
        return false;
    }
    let named = first.iter().all(|c| !c.trim().is_empty() && c.parse::<f64>().is_err());
    let sample = &rest[..rest.len().min(20)];
    let numeric_columns = (0..first.len())
        .filter(|i| {
            let seen: Vec<&String> = sample.iter().filter_map(|r| r.get(*i)).filter(|c| !c.trim().is_empty()).collect();
            !seen.is_empty() && seen.iter().all(|c| c.parse::<f64>().is_ok())
        })
        .count();
    named && numeric_columns * 2 >= first.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, s: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("view-table-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(name);
        std::fs::write(&p, s).unwrap();
        p
    }

    #[test]
    fn quotes_hold_delimiters_and_newlines() {
        let rows = parse("a,\"b, c\",\"d\n\"\"e\"\n1,2,3\n", b',');
        assert_eq!(rows, vec![vec!["a", "b, c", "d\n\"e"], vec!["1", "2", "3"]]);
    }

    #[test]
    fn crlf_and_lf_are_the_same_table() {
        assert_eq!(parse("a,b\r\n1,2\r\n", b','), parse("a,b\n1,2\n", b','));
    }

    #[test]
    fn a_header_is_guessed_from_numeric_columns() {
        assert!(looks_like_header(&parse("name,age\nada,36\nbo,7\n", b',')));
        assert!(!looks_like_header(&parse("1,2\n3,4\n", b',')));
    }

    #[test]
    fn a_tsv_reads_by_tabs() {
        let p = temp("a.tsv", "a\tb\n1\t2\n");
        let doc = read(&p, Some("tsv")).unwrap();
        let Body::Table { columns, rows, total, .. } = doc.body else { panic!("not a table") };
        assert_eq!(columns, ["a", "b"]);
        assert_eq!(rows, vec![vec!["1", "2"]]);
        assert_eq!(total, 1);
    }

    #[test]
    fn a_ragged_file_is_read_and_noted() {
        let p = temp("r.csv", "a,b,c\n1,2\n");
        let doc = read(&p, Some("csv")).unwrap();
        assert!(doc.notes.iter().any(|n| n.contains("fewer")), "{:?}", doc.notes);
    }
}
