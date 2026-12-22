//! How the `data` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length. Each of the pack's
//! modules knows its own formats' signatures; this asks them in turn.

use super::Hit;
use crate::{arrow, columnar, conf, hdf5, kinds, matfile, mlmodel, netcdf, onnx, orc, rdata, sas, serial, spss, stata, stats, table};

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB).
pub fn magic(head: &[u8]) -> Option<Hit> {
    None.or_else(|| serial::magic(head))
        .or_else(|| columnar::magic(head))
        .or_else(|| stats::magic(head))
        .or_else(|| mlmodel::magic(head))
        .or_else(|| kinds::magic(head))
        .or_else(|| hdf5::magic(head))
        .or_else(|| netcdf::magic(head))
        .or_else(|| arrow::magic(head))
        .or_else(|| orc::magic(head))
        .or_else(|| matfile::magic(head))
        .or_else(|| spss::magic(head))
        .or_else(|| stata::magic(head))
        .or_else(|| sas::magic(head))
        .or_else(|| rdata::magic(head))
        .or_else(|| onnx::magic(head))
        .or_else(|| conf::magic(head))
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    None.or_else(|| kinds::refine(id, head))
        .or_else(|| serial::refine(id, head))
        .or_else(|| conf::refine(id, head))
        .or_else(|| stats::refine(id, head))
        .or_else(|| columnar::refine(id, head))
        .or_else(|| mlmodel::refine(id, head))
        .or_else(|| netcdf::refine(id, head))
        .or_else(|| rdata::refine(id, head))
        .or_else(|| table::refine(id, head))
}

/// A ZIP the core could not name: its members' names, and its
/// `mimetype` member's first bytes (empty when it has none).
pub fn zip(names: &[&str], mimetype: &[u8]) -> Option<Hit> {
    None.or_else(|| mlmodel::zip(names, mimetype))
        .or_else(|| columnar::zip(names, mimetype))
        .or_else(|| serial::zip(names, mimetype))
        .or_else(|| conf::zip(names, mimetype))
        .or_else(|| kinds::zip(names, mimetype))
        .or_else(|| stats::zip(names, mimetype))
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    None.or_else(|| kinds::text(text))
        .or_else(|| conf::text(text))
        .or_else(|| serial::text(text))
        .or_else(|| stats::text(text))
        .or_else(|| columnar::text(text))
        .or_else(|| mlmodel::text(text))
}
