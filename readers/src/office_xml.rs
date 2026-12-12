//! Documents written as XML, or as a ZIP of XML: the hooks that tell
//! them by their root or their members, what the readers share, and the
//! ones that are data more than pages (a Gnumeric workbook, an
//! Evernote export, a PDF form's data).

use crate::office_kit::{Ev, Grid, cell_at, column_name, esc, events, html_text, local, workbook};
use crate::schema::{Body, Card, Doc, ROW_CAP, TEXT_CAP};
use crate::sig::Hit;
use crate::{util, zip};
use std::collections::HashMap;

/// Read one of this module's formats (`id`) from the file's `bytes`.
pub fn read(doc: Doc, id: &str, bytes: &[u8]) -> Result<Doc, String> {
    // Any of the XML ones may be gzipped (AbiWord's `.zabw`, Gnumeric's default).
    let raw = if bytes.starts_with(b"\x1f\x8b") { zip::gunzip(bytes)? } else { bytes.to_vec() };
    let xml = util::decode(&raw).0;
    drop(raw);
    if !events(&xml).any(|e| matches!(e, Ev::Open(_))) {
        return Err(format!("{}: no XML element was found: the file is cut or not XML", doc.summary));
    }
    Ok(match id {
        "abw" | "zabw" => crate::office_flow::abw(doc, &xml),
        "docbook" => crate::office_flow::docbook(doc, &xml),
        "gnumeric" => gnumeric(doc, &xml),
        "enex" => enex(doc, &xml),
        "xfdf" => xfdf(doc, &xml),
        _ => return Err(format!("{}: this reader does not open it", doc.summary)),
    })
}

// ---- detection ----

/// The format an XML text's root element names, if it is one of these.
fn root(text: &str) -> Option<&'static str> {
    let s = text.trim_start_matches('\u{feff}').trim_start();
    if !s.starts_with('<') {
        return None;
    }
    let mut ev = events(s);
    let tag = loop {
        match ev.next()? {
            Ev::Open(t) => break t,
            Ev::Text(t) if t.trim().is_empty() => {}
            _ => return None,
        }
    };
    // The DOCTYPE and the root's own attributes (its namespaces).
    let prolog = s.get(..ev.at())?.to_ascii_lowercase();
    Some(match tag.name {
        "en-export" => "enex",
        "xfdf" => "xfdf",
        "gnm:Workbook" => "gnumeric",
        "Workbook" if prolog.contains("gnumeric.org") => "gnumeric",
        "abiword" => "abw",
        // DocBook's roots are common words: its namespace or DOCTYPE says it.
        "book" | "article" | "chapter" | "section" | "part" | "refentry" | "set" | "appendix"
            if prolog.contains("docbook") =>
        {
            "docbook"
        }
        _ => return None,
    })
}

/// The first 64 KB of `head` as text.
fn lossy(head: &[u8]) -> String {
    String::from_utf8_lossy(&head[..head.len().min(64 * 1024)]).into_owned()
}

/// By signature, when no core signature matched.
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// A closer look at what the core named `id`: an XML root, or the root
/// inside a gzip stream (Gnumeric writes its workbooks gzipped).
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "xml" => root(&lossy(head)).map(|id| (id, "its XML root")),
        "gzip" => {
            use std::io::Read as _;
            let mut start = Vec::new();
            // A cut stream still gives its first bytes: the error is not the answer.
            let _ = flate2::read::GzDecoder::new(head).take(8192).read_to_end(&mut start);
            match root(&lossy(&start))? {
                "gnumeric" => Some(("gnumeric", "gzipped Gnumeric XML")),
                "abw" => Some(("zabw", "gzipped AbiWord XML")),
                _ => None,
            }
        }
        _ => None,
    }
}

/// None of these is a ZIP.
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead; `true` marks a weak lead.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    root(text).map(|id| ((id, "its XML root"), false))
}

// ---- what the readers share ----

/// Text with every run of white space one space, its ends trimmed.
pub(crate) fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `doc` with the fact `k`, when the file gave it a value.
pub(crate) fn fact(doc: Doc, k: &str, v: &str) -> Doc {
    let v = squeeze(v);
    if v.is_empty() || doc.meta.iter().any(|m| m.k == k) { doc } else { doc.meta(k, v) }
}

/// `20240102T030405Z` as `2024-01-02 03:04:05 UTC`; anything else as written.
pub(crate) fn stamp(s: &str) -> String {
    let s = s.trim();
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    if b.len() >= 15 && digits(0..8) && b[8] == b'T' && digits(9..15) {
        let utc = if s.ends_with('Z') { " UTC" } else { "" };
        format!("{}-{}-{} {}:{}:{}{utc}", &s[..4], &s[4..6], &s[6..8], &s[9..11], &s[11..13], &s[13..15])
    } else {
        s.to_string()
    }
}

// ---- Gnumeric ----

/// A Gnumeric workbook: every sheet's cells, formulas and merged regions.
fn gnumeric(doc: Doc, xml: &str) -> Doc {
    let label = doc.summary.clone();
    let mut doc = doc;
    let mut grids: Vec<Grid> = Vec::new();
    let mut grid: Option<Grid> = None;
    // A shared expression: where its text stands, and the text.
    let mut shared: HashMap<String, (usize, usize, String)> = HashMap::new();
    // The sheet's style regions with a number format: rows, columns, code.
    let mut formats: Vec<([usize; 4], String)> = Vec::new();
    let mut region: Option<[usize; 4]> = None;
    let mut date1904 = false;
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        let t = match e {
            Ev::Open(t) => t,
            Ev::Close(n) if local(n) == "Sheet" => {
                grids.extend(grid.take());
                continue;
            }
            _ => continue,
        };
        let num = |k: &str| t.attr(k).and_then(|v| v.trim().parse::<usize>().ok());
        match t.local() {
            "Version" => doc = fact(doc, "written by", &format!("Gnumeric {}", t.attr("Full").unwrap_or_default())),
            "DateConvention" if !t.empty => date1904 = ev.text_until_close(t.name).contains("1904"),
            "title" | "creator" | "initial-creator" | "creation-date" | "date" if grid.is_none() && !t.empty => {
                let key = match t.local() {
                    "title" => "title",
                    "creator" | "initial-creator" => "author",
                    "creation-date" => "made",
                    _ => "changed",
                };
                doc = fact(doc, key, &ev.text_until_close(t.name));
            }
            "Sheet" => {
                let mut g = Grid::new("");
                g.hidden = t.attr("Visibility").is_some_and(|v| v != "GNM_SHEET_VISIBILITY_VISIBLE");
                grids.extend(grid.replace(g));
                shared.clear();
                formats.clear();
            }
            "Name" if !t.empty => {
                let name = ev.text_until_close(t.name);
                if let Some(g) = grid.as_mut().filter(|g| g.name.is_empty()) {
                    g.name = squeeze(&name);
                }
            }
            "StyleRegion" => {
                region = (|| Some([num("startRow")?, num("endRow")?, num("startCol")?, num("endCol")?]))();
            }
            "Style" => {
                if let (Some(r), Some(code)) = (region.take(), t.attr("Format"))
                    && code != "General"
                    && formats.len() < 512
                {
                    formats.push((r, code));
                }
            }
            "Cell" => {
                let (Some(row), Some(col)) = (num("Row"), num("Col")) else { continue };
                let text = if t.empty { String::new() } else { ev.text_until_close(t.name) };
                let Some(g) = grid.as_mut() else { continue };
                let expr = t.attr("ExprID");
                // Gnumeric stores no computed value: the formula is the cell.
                let formula = if text.starts_with('=') {
                    if let Some(id) = expr.filter(|_| shared.len() < 10_000) {
                        shared.insert(id, (row, col, text.clone()));
                    }
                    Some(text.clone())
                } else if text.is_empty() {
                    expr.and_then(|id| shared.get(&id))
                        .map(|(r, c, f)| shift(f, row as i64 - *r as i64, col as i64 - *c as i64))
                } else {
                    None
                };
                match formula {
                    Some(f) => {
                        g.set(row, col, f.clone());
                        g.formula(row, col, f);
                    }
                    None => {
                        let shown = match t.attr("ValueType").as_deref() {
                            Some("10") => String::new(),
                            Some("30" | "40") => {
                                let code = t.attr("ValueFormat").filter(|c| c != "General").or_else(|| {
                                    let within =
                                        |r: &[usize; 4]| (r[0]..=r[1]).contains(&row) && (r[2]..=r[3]).contains(&col);
                                    formats.iter().rev().find(|(r, _)| within(r)).map(|(_, c)| c.clone())
                                });
                                match (code, text.trim().parse::<f64>()) {
                                    (Some(code), Ok(v)) => crate::office_numfmt::format(v, &code, date1904),
                                    _ => text,
                                }
                            }
                            _ => text,
                        };
                        g.set(row, col, shown);
                    }
                }
            }
            "Merge" if !t.empty => {
                let range = ev.text_until_close(t.name);
                if let (Some(g), Some((from, to))) = (grid.as_mut(), range.split_once(':'))
                    && let (Some((r0, c0)), Some((r1, c1))) = (cell_at(from), cell_at(to))
                    && r1 >= r0
                    && c1 >= c0
                {
                    g.merge(r0, c0, r1 - r0 + 1, c1 - c0 + 1);
                }
            }
            _ => {}
        }
    }
    grids.extend(grid);
    for (i, g) in grids.iter_mut().enumerate() {
        if g.name.is_empty() {
            g.name = format!("Sheet {}", i + 1);
        }
    }
    workbook(doc, &label, grids)
}

/// A shared formula as the cell `rows` down and `cols` right of its own
/// reads it: its relative references moved, its `$` ones and its quoted
/// text left alone.
fn shift(formula: &str, rows: i64, cols: i64) -> String {
    let b = formula.as_bytes();
    let mut out = String::with_capacity(formula.len());
    let mut quote = None;
    let mut i = 0;
    while let Some(c) = formula.get(i..).and_then(|rest| rest.chars().next()) {
        let before = i.checked_sub(1).and_then(|p| b.get(p)).copied().unwrap_or(b' ');
        let free = !(before.is_ascii_alphanumeric() || matches!(before, b'_' | b'.' | b'$'));
        if quote.is_none()
            && free
            && let Some((len, moved)) = reference(&formula[i..], rows, cols)
        {
            out.push_str(&moved);
            i += len;
            continue;
        }
        match quote {
            Some(q) if q == c => quote = None,
            None if c == '"' || c == '\'' => quote = Some(c),
            _ => {}
        }
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// The cell reference `s` starts with (`B3`, `$B3`, `B$3`), moved: its
/// length as written, and how it reads after the move.
fn reference(s: &str, rows: i64, cols: i64) -> Option<(usize, String)> {
    let b = s.as_bytes();
    let mut at = 0;
    let col_fixed = b.first() == Some(&b'$');
    at += usize::from(col_fixed);
    let letters = b.get(at..)?.iter().take_while(|c| c.is_ascii_uppercase()).count();
    let col_text = s.get(at..at + letters)?;
    at += letters;
    let row_fixed = b.get(at) == Some(&b'$');
    at += usize::from(row_fixed);
    let digits = b.get(at..)?.iter().take_while(|c| c.is_ascii_digit()).count();
    let row_text = s.get(at..at + digits)?;
    at += digits;
    let after = b.get(at).copied().unwrap_or(b' ');
    if !(1..=3).contains(&letters)
        || !(1..=7).contains(&digits)
        || after.is_ascii_alphanumeric()
        || matches!(after, b'_' | b'(' | b'.' | b'!')
    {
        return None;
    }
    let (row, col) = cell_at(&format!("{col_text}{row_text}"))?;
    let row = if row_fixed { row as i64 } else { row as i64 + rows };
    let col = if col_fixed { col as i64 } else { col as i64 + cols };
    if row < 0 || col < 0 {
        return None;
    }
    let dollar = |fixed| if fixed { "$" } else { "" };
    Some((at, format!("{}{}{}{}", dollar(col_fixed), column_name(col as usize), dollar(row_fixed), row + 1)))
}

// ---- Evernote ----

/// The most notes one export shows.
const NOTE_CAP: usize = 2_000;
/// The most text one note's card holds, in chars.
const NOTE_TEXT: usize = 6_000;
/// A card's line, kept under the field cap so no line is clipped in its middle.
const LINE: usize = 360;

/// One note being read.
#[derive(Default)]
struct Note {
    title: String,
    facts: Vec<String>,
    tags: Vec<String>,
    files: Vec<String>,
    text: Vec<String>,
}

/// An Evernote export: a card a note, its facts and its text.
fn enex(doc: Doc, xml: &str) -> Doc {
    let label = doc.summary.clone();
    let mut doc = doc;
    let mut cards: Vec<Card> = Vec::new();
    let (mut total, mut attachments, mut budget, mut in_resource) = (0usize, 0usize, TEXT_CAP, false);
    let mut note: Option<Note> = None;
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        let t = match e {
            Ev::Open(t) => t,
            Ev::Close("resource") => {
                in_resource = false;
                continue;
            }
            Ev::Close("note") => {
                if let Some(n) = note.take() {
                    cards.push(note_card(n));
                }
                continue;
            }
            _ => continue,
        };
        match t.name {
            "en-export" => {
                doc = fact(doc, "exported", &stamp(&t.attr("export-date").unwrap_or_default()));
                let app =
                    format!("{} {}", t.attr("application").unwrap_or_default(), t.attr("version").unwrap_or_default());
                doc = fact(doc, "written by", &app);
            }
            "note" => {
                total += 1;
                in_resource = false;
                note = (cards.len() < NOTE_CAP).then(Note::default);
            }
            "resource" if !t.empty => {
                in_resource = true;
                attachments += 1;
                if let Some(n) = note.as_mut() {
                    n.files.push(String::new());
                }
            }
            // A resource's bytes are not shown: stepped over.
            "data" | "recognition" | "alternate-data" if !t.empty => _ = ev.raw_until_close(t.name),
            _ if t.empty => {}
            "content" => {
                let enml = ev.text_until_close(t.name);
                if let Some(n) = note.as_mut() {
                    n.text = enml_lines(&enml, &mut budget);
                }
            }
            "mime" | "file-name" if in_resource => {
                let value = squeeze(&ev.text_until_close(t.name));
                if let Some(file) = note.as_mut().and_then(|n| n.files.last_mut()) {
                    // The file's name first, its kind after it.
                    *file = match (t.name, file.is_empty()) {
                        (_, true) => value,
                        ("mime", false) => format!("{file} ({value})"),
                        _ => format!("{value} ({file})"),
                    };
                }
            }
            "title" | "created" | "updated" | "tag" | "author" | "source" | "source-url" | "source-application"
                if !in_resource =>
            {
                let value = squeeze(&ev.text_until_close(t.name));
                let Some(n) = note.as_mut().filter(|_| !value.is_empty()) else { continue };
                match t.name {
                    "title" => n.title = value,
                    "tag" => n.tags.push(value),
                    "created" | "updated" => n.facts.push(format!("{}: {}", t.name, stamp(&value))),
                    "source-url" => n.facts.push(format!("source: {value}")),
                    "source" | "source-application" => n.facts.push(format!("made with: {value}")),
                    name => n.facts.push(format!("{name}: {value}")),
                }
            }
            _ => {}
        }
    }
    // A cut export's last note is still a note.
    cards.extend(note.map(note_card));
    if total > cards.len() {
        doc = doc.note(format!("the first {} of {total} notes are shown", cards.len()));
    }
    if budget == 0 {
        doc = doc.note("only the first 2 MB of the notes' text are shown");
    }
    let mut summary = format!("{label} · {}", util::counted(total, "note", "notes"));
    if attachments > 0 {
        summary.push_str(&format!(" · {}", util::counted(attachments, "attachment", "attachments")));
        doc = doc.meta("attachments", attachments.to_string()).note("the notes' attachments are named, not shown");
    }
    if cards.is_empty() {
        return doc.body(Body::unsupported(format!("{label}: it holds no note")));
    }
    doc.meta("notes", total.to_string()).summary(summary).body(Body::Cards { cards })
}

/// A note as its card: its facts first, then its text.
fn note_card(n: Note) -> Card {
    let mut lines = n.facts;
    if !n.tags.is_empty() {
        lines.push(format!("tags: {}", n.tags.join(", ")));
    }
    if !n.files.is_empty() {
        let names: Vec<&str> = n.files.iter().map(String::as_str).filter(|f| !f.is_empty()).take(8).collect();
        let count = util::counted(n.files.len(), "attachment", "attachments");
        lines.push(if names.is_empty() { count } else { format!("{count}: {}", names.join(", ")) });
    }
    lines.extend(n.text);
    Card { kind: "note".into(), title: if n.title.is_empty() { "(untitled)".into() } else { n.title }, lines }
}

/// A note's ENML (XHTML with Evernote's own tags) as text lines: a block
/// a line, a to-do its box, a media its kind. `budget` is the text every
/// note shares.
fn enml_lines(enml: &str, budget: &mut usize) -> Vec<String> {
    // The same markup with Evernote's tags said in text: the kit reads the rest.
    let mut html = String::with_capacity(enml.len());
    for e in events(enml) {
        match e {
            Ev::Open(t) if t.name == "en-todo" => {
                html.push_str(if t.attr("checked").is_some_and(|c| c == "true") { "☑ " } else { "☐ " });
            }
            Ev::Open(t) if t.name == "en-media" => {
                html.push_str(&esc(&format!("[attachment: {}]", t.attr("type").unwrap_or_else(|| "file".into()))));
            }
            Ev::Open(t) => html.push_str(&format!("<{}>", t.name)),
            Ev::Close(n) => html.push_str(&format!("</{n}>")),
            Ev::Text(t) => html.push_str(&esc(&t)),
        }
    }
    let mut lines = Vec::new();
    let mut left = NOTE_TEXT.min(*budget);
    for line in html_text(&html).lines().map(squeeze).filter(|l| !l.is_empty()) {
        for piece in wrap(&line, LINE) {
            let len = piece.chars().count();
            if len > left || lines.len() >= 400 {
                lines.push("…".to_string());
                *budget = budget.saturating_sub(NOTE_TEXT.min(*budget) - left);
                return lines;
            }
            left -= len;
            lines.push(piece);
        }
    }
    *budget = budget.saturating_sub(NOTE_TEXT.min(*budget) - left);
    lines
}

/// `line` as lines of at most `width` chars, broken between words.
fn wrap(line: &str, width: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut len = 0;
    for word in line.split(' ') {
        let n = word.chars().count();
        if len > 0 && len + 1 + n > width {
            out.push(String::new());
            len = 0;
        }
        let last = out.last_mut().expect("never empty");
        if len > 0 {
            last.push(' ');
            len += 1;
        }
        last.push_str(word);
        len += n;
    }
    out
}

// ---- XFDF ----

/// A PDF form's data: each field's full name and value, then the
/// annotations, a row each.
fn xfdf(doc: Doc, xml: &str) -> Doc {
    let label = doc.summary.clone();
    let mut doc = doc;
    let mut rows: Vec<Vec<String>> = Vec::new();
    // The fields open: name, values, whether a field is nested in it.
    let mut open: Vec<(String, Vec<String>, bool)> = Vec::new();
    let (mut fields, mut annots, mut in_annots) = (0usize, 0usize, false);
    let mut ev = events(xml);
    let push = |rows: &mut Vec<Vec<String>>, row: Vec<String>| {
        if rows.len() < ROW_CAP {
            rows.push(row);
        }
    };
    while let Some(e) = ev.next() {
        match e {
            Ev::Open(t) if in_annots => {
                annots += 1;
                let page = t.attr("page").and_then(|p| p.trim().parse::<u64>().ok());
                let mut what = t.local().to_string();
                // A page is counted from 0 in the file, from 1 by a person.
                what.extend(page.map(|p| format!(", page {}", p.saturating_add(1))));
                what.extend(t.attr("title").filter(|a| !a.trim().is_empty()).map(|a| format!(", by {}", squeeze(&a))));
                let contents = if t.empty { String::new() } else { annot_text(ev.raw_until_close(t.name)) };
                let contents =
                    if contents.is_empty() { squeeze(&t.attr("subject").unwrap_or_default()) } else { contents };
                push(&mut rows, vec![format!("annotation: {what}"), contents]);
            }
            Ev::Open(t) => match t.local() {
                "f" => doc = fact(doc, "form of", &t.attr("href").unwrap_or_default()),
                "ids" => {
                    doc = fact(doc, "id", &t.attr("original").unwrap_or_default());
                    doc = fact(doc, "changed id", &t.attr("modified").unwrap_or_default());
                }
                "annots" => in_annots = !t.empty,
                "field" => {
                    if let Some(parent) = open.last_mut() {
                        parent.2 = true;
                    }
                    // A parent's name is already its whole path.
                    let parent = open.last().map_or("", |f| f.0.as_str());
                    let own = squeeze(&t.attr("name").unwrap_or_default());
                    let full =
                        [parent, own.as_str()].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(".");
                    if t.empty {
                        fields += 1;
                        push(&mut rows, vec![full, String::new()]);
                    } else if open.len() < 64 {
                        open.push((full, Vec::new(), false));
                    } else {
                        // Nesting past any real form: stepped over.
                        ev.raw_until_close(t.name);
                    }
                }
                "value" if !t.empty => {
                    let value = ev.text_until_close(t.name);
                    if let Some(f) = open.last_mut() {
                        f.1.push(value.trim().to_string());
                    }
                }
                "value-richtext" if !t.empty => {
                    let value = squeeze(&html_text(ev.raw_until_close(t.name)));
                    if let Some(f) = open.last_mut() {
                        f.1.push(value);
                    }
                }
                _ => {}
            },
            Ev::Close(n) if local(n) == "annots" => in_annots = false,
            Ev::Close(n) if local(n) == "field" => {
                if let Some((name, values, parent)) = open.pop()
                    && (!parent || !values.is_empty())
                {
                    fields += 1;
                    push(&mut rows, vec![name, values.join(", ")]);
                }
            }
            _ => {}
        }
    }
    // A file cut inside its fields still shows the ones it opened.
    while let Some((name, values, parent)) = open.pop() {
        if !parent || !values.is_empty() {
            fields += 1;
            push(&mut rows, vec![name, values.join(", ")]);
        }
    }
    let total = fields + annots;
    if total > rows.len() {
        doc = doc.note(format!("the first {} of {total} rows are shown", rows.len()));
    }
    let mut summary = format!("{label} · {}", util::counted(fields, "field", "fields"));
    if annots > 0 {
        summary.push_str(&format!(" · {}", util::counted(annots, "annotation", "annotations")));
        doc = doc.meta("annotations", annots.to_string());
    }
    if rows.is_empty() {
        return doc.body(Body::unsupported(format!("{label}: it holds no field and no annotation")));
    }
    let columns = vec!["field".to_string(), "value".to_string()];
    doc.meta("fields", fields.to_string()).summary(summary).body(Body::Table { columns, rows, total, mono: false })
}

/// An annotation's own text: its `contents`, plain or rich.
fn annot_text(raw: &str) -> String {
    let mut ev = events(raw);
    while let Some(e) = ev.next() {
        if let Ev::Open(t) = e
            && !t.empty
        {
            match t.local() {
                "contents" => return squeeze(&ev.text_until_close(t.name)),
                "contents-richtext" => return squeeze(&html_text(ev.raw_until_close(t.name))),
                // A popup or a reply is another annotation's business.
                _ => _ = ev.raw_until_close(t.name),
            }
        }
    }
    String::new()
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_name;

    pub(crate) fn read_as(name: &str, bytes: &[u8], id: &str) -> Doc {
        let file = crate::scratch::file(name, bytes);
        crate::office::read(&file, Some(id)).unwrap()
    }

    fn gz(text: &str) -> Vec<u8> {
        use std::io::Write as _;
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(text.as_bytes()).unwrap();
        enc.finish().unwrap()
    }

    const GNUMERIC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
        <gnm:Workbook xmlns:gnm=\"http://www.gnumeric.org/v10.dtd\">\
        <gnm:Version Epoch=\"1\" Major=\"12\" Minor=\"55\" Full=\"1.12.55\"/>\
        <gnm:Sheets><gnm:Sheet Visibility=\"GNM_SHEET_VISIBILITY_VISIBLE\"><gnm:Name>Sales</gnm:Name>\
        <gnm:Cells>\
        <gnm:Cell Row=\"0\" Col=\"0\" ValueType=\"60\">Item &amp; price</gnm:Cell>\
        <gnm:Cell Row=\"1\" Col=\"0\" ValueType=\"40\">3.5</gnm:Cell>\
        <gnm:Cell Row=\"1\" Col=\"1\" ValueType=\"20\">TRUE</gnm:Cell>\
        <gnm:Cell Row=\"1\" Col=\"2\" ValueType=\"10\"></gnm:Cell>\
        <gnm:Cell Row=\"2\" Col=\"0\">=sum(A1:A2)</gnm:Cell>\
        <gnm:Cell Row=\"3\" Col=\"1\" ExprID=\"1\">=A1*$B$2+\"A1\"</gnm:Cell>\
        <gnm:Cell Row=\"4\" Col=\"2\" ExprID=\"1\"/>\
        </gnm:Cells><gnm:MergedRegions><gnm:Merge>A1:B1</gnm:Merge></gnm:MergedRegions></gnm:Sheet>\
        <gnm:Sheet Visibility=\"GNM_SHEET_VISIBILITY_HIDDEN\"><gnm:Name>Hidden</gnm:Name><gnm:Cells>\
        <gnm:Cell Row=\"0\" Col=\"0\" ValueType=\"50\">#DIV/0!</gnm:Cell></gnm:Cells></gnm:Sheet>\
        </gnm:Sheets></gnm:Workbook>";

    #[test]
    fn a_gnumeric_workbook_is_its_sheets_formulas_and_merges() {
        for bytes in [GNUMERIC.as_bytes().to_vec(), gz(GNUMERIC)] {
            assert_eq!(detect_name(&bytes, "x.bin").format.id, "gnumeric");
            let doc = read_as("a.gnumeric", &bytes, "gnumeric");
            let Body::Sheets { sheets } = &doc.body else { panic!("{:?}", doc.body) };
            assert_eq!(sheets.len(), 2);
            let s = &sheets[0];
            assert_eq!((s.name.as_str(), s.hidden, sheets[1].hidden), ("Sales", false, true));
            assert_eq!(s.rows[0][0], "Item & price");
            assert_eq!(s.rows[1], ["3.5", "TRUE", ""]);
            assert_eq!(s.rows[2][0], "=sum(A1:A2)");
            // A shared expression reads from its own cell: one down, one right.
            assert_eq!(s.rows[4][2], "=B2*$B$2+\"A1\"");
            assert_eq!((s.formulas.len(), s.merges.as_slice()), (3, &[[0, 0, 1, 2]][..]));
            assert_eq!(sheets[1].rows[0][0], "#DIV/0!");
            assert!(doc.meta.iter().any(|m| m.k == "written by" && m.v == "Gnumeric 1.12.55"));
        }
        assert_eq!(shift("=LOG10(A1)+Sheet2!C3+AB$1", 1, 1), "=LOG10(B2)+Sheet2!D4+AC$1");
        assert_eq!(shift("=A1", -1, 0), "=A1");
        let cut = &GNUMERIC[..GNUMERIC.len() / 2];
        assert!(matches!(read_as("cut.gnumeric", cut.as_bytes(), "gnumeric").body, Body::Sheets { .. }));
    }

    #[test]
    fn an_evernote_export_is_a_card_a_note() {
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE en-export SYSTEM \
            \"http://xml.evernote.com/pub/evernote-export4.dtd\">\n<en-export export-date=\"20240102T030405Z\" \
            application=\"Evernote\" version=\"10.5\"><note><title>Shopping</title><created>20231224T101500Z</created>\
            <tag>home</tag><tag>list</tag><note-attributes><author>Ann</author><source-url>https://x.example/</source-url>\
            </note-attributes><content><![CDATA[<?xml version=\"1.0\"?><!DOCTYPE en-note SYSTEM \"enml2.dtd\">\
            <en-note><div>Buy &amp; bring&nbsp;home</div><div><en-todo checked=\"true\"/>Milk</div>\
            <div><en-todo/>Eggs</div><en-media type=\"image/png\" hash=\"0\"/></en-note>]]></content>\
            <resource><data encoding=\"base64\">AAAA</data><mime>image/png</mime><resource-attributes>\
            <file-name>shot.png</file-name><source-url>no</source-url></resource-attributes></resource></note>\
            <note><title>Two</title><content><![CDATA[<en-note>second</en-note>]]></content></note></en-export>";
        assert_eq!(detect_name(xml.as_bytes(), "x").format.id, "enex");
        let doc = read_as("a.enex", xml.as_bytes(), "enex");
        let Body::Cards { cards } = &doc.body else { panic!() };
        assert_eq!((cards.len(), cards[0].title.as_str(), cards[0].kind.as_str()), (2, "Shopping", "note"));
        assert_eq!(
            cards[0].lines,
            [
                "created: 2023-12-24 10:15:00 UTC",
                "author: Ann",
                "source: https://x.example/",
                "tags: home, list",
                "1 attachment: shot.png (image/png)",
                "Buy & bring home",
                "☑ Milk",
                "☐ Eggs[attachment: image/png]"
            ]
        );
        assert_eq!(cards[1].lines, ["second"]);
        assert!(doc.summary.ends_with("2 notes · 1 attachment"), "{}", doc.summary);
        assert!(doc.meta.iter().any(|m| m.k == "exported" && m.v == "2024-01-02 03:04:05 UTC"));
        // A long note is cut, and no line is longer than a field.
        let long = format!(
            "<en-export><note><title>L</title><content><![CDATA[<en-note>{}</en-note>]]></content></note>",
            "word ".repeat(5_000)
        );
        let Body::Cards { cards } = read_as("long.enex", long.as_bytes(), "enex").body else { panic!() };
        assert_eq!(cards[0].lines.last().map(String::as_str), Some("…"));
        assert!(cards[0].lines.iter().all(|l| l.chars().count() <= LINE));
        assert!(matches!(read_as("none.enex", b"<en-export>", "enex").body, Body::Unsupported { .. }));
        assert_eq!(stamp("2024"), "2024");
    }

    #[test]
    fn a_pdf_forms_data_is_its_fields_and_annotations() {
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><xfdf xmlns=\"http://ns.adobe.com/xfdf/\" xml:space=\"preserve\">\
            <f href=\"form.pdf\"/><ids original=\"AB12\" modified=\"CD34\"/><fields><field name=\"person\">\
            <field name=\"first\"><value>Ann</value></field><field name=\"last\"><value>Lee &amp; Co</value></field></field>\
            <field name=\"pets\"><value>cat</value><value>dog</value></field><field name=\"empty\"/></fields>\
            <annots><text page=\"0\" title=\"Bob\" rect=\"1,2,3,4\"><contents>Check this</contents>\
            <popup page=\"0\"/></text><highlight page=\"2\"><contents-richtext><body><p>Rich <b>note</b></p></body>\
            </contents-richtext></highlight></annots></xfdf>";
        assert_eq!(detect_name(xml.as_bytes(), "x").format.id, "xfdf");
        let doc = read_as("a.xfdf", xml.as_bytes(), "xfdf");
        let Body::Table { columns, rows, total, .. } = &doc.body else { panic!() };
        assert_eq!((columns.as_slice(), *total), (&["field".to_string(), "value".to_string()][..], 6));
        assert_eq!(
            rows.iter().map(|r| (r[0].as_str(), r[1].as_str())).collect::<Vec<_>>(),
            [
                ("person.first", "Ann"),
                ("person.last", "Lee & Co"),
                ("pets", "cat, dog"),
                ("empty", ""),
                ("annotation: text, page 1, by Bob", "Check this"),
                ("annotation: highlight, page 3", "Rich note"),
            ]
        );
        assert!(doc.meta.iter().any(|m| m.k == "form of" && m.v == "form.pdf"));
        assert!(doc.summary.ends_with("4 fields · 2 annotations"), "{}", doc.summary);
        let deep = format!("<xfdf><fields>{}<value>v</value>", "<field name=\"a\">".repeat(300));
        // Nesting past any real form is stepped over, never followed.
        let _ = read_as("deep.xfdf", deep.as_bytes(), "xfdf");
        assert!(matches!(read_as("none.xfdf", b"<xfdf><fields/>", "xfdf").body, Body::Unsupported { .. }));
    }

    #[test]
    fn the_hooks_tell_each_format_by_its_content() {
        assert_eq!(root("<!-- c -->\n<en-export>"), Some("enex"));
        // A bare root, another vocabulary's workbook, and no XML at all are not ours.
        assert_eq!(root("<book><title>x</title></book>"), None);
        assert_eq!(root("<Workbook xmlns=\"urn:schemas-microsoft-com:office:spreadsheet\">"), None);
        assert_eq!((root("plain"), root("<"), root(""), root("<a")), (None, None, None, None));
        assert_eq!(text("<xfdf>").map(|(h, weak)| (h.0, weak)), Some(("xfdf", false)));
        assert_eq!(text("hello"), None);
        assert_eq!(refine("xml", b"<?xml version=\"1.0\"?><xfdf>").map(|h| h.0), Some("xfdf"));
        assert_eq!(refine("gzip", &gz("<gnm:Workbook>")).map(|h| h.0), Some("gnumeric"));
        assert_eq!(refine("gzip", &gz("<html>")), None);
        assert_eq!(refine("gzip", b"\x1f\x8b\x08"), None);
        assert_eq!(zip(&["info.json", "other.md"], b""), None);
        assert_eq!(magic(b"anything"), None);
        // Not XML at all, named as one of these: the reason, not a panic.
        let file = crate::scratch::file("a.enex", b"\x00\x01 not xml");
        assert!(crate::office::read(&file, Some("enex")).is_err());
    }
}
