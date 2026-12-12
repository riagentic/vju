//! PowerPoint decks (OOXML): each slide in the presentation's order —
//! its title, its text with its bullets, its tables and pictures, its
//! speaker notes. And Apple's iWork packages, by the preview they carry.

use crate::office_kit::{Ev, Pack, Rich, esc, events, local, natural};
use crate::office_ooxml::{Frame, Rel, rels};
use crate::schema::{Body, Doc};
use crate::util;
use std::collections::HashMap;

/// One paragraph of a shape's text.
#[derive(Default)]
struct Para {
    html: String,
    level: usize,
    /// `Some`: the paragraph says whether it has a bullet.
    bullet: Option<bool>,
}

/// One thing on a slide, in the slide's own order.
enum Item {
    /// A shape's text and its placeholder kind (`title`, `body`, `""`…).
    Text(String, Vec<Para>),
    Picture(String),
    /// A table or a chart, as HTML.
    Table(String),
    /// A diagram: drawn by PowerPoint, named here.
    Other(&'static str),
}

/// A slide part's shapes: text, pictures, tables.
fn shapes(xml: &str, part_rels: &HashMap<String, Rel>, pack: &Pack, rich: &mut Rich) -> (Vec<Item>, bool) {
    let mut items = Vec::new();
    let mut hidden = false;
    let mut kind: Option<String> = None;
    let mut paras: Vec<Para> = Vec::new();
    let mut in_text = false;
    let (mut b, mut i, mut u, mut s, mut link) = (false, false, false, false, None::<String>);
    let mut alt = String::new();
    // A table being read: its rows of cells (`None`: a cell merged away).
    // A table's rows of cells: text and spans; `None` is a cell merged away.
    type Cell = Option<(String, usize, usize)>;
    let mut table: Option<Vec<Vec<Cell>>> = None;
    let mut cell: Option<(usize, usize, bool)> = None;
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        if !rich.room() {
            break;
        }
        match e {
            Ev::Open(t) => match t.local() {
                "sld" => hidden = matches!(t.attr("show").as_deref(), Some("0" | "false")),
                "Fallback" if !t.empty => _ = ev.raw_until_close(t.name),
                "sp" | "graphicFrame" => (kind, alt) = (None, String::new()),
                "cNvPr" => alt = t.attr("descr").filter(|d| !d.is_empty()).unwrap_or_default(),
                "ph" => kind = Some(t.attr("type").unwrap_or_else(|| "body".into())),
                "txBody" if !t.empty => {
                    in_text = true;
                    paras = Vec::new();
                }
                "p" if in_text => paras.push(Para::default()),
                "pPr" if in_text => {
                    if let Some(p) = paras.last_mut() {
                        p.level = t.attr("lvl").and_then(|l| l.parse().ok()).unwrap_or(0);
                    }
                }
                "buNone" | "buChar" | "buAutoNum" | "buBlip" if in_text => {
                    if let Some(p) = paras.last_mut() {
                        p.bullet = Some(t.local() != "buNone");
                    }
                }
                "r" | "fld" if in_text => (b, i, u, s, link) = (false, false, false, false, None),
                "rPr" if in_text => {
                    let on = |name: &str| {
                        t.attr(name).is_some_and(|v| !matches!(v.as_str(), "0" | "false" | "none" | "noStrike"))
                    };
                    (b, i, u, s) = (on("b"), on("i"), on("u"), on("strike"));
                }
                "hlinkClick" if in_text => {
                    link = t
                        .attr("r:id")
                        .and_then(|id| part_rels.get(&id))
                        .filter(|r| r.external)
                        .map(|r| r.target.clone())
                }
                "t" if in_text && !t.empty => {
                    let text = ev.text_until_close(t.name);
                    if let Some(p) = paras.last_mut() {
                        let mut run = esc(&text);
                        for (on, tag) in [(s, "s"), (u, "u"), (i, "i"), (b, "b")] {
                            if on {
                                run = format!("<{tag}>{run}</{tag}>");
                            }
                        }
                        if let Some(url) = &link {
                            run = format!("<a title=\"{}\">{run}</a>", esc(url));
                        }
                        p.html.push_str(&run);
                    }
                }
                "br" if in_text => {
                    if let Some(p) = paras.last_mut() {
                        p.html.push_str("<br>");
                    }
                }
                "blip" => {
                    let rel = t.attr("r:embed").and_then(|id| part_rels.get(&id)).filter(|r| !r.external);
                    if let Some(bytes) = rel.and_then(|r| pack.read(&r.target)) {
                        items.push(Item::Picture(rich.img_tag(&bytes, &alt)));
                    }
                }
                "tbl" if !t.empty => table = Some(Vec::new()),
                "tr" => {
                    if let Some(rows) = &mut table {
                        rows.push(Vec::new());
                    }
                }
                "tc" => {
                    let n = |name: &str| t.attr(name).and_then(|v| v.parse().ok()).unwrap_or(1usize);
                    let merged = t.attr("hMerge").is_some() || t.attr("vMerge").is_some();
                    cell = Some((n("gridSpan"), n("rowSpan"), merged));
                }
                "chart" if t.name == "c:chart" => {
                    let rel = t.attr("r:id").and_then(|id| part_rels.get(&id)).filter(|r| !r.external);
                    items.push(Item::Table(rel.map_or_else(
                        || crate::office_chart::UNREAD.to_string(),
                        |r| crate::office_chart::ooxml_html(pack, &r.target),
                    )));
                }
                "relIds" => items.push(Item::Other("diagram")),
                _ => {}
            },
            Ev::Close(n) => match local(n) {
                "txBody" => {
                    in_text = false;
                    let text = std::mem::take(&mut paras);
                    match (&mut table, cell.take()) {
                        (Some(rows), Some((span, down, merged))) => {
                            let html: String = text
                                .iter()
                                .filter(|p| !p.html.is_empty())
                                .map(|p| format!("<p>{}</p>", p.html))
                                .collect();
                            if let Some(row) = rows.last_mut() {
                                row.push((!merged).then_some((html, span, down)));
                            }
                        }
                        _ if text.iter().any(|p| !p.html.is_empty()) => {
                            items.push(Item::Text(kind.clone().unwrap_or_default(), text))
                        }
                        _ => {}
                    }
                }
                "tbl" => {
                    if let Some(rows) = table.take() {
                        let mut html = String::from("<table>");
                        for row in rows {
                            html.push_str("<tr>");
                            for (cell, span, down) in row.into_iter().flatten() {
                                html.push_str(&format!(
                                    "<td colspan=\"{}\" rowspan=\"{}\">{cell}</td>",
                                    span.min(1000),
                                    down.min(1000)
                                ));
                            }
                            html.push_str("</tr>");
                        }
                        html.push_str("</table>");
                        items.push(Item::Table(html));
                    }
                }
                _ => {}
            },
            Ev::Text(_) => {}
        }
    }
    (items, hidden)
}

/// A shape's paragraphs as HTML: bulleted ones as nested lists (a body
/// placeholder's are bulleted unless they say not), the rest as lines.
fn paragraphs(paras: Vec<Para>, bulleted: bool) -> String {
    let mut frame = Frame::default();
    for p in paras.into_iter().filter(|p| !p.html.is_empty()) {
        if p.bullet.unwrap_or(bulleted) {
            frame.item("b", p.level, ("ul", ""));
            frame.html.push_str(&p.html);
        } else {
            frame.end_lists();
            frame.html.push_str(&format!("<p>{}</p>", p.html));
        }
    }
    frame.end_lists();
    frame.html
}

/// A deck: one card a slide, in the presentation's order.
pub fn read(doc: Doc, pack: &Pack) -> Doc {
    let label = doc.summary.clone();
    let main = rels(pack, "")
        .into_values()
        .find(|r| r.kind == "officeDocument")
        .map(|r| r.target)
        .filter(|t| pack.has(t))
        .unwrap_or_else(|| "ppt/presentation.xml".to_string());
    let main_rels = rels(pack, &main);
    // The order is the presentation's list, not the parts' numbers.
    let mut order: Vec<String> = Vec::new();
    let mut doc = doc;
    for e in events(&pack.text(&main).unwrap_or_default()) {
        let Ev::Open(t) = e else { continue };
        match t.local() {
            "sldId" => order.extend(t.attr("r:id").and_then(|id| main_rels.get(&id)).map(|r| r.target.clone())),
            "sldSz" => {
                let mm = |name: &str| t.attr(name).and_then(|v| v.parse::<f64>().ok()).map(|emu| emu / 36_000.0);
                if let (Some(w), Some(h)) = (mm("cx"), mm("cy")) {
                    doc = doc.meta("slide size", format!("{w:.0} × {h:.0} mm"));
                }
            }
            _ => {}
        }
    }
    if order.is_empty() {
        order =
            pack.names.iter().filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml")).cloned().collect();
        order.sort_by_key(|n| natural(n));
    }
    let mut rich = Rich::default();
    let (mut shown, mut hidden_count, mut with_notes) = (0usize, 0usize, 0usize);
    for (n, part) in order.iter().enumerate() {
        if !rich.room() {
            break;
        }
        let Some(xml) = pack.text(part) else { continue };
        let part_rels = rels(pack, part);
        let (items, hidden) = shapes(&xml, &part_rels, pack, &mut rich);
        shown += 1;
        hidden_count += usize::from(hidden);
        rich.push(&format!(
            "<section class=\"slide{}\"><span class=\"label\">Slide {}{}</span>",
            if hidden { " hidden" } else { "" },
            n + 1,
            if hidden { " · hidden in the show" } else { "" }
        ));
        // The deck's own picture of itself stands on its first slide.
        if n == 0
            && let Some(thumb) =
                pack.names.iter().find(|n| n.starts_with("docProps/thumbnail.")).and_then(|n| pack.read(n))
            && crate::office_kit::image_mime(&thumb).is_some()
        {
            let tag = rich.img_tag(&thumb, "the deck's thumbnail");
            rich.push(&format!("<div class=\"pics\">{tag}</div>"));
        }
        let mut pictures = String::new();
        for item in items {
            match item {
                Item::Text(kind, paras) => match kind.as_str() {
                    "title" | "ctrTitle" => {
                        let title: Vec<String> = paras.into_iter().map(|p| p.html).filter(|h| !h.is_empty()).collect();
                        rich.push(&format!("<h2>{}</h2>", title.join("<br>")));
                    }
                    "subTitle" => {
                        let lines: Vec<String> = paras.into_iter().map(|p| p.html).filter(|h| !h.is_empty()).collect();
                        rich.push(&format!("<p class=\"subtitle\">{}</p>", lines.join("<br>")));
                    }
                    // What every slide repeats: its number, the date, the footer.
                    "sldNum" | "dt" | "ftr" | "hdr" => {}
                    "body" | "obj" => rich.push(&paragraphs(paras, true)),
                    _ => rich.push(&paragraphs(paras, false)),
                },
                Item::Picture(tag) => pictures.push_str(&tag),
                Item::Table(html) => rich.push(&html),
                Item::Other(what) => {
                    rich.push(&format!("<p class=\"nopic\">[{what}: drawn by PowerPoint, not shown here]</p>"))
                }
            }
        }
        if !pictures.is_empty() {
            rich.push(&format!("<div class=\"pics\">{pictures}</div>"));
        }
        // The speaker's notes: the notes slide's body text.
        if let Some(notes) = part_rels.values().find(|r| r.kind == "notesSlide").and_then(|r| pack.text(&r.target)) {
            let (items, _) = shapes(&notes, &HashMap::new(), pack, &mut rich);
            // The notes are the body placeholder's text; a notes page
            // without placeholders keeps them in its text boxes.
            let texts: Vec<(String, Vec<Para>)> = items
                .into_iter()
                .filter_map(|i| match i {
                    Item::Text(kind, paras) if matches!(kind.as_str(), "body" | "") => Some((kind, paras)),
                    _ => None,
                })
                .collect();
            let placed = texts.iter().any(|(kind, _)| kind == "body");
            let text: String = texts
                .into_iter()
                .filter(|(kind, _)| !placed || kind == "body")
                .map(|(_, p)| paragraphs(p, false))
                .collect();
            if !text.is_empty() {
                with_notes += 1;
                rich.push(&format!("<div class=\"aside\"><b>Notes</b>{text}</div>"));
            }
        }
        rich.push("</section>");
    }
    let total = order.len();
    let mut summary = format!("{label} · {}", util::counted(total, "slide", "slides"));
    if with_notes > 0 {
        summary.push_str(&format!(" · {with_notes} with notes"));
    }
    if hidden_count > 0 {
        doc = doc.note(format!(
            "{} hidden in the show, shown here and marked",
            util::counted(hidden_count, "slide is", "slides are")
        ));
    }
    if shown < total {
        doc = doc.note(format!("the first {shown} of {total} slides are shown"));
    }
    if pack.names.iter().any(|n| n.ends_with("vbaProject.bin")) {
        doc = doc.note("it carries macros (a VBA project): they are not run and not shown");
    }
    let doc = doc.summary(summary);
    if total == 0 {
        return doc.body(Body::unsupported(format!("{label}: no slide was found inside")));
    }
    rich.into_doc(doc, "")
}

/// A Pages, Numbers or Keynote package: its text lives in Apple's IWA
/// archives, which are not read here — the preview it carries is shown.
pub fn iwork(doc: Doc, pack: &Pack) -> Doc {
    let label = doc.summary.clone();
    const PREVIEWS: [&str; 5] =
        ["preview.jpg", "QuickLook/Preview.jpg", "preview-web.jpg", "QuickLook/Thumbnail.jpg", "preview-micro.jpg"];
    let mut rich = Rich::default();
    let found = PREVIEWS.iter().find_map(|name| {
        let bytes = pack.read(name).filter(|b| crate::office_kit::image_mime(b).is_some())?;
        Some((*name, rich.url(&bytes)?))
    });
    let mut doc = doc.note(
        "its text lives in Apple's IWA archives, which this reader does not open: the preview the file carries is shown",
    );
    if pack.has("QuickLook/Preview.pdf") {
        doc = doc.meta("preview", "QuickLook/Preview.pdf (a PDF of every page, inside the package)");
    }
    let pictures = pack.names.iter().filter(|n| n.starts_with("Data/") && !n.ends_with('/')).count();
    if pictures > 0 {
        doc = doc.meta("media", util::counted(pictures, "file", "files"));
    }
    match found {
        Some((name, url)) => {
            rich.push(&format!("<img class=\"cover\" src=\"{url}\" alt=\"preview\">"));
            rich.into_doc(doc.meta("shown", name).summary(format!("{label} · its preview picture")), "")
        }
        None => doc.summary(format!("{label} · no preview inside")).body(Body::unsupported(format!(
            "{label}: it carries no preview picture, and its IWA archives are not read here"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use crate::office::read;
    use crate::schema::{Body, Doc};
    use crate::zip::tests::stored_members;

    fn html(doc: &Doc) -> &str {
        match &doc.body {
            Body::Html { html } => html.split_once("<body").map_or(html.as_str(), |(_, b)| b),
            other => panic!("not a page: {other:?}"),
        }
    }

    /// Slides come in the presentation's order, not their parts'; each
    /// keeps its title, its bullets by level, its table, its picture and
    /// its notes; a hidden slide is marked.
    #[test]
    fn a_deck_keeps_its_order_bullets_pictures_and_notes() {
        let pres = r#"<p:presentation><p:sldIdLst><p:sldId id="256" r:id="rId2"/><p:sldId id="257" r:id="rId1"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/></p:presentation>"#;
        let pres_rels = r#"<Relationships><Relationship Id="rId1" Type="t/slide" Target="slides/slide1.xml"/><Relationship Id="rId2" Type="t/slide" Target="slides/slide2.xml"/></Relationships>"#;
        let first = r#"<p:sld><p:cSld><p:spTree>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Plan &amp; goals</a:t></a:r></a:p></p:txBody></p:sp>
            <p:sp><p:nvSpPr><p:nvPr><p:ph idx="1"/></p:nvPr></p:nvSpPr><p:txBody>
              <a:p><a:r><a:rPr b="1"/><a:t>one</a:t></a:r></a:p><a:p><a:pPr lvl="1"/><a:r><a:t>inner</a:t></a:r></a:p>
              <a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr><a:hlinkClick r:id="rId7"/></a:rPr><a:t>plain</a:t></a:r></a:p></p:txBody></p:sp>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldNum"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:fld><a:t>1</a:t></a:fld></a:p></p:txBody></p:sp>
            <p:pic><p:nvPicPr><p:cNvPr id="4" name="p" descr="A box"/></p:nvPicPr><p:blipFill><a:blip r:embed="rId3"/></p:blipFill></p:pic>
            <p:graphicFrame><a:graphic><a:graphicData><a:tbl><a:tr><a:tc gridSpan="2"><a:txBody><a:p><a:r><a:t>wide</a:t></a:r></a:p></a:txBody></a:tc><a:tc hMerge="1"><a:txBody><a:p/></a:txBody></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>
            </p:spTree></p:cSld></p:sld>"#;
        let first_rels = r#"<Relationships><Relationship Id="rId3" Type="t/image" Target="../media/image1.png"/>
            <Relationship Id="rId7" Type="t/hyperlink" Target="https://example.com/" TargetMode="External"/>
            <Relationship Id="rId9" Type="t/notesSlide" Target="../notesSlides/notesSlide1.xml"/></Relationships>"#;
        let notes = r#"<p:notes><p:sp><p:nvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr></p:sp>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Say hello.</a:t></a:r></a:p></p:txBody></p:sp>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldNum"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>9</a:t></a:r></a:p></p:txBody></p:sp></p:notes>"#;
        let second =
            r#"<p:sld show="0"><p:sp><p:txBody><a:p><a:r><a:t>a text box</a:t></a:r></a:p></p:txBody></p:sp></p:sld>"#;
        let zip = stored_members(&[
            ("ppt/presentation.xml", pres.as_bytes()),
            ("ppt/_rels/presentation.xml.rels", pres_rels.as_bytes()),
            ("ppt/slides/slide1.xml", first.as_bytes()),
            ("ppt/slides/_rels/slide1.xml.rels", first_rels.as_bytes()),
            ("ppt/slides/slide2.xml", second.as_bytes()),
            ("ppt/notesSlides/notesSlide1.xml", notes.as_bytes()),
            ("ppt/media/image1.png", b"\x89PNG\r\n\x1a\n"),
        ]);
        let p = crate::scratch::file("a.pptx", zip);
        let doc = read(&p, Some("pptx")).unwrap();
        let h = html(&doc);
        let (hidden, plan) = (h.find("a text box").unwrap(), h.find("Plan &amp; goals").unwrap());
        assert!(hidden < plan, "the presentation's order: {h}");
        assert!(h.contains("<section class=\"slide hidden\"><span class=\"label\">Slide 1 · hidden in the show</span><p>a text box</p>"), "{h}");
        assert!(h.contains("<h2>Plan &amp; goals</h2><ul><li><b>one</b><ul><li>inner</li></ul></li></ul><p><a title=\"https://example.com/\">plain</a></p>"), "{h}");
        assert!(h.contains("<table><tr><td colspan=\"2\" rowspan=\"1\"><p>wide</p></td></tr></table>"), "{h}");
        assert!(
            h.contains("<div class=\"pics\"><img src=\"data:image/png;base64,") && h.contains("alt=\"A box\""),
            "{h}"
        );
        assert!(h.contains("<div class=\"aside\"><b>Notes</b><p>Say hello.</p></div>") && !h.contains(">9<"), "{h}");
        assert_eq!(doc.summary, "PowerPoint deck · 2 slides · 1 with notes");
        assert_eq!(doc.meta.iter().find(|m| m.k == "slide size").map(|m| m.v.as_str()), Some("339 × 190 mm"));
        assert!(doc.notes.iter().any(|n| n.starts_with("1 slide is hidden")), "{:?}", doc.notes);
    }

    /// An iWork package shows the preview it carries, and says its text
    /// is not read; without one it says so.
    #[test]
    fn an_iwork_package_shows_its_preview() {
        let zip =
            stored_members(&[("Index/Document.iwa", b"x"), ("preview.jpg", b"\xff\xd8\xff\xe0"), ("Data/a.png", b"x")]);
        let p = crate::scratch::file("a.pages", zip);
        let doc = read(&p, Some("pages")).unwrap();
        assert!(html(&doc).contains("<img class=\"cover\" src=\"data:image/jpeg;base64,"));
        assert_eq!(doc.summary, "Pages document · its preview picture");
        assert!(doc.notes.iter().any(|n| n.contains("IWA")));
        let p = crate::scratch::file("b.key", stored_members(&[("Index/Document.iwa", b"x")]));
        assert!(matches!(read(&p, Some("keynote")).unwrap().body, Body::Unsupported { .. }));
        let names = ["Index/Document.iwa", "Index/Slide-1.iwa"];
        assert_eq!(crate::office_ooxml::zip(&names, b"").map(|h| h.0), Some("keynote"));
        assert_eq!(crate::office_ooxml::zip(&["Index/Document.iwa"], b""), None, "a name decides the rest");
    }
}
