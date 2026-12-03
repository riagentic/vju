//! Archives and packages: every member's name, size and method, with a
//! peek inside the one that explains the file (a package's manifest).

use crate::registry;
use crate::schema::{Body, Doc, Peek};
use crate::util;
use crate::zip;
use std::path::Path;

/// Read an archive: ZIP and TAR by their directories; the single-stream
/// compressors by their header (the member is the file's name without
/// the compression's extension).
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("zip").unwrap());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut doc = fmt.doc(path).meta("size", util::size(size));
    let bytes = match id.as_str() {
        // Only these are read whole; a 4 GB ISO is described, not loaded.
        "zip" | "jar" | "whl" | "nupkg" | "vsix" | "ipa" | "epub" | "apk" | "docx" | "xlsx" | "pptx" | "odt"
        | "ods" | "odp" | "pages" | "numbers" | "keynote" | "crx" | "xpi" => zip::slurp(path)?,
        "tar" | "gzip" | "bzip2" | "xz" | "zstd" | "deb" => zip::slurp(path)?,
        _ => Vec::new(),
    };
    let entries = match id.as_str() {
        "zip" | "jar" | "whl" | "nupkg" | "vsix" | "ipa" | "epub" | "apk" | "docx" | "xlsx" | "pptx" | "odt"
        | "ods" | "odp" | "pages" | "numbers" | "keynote" | "crx" | "xpi" => match zip::zip_entries(&bytes) {
            Ok(e) => e,
            Err(e) => {
                return Ok(doc.note(e).body(Body::Unsupported { why: "the ZIP directory could not be read".into() }));
            }
        },
        "tar" => zip::tar_entries(&bytes)?,
        "gzip" => {
            // A .tar.gz holds a TAR; anything else holds one stream.
            let inner = zip::gunzip(&bytes).map_err(|e| format!("{e}"))?;
            if inner.len() > 512 && zip::tar_entries(&inner).is_ok_and(|e| !e.is_empty()) {
                doc = doc.note("the gzip holds a TAR archive");
                zip::tar_entries(&inner)?
            } else {
                let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                vec![crate::schema::Entry {
                    name,
                    size: inner.len() as u64,
                    packed: size,
                    method: "deflate".into(),
                    note: String::new(),
                }]
            }
        }
        _ => {
            // bzip2, xz, zstd, 7z, rar, ISO, RPM, LZ4…: a header-only summary.
            return Ok(doc
                .summary(format!("{} · {} · a compressed archive", fmt.label(), util::size(size)))
                .note("its contents need a decoder this reader does not carry; the compression is named by the header")
                .body(Body::Unsupported {
                    why: format!("{}: compressed; this reader reads ZIP, TAR and gzip contents", fmt.label()),
                }));
        }
    };
    let total: u64 = entries.iter().map(|e| e.size).sum();
    let packed: u64 = entries.iter().map(|e| e.packed).sum();
    let ratio = if packed > 0 { format!("{:.0}%", total as f64 / packed as f64 * 100.0) } else { "—".into() };
    doc = doc
        .meta("members", entries.len().to_string())
        .meta("unpacked", util::size(total))
        .meta("packed", util::size(packed))
        .meta("ratio", ratio);
    // The member that explains the archive, read as text: a package's
    // manifest, a JAR's, an APK's, or a lone README.
    let peek = peek(&bytes, &entries, &id).map(|(name, text)| Peek { name, text });
    Ok(doc
        .summary(format!("{} · {} members · {}", fmt.label(), entries.len(), util::size(total)))
        .body(Body::Archive { entries, peek }))
}

/// The text of the most telling small member, if the format is a ZIP.
fn peek(bytes: &[u8], entries: &[crate::schema::Entry], id: &str) -> Option<(String, String)> {
    if !matches!(id, "jar" | "apk" | "whl" | "crx" | "epub" | "docx" | "xlsx" | "pptx") {
        return None;
    }
    let wanted: &[&str] = match id {
        "jar" | "whl" | "crx" => &["META-INF/MANIFEST.MF", "METADATA"],
        "apk" => &["AndroidManifest.xml", "META-INF/MANIFEST.MF"],
        "epub" => &["META-INF/container.xml", "content.opf"],
        "docx" => &["docProps/core.xml", "word/document.xml"],
        "xlsx" => &["docProps/core.xml", "xl/workbook.xml"],
        "pptx" => &["docProps/core.xml", "ppt/presentation.xml"],
        _ => &[],
    };
    for name in wanted {
        let entry =
            entries.iter().find(|e| &e.name == name).or_else(|| entries.iter().find(|e| e.name.ends_with(name)))?;
        if entry.size > 100_000 || entry.method != "stored" && entry.method != "deflate" {
            continue;
        }
        if let Ok(raw) = zip::zip_read(bytes, &entry.name) {
            let (text, _) = util::decode(&raw);
            let text = text.trim();
            if !text.is_empty() {
                return Some((entry.name.clone(), text.chars().take(4000).collect()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("view-arch-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn a_zip_lists_every_member() {
        let zip = zip::tests::stored_zip("a.txt", b"hello");
        let p = temp("a.zip", &zip);
        let doc = read(&p, Some("zip")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "a.txt");
        assert_eq!(doc.meta.iter().find(|m| m.k == "members").unwrap().v, "1");
    }

    #[test]
    fn an_unknown_compression_says_so_rather_than_fail() {
        let p = temp("a.7z", b"7z\xbc\xaf\x27\x1cand then bytes");
        let doc = read(&p, Some("sevenz")).unwrap();
        assert!(matches!(doc.body, Body::Unsupported { .. }));
    }
}
