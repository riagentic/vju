//! Tables of old databases and of data-mining tools, their columns and
//! rows read from the file's own records: dBase and FoxPro tables, ARFF
//! datasets.

use crate::dkit::{self, Answer, Input, ROW_CAP, Rd, View};
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["dbf", "arff"];

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    match id {
        "dbf" => Some(dbf_view(input)),
        "arff" => Some(arff_view(input)),
        _ => None,
    }
}

/// By signature, when no core signature matched: a dBase table, whose
/// one version byte is borne out by the whole of its header.
pub fn magic(head: &[u8]) -> Option<Hit> {
    dbf_header(head).ok().map(|_| ("dbf", "dBase table header"))
}

/// A closer look at what the core named `id`.
pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// A ZIP the core could not name, by its members.
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text with no core lead: ARFF's `@relation`, after its comments.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('%'))?;
    let lead = first.get(..9)?;
    (lead.eq_ignore_ascii_case("@relation") && first[9..].starts_with(char::is_whitespace))
        .then_some((("arff", "ARFF relation header"), false))
}

// ---- dBase ----

/// The version byte, named.
fn dbf_version(v: u8) -> Option<&'static str> {
    Some(match v {
        0x02 => "FoxBASE",
        0x03 => "dBase III",
        0x04 => "dBase IV",
        0x05 => "dBase 5",
        0x30 => "Visual FoxPro",
        0x31 => "Visual FoxPro (autoincrement)",
        0x32 => "Visual FoxPro (varchar, varbinary)",
        0x43 => "dBase IV SQL table",
        0x63 => "dBase IV SQL system table",
        0x83 => "dBase III with a memo file",
        0x8b => "dBase IV with a memo file",
        0x8e => "dBase IV with an SQL table",
        0xcb => "dBase IV SQL table with a memo file",
        0xf5 => "FoxPro 2 with a memo file",
        0xfb => "FoxBASE with a memo file",
        _ => return None,
    })
}

/// The language driver byte's code page, for the common ones.
fn dbf_codepage(id: u8) -> Option<&'static str> {
    Some(match id {
        0x01 => "437 (US MS-DOS)",
        0x02 => "850 (international MS-DOS)",
        0x03 => "1252 (Windows ANSI)",
        0x57 => "1252 (Windows ANSI)",
        0x58 => "1252 (Windows ANSI)",
        0x64 => "852 (Eastern European MS-DOS)",
        0x65 => "866 (Russian MS-DOS)",
        0xc8 => "1250 (Windows Eastern European)",
        0xc9 => "1251 (Windows Cyrillic)",
        0xcb => "1253 (Windows Greek)",
        0xca => "1254 (Windows Turkish)",
        _ => return None,
    })
}

struct DbfField {
    name: String,
    kind: u8,
    len: usize,
    decimals: u8,
}

struct Dbf {
    version: u8,
    updated: String,
    records: u32,
    header_len: usize,
    record_len: usize,
    driver: u8,
    fields: Vec<DbfField>,
}

/// The header, with every invariant it must keep: a known version, a
/// real date, descriptors that end at the header's end in `0x0D`, and
/// lengths that sum to the record's.
fn dbf_header(b: &[u8]) -> Result<Dbf, String> {
    let no = |why: &str| format!("not a dBase table: {why}");
    let h = b.get(..32).ok_or_else(|| no("it is shorter than its header"))?;
    dbf_version(h[0]).ok_or_else(|| no("its first byte is no dBase version"))?;
    if !(1..=12).contains(&h[2]) || !(1..=31).contains(&h[3]) {
        return Err(no("its last-update date is no date"));
    }
    let mut r = Rd::at(h, 4);
    let (records, header_len, record_len) =
        (r.le32().unwrap_or(0), r.le16().unwrap_or(0) as usize, r.le16().unwrap_or(0) as usize);
    if header_len < 65 || record_len < 2 {
        return Err(no("its header or record length is too short"));
    }
    let mut fields = Vec::new();
    let mut at = 32;
    loop {
        match b.get(at) {
            Some(0x0d) => break,
            Some(_) if at + 32 <= header_len && fields.len() < 2048 => {}
            _ => return Err(no("its field descriptors do not end where its header does")),
        }
        let d = b.get(at..at + 32).ok_or_else(|| no("a field descriptor is cut"))?;
        let name = dkit::text(&d[..11]);
        let (kind, len, decimals) = (d[11], d[16], d[17]);
        if name.is_empty() || !name.bytes().all(|c| c.is_ascii_graphic()) || !b"CNFDLMIBYT@OG+0PWQV".contains(&kind) {
            return Err(no("a field has no plain name or no known type"));
        }
        // A long character field keeps its length's high byte where the
        // decimals are.
        let (len, decimals) =
            if kind == b'C' { (usize::from(len) | usize::from(decimals) << 8, 0) } else { (len.into(), decimals) };
        fields.push(DbfField { name, kind, len, decimals });
        at += 32;
    }
    // The header ends at the terminator (Visual FoxPro adds 263 bytes).
    let visible: usize = 1 + fields.iter().map(|f| f.len).sum::<usize>();
    if fields.is_empty() || !(at + 1 == header_len || at + 1 + 263 == header_len) || visible > record_len {
        return Err(no("its fields do not fit its header and record lengths"));
    }
    let updated = format!("{:04}-{:02}-{:02}", 1900 + u32::from(h[1]) + if h[1] < 80 { 100 } else { 0 }, h[2], h[3]);
    Ok(Dbf { version: h[0], updated, records, header_len, record_len, driver: h[29], fields })
}

/// A Julian day number and the milliseconds past its midnight.
fn julian(day: u32, ms: u32) -> String {
    if day == 0 {
        return String::new();
    }
    view_doc::utc((i64::from(day) - 2_440_588) * 86_400 + i64::from(ms / 1000)).trim_end_matches(" UTC").to_string()
}

fn dbf_cell(f: &DbfField, b: &[u8]) -> String {
    let text = || dkit::text(b).trim().to_string();
    let mut r = Rd::new(b);
    match f.kind {
        b'D' => match std::str::from_utf8(b) {
            Ok(d) if d.len() == 8 && d.bytes().all(|c| c.is_ascii_digit()) => {
                format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..])
            }
            _ => text(),
        },
        b'L' => match b.first() {
            Some(b'T' | b't' | b'Y' | b'y') => "true".into(),
            Some(b'F' | b'f' | b'N' | b'n') => "false".into(),
            _ => String::new(),
        },
        b'I' | b'+' if b.len() == 4 => (r.le32().unwrap_or(0) as i32).to_string(),
        b'O' | b'B' if b.len() == 8 => dkit::float(r.lef64().unwrap_or(0.0)),
        b'Y' if b.len() == 8 => {
            let v = r.le64().unwrap_or(0) as i64;
            format!("{}{}.{:04}", if v < 0 { "-" } else { "" }, (v / 10_000).abs(), (v % 10_000).abs())
        }
        b'T' | b'@' if b.len() == 8 => julian(r.le32().unwrap_or(0), r.le32().unwrap_or(0)),
        b'M' | b'G' | b'B' | b'P' | b'W' => {
            // A memo's block number: ten digits of text, or four bytes.
            let block = if b.len() == 4 { u64::from(r.le32().unwrap_or(0)) } else { text().parse().unwrap_or(0) };
            if block == 0 { String::new() } else { format!("memo #{block}") }
        }
        _ => text(),
    }
}

fn dbf_view(input: &Input) -> Result<View, String> {
    let b = input.head;
    let t = dbf_header(b)?;
    let mut rows = Vec::new();
    let (mut deleted, mut seen) = (0usize, 0usize);
    for i in 0..t.records as usize {
        let Some(rec) =
            i.checked_mul(t.record_len).and_then(|o| b.get(t.header_len + o..t.header_len + o + t.record_len))
        else {
            break;
        };
        seen += 1;
        if rec[0] == b'*' {
            deleted += 1;
            continue;
        }
        if rows.len() < ROW_CAP {
            let mut at = 1;
            rows.push(
                t.fields
                    .iter()
                    .map(|f| {
                        at += f.len;
                        dbf_cell(f, &rec[at - f.len..at])
                    })
                    .collect(),
            );
        }
    }
    let types: Vec<String> = t
        .fields
        .iter()
        .take(60)
        .map(|f| {
            let kind = match f.kind {
                b'C' => "character",
                b'N' => "numeric",
                b'F' => "float",
                b'D' => "date",
                b'L' => "logical",
                b'M' => "memo",
                b'I' => "integer",
                b'B' => "double",
                b'O' => "double",
                b'Y' => "currency",
                b'T' | b'@' => "datetime",
                b'G' => "OLE object",
                b'+' => "autoincrement",
                _ => "binary",
            };
            if f.decimals > 0 {
                format!("{} {kind}({},{})", f.name, f.len, f.decimals)
            } else {
                format!("{} {kind}({})", f.name, f.len)
            }
        })
        .collect();
    let live = (t.records as usize).saturating_sub(deleted);
    let columns = t.fields.iter().map(|f| f.name.clone()).collect();
    let mut view = View::table(columns, rows, if seen == t.records as usize { live } else { 0 })
        .summary(format!(
            "{} × {}",
            util::counted(live, "record", "records"),
            util::counted(t.fields.len(), "field", "fields")
        ))
        .meta("version", dbf_version(t.version).unwrap_or("?"))
        .meta("records", t.records.to_string())
        .meta("last update", t.updated.clone())
        .meta("record length", t.record_len.to_string())
        .meta(
            "code page",
            dbf_codepage(t.driver).map_or_else(
                || if t.driver == 0 { "not said".to_string() } else { format!("language driver {:#04x}", t.driver) },
                str::to_string,
            ),
        )
        .meta("fields", types.join(", "));
    if deleted > 0 {
        view = view.note(format!("{} marked deleted: not shown", util::counted(deleted, "record is", "records are")));
    }
    if t.fields.iter().any(|f| matches!(f.kind, b'M' | b'G' | b'P' | b'W')) {
        view = view.note(
            "memo fields point into the memo file beside the table (.dbt or .fpt): their text is not in this file",
        );
    }
    if seen < t.records as usize {
        view = view.note(match input.cut_note() {
            Some(cut) => format!("{cut}: {seen} of its {} records are read", t.records),
            None => format!("the file is cut: it holds {seen} of the {} records its header counts", t.records),
        });
    }
    if t.driver != 0 && !matches!(t.driver, 0x03 | 0x57 | 0x58) {
        view = view.note("text outside ASCII is read as UTF-8, else byte for byte: its code page is not converted");
    }
    Ok(view)
}

// ---- ARFF ----

/// One line's cells: commas outside quotes split, a quote may be `'` or
/// `"`, a backslash escapes the next character.
fn arff_cells(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    let (mut quote, mut quoted) = (None::<char>, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (_, '\\') => cell.extend(chars.next()),
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => cell.push(c),
            (None, '\'' | '"') => {
                (quote, quoted) = (Some(c), true);
                cell.clear();
            }
            (None, ',') => {
                cells.push(arff_value(std::mem::take(&mut cell), quoted));
                quoted = false;
            }
            (None, '%') if cell.trim().is_empty() && cells.is_empty() => return cells,
            // Around a quoted cell, spaces are no part of it.
            (None, _) if quoted && c.is_whitespace() => {}
            (None, _) => cell.push(c),
        }
    }
    cells.push(arff_value(cell, quoted));
    cells
}

/// A sparse row's `index value` pairs, as written: split at the
/// commas outside quotes.
fn arff_pairs(row: &str) -> Vec<&str> {
    let mut pairs = Vec::new();
    let (mut quote, mut from) = (None::<char>, 0);
    for (i, c) in row.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (None, '\'' | '"') => quote = Some(c),
            (None, ',') => {
                pairs.push(&row[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    pairs.push(&row[from..]);
    pairs
}

/// A cell as shown: trimmed unless it was quoted, a missing `?` empty.
fn arff_value(cell: String, quoted: bool) -> String {
    if quoted {
        return cell;
    }
    let t = cell.trim();
    if t == "?" { String::new() } else { t.to_string() }
}

fn arff_view(input: &Input) -> Result<View, String> {
    let (text, _) = util::decode(input.head);
    let mut whole: Vec<&str> = text.lines().collect();
    if !input.whole() {
        // The head's last line may be half a line.
        whole.pop();
    }
    let mut relation = None;
    let mut attributes: Vec<(String, String)> = Vec::new();
    let mut rows = Vec::new();
    let (mut total, mut in_data, mut ragged) = (0usize, false, 0usize);
    for line in whole {
        let t = line.trim();
        if t.is_empty() || t.starts_with('%') {
            continue;
        }
        if in_data {
            total += 1;
            if rows.len() >= ROW_CAP {
                continue;
            }
            let row = match t.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                // A sparse row: `index value` pairs; the rest are zero.
                Some(sparse) => {
                    let mut row = vec!["0".to_string(); attributes.len()];
                    for pair in arff_pairs(sparse) {
                        let (i, v) = pair.trim().split_once(char::is_whitespace).unwrap_or((pair.trim(), ""));
                        if let Some(slot) = i.parse::<usize>().ok().and_then(|i| row.get_mut(i)) {
                            *slot = arff_value(v.trim().trim_matches(['\'', '"']).to_string(), false);
                        }
                    }
                    row
                }
                None => arff_cells(t),
            };
            ragged += usize::from(row.len() != attributes.len());
            rows.push(row);
            continue;
        }
        let (word, rest) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
        match word.to_ascii_lowercase().as_str() {
            "@relation" => relation = Some(rest.trim().trim_matches(['\'', '"']).to_string()),
            "@attribute" => {
                let rest = rest.trim();
                // The name, quoted or not; then its type.
                let (name, kind) = match rest.chars().next() {
                    Some(q @ ('\'' | '"')) => rest[1..].split_once(q).unwrap_or((&rest[1..], "")),
                    _ => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
                };
                attributes.push((name.to_string(), kind.trim().to_string()));
            }
            "@data" => in_data = true,
            _ => {}
        }
    }
    let relation = relation.ok_or("not ARFF: it names no @relation")?;
    if attributes.is_empty() {
        return Err("not ARFF: it declares no @attribute".into());
    }
    let types: Vec<String> = attributes.iter().take(60).map(|(n, k)| format!("{n}: {k}")).collect();
    let columns: Vec<String> = attributes.iter().map(|(n, _)| n.clone()).collect();
    let mut view = View::table(columns, rows, total)
        .summary(format!(
            "{relation} · {} × {}",
            util::counted(total, "instance", "instances"),
            util::counted(attributes.len(), "attribute", "attributes")
        ))
        .meta("relation", relation)
        .meta("attributes", types.join(", "))
        .meta("instances", if input.whole() { total.to_string() } else { format!("at least {total}") });
    if ragged > 0 {
        view = view.note(format!(
            "{} not as many values as there are attributes",
            util::counted(ragged, "row has", "rows have")
        ));
    }
    if let Some(cut) = input.cut_note() {
        view = view.note(cut);
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_name;
    use crate::schema::Body;

    fn table(id: &str, bytes: &[u8]) -> (Vec<String>, Vec<Vec<String>>, usize, View) {
        let v = view(id, &Input::of("x", bytes)).unwrap().unwrap_or_else(|e| panic!("{e}"));
        let Body::Table { columns, rows, total, .. } = &v.body else { panic!("{:?}", v.body) };
        (columns.clone(), rows.clone(), *total, v)
    }

    /// A dBase III table: NAME C(8), AGE N(3), BORN D, OK L, NOTE M(10),
    /// three records, the second deleted.
    fn dbf() -> Vec<u8> {
        let fields: [(&str, u8, u8); 5] =
            [("NAME", b'C', 8), ("AGE", b'N', 3), ("BORN", b'D', 8), ("OK", b'L', 1), ("NOTE", b'M', 10)];
        let record_len = 1 + fields.iter().map(|f| f.2 as u16).sum::<u16>();
        let header_len = 32 + 32 * fields.len() as u16 + 1;
        let mut b = vec![0x83, 124, 5, 17];
        b.extend(3u32.to_le_bytes());
        b.extend(header_len.to_le_bytes());
        b.extend(record_len.to_le_bytes());
        b.resize(29, 0);
        b.push(0x03);
        b.resize(32, 0);
        for (name, kind, len) in fields {
            let mut d = name.as_bytes().to_vec();
            d.resize(11, 0);
            d.push(kind);
            d.resize(16, 0);
            d.push(len);
            d.resize(32, 0);
            b.extend(d);
        }
        b.push(0x0d);
        b.extend(b" Ada      3618151210T         7");
        b.extend(b"*Gone      119000101F          ");
        b.extend(b" Bob       7        ?          ");
        b.push(0x1a);
        b
    }

    #[test]
    fn a_dbase_table_shows_its_fields_and_rows() {
        let b = dbf();
        assert_eq!(detect_name(&b, "people.dbf").format.id, "dbf");
        assert_eq!(detect_name(&b, "unknown").format.id, "dbf");
        let (columns, rows, total, v) = table("dbf", &b);
        assert_eq!(columns, ["NAME", "AGE", "BORN", "OK", "NOTE"]);
        assert_eq!(rows, [["Ada", "36", "1815-12-10", "true", "memo #7"], ["Bob", "7", "", "", ""]]);
        assert_eq!(total, 2);
        assert_eq!(v.summary, "2 records × 5 fields");
        let meta = |k: &str| v.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap();
        assert_eq!(meta("version"), "dBase III with a memo file");
        assert_eq!(meta("last update"), "2024-05-17");
        assert_eq!(meta("code page"), "1252 (Windows ANSI)");
        assert!(meta("fields").starts_with("NAME character(8), AGE numeric(3)"));
        assert!(v.notes.iter().any(|n| n == "1 record is marked deleted: not shown"), "{:?}", v.notes);
        assert!(v.notes.iter().any(|n| n.contains("memo file")));
        // Cut inside its records: what is there, and the truth about it.
        let (_, rows, _, v) = table("dbf", &b[..b.len() - 40]);
        assert_eq!(rows.len(), 1);
        assert!(v.notes.iter().any(|n| n.contains("1 of the 3 records")), "{:?}", v.notes);
    }

    #[test]
    fn a_header_that_does_not_add_up_is_no_dbase_table() {
        let b = dbf();
        // Each lie alone: a version, a month, a header length, a field type, a record length.
        for (at, byte) in [(0usize, 0x99u8), (2, 13), (8, 0xff), (32 + 11, b'!'), (10, 3)] {
            let mut bad = b.clone();
            bad[at] = byte;
            assert!(magic(&bad).is_none(), "byte {at}");
            assert!(view("dbf", &Input::of("x", &bad)).unwrap().is_err());
        }
        for n in 0..b.len() {
            _ = view("dbf", &Input::of("x", &b[..n])).unwrap();
        }
        assert!(view("dbf", &Input::of("x", b"hello\n")).unwrap().is_err());
        assert!(magic(&[3; 4096]).is_none() && magic(&[0; 4096]).is_none());
        // FoxPro's binary cells.
        let f = |kind: u8, len: usize| DbfField { name: "x".into(), kind, len, decimals: 0 };
        assert_eq!(dbf_cell(&f(b'I', 4), &(-5i32).to_le_bytes()), "-5");
        assert_eq!(dbf_cell(&f(b'Y', 8), &(-12_3456i64).to_le_bytes()), "-12.3456");
        assert_eq!(dbf_cell(&f(b'B', 8), &1.5f64.to_le_bytes()), "1.5");
        assert_eq!(
            dbf_cell(&f(b'T', 8), &[2_460_311u32.to_le_bytes(), 3_723_000u32.to_le_bytes()].concat()),
            "2024-01-01 01:02:03"
        );
    }

    #[test]
    fn an_arff_dataset_is_a_table_of_its_instances() {
        let src = "% a comment\n@RELATION 'iris sample'\n\n@attribute sepal numeric\n@ATTRIBUTE 'the class' {setosa, 'versi color'}\n\
                   @attribute note string\n@data\n5.1, setosa, 'a, quoted'\n?,'versi color',plain % not a comment here\n\
                   {0 7.5, 2 \"x y\"}\n1,2\n";
        assert_eq!(detect_name(src.as_bytes(), "iris.arff").format.id, "arff");
        assert_eq!(detect_name(src.as_bytes(), "iris.txt").format.id, "arff");
        let (columns, rows, total, v) = table("arff", src.as_bytes());
        assert_eq!(columns, ["sepal", "the class", "note"]);
        assert_eq!(rows[0], ["5.1", "setosa", "a, quoted"]);
        assert_eq!(rows[1], ["", "versi color", "plain % not a comment here"]);
        assert_eq!(rows[2], ["7.5", "0", "x y"]);
        assert_eq!(total, 4);
        assert_eq!(v.summary, "iris sample · 4 instances × 3 attributes");
        assert!(
            v.meta.iter().any(|(k, x)| k == "attributes" && x.contains("the class: {setosa, 'versi color'}")),
            "{:?}",
            v.meta
        );
        assert!(v.notes.iter().any(|n| n.contains("1 row has not as many")), "{:?}", v.notes);
        assert!(view("arff", &Input::of("x", b"hello\n")).unwrap().is_err());
        assert!(view("arff", &Input::of("x", b"@relation r\n@data\n1\n")).unwrap().is_err());
        assert!(text("@relational databases are\n").is_none() && text("@rel").is_none());
    }
}
