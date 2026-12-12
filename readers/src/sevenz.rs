//! 7-Zip archives, listed from their own header: names, sizes, times,
//! attributes, each member's method and which are encrypted. The header
//! is usually itself LZMA-packed; it is unpacked here. One that is
//! encrypted is said so, and left to the 7-Zip tool and a password.

use crate::found::{self, Found, Item, Shape, Src, le};
use crate::schema::{Listing, MEMBER_CAP};
use crate::sig::Hit;

/// The most of a header read or unpacked: a 7z of a million files has a
/// header of some tens of megabytes.
const HEADER_CAP: u64 = 256 << 20;

/// The most files, folders or streams a header may claim.
const COUNT_CAP: u64 = 1 << 24;

pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// Read `id` from `src`; `None` when `id` is not this module's.
pub fn read(id: &str, src: &Src) -> Option<Result<Found, String>> {
    (id == "sevenz").then(|| sevenz(src))
}

/// A cursor over header bytes: every read is checked.
struct Cur<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Cur<'a> {
    fn byte(&mut self) -> Option<u8> {
        let x = *self.b.get(self.at)?;
        self.at += 1;
        Some(x)
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }

    /// A 7z number: the first byte's leading one-bits count the bytes
    /// that follow (little-endian); its other bits are the high part.
    fn num(&mut self) -> Option<u64> {
        let first = self.byte()?;
        let extra = first.leading_ones() as usize;
        let low = self.take(extra)?.iter().rev().fold(0u64, |acc, x| acc << 8 | u64::from(*x));
        let high = if extra >= 7 { 0 } else { u64::from(first & (0x7f >> extra)) };
        Some(if extra >= 8 { low } else { low | high << (8 * extra) })
    }

    /// A counted run of bytes: its length, then the bytes.
    fn run(&mut self) -> Option<&'a [u8]> {
        let n = self.count()?;
        self.take(n)
    }

    /// A count a header claims, refused when no header could hold it.
    fn count(&mut self) -> Option<usize> {
        self.num().filter(|n| *n <= COUNT_CAP).map(|n| n as usize)
    }

    /// `n` booleans, one bit each, the high bit first.
    fn bits(&mut self, n: usize) -> Option<Vec<bool>> {
        let bytes = self.take(n.div_ceil(8))?;
        Some((0..n).map(|i| bytes[i / 8] & (0x80 >> (i % 8)) != 0).collect())
    }

    /// Which of `n` items are defined: all, or a bit each.
    fn defined(&mut self, n: usize) -> Option<Vec<bool>> {
        if self.byte()? != 0 { Some(vec![true; n]) } else { self.bits(n) }
    }
}

/// One folder: a chain of coders packing one or more files as a stream.
#[derive(Default)]
struct Folder {
    /// The coders' names, in the order data passes through them when
    /// unpacking is reversed (`LZMA2`, `BCJ`, `AES`).
    methods: Vec<String>,
    encrypted: bool,
    /// The coder that makes the folder's final output.
    main_out: usize,
    out_sizes: Vec<u64>,
    packed_streams: usize,
    /// The first coder's properties (an LZMA header's five bytes).
    props: Vec<u8>,
    plain_lzma: bool,
    plain_copy: bool,
}

impl Folder {
    fn size(&self) -> u64 {
        self.out_sizes.get(self.main_out).copied().unwrap_or(0)
    }
}

/// What a streams-info block says: where the packed streams are, how
/// big, and the folders that unpack them into files' sizes.
#[derive(Default)]
struct Streams {
    pack_pos: u64,
    pack_sizes: Vec<u64>,
    folders: Vec<Folder>,
    /// How many files each folder holds, and each file's size.
    counts: Vec<usize>,
    sizes: Vec<u64>,
}

fn coder_name(id: &[u8]) -> String {
    match id {
        [0] => "copy".into(),
        [0x21] => "LZMA2".into(),
        [3, 1, 1] => "LZMA".into(),
        [3, 4, 1] => "PPMd".into(),
        [4, 1, 8] => "deflate".into(),
        [4, 1, 9] => "deflate64".into(),
        [4, 2, 2] => "bzip2".into(),
        [3] => "delta".into(),
        [4] | [3, 3, 1, 3] => "BCJ".into(),
        [3, 3, 1, 0x1b] => "BCJ2".into(),
        [5] | [6] | [7] | [8] | [9] | [0xa] | [3, 3, ..] => "branch filter".into(),
        [4, 0xf7, 0x11, 1] => "zstd".into(),
        [4, 0xf7, 0x11, 4] => "LZ4".into(),
        [6, 0xf1, 7, 1] => "AES-256".into(),
        other => format!("method {}", found::hex(other)),
    }
}

fn folder(c: &mut Cur) -> Option<Folder> {
    let coders = c.count().filter(|n| (1..=32).contains(n))?;
    let mut f = Folder::default();
    let (mut ins, mut outs) = (0usize, 0usize);
    for i in 0..coders {
        let flag = c.byte()?;
        let id = c.take(usize::from(flag & 15))?;
        let (n_in, n_out) = if flag & 0x10 != 0 { (c.count()?, c.count()?) } else { (1, 1) };
        let props = if flag & 0x20 != 0 { c.run()? } else { &[] };
        if i == 0 {
            f.props = props.to_vec();
            f.plain_lzma = coders == 1 && id == [3, 1, 1];
            f.plain_copy = coders == 1 && id == [0];
        }
        f.encrypted |= id == [6, 0xf1, 7, 1];
        f.methods.push(coder_name(id));
        ins = ins.checked_add(n_in)?;
        outs = outs.checked_add(n_out)?;
    }
    if outs == 0 || outs > 64 || ins > 64 {
        return None;
    }
    // Bind pairs join one coder's output to another's input; the output
    // no pair takes is the folder's own.
    let mut bound = vec![false; outs];
    for _ in 0..outs - 1 {
        let (_, out) = (c.num()?, c.count()?);
        *bound.get_mut(out)? = true;
    }
    f.main_out = bound.iter().position(|b| !b)?;
    f.packed_streams = ins.checked_sub(outs - 1)?;
    if f.packed_streams > 1 {
        for _ in 0..f.packed_streams {
            c.num()?;
        }
    }
    f.out_sizes = vec![0; outs];
    Some(f)
}

/// Skip a digests block: which are defined, then four bytes for each.
fn digests(c: &mut Cur, n: usize) -> Option<Vec<bool>> {
    let defined = c.defined(n)?;
    c.take(defined.iter().filter(|d| **d).count().checked_mul(4)?)?;
    Some(defined)
}

fn streams(c: &mut Cur) -> Option<Streams> {
    let mut s = Streams::default();
    let mut folder_crc: Vec<bool> = Vec::new();
    let mut kind = c.byte()?;
    if kind == 6 {
        s.pack_pos = c.num()?;
        let n = c.count()?;
        loop {
            match c.byte()? {
                0 => break,
                9 => s.pack_sizes = (0..n).map(|_| c.num()).collect::<Option<_>>()?,
                0xa => _ = digests(c, n)?,
                _ => return None,
            }
        }
        kind = c.byte()?;
    }
    if kind == 7 {
        if c.byte()? != 0xb {
            return None;
        }
        let n = c.count()?;
        if c.byte()? != 0 {
            return None;
        }
        s.folders = (0..n).map(|_| folder(c)).collect::<Option<_>>()?;
        loop {
            match c.byte()? {
                0 => break,
                0xc => {
                    for f in &mut s.folders {
                        for size in &mut f.out_sizes {
                            *size = c.num()?;
                        }
                    }
                }
                0xa => folder_crc = digests(c, n)?,
                _ => return None,
            }
        }
        kind = c.byte()?;
    }
    // Unless said otherwise each folder holds one file, of its size.
    s.counts = vec![1; s.folders.len()];
    let mut sized = false;
    if kind == 8 {
        loop {
            match c.byte()? {
                0 => break,
                0xd => {
                    s.counts = (0..s.folders.len()).map(|_| c.count()).collect::<Option<_>>()?;
                    if s.counts.iter().map(|n| *n as u64).sum::<u64>() > COUNT_CAP {
                        return None;
                    }
                }
                9 => {
                    // Each folder's files but the last say their size;
                    // the last has what is left of the folder's.
                    for (f, n) in s.folders.iter().zip(&s.counts) {
                        let mut left = f.size();
                        for i in 0..*n {
                            let size = if i + 1 == *n { left } else { c.num()? };
                            left = left.saturating_sub(size);
                            s.sizes.push(size);
                        }
                    }
                    sized = true;
                }
                0xa => {
                    // Only streams whose CRC the folder did not give.
                    let known = |i: usize| s.counts[i] == 1 && folder_crc.get(i).copied().unwrap_or(false);
                    let n: usize = (0..s.folders.len()).filter(|i| !known(*i)).map(|i| s.counts[i]).sum();
                    digests(c, n)?;
                }
                _ => return None,
            }
        }
        kind = c.byte()?;
    }
    if !sized {
        for (f, n) in s.folders.iter().zip(&s.counts) {
            s.sizes.extend((0..*n).map(|i| if i + 1 == *n { f.size() } else { 0 }));
        }
    }
    (kind == 0).then_some(s)
}

/// The real header behind an encoded one: its one folder unpacked.
fn decoded(src: &Src, c: &mut Cur) -> Result<Vec<u8>, String> {
    let bad = || "its packed header could not be read".to_string();
    let s = streams(c).ok_or_else(bad)?;
    let f = s.folders.first().ok_or_else(bad)?;
    if f.encrypted {
        return Err("its header is encrypted: names and sizes cannot be read without the password".into());
    }
    let (size, packed) = (f.size(), *s.pack_sizes.first().ok_or_else(bad)?);
    if size > HEADER_CAP || packed > HEADER_CAP {
        return Err("its header is too large to unpack here".into());
    }
    let raw = src
        .exact(32u64.checked_add(s.pack_pos).ok_or_else(bad)?, packed as usize)
        .ok_or("its header is past the file: it is cut")?;
    if f.plain_copy {
        return Ok(raw);
    }
    if !f.plain_lzma || f.props.len() != 5 {
        return Err(format!("its header is packed with {}, which this reader does not open", f.methods.join(" + ")));
    }
    // The stream a `.lzma` file holds, under that format's header.
    let lzma = [&f.props[..], &size.to_le_bytes(), &raw].concat();
    crate::codec::unlzma(&lzma).map_err(|e| format!("its packed header does not unpack: {e}"))
}

fn sevenz(src: &Src) -> Result<Found, String> {
    let head = src.at(0, crate::found::READ_CAP.min(1 << 20));
    let at = head.windows(6).position(|w| w == b"7z\xbc\xaf\x27\x1c").ok_or("no 7-Zip signature")? as u64;
    let src = &src.part(at, u64::MAX);
    let sig = src.exact(0, 32).ok_or("the 7-Zip start header is cut")?;
    let (offset, size) = (le(&sig, 12, 8).unwrap_or(0), le(&sig, 20, 8).unwrap_or(0));
    let mut found = Found::default();
    found.kv("format version", format!("{}.{}", sig[6], sig[7]));
    if at > 0 {
        found.kv("prefix", format!("{} (self-extracting: a program, then the archive)", crate::util::size(at)));
    }
    if size == 0 {
        found.shape = Shape::List(Listing::default(), None);
        found.note("an empty archive");
        return Ok(found);
    }
    if size > HEADER_CAP {
        return Err("its header is too large to read here".into());
    }
    let start = 32u64.checked_add(offset).filter(|s| s.checked_add(size).is_some_and(|e| e <= src.size));
    let Some(raw) = start.and_then(|s| src.exact(s, size as usize)) else {
        // The header is the last thing written: a cut download, or the
        // first part of a split archive, has none.
        found.note("its header (at the archive's end) is missing: the file is cut, or one part of a split archive");
        found.ask_tool = true;
        return Ok(found);
    };
    let mut header = raw;
    if header.first() == Some(&0x17) {
        match decoded(src, &mut Cur { b: &header, at: 1 }) {
            Ok(h) => {
                found.kv("header", "packed (LZMA)");
                header = h;
            }
            Err(why) => {
                if why.contains("encrypted") {
                    found.kv("encrypted", "names and data (header encryption)");
                }
                found.note(why);
                found.ask_tool = true;
                return Ok(found);
            }
        }
    }
    match files(&header, &mut found) {
        Some(listing) => found.shape = Shape::List(listing, None),
        None => {
            found.note("its header does not read as the 7z format describes: it may be damaged");
            found.ask_tool = true;
        }
    }
    Ok(found)
}

/// The header's files: names, times and attributes from the files
/// block, sizes and methods from the streams block.
fn files(header: &[u8], found: &mut Found) -> Option<Listing> {
    let mut c = Cur { b: header, at: 0 };
    if c.byte()? != 1 {
        return None;
    }
    let mut s = Streams::default();
    let mut kind = c.byte()?;
    if kind == 2 {
        // Archive properties: a type, a size, the data — passed over.
        loop {
            match c.byte()? {
                0 => break,
                _ => _ = c.run()?,
            }
        }
        kind = c.byte()?;
    }
    if kind == 3 {
        streams(&mut c)?;
        kind = c.byte()?;
    }
    if kind == 4 {
        s = streams(&mut c)?;
        kind = c.byte()?;
    }
    if kind == 0 {
        return Some(Listing::default());
    }
    if kind != 5 {
        return None;
    }
    let n = c.count()?;
    let (mut empty, mut empty_file, mut names) = (vec![false; n], Vec::<bool>::new(), &[][..]);
    let (mut times, mut attrs) = (Vec::<Option<u64>>::new(), Vec::<Option<u32>>::new());
    loop {
        let kind = c.byte()?;
        if kind == 0 {
            break;
        }
        let size = c.count()?;
        let mut p = Cur { b: c.take(size)?, at: 0 };
        match kind {
            0xe => empty = p.bits(n)?,
            0xf => empty_file = p.bits(empty.iter().filter(|e| **e).count())?,
            0x11 if p.byte()? == 0 => names = &p.b[1..],
            0x14 => {
                let defined = p.defined(n)?;
                if p.byte()? == 0 {
                    times = defined
                        .iter()
                        .map(|d| if *d { le(p.take(8)?, 0, 8).map(Some) } else { Some(None) })
                        .collect::<Option<_>>()?;
                }
            }
            0x15 => {
                let defined = p.defined(n)?;
                if p.byte()? == 0 {
                    attrs = defined
                        .iter()
                        .map(|d| if *d { le(p.take(4)?, 0, 4).map(|a| Some(a as u32)) } else { Some(None) })
                        .collect::<Option<_>>()?;
                }
            }
            _ => {}
        }
    }
    // Each file with a stream takes the next size; its folder says the
    // method. A folder's packed size is shown on its first file.
    let mut folder_of = Vec::with_capacity(s.sizes.len());
    for (i, count) in s.counts.iter().enumerate() {
        folder_of.extend(std::iter::repeat_n(i, *count));
    }
    let mut pack_at = 0usize;
    let packed: Vec<u64> = s
        .folders
        .iter()
        .map(|f| {
            let sum = s.pack_sizes.iter().skip(pack_at).take(f.packed_streams).sum();
            pack_at += f.packed_streams;
            sum
        })
        .collect();
    let mut listing = Listing::default();
    let (mut stream, mut hollow, mut seen_folder, mut encrypted) = (0usize, 0usize, usize::MAX, 0usize);
    let mut names = names.as_chunks::<2>().0.split(|u| *u == [0, 0]);
    for (i, hollow_one) in empty.iter().copied().enumerate() {
        let name = names.next();
        let (size, pack, folder) = if hollow_one {
            (0, 0, None)
        } else {
            let folder = folder_of.get(stream).copied();
            let first = folder.is_some_and(|f| f != seen_folder);
            seen_folder = folder.unwrap_or(seen_folder);
            stream += 1;
            (s.sizes.get(stream - 1).copied().unwrap_or(0), if first { packed[seen_folder] } else { 0 }, folder)
        };
        let dir = hollow_one && !empty_file.get(hollow).copied().unwrap_or(false);
        hollow += usize::from(hollow_one);
        let f = folder.and_then(|f| s.folders.get(f));
        encrypted += usize::from(f.is_some_and(|f| f.encrypted));
        if listing.entries.len() >= MEMBER_CAP {
            found::tally(&mut listing, size, pack);
            continue;
        }
        let attr = attrs.get(i).copied().flatten().unwrap_or(0);
        found::add(
            &mut listing,
            Item {
                name: String::from_utf16_lossy(&name?.iter().map(|u| u16::from_le_bytes(*u)).collect::<Vec<_>>()),
                size,
                packed: pack,
                method: f
                    .map(|f| f.methods.iter().filter(|m| *m != "AES-256").cloned().collect::<Vec<_>>().join(" + "))
                    .unwrap_or_default(),
                dir: dir || attr & 0x10 != 0,
                encrypted: f.is_some_and(|f| f.encrypted),
                time: times.get(i).copied().flatten().map(found::filetime).unwrap_or_default(),
                // The high half holds a Unix mode when bit 15 says so.
                mode: if attr & 0x8000 != 0 { found::mode(attr >> 16) } else { dos_attrs(attr) },
                ..Item::default()
            },
        );
    }
    if s.counts.iter().any(|c| *c > 1) {
        found.kv("solid", format!("yes ({})", crate::util::counted(s.folders.len(), "block", "blocks")));
    }
    if encrypted > 0 {
        found.kv("encrypted", format!("{encrypted} of {n} members (AES-256)"));
    }
    Some(listing)
}

/// DOS attribute bits as their letters.
fn dos_attrs(a: u32) -> String {
    [(1, 'R'), (2, 'H'), (4, 'S'), (0x20, 'A')].iter().filter(|(bit, _)| a & bit != 0).map(|(_, c)| *c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::Back;

    fn open(bytes: &[u8]) -> Found {
        let back = Back::Mem(bytes.to_vec());
        read("sevenz", &Src::of(&back, "a.7z")).unwrap().unwrap()
    }

    /// A 7z archive around `header`, its packed streams first.
    fn archive(packed: &[u8], header: &[u8]) -> Vec<u8> {
        let mut b = b"7z\xbc\xaf\x27\x1c\x00\x04\0\0\0\0".to_vec();
        b.extend_from_slice(&(packed.len() as u64).to_le_bytes());
        b.extend_from_slice(&(header.len() as u64).to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(packed);
        b.extend_from_slice(header);
        b
    }

    fn utf16(names: &[&str]) -> Vec<u8> {
        names.iter().flat_map(|n| n.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<_>>()).collect()
    }

    /// A plain header: two files stored in one folder (solid), a folder
    /// and an empty file.
    fn header() -> Vec<u8> {
        let names = utf16(&["a.txt", "dir", "b.txt", "empty"]);
        let mut h = vec![1, 4];
        h.extend_from_slice(&[6, 0, 1, 9, 8, 0]); // pack info: one stream of 8 bytes
        h.extend_from_slice(&[7, 0xb, 1, 0, 1, 1, 0, 0xc, 8, 0]); // one folder, one copy coder, 8 bytes out
        h.extend_from_slice(&[8, 0xd, 2, 9, 5, 0, 0]); // two files in it: 5 bytes, then the rest
        h.extend_from_slice(&[5, 4]);
        h.extend_from_slice(&[0xe, 1, 0b0101_0000]); // "dir" and "empty" have no stream
        h.extend_from_slice(&[0xf, 1, 0b0100_0000]); // of those, the second is an empty file
        h.extend_from_slice(&[0x11, names.len() as u8 + 1, 0]);
        h.extend_from_slice(&names);
        h.extend_from_slice(&[0x14, 34, 1, 0]);
        for _ in 0..4 {
            h.extend_from_slice(&116_444_736_000_000_000u64.to_le_bytes());
        }
        h.extend_from_slice(&[0x15, 18, 1, 0]);
        for a in [0x81a4_8020u32, 0x10, 0x20, 0x20] {
            h.extend_from_slice(&a.to_le_bytes());
        }
        h.extend_from_slice(&[0, 0]);
        h
    }

    #[test]
    fn a_7z_lists_its_members_from_its_header() {
        let f = open(&archive(b"helloabc", &header()));
        let l = f.listing().unwrap();
        let e = &l.entries;
        assert_eq!((l.members, l.size, l.packed), (4, 8, 8));
        assert_eq!((e[0].name.as_str(), e[0].size, e[0].packed, e[0].method.as_str()), ("a.txt", 5, 8, "copy"));
        assert_eq!(e[0].note, "1970-01-01 00:00:00 UTC · -rw-r--r--");
        assert_eq!(e[1].method, "folder");
        assert_eq!((e[2].name.as_str(), e[2].size, e[2].packed), ("b.txt", 3, 0));
        assert_eq!((e[3].name.as_str(), e[3].size, e[3].method.as_str()), ("empty", 0, "stored"));
        assert!(f.meta.iter().any(|(k, v)| k == "solid" && v == "yes (1 block)"), "{:?}", f.meta);
    }

    /// The header packed with LZMA, as 7-Zip writes it by default: the
    /// encoded header says where the packed one is and how to unpack it.
    #[test]
    fn a_packed_header_is_unpacked() {
        let plain = header();
        let mut lzma = Vec::new();
        lzma_rs::lzma_compress(&mut std::io::Cursor::new(&plain), &mut lzma).unwrap();
        let (props, stream) = (&lzma[..5], &lzma[13..]);
        let packed = [b"helloabc".as_slice(), stream].concat();
        let mut enc = vec![0x17, 6, 8, 1, 9];
        enc.extend_from_slice(&[0x80 | (stream.len() >> 8) as u8, stream.len() as u8, 0]);
        enc.extend_from_slice(&[7, 0xb, 1, 0, 1, 0x23, 3, 1, 1, 5]);
        enc.extend_from_slice(props);
        enc.extend_from_slice(&[0xc, 0x80 | (plain.len() >> 8) as u8, plain.len() as u8, 0, 0]);
        let f = open(&archive(&packed, &enc));
        assert_eq!(f.listing().unwrap().members, 4);
        assert!(f.meta.iter().any(|(k, _)| k == "header"));
        // The same header under AES: said, and left to the tool.
        let aes = [&enc[..13], &[0x24, 6, 0xf1, 7, 1, 0][..], &[0xc, 9, 0, 0][..]].concat();
        let f = open(&archive(&packed, &aes));
        assert!(f.ask_tool && f.notes.iter().any(|n| n.contains("encrypted")), "{:?}", f.notes);
    }

    #[test]
    fn a_number_reads_in_every_width() {
        let n = |b: &[u8]| Cur { b, at: 0 }.num();
        assert_eq!(n(&[0x7f]), Some(127));
        assert_eq!(n(&[0x81, 0x02]), Some(0x102));
        assert_eq!(n(&[0xc1, 0x02, 0x03]), Some(0x1_0302));
        assert_eq!(n(&[0xff, 1, 2, 3, 4, 5, 6, 7, 8]), Some(0x0807_0605_0403_0201));
        assert_eq!(n(&[0xfe, 1, 2, 3, 4, 5, 6, 7]), Some(0x0007_0605_0403_0201));
        assert_eq!(n(&[0x81]), None);
    }

    /// A cut, a lie in every byte: fewer facts or a reason, never a panic.
    #[test]
    fn a_hostile_7z_is_never_a_panic() {
        let whole = archive(b"helloabc", &header());
        for cut in 0..whole.len() {
            let back = Back::Mem(whole[..cut].to_vec());
            _ = read("sevenz", &Src::of(&back, "a.7z")).unwrap();
        }
        for i in 32..whole.len() {
            for x in [0xff, 0x80, 0x00, 0x17] {
                let mut lying = whole.clone();
                lying[i] = x;
                let back = Back::Mem(lying);
                _ = read("sevenz", &Src::of(&back, "a.7z")).unwrap();
            }
        }
        let f = open(&whole[..40]);
        assert!(f.ask_tool && f.notes[0].contains("missing"), "{:?}", f.notes);
    }
}
