//! Rich Text Format, drawn as the document it is: groups and control
//! words read for headings, emphasis, lists, tables, links, notes,
//! pictures and the document's own facts.

use crate::office_kit::{PICTURE_BUDGET, Rich, button_text, cp1252, esc, html_text};
use crate::office_ooxml::Frame;
use crate::schema::{Body, Doc, TEXT_CAP};
use crate::sig::Hit;
use crate::util;
use std::collections::HashMap;

/// Where a group's text goes.
#[derive(Clone, Debug, PartialEq)]
enum Dest {
    Body,
    /// Not shown: a font table, a color table, a destination not known.
    Skip,
    Info(&'static str),
    Stylesheet,
    FieldInst,
    Pict,
    /// The literal bullet or number of a list item.
    Marker,
}

/// What ends with a group.
#[derive(Clone, Debug, PartialEq)]
enum End {
    Nothing,
    Link,
    Field,
    Note,
    Aside(&'static str),
    Pict,
    Style,
}

#[derive(Clone, Debug)]
struct State {
    b: bool,
    i: bool,
    u: bool,
    s: bool,
    sup: bool,
    sub: bool,
    hidden: bool,
    dest: Dest,
    end: End,
    /// How many characters stand in for a `\u` one.
    uc: usize,
}

#[derive(Default)]
struct Para {
    inline: String,
    style: usize,
    outline: Option<u8>,
    align: &'static str,
    in_table: bool,
    list: usize,
    level: usize,
    marker: String,
}

/// One place the document is being written: the body, a note, a header.
#[derive(Default)]
struct Out {
    frame: Frame,
    para: Para,
    row: Vec<String>,
    rows: Vec<Vec<String>>,
}

struct Rtf {
    rich: Rich,
    outs: Vec<Out>,
    styles: HashMap<usize, String>,
    style_now: (usize, String),
    info: Vec<(&'static str, String)>,
    notes: Vec<String>,
    asides: Vec<(&'static str, String)>,
    /// Open fields' instructions.
    fields: Vec<String>,
    pict: Vec<u8>,
    pict_hex: Option<u8>,
    code_page: u32,
    /// A `\u` high surrogate waiting for its low half.
    high: Option<u16>,
    paragraphs: usize,
    tables: usize,
    written: usize,
}

impl Rtf {
    fn out(&mut self) -> &mut Out {
        let at = self.outs.len() - 1;
        &mut self.outs[at]
    }

    /// Text in the state's emphasis, into the open paragraph.
    fn text(&mut self, st: &State, text: &str) {
        match &st.dest {
            Dest::Body if !st.hidden => {
                self.written += text.len();
                let mut html = esc(text);
                for (on, tag) in [(st.sub, "sub"), (st.sup, "sup"), (st.s, "s"), (st.u, "u"), (st.i, "i"), (st.b, "b")]
                {
                    if on {
                        html = format!("<{tag}>{html}</{tag}>");
                    }
                }
                self.out().para.inline.push_str(&html);
            }
            Dest::Marker => self.out().para.marker.push_str(text),
            Dest::Info(key) => {
                let key = *key;
                match self.info.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, v)) if v.len() < 400 => v.push_str(text),
                    Some(_) => {}
                    None => self.info.push((key, text.to_string())),
                }
            }
            Dest::Stylesheet if self.style_now.1.len() < 100 => self.style_now.1.push_str(text),
            Dest::FieldInst => {
                if let Some(f) = self.fields.last_mut().filter(|f| f.len() < 2048) {
                    f.push_str(text);
                }
            }
            _ => {}
        }
    }

    fn end_table(&mut self) {
        let out = self.out();
        if !out.row.is_empty() {
            let row = std::mem::take(&mut out.row);
            out.rows.push(row);
        }
        if out.rows.is_empty() {
            return;
        }
        out.frame.end_lists();
        let mut html = String::from("<table>");
        for row in std::mem::take(&mut out.rows) {
            html.push_str("<tr>");
            for cell in row {
                html.push_str(&format!("<td>{cell}</td>"));
            }
            html.push_str("</tr>");
        }
        html.push_str("</table>");
        out.frame.html.push_str(&html);
        self.tables += 1;
    }

    /// The open paragraph ends: a heading, a list item, a table cell's
    /// line, a paragraph.
    fn end_para(&mut self) {
        let heading = |styles: &HashMap<usize, String>, p: &Para| {
            let named = styles.get(&p.style).and_then(|n| n.strip_prefix("heading ")?.trim().parse::<u8>().ok());
            named.or(p.outline.filter(|l| *l < 9).map(|l| l + 1)).map(|n| n.clamp(1, 6))
        };
        let out = self.outs.last_mut().expect("the body's output is never popped");
        let p = &mut out.para;
        if p.in_table {
            // A paragraph in a cell is a line of the cell.
            if !p.inline.is_empty() {
                p.inline.push_str("<br>");
            }
            return;
        }
        let inline = std::mem::take(&mut p.inline);
        let marker = std::mem::take(&mut p.marker);
        let marker = marker.trim().to_string();
        let (list, level, align) = (p.list, p.level, p.align);
        let level_of = heading(&self.styles, p);
        self.end_table();
        let out = self.outs.last_mut().expect("the body's output is never popped");
        if html_text(&inline).trim().is_empty() && !inline.contains("<img") && !inline.contains("nopic") {
            return;
        }
        self.paragraphs += 1;
        let class = if align.is_empty() { String::new() } else { format!(" class=\"{align}\"") };
        match level_of {
            Some(n) => {
                out.frame.end_lists();
                // A heading is bold as it is.
                let inline = inline.replace("<b>", "").replace("</b>", "");
                out.frame.html.push_str(&format!("<h{n}{class}>{inline}</h{n}>"));
            }
            None if list > 0 || !marker.is_empty() => {
                // A bullet is the list's own; a number is the file's word
                // for the item, kept as written.
                let numbered = marker.chars().next().is_some_and(char::is_alphanumeric);
                let tag = if numbered { ("ul", " class=\"plain\"") } else { ("ul", "") };
                out.frame.item(&list.to_string(), level, tag);
                if numbered {
                    out.frame.html.push_str(&format!("{} ", esc(&marker)));
                }
                out.frame.html.push_str(&inline);
            }
            None => {
                out.frame.end_lists();
                out.frame.html.push_str(&format!("<p{class}>{inline}</p>"));
            }
        }
    }

    /// A finished output's HTML: its last paragraph, its table, its lists.
    fn finish(&mut self) -> String {
        self.out().para.in_table = false;
        self.end_para();
        self.end_table();
        let mut out = self.outs.pop().unwrap_or_default();
        out.frame.end_lists();
        out.frame.html
    }

    fn page_break(&mut self, label: &str) {
        self.end_para();
        let out = self.out();
        out.frame.end_lists();
        out.frame.html.push_str(&format!("<hr class=\"pb\" title=\"{label}\">"));
    }

    /// A group closes: what it was ends.
    fn close(&mut self, st: &State) {
        match &st.end {
            End::Nothing => {}
            End::Link => self.out().para.inline.push_str("</a>"),
            End::Field => {
                let instr = self.fields.pop().unwrap_or_default();
                if let Some(shown) = button_text(&instr) {
                    self.text(&State { dest: Dest::Body, ..st.clone() }, shown);
                }
            }
            End::Note if self.outs.len() > 1 => {
                let html = self.finish();
                self.notes.push(html);
                let n = self.notes.len();
                self.out()
                    .para
                    .inline
                    .push_str(&format!("<sup><a class=\"fn\" id=\"r-{n}\" href=\"#n-{n}\">{n}</a></sup>"));
            }
            End::Aside(kind) if self.outs.len() > 1 => {
                let html = self.finish();
                if !html_text(&html).trim().is_empty()
                    && !self.asides.iter().any(|(_, h)| *h == html)
                    && self.asides.len() < 64
                {
                    self.asides.push((kind, html));
                }
            }
            End::Pict => {
                let bytes = std::mem::take(&mut self.pict);
                self.pict_hex = None;
                if !bytes.is_empty() {
                    let tag = self.rich.img_tag(&bytes, "");
                    self.out().para.inline.push_str(&tag);
                }
            }
            End::Style => {
                let (n, name) = std::mem::take(&mut self.style_now);
                let name = name.trim().trim_end_matches(';').trim().to_ascii_lowercase();
                if !name.is_empty() {
                    self.styles.insert(n, name);
                }
            }
            _ => {}
        }
    }

    /// One control word, with its number if it has one.
    fn word(&mut self, st: &mut State, word: &str, n: Option<i32>, starred: bool) {
        let on = n != Some(0);
        match word {
            // Destinations.
            "fonttbl" | "colortbl" | "themedata" | "colorschememapping" | "datastore" | "listtable"
            | "listoverridetable" | "revtbl" | "rsidtbl" | "xmlnstbl" | "latentstyles" | "pgdsctbl" | "nonshppict"
            | "object" | "objdata" | "atnauthor" | "atnid" | "atndate" | "atnref" | "bkmkstart" | "bkmkend"
            | "generator" | "filetbl" | "mmathPr" | "shpinst" | "xe" | "tc" | "pntxtb" | "pntxta" | "falt"
            | "panose" | "template" => st.dest = Dest::Skip,
            "info" => st.dest = Dest::Skip,
            "title" | "subject" | "author" | "operator" | "keywords" | "doccomm" | "company" | "manager"
            | "category"
                if st.dest == Dest::Skip =>
            {
                st.dest = Dest::Info(match word {
                    "title" => "title",
                    "subject" => "subject",
                    "author" => "author",
                    "operator" => "last changed by",
                    "keywords" => "keywords",
                    "doccomm" => "comments",
                    "company" => "company",
                    "manager" => "manager",
                    _ => "category",
                })
            }
            "creatim" | "revtim" | "printim" if st.dest == Dest::Skip => {
                st.dest = Dest::Info(match word {
                    "creatim" => "made",
                    "revtim" => "changed",
                    _ => "last printed",
                })
            }
            "yr" | "mo" | "dy" | "hr" | "min" if matches!(st.dest, Dest::Info(_)) => {
                let n = n.unwrap_or(0);
                let part = match word {
                    "yr" => format!("{n:04}"),
                    "mo" | "dy" => format!("-{n:02}"),
                    "hr" => format!(" {n:02}"),
                    _ => format!(":{n:02}"),
                };
                self.text(st, &part);
            }
            "nofpages" | "nofwords" | "nofchars" | "version" if st.dest == Dest::Skip => {
                let key = match word {
                    "nofpages" => "pages",
                    "nofwords" => "words",
                    "nofchars" => "characters",
                    _ => "revision",
                };
                if let Some(n) = n.filter(|n| *n > 0) {
                    self.info.push((key, n.to_string()));
                }
            }
            "stylesheet" => st.dest = Dest::Stylesheet,
            "s" | "cs" | "ds" | "ts" if st.dest == Dest::Stylesheet => {
                st.end = End::Style;
                // Only paragraph styles name headings.
                self.style_now = (if word == "s" { n.unwrap_or(0).max(0) as usize } else { usize::MAX }, String::new());
            }
            "field" => {
                self.fields.push(String::new());
                st.end = End::Field;
            }
            "fldinst" => st.dest = Dest::FieldInst,
            "fldrslt" => {
                st.dest = Dest::Body;
                // Its result is what it shows: the instruction has had its say.
                let url = self
                    .fields
                    .last_mut()
                    .map(std::mem::take)
                    .and_then(|f| f.trim().strip_prefix("HYPERLINK")?.split('"').nth(1).map(str::to_string));
                if let Some(url) = url {
                    self.out().para.inline.push_str(&format!("<a title=\"{}\">", esc(&url)));
                    st.end = End::Link;
                }
            }
            "footnote" | "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl" | "footerr"
            | "footerf" | "annotation"
                if self.outs.len() < 16 =>
            {
                st.dest = Dest::Body;
                st.end = match word {
                    "footnote" => End::Note,
                    "annotation" => End::Aside("Comment"),
                    w if w.starts_with("header") => End::Aside("Page header"),
                    _ => End::Aside("Page footer"),
                };
                self.outs.push(Out::default());
            }
            // A picture inside a skipped group (the stand-in for readers that
            // cannot show the first one) stays skipped.
            "pict" if st.dest != Dest::Skip => {
                st.dest = Dest::Pict;
                st.end = End::Pict;
                self.pict.clear();
            }
            "shppict" | "shprslt" | "shptxt" => st.dest = Dest::Body,
            "listtext" | "pntext" => st.dest = Dest::Marker,
            // A destination nobody knows is not text.
            _ if starred => st.dest = Dest::Skip,
            // Characters.
            "b" => st.b = on,
            "i" => st.i = on,
            "ul" | "uld" | "uldb" | "ulw" | "ulwave" | "ulth" => st.u = on,
            "ulnone" => st.u = false,
            "strike" | "striked" => st.s = on,
            "super" => (st.sup, st.sub) = (true, false),
            "sub" => (st.sup, st.sub) = (false, true),
            // Raised or lowered by half-points: how some writers say the same.
            "up" => (st.sup, st.sub) = (n.unwrap_or(6) > 0, false),
            "dn" => (st.sup, st.sub) = (false, n.unwrap_or(6) > 0),
            "nosupersub" => (st.sup, st.sub) = (false, false),
            "v" => st.hidden = on,
            "plain" => {
                (st.b, st.i, st.u, st.s, st.sup, st.sub, st.hidden) = (false, false, false, false, false, false, false)
            }
            "uc" => st.uc = n.unwrap_or(1).clamp(0, 16) as usize,
            "ansicpg" => self.code_page = n.unwrap_or(1252).max(0) as u32,
            // Paragraphs.
            "par" if st.dest == Dest::Body => self.end_para(),
            "pard" if st.dest == Dest::Body => {
                let p = &mut self.out().para;
                (p.style, p.outline, p.align, p.in_table, p.list, p.level) = (0, None, "", false, 0, 0);
            }
            "s" if st.dest == Dest::Body => self.out().para.style = n.unwrap_or(0).max(0) as usize,
            "outlinelevel" if st.dest == Dest::Body => self.out().para.outline = n.and_then(|n| u8::try_from(n).ok()),
            "qc" => self.out().para.align = "center",
            "qr" => self.out().para.align = "right",
            "qj" => self.out().para.align = "justify",
            "ql" => self.out().para.align = "",
            "intbl" if st.dest == Dest::Body => self.out().para.in_table = true,
            "ls" if st.dest == Dest::Body => self.out().para.list = n.unwrap_or(0).max(0) as usize,
            "ilvl" if st.dest == Dest::Body => self.out().para.level = n.unwrap_or(0).clamp(0, 8) as usize,
            "cell" | "nestcell" if st.dest == Dest::Body => {
                let out = self.out();
                let cell = std::mem::take(&mut out.para.inline);
                out.row.push(cell.trim_end_matches("<br>").to_string());
            }
            "row" | "nestrow" if st.dest == Dest::Body => {
                let out = self.out();
                let row = std::mem::take(&mut out.row);
                if !row.is_empty() {
                    out.rows.push(row);
                }
            }
            "page" if st.dest == Dest::Body => self.page_break("page break"),
            "sect" if st.dest == Dest::Body => self.page_break("section break"),
            "line" => self.text_raw(st, "<br>"),
            "tab" => match st.dest {
                Dest::Marker => {}
                _ => self.text_raw(st, "&emsp;"),
            },
            "emdash" => self.text(st, "—"),
            "endash" => self.text(st, "–"),
            "lquote" => self.text(st, "‘"),
            "rquote" => self.text(st, "’"),
            "ldblquote" => self.text(st, "“"),
            "rdblquote" => self.text(st, "”"),
            "bullet" => self.text(st, "•"),
            "emspace" | "enspace" | "qmspace" => self.text(st, " "),
            _ => {}
        }
    }

    /// HTML of this reader's own into the open paragraph.
    fn text_raw(&mut self, st: &State, html: &str) {
        if st.dest == Dest::Body && !st.hidden {
            self.out().para.inline.push_str(html);
        }
    }
}

/// Read an RTF document.
pub fn read(doc: Doc, _id: &str, bytes: &[u8]) -> Result<Doc, String> {
    let label = doc.summary.clone();
    let text = crate::util::unmarked(bytes);
    let bytes = text.as_deref().unwrap_or(bytes);
    if !bytes.starts_with(b"{\\rtf") {
        return Err(format!("{label}: it does not start with {{\\rtf: the file is not RTF"));
    }
    let mut r = Rtf {
        rich: Rich::default(),
        outs: vec![Out::default()],
        styles: HashMap::new(),
        style_now: (0, String::new()),
        info: Vec::new(),
        notes: Vec::new(),
        asides: Vec::new(),
        fields: Vec::new(),
        pict: Vec::new(),
        pict_hex: None,
        code_page: 1252,
        high: None,
        paragraphs: 0,
        tables: 0,
        written: 0,
    };
    let plain = State {
        b: false,
        i: false,
        u: false,
        s: false,
        sup: false,
        sub: false,
        hidden: false,
        dest: Dest::Body,
        end: End::Nothing,
        uc: 1,
    };
    let mut stack: Vec<State> = Vec::new();
    let mut st = plain.clone();
    // Characters to step over after a `\u` one, and bytes waiting to be
    // read in the code page.
    let mut skip = 0usize;
    let mut pending: Vec<u8> = Vec::new();
    let mut starred = false;
    let mut at = 0usize;
    macro_rules! flush {
        () => {
            if !pending.is_empty() {
                let text = if r.code_page == 65001 {
                    String::from_utf8_lossy(&pending).into_owned()
                } else {
                    cp1252(&pending)
                };
                pending.clear();
                r.text(&st, &text);
            }
        };
    }
    while at < bytes.len() {
        if r.written >= TEXT_CAP {
            r.rich.cut = true;
            break;
        }
        let c = bytes[at];
        at += 1;
        match c {
            b'{' => {
                flush!();
                stack.push(st.clone());
                st.end = End::Nothing;
                starred = false;
                // Deeper than any document: nothing in there is shown.
                if stack.len() > 400 {
                    st.dest = Dest::Skip;
                }
            }
            b'}' => {
                flush!();
                r.close(&st);
                let Some(up) = stack.pop() else { break };
                st = up;
                skip = 0;
            }
            b'\\' => {
                let Some(&n) = bytes.get(at) else { break };
                if n.is_ascii_alphabetic() {
                    let from = at;
                    while bytes.get(at).is_some_and(u8::is_ascii_alphabetic) {
                        at += 1;
                    }
                    let word = std::str::from_utf8(&bytes[from..at]).unwrap_or("");
                    let digits = at;
                    if bytes.get(at) == Some(&b'-') {
                        at += 1;
                    }
                    while bytes.get(at).is_some_and(u8::is_ascii_digit) && at - digits < 11 {
                        at += 1;
                    }
                    let number = std::str::from_utf8(&bytes[digits..at]).ok().and_then(|n| n.parse::<i32>().ok());
                    if bytes.get(at) == Some(&b' ') {
                        at += 1;
                    }
                    match word {
                        "u" => {
                            flush!();
                            let unit = number.unwrap_or(0) as u16;
                            let ch = match (r.high.take(), unit) {
                                (Some(high), 0xDC00..=0xDFFF) => {
                                    char::decode_utf16([high, unit]).next().and_then(Result::ok)
                                }
                                (_, 0xD800..=0xDBFF) => {
                                    r.high = Some(unit);
                                    None
                                }
                                _ => char::from_u32(u32::from(unit)),
                            };
                            if let Some(ch) = ch {
                                r.text(&st, ch.encode_utf8(&mut [0; 4]));
                            }
                            skip = st.uc;
                        }
                        "bin" => {
                            // Raw bytes follow, by their count.
                            let len = number.unwrap_or(0).max(0) as usize;
                            let raw = bytes.get(at..at.saturating_add(len)).unwrap_or_default();
                            if st.dest == Dest::Pict && r.pict.len() + raw.len() <= 2 * PICTURE_BUDGET {
                                r.pict.extend_from_slice(raw);
                            }
                            at = at.saturating_add(len).min(bytes.len());
                        }
                        _ => {
                            flush!();
                            skip = 0;
                            let was = starred;
                            starred = false;
                            r.word(&mut st, word, number, was);
                        }
                    }
                } else {
                    at += 1;
                    match n {
                        b'\'' => {
                            let byte = bytes
                                .get(at..at + 2)
                                .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
                            at = (at + 2).min(bytes.len());
                            match (skip, byte) {
                                (0, Some(b)) => pending.push(b),
                                (0, None) => {}
                                _ => skip -= 1,
                            }
                        }
                        b'*' => starred = true,
                        b'\\' | b'{' | b'}' => match skip {
                            0 => pending.push(n),
                            _ => skip -= 1,
                        },
                        b'~' => {
                            flush!();
                            r.text(&st, "\u{a0}");
                        }
                        b'_' => {
                            flush!();
                            r.text(&st, "\u{2011}");
                        }
                        b'\r' | b'\n' => {
                            flush!();
                            r.word(&mut st, "par", None, false);
                        }
                        _ => {}
                    }
                }
            }
            b'\r' | b'\n' => {}
            _ if st.dest == Dest::Pict => {
                // A picture's bytes, two hex digits each.
                if let Some(d) = (c as char).to_digit(16) {
                    match r.pict_hex.take() {
                        Some(high) if r.pict.len() < 2 * PICTURE_BUDGET => r.pict.push(high << 4 | d as u8),
                        Some(_) => {}
                        None => r.pict_hex = Some(d as u8),
                    }
                }
            }
            _ if skip > 0 => skip -= 1,
            _ => pending.push(c),
        }
    }
    // Cut input leaves groups open: each still ends.
    if !pending.is_empty() {
        let text = cp1252(&pending);
        r.text(&st, &text);
    }
    while r.outs.len() > 1 {
        let html = r.finish();
        let at = r.outs.len() - 1;
        r.outs[at].frame.html.push_str(&html);
    }
    let mut html = r.finish();
    if !r.notes.is_empty() {
        html.push_str("<div class=\"notes\">");
        for (i, note) in r.notes.iter().enumerate() {
            let n = i + 1;
            let mark = format!("<a class=\"fn\" href=\"#r-{n}\">{n}.</a> ");
            match note.strip_prefix("<p>") {
                Some(rest) => html.push_str(&format!("<p id=\"n-{n}\">{mark}{rest}")),
                None => html.push_str(&format!("<p id=\"n-{n}\">{mark}</p>{note}")),
            }
        }
        html.push_str("</div>");
    }
    for (kind, body) in &r.asides {
        html.push_str(&format!("<div class=\"aside\"><b>{kind}</b>{body}</div>"));
    }
    let mut rich = r.rich;
    rich.push(&html);
    let mut doc = doc;
    for (k, v) in r.info {
        let v = v.trim().to_string();
        // A time never set is written as zeros.
        if !v.is_empty() && !v.starts_with("0000") && !doc.meta.iter().any(|m| m.k == k) {
            doc = doc.meta(k, v);
        }
    }
    if r.tables > 0 {
        doc = doc.meta("tables", r.tables.to_string());
    }
    if !r.notes.is_empty() {
        doc = doc.meta("notes", r.notes.len().to_string());
    }
    if !matches!(r.code_page, 0 | 1252 | 65001) {
        doc = doc.note(format!(
            "its code page is {}: characters written as that page's bytes are read as Windows-1252 (those written as Unicode are exact)",
            r.code_page
        ));
    }
    let doc = doc.summary(format!(
        "{label} · {} · {}",
        util::counted(r.paragraphs, "paragraph", "paragraphs"),
        util::counted(rich.words(), "word", "words")
    ));
    if rich.words() == 0 && rich.pics.shown == 0 {
        return Ok(doc.body(Body::unsupported(format!("{label}: the document holds no text"))));
    }
    Ok(rich.into_doc(doc, ""))
}

/// The core names RTF by its first bytes.
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

pub fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

#[cfg(test)]
mod tests {
    use crate::office::read;
    use crate::schema::{Body, Doc};

    fn html(doc: &Doc) -> &str {
        match &doc.body {
            Body::Html { html } => html.split_once("<body").map_or(html.as_str(), |(_, b)| b),
            other => panic!("not a page: {other:?}"),
        }
    }

    fn open(rtf: &str) -> Doc {
        let p = crate::scratch::file("a.rtf", rtf);
        assert_eq!(crate::detect::detect(&p).unwrap().format.id, "rtf");
        read(&p, Some("rtf")).unwrap()
    }

    /// A document's headings (by its stylesheet), emphasis, characters
    /// (code page bytes, Unicode with its stand-in, escapes), a link, a
    /// note, a list, a table, a picture, a page break, a header, and
    /// its own facts — and nothing of its tables of fonts and colors.
    #[test]
    fn an_rtf_document_keeps_its_structure() {
        let rtf = r#"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0\froman Times New Roman;}}{\colortbl;\red0\green0\blue0;}
{\stylesheet{\s0 Normal;}{\s1\sbasedon0 heading 1;}{\*\cs15 Hidden Char;}}
{\info{\revtim\yr0\mo0\dy0\hr0\min0}{\title The \'e9t\'e9}{\author Ada}{\creatim\yr2024\mo1\dy2\hr3\min4}{\nofpages3}}
{\header\pard Confidential\par}
\pard\s1 Report & more\par
\pard\qc plain {\b loud {\i both}} \ul under\ulnone  caf\'e9 \u8364\'80 \u-10179\'3f\u-8704\'3f {\super 2}{\up8 3}{\dn2 4}\{x\}\~y\par
\pard See {\field{\*\fldinst{ HYPERLINK "https://example.com/?a=1&b=2" }}{\fldrslt{\ul the site}}}{\footnote\pard The note.\par}.\par
\pard Dear {\b{\field{\*\fldinst MACROBUTTON None <Name>}}},\par
{\listtext\pard\plain \u8226\'95\tab}\pard\ls1\ilvl0 one\par
{\listtext\pard\plain 1.\tab}\pard\ls2\ilvl0 numbered\par
\pard\trowd\cellx1000\cellx2000\intbl a\cell b\par more\cell\row\trowd\intbl c\cell\cell\row
\pard after{\*\unknown secret}{\*\shppict{\pict\pngblip\picw1\pich1 89504e47
0d0a1a0a}}{\nonshppict{\pict\wmetafile8 d7cdc69a0000}}\page last\par}"#;
        let doc = open(rtf);
        let h = html(&doc);
        assert!(h.contains("<h1>Report &amp; more</h1>"), "{h}");
        assert!(h.contains("<p class=\"center\">plain <b>loud </b><b><i>both</i></b> <u>under</u> café € 😀 <sup>2</sup><sup>3</sup><sub>4</sub>{x}\u{a0}y</p>"), "{h}");
        assert!(h.contains("<p>See <a title=\"https://example.com/?a=1&amp;b=2\"><u>the site</u></a><sup><a class=\"fn\" id=\"r-1\" href=\"#n-1\">1</a></sup>.</p>"), "{h}");
        assert!(h.contains("<p>Dear <b>&lt;Name&gt;</b>,</p>"), "{h}");
        assert!(h.contains("<ul><li>one</li></ul><ul class=\"plain\"><li>1. numbered</li></ul>"), "{h}");
        assert!(h.contains("<table><tr><td>a</td><td>b<br>more</td></tr><tr><td>c</td><td></td></tr></table>"), "{h}");
        assert!(h.contains("<p>after<img src=\"data:image/png;base64,iVBORw0KGgo=\" alt=\"\"></p><hr class=\"pb\" title=\"page break\"><p>last</p>"), "{h}");
        assert!(
            h.contains("<div class=\"notes\"><p id=\"n-1\"><a class=\"fn\" href=\"#r-1\">1.</a> The note.</p></div>"),
            "{h}"
        );
        assert!(h.contains("<div class=\"aside\"><b>Page header</b><p>Confidential</p></div>"), "{h}");
        for hidden in ["Times New Roman", "secret", "Normal", "HYPERLINK", "Hidden Char"] {
            assert!(!h.contains(hidden), "{hidden}: {h}");
        }
        assert!(doc.meta.iter().all(|m| m.k != "changed"), "a time of zeros is no time");
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!(
            (meta("title"), meta("author"), meta("made"), meta("pages")),
            (Some("The été"), Some("Ada"), Some("2024-01-02 03:04"), Some("3"))
        );
        assert!(doc.summary.starts_with("Rich Text · 10 paragraphs"), "{}", doc.summary);
    }

    /// Cut, deep or hostile input reads what is whole and never panics.
    /// A form that is one table has no paragraph of its own, and is not empty.
    #[test]
    fn a_document_that_is_all_table_is_shown() {
        let doc = open(r"{\rtf1\trowd\cellx1000\intbl <title>\cell\row\pard\par}");
        assert!(html(&doc).contains("<td>&lt;title&gt;</td>"), "{}", html(&doc));
        assert!(matches!(open(r"{\rtf1\pard\par}").body, Body::Unsupported { .. }));
    }

    #[test]
    fn a_broken_rtf_never_panics() {
        let deep = format!("{{\\rtf1 {}text", "{".repeat(5000));
        let _ = open(&deep);
        for cut in [
            "{\\rtf1 a\\",
            "{\\rtf1 \\'4",
            "{\\rtf1 \\u",
            "{\\rtf1 \\bin999999 x",
            "{\\rtf1 {\\pict 8",
            "{\\rtf1}}}}",
            "{\\rtf1\\b-99999999999999 x}",
        ] {
            let _ = open(cut);
        }
        assert!(html(&open("{\\rtf1 unclosed {\\b bold")).contains("unclosed <b>bold</b>"));
        let p = crate::scratch::file("no.rtf", "plain words");
        assert!(read(&p, Some("rtf")).is_err());
    }
}
