//! Kinds of XML and JSON with a better view than a bare tree: feeds as
//! cards, an outline as its tree, a sitemap and an HTTP archive as
//! tables, translation catalogs as source and translation side by side.
//!
//! Nothing a file points at is ever followed: a feed's links, a
//! resource's file references and a DOCTYPE are words to show.

use crate::dkit::xml::{self, El};
use crate::dkit::{Answer, Input, ROW_CAP, View};
use crate::schema::{Card, Node};
use crate::sig::Hit;
use crate::util;
use serde_json::Value;

/// The formats this module reads.
pub const IDS: &[&str] = &[
    "rss",
    "atom",
    "jsonfeed",
    "opml",
    "sitemap",
    "xliff",
    "tmx",
    "qtts",
    "resx",
    "androidstrings",
    "applestrings",
    "arb",
    "gettext",
    "mo",
    "har",
];

/// The most languages a translation memory shows side by side.
const LANG_CAP: usize = 12;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    let made = match id {
        "rss" => markup(input, rss),
        "atom" => markup(input, atom),
        "opml" => markup(input, opml),
        "sitemap" => markup(input, sitemap),
        "xliff" => markup(input, xliff),
        "tmx" => markup(input, tmx),
        "qtts" => markup(input, qtts),
        "resx" => markup(input, resx),
        "androidstrings" => markup(input, android),
        "jsonfeed" => json(input, jsonfeed),
        "har" => json(input, har),
        "arb" => json(input, arb),
        "applestrings" => applestrings(input),
        "gettext" => gettext(input),
        "mo" => mo(input),
        _ => return None,
    };
    Some(made.map(|v| match input.cut_note() {
        Some(n) => v.note(n),
        None => v,
    }))
}

/// By signature, when no core signature matched: a compiled gettext
/// catalog, whose header is checked field by field.
pub fn magic(head: &[u8]) -> Option<Hit> {
    let h = mo_header(head)?;
    // The tables come after the header, and — when the whole file is in
    // hand — end inside it.
    let fits = |off: u32| {
        let end = u64::from(off) + u64::from(h.count) * 8;
        off >= 28 && (head.len() >= 1 << 20 || end <= head.len() as u64)
    };
    (h.revision >> 16 <= 1 && h.count < 1 << 26 && fits(h.originals) && fits(h.translations))
        .then_some(("mo", "gettext catalog header"))
}

/// A closer look at what the core named `id`: the kind of XML by its
/// root, the kind of JSON by its keys, a catalog behind a byte order mark.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    let head = &head[..head.len().min(64 * 1024)];
    match id {
        "xml" => {
            let text = String::from_utf8_lossy(head);
            root_kind(xml::root_name(&text)?, &text)
        }
        "json" => {
            let v: Value = serde_json::from_str(String::from_utf8_lossy(head).trim()).ok()?;
            if v.pointer("/log/entries").is_some_and(Value::is_array) {
                Some(("har", "its log holds entries"))
            } else if v.get("@@locale").is_some_and(Value::is_string) {
                Some(("arb", "its @@locale key"))
            } else if v
                .get("version")
                .and_then(Value::as_str)
                .is_some_and(|s| s.starts_with("https://jsonfeed.org/version/"))
            {
                Some(("jsonfeed", "its version names JSON Feed"))
            } else {
                None
            }
        }
        "txt" if [&b"\xff\xfe"[..], b"\xfe\xff", b"\xef\xbb\xbf"].iter().any(|bom| head.starts_with(bom)) => {
            let (text, _) = util::decode(head);
            sniff(text.trim_start())
        }
        _ => None,
    }
}

/// A ZIP the core could not name: none is this module's.
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text with no core lead: an XML without its declaration, a big HTTP
/// archive, a catalog. Every lead here is a strong one.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    sniff(text).map(|hit| (hit, false))
}

/// The kind a text is, by its first element, keys or statements.
fn sniff(text: &str) -> Option<Hit> {
    if text.starts_with('<') {
        return root_kind(xml::root_name(text)?, text);
    }
    if text.starts_with('{') {
        // A HAR too big for the core to parse whole: its first keys.
        let lead = text.get(..2048).unwrap_or(text);
        let har = lead.contains("\"log\"")
            && ["\"creator\"", "\"entries\"", "\"version\""].iter().any(|k| lead.contains(k))
            && text.contains("\"entries\"");
        return har.then_some(("har", "its log holds entries"));
    }
    if po_lead(text) {
        return Some(("gettext", "a msgid and its msgstr"));
    }
    let s = strings(text, false);
    (s.pairs.len() >= 2 && (s.clean || text.len() > 60_000)).then_some(("applestrings", "\"key\" = \"value\"; pairs"))
}

/// The kind of XML a root element names, checked against the head where
/// the name alone is shared (`feed`, `root`, `resources`).
fn root_kind(root: &str, head: &str) -> Option<Hit> {
    let local = root.rsplit(':').next().unwrap_or(root);
    let has = |needles: &[&str]| needles.iter().any(|n| head.contains(n));
    Some(match local {
        "rss" => ("rss", "its root is <rss>"),
        "RDF" if has(&["http://purl.org/rss/1.0/"]) => ("rss", "RDF in the RSS 1.0 namespace"),
        "feed" if has(&["http://www.w3.org/2005/Atom"]) => ("atom", "its root is an Atom <feed>"),
        "opml" => ("opml", "its root is <opml>"),
        "urlset" | "sitemapindex" if has(&["sitemaps.org/schemas/sitemap", "google.com/schemas/sitemap"]) => {
            ("sitemap", "a sitemap's root and namespace")
        }
        "xliff" => ("xliff", "its root is <xliff>"),
        "tmx" => ("tmx", "its root is <tmx>"),
        "TS" => ("qtts", "its root is <TS>"),
        "root" if has(&["<resheader", "<data name="]) => ("resx", "a .NET resource root"),
        "resources" if has(&["<string ", "<plurals", "<string-array"]) => {
            ("androidstrings", "Android string resources")
        }
        _ => return None,
    })
}

/// An XML kind's view: the document parsed from what is in hand.
fn markup(input: &Input, make: fn(&El) -> Result<View, String>) -> Result<View, String> {
    let (text, _) = util::decode(input.head);
    let doc = xml::parse(&text)?;
    let v = make(&doc.root)?;
    Ok(if doc.cut { v.note("the document holds more elements than are read: the view stops there") } else { v })
}

/// A JSON kind's view: only a whole file parses.
fn json(input: &Input, make: fn(&Value) -> Result<View, String>) -> Result<View, String> {
    if !input.whole() {
        return Err(format!("the file is {}: too big to parse as JSON", util::size(input.size)));
    }
    let (text, _) = util::decode(input.head);
    make(&serde_json::from_str(&text).map_err(|e| format!("it does not parse as JSON: {e}"))?)
}

/// Whether `root` is one of `names`, else the refusal.
fn rooted(root: &El, names: &[&str]) -> Result<(), String> {
    if names.contains(&root.local()) { Ok(()) } else { Err(format!("its root is <{}>, not <{}>", root.name, names[0])) }
}

/// White space runs as one space: an element's text without its
/// indentation.
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A string's line breaks made visible in one cell.
fn cell(s: &str) -> String {
    s.replace("\r\n", "↵").replace('\n', "↵")
}

/// The first child of that name with text, squashed.
fn first(el: &El, name: &str) -> String {
    el.all(name).map(|e| squash(&e.text())).find(|t| !t.is_empty()).unwrap_or_default()
}

/// HTML as its plain words: tags dropped, entities decoded, clipped.
fn plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len().min(4096));
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => {
                tag = false;
                out.push(' ');
            }
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    let words = squash(&xml::unescape(&out.replace("&nbsp;", " ")));
    if words.chars().count() > 300 { format!("{}…", words.chars().take(300).collect::<String>()) } else { words }
}

/// `k: v` among a card's lines, when there is a value.
fn line(lines: &mut Vec<String>, k: &str, v: &str) {
    if !v.is_empty() {
        lines.push(format!("{k}: {v}"));
    }
}

/// The facts that have a value, added to a view.
fn facts(mut view: View, pairs: &[(&str, String)]) -> View {
    for (k, v) in pairs {
        if !v.is_empty() {
            view = view.meta(*k, v.clone());
        }
    }
    view
}

/// A date as written, and — an RFC 822 one — as UTC beside it.
fn when(s: &str) -> String {
    match rfc822(s) {
        Some(secs) => format!("{s} ({})", view_doc::utc(secs)),
        None => s.to_string(),
    }
}

/// `Tue, 03 Jun 2008 11:05:30 +0200` as seconds since 1970.
fn rfc822(s: &str) -> Option<i64> {
    let s = s.split_once(',').map_or(s, |(_, rest)| rest);
    let mut parts = s.split_whitespace();
    let day: i64 = parts.next()?.parse().ok()?;
    let name = parts.next()?.get(..3)?;
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let month = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(name))? as i64 + 1;
    let year: i64 = parts.next()?.parse().ok()?;
    let year = match year {
        0..=49 => year + 2000,
        50..=99 => year + 1900,
        _ => year,
    };
    let mut clock = parts.next()?.split(':').map(|n| n.parse::<i64>().ok());
    let (h, m, sec) = (clock.next()??, clock.next()??, clock.next().flatten().unwrap_or(0));
    if !(1..=31).contains(&day) || !(1..=9999).contains(&year) || h > 23 || m > 59 || sec > 60 || h < 0 || m < 0 {
        return None;
    }
    let zone = match parts.next().unwrap_or("GMT") {
        "GMT" | "UT" | "UTC" | "Z" => 0,
        "EST" | "CDT" => -5 * 60,
        "EDT" => -4 * 60,
        "CST" | "MDT" => -6 * 60,
        "MST" | "PDT" => -7 * 60,
        "PST" => -8 * 60,
        z => {
            let n: i64 = z.get(1..)?.parse().ok()?;
            let minutes = n / 100 * 60 + n % 100;
            match z.as_bytes()[0] {
                b'+' => minutes,
                b'-' => -minutes,
                _ => return None,
            }
        }
    };
    // Days from a civil date (H. Hinnant's `days_from_civil`).
    let y = year - i64::from(month <= 2);
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + h * 3600 + m * 60 + sec - zone * 60)
}

/// RSS 2.0, 0.9x and 1.0: one card per item.
fn rss(root: &El) -> Result<View, String> {
    rooted(root, &["rss", "RDF"])?;
    let channel = root.child("channel").ok_or("no channel in it")?;
    let holder = if root.local() == "RDF" { root } else { channel };
    let cards: Vec<Card> = holder
        .all("item")
        .map(|item| {
            let mut lines = Vec::new();
            line(&mut lines, "date", &when(&first(item, "pubDate").or_else(|| first(item, "date"))));
            line(&mut lines, "link", &first(item, "link"));
            line(&mut lines, "author", &first(item, "author").or_else(|| first(item, "creator")));
            let categories: Vec<String> =
                item.all("category").map(|c| squash(&c.text())).filter(|c| !c.is_empty()).collect();
            line(&mut lines, "categories", &categories.join(", "));
            line(&mut lines, "duration", &first(item, "duration"));
            for e in item.all("enclosure") {
                let size = e.attr("length").and_then(|l| l.parse::<u64>().ok()).filter(|l| *l > 0).map(util::size);
                let about: Vec<String> = [e.attr("type").map(str::to_string), size, e.attr("url").map(str::to_string)]
                    .into_iter()
                    .flatten()
                    .collect();
                line(&mut lines, "enclosure", &about.join(" · "));
            }
            let body = item.child("description").or_else(|| item.child("encoded")).map(El::text).unwrap_or_default();
            lines.extend(Some(plain(&body)).filter(|b| !b.is_empty()));
            Card { kind: "item".into(), title: first(item, "title").or_else(|| "(untitled)".into()), lines }
        })
        .collect();
    let title = first(channel, "title");
    let version = root.attr("version").map_or("1.0 (RDF)".to_string(), str::to_string);
    let view = View::cards(Vec::new()).summary(format!(
        "{}{}",
        if title.is_empty() { String::new() } else { format!("{title} · ") },
        util::counted(cards.len(), "item", "items")
    ));
    let view = facts(
        view,
        &[
            ("title", title),
            ("link", first(channel, "link")),
            ("description", plain(&channel.child_text("description").unwrap_or_default())),
            ("language", first(channel, "language")),
            ("generator", first(channel, "generator")),
            ("updated", when(&first(channel, "lastBuildDate").or_else(|| first(channel, "pubDate")))),
            ("RSS version", version),
            ("items", cards.len().to_string()),
        ],
    );
    Ok(with_cards(view, cards))
}

/// `a`, else `b` when `a` is empty.
trait OrElse {
    fn or_else(self, other: impl FnOnce() -> String) -> String;
}

impl OrElse for String {
    fn or_else(self, other: impl FnOnce() -> String) -> String {
        if self.is_empty() { other() } else { self }
    }
}

/// A view's facts over the cards' own view (its cap and its note).
fn with_cards(view: View, cards: Vec<Card>) -> View {
    let made = View::cards(cards);
    View { body: made.body, notes: made.notes, ..view }
}

/// An Atom link: the alternate one's target, else the first's.
fn atom_link(el: &El) -> String {
    el.all("link")
        .find(|l| matches!(l.attr("rel"), None | Some("alternate")))
        .or_else(|| el.child("link"))
        .and_then(|l| l.attr("href"))
        .unwrap_or_default()
        .to_string()
}

/// Atom: one card per entry.
fn atom(root: &El) -> Result<View, String> {
    rooted(root, &["feed"])?;
    let author = |el: &El| el.child("author").map(|a| first(a, "name")).unwrap_or_default();
    let cards: Vec<Card> = root
        .all("entry")
        .map(|entry| {
            let mut lines = Vec::new();
            line(&mut lines, "updated", &first(entry, "updated"));
            line(&mut lines, "published", &first(entry, "published"));
            line(&mut lines, "link", &atom_link(entry));
            line(&mut lines, "author", &author(entry));
            let categories: Vec<&str> = entry.all("category").filter_map(|c| c.attr("term")).collect();
            line(&mut lines, "categories", &categories.join(", "));
            for e in entry.all("link").filter(|l| l.attr("rel") == Some("enclosure")) {
                let size = e.attr("length").and_then(|l| l.parse::<u64>().ok()).filter(|l| *l > 0).map(util::size);
                let about: Vec<String> = [e.attr("type").map(str::to_string), size, e.attr("href").map(str::to_string)]
                    .into_iter()
                    .flatten()
                    .collect();
                line(&mut lines, "enclosure", &about.join(" · "));
            }
            let body = entry.child("summary").or_else(|| entry.child("content")).map(El::text).unwrap_or_default();
            lines.extend(Some(plain(&body)).filter(|b| !b.is_empty()));
            Card { kind: "entry".into(), title: plain(&first(entry, "title")).or_else(|| "(untitled)".into()), lines }
        })
        .collect();
    let title = plain(&first(root, "title"));
    let view = View::cards(Vec::new()).summary(format!(
        "{}{}",
        if title.is_empty() { String::new() } else { format!("{title} · ") },
        util::counted(cards.len(), "entry", "entries")
    ));
    let view = facts(
        view,
        &[
            ("title", title),
            ("link", atom_link(root)),
            ("subtitle", plain(&first(root, "subtitle"))),
            ("author", author(root)),
            ("language", root.attr("lang").unwrap_or_default().to_string()),
            ("generator", first(root, "generator")),
            ("updated", first(root, "updated")),
            ("entries", cards.len().to_string()),
        ],
    );
    Ok(with_cards(view, cards))
}

/// A JSON text member, or nothing.
fn js(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// JSON Feed: one card per item.
fn jsonfeed(v: &Value) -> Result<View, String> {
    if !js(v, "version").starts_with("https://jsonfeed.org/version/") {
        return Err("its version does not name JSON Feed".into());
    }
    let authors = |v: &Value| {
        let named = |a: &Value| Some(js(a, "name")).filter(|n| !n.is_empty());
        let many = v.get("authors").and_then(Value::as_array).map(|a| a.iter().filter_map(named).collect::<Vec<_>>());
        many.unwrap_or_else(|| v.get("author").and_then(named).into_iter().collect()).join(", ")
    };
    let items = v.get("items").and_then(Value::as_array).ok_or("no items in it")?;
    let cards: Vec<Card> = items
        .iter()
        .map(|item| {
            let mut lines = Vec::new();
            line(&mut lines, "date", &js(item, "date_published"));
            line(&mut lines, "modified", &js(item, "date_modified"));
            line(&mut lines, "link", &js(item, "url").or_else(|| js(item, "external_url")));
            line(&mut lines, "author", &authors(item));
            let tags: Vec<&str> =
                item.get("tags").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            line(&mut lines, "tags", &tags.join(", "));
            for a in item.get("attachments").and_then(Value::as_array).into_iter().flatten() {
                let size = a.get("size_in_bytes").and_then(Value::as_u64).map(util::size);
                let about: Vec<String> = [Some(js(a, "mime_type")), size, Some(js(a, "url"))]
                    .into_iter()
                    .flatten()
                    .filter(|s| !s.is_empty())
                    .collect();
                line(&mut lines, "attachment", &about.join(" · "));
            }
            let body = js(item, "summary").or_else(|| js(item, "content_text")).or_else(|| js(item, "content_html"));
            lines.extend(Some(plain(&body)).filter(|b| !b.is_empty()));
            let title = js(item, "title").or_else(|| js(item, "id")).or_else(|| "(untitled)".into());
            Card { kind: "item".into(), title, lines }
        })
        .collect();
    let title = js(v, "title");
    let view = View::cards(Vec::new()).summary(format!(
        "{}{}",
        if title.is_empty() { String::new() } else { format!("{title} · ") },
        util::counted(cards.len(), "item", "items")
    ));
    let view = facts(
        view,
        &[
            ("title", title),
            ("link", js(v, "home_page_url")),
            ("feed", js(v, "feed_url")),
            ("description", js(v, "description")),
            ("author", authors(v)),
            ("language", js(v, "language")),
            ("version", js(v, "version")),
            ("items", cards.len().to_string()),
        ],
    );
    Ok(with_cards(view, cards))
}

/// OPML: its outlines as a tree.
fn opml(root: &El) -> Result<View, String> {
    rooted(root, &["opml"])?;
    let body = root.child("body").ok_or("no body in it")?;
    // The parser stops nesting at the kit's depth, so this recursion does.
    fn outline(el: &El, depth: usize, nodes: &mut Vec<Node>, feeds: &mut usize) {
        for o in el.all("outline") {
            let label = o.attr("text").or_else(|| o.attr("title")).filter(|t| !t.is_empty()).unwrap_or("(no text)");
            let url = ["xmlUrl", "htmlUrl", "url", "_note"].iter().find_map(|k| o.attr(k)).unwrap_or_default();
            *feeds += usize::from(o.attr("xmlUrl").is_some());
            let value: Vec<&str> =
                [o.attr("type").unwrap_or_default(), url].into_iter().filter(|s| !s.is_empty()).collect();
            nodes.push(Node::new(depth, label, value.join(" · ")));
            outline(o, depth + 1, nodes, feeds);
        }
    }
    let (mut nodes, mut feeds) = (Vec::new(), 0usize);
    outline(body, 0, &mut nodes, &mut feeds);
    if nodes.is_empty() {
        return Err("no outline in it".into());
    }
    let head = root.child("head");
    let of = |k: &str| head.map(|h| first(h, k)).unwrap_or_default();
    let total = nodes.len();
    let view = View::tree(nodes).summary(format!(
        "{} · {}",
        util::counted(total, "outline", "outlines"),
        util::counted(feeds, "feed", "feeds")
    ));
    Ok(facts(
        view,
        &[
            ("title", of("title")),
            ("created", of("dateCreated")),
            ("modified", of("dateModified")),
            ("owner", of("ownerName")),
            ("OPML version", root.attr("version").unwrap_or_default().to_string()),
            ("outlines", total.to_string()),
            ("feeds", feeds.to_string()),
        ],
    ))
}

/// A table of `rows` under `cols`, without the columns no row fills
/// (those in `keep` stay: an empty translation column says something).
fn table(cols: &[&str], keep: &[&str], rows: Vec<Vec<String>>) -> View {
    let used: Vec<usize> = (0..cols.len())
        .filter(|i| keep.contains(&cols[*i]) || rows.iter().any(|r| r.get(*i).is_some_and(|c| !c.is_empty())))
        .collect();
    let total = rows.len();
    let rows = rows
        .into_iter()
        .take(ROW_CAP)
        .map(|mut r| used.iter().map(|i| r.get_mut(*i).map(std::mem::take).unwrap_or_default()).collect())
        .collect();
    View::table(used.iter().map(|i| cols[*i].to_string()).collect(), rows, total)
}

/// A sitemap's URLs, or an index's sitemaps.
fn sitemap(root: &El) -> Result<View, String> {
    rooted(root, &["urlset", "sitemapindex"])?;
    let index = root.local() == "sitemapindex";
    let rows: Vec<Vec<String>> = root
        .all(if index { "sitemap" } else { "url" })
        .map(|u| {
            let extras: Vec<String> =
                [("image", "image", "images"), ("video", "video", "videos"), ("news", "news item", "news items")]
                    .iter()
                    .map(|(name, one, many)| (u.all(name).count(), one, many))
                    .chain([(u.all("link").count(), &"alternate", &"alternates")])
                    .filter(|(n, ..)| *n > 0)
                    .map(|(n, one, many)| util::counted(n, one, many))
                    .collect();
            vec![first(u, "loc"), first(u, "lastmod"), first(u, "changefreq"), first(u, "priority"), extras.join(", ")]
        })
        .collect();
    if rows.is_empty() {
        return Err(format!("no <{}> in it", if index { "sitemap" } else { "url" }));
    }
    let n = rows.len();
    let what = if index { util::counted(n, "sitemap", "sitemaps") } else { util::counted(n, "URL", "URLs") };
    Ok(table(&["loc", "lastmod", "changefreq", "priority", "extras"], &["loc"], rows)
        .summary(what)
        .meta("kind", if index { "sitemap index" } else { "URL set" })
        .meta(if index { "sitemaps" } else { "URLs" }, n.to_string()))
}

/// Translation counts, said the same for every catalog.
#[derive(Default)]
struct Tally {
    translated: usize,
    untranslated: usize,
    review: usize,
}

impl Tally {
    fn total(&self) -> usize {
        self.translated + self.untranslated + self.review
    }

    /// The summary and the facts of a catalog of `unit`s; `review` is the
    /// word for the ones not final (`fuzzy`, `needs review`, `unfinished`).
    fn onto(&self, view: View, one: &str, many: &str, review: &str) -> View {
        let mut words = vec![util::counted(self.total(), one, many), format!("{} translated", self.translated)];
        if self.review > 0 {
            words.push(format!("{} {review}", self.review));
        }
        words.push(format!("{} untranslated", self.untranslated));
        let view = view
            .summary(words.join(" · "))
            .meta(many, self.total().to_string())
            .meta("translated", self.translated.to_string());
        let view = if self.review > 0 { view.meta(review, self.review.to_string()) } else { view };
        view.meta("untranslated", self.untranslated.to_string())
    }
}

/// XLIFF 1.2 and 2.0: one row per unit.
fn xliff(root: &El) -> Result<View, String> {
    rooted(root, &["xliff"])?;
    // Units sit under groups, at any depth the parser followed.
    fn units<'a>(el: &'a El, out: &mut Vec<&'a El>) {
        for e in el.els() {
            match e.local() {
                "trans-unit" | "unit" => out.push(e),
                _ => units(e, out),
            }
        }
    }
    let files: Vec<&El> = root.all("file").collect();
    let (mut rows, mut tally) = (Vec::new(), Tally::default());
    for file in &files {
        let name = file.attr("original").or_else(|| file.attr("id")).unwrap_or_default();
        let mut found = Vec::new();
        units(file, &mut found);
        for u in found {
            let (source, target, state, note);
            if u.local() == "unit" {
                let segments: Vec<&El> = u.all("segment").collect();
                let joined = |name: &str| {
                    let parts: Vec<String> =
                        segments.iter().map(|s| first(s, name)).filter(|t| !t.is_empty()).collect();
                    parts.join(" ")
                };
                (source, target) = (joined("source"), joined("target"));
                state = segments.iter().find_map(|s| s.attr("state")).unwrap_or_default().to_string();
                note =
                    u.child("notes").map(|n| n.all("note").map(|n| squash(&n.text())).collect::<Vec<_>>().join(" · "));
            } else {
                (source, target) = (first(u, "source"), first(u, "target"));
                let said = u.child("target").and_then(|t| t.attr("state"));
                state = said.or((u.attr("approved") == Some("yes")).then_some("approved")).unwrap_or_default().into();
                note = Some(u.all("note").map(|n| squash(&n.text())).collect::<Vec<_>>().join(" · "));
            }
            let state = match (target.is_empty(), state.as_str()) {
                (true, _) => "untranslated".to_string(),
                (false, "") => "translated".to_string(),
                (false, s) => s.to_string(),
            };
            if target.is_empty() {
                tally.untranslated += 1;
            } else if state.starts_with("needs") || matches!(state.as_str(), "new" | "initial") {
                tally.review += 1;
            } else {
                tally.translated += 1;
            }
            let id = u.attr("id").or_else(|| u.attr("resname")).unwrap_or_default().to_string();
            rows.push(vec![name.to_string(), id, source, target, state, note.unwrap_or_default()]);
        }
    }
    if rows.is_empty() {
        return Err("no trans-unit in it".into());
    }
    let cols = ["file", "id", "source", "translation", "state", "note"];
    // One file needs no column of its own name.
    let view = if files.len() > 1 {
        table(&cols, &["source", "translation"], rows)
    } else {
        table(&cols[1..], &["source", "translation"], rows.into_iter().map(|mut r| r.split_off(1)).collect())
    };
    let lang = |a: &str, b: &str| {
        root.attr(a).or_else(|| files.iter().find_map(|f| f.attr(b))).unwrap_or_default().to_string()
    };
    let view = tally.onto(view, "unit", "units", "needs review");
    Ok(facts(
        view,
        &[
            ("XLIFF version", root.attr("version").unwrap_or_default().to_string()),
            ("source language", lang("srcLang", "source-language")),
            ("target language", lang("trgLang", "target-language")),
            ("files", files.len().to_string()),
        ],
    ))
}

/// TMX: one row per translation unit, one column per language.
fn tmx(root: &El) -> Result<View, String> {
    rooted(root, &["tmx"])?;
    let body = root.child("body").ok_or("no body in it")?;
    let mut langs: Vec<String> = Vec::new();
    let mut units: Vec<Vec<(usize, String)>> = Vec::new();
    for tu in body.all("tu") {
        let mut cells = Vec::new();
        for tuv in tu.all("tuv") {
            let lang = tuv.attr("xml:lang").or_else(|| tuv.attr("lang")).unwrap_or("?");
            let at = langs.iter().position(|l| l == lang).unwrap_or_else(|| {
                langs.push(lang.to_string());
                langs.len() - 1
            });
            cells.push((at, first(tuv, "seg")));
        }
        units.push(cells);
    }
    if units.is_empty() {
        return Err("no tu in it".into());
    }
    let shown = langs.len().min(LANG_CAP);
    let total = units.len();
    let rows: Vec<Vec<String>> = units
        .into_iter()
        .take(ROW_CAP)
        .map(|cells| {
            let mut row = vec![String::new(); shown];
            for (at, seg) in cells {
                if let Some(c) = row.get_mut(at) {
                    *c = seg;
                }
            }
            row
        })
        .collect();
    let head = root.child("header");
    let of = |k: &str| head.and_then(|h| h.attr(k)).unwrap_or_default().to_string();
    let view = View::table(langs[..shown].to_vec(), rows, total).summary(format!(
        "{} · {}",
        util::counted(total, "unit", "units"),
        util::counted(langs.len(), "language", "languages")
    ));
    let view = if langs.len() > shown {
        view.note(format!("{} languages: the first {shown} are shown", langs.len()))
    } else {
        view
    };
    Ok(facts(
        view,
        &[
            ("units", total.to_string()),
            ("languages", langs.join(", ")),
            ("source language", of("srclang")),
            ("admin language", of("adminlang")),
            ("created with", squash(&format!("{} {}", of("creationtool"), of("creationtoolversion")))),
            ("data type", of("datatype")),
            ("segmentation", of("segtype")),
            ("TMX version", root.attr("version").unwrap_or_default().to_string()),
        ],
    ))
}

/// A Qt Linguist source: one row per message.
fn qtts(root: &El) -> Result<View, String> {
    rooted(root, &["TS"])?;
    let (mut rows, mut tally, mut gone) = (Vec::new(), Tally::default(), 0usize);
    for context in root.all("context") {
        let name = first(context, "name");
        for m in context.all("message") {
            let tr = m.child("translation");
            let forms: Vec<String> =
                tr.map(|t| t.all("numerusform").map(|f| cell(f.text().trim())).collect()).unwrap_or_default();
            let translation =
                if forms.is_empty() { tr.map(|t| cell(&t.text())).unwrap_or_default() } else { forms.join(" | ") };
            let state = match tr.and_then(|t| t.attr("type")) {
                Some(s @ ("obsolete" | "vanished")) => {
                    gone += 1;
                    s
                }
                Some("unfinished") if translation.is_empty() => {
                    tally.untranslated += 1;
                    "unfinished"
                }
                Some("unfinished") => {
                    tally.review += 1;
                    "unfinished"
                }
                _ if translation.is_empty() => {
                    tally.untranslated += 1;
                    "untranslated"
                }
                _ => {
                    tally.translated += 1;
                    "finished"
                }
            };
            let comment: Vec<String> = ["comment", "extracomment", "translatorcomment"]
                .iter()
                .map(|c| first(m, c))
                .filter(|c| !c.is_empty())
                .collect();
            let location: Vec<String> = m
                .all("location")
                .map(|l| format!("{}:{}", l.attr("filename").unwrap_or_default(), l.attr("line").unwrap_or_default()))
                .collect();
            let source = m.child("source").map(|s| cell(&s.text())).unwrap_or_default();
            rows.push(vec![
                name.clone(),
                source,
                translation,
                state.to_string(),
                comment.join(" · "),
                location.join(", "),
            ]);
        }
    }
    if rows.is_empty() {
        return Err("no message in it".into());
    }
    let view =
        table(&["context", "source", "translation", "state", "comment", "location"], &["source", "translation"], rows);
    let view = tally.onto(view, "message", "messages", "unfinished");
    Ok(facts(
        view,
        &[
            ("obsolete", if gone > 0 { gone.to_string() } else { String::new() }),
            ("language", root.attr("language").unwrap_or_default().to_string()),
            ("source language", root.attr("sourcelanguage").unwrap_or_default().to_string()),
            ("TS version", root.attr("version").unwrap_or_default().to_string()),
            ("contexts", root.all("context").count().to_string()),
        ],
    ))
}

/// .NET resources: one row per `data`.
fn resx(root: &El) -> Result<View, String> {
    rooted(root, &["root"])?;
    let rows: Vec<Vec<String>> = root
        .all("data")
        .map(|d| {
            let kind = match (d.attr("type"), d.attr("mimetype")) {
                (Some(t), _) if t.contains("ResXFileRef") => "file reference".to_string(),
                (Some(t), _) => t.split(',').next().unwrap_or(t).trim().to_string(),
                (None, Some(m)) => format!("binary ({m})"),
                (None, None) => "string".to_string(),
            };
            vec![
                d.attr("name").unwrap_or_default().to_string(),
                d.child("value").map(|v| cell(v.text().trim())).unwrap_or_default(),
                first(d, "comment"),
                kind,
            ]
        })
        .collect();
    if rows.is_empty() {
        return Err("no data in it".into());
    }
    let strings = rows.iter().filter(|r| r[3] == "string").count();
    let n = rows.len();
    let header = |name: &str| {
        root.all("resheader").find(|h| h.attr("name") == Some(name)).map(|h| first(h, "value")).unwrap_or_default()
    };
    let view = table(&["name", "value", "comment", "type"], &["name", "value"], rows)
        .summary(format!(
            "{} · {}",
            util::counted(n, "resource", "resources"),
            util::counted(strings, "string", "strings")
        ))
        .meta("resources", n.to_string())
        .meta("strings", strings.to_string());
    Ok(facts(view, &[("resource version", header("version")), ("MIME type", header("resmimetype"))]))
}

/// An Android string as it is shown on screen: its escapes decoded, its
/// wrapping quotes dropped.
fn android_text(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(s);
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
            }
            Some(c) => out.push(c),
            None => {}
        }
    }
    cell(&out)
}

/// Android string resources: strings, plurals and arrays, one row each.
fn android(root: &El) -> Result<View, String> {
    rooted(root, &["resources"])?;
    let (mut rows, mut counts) = (Vec::new(), [0usize; 3]);
    for el in root.els() {
        let name = el.attr("name").unwrap_or_default().to_string();
        let fixed = if el.attr("translatable") == Some("false") { " · not translatable" } else { "" };
        match el.local() {
            "string" => {
                counts[0] += 1;
                rows.push(vec![name, android_text(&el.text()), format!("string{fixed}")]);
            }
            "plurals" => {
                counts[1] += 1;
                for item in el.all("item") {
                    let quantity = item.attr("quantity").unwrap_or("?");
                    rows.push(vec![name.clone(), android_text(&item.text()), format!("plural: {quantity}{fixed}")]);
                }
            }
            "string-array" => {
                counts[2] += 1;
                for (i, item) in el.all("item").enumerate() {
                    rows.push(vec![name.clone(), android_text(&item.text()), format!("array [{i}]{fixed}")]);
                }
            }
            _ => {}
        }
    }
    if rows.is_empty() {
        return Err("no string in it".into());
    }
    let mut words = vec![util::counted(counts[0], "string", "strings")];
    words.extend((counts[1] > 0).then(|| util::counted(counts[1], "plural", "plurals")));
    words.extend((counts[2] > 0).then(|| util::counted(counts[2], "array", "arrays")));
    let fixed = rows.iter().filter(|r| r[2].ends_with("not translatable")).count();
    let view = table(&["name", "value", "kind"], &["name", "value"], rows)
        .summary(words.join(" · "))
        .meta("strings", counts[0].to_string())
        .meta("plurals", counts[1].to_string())
        .meta("arrays", counts[2].to_string());
    Ok(if fixed > 0 { view.meta("not translatable", fixed.to_string()) } else { view })
}

/// An HTTP archive: one row per request.
fn har(v: &Value) -> Result<View, String> {
    let log = v.get("log").ok_or("no log in it")?;
    let entries = log.get("entries").and_then(Value::as_array).ok_or("no entries in its log")?;
    let (mut bytes, mut millis, mut classes) = (0u64, 0f64, [0usize; 6]);
    let rows: Vec<Vec<String>> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let (req, res) = (&e["request"], &e["response"]);
            let status = res.get("status").and_then(Value::as_u64).unwrap_or(0);
            classes[(status / 100).min(5) as usize] += 1;
            let size =
                [res.pointer("/content/size"), res.get("bodySize")].into_iter().find_map(|s| s.and_then(Value::as_u64));
            bytes = bytes.saturating_add(size.unwrap_or(0));
            let time = e.get("time").and_then(Value::as_f64).filter(|t| t.is_finite() && *t >= 0.0);
            millis += time.unwrap_or(0.0);
            // Only the rows the table keeps are made; the totals read all.
            if i >= ROW_CAP {
                return Vec::new();
            }
            let mime = res.pointer("/content/mimeType").and_then(Value::as_str).unwrap_or_default();
            vec![
                js(e, "startedDateTime"),
                js(req, "method"),
                if status == 0 { String::new() } else { status.to_string() },
                js(req, "url"),
                mime.split(';').next().unwrap_or(mime).trim().to_string(),
                size.map(util::size).unwrap_or_default(),
                time.map(|t| format!("{t:.0} ms")).unwrap_or_default(),
            ]
        })
        .collect();
    let n = rows.len();
    let cols = ["started", "method", "status", "URL", "type", "size", "time"];
    let view = View::table(cols.iter().map(|c| c.to_string()).collect(), rows, n).summary(format!(
        "{} · {}",
        util::counted(n, "request", "requests"),
        util::size(bytes)
    ));
    let tool =
        |k: &str| log.get(k).map(|c| squash(&format!("{} {}", js(c, "name"), js(c, "version")))).unwrap_or_default();
    let pages = log.get("pages").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let titles: Vec<String> = pages.iter().take(5).map(|p| js(p, "title")).filter(|t| !t.is_empty()).collect();
    let by_class: Vec<String> = ["no status", "1xx", "2xx", "3xx", "4xx", "5xx"]
        .iter()
        .zip(classes)
        .filter(|(_, n)| *n > 0)
        .map(|(name, n)| format!("{name}: {n}"))
        .collect();
    let started = |e: Option<&Value>| e.map(|e| js(e, "startedDateTime")).unwrap_or_default();
    Ok(facts(
        view,
        &[
            ("HAR version", js(log, "version")),
            ("creator", tool("creator")),
            ("browser", tool("browser")),
            ("pages", if pages.is_empty() { String::new() } else { pages.len().to_string() }),
            ("page titles", titles.join(" · ")),
            ("requests", n.to_string()),
            ("responses", by_class.join(", ")),
            ("bytes", util::size(bytes)),
            ("time in requests", format!("{millis:.0} ms")),
            ("first request", started(entries.first())),
            ("last request", started(entries.last())),
        ],
    ))
}

/// A Flutter ARB catalog: one row per message.
fn arb(v: &Value) -> Result<View, String> {
    let map = v.as_object().ok_or("its root is no object")?;
    let rows: Vec<Vec<String>> = map
        .iter()
        .filter(|(k, _)| !k.starts_with('@'))
        .map(|(k, message)| {
            let about = map.get(&format!("@{k}"));
            let placeholders: Vec<&str> = about
                .and_then(|a| a.get("placeholders"))
                .and_then(Value::as_object)
                .map(|p| p.keys().map(String::as_str).collect())
                .unwrap_or_default();
            let message = message.as_str().map(cell).unwrap_or_else(|| message.to_string());
            vec![k.clone(), message, about.map(|a| js(a, "description")).unwrap_or_default(), placeholders.join(", ")]
        })
        .collect();
    if rows.is_empty() {
        return Err("no message in it".into());
    }
    let n = rows.len();
    let view = table(&["key", "message", "description", "placeholders"], &["key", "message"], rows)
        .summary(format!(
            "{}{}",
            Some(js(v, "@@locale")).filter(|l| !l.is_empty()).map(|l| format!("{l} · ")).unwrap_or_default(),
            util::counted(n, "message", "messages")
        ))
        .meta("messages", n.to_string());
    Ok(facts(
        view,
        &[("locale", js(v, "@@locale")), ("last modified", js(v, "@@last_modified")), ("context", js(v, "@@context"))],
    ))
}

/// What an Apple `.strings` text holds: its pairs (key, value, the
/// comment before them), and whether all of it was pairs and comments.
struct Strings {
    pairs: Vec<[String; 3]>,
    clean: bool,
}

/// Parse `"key" = "value";` statements; `bare` allows the old unquoted
/// keys. The parse stops at the first thing that is neither.
fn strings(text: &str, bare: bool) -> Strings {
    let b = text.as_bytes();
    let mut out = Strings { pairs: Vec::new(), clean: false };
    let mut comment = String::new();
    let mut i = 0usize;
    let space = |i: &mut usize| {
        while b.get(*i).is_some_and(|c| c.is_ascii_whitespace()) {
            *i += 1;
        }
    };
    // A quoted string from its opening quote: the text, and where it ends.
    let quoted = |at: usize| -> Option<(String, usize)> {
        let mut s = String::new();
        let mut chars = text.get(at + 1..)?.char_indices();
        while let Some((n, c)) = chars.next() {
            match c {
                '"' => return Some((s, at + 1 + n + 1)),
                '\\' => match chars.next()?.1 {
                    'n' => s.push('\n'),
                    't' => s.push('\t'),
                    'r' => s.push('\r'),
                    'U' | 'u' => {
                        let hex: String = chars.by_ref().take(4).map(|(_, c)| c).collect();
                        s.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
                    }
                    other => s.push(other),
                },
                c => s.push(c),
            }
        }
        None
    };
    loop {
        space(&mut i);
        let rest = &text[i..];
        if rest.is_empty() {
            out.clean = true;
            return out;
        }
        if let Some(body) = rest.strip_prefix("/*") {
            let Some(end) = body.find("*/") else { return out };
            comment = squash(&body[..end]);
            i += end + 4;
            continue;
        }
        if let Some(body) = rest.strip_prefix("//") {
            let end = body.find('\n').unwrap_or(body.len());
            comment = body[..end].trim().to_string();
            i += end + 2;
            continue;
        }
        let key = if b[i] == b'"' {
            let Some((key, end)) = quoted(i) else { return out };
            i = end;
            key
        } else {
            let n = rest.bytes().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-')).count();
            if !bare || n == 0 {
                return out;
            }
            i += n;
            rest[..n].to_string()
        };
        space(&mut i);
        if b.get(i) != Some(&b'=') {
            return out;
        }
        i += 1;
        space(&mut i);
        let Some((value, end)) = (b.get(i) == Some(&b'"')).then(|| quoted(i)).flatten() else { return out };
        i = end;
        space(&mut i);
        if b.get(i) != Some(&b';') {
            return out;
        }
        i += 1;
        out.pairs.push([key, value, std::mem::take(&mut comment)]);
    }
}

/// Apple strings: one row per pair.
fn applestrings(input: &Input) -> Result<View, String> {
    if input.head.starts_with(b"bplist00") {
        return Err("a binary property list, not a text of pairs".into());
    }
    let (text, encoding) = util::decode(input.head);
    let parsed = strings(&text, true);
    if parsed.pairs.is_empty() {
        return Err("no \"key\" = \"value\"; pair in it".into());
    }
    let n = parsed.pairs.len();
    let rows = parsed.pairs.into_iter().map(|[k, v, c]| vec![cell(&k), cell(&v), c]).collect();
    let view = table(&["key", "value", "comment"], &["key", "value"], rows)
        .summary(util::counted(n, "string", "strings"))
        .meta("strings", n.to_string())
        .meta("encoding", encoding);
    Ok(if parsed.clean || !input.whole() {
        view
    } else {
        view.note(format!("the text after string {n} is no pair: the table stops there"))
    })
}

/// One gettext message.
#[derive(Default)]
struct Msg {
    context: String,
    id: String,
    plural: String,
    strs: Vec<String>,
    fuzzy: bool,
    note: String,
    obsolete: bool,
    /// Which string a continuation line joins: 1 context, 2 id, 3 plural,
    /// 4 the last translation; 0 none yet.
    slot: u8,
}

/// A PO string's content: between its quotes, C escapes decoded.
fn po_string(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix('"').unwrap_or(s);
    let s = s.strip_suffix('"').unwrap_or(s);
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

/// Whether a text opens as a PO file does: after comments, a `msgid`
/// string, then its `msgstr`.
fn po_lead(text: &str) -> bool {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    let mut next = lines.next();
    if next.is_some_and(|l| l.starts_with("msgctxt \"")) {
        next = lines.find(|l| !l.starts_with('"'));
    }
    if !next.is_some_and(|l| l.starts_with("msgid \"")) {
        return false;
    }
    lines.find(|l| !l.starts_with('"')).is_some_and(|l| l.starts_with("msgstr") || l.starts_with("msgid_plural \""))
}

/// The messages of a PO text, in order (the header entry too).
fn po_messages(text: &str) -> Vec<Msg> {
    let mut out: Vec<Msg> = Vec::new();
    let mut cur = Msg::default();
    let flush = |cur: &mut Msg, out: &mut Vec<Msg>| {
        let done = std::mem::take(cur);
        if done.slot >= 2 {
            out.push(done);
        }
    };
    for raw in text.lines() {
        let mut l = raw.trim();
        if l.is_empty() {
            flush(&mut cur, &mut out);
            continue;
        }
        let obsolete = l.starts_with("#~");
        if obsolete {
            l = l[2..].trim_start();
        } else if let Some(rest) = l.strip_prefix('#') {
            // A comment after a translation opens the next message.
            if cur.slot == 4 {
                flush(&mut cur, &mut out);
            }
            if let Some(flags) = rest.strip_prefix(',') {
                cur.fuzzy |= flags.split(',').any(|f| f.trim() == "fuzzy");
            } else if let Some(note) = rest.strip_prefix('.') {
                cur.note = squash(&format!("{} {note}", cur.note));
            }
            continue;
        }
        let (word, rest) = l.split_at(l.find(['"', ' ', '\t']).unwrap_or(l.len()));
        if matches!(word, "msgctxt" | "msgid") && cur.slot == 4 {
            flush(&mut cur, &mut out);
        }
        let value = po_string(rest);
        match word {
            "msgctxt" => (cur.slot, cur.context) = (1, value),
            "msgid" => (cur.slot, cur.id) = (2, value),
            "msgid_plural" => (cur.slot, cur.plural) = (3, value),
            w if w.starts_with("msgstr") => {
                cur.slot = 4;
                cur.strs.push(value);
            }
            "" if l.starts_with('"') => match cur.slot {
                1 => cur.context.push_str(&value),
                2 => cur.id.push_str(&value),
                3 => cur.plural.push_str(&value),
                4 => cur.strs.last_mut().map(|s| s.push_str(&value)).unwrap_or_default(),
                _ => {}
            },
            _ => continue,
        }
        cur.obsolete |= obsolete;
    }
    flush(&mut cur, &mut out);
    out
}

/// A catalog's header entry: the facts to show, and its charset. The
/// translator's own line (a person's address) is left out.
fn po_header(mut view: View, header: &str) -> (View, String) {
    let mut charset = String::new();
    for l in header.lines() {
        let Some((k, v)) = l.split_once(':') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if k.eq_ignore_ascii_case("Content-Type") {
            charset = v.split("charset=").nth(1).unwrap_or_default().trim().to_string();
        }
        let shown = [
            "Project-Id-Version",
            "POT-Creation-Date",
            "PO-Revision-Date",
            "Language-Team",
            "Language",
            "Content-Type",
            "Plural-Forms",
        ];
        if let Some(name) = shown.iter().find(|s| s.eq_ignore_ascii_case(k)).filter(|_| !v.is_empty()) {
            // A team's line may end in its list's address: the name stays.
            let v = if *name == "Language-Team" { v.split('<').next().unwrap_or(v).trim() } else { v };
            view = view.meta(*name, v);
        }
    }
    (view, charset)
}

/// Whether a charset's bytes are read right as UTF-8 or Latin-1.
fn charset_read(charset: &str) -> bool {
    let c = charset.to_ascii_lowercase();
    c.is_empty() || matches!(c.as_str(), "utf-8" | "utf8" | "us-ascii" | "ascii" | "iso-8859-1" | "latin1" | "charset")
}

/// A gettext PO or POT file: one row per message.
fn gettext(input: &Input) -> Result<View, String> {
    let (text, encoding) = util::decode(input.head);
    let messages = po_messages(&text);
    let header = messages.iter().find(|m| m.id.is_empty() && m.context.is_empty() && !m.obsolete);
    let header = header.and_then(|m| m.strs.first()).cloned().unwrap_or_default();
    let (mut rows, mut tally, mut obsolete) = (Vec::new(), Tally::default(), 0usize);
    for m in messages.iter().filter(|m| !(m.id.is_empty() && m.context.is_empty())) {
        let state = if m.obsolete {
            obsolete += 1;
            "obsolete"
        } else if m.strs.iter().all(String::is_empty) {
            tally.untranslated += 1;
            "untranslated"
        } else if m.fuzzy {
            tally.review += 1;
            "fuzzy"
        } else {
            tally.translated += 1;
            "translated"
        };
        let source = if m.plural.is_empty() { cell(&m.id) } else { format!("{} | {}", cell(&m.id), cell(&m.plural)) };
        let translation: Vec<String> = m.strs.iter().map(|s| cell(s)).collect();
        rows.push(vec![cell(&m.context), source, translation.join(" | "), state.to_string(), m.note.clone()]);
    }
    if rows.is_empty() {
        return Err("no msgid in it".into());
    }
    let view = table(&["context", "source", "translation", "state", "note"], &["source", "translation", "state"], rows);
    let view = tally.onto(view, "message", "messages", "fuzzy");
    let view = if obsolete > 0 { view.meta("obsolete", obsolete.to_string()) } else { view };
    let (view, charset) = po_header(view, &header);
    let view = view.meta("encoding", encoding);
    Ok(if encoding == "8-bit" && !charset_read(&charset) {
        view.note(format!("its charset is {charset}: read as Latin-1, so letters outside ASCII may be wrong"))
    } else {
        view
    })
}

/// A compiled catalog's header fields.
struct MoHeader {
    big: bool,
    revision: u32,
    count: u32,
    originals: u32,
    translations: u32,
    hash_size: u32,
}

fn mo_header(head: &[u8]) -> Option<MoHeader> {
    let big = match head.get(..4)? {
        b"\xde\x12\x04\x95" => false,
        b"\x95\x04\x12\xde" => true,
        _ => return None,
    };
    let mut r = crate::dkit::Rd::at(head, 4);
    let mut word = || r.uint(4, big).map(|v| v as u32);
    Some(MoHeader {
        big,
        revision: word()?,
        count: word()?,
        originals: word()?,
        translations: word()?,
        hash_size: word()?,
    })
}

/// A compiled gettext catalog: its string table, decoded.
fn mo(input: &Input) -> Result<View, String> {
    let h = mo_header(input.head).ok_or("not a gettext catalog: its header is missing")?;
    if h.revision >> 16 > 1 {
        return Err(format!("its revision {}.{} is not one this reads", h.revision >> 16, h.revision & 0xffff));
    }
    // Entry `i` of the table at `table`: its bytes, when they are in hand.
    let entry = |table: u32, i: u32| -> Option<&[u8]> {
        let mut r = crate::dkit::Rd::new(input.at(u64::from(table) + u64::from(i) * 8, 8)?);
        let (len, off) = (r.uint(4, h.big)?, r.uint(4, h.big)?);
        input.at(off, usize::try_from(len).ok()?)
    };
    let mut view = View::default();
    let mut charset = String::new();
    // The table is sorted: the header entry (an empty original) is first.
    let headed = h.count > 0 && entry(h.originals, 0).is_some_and(<[u8]>::is_empty);
    if headed && let Some(b) = entry(h.translations, 0) {
        (view, charset) = po_header(view, &String::from_utf8_lossy(b));
    }
    let utf8 = charset.is_empty() || charset.to_ascii_lowercase().replace('-', "") == "utf8";
    let read = |b: &[u8]| -> String {
        if utf8 { String::from_utf8_lossy(b).into_owned() } else { b.iter().map(|c| *c as char).collect() }
    };
    let total = (h.count - u32::from(headed)) as usize;
    let (mut rows, mut missing) = (Vec::new(), false);
    for i in u32::from(headed)..h.count {
        if rows.len() >= ROW_CAP {
            break;
        }
        let (Some(original), Some(translation)) = (entry(h.originals, i), entry(h.translations, i)) else {
            missing = true;
            break;
        };
        // A context comes before EOT; plural forms are parted by NUL.
        let original = read(original);
        let (context, id) = original.split_once('\u{4}').unwrap_or(("", &original));
        let forms = |s: &str| s.split('\0').map(cell).collect::<Vec<_>>().join(" | ");
        rows.push(vec![cell(context), forms(id), forms(&read(translation))]);
    }
    let kept = rows.len();
    let made = table(&["context", "source", "translation"], &["source", "translation"], rows);
    let Body::Table { columns, rows, .. } = made.body else { unreachable!("a table was made") };
    let made = View::table(columns, rows, if missing { kept } else { total });
    view.body = made.body;
    view.notes = made.notes;
    let mut view = view
        .summary(util::counted(total, "message", "messages"))
        .meta("messages", total.to_string())
        .meta("byte order", if h.big { "big-endian" } else { "little-endian" })
        .meta("revision", format!("{}.{}", h.revision >> 16, h.revision & 0xffff))
        .meta("hash table", if h.hash_size == 0 { "none".to_string() } else { format!("{} slots", h.hash_size) });
    if missing {
        view = view.note(format!("its string table points past what is read: {kept} of {total} messages are shown"));
    }
    if !utf8 && !charset_read(&charset) {
        view = view.note(format!("its charset is {charset}: read as Latin-1, so letters outside ASCII may be wrong"));
    }
    Ok(view)
}

use crate::schema::Body;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_name;

    fn id(bytes: &[u8], name: &str) -> &'static str {
        detect_name(bytes, name).format.id
    }

    fn open(id: &str, bytes: &[u8]) -> View {
        view(id, &Input::of("x", bytes)).unwrap().unwrap()
    }

    fn rows(v: &View) -> (&[String], &[Vec<String>], usize) {
        let Body::Table { columns, rows, total, .. } = &v.body else { panic!("{:?}", v.body) };
        (columns, rows, *total)
    }

    fn cards(v: &View) -> &[Card] {
        let Body::Cards { cards } = &v.body else { panic!("{:?}", v.body) };
        cards
    }

    fn meta<'a>(v: &'a View, k: &str) -> &'a str {
        v.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or_else(|| panic!("no {k}"))
    }

    const RSS: &str = r#"<?xml version="1.0"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:atom="http://www.w3.org/2005/Atom">
<channel><atom:link href="https://example.org/feed" rel="self"/><title>News</title><link>https://example.org/</link>
<description>All the &lt;b&gt;news&lt;/b&gt;</description><language>en</language>
<item><title>First</title><link>https://example.org/1</link><pubDate>Tue, 03 Jun 2008 11:05:30 +0200</pubDate>
<category>a</category><category>b</category><itunes:duration>12:30</itunes:duration>
<enclosure url="https://example.org/1.mp3" length="2048" type="audio/mpeg"/>
<description><![CDATA[<p>Hello &amp; <a href="x">welcome</a></p>]]></description></item>
<item><description>No title</description></item></channel></rss>"#;

    #[test]
    fn an_rss_feed_is_its_items_as_cards() {
        assert_eq!(id(RSS.as_bytes(), "feed.rss"), "rss");
        assert_eq!(id(RSS.as_bytes(), "feed.xml"), "rss");
        // Without its declaration it is still a feed.
        assert_eq!(id(&RSS.as_bytes()[RSS.find("<rss").unwrap()..], "feed.txt"), "rss");
        let v = open("rss", RSS.as_bytes());
        let c = cards(&v);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].title, "First");
        assert_eq!(
            c[0].lines,
            [
                "date: Tue, 03 Jun 2008 11:05:30 +0200 (2008-06-03 09:05:30 UTC)",
                "link: https://example.org/1",
                "categories: a, b",
                "duration: 12:30",
                "enclosure: audio/mpeg · 2.0 KB · https://example.org/1.mp3",
                "Hello & welcome",
            ]
        );
        assert_eq!(c[1].title, "(untitled)");
        assert_eq!(v.summary, "News · 2 items");
        assert_eq!(meta(&v, "link"), "https://example.org/");
        assert_eq!(meta(&v, "description"), "All the news");
        // RSS 1.0 is RDF in its own namespace; plain RDF is not a feed.
        let rdf = r#"<?xml version="1.0"?><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
            xmlns="http://purl.org/rss/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/"><channel><title>T</title></channel>
            <item><title>One</title><link>https://example.org/a</link><dc:date>2020-01-02</dc:date></item></rdf:RDF>"#;
        assert_eq!(id(rdf.as_bytes(), "a.rdf"), "rss");
        let v = open("rss", rdf.as_bytes());
        assert_eq!(cards(&v)[0].lines, ["date: 2020-01-02", "link: https://example.org/a"]);
        let plain = r#"<?xml version="1.0"?><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/>"#;
        assert_eq!(id(plain.as_bytes(), "a.rdf"), "xml");
        assert!(view("rss", &Input::of("x", b"<html/>")).unwrap().is_err());
    }

    #[test]
    fn an_atom_feed_is_its_entries_as_cards() {
        let atom = r#"<?xml version="1.0" encoding="utf-8"?><feed xmlns="http://www.w3.org/2005/Atom" xml:lang="en">
<title>Blog</title><link rel="self" href="https://example.org/atom"/><link href="https://example.org/"/>
<updated>2024-05-01T10:00:00Z</updated><author><name>Ada</name></author>
<entry><title type="html">A &lt;i&gt;post&lt;/i&gt;</title><link rel="alternate" href="https://example.org/p"/>
<updated>2024-05-01T10:00:00Z</updated><category term="rust"/><summary>Short words</summary></entry></feed>"#;
        assert_eq!(id(atom.as_bytes(), "a.atom"), "atom");
        assert_eq!(id(atom.as_bytes(), "a.xml"), "atom");
        let v = open("atom", atom.as_bytes());
        let c = cards(&v);
        assert_eq!(c[0].title, "A post");
        assert_eq!(
            c[0].lines,
            ["updated: 2024-05-01T10:00:00Z", "link: https://example.org/p", "categories: rust", "Short words"]
        );
        assert_eq!((meta(&v, "link"), meta(&v, "author"), meta(&v, "language")), ("https://example.org/", "Ada", "en"));
        assert_eq!(v.summary, "Blog · 1 entry");
        // Another vocabulary's <feed> is not Atom.
        assert_eq!(id(b"<?xml version=\"1.0\"?><feed><x/></feed>", "a.xml"), "xml");
    }

    #[test]
    fn a_json_feed_is_its_items_as_cards() {
        let feed = br#"{"version": "https://jsonfeed.org/version/1.1", "title": "Notes", "home_page_url": "https://example.org/",
            "authors": [{"name": "Ada"}], "items": [{"id": "1", "url": "https://example.org/1", "title": "One",
            "content_html": "<p>Hi <b>there</b></p>", "date_published": "2024-01-02T03:04:05Z", "tags": ["a", "b"],
            "attachments": [{"url": "https://example.org/a.mp3", "mime_type": "audio/mpeg", "size_in_bytes": 1024}]},
            {"id": "2", "content_text": "plain"}]}"#;
        assert_eq!(id(feed, "feed.json"), "jsonfeed");
        assert_eq!(id(feed, "other.json"), "jsonfeed");
        let v = open("jsonfeed", feed);
        let c = cards(&v);
        assert_eq!(
            c[0].lines,
            [
                "date: 2024-01-02T03:04:05Z",
                "link: https://example.org/1",
                "tags: a, b",
                "attachment: audio/mpeg · 1.0 KB · https://example.org/a.mp3",
                "Hi there",
            ]
        );
        assert_eq!((c[1].title.as_str(), c[1].lines[0].as_str()), ("2", "plain"));
        assert_eq!((meta(&v, "author"), v.summary.as_str()), ("Ada", "Notes · 2 items"));
        assert!(view("jsonfeed", &Input::of("x", b"{\"a\": 1}")).unwrap().is_err());
    }

    #[test]
    fn an_opml_file_is_its_outline() {
        let opml = r#"<?xml version="1.0"?><opml version="2.0"><head><title>Subs</title><ownerName>Ada</ownerName></head>
<body><outline text="Tech"><outline text="A blog" type="rss" xmlUrl="https://example.org/a.xml" htmlUrl="https://example.org/"/>
<outline title="B"/></outline><outline text="Note" _note="kept"/></body></opml>"#;
        assert_eq!(id(opml.as_bytes(), "subs.opml"), "opml");
        assert_eq!(id(opml.as_bytes(), "subs.xml"), "opml");
        let v = open("opml", opml.as_bytes());
        let Body::Tree { nodes } = &v.body else { panic!() };
        let flat: Vec<(usize, &str, &str)> =
            nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect();
        assert_eq!(
            flat,
            [(0, "Tech", ""), (1, "A blog", "rss · https://example.org/a.xml"), (1, "B", ""), (0, "Note", "kept")]
        );
        assert_eq!((meta(&v, "title"), meta(&v, "feeds")), ("Subs", "1"));
        assert_eq!(v.summary, "4 outlines · 1 feed");
    }

    #[test]
    fn a_sitemap_is_a_table_of_urls() {
        let map = r#"<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:image="http://www.google.com/schemas/sitemap-image/1.1">
<url><loc>https://example.org/</loc><lastmod>2024-01-01</lastmod><changefreq>daily</changefreq><priority>1.0</priority>
<image:image><image:loc>https://example.org/a.png</image:loc></image:image></url>
<url><loc>https://example.org/b</loc></url></urlset>"#;
        assert_eq!(id(map.as_bytes(), "sitemap.xml"), "sitemap");
        assert_eq!(id(map.as_bytes(), "pages.xml"), "sitemap");
        let v = open("sitemap", map.as_bytes());
        let (cols, r, total) = rows(&v);
        assert_eq!(cols, ["loc", "lastmod", "changefreq", "priority", "extras"]);
        assert_eq!(r[0], ["https://example.org/", "2024-01-01", "daily", "1.0", "1 image"]);
        assert_eq!((r[1][0].as_str(), total, v.summary.as_str()), ("https://example.org/b", 2, "2 URLs"));
        let index = r#"<sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
<sitemap><loc>https://example.org/s1.xml</loc><lastmod>2024-02-02</lastmod></sitemap></sitemapindex>"#;
        assert_eq!(id(index.as_bytes(), "x.xml"), "sitemap");
        let v = open("sitemap", index.as_bytes());
        assert_eq!(rows(&v).0, ["loc", "lastmod"]);
        assert_eq!(meta(&v, "kind"), "sitemap index");
        // The name alone, over XML that is no sitemap: the reader refuses
        // (and the kit then shows the XML).
        assert!(view("sitemap", &Input::of("x", b"<a/>")).unwrap().is_err());
        assert_eq!(id(b"<?xml version=\"1.0\"?><urlset><x/></urlset>", "a.xml"), "xml");
    }

    #[test]
    fn a_har_is_a_table_of_requests() {
        let har = br#"{"log": {"version": "1.2", "creator": {"name": "Browser", "version": "1.0"},
            "pages": [{"title": "Home"}], "entries": [
            {"startedDateTime": "2024-01-01T00:00:00.000Z", "time": 12.6, "request": {"method": "GET", "url": "https://example.org/"},
             "response": {"status": 200, "bodySize": 10, "content": {"size": 2048, "mimeType": "text/html; charset=utf-8"}}},
            {"startedDateTime": "2024-01-01T00:00:01.000Z", "time": 3, "request": {"method": "POST", "url": "https://example.org/api"},
             "response": {"status": 404, "bodySize": 100, "content": {"size": -1, "mimeType": "application/json"}}}]}}"#;
        assert_eq!(id(har, "a.har"), "har");
        assert_eq!(id(har, "a.json"), "har");
        let v = open("har", har);
        let (cols, r, total) = rows(&v);
        assert_eq!(cols, ["started", "method", "status", "URL", "type", "size", "time"]);
        assert_eq!(
            r[0],
            ["2024-01-01T00:00:00.000Z", "GET", "200", "https://example.org/", "text/html", "2.0 KB", "13 ms"]
        );
        assert_eq!((r[1][2].as_str(), r[1][5].as_str(), total), ("404", "100 B", 2));
        assert_eq!(meta(&v, "responses"), "2xx: 1, 4xx: 1");
        assert_eq!((meta(&v, "creator"), meta(&v, "page titles")), ("Browser 1.0", "Home"));
        // One too big for the core to parse whole is known by its first keys.
        let big = format!("{{\"log\": {{\"version\": \"1.2\", \"entries\": [{}", "{\"time\": 1},".repeat(8000));
        assert_eq!(id(big.as_bytes(), "big.json"), "har");
        assert!(text("{\"a\": 1, \"entries\": []}").is_none());
        assert!(view("har", &Input::of("x", b"{\"log\": {}}")).unwrap().is_err());
        assert!(view("har", &Input::of("x", b"hello\n")).unwrap().is_err());
    }

    #[test]
    fn xliff_is_source_and_translation_side_by_side() {
        let x12 = r#"<?xml version="1.0"?><xliff version="1.2" xmlns="urn:oasis:names:tc:xliff:document:1.2">
<file original="app.c" source-language="en" target-language="de"><body><group>
<trans-unit id="1"><source>Hello <g id="1">world</g></source><target state="translated">Hallo Welt</target><note>greeting</note></trans-unit>
<trans-unit id="2"><source>Bye</source><target state="needs-review-translation">Tschuss</target></trans-unit></group>
<trans-unit id="3"><source>New</source></trans-unit></body></file></xliff>"#;
        assert_eq!(id(x12.as_bytes(), "a.xlf"), "xliff");
        assert_eq!(id(x12.as_bytes(), "a.xml"), "xliff");
        let v = open("xliff", x12.as_bytes());
        let (cols, r, _) = rows(&v);
        assert_eq!(cols, ["id", "source", "translation", "state", "note"]);
        assert_eq!(r[0], ["1", "Hello world", "Hallo Welt", "translated", "greeting"]);
        assert_eq!(r[2], ["3", "New", "", "untranslated", ""]);
        assert_eq!(v.summary, "3 units · 1 translated · 1 needs review · 1 untranslated");
        assert_eq!((meta(&v, "source language"), meta(&v, "target language")), ("en", "de"));
        let x20 = r#"<xliff version="2.0" srcLang="en" trgLang="fr" xmlns="urn:oasis:names:tc:xliff:document:2.0">
<file id="f1"><unit id="u1"><segment state="final"><source>Yes</source><target>Oui</target></segment></unit></file>
<file id="f2"><unit id="u2"><segment><source>No</source></segment></unit></file></xliff>"#;
        assert_eq!(id(x20.as_bytes(), "a.txt"), "xliff");
        let v = open("xliff", x20.as_bytes());
        let (cols, r, _) = rows(&v);
        assert_eq!(cols, ["file", "id", "source", "translation", "state"]);
        assert_eq!(r[0], ["f1", "u1", "Yes", "Oui", "final"]);
        assert_eq!(meta(&v, "target language"), "fr");
        assert!(view("xliff", &Input::of("x", b"<xliff/>")).unwrap().unwrap_err().contains("trans-unit"));
    }

    #[test]
    fn tmx_has_a_column_per_language() {
        let tmx = r#"<?xml version="1.0"?><!DOCTYPE tmx SYSTEM "tmx14.dtd"><tmx version="1.4">
<header creationtool="Tool" creationtoolversion="2" srclang="en" datatype="plaintext" adminlang="en"/>
<body><tu><tuv xml:lang="en"><seg>Hello</seg></tuv><tuv xml:lang="de"><seg>Hallo</seg></tuv></tu>
<tu><tuv xml:lang="fr"><seg>Salut</seg></tuv><tuv xml:lang="en"><seg>Hi</seg></tuv></tu></body></tmx>"#;
        assert_eq!(id(tmx.as_bytes(), "a.tmx"), "tmx");
        assert_eq!(id(tmx.as_bytes(), "a.xml"), "tmx");
        let v = open("tmx", tmx.as_bytes());
        let (cols, r, _) = rows(&v);
        assert_eq!(cols, ["en", "de", "fr"]);
        assert_eq!(r[0], ["Hello", "Hallo", ""]);
        assert_eq!(r[1], ["Hi", "", "Salut"]);
        assert_eq!((meta(&v, "created with"), v.summary.as_str()), ("Tool 2", "2 units · 3 languages"));
        // A Tiled map shares the extension, not the root.
        let map = b"<?xml version=\"1.0\"?><map version=\"1.10\" orientation=\"orthogonal\"/>";
        assert_eq!(refine("xml", map), None);
        assert!(view("tmx", &Input::of("x", map)).unwrap().is_err());
    }

    #[test]
    fn a_qt_translation_source_is_its_messages() {
        let ts = r#"<?xml version="1.0" encoding="utf-8"?><!DOCTYPE TS><TS version="2.1" language="de_DE" sourcelanguage="en">
<context><name>MainWindow</name>
<message><location filename="main.cpp" line="10"/><source>Open</source><comment>menu</comment><translation>Offnen</translation></message>
<message><source>Save</source><translation type="unfinished"></translation></message>
<message numerus="yes"><source>%n file(s)</source><translation><numerusform>%n Datei</numerusform><numerusform>%n Dateien</numerusform></translation></message>
<message><source>Old</source><translation type="obsolete">Alt</translation></message></context></TS>"#;
        // `.ts` names TypeScript; the content names the catalog.
        assert_eq!(id(ts.as_bytes(), "app_de.ts"), "qtts");
        assert_eq!(id(&ts.as_bytes()[ts.find("<!DOCTYPE").unwrap()..], "app_de.ts"), "qtts");
        assert_eq!(id(b"export const a: number = 1;\n", "a.ts"), "typescript");
        let v = open("qtts", ts.as_bytes());
        let (cols, r, _) = rows(&v);
        assert_eq!(cols, ["context", "source", "translation", "state", "comment", "location"]);
        assert_eq!(r[0], ["MainWindow", "Open", "Offnen", "finished", "menu", "main.cpp:10"]);
        assert_eq!(
            (r[1][3].as_str(), r[2][2].as_str(), r[3][3].as_str()),
            ("unfinished", "%n Datei | %n Dateien", "obsolete")
        );
        assert_eq!(v.summary, "3 messages · 2 translated · 1 untranslated");
        assert_eq!((meta(&v, "language"), meta(&v, "obsolete")), ("de_DE", "1"));
    }

    #[test]
    fn resx_is_its_named_values() {
        let resx = r#"<?xml version="1.0" encoding="utf-8"?><root>
<resheader name="version"><value>2.0</value></resheader>
<data name="Greeting" xml:space="preserve"><value>Hello</value><comment>shown first</comment></data>
<data name="Logo" type="System.Resources.ResXFileRef, System.Windows.Forms"><value>logo.png;System.Drawing.Bitmap</value></data>
</root>"#;
        assert_eq!(id(resx.as_bytes(), "a.resx"), "resx");
        assert_eq!(id(resx.as_bytes(), "a.xml"), "resx");
        let v = open("resx", resx.as_bytes());
        let (cols, r, _) = rows(&v);
        assert_eq!(cols, ["name", "value", "comment", "type"]);
        assert_eq!(r[0], ["Greeting", "Hello", "shown first", "string"]);
        assert_eq!(r[1][3], "file reference");
        assert_eq!((meta(&v, "resource version"), v.summary.as_str()), ("2.0", "2 resources · 1 string"));
        // Any other <root> stays XML.
        assert_eq!(id(b"<?xml version=\"1.0\"?><root><a/></root>", "a.xml"), "xml");
    }

    #[test]
    fn android_strings_are_their_names_and_values() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?><resources>
<string name="app_name" translatable="false">View</string>
<string name="hi">Don\'t \"stop\"\nnow é <b>bold</b></string>
<string name="raw"><![CDATA[<a href="x">link</a>]]></string>
<plurals name="files"><item quantity="one">%d file</item><item quantity="other">%d files</item></plurals>
<string-array name="days"><item>Mon</item><item>Tue</item></string-array></resources>"#;
        assert_eq!(id(xml.as_bytes(), "strings.xml"), "androidstrings");
        assert_eq!(id(xml.as_bytes(), "other.xml"), "androidstrings");
        let v = open("androidstrings", xml.as_bytes());
        let (cols, r, _) = rows(&v);
        assert_eq!(cols, ["name", "value", "kind"]);
        assert_eq!(r[0], ["app_name", "View", "string · not translatable"]);
        assert_eq!(r[1][1], "Don't \"stop\"↵now é bold");
        assert_eq!(r[2][1], "<a href=\"x\">link</a>");
        assert_eq!(r[4], ["files", "%d files", "plural: other"]);
        assert_eq!(r[6], ["days", "Tue", "array [1]"]);
        assert_eq!(v.summary, "3 strings · 1 plural · 1 array");
        // Resources of another kind are plain XML.
        assert_eq!(
            id(b"<?xml version=\"1.0\"?><resources><color name=\"a\">#fff</color></resources>", "colors.xml"),
            "xml"
        );
    }

    #[test]
    fn apple_strings_are_their_pairs_in_any_encoding() {
        let text = "/* Title of the window */\n\"title\" = \"Fen\\U00eatre \\\"A\\\"\";\n\n// short\n\"ok\" = \"OK\\nfine\";\n";
        assert_eq!(id(text.as_bytes(), "Localizable.strings"), "applestrings");
        assert_eq!(id(text.as_bytes(), "notes.txt"), "applestrings");
        let v = open("applestrings", text.as_bytes());
        let (cols, r, _) = rows(&v);
        assert_eq!(cols, ["key", "value", "comment"]);
        assert_eq!(r[0], ["title", "Fenêtre \"A\"", "Title of the window"]);
        assert_eq!(r[1], ["ok", "OK↵fine", "short"]);
        // UTF-16 behind its byte order mark, as Xcode writes it.
        let mut wide = vec![0xff, 0xfe];
        wide.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(id(&wide, "Localizable.strings"), "applestrings");
        assert_eq!(id(&wide, "x.txt"), "applestrings");
        let v = open("applestrings", &wide);
        assert_eq!((rows(&v).1[0][1].as_str(), meta(&v, "encoding")), ("Fenêtre \"A\"", "UTF-16 LE"));
        // An old unquoted key reads; what is no pair stops the table, said.
        let v = open("applestrings", b"key = \"v\";\nnonsense here\n");
        assert_eq!(rows(&v).1.len(), 1);
        assert!(v.notes.iter().any(|n| n.contains("no pair")), "{:?}", v.notes);
        // One pair, or pairs among code, is no lead; a binary plist is refused.
        assert!(text_hit("\"a\" = \"b\";\n").is_none());
        assert!(text_hit("\"a\" = \"b\";\n\"c\" = \"d\";\nlet x = 1;\n").is_none());
        assert!(view("applestrings", &Input::of("x", b"bplist00\x00")).unwrap().unwrap_err().contains("binary"));
        assert!(view("applestrings", &Input::of("x", b"\"unclosed = ")).unwrap().is_err());
    }

    fn text_hit(t: &str) -> Option<&'static str> {
        text(t).map(|(hit, _)| hit.0)
    }

    #[test]
    fn an_arb_catalog_is_its_messages() {
        let arb = br#"{"@@locale": "en", "@@last_modified": "2024-01-01", "hello": "Hello {name}",
            "@hello": {"description": "A greeting", "placeholders": {"name": {"type": "String"}}}, "bye": "Bye"}"#;
        assert_eq!(id(arb, "app_en.arb"), "arb");
        assert_eq!(id(arb, "app_en.json"), "arb");
        let v = open("arb", arb);
        let (cols, r, _) = rows(&v);
        assert_eq!(cols, ["key", "message", "description", "placeholders"]);
        assert_eq!(r[0], ["hello", "Hello {name}", "A greeting", "name"]);
        assert_eq!((r[1][0].as_str(), meta(&v, "locale"), v.summary.as_str()), ("bye", "en", "en · 2 messages"));
    }

    const PO: &str = r#"# Translations.
msgid ""
msgstr ""
"Project-Id-Version: view 1.0\n"
"Last-Translator: Someone <someone@example.org>\n"
"Language-Team: German <list@example.org>\n"
"Language: de\n"
"Content-Type: text/plain; charset=UTF-8\n"
"Plural-Forms: nplurals=2; plural=(n != 1);\n"

#. Shown in the menu
#: main.c:10
msgid "Open"
msgstr "Öffnen"

#, fuzzy, c-format
msgctxt "button"
msgid "Save "
"file"
msgstr "Speichern\n"
"Datei"

msgid "%d file"
msgid_plural "%d files"
msgstr[0] "%d Datei"
msgstr[1] "%d Dateien"

msgid "New"
msgstr ""

#~ msgid "Old"
#~ msgstr "Alt"
"#;

    #[test]
    fn a_po_file_is_its_messages_with_their_state() {
        assert_eq!(id(PO.as_bytes(), "de.po"), "gettext");
        assert_eq!(id(PO.as_bytes(), "de.txt"), "gettext");
        let v = open("gettext", PO.as_bytes());
        let (cols, r, total) = rows(&v);
        assert_eq!(cols, ["context", "source", "translation", "state", "note"]);
        assert_eq!(r[0], ["", "Open", "Öffnen", "translated", "Shown in the menu"]);
        assert_eq!(r[1], ["button", "Save file", "Speichern↵Datei", "fuzzy", ""]);
        assert_eq!(r[2], ["", "%d file | %d files", "%d Datei | %d Dateien", "translated", ""]);
        assert_eq!(r[3][3], "untranslated");
        assert_eq!((r[4][1].as_str(), r[4][3].as_str(), total), ("Old", "obsolete", 5));
        assert_eq!(v.summary, "4 messages · 2 translated · 1 fuzzy · 1 untranslated");
        assert_eq!((meta(&v, "Language"), meta(&v, "Language-Team"), meta(&v, "obsolete")), ("de", "German", "1"));
        // The translator's line names a person: it is not shown.
        assert!(v.meta.iter().all(|(k, v)| k != "Last-Translator" && !v.contains('@')), "{:?}", v.meta);
        // A template keeps its empty translation column.
        let v = open("gettext", b"msgid \"a\"\nmsgstr \"\"\n");
        assert_eq!(rows(&v).0, ["source", "translation", "state"]);
        assert!(view("gettext", &Input::of("x", b"hello\n")).unwrap().unwrap_err().contains("msgid"));
        assert!(text_hit("msgid = 3\nmsgstr = 4\n").is_none());
    }

    /// A catalog as msgfmt writes it: the tables, then the strings.
    fn mo_bytes(pairs: &[(&[u8], &[u8])], big: bool) -> Vec<u8> {
        let word = |v: u32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let n = pairs.len() as u32;
        let (o, t) = (28, 28 + n * 8);
        let mut out = Vec::new();
        for v in [0x950412de, 0, n, o, t, 0, t + n * 8] {
            out.extend(word(v));
        }
        let mut at = t + n * 8;
        let mut tables = (Vec::new(), Vec::new());
        let mut blob = Vec::new();
        for (table, pick) in [(&mut tables.0, 0), (&mut tables.1, 1)] {
            for p in pairs {
                let s = if pick == 0 { p.0 } else { p.1 };
                table.extend(word(s.len() as u32));
                table.extend(word(at));
                blob.extend_from_slice(s);
                blob.push(0);
                at += s.len() as u32 + 1;
            }
        }
        out.extend(tables.0);
        out.extend(tables.1);
        out.extend(blob);
        out
    }

    #[test]
    fn a_compiled_catalog_gives_its_string_table() {
        let pairs: [(&[u8], &[u8]); 4] = [
            (b"", b"Language: de\nContent-Type: text/plain; charset=UTF-8\nLast-Translator: A <a@example.org>\n"),
            (b"%d file\0%d files", b"%d Datei\0%d Dateien"),
            (b"Open", "Öffnen".as_bytes()),
            (b"button\x04Save", b"Speichern"),
        ];
        for big in [false, true] {
            let mo = mo_bytes(&pairs, big);
            assert_eq!(id(&mo, "de.mo"), "mo");
            assert_eq!(id(&mo, "de.bin"), "mo");
            let v = open("mo", &mo);
            let (cols, r, total) = rows(&v);
            assert_eq!(cols, ["context", "source", "translation"]);
            assert_eq!(r[0], ["", "%d file | %d files", "%d Datei | %d Dateien"]);
            assert_eq!(r[1], ["", "Open", "Öffnen"]);
            assert_eq!(r[2], ["button", "Save", "Speichern"]);
            assert_eq!((total, v.summary.as_str(), meta(&v, "Language")), (3, "3 messages", "de"));
            assert_eq!(meta(&v, "byte order"), if big { "big-endian" } else { "little-endian" });
            assert!(v.meta.iter().all(|(_, v)| !v.contains('@')));
        }
        // Latin-1 is read as Latin-1; a table pointing nowhere is said.
        let latin: [(&[u8], &[u8]); 2] = [(b"", b"Content-Type: text/plain; charset=ISO-8859-1\n"), (b"a", b"\xe9")];
        assert_eq!(rows(&open("mo", &mo_bytes(&latin, false))).1[0][1], "é");
        let mut cut = mo_bytes(&pairs, false);
        cut.truncate(cut.len() - 20);
        let v = open("mo", &cut);
        assert!(v.notes.iter().any(|n| n.contains("past what is read")), "{:?}", v.notes);
        // A count the file cannot hold is no catalog; neither is the magic alone.
        let mut lie = mo_bytes(&pairs, false);
        lie[8..12].copy_from_slice(&0x0100_0000u32.to_le_bytes());
        assert!(magic(&lie).is_none() && magic(b"\xde\x12\x04\x95").is_none());
        assert!(view("mo", &Input::of("x", &lie)).unwrap().is_ok());
        assert!(view("mo", &Input::of("x", b"hello\n")).unwrap().is_err());
    }

    #[test]
    fn dates_and_markup_read_as_a_person_wrote_them() {
        assert_eq!(rfc822("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(rfc822("1 Jan 70 01:00 +0100"), Some(0));
        assert_eq!(rfc822("Sat, 29 Feb 2020 12:00:00 EST"), Some(1_582_995_600));
        assert_eq!(rfc822("2024-01-02T03:04:05Z"), None);
        assert_eq!(rfc822("99 Foo 2020 10:00"), None);
        assert_eq!(plain("<p>a &amp; b&nbsp;c</p>\n<script>x</script> 1 < 2"), "a & b c x 1");
        assert_eq!(plain(&"w ".repeat(400)).chars().count(), 301);
    }

    #[test]
    fn hostile_markup_is_bounded() {
        // A wall of nesting, a wall of items, and no item at all.
        let deep = format!("<opml><body>{}</body></opml>", "<outline text=\"a\">".repeat(50_000));
        let v = open("opml", deep.as_bytes());
        let Body::Tree { nodes } = &v.body else { panic!() };
        assert!(nodes.len() <= crate::dkit::DEPTH + 1);
        let many = format!("<rss><channel>{}</channel></rss>", "<item><title>t</title></item>".repeat(ROW_CAP + 10));
        let v = open("rss", many.as_bytes());
        assert_eq!(cards(&v).len(), ROW_CAP);
        assert!(v.notes.iter().any(|n| n.contains(&(ROW_CAP + 10).to_string())), "{:?}", v.notes);
        for kind in IDS {
            for junk in [&b""[..], b"<", b"<a", b"{", b"\xff\xfe\x00", b"msgid", b"\"", b"<rss><channel><item>"] {
                _ = view(kind, &Input::of("x", junk));
            }
        }
    }
}
