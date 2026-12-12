//! macOS disk images (UDIF, `.dmg`): the `koly` trailer at the file's
//! end, the property list it points to, and in it one block table per
//! partition. The partitions are listed with their sizes and how they
//! are packed; the volume a person mounts is looked into — its header
//! is unpacked from its own chunk, bounded — for its name, its file and
//! folder counts and its dates.

use crate::binkit::{Out, Src, be, le, unix_time};
use crate::util;

/// The most of the property list that is read.
const PLIST: usize = 4 << 20;

/// The most one chunk is unpacked to.
const CHUNK: usize = 4 << 20;

/// Seconds from 1904 (HFS time) to 1970.
const HFS_EPOCH: u64 = 2_082_844_800;

/// One run of a partition: its kind, its sectors, and its bytes in the file.
struct Chunk {
    kind: u64,
    sector: u64,
    sectors: u64,
    at: u64,
    len: u64,
}

/// One partition: its name and its block table.
struct Part {
    name: String,
    sectors: u64,
    chunks: Vec<Chunk>,
}

impl Part {
    /// How its data is packed, by the chunks that carry any.
    fn packing(&self) -> String {
        let mut kinds: Vec<&str> = Vec::new();
        for c in &self.chunks {
            let kind = match c.kind {
                1 => "stored",
                0x8000_0004 => "ADC",
                0x8000_0005 => "zlib",
                0x8000_0006 => "bzip2",
                0x8000_0007 => "LZFSE",
                0x8000_0008 => "LZMA",
                _ => continue,
            };
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        if kinds.is_empty() { "empty".into() } else { kinds.join(", ") }
    }

    fn packed(&self) -> u64 {
        self.chunks.iter().filter(|c| c.kind == 1 || c.kind >> 31 != 0).fold(0, |n, c| n.saturating_add(c.len))
    }

    /// `len` bytes at `off` of the partition, when one stored, zeroed or
    /// zlib chunk holds them all.
    fn read(&self, src: &Src, off: u64, len: usize) -> Option<Vec<u8>> {
        let sector = off / 512;
        let c = self.chunks.iter().find(|c| (c.sector..c.sector.saturating_add(c.sectors)).contains(&sector))?;
        let skip = usize::try_from(off - c.sector * 512).ok()?;
        let end = skip.checked_add(len).filter(|end| *end <= CHUNK)?;
        let whole = match c.kind {
            0 | 2 => vec![0; end],
            1 => src.at(c.at, end)?.into_owned(),
            0x8000_0005 => {
                use std::io::Read as _;
                let packed = src.at(c.at, usize::try_from(c.len).ok().filter(|n| *n <= CHUNK)?)?;
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(&packed[..]).take(end as u64).read_to_end(&mut out).ok()?;
                out
            }
            _ => return None,
        };
        whole.get(skip..end).map(<[u8]>::to_vec)
    }
}

/// A `mish` block table: the partition's sectors and its chunks.
fn mish(name: String, b: &[u8]) -> Option<Part> {
    b.strip_prefix(b"mish")?;
    let (sectors, data_at) = (be(b, 16, 8)?, be(b, 24, 8)?);
    let count = be(b, 200, 4)?.min(1 << 16) as usize;
    let chunks = (0..count)
        .map_while(|i| {
            let c = b.get(204 + i * 40..244 + i * 40)?;
            Some(Chunk {
                kind: be(c, 0, 4)?,
                sector: be(c, 8, 8)?,
                sectors: be(c, 16, 8)?,
                at: be(c, 24, 8)?.saturating_add(data_at),
                len: be(c, 32, 8)?,
            })
        })
        .collect();
    Some(Part { name, sectors, chunks })
}

/// The partitions a property list names: each `blkx` entry's name and
/// its block table (base64 in a `<data>` element).
fn parts(plist: &str) -> Vec<Part> {
    let blkx = plist.find("<key>blkx</key>").map_or("", |at| &plist[at..]);
    let blkx = blkx.find("</array>").map_or(blkx, |end| &blkx[..end]);
    let value = |dict: &str, key: &str, tag: &str| -> Option<String> {
        let rest = &dict[dict.find(&format!("<key>{key}</key>"))?..];
        let rest = &rest[rest.find(&format!("<{tag}>"))? + tag.len() + 2..];
        Some(rest[..rest.find(&format!("</{tag}>"))?].to_string())
    };
    blkx.split("<dict>")
        .skip(1)
        .take(256)
        .filter_map(|dict| {
            let name = value(dict, "CFName", "string").or_else(|| value(dict, "Name", "string")).unwrap_or_default();
            let data: String = value(dict, "Data", "data")?.split_whitespace().collect();
            mish(name, &util::unbase64(&data)?)
        })
        .collect()
}

/// An HFS+ volume's facts, from its header at byte 1024 of the
/// partition; its name from the first record of its catalogue.
fn hfs(part: &Part, src: &Src, o: &mut Out) -> Option<()> {
    let h = part.read(src, 1024, 512)?;
    let kind = match h.get(..2)? {
        b"H+" => "HFS+",
        b"HX" => "HFSX (case-sensitive)",
        _ => return None,
    };
    let n = |at: usize| be(&h, at, 4).unwrap_or(0);
    let journaled = n(4) & 0x2000 != 0;
    o.kv("file system", format!("{kind}{}", if journaled { ", journaled" } else { "" }));
    let block = n(40);
    // The catalogue's first extent, its header node, then its first leaf.
    let name = (|| {
        let start = n(288).checked_mul(block)?;
        let head = part.read(src, start, 512)?;
        let (first_leaf, node) = (be(&head, 14 + 10, 4)?, be(&head, 14 + 18, 2)?);
        let leaf = part.read(src, start.checked_add(first_leaf.checked_mul(node)?)?, 512)?;
        // The first record: a key of parent 1 and the volume's name.
        let units = be(&leaf, 14 + 6, 2).filter(|_| be(&leaf, 14 + 2, 4) == Some(1))? as usize;
        let name: Vec<u16> =
            leaf.get(22..22 + units.min(255) * 2)?.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
        Some(String::from_utf16_lossy(&name)).filter(|n| !n.is_empty())
    })();
    if let Some(name) = name {
        o.both("volume", name);
    }
    o.both(
        "files",
        format!(
            "{}, {}",
            util::counted(n(32) as usize, "file", "files"),
            util::counted(n(36) as usize, "folder", "folders")
        ),
    );
    o.kv("volume size", util::size(n(44).saturating_mul(block)));
    o.kv("free", util::size(n(48).saturating_mul(block)));
    o.kv("block size", util::size(block));
    // The made date is local time, the changed date UTC.
    for (key, at) in [("made (local time)", 16), ("changed", 20)] {
        if let Some(t) = n(at).checked_sub(HFS_EPOCH).and_then(unix_time) {
            o.kv(key, if at == 16 { t.trim_end_matches(" UTC").to_string() } else { t });
        }
    }
    Some(())
}

/// An APFS container's facts, from its superblock at the partition's start.
fn apfs(part: &Part, src: &Src, o: &mut Out) -> Option<()> {
    let h = part.read(src, 0, 512)?;
    (h.get(32..36)? == b"NXSB").then_some(())?;
    let (block, blocks) = (le(&h, 36, 4)?, le(&h, 40, 8)?);
    o.both("file system", "APFS");
    o.kv("container size", util::size(blocks.saturating_mul(block)));
    o.kv("block size", util::size(block));
    Some(())
}

/// The view of a disk image: nothing when it has no `koly` trailer.
pub fn read(src: &Src) -> Option<Out> {
    let mut o = Out::default();
    if matches!(src.head().get(..8), Some(b"encrcdsa" | b"cdsaencr")) {
        o.both("protection", "encrypted");
        o.note("an encrypted image: its partitions cannot be read without its password");
        return Some(o);
    }
    let tail = src.tail(512);
    let k = tail.strip_prefix(b"koly")?;
    let sectors = be(k, 488, 8)?;
    o.lead(format!("{} disk", util::size(sectors.saturating_mul(512))));
    o.kv("disk size", util::size(sectors.saturating_mul(512)));
    let (xml_at, xml_len) = (be(k, 212, 8)?, be(k, 220, 8)?);
    let plist = src.upto(xml_at, (xml_len as usize).min(PLIST));
    let parts = parts(&String::from_utf8_lossy(&plist));
    if parts.is_empty() {
        o.note("its property list names no partitions: only the trailer's facts are shown");
        return Some(o);
    }
    let packed = parts.iter().fold(0u64, |n, p| n.saturating_add(p.packed()));
    let mut kinds: Vec<String> = Vec::new();
    for p in parts.iter().map(Part::packing).filter(|p| p != "empty") {
        for kind in p.split(", ").filter(|k| *k != "stored") {
            if !kinds.iter().any(|k| k == kind) {
                kinds.push(kind.to_string());
            }
        }
    }
    o.both(
        "packing",
        if kinds.is_empty() { "not compressed".into() } else { format!("{} compressed", kinds.join(", ")) },
    );
    o.kv("packed", format!("{} of data in the file", util::size(packed)));
    // The volume: the first partition that holds a file system.
    let found = parts.iter().any(|p| hfs(p, src, &mut o).or_else(|| apfs(p, src, &mut o)).is_some());
    if !found && parts.iter().any(|p| p.name.contains("Apple_HFS") || p.name.contains("Apple_APFS")) {
        o.note("its volume is packed in a way not unpacked here: the partitions are listed, the volume's own facts are not");
    }
    o.kv("partitions", parts.len().to_string());
    let rows: Vec<Vec<String>> = parts
        .iter()
        .map(|p| {
            let first = p.chunks.iter().map(|c| c.at).min().unwrap_or(0);
            vec![
                p.name.clone(),
                util::size(p.sectors.saturating_mul(512)),
                util::size(p.packed()),
                p.packing(),
                format!("0x{first:x}"),
            ]
        })
        .collect();
    let total = rows.len();
    o.table(&["partition", "size", "in the file", "packed as", "at"], rows, total);
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// An image of one HFS+ partition in a single zlib chunk: the volume
    /// header at 1024, a catalogue at block 1 whose first leaf names it.
    fn sample() -> Vec<u8> {
        let mut vol = vec![0u8; 512 * 16];
        let put = |b: &mut [u8], at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_be_bytes());
        vol[1024..1026].copy_from_slice(b"H+");
        put(&mut vol, 1024 + 4, 0x2000);
        vol[1024 + 8..1024 + 12].copy_from_slice(b"HFSJ");
        put(&mut vol, 1024 + 16, (HFS_EPOCH + 1_796_376_600) as u32);
        put(&mut vol, 1024 + 20, (HFS_EPOCH + 1_796_376_600) as u32);
        for (at, v) in [(32, 12), (36, 3), (40, 2048), (44, 4), (48, 1), (288, 1)] {
            put(&mut vol, 1024 + at, v);
        }
        // The catalogue at byte 2048: a header node, then leaf node 1.
        put(&mut vol, 2048 + 14 + 10, 1);
        vol[2048 + 14 + 18..2048 + 14 + 20].copy_from_slice(&1024u16.to_be_bytes());
        let leaf = 2048 + 1024;
        put(&mut vol, leaf + 14 + 2, 1);
        let name: Vec<u8> = "Example".encode_utf16().flat_map(u16::to_be_bytes).collect();
        vol[leaf + 20..leaf + 22].copy_from_slice(&7u16.to_be_bytes());
        vol[leaf + 22..leaf + 22 + name.len()].copy_from_slice(&name);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&vol).unwrap();
        let data = z.finish().unwrap();

        let mut mish = vec![0u8; 204 + 80];
        mish[..4].copy_from_slice(b"mish");
        mish[16..24].copy_from_slice(&16u64.to_be_bytes());
        put(&mut mish, 200, 2);
        put(&mut mish, 204, 0x8000_0005);
        mish[204 + 16..204 + 24].copy_from_slice(&16u64.to_be_bytes());
        mish[204 + 32..204 + 40].copy_from_slice(&(data.len() as u64).to_be_bytes());
        put(&mut mish, 244, 0xffff_ffff);
        let plist = format!(
            "<plist><dict><key>resource-fork</key><dict><key>blkx</key><array><dict><key>CFName</key><string>disk image (Apple_HFS : 0)</string><key>Data</key><data>\n{}\n</data></dict></array></dict></dict></plist>",
            base64(&mish)
        );
        let mut b = data.clone();
        b.extend(plist.bytes());
        let mut koly = vec![0u8; 512];
        koly[..4].copy_from_slice(b"koly");
        koly[216..224].copy_from_slice(&(data.len() as u64).to_be_bytes());
        koly[224..232].copy_from_slice(&(plist.len() as u64).to_be_bytes());
        koly[492..500].copy_from_slice(&16u64.to_be_bytes());
        b.extend(koly);
        b
    }

    fn base64(b: &[u8]) -> String {
        const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for c in b.chunks(3) {
            let v = c.iter().fold(0u32, |v, x| v << 8 | u32::from(*x)) << (8 * (3 - c.len()));
            for i in 0..4 {
                out.push(if i <= c.len() { char::from(SET[(v >> (18 - 6 * i) & 63) as usize]) } else { '=' });
            }
        }
        out
    }

    #[test]
    fn a_disk_image_names_its_volume_and_lists_its_partitions() {
        let b = sample();
        assert_eq!(crate::detect::detect_name(&b, "Example.dmg").format.id, "dmg");
        let o = read(&Src::mem(&b)).unwrap();
        assert_eq!(o.lead, ["8.0 KB disk", "zlib compressed", "Example", "12 files, 3 folders"]);
        assert_eq!(o.get("file system"), Some("HFS+, journaled"));
        assert_eq!(
            (o.get("changed"), o.get("made (local time)")),
            (Some("2026-12-04 09:30:00 UTC"), Some("2026-12-04 09:30:00"))
        );
        let Some(crate::schema::Body::Table { rows, .. }) = &o.body else { panic!("no table") };
        assert_eq!((rows[0][1].as_str(), rows[0][3].as_str()), ("8.0 KB", "zlib"));
        assert!(read(&Src::mem(&[0u8; 2048])).is_none(), "no trailer, no view");
        for cut in (0..b.len()).step_by(5) {
            read(&Src::mem(&b[..cut]));
        }
        for at in (0..b.len()).step_by(3) {
            let mut bad = b.clone();
            bad[at] ^= 0xff;
            read(&Src::mem(&bad));
        }
    }
}
