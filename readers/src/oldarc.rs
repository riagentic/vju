//! The DOS era's archivers, listed from their own headers: ARJ (also
//! behind a self-extractor) and LHA/LZH at header levels 0, 1 and 2.

use crate::found::{self, Found, Item, Shape, Src, le};
use crate::schema::Listing;
use crate::util;

/// The most headers walked: past it the archive is a hostile loop.
const HEADERS: usize = 4_000_000;

/// Read `id` from `src`; `None` when `id` is not this module's.
pub fn read(id: &str, src: &Src) -> Option<Result<Found, String>> {
    Some(match id {
        "arj" => arj(src),
        "lzh" => lha(src),
        _ => return None,
    })
}

/// A name of the DOS era: UTF-8 when it is, else code page 437.
fn name_of(raw: &[u8]) -> String {
    match std::str::from_utf8(raw) {
        Ok(s) => s.to_string(),
        Err(_) => found::cp437(raw),
    }
}

// ---- ARJ ----

/// The system an ARJ header was written on.
fn arj_host(os: u8) -> &'static str {
    const HOSTS: [&str; 12] = [
        "MS-DOS",
        "PRIMOS",
        "Unix",
        "Amiga",
        "Mac OS",
        "OS/2",
        "Apple GS",
        "Atari ST",
        "NeXT",
        "VAX VMS",
        "Windows 95",
        "Windows",
    ];
    HOSTS.get(usize::from(os)).copied().unwrap_or("another system")
}

/// The ARJ header at `at`: its basic part, and where what follows it
/// (the member's data) starts. `None` at the end marker or a bad header.
fn arj_header(src: &Src, at: u64) -> Option<(Vec<u8>, u64)> {
    let lead = src.exact(at, 4)?;
    let size = le(&lead, 2, 2)? as usize;
    if lead[..2] != [0x60, 0xea] || !(30..=2600).contains(&size) {
        return None;
    }
    let basic = src.exact(at + 4, size + 4)?;
    if u64::from(found::crc32(&basic[..size])) != le(&basic, size, 4)? {
        return None;
    }
    // Extended headers: a length, the bytes, a checksum; a zero ends them.
    let mut pos = at + 8 + size as u64;
    for _ in 0..64 {
        match le(&src.at(pos, 2), 0, 2)? {
            0 => break,
            ext => pos += 2 + ext + 4,
        }
    }
    Some((basic[..size].to_vec(), pos + 2))
}

/// Where the archive's own header starts in `head`: the first `60 EA`
/// whose header is of the archive kind and whose checksum holds.
pub fn arj_start(head: &[u8]) -> Option<usize> {
    head.windows(2).enumerate().filter(|(_, w)| *w == [0x60, 0xea]).take(4096).map(|(at, _)| at).find(|at| {
        let size = le(head, at + 2, 2).unwrap_or(0) as usize;
        let basic = head.get(at + 4..at + 4 + size).filter(|_| (30..=2600).contains(&size));
        basic.is_some_and(|b| b[6] == 2 && Some(u64::from(found::crc32(b))) == le(head, at + 4 + size, 4))
    })
}

/// The two NUL-ended texts after a header's fixed part: name, comment.
fn arj_texts(h: &[u8]) -> (String, String) {
    let mut parts = h.get(usize::from(h[0])..).unwrap_or_default().split(|c| *c == 0);
    (name_of(parts.next().unwrap_or_default()), name_of(parts.next().unwrap_or_default()))
}

fn arj(src: &Src) -> Result<Found, String> {
    // The archive starts at its main header: at once, or after the
    // program that unpacks it.
    let head = src.at(0, 512 << 10);
    let start = arj_start(&head).ok_or("no ARJ archive header with a sound checksum")?;
    let (main, mut pos) = arj_header(src, start as u64).ok_or("the ARJ archive header is cut")?;
    let mut found = Found::default();
    let (name, comment) = arj_texts(&main);
    let stamp = |at: usize| {
        le(&main, at, 4).filter(|t| *t != 0).map(|t| found::dos((t >> 16) as u16, t as u16)).unwrap_or_default()
    };
    found.kv_some("archive name", name);
    found.kv_some("comment", comment.trim());
    found.kv_some("created", stamp(8));
    found.kv_some("modified", stamp(12));
    found.kv("written on", arj_host(main[3]));
    found.kv("ARJ version", format!("{} (needs {})", main[1], main[2]));
    if start > 0 {
        found.kv("self-extracting", format!("the archive starts {} in, behind a program", util::size(start as u64)));
    }
    let flags = main[4];
    for (bit, what) in
        [(0x01, "password-protected"), (0x04, "one volume of a set"), (0x40, "signed (security envelope)")]
    {
        if flags & bit != 0 {
            found.lead(what);
        }
    }
    let mut listing = Listing::default();
    for _ in 0..HEADERS {
        let Some((h, data)) = arj_header(src, pos) else { break };
        let (packed, size) = (le(&h, 12, 4).unwrap_or(0), le(&h, 16, 4).unwrap_or(0));
        pos = match data.checked_add(packed) {
            Some(next) => next,
            None => break,
        };
        if found::full(&listing) {
            found::tally(&mut listing, size, packed);
            continue;
        }
        let (name, comment) = arj_texts(&h);
        let stamp = le(&h, 8, 4).unwrap_or(0);
        let dir = h[6] == 3;
        let mut extra = if dir { Vec::new() } else { vec![format!("CRC {:08x}", le(&h, 20, 4).unwrap_or(0))] };
        for (bit, what) in [(0x04, "continues in the next volume"), (0x08, "continued from the last volume")] {
            if h[4] & bit != 0 {
                extra.push(what.into());
            }
        }
        if !comment.trim().is_empty() {
            extra.push(comment.trim().to_string());
        }
        found::add(
            &mut listing,
            Item {
                name: name.replace('\\', "/"),
                size,
                packed,
                method: match h[5] {
                    0 => "stored".into(),
                    m => format!("ARJ method {m}"),
                },
                dir,
                encrypted: h[4] & 1 != 0,
                time: found::dos((stamp >> 16) as u16, stamp as u16),
                // On Unix the access mode is the file's permission bits.
                mode: match (h[3], le(&h, 26, 2).unwrap_or(0) as u32 & 0o7777) {
                    (2, bits) => found::mode(bits | if dir { 0o040000 } else { 0o100000 }),
                    _ => String::new(),
                },
                extra: extra.join(", "),
                ..Item::default()
            },
        );
    }
    if pos < src.size && src.at(pos, 4) != [0x60, 0xea, 0, 0] {
        found.note("the archive ends without its end marker: it may be cut");
    }
    found.shape = Shape::List(listing, None);
    Ok(found)
}

// ---- LHA ----

/// What an LHA method id says.
fn lha_method(id: &str) -> String {
    match id {
        "-lh0-" | "-lz4-" => "stored".into(),
        "-lhd-" => "folder".into(),
        other => other.trim_matches('-').to_string(),
    }
}

/// The system an LHA header's OS byte names.
fn lha_host(os: u8) -> &'static str {
    match os {
        b'M' => "MS-DOS",
        b'2' => "OS/2",
        b'U' => "Unix",
        b'm' => "Mac OS",
        b'w' | b'W' => "Windows",
        b'A' => "Amiga",
        b'a' => "Atari ST",
        b'J' => "Java",
        b'K' => "Human68k",
        b'9' => "OS-9",
        _ => "",
    }
}

/// What a chain of LHA extended headers adds to a member.
#[derive(Default)]
struct LhaMore {
    name: Option<String>,
    dir: String,
    mode: Option<u32>,
    owner: String,
    time: Option<i64>,
    comment: String,
    /// The bytes the chain takes.
    len: u64,
}

/// Walk the extended headers at `at`, the first of `size` bytes: each is
/// a type, its data, and the next one's size.
fn lha_more(src: &Src, mut at: u64, mut size: u64) -> LhaMore {
    let mut more = LhaMore::default();
    for _ in 0..64 {
        if size < 3 {
            break;
        }
        let e = src.at(at, size as usize);
        if e.len() < size as usize {
            break;
        }
        let data = &e[1..e.len() - 2];
        match e[0] {
            0x01 => more.name = Some(name_of(data)),
            // A folder's name, its parts ended by 0xFF.
            0x02 => {
                more.dir =
                    data.split(|c| *c == 0xff).filter(|p| !p.is_empty()).map(name_of).collect::<Vec<_>>().join("/")
            }
            0x3f | 0x71 => more.comment = name_of(data),
            0x50 => more.mode = le(data, 0, 2).map(|m| m as u32),
            0x51 => more.owner = format!("{}/{}", le(data, 2, 2).unwrap_or(0), le(data, 0, 2).unwrap_or(0)),
            0x54 => more.time = le(data, 0, 4).map(|t| t as i64),
            _ => {}
        }
        more.len += size;
        at += size;
        size = le(&e, e.len() - 2, 2).unwrap_or(0);
    }
    more
}

fn lha(src: &Src) -> Result<Found, String> {
    let mut found = Found::default();
    let mut listing = Listing::default();
    let (mut pos, mut levels, mut hosts) = (0u64, Vec::<u8>::new(), Vec::<&str>::new());
    for _ in 0..HEADERS {
        let h = src.at(pos, 4096);
        // A header: its method id in `-l??-`, a level this reader knows.
        let sane = h.len() >= 22 && h[0] != 0 && h[2] == b'-' && h[3] == b'l' && h[6] == b'-' && h[20] <= 2;
        if !sane {
            break;
        }
        let level = h[20];
        let (packed, size) = (le(&h, 7, 4).unwrap_or(0), le(&h, 11, 4).unwrap_or(0));
        let method = String::from_utf8_lossy(&h[2..7]).into_owned();
        let stamp = le(&h, 15, 4).unwrap_or(0);
        let (name, more, os, data_len, next) = match level {
            0 | 1 => {
                let (base, name_len) = (usize::from(h[0]) + 2, usize::from(h[21]));
                let Some(name) = h.get(22..22 + name_len) else { break };
                let more = match level {
                    1 => lha_more(src, pos + base as u64, le(&h, base - 2, 2).unwrap_or(0)),
                    _ => LhaMore::default(),
                };
                // At level 1 the packed size counts the extended headers too.
                let os = if level == 1 { h.get(22 + name_len + 2).copied().unwrap_or(0) } else { 0 };
                (name_of(name), more, os, packed, pos + base as u64 + packed)
            }
            _ => {
                let total = le(&h, 0, 2).unwrap_or(0);
                let more = lha_more(src, pos + 26, le(&h, 24, 2).unwrap_or(0));
                (String::new(), more, h.get(23).copied().unwrap_or(0), packed, pos + total + packed)
            }
        };
        let data_len = if level == 1 { data_len.saturating_sub(more.len) } else { data_len };
        if next <= pos {
            break;
        }
        pos = next;
        if !levels.contains(&level) {
            levels.push(level);
        }
        if !lha_host(os).is_empty() && !hosts.contains(&lha_host(os)) {
            hosts.push(lha_host(os));
        }
        if found::full(&listing) {
            found::tally(&mut listing, size, data_len);
            continue;
        }
        let name = more.name.clone().unwrap_or(name).replace('\\', "/");
        let full =
            [more.dir.as_str(), name.as_str()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/");
        let time = match (more.time, level) {
            (Some(t), _) => found::unix(t),
            (None, 2) => found::unix(stamp as i64),
            (None, _) => found::dos((stamp >> 16) as u16, stamp as u16),
        };
        found::add(
            &mut listing,
            Item {
                name: full.trim_end_matches('/').to_string(),
                size,
                packed: data_len,
                method: lha_method(&method),
                dir: method == "-lhd-",
                time,
                mode: more.mode.map(found::mode).unwrap_or_default(),
                owner: more.owner,
                extra: more.comment,
                ..Item::default()
            },
        );
    }
    if listing.members == 0 {
        return Err("no LHA header: not an LHA archive, or one of a header level this reader does not know".into());
    }
    levels.sort_unstable();
    found.kv("header level", levels.iter().map(u8::to_string).collect::<Vec<_>>().join(", "));
    found.kv_some("written on", hosts.join(", "));
    if pos < src.size && src.at(pos, 1) != [0] {
        found.note("bytes follow the last header this reader could read: the listing may not be whole");
    }
    found.shape = Shape::List(listing, None);
    Ok(found)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::found::Back;

    /// An ARJ header: `kind` 2 is the archive's own, 0 a file, 3 a folder.
    pub(crate) fn arj_header(
        kind: u8,
        flags: u8,
        method: u8,
        name: &str,
        comment: &str,
        data: &[u8],
        size: u32,
    ) -> Vec<u8> {
        let mut h = vec![30, 11, 1, 2, flags, method, kind, 0];
        // 2024-05-06 07:08:10 as a DOS stamp.
        let stamp: u32 = ((44 << 9 | 5 << 5 | 6) << 16) | (7 << 11 | 8 << 5 | 5);
        h.extend_from_slice(&stamp.to_le_bytes());
        h.extend_from_slice(&(data.len() as u32).to_le_bytes());
        h.extend_from_slice(&size.to_le_bytes());
        h.extend_from_slice(&found::crc32(data).to_le_bytes());
        h.extend_from_slice(&[0, 0, 0o644u16.to_le_bytes()[0], 0o644u16.to_le_bytes()[1], 0, 0]);
        h.extend_from_slice(name.as_bytes());
        h.push(0);
        h.extend_from_slice(comment.as_bytes());
        h.push(0);
        let mut out = vec![0x60, 0xea];
        out.extend_from_slice(&(h.len() as u16).to_le_bytes());
        out.extend_from_slice(&h);
        out.extend_from_slice(&found::crc32(&h).to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(data);
        out
    }

    pub(crate) fn arj_sample() -> Vec<u8> {
        [
            arj_header(2, 0, 0, "old.arj", "an archive comment", &[], 0),
            arj_header(3, 0, 0, "docs", "", &[], 0),
            arj_header(0, 0, 0, "docs/read.me", "", b"hello", 5),
            arj_header(0, 1, 1, "secret.bin", "", &[9; 40], 100),
            vec![0x60, 0xea, 0, 0],
        ]
        .concat()
    }

    fn open(id: &str, bytes: Vec<u8>) -> Found {
        let back = Back::Mem(bytes);
        read(id, &Src::of(&back, "a")).unwrap().unwrap()
    }

    #[test]
    fn an_arj_lists_its_members_also_behind_a_program() {
        for prefix in [0usize, 3000] {
            let f = open("arj", [vec![0x60; prefix], arj_sample()].concat());
            let l = f.listing().unwrap();
            let e = &l.entries;
            assert_eq!((e[0].name.as_str(), e[0].method.as_str()), ("docs", "folder"));
            assert_eq!(
                (e[1].name.as_str(), e[1].size, e[1].packed, e[1].method.as_str()),
                ("docs/read.me", 5, 5, "stored")
            );
            assert_eq!(
                (e[0].note.as_str(), e[1].note.as_str()),
                ("2024-05-06 07:08:10 · drw-r--r--", "2024-05-06 07:08:10 · -rw-r--r-- · CRC 3610a686")
            );
            assert_eq!(
                (e[2].size, e[2].packed, e[2].method.as_str(), l.members),
                (100, 40, "ARJ method 1, encrypted", 3)
            );
            let meta = |k: &str| f.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("");
            assert_eq!(
                (meta("comment"), meta("written on"), meta("archive name")),
                ("an archive comment", "Unix", "old.arj")
            );
            assert_eq!(meta("self-extracting").is_empty(), prefix == 0);
            assert!(f.notes.is_empty(), "{:?}", f.notes);
        }
        // Behind a program, the archive's header names it.
        let sfx = [b"MZ".to_vec(), vec![0x60, 0xea, 0x60, 0xea], vec![0; 700], arj_sample()].concat();
        assert_eq!(crate::sig::archive::refine("exe", &sfx).unwrap().0, "arj");
        assert!(
            crate::sig::archive::refine("exe", &[b"MZ".to_vec(), vec![0x60, 0xea, 40, 0], vec![0; 700]].concat())
                .is_none()
        );
    }

    /// LHA members at the three header levels.
    pub(crate) fn lha_sample() -> Vec<u8> {
        let dos: u32 = ((44 << 9 | 5 << 5 | 6) << 16) | (7 << 11 | 8 << 5 | 5);
        let common = |method: &[u8; 5], packed: u32, size: u32, stamp: u32, level: u8| {
            [&method[..], &packed.to_le_bytes(), &size.to_le_bytes(), &stamp.to_le_bytes(), &[0x20, level]].concat()
        };
        // Level 0: the name in the header, then a CRC-16.
        let body = [common(b"-lh0-", 5, 5, dos, 0), vec![8], b"DIR\\A.TX".to_vec(), vec![0, 0]].concat();
        let l0 = [vec![body.len() as u8, 0], body, b"hello".to_vec()].concat();
        // Level 1: an extended header gives the Unix mode; the packed
        // size counts it.
        let ext = [vec![0x50], 0o100640u16.to_le_bytes().to_vec(), vec![0, 0]].concat();
        let body = [
            common(b"-lh5-", 3 + ext.len() as u32, 9, dos, 1),
            vec![5],
            b"b.bin".to_vec(),
            vec![0, 0, b'U'],
            (ext.len() as u16).to_le_bytes().to_vec(),
        ]
        .concat();
        let l1 = [vec![body.len() as u8, 0], body, ext, vec![1, 2, 3]].concat();
        // Level 2: the name and the folder in extended headers.
        let dir = [vec![0x02], b"deep\xffer\xff".to_vec(), 0u16.to_le_bytes().to_vec()].concat();
        let name = [vec![0x01], b"c.txt".to_vec(), (dir.len() as u16).to_le_bytes().to_vec()].concat();
        let body =
            [common(b"-lh0-", 2, 2, 86400, 2), vec![0, 0, b'U'], (name.len() as u16).to_le_bytes().to_vec(), name, dir]
                .concat();
        let l2 = [((body.len() + 2) as u16).to_le_bytes().to_vec(), body, b"hi".to_vec()].concat();
        [l0, l1, l2, vec![0]].concat()
    }

    #[test]
    fn an_lha_lists_its_members_at_every_header_level() {
        let f = open("lzh", lha_sample());
        let l = f.listing().unwrap();
        let e = &l.entries;
        assert_eq!(
            (e[0].name.as_str(), e[0].size, e[0].method.as_str(), e[0].note.as_str()),
            ("DIR/A.TX", 5, "stored", "2024-05-06 07:08:10")
        );
        assert_eq!((e[1].name.as_str(), e[1].size, e[1].packed, e[1].method.as_str()), ("b.bin", 9, 3, "lh5"));
        assert_eq!(e[1].note, "2024-05-06 07:08:10 · -rw-r-----");
        assert_eq!(
            (e[2].name.as_str(), e[2].size, e[2].note.as_str()),
            ("deep/er/c.txt", 2, "1970-01-02 00:00:00 UTC")
        );
        assert!(f.meta.iter().any(|(k, v)| k == "header level" && v == "0, 1, 2"));
        assert!(f.notes.is_empty(), "{:?}", f.notes);
        assert_eq!(crate::sig::archive::magic(&lha_sample()).unwrap().0, "lzh");
        assert!(crate::sig::archive::magic(b"a -lh5- in a sentence, not a header").is_none());
    }

    #[test]
    fn a_hostile_old_archive_is_never_a_panic() {
        for (id, sample) in [("arj", arj_sample()), ("lzh", lha_sample())] {
            for cut in 0..sample.len() {
                let back = Back::Mem(sample[..cut].to_vec());
                _ = read(id, &Src::of(&back, "a")).unwrap();
            }
            for i in 0..sample.len() {
                for x in [0u8, 1, 0x7f, 0xff] {
                    let mut lying = sample.clone();
                    lying[i] = x;
                    let back = Back::Mem(lying);
                    _ = read(id, &Src::of(&back, "a")).unwrap();
                }
            }
        }
    }
}
