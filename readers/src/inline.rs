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
    let doc = match fmt.family {
        registry::Family::Text => crate::text::read(p, Some(fmt.id))?,
        registry::Family::Img => crate::img::read(p, Some(fmt.id))?,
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
    };
    let mut doc = doc;
    if let Some(m) = guess.mismatch() {
        doc.notes.insert(0, m);
    }
    doc.meta.insert(0, crate::schema::Meta::new("detected", format!("{} ({})", fmt.label(), guess.why)));
    doc.meta.insert(1, crate::schema::Meta::new("confidence", guess.sure.as_str()));
    Ok(doc)
}

/// Read `name`'s bytes as the family the content names.
pub fn read_bytes(name: &str, bytes: &[u8]) -> Result<Doc, String> {
    let ext = std::path::Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
    let guess = crate::detect::detect_bytes(bytes, ext.as_deref());
    let fmt = guess.format;
    let doc = fmt.for_file(String::new(), name.to_string(), bytes.len() as u64);
    let core = doc.clone();
    let doc = match fmt.family {
        crate::registry::Family::Text => {
            let named = ext.as_deref().and_then(registry::by_ext);
            crate::text::core(named, fmt.id, String::new(), name.to_string(), bytes.len() as u64, bytes).0
        }
        crate::registry::Family::Data => crate::data::core(&core, fmt.id, bytes)?,
        crate::registry::Family::Table => crate::table::core(&core, fmt.id, bytes)?,
        crate::registry::Family::Img => picture(&core, fmt.id, bytes),
        // A page's blob is the file itself: audio, video and HTML are
        // the browser's own to show.
        _ => core.note(format!(
            "a browser tab reads text, code, tables, data and pictures; {} needs the desktop window",
            fmt.label()
        )),
    };
    let mut doc = doc;
    if let Some(m) = guess.mismatch() {
        doc.notes.insert(0, m);
    }
    doc.meta.insert(0, crate::schema::Meta::new("detected", format!("{} ({})", fmt.label(), guess.why)));
    doc.meta.insert(1, crate::schema::Meta::new("confidence", guess.sure.as_str()));
    Ok(doc)
}

/// The picture as a `data:` URL of its own bytes (no decode: the browser
/// already decodes PNG, JPEG, GIF, WebP, BMP, ICO, AVIF and SVG).
fn picture(doc: &Doc, id: &str, bytes: &[u8]) -> Doc {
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
        let dir = std::env::temp_dir().join(format!("view-inline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("people.csv");
        std::fs::write(&p, b"name,age\nAda,36\nBob,40\n").unwrap();
        let doc = read_path(&p.to_string_lossy()).unwrap();
        assert_eq!(doc.format, "csv");
        assert!(matches!(doc.body, Body::Table { ref rows, .. } if rows.len() == 2));
        assert!(doc.meta.iter().any(|m| m.k == "confidence"), "{:?}", doc.meta);
        std::fs::remove_dir_all(&dir).ok();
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

    #[test]
    fn a_page_says_what_needs_the_desktop_window() {
        let zip = read_bytes("box.zip", b"PK\x03\x04rest").unwrap();
        assert!(zip.notes.iter().any(|n| n.contains("desktop window")), "{:?}", zip.notes);
    }
}
