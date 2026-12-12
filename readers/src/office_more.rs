//! Documents with a text format of their own: SYLK and DIF sheets, and
//! a web page saved whole as MHTML.

use crate::office_kit::{Grid, Pics, Resolve, Rich, clean_html, look, unbase64, workbook};
use crate::office_numfmt;
use crate::schema::Doc;
use crate::sig::Hit;
use crate::util;
use std::collections::HashMap;

/// Read one of this module's formats (`id`) from the file's `bytes`.
pub fn read(doc: Doc, id: &str, bytes: &[u8]) -> Result<Doc, String> {
    match id {
        "slk" => sylk(doc, &util::decode(bytes).0),
        "dif" => dif(doc, &util::decode(bytes).0),
        "mht" => mht(doc, bytes),
        _ => Err(format!("{}: this reader does not open it", doc.summary)),
    }
}

/// A SYLK record's fields: split at `;`, where `;;` is a `;` of the text.
fn sylk_fields(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ';' if chars.peek() == Some(&';') => {
                chars.next();
                out.last_mut().expect("never empty").push(';');
            }
            ';' => out.push(String::new()),
            c => out.last_mut().expect("never empty").push(c),
        }
    }
    out
}

/// A SYLK sheet: its cells where their records place them, numbers by
/// the formats the file lists, formulas as written (in R1C1 form).
fn sylk(doc: Doc, text: &str) -> Result<Doc, String> {
    if !text.trim_start().starts_with("ID;") {
        return Err("SYLK sheet: it does not start with an ID record".into());
    }
    let mut grid = Grid::new("Sheet");
    let mut formats: Vec<String> = Vec::new();
    let mut cell_format: HashMap<(usize, usize), usize> = HashMap::new();
    let (mut row, mut col, mut default) = (1usize, 1usize, None::<usize>);
    // Formats may be assigned before or after the cells: numbers wait.
    let mut numbers: Vec<(usize, usize, f64)> = Vec::new();
    for line in text.lines().take(4_000_000) {
        let fields = sylk_fields(line.trim_end_matches('\r'));
        let field = |letter: char| fields[1..].iter().find(|f| f.starts_with(letter)).map(|f| &f[1..]);
        let place = |row: &mut usize, col: &mut usize| {
            for (letter, slot) in [('Y', &mut *row), ('X', &mut *col)] {
                if let Some(n) =
                    fields[1..].iter().find(|f| f.starts_with(letter)).and_then(|f| f[1..].parse::<usize>().ok())
                {
                    *slot = n.max(1);
                }
            }
        };
        match fields[0].as_str() {
            "P" => formats.push(field('P').unwrap_or("General").to_string()),
            "F" => {
                let had =
                    (fields[1..].iter().any(|f| f.starts_with('X')), fields[1..].iter().any(|f| f.starts_with('Y')));
                place(&mut row, &mut col);
                let index = fields[1..].iter().find(|f| f.starts_with('P')).and_then(|f| f[1..].parse::<usize>().ok());
                match (index, had) {
                    (Some(i), (true, true)) if cell_format.len() < 400_000 => {
                        cell_format.insert((row, col), i);
                    }
                    (Some(i), (false, false)) => default = Some(i),
                    _ => {}
                }
            }
            "C" => {
                place(&mut row, &mut col);
                let (r, c) = (row - 1, col - 1);
                if let Some(value) = field('K') {
                    match value.strip_prefix('"') {
                        Some(quoted) => grid.set(r, c, quoted.strip_suffix('"').unwrap_or(quoted).to_string()),
                        None => match value.parse::<f64>() {
                            Ok(n) => numbers.push((row, col, n)),
                            Err(_) => grid.set(r, c, value.to_string()),
                        },
                    }
                }
                if let Some(formula) = field('E') {
                    grid.formula(r, c, format!("={formula}"));
                }
            }
            "E" => break,
            _ => {}
        }
    }
    for (row, col, n) in numbers {
        let code = cell_format
            .get(&(row, col))
            .copied()
            .or(default)
            .and_then(|i| formats.get(i))
            .map_or("General", String::as_str);
        grid.set(row - 1, col - 1, office_numfmt::format(n, code, false));
    }
    Ok(workbook(doc, "SYLK sheet", vec![grid]))
}

/// A DIF table: its tuples as rows, a number as written, a string
/// without its quotes.
fn dif(doc: Doc, text: &str) -> Result<Doc, String> {
    let mut lines = text.lines().map(|l| l.trim_end_matches('\r'));
    let mut title = String::new();
    // The header: a topic, its numbers, its string; `DATA` ends it.
    loop {
        let (Some(topic), Some(_numbers), Some(string)) = (lines.next(), lines.next(), lines.next()) else {
            return Err("Data Interchange Format: its DATA section is missing".into());
        };
        match topic.trim() {
            "TABLE" => title = string.trim().trim_matches('"').to_string(),
            "DATA" => break,
            _ => {}
        }
    }
    let mut grid = Grid::new(if title.is_empty() { "Table".to_string() } else { title.clone() });
    let (mut row, mut col, mut started) = (0usize, 0usize, false);
    while let (Some(head), Some(string)) = (lines.next(), lines.next()) {
        let (kind, number) = head.split_once(',').unwrap_or((head, ""));
        match kind.trim() {
            "-1" => match string.trim() {
                "BOT" => {
                    row += usize::from(started);
                    (col, started) = (0, true);
                }
                _ => break,
            },
            "0" => {
                // `V` is a number; anything else names what stands there.
                let shown = match string.trim() {
                    "V" => number.trim().to_string(),
                    "NA" => "#N/A".to_string(),
                    "ERROR" => "#ERROR".to_string(),
                    other => other.to_string(),
                };
                grid.set(row, col, shown);
                col += 1;
            }
            "1" => {
                let s = string.trim();
                let s = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(s);
                grid.set(row, col, s.replace("\"\"", "\""));
                col += 1;
            }
            _ => {}
        }
    }
    let doc = if title.is_empty() { doc } else { doc.meta("title", title) };
    Ok(workbook(doc, "Data Interchange Format", vec![grid]))
}

/// One part of a MIME message: its headers (names lowercase) and body.
struct Part<'a> {
    headers: Vec<(String, String)>,
    body: &'a [u8],
}

impl Part<'_> {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// The body as its transfer encoding undoes.
    fn bytes(&self) -> Vec<u8> {
        match self.header("content-transfer-encoding").unwrap_or("").trim().to_ascii_lowercase().as_str() {
            "base64" => unbase64(&String::from_utf8_lossy(self.body)).unwrap_or_default(),
            "quoted-printable" => unquote(self.body),
            _ => self.body.to_vec(),
        }
    }
}

/// Quoted-printable undone: `=XX` is a byte, `=` at a line's end joins it
/// to the next.
fn unquote(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i] != b'=' {
            out.push(b[i]);
            i += 1;
            continue;
        }
        match (b.get(i + 1), b.get(i + 2)) {
            (Some(b'\r'), Some(b'\n')) => i += 3,
            (Some(b'\n'), _) => i += 2,
            (Some(h), Some(l)) if h.is_ascii_hexdigit() && l.is_ascii_hexdigit() => {
                let hex = [*h, *l];
                out.push(u8::from_str_radix(std::str::from_utf8(&hex).unwrap_or("0"), 16).unwrap_or(b'?'));
                i += 3;
            }
            _ => {
                out.push(b'=');
                i += 1;
            }
        }
    }
    out
}

/// A part's headers and body: headers end at the first empty line, a
/// line that starts with a space continues the one before.
fn part(b: &[u8]) -> Part<'_> {
    let end = b.windows(4).position(|w| w == b"\r\n\r\n").map(|p| (p, p + 4));
    let end = end.or_else(|| b.windows(2).position(|w| w == b"\n\n").map(|p| (p, p + 2)));
    let (head, body) = end.map_or((b, &b[b.len()..]), |(head, body)| (&b[..head], &b[body..]));
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in String::from_utf8_lossy(&head[..head.len().min(64 * 1024)]).lines() {
        if line.starts_with([' ', '\t']) {
            if let Some((_, v)) = headers.last_mut() {
                v.push(' ');
                v.push_str(line.trim());
            }
        } else if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    Part { headers, body }
}

/// A header's parameter (`boundary="x"`), its quotes dropped.
fn param<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    let lower = header.to_ascii_lowercase();
    let at = lower.find(&format!("{name}="))? + name.len() + 1;
    let rest = &header[at..];
    Some(match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next().unwrap_or(quoted),
        None => rest.split([';', ' ']).next().unwrap_or(rest),
    })
}

/// A header's encoded words (`=?utf-8?B?…?=`, `=?utf-8?Q?…?=`) read.
fn words(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(at) = rest.find("=?") {
        let fields: Vec<&str> = rest[at + 2..].splitn(4, '?').collect();
        let [_charset, kind, data, after] = fields.as_slice() else { break };
        let Some(after) = after.strip_prefix('=') else { break };
        let bytes = match kind.to_ascii_uppercase().as_str() {
            "B" => unbase64(data).unwrap_or_default(),
            _ => unquote(data.replace('_', " ").as_bytes()),
        };
        out.push_str(&rest[..at]);
        out.push_str(&util::decode(&bytes).0);
        // White space between two encoded words is not text.
        rest = if after.trim_start().starts_with("=?") { after.trim_start() } else { after };
    }
    out.push_str(rest);
    out
}

/// What the saved page's references become: pictures from the archive's
/// own parts, links to places in this page; the rest goes nowhere.
struct Saved<'a> {
    /// Parts by their location and by `cid:` name.
    parts: &'a HashMap<String, Vec<u8>>,
    base: &'a str,
    look: &'a HashMap<String, String>,
    pics: Pics,
}

impl Resolve for Saved<'_> {
    fn img(&mut self, src: &str) -> Option<String> {
        let bytes = match src.strip_prefix("data:") {
            Some(data) => unbase64(data.split_once(";base64,")?.1)?,
            None => {
                let found = self.parts.get(src).or_else(|| {
                    // A relative reference, against the page's own place.
                    let dir = self.base.rsplit_once('/').map_or("", |(dir, _)| dir);
                    self.parts.get(&format!("{dir}/{src}"))
                });
                found?.clone()
            }
        };
        self.pics.url(&bytes)
    }

    fn href(&mut self, href: &str) -> Option<String> {
        href.starts_with('#').then(|| href.to_string())
    }

    fn id(&mut self, id: &str) -> Option<String> {
        Some(id.to_string())
    }

    fn class(&mut self, class: &str) -> Option<String> {
        let mut words: Vec<&str> =
            class.split_ascii_whitespace().filter_map(|c| self.look.get(c)).flat_map(|w| w.split(' ')).collect();
        words.sort_unstable();
        words.dedup();
        (!words.is_empty()).then(|| words.join(" "))
    }
}

/// A web page saved whole: its HTML part cleaned, with the pictures the
/// archive carries; where it was saved from, and when.
fn mht(doc: Doc, bytes: &[u8]) -> Result<Doc, String> {
    let whole = part(bytes);
    let kind = whole.header("content-type").unwrap_or_default().to_string();
    let boundary = param(&kind, "boundary").map(|b| format!("--{b}"));
    // The parts between the boundary lines; a message with none is its own part.
    let mut parts: Vec<Part<'_>> = Vec::new();
    match &boundary {
        Some(mark) => {
            let mark = mark.as_bytes();
            let mut starts: Vec<usize> = Vec::new();
            let mut at = 0usize;
            while let Some(p) = whole.body[at..].windows(mark.len()).position(|w| w == mark) {
                starts.push(at + p);
                at += p + mark.len();
                if starts.len() > 10_000 {
                    break;
                }
            }
            for pair in starts.windows(2) {
                let raw = &whole.body[pair[0] + mark.len()..pair[1]];
                let raw = raw.strip_prefix(b"\r\n").or_else(|| raw.strip_prefix(b"\n")).unwrap_or(raw);
                let raw = raw.strip_suffix(b"\r\n").or_else(|| raw.strip_suffix(b"\n")).unwrap_or(raw);
                parts.push(part(raw));
            }
        }
        None => parts.push(part(bytes)),
    }
    let is = |p: &Part<'_>, kind: &str| {
        p.header("content-type").is_some_and(|t| t.trim().to_ascii_lowercase().starts_with(kind))
    };
    let Some(root) = parts.iter().position(|p| is(p, "text/html")) else {
        return Err("MHTML web archive: it holds no HTML part".into());
    };
    let mut held: HashMap<String, Vec<u8>> = HashMap::new();
    let mut css = String::new();
    let mut budget = util::EXPAND_CAP as usize;
    for (i, p) in parts.iter().enumerate() {
        if i == root {
            continue;
        }
        let body = p.bytes();
        if body.len() > budget {
            break;
        }
        budget -= body.len();
        if is(p, "text/css") {
            if css.len() < 1024 * 1024 {
                css.push_str(&util::decode(&body).0);
                css.push('\n');
            }
            continue;
        }
        if !is(p, "image/") {
            continue;
        }
        if let Some(id) = p.header("content-id") {
            held.insert(format!("cid:{}", id.trim().trim_matches(['<', '>'])), body.clone());
        }
        if let Some(place) = p.header("content-location") {
            held.insert(place.trim().to_string(), body);
        }
    }
    let page = &parts[root];
    let html = util::decode(&page.bytes()).0;
    let from = whole
        .header("snapshot-content-location")
        .or_else(|| page.header("content-location"))
        .unwrap_or_default()
        .trim()
        .to_string();
    let look = look(&css);
    let mut rich = Rich::default();
    let mut saved = Saved { parts: &held, base: &from, look: &look, pics: Pics::default() };
    clean_html(&html, &mut saved, &mut rich);
    // The pictures were counted where they were resolved.
    let unresolved = rich.pics.cut;
    rich.pics = saved.pics;
    rich.pics.cut += unresolved;
    let mut doc = doc;
    for (name, key) in [("subject", "title"), ("date", "saved")] {
        if let Some(v) = whole.header(name).map(words).filter(|v| !v.trim().is_empty()) {
            doc = doc.meta(key, v.trim().chars().take(300).collect::<String>());
        }
    }
    if !from.is_empty() {
        doc = doc.meta("saved from", from.chars().take(500).collect::<String>());
    }
    let pictures = held.len();
    let doc = doc.meta("parts", parts.len().to_string()).summary(format!(
        "MHTML web archive · {} · {}",
        util::counted(rich.words(), "word", "words"),
        util::counted(rich.pics.shown, "picture", "pictures")
    ));
    let doc = if pictures == 0 && html.contains("<img") {
        doc.note("the archive carries none of the page's pictures")
    } else {
        doc
    };
    let doc = doc
        .note("the page's own scripts and styles are not run or applied: its text, structure and pictures are shown");
    Ok(rich.into_doc(doc, ""))
}

/// By signature, when no core signature matched.
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// A closer look at what the core named `id`.
pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// A ZIP the core could not name, by its members and its `mimetype`.
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead: a SYLK sheet by its ID record, a DIF
/// table by its header, a saved web page by what a browser writes first.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    let head = &text[..text.char_indices().nth(2048).map_or(text.len(), |(i, _)| i)];
    if head.starts_with("ID;P") && head.lines().nth(1).is_some_and(|l| l.len() >= 2 && l.as_bytes()[1] == b';') {
        return Some((("slk", "its ID record"), false));
    }
    let mut lines = head.lines().map(str::trim_end);
    if lines.next() == Some("TABLE") && lines.next() == Some("0,1") && lines.next().is_some_and(|l| l.starts_with('"'))
    {
        return Some((("dif", "its TABLE header"), false));
    }
    let lower = head.to_ascii_lowercase();
    let saved = lower.contains("snapshot-content-location:")
        || lower.starts_with("from: <saved by")
        || lower.starts_with("from: \"saved by");
    (saved && lower.contains("multipart/related")).then_some((("mht", "a browser's saved-page headers"), false))
}

#[cfg(test)]
mod tests {
    use crate::office::read;
    use crate::schema::{Body, Doc};

    fn sheet(doc: &Doc) -> &crate::schema::Sheet {
        match &doc.body {
            Body::Sheets { sheets } => &sheets[0],
            other => panic!("not sheets: {other:?}"),
        }
    }

    /// A SYLK sheet: cells where their records place them (a row or
    /// column not said stays), a `;;` in a text, numbers by the listed
    /// formats, a formula as written.
    #[test]
    fn a_sylk_sheet_reads_its_cells_formats_and_formulas() {
        let slk = "ID;PWXL;N;E\r\nP;PGeneral\r\nP;P0.00%\r\nF;P1;Y2;X2\r\nC;Y1;X1;K\"Name;; kind\"\r\nC;X2;K\"Share\"\r\nC;Y2;X1;K\"a;;b\"\r\nC;X2;K0.125\r\nC;Y3;X2;K42;ESUM(R[-2]C:R[-1]C)\r\nC;X1;KTRUE\r\nE\r\nC;Y9;X9;K\"after the end\"\r\n";
        assert_eq!(crate::detect::detect_name(slk.as_bytes(), "x.txt").format.id, "slk");
        let p = crate::scratch::file("a.slk", slk);
        let doc = read(&p, Some("slk")).unwrap();
        let s = sheet(&doc);
        assert_eq!(s.rows, [["Name; kind", "Share"], ["a;b", "12.50%"], ["TRUE", "42"]]);
        assert_eq!(
            (s.formulas.len(), s.formulas[0].text.as_str(), s.formulas[0].row, s.formulas[0].col),
            (1, "=SUM(R[-2]C:R[-1]C)", 2, 1)
        );
        let p = crate::scratch::file("b.slk", "no sheet");
        assert!(read(&p, Some("slk")).is_err());
        for cut in 0..slk.len() {
            let p = crate::scratch::file("cut.slk", &slk[..cut]);
            let _ = read(&p, Some("slk"));
        }
    }

    /// A DIF table: tuples as rows, numbers as written, strings with
    /// their doubled quotes undone, the special values named.
    #[test]
    fn a_dif_table_reads_its_tuples() {
        let dif = "TABLE\r\n0,1\r\n\"Budget\"\r\nVECTORS\r\n0,2\r\n\"\"\r\nTUPLES\r\n0,2\r\n\"\"\r\nDATA\r\n0,0\r\n\"\"\r\n-1,0\r\nBOT\r\n1,0\r\n\"Name\"\r\n1,0\r\n\"Say \"\"hi\"\"\"\r\n-1,0\r\nBOT\r\n0,42.5\r\nV\r\n0,0\r\nNA\r\n-1,0\r\nEOD\r\n1,0\r\n\"after\"\r\n";
        assert_eq!(crate::detect::detect_name(dif.as_bytes(), "x.txt").format.id, "dif");
        let p = crate::scratch::file("a.dif", dif);
        let doc = read(&p, Some("dif")).unwrap();
        let s = sheet(&doc);
        assert_eq!(
            (s.name.as_str(), &s.rows),
            ("Budget", &vec![vec!["Name".to_string(), "Say \"hi\"".into()], vec!["42.5".into(), "#N/A".into()]])
        );
        let p = crate::scratch::file("b.dif", "TABLE\r\n0,1\r\n");
        assert!(read(&p, Some("dif")).is_err());
        for cut in 0..dif.len() {
            let p = crate::scratch::file("cut.dif", &dif[..cut]);
            let _ = read(&p, Some("dif"));
        }
    }

    /// A saved web page: its HTML part (quoted-printable undone) cleaned
    /// of scripts, its pictures from the archive's own parts by place
    /// and by `cid:`, a class's look from its style sheet part, where
    /// it was saved from; a picture the archive lacks is said.
    #[test]
    fn a_saved_web_page_shows_its_page_and_pictures() {
        let mht = "From: <Saved by Blink>\r\nSnapshot-Content-Location: https://example.com/a/page.html\r\nSubject: =?utf-8?Q?Caf=C3=A9_page?=\r\nDate: Mon, 1 Jan 2024 10:00:00 -0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/related;\r\n\ttype=\"text/html\";\r\n\tboundary=\"----Mark--x\"\r\n\r\n\r\n------Mark--x\r\nContent-Type: text/html\r\nContent-Transfer-Encoding: quoted-printable\r\nContent-Location: https://example.com/a/page.html\r\n\r\n<html><head><title>T</title><script>evil()</script></head><body><h1 id=3D\"top\">Caf=C3=A9</h1><p class=3D\"strong\" onclick=3D\"x()\">Soft =\r\nwrapped <a href=3D\"#top\">up</a> <a href=3D\"https://example.com/other\">out</a></p><img src=3D\"https://example.com/a/one.png\"><img src=3D\"cid:two@x\"><img src=3D\"three.png\"><img src=3D\"https://elsewhere.test/no.png\"></body></html>\r\n------Mark--x\r\nContent-Type: image/png\r\nContent-Transfer-Encoding: base64\r\nContent-Location: https://example.com/a/one.png\r\n\r\niVBORw0KGgo=\r\n------Mark--x\r\nContent-Type: image/png\r\nContent-Transfer-Encoding: base64\r\nContent-ID: <two@x>\r\n\r\niVBORw0K\r\nGgo=\r\n------Mark--x\r\nContent-Type: image/png\r\nContent-Transfer-Encoding: base64\r\nContent-Location: https://example.com/a/three.png\r\n\r\niVBORw0KGgo=\r\n------Mark--x\r\nContent-Type: text/css\r\nContent-Location: https://example.com/a/s.css\r\n\r\n.strong{font-weight:bold}\r\n------Mark--x--\r\n";
        assert_eq!(crate::detect::detect_name(mht.as_bytes(), "x.txt").format.id, "mht");
        let p = crate::scratch::file("a.mht", mht);
        let doc = read(&p, Some("mht")).unwrap();
        let Body::Html { html } = &doc.body else { panic!("{:?}", doc.body) };
        let h = html.split_once("<body").unwrap().1;
        assert!(h.contains("<h1 id=\"top\">Café</h1><p class=\"b\">Soft wrapped <a href=\"#top\">up</a> <a title=\"https://example.com/other\">out</a></p>"), "{h}");
        assert_eq!(h.matches("<img src=\"data:image/png;base64,iVBORw0KGgo=\"").count(), 3, "{h}");
        assert!(
            h.contains("[picture not shown]")
                && !h.contains("evil")
                && !h.contains("onclick")
                && !h.contains("elsewhere"),
            "{h}"
        );
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!(
            (meta("title"), meta("saved from"), meta("parts")),
            (Some("Café page"), Some("https://example.com/a/page.html"), Some("5"))
        );
        assert!(doc.summary.starts_with("MHTML web archive · 8 words · 3 pictures"), "{}", doc.summary);
        // A mail is not a saved page; a message with no HTML says so.
        let mail = "From: a@example.com\r\nTo: b@example.com\r\nMIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=\"x\"\r\n\r\n--x\r\nContent-Type: text/plain\r\n\r\nhi\r\n--x--\r\n";
        assert_ne!(crate::detect::detect_name(mail.as_bytes(), "x.txt").format.id, "mht");
        let p = crate::scratch::file("b.mht", mail);
        assert!(read(&p, Some("mht")).is_err());
        for cut in (0..mht.len()).step_by(5) {
            let p = crate::scratch::file("cut.mht", &mht.as_bytes()[..cut]);
            let _ = read(&p, Some("mht"));
        }
    }
}
