//! How the formats of `astro.rs` are told from their content.

use super::{Hit, starts};
use crate::plot::rd;

/// By signature: the file's first bytes.
pub fn magic(head: &[u8]) -> Option<Hit> {
    // FITS: its first card says the file conforms.
    if starts(head, 0, b"SIMPLE  =")
        && head.get(9..30).is_some_and(|v| v.iter().all(|c| matches!(c, b' ' | b'T' | b'F')))
    {
        return Some(("fits", "FITS primary header"));
    }
    // ROOT: its name, then a version of five to seven digits.
    if starts(head, 0, b"root") && rd::u32(head, 4, false).is_some_and(|v| (30_000..2_000_000).contains(&v)) {
        return Some(("root", "ROOT file header"));
    }
    None
}

/// An XML document, by its root element's local name.
pub fn xml(root: &str, _text: &str) -> Option<Hit> {
    (root == "VOTABLE").then_some(("votable", "a VOTABLE root element"))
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
    if text.starts_with("# %ECSV ") {
        return Some((("ecsv", "its %ECSV line"), false));
    }
    // Orbital elements: a line `1 …` and a line `2 …` of 69 columns
    // whose last digits are their checksums, among the first lines.
    let lines: Vec<&str> = text.lines().take(6).map(str::trim_end).collect();
    let element = |l: &str, n: char| {
        l.len() == 69 && l.starts_with(n) && l.as_bytes()[1] == b' ' && crate::astro::tle_checksum(l)
    };
    lines
        .windows(2)
        .any(|w| element(w[0], '1') && element(w[1], '2'))
        .then_some((("tle", "two-line elements with their checksums"), false))
}
