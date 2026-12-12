//! Documents written as one XML text flow: AbiWord's own format and
//! DocBook, each drawn as the page it describes.

use crate::office_kit::{Ev, Rich, esc, events, html_text, unbase64};
use crate::office_ooxml::Frame;
use crate::schema::Doc;
use crate::util;
use std::collections::HashMap;

/// A `props` attribute (`font-weight:bold; text-align:center`) as pairs.
fn props(raw: &str) -> impl Iterator<Item = (&str, &str)> {
    raw.split(';').filter_map(|p| p.split_once(':')).map(|(k, v)| (k.trim(), v.trim()))
}

/// An AbiWord document: paragraphs by their styles, runs by their
/// properties, lists by their levels, tables by their cells' places,
/// links, pictures from the document's own data, notes, and its facts.
pub fn abw(doc: Doc, xml: &str) -> Doc {
    // The pictures come last in the file, and are named before.
    let mut data: HashMap<String, Vec<u8>> = HashMap::new();
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        let Ev::Open(t) = e else { continue };
        if t.name == "d" && !t.empty {
            let name = t.attr("name").unwrap_or_default();
            let encoded = t.attr("base64").is_none_or(|b| b != "no");
            let raw = ev.text_until_close("d");
            if data.len() < 2000 {
                let bytes = if encoded { unbase64(&raw) } else { None };
                data.insert(name, bytes.unwrap_or_default());
            }
        }
    }
    let mut rich = Rich::default();
    let mut doc = doc;
    // The body, and what is written aside of it (notes, headers).
    let mut frames: Vec<(Frame, &'static str)> = vec![(Frame::default(), "")];
    let mut notes: Vec<String> = Vec::new();
    let mut asides: Vec<(&'static str, String)> = Vec::new();
    // The open paragraph's closing tag, the open runs' and the open
    // table's last row.
    let mut paras: Vec<String> = Vec::new();
    let mut runs: Vec<String> = Vec::new();
    let mut rows: Vec<i64> = Vec::new();
    let (mut paragraphs, mut tables) = (0usize, 0usize);
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        if !rich.room() {
            break;
        }
        let at = frames.len() - 1;
        let (open_frames, kind_now) = (frames.len(), frames[at].1);
        let frame = &mut frames[at].0;
        match e {
            Ev::Open(t) => match t.name {
                "m" if !t.empty => {
                    let key = match t.attr("key").unwrap_or_default().as_str() {
                        "dc.title" => "title",
                        "dc.creator" => "author",
                        "dc.subject" => "subject",
                        "dc.description" => "description",
                        "dc.publisher" => "publisher",
                        "dc.date" => "made",
                        "abiword.keywords" => "keywords",
                        "abiword.generator" => "written by",
                        _ => "",
                    };
                    let value = ev.text_until_close("m");
                    if !key.is_empty() && !value.trim().is_empty() {
                        doc = doc.meta(key, value.trim().chars().take(300).collect::<String>());
                    }
                }
                // Not text: style and list definitions, the data, what was undone.
                "styles" | "lists" | "pagesize" | "data" | "history" | "revisions" | "ignoredwords" | "metadata"
                    if !t.empty =>
                {
                    if t.name != "metadata" {
                        ev.raw_until_close(t.name);
                    }
                }
                "section" => {
                    let kind = t.attr("type").unwrap_or_default();
                    if kind.starts_with("header") || kind.starts_with("footer") {
                        frames.push((
                            Frame::default(),
                            if kind.starts_with("header") { "Page header" } else { "Page footer" },
                        ));
                    }
                }
                "foot" | "endnote" if open_frames < 16 => {
                    frames.push((Frame::default(), "note"));
                    runs.push("\u{1}".into());
                }
                "p" => {
                    let style = t.attr("style").unwrap_or_default();
                    let mut class = "";
                    for (k, v) in props(&t.attr("props").unwrap_or_default()) {
                        if k == "text-align" {
                            class = ["center", "right", "justify"].into_iter().find(|c| *c == v).unwrap_or("");
                        }
                    }
                    let class = if class.is_empty() { String::new() } else { format!(" class=\"{class}\"") };
                    let heading = style.strip_prefix("Heading ").and_then(|n| n.trim().parse::<u8>().ok());
                    let listed = t.attr("listid").filter(|id| id != "0");
                    paragraphs += 1;
                    let (open, close) = match (heading, listed) {
                        (Some(n), _) => {
                            frame.end_lists();
                            let n = n.clamp(1, 6);
                            (format!("<h{n}{class}>"), format!("</h{n}>"))
                        }
                        (None, Some(id)) => {
                            let level =
                                t.attr("level").and_then(|l| l.parse::<usize>().ok()).unwrap_or(1).saturating_sub(1);
                            let numbered =
                                style.contains("Numbered") || style.contains("Case") || style.contains("Roman");
                            frame.item(&id, level, (if numbered { "ol" } else { "ul" }, ""));
                            (String::new(), String::new())
                        }
                        (None, None) => {
                            frame.end_lists();
                            match style.as_str() {
                                "Title" => ("<p class=\"title\">".into(), "</p>".into()),
                                "Subtitle" => ("<p class=\"subtitle\">".into(), "</p>".into()),
                                "Plain Text" => ("<pre>".into(), "</pre>".into()),
                                "Block Text" => ("<blockquote><p>".into(), "</p></blockquote>".into()),
                                _ => (format!("<p{class}>"), "</p>".into()),
                            }
                        }
                    };
                    frame.html.push_str(&open);
                    if t.empty {
                        frame.html.push_str(&close);
                    } else {
                        paras.push(close);
                    }
                }
                "c" if !t.empty => {
                    let mut tags: Vec<&str> = Vec::new();
                    for (k, v) in props(&t.attr("props").unwrap_or_default()) {
                        match (k, v) {
                            ("font-weight", "bold") => tags.push("b"),
                            ("font-style", "italic") => tags.push("i"),
                            ("text-decoration", v) => {
                                tags.extend(v.contains("underline").then_some("u"));
                                tags.extend(v.contains("line-through").then_some("s"));
                            }
                            ("text-position", "superscript") => tags.push("sup"),
                            ("text-position", "subscript") => tags.push("sub"),
                            _ => {}
                        }
                    }
                    frame.html.extend(tags.iter().map(|t| format!("<{t}>")));
                    runs.push(tags.iter().rev().map(|t| format!("</{t}>")).collect());
                }
                "a" if !t.empty => {
                    let href = t.attr("xlink:href").unwrap_or_default();
                    match href.strip_prefix('#') {
                        Some(mark) => frame.html.push_str(&format!("<a href=\"#{}\">", esc(&format!("bm-{mark}")))),
                        None => frame.html.push_str(&format!("<a title=\"{}\">", esc(&href))),
                    }
                    runs.push("</a>".into());
                }
                "bookmark" if t.attr("type").as_deref() == Some("start") => {
                    frame.html.push_str(&format!(
                        "<a id=\"{}\"></a>",
                        esc(&format!("bm-{}", t.attr("name").unwrap_or_default()))
                    ));
                }
                "image" => {
                    let bytes = t.attr("dataid").and_then(|id| data.get(&id).cloned()).unwrap_or_default();
                    let tag = rich.img_tag(&bytes, &t.attr("alt").or_else(|| t.attr("title")).unwrap_or_default());
                    frames[at].0.html.push_str(&tag);
                }
                "br" => frame.html.push_str("<br>"),
                "pbr" => frame.html.push_str("<hr class=\"pb\" title=\"page break\">"),
                "table" => {
                    frame.end_lists();
                    frame.html.push_str("<table>");
                    rows.push(-1);
                    tables += 1;
                }
                "cell" => {
                    // A cell says where it sits: a new top edge is a new row.
                    let mut place = [0i64; 4];
                    for (k, v) in props(&t.attr("props").unwrap_or_default()) {
                        let slot =
                            ["top-attach", "bot-attach", "left-attach", "right-attach"].iter().position(|n| *n == k);
                        if let (Some(slot), Ok(n)) = (slot, v.parse::<i64>()) {
                            place[slot] = n;
                        }
                    }
                    let [top, bottom, left, right] = place;
                    if let Some(row) = rows.last_mut()
                        && *row != top
                    {
                        frame.html.push_str(if *row < 0 { "<tr>" } else { "</tr><tr>" });
                        *row = top;
                    }
                    let span = |n: i64, name: &str| {
                        if (2..1000).contains(&n) { format!(" {name}=\"{n}\"") } else { String::new() }
                    };
                    frame.html.push_str(&format!(
                        "<td{}{}>",
                        span(bottom - top, "rowspan"),
                        span(right - left, "colspan")
                    ));
                }
                _ => {}
            },
            Ev::Close(name) => match name {
                "p" => {
                    // Runs left open end with their paragraph (a note's own
                    // paragraphs end only theirs).
                    while let Some(run) = runs.pop_if(|run| run != "\u{1}") {
                        frame.html.push_str(&run);
                    }
                    frame.html.push_str(&paras.pop().unwrap_or_default());
                }
                "c" | "a" => frame.html.push_str(&runs.pop_if(|run| run != "\u{1}").unwrap_or_default()),
                "cell" => {
                    frame.end_lists();
                    frame.html.push_str("</td>");
                }
                "table" => {
                    frame.end_lists();
                    let open = rows.pop().is_some_and(|row| row >= 0);
                    frame.html.push_str(if open { "</tr></table>" } else { "</table>" });
                }
                "foot" | "endnote" | "section" if open_frames > 1 && (name != "section" || kind_now != "note") => {
                    let (mut done, kind) = frames.pop().unwrap_or_default();
                    done.end_lists();
                    if kind == "note" {
                        runs.retain(|run| run != "\u{1}");
                        notes.push(done.html);
                        let n = notes.len();
                        let at = frames.len() - 1;
                        frames[at]
                            .0
                            .html
                            .push_str(&format!("<sup><a class=\"fn\" id=\"r-{n}\" href=\"#n-{n}\">{n}</a></sup>"));
                    } else if !html_text(&done.html).trim().is_empty() && asides.len() < 64 {
                        asides.push((kind, done.html));
                    }
                }
                _ => {}
            },
            Ev::Text(text) => {
                // Between paragraphs the file's own line ends are no text.
                if !paras.is_empty() || !text.trim().is_empty() {
                    frame.html.push_str(&esc(&text));
                }
            }
        }
    }
    let mut html = String::new();
    for (mut frame, _) in frames {
        frame.end_lists();
        html.push_str(&frame.html);
    }
    if !notes.is_empty() {
        html.push_str("<div class=\"notes\">");
        for (i, note) in notes.iter().enumerate() {
            let n = i + 1;
            html.push_str(&format!("<div id=\"n-{n}\"><a class=\"fn\" href=\"#r-{n}\">{n}.</a> {note}</div>"));
        }
        html.push_str("</div>");
    }
    for (kind, body) in asides {
        html.push_str(&format!("<div class=\"aside\"><b>{kind}</b>{body}</div>"));
    }
    rich.push(&html);
    if tables > 0 {
        doc = doc.meta("tables", tables.to_string());
    }
    let doc = doc.summary(format!(
        "AbiWord document · {} · {}",
        util::counted(paragraphs, "paragraph", "paragraphs"),
        util::counted(rich.words(), "word", "words")
    ));
    rich.into_doc(doc, "")
}

/// What a DocBook element becomes: its opening and closing HTML.
fn docbook_tag(name: &str, role: &str, in_head: bool) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "para" | "simpara" | "formalpara" => ("<p>", "</p>"),
        "emphasis" if matches!(role, "bold" | "strong") => ("<b>", "</b>"),
        "emphasis" | "firstterm" | "citetitle" | "replaceable" | "foreignphrase" => ("<i>", "</i>"),
        "literal" | "code" | "command" | "filename" | "option" | "varname" | "function" | "classname" | "constant"
        | "userinput" | "computeroutput" | "envar" | "parameter" | "application" | "package" | "systemitem" | "tag"
        | "sgmltag" | "keycap" | "methodname" | "type" | "prompt" => ("<code>", "</code>"),
        "programlisting" | "screen" | "literallayout" | "synopsis" | "cmdsynopsis" => ("<pre>", "</pre>"),
        "itemizedlist" | "simplelist" => ("<ul>", "</ul>"),
        "orderedlist" | "procedure" | "substeps" => ("<ol>", "</ol>"),
        "listitem" | "step" | "member" => ("<li>", "</li>"),
        "variablelist" | "glosslist" => ("<dl>", "</dl>"),
        "term" | "glossterm" => ("<dt>", "</dt>"),
        "glossdef" => ("<dd>", "</dd>"),
        "blockquote" | "epigraph" => ("<blockquote>", "</blockquote>"),
        "attribution" => ("<p class=\"right\">— ", "</p>"),
        "superscript" => ("<sup>", "</sup>"),
        "subscript" => ("<sub>", "</sub>"),
        "quote" => ("“", "”"),
        "note" => ("<div class=\"aside\"><b>Note</b>", "</div>"),
        "tip" => ("<div class=\"aside\"><b>Tip</b>", "</div>"),
        "important" => ("<div class=\"aside\"><b>Important</b>", "</div>"),
        "warning" => ("<div class=\"aside\"><b>Warning</b>", "</div>"),
        "caution" => ("<div class=\"aside\"><b>Caution</b>", "</div>"),
        "abstract" => ("<div class=\"aside\"><b>Abstract</b>", "</div>"),
        "sidebar" => ("<div class=\"aside\">", "</div>"),
        "table" | "informaltable" => ("<table>", "</table>"),
        "row" | "tr" => ("<tr>", "</tr>"),
        "entry" | "td" | "th" if in_head || name == "th" => ("<th>", "</th>"),
        "entry" | "td" => ("<td>", "</td>"),
        "subtitle" => ("<p class=\"subtitle\">", "</p>"),
        "bridgehead" => ("<h4>", "</h4>"),
        "guilabel" | "guimenu" | "guibutton" | "guimenuitem" => ("<b>", "</b>"),
        "example" | "figure" | "equation" => ("<div>", "</div>"),
        "caption" => ("<p class=\"label\">", "</p>"),
        _ => return None,
    })
}

/// A DocBook document: its sections as headings by their depth, its
/// paragraphs, lists, tables, listings, admonitions, links and
/// footnotes; pictures are files beside it, so they are named.
pub fn docbook(doc: Doc, xml: &str) -> Doc {
    const SECTIONS: [&str; 18] = [
        "book",
        "article",
        "part",
        "chapter",
        "appendix",
        "preface",
        "section",
        "sect1",
        "sect2",
        "sect3",
        "sect4",
        "sect5",
        "simplesect",
        "glossary",
        "bibliography",
        "index",
        "refentry",
        "refsect1",
    ];
    let mut rich = Rich::default();
    let mut doc = doc;
    // The page being written, and footnotes being written aside of it.
    let mut outs: Vec<String> = vec![String::new()];
    let mut notes: Vec<String> = Vec::new();
    // Each open element's closing HTML (empty when it draws nothing).
    let mut closers: Vec<(&str, String)> = Vec::new();
    let (mut depth, mut sections, mut in_info, mut in_head) = (0usize, 0usize, 0usize, false);
    let mut title_set = false;
    let mut names: Vec<String> = Vec::new();
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        if !rich.room() || outs.iter().map(String::len).sum::<usize>() > crate::schema::TEXT_CAP {
            rich.cut = true;
            break;
        }
        let at = outs.len() - 1;
        match e {
            Ev::Open(t) => {
                let name = t.local();
                let id = t.attr("xml:id").or_else(|| t.attr("id"));
                let anchor = id.map(|id| format!("<a id=\"{}\"></a>", esc(&format!("d-{id}")))).unwrap_or_default();
                let mut close = String::new();
                match name {
                    _ if SECTIONS.contains(&name) => {
                        depth += 1;
                        sections += usize::from(depth > 1);
                        outs[at].push_str(&anchor);
                    }
                    "info" | "bookinfo" | "articleinfo" | "chapterinfo" | "sectioninfo" | "refmeta" => in_info += 1,
                    "title" => {
                        // The document's own title, a section's, or a block's.
                        let block = closers.last().is_some_and(|(parent, _)| {
                            matches!(
                                *parent,
                                "table"
                                    | "figure"
                                    | "example"
                                    | "note"
                                    | "tip"
                                    | "warning"
                                    | "caution"
                                    | "important"
                                    | "sidebar"
                                    | "formalpara"
                                    | "variablelist"
                                    | "itemizedlist"
                                    | "orderedlist"
                                    | "procedure"
                                    | "equation"
                                    | "abstract"
                                    | "blockquote"
                            )
                        });
                        let (open, end) = if block {
                            ("<p><b>".to_string(), "</b></p>".to_string())
                        } else if depth <= 1 {
                            if !title_set && !t.empty {
                                title_set = true;
                                let rest = &xml[ev.at()..];
                                let text = html_text(rest.split("</").next().unwrap_or_default());
                                if !text.trim().is_empty() {
                                    doc = doc.meta("title", text.trim().chars().take(300).collect::<String>());
                                }
                            }
                            ("<p class=\"title\">".to_string(), "</p>".to_string())
                        } else {
                            let n = depth.clamp(2, 6);
                            (format!("<h{n}>"), format!("</h{n}>"))
                        };
                        outs[at].push_str(&anchor);
                        outs[at].push_str(&open);
                        close = end;
                    }
                    "author" | "editor" | "corpauthor" if in_info > 0 && !t.empty => {
                        let who =
                            html_text(ev.raw_until_close(t.name)).split_whitespace().collect::<Vec<_>>().join(" ");
                        if !who.is_empty() && names.len() < 20 {
                            names.push(who);
                        }
                        continue;
                    }
                    "date" | "pubdate" if in_info > 0 && !t.empty => {
                        let when = ev.text_until_close(t.name);
                        if !when.trim().is_empty() {
                            doc = doc.meta("made", when.trim().chars().take(100).collect::<String>());
                        }
                        continue;
                    }
                    // Facts about the file's making, not its text.
                    "revhistory" | "indexterm" | "authorgroup" | "copyright" | "legalnotice" | "releaseinfo"
                    | "biblioid" | "keywordset" | "subjectset" | "titleabbrev" | "colspec" | "spanspec"
                        if !t.empty =>
                    {
                        ev.raw_until_close(t.name);
                        continue;
                    }
                    "footnote" if outs.len() < 16 && !t.empty => {
                        outs.push(String::new());
                        close = "\u{1}".into();
                    }
                    "ulink" | "link" | "xref" | "olink" | "email" | "uri" => {
                        let to = t.attr("linkend");
                        let url = t.attr("url").or_else(|| t.attr("xlink:href"));
                        match (to, url) {
                            (Some(to), _) => outs[at].push_str(&format!("<a href=\"#{}\">", esc(&format!("d-{to}")))),
                            (None, Some(url)) => match url.strip_prefix('#') {
                                Some(to) => outs[at].push_str(&format!("<a href=\"#{}\">", esc(&format!("d-{to}")))),
                                None => outs[at].push_str(&format!("<a title=\"{}\">", esc(&url))),
                            },
                            (None, None) => outs[at].push_str("<a>"),
                        }
                        if t.empty {
                            // A reference with no words of its own: its target's name.
                            let shown = t.attr("linkend").or_else(|| t.attr("url")).unwrap_or_default();
                            outs[at].push_str(&format!("{}</a>", esc(&shown)));
                        } else {
                            close = "</a>".into();
                        }
                    }
                    "imagedata" | "graphic" | "inlinegraphic" | "videodata" | "audiodata" => {
                        let file = t.attr("fileref").unwrap_or_default();
                        outs[at].push_str(&format!("<span class=\"nopic\">[picture: {}]</span>", esc(&file)));
                    }
                    "thead" | "tfoot" => in_head = true,
                    "varlistentry" | "glossentry" => {}
                    "listitem" if closers.iter().rev().take(2).any(|(n, _)| *n == "varlistentry") => {
                        outs[at].push_str(&format!("{anchor}<dd>"));
                        close = "</dd>".into();
                    }
                    _ => {
                        if let Some((open, end)) = docbook_tag(name, &t.attr("role").unwrap_or_default(), in_head) {
                            outs[at].push_str(&anchor);
                            outs[at].push_str(open);
                            close = end.into();
                        }
                    }
                }
                if t.empty {
                    let at = outs.len() - 1;
                    outs[at].push_str(&close);
                    if SECTIONS.contains(&name) {
                        depth = depth.saturating_sub(1);
                    }
                } else {
                    closers.push((name, close));
                }
            }
            Ev::Close(name) => {
                let name = crate::office_kit::local(name);
                // A close with no open of its name closes nothing.
                let Some(found) = closers.iter().rposition(|(n, _)| *n == name) else { continue };
                for (n, close) in closers.drain(found..).rev().collect::<Vec<_>>() {
                    if close == "\u{1}" && outs.len() > 1 {
                        notes.push(outs.pop().unwrap_or_default());
                        let n = notes.len();
                        let at = outs.len() - 1;
                        outs[at].push_str(&format!("<sup><a class=\"fn\" id=\"r-{n}\" href=\"#n-{n}\">{n}</a></sup>"));
                        continue;
                    }
                    let at = outs.len() - 1;
                    outs[at].push_str(&close);
                    match n {
                        _ if SECTIONS.contains(&n) => depth = depth.saturating_sub(1),
                        "info" | "bookinfo" | "articleinfo" | "chapterinfo" | "sectioninfo" | "refmeta" => {
                            in_info = in_info.saturating_sub(1)
                        }
                        "thead" | "tfoot" => in_head = false,
                        _ => {}
                    }
                }
            }
            Ev::Text(text) => {
                // Between blocks the file's own indentation is no text.
                if !text.trim().is_empty() || closers.last().is_some_and(|(_, close)| !close.is_empty()) {
                    outs[at].push_str(&esc(&text));
                }
            }
        }
    }
    // Cut input leaves elements open: each still closes.
    for (_, close) in closers.into_iter().rev() {
        if close != "\u{1}" {
            let at = outs.len() - 1;
            outs[at].push_str(&close);
        }
    }
    let mut html = outs.join("");
    if !names.is_empty() {
        doc = doc.meta("author", names.join(", "));
    }
    if !notes.is_empty() {
        html.push_str("<div class=\"notes\">");
        for (i, note) in notes.iter().enumerate() {
            let n = i + 1;
            html.push_str(&format!("<div id=\"n-{n}\"><a class=\"fn\" href=\"#r-{n}\">{n}.</a> {note}</div>"));
        }
        html.push_str("</div>");
    }
    rich.push(&html);
    let doc = doc.summary(format!(
        "DocBook document · {} · {}",
        util::counted(sections, "section", "sections"),
        util::counted(rich.words(), "word", "words")
    ));
    rich.into_doc(doc, "")
}

#[cfg(test)]
mod tests {
    use crate::office::read;
    use crate::schema::{Body, Doc};

    fn html(doc: &Doc) -> &str {
        match &doc.body {
            Body::Html { html } => html.split_once("<body").map_or(html.as_str(), |(_, b)| b),
            other => panic!("not a page: {other:?}"),
        }
    }

    const ABW: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE abiword PUBLIC "-//ABISOURCE//DTD AWML 1.0 Strict//EN" "http://www.abisource.com/awml.dtd">
<abiword template="false" xmlns="http://www.abisource.com/awml.dtd" version="3.0.5">
<metadata><m key="dc.title">Plan &amp; notes</m><m key="dc.creator">Ada</m><m key="dc.format">application/x-abiword</m></metadata>
<styles><s type="P" name="Normal" props="font-family:Times"/></styles>
<lists><l id="1" parentid="0" type="5" start-value="0" list-delim="%L" list-decimal="NULL"/></lists>
<section>
<p style="Heading 1">Plan</p>
<p style="Normal" props="text-align:center">plain <c props="font-weight:bold; font-style:italic">loud</c> <c props="text-decoration:underline line-through">marked</c> x<c props="text-position:superscript">2</c> <a xlink:href="https://example.com/?a=1&amp;b=2">site</a><foot footnote-id="0"><p style="Footnote Text">The note.</p></foot>.</p>
<p style="Bullet List" listid="1" level="1">one</p>
<p style="Bullet List" listid="1" level="2">inner</p>
<p style="Normal">after<image dataid="pic"/><pbr/></p>
<table><cell props="bot-attach:1; left-attach:0; right-attach:2; top-attach:0"><p>wide</p></cell>
<cell props="bot-attach:2; left-attach:0; right-attach:1; top-attach:1"><p>a</p></cell><cell props="bot-attach:2; left-attach:1; right-attach:2; top-attach:1"><p>b</p></cell></table>
</section>
<section type="header" id="2"><p>Confidential</p></section>
<data><d name="pic" mime-type="image/png" base64="yes">iVBORw0KGgo=</d></data>
</abiword>"##;

    /// An AbiWord document keeps its headings, emphasis, list levels,
    /// table (a cell's place makes rows and spans), link, picture from
    /// its own data, note and header — plain or gzipped.
    #[test]
    fn an_abiword_document_keeps_its_structure() {
        assert_eq!(crate::detect::detect_name(ABW.as_bytes(), "x.xml").format.id, "abw");
        let p = crate::scratch::file("a.abw", ABW);
        let doc = read(&p, Some("abw")).unwrap();
        let h = html(&doc);
        assert!(h.contains("<h1>Plan</h1><p class=\"center\">plain <b><i>loud</i></b> <u><s>marked</s></u> x<sup>2</sup> <a title=\"https://example.com/?a=1&amp;b=2\">site</a><sup><a class=\"fn\" id=\"r-1\" href=\"#n-1\">1</a></sup>.</p>"), "{h}");
        assert!(h.contains("<ul><li>one<ul><li>inner</li></ul></li></ul><p>after<img src=\"data:image/png;base64,iVBORw0KGgo=\" alt=\"\"><hr class=\"pb\" title=\"page break\"></p>"), "{h}");
        assert!(
            h.contains(
                "<table><tr><td colspan=\"2\"><p>wide</p></td></tr><tr><td><p>a</p></td><td><p>b</p></td></tr></table>"
            ),
            "{h}"
        );
        assert!(
            h.contains(
                "<div class=\"notes\"><div id=\"n-1\"><a class=\"fn\" href=\"#r-1\">1.</a> <p>The note.</p></div></div>"
            ),
            "{h}"
        );
        assert!(h.contains("<div class=\"aside\"><b>Page header</b><p>Confidential</p></div>"), "{h}");
        assert!(!h.contains("Times") && !h.contains("iVBORw0KGgo=</"), "{h}");
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!((meta("title"), meta("author"), meta("tables")), (Some("Plan & notes"), Some("Ada"), Some("1")));
        // Gzipped, it is the same document under its own name.
        use std::io::Write as _;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(ABW.as_bytes()).unwrap();
        let gz = gz.finish().unwrap();
        assert_eq!(crate::detect::detect_name(&gz, "x.gz").format.id, "zabw");
        let p = crate::scratch::file("a.zabw", &gz);
        assert!(html(&read(&p, Some("zabw")).unwrap()).contains("<h1>Plan</h1>"));
        // Cut anywhere, it reads what is whole.
        for cut in (0..ABW.len()).step_by(9) {
            if ABW.is_char_boundary(cut) {
                let p = crate::scratch::file("cut.abw", &ABW[..cut]);
                let _ = read(&p, Some("abw"));
            }
        }
    }

    const DOCBOOK: &str = r##"<?xml version="1.0"?>
<book xmlns="http://docbook.org/ns/docbook" xmlns:xlink="http://www.w3.org/1999/xlink" version="5.0">
  <info><title>The Guide &amp; more</title><author><personname><firstname>Ada</firstname> <surname>Lovelace</surname></personname></author><pubdate>2024-01-02</pubdate></info>
  <chapter xml:id="start"><title>Starting</title>
    <para>Run <command>make</command> with <emphasis>care</emphasis> and <emphasis role="bold">force</emphasis><footnote><para>Or not.</para></footnote>; see <xref linkend="end"/> or <link xlink:href="https://example.com/">the site</link>.</para>
    <section><title>Deeper</title>
      <itemizedlist><listitem><para>one</para></listitem><listitem><para>two</para></listitem></itemizedlist>
      <programlisting>fn main() {
    let x = 1 &lt; 2;
}</programlisting>
      <warning><title>Mind</title><para>Hot.</para></warning>
      <variablelist><varlistentry><term>key</term><listitem><para>its meaning</para></listitem></varlistentry></variablelist>
      <informaltable><tgroup cols="2"><thead><row><entry>H1</entry><entry>H2</entry></row></thead><tbody><row><entry>a</entry><entry>b</entry></row></tbody></tgroup></informaltable>
      <mediaobject><imageobject><imagedata fileref="fig/one.png"/></imageobject></mediaobject>
    </section>
  </chapter>
  <chapter xml:id="end"><title>Ending</title><para>Done.</para></chapter>
</book>"##;

    /// A DocBook document keeps its sections as headings by depth, its
    /// inline marks, list, listing as written, admonition, definition
    /// list, table with its head, links into the page, footnote; a
    /// picture beside the file is named.
    #[test]
    fn a_docbook_document_keeps_its_structure() {
        assert_eq!(crate::detect::detect_name(DOCBOOK.as_bytes(), "x.xml").format.id, "docbook");
        let p = crate::scratch::file("a.dbk", DOCBOOK);
        let doc = read(&p, Some("docbook")).unwrap();
        let h = html(&doc);
        assert!(h.contains("<p class=\"title\">The Guide &amp; more</p>"), "{h}");
        assert!(h.contains("<a id=\"d-start\"></a><h2>Starting</h2>"), "{h}");
        assert!(h.contains("<p>Run <code>make</code> with <i>care</i> and <b>force</b><sup><a class=\"fn\" id=\"r-1\" href=\"#n-1\">1</a></sup>; see <a href=\"#d-end\">end</a> or <a title=\"https://example.com/\">the site</a>.</p>"), "{h}");
        assert!(h.contains("<h3>Deeper</h3>") && h.contains("<ul><li><p>one</p></li><li><p>two</p></li></ul>"), "{h}");
        assert!(h.contains("<pre>fn main() {\n    let x = 1 &lt; 2;\n}</pre>"), "{h}");
        assert!(h.contains("<div class=\"aside\"><b>Warning</b><p><b>Mind</b></p><p>Hot.</p></div>"), "{h}");
        assert!(h.contains("<dl><dt>key</dt><dd><p>its meaning</p></dd></dl>"), "{h}");
        assert!(h.contains("<table><tr><th>H1</th><th>H2</th></tr><tr><td>a</td><td>b</td></tr></table>"), "{h}");
        assert!(h.contains("<span class=\"nopic\">[picture: fig/one.png]</span>"), "{h}");
        assert!(h.contains("<a id=\"d-end\"></a><h2>Ending</h2><p>Done.</p>"), "{h}");
        assert!(
            h.contains(
                "<div class=\"notes\"><div id=\"n-1\"><a class=\"fn\" href=\"#r-1\">1.</a> <p>Or not.</p></div></div>"
            ),
            "{h}"
        );
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!(
            (meta("title"), meta("author"), meta("made")),
            (Some("The Guide & more"), Some("Ada Lovelace"), Some("2024-01-02"))
        );
        assert_eq!(doc.summary.split(" · ").take(2).collect::<Vec<_>>(), ["DocBook document", "3 sections"]);
        // An old one says what it is by its DOCTYPE.
        let old = "<!DOCTYPE article PUBLIC \"-//OASIS//DTD DocBook XML V4.5//EN\" \"docbookx.dtd\"><article><title>Old</title><para>x</para></article>";
        assert_eq!(crate::detect::detect_name(old.as_bytes(), "x.xml").format.id, "docbook");
        assert_ne!(crate::detect::detect_name(b"<article><title>Any</title></article>", "x.xml").format.id, "docbook");
        // A part of a book has no declaration: its name says what it is.
        let part = crate::detect::detect_name(b"<!-- a part -->\n<para>x</para>", "legal.docbook");
        assert_eq!((part.format.id, part.mismatch()), ("docbook", None));
        for cut in (0..DOCBOOK.len()).step_by(11) {
            if DOCBOOK.is_char_boundary(cut) {
                let p = crate::scratch::file("cut.dbk", &DOCBOOK[..cut]);
                let _ = read(&p, Some("docbook"));
            }
        }
    }
}
