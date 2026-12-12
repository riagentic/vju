//! What an archive-family reader works from ([`Src`]: any bytes, read by
//! offset, never loaded whole unless asked) and what it answers with
//! ([`Found`]: facts, notes and one shape — a listing, a table, parts or
//! text). Every helper here is checked: a file may be any bytes, of any
//! length, and no offset or length it claims is trusted.

use crate::schema::{Entry, Listing, MEMBER_CAP, Peek, Section, utc};
use std::borrow::Cow;

/// The most one [`Src::at`] call returns: a length a header claims is
/// never an allocation of that size.
pub const READ_CAP: usize = 64 << 20;

/// Where the bytes are: a file on disk, bytes in hand (a decoded stream,
/// a test's sample), or a mapping (a virtual disk's sectors, found block
/// by block). A mapping answers `(offset, length)` with up to `length`
/// bytes and says its own size.
pub enum Back<'a> {
    File(std::fs::File),
    Mem(Vec<u8>),
    Map(Box<dyn Fn(u64, usize) -> Vec<u8> + 'a>, u64),
}

/// A window of a [`Back`]: the bytes a reader may ask for, by offset.
#[derive(Clone, Copy)]
pub struct Src<'a> {
    back: &'a Back<'a>,
    base: u64,
    /// The window's length in bytes.
    pub size: u64,
    /// The file's name (`a.tar.gz`), or what a nested stream would be
    /// called (`a.tar`); empty when there is none.
    pub name: &'a str,
}

impl<'a> Src<'a> {
    /// All of `back`, called `name`.
    pub fn of(back: &'a Back<'a>, name: &'a str) -> Self {
        let size = match back {
            Back::File(f) => f.metadata().map(|m| m.len()).unwrap_or(0),
            Back::Mem(b) => b.len() as u64,
            Back::Map(_, size) => *size,
        };
        Self { back, base: 0, size, name }
    }

    /// Up to `len` bytes at `off`: fewer at the window's end, none past
    /// it, never more than [`READ_CAP`].
    pub fn at(&self, off: u64, len: usize) -> Vec<u8> {
        let left = self.size.saturating_sub(off);
        let len = (len.min(READ_CAP) as u64).min(left) as usize;
        let Some(start) = self.base.checked_add(off).filter(|_| len > 0) else { return Vec::new() };
        match self.back {
            Back::Mem(b) => {
                let s = usize::try_from(start).unwrap_or(usize::MAX).min(b.len());
                b[s..s.saturating_add(len).min(b.len())].to_vec()
            }
            Back::Map(read, _) => {
                let mut got = read(start, len);
                got.truncate(len);
                got
            }
            Back::File(f) => {
                use std::io::{Read, Seek, SeekFrom};
                let mut f = f;
                let mut buf = vec![0u8; len];
                let mut got = 0usize;
                if f.seek(SeekFrom::Start(start)).is_ok() {
                    while got < len {
                        match f.read(&mut buf[got..]) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => got += n,
                        }
                    }
                }
                buf.truncate(got);
                buf
            }
        }
    }

    /// Exactly `len` bytes at `off`, or `None` when the window is shorter.
    pub fn exact(&self, off: u64, len: usize) -> Option<Vec<u8>> {
        let got = self.at(off, len);
        (got.len() == len).then_some(got)
    }

    /// The whole window, for a format parsed whole: refused past
    /// [`crate::PARSE_CAP`] by its size alone. Bytes in hand are lent,
    /// not copied.
    pub fn all(&self) -> Result<Cow<'a, [u8]>, String> {
        if self.size > crate::PARSE_CAP {
            return Err(format!("{} is too big to parse whole", crate::util::size(self.size)));
        }
        if let Back::Mem(b) = self.back {
            let s = usize::try_from(self.base).unwrap_or(usize::MAX).min(b.len());
            let e = s.saturating_add(self.size as usize).min(b.len());
            return Ok(Cow::Borrowed(&b[s..e]));
        }
        let mut out = Vec::new();
        while (out.len() as u64) < self.size {
            let got = self.at(out.len() as u64, READ_CAP);
            if got.is_empty() {
                break;
            }
            out.extend_from_slice(&got);
        }
        Ok(Cow::Owned(out))
    }

    /// The window of `size` bytes at `off` (clamped to this one): a
    /// partition of a disk, a member of a container.
    pub fn part(&self, off: u64, size: u64) -> Src<'a> {
        let off = off.min(self.size);
        Src { back: self.back, base: self.base.saturating_add(off), size: size.min(self.size - off), name: self.name }
    }

    /// The same window under another name.
    pub fn named(&self, name: &'a str) -> Src<'a> {
        Src { name, ..*self }
    }

    /// The name's extension, lowercase (`gz` of `a.tar.GZ`), or empty.
    pub fn ext(&self) -> String {
        self.name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
    }
}

/// What a reader found: the facts in reading order, what it noticed, and
/// one shape for the window to draw.
#[derive(Default)]
pub struct Found {
    /// What the file turned out to be, when that says more than its
    /// format's label (`RAR5 archive`, `Docker image`); empty otherwise.
    pub label: String,
    /// The few facts that lead the summary, after the label.
    pub lead: Vec<String>,
    /// The metadata, in reading order.
    pub meta: Vec<(String, String)>,
    pub notes: Vec<String>,
    pub shape: Shape,
    /// The members could not be listed here (a compressed or encrypted
    /// directory): the 7-Zip tool, when installed, is asked for them.
    pub ask_tool: bool,
}

/// How a [`Found`] is drawn.
#[derive(Default)]
pub enum Shape {
    /// Facts alone (a superblock, a header): drawn as a field/value
    /// table of the metadata.
    #[default]
    Facts,
    /// Members, and the text of the one that explains them.
    List(Listing, Option<Peek>),
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
        /// Rows in the whole file (the rows may be cut at the row cap).
        total: usize,
    },
    /// Parts by offset and size: partitions, tracks, header areas.
    Sections(Vec<Section>),
    /// The file's own words: a manifest, a decoded text.
    Text(String),
}

impl Found {
    /// A listing with nothing else said yet.
    pub fn list(listing: Listing) -> Self {
        Self { shape: Shape::List(listing, None), ..Self::default() }
    }

    pub fn kv(&mut self, k: &str, v: impl Into<String>) {
        self.meta.push((k.into(), v.into()));
    }

    /// A fact kept only when it says something (not empty).
    pub fn kv_some(&mut self, k: &str, v: impl AsRef<str>) {
        let v = v.as_ref().trim();
        if !v.is_empty() {
            self.kv(k, v);
        }
    }

    pub fn lead(&mut self, v: impl Into<String>) {
        self.lead.push(v.into());
    }

    /// A fact that is both metadata and one of the first a person wants.
    pub fn both(&mut self, k: &str, v: impl Into<String>) {
        let v = v.into();
        self.lead(v.clone());
        self.kv(k, v);
    }

    pub fn note(&mut self, why: impl Into<String>) {
        self.notes.push(why.into());
    }

    /// The listing, when the shape is one.
    pub fn listing(&self) -> Option<&Listing> {
        match &self.shape {
            Shape::List(l, _) => Some(l),
            _ => None,
        }
    }
}

/// One member as a reader knows it, before it is a row: every archive
/// format's row is made from this, so they all read alike.
#[derive(Default)]
pub struct Item {
    pub name: String,
    pub size: u64,
    pub packed: u64,
    /// The compression's name (`deflate`, `LZMA2`, `stored`).
    pub method: String,
    pub dir: bool,
    /// A symbolic or hard link's target; empty for none.
    pub link: String,
    pub encrypted: bool,
    /// When it was last changed, already as text ([`unix`], [`dos`]…).
    pub time: String,
    /// Its permissions, already as text ([`mode`]) or the format's own
    /// attribute letters.
    pub mode: String,
    /// Who owns it (`root/root`, `1000/1000`).
    pub owner: String,
    /// Anything else worth a word: a comment, a checksum, a type.
    pub extra: String,
}

impl Item {
    /// The row: the method column says what kind of member it is (a
    /// folder, a link and where it points, encrypted), the note the rest
    /// — time, permissions, owner, extra — in that order.
    pub fn entry(self) -> Entry {
        let mut method = if self.dir {
            "folder".to_string()
        } else if !self.link.is_empty() {
            format!("link → {}", self.link)
        } else if self.method.is_empty() {
            "stored".to_string()
        } else {
            self.method
        };
        if self.encrypted {
            method.push_str(", encrypted");
        }
        let note = [self.time, self.mode, self.owner, self.extra]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        Entry { name: self.name, size: if self.dir { 0 } else { self.size }, packed: self.packed, method, note }
    }
}

/// Whether the listing already keeps all the members it may
/// ([`MEMBER_CAP`]): past it a walk calls [`tally`], never building a
/// name it would not keep.
pub fn full(l: &Listing) -> bool {
    l.entries.len() >= MEMBER_CAP
}

/// Count one member and its sizes, keeping nothing.
pub fn tally(l: &mut Listing, size: u64, packed: u64) {
    l.members += 1;
    l.size = l.size.saturating_add(size);
    l.packed = l.packed.saturating_add(packed);
}

/// Count `item` and keep it when the listing is not [`full`].
pub fn add(l: &mut Listing, item: Item) {
    tally(l, if item.dir { 0 } else { item.size }, item.packed);
    if !full(l) {
        l.entries.push(item.entry());
    }
}

/// The `n`-byte (at most 8) little-endian integer at `at`.
pub fn le(b: &[u8], at: usize, n: usize) -> Option<u64> {
    let s = b.get(at..at.checked_add(n)?)?;
    (n <= 8).then(|| s.iter().rev().fold(0u64, |acc, x| acc << 8 | u64::from(*x)))
}

/// The `n`-byte (at most 8) big-endian integer at `at`.
pub fn be(b: &[u8], at: usize, n: usize) -> Option<u64> {
    let s = b.get(at..at.checked_add(n)?)?;
    (n <= 8).then(|| s.iter().fold(0u64, |acc, x| acc << 8 | u64::from(*x)))
}

/// The `n` bytes at `at`, when they are all there.
pub fn span(b: &[u8], at: usize, n: usize) -> Option<&[u8]> {
    b.get(at..at.checked_add(n)?)
}

/// Bytes as text up to their first NUL, lossy, trimmed.
pub fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

/// UTF-16 little-endian bytes as text, up to their first NUL.
pub fn utf16le(b: &[u8]) -> String {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// UTF-16 big-endian bytes as text, up to their first NUL.
pub fn utf16be(b: &[u8]) -> String {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// Bytes of an 8-bit DOS name (code page 437) as text: its upper half is
/// box drawing and accents, never a broken character.
pub fn cp437(b: &[u8]) -> String {
    const HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
    b.iter()
        .map(|c| if *c < 0x80 { *c as char } else { HIGH.chars().nth((*c - 0x80) as usize).unwrap_or('?') })
        .collect()
}

/// Bytes as lowercase hex.
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Sixteen bytes as a UUID in the order they are stored (`ext4`, `xfs`).
pub fn uuid(b: &[u8]) -> String {
    let h = hex(b.get(..16).unwrap_or_default());
    if h.len() != 32 {
        return String::new();
    }
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// Sixteen bytes as a GUID the way Microsoft stores one: its first three
/// fields little-endian (GPT, NTFS, VHDX).
pub fn guid(b: &[u8]) -> String {
    let Some(b) = b.get(..16) else { return String::new() };
    let swapped =
        [b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]];
    uuid(&swapped)
}

/// Seconds since 1970 as `2026-12-04 09:30:00 UTC`; empty for zero (a
/// format's "never").
pub fn unix(secs: i64) -> String {
    if secs == 0 { String::new() } else { utc(secs) }
}

/// A DOS date and time (FAT, ZIP, ARJ, CAB…) as `2026-12-04 09:30:00`:
/// local to whoever wrote it, so no zone is said. Empty for zero or a
/// date that is none.
pub fn dos(date: u16, time: u16) -> String {
    let (y, m, d) = (1980 + (date >> 9), date >> 5 & 15, date & 31);
    let (h, mi, s) = (time >> 11, time >> 5 & 63, (time & 31) * 2);
    if date == 0 || m == 0 || m > 12 || d == 0 || h > 23 || mi > 59 || s > 59 {
        return String::new();
    }
    format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}:{s:02}")
}

/// A Windows FILETIME (100 ns since 1601) as UTC text; empty for zero.
pub fn filetime(t: u64) -> String {
    if t == 0 { String::new() } else { utc((t / 10_000_000) as i64 - 11_644_473_600) }
}

/// A classic Mac OS time (seconds since 1904, local) as `2026-12-04
/// 09:30:00`; empty for zero.
pub fn mac(secs: u32) -> String {
    if secs == 0 { String::new() } else { utc(i64::from(secs) - 2_082_844_800).trim_end_matches(" UTC").to_string() }
}

/// A Unix mode as `ls` writes it: `drwxr-xr-x`, `-rw-r--r--`,
/// `lrwxrwxrwx`, set-id and sticky bits included.
pub fn mode(m: u32) -> String {
    let kind = match m & 0o170000 {
        0o040000 => 'd',
        0o120000 => 'l',
        0o020000 => 'c',
        0o060000 => 'b',
        0o010000 => 'p',
        0o140000 => 's',
        _ => '-',
    };
    let mut out = String::with_capacity(10);
    out.push(kind);
    for (shift, special, low, up) in [(6, 0o4000, 's', 'S'), (3, 0o2000, 's', 'S'), (0, 0o1000, 't', 'T')] {
        let bits = m >> shift & 7;
        out.push(if bits & 4 != 0 { 'r' } else { '-' });
        out.push(if bits & 2 != 0 { 'w' } else { '-' });
        out.push(match (bits & 1 != 0, m & special != 0) {
            (true, false) => 'x',
            (false, false) => '-',
            (true, true) => low,
            (false, true) => up,
        });
    }
    out
}

/// The CRC-32 every ZIP-era format checks with (IEEE, reflected).
pub fn crc32(b: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(b);
    c.sum()
}

/// A text for a [`Peek`] or a [`Shape::Text`]: the bytes decoded, cut at
/// `cap` chars; `None` when they are not text.
pub fn text_of(b: &[u8], cap: usize) -> Option<String> {
    if b.is_empty() || !crate::detect::is_text(&b[..b.len().min(64 << 10)]) {
        return None;
    }
    let (text, _) = crate::util::decode(&b[..b.len().min(cap.saturating_mul(4))]);
    let text: String = text.trim_matches(['\u{feff}', '\n', '\r']).chars().take(cap).collect();
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window never reads past itself, whatever is asked; a part of a
    /// part is clamped the same.
    #[test]
    fn a_source_is_read_by_offset_and_never_past_its_end() {
        let back = Back::Mem(b"0123456789".to_vec());
        let src = Src::of(&back, "a.TAR.GZ");
        assert_eq!((src.size, src.ext().as_str()), (10, "gz"));
        assert_eq!(src.at(8, 100), b"89");
        assert_eq!(src.at(u64::MAX, 4), b"");
        assert!(src.exact(8, 4).is_none());
        let part = src.part(4, 100);
        assert_eq!((part.size, part.at(0, 3)), (6, b"456".to_vec()));
        assert_eq!(part.part(5, 9).all().unwrap().as_ref(), b"9");
        assert_eq!(src.part(99, 1).size, 0);
        let file = crate::scratch::file("f.bin", b"abcdef");
        let back = Back::File(std::fs::File::open(&*file).unwrap());
        let src = Src::of(&back, "f.bin");
        assert_eq!(src.part(2, 3).all().unwrap().as_ref(), b"cde");
        let map = Back::Map(Box::new(|off, len| vec![off as u8; len + 5]), 4);
        assert_eq!(Src::of(&map, "").at(1, 9), vec![1, 1, 1]);
    }

    /// The cap holds while the counts and sums stay true.
    #[test]
    fn a_listing_counts_past_its_cap() {
        let mut l = Listing::default();
        for i in 0..MEMBER_CAP + 2 {
            add(&mut l, Item { name: format!("f{i}"), size: 2, packed: 1, ..Item::default() });
        }
        assert_eq!(
            (l.entries.len(), l.members, l.size, l.packed),
            (MEMBER_CAP, MEMBER_CAP + 2, 2 * l.members as u64, l.members as u64)
        );
    }

    #[test]
    fn a_row_says_its_kind_first_and_the_rest_in_its_note() {
        let e = Item {
            name: "bin/sh".into(),
            link: "dash".into(),
            time: unix(86_400),
            mode: mode(0o120777),
            owner: "root/root".into(),
            ..Item::default()
        }
        .entry();
        assert_eq!(e.method, "link → dash");
        assert_eq!(e.note, "1970-01-02 00:00:00 UTC · lrwxrwxrwx · root/root");
        let e = Item { method: "deflate".into(), encrypted: true, dir: false, size: 3, ..Item::default() }.entry();
        assert_eq!((e.method.as_str(), e.size), ("deflate, encrypted", 3));
        assert_eq!(Item { dir: true, size: 9, ..Item::default() }.entry().method, "folder");
    }

    #[test]
    fn times_modes_and_ids_read_as_a_person_writes_them() {
        assert_eq!(dos(0x5a8f, 0x4c20), "2025-04-15 09:33:00");
        assert_eq!(dos(0, 0), "");
        assert_eq!(dos(0xffff, 0xffff), "");
        assert_eq!(filetime(116_444_736_000_000_000), "1970-01-01 00:00:00 UTC");
        assert_eq!(mac(2_082_844_800 + 60), "1970-01-01 00:01:00");
        assert_eq!(mode(0o104755), "-rwsr-xr-x");
        assert_eq!(mode(0o041777), "drwxrwxrwt");
        assert_eq!(mode(0o100644), "-rw-r--r--");
        let id: Vec<u8> = (0..16).collect();
        assert_eq!(uuid(&id), "00010203-0405-0607-0809-0a0b0c0d0e0f");
        assert_eq!(guid(&id), "03020100-0504-0706-0809-0a0b0c0d0e0f");
        assert_eq!(uuid(&id[..3]), "");
        assert_eq!(
            (le(&[1, 2], 0, 2), be(&[1, 2], 0, 2), le(&[1], 0, 2), le(&[1], usize::MAX, 2)),
            (Some(0x201), Some(0x102), None, None)
        );
        assert_eq!(cp437(b"\x81ber\xb0"), "über░");
        assert_eq!(utf16le(b"h\0i\0\0\0x\0"), "hi");
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(text_of(b"hello\n", 3).as_deref(), Some("hel"));
        assert!(text_of(b"\x00\x01\x02\xff\xfe\x00", 9).is_none());
    }
}
