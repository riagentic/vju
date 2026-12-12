//! PDF documents: page count and each page's text (a Flate stream's own
//! content operators), with a note when the text is only images.

use crate::registry;
use crate::schema::{Body, Doc, Page};
use crate::util;
use crate::zip;
use std::path::Path;

/// Read a PDF's text, page by page; when Poppler is installed, its pages
/// are drawn too (the window shows the page, the text under it).
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("pdf").unwrap());
    let bytes = crate::read_file(path)?;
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
    // Poppler (when present) draws the pages and reads their text; the
    // window shows real pages, not an approximation. Tests read their
    // text without depending on a machine's tools; a browser tab and a
    // phone have no tools to run. An encrypted file is
    // tried too: many PDFs carry only an owner password, so they open
    // with no password and draw fine.
    #[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
    let rendered = rendered(path, pages);
    #[cfg(any(test, target_arch = "wasm32", target_os = "android"))]
    let rendered: Option<Vec<(Option<String>, String)>> = None;
    if let Some(rendered) = rendered {
        let total = rendered.len();
        let pages_out: Vec<Page> = rendered
            .into_iter()
            .enumerate()
            .map(|(i, (image, text))| Page { index: i + 1, text, image: image.unwrap_or_default() })
            .collect();
        let drawn = pages_out.iter().filter(|p| !p.image.is_empty()).count();
        let pages = pages.max(pages_out.len());
        let mut doc = doc
            .meta("rendered", format!("{} by Poppler", util::counted(drawn, "page", "pages")))
            .meta("encrypted", if encrypted { "yes, with an owner password" } else { "no" })
            .summary(format!("{} · {} · {drawn} drawn", fmt.label(), util::counted(pages, "page", "pages")));
        if encrypted {
            doc = doc.note(
                "the document is encrypted with an owner password: it opens without one, and its pages are drawn",
            );
        }
        if pages > total {
            doc = doc.note(format!(
                "only the first {} {} shown",
                util::counted(total, "page", "pages"),
                if total == 1 { "is" } else { "are" }
            ));
        } else if total > drawn {
            doc = doc.note(format!(
                "only the first {} {} drawn; the rest are text",
                util::counted(drawn, "page", "pages"),
                if drawn == 1 { "is" } else { "are" }
            ));
        }
        return Ok(doc.body(Body::Pages { pages: pages_out }));
    }
    if encrypted {
        return Ok(doc
            .meta("encrypted", "yes")
            .note("the document is encrypted and no renderer opened it without a password; its text cannot be read")
            .body(Body::unsupported("encrypted PDF")));
    }
    let text = content_text(&bytes);
    let mut pages_out = Vec::new();
    if !text.is_empty() {
        // Pages are split on their own form feeds when the producer writes
        // them; otherwise the whole text is one reading.
        for (i, part) in text.split('\u{c}').enumerate() {
            let t = part.trim();
            if !t.is_empty() {
                pages_out.push(Page { index: i + 1, text: t.to_string(), image: String::new() });
            }
        }
    }
    let words: usize = pages_out.iter().map(|p| p.text.split_whitespace().count()).sum();
    if pages_out.is_empty() {
        return Ok(doc
            .note(
                "no text layer was found: the pages are images, or their fonts use a filter this reader does not open",
            )
            .summary(format!("{} · {} · no text layer", fmt.label(), util::counted(pages, "page", "pages")))
            .body(Body::Pages { pages: Vec::new() }));
    }
    Ok(doc
        .meta("words", words.to_string())
        .summary(format!(
            "{} · {} · {}",
            fmt.label(),
            util::counted(pages, "page", "pages"),
            util::counted(words, "word", "words")
        ))
        .body(Body::Pages { pages: pages_out }))
}

#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
/// The most pages one PDF draws (the rest are still counted).
const RENDER_CAP: usize = 8;

/// Keep the drawn pages under 256 MB: the oldest file's go first, never
/// the ones just drawn.
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
const PDF_CACHE_MAX: u64 = 256 * 1024 * 1024;

/// The cached pages of one file: regular PNG files only, by page number —
/// a planted symlink in the cache folder is never a page the window serves.
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
fn cached_pages(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut images: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "png"))
                .filter(|p| std::fs::symlink_metadata(p).map(|m| m.is_file()).unwrap_or(false))
                .collect()
        })
        .unwrap_or_default();
    images.sort_by_key(|p| page_number(p).unwrap_or(0));
    images
}

/// The first pages as PNG files and their text, by Poppler's tools when it
/// is installed (`pdftoppm`, `pdftotext`). Pages are cached by the file's
/// path, size and time, so opening it again draws nothing.
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
fn rendered(path: &Path, pages: usize) -> Option<Vec<(Option<String>, String)>> {
    use std::hash::{Hash, Hasher};
    use std::time::{Duration, Instant};
    let count = pages.clamp(1, RENDER_CAP);
    let md = std::fs::metadata(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (std::path::absolute(path).ok()?, md.len(), md.modified().ok()).hash(&mut h);
    let root = std::env::temp_dir().join("view-pdf");
    let dir = root.join(format!("{:016x}", h.finish()));
    let mut images = cached_pages(&dir);
    if images.is_empty() {
        std::fs::create_dir_all(&dir).ok()?;
        util::private(&dir, true);
        // Whatever in the folder is not a regular file is cleared: a
        // planted symlink must not be written through by the renderer.
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let p = e.path();
                if !std::fs::symlink_metadata(&p).map(|m| m.is_file()).unwrap_or(false) {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        let prefix = dir.join("page");
        let deadline = Instant::now() + Duration::from_secs(20);
        let budget = Duration::from_secs(20);
        let mut cmd = std::process::Command::new("pdftoppm");
        cmd.args(["-png", "-r", "80", "-f", "1", "-l", &count.to_string()])
            .arg(path)
            .arg(&prefix)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let ok = util::run_with_timeout(cmd, deadline, budget, "pdftoppm").map(|s| s.success()).unwrap_or(false);
        if !ok {
            // Pages this run stopped halfway through are not pages: none is
            // kept, so the next open draws afresh instead of serving a cut.
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.extension().is_some_and(|e| e == "png") {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
            return None;
        }
        images = cached_pages(&dir);
        if images.is_empty() {
            return None;
        }
        for p in &images {
            util::private(p, false);
        }
        util::prune_dir(&root, PDF_CACHE_MAX, Some(&dir));
    }
    images.truncate(count);
    let texts = pdftotext(path).unwrap_or_default();
    let total = images.len().max(texts.len());
    if total == 0 {
        return None;
    }
    Some(
        (0..total)
            .map(|i| {
                let image = images.get(i).map(|p| util::file_url(&p.to_string_lossy()));
                (image, texts.get(i).cloned().unwrap_or_default())
            })
            .collect(),
    )
}

/// The page number in `page-12.png` (or `page-012.png`).
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
fn page_number(p: &std::path::Path) -> Option<usize> {
    p.file_stem()?.to_string_lossy().rsplit('-').next()?.parse().ok()
}

/// A PDF's text, one string a page (Poppler's layout mode).
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
fn pdftotext(path: &Path) -> Option<Vec<String>> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(10);
    let budget = Duration::from_secs(10);
    let log = std::env::temp_dir().join(format!("view-pdftotext-{}.log", std::process::id()));
    let mut cmd = std::process::Command::new("pdftotext");
    cmd.args(["-layout", "-enc", "UTF-8"]).arg(path).arg("-").stdin(std::process::Stdio::null());
    if let Ok(file) = std::fs::File::create(&log) {
        cmd.stdout(file);
    } else {
        return None;
    }
    cmd.stderr(std::process::Stdio::null());
    let text = util::run_logged(cmd, deadline, budget, "pdftotext", &log, util::TOOL_CAP).ok()?;
    let mut pages: Vec<String> = text.split('\u{c}').map(|p| p.trim().to_string()).collect();
    // A form feed after the last page is no page.
    while pages.last().is_some_and(String::is_empty) {
        pages.pop();
    }
    Some(pages)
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
        if q > start
            && let Ok(n) = std::str::from_utf8(&b[start..q]).unwrap_or("0").parse::<usize>()
        {
            best = best.max(n);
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
                while j < data.len() && depth > 0 {
                    match data[j] {
                        b'\\' => {
                            if j + 1 < data.len() {
                                let c = data[j + 1];
                                out.push(match c {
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
                        c => out.push(c as char),
                    }
                    j += 1;
                }
                i = j.max(i + 1);
            }
            b'T' if data.get(i + 1) == Some(&b'd') || data.get(i + 1) == Some(&b'D') => {
                out.push(' ');
                i += 1;
            }
            b'\n' | b'\r' => {
                out.push(' ');
                i += 1;
            }
            _ => i += 1,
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
        let p = crate::scratch::file("a.pdf", pdf);
        let doc = read(&p, Some("pdf")).unwrap();
        assert_eq!(doc.meta.iter().find(|m| m.k == "pages").unwrap().v, "1");
        let Body::Pages { pages } = doc.body else { panic!("no pages") };
        assert_eq!(pages[0].text, "Hello, PDF!");
    }

    #[test]
    fn truncated_or_odd_content_streams_do_not_panic() {
        assert_eq!(stream_text(b"(abc)"), "abc");
        assert_eq!(stream_text(b"(abc"), "abc");
        assert_eq!(stream_text(b"(a(b)c) Td (d)"), "abc d");
        assert_eq!(stream_text(b""), "");
        assert_eq!(stream_text(b")("), "");
        assert_eq!(stream_text(b"(a\\"), "a");
        assert_eq!(stream_text(b"(a\\)b)"), "a)b");
    }

    #[test]
    fn an_encrypted_pdf_opens_with_its_reason() {
        let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Pages /Count 2 >>\nendobj\n2 0 obj\n<< /Encrypt 3 0 R >>\nendobj\n";
        let p = crate::scratch::file("locked.pdf", pdf);
        let doc = read(&p, Some("pdf")).unwrap();
        assert_eq!(doc.meta.iter().find(|m| m.k == "encrypted").unwrap().v, "yes");
        let Body::Unsupported { why, .. } = doc.body else { panic!("not unsupported") };
        assert_eq!(why, "encrypted PDF");
        assert!(doc.notes.iter().any(|n| n.contains("encrypted")));
    }
}
