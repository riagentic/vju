//! Discs, console packages and saves, fantasy consoles.
//!
//! One module per maker; this file is their shared ground: the order
//! their rules are asked in, fixed-width field reads and the summary line.

mod fantasy;
mod nintendo;
mod sega;
mod sony;
mod xbox;

use super::{Src, be, le};
use crate::schema::Doc;
use crate::sig::Hit;

/// By signature: the file's first bytes (up to 1 MB).
pub(super) fn magic(head: &[u8]) -> Option<Hit> {
    nintendo::magic(head)
        .or_else(|| sega::magic(head))
        .or_else(|| sony::magic(head))
        .or_else(|| xbox::magic(head))
        .or_else(|| fantasy::magic(head))
}

/// A closer look at what the core named `id`: a console disc in an ISO
/// 9660 volume, a cartridge in a PNG.
pub(super) fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "iso" => sega::magic(head).or_else(|| xbox::magic(head)),
        "png" => fantasy::refine(id, head),
        // A DOL opens with its first section's offset, 0x100: the very
        // bytes of an icon's header.
        "ico" | "tga" => nintendo::dol_like(head).then_some(("dol", "a DOL section table that holds")),
        _ => None,
    }
}

/// A ZIP the core could not name, by its members' names.
pub(super) fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead; `true` marks a weak one.
pub(super) fn text(text: &str) -> Option<(Hit, bool)> {
    fantasy::text(text)
}

/// The view of a file of format `id`; `None` when the id is not this
/// module's.
pub(super) fn read(id: &str, src: &Src) -> Option<Result<Doc, String>> {
    nintendo::read(id, src)
        .or_else(|| sega::read(id, src))
        .or_else(|| sony::read(id, src))
        .or_else(|| xbox::read(id, src))
        .or_else(|| fantasy::read(id, src))
        .map(Ok)
}

fn l16(b: &[u8], at: usize) -> Option<u16> {
    le(b, at, 2).map(|v| v as u16)
}

fn l32(b: &[u8], at: usize) -> Option<u32> {
    le(b, at, 4).map(|v| v as u32)
}

fn l64(b: &[u8], at: usize) -> Option<u64> {
    le(b, at, 8)
}

fn b16(b: &[u8], at: usize) -> Option<u16> {
    be(b, at, 2).map(|v| v as u16)
}

fn b32(b: &[u8], at: usize) -> Option<u32> {
    be(b, at, 4).map(|v| v as u32)
}

fn b64(b: &[u8], at: usize) -> Option<u64> {
    be(b, at, 8)
}

/// `doc` with its summary led by its label, then the facts that are there.
fn lead(doc: Doc, facts: &[&str]) -> Doc {
    let mut parts = vec![doc.summary.clone()];
    parts.extend(facts.iter().filter(|f| !f.is_empty()).map(|f| f.to_string()));
    doc.summary(parts.join(" · "))
}

/// `doc` with `k` said when its value is there.
fn kv(doc: Doc, k: &str, v: impl AsRef<str>) -> Doc {
    if v.as_ref().is_empty() { doc } else { doc.meta(k, v.as_ref()) }
}

/// A sample cut at many lengths, read as `id`: no cut may panic.
#[cfg(test)]
fn cuts(name: &str, id: &str, bytes: &[u8]) {
    let step = (bytes.len() / 97).max(1);
    for cut in (0..bytes.len()).step_by(step).chain([1, 2, 3, 4, 8, 16]) {
        let p = crate::scratch::file(name, &bytes[..cut.min(bytes.len())]);
        let _ = crate::detect::detect(&p);
        let _ = crate::game::read(&p, Some(id));
    }
}
