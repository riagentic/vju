//! Office documents: the OOXML and OpenDocument families are ZIPs of XML;
//! their text, sheets and slide titles are what a person wants to read.

use crate::registry;
use crate::schema::{Body, Doc, Page};
use crate::util;
use crate::zip;
use std::path::Path;

/// Read a document: OOXML/ODF by their XML parts; the 97-format ones
/// (OLE2) by the text in their streams.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("docx").unwrap());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut doc = fmt.doc(path).meta("size", util::size(size));
    let bytes = zip::slurp(path)?;
    if !bytes.starts_with(b"PK") {
        // OLE2 (doc, xls, ppt) or a broken file.
        return Ok(legacy(doc, &id, &bytes));
    }
    let listing = zip::zip_entries(&bytes)?;
    let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
    let core =
        read_member(&bytes, &names, &["docProps/core.xml", "meta.xml"]).map(|x| xml_texts(&x)).unwrap_or_default();
    let mut body: Option<Body> = None;
    let mut summary = fmt.label().to_string();
    let mut pages_cut = false;
    match id.as_str() {
        "docx" | "docm" | "odt" | "ott" => {
            let part = if id.starts_with("doc") { "word/document.xml" } else { "content.xml" };
            if let Some(xml) = read_member(&bytes, &names, &[part]) {
                let paras = xml_paras(&xml);
                let text = paras.join("\n\n");
                summary = format!(
                    "{} · {} · {}",
                    fmt.label(),
                    util::counted(paras.len(), "paragraph", "paragraphs"),
                    util::counted(text.split_whitespace().count(), "word", "words")
                );
                let (text, cut) = util::cap_text(&text);
                if cut {
                    doc = doc.note("only the first 2 MB are shown");
                }
                body = Some(Body::Text { text, lang: Some("markdown".into()), mono: false, lines: paras.len() });
            }
        }
        "xlsx" | "xlsm" | "ods" | "ots" => {
            if let Some(table) = read_sheet(&bytes, &names, &id) {
                summary = format!("{} · {}", fmt.label(), util::counted(table.rows.len(), "row", "rows"));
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
                        let (t, cut) = util::cap_text(&t);
                        pages_cut |= cut;
                        pages.push(Page { index: i + 1, text: t, image: String::new() });
                    }
                }
            }
            summary = format!("{} · {}", fmt.label(), util::counted(pages.len(), "slide", "slides"));
            body = Some(Body::Pages { pages });
        }
        "epub" => {
            let chapters: Vec<Page> = names
                .iter()
                .filter(|n| n.ends_with(".xhtml") || n.ends_with(".html") || n.ends_with(".htm"))
                .enumerate()
                .filter_map(|(i, name)| {
                    read_member(&bytes, &names, &[name]).map(|x| {
                        let (text, cut) = util::cap_text(&html_text(&x));
                        pages_cut |= cut;
                        Page { index: i + 1, text, image: String::new() }
                    })
                })
                .collect();
            summary = format!("{} · {}", fmt.label(), util::counted(chapters.len(), "chapter", "chapters"));
            body = Some(Body::Pages { pages: chapters });
        }
        "pages" | "numbers" | "keynote" => {
            summary = format!("{} · {}", fmt.label(), util::counted(listing.members, "part", "parts"));
            doc = doc.note("its text lives in an IWA database this reader does not open; its parts are listed");
            if listing.members > listing.entries.len() {
                doc = doc.note(format!("more than {} parts: only the first are shown", crate::schema::MEMBER_CAP));
            }
            body = Some(Body::Archive { entries: listing.entries, peek: None });
        }
        _ => {}
    }
    if !core.is_empty() {
        doc = doc.meta("properties", core.chars().take(600).collect::<String>());
    }
    if pages_cut {
        doc = doc.note("only the first 2 MB of a page are shown");
    }
    doc = doc.meta("parts", listing.members.to_string());
    Ok(doc
        .summary(summary)
        .body(body.unwrap_or(Body::unsupported(format!("{}: no readable part was found inside", fmt.label())))))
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

// ---- the 97 formats (OLE2 compound files) ----

/// A Word/Excel/PowerPoint 97 document, from its compound-file streams.
fn legacy(doc: Doc, id: &str, bytes: &[u8]) -> Doc {
    let Some(ole) = crate::ole::Ole::open(bytes) else {
        let why = format!("{}: the file is not an OLE2 document", doc.summary);
        return doc.note("not a compound document: the OLE2 header is missing").body(Body::unsupported(why));
    };
    let names: Vec<String> = ole
        .streams()
        .iter()
        .filter(|s| !s.name.chars().any(|c| c.is_control()))
        .map(|s| format!("{} ({})", s.name, util::size(s.size)))
        .collect();
    let mut doc = if names.is_empty() {
        doc
    } else {
        doc.meta("streams", names.join(", ").chars().take(600).collect::<String>())
    };
    let mut summary = match id {
        "doc" => "Word 97 document",
        "xls" => "Excel 97 workbook",
        "ppt" => "PowerPoint 97 deck",
        _ => "Compound document",
    }
    .to_string();
    // The streams say what the document really is, whatever its name (or
    // the detector) thought: a Word stream is a Word document.
    let has = |name: &str| ole.streams().iter().any(|s| s.name.eq_ignore_ascii_case(name));
    // A password-protected Office file is an OLE2 container whose one
    // encrypted stream holds the real package: say so, instead of calling
    // it a Word document that lost its text.
    if has("EncryptedPackage") {
        return doc
            .note("its contents are encrypted: Office opens it with the password; its streams are listed above")
            .summary("Encrypted Office document".to_string())
            .body(Body::unsupported("password-protected Office document"));
    }
    if let Some(w) = ole.stream("WordDocument")
        && word_encrypted(&w)
    {
        return doc
            .note("its text is encrypted: Word opens it with the password")
            .summary("Encrypted Word document".to_string())
            .body(Body::unsupported("password-protected Word document"));
    }
    if let Some(w) = ole.stream("Workbook").or_else(|| ole.stream("Book"))
        && xls_encrypted(&w)
    {
        return doc
            .note("its sheets are encrypted: Excel opens it with the password")
            .summary("Encrypted Excel workbook".to_string())
            .body(Body::unsupported("password-protected Excel workbook"));
    }
    let actual = if has("WordDocument") {
        "doc"
    } else if has("Workbook") || has("Book") {
        "xls"
    } else if has("PowerPoint Document") {
        "ppt"
    } else {
        id
    };
    let mut note = None;
    let mut cut = false;
    let body = match actual {
        "doc" => match ole.stream("WordDocument") {
            Some(w) => {
                let text = word_text(&w);
                let words = text.split_whitespace().count();
                summary = format!("Word 97 document · {}", util::counted(words, "word", "words"));
                if text.trim().is_empty() {
                    Body::unsupported("its text stream is empty or encrypted; the file's details are above")
                } else {
                    note = Some("its formatting is not kept: its text is");
                    let (text, c) = util::cap_text(&text);
                    cut |= c;
                    Body::Text { text, lang: None, mono: false, lines: 0 }
                }
            }
            None => Body::unsupported("the Word document stream is missing"),
        },
        "xls" => match ole.stream("Workbook").or_else(|| ole.stream("Book")).and_then(|w| xls_table(&w)) {
            Some((columns, rows, total, header)) => {
                summary = format!(
                    "Excel 97 workbook · {} × {}",
                    util::counted(total, "row", "rows"),
                    util::counted(columns.len(), "column", "columns")
                );
                doc = doc
                    .meta("rows", total.to_string())
                    .meta("columns", columns.len().to_string())
                    .meta("header", if header { "first row" } else { "none (columns numbered)" });
                if columns.len() > 60 {
                    doc = doc.note("only the first 64 columns are shown");
                }
                Body::Table { columns, rows, total, mono: false }
            }
            None => Body::unsupported("no worksheet cells were found; the file's details are above"),
        },
        "ppt" => match ole.stream("PowerPoint Document") {
            Some(p) => {
                let text = ppt_text(&p);
                let words = text.split_whitespace().count();
                summary = format!("PowerPoint 97 deck · {}", util::counted(words, "word", "words"));
                if text.trim().is_empty() {
                    Body::unsupported("its slides hold no text this reader can find")
                } else {
                    note = Some("its slides' text, in reading order; the design is not kept");
                    let (text, c) = util::cap_text(&text);
                    cut |= c;
                    Body::Text { text, lang: None, mono: false, lines: 0 }
                }
            }
            None => Body::unsupported("the PowerPoint document stream is missing"),
        },
        _ => Body::unsupported("no text stream this reader opens"),
    };
    let mut doc = doc.summary(summary);
    if let Some(note) = note {
        doc = doc.note(note);
    }
    if cut {
        doc = doc.note("only the first 2 MB are shown");
    }
    doc.body(body)
}

fn u16le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]))
}

fn u32le(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Whether a Word FIB says its text is encrypted (`fEncrypted`, flags bit
/// 8, at offset 10).
fn word_encrypted(w: &[u8]) -> bool {
    u16le(w, 10).is_some_and(|flags| flags & 0x0100 != 0)
}

/// Whether a BIFF workbook has a FILEPASS record (0x002F): its sheets are
/// encrypted, and the records after it are not readable.
fn xls_encrypted(w: &[u8]) -> bool {
    let mut at = 0usize;
    while let (Some(kind), Some(len)) = (u16le(w, at), u16le(w, at + 2)) {
        if kind == 0x002F {
            return true;
        }
        at += 4 + len as usize;
    }
    false
}

/// A Word 97 document's text: its piece table (CLX) names where each run
/// of characters is, compressed (one byte) or UTF-16.
fn word_text(w: &[u8]) -> String {
    let nfib = u16le(w, 2).unwrap_or(0);
    if nfib >= 193
        && let (Some(fc_clx), Some(lcb)) = (u32le(w, 0x1A2), u32le(w, 0x1A6))
    {
        let (fc, end) = (fc_clx as usize, fc_clx as usize + lcb as usize);
        if fc > 0
            && end <= w.len()
            && end > fc
            && let Some(text) = word_pieces(w, &w[fc..end])
        {
            let text = clean(&text);
            if !text.trim().is_empty() {
                return text;
            }
        }
    }
    // Word 6/95, or a FIB whose table is unreadable: the text's own range.
    let fc_min = u32le(w, 0x18).unwrap_or(0) as usize;
    let fc_mac = u32le(w, 0x1C).unwrap_or(0) as usize;
    let (start, end) = (fc_min.min(w.len()), fc_mac.min(w.len()));
    if start < end {
        let raw = &w[start..end];
        let text = if raw.iter().skip(1).step_by(2).filter(|b| **b == 0).count() * 2 > raw.len() / 3 {
            utf16le(raw)
        } else {
            cp1252(raw)
        };
        return clean(&text);
    }
    String::new()
}

/// The text a Word piece table (CLX) describes.
fn word_pieces(w: &[u8], clx: &[u8]) -> Option<String> {
    let mut at = 0usize;
    let plc = loop {
        match *clx.get(at)? {
            1 => {
                let cb = u16le(clx, at + 1)? as usize;
                at += 3 + cb;
            }
            2 => {
                let lcb = u32le(clx, at + 1)? as usize;
                let start = at + 5;
                break clx.get(start..start + lcb)?;
            }
            _ => return None,
        }
    };
    if plc.len() < 4 || (plc.len() - 4) % 12 != 0 {
        return None;
    }
    let n = (plc.len() - 4) / 12;
    let mut out = String::new();
    for i in 0..n {
        let cp_start = u32le(plc, i * 4)? as usize;
        let cp_end = u32le(plc, (i + 1) * 4)? as usize;
        let pcd = 4 * (n + 1) + i * 8;
        let raw = u32le(plc, pcd + 2)?;
        let compressed = raw & 0x4000_0000 != 0;
        let fc = (raw & 0x3FFF_FFFF) as usize;
        let chars = cp_end.saturating_sub(cp_start);
        if chars == 0 || out.len() > 4 << 20 {
            continue;
        }
        if compressed {
            let fc = fc / 2;
            let raw = w.get(fc..fc + chars)?;
            out.push_str(&cp1252(raw));
        } else {
            let raw = w.get(fc..fc + chars * 2)?;
            out.push_str(&utf16le(raw));
        }
    }
    Some(out)
}

/// A worksheet preview: its columns, its rows, their total, and whether the
/// first row is a header.
type SheetTable = (Vec<String>, Vec<Vec<String>>, usize, bool);

/// The first worksheet of a BIFF8 workbook, as a table.
fn xls_table(w: &[u8]) -> Option<SheetTable> {
    use std::collections::BTreeMap;
    let mut sst: Vec<String> = Vec::new();
    let mut cells: BTreeMap<u32, BTreeMap<u32, String>> = BTreeMap::new();
    let mut sheet = 0u32;
    let mut at = 0usize;
    let mut guard = 0usize;
    while at + 4 <= w.len() && guard < 200_000 {
        guard += 1;
        let kind = u16le(w, at)?;
        let len = u16le(w, at + 2)? as usize;
        let data = w.get(at + 4..at + 4 + len)?;
        if kind == 0x0809 {
            // BOF: its second word is the substream (0x10: worksheet).
            if u16le(data, 2) == Some(0x0010) {
                sheet += 1;
                if sheet > 1 {
                    break;
                }
            }
        }
        match kind {
            0x00FC => sst = sst_strings(data),
            0x00FD if sheet == 1 && data.len() >= 10 => {
                let (row, col) = (u16le(data, 0)? as u32, u16le(data, 2)? as u32);
                if let Some(s) = sst.get(u32le(data, 6)? as usize) {
                    put(&mut cells, row, col, s.clone());
                }
            }
            0x0204 if sheet == 1 && data.len() >= 9 => {
                let (row, col) = (u16le(data, 0)? as u32, u16le(data, 2)? as u32);
                let cch = u16le(data, 6)? as usize;
                let wide = data[8] & 1 != 0;
                let text = if wide {
                    utf16le(data.get(9..9 + cch * 2).unwrap_or_default())
                } else {
                    cp1252(data.get(9..9 + cch).unwrap_or_default())
                };
                put(&mut cells, row, col, text);
            }
            0x0203 if sheet == 1 && data.len() >= 14 => {
                let (row, col) = (u16le(data, 0)? as u32, u16le(data, 2)? as u32);
                let f = f64::from_le_bytes(data[6..14].try_into().ok()?);
                put(&mut cells, row, col, number(f));
            }
            0x027E if sheet == 1 && data.len() >= 10 => {
                let (row, col) = (u16le(data, 0)? as u32, u16le(data, 2)? as u32);
                put(&mut cells, row, col, number(rk(u32le(data, 6)?)));
            }
            0x0205 if sheet == 1 && data.len() >= 8 => {
                let (row, col) = (u16le(data, 0)? as u32, u16le(data, 2)? as u32);
                let value = if data[7] != 0 {
                    "#ERROR".to_string()
                } else if data[6] != 0 {
                    "TRUE".into()
                } else {
                    "FALSE".into()
                };
                put(&mut cells, row, col, value);
            }
            0x0006 if sheet == 1 && data.len() >= 14 => {
                let (row, col) = (u16le(data, 0)? as u32, u16le(data, 2)? as u32);
                let special = data[12] == 0xFF && data[13] == 0xFF;
                if !special {
                    let f = f64::from_le_bytes(data[6..14].try_into().ok()?);
                    put(&mut cells, row, col, number(f));
                }
            }
            _ => {}
        }
        at += 4 + len;
    }
    if cells.is_empty() {
        return None;
    }
    let max_row = *cells.keys().next_back()? as usize;
    let max_col = cells.values().flat_map(|r| r.keys()).copied().max()? as usize;
    let width = (max_col + 1).min(64);
    let height = (max_row + 1).min(1000);
    let cell = |r: usize, c: usize| -> String {
        cells.get(&(r as u32)).and_then(|row| row.get(&(c as u32))).cloned().unwrap_or_default()
    };
    let first: Vec<String> = (0..width).map(|c| cell(0, c)).collect();
    let header = height > 1
        && first.iter().filter(|c| !c.is_empty()).count() >= 2
        && first.iter().all(|c| c.is_empty() || c.parse::<f64>().is_err());
    let columns = if header {
        first.iter().enumerate().map(|(i, c)| if c.is_empty() { format!("col {}", i + 1) } else { c.clone() }).collect()
    } else {
        (0..width).map(|i| format!("col {}", i + 1)).collect()
    };
    let rows: Vec<Vec<String>> =
        (usize::from(header)..height).map(|r| (0..width).map(|c| cell(r, c)).collect()).collect();
    Some((columns, rows, height.saturating_sub(usize::from(header)), header))
}

fn put(
    cells: &mut std::collections::BTreeMap<u32, std::collections::BTreeMap<u32, String>>,
    row: u32,
    col: u32,
    value: String,
) {
    if row < 1000 && col < 64 {
        cells.entry(row).or_default().insert(col, value);
    }
}

fn number(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e15 { format!("{}", f as i64) } else { format!("{f}") }
}

/// An RK value: a float or a small integer, optionally divided by 100.
fn rk(v: u32) -> f64 {
    let mut n = if v & 2 != 0 { f64::from((v as i32) >> 2) } else { f64::from_bits(u64::from(v & 0xFFFF_FFFC) << 32) };
    if v & 1 != 0 {
        n /= 100.0;
    }
    n
}

/// A BIFF8 SST's strings (a string crossing a CONTINUE record is cut).
fn sst_strings(d: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let unique = u32le(d, 4).unwrap_or(0) as usize;
    let mut at = 8usize;
    for _ in 0..unique.min(20_000) {
        let Some(cch) = u16le(d, at) else { break };
        let Some(&flags) = d.get(at + 2) else { break };
        at += 3;
        let rich = if flags & 0x08 != 0 {
            let Some(n) = u16le(d, at) else { break };
            at += 2;
            n as usize
        } else {
            0
        };
        let ext = if flags & 0x04 != 0 {
            let Some(n) = u32le(d, at) else { break };
            at += 4;
            n as usize
        } else {
            0
        };
        let wide = flags & 0x01 != 0;
        let bytes = cch as usize * if wide { 2 } else { 1 };
        let Some(raw) = d.get(at..at + bytes) else { break };
        out.push(if wide { utf16le(raw) } else { cp1252(raw) });
        at += bytes + rich * 4 + ext;
    }
    out
}

/// A PowerPoint 97 stream's text atoms, in reading order, once each.
///
/// The stream is a tree: a slide's text lives inside its container record,
/// so a walk that skips a container's body finds nothing. Descend, and
/// read the atoms at every level.
fn ppt_text(b: &[u8]) -> String {
    use std::collections::HashSet;
    fn walk(b: &[u8], depth: u32, lines: &mut Vec<String>, seen: &mut HashSet<String>) {
        let mut at = 0usize;
        while at + 8 <= b.len() && lines.len() < 2000 {
            let ver = u16le(b, at).unwrap_or(0);
            let kind = u16le(b, at + 2).unwrap_or(0);
            let len = u32le(b, at + 4).unwrap_or(0) as usize;
            let Some(data) = b.get(at + 8..at + 8 + len) else { break };
            if ver & 0x000F == 0x000F {
                // A container: its records are the body, not padding.
                if depth < 32 {
                    walk(data, depth + 1, lines, seen);
                }
            } else {
                let text = match kind {
                    0x0FA0 => utf16le(data), // TextCharsAtom
                    0x0FA8 => cp1252(data),  // TextBytesAtom
                    0x0FBA => cp1252(data),  // CString
                    _ => String::new(),
                };
                for line in text.split(['\r', '\n', '\u{0b}']) {
                    let line = line.trim();
                    if line.len() > 1 && seen.insert(line.to_string()) {
                        lines.push(line.to_string());
                    }
                }
            }
            // Records are packed exactly: a 4-byte pad would step into the
            // next record's header.
            at += 8 + len;
        }
    }
    let mut lines = Vec::new();
    walk(b, 0, &mut lines, &mut HashSet::new());
    lines.join("\n")
}

fn utf16le(raw: &[u8]) -> String {
    let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// Windows-1252 (Latin-1 for the bytes it leaves alone).
fn cp1252(raw: &[u8]) -> String {
    raw.iter()
        .map(|b| match b {
            0x80 => '€',
            0x82 => '‚',
            0x83 => 'ƒ',
            0x84 => '„',
            0x85 => '…',
            0x86 => '†',
            0x87 => '‡',
            0x88 => 'ˆ',
            0x89 => '‰',
            0x8A => 'Š',
            0x8B => '‹',
            0x8C => 'Œ',
            0x8E => 'Ž',
            0x91 => '‘',
            0x92 => '’',
            0x93 => '“',
            0x94 => '”',
            0x95 => '•',
            0x96 => '–',
            0x97 => '—',
            0x98 => '˜',
            0x99 => '™',
            0x9A => 'š',
            0x9B => '›',
            0x9C => 'œ',
            0x9E => 'ž',
            0x9F => 'Ÿ',
            _ => *b as char,
        })
        .collect()
}

/// A document's control characters as a person reads them: paragraph and
/// cell ends as line breaks, field markers and pictures not at all.
fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\r' | '\u{0b}' | '\u{0c}' => out.push('\n'),
            '\u{07}' => out.push('\t'),
            '\u{13}' | '\u{14}' | '\u{15}' | '\u{01}' | '\u{02}' | '\u{08}' => {}
            c if (c as u32) < 0x20 && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out.replace("\n\n\n", "\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A compound file holding one stream (at least the mini-stream cutoff,
    /// so its chain is a plain FAT chain). Enough OLE2 for the reader.
    fn ole(name: &str, data: &[u8]) -> Vec<u8> {
        ole_streams(&[(name, data)])
    }

    /// A compound file holding several streams, each at least the
    /// mini-stream cutoff. The FAT grows with the streams: enough
    /// sectors to describe the FATs, the directory and every stream —
    /// up to the header DIFAT's 109 FAT sectors.
    fn ole_streams(streams: &[(&str, &[u8])]) -> Vec<u8> {
        const S: usize = 512;
        let padded: Vec<Vec<u8>> = streams
            .iter()
            .map(|(_, data)| {
                let mut data = data.to_vec();
                data.resize(data.len().max(4096).div_ceil(S) * S, 0);
                data
            })
            .collect();
        let total: usize = padded.iter().map(|d| d.len() / S).sum();
        // k FAT sectors, each describing 128 sectors: k*128 must reach
        // past the k FATs, the directory and every stream sector.
        let k = (total + 1).div_ceil(127);
        assert!(k <= 109, "the header's DIFAT holds 109 FAT sectors");
        let sectors = k + 1 + total;
        let mut out = vec![0u8; (sectors + 1) * S];
        // Header.
        out[0..8].copy_from_slice(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
        out[24..26].copy_from_slice(&0x003Eu16.to_le_bytes());
        out[26..28].copy_from_slice(&3u16.to_le_bytes());
        out[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
        out[30..32].copy_from_slice(&9u16.to_le_bytes());
        out[32..34].copy_from_slice(&6u16.to_le_bytes());
        out[44..48].copy_from_slice(&(k as u32).to_le_bytes());
        out[48..52].copy_from_slice(&(k as u32).to_le_bytes()); // first directory sector
        out[56..60].copy_from_slice(&4096u32.to_le_bytes());
        out[60..64].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes()); // no mini FAT
        out[64..68].copy_from_slice(&0u32.to_le_bytes());
        out[68..72].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes()); // no DIFAT sector
        out[72..76].copy_from_slice(&0u32.to_le_bytes());
        for i in 0..109 {
            let v = if i < k { i as u32 } else { 0xFFFF_FFFF };
            out[76 + i * 4..80 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        // FAT: sectors 0..k-1 are the FATs, sector k the directory,
        // k+1.. the streams; each stream is its own chain.
        {
            let mut entry = |s: usize, v: u32| {
                let at = (s / 128 + 1) * S + (s % 128) * 4;
                out[at..at + 4].copy_from_slice(&v.to_le_bytes());
            };
            for s in 0..k {
                entry(s, 0xFFFF_FFFD); // a FAT sector
            }
            entry(k, 0xFFFF_FFFE); // the directory: one sector, no chain
            let mut start = k + 1;
            for d in &padded {
                let n = d.len() / S;
                for i in 0..n {
                    entry(start + i, if i + 1 == n { 0xFFFF_FFFE } else { (start + i + 1) as u32 });
                }
                start += n;
            }
        }
        // Directory: the root, then the streams, each the next one's right
        // sibling.
        let dir = (k + 1) * S;
        fn put(out: &mut [u8], at: usize, name: &str, kind: u8, start: u32, size: u64) {
            let units: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            for (i, u) in units.iter().enumerate() {
                out[at + i * 2..at + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            out[at + 64..at + 66].copy_from_slice(&((units.len() * 2) as u16).to_le_bytes());
            out[at + 66] = kind;
            out[at + 67] = 1;
            for i in 0..3 {
                out[at + 68 + i * 4..at + 72 + i * 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
            }
            out[at + 116..at + 120].copy_from_slice(&start.to_le_bytes());
            out[at + 120..at + 128].copy_from_slice(&size.to_le_bytes());
        }
        put(&mut out, dir, "Root Entry", 5, 0xFFFF_FFFE, 0);
        out[dir + 76..dir + 80].copy_from_slice(&1u32.to_le_bytes()); // root's child
        let mut at = k + 1;
        for (i, (name, _)) in streams.iter().enumerate() {
            let entry_at = dir + (i + 1) * 128;
            put(&mut out, entry_at, name, 2, at as u32, padded[i].len() as u64);
            let right = if i + 1 < streams.len() { (i + 2) as u32 } else { 0xFFFF_FFFF };
            out[entry_at + 72..entry_at + 76].copy_from_slice(&right.to_le_bytes());
            at += padded[i].len() / S;
        }
        // The streams' bytes.
        let mut at = (k + 2) * S;
        for d in &padded {
            out[at..at + d.len()].copy_from_slice(d);
            at += d.len();
        }
        out
    }

    fn rec(kind: u16, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    #[test]
    fn a_word_97_file_reads_its_text_fallback() {
        let mut w = vec![0u8; 4096];
        w[0..2].copy_from_slice(&0xA5ECu16.to_le_bytes());
        w[2..4].copy_from_slice(&101u16.to_le_bytes()); // Word 6: no piece table
        w[0x18..0x1C].copy_from_slice(&0x400u32.to_le_bytes());
        w[0x1C..0x20].copy_from_slice(&(0x400u32 + 9).to_le_bytes());
        w[0x400..0x409].copy_from_slice(b"Hello OLE");
        let p = crate::scratch::file("a.doc", &ole("WordDocument", &w));
        let doc = read(&p, Some("doc")).unwrap();
        let Body::Text { text, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert!(text.contains("Hello OLE"), "{text}");
    }

    /// A Word 97 document whose text is past the text cap: the body is
    /// the cap's head, the word count is the file's true one, and the
    /// note says the rest is not shown.
    #[test]
    fn a_huge_word_97_text_is_capped_and_says_so() {
        let mut w = vec![0u8; 0x400 + 3 * 1024 * 1024];
        w[0..2].copy_from_slice(&0xA5ECu16.to_le_bytes());
        w[2..4].copy_from_slice(&101u16.to_le_bytes()); // Word 6: no piece table
        w[0x18..0x1C].copy_from_slice(&0x400u32.to_le_bytes());
        w[0x1C..0x20].copy_from_slice(&(0x400u32 + 3 * 1024 * 1024).to_le_bytes());
        w[0x400..].fill(b'a');
        let p = crate::scratch::file("huge.doc", ole("WordDocument", &w));
        let doc = read(&p, Some("doc")).unwrap();
        let Body::Text { text, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert!(text.len() <= crate::schema::TEXT_CAP, "only the head is shown: {}", text.len());
        assert!(doc.notes.iter().any(|n| n.contains("only the first 2 MB")), "{:?}", doc.notes);
    }

    /// A docx whose paragraph text is past the text cap: the body is the
    /// cap's head, and the note says so.
    #[test]
    fn a_huge_docx_text_is_capped_and_says_so() {
        let xml = format!(
            "<w:document><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:document>",
            "x".repeat(3 * 1024 * 1024)
        );
        let p = crate::scratch::file("huge.docx", zip::tests::stored_zip("word/document.xml", xml.as_bytes()));
        let doc = read(&p, Some("docx")).unwrap();
        let Body::Text { text, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert!(text.len() <= crate::schema::TEXT_CAP, "only the head is shown: {}", text.len());
        assert!(doc.notes.iter().any(|n| n.contains("only the first 2 MB")), "{:?}", doc.notes);
    }

    #[test]
    fn a_password_protected_office_file_says_so() {
        let p = crate::scratch::file(
            "secret.docx",
            &ole_streams(&[("EncryptionInfo", b"cipher header"), ("EncryptedPackage", b"ciphertext")]),
        );
        let doc = read(&p, Some("docx")).unwrap();
        assert_eq!(doc.summary, "Encrypted Office document");
        assert!(doc.meta.iter().any(|m| m.k == "streams" && m.v.contains("EncryptedPackage")));
        let Body::Unsupported { why, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(why, "password-protected Office document");
        assert!(doc.notes.iter().any(|n| n.contains("encrypted")));
    }

    #[test]
    fn a_password_protected_word_file_says_so() {
        let mut w = vec![0u8; 4096];
        w[0..2].copy_from_slice(&0xA5ECu16.to_le_bytes());
        w[2..4].copy_from_slice(&193u16.to_le_bytes());
        w[10..12].copy_from_slice(&0x0100u16.to_le_bytes()); // fEncrypted
        w[0x400..0x409].copy_from_slice(b"not plain");
        let p = crate::scratch::file("secret.doc", &ole("WordDocument", &w));
        let doc = read(&p, Some("doc")).unwrap();
        assert_eq!(doc.summary, "Encrypted Word document");
        let Body::Unsupported { why, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(why, "password-protected Word document");
    }

    #[test]
    fn a_password_protected_excel_file_says_so() {
        let bof = [0x00, 0x06, 0x05, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut w = Vec::new();
        w.extend(rec(0x0809, &bof));
        w.extend(rec(0x002F, &[0x01, 0x00, 0, 0]));
        let p = crate::scratch::file("secret.xls", &ole("Workbook", &w));
        let doc = read(&p, Some("xls")).unwrap();
        assert_eq!(doc.summary, "Encrypted Excel workbook");
        let Body::Unsupported { why, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(why, "password-protected Excel workbook");
    }

    #[test]
    fn a_powerpoint_slide_container_is_read_through() {
        // A slide container (recVer 0xF) holding one TextCharsAtom: the
        // text lives inside the body, not beside it.
        let text: Vec<u8> = "Hello slide".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let mut atom = Vec::new();
        atom.extend(0u16.to_le_bytes()); // recVer
        atom.extend(0x0FA0u16.to_le_bytes()); // TextCharsAtom
        atom.extend((text.len() as u32).to_le_bytes());
        atom.extend(text);
        let mut slide = Vec::new();
        slide.extend(0x000Fu16.to_le_bytes()); // recVer 0xF: a container
        slide.extend(0x03E8u16.to_le_bytes()); // Slide
        slide.extend((atom.len() as u32).to_le_bytes());
        slide.extend(atom);
        assert_eq!(ppt_text(&slide), "Hello slide");
    }

    #[test]
    fn an_excel_97_file_reads_its_sheet() {
        let mut sst = Vec::new();
        sst.extend_from_slice(&1u32.to_le_bytes());
        sst.extend_from_slice(&1u32.to_le_bytes());
        sst.extend_from_slice(&2u16.to_le_bytes());
        sst.push(0);
        sst.extend_from_slice(b"Hi");
        let bof = [0x00, 0x06, 0x05, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let sheet = [0x00, 0x06, 0x10, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let label = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut w = Vec::new();
        w.extend(rec(0x0809, &bof));
        w.extend(rec(0x00FC, &sst));
        w.extend(rec(0x0809, &sheet));
        w.extend(rec(0x00FD, &label));
        w.extend(rec(0x000A, &[]));
        let p = crate::scratch::file("a.xls", &ole("Workbook", &w));
        let doc = read(&p, Some("xls")).unwrap();
        let Body::Table { columns, rows, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(columns, ["col 1"]);
        assert_eq!(rows, vec![vec!["Hi".to_string()]]);
    }
}
