//! What a binary container says about itself: one small reader per format,
//! each a pure function over the bytes already read — the file's head and,
//! where a format keeps its header at the end, its last bytes. Nothing here
//! opens a file, and no offset or length a file claims is trusted: a cut or
//! lying header yields fewer facts, never a panic.

use crate::schema::{Section, utc};
use crate::util;

/// The most of a file's end a reader is handed.
pub const TAIL: usize = 64 << 10;

/// The most parts (chunks, streams, records) one reader walks or lists.
const ROWS: usize = 256;

/// The bytes read of a file: its head and its last bytes (the same bytes,
/// for a file the head holds whole).
#[derive(Clone, Copy)]
pub struct Bytes<'a> {
    pub head: &'a [u8],
    pub tail: &'a [u8],
    pub size: u64,
}

impl<'a> Bytes<'a> {
    /// A file held whole.
    pub fn of(b: &'a [u8]) -> Self {
        Self { head: b, tail: &b[b.len().saturating_sub(TAIL)..], size: b.len() as u64 }
    }

    /// The `n` bytes at `off`, when the head or the tail holds them all.
    pub fn at(&self, off: u64, n: usize) -> Option<&'a [u8]> {
        let end = off.checked_add(n as u64)?;
        if end <= self.head.len() as u64 {
            return self.head.get(off as usize..end as usize);
        }
        let s = usize::try_from(off.checked_sub(self.size.checked_sub(self.tail.len() as u64)?)?).ok()?;
        self.tail.get(s..s.checked_add(n)?)
    }
}

/// What one header said: the facts that lead the summary, the metadata in
/// reading order, and the file's parts when it has any.
#[derive(Debug, Default)]
pub struct Facts {
    /// What the file turned out to be, when that is not its format's label.
    pub label: Option<&'static str>,
    pub lead: Vec<String>,
    pub meta: Vec<(String, String)>,
    pub sections: Vec<Section>,
}

impl Facts {
    pub fn kv(&mut self, k: &str, v: impl Into<String>) {
        self.meta.push((k.into(), v.into()));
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

    pub fn part(&mut self, name: impl Into<String>, offset: u64, size: u64, note: impl Into<String>) {
        self.sections.push(Section { name: name.into(), offset, size, note: note.into() });
    }
}

/// The `n`-byte (at most 8) integer at `at`, in either byte order.
pub fn num(b: &[u8], at: usize, n: usize, big: bool) -> Option<u64> {
    let s = b.get(at..at.checked_add(n)?)?;
    let join = |v: u64, c: &u8| v << 8 | u64::from(*c);
    Some(if big { s.iter().fold(0, join) } else { s.iter().rev().fold(0, join) })
}

pub fn le(b: &[u8], at: usize, n: usize) -> Option<u64> {
    num(b, at, n, false)
}

pub fn be(b: &[u8], at: usize, n: usize) -> Option<u64> {
    num(b, at, n, true)
}

/// The `n` bytes at `at`, `n` being a length the file claimed.
fn span(b: &[u8], at: usize, n: u64) -> Option<&[u8]> {
    b.get(at..at.checked_add(usize::try_from(n).ok()?)?)
}

/// A header's text field: up to its first NUL, without control characters.
pub fn text(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    let s: String = String::from_utf8_lossy(&b[..end]).chars().filter(|c| !c.is_control()).collect();
    s.trim().to_string()
}

/// UTF-16LE text up to its first NUL.
fn utf16(b: &[u8]) -> String {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units).chars().filter(|c| !c.is_control()).collect()
}

pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The name `k` has in `table`.
pub fn named(table: &[(u64, &'static str)], k: u64) -> Option<&'static str> {
    table.iter().find(|(n, _)| *n == k).map(|(_, s)| *s)
}

/// The name `k` has in `table`, or `what` and its number.
pub fn pick(table: &[(u64, &'static str)], k: u64, what: &str) -> String {
    named(table, k).map_or_else(|| format!("{what} {k}"), str::to_string)
}

/// `1 << bits` bytes as a size, when the shift is one a real file has.
fn pow2(bits: u64) -> String {
    if bits < 48 { util::size(1 << bits) } else { format!("2^{bits} bytes") }
}

/// A base-128 varint (protobuf, Avro), advancing `at`.
fn varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..10 {
        let c = *b.get(*at)?;
        *at += 1;
        v |= u64::from(c & 0x7f) << (7 * i);
        if c & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// The facts of a file of format `id` (extension `ext`, lowercase).
pub fn facts(id: &str, f: Bytes, ext: &str) -> Facts {
    let (b, mut o) = (f.head, Facts::default());
    let _ = match id {
        "pyc" => pyc(b, &mut o),
        "luac" => luac(b, &mut o),
        "dex" => dex(b, &mut o),
        "msi" | "mdb" | "vsd" | "pub" | "one" | "max" | "xlsb" => office(id, b, f.tail, &mut o),
        "dmg" => dmg(f.tail, &mut o),
        "pkg" => xar(b, &mut o),
        "snap" => squashfs(b, &mut o),
        "wim" => wim(b, &mut o),
        "vhd" => disk(b, f.tail, &mut o),
        "rom" => rom(b, f.size, ext, &mut o),
        "blend" => blend(b, &mut o),
        "fbx" => fbx(b, &mut o),
        "glb" => glb(b, &mut o),
        "skp" => skp(b, f.tail, &mut o),
        "3dm" => rhino(b, &mut o),
        "djvu" => djvu(b, &mut o),
        "chm" => chm(b, &mut o),
        "mobi" => mobi(b, &mut o),
        "lit" => lit(b, &mut o),
        "parquet" => parquet(b, f.tail, &mut o),
        "avro" => avro(b, &mut o),
        "orc" => orc(b, f.tail, &mut o),
        "pcap" => pcap(b, f.size, &mut o),
        "dcm" => dcm(b, &mut o),
        _ => None,
    };
    o
}

/// What unknown bytes look like, when one look can tell: nothing but
/// zeros, the flat spread of compressed or encrypted data, or text.
pub fn hint(b: &[u8]) -> Option<&'static str> {
    let s = &b[..b.len().min(1 << 16)];
    if s.is_empty() {
        return Some("empty");
    }
    let mut seen = [0u32; 256];
    s.iter().for_each(|c| seen[usize::from(*c)] += 1);
    let len = s.len() as f64;
    let share = |n: u32| f64::from(n) / len;
    let entropy: f64 = seen.iter().filter(|n| **n > 0).map(|n| -share(*n) * share(*n).log2()).sum();
    if share(seen[0]) >= 0.9 {
        Some("mostly zero")
    } else if s.len() >= 2048 && entropy > 7.5 {
        Some("looks compressed or encrypted")
    } else if share(seen[0x20..0x7f].iter().sum()) >= 0.3 {
        Some("has readable strings")
    } else {
        None
    }
}

/// Python bytecode: the magic number names the interpreter, and the header
/// after it says how the cache is checked against its source.
fn pyc(b: &[u8], f: &mut Facts) -> Option<()> {
    // The last magic number of each 3.x release, 3.0 first.
    const LAST: [u64; 15] = [3131, 3151, 3180, 3230, 3310, 3351, 3379, 3394, 3413, 3425, 3439, 3495, 3531, 3571, 3649];
    let magic = le(b, 0, 2)?;
    if b.get(2..4)? != b"\r\n" {
        return None;
    }
    let version = match magic {
        62171..=62211 => (2, 7),
        3000..=3649 => (3, LAST.iter().position(|last| magic <= *last)?),
        _ => {
            f.kv("magic number", format!("{magic} (not a Python this reader knows)"));
            return None;
        }
    };
    f.both("python", format!("Python {}.{}", version.0, version.1));
    f.kv("magic number", magic.to_string());
    let (modified, size) = if version >= (3, 7) {
        let flags = le(b, 4, 4)?;
        if flags & 1 != 0 {
            f.kv("checked by", if flags & 2 != 0 { "source hash" } else { "source hash (never checked)" });
            return Some(());
        }
        f.kv("checked by", "source timestamp");
        (8, Some(12))
    } else {
        (4, (version >= (3, 3)).then_some(8))
    };
    f.kv("source modified", utc(le(b, modified, 4)? as i64));
    f.kv("source size", util::size(le(b, size?, 4)?));
    Some(())
}

/// Lua bytecode: the version byte, and 5.1/5.2's own description of the
/// machine it was compiled for.
fn luac(b: &[u8], f: &mut Facts) -> Option<()> {
    if b.starts_with(b"\x1bLJ") {
        f.both("lua", "LuaJIT");
        f.kv("bytecode version", b.get(3)?.to_string());
        return Some(());
    }
    let v = *b.strip_prefix(b"\x1bLua")?.first()?;
    f.both("lua", format!("Lua {}.{}", v >> 4, v & 15));
    let format = *b.get(5)?;
    f.kv("format", if format == 0 { "official".to_string() } else { format!("custom ({format})") });
    if matches!(v, 0x51 | 0x52) {
        let s = b.get(6..12)?;
        f.kv("byte order", if s[0] == 1 { "little-endian" } else { "big-endian" });
        f.kv("sizes", format!("int {}, size_t {}, instruction {}, number {} bytes", s[1], s[2], s[3], s[4]));
        f.kv("numbers", if s[5] == 0 { "floating point" } else { "integral" });
    }
    Some(())
}

/// A Dalvik executable: its version, and the tables its header counts.
fn dex(b: &[u8], f: &mut Facts) -> Option<()> {
    // Meta key, section name, the count's offset, bytes per entry.
    const TABLES: [(&str, &str, usize, u64); 6] = [
        ("strings", "string ids", 56, 4),
        ("types", "type ids", 64, 4),
        ("prototypes", "proto ids", 72, 12),
        ("fields", "field ids", 80, 8),
        ("methods", "method ids", 88, 8),
        ("classes", "class defs", 96, 32),
    ];
    let version = text(b.strip_prefix(b"dex\n")?.get(..3)?);
    f.both("dex version", format!("version {version}"));
    f.kv("declared size", util::size(le(b, 32, 4)?));
    f.kv("byte order", if le(b, 40, 4)? == 0x1234_5678 { "little-endian" } else { "big-endian" });
    for (key, name, at, each) in TABLES {
        let (n, off) = (le(b, at, 4)?, le(b, at + 4, 4)?);
        f.kv(key, n.to_string());
        if n > 0 {
            f.part(name, off, n * each, format!("{n} entries"));
        }
    }
    f.lead(util::counted(le(b, 96, 4)? as usize, "class", "classes"));
    f.lead(util::counted(le(b, 88, 4)? as usize, "method", "methods"));
    let (size, off) = (le(b, 104, 4)?, le(b, 108, 4)?);
    if size > 0 {
        f.part("data", off, size, "");
    }
    Some(())
}

/// A ZIP package: only that it is one, and how many members its end says.
fn zip(tail: &[u8], f: &mut Facts) {
    f.both("container", "a ZIP package");
    let end = tail.windows(4).rposition(|w| w == b"PK\x05\x06");
    if let Some(n) = end.and_then(|at| le(tail, at + 10, 2)).filter(|n| *n != 0xffff) {
        f.kv("members", n.to_string());
    }
}

/// An MSI stream's name: the installer packs two of its 64 name characters
/// into one code unit, and marks a table's stream with U+4840.
fn msi_name(name: &str) -> String {
    const SET: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz._";
    let mut out = String::new();
    for c in name.chars() {
        match c as u32 {
            u @ 0x3800..0x4800 => {
                out.push(char::from(SET[((u - 0x3800) & 63) as usize]));
                out.push(char::from(SET[((u - 0x3800) >> 6) as usize]));
            }
            u @ 0x4800..0x4840 => out.push(char::from(SET[(u - 0x4800) as usize])),
            0x4840 => {}
            _ => out.push(c),
        }
    }
    out
}

/// The Office family's own containers: an OLE2 compound file's streams, a
/// ZIP package, an Access database's engine, a OneNote file's kind.
fn office(id: &str, b: &[u8], tail: &[u8], f: &mut Facts) -> Option<()> {
    const ONE: [u8; 16] =
        [0xe4, 0x52, 0x5c, 0x7b, 0x8c, 0xd8, 0xa7, 0x4d, 0xae, 0xb1, 0x53, 0x78, 0xd0, 0x29, 0x96, 0xd3];
    const TOC: [u8; 16] =
        [0xa1, 0x2f, 0xff, 0x43, 0xd9, 0xef, 0x76, 0x4c, 0x9e, 0xe2, 0x10, 0xea, 0x57, 0x22, 0x76, 0x5f];
    const JET: [&str; 7] = [
        "Jet 3 (Access 97)",
        "Jet 4 (Access 2000–2003)",
        "ACE (Access 2007)",
        "ACE (Access 2010)",
        "ACE (Access 2013)",
        "ACE (Access 2016)",
        "ACE (Access 2019)",
    ];
    if b.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
        f.both("container", "OLE2 compound file");
        // The sector shifts are checked here: the compound-file reader
        // shifts by them before it looks at them.
        if !(9..=12).contains(&le(b, 30, 2)?) || le(b, 32, 2)? > 12 {
            return None;
        }
        let ole = crate::ole::Ole::open(b)?;
        for s in ole.streams().iter().take(ROWS) {
            let name: String = s.name.chars().filter(|c| !c.is_control()).collect();
            let table = id == "msi" && name.starts_with('\u{4840}');
            let name = if id == "msi" { msi_name(&name) } else { name };
            f.part(name, 0, s.size, if table { "table" } else { "stream" });
        }
        let n = ole.streams().len();
        f.both("streams", util::counted(n, "stream", "streams"));
    } else if b.starts_with(b"PK\x03\x04") {
        zip(tail, f);
    } else if b.starts_with(&ONE) {
        f.both("kind", "notebook section");
    } else if b.starts_with(&TOC) {
        f.both("kind", "notebook table of contents");
    } else if matches!(b.get(4..19)?, b"Standard Jet DB" | b"Standard ACE DB") {
        f.kv("engine", text(&b[4..19]));
        let v = usize::from(*b.get(0x14)?);
        f.both("version", JET.get(v).map_or_else(|| format!("unknown ({v})"), |s| s.to_string()));
    }
    Some(())
}

/// A macOS disk image's `koly` trailer: the file's last 512 bytes.
fn dmg(tail: &[u8], f: &mut Facts) -> Option<()> {
    let k = tail.get(tail.len().checked_sub(512)?..)?.strip_prefix(b"koly")?;
    let sectors = be(k, 488, 8)?;
    f.lead(format!("{} disk", util::size(sectors.saturating_mul(512))));
    f.kv("disk size", util::size(sectors.saturating_mul(512)));
    f.kv("sectors", sectors.to_string());
    f.kv("trailer version", be(k, 0, 4)?.to_string());
    f.kv("data fork", util::size(be(k, 28, 8)?));
    f.kv("property list", util::size(be(k, 220, 8)?));
    Some(())
}

/// A macOS package: the `xar!` header and its table of contents' sizes.
fn xar(b: &[u8], f: &mut Facts) -> Option<()> {
    const SUMS: [(u64, &str); 5] = [(0, "none"), (1, "SHA-1"), (2, "MD5"), (3, "SHA-256"), (4, "SHA-512")];
    b.strip_prefix(b"xar!")?;
    f.both("container", format!("xar archive version {}", be(b, 6, 2)?));
    f.kv("table of contents", format!("{} ({} packed)", util::size(be(b, 16, 8)?), util::size(be(b, 8, 8)?)));
    f.kv("checksum", pick(&SUMS, be(b, 24, 4)?, "algorithm"));
    Some(())
}

/// A snap: the squashfs superblock.
fn squashfs(b: &[u8], f: &mut Facts) -> Option<()> {
    const PACK: [(u64, &str); 6] = [(1, "gzip"), (2, "lzma"), (3, "lzo"), (4, "xz"), (5, "lz4"), (6, "zstd")];
    b.strip_prefix(b"hsqs")?;
    f.both("filesystem", format!("squashfs {}.{}", le(b, 28, 2)?, le(b, 30, 2)?));
    f.both("compression", pick(&PACK, le(b, 20, 2)?, "method"));
    let inodes = le(b, 4, 4)?;
    f.lead(util::counted(inodes as usize, "inode", "inodes"));
    f.kv("inodes", inodes.to_string());
    f.kv("block size", util::size(le(b, 12, 4)?));
    f.kv("made", utc(le(b, 8, 4)? as i64));
    f.kv("used", util::size(le(b, 40, 8)?));
    Some(())
}

/// A Windows image: the `MSWIM` header.
fn wim(b: &[u8], f: &mut Facts) -> Option<()> {
    b.strip_prefix(b"MSWIM\0\0\0")?;
    let (v, flags) = (le(b, 12, 4)?, le(b, 16, 4)?);
    f.kv("version", format!("{}.{}", v >> 16, v >> 8 & 0xff));
    let images = le(b, 44, 4)?;
    f.both("images", util::counted(images as usize, "image", "images"));
    let pack = [(0x2_0000, "XPRESS"), (0x4_0000, "LZX"), (0x8_0000, "LZMS")];
    let pack = match pack.iter().find(|(bit, _)| flags & bit != 0) {
        Some((_, name)) => name,
        None if flags & 2 == 0 => "none",
        None => "unknown",
    };
    f.both("compression", pack);
    if flags & 2 != 0 {
        f.kv("chunk size", util::size(le(b, 20, 4)?));
    }
    f.kv("part", format!("{} of {}", le(b, 40, 2)?, le(b, 42, 2)?));
    let marks = [(4, "read-only"), (8, "spanned"), (0x40, "write in progress")];
    let marks: Vec<&str> = marks.iter().filter(|(bit, _)| flags & bit != 0).map(|(_, s)| *s).collect();
    if !marks.is_empty() {
        f.kv("flags", marks.join(", "));
    }
    Some(())
}

/// A VMDK descriptor's `createType`, wherever the text holds it.
fn create_type(desc: &[u8]) -> Option<String> {
    let rest = &desc[find(desc, b"createType=\"")? + 12..];
    Some(text(&rest[..rest.iter().position(|c| *c == b'"')?.min(64)]))
}

/// A virtual disk, told apart by its magic: QCOW, VMDK, VHDX, VDI or VHD.
fn disk(b: &[u8], tail: &[u8], f: &mut Facts) -> Option<()> {
    const KINDS: [(u64, &str); 3] = [(2, "fixed"), (3, "dynamic"), (4, "differencing")];
    let footer = tail.len().checked_sub(512).map(|at| &tail[at..]).filter(|k| k.starts_with(b"conectix"));
    if b.starts_with(b"QFI\xfb") {
        let v = be(b, 4, 4)?;
        f.both("format", if v == 1 { "QCOW".to_string() } else { format!("QCOW2 (version {v})") });
        f.both("virtual size", util::size(be(b, 24, 8)?));
        let (bits, crypt) = if v == 1 { (be(b, 32, 1)?, be(b, 36, 4)?) } else { (be(b, 20, 4)?, be(b, 32, 4)?) };
        f.kv("cluster size", pow2(bits));
        f.kv("encryption", pick(&[(0, "none"), (1, "AES"), (2, "LUKS")], crypt, "method"));
        let backing = be(b, 8, 8)?;
        if backing != 0 {
            f.kv("backing file", text(span(b, usize::try_from(backing).ok()?, be(b, 16, 4)?.min(1023))?));
        }
    } else if b.starts_with(b"KDMV") {
        f.both("format", format!("VMDK sparse extent (version {})", le(b, 4, 4)?));
        f.both("virtual size", util::size(le(b, 12, 8)?.saturating_mul(512)));
        f.kv("grain size", util::size(le(b, 20, 8)?.saturating_mul(512)));
        let at = usize::try_from(le(b, 28, 8)?.checked_mul(512)?).ok()?;
        f.kv("kind", create_type(span(b, at, le(b, 36, 8)?.saturating_mul(512).min(1 << 16))?)?);
    } else if b.starts_with(b"vhdxfile") {
        f.both("format", "VHDX");
        f.kv("creator", utf16(b.get(8..520)?));
    } else if b.get(64..68) == Some(&[0x7f, 0x10, 0xda, 0xbe]) {
        f.both("format", "VDI");
        f.kv("creator", text(&b[..64]).trim_matches(['<', '>', ' ']));
        let v = le(b, 68, 4)?;
        f.kv("version", format!("{}.{}", v >> 16, v & 0xffff));
        if v >> 16 == 1 {
            f.both("virtual size", util::size(le(b, 368, 8)?));
            f.kv(
                "kind",
                pick(&[(1, "dynamic"), (2, "fixed"), (3, "undo"), (4, "differencing")], le(b, 76, 4)?, "type"),
            );
        }
    } else if let Some(k) = footer.or_else(|| b.starts_with(b"conectix").then_some(b)) {
        f.both("format", "VHD");
        f.both("virtual size", util::size(be(k, 48, 8)?));
        f.kv("kind", pick(&KINDS, be(k, 60, 4)?, "type"));
        f.kv("made", utc(be(k, 24, 4)? as i64 + 946_684_800));
        let v = be(k, 32, 4)?;
        f.kv("creator", format!("{} {}.{}", text(k.get(28..32)?), v >> 16, v & 0xffff));
    } else {
        let kind = create_type(&b[..b.len().min(4096)])?;
        f.both("format", "VMDK descriptor (text)");
        f.kv("kind", kind);
    }
    Some(())
}

/// A SNES ROM's internal header: where its checksum and the checksum's
/// complement add up, past a copier's 512-byte header when there is one.
fn snes(b: &[u8], size: u64) -> Option<(usize, &'static str)> {
    let skip = if size % 1024 == 512 { 512 } else { 0 };
    [(0x7fc0 + skip, "LoROM"), (0xffc0 + skip, "HiROM")]
        .into_iter()
        .find(|(at, _)| le(b, at + 0x1c, 2).zip(le(b, at + 0x1e, 2)).is_some_and(|(not, sum)| not ^ sum == 0xffff))
}

/// A console ROM, told apart by its header: NES, Nintendo 64, Game Boy,
/// Game Boy Advance, Nintendo DS, SNES — else only what its name says.
fn rom(b: &[u8], size: u64, ext: &str, f: &mut Facts) -> Option<()> {
    const CARTS: [(std::ops::RangeInclusive<u8>, &str); 12] = [
        (0..=0, "ROM only"),
        (1..=3, "MBC1"),
        (5..=6, "MBC2"),
        (0x0b..=0x0d, "MMM01"),
        (0x0f..=0x13, "MBC3"),
        (0x19..=0x1e, "MBC5"),
        (0x20..=0x20, "MBC6"),
        (0x22..=0x22, "MBC7"),
        (0xfc..=0xfc, "Pocket Camera"),
        (0xfd..=0xfd, "TAMA5"),
        (0xfe..=0xfe, "HuC3"),
        (0xff..=0xff, "HuC1"),
    ];
    const BY_EXT: [(&str, &str); 9] = [
        ("nes", "NES"),
        ("gb", "Game Boy"),
        ("gbc", "Game Boy Color"),
        ("gba", "Game Boy Advance"),
        ("sfc", "SNES"),
        ("smc", "SNES"),
        ("n64", "Nintendo 64"),
        ("z64", "Nintendo 64"),
        ("nds", "Nintendo DS"),
    ];
    let n64 = match b.get(..4) {
        Some([0x80, 0x37, 0x12, 0x40]) => Some((1, "big-endian (.z64)")),
        Some([0x37, 0x80, 0x40, 0x12]) => Some((2, "byte-swapped (.v64)")),
        Some([0x40, 0x12, 0x37, 0x80]) => Some((4, "little-endian (.n64)")),
        _ => None,
    };
    let title = |f: &mut Facts, raw: &[u8]| {
        let t = text(raw);
        if !t.is_empty() {
            f.both("title", t);
        }
    };
    if let Some(h) = b.get(..16).filter(|h| h.starts_with(b"NES\x1a")) {
        let nes2 = h[7] & 0x0c == 0x08;
        f.lead("NES");
        f.kv("system", if nes2 { "NES (NES 2.0 header)" } else { "NES (iNES header)" });
        // An old dump's bytes 7–15 may hold a ripper's signature: then
        // only the mapper's low half can be believed.
        let clean = nes2 || h[12..16] == [0; 4];
        let mapper = u32::from(h[6] >> 4)
            | if clean { u32::from(h[7] & 0xf0) } else { 0 }
            | if nes2 { u32::from(h[8] & 0x0f) << 8 } else { 0 };
        let (prg, chr) = if nes2 { (h[9] & 0x0f, h[9] >> 4) } else { (0, 0) };
        // NES 2.0's exponent form (a high nibble of 15) is left unsaid.
        if prg != 15 {
            let prg = (u64::from(prg) << 8 | u64::from(h[4])) * 16384;
            f.lead(format!("{} PRG", util::size(prg)));
            f.kv("program rom", util::size(prg));
        }
        if chr != 15 {
            let chr = (u64::from(chr) << 8 | u64::from(h[5])) * 8192;
            f.kv("character rom", if chr == 0 { "none (uses RAM)".to_string() } else { util::size(chr) });
        }
        f.lead(format!("mapper {mapper}"));
        f.kv("mapper", mapper.to_string());
        f.kv(
            "mirroring",
            match h[6] & 9 {
                0 => "horizontal",
                1 => "vertical",
                _ => "four-screen",
            },
        );
        f.kv("battery", if h[6] & 2 != 0 { "yes" } else { "no" });
        if h[6] & 4 != 0 {
            f.kv("trainer", "512 bytes");
        }
    } else if let Some((unit, order)) = n64 {
        f.both("system", "Nintendo 64");
        f.kv("byte order", order);
        let fixed: Vec<u8> = b.get(0x20..0x40)?.chunks(unit).flat_map(|c| c.iter().rev().copied()).collect();
        title(f, &fixed[..20]);
        f.kv("game code", text(&fixed[0x1b..0x1f]));
    } else if b.get(0x104..0x108) == Some(&[0xce, 0xed, 0x66, 0x66]) {
        let cgb = *b.get(0x143)?;
        f.both(
            "system",
            match cgb {
                0xc0 => "Game Boy Color",
                0x80 => "Game Boy (Color enhanced)",
                _ => "Game Boy",
            },
        );
        title(f, &b[0x134..if cgb & 0x80 != 0 { 0x13f } else { 0x144 }]);
        let (cart, rom, ram) = (*b.get(0x147)?, *b.get(0x148)?, *b.get(0x149)?);
        let cart = CARTS.iter().find(|(r, _)| r.contains(&cart)).map_or_else(|| format!("type {cart}"), |c| c.1.into());
        f.both("cartridge", cart);
        if rom <= 8 {
            f.kv("rom size", util::size(32768 << rom));
        }
        if let Some(kb) = [0u64, 0, 8, 32, 128, 64].get(usize::from(ram)) {
            f.kv("ram size", if *kb == 0 { "none".to_string() } else { util::size(kb * 1024) });
        }
    } else if b.get(0xb2) == Some(&0x96) && b.get(4..8) == Some(&[0x24, 0xff, 0xae, 0x51]) {
        f.both("system", "Game Boy Advance");
        title(f, &b[0xa0..0xac]);
        f.kv("game code", text(&b[0xac..0xb0]));
        f.kv("maker code", text(&b[0xb0..0xb2]));
    } else if b.get(0x15c..0x15e) == Some(&[0x56, 0xcf]) {
        f.both("system", if b[0x12] & 2 != 0 { "Nintendo DSi" } else { "Nintendo DS" });
        title(f, &b[..12]);
        f.kv("game code", text(&b[12..16]));
        f.kv("maker code", text(&b[16..18]));
        if b[0x14] <= 16 {
            f.kv("capacity", util::size(131_072 << b[0x14]));
        }
    } else if let Some((at, map)) = snes(b, size) {
        f.both("system", "SNES");
        title(f, b.get(at..at + 21)?);
        f.kv("mapping", if b[at + 0x15] & 0x10 != 0 { format!("{map}, fast") } else { map.to_string() });
        if b[at + 0x17] <= 16 {
            f.kv("rom size", util::size(1024 << b[at + 0x17]));
        }
        if (1..=16).contains(&b[at + 0x18]) {
            f.kv("ram size", util::size(1024 << b[at + 0x18]));
        }
        if let Some(region) = ["Japan", "North America", "Europe"].get(usize::from(b[at + 0x19])) {
            f.kv("region", *region);
        }
    } else {
        let system = BY_EXT.iter().find(|(e, _)| *e == ext)?.1;
        f.lead(system);
        f.kv("system", format!("{system}, by its extension: no header found"));
    }
    Some(())
}

/// A Blender scene: pointer size, byte order and the version that saved it.
fn blend(b: &[u8], f: &mut Facts) -> Option<()> {
    if b.starts_with(b"\x1f\x8b") || b.starts_with(b"\x28\xb5\x2f\xfd") {
        let how = if b[0] == 0x1f { "gzip" } else { "zstd" };
        f.both("compression", format!("{how}-compressed"));
        return Some(());
    }
    let h = b.strip_prefix(b"BLENDER")?;
    // Blender 5 widened the header: its size and format, then four digits.
    let (pointer, order, digits) =
        if h.first()?.is_ascii_digit() { (b'-', *h.get(5)?, h.get(6..10)?) } else { (h[0], *h.get(1)?, h.get(2..5)?) };
    let v: u32 = std::str::from_utf8(digits).ok()?.parse().ok()?;
    f.both("saved by", format!("Blender {}.{}", v / 100, v % 100));
    f.kv("pointers", if pointer == b'_' { "32-bit" } else { "64-bit" });
    f.kv("byte order", if order == b'V' { "big-endian" } else { "little-endian" });
    Some(())
}

/// An FBX model: the binary header's version, or that the file is text.
fn fbx(b: &[u8], f: &mut Facts) -> Option<()> {
    let version = |v: u64| format!("FBX {}.{}", v / 1000, v % 1000 / 100);
    if b.starts_with(b"Kaydara FBX Binary  \0") {
        f.kv("encoding", "binary");
        f.both("version", version(le(b, 23, 4)?));
    } else if b.starts_with(b"; FBX") {
        f.both("encoding", "ASCII");
        let head = &b[..b.len().min(4096)];
        let digits = text(head.get(find(head, b"FBXVersion: ")? + 12..)?.get(..4)?);
        f.both("version", version(digits.parse().ok()?));
    }
    Some(())
}

/// A binary glTF: its chunks, and what the JSON chunk says of the scene.
fn glb(b: &[u8], f: &mut Facts) -> Option<()> {
    b.strip_prefix(b"glTF")?;
    f.kv("container version", le(b, 4, 4)?.to_string());
    f.kv("declared length", util::size(le(b, 8, 4)?));
    let (mut at, mut json) = (12usize, None);
    for _ in 0..16 {
        let (Some(len), Some(kind)) = (le(b, at, 4), b.get(at + 4..at + 8)) else { break };
        let (name, note) = match kind {
            b"JSON" => ("JSON", "the scene description"),
            b"BIN\0" => ("BIN", "buffer data"),
            _ => ("unknown", ""),
        };
        f.part(name, at as u64 + 8, len, note);
        if kind == b"JSON" {
            json = json.or(span(b, at + 8, len));
        }
        at = at.checked_add(8)?.checked_add(len as usize)?;
    }
    let v: serde_json::Value = serde_json::from_slice(json?).ok()?;
    f.both("gltf", format!("glTF {}", v["asset"]["version"].as_str()?));
    if let Some(g) = v["asset"]["generator"].as_str() {
        f.kv("generator", g);
    }
    for key in ["scenes", "nodes", "meshes", "materials", "textures", "animations"] {
        let n = v[key].as_array().map_or(0, Vec::len);
        if n > 0 {
            f.kv(key, n.to_string());
        }
        if key == "meshes" && n > 0 {
            f.lead(util::counted(n, "mesh", "meshes"));
        }
    }
    Some(())
}

/// A SketchUp model: two length-prefixed UTF-16 strings, its name and the
/// version that saved it. A 2021+ model is a ZIP package.
fn skp(b: &[u8], tail: &[u8], f: &mut Facts) -> Option<()> {
    if b.starts_with(b"PK\x03\x04") {
        zip(tail, f);
        return Some(());
    }
    // A marker, a length in code units, the text: the string and its end.
    let string = |at: usize| {
        let end = at + 4 + 2 * usize::from(*b.get(at..)?.strip_prefix(b"\xff\xfe\xff")?.first()?);
        Some((utf16(b.get(at + 4..end)?), end))
    };
    let (name, next) = string(0)?;
    if name != "SketchUp Model" {
        return None;
    }
    f.both("saved by", format!("SketchUp {}", string(next)?.0.trim_matches(['{', '}'])));
    Some(())
}

/// A Rhino model: the archive version after its fixed first line.
fn rhino(b: &[u8], f: &mut Facts) -> Option<()> {
    let v: u32 = text(b.strip_prefix(b"3D Geometry File Format ")?.get(..8)?).parse().ok()?;
    f.both("saved for", format!("Rhino {}", if v >= 50 { v / 10 } else { v }));
    f.kv("archive version", v.to_string());
    Some(())
}

/// A DjVu document: one page or many, the first page's size, its chunks.
fn djvu(b: &[u8], f: &mut Facts) -> Option<()> {
    b.strip_prefix(b"AT&TFORM")?;
    let form = |at: usize| (b.get(at..at + 4)? == b"FORM").then(|| b.get(at + 8..at + 12)).flatten();
    let mut page = None;
    match b.get(12..16)? {
        b"DJVU" => {
            f.both("kind", "single page");
            page = Some(4);
        }
        b"DJVM" if b.get(16..20)? == b"DIRM" => {
            let (bundled, n) = (*b.get(24)? & 0x80 != 0, be(b, 25, 2)? as usize);
            f.kv("kind", if bundled { "multi-page, bundled" } else { "multi-page, indirect" });
            // A bundled document lists where each component starts: the
            // pages are the components that are `DJVU` forms, when the
            // bytes read reach every one of them.
            let at: Vec<usize> = (0..n).map_while(|i| be(b, 27 + 4 * i, 4)).map(|o| o as usize).collect();
            let kinds: Vec<&[u8]> = at.iter().map_while(|o| form(*o)).collect();
            if bundled && n > 0 && kinds.len() == n {
                let pages = kinds.iter().filter(|k| **k == b"DJVU").count();
                f.both("pages", util::counted(pages, "page", "pages"));
                page = at.iter().zip(&kinds).find(|(_, k)| **k == b"DJVU").map(|(o, _)| *o);
            } else {
                f.both("component files", util::counted(n, "component file", "component files"));
            }
        }
        b"DJVM" => f.both("kind", "multi-page"),
        b"DJVI" => f.both("kind", "shared data"),
        b"THUM" => f.both("kind", "thumbnails"),
        _ => return None,
    }
    if let Some(at) = page.filter(|at| b.get(at + 12..at + 16) == Some(b"INFO")) {
        f.kv("page size", format!("{} × {} px", be(b, at + 20, 2)?, be(b, at + 22, 2)?));
        f.kv("resolution", format!("{} dpi", le(b, at + 26, 2)?));
    }
    let mut at = 16usize;
    for _ in 0..ROWS {
        let (Some(id), Some(len)) = (b.get(at..at + 4), be(b, at + 4, 4)) else { break };
        if !id.iter().all(u8::is_ascii_alphanumeric) {
            break;
        }
        let kind = form(at).map(|k| format!(" ({})", text(k))).unwrap_or_default();
        f.part(format!("{}{kind}", text(id)), at as u64 + 8, len, "");
        at = usize::try_from(at as u64 + 8 + len + (len & 1)).ok()?;
    }
    Some(())
}

/// Compiled HTML help: the `ITSF` header.
fn chm(b: &[u8], f: &mut Facts) -> Option<()> {
    const LANGS: [(u64, &str); 14] = [
        (0x404, "Chinese, Traditional"),
        (0x407, "German"),
        (0x409, "English, United States"),
        (0x40a, "Spanish"),
        (0x40c, "French"),
        (0x410, "Italian"),
        (0x411, "Japanese"),
        (0x412, "Korean"),
        (0x413, "Dutch"),
        (0x415, "Polish"),
        (0x416, "Portuguese, Brazil"),
        (0x419, "Russian"),
        (0x804, "Chinese, Simplified"),
        (0x809, "English, United Kingdom"),
    ];
    b.strip_prefix(b"ITSF")?;
    f.both("version", format!("ITSF version {}", le(b, 4, 4)?));
    let lang = le(b, 20, 4)?;
    let name = named(&LANGS, lang).map(|n| format!(" ({n})")).unwrap_or_default();
    f.kv("language", format!("0x{lang:04x}{name}"));
    Some(())
}

/// A Palm database's date: seconds since 1904 when the top bit is set,
/// else since 1970.
fn palm(secs: u64) -> String {
    utc(if secs & 0x8000_0000 != 0 { secs as i64 - 2_082_844_800 } else { secs as i64 })
}

/// A Mobipocket book: the Palm database around it, then the book's own
/// title and author when its first record holds them.
fn mobi(b: &[u8], f: &mut Facts) -> Option<()> {
    const PACK: [(u64, &str); 3] = [(1, "none"), (2, "PalmDOC"), (17480, "Huffman")];
    let kind = b.get(60..68)?;
    if !matches!(kind, b"BOOKMOBI" | b"TEXtREAd") {
        return None;
    }
    // The database name stands for the title until the book says its own.
    f.both("title", text(&b[..32]));
    f.kv("kind", text(kind));
    f.kv("records", be(b, 76, 2)?.to_string());
    for (key, at) in [("made", 36), ("changed", 40)] {
        let secs = be(b, at, 4)?;
        if secs != 0 {
            f.kv(key, palm(secs));
        }
    }
    let r = usize::try_from(be(b, 78, 4)?).ok()?;
    f.kv("compression", pick(&PACK, be(b, r, 2)?, "method"));
    f.kv("text length", util::size(be(b, r.checked_add(4)?, 4)?));
    f.kv("encryption", if be(b, r + 12, 2)? == 0 { "none" } else { "encrypted (DRM)" });
    if b.get(r + 16..r + 20)? != b"MOBI" {
        return Some(());
    }
    let utf8 = be(b, r + 28, 4)? == 65001;
    let decode = |raw: &[u8]| {
        if utf8 { text(raw) } else { text(raw.iter().map(|c| char::from(*c)).collect::<String>().as_bytes()) }
    };
    let full = span(b, r.checked_add(usize::try_from(be(b, r + 84, 4)?).ok()?)?, be(b, r + 88, 4)?.min(1024));
    if let Some(full) = full.map(decode).filter(|t| !t.is_empty()) {
        f.lead[0] = full.clone();
        f.meta[0].1 = full;
    }
    if be(b, r + 128, 4)? & 0x40 == 0 {
        return Some(());
    }
    let x = r.checked_add(16)?.checked_add(usize::try_from(be(b, r + 20, 4)?).ok()?)?;
    if b.get(x..x.checked_add(4)?)? != b"EXTH" {
        return None;
    }
    let mut at = x + 12;
    for _ in 0..be(b, x + 8, 4)?.min(ROWS as u64) {
        let (kind, len) = (be(b, at, 4)?, usize::try_from(be(b, at + 4, 4)?).ok()?);
        let value = b.get(at + 8..at.checked_add(len)?)?;
        match kind {
            100 => f.both("author", decode(value)),
            101 => f.kv("publisher", decode(value)),
            _ => {}
        }
        at += len;
    }
    Some(())
}

/// A Microsoft Reader book: only its header's version.
fn lit(b: &[u8], f: &mut Facts) -> Option<()> {
    b.strip_prefix(b"ITOLITLS")?;
    f.both("version", format!("version {}", le(b, 8, 4)?));
    Some(())
}

/// A Parquet footer's `created_by`: the length-prefixed text around the
/// word "version" — found only when its own length says where it ends.
fn created_by(foot: &[u8]) -> Option<String> {
    const WORD: &[u8] = b" version ";
    let printable = |c: &&u8| (0x20..0x7f).contains(*c);
    let at = foot.windows(WORD.len()).rposition(|w| w == WORD)?;
    let start = at - foot[..at].iter().rev().take_while(printable).count();
    let end = at + foot[at..].iter().take_while(printable).count();
    (start.max(1)..at).find(|p| p + usize::from(foot[p - 1]) == end).map(|p| text(&foot[p..end]))
}

/// A Parquet table: the magic at both ends, the footer's length and who
/// wrote it.
fn parquet(b: &[u8], tail: &[u8], f: &mut Facts) -> Option<()> {
    b.strip_prefix(b"PAR1")?;
    let end = tail.len().checked_sub(8)?;
    match &tail[end + 4..] {
        b"PAR1" => {}
        b"PARE" => f.kv("footer", "encrypted"),
        _ => {
            f.both("footer", "missing: the file is cut or still being written");
            return None;
        }
    }
    let len = le(tail, end, 4)?;
    f.kv("footer length", util::size(len));
    let foot = &tail[end.saturating_sub(usize::try_from(len).ok()?)..end];
    f.both("written by", created_by(foot)?);
    Some(())
}

/// An Avro value: its zigzag length, then its bytes.
fn avro_bytes<'a>(b: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    let n = varint(b, at)?;
    let s = span(b, *at, n >> 1).filter(|_| n & 1 == 0)?;
    *at += s.len();
    Some(s)
}

/// An Avro container: the header's metadata map — its codec, and its
/// schema's record and field names.
fn avro(b: &[u8], f: &mut Facts) -> Option<()> {
    b.strip_prefix(b"Obj\x01")?;
    let (mut at, mut codec, mut schema) = (4usize, "none".to_string(), None);
    'map: for _ in 0..16 {
        // A block's count, zigzag: a negative one is followed by its size.
        let n = varint(b, &mut at)?;
        if n == 0 {
            break;
        }
        let n = if n & 1 == 1 {
            varint(b, &mut at)?;
            (n >> 1) + 1
        } else {
            n >> 1
        };
        for i in 0..n {
            if i as usize == ROWS {
                break 'map;
            }
            let (key, value) = (avro_bytes(b, &mut at)?, avro_bytes(b, &mut at)?);
            match key {
                b"avro.codec" if value != b"null" => codec = text(value),
                b"avro.schema" => schema = serde_json::from_slice::<serde_json::Value>(value).ok(),
                _ => {}
            }
        }
    }
    if let Some(schema) = schema {
        match schema["name"].as_str() {
            Some(name) => f.both("record", name),
            None => f.kv("schema", schema["type"].as_str().or(schema.as_str()).unwrap_or("a union or nested type")),
        }
        if let Some(fields) = schema["fields"].as_array() {
            f.lead(util::counted(fields.len(), "field", "fields"));
            let names: Vec<&str> = fields.iter().take(64).filter_map(|x| x["name"].as_str()).collect();
            f.kv("fields", names.join(", "));
        }
    }
    if codec == "none" {
        f.kv("compression", codec);
    } else {
        f.both("compression", codec);
    }
    Some(())
}

/// An ORC table: the postscript before the file's last byte, which is its
/// length.
fn orc(b: &[u8], tail: &[u8], f: &mut Facts) -> Option<()> {
    const PACK: [(u64, &str); 6] = [(0, "none"), (1, "zlib"), (2, "snappy"), (3, "LZO"), (4, "LZ4"), (5, "zstd")];
    b.strip_prefix(b"ORC")?;
    let (n, end) = (usize::from(*tail.last()?), tail.len() - 1);
    let ps = tail.get(end.checked_sub(n)?..end).filter(|ps| ps.ends_with(b"ORC"))?;
    f.kv("postscript", util::size(n as u64));
    // Protobuf: a varint tag, then a varint or a length-prefixed value.
    let mut at = 0usize;
    for _ in 0..32 {
        let Some(tag) = varint(ps, &mut at) else { break };
        let v = varint(ps, &mut at)?;
        match (tag >> 3, tag & 7) {
            (1, 0) => f.kv("footer length", util::size(v)),
            (2, 0) => f.both("compression", pick(&PACK, v, "method")),
            (_, 0) => {}
            (_, 2) => at = at.checked_add(usize::try_from(v).ok()?)?,
            _ => break,
        }
    }
    Some(())
}

const LINKS: [(u64, &str); 15] = [
    (0, "BSD loopback"),
    (1, "Ethernet"),
    (9, "PPP"),
    (101, "Raw IP"),
    (105, "IEEE 802.11"),
    (108, "OpenBSD loopback"),
    (113, "Linux cooked"),
    (127, "802.11 radiotap"),
    (189, "USB (Linux)"),
    (195, "IEEE 802.15.4"),
    (220, "USB (Linux, mmapped)"),
    (228, "Raw IPv4"),
    (229, "Raw IPv6"),
    (251, "Bluetooth LE"),
    (276, "Linux cooked v2"),
];

/// How many packets the bytes read hold: said exactly for a whole file,
/// as a floor for a longer one.
fn packets(f: &mut Facts, n: u64, whole: bool) {
    let said = if n == 1 { "1 packet".to_string() } else { format!("{n} packets") };
    f.lead(if whole { said } else { format!("{said} in the first {}", util::size(1 << 20)) });
    f.kv(if whole { "packets" } else { "packets (in the bytes read)" }, n.to_string());
}

/// A packet capture: the global header, then every record header the
/// bytes read hold — a count and the first and last times, no payload.
fn pcap(b: &[u8], size: u64, f: &mut Facts) -> Option<()> {
    let (big, nanos) = match b.get(..4)? {
        [0xa1, 0xb2, 0xc3, 0xd4] => (true, false),
        [0xd4, 0xc3, 0xb2, 0xa1] => (false, false),
        [0xa1, 0xb2, 0x3c, 0x4d] => (true, true),
        [0x4d, 0x3c, 0xb2, 0xa1] => (false, true),
        [0x0a, 0x0d, 0x0d, 0x0a] => return pcapng(b, size, f),
        _ => return None,
    };
    let n = |at: usize, len: usize| num(b, at, len, big);
    f.kv("format", format!("pcap {}.{}", n(4, 2)?, n(6, 2)?));
    f.kv("byte order", if big { "big-endian" } else { "little-endian" });
    f.kv("timestamps", if nanos { "nanoseconds" } else { "microseconds" });
    f.kv("snapshot length", format!("{} bytes", n(16, 4)?));
    let link = pick(&LINKS, n(20, 4)? & 0x0fff_ffff, "link type");
    f.kv("link type", link.clone());
    let (mut at, mut count, mut times) = (24usize, 0u64, None);
    while let (Some(secs), Some(len)) = (n(at, 4), n(at + 8, 4)) {
        let Some(next) = usize::try_from(at as u64 + 16 + len).ok().filter(|next| *next <= b.len()) else { break };
        times = Some((times.map_or(secs, |(first, _)| first), secs));
        count += 1;
        at = next;
    }
    packets(f, count, b.len() as u64 == size);
    f.lead(link);
    if let Some((first, last)) = times {
        f.kv("first packet", utc(first as i64));
        f.kv("last packet", utc(last as i64));
    }
    Some(())
}

/// A pcapng capture: the section header, each interface as a part, and a
/// count of the packet blocks in the bytes read.
fn pcapng(b: &[u8], size: u64, f: &mut Facts) -> Option<()> {
    let big = match b.get(8..12)? {
        [0x1a, 0x2b, 0x3c, 0x4d] => true,
        [0x4d, 0x3c, 0x2b, 0x1a] => false,
        _ => return None,
    };
    let n = |at: usize, len: usize| num(b, at, len, big);
    f.kv("format", format!("pcapng {}.{}", n(12, 2)?, n(14, 2)?));
    f.kv("byte order", if big { "big-endian" } else { "little-endian" });
    // The section header's options: 4 is the application that wrote it.
    let (mut at, end) = (24usize, (n(4, 4)? as usize).saturating_sub(4));
    while let (Some(code), Some(len)) = (n(at, 2), n(at + 2, 2)) {
        if code == 0 || at + 4 > end {
            break;
        }
        if code == 4 {
            f.kv("written by", text(b.get(at + 4..at + 4 + len as usize)?));
        }
        at += 4 + (len as usize).next_multiple_of(4);
    }
    let (mut at, mut count, mut links) = (0usize, 0u64, Vec::new());
    while let (Some(kind), Some(len)) = (n(at, 4), n(at + 4, 4)) {
        let Some(next) = at.checked_add(len as usize).filter(|next| len >= 12 && *next <= b.len()) else { break };
        match kind {
            1 if links.len() < ROWS => {
                let link = pick(&LINKS, n(at + 8, 2).unwrap_or(0), "link type");
                let note = format!("{link} · snapshot length {} bytes", n(at + 12, 4).unwrap_or(0));
                f.part(format!("interface {}", links.len()), at as u64, len, note);
                links.push(link);
            }
            2 | 3 | 6 => count += 1,
            // Another section may change byte order: this one ends here.
            0x0a0d_0d0a if at > 0 => break,
            _ => {}
        }
        at = next;
    }
    f.kv("interfaces", links.len().to_string());
    packets(f, count, b.len() as u64 == size);
    links.dedup();
    f.lead(links.join(", "));
    Some(())
}

/// A DICOM file: its transfer syntax, modality and image size — only
/// those three elements are ever read. Nothing that names a patient is
/// looked at, let alone shown.
fn dcm(b: &[u8], f: &mut Facts) -> Option<()> {
    const ROOT: &str = "1.2.840.10008.1.2";
    const SYNTAX: [(&str, &str); 13] = [
        ("", "Implicit VR Little Endian"),
        (".1", "Explicit VR Little Endian"),
        (".1.99", "Deflated Explicit VR Little Endian"),
        (".2", "Explicit VR Big Endian"),
        (".4.50", "JPEG Baseline"),
        (".4.51", "JPEG Extended"),
        (".4.57", "JPEG Lossless"),
        (".4.70", "JPEG Lossless (first-order prediction)"),
        (".4.80", "JPEG-LS Lossless"),
        (".4.81", "JPEG-LS Near-lossless"),
        (".4.90", "JPEG 2000 Lossless"),
        (".4.91", "JPEG 2000"),
        (".5", "RLE Lossless"),
    ];
    const UNDEFINED: u64 = 0xffff_ffff;
    if b.get(128..132)? != b"DICM" {
        return None;
    }
    let long = |vr: &[u8]| {
        matches!(
            vr,
            b"OB" | b"OD" | b"OF" | b"OL" | b"OV" | b"OW" | b"SQ" | b"SV" | b"UC" | b"UN" | b"UR" | b"UT" | b"UV"
        )
    };
    // `implicit`: the data set has no VRs. `walk`: it can be walked as it
    // lies (not deflated, not big-endian). `depth`: inside a sequence of
    // undefined length, whose elements are another object's, not this one's.
    let (mut at, mut depth, mut implicit, mut walk, mut rows) = (132usize, 0u32, false, true, None);
    for _ in 0..4096 {
        let (group, el) = (le(b, at, 2)?, le(b, at + 2, 2)?);
        if group != 2 && (!walk || (depth == 0 && group > 0x28)) {
            break;
        }
        let (len, body) = if group == 0xfffe || (implicit && group != 2) {
            (le(b, at + 4, 4)?, at + 8)
        } else {
            match b.get(at + 4..at + 6)? {
                vr if long(vr) => (le(b, at + 8, 4)?, at + 12),
                vr if vr.iter().all(u8::is_ascii_uppercase) => (le(b, at + 6, 2)?, at + 8),
                _ => break,
            }
        };
        if len == UNDEFINED {
            depth += 1;
            at = body;
            continue;
        }
        match (depth, group, el) {
            (_, 0xfffe, 0xe00d | 0xe0dd) => depth = depth.saturating_sub(1),
            (0, 2, 0x10) => {
                let uid = text(span(b, body, len)?);
                let name = uid.strip_prefix(ROOT).and_then(|rest| SYNTAX.iter().find(|(s, _)| *s == rest));
                implicit = uid == ROOT;
                walk = !matches!(uid.strip_prefix(ROOT), Some(".1.99" | ".2"));
                f.kv("transfer syntax", name.map_or(uid.clone(), |(_, n)| format!("{n} ({uid})")));
            }
            (0, 8, 0x60) => f.both("modality", text(span(b, body, len)?)),
            (0, 0x28, 0x10) => rows = le(b, body, 2),
            (0, 0x28, 0x11) => f.both("image size", format!("{} × {} px", le(b, body, 2)?, rows?)),
            _ => {}
        }
        at = body.checked_add(len as usize)?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(id: &str, b: &[u8]) -> Facts {
        facts(id, Bytes::of(b), id)
    }

    fn kv<'a>(f: &'a Facts, k: &str) -> &'a str {
        f.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or_else(|| panic!("no {k}: {f:?}"))
    }

    /// `bytes` with each `(offset, value)` written over it.
    fn patch(len: usize, at: &[(usize, &[u8])]) -> Vec<u8> {
        let mut b = vec![0u8; len];
        for (o, v) in at {
            b[*o..*o + v.len()].copy_from_slice(v);
        }
        b
    }

    fn pyc_sample() -> Vec<u8> {
        patch(
            16,
            &[
                (0, &3531u16.to_le_bytes()),
                (2, b"\r\n"),
                (8, &1_796_376_600u32.to_le_bytes()),
                (12, &2048u32.to_le_bytes()),
            ],
        )
    }

    #[test]
    fn a_pyc_names_its_python_and_how_it_is_checked() {
        let f = of("pyc", &pyc_sample());
        assert_eq!(f.lead, ["Python 3.12"]);
        assert_eq!(kv(&f, "source modified"), "2026-12-04 09:30:00 UTC");
        assert_eq!(kv(&f, "source size"), "2.0 KB");
        let hashed = patch(16, &[(0, &3627u16.to_le_bytes()), (2, b"\r\n"), (4, &[3])]);
        let f = of("pyc", &hashed);
        assert_eq!((f.lead[0].as_str(), kv(&f, "checked by")), ("Python 3.14", "source hash"));
        let old = patch(8, &[(0, &62211u16.to_le_bytes()), (2, b"\r\n")]);
        assert_eq!(of("pyc", &old).lead, ["Python 2.7"]);
        for (magic, v) in [(3131, "3.0"), (3394, "3.7"), (3413, "3.8"), (3495, "3.11"), (3571, "3.13")] {
            let b = patch(16, &[(0, &(magic as u16).to_le_bytes()), (2, b"\r\n")]);
            assert_eq!(of("pyc", &b).lead, [format!("Python {v}")]);
        }
        assert!(of("pyc", &patch(16, &[(0, &9999u16.to_le_bytes()), (2, b"\r\n")])).lead.is_empty());
    }

    #[test]
    fn lua_bytecode_names_its_version() {
        let f = of("luac", b"\x1bLua\x51\x00\x01\x04\x08\x04\x08\x00");
        assert_eq!(f.lead, ["Lua 5.1"]);
        assert_eq!(kv(&f, "byte order"), "little-endian");
        assert_eq!(kv(&f, "sizes"), "int 4, size_t 8, instruction 4, number 8 bytes");
        assert_eq!(of("luac", b"\x1bLua\x54\x00\x19\x93\r\n\x1a\n").lead, ["Lua 5.4"]);
        assert_eq!(of("luac", b"\x1bLua\x51").meta.len(), 1, "a cut header says its version alone");
    }

    fn dex_sample() -> Vec<u8> {
        let mut b = patch(112, &[(0, b"dex\n035\0"), (32, &112u32.to_le_bytes()), (40, &0x1234_5678u32.to_le_bytes())]);
        for (at, n) in [(56, 9u32), (64, 4), (88, 5), (96, 1)] {
            b[at..at + 4].copy_from_slice(&n.to_le_bytes());
            b[at + 4..at + 8].copy_from_slice(&112u32.to_le_bytes());
        }
        b
    }

    #[test]
    fn a_dex_counts_its_tables() {
        let f = of("dex", &dex_sample());
        assert_eq!(f.lead, ["version 035", "1 class", "5 methods"]);
        assert_eq!((kv(&f, "strings"), kv(&f, "types")), ("9", "4"));
        assert_eq!(f.sections.len(), 4);
        assert_eq!((f.sections[0].name.as_str(), f.sections[0].size), ("string ids", 36));
    }

    #[test]
    fn the_office_containers_say_what_holds_them() {
        let jet = patch(32, &[(0, &[0, 1, 0, 0]), (4, b"Standard Jet DB"), (0x14, &[1])]);
        assert_eq!(of("mdb", &jet).lead, ["Jet 4 (Access 2000–2003)"]);
        let ace = patch(32, &[(0, &[0, 1, 0, 0]), (4, b"Standard ACE DB"), (0x14, &[3])]);
        assert_eq!(of("mdb", &ace).lead, ["ACE (Access 2010)"]);
        let mut zip = b"PK\x03\x04".to_vec();
        zip.extend_from_slice(&patch(22, &[(0, b"PK\x05\x06"), (10, &7u16.to_le_bytes())]));
        let f = of("vsd", &zip);
        assert_eq!((f.lead[0].as_str(), kv(&f, "members")), ("a ZIP package", "7"));
        let one =
            [0xe4, 0x52, 0x5c, 0x7b, 0x8c, 0xd8, 0xa7, 0x4d, 0xae, 0xb1, 0x53, 0x78, 0xd0, 0x29, 0x96, 0xd3, 0, 0, 0];
        assert_eq!(of("one", &one).lead, ["notebook section"]);
        // A compound file whose tables lie (a sector shift of 65535) is
        // named and no more: nothing shifts by what the file claims.
        let lying = patch(1024, &[(0, b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"), (30, &[0xff, 0xff])]);
        let f = of("msi", &lying);
        assert_eq!(f.lead, ["OLE2 compound file"]);
        assert!(f.sections.is_empty());
    }

    /// A one-sector-FAT compound file with a root and one stream.
    fn ole_sample(stream: &str) -> Vec<u8> {
        let mut b = patch(512 * 3, &[(0, b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"), (30, &[9, 0]), (32, &[6, 0])]);
        b[44..48].copy_from_slice(&1u32.to_le_bytes()); // one FAT sector
        b[48..52].copy_from_slice(&1u32.to_le_bytes()); // the directory: sector 1
        b[56..60].copy_from_slice(&4096u32.to_le_bytes());
        b[60..64].copy_from_slice(&0xffff_fffeu32.to_le_bytes()); // no mini FAT
        b[68..72].copy_from_slice(&0xffff_fffeu32.to_le_bytes()); // no DIFAT
        b[76..80].copy_from_slice(&0u32.to_le_bytes()); // the FAT: sector 0
        b[80..76 + 109 * 4].fill(0xff);
        b[512..1024].fill(0xff);
        b[512..516].copy_from_slice(&0xffff_fffdu32.to_le_bytes());
        b[516..520].copy_from_slice(&0xffff_fffeu32.to_le_bytes());
        for (i, (name, kind, size)) in [("Root Entry", 5u8, 0u64), (stream, 2, 77)].into_iter().enumerate() {
            let at = 1024 + i * 128;
            let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            b[at..at + units.len()].copy_from_slice(&units);
            b[at + 64..at + 66].copy_from_slice(&(units.len() as u16 + 2).to_le_bytes());
            b[at + 66] = kind;
            b[at + 116..at + 120].copy_from_slice(&0xffff_fffeu32.to_le_bytes());
            b[at + 120..at + 128].copy_from_slice(&size.to_le_bytes());
        }
        b
    }

    #[test]
    fn a_compound_file_lists_its_streams() {
        let f = of("pub", &ole_sample("\u{5}SummaryInformation"));
        assert_eq!(f.lead, ["OLE2 compound file", "1 stream"]);
        assert_eq!((f.sections[0].name.as_str(), f.sections[0].size), ("SummaryInformation", 77));
        // An installer's table stream: U+4840, then two characters a unit.
        let packed = char::from_u32(0x3800 + 10 + (11 << 6)).unwrap(); // "AB"
        let f = of("msi", &ole_sample(&format!("\u{4840}{packed}\u{4800}")));
        assert_eq!((f.sections[0].name.as_str(), f.sections[0].note.as_str()), ("AB0", "table"));
    }

    fn dmg_sample() -> Vec<u8> {
        let mut b = patch(1024, &[(512, b"koly"), (516, &4u32.to_be_bytes())]);
        b[512 + 32..512 + 40].copy_from_slice(&512u64.to_be_bytes());
        b[512 + 492..512 + 500].copy_from_slice(&2048u64.to_be_bytes());
        b
    }

    #[test]
    fn the_containers_with_one_header_say_it() {
        let f = of("dmg", &dmg_sample());
        assert_eq!(f.lead, ["1.0 MB disk"]);
        assert_eq!((kv(&f, "trailer version"), kv(&f, "data fork")), ("4", "512 B"));
        assert!(of("dmg", &[0u8; 1024]).meta.is_empty(), "no trailer, no facts");

        let xar = patch(
            28,
            &[(0, b"xar!"), (4, &[0, 28, 0, 1]), (8, &100u64.to_be_bytes()), (16, &4096u64.to_be_bytes()), (27, &[1])],
        );
        let f = of("pkg", &xar);
        assert_eq!(f.lead, ["xar archive version 1"]);
        assert_eq!((kv(&f, "table of contents"), kv(&f, "checksum")), ("4.0 KB (100 B packed)", "SHA-1"));

        let mut sq = patch(96, &[(0, b"hsqs"), (4, &12u32.to_le_bytes()), (12, &131_072u32.to_le_bytes())]);
        sq[20..22].copy_from_slice(&4u16.to_le_bytes());
        sq[28..30].copy_from_slice(&4u16.to_le_bytes());
        let f = of("snap", &sq);
        assert_eq!(f.lead, ["squashfs 4.0", "xz", "12 inodes"]);
        assert_eq!(kv(&f, "block size"), "128.0 KB");

        let mut wim =
            patch(208, &[(0, b"MSWIM\0\0\0"), (12, &0x10d00u32.to_le_bytes()), (16, &0x4_0002u32.to_le_bytes())]);
        wim[40] = 1;
        wim[42] = 1;
        wim[44] = 2;
        let f = of("wim", &wim);
        assert_eq!(f.lead, ["2 images", "LZX"]);
        assert_eq!((kv(&f, "version"), kv(&f, "part")), ("1.13", "1 of 1"));

        let chm = patch(24, &[(0, b"ITSF"), (4, &[3]), (20, &0x409u32.to_le_bytes())]);
        let f = of("chm", &chm);
        assert_eq!((f.lead[0].as_str(), kv(&f, "language")), ("ITSF version 3", "0x0409 (English, United States)"));

        assert_eq!(of("lit", &patch(12, &[(0, b"ITOLITLS"), (8, &[1])])).lead, ["version 1"]);
        assert_eq!(of("3dm", b"3D Geometry File Format       70\n").lead, ["Rhino 7"]);
    }

    #[test]
    fn a_virtual_disk_is_told_apart_by_its_magic() {
        let mut q = patch(72, &[(0, b"QFI\xfb"), (4, &3u32.to_be_bytes()), (20, &16u32.to_be_bytes())]);
        q[24..32].copy_from_slice(&(1u64 << 30).to_be_bytes());
        let f = of("vhd", &q);
        assert_eq!(f.lead, ["QCOW2 (version 3)", "1.0 GB"]);
        assert_eq!((kv(&f, "cluster size"), kv(&f, "encryption")), ("64.0 KB", "none"));

        let mut v = patch(1024, &[(0, b"KDMV"), (4, &[1]), (12, &4096u64.to_le_bytes()), (20, &128u64.to_le_bytes())]);
        v[28..36].copy_from_slice(&1u64.to_le_bytes());
        v[36..44].copy_from_slice(&1u64.to_le_bytes());
        v[512..512 + 31].copy_from_slice(b"createType=\"monolithicSparse\"\n\n");
        let f = of("vhd", &v);
        assert_eq!(f.lead, ["VMDK sparse extent (version 1)", "2.0 MB"]);
        assert_eq!(kv(&f, "kind"), "monolithicSparse");
        let f = of("vhd", b"# Disk DescriptorFile\nversion=1\ncreateType=\"twoGbMaxExtentFlat\"\n");
        assert_eq!((f.lead[0].as_str(), kv(&f, "kind")), ("VMDK descriptor (text)", "twoGbMaxExtentFlat"));

        let mut x = b"vhdxfile".to_vec();
        x.extend("QEMU v9".encode_utf16().flat_map(u16::to_le_bytes));
        x.resize(520, 0);
        let f = of("vhd", &x);
        assert_eq!((f.lead[0].as_str(), kv(&f, "creator")), ("VHDX", "QEMU v9"));

        let mut d = patch(
            400,
            &[
                (0, b"<<< Oracle VM VirtualBox Disk Image >>>\n"),
                (64, &[0x7f, 0x10, 0xda, 0xbe]),
                (70, &[1]),
                (76, &[1]),
            ],
        );
        d[368..376].copy_from_slice(&(8u64 << 20).to_le_bytes());
        let f = of("vhd", &d);
        assert_eq!(f.lead, ["VDI", "8.0 MB"]);
        assert_eq!((kv(&f, "creator"), kv(&f, "kind")), ("Oracle VM VirtualBox Disk Image", "dynamic"));

        // A fixed VHD is raw data, then the footer: the file's last 512 bytes.
        let mut h = patch(1536, &[(1024, b"conectix"), (1024 + 28, b"qemu"), (1024 + 33, &[5, 0, 3])]);
        h[1024 + 48..1024 + 56].copy_from_slice(&(1u64 << 20).to_be_bytes());
        h[1024 + 60..1024 + 64].copy_from_slice(&2u32.to_be_bytes());
        let f = of("vhd", &h);
        assert_eq!(f.lead, ["VHD", "1.0 MB"]);
        assert_eq!((kv(&f, "kind"), kv(&f, "made")), ("fixed", "2000-01-01 00:00:00 UTC"));
        assert!(of("vhd", &[7u8; 2048]).meta.is_empty());
    }

    #[test]
    fn a_rom_is_told_apart_by_its_header() {
        let f = of("rom", b"NES\x1a\x02\x01\x13\x00\0\0\0\0\0\0\0\0rest");
        assert_eq!(f.lead, ["NES", "32.0 KB PRG", "mapper 1"]);
        assert_eq!((kv(&f, "mirroring"), kv(&f, "battery"), kv(&f, "character rom")), ("vertical", "yes", "8.0 KB"));
        // An old dump signed in bytes 7–15: only the mapper's low half counts.
        assert_eq!(kv(&of("rom", b"NES\x1a\x01\x00\x40DiskDude!"), "mapper"), "4");
        // NES 2.0: the mapper's third nibble, and the sizes' high bits.
        let f = of("rom", b"NES\x1a\x00\x01\x10\x08\x01\x01\0\0\0\0\0\0");
        assert_eq!((kv(&f, "mapper"), kv(&f, "program rom")), ("257", "4.0 MB"));

        let gb = patch(0x150, &[(0x104, &[0xce, 0xed, 0x66, 0x66]), (0x134, b"TETRIS"), (0x147, &[0x13, 2, 3])]);
        let f = of("rom", &gb);
        assert_eq!(f.lead, ["Game Boy", "TETRIS", "MBC3"]);
        assert_eq!((kv(&f, "rom size"), kv(&f, "ram size")), ("128.0 KB", "32.0 KB"));

        let gba =
            patch(0xc0, &[(4, &[0x24, 0xff, 0xae, 0x51]), (0xa0, b"GAME TITLE"), (0xac, b"ABCE01"), (0xb2, &[0x96])]);
        let f = of("rom", &gba);
        assert_eq!(f.lead, ["Game Boy Advance", "GAME TITLE"]);
        assert_eq!((kv(&f, "game code"), kv(&f, "maker code")), ("ABCE", "01"));

        // A byte-swapped Nintendo 64 dump: the title reads once unswapped.
        let n64 = patch(0x40, &[(0, &[0x37, 0x80, 0x40, 0x12]), (0x20, b"USEP RAMIR O46"), (0x3a, b"N\0MS\0E")]);
        let f = of("rom", &n64);
        assert_eq!(f.lead, ["Nintendo 64", "SUPER MARIO 64"]);
        assert_eq!(kv(&f, "game code"), "NSME");

        let nds = patch(0x200, &[(0, b"DS GAME"), (12, b"ADSE01"), (0x14, &[7]), (0x15c, &[0x56, 0xcf])]);
        let f = of("rom", &nds);
        assert_eq!(f.lead, ["Nintendo DS", "DS GAME"]);
        assert_eq!(kv(&f, "capacity"), "16.0 MB");

        let snes =
            patch(0x8000, &[(0x7fc0, b"SUPER GAME"), (0x7fd5, &[0x30, 0, 9]), (0x7fdc, &[0x34, 0x12, 0xcb, 0xed])]);
        let f = of("rom", &snes);
        assert_eq!(f.lead, ["SNES", "SUPER GAME"]);
        assert_eq!((kv(&f, "mapping"), kv(&f, "rom size")), ("LoROM, fast", "512.0 KB"));
        // No header that validates: only what the name says.
        let f = facts("rom", Bytes::of(&[0u8; 0x8000]), "sfc");
        assert_eq!((f.lead[0].as_str(), kv(&f, "system")), ("SNES", "SNES, by its extension: no header found"));
        assert!(facts("rom", Bytes::of(&[0u8; 64]), "rom").meta.is_empty());
    }

    fn glb_sample() -> Vec<u8> {
        let json = br#"{"asset":{"version":"2.0","generator":"test"},"meshes":[{}],"nodes":[{},{}]} "#;
        let mut b = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
        b.extend_from_slice(&(json.len() as u32).to_le_bytes());
        b.extend_from_slice(b"JSON");
        b.extend_from_slice(json);
        b.extend_from_slice(b"\x04\0\0\0BIN\0abcd");
        b
    }

    #[test]
    fn the_3d_formats_say_their_version() {
        let f = of("glb", &glb_sample());
        assert_eq!(f.lead, ["glTF 2.0", "1 mesh"]);
        assert_eq!((kv(&f, "generator"), kv(&f, "nodes")), ("test", "2"));
        assert_eq!(f.sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["JSON", "BIN"]);

        let f = of("blend", b"BLENDER-v279REND");
        assert_eq!(f.lead, ["Blender 2.79"]);
        assert_eq!((kv(&f, "pointers"), kv(&f, "byte order")), ("64-bit", "little-endian"));
        assert_eq!(kv(&of("blend", b"BLENDER_V300"), "pointers"), "32-bit");
        assert_eq!(of("blend", b"BLENDER17-01v0500").lead, ["Blender 5.0"]);
        assert_eq!(of("blend", b"\x28\xb5\x2f\xfd\0\0").lead, ["zstd-compressed"]);

        let mut fbx = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
        fbx.extend_from_slice(&7400u32.to_le_bytes());
        assert_eq!(of("fbx", &fbx).lead, ["FBX 7.4"]);
        assert_eq!(
            of("fbx", b"; FBX 7.3.0 project file\nFBXHeaderExtension: {\n FBXVersion: 7300\n").lead,
            ["ASCII", "FBX 7.3"]
        );

        let mut skp = Vec::new();
        for s in ["SketchUp Model", "{8.0.4811}"] {
            skp.extend_from_slice(&[0xff, 0xfe, 0xff, s.len() as u8]);
            skp.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
        }
        assert_eq!(of("skp", &skp).lead, ["SketchUp 8.0.4811"]);
        assert_eq!(of("skp", b"PK\x03\x04rest").lead, ["a ZIP package"]);
    }

    /// A bundled two-page DjVu: the directory, then each page's form.
    fn djvu_sample() -> Vec<u8> {
        let mut b = b"AT&TFORM\0\0\0\0DJVMDIRM\0\0\0\x0b\x81\0\x02".to_vec();
        b.extend_from_slice(&[0, 0, 0, 36, 0, 0, 0, 66, 0]); // offsets, then padding
        for _ in 0..2 {
            b.extend_from_slice(b"FORM\0\0\0\x16DJVUINFO\0\0\0\x0a");
            b.extend_from_slice(&[0x09, 0xf6, 0x0c, 0xe4, 24, 0, 0x2c, 0x01, 22, 1]);
        }
        b
    }

    #[test]
    fn a_djvu_counts_its_pages() {
        let f = of("djvu", &djvu_sample());
        assert_eq!(f.lead, ["2 pages"]);
        assert_eq!((kv(&f, "page size"), kv(&f, "resolution")), ("2550 × 3300 px", "300 dpi"));
        assert_eq!(
            f.sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["DIRM", "FORM (DJVU)", "FORM (DJVU)"]
        );
        // Cut before its second page: the directory's count is all it says.
        assert_eq!(of("djvu", &djvu_sample()[..70]).lead, ["2 component files"]);
        let one = b"AT&TFORM\0\0\0\x16DJVUINFO\0\0\0\x0a\0\x64\0\xc8\x18\0\x96\0\x16\x01";
        let f = of("djvu", one);
        assert_eq!((f.lead[0].as_str(), kv(&f, "page size")), ("single page", "100 × 200 px"));
    }

    fn mobi_sample() -> Vec<u8> {
        let mut b = patch(86 + 16 + 232, &[(0, b"Short_Name"), (60, b"BOOKMOBI"), (77, &[1]), (81, &[86])]);
        b[36..40].copy_from_slice(&1_796_376_600u32.to_be_bytes());
        let r = 86;
        b[r + 1] = 2;
        b[r + 16..r + 20].copy_from_slice(b"MOBI");
        b[r + 20..r + 24].copy_from_slice(&200u32.to_be_bytes());
        b[r + 28..r + 32].copy_from_slice(&65001u32.to_be_bytes());
        b[r + 84..r + 88].copy_from_slice(&240u32.to_be_bytes());
        b[r + 88..r + 92].copy_from_slice(&8u32.to_be_bytes());
        b[r + 131] = 0x40;
        b[r + 216..r + 228].copy_from_slice(b"EXTH\0\0\0\x18\0\0\0\x01");
        b[r + 228..r + 240].copy_from_slice(b"\0\0\0\x64\0\0\0\x0cJane");
        b[r + 240..r + 248].copy_from_slice(b"The Book");
        b
    }

    #[test]
    fn a_mobi_says_its_title_and_author() {
        let f = of("mobi", &mobi_sample());
        assert_eq!(f.lead, ["The Book", "Jane"]);
        assert_eq!((kv(&f, "title"), kv(&f, "kind"), kv(&f, "records")), ("The Book", "BOOKMOBI", "1"));
        assert_eq!((kv(&f, "made"), kv(&f, "compression")), ("2026-12-04 09:30:00 UTC", "PalmDOC"));
        // Cut inside its first record: the database's name is the title.
        assert_eq!(of("mobi", &mobi_sample()[..100]).lead, ["Short_Name"]);
        assert!(of("mobi", &[0u8; 100]).meta.is_empty());
    }

    fn parquet_sample() -> Vec<u8> {
        let by = b"parquet-cpp-arrow version 14.0.1";
        let mut b = b"PAR1data".to_vec();
        b.extend_from_slice(&[0x15, 2, 0x28, by.len() as u8]);
        b.extend_from_slice(by);
        b.extend_from_slice(&[0x19, 0]);
        b.extend_from_slice(&(by.len() as u32 + 6).to_le_bytes());
        b.extend_from_slice(b"PAR1");
        b
    }

    fn avro_sample() -> Vec<u8> {
        let schema = br#"{"type":"record","name":"User","fields":[{"name":"id","type":"long"},{"name":"email","type":"string"}]}"#;
        let mut b = b"Obj\x01\x04\x14avro.codec\x0csnappy\x16avro.schema".to_vec();
        b.extend_from_slice(&[((schema.len() * 2) & 0x7f) as u8 | 0x80, ((schema.len() * 2) >> 7) as u8]);
        b.extend_from_slice(schema);
        b.extend_from_slice(&[0; 17]);
        b
    }

    #[test]
    fn the_table_formats_say_who_wrote_them_and_what_they_hold() {
        let f = of("parquet", &parquet_sample());
        assert_eq!(f.lead, ["parquet-cpp-arrow version 14.0.1"]);
        assert_eq!(kv(&f, "footer length"), "38 B");
        assert_eq!(of("parquet", b"PAR1 no footer yet").lead, ["missing: the file is cut or still being written"]);

        let f = of("avro", &avro_sample());
        assert_eq!(f.lead, ["User", "2 fields", "snappy"]);
        assert_eq!(kv(&f, "fields"), "id, email");

        let mut orc = b"ORC data ".to_vec();
        orc.extend_from_slice(&[0x08, 0xac, 0x02, 0x10, 0x05, 0x22, 0x02, 0x00, 0x0c, 0x82, 0xf4, 0x03, 0x03]);
        orc.extend_from_slice(b"ORC\x10");
        let f = of("orc", &orc);
        assert_eq!(f.lead, ["zstd"]);
        assert_eq!((kv(&f, "footer length"), kv(&f, "postscript")), ("300 B", "16 B"));
        assert!(of("orc", b"ORC\0\0\0\0").meta.is_empty(), "no postscript, no facts");
    }

    fn pcap_sample() -> Vec<u8> {
        let mut b =
            patch(24, &[(0, &[0xd4, 0xc3, 0xb2, 0xa1]), (4, &[2, 0, 4, 0]), (16, &[0xff, 0xff, 0, 0]), (20, &[1])]);
        for secs in [1_796_376_600u32, 1_796_376_660] {
            b.extend_from_slice(&secs.to_le_bytes());
            b.extend_from_slice(&[0, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0, 1, 2, 3, 4]);
        }
        b
    }

    fn pcapng_sample() -> Vec<u8> {
        let mut b = Vec::new();
        let mut block = |kind: u32, body: &[u8]| {
            let len = body.len() as u32 + 12;
            b.extend_from_slice(&kind.to_le_bytes());
            b.extend_from_slice(&len.to_le_bytes());
            b.extend_from_slice(body);
            b.extend_from_slice(&len.to_le_bytes());
        };
        block(0x0a0d_0d0a, b"\x4d\x3c\x2b\x1a\x01\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff\x04\0\x07\0dumpcap\0\0\0\0\0");
        block(1, &[1, 0, 0, 0, 0, 0, 4, 0]);
        block(6, &[0; 20]);
        block(6, &[0; 20]);
        b
    }

    #[test]
    fn a_capture_counts_its_packets() {
        let f = of("pcap", &pcap_sample());
        assert_eq!(f.lead, ["2 packets", "Ethernet"]);
        assert_eq!((kv(&f, "format"), kv(&f, "timestamps")), ("pcap 2.4", "microseconds"));
        assert_eq!(
            (kv(&f, "first packet"), kv(&f, "last packet")),
            ("2026-12-04 09:30:00 UTC", "2026-12-04 09:31:00 UTC")
        );
        // A longer file than the bytes read: the count is a floor, and says so.
        let b = pcap_sample();
        let f = facts("pcap", Bytes { head: &b, tail: &[], size: 1 << 30 }, "pcap");
        assert_eq!(f.lead[0], "2 packets in the first 1.0 MB");
        // A record that claims more than the file holds ends the walk.
        let mut lying = pcap_sample();
        lying[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(kv(&of("pcap", &lying), "packets"), "0");

        let f = of("pcap", &pcapng_sample());
        assert_eq!(f.lead, ["2 packets", "Ethernet"]);
        assert_eq!((kv(&f, "format"), kv(&f, "written by"), kv(&f, "interfaces")), ("pcapng 1.0", "dumpcap", "1"));
        assert_eq!(f.sections[0].note, "Ethernet · snapshot length 262144 bytes");
    }

    /// A DICOM file with a patient's name in it, as real ones have.
    fn dcm_sample(syntax: &str) -> Vec<u8> {
        let mut b = patch(132, &[(128, b"DICM")]);
        let el = |b: &mut Vec<u8>, group: u16, el: u16, vr: &[u8], v: &[u8]| {
            b.extend_from_slice(&group.to_le_bytes());
            b.extend_from_slice(&el.to_le_bytes());
            if group != 2 && syntax == "1.2.840.10008.1.2" {
                b.extend_from_slice(&(v.len() as u32).to_le_bytes());
            } else {
                b.extend_from_slice(vr);
                b.extend_from_slice(&(v.len() as u16).to_le_bytes());
            }
            b.extend_from_slice(v);
        };
        el(&mut b, 2, 0x10, b"UI", syntax.as_bytes());
        el(&mut b, 8, 0x60, b"CS", b"CT");
        el(&mut b, 0x10, 0x10, b"PN", b"DOE^JANE");
        el(&mut b, 0x10, 0x20, b"LO", b"ID1234");
        el(&mut b, 0x28, 0x10, b"US", &512u16.to_le_bytes());
        el(&mut b, 0x28, 0x11, b"US", &256u16.to_le_bytes());
        b
    }

    #[test]
    fn a_dicom_says_its_image_and_never_its_patient() {
        for (uid, name) in
            [("1.2.840.10008.1.2.1", "Explicit VR Little Endian"), ("1.2.840.10008.1.2", "Implicit VR Little Endian")]
        {
            let f = of("dcm", &dcm_sample(uid));
            assert_eq!(f.lead, ["CT", "256 × 512 px"], "{uid}");
            assert_eq!(kv(&f, "transfer syntax"), format!("{name} ({uid})"));
            let said = format!("{f:?}");
            assert!(!said.contains("DOE") && !said.contains("ID1234"), "a patient is never shown: {said}");
        }
        // A deflated data set is not walked: its syntax is all that is said.
        let f = of("dcm", &dcm_sample("1.2.840.10008.1.2.1.99"));
        assert_eq!((f.meta.len(), f.lead.len()), (1, 0));
        assert!(of("dcm", &[0u8; 200]).meta.is_empty());
    }

    /// A sequence of undefined length holds another object's elements: its
    /// modality is not this file's.
    #[test]
    fn a_dicom_sequence_is_not_the_file_s_own_elements() {
        let mut b = patch(132, &[(128, b"DICM")]);
        b.extend_from_slice(b"\x08\0\x40\x11SQ\0\0\xff\xff\xff\xff\xfe\xff\0\xe0\xff\xff\xff\xff");
        b.extend_from_slice(b"\x08\0\x60\0CS\x02\0MR\xfe\xff\x0d\xe0\0\0\0\0\xfe\xff\xdd\xe0\0\0\0\0");
        b.extend_from_slice(b"\x28\0\x10\0US\x02\0\x08\0\x28\0\x11\0US\x02\0\x10\0");
        assert_eq!(of("dcm", &b).lead, ["16 × 8 px"]);
    }

    #[test]
    fn unknown_bytes_get_one_honest_hint() {
        assert_eq!(hint(&[]), Some("empty"));
        assert_eq!(hint(&[0u8; 4096]), Some("mostly zero"));
        assert_eq!(hint(b"plain words in a file nobody named"), Some("has readable strings"));
        // A flat spread of every byte value: what compression leaves.
        let mut x = 1u32;
        let noise: Vec<u8> = (0..8192)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect();
        assert_eq!(hint(&noise), Some("looks compressed or encrypted"));
        assert_eq!(hint(&[0xea; 64]), None);
    }

    /// Every reader, on every prefix of a file it knows and on that file
    /// with each byte in turn turned to 0xff: fewer facts, never a panic.
    #[test]
    fn no_reader_panics_on_a_cut_or_lying_file() {
        let samples: Vec<(&str, Vec<u8>)> = vec![
            ("pyc", pyc_sample()),
            ("luac", b"\x1bLua\x51\x00\x01\x04\x08\x04\x08\x00".to_vec()),
            ("dex", dex_sample()),
            ("pub", ole_sample("Contents")),
            ("dmg", dmg_sample()),
            ("glb", glb_sample()),
            ("djvu", djvu_sample()),
            ("mobi", mobi_sample()),
            ("parquet", parquet_sample()),
            ("avro", avro_sample()),
            ("pcap", pcap_sample()),
            ("pcap", pcapng_sample()),
            ("dcm", dcm_sample("1.2.840.10008.1.2.1")),
            ("dcm", dcm_sample("1.2.840.10008.1.2")),
        ];
        for (id, b) in &samples {
            for cut in 0..=b.len() {
                of(id, &b[..cut]);
            }
            for at in 0..b.len() {
                let mut lying = b.clone();
                lying[at] = 0xff;
                of(id, &lying);
            }
        }
        // Each magic over bytes that say nothing true, at every length.
        let magics: [(&str, &[u8]); 20] = [
            ("pkg", b"xar!"),
            ("snap", b"hsqs"),
            ("wim", b"MSWIM\0\0\0"),
            ("vhd", b"QFI\xfb"),
            ("vhd", b"QFI\xfb\0\0\0\x01"),
            ("vhd", b"KDMV"),
            ("vhd", b"vhdxfile"),
            ("vhd", b"conectix"),
            ("rom", b"NES\x1a"),
            ("rom", b"\x80\x37\x12\x40"),
            ("blend", b"BLENDER"),
            ("fbx", b"Kaydara FBX Binary  \0"),
            ("skp", b"\xff\xfe\xff\x0eS\0k\0e\0t\0c\0h\0U\0p\0 \0M\0o\0d\0e\0l\0"),
            ("3dm", b"3D Geometry File Format "),
            ("chm", b"ITSF"),
            ("lit", b"ITOLITLS"),
            ("orc", b"ORC"),
            ("mdb", b"\0\x01\0\0Standard Jet DB"),
            ("msi", b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"),
            ("xlsb", b"PK\x03\x04"),
        ];
        for (id, magic) in magics {
            for fill in [0u8, 0xff, 0x41] {
                let mut b = magic.to_vec();
                b.resize(1100, fill);
                for cut in 0..=b.len() {
                    of(id, &b[..cut]);
                }
            }
        }
    }
}
