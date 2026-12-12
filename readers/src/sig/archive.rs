//! How the `archive` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length.

use super::Hit;
use crate::{disk, fsimg, optical, wrap};

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB). A filesystem's boot sector is asked before a partition
/// table: both end in `55 AA`.
pub fn magic(head: &[u8]) -> Option<Hit> {
    stream(head)
        .or_else(|| optical::magic(head))
        .or_else(|| fsimg::magic(head))
        .or_else(|| disk::magic(head))
        .or_else(|| lha(head))
        .or_else(|| crate::bundle::magic(head))
        .or_else(|| wrap::magic(head))
}

/// An LHA archive: its first header's method id (`-lh5-`, `-lzs-`) and a
/// header level that exists.
fn lha(m: &[u8]) -> Option<Hit> {
    let id = m.get(2..7)?;
    let sane = id[0] == b'-'
        && id[1] == b'l'
        && matches!(id[2], b'h' | b'z')
        && id[3].is_ascii_alphanumeric()
        && id[4] == b'-';
    (sane && *m.get(20)? <= 3).then_some(("lzh", "LHA method id"))
}

/// The compressors' and packages' own signatures.
fn stream(m: &[u8]) -> Option<Hit> {
    const SIGS: &[(&[u8], &str, &str)] = &[
        (b"LZIP\x01", "lzip", "lzip header"),
        (b"\x89LZO\x00\x0d\x0a\x1a\x0a", "lzop", "lzop header"),
        (b"\xff\x06\x00\x00sNaPpY", "snappy", "Snappy stream identifier"),
        (b"\x02\x21\x4c\x18", "lz4", "LZ4 legacy header"),
        (b"\x1f\x1e", "compress", "pack header"),
        (b"BZ3v1", "bzip3", "bzip3 header"),
        (b"LRZI", "lrzip", "lrzip header"),
        (b"RZIP", "rzip", "rzip header"),
        (b"zPQ", "zpaq", "ZPAQ block header"),
        (b"\x37\x6b\x53\x74\xa0\x31\x83\xd3\x8c\xb2\x28\xb0\xd3zPQ", "zpaq", "ZPAQ block tag"),
        (b"SZDD\x88\xf0\x27\x33", "szdd", "SZDD header"),
        (b"JM\x01\x00PK\x03\x04", "jmod", "Java module header"),
    ];
    if let Some((_, id, why)) = SIGS.iter().find(|(sig, ..)| m.starts_with(sig)) {
        // Two bytes are thin: a pack stream's tree depth is 1 to 24.
        return (*id != "compress" || matches!(m.get(6), Some(1..=24))).then_some((*id, *why));
    }
    // zlib: a deflate method byte and a check that divides by 31 are two
    // bytes of signature; the stream must also start to inflate.
    if let [0x78, flg, ..] = m
        && (0x7800 + u32::from(*flg)).is_multiple_of(31)
        && flg & 0x20 == 0
        && m.len() > 8
    {
        use std::io::Read as _;
        let mut first = [0u8; 64];
        let take = &m[..m.len().min(4096)];
        if matches!(flate2::read::ZlibDecoder::new(take).read(&mut first), Ok(n) if n > 0) {
            return Some(("zlib", "zlib header, and it inflates"));
        }
    }
    None
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        // A self-extracting ZIP: a program, then the archive. A local
        // header in the head — its version, method and name all sane —
        // says so; the reader then shows the members and names the stub.
        "exe" | "elf" if sfx_zip(head) => Some(("zip", "a ZIP behind a program: self-extracting")),
        "exe" if crate::oldarc::arj_start(head).is_some() => {
            Some(("arj", "an ARJ archive behind a program: self-extracting"))
        }
        // A dictzip is a gzip whose extra field holds a table of chunks.
        "gzip" if head.get(3).is_some_and(|f| f & 4 != 0) && head.get(12..14) == Some(b"RA") => {
            Some(("dictzip", "gzip header with a dictzip table"))
        }
        _ => wrap::refine(id, head),
    }
}

/// A ZIP the core could not name: its members' names, and its
/// `mimetype` member's first bytes (empty when it has none).
pub fn zip(names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    let has = |name: &str| names.contains(&name);
    let any = |test: &dyn Fn(&str) -> bool| names.iter().any(|n| test(n));
    if has("BundleConfig.pb") {
        Some(("apk", "an Android app bundle's members"))
    } else if has("AppxManifest.xml") || has("AppxMetadata/AppxBundleManifest.xml") || has("AppxBlockMap.xml") {
        Some(("appx", "a Windows app package's members"))
    } else if has("datapackage.json") && any(&|n| n.starts_with("archive/") || n.starts_with("indexes/")) {
        Some(("wacz", "a web archive collection's members"))
    } else if has("metadata.json") && any(&|n| n.starts_with("info-") && n.contains(".tar.")) {
        Some(("conda", "a conda package's members"))
    } else if any(&|n| n.starts_with("EGG-INFO/")) {
        Some(("egg", "a Python egg's members"))
    } else if has("manifest.json") && any(&|n| n.ends_with(".apk")) {
        Some(("xapk", "a manifest and the APKs it lists"))
    } else {
        None
    }
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    wrap::text(text)
}

/// Whether a program's head holds a ZIP local header that reads as one:
/// a version a ZIP writer writes, a method that exists, a printable name.
fn sfx_zip(head: &[u8]) -> bool {
    let mut at = 0x200usize;
    while let Some(found) = head.get(at..).and_then(|rest| rest.windows(4).position(|w| w == b"PK\x03\x04")) {
        at += found;
        if let Some(h) = head.get(at..at + 30) {
            let (version, method) = (u16::from_le_bytes([h[4], h[5]]), u16::from_le_bytes([h[8], h[9]]));
            let name_len = usize::from(u16::from_le_bytes([h[26], h[27]]));
            let name = head.get(at + 30..at + 30 + name_len).unwrap_or_default();
            if (10..=63).contains(&version)
                && matches!(method, 0 | 8 | 9 | 12 | 14 | 93 | 95 | 98 | 99)
                && !name.is_empty()
                && name.iter().all(|c| *c >= 0x20 && *c != 0x7f)
            {
                return true;
            }
        }
        at += 4;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_compressors_are_told_by_their_first_bytes() {
        for (bytes, id) in [
            (&b"LZIP\x01\x0c"[..], "lzip"),
            (b"\x89LZO\x00\x0d\x0a\x1a\x0a\x10\x40", "lzop"),
            (b"\xff\x06\x00\x00sNaPpY\x01", "snappy"),
            (b"\x02\x21\x4c\x18\x05\x00\x00\x00", "lz4"),
            (b"\x1f\x1e\x00\x00\x00\x37\x07", "compress"),
            (b"BZ3v1\x00\x00\x10\x00", "bzip3"),
            (b"LRZI\x00\x06", "lrzip"),
            (b"RZIP\x02\x01", "rzip"),
            (b"zPQ\x02\x01", "zpaq"),
            (b"SZDD\x88\xf0\x27\x33A", "szdd"),
            (b"JM\x01\x00PK\x03\x04", "jmod"),
        ] {
            assert_eq!(magic(bytes).map(|(id, _)| id), Some(id), "{bytes:?}");
        }
        // A pack tree deeper than a code can be is no pack stream.
        assert!(magic(b"\x1f\x1e\x00\x00\x00\x37\x63").is_none());
        // Two zlib-looking bytes that do not inflate are not zlib.
        assert!(magic(b"\x78\x9c\xff\xff\xff\xff\xff\xff\xff\xff").is_none());
        let z = b"\x78\x9c\xcb\x48\xcd\xc9\xc9\x07\x00\x06\x2c\x02\x15";
        assert_eq!(magic(z).map(|(id, _)| id), Some("zlib"));
    }

    /// A ZIP is told from its members when the core did not name it, and
    /// a program with a ZIP behind it is the ZIP.
    #[test]
    fn packages_and_self_extractors_are_told_by_what_they_hold() {
        assert_eq!(zip(&["BundleConfig.pb", "base/manifest/AndroidManifest.xml"], b"").unwrap().0, "apk");
        assert_eq!(zip(&["AppxManifest.xml"], b"").unwrap().0, "appx");
        assert_eq!(zip(&["datapackage.json", "archive/data.warc.gz"], b"").unwrap().0, "wacz");
        assert_eq!(zip(&["metadata.json", "info-x-1.0-0.tar.zst"], b"").unwrap().0, "conda");
        assert_eq!(zip(&["EGG-INFO/PKG-INFO"], b"").unwrap().0, "egg");
        assert_eq!(zip(&["manifest.json", "base.apk"], b"").unwrap().0, "xapk");
        assert!(zip(&["a.txt"], b"").is_none());
        let mut exe = vec![0u8; 0x400];
        exe[..2].copy_from_slice(b"MZ");
        assert!(refine("exe", &exe).is_none());
        exe.extend_from_slice(b"PK\x03\x04\x14\x00\x00\x00\x08\x00");
        exe.extend_from_slice(&[0; 16]);
        exe.extend_from_slice(b"\x05\x00\x00\x00a.txt");
        assert_eq!(refine("exe", &exe).unwrap().0, "zip");
        let gz = b"\x1f\x8b\x08\x04\0\0\0\0\0\x03\x0a\x00RA\x06\x00";
        assert_eq!(refine("gzip", gz).unwrap().0, "dictzip");
    }
}
