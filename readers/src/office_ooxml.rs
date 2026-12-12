//! OOXML (Word, Excel, PowerPoint): ZIPs of XML parts. This is the door
//! (which part is the document), what the three share (relationships,
//! properties), and Word's document drawn as the document it is.

use crate::office_kit::{Ev, Events, Pack, Rich, Tag, button_text, esc, events, resolve_path};
use crate::schema::{Body, Doc, TEXT_CAP};
use crate::sig::Hit;
use crate::util;
use std::collections::HashMap;

/// Read an OOXML package (or an Apple iWork one: the same ZIP shape, a
/// preview instead of XML parts).
pub fn read(doc: Doc, id: &str, bytes: &[u8]) -> Result<Doc, String> {
    let pack = Pack::open(bytes)?;
    let doc = properties(doc, &pack).meta("parts", pack.members.to_string());
    Ok(match id {
        "docx" => word(doc, &pack),
        "xlsx" => crate::office_xlsx::read(doc, &pack),
        "pptx" => crate::office_pptx::read(doc, &pack),
        _ => crate::office_pptx::iwork(doc, &pack),
    })
}

/// No signature of its own: the core names OOXML by its members.
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// The core's ZIP walk already says Word, Excel or PowerPoint.
pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// An iWork package by its members: every one holds `Index/Document.iwa`;
/// only a deck holds slides, only a sheet holds tables at its top.
pub fn zip(names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    let has = |prefix: &str| names.iter().any(|n| n.starts_with(prefix));
    if !has("Index/Document.iwa") && !has("Index.zip") {
        return None;
    }
    Some(if has("Index/Slide") || has("Index/MasterSlide") {
        ("keynote", "an iWork package holding slides")
    } else if has("Index/Tables/DataList") && !has("Index/DocumentStylesheet") {
        ("numbers", "an iWork package holding tables")
    } else {
        return None;
    })
}

pub fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

// ---- what the three share ----

/// One relationship of a part: where it points, and whether that is
/// outside the package.
#[derive(Clone, Debug, Default)]
pub struct Rel {
    /// A member's name (resolved against the part), or the outside URL.
    pub target: String,
    pub external: bool,
    /// The relationship type's last word: `image`, `hyperlink`, `slide`…
    pub kind: String,
}

/// A part's relationships by id: `word/document.xml` keeps them in
/// `word/_rels/document.xml.rels`.
pub fn rels(pack: &Pack, part: &str) -> HashMap<String, Rel> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let path = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
    let mut out = HashMap::new();
    let Some(xml) = pack.text(&path) else { return out };
    for ev in events(&xml) {
        let Ev::Open(t) = ev else { continue };
        if t.local() != "Relationship" {
            continue;
        }
        let (Some(id), Some(target)) = (t.attr("Id"), t.attr("Target")) else { continue };
        let external = t.attr("TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("External"));
        let kind = t.attr("Type").unwrap_or_default().rsplit('/').next().unwrap_or_default().to_string();
        let target = if external { target } else { resolve_path(part, &target) };
        out.insert(id, Rel { target, external, kind });
    }
    out
}

/// What a package says of itself, each under its own name: `core.xml`
/// (title, author, dates) and `app.xml` (the application, its counts).
pub(crate) fn properties(mut doc: Doc, pack: &Pack) -> Doc {
    const CORE: [(&str, &str); 11] = [
        ("title", "title"),
        ("subject", "subject"),
        ("creator", "author"),
        ("lastModifiedBy", "last changed by"),
        ("keywords", "keywords"),
        ("description", "description"),
        ("category", "category"),
        ("created", "made"),
        ("modified", "changed"),
        ("lastPrinted", "last printed"),
        ("revision", "revision"),
    ];
    const APP: [(&str, &str); 14] = [
        ("Application", "written by"),
        ("AppVersion", "application version"),
        ("Template", "template"),
        ("Company", "company"),
        ("Manager", "manager"),
        ("Pages", "pages"),
        ("Words", "words"),
        ("Characters", "characters"),
        ("Paragraphs", "paragraphs"),
        ("Lines", "lines"),
        ("Slides", "slides"),
        ("Notes", "slides with notes"),
        ("HiddenSlides", "hidden slides"),
        ("TotalTime", "editing minutes"),
    ];
    for (part, known) in [("docProps/core.xml", &CORE[..]), ("docProps/app.xml", &APP[..])] {
        let Some(xml) = pack.text(part) else { continue };
        let mut ev = events(&xml);
        while let Some(e) = ev.next() {
            let Ev::Open(t) = e else { continue };
            let Some((_, key)) = known.iter().find(|(tag, _)| *tag == t.local()).filter(|_| !t.empty) else { continue };
            let value = ev.text_until_close(t.name);
            let value = value.trim();
            // A count of nothing says nothing.
            if !value.is_empty() && value != "0" && !doc.meta.iter().any(|m| m.k == *key) {
                doc = doc.meta(*key, value.chars().take(300).collect::<String>());
            }
        }
    }
    doc
}

/// `w:val` (or any attribute named `val`) of a tag.
pub fn val(t: &Tag) -> Option<String> {
    t.attr_local("val")
}

/// Whether a toggle element is on: `<w:b/>` is, `<w:b w:val="0"/>` is not.
fn on(t: &Tag) -> bool {
    !matches!(val(t).as_deref(), Some("0" | "false" | "none" | "off"))
}

// ---- Word ----

/// What a paragraph style makes of its paragraphs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Block {
    #[default]
    Plain,
    Heading(u8),
    Title,
    Subtitle,
    Quote,
    Code,
}

#[derive(Clone, Debug, Default)]
struct Style {
    name: String,
    based: String,
    outline: Option<u8>,
    bold: bool,
    italic: bool,
    /// The list its paragraphs belong to: `(numId, level)`.
    list: Option<(String, usize)>,
}

/// The document's styles by id: their names, their outline levels, the
/// list they number with.
fn styles(xml: &str) -> HashMap<String, Style> {
    let mut out = HashMap::new();
    let mut cur: Option<(String, Style)> = None;
    let mut in_rpr = false;
    for ev in events(xml) {
        match ev {
            Ev::Open(t) => match (t.local(), &mut cur) {
                ("style", _) => cur = Some((t.attr_local("styleId").unwrap_or_default(), Style::default())),
                ("name", Some((_, s))) => s.name = val(&t).unwrap_or_default().to_ascii_lowercase(),
                ("basedOn", Some((_, s))) => s.based = val(&t).unwrap_or_default(),
                ("outlineLvl", Some((_, s))) => s.outline = val(&t).and_then(|v| v.parse().ok()),
                ("rPr", _) => in_rpr = !t.empty,
                ("b", Some((_, s))) if in_rpr => s.bold = on(&t),
                ("i", Some((_, s))) if in_rpr => s.italic = on(&t),
                ("numId", Some((_, s))) => {
                    let level = s.list.take().map_or(0, |l| l.1);
                    s.list = val(&t).filter(|v| v != "0").map(|id| (id, level));
                }
                ("ilvl", Some((_, s))) => {
                    let level = val(&t).and_then(|v| v.parse().ok()).unwrap_or(0);
                    s.list = Some((s.list.take().map_or(String::new(), |l| l.0), level));
                }
                _ => {}
            },
            Ev::Close(n) => match crate::office_kit::local(n) {
                "style" => {
                    if let Some((id, s)) = cur.take() {
                        out.insert(id, s);
                    }
                }
                "rPr" => in_rpr = false,
                _ => {}
            },
            Ev::Text(_) => {}
        }
    }
    out
}

/// What the style `id` makes of a paragraph: by its name (`heading 2`,
/// `Title`), else its outline level, its own or the one it is based on.
fn block_of(styles: &HashMap<String, Style>, id: &str) -> Block {
    let mut at = id;
    for _ in 0..8 {
        let Some(s) = styles.get(at) else { break };
        let name = s.name.as_str();
        if let Some(n) = name.strip_prefix("heading ").and_then(|n| n.trim().parse::<u8>().ok()) {
            return Block::Heading(n.clamp(1, 6));
        }
        match name {
            "title" => return Block::Title,
            "subtitle" => return Block::Subtitle,
            "quote" | "intense quote" | "quotations" | "block text" => return Block::Quote,
            "preformatted text" | "html preformatted" | "plain text" | "macro" => return Block::Code,
            _ if name.contains("code") => return Block::Code,
            _ => {}
        }
        if let Some(level) = s.outline.filter(|l| *l < 9) {
            return Block::Heading((level + 1).min(6));
        }
        at = &s.based;
    }
    // A package without `styles.xml` still names its headings by id.
    let lower = id.to_ascii_lowercase();
    match lower.strip_prefix("heading").and_then(|n| n.parse::<u8>().ok()) {
        Some(n) => Block::Heading(n.clamp(1, 6)),
        None if lower == "title" => Block::Title,
        None => Block::Plain,
    }
}

/// The lists by `numId`: each level's number format (`bullet`, `decimal`…).
fn numbering(xml: &str) -> HashMap<String, Vec<String>> {
    let mut abstracts: HashMap<String, Vec<String>> = HashMap::new();
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let (mut cur_abs, mut cur_num, mut level) = (None::<String>, None::<String>, 0usize);
    for ev in events(xml) {
        let Ev::Open(t) = ev else { continue };
        match t.local() {
            "abstractNum" => (cur_abs, cur_num) = (t.attr_local("abstractNumId"), None),
            "num" => (cur_num, cur_abs) = (t.attr_local("numId"), None),
            "lvl" => level = t.attr_local("ilvl").and_then(|v| v.parse().ok()).unwrap_or(0).min(8),
            "numFmt" => {
                if let Some(id) = &cur_abs {
                    let levels = abstracts.entry(id.clone()).or_default();
                    if levels.len() <= level {
                        levels.resize(level + 1, String::new());
                    }
                    levels[level] = val(&t).unwrap_or_default();
                }
            }
            "abstractNumId" => {
                if let (Some(num), Some(id)) = (&cur_num, val(&t)) {
                    out.insert(num.clone(), abstracts.get(&id).cloned().unwrap_or_default());
                }
            }
            _ => {}
        }
    }
    out
}

/// A list level's HTML: its element and, for a numbered one, its `type`.
fn list_tag(format: &str) -> (&'static str, &'static str) {
    match format {
        "bullet" | "none" | "" => ("ul", ""),
        "lowerLetter" => ("ol", " type=\"a\""),
        "upperLetter" => ("ol", " type=\"A\""),
        "lowerRoman" => ("ol", " type=\"i\""),
        "upperRoman" => ("ol", " type=\"I\""),
        _ => ("ol", ""),
    }
}

/// One place HTML is being written: the body, a table cell, a text box,
/// a note. Its open lists are its own.
#[derive(Default)]
pub(crate) struct Frame {
    pub html: String,
    /// The open list levels: `(list id, element)`; an item stays open
    /// for the list nested in it.
    lists: Vec<(String, &'static str)>,
}

impl Frame {
    /// A list item at `level` of list `id` starts: lists open and close
    /// to reach it.
    pub(crate) fn item(&mut self, id: &str, level: usize, tag: (&'static str, &'static str)) {
        let level = level.min(8);
        // Another list at the top level is a new list.
        if self.lists.first().is_some_and(|(open, _)| open != id) && level == 0 {
            self.end_lists();
        }
        while self.lists.len() > level + 1 {
            self.close_list();
        }
        if self.lists.len() == level + 1 {
            self.html.push_str("</li>");
        }
        while self.lists.len() < level + 1 {
            self.html.push_str(&format!("<{}{}>", tag.0, tag.1));
            self.lists.push((id.to_string(), tag.0));
            if self.lists.len() < level + 1 {
                // A level skipped has an item with nothing but the next list.
                self.html.push_str("<li>");
            }
        }
        self.html.push_str("<li>");
    }

    fn close_list(&mut self) {
        if let Some((_, tag)) = self.lists.pop() {
            self.html.push_str(&format!("</li></{tag}>"));
        }
    }

    /// Whatever follows is no list item: every open list closes.
    pub(crate) fn end_lists(&mut self) {
        while !self.lists.is_empty() {
            self.close_list();
        }
    }

    /// A block that joins the one before it when that is the same kind
    /// (`pre`, `blockquote`): lines of code are one block.
    pub(crate) fn joined(&mut self, tag: &str, inner: &str, sep: &str) {
        let close = format!("</{tag}>");
        if self.html.ends_with(&close) {
            self.html.truncate(self.html.len() - close.len());
            self.html.push_str(sep);
        } else {
            self.html.push_str(&format!("<{tag}>"));
        }
        self.html.push_str(inner);
        self.html.push_str(&close);
    }
}

#[derive(Default)]
struct Para {
    inline: String,
    style: String,
    list: Option<(String, usize)>,
    align: &'static str,
    /// A break before or after it: its label.
    before: Option<&'static str>,
    after: Option<&'static str>,
    /// Text boxes anchored in it, shown after it.
    boxes: String,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Run {
    b: bool,
    i: bool,
    u: bool,
    s: bool,
    sup: bool,
    sub: bool,
}

#[derive(Default)]
struct Cell {
    html: String,
    span: usize,
    /// 0: its own cell; 1: starts a vertical merge; 2: continues one.
    merge: u8,
}

#[derive(Default)]
struct Table {
    rows: Vec<(Vec<Cell>, bool)>,
    row: Vec<Cell>,
    header: bool,
}

/// A table's rows as HTML: a cell continued downwards is one cell.
fn table_html(rows: &[(Vec<Cell>, bool)]) -> String {
    // Each row's cells with the grid column they start at.
    let placed: Vec<Vec<(usize, &Cell)>> = rows
        .iter()
        .map(|(cells, _)| {
            let mut at = 0;
            cells
                .iter()
                .map(|c| {
                    let start = at;
                    at += c.span.max(1);
                    (start, c)
                })
                .collect()
        })
        .collect();
    let mut out = String::from("<table>");
    for (r, row) in placed.iter().enumerate() {
        out.push_str("<tr>");
        let tag = if rows[r].1 { "th" } else { "td" };
        for (col, cell) in row {
            if cell.merge == 2 {
                continue;
            }
            let down = if cell.merge == 1 {
                1 + placed[r + 1..]
                    .iter()
                    .take_while(|next| next.iter().any(|(c, cell)| c == col && cell.merge == 2))
                    .count()
            } else {
                1
            };
            out.push_str(&format!("<{tag}"));
            if cell.span > 1 {
                out.push_str(&format!(" colspan=\"{}\"", cell.span.min(1000)));
            }
            if down > 1 {
                out.push_str(&format!(" rowspan=\"{down}\""));
            }
            out.push('>');
            out.push_str(&cell.html);
            out.push_str(&format!("</{tag}>"));
        }
        out.push_str("</tr>");
    }
    out.push_str("</table>");
    out
}

/// A complex field being read: its instruction, and whether its result
/// was opened as a link.
#[derive(Default)]
struct Field {
    instr: String,
    linked: bool,
    in_result: bool,
}

/// The `HYPERLINK "url"` of a field instruction.
fn field_link(instr: &str) -> Option<String> {
    let rest = instr.trim().strip_prefix("HYPERLINK")?.trim();
    let url = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => rest.split_whitespace().next()?,
    };
    (!url.is_empty() && !url.starts_with('\\')).then(|| url.to_string())
}

/// An id safe inside this page: letters, digits, `-` and `_` of a name.
fn anchor(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(80).collect()
}

/// A Word document being drawn.
struct Word<'a> {
    pack: &'a Pack<'a>,
    styles: HashMap<String, Style>,
    lists: HashMap<String, Vec<String>>,
    rich: Rich,
    /// Text written, pictures aside: stops at the text cap.
    written: usize,
    /// Notes in the order the text refers to them: `(f|e, id)`.
    notes: Vec<(char, String)>,
    comments: Vec<String>,
    paragraphs: usize,
    changes: usize,
    tables: usize,
}

impl Word<'_> {
    fn full(&mut self) -> bool {
        if self.written >= TEXT_CAP {
            self.rich.cut = true;
        }
        self.rich.cut
    }

    /// One part's body (`word/document.xml`, a note, a header) as HTML.
    fn part(&mut self, xml: &str, rels: &HashMap<String, Rel>) -> String {
        let mut frames = vec![Frame::default()];
        let mut paras: Vec<Para> = Vec::new();
        let mut tables: Vec<Table> = Vec::new();
        let mut cell = (1usize, 0u8);
        let mut fields: Vec<Field> = Vec::new();
        // Inline wrappers opened inside a paragraph, to close in order.
        let mut spans: Vec<(&str, bool)> = Vec::new();
        let (mut in_ppr, mut in_rpr, mut in_tcpr, mut in_trpr, mut in_run) = (false, false, false, false, false);
        let mut run = Run::default();
        let mut alt = String::new();
        let mut ev: Events = events(xml);
        while let Some(e) = ev.next() {
            match e {
                Ev::Open(t) => {
                    let name = t.local();
                    match name {
                        // The fallback of an alternate content repeats the choice.
                        "Fallback" if !t.empty => _ = ev.raw_until_close(t.name),
                        "p" if t.name == "w:p" => {
                            if self.full() {
                                break;
                            }
                            paras.push(Para::default());
                            if t.empty {
                                paras.pop();
                            }
                        }
                        "pPr" => in_ppr = !t.empty,
                        "rPr" => in_rpr = !t.empty && in_run && !in_ppr,
                        "tcPr" => in_tcpr = !t.empty,
                        "trPr" => in_trpr = !t.empty,
                        "r" if t.name == "w:r" => {
                            in_run = !t.empty;
                            run = Run::default();
                        }
                        "pStyle" if in_ppr => {
                            if let (Some(p), Some(id)) = (paras.last_mut(), val(&t)) {
                                if p.list.is_none() {
                                    p.list = self.styles.get(&id).and_then(|s| s.list.clone());
                                }
                                p.style = id;
                            }
                        }
                        "numId" if in_ppr => {
                            if let (Some(p), Some(id)) = (paras.last_mut(), val(&t)) {
                                let level = p.list.take().map_or(0, |l| l.1);
                                // List 0 is "no list": a heading that left its style's.
                                p.list = (id != "0").then_some((id, level));
                            }
                        }
                        "ilvl" if in_ppr => {
                            if let Some(p) = paras.last_mut() {
                                let level = val(&t).and_then(|v| v.parse().ok()).unwrap_or(0);
                                p.list = Some((p.list.take().map_or(String::new(), |l| l.0), level));
                            }
                        }
                        "jc" if in_ppr => {
                            if let Some(p) = paras.last_mut() {
                                p.align = match val(&t).as_deref() {
                                    Some("center") => "center",
                                    Some("right" | "end") => "right",
                                    Some("both" | "distribute") => "justify",
                                    _ => "",
                                };
                            }
                        }
                        "pageBreakBefore" if in_ppr && on(&t) => {
                            if let Some(p) = paras.last_mut() {
                                p.before = Some("page break");
                            }
                        }
                        "sectPr" if in_ppr => {
                            if let Some(p) = paras.last_mut() {
                                p.after = Some("section break");
                            }
                        }
                        "rStyle" if in_rpr => {
                            if let Some(s) = val(&t).and_then(|id| self.styles.get(&id)) {
                                run.b |= s.bold;
                                run.i |= s.italic;
                            }
                        }
                        "b" if in_rpr => run.b = on(&t),
                        "i" if in_rpr => run.i = on(&t),
                        "u" if in_rpr => run.u = on(&t),
                        "strike" | "dstrike" if in_rpr => run.s = on(&t),
                        "vertAlign" if in_rpr => {
                            run.sup = val(&t).as_deref() == Some("superscript");
                            run.sub = val(&t).as_deref() == Some("subscript");
                        }
                        // LibreOffice raises and lowers by a position, not an alignment.
                        "position" if in_rpr => {
                            let by = val(&t).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                            (run.sup, run.sub) = (by > 0, by < 0);
                        }
                        "gridSpan" if in_tcpr => cell.0 = val(&t).and_then(|v| v.parse().ok()).unwrap_or(1),
                        "vMerge" if in_tcpr => cell.1 = if val(&t).as_deref() == Some("restart") { 1 } else { 2 },
                        "tblHeader" if in_trpr && on(&t) => {
                            if let Some(table) = tables.last_mut() {
                                table.header = true;
                            }
                        }
                        "t" | "delText" if !t.empty && matches!(t.name, "w:t" | "w:delText" | "m:t") => {
                            let text = ev.text_until_close(t.name);
                            let quiet = fields.last().is_some_and(|f| !f.in_result);
                            if let Some(p) = paras.last_mut().filter(|_| !quiet) {
                                self.written += text.len();
                                push_run(&mut p.inline, &esc(&text), run);
                            }
                        }
                        "tab" if in_run && !in_rpr => inline(&mut paras, "&emsp;"),
                        "br" | "cr" if in_run => match (t.attr_local("type").as_deref(), paras.last_mut()) {
                            (Some("page"), Some(p)) => p.after = Some("page break"),
                            (Some("column"), _) => {}
                            _ => inline(&mut paras, "<br>"),
                        },
                        "noBreakHyphen" => inline(&mut paras, "\u{2011}"),
                        "sym" => {
                            // A symbol font's glyph: its code in the private area
                            // says nothing a text font can draw.
                            let code = t.attr_local("char").and_then(|c| u32::from_str_radix(&c, 16).ok());
                            let c = match code {
                                Some(0xF0B7 | 0xB7) => "•",
                                Some(0xF0E0) => "→",
                                Some(0xF0FC) => "✓",
                                _ => "▫",
                            };
                            inline(&mut paras, c);
                        }
                        "docPr" => {
                            alt = t
                                .attr("descr")
                                .filter(|d| !d.is_empty())
                                .or_else(|| t.attr("title"))
                                .unwrap_or_default()
                        }
                        "chart" if t.name == "c:chart" => {
                            let rel = t.attr("r:id").and_then(|id| rels.get(&id)).filter(|r| !r.external);
                            let html = rel.map_or_else(
                                || crate::office_chart::UNREAD.to_string(),
                                |r| crate::office_chart::ooxml_html(self.pack, &r.target),
                            );
                            // A chart is a block: the paragraph it sits in ends before it.
                            match paras.last_mut() {
                                Some(p) => p.inline.push_str(&html),
                                None => last(&mut frames).html.push_str(&html),
                            }
                        }
                        "blip" | "imagedata" => {
                            let id = t.attr("r:embed").or_else(|| t.attr("r:id")).or_else(|| t.attr("r:link"));
                            let tag = match id.and_then(|id| rels.get(&id)) {
                                Some(rel) if !rel.external => match self.pack.read(&rel.target) {
                                    Some(bytes) => self.rich.img_tag(&bytes, &alt),
                                    None => "<span class=\"nopic\">[picture: its part is missing]</span>".to_string(),
                                },
                                _ => "<span class=\"nopic\">[linked picture: not fetched]</span>".to_string(),
                            };
                            alt.clear();
                            match paras.last_mut() {
                                Some(p) => p.inline.push_str(&tag),
                                None => last(&mut frames).html.push_str(&tag),
                            }
                        }
                        "footnoteReference" | "endnoteReference" => {
                            if let Some(id) = t.attr_local("id") {
                                let kind = if name.starts_with('f') { 'f' } else { 'e' };
                                self.notes.push((kind, id.clone()));
                                let (n, id) = (self.notes.len(), anchor(&id));
                                inline(
                                    &mut paras,
                                    &format!(
                                        "<sup><a class=\"fn\" id=\"r-{kind}{id}\" href=\"#n-{kind}{id}\">{n}</a></sup>"
                                    ),
                                );
                            }
                        }
                        "commentReference" => {
                            if let Some(id) = t.attr_local("id") {
                                self.comments.push(id);
                                let n = self.comments.len();
                                inline(&mut paras, &format!("<sup class=\"cmt\">comment {n}</sup>"));
                            }
                        }
                        "bookmarkStart" => {
                            if let Some(name) =
                                t.attr_local("name").filter(|n| !n.starts_with('_') || n.starts_with("_Toc"))
                            {
                                inline(&mut paras, &format!("<a id=\"bm-{}\"></a>", anchor(&name)));
                            }
                        }
                        "hyperlink" if !t.empty => {
                            let open = paras.last_mut().map(|p| {
                                let rel = t.attr("r:id").and_then(|id| rels.get(&id));
                                match (rel, t.attr_local("anchor")) {
                                    (Some(rel), _) => p.inline.push_str(&format!("<a title=\"{}\">", esc(&rel.target))),
                                    (None, Some(a)) => p.inline.push_str(&format!("<a href=\"#bm-{}\">", anchor(&a))),
                                    (None, None) => p.inline.push_str("<a>"),
                                }
                            });
                            spans.push(("</a>", open.is_some()));
                        }
                        "ins" | "moveTo" | "del" | "moveFrom" if !t.empty && !in_ppr && !in_rpr && !in_trpr => {
                            let class = if matches!(name, "ins" | "moveTo") { "ins" } else { "del" };
                            let who = t.attr_local("author").unwrap_or_default();
                            let open = paras.last_mut().map(|p| {
                                p.inline.push_str(&format!("<span class=\"{class}\" title=\"{}\">", esc(&who)));
                            });
                            self.changes += usize::from(open.is_some());
                            spans.push(("</span>", open.is_some()));
                        }
                        "fldSimple" if !t.empty => {
                            let link = t.attr_local("instr").and_then(|i| field_link(&i));
                            let open = paras.last_mut().zip(link).map(|(p, url)| {
                                p.inline.push_str(&format!("<a title=\"{}\">", esc(&url)));
                            });
                            spans.push(("</a>", open.is_some()));
                        }
                        "fldChar" => match t.attr_local("fldCharType").as_deref() {
                            Some("begin") => fields.push(Field::default()),
                            Some("separate") => {
                                if let Some(f) = fields.last_mut() {
                                    f.in_result = true;
                                    if let (Some(url), Some(p)) = (field_link(&f.instr), paras.last_mut()) {
                                        p.inline.push_str(&format!("<a title=\"{}\">", esc(&url)));
                                        f.linked = true;
                                    }
                                }
                            }
                            Some("end") => {
                                let field = fields.pop().unwrap_or_default();
                                if field.linked {
                                    inline(&mut paras, "</a>");
                                } else if let Some(shown) = button_text(&field.instr).filter(|_| !field.in_result) {
                                    inline(&mut paras, &esc(shown));
                                }
                            }
                            _ => {}
                        },
                        "instrText" if !t.empty => {
                            let text = ev.text_until_close(t.name);
                            if let Some(f) = fields.last_mut().filter(|f| f.instr.len() < 4096) {
                                f.instr.push_str(&text);
                            }
                        }
                        "tbl" if !t.empty => {
                            last(&mut frames).end_lists();
                            tables.push(Table::default());
                        }
                        "tr" if !t.empty => {
                            if let Some(table) = tables.last_mut() {
                                table.header = false;
                            }
                        }
                        "tc" if !t.empty && frames.len() < 64 => {
                            cell = (1, 0);
                            frames.push(Frame::default());
                        }
                        "txbxContent" if !t.empty && frames.len() < 64 => frames.push(Frame::default()),
                        _ => {}
                    }
                }
                Ev::Close(n) => match crate::office_kit::local(n) {
                    "pPr" => in_ppr = false,
                    "rPr" => in_rpr = false,
                    "tcPr" => in_tcpr = false,
                    "trPr" => in_trpr = false,
                    "r" if n == "w:r" => in_run = false,
                    "hyperlink" | "ins" | "moveTo" | "del" | "moveFrom" | "fldSimple" => {
                        // Only what this walk opened is closed (a mark inside
                        // properties opened nothing).
                        let mine = match crate::office_kit::local(n) {
                            "hyperlink" | "fldSimple" => "</a>",
                            _ => "</span>",
                        };
                        if in_ppr || in_rpr || in_trpr {
                            continue;
                        }
                        if let Some(at) = spans.iter().rposition(|(close, _)| *close == mine) {
                            let (close, opened) = spans.remove(at);
                            if opened {
                                inline(&mut paras, close);
                            }
                        }
                    }
                    "p" if n == "w:p" => {
                        let Some(mut p) = paras.pop() else { continue };
                        // A wrapper the paragraph ended inside closes with it.
                        for (close, opened) in spans.drain(..).rev() {
                            if opened {
                                p.inline.push_str(close);
                            }
                        }
                        for f in fields.iter_mut().filter(|f| f.linked) {
                            p.inline.push_str("</a>");
                            f.linked = false;
                        }
                        self.paragraphs += usize::from(!p.inline.is_empty());
                        self.block(last(&mut frames), p);
                    }
                    "txbxContent" if frames.len() > 1 => {
                        let mut frame = frames.pop().unwrap_or_default();
                        frame.end_lists();
                        if !frame.html.is_empty() {
                            let aside = format!("<div class=\"aside\">{}</div>", frame.html);
                            match paras.last_mut() {
                                Some(p) => p.boxes.push_str(&aside),
                                None => last(&mut frames).html.push_str(&aside),
                            }
                        }
                    }
                    "tc" if frames.len() > 1 => {
                        let mut frame = frames.pop().unwrap_or_default();
                        frame.end_lists();
                        if let Some(table) = tables.last_mut() {
                            table.row.push(Cell { html: frame.html, span: cell.0, merge: cell.1 });
                        }
                    }
                    "tr" => {
                        if let Some(table) = tables.last_mut() {
                            let row = std::mem::take(&mut table.row);
                            table.rows.push((row, table.header));
                        }
                    }
                    "tbl" => {
                        if let Some(table) = tables.pop() {
                            self.tables += 1;
                            last(&mut frames).html.push_str(&table_html(&table.rows));
                        }
                    }
                    _ => {}
                },
                Ev::Text(_) => {}
            }
        }
        // Cut input leaves frames open: what they hold is still shown.
        while frames.len() > 1 {
            let mut frame = frames.pop().unwrap_or_default();
            frame.end_lists();
            last(&mut frames).html.push_str(&frame.html);
        }
        let mut frame = frames.pop().unwrap_or_default();
        frame.end_lists();
        frame.html
    }

    /// A finished paragraph as its block: a heading, a list item, a line
    /// of code, a paragraph — with the breaks around it.
    fn block(&mut self, frame: &mut Frame, p: Para) {
        let break_line = |label: &str| format!("<hr class=\"pb\" title=\"{label}\">");
        if let Some(label) = p.before {
            frame.end_lists();
            frame.html.push_str(&break_line(label));
        }
        if !p.inline.is_empty() {
            let class = if p.align.is_empty() { String::new() } else { format!(" class=\"{}\"", p.align) };
            let kind = block_of(&self.styles, &p.style);
            match (kind, &p.list) {
                (Block::Heading(n), _) => {
                    frame.end_lists();
                    frame.html.push_str(&format!("<h{n}{class}>{}</h{n}>", p.inline));
                }
                (_, Some((id, level))) if !id.is_empty() => {
                    let format =
                        self.lists.get(id).and_then(|l| l.get(*level).or(l.last())).cloned().unwrap_or_default();
                    frame.item(id, *level, list_tag(&format));
                    frame.html.push_str(&p.inline);
                }
                (kind, _) => {
                    frame.end_lists();
                    match kind {
                        Block::Title => frame.html.push_str(&format!("<p class=\"title\">{}</p>", p.inline)),
                        Block::Subtitle => frame.html.push_str(&format!("<p class=\"subtitle\">{}</p>", p.inline)),
                        Block::Quote => frame.joined("blockquote", &format!("<p>{}</p>", p.inline), ""),
                        Block::Code => frame.joined("pre", &p.inline, "\n"),
                        _ => frame.html.push_str(&format!("<p{class}>{}</p>", p.inline)),
                    }
                }
            }
        }
        if !p.boxes.is_empty() {
            frame.end_lists();
            frame.html.push_str(&p.boxes);
        }
        if let Some(label) = p.after {
            frame.end_lists();
            frame.html.push_str(&break_line(label));
        }
    }
}

fn last(frames: &mut [Frame]) -> &mut Frame {
    let at = frames.len() - 1;
    &mut frames[at]
}

/// HTML into the open paragraph (outside one it is dropped: a mark with
/// no paragraph marks nothing).
fn inline(paras: &mut [Para], html: &str) {
    if let Some(p) = paras.last_mut() {
        p.inline.push_str(html);
    }
}

/// A run's text inside its emphasis.
fn push_run(out: &mut String, text: &str, run: Run) {
    let wraps = [(run.b, "b"), (run.i, "i"), (run.u, "u"), (run.s, "s"), (run.sup, "sup"), (run.sub, "sub")]
        .map(|(on, t)| on.then_some(t));
    for tag in wraps.iter().flatten() {
        out.push_str(&format!("<{tag}>"));
    }
    out.push_str(text);
    for tag in wraps.iter().rev().flatten() {
        out.push_str(&format!("</{tag}>"));
    }
}

/// The notes or comments of a part, by id: each one's own XML.
fn by_id<'x>(xml: &'x str, element: &str) -> HashMap<String, (Tag<'x>, &'x str)> {
    let mut out = HashMap::new();
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        if let Ev::Open(t) = e
            && t.local() == element
            && !t.empty
            && let Some(id) = t.attr_local("id")
        {
            out.insert(id, (t, ev.raw_until_close(t.name)));
        }
    }
    out
}

/// A Word document: its text as the document it is — headings, emphasis,
/// lists, tables, links, pictures, notes, comments, tracked changes.
fn word(doc: Doc, pack: &Pack) -> Doc {
    let label = doc.summary.clone();
    // The main part is the one the package's relationships name.
    let main = rels(pack, "")
        .into_values()
        .find(|r| r.kind == "officeDocument")
        .map(|r| r.target)
        .filter(|t| pack.has(t))
        .unwrap_or_else(|| "word/document.xml".to_string());
    let Some(xml) = pack.text(&main) else {
        return doc.body(Body::unsupported(format!("{label}: its document part ({main}) is missing")));
    };
    let dir = main.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    let beside = |file: &str| if dir.is_empty() { file.to_string() } else { format!("{dir}/{file}") };
    let main_rels = rels(pack, &main);
    let part_of = |kind: &str, default: &str| {
        main_rels.values().find(|r| r.kind == kind).map(|r| r.target.clone()).unwrap_or_else(|| beside(default))
    };
    let mut w = Word {
        pack,
        styles: pack.text(&part_of("styles", "styles.xml")).map(|x| styles(&x)).unwrap_or_default(),
        lists: pack.text(&part_of("numbering", "numbering.xml")).map(|x| numbering(&x)).unwrap_or_default(),
        rich: Rich::default(),
        written: 0,
        notes: Vec::new(),
        comments: Vec::new(),
        paragraphs: 0,
        changes: 0,
        tables: 0,
    };
    let mut html = w.part(&xml, &main_rels);
    let paragraphs = w.paragraphs;
    // The notes the text refers to, in that order, under the text.
    let mut notes_html = String::new();
    for (kind, file) in [('f', "footnotes.xml"), ('e', "endnotes.xml")] {
        let part = part_of(file.trim_end_matches(".xml"), file);
        let Some(xml) = pack.text(&part) else { continue };
        let bodies = by_id(&xml, if kind == 'f' { "footnote" } else { "endnote" });
        let part_rels = rels(pack, &part);
        let wanted: Vec<(usize, String)> = w
            .notes
            .iter()
            .enumerate()
            .filter(|(_, (k, _))| *k == kind)
            .map(|(i, (_, id))| (i + 1, id.clone()))
            .collect();
        for (n, id) in wanted {
            let Some((_, raw)) = bodies.get(&id) else { continue };
            let body = w.part(raw, &part_rels);
            let id = anchor(&id);
            let mark = format!("<a class=\"fn\" href=\"#r-{kind}{id}\">{n}.</a> ");
            let body = match body.strip_prefix("<p>") {
                Some(rest) => format!("<p id=\"n-{kind}{id}\">{mark}{rest}"),
                None => format!("<p id=\"n-{kind}{id}\">{mark}</p>{body}"),
            };
            notes_html.push_str(&body);
        }
    }
    if !notes_html.is_empty() {
        html.push_str(&format!("<div class=\"notes\">{notes_html}</div>"));
    }
    // Comments, in the order the text marks them.
    let comments_part = part_of("comments", "comments.xml");
    if let Some(xml) = pack.text(&comments_part).filter(|_| !w.comments.is_empty()) {
        let bodies = by_id(&xml, "comment");
        let part_rels = rels(pack, &comments_part);
        for (n, id) in w.comments.clone().iter().enumerate() {
            let Some((tag, raw)) = bodies.get(id) else { continue };
            let who = [tag.attr_local("author"), tag.attr_local("date").map(|d| d.replace('T', " ").replace('Z', ""))]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .fold(format!("Comment {}", n + 1), |all, s| format!("{all} · {s}"));
            let body = w.part(raw, &part_rels);
            html.push_str(&format!("<div class=\"aside\"><b>{}</b>{body}</div>", esc(&who)));
        }
    }
    // Headers and footers: what each page repeats, said once.
    let mut seen: Vec<String> = Vec::new();
    let mut around: Vec<&String> =
        pack.names.iter().filter(|n| n.starts_with(&beside("header")) || n.starts_with(&beside("footer"))).collect();
    around.sort_by_key(|n| crate::office_kit::natural(n));
    for name in around.into_iter().take(24) {
        let Some(xml) = pack.text(name) else { continue };
        let body = w.part(&xml, &rels(pack, name));
        let text = crate::office_kit::html_text(&body);
        if text.trim().is_empty() && !body.contains("<img") || seen.contains(&body) {
            continue;
        }
        let kind = if name.contains("header") { "Page header" } else { "Page footer" };
        html.push_str(&format!("<div class=\"aside\"><b>{kind}</b>{body}</div>"));
        seen.push(body);
    }
    let mut rich = w.rich;
    rich.push(&html);
    let words = rich.words();
    let mut doc = doc.summary(format!(
        "{label} · {} · {}",
        util::counted(paragraphs, "paragraph", "paragraphs"),
        util::counted(words, "word", "words")
    ));
    if w.tables > 0 {
        doc = doc.meta("tables", w.tables.to_string());
    }
    if rich.pics.shown > 0 {
        doc = doc.meta("pictures", rich.pics.shown.to_string());
    }
    if !w.notes.is_empty() {
        doc = doc.meta("notes", w.notes.len().to_string());
    }
    if !w.comments.is_empty() {
        doc = doc.meta("comments", w.comments.len().to_string());
    }
    if w.changes > 0 {
        doc = doc.note(format!(
            "{} shown in place: insertions underlined, deletions struck",
            util::counted(w.changes, "tracked change is", "tracked changes are")
        ));
    }
    if pack.names.iter().any(|n| n.ends_with("vbaProject.bin")) {
        doc = doc.note("it carries macros (a VBA project): they are not run and not shown");
    }
    if rich.words() == 0 && rich.pics.shown == 0 {
        return doc.body(Body::unsupported(format!("{label}: the document holds no text")));
    }
    rich.into_doc(doc, "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::office::read;
    use crate::zip::tests::stored_members;

    fn html(doc: &Doc) -> &str {
        match &doc.body {
            Body::Html { html } => html.split_once("<body").map_or(html.as_str(), |(_, b)| b),
            other => panic!("not a page: {other:?}"),
        }
    }

    fn docx(document: &str, more: &[(&str, &[u8])]) -> Doc {
        let mut members: Vec<(&str, &[u8])> = vec![("word/document.xml", document.as_bytes())];
        members.extend_from_slice(more);
        let p = crate::scratch::file("a.docx", stored_members(&members));
        read(&p, Some("docx")).unwrap()
    }

    /// A document reads as the document it is: headings by their style,
    /// emphasis, a nested list, a table with merged cells, a link that
    /// says where it goes and goes nowhere, a picture, a page break.
    #[test]
    fn a_word_document_keeps_its_structure() {
        let styles = r#"<w:styles><w:style w:styleId="berschrift1"><w:name w:val="heading 1"/></w:style>
            <w:style w:styleId="Sub"><w:basedOn w:val="Deep"/></w:style><w:style w:styleId="Deep"><w:pPr><w:outlineLvl w:val="2"/></w:pPr></w:style>
            <w:style w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style></w:styles>"#;
        let numbering = r#"<w:numbering><w:abstractNum w:abstractNumId="7"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl>
            <w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum><w:num w:numId="3"><w:abstractNumId w:val="7"/></w:num></w:numbering>"#;
        let rels = r#"<Relationships><Relationship Id="rId1" Type="x/hyperlink" Target="https://example.com/?a=1&amp;b=2" TargetMode="External"/>
            <Relationship Id="rId2" Type="x/image" Target="media/image1.png"/></Relationships>"#;
        let item = |level: u8, text: &str| {
            format!(
                r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
            )
        };
        let document = format!(
            r#"<w:document><w:body>
            <w:p><w:pPr><w:pStyle w:val="berschrift1"/><w:rPr><w:b/></w:rPr></w:pPr><w:r><w:t>Report &amp; more</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="Sub"/></w:pPr><w:r><w:t>Deep</w:t></w:r></w:p>
            <w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t xml:space="preserve">plain </w:t></w:r><w:r><w:rPr><w:b/><w:i w:val="true"/><w:u w:val="single"/></w:rPr><w:t>loud</w:t></w:r>
              <w:r><w:rPr><w:b w:val="0"/><w:strike/><w:vertAlign w:val="superscript"/></w:rPr><w:t>2</w:t></w:r><w:r><w:rPr><w:rStyle w:val="Strong"/></w:rPr><w:t>styled</w:t></w:r>
              <w:hyperlink r:id="rId1"><w:r><w:t>site</w:t></w:r></w:hyperlink><w:r><w:br w:type="page"/></w:r></w:p>
            {}{}{}{}
            <w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>wide</w:t></w:r></w:p></w:tc></w:tr>
              <w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>tall</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr>
              <w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:p><w:r><w:drawing><wp:docPr id="1" name="Picture 1" descr="A &quot;box&quot;"/><a:blip r:embed="rId2"/></w:drawing></w:r></w:p>
            <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> HYPERLINK "https://field.example/" </w:instrText></w:r>
              <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>field link</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
              <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>MACROBUTTON None type here</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
            <w:sectPr/></w:body></w:document>"#,
            item(0, "one"),
            item(1, "inner"),
            item(0, "two"),
            "<w:p><w:r><w:t>after</w:t></w:r></w:p>"
        );
        let doc = docx(
            &document,
            &[
                ("word/styles.xml", styles.as_bytes()),
                ("word/numbering.xml", numbering.as_bytes()),
                ("word/_rels/document.xml.rels", rels.as_bytes()),
                ("word/media/image1.png", b"\x89PNG\r\n\x1a\n"),
            ],
        );
        let h = html(&doc);
        assert!(h.contains("<h1>Report &amp; more</h1><h3>Deep</h3>"), "{h}");
        assert!(
            h.contains("<p class=\"center\">plain <b><i><u>loud</u></i></b><s><sup>2</sup></s><b>styled</b>"),
            "{h}"
        );
        assert!(
            h.contains(
                "<a title=\"https://example.com/?a=1&amp;b=2\">site</a></p><hr class=\"pb\" title=\"page break\">"
            ),
            "{h}"
        );
        assert!(h.contains("<ol><li>one<ul><li>inner</li></ul></li><li>two</li></ol><p>after</p>"), "{h}");
        assert!(
            h.contains("<table><tr><td colspan=\"2\"><p>wide</p></td></tr><tr><td rowspan=\"2\"><p>tall</p></td><td><p>b</p></td></tr><tr><td><p>c</p></td></tr></table>"),
            "{h}"
        );
        assert!(h.contains("<img src=\"data:image/png;base64,") && h.contains("alt=\"A &quot;box&quot;\""), "{h}");
        assert!(
            h.contains("<a title=\"https://field.example/\">field link</a>type here") && !h.contains("HYPERLINK"),
            "{h}"
        );
        assert!(!h.contains("href=\"http"), "no link leaves the page: {h}");
        assert!(doc.summary.starts_with("Word document · 13 paragraphs · "), "{}", doc.summary);
        assert_eq!(doc.meta.iter().find(|m| m.k == "tables").map(|m| m.v.as_str()), Some("1"));
    }

    /// Notes sit under the text and link both ways; a comment names its
    /// author; tracked changes show in place; a header is said once; a
    /// text box follows its paragraph, and its fallback copy is skipped.
    #[test]
    fn a_word_document_keeps_its_notes_comments_and_changes() {
        let document = r#"<w:document><w:body>
            <w:p><w:r><w:t>Text</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r><w:r><w:commentReference w:id="0"/></w:r>
              <w:ins w:author="Ada"><w:r><w:t>added</w:t></w:r></w:ins><w:del w:author="Bob"><w:r><w:delText>gone</w:delText></w:r></w:del></w:p>
            <w:p><w:r><mc:AlternateContent><mc:Choice><w:drawing><wps:txbx><w:txbxContent><w:p><w:r><w:t>boxed</w:t></w:r></w:p></w:txbxContent></wps:txbx></w:drawing></mc:Choice>
              <mc:Fallback><w:pict><v:textbox><w:txbxContent><w:p><w:r><w:t>boxed</w:t></w:r></w:p></w:txbxContent></v:textbox></w:pict></mc:Fallback></mc:AlternateContent></w:r>
              <w:r><w:t>host</w:t></w:r></w:p></w:body></w:document>"#;
        let notes = r#"<w:footnotes><w:footnote w:type="separator" w:id="0"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>
            <w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>The note.</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
        let comments = r#"<w:comments><w:comment w:id="0" w:author="Ada &amp; co" w:date="2024-01-02T03:04:00Z"><w:p><w:r><w:t>Really?</w:t></w:r></w:p></w:comment></w:comments>"#;
        let header = "<w:hdr><w:p><w:r><w:t>Confidential</w:t></w:r></w:p></w:hdr>";
        let doc = docx(
            document,
            &[
                ("word/footnotes.xml", notes.as_bytes()),
                ("word/comments.xml", comments.as_bytes()),
                ("word/header1.xml", header.as_bytes()),
                ("word/header2.xml", header.as_bytes()),
                ("word/footer1.xml", b"<w:ftr><w:p/></w:ftr>"),
                ("word/vbaProject.bin", b"x"),
            ],
        );
        let h = html(&doc);
        assert!(
            h.contains(
                "Text<sup><a class=\"fn\" id=\"r-f2\" href=\"#n-f2\">1</a></sup><sup class=\"cmt\">comment 1</sup>"
            ),
            "{h}"
        );
        assert!(
            h.contains("<span class=\"ins\" title=\"Ada\">added</span><span class=\"del\" title=\"Bob\">gone</span>"),
            "{h}"
        );
        assert!(
            h.contains("<div class=\"notes\"><p id=\"n-f2\"><a class=\"fn\" href=\"#r-f2\">1.</a> The note.</p></div>"),
            "{h}"
        );
        assert!(
            h.contains(
                "<div class=\"aside\"><b>Comment 1 · Ada &amp; co · 2024-01-02 03:04:00</b><p>Really?</p></div>"
            ),
            "{h}"
        );
        assert_eq!(h.matches("Confidential").count(), 1, "the same header is said once: {h}");
        assert!(h.contains("<p>host</p><div class=\"aside\"><p>boxed</p></div>"), "{h}");
        assert_eq!(h.matches("boxed").count(), 1, "the fallback copy is skipped: {h}");
        assert!(doc.notes.iter().any(|n| n.starts_with("2 tracked changes are shown")), "{:?}", doc.notes);
        assert!(doc.notes.iter().any(|n| n.contains("macros")), "{:?}", doc.notes);
    }

    /// A document's text past the cap is cut and says so; cut XML and a
    /// package with no document part say what they are.
    #[test]
    fn a_huge_or_broken_word_document_says_so() {
        let para = format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", "x".repeat(100_000));
        let doc = docx(&format!("<w:document><w:body>{}</w:body></w:document>", para.repeat(30)), &[]);
        assert!(html(&doc).len() < TEXT_CAP + 300_000);
        assert!(doc.notes.iter().any(|n| n.contains("only the first 2 MB")), "{:?}", doc.notes);
        let doc = docx("<w:document><w:body><w:tbl><w:tr><w:tc><w:p><w:r><w:t>cut", &[]);
        assert!(matches!(doc.body, Body::Unsupported { .. }) || html(&doc).contains("cut"));
        let p = crate::scratch::file("b.docx", stored_members(&[("other.xml", b"<x/>")]));
        let doc = read(&p, Some("docx")).unwrap();
        assert!(
            matches!(&doc.body, Body::Unsupported { why, .. } if why.contains("word/document.xml")),
            "{:?}",
            doc.body
        );
    }

    /// The properties a package carries are shown under their own names.
    #[test]
    fn a_package_says_who_wrote_it_and_how_long_it_is() {
        let core = "<cp:coreProperties><dc:title>Plan &amp; more</dc:title><dc:creator>Ada</dc:creator><dc:subject></dc:subject>\
                    <dcterms:created xsi:type=\"dcterms:W3CDTF\">2024-01-02T03:04:05Z</dcterms:created></cp:coreProperties>";
        let app = "<Properties><Application>Microsoft Office Word</Application><AppVersion>16.0000</AppVersion><Pages>3</Pages><Words>0</Words></Properties>";
        let doc = docx(
            "<w:document><w:body><w:p><w:r><w:t>x</w:t></w:r></w:p></w:body></w:document>",
            &[("docProps/core.xml", core.as_bytes()), ("docProps/app.xml", app.as_bytes())],
        );
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!((meta("title"), meta("author"), meta("subject")), (Some("Plan & more"), Some("Ada"), None));
        assert_eq!(
            (meta("written by"), meta("application version"), meta("pages"), meta("words")),
            (Some("Microsoft Office Word"), Some("16.0000"), Some("3"), None)
        );
        assert_eq!(meta("made"), Some("2024-01-02T03:04:05Z"));
    }
}
