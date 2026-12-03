//! Office documents: the OOXML and OpenDocument families are ZIPs of XML;
//! their text, sheets and slide titles are what a person wants to read.

use crate::registry;
use crate::schema::{Body, Doc, Entry, Page};
use crate::util;
use crate::zip;
use std::path::Path;

/// Read a document: OOXML/ODF by their XML parts; the 97-format ones
/// (OLE2) are described, since their streams are a compound format.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("docx").unwrap());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut doc = fmt.doc(path).meta("size", util::size(size));
    let bytes = zip::slurp(path)?;
    if !bytes.starts_with(b"PK") {
        // OLE2 (doc, xls, ppt) or a broken file.
        return Ok(doc
            .summary(format!("{} · a 97-format document", fmt.label()))
            .note("its text lives in a compound-file stream this reader does not decode")
            .body(Body::Unsupported {
                why: format!("{}: the OLE2 streams need a full converter; the file's metadata is above", fmt.label()),
            }));
    }
    let entries = zip::zip_entries(&bytes)?;
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    let core =
        read_member(&bytes, &names, &["docProps/core.xml", "meta.xml"]).map(|x| xml_texts(&x)).unwrap_or_default();
    let mut body: Option<Body> = None;
    let mut summary = fmt.label().to_string();
    match id.as_str() {
        "docx" | "docm" | "odt" | "ott" => {
            let part = if id.starts_with("doc") { "word/document.xml" } else { "content.xml" };
            if let Some(xml) = read_member(&bytes, &names, &[part]) {
                let paras = xml_paras(&xml);
                let text = paras.join("\n\n");
                summary =
                    format!("{} · {} paragraphs · {} words", fmt.label(), paras.len(), text.split_whitespace().count());
                body = Some(Body::Text { text, lang: Some("markdown".into()), mono: false, lines: paras.len() });
            }
        }
        "xlsx" | "xlsm" | "ods" | "ots" => {
            if let Some(table) = read_sheet(&bytes, &names, &id) {
                summary = format!("{} · {} rows", fmt.label(), table.rows.len());
                body = Some(Body::Table { columns: table.columns, rows: table.rows, total: table.total, mono: false });
            }
        }
        "pptx" | "pptm" | "odp" | "otp" => {
            let mut pages = Vec::new();
            let mut slides: Vec<&str> = names
                .iter()
                .copied()
                .filter(|n| {
                    n.starts_with("ppt/slides/slide") && n.ends_with(".xml")
                        || n.starts_with("ppt/slides/slide") && n.ends_with(".xml")
                })
                .filter(|n| !n.contains("rels"))
                .collect();
            if slides.is_empty() {
                // ODF's deck text is in `content.xml` (one page per slide is
                // not kept there: the whole text is one page).
                slides = names.iter().copied().filter(|n| *n == "content.xml").collect();
            }
            slides.sort();
            for (i, name) in slides.iter().enumerate() {
                if let Some(xml) = read_member(&bytes, &names, &[name]) {
                    let t = xml_texts(&xml);
                    if !t.is_empty() {
                        pages.push(Page { index: i + 1, text: t });
                    }
                }
            }
            summary = format!("{} · {} slides", fmt.label(), pages.len());
            body = Some(Body::Pages { pages });
        }
        "epub" => {
            let chapters: Vec<Page> = names
                .iter()
                .filter(|n| n.ends_with(".xhtml") || n.ends_with(".html") || n.ends_with(".htm"))
                .enumerate()
                .filter_map(|(i, name)| {
                    read_member(&bytes, &names, &[name]).map(|x| Page { index: i + 1, text: html_text(&x) })
                })
                .collect();
            summary = format!("{} · {} chapters", fmt.label(), chapters.len());
            body = Some(Body::Pages { pages: chapters });
        }
        _ => {}
    }
    if !core.is_empty() {
        doc = doc.meta("properties", core.chars().take(600).collect::<String>());
    }
    doc = doc.meta("parts", entries.len().to_string());
    let _ = Entry::default();
    Ok(doc
        .summary(summary)
        .body(body.unwrap_or(Body::Unsupported { why: format!("{}: no readable part was found inside", fmt.label()) })))
}

fn read_member(bytes: &[u8], names: &[&str], wanted: &[&str]) -> Option<String> {
    for w in wanted {
        let name = names.iter().find(|n| **n == *w).or_else(|| names.iter().find(|n| n.ends_with(w)))?;
        if let Ok(raw) = zip::zip_read(bytes, name) {
            let (text, _) = util::decode(&raw);
            return Some(text);
        }
    }
    None
}

/// Every `<w:t>` / `<text:p>` run's text, in document order.
fn xml_paras(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for (open, close, name, closing) in tags(xml) {
        let _ = open;
        if closing {
            if matches!(name, "w:p" | "a:p" | "text:p" | "text:h") {
                if !cur.trim().is_empty() {
                    out.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
            }
            continue;
        }
        if matches!(name, "w:t" | "text:span" | "text:p" | "text:h" | "a:t") {
            let text = &xml[close + 1..next_tag(xml, close + 1)];
            if !text.trim().is_empty() {
                cur.push_str(&unescape(text));
            }
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

/// Every tag: `(open, close, name, is_closing)`, the name alone.
fn tags(xml: &str) -> Vec<(usize, usize, &str, bool)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(open) = xml[at..].find('<') {
        let open = at + open;
        let Some(close_rel) = xml[open..].find('>') else { break };
        let close = open + close_rel;
        let raw = &xml[open + 1..close];
        let (closing, raw) = match raw.strip_prefix('/') {
            Some(r) => (true, r),
            None => (false, raw),
        };
        let name = raw.split([' ', '/']).next().unwrap_or("");
        // A comment (`<!-- … -->`) or a declaration is no element.
        if !name.is_empty() && !name.starts_with('?') && !name.starts_with('!') {
            out.push((open, close, name, closing));
        }
        at = close + 1;
    }
    out
}

fn next_tag(xml: &str, from: usize) -> usize {
    xml[from..].find('<').map(|n| from + n).unwrap_or(xml.len())
}

/// All text between tags, unescaped, one line each.
fn xml_texts(xml: &str) -> String {
    let mut out = String::new();
    let mut at = 0usize;
    while let Some(open) = xml[at..].find('>') {
        let open = at + open + 1;
        let Some(close) = xml[open..].find('<') else { break };
        let text = xml[open..open + close].trim();
        if !text.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&unescape(text));
        }
        at = open + close;
    }
    out
}

fn html_text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&").replace("&#10;", "\n")
}

struct Sheet {
    columns: Vec<String>,
    rows: Vec<Vec<String>>,
    total: usize,
}

/// A worksheet's cells: OOXML's shared strings and `sheet1.xml`, ODF's
/// `table:table` rows.
fn read_sheet(bytes: &[u8], names: &[&str], id: &str) -> Option<Sheet> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    if id.starts_with("xls") {
        let shared: Vec<String> =
            read_member(bytes, names, &["xl/sharedStrings.xml"]).map(|x| strings_shared(&x)).unwrap_or_default();
        let sheet = read_member(bytes, names, &["xl/worksheets/sheet1.xml"])?;
        let mut row: Vec<String> = Vec::new();
        let mut cell = String::new();
        let mut shared_cell = false;
        let mut in_cell = false;
        let mut in_value = false;
        for (open, close, name, closing) in tags(&sheet) {
            match (name, closing) {
                ("row", true) => rows.push(std::mem::take(&mut row)),
                ("c", false) => {
                    in_cell = true;
                    cell.clear();
                    shared_cell =
                        sheet[open + 1..close].contains("t=\"s\"") || sheet[open + 1..close].contains("t='s'");
                }
                ("c", true) => {
                    if in_cell {
                        let value = if shared_cell {
                            shared.get(cell.trim().parse::<usize>().unwrap_or(usize::MAX)).cloned().unwrap_or_default()
                        } else {
                            std::mem::take(&mut cell)
                        };
                        row.push(value);
                    }
                    in_cell = false;
                }
                ("v", false) | ("t", false) => {
                    in_value = true;
                    cell.push_str(&unescape(&sheet[close + 1..next_tag(&sheet, close + 1)]));
                }
                ("v", true) | ("t", true) => in_value = false,
                _ if in_value => {
                    cell.push_str(&unescape(&sheet[close + 1..next_tag(&sheet, close + 1)]));
                }
                _ => {}
            }
        }
        if !row.is_empty() {
            rows.push(row);
        }
    } else {
        // ODF: rows of `table:table-cell`, the text in `text:p` (or plain).
        let sheet = read_member(bytes, names, &["content.xml"])?;
        let mut row: Vec<String> = Vec::new();
        let mut cell = String::new();
        let mut in_cell = false;
        for (close, name, closing) in tags_plain(&sheet) {
            let (name, closing) = (name, closing);
            match (name, closing) {
                ("table:table-row", true) => {
                    if !cell.is_empty() {
                        row.push(std::mem::take(&mut cell));
                        in_cell = false;
                    }
                    rows.push(std::mem::take(&mut row));
                }
                ("table:table-cell", false) | ("table:covered-table-cell", false) => {
                    in_cell = true;
                    cell.clear();
                }
                ("table:table-cell", true) | ("table:covered-table-cell", true) => {
                    if in_cell {
                        row.push(std::mem::take(&mut cell));
                    }
                    in_cell = false;
                }
                ("text:p", false) | ("text:span", false) | ("text:s", false) => {
                    if !cell.is_empty() {
                        cell.push(' ');
                    }
                    let text = &sheet[close + 1..next_tag(&sheet, close + 1)];
                    cell.push_str(&unescape(text));
                }
                _ if in_cell => {
                    let text = &sheet[close + 1..next_tag(&sheet, close + 1)];
                    if !text.trim().is_empty() && !text.starts_with('<') {
                        cell.push_str(&unescape(text));
                    }
                }
                _ => {}
            }
        }
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return None;
    }
    let total = rows.len();
    rows.truncate(crate::schema::ROW_CAP);
    Some(Sheet { columns: (0..width).map(|i| format!("col {}", i + 1)).collect(), rows, total })
}

/// Every tag as `(close, name, is_closing)`.
fn tags_plain(xml: &str) -> Vec<(usize, &str, bool)> {
    tags(xml).into_iter().map(|(_, close, name, closing)| (close, name, closing)).collect()
}

/// The `<si>` entries of a workbook's shared strings, in order.
fn strings_shared(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_si = false;
    let mut in_t = false;
    for (_, close, name, closing) in tags(xml) {
        match (name, closing) {
            ("si", false) => {
                in_si = true;
                cur.clear();
            }
            ("si", true) => {
                if in_si {
                    out.push(std::mem::take(&mut cur));
                }
                in_si = false;
            }
            ("t", false) => {
                in_t = true;
                cur.push_str(&unescape(&xml[close + 1..next_tag(xml, close + 1)]));
            }
            ("t", true) => in_t = false,
            _ if in_si && in_t => {
                cur.push_str(&unescape(&xml[close + 1..next_tag(xml, close + 1)]));
            }
            _ => {}
        }
    }
    out
}
