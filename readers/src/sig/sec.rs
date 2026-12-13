//! How the `sec` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length.
//!
//! The pack is two domains in five modules, each asked in turn through
//! its own `sig_*` functions — the narrowest signatures first, the DER
//! shapes (which only say "an ASN.1 sequence") last.

use super::Hit;
use crate::{bitmapfont, cert, font, sec_keys, sec_vault};

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB).
pub fn magic(head: &[u8]) -> Option<Hit> {
    bitmapfont::sig_magic(head)
        .or_else(|| font::sig_magic(head))
        .or_else(|| sec_keys::sig_magic(head))
        .or_else(|| sec_vault::sig_magic(head))
        .or_else(|| cert::sig_magic(head))
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    bitmapfont::sig_refine(id, head)
        .or_else(|| font::sig_refine(id, head))
        .or_else(|| sec_keys::sig_refine(id, head))
        .or_else(|| sec_vault::sig_refine(id, head))
        .or_else(|| cert::sig_refine(id, head))
}

/// A ZIP the core could not name: none of this pack's formats is one.
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    sec_keys::sig_text(text)
        .or_else(|| sec_vault::sig_text(text))
        .or_else(|| bitmapfont::sig_text(text))
        .or_else(|| font::sig_text(text))
        .or_else(|| cert::sig_text(text))
}
