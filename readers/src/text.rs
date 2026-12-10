//! Text: source code, prose, config, markdown, HTML and everything else
//! a person reads as characters.

use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::path::Path;

/// The language tag for a text format: what a viewer uses for syntax
/// highlighting's plain mode and the metadata line.
fn lang_of(format: &str) -> &'static str {
    match format {
        "rust" => "rust",
        "python" => "python",
        "javascript" | "jsx" => "javascript",
        "typescript" | "tsx" => "typescript",
        "c" | "cpp" | "csharp" | "objc" | "fsharp" => "c",
        "java" | "kotlin" | "scala" | "dart" | "solidity" => "java",
        "go" => "go",
        "shell" | "powershell" | "batch" => "shell",
        "sql" => "sql",
        "html" | "xml" | "svg" => "html",
        "css" | "scss" | "less" => "css",
        "json" | "jsonl" | "geojson" | "ipynb" => "json",
        "yaml" => "yaml",
        "toml" => "toml",
        "ini" | "env" => "ini",
        "make" | "cmake" => "make",
        "tex" => "tex",
        _ => "text",
    }
}

/// Read a text-family file. `format` is what the detector decided.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let id = crate::format_of(path, format);
    let named = path.extension().and_then(|e| registry::by_ext(&e.to_string_lossy()));
    let (doc, _) = core(named, &id, path.to_string_lossy().into_owned(), file_name(path), doc_size(path), &bytes);
    #[cfg(not(test))]
    let mut doc = doc;
    #[cfg(test)]
    let doc = doc;
    // A PostScript or EPS page: Ghostscript (when installed) draws it; its
    // source stays one key away (s). Tests never depend on the tool.
    #[cfg(not(test))]
    if id == "ps"
        && let Some(page) = postscript_page(path, &bytes)
    {
        let label = registry::by_id(&id).map(|f| f.label()).unwrap_or("PostScript");
        doc = doc
            .summary(format!("{label} · first page rendered"))
            .note("the first page, drawn by Ghostscript; s shows its source")
            .body(page);
    }
    Ok(doc)
}

/// The first page of a PostScript/EPS document as a PNG, through
/// Ghostscript, cached by the file's path, size and time.
#[cfg(not(test))]
fn postscript_page(path: &Path, head: &[u8]) -> Option<Body> {
    use std::hash::{Hash, Hasher};
    // A PostScript program may be any text; EPS/AI is what people preview.
    if !head.starts_with(b"%!PS") && !head.windows(9).take(64).any(|w| w == b"%!PS-Adobe") {
        return None;
    }
    let md = std::fs::metadata(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (std::path::absolute(path).ok()?, md.len(), md.modified().ok()).hash(&mut h);
    let dir = std::env::temp_dir().join("view-ps");
    let out = dir.join(format!("{:016x}.png", h.finish()));
    if !out.is_file() {
        std::fs::create_dir_all(&dir).ok()?;
        let part = out.with_extension(format!("{}.part.png", std::process::id()));
        let status = std::process::Command::new("gs")
            .args(["-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-dEPSCrop", "-sDEVICE=png16m", "-r96"])
            .args(["-dFirstPage=1", "-dLastPage=1"])
            .arg(format!("-sOutputFile={}", part.display()))
            .arg(path)
            .output()
            .ok()?;
        if !status.status.success() || !part.is_file() {
            _ = std::fs::remove_file(&part);
            return None;
        }
        std::fs::rename(&part, &out).ok()?;
    }
    let (width, height) = png_size(&out).unwrap_or((0, 0));
    Some(Body::Image { src: util::file_url(&out.to_string_lossy()), width, height, frames: 1 })
}

/// A PNG's pixel size from its IHDR (the files Ghostscript writes).
#[cfg(not(test))]
fn png_size(path: &Path) -> Option<(u32, u32)> {
    let head = crate::detect::read_head(path, 24).ok()?;
    if head.len() < 24 || !head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let width = u32::from_be_bytes([head[16], head[17], head[18], head[19]]);
    let height = u32::from_be_bytes([head[20], head[21], head[22], head[23]]);
    Some((width, height))
}

/// The text reader's own work, for bytes in hand: a path and a name that
/// may be `""` (a page's file has no path), and the name's format when it
/// had an extension. Returns the document and its plain text.
pub fn core(
    named: Option<&registry::Format>,
    id: &str,
    path: String,
    name: String,
    size: u64,
    bytes: &[u8],
) -> (Doc, String) {
    let fmt = registry::by_id(id).unwrap_or_else(|| registry::by_id("txt").unwrap());
    let bytes = bytes.to_vec();
    let (decoded, encoding) = util::decode(&bytes);
    let text = util::lf(&decoded);
    let (text, cut) = util::cap_text(&text);
    let lines = text.lines().count();
    let mut doc = fmt
        .for_file(path, name, size)
        .summary(format!("{} · {lines} lines · {encoding}", fmt.label()))
        .meta("size", util::size(size))
        .meta("encoding", encoding)
        .meta("lines", lines.to_string());
    if cut {
        doc = doc.note("the file is larger than 2 MB: only the first part is shown");
    }
    if bytes.is_empty() {
        doc = doc.note("the file is empty");
    }
    // A file whose name says one text format and whose content is another
    // (a `.py` holding JSON) is still read; the view says so.
    if let Some(named) = named.filter(|n| n.id != id && n.family == registry::Family::Text) {
        doc = doc.note(format!(".{} names {}, the content reads as {}", named.exts[0], named.label(), fmt.label()));
    }
    let (text, summary) = match id {
        "rtf" => {
            let plain = rtf_plain(&text);
            let words = plain.split_whitespace().count();
            (plain, format!("{} · {words} words", fmt.label()))
        }
        _ => (text, format!("{} · {lines} lines · {encoding}", fmt.label())),
    };
    doc = doc.summary(summary);
    if id == "ps" {
        doc = postscript_meta(doc, &text);
    }
    if id == "m3u" {
        let entries = text.lines().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')).count();
        doc = doc.meta("entries", entries.to_string());
    }
    let body = match id {
        "markdown" => Body::Markdown { source: text.clone() },
        "html" => Body::Html { html: text.clone() },
        "rtf" => {
            let lines = text.lines().count();
            Body::Text { text: text.clone(), lang: None, mono: false, lines }
        }
        _ => Body::Text { text: text.clone(), lang: Some(lang_of(id).into()), mono: true, lines },
    };
    (doc.body(body), text)
}

/// The header lines of a PostScript document (EPS and AI included): what
/// the file itself says it is.
fn postscript_meta(mut doc: Doc, text: &str) -> Doc {
    let wanted =
        ["Title", "Creator", "CreationDate", "BoundingBox", "Pages", "LanguageLevel", "DocumentNeededResources"];
    for line in text.lines().take(400) {
        let Some(rest) = line.strip_prefix("%%") else { continue };
        let Some((key, value)) = rest.split_once(':') else { continue };
        if wanted.contains(&key.trim()) && !value.trim().is_empty() {
            doc = doc.meta(key.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    doc
}

/// One Windows-1252 byte as its character.
fn cp1252_byte(b: u8) -> char {
    match b {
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
        _ => b as char,
    }
}

/// RTF's text without its formatting: groups that are no text (fonts,
/// colours, the generator) dropped, `\par` and `\line` as line breaks,
/// `\uN` and `\'hh` decoded.
fn rtf_plain(s: &str) -> String {
    let mut out = String::new();
    let mut charset = Vec::new();
    let mut skip = false;
    let mut depth = 0usize;
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                depth += 1;
                // A destination (`{\*\generator`, `{\fonttbl`) is no text.
                let rest = &s[i + 1..];
                let name = rest.trim_start_matches('\\').split(['\\', '{', '}', ' ', ';']).next().unwrap_or("");
                if rest.starts_with("\\*")
                    || matches!(
                        name,
                        "fonttbl"
                            | "colortbl"
                            | "stylesheet"
                            | "info"
                            | "pict"
                            | "header"
                            | "footer"
                            | "footnote"
                            | "object"
                            | "theme"
                            | "listtable"
                            | "listoverridetable"
                            | "rsidtbl"
                            | "generator"
                    )
                {
                    charset.push(skip);
                    skip = true;
                } else {
                    charset.push(skip);
                }
                i += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                skip = charset.pop().unwrap_or(false);
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&c) = bytes.get(i) else { break };
                match c {
                    b'\'' => {
                        // \'hh: one byte in the document's code page.
                        if let Some(hex) = bytes.get(i + 1..i + 3)
                            && let Ok(v) = u8::from_str_radix(&String::from_utf8_lossy(hex), 16)
                            && !skip
                        {
                            out.push(cp1252_byte(v));
                        }
                        i += 3;
                    }
                    b'*' => i += 1,
                    b'\\' | b'{' | b'}' => {
                        if !skip {
                            out.push(c as char);
                        }
                        i += 1;
                    }
                    b'~' => {
                        if !skip {
                            out.push(' ');
                        }
                        i += 1;
                    }
                    c if c.is_ascii_alphabetic() => {
                        let start = i;
                        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                            i += 1;
                        }
                        let word = &s[start..i];
                        let mut param = String::new();
                        if bytes.get(i) == Some(&b'-') {
                            param.push('-');
                            i += 1;
                        }
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            param.push(bytes[i] as char);
                            i += 1;
                        }
                        if word == "u" {
                            let n: i64 = param.parse().unwrap_or(0);
                            let n = if n < 0 { n + 65536 } else { n };
                            if let Some(c) = char::from_u32(n as u32)
                                && !skip
                            {
                                out.push(c);
                            }
                            // The fallback after \uN is not text: `\'hh`, `?`,
                            // or one character.
                            if bytes.get(i) == Some(&b'\\') && bytes.get(i + 1) == Some(&b'\'') {
                                i += 4;
                            } else if matches!(bytes.get(i), Some(b'?') | Some(b' ')) {
                                i += 1;
                            }
                        } else if !skip {
                            match word {
                                "par" | "line" => out.push('\n'),
                                "tab" => out.push('\t'),
                                "emdash" => out.push('—'),
                                "endash" => out.push('–'),
                                "lquote" => out.push('‘'),
                                "rquote" => out.push('’'),
                                "ldblquote" => out.push('“'),
                                "rdblquote" => out.push('”'),
                                "bullet" => out.push('•'),
                                _ => {}
                            }
                        }
                        // A single space after a control word is its
                        // delimiter; after \uN's fallback it is text.
                        if word != "u" && bytes.get(i) == Some(&b' ') {
                            i += 1;
                        }
                    }
                    _ => {
                        i += 1;
                    }
                }
            }
            b'\r' | b'\n' => i += 1,
            b => {
                if !skip {
                    out.push(b as char);
                }
                i += 1;
            }
        }
    }
    let text = out.replace("\n\n\n", "\n\n");
    text.trim().to_string()
}

fn doc_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, bytes: &[u8]) -> crate::scratch::File {
        crate::scratch::file(name, bytes)
    }

    #[test]
    fn markdown_keeps_its_source() {
        let p = temp("n.md", b"# Title\n\nBody.\n");
        let doc = read(&p, Some("markdown")).unwrap();
        assert!(matches!(doc.body, Body::Markdown { ref source } if source.contains("# Title")));
        assert_eq!(doc.format, "markdown");
        assert!(doc.summary.contains("3 lines"), "{}", doc.summary);
    }

    #[test]
    fn html_is_handed_over_whole() {
        let p = temp("p.html", b"<!doctype html><h1>Hi</h1>");
        let doc = read(&p, Some("html")).unwrap();
        assert!(matches!(doc.body, Body::Html { ref html } if html.contains("<h1>")));
    }

    #[test]
    fn a_lying_name_is_noted_not_refused() {
        let p = temp("code.py", b"{\"not\": \"python\"}");
        let doc = read(&p, Some("json")).unwrap();
        assert!(doc.notes.iter().any(|n| n.contains("names")), "{:?}", doc.notes);
    }

    #[test]
    fn crlf_files_read_as_lf() {
        let p = temp("c.txt", b"a\r\nb\r\n");
        let doc = read(&p, Some("txt")).unwrap();
        assert!(matches!(doc.body, Body::Text { ref text, .. } if text == "a\nb\n"));
    }
}
