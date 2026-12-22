//! How the `bin` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length. Each domain's
//! signatures live beside its reader (`firmware.rs`, `crash.rs`, …).

use super::Hit;
use crate::{bytecode, crash, firmware, objfile, osart};

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB).
pub fn magic(head: &[u8]) -> Option<Hit> {
    firmware::magic(head)
        .or_else(|| crash::magic(head))
        .or_else(|| osart::magic(head))
        .or_else(|| bytecode::magic(head))
        .or_else(|| objfile::magic(head))
        .or_else(|| crate::gitfmt::magic(head))
        .or_else(|| crate::icc::magic(head))
        .or_else(|| crate::terminfo::magic(head))
        .or_else(|| crate::gvdb::magic(head))
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    // `CAFEBABE` opens a Java class and a universal Mach-O: a class's
    // version is 45 or more, a universal binary's count of architectures,
    // in the same four bytes, a handful.
    if id == "class" && crate::binkit::be(head, 4, 4).is_some_and(|n| (1..40).contains(&n)) {
        return Some(("macho", "Mach-O universal binary header"));
    }
    objfile::refine(id, head)
        .or_else(|| firmware::refine(id, head))
        .or_else(|| crash::refine(id, head))
        .or_else(|| osart::refine(id, head))
        .or_else(|| bytecode::refine(id, head))
        .or_else(|| crate::gitfmt::refine(id, head))
}

/// A ZIP the core could not name: its members' names, and its
/// `mimetype` member's first bytes (empty when it has none).
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    firmware::text(text).or_else(|| crash::text(text)).or_else(|| osart::text(text)).or_else(|| bytecode::text(text))
}
