//! A message as the window shows it: its header block, its attachments
//! and its body as one self-contained page for the sandboxed frame.
//!
//! The page loads nothing and runs nothing. A message's own HTML passes
//! an allow-list: only known elements and attributes are written again,
//! from their parsed values; scripts, forms, frames and objects are gone;
//! a link keeps its target as a tooltip, never as a place to go; a picture
//! is drawn only from the message itself (`cid:` or `data:`), within a
//! byte budget — a remote one is counted and left unloaded. The page's
//! own policy (`default-src 'none'`) says the same again to the engine.

/// One file a message carries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub mime: String,
    /// Its size decoded.
    pub size: u64,
    /// Shown in the body (or meant to be), not attached beside it.
    pub inline: bool,
    pub cid: String,
    /// Where it came from when not the message itself (`in winmail.dat`).
    pub note: String,
}

/// One piece of a message's content, in reading order.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// Plain text; quoted replies (`>`) keep their levels.
    Text(String),
    /// HTML that already passed [`sanitize`].
    Html(String),
    /// A picture of the message's own, as a `data:` URL, and its name.
    Image(String, String),
    /// A titled list of facts: a delivery report, an invitation.
    Facts(String, Vec<(String, String)>),
    /// A message inside the message (forwarded, bounced), and its title.
    Letter(String, Box<Letter>),
    /// One line from the reader about what is not shown.
    Note(String),
}

/// A message, ready to draw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Letter {
    pub subject: String,
    /// The header block: `From`, `To`, `Date`…, in reading order.
    pub fields: Vec<(String, String)>,
    /// Short facts about the whole message: `signed (not verified)`.
    pub marks: Vec<String>,
    pub blocks: Vec<Block>,
    pub attachments: Vec<Attachment>,
}

impl Letter {
    /// Whether any of the content is the message's own HTML.
    fn has_html(&self) -> bool {
        self.blocks.iter().any(|b| match b {
            Block::Html(_) => true,
            Block::Letter(_, l) => l.has_html(),
            _ => false,
        })
    }

    /// The message's text, for a reader that wants words and no page.
    pub fn plain(&self) -> String {
        let mut out = String::new();
        for b in &self.blocks {
            match b {
                Block::Text(t) => out.push_str(t),
                Block::Html(h) => out.push_str(&html_text(h)),
                Block::Letter(_, l) => out.push_str(&l.plain()),
                _ => {}
            }
            out.push('\n');
        }
        out
    }
}

/// What the page may spend: bytes of a message's own markup, and bytes
/// of its own pictures.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub markup: usize,
    pub images: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self { markup: crate::schema::TEXT_CAP, images: 6 << 20 }
    }
}

/// What sanitizing a body found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clean {
    pub html: String,
    /// Pictures the message asks a server for: not loaded.
    pub remote: usize,
    /// Of those, the invisible ones (a pixel wide or high): trackers.
    pub trackers: usize,
    /// `cid:` pictures the message does not hold, or that are no picture.
    pub missing: usize,
    /// Pictures of the message's own left out: past the byte budget.
    pub over_budget: usize,
    /// The markup ran past its budget and was cut there.
    pub cut: bool,
}

/// `&`, `<`, `>` and `"` as their entities: text for a page or a value.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// Elements written again, with their allowed attributes.
const KEEP: &[&str] = &[
    "a",
    "abbr",
    "address",
    "article",
    "aside",
    "b",
    "bdi",
    "bdo",
    "big",
    "blockquote",
    "br",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "details",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "font",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "main",
    "mark",
    "nav",
    "ol",
    "p",
    "pre",
    "q",
    "s",
    "samp",
    "section",
    "small",
    "span",
    "strike",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "tt",
    "u",
    "ul",
    "var",
    "wbr",
];
const VOID: &[&str] = &["br", "hr", "img", "col", "wbr"];
/// Elements dropped with everything inside them.
const DROP: &[&str] = &[
    "script",
    "title",
    "iframe",
    "object",
    "applet",
    "svg",
    "math",
    "template",
    "select",
    "textarea",
    "video",
    "audio",
    "canvas",
    "frameset",
    "noframes",
    "xmp",
    "plaintext",
    "button",
    "noscript",
];
/// Attributes written again on any kept element (`style` is filtered,
/// `href` and `src` have rules of their own).
const ATTRS: &[&str] = &[
    "align",
    "valign",
    "width",
    "height",
    "bgcolor",
    "color",
    "border",
    "cellpadding",
    "cellspacing",
    "colspan",
    "rowspan",
    "dir",
    "lang",
    "title",
    "alt",
    "face",
    "size",
    "class",
    "nowrap",
    "start",
    "span",
];
/// Picture types the frame draws from a `data:` URL; an SVG is a document
/// of its own and is not one of them.
const PICTURES: &[&str] = &["image/png", "image/jpeg", "image/jpg", "image/gif", "image/webp", "image/bmp"];
/// The deepest nest of open elements written.
const NEST: usize = 200;

/// How a body's `cid:` picture is found: its type and its bytes.
pub type Resolve<'a> = &'a mut dyn FnMut(&str) -> Option<(String, Vec<u8>)>;

/// A message's HTML made safe to draw (see the module's words). `resolve`
/// gives a `cid:` or `Content-Location` picture's type and bytes when
/// the message holds it.
pub fn sanitize(html: &str, budget: &mut Budget, resolve: Resolve<'_>) -> Clean {
    let mut c = Clean::default();
    let mut out = String::with_capacity(html.len().min(budget.markup));
    let mut open: Vec<&'static str> = Vec::new();
    let b = html.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if out.len() > budget.markup {
            c.cut = true;
            break;
        }
        let lt = b[i..].iter().position(|x| *x == b'<').map_or(b.len(), |p| i + p);
        text_into(&mut out, &html[i..lt]);
        if lt >= b.len() {
            break;
        }
        let rest = &html[lt..];
        let next = b.get(lt + 1).copied().unwrap_or(0);
        if rest.starts_with("<!--") {
            i = rest.find("-->").map_or(b.len(), |p| lt + p + 3);
        } else if next == b'!' || next == b'?' {
            i = rest.find('>').map_or(b.len(), |p| lt + p + 1);
        } else if next == b'/' || next.is_ascii_alphabetic() {
            let closing = next == b'/';
            let name_at = lt + 1 + usize::from(closing);
            let name_end = b[name_at..]
                .iter()
                .position(|x| !(x.is_ascii_alphanumeric() || matches!(x, b':' | b'-' | b'_')))
                .map_or(b.len(), |p| name_at + p);
            let name = html[name_at..name_end].to_ascii_lowercase();
            if name.is_empty() {
                out.push_str("&lt;");
                i = lt + 1;
                continue;
            }
            let end = tag_end(b, name_end);
            if end >= b.len() {
                // A tag that never ends is no tag, and nothing follows it.
                break;
            }
            let inner = &html[name_end..end.min(b.len())];
            i = (end + 1).min(b.len());
            if closing {
                if let Some(at) = open.iter().rposition(|n| *n == name) {
                    for n in open.drain(at..).rev() {
                        out.push_str(&format!("</{n}>"));
                    }
                }
            } else if name == "style" {
                let close = find_close(&html[i..], "style");
                let css = &html[i..close.map_or(b.len(), |(s, _)| i + s)];
                out.push_str(&format!("<style>{}</style>", css_sheet(css)));
                i = close.map_or(b.len(), |(_, e)| i + e);
            } else if DROP.contains(&name.as_str()) {
                i = find_close(&html[i..], &name).map_or(b.len(), |(_, e)| i + e);
            } else if name == "img" {
                image(&mut out, &attrs(inner), budget, resolve, &mut c);
            } else if let Some(keep) = KEEP.iter().find(|k| **k == name).or((name == "body").then_some(&"div")) {
                let keep: &'static str = keep;
                let void = VOID.contains(&keep);
                if void || open.len() < NEST {
                    out.push('<');
                    out.push_str(keep);
                    attrs_into(&mut out, &name, &attrs(inner));
                    out.push('>');
                    if !void {
                        open.push(keep);
                    }
                }
            }
            // Any other element is not written; what it holds still is.
        } else {
            out.push_str("&lt;");
            i = lt + 1;
        }
    }
    for n in open.into_iter().rev() {
        out.push_str(&format!("</{n}>"));
    }
    budget.markup = budget.markup.saturating_sub(out.len());
    c.html = out;
    c
}

/// Text between tags, written so it can open no tag.
fn text_into(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            ch => out.push(ch),
        }
    }
}

/// Where a tag that began before `from` ends: its `>` outside any quoted
/// value (the text's end when it never closes).
fn tag_end(b: &[u8], from: usize) -> usize {
    let mut quote = 0u8;
    for (i, x) in b.iter().enumerate().skip(from) {
        match (quote, *x) {
            (0, b'>') => return i,
            (0, b'"' | b'\'') => quote = *x,
            (q, x) if q == x => quote = 0,
            _ => {}
        }
    }
    b.len()
}

/// The closing tag of `name` in `s`: where it starts and where it ends.
fn find_close(s: &str, name: &str) -> Option<(usize, usize)> {
    let lower = s.to_ascii_lowercase();
    let start = lower.find(&format!("</{name}"))?;
    let end = lower[start..].find('>').map_or(s.len(), |p| start + p + 1);
    Some((start, end))
}

/// A tag's attributes: lowercase names, values with their entities read.
fn attrs(inner: &str) -> Vec<(String, String)> {
    let b = inner.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() && out.len() < 64 {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'/' | b'>') {
            i += 1;
        }
        if i == start {
            i += 1;
            continue;
        }
        let name = inner[start..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            let vstart;
            match b.get(i) {
                Some(q @ (b'"' | b'\'')) => {
                    vstart = i + 1;
                    i = b[vstart..].iter().position(|x| x == q).map_or(b.len(), |p| vstart + p);
                    value = entities(&inner[vstart..i]);
                    i += 1;
                }
                _ => {
                    vstart = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    value = entities(&inner[vstart..i]);
                }
            }
        }
        out.push((name, value));
    }
    out
}

/// Text with its character references read: the few named ones markup
/// itself needs, and every numeric one.
pub fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).map_or(rest.len(), |p| p + 1);
        let name = &rest[1..end];
        let ch = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            n => n
                .strip_prefix('#')
                .and_then(|n| match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => n.parse().ok(),
                })
                .and_then(char::from_u32),
        };
        match ch {
            Some(ch) => {
                out.push(ch);
                rest = &rest[end..];
                rest = rest.strip_prefix(';').unwrap_or(rest);
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The allowed attributes of a kept element, written from their values.
fn attrs_into(out: &mut String, name: &str, attrs: &[(String, String)]) {
    let mut style = String::new();
    let (mut link, mut title) = (None, None);
    for (k, v) in attrs {
        match k.as_str() {
            "style" => style.push_str(&css_decls(v)),
            // A page's own colours, on the block that stands for its body.
            "bgcolor" if name == "body" && css_word(v) => style.push_str(&format!("background-color:{v};")),
            "text" if name == "body" && css_word(v) => style.push_str(&format!("color:{v};")),
            // A link is shown, never followed: its target is its tooltip.
            "href" if name == "a" => {
                let v = v.trim();
                let lower = v.to_ascii_lowercase();
                if ["http://", "https://", "mailto:", "tel:"].iter().any(|p| lower.starts_with(p)) {
                    link = Some(v.to_string());
                }
            }
            "title" if name == "a" => title = Some(v.clone()),
            k if ATTRS.contains(&k) => out.push_str(&format!(" {k}=\"{}\"", esc(v))),
            _ => {}
        }
    }
    if let Some(t) = link.or(title).filter(|t| !t.is_empty()) {
        out.push_str(&format!(" title=\"{}\"", esc(&t)));
    }
    if !style.is_empty() {
        out.push_str(&format!(" style=\"{}\"", esc(&style)));
    }
}

/// Whether a value is one plain CSS word: a colour's name or its hex.
fn css_word(v: &str) -> bool {
    !v.is_empty() && v.len() < 32 && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '#')
}

/// Whether CSS text could fetch, run or escape: a URL, an import, an
/// expression, a binding, a character escape or a comment.
fn css_risky(lower: &str) -> bool {
    ["url(", "@import", "expression", "behavior", "-moz-binding", "javascript:", "\\", "/*", "<", "image-set", "src("]
        .iter()
        .any(|n| lower.contains(n))
}

/// A `style` attribute's declarations, without the risky ones and
/// without any that would take the element out of the page's flow.
fn css_decls(style: &str) -> String {
    let mut out = String::new();
    for decl in style.split(';') {
        let lower = decl.to_ascii_lowercase();
        let Some((prop, _)) = lower.split_once(':') else { continue };
        if css_risky(&lower) || prop.trim() == "position" || decl.len() > 2000 {
            continue;
        }
        out.push_str(decl.trim());
        out.push(';');
    }
    out
}

/// A style sheet with nothing in it that fetches or escapes: every rule
/// (and every at-rule) holding a URL, an import, an expression or an
/// escape is left out whole, and `position` is no property any more.
fn css_sheet(css: &str) -> String {
    // Comments first: they hide nothing after this.
    let mut clean = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(at) = rest.find("/*") {
        clean.push_str(&rest[..at]);
        rest = rest[at..].find("*/").map_or("", |e| &rest[at + e + 2..]);
    }
    clean.push_str(rest);
    let clean = clean.replace("<!--", "").replace("-->", "");
    let mut out = String::new();
    let mut depth = 0usize;
    let mut start = 0;
    // Top-level statements: `selector { … }`, `@media … { … { … } }`, `@import …;`.
    for (i, ch) in clean.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && matches!(ch, '}' | ';') {
            let rule = &clean[start..=i];
            let lower = rule.to_ascii_lowercase();
            if !css_risky(&lower) && !lower.contains("@font-face") {
                out.push_str(&unpositioned(rule));
            }
            start = i + 1;
        }
    }
    out
}

/// A rule whose `position` declarations do nothing.
fn unpositioned(rule: &str) -> String {
    let lower = rule.to_ascii_lowercase();
    let mut out = String::with_capacity(rule.len());
    let mut last = 0;
    for (at, _) in lower.match_indices("position") {
        // The property itself, not `background-position`.
        let own = lower[..at].trim_end().ends_with(['{', ';']) && lower[at + 8..].trim_start().starts_with(':');
        if own {
            out.push_str(&rule[last..at]);
            out.push_str("-x-p");
            last = at + "position".len();
        }
    }
    out.push_str(&rule[last..]);
    out
}

/// One `<img>`: drawn from the message's own bytes, or left out and counted.
fn image(out: &mut String, attrs: &[(String, String)], budget: &mut Budget, resolve: Resolve<'_>, c: &mut Clean) {
    let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.trim());
    let src: String = get("src").unwrap_or("").chars().filter(|ch| !ch.is_control()).collect();
    let lower = src.to_ascii_lowercase();
    let alt = get("alt").unwrap_or("");
    let own: Option<String> = if let Some(cid) = lower.strip_prefix("cid:").map(|_| &src[4..]) {
        match resolve(cid).filter(|(mime, _)| PICTURES.contains(&mime.as_str())) {
            Some((_, bytes)) if bytes.len() > budget.images => {
                c.over_budget += 1;
                None
            }
            Some((mime, bytes)) => {
                budget.images -= bytes.len();
                Some(crate::util::data_url(&mime, &bytes))
            }
            None => {
                c.missing += 1;
                None
            }
        }
    } else if lower.starts_with("data:") {
        let ok = lower.split_once(";base64,").is_some_and(|(head, data)| {
            PICTURES.contains(&&head[5..])
                && data.bytes().all(|x| x.is_ascii_alphanumeric() || matches!(x, b'+' | b'/' | b'='))
        });
        if ok && src.len() <= budget.images {
            budget.images -= src.len();
            Some(src.clone())
        } else {
            if ok {
                c.over_budget += 1
            } else {
                c.missing += 1
            }
            None
        }
    } else {
        // A server's picture: asking for it would tell the sender this
        // message was opened.
        c.remote += 1;
        let tiny = |k: &str| get(k).and_then(|v| v.trim_end_matches("px").parse::<u32>().ok()).is_some_and(|n| n <= 2);
        if tiny("width") || tiny("height") {
            c.trackers += 1;
            return;
        }
        None
    };
    match own {
        Some(src) => {
            out.push_str(&format!("<img src=\"{src}\""));
            attrs_into(out, "img", attrs);
            out.push('>');
        }
        None => {
            let what = if alt.is_empty() { "picture" } else { alt };
            out.push_str(&format!("<span class=\"vm-img\">{} (not loaded)</span>", esc(what)));
        }
    }
}

/// Sanitized HTML as plain words: its tags gone, its blocks on lines of
/// their own, its references read.
pub fn html_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let Some(gt) = rest[lt..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[lt + 1..lt + gt].to_ascii_lowercase();
        let name = tag.trim_start_matches('/').split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
        rest = &rest[lt + gt + 1..];
        if name == "style" && !tag.starts_with('/') {
            rest = rest.find("</style>").map_or("", |e| &rest[e + 8..]);
        } else if matches!(name, "br" | "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "h4" | "blockquote" | "table")
        {
            out.push('\n');
        }
    }
    out.push_str(rest);
    let text = entities(&out);
    // Runs of blank lines say no more than one.
    let mut lines: Vec<&str> = Vec::new();
    for l in text.lines().map(str::trim) {
        if !(l.is_empty() && lines.last().is_none_or(|p| p.is_empty())) {
            lines.push(l);
        }
    }
    lines.join("\n")
}

/// How deep a plain-text line is quoted (`> > text` is 2), and its text.
fn quote_depth(line: &str) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    loop {
        let t = rest.strip_prefix(' ').filter(|_| depth > 0).unwrap_or(rest);
        match t.strip_prefix('>') {
            Some(r) => {
                depth += 1;
                rest = r;
            }
            None => break,
        }
    }
    (depth, if depth > 0 { rest.strip_prefix(' ').unwrap_or(rest) } else { line })
}

/// Plain text as markup: its lines kept, its quoted replies nested by level.
fn text_html(text: &str) -> String {
    let mut out = String::from("<div class=\"vm-text\">");
    let mut depth = 0usize;
    for line in text.lines() {
        let (d, rest) = quote_depth(line);
        let d = d.min(8);
        while depth < d {
            out.push_str("<blockquote class=\"vm-q\">");
            depth += 1;
        }
        while depth > d {
            out.push_str("</blockquote>");
            depth -= 1;
        }
        out.push_str(&esc(rest));
        out.push('\n');
    }
    out.push_str(&"</blockquote>".repeat(depth));
    out.push_str("</div>");
    out
}

/// The page's own look. The message's header block is drawn by the
/// reader and cannot be restyled away by the message.
const STYLE: &str = "body{margin:0;font:14px/1.5 system-ui,-apple-system,'Segoe UI',sans-serif;color:#1f2328;background:#fff}\
.vm-head{padding:14px 20px 12px;border-bottom:1px solid #d8dee4;background:#f6f8fa;color:#1f2328;font:14px/1.5 system-ui,sans-serif}\
.vm-subject{margin:0 0 8px;font-size:18px;font-weight:600;line-height:1.3;overflow-wrap:anywhere}\
.vm-f{display:grid;grid-template-columns:max-content 1fr;gap:2px 12px;margin:0}\
.vm-f dt{color:#59636e}.vm-f dd{margin:0;overflow-wrap:anywhere}\
.vm-chips{display:flex;flex-wrap:wrap;gap:6px;margin-top:10px}\
.vm-chip{border:1px solid #d0d7de;border-radius:12px;padding:1px 10px;font-size:12px;background:#fff;color:#1f2328}\
.vm-chip i{color:#59636e;font-style:normal}\
.vm-mark{background:#fff8c5;border-color:#d4a72c}\
.vm-body{padding:16px 20px}\
.vm-text{white-space:pre-wrap;overflow-wrap:anywhere}\
.vm-q{margin:2px 0;padding:0 0 0 10px;border-left:3px solid #8c959f;color:#57606a}\
.vm-q .vm-q{border-left-color:#bf8700}.vm-q .vm-q .vm-q{border-left-color:#1a7f37}\
.vm-box{margin:16px 0;border:1px solid #d8dee4;border-radius:8px;overflow:hidden}\
.vm-box>h2{margin:0;padding:6px 14px;font-size:12px;font-weight:600;text-transform:uppercase;letter-spacing:.04em;color:#59636e;background:#f6f8fa;border-bottom:1px solid #d8dee4}\
.vm-box>.vm-f{padding:10px 14px}\
.vm-note{color:#59636e;font-size:12px;margin:10px 0}\
.vm-img{display:inline-block;border:1px dashed #afb8c1;color:#59636e;font-size:12px;padding:1px 6px;border-radius:4px}\
.vm-pic{max-width:100%;height:auto;display:block;margin:10px 0}\
a[title]{color:#0969da;text-decoration:underline;cursor:help}img{max-width:100%}";

/// The same page on a dark desk, for a message that is plain text alone
/// (a message's own HTML assumes white paper).
const DARK: &str = "@media (prefers-color-scheme:dark){body{background:#0d1117;color:#e6edf3}\
.vm-head,.vm-box>h2{background:#161b22;color:#e6edf3;border-color:#30363d}\
.vm-f dt,.vm-note,.vm-chip i,.vm-box>h2,.vm-q{color:#9198a1}.vm-box{border-color:#30363d}\
.vm-chip{background:#0d1117;color:#e6edf3;border-color:#30363d}.vm-mark{background:#3a2d00;border-color:#9e6a03}}";

/// What the header block must stay, whatever a message's style says.
const PINNED: &str = "display:block!important;visibility:visible!important;opacity:1!important;position:static!important;\
height:auto!important;max-height:none!important;overflow:visible!important;transform:none!important";

/// A `dl` of labelled lines.
fn facts_html(fields: &[(String, String)]) -> String {
    let mut out = String::from("<dl class=\"vm-f\">");
    for (k, v) in fields.iter().filter(|(_, v)| !v.is_empty()) {
        out.push_str(&format!("<dt>{}</dt><dd>{}</dd>", esc(k), esc(v)));
    }
    out.push_str("</dl>");
    out
}

/// A message's header block, its attachments and its content.
fn letter_html(l: &Letter) -> String {
    let mut out = format!("<div class=\"vm-head\" style=\"{PINNED}\">");
    let subject = if l.subject.trim().is_empty() { "(no subject)" } else { l.subject.trim() };
    out.push_str(&format!("<h1 class=\"vm-subject\">{}</h1>", esc(subject)));
    out.push_str(&facts_html(&l.fields));
    if !(l.marks.is_empty() && l.attachments.is_empty()) {
        out.push_str("<div class=\"vm-chips\">");
        for m in &l.marks {
            out.push_str(&format!("<span class=\"vm-chip vm-mark\">{}</span>", esc(m)));
        }
        for a in &l.attachments {
            let mut facts = vec![a.mime.clone(), crate::util::size(a.size)];
            facts.extend(a.inline.then(|| "inline".to_string()));
            facts.extend((!a.note.is_empty()).then(|| a.note.clone()));
            let name = if a.name.is_empty() { "(unnamed)" } else { &a.name };
            out.push_str(&format!(
                "<span class=\"vm-chip\"><b>{}</b> <i>{}</i></span>",
                esc(name),
                esc(&facts.join(" · "))
            ));
        }
        out.push_str("</div>");
    }
    out.push_str("</div><div class=\"vm-body\">");
    for b in &l.blocks {
        match b {
            Block::Text(t) => out.push_str(&text_html(t)),
            Block::Html(h) => out.push_str(&format!("<div class=\"vm-html\">{h}</div>")),
            Block::Image(src, name) => {
                // Only a picture this reader made a `data:` URL of is drawn.
                if src.starts_with("data:image/") && !src.contains(['"', '<', '>', ' ']) {
                    out.push_str(&format!("<img class=\"vm-pic\" src=\"{src}\" alt=\"{}\">", esc(name)));
                }
            }
            Block::Facts(title, fields) => {
                out.push_str(&format!("<div class=\"vm-box\"><h2>{}</h2>{}</div>", esc(title), facts_html(fields)));
            }
            Block::Letter(title, inner) => {
                out.push_str(&format!("<div class=\"vm-box\"><h2>{}</h2>{}</div>", esc(title), letter_html(inner)));
            }
            Block::Note(n) => out.push_str(&format!("<p class=\"vm-note\">{}</p>", esc(n))),
        }
    }
    out.push_str("</div>");
    out
}

/// The whole page for the frame: its policy first, then the message.
pub fn page(l: &Letter) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data:; \
         style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'\">\
         <style>{STYLE}{}</style></head><body>{}</body></html>",
        if l.has_html() { "" } else { DARK },
        letter_html(l)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(html: &str) -> Clean {
        sanitize(html, &mut Budget::default(), &mut |cid| {
            (cid == "logo@example.org").then(|| ("image/png".to_string(), b"\x89PNG".to_vec()))
        })
    }

    /// The sanitizer's whole point: nothing that runs, nothing that loads.
    #[test]
    fn scripts_and_remote_loads_are_stripped() {
        let c = clean(
            "<html><head><title>t</title><script>alert(1)</script><link rel=stylesheet href=http://x.example/a.css>\
             <style>@import url(http://x.example/b.css); p{color:red} div{background:url(http://x.example/c.png)}\
             .a{position:fixed;top:0}</style></head>\
             <body bgcolor=\"#ffeedd\" onload=\"evil()\"><p onclick=\"evil()\" style=\"color:blue;background:url(http://x.example/d.png);position:fixed\">Hi</p>\
             <a href=\"javascript:alert(1)\" onmouseover=x>link</a> <a href=\"https://example.org/page\">site</a>\
             <img src=\"http://x.example/open.gif\" width=1 height=1><img src=https://x.example/banner.png alt=Banner>\
             <iframe src=http://x.example></iframe><object data=x></object><form action=http://x.example><input name=q>ok</form>\
             <svg onload=evil()><script>x</script></svg><img src=x onerror=alert(1)><ScRiPt>y</sCrIpT>\
             <div style=\"width:expression(alert(1))\">e</div><meta http-equiv=refresh content=\"0;url=http://x.example\">\
             <base href=http://x.example><video src=http://x.example/v.mp4></video><embed src=http://x.example/e.swf></body></html>",
        );
        let h = c.html.to_ascii_lowercase();
        for banned in [
            "<script",
            "alert(1)",
            "onload",
            "onclick",
            "onerror",
            "onmouseover",
            "javascript:",
            "http://x.example",
            "https://x.example",
            "<iframe",
            "<object",
            "<form",
            "<input",
            "<svg",
            "<link",
            "<meta",
            "<base",
            "<video",
            "<embed",
            "@import",
            "url(",
            "expression",
            "href=",
            "position:fixed",
            "<title",
        ] {
            assert!(!h.contains(banned), "{banned} survived: {}", c.html);
        }
        assert_eq!((c.remote, c.trackers), (3, 1), "{c:?}");
        assert!(c.html.contains("<p style=\"color:blue;\">Hi</p>"), "{}", c.html);
        assert!(c.html.contains("p{color:red}"), "a harmless rule stands: {}", c.html);
        assert!(c.html.contains("background-color:#ffeedd"), "{}", c.html);
        assert!(c.html.contains("<a title=\"https://example.org/page\">site</a>"), "{}", c.html);
        assert!(c.html.contains("Banner (not loaded)") && c.html.contains("ok"), "{}", c.html);
    }

    #[test]
    fn a_messages_own_pictures_are_drawn_within_the_budget() {
        let c = clean(
            "<img src=\"cid:logo@example.org\" alt=logo><img src=cid:gone><img src=\"data:image/gif;base64,R0lGOA==\"><img src=\"data:text/html;base64,PGI+\">",
        );
        assert!(c.html.contains("<img src=\"data:image/png;base64,iVBORw==\" alt=\"logo\">"), "{}", c.html);
        assert!(c.html.contains("data:image/gif;base64,R0lGOA=="), "{}", c.html);
        assert!(!c.html.contains("text/html"), "{}", c.html);
        assert_eq!((c.missing, c.remote), (2, 0));
        let mut small = Budget { markup: 1 << 20, images: 2 };
        let c = sanitize("<img src=cid:a>", &mut small, &mut |_| Some(("image/png".into(), vec![0; 10])));
        assert_eq!(c.over_budget, 1);
        assert!(!c.html.contains("<img"));
    }

    /// Markup that tries to close the reader's own blocks, hide a tag in
    /// an attribute or an entity, or never ends: all of it stays inside.
    #[test]
    fn hostile_markup_stays_inside_its_block() {
        let c = clean(
            "</div></div><b>bold<p>para</b> tail</table> 1 < 2 <a title=\"x>y\" href='&#106;avascript:x'>z</a><div",
        );
        assert!(!c.html.starts_with("</div>"), "{}", c.html);
        assert_eq!(c.html.matches("<b>").count(), c.html.matches("</b>").count());
        assert!(c.html.contains("1 &lt; 2"), "{}", c.html);
        assert!(!c.html.to_ascii_lowercase().contains("href"), "{}", c.html);
        assert!(c.html.ends_with("</a>"), "{}", c.html);
        let c = clean("<style>p{color:red}</style><style>a{b:c}</sty");
        assert!(c.html.starts_with("<style>p{color:red}</style>"), "{}", c.html);
        let deep = "<div>".repeat(5000);
        let c = clean(&deep);
        assert_eq!(c.html.matches("<div>").count(), NEST);
        let mut tiny = Budget { markup: 100, images: 0 };
        assert!(sanitize(&"<p>word</p>".repeat(1000), &mut tiny, &mut |_| None).cut);
    }

    #[test]
    fn a_page_carries_its_policy_its_header_and_its_quotes() {
        let l = Letter {
            subject: "Hello <b>".into(),
            fields: vec![("From".into(), "Ada <ada@example.org>".into()), ("Cc".into(), String::new())],
            marks: vec!["signed (not verified)".into()],
            blocks: vec![Block::Text("hi\n> quoted\n>> deeper\nbye".into())],
            attachments: vec![Attachment {
                name: "a.pdf".into(),
                mime: "application/pdf".into(),
                size: 2048,
                ..Default::default()
            }],
        };
        let p = page(&l);
        assert!(p.contains("default-src 'none'") && p.contains("Hello &lt;b&gt;"), "{p}");
        assert!(p.contains("<dt>From</dt><dd>Ada &lt;ada@example.org&gt;</dd>") && !p.contains("<dt>Cc"), "{p}");
        assert!(p.contains("<b>a.pdf</b> <i>application/pdf · 2.0 KB</i>"), "{p}");
        assert!(
            p.contains(
                "<blockquote class=\"vm-q\">quoted\n<blockquote class=\"vm-q\">deeper\n</blockquote></blockquote>bye"
            ),
            "{p}"
        );
        assert!(p.contains("prefers-color-scheme"), "plain text follows the desk's scheme");
        assert_eq!(html_text("<p>a &amp; b</p><style>x{}</style><div>c<br>d</div>"), "a & b\n\nc\nd");
        assert_eq!(l.plain().trim(), "hi\n> quoted\n>> deeper\nbye");
    }
}
