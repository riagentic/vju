//! RAR archives, listed from their own headers — both generations: the
//! 1.5–4.x blocks and the RAR 5 ones. Names, sizes, methods, times,
//! what is encrypted, solid, split in volumes or guarded by a recovery
//! record; nothing is unpacked.

use crate::found::{self, Found, Item, Shape, Src, le};
use crate::schema::Listing;
use crate::sig::Hit;

/// The most headers one walk reads: a listing wall is no reason to read
/// a hostile file forever.
const BLOCKS: usize = 4_000_000;

/// The most of one header read: names and extra records, never data.
const HEAD: usize = 1 << 20;

/// By signature: a RAR behind a self-extractor's program is the core's
/// to name; here only what the core's own signature does not cover.
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// Read `id` from `src`; `None` when `id` is not this module's.
pub fn read(id: &str, src: &Src) -> Option<Result<Found, String>> {
    (id == "rar").then(|| rar(src))
}

fn rar(src: &Src) -> Result<Found, String> {
    // A self-extracting RAR keeps its archive behind a program: the
    // signature is looked for in the first megabyte.
    let head = src.at(0, HEAD);
    let at = head.windows(7).position(|w| w == b"Rar!\x1a\x07\x00" || w == b"Rar!\x1a\x07\x01");
    let at = at.ok_or("no RAR signature: not a RAR archive, or one older than RAR 1.5")?;
    let mut found = match head[at + 6] {
        0 => rar4(src, at as u64 + 7)?,
        _ => rar5(src, at as u64 + 8)?,
    };
    if at > 0 {
        found.kv("prefix", format!("{} (self-extracting: a program, then the archive)", crate::util::size(at as u64)));
    }
    Ok(found)
}

/// What the walk learns about the archive as a whole.
#[derive(Default)]
struct Whole {
    volume: bool,
    solid: bool,
    recovery: bool,
    locked: bool,
    encrypted_headers: bool,
    encrypted: usize,
    split: usize,
    comment: bool,
    ended: bool,
}

impl Whole {
    fn say(self, found: &mut Found, listing: &Listing) {
        if self.solid {
            found.kv("solid", "yes (members are packed as one stream)");
        }
        if self.volume {
            found.kv("volumes", "one volume of a multi-volume archive");
        }
        if self.recovery {
            found.kv("recovery record", "present");
        }
        if self.locked {
            found.kv("locked", "yes");
        }
        if self.comment {
            found.kv("comment", "present (packed)");
        }
        if self.encrypted > 0 {
            found.kv("encrypted", format!("{} of {} members", self.encrypted, listing.members));
        }
        if self.split > 0 {
            found.note(format!(
                "{} continue in or from another volume: their sizes here are this volume's part",
                crate::util::counted(self.split, "member", "members")
            ));
        }
        if self.encrypted_headers {
            found.note("its headers are encrypted: names and sizes cannot be read without the password");
        } else if !self.ended && !self.volume {
            found.note("the archive has no end block: it may be cut");
        }
    }
}

/// RAR 5's variable-length integer: 7 bits a byte, low first.
fn vint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..10 {
        let x = *b.get(*at)?;
        *at += 1;
        v |= u64::from(x & 0x7f) << (7 * i);
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

const HOSTS5: [&str; 2] = ["Windows", "Unix"];

fn rar5(src: &Src, mut pos: u64) -> Result<Found, String> {
    let mut found = Found { label: "RAR archive (RAR 5)".into(), ..Found::default() };
    let (mut listing, mut whole) = (Listing::default(), Whole::default());
    for _ in 0..BLOCKS {
        // A header is a few dozen bytes; one with a long name or many
        // extra records is read again, whole.
        let mut h = src.at(pos, 512);
        let mut at = 4usize;
        let Some(size) = vint(&h, &mut at) else { break };
        if at as u64 + size > h.len() as u64 {
            h = src.at(pos, (at as u64 + size).min(HEAD as u64) as usize);
        }
        let start = at;
        let Some(end) = start.checked_add(size as usize).filter(|e| *e <= h.len() && size > 0) else { break };
        let b = &h[..end];
        let (Some(kind), Some(flags)) = (vint(b, &mut at), vint(b, &mut at)) else { break };
        let extra = if flags & 1 != 0 { vint(b, &mut at).unwrap_or(0) as usize } else { 0 };
        let data = if flags & 2 != 0 { vint(b, &mut at).unwrap_or(0) } else { 0 };
        match kind {
            1 => {
                let f = vint(b, &mut at).unwrap_or(0);
                (whole.volume, whole.solid, whole.recovery, whole.locked) =
                    (f & 1 != 0, f & 4 != 0, f & 8 != 0, f & 16 != 0);
                if f & 2 != 0 {
                    found.kv("volume number", (vint(b, &mut at).unwrap_or(0) + 1).to_string());
                }
            }
            2 | 3 => {
                if let Some(item) = file5(b, at, extra, data, flags, kind == 3, &mut whole) {
                    match kind {
                        2 if found::full(&listing) => found::tally(&mut listing, item.size, item.packed),
                        2 => found::add(&mut listing, item),
                        _ => {}
                    }
                }
            }
            4 => {
                whole.encrypted_headers = true;
                break;
            }
            5 => {
                whole.ended = true;
                break;
            }
            _ => {}
        }
        pos = match pos.checked_add(end as u64).and_then(|p| p.checked_add(data)) {
            Some(p) if p <= src.size => p,
            _ => break,
        };
    }
    whole.say(&mut found, &listing);
    found.shape = Shape::List(listing, None);
    Ok(found)
}

/// One RAR 5 file or service header, from its type-specific fields.
fn file5(
    b: &[u8],
    mut at: usize,
    extra: usize,
    data: u64,
    flags: u64,
    service: bool,
    whole: &mut Whole,
) -> Option<Item> {
    let fflags = vint(b, &mut at)?;
    let size = vint(b, &mut at)?;
    let attrs = vint(b, &mut at)?;
    let mtime = if fflags & 2 != 0 { le(b, at, 4).inspect(|_| at += 4) } else { None };
    if fflags & 4 != 0 {
        at += 4;
    }
    let info = vint(b, &mut at)?;
    let host = vint(b, &mut at)?;
    let name_len = vint(b, &mut at)? as usize;
    let name = String::from_utf8_lossy(found::span(b, at, name_len)?).into_owned();
    if service {
        match name.as_str() {
            "CMT" => whole.comment = true,
            "RR" => whole.recovery = true,
            _ => {}
        }
        return None;
    }
    let mut item = Item {
        name,
        size: if fflags & 8 != 0 { 0 } else { size },
        packed: data,
        dir: fflags & 1 != 0,
        time: mtime.map(|t| found::unix(t as i64)).unwrap_or_default(),
        ..Item::default()
    };
    let method = info >> 7 & 7;
    item.method = match method {
        0 => "stored".to_string(),
        m => format!("rar5 m{m}, {} dictionary", crate::util::size((128u64 << 10) << (info >> 10 & 15))),
    };
    item.mode = match host {
        1 => found::mode(attrs as u32),
        _ => dos_attrs(attrs as u32),
    };
    item.extra = HOSTS5.get(host as usize).copied().unwrap_or("").to_string();
    // The extra area: records of a size, a type and their own fields.
    let mut x = b.len().checked_sub(extra)?;
    while x < b.len() {
        let Some(len) = vint(b, &mut x) else { break };
        let Some(next) = x.checked_add(len as usize).filter(|n| *n <= b.len()) else { break };
        let mut p = x;
        match vint(&b[..next], &mut p) {
            Some(1) => item.encrypted = true,
            Some(3) => {
                // Times: flags say which are kept and whether as Unix
                // seconds or Windows 100 ns ticks.
                let tf = vint(&b[..next], &mut p).unwrap_or(0);
                if tf & 2 != 0 {
                    item.time = match tf & 1 != 0 {
                        true => le(b, p, 4).map(|t| found::unix(t as i64)),
                        false => le(b, p, 8).map(found::filetime),
                    }
                    .unwrap_or_default();
                }
            }
            Some(5) => {
                let kind = vint(&b[..next], &mut p).unwrap_or(0);
                let _flags = vint(&b[..next], &mut p);
                let n = vint(&b[..next], &mut p).unwrap_or(0) as usize;
                let target = String::from_utf8_lossy(found::span(&b[..next], p, n).unwrap_or_default()).into_owned();
                item.link = match kind {
                    4 => format!("hard link {target}"),
                    5 => format!("copy of {target}"),
                    _ => target,
                };
            }
            Some(6) => {
                let of = vint(&b[..next], &mut p).unwrap_or(0);
                let mut names = Vec::new();
                for bit in [1, 2] {
                    if of & bit != 0 {
                        let n = vint(&b[..next], &mut p).unwrap_or(0) as usize;
                        names.push(
                            String::from_utf8_lossy(found::span(&b[..next], p, n).unwrap_or_default()).into_owned(),
                        );
                        p += n;
                    }
                }
                item.owner = names.join("/");
            }
            _ => {}
        }
        x = next;
    }
    whole.encrypted += usize::from(item.encrypted);
    whole.split += usize::from(flags & 0x18 != 0);
    Some(item)
}

/// DOS attribute bits as their letters.
fn dos_attrs(a: u32) -> String {
    [(1, 'R'), (2, 'H'), (4, 'S'), (0x10, 'D'), (0x20, 'A')]
        .iter()
        .filter(|(bit, _)| a & bit != 0)
        .map(|(_, c)| *c)
        .collect()
}

/// A RAR 4 name: plain bytes, UTF-8, or — after a NUL — the same name's
/// Unicode form packed against the plain one.
fn name4(raw: &[u8], unicode: bool) -> String {
    let Some(nul) = raw.iter().position(|c| *c == 0).filter(|_| unicode) else {
        return match std::str::from_utf8(raw) {
            Ok(s) => s.to_string(),
            Err(_) => found::cp437(raw),
        };
    };
    let (plain, enc) = (&raw[..nul], &raw[nul + 1..]);
    let Some((high, enc)) = enc.split_first() else { return found::cp437(plain) };
    let high = u16::from(*high) << 8;
    let mut out: Vec<u16> = Vec::new();
    let (mut pos, mut flags, mut bits) = (0usize, 0u8, 0u8);
    while pos < enc.len() && out.len() < 4096 {
        if bits == 0 {
            flags = enc[pos];
            pos += 1;
            bits = 8;
        }
        let byte = |i: usize| u16::from(enc.get(i).copied().unwrap_or(0));
        match flags >> 6 {
            0 => {
                out.push(byte(pos));
                pos += 1;
            }
            1 => {
                out.push(byte(pos) | high);
                pos += 1;
            }
            2 => {
                out.push(byte(pos) | byte(pos + 1) << 8);
                pos += 2;
            }
            _ => {
                let len = byte(pos);
                pos += 1;
                if len & 0x80 != 0 {
                    let fix = byte(pos);
                    pos += 1;
                    for _ in 0..(len & 0x7f) + 2 {
                        let c = u16::from(plain.get(out.len()).copied().unwrap_or(0));
                        out.push((c + fix) & 0xff | high);
                    }
                } else {
                    for _ in 0..len + 2 {
                        out.push(u16::from(plain.get(out.len()).copied().unwrap_or(0)));
                    }
                }
            }
        }
        flags <<= 2;
        bits -= 2;
    }
    String::from_utf16_lossy(&out)
}

fn rar4(src: &Src, mut pos: u64) -> Result<Found, String> {
    const HOSTS: [&str; 6] = ["MS-DOS", "OS/2", "Windows", "Unix", "Mac OS", "BeOS"];
    let mut found = Found { label: "RAR archive (RAR 4)".into(), ..Found::default() };
    let (mut listing, mut whole) = (Listing::default(), Whole::default());
    for _ in 0..BLOCKS {
        let h = src.at(pos, 7);
        let (Some(kind), Some(flags), Some(size)) = (h.get(2).copied(), le(&h, 3, 2), le(&h, 5, 2)) else { break };
        if size < 7 {
            break;
        }
        let b = src.at(pos, size as usize);
        // A block with data says how much right after its seven bytes.
        let mut data = if flags & 0x8000 != 0 || kind == 0x74 || kind == 0x7a { le(&b, 7, 4).unwrap_or(0) } else { 0 };
        match kind {
            0x73 => {
                (whole.volume, whole.solid, whole.locked) = (flags & 1 != 0, flags & 8 != 0, flags & 4 != 0);
                whole.recovery |= flags & 0x40 != 0;
                whole.comment |= flags & 2 != 0;
                if flags & 0x80 != 0 {
                    whole.encrypted_headers = true;
                    break;
                }
            }
            0x74 | 0x7a => {
                let (
                    Some(mut unpacked),
                    Some(host),
                    Some(ftime),
                    Some(version),
                    Some(method),
                    Some(name_len),
                    Some(attrs),
                ) = (le(&b, 11, 4), b.get(15), le(&b, 20, 4), b.get(24), b.get(25), le(&b, 26, 2), le(&b, 28, 4))
                else {
                    break;
                };
                let mut at = 32usize;
                if flags & 0x100 != 0 {
                    data |= le(&b, 32, 4).unwrap_or(0) << 32;
                    unpacked |= le(&b, 36, 4).unwrap_or(0) << 32;
                    at = 40;
                }
                let raw = found::span(&b, at, name_len as usize).unwrap_or_default();
                if kind == 0x7a {
                    match raw {
                        b"CMT" => whole.comment = true,
                        b"RR" => whole.recovery = true,
                        _ => {}
                    }
                } else if found::full(&listing) {
                    found::tally(&mut listing, unpacked, data);
                } else {
                    let dir = flags & 0xe0 == 0xe0;
                    let encrypted = flags & 4 != 0;
                    whole.encrypted += usize::from(encrypted);
                    whole.split += usize::from(flags & 3 != 0);
                    found::add(
                        &mut listing,
                        Item {
                            name: name4(raw, flags & 0x200 != 0).replace('\\', "/"),
                            size: unpacked,
                            packed: data,
                            method: match method {
                                0x30 => "stored".into(),
                                m @ 0x31..=0x35 => format!("rar{}.{} m{}", version / 10, version % 10, m - 0x30),
                                m => format!("method {m:#x}"),
                            },
                            dir,
                            encrypted,
                            time: found::dos((ftime >> 16) as u16, ftime as u16),
                            mode: if *host == 3 { found::mode(attrs as u32) } else { dos_attrs(attrs as u32) },
                            extra: HOSTS.get(usize::from(*host)).copied().unwrap_or("").to_string(),
                            ..Item::default()
                        },
                    );
                }
            }
            0x78 => whole.recovery = true,
            0x7b => {
                whole.ended = true;
                break;
            }
            _ => {}
        }
        pos = match pos.checked_add(size).and_then(|p| p.checked_add(data)) {
            Some(p) if p <= src.size => p,
            _ => break,
        };
    }
    whole.say(&mut found, &listing);
    found.shape = Shape::List(listing, None);
    Ok(found)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::found::Back;

    fn v(mut n: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let x = (n & 0x7f) as u8;
            n >>= 7;
            out.push(if n > 0 { x | 0x80 } else { x });
            if n == 0 {
                return out;
            }
        }
    }

    /// One RAR 5 block: its CRC, size, type, flags and fields, then data.
    fn block5(kind: u64, fields: &[u8], extra: &[u8], data: &[u8]) -> Vec<u8> {
        let flags = u64::from(!extra.is_empty()) | if data.is_empty() { 0 } else { 2 };
        let mut body = [v(kind), v(flags)].concat();
        if !extra.is_empty() {
            body.extend(v(extra.len() as u64));
        }
        if !data.is_empty() {
            body.extend(v(data.len() as u64));
        }
        body.extend_from_slice(fields);
        body.extend_from_slice(extra);
        let sized = [v(body.len() as u64), body].concat();
        [found::crc32(&sized).to_le_bytes().to_vec(), sized, data.to_vec()].concat()
    }

    /// A RAR 5 archive of a stored file, a folder, a symbolic link, an
    /// encrypted member and a comment (without the comment, `7z l` reads
    /// the same names, sizes, methods, link and encryption).
    pub(crate) fn rar5_sample() -> Vec<u8> {
        let file = |name: &str, flags: u64, size: u64, attrs: u64, info: u64| {
            [v(flags | 2 | 4), v(size), v(attrs), 86_400u32.to_le_bytes().to_vec(), vec![0; 4], v(info), v(1)]
                .concat()
                .into_iter()
                .chain(v(name.len() as u64))
                .chain(name.bytes())
                .collect::<Vec<u8>>()
        };
        let link = [v(5), v(1), v(0), v(9)].concat().into_iter().chain(*b"hello.txt").collect::<Vec<u8>>();
        let link = [v(link.len() as u64), link].concat();
        // Encryption: version, flags, the KDF count, a salt and an IV.
        let crypt = [v(1), v(0), v(0), vec![15; 33]].concat();
        let crypt = [v(crypt.len() as u64), crypt].concat();
        [
            b"Rar!\x1a\x07\x01\x00".to_vec(),
            block5(1, &v(4 | 8), &[], &[]),
            block5(2, &file("docs/hello.txt", 0, 5, 0o100644, 0), &[], b"hello"),
            block5(2, &file("docs", 1, 0, 0o040755, 0), &[], &[]),
            block5(2, &file("docs/link", 0, 0, 0o120777, 0), &link, &[]),
            block5(2, &file("secret.bin", 0, 4000, 0o100600, 3 << 7 | 2 << 10), &crypt, b"0123456789"),
            block5(3, &file("CMT", 0, 2, 0, 0), &[], b"hi"),
            block5(5, &v(0), &[], &[]),
        ]
        .concat()
    }

    #[test]
    fn a_rar5_lists_its_members_from_its_headers() {
        let back = Back::Mem(rar5_sample());
        let f = read("rar", &Src::of(&back, "a.rar")).unwrap().unwrap();
        let l = f.listing().unwrap();
        assert_eq!((l.members, l.size, l.packed), (4, 4005, 15));
        let e = &l.entries;
        assert_eq!((e[0].name.as_str(), e[0].size, e[0].method.as_str()), ("docs/hello.txt", 5, "stored"));
        assert_eq!(e[0].note, "1970-01-02 00:00:00 UTC · -rw-r--r-- · Unix");
        assert_eq!(e[1].method, "folder");
        assert_eq!(e[2].method, "link → hello.txt");
        assert_eq!(e[3].method, "rar5 m3, 512.0 KB dictionary, encrypted");
        let meta = |k: &str| f.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
        assert!(meta("solid").is_some() && meta("recovery record").is_some() && meta("comment").is_some());
        assert_eq!(meta("encrypted"), Some("1 of 4 members"));
        assert_eq!(f.label, "RAR archive (RAR 5)");
    }

    /// One RAR 4 file block.
    fn file4(name: &[u8], flags: u16, data: &[u8], unpacked: u32, method: u8, attrs: u32) -> Vec<u8> {
        let size = 32 + name.len() as u16;
        let mut b = vec![0, 0, 0x74];
        b.extend_from_slice(&(flags | 0x8000).to_le_bytes());
        b.extend_from_slice(&size.to_le_bytes());
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(&unpacked.to_le_bytes());
        b.push(3);
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&0x5a8f_4c20u32.to_le_bytes());
        b.extend_from_slice(&[29, method]);
        b.extend_from_slice(&(name.len() as u16).to_le_bytes());
        b.extend_from_slice(&attrs.to_le_bytes());
        b.extend_from_slice(name);
        b.extend_from_slice(data);
        b
    }

    pub(crate) fn rar4_sample() -> Vec<u8> {
        [
            b"Rar!\x1a\x07\x00".to_vec(),
            b"\0\0\x73\x09\x00\x0d\x00\0\0\0\0\0\0".to_vec(),
            file4(b"dir\\a.txt", 0, b"hello", 5, 0x30, 0o100644),
            // "ab" + U+00FC: the Unicode form packed against the plain one.
            file4(b"ab?\0\x00\xc0\x00\xfc", 0x204, b"xyz", 900, 0x33, 0o100600),
            file4(b"dir", 0xe0, b"", 0, 0x30, 0o040755),
            b"\0\0\x7b\0\0\x07\0".to_vec(),
        ]
        .concat()
    }

    #[test]
    fn a_rar4_lists_its_members_from_its_headers() {
        let back = Back::Mem(rar4_sample());
        let f = read("rar", &Src::of(&back, "a.rar")).unwrap().unwrap();
        let e = &f.listing().unwrap().entries;
        assert_eq!((e[0].name.as_str(), e[0].size, e[0].method.as_str()), ("dir/a.txt", 5, "stored"));
        assert_eq!(e[0].note, "2025-04-15 09:33:00 · -rw-r--r-- · Unix");
        assert_eq!((e[1].name.as_str(), e[1].size, e[1].packed), ("abü", 900, 3));
        assert_eq!(e[1].method, "rar2.9 m3, encrypted");
        assert_eq!(e[2].method, "folder");
        assert!(f.meta.iter().any(|(k, _)| k == "solid") && f.meta.iter().any(|(k, _)| k == "volumes"));
        assert!(f.notes.is_empty(), "{:?}", f.notes);
    }

    /// Encrypted headers are said; a cut or lying archive lists what is
    /// whole and never panics; a program before the archive is named.
    #[test]
    fn a_hostile_rar_is_never_a_panic() {
        for sample in [rar5_sample(), rar4_sample()] {
            for cut in 0..sample.len() {
                let back = Back::Mem(sample[..cut].to_vec());
                _ = read("rar", &Src::of(&back, "a.rar")).unwrap();
            }
            let mut junk = sample.clone();
            for i in (9..junk.len()).step_by(3) {
                junk[i] = 0xff;
            }
            let back = Back::Mem(junk);
            _ = read("rar", &Src::of(&back, "a.rar")).unwrap();
        }
        let locked = [b"Rar!\x1a\x07\x01\x00".to_vec(), block5(4, &v(0), &[], &[])].concat();
        let back = Back::Mem(locked);
        let f = read("rar", &Src::of(&back, "a.rar")).unwrap().unwrap();
        assert!(f.notes.iter().any(|n| n.contains("headers are encrypted")), "{:?}", f.notes);
        let sfx = [b"MZ a program".to_vec(), rar5_sample()].concat();
        let back = Back::Mem(sfx);
        let f = read("rar", &Src::of(&back, "a.exe")).unwrap().unwrap();
        assert_eq!(f.listing().unwrap().members, 4);
        assert!(f.meta.iter().any(|(k, _)| k == "prefix"));
        let back = Back::Mem(b"not a rar".to_vec());
        assert!(read("rar", &Src::of(&back, "a.rar")).unwrap().is_err());
    }
}
