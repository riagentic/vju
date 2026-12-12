//! PowerPoint 97's document stream: its slides in the presentation's
//! order, each with its title, its text, its notes; the deck's pictures.

use crate::office_kit::{Rich, cp1252, esc, utf16le};
use std::collections::HashMap;

fn u16le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(at)?, *b.get(at.checked_add(1)?)?]))
}

fn u32le(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// One record: whether it holds records, its instance, its kind, its body.
struct Rec<'a> {
    container: bool,
    instance: u16,
    kind: u16,
    body: &'a [u8],
}

/// The records of `b`, side by side.
fn records(b: &[u8]) -> impl Iterator<Item = (usize, Rec<'_>)> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        let (head, kind, len) = (u16le(b, at)?, u16le(b, at + 2)?, u32le(b, at + 4)? as usize);
        let body = b.get(at + 8..(at + 8).checked_add(len)?)?;
        let here = at;
        at += 8 + len;
        Some((here, Rec { container: head & 0xF == 0xF, instance: head >> 4, kind, body }))
    })
}

/// The text of a slide's shape: its kind (0 and 6 are titles, 2 is
/// notes) and its paragraphs.
type Text = (u32, String);

/// Every text in `b`, at any depth: a text header says the kind of the
/// text atom after it.
fn texts(b: &[u8], depth: usize, out: &mut Vec<Text>, kind: &mut u32) {
    for (_, r) in records(b) {
        if out.len() >= 4096 {
            return;
        }
        match (r.container, r.kind) {
            (true, _) if depth < 32 => texts(r.body, depth + 1, out, kind),
            (false, 0x0F9F) => *kind = u32le(r.body, 0).unwrap_or(4),
            (false, 0x0FA0) => out.push((*kind, utf16le(r.body))),
            (false, 0x0FA8) => out.push((*kind, cp1252(r.body))),
            _ => {}
        }
    }
}

/// One slide as the document's slide list names it.
#[derive(Default)]
struct Slide {
    /// Where its own record is, through the persist directory.
    persist: u32,
    id: u32,
    texts: Vec<Text>,
}

/// A slide list's entries: each persist atom, then its texts.
fn slide_list(b: &[u8]) -> Vec<Slide> {
    let mut out: Vec<Slide> = Vec::new();
    let mut kind = 4u32;
    for (_, r) in records(b) {
        match r.kind {
            0x03F3 => out.push(Slide {
                persist: u32le(r.body, 0).unwrap_or(0),
                id: u32le(r.body, 12).unwrap_or(0),
                texts: Vec::new(),
            }),
            0x0F9F => kind = u32le(r.body, 0).unwrap_or(4),
            0x0FA0 | 0x0FA8 => {
                let text = if r.kind == 0x0FA0 { utf16le(r.body) } else { cp1252(r.body) };
                if let Some(s) = out.last_mut() {
                    s.texts.push((kind, text));
                }
            }
            _ => {}
        }
        if out.len() > 20_000 {
            break;
        }
    }
    out
}

/// A text atom's paragraphs as HTML: a line a paragraph, a vertical tab
/// a line break.
fn paragraphs(text: &str, tag: &str) -> String {
    text.split('\r')
        .map(|line| line.trim_matches(|c: char| c.is_control() && c != '\u{b}'))
        .filter(|line| !line.trim().is_empty())
        .map(|line| format!("<{tag}>{}</{tag}>", lines(line)))
        .collect()
}

/// Text whose line ends (a vertical tab, a paragraph end) are breaks.
fn lines(text: &str) -> String {
    text.split(['\r', '\u{b}']).map(esc).collect::<Vec<_>>().join("<br>")
}

/// What the deck holds, drawn into `rich`: `(slides, hidden, with notes)`.
/// `None` when the stream names no slide (the caller falls back).
pub fn read(stream: &[u8], pictures: Option<&[u8]>, rich: &mut Rich) -> Option<(usize, usize, usize)> {
    // The top level: the document, the slides and notes, and the persist
    // directories that say where each one is (a later edit's wins).
    let mut persist: HashMap<u32, usize> = HashMap::new();
    let mut document: Option<&[u8]> = None;
    for (_, r) in records(stream) {
        match r.kind {
            0x03E8 => document = Some(r.body),
            0x1772 => {
                let mut at = 0usize;
                while let Some(head) = u32le(r.body, at) {
                    let (first, count) = (head & 0xFFFFF, (head >> 20) as usize);
                    for i in 0..count {
                        if let Some(offset) = u32le(r.body, at + 4 + i * 4) {
                            persist.insert(first + i as u32, offset as usize);
                        }
                    }
                    at += 4 + count * 4;
                }
            }
            _ => {}
        }
    }
    let (mut slides, mut notes) = (Vec::new(), Vec::new());
    for (_, r) in records(document?) {
        if r.kind == 0x0FF0 {
            match r.instance {
                0 => slides = slide_list(r.body),
                2 => notes = slide_list(r.body),
                _ => {}
            }
        }
    }
    if slides.is_empty() {
        return None;
    }
    let container = |persist_id: u32, kind: u16| -> Option<&[u8]> {
        let at = *persist.get(&persist_id)?;
        records(stream.get(at..)?).next().filter(|(_, r)| r.kind == kind).map(|(_, r)| r.body)
    };
    let (mut hidden_count, mut with_notes) = (0usize, 0usize);
    let total = slides.len();
    for (n, slide) in slides.iter().enumerate() {
        if !rich.room() {
            break;
        }
        // The slide's own record: whether it is hidden, its notes, and
        // the text boxes that are no placeholder.
        let own = container(slide.persist, 0x03EE);
        let (mut hidden, mut notes_id, mut boxes) = (false, 0u32, Vec::new());
        if let Some(body) = own {
            for (_, r) in records(body) {
                match r.kind {
                    0x03EF => notes_id = u32le(r.body, 16).unwrap_or(0),
                    0x03F9 => hidden = u16le(r.body, 10).is_some_and(|f| f & 0x04 != 0),
                    _ => {}
                }
            }
            texts(body, 0, &mut boxes, &mut 4);
        }
        hidden_count += usize::from(hidden);
        rich.push(&format!(
            "<section class=\"slide{}\"><span class=\"label\">Slide {}{}</span>",
            if hidden { " hidden" } else { "" },
            n + 1,
            if hidden { " · hidden in the show" } else { "" }
        ));
        for (kind, text) in slide.texts.iter().chain(boxes.iter()) {
            match kind {
                0 | 6 => rich.push(&format!("<h2>{}</h2>", lines(text.trim()))),
                1 | 5 | 7 | 8 => rich.push(&format!("<ul>{}</ul>", paragraphs(text, "li"))),
                2 => {}
                _ => rich.push(&paragraphs(text, "p")),
            }
        }
        // Its notes: the notes list's entry, or the notes page's own text.
        let note = notes.iter().find(|s| notes_id != 0 && s.id == notes_id);
        let listed: Vec<Text> =
            note.map(|s| s.texts.iter().map(|(k, t)| (*k, t.clone())).collect()).unwrap_or_default();
        // A notes page holds nothing but the notes (the slide on it is a picture).
        let mut own = Vec::new();
        if let Some(body) = note.and_then(|s| container(s.persist, 0x03F0)) {
            texts(body, 0, &mut own, &mut 2);
        }
        let said: String =
            listed.iter().filter(|(kind, _)| *kind == 2).chain(own.iter()).map(|(_, t)| paragraphs(t, "p")).collect();
        if !said.is_empty() {
            with_notes += 1;
            rich.push(&format!("<div class=\"aside\"><b>Notes</b>{said}</div>"));
        }
        rich.push("</section>");
    }
    // The deck's pictures, as its picture stream holds them: each blip's
    // own bytes start at its PNG or JPEG signature.
    let mut gallery = String::new();
    for (_, r) in records(pictures.unwrap_or_default()).take(2000) {
        let head = &r.body[..r.body.len().min(64)];
        let start = head.windows(4).position(|w| w == b"\x89PNG" || w[..3] == [0xFF, 0xD8, 0xFF]);
        if let Some(at) = start {
            gallery.push_str(&rich.img_tag(&r.body[at..], ""));
        } else if (0xF01A..=0xF02A).contains(&r.kind) {
            rich.pics.cut += 1;
        }
    }
    if !gallery.is_empty() {
        rich.push(&format!(
            "<section class=\"slide\"><span class=\"label\">Pictures in this deck</span><div class=\"pics\">{gallery}</div></section>"
        ));
    }
    Some((total, hidden_count, with_notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(container: bool, instance: u16, kind: u16, body: &[u8]) -> Vec<u8> {
        let head = (instance << 4) | if container { 0xF } else { 0 };
        [&head.to_le_bytes()[..], &kind.to_le_bytes(), &(body.len() as u32).to_le_bytes(), body].concat()
    }

    fn text(kind: u32, s: &str) -> Vec<u8> {
        [rec(false, 0, 0x0F9F, &kind.to_le_bytes()), rec(false, 0, 0x0FA8, s.as_bytes())].concat()
    }

    fn persist_atom(reference: u32, id: u32) -> Vec<u8> {
        rec(false, 0, 0x03F3, &[&reference.to_le_bytes()[..], &[0; 8], &id.to_le_bytes(), &[0; 4]].concat())
    }

    /// Slides come in the document's list order with title, bullets and
    /// a free text box; the slide's own record says it is hidden and
    /// names its notes; pictures follow from the picture stream.
    #[test]
    fn a_powerpoint_97_deck_is_its_slides_notes_and_pictures() {
        let list = [
            persist_atom(2, 256),
            text(0, "Plan & goals"),
            text(1, "one\rtwo\x0bmore"),
            persist_atom(9, 257),
            text(6, "Second"),
        ]
        .concat();
        let notes_list = [persist_atom(3, 900), text(2, "Say hello.")].concat();
        let document = rec(true, 0, 0x03E8, &[rec(true, 0, 0x0FF0, &list), rec(true, 2, 0x0FF0, &notes_list)].concat());
        let mut slide_atom = vec![0u8; 24];
        slide_atom[16..20].copy_from_slice(&900u32.to_le_bytes());
        let mut info = vec![0u8; 16];
        info[10] = 0x04;
        let boxed = rec(true, 0, 0xF00D, &text(4, "a text box"));
        let slide =
            rec(true, 0, 0x03EE, &[rec(false, 0, 0x03EF, &slide_atom), rec(false, 0, 0x03F9, &info), boxed].concat());
        let notes = rec(true, 0, 0x03F0, &[]);
        let mut stream = document.clone();
        let (slide_at, notes_at) = (stream.len() as u32, (stream.len() + slide.len()) as u32);
        stream.extend(&slide);
        stream.extend(&notes);
        // Persist ids 2 and 3, from one run starting at 2.
        stream.extend(rec(
            false,
            0,
            0x1772,
            &[&((2u32 << 20) | 2).to_le_bytes()[..], &slide_at.to_le_bytes(), &notes_at.to_le_bytes()].concat(),
        ));
        let pictures = rec(false, 0x6E0, 0xF01E, &[&[0u8; 17][..], b"\x89PNG\r\n\x1a\n"].concat());
        let mut rich = Rich::default();
        assert_eq!(read(&stream, Some(&pictures), &mut rich), Some((2, 1, 1)));
        let h = rich.html;
        assert!(h.contains("<section class=\"slide hidden\"><span class=\"label\">Slide 1 · hidden in the show</span><h2>Plan &amp; goals</h2><ul><li>one</li><li>two<br>more</li></ul><p>a text box</p><div class=\"aside\"><b>Notes</b><p>Say hello.</p></div></section>"), "{h}");
        assert!(h.contains("<span class=\"label\">Slide 2</span><h2>Second</h2></section>"), "{h}");
        assert!(h.contains("Pictures in this deck</span><div class=\"pics\"><img src=\"data:image/png;base64,"), "{h}");
        // No slide list: the caller's fallback; cut anywhere: no panic.
        assert_eq!(read(&rec(true, 0, 0x03E8, &[]), None, &mut Rich::default()), None);
        for cut in 0..stream.len() {
            let _ = read(&stream[..cut], Some(&pictures[..cut.min(pictures.len())]), &mut Rich::default());
        }
    }
}
