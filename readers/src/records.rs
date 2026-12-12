//! Personal records that live beside mail: browser bookmarks as their
//! folder tree, chat and SMS exports as a table of messages, e-reader
//! highlights as cards. Each is read from the file's own text; nothing
//! is fetched and no link is followed.

use crate::letter::entities;
use crate::pimxml::{self, Ev};
use crate::registry::Format;
use crate::schema::{Body, Card, Doc, Node, ROW_CAP};
use crate::util;
use std::path::Path;

/// Read a personal-records file of the mail family.
pub fn read(path: &Path, fmt: &Format) -> Result<Doc, String> {
    if matches!(fmt.id, "ofx" | "qif" | "camt" | "mt940") {
        return crate::money::read(path, fmt);
    }
    let bytes = crate::read_file(path)?;
    let (text, _) = util::decode(&bytes);
    let text = util::lf(&text);
    let doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    match fmt.id {
        "bookmarks-html" => Ok(bookmarks(doc, fmt, netscape(&text))),
        "bookmarks-chrome" => chrome(&text).map(|b| bookmarks(doc, fmt, b)),
        "whatsapp" => whatsapp(doc, fmt, &text),
        "kindle-clippings" => clippings(doc, fmt, &text),
        "sms-backup" => sms(doc, fmt, &text),
        other => Err(format!("{other}: the mail reader has no view of it")),
    }
}

/// A bookmark file's tree, and its true counts.
#[derive(Default)]
struct Bookmarks {
    nodes: Vec<Node>,
    links: usize,
    folders: usize,
}

impl Bookmarks {
    fn push(&mut self, depth: usize, label: String, value: String) {
        if self.nodes.len() < ROW_CAP {
            self.nodes.push(Node::new(depth.min(64), label, value));
        }
    }

    fn folder(&mut self, depth: usize, name: &str) {
        self.folders += 1;
        self.push(
            depth,
            if name.trim().is_empty() { "(unnamed folder)".into() } else { name.trim().to_string() },
            String::new(),
        );
    }

    /// A bookmark: its title, then its address and when it was added.
    fn link(&mut self, depth: usize, title: &str, url: &str, added: Option<i64>) {
        self.links += 1;
        let when =
            added.filter(|t| *t > 0).map(|t| format!(" · added {}", &crate::schema::utc(t)[..10])).unwrap_or_default();
        self.push(
            depth,
            if title.trim().is_empty() { "(untitled)".into() } else { title.trim().to_string() },
            format!("{url}{when}"),
        );
    }
}

fn bookmarks(mut doc: Doc, fmt: &Format, b: Bookmarks) -> Doc {
    if b.links + b.folders > b.nodes.len() {
        doc = doc.note(format!("{} bookmarks and folders: the first {} are shown", b.links + b.folders, b.nodes.len()));
    }
    doc.meta("bookmarks", b.links.to_string())
        .meta("folders", b.folders.to_string())
        .summary(format!(
            "{} · {} in {}",
            fmt.label(),
            util::counted(b.links, "bookmark", "bookmarks"),
            util::counted(b.folders, "folder", "folders")
        ))
        .body(Body::Tree { nodes: b.nodes })
}

/// The attribute `name` of a tag's inside (`A HREF="…" ADD_DATE="…"`).
fn tag_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let at = lower
        .match_indices(name)
        .find(|(i, _)| lower[i + name.len()..].starts_with('=') && lower[..*i].ends_with(char::is_whitespace))?
        .0;
    let rest = &tag[at + name.len() + 1..];
    let value = match rest.strip_prefix('"') {
        Some(q) => q.split('"').next()?,
        None => rest.split_whitespace().next().unwrap_or(""),
    };
    Some(entities(value))
}

/// A Netscape bookmark file (what every browser exports): `<H3>` opens
/// a folder's name, `<DL>` its contents, `<A HREF>` is a bookmark.
fn netscape(text: &str) -> Bookmarks {
    let mut b = Bookmarks::default();
    let mut depth = 0usize;
    let mut rest = text;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else { break };
        let tag = &rest[..gt];
        let after = &rest[gt + 1..];
        let name = tag.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        // The text up to the next tag is the folder's or the link's name.
        let label = || entities(after.split('<').next().unwrap_or("").trim());
        match name.as_str() {
            "dl" => depth += 1,
            "/dl" => depth = depth.saturating_sub(1),
            "h3" => b.folder(depth, &label()),
            "a" => {
                let url = tag_attr(tag, "href").unwrap_or_default();
                let added = tag_attr(tag, "add_date").and_then(|d| d.trim().parse::<i64>().ok());
                b.link(depth, &label(), &url, added);
            }
            _ => {}
        }
        rest = after;
    }
    b
}

/// Chrome's `Bookmarks` file: JSON roots (the bar, other, synced), each
/// a tree of folders and URLs; dates count microseconds from 1601.
fn chrome(text: &str) -> Result<Bookmarks, String> {
    let json: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
    let roots = json.get("roots").and_then(|r| r.as_object()).ok_or("no `roots`: not a Chrome bookmarks file")?;
    let mut b = Bookmarks::default();
    // Iterative: a nest of any depth costs no stack.
    let mut stack: Vec<(usize, &serde_json::Value)> = roots.values().rev().map(|v| (0, v)).collect();
    while let Some((depth, v)) = stack.pop() {
        let name = v.get("name").and_then(|n| n.as_str()).unwrap_or("");
        match v.get("type").and_then(|t| t.as_str()) {
            Some("folder") => {
                b.folder(depth, name);
                if let Some(kids) = v.get("children").and_then(|c| c.as_array()) {
                    stack.extend(kids.iter().rev().map(|k| (depth + 1, k)));
                }
            }
            Some("url") => {
                let added = v
                    .get("date_added")
                    .and_then(|d| d.as_str())
                    .and_then(|d| d.parse::<i64>().ok())
                    .map(|us| us / 1_000_000 - 11_644_473_600);
                b.link(depth, name, v.get("url").and_then(|u| u.as_str()).unwrap_or(""), added);
            }
            _ => {}
        }
    }
    Ok(b)
}

/// One line of a WhatsApp export as `(when, rest)`: `[4/12/26, 09:30:00]
/// rest` (iOS) or `04/12/2026, 09:30 - rest` (Android), in whatever date
/// and clock style the phone used.
pub fn whatsapp_line(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start_matches(['\u{200e}', '\u{200f}', '\u{feff}']);
    let (when, rest) = match line.strip_prefix('[') {
        Some(l) => l.split_once("] ")?,
        None => line.split_once(" - ")?,
    };
    // A date (digits and `/`, `.` or `-`), a comma or a space, a clock time.
    let (date, time) = when.split_once(", ").or_else(|| when.split_once(' '))?;
    let dated = (6..=10).contains(&date.len())
        && date.split(['/', '.', '-']).count() == 3
        && date.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'/' | b'.' | b'-'));
    let timed = time.contains(':') && time.len() <= 14 && time.starts_with(|c: char| c.is_ascii_digit());
    (dated && timed).then_some((when, rest))
}

/// A WhatsApp chat export: every message as a row — when, who, what —
/// with continuation lines kept and media placeholders counted.
fn whatsapp(doc: Doc, fmt: &Format, text: &str) -> Result<Doc, String> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut total, mut media, mut system) = (0usize, 0usize, 0usize);
    let mut people: Vec<String> = Vec::new();
    for line in text.lines() {
        match whatsapp_line(line) {
            Some((when, rest)) => {
                total += 1;
                // A line with no `name:` is the app's own (joined, left, encrypted…).
                let (who, said) = rest.split_once(": ").filter(|(w, _)| w.len() <= 60).unwrap_or(("", rest));
                system += usize::from(who.is_empty());
                let lower = said.to_ascii_lowercase();
                if lower.contains("omitted") || lower.contains("<attached:") || lower.ends_with("(file attached)") {
                    media += 1;
                }
                if !who.is_empty() && !people.iter().any(|p| p == who) && people.len() < 500 {
                    people.push(who.to_string());
                }
                if rows.len() < ROW_CAP {
                    rows.push(vec![when.to_string(), who.to_string(), said.trim_start_matches('\u{200e}').to_string()]);
                }
            }
            // A message of several lines goes on.
            None => {
                if let Some(last) = rows.last_mut().filter(|_| total <= ROW_CAP) {
                    last[2].push('\n');
                    last[2].push_str(line);
                }
            }
        }
    }
    if total == 0 {
        return Err("no message here: a WhatsApp export's lines begin with a date and a time".into());
    }
    let mut doc = doc
        .meta("messages", total.to_string())
        .meta(
            "people",
            if people.len() <= 12 {
                people.join(", ")
            } else {
                format!("{} ({}…)", people.len(), people[..12].join(", "))
            },
        )
        .meta("media left out", media.to_string())
        .meta("first", rows.first().map(|r| r[0].clone()).unwrap_or_default())
        .note(
            "dates and times are as the phone wrote them: local time, zone unknown, day and month in the phone's order",
        );
    if system > 0 {
        doc = doc.meta("notices", system.to_string());
    }
    if total > rows.len() {
        doc = doc.note(format!("{total} messages: the first {} are listed", rows.len()));
    }
    Ok(doc
        .summary(format!(
            "{} · {} · {}",
            fmt.label(),
            util::counted(total, "message", "messages"),
            util::counted(people.len(), "person", "people")
        ))
        .body(Body::Table { columns: ["when", "who", "message"].map(String::from).to_vec(), rows, total, mono: false }))
}

/// A Kindle's `My Clippings.txt`: highlights, notes and bookmarks, one
/// card each — the book, its author, where in it, when, and the words.
fn clippings(doc: Doc, fmt: &Format, text: &str) -> Result<Doc, String> {
    let mut cards = Vec::new();
    let mut total = 0usize;
    let mut books: Vec<&str> = Vec::new();
    for record in text.split("==========") {
        let mut lines = record.lines().map(|l| l.trim_matches(['\u{feff}', ' ', '\t'])).skip_while(|l| l.is_empty());
        let (Some(head), Some(info)) = (lines.next(), lines.next()) else { continue };
        let Some(info) = info.strip_prefix("- ") else { continue };
        total += 1;
        if !books.contains(&head) {
            books.push(head);
        }
        if cards.len() >= ROW_CAP {
            continue;
        }
        // `Title (Author)`: the last parentheses name the author.
        let (title, author) = match head.strip_suffix(')').and_then(|h| h.rsplit_once(" (")) {
            Some((t, a)) => (t, a),
            None => (head, ""),
        };
        let lower = info.to_ascii_lowercase();
        let kind = if lower.contains("highlight") {
            "highlight"
        } else if lower.contains("note") {
            "note"
        } else if lower.contains("bookmark") {
            "bookmark"
        } else {
            "clipping"
        };
        let mut out = Vec::new();
        if !author.is_empty() {
            out.push(format!("author: {author}"));
        }
        // `Your Highlight on page 12 | Location 100-101 | Added on …`
        for part in info.split(" | ") {
            match part.split_once("Added on ") {
                Some((_, when)) => out.push(format!("added: {when} (the device's local time)")),
                None => out.push(format!("where: {}", part.trim_start_matches("Your ").trim())),
            }
        }
        let words: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
        if !words.is_empty() {
            out.push(words.join("\n"));
        }
        cards.push(Card { kind: kind.into(), title: title.to_string(), lines: out });
    }
    if total == 0 {
        return Err("no clipping here: each is a title, a `- Your Highlight…` line, and the words".into());
    }
    let mut doc = doc.meta("clippings", total.to_string()).meta("books", books.len().to_string());
    if total > cards.len() {
        doc = doc.note(format!("{total} clippings: the first {} are shown", cards.len()));
    }
    Ok(doc
        .summary(format!(
            "{} · {} from {}",
            fmt.label(),
            util::counted(total, "clipping", "clippings"),
            util::counted(books.len(), "book", "books")
        ))
        .body(Body::Cards { cards }))
}

/// An SMS Backup & Restore file: text messages (and MMS, by their text
/// parts) or calls, one row each, read a tag at a time.
fn sms(doc: Doc, fmt: &Format, text: &str) -> Result<Doc, String> {
    let when =
        |ms: &str| ms.parse::<i64>().ok().filter(|t| *t > 0).map(|t| crate::schema::utc(t / 1000)).unwrap_or_default();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut total, mut calls, mut open_mms) = (0usize, false, false);
    for ev in pimxml::Pull::new(text) {
        let Ev::Open(name, raw, _) = ev else {
            if matches!(ev, Ev::Close("mms")) {
                open_mms = false;
            }
            continue;
        };
        let a = |k: &str| pimxml::attr(raw, k).filter(|v| v != "null").unwrap_or_default();
        let who = |a: &dyn Fn(&str) -> String, number: String| match a("contact_name") {
            n if n.is_empty() || n == "(Unknown)" => number,
            n => format!("{n} ({number})"),
        };
        match name {
            "sms" | "mms" => {
                total += 1;
                open_mms = name == "mms" && rows.len() < ROW_CAP;
                let kind = if name == "sms" { a("type") } else { a("msg_box") };
                let way = match kind.as_str() {
                    "1" => "received",
                    "2" => "sent",
                    "3" => "draft",
                    "4" => "outbox",
                    "5" => "failed",
                    "6" => "queued",
                    _ => "",
                };
                if rows.len() < ROW_CAP {
                    rows.push(vec![when(&a("date")), who(&a, a("address")), way.to_string(), a("body")]);
                }
            }
            // An MMS says its words and its files in parts.
            "part" if open_mms => {
                let Some(last) = rows.last_mut() else { continue };
                let piece = match a("ct").as_str() {
                    "text/plain" => a("text"),
                    "application/smil" => String::new(),
                    kind => format!("[{kind}]"),
                };
                if !piece.is_empty() {
                    if !last[3].is_empty() {
                        last[3].push(' ');
                    }
                    last[3].push_str(&piece);
                }
            }
            "call" => {
                (total, calls) = (total + 1, true);
                let way = match a("type").as_str() {
                    "1" => "incoming",
                    "2" => "outgoing",
                    "3" => "missed",
                    "4" => "voicemail",
                    "5" => "rejected",
                    "6" => "refused",
                    _ => "",
                };
                let secs = a("duration").parse::<u64>().unwrap_or(0);
                if rows.len() < ROW_CAP {
                    rows.push(vec![
                        when(&a("date")),
                        who(&a, a("number")),
                        way.to_string(),
                        format!("{}:{:02}", secs / 60, secs % 60),
                    ]);
                }
            }
            _ => {}
        }
    }
    if total == 0 {
        return Err("no message and no call here: a backup holds <sms>, <mms> or <call> elements".into());
    }
    let (one, many, last) = if calls { ("call", "calls", "length") } else { ("message", "messages", "message") };
    let mut doc = doc.meta(many, total.to_string());
    if total > rows.len() {
        doc = doc.note(format!("{total} {many}: the first {} are listed", rows.len()));
    }
    Ok(doc.summary(format!("{} · {}", fmt.label(), util::counted(total, one, many))).body(Body::Table {
        columns: ["when", "who", "direction", last].map(String::from).to_vec(),
        rows,
        total,
        mono: false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_as(name: &str, id: &str, text: &str) -> Doc {
        crate::mail::read(&crate::scratch::file(name, text), Some(id)).unwrap()
    }

    fn rows(doc: &Doc) -> &Vec<Vec<String>> {
        match &doc.body {
            Body::Table { rows, .. } => rows,
            other => panic!("no table: {other:?}"),
        }
    }

    #[test]
    fn bookmarks_keep_their_folders() {
        let html = "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n\
<DT><H3 ADD_DATE=\"1796376600\" PERSONAL_TOOLBAR_FOLDER=\"true\">Bar</H3>\n<DL><p>\n<DT><A HREF=\"https://example.org/a?x=1&amp;y=2\" ADD_DATE=\"1796376600\" ICON=\"data:image/png;base64,AAAA\">Example &amp; Co</A>\n<DD>a note\n\
<DT><H3>Deep</H3>\n<DL><p>\n<DT><A HREF=\"https://example.net/\">Net</A>\n</DL><p>\n</DL><p>\n<DT><A HREF=\"https://example.com/\">Top</A>\n</DL><p>\n";
        let doc = read_as("bookmarks.html", "bookmarks-html", html);
        assert_eq!(doc.summary, "Browser bookmarks · 3 bookmarks in 2 folders");
        let Body::Tree { nodes } = &doc.body else { panic!("no tree") };
        let seen: Vec<(usize, &str, &str)> =
            nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect();
        assert_eq!(
            seen,
            [
                (1, "Bar", ""),
                (2, "Example & Co", "https://example.org/a?x=1&y=2 · added 2026-12-04"),
                (2, "Deep", ""),
                (3, "Net", "https://example.net/"),
                (1, "Top", "https://example.com/"),
            ]
        );
        let json = "{\"checksum\":\"x\",\"roots\":{\"bookmark_bar\":{\"children\":[{\"date_added\":\"13440850200000000\",\"name\":\"Example\",\"type\":\"url\",\"url\":\"https://example.org/\"},{\"children\":[{\"name\":\"Inner\",\"type\":\"url\",\"url\":\"https://example.net/\"}],\"name\":\"Folder\",\"type\":\"folder\"}],\"name\":\"Bookmarks bar\",\"type\":\"folder\"},\"other\":{\"children\":[],\"name\":\"Other bookmarks\",\"type\":\"folder\"}},\"version\":1}";
        let doc = read_as("Bookmarks", "bookmarks-chrome", json);
        assert_eq!(doc.summary, "Chrome bookmarks · 2 bookmarks in 3 folders");
        let Body::Tree { nodes } = &doc.body else { panic!("no tree") };
        let seen: Vec<(usize, &str, &str)> =
            nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect();
        assert_eq!(
            seen[..4],
            [
                (0, "Bookmarks bar", ""),
                (1, "Example", "https://example.org/ · added 2026-12-04"),
                (1, "Folder", ""),
                (2, "Inner", "https://example.net/")
            ]
        );
    }

    #[test]
    fn a_chat_export_is_a_table_of_messages() {
        let android = "04/12/2026, 09:30 - Messages and calls are end-to-end encrypted.\n04/12/2026, 09:31 - Ada Lovelace: Hello: there\nsecond line\n04/12/2026, 09:32 - Bob: <Media omitted>\n4/12/26, 9:33 pm - Bob: ok\n";
        let doc = read_as("WhatsApp Chat with Bob.txt", "whatsapp", android);
        assert_eq!(doc.summary, "WhatsApp chat · 4 messages · 2 people");
        let r = rows(&doc);
        assert_eq!(r[0], ["04/12/2026, 09:30", "", "Messages and calls are end-to-end encrypted."]);
        assert_eq!(r[1], ["04/12/2026, 09:31", "Ada Lovelace", "Hello: there\nsecond line"]);
        assert_eq!(r[3], ["4/12/26, 9:33 pm", "Bob", "ok"]);
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map_or("", |m| m.v.as_str());
        assert_eq!((meta("people"), meta("media left out"), meta("notices")), ("Ada Lovelace, Bob", "1", "1"));
        let ios = "[04.12.26, 09:30:15] Ada: Hi\n\u{200e}[04.12.26, 09:31:00] Bob: \u{200e}image omitted\n";
        let r2 = read_as("_chat.txt", "whatsapp", ios);
        assert_eq!(rows(&r2)[1], ["04.12.26, 09:31:00", "Bob", "image omitted"]);
        assert!(whatsapp_line("Dear Ada - how are you").is_none());
        assert!(whatsapp_line("1.2.3 - a version, not a date").is_none());
    }

    #[test]
    fn highlights_are_cards() {
        let text = "\u{feff}The Analytical Engine (Notes) (Lovelace, Ada)\n- Your Highlight on page 12 | Location 100-101 | Added on Friday, December 4, 2026 9:30:00 AM\n\nThe engine weaves algebraical patterns.\n==========\nThe Analytical Engine (Notes) (Lovelace, Ada)\n- Your Note on Location 101 | Added on Friday, December 4, 2026 9:31:00 AM\n\nlovely\n==========\nOther Book\n- Your Bookmark on page 3 | Added on Saturday, December 5, 2026 8:00:00 AM\n\n\n==========\n";
        let doc = read_as("My Clippings.txt", "kindle-clippings", text);
        assert_eq!(doc.summary, "Kindle clippings · 3 clippings from 2 books");
        let Body::Cards { cards } = &doc.body else { panic!("no cards") };
        assert_eq!((cards[0].kind.as_str(), cards[0].title.as_str()), ("highlight", "The Analytical Engine (Notes)"));
        assert_eq!(
            cards[0].lines,
            [
                "author: Lovelace, Ada",
                "where: Highlight on page 12",
                "where: Location 100-101",
                "added: Friday, December 4, 2026 9:30:00 AM (the device's local time)",
                "The engine weaves algebraical patterns."
            ]
        );
        assert_eq!(
            (cards[1].kind.as_str(), cards[2].kind.as_str(), cards[2].title.as_str()),
            ("note", "bookmark", "Other Book")
        );
    }

    #[test]
    fn a_phone_backup_lists_messages_and_calls() {
        let xml = "<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>\n<smses count=\"3\">\n  <sms protocol=\"0\" address=\"+15550100\" date=\"1796376600000\" type=\"1\" body=\"Hi &amp; bye &#10;line\" contact_name=\"Ada Lovelace\" />\n  <sms address=\"+15550101\" date=\"1796376660000\" type=\"2\" body=\"ok\" contact_name=\"(Unknown)\" />\n  <mms date=\"1796376720000\" msg_box=\"1\" address=\"+15550100\" contact_name=\"null\"><parts><part ct=\"application/smil\" text=\"null\"/><part ct=\"text/plain\" text=\"look\"/><part ct=\"image/jpeg\" text=\"null\" data=\"AAAA\"/></parts></mms>\n</smses>";
        let doc = read_as("sms-20261204.xml", "sms-backup", xml);
        assert_eq!(doc.summary, "SMS backup · 3 messages");
        let r = rows(&doc);
        assert_eq!(r[0], ["2026-12-04 09:30:00 UTC", "Ada Lovelace (+15550100)", "received", "Hi & bye \nline"]);
        assert_eq!(r[1], ["2026-12-04 09:31:00 UTC", "+15550101", "sent", "ok"]);
        assert_eq!(r[2], ["2026-12-04 09:32:00 UTC", "+15550100", "received", "look [image/jpeg]"]);
        let calls = "<calls count=\"1\"><call number=\"+15550100\" duration=\"125\" date=\"1796376600000\" type=\"3\" contact_name=\"Ada\" /></calls>";
        let doc = read_as("calls.xml", "sms-backup", calls);
        assert_eq!(doc.summary, "SMS backup · 1 call");
        assert_eq!(rows(&doc)[0], ["2026-12-04 09:30:00 UTC", "Ada (+15550100)", "missed", "2:05"]);
    }

    #[test]
    fn hostile_records_do_not_panic() {
        let deep = format!(
            "{{\"roots\":{{\"a\":{}{}}}}}",
            "{\"type\":\"folder\",\"children\":[".repeat(100),
            "]}".repeat(100)
        );
        for text in [
            "",
            "<",
            "<A HREF=",
            "<DL><DL></DL></DL></DL><A HREF=\"x\" ADD_DATE=\"99999999999999999999\">t",
            "{\"roots\":3}",
            deep.as_str(),
            "[",
            "==========\n==========\na\n- \n",
            "<smses><sms date=\"x\"/><part/><mms></smses>",
            "01/01/2026, 10:00 - ",
        ] {
            for id in ["bookmarks-html", "bookmarks-chrome", "whatsapp", "kindle-clippings", "sms-backup"] {
                _ = crate::mail::read(&crate::scratch::file("h.x", text), Some(id));
            }
        }
    }
}
