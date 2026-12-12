//! How the `pim` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length.

use super::Hit;

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB).
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(b"\x78\x9f\x3e\x22") {
        return Some(("tnef", "TNEF signature"));
    }
    if head.get(..8).is_some_and(|p| p.eq_ignore_ascii_case(b"magnet:?")) {
        return Some(("magnet", "a magnet link"));
    }
    if head.starts_with(b"OFXHEADER:") || find(&head[..head.len().min(2048)], b"<OFX>") {
        return Some(("ofx", "an OFX header"));
    }
    if [&b"!type:"[..], b"!account", b"!option:"]
        .iter()
        .any(|p| head.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p)))
    {
        return Some(("qif", "a QIF section header"));
    }
    // A SWIFT statement: its reference first, then the account and a balance or a line.
    let start = top(head);
    if (head.starts_with(b":20:") || head.starts_with(b"{1:F01"))
        && find(start, b"\n:25:")
        && (find(start, b"\n:60") || find(start, b"\n:61:"))
    {
        return Some(("mt940", "a SWIFT statement's fields"));
    }
    // Bencoding: a dictionary whose first key's length follows.
    if head.first() == Some(&b'd') && head.get(1).is_some_and(u8::is_ascii_digit) {
        let start = &head[..head.len().min(64 * 1024)];
        if find(start, b"11:file-format22:libtorrent resume file") {
            return Some(("fastresume", "a libtorrent resume file"));
        }
        // A torrent with no announce key first: its info dictionary says it.
        if find(start, b"4:infod") && find(start, b"12:piece lengthi") {
            return Some(("torrent", "a torrent's info dictionary"));
        }
    }
    mail(head)
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        // A message's property streams, named in the directory (UTF-16).
        "doc" => wide(head, "__substg1.0_").then_some(("msg", "Outlook message properties")),
        // Text behind a byte order mark, or rows that only look like a table.
        "txt" | "csv" | "tsv" => {
            let own = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
            mail(own)
                .or_else(|| holidays(head))
                .or_else(|| records(&String::from_utf8_lossy(&own[..own.len().min(64 * 1024)])))
        }
        "json" => (find(top(head), b"\"roots\"") && find(top(head), b"\"bookmark_bar\""))
            .then_some(("bookmarks-chrome", "Chrome's bookmark roots")),
        "xml" => [
            (&b"schemas.microsoft.com/Contact"[..], ("wincontact", "a Windows contact's namespace")),
            (b"<smses", ("sms-backup", "an SMS backup's root")),
            (b"<calls count", ("sms-backup", "a call backup's root")),
            (b"urn:iso:std:iso:20022:tech:xsd:camt.05", ("camt", "an ISO 20022 cash management namespace")),
            (b"<OFX>", ("ofx", "an OFX element")),
        ]
        .into_iter()
        .find(|(needle, _)| find(top(head), needle))
        .map(|(_, hit)| hit),
        // The first vCalendar says its version; everything else is the same.
        "ical" => find(top(head), b"\nVERSION:1.0").then_some(("vcs", "a vCalendar 1.0 file")),
        _ => None,
    }
}

/// A ZIP the core could not name: its members' names, and its
/// `mimetype` member's first bytes (empty when it has none).
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    // A directory export opens with its version or its first entry's name.
    let ldif = text.strip_prefix("version: 1").map_or(text, str::trim_start);
    if ldif.starts_with("dn: ") || ldif.starts_with("dn:: ") {
        return Some((("ldif", "a directory entry's dn"), false));
    }
    holidays(text.as_bytes()).or_else(|| records(text)).map(|hit| (hit, false))
}

/// The head's first 4 KB: where a root element or a first key stands.
fn top(head: &[u8]) -> &[u8] {
    &head[..head.len().min(4096)]
}

/// Personal records told by their text: a bookmark file's doctype, a
/// chat export's dated lines, an e-reader's clippings.
fn records(text: &str) -> Option<Hit> {
    let text = text.trim_start_matches('\u{feff}');
    if text.get(..35).is_some_and(|d| d.eq_ignore_ascii_case("<!DOCTYPE NETSCAPE-Bookmark-file-1>")) {
        return Some(("bookmarks-html", "a Netscape bookmark file's doctype"));
    }
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).take(6).collect();
    // The first line is a message, and so is at least one more of the next few
    // (a file of one line is told by its name alone).
    let dated = lines.iter().filter(|l| crate::records::whatsapp_line(l).is_some()).count();
    if dated >= 2 && lines.first().is_some_and(|l| crate::records::whatsapp_line(l).is_some()) {
        return Some(("whatsapp", "a chat export's dated lines"));
    }
    if lines.get(1).is_some_and(|l| l.starts_with("- Your ") && l.contains(" | ")) && text.contains("\n==========") {
        return Some(("kindle-clippings", "a Kindle's clippings"));
    }
    None
}

/// Whether `needle` stands in `head`.
fn find(head: &[u8], needle: &[u8]) -> bool {
    head.windows(needle.len()).any(|w| w == needle)
}

/// An Outlook holiday list (often UTF-16): `[Country] count`, then a
/// `name,yyyy/m/d` line.
fn holidays(head: &[u8]) -> Option<Hit> {
    let (text, _) = crate::util::decode(&head[..head.len().min(4096) & !1]);
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let (first, second) = (lines.next()?, lines.next()?);
    let count = first.strip_prefix('[')?.split_once(']')?.1.trim();
    let date: Vec<&str> = second.rsplit_once(',')?.1.trim().split('/').collect();
    let dated = date.len() == 3
        && date[0].len() == 4
        && date.iter().all(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
    (!count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()) && dated)
        .then_some(("hol", "a holiday list's country and dates"))
}

/// Whether `needle` stands in `head` as UTF-16 (little-endian).
fn wide(head: &[u8], needle: &str) -> bool {
    let w: Vec<u8> = needle.encode_utf16().flat_map(u16::to_le_bytes).collect();
    head.windows(w.len()).any(|x| x == w)
}

/// An internet message by its header block: every line down to the
/// first empty one is a field or a field's continuation, and at least
/// two of them are fields only mail has. A `From ` line with a date
/// before them is a mailbox's. The bytes need not be UTF-8: old mail is
/// 8-bit.
fn mail(head: &[u8]) -> Option<Hit> {
    const OWN: [&str; 10] = [
        "from",
        "to",
        "subject",
        "date",
        "received",
        "message-id",
        "mime-version",
        "return-path",
        "delivered-to",
        "newsgroups",
    ];
    let head = &head[..head.len().min(32 * 1024)];
    let mut lines = head.split(|b| *b == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l)).peekable();
    let first = *lines.peek()?;
    let boxed = crate::mail::from_line(first);
    if boxed {
        // `git format-patch` writes a mailbox's shape around a patch: its
        // separator's date is always this one, and it is a patch.
        if first.ends_with(b"Mon Sep 17 00:00:00 2001") {
            return None;
        }
        lines.next();
    }
    let mut seen: Vec<&str> = Vec::new();
    let (mut fields, mut ended, mut archive) = (0, false, false);
    for line in lines.take(400) {
        if line.is_empty() {
            ended = true;
            break;
        }
        if matches!(line[0], b' ' | b'\t') && fields > 0 {
            continue;
        }
        let colon = line.iter().position(|b| *b == b':')?;
        let name = &line[..colon];
        if name.is_empty()
            || !name[0].is_ascii_alphabetic()
            || !name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        {
            return None;
        }
        fields += 1;
        let name = String::from_utf8_lossy(name).to_ascii_lowercase();
        // A page a browser saved is a MIME file and no message.
        archive |= name == "snapshot-content-location" || (name == "from" && line.windows(8).any(|w| w == b"Saved by"));
        if let Some(own) = OWN.iter().find(|o| **o == name).filter(|o| !seen.contains(*o)) {
            seen.push(own);
        }
    }
    // A head cut inside a long header block has not reached its end yet.
    if seen.len() < 2 || archive || !(ended || head.len() >= 32 * 1024) {
        return None;
    }
    Some(match (boxed, seen.contains(&"newsgroups") && !seen.contains(&"to")) {
        (true, _) => ("mbox", "a mailbox's From line and a message's header fields"),
        (false, true) => ("nws", "a news article's header fields"),
        (false, false) => ("eml", "a message's header fields"),
    })
}

#[cfg(test)]
mod tests {
    use crate::detect::detect_name;

    fn id(name: &str, bytes: &[u8]) -> &'static str {
        detect_name(bytes, name).format.id
    }

    #[test]
    fn mail_is_told_by_its_header_block() {
        let mail = b"Return-Path: <a@example.org>\r\nReceived: from x by y; Fri, 4 Dec 2026 09:30:00 +0000\r\n\tfolded\r\nFrom: a@example.org\r\nSubject: hi\r\n\r\nbody\r\n";
        for name in ["a.eml", "a.txt", "1796376600.M1P2.host:2,S", "noext"] {
            assert_eq!(id(name, mail), "eml", "{name}");
        }
        // Old mail is 8-bit: no UTF-8, still a message.
        assert_eq!(
            id("x", b"From: J\xfcrgen <j@example.org>\nTo: b@example.org\nSubject: Gr\xfc\xdfe\n\ntext\n"),
            "eml"
        );
        assert_eq!(id("x", b"\xef\xbb\xbfFrom: a@example.org\nDate: Fri, 4 Dec 2026 09:30:00 +0000\n\nx"), "eml");
        assert_eq!(id("a.nws", b"From: a@example.org\nNewsgroups: comp.lang.rust\nSubject: hi\n\nx"), "nws");
        assert_eq!(id("x", b"From: a@example.org\nNewsgroups: comp.lang.rust\nSubject: hi\n\nx"), "nws");
        let mbox = b"From a@example.org Fri Dec  4 09:30:00 2026\nFrom: a@example.org\nSubject: one\n\nbody\n";
        assert_eq!(id("Inbox", mbox), "mbox");
        assert_eq!(id("old.mbox", mbox), "mbox");
        // By name alone when the content says nothing.
        assert_eq!(id("empty.eml", b"just words\n"), "eml");
    }

    #[test]
    fn what_only_looks_like_mail_is_left_alone() {
        // One mail field is a memo; prose with a colon is prose.
        assert_eq!(id("memo.txt", b"Subject: lunch\nWhere: the usual\n\nSee you.\n"), "txt");
        assert_eq!(id("notes.txt", b"From: the desk of nobody\nthis line is no field\n\n"), "txt");
        assert_eq!(id("a.md", b"Date: 2026\nTitle: x\n\n# Post\n"), "markdown");
        // A patch `git format-patch` wrote is a patch.
        let patch = b"From 0123456789abcdef0123456789abcdef01234567 Mon Sep 17 00:00:00 2001\nFrom: A <a@example.org>\nDate: Fri, 4 Dec 2026 09:30:00 +0000\nSubject: [PATCH] x\n\n---\n";
        assert_eq!(id("0001-x.patch", patch), "diff");
        // A page a browser saved is the office reader's.
        let mht = b"From: <Saved by Blink>\nSnapshot-Content-Location: https://example.org/\nSubject: Page\nDate: Fri, 4 Dec 2026 09:30:00 +0000\nMIME-Version: 1.0\nContent-Type: multipart/related; type=\"text/html\"; boundary=\"x\"\n\n--x\n";
        assert_ne!(id("page.mht", mht), "eml");
    }

    #[test]
    fn calendars_and_tasks_are_told_apart() {
        assert_eq!(id("a.ics", b"BEGIN:VCALENDAR\nVERSION:2.0\nEND:VCALENDAR\n"), "ical");
        assert_eq!(id("a.ics", b"BEGIN:VCALENDAR\r\nVERSION:1.0\r\nEND:VCALENDAR\r\n"), "vcs");
        assert_eq!(id("a.vcs", b"BEGIN:VCALENDAR\nVERSION:1.0\nEND:VCALENDAR\n"), "vcs");
        let hol = "[Exampleland] 1\r\nMidwinter,2026/12/21\r\n";
        assert_eq!(id("a.hol", hol.as_bytes()), "hol");
        assert_eq!(id("list.txt", hol.as_bytes()), "hol");
        let mut wide = vec![0xff, 0xfe];
        wide.extend(hol.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(id("a.hol", &wide), "hol");
        assert_eq!(id("a.ini", b"[section] 1\nkey=value, and more\n"), "ini");
        assert_eq!(id("todo.txt", b"(A) Call Bob +house\nx 2026-12-03 Pay rent\n"), "todotxt");
        assert_eq!(id("done.txt", b"x 2026-12-03 Pay rent\n"), "todotxt");
        assert_eq!(detect_name(b"(A) Call Bob\n", "todo.txt").mismatch(), None);
        assert_eq!(id("notes.txt", b"(A) Call Bob +house\n"), "txt");
    }

    #[test]
    fn contacts_are_told_by_their_content() {
        assert_eq!(id("a.txt", b"version: 1\n\ndn: cn=Ada,dc=example,dc=org\ncn: Ada\n"), "ldif");
        assert_eq!(id("a.ldif", b"dn: cn=Ada,dc=example,dc=org\ncn: Ada\n"), "ldif");
        let contact =
            b"<?xml version=\"1.0\"?><c:contact xmlns:c=\"http://schemas.microsoft.com/Contact\"></c:contact>";
        assert_eq!(id("Ada.contact", contact), "wincontact");
        assert_eq!(id("Ada.xml", contact), "wincontact");
        assert_eq!(id("other.contact", b"<?xml version=\"1.0\"?><a/>"), "wincontact");
        assert_eq!(id("a.vcf", b"BEGIN:VCARD\nVERSION:3.0\nEND:VCARD\n"), "vcard");
    }

    #[test]
    fn torrents_links_and_resume_files_are_told_apart() {
        assert_eq!(
            id("x", b"d8:announce17:http://t.example/4:infod6:lengthi1e4:name1:t12:piece lengthi16e6:pieces0:ee"),
            "torrent"
        );
        assert_eq!(
            id("x.bin", b"d10:created by4:test4:infod6:lengthi1e4:name1:t12:piece lengthi16e6:pieces0:ee"),
            "torrent"
        );
        assert_eq!(id("x.fastresume", b"d11:file-format22:libtorrent resume file9:info-hash0:e"), "fastresume");
        assert_eq!(id("x", b"d11:file-format22:libtorrent resume file9:info-hash0:e"), "fastresume");
        assert_eq!(id("link.txt", b"magnet:?xt=urn:btih:b163f5d7fb2d1da4114fafad70b021407eb7ff26&dn=x\n"), "magnet");
        assert_eq!(id("a.magnet", b"magnet:?xt=urn:btih:b163f5d7fb2d1da4114fafad70b021407eb7ff26\n"), "magnet");
        assert_eq!(id("words.txt", b"dinner at 8\n"), "txt");
    }

    #[test]
    fn personal_records_are_told_by_their_content() {
        assert_eq!(
            id("bookmarks.html", b"<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<TITLE>Bookmarks</TITLE>\n<DL><p>\n</DL>"),
            "bookmarks-html"
        );
        assert_eq!(id("page.html", b"<!DOCTYPE html><html><body>x</body></html>"), "html");
        assert_eq!(
            id("Bookmarks", b"{\"roots\":{\"bookmark_bar\":{\"children\":[],\"type\":\"folder\"}},\"version\":1}"),
            "bookmarks-chrome"
        );
        assert_eq!(id("data.json", b"{\"roots\":[1,2]}"), "json");
        let chat = b"04/12/2026, 09:30 - Ada: hi\n04/12/2026, 09:31 - Bob: yo\n04/12/2026, 09:32 - Ada: ok\n";
        assert_eq!(id("WhatsApp Chat with Bob.txt", chat), "whatsapp");
        assert_eq!(id("_chat.txt", b"[04.12.26, 09:30:15] Ada: Hi\n"), "whatsapp");
        assert_eq!(id("log.txt", b"2026-12-04 09:30 - started\nand then some words\nmore words\n"), "txt");
        let clip = b"A Book (An Author)\n- Your Highlight on page 1 | Added on Friday, December 4, 2026 9:30:00 AM\n\nwords\n==========\n";
        assert_eq!(id("My Clippings.txt", clip), "kindle-clippings");
        assert_eq!(id("notes.txt", clip), "kindle-clippings");
        assert_eq!(id("sms.xml", b"<?xml version='1.0'?>\n<smses count=\"1\"><sms body=\"x\"/></smses>"), "sms-backup");
        assert_eq!(
            id("s.xml", b"<?xml version=\"1.0\"?><Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.02\"/>"),
            "camt"
        );
        assert_eq!(id("a.ofx", b"OFXHEADER:100\nDATA:OFXSGML\n\n<OFX>\n"), "ofx");
        assert_eq!(id("a.qfx", b"<?xml version=\"1.0\"?><?OFX OFXHEADER=\"200\"?><OFX></OFX>"), "ofx");
        assert_eq!(id("a.txt", b"!Type:Bank\nD12/04/26\nT-1.00\n^\n"), "qif");
        assert_eq!(id("a.qif", b"D12/04/26\n^\n"), "qif");
        assert_eq!(id("a.sta", b":20:STMT\n:25:DE00/EUR\n:28C:1/1\n:60F:C261203EUR1,00\n"), "mt940");
        assert_eq!(id("x.txt", b":20: is where it begins\n"), "txt");
    }

    #[test]
    fn outlook_files_are_told_by_their_bytes() {
        let msg = crate::msg::tests::sample_msg();
        assert_eq!(id("a.msg", &msg), "msg");
        assert_eq!(id("renamed.doc", &msg), "msg");
        let tnef = crate::msg::tests::sample_tnef();
        assert_eq!(id("winmail.dat", &tnef), "tnef");
        assert_eq!(id("attachment.bin", &tnef), "tnef");
        assert_eq!(detect_name(&tnef, "winmail.dat").mismatch(), None);
        // An OLE2 file with no message in it keeps its name's word.
        let mut ole = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec();
        ole.resize(1024, 0);
        assert_eq!(id("t.oft", &ole), "oft");
        assert_eq!(id("t.msg", &ole), "msg");
    }
}
