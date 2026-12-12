//! PDF documents: page count, the document's own facts (its Info
//! strings, page size, outline, whether it is tagged, linearized, a
//! form) and each page's text (a Flate stream's own content operators),
//! with a note when the text is only images.

use crate::registry;
use crate::schema::{Body, Doc, Page};
use crate::util;
use crate::zip;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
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
    let objs = objects(&bytes);
    let pages = page_count(&bytes, &objs);
    let encrypted = find(&bytes, b"/Encrypt").is_some();
    let doc = fmt
        .doc(path)
        .meta("size", util::size(bytes.len() as u64))
        .meta("version", format!("PDF {version}"))
        .meta("pages", pages.to_string());
    let doc = facts(&bytes, &objs, encrypted).into_iter().fold(doc, |doc, (k, v)| doc.meta(k, v));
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
const RENDER_CAP: usize = 16;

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

/// The most bytes of object streams one PDF is opened for.
const OBJECT_CAP: usize = 64 * 1024 * 1024;

/// Every object by its number, a later one (an update) over an earlier:
/// those written plainly, and those packed in object streams.
fn objects(b: &[u8]) -> HashMap<u32, Cow<'_, [u8]>> {
    let mut out: HashMap<u32, Cow<'_, [u8]>> = HashMap::new();
    let mut packed: Vec<&[u8]> = Vec::new();
    let mut at = 0usize;
    while let Some(p) = find(&b[at..], b" obj") {
        let p = at + p;
        at = p + 4;
        // `12 0 obj`: the generation, a space, the number.
        let digits_back = |end: usize| (0..end).rev().take_while(|i| b[*i].is_ascii_digit()).count();
        let generation = digits_back(p);
        if generation == 0 || p - generation == 0 || b[p - generation - 1] != b' ' {
            continue;
        }
        let end = p - generation - 1;
        let number = digits_back(end);
        let Some(n) = std::str::from_utf8(&b[end - number..end]).ok().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let body = &b[at..];
        let body = &body[..find(body, b"endobj").unwrap_or(body.len())];
        at += body.len();
        if find(&body[..body.len().min(400)], b"/ObjStm").is_some() {
            packed.push(body);
        }
        out.insert(n, Cow::Borrowed(body));
        if out.len() > 2_000_000 {
            break;
        }
    }
    let mut budget = OBJECT_CAP;
    for body in packed {
        let Some(s) = find(body, b"stream") else { continue };
        let dict = &body[..s];
        let start = s + 6 + usize::from(body.get(s + 6) == Some(&b'\r'));
        let start = start + usize::from(body.get(start) == Some(&b'\n'));
        let raw = body.get(start..).unwrap_or_default();
        let raw = &raw[..find(raw, b"endstream").unwrap_or(raw.len())];
        let data =
            if find(dict, b"/FlateDecode").is_some() { zip::inflate(raw).unwrap_or_default() } else { raw.to_vec() };
        if data.len() > budget {
            break;
        }
        budget -= data.len();
        let (Some(count), Some(first)) = (number(value(dict, "N")), number(value(dict, "First"))) else { continue };
        // The stream's head: each object's number and where it starts.
        let head = String::from_utf8_lossy(data.get(..first.min(data.len())).unwrap_or_default()).into_owned();
        let pairs: Vec<usize> =
            head.split_ascii_whitespace().filter_map(|n| n.parse().ok()).take(count.min(100_000) * 2).collect();
        for (i, pair) in pairs.as_chunks::<2>().0.iter().enumerate() {
            let from = first.saturating_add(pair[1]);
            let to = pairs.get(i * 2 + 3).map_or(data.len(), |next| first.saturating_add(*next)).min(data.len());
            if let (Ok(n), Some(body)) = (u32::try_from(pair[0]), data.get(from..to.max(from))) {
                out.insert(n, Cow::Owned(body.to_vec()));
            }
        }
    }
    out
}

/// What follows `/key` in a dictionary's bytes (the key whole: `/First`
/// is not `/FirstChar`).
fn value<'a>(dict: &'a [u8], key: &str) -> Option<&'a [u8]> {
    let mut at = 0usize;
    while let Some(p) = find(dict.get(at..)?, key.as_bytes()) {
        let (slash, end) = (at + p, at + p + key.len());
        at = end;
        if slash > 0 && dict[slash - 1] == b'/' && !dict.get(end).is_some_and(|c| c.is_ascii_alphanumeric()) {
            let rest = &dict[end..];
            let skip = rest.iter().take_while(|c| c.is_ascii_whitespace()).count();
            return Some(&rest[skip..]);
        }
    }
    None
}

/// The number a value starts with.
fn number(v: Option<&[u8]>) -> Option<usize> {
    let v = v?;
    let digits = v.iter().take_while(|c| c.is_ascii_digit()).count();
    std::str::from_utf8(&v[..digits]).ok()?.parse().ok()
}

/// The object a value refers to (`12 0 R`).
fn reference(v: Option<&[u8]>) -> Option<u32> {
    let v = v?;
    let text = String::from_utf8_lossy(&v[..v.len().min(32)]).into_owned();
    let mut words = text.split_ascii_whitespace();
    let n = words.next()?.parse().ok()?;
    words.next()?.parse::<u32>().ok()?;
    words.next()?.starts_with('R').then_some(n)
}

/// A string value as text: `(literal)` with its escapes or `<hex>`,
/// UTF-16 when it says so, else the document encoding.
fn string(v: &[u8]) -> Option<String> {
    let mut raw: Vec<u8> = Vec::new();
    match v.first()? {
        b'(' => {
            let (mut depth, mut i) = (1usize, 1usize);
            while i < v.len() && raw.len() < 4096 {
                let c = v[i];
                i += 1;
                match c {
                    b'\\' => {
                        let Some(&e) = v.get(i) else { break };
                        i += 1;
                        match e {
                            b'n' => raw.push(b'\n'),
                            b'r' => raw.push(b'\r'),
                            b't' => raw.push(b'\t'),
                            b'0'..=b'7' => {
                                let mut n = u32::from(e - b'0');
                                for _ in 0..2 {
                                    match v.get(i) {
                                        Some(d @ b'0'..=b'7') => {
                                            n = n * 8 + u32::from(d - b'0');
                                            i += 1;
                                        }
                                        _ => break,
                                    }
                                }
                                raw.push(n as u8);
                            }
                            b'\r' | b'\n' => {}
                            other => raw.push(other),
                        }
                    }
                    b'(' => {
                        depth += 1;
                        raw.push(c);
                    }
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                        raw.push(c);
                    }
                    _ => raw.push(c),
                }
            }
        }
        b'<' if v.get(1) != Some(&b'<') => {
            let hex: Vec<u8> = v[1..]
                .iter()
                .take_while(|c| **c != b'>')
                .filter(|c| c.is_ascii_hexdigit())
                .take(8192)
                .copied()
                .collect();
            raw = hex.chunks(2).filter_map(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()).collect();
        }
        _ => return None,
    }
    let text = if raw.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = raw[2..].as_chunks::<2>().0.iter().map(|u| u16::from_be_bytes(*u)).collect();
        String::from_utf16_lossy(&units)
    } else if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(&raw[3..]).into_owned()
    } else {
        crate::office_kit::cp1252(&raw)
    };
    Some(collapse(&text.replace(|c: char| c.is_control(), " ")))
}

/// `D:20240102030405+01'00'` as a date a person reads.
fn date(s: &str) -> String {
    let d = s.trim_start_matches("D:");
    let digits = d.chars().take_while(char::is_ascii_digit).count();
    let part = |from: usize, to: usize| d.get(from..to).filter(|_| digits >= to);
    let Some(year) = part(0, 4) else { return s.to_string() };
    let mut out = year.to_string();
    for (from, sep) in [(4, '-'), (6, '-'), (8, ' '), (10, ':'), (12, ':')] {
        match part(from, from + 2) {
            Some(p) => out.push_str(&format!("{sep}{p}")),
            None => return out,
        }
    }
    match d[digits..].trim_end_matches('\'').replace('\'', ":").as_str() {
        "Z" | "" => out + " UTC",
        zone => format!("{out} {zone}"),
    }
}

/// A page's size from its box: millimetres, and the paper's name when
/// it is a common one.
fn page_size(v: &[u8]) -> Option<String> {
    let inner = v.strip_prefix(b"[")?;
    let inner = &inner[..inner.iter().position(|c| *c == b']')?];
    let n: Vec<f64> = String::from_utf8_lossy(inner).split_ascii_whitespace().filter_map(|n| n.parse().ok()).collect();
    let [x0, y0, x1, y1] = n.as_slice() else { return None };
    let (w, h) = ((x1 - x0).abs() * 25.4 / 72.0, (y1 - y0).abs() * 25.4 / 72.0);
    if !(w > 0.0 && h > 0.0 && w < 1e6 && h < 1e6) {
        return None;
    }
    let (short, long) = (w.min(h), w.max(h));
    let name = [
        ("A3", 297.0, 420.0),
        ("A4", 210.0, 297.0),
        ("A5", 148.0, 210.0),
        ("Letter", 215.9, 279.4),
        ("Legal", 215.9, 355.6),
    ]
    .iter()
    .find(|(_, a, b)| (short - a).abs() < 1.5 && (long - b).abs() < 1.5)
    .map(|(name, ..)| format!(" ({name}{})", if w > h { ", landscape" } else { "" }));
    Some(format!("{w:.0} × {h:.0} mm{}", name.unwrap_or_default()))
}

/// The document's own facts, each under a plain name: its Info strings
/// and outline (unless encrypted: they are locked with the rest), its
/// first page's size, what kind of file it is.
fn facts(b: &[u8], objs: &HashMap<u32, Cow<'_, [u8]>>, encrypted: bool) -> Vec<(&'static str, String)> {
    let get = |n: u32| objs.get(&n).map(|o| o.as_ref());
    // A value, or the object it refers to.
    let resolve = |v: Option<&'_ [u8]>| -> Option<Vec<u8>> {
        match reference(v) {
            Some(n) => get(n).map(|o| o.trim_ascii_start().to_vec()),
            None => v.map(<[u8]>::to_vec),
        }
    };
    let last = |key: &[u8]| b.windows(key.len()).rposition(|w| w == key).map(|p| &b[p..]);
    let mut out: Vec<(&'static str, String)> = Vec::new();
    if !encrypted && let Some(info) = last(b"/Info").and_then(|t| resolve(value(&t[..t.len().min(64)], "Info"))) {
        for (key, name) in [
            ("Title", "title"),
            ("Author", "author"),
            ("Subject", "subject"),
            ("Keywords", "keywords"),
            ("Creator", "made with"),
            ("Producer", "written by"),
            ("CreationDate", "made"),
            ("ModDate", "changed"),
        ] {
            let text = resolve(value(&info, key)).and_then(|v| string(&v)).filter(|t| !t.is_empty());
            if let Some(text) = text {
                out.push((name, if key.ends_with("Date") { date(&text) } else { text.chars().take(300).collect() }));
            }
        }
    }
    let catalog = last(b"/Root").and_then(|t| reference(value(&t[..t.len().min(64)], "Root"))).and_then(get);
    if let Some(catalog) = catalog {
        // The first page's box, its own or the one its parents hand down.
        let mut node = resolve(value(catalog, "Pages"));
        for _ in 0..32 {
            let Some(n) = node else { break };
            if let Some(size) = value(&n, "MediaBox").and_then(|v| resolve(Some(v))).and_then(|v| page_size(&v)) {
                out.push(("page size", size));
                break;
            }
            node =
                value(&n, "Kids").and_then(|kids| reference(kids.strip_prefix(b"["))).and_then(get).map(<[u8]>::to_vec);
        }
        if !encrypted && let Some(outline) = resolve(value(catalog, "Outlines")) {
            // The outline: each entry's title, its children, the next one.
            let (mut top, mut total) = (Vec::new(), 0usize);
            let mut seen: HashSet<u32> = HashSet::new();
            let mut stack: Vec<(u32, bool)> =
                reference(value(&outline, "First")).map(|n| (n, true)).into_iter().collect();
            while let Some((n, is_top)) = stack.pop() {
                let Some(item) = get(n).filter(|_| seen.insert(n) && seen.len() <= 5000) else { continue };
                total += 1;
                if is_top
                    && top.len() < 12
                    && let Some(title) = resolve(value(item, "Title")).and_then(|v| string(&v))
                {
                    top.push(title);
                }
                // The next entry is reached after this one's children.
                stack.extend(reference(value(item, "Next")).map(|n| (n, is_top)));
                stack.extend(reference(value(item, "First")).map(|n| (n, false)));
            }
            if total > 0 {
                let titles: String = top.join(" · ").chars().take(400).collect();
                out.push((
                    "outline",
                    format!(
                        "{}: {titles}{}",
                        util::counted(total, "entry", "entries"),
                        if total > top.len() { " …" } else { "" }
                    ),
                ));
            }
        }
        let marked = resolve(value(catalog, "MarkInfo"))
            .is_some_and(|m| value(&m, "Marked").is_some_and(|v| v.starts_with(b"true")));
        if marked {
            out.push(("tagged", "yes (it says its structure, for reading aloud and reflow)".into()));
        }
        if value(catalog, "AcroForm").is_some() {
            out.push(("form", "yes, it has fields to fill in".into()));
        }
    }
    if find(&b[..b.len().min(1024)], b"/Linearized").is_some() {
        out.push(("linearized", "yes (made to show its first page before the whole file arrives)".into()));
    }
    out
}

/// The page count: the page tree's own `/Count` (an outline has a
/// `/Count` too, and is no page tree), else the page objects themselves.
fn page_count(b: &[u8], objs: &HashMap<u32, Cow<'_, [u8]>>) -> usize {
    let best = objs
        .values()
        .filter(|o| value(o, "Type").is_some_and(|t| t.starts_with(b"/Pages")))
        .filter_map(|o| number(value(o, "Count")))
        .max()
        .unwrap_or(0);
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
                                // `\ddd`: a character by its octal code.
                                let octal =
                                    data[j + 1..].iter().take(3).take_while(|d| (b'0'..=b'7').contains(d)).count();
                                if octal > 0 {
                                    let code = data[j + 1..j + 1 + octal]
                                        .iter()
                                        .fold(0u32, |n, d| n * 8 + u32::from(d - b'0'));
                                    out.extend(char::from_u32(code).filter(|c| !c.is_control()));
                                    j += 1 + octal;
                                    continue;
                                }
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

    /// A document says its own facts: Info strings (literal with
    /// escapes, UTF-16 hex), dates, the first page's size handed down
    /// from its parent, its outline with nested entries, what kind of
    /// file it is; objects packed in an object stream are found too.
    #[test]
    fn a_pdf_says_its_title_page_size_outline_and_kind() {
        let packed = b"7 0 8 30 << /Title (Second \\(two\\)) >> << /Marked true >>";
        let pdf = [
            &b"%PDF-1.5\n1 0 obj\n<< /Linearized 1 >>\nendobj\n"[..],
            b"2 0 obj\n<< /Type /Catalog /Pages 3 0 R /Outlines 5 0 R /MarkInfo 8 0 R /AcroForm << >> >>\nendobj\n",
            b"3 0 obj\n<< /Type /Pages /Count 1 /Kids [4 0 R] /MediaBox [0 0 595.28 841.89] >>\nendobj\n",
            b"4 0 obj\n<< /Type /Page /Parent 3 0 R >>\nendobj\n",
            b"5 0 obj\n<< /Type /Outlines /Count 3 /First 6 0 R >>\nendobj\n",
            b"6 0 obj\n<< /Title <FEFF004600690072007300740020203A> /Next 7 0 R /First 9 0 R >>\nendobj\n",
            b"9 0 obj\n<< /Title (Inner) /Next 6 0 R >>\nendobj\n",
            b"10 0 obj\n<< /Type /ObjStm /N 2 /First 9 >>\nstream\n",
            packed,
            b"\nendstream\nendobj\n",
            b"11 0 obj\n<< /Title (Caf\\351 \\(plan\\)) /Author 12 0 R /CreationDate (D:20240102030405+01'00') /FirstChar 3 >>\nendobj\n",
            b"12 0 obj\n(Ada)\nendobj\n",
            b"trailer\n<< /Root 2 0 R /Info 11 0 R >>\n",
        ]
        .concat();
        let p = crate::scratch::file("facts.pdf", &pdf);
        let doc = read(&p, Some("pdf")).unwrap();
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!(meta("pages"), Some("1"), "an outline's count is no page count");
        assert_eq!(meta("title"), Some("Café (plan)"));
        assert_eq!(meta("author"), Some("Ada"));
        assert_eq!(meta("made"), Some("2024-01-02 03:04:05 +01:00"));
        assert_eq!(meta("page size"), Some("210 × 297 mm (A4)"));
        assert_eq!(meta("outline"), Some("3 entries: First \u{203a} · Second (two) …"));
        assert!(meta("tagged").is_some() && meta("form").is_some() && meta("linearized").is_some(), "{:?}", doc.meta);
        // Cut anywhere, or looping on itself: read, never a panic or a hang.
        for cut in 0..pdf.len() {
            let _ = facts(&pdf[..cut], &objects(&pdf[..cut]), false);
        }
        assert_eq!(date("D:2024"), "2024");
        assert_eq!(date("D:20240102030405Z"), "2024-01-02 03:04:05 UTC");
        assert_eq!(date("yesterday"), "yesterday");
        assert_eq!(page_size(b"[0 0 792 612]").as_deref(), Some("279 × 216 mm (Letter, landscape)"));
        assert_eq!(stream_text(b"(caf\\351 \\050x\\051)"), "caf\u{e9} (x)");
    }

    /// An encrypted file's strings are locked: none is shown as text.
    #[test]
    fn an_encrypted_pdf_keeps_its_locked_strings_unshown() {
        let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Pages /Count 2 >>\nendobj\n2 0 obj\n<< /Title (\\223\\001x) >>\nendobj\ntrailer << /Info 2 0 R /Encrypt 3 0 R >>\n";
        let p = crate::scratch::file("locked2.pdf", pdf);
        let doc = read(&p, Some("pdf")).unwrap();
        assert!(doc.meta.iter().all(|m| m.k != "title"), "{:?}", doc.meta);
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
