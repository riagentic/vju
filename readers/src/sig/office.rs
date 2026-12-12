//! How the `office` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length. Each reader keeps
//! its own formats' signatures beside its parsing; this asks them in turn.

use super::Hit;
use crate::{ebook, ebook_mobi, office_more, office_odf, office_ooxml, office_rtf, office_xlsb, office_xml};

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB).
pub fn magic(head: &[u8]) -> Option<Hit> {
    None.or_else(|| crate::metafile::magic(head))
        .or_else(|| office_ooxml::magic(head))
        .or_else(|| office_odf::magic(head))
        .or_else(|| office_rtf::magic(head))
        .or_else(|| office_xlsb::magic(head))
        .or_else(|| office_xml::magic(head))
        .or_else(|| office_more::magic(head))
        .or_else(|| ebook::magic(head))
        .or_else(|| ebook_mobi::magic(head))
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    None.or_else(|| crate::metafile::refine(id, head))
        .or_else(|| office_ooxml::refine(id, head))
        .or_else(|| office_odf::refine(id, head))
        .or_else(|| office_rtf::refine(id, head))
        .or_else(|| office_xlsb::refine(id, head))
        .or_else(|| office_xml::refine(id, head))
        .or_else(|| office_more::refine(id, head))
        .or_else(|| ebook::refine(id, head))
        .or_else(|| ebook_mobi::refine(id, head))
}

/// A ZIP the core could not name: its members' names, and its
/// `mimetype` member's first bytes (empty when it has none).
pub fn zip(names: &[&str], mimetype: &[u8]) -> Option<Hit> {
    None.or_else(|| office_ooxml::zip(names, mimetype))
        .or_else(|| office_odf::zip(names, mimetype))
        .or_else(|| office_rtf::zip(names, mimetype))
        .or_else(|| office_xlsb::zip(names, mimetype))
        .or_else(|| crate::office_xps::zip(names, mimetype))
        .or_else(|| office_xml::zip(names, mimetype))
        .or_else(|| office_more::zip(names, mimetype))
        .or_else(|| ebook::zip(names, mimetype))
        .or_else(|| ebook_mobi::zip(names, mimetype))
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    None.or_else(|| office_ooxml::text(text))
        .or_else(|| office_odf::text(text))
        .or_else(|| office_rtf::text(text))
        .or_else(|| office_xlsb::text(text))
        .or_else(|| office_xml::text(text))
        .or_else(|| office_more::text(text))
        .or_else(|| ebook::text(text))
        .or_else(|| ebook_mobi::text(text))
}
