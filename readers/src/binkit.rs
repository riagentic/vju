//! What the binary readers share: a file read in bounded pieces, the
//! answer one reader gives, and the small things every header needs.
//! Nothing here trusts an offset or a length a file claims.

pub use crate::binfmt::{be, find, le, named, num, pick, text};
use crate::schema::{Body, Node, Section, utc};
use std::borrow::Cow;

/// The most one read of a file hands back.
pub const READ_CAP: usize = 16 << 20;

/// The most rows one list of a view holds (symbols, imports, records);
/// its true count is said beside it.
pub const LIST: usize = 200;

/// A file as a reader sees it: its head in memory, the rest read on
/// demand in pieces of at most [`READ_CAP`] — a 4 GB image costs what its
/// tables cost, never its size.
pub struct Src<'a> {
    head: &'a [u8],
    file: Option<std::fs::File>,
    size: u64,
}

impl<'a> Src<'a> {
    /// Bytes held whole.
    pub fn mem(b: &'a [u8]) -> Self {
        Self { head: b, file: None, size: b.len() as u64 }
    }

    /// The file at `path`, whose first bytes are `head`.
    pub fn file(path: &std::path::Path, head: &'a [u8]) -> Self {
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0).max(head.len() as u64);
        let file = if size > head.len() as u64 { std::fs::File::open(path).ok() } else { None };
        Self { head, file, size }
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    /// The first bytes (the whole file, when it is under 1 MB).
    pub fn head(&self) -> &'a [u8] {
        self.head
    }

    /// Whether the head is the whole file.
    pub fn whole(&self) -> bool {
        self.head.len() as u64 == self.size
    }

    /// Exactly the `n` bytes at `off`, or nothing: past the end, or more
    /// than [`READ_CAP`] at once.
    pub fn at(&self, off: u64, n: usize) -> Option<Cow<'a, [u8]>> {
        let end = off.checked_add(n as u64)?;
        if end <= self.head.len() as u64 {
            return self.head.get(off as usize..end as usize).map(Cow::Borrowed);
        }
        if end > self.size || n > READ_CAP {
            return None;
        }
        use std::io::{Read, Seek, SeekFrom};
        let mut f = self.file.as_ref()?;
        f.seek(SeekFrom::Start(off)).ok()?;
        let mut buf = vec![0u8; n];
        f.read_exact(&mut buf).ok()?;
        Some(Cow::Owned(buf))
    }

    /// The bytes at `off`, as many as the file has, up to `n`.
    pub fn upto(&self, off: u64, n: usize) -> Cow<'a, [u8]> {
        let n = (self.size.saturating_sub(off)).min(n.min(READ_CAP) as u64) as usize;
        self.at(off, n).unwrap_or(Cow::Borrowed(&[]))
    }

    /// The last `n` bytes (fewer, for a shorter file).
    pub fn tail(&self, n: usize) -> Cow<'a, [u8]> {
        let n = (n as u64).min(self.size);
        self.upto(self.size - n, n as usize)
    }
}

/// What one reader says of a file: the summary's words, the metadata in
/// reading order, the one body, and what it noticed.
#[derive(Debug, Default)]
pub struct Out {
    /// What the file turned out to be, when that is not its format's label.
    pub label: Option<String>,
    pub lead: Vec<String>,
    pub meta: Vec<(String, String)>,
    pub body: Option<Body>,
    pub notes: Vec<String>,
}

impl Out {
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

    pub fn note(&mut self, v: impl Into<String>) {
        self.notes.push(v.into());
    }

    /// The value kept under `k`, if any.
    pub fn get(&self, k: &str) -> Option<&str> {
        self.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str())
    }

    /// The body as a tree (nothing, for an empty one: the fallback stands).
    pub fn tree(&mut self, nodes: Vec<Node>) {
        if !nodes.is_empty() {
            self.body = Some(Body::Tree { nodes });
        }
    }

    /// The body as a table of `total` rows, `rows` of them kept.
    pub fn table(&mut self, columns: &[&str], rows: Vec<Vec<String>>, total: usize) {
        if !rows.is_empty() {
            let columns = columns.iter().map(|c| c.to_string()).collect();
            self.body = Some(Body::Table { columns, rows, total, mono: true });
        }
    }

    pub fn sections(&mut self, sections: Vec<Section>) {
        if !sections.is_empty() {
            self.body = Some(Body::Sections { sections });
        }
    }
}

/// One group of a tree: its title with its true count, then its rows —
/// at most [`LIST`], and a last row that says how many more there are.
pub fn group(nodes: &mut Vec<Node>, title: &str, total: usize, rows: impl IntoIterator<Item = (String, String)>) {
    if total == 0 {
        return;
    }
    nodes.push(Node::new(0, title, total.to_string()));
    let mut shown = 0;
    for (label, value) in rows.into_iter().take(LIST) {
        nodes.push(Node::new(1, label, value));
        shown += 1;
    }
    if total > shown {
        nodes.push(Node::new(1, "…", format!("and {} more", total - shown)));
    }
}

/// The C string at `at` in a string table (empty when `at` is outside it).
pub fn strz(table: &[u8], at: usize) -> String {
    table.get(at..).map(text).unwrap_or_default()
}

/// UTF-16LE text up to its first NUL, without control characters.
pub fn utf16le(b: &[u8]) -> String {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units).chars().filter(|c| !c.is_control()).collect()
}

/// Bytes as lowercase hex digits.
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|c| format!("{c:02x}")).collect()
}

/// A 16-byte GUID as Windows writes it: the first three fields
/// little-endian, `{6b29fc40-ca47-1067-b31d-00dd010662da}` without braces.
pub fn guid(b: &[u8]) -> Option<String> {
    let g = b.get(..16)?;
    Some(format!(
        "{:08x}-{:04x}-{:04x}-{}-{}",
        le(g, 0, 4)?,
        le(g, 4, 2)?,
        le(g, 6, 2)?,
        hex(&g[8..10]),
        hex(&g[10..16])
    ))
}

/// A Windows FILETIME (100 ns since 1601) as a UTC date; nothing for zero
/// or a time no file has.
pub fn filetime(t: u64) -> Option<String> {
    let secs = i64::try_from(t / 10_000_000).ok()? - 11_644_473_600;
    (t != 0 && (0..=32_503_680_000).contains(&secs)).then(|| utc(secs))
}

/// Seconds since 1970 as a UTC date, when they are a time a file has
/// (after 1980, before 2100): a zero or garbage field says nothing.
pub fn unix_time(secs: u64) -> Option<String> {
    (315_532_800..4_102_444_800).contains(&secs).then(|| utc(secs as i64))
}

/// The bits of `v` named in `table`, joined; the rest as hex.
pub fn flags(v: u64, table: &[(u64, &str)]) -> String {
    let mut out: Vec<String> =
        table.iter().filter(|(m, _)| v & m == *m && *m != 0).map(|(_, n)| n.to_string()).collect();
    let rest = table.iter().fold(v, |rest, (m, _)| rest & !m);
    if rest != 0 {
        out.push(format!("0x{rest:x}"));
    }
    out.join(", ")
}

/// Shannon entropy of the bytes, in bits per byte (0 for none).
pub fn entropy(b: &[u8]) -> f64 {
    if b.is_empty() {
        return 0.0;
    }
    let mut seen = [0u32; 256];
    b.iter().for_each(|c| seen[usize::from(*c)] += 1);
    let len = b.len() as f64;
    seen.iter().filter(|n| **n > 0).map(|n| f64::from(*n) / len).map(|p| -p * p.log2()).sum()
}

/// One titled block of a hexdump body (`Body::Hex` is lines of fixed
/// width): the title, then at most `rows` rows of `bytes` at their own
/// addresses, and a line that says what was left out.
pub fn hex_block(lines: &mut Vec<String>, title: &str, bytes: &[u8], base: u64, rows: usize) {
    if !lines.is_empty() {
        lines.push(String::new());
    }
    lines.push(format!("── {title} ──"));
    lines.extend(crate::util::hexdump(bytes, base, rows));
    if bytes.len() > rows * 16 {
        lines.push(format!("… {} more bytes", bytes.len() - rows * 16));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file longer than its head is read where it is asked, and no read
    /// goes past its end.
    #[test]
    fn a_source_reads_past_its_head_and_never_past_its_end() {
        let bytes: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
        let p = crate::scratch::file("a.bin", &bytes);
        let src = Src::file(&p, &bytes[..100]);
        assert_eq!((src.size(), src.whole()), (5000, false));
        assert_eq!(&*src.at(90, 20).unwrap(), &bytes[90..110]);
        assert_eq!(&*src.at(4990, 10).unwrap(), &bytes[4990..]);
        assert!(src.at(4990, 11).is_none() && src.at(u64::MAX, 2).is_none());
        assert_eq!(src.upto(4990, 100).len(), 10);
        assert_eq!(&*src.tail(4), &bytes[4996..]);
        let mem = Src::mem(&bytes);
        assert!(mem.whole() && mem.at(4999, 2).is_none());
        assert_eq!(mem.upto(6000, 4).len(), 0);
    }

    #[test]
    fn the_small_things_read_as_a_person_reads_them() {
        let g = [0x40, 0xfc, 0x29, 0x6b, 0x47, 0xca, 0x67, 0x10, 0xb3, 0x1d, 0x00, 0xdd, 0x01, 0x06, 0x62, 0xda];
        assert_eq!(guid(&g).unwrap(), "6b29fc40-ca47-1067-b31d-00dd010662da");
        assert_eq!(filetime(116_444_736_000_000_000).unwrap(), "1970-01-01 00:00:00 UTC");
        assert!(filetime(0).is_none() && filetime(u64::MAX).is_none());
        assert!(unix_time(0).is_none() && unix_time(1_796_376_600).is_some());
        assert_eq!(flags(0b1011, &[(1, "read"), (2, "write")]), "read, write, 0x8");
        assert_eq!(utf16le(b"h\0i\0\0\0x\0"), "hi");
        assert_eq!(strz(b"\0.text\0.data\0", 7), ".data");
        assert_eq!(strz(b"abc", 9), "");
        assert!(entropy(&[0; 64]) == 0.0 && entropy(&(0..=255).collect::<Vec<u8>>()) > 7.99);
        let mut nodes = Vec::new();
        group(&mut nodes, "symbols", 300, (0..300).map(|i| (format!("s{i}"), String::new())));
        assert_eq!(nodes.len(), LIST + 2);
        assert_eq!((nodes[0].value.as_str(), nodes[LIST + 1].value.as_str()), ("300", "and 100 more"));
        let mut lines = Vec::new();
        hex_block(&mut lines, "0x100, 40 bytes", &[b'h'; 40], 0x100, 2);
        assert_eq!(lines.len(), 4);
        assert!(lines[1].starts_with("00000100  68 68") && lines[3] == "… 8 more bytes", "{lines:?}");
    }
}
