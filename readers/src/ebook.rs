//! Books: EPUB and its kin (HTMLZ, TXTZ), FictionBook, TCR. A book is
//! one page: its cover, its title, its contents, then every chapter in
//! reading order, with the book's own links landing inside the page.

use crate::office_kit::{
    Ev, Events, Pack, Resolve, Rich, clean_html, cp1252, esc, events, html_text, local, percent_decode, resolve_path,
    unbase64,
};
use crate::schema::{Body, Doc, TEXT_CAP};
use crate::sig::Hit;
use crate::util;
use std::collections::{HashMap, HashSet};

/// The most manifest items, spine items and contents entries one book is
/// read for.
const ITEM_CAP: usize = 20_000;

/// Read one of this module's formats (`id`) from the file's `bytes`.
pub fn read(doc: Doc, id: &str, bytes: &[u8]) -> Result<Doc, String> {
    match id {
        "fb2" => fb2(doc, &xml_text(bytes)),
        "fbz" => {
            let pack = Pack::open(bytes)?;
            let name = pack
                .names
                .iter()
                .find(|n| n.to_ascii_lowercase().ends_with(".fb2"))
                .ok_or("not a zipped FictionBook: no .fb2 member inside")?;
            let raw = crate::zip::zip_read(bytes, name)?;
            fb2(doc.meta("member", name.as_str()), &xml_text(&raw))
        }
        "htmlz" => htmlz(doc, bytes),
        "txtz" => txtz(doc, bytes),
        "tcr" => tcr(doc, bytes),
        _ => epub(doc, bytes),
    }
}

/// By signature, when no core signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    head.starts_with(b"!!8-Bit!!").then_some(("tcr", "TCR header"))
}

/// A closer look at what the core named `id`: an XML whose root is
/// `FictionBook`.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    let lead = &head[..head.len().min(4096)];
    (id == "xml" && lead.windows(12).any(|w| w == b"<FictionBook")).then_some(("fb2", "FictionBook root"))
}

/// A ZIP the core could not name, by its members: a `.fb2` inside, or a
/// book's `index` beside its `metadata.opf`.
pub fn zip(names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    let has = |name: &str| names.contains(&name);
    if has("metadata.opf") && has("index.html") {
        Some(("htmlz", "index.html beside metadata.opf"))
    } else if has("metadata.opf") && has("index.txt") {
        Some(("txtz", "index.txt beside metadata.opf"))
    } else if names.iter().any(|n| n.to_ascii_lowercase().ends_with(".fb2")) {
        Some(("fbz", "a .fb2 member"))
    } else {
        None
    }
}

/// A text file with no core lead: a FictionBook written without an XML
/// declaration.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    text.starts_with("<FictionBook").then_some((("fb2", "FictionBook root"), false))
}

// ---- text ----

/// White space runs as one space, ends trimmed.
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first `max` chars of `s`, with a mark when it was longer.
fn first_chars(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", s[..at].trim_end()),
        None => s.to_string(),
    }
}

/// Windows-1251 bytes as text (Cyrillic books declare it).
fn cp1251(raw: &[u8]) -> String {
    const HIGH: [char; 64] = [
        'Ђ', 'Ѓ', '‚', 'ѓ', '„', '…', '†', '‡', '€', '‰', 'Љ', '‹', 'Њ', 'Ќ', 'Ћ', 'Џ', 'ђ', '‘', '’', '“', '”', '•',
        '–', '—', '\u{98}', '™', 'љ', '›', 'њ', 'ќ', 'ћ', 'џ', '\u{a0}', 'Ў', 'ў', 'Ј', '¤', 'Ґ', '¦', '§', 'Ё', '©',
        'Є', '«', '¬', '\u{ad}', '®', 'Ї', '°', '±', 'І', 'і', 'ґ', 'µ', '¶', '·', 'ё', '№', 'є', '»', 'ј', 'Ѕ', 'ѕ',
        'ї',
    ];
    raw.iter()
        .map(|b| match *b {
            0x80..=0xBF => HIGH[(*b - 0x80) as usize],
            0xC0..=0xFF => char::from_u32(0x410 + u32::from(*b - 0xC0)).unwrap_or('\u{fffd}'),
            b => b as char,
        })
        .collect()
}

/// An XML file's text, by the encoding its declaration names (UTF-8,
/// UTF-16 by its mark, Windows-1251, Windows-1252 / Latin-1).
fn xml_text(bytes: &[u8]) -> String {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_ascii_lowercase();
    let declared = head
        .split_once("?>")
        .and_then(|(decl, _)| decl.split_once("encoding="))
        .map(|(_, rest)| rest.trim_start_matches(['"', '\'']).split(['"', '\'', ' ']).next().unwrap_or(""));
    match declared {
        Some("windows-1251" | "cp1251") => cp1251(bytes),
        Some("windows-1252" | "cp1252" | "iso-8859-1" | "latin1") => cp1252(bytes),
        _ => util::decode(bytes).0,
    }
}

// ---- the package document (OPF) ----

/// One manifest item: a member of the book.
struct Item {
    id: String,
    /// The member's name in the ZIP.
    path: String,
    media: String,
    properties: String,
}

/// A book's package document: its facts, its members, its reading order.
#[derive(Default)]
struct Opf {
    version: String,
    title: String,
    authors: Vec<String>,
    language: String,
    publisher: String,
    date: String,
    identifier: String,
    description: String,
    subjects: Vec<String>,
    items: Vec<Item>,
    /// The spine: manifest ids in reading order.
    spine: Vec<String>,
    /// The manifest id of the NCX the spine names.
    ncx: String,
    /// The manifest id of the cover picture (EPUB 2's `meta`).
    cover: String,
    /// The member the guide calls the cover.
    guide_cover: String,
}

/// The package document `xml`, the member `at`: references are read
/// against its folder.
fn parse_opf(xml: &str, at: &str) -> Opf {
    let mut o = Opf::default();
    let mut ev = events(xml);
    let field = |ev: &mut Events, name: &str| squash(&ev.text_until_close(name));
    while let Some(e) = ev.next() {
        let Ev::Open(t) = e else { continue };
        let attr = |name: &str| t.attr(name).unwrap_or_default();
        match t.local() {
            "package" => o.version = attr("version"),
            "title" if !t.empty && o.title.is_empty() => o.title = field(&mut ev, t.name),
            "creator" if !t.empty && o.authors.len() < 40 => o.authors.push(field(&mut ev, t.name)),
            "subject" if !t.empty && o.subjects.len() < 40 => o.subjects.push(field(&mut ev, t.name)),
            "language" if !t.empty && o.language.is_empty() => o.language = field(&mut ev, t.name),
            "publisher" if !t.empty && o.publisher.is_empty() => o.publisher = field(&mut ev, t.name),
            "date" if !t.empty && o.date.is_empty() => o.date = field(&mut ev, t.name),
            "identifier" if !t.empty && o.identifier.is_empty() => o.identifier = field(&mut ev, t.name),
            // A description is often HTML, escaped: its text alone is kept.
            "description" if !t.empty && o.description.is_empty() => {
                o.description = squash(&html_text(&ev.text_until_close(t.name)));
            }
            "meta" if attr("name") == "cover" => o.cover = attr("content"),
            "item" if o.items.len() < ITEM_CAP => o.items.push(Item {
                id: attr("id"),
                path: resolve_path(at, &attr("href")),
                media: attr("media-type"),
                properties: attr("properties"),
            }),
            "spine" => o.ncx = attr("toc"),
            "itemref" if o.spine.len() < ITEM_CAP => o.spine.push(attr("idref")),
            "reference" if attr("type").eq_ignore_ascii_case("cover") => {
                o.guide_cover = resolve_path(at, &attr("href"));
            }
            _ => {}
        }
    }
    o.authors.retain(|a| !a.is_empty());
    o.subjects.retain(|s| !s.is_empty());
    o
}

impl Opf {
    fn item(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    /// The item marked with `property` (EPUB 3: `nav`, `cover-image`).
    fn marked(&self, property: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.properties.split_whitespace().any(|p| p == property))
    }

    /// The book's facts, under plain names.
    fn meta(&self, mut doc: Doc) -> Doc {
        for (k, v) in [
            ("title", self.title.clone()),
            ("author", self.authors.join(", ")),
            ("language", self.language.clone()),
            ("publisher", self.publisher.clone()),
            ("date", self.date.clone()),
            ("identifier", self.identifier.clone()),
            ("subject", self.subjects.join(", ")),
            ("description", first_chars(&self.description, 300)),
        ] {
            if !v.is_empty() {
                doc = doc.meta(k, v);
            }
        }
        doc
    }
}

/// The package document's member, as `META-INF/container.xml` names it.
fn rootfile(container: &str) -> Option<String> {
    events(container).find_map(|e| match e {
        Ev::Open(t) if t.local() == "rootfile" => t.attr("full-path").map(|p| resolve_path("", &p)),
        _ => None,
    })
}

/// The members `META-INF/encryption.xml` says are encrypted — but for
/// fonts, whose obfuscation hides no text.
fn locked(encryption: &str) -> HashSet<String> {
    const FONTS: [&str; 2] = ["http://www.idpf.org/2008/embedding", "http://ns.adobe.com/pdf/enc#RC"];
    let mut out = HashSet::new();
    let mut font = false;
    for e in events(encryption) {
        let Ev::Open(t) = e else { continue };
        match t.local() {
            "EncryptionMethod" => font = t.attr("Algorithm").is_some_and(|a| FONTS.contains(&a.as_str())),
            "CipherReference" if !font && out.len() < ITEM_CAP => {
                out.insert(resolve_path("", &t.attr("URI").unwrap_or_default()));
            }
            "EncryptedData" => font = false,
            _ => {}
        }
    }
    out
}

// ---- the contents ----

/// One line of a book's contents: how deep, its words, where it leads.
type TocLine = (usize, String, String);

/// An EPUB 3 navigation document's contents: the lists of its `toc` nav.
fn nav_toc(xml: &str) -> Vec<TocLine> {
    let mut out: Vec<TocLine> = Vec::new();
    let (mut inside, mut depth) = (false, 0usize);
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        match e {
            Ev::Open(t) => match local(t.name) {
                "nav" => inside = t.attr_local("type").is_none_or(|v| v.split_whitespace().any(|w| w == "toc")),
                "ol" | "ul" if inside && !t.empty => depth += 1,
                "a" | "span" if inside && depth > 0 && !t.empty && out.len() < ITEM_CAP => {
                    let title = squash(&ev.text_until_close(t.name));
                    out.push((depth - 1, title, t.attr("href").unwrap_or_default()));
                }
                _ => {}
            },
            Ev::Close(n) => match local(n) {
                "nav" if inside && !out.is_empty() => break,
                "nav" => inside = false,
                "ol" | "ul" if inside => depth = depth.saturating_sub(1),
                _ => {}
            },
            Ev::Text(_) => {}
        }
    }
    out
}

/// An NCX's contents: its nested `navPoint`s.
fn ncx_toc(xml: &str) -> Vec<TocLine> {
    let mut out: Vec<TocLine> = Vec::new();
    // The entries of the points still open, outermost first.
    let mut open: Vec<usize> = Vec::new();
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        match e {
            Ev::Open(t) => match (t.local(), open.last().copied()) {
                ("navPoint", _) if !t.empty && out.len() < ITEM_CAP => {
                    open.push(out.len());
                    out.push((open.len() - 1, String::new(), String::new()));
                }
                ("text", Some(at)) if !t.empty && out[at].1.is_empty() => {
                    out[at].1 = squash(&ev.text_until_close(t.name));
                }
                ("content", Some(at)) if out[at].2.is_empty() => out[at].2 = t.attr("src").unwrap_or_default(),
                _ => {}
            },
            Ev::Close(n) if local(n) == "navPoint" => _ = open.pop(),
            _ => {}
        }
    }
    out
}

/// A contents as nested lists: `(depth, words, the page's anchor it
/// leads to)`. A line that leads nowhere in this page is words alone.
fn toc_html(lines: &[(usize, String, Option<String>)]) -> String {
    let mut html = String::from("<div class=\"toc\"><b class=\"label\">Contents</b>");
    let mut open = 0usize;
    for (depth, title, to) in lines {
        // A level is at most one deeper than the line before it.
        let level = (depth + 1).min(open + 1).min(12);
        if level > open {
            html.push_str("<ul>");
            open = level;
        } else {
            html.push_str("</li>");
            while open > level {
                html.push_str("</ul></li>");
                open -= 1;
            }
        }
        match to {
            Some(to) => html.push_str(&format!("<li><a href=\"{}\">{}</a>", esc(to), esc(title))),
            None => html.push_str(&format!("<li>{}", esc(title))),
        }
    }
    for _ in 0..open {
        html.push_str("</li></ul>");
    }
    html.push_str("</div>");
    html
}

// ---- a book's chapters as one page ----

/// Where `href`, written in the member `base`, leads: a chapter of the
/// book and a place in it. `None`: outside the book (a web address, a
/// member that is no chapter). `own` is the chapter a bare `#place`
/// stays in.
fn place(chapters: &[String], base: &str, own: Option<usize>, href: &str) -> Option<(usize, String)> {
    let (file, fragment) = href.split_once('#').unwrap_or((href, ""));
    let scheme = file.split_once(':').is_some_and(|(s, _)| {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    });
    if scheme {
        return None;
    }
    let chapter = if file.is_empty() {
        own?
    } else {
        let path = resolve_path(base, file);
        chapters.iter().position(|c| *c == path)?
    };
    Some((chapter, percent_decode(fragment)))
}

/// The page's anchor for a place in a chapter: every chapter's ids are
/// its own (`c3-note1`), and a chapter's start is `ch3`.
fn anchor((chapter, fragment): &(usize, String)) -> String {
    if fragment.is_empty() { format!("#ch{chapter}") } else { format!("#c{chapter}-{fragment}") }
}

/// A line of the contents: its depth, its title, where it leads
/// (chapter, place in it).
type PlacedLine = (usize, String, Option<(usize, String)>);

/// What one chapter's references become: pictures from the ZIP, links to
/// this page's anchors.
struct Links<'a> {
    pack: &'a Pack<'a>,
    chapters: &'a [String],
    locked: &'a HashSet<String>,
    /// The chapter's own member, and its place in the book.
    base: &'a str,
    index: usize,
    /// What the book's style classes mean in this page's words.
    look: &'a HashMap<String, String>,
    pics: crate::office_kit::Pics,
}

impl Resolve for Links<'_> {
    fn img(&mut self, src: &str) -> Option<String> {
        let bytes = match src.strip_prefix("data:") {
            Some(data) => unbase64(data.split_once(";base64,")?.1)?,
            None if src.contains("://") => return None,
            None => {
                let path = resolve_path(self.base, src);
                if self.locked.contains(&path) {
                    return None;
                }
                self.pack.read(&path)?
            }
        };
        self.pics.url(&bytes)
    }

    fn href(&mut self, href: &str) -> Option<String> {
        place(self.chapters, self.base, Some(self.index), href).map(|p| anchor(&p))
    }

    fn id(&mut self, id: &str) -> Option<String> {
        Some(format!("c{}-{id}", self.index))
    }

    fn class(&mut self, class: &str) -> Option<String> {
        let mut words: Vec<&str> =
            class.split_ascii_whitespace().filter_map(|c| self.look.get(c)).flat_map(|w| w.split(' ')).collect();
        words.sort_unstable();
        words.dedup();
        (!words.is_empty()).then(|| words.join(" "))
    }
}

/// A chapter's HTML cleaned into the page; the page's picture budget is
/// the resolver's for the while.
fn clean(src: &str, links: &mut Links, rich: &mut Rich) {
    links.pics = std::mem::take(&mut rich.pics);
    clean_html(src, links, rich);
    let unresolved = rich.pics.cut;
    rich.pics = std::mem::take(&mut links.pics);
    rich.pics.cut += unresolved;
}

/// What a book's page is made of.
struct Book<'a> {
    pack: &'a Pack<'a>,
    opf: Opf,
    /// The chapters' members, in reading order.
    chapters: Vec<String>,
    /// The contents, and the member they were written in.
    toc: Vec<TocLine>,
    toc_at: String,
    /// The cover picture's member.
    cover: Option<String>,
    /// A chapter that only repeats the contents: not written twice.
    nav: Option<String>,
    locked: HashSet<String>,
}

/// Whether a member is a picture, by its declared kind or its name.
fn is_picture(media: &str, path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    media.starts_with("image/") || [".jpg", ".jpeg", ".png", ".gif", ".webp", ".svg"].iter().any(|e| path.ends_with(e))
}

impl Book<'_> {
    /// The book as one page: cover, title, contents, chapters.
    fn page(&self, doc: Doc, label: &str) -> Doc {
        let mut rich = Rich::default();
        let cover = self.cover.as_ref().filter(|c| !self.locked.contains(*c)).and_then(|c| self.pack.read(c));
        if let Some(url) = cover.as_ref().and_then(|bytes| rich.url(bytes)) {
            rich.push(&format!("<img class=\"cover\" src=\"{url}\" alt=\"Cover\">"));
        }
        if !self.opf.title.is_empty() {
            rich.push(&format!("<p class=\"title\">{}</p>", esc(&self.opf.title)));
        }
        if !self.opf.authors.is_empty() {
            rich.push(&format!("<p class=\"subtitle\">{}</p>", esc(&self.opf.authors.join(", "))));
        }
        // The contents, each line to its chapter; a chapter's name is its
        // first line there.
        let lines: Vec<PlacedLine> = self
            .toc
            .iter()
            .map(|(depth, title, href)| (*depth, title.clone(), place(&self.chapters, &self.toc_at, None, href)))
            .collect();
        let mut titles: HashMap<usize, &str> = HashMap::new();
        for (_, title, to) in &lines {
            if let Some((chapter, _)) = to {
                titles.entry(*chapter).or_insert(title);
            }
        }
        if !lines.is_empty() {
            let lines: Vec<_> = lines.iter().map(|(d, t, to)| (*d, t.clone(), to.as_ref().map(anchor))).collect();
            rich.push(&toc_html(&lines));
        }
        // The book's style sheets, for what its classes mean (bold, a
        // heading's size): no rule of theirs reaches the page.
        let mut css = String::new();
        for name in self.pack.names.iter().filter(|n| n.to_ascii_lowercase().ends_with(".css")) {
            if css.len() < 1024 * 1024 && !self.locked.contains(name) {
                css.push_str(&self.pack.text(name).unwrap_or_default());
                css.push('\n');
            }
        }
        let look = crate::office_kit::look(&css);
        let cover_name = self.cover.as_deref().and_then(|c| c.rsplit('/').next()).unwrap_or("");
        let (mut encrypted, mut missing, mut started) = (0usize, 0usize, false);
        for (index, path) in self.chapters.iter().enumerate() {
            if !rich.room() {
                break;
            }
            let anchor = format!("<a id=\"ch{index}\"></a>");
            if self.locked.contains(path) {
                encrypted += 1;
                rich.push(&anchor);
                continue;
            }
            let picture = self.opf.items.iter().find(|i| i.path == *path).is_some_and(|i| is_picture(&i.media, path));
            let source = if picture { self.pack.read(path).map(|_| String::new()) } else { self.pack.text(path) };
            let Some(source) = source else {
                missing += 1;
                rich.push(&anchor);
                continue;
            };
            // A first chapter that is only the cover picture, and a chapter
            // that is only the contents, are already on the page.
            let cover_page = index == 0
                && !cover_name.is_empty()
                && rich.pics.shown > 0
                && source.contains(cover_name)
                && html_text(&source).split_whitespace().count() < 30;
            if cover_page || self.nav.as_ref() == Some(path) {
                rich.push(&anchor);
                continue;
            }
            if started {
                let title = titles.get(&index).copied().unwrap_or("");
                rich.push(&format!("<hr class=\"pb\" title=\"{}\">", esc(title)));
            }
            started = true;
            rich.push(&anchor);
            if picture {
                rich.push("<p class=\"center\">");
                rich.img(&self.pack.read(path).unwrap_or_default(), "");
                rich.push("</p>");
                continue;
            }
            let mut links = Links {
                pack: self.pack,
                chapters: &self.chapters,
                locked: &self.locked,
                base: path,
                index,
                look: &look,
                pics: Default::default(),
            };
            clean(&source, &mut links, &mut rich);
        }
        let words = rich.words();
        let chapters = self.chapters.len();
        let mut doc = self.opf.meta(doc);
        if label.starts_with("EPUB") {
            doc = doc.meta("chapters", chapters.to_string());
            if !self.opf.version.is_empty() {
                doc = doc.meta("version", format!("EPUB {}", self.opf.version));
            }
        }
        doc = doc.meta("words", words.to_string());
        if encrypted > 0 {
            doc = doc.meta("encrypted", "yes (DRM)").note(format!(
                "{} encrypted (DRM): the text cannot be read without the book's key",
                util::counted(encrypted, "chapter is", "chapters are")
            ));
            rich.push(&format!(
                "<p class=\"aside\"><b>Encrypted</b>{} of this book {} encrypted (DRM) and not shown.</p>",
                util::counted(encrypted, "chapter", "chapters"),
                if encrypted == 1 { "is" } else { "are" }
            ));
        }
        if missing > 0 {
            doc = doc.note(format!(
                "{} the book names {} not in the file",
                util::counted(missing, "chapter", "chapters"),
                if missing == 1 { "is" } else { "are" }
            ));
        }
        let summary = if label.starts_with("EPUB") {
            format!(
                "{label} · {} · {}",
                util::counted(chapters, "chapter", "chapters"),
                util::counted(words, "word", "words")
            )
        } else {
            format!("{label} · {}", util::counted(words, "word", "words"))
        };
        rich.into_doc(doc.summary(summary), "")
    }
}

/// An EPUB: the package document's spine, or the HTML members in the
/// ZIP's own order when there is none.
fn epub(doc: Doc, bytes: &[u8]) -> Result<Doc, String> {
    let label = doc.summary.clone();
    let pack = Pack::open(bytes)?;
    let opf_at = pack
        .text("META-INF/container.xml")
        .and_then(|c| rootfile(&c))
        .filter(|p| pack.name_of(p).is_some())
        .or_else(|| pack.names.iter().find(|n| n.to_ascii_lowercase().ends_with(".opf")).cloned());
    let opf = opf_at.as_ref().and_then(|at| pack.text(at).map(|xml| parse_opf(&xml, at)));
    let mut doc = doc;
    if opf.is_none() {
        doc = doc.note("the book has no package document: its HTML members are shown in the file's own order");
    }
    let opf = opf.unwrap_or_default();
    let mut chapters: Vec<String> = opf.spine.iter().filter_map(|id| opf.item(id)).map(|i| i.path.clone()).collect();
    if chapters.is_empty() {
        chapters = pack
            .names
            .iter()
            .filter(|n| [".xhtml", ".html", ".htm"].iter().any(|e| n.to_ascii_lowercase().ends_with(e)))
            .cloned()
            .collect();
    }
    // The contents: EPUB 3's navigation document, else the NCX.
    let nav = opf.marked("nav").map(|i| i.path.clone());
    let ncx = opf
        .item(&opf.ncx)
        .or_else(|| opf.items.iter().find(|i| i.media == "application/x-dtbncx+xml"))
        .map(|i| i.path.clone());
    let from_nav = nav.as_ref().and_then(|at| pack.text(at)).map(|xml| nav_toc(&xml)).filter(|t| !t.is_empty());
    let (toc, toc_at) = match (from_nav, &nav, &ncx) {
        (Some(toc), Some(at), _) => (toc, at.clone()),
        (_, _, Some(at)) => (pack.text(at).map(|xml| ncx_toc(&xml)).unwrap_or_default(), at.clone()),
        _ => (Vec::new(), String::new()),
    };
    let cover = opf
        .marked("cover-image")
        .or_else(|| opf.item(&opf.cover))
        .filter(|i| is_picture(&i.media, &i.path))
        .map(|i| i.path.clone())
        .or_else(|| Some(opf.guide_cover.clone()).filter(|c| is_picture("", c)));
    let locked = pack.text("META-INF/encryption.xml").map(|x| locked(&x)).unwrap_or_default();
    if chapters.is_empty() {
        return Ok(opf.meta(doc).body(Body::unsupported(format!("{label}: no chapter was found inside"))));
    }
    let nav = nav.filter(|_| !toc.is_empty() && ncx.as_ref() != Some(&toc_at));
    Ok(Book { pack: &pack, opf, chapters, toc, toc_at, cover, nav, locked }.page(doc, &label))
}

/// An HTMLZ: one `index.html`, its pictures beside it, its facts in
/// `metadata.opf`.
fn htmlz(doc: Doc, bytes: &[u8]) -> Result<Doc, String> {
    let label = doc.summary.clone();
    let pack = Pack::open(bytes)?;
    let index = pack.name_of("index.html").ok_or("not an HTMLZ book: no index.html inside")?.to_string();
    let opf = pack.text("metadata.opf").map(|xml| parse_opf(&xml, "metadata.opf")).unwrap_or_default();
    let cover = Some(opf.guide_cover.clone())
        .filter(|c| is_picture("", c) && pack.name_of(c).is_some())
        .or_else(|| pack.name_of("cover.jpg").map(str::to_string));
    let book = Book {
        pack: &pack,
        opf,
        chapters: vec![index],
        toc: Vec::new(),
        toc_at: String::new(),
        cover,
        nav: None,
        locked: HashSet::new(),
    };
    Ok(book.page(doc, &label))
}

/// A TXTZ: one `index.txt`, its facts in `metadata.opf`.
fn txtz(doc: Doc, bytes: &[u8]) -> Result<Doc, String> {
    let label = doc.summary.clone();
    let pack = Pack::open(bytes)?;
    let text = pack.text("index.txt").ok_or("not a TXTZ book: no index.txt inside")?;
    let opf = pack.text("metadata.opf").map(|xml| parse_opf(&xml, "metadata.opf")).unwrap_or_default();
    Ok(prose(opf.meta(doc), &label, &util::lf(&text)))
}

/// A book that is plain text: prose, within the text cap.
fn prose(doc: Doc, label: &str, text: &str) -> Doc {
    let lines = text.lines().count();
    let (text, cut) = util::cap_text(text);
    let words = text.split_whitespace().count();
    let mut doc = doc.meta("words", words.to_string());
    if cut {
        doc = doc.note("only the first 2 MB of its text are shown");
    }
    doc.summary(format!("{label} · {}", util::counted(words, "word", "words"))).body(Body::Text {
        text,
        lang: None,
        mono: false,
        lines,
    })
}

// ---- TCR ----

/// A TCR book: 256 dictionary strings, then the text as indexes into
/// them. The text is expanded up to the text cap.
fn tcr(doc: Doc, bytes: &[u8]) -> Result<Doc, String> {
    let label = doc.summary.clone();
    let rest = bytes.strip_prefix(b"!!8-Bit!!").ok_or("not a TCR book: its signature is missing")?;
    let cut = "the TCR book is cut: its dictionary runs past the file";
    let mut dict: Vec<&[u8]> = Vec::with_capacity(256);
    let mut at = 0usize;
    for _ in 0..256 {
        let len = usize::from(*rest.get(at).ok_or(cut)?);
        dict.push(rest.get(at + 1..at + 1 + len).ok_or(cut)?);
        at += 1 + len;
    }
    let codes = rest.get(at..).unwrap_or_default();
    let mut out: Vec<u8> = Vec::new();
    let mut read = 0usize;
    for code in codes {
        if out.len() >= TEXT_CAP {
            break;
        }
        out.extend_from_slice(dict[usize::from(*code)]);
        read += 1;
    }
    // UTF-8 when it is (a cut may split the last character), else 8-bit.
    let text = match std::str::from_utf8(&out) {
        Ok(s) => s.to_string(),
        Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&out[..e.valid_up_to()]).into_owned(),
        Err(_) => cp1252(&out),
    };
    let mut doc = doc.meta("packed text", util::size(codes.len() as u64));
    if read < codes.len() {
        doc = doc.note(format!(
            "the text is cut at the 2 MB cap: {} of its {} packed bytes are expanded",
            util::size(read as u64),
            util::size(codes.len() as u64)
        ));
    }
    Ok(prose(doc, &label, &util::lf(&text)))
}

// ---- FictionBook ----

/// A person's name from its parts (`first-name`, `last-name`…), read up
/// to the close of the element just opened.
fn person(ev: &mut Events, name: &str) -> String {
    let (mut parts, mut nick) = (Vec::new(), String::new());
    while let Some(e) = ev.next() {
        match e {
            Ev::Open(t) if !t.empty => match t.name {
                "first-name" | "middle-name" | "last-name" => parts.push(squash(&ev.text_until_close(t.name))),
                "nickname" => nick = squash(&ev.text_until_close(t.name)),
                _ => {}
            },
            Ev::Close(n) if n == name => break,
            _ => {}
        }
    }
    parts.retain(|p| !p.is_empty());
    if parts.is_empty() { nick } else { parts.join(" ") }
}

/// A FictionBook's page being written: the embedded pictures by id, and
/// what was counted on the way.
struct Fb2<'a> {
    rich: Rich,
    /// `binary` elements: id → base64 text.
    binaries: HashMap<String, &'a str>,
    sections: usize,
}

/// The elements whose text is a line: a picture inside one is in the line.
const FB2_LINES: [&str; 7] = ["p", "v", "subtitle", "td", "th", "title", "text-author"];

impl Fb2<'_> {
    /// The picture a reference (`#id`) names, as an `<img>` or the line
    /// standing for one left out.
    fn image(&mut self, href: &str, alt: &str) {
        match self.binaries.get(href.trim_start_matches('#')).and_then(|b| unbase64(b)) {
            Some(bytes) => self.rich.img(&bytes, alt),
            None => self.rich.push("<span class=\"nopic\">[picture not in the book]</span>"),
        }
    }

    /// FictionBook markup (a body's or an annotation's children) as HTML.
    /// `notes`: a notes body, whose titles are small.
    fn render(&mut self, raw: &str, notes: bool) {
        // What is open: the element's name and what closes it on the page.
        let mut open: Vec<(&str, &'static str)> = Vec::new();
        for e in events(raw) {
            match e {
                Ev::Text(t) => self.rich.text(&t),
                Ev::Close(n) => {
                    if let Some(at) = open.iter().rposition(|(name, _)| *name == n) {
                        for (_, close) in open.drain(at..).rev() {
                            self.rich.push(close);
                        }
                    }
                }
                Ev::Open(t) => {
                    if !self.rich.room() {
                        break;
                    }
                    let within = |name: &str| open.iter().any(|(n, _)| *n == name);
                    let id = t.attr("id").map(|id| format!(" id=\"{}\"", esc(&id))).unwrap_or_default();
                    let span = |name: &str| {
                        t.attr(name).filter(|v| v.parse::<u16>().is_ok()).map(|v| format!(" {name}=\"{v}\""))
                    };
                    let spans =
                        format!("{}{}", span("colspan").unwrap_or_default(), span("rowspan").unwrap_or_default());
                    let depth = open.iter().filter(|(n, _)| *n == "section").count();
                    let (html, close): (String, &'static str) = match t.name {
                        "section" => {
                            self.sections += usize::from(!notes);
                            (format!("<div{id}>"), "</div>")
                        }
                        "title" if notes && depth == 0 => ("<p class=\"label\">".into(), "</p>"),
                        "title" if notes || within("poem") => ("<p><b>".into(), "</b></p>"),
                        "title" => {
                            const H: [(&str, &str); 6] = [
                                ("<h1", "</h1>"),
                                ("<h2", "</h2>"),
                                ("<h3", "</h3>"),
                                ("<h4", "</h4>"),
                                ("<h5", "</h5>"),
                                ("<h6", "</h6>"),
                            ];
                            let (h, close) = H[depth.min(5)];
                            (format!("{h}{id}>"), close)
                        }
                        // A title's lines are one heading.
                        "p" | "empty-line" if within("title") => (String::new(), " <br>"),
                        "p" => (format!("<p{id}>"), "</p>"),
                        "subtitle" => (format!("<p class=\"center\"{id}><b>"), "</b></p>"),
                        "empty-line" => ("<br>".into(), ""),
                        "emphasis" => ("<em>".into(), "</em>"),
                        "strong" => ("<strong>".into(), "</strong>"),
                        "strikethrough" => ("<s>".into(), "</s>"),
                        "sub" => ("<sub>".into(), "</sub>"),
                        "sup" => ("<sup>".into(), "</sup>"),
                        "code" => ("<code>".into(), "</code>"),
                        "epigraph" | "cite" | "poem" => (format!("<blockquote{id}>"), "</blockquote>"),
                        "annotation" => (format!("<div class=\"aside\"{id}>"), "</div>"),
                        "stanza" => ("<p>".into(), "</p>"),
                        "v" => (String::new(), "<br>"),
                        "text-author" | "date" => ("<p class=\"right\"><i>".into(), "</i></p>"),
                        "table" => (format!("<table{id}>"), "</table>"),
                        "tr" => ("<tr>".into(), "</tr>"),
                        "td" => (format!("<td{spans}>"), "</td>"),
                        "th" => (format!("<th{spans}>"), "</th>"),
                        "a" => {
                            let href = t.attr_local("href").unwrap_or_default();
                            let note = if t.attr("type").as_deref() == Some("note") { " class=\"fn\"" } else { "" };
                            match href.strip_prefix('#') {
                                Some(to) => (format!("<a{note} href=\"#{}\">", esc(to)), "</a>"),
                                None => (format!("<a title=\"{}\">", esc(&href)), "</a>"),
                            }
                        }
                        "image" => {
                            let line = FB2_LINES.iter().any(|l| within(l));
                            self.rich.push(if line { "" } else { "<p class=\"center\">" });
                            self.image(&t.attr_local("href").unwrap_or_default(), &t.attr("alt").unwrap_or_default());
                            self.rich.push(if line { "" } else { "</p>" });
                            continue;
                        }
                        _ => continue,
                    };
                    self.rich.push(&html);
                    // Past a sane depth nothing more is opened: its text is
                    // still written.
                    if t.empty || open.len() >= 256 {
                        self.rich.push(close);
                    } else {
                        open.push((t.name, close));
                    }
                }
            }
        }
        for (_, close) in open.into_iter().rev() {
            self.rich.push(close);
        }
    }
}

/// A FictionBook: its description's facts, its bodies as one page, its
/// notes body last, its `binary` pictures where the text names them.
fn fb2(doc: Doc, xml: &str) -> Result<Doc, String> {
    let label = doc.summary.clone();
    if !xml.contains("<FictionBook") {
        return Err("not a FictionBook: its root element is missing".into());
    }
    let mut book = Fb2 { rich: Rich::default(), binaries: HashMap::new(), sections: 0 };
    // The description's fields, in the order they are shown.
    let mut facts: Vec<(&str, String)> = Vec::new();
    let (mut title, mut annotation, mut cover) = (String::new(), "", String::new());
    let (mut authors, mut genres, mut translators) = (Vec::new(), Vec::new(), Vec::new());
    let mut bodies: Vec<(bool, &str)> = Vec::new();
    let mut scope = "";
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        let t = match e {
            Ev::Open(t) => t,
            Ev::Close(n) if n == scope => {
                scope = "";
                continue;
            }
            _ => continue,
        };
        let field = |ev: &mut Events| squash(&ev.text_until_close(t.name));
        match (scope, t.name) {
            (_, "title-info" | "src-title-info" | "document-info" | "publish-info") if !t.empty => scope = t.name,
            (_, "binary") if !t.empty => {
                let raw = ev.raw_until_close(t.name);
                if book.binaries.len() < ITEM_CAP {
                    book.binaries.insert(t.attr("id").unwrap_or_default(), raw);
                }
            }
            (_, "body") if !t.empty => {
                let notes = t.attr("name").is_some_and(|n| matches!(n.as_str(), "notes" | "comments" | "footnotes"));
                bodies.push((notes, ev.raw_until_close(t.name)));
            }
            ("title-info", "book-title") if !t.empty => title = field(&mut ev),
            ("title-info", "genre") if !t.empty && genres.len() < 20 => genres.push(field(&mut ev)),
            ("title-info", "author") if !t.empty && authors.len() < 40 => authors.push(person(&mut ev, t.name)),
            ("title-info", "translator") if !t.empty && translators.len() < 40 => {
                translators.push(person(&mut ev, t.name));
            }
            ("title-info", "annotation") if !t.empty => annotation = ev.raw_until_close(t.name),
            ("title-info", "image") if cover.is_empty() => cover = t.attr_local("href").unwrap_or_default(),
            ("title-info", "lang") if !t.empty => facts.push(("language", field(&mut ev))),
            ("title-info", "date") if !t.empty => {
                let written = field(&mut ev);
                facts.push(("date", if written.is_empty() { t.attr("value").unwrap_or_default() } else { written }));
            }
            ("title-info", "sequence") => {
                let number = t.attr("number").filter(|n| !n.is_empty()).map(|n| format!(" #{n}")).unwrap_or_default();
                facts.push(("series", format!("{}{number}", t.attr("name").unwrap_or_default())));
            }
            ("publish-info", "publisher") if !t.empty => facts.push(("publisher", field(&mut ev))),
            ("publish-info", "city") if !t.empty => facts.push(("city", field(&mut ev))),
            ("publish-info", "year") if !t.empty => facts.push(("published", field(&mut ev))),
            ("publish-info", "isbn") if !t.empty => facts.push(("isbn", field(&mut ev))),
            _ => {}
        }
    }
    for list in [&mut authors, &mut genres, &mut translators] {
        list.retain(|v| !v.is_empty());
    }
    if let Some(url) =
        book.binaries.get(cover.trim_start_matches('#')).and_then(|b| unbase64(b)).and_then(|b| book.rich.url(&b))
    {
        book.rich.push(&format!("<img class=\"cover\" src=\"{url}\" alt=\"Cover\">"));
    }
    if !title.is_empty() {
        book.rich.push(&format!("<p class=\"title\">{}</p>", esc(&title)));
    }
    if !authors.is_empty() {
        book.rich.push(&format!("<p class=\"subtitle\">{}</p>", esc(&authors.join(", "))));
    }
    if !annotation.trim().is_empty() {
        book.rich.push("<div class=\"aside\"><b>Annotation</b>");
        book.render(annotation, false);
        book.rich.push("</div>");
    }
    // The text bodies in their order, then the notes.
    for (_, raw) in bodies.iter().filter(|(notes, _)| !notes) {
        book.render(raw, false);
    }
    for (_, raw) in bodies.iter().filter(|(notes, _)| *notes) {
        book.rich.push("<div class=\"notes\">");
        book.render(raw, true);
        book.rich.push("</div>");
    }
    let words = book.rich.words();
    let mut doc = doc;
    let head = [
        ("title", title),
        ("author", authors.join(", ")),
        ("genre", genres.join(", ")),
        ("translator", translators.join(", ")),
    ];
    for (k, v) in head.into_iter().chain(facts) {
        if !v.is_empty() {
            doc = doc.meta(k, v);
        }
    }
    doc = doc.meta("sections", book.sections.to_string()).meta("words", words.to_string());
    if bodies.is_empty() {
        return Ok(doc.body(Body::unsupported(format!("{label}: the book has no body"))));
    }
    let summary = format!(
        "{label} · {} · {}",
        util::counted(book.sections, "section", "sections"),
        util::counted(words, "word", "words")
    );
    // A title's last line needs no break after it.
    book.rich.html = book.rich.html.replace(" <br></h", "</h");
    Ok(book.rich.into_doc(doc.summary(summary), ""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::office::read as open;
    use crate::schema::Body;
    use crate::zip::tests::stored_members;

    fn html(doc: &Doc) -> &str {
        match &doc.body {
            Body::Html { html } => html.split_once("<body").map_or(html.as_str(), |(_, b)| b),
            other => panic!("not a page: {other:?}"),
        }
    }

    /// A book reads in its spine's order, not its members'; its contents
    /// link into the page; its cover and pictures come from the ZIP; a
    /// link to another chapter lands there, one to the web goes nowhere.
    #[test]
    fn an_epub_reads_in_spine_order_with_its_contents_cover_and_pictures() {
        let container = r#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#;
        let opf = r#"<package version="3.0"><metadata><dc:title>The Book &amp; I</dc:title><dc:creator>Ada</dc:creator><dc:language>en</dc:language>
            <dc:publisher>Press</dc:publisher><meta name="cover" content="cov"/></metadata>
            <manifest><item id="one" href="text/one.xhtml" media-type="application/xhtml+xml"/><item id="two" href="text/two.xhtml" media-type="application/xhtml+xml"/>
            <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="cov" href="img/cover.png" media-type="image/png"/>
            <item id="pic" href="img/a%20b.png" media-type="image/png"/></manifest>
            <spine><itemref idref="two"/><itemref idref="one"/></spine></package>"#;
        let nav = r#"<html><body><nav epub:type="toc"><ol><li><a href="text/two.xhtml">Second written</a><ol><li><a href="text/one.xhtml#deep">Deep</a></li></ol></li></ol></nav></body></html>"#;
        let one = r#"<html><head><title>x</title><style>p{color:red}</style></head><body><h1 id="deep">First written</h1><script>alert(1)</script>
            <p onclick="x()">See <a href="two.xhtml#top">there</a> and <a href="https://example.com/">out</a>.</p><img src="../img/a%20b.png" alt="pic"/><img src="http://evil/x.png"/></body></html>"#;
        let two = r#"<html><body><h1 id="top">Second written</h1><p class="h other">Body.</p><span class="em" style="color:red">soft</span></body></html>"#;
        let zip = stored_members(&[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", container.as_bytes()),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/text/one.xhtml", one.as_bytes()),
            ("OEBPS/text/two.xhtml", two.as_bytes()),
            ("OEBPS/style.css", b".h{font-size:24pt;font-weight:bold}.em{font-style:italic}"),
            ("OEBPS/img/cover.png", b"\x89PNG\r\n\x1a\ncover"),
            ("OEBPS/img/a b.png", b"\x89PNG\r\n\x1a\n"),
        ]);
        let p = crate::scratch::file("a.epub", zip);
        let doc = open(&p, Some("epub")).unwrap();
        let h = html(&doc);
        assert!(h.find("Body.").unwrap() < h.find("First written</h1>").unwrap(), "spine order: {h}");
        assert!(h.contains("<img class=\"cover\" src=\"data:image/png;base64,"), "{h}");
        assert!(
            h.contains("<p class=\"b big1\">Body.</p><span class=\"i\">soft</span>"),
            "a class keeps its look: {h}"
        );
        assert!(h.contains("class=\"toc\"") && h.contains(">Second written</a>") && h.contains(">Deep</a>"), "{h}");
        assert!(h.contains("alt=\"pic\"") && h.matches("data:image/png").count() == 2, "{h}");
        for bad in ["alert", "onclick", "color:red", "evil", "href=\"http"] {
            assert!(!h.contains(bad), "{bad}: {h}");
        }
        assert!(h.contains("<a title=\"https://example.com/\">out</a>"), "{h}");
        // Every link in the page lands on an id the page has.
        for link in h.split("href=\"#").skip(1) {
            let id = link.split('"').next().unwrap();
            assert!(h.contains(&format!("id=\"{id}\"")), "#{id} leads nowhere: {h}");
        }
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!(
            (meta("title"), meta("author"), meta("publisher"), meta("language")),
            (Some("The Book & I"), Some("Ada"), Some("Press"), Some("en"))
        );
        assert!(doc.summary.starts_with("EPUB book · 2 chapters · "), "{}", doc.summary);
    }

    /// A book without its package file still reads, in its members'
    /// order; a ZIP that is no book says so.
    #[test]
    fn an_epub_without_its_package_still_reads() {
        let zip = stored_members(&[
            ("b.xhtml", b"<html><body><p>Bee</p></body></html>"),
            ("a.xhtml", b"<html><body><p>Ay</p></body></html>"),
        ]);
        let p = crate::scratch::file("a.epub", zip);
        let doc = open(&p, Some("epub")).unwrap();
        assert!(html(&doc).contains("Ay") && html(&doc).contains("Bee"));
        let p = crate::scratch::file("b.epub", stored_members(&[("x.bin", b"\x00")]));
        let none = open(&p, Some("epub"));
        assert!(none.is_err() || matches!(none.unwrap().body, Body::Unsupported { .. }));
    }

    /// A FictionBook keeps its title page, its sections as headings, its
    /// emphasis, its pictures from its own base64, its notes — plain or
    /// zipped.
    #[test]
    fn a_fictionbook_keeps_its_sections_pictures_and_notes() {
        let fb2 = r##"<?xml version="1.0" encoding="utf-8"?><FictionBook xmlns:l="http://www.w3.org/1999/xlink"><description><title-info>
            <genre>prose</genre><author><first-name>Ada</first-name><last-name>Lovelace</last-name></author><book-title>Notes &amp; more</book-title>
            <coverpage><image l:href="#cover.png"/></coverpage><lang>en</lang></title-info></description>
            <body><section><title><p>Part one</p></title><p>Plain <emphasis>soft</emphasis> <strong>loud</strong><a l:href="#n1" type="note">[1]</a></p>
            <section><title><p>Inner</p></title><p>Deep.</p><image l:href="#cover.png"/></section></section></body>
            <body name="notes"><section id="n1"><p>The note.</p></section></body>
            <binary id="cover.png" content-type="image/png">iVBORw0KGgo=</binary></FictionBook>"##;
        assert_eq!(crate::detect::detect_name(fb2.as_bytes(), "x.xml").format.id, "fb2");
        let p = crate::scratch::file("a.fb2", fb2);
        let doc = open(&p, Some("fb2")).unwrap();
        let h = html(&doc);
        assert!(h.contains("Notes &amp; more") && h.contains("Ada Lovelace"), "{h}");
        assert!(h.contains("Part one</h2>") && h.contains("Inner</h3>"), "{h}");
        assert!(h.contains("<em>soft</em>") || h.contains("<i>soft</i>"), "{h}");
        assert!(h.contains("<strong>loud</strong>") || h.contains("<b>loud</b>"), "{h}");
        assert!(h.matches("data:image/png;base64,").count() >= 2 && h.contains("The note."), "{h}");
        assert_eq!(doc.meta.iter().find(|m| m.k == "title").map(|m| m.v.as_str()), Some("Notes & more"));
        let zip = stored_members(&[("book.fb2", fb2.as_bytes())]);
        assert_eq!(crate::detect::detect_name(&zip, "x.zip").format.id, "fbz");
        let p = crate::scratch::file("a.fbz", zip);
        assert!(html(&open(&p, Some("fbz")).unwrap()).contains("Deep."));
        let p = crate::scratch::file("cut.fb2", "<FictionBook><body><section><p>cut <emph");
        assert!(open(&p, Some("fb2")).is_ok());
    }

    /// The small book kinds: a page beside its package file, a text
    /// beside one, and a dictionary-packed text.
    #[test]
    fn htmlz_txtz_and_tcr_read_as_their_text() {
        let opf = b"<package><metadata><dc:title>Small</dc:title><dc:creator>Bo</dc:creator></metadata></package>";
        let zip = stored_members(&[
            ("metadata.opf", opf),
            ("index.html", b"<html><body><h1>Head</h1><p>Text <img src=\"p.png\"></p></body></html>"),
            ("p.png", b"\x89PNG\r\n\x1a\n"),
        ]);
        assert_eq!(crate::detect::detect_name(&zip, "x.zip").format.id, "htmlz");
        let p = crate::scratch::file("a.htmlz", zip);
        let doc = open(&p, Some("htmlz")).unwrap();
        assert!(html(&doc).contains("<h1>Head</h1>") && html(&doc).contains("data:image/png"), "{}", html(&doc));
        assert!(doc.meta.iter().any(|m| m.k == "title" && m.v == "Small"));
        let zip = stored_members(&[("metadata.opf", opf), ("index.txt", b"Plain words.\n\nMore.")]);
        assert_eq!(crate::detect::detect_name(&zip, "x.zip").format.id, "txtz");
        let p = crate::scratch::file("a.txtz", zip);
        assert!(
            matches!(&open(&p, Some("txtz")).unwrap().body, Body::Text { text, .. } if text.contains("Plain words."))
        );
        // TCR: 256 dictionary strings, then indexes into them.
        let mut tcr = b"!!8-Bit!!".to_vec();
        for i in 0..256u32 {
            match i {
                1 => tcr.extend_from_slice(b"\x06Hello "),
                2 => tcr.extend_from_slice(b"\x05world"),
                _ => tcr.push(0),
            }
        }
        tcr.extend_from_slice(&[1, 2, 0]);
        assert_eq!(crate::detect::detect_name(&tcr, "x").format.id, "tcr");
        let p = crate::scratch::file("a.tcr", &tcr);
        assert!(matches!(&open(&p, Some("tcr")).unwrap().body, Body::Text { text, .. } if text == "Hello world"));
        let p = crate::scratch::file("cut.tcr", b"!!8-Bit!!\x05ab");
        assert!(open(&p, Some("tcr")).is_err() || open(&p, Some("tcr")).is_ok());
    }
}
