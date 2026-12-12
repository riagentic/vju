//! Filesystem images, read from their own structures: FAT, exFAT, ext2/3/4
//! and cramfs list their files; NTFS, XFS, Btrfs and F2FS say what their
//! superblock does (label, UUID, sizes, features). Nothing is mounted,
//! and only the blocks a listing needs are read: an image may be far
//! larger than memory.

use crate::found::{self, Found, Item, Shape, Src, be, cstr, le};
use crate::schema::{Listing, MEMBER_CAP};
use crate::sig::Hit;
use crate::util;

/// How deep a directory tree is walked.
const DEPTH: usize = 12;

/// The most of one directory read.
const DIR_CAP: usize = 4 << 20;

/// By signature: a filesystem's superblock or boot sector, in the file's
/// first bytes. `None` is "not mine".
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.get(3..11) == Some(b"NTFS    ") && head.get(510..512) == Some(&[0x55, 0xaa]) {
        Some(("ntfs", "NTFS boot sector"))
    } else if head.get(3..11) == Some(b"EXFAT   ") {
        Some(("exfat", "exFAT boot sector"))
    } else if head.get(..4) == Some(b"XFSB") {
        Some(("xfs", "XFS superblock"))
    } else if ext_superblock(head) {
        Some(("ext", "ext2/3/4 superblock"))
    } else if head.get(0x10040..0x10048) == Some(b"_BHRfS_M") {
        Some(("btrfs", "Btrfs superblock"))
    } else if le(head, 1024, 4) == Some(0xf2f5_2010) {
        Some(("f2fs", "F2FS superblock"))
    } else if le(head, 0, 4) == Some(0x28cd_3d45) && head.get(16..32) == Some(b"Compressed ROMFS") {
        Some(("cramfs", "cramfs superblock"))
    } else if Fat::geometry(head).is_some() {
        Some(("fat", "FAT boot sector"))
    } else {
        None
    }
}

/// Whether an ext superblock sits at 1024: its two-byte magic, and the
/// fields beside it in the ranges a real one keeps.
fn ext_superblock(head: &[u8]) -> bool {
    let n = |at: usize| le(head, 1024 + at, 4).unwrap_or(u64::MAX);
    le(head, 1024 + 56, 2) == Some(0xef53)
        && n(24) <= 6
        && n(76) <= 1
        && (1..=1 << 24).contains(&n(40))
        && n(32) > 0
        && n(0) > 0
}

/// Read `id` from `src`; `None` when `id` is not this module's.
pub fn read(id: &str, src: &Src) -> Option<Result<Found, String>> {
    Some(match id {
        "fat" => fat(src),
        "exfat" => exfat(src),
        "ext" => ext(src),
        "ntfs" => ntfs(src),
        "xfs" => xfs(src),
        "btrfs" => btrfs(src),
        "f2fs" => f2fs(src),
        "cramfs" => cramfs(src),
        _ => return None,
    })
}

/// What every filesystem's facts end with: used and free, when known.
fn space(found: &mut Found, total: u64, free: Option<u64>) {
    found.both("size", util::size(total));
    if let Some(free) = free.filter(|f| *f <= total) {
        found.kv(
            "used",
            format!("{} ({:.0}%)", util::size(total - free), (total - free) as f64 / total.max(1) as f64 * 100.0),
        );
        found.kv("free", util::size(free));
    }
}

/// A listing that stopped at the member cap says so: a filesystem's
/// files are found by walking, so the rest are not counted.
fn capped(found: &mut Found, listing: &Listing) {
    if listing.entries.len() >= MEMBER_CAP {
        found.note(format!("the walk stopped at {MEMBER_CAP} files: the image holds more"));
    }
}

// ---- FAT12, FAT16, FAT32 ----

/// A FAT volume's geometry, from its boot sector.
struct Fat {
    /// Bytes per sector and per cluster.
    sector: u64,
    cluster: u64,
    /// Where the first FAT, the fixed root directory and cluster 2 start.
    fat_at: u64,
    root_at: u64,
    data_at: u64,
    root_entries: u64,
    clusters: u64,
    fat_size: u64,
    total: u64,
    /// 12, 16 or 32.
    bits: u32,
    root_cluster: u64,
}

impl Fat {
    /// The geometry, when the boot sector reads as a FAT one: every
    /// field in the range the format allows.
    fn geometry(b: &[u8]) -> Option<Fat> {
        if b.get(510..512) != Some(&[0x55, 0xaa]) || !matches!(b.first(), Some(0xeb | 0xe9)) {
            return None;
        }
        let n = |at: usize, len: usize| le(b, at, len);
        let (sector, per_cluster, reserved, fats) = (n(11, 2)?, n(13, 1)?, n(14, 2)?, n(16, 1)?);
        let media = n(21, 1)?;
        if !matches!(sector, 512 | 1024 | 2048 | 4096) || !per_cluster.is_power_of_two() || reserved == 0 {
            return None;
        }
        if !(1..=2).contains(&fats) || (media != 0xf0 && media < 0xf8) {
            return None;
        }
        let root_entries = n(17, 2)?;
        let total = match n(19, 2)? {
            0 => n(32, 4)?,
            small => small,
        };
        let fat_size = match n(22, 2)? {
            0 => n(36, 4)?,
            small => small,
        };
        let root_sectors = (root_entries * 32).div_ceil(sector);
        let meta = reserved + fats * fat_size + root_sectors;
        if fat_size == 0 || total <= meta {
            return None;
        }
        let clusters = (total - meta) / per_cluster;
        let bits = match clusters {
            0..4085 => 12,
            4085..65525 => 16,
            _ => 32,
        };
        // FAT32 has no fixed root; the older two must have one.
        if (bits == 32) != (root_entries == 0) {
            return None;
        }
        Some(Fat {
            sector,
            cluster: sector * per_cluster,
            fat_at: reserved * sector,
            root_at: (reserved + fats * fat_size) * sector,
            data_at: meta * sector,
            root_entries,
            clusters,
            fat_size: fat_size * sector,
            total: total * sector,
            bits,
            root_cluster: if bits == 32 { n(44, 4)? } else { 0 },
        })
    }

    /// The cluster after `c` in its chain; `None` at the chain's end.
    fn next(&self, src: &Src, c: u64) -> Option<u64> {
        let (at, mask) = match self.bits {
            12 => (c + c / 2, 0xfff),
            16 => (c * 2, 0xffff),
            _ => (c * 4, 0x0fff_ffff),
        };
        let raw = le(&src.at(self.fat_at + at, 4), 0, if self.bits == 32 { 4 } else { 2 })?;
        let v = if self.bits == 12 && c & 1 == 1 { raw >> 4 } else { raw & mask };
        (v >= 2 && v < mask - 7 && v < self.clusters + 2).then_some(v)
    }

    /// A directory's bytes: the fixed root, or a chain of clusters.
    fn dir(&self, src: &Src, cluster: u64) -> Vec<u8> {
        if cluster == 0 {
            return src.at(self.root_at, (self.root_entries * 32) as usize);
        }
        let mut out = Vec::new();
        let mut c = Some(cluster);
        while let Some(at) = c.filter(|c| *c >= 2 && out.len() < DIR_CAP) {
            out.extend(src.at(self.data_at + (at - 2) * self.cluster, self.cluster as usize));
            c = self.next(src, at);
        }
        out
    }
}

/// A short name as DOS shows it: base and extension, each lowercase
/// when its case bit says so.
fn short_name(e: &[u8]) -> String {
    let part = |b: &[u8], lower: bool| {
        let s = found::cp437(b).trim_end().to_string();
        if lower { s.to_lowercase() } else { s }
    };
    let mut base = e[..8].to_vec();
    // 0x05 stands for a first byte of 0xE5, which would mean "deleted".
    if base[0] == 5 {
        base[0] = 0xe5;
    }
    let (base, ext) = (part(&base, e[12] & 8 != 0), part(&e[8..11], e[12] & 16 != 0));
    if ext.is_empty() { base } else { format!("{base}.{ext}") }
}

fn fat_walk(fs: &Fat, src: &Src, cluster: u64, prefix: &str, depth: usize, l: &mut Listing, label: &mut String) {
    let dir = fs.dir(src, cluster);
    // A long name comes before its entry, in pieces, the last piece first.
    let mut long: Vec<u16> = Vec::new();
    for e in dir.as_chunks::<32>().0 {
        if e[0] == 0 || l.entries.len() >= MEMBER_CAP {
            break;
        }
        let attr = e[11];
        if e[0] == 0xe5 {
            long.clear();
            continue;
        }
        if attr & 0x3f == 0x0f {
            let piece: Vec<u16> = [1usize, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30]
                .iter()
                .map(|i| u16::from_le_bytes([e[*i], e[*i + 1]]))
                .collect();
            if e[0] & 0x40 != 0 {
                long.clear();
            }
            long.splice(0..0, piece);
            continue;
        }
        let name = match long.iter().position(|u| *u == 0).unwrap_or(long.len()) {
            0 => short_name(e),
            end => String::from_utf16_lossy(&long[..end]),
        };
        long.clear();
        if attr & 8 != 0 {
            if depth == 0 && label.is_empty() {
                *label = found::cp437(&e[..11]).trim_end().to_string();
            }
            continue;
        }
        if name == "." || name == ".." {
            continue;
        }
        let n = |at: usize, len: usize| le(e, at, len).unwrap_or(0);
        let is_dir = attr & 0x10 != 0;
        let first = n(20, 2) << 16 | n(26, 2);
        let full = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        let letters: String = [(1, 'R'), (2, 'H'), (4, 'S'), (0x20, 'A')]
            .iter()
            .filter(|(bit, _)| attr & bit != 0)
            .map(|(_, c)| *c)
            .collect();
        found::add(
            l,
            Item {
                name: full.clone(),
                size: n(28, 4),
                method: "stored".into(),
                dir: is_dir,
                time: found::dos(n(24, 2) as u16, n(22, 2) as u16),
                mode: letters,
                ..Item::default()
            },
        );
        if is_dir && depth < DEPTH && first >= 2 {
            fat_walk(fs, src, first, &full, depth + 1, l, label);
        }
    }
}

fn fat(src: &Src) -> Result<Found, String> {
    let boot = src.at(0, 512);
    let fs = Fat::geometry(&boot).ok_or("not a FAT filesystem: its boot sector does not read as one")?;
    let mut found = Found { label: format!("FAT{} filesystem image", fs.bits), ..Found::default() };
    let (mut listing, mut label) = (Listing::default(), String::new());
    fat_walk(&fs, src, fs.root_cluster, "", 0, &mut listing, &mut label);
    // The label: the root directory's entry, else the boot sector's field.
    let (label_at, id_at) = if fs.bits == 32 { (71, 67) } else { (43, 39) };
    if label.is_empty() {
        label = found::cp437(found::span(&boot, label_at, 11).unwrap_or_default()).trim_end().to_string();
    }
    if !label.is_empty() && label != "NO NAME" {
        found.both("label", label);
    }
    // Free clusters: FAT32 keeps a count; the small FATs are counted.
    let free = if fs.bits == 32 {
        let info = src.at(le(&boot, 48, 2).unwrap_or(1) * fs.sector, 512);
        le(&info, 488, 4).filter(|n| info.starts_with(b"RRaA") && *n != 0xffff_ffff)
    } else {
        let table = src.at(fs.fat_at, fs.fat_size.min(1 << 20) as usize);
        let entry = |c: u64| match fs.bits {
            12 => le(&table, (c + c / 2) as usize, 2).map(|v| if c & 1 == 1 { v >> 4 } else { v & 0xfff }),
            _ => le(&table, (c * 2) as usize, 2),
        };
        Some((2..fs.clusters + 2).filter(|c| entry(*c) == Some(0)).count() as u64)
    };
    space(&mut found, fs.total, free.map(|n| n * fs.cluster));
    found.kv("cluster size", util::size(fs.cluster));
    found.kv("sector size", util::size(fs.sector));
    if let Some(id) = le(&boot, id_at, 4) {
        found.kv("volume id", format!("{:04X}-{:04X}", id >> 16, id & 0xffff));
    }
    found.kv_some("formatted by", found::cp437(&boot[3..11]));
    capped(&mut found, &listing);
    found.shape = Shape::List(listing, None);
    Ok(found)
}

// ---- exFAT ----

fn exfat(src: &Src) -> Result<Found, String> {
    let cut = || "the exFAT boot sector is cut".to_string();
    let b = src.at(0, 512);
    let n = |at: usize, len: usize| le(&b, at, len).ok_or_else(cut);
    let (sector_shift, cluster_shift) = (n(108, 1)?, n(109, 1)?);
    if !(9..=12).contains(&sector_shift) || cluster_shift > 25 - sector_shift {
        return Err("not an exFAT filesystem: its sector sizes are impossible".into());
    }
    let (sector, cluster) = (1u64 << sector_shift, 1u64 << (sector_shift + cluster_shift));
    let (fat_at, heap_at, clusters, root) = (n(80, 4)? * sector, n(88, 4)? * sector, n(92, 4)?, n(96, 4)?);
    let total = n(72, 8)?.saturating_mul(sector);
    let mut found = Found::default();
    // The root directory: a chain of clusters, followed through the FAT.
    let mut dir = Vec::new();
    let mut c = root;
    while (2..clusters + 2).contains(&c) && dir.len() < DIR_CAP {
        dir.extend(src.at(heap_at + (c - 2) * cluster, cluster as usize));
        c = le(&src.at(fat_at + c * 4, 4), 0, 4).unwrap_or(0);
    }
    // Entry sets: a file entry, its stream entry, then its name's pieces.
    let mut listing = Listing::default();
    let entries = dir.as_chunks::<32>().0;
    let mut i = 0;
    while let Some(e) = entries.get(i).filter(|e| e[0] != 0) {
        i += 1;
        match e[0] {
            0x83 => found.both("label", found::utf16le(&e[2..2 + (usize::from(e[1]) * 2).min(22)])),
            0x85 => {
                let more = usize::from(e[1]);
                let set = &entries[i.min(entries.len())..(i + more).min(entries.len())];
                i += more;
                let Some(stream) = set.first().filter(|s| s[0] == 0xc0) else { continue };
                let units: Vec<u16> = set[1..]
                    .iter()
                    .filter(|s| s[0] == 0xc1)
                    .flat_map(|s| s[2..32].as_chunks::<2>().0.iter().map(|u| u16::from_le_bytes(*u)))
                    .collect();
                let attrs = le(e, 4, 2).unwrap_or(0);
                let stamp = le(e, 12, 4).unwrap_or(0);
                found::add(
                    &mut listing,
                    Item {
                        name: String::from_utf16_lossy(&units[..usize::from(stream[3]).min(units.len())]),
                        size: le(stream, 24, 8).unwrap_or(0),
                        method: "stored".into(),
                        dir: attrs & 0x10 != 0,
                        time: found::dos((stamp >> 16) as u16, stamp as u16),
                        mode: [(1, 'R'), (2, 'H'), (4, 'S'), (0x20, 'A')]
                            .iter()
                            .filter(|(bit, _)| attrs & bit != 0)
                            .map(|(_, c)| *c)
                            .collect(),
                        ..Item::default()
                    },
                );
            }
            _ => {}
        }
        if found::full(&listing) {
            break;
        }
    }
    let used = n(112, 1)?;
    found.both("size", util::size(total));
    if used <= 100 {
        found.kv("used", format!("{used}%"));
    }
    found.kv("cluster size", util::size(cluster));
    found.kv("sector size", util::size(sector));
    let id = n(100, 4)?;
    found.kv("volume id", format!("{:04X}-{:04X}", id >> 16, id & 0xffff));
    found.note("the root folder's files are listed; folders are not opened");
    capped(&mut found, &listing);
    found.shape = Shape::List(listing, None);
    Ok(found)
}

// ---- ext2, ext3, ext4 ----

/// An ext filesystem's geometry.
struct Ext<'a> {
    src: &'a Src<'a>,
    block: u64,
    inodes_per_group: u64,
    inode_size: u64,
    /// Where the group descriptors start, and how long each is.
    groups_at: u64,
    desc: u64,
    blocks: u64,
}

/// One inode: what a listing row needs, and where its bytes are.
struct Inode {
    mode: u32,
    size: u64,
    mtime: i64,
    owner: String,
    flags: u64,
    /// The 60 bytes that map its blocks (or hold a short link's target).
    map: Vec<u8>,
}

impl Ext<'_> {
    fn inode(&self, n: u64) -> Option<Inode> {
        let (group, index) = ((n.checked_sub(1)?) / self.inodes_per_group, (n - 1) % self.inodes_per_group);
        let d = self.src.exact(self.groups_at + group * self.desc, self.desc as usize)?;
        let table = le(&d, 8, 4)? | if self.desc >= 64 { le(&d, 40, 4)? << 32 } else { 0 };
        let i = self.src.exact(
            table.checked_mul(self.block)?.checked_add(index * self.inode_size)?,
            self.inode_size.min(256) as usize,
        )?;
        Some(Inode {
            mode: le(&i, 0, 2)? as u32,
            size: le(&i, 4, 4)? | le(&i, 108, 4)? << 32,
            mtime: le(&i, 16, 4)? as i64,
            owner: format!(
                "{}/{}",
                le(&i, 2, 2)? | le(&i, 120, 2).unwrap_or(0) << 16,
                le(&i, 24, 2)? | le(&i, 122, 2).unwrap_or(0) << 16
            ),
            flags: le(&i, 32, 4)?,
            map: i[40..100].to_vec(),
        })
    }

    /// The blocks an extent tree node maps, in order, onto `out`.
    fn extents(&self, node: &[u8], depth: usize, out: &mut Vec<u64>) -> Option<()> {
        if le(node, 0, 2)? != 0xf30a || depth > 6 {
            return None;
        }
        let (entries, levels) = (le(node, 2, 2)? as usize, le(node, 6, 2)?);
        for e in node.get(12..)?.as_chunks::<12>().0.iter().take(entries) {
            if levels == 0 {
                let (len, start) = (le(e, 4, 2)?, le(e, 8, 4)? | le(e, 6, 2)? << 32);
                // A length past 32768 marks blocks reserved, not written.
                for i in 0..if len > 32768 { 0 } else { len } {
                    if out.len() * self.block as usize >= DIR_CAP {
                        return Some(());
                    }
                    out.push(start + i);
                }
            } else {
                let child = le(e, 4, 4)? | le(e, 8, 2)? << 32;
                self.extents(&self.src.exact(child.checked_mul(self.block)?, self.block as usize)?, depth + 1, out)?;
            }
        }
        Some(())
    }

    /// A file's bytes, up to the directory cap: by its extents, or by
    /// its direct blocks and first indirect one.
    fn data(&self, inode: &Inode) -> Option<Vec<u8>> {
        let mut blocks = Vec::new();
        if inode.flags & 0x8_0000 != 0 {
            self.extents(&inode.map, 0, &mut blocks)?;
        } else {
            let word =
                |b: &[u8]| b.as_chunks::<4>().0.iter().map(|c| u64::from(u32::from_le_bytes(*c))).collect::<Vec<_>>();
            let map = word(&inode.map);
            blocks.extend(map[..12].iter().copied().take_while(|b| *b != 0));
            if map[12] != 0 && blocks.len() == 12 {
                blocks.extend(
                    word(&self.src.at(map[12] * self.block, self.block as usize)).into_iter().take_while(|b| *b != 0),
                );
            }
        }
        let mut out = Vec::new();
        for b in blocks {
            if out.len() >= DIR_CAP || b >= self.blocks {
                break;
            }
            out.extend(self.src.at(b.saturating_mul(self.block), self.block as usize));
        }
        out.truncate(usize::try_from(inode.size).unwrap_or(usize::MAX));
        Some(out)
    }

    fn walk(&self, inode: &Inode, prefix: &str, depth: usize, l: &mut Listing) -> Option<()> {
        // A directory kept inside its inode has another layout: not walked.
        if inode.flags & 0x1000_0000 != 0 {
            return None;
        }
        let dir = self.data(inode)?;
        let mut at = 0usize;
        while let (Some(n), Some(len), Some(name_len)) = (le(&dir, at, 4), le(&dir, at + 4, 2), le(&dir, at + 6, 1)) {
            if len < 8 || l.entries.len() >= MEMBER_CAP {
                break;
            }
            let name =
                String::from_utf8_lossy(found::span(&dir, at + 8, name_len as usize).unwrap_or_default()).into_owned();
            at += len as usize;
            if n == 0 || name == "." || name == ".." {
                continue;
            }
            let full = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            let Some(i) = self.inode(n) else { continue };
            let kind = i.mode & 0o170000;
            let link = match kind == 0o120000 {
                // A short target lives in the inode itself.
                true if i.size < 60 && i.flags & 0x8_0000 == 0 => cstr(&i.map[..i.size as usize]),
                true => self
                    .data(&i)
                    .map(|t| String::from_utf8_lossy(&t[..t.len().min(4096)]).into_owned())
                    .unwrap_or_default(),
                false => String::new(),
            };
            found::add(
                l,
                Item {
                    name: full.clone(),
                    size: if kind == 0o100000 { i.size } else { 0 },
                    method: match kind {
                        0o020000 => "character device".into(),
                        0o060000 => "block device".into(),
                        0o010000 => "fifo".into(),
                        0o140000 => "socket".into(),
                        _ => "stored".into(),
                    },
                    dir: kind == 0o040000,
                    link,
                    time: found::unix(i.mtime),
                    mode: found::mode(i.mode),
                    owner: i.owner.clone(),
                    ..Item::default()
                },
            );
            if kind == 0o040000 && depth < DEPTH {
                self.walk(&i, &full, depth + 1, l);
            }
        }
        Some(())
    }
}

fn ext(src: &Src) -> Result<Found, String> {
    let sb = src.exact(1024, 1024).ok_or("the ext superblock is cut")?;
    let n = |at: usize, len: usize| le(&sb, at, len).unwrap_or(0);
    if n(56, 2) != 0xef53 || n(24, 4) > 6 {
        return Err("not an ext filesystem: its superblock is missing".into());
    }
    let block = 1024u64 << n(24, 4);
    let (compat, incompat, ro) = (n(92, 4), n(96, 4), n(100, 4));
    let wide = incompat & 0x80 != 0;
    let blocks = n(4, 4) | if wide { n(336, 4) << 32 } else { 0 };
    let free = n(12, 4) | if wide { n(344, 4) << 32 } else { 0 };
    // The generation is told by the features in use.
    let kind = if incompat & (0x40 | 0x80 | 0x200) != 0 || ro & (0x8 | 0x10 | 0x20 | 0x40) != 0 {
        "ext4"
    } else if compat & 4 != 0 {
        "ext3"
    } else {
        "ext2"
    };
    let mut found = Found { label: format!("{kind} filesystem image"), ..Found::default() };
    found.kv_some("label", cstr(&sb[120..136]));
    if let Some((_, label)) = found.meta.first() {
        found.lead.push(label.clone());
    }
    space(&mut found, blocks.saturating_mul(block), Some(free.saturating_mul(block)));
    found.kv("UUID", found::uuid(&sb[104..120]));
    found.kv("block size", util::size(block));
    found.kv("inodes", format!("{} ({} free)", n(0, 4), n(16, 4)));
    found.kv_some("last mounted on", cstr(&sb[136..200]));
    for (name, at) in [("created", 264), ("last written", 48), ("last mounted", 44)] {
        found.kv_some(name, found::unix(n(at, 4) as i64));
    }
    let features: Vec<&str> = [
        (compat & 4, "journal"),
        (compat & 0x20, "dir_index"),
        (incompat & 0x40, "extents"),
        (incompat & 0x80, "64bit"),
        (incompat & 0x200, "flex_bg"),
        (incompat & 0x10000, "encrypt"),
        (incompat & 0x8000, "inline_data"),
        (incompat & 0x20000, "casefold"),
        (ro & 0x8, "huge_file"),
        (ro & 0x400, "metadata_csum"),
        (incompat & 0x4, "needs recovery (not cleanly unmounted)"),
    ]
    .iter()
    .filter(|(bit, _)| *bit != 0)
    .map(|(_, name)| *name)
    .collect();
    found.kv("features", features.join(", "));
    let fs = Ext {
        src,
        block,
        inodes_per_group: n(40, 4).max(1),
        inode_size: if n(76, 4) == 0 { 128 } else { n(88, 2).clamp(128, 4096) },
        groups_at: (n(20, 4) + 1) * block,
        desc: if wide { n(254, 2).clamp(32, 1024) } else { 32 },
        blocks,
    };
    let mut listing = Listing::default();
    // The root directory is inode 2. A layout this reader does not
    // follow (descriptors moved by meta_bg) is facts alone.
    let listed = incompat & 0x10 == 0 && fs.inode(2).and_then(|root| fs.walk(&root, "", 0, &mut listing)).is_some();
    if listed {
        capped(&mut found, &listing);
        found.shape = Shape::List(listing, None);
    } else {
        found.note("its root directory could not be walked here: the superblock's facts are shown");
        found.ask_tool = true;
    }
    Ok(found)
}

// ---- NTFS ----

fn ntfs(src: &Src) -> Result<Found, String> {
    let b = src.exact(0, 512).ok_or("the NTFS boot sector is cut")?;
    let n = |at: usize, len: usize| le(&b, at, len).unwrap_or(0);
    let (sector, per_cluster) = (n(11, 2), n(13, 1));
    if !sector.is_power_of_two() || !(512..=4096).contains(&sector) || per_cluster == 0 {
        return Err("not an NTFS filesystem: its sector sizes are impossible".into());
    }
    // A cluster count past 0x80 is a negative power of two, like the
    // record size.
    let size_of = |raw: u64, unit: u64| if raw < 0x80 { raw * unit } else { 1u64 << (256 - raw).min(31) };
    let cluster = size_of(per_cluster, sector);
    let record = size_of(n(64, 1), cluster).clamp(256, 65536);
    let total = n(40, 8).saturating_mul(sector);
    let mut found = Found::default();
    // The label is in record 3 of the master file table (`$Volume`): a
    // record's sectors each end in a check word the real bytes replace.
    let volume = (|| {
        let mut r = src.exact(n(48, 8).checked_mul(cluster)?.checked_add(3 * record)?, record as usize)?;
        if !r.starts_with(b"FILE") {
            return None;
        }
        let (fix_at, fix_n) = (le(&r, 4, 2)? as usize, le(&r, 6, 2)? as usize);
        for i in 1..fix_n {
            let (real, end) = (found::span(&r, fix_at + i * 2, 2)?.to_vec(), i * sector as usize);
            r.get_mut(end.checked_sub(2)?..end)?.copy_from_slice(&real);
        }
        let (mut at, mut label, mut version) = (le(&r, 20, 2)? as usize, String::new(), String::new());
        while let (Some(kind), Some(len)) = (le(&r, at, 4), le(&r, at + 4, 4)) {
            if kind == 0xffff_ffff || len < 24 {
                break;
            }
            let value =
                found::span(&r, at + le(&r, at + 20, 2)? as usize, le(&r, at + 16, 4)? as usize).unwrap_or_default();
            match kind {
                0x60 => label = found::utf16le(value),
                0x70 => version = format!("{}.{}", value.get(8)?, value.get(9)?),
                _ => {}
            }
            at += len as usize;
        }
        Some((label, version))
    })();
    if let Some((label, version)) = volume {
        if !label.is_empty() {
            found.both("label", label);
        }
        found.kv_some("NTFS version", version);
    }
    found.both("size", util::size(total));
    found.kv("cluster size", util::size(cluster));
    found.kv("sector size", util::size(sector));
    found.kv("file record size", util::size(record));
    found.kv("serial number", format!("{:016X}", n(72, 8)));
    found.kv("master file table", format!("at cluster {}", n(48, 8)));
    found.ask_tool = true;
    Ok(found)
}

// ---- XFS, Btrfs, F2FS: the superblock's facts ----

fn xfs(src: &Src) -> Result<Found, String> {
    let b = src.exact(0, 512).ok_or("the XFS superblock is cut")?;
    let n = |at: usize, len: usize| be(&b, at, len).unwrap_or(0);
    let block = n(4, 4);
    if !b.starts_with(b"XFSB") || !block.is_power_of_two() {
        return Err("not an XFS filesystem".into());
    }
    let mut found = Found::default();
    let label = cstr(&b[108..120]);
    if !label.is_empty() {
        found.both("label", label);
    }
    space(&mut found, n(8, 8).saturating_mul(block), Some(n(144, 8).saturating_mul(block)));
    found.kv("UUID", found::uuid(&b[32..48]));
    found.kv("block size", util::size(block));
    found.kv("sector size", util::size(n(102, 2)));
    found.kv("inodes", format!("{} ({} free), {} each", n(128, 8), n(136, 8), util::size(n(104, 2))));
    found.kv("allocation groups", format!("{} of {}", n(88, 4), util::size(n(84, 4).saturating_mul(block))));
    found.kv("format version", (n(100, 2) & 15).to_string());
    found.note("the superblock's facts are shown; its files are not listed here");
    Ok(found)
}

fn btrfs(src: &Src) -> Result<Found, String> {
    let b = src.exact(0x10000, 4096).ok_or("the Btrfs superblock is cut")?;
    let n = |at: usize, len: usize| le(&b, at, len).unwrap_or(0);
    if &b[64..72] != b"_BHRfS_M" {
        return Err("not a Btrfs filesystem".into());
    }
    let mut found = Found::default();
    let label = cstr(&b[299..555]);
    if !label.is_empty() {
        found.both("label", label);
    }
    let (total, used) = (n(112, 8), n(120, 8));
    space(&mut found, total, total.checked_sub(used));
    found.kv("UUID", found::uuid(&b[32..48]));
    found.kv("devices", n(136, 8).to_string());
    found.kv("sector size", util::size(n(144, 4)));
    found.kv("node size", util::size(n(148, 4)));
    found.kv("generation", n(72, 8).to_string());
    let checksum = ["CRC-32C", "xxHash", "SHA-256", "BLAKE2b"].get(n(196, 2) as usize).copied().unwrap_or("unknown");
    found.kv("checksum", checksum);
    found.note("the superblock's facts are shown; its files are not listed here");
    Ok(found)
}

fn f2fs(src: &Src) -> Result<Found, String> {
    let b = src.exact(1024, 1024).ok_or("the F2FS superblock is cut")?;
    let n = |at: usize, len: usize| le(&b, at, len).unwrap_or(0);
    if n(0, 4) != 0xf2f5_2010 || n(16, 4) > 16 {
        return Err("not an F2FS filesystem".into());
    }
    let block = 1u64 << n(16, 4);
    let mut found = Found::default();
    let label = found::utf16le(&b[124..124 + 1024.min(b.len() - 124)]);
    if !label.is_empty() {
        found.both("label", label);
    }
    found.both("size", util::size(n(36, 8).saturating_mul(block)));
    found.kv("UUID", found::uuid(&b[108..124]));
    found.kv("block size", util::size(block));
    found.kv("sector size", util::size(1 << n(8, 4).min(16)));
    found.kv("segment size", util::size(block << n(20, 4).min(16)));
    found.kv("format version", format!("{}.{}", n(4, 2), n(6, 2)));
    found.note("the superblock's facts are shown; its files are not listed here");
    Ok(found)
}

// ---- cramfs ----

fn cramfs(src: &Src) -> Result<Found, String> {
    let b = src.exact(0, 76).ok_or("the cramfs superblock is cut")?;
    let n = |at: usize| le(&b, at, 4).unwrap_or(0);
    if n(0) != 0x28cd_3d45 {
        return Err("not a little-endian cramfs image".into());
    }
    let mut found = Found::default();
    let name = cstr(&b[48..64]);
    if !name.is_empty() {
        found.both("label", name);
    }
    found.both("size", util::size(n(4)));
    let flags = n(8);
    if flags & 1 != 0 {
        found.kv("files", n(44).to_string());
        found.kv("blocks", n(40).to_string());
        found.kv("edition", n(36).to_string());
    }
    found.kv("format", if flags & 1 != 0 { "version 2 (with checksum)" } else { "version 1" });
    // An inode: mode and uid; size and gid; name length and offset — in
    // twelve bytes of bit fields. A folder's offset is its entries'.
    fn walk(src: &Src, at: u64, size: u64, prefix: &str, depth: usize, l: &mut Listing) {
        let dir = src.at(at, (size as usize).min(DIR_CAP));
        let mut p = 0usize;
        while let (Some(a), Some(b), Some(c)) = (le(&dir, p, 4), le(&dir, p + 4, 4), le(&dir, p + 8, 4)) {
            if l.entries.len() >= MEMBER_CAP {
                break;
            }
            let name_len = (c & 63) as usize * 4;
            let name = cstr(found::span(&dir, p + 12, name_len).unwrap_or_default());
            p += 12 + name_len;
            if name_len == 0 {
                break;
            }
            let (mode, size, offset) = ((a & 0xffff) as u32, b & 0xff_ffff, (c >> 6) * 4);
            let full = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            let kind = mode & 0o170000;
            found::add(
                l,
                Item {
                    name: full.clone(),
                    size: if kind == 0o100000 { size } else { 0 },
                    method: if kind == 0o100000 { "zlib".into() } else { "stored".into() },
                    dir: kind == 0o040000,
                    link: if kind == 0o120000 { "(packed target)".into() } else { String::new() },
                    mode: found::mode(mode),
                    owner: format!("{}/{}", a >> 16, b >> 24),
                    ..Item::default()
                },
            );
            if kind == 0o040000 && depth < DEPTH && offset != 0 {
                walk(src, offset, size, &full, depth + 1, l);
            }
        }
    }
    let mut listing = Listing::default();
    walk(src, (n(72) >> 6) * 4, n(68) & 0xff_ffff, "", 0, &mut listing);
    capped(&mut found, &listing);
    found.shape = Shape::List(listing, None);
    Ok(found)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::found::Back;

    pub(crate) fn open(id: &str, bytes: Vec<u8>) -> Found {
        let back = Back::Mem(bytes);
        read(id, &Src::of(&back, "x.img")).unwrap().unwrap()
    }

    pub(crate) fn meta<'a>(f: &'a Found, k: &str) -> &'a str {
        f.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    /// A FAT12 floppy as `mkfs.fat` lays one out: one FAT, a root of 16
    /// entries, a label, a long-named file and a folder with a file.
    pub(crate) fn fat12() -> Vec<u8> {
        let mut b = vec![0u8; 64 * 512];
        b[..3].copy_from_slice(b"\xeb\x3c\x90");
        b[3..11].copy_from_slice(b"mkfs.fat");
        b[11..13].copy_from_slice(&512u16.to_le_bytes());
        b[13] = 1;
        b[14] = 1;
        b[16] = 1;
        b[17] = 16;
        b[19] = 64;
        b[21] = 0xf0;
        b[22] = 1;
        b[39..43].copy_from_slice(&0x1234_abcdu32.to_le_bytes());
        b[43..54].copy_from_slice(b"NO NAME    ");
        b[510..512].copy_from_slice(&[0x55, 0xaa]);
        // The FAT: clusters 2 and 3 each end a chain.
        b[512..518].copy_from_slice(&[0xf0, 0xff, 0xff, 0xff, 0xff, 0xff]);
        let entry = |name: &[u8; 11], attr: u8, cluster: u16, size: u32| {
            let mut e = [0u8; 32];
            e[..11].copy_from_slice(name);
            e[11] = attr;
            e[22..26].copy_from_slice(&[0x20, 0x4c, 0x8f, 0x5a]);
            e[26..28].copy_from_slice(&cluster.to_le_bytes());
            e[28..32].copy_from_slice(&size.to_le_bytes());
            e
        };
        // One long-name piece: "Long name.txt" before its short entry.
        let mut long = [0xffu8; 32];
        long[0] = 0x41;
        long[11..14].copy_from_slice(&[0x0f, 0, 0]);
        long[26..28].copy_from_slice(&[0, 0]);
        let units: Vec<u16> = "Long name.txt".encode_utf16().collect();
        for (slot, unit) in [1usize, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].iter().zip(units.iter()) {
            long[*slot..slot + 2].copy_from_slice(&unit.to_le_bytes());
        }
        let root = 2 * 512;
        b[root..root + 32].copy_from_slice(&entry(b"MYDISK     ", 8, 0, 0));
        b[root + 32..root + 64].copy_from_slice(&long);
        b[root + 64..root + 96].copy_from_slice(&entry(b"LONGNA~1TXT", 0x20, 2, 5));
        b[root + 96..root + 128].copy_from_slice(&entry(b"DOCS       ", 0x10, 3, 0));
        let data = 3 * 512;
        b[data..data + 5].copy_from_slice(b"hello");
        b[data + 512..data + 544].copy_from_slice(&entry(b".          ", 0x10, 3, 0));
        b[data + 544..data + 576].copy_from_slice(&entry(b"README  MD ", 0x01, 0, 0));
        b
    }

    #[test]
    fn a_fat_image_lists_its_files_with_their_long_names() {
        let img = fat12();
        assert_eq!(magic(&img).unwrap().0, "fat");
        let f = open("fat", img);
        let e = &f.listing().unwrap().entries;
        assert_eq!(f.label, "FAT12 filesystem image");
        assert_eq!(
            (e[0].name.as_str(), e[0].size, e[0].note.as_str()),
            ("Long name.txt", 5, "2025-04-15 09:33:00 · A")
        );
        assert_eq!((e[1].name.as_str(), e[1].method.as_str()), ("DOCS", "folder"));
        assert_eq!((e[2].name.as_str(), e[2].note.as_str()), ("DOCS/README.MD", "2025-04-15 09:33:00 · R"));
        assert_eq!((meta(&f, "label"), meta(&f, "volume id"), meta(&f, "size")), ("MYDISK", "1234-ABCD", "32.0 KB"));
        assert_eq!(meta(&f, "free"), "29.5 KB");
    }

    /// An ext2 image of one block group: the root holds a file, a short
    /// symbolic link and a folder with a file.
    pub(crate) fn ext2() -> Vec<u8> {
        const B: usize = 1024;
        let mut b = vec![0u8; 64 * B];
        let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        let sb = B;
        put(&mut b, sb, 16);
        put(&mut b, sb + 4, 64);
        put(&mut b, sb + 12, 40);
        put(&mut b, sb + 16, 5);
        put(&mut b, sb + 20, 1);
        put(&mut b, sb + 32, 8192);
        put(&mut b, sb + 40, 16);
        put(&mut b, sb + 48, 86_400);
        b[sb + 56..sb + 58].copy_from_slice(&[0x53, 0xef]);
        put(&mut b, sb + 76, 1);
        b[sb + 88..sb + 90].copy_from_slice(&128u16.to_le_bytes());
        b[sb + 104..sb + 120].copy_from_slice(&[7; 16]);
        b[sb + 120..sb + 124].copy_from_slice(b"root");
        // The group descriptor: the inode table is at block 5.
        put(&mut b, 2 * B + 8, 5);
        let inode = |b: &mut Vec<u8>, n: usize, mode: u16, size: u32, block: u32| {
            let at = 5 * B + (n - 1) * 128;
            b[at..at + 2].copy_from_slice(&mode.to_le_bytes());
            b[at + 2..at + 4].copy_from_slice(&1000u16.to_le_bytes());
            b[at + 4..at + 8].copy_from_slice(&size.to_le_bytes());
            b[at + 16..at + 20].copy_from_slice(&86_400u32.to_le_bytes());
            b[at + 40..at + 44].copy_from_slice(&block.to_le_bytes());
        };
        let entries = |b: &mut Vec<u8>, block: usize, list: &[(u32, &str, u8)]| {
            let mut at = block * B;
            for (i, (n, name, kind)) in list.iter().enumerate() {
                let len = if i + 1 == list.len() { (block + 1) * B - at } else { (8 + name.len()).next_multiple_of(4) };
                b[at..at + 4].copy_from_slice(&n.to_le_bytes());
                b[at + 4..at + 6].copy_from_slice(&(len as u16).to_le_bytes());
                b[at + 6] = name.len() as u8;
                b[at + 7] = *kind;
                b[at + 8..at + 8 + name.len()].copy_from_slice(name.as_bytes());
                at += len;
            }
        };
        inode(&mut b, 2, 0o040755, B as u32, 10);
        entries(&mut b, 10, &[(2, ".", 2), (2, "..", 2), (12, "hello.txt", 1), (13, "link", 7), (14, "docs", 2)]);
        inode(&mut b, 12, 0o100644, 5, 11);
        b[11 * B..11 * B + 5].copy_from_slice(b"hello");
        inode(&mut b, 13, 0o120777, 9, 0);
        let link = 5 * B + 12 * 128 + 40;
        b[link..link + 9].copy_from_slice(b"hello.txt");
        inode(&mut b, 14, 0o040700, B as u32, 12);
        entries(&mut b, 12, &[(14, ".", 2), (2, "..", 2), (15, "notes.md", 1)]);
        inode(&mut b, 15, 0o100600, 300, 13);
        b
    }

    #[test]
    fn an_ext_image_lists_its_tree_from_the_root_inode() {
        let img = ext2();
        assert_eq!(magic(&img).unwrap().0, "ext");
        let f = open("ext", img);
        let l = f.listing().unwrap();
        let e = &l.entries;
        assert_eq!(f.label, "ext2 filesystem image");
        assert_eq!((e[0].name.as_str(), e[0].size), ("hello.txt", 5));
        assert_eq!(e[0].note, "1970-01-02 00:00:00 UTC · -rw-r--r-- · 1000/0");
        assert_eq!(e[1].method, "link → hello.txt");
        assert_eq!((e[2].name.as_str(), e[2].method.as_str()), ("docs", "folder"));
        assert_eq!((e[3].name.as_str(), e[3].size, l.members), ("docs/notes.md", 300, 4));
        assert_eq!((meta(&f, "label"), meta(&f, "size"), meta(&f, "block size")), ("root", "64.0 KB", "1.0 KB"));
        assert_eq!(meta(&f, "UUID"), "07070707-0707-0707-0707-070707070707");
    }

    #[test]
    fn the_superblocks_say_their_label_and_size() {
        let mut x = vec![0u8; 512];
        x[..4].copy_from_slice(b"XFSB");
        x[4..8].copy_from_slice(&4096u32.to_be_bytes());
        x[8..16].copy_from_slice(&1024u64.to_be_bytes());
        x[108..112].copy_from_slice(b"data");
        x[144..152].copy_from_slice(&512u64.to_be_bytes());
        assert_eq!(magic(&x).unwrap().0, "xfs");
        let f = open("xfs", x);
        assert_eq!((meta(&f, "label"), meta(&f, "size"), meta(&f, "free")), ("data", "4.0 MB", "2.0 MB"));
        let mut b = vec![0u8; 0x11000];
        b[0x10040..0x10048].copy_from_slice(b"_BHRfS_M");
        b[0x10000 + 112..0x10000 + 120].copy_from_slice(&(1u64 << 30).to_le_bytes());
        b[0x10000 + 299..0x10000 + 303].copy_from_slice(b"pool");
        assert_eq!(magic(&b).unwrap().0, "btrfs");
        let f = open("btrfs", b);
        assert_eq!((meta(&f, "label"), meta(&f, "size")), ("pool", "1.0 GB"));
        let mut n = vec![0u8; 512];
        n[3..11].copy_from_slice(b"NTFS    ");
        n[11..13].copy_from_slice(&512u16.to_le_bytes());
        n[13] = 8;
        n[40..48].copy_from_slice(&4096u64.to_le_bytes());
        n[64] = 0xf6;
        n[510..512].copy_from_slice(&[0x55, 0xaa]);
        assert_eq!(magic(&n).unwrap().0, "ntfs");
        let f = open("ntfs", n);
        assert_eq!(
            (meta(&f, "size"), meta(&f, "cluster size"), meta(&f, "file record size")),
            ("2.0 MB", "4.0 KB", "1.0 KB")
        );
    }

    /// Cut anywhere, a lie anywhere: fewer facts or a reason, no panic.
    #[test]
    fn a_hostile_image_is_never_a_panic() {
        for (id, img) in [("fat", fat12()), ("ext", ext2())] {
            for cut in (0..img.len()).step_by(97) {
                let back = Back::Mem(img[..cut].to_vec());
                _ = read(id, &Src::of(&back, "x.img")).unwrap();
            }
            for i in (0..8192.min(img.len())).step_by(1) {
                let mut lying = img.clone();
                lying[i] = 0xff;
                let back = Back::Mem(lying);
                _ = read(id, &Src::of(&back, "x.img")).unwrap();
            }
        }
        for id in ["exfat", "ntfs", "xfs", "btrfs", "f2fs", "cramfs"] {
            for fill in [0u8, 0xff, 0x41] {
                let back = Back::Mem(vec![fill; 0x12000]);
                _ = read(id, &Src::of(&back, "x.img")).unwrap();
            }
        }
        assert!(magic(&[0u8; 2048]).is_none() && magic(&[0xffu8; 0x11000]).is_none());
    }
}
