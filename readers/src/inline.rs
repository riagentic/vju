//! Reading a file a page itself holds (a browser tab: it picks or drops a
//! file and has its bytes, never a path).
//!
//! No process runs here: detection and the reader for the family are
//! called in the page, over the bytes already in hand. That is the one
//! place the window does the reading — a browser cannot start a util. The
//! document it makes is the same shape every util answers, so the same
//! views draw it.

use crate::schema::{Body, Doc};
use crate::{registry, util};
use std::cell::RefCell;

thread_local! {
    /// The file the page picked or dropped, by name: its bytes, kept out of
    /// the persisted cell (a picture is not state).
    static HELD: RefCell<Option<(String, Vec<u8>)>> = const { RefCell::new(None) };
}

/// Keep `bytes` as the file `name`.
pub fn hold(name: &str, bytes: &[u8]) {
    HELD.with(|h| *h.borrow_mut() = Some((name.to_string(), bytes.to_vec())));
}

/// The bytes held for `name`, if they are still the ones held.
pub fn held(name: &str) -> Option<Vec<u8>> {
    HELD.with(|h| h.borrow().as_ref().filter(|(n, _)| n == name).map(|(_, b)| b.clone()))
}

/// Read a file at `path` in this process: Android ships no util binaries
/// beside the app, and a phone's picker copies the file into a real folder.
/// The family's own `read` does the work, exactly as its util would.
pub fn read_path(path: &str) -> Result<Doc, String> {
    let p = std::path::Path::new(path);
    let guess = crate::detect::detect(p)?;
    let fmt = guess.format;
    let read = || -> Result<Doc, String> {
        Ok(match fmt.family {
            registry::Family::Text => crate::text::read(p, Some(fmt.id))?,
            registry::Family::Img => crate::img::read(p, Some(fmt.id))?,
            registry::Family::Cad => crate::cad::read(p, Some(fmt.id))?,
            registry::Family::Media => crate::media::read(p, Some(fmt.id))?,
            registry::Family::Data => crate::data::read(p, Some(fmt.id))?,
            registry::Family::Table => crate::table::read(p, Some(fmt.id))?,
            registry::Family::Archive => crate::archive::read(p, Some(fmt.id))?,
            registry::Family::Office => crate::office::read(p, Some(fmt.id))?,
            registry::Family::Font => crate::font::read(p, Some(fmt.id))?,
            registry::Family::Cert => crate::cert::read(p, Some(fmt.id))?,
            registry::Family::Sqlite => crate::sqlite::read(p, Some(fmt.id))?,
            registry::Family::Sub => crate::sub::read(p, Some(fmt.id))?,
            registry::Family::Bin => crate::bin::read(p, Some(fmt.id))?,
            registry::Family::Wasm => crate::wasm::read(p, Some(fmt.id))?,
            registry::Family::Torrent => crate::torrent::read(p, Some(fmt.id))?,
            registry::Family::Diff => crate::diff::read(p, Some(fmt.id))?,
            registry::Family::Ical => crate::ical::read(p, Some(fmt.id))?,
            registry::Family::Vcard => crate::vcard::read(p, Some(fmt.id))?,
            registry::Family::Pdf => crate::pdf::read(p, Some(fmt.id))?,
            registry::Family::Geo => crate::geo::read(p, Some(fmt.id))?,
            registry::Family::Sci => crate::sci::read(p, Some(fmt.id))?,
            registry::Family::Game => crate::game::read(p, Some(fmt.id))?,
            registry::Family::Mail => crate::mail::read(p, Some(fmt.id))?,
        })
    };
    // Nothing dead-ends: a reader's refusal still opens the file, its text
    // or hexdump under the reason.
    let mut doc = match read() {
        Ok(doc) => doc,
        Err(why) => {
            // The preview is the file's own first bytes — never the whole
            // file, however big it is.
            let md = std::fs::metadata(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
            let head = crate::detect::read_head(p, view_doc::schema::TEXT_CAP)
                .map_err(|e| format!("cannot read {}: {e}", p.display()))?;
            let mut doc = fmt.for_file(path.to_string(), name_of(p), md.len());
            doc.notes.push(format!("its reader could not show it: {why}"));
            let preview = (!fmt.may_hold_secret()).then(|| Box::new(view_doc::source::source(&head, md.len())));
            doc.body = Body::Unsupported { why, preview };
            doc
        }
    };
    // A reader that refuses on purpose (an encrypted PDF) still shows the
    // file's own bytes under its reason.
    if let Body::Unsupported { preview, .. } = &mut doc.body
        && preview.is_none()
    {
        if fmt.may_hold_secret() {
            doc.notes.push(registry::SECRET.into());
        } else if let Some(body) = source_preview(p) {
            *preview = Some(Box::new(body));
        }
    }
    if let Some(m) = guess.mismatch() {
        doc.notes.insert(0, m);
    }
    doc.meta.insert(0, crate::schema::Meta::new("detected", format!("{} ({})", fmt.label(), guess.why)));
    doc.meta.insert(1, crate::schema::Meta::new("confidence", guess.sure.as_str()));
    doc.meta.extend(crate::fs_meta(p));
    Ok(doc.bounded())
}

/// Read `name`'s bytes as the family the content names.
pub fn read_bytes(name: &str, bytes: &[u8]) -> Result<Doc, String> {
    let guess = crate::detect::detect_name(bytes, name);
    let fmt = guess.format;
    let doc = fmt.for_file(String::new(), name.to_string(), bytes.len() as u64);
    let core = doc.clone();
    let doc = match fmt.family {
        crate::registry::Family::Text => {
            let named = registry::of_name(name);
            crate::text::core(named, fmt.id, String::new(), name.to_string(), bytes.len() as u64, bytes).0
        }
        crate::registry::Family::Data => crate::data::core(&core, fmt.id, bytes)?,
        crate::registry::Family::Table => crate::table::core(&core, fmt.id, bytes, bytes.len() as u64)?,
        crate::registry::Family::Img => picture(&core, fmt.id, bytes),
        // A page's blob is the file itself: audio, video and HTML are
        // the browser's own to show.
        _ => {
            let why = format!(
                "a browser tab reads text, code, tables, data and pictures; {} needs the desktop window",
                fmt.label()
            );
            let secret = fmt.may_hold_secret();
            let doc = if secret { core.note(registry::SECRET) } else { core };
            let preview = (!secret).then(|| Box::new(view_doc::source::source(bytes, bytes.len() as u64)));
            doc.note(why.clone()).body(Body::Unsupported { why, preview })
        }
    };
    let mut doc = doc;
    if let Some(m) = guess.mismatch() {
        doc.notes.insert(0, m);
    }
    doc.meta.insert(0, crate::schema::Meta::new("detected", format!("{} ({})", fmt.label(), guess.why)));
    doc.meta.insert(1, crate::schema::Meta::new("confidence", guess.sure.as_str()));
    Ok(doc.bounded())
}

/// A file's name, for a document made without its path.
fn name_of(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The head of a file as the source view shows it (text, else a hexdump).
fn source_preview(p: &std::path::Path) -> Option<Body> {
    use std::io::Read as _;
    let f = std::fs::File::open(p).ok()?;
    let total = f.metadata().ok().map(|m| m.len()).unwrap_or(0);
    let mut head = Vec::new();
    f.take(view_doc::schema::TEXT_CAP as u64).read_to_end(&mut head).ok()?;
    Some(view_doc::source::source(&head, total))
}

/// The picture as a `data:` URL of its own bytes (no decode: the browser
/// already decodes PNG, JPEG, GIF, WebP, BMP, ICO, AVIF and SVG), or of
/// what this crate's decoder makes of a format no browser draws.
fn picture(doc: &Doc, id: &str, bytes: &[u8]) -> Doc {
    if let Some(drawn) = crate::img::of_bytes(doc.clone(), id, bytes) {
        return drawn;
    }
    let (w, h) = dimensions(bytes, id);
    let src = util::data_url(&doc.mime, bytes);
    let label = registry::by_id(id).map(|f| f.label()).unwrap_or(id);
    doc.clone().summary(format!("{label} · {w} × {h}")).body(Body::Image { src, width: w, height: h, frames: 1 })
}

/// The pixel size from the header, when it is one a few bytes tell.
fn dimensions(b: &[u8], id: &str) -> (u32, u32) {
    let be =
        |at: usize| -> u32 { b.get(at..at + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]])).unwrap_or(0) };
    let le =
        |at: usize| -> u32 { b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).unwrap_or(0) };
    match id {
        "png" if b.len() > 24 => (be(16), be(20)),
        "gif" if b.len() > 10 => (u16::from_le_bytes([b[6], b[7]]) as u32, u16::from_le_bytes([b[8], b[9]]) as u32),
        "bmp" if b.len() > 26 => (le(18), le(22)),
        _ => (0, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        b.extend_from_slice(&13u32.to_be_bytes());
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&width.to_be_bytes());
        b.extend_from_slice(&height.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b
    }

    #[test]
    fn a_page_reads_the_same_document_the_utils_do() {
        let doc = read_bytes("notes.md", b"# Hello\n\nBody.\n").unwrap();
        assert_eq!(doc.format, "markdown");
        assert!(matches!(doc.body, Body::Markdown { ref source } if source.contains("# Hello")));
        assert_eq!(doc.name, "notes.md");
    }

    #[test]
    fn a_page_reads_by_content_not_by_name() {
        let doc = read_bytes("data.md", b"{\"name\": \"Ada\", \"age\": 36, \"tags\": [1, 2, 3]}").unwrap();
        assert_eq!(doc.format, "json");
        assert!(matches!(doc.body, Body::Tree { .. }));
        let doc = read_bytes("i.svg", b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();
        assert_eq!(doc.format, "svg");
    }

    #[test]
    fn a_path_reads_through_the_family_that_owns_it() {
        let p = crate::scratch::file("people.csv", b"name,age\nAda,36\nBob,40\n");
        let doc = read_path(&p.to_string_lossy()).unwrap();
        assert_eq!(doc.format, "csv");
        assert!(matches!(doc.body, Body::Table { ref rows, .. } if rows.len() == 2));
        assert!(doc.meta.iter().any(|m| m.k == "confidence"), "{:?}", doc.meta);
    }

    #[test]
    fn a_refusal_still_shows_the_files_own_bytes() {
        let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Pages /Count 2 >>\nendobj\n2 0 obj\n<< /Encrypt 3 0 R >>\nendobj\n";
        let p = crate::scratch::file("locked.pdf", pdf);
        let doc = read_path(&p.to_string_lossy()).unwrap();
        let Body::Unsupported { why, preview } = doc.body else { panic!("not unsupported") };
        assert_eq!(why, "encrypted PDF");
        assert!(preview.is_some(), "the source still shows");
    }

    /// A key in a browser tab, and a damaged one in the window: named,
    /// never shown.
    #[test]
    fn a_key_never_shows_its_bytes() {
        let key = b"-----BEGIN OPENSSH PRIVATE KEY-----\nMADEUPSECRETMADEUPSECRET\n-----END OPENSSH PRIVATE KEY-----\n";
        let said = |doc: Doc| serde_json::to_string(&doc).unwrap();
        for (name, bytes) in [
            ("id_x", &key[..]),
            ("a.key", &key[..60]),
            ("a.p12", b"MADEUPSECRET\xff\x00"),
            ("a.kdbx", b"MADEUPSECRET\xff\x00"),
        ] {
            let tab = said(read_bytes(name, bytes).unwrap());
            let p = crate::scratch::file(name, bytes);
            let window = said(read_path(&p.to_string_lossy()).unwrap());
            assert!(!tab.contains("MADEUPSECRET") && !window.contains("MADEUPSECRET"), "{name}: {tab} {window}");
        }
    }

    /// A pipe or a device never opens, and never waits: reading one would
    /// block for a writer that may never come, or read forever.
    #[cfg(unix)]
    #[test]
    fn a_device_does_not_open() {
        let err = read_path("/dev/null").unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");
    }

    /// A file past the parse cap still opens: its reason, its true size and
    /// its first bytes — a refusal, never a dead-end and never a giant read.
    #[test]
    fn a_huge_file_opens_with_its_first_bytes() {
        let dir = std::env::temp_dir().join(format!("view-huge-inline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("big.txt");
        // A megabyte of text (so detection says text), then sparse air.
        std::fs::write(&p, "a\n".repeat(512 * 1024)).unwrap();
        std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_len(crate::PARSE_CAP + 1).unwrap();
        let doc = read_path(&p.to_string_lossy()).unwrap();
        let Body::Unsupported { why, preview } = doc.body else { panic!("{:?}", doc.body) };
        assert!(why.contains("too big"), "{why}");
        assert_eq!(doc.size, crate::PARSE_CAP + 1, "the file's true size");
        assert!(preview.is_some(), "its first bytes still show");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An empty file opens too: nothing to show is not a reason to refuse.
    #[test]
    fn an_empty_file_opens() {
        let p = crate::scratch::file("empty.txt", b"");
        let doc = read_path(&p.to_string_lossy()).unwrap();
        assert_eq!(doc.size, 0);
    }

    #[test]
    fn a_page_shows_a_table_and_a_picture_from_the_bytes_it_holds() {
        let t = read_bytes("people.csv", b"name,age\nAda,36\nBob,40\n").unwrap();
        assert!(matches!(t.body, Body::Table { ref rows, .. } if rows.len() == 2));
        let p = read_bytes("dot.png", &png(3, 2)).unwrap();
        match &p.body {
            Body::Image { src, width, height, .. } => {
                assert!(src.starts_with("data:image/png;base64,"), "{src}");
                assert_eq!((*width, *height), (3, 2));
            }
            other => panic!("{other:?}"),
        }
    }

    /// A wall inside the file — a giant cell, a giant member name, a
    /// giant key — reaches the window bounded: every field says its head
    /// and its tail, and the content around it stands.
    #[test]
    fn a_wall_inside_a_file_is_bounded_where_it_is_shown() {
        let wall = "w".repeat(60_000);
        // A CSV cell: the largest field a table holds.
        let p = crate::scratch::file("cell.csv", format!("a,b\n\"{wall}\",2\n").as_bytes());
        let doc = read_path(&p.to_string_lossy()).unwrap();
        let Body::Table { rows, .. } = doc.body else { panic!("not a table") };
        let cell = &rows[0][0];
        assert!(cell.chars().count() <= view_doc::schema::FIELD_CAP, "a cell is a field: {}", cell.chars().count());
        assert!(cell.starts_with('w') && cell.ends_with('w') && cell.contains('…'), "{cell}");
        // A ZIP member name: near the spec's own 64 KB limit.
        let zip = crate::zip::tests::stored_zip(&format!("{wall}.txt"), b"hi");
        let p = crate::scratch::file("named.zip", &zip);
        let doc = read_path(&p.to_string_lossy()).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert!(entries[0].name.chars().count() <= view_doc::schema::FIELD_CAP, "a name is a field");
        assert!(entries[0].name.ends_with(".txt"), "the tail keeps the name's end: {}", entries[0].name);
        // A JSON key: a tree's label is a field too.
        let p = crate::scratch::file("key.json", format!("{{\"{wall}\":1}}").as_bytes());
        let doc = read_path(&p.to_string_lossy()).unwrap();
        let Body::Tree { nodes } = doc.body else { panic!("not a tree") };
        assert!(nodes[0].label.chars().count() <= view_doc::schema::FIELD_CAP, "a key is a field");
    }

    #[test]
    fn a_page_says_what_needs_the_desktop_window() {
        let zip = read_bytes("box.zip", b"PK\x03\x04rest").unwrap();
        assert!(zip.notes.iter().any(|n| n.contains("desktop window")), "{:?}", zip.notes);
    }

    /// The audit: every extension the registry knows opens, through its
    /// reader or the source fallback — no known format dead-ends.
    #[test]
    fn every_known_extension_opens() {
        let dir = std::env::temp_dir().join(format!("view-audit-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in registry::formats() {
            for ext in f.exts {
                let p = dir.join(format!("a.{ext}"));
                std::fs::write(&p, b"hello\n").unwrap();
                let doc =
                    read_path(&p.to_string_lossy()).unwrap_or_else(|e| panic!(".{ext} ({}) did not open: {e}", f.id));
                // Words under a binary's name open as the words they are.
                let want =
                    if crate::detect::detect_bytes(b"hello\n", Some(ext)).format.id == "txt" { "txt" } else { f.id };
                assert_eq!(doc.format, want, ".{ext} opened as {}", doc.format);
            }
        }
        _ = std::fs::remove_dir_all(&dir);
        // The convertible extensions converted into media.rs's test-only
        // cache folder; that goes too, so no test leaves a mark anywhere.
        _ = std::fs::remove_dir_all(&crate::media::test_cache_dir());
    }
}
