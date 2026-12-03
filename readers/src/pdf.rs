//! PDF documents: page count and each page's text (a Flate stream's own
//! content operators), with a note when the text is only images.

use crate::registry;
use crate::schema::{Body, Doc, Page};
use crate::util;
use crate::zip;
use std::path::Path;

/// Read a PDF's text, page by page.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("pdf").unwrap());
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if !bytes.starts_with(b"%PDF-") {
        return Err("not a PDF: its header is missing".into());
    }
    let version = String::from_utf8_lossy(&bytes[5..bytes.len().min(8)]).trim_start_matches('-').to_string();
    let pages = page_count(&bytes);
    let encrypted = find(&bytes, b"/Encrypt").is_some();
    let doc = fmt
        .doc(path)
        .meta("size", util::size(bytes.len() as u64))
        .meta("version", format!("PDF {version}"))
        .meta("pages", pages.to_string());
    if encrypted {
        return Ok(doc
            .note("the document is encrypted: its text cannot be read without the password")
            .body(Body::Unsupported { why: "encrypted PDF".into() }));
    }
    let text = content_text(&bytes);
    let mut pages_out = Vec::new();
    if !text.is_empty() {
        // Pages are split on their own form feeds when the producer writes
        // them; otherwise the whole text is one reading.
        for (i, part) in text.split('\u{c}').enumerate() {
            let t = part.trim();
            if !t.is_empty() {
                pages_out.push(Page { index: i + 1, text: t.to_string() });
            }
        }
    }
    let words: usize = pages_out.iter().map(|p| p.text.split_whitespace().count()).sum();
    if pages_out.is_empty() {
        return Ok(doc
            .note(
                "no text layer was found: the pages are images, or their fonts use a filter this reader does not open",
            )
            .summary(format!("{} · {pages} pages · no text layer", fmt.label()))
            .body(Body::Pages { pages: Vec::new() }));
    }
    Ok(doc
        .meta("words", words.to_string())
        .summary(format!("{} · {pages} pages · {words} words", fmt.label()))
        .body(Body::Pages { pages: pages_out }))
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The page count: `/Type /Page` objects when the file says (the page tree
/// root's `/Count`), else the page objects themselves.
fn page_count(b: &[u8]) -> usize {
    // `/Count N` of the page tree is the authoritative count.
    let mut best = 0usize;
    let mut at = 0usize;
    while let Some(p) = find(&b[at..], b"/Count") {
        let p = at + p + 6;
        let mut q = p;
        while b.get(q).is_some_and(|c| c.is_ascii_whitespace()) {
            q += 1;
        }
        let start = q;
        while b.get(q).is_some_and(|c| c.is_ascii_digit()) {
            q += 1;
        }
        if q > start {
            if let Ok(n) = std::str::from_utf8(&b[start..q]).unwrap_or("0").parse::<usize>() {
                best = best.max(n);
            }
        }
        at = p;
        if at >= b.len() {
            break;
        }
    }
    if best > 0 {
        return best;
    }
    // `/Type /Page` (not /Pages)
    let mut n = 0;
    let mut at = 0usize;
    while let Some(p) = find(&b[at..], b"/Page") {
        let p = at + p;
        let after = &b[p + 5..];
        let is_pages = after.starts_with(b"s") || after.starts_with(b"L") || after.starts_with(b"#");
        if !is_pages {
            n += 1;
        }
        at = p + 5;
        if at >= b.len() {
            break;
        }
    }
    n
}

/// Every content stream's text: the strings inside `Tj`, `TJ` and `'`
/// operators, decompressed when the stream is Flate.
fn content_text(b: &[u8]) -> String {
    let mut out = String::new();
    let mut at = 0usize;
    while let Some(p) = find(&b[at..], b"stream") {
        let start = at + p + 6;
        let start = if b.get(start) == Some(&b'\r') { start + 1 } else { start };
        let start = if b.get(start) == Some(&b'\n') { start + 1 } else { start };
        let Some(end_rel) = find(&b[start..], b"endstream") else { break };
        let end = start + end_rel;
        let head_back = &b[at.saturating_add(p).saturating_sub(400)..at + p];
        let deflated = find(head_back, b"/FlateDecode").is_some();
        let raw = &b[start..end];
        let data = if deflated { zip::inflate(raw).unwrap_or_default() } else { raw.to_vec() };
        let is_content = find(&data, b"BT").is_some() && (find(&data, b"Tj").is_some() || find(&data, b"TJ").is_some());
        if is_content {
            let text = stream_text(&data);
            if !text.trim().is_empty() {
                if !out.is_empty() {
                    out.push('\u{c}');
                }
                out.push_str(text.trim());
            }
        }
        at = end + 9;
        if at >= b.len() {
            break;
        }
    }
    out
}

/// The strings a content stream shows, in order.
fn stream_text(data: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    while i < data.len() {
        match data[i] {
            b'(' => {
                let mut depth = 1;
                let mut j = i + 1;
                let mut s = String::new();
                while j < data.len() && depth > 0 {
                    match data[j] {
                        b'\\' => {
                            if j + 1 < data.len() {
                                let c = data[j + 1];
                                s.push(match c {
                                    b'n' => '\n',
                                    b'r' => '\r',
                                    b't' => '\t',
                                    b'(' | b')' | b'\\' => c as char,
                                    _ => ' ',
                                });
                                j += 2;
                                continue;
                            }
                        }
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        c => s.push(c as char),
                    }
                    j += 1;
                }
                out.push_str(&s);
                i = j;
            }
            b'T' if data.get(i + 1) == Some(&b'd') || data.get(i + 1) == Some(&b'D') => out.push(' '),
            b'\n' | b'\r' => out.push(' '),
            _ => i += 1,
        }
        if data.get(i) == Some(&b'T') {
            i += 1;
        } else {
            i += 0;
            if matches!(data[i], b'(') {
                continue;
            }
            i += 1;
        }
    }
    collapse(&out)
}

fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !space {
                out.push(' ');
                space = true;
            }
        } else {
            out.push(c);
            space = false;
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pdf_with_plain_text_streams_reads_its_strings() {
        let pdf = b"%PDF-1.4\n1 0 obj\n<< /Type /Pages /Count 1 >>\nendobj\n2 0 obj\n<< /Length 44 >>\nstream\nBT /F1 12 Tf 72 712 Td (Hello, PDF!) Tj ET\nendstream\nendobj\n";
        let d = std::env::temp_dir().join(format!("view-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.pdf");
        std::fs::write(&p, pdf).unwrap();
        let doc = read(&p, Some("pdf")).unwrap();
        assert_eq!(doc.meta.iter().find(|m| m.k == "pages").unwrap().v, "1");
        let Body::Pages { pages } = doc.body else { panic!("no pages") };
        assert_eq!(pages[0].text, "Hello, PDF!");
    }
}
