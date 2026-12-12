//! The one-stream compressors: each decoded here (bounded by
//! [`util::EXPAND_CAP`]) and shown as what it holds — an archive listed,
//! a text peeked at, anything else named — with what its own header says:
//! the original name and time, the declared size, the frames and blocks.

use crate::archive::{DEPTH, nested};
use crate::codec;
use crate::found::{self, Found, Item, Shape, Src, be, cstr, le};
use crate::schema::{Listing, Peek};
use crate::util;

/// The most text of a decoded stream shown under its one member.
const PEEK: usize = 64 << 10;

/// The compression `b`'s first bytes name, by this family's id; `None`
/// when they name none opened here.
pub fn sniff(b: &[u8]) -> Option<&'static str> {
    Some(match b {
        [0x1f, 0x8b, ..] => "gzip",
        [b'B', b'Z', b'h', ..] => "bzip2",
        [0xfd, b'7', b'z', b'X', b'Z', 0, ..] => "xz",
        [0x28, 0xb5, 0x2f, 0xfd, ..] => "zstd",
        [0x04, 0x22, 0x4d, 0x18, ..] | [0x02, 0x21, 0x4c, 0x18, ..] => "lz4",
        [0x1f, 0x9d, ..] | [0x1f, 0x1e, ..] => "compress",
        [b'L', b'Z', b'I', b'P', 1, ..] => "lzip",
        [0x89, b'L', b'Z', b'O', 0, 0x0d, 0x0a, 0x1a, 0x0a, ..] => "lzop",
        [0xff, 6, 0, 0, b's', b'N', b'a', b'P', b'p', b'Y', ..] => "snappy",
        // LZMA alone has no magic: its usual properties byte and a
        // dictionary size are what a payload starts with.
        [0x5d, 0, 0, ..] => "lzma",
        [0x78, flg, ..] if (0x7800 + u32::from(*flg)).is_multiple_of(31) && flg & 0x20 == 0 => "zlib",
        _ => return None,
    })
}

/// A one-stream compressor's bytes, and the name of its method.
pub fn decode(id: &str, b: &[u8]) -> Result<(Vec<u8>, &'static str), String> {
    Ok(match id {
        "gzip" | "dictzip" | "ipk" => (util::expand(flate2::read::MultiGzDecoder::new(b), "gzip")?, "gzip"),
        "bzip2" => (crate::archive::bunzip2(b)?, "bzip2"),
        // `.lzma` is the xz family's elder: the same LZMA, no container.
        "lzma" => (codec::unlzma(b)?, "lzma"),
        "xz" if !b.starts_with(b"\xfd7zXZ\x00") => (codec::unlzma(b)?, "lzma"),
        "xz" => (crate::archive::unxz(b)?, "xz"),
        "lz4" if b.starts_with(b"\x02\x21\x4c\x18") => (codec::unlz4_legacy(b)?, "LZ4 (legacy)"),
        "lz4" => (codec::unlz4(b)?, "LZ4"),
        "compress" if b.starts_with(b"\x1f\x1e") => (codec::unpack(b)?, "pack"),
        "compress" => (codec::unlzw(b)?, "compress"),
        "zstd" => (crate::archive::unzstd(b)?, "zstd"),
        "lzip" => (codec::unlzip(b)?, "lzip"),
        "zlib" => (util::expand(flate2::read::ZlibDecoder::new(b), "zlib")?, "zlib"),
        "snappy" => (codec::unsnappy(b)?, "Snappy"),
        "lzop" => (codec::unlzop(b)?, "LZO"),
        "szdd" => (codec::unszdd(b)?, "LZSS"),
        "brotli" => (codec::unbrotli(b)?, "Brotli"),
        _ => return Err(format!("{id}: no decoder here")),
    })
}

/// Read a one-stream compressor `id`; `None` when `id` is not one.
pub fn read(id: &str, src: &Src, depth: usize) -> Option<Result<Found, String>> {
    if !matches!(
        id,
        "gzip"
            | "dictzip"
            | "ipk"
            | "bzip2"
            | "xz"
            | "zstd"
            | "lz4"
            | "compress"
            | "lzip"
            | "zlib"
            | "snappy"
            | "lzop"
            | "szdd"
            | "brotli"
            | "bzip3"
            | "lrzip"
            | "rzip"
            | "zpaq"
    ) {
        return None;
    }
    Some(src.all().and_then(|b| stream(id, &b, src, depth)))
}

fn stream(id: &str, b: &[u8], src: &Src, depth: usize) -> Result<Found, String> {
    let mut found = Found::default();
    // What the header says, before any decoding: true even when the
    // stream is cut, too large to open, or a method not decoded here.
    let facts = facts(id, b, &mut found);
    // The member's name: the header's own when it keeps one, else the
    // file's without the compression's extension (`.tgz` is a `.tar`).
    let stem = src.name.rsplit_once('.').map_or(src.name, |(stem, _)| stem);
    let name = match (&facts.name, src.ext().as_str()) {
        (Some(name), _) if !name.is_empty() => name.clone(),
        (_, "tgz" | "tbz" | "tbz2" | "txz" | "tzst" | "tlz" | "taz" | "tzo" | "tbz3") => format!("{stem}.tar"),
        (_, "ex_" | "dl_" | "sy_") => {
            format!("{}{}", src.name.trim_end_matches('_'), facts.last.map(String::from).unwrap_or("_".into()))
        }
        _ => stem.to_string(),
    };
    let item = |size: u64, method: &str| Item {
        name: name.clone(),
        size,
        packed: b.len() as u64,
        method: method.into(),
        time: facts.time.clone(),
        ..Item::default()
    };
    let (inner, method) = match decode(id, b) {
        Ok((inner, method)) => {
            found.kv("method", method);
            (inner, method)
        }
        // Not opened: say why, and still show the one member the header
        // describes — its declared size when the header keeps one.
        Err(why) => {
            found.note(why);
            let mut l = Listing::default();
            found::add(&mut l, item(facts.size.unwrap_or(0), facts.method));
            if facts.size.is_none() {
                found.note("its size is not known without decoding it");
            }
            found.shape = Shape::List(l, None);
            return Ok(found);
        }
    };
    let size = inner.len() as u64;
    // An opkg package's TAR holds the three members a Debian package's
    // ar does.
    if id == "ipk" && crate::tar::is_header(&inner) {
        let wrapper = crate::tar::list(&inner)?.listing;
        let get = |want: &str| crate::tar::member(&inner, |n| n.starts_with(want)).map(|(_, data)| data.to_vec());
        let mut pkg = crate::archive::debian_parts(get, wrapper, depth);
        pkg.meta.splice(0..0, found.meta);
        return Ok(pkg);
    }
    let inner = match nested(inner, &name, depth) {
        Ok((fmt, mut held)) => {
            held.notes.insert(0, format!("the {method} stream holds a {}: its contents are shown", fmt.label()));
            held.meta.splice(0..0, found.meta);
            held.notes.splice(0..0, found.notes);
            if held.label.is_empty() {
                held.label = format!("{} in {method}", fmt.label());
            }
            // The stream's packed size is the file's: a ratio of the
            // whole, not of members stored one to one.
            if let Shape::List(l, _) = &mut held.shape {
                l.packed = b.len() as u64;
            }
            return Ok(held);
        }
        Err(inner) => inner,
    };
    // One stream, one file: named, sized, and shown when it is text.
    let kind = crate::detect::detect_name(&inner[..inner.len().min(1 << 20)], &name);
    found.kv("holds", kind.format.label());
    let peek = found::text_of(&inner, PEEK).map(|text| Peek { name: name.clone(), text });
    if peek.is_none() && depth < DEPTH {
        found.note(format!("it holds one file, {}: decompress it to open that", kind.format.label()));
    }
    let mut l = Listing::default();
    found::add(&mut l, item(size, method));
    found.shape = Shape::List(l, peek);
    Ok(found)
}

/// What a stream's header says that the listing row needs.
#[derive(Default)]
struct Facts {
    /// The original file's name, when the header keeps it.
    name: Option<String>,
    /// When the original was changed.
    time: String,
    /// The unpacked size the header declares.
    size: Option<u64>,
    /// The method's name, for a stream not decoded here.
    method: &'static str,
    /// SZDD: the last character of the original name.
    last: Option<char>,
}

/// Read the header facts of stream `id` into `found`.
fn facts(id: &str, b: &[u8], found: &mut Found) -> Facts {
    let mut f = Facts::default();
    match id {
        "gzip" | "dictzip" | "ipk" => _ = gzip(b, found, &mut f),
        "bzip2" => {
            if let Some(level @ b'1'..=b'9') = b.get(3) {
                found.kv("block size", format!("{}00 kB", *level as char));
            }
        }
        "xz" if b.starts_with(b"\xfd7zXZ\x00") => _ = xz(b, found, &mut f),
        "xz" => {
            // `.lzma`: properties, dictionary size, then the size (all
            // ones when it is not known).
            if let (Some(dict), Some(size)) = (le(b, 1, 4), le(b, 5, 8)) {
                found.kv("dictionary", util::size(dict));
                f.size = (size != u64::MAX).then_some(size);
            }
        }
        "zstd" => _ = zstd(b, found, &mut f),
        "lz4" => _ = lz4(b, found, &mut f),
        "compress" if b.starts_with(b"\x1f\x1e") => {
            found.label = "pack archive (Huffman)".into();
            f.size = be(b, 2, 4);
        }
        "compress" => {
            if let Some(flags) = b.get(2) {
                found.kv("code width", format!("up to {} bits", flags & 0x1f));
            }
        }
        "lzip" => _ = lzip(b, found, &mut f),
        "zlib" => {
            if let Some(cmf) = b.first() {
                found.kv("window", util::size(1 << (8 + (cmf >> 4)).min(15)));
            }
        }
        "lzop" => _ = lzop(b, found, &mut f),
        "szdd" => {
            f.last = b.get(9).map(|c| *c as char).filter(|c| c.is_ascii_graphic());
            f.size = le(b, 10, 4);
        }
        "brotli" => f.method = "Brotli",
        "bzip3" => _ = bzip3(b, found, &mut f),
        "lrzip" => _ = lrzip(b, found, &mut f),
        "rzip" => _ = rzip(b, found, &mut f),
        "zpaq" => _ = zpaq(b, found, &mut f),
        _ => {}
    }
    if let Some(size) = f.size {
        found.kv("declared size", util::size(size));
    }
    f
}

/// gzip (RFC 1952): the first member's name, time, comment and system;
/// a dictzip's random-access table; the size the trailer declares.
fn gzip(b: &[u8], found: &mut Found, f: &mut Facts) -> Option<()> {
    const OS: [&str; 14] = [
        "FAT (MS-DOS)",
        "Amiga",
        "VMS",
        "Unix",
        "VM/CMS",
        "Atari",
        "HPFS",
        "Macintosh",
        "Z-System",
        "CP/M",
        "TOPS-20",
        "NTFS",
        "QDOS",
        "Acorn",
    ];
    let flags = *b.get(3)?;
    f.time = found::unix(le(b, 4, 4)? as i64);
    let mut at = 10usize;
    if flags & 4 != 0 {
        let len = le(b, at, 2)? as usize;
        let mut extra = found::span(b, at + 2, len)?;
        // Subfields: two letters, a length, the data. `RA` is dictzip's
        // table of chunks, which makes the stream seekable.
        while let (Some(id), Some(n)) = (extra.get(..2), le(extra, 2, 2)) {
            let data = extra.get(4..4 + n as usize)?;
            if id == b"RA" {
                found.label = "dictzip data (seekable gzip)".into();
                found.kv("chunks", format!("{} of {}", le(data, 4, 2)?, util::size(le(data, 2, 2)?)));
            }
            extra = &extra[4 + n as usize..];
        }
        at += 2 + len;
    }
    let text = |at: &mut usize| -> Option<String> {
        let rest = b.get(*at..)?;
        let end = rest.iter().position(|c| *c == 0)?;
        *at += end + 1;
        // RFC 1952 says Latin-1; names are UTF-8 in practice.
        Some(match std::str::from_utf8(&rest[..end]) {
            Ok(s) => s.to_string(),
            Err(_) => rest[..end].iter().map(|c| *c as char).collect(),
        })
    };
    if flags & 8 != 0 {
        f.name = text(&mut at);
        found.kv_some("original name", f.name.clone().unwrap_or_default());
    }
    if flags & 16 != 0 {
        found.kv_some("comment", text(&mut at).unwrap_or_default());
    }
    found.kv_some("written on", OS.get(usize::from(*b.get(9)?)).copied().unwrap_or(""));
    // The trailer's size is modulo 4 GB, and the last member's alone: a
    // hint for a stream too large to open, not a fact.
    f.method = "deflate";
    Some(())
}

/// A variable-length integer of the xz format: 7 bits a byte.
fn vli(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..9 {
        let x = *b.get(*at)?;
        *at += 1;
        v |= u64::from(x & 0x7f) << (7 * i);
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// xz: the streams and blocks its indexes count, the integrity check and
/// the true unpacked size — read from the file's end, nothing decoded.
fn xz(b: &[u8], found: &mut Found, f: &mut Facts) -> Option<()> {
    let check = match b.get(7)? & 15 {
        0 => "none",
        1 => "CRC-32",
        4 => "CRC-64",
        10 => "SHA-256",
        _ => "unknown",
    };
    found.kv("check", check);
    f.method = "LZMA2";
    let (mut streams, mut blocks, mut total) = (0u32, 0u64, 0u64);
    let mut end = b.len();
    // Each stream ends with a footer that says where its index starts.
    while end >= 32 && streams < 4096 {
        // Padding between streams is zero bytes in fours.
        while end >= 4 && b[end - 4..end] == [0; 4] {
            end -= 4;
        }
        let footer = b.get(end.checked_sub(12)?..end)?;
        if &footer[10..12] != b"YZ" {
            return None;
        }
        let index_len = (le(footer, 4, 4)? as usize + 1) * 4;
        let index_at = (end - 12).checked_sub(index_len)?;
        let mut at = index_at + 1;
        let (records, mut packed) = (vli(b, &mut at)?, 0u64);
        for _ in 0..records.min(1 << 20) {
            packed = packed.checked_add(vli(b, &mut at)?.checked_add(3)? & !3)?;
            total = total.checked_add(vli(b, &mut at)?)?;
        }
        blocks += records;
        streams += 1;
        end = index_at.checked_sub(usize::try_from(packed).ok()?)?.checked_sub(12)?;
        if end == 0 {
            f.size = Some(total);
            found.kv("blocks", blocks.to_string());
            if streams > 1 {
                found.kv("streams", streams.to_string());
            }
            return Some(());
        }
    }
    None
}

/// Zstandard: the first frame's window, dictionary and declared size,
/// and the frames walked by their block headers — skippable ones counted.
fn zstd(b: &[u8], found: &mut Found, f: &mut Facts) -> Option<()> {
    f.method = "zstd";
    let (mut at, mut frames, mut skippable, mut total, mut known) = (0usize, 0u32, 0u32, 0u64, true);
    while let Some(magic) = le(b, at, 4) {
        if magic & 0xffff_fff0 == 0x184d_2a50 {
            skippable += 1;
            at = at.checked_add(8 + le(b, at + 4, 4)? as usize)?;
            continue;
        }
        if magic != 0xfd2f_b528 || frames >= 1 << 16 {
            break;
        }
        let fhd = *b.get(at + 4)?;
        let (single, dict_len) = (fhd & 0x20 != 0, [0usize, 1, 2, 4][usize::from(fhd & 3)]);
        let fcs_len = match fhd >> 6 {
            0 => usize::from(single),
            1 => 2,
            2 => 4,
            _ => 8,
        };
        let mut p = at + 5;
        if !single {
            let w = *b.get(p)?;
            p += 1;
            if frames == 0 {
                let base = 1u64 << (10 + (w >> 3));
                found.kv("window", util::size(base + base / 8 * u64::from(w & 7)));
            }
        }
        if frames == 0 && dict_len > 0 {
            found.kv("dictionary id", le(b, p, dict_len)?.to_string());
        }
        p += dict_len;
        match fcs_len {
            0 => known = false,
            n => total = total.checked_add(le(b, p, n)? + if n == 2 { 256 } else { 0 })?,
        }
        p += fcs_len;
        // Blocks: three bytes say last, type and size (an RLE block's
        // data is one byte).
        loop {
            let head = le(b, p, 3)?;
            let size = (head >> 3) as usize;
            p = p.checked_add(3 + if head >> 1 & 3 == 1 { 1 } else { size })?;
            if head & 1 != 0 {
                break;
            }
        }
        at = p + if fhd & 4 != 0 { 4 } else { 0 };
        frames += 1;
    }
    if frames > 1 {
        found.kv("frames", frames.to_string());
    }
    if skippable > 0 {
        found.kv("skippable frames", format!("{skippable} (metadata a decoder passes over)"));
    }
    f.size = (known && frames > 0).then_some(total);
    Some(())
}

/// LZ4: the frame's block size and declared content size.
fn lz4(b: &[u8], found: &mut Found, f: &mut Facts) -> Option<()> {
    f.method = "LZ4";
    if b.starts_with(b"\x02\x21\x4c\x18") {
        found.label = "LZ4 archive (legacy frame)".into();
        return Some(());
    }
    let (flg, bd) = (*b.get(4)?, *b.get(5)?);
    found.kv("block size", ["?", "?", "?", "?", "64 kB", "256 kB", "1 MB", "4 MB"][usize::from(bd >> 4 & 7)]);
    if flg & 8 != 0 {
        f.size = le(b, 6, 8);
    }
    Some(())
}

/// lzip: its members walked from the file's end, each trailer saying its
/// sizes — the true unpacked size, nothing decoded.
fn lzip(b: &[u8], found: &mut Found, f: &mut Facts) -> Option<()> {
    f.method = "LZMA";
    let ds = *b.get(5)?;
    let base = 1u64 << (ds & 31);
    found.kv("dictionary", util::size(base - base / 16 * u64::from(ds >> 5)));
    let (mut end, mut members, mut total) = (b.len(), 0u32, 0u64);
    while end >= 26 && members < 1 << 16 {
        let (size, member) = (le(b, end - 16, 8)?, usize::try_from(le(b, end - 8, 8)?).ok()?);
        end = end.checked_sub(member)?;
        if member < 26 || b.get(end..end + 4) != Some(b"LZIP") {
            return None;
        }
        total = total.checked_add(size)?;
        members += 1;
    }
    if end == 0 && members > 0 {
        f.size = Some(total);
        if members > 1 {
            found.kv("members", members.to_string());
        }
    }
    Some(())
}

/// lzop: the header's own account — version, method and level, the
/// original name, time and mode.
fn lzop(b: &[u8], found: &mut Found, f: &mut Facts) -> Option<()> {
    f.method = "LZO";
    let h = codec::lzop_header(b)?;
    found.kv("lzop version", format!("{}.{}.{}", h.version >> 12, h.version >> 8 & 15, h.version & 0xff));
    let method = match h.method {
        1 => "LZO1X-1",
        2 => "LZO1X-1(15)",
        3 => "LZO1X-999",
        _ => "unknown",
    };
    found.kv("compressor", format!("{method}, level {}", h.level));
    f.name = Some(h.name).filter(|n| !n.is_empty());
    found.kv_some("original name", f.name.clone().unwrap_or_default());
    f.time = found::unix(i64::from(h.mtime));
    if h.mode != 0 {
        found.kv("original mode", found::mode(h.mode));
    }
    Some(())
}

/// bzip3: the block size, and the blocks walked by their own sizes — the
/// true unpacked size, nothing decoded.
fn bzip3(b: &[u8], found: &mut Found, f: &mut Facts) -> Option<()> {
    f.method = "bzip3";
    b.strip_prefix(b"BZ3v1")?;
    let block = le(b, 5, 4)?;
    found.kv("block size", util::size(block));
    let (mut at, mut blocks, mut total) = (9usize, 0u32, 0u64);
    while let (Some(packed), Some(size)) = (le(b, at, 4), le(b, at + 4, 4)) {
        // A block never unpacks past the block size, nor packs far past it.
        if size > block || packed > block + block / 50 + 32 {
            return Some(());
        }
        at = at.checked_add(8 + packed as usize)?;
        total += size;
        blocks += 1;
    }
    if at == b.len() {
        found.kv("blocks", blocks.to_string());
        f.size = Some(total);
    }
    Some(())
}

/// lrzip: its version, the size it will unpack to, and what guards it.
fn lrzip(b: &[u8], found: &mut Found, f: &mut Facts) -> Option<()> {
    f.method = "lrzip";
    b.strip_prefix(b"LRZI")?;
    let (major, minor) = (*b.get(4)?, *b.get(5)?);
    found.kv("lrzip version", format!("{major}.{minor}"));
    // Since 0.6 the size is little-endian; an encrypted archive keeps a
    // salt there instead.
    let encrypted = minor >= 6 && *b.get(22)? == 1;
    if encrypted {
        found.kv("encrypted", "yes (AES-128, its size is not said)");
    } else if minor >= 6 {
        f.size = le(b, 6, 8).filter(|s| *s > 0);
    }
    if minor >= 6 {
        found.kv("checksum", if *b.get(21)? == 1 { "MD5" } else { "CRC-32" });
    }
    Some(())
}

/// rzip: its version and the size it will unpack to.
fn rzip(b: &[u8], found: &mut Found, f: &mut Facts) -> Option<()> {
    f.method = "rzip";
    b.strip_prefix(b"RZIP")?;
    found.kv("rzip version", format!("{}.{}", b.get(4)?, b.get(5)?));
    f.size = be(b, 6, 4);
    Some(())
}

/// The 13 bytes ZPAQ writes before a block so a damaged archive can be
/// searched for it.
const ZPAQ_TAG: &[u8] = b"\x37\x6b\x53\x74\xa0\x31\x83\xd3\x8c\xb2\x28\xb0\xd3";

/// ZPAQ: the first block's level and its first segment's name — which,
/// in a journaling archive, is a transaction's date — and the blocks
/// found by their tags in the file's first megabytes.
fn zpaq(b: &[u8], found: &mut Found, f: &mut Facts) -> Option<()> {
    f.method = "ZPAQ";
    let start = if b.starts_with(ZPAQ_TAG) { 13 } else { 0 };
    let block = b.get(start..)?.strip_prefix(b"zPQ")?;
    found.kv("level", block.first()?.to_string());
    // The block header: its length, then the model; a segment follows,
    // opened by 1 and its name and comment as plain strings.
    let seg = block.get(4 + le(block, 2, 2)? as usize..)?.strip_prefix(&[1])?;
    let name = cstr(&seg[..seg.len().min(512)]);
    match name.strip_prefix("jDC").filter(|n| n.len() >= 14 && n.as_bytes()[..14].iter().all(u8::is_ascii_digit)) {
        Some(n) => {
            found.label = "ZPAQ journaling archive".into();
            found.kv(
                "first version",
                format!("{}-{}-{} {}:{}:{} UTC", &n[..4], &n[4..6], &n[6..8], &n[8..10], &n[10..12], &n[12..14]),
            );
            found.note(
                "a journaling archive keeps every version of its files; their names are inside compressed blocks, \
                 which this reader does not decode",
            );
        }
        None => {
            found.label = "ZPAQ streaming archive".into();
            f.name = Some(name).filter(|n| !n.is_empty());
        }
    }
    let scan = &b[..b.len().min(16 << 20)];
    let tags = scan.windows(13).filter(|w| *w == ZPAQ_TAG).count();
    if tags > 0 {
        found.kv("blocks", if scan.len() < b.len() { format!("{tags} in the first 16 MB") } else { tags.to_string() });
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::Back;

    fn open(name: &str, id: &str, bytes: &[u8]) -> Found {
        let back = Back::Mem(bytes.to_vec());
        read(id, &Src::of(&back, name), 0).expect("a stream id").expect("it reads")
    }

    fn meta<'a>(f: &'a Found, k: &str) -> &'a str {
        f.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    fn gz(data: &[u8], name: Option<&str>) -> Vec<u8> {
        use std::io::Write as _;
        let mut out = Vec::new();
        let mut b = flate2::GzBuilder::new().mtime(86_400);
        if let Some(name) = name {
            b = b.filename(name);
        }
        let mut w = b.write(&mut out, flate2::Compression::fast());
        w.write_all(data).unwrap();
        w.finish().unwrap();
        out
    }

    /// A gzip of text: one member under the header's own name and time,
    /// and its text shown; two members joined read as one stream.
    #[test]
    fn a_gzip_names_its_member_and_shows_its_text() {
        let mut two = gz(b"hello ", Some("notes.txt"));
        two.extend(gz(b"world\n", None));
        let f = open("x.gz", "gzip", &two);
        let Shape::List(l, peek) = &f.shape else { panic!("not a listing") };
        assert_eq!((l.entries[0].name.as_str(), l.entries[0].size), ("notes.txt", 12));
        assert_eq!(l.entries[0].note, "1970-01-02 00:00:00 UTC");
        assert_eq!(peek.as_ref().unwrap().text, "hello world");
        assert_eq!((meta(&f, "original name"), meta(&f, "holds")), ("notes.txt", "Plain text"));
    }

    /// A `.tgz` is its TAR: listed, with the stream's facts kept.
    #[test]
    fn a_compressed_tar_is_listed_seamlessly() {
        let tar = crate::tar::tests::tar(&[("a.txt", b"hello"), ("b/c.txt", b"hi")]);
        let f = open("x.tgz", "gzip", &gz(&tar, None));
        let l = f.listing().unwrap();
        assert_eq!((l.members, l.entries[1].name.as_str()), (2, "b/c.txt"));
        assert_eq!(f.label, "TAR archive in gzip");
        assert!(f.notes[0].contains("holds a TAR archive"), "{:?}", f.notes);
        assert_eq!(meta(&f, "format"), "ustar TAR");
        // A stream of a stream of a TAR: still its files.
        let f = open("x.tar.gz.gz", "gzip", &gz(&gz(&tar, None), None));
        assert_eq!(f.listing().unwrap().members, 2);
    }

    /// The headers say the true size without decoding: an xz's index, a
    /// zstd's frame header, an lzip's trailer.
    #[test]
    fn the_headers_say_the_size_before_anything_is_decoded() {
        let mut x = Vec::new();
        lzma_rs::xz_compress(&mut std::io::Cursor::new(b"hello xz"), &mut x).unwrap();
        let f = open("a.xz", "xz", &x);
        assert_eq!((meta(&f, "declared size"), meta(&f, "blocks"), meta(&f, "check")), ("8 B", "1", "none"));
        let z = ruzstd::encoding::compress_to_vec(&b"hello"[..], ruzstd::encoding::CompressionLevel::Fastest);
        let mut skip = b"\x50\x2a\x4d\x18\x03\x00\x00\x00abc".to_vec();
        skip.extend(&z);
        let mut f = Found::default();
        zstd(&skip, &mut f, &mut Facts::default());
        assert!(meta(&f, "skippable frames").starts_with('1'), "{:?}", f.meta);
    }

    /// A stream cut short or not decodable still says what its header
    /// does, and why it was not opened.
    #[test]
    fn a_stream_that_does_not_open_says_why() {
        let f = open("a.bz3", "bzip3", b"BZ3v1\x00\x00\x10\x00\x05\x00\x00\x00\x09\x00\x00\x00abcde");
        let l = f.listing().unwrap();
        assert_eq!((l.entries[0].name.as_str(), l.entries[0].size, l.entries[0].method.as_str()), ("a", 9, "bzip3"));
        assert_eq!((meta(&f, "block size"), meta(&f, "blocks")), ("1.0 MB", "1"));
        assert!(f.notes.iter().any(|n| n.contains("no decoder")), "{:?}", f.notes);
        let f = open("a.gz", "gzip", b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03\xff\xff");
        assert!(f.notes.iter().any(|n| n.contains("gzip")), "{:?}", f.notes);
        let f = open("a.rz", "rzip", b"RZIP\x02\x01\x00\x00\x10\x00");
        assert_eq!((meta(&f, "rzip version"), meta(&f, "declared size")), ("2.1", "4.0 KB"));
        let f = open("a.lrz", "lrzip", &[b"LRZI\x00\x06".as_slice(), &4096u64.to_le_bytes(), &[0; 10]].concat());
        assert_eq!((meta(&f, "lrzip version"), meta(&f, "declared size")), ("0.6", "4.0 KB"));
        let mut q = ZPAQ_TAG.to_vec();
        q.extend_from_slice(b"zPQ\x02\x01\x02\x00\x00\x00\x01jDC20240102030405c0000000001\x00\x00");
        let f = open("a.zpaq", "zpaq", &q);
        assert_eq!(
            (f.label.as_str(), meta(&f, "first version")),
            ("ZPAQ journaling archive", "2024-01-02 03:04:05 UTC")
        );
    }

    #[test]
    fn the_first_bytes_name_the_compression() {
        assert_eq!(sniff(b"\x1f\x8b\x08"), Some("gzip"));
        assert_eq!(sniff(b"\x78\x9c\x01"), Some("zlib"));
        assert_eq!(sniff(b"\x78\x00\x01"), None);
        assert_eq!(sniff(b"LZIP\x01\x0c"), Some("lzip"));
        assert_eq!(sniff(b"plain"), None);
    }
}
