//! Word 97's document stream: its text by the piece table, in
//! paragraphs with their heading levels, its tables, its links, its
//! notes, comments and headers.

use crate::office_kit::{Rich, button_text, cp1252, esc, html_text};
use crate::office_ooxml::Frame;

fn u16le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(at)?, *b.get(at.checked_add(1)?)?]))
}

fn u32le(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// The most characters one document is read for.
const CHAR_CAP: usize = crate::schema::TEXT_CAP;

/// What the paragraph ending at a place is: its style, and its part in
/// a table.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Papx {
    from: u32,
    to: u32,
    style: u16,
    in_table: bool,
    row_end: bool,
    /// The list it is an item of (0: none), and its level there.
    list: u16,
    level: u8,
}

/// The document's characters, each with where it sits in the stream.
struct Text {
    chars: Vec<char>,
    at: Vec<u32>,
}

/// The text the piece table (in the table stream) describes; without one
/// (Word 6/95, or a cut table) the text's own range.
fn text(w: &[u8], table: &[u8]) -> Text {
    let mut out = Text { chars: Vec::new(), at: Vec::new() };
    let pieces = (|| {
        let (fc, lcb) = (u32le(w, 0x1A2)? as usize, u32le(w, 0x1A6)? as usize);
        let clx = table.get(fc..fc.checked_add(lcb)?)?;
        // Property modifiers come first (1), then the piece table (2).
        let mut at = 0usize;
        loop {
            match *clx.get(at)? {
                1 => at += 3 + usize::from(u16le(clx, at + 1)?),
                2 => {
                    let len = u32le(clx, at + 1)? as usize;
                    return clx.get(at + 5..(at + 5).checked_add(len)?);
                }
                _ => return None,
            }
        }
    })();
    if let Some(plc) = pieces.filter(|p| p.len() >= 16 && (p.len() - 4) % 12 == 0) {
        let n = (plc.len() - 4) / 12;
        for i in 0..n {
            let (Some(from), Some(to), Some(raw)) =
                (u32le(plc, i * 4), u32le(plc, i * 4 + 4), u32le(plc, 4 * (n + 1) + i * 8 + 2))
            else {
                break;
            };
            let count = (to.saturating_sub(from) as usize).min(CHAR_CAP.saturating_sub(out.chars.len()));
            let fc = raw & 0x3FFF_FFFF;
            if raw & 0x4000_0000 != 0 {
                // One byte a character, at half the offset.
                let fc = fc / 2;
                let Some(bytes) = w.get(fc as usize..).map(|b| &b[..b.len().min(count)]) else { continue };
                out.chars.extend(cp1252(bytes).chars());
                out.at.extend((0..bytes.len() as u32).map(|i| fc + i));
            } else {
                let Some(bytes) = w.get(fc as usize..).map(|b| &b[..b.len().min(count * 2)]) else { continue };
                for (i, unit) in bytes.as_chunks::<2>().0.iter().enumerate() {
                    let unit = u16::from_le_bytes([unit[0], unit[1]]);
                    out.chars.push(char::from_u32(u32::from(unit)).unwrap_or('\u{fffd}'));
                    out.at.push(fc + 2 * i as u32);
                }
            }
        }
    }
    if out.chars.is_empty() {
        let from = u32le(w, 0x18).unwrap_or(0) as usize;
        let to = (u32le(w, 0x1C).unwrap_or(0) as usize).min(w.len()).min(from.saturating_add(CHAR_CAP));
        let raw = w.get(from..to).unwrap_or_default();
        // Mostly zero high bytes: two bytes a character.
        if raw.iter().skip(1).step_by(2).filter(|b| **b == 0).count() * 2 > raw.len() / 3 && raw.len() > 1 {
            for (i, unit) in raw.as_chunks::<2>().0.iter().enumerate() {
                out.chars.push(char::from_u32(u32::from(u16::from_le_bytes([unit[0], unit[1]]))).unwrap_or('\u{fffd}'));
                out.at.push((from + 2 * i) as u32);
            }
        } else {
            out.chars.extend(cp1252(raw).chars());
            out.at.extend((0..raw.len()).map(|i| (from + i) as u32));
        }
    }
    out
}

/// The property changes of a run: each is a code and its operand, whose
/// size the code's top three bits say.
fn sprms(grp: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        let sprm = u16le(grp, at)?;
        let (skip, len) = match sprm >> 13 {
            0 | 1 => (0, 1),
            2 | 4 | 5 => (0, 2),
            3 => (0, 4),
            7 => (0, 3),
            // Variable: a length comes first (two bytes for a table's definition).
            _ if matches!(sprm, 0xD608 | 0xD609) => (2, usize::from(u16le(grp, at + 2)?).saturating_sub(1)),
            _ => (1, usize::from(*grp.get(at + 2)?)),
        };
        let operand = grp.get(at + 2 + skip..at + 2 + skip + len)?;
        at += 2 + skip + len;
        Some((sprm, operand))
    })
}

/// How a run of characters looks: bits for bold, italic, underline,
/// strike, raised, lowered.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Chpx {
    from: u32,
    to: u32,
    look: u8,
}

const LOOKS: [(u8, &str); 6] = [(1, "b"), (2, "i"), (4, "u"), (8, "s"), (16, "sup"), (32, "sub")];

/// Every run's look, by where the run sits in the stream: the bin table
/// names the pages that hold them.
fn characters(w: &[u8], table: &[u8]) -> Vec<Chpx> {
    let mut out = Vec::new();
    let (Some(fc), Some(lcb)) = (u32le(w, 0xFA), u32le(w, 0xFE)) else { return out };
    let Some(plc) = table.get(fc as usize..(fc as usize).saturating_add(lcb as usize)).filter(|p| p.len() >= 12) else {
        return out;
    };
    let n = (plc.len() - 4) / 8;
    for i in 0..n.min(100_000) {
        let Some(page) = u32le(plc, 4 * (n + 1) + i * 4).and_then(|pn| {
            let at = (pn & 0x3F_FFFF) as usize * 512;
            w.get(at..at + 512)
        }) else {
            continue;
        };
        let runs = usize::from(page[511]);
        for r in 0..runs {
            let (Some(from), Some(to)) = (u32le(page, r * 4), u32le(page, r * 4 + 4)) else { break };
            let at = page.get((runs + 1) * 4 + r).map_or(0, |b| usize::from(*b) * 2);
            let grp = match at {
                0 => &[][..],
                at => page.get(at + 1..(at + 1 + usize::from(page[at])).min(511)).unwrap_or_default(),
            };
            let mut look = 0u8;
            for (sprm, operand) in sprms(grp) {
                // On is 1; 0x81 turns over what the style says (taken as plain).
                let on = operand.first().is_some_and(|v| matches!(v, 1 | 0x81));
                let bit = match (sprm, operand.first()) {
                    (0x0835, _) => 1,
                    (0x0836, _) => 2,
                    (0x2A3E, Some(kind)) => {
                        look = if *kind != 0 { look | 4 } else { look & !4 };
                        continue;
                    }
                    (0x0837, _) => 8,
                    // Raised or lowered by half-points, as some writers say it.
                    (0x4845, Some(_)) => {
                        let by = operand.get(..2).map_or(0, |v| i16::from_le_bytes([v[0], v[1]]));
                        look = (look & !48)
                            | if by > 0 {
                                16
                            } else if by < 0 {
                                32
                            } else {
                                0
                            };
                        continue;
                    }
                    (0x2A48, Some(place)) => {
                        look = (look & !48) | [0, 16, 32].get(usize::from(*place)).copied().unwrap_or(0);
                        continue;
                    }
                    _ => continue,
                };
                look = if on { look | bit } else { look & !bit };
            }
            if look != 0 {
                out.push(Chpx { from, to, look });
            }
        }
    }
    out.sort_by_key(|c| c.from);
    out
}

/// Whether each level of each list is numbered (not bulleted), by the
/// list's place in the document's list overrides (a paragraph names one
/// from 1).
fn lists(w: &[u8], table: &[u8]) -> Vec<[bool; 9]> {
    let (Some(lst), Some(lst_len), Some(lfo)) = (u32le(w, 0x2E2), u32le(w, 0x2E6), u32le(w, 0x2EA)) else {
        return Vec::new();
    };
    let (lst, lfo) = (lst as usize, lfo as usize);
    let count = usize::from(u16le(table, lst).unwrap_or(0)).min(4096);
    // The lists' heads, then every level of each in turn.
    let mut numbered: Vec<(u32, [bool; 9])> = Vec::new();
    let mut at = lst.saturating_add(lst_len as usize);
    for i in 0..count {
        let head = lst + 2 + i * 28;
        let (Some(id), Some(flags)) = (u32le(table, head), table.get(head + 26)) else { break };
        let mut levels = [false; 9];
        for level in levels.iter_mut().take(if flags & 1 != 0 { 1 } else { 9 }) {
            let (Some(format), Some(chpx), Some(papx)) = (table.get(at + 4), table.get(at + 24), table.get(at + 25))
            else {
                break;
            };
            // 23 is a bullet, 255 no number at all.
            *level = !matches!(format, 23 | 255);
            at += 28 + usize::from(*chpx) + usize::from(*papx);
            at += 2 + usize::from(u16le(table, at).unwrap_or(0)) * 2;
        }
        numbered.push((id, levels));
    }
    let overrides = (u32le(table, lfo).unwrap_or(0) as usize).min(4096);
    (0..overrides)
        .map(|i| {
            let id = u32le(table, lfo + 4 + i * 16).unwrap_or(0);
            numbered.iter().find(|(list, _)| *list == id).map_or([false; 9], |(_, levels)| *levels)
        })
        .collect()
}

/// Every paragraph's properties, by where the paragraph sits in the
/// stream: the bin table names the pages that hold them.
fn paragraphs(w: &[u8], table: &[u8]) -> Vec<Papx> {
    let mut out = Vec::new();
    let (Some(fc), Some(lcb)) = (u32le(w, 0x102), u32le(w, 0x106)) else { return out };
    let Some(plc) = table.get(fc as usize..(fc as usize).saturating_add(lcb as usize)).filter(|p| p.len() >= 12) else {
        return out;
    };
    let n = (plc.len() - 4) / 8;
    for i in 0..n.min(100_000) {
        let Some(page) = u32le(plc, 4 * (n + 1) + i * 4).and_then(|pn| {
            let at = (pn & 0x3F_FFFF) as usize * 512;
            w.get(at..at + 512)
        }) else {
            continue;
        };
        let runs = usize::from(page[511]);
        for r in 0..runs {
            let (Some(from), Some(to)) = (u32le(page, r * 4), u32le(page, r * 4 + 4)) else { break };
            let mut p = Papx { from, to, ..Papx::default() };
            let at = page.get((runs + 1) * 4 + r * 13).map_or(0, |b| usize::from(*b) * 2);
            if at > 0 {
                // Its length is in words: one byte, or (when that is 0) the next.
                let (len, start) = match page.get(at).copied() {
                    Some(0) => (page.get(at + 1).map_or(0, |b| usize::from(*b) * 2), at + 2),
                    Some(cb) => (usize::from(cb) * 2 - 1, at + 1),
                    None => (0, at),
                };
                let grp = page.get(start..(start + len).min(512)).unwrap_or_default();
                p.style = u16le(grp, 0).unwrap_or(0);
                for (sprm, operand) in sprms(grp.get(2..).unwrap_or_default()) {
                    match (sprm, operand) {
                        (0x2416, [on, ..]) => p.in_table = *on != 0,
                        (0x2417, [on, ..]) => p.row_end = *on != 0,
                        (0x260A, [level, ..]) => p.level = *level,
                        (0x460B, [low, high, ..]) => p.list = u16::from_le_bytes([*low, *high]),
                        _ => {}
                    }
                }
            }
            out.push(p);
        }
    }
    out.sort_by_key(|p| p.from);
    out
}

/// What the document held, counted.
#[derive(Debug, Default, PartialEq)]
pub struct Stats {
    pub paragraphs: usize,
    pub tables: usize,
    pub pictures: usize,
    pub notes: usize,
    pub comments: usize,
    /// The text went past the cap: only its head was read.
    pub cut: bool,
}

/// One stretch of the text being drawn.
struct Story<'a> {
    text: &'a Text,
    papx: &'a [Papx],
    chpx: &'a [Chpx],
    numbered: &'a [[bool; 9]],
    /// The page so far, with its open lists.
    out: Frame,
    /// The look of the characters being written.
    look: u8,
    para: String,
    row: Vec<String>,
    rows: Vec<Vec<String>>,
    /// The open fields: instruction, whether its result began, whether a link opened.
    fields: Vec<(String, bool, bool)>,
    refs: usize,
    stats: Stats,
}

impl Story<'_> {
    fn props(&self, i: usize) -> Option<Papx> {
        let at = *self.text.at.get(i)?;
        let found = self.papx.partition_point(|p| p.from <= at).checked_sub(1)?;
        self.papx.get(found).filter(|p| at < p.to).copied()
    }

    /// The look of the character at `i`.
    fn look_at(&self, i: usize) -> u8 {
        let Some(at) = self.text.at.get(i).copied() else { return 0 };
        let found = self.chpx.partition_point(|c| c.from <= at).checked_sub(1);
        found.and_then(|n| self.chpx.get(n)).filter(|c| at < c.to).map_or(0, |c| c.look)
    }

    /// The characters from here on look as `want` says: tags close and open.
    fn set_look(&mut self, want: u8) {
        if want == self.look {
            return;
        }
        for (bit, tag) in LOOKS.iter().rev() {
            if self.look & bit != 0 {
                self.para.push_str(&format!("</{tag}>"));
            }
        }
        for (bit, tag) in LOOKS {
            if want & bit != 0 {
                self.para.push_str(&format!("<{tag}>"));
            }
        }
        self.look = want;
    }

    fn html(&mut self) -> &mut String {
        &mut self.out.html
    }

    fn end_table(&mut self) {
        if !self.row.is_empty() {
            self.rows.push(std::mem::take(&mut self.row));
        }
        if self.rows.is_empty() {
            return;
        }
        self.stats.tables += 1;
        self.out.end_lists();
        self.html().push_str("<table>");
        for row in std::mem::take(&mut self.rows) {
            self.html().push_str("<tr>");
            for cell in row {
                self.html().push_str(&format!("<td>{cell}</td>"));
            }
            self.html().push_str("</tr>");
        }
        self.html().push_str("</table>");
    }

    /// The open paragraph ends: a heading, an item of its list, or a paragraph.
    fn end_para(&mut self, p: Option<Papx>) {
        self.end_table();
        let inner = std::mem::take(&mut self.para);
        if html_text(&inner).trim().is_empty() && !inner.contains("<a") {
            return;
        }
        self.stats.paragraphs += 1;
        let p = p.unwrap_or_default();
        match (p.style, p.list) {
            // The built-in heading styles are 1 to 9; a heading is bold as it is.
            (1..=9, _) => {
                self.out.end_lists();
                let inner = inner.replace("<b>", "").replace("</b>", "");
                self.html().push_str(&format!("<h{0}>{inner}</h{0}>", p.style.min(6)));
            }
            (_, 0) => {
                self.out.end_lists();
                self.html().push_str(&format!("<p>{inner}</p>"));
            }
            (_, list) => {
                let level = usize::from(p.level.min(8));
                let numbered = self.numbered.get(usize::from(list) - 1).is_some_and(|levels| levels[level]);
                self.out.item(&list.to_string(), level, (if numbered { "ol" } else { "ul" }, ""));
                self.html().push_str(&inner);
            }
        }
    }

    /// The characters `from..to` as HTML.
    fn run(&mut self, from: usize, to: usize) -> String {
        for i in from..to.min(self.text.chars.len()) {
            let c = self.text.chars[i];
            // A mark, a field's instruction and a paragraph's end have no look.
            let written = c >= ' ' && self.fields.last().is_none_or(|f| f.1);
            self.set_look(if written { self.look_at(i) } else { 0 });
            if let Some(f) = self.fields.last_mut().filter(|f| !f.1 && !matches!(c, '\u{13}' | '\u{14}' | '\u{15}')) {
                if f.0.len() < 2048 {
                    f.0.push(c);
                }
                continue;
            }
            match c {
                '\r' => {
                    let p = self.props(i);
                    // A paragraph inside a cell is a line of that cell.
                    match p {
                        Some(p) if p.in_table && !p.row_end => self.para.push_str("<br>"),
                        None if !self.row.is_empty() => self.para.push_str("<br>"),
                        _ => self.end_para(p),
                    }
                }
                '\u{7}' => {
                    let cell = std::mem::take(&mut self.para);
                    let ends_row = match self.props(i) {
                        Some(p) => p.row_end,
                        // Without properties: a mark right after a cell's ends the row.
                        None => cell.is_empty() && !self.row.is_empty(),
                    };
                    match ends_row {
                        true => self.rows.push(std::mem::take(&mut self.row)),
                        false => self.row.push(cell),
                    }
                }
                '\u{c}' => {
                    self.end_para(self.props(i));
                    self.out.end_lists();
                    self.html().push_str("<hr class=\"pb\" title=\"page break\">");
                }
                '\u{b}' => self.para.push_str("<br>"),
                '\t' => self.para.push_str("&emsp;"),
                '\u{13}' if self.fields.len() < 16 => self.fields.push((String::new(), false, false)),
                '\u{14}' => {
                    if let Some(f) = self.fields.last_mut() {
                        f.1 = true;
                        let instr = f.0.trim();
                        if let Some(url) = instr.strip_prefix("HYPERLINK").and_then(|r| r.split('"').nth(1)) {
                            self.para.push_str(&format!("<a title=\"{}\">", esc(url)));
                            f.2 = true;
                        }
                    }
                }
                '\u{15}' => {
                    let (instr, result, linked) = self.fields.pop().unwrap_or_default();
                    if linked {
                        self.para.push_str("</a>");
                    } else if let Some(shown) = button_text(&instr).filter(|_| !result) {
                        self.para.push_str(&esc(shown));
                    }
                }
                '\u{1}' | '\u{8}' => self.stats.pictures += 1,
                '\u{2}' => {
                    self.refs += 1;
                    self.para.push_str(&format!("<sup>{}</sup>", self.refs));
                }
                '\u{5}' => {
                    self.stats.comments += 1;
                    self.para.push_str(&format!("<sup class=\"cmt\">comment {}</sup>", self.stats.comments));
                }
                '\u{1e}' => self.para.push('\u{2011}'),
                c if c < ' ' => {}
                c => self.para.push_str(&esc(c.encode_utf8(&mut [0; 4]))),
            }
        }
        self.set_look(0);
        for f in std::mem::take(&mut self.fields) {
            if f.2 {
                self.para.push_str("</a>");
            }
        }
        self.set_look(0);
        self.end_para(None);
        self.out.end_lists();
        std::mem::take(&mut self.out.html)
    }
}

/// A Word 97 document drawn into `rich`. `table` is its table stream
/// (`1Table` or `0Table`, as [`table_name`] says).
pub fn read(w: &[u8], table: &[u8], rich: &mut Rich) -> Stats {
    let text = text(w, table);
    let papx = paragraphs(w, table);
    let chpx = characters(w, table);
    let numbered = lists(w, table);
    let total = text.chars.len();
    // The stories, in the order the text holds them: the body, the
    // footnotes, the headers, the macros, the comments, the endnotes.
    let count = |at: usize| u32le(w, at).map_or(0, |n| n as usize);
    let lens = [count(0x4C), count(0x50), count(0x54), count(0x58), count(0x5C), count(0x60), count(0x64), count(0x68)];
    let whole =
        lens.iter().sum::<usize>() <= total.saturating_add(1) && lens[0] > 0 && u16le(w, 2).is_some_and(|v| v >= 193);
    let mut starts = [0usize; 9];
    for i in 0..8 {
        starts[i + 1] = if whole { (starts[i] + lens[i]).min(total) } else { total };
    }
    let mut story = Story {
        text: &text,
        papx: &papx,
        chpx: &chpx,
        numbered: &numbered,
        out: Frame::default(),
        look: 0,
        para: String::new(),
        row: Vec::new(),
        rows: Vec::new(),
        fields: Vec::new(),
        refs: 0,
        stats: Stats::default(),
    };
    let body = story.run(starts[0], starts[1]);
    rich.push(&body);
    // Notes: each starts with its own number's mark.
    let mut notes = String::new();
    for (from, to) in [(starts[1], starts[2]), (starts[5], starts[6])] {
        let marks: Vec<usize> = (from..to).filter(|i| text.chars[*i] == '\u{2}').collect();
        for (n, at) in marks.iter().enumerate() {
            let end = marks.get(n + 1).copied().unwrap_or(to);
            story.refs = 0;
            let html = story.run(at + 1, end);
            story.stats.notes += 1;
            let mark = format!("{}. ", story.stats.notes);
            notes.push_str(&match html.strip_prefix("<p>") {
                Some(rest) => format!("<p>{mark}{rest}"),
                None => format!("<p>{mark}</p>{html}"),
            });
        }
    }
    if !notes.is_empty() {
        rich.push(&format!("<div class=\"notes\">{notes}</div>"));
    }
    let seen = story.stats.comments;
    let comments = story.run(starts[4], starts[5]);
    story.stats.comments = seen;
    if !html_text(&comments).trim().is_empty() {
        rich.push(&format!("<div class=\"aside\"><b>Comments</b>{comments}</div>"));
    }
    // Text boxes keep their words in a story of their own: where on the
    // page each stood is not read.
    let boxes = story.run(starts[6], starts[7]);
    if !html_text(&boxes).trim().is_empty() {
        rich.push(&format!("<div class=\"aside\"><b>Text boxes</b>{boxes}</div>"));
    }
    let around = story.run(starts[2], starts[3]);
    if !html_text(&around).trim().is_empty() {
        rich.push(&format!("<div class=\"aside\"><b>Page headers and footers</b>{around}</div>"));
    }
    story.stats.cut = total >= CHAR_CAP;
    story.stats
}

/// The table stream a document's own flags name.
pub fn table_name(w: &[u8]) -> &'static str {
    if u16le(w, 0x0A).is_some_and(|flags| flags & 0x0200 != 0) { "1Table" } else { "0Table" }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A document stream and its table stream: `text` as one compressed
    /// piece, paragraph properties for the runs given (`(length, style,
    /// in table, row end)`), and the stories' lengths.
    fn doc(text: &[u8], runs: &[(u32, u16, bool, bool)], stories: [u32; 3]) -> (Vec<u8>, Vec<u8>) {
        let mut w = vec![0u8; 0x800 + 1024];
        w[2..4].copy_from_slice(&193u16.to_le_bytes());
        w[0x0A..0x0C].copy_from_slice(&0x0200u16.to_le_bytes());
        w[0x4C..0x50].copy_from_slice(&stories[0].to_le_bytes());
        w[0x50..0x54].copy_from_slice(&stories[1].to_le_bytes());
        w[0x54..0x58].copy_from_slice(&stories[2].to_le_bytes());
        w[0x400..0x400 + text.len()].copy_from_slice(text);
        // The page of paragraph properties, at page 4 (0x800).
        let page = 0x800;
        let mut from = 0x400u32;
        let mut props_at = 510usize;
        for (i, (len, style, in_table, row_end)) in runs.iter().enumerate() {
            w[page + i * 4..page + i * 4 + 4].copy_from_slice(&from.to_le_bytes());
            from += len;
            w[page + i * 4 + 4..page + i * 4 + 8].copy_from_slice(&from.to_le_bytes());
            let mut grp = style.to_le_bytes().to_vec();
            if *in_table {
                grp.extend([0x16, 0x24, 1]);
            }
            if *row_end {
                grp.extend([0x17, 0x24, 1]);
            }
            if grp.len() % 2 == 0 {
                grp.push(0);
            }
            props_at -= grp.len() + 1 + (grp.len() + 1) % 2;
            w[page + props_at] = grp.len().div_ceil(2) as u8;
            w[page + props_at + 1..page + props_at + 1 + grp.len()].copy_from_slice(&grp);
            w[page + (runs.len() + 1) * 4 + i * 13] = (props_at / 2) as u8;
        }
        w[page + 511] = runs.len() as u8;
        // The table stream: the piece table, then the bin table.
        let mut table = vec![2u8];
        table.extend(16u32.to_le_bytes());
        table.extend(0u32.to_le_bytes());
        table.extend((text.len() as u32).to_le_bytes());
        table.extend([0, 0]);
        table.extend(((0x400u32 * 2) | 0x4000_0000).to_le_bytes());
        table.extend([0, 0]);
        let bin_at = table.len() as u32;
        table.extend(0x400u32.to_le_bytes());
        table.extend(from.to_le_bytes());
        table.extend(4u32.to_le_bytes());
        w[0x1A2..0x1A6].copy_from_slice(&0u32.to_le_bytes());
        w[0x1A6..0x1AA].copy_from_slice(&bin_at.to_le_bytes());
        w[0x102..0x106].copy_from_slice(&bin_at.to_le_bytes());
        w[0x106..0x10A].copy_from_slice(&12u32.to_le_bytes());
        (w, table)
    }

    /// Headings by their paragraphs' styles, a table whose empty cell
    /// stays a cell, a link from its field, a page break, a note under
    /// the text, a header said aside.
    /// A template's "click here and type" places: their words are in the
    /// field's instruction, for there is no result to show.
    #[test]
    fn a_button_field_shows_its_words() {
        use crate::office_kit::button_text;
        assert_eq!(button_text(" MACROBUTTON  None Enter your text "), Some("Enter your text"));
        assert_eq!(button_text("GOTOBUTTON p1 see page 1"), Some("see page 1"));
        for none in ["MACROBUTTON", "MACROBUTTON None", "MACROBUTTONS a b", "PAGE", ""] {
            assert_eq!(button_text(none), None, "{none}");
        }
        let text = b"Dear \x13MACROBUTTON None <Name>\x15, hi\r";
        let (w, table) = doc(text, &[(text.len() as u32, 0, false, false)], [text.len() as u32, 0, 0]);
        let mut rich = Rich::default();
        read(&w, &table, &mut rich);
        assert!(rich.html.contains("<p>Dear &lt;Name&gt;, hi</p>"), "{}", rich.html);
    }

    #[test]
    fn a_word_97_document_keeps_its_headings_tables_links_and_notes() {
        let body = b"Title\rSee \x13HYPERLINK \"https://example.com/\"\x14the site\x15\x02.\ra\x07\x07c\x07\x07d\x07e\x07f\x07\x07After\x0cLast\r";
        let note = b"\x02 The note.\r";
        let header = b"Confidential\r";
        let all = [&body[..], note, header].concat();
        let runs = [
            (6, 1, false, false),
            (50, 0, false, false),
            (2, 0, true, false),
            (1, 0, true, false),
            (2, 0, true, false),
            (1, 0, true, true),
            (2, 0, true, false),
            (2, 0, true, false),
            (2, 0, true, false),
            (1, 0, true, true),
            (200, 0, false, false),
        ];
        let (w, table) = doc(&all, &runs, [body.len() as u32, note.len() as u32, header.len() as u32]);
        assert_eq!(table_name(&w), "1Table");
        let mut rich = Rich::default();
        let stats = read(&w, &table, &mut rich);
        let h = rich.html;
        assert!(
            h.starts_with("<h1>Title</h1><p>See <a title=\"https://example.com/\">the site</a><sup>1</sup>.</p>"),
            "{h}"
        );
        assert!(h.contains("<table><tr><td>a</td><td></td><td>c</td></tr><tr><td>d</td><td>e</td><td>f</td></tr></table><p>After</p><hr class=\"pb\" title=\"page break\"><p>Last</p>"), "{h}");
        assert!(h.contains("<div class=\"notes\"><p>1.  The note.</p></div>"), "{h}");
        assert!(h.contains("<div class=\"aside\"><b>Page headers and footers</b><p>Confidential</p></div>"), "{h}");
        assert!(!h.contains("HYPERLINK"), "{h}");
        assert_eq!((stats.paragraphs >= 5, stats.tables, stats.notes), (true, 1, 1));
        // Cut anywhere: what is whole is read, nothing panics.
        for cut in (0..w.len()).step_by(13) {
            let _ = read(&w[..cut], &table[..cut.min(table.len())], &mut Rich::default());
        }
        let _ = read(&w, &[], &mut Rich::default());
    }

    /// Runs keep their look (bold, italic, underline, strike, raised by
    /// either code), a paragraph that names a list is an item at its
    /// level, numbered or bulleted as the list's level says.
    #[test]
    fn a_word_97_document_keeps_its_emphasis_and_lists() {
        let body = b"plain bold both up\rone\rtwo\rdeep\rafter\r";
        let (mut w, mut table) = doc(
            body,
            &[
                (19, 0, false, false),
                (4, 0, false, false),
                (4, 0, false, false),
                (5, 0, false, false),
                (6, 0, false, false),
            ],
            [body.len() as u32, 0, 0],
        );
        // The list items say their list and level in their own properties.
        let page = 0x800;
        for (run, list, level) in [(1usize, 1u16, 0u8), (2, 1, 0), (3, 2, 1)] {
            let grp = [&[0u8, 0][..], &[0x0A, 0x26, level], &[0x0B, 0x46], &list.to_le_bytes()].concat();
            let at = 300 + run * 20;
            w[page + at] = grp.len().div_ceil(2) as u8;
            w[page + at + 1..page + at + 1 + grp.len()].copy_from_slice(&grp);
            w[page + 6 * 4 + run * 13] = (at / 2) as u8;
        }
        // A page of character runs at page 5: "bold" bold, "both" bold
        // italic underlined struck, "up" raised by half-points.
        let chars = 0xA00;
        let looks: [(u32, u32, &[u8]); 3] = [
            (0x406, 0x40A, &[0x35, 0x08, 1]),
            (0x40B, 0x40F, &[0x35, 0x08, 1, 0x36, 0x08, 1, 0x3E, 0x2A, 1, 0x37, 0x08, 1]),
            (0x410, 0x412, &[0x45, 0x48, 6, 0]),
        ];
        let bounds = [0x406u32, 0x40A, 0x40B, 0x40F, 0x410, 0x412];
        for (i, fc) in bounds.iter().enumerate() {
            w[chars + i * 4..chars + i * 4 + 4].copy_from_slice(&fc.to_le_bytes());
        }
        let mut at = 400usize;
        for (from, _, grp) in looks {
            let run = bounds.iter().position(|b| *b == from).unwrap();
            w[chars + at] = grp.len() as u8;
            w[chars + at + 1..chars + at + 1 + grp.len()].copy_from_slice(grp);
            w[chars + 6 * 4 + run] = (at / 2) as u8;
            at += 20;
        }
        w[chars + 511] = 5;
        let bin = table.len() as u32;
        table.extend(0x406u32.to_le_bytes());
        table.extend(0x412u32.to_le_bytes());
        table.extend(5u32.to_le_bytes());
        w[0xFA..0xFE].copy_from_slice(&bin.to_le_bytes());
        w[0xFE..0x102].copy_from_slice(&12u32.to_le_bytes());
        // Two lists of one level each (the first numbered, the second a
        // bullet at its second level is not there: a simple list), and
        // the overrides that name them.
        let lst = table.len() as u32;
        table.extend(2u16.to_le_bytes());
        for id in [7u32, 9] {
            let mut head = [0u8; 28];
            head[..4].copy_from_slice(&id.to_le_bytes());
            head[26] = u8::from(id == 7);
            table.extend(head);
        }
        let lst_len = table.len() as u32 - lst;
        let level = |format: u8| {
            let mut l = [0u8; 28];
            l[4] = format;
            [&l[..], &1u16.to_le_bytes(), &[b'%', 0]].concat()
        };
        table.extend(level(0));
        for format in [23u8, 0, 23, 23, 23, 23, 23, 23, 23] {
            table.extend(level(format));
        }
        let lfo = table.len() as u32;
        table.extend(2u32.to_le_bytes());
        for id in [7u32, 9] {
            table.extend(id.to_le_bytes());
            table.extend([0; 12]);
        }
        w[0x2E2..0x2E6].copy_from_slice(&lst.to_le_bytes());
        w[0x2E6..0x2EA].copy_from_slice(&lst_len.to_le_bytes());
        w[0x2EA..0x2EE].copy_from_slice(&lfo.to_le_bytes());
        let mut rich = Rich::default();
        read(&w, &table, &mut rich);
        assert_eq!(
            rich.html,
            "<p>plain <b>bold</b> <b><i><u><s>both</s></u></i></b> <sup>up</sup></p><ol><li>one</li><li>two<ol><li>deep</li></ol></li></ol><p>after</p>"
        );
        assert_eq!(
            sprms(&[0x35, 0x08, 1, 0x08, 0xD6, 3, 0, 9, 9, 0x0B, 0x46, 2, 0, 0x3E]).collect::<Vec<_>>().len(),
            3
        );
        for cut in (0..w.len()).step_by(17) {
            let _ = read(&w[..cut], &table[..cut.min(table.len())], &mut Rich::default());
        }
    }
}
