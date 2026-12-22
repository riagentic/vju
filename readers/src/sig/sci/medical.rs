//! How the formats of `medical.rs` are told from their content. DICOM
//! is told by the core (its preamble).

use super::{Hit, starts};
use crate::plot::rd;

/// By signature: the file's first bytes.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if starts(head, 0, b"NRRD000") {
        return Some(("nrrd", "NRRD magic"));
    }
    // A MetaImage with its voxels after its header is no text file.
    if starts(head, 0, b"ObjectType") || starts(head, 0, b"NDims") {
        return metaimage(&String::from_utf8_lossy(&head[..head.len().min(4096)]));
    }
    if starts(head, 0, b"mrtrix tracks") {
        return Some(("tck", "MRtrix tracks header"));
    }
    // TrackVis: its name, and its header's size at the header's end.
    if starts(head, 0, b"TRACK\0")
        && (rd::u32(head, 996, true) == Some(1000) || rd::u32(head, 996, false) == Some(1000))
    {
        return Some(("trk", "TrackVis header"));
    }
    // FreeSurfer MGH: version 1, three sizes and a frame count that fit
    // in 16 bits, a known type, a flag that is 0 or 1 — big-endian.
    let be = |i: usize| rd::u32(head, 4 * i, false);
    if be(0) == Some(1)
        && (1..=4).all(|i| be(i).is_some_and(|n| (1..=65_535).contains(&n)))
        && be(5).is_some_and(|t| matches!(t, 0 | 1 | 3 | 4))
        && rd::u16(head, 28, false).is_some_and(|f| f <= 1)
        && head.len() >= 284
    {
        return Some(("mgh", "FreeSurfer MGH header"));
    }
    if starts(head, 0, b"\xffBIOSEMI") {
        return Some(("bdf", "BioSemi header"));
    }
    // EDF: version `0`, then the header's size as text: 256 bytes and
    // 256 a signal.
    let text = |at: usize, n: usize| rd::bytes(head, at, n).and_then(|v| std::str::from_utf8(v).ok()).map(str::trim);
    if starts(head, 0, b"0       ")
        && let (Some(Ok(size)), Some(Ok(signals))) =
            (text(184, 8).map(str::parse::<usize>), text(252, 4).map(str::parse::<usize>))
        && signals > 0
        && size == 256 + 256 * signals
    {
        return Some(("edf", "EDF header: its size matches its signals"));
    }
    // NIfTI: the header's size first, its magic at the header's end.
    let size = |le: bool| rd::u32(head, 0, le);
    if (size(true) == Some(348) || size(false) == Some(348)) && head.len() >= 348 {
        return match &head[344..348] {
            b"n+1\0" | b"ni1\0" => Some(("nifti", "NIfTI-1 header")),
            // Analyze 7.5: the same size, a regular header, sane axes.
            _ => {
                let le = size(true) == Some(348);
                let dims = rd::u16(head, 40, le)?;
                let sane = (1..=7).contains(&dims)
                    && (1..=dims as usize)
                        .all(|i| rd::u16(head, 40 + 2 * i, le).is_some_and(|n| (1..=32_767).contains(&n)));
                let typed = rd::u16(head, 70, le).is_some_and(|t| matches!(t, 1 | 2 | 4 | 8 | 16 | 32 | 64 | 128));
                (sane && typed && head[38] == b'r').then_some(("analyze", "Analyze 7.5 header"))
            }
        };
    }
    if (size(true) == Some(540) || size(false) == Some(540)) && matches!(head.get(4..8), Some(b"n+2\0" | b"ni2\0")) {
        return Some(("nifti", "NIfTI-2 header"));
    }
    None
}

/// An XML document, by its root element's local name.
pub fn xml(root: &str, _text: &str) -> Option<Hit> {
    (root == "GIFTI").then_some(("gifti", "a GIFTI root element"))
}

/// A JSON document's first 64 KB.
pub fn json(_text: &str) -> Option<Hit> {
    None
}

/// A ZIP, by its members' names.
pub fn zip(_names: &[&str]) -> Option<Hit> {
    None
}

/// Plain text (its first 64 KB, leading white space trimmed). `true`
/// marks a weak lead, one a named text format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    if text.starts_with("# === DATA DESCRIPTION FILE") {
        return Some((("parrec", "Philips data description header"), false));
    }
    if text.starts_with("mrtrix tracks") {
        return Some((("tck", "MRtrix tracks header"), false));
    }
    // AFNI: attributes of a type, a name and a count.
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    if let (Some(a), Some(b), Some(c)) = (lines.next(), lines.next(), lines.next())
        && a.starts_with("type")
        && a.ends_with("-attribute")
        && b.starts_with("name")
        && c.starts_with("count")
    {
        return Some((("afni", "AFNI attributes: type, name, count"), false));
    }
    if text.starts_with("NRRD000") {
        return Some((("nrrd", "NRRD magic"), false));
    }
    metaimage(text).map(|hit| (hit, false))
}

/// MetaImage: `key = value` lines that say the object and its axes.
fn metaimage(text: &str) -> Option<Hit> {
    let keys: Vec<&str> = text.lines().take(40).filter_map(|l| l.split_once('=')).map(|(k, _)| k.trim()).collect();
    let has = |k: &str| keys.contains(&k);
    (has("NDims") && has("DimSize") && has("ElementType") && has("ElementDataFile"))
        .then_some(("metaimage", "MetaImage header: NDims, DimSize, ElementType, ElementDataFile"))
}
