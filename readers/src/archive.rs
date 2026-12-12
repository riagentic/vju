//! Archives and packages: every member's name, size and method, with a
//! peek inside the one that explains the file (a package's manifest).

use crate::registry;
use crate::schema::{Body, Doc, Entry, Listing, MEMBER_CAP, Peek};
use crate::util;
use crate::zip;
use std::borrow::Cow;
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
        | "ods" | "odp" | "pages" | "numbers" | "keynote" | "crx" | "xpi" | "xps" | "3mf" | "dwf" => zip::slurp(path)?,
        "tar" | "gzip" | "bzip2" | "xz" | "zstd" | "deb" | "cpio" | "ar" => zip::slurp(path)?,
        _ => Vec::new(),
    };
    // Every enumeration keeps at most [`MEMBER_CAP`] members and knows
    // the archive's true count and sums, so a listing wall costs memory
    // like a small listing, never like the file's.
    let found: Listing = match id.as_str() {
        "zip" | "jar" | "whl" | "nupkg" | "vsix" | "ipa" | "epub" | "apk" | "docx" | "xlsx" | "pptx" | "odt"
        | "ods" | "odp" | "pages" | "numbers" | "keynote" | "crx" | "xpi" | "xps" | "3mf" | "dwf" => {
            match zip::zip_entries(&bytes) {
                Ok(found) => found,
                Err(e) => {
                    return Ok(doc.note(e).body(Body::unsupported("the ZIP directory could not be read")));
                }
            }
        }
        "tar" => zip::tar_entries(&bytes)?,
        "cpio" => cpio_entries(&bytes)?,
        "ar" => ar_entries(&bytes).0,
        "bzip2" | "xz" | "zstd" => {
            let (inner, method) = match id.as_str() {
                "bzip2" => (bunzip2(&bytes)?, "bzip2"),
                "xz" => (unxz(&bytes)?, "xz"),
                _ => (unzstd(&bytes)?, "zstd"),
            };
            let files = zip::tar_entries(&inner).unwrap_or_default();
            if inner.len() > 512 && !files.entries.is_empty() {
                doc = doc.note(format!("the {method} holds a TAR archive"));
                files
            } else {
                let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                Listing::of(vec![Entry {
                    name,
                    size: inner.len() as u64,
                    packed: size,
                    method: method.into(),
                    note: String::new(),
                }])
            }
        }
        "deb" => {
            // A Debian package is an ar holding control.tar.* and data.tar.*:
            // when the data can be opened, its files are the archive a person
            // wants, not the package's wrapper.
            let (members, data) = ar_entries(&bytes);
            let files = data.and_then(|(name, raw)| {
                if name.ends_with(".tar.gz") {
                    zip::gunzip(&raw).ok().and_then(|tar| zip::tar_entries(&tar).ok())
                } else if name.ends_with(".tar.xz") {
                    unxz(&raw).ok().and_then(|tar| zip::tar_entries(&tar).ok())
                } else if name.ends_with(".tar.zst") {
                    unzstd(&raw).ok().and_then(|tar| zip::tar_entries(&tar).ok())
                } else if name.ends_with(".tar.bz2") {
                    bunzip2(&raw).ok().and_then(|tar| zip::tar_entries(&tar).ok())
                } else {
                    None
                }
            });
            match files {
                Some(files) if !files.entries.is_empty() => {
                    doc = doc.note("the package's data files (its ar wrapper is not listed)");
                    files
                }
                _ => members,
            }
        }
        "iso" => Listing::of(iso_entries(path)?),
        "gzip" => {
            // A .tar.gz holds a TAR; anything else holds one stream.
            let inner = zip::gunzip(&bytes).map_err(|e| e.to_string())?;
            let tar = if inner.len() > 512 { zip::tar_entries(&inner).unwrap_or_default() } else { Listing::default() };
            if !tar.entries.is_empty() {
                doc = doc.note("the gzip holds a TAR archive");
                tar
            } else {
                let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                Listing::of(vec![Entry {
                    name,
                    size: inner.len() as u64,
                    packed: size,
                    method: "deflate".into(),
                    note: String::new(),
                }])
            }
        }
        _ => {
            // bzip2, xz, zstd, 7z, RAR, ISO, RPM, LZ4…: a header-only summary.
            // 7-Zip (when installed) can still list 7z, RAR and CAB names.
            match seven_entries(path) {
                Some(found) => {
                    doc = doc.note("listed by 7-Zip");
                    found
                }
                None => {
                    return Ok(doc
                        .summary(format!("{} · {} · a compressed archive", fmt.label(), util::size(size)))
                        .note("its contents need a decoder this reader does not carry; the compression is named by the header")
                        .body(Body::unsupported(format!(
                            "{}: compressed; this reader reads ZIP, TAR, gzip, xz, bzip2, zstd and cpio contents",
                            fmt.label()
                        ))));
                }
            }
        }
    };
    let ratio = if found.packed > 0 {
        format!("{:.0}%", found.size as f64 / found.packed as f64 * 100.0)
    } else {
        "—".into()
    };
    // The member that explains the archive, read as text: a package's
    // manifest, a JAR's, an APK's, or a lone README — looked for among
    // the kept members.
    let peek = peek(&bytes, &found.entries, &id).map(|(name, text)| Peek { name, text });
    // The listing stops at the member cap: an archive with a million
    // members is a listing wall like any other. The totals, the count
    // and the peek are the archive's true ones; only the listing is
    // cut, and the note says there was more.
    if found.members > crate::schema::MEMBER_CAP {
        doc = doc.note(format!("more than {} members: only the first are shown", crate::schema::MEMBER_CAP));
    }
    doc = doc
        .meta("members", found.members.to_string())
        .meta("unpacked", util::size(found.size))
        .meta("packed", util::size(found.packed))
        .meta("ratio", ratio);
    Ok(doc
        .summary(format!(
            "{} · {} · {}",
            fmt.label(),
            util::counted(found.members, "member", "members"),
            util::size(found.size)
        ))
        .body(Body::Archive { entries: found.entries, peek }))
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

/// An archive a ZIP reader cannot open (7z, RAR, CAB…): its members from
/// the 7-Zip tool, when it is installed. Listing only; nothing is extracted.
fn seven_entries(path: &Path) -> Option<Listing> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(10);
    let budget = Duration::from_secs(10);
    let log = std::env::temp_dir().join(format!("view-7z-{}.log", std::process::id()));
    let mut cmd = std::process::Command::new("7z");
    cmd.args(["l", "-slt", "-p", "--"]).arg(path).stdin(std::process::Stdio::null());
    if let Ok(file) = std::fs::File::create(&log) {
        cmd.stdout(file);
    } else {
        return None;
    }
    let text = util::run_logged(cmd, deadline, budget, "7z", &log, util::TOOL_CAP).ok()?;
    let listing = seven_list(&text);
    (!listing.entries.is_empty()).then_some(listing)
}

/// `7z l -slt`'s entry blocks as an archive listing: the first blocks are
/// kept to the member cap; the rest are counted and summed (the tool's
/// own output cap bounds the walk).
fn seven_list(text: &str) -> Listing {
    #[derive(Default)]
    struct Fields {
        path: String,
        size: u64,
        packed: u64,
        method: String,
        folder: bool,
    }
    fn flush(listing: &mut Listing, f: &mut Fields) {
        if !f.path.is_empty() {
            listing.members += 1;
            listing.size += if f.folder { 0 } else { f.size };
            listing.packed += f.packed;
            if listing.entries.len() < MEMBER_CAP {
                listing.entries.push(Entry {
                    name: std::mem::take(&mut f.path),
                    size: if f.folder { 0 } else { f.size },
                    packed: f.packed,
                    method: if f.folder {
                        "folder".to_string()
                    } else if f.method.is_empty() {
                        "stored".to_string()
                    } else {
                        std::mem::take(&mut f.method)
                    },
                    note: String::new(),
                });
            }
        }
        *f = Fields::default();
    }
    let mut listing = Listing::default();
    let mut f = Fields::default();
    let mut started = false;
    for line in text.lines() {
        if line.trim_start().starts_with("----------") {
            started = true;
            continue;
        }
        if !started {
            continue;
        }
        if line.trim().is_empty() {
            flush(&mut listing, &mut f);
            continue;
        }
        let Some((key, value)) = line.split_once(" = ") else { continue };
        match key.trim() {
            "Path" => f.path = value.trim().to_string(),
            "Size" => f.size = value.trim().parse().unwrap_or(0),
            "Packed Size" => f.packed = value.trim().parse().unwrap_or(0),
            "Method" => f.method = value.trim().to_string(),
            "Folder" => f.folder = value.trim() == "+",
            _ => {}
        }
    }
    flush(&mut listing, &mut f);
    listing
}

/// An xz stream's bytes (one file or a TAR), bounded by
/// [`util::EXPAND_CAP`]: lzma-rs writes its output, so the cap is a sink
/// that refuses past it. Note the bound is on what the reader keeps:
/// lzma-rs buffers each block of its own before writing, so a crafted
/// single-block file can still cost memory up to its decoded size first.
fn unxz(b: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut sink = util::Capped::new(&mut out, util::EXPAND_CAP);
    lzma_rs::xz_decompress(&mut std::io::Cursor::new(b), &mut sink)
        .map_err(|e| if sink.exceeded() { util::too_big("xz", util::EXPAND_CAP) } else { format!("xz: {e}") })?;
    Ok(out)
}

/// A bzip2 stream's bytes, bounded by [`util::EXPAND_CAP`].
fn bunzip2(b: &[u8]) -> Result<Vec<u8>, String> {
    util::expand(bzip2_rs::DecoderReader::new(b), "bzip2")
}

/// A zstd frame's bytes, bounded by [`util::EXPAND_CAP`].
fn unzstd(b: &[u8]) -> Result<Vec<u8>, String> {
    let decoder = ruzstd::decoding::StreamingDecoder::new(b).map_err(|e| format!("zstd: {e}"))?;
    util::expand(decoder, "zstd")
}

/// A cpio archive's members: the `newc`/`crc` and `odc` text headers. The
/// first are kept to the member cap; the walk past it counts and sums the
/// rest, its names borrowed and never kept.
fn cpio_entries(b: &[u8]) -> Result<Listing, String> {
    let mut listing = Listing::default();
    let mut at = 0usize;
    while at + 6 <= b.len() {
        let magic = &b[at..at + 6];
        // A name trimmed of its trailing NULs, without keeping it: the
        // slice ends at the last byte that is not one.
        let name_of = |range: std::ops::Range<usize>| -> Cow<'_, str> {
            let raw = b.get(range).unwrap_or_default();
            let end = raw.iter().rposition(|c| *c != 0).map_or(0, |i| i + 1);
            String::from_utf8_lossy(&raw[..end])
        };
        let (name, size, hdr, pad, dir) = if magic == b"070701" || magic == b"070702" {
            let field = |i: usize| -> Option<usize> {
                let s = b.get(at + 6 + i * 8..at + 6 + i * 8 + 8)?;
                usize::from_str_radix(std::str::from_utf8(s).ok()?.trim(), 16).ok()
            };
            let mode = field(1).ok_or("a cpio header is cut")?;
            let size = field(6).ok_or("a cpio header is cut")?;
            let namesize = field(11).ok_or("a cpio header is cut")?;
            let name_at = at + 110;
            let name = name_of(name_at..name_at + namesize);
            let data = name_at + namesize;
            let hdr = (data + 3) & !3;
            (name, size, hdr, 4, mode & 0o170000 == 0o040000)
        } else if magic == b"070707" {
            let field = |at: usize, len: usize| -> Option<usize> {
                usize::from_str_radix(std::str::from_utf8(b.get(at..at + len)?).ok()?.trim(), 8).ok()
            };
            let mode = field(at + 18, 6).ok_or("a cpio header is cut")?;
            let namesize = field(at + 59, 6).ok_or("a cpio header is cut")?;
            let size = field(at + 65, 11).ok_or("a cpio header is cut")?;
            let name = name_of(at + 76..at + 76 + namesize);
            (name, size, at + 76 + namesize, 2, mode & 0o170000 == 0o040000)
        } else {
            return Err("not a cpio archive: the header is missing".into());
        };
        if name == "TRAILER!!!" {
            break;
        }
        if !name.is_empty() {
            let file = if dir { 0 } else { size as u64 };
            listing.members += 1;
            listing.size += file;
            listing.packed += size as u64;
            if listing.entries.len() < MEMBER_CAP {
                listing.entries.push(Entry {
                    name: name.into_owned(),
                    size: file,
                    packed: size as u64,
                    method: "cpio".into(),
                    note: if dir { "folder".into() } else { String::new() },
                });
            }
        }
        at = hdr + size;
        at = (at + pad - 1) & !(pad - 1);
    }
    Ok(listing)
}

/// An `ar` archive's members (`!<arch>`), and the `data.tar.*` many `.deb`
/// files hold. The first members are kept to the cap; the walk past it
/// still counts, sums and finds the data member — its names are borrowed,
/// never kept.
fn ar_entries(b: &[u8]) -> (Listing, Option<(String, Vec<u8>)>) {
    let mut listing = Listing::default();
    let mut data = None;
    if !b.starts_with(b"!<arch>\n") {
        return (listing, data);
    }
    let mut at = 8usize;
    while at + 60 <= b.len() {
        let h = &b[at..at + 60];
        if &h[58..60] != b"`\n" {
            break;
        }
        let head = String::from_utf8_lossy(&h[0..16]);
        let raw = head.trim();
        let Some(raw_size) = std::str::from_utf8(&h[48..58]).ok().and_then(|s| s.trim().parse::<usize>().ok()) else {
            break;
        };
        let body = &b[at + 60..(at + 60 + raw_size).min(b.len())];
        // GNU names end with `/` (or `/` for the symbol table); BSD's
        // `#1/<n>` puts the name at the body's start.
        let trimmed = raw.trim_end_matches('/');
        let (name, size) = match trimmed.strip_prefix("#1/") {
            Some(n) => {
                let n = n.parse::<usize>().unwrap_or(0);
                (String::from_utf8_lossy(&body[..n.min(body.len())]), raw_size.saturating_sub(n))
            }
            None => (Cow::Borrowed(trimmed), raw_size),
        };
        if name.starts_with("data.tar") {
            data = Some((name.to_string(), body.to_vec()));
        }
        if !name.is_empty() && name != "//" {
            listing.members += 1;
            listing.size += size as u64;
            listing.packed += size as u64;
            if listing.entries.len() < MEMBER_CAP {
                listing.entries.push(Entry {
                    name: name.into_owned(),
                    size: size as u64,
                    packed: size as u64,
                    method: "stored".into(),
                    note: String::new(),
                });
            }
        }
        at += 60 + raw_size + (raw_size & 1);
    }
    (listing, data)
}

const ISO_SECTOR: usize = 2048;

/// An ISO 9660 image's files, from its volume descriptor and directories
/// (Joliet's UTF-16 names when it has them). Only the parts read are
/// loaded: an image can be larger than memory.
fn iso_entries(path: &Path) -> Result<Vec<Entry>, String> {
    let pvd = read_at(path, 16 * ISO_SECTOR as u64, ISO_SECTOR)?;
    if pvd.len() < ISO_SECTOR || pvd[0] != 1 || &pvd[1..6] != b"CD001" {
        return Err("not an ISO 9660 image: its volume descriptor is missing".into());
    }
    let mut descriptor = pvd;
    let mut wide = false;
    for sector in 17..32u64 {
        let d = read_at(path, sector * ISO_SECTOR as u64, ISO_SECTOR)?;
        if d.is_empty() || d[0] == 255 {
            break;
        }
        if d[0] == 2 && d.get(88..91) == Some(b"%/E") {
            descriptor = d;
            wide = true;
            break;
        }
    }
    let root = descriptor.get(156..190).ok_or("the ISO's root directory is missing")?;
    let extent = u32::from_le_bytes([root[2], root[3], root[4], root[5]]);
    let size = u32::from_le_bytes([root[10], root[11], root[12], root[13]]);
    let mut out = Vec::new();
    walk_iso(path, extent, size, "", wide, 0, &mut out)?;
    Ok(out)
}

fn walk_iso(
    path: &Path,
    extent: u32,
    size: u32,
    prefix: &str,
    wide: bool,
    depth: usize,
    out: &mut Vec<Entry>,
) -> Result<(), String> {
    if depth > 4 || out.len() >= MEMBER_CAP {
        return Ok(());
    }
    let data = read_at(path, u64::from(extent) * ISO_SECTOR as u64, (size as usize).min(1 << 20))?;
    let mut at = 0usize;
    while at + 34 <= data.len() {
        let len = data[at] as usize;
        if len == 0 {
            at = (at / ISO_SECTOR + 1) * ISO_SECTOR;
            continue;
        }
        if at + len > data.len() {
            break;
        }
        let rec = &data[at..at + len];
        at += len;
        let name_len = rec[32] as usize;
        if 33 + name_len > rec.len() {
            continue;
        }
        let raw = &rec[33..33 + name_len];
        if raw == [0] || raw == [1] {
            continue;
        }
        let name = if wide { utf16be(raw) } else { String::from_utf8_lossy(raw).into_owned() };
        let name = name.trim_matches('\u{0}').trim_end_matches(";1").to_string();
        let extent = u32::from_le_bytes([rec[2], rec[3], rec[4], rec[5]]);
        let size = u32::from_le_bytes([rec[10], rec[11], rec[12], rec[13]]);
        let dir = rec[25] & 0x02 != 0;
        let full = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        out.push(Entry {
            name: full.clone(),
            size: if dir { 0 } else { u64::from(size) },
            packed: 0,
            method: "ISO 9660".into(),
            note: if dir { "folder".into() } else { String::new() },
        });
        if dir {
            walk_iso(path, extent, size, &full, wide, depth + 1, out)?;
        }
    }
    Ok(())
}

fn read_at(path: &Path, offset: u64, len: usize) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    f.seek(SeekFrom::Start(offset)).map_err(|e| format!("cannot seek {}: {e}", path.display()))?;
    let mut buf = vec![0u8; len];
    let mut got = 0usize;
    while got < len {
        match f.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        }
    }
    buf.truncate(got);
    Ok(buf)
}

fn utf16be(raw: &[u8]) -> String {
    let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn temp(name: &str, bytes: &[u8]) -> crate::scratch::File {
        crate::scratch::file(name, bytes)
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

    /// A listing stops at the row cap the schema promises: the true
    /// member count is said, only the first are listed, and the note
    /// says there was more.
    #[test]
    fn a_huge_listing_stops_at_the_row_cap() {
        let n = crate::schema::ROW_CAP + 1;
        let mut t = vec![0u8; n * 512];
        for i in 0..n {
            let name = format!("f{i}");
            t[i * 512..i * 512 + name.len()].copy_from_slice(name.as_bytes());
        }
        let p = temp("many.tar", &t);
        let doc = read(&p, Some("tar")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!(entries.len(), crate::schema::ROW_CAP, "only the first are listed");
        assert_eq!(doc.meta.iter().find(|m| m.k == "members").unwrap().v, n.to_string(), "the true count");
        assert!(doc.notes.iter().any(|m| m.contains("only the first are shown")), "{:?}", doc.notes);
    }

    /// A ZIP past the member cap: the walk never kept more than the cap,
    /// the listing stops there, and the count and the note are true.
    #[test]
    fn a_huge_zip_listing_stops_at_the_member_cap() {
        let n = crate::schema::MEMBER_CAP + 5;
        let zip = zip::tests::stored_zips(n);
        let p = temp("huge.zip", &zip);
        let doc = read(&p, Some("zip")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!(entries.len(), crate::schema::MEMBER_CAP, "only the first are listed");
        assert_eq!(doc.meta.iter().find(|m| m.k == "members").unwrap().v, n.to_string(), "the true count");
        assert!(doc.notes.iter().any(|m| m.contains("only the first are shown")), "{:?}", doc.notes);
    }

    /// An `ar` past the member cap: kept to the cap, counted truly.
    #[test]
    fn an_ar_past_the_member_cap_stops_keeping() {
        let n = crate::schema::MEMBER_CAP + 3;
        let mut b = b"!<arch>\n".to_vec();
        for i in 0..n {
            let name = format!("m{i}/");
            b.extend_from_slice(format!("{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", name, 0, 0, 0, "100644", 0).as_bytes());
        }
        let p = temp("many.a", &b);
        let doc = read(&p, Some("ar")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!(entries.len(), crate::schema::MEMBER_CAP, "only the first are listed");
        assert_eq!(doc.meta.iter().find(|m| m.k == "members").unwrap().v, n.to_string(), "the true count");
        assert!(doc.notes.iter().any(|m| m.contains("only the first are shown")), "{:?}", doc.notes);
    }

    /// A cpio past the member cap: the walk counts the rest (its names
    /// borrowed, never kept) and says the true count.
    #[test]
    fn a_huge_cpio_listing_counts_past_the_cap() {
        let n = crate::schema::MEMBER_CAP + 7;
        let mut b = Vec::new();
        for i in 0..n {
            b.extend_from_slice(&cpio_newc(&format!("c{i}"), b""));
        }
        let p = temp("many.cpio", &b);
        let doc = read(&p, Some("cpio")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!(entries.len(), crate::schema::MEMBER_CAP, "only the first are listed");
        assert_eq!(doc.meta.iter().find(|m| m.k == "members").unwrap().v, n.to_string(), "the true count");
        assert!(doc.notes.iter().any(|m| m.contains("only the first are shown")), "{:?}", doc.notes);
    }

    #[test]
    fn an_unknown_compression_says_so_rather_than_fail() {
        let p = temp("a.7z", b"7z\xbc\xaf\x27\x1cand then bytes");
        let doc = read(&p, Some("sevenz")).unwrap();
        assert!(matches!(doc.body, Body::Unsupported { .. }));
    }

    #[test]
    fn an_xz_stream_opens_and_names_its_member() {
        let mut compressed = Vec::new();
        lzma_rs::xz_compress(&mut std::io::Cursor::new(b"hello"), &mut compressed).unwrap();
        let p = temp("a.xz", &compressed);
        let doc = read(&p, Some("xz")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("a", 5));
    }

    #[test]
    fn a_zstd_stream_opens_and_names_its_member() {
        let compressed = ruzstd::encoding::compress_to_vec(&b"hello"[..], ruzstd::encoding::CompressionLevel::Fastest);
        let p = temp("a.zst", &compressed);
        let doc = read(&p, Some("zstd")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("a", 5));
    }

    #[test]
    fn a_7z_listing_reads_its_entry_blocks() {
        let text = "7-Zip\n\n--\nPath = t.7z\nType = 7z\n\n----------\n\
                    Path = one.txt\nSize = 6\nPacked Size = 16\nMethod = LZMA2:12\n\n\
                    Path = dir\nSize = 0\nPacked Size = \nFolder = +\n";
        let listing = seven_list(text);
        assert_eq!(listing.entries.len(), 2);
        assert_eq!(listing.members, 2);
        assert_eq!(
            (listing.entries[0].name.as_str(), listing.entries[0].size, listing.entries[0].method.as_str()),
            ("one.txt", 6, "LZMA2:12")
        );
        assert!(listing.entries[1].name == "dir" && listing.entries[1].method == "folder");
    }

    fn cpio_newc(name: &str, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"070701");
        let fields = [1, 0o100644, 0, 0, 1, 0, data.len() as u32, 0, 0, 0, 0, name.len() as u32 + 1, 0];
        for f in fields {
            out.extend_from_slice(format!("{f:08x}").as_bytes());
        }
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out.extend_from_slice(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out
    }

    #[test]
    fn a_cpio_lists_its_files() {
        let p = temp("a.cpio", &cpio_newc("docs/a.txt", b"hello"));
        let doc = read(&p, Some("cpio")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("docs/a.txt", 5));
    }

    #[test]
    fn an_ar_lists_its_members() {
        let mut b = b"!<arch>\n".to_vec();
        let data = b"hi";
        b.extend_from_slice(
            format!("{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", "a.txt/", 0, 0, 0, "100644", data.len()).as_bytes(),
        );
        b.extend_from_slice(data);
        b.push(b'\n');
        let p = temp("a.a", &b);
        let doc = read(&p, Some("ar")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("a.txt", 2));
    }

    #[test]
    fn an_iso_9660_image_lists_its_root() {
        const S: usize = ISO_SECTOR;
        let mut img = vec![0u8; 20 * S];
        // Primary volume descriptor at sector 16.
        img[16 * S] = 1;
        img[16 * S + 1..16 * S + 6].copy_from_slice(b"CD001");
        img[16 * S + 6] = 1;
        let mut root = vec![0u8; 34];
        root[0] = 34;
        root[2..6].copy_from_slice(&18u32.to_le_bytes());
        root[10..14].copy_from_slice(&(S as u32).to_le_bytes());
        root[25] = 2;
        root[32] = 1;
        root[33] = 0;
        img[16 * S + 156..16 * S + 190].copy_from_slice(&root);
        // The root directory at sector 18: one file record.
        let name = b"HELLO.TXT;1";
        let len = 33 + name.len() + usize::from(name.len() % 2 == 0);
        let d = 18 * S;
        img[d] = len as u8;
        img[d + 2..d + 6].copy_from_slice(&19u32.to_le_bytes());
        img[d + 10..d + 14].copy_from_slice(&5u32.to_le_bytes());
        img[d + 25] = 0;
        img[d + 32] = name.len() as u8;
        img[d + 33..d + 33 + name.len()].copy_from_slice(name);
        img[19 * S..19 * S + 5].copy_from_slice(b"hello");
        let p = temp("a.iso", &img);
        let doc = read(&p, Some("iso")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("HELLO.TXT", 5));
    }
}
