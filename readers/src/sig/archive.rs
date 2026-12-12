//! How the `archive` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length.

#[allow(unused_imports)]
use super::Hit;

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB).
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows.
pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// A ZIP the core could not name: its members' names, and its
/// `mimetype` member's first bytes (empty when it has none).
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}
