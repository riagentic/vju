//! What a file really is: its magic bytes first, its extension second,
//! its content last. A file whose name lies is still read as what it is,
//! and the view is told which name lied.

use crate::registry::{self, Family, Format};
use std::path::Path;

/// How sure detection is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sure {
    /// Magic bytes named it.
    Certain,
    /// Content and name agree, or content decides a text format.
    Likely,
    /// Only the extension names it.
    Guess,
}

impl Sure {
    pub fn as_str(self) -> &'static str {
        match self {
            Sure::Certain => "certain",
            Sure::Likely => "likely",
            Sure::Guess => "guess",
        }
    }
}

/// What a detector found.
#[derive(Clone, Debug)]
pub struct Guess {
    pub format: &'static Format,
    pub mime: &'static str,
    pub sure: Sure,
    /// One line for the person: `PNG signature`, `looks like JSON`.
    pub why: String,
    /// The name's extension, if the file has one, and whether it agrees.
    pub ext: Option<String>,
}

impl Guess {
    /// The file's name is not what the content is: said, never fatal.
    pub fn mismatch(&self) -> Option<String> {
        let ext = self.ext.as_deref()?;
        let named = registry::by_ext(ext)?;
        if named.id == self.format.id {
            return None;
        }
        // A family that reads several extensions (`tif` for `tiff`) is no lie.
        if named.family == self.format.family && self.sure != Sure::Certain {
            return None;
        }
        Some(format!(".{ext} names a {}, the content is a {}", named.label(), self.format.label()))
    }
}

fn magic(m: &[u8]) -> Option<(&'static str, &'static str, &'static str)> {
    // (format id, mime, why)
    const SIGS: &[(&'static [u8], &'static str, &'static str, &'static str)] = &[
        (b"\x89PNG\r\n\x1a\n", "png", "image/png", "PNG signature"),
        (b"\xff\xd8\xff", "jpeg", "image/jpeg", "JPEG start-of-image"),
        (b"GIF87a", "gif", "image/gif", "GIF87a header"),
        (b"GIF89a", "gif", "image/gif", "GIF89a header"),
        (b"BM", "bmp", "image/bmp", "bitmap header"),
        (b"II*\x00", "tiff", "image/tiff", "TIFF little-endian header"),
        (b"MM\x00*", "tiff", "image/tiff", "TIFF big-endian header"),
        (b"\x00\x00\x01\x00", "ico", "image/x-icon", "icon header"),
        (b"\x00\x00\x02\x00", "ico", "image/x-icon", "cursor header"),
        (b"8BPS", "psd", "image/vnd.adobe.photoshop", "Photoshop header"),
        (b"gimp xcf ", "xcf", "image/x-xcf", "GIMP header"),
        (b"DDS ", "dds", "image/vnd-ms.dds", "DDS header"),
        (b"qoif", "qoi", "image/qoi", "QOI header"),
        (b"\x76\x2f\x31\x01", "exr", "image/x-exr", "OpenEXR header"),
        (b"#?RADIANCE", "hdr", "image/vnd.radiance", "Radiance header"),
        (b"%PDF-", "pdf", "application/pdf", "PDF header"),
        (b"PK\x03\x04", "zip", "application/zip", "ZIP header"),
        (b"PK\x05\x06", "zip", "application/zip", "empty ZIP header"),
        (b"PK\x07\x08", "zip", "application/zip", "ZIP stream header"),
        (b"\x1f\x8b", "gzip", "application/gzip", "gzip header"),
        (b"BZh", "bzip2", "application/x-bzip2", "bzip2 header"),
        (b"\xfd7zXZ\x00", "xz", "application/x-xz", "XZ header"),
        (b"\x28\xb5\x2f\xfd", "zstd", "application/zstd", "Zstandard header"),
        (b"7z\xbc\xaf\x27\x1c", "sevenz", "application/x-7z-compressed", "7-Zip header"),
        (b"Rar!\x1a\x07", "rar", "application/vnd.rar", "RAR header"),
        (b"MSCF", "cab", "application/vnd.ms-cab-compressed", "Cabinet header"),
        (b"\x04\x22\x4d\x18", "lz4", "application/x-lz4", "LZ4 header"),
        (b"!<arch>\n", "ar", "application/x-archive", "ar header"),
        (b"\xed\xab\xee\xdb", "rpm", "application/x-rpm", "RPM header"),
        (b"\x00asm", "wasm", "application/wasm", "WebAssembly header"),
        (
            b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1",
            "doc",
            "application/msword",
            "OLE2 container (Word, Excel or PowerPoint)",
        ),
        (b"\x7fELF", "elf", "application/x-elf", "ELF header"),
        (b"MZ", "exe", "application/vnd.microsoft.portable-executable", "DOS/PE header"),
        (b"\xca\xfe\xba\xbe", "class", "application/java-vm", "Java class header"),
        (b"dex\n", "dex", "application/x-dex", "Dalvik header"),
        (b"SQLite format 3\x00", "sqlite", "application/vnd.sqlite3", "SQLite header"),
        (b"d8:announce", "torrent", "application/x-bittorrent", "BitTorrent header"),
        (b"\x00\x01\x00\x00\x00", "ttf", "font/ttf", "TrueType header"),
        (b"OTTO", "otf", "font/otf", "OpenType header"),
        (b"ttcf", "ttc", "font/collection", "TrueType collection header"),
        (b"wOFF", "woff", "font/woff", "WOFF header"),
        (b"wOF2", "woff2", "font/woff2", "WOFF2 header"),
        (b"\x80\x01", "pfb", "application/x-font-type1", "PostScript font header"),
        (b"\x25\x21PS", "pfb", "application/x-font-type1", "PostScript header"),
        (b"\x1aE\xdf\xa3", "matroska", "video/x-matroska", "Matroska header"),
        (b"fLaC", "flac", "audio/flac", "FLAC header"),
        (b"ID3", "mp3", "audio/mpeg", "ID3 header"),
        (b"OggS", "ogg", "audio/ogg", "Ogg header"),
        (b"RIFF", "wav", "audio/wav", "RIFF container"),
        (b"\x30\x26\xb2\x75", "wmv", "video/x-ms-wmv", "ASF header"),
        (b"FLV\x01", "flv", "video/x-flv", "FLV header"),
        (b"FORM", "aiff", "audio/aiff", "AIFF header"),
        (b"MThd", "midi", "audio/midi", "MIDI header"),
        (b"#!AMR", "amr", "audio/amr", "AMR header"),
        (b"\x00\x00\x01\xba", "mpeg", "video/mpeg", "MPEG program stream"),
        (b"\x00\x00\x01\xb3", "mpeg", "video/mpeg", "MPEG video stream"),
        (b"#!", "shell", "text/x-sh", "shebang line"),
        (b"\xef\xbb\xbf", "txt", "text/plain", "UTF-8 byte order mark"),
        (b"\xff\xfe", "txt", "text/plain", "UTF-16 little-endian byte order mark"),
        (b"\xfe\xff", "txt", "text/plain", "UTF-16 big-endian byte order mark"),
    ];
    // The longest signatures first: "PK\x03\x04" before "MZ" (a zip may
    // start with anything; a false early match is worse than a late one).
    let mut best: Option<(&'static str, &'static str, &'static str)> = None;
    for (sig, id, mime, why) in SIGS {
        if m.len() >= sig.len() && &m[..sig.len()] == *sig {
            if best.is_none_or(|(_, _, w)| why.len() > w.len()) {
                best = Some((id, mime, why));
            }
        }
    }
    // `#!` names an interpreter only when it really is one; a `#` comment
    // in a text file is not a script.
    if best.map(|(id, ..)| id) == Some("shell") {
        let line = m.split(|b| *b == b'\n').next().unwrap_or_default();
        let line = String::from_utf8_lossy(line);
        let id = if line.contains("python") {
            "python"
        } else if line.contains("node") {
            "javascript"
        } else if line.contains("perl") {
            "perl"
        } else if line.contains("ruby") {
            "ruby"
        } else if line.contains("lua") {
            "lua"
        } else if line.contains(" pwsh") || line.contains("powershell") {
            "powershell"
        } else if line.contains("bash") || line.contains("zsh") || line.contains("sh") {
            "shell"
        } else {
            return None;
        };
        best = Some((id, "text/x-sh", "interpreter line"));
    }
    // RIFF holds WAV and AVI (and WebP).
    if best.map(|(id, ..)| id) == Some("wav") && m.len() >= 12 {
        best = match &m[8..12] {
            b"AVI " => Some(("avi", "video/x-msvideo", "RIFF AVI header")),
            b"WEBP" => Some(("webp", "image/webp", "RIFF WebP header")),
            _ => best,
        };
    }
    // The EBML header names WebM in its DocType: the same container as
    // Matroska, and its own format.
    if best.map(|(id, ..)| id) == Some("matroska") && m.windows(4).any(|w| w == b"webm") {
        best = Some(("webm", "video/webm", "WebM header"));
    }
    // A ZIP's kind is in its first member.
    if best.map(|(id, ..)| id) == Some("zip") {
        best = zip_kind(m).or(best);
    }
    // An OLE2 file's kind is in its directory names, further in.
    if best.map(|(id, ..)| id) == Some("doc") {
        best = ole_kind(m).or(best);
    }
    best
}

/// A ZIP's real kind, from the first member's name: `.docx`, `.epub`,
/// and so on.
fn zip_kind(head: &[u8]) -> Option<(&'static str, &'static str, &'static str)> {
    let at = head.windows(9).position(|w| w == b"mimetype:" || w == b"mimetype=");
    let text = String::from_utf8_lossy(head);
    let kinds: &[(&str, &str, &str, &str)] = &[
        ("mimetypeapplication/epub+zip", "epub", "application/epub+zip", "EPUB container"),
        (
            "mimetypeapplication/vnd.oasis.opendocument.text",
            "odt",
            "application/vnd.oasis.opendocument.text",
            "OpenDocument text",
        ),
        (
            "mimetypeapplication/vnd.oasis.opendocument.spreadsheet",
            "ods",
            "application/vnd.oasis.opendocument.spreadsheet",
            "OpenDocument sheet",
        ),
        (
            "mimetypeapplication/vnd.oasis.opendocument.presentation",
            "odp",
            "application/vnd.oasis.opendocument.presentation",
            "OpenDocument deck",
        ),
        (
            "word/",
            "docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "Office container",
        ),
        ("xl/", "xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "Excel container"),
        (
            "ppt/",
            "pptx",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "PowerPoint container",
        ),
        ("AndroidManifest.xml", "apk", "application/vnd.android.package-archive", "Android package"),
        ("META-INF/MANIFEST.MF", "jar", "application/java-archive", "Java archive"),
        ("Contents/", "pages", "application/zip", "Apple package"),
        ("OEBPS/", "epub", "application/epub+zip", "EPUB container"),
        ("_rels/.rels", "docx", "application/zip", "Office package"),
    ];
    for (needle, id, mime, why) in kinds {
        if text.contains(needle) {
            let format = registry::by_id(id)?;
            return Some((format.id, mime, if *id == "epub" { "EPUB container" } else { why }));
        }
    }
    let _ = at;
    None
}

/// An OLE2 (Compound File) kind, from the names of its entries (a
/// `WordDocument` stream, an `Workbook` one).
fn ole_kind(head: &[u8]) -> Option<(&'static str, &'static str, &'static str)> {
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    for (needle, id, mime, why) in [
        ("worddocument", "doc", "application/msword", "Word 97 container"),
        ("workbook", "xls", "application/vnd.ms-excel", "Excel 97 container"),
        ("powerpoint", "ppt", "application/vnd.ms-powerpoint", "PowerPoint 97 container"),
        ("encryptedpackage", "doc", "application/msword", "encrypted Office container"),
    ] {
        if text.contains(needle) {
            return Some((id, mime, why));
        }
    }
    None
}

/// Whether `bytes` read as text: no NULs, few control bytes, valid UTF-8
/// (or a legacy 8-bit encoding a text file plausibly uses).
pub fn is_text(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    if bytes.iter().take(4096).any(|b| *b == 0) {
        return false;
    }
    let mut ctrl = 0usize;
    for b in bytes.iter().take(8192) {
        if *b < 0x09 || (*b > 0x0d && *b < 0x20 && *b != 0x1b) {
            ctrl += 1;
        }
    }
    if ctrl * 100 / bytes.len().min(8192).max(1) > 2 {
        return false;
    }
    std::str::from_utf8(&bytes[..bytes.len().min(1 << 20)]).is_ok()
}

/// The text formats detection can recognize by content when the name
/// says nothing (or lies).
fn textual(head: &[u8]) -> Option<(&'static str, &'static str, &'static str)> {
    let t = String::from_utf8_lossy(&head[..head.len().min(64 * 1024)]);
    let s = t.trim_start();
    let lower = s.get(..512).unwrap_or(s).to_ascii_lowercase();
    // Ordered: the more specific first.
    let pairs: &[(&str, &str, &str)] = &[
        ("%pdf", "pdf", "application/pdf"),
        ("<!doctype html", "html", "text/html"),
        ("<html", "html", "text/html"),
        ("<?xml", "xml", "application/xml"),
        ("<svg", "svg", "image/svg+xml"),
        ("<?php", "php", "text/x-php"),
        ("#!", "shell", "text/x-sh"),
        ("{\\rtf", "rtf", "application/rtf"),
        ("---\n", "yaml", "application/yaml"),
        ("---\r\n", "yaml", "application/yaml"),
        ("diff --git", "diff", "text/x-diff"),
        ("--- ", "diff", "text/x-diff"),
        ("+++ ", "diff", "text/x-diff"),
        ("-----begin ", "key", "application/x-pem-file"),
        ("BEGIN:VCALENDAR", "ical", "text/calendar"),
        ("BEGIN:VCARD", "vcard", "text/vcard"),
        ("WEBVTT", "vtt", "text/vtt"),
        ("#EXTM3U", "txt", "text/plain"),
        ("#EXTINF", "txt", "text/plain"),
        ("[core]", "ini", "text/plain"),
        ("[settings]", "ini", "text/plain"),
        ("[package]", "toml", "application/toml"),
    ];
    for (prefix, id, mime) in pairs {
        if lower.starts_with(&prefix.to_ascii_lowercase()) {
            let format = registry::by_id(id)?;
            return Some((format.id, mime, "its first line says so"));
        }
    }
    // A JSON document: starts a `{` or `[` and parses.
    let first = s.as_bytes().first().copied()?;
    if (first == b'{' || first == b'[') && serde_json::from_str::<serde_json::Value>(s).is_ok() {
        return Some(("json", "application/json", "parses as JSON"));
    }
    // A CSV: two or more lines with the same comma count, each with a comma.
    let mut lines = s.lines().filter(|l| !l.trim().is_empty()).take(6);
    if let Some(h) = lines.next() {
        let commas = h.matches(',').count();
        if commas > 0 && lines.clone().take(3).all(|l| l.matches(',').count() == commas) {
            return Some(("csv", "text/csv", "comma-separated rows"));
        }
    }
    None
}

/// Detect `path`: magic bytes, then content for text, then its name.
pub fn detect(path: &Path) -> Result<Guess, String> {
    let head = read_head(path, 1 << 20)?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
    Ok(guess_named(&head, ext.as_deref(), &name))
}

/// [`detect`] over bytes already in hand (a browser tab has the file's
/// contents, not its path), with the name's extension when there is one.
pub fn detect_bytes(head: &[u8], ext: Option<&str>) -> Guess {
    let ext = ext.map(str::to_ascii_lowercase);
    let name = ext.as_deref().map(|e| format!("x.{e}")).unwrap_or_default();
    guess_named(head, ext.as_deref(), &name)
}

/// The rule, for bytes and, if any, the extension the name gave.
fn guess_named(head: &[u8], ext: Option<&str>, name: &str) -> Guess {
    let ext = ext.map(str::to_string);
    let named = ext.as_deref().and_then(registry::by_ext);
    // 1. Magic bytes decide: a PNG named .txt is a PNG.
    if let Some((id, mime, why)) = magic(head) {
        if let Some(format) = registry::by_id(id) {
            // A text file that starts with a BOM or a shebang, named as
            // something else, is still named by its bytes; but a `.md`
            // whose first line is `# Title` is no shell script.
            let texty = matches!(format.family, Family::Text);
            if texty && named.is_some_and(|n| n.family == Family::Text) {
                let n = named.unwrap();
                let sure = if n.id == format.id { Sure::Certain } else { Sure::Guess };
                return Guess { format: n, mime: n.mime, sure, why: why.into(), ext };
            }
            if format.family == Family::Data && named.is_some_and(|n| n.family == Family::Data) {
                let n = named.unwrap();
                return Guess { format: n, mime: n.mime, sure: Sure::Guess, why: why.into(), ext };
            }
            return Guess { format, mime, sure: Sure::Certain, why: why.into(), ext };
        }
    }
    // 2. The content, for a text file.
    if is_text(head) {
        if let Some((id, mime, why)) = textual(head) {
            let format = registry::by_id(id).expect("a textual detection names a known format");
            // An SVG usually opens with the XML declaration: a file named
            // `.svg` whose content is XML is that SVG, not a plain XML.
            if id == "xml" {
                if let Some(n) = named.filter(|n| n.id == "svg" && ext_names(n, name)) {
                    return Guess { format: n, mime: n.mime, sure: Sure::Likely, why: "its XML is an SVG".into(), ext };
                }
            }
            // A picture named .txt whose bytes are SVG text is an SVG; a JSON
            // named .txt is JSON. Either way the content wins.
            return Guess { format, mime, sure: Sure::Likely, why: why.into(), ext };
        }
        if let Some(n) = named {
            return Guess { format: n, mime: n.mime, sure: Sure::Guess, why: "its name".into(), ext };
        }
        return Guess {
            format: registry::by_id("txt").unwrap(),
            mime: "text/plain",
            sure: Sure::Likely,
            why: "text, no known name".into(),
            ext,
        };
    }
    // 3. Binary, and its name is all there is.
    if let Some(n) = named {
        return Guess { format: n, mime: n.mime, sure: Sure::Guess, why: "its name".into(), ext };
    }
    Guess {
        format: registry::by_id("bin").unwrap(),
        mime: "application/octet-stream",
        sure: Sure::Guess,
        why: "unknown bytes".into(),
        ext,
    }
}

/// Whether the name says `format` (its extension is one of the format's).
fn ext_names(format: &registry::Format, name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    format.exts.contains(&ext)
}

/// The first `n` bytes of `path` (fewer if it is shorter).
pub fn read_head(path: &Path, n: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut buf = vec![0u8; n];
    let mut got = 0;
    while got < n {
        match f.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(k) => got += k,
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        }
    }
    buf.truncate(got);
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("view-detect-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all(bytes).unwrap();
        p
    }

    #[test]
    fn a_png_named_txt_is_a_png() {
        let p = temp("lies.txt", b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR");
        let g = detect(&p).unwrap();
        assert_eq!(g.format.id, "png");
        assert_eq!(g.sure, Sure::Certain);
        assert_eq!(g.mismatch().unwrap(), ".txt names a Plain text, the content is a PNG image");
    }

    #[test]
    fn text_answers_by_content_before_its_name() {
        let p = temp("data.txt", br#"{"a": 1}"#);
        assert_eq!(detect(&p).unwrap().format.id, "json");
        let p = temp("page", b"<!doctype html><p>x");
        assert_eq!(detect(&p).unwrap().format.id, "html");
        let p = temp("rows.csv", b"a,b\n1,2\n3,4\n");
        assert_eq!(detect(&p).unwrap().format.id, "csv");
        let p = temp("noext", b"just some words\n");
        assert_eq!(detect(&p).unwrap().format.id, "txt");
    }

    #[test]
    fn a_zip_knows_what_it_holds() {
        let mut bytes = b"PK\x03\x04".to_vec();
        bytes.extend_from_slice(&[0u8; 26]);
        bytes.extend_from_slice(b"word/document.xml");
        let p = temp("thing.dat", &bytes);
        assert_eq!(detect(&p).unwrap().format.id, "docx");
    }

    #[test]
    fn a_markdown_file_is_not_a_shell_script() {
        let p = temp("notes.md", b"# Notes\n\nA list:\n- one\n");
        assert_eq!(detect(&p).unwrap().format.id, "markdown");
    }

    #[test]
    fn a_script_with_a_shebang_is_named_by_it() {
        let p = temp("run", b"#!/usr/bin/env python3\nprint(1)\n");
        assert_eq!(detect(&p).unwrap().format.id, "python");
    }
}
