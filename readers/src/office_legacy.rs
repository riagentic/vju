//! Office 97's compound files (Word, Excel, PowerPoint): read from their
//! own streams.

use crate::office_kit::Rich;
use crate::schema::{Body, Doc};
use crate::util;

/// A Word/Excel/PowerPoint 97 document, from its compound-file streams.
pub fn read(doc: Doc, id: &str, bytes: &[u8]) -> Result<Doc, String> {
    Ok(legacy(doc, id, bytes))
}

/// A Word/Excel/PowerPoint 97 document, from its compound-file streams.
fn legacy(doc: Doc, id: &str, bytes: &[u8]) -> Doc {
    let Some(ole) = crate::ole::Ole::open(bytes) else {
        let why = format!("{}: the file is not an OLE2 document", doc.summary);
        return doc.note("not a compound document: the OLE2 header is missing").body(Body::unsupported(why));
    };
    let names: Vec<String> = ole
        .streams()
        .iter()
        .filter(|s| !s.name.chars().any(|c| c.is_control()))
        .map(|s| format!("{} ({})", s.name, util::size(s.size)))
        .collect();
    let mut doc = if names.is_empty() {
        doc
    } else {
        doc.meta("streams", names.join(", ").chars().take(600).collect::<String>())
    };
    let mut summary = match id {
        "doc" => "Word 97 document",
        "xls" => "Excel 97 workbook",
        "ppt" => "PowerPoint 97 deck",
        _ => "Compound document",
    }
    .to_string();
    // The streams say what the document really is, whatever its name (or
    // the detector) thought: a Word stream is a Word document.
    let has = |name: &str| ole.streams().iter().any(|s| s.name.eq_ignore_ascii_case(name));
    // A password-protected Office file is an OLE2 container whose one
    // encrypted stream holds the real package: say so, instead of calling
    // it a Word document that lost its text.
    if has("EncryptedPackage") {
        return doc
            .note("its contents are encrypted: Office opens it with the password; its streams are listed above")
            .summary("Encrypted Office document".to_string())
            .body(Body::unsupported("password-protected Office document"));
    }
    if let Some(w) = ole.stream("WordDocument")
        && word_encrypted(&w)
    {
        return doc
            .note("its text is encrypted: Word opens it with the password")
            .summary("Encrypted Word document".to_string())
            .body(Body::unsupported("password-protected Word document"));
    }
    if let Some(w) = ole.stream("Workbook").or_else(|| ole.stream("Book"))
        && xls_encrypted(&w)
    {
        return doc
            .note("its sheets are encrypted: Excel opens it with the password")
            .summary("Encrypted Excel workbook".to_string())
            .body(Body::unsupported("password-protected Excel workbook"));
    }
    for (k, v) in crate::ole::properties(&ole) {
        doc = doc.meta(k, v);
    }
    let actual = if has("WordDocument") {
        "doc"
    } else if has("Workbook") || has("Book") {
        "xls"
    } else if has("PowerPoint Document") {
        "ppt"
    } else {
        id
    };
    let mut note = None;
    let mut cut = false;
    let body = match actual {
        "doc" => match ole.stream("WordDocument") {
            Some(w) => {
                let table = ole.stream(crate::office_doc97::table_name(&w)).unwrap_or_default();
                let mut rich = Rich::default();
                let stats = crate::office_doc97::read(&w, &table, &mut rich);
                rich.cut = stats.cut;
                if rich.words() == 0 && rich.pics.shown == 0 {
                    return doc
                        .summary("Word 97 document · no text")
                        .body(Body::unsupported("the document holds no text; the file's details are above"));
                }
                let mut doc = doc.summary(format!(
                    "Word 97 document · {} · {}",
                    util::counted(stats.paragraphs, "paragraph", "paragraphs"),
                    util::counted(rich.words(), "word", "words")
                ));
                for (k, n) in [("tables", stats.tables), ("notes", stats.notes), ("comments", stats.comments)] {
                    if n > 0 {
                        doc = doc.meta(k, n.to_string());
                    }
                }
                if stats.pictures > 0 {
                    doc = doc.note(format!(
                        "{} not shown",
                        util::counted(stats.pictures, "picture or drawn object is", "pictures or drawn objects are")
                    ));
                }
                return rich.into_doc(doc, "");
            }
            None => Body::unsupported("the Word document stream is missing"),
        },
        "xls" => match ole.stream("Workbook").or_else(|| ole.stream("Book")) {
            Some(w) => {
                let book = crate::office_biff::read(&w);
                if book.date1904 {
                    doc = doc.meta("date system", "1904");
                }
                if book.formulas > 0 {
                    doc = doc.note(format!(
                        "{}: only the result is shown, for its text uses something this reader does not know for certain",
                        util::counted(book.formulas, "formula has no text here", "formulas have no text here")
                    ));
                }
                if book.charts > 0 {
                    doc = doc.note(format!(
                        "{} on its sheets {} not shown: this format's chart records are not read",
                        util::counted(book.charts, "chart", "charts"),
                        if book.charts == 1 { "is" } else { "are" }
                    ));
                }
                if !book.other.is_empty() {
                    doc = doc.note(format!("not a grid of cells, so not shown: {}", book.other.join(", ")));
                }
                return crate::office_kit::workbook(doc, "Excel 97 workbook", book.grids);
            }
            None => Body::unsupported("the workbook stream is missing"),
        },
        "ppt" => match ole.stream("PowerPoint Document") {
            Some(p) => {
                let mut rich = Rich::default();
                let pictures =
                    ole.streams().iter().any(|s| s.name == "Pictures").then(|| ole.stream("Pictures")).flatten();
                if let Some((slides, hidden, with_notes)) =
                    crate::office_ppt97::read(&p, pictures.as_deref(), &mut rich)
                {
                    let mut summary = format!("PowerPoint 97 deck · {}", util::counted(slides, "slide", "slides"));
                    if with_notes > 0 {
                        summary.push_str(&format!(" · {with_notes} with notes"));
                    }
                    let mut doc = doc.summary(summary);
                    if hidden > 0 {
                        doc = doc.note(format!(
                            "{} hidden in the show, shown here and marked",
                            util::counted(hidden, "slide is", "slides are")
                        ));
                    }
                    return rich.into_doc(doc, "");
                }
                let text = ppt_text(&p);
                let words = text.split_whitespace().count();
                summary = format!("PowerPoint 97 deck · {}", util::counted(words, "word", "words"));
                if text.trim().is_empty() {
                    Body::unsupported("its slides hold no text this reader can find")
                } else {
                    note = Some("its slides' text, in reading order; the design is not kept");
                    let (text, c) = util::cap_text(&text);
                    cut |= c;
                    Body::Text { text, lang: None, mono: false, lines: 0 }
                }
            }
            None => Body::unsupported("the PowerPoint document stream is missing"),
        },
        _ => Body::unsupported("no text stream this reader opens"),
    };
    let mut doc = doc.summary(summary);
    if let Some(note) = note {
        doc = doc.note(note);
    }
    if cut {
        doc = doc.note("only the first 2 MB are shown");
    }
    doc.body(body)
}

fn u16le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]))
}

fn u32le(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Whether a Word FIB says its text is encrypted (`fEncrypted`, flags bit
/// 8, at offset 10).
fn word_encrypted(w: &[u8]) -> bool {
    u16le(w, 10).is_some_and(|flags| flags & 0x0100 != 0)
}

/// Whether a BIFF workbook has a FILEPASS record (0x002F): its sheets are
/// encrypted, and the records after it are not readable.
fn xls_encrypted(w: &[u8]) -> bool {
    let mut at = 0usize;
    while let (Some(kind), Some(len)) = (u16le(w, at), u16le(w, at + 2)) {
        if kind == 0x002F {
            return true;
        }
        at += 4 + len as usize;
    }
    false
}

/// A PowerPoint 97 stream's text atoms, in reading order, once each.
///
/// The stream is a tree: a slide's text lives inside its container record,
/// so a walk that skips a container's body finds nothing. Descend, and
/// read the atoms at every level.
fn ppt_text(b: &[u8]) -> String {
    use std::collections::HashSet;
    fn walk(b: &[u8], depth: u32, lines: &mut Vec<String>, seen: &mut HashSet<String>) {
        let mut at = 0usize;
        while at + 8 <= b.len() && lines.len() < 2000 {
            let ver = u16le(b, at).unwrap_or(0);
            let kind = u16le(b, at + 2).unwrap_or(0);
            let len = u32le(b, at + 4).unwrap_or(0) as usize;
            let Some(data) = b.get(at + 8..at + 8 + len) else { break };
            if ver & 0x000F == 0x000F {
                // A container: its records are the body, not padding.
                if depth < 32 {
                    walk(data, depth + 1, lines, seen);
                }
            } else {
                let text = match kind {
                    0x0FA0 => utf16le(data), // TextCharsAtom
                    0x0FA8 => cp1252(data),  // TextBytesAtom
                    0x0FBA => cp1252(data),  // CString
                    _ => String::new(),
                };
                for line in text.split(['\r', '\n', '\u{0b}']) {
                    let line = line.trim();
                    if line.len() > 1 && seen.insert(line.to_string()) {
                        lines.push(line.to_string());
                    }
                }
            }
            // Records are packed exactly: a 4-byte pad would step into the
            // next record's header.
            at += 8 + len;
        }
    }
    let mut lines = Vec::new();
    walk(b, 0, &mut lines, &mut HashSet::new());
    lines.join("\n")
}

fn utf16le(raw: &[u8]) -> String {
    let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// Windows-1252 (Latin-1 for the bytes it leaves alone).
fn cp1252(raw: &[u8]) -> String {
    raw.iter()
        .map(|b| match b {
            0x80 => '€',
            0x82 => '‚',
            0x83 => 'ƒ',
            0x84 => '„',
            0x85 => '…',
            0x86 => '†',
            0x87 => '‡',
            0x88 => 'ˆ',
            0x89 => '‰',
            0x8A => 'Š',
            0x8B => '‹',
            0x8C => 'Œ',
            0x8E => 'Ž',
            0x91 => '‘',
            0x92 => '’',
            0x93 => '“',
            0x94 => '”',
            0x95 => '•',
            0x96 => '–',
            0x97 => '—',
            0x98 => '˜',
            0x99 => '™',
            0x9A => 'š',
            0x9B => '›',
            0x9C => 'œ',
            0x9E => 'ž',
            0x9F => 'Ÿ',
            _ => *b as char,
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::office::read;

    /// A compound file holding one stream (at least the mini-stream cutoff,
    /// so its chain is a plain FAT chain). Enough OLE2 for the reader.
    fn ole(name: &str, data: &[u8]) -> Vec<u8> {
        ole_streams(&[(name, data)])
    }

    /// A compound file holding several streams, each at least the
    /// mini-stream cutoff. The FAT grows with the streams: enough
    /// sectors to describe the FATs, the directory and every stream —
    /// up to the header DIFAT's 109 FAT sectors.
    fn ole_streams(streams: &[(&str, &[u8])]) -> Vec<u8> {
        const S: usize = 512;
        let padded: Vec<Vec<u8>> = streams
            .iter()
            .map(|(_, data)| {
                let mut data = data.to_vec();
                data.resize(data.len().max(4096).div_ceil(S) * S, 0);
                data
            })
            .collect();
        let total: usize = padded.iter().map(|d| d.len() / S).sum();
        // k FAT sectors, each describing 128 sectors: k*128 must reach
        // past the k FATs, the directory and every stream sector.
        let k = (total + 1).div_ceil(127);
        assert!(k <= 109, "the header's DIFAT holds 109 FAT sectors");
        let sectors = k + 1 + total;
        let mut out = vec![0u8; (sectors + 1) * S];
        // Header.
        out[0..8].copy_from_slice(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
        out[24..26].copy_from_slice(&0x003Eu16.to_le_bytes());
        out[26..28].copy_from_slice(&3u16.to_le_bytes());
        out[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
        out[30..32].copy_from_slice(&9u16.to_le_bytes());
        out[32..34].copy_from_slice(&6u16.to_le_bytes());
        out[44..48].copy_from_slice(&(k as u32).to_le_bytes());
        out[48..52].copy_from_slice(&(k as u32).to_le_bytes()); // first directory sector
        out[56..60].copy_from_slice(&4096u32.to_le_bytes());
        out[60..64].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes()); // no mini FAT
        out[64..68].copy_from_slice(&0u32.to_le_bytes());
        out[68..72].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes()); // no DIFAT sector
        out[72..76].copy_from_slice(&0u32.to_le_bytes());
        for i in 0..109 {
            let v = if i < k { i as u32 } else { 0xFFFF_FFFF };
            out[76 + i * 4..80 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        // FAT: sectors 0..k-1 are the FATs, sector k the directory,
        // k+1.. the streams; each stream is its own chain.
        {
            let mut entry = |s: usize, v: u32| {
                let at = (s / 128 + 1) * S + (s % 128) * 4;
                out[at..at + 4].copy_from_slice(&v.to_le_bytes());
            };
            for s in 0..k {
                entry(s, 0xFFFF_FFFD); // a FAT sector
            }
            entry(k, 0xFFFF_FFFE); // the directory: one sector, no chain
            let mut start = k + 1;
            for d in &padded {
                let n = d.len() / S;
                for i in 0..n {
                    entry(start + i, if i + 1 == n { 0xFFFF_FFFE } else { (start + i + 1) as u32 });
                }
                start += n;
            }
        }
        // Directory: the root, then the streams, each the next one's right
        // sibling.
        let dir = (k + 1) * S;
        fn put(out: &mut [u8], at: usize, name: &str, kind: u8, start: u32, size: u64) {
            let units: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            for (i, u) in units.iter().enumerate() {
                out[at + i * 2..at + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            out[at + 64..at + 66].copy_from_slice(&((units.len() * 2) as u16).to_le_bytes());
            out[at + 66] = kind;
            out[at + 67] = 1;
            for i in 0..3 {
                out[at + 68 + i * 4..at + 72 + i * 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
            }
            out[at + 116..at + 120].copy_from_slice(&start.to_le_bytes());
            out[at + 120..at + 128].copy_from_slice(&size.to_le_bytes());
        }
        put(&mut out, dir, "Root Entry", 5, 0xFFFF_FFFE, 0);
        out[dir + 76..dir + 80].copy_from_slice(&1u32.to_le_bytes()); // root's child
        let mut at = k + 1;
        for (i, (name, _)) in streams.iter().enumerate() {
            let entry_at = dir + (i + 1) * 128;
            put(&mut out, entry_at, name, 2, at as u32, padded[i].len() as u64);
            let right = if i + 1 < streams.len() { (i + 2) as u32 } else { 0xFFFF_FFFF };
            out[entry_at + 72..entry_at + 76].copy_from_slice(&right.to_le_bytes());
            at += padded[i].len() / S;
        }
        // The streams' bytes.
        let mut at = (k + 2) * S;
        for d in &padded {
            out[at..at + d.len()].copy_from_slice(d);
            at += d.len();
        }
        out
    }

    fn rec(kind: u16, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    #[test]
    fn a_word_97_file_reads_its_text_fallback() {
        let mut w = vec![0u8; 4096];
        w[0..2].copy_from_slice(&0xA5ECu16.to_le_bytes());
        w[2..4].copy_from_slice(&101u16.to_le_bytes()); // Word 6: no piece table
        w[0x18..0x1C].copy_from_slice(&0x400u32.to_le_bytes());
        w[0x1C..0x20].copy_from_slice(&(0x400u32 + 9).to_le_bytes());
        w[0x400..0x409].copy_from_slice(b"Hello OLE");
        let p = crate::scratch::file("a.doc", ole("WordDocument", &w));
        let doc = read(&p, Some("doc")).unwrap();
        let Body::Html { html } = doc.body else { panic!("{:?}", doc.body) };
        assert!(html.contains("<p>Hello OLE</p>"), "{html}");
    }

    /// A Word 97 document whose text is past the text cap: the body is
    /// the cap's head, the word count is the file's true one, and the
    /// note says the rest is not shown.
    #[test]
    fn a_huge_word_97_text_is_capped_and_says_so() {
        let mut w = vec![0u8; 0x400 + 3 * 1024 * 1024];
        w[0..2].copy_from_slice(&0xA5ECu16.to_le_bytes());
        w[2..4].copy_from_slice(&101u16.to_le_bytes()); // Word 6: no piece table
        w[0x18..0x1C].copy_from_slice(&0x400u32.to_le_bytes());
        w[0x1C..0x20].copy_from_slice(&(0x400u32 + 3 * 1024 * 1024).to_le_bytes());
        w[0x400..].fill(b'a');
        let p = crate::scratch::file("huge.doc", ole("WordDocument", &w));
        let doc = read(&p, Some("doc")).unwrap();
        let Body::Html { html } = doc.body else { panic!("{:?}", doc.body) };
        assert!(html.len() <= crate::schema::TEXT_CAP + 100_000, "only the head is shown: {}", html.len());
        assert!(doc.notes.iter().any(|n| n.contains("only the first 2 MB")), "{:?}", doc.notes);
    }

    #[test]
    fn a_password_protected_office_file_says_so() {
        let p = crate::scratch::file(
            "secret.docx",
            ole_streams(&[("EncryptionInfo", b"cipher header"), ("EncryptedPackage", b"ciphertext")]),
        );
        let doc = read(&p, Some("docx")).unwrap();
        assert_eq!(doc.summary, "Encrypted Office document");
        assert!(doc.meta.iter().any(|m| m.k == "streams" && m.v.contains("EncryptedPackage")));
        let Body::Unsupported { why, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(why, "password-protected Office document");
        assert!(doc.notes.iter().any(|n| n.contains("encrypted")));
    }

    #[test]
    fn a_password_protected_word_file_says_so() {
        let mut w = vec![0u8; 4096];
        w[0..2].copy_from_slice(&0xA5ECu16.to_le_bytes());
        w[2..4].copy_from_slice(&193u16.to_le_bytes());
        w[10..12].copy_from_slice(&0x0100u16.to_le_bytes()); // fEncrypted
        w[0x400..0x409].copy_from_slice(b"not plain");
        let p = crate::scratch::file("secret.doc", ole("WordDocument", &w));
        let doc = read(&p, Some("doc")).unwrap();
        assert_eq!(doc.summary, "Encrypted Word document");
        let Body::Unsupported { why, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(why, "password-protected Word document");
    }

    #[test]
    fn a_password_protected_excel_file_says_so() {
        let bof = [0x00, 0x06, 0x05, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut w = Vec::new();
        w.extend(rec(0x0809, &bof));
        w.extend(rec(0x002F, &[0x01, 0x00, 0, 0]));
        let p = crate::scratch::file("secret.xls", ole("Workbook", &w));
        let doc = read(&p, Some("xls")).unwrap();
        assert_eq!(doc.summary, "Encrypted Excel workbook");
        let Body::Unsupported { why, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(why, "password-protected Excel workbook");
    }

    #[test]
    fn a_powerpoint_slide_container_is_read_through() {
        // A slide container (recVer 0xF) holding one TextCharsAtom: the
        // text lives inside the body, not beside it.
        let text: Vec<u8> = "Hello slide".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let mut atom = Vec::new();
        atom.extend(0u16.to_le_bytes()); // recVer
        atom.extend(0x0FA0u16.to_le_bytes()); // TextCharsAtom
        atom.extend((text.len() as u32).to_le_bytes());
        atom.extend(text);
        let mut slide = Vec::new();
        slide.extend(0x000Fu16.to_le_bytes()); // recVer 0xF: a container
        slide.extend(0x03E8u16.to_le_bytes()); // Slide
        slide.extend((atom.len() as u32).to_le_bytes());
        slide.extend(atom);
        assert_eq!(ppt_text(&slide), "Hello slide");
    }

    #[test]
    fn an_excel_97_file_reads_its_sheet() {
        let mut sst = Vec::new();
        sst.extend_from_slice(&1u32.to_le_bytes());
        sst.extend_from_slice(&1u32.to_le_bytes());
        sst.extend_from_slice(&2u16.to_le_bytes());
        sst.push(0);
        sst.extend_from_slice(b"Hi");
        let bof = [0x00, 0x06, 0x05, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let sheet = [0x00, 0x06, 0x10, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let label = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut w = Vec::new();
        w.extend(rec(0x0809, &bof));
        w.extend(rec(0x00FC, &sst));
        w.extend(rec(0x0809, &sheet));
        w.extend(rec(0x00FD, &label));
        w.extend(rec(0x000A, &[]));
        let p = crate::scratch::file("a.xls", ole("Workbook", &w));
        let doc = read(&p, Some("xls")).unwrap();
        let Body::Sheets { sheets } = doc.body else { panic!("{:?}", doc.body) };
        assert_eq!((sheets[0].columns.as_slice(), sheets[0].rows[0][0].as_str()), (&["A".to_string()][..], "Hi"));
    }
}
