//! Microsoft Cabinet archives, listed from their own header, folders and
//! file records: names, sizes, times, attributes, each folder's
//! compression, and the cabinets before and after in a set.

use crate::found::{self, Found, Item, Shape, Src, cstr, le};
use crate::schema::Listing;

/// The most of the file records read: names, never data.
const FILES: usize = 32 << 20;

/// Read `id` from `src`; `None` when `id` is not this module's.
pub fn read(id: &str, src: &Src) -> Option<Result<Found, String>> {
    (id == "cab").then(|| cab(src))
}

/// A NUL-ended string at `at`, and where the next thing starts.
fn string(b: &[u8], at: usize) -> Option<(String, usize)> {
    let rest = b.get(at..)?;
    let end = rest.iter().position(|c| *c == 0)?;
    Some((cstr(&rest[..end]), at + end + 1))
}

fn cab(src: &Src) -> Result<Found, String> {
    let cut = || "the cabinet's header is cut".to_string();
    let h = src.at(0, 64 << 10);
    if !h.starts_with(b"MSCF") {
        return Err("not a cabinet: its header is missing".into());
    }
    let n = |at: usize, len: usize| le(&h, at, len).ok_or_else(cut);
    let (total, files_at, folders, files, flags) =
        (n(8, 4)?, n(16, 4)?, n(26, 2)? as usize, n(28, 2)? as usize, n(30, 2)?);
    let mut found = Found::default();
    found.kv("format version", format!("{}.{}", n(25, 1)?, n(24, 1)?));
    let mut at = 36usize;
    // Room the writer reserved in the header, each folder and each block
    // (a signature lives there).
    let mut folder_extra = 0usize;
    if flags & 4 != 0 {
        let header_extra = n(36, 2)? as usize;
        folder_extra = n(38, 1)? as usize;
        at = 40 + header_extra;
        if header_extra > 0 {
            found.kv(
                "reserved",
                format!("{} in the header (a signature, usually)", crate::util::size(header_extra as u64)),
            );
        }
    }
    // A cabinet of a set names its neighbours and their disks.
    for (bit, what) in [(1, "previous cabinet"), (2, "next cabinet")] {
        if flags & bit != 0 {
            let (name, next) = string(&h, at).ok_or_else(cut)?;
            let (disk, next) = string(&h, next).ok_or_else(cut)?;
            at = next;
            found.kv(what, if disk.is_empty() { name } else { format!("{name} ({disk})") });
        }
    }
    if flags & 3 != 0 {
        found.kv("set", format!("id {}, cabinet {}", n(32, 2)?, n(34, 2)? + 1));
    }
    // Folders: where each one's data starts, and how it is packed. What
    // lies between two starts is the folder's packed size.
    let mut packs: Vec<(u64, String)> = Vec::with_capacity(folders.min(4096));
    for i in 0..folders {
        let f = at + i * (8 + folder_extra);
        let (start, kind) = (le(&h, f, 4).ok_or_else(cut)?, le(&h, f + 6, 2).ok_or_else(cut)?);
        packs.push((
            start,
            match kind & 15 {
                0 => "stored".into(),
                1 => "MSZIP".into(),
                2 => format!(
                    "Quantum (level {}, {} window)",
                    kind >> 4 & 15,
                    crate::util::size(1 << (kind >> 8 & 31).min(30))
                ),
                3 => format!("LZX ({} window)", crate::util::size(1 << (kind >> 8 & 31).min(30))),
                other => format!("method {other}"),
            },
        ));
    }
    let packed_of = |i: usize| -> u64 {
        let end = packs.get(i + 1).map_or(total.min(src.size), |(start, _)| *start);
        packs.get(i).map_or(0, |(start, _)| end.saturating_sub(*start))
    };
    let mut methods: Vec<&str> = packs.iter().map(|(_, m)| m.as_str()).collect();
    methods.dedup();
    found.kv("compression", methods.join(", "));
    found.kv("folders", folders.to_string());
    let b = src.at(files_at, FILES);
    let (mut listing, mut at, mut seen) = (Listing::default(), 0usize, vec![false; packs.len()]);
    let mut split = 0usize;
    for _ in 0..files {
        let (Some(size), Some(folder), Some(date), Some(time), Some(attrs)) =
            (le(&b, at, 4), le(&b, at + 8, 2), le(&b, at + 10, 2), le(&b, at + 12, 2), le(&b, at + 14, 2))
        else {
            found.note("the file records are cut: the listing stops early");
            break;
        };
        let Some(end) = b.get(at + 16..).and_then(|rest| rest.iter().position(|c| *c == 0)) else { break };
        let raw = &b[at + 16..at + 16 + end];
        at += 16 + end + 1;
        // A file may continue from the previous cabinet or into the next.
        let (index, part) = match folder {
            0xfffd | 0xffff => (0, true),
            0xfffe => (packs.len().saturating_sub(1), true),
            f => (f as usize, false),
        };
        split += usize::from(part);
        // A folder's packed size is shown on its first file: its files
        // are packed as one stream.
        let first = seen.get(index).is_some_and(|s| !s);
        if first {
            seen[index] = true;
        }
        let packed = if first { packed_of(index) } else { 0 };
        if found::full(&listing) {
            found::tally(&mut listing, size, packed);
            continue;
        }
        let letters: String = [(1, 'R'), (2, 'H'), (4, 'S'), (0x20, 'A'), (0x40, 'X')]
            .iter()
            .filter(|(bit, _)| attrs & bit != 0)
            .map(|(_, c)| *c)
            .collect();
        found::add(
            &mut listing,
            Item {
                name: if attrs & 0x80 != 0 { String::from_utf8_lossy(raw).into_owned() } else { found::cp437(raw) }
                    .replace('\\', "/"),
                size,
                packed,
                method: packs.get(index).map(|(_, m)| m.clone()).unwrap_or_default(),
                time: found::dos(date as u16, time as u16),
                mode: letters,
                extra: match folder {
                    0xfffd => "continued from the previous cabinet".into(),
                    0xfffe => "continues in the next cabinet".into(),
                    0xffff => "continued from the previous cabinet and into the next".into(),
                    _ => String::new(),
                },
                ..Item::default()
            },
        );
    }
    if split > 0 {
        found.note(format!(
            "{} span cabinets: this one holds a part of each",
            crate::util::counted(split, "file", "files")
        ));
    }
    if total != src.size {
        found.kv("cabinet size", format!("{} said, {} here", crate::util::size(total), crate::util::size(src.size)));
    }
    found.shape = Shape::List(listing, None);
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::Back;

    /// A cabinet of stored files in one folder (what `cabextract -l` and
    /// `7z l` list the same way), `flags` and a next cabinet as given.
    pub(crate) fn cabinet(files: &[(&str, &[u8], u16)], next: Option<&str>) -> Vec<u8> {
        let names: Vec<u8> = next.map(|n| [n.as_bytes(), b"\0Disk 2\0"].concat()).unwrap_or_default();
        let records: Vec<u8> = files
            .iter()
            .scan(0u32, |off, (name, data, folder)| {
                let mut r = (data.len() as u32).to_le_bytes().to_vec();
                r.extend_from_slice(&off.to_le_bytes());
                r.extend_from_slice(&folder.to_le_bytes());
                r.extend_from_slice(&[0x8f, 0x5a, 0x20, 0x4c, 0x20, 0x00]);
                r.extend_from_slice(name.as_bytes());
                r.push(0);
                *off += data.len() as u32;
                Some(r)
            })
            .flatten()
            .collect();
        let data: Vec<u8> = files.iter().flat_map(|(_, d, _)| d.to_vec()).collect();
        let files_at = 36 + names.len() + 8;
        let data_at = files_at + records.len();
        let mut b = b"MSCF\0\0\0\0".to_vec();
        b.extend_from_slice(&((data_at + 8 + data.len()) as u32).to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&(files_at as u32).to_le_bytes());
        b.extend_from_slice(&[0, 0, 0, 0, 3, 1, 1, 0]);
        b.extend_from_slice(&(files.len() as u16).to_le_bytes());
        b.extend_from_slice(&[if next.is_some() { 2 } else { 0 }, 0, 0x34, 0x12, 0, 0]);
        b.extend_from_slice(&names);
        b.extend_from_slice(&(data_at as u32).to_le_bytes());
        b.extend_from_slice(&[1, 0, 0, 0]);
        b.extend_from_slice(&records);
        // One data block: no checksum, both sizes, the bytes.
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&(data.len() as u16).to_le_bytes());
        b.extend_from_slice(&(data.len() as u16).to_le_bytes());
        b.extend_from_slice(&data);
        b
    }

    #[test]
    fn a_cabinet_lists_its_files_from_its_records() {
        let cab = cabinet(&[("docs\\a.txt", b"hello", 0), ("b.bin", b"abc", 0xfffe)], Some("next.cab"));
        let back = Back::Mem(cab);
        let f = read("cab", &Src::of(&back, "a.cab")).unwrap().unwrap();
        let l = f.listing().unwrap();
        let e = &l.entries;
        assert_eq!((l.members, l.size, l.packed), (2, 8, 16));
        assert_eq!((e[0].name.as_str(), e[0].size, e[0].packed, e[0].method.as_str()), ("docs/a.txt", 5, 16, "stored"));
        assert_eq!(e[0].note, "2025-04-15 09:33:00 · A");
        assert!(e[1].note.ends_with("continues in the next cabinet"), "{}", e[1].note);
        let meta = |k: &str| f.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
        assert_eq!(meta("next cabinet"), Some("next.cab (Disk 2)"));
        assert_eq!(
            (meta("format version"), meta("compression"), meta("set")),
            (Some("1.3"), Some("stored"), Some("id 4660, cabinet 1"))
        );
    }

    #[test]
    fn a_hostile_cabinet_is_never_a_panic() {
        let cab = cabinet(&[("a.txt", b"hello", 0), ("b.txt", b"hi", 0)], None);
        for cut in 0..cab.len() {
            let back = Back::Mem(cab[..cut].to_vec());
            _ = read("cab", &Src::of(&back, "a.cab")).unwrap();
        }
        for i in 4..cab.len() {
            let mut lying = cab.clone();
            lying[i] = 0xff;
            let back = Back::Mem(lying);
            _ = read("cab", &Src::of(&back, "a.cab")).unwrap();
        }
    }
}
