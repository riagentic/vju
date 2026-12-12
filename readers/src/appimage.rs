//! AppImages: the ELF runtime in front, and behind it the application
//! itself — a SquashFS image whose files are listed here (through
//! [`crate::sqfs`]), with the desktop entry and icon it carries named.

use crate::binkit::{Out, Src, num};
use crate::found::{self, Back, Shape};
use crate::schema::Body;
use crate::util;

/// Where the runtime ends and the payload begins: past the ELF's
/// section header table, the last thing a linker writes.
fn payload_at(head: &[u8]) -> Option<u64> {
    let (wide, big) = (*head.get(4)? == 2, *head.get(5)? == 2);
    let n = |at: usize, len: usize| num(head, at, len, big);
    let (shoff, counts) = if wide { (n(40, 8)?, 58) } else { (n(32, 4)?, 46) };
    shoff.checked_add(n(counts, 2)?.checked_mul(n(counts + 2, 2)?)?)
}

/// Read the AppImage at `path` (empty for bytes in hand, whose payload
/// is then looked for in `src`'s head alone).
pub fn read(src: &Src, path: &str) -> Option<Out> {
    let head = src.head();
    let mut o = Out::default();
    let runtime = crate::elf::read(src, "appimage")?;
    // The runtime's own facts: what it is and what it runs on.
    for key in ["appimage", "machine", "class", "linking", "update information", "signature"] {
        if let Some(v) = runtime.get(key) {
            o.kv(if key == "linking" { "runtime linking" } else { key }, v);
        }
    }
    o.lead.extend(o.get("appimage").map(str::to_string));
    o.lead.extend(o.get("machine").map(str::to_string));
    let at = payload_at(head)?;
    o.kv("runtime", format!("an ELF of {}", util::size(at)));
    if head.get(10) != Some(&2) || at >= src.size() {
        o.note("only a type 2 AppImage keeps a SquashFS image behind its runtime: the runtime's facts are shown");
        return Some(o);
    }
    o.kv("payload", format!("SquashFS, {} at 0x{at:x}", util::size(src.size() - at)));
    let back = match std::fs::File::open(path) {
        Ok(f) if !path.is_empty() => Back::File(f),
        _ => Back::Mem(head.to_vec()),
    };
    let whole = found::Src::of(&back, "");
    let part = whole.part(at, whole.size.saturating_sub(at));
    match crate::sqfs::read("snap", &part) {
        Some(Ok(found)) => {
            for (k, v) in found.meta.iter().filter(|(k, v)| {
                !v.is_empty() && matches!(k.as_str(), "compression" | "block size" | "made" | "format version")
            }) {
                o.kv(&format!("image {k}"), v);
            }
            o.notes.extend(found.notes);
            if let Shape::List(listing, _) = found.shape {
                o.kv("files", listing.members.to_string());
                o.kv("unpacked size", util::size(listing.size));
                o.lead(util::counted(listing.members, "file", "files"));
                // What a launcher reads: the desktop entry and the icon at the root.
                let root = |test: &dyn Fn(&str) -> bool| {
                    listing
                        .entries
                        .iter()
                        .map(|e| e.name.trim_start_matches("./"))
                        .find(|n| !n.contains('/') && test(n))
                        .map(str::to_string)
                };
                if let Some(desktop) = root(&|n| n.ends_with(".desktop")) {
                    o.kv("desktop entry", desktop);
                }
                if let Some(icon) = root(&|n| n.ends_with(".png") || n.ends_with(".svg") || n == ".DirIcon") {
                    o.kv("icon", icon);
                }
                o.body = Some(Body::Archive { entries: listing.entries, peek: None });
            }
        }
        Some(Err(why)) => o.note(format!("its SquashFS image could not be read: {why}")),
        None => {}
    }
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ELF runtime of 64 bytes with the AppImage mark, then a SquashFS image.
    fn sample(kind: u8) -> Vec<u8> {
        let mut b = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0, b'A', b'I', kind];
        b.resize(64, 0);
        b[16] = 2;
        b[18] = 62;
        b[40] = 64;
        b.extend(crate::sqfs::tests::image());
        b
    }

    #[test]
    fn an_appimage_lists_the_files_behind_its_runtime() {
        let b = sample(2);
        let p = crate::scratch::file("app.AppImage", &b);
        assert_eq!(crate::detect::detect(&p).unwrap().format.id, "appimage");
        let doc = crate::bin::read(&p, Some("appimage")).unwrap();
        assert!(doc.summary.starts_with("AppImage · type 2 (squashfs payload) · x86-64 · "), "{}", doc.summary);
        let get = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!(get("runtime"), Some("an ELF of 64 B"));
        assert!(get("payload").unwrap().starts_with("SquashFS, ") && get("files").is_some(), "{:?}", doc.meta);
        let Body::Archive { entries, .. } = &doc.body else { panic!("no listing: {:?}", doc.body) };
        assert!(!entries.is_empty());
        // The same from bytes in hand; a type 1 image and a cut one say so.
        assert!(matches!(read(&Src::mem(&b), "").unwrap().body, Some(Body::Archive { .. })));
        let o = read(&Src::mem(&sample(1)), "").unwrap();
        assert!(o.body.is_none() && o.notes[0].starts_with("only a type 2 AppImage"));
        for cut in 0..b.len() {
            read(&Src::mem(&b[..cut]), "");
        }
    }
}
