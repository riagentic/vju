//! What a file really is: its magic bytes first, its extension second,
//! its content last. A file whose name lies is still read as what it is,
//! and the view is told which name lied.

use crate::registry::{self, Family, Format};
use std::path::Path;
pub use view_doc::source::is_text;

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
    const SIGS: &[(&[u8], &str, &str, &str)] = &[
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
        (b"070701", "cpio", "application/x-cpio", "cpio newc header"),
        (b"070702", "cpio", "application/x-cpio", "cpio newc header"),
        (b"070707", "cpio", "application/x-cpio", "cpio odc header"),
        (b"\xed\xab\xee\xdb", "rpm", "application/x-rpm", "RPM header"),
        (b"hsqs", "snap", "application/x-snap", "Squashfs header"),
        (b"sqs ", "snap", "application/x-snap", "Squashfs header"),
        (b"\x00asm", "wasm", "application/wasm", "WebAssembly header"),
        (b"AC10", "dwg", "image/vnd.dwg", "DWG version header"),
        (b"\xff\x0a", "jxl", "image/jxl", "JPEG XL codestream"),
        (b"\x00\x00\x00\x0cJXL \r\n\x87\n", "jxl", "image/jxl", "JPEG XL container"),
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
        (b"\x00\x01\x00\x00Standard DB", "mdb", "application/x-msaccess", "Access database header"),
        (b"OTTO", "otf", "font/otf", "OpenType header"),
        (b"ttcf", "ttc", "font/collection", "TrueType collection header"),
        (b"wOFF", "woff", "font/woff", "WOFF header"),
        (b"wOF2", "woff2", "font/woff2", "WOFF2 header"),
        (b"\x80\x01", "pfb", "application/x-font-type1", "PostScript font header"),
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
        (b"NES\x1a", "rom", "application/x-nes-rom", "NES header"),
        (b"\x00\x00\x01\xba", "mpeg", "video/mpeg", "MPEG program stream"),
        (b"\x00\x00\x01\xb3", "mpeg", "video/mpeg", "MPEG video stream"),
        (b"#!", "shell", "text/x-sh", "shebang line"),
        (b"\xef\xbb\xbf", "txt", "text/plain", "UTF-8 byte order mark"),
        (b"\xff\xfe", "txt", "text/plain", "UTF-16 little-endian byte order mark"),
        (b"\xfe\xff", "txt", "text/plain", "UTF-16 big-endian byte order mark"),
    ];
    // The longest signature first: "PK\x03\x04" before "MZ" (a zip may
    // start with anything; a false early match is worse than a late one).
    let mut best: Option<(&'static str, &'static str, &'static str)> = None;
    let mut best_len = 0usize;
    for (sig, id, mime, why) in SIGS {
        if m.len() >= sig.len() && &m[..sig.len()] == *sig && sig.len() > best_len {
            best = Some((id, mime, why));
            best_len = sig.len();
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
    // A TGA's header starts as an ICO's: `00 00 01 00` or `02 00`, with
    // zeros where an icon keeps its count. A count is never zero.
    if best.map(|(id, ..)| id) == Some("ico") && m.len() >= 18 && m[4] == 0 && m[5] == 0 {
        best = Some(("tga", "image/x-tga", "TGA header"));
    }
    // An AppImage is an ELF whose header carries its own magic at 8.
    if best.map(|(id, ..)| id) == Some("elf")
        && m.len() >= 11
        && &m[8..10] == b"AI"
        && matches!(m[10], 1 | 2)
    {
        best = Some(("appimage", "application/x-appimage", "AppImage header"));
    }
    // A Debian package is an ar archive whose first member is
    // `debian-binary`: the member's name says which.
    if best.map(|(id, ..)| id) == Some("ar") && m.windows(13).any(|w| w == b"debian-binary") {
        best = Some(("deb", "application/vnd.debian.binary-package", "Debian package"));
    }
    // Ogg carries Vorbis, Opus and others; `OpusHead` names one.
    if best.map(|(id, ..)| id) == Some("ogg") && m.windows(8).any(|w| w == b"OpusHead") {
        best = Some(("opus", "audio/opus", "Ogg Opus header"));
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
    if best.is_none() {
        // ISO BMFF: the brand at bytes 8..12 names MP4's family.
        if m.len() >= 12 && &m[4..8] == b"ftyp" {
            best = match &m[8..12] {
                b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => Some(("heic", "image/heic", "HEIC brand")),
                b"avif" | b"avis" => Some(("avif", "image/avif", "AVIF brand")),
                b"qt  " => Some(("mov", "video/quicktime", "QuickTime brand")),
                b"M4A " | b"M4B " => Some(("m4a", "audio/mp4", "M4A brand")),
                b"3gp4" | b"3gp5" | b"3gp6" | b"3gp7" | b"3ge6" | b"3ge7" | b"3gg6" => {
                    Some(("3gp", "video/3gpp", "3GPP brand"))
                }
                b"isom" | b"iso2" | b"mp41" | b"mp42" | b"avc1" | b"dash" | b"M4V " | b"M4VH" => {
                    Some(("mp4", "video/mp4", "ISO media container"))
                }
                _ => best,
            };
        }
        // ISO 9660: `CD001` at the primary volume descriptor (sector 16).
        if m.len() >= 0x8006 && &m[0x8001..0x8006] == b"CD001" {
            best = Some(("iso", "application/x-iso9660-image", "ISO 9660 volume"));
        }
        // A TAR: `ustar` at byte 257 (no other header bytes).
        if m.len() >= 262 && &m[257..262] == b"ustar" {
            best = Some(("tar", "application/x-tar", "TAR header"));
        }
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
            "xl/workbook.bin",
            "xlsb",
            "application/vnd.ms-excel.sheet.binary.macroEnabled.12",
            "Excel binary container",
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
/// `WordDocument` stream, a `Workbook` one). The directory stores them as
/// UTF-16, so the bytes are read both ways.
fn ole_kind(head: &[u8]) -> Option<(&'static str, &'static str, &'static str)> {
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    let wide: String = head
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .filter_map(|u| char::from_u32(u32::from(u)))
        .collect::<String>()
        .to_ascii_lowercase();
    for (needle, id, mime, why) in [
        ("worddocument", "doc", "application/msword", "Word 97 container"),
        ("workbook", "xls", "application/vnd.ms-excel", "Excel 97 container"),
        ("powerpoint", "ppt", "application/vnd.ms-powerpoint", "PowerPoint 97 container"),
        ("encryptedpackage", "doc", "application/msword", "encrypted Office container"),
    ] {
        if text.contains(needle) || wide.contains(needle) {
            return Some((id, mime, why));
        }
    }
    None
}

/// The text formats detection can recognize by content when the name
/// says nothing (or lies). The flag says a lead is weak: a line a named
/// text format may begin with too (markdown's `---` front matter is no
/// YAML).
fn textual(head: &[u8]) -> Option<(&'static str, &'static str, &'static str, bool)> {
    let t = String::from_utf8_lossy(&head[..head.len().min(64 * 1024)]);
    let s = t.trim_start();
    let lower = s.get(..512).unwrap_or(s).to_ascii_lowercase();
    // Ordered: the more specific first.
    let pairs: &[(&str, &str, &str, bool)] = &[
        ("%pdf", "pdf", "application/pdf", false),
        ("%!ps-adobefont", "pfb", "application/x-font-type1", false),
        ("%!ps", "ps", "application/postscript", false),
        ("0\nsection", "dxf", "image/vnd.dxf", false),
        ("0\r\nsection", "dxf", "image/vnd.dxf", false),
        ("<!doctype html", "html", "text/html", false),
        ("<html", "html", "text/html", false),
        ("<?xml", "xml", "application/xml", false),
        ("<svg", "svg", "image/svg+xml", false),
        ("<?php", "php", "text/x-php", false),
        ("#!", "shell", "text/x-sh", false),
        ("{\\rtf", "rtf", "application/rtf", false),
        ("---\n", "yaml", "application/yaml", true),
        ("---\r\n", "yaml", "application/yaml", true),
        ("diff --git", "diff", "text/x-diff", false),
        ("--- ", "diff", "text/x-diff", true),
        ("+++ ", "diff", "text/x-diff", true),
        ("BEGIN:VCALENDAR", "ical", "text/calendar", false),
        ("BEGIN:VCARD", "vcard", "text/vcard", false),
        ("WEBVTT", "vtt", "text/vtt", false),
        ("#EXTM3U", "m3u", "audio/x-mpegurl", true),
        ("#EXTINF", "txt", "text/plain", true),
        ("[core]", "ini", "text/plain", true),
        ("[settings]", "ini", "text/plain", true),
        ("[playlist]", "ini", "text/plain", true),
        ("[package]", "toml", "application/toml", true),
    ];
    for (prefix, id, mime, weak) in pairs {
        if lower.starts_with(&prefix.to_ascii_lowercase()) {
            let format = registry::by_id(id)?;
            return Some((format.id, mime, "its first line says so", *weak));
        }
    }
    // A PEM block's label is its kind: a certificate is no private key.
    if lower.starts_with("-----begin ") {
        let label = lower.lines().next().unwrap_or("");
        let (id, why) = if label.contains("certificate request") {
            ("csr", "a certificate request")
        } else if label.contains("certificate") {
            ("pem", "a PEM certificate")
        } else if label.contains("crl") {
            ("crl", "a certificate revocation list")
        } else {
            ("key", "a PEM private key")
        };
        let format = registry::by_id(id)?;
        return Some((format.id, format.mime, why, false));
    }
    // An ASCII STL names its triangles (`facet normal …`).
    if lower.starts_with("solid") && lower.contains("facet") {
        let format = registry::by_id("stl")?;
        return Some((format.id, "model/stl", "its outer loop says so", false));
    }
    // A JSON document: starts a `{` or `[` and parses.
    let first = s.as_bytes().first().copied()?;
    if (first == b'{' || first == b'[') && serde_json::from_str::<serde_json::Value>(s).is_ok() {
        return Some(("json", "application/json", "parses as JSON", false));
    }
    // A CSV: two or more lines with the same comma count, each with a comma.
    let mut lines = s.lines().filter(|l| !l.trim().is_empty()).take(6);
    if let Some(h) = lines.next() {
        let commas = h.matches(',').count();
        if commas > 0 && lines.clone().take(3).all(|l| l.matches(',').count() == commas) {
            // Rows with commas are a lead, not a signature: a `.r` or
            // `.swift` file has them too, and its name is the better word.
            return Some(("csv", "text/csv", "comma-separated rows", true));
        }
    }
    None
}

/// Detect `path`: magic bytes, then content for text, then its name.
pub fn detect(path: &Path) -> Result<Guess, String> {
    // Before any open: a pipe would wait for a writer, a device read
    // forever. Neither is a file whose bytes say what it is.
    crate::file(path)?;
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
        // Every OLE2 file opens the same way; when its streams did not say
        // which (an old `Book` instead of `Workbook`), its name still does.
        if id == "doc" && why.starts_with("OLE2") && let Some(n) = named.filter(|n| ole_named(n)) {
            return Guess {
                format: n,
                mime: n.mime,
                sure: Sure::Guess,
                why: "an OLE2 document, by its name".into(),
                ext,
            };
        }
        if let Some(format) = registry::by_id(id) {
            // A gzipped SVG is an SVG, not an archive: the window unzips it.
            if id == "gzip"
                && let Some(n) = named.filter(|n| n.id == "svg")
            {
                return Guess {
                    format: n,
                    mime: n.mime,
                    sure: Sure::Guess,
                    why: "a gzipped SVG, by its name".into(),
                    ext,
                };
            }
            // A ZIP whose members did not name its kind (an Excel binary
            // workbook, an Apple package, a wheel): its name does.
            if id == "zip" && let Some(n) = named.filter(|n| zip_named(n)) {
                return Guess {
                    format: n,
                    mime: n.mime,
                    sure: Sure::Guess,
                    why: "an archive, by its name".into(),
                    ext,
                };
            }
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
        if let Some((id, mime, why, weak)) = textual(head) {
            // A named text format outranks a weak lead (markdown's `---` is
            // no YAML), not a real signature (`<svg>`, a JSON body).
            if weak
                && let Some(n) = named.filter(|n| {
                    matches!(n.family, Family::Text | Family::Data | Family::Table) && n.id != "txt"
                })
            {
                return Guess { format: n, mime: n.mime, sure: Sure::Guess, why: "its name".into(), ext };
            }
            // A certificate body named `.crt` is a CRT; its label already
            // said it is no private key.
            if let Some(n) = named.filter(|n| n.family == Family::Cert && pem_fits(id, n)) {
                return Guess { format: n, mime: n.mime, sure: Sure::Likely, why: why.into(), ext };
            }
            // A notebook or a GeoJSON file is JSON, and its name says
            // which: the reader has a better view than a bare tree.
            if id == "json"
                && let Some(n) = named.filter(|n| matches!(n.id, "ipynb" | "geojson" | "jsonl" | "hjson" | "json5"))
            {
                return Guess { format: n, mime: n.mime, sure: Sure::Likely, why: "its name, a JSON document".into(), ext };
            }
            let format = registry::by_id(id).expect("a textual detection names a known format");
            // An SVG usually opens with the XML declaration: a file named
            // `.svg` whose content is XML is that SVG, not a plain XML.
            if id == "xml"
                && let Some(n) = named.filter(|n| n.id == "svg" && ext_names(n, name))
            {
                return Guess { format: n, mime: n.mime, sure: Sure::Likely, why: "its XML is an SVG".into(), ext };
            }
            // An ISO media container with no brand of its own: the name
            // says whether it is a video, a sound or a book.
            if id == "mp4"
                && let Some(n) = named.filter(|n| n.family == Family::Media && n.id != "mp4")
            {
                return Guess { format: n, mime: n.mime, sure: Sure::Likely, why: why.into(), ext };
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

/// A format a ZIP's name may name when its members named no other: an
/// Office document, a package, or an Excel binary workbook.
fn zip_named(f: &Format) -> bool {
    matches!(
        f.id,
        "docx"
            | "xlsx"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
            | "epub"
            | "pages"
            | "numbers"
            | "keynote"
            | "jar"
            | "apk"
            | "crx"
            | "whl"
            | "nupkg"
            | "vsix"
            | "ipa"
            | "xps"
            | "3mf"
            | "dwf"
            | "xlsb"
    )
}

/// A format an OLE2 container's name may name when its streams named no
/// Word, Excel or PowerPoint document of their own.
fn ole_named(f: &Format) -> bool {
    matches!(f.id, "doc" | "xls" | "ppt" | "msi" | "mdb" | "vsd" | "pub" | "one")
}

/// Whether a PEM block of kind `id` may carry the name `n`.
fn pem_fits(id: &str, n: &Format) -> bool {
    match id {
        "pem" => matches!(n.id, "pem" | "crt"),
        "csr" => n.id == "csr",
        "crl" => n.id == "crl",
        "key" => n.id == "key",
        _ => false,
    }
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

    fn temp(name: &str, bytes: &[u8]) -> crate::scratch::File {
        crate::scratch::file(name, bytes)
    }

    /// A device is not detected: its bytes never end, and a pipe's never
    /// come. Detection says so instead of waiting.
    #[cfg(unix)]
    #[test]
    fn a_device_is_not_detected() {
        let err = detect(Path::new("/dev/null")).unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");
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
    fn markdown_front_matter_is_markdown_not_yaml() {
        let p = temp("post.md", b"---\ntitle: A post\n---\n\n# A post\n");
        assert_eq!(detect(&p).unwrap().format.id, "markdown");
    }

    #[test]
    fn a_gzipped_svg_is_an_svg() {
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"3\"/>";
        let mut gz = Vec::new();
        {
            use std::io::Write as _;
            let mut w = flate2::write::GzEncoder::new(&mut gz, flate2::Compression::fast());
            w.write_all(svg).unwrap();
            w.finish().unwrap();
        }
        let g = detect_bytes(&gz, Some("svgz"));
        assert_eq!(g.format.id, "svg");
    }

    #[test]
    fn a_name_keeps_its_text_format_over_a_comma_lead() {
        for (name, body, id) in [
            ("a.swift", "func add(_ a: Int, _ b: Int) -> Int { a + b }\nprint(add(1, 2))\n", "swift"),
            ("a.r", "add <- function(a, b) a + b\nprint(add(1, 2))\n", "r"),
            ("a.awk", "BEGIN { FS = \",\" }\n{ print $1, $2 }\n", "awk"),
            ("a.nim", "proc add(a, b: int): int = a + b\necho add(1, 2)\n", "nim"),
            ("a.jsonl", "{\"a\": 1}\n{\"a\": 2}\n", "jsonl"),
            ("a.json5", "{name: \"Ada\", age: 36,}\n", "json5"),
        ] {
            let ext = name.rsplit('.').next().unwrap();
            let g = detect_bytes(body.as_bytes(), Some(ext));
            assert_eq!(g.format.id, id, "{name} detected as {} ({})", g.format.id, g.why);
        }
    }

    #[test]
    fn a_notebook_and_a_geojson_keep_their_own_view() {
        let nb = br#"{"cells": [], "metadata": {}, "nbformat": 4}"#;
        assert_eq!(detect_bytes(nb, Some("ipynb")).format.id, "ipynb");
        let geo = br#"{"type": "FeatureCollection", "features": []}"#;
        assert_eq!(detect_bytes(geo, Some("geojson")).format.id, "geojson");
        assert_eq!(detect_bytes(nb, Some("txt")).format.id, "json");
    }

    fn zip_head() -> Vec<u8> {
        let mut b = b"PK\x03\x04".to_vec();
        b.extend([0u8; 26]);
        b.extend_from_slice(b"data.txt");
        b
    }

    #[test]
    fn a_zip_whose_members_say_nothing_takes_its_name() {
        for (ext, id) in [
            ("whl", "whl"),
            ("nupkg", "nupkg"),
            ("vsix", "vsix"),
            ("ipa", "ipa"),
            ("xps", "xps"),
            ("3mf", "3mf"),
            ("dwf", "dwf"),
            ("pages", "pages"),
            ("numbers", "numbers"),
            ("key", "keynote"),
            ("xlsb", "xlsb"),
        ] {
            assert_eq!(detect_bytes(&zip_head(), Some(ext)).format.id, id, ".{ext}");
        }
        let mut docx = zip_head();
        docx.truncate(30);
        docx.extend_from_slice(b"word/document.xml");
        assert_eq!(detect_bytes(&docx, Some("zip")).format.id, "docx");
    }

    #[test]
    fn an_ole2_container_without_its_streams_takes_its_name() {
        let mut b = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec();
        b.extend([0u8; 504]);
        for (ext, id) in [("msi", "msi"), ("mdb", "mdb"), ("doc", "doc")] {
            assert_eq!(detect_bytes(&b, Some(ext)).format.id, id, ".{ext}");
        }
    }

    #[test]
    fn a_pem_block_is_named_by_its_label_and_its_name() {
        let cert = b"-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";
        assert_eq!(detect_bytes(cert, Some("pem")).format.id, "pem");
        assert_eq!(detect_bytes(cert, Some("crt")).format.id, "crt");
        assert_eq!(detect_bytes(cert, Some("txt")).format.id, "pem");
        let csr = b"-----BEGIN CERTIFICATE REQUEST-----\nMIIB\n-----END CERTIFICATE REQUEST-----\n";
        assert_eq!(detect_bytes(csr, Some("csr")).format.id, "csr");
        let key = b"-----BEGIN PRIVATE KEY-----\nMIIB\n-----END PRIVATE KEY-----\n";
        assert_eq!(detect_bytes(key, None).format.id, "key");
    }

    #[test]
    fn an_appimage_a_nes_a_tga_and_opus_are_named_by_their_headers() {
        let mut elf = b"\x7fELF\x02\x01\x01".to_vec();
        elf.extend([0u8; 1]);
        elf.extend_from_slice(b"AI\x02");
        elf.extend([0u8; 32]);
        assert_eq!(detect_bytes(&elf, None).format.id, "appimage");
        let mut plain = b"\x7fELF\x02\x01\x01".to_vec();
        plain.extend([0u8; 32]);
        assert_eq!(detect_bytes(&plain, None).format.id, "elf");
        assert_eq!(detect_bytes(b"NES\x1a\x01\x02", Some("nes")).format.id, "rom");
        let mut tga = vec![0u8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 6, 0, 24, 0];
        tga.extend([0u8; 4]);
        assert_eq!(detect_bytes(&tga, Some("tga")).format.id, "tga");
        let ico = b"\x00\x00\x01\x00\x01\x00\x10\x10\x00\x00\x01\x00\x20\x00";
        assert_eq!(detect_bytes(ico, Some("ico")).format.id, "ico");
        let mut opus = b"OggS\x00\x02".to_vec();
        opus.extend([0u8; 9]);
        opus.extend_from_slice(b"OpusHead");
        assert_eq!(detect_bytes(&opus, Some("ogg")).format.id, "opus");
    }

    #[test]
    fn a_script_with_a_shebang_is_named_by_it() {
        let p = temp("run", b"#!/usr/bin/env python3\nprint(1)\n");
        assert_eq!(detect(&p).unwrap().format.id, "python");
    }

    /// A `.deb`'s ar wrapper says Debian only in its first member; a
    /// squashfs and an Access database name themselves in their headers.
    #[test]
    fn a_debian_package_a_squashfs_and_an_access_database_are_named_by_their_headers() {
        let ar = b"!<arch>\ndebian-binary/    0           0         0         100644 `...\n2.0\n";
        assert_eq!(detect_bytes(ar, None).format.id, "deb");
        let plain = b"!<arch>\na.out/         0           0         0         100644 `...\n";
        assert_eq!(detect_bytes(plain, None).format.id, "ar");
        let mut sq = b"hsqs".to_vec();
        sq.extend([0u8; 32]);
        assert_eq!(detect_bytes(&sq, None).format.id, "snap");
        let mut sqb = b"sqs ".to_vec();
        sqb.extend([0u8; 32]);
        assert_eq!(detect_bytes(&sqb, None).format.id, "snap");
        let mut mdb = b"\x00\x01\x00\x00Standard DB".to_vec();
        mdb.extend([0u8; 32]);
        assert_eq!(detect_bytes(&mdb, None).format.id, "mdb");
    }

    /// Every extension in the registry detects as its own format when the
    /// content is plain text (no signature, no textual lead).
    #[test]
    fn every_extension_names_its_format() {
        for f in registry::FORMATS {
            for ext in f.exts {
                let g = detect_bytes(b"hello\n", Some(ext));
                assert_eq!(g.format.id, f.id, ".{ext} detected as {}", g.format.id);
            }
        }
    }
}
