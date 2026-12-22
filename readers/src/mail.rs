//! Mail: a message opens as a message — who wrote to whom and when, its
//! text decoded, its attachments listed — and a mailbox as the list of
//! its messages. The family's util also reads the personal records that
//! live beside mail: message backups and chats, statements, bookmarks,
//! notes (each in a module of its own).

use crate::letter::{self, Attachment, Block, Budget, Letter};
use crate::mime::{self, Headers, Part, Walk};
use crate::registry::{self, Format};
use crate::schema::{Body, Doc, ROW_CAP, TEXT_CAP};
use crate::util;
use std::collections::HashSet;
use std::path::Path;

/// The most of one message file that is parsed: past it the message is
/// read by its head, and says so.
const MESSAGE_CAP: usize = 256 << 20;
/// How deep messages inside messages are opened.
const NEST_CAP: usize = 4;

/// Read a file of the `mail` family.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("eml").unwrap());
    match fmt.id {
        "mbox" => mbox(path, fmt),
        "msg" | "oft" | "tnef" => crate::msg::read(path, fmt),
        "eml" | "emlx" | "nws" => message(path, fmt),
        _ => crate::records::read(path, fmt),
    }
}

/// What reading one message spends and finds, shared by the messages
/// nested in it.
#[derive(Default)]
struct Cx {
    budget: Budget,
    /// Bytes of body text still to be shown.
    text: usize,
    remote: usize,
    trackers: usize,
    /// Pictures the body names and the message cannot give.
    missing: usize,
    notes: Vec<String>,
    /// Content ids the body drew.
    drawn: HashSet<String>,
    parts: usize,
    too_deep: bool,
}

impl Cx {
    fn new() -> Self {
        Self { text: TEXT_CAP, ..Self::default() }
    }

    fn note(&mut self, why: impl Into<String>) {
        let why = why.into();
        if !self.notes.contains(&why) {
            self.notes.push(why);
        }
    }
}

/// One message file: `.eml`, a Maildir file, a news article, Apple
/// Mail's `.emlx`.
fn message(path: &Path, fmt: &Format) -> Result<Doc, String> {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let bytes = util::head(path, size, MESSAGE_CAP)?;
    let mut doc = fmt.doc(path).meta("size", util::size(size));
    if (bytes.len() as u64) < size {
        doc =
            doc.note(format!("a {} message: its first {} are read", util::size(size), util::size(bytes.len() as u64)));
    }
    let bytes = util::unmarked(&bytes).unwrap_or(bytes);
    // Apple Mail: a byte count, the message, then a property list.
    let (bytes, apple) = match emlx(&bytes) {
        Some((message, plist)) => (message, Some(plist)),
        None => (&bytes[..], None),
    };
    let mut cx = Cx::new();
    let (letter, headers) = letter_of(bytes, &mut cx, 0);
    for (k, v) in facts(&headers) {
        doc = doc.meta(k, v);
    }
    if let Some(plist) = apple {
        for (k, v) in apple_facts(plist) {
            doc = doc.meta(k, v);
        }
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(flags) = maildir_flags(&name) {
        doc = doc.meta("Maildir flags", flags);
    }
    let attached: Vec<&Attachment> = letter.attachments.iter().filter(|a| !a.inline).collect();
    if !letter.attachments.is_empty() {
        let total: u64 = letter.attachments.iter().map(|a| a.size).sum();
        let inline = letter.attachments.len() - attached.len();
        let mut v = format!("{} · {}", util::counted(letter.attachments.len(), "file", "files"), util::size(total));
        if inline > 0 {
            v.push_str(&format!(" · {inline} inline"));
        }
        doc = doc.meta("attachments", v);
    }
    doc = doc.meta("parts", cx.parts.to_string());
    if !letter.marks.is_empty() {
        doc = doc.meta("security", letter.marks.join(" · "));
    }
    if cx.remote > 0 {
        let trackers = match cx.trackers {
            0 => String::new(),
            n => format!(" ({} invisible: {})", n, if n == 1 { "a tracker" } else { "trackers" }),
        };
        doc = doc.note(format!(
            "{} not loaded{trackers}: opening them would tell the sender",
            util::counted(cx.remote, "remote image", "remote images")
        ));
    }
    if cx.missing > 0 {
        doc = doc.note(format!(
            "{} not shown: not in the message, not a picture, or past the picture budget",
            util::counted(cx.missing, "embedded picture", "embedded pictures")
        ));
    }
    if cx.too_deep {
        doc = doc.note(format!("parts nested deeper than {} levels are left unopened", mime::DEPTH_CAP));
    }
    if cx.parts > mime::PART_CAP {
        doc = doc.note(format!("{} parts: the first {} are read", cx.parts, mime::PART_CAP));
    }
    for n in std::mem::take(&mut cx.notes) {
        doc = doc.note(n);
    }
    let mut summary = summary_line(&letter);
    if !attached.is_empty() {
        summary.push_str(&format!(" · {}", util::counted(attached.len(), "attachment", "attachments")));
    }
    Ok(doc.summary(summary).body(Body::Html { html: letter::page(&letter) }))
}

/// `Subject — From → To · date`.
pub fn summary_line(l: &Letter) -> String {
    let field = |k: &str| l.fields.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).unwrap_or("");
    // A person's name says who; an address is the fallback.
    let who = |line: &str| {
        let all = mime::addresses(line);
        let first = all.first().map(|a| if a.name.is_empty() { a.addr.clone() } else { a.name.clone() });
        match (first, all.len()) {
            (Some(f), n) if n > 1 => format!("{f} +{}", n - 1),
            (Some(f), _) => f,
            (None, _) => line.to_string(),
        }
    };
    let mut out = if l.subject.trim().is_empty() { "(no subject)".to_string() } else { l.subject.trim().to_string() };
    let (from, to, date) = (who(field("From")), who(field("To")), field("Date"));
    if !from.is_empty() {
        out.push_str(&format!(" — {from}"));
    }
    if !to.is_empty() {
        out.push_str(&format!(" → {to}"));
    }
    if !date.is_empty() {
        out.push_str(&format!(" · {date}"));
    }
    out
}

/// The message in `bytes` as a letter, and its header block.
fn letter_of(bytes: &[u8], cx: &mut Cx, depth: usize) -> (Letter, Headers) {
    let mut walk = Walk::default();
    let root = Part::parse(bytes, &mut walk);
    cx.parts += walk.parts;
    cx.too_deep |= walk.too_deep;
    let h = &root.headers;
    let mut l = Letter { subject: h.text("subject"), ..Letter::default() };
    let from = h.raw("from").map(mime::address_line).unwrap_or_default();
    for (label, name) in
        [("From", "from"), ("Sender", "sender"), ("Reply-To", "reply-to"), ("To", "to"), ("Cc", "cc"), ("Bcc", "bcc")]
    {
        let v = h.all(name).map(mime::address_line).filter(|v| !v.is_empty()).collect::<Vec<_>>().join(", ");
        // A sender or a reply address that is the author says nothing new.
        if !v.is_empty() && !(matches!(name, "sender" | "reply-to") && v == from) {
            l.fields.push((label.into(), v));
        }
    }
    for (label, name) in [("Newsgroups", "newsgroups"), ("Followup-To", "followup-to")] {
        if let Some(v) = h.raw(name).filter(|v| !v.is_empty()) {
            l.fields.push((label.into(), v.to_string()));
        }
    }
    if let Some(d) = h.raw("date").filter(|d| !d.is_empty()) {
        // A date this reader cannot read is still the sender's word.
        l.fields.push(("Date".into(), mime::date(d).map_or_else(|| format!("{d} (as written)"), |w| w.shown())));
    }
    let mut leaves = Vec::new();
    root.leaves(&mut leaves);
    collect(&root, &leaves, cx, &mut l, depth);
    for a in &mut l.attachments {
        a.inline |= !a.cid.is_empty() && cx.drawn.contains(&a.cid);
    }
    if l.blocks.is_empty() {
        l.blocks.push(Block::Note("this message has no text".into()));
    }
    let headers = root.headers;
    (l, headers)
}

/// How well a part serves as the body of a `multipart/alternative`.
fn rank(p: &Part) -> u8 {
    match p.ctype.as_str() {
        "text/html" => 4,
        "text/plain" => 3,
        "text/enriched" | "text/richtext" => 2,
        t if t.starts_with("multipart/") => p.kids.iter().map(rank).max().unwrap_or(0),
        t if t.starts_with("text/") && t != "text/calendar" => 1,
        _ => 0,
    }
}

/// A part's content into the letter, in reading order.
fn collect(p: &Part, leaves: &[&Part], cx: &mut Cx, l: &mut Letter, depth: usize) {
    match p.ctype.as_str() {
        "multipart/alternative" => {
            // The richest form this reader shows; the last of equals, as
            // the sender ordered them.
            let best = p.kids.iter().enumerate().max_by_key(|(i, k)| (rank(k), *i)).map(|(i, _)| i);
            for (i, k) in p.kids.iter().enumerate() {
                if Some(i) == best || k.ctype == "text/calendar" {
                    collect(k, leaves, cx, l, depth);
                }
            }
        }
        "multipart/signed" => {
            let kind = match p.param("protocol").unwrap_or("").to_ascii_lowercase() {
                s if s.contains("pgp") => "PGP/MIME",
                s if s.contains("pkcs7") => "S/MIME",
                _ => "signature",
            };
            l.marks.push(format!("{kind} signed (not verified)"));
            if let Some(content) = p.kids.first() {
                collect(content, leaves, cx, l, depth);
            }
        }
        "multipart/encrypted" => {
            l.marks.push("PGP/MIME encrypted".into());
            l.blocks
                .push(Block::Note("the content is encrypted: this reader holds no key and shows none of it".into()));
        }
        "multipart/related" => {
            // The root is the body; the rest are what it draws.
            let start = p.param("start").map(|s| s.trim_start_matches('<').trim_end_matches('>'));
            let root = p.kids.iter().position(|k| start.is_some() && k.cid() == start).unwrap_or(0);
            if let Some(k) = p.kids.get(root) {
                collect(k, leaves, cx, l, depth);
            }
            for (i, k) in p.kids.iter().enumerate() {
                if i != root {
                    match k.kids.is_empty() {
                        true => l.attachments.push(attachment(k, k.cid().is_some())),
                        false => collect(k, leaves, cx, l, depth),
                    }
                }
            }
        }
        t if t.starts_with("multipart/") && !p.kids.is_empty() => {
            for k in &p.kids {
                collect(k, leaves, cx, l, depth);
            }
        }
        t if t.starts_with("multipart/") => {
            l.blocks.push(Block::Note(format!("a {t} part with no parts in it (no boundary, or nested too deep)")));
        }
        _ => leaf(p, leaves, cx, l, depth),
    }
}

/// A part as a listed attachment.
fn attachment(p: &Part, inline: bool) -> Attachment {
    Attachment {
        name: p
            .filename()
            .or_else(|| Some(p.headers.text("content-description")).filter(|d| !d.is_empty()))
            .unwrap_or_default(),
        mime: p.ctype.clone(),
        size: p.size(),
        inline: inline || p.disposition == "inline",
        cid: p.cid().unwrap_or("").to_string(),
        note: String::new(),
    }
}

/// One leaf part: body text, a message inside, a report, a picture, or
/// a file to list.
fn leaf(p: &Part, leaves: &[&Part], cx: &mut Cx, l: &mut Letter, depth: usize) {
    let attached = p.disposition == "attachment";
    let t = p.ctype.as_str();
    match t {
        "text/html" if !attached => {
            let (html, why) = body_text(p, cx);
            cx.notes.extend(why);
            let clean = letter::sanitize(&html, &mut cx.budget, &mut |cid| {
                let part = leaves.iter().find(|k| k.cid() == Some(cid))?;
                // A picture past the whole budget is not even decoded.
                (part.size() <= (Budget::default().images as u64)).then(|| (part.ctype.clone(), part.decoded()))
            });
            for cid in leaves.iter().filter_map(|k| k.cid()) {
                // Drawn or not, a part the body names is the body's.
                if html.contains(cid) {
                    cx.drawn.insert(cid.to_string());
                }
            }
            cx.remote += clean.remote;
            cx.trackers += clean.trackers;
            cx.missing += clean.missing + clean.over_budget;
            if clean.cut {
                cx.note(format!("the HTML body is long: its first {} are shown", util::size(TEXT_CAP as u64)));
            }
            l.blocks.push(Block::Html(clean.html));
        }
        "text/calendar" => {
            let (text, _) = p.text(TEXT_CAP);
            let mut invite = crate::ical::invite(&text);
            if let Some(m) = p.param("method").filter(|_| !invite.iter().any(|(k, _)| k == "method")) {
                invite.insert(0, ("method".into(), m.to_ascii_lowercase()));
            }
            if !invite.is_empty() {
                l.blocks.push(Block::Facts("Calendar invitation".into(), invite));
            }
            if p.filename().is_some() {
                l.attachments.push(attachment(p, false));
            }
        }
        "message/rfc822" | "message/global" | "message/news" if depth < NEST_CAP => {
            let inner = p.decoded();
            let (letter, _) = letter_of(&inner, cx, depth + 1);
            let title = if attached || p.filename().is_some() { "Attached message" } else { "Forwarded message" };
            l.blocks.push(Block::Letter(title.into(), Box::new(letter)));
        }
        "message/delivery-status"
        | "message/disposition-notification"
        | "message/feedback-report"
        | "message/global-delivery-status"
        | "text/rfc822-headers"
        | "message/rfc822-headers" => {
            let title = match t {
                "message/disposition-notification" => "Read receipt",
                "message/feedback-report" => "Abuse report",
                "text/rfc822-headers" | "message/rfc822-headers" => "Original message headers",
                _ => "Delivery status",
            };
            l.blocks.push(Block::Facts(title.into(), report(&p.decoded(), t.ends_with("rfc822-headers"))));
        }
        "application/ms-tnef" | "application/vnd.ms-tnef" => tnef_part(p, l),
        _ if p.filename().is_some_and(|n| n.eq_ignore_ascii_case("winmail.dat")) => tnef_part(p, l),
        "application/pkcs7-mime" | "application/x-pkcs7-mime" => {
            let kind = p.param("smime-type").unwrap_or("").to_ascii_lowercase();
            if kind.contains("signed") {
                l.marks.push("S/MIME signed (not verified)".into());
                l.blocks.push(Block::Note("the content is inside its S/MIME signature and is not extracted".into()));
            } else {
                l.marks.push("S/MIME encrypted".into());
                l.blocks.push(Block::Note(
                    "the content is encrypted: this reader holds no key and shows none of it".into(),
                ));
            }
            l.attachments.push(attachment(p, false));
        }
        "application/pgp-signature" | "application/pkcs7-signature" | "application/x-pkcs7-signature" => {
            // A signature beside the content, outside multipart/signed.
            l.attachments.push(attachment(p, false));
        }
        _ if t.starts_with("text/") && !attached => {
            let (text, why) = body_text(p, cx);
            cx.notes.extend(why);
            let text = util::lf(&text);
            let text = match p.param("format").is_some_and(|f| f.eq_ignore_ascii_case("flowed")) {
                true => unflow(&text, p.param("delsp").is_some_and(|d| d.eq_ignore_ascii_case("yes"))),
                false => text,
            };
            // Files pasted into the text the old way are files.
            let (text, files) = uu_files(&text);
            l.attachments.extend(files);
            if !text.trim().is_empty() || l.blocks.is_empty() {
                l.blocks.push(Block::Text(text));
            }
        }
        _ => {
            // A picture sent inline and named by no HTML is shown where
            // it stands, within the budget.
            let shown = t.starts_with("image/")
                && !attached
                && p.cid().is_none()
                && ["image/png", "image/jpeg", "image/gif", "image/webp"].contains(&t)
                && p.size() <= cx.budget.images as u64;
            if shown {
                let bytes = p.decoded();
                cx.budget.images -= bytes.len().min(cx.budget.images);
                l.blocks.push(Block::Image(util::data_url(t, &bytes), p.filename().unwrap_or_default()));
            }
            l.attachments.push(attachment(p, shown));
        }
    }
}

/// A text part's text, within what is left of the text budget.
fn body_text(p: &Part, cx: &mut Cx) -> (String, Option<String>) {
    // Encoded bytes are at most four thirds of their text.
    let (mut text, why) = p.text(cx.text.saturating_mul(2).max(4096));
    if text.len() > cx.text {
        let mut cut = cx.text;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        cx.note(format!("the text is long: its first {} are shown", util::size(TEXT_CAP as u64)));
    }
    cx.text -= text.len();
    (text, why)
}

/// `format=flowed` text (RFC 3676) as its paragraphs: a line ending in a
/// space runs on into the next of the same quote depth; a stuffed leading
/// space is dropped; quote marks stay, so replies keep their levels.
fn unflow(text: &str, delsp: bool) -> String {
    let mut out = String::new();
    let mut open: Option<usize> = None;
    for line in text.lines() {
        let depth = line.bytes().take_while(|b| *b == b'>').count();
        let body = &line[depth..];
        let body = body.strip_prefix(' ').unwrap_or(body);
        if open != Some(depth) {
            if open.is_some() {
                out.push('\n');
            }
            out.push_str(&">".repeat(depth));
            if depth > 0 {
                out.push(' ');
            }
        }
        // The signature separator is `-- ` and never flows.
        let flows = body.ends_with(' ') && body != "-- ";
        out.push_str(if flows && delsp { &body[..body.len() - 1] } else { body });
        open = flows.then_some(depth);
        if !flows {
            out.push('\n');
        }
    }
    out
}

/// Uuencoded files inside a plain text body (`begin 644 name` … `end`),
/// taken out of the text and listed.
fn uu_files(text: &str) -> (String, Vec<Attachment>) {
    if !text.contains("begin ") {
        return (text.to_string(), Vec::new());
    }
    let mut out = String::new();
    let mut files = Vec::new();
    let mut block: Option<(String, String)> = None;
    for line in text.lines() {
        match &mut block {
            None => {
                let begin = line.strip_prefix("begin ").and_then(|r| r.split_once(' ')).filter(|(mode, name)| {
                    (3..=4).contains(&mode.len())
                        && mode.bytes().all(|b| (b'0'..=b'7').contains(&b))
                        && !name.is_empty()
                });
                match begin {
                    Some((_, name)) => block = Some((name.trim().to_string(), String::new())),
                    None => {
                        out.push_str(line);
                        out.push('\n');
                    }
                }
            }
            Some((name, body)) if line == "end" => {
                let size = mime::uudecode(body.as_bytes()).0.len() as u64;
                files.push(Attachment {
                    name: std::mem::take(name),
                    mime: "uuencoded file".into(),
                    size,
                    ..Attachment::default()
                });
                block = None;
            }
            Some((_, body)) => {
                body.push_str(line);
                body.push('\n');
            }
        }
    }
    // A `begin` with no `end` was text after all.
    if let Some((name, body)) = block {
        out.push_str(&format!("begin 644 {name}\n{body}"));
    }
    (out, files)
}

/// A report part's fields (a delivery status, a read receipt, the
/// headers of the message a report is about): `Name: value` lines, the
/// ones a person asks about first.
fn report(bytes: &[u8], headers_only: bool) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut rest = bytes;
    // A status is groups of fields, an empty line between them.
    for _ in 0..64 {
        let (h, body) = mime::split(rest);
        for (k, v) in &h.0 {
            let keep = match headers_only {
                true => matches!(k.as_str(), "from" | "to" | "cc" | "subject" | "date" | "message-id"),
                false => !k.starts_with("x-"),
            };
            if keep && out.len() < 40 {
                let v = if matches!(k.as_str(), "from" | "to" | "cc") { mime::address_line(v) } else { mime::words(v) };
                out.push((k.clone(), v));
            }
        }
        if body.is_empty() || headers_only || body.len() == rest.len() {
            break;
        }
        rest = body;
    }
    out
}

/// A `winmail.dat` part: what Outlook wrapped in it, listed as the
/// message's own.
fn tnef_part(p: &Part, l: &mut Letter) {
    match crate::msg::tnef(&p.decoded()) {
        Some(t) => {
            let n = t.attachments.len();
            l.attachments.extend(t.attachments.into_iter().map(|a| Attachment { note: "in winmail.dat".into(), ..a }));
            if l.blocks.is_empty() {
                l.blocks.extend(t.blocks);
            }
            l.marks.push(format!("winmail.dat decoded ({})", util::counted(n, "file", "files")));
        }
        None => l.attachments.push(attachment(p, false)),
    }
}

/// What a message's header block says beyond who and when: the facts the
/// window lists beside the message.
pub(crate) fn facts(h: &Headers) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut put = |k: &str, v: String| {
        if !v.trim().is_empty() {
            out.push((k.to_string(), v.trim().to_string()));
        }
    };
    put("subject", h.text("subject"));
    for name in ["from", "sender", "to", "cc", "bcc", "reply-to"] {
        put(name, h.all(name).map(mime::address_line).collect::<Vec<_>>().join(", "));
    }
    if let Some(d) = h.raw("date") {
        match mime::date(d) {
            Some(w) => {
                put("date", w.shown());
                put("date (UTC)", w.utc_line().unwrap_or_default());
                if w.offset.is_none() {
                    put("date zone", "the sender's zone is not said: the time is UTC".into());
                }
            }
            None => put("date", format!("{d} (as written: not a date this reader knows)")),
        }
    }
    put("newsgroups", h.text("newsgroups"));
    put("message id", h.text("message-id"));
    put("in reply to", h.text("in-reply-to"));
    let references = h.raw("references").map_or(0, |r| r.split_whitespace().filter(|t| t.starts_with('<')).count());
    if references > 0 || h.raw("in-reply-to").is_some() {
        put(
            "thread",
            format!(
                "a reply · {}",
                util::counted(references, "earlier message referenced", "earlier messages referenced")
            ),
        );
    } else if h.raw("thread-topic").is_some() {
        put("thread", h.text("thread-topic"));
    }
    put("mailer", [h.text("x-mailer"), h.text("user-agent")].into_iter().find(|v| !v.is_empty()).unwrap_or_default());
    put("organization", h.text("organization"));
    put("list", h.text("list-id"));
    put("unsubscribe", h.text("list-unsubscribe"));
    put("priority", priority(h));
    put("authentication", authentication(h));
    put("spam", spam(h));
    let hops: Vec<&str> = h.all("received").collect();
    if !hops.is_empty() {
        put("received", format!("{} · first: {}", util::counted(hops.len(), "hop", "hops"), hop(hops[hops.len() - 1])));
        if hops.len() > 1 {
            put("last hop", hop(hops[0]));
        }
    }
    put("return path", h.text("return-path"));
    put("delivered to", h.text("delivered-to"));
    out
}

/// One `Received` field as `from A by B · when`.
fn hop(received: &str) -> String {
    let word_after = |key: &str| {
        let mut it = received.split_whitespace();
        it.by_ref().find(|w| w.eq_ignore_ascii_case(key))?;
        it.next().map(|w| w.trim_end_matches(';').to_string())
    };
    let mut out = Vec::new();
    out.extend(word_after("from").map(|w| format!("from {w}")));
    out.extend(word_after("by").map(|w| format!("by {w}")));
    let when = received.rsplit_once(';').and_then(|(_, d)| mime::date(d)).map(|w| w.shown());
    let mut line = out.join(" ");
    if let Some(w) = when {
        line.push_str(&format!(" · {w}"));
    }
    line
}

/// How urgent the sender marked the message, in a word.
fn priority(h: &Headers) -> String {
    let x = h.text("x-priority");
    let word = [h.text("importance"), h.text("priority"), h.text("x-msmail-priority")]
        .into_iter()
        .find(|v| !v.is_empty())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match (x.trim().chars().next(), word.as_str()) {
        (Some('1' | '2'), _) | (_, "high" | "urgent") => "high".into(),
        (Some('4' | '5'), _) | (_, "low" | "non-urgent") => "low".into(),
        _ => String::new(),
    }
}

/// What the receiving server wrote about the sender's proofs: SPF, DKIM
/// and DMARC, each with its result as a word. The server's word, not
/// this reader's check.
fn authentication(h: &Headers) -> String {
    let mut out: Vec<String> = Vec::new();
    for field in h.all("authentication-results").chain(h.all("arc-authentication-results")) {
        for (key, label) in [("spf", "SPF"), ("dkim", "DKIM"), ("dmarc", "DMARC")] {
            if out.iter().any(|o| o.starts_with(label)) {
                continue;
            }
            let lower = field.to_ascii_lowercase();
            let found = lower
                .match_indices(&format!("{key}="))
                .find(|(at, _)| *at == 0 || !lower.as_bytes()[at - 1].is_ascii_alphanumeric());
            if let Some((at, _)) = found {
                let word: String = lower[at + key.len() + 1..].chars().take_while(char::is_ascii_alphabetic).collect();
                if !word.is_empty() {
                    out.push(format!("{label} {word}"));
                }
            }
        }
    }
    if !out.iter().any(|o| o.starts_with("SPF"))
        && let Some(spf) = h.raw("received-spf")
    {
        let word: String = spf.chars().take_while(char::is_ascii_alphabetic).collect();
        if !word.is_empty() {
            out.insert(0, format!("SPF {}", word.to_ascii_lowercase()));
        }
    }
    match out.is_empty() {
        true => String::new(),
        false => format!("{} (as the receiving server wrote)", out.join(" · ")),
    }
}

/// What a spam filter on the way wrote.
fn spam(h: &Headers) -> String {
    let flag = h.text("x-spam-flag").to_ascii_lowercase();
    let status = h.text("x-spam-status");
    let yes = flag.starts_with("yes") || status.to_ascii_lowercase().starts_with("yes");
    let score = status
        .split([' ', ','])
        .find_map(|t| t.strip_prefix("score=").or_else(|| t.strip_prefix("hits=")))
        .map(str::to_string)
        .or_else(|| Some(h.text("x-spam-score")).filter(|s| !s.is_empty()));
    match (yes, flag.is_empty() && status.is_empty(), score) {
        (true, _, Some(s)) => format!("flagged as spam (score {s})"),
        (true, _, None) => "flagged as spam".into(),
        (false, false, Some(s)) => format!("not flagged (score {s})"),
        (false, false, None) => "not flagged".into(),
        (false, true, Some(s)) => format!("score {s}"),
        (false, true, None) => String::new(),
    }
}

/// An Apple Mail file: its first line counts the message's bytes, the
/// message follows, then a property list. `None` when it is not one.
fn emlx(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let line_end = bytes.iter().take(20).position(|b| *b == b'\n')?;
    let count: usize = std::str::from_utf8(&bytes[..line_end]).ok()?.trim().parse().ok()?;
    let start = line_end + 1;
    let end = start.checked_add(count)?.min(bytes.len());
    Some((&bytes[start..end], &bytes[end..]))
}

/// What Apple Mail kept about a message beside it: its flags as words,
/// and when it arrived.
fn apple_facts(plist: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(plist);
    let Some(root) = crate::pimxml::parse(&text) else { return Vec::new() };
    let Some(dict) = root.kid("dict") else { return Vec::new() };
    let mut out = Vec::new();
    for pair in dict.kids.chunks(2) {
        let [k, v] = pair else { continue };
        match (k.text.trim(), v.text.trim().parse::<f64>()) {
            ("flags", Ok(n)) => {
                let n = n as u64;
                let mut words: Vec<&str> = [
                    (0, "read"),
                    (1, "deleted"),
                    (2, "answered"),
                    (3, "encrypted"),
                    (4, "flagged"),
                    (5, "recent"),
                    (6, "draft"),
                    (8, "forwarded"),
                    (9, "redirected"),
                    (23, "signed"),
                    (24, "junk"),
                ]
                .into_iter()
                .filter(|(bit, _)| n >> bit & 1 == 1)
                .map(|(_, w)| w)
                .collect();
                if n & 1 == 0 {
                    words.insert(0, "unread");
                }
                let attachments = n >> 10 & 0x3f;
                let mut v = words.join(", ");
                if attachments > 0 {
                    v.push_str(&format!(" · {attachments} attachments counted"));
                }
                out.push(("Apple Mail flags".to_string(), v));
            }
            ("date-received", Ok(n)) => out.push(("received (Apple Mail)".to_string(), crate::schema::utc(n as i64))),
            _ => {}
        }
    }
    out
}

/// A Maildir file's flags, from the `:2,` its name ends with.
fn maildir_flags(name: &str) -> Option<String> {
    let (_, flags) = name.rsplit_once(":2,").or_else(|| name.rsplit_once("!2,"))?;
    if flags.len() > 12 || !flags.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let words: Vec<&str> = flags
        .chars()
        .filter_map(|c| match c {
            'D' => Some("draft"),
            'F' => Some("flagged"),
            'P' => Some("passed on"),
            'R' => Some("replied"),
            'S' => Some("seen"),
            'T' => Some("trashed"),
            _ => None,
        })
        .collect();
    Some(if words.is_empty() { "none (new)".into() } else { words.join(", ") })
}

/// Whether a line opens a message in an mbox: `From `, a sender, and a
/// date with its year.
pub fn from_line(line: &[u8]) -> bool {
    line.starts_with(b"From ") && line.len() < 512 && line.windows(4).any(|w| w.iter().all(u8::is_ascii_digit))
}

/// How much of a mailbox is read for its table of messages; the count
/// runs over the whole file.
const MBOX_HEAD: usize = 64 << 20;

/// A mailbox: every message as a row — when, who, about what, how big,
/// whether it carries files — and the true count of the whole file.
fn mbox(path: &Path, fmt: &Format) -> Result<Doc, String> {
    use std::io::Read as _;
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut file = std::fs::File::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut head = Vec::new();
    file.by_ref()
        .take(MBOX_HEAD as u64)
        .read_to_end(&mut head)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    // Where each message starts: a `From ` line after an empty one.
    let mut starts = Vec::new();
    let mut blank = true;
    let mut at = 0;
    while at < head.len() {
        let end = head[at..].iter().position(|b| *b == b'\n').map_or(head.len(), |p| at + p);
        let line = head[at..end].strip_suffix(b"\r").unwrap_or(&head[at..end]);
        if blank && from_line(line) {
            starts.push(at);
        }
        blank = line.is_empty();
        at = end + 1;
    }
    // The rest of a big mailbox is counted, a chunk at a time.
    let mut total = starts.len();
    if size > head.len() as u64 {
        let mut buf = vec![0u8; 1 << 20];
        let mut line: Vec<u8> = Vec::new();
        // The head may have ended inside a line.
        let mut whole = head.last() == Some(&b'\n');
        loop {
            let n = file.read(&mut buf).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            if n == 0 {
                break;
            }
            for b in &buf[..n] {
                if *b == b'\n' {
                    let l = line.strip_suffix(b"\r").unwrap_or(&line);
                    if whole && blank && from_line(l) {
                        total += 1;
                    }
                    if whole {
                        blank = l.is_empty();
                    }
                    whole = true;
                    line.clear();
                } else if line.len() < 600 {
                    line.push(*b);
                }
            }
        }
    }
    let mut rows = Vec::new();
    let (mut first, mut last) = (None::<i64>, None::<i64>);
    for (i, start) in starts.iter().enumerate().take(ROW_CAP) {
        let end = starts.get(i + 1).copied().unwrap_or(head.len());
        let message = &head[*start..end];
        let (h, body) = mime::split(message);
        let from_end = message.iter().position(|b| *b == b'\n').unwrap_or(message.len());
        let from_text = String::from_utf8_lossy(&message[..from_end]);
        // The envelope's date stands in for a message that says none.
        let when =
            h.raw("date").and_then(mime::date).or_else(|| mime::date(from_text.splitn(3, ' ').nth(2).unwrap_or("")));
        if let Some(w) = when {
            first = Some(first.map_or(w.utc, |f| f.min(w.utc)));
            last = Some(last.map_or(w.utc, |l| l.max(w.utc)));
        }
        let who = h
            .raw("from")
            .map(mime::addresses)
            .and_then(|a| a.into_iter().next())
            .map(|a| if a.name.is_empty() { a.addr } else { a.name });
        let cut = end == head.len() && size > head.len() as u64;
        rows.push(vec![
            (i + 1).to_string(),
            when.map(|w| w.shown()).unwrap_or_default(),
            who.unwrap_or_else(|| from_text.split(' ').nth(1).unwrap_or("").to_string()),
            h.text("subject"),
            format!("{}{}", if cut { "over " } else { "" }, util::size(message.len() as u64)),
            if carries_files(&h, body) { "yes".into() } else { String::new() },
        ]);
    }
    // A mailbox of one message is that message.
    if total == 1 && size <= MESSAGE_CAP as u64 {
        return message(path, fmt).map(|d| d.note("a mailbox holding one message: shown as the message"));
    }
    if starts.is_empty() {
        return Err("no message starts here: a mailbox's messages each begin with a `From ` line".into());
    }
    let mut doc = fmt.doc(path).meta("size", util::size(size)).meta("messages", total.to_string()).summary(format!(
        "{} · {}",
        fmt.label(),
        util::counted(total, "message", "messages")
    ));
    if let (Some(f), Some(l)) = (first, last) {
        doc = doc.meta("first message", crate::schema::utc(f)).meta("last message", crate::schema::utc(l));
    }
    if rows.len() < total {
        doc = doc.note(format!(
            "{total} messages, counted over the whole file: the first {} are listed{}",
            rows.len(),
            if size > head.len() as u64 {
                format!(" (those in its first {})", util::size(head.len() as u64))
            } else {
                String::new()
            }
        ));
    }
    let columns = ["#", "date", "from", "subject", "size", "files"].map(String::from).to_vec();
    Ok(doc.body(Body::Table { columns, rows, total, mono: false }))
}

/// Whether a message carries attached files: a quick look, not a parse.
fn carries_files(h: &Headers, body: &[u8]) -> bool {
    let ctype = h.raw("content-type").unwrap_or("").to_ascii_lowercase();
    if !ctype.starts_with("multipart/") {
        return !(ctype.is_empty() || ctype.starts_with("text/"));
    }
    // An `attachment` disposition, or a part with a file name.
    body.split(|b| *b == b'\n').any(|line| {
        line.len() < 400 && {
            let l = line.to_ascii_lowercase();
            l.starts_with(b"content-disposition: attachment")
                || l.windows(9).any(|w| w == b"filename=" || w == b"filename*")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta<'a>(doc: &'a Doc, k: &str) -> &'a str {
        doc.meta.iter().find(|m| m.k == k).map_or("", |m| m.v.as_str())
    }

    fn html(doc: &Doc) -> &str {
        match &doc.body {
            Body::Html { html } => html,
            other => panic!("not a page: {other:?}"),
        }
    }

    const MIXED: &str = "Return-Path: <ada@example.org>\r\n\
Received: from mx.example.net (mx.example.net [192.0.2.1]) by in.example.com with ESMTPS; Fri, 4 Dec 2026 09:30:05 +0000\r\n\
Received: from laptop.example.org by mx.example.net with ESMTPSA; Fri, 4 Dec 2026 10:30:01 +0100\r\n\
Authentication-Results: in.example.com; spf=pass smtp.mailfrom=example.org; dkim=pass header.d=example.org; dmarc=fail (p=none)\r\n\
From: =?UTF-8?Q?Ada_Lovelace?= <ada@example.org>\r\n\
To: \"Babbage, Charles\" <charles@example.com>, team@example.com\r\n\
Cc: =?iso-8859-2?Q?=A3ukasz?= <l@example.org>\r\n\
Subject: =?UTF-8?B?UXVhcnRlcmx5IHLDqXN1bcOp?=\r\n =?UTF-8?B?IOKAlCBkcmFmdA==?=\r\n\
Date: Fri, 4 Dec 2026 10:30:00 +0100\r\n\
Message-ID: <m1@example.org>\r\n\
In-Reply-To: <m0@example.com>\r\n\
References: <a@example.com> <m0@example.com>\r\n\
X-Mailer: ExampleMail 1.0\r\n\
X-Priority: 1 (Highest)\r\n\
List-Id: Team list <team.example.com>\r\n\
X-Spam-Status: No, score=-1.2 required=5.0\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"mix\"\r\n\r\n\
--mix\r\n\
Content-Type: multipart/alternative; boundary=\"alt\"\r\n\r\n\
--alt\r\n\
Content-Type: text/plain; charset=utf-8; format=flowed\r\n\r\n\
Plain words \r\nrun on.\r\n\
--alt\r\n\
Content-Type: multipart/related; boundary=\"rel\"\r\n\r\n\
--rel\r\n\
Content-Type: text/html; charset=iso-8859-1\r\n\
Content-Transfer-Encoding: quoted-printable\r\n\r\n\
<html><body><p>Caf=E9 <b>bold</b></p><script>alert(1)</script>=\r\n\
<img src=3D\"cid:logo@example.org\"><img src=3D\"https://tracker.example.net/o.gif\" width=3D1 height=3D1>\
<img src=3D\"http://cdn.example.net/banner.png\"></body></html>\r\n\
--rel\r\n\
Content-Type: image/png\r\n\
Content-ID: <logo@example.org>\r\n\
Content-Transfer-Encoding: base64\r\n\
Content-Disposition: inline; filename=\"logo.png\"\r\n\r\n\
iVBORw0KGgo=\r\n\
--rel--\r\n\
--alt--\r\n\
--mix\r\n\
Content-Type: application/pdf\r\n\
Content-Disposition: attachment; filename*=UTF-8''r%C3%A9sum%C3%A9.pdf\r\n\
Content-Transfer-Encoding: base64\r\n\r\n\
JVBERi0xLjQK\r\n\
--mix--\r\n";

    #[test]
    fn a_message_opens_as_a_message() {
        let p = crate::scratch::file("a.eml", MIXED);
        let doc = read(&p, Some("eml")).unwrap();
        assert_eq!(
            doc.summary,
            "Quarterly résumé — draft — Ada Lovelace → Babbage, Charles +1 · 2026-12-04 10:30:00 +01:00 · 1 attachment"
        );
        assert_eq!(meta(&doc, "from"), "Ada Lovelace <ada@example.org>");
        assert_eq!(meta(&doc, "to"), "\"Babbage, Charles\" <charles@example.com>, team@example.com");
        assert_eq!(meta(&doc, "cc"), "Łukasz <l@example.org>");
        assert_eq!(meta(&doc, "date (UTC)"), "2026-12-04 09:30:00 UTC");
        assert_eq!(meta(&doc, "thread"), "a reply · 2 earlier messages referenced");
        assert_eq!(meta(&doc, "priority"), "high");
        assert_eq!(meta(&doc, "authentication"), "SPF pass · DKIM pass · DMARC fail (as the receiving server wrote)");
        assert_eq!(meta(&doc, "spam"), "not flagged (score -1.2)");
        assert_eq!(
            meta(&doc, "received"),
            "2 hops · first: from laptop.example.org by mx.example.net · 2026-12-04 10:30:01 +01:00"
        );
        assert_eq!(meta(&doc, "last hop"), "from mx.example.net by in.example.com · 2026-12-04 09:30:05 UTC");
        assert_eq!(meta(&doc, "attachments"), "2 files · 17 B · 1 inline");
        assert_eq!(meta(&doc, "mailer"), "ExampleMail 1.0");
        let page = html(&doc);
        assert!(page.contains("Café <b>bold</b>"), "the HTML alternative, in its charset: {page}");
        assert!(
            !page.contains("alert(1)") && !page.contains("tracker.example.net") && !page.contains("cdn.example.net"),
            "{page}"
        );
        assert!(
            page.contains("<img src=\"data:image/png;base64,iVBORw0KGgo=\">"),
            "the cid picture is the message's own: {page}"
        );
        assert!(page.contains("<b>résumé.pdf</b> <i>application/pdf · 9 B</i>"), "{page}");
        assert!(page.contains("<b>logo.png</b> <i>image/png · 8 B · inline</i>"), "{page}");
        assert!(!page.contains("Plain words"), "one alternative is shown, not both");
        assert!(
            doc.notes.iter().any(|n| n.starts_with("2 remote images not loaded (1 invisible: a tracker)")),
            "{:?}",
            doc.notes
        );
    }

    #[test]
    fn plain_text_keeps_its_paragraphs_and_quotes() {
        let mail = "From: a@example.org\nTo: b@example.org\nSubject: Re: plan\nDate: Fri, 4 Dec 2026 09:30:00 -0000\n\
                    Content-Type: text/plain; charset=windows-1251; format=flowed\nContent-Transfer-Encoding: base64\n\n\
                    z/Do4uXyIArs6PAKPiBxdW90ZWQgCj4gbGluZQo+PiBkZWVwCi0tIApzaWcK\n";
        let p = crate::scratch::file("b.eml", mail);
        let doc = read(&p, Some("eml")).unwrap();
        let page = html(&doc);
        assert!(page.contains("Привет мир\n<blockquote class=\"vm-q\">quoted line\n<blockquote class=\"vm-q\">deep\n</blockquote></blockquote>-- \nsig"), "{page}");
        assert_eq!(meta(&doc, "date"), "2026-12-04 09:30:00 UTC");
        assert!(meta(&doc, "date zone").contains("not said"));
        assert_eq!(unflow("a \nb\n> q \n> r\n", true), "ab\n> qr\n");
    }

    #[test]
    fn signed_encrypted_forwarded_and_reported_parts_are_named() {
        let mail = "From: a@example.org\nSubject: fwd\nContent-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=s\n\n\
--s\nContent-Type: multipart/mixed; boundary=m\n\n\
--m\n\nSee below.\nbegin 644 cat.txt\n#0V%T\n`\nend\n\
--m\nContent-Type: message/rfc822\n\nFrom: Carol <carol@example.net>\nSubject: inner subject\nDate: 1 Jan 2026 00:00:00 +0000\n\ninner body\n\
--m\nContent-Type: multipart/report; report-type=delivery-status; boundary=r\n\n\
--r\nContent-Type: message/delivery-status\n\nReporting-MTA: dns; mx.example.net\n\nFinal-Recipient: rfc822; bob@example.com\nAction: failed\nStatus: 5.1.1\n\
--r--\n\
--m\nContent-Type: text/calendar; method=REQUEST\n\nBEGIN:VCALENDAR\nMETHOD:REQUEST\nBEGIN:VEVENT\nSUMMARY:Review\nDTSTART:20261204T093000Z\nORGANIZER;CN=Ada:mailto:ada@example.org\nEND:VEVENT\nEND:VCALENDAR\n\
--m--\n\
--s\nContent-Type: application/pgp-signature\n\nsig\n--s--\n";
        let p = crate::scratch::file("c.eml", mail);
        let doc = read(&p, Some("eml")).unwrap();
        let page = html(&doc);
        assert_eq!(meta(&doc, "security"), "PGP/MIME signed (not verified)");
        assert!(
            page.contains("Forwarded message") && page.contains("inner subject") && page.contains("inner body"),
            "{page}"
        );
        assert!(page.contains("Delivery status") && page.contains("<dt>status</dt><dd>5.1.1</dd>"), "{page}");
        assert!(page.contains("Calendar invitation") && page.contains("Review"), "{page}");
        assert!(page.contains("<b>cat.txt</b> <i>uuencoded file · 3 B</i>") && !page.contains("#0V%T"), "{page}");
        let enc = "From: a@example.org\nContent-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=e\n\n--e\nContent-Type: application/pgp-encrypted\n\nVersion: 1\n--e\nContent-Type: application/octet-stream\n\n-----BEGIN PGP MESSAGE-----\n--e--\n";
        let p = crate::scratch::file("d.eml", enc);
        let doc = read(&p, Some("eml")).unwrap();
        assert_eq!(meta(&doc, "security"), "PGP/MIME encrypted");
        assert!(html(&doc).contains("holds no key"));
    }

    #[test]
    fn apple_mail_and_maildir_files_say_their_flags() {
        let message = "From: a@example.org\nSubject: hi\n\nbody\n";
        let emlx = format!(
            "{}\n{message}<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>date-received</key><integer>1796376600</integer><key>flags</key><integer>8590195729</integer></dict></plist>",
            message.len()
        );
        let p = crate::scratch::file("1.emlx", emlx);
        let doc = read(&p, Some("emlx")).unwrap();
        assert_eq!(meta(&doc, "subject"), "hi");
        assert_eq!(meta(&doc, "received (Apple Mail)"), "2026-12-04 09:30:00 UTC");
        assert!(meta(&doc, "Apple Mail flags").starts_with("read, flagged"), "{}", meta(&doc, "Apple Mail flags"));
        assert!(!html(&doc).contains("plist"));
        let p = crate::scratch::file("1796376600.M1P2.host:2,FS", message);
        assert_eq!(meta(&read(&p, Some("eml")).unwrap(), "Maildir flags"), "flagged, seen");
    }

    #[test]
    fn a_mailbox_lists_its_messages() {
        let mbox = "From ada@example.org Fri Dec  4 09:30:00 2026\nFrom: Ada <ada@example.org>\nSubject: =?utf-8?q?one_=C3=A9?=\nDate: Fri, 4 Dec 2026 09:30:00 +0000\n\nbody\n>From here on, escaped\nFrom the start of a line but no date\n\n\
From bob@example.org Sat Dec  5 10:00:00 2026\nFrom: bob@example.org\nSubject: two\nContent-Type: multipart/mixed; boundary=b\n\n--b\nContent-Disposition: attachment; filename=a.txt\n\nx\n--b--\n\n";
        let p = crate::scratch::file("box.mbox", mbox);
        let doc = read(&p, Some("mbox")).unwrap();
        assert_eq!(doc.summary, "Mailbox · 2 messages");
        let Body::Table { rows, total, .. } = &doc.body else { panic!("no table") };
        assert_eq!(*total, 2);
        assert_eq!(rows[0][1..4], ["2026-12-04 09:30:00 UTC", "Ada", "one é"]);
        assert_eq!(
            (rows[1][1].as_str(), rows[1][2].as_str(), rows[1][5].as_str()),
            ("2026-12-05 10:00:00 UTC", "bob@example.org", "yes")
        );
        assert_eq!(rows[0][5], "");
        assert!(read(&crate::scratch::file("no.mbox", "just text\n"), Some("mbox")).is_err());
    }

    /// Hostile mail: nests, floods, lies and cut files read without a
    /// panic, and say what was left out.
    #[test]
    fn hostile_messages_are_read_without_a_panic() {
        let mut deep = String::from("From: a@example.org\n");
        for i in 0..100 {
            deep.push_str(&format!("Content-Type: multipart/mixed; boundary=b{i}\n\n--b{i}\n"));
        }
        let doc = read(&crate::scratch::file("deep.eml", deep), Some("eml")).unwrap();
        assert!(doc.notes.iter().any(|n| n.contains("nested deeper")), "{:?}", doc.notes);
        let mut nested = String::new();
        for _ in 0..50 {
            nested.push_str("From: a@example.org\nContent-Type: message/rfc822\n\n");
        }
        nested.push_str("Subject: nadir\n\nend\n");
        assert!(!html(&read(&crate::scratch::file("n.eml", nested), Some("eml")).unwrap()).contains("nadir"));
        for junk in [
            &b""[..],
            b"\n\n\n",
            b"From: \xff\xfe\n\n\xff",
            b"Content-Type: multipart/mixed\n\nno boundary",
            b"12\nshort",
        ] {
            read(&crate::scratch::file("j.eml", junk), Some("eml")).unwrap();
            read(&crate::scratch::file("j.emlx", junk), Some("emlx")).unwrap();
        }
    }
}
