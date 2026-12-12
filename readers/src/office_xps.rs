//! XPS and OpenXPS documents: a ZIP of fixed pages, each a list of
//! paths, glyph runs and pictures at their places. Every page is drawn
//! as it is laid out, in the document's own order.

use crate::office_kit::{Ev, Pack, Rich, esc, events, natural, resolve_path};
use crate::schema::Doc;
use crate::sig::Hit;
use crate::util;

/// A colour (`#RRGGBB`, `#AARRGGBB`, `sc#a,r,g,b`) as `(#rrggbb, opacity)`.
fn colour(value: &str) -> Option<(String, f64)> {
    let v = value.trim();
    if let Some(hex) = v.strip_prefix('#') {
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        return match hex.len() {
            6 => Some((format!("#{}", hex.to_ascii_lowercase()), 1.0)),
            8 => Some((
                format!("#{}", hex[2..].to_ascii_lowercase()),
                f64::from(u8::from_str_radix(&hex[..2], 16).ok()?) / 255.0,
            )),
            _ => None,
        };
    }
    // Linear colour: four (or three) numbers from 0 to 1.
    let parts: Vec<f64> = v.strip_prefix("sc#")?.split(',').filter_map(|p| p.trim().parse().ok()).collect();
    let (alpha, rgb) = match parts.as_slice() {
        [a, r, g, b] => (*a, [*r, *g, *b]),
        [r, g, b] => (1.0, [*r, *g, *b]),
        _ => return None,
    };
    let byte = |linear: f64| (linear.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
    Some((format!("#{:02x}{:02x}{:02x}", byte(rgb[0]), byte(rgb[1]), byte(rgb[2])), alpha.clamp(0.0, 1.0)))
}

/// Numbers separated by commas or spaces.
fn numbers(value: &str) -> Vec<f64> {
    value
        .split([',', ' '])
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.parse::<f64>().ok())
        .filter(|n| n.is_finite())
        .collect()
}

/// A `RenderTransform` as an SVG `transform` attribute (empty: none).
fn transform(value: Option<String>) -> String {
    match value.as_deref().map(numbers).as_deref() {
        Some([a, b, c, d, e, f]) => format!(" transform=\"matrix({a} {b} {c} {d} {e} {f})\""),
        _ => String::new(),
    }
}

/// Path data in the abbreviated syntax, which SVG shares: its fill rule
/// (`F1`: non-zero) split off, and nothing but the syntax's own
/// characters let through.
fn path_data(value: &str) -> Option<(String, bool)> {
    let v = value.trim();
    let (even_odd, rest) = match v.strip_prefix('F') {
        Some(rest) => (rest.trim_start().starts_with('0'), rest.trim_start().get(1..).unwrap_or_default()),
        None => (true, v),
    };
    let known = rest.chars().all(|c| c.is_ascii_digit() || " ,.+-eEMmLlHhVvCcQqSsAaZz\n\r\t".contains(c));
    (known && !rest.trim().is_empty() && rest.len() < 2_000_000).then(|| (rest.trim().to_string(), even_odd))
}

/// A fill or a stroke as SVG attributes.
fn paint(name: &str, value: Option<&str>) -> String {
    match value.and_then(colour) {
        Some((rgb, opacity)) if opacity < 1.0 => format!(" {name}=\"{rgb}\" {name}-opacity=\"{opacity:.3}\""),
        Some((rgb, _)) => format!(" {name}=\"{rgb}\""),
        None => String::new(),
    }
}

/// A path still open: its SVG attributes, what closes its figure, its
/// data with the fill rule (even-odd), and a fill rule said by name.
type Shape = (String, Option<String>, Option<(String, bool)>, String);

/// What a page holds, counted.
#[derive(Default)]
struct Seen {
    words: usize,
    /// Glyph runs that carry glyph numbers and no characters.
    unnamed: usize,
}

/// One fixed page as an SVG: paths, glyph runs as text, pictures from
/// the package.
fn page(xml: &str, part: &str, pack: &Pack, rich: &mut Rich, seen: &mut Seen) -> Option<String> {
    let mut out = String::new();
    let mut size = (0.0, 0.0);
    // The open elements that became an SVG group.
    let mut groups: Vec<bool> = Vec::new();
    // A path whose paint or shape comes in child elements.
    let mut open: Option<Shape> = None;
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        if out.len() > 4 * 1024 * 1024 {
            break;
        }
        match e {
            Ev::Open(t) => match t.local() {
                "FixedPage" => {
                    size = (
                        t.attr("Width").and_then(|w| w.parse().ok()).unwrap_or(0.0),
                        t.attr("Height").and_then(|h| h.parse().ok()).unwrap_or(0.0),
                    )
                }
                "Canvas" => {
                    let opacity =
                        t.attr("Opacity").and_then(|o| o.parse::<f64>().ok()).filter(|o| (0.0..1.0).contains(o));
                    let opacity = opacity.map(|o| format!(" opacity=\"{o:.3}\"")).unwrap_or_default();
                    out.push_str(&format!("<g{}{opacity}>", transform(t.attr("RenderTransform"))));
                    if t.empty {
                        out.push_str("</g>");
                    } else {
                        groups.push(true);
                    }
                }
                "Path" => {
                    let mut attrs = paint("fill", t.attr("Fill").as_deref());
                    if attrs.is_empty() {
                        attrs.push_str(" fill=\"none\"");
                    }
                    attrs.push_str(&paint("stroke", t.attr("Stroke").as_deref()));
                    if let Some(width) =
                        t.attr("StrokeThickness").and_then(|w| w.parse::<f64>().ok()).filter(|w| w.is_finite())
                    {
                        attrs.push_str(&format!(" stroke-width=\"{width}\""));
                    }
                    attrs.push_str(&transform(t.attr("RenderTransform")));
                    let data = t.attr("Data").as_deref().and_then(path_data);
                    match t.empty {
                        true => {
                            if let Some((d, even_odd)) = data {
                                out.push_str(&format!(
                                    "<path d=\"{d}\"{attrs}{}/>",
                                    if even_odd { " fill-rule=\"evenodd\"" } else { "" }
                                ));
                            }
                        }
                        false => open = Some((attrs, None, data, String::new())),
                    }
                }
                // A path's parts written as elements.
                "PathGeometry" => {
                    if let (Some(path), Some(data)) = (&mut open, t.attr("Figures").as_deref().and_then(path_data)) {
                        path.2 = Some(data);
                    }
                    if let (Some(path), Some(rule)) = (&mut open, t.attr("FillRule")) {
                        path.3 = rule;
                    }
                }
                "PathFigure" => {
                    if let (Some(path), [x, y]) =
                        (&mut open, numbers(&t.attr("StartPoint").unwrap_or_default()).as_slice())
                    {
                        let d = &mut path.2.get_or_insert_with(|| (String::new(), true)).0;
                        d.push_str(&format!("M{x} {y}"));
                        if t.attr("IsClosed").as_deref() == Some("true") {
                            path.1 = Some("Z".into());
                        }
                    }
                }
                "PolyLineSegment" | "PolyBezierSegment" | "PolyQuadraticBezierSegment" => {
                    if let Some((d, _)) = open.as_mut().and_then(|p| p.2.as_mut()) {
                        let (letter, group) = match t.local() {
                            "PolyLineSegment" => ('L', 2),
                            "PolyBezierSegment" => ('C', 6),
                            _ => ('Q', 4),
                        };
                        for points in numbers(&t.attr("Points").unwrap_or_default()).chunks_exact(group).take(100_000) {
                            d.push(letter);
                            d.push_str(&points.iter().map(f64::to_string).collect::<Vec<_>>().join(" "));
                        }
                    }
                }
                "SolidColorBrush" => {
                    if let Some(path) = &mut open {
                        let which = if xml[..ev.at()].rfind("Path.Stroke").unwrap_or(0)
                            > xml[..ev.at()].rfind("Path.Fill").unwrap_or(0)
                        {
                            "stroke"
                        } else {
                            "fill"
                        };
                        path.0 = path.0.replace(" fill=\"none\"", "");
                        path.0.push_str(&paint(which, t.attr("Color").as_deref()));
                    }
                }
                // A gradient is shown as its first colour.
                "GradientStop" => {
                    if let Some(path) = open.as_mut().filter(|p| p.0.contains(" fill=\"none\"")) {
                        path.0 = path.0.replace(" fill=\"none\"", "");
                        path.0.push_str(&paint("fill", t.attr("Color").as_deref()));
                    }
                }
                // A picture painted into its viewport.
                "ImageBrush" => {
                    let source = t.attr("ImageSource").unwrap_or_default();
                    let name = source.trim_start_matches('/');
                    let name = if source.starts_with('/') { name.to_string() } else { resolve_path(part, &source) };
                    let bytes = pack.read(&name).unwrap_or_default();
                    if let ([x, y, w, h], Some(url)) =
                        (numbers(&t.attr("Viewport").unwrap_or_default()).as_slice(), rich.url(&bytes))
                    {
                        let moved = open.as_ref().map(|p| {
                            p.0.split(" transform=").nth(1).map(|t| format!(" transform={t}")).unwrap_or_default()
                        });
                        out.push_str(&format!(
                            "<image x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"none\"{} href=\"{url}\"/>",
                            moved.unwrap_or_default()
                        ));
                        // The picture is the path's paint: the path itself adds nothing.
                        open = None;
                    }
                }
                "Glyphs" => {
                    let text = t.attr("UnicodeString").unwrap_or_default();
                    // `{}` in front lets a text begin with a brace.
                    let text = text.strip_prefix("{}").unwrap_or(&text);
                    if text.is_empty() {
                        seen.unnamed += usize::from(t.attr("Indices").is_some_and(|i| !i.is_empty()));
                        continue;
                    }
                    let n = |name: &str| {
                        t.attr(name).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0)
                    };
                    let style = t.attr("StyleSimulations").unwrap_or_default();
                    let mut attrs = format!(
                        "x=\"{}\" y=\"{}\" font-size=\"{}\"",
                        n("OriginX"),
                        n("OriginY"),
                        n("FontRenderingEmSize").max(0.1)
                    );
                    attrs.push_str(&paint("fill", t.attr("Fill").as_deref()));
                    attrs.push_str(&transform(t.attr("RenderTransform")));
                    if style.contains("Bold") {
                        attrs.push_str(" font-weight=\"bold\"");
                    }
                    if style.contains("Italic") {
                        attrs.push_str(" font-style=\"italic\"");
                    }
                    seen.words += text.split_whitespace().count();
                    out.push_str(&format!("<text {attrs} xml:space=\"preserve\">{}</text>", esc(text)));
                }
                _ => {}
            },
            Ev::Close(name) => match crate::office_kit::local(name) {
                "Canvas" => {
                    if groups.pop().is_some() {
                        out.push_str("</g>");
                    }
                }
                "Path" => {
                    if let Some((attrs, close, Some((d, even_odd)), rule)) = open.take() {
                        let even_odd = if rule.is_empty() { even_odd } else { rule != "NonZero" };
                        out.push_str(&format!(
                            "<path d=\"{d}{}\"{attrs}{}/>",
                            close.unwrap_or_default(),
                            if even_odd { " fill-rule=\"evenodd\"" } else { "" }
                        ));
                    }
                }
                _ => {}
            },
            Ev::Text(_) => {}
        }
    }
    for _ in groups {
        out.push_str("</g>");
    }
    (size.0 > 0.0 && size.1 > 0.0).then(|| {
        format!(
            "<svg viewBox=\"0 0 {} {}\" font-family=\"system-ui,sans-serif\" style=\"background:#fff;color:#000\">{out}</svg>",
            size.0, size.1
        )
    })
}

/// Read an XPS or OpenXPS document.
pub fn read(doc: Doc, _id: &str, bytes: &[u8]) -> Result<Doc, String> {
    let pack = Pack::open(bytes)?;
    // The pages in order: the sequence names documents, a document its pages.
    let sources = |part: &str, element: &str| -> Vec<String> {
        let Some(xml) = pack.text(part) else { return Vec::new() };
        events(&xml)
            .filter_map(|e| match e {
                Ev::Open(t) if t.local() == element => t.attr("Source"),
                _ => None,
            })
            .map(|source| match source.strip_prefix('/') {
                Some(rooted) => rooted.to_string(),
                None => resolve_path(part, &source),
            })
            .collect()
    };
    let sequence = pack.names.iter().find(|n| n.to_ascii_lowercase().ends_with(".fdseq")).cloned().unwrap_or_default();
    let mut documents = sources(&sequence, "DocumentReference");
    if documents.is_empty() {
        documents = pack.names.iter().filter(|n| n.to_ascii_lowercase().ends_with(".fdoc")).cloned().collect();
    }
    let mut pages: Vec<String> =
        documents.iter().flat_map(|d| sources(d, "PageContent")).filter(|p| pack.has(p)).collect();
    if pages.is_empty() {
        pages = pack.names.iter().filter(|n| n.to_ascii_lowercase().ends_with(".fpage")).cloned().collect();
        pages.sort_by_key(|n| natural(n));
    }
    if pages.is_empty() {
        return Err("XPS document: it holds no fixed page".into());
    }
    let mut doc = crate::office_ooxml::properties(doc, &pack);
    let mut rich = Rich::default();
    let mut seen = Seen::default();
    let mut shown = 0usize;
    for (i, part) in pages.iter().enumerate() {
        if !rich.room() {
            break;
        }
        let Some(svg) = pack.text(part).and_then(|xml| page(&xml, part, &pack, &mut rich, &mut seen)) else { continue };
        rich.push(&format!("<section class=\"paper\"><span class=\"label\">Page {}</span>{svg}</section>", i + 1));
        shown += 1;
    }
    if shown < pages.len() {
        doc = doc.note(format!("the first {shown} of {} pages are shown", pages.len()));
    }
    if seen.unnamed > 0 {
        doc = doc.note(format!(
            "{} named only by glyph numbers of an embedded font: {} not shown",
            util::counted(seen.unnamed, "run of text is", "runs of text are"),
            if seen.unnamed == 1 { "it is" } else { "they are" }
        ));
    }
    let mut doc =
        doc.note("text is set in the window's own font: the document's embedded fonts are not used").summary(format!(
            "XPS document · {} · {}",
            util::counted(pages.len(), "page", "pages"),
            util::counted(seen.words, "word", "words")
        ));
    if shown == 0 {
        doc = doc.note("none of its pages says its size: nothing is drawn");
    }
    Ok(rich.into_doc(doc, "wide"))
}

pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// The core names the ZIPs that hold a `.fdseq`; a package without one
/// still has its fixed pages.
pub fn zip(names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    names.iter().any(|n| n.to_ascii_lowercase().ends_with(".fpage")).then_some(("xps", "its fixed pages"))
}

pub fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

#[cfg(test)]
mod tests {
    use crate::office::read;
    use crate::schema::Body;
    use crate::zip::tests::stored_members;

    /// Pages come in the order the sequence and the document say; a
    /// page's paths, text runs and pictures are drawn where it puts
    /// them; nothing foreign reaches the page's markup.
    #[test]
    fn an_xps_document_draws_its_pages_in_order() {
        let fdseq = br#"<FixedDocumentSequence><DocumentReference Source="/Documents/1/FixedDocument.fdoc"/></FixedDocumentSequence>"#;
        let fdoc = br#"<FixedDocument><PageContent Source="Pages/2.fpage"/><PageContent Source="Pages/1.fpage"/><PageContent Source="Pages/gone.fpage"/></FixedDocument>"#;
        let two = br##"<FixedPage Width="200" Height="100"><Canvas RenderTransform="1,0,0,1,10,20" Opacity="0.5">
            <Path Fill="#80FF0000" Stroke="sc#1,0,0,1" StrokeThickness="2" Data="F1 M 0,0 L 10,0 10,10 Z"/>
            <Path Data="M 0,0 L 1,1 &quot; onload=&quot;x()" Fill="#000000"/>
            <Glyphs UnicodeString="{}{Hi} &lt;there&gt;" OriginX="5" OriginY="50" FontRenderingEmSize="12" Fill="#112233" StyleSimulations="BoldSimulation" FontUri="/f.odttf"/>
            <Glyphs Indices="12;13" OriginX="5" OriginY="70" FontRenderingEmSize="12"/>
            <Path><Path.Fill><ImageBrush ImageSource="/Resources/a.png" Viewport="1,2,30,40" TileMode="None"/></Path.Fill><Path.Data><PathGeometry Figures="M 1,2 L 31,2 31,42 Z"/></Path.Data></Path>
            <Path Stroke="#00FF00"><Path.Data><PathGeometry FillRule="NonZero"><PathFigure StartPoint="1,1" IsClosed="true"><PolyLineSegment Points="5,1 5,5"/><PolyBezierSegment Points="4,6 3,6 1,5"/></PathFigure></PathGeometry></Path.Data></Path>
            </Canvas></FixedPage>"##;
        let one = br#"<FixedPage Width="200" Height="100"><Glyphs UnicodeString="Second page" OriginX="1" OriginY="2" FontRenderingEmSize="9"/></FixedPage>"#;
        let zip = stored_members(&[
            ("FixedDocumentSequence.fdseq", fdseq),
            ("Documents/1/FixedDocument.fdoc", fdoc),
            ("Documents/1/Pages/1.fpage", one),
            ("Documents/1/Pages/2.fpage", two),
            ("Resources/a.png", b"\x89PNG\r\n\x1a\n"),
        ]);
        assert_eq!(crate::detect::detect_name(&zip, "x.zip").format.id, "xps");
        let doc = read(&crate::scratch::file("a.oxps", zip), Some("xps")).unwrap();
        let Body::Html { html } = &doc.body else { panic!("{:?}", doc.body) };
        let h = html.split_once("<body").unwrap().1;
        assert!(h.find("{Hi}").unwrap() < h.find("Second page").unwrap(), "{h}");
        assert!(h.contains("<svg viewBox=\"0 0 200 100\""), "{h}");
        assert!(h.contains("<g transform=\"matrix(1 0 0 1 10 20)\" opacity=\"0.500\"><path d=\"M 0,0 L 10,0 10,10 Z\" fill=\"#ff0000\" fill-opacity=\"0.502\" stroke=\"#0000ff\" stroke-width=\"2\"/>"), "{h}");
        assert!(h.contains("<text x=\"5\" y=\"50\" font-size=\"12\" fill=\"#112233\" font-weight=\"bold\" xml:space=\"preserve\">{Hi} &lt;there&gt;</text>"), "{h}");
        assert!(h.contains("<image x=\"1\" y=\"2\" width=\"30\" height=\"40\" preserveAspectRatio=\"none\" href=\"data:image/png;base64,"), "{h}");
        assert!(h.contains("<path d=\"M1 1L5 1L5 5C4 6 3 6 1 5Z\" fill=\"none\" stroke=\"#00ff00\"/>"), "{h}");
        assert!(!h.contains("onload") && !h.contains("odttf"), "{h}");
        assert_eq!(doc.summary, "XPS document · 2 pages · 4 words");
        assert!(
            doc.notes.iter().any(|n| n.starts_with("1 run of text is named only by glyph numbers")),
            "{:?}",
            doc.notes
        );
        // No sequence: the pages by their names. No page: said.
        let zip = stored_members(&[("Pages/10.fpage", one), ("Pages/9.fpage", two)]);
        assert_eq!(crate::detect::detect_name(&zip, "x.zip").format.id, "xps");
        let doc = read(&crate::scratch::file("b.xps", zip), Some("xps")).unwrap();
        let Body::Html { html } = &doc.body else { panic!("{:?}", doc.body) };
        assert!(html.find("{Hi}").unwrap() < html.find("Second page").unwrap());
        assert!(read(&crate::scratch::file("c.xps", stored_members(&[("x.txt", b"x")])), Some("xps")).is_err());
        for cut in (0..two.len()).step_by(7) {
            let zip = stored_members(&[("Pages/1.fpage", &two[..cut])]);
            let _ = read(&crate::scratch::file("cut.xps", zip), Some("xps"));
        }
    }
}
