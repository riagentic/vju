//! What the office readers share: an XML walk, the page a document is
//! drawn as (HTML the window frames: no script, nothing remote), a
//! cleaner for a book's own HTML, the picture budget, and a sheet's grid.

use crate::schema::{Body, Doc, Formula, ROW_CAP, Sheet, TEXT_CAP};
use crate::util;

// ---- XML ----

/// One opening tag: its name and its attributes' own text.
#[derive(Clone, Copy, Debug)]
pub struct Tag<'a> {
    /// The name as written, prefix and all (`w:p`).
    pub name: &'a str,
    attrs: &'a str,
    /// `<a/>`: nothing closes it.
    pub empty: bool,
}

impl<'a> Tag<'a> {
    /// The name without its namespace prefix.
    pub fn local(&self) -> &'a str {
        local(self.name)
    }

    /// Every attribute, in order: `(name, raw value)`.
    pub fn attrs(&self) -> impl Iterator<Item = (&'a str, &'a str)> {
        let s = self.attrs;
        let mut at = 0usize;
        std::iter::from_fn(move || {
            let b = s.as_bytes();
            while at < b.len() && (b[at].is_ascii_whitespace() || b[at] == b'/') {
                at += 1;
            }
            let start = at;
            while at < b.len() && !b[at].is_ascii_whitespace() && b[at] != b'=' {
                at += 1;
            }
            if at == start {
                return None;
            }
            let name = &s[start..at];
            while at < b.len() && b[at].is_ascii_whitespace() {
                at += 1;
            }
            if b.get(at) != Some(&b'=') {
                return Some((name, ""));
            }
            at += 1;
            while at < b.len() && b[at].is_ascii_whitespace() {
                at += 1;
            }
            let value = match b.get(at) {
                Some(q @ (b'"' | b'\'')) => {
                    let from = at + 1;
                    let end = s[from..].find(*q as char).map_or(s.len(), |n| from + n);
                    at = (end + 1).min(s.len());
                    &s[from..end]
                }
                _ => {
                    let from = at;
                    while at < b.len() && !b[at].is_ascii_whitespace() {
                        at += 1;
                    }
                    &s[from..at]
                }
            };
            Some((name, value))
        })
    }

    /// The attribute named exactly `name`, unescaped.
    pub fn attr(&self, name: &str) -> Option<String> {
        self.attrs().find(|(n, _)| *n == name).map(|(_, v)| unescape(v))
    }

    /// The attribute whose name without its prefix is `name`, unescaped.
    pub fn attr_local(&self, name: &str) -> Option<String> {
        self.attrs().find(|(n, _)| local(n) == name).map(|(_, v)| unescape(v))
    }
}

/// A name without its namespace prefix: `w:p` is `p`.
pub fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// One step of an XML document.
#[derive(Clone, Debug)]
pub enum Ev<'a> {
    Open(Tag<'a>),
    /// A closing tag's name (an empty tag closes itself: `Open` alone).
    Close(&'a str),
    /// Text between tags, unescaped (a CDATA section as it stands).
    Text(String),
}

/// A walk over an XML (or HTML) text: tags and the text between them.
/// Comments, declarations and processing instructions are stepped over;
/// a tag the text never closes ends the walk.
pub struct Events<'a> {
    s: &'a str,
    at: usize,
}

/// Every tag and text of `xml`, in order.
pub fn events(xml: &str) -> Events<'_> {
    Events { s: xml, at: 0 }
}

impl<'a> Events<'a> {
    /// Where the walk stands in its text.
    pub fn at(&self) -> usize {
        self.at
    }

    /// The raw text up to the close of the element just opened (`name`),
    /// stepped over: its children as they are written.
    pub fn raw_until_close(&mut self, name: &str) -> &'a str {
        let from = self.at;
        let mut depth = 1usize;
        loop {
            let before = self.at;
            match self.next() {
                Some(Ev::Open(t)) if t.name == name && !t.empty => depth += 1,
                Some(Ev::Close(n)) if n == name => {
                    depth -= 1;
                    if depth == 0 {
                        return &self.s[from..before];
                    }
                }
                Some(_) => {}
                None => return &self.s[from..],
            }
        }
    }

    /// The text inside the element just opened (`name`), its tags dropped.
    pub fn text_until_close(&mut self, name: &str) -> String {
        let mut out = String::new();
        let mut depth = 1usize;
        for ev in self.by_ref() {
            match ev {
                Ev::Open(t) if t.name == name && !t.empty => depth += 1,
                Ev::Close(n) if n == name => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Ev::Text(t) => out.push_str(&t),
                _ => {}
            }
        }
        out
    }
}

impl<'a> Iterator for Events<'a> {
    type Item = Ev<'a>;

    fn next(&mut self) -> Option<Ev<'a>> {
        loop {
            let rest = self.s.get(self.at..)?;
            if rest.is_empty() {
                return None;
            }
            if !rest.starts_with('<') {
                let end = rest.find('<').unwrap_or(rest.len());
                self.at += end;
                return Some(Ev::Text(unescape(&rest[..end])));
            }
            if let Some(body) = rest.strip_prefix("<![CDATA[") {
                let end = body.find("]]>").unwrap_or(body.len());
                self.at += (9 + end + 3).min(rest.len());
                return Some(Ev::Text(body[..end].to_string()));
            }
            if rest.starts_with("<!--") {
                self.at += rest.find("-->").map_or(rest.len(), |n| n + 3);
                continue;
            }
            if rest.starts_with("<?") {
                self.at += rest.find("?>").map_or(rest.len(), |n| n + 2);
                continue;
            }
            if rest.starts_with("<!") {
                // A DOCTYPE may hold an internal subset in brackets.
                let close = match (rest.find('['), rest.find('>')) {
                    (Some(b), Some(g)) if b < g => rest.find("]>").map(|n| n + 2),
                    (_, g) => g.map(|n| n + 1),
                };
                self.at += close.unwrap_or(rest.len());
                continue;
            }
            // A tag: its end is the first `>` outside a quoted value.
            let mut quote = 0u8;
            let end = rest.bytes().position(|c| {
                match (quote, c) {
                    (0, b'"' | b'\'') => quote = c,
                    (q, c) if q == c => quote = 0,
                    (0, b'>') => return true,
                    _ => {}
                }
                false
            })?;
            self.at += end + 1;
            let inner = &rest[1..end];
            if let Some(name) = inner.strip_prefix('/') {
                return Some(Ev::Close(name.trim()));
            }
            let empty = inner.ends_with('/');
            let inner = inner.strip_suffix('/').unwrap_or(inner);
            let cut = inner.find(|c: char| c.is_whitespace()).unwrap_or(inner.len());
            let name = &inner[..cut];
            if name.is_empty() {
                // A stray `<`: text, not a tag.
                return Some(Ev::Text("<".into()));
            }
            return Some(Ev::Open(Tag { name, attrs: &inner[cut..], empty }));
        }
    }
}

/// XML's entities read: the five named ones and the numbered ones.
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let known = end.and_then(|end| {
            let name = &rest[1..end];
            let c = match name {
                "lt" => '<',
                "gt" => '>',
                "amp" => '&',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                _ => {
                    let n = name.strip_prefix('#')?;
                    let code = match n.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => n.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, end + 1))
        });
        match known {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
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

// ---- text ----

/// Text as HTML shows it: nothing in it is a tag or an attribute's end.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // A control character is no text (tab and line ends are).
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// UTF-16 little-endian bytes as text (an odd last byte is dropped).
pub fn utf16le(raw: &[u8]) -> String {
    let units = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c));
    char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect()
}

/// Windows-1252 bytes as text (Latin-1 for the bytes it leaves alone).
pub fn cp1252(raw: &[u8]) -> String {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    raw.iter().map(|b| if (0x80..0xA0).contains(b) { HIGH[(*b - 0x80) as usize] } else { *b as char }).collect()
}

/// A name's key for the order a person expects: `page2` before `page10`.
pub fn natural(name: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    let mut chars = name.chars().peekable();
    while chars.peek().is_some() {
        let mut word = String::new();
        while let Some(c) = chars.peek().filter(|c| !c.is_ascii_digit()) {
            word.extend(c.to_lowercase());
            chars.next();
        }
        let mut n = 0u64;
        while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
            n = n.saturating_mul(10).saturating_add(u64::from(d));
            chars.next();
        }
        out.push((n, word));
    }
    out
}

/// Base64 read leniently: white space and line ends are stepped over.
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let packed: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    util::unbase64(&packed)
}

// ---- pictures ----

/// The most picture bytes one document carries to the window.
pub const PICTURE_BUDGET: usize = 12 * 1024 * 1024;

/// The kind of picture `bytes` are, when the window draws that kind.
pub fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    let head = &bytes[..bytes.len().min(256)];
    Some(match head {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'B', b'M', ..] if bytes.len() > 26 => "image/bmp",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        _ => {
            let text = String::from_utf8_lossy(head);
            let text = text.trim_start_matches('\u{feff}').trim_start();
            if text.starts_with("<svg")
                || (text.starts_with("<?xml") && String::from_utf8_lossy(bytes).contains("<svg"))
            {
                "image/svg+xml"
            } else {
                return None;
            }
        }
    })
}

/// What a picture the window cannot draw is called.
pub fn image_kind(bytes: &[u8]) -> &'static str {
    match bytes {
        [0x01, 0, 0, 0, ..] if bytes.get(40..44) == Some(b" EMF") => "EMF",
        [0xd7, 0xcd, 0xc6, 0x9a, ..] | [0x01, 0x00, 0x09, 0x00, ..] => "WMF",
        [b'I', b'I', 0x2a, 0, ..] | [b'M', b'M', 0, 0x2a, ..] => "TIFF",
        _ => "unknown kind",
    }
}

/// A document's pictures, within a byte budget: each is carried to the
/// window as a `data:` URL until the budget is spent; the rest are counted.
#[derive(Debug)]
pub struct Pics {
    left: usize,
    /// Pictures shown.
    pub shown: usize,
    /// Pictures left out: past the budget, or of a kind the window cannot draw.
    pub cut: usize,
}

impl Default for Pics {
    fn default() -> Self {
        Self { left: PICTURE_BUDGET, shown: 0, cut: 0 }
    }
}

impl Pics {
    /// `bytes` as a `data:` URL, when it is a picture the window draws and
    /// the budget holds it.
    pub fn url(&mut self, bytes: &[u8]) -> Option<String> {
        // A metafile is played into an SVG, which the window draws.
        if crate::metafile::kind(bytes).is_some() {
            return match crate::metafile::svg(bytes).filter(|d| d.svg.len() <= self.left) {
                Some(d) => {
                    self.left -= d.svg.len();
                    self.shown += 1;
                    Some(util::data_url("image/svg+xml", d.svg.as_bytes()))
                }
                None => {
                    self.cut += 1;
                    None
                }
            };
        }
        match image_mime(bytes) {
            Some(mime) if bytes.len() <= self.left => {
                self.left -= bytes.len();
                self.shown += 1;
                Some(util::data_url(mime, bytes))
            }
            _ => {
                self.cut += 1;
                None
            }
        }
    }

    /// `bytes` as an `<img>`, or the line that stands for a picture left out.
    pub fn img(&mut self, bytes: &[u8], alt: &str) -> String {
        let known = image_mime(bytes).is_some();
        match self.url(bytes) {
            Some(url) => format!("<img src=\"{url}\" alt=\"{}\">", esc(alt)),
            None if known => {
                format!("<span class=\"nopic\">[picture, {}: not shown]</span>", util::size(bytes.len() as u64))
            }
            None => format!(
                "<span class=\"nopic\">[picture, {} ({}): the window cannot draw it]</span>",
                util::size(bytes.len() as u64),
                image_kind(bytes)
            ),
        }
    }

    /// What to say of the pictures left out, if any were.
    pub fn note(&self) -> Option<String> {
        (self.cut > 0).then(|| {
            format!(
                "{} not shown: past the {} picture budget, or of a kind the window cannot draw",
                util::counted(self.cut, "picture is", "pictures are"),
                util::size(PICTURE_BUDGET as u64)
            )
        })
    }
}

// ---- the page ----

/// The page's own look: a reading column in the window's scheme. No rule
/// loads anything.
const PAGE_CSS: &str = "\
:root{color-scheme:light dark;--ink:#1c1e21;--soft:#5f6670;--line:#d9dce1;--tint:#f3f4f6;--paper:#fff;--link:#1a5fb4}\
@media (prefers-color-scheme:dark){:root{--ink:#e3e5e8;--soft:#9aa1ab;--line:#3a3f47;--tint:#25282d;--paper:#17191c;--link:#78aeed}}\
html{background:var(--paper);color:var(--ink)}\
body{margin:0 auto;padding:28px 34px 60px;max-width:50rem;font:16px/1.6 system-ui,-apple-system,'Segoe UI',sans-serif;overflow-wrap:break-word}\
body.wide{max-width:none}\
h1,h2,h3,h4,h5,h6{line-height:1.25;margin:1.4em 0 .5em}h1{font-size:1.9em}h2{font-size:1.5em}h3{font-size:1.25em}h4{font-size:1.1em}h5,h6{font-size:1em}\
p{margin:.6em 0}img{max-width:100%;height:auto;vertical-align:middle}\
a{color:var(--link);text-decoration:underline}a:not([href]){cursor:help}\
table{border-collapse:collapse;margin:1em 0;max-width:100%}td,th{border:1px solid var(--line);padding:4px 9px;vertical-align:top;text-align:left}th{background:var(--tint)}\
td>p:first-child,th>p:first-child,li>p:first-child{margin-top:0}td>p:last-child,th>p:last-child,li>p:last-child{margin-bottom:0}\
pre,code{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:.9em}pre{background:var(--tint);padding:10px 12px;border-radius:6px;overflow:auto;white-space:pre-wrap}\
blockquote{margin:1em 0;padding:0 1em;border-left:3px solid var(--line);color:var(--soft)}\
hr{border:0;border-top:1px solid var(--line);margin:1.6em 0}\
hr.pb{border-top:1px dashed var(--soft);margin:2.4em 0;overflow:visible;text-align:center}\
hr.pb:after{content:attr(title);position:relative;top:-.85em;padding:0 .7em;background:var(--paper);color:var(--soft);font-size:11px;letter-spacing:.08em;text-transform:uppercase}\
.title{font-size:2.1em;font-weight:700;line-height:1.2;margin:.2em 0 .1em}.subtitle{font-size:1.2em;color:var(--soft);margin:0 0 1em}\
.aside{margin:1.2em 0;padding:8px 14px;border-left:3px solid var(--line);background:var(--tint);border-radius:0 6px 6px 0;font-size:.92em}\
.aside>b:first-child,.label{display:block;font-size:11px;letter-spacing:.08em;text-transform:uppercase;color:var(--soft);font-weight:600}\
.notes{margin-top:2.4em;padding-top:.6em;border-top:1px solid var(--line);font-size:.9em}.notes p{margin:.3em 0}\
.ins{text-decoration:underline;text-decoration-color:#2da44e;background:rgba(45,164,78,.14)}.del{text-decoration:line-through;color:var(--soft);background:rgba(207,34,46,.12)}\
.cmt{background:rgba(212,167,44,.25);border-radius:2px}\
.nopic{color:var(--soft);font-size:.85em;font-style:italic}\
.slide{margin:0 0 22px;padding:16px 22px 18px;border:1px solid var(--line);border-radius:10px;background:var(--tint)}\
.slide>h2{margin:.2em 0 .5em}.slide.hidden{opacity:.72;border-style:dashed}\
.slide svg{display:block;width:100%;height:auto;margin:.6em 0;background:var(--paper);border:1px solid var(--line);border-radius:4px}\
.pics{display:flex;flex-wrap:wrap;gap:10px;margin:.7em 0}.pics img{max-height:300px;border-radius:4px}\
.cover{display:block;margin:0 auto 1.6em;max-height:80vh}\
.toc{margin:1em 0 2em;padding:10px 18px;background:var(--tint);border-radius:8px}.toc ol,.toc ul{margin:.2em 0;padding-left:1.3em}.toc>ol,.toc>ul{padding-left:1.1em}\
.center{text-align:center}.right{text-align:right}.justify{text-align:justify}\
.comic{max-width:none;padding:0}.comic img{display:block;margin:0 auto 6px;max-width:100%}\
ul.plain{list-style:none;padding-left:1.2em}\
.b{font-weight:700}.i{font-style:italic}.u{text-decoration:underline}.s{text-decoration:line-through}.u.s{text-decoration:underline line-through}\
.sup{vertical-align:super;font-size:.8em}.sub{vertical-align:sub;font-size:.8em}.mono{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:.9em}\
.big1{font-size:1.9em;line-height:1.25}.big2{font-size:1.5em;line-height:1.25}.big3{font-size:1.25em;line-height:1.25}\
.chart{margin:1.2em 0;padding:10px 14px;border:1px solid var(--line);border-radius:8px;background:var(--paper)}\
.chart figcaption{font-size:11px;letter-spacing:.08em;text-transform:uppercase;color:var(--soft);font-weight:600;margin-bottom:6px}\
.chart svg{display:block;width:100%;max-width:640px;height:auto;margin:0 auto;border:0;background:none}.chart table{font-size:.85em;margin:.6em 0 0}\
.paper{margin:0 auto 22px;max-width:60rem}.paper svg{display:block;width:100%;height:auto;border:1px solid var(--line);margin-top:4px}\
sup a,a.fn{text-decoration:none}";

/// A whole HTML page for the window's frame, from a body this crate
/// wrote. Its policy refuses everything but its own inline style and
/// `data:` pictures: no script runs, nothing is fetched.
pub fn page(title: &str, class: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data:; style-src 'unsafe-inline'\">\
         <title>{}</title><style>{PAGE_CSS}</style></head><body class=\"{class}\">{body}</body></html>",
        esc(title)
    )
}

/// A document's body being written: HTML this crate makes, its pictures
/// within their budget, its text within the text cap.
#[derive(Debug, Default)]
pub struct Rich {
    pub html: String,
    pub pics: Pics,
    /// The text cap was reached: the rest of the document is not written.
    pub cut: bool,
    /// Bytes of `html` that are pictures (they have their own budget).
    pictures: usize,
}

impl Rich {
    /// Whether there is room for more text. Asked before each block: once
    /// it says no, the document says it was cut.
    pub fn room(&mut self) -> bool {
        if self.html.len().saturating_sub(self.pictures) >= TEXT_CAP {
            self.cut = true;
        }
        !self.cut
    }

    pub fn push(&mut self, html: &str) {
        self.html.push_str(html);
    }

    /// Escaped text.
    pub fn text(&mut self, text: &str) {
        self.html.push_str(&esc(text));
    }

    /// A picture (or the line standing for one left out).
    pub fn img(&mut self, bytes: &[u8], alt: &str) {
        let tag = self.pics.img(bytes, alt);
        self.pictures += tag.len();
        self.html.push_str(&tag);
    }

    /// A picture as its `<img>` (or the line standing for one left out),
    /// for a body written elsewhere first: its bytes count as a picture's
    /// once that body is pushed here.
    pub fn img_tag(&mut self, bytes: &[u8], alt: &str) -> String {
        let tag = self.pics.img(bytes, alt);
        self.pictures += tag.len();
        tag
    }

    /// A picture's `data:` URL, counted against the text cap as a picture.
    pub fn url(&mut self, bytes: &[u8]) -> Option<String> {
        let url = self.pics.url(bytes)?;
        self.pictures += url.len();
        Some(url)
    }

    /// The words written so far (tags are not words).
    pub fn words(&self) -> usize {
        html_text(&self.html).split_whitespace().count()
    }

    /// `doc` with this body as its page, and what was left out noted.
    pub fn into_doc(self, doc: Doc, class: &str) -> Doc {
        let mut doc = doc;
        if self.cut {
            doc = doc.note("only the first 2 MB of its text are shown");
        }
        if let Some(note) = self.pics.note() {
            doc = doc.note(note);
        }
        let title = doc.name.clone();
        doc.body(Body::Html { html: page(&title, class, &self.html) })
    }
}

/// What a button field (a "click here and type" place of a template)
/// shows: it has no result, its words are the end of its instruction.
pub fn button_text(instr: &str) -> Option<&str> {
    let rest = ["MACROBUTTON", "GOTOBUTTON"].iter().find_map(|k| instr.trim().strip_prefix(k))?;
    // The macro's or the bookmark's name, then what is shown.
    let (_, shown) = rest.strip_prefix(char::is_whitespace)?.trim_start().split_once(char::is_whitespace)?;
    Some(shown.trim()).filter(|s| !s.is_empty())
}

/// HTML's text alone: tags dropped (a `data:` URL is inside a tag, so it
/// is no text), blocks apart, entities read.
pub fn html_text(html: &str) -> String {
    let mut out = String::new();
    let mut skip: Option<String> = None;
    for ev in events(html) {
        match ev {
            Ev::Open(t) => {
                let name = t.name.to_ascii_lowercase();
                if skip.is_none() && matches!(name.as_str(), "script" | "style" | "head" | "title") && !t.empty {
                    skip = Some(name);
                } else if !out.ends_with([' ', '\n']) {
                    out.push(if matches!(name.as_str(), "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3") {
                        '\n'
                    } else {
                        ' '
                    });
                }
            }
            Ev::Close(n) => {
                if skip.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(n)) {
                    skip = None;
                }
            }
            Ev::Text(t) if skip.is_none() => out.push_str(&html_entities(&t)),
            Ev::Text(_) => {}
        }
    }
    out
}

/// HTML's commonest named entities read (XML's walk leaves them as written).
fn html_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    const NAMED: [(&str, &str); 14] = [
        ("&mdash;", "—"),
        ("&ndash;", "–"),
        ("&hellip;", "…"),
        ("&lsquo;", "‘"),
        ("&rsquo;", "’"),
        ("&ldquo;", "“"),
        ("&rdquo;", "”"),
        ("&laquo;", "«"),
        ("&raquo;", "»"),
        ("&copy;", "©"),
        ("&reg;", "®"),
        ("&trade;", "™"),
        ("&shy;", ""),
        ("&ensp;", " "),
    ];
    NAMED.iter().fold(s.to_string(), |s, (from, to)| s.replace(from, to))
}

// ---- a book's own HTML, made safe ----

/// What a foreign HTML's references become.
pub trait Resolve {
    /// A picture's `src` as a `data:` URL (`None`: the picture is left out).
    fn img(&mut self, _src: &str) -> Option<String> {
        None
    }
    /// A link's `href` as a place in this page (`#id`); `None`: the link
    /// is shown, and goes nowhere.
    fn href(&mut self, _href: &str) -> Option<String> {
        None
    }
    /// An element's `id` as this page knows it (`None`: dropped).
    fn id(&mut self, _id: &str) -> Option<String> {
        None
    }
    /// A foreign `class` as this page's own look words ([`look`] makes
    /// them from a style sheet); `None`: the class says nothing here.
    fn class(&mut self, _class: &str) -> Option<String> {
        None
    }
}

/// What a style sheet's classes mean in this page's own words (`b`, `i`,
/// `u`, `s`, `sup`, `sub`, `center`, `right`, `justify`, `big1`…`big3`,
/// `mono`), by class name. Only rules on one class (`.x`, `p.x`) are
/// read: a book that marks its headings and emphasis by class alone
/// keeps them, and no rule of the book's reaches the page.
pub fn look(css: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let mut rest = css;
    let mut plain = String::new();
    while let Some(at) = rest.find("/*") {
        plain.push_str(&rest[..at]);
        rest = rest[at + 2..].split_once("*/").map_or("", |(_, after)| after);
    }
    plain.push_str(rest);
    for rule in plain.split('}').take(20_000) {
        let Some((selectors, decls)) = rule.rsplit_once('{') else { continue };
        let mut words: Vec<&str> = Vec::new();
        for decl in decls.split(';') {
            let Some((name, value)) = decl.split_once(':') else { continue };
            let value = value.trim().to_ascii_lowercase();
            let size = |v: &str| -> Option<f64> {
                let digits = v.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(v.len());
                let n: f64 = v[..digits].parse().ok()?;
                match &v[digits..] {
                    "em" | "rem" => Some(n),
                    "%" => Some(n / 100.0),
                    "pt" => Some(n / 12.0),
                    "px" => Some(n / 16.0),
                    _ => None,
                }
            };
            match name.trim().to_ascii_lowercase().as_str() {
                "font-weight" if value.starts_with("bold") || value.parse::<u32>().is_ok_and(|n| n >= 600) => {
                    words.push("b")
                }
                "font-style" if value.starts_with("italic") || value.starts_with("oblique") => words.push("i"),
                "text-decoration" | "text-decoration-line" => {
                    words.extend(value.contains("underline").then_some("u"));
                    words.extend(value.contains("line-through").then_some("s"));
                }
                "text-align" => words.extend(["center", "right", "justify"].into_iter().find(|w| value == *w)),
                "vertical-align" => {
                    words.extend([("super", "sup"), ("sub", "sub")].iter().find(|(v, _)| value == *v).map(|(_, w)| *w))
                }
                // Raised or lowered by hand, as some writers do it.
                "top" => {
                    words.extend(size(&value).filter(|n| n.abs() > 0.01).map(|n| if n < 0.0 { "sup" } else { "sub" }))
                }
                "font-family" if value.contains("mono") || value.contains("courier") => words.push("mono"),
                "font-size" => words.extend(size(&value).and_then(|n| match n {
                    n if n >= 1.7 => Some("big1"),
                    n if n >= 1.35 => Some("big2"),
                    n if n >= 1.15 => Some("big3"),
                    _ => None,
                })),
                _ => {}
            }
        }
        if words.is_empty() {
            continue;
        }
        // Inside `@media … {` the rule's own selectors follow that brace.
        for selector in selectors.rsplit('{').next().unwrap_or_default().split(',') {
            let Some((tag, class)) = selector.trim().split_once('.') else { continue };
            let name = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            if (tag.is_empty() || name(tag)) && name(class) && out.len() < 20_000 {
                out.entry(class.to_string()).or_insert_with(|| words.join(" "));
            }
        }
    }
    out
}

/// No reference resolves: pictures are left out, links go nowhere.
pub struct Inert;
impl Resolve for Inert {}

/// Elements a cleaned page keeps (their attributes are chosen one by one).
const KEPT: &[&str] = &[
    "p",
    "div",
    "span",
    "br",
    "hr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "blockquote",
    "pre",
    "code",
    "em",
    "strong",
    "b",
    "i",
    "u",
    "s",
    "strike",
    "del",
    "ins",
    "sub",
    "sup",
    "small",
    "big",
    "mark",
    "abbr",
    "cite",
    "q",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "td",
    "th",
    "caption",
    "a",
    "img",
    "figure",
    "figcaption",
    "section",
    "article",
    "aside",
    "center",
    "tt",
    "kbd",
    "samp",
    "var",
    "address",
    "dfn",
    "ruby",
    "rt",
    "rp",
    "wbr",
];
/// Elements dropped with all they hold.
const DROPPED: &[&str] = &[
    "script", "style", "head", "title", "iframe", "object", "embed", "applet", "noscript", "template", "form",
    "select", "textarea", "button", "audio", "video", "canvas", "map", "frameset", "math", "link", "meta", "base",
];
const VOID: &[&str] = &["br", "hr", "img", "wbr"];

/// Foreign HTML (a book's chapter, a saved page) as HTML that is safe in
/// this crate's page: only known elements, no script, no style, no event,
/// no remote reference; every tag closed in order. Pictures and links go
/// through `resolve`. Writing stops at the text cap.
pub fn clean_html(src: &str, resolve: &mut dyn Resolve, out: &mut Rich) {
    let mut open: Vec<&'static str> = Vec::new();
    let mut skip: Option<String> = None;
    for ev in events(src) {
        if !out.room() {
            break;
        }
        match ev {
            Ev::Text(t) if skip.is_none() => {
                // The text as written, entities and all; a bare `&` or `<`
                // is text.
                let mut rest = t.as_str();
                while let Some(at) = rest.find(['<', '>', '&', '"']) {
                    out.push(&rest[..at]);
                    let c = rest.as_bytes()[at];
                    // `&copy;` is HTML's own entity, left for the window to read.
                    let tail = &rest[at + 1..];
                    let entity = tail
                        .find(';')
                        .is_some_and(|n| (1..=10).contains(&n) && tail[..n].bytes().all(|b| b.is_ascii_alphanumeric()));
                    out.push(match c {
                        b'<' => "&lt;",
                        b'>' => "&gt;",
                        b'"' => "&quot;",
                        _ if entity => "&",
                        _ => "&amp;",
                    });
                    rest = &rest[at + 1..];
                }
                out.push(rest);
            }
            Ev::Text(_) => {}
            Ev::Open(t) => {
                let name = t.name.to_ascii_lowercase();
                let name = local(&name);
                if skip.is_some() {
                    continue;
                }
                if DROPPED.contains(&name) {
                    if !t.empty && !matches!(name, "link" | "meta" | "base") {
                        skip = Some(name.to_string());
                    }
                    continue;
                }
                // An SVG's `<image>` is a picture like any other (a book's
                // cover page is often one).
                let name = if name == "image" { "img" } else { name };
                let Some(kept) = KEPT.iter().find(|k| **k == name).copied() else { continue };
                let mut tag = format!("<{kept}");
                let mut drop = false;
                for (attr, raw) in t.attrs() {
                    let attr = attr.to_ascii_lowercase();
                    let value = unescape(raw);
                    match (kept, local(&attr)) {
                        ("img", "src" | "href") => match resolve.img(value.trim()) {
                            Some(url) => {
                                out.pictures += url.len();
                                tag.push_str(&format!(" src=\"{}\"", esc(&url)));
                            }
                            None => drop = true,
                        },
                        ("a", "href") => match resolve.href(value.trim()) {
                            Some(to) => tag.push_str(&format!(" href=\"{}\"", esc(&to))),
                            None => tag.push_str(&format!(" title=\"{}\"", esc(&value))),
                        },
                        (_, "id") | ("a", "name") => {
                            if let Some(id) = resolve.id(value.trim()) {
                                tag.push_str(&format!(" id=\"{}\"", esc(&id)));
                            }
                        }
                        (_, "alt" | "title" | "colspan" | "rowspan" | "start" | "value" | "dir" | "lang")
                        | ("ol", "type") => tag.push_str(&format!(" {}=\"{}\"", local(&attr), esc(&value))),
                        ("td" | "th" | "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6", "align") => {
                            if let Some(class) =
                                ["center", "right", "justify"].iter().find(|c| value.eq_ignore_ascii_case(c))
                            {
                                tag.push_str(&format!(" class=\"{class}\""));
                            }
                        }
                        (_, "class") => {
                            if let Some(class) = resolve.class(&value).filter(|_| !tag.contains(" class=")) {
                                tag.push_str(&format!(" class=\"{}\"", esc(&class)));
                            }
                        }
                        _ => {}
                    }
                }
                if drop || (kept == "img" && !tag.contains(" src=")) {
                    if kept == "img" {
                        out.pics.cut += usize::from(!drop);
                        out.push("<span class=\"nopic\">[picture not shown]</span>");
                    }
                    continue;
                }
                tag.push('>');
                out.push(&tag);
                if !VOID.contains(&kept) && !t.empty {
                    open.push(kept);
                } else if !VOID.contains(&kept) {
                    out.push(&format!("</{kept}>"));
                }
            }
            Ev::Close(n) => {
                let name = n.to_ascii_lowercase();
                let name = local(&name);
                if let Some(s) = &skip {
                    if s == name {
                        skip = None;
                    }
                    continue;
                }
                // Close down to the nearest open element of that name; a
                // close that opens nothing is dropped.
                if let Some(at) = open.iter().rposition(|o| *o == name) {
                    for o in open.drain(at..).rev() {
                        out.push(&format!("</{o}>"));
                    }
                }
            }
        }
    }
    for o in open.into_iter().rev() {
        out.push(&format!("</{o}>"));
    }
}

// ---- a ZIP of parts ----

/// A ZIP package (OOXML, OpenDocument, EPUB…): its members by name.
pub struct Pack<'a> {
    bytes: &'a [u8],
    /// The members' names, in directory order (the first up to the member cap).
    pub names: Vec<String>,
    /// How many members the ZIP holds.
    pub members: usize,
}

impl<'a> Pack<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let dir = crate::zip::zip_members(bytes)?;
        Ok(Self { bytes, members: dir.count, names: dir.members.into_iter().map(|m| m.name).collect() })
    }

    pub fn has(&self, name: &str) -> bool {
        self.names.iter().any(|n| n == name)
    }

    /// The member named `name` (a leading `/` is not part of a name), or
    /// the one that differs only by case.
    pub fn name_of(&self, name: &str) -> Option<&str> {
        let name = name.trim_start_matches('/');
        self.names
            .iter()
            .find(|n| *n == name)
            .or_else(|| self.names.iter().find(|n| n.eq_ignore_ascii_case(name)))
            .map(String::as_str)
    }

    /// A member's bytes (inflated within the expansion cap).
    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        crate::zip::zip_read(self.bytes, self.name_of(name)?).ok()
    }

    /// A member as text (UTF-8, UTF-16 by its mark, else 8-bit).
    pub fn text(&self, name: &str) -> Option<String> {
        self.read(name).map(|raw| util::decode(&raw).0)
    }
}

/// The member a reference names: `href` (as written in the part at
/// `base`, `%20` and all) against `base`'s folder; its `#fragment` and
/// `?query` are not part of the name. `../` steps up, never out.
pub fn resolve_path(base: &str, href: &str) -> String {
    let href = href.split(['#', '?']).next().unwrap_or("");
    let mut parts: Vec<String> = if href.starts_with('/') {
        Vec::new()
    } else {
        base.rsplit_once('/').map(|(dir, _)| dir.split('/').map(str::to_string).collect()).unwrap_or_default()
    };
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => _ = parts.pop(),
            p => parts.push(percent_decode(p)),
        }
    }
    parts.join("/")
}

/// `%41` read as `A`; a `%` that starts no escape stands.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---- sheets ----

/// The widest a sheet's row is taken: a cell far out in column `XFD`
/// must not make every row that wide.
pub const SHEET_WIDTH: usize = 256;

/// The most cells one workbook carries to the window, over all its sheets.
pub const CELL_CAP: usize = 400_000;

/// A column's spreadsheet name: 0 is `A`, 27 is `AB`.
pub fn column_name(mut i: usize) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    name.reverse();
    String::from_utf8(name).unwrap_or_default()
}

/// A cell reference's place: `B3` is row 2, column 1 (`$` signs skipped).
pub fn cell_at(reference: &str) -> Option<(usize, usize)> {
    let r = reference.trim().replace('$', "");
    let letters = r.bytes().take_while(u8::is_ascii_alphabetic).count();
    let col = r.as_bytes()[..letters]
        .iter()
        .fold(0usize, |n, c| n.saturating_mul(26).saturating_add((c.to_ascii_uppercase() - b'A') as usize + 1))
        .checked_sub(1)?;
    let row: usize = r[letters..].parse().ok()?;
    Some((row.checked_sub(1)?, col))
}

/// A cell's name: row 2, column 1 is `B3`.
pub fn cell_name(row: usize, col: usize) -> String {
    format!("{}{}", column_name(col), row + 1)
}

/// One sheet being read: cells placed where the sheet has them, kept
/// within the row and width caps while the sheet's true extent is counted.
#[derive(Debug, Default)]
pub struct Grid {
    pub name: String,
    pub hidden: bool,
    rows: Vec<Vec<String>>,
    /// The last row and column holding anything, past the caps too.
    extent: (usize, usize),
    filled: bool,
    merges: Vec<[u32; 4]>,
    formulas: Vec<Formula>,
    formula_count: usize,
}

/// The most formulas one sheet carries (the rest are counted).
const FORMULA_CAP: usize = 5_000;

impl Grid {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), ..Self::default() }
    }

    /// The cell at `row`, `col` (0-based) holds `value`. An empty value is
    /// no cell.
    pub fn set(&mut self, row: usize, col: usize, value: String) {
        if value.is_empty() {
            return;
        }
        self.extent = if self.filled { (self.extent.0.max(row), self.extent.1.max(col)) } else { (row, col) };
        self.filled = true;
        if row >= ROW_CAP || col >= SHEET_WIDTH {
            return;
        }
        if self.rows.len() <= row {
            self.rows.resize(row + 1, Vec::new());
        }
        let cells = &mut self.rows[row];
        if cells.len() <= col {
            cells.resize(col + 1, String::new());
        }
        cells[col] = value;
    }

    /// The sheet reaches `row`, `col`, whether or not a cell is kept there
    /// (a reader that stops at the row cap still says how far it goes).
    pub fn reach(&mut self, row: usize, col: usize) {
        self.extent = if self.filled { (self.extent.0.max(row), self.extent.1.max(col)) } else { (row, col) };
        self.filled = true;
    }

    /// Row `row` stands for `times` rows: its cells again in the ones
    /// after it, within the row cap.
    pub fn repeat_row(&mut self, row: usize, times: usize) {
        let Some(cells) = self.rows.get(row).cloned() else { return };
        let last = row.saturating_add(times.saturating_sub(1));
        self.reach(last, cells.len().saturating_sub(1));
        for r in row + 1..=last.min(ROW_CAP - 1) {
            if self.rows.len() <= r {
                self.rows.resize(r + 1, Vec::new());
            }
            self.rows[r] = cells.clone();
        }
    }

    /// The cell at `row`, `col` is computed by `formula` (written with
    /// its `=`).
    pub fn formula(&mut self, row: usize, col: usize, formula: impl Into<String>) {
        self.formula_count += 1;
        if self.formulas.len() < FORMULA_CAP && row < ROW_CAP && col < SHEET_WIDTH {
            self.formulas.push(Formula { row: row as u32, col: col as u32, text: formula.into() });
        }
    }

    /// The cells from `row`, `col` over `rows` × `cols` are one merged cell.
    pub fn merge(&mut self, row: usize, col: usize, rows: usize, cols: usize) {
        if (rows > 1 || cols > 1) && row < ROW_CAP && col < SHEET_WIDTH && self.merges.len() < 10_000 {
            self.merges.push([row as u32, col as u32, rows.min(ROW_CAP) as u32, cols.min(SHEET_WIDTH) as u32]);
        }
    }

    /// How many cells are kept.
    fn cells(&self) -> usize {
        self.rows.iter().map(Vec::len).sum()
    }

    /// The sheet as the window shows it, taking at most `budget` cells
    /// (what it took is subtracted).
    pub fn sheet(mut self, budget: &mut usize) -> Sheet {
        let total = if self.filled { self.extent.0 + 1 } else { 0 };
        let width_all = if self.filled { self.extent.1 + 1 } else { 0 };
        let mut notes: Vec<String> = Vec::new();
        // Past the cell budget the sheet is cut at a row.
        let mut kept = 0usize;
        let mut rows_kept = 0usize;
        for row in &self.rows {
            if kept + row.len() > *budget {
                break;
            }
            kept += row.len();
            rows_kept += 1;
        }
        debug_assert!(kept <= self.cells());
        self.rows.truncate(rows_kept);
        *budget -= kept;
        let width = self.rows.iter().map(Vec::len).max().unwrap_or(0);
        for row in &mut self.rows {
            row.resize(width, String::new());
        }
        if total > self.rows.len() {
            notes.push(format!("the first {} of {total} rows are shown", self.rows.len()));
        }
        if width_all > width.max(1) && width >= SHEET_WIDTH {
            notes.push(format!("the first {width} of {width_all} columns are shown"));
        }
        if self.formula_count > 0 {
            notes.push(format!(
                "{}: a marked cell says its own",
                util::counted(self.formula_count, "formula", "formulas")
            ));
        }
        let (h, w) = (self.rows.len() as u32, width as u32);
        Sheet {
            name: self.name,
            columns: (0..width).map(column_name).collect(),
            total,
            hidden: self.hidden,
            merges: self.merges.into_iter().filter(|m| m[0] < h && m[1] < w).collect(),
            formulas: self.formulas.into_iter().filter(|f| f.row < h && f.col < w).collect(),
            note: notes.join(" · "),
            rows: self.rows,
        }
    }
}

/// `doc` showing a workbook's `grids`, every sheet a tab: its summary,
/// its sheets' names, what was hidden or cut.
pub fn workbook(doc: Doc, label: &str, grids: Vec<Grid>) -> Doc {
    let mut budget = CELL_CAP;
    let sheets: Vec<Sheet> = grids.into_iter().map(|g| g.sheet(&mut budget)).collect();
    let hidden: Vec<&str> = sheets.iter().filter(|s| s.hidden).map(|s| s.name.as_str()).collect();
    let cut = sheets.iter().filter(|s| s.total > s.rows.len()).count();
    let mut doc = doc;
    let summary = match sheets.as_slice() {
        [] => label.to_string(),
        [one] => format!(
            "{label} · {} × {}",
            util::counted(one.total, "row", "rows"),
            util::counted(one.columns.len(), "column", "columns")
        ),
        many => format!(
            "{label} · {} sheets · {}",
            many.len(),
            util::counted(many.iter().map(|s| s.total).sum(), "row", "rows")
        ),
    };
    if !sheets.is_empty() {
        doc = doc.meta("sheets", sheets.iter().take(40).map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "));
    }
    let formulas: usize = sheets.iter().map(|s| s.formulas.len()).sum();
    if formulas > 0 {
        doc = doc.meta("formulas", formulas.to_string());
    }
    if !hidden.is_empty() {
        doc = doc.note(format!(
            "{} hidden in the workbook, shown here: {}",
            util::counted(hidden.len(), "sheet is", "sheets are"),
            hidden.join(", ")
        ));
    }
    if cut > 0 {
        doc = doc.note(format!(
            "{} cut: a workbook shows at most {ROW_CAP} rows a sheet and {CELL_CAP} cells in all",
            util::counted(cut, "sheet is", "sheets are")
        ));
    }
    if sheets.is_empty() {
        return doc.summary(summary).body(Body::unsupported(format!("{label}: no sheet with cells was found inside")));
    }
    doc.summary(summary).body(Body::Sheets { sheets })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The walk reads tags, attributes in either quote, text with its
    /// entities, CDATA as it stands — and steps over comments and a
    /// DOCTYPE with a subset.
    /// A style sheet's one-class rules become this page's look words;
    /// anything else in it says nothing.
    #[test]
    fn a_style_sheets_classes_become_look_words() {
        let css = "/* a { } */ .h{font-size:24pt;font-weight:bold} p.c , .d{text-align:center;color:red}\n.up{top:-0.33em;font-size:.8em}\
            .x .y{font-weight:bold} @media print{.z{font-style:italic}} .n{margin:0} .t{text-decoration: underline line-through}";
        let look = look(css);
        let word = |c: &str| look.get(c).map(String::as_str);
        assert_eq!(
            (word("h"), word("c"), word("d"), word("up")),
            (Some("big1 b"), Some("center"), Some("center"), Some("sup"))
        );
        assert_eq!((word("y"), word("n"), word("t"), word("z")), (None, None, Some("u s"), Some("i")));
    }

    #[test]
    fn an_xml_walk_reads_tags_text_and_attributes() {
        let xml = "<?xml version='1.0'?><!DOCTYPE a [<!ENTITY x 'y'>]><!-- c --><a x=\"1 &amp; 2\" y='>' z=bare>\
                   t &lt;&#65;&#x42;<b/><![CDATA[<raw>]]></a>";
        let ev: Vec<String> = events(xml)
            .map(|e| match e {
                Ev::Open(t) => format!(
                    "+{}{}[{}]",
                    t.name,
                    if t.empty { "/" } else { "" },
                    t.attrs().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(",")
                ),
                Ev::Close(n) => format!("-{n}"),
                Ev::Text(t) => t,
            })
            .collect();
        assert_eq!(ev, ["+a[x=1 &amp; 2,y=>,z=bare]", "t <AB", "+b/[]", "<raw>", "-a"]);
        let Some(Ev::Open(t)) = events(xml).next() else { panic!() };
        assert_eq!(t.attr("x").as_deref(), Some("1 & 2"));
        assert_eq!(t.attr("nope"), None);
        // Cut input ends the walk, never panics.
        assert_eq!(events("<a b=\"").count(), 0);
        assert_eq!(events("text <").count(), 1);
        assert_eq!(unescape("a &amp b &#xZZ; &#1114112; &"), "a &amp b &#xZZ; &#1114112; &");
        assert_eq!(unescape("&ééééééééé; &lt;"), "&ééééééééé; <", "an entity is looked for by bytes, cut nowhere");
    }

    #[test]
    fn an_element_is_read_as_its_text_or_its_raw_children() {
        let xml = "<a><t>one <i>two</i></t><r><x a='1'/><r>in</r></r>after</a>";
        let mut ev = events(xml);
        ev.next();
        ev.next();
        assert_eq!(ev.text_until_close("t"), "one two");
        ev.next();
        assert_eq!(ev.raw_until_close("r"), "<x a='1'/><r>in</r>");
        assert!(matches!(ev.next(), Some(Ev::Text(t)) if t == "after"));
    }

    /// Foreign HTML comes out with nothing that runs or fetches: scripts
    /// and styles go with their content, events and remote references
    /// go, tags close in order, and a picture is what the resolver gave.
    #[test]
    fn foreign_html_is_made_safe() {
        struct R;
        impl Resolve for R {
            fn img(&mut self, src: &str) -> Option<String> {
                (src == "a.png").then(|| "data:image/png;base64,AA==".to_string())
            }
            fn href(&mut self, href: &str) -> Option<String> {
                href.strip_prefix('#').map(|f| format!("#x-{f}"))
            }
            fn id(&mut self, id: &str) -> Option<String> {
                Some(format!("x-{id}"))
            }
        }
        let src = "<html><head><title>T</title><style>p{}</style></head><body onload=\"x()\">\
            <script>alert(1)</script><p id=\"p1\" style=\"position:fixed\" onclick=\"x()\">Hi <b>bold<i>both</b> &amp; &copy; a\
            <img src=\"a.png\" onerror=\"x()\"><img src=\"http://evil/x.png\"><a href=\"http://evil/\">out</a>\
            <a href=\"#p1\">in</a><iframe src=\"http://evil\"></iframe><svg><image xlink:href=\"a.png\"/></svg>\
            <unknown>kept text</unknown></td>";
        let mut out = Rich::default();
        clean_html(src, &mut R, &mut out);
        let html = out.html;
        for bad in ["script", "alert", "onclick", "onerror", "onload", "style", "http://evil/x.png", "iframe", "<title"]
        {
            assert!(!html.contains(bad), "{bad} in {html}");
        }
        assert!(html.starts_with("<p id=\"x-p1\">Hi <b>bold<i>both</i></b> &amp; &copy; a"), "{html}");
        assert_eq!(html.matches("<img src=\"data:image/png;base64,AA==\">").count(), 2, "{html}");
        assert!(html.contains("<a title=\"http://evil/\">out</a>"), "a remote link goes nowhere: {html}");
        assert!(html.contains("<a href=\"#x-p1\">in</a>"), "{html}");
        assert!(html.contains("kept text") && html.ends_with("</p>"), "every tag is closed: {html}");
        assert_eq!(html_text("<p>a&mdash;b</p><script>x</script><p>c <img src=\"data:x\"> d</p>"), "\na—b\nc  d");
    }

    #[test]
    fn pictures_are_told_by_their_bytes_and_kept_within_the_budget() {
        assert_eq!(image_mime(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(image_mime(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
        assert_eq!(image_mime(b"<?xml version=\"1.0\"?><svg xmlns=\"x\"/>"), Some("image/svg+xml"));
        assert_eq!(image_mime(b"II*\0...."), None);
        let mut pics = Pics::default();
        assert!(pics.img(b"\x89PNG\r\n\x1a\n", "a \"b\"").starts_with("<img src=\"data:image/png;base64,"));
        assert!(pics.img(b"II*\0....", "").contains("TIFF"));
        let big = [&b"\xff\xd8\xff"[..], &vec![0u8; PICTURE_BUDGET][..]].concat();
        assert!(pics.img(&big, "").contains("not shown"));
        assert_eq!((pics.shown, pics.cut), (1, 2));
        assert!(pics.note().unwrap().starts_with("2 pictures are not shown"));
    }

    #[test]
    fn a_page_refuses_script_and_remote_content() {
        let html = page("a<b", "", "<p>x</p>");
        assert!(html.contains("default-src 'none'") && html.contains("<title>a&lt;b</title>"));
        assert!(!PAGE_CSS.contains("url(") && !PAGE_CSS.contains("@import"));
    }

    #[test]
    fn a_grid_keeps_cells_in_place_and_counts_past_its_caps() {
        assert_eq!([0, 25, 26, 27, 701, 702].map(column_name), ["A", "Z", "AA", "AB", "ZZ", "AAA"]);
        assert_eq!(
            (cell_at("A1"), cell_at("$AB$12"), cell_at("7"), cell_at("A0")),
            (Some((0, 0)), Some((11, 27)), None, None)
        );
        assert_eq!(cell_name(2, 1), "B3");
        let mut g = Grid::new("One");
        g.set(0, 0, "a".into());
        g.set(2, 3, "d".into());
        g.set(1, 1, String::new());
        g.set(ROW_CAP + 5, 0, "far".into());
        g.set(0, SHEET_WIDTH + 9, "wide".into());
        g.formula(2, 3, "=A1");
        g.merge(0, 0, 1, 2);
        g.merge(ROW_CAP, 0, 2, 2);
        let mut budget = CELL_CAP;
        let s = g.sheet(&mut budget);
        assert_eq!(s.columns, ["A", "B", "C", "D"]);
        assert_eq!(s.rows, [vec!["a", "", "", ""], vec!["", "", "", ""], vec!["", "", "", "d"]]);
        assert_eq!((s.total, s.merges.as_slice(), s.formulas.len()), (ROW_CAP + 6, &[[0, 0, 1, 2]][..], 1));
        assert!(s.note.contains("the first 3 of"), "{}", s.note);
        assert_eq!(budget, CELL_CAP - 5);
        // A budget already spent keeps no row.
        let mut g = Grid::new("Two");
        g.set(0, 0, "x".into());
        assert!(g.sheet(&mut 0).rows.is_empty());
        assert_eq!(natural("p10.png").cmp(&natural("p2.png")), std::cmp::Ordering::Greater);
        assert_eq!(resolve_path("OEBPS/text/ch1.xhtml", "../img/a%20b.png#x"), "OEBPS/img/a b.png");
        assert_eq!(resolve_path("a.opf", "../../x/./y?z"), "x/y");
        assert_eq!(resolve_path("d/a", "/abs/b"), "abs/b");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(cp1252(b"\x93a\x94 \xe9"), "“a” é");
        assert_eq!(utf16le(b"a\0b\0c"), "ab");
    }
}
