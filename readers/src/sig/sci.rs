//! How the `sci` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length.
//!
//! The formats' own tests live beside their readers, one file per
//! reader module (`sci/bio.rs` knows what `bio.rs` reads). This file
//! asks them in order, and does what they share: an XML document is
//! named by its root element, a gzipped file by what it holds.

use super::Hit;

mod astro;
mod bio;
mod chem;
mod geo_bin;
mod geo_vec;
mod medical;

/// Whether `head` holds `sig` at `at`.
pub(crate) fn starts(head: &[u8], at: usize, sig: &[u8]) -> bool {
    at.checked_add(sig.len()).and_then(|end| head.get(at..end)) == Some(sig)
}

/// A module's answer, kept when the registry holds the format it
/// names: a module may know more formats than have a reader yet.
trait Registered: Sized {
    fn id(&self) -> &'static str;

    fn registered(self) -> Option<Self> {
        crate::registry::by_id(self.id()).is_some().then_some(self)
    }
}

impl Registered for Hit {
    fn id(&self) -> &'static str {
        self.0
    }
}

impl Registered for (Hit, bool) {
    fn id(&self) -> &'static str {
        self.0.0
    }
}

/// The first module that answers with a format the registry holds.
macro_rules! ask {
    ($f:ident($($arg:expr),*)) => {
        None.or_else(|| bio::$f($($arg),*).and_then(Registered::registered))
            .or_else(|| chem::$f($($arg),*).and_then(Registered::registered))
            .or_else(|| geo_vec::$f($($arg),*).and_then(Registered::registered))
            .or_else(|| geo_bin::$f($($arg),*).and_then(Registered::registered))
            .or_else(|| astro::$f($($arg),*).and_then(Registered::registered))
            .or_else(|| medical::$f($($arg),*).and_then(Registered::registered))
    };
}

/// The head's first 64 KB as text, a byte order mark and leading white
/// space dropped.
fn lead(head: &[u8]) -> std::borrow::Cow<'_, str> {
    let head = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    match String::from_utf8_lossy(&head[..head.len().min(64 * 1024)]) {
        std::borrow::Cow::Borrowed(s) => std::borrow::Cow::Borrowed(s.trim_start()),
        std::borrow::Cow::Owned(s) => std::borrow::Cow::Owned(s.trim_start().to_string()),
    }
}

/// An XML document's kind, by its root element.
fn xml(text: &str) -> Option<Hit> {
    let (root, _) = crate::scixml::root(text)?;
    ask!(xml(root, text))
}

/// A text's kind by a strong lead: its root element, its JSON keys, or
/// its own first lines.
fn strong(text: &str) -> Option<Hit> {
    match text.as_bytes().first()? {
        b'<' => xml(text),
        b'{' | b'[' => ask!(json(text)),
        _ => None,
    }
    .or_else(|| ask!(text(text)).filter(|(_, weak)| !weak).map(|(hit, _)| hit))
}

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB).
pub fn magic(head: &[u8]) -> Option<Hit> {
    ask!(magic(head))
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "xml" => xml(&lead(head)),
        "json" => ask!(json(&lead(head))),
        // Rows that agree on their commas or tabs are a table to the
        // core; a file led by a byte order mark is plain text to it.
        "csv" | "tsv" | "txt" => strong(&lead(head)),
        // Four letters are a thin signature: a molecule named caffeine
        // opens as a Core Audio file does. Text is no sound.
        "caf" if crate::detect::is_text(head) => strong(&lead(head)),
        // A DICOM file may open with a TIFF header in its preamble: it
        // is the DICOM its name and its elements say.
        "tiff" if starts(head, 128, b"DICM") => Some(("dcm", "DICOM preamble behind a TIFF header")),
        // A gzipped file is what it holds: a NIfTI volume, a run of reads.
        "gzip" => {
            let (inner, _) = crate::sci::gunzip(&head[..head.len().min(256 * 1024)], 64 * 1024);
            magic(&inner).or_else(|| crate::detect::is_text(&inner).then(|| strong(&lead(&inner))).flatten())
        }
        _ => None,
    }
}

/// A ZIP the core could not name: its members' names, and its
/// `mimetype` member's first bytes (empty when it has none).
pub fn zip(names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    ask!(zip(names))
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match text.as_bytes().first()? {
        b'<' => xml(text).map(|hit| (hit, false)),
        b'{' | b'[' => ask!(json(text)).map(|hit| (hit, false)),
        _ => None,
    }
    .or_else(|| ask!(text(text)))
}
