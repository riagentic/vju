//! ZIP, and every ZIP-shaped document: the central directory read in
//! full — ZIP64, Unicode names, encryption, times, permissions, comments,
//! a program before the archive — and a member's bytes on request.

use crate::found::{self, Item, le};
use crate::schema::{Listing, MEMBER_CAP};

/// One member as the central directory describes it.
#[derive(Default)]
pub struct Member {
    pub name: String,
    pub size: u64,
    pub packed: u64,
    pub method: u16,
    /// The local header's position in the file.
    pub offset: usize,
    /// The general-purpose flags: bit 0 encrypted, bit 3 sizes follow
    /// the data, bit 11 the name is UTF-8.
    pub flags: u16,
    /// When it was changed: the Unix or NTFS time of its extra field
    /// (UTC), else the DOS date and time (local to its writer).
    pub time: String,
    /// The Unix mode, when a Unix wrote the entry; zero otherwise.
    pub mode: u32,
    /// `uid/gid`, when the Info-ZIP Unix extra field says them.
    pub owner: String,
    /// Its own comment.
    pub comment: String,
    /// AES (WinZip): the key's bits; zero when not so encrypted.
    pub aes: u16,
}

impl Member {
    /// Whether the member's bytes are encrypted (ZipCrypto or AES).
    pub fn encrypted(&self) -> bool {
        self.flags & 1 != 0
    }

    /// Whether the name says a folder.
    pub fn is_dir(&self) -> bool {
        self.name.ends_with('/')
    }

    /// Whether the member is a symbolic link (its bytes are the target).
    pub fn is_link(&self) -> bool {
        self.mode & 0o170000 == 0o120000
    }

    /// The compression's name; an AES entry names the one under it.
    pub fn method_name(&self) -> &'static str {
        method_name(self.method)
    }
}

/// A ZIP method's name (APPNOTE 4.4.5).
pub fn method_name(method: u16) -> &'static str {
    match method {
        0 => "stored",
        1 => "shrink",
        2..=5 => "reduce",
        6 => "implode",
        8 => "deflate",
        9 => "deflate64",
        12 => "bzip2",
        14 => "lzma",
        18 => "terse",
        19 => "lz77",
        93 => "zstd",
        94 => "mp3",
        95 => "xz",
        96 => "jpeg",
        97 => "wavpack",
        98 => "ppmd",
        99 => "aes",
        _ => "other",
    }
}

/// A ZIP directory walk's finding: the first members kept (the listing
/// wall), and the directory's true count and sums. A 2 GB ZIP can hold
/// tens of millions of directory records; keeping them all is a wall,
/// counting and summing them is free.
#[derive(Default)]
pub struct Directory {
    /// The kept members, in directory order, at most the member cap.
    pub members: Vec<Member>,
    /// How many records the directory holds, true past the cap.
    pub count: usize,
    /// The true sum of the members' sizes.
    pub size: u64,
    /// The true sum of the members' packed sizes.
    pub packed: u64,
    /// The archive's own comment.
    pub comment: String,
    /// Whether the directory is a ZIP64 one (past 4 GB or 65 535 members).
    pub zip64: bool,
    /// The bytes before the archive: a self-extractor's program, a CRX
    /// header. Zero for a plain ZIP.
    pub prefix: usize,
    /// How many members are encrypted, true past the cap.
    pub encrypted: usize,
    /// The disk this file is of a split archive (0 for a whole one), and
    /// the disk its directory starts on.
    pub disk: (u32, u32),
}

/// A member's name as text: UTF-8 when the flag says so or the bytes are
/// valid UTF-8 (most writers since 2010 set no flag), else code page 437,
/// the DOS default the format was born with.
fn name_of(raw: &[u8], utf8: bool) -> String {
    match std::str::from_utf8(raw) {
        Ok(s) => s.to_string(),
        Err(_) if utf8 => String::from_utf8_lossy(raw).into_owned(),
        Err(_) => found::cp437(raw),
    }
}

/// What a record's extra fields say: the ZIP64 sizes, a Unicode name, a
/// Unix or NTFS time, an owner, the AES strength and real method.
#[derive(Default)]
struct Extra {
    name: Option<String>,
    time: String,
    owner: String,
    aes: Option<(u16, u16)>,
}

/// Walk the extra fields of one record. `wide` are the 32-bit fields that
/// were all ones, in the order ZIP64 replaces them: size, packed, offset.
fn extras(mut x: &[u8], raw_name: &[u8], wide: [Option<&mut u64>; 3], keep: bool) -> Extra {
    let mut out = Extra::default();
    let mut wide = Some(wide);
    while let (Some(id), Some(len)) = (le(x, 0, 2), le(x, 2, 2)) {
        let Some(body) = x.get(4..4 + len as usize) else { break };
        match id {
            0x0001 => {
                let mut at = 0;
                for slot in wide.take().into_iter().flatten().flatten() {
                    if let Some(v) = le(body, at, 8) {
                        *slot = v;
                        at += 8;
                    }
                }
            }
            // Info-ZIP's Unicode path: a version, the CRC of the name it
            // replaces (a stale field is not believed), then UTF-8.
            0x7075 if keep && body.first() == Some(&1) && le(body, 1, 4) == Some(u64::from(found::crc32(raw_name))) => {
                out.name = std::str::from_utf8(&body[5..]).ok().map(str::to_string);
            }
            0x5455 if keep && body.first().is_some_and(|f| f & 1 != 0) => {
                if let Some(t) = le(body, 1, 4) {
                    out.time = found::unix(i64::from(t as i32));
                }
            }
            0x000a if keep && out.time.is_empty() && le(body, 4, 2) == Some(1) => {
                if let Some(t) = le(body, 8, 8) {
                    out.time = found::filetime(t);
                }
            }
            0x7875 if keep && body.first() == Some(&1) => {
                let n = usize::from(body.get(1).copied().unwrap_or(0));
                let m = usize::from(body.get(2 + n).copied().unwrap_or(0));
                if let (Some(uid), Some(gid)) = (le(body, 2, n.min(8)), le(body, 3 + n, m.min(8))) {
                    out.owner = format!("{uid}/{gid}");
                }
            }
            0x9901 => {
                if let (Some(strength), Some(method)) = (body.get(4), le(body, 5, 2)) {
                    out.aes = Some((64 + 64 * u16::from(*strength), method as u16));
                }
            }
            _ => {}
        }
        x = &x[4 + len as usize..];
    }
    out
}

/// A ZIP's central directory: the first members as they are stored (local
/// header sizes may be zero for a streamed entry; the directory's are
/// not), and the directory's true count and sums. ZIP64 records, a
/// self-extractor's program before the archive, Unicode names and the
/// extra fields' times are all read; the walk past the member cap reads
/// each record's sizes and moves on, never keeping its name.
pub fn zip_members(bytes: &[u8]) -> Result<Directory, String> {
    let tail_at = bytes.len().saturating_sub(66_000);
    let tail = &bytes[tail_at..];
    let eocd = tail_at
        + tail
            .windows(4)
            .rposition(|w| w == b"PK\x05\x06")
            .ok_or("no ZIP central directory: the file is cut or not a ZIP")?;
    let e = &bytes[eocd..];
    let field = |at: usize, n: usize| le(e, at, n).ok_or("the ZIP's end record is cut");
    let mut dir = Directory { disk: (field(4, 2)? as u32, field(6, 2)? as u32), ..Directory::default() };
    let (mut cd_size, mut cd) = (field(12, 4)?, field(16, 4)?);
    let comment_len = field(20, 2)? as usize;
    dir.comment = name_of(e.get(22..22 + comment_len).unwrap_or(&e[22.min(e.len())..]), false).trim().to_string();
    // ZIP64: a locator just before the end record points at the wide one.
    let mut end_of_cd = eocd;
    if let Some(at) = eocd.checked_sub(20).filter(|at| bytes[*at..].starts_with(b"PK\x06\x07")) {
        // The wide record sits where the locator says, or — behind a
        // prefix — right before the locator.
        let said = le(bytes, at + 8, 8).and_then(|v| usize::try_from(v).ok());
        let found = said
            .filter(|p| bytes.get(*p..).is_some_and(|b| b.starts_with(b"PK\x06\x06")))
            .or_else(|| bytes[..at].windows(4).rposition(|w| w == b"PK\x06\x06"));
        if let Some(r) = found
            && let (Some(size), Some(off)) = (le(bytes, r + 40, 8), le(bytes, r + 48, 8))
        {
            (cd_size, cd, dir.zip64, end_of_cd) = (size, off, true, r);
        }
    }
    // A self-extracting ZIP or a CRX has a prefix before the archive, and
    // its offsets count from the archive's start: the directory ends
    // where the end record begins, so its real start says the prefix.
    let cd = usize::try_from(cd).map_err(|_| "the ZIP's central directory is past the file: it is cut")?;
    let at_said = bytes.get(cd..).is_some_and(|b| b.starts_with(b"PK\x01\x02"));
    let real = usize::try_from(cd_size).ok().and_then(|n| end_of_cd.checked_sub(n));
    let shift = match real {
        Some(real) if !at_said && real >= cd && bytes[real..].starts_with(b"PK\x01\x02") => real - cd,
        _ => 0,
    };
    dir.prefix = if shift > 0 {
        shift
    } else {
        // Offsets already rewritten (`zip -A`): the prefix is whatever
        // precedes the first local header.
        match bytes.first() {
            Some(b'P') => 0,
            _ => bytes.windows(4).position(|w| w == b"PK\x03\x04").unwrap_or(0),
        }
    };
    let mut at = cd + shift;
    if at >= bytes.len() && cd_size > 0 {
        return Err("the ZIP's central directory is past the file: it is cut".into());
    }
    dir.members = Vec::with_capacity((field(10, 2)? as usize).min(MEMBER_CAP));
    while let Some(r) = bytes.get(at..at + 46).filter(|r| r.starts_with(b"PK\x01\x02")) {
        let n = |at: usize, n: usize| le(r, at, n).unwrap_or(0);
        let (name_len, extra_len, comment_len) = (n(28, 2) as usize, n(30, 2) as usize, n(32, 2) as usize);
        let name_at = at + 46;
        let raw_name = bytes.get(name_at..name_at + name_len).ok_or("the ZIP's names run past the file: it is cut")?;
        let extra = bytes.get(name_at + name_len..name_at + name_len + extra_len).unwrap_or_default();
        let (flags, method) = (n(8, 2) as u16, n(10, 2) as u16);
        let (mut packed, mut size, mut offset) = (n(20, 4), n(24, 4), n(42, 4));
        let keep = dir.members.len() < MEMBER_CAP;
        let wide = [
            (size == 0xffff_ffff).then_some(&mut size),
            (packed == 0xffff_ffff).then_some(&mut packed),
            (offset == 0xffff_ffff).then_some(&mut offset),
        ];
        let x = extras(extra, raw_name, wide, keep);
        dir.count += 1;
        dir.size = dir.size.saturating_add(size);
        dir.packed = dir.packed.saturating_add(packed);
        dir.encrypted += usize::from(flags & 1 != 0);
        if keep {
            // A Unix wrote the entry when the "made by" byte says 3: the
            // high half of its attributes is then the file's mode.
            let unix = n(5, 1) == 3;
            let comment = bytes.get(name_at + name_len + extra_len..name_at + name_len + extra_len + comment_len);
            dir.members.push(Member {
                name: x.name.unwrap_or_else(|| name_of(raw_name, flags & 0x800 != 0)),
                size,
                packed,
                method: x.aes.map_or(method, |(_, real)| real),
                offset: usize::try_from(offset).unwrap_or(usize::MAX).saturating_add(shift),
                flags,
                time: if x.time.is_empty() { found::dos(n(14, 2) as u16, n(12, 2) as u16) } else { x.time },
                mode: if unix { (n(38, 4) >> 16) as u32 } else { 0 },
                owner: x.owner,
                comment: comment.map(|c| name_of(c, flags & 0x800 != 0)).unwrap_or_default(),
                aes: x.aes.map_or(0, |(bits, _)| bits),
            });
        }
        at = name_at + name_len + extra_len + comment_len;
    }
    Ok(dir)
}

/// One kept member as a listing row: its method and what encrypts it
/// (ZipCrypto, the format's own weak cipher, or AES),
/// its time, its Unix permissions and owner, its comment; `link` is a
/// symbolic link's target.
fn row(m: Member, link: String) -> Item {
    let method = match (m.aes, m.encrypted()) {
        (0, true) => format!("{}, ZipCrypto", m.method_name()),
        (0, false) => m.method_name().to_string(),
        (bits, _) => format!("{}, AES-{bits}", m.method_name()),
    };
    Item {
        dir: m.is_dir() || m.mode & 0o170000 == 0o040000,
        link,
        size: m.size,
        packed: m.packed,
        method,
        time: m.time,
        mode: if m.mode == 0 { String::new() } else { found::mode(m.mode) },
        owner: m.owner,
        extra: m.comment,
        name: m.name,
        encrypted: false,
    }
}

/// A [`Directory`] as a listing: the kept members as rows, the true
/// count and sums. A symbolic link's bytes are its target, read when
/// they are short and open.
pub fn listing(bytes: &[u8], dir: Directory) -> Listing {
    let entries = dir
        .members
        .into_iter()
        .map(|m| {
            let link = match m.is_link() && m.size <= 4096 {
                true => member_bytes(bytes, &m).map(|t| String::from_utf8_lossy(&t).into_owned()).unwrap_or("?".into()),
                false if m.is_link() => "?".into(),
                false => String::new(),
            };
            row(m, link).entry()
        })
        .collect();
    Listing { entries, members: dir.count, size: dir.size, packed: dir.packed }
}

/// A ZIP's members: their names, sizes and methods — the first up to the
/// member cap, with the directory's true count and sums.
pub fn zip_entries(bytes: &[u8]) -> Result<Listing, String> {
    zip_members(bytes).map(|dir| listing(bytes, dir))
}

/// One ZIP member's bytes (stored, deflated, or packed with bzip2, zstd
/// or xz), read by the central directory's sizes (a streamed local header
/// carries none). Only a kept member is found: one past the member cap is
/// not in the listing, and its bytes are not worth the walk.
pub fn zip_read(bytes: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let member = zip_members(bytes)?
        .members
        .into_iter()
        .find(|m| m.name == name || m.name.trim_end_matches('/') == name)
        .ok_or_else(|| format!("{name}: no such member"))?;
    member_bytes(bytes, &member)
}

/// The bytes of a member already found in the directory.
pub fn member_bytes(bytes: &[u8], member: &Member) -> Result<Vec<u8>, String> {
    let name = &member.name;
    let at = member.offset;
    let (name_len, extra) = match (le(bytes, at.saturating_add(26), 2), le(bytes, at.saturating_add(28), 2)) {
        (Some(n), Some(x)) => (n as usize, x as usize),
        _ => return Err(format!("{name}: its local header is past the file")),
    };
    let data_at = at + 30 + name_len + extra;
    let raw = usize::try_from(member.packed)
        .ok()
        .and_then(|n| bytes.get(data_at..data_at.checked_add(n)?))
        .ok_or_else(|| format!("{name}: its bytes run past the file: it is cut"))?;
    if member.encrypted() {
        return Err(format!("{name}: encrypted, and this reader holds no password"));
    }
    match member.method {
        0 => Ok(raw.to_vec()),
        8 => inflate(raw),
        12 => crate::archive::bunzip2(raw),
        93 => crate::archive::unzstd(raw),
        95 => crate::archive::unxz(raw),
        m => Err(format!("{name}: compressed with method {m} ({}), which this reader does not open", method_name(m))),
    }
}

/// Raw DEFLATE (RFC 1951), for ZIP members and PDF streams. Bounded by
/// [`crate::util::EXPAND_CAP`]: a bomb is refused, never loaded.
pub fn inflate(raw: &[u8]) -> Result<Vec<u8>, String> {
    crate::util::expand(flate2::read::DeflateDecoder::new(raw), "deflate")
}

/// Raw DEFLATE wrapped in gzip's header and trailer (RFC 1952). Bounded by
/// [`crate::util::EXPAND_CAP`].
pub fn gunzip(raw: &[u8]) -> Result<Vec<u8>, String> {
    crate::util::expand(flate2::read::GzDecoder::new(raw), "gzip")
}

/// A TAR's members (see [`crate::tar::list`]): the first up to the member
/// cap, and the true count and sums.
pub fn tar_entries(bytes: &[u8]) -> Result<Listing, String> {
    crate::tar::list(bytes).map(|t| t.listing)
}

/// A whole file's bytes, read once (a reader is one process per file):
/// the crate's one door for whole reads, so the parse cap always holds.
pub fn slurp(path: &std::path::Path) -> Result<Vec<u8>, String> {
    crate::read_file(path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A stored ZIP of one file, made here so the test needs no fixture.
    pub(crate) fn stored_zip(name: &str, data: &[u8]) -> Vec<u8> {
        stored_members(&[(name, data)])
    }

    /// A stored ZIP of several files, in the order given.
    pub(crate) fn stored_members(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data) in members {
            let local_at = out.len() as u32;
            // What a local header and a directory record share: version,
            // flags, method (stored), time, date, CRC, sizes, name length.
            let mut shared = vec![20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            shared.extend_from_slice(&crc32(data).to_le_bytes());
            shared.extend_from_slice(&(data.len() as u32).to_le_bytes());
            shared.extend_from_slice(&(data.len() as u32).to_le_bytes());
            shared.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&shared);
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&[20, 0]);
            cd.extend_from_slice(&shared);
            cd.extend_from_slice(&[0; 12]);
            cd.extend_from_slice(&local_at.to_le_bytes());
            cd.extend_from_slice(name.as_bytes());
        }
        let cd_at = out.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(members.len() as u16).to_le_bytes());
        out.extend_from_slice(&(members.len() as u16).to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_at.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out
    }

    /// A stored ZIP of `n` empty members, made here so the test needs no
    /// fixture: every local header and directory record is the minimum a
    /// walk can chew on.
    pub(crate) fn stored_zips(n: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for i in 0..n {
            let name = format!("f{i}");
            let local_at = out.len();
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&[20, 0]); // version
            out.extend_from_slice(&[0, 0]); // flags
            out.extend_from_slice(&[0, 0]); // method: stored
            out.extend_from_slice(&[0, 0]); // time
            out.extend_from_slice(&[0, 0]); // date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc
            out.extend_from_slice(&0u32.to_le_bytes()); // compressed size
            out.extend_from_slice(&0u32.to_le_bytes()); // size
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&[0, 0]); // extra length
            out.extend_from_slice(name.as_bytes());
            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&[20, 0, 20, 0]); // versions
            cd.extend_from_slice(&[0, 0]); // flags
            cd.extend_from_slice(&[0, 0]); // method
            cd.extend_from_slice(&[0, 0]); // time
            cd.extend_from_slice(&[0, 0]); // date
            cd.extend_from_slice(&0u32.to_le_bytes()); // crc
            cd.extend_from_slice(&0u32.to_le_bytes()); // compressed size
            cd.extend_from_slice(&0u32.to_le_bytes()); // size
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&[0; 12]); // comment length, disk, attributes
            cd.extend_from_slice(&(local_at as u32).to_le_bytes());
            cd.extend_from_slice(name.as_bytes());
        }
        let cd_at = out.len();
        out.extend_from_slice(&cd);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0, 0, 0, 0]); // disk numbers
        out.extend_from_slice(&(n as u16).to_le_bytes());
        out.extend_from_slice(&(n as u16).to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&(cd_at as u32).to_le_bytes());
        out.extend_from_slice(&[0, 0]); // comment length
        out
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for b in data {
            c ^= *b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
            }
        }
        !c
    }

    #[test]
    fn a_stored_zip_lists_and_reads_its_member() {
        let zip = stored_zip("hello.txt", b"hi there");
        let found = zip_entries(&zip).unwrap();
        assert_eq!(found.entries.len(), 1);
        assert_eq!((found.entries[0].name.as_str(), found.entries[0].size), ("hello.txt", 8));
        assert_eq!(found.members, 1);
        assert_eq!(zip_read(&zip, "hello.txt").unwrap(), b"hi there");
    }

    /// Past the member cap the walk still counts and sums: a 2 GB ZIP can
    /// hold tens of millions of directory records, and keeping them all
    /// would be a wall — knowing them is free.
    #[test]
    fn a_huge_zip_directory_is_kept_to_the_member_cap() {
        let n = crate::schema::MEMBER_CAP + 137;
        let zip = stored_zips(n);
        let found = zip_entries(&zip).unwrap();
        assert_eq!(found.entries.len(), crate::schema::MEMBER_CAP, "only the first are kept");
        assert_eq!(found.members, n, "the true count");
        assert_eq!(found.size, 0);
        assert!(zip_read(&zip, "f0").is_ok(), "a kept member still reads");
        assert!(zip_read(&zip, &format!("f{}", n - 1)).is_err(), "one past the cap does not read");
    }

    /// One directory record with everything a writer may put in it: a
    /// CP437 name, a ZIP64 size, a Unix time and owner, AES, a Unix mode
    /// and a comment — behind a program, with an archive comment.
    #[test]
    fn a_directory_record_says_all_it_holds() {
        let name = b"\x81ber.txt";
        let mut extra = Vec::new();
        extra.extend_from_slice(b"\x01\x00\x08\x00");
        extra.extend_from_slice(&(5u64 << 32).to_le_bytes());
        extra.extend_from_slice(b"UT\x05\x00\x01\x80\x51\x01\x00");
        extra.extend_from_slice(b"ux\x0b\x00\x01\x04\xe8\x03\x00\x00\x04\x64\x00\x00\x00");
        extra.extend_from_slice(b"\x01\x99\x07\x00\x02\x00AE\x03\x08\x00");
        let mut cd = b"PK\x01\x02\x14\x03\x14\x00\x01\x00\x63\x00".to_vec();
        cd.extend_from_slice(&[0; 8]); // time, date, crc
        cd.extend_from_slice(&7u32.to_le_bytes()); // packed
        cd.extend_from_slice(&u32::MAX.to_le_bytes()); // size: in the ZIP64 field
        cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
        cd.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        cd.extend_from_slice(&2u16.to_le_bytes()); // comment
        cd.extend_from_slice(&[0; 4]);
        cd.extend_from_slice(&(0o100640u32 << 16).to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(name);
        cd.extend_from_slice(&extra);
        cd.extend_from_slice(b"hi");
        let mut zip = b"MZ a program before the archive ".to_vec();
        let prefix = zip.len();
        zip.extend_from_slice(b"PK\x03\x04");
        zip.extend_from_slice(&[0; 26]);
        let cd_at = (zip.len() - prefix) as u32;
        zip.extend_from_slice(&cd);
        zip.extend_from_slice(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
        zip.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        zip.extend_from_slice(&cd_at.to_le_bytes());
        zip.extend_from_slice(b"\x05\x00hello");
        let dir = zip_members(&zip).unwrap();
        assert_eq!((dir.prefix, dir.comment.as_str(), dir.encrypted, dir.size), (prefix, "hello", 1, 5 << 32));
        let m = &dir.members[0];
        assert_eq!((m.name.as_str(), m.size, m.method, m.aes, m.offset), ("über.txt", 5 << 32, 8, 256, prefix));
        assert_eq!(
            (m.time.as_str(), m.owner.as_str(), m.comment.as_str()),
            ("1970-01-02 00:00:00 UTC", "1000/100", "hi")
        );
        assert!(member_bytes(&zip, m).unwrap_err().contains("encrypted"));
        let e = &listing(&zip, zip_members(&zip).unwrap()).entries[0];
        assert_eq!(e.method, "deflate, AES-256");
        assert_eq!(e.note, "1970-01-02 00:00:00 UTC · -rw-r----- · 1000/100 · hi");
    }

    /// A directory that lies — an end record with no directory, sizes
    /// past the file — is an error or a short listing, never a panic.
    #[test]
    fn a_lying_directory_is_refused_without_a_panic() {
        let zip = stored_zip("a.txt", b"hello");
        for cut in 0..zip.len() {
            _ = zip_members(&zip[..cut]);
            _ = zip_read(&zip[cut..], "a.txt");
        }
        let mut lying = zip.clone();
        let n = lying.len();
        lying[n - 6..n - 2].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(zip_members(&lying).is_err() || zip_members(&lying).unwrap().count <= 1);
        assert!(zip_members(b"PK\x05\x06").is_err());
    }

    #[test]
    fn a_streamed_entry_reads_by_its_central_sizes() {
        let mut zip = stored_zip("streamed.txt", b"hello");
        zip[6..8].copy_from_slice(&8u16.to_le_bytes()); // bit 3: sizes follow
        zip[18..22].copy_from_slice(&0u32.to_le_bytes());
        zip[22..26].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(zip_read(&zip, "streamed.txt").unwrap(), b"hello");
    }

    #[test]
    fn a_deflate_stream_round_trips_through_the_cap() {
        use std::io::Write as _;
        let mut packed = Vec::new();
        let mut enc = flate2::write::DeflateEncoder::new(&mut packed, flate2::Compression::default());
        enc.write_all(b"hello hello hello").unwrap();
        enc.finish().unwrap();
        assert_eq!(inflate(&packed).unwrap(), b"hello hello hello");
    }
}
