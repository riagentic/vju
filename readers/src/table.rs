//! Tables: CSV, TSV, pipe- and semicolon-separated files with real
//! quoting, the delimiter the rows agree on, a header guessed when there
//! is one, and a cell count that says what it costs.

use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::path::Path;

/// The most rows one table sends.
const ROW_CAP: usize = 20_000;

/// The most of a big table file the reader parses: past it, the head is
/// cut on a line boundary, so the work stays bounded however large the
/// file grows — and every row parsed is whole.
const TABLE_HEAD: usize = 16 * 1024 * 1024;

/// Rows kept while parsing: one past [`ROW_CAP`], enough to know there are
/// more without holding the file's rows in memory.
const KEEP: usize = ROW_CAP + 1;

/// Read a delimited table. The delimiter is the one its rows agree on
/// ([`delimiter`]); the first row is a header when it alone is all text
/// over numeric columns.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    // The pack's own tables (statistics files, catalogs, columnar data…).
    if let Some(doc) = crate::dkit::read(path, &crate::format_of(path, format)) {
        return doc;
    }
    let size = doc_size(path);
    let bytes = if size > TABLE_HEAD as u64 { head_lines(path, size)? } else { crate::read_file(path)? };
    let id = crate::format_of(path, format);
    let doc = registry::by_id(&id).unwrap_or_else(|| registry::by_id("csv").unwrap()).for_file(
        path.to_string_lossy().into_owned(),
        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        size,
    );
    core(&doc, &id, &bytes, size)
}

/// A closer look at what the core named `id`: a table behind a byte
/// order mark, which the core calls plain text.
pub fn refine(id: &str, head: &[u8]) -> Option<crate::sig::Hit> {
    let bom = [&b"\xef\xbb\xbf"[..], b"\xff\xfe", b"\xfe\xff"].iter().any(|b| head.starts_with(b));
    if id != "txt" || !bom {
        return None;
    }
    // Whole code units of the first 64 KB, and whole lines of them.
    let (text, _) = util::decode(&head[..head.len().min(64 * 1024) & !1]);
    let whole = if head.len() > 64 * 1024 { &text[..text.rfind('\n')?] } else { &text[..] };
    let lines: Vec<&str> = whole.lines().filter(|l| !l.trim().is_empty()).take(10).collect();
    if lines.len() < 3 {
        return None;
    }
    // Every line splits the same way, and its first cell is not empty
    // (a tab that indents is no delimiter).
    let agree = |d: char| {
        let count = |l: &str| l.split('"').step_by(2).map(|part| part.matches(d).count()).sum::<usize>();
        let n = count(lines[0]);
        n > 0 && lines.iter().all(|l| count(l) == n && !l.starts_with(d))
    };
    if agree(',') {
        Some(("csv", "comma-separated rows behind a byte order mark"))
    } else if agree('\t') {
        Some(("tsv", "tab-separated rows behind a byte order mark"))
    } else {
        None
    }
}

/// The head of a big table file, cut on a line boundary so no row is
/// parsed half-made. A UTF-16 file's lines end in two bytes; in UTF-8 or
/// 8-bit one byte is enough (`\n` is never part of a multibyte UTF-8
/// character), and the scan keeps to whole code units either way.
fn head_lines(path: &Path, size: u64) -> Result<Vec<u8>, String> {
    let mut head = util::head(path, size, TABLE_HEAD)?;
    let (start, pat): (usize, &[u8]) = if head.starts_with(b"\xff\xfe") {
        (2, b"\n\x00")
    } else if head.starts_with(b"\xfe\xff") {
        (2, b"\x00\n")
    } else {
        (0, b"\n")
    };
    let mut at = None;
    let mut p = start;
    while p + pat.len() <= head.len() {
        if &head[p..p + pat.len()] == pat {
            at = Some(p);
        }
        p += pat.len();
    }
    if let Some(p) = at {
        head.truncate(p + pat.len());
    }
    Ok(head)
}

/// The table reader's own work, for bytes in hand: `size` is the file's
/// true size, which `bytes` may only be the head of.
pub fn core(doc: &Doc, id: &str, bytes: &[u8], size: u64) -> Result<Doc, String> {
    if let Some(doc) = crate::dkit::read_bytes(doc, id, bytes) {
        return doc;
    }
    let fmt = registry::by_id(id).unwrap_or_else(|| registry::by_id("csv").unwrap());
    let (text, encoding) = util::decode(bytes);
    let delim = delimiter(id, &text);
    let Parsed { mut rows, total, width, open, partial } = parse_with(&text, delim);
    let cut = size > bytes.len() as u64;
    // The cut can end inside a quoted field: its half-made last row is no
    // row the file holds, and is not shown.
    if open && partial && cut {
        rows.pop();
    }
    if rows.is_empty() {
        let mut doc = doc.clone().note("the file holds no rows");
        if cut {
            doc = doc.note(cut_note());
        }
        return Ok(doc.summary(format!("{} · empty", fmt.label())));
    }
    rows.truncate(ROW_CAP);
    let header = looks_like_header(&rows);
    // The width most rows have is the table's; the others are ragged.
    let mut widths = std::collections::HashMap::new();
    for r in &rows {
        *widths.entry(r.len()).or_insert(0usize) += 1;
    }
    let usual =
        if header { rows[0].len() } else { widths.iter().max_by_key(|(w, n)| (**n, **w)).map_or(width, |(w, _)| *w) };
    let (short, long) =
        (rows.iter().filter(|r| r.len() < usual).count(), rows.iter().filter(|r| r.len() > usual).count());
    // A column past the header's last has no name of its own.
    let numbered = |i: usize| format!("col {}", i + 1);
    let columns: Vec<String> = if header {
        (0..width)
            .map(|i| rows[0].get(i).filter(|c| !c.trim().is_empty()).cloned().unwrap_or_else(|| numbered(i)))
            .collect()
    } else {
        (0..width).map(numbered).collect()
    };
    // Past the head the rows are not counted: their number is the head's
    // rate over the file's size, and is said to be an estimate.
    let read = total - usize::from(header);
    let total = if cut {
        (total as u128 * u128::from(size) / bytes.len().max(1) as u128) as usize - usize::from(header)
    } else {
        read
    };
    let count = if cut { format!("about {total} rows (estimated)") } else { util::counted(total, "row", "rows") };
    let body_rows: Vec<Vec<String>> = if header { rows.into_iter().skip(1).collect() } else { rows };
    let mut doc = doc
        .clone()
        .meta("size", util::size(size))
        .meta("encoding", if encoding == "8-bit" { "8-bit (not UTF-8: each byte read as Latin-1)" } else { encoding })
        .meta("delimiter", delimiter_name(delim))
        .meta("columns", width.to_string())
        .meta(
            "rows",
            if cut {
                format!("about {total} (estimated from the {read} in the first part)")
            } else {
                total.to_string()
            },
        )
        .meta("header", if header { "first row" } else { "none (columns numbered)" });
    for (n, what) in [(short, "fewer"), (long, "more")] {
        if n > 0 {
            doc = doc.note(format!(
                "{} {} {what} than {}",
                util::counted(n, "row", "rows"),
                if n == 1 { "has" } else { "have" },
                util::counted(usual, "column", "columns")
            ));
        }
    }
    if cut {
        doc = doc.note(cut_note());
    }
    if read > ROW_CAP {
        doc = doc.note(format!("more than {ROW_CAP} rows: only the first are shown"));
    }
    Ok(doc
        .summary(format!("{} · {count} × {}", fmt.label(), util::counted(width, "column", "columns")))
        .body(Body::Table { columns, rows: body_rows, total, mono: id != "csv" }))
}

/// The delimiter of `text`: a TSV's is its tab; any other table's is the
/// candidate most of its first lines agree on — a spreadsheet's `;` export
/// (where the comma is the decimal mark) is named `.csv` as often as a `,`
/// one. The format's own delimiter wins a tie, and stands when no
/// candidate splits the first line at all.
fn delimiter(id: &str, text: &str) -> u8 {
    let own = match id {
        "tsv" => return b'\t',
        "psv" => b'|',
        _ => b',',
    };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).take(10).collect();
    let Some(first) = lines.first() else { return own };
    // Delimiters outside quotes: a quoted `a, b` is one cell.
    let count = |line: &str, d: u8| {
        let mut quoted = false;
        line.bytes().filter(|b| (*b == b'"').then(|| quoted = !quoted).is_none() && !quoted && *b == d).count()
    };
    let mut best = (0, 0, own);
    for d in [own, b',', b';', b'\t', b'|'] {
        let n = count(first, d);
        let agree = lines.iter().filter(|l| count(l, d) == n).count();
        if n > 0 && (agree, n) > (best.0, best.1) {
            best = (agree, n, d);
        }
    }
    best.2
}

fn delimiter_name(d: u8) -> &'static str {
    match d {
        b'\t' => "tab",
        b';' => "semicolon",
        b'|' => "pipe",
        _ => "comma",
    }
}

/// What a parse produced: the rows it kept (at most [`KEEP`]), how many
/// rows the text holds, its widest row, and how the text ended — an
/// unterminated quote leaves a half-made last row (`open`, and `partial`
/// when that row is among the kept ones).
struct Parsed {
    rows: Vec<Vec<String>>,
    total: usize,
    width: usize,
    open: bool,
    partial: bool,
}

/// Split `text` into rows on `delim`, honouring `"…"` quotes (a doubled
/// quote inside one is a quote) and both line endings.
pub fn parse(text: &str, delim: u8) -> Vec<Vec<String>> {
    parse_with(text, delim).rows
}

/// The parse behind [`parse`]: it keeps at most [`KEEP`] rows and counts
/// the rest, so a huge file's row count is exact without its rows in
/// memory.
fn parse_with(text: &str, delim: u8) -> Parsed {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut extra = 0usize;
    let mut width = 0usize;
    let mut partial = false;
    // A completed row: its last cell joins it; the row is kept while the
    // window has room, counted past it.
    macro_rules! finish_row {
        () => {{
            row.push(std::mem::take(&mut cell));
            width = width.max(row.len());
            if rows.len() < KEEP {
                rows.push(std::mem::take(&mut row));
            } else {
                extra += 1;
                row.clear();
            }
        }};
    }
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
            '\n' => finish_row!(),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                finish_row!();
            }
            _ if c as u32 == delim as u32 => {
                row.push(std::mem::take(&mut cell));
            }
            _ => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        partial = rows.len() < KEEP;
        finish_row!();
    }
    // A trailing empty line is not a row. With rows counted past the
    // window, the kept window's end is mid-file, so nothing is popped.
    if extra == 0 {
        while rows.last().is_some_and(|r| r.len() == 1 && r[0].is_empty()) {
            rows.pop();
        }
    }
    let total = rows.len() + extra;
    Parsed { rows, total, width, open: quoted, partial }
}

/// Is the first row a header: all distinct words, over at least one
/// column of numbers? (A table of words alone has no tell: its columns
/// are numbered.)
pub fn looks_like_header(rows: &[Vec<String>]) -> bool {
    let Some((first, rest)) = rows.split_first() else { return false };
    if rest.is_empty() {
        return false;
    }
    // A decimal comma (`1,5`) is a number where `;` delimits.
    let number = |c: &str| c.trim().replace(',', ".").parse::<f64>().is_ok();
    let named = first.iter().enumerate().all(|(i, c)| !c.trim().is_empty() && !number(c) && !first[..i].contains(c));
    let sample = &rest[..rest.len().min(20)];
    named
        && (0..first.len()).any(|i| {
            let mut seen = sample.iter().filter_map(|r| r.get(i)).filter(|c| !c.trim().is_empty()).peekable();
            seen.peek().is_some() && seen.all(|c| number(c))
        })
}

fn doc_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// The note a head cut adds: the file's size says why the rows stop.
fn cut_note() -> String {
    format!("the file is larger than {} MB: only the first part is parsed", TABLE_HEAD / (1024 * 1024))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, s: impl AsRef<[u8]>) -> crate::scratch::File {
        crate::scratch::file(name, s)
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
        // One numeric column among words is tell enough; none is not.
        assert!(looks_like_header(&parse("name,age,city\nada,36,London\n", b',')));
        assert!(!looks_like_header(&parse("ada,London\nbo,Paris\n", b',')));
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

    /// A `;` export named `.csv`, a `.ssv`, a tab table named `.csv`: the
    /// rows say their delimiter; a quoted comma is no vote, and a file
    /// with no delimiter at all keeps its format's own.
    #[test]
    fn the_delimiter_is_the_one_the_rows_agree_on() {
        assert_eq!(delimiter("csv", "a;b;c\n1,5;2;3\n"), b';');
        assert_eq!(delimiter("psv", "a;b\n1;2\n"), b';');
        assert_eq!(delimiter("psv", "a|b\n1|2\n"), b'|');
        assert_eq!(delimiter("csv", "a\tb\n1\t2\n"), b'\t');
        assert_eq!(delimiter("csv", "\"x, y\";b\n1;2\n"), b';');
        assert_eq!(delimiter("csv", "a,b\n1,2\n"), b',');
        assert_eq!(delimiter("csv", "words only\n"), b',');
        assert_eq!(delimiter("tsv", "a,b\n"), b'\t');
        let p = temp("a.csv", "name;price\nada;1,5\nbo;2,5\n");
        let doc = read(&p, Some("csv")).unwrap();
        let Body::Table { columns, rows, .. } = doc.body else { panic!("not a table") };
        assert_eq!(columns, ["name", "price"]);
        assert_eq!(rows[0], ["ada", "1,5"]);
    }

    #[test]
    fn a_ragged_file_is_read_and_noted() {
        let p = temp("r.csv", "a,b,c\n1,2\n");
        let doc = read(&p, Some("csv")).unwrap();
        assert!(doc.notes.iter().any(|n| n.contains("fewer")), "{:?}", doc.notes);
        // A long row is said too, and its extra column is numbered.
        let p = temp("l.csv", "a,b\n1,2\n3,4\n5,6,7\n8\n");
        let doc = read(&p, Some("csv")).unwrap();
        assert!(doc.notes.iter().any(|n| n == "1 row has fewer than 2 columns"), "{:?}", doc.notes);
        assert!(doc.notes.iter().any(|n| n == "1 row has more than 2 columns"), "{:?}", doc.notes);
        let Body::Table { columns, .. } = doc.body else { panic!("not a table") };
        assert_eq!(columns, ["a", "b", "col 3"]);
    }

    /// A byte order mark, UTF-16 either way, bytes that are no UTF-8, a
    /// line break inside quotes: each is the same table, its encoding said.
    #[test]
    fn every_encoding_reads_the_same_table() {
        let text = "name,note\nada,\"two\nlines\"\nb\u{e9},3\n";
        let utf16 = |unit: fn(u16) -> [u8; 2], bom: &[u8]| {
            let mut v = bom.to_vec();
            v.extend(text.encode_utf16().flat_map(unit));
            v
        };
        let latin1: Vec<u8> = text.chars().map(|c| c as u8).collect();
        for (bytes, encoding) in [
            ([b"\xef\xbb\xbf", text.as_bytes()].concat(), "UTF-8"),
            (utf16(u16::to_le_bytes, b"\xff\xfe"), "UTF-16 LE"),
            (utf16(u16::to_be_bytes, b"\xfe\xff"), "UTF-16 BE"),
            (latin1, "8-bit (not UTF-8: each byte read as Latin-1)"),
        ] {
            let p = temp("e.csv", &bytes);
            let doc = read(&p, Some("csv")).unwrap();
            assert!(doc.meta.iter().any(|m| m.k == "encoding" && m.v == encoding), "{:?}", doc.meta);
            let Body::Table { columns, rows, total, .. } = doc.body else { panic!("not a table") };
            assert_eq!(columns, ["col 1", "col 2"], "{encoding}");
            assert_eq!(rows[1], ["ada", "two\nlines"], "{encoding}");
            assert_eq!(rows[2], ["b\u{e9}", "3"], "{encoding}");
            assert_eq!(total, 3);
        }
    }

    /// The core calls a file behind a byte order mark plain text before
    /// its name is asked: rows that agree on their delimiter are a table.
    #[test]
    fn a_table_behind_a_byte_order_mark_is_a_table() {
        let detect = |bytes: &[u8], name: &str| crate::detect::detect_name(bytes, name).format.id;
        assert_eq!(detect(b"\xef\xbb\xbfa,b\n1,2\n3,4\n", "a.csv"), "csv");
        assert_eq!(detect(b"\xef\xbb\xbfa\tb\n1\t2\n3\t4\n", "a.tsv"), "tsv");
        let mut wide = b"\xff\xfe".to_vec();
        wide.extend("a,b\r\n1,2\r\n3,\"x, y\"\r\n".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(detect(&wide, "a.csv"), "csv");
        // Prose, two lines, an indent of tabs and uneven rows are no table.
        assert_eq!(detect(b"\xef\xbb\xbfhello, world\nmore words\nand more\n", "a.txt"), "txt");
        assert_eq!(detect(b"\xef\xbb\xbfa,b\n1,2\n", "a.txt"), "txt");
        assert_eq!(detect(b"\xef\xbb\xbf\tx\n\ty\n\tz\n", "a.txt"), "txt");
        assert!(refine("txt", b"\xff\xfe\x00").is_none() && refine("txt", b"a,b\n1,2\n3,4\n").is_none());
        assert!(refine("xml", b"\xef\xbb\xbfa,b\n1,2\n3,4\n").is_none());
    }

    /// Past [`ROW_CAP`] the row count stays exact (the parse keeps a small
    /// window of rows and counts the rest), and the view says only the
    /// first are shown.
    #[test]
    fn a_table_past_its_row_cap_counts_exactly() {
        let mut s = String::with_capacity(25_000 * 4);
        for _ in 0..25_000 {
            s.push_str("a,b\n");
        }
        let p = temp("many.csv", s.as_bytes());
        let doc = read(&p, Some("csv")).unwrap();
        let Body::Table { rows, total, .. } = doc.body else { panic!("not a table") };
        assert_eq!(total, 25_000, "the file's true row count");
        assert_eq!(rows.len(), ROW_CAP, "only the first are sent");
        assert!(doc.notes.iter().any(|n| n.contains("more than 20000")), "{:?}", doc.notes);
    }

    /// A file past [`TABLE_HEAD`] is parsed from its head only: the head is
    /// cut on a line boundary (every row whole), the file's true size is
    /// reported, and the note says why the rows stop there.
    #[test]
    fn a_big_table_is_parsed_from_its_head() {
        // 6-byte rows: the head (16 MiB) ends after 2 796 202 whole rows.
        let rows = 16 * 1024 * 1024 / 6 + 1; // one row past the head's end
        let mut s = String::with_capacity(rows * 6 + 6);
        for _ in 0..rows {
            s.push_str("1,2,3\n");
        }
        let p = temp("big.csv", s.as_bytes());
        let size = std::fs::metadata(&*p).unwrap().len();
        assert!(size > super::TABLE_HEAD as u64);
        let doc = read(&p, Some("csv")).unwrap();
        let Body::Table { rows: shown, total, .. } = doc.body else { panic!("not a table") };
        // The head's whole rows, cut on a line, scaled to the file: said
        // as an estimate, and here it is the true count.
        assert_eq!(total, rows, "the estimate");
        assert!(doc.summary.contains("about") && doc.summary.contains("estimated"), "{}", doc.summary);
        assert!(doc.meta.iter().any(|m| m.k == "rows" && m.v.contains(&format!("{}", 16 * 1024 * 1024 / 6))));
        assert_eq!(shown.len(), ROW_CAP);
        assert!(doc.size == size, "the file's true size is reported");
        assert!(doc.notes.iter().any(|n| n.contains("only the first part is parsed")), "{:?}", doc.notes);
    }

    /// The head's scan keeps to whole code units: a UTF-16 table's lines
    /// end in two bytes, and the cut never splits a character.
    #[test]
    fn a_big_utf16_table_is_cut_on_whole_units() {
        let mut v = Vec::with_capacity(2_500_000 * 8 + 2);
        v.extend_from_slice(b"\xff\xfe"); // BOM: the file reads as UTF-16 LE
        for _ in 0..2_500_000 {
            v.extend_from_slice(&[b'a', 0, b',', 0, b'b', 0, b'\n', 0]); // 8 bytes a row
        }
        let p = temp("big16.csv", &v);
        let doc = read(&p, Some("csv")).unwrap();
        let Body::Table { rows, total, .. } = doc.body else { panic!("not a table") };
        assert!(doc.notes.iter().any(|n| n.contains("only the first part is parsed")), "{:?}", doc.notes);
        // The BOM takes 2 bytes, so the head holds whole 8-byte rows only:
        // the estimate lands within a row of the file's 2 500 000.
        assert!(total.abs_diff(2_500_000) <= 1, "{total}");
        assert!(doc.meta.iter().any(|m| m.k == "rows" && m.v.contains(&format!("{}", (16 * 1024 * 1024 - 2) / 8))));
        assert!(rows.iter().all(|r| r == &vec!["a".to_string(), "b".to_string()]), "no split characters");
    }

    /// A cut inside a quoted field leaves a half-made last row: it is not
    /// shown, and the note says the file is only partly parsed.
    #[test]
    fn a_cut_inside_a_quote_drops_its_half_made_row() {
        let doc = registry::by_id("csv").unwrap().for_file(String::new(), "a.csv".to_string(), 99);
        let out = core(&doc, "csv", b"a,\"b\nc", 99).unwrap();
        assert!(out.summary.contains("empty"), "{}", out.summary);
        assert!(out.notes.iter().any(|n| n.contains("only the first part is parsed")), "{:?}", out.notes);
    }

    /// An unterminated quote is a half-made row of the text itself: the
    /// parse says so, and the kept row is the one it left behind.
    #[test]
    fn an_unterminated_quote_is_flagged_not_silent() {
        let p = parse_with("a,\"b\nc", b',');
        assert!(p.open && p.partial);
        assert_eq!(p.rows, vec![vec!["a", "b\nc"]]);
        assert_eq!(p.total, 1);
        let closed = parse_with("a,\"b\nc\",d\n", b',');
        assert!(!closed.open && !closed.partial);
        assert_eq!(closed.rows, vec![vec!["a", "b\nc", "d"]]);
    }
}
