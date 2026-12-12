//! OpenDocument and its ancestors (StarOffice's `sx?`), packed in a ZIP
//! or flat in one XML file: text as the document it is, every sheet of a
//! workbook, a deck's or a drawing's pages, a formula.

use crate::office_kit::{
    Ev, Events, Grid, Pack, Rich, Tag, esc, events, html_text, local, percent_decode, unbase64, workbook,
};
use crate::schema::{Body, Doc, ROW_CAP, TEXT_CAP};
use crate::sig::Hit;
use crate::util;
use std::collections::HashMap;

/// Read an OpenDocument file: its `content.xml` (and `styles.xml`,
/// `meta.xml`) from the ZIP, or the one flat XML that holds them all.
pub fn read(doc: Doc, id: &str, bytes: &[u8]) -> Result<Doc, String> {
    let label = doc.summary.clone();
    let pack = if bytes.starts_with(b"PK") { Some(Pack::open(bytes)?) } else { None };
    let (content, styles, meta) = match &pack {
        Some(p) => {
            if p.has("META-INF/manifest.xml")
                && p.text("META-INF/manifest.xml").is_some_and(|m| m.contains("encryption-data"))
            {
                return Ok(doc
                    .note("its contents are encrypted: the application opens it with the password")
                    .summary(format!("{label} · encrypted"))
                    .body(Body::unsupported("password-protected OpenDocument file")));
            }
            let Some(content) = p.text("content.xml") else {
                if !p.has("styles.xml") {
                    return Err(format!("{label}: it has no content.xml inside"));
                }
                // A template may be its styles alone.
                return Ok(properties(doc, &p.text("meta.xml").unwrap_or_default())
                    .body(Body::unsupported(format!("{label}: it holds styles alone, no document"))));
            };
            (content, p.text("styles.xml").unwrap_or_default(), p.text("meta.xml").unwrap_or_default())
        }
        None => (util::decode(bytes).0, String::new(), String::new()),
    };
    if !content.contains("<office:") && !content.contains("<math") {
        return Err(format!("{label}: no OpenDocument content was found: the file is cut or not one"));
    }
    let doc = properties(doc, if meta.is_empty() { &content } else { &meta });
    let mut odf = Odf {
        styles: HashMap::new(),
        lists: HashMap::new(),
        pack: pack.as_ref(),
        rich: Rich::default(),
        written: 0,
        notes: Vec::new(),
        comments: Vec::new(),
        paragraphs: 0,
        tables: 0,
    };
    odf.learn(&styles);
    odf.learn(&content);
    // What the body holds says the kind, whatever the name said.
    let kind = ["office:spreadsheet", "office:presentation", "office:drawing", "office:text", "office:chart"]
        .into_iter()
        .find(|k| content.contains(&format!("<{k}")));
    Ok(match (kind, id) {
        (Some("office:spreadsheet" | "office:chart"), _) | (None, "ods" | "fods" | "sxc" | "odc") => {
            odf.sheets(doc, &label, &content)
        }
        (Some("office:presentation" | "office:drawing"), _)
        | (None, "odp" | "fodp" | "sxi" | "odg" | "fodg" | "sxd") => odf.pages(doc, &label, &content),
        (None, "odf") => formula(doc, &label, &content),
        _ if content.contains("<math") && !content.contains("<office:body") => formula(doc, &label, &content),
        _ => {
            // A flat file keeps its master pages before the body.
            let flat = content.split("<office:body").next().unwrap_or_default();
            odf.text(doc, &label, &content, if styles.is_empty() { flat } else { &styles })
        }
    })
}

/// The flat forms say what they are in their root's `office:mimetype`;
/// the packed ones in their `mimetype` member.
fn by_mime(mime: &str) -> Option<&'static str> {
    const KINDS: [(&str, &str); 14] = [
        ("opendocument.text", "odt"),
        ("opendocument.spreadsheet", "ods"),
        ("opendocument.presentation", "odp"),
        ("opendocument.graphics", "odg"),
        ("opendocument.formula", "odf"),
        ("opendocument.chart", "odc"),
        ("sun.xml.writer", "sxw"),
        ("sun.xml.calc", "sxc"),
        ("sun.xml.impress", "sxi"),
        ("sun.xml.draw", "sxd"),
        ("stardivision.writer", "sxw"),
        ("stardivision.calc", "sxc"),
        ("stardivision.impress", "sxi"),
        ("stardivision.draw", "sxd"),
    ];
    KINDS.iter().find(|(key, _)| mime.contains(key)).map(|(_, id)| *id)
}

pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// A flat OpenDocument file is XML whose root says its kind.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    if id != "xml" {
        return None;
    }
    let text = String::from_utf8_lossy(&head[..head.len().min(16 * 1024)]);
    flat(&text).map(|id| (id, "a flat OpenDocument root"))
}

fn flat(text: &str) -> Option<&'static str> {
    let at = text.find("<office:document ")?;
    let root = &text[at..text[at..].find('>').map_or(text.len(), |n| at + n)];
    let mime = root.split("office:mimetype=").nth(1)?;
    Some(match by_mime(mime.get(..90).unwrap_or(mime))? {
        "odt" => "fodt",
        "ods" => "fods",
        "odp" => "fodp",
        "odg" => "fodg",
        _ => return None,
    })
}

/// A ZIP whose `mimetype` member names a kind the core does not know: a
/// drawing, a formula, a chart, StarOffice's own.
pub fn zip(_names: &[&str], mimetype: &[u8]) -> Option<Hit> {
    let mime = String::from_utf8_lossy(&mimetype[..mimetype.len().min(80)]);
    by_mime(&mime).map(|id| (id, "its mimetype member"))
}

pub fn text(text: &str) -> Option<(Hit, bool)> {
    flat(text.get(..16 * 1024).unwrap_or(text)).map(|id| ((id, "a flat OpenDocument root"), false))
}

/// What the document says of itself (`meta.xml`, or a flat file's
/// `office:meta`), each under its own name.
fn properties(mut doc: Doc, xml: &str) -> Doc {
    const KNOWN: [(&str, &str); 11] = [
        ("dc:title", "title"),
        ("dc:subject", "subject"),
        ("dc:description", "description"),
        ("meta:initial-creator", "author"),
        ("dc:creator", "last changed by"),
        ("meta:keyword", "keywords"),
        ("dc:language", "language"),
        ("meta:creation-date", "made"),
        ("dc:date", "changed"),
        ("meta:generator", "written by"),
        ("meta:editing-cycles", "revision"),
    ];
    const COUNTS: [(&str, &str); 7] = [
        ("meta:page-count", "pages"),
        ("meta:word-count", "words"),
        ("meta:character-count", "characters"),
        ("meta:paragraph-count", "paragraphs"),
        ("meta:table-count", "tables"),
        ("meta:image-count", "pictures"),
        ("meta:cell-count", "cells"),
    ];
    let Some(from) = xml.find("<office:meta") else { return doc };
    let to = xml[from..].find("</office:meta>").map_or(xml.len(), |n| from + n);
    let mut ev = events(&xml[from..to]);
    while let Some(e) = ev.next() {
        let Ev::Open(t) = e else { continue };
        if t.name == "meta:document-statistic" {
            for (attr, key) in COUNTS {
                if let Some(v) = t.attr(attr).filter(|v| v != "0") {
                    doc = doc.meta(key, v);
                }
            }
        } else if let Some((_, key)) = KNOWN.iter().find(|(tag, _)| *tag == t.name).filter(|_| !t.empty) {
            let value = ev.text_until_close(t.name);
            let value = value.trim();
            if !value.is_empty() && !doc.meta.iter().any(|m| m.k == *key) {
                doc = doc.meta(*key, value.chars().take(300).collect::<String>());
            }
        }
    }
    doc
}

/// What a style makes of its text, its paragraph, its page or its sheet.
#[derive(Clone, Debug, Default)]
struct Style {
    parent: String,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    sup: bool,
    sub: bool,
    align: &'static str,
    break_before: bool,
    hidden: bool,
}

struct Odf<'a> {
    styles: HashMap<String, Style>,
    /// A list style's levels: each one's element and `type`.
    lists: HashMap<String, Vec<(&'static str, &'static str)>>,
    pack: Option<&'a Pack<'a>>,
    rich: Rich,
    written: usize,
    notes: Vec<String>,
    comments: Vec<String>,
    paragraphs: usize,
    tables: usize,
}

/// One place HTML is being written (the body, a note, a text box).
#[derive(Default)]
struct Out {
    html: String,
    /// The closing tags of the open inline elements.
    spans: Vec<String>,
    /// The closing tags of the open lists.
    list_tags: Vec<&'static str>,
    /// Where the open paragraph's own content starts, and its close.
    para: Option<(usize, usize, String)>,
    /// Blocks met inside the paragraph, shown after it.
    after: String,
    /// An annotation's author and date.
    who: String,
    /// What ends it: `note`, `annotation`, `box`.
    kind: &'static str,
    /// The open lists' style names.
    lists: Vec<String>,
}

impl Odf<'_> {
    /// The styles of `xml`, learnt by name.
    fn learn(&mut self, xml: &str) {
        let mut cur: Option<(String, Style)> = None;
        let mut list: Option<String> = None;
        for e in events(xml) {
            match e {
                Ev::Open(t) => match t.name {
                    "style:style" | "style:default-style" => {
                        let style =
                            Style { parent: t.attr("style:parent-style-name").unwrap_or_default(), ..Style::default() };
                        match (t.attr("style:name"), t.empty) {
                            (Some(name), true) => _ = self.styles.insert(name, style),
                            (Some(name), false) => cur = Some((name, style)),
                            _ => {}
                        }
                    }
                    "style:text-properties"
                    | "style:properties"
                    | "style:paragraph-properties"
                    | "style:drawing-page-properties"
                    | "style:table-properties" => {
                        let Some((_, s)) = &mut cur else { continue };
                        let is = |name: &str, f: &dyn Fn(&str) -> bool| t.attr(name).is_some_and(|v| f(&v));
                        let set = |v: &str| v != "none";
                        s.bold |= is("fo:font-weight", &|v| v == "bold" || v.parse::<u32>().is_ok_and(|n| n >= 600));
                        s.italic |= is("fo:font-style", &|v| v == "italic" || v == "oblique");
                        s.underline |= is("style:text-underline-style", &set) || is("style:text-underline", &set);
                        s.strike |= is("style:text-line-through-style", &set) || is("style:text-crossing-out", &set);
                        s.sup |= is("style:text-position", &|v| {
                            v.starts_with("super") || v.starts_with(|c: char| c.is_ascii_digit() && c != '0')
                        });
                        s.sub |= is("style:text-position", &|v| v.starts_with("sub") || v.starts_with('-'));
                        s.break_before |= is("fo:break-before", &|v| v == "page");
                        s.hidden |=
                            is("presentation:visibility", &|v| v == "hidden") || is("table:display", &|v| v == "false");
                        if let Some(a) = t.attr("fo:text-align") {
                            s.align = match a.as_str() {
                                "center" => "center",
                                "end" | "right" => "right",
                                "justify" => "justify",
                                _ => "",
                            };
                        }
                    }
                    "text:list-style" => list = t.attr("style:name"),
                    "text:list-level-style-bullet" | "text:list-level-style-number" | "text:list-level-style-image" => {
                        let Some(name) = &list else { continue };
                        let level =
                            t.attr("text:level").and_then(|l| l.parse::<usize>().ok()).unwrap_or(1).clamp(1, 10);
                        let tag = match (t.name.ends_with("number"), t.attr("style:num-format").as_deref()) {
                            (false, _) | (true, Some("")) => ("ul", ""),
                            (true, Some("a")) => ("ol", " type=\"a\""),
                            (true, Some("A")) => ("ol", " type=\"A\""),
                            (true, Some("i")) => ("ol", " type=\"i\""),
                            (true, Some("I")) => ("ol", " type=\"I\""),
                            (true, _) => ("ol", ""),
                        };
                        let levels = self.lists.entry(name.clone()).or_default();
                        if levels.len() < level {
                            levels.resize(level, ("ul", ""));
                        }
                        levels[level - 1] = tag;
                    }
                    _ => {}
                },
                Ev::Close("style:style" | "style:default-style") => {
                    if let Some((name, s)) = cur.take() {
                        self.styles.insert(name, s);
                    }
                }
                Ev::Close("text:list-style") => list = None,
                _ => {}
            }
        }
    }

    /// A style with what its parents add, and the names along the way.
    fn style(&self, name: &str) -> (Style, String) {
        let mut out = Style::default();
        let mut names = String::new();
        let mut at = name.to_string();
        for _ in 0..8 {
            names.push_str(&at);
            names.push(' ');
            let Some(s) = self.styles.get(&at) else { break };
            out.bold |= s.bold;
            out.italic |= s.italic;
            out.underline |= s.underline;
            out.strike |= s.strike;
            out.sup |= s.sup;
            out.sub |= s.sub;
            out.break_before |= s.break_before;
            out.hidden |= s.hidden;
            if out.align.is_empty() {
                out.align = s.align;
            }
            if s.parent.is_empty() {
                break;
            }
            at = s.parent.clone();
        }
        (out, names)
    }

    /// The chart an embedded object is: a member folder's `content.xml`,
    /// or the document a flat file nests in the object itself.
    fn chart(&self, href: &str, nested: Option<&str>) -> Option<crate::office_chart::Chart> {
        match nested.filter(|xml| xml.contains("<office:")) {
            Some(xml) => crate::office_chart::odf(xml),
            // A packed file's object may hold an empty paragraph; its chart is in its folder.
            None => {
                let folder = percent_decode(href.trim_start_matches("./"));
                crate::office_chart::odf(&self.pack?.text(&format!("{}/content.xml", folder.trim_end_matches('/')))?)
            }
        }
    }

    /// A picture by its reference in the package.
    fn picture(&mut self, href: &str, alt: &str) -> Option<String> {
        let name = percent_decode(href.trim_start_matches("./"));
        let bytes = self.pack?.read(&name)?;
        Some(self.rich.img_tag(&bytes, alt))
    }

    /// A stretch of content (a body, a cell, a shape) as HTML.
    fn flow(&mut self, xml: &str) -> String {
        let mut outs = vec![Out::default()];
        let mut alt = String::new();
        let mut pictured = false;
        let mut ev: Events = events(xml);
        while let Some(e) = ev.next() {
            if self.written >= TEXT_CAP {
                self.rich.cut = true;
                break;
            }
            let depth = outs.len();
            let out = outs.last_mut().expect("the body's own output is never popped");
            match e {
                Ev::Text(t) => {
                    // Between blocks white space is the file's layout, not text.
                    if out.para.is_some() && !(t.contains('\n') && t.trim().is_empty()) {
                        self.written += t.len();
                        out.html.push_str(&esc(&t));
                    }
                }
                Ev::Open(t) => match t.name {
                    "text:p" | "text:h" => {
                        let (style, names) = self.style(&t.attr("text:style-name").unwrap_or_default());
                        if style.break_before {
                            out.html.push_str("<hr class=\"pb\" title=\"page break\">");
                        }
                        let class =
                            if style.align.is_empty() { String::new() } else { format!(" class=\"{}\"", style.align) };
                        let level =
                            t.attr("text:outline-level").and_then(|l| l.parse::<u8>().ok()).unwrap_or(1).clamp(1, 6);
                        // A heading is `text:h`, or a paragraph in a heading's style.
                        let styled =
                            names.split("Heading_20_").nth(1).and_then(|n| n.split(' ').next()?.parse::<u8>().ok());
                        let heading = (t.name == "text:h").then_some(level).or(styled.map(|n| n.clamp(1, 6)));
                        let (open, close) = if let Some(level) = heading {
                            (format!("<h{level}{class}>"), format!("</h{level}>"))
                        } else if names.contains("Subtitle ") {
                            ("<p class=\"subtitle\">".into(), "</p>".into())
                        } else if names.contains("Title ") {
                            ("<p class=\"title\">".into(), "</p>".into())
                        } else if names.contains("Quotations ") {
                            ("<blockquote><p>".into(), "</p></blockquote>".into())
                        } else if names.contains("Preformatted_20_Text ") {
                            // Lines of code are one block.
                            if out.html.ends_with("</pre>") {
                                out.html.truncate(out.html.len() - 6);
                                ("\n".into(), "</pre>".into())
                            } else {
                                ("<pre>".into(), "</pre>".into())
                            }
                        } else {
                            (format!("<p{class}>"), "</p>".into())
                        };
                        let from = out.html.len();
                        out.html.push_str(&open);
                        // The paragraph's own emphasis wraps all of it.
                        // A heading is loud already.
                        let wraps = if heading.is_some() { (String::new(), String::new()) } else { wraps(&style) };
                        out.html.push_str(&wraps.0);
                        out.para = Some((from, out.html.len(), format!("{}{close}", wraps.1)));
                        if t.empty {
                            end_para(out, &mut self.paragraphs);
                        }
                    }
                    "text:span" if !t.empty => {
                        let (style, _) = self.style(&t.attr("text:style-name").unwrap_or_default());
                        let wraps = wraps(&style);
                        out.html.push_str(&wraps.0);
                        out.spans.push(wraps.1);
                    }
                    "text:a" if !t.empty => {
                        let href = t.attr("xlink:href").unwrap_or_default();
                        match href.strip_prefix('#') {
                            Some(place) => out.html.push_str(&format!("<a href=\"#bm-{}\">", anchor(place))),
                            None => out.html.push_str(&format!("<a title=\"{}\">", esc(&href))),
                        }
                        out.spans.push("</a>".into());
                    }
                    "text:line-break" => out.html.push_str("<br>"),
                    "text:tab" | "text:tab-stop" => out.html.push_str("&emsp;"),
                    "text:s" => {
                        let n = t.attr("text:c").and_then(|c| c.parse::<usize>().ok()).unwrap_or(1).min(200);
                        out.html.push_str(&" \u{a0}".repeat(n / 2));
                        out.html.push_str(if n % 2 == 1 { " " } else { "" });
                    }
                    "text:bookmark" | "text:bookmark-start" => {
                        if let Some(name) = t.attr("text:name") {
                            out.html.push_str(&format!("<a id=\"bm-{}\"></a>", anchor(&name)));
                        }
                    }
                    "text:list" if !t.empty => {
                        let style = t.attr("text:style-name").or_else(|| out.lists.last().cloned()).unwrap_or_default();
                        let level = out.lists.len();
                        let (tag, kind) = self
                            .lists
                            .get(&style)
                            .and_then(|l| l.get(level).or(l.last()))
                            .copied()
                            .unwrap_or(("ul", ""));
                        out.html.push_str(&format!("<{tag}{kind}>"));
                        out.list_tags.push(if tag == "ol" { "</ol>" } else { "</ul>" });
                        out.lists.push(style);
                    }
                    "text:list-item" | "text:list-header" if !t.empty => out.html.push_str("<li>"),
                    "table:table" if !t.empty => {
                        self.tables += 1;
                        out.html.push_str("<table>");
                    }
                    "table:table-row" if !t.empty => out.html.push_str("<tr>"),
                    "table:table-cell" => {
                        let n = |name: &str| t.attr(name).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).min(1000);
                        out.html.push_str("<td");
                        for (attr, span) in [
                            ("colspan", n("table:number-columns-spanned")),
                            ("rowspan", n("table:number-rows-spanned")),
                        ] {
                            if span > 1 {
                                out.html.push_str(&format!(" {attr}=\"{span}\""));
                            }
                        }
                        out.html.push('>');
                        if t.empty {
                            out.html.push_str("</td>");
                        }
                    }
                    // A cell another one spans over is not a cell here.
                    "table:covered-table-cell" if !t.empty => _ = ev.raw_until_close(t.name),
                    "text:note-citation" if !t.empty => _ = ev.raw_until_close(t.name),
                    // A shape's title and description are its alternative text.
                    "svg:title" | "svg:desc" if !t.empty => _ = ev.raw_until_close(t.name),
                    "text:note-body" | "office:annotation" | "draw:text-box" if !t.empty && depth < 32 => {
                        let kind = match t.name {
                            "text:note-body" => "note",
                            "office:annotation" => "annotation",
                            _ => "box",
                        };
                        outs.push(Out { kind, ..Out::default() });
                    }
                    "dc:creator" | "dc:date" | "meta:creator-initials" if out.kind == "annotation" && !t.empty => {
                        let who = ev.text_until_close(t.name);
                        out.who.push_str(&format!(" · {}", who.replace('T', " ")));
                    }
                    "text:tracked-changes" if !t.empty => {
                        let n = ev.raw_until_close(t.name).matches("<text:changed-region").count();
                        if n > 0 {
                            self.notes.push(format!("\u{0}{n}"));
                        }
                    }
                    "draw:frame" | "draw:g" | "draw:custom-shape" | "draw:rect" => {
                        alt = t.attr("draw:name").unwrap_or_default();
                        pictured = false;
                    }
                    // An embedded object: a chart is drawn from its own numbers
                    // (the picture that stands in for it is then not needed);
                    // anything else is its stand-in picture.
                    "draw:object" => {
                        let nested = if t.empty { None } else { Some(ev.raw_until_close(t.name)) };
                        if let Some(chart) = self.chart(&t.attr("xlink:href").unwrap_or_default(), nested) {
                            outs.last_mut().expect("checked above").html.push_str(&chart.html());
                            pictured = true;
                        }
                    }
                    // A frame may offer the same picture twice (a vector and
                    // its fallback): the first the window draws stands.
                    "draw:image" if !pictured => {
                        let href = t.attr("xlink:href").unwrap_or_default();
                        if href.is_empty() {
                            continue;
                        }
                        let tag = match href.starts_with("http") {
                            true => "<span class=\"nopic\">[linked picture: not fetched]</span>".to_string(),
                            false => self.picture(&href, &alt).unwrap_or_default(),
                        };
                        pictured = tag.starts_with("<img");
                        outs.last_mut().expect("checked above").html.push_str(&tag);
                    }
                    "office:binary-data" if !t.empty => {
                        let data = ev.text_until_close(t.name);
                        if !pictured && let Some(bytes) = unbase64(&data) {
                            let tag = self.rich.img_tag(&bytes, &alt);
                            pictured = tag.starts_with("<img");
                            outs.last_mut().expect("checked above").html.push_str(&tag);
                        }
                    }
                    _ => {}
                },
                Ev::Close(n) => match n {
                    "text:p" | "text:h" => end_para(out, &mut self.paragraphs),
                    "text:span" | "text:a" => {
                        if let Some(close) = out.spans.pop() {
                            out.html.push_str(&close);
                        }
                    }
                    "text:list" => {
                        if let Some(close) = out.list_tags.pop() {
                            out.html.push_str(close);
                        }
                        out.lists.pop();
                    }
                    "text:list-item" | "text:list-header" => out.html.push_str("</li>"),
                    "table:table" => out.html.push_str("</table>"),
                    "table:table-row" => out.html.push_str("</tr>"),
                    "table:table-cell" => out.html.push_str("</td>"),
                    "text:note-body" | "office:annotation" | "draw:text-box" if depth > 1 => {
                        let done = outs.pop().expect("depth says so");
                        let host = outs.last_mut().expect("depth says so");
                        match done.kind {
                            "note" => {
                                self.notes.push(done.html);
                                let n = self.notes.iter().filter(|n| !n.starts_with('\u{0}')).count();
                                host.html.push_str(&format!(
                                    "<sup><a class=\"fn\" id=\"r-{n}\" href=\"#n-{n}\">{n}</a></sup>"
                                ));
                            }
                            "annotation" => {
                                let n = self.comments.len() + 1;
                                self.comments.push(format!(
                                    "<div class=\"aside\"><b>Comment {n}{}</b>{}</div>",
                                    esc(&done.who),
                                    done.html
                                ));
                                host.html.push_str(&format!("<sup class=\"cmt\">comment {n}</sup>"));
                            }
                            _ if !done.html.is_empty() => {
                                let aside = format!("<div class=\"aside\">{}</div>", done.html);
                                match host.para {
                                    Some(_) => host.after.push_str(&aside),
                                    None => host.html.push_str(&aside),
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                },
            }
        }
        // Cut input leaves things open: what was written is still shown.
        let mut html = String::new();
        for mut out in outs {
            end_para(&mut out, &mut self.paragraphs);
            for close in out.list_tags.drain(..).rev() {
                out.html.push_str(close);
            }
            html.push_str(&out.html);
        }
        html
    }

    /// A text document.
    fn text(mut self, doc: Doc, label: &str, content: &str, styles: &str) -> Doc {
        // A flat file nests whole documents (a chart) in its body: the
        // body ends at the last close, not the first.
        let body = content
            .find("<office:body")
            .map(|from| {
                &content[from..content.rfind("</office:body>").filter(|to| *to > from).unwrap_or(content.len())]
            })
            .unwrap_or(content);
        let mut html = self.flow(body);
        let paragraphs = self.paragraphs;
        let changes: usize =
            self.notes.iter().filter_map(|n| n.strip_prefix('\u{0}')).filter_map(|n| n.parse::<usize>().ok()).sum();
        let notes: Vec<&String> = self.notes.iter().filter(|n| !n.starts_with('\u{0}')).collect();
        if !notes.is_empty() {
            html.push_str("<div class=\"notes\">");
            for (i, note) in notes.iter().enumerate() {
                let n = i + 1;
                let mark = format!("<a class=\"fn\" href=\"#r-{n}\">{n}.</a> ");
                match note.strip_prefix("<p>") {
                    Some(rest) => html.push_str(&format!("<p id=\"n-{n}\">{mark}{rest}")),
                    None => html.push_str(&format!("<p id=\"n-{n}\">{mark}</p>{note}")),
                }
            }
            html.push_str("</div>");
        }
        let (note_count, comment_count) = (notes.len(), self.comments.len());
        html.push_str(&self.comments.concat());
        // What every page repeats (the master pages' headers and footers), said once.
        let mut seen: Vec<String> = Vec::new();
        for (tag, kind) in [("style:header", "Page header"), ("style:footer", "Page footer")] {
            let mut rest = styles;
            while let Some(part) = between(rest, &format!("<{tag}>"), &format!("</{tag}>")) {
                rest = &rest[rest.find(part).map_or(rest.len(), |at| at + part.len())..];
                let body = self.flow(part);
                if !html_text(&body).trim().is_empty() && !seen.contains(&body) && seen.len() < 8 {
                    html.push_str(&format!("<div class=\"aside\"><b>{kind}</b>{body}</div>"));
                    seen.push(body);
                }
            }
        }
        let mut rich = self.rich;
        rich.push(&html);
        let mut doc = doc.summary(format!(
            "{label} · {} · {}",
            util::counted(paragraphs, "paragraph", "paragraphs"),
            util::counted(rich.words(), "word", "words")
        ));
        if note_count > 0 {
            doc = doc.meta("notes", note_count.to_string());
        }
        if comment_count > 0 {
            doc = doc.meta("comments", comment_count.to_string());
        }
        if changes > 0 {
            doc = doc.note(format!(
                "{}: what was inserted reads as text, what was deleted is not shown",
                util::counted(changes, "tracked change", "tracked changes")
            ));
        }
        if rich.words() == 0 && rich.pics.shown == 0 {
            return doc.body(Body::unsupported(format!("{label}: the document holds no text")));
        }
        rich.into_doc(doc, "")
    }

    /// A deck or a drawing: a card a page.
    fn pages(mut self, doc: Doc, label: &str, content: &str) -> Doc {
        let deck = content.contains("<office:presentation");
        let (what, many) = if deck { ("Slide", "slides") } else { ("Page", "pages") };
        let mut html = String::new();
        let (mut total, mut hidden_count, mut with_notes) = (0usize, 0usize, 0usize);
        let mut ev = events(content);
        while let Some(e) = ev.next() {
            let Ev::Open(page) = e else { continue };
            if page.name != "draw:page" {
                continue;
            }
            total += 1;
            let inner = if page.empty { "" } else { ev.raw_until_close(page.name) };
            if self.rich.cut {
                continue;
            }
            let hidden = self.style(&page.attr("draw:style-name").unwrap_or_default()).0.hidden;
            hidden_count += usize::from(hidden);
            let name = page.attr("draw:name").filter(|n| !n.is_empty() && !n.starts_with("page")).unwrap_or_default();
            html.push_str(&format!(
                "<section class=\"slide{}\"><span class=\"label\">{what} {total}{}{}</span>",
                if hidden { " hidden" } else { "" },
                if name.is_empty() { String::new() } else { format!(" · {}", esc(&name)) },
                if hidden { " · hidden in the show" } else { "" }
            ));
            let mut notes = String::new();
            for (shape, raw) in children(inner) {
                let class = shape.attr("presentation:class").unwrap_or_default();
                if shape.name == "presentation:notes" {
                    // The notes page: its notes frame's text, not the slide's thumbnail.
                    for (frame, raw) in children(raw) {
                        if frame.attr("presentation:class").as_deref() != Some("page") {
                            notes.push_str(&unboxed(&self.flow(raw)));
                        }
                    }
                    continue;
                }
                let body =
                    unboxed(&self.flow(&format!("<{} {}>{raw}</{}>", shape.name, name_attr(&shape), shape.name)));
                match class.as_str() {
                    _ if html_text(&body).trim().is_empty() && !body.contains("<img") && !body.contains("nopic") => {}
                    "title" => html.push_str(&format!("<h2>{}</h2>", esc(html_text(&body).trim()))),
                    "subtitle" => html.push_str(&format!("<div class=\"subtitle\">{body}</div>")),
                    "page-number" | "date-time" | "footer" | "header" => {}
                    _ if body.contains("<img") && html_text(&body).trim().is_empty() => {
                        html.push_str(&format!("<div class=\"pics\">{body}</div>"))
                    }
                    _ => html.push_str(&body),
                }
            }
            if !html_text(&notes).trim().is_empty() {
                with_notes += 1;
                html.push_str(&format!("<div class=\"aside\"><b>Notes</b>{notes}</div>"));
            }
            html.push_str("</section>");
        }
        let mut rich = self.rich;
        rich.push(&html);
        let mut summary = format!("{label} · {}", util::counted(total, what.to_lowercase().as_str(), many));
        if with_notes > 0 {
            summary.push_str(&format!(" · {with_notes} with notes"));
        }
        let mut doc = doc.summary(summary);
        if hidden_count > 0 {
            doc = doc.note(format!(
                "{} hidden in the show, shown here and marked",
                util::counted(hidden_count, "slide is", "slides are")
            ));
        }
        if !deck {
            doc = doc
                .note("the text and pictures of its shapes are shown, page by page: the drawing itself is not drawn");
        }
        if total == 0 {
            return doc.body(Body::unsupported(format!("{label}: no page was found inside")));
        }
        rich.into_doc(doc, "")
    }

    /// A workbook (or a chart's own data table): every sheet a tab.
    fn sheets(self, doc: Doc, label: &str, content: &str) -> Doc {
        let mut grids: Vec<Grid> = Vec::new();
        let (mut row, mut col) = (0usize, 0usize);
        let mut row_repeat = 1usize;
        let mut filled = false;
        let mut doc = doc;
        let mut charts: Vec<Grid> = Vec::new();
        let mut ev = events(content);
        while let Some(e) = ev.next() {
            match e {
                Ev::Open(t) => match t.name {
                    // A chart on a sheet: its numbers are a sheet of their own.
                    "draw:object" => {
                        let nested = if t.empty { None } else { Some(ev.raw_until_close(t.name)) };
                        if let Some(chart) = self.chart(&t.attr("xlink:href").unwrap_or_default(), nested)
                            && charts.len() < 50
                        {
                            let on = grids.last().map(|g| g.name.clone()).unwrap_or_default();
                            charts.push(chart.grid(format!("{on} · {}", chart.label())));
                        }
                    }
                    "chart:chart" => {
                        let class = t.attr("chart:class").unwrap_or_default();
                        doc = doc.meta("chart", class.rsplit(':').next().unwrap_or_default().to_string()).note(
                            "the chart's own data table is shown: the chart itself is drawn by the application, not here",
                        );
                    }
                    "chart:title" | "chart:subtitle" if !t.empty => {
                        let title = ev.text_until_close(t.name);
                        doc = doc.meta(local(t.name), title.trim().to_string());
                    }
                    "table:table" if !t.empty => {
                        let mut grid = Grid::new(t.attr("table:name").unwrap_or_default());
                        grid.hidden = self.style(&t.attr("table:style-name").unwrap_or_default()).0.hidden;
                        grids.push(grid);
                        (row, col) = (0, 0);
                    }
                    "table:table-row" => {
                        row_repeat = t.attr("table:number-rows-repeated").and_then(|n| n.parse().ok()).unwrap_or(1);
                        (col, filled) = (0, false);
                        if t.empty {
                            row = row.saturating_add(row_repeat);
                        }
                    }
                    "table:table-cell" | "table:covered-table-cell" => {
                        let Some(grid) = grids.last_mut() else { continue };
                        let n = |name: &str| t.attr(name).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1);
                        let repeat = n("table:number-columns-repeated");
                        grid.merge(row, col, n("table:number-rows-spanned"), n("table:number-columns-spanned"));
                        if let Some(f) = t.attr("table:formula") {
                            grid.formula(row, col, formula_text(&f));
                        }
                        // The text the cell shows; a cell with a value and
                        // no text (a writer that left it out) shows its value.
                        let mut shown = String::new();
                        if !t.empty {
                            let raw = ev.raw_until_close(t.name);
                            let mut cell = events(raw);
                            while let Some(e) = cell.next() {
                                match e {
                                    Ev::Open(p) if p.name == "text:p" && !p.empty => {
                                        if !shown.is_empty() {
                                            shown.push('\n');
                                        }
                                        shown.push_str(&para_text(&mut cell));
                                    }
                                    Ev::Open(a) if a.name == "office:annotation" && !a.empty => {
                                        cell.raw_until_close(a.name);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if shown.is_empty() {
                            shown = [
                                "office:string-value",
                                "office:value",
                                "office:date-value",
                                "office:time-value",
                                "office:boolean-value",
                            ]
                            .iter()
                            .find_map(|a| t.attr(a))
                            .unwrap_or_default();
                        }
                        if !shown.is_empty() {
                            filled = true;
                            // A cell may stand for many: within the sheet's width.
                            for i in 0..repeat.min(crate::office_kit::SHEET_WIDTH) {
                                grid.set(row, col.saturating_add(i), shown.clone());
                            }
                        }
                        col = col.saturating_add(repeat);
                    }
                    _ => {}
                },
                Ev::Close("table:table-row") => {
                    // A row that stands for many: its cells again, within the cap.
                    if filled
                        && row_repeat > 1
                        && let Some(grid) = grids.last_mut()
                    {
                        grid.repeat_row(row, row_repeat.min(ROW_CAP.saturating_sub(row)));
                    }
                    row = row.saturating_add(row_repeat);
                }
                _ => {}
            }
        }
        if !charts.is_empty() {
            doc = doc.note(format!(
                "{}: not drawn here, the numbers of each are a sheet of their own, after the workbook's",
                util::counted(charts.len(), "chart", "charts")
            ));
            grids.extend(charts);
        }
        workbook(doc, label, grids)
    }
}

/// The opening and closing tags of a style's emphasis.
fn wraps(s: &Style) -> (String, String) {
    let on = [(s.bold, "b"), (s.italic, "i"), (s.underline, "u"), (s.strike, "s"), (s.sup, "sup"), (s.sub, "sub")];
    let open: String = on.iter().filter(|(on, _)| *on).map(|(_, t)| format!("<{t}>")).collect();
    let close: String = on.iter().rev().filter(|(on, _)| *on).map(|(_, t)| format!("</{t}>")).collect();
    (open, close)
}

/// The open paragraph ends: an empty one leaves nothing, and what was
/// met inside it (a text box) follows it.
fn end_para(out: &mut Out, count: &mut usize) {
    let Some((from, start, close)) = out.para.take() else { return };
    for span in out.spans.drain(..).rev().collect::<Vec<_>>() {
        out.html.push_str(&span);
    }
    if out.html.len() == start && close != "</pre>" {
        // Nothing in it: the tag it opened goes too (an empty line of
        // code is a line all the same).
        out.html.truncate(from);
    } else {
        *count += 1;
        out.html.push_str(&close);
    }
    out.html.push_str(&std::mem::take(&mut out.after));
}

/// A paragraph's text for a cell: spaces and tabs as written, line
/// breaks as line ends.
fn para_text(ev: &mut Events) -> String {
    let mut out = String::new();
    for e in ev.by_ref() {
        match e {
            Ev::Text(t) => out.push_str(&t),
            Ev::Open(t) => match t.name {
                "text:s" => {
                    let n = t.attr("text:c").and_then(|c| c.parse::<usize>().ok()).unwrap_or(1).min(200);
                    out.push_str(&" ".repeat(n));
                }
                "text:tab" => out.push('\t'),
                "text:line-break" => out.push('\n'),
                _ => {}
            },
            Ev::Close("text:p") => break,
            Ev::Close(_) => {}
        }
    }
    out
}

/// A formula as a person writes it: `of:=SUM([.C2:.C3])` is `=SUM(C2:C3)`.
fn formula_text(f: &str) -> String {
    let f = f.split_once(":=").map_or(f, |(_, rest)| rest).trim_start_matches('=');
    let mut out = String::from("=");
    let mut chars = f.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                out.push(c);
            }
            '[' | ']' if !quoted => {}
            // A reference's own sheet is a leading dot.
            '.' if !quoted
                && chars.peek().is_some_and(|n| n.is_ascii_alphabetic() || *n == '$')
                && !out.ends_with(|p: char| p.is_alphanumeric() || p == '\'') => {}
            c => out.push(c),
        }
    }
    out
}

/// The text between the first `open` tag's end and the next `close`.
fn between<'x>(xml: &'x str, open: &str, close: &str) -> Option<&'x str> {
    let at = xml.find(open)?;
    let from = at + xml[at..].find('>')? + 1;
    let to = xml[from..].find(close).map_or(xml.len(), |n| from + n);
    Some(&xml[from..to])
}

/// The direct children of a stretch of XML: each one's tag and content.
fn children(xml: &str) -> Vec<(Tag<'_>, &str)> {
    let mut out = Vec::new();
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        if let Ev::Open(t) = e {
            out.push((t, if t.empty { "" } else { ev.raw_until_close(t.name) }));
        }
    }
    out
}

/// A shape's name as an attribute again (its picture's alternative text).
fn name_attr(t: &Tag) -> String {
    t.attr("draw:name").map(|n| format!("draw:name=\"{}\"", esc(&n))).unwrap_or_default()
}

/// A shape's text is its own block: the box around it says nothing more.
fn unboxed(html: &str) -> String {
    html.replace("<div class=\"aside\">", "").replace("</div>", "")
}

fn anchor(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(80).collect()
}

/// A formula: its MathML, drawn by the window, and the source it was
/// typed as.
fn formula(doc: Doc, label: &str, content: &str) -> Doc {
    const KEPT: [&str; 22] = [
        "math",
        "mrow",
        "mi",
        "mn",
        "mo",
        "mtext",
        "mspace",
        "msup",
        "msub",
        "msubsup",
        "mfrac",
        "msqrt",
        "mroot",
        "mover",
        "munder",
        "munderover",
        "mtable",
        "mtr",
        "mtd",
        "mstyle",
        "mfenced",
        "semantics",
    ];
    let mut html = String::new();
    let mut source = String::new();
    let mut open: Vec<&str> = Vec::new();
    let mut ev = events(content);
    while let Some(e) = ev.next() {
        match e {
            Ev::Open(t) if local(t.name) == "annotation" && !t.empty => source = ev.text_until_close(t.name),
            Ev::Open(t) => {
                if let Some(kept) = KEPT.iter().find(|k| **k == local(t.name)).filter(|_| open.len() < 256) {
                    let kept = if matches!(*kept, "semantics" | "mstyle" | "mfenced") { "mrow" } else { kept };
                    html.push_str(&format!("<{kept}>"));
                    match t.empty {
                        true => html.push_str(&format!("</{kept}>")),
                        false => open.push(kept),
                    }
                }
            }
            Ev::Close(n) if KEPT.contains(&local(n)) => {
                if let Some(kept) = open.pop() {
                    html.push_str(&format!("</{kept}>"));
                }
            }
            Ev::Text(t) if !open.is_empty() && !t.trim().is_empty() => html.push_str(&esc(t.trim())),
            _ => {}
        }
    }
    for kept in open.into_iter().rev() {
        html.push_str(&format!("</{kept}>"));
    }
    let source = source.trim();
    if !html.contains("<m") && source.is_empty() {
        return doc.body(Body::unsupported(format!("{label}: no formula was found inside")));
    }
    let mut rich = Rich::default();
    rich.push(&format!("<p class=\"center\" style=\"font-size:1.6em\">{html}</p>"));
    if !source.is_empty() {
        rich.push(&format!("<div class=\"aside\"><b>As typed</b><pre>{}</pre></div>", esc(source)));
    }
    let doc = if source.is_empty() { doc } else { doc.meta("formula", source.chars().take(300).collect::<String>()) };
    rich.into_doc(doc.summary(format!("{label} · drawn from its MathML")), "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::office::read;
    use crate::schema::Sheet;
    use crate::zip::tests::{stored_members, stored_zip};

    fn html(doc: &Doc) -> &str {
        match &doc.body {
            Body::Html { html } => html.split_once("<body").map_or(html.as_str(), |(_, b)| b),
            other => panic!("not a page: {other:?}"),
        }
    }

    fn sheets(doc: &Doc) -> &[Sheet] {
        match &doc.body {
            Body::Sheets { sheets } => sheets,
            other => panic!("not a workbook: {other:?}"),
        }
    }

    /// A flat file keeps its page headers in the one XML there is; a
    /// template of styles alone is no broken file.
    #[test]
    fn a_flat_file_shows_its_headers_and_a_style_template_says_so() {
        let flat = r#"<office:document office:mimetype="application/vnd.oasis.opendocument.text"><office:master-styles><style:master-page><style:header><text:p>Confidential</text:p></style:header></style:master-page></office:master-styles><office:body><office:text><text:p/></office:text></office:body></office:document>"#;
        let doc = read(&crate::scratch::file("a.fodt", flat), Some("fodt")).unwrap();
        assert!(html(&doc).contains("<b>Page header</b><p>Confidential</p>"), "{}", html(&doc));
        let zip = stored_members(&[
            ("mimetype", b"application/vnd.oasis.opendocument.text-template"),
            ("styles.xml", b"<office:document-styles/>"),
        ]);
        let doc = read(&crate::scratch::file("styles.ott", zip), Some("odt")).unwrap();
        assert!(matches!(&doc.body, Body::Unsupported { why, .. } if why.contains("styles alone")));
    }

    /// A text document keeps its headings, its emphasis (by its styles,
    /// through their parents), lists by their list style, a table with a
    /// spanning cell, a link, a note, a comment, a picture and a break.
    #[test]
    fn an_opendocument_text_keeps_its_structure() {
        let styles = r#"<office:document-styles><office:styles>
            <style:style style:name="Strong" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
            <text:list-style style:name="Numbered"><text:list-level-style-number text:level="1" style:num-format="1"/><text:list-level-style-bullet text:level="2"/></text:list-style>
            </office:styles><office:master-styles><style:master-page><style:header><text:p>Confidential</text:p></style:header><style:footer><text:p/></style:footer></style:master-page></office:master-styles></office:document-styles>"#;
        let content = r##"<office:document-content><office:automatic-styles>
            <style:style style:name="T1" style:family="text" style:parent-style-name="Strong"><style:text-properties fo:font-style="italic" style:text-underline-style="solid"/></style:style>
            <style:style style:name="P1" style:family="paragraph"><style:paragraph-properties fo:text-align="center" fo:break-before="page"/></style:style>
            </office:automatic-styles><office:body><office:text>
            <text:tracked-changes><text:changed-region><text:deletion><text:p>gone</text:p></text:deletion></text:changed-region></text:tracked-changes>
            <text:h text:outline-level="2">Report &amp; more</text:h>
            <text:p>plain <text:span text:style-name="T1">loud</text:span><text:s text:c="3"/>x<text:line-break/>
              <text:a xlink:href="https://example.com/?a=1&amp;b=2">site</text:a><text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>The note.</text:p></text:note-body></text:note>
              <office:annotation><dc:creator>Ada</dc:creator><dc:date>2024-01-02T03:04:00</dc:date><text:p>Really?</text:p></office:annotation></text:p>
            <text:p/>
            <text:list text:style-name="Numbered"><text:list-item><text:p>one</text:p><text:list><text:list-item><text:p>inner</text:p></text:list-item></text:list></text:list-item><text:list-item><text:p>two</text:p></text:list-item></text:list>
            <table:table><table:table-row><table:table-cell table:number-columns-spanned="2"><text:p>wide</text:p></table:table-cell><table:covered-table-cell><text:p>never</text:p></table:covered-table-cell></table:table-row></table:table>
            <text:p text:style-name="P1"><draw:frame draw:name="A box"><draw:image xlink:href="Pictures/a.png"/><draw:image xlink:href="Pictures/b.png"/></draw:frame>after</text:p>
            </office:text></office:body></office:document-content>"##;
        let meta = r#"<office:document-meta><office:meta><dc:title>Plan</dc:title><meta:initial-creator>Ada</meta:initial-creator><dc:creator>Bob</dc:creator>
            <meta:document-statistic meta:page-count="3" meta:word-count="120" meta:table-count="0"/></office:meta></office:document-meta>"#;
        let zip = stored_members(&[
            ("mimetype", b"application/vnd.oasis.opendocument.text"),
            ("content.xml", content.as_bytes()),
            ("styles.xml", styles.as_bytes()),
            ("meta.xml", meta.as_bytes()),
            ("Pictures/a.png", b"\x89PNG\r\n\x1a\n"),
            ("Pictures/b.png", b"\x89PNG\r\n\x1a\n"),
        ]);
        let p = crate::scratch::file("a.odt", zip);
        let doc = read(&p, Some("odt")).unwrap();
        let h = html(&doc);
        assert!(h.contains("<h2>Report &amp; more</h2><p>plain <b><i><u>loud</u></i></b> \u{a0} x<br>"), "{h}");
        assert!(h.contains("<a title=\"https://example.com/?a=1&amp;b=2\">site</a><sup><a class=\"fn\" id=\"r-1\" href=\"#n-1\">1</a></sup>"), "{h}");
        assert!(h.contains("<sup class=\"cmt\">comment 1</sup></p><ol><li><p>one</p><ul><li><p>inner</p></li></ul></li><li><p>two</p></li></ol>"), "{h}");
        assert!(
            h.contains("<table><tr><td colspan=\"2\"><p>wide</p></td></tr></table>") && !h.contains("never"),
            "{h}"
        );
        assert!(
            h.contains("<hr class=\"pb\" title=\"page break\"><p class=\"center\"><img src=\"data:image/png;base64,"),
            "{h}"
        );
        assert_eq!(h.matches("<img").count(), 1, "a frame's second picture is its fallback: {h}");
        assert!(
            h.contains("<div class=\"notes\"><p id=\"n-1\"><a class=\"fn\" href=\"#r-1\">1.</a> The note.</p></div>"),
            "{h}"
        );
        assert!(
            h.contains("<div class=\"aside\"><b>Comment 1 · Ada · 2024-01-02 03:04:00</b><p>Really?</p></div>"),
            "{h}"
        );
        assert!(
            h.contains("<div class=\"aside\"><b>Page header</b><p>Confidential</p></div>")
                && !h.contains("Page footer"),
            "{h}"
        );
        assert!(!h.contains("gone") && doc.notes.iter().any(|n| n.starts_with("1 tracked change")), "{:?}", doc.notes);
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!(
            (meta("title"), meta("author"), meta("last changed by"), meta("pages"), meta("tables")),
            (Some("Plan"), Some("Ada"), Some("Bob"), Some("3"), None)
        );
        assert!(doc.summary.starts_with("OpenDocument text · 9 paragraphs"), "{}", doc.summary);
    }

    /// Every sheet is a tab; a cell may stand for many; a merged cell, a
    /// formula and a hidden sheet are kept; padding adds nothing.
    #[test]
    fn an_opendocument_workbook_keeps_every_sheet() {
        let content = r#"<office:document-content><office:automatic-styles><style:style style:name="ta2" style:family="table"><style:table-properties table:display="false"/></style:style></office:automatic-styles>
            <office:body><office:spreadsheet>
            <table:table table:name="One">
            <table:table-row><table:table-cell table:number-columns-spanned="2"><text:p>a</text:p></table:table-cell><table:covered-table-cell/>
              <table:table-cell table:number-columns-repeated="1"/>
              <table:table-cell table:formula="of:=SUM([.A1:.B2];[$Two.A1])*1.5"><text:p>d <text:span>bold</text:span> end</text:p><text:p>line</text:p></table:table-cell>
              <table:table-cell table:number-columns-repeated="16380"/></table:table-row>
            <table:table-row table:number-rows-repeated="2"><table:table-cell table:number-columns-repeated="2" office:value-type="float" office:value="7"/></table:table-row>
            <table:table-row table:number-rows-repeated="1048000"><table:table-cell table:number-columns-repeated="16384"/></table:table-row>
            </table:table>
            <table:table table:name="Two" table:style-name="ta2"><table:table-row><table:table-cell><text:p>other</text:p></table:table-cell></table:table-row></table:table>
            </office:spreadsheet></office:body></office:document-content>"#;
        let p = crate::scratch::file("a.ods", stored_zip("content.xml", content.as_bytes()));
        let doc = read(&p, Some("ods")).unwrap();
        let s = sheets(&doc);
        assert_eq!(s[0].columns, ["A", "B", "C", "D"]);
        assert_eq!(s[0].rows, [["a", "", "", "d bold end\nline"], ["7", "7", "", ""], ["7", "7", "", ""]]);
        assert_eq!(s[0].merges, [[0, 0, 1, 2]]);
        assert_eq!(s[0].formulas[0].text, "=SUM(A1:B2;$Two.A1)*1.5");
        assert_eq!((s[1].name.as_str(), s[1].hidden, s[1].rows[0][0].as_str()), ("Two", true, "other"));
        assert_eq!(doc.summary, "OpenDocument sheet · 2 sheets · 4 rows");
    }

    /// A deck's pages are cards: title, outline as a list, a free text
    /// box, notes; a hidden page is marked. A flat file reads the same,
    /// its picture from its own base64.
    #[test]
    fn a_deck_is_a_card_a_page_packed_or_flat() {
        let content = r#"<?xml version="1.0"?><office:document office:mimetype="application/vnd.oasis.opendocument.presentation">
            <office:meta><dc:title>Kickoff</dc:title></office:meta>
            <office:automatic-styles><style:style style:name="dp2" style:family="drawing-page"><style:drawing-page-properties presentation:visibility="hidden"/></style:style></office:automatic-styles>
            <office:body><office:presentation>
            <draw:page draw:name="Intro"><draw:frame presentation:class="title"><draw:text-box><text:p>Welcome &amp; agenda</text:p></draw:text-box></draw:frame>
              <draw:frame presentation:class="outline"><draw:text-box><text:list><text:list-item><text:p>First</text:p><text:list><text:list-item><text:p>Detail</text:p></text:list-item></text:list></text:list-item></text:list></draw:text-box></draw:frame>
              <draw:frame draw:name="Logo"><draw:image><office:binary-data>iVBORw0KGgo=</office:binary-data></draw:image></draw:frame>
              <presentation:notes><draw:page-thumbnail presentation:class="page"/><draw:frame presentation:class="notes"><draw:text-box><text:p>Smile.</text:p></draw:text-box></draw:frame></presentation:notes></draw:page>
            <draw:page draw:name="page2" draw:style-name="dp2"><draw:custom-shape><text:p>In a shape</text:p></draw:custom-shape></draw:page>
            </office:presentation></office:body></office:document>"#;
        assert_eq!(crate::detect::detect_name(content.as_bytes(), "x.xml").format.id, "fodp");
        let p = crate::scratch::file("a.fodp", content);
        let doc = read(&p, Some("fodp")).unwrap();
        let h = html(&doc);
        assert!(h.contains("<span class=\"label\">Slide 1 · Intro</span><h2>Welcome &amp; agenda</h2><ul><li><p>First</p><ul><li><p>Detail</p></li></ul></li></ul>"), "{h}");
        assert!(
            h.contains("<div class=\"pics\"><img src=\"data:image/png;base64,") && h.contains("alt=\"Logo\""),
            "{h}"
        );
        assert!(h.contains("<div class=\"aside\"><b>Notes</b><p>Smile.</p></div>"), "{h}");
        assert!(h.contains("<section class=\"slide hidden\"><span class=\"label\">Slide 2 · hidden in the show</span><p>In a shape</p>"), "{h}");
        assert_eq!(doc.summary, "Flat OpenDocument deck · 2 slides · 1 with notes");
        assert_eq!(doc.meta.iter().find(|m| m.k == "title").map(|m| m.v.as_str()), Some("Kickoff"));
    }

    /// The kinds the core does not know are told by their mimetype
    /// member; a formula is drawn from its MathML; an encrypted or
    /// empty package says what it is.
    #[test]
    fn the_other_kinds_are_told_and_read() {
        let math = r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><semantics><mrow><msup><mi>a</mi><mn>2</mn></msup><mo stretchy="false">+</mo><mi onclick="x()">b</mi></mrow>
            <annotation encoding="StarMath 5.0">a^2 + b</annotation></semantics></math>"#;
        let zip = stored_members(&[
            ("mimetype", b"application/vnd.oasis.opendocument.formula"),
            ("content.xml", math.as_bytes()),
        ]);
        assert_eq!(crate::detect::detect_name(&zip, "x.zip").format.id, "odf");
        let p = crate::scratch::file("a.odf", zip);
        let doc = read(&p, Some("odf")).unwrap();
        let h = html(&doc);
        assert!(
            h.contains("<math><mrow><mrow><msup><mi>a</mi><mn>2</mn></msup><mo>+</mo><mi>b</mi></mrow></mrow></math>"),
            "{h}"
        );
        assert!(h.contains("<pre>a^2 + b</pre>") && !h.contains("onclick"), "{h}");
        for (mime, id) in [
            ("application/vnd.oasis.opendocument.graphics", "odg"),
            ("application/vnd.sun.xml.writer", "sxw"),
            ("application/vnd.oasis.opendocument.chart", "odc"),
        ] {
            assert_eq!(zip_hook(mime), Some(id));
        }
        assert_eq!(zip_hook("application/epub+zip"), None);
        let chart = r#"<office:document-content><office:body><office:chart><chart:chart chart:class="chart:bar"><chart:title><text:p>Sales</text:p></chart:title>
            <table:table table:name="local-table"><table:table-row><table:table-cell><text:p>Q1</text:p></table:table-cell><table:table-cell office:value="3"><text:p>3</text:p></table:table-cell></table:table-row></table:table></chart:chart></office:chart></office:body></office:document-content>"#;
        let p = crate::scratch::file("a.odc", stored_zip("content.xml", chart.as_bytes()));
        let doc = read(&p, Some("odc")).unwrap();
        assert_eq!(sheets(&doc)[0].rows, [["Q1", "3"]]);
        assert!(
            doc.meta.iter().any(|m| m.k == "chart" && m.v == "bar")
                && doc.meta.iter().any(|m| m.k == "title" && m.v == "Sales")
        );
        let locked =
            stored_members(&[("content.xml", b"\x01\x02"), ("META-INF/manifest.xml", b"<manifest:encryption-data/>")]);
        let p = crate::scratch::file("b.odt", locked);
        assert!(matches!(read(&p, Some("odt")).unwrap().body, Body::Unsupported { .. }));
        let p = crate::scratch::file(
            "c.odt",
            stored_zip("content.xml", b"<office:document-content><office:body><office:text><text:p>cut <text:span"),
        );
        assert!(html(&read(&p, Some("odt")).unwrap()).contains("cut"));
        let p = crate::scratch::file("d.odt", stored_zip("other.xml", b"x"));
        assert!(read(&p, Some("odt")).is_err());
        assert_eq!(formula_text("oooc:=[.A1]+[Sheet2.B2]"), "=A1+Sheet2.B2");
    }

    fn zip_hook(mime: &str) -> Option<&'static str> {
        zip(&[], mime.as_bytes()).map(|h| h.0)
    }
}
