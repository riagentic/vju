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
    Ok(core(named, &id, path.to_string_lossy().into_owned(), file_name(path), doc_size(path), &bytes).0)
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
    let body = match id {
        "markdown" => Body::Markdown { source: text.clone() },
        "html" => Body::Html { html: text.clone() },
        _ => Body::Text { text: text.clone(), lang: Some(lang_of(id).into()), mono: true, lines },
    };
    (doc.body(body), text)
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
    use std::io::Write;

    fn temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("view-text-{}-{name}", std::process::id()));
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
        let _ = std::fs::create_dir_all(&d);
        let p = d.join(name);
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all(bytes).unwrap();
        p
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
