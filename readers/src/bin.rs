//! Executables, firmware, dumps and every other binary container: one
//! reader per domain (`elf`, `pe`, `macho`, `objfile`, `firmware`, `crash`,
//! `osart`, `bytecode`, `gitfmt`), the older headers in [`crate::binfmt`],
//! and for bytes nobody knows a look at the bytes themselves.

use crate::binfmt::{self, Bytes, Facts};
use crate::binkit::{Out, Src};
use crate::registry::{self, Format};
use crate::schema::{Body, Doc};
use crate::util;
use std::path::Path;

/// Read a binary: what its own structures say, as the one body that
/// shows them best — or, for bytes without any, what the bytes look like
/// and a hexdump of the first kilobytes.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let head = crate::detect::read_head(path, 1 << 20)?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    Ok(core(fmt.doc(path), fmt, &Src::file(path, &head), &name))
}

/// [`read`] over a source already open — a file, or the bytes a page
/// holds — filling `doc`, the format's empty document.
pub fn core(doc: Doc, fmt: &Format, src: &Src, name: &str) -> Doc {
    let said =
        route(fmt.id, src, name, &doc.path).filter(|o| !o.meta.is_empty() || !o.lead.is_empty() || o.body.is_some());
    // A name promised a format the bytes are not: they are shown as bytes.
    let refused = said.is_none() && fmt.id != "bin";
    let mut out = said.unwrap_or_else(|| generic(src));
    let mut summary = vec![out.label.take().unwrap_or_else(|| fmt.label().to_string())];
    summary.append(&mut out.lead);
    let mut doc = doc.meta("size", util::size(src.size())).summary(summary.join(" · "));
    for (k, v) in out.meta {
        doc = doc.meta(k, v);
    }
    if refused {
        doc = doc.note(format!("no {} could be read in it: its bytes are shown as they are", fmt.label()));
    }
    for note in out.notes {
        doc = doc.note(note);
    }
    if let Some(body) = out.body {
        return doc.body(body);
    }
    // The hexdump is the body for anything without parts of its own.
    let head = src.head();
    let lines = util::hexdump(&head[..head.len().min(4096)], 0, 512);
    doc.body(Body::Hex { lines, start: 0, total: src.size() }).note(if src.size() > 4096 {
        "the first 4 KB of the file"
    } else {
        "the whole file"
    })
}

/// The reader of format `id`: nothing when no reader knows it, or when
/// the bytes are not what the id says.
fn route(id: &str, src: &Src, name: &str, path: &str) -> Option<Out> {
    match id {
        "bin" => None,
        "elf" => crate::elf::read(src, id),
        "appimage" => crate::appimage::read(src, path),
        "msi" => crate::msi::read(src),
        "dmg" => crate::dmg::read(src),
        "exe" => crate::pe::read(src, name),
        "macho" => crate::macho::read(src),
        "icc" => crate::icc::read(src),
        "terminfo" => crate::terminfo::read(src),
        _ => crate::objfile::read(id, src, name)
            .or_else(|| crate::firmware::read(id, src, name))
            .or_else(|| crate::crash::read(id, src, name))
            .or_else(|| crate::osart::read(id, src, name))
            .or_else(|| crate::bytecode::read(id, src, name))
            .or_else(|| crate::gitfmt::read(id, src))
            .or_else(|| crate::gvdb::read(id, src))
            .or_else(|| older(id, src)),
    }
}

/// The older header readers ([`crate::binfmt`]): facts from the file's
/// head and its last bytes.
fn older(id: &str, src: &Src) -> Option<Out> {
    let (head, tail) = (src.head(), src.tail(binfmt::TAIL));
    let file = if src.whole() { Bytes::of(head) } else { Bytes { head, tail: &tail, size: src.size() } };
    let f: Facts = binfmt::facts(id, file);
    let mut out = Out { label: f.label.map(str::to_string), lead: f.lead, meta: f.meta, ..Out::default() };
    out.sections(f.sections);
    Some(out)
}

/// A signature worth naming when it turns up inside unknown bytes: what
/// starts there, its first bytes, and a check of the bytes after them
/// (a few bytes alone turn up by chance in a megabyte).
type Embedded = (&'static str, &'static [u8], fn(&[u8]) -> bool);

const EMBEDDED: [Embedded; 22] = [
    ("ZIP archive", b"PK\x03\x04", |b| b.len() > 30 && b[5] == 0 && b[4] < 100 && le16(b, 26) < 512 && le16(b, 26) > 0),
    ("gzip stream", b"\x1f\x8b\x08", |b| b.len() > 10 && b[3] < 0x20 && matches!(b[8], 0 | 2 | 4)),
    ("PNG image", b"\x89PNG\r\n\x1a\n", |b| b.get(12..16) == Some(b"IHDR")),
    ("JPEG image", b"\xff\xd8\xff", |b| b.get(6..10) == Some(b"JFIF") || b.get(6..10) == Some(b"Exif")),
    ("GIF image", b"GIF8", |b| matches!(b.get(4..6), Some(b"7a" | b"9a"))),
    ("PDF document", b"%PDF-1.", |b| b.get(7).is_some_and(u8::is_ascii_digit)),
    ("ELF binary", b"\x7fELF", |b| matches!(b.get(4..7), Some([1 | 2, 1 | 2, 1]))),
    ("Windows executable", b"MZ", |b| {
        let at = b.get(0x3c..0x40).map_or(0, |v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]) as usize);
        (0x40..0x1000).contains(&at) && b.get(at..at + 4) == Some(b"PE\0\0")
    }),
    ("SQLite database", b"SQLite format 3\0", |_| true),
    ("7-Zip archive", b"7z\xbc\xaf\x27\x1c", |b| b.get(6) == Some(&0)),
    ("XZ stream", b"\xfd7zXZ\0", |b| b.get(6) == Some(&0)),
    ("bzip2 stream", b"BZh", |b| {
        b.get(3).is_some_and(|c| (b'1'..=b'9').contains(c)) && b.get(4..10) == Some(b"1AY&SY")
    }),
    ("Zstandard stream", b"\x28\xb5\x2f\xfd", |b| b.get(4).is_some_and(|d| d & 0x08 == 0)),
    ("SquashFS image", b"hsqs", |b| {
        b.get(12..16).is_some_and(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]).is_power_of_two())
    }),
    ("cpio archive", b"07070", |b| b.len() > 110 && b[5..110].iter().all(u8::is_ascii_hexdigit)),
    ("RAR archive", b"Rar!\x1a\x07", |_| true),
    ("Cabinet archive", b"MSCF\0\0\0\0", |_| true),
    ("Android boot image", b"ANDROID!", |_| true),
    ("device tree blob", b"\xd0\x0d\xfe\xed", |b| {
        b.get(20..24) == Some(&[0, 0, 0, 17]) || b.get(20..24) == Some(&[0, 0, 0, 16])
    }),
    ("U-Boot image", b"\x27\x05\x19\x56", |b| b.len() > 64 && b[28] < 30 && b[29] < 30 && b[30] < 40 && b[31] < 10),
    ("UBI volume", b"UBI#", |b| b.get(4) == Some(&1)),
    ("PEM block", b"-----BEGIN ", |b| b.get(11).is_some_and(u8::is_ascii_uppercase)),
];

fn le16(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |v| u16::from_le_bytes([v[0], v[1]]))
}

/// The most embedded signatures named.
const EMBEDDED_CAP: usize = 24;

/// What starts inside `b` past its first byte: `(offset, what)`, in file order.
fn embedded(b: &[u8]) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    for (what, sig, check) in EMBEDDED {
        let mut at = 1;
        while let Some(i) = b.get(at..).and_then(|rest| binfmt::find(rest, sig)) {
            at += i;
            if check(&b[at..]) {
                found.push((at, what));
                if found.len() >= 4 * EMBEDDED_CAP {
                    break;
                }
            }
            at += sig.len();
        }
    }
    found.sort_unstable();
    found
}

/// The runs of six or more printable characters in `b`: how many, and
/// the first few.
fn strings(b: &[u8]) -> (usize, Vec<String>) {
    let (mut count, mut first) = (0, Vec::new());
    for run in b.split(|c| !(0x20..0x7f).contains(c)).filter(|r| r.len() >= 6) {
        count += 1;
        // A run of one repeated character is padding, not a word.
        if first.len() < 12 && run.iter().any(|c| *c != run[0]) {
            first.push(String::from_utf8_lossy(&run[..run.len().min(60)]).into_owned());
        }
    }
    (count, first)
}

/// Unknown bytes: what the bytes themselves look like — how random they
/// are, what they are made of, the words in them, a text encoding they
/// may be, and the known files that start inside them.
fn generic(src: &Src) -> Out {
    let (b, mut out) = (src.head(), Out::default());
    out.lead.extend(binfmt::hint(b).map(str::to_string));
    if b.is_empty() {
        return out;
    }
    let scope = if src.whole() { "" } else { " (of the first 1 MB)" };
    let e = crate::binkit::entropy(b);
    let said = match e {
        e if e < 1.0 => "nearly constant",
        e if e < 5.0 => "structured data or text",
        e if e < 7.2 => "code or mixed data",
        _ => "compressed or encrypted",
    };
    out.kv("entropy", format!("{e:.2} bits per byte: {said}{scope}"));
    let share = |n: usize| format!("{:.0}%", 100.0 * n as f64 / b.len() as f64);
    let zeros = b.iter().filter(|c| **c == 0).count();
    let printable = b.iter().filter(|c| (0x20..0x7f).contains(*c)).count();
    out.kv(
        "made of",
        format!(
            "{} zero bytes, {} printable, {} other",
            share(zeros),
            share(printable),
            share(b.len() - zeros - printable)
        ),
    );
    // Text in two-byte units has a zero in every other byte.
    let pairs = b.as_chunks::<2>().0;
    if pairs.len() >= 8 {
        let ascii = |c: u8| c == b'\n' || c == b'\r' || c == b'\t' || (0x20..0x7f).contains(&c);
        let le = pairs.iter().filter(|p| p[1] == 0 && ascii(p[0])).count();
        let be = pairs.iter().filter(|p| p[0] == 0 && ascii(p[1])).count();
        for (n, name) in [(le, "UTF-16 little-endian"), (be, "UTF-16 big-endian")] {
            if n * 10 >= pairs.len() * 9 {
                out.kv("may be", format!("{name} text without a byte order mark"));
                out.lead(format!("may be {name} text"));
            }
        }
    }
    let (count, first) = strings(b);
    if count > 0 {
        out.kv("strings", format!("{count} of six characters or more{scope}"));
        out.kv("first strings", first.join(" · "));
    }
    let found = embedded(b);
    if !found.is_empty() {
        let said: Vec<String> =
            found.iter().take(EMBEDDED_CAP).map(|(at, what)| format!("{what} at 0x{at:x}")).collect();
        let more = if found.len() > EMBEDDED_CAP {
            format!(", and {} more", found.len() - EMBEDDED_CAP)
        } else {
            String::new()
        };
        out.kv("holds", format!("{}{more}{scope}", said.join(", ")));
        out.lead(format!("holds a {}", found[0].1));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole reader over real files: a summary that leads with the
    /// facts, a body of parts where there are any, else the hexdump.
    #[test]
    fn a_file_reads_as_its_summary_its_meta_and_its_body() {
        let p = crate::scratch::file("a.luac", b"\x1bLua\x51\x00\x01\x04\x08\x04\x08\x00");
        let doc = read(&p, Some("luac")).unwrap();
        assert!(doc.summary.starts_with("Lua bytecode · Lua 5.1"), "{}", doc.summary);
        assert!(matches!(doc.body, Body::Hex { .. }));
        assert_eq!(doc.notes, ["the whole file"]);
        // A name that promised what the bytes are not: the bytes, and why.
        let p = crate::scratch::file("a.dex", b"not a dex at all");
        let doc = read(&p, Some("dex")).unwrap();
        assert!(matches!(doc.body, Body::Hex { .. }));
        assert_eq!(doc.notes[0], "no Dalvik executable could be read in it: its bytes are shown as they are");
        let p = crate::scratch::file("a.bin", [0u8; 64]);
        assert_eq!(read(&p, Some("bin")).unwrap().summary, "Binary data · mostly zero");
        // Unknown bytes say what they hold: a ZIP at 0x200, a PNG after it,
        // the words in them — and chance bytes are no signature.
        let mut b = vec![0xaau8; 0x400];
        b[..14].copy_from_slice(b"firmware v1.2\0");
        b[0x100..0x102].copy_from_slice(b"PK");
        b[0x200..0x204].copy_from_slice(b"PK\x03\x04");
        b[0x204..0x220].fill(0);
        b[0x204] = 20;
        b[0x21a] = 5;
        b[0x300..0x308].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        b[0x30c..0x310].copy_from_slice(b"IHDR");
        let p = crate::scratch::file("blob.bin", &b);
        let doc = read(&p, Some("bin")).unwrap();
        let get = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!(doc.summary, "Binary data · holds a ZIP archive");
        assert_eq!(get("holds"), Some("ZIP archive at 0x200, PNG image at 0x300"));
        assert_eq!(
            (get("strings"), get("first strings")),
            (Some("1 of six characters or more"), Some("firmware v1.2"))
        );
        assert!(get("entropy").unwrap().ends_with("nearly constant") || get("entropy").unwrap().contains("structured"));
        let wide: Vec<u8> = "plain words in two-byte units".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let p = crate::scratch::file("w.bin", &wide);
        assert_eq!(
            read(&p, Some("bin")).unwrap().summary,
            "Binary data · has readable strings · may be UTF-16 little-endian text"
        );
        // A disk image keeps its trailer in the last 512 bytes of a file far
        // longer than the head: the tail is what finds it.
        let mut dmg = vec![0u8; (1 << 20) + 4096];
        let at = dmg.len() - 512;
        dmg[at..at + 4].copy_from_slice(b"koly");
        dmg[at + 492..at + 500].copy_from_slice(&2048u64.to_be_bytes());
        let p = crate::scratch::file("a.dmg", dmg);
        assert_eq!(read(&p, Some("dmg")).unwrap().summary, "macOS disk image · 1.0 MB disk");
    }
}
