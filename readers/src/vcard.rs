//! Contacts: vCard 2.1, 3.0 and 4.0 files, LDIF directory exports and
//! Windows `.contact` files — one card a person, sorted by name, with
//! every phone, address and date labelled as the file labels it.

use crate::ical::{Prop, content_lines, unescape};
use crate::mime;
use crate::registry::{self, Format};
use crate::schema::{Body, Card, Doc};
use crate::util;
use std::path::Path;

/// The most cards one file shows (the true count is still said).
const CARD_CAP: usize = 5000;

/// Read a file of the contacts family.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("vcard").unwrap());
    let bytes = crate::read_file(path)?;
    let (text, encoding) = util::decode(&bytes);
    let text = util::lf(&text);
    let doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64)).meta("encoding", encoding);
    match fmt.id {
        "ldif" => ldif(doc, fmt, &text),
        "wincontact" => windows_contact(doc, fmt, &text),
        _ => vcards(doc, fmt, &text),
    }
}

/// A vCard file: one card per `VCARD`, sorted by name.
fn vcards(mut doc: Doc, fmt: &Format, text: &str) -> Result<Doc, String> {
    let mut people: Vec<Vec<Prop>> = Vec::new();
    let mut cur: Option<Vec<Prop>> = None;
    for p in content_lines(text) {
        match (p.name.as_str(), p.value.trim().eq_ignore_ascii_case("VCARD")) {
            ("BEGIN", true) => cur = Some(Vec::new()),
            ("END", true) => people.extend(cur.take()),
            _ => {
                if let Some(props) = cur.as_mut() {
                    props.push(p);
                }
            }
        }
    }
    // A file cut inside its last card still gives it.
    people.extend(cur.take().filter(|p| !p.is_empty()));
    if people.is_empty() {
        return Err("no contact here: a vCard begins BEGIN:VCARD".into());
    }
    let mut versions: Vec<String> = people
        .iter()
        .filter_map(|p| p.iter().find(|x| x.name == "VERSION"))
        .map(|v| v.value.trim().to_string())
        .collect();
    versions.sort();
    versions.dedup();
    let photos = people.iter().flatten().filter(|p| p.name == "PHOTO").count();
    let mut cards: Vec<Card> = people.iter().map(|p| card(p)).collect();
    cards.sort_by_key(|c| c.title.to_lowercase());
    let total = cards.len();
    doc = doc.meta("contacts", total.to_string());
    if !versions.is_empty() {
        doc = doc.meta("vCard version", versions.join(", "));
    }
    if photos > 0 {
        doc = doc.meta("photos", photos.to_string());
    }
    if total > CARD_CAP {
        doc = doc.note(format!("{total} contacts: the first {CARD_CAP} by name are shown"));
        cards.truncate(CARD_CAP);
    }
    Ok(doc
        .summary(format!("{} · {}", fmt.label(), util::counted(total, "contact", "contacts")))
        .body(Body::Cards { cards }))
}

/// A property's types as the file wrote them: `cell, work`, lowercase,
/// without the words that are not a kind (`pref` is said as preferred).
fn types(p: &Prop) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut preferred = p.param("PREF").is_some();
    for (k, v) in &p.params {
        if k != "TYPE" {
            continue;
        }
        for t in v.split(',').map(|t| t.trim().to_ascii_lowercase()).filter(|t| !t.is_empty()) {
            match t.as_str() {
                "pref" => preferred = true,
                "voice" | "internet" | "quoted-printable" | "base64" | "b" | "x400" => {}
                _ if !out.contains(&t) => out.push(t),
                _ => {}
            }
        }
    }
    if preferred {
        out.push("preferred".into());
    }
    out
}

/// A structured value's parts (`;` between them, `\;` not one), each unescaped.
fn parts(value: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                out.last_mut().unwrap().push('\\');
                out.last_mut().unwrap().extend(chars.next());
            }
            ';' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out.iter().map(|p| unescape(p).trim().to_string()).collect()
}

/// A vCard date as a person reads it: `1815-12-10`, `12-10 (no year)`,
/// a date-time with its time; anything else as written.
fn date(v: &str) -> String {
    let v = v.trim();
    let digits: String = v.chars().take_while(|c| *c != 'T' && *c != 't').filter(char::is_ascii_digit).collect();
    let time = v.split_once(['T', 't']).map(|(_, t)| t.trim());
    let day = match (v.starts_with("--"), digits.len()) {
        (true, 4) => format!("{}-{} (no year)", &digits[..2], &digits[2..]),
        (false, 8) => format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..]),
        _ => return v.to_string(),
    };
    match time.filter(|t| t.len() >= 4 && !t.starts_with("0000")) {
        Some(t) => {
            let d: String = t.chars().filter(char::is_ascii_digit).take(4).collect();
            let zone = if t.ends_with(['Z', 'z']) { " UTC" } else { " (zone not said)" };
            if d.len() == 4 { format!("{day} {}:{}{zone}", &d[..2], &d[2..]) } else { day }
        }
        None => day,
    }
}

/// What an embedded or linked object is: `embedded JPEG, 12.3 KB`, or
/// its link, which is shown and never fetched.
fn media(p: &Prop) -> String {
    let v = p.value.trim();
    let lower = v.get(..8).unwrap_or(v).to_ascii_lowercase();
    if lower.starts_with("http")
        || p.param("VALUE").is_some_and(|x| x.eq_ignore_ascii_case("uri") || x.eq_ignore_ascii_case("url"))
            && !lower.starts_with("data:")
    {
        return format!("a link, not loaded: {v}");
    }
    let (kind, data) = match v.strip_prefix("data:").and_then(|d| d.split_once(',')) {
        Some((head, data)) => (head.split(';').next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string(), data),
        None => (types(p).into_iter().find(|t| t != "preferred").unwrap_or_default(), v),
    };
    let size = data.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=').count() as u64 * 3 / 4;
    let kind = if kind.is_empty() { "data".to_string() } else { kind.to_ascii_uppercase() };
    format!("embedded {kind}, {}", util::size(size))
}

/// One contact as a card.
fn card(props: &[Prop]) -> Card {
    let get = |name: &str| props.iter().find(|p| p.name == name);
    // Apple labels a grouped property with a sibling `X-ABLabel`.
    let label_of = |p: &Prop| {
        props
            .iter()
            .find(|l| !p.group.is_empty() && l.group == p.group && l.name == "X-ABLABEL")
            .map(|l| l.text().trim_start_matches("_$!<").trim_end_matches(">!$_").to_ascii_lowercase())
    };
    let structured = get("N").map(|n| {
        let n = parts(&n.value);
        // family; given; additional; prefixes; suffixes
        [3, 1, 2, 0, 4]
            .iter()
            .filter_map(|i| n.get(*i))
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    });
    let org = get("ORG").map(|o| parts(&o.value).into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "));
    let title = [
        get("FN").map(Prop::text),
        structured.clone(),
        org.clone(),
        get("EMAIL").map(Prop::text),
        get("TEL").map(Prop::text),
    ]
    .into_iter()
    .flatten()
    .map(|t| t.trim().to_string())
    .find(|t| !t.is_empty())
    .unwrap_or_else(|| "(no name)".into());
    let mut lines: Vec<String> = Vec::new();
    let mut put = |label: &str, kinds: Vec<String>, v: String| {
        let v = v.trim();
        if !v.is_empty() {
            let kinds = if kinds.is_empty() { String::new() } else { format!(" ({})", kinds.join(", ")) };
            lines.push(format!("{label}{kinds}: {v}"));
        }
    };
    let labelled = |p: &Prop| {
        let mut t = types(p);
        t.extend(label_of(p).filter(|l| !t.contains(l)));
        t
    };
    if let Some(n) = structured.filter(|n| *n != title) {
        put("name", vec![], n);
    }
    // In the order a person asks: who, where they work, how to reach
    // them, where they live, dates, the rest.
    for want in [
        "NICKNAME",
        "ORG",
        "TITLE",
        "ROLE",
        "TEL",
        "EMAIL",
        "IMPP",
        "ADR",
        "LABEL",
        "URL",
        "BDAY",
        "ANNIVERSARY",
        "GENDER",
        "CATEGORIES",
        "KIND",
        "MEMBER",
        "RELATED",
        "LANG",
        "TZ",
        "GEO",
        "PHOTO",
        "LOGO",
        "SOUND",
        "KEY",
        "NOTE",
        "REV",
    ] {
        for p in props.iter().filter(|p| p.name == want) {
            match want {
                "ORG" => put("company", vec![], org.clone().unwrap_or_default()),
                "TITLE" => put("title", vec![], p.text()),
                "ROLE" => put("role", vec![], p.text()),
                "NICKNAME" => put("nickname", vec![], p.text()),
                "TEL" => put("phone", labelled(p), p.text().trim_start_matches("tel:").to_string()),
                "EMAIL" => put("email", labelled(p), p.text()),
                "IMPP" => put("chat", labelled(p), p.text()),
                "ADR" => {
                    // box; extended; street; city; region; code; country
                    let a = parts(&p.value).into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
                    put("address", labelled(p), a.replace('\n', ", "));
                }
                "LABEL" if get("ADR").is_none() => put("address", labelled(p), p.text().replace('\n', ", ")),
                "LABEL" => {}
                "URL" => put("site", labelled(p), p.text()),
                "BDAY" => put("birthday", vec![], date(&p.value)),
                "ANNIVERSARY" => put("anniversary", vec![], date(&p.value)),
                "GENDER" => put(
                    "gender",
                    vec![],
                    match p.value.trim().split(';').next().unwrap_or("") {
                        "M" => "male".into(),
                        "F" => "female".into(),
                        "O" => "other".into(),
                        "N" => "none".into(),
                        "U" => "unknown".into(),
                        other => other.to_string(),
                    },
                ),
                "CATEGORIES" => put("categories", vec![], p.text().replace(',', ", ")),
                "KIND" => put("kind", vec![], p.text().to_ascii_lowercase()),
                "MEMBER" => put("member", vec![], p.text()),
                "RELATED" => put("related", labelled(p), p.text()),
                "LANG" => put("language", vec![], p.text()),
                "TZ" => put("time zone", vec![], p.text()),
                "GEO" => put("position", vec![], p.text().trim_start_matches("geo:").replace(';', ", ")),
                "PHOTO" => put("photo", vec![], media(p)),
                "LOGO" => put("logo", vec![], media(p)),
                "SOUND" => put("sound", vec![], media(p)),
                "KEY" => put("public key", vec![], media(p)),
                "NOTE" => put("note", vec![], p.text()),
                "REV" => put("updated", vec![], date(&p.value)),
                _ => {}
            }
        }
    }
    // What other programs add under their own names: accounts and dates.
    for p in props {
        let (label, v) = match p.name.as_str() {
            "X-AIM" | "X-ICQ" | "X-JABBER" | "X-MSN" | "X-YAHOO" | "X-SKYPE" | "X-SKYPE-USERNAME" | "X-GADUGADU"
            | "X-GTALK" | "X-QQ" => (format!("chat ({})", p.name[2..].to_ascii_lowercase()), p.text()),
            "X-SOCIALPROFILE" => (format!("profile ({})", types(p).join(", ")), p.text()),
            "X-ANNIVERSARY" | "X-EVOLUTION-ANNIVERSARY" => ("anniversary".to_string(), date(&p.value)),
            "X-ABDATE" => (label_of(p).unwrap_or_else(|| "date".into()), date(&p.value)),
            "X-ABRELATEDNAMES" => (label_of(p).unwrap_or_else(|| "related".into()), p.text()),
            "X-PHONETIC-FIRST-NAME" | "X-PHONETIC-LAST-NAME" => ("said".to_string(), p.text()),
            "X-MANAGER" | "X-ASSISTANT" | "X-SPOUSE" => (p.name[2..].to_ascii_lowercase(), p.text()),
            _ => continue,
        };
        put(&label, vec![], v);
    }
    let kind = get("KIND")
        .map(|k| k.text().to_ascii_lowercase())
        .filter(|k| k == "group" || k == "org")
        .unwrap_or_else(|| "contact".into());
    Card { kind, title, lines }
}

/// An LDIF export: one card per entry — its name, then every attribute
/// as the directory holds it; a change record says what it changes. A
/// password attribute's value is never shown.
fn ldif(mut doc: Doc, fmt: &Format, text: &str) -> Result<Doc, String> {
    // Unfold: a line starting with one space continues the last.
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        match (line.strip_prefix(' '), lines.last_mut()) {
            (Some(rest), Some(last)) if !last.is_empty() => last.push_str(rest),
            _ => lines.push(line.to_string()),
        }
    }
    let mut cards: Vec<Card> = Vec::new();
    let mut entry: Vec<(String, String)> = Vec::new();
    let mut total = 0usize;
    let mut changes = 0usize;
    let mut flush = |entry: &mut Vec<(String, String)>| {
        let fields = std::mem::take(entry);
        let get = |k: &str| fields.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone());
        let Some(dn) = get("dn") else { return };
        total += 1;
        let change = get("changetype");
        changes += usize::from(change.is_some());
        if cards.len() >= CARD_CAP {
            return;
        }
        let title = [get("cn"), get("displayName"), get("o"), get("ou")]
            .into_iter()
            .flatten()
            .next()
            .unwrap_or_else(|| dn.clone());
        let mut out = vec![format!("dn: {dn}")];
        // One line per attribute: its values together, in file order.
        let mut names: Vec<&str> = Vec::new();
        for (k, _) in &fields {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(k)) && !k.eq_ignore_ascii_case("dn") {
                names.push(k);
            }
        }
        for name in names {
            let values: Vec<&str> =
                fields.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect();
            out.push(format!("{name}: {}", values.join(", ")));
        }
        let kind = change.map_or("entry".to_string(), |c| format!("change: {c}"));
        cards.push(Card { kind, title, lines: out });
    };
    for line in lines.iter().map(|l| l.as_str()) {
        if line.is_empty() {
            flush(&mut entry);
            continue;
        }
        if line.starts_with('#') || line == "-" {
            continue;
        }
        let Some((name, rest)) = line.split_once(':') else { continue };
        let name = name.trim().to_string();
        let lower = name.to_ascii_lowercase();
        // The file's own first line is no attribute of an entry.
        if lower == "version" && entry.is_empty() {
            continue;
        }
        let value = if lower.contains("password") || lower == "unicodepwd" {
            "(a credential: not shown)".to_string()
        } else if let Some(b64) = rest.strip_prefix(':') {
            let bytes = mime::base64(b64.trim().as_bytes());
            match String::from_utf8(bytes) {
                Ok(s) if !s.chars().any(|c| c.is_control() && c != '\n') => s,
                Ok(s) => format!("({} of binary data)", util::size(s.len() as u64)),
                Err(e) => format!("({} of binary data)", util::size(e.as_bytes().len() as u64)),
            }
        } else if let Some(url) = rest.strip_prefix('<') {
            format!("(read from {}: not loaded)", url.trim())
        } else {
            rest.trim().to_string()
        };
        entry.push((name, value));
    }
    flush(&mut entry);
    if total == 0 {
        return Err("no entry here: an LDIF entry begins with its `dn:`".into());
    }
    doc = doc.meta("entries", total.to_string());
    if changes > 0 {
        doc = doc.meta("change records", changes.to_string());
    }
    if total > CARD_CAP {
        doc = doc.note(format!("{total} entries: the first {CARD_CAP} are shown"));
    }
    Ok(doc
        .summary(format!("{} · {}", fmt.label(), util::counted(total, "entry", "entries")))
        .body(Body::Cards { cards }))
}

/// A Windows `.contact` file: the one person it holds.
fn windows_contact(doc: Doc, fmt: &Format, text: &str) -> Result<Doc, String> {
    let root = crate::pimxml::parse(text)
        .filter(|r| r.name == "contact")
        .ok_or("no contact here: the root element is not a Windows contact")?;
    let all = |name: &str| {
        let mut out = Vec::new();
        root.all(name, &mut out);
        out
    };
    // What a labelled item is for: `Preferred`, `Business`, `Cellular`…
    let labels = |el: &crate::pimxml::El| {
        let mut l = Vec::new();
        el.all("Label", &mut l);
        l.iter().map(|x| x.text.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()).collect::<Vec<_>>()
    };
    let mut lines: Vec<String> = Vec::new();
    let mut put = |label: &str, kinds: Vec<String>, v: String| {
        if !v.trim().is_empty() {
            let kinds = if kinds.is_empty() { String::new() } else { format!(" ({})", kinds.join(", ")) };
            lines.push(format!("{label}{kinds}: {}", v.trim()));
        }
    };
    let names = all("Name");
    let name = names.first();
    let title = name
        .map(|n| match n.t("FormattedName") {
            "" => [n.t("Prefix"), n.t("GivenName"), n.t("MiddleName"), n.t("FamilyName"), n.t("Suffix")]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
            f => f.to_string(),
        })
        .filter(|t| !t.is_empty());
    put("nickname", vec![], name.map(|n| n.t("NickName").to_string()).unwrap_or_default());
    for p in all("Position") {
        put(
            "company",
            labels(p),
            [p.t("Company"), p.t("Department")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
        );
        put("title", vec![], p.t("JobTitle").to_string());
    }
    for p in all("PhoneNumber") {
        put("phone", labels(p), p.t("Number").to_string());
    }
    for e in all("EmailAddress") {
        put("email", labels(e), e.t("Address").to_string());
    }
    for a in all("PhysicalAddress") {
        let v = ["Street", "Locality", "Region", "PostalCode", "Country"]
            .into_iter()
            .map(|k| a.t(k))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        put("address", labels(a), v);
    }
    for u in all("Url") {
        put("site", labels(u), u.t("Value").to_string());
    }
    for d in all("Date") {
        let kinds = labels(d);
        let v = d.t("Value");
        put(
            if kinds.iter().any(|k| k.contains("birth")) { "birthday" } else { "date" },
            vec![],
            v.get(..10).unwrap_or(v).to_string(),
        );
    }
    put("gender", vec![], root.t("Gender").to_string());
    put("note", vec![], root.t("Notes").to_string());
    let photos = all("Photo").len();
    if photos > 0 {
        put("photo", vec![], util::counted(photos, "picture", "pictures"));
    }
    let title = title.or_else(|| lines.first().cloned()).ok_or("no contact here: it names no one")?;
    Ok(doc
        .meta("contacts", "1")
        .summary(format!("{} · {title}", fmt.label()))
        .body(Body::Cards { cards: vec![Card { kind: "contact".into(), title, lines }] }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards(doc: &Doc) -> &[Card] {
        match &doc.body {
            Body::Cards { cards } => cards,
            other => panic!("no cards: {other:?}"),
        }
    }

    #[test]
    fn contacts_keep_every_labelled_line() {
        let vcf = "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Lovelace;Ada;Augusta;Countess;\r\nFN:Ada Lovelace\r\nORG:Analytical Engines;Research\r\nTITLE:Mathematician\r\n\
TEL;TYPE=CELL,VOICE;TYPE=pref:+1 555 0100\r\nTEL;TYPE=WORK:+1 555 0101\r\nitem1.EMAIL;TYPE=INTERNET:ada@example.org\r\nitem1.X-ABLabel:_$!<Other>!$_\r\n\
ADR;TYPE=HOME:;;12 St James's Square\\, flat 2;London;;SW1;UK\r\nBDAY:1815-12-10\r\nX-ABDATE;TYPE=pref:2026-12-04\r\nURL:https://example.org/ada\r\n\
PHOTO;ENCODING=b;TYPE=JPEG:/9j/4AAQSkZJRgABAQ\r\n AAAQABAAD/2w==\r\nCATEGORIES:friends,math\r\nNOTE:First line\\nsecond\\; still\r\nX-SKYPE:ada.l\r\nREV:20261204T093000Z\r\nEND:VCARD\r\n\
BEGIN:VCARD\r\nVERSION:2.1\r\nN;CHARSET=ISO-8859-2;ENCODING=QUOTED-PRINTABLE:=A3ukasz;Jan\r\nTEL;HOME;VOICE:555 0102\r\nNOTE;ENCODING=QUOTED-PRINTABLE:long=\r\n note=0D=0Atwo\r\nBDAY:--1204\r\nEND:VCARD\r\n\
BEGIN:VCARD\r\nVERSION:4.0\r\nKIND:group\r\nFN:Zebra club\r\nMEMBER:mailto:ada@example.org\r\nMEMBER:urn:uuid:1\r\nPHOTO:https://example.org/z.png\r\nTEL;VALUE=uri;TYPE=\"voice,home\";PREF=1:tel:+1-555-0103\r\nEND:VCARD\r\n";
        let p = crate::scratch::file("a.vcf", vcf);
        let doc = read(&p, Some("vcard")).unwrap();
        assert_eq!(doc.summary, "vCard · 3 contacts");
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map_or("", |m| m.v.as_str());
        assert_eq!((meta("vCard version"), meta("photos")), ("2.1, 3.0, 4.0", "2"));
        let c = cards(&doc);
        assert_eq!(
            c.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(),
            ["Ada Lovelace", "Jan Łukasz", "Zebra club"]
        );
        let ada = &c[0].lines;
        for want in [
            "name: Countess Ada Augusta Lovelace",
            "company: Analytical Engines, Research",
            "title: Mathematician",
            "phone (cell, preferred): +1 555 0100",
            "phone (work): +1 555 0101",
            "email (other): ada@example.org",
            "address (home): 12 St James's Square, flat 2, London, SW1, UK",
            "birthday: 1815-12-10",
            "date: 2026-12-04",
            "site: https://example.org/ada",
            "photo: embedded JPEG, 22 B",
            "categories: friends, math",
            "note: First line\nsecond; still",
            "chat (skype): ada.l",
            "updated: 2026-12-04 09:30 UTC",
        ] {
            assert!(ada.iter().any(|l| l == want), "{want:?} not in {ada:#?}");
        }
        assert_eq!(c[1].lines, ["phone (home): 555 0102", "birthday: 12-04 (no year)", "note: long note\ntwo"]);
        assert_eq!(c[2].kind, "group");
        assert_eq!(
            c[2].lines,
            [
                "phone (home, preferred): +1-555-0103",
                "kind: group",
                "member: mailto:ada@example.org",
                "member: urn:uuid:1",
                "photo: a link, not loaded: https://example.org/z.png"
            ]
        );
    }

    #[test]
    fn a_directory_export_lists_its_entries_and_hides_passwords() {
        let ldif = "version: 1\n# a comment\ndn: cn=Ada Lovelace,ou=People,dc=example,dc=org\nobjectClass: inetOrgPerson\nobjectClass: person\ncn: Ada Lovelace\nmail: ada@example.org\n\
description:: Q2Fmw6k=\nuserPassword: {SSHA}c2VjcmV0\njpegPhoto:: /9j/4AAQ\ntelephoneNumber: +1 555\n  0100\n\n\
dn: cn=Bob,dc=example,dc=org\nchangetype: modify\nreplace: mail\nmail: bob@example.org\n-\n";
        let p = crate::scratch::file("a.ldif", ldif);
        let doc = read(&p, Some("ldif")).unwrap();
        assert_eq!(doc.summary, "LDIF directory export · 2 entries");
        let c = cards(&doc);
        assert_eq!(c[0].title, "Ada Lovelace");
        assert_eq!(
            c[0].lines,
            [
                "dn: cn=Ada Lovelace,ou=People,dc=example,dc=org",
                "objectClass: inetOrgPerson, person",
                "cn: Ada Lovelace",
                "mail: ada@example.org",
                "description: Café",
                "userPassword: (a credential: not shown)",
                "jpegPhoto: (6 B of binary data)",
                "telephoneNumber: +1 555 0100",
            ]
        );
        assert_eq!((c[1].kind.as_str(), c[1].title.as_str()), ("change: modify", "cn=Bob,dc=example,dc=org"));
        assert!(!format!("{doc:?}").contains("c2VjcmV0"), "the credential never leaves the reader");
    }

    #[test]
    fn a_windows_contact_is_one_card() {
        let xml = "<?xml version=\"1.0\"?><c:contact c:Version=\"1\" xmlns:c=\"http://schemas.microsoft.com/Contact\"><c:NameCollection><c:Name><c:FormattedName>Ada Lovelace</c:FormattedName><c:GivenName>Ada</c:GivenName></c:Name></c:NameCollection>\
<c:EmailAddressCollection><c:EmailAddress><c:Address>ada@example.org</c:Address><c:LabelCollection><c:Label>Preferred</c:Label></c:LabelCollection></c:EmailAddress></c:EmailAddressCollection>\
<c:PhoneNumberCollection><c:PhoneNumber><c:Number>+1 555 0100</c:Number><c:LabelCollection><c:Label>Cellular</c:Label></c:LabelCollection></c:PhoneNumber></c:PhoneNumberCollection>\
<c:PhysicalAddressCollection><c:PhysicalAddress><c:Street>12 Square</c:Street><c:Locality>London</c:Locality><c:Country>UK</c:Country><c:LabelCollection><c:Label>Personal</c:Label></c:LabelCollection></c:PhysicalAddress></c:PhysicalAddressCollection>\
<c:PositionCollection><c:Position><c:Company>Engines</c:Company><c:JobTitle>Analyst</c:JobTitle></c:Position></c:PositionCollection>\
<c:DateCollection><c:Date><c:Value>1815-12-10T00:00:00Z</c:Value><c:LabelCollection><c:Label>wab:Birthday</c:Label></c:LabelCollection></c:Date></c:DateCollection><c:Notes>Met at the fair</c:Notes></c:contact>";
        let p = crate::scratch::file("Ada.contact", xml);
        let doc = read(&p, Some("wincontact")).unwrap();
        assert_eq!(doc.summary, "Windows contact · Ada Lovelace");
        assert_eq!(
            cards(&doc)[0].lines,
            [
                "company: Engines",
                "title: Analyst",
                "phone (cellular): +1 555 0100",
                "email (preferred): ada@example.org",
                "address (personal): 12 Square, London, UK",
                "birthday: 1815-12-10",
                "note: Met at the fair"
            ]
        );
    }

    #[test]
    fn hostile_contacts_do_not_panic() {
        for text in [
            "",
            "BEGIN:VCARD",
            "BEGIN:VCARD\nN:;;;;;;;;\nBDAY:--\nPHOTO:data:\nADR:\\\nEND:VCARD",
            "dn:",
            "dn:: !!!\n\n",
            "<contact",
            "<c:contact xmlns:c='x'/>",
            "BEGIN:VCARD\nTEL;;;==:\nREV:T\nBDAY:1T2\n",
        ] {
            _ = read(&crate::scratch::file("h.vcf", text), Some("vcard"));
            _ = read(&crate::scratch::file("h.ldif", text), Some("ldif"));
            _ = read(&crate::scratch::file("h.contact", text), Some("wincontact"));
        }
    }
}
