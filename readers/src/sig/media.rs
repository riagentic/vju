//! How the `media` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length. Each module of the
//! pack knows its own formats' signatures; this asks them in turn.

use super::Hit;
use crate::{chiptune, film, playlist, score, sound, sub, tracker};

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB).
pub fn magic(head: &[u8]) -> Option<Hit> {
    sound::magic(head)
        .or_else(|| film::magic(head))
        .or_else(|| tracker::magic(head))
        .or_else(|| chiptune::magic(head))
        .or_else(|| sub::magic(head))
        .or_else(|| playlist::magic(head))
        .or_else(|| score::magic(head))
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    sound::refine(id, head)
        .or_else(|| film::refine(id, head))
        .or_else(|| tracker::refine(id, head))
        .or_else(|| chiptune::refine(id, head))
        .or_else(|| sub::refine(id, head))
        .or_else(|| playlist::refine(id, head))
        .or_else(|| score::refine(id, head))
}

/// A ZIP the core could not name: its members' names, and its
/// `mimetype` member's first bytes (empty when it has none).
pub fn zip(names: &[&str], mimetype: &[u8]) -> Option<Hit> {
    score::zip(names, mimetype)
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    sub::text(text).or_else(|| playlist::text(text)).or_else(|| score::text(text)).or_else(|| sound::text(text))
}
