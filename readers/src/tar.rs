//! TAR, in every dialect a person meets: v7, ustar, pax (long names,
//! big sizes, exact times, global headers) and GNU (long names and
//! links, base-256 numbers, sparse files, volume labels).

use crate::found::{self, Item, cstr};
use crate::schema::Listing;

/// A TAR walk's finding: the listing, and what the headers were.
#[derive(Default)]
pub struct Tar {
    pub listing: Listing,
    /// The dialect the headers speak: `pax`, `GNU`, `ustar` or `v7`.
    pub dialect: &'static str,
    /// A pax global header's comment, a GNU volume label: said once.
    pub notes: Vec<String>,
}

/// A number field: octal text, or — its first bit set — a big-endian
/// base-256 number (GNU, for sizes past 8 GB and ids past 2 097 151).
fn number(b: &[u8]) -> u64 {
    match b.first() {
        Some(x) if x & 0x80 != 0 => {
            b[1..].iter().fold(u64::from(x & 0x7f), |acc, c| acc.wrapping_shl(8) | u64::from(*c))
        }
        _ => u64::from_str_radix(cstr(b).trim_start_matches('0'), 8).unwrap_or(0),
    }
}

/// Whether a 512-byte block is a TAR header by its own checksum: the sum
/// of its bytes with the checksum field read as spaces.
pub fn is_header(h: &[u8]) -> bool {
    if h.len() < 512 || h[..100].iter().all(|b| *b == 0) {
        return false;
    }
    let sum: u32 =
        h[..512].iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { u32::from(*b) }).sum();
    !cstr(&h[148..156]).is_empty() && u64::from(sum) == number(&h[148..156])
}

/// What pax records and GNU long-name members say of the member that
/// follows them (or, global, of every member after).
#[derive(Clone, Default)]
struct Over {
    path: Option<String>,
    link: Option<String>,
    size: Option<u64>,
    mtime: Option<i64>,
    uid: Option<String>,
    gid: Option<String>,
    uname: Option<String>,
    gname: Option<String>,
    /// A sparse file's real size and name (`GNU.sparse.*`).
    real: Option<u64>,
}

/// Apply a pax extended header's records (`<len> <key>=<value>\n`).
fn pax(data: &[u8], over: &mut Over, notes: &mut Vec<String>) {
    let mut rest = data;
    while let Some(space) = rest.iter().take(12).position(|c| *c == b' ') {
        let Some(len) = std::str::from_utf8(&rest[..space]).ok().and_then(|n| n.parse::<usize>().ok()) else { break };
        let Some(record) = rest.get(space + 1..len).filter(|_| len > space + 1) else { break };
        let record = String::from_utf8_lossy(record);
        if let Some((key, value)) = record.trim_end_matches('\n').split_once('=') {
            let value = value.to_string();
            match key {
                "path" => over.path = Some(value),
                "linkpath" => over.link = Some(value),
                "size" => over.size = value.parse().ok(),
                "mtime" => over.mtime = value.split('.').next().and_then(|s| s.parse().ok()),
                "uid" => over.uid = Some(value),
                "gid" => over.gid = Some(value),
                "uname" => over.uname = Some(value),
                "gname" => over.gname = Some(value),
                "GNU.sparse.realsize" | "GNU.sparse.size" => over.real = value.parse().ok(),
                "GNU.sparse.name" => over.path = Some(value),
                "comment" if notes.len() < 4 => notes.push(format!("pax comment: {value}")),
                _ => {}
            }
        }
        rest = &rest[len..];
    }
}

/// One real member of a TAR (not a header about another): its 512-byte
/// header, its bytes, and what the headers before it said.
pub struct Member<'a> {
    h: &'a [u8],
    /// The member's bytes (cut when the archive is).
    pub data: &'a [u8],
    /// The size the headers say (the data's length in the archive).
    pub size: u64,
    over: Over,
}

impl Member<'_> {
    /// The type flag: `0` a file, `5` a folder, `2` a symbolic link…
    pub fn kind(&self) -> u8 {
        self.h[156]
    }

    /// The whole name: a pax path or a GNU long name, else the ustar
    /// prefix and name.
    pub fn name(&self) -> String {
        if let Some(path) = &self.over.path {
            return path.clone();
        }
        let name = cstr(&self.h[0..100]);
        // GNU's old header keeps other things where ustar keeps a prefix.
        let prefix = if &self.h[257..263] == b"ustar\0" { cstr(&self.h[345..500]) } else { String::new() };
        if prefix.is_empty() { name } else { format!("{prefix}/{name}") }
    }

    fn item(&self) -> Item {
        let h = self.h;
        let kind = self.kind();
        let link = match &self.over.link {
            Some(l) => l.clone(),
            None => cstr(&h[157..257]),
        };
        let who = |over: &Option<String>, name: &[u8], id: &[u8]| {
            over.clone().unwrap_or_else(|| match cstr(name) {
                n if n.is_empty() => number(id).to_string(),
                n => n,
            })
        };
        let owner = format!(
            "{}/{}",
            who(&self.over.uname.clone().or(self.over.uid.clone()), &h[265..297], &h[108..116]),
            who(&self.over.gname.clone().or(self.over.gid.clone()), &h[297..329], &h[116..124])
        );
        // A sparse file's real size: pax says it, or GNU's old header at 483.
        let real = self.over.real.or_else(|| (kind == b'S').then(|| number(&h[483..495])));
        let file_bits = match kind {
            b'5' => 0o040000,
            b'2' => 0o120000,
            b'3' => 0o020000,
            b'4' => 0o060000,
            b'6' => 0o010000,
            _ => 0o100000,
        };
        Item {
            name: self.name(),
            size: real.unwrap_or(self.size),
            packed: self.size,
            method: match (kind, real) {
                (b'1', _) => String::new(),
                (_, Some(_)) => "sparse".into(),
                (b'3', _) => "character device".into(),
                (b'4', _) => "block device".into(),
                (b'6', _) => "fifo".into(),
                (b'M', _) => "continued from another volume".into(),
                _ => "stored".into(),
            },
            dir: kind == b'5'
                || (kind == 0 || kind == b'0') && cstr(&h[0..100]).ends_with('/') && self.over.path.is_none(),
            link: match kind {
                b'1' => format!("hard link {link}"),
                b'2' => link,
                _ => String::new(),
            },
            time: found::unix(self.over.mtime.unwrap_or(number(&h[136..148]) as i64)),
            mode: found::mode(number(&h[100..108]) as u32 & 0o7777 | file_bits),
            owner,
            ..Item::default()
        }
    }
}

/// Walk a TAR's real members in order: `each` sees one and says whether
/// to go on. Headers about other members (pax, GNU long names) are
/// applied, never shown. Returns the dialect and what the global headers
/// said.
pub fn walk<'a>(bytes: &'a [u8], mut each: impl FnMut(Member<'a>) -> bool) -> (&'static str, Vec<String>) {
    let (mut dialect, mut notes) = ("v7", Vec::new());
    let (mut global, mut next) = (Over::default(), None::<Over>);
    let mut at = 0usize;
    while let Some(h) = bytes.get(at..at.saturating_add(512)) {
        if h.iter().all(|b| *b == 0) {
            break;
        }
        if &h[257..262] == b"ustar" && dialect == "v7" {
            dialect = if &h[262..265] == b"  \0" { "GNU" } else { "ustar" };
        }
        let over = next.take().unwrap_or_else(|| global.clone());
        let size = over.size.unwrap_or_else(|| number(&h[124..136]));
        let data_at = at.saturating_add(512);
        let end = usize::try_from(size).ok().and_then(|n| data_at.checked_add(n)).unwrap_or(usize::MAX);
        let data = &bytes[data_at.min(bytes.len())..end.min(bytes.len())];
        at = end.checked_add(511).map_or(usize::MAX, |e| e / 512 * 512);
        match h[156] {
            b'x' | b'X' => {
                dialect = "pax";
                let mut o = Over { size: None, ..over };
                pax(data, &mut o, &mut notes);
                next = Some(o);
            }
            b'g' => {
                dialect = "pax";
                pax(data, &mut global, &mut notes);
            }
            b'L' => next = Some(Over { path: Some(cstr(data)), size: None, ..over }),
            b'K' => next = Some(Over { link: Some(cstr(data)), size: None, ..over }),
            b'V' => notes.push(format!("volume label: {}", cstr(&h[0..100]))),
            _ => {
                if !each(Member { h, data, size, over: Over { size: None, ..over } }) {
                    break;
                }
            }
        }
    }
    (dialect, notes)
}

/// A TAR's members: each with its size, time, permissions, owner and
/// link target — the first up to the member cap, and the true count and
/// sums. Past the cap the walk reads sizes alone, never a name.
pub fn list(bytes: &[u8]) -> Result<Tar, String> {
    let mut listing = Listing::default();
    let (dialect, notes) = walk(bytes, |m| {
        if found::full(&listing) {
            found::tally(&mut listing, if m.kind() == b'5' { 0 } else { m.size }, m.size);
        } else {
            found::add(&mut listing, m.item());
        }
        true
    });
    Ok(Tar { listing, dialect, notes })
}

/// The bytes of the first member whose name `want` accepts, and that
/// name: a package's manifest, read without unpacking anything else.
pub fn member(bytes: &[u8], want: impl Fn(&str) -> bool) -> Option<(String, &[u8])> {
    let mut hit = None;
    let mut seen = 0usize;
    walk(bytes, |m| {
        seen += 1;
        let name = m.name();
        if matches!(m.kind(), 0 | b'0' | b'7') && want(name.trim_start_matches("./")) {
            hit = Some((name, m.data));
        }
        hit.is_none() && seen < crate::schema::MEMBER_CAP
    });
    hit
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One TAR header block and its padded data: a ustar member of the
    /// given type, made here so the tests need no fixture.
    pub(crate) fn block(name: &str, kind: u8, data: &[u8], link: &str) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..108].copy_from_slice(b"0000755\0");
        h[108..116].copy_from_slice(b"0001750\0");
        h[116..124].copy_from_slice(b"0001750\0");
        h[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        h[136..148].copy_from_slice(format!("{:011o}\0", 86_400).as_bytes());
        h[156] = kind;
        h[157..157 + link.len()].copy_from_slice(link.as_bytes());
        h[257..265].copy_from_slice(b"ustar\x0000");
        h[265..269].copy_from_slice(b"root");
        h[297..302].copy_from_slice(b"wheel");
        let sum: u32 =
            h.iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { u32::from(*b) }).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        h.extend_from_slice(data);
        h.resize(512 + data.len().div_ceil(512) * 512, 0);
        h
    }

    /// A TAR of files, closed by its two empty blocks.
    pub(crate) fn tar(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut t: Vec<u8> = members.iter().flat_map(|(name, data)| block(name, b'0', data, "")).collect();
        t.resize(t.len() + 1024, 0);
        t
    }

    #[test]
    fn a_ustar_member_says_its_time_mode_owner_and_link() {
        let mut t = block("bin/", b'5', b"", "");
        t.extend(block("bin/sh", b'2', b"", "dash"));
        t.extend(block("bin/dash", b'0', b"#!elf", ""));
        t.extend(block("bin/ash", b'1', b"", "bin/dash"));
        let found = list(&t).unwrap();
        let e = &found.listing.entries;
        assert_eq!(found.dialect, "ustar");
        assert_eq!((e[0].name.as_str(), e[0].method.as_str()), ("bin/", "folder"));
        assert_eq!(e[1].method, "link → dash");
        assert_eq!(e[1].note, "1970-01-02 00:00:00 UTC · lrwxr-xr-x · root/wheel");
        assert_eq!((e[2].size, e[2].method.as_str()), (5, "stored"));
        assert_eq!(e[3].method, "link → hard link bin/dash");
        assert_eq!((found.listing.members, found.listing.size), (4, 5));
        assert!(is_header(&t) && !is_header(&[7u8; 512]) && !is_header(&[0u8; 512]));
        assert_eq!(member(&t, |n| n == "bin/dash").unwrap().1, b"#!elf");
        assert!(member(&t, |n| n == "nope").is_none());
    }

    /// pax says a long path, a size and a time for the next member; GNU
    /// says a long name in a member of its own; a base-256 size reads.
    #[test]
    fn pax_and_gnu_headers_name_the_member_after_them() {
        let long = format!("{}/file.txt", "d".repeat(150));
        // A pax record: its own length (digits included), a space, `k=v\n`.
        let record = |k: &str, v: &str| {
            let body = format!(" {k}={v}\n");
            let mut len = body.len() + 1;
            while body.len() + len.to_string().len() != len {
                len = body.len() + len.to_string().len();
            }
            format!("{len}{body}")
        };
        let x = [record("path", &long), record("mtime", "172800.5"), record("uname", "ada")].concat();
        let mut t = block("pax_global_header", b'g', record("comment", "abc123").as_bytes(), "");
        t.extend(block("PaxHeaders/file.txt", b'x', x.as_bytes(), ""));
        t.extend(block("file.txt", b'0', b"hello", ""));
        let gnu_name = format!("{}/gnu.txt\0", "g".repeat(120));
        t.extend(block("././@LongLink", b'L', gnu_name.as_bytes(), ""));
        t.extend(block("gggg", b'0', b"hi", ""));
        let found = list(&t).unwrap();
        let e = &found.listing.entries;
        assert_eq!(found.dialect, "pax");
        assert_eq!(found.notes, ["pax comment: abc123"]);
        assert_eq!(e.len(), 2, "headers about members are not members");
        assert_eq!((e[0].name.as_str(), e[0].size), (long.as_str(), 5));
        assert!(e[0].note.starts_with("1970-01-03 00:00:00 UTC") && e[0].note.contains("ada/wheel"), "{}", e[0].note);
        assert_eq!(e[1].name, gnu_name.trim_end_matches('\0'));
        assert_eq!(number(b"\x80\0\0\0\0\0\0\x02\0\0\0\0"), 2 << 32);
        assert_eq!(number(b"0000644\0"), 0o644);
    }

    /// A header that lies about its size ends the walk, never a panic.
    #[test]
    fn a_lying_size_ends_the_walk() {
        let mut t = block("a", b'0', b"x", "");
        t[124..136].copy_from_slice(b"\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff");
        t.extend(block("b", b'0', b"y", ""));
        let found = list(&t).unwrap();
        assert_eq!(found.listing.members, 1);
        assert!(list(b"short").unwrap().listing.entries.is_empty());
    }
}
