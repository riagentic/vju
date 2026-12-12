//! SquashFS images — a Snap, a live system's root, an appliance's
//! firmware: the superblock's facts and the whole tree, read from the
//! packed inode and directory tables; a Snap also says its name and
//! version, from its own `meta/snap.yaml`.

use crate::codec;
use crate::found::{self, Found, Item, Shape, Src, le};
use crate::schema::{Listing, MEMBER_CAP, Peek};
use crate::util;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// How deep the tree is walked.
const DEPTH: usize = 64;

/// The most metadata blocks unpacked (8 KB each): enough for the
/// listing cap many times over, and an end to a hostile table.
const BLOCKS: usize = 1 << 15;

/// A file read whole (a manifest) is no larger than this.
const SMALL: u64 = 1 << 20;

/// A file's block list is summed up to this many blocks; past it the
/// packed size is left unsaid.
const RUN: u64 = 4096;

/// Read `id` from `src`; `None` when `id` is not this module's.
pub fn read(id: &str, src: &Src) -> Option<Result<Found, String>> {
    (id == "snap").then(|| squashfs(src))
}

/// A position in a metadata table: the block's start in the file, and
/// the offset in the block once unpacked.
type Pos = (u64, usize);

/// A metadata block, unpacked, and where the next one starts.
type Block = (Rc<Vec<u8>>, u64);

struct Sq<'a> {
    src: &'a Src<'a>,
    compressor: u64,
    block: u64,
    inodes: u64,
    dirs: u64,
    fragments: u64,
    cache: RefCell<HashMap<u64, Block>>,
    budget: Cell<usize>,
}

/// One inode, as far as a listing needs it.
#[derive(Default)]
struct Inode {
    kind: u64,
    mode: u32,
    uid: usize,
    gid: usize,
    mtime: i64,
    size: u64,
    /// The bytes its blocks take in the image; `None` when not summed.
    packed: Option<u64>,
    link: String,
    /// A folder's entries: where they start, and their length.
    entries: Option<(Pos, u64)>,
    /// A file's data: first block, block sizes, fragment and offset in it.
    data: Option<(u64, Vec<u64>, u64, u64)>,
}

impl Sq<'_> {
    /// `raw` unpacked by the image's compressor, to at most `cap` bytes.
    fn unpack(&self, raw: &[u8], cap: usize) -> Option<Vec<u8>> {
        let out = match self.compressor {
            1 => crate::streams::decode("zlib", raw).ok()?.0,
            3 => codec::unlzo1x(raw, cap).ok()?,
            4 => crate::archive::unxz(raw).ok()?,
            5 => {
                let mut out = Vec::new();
                codec::lz4_block(raw, &mut out).ok()?;
                out
            }
            6 => crate::archive::unzstd(raw).ok()?,
            _ => return None,
        };
        (out.len() <= cap).then_some(out)
    }

    /// The metadata block at `at`, unpacked, and where the next starts.
    fn meta_block(&self, at: u64) -> Option<Block> {
        if let Some(hit) = self.cache.borrow().get(&at) {
            return Some(hit.clone());
        }
        self.budget.set(self.budget.get().checked_sub(1)?);
        // Two bytes: the length, and a bit for "stored as it is".
        let head = le(&self.src.at(at, 2), 0, 2)? as usize;
        let len = head & 0x7fff;
        let raw = self.src.exact(at.checked_add(2)?, len).filter(|_| (1..=8192).contains(&len))?;
        let data = if head & 0x8000 != 0 { raw } else { self.unpack(&raw, 8192)? };
        let block = (Rc::new(data), at + 2 + len as u64);
        self.cache.borrow_mut().insert(at, block.clone());
        Some(block)
    }

    /// `len` bytes of a metadata table from `pos`, and the position after.
    fn meta(&self, (mut at, mut off): Pos, len: usize) -> Option<(Vec<u8>, Pos)> {
        let mut out = Vec::with_capacity(len);
        loop {
            let (data, next) = self.meta_block(at)?;
            let rest = data.get(off..)?;
            let n = rest.len().min(len - out.len());
            out.extend_from_slice(&rest[..n]);
            off += n;
            if out.len() == len {
                return Some((out, (at, off)));
            }
            (at, off) = (next, 0);
        }
    }

    /// The inode at `(block, offset)` of the inode table.
    fn inode(&self, (block, offset): (u64, usize)) -> Option<Inode> {
        let (h, pos) = self.meta((self.inodes.checked_add(block)?, offset), 16)?;
        let n = |b: &[u8], at: usize, len: usize| le(b, at, len).unwrap_or(0);
        let mut i = Inode {
            kind: n(&h, 0, 2),
            mode: n(&h, 2, 2) as u32,
            uid: n(&h, 4, 2) as usize,
            gid: n(&h, 6, 2) as usize,
            mtime: n(&h, 8, 4) as i64,
            ..Inode::default()
        };
        match i.kind {
            // A folder: where its entries are in the directory table.
            1 => {
                let (b, _) = self.meta(pos, 16)?;
                i.size = n(&b, 8, 2);
                i.entries = Some(((self.dirs.checked_add(n(&b, 0, 4))?, n(&b, 10, 2) as usize), i.size));
            }
            8 => {
                let (b, _) = self.meta(pos, 24)?;
                i.size = n(&b, 4, 4);
                i.entries = Some(((self.dirs.checked_add(n(&b, 8, 4))?, n(&b, 18, 2) as usize), i.size));
            }
            // A file: its blocks' packed sizes follow; its tail may
            // live in a fragment shared with other files.
            2 | 9 => {
                let (b, pos) = self.meta(pos, if i.kind == 2 { 16 } else { 40 })?;
                let (start, fragment, in_fragment) = match i.kind {
                    2 => (n(&b, 0, 4), n(&b, 4, 4), n(&b, 8, 4)),
                    _ => (n(&b, 0, 8), n(&b, 28, 4), n(&b, 32, 4)),
                };
                i.size = if i.kind == 2 { n(&b, 12, 4) } else { n(&b, 8, 8) };
                let blocks = if fragment == 0xffff_ffff { i.size.div_ceil(self.block) } else { i.size / self.block };
                if blocks <= RUN {
                    let (list, _) = self.meta(pos, blocks as usize * 4)?;
                    let sizes: Vec<u64> =
                        list.as_chunks::<4>().0.iter().map(|s| u64::from(u32::from_le_bytes(*s))).collect();
                    i.packed = Some(sizes.iter().map(|s| s & 0xff_ffff).sum());
                    i.data = Some((start, sizes, fragment, in_fragment));
                }
            }
            3 | 10 => {
                let (b, pos) = self.meta(pos, 8)?;
                let (target, _) = self.meta(pos, (n(&b, 4, 4) as usize).min(4096))?;
                i.link = String::from_utf8_lossy(&target).into_owned();
            }
            _ => {}
        }
        Some(i)
    }

    /// One data block of `stored` bytes at `at` (bit 24: not packed).
    fn data_block(&self, at: u64, stored: u64) -> Option<Vec<u8>> {
        let raw = self.src.exact(at, (stored & 0xff_ffff) as usize)?;
        if stored & 1 << 24 != 0 { Some(raw) } else { self.unpack(&raw, self.block as usize) }
    }

    /// A small file's bytes: its blocks, then its tail from a fragment.
    fn file(&self, i: &Inode) -> Option<Vec<u8>> {
        let (start, sizes, fragment, in_fragment) = i.data.as_ref().filter(|_| i.size <= SMALL)?;
        let (mut out, mut at) = (Vec::new(), *start);
        for stored in sizes {
            match stored & 0xff_ffff {
                // A hole: a block of zeros that takes no room.
                0 => out.resize(out.len() + self.block as usize, 0),
                len => {
                    out.extend(self.data_block(at, *stored)?);
                    at += len;
                }
            }
        }
        if *fragment != 0xffff_ffff {
            // The fragment table: pointers to blocks of 16-byte entries.
            let table = le(&self.src.at(self.fragments.checked_add(fragment / 512 * 8)?, 8), 0, 8)?;
            let (entry, _) = self.meta((table, 0), (fragment % 512) as usize * 16 + 16)?;
            let entry = &entry[entry.len() - 16..];
            let block = self.data_block(le(entry, 0, 8)?, le(entry, 8, 4)?)?;
            out.extend_from_slice(block.get(*in_fragment as usize..)?.get(..(i.size % self.block) as usize)?);
        }
        out.truncate(i.size as usize);
        Some(out)
    }
}

struct Walk<'a> {
    sq: &'a Sq<'a>,
    ids: Vec<u64>,
    listing: Listing,
    seen: HashSet<Pos>,
    method: &'static str,
    /// The tree could not be read to its end.
    cut: bool,
    /// `meta/snap.yaml`, when the walk passed it.
    snap: Option<Inode>,
}

impl Walk<'_> {
    fn dir(&mut self, (mut pos, size): (Pos, u64), prefix: &str, depth: usize) {
        if depth > DEPTH || !self.seen.insert(pos) {
            return;
        }
        // A folder's length counts three bytes that are not there.
        let mut left = size.saturating_sub(3);
        while left >= 12 && self.listing.entries.len() < MEMBER_CAP {
            // A run of entries whose inodes share one block.
            let Some((h, after)) = self.sq.meta(pos, 12) else { return self.cut = true };
            let (count, block) = (le(&h, 0, 4).unwrap_or(0) + 1, le(&h, 4, 4).unwrap_or(0));
            (pos, left) = (after, left - 12);
            for _ in 0..count.min(256) {
                let Some((e, after)) = self.sq.meta(pos, 8) else { return self.cut = true };
                let name_len = le(&e, 6, 2).unwrap_or(0) as usize + 1;
                let Some((name, after)) = self.sq.meta(after, name_len) else { return self.cut = true };
                (pos, left) = (after, left.saturating_sub(8 + name_len as u64));
                let name = String::from_utf8_lossy(&name).into_owned();
                let full = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
                let Some(inode) = self.sq.inode((block, le(&e, 0, 2).unwrap_or(0) as usize)) else {
                    self.cut = true;
                    continue;
                };
                let id = |i: usize| self.ids.get(i).map_or("?".to_string(), u64::to_string);
                let kind = match inode.kind {
                    4 | 11 => "block device",
                    5 | 12 => "character device",
                    6 | 13 => "FIFO",
                    7 | 14 => "socket",
                    _ => "",
                };
                let type_bits = [0, 0o040000, 0o100000, 0o120000, 0o060000, 0o020000, 0o010000, 0o140000];
                // The extended kinds are the basic ones, seven higher.
                let basic = if inode.kind > 7 { inode.kind - 7 } else { inode.kind };
                let type_bits = type_bits[(basic as usize).min(7)];
                found::add(
                    &mut self.listing,
                    Item {
                        name: full.clone(),
                        size: if inode.entries.is_some() { 0 } else { inode.size },
                        packed: inode.packed.unwrap_or(0),
                        method: if kind.is_empty() { self.method.into() } else { kind.into() },
                        dir: inode.entries.is_some(),
                        link: inode.link.clone(),
                        time: found::unix(inode.mtime),
                        mode: found::mode(inode.mode | type_bits),
                        owner: format!("{}/{}", id(inode.uid), id(inode.gid)),
                        ..Item::default()
                    },
                );
                if let Some(entries) = inode.entries {
                    self.dir(entries, &full, depth + 1);
                } else if full == "meta/snap.yaml" {
                    self.snap = Some(inode);
                }
                if self.listing.entries.len() >= MEMBER_CAP {
                    return;
                }
            }
        }
    }
}

/// A `key: value` line of a simple YAML's top level.
fn yaml<'a>(text: &'a str, key: &str) -> &'a str {
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':')).map_or("", |v| v.trim().trim_matches(['"', '\'']))
}

fn squashfs(src: &Src) -> Result<Found, String> {
    let b = src.exact(0, 96).ok_or("the SquashFS superblock is cut")?;
    if !b.starts_with(b"hsqs") {
        return Err("a big-endian SquashFS (before version 4) is not read here".into());
    }
    let n = |at: usize, len: usize| le(&b, at, len).unwrap_or(0);
    let (major, minor, flags, compressor) = (n(28, 2), n(30, 2), n(24, 2), n(20, 2));
    let mut found = Found { label: "SquashFS image".into(), ..Found::default() };
    let name = ["gzip", "LZMA", "LZO", "xz", "LZ4", "zstd"]
        .get((compressor as usize).wrapping_sub(1))
        .copied()
        .unwrap_or("unknown");
    found.kv("format version", format!("{major}.{minor}"));
    found.both("compression", name);
    found.kv("block size", util::size(n(12, 4)));
    found.kv("used", util::size(n(40, 8)));
    found.kv("inodes", n(4, 4).to_string());
    found.kv("fragments", n(16, 4).to_string());
    found.kv("made", found::unix(n(8, 4) as i64));
    let said: Vec<&str> = [
        (0x0001, "inodes stored unpacked"),
        (0x0002, "data stored unpacked"),
        (0x0010, "no fragments"),
        (0x0040, "duplicates shared"),
        (0x0080, "exportable over NFS"),
        (0x0200, "no extended attributes"),
    ]
    .iter()
    .filter(|(bit, _)| flags & bit != 0)
    .map(|(_, s)| *s)
    .collect();
    found.kv_some("options", said.join(", "));
    if n(40, 8) > src.size {
        found.note("the image is cut: its superblock says more bytes than the file has");
    }
    if major != 4 || !(4096..=1 << 20).contains(&n(12, 4)) {
        found.note("only version 4 images are walked: the superblock's facts are shown");
        found.ask_tool = true;
        return Ok(found);
    }
    let sq = Sq {
        src,
        compressor,
        block: n(12, 4),
        inodes: n(64, 8),
        dirs: n(72, 8),
        fragments: n(80, 8),
        cache: RefCell::default(),
        budget: Cell::new(BLOCKS),
    };
    // Owners are indexes into a table of ids, itself behind pointers.
    let id_count = (n(26, 2) as usize).min(2048);
    let ids = le(&src.at(n(48, 8), 8), 0, 8).and_then(|at| sq.meta((at, 0), id_count * 4));
    let ids = ids
        .map(|(raw, _)| raw.as_chunks::<4>().0.iter().map(|i| u64::from(u32::from_le_bytes(*i))).collect())
        .unwrap_or_default();
    let root = n(32, 8);
    let Some(root) = sq.inode((root >> 16, (root & 0xffff) as usize)).and_then(|i| i.entries) else {
        found.note(format!("its inode table could not be read ({name} tables): the superblock's facts are shown"));
        found.ask_tool = true;
        return Ok(found);
    };
    let method = if flags & 2 != 0 { "stored" } else { name };
    let mut walk =
        Walk { sq: &sq, ids, listing: Listing::default(), seen: HashSet::new(), method, cut: false, snap: None };
    walk.dir(root, "", 0);
    if walk.listing.entries.len() >= MEMBER_CAP {
        found.note(format!("the walk stopped at {MEMBER_CAP} entries: the image holds {} inodes", n(4, 4)));
    } else if walk.cut {
        found.note("part of the tree could not be read: the listing is not whole");
    } else {
        // Small files share fragments, so only the whole has a packed size.
        walk.listing.packed = n(40, 8);
    }
    // A Snap says what it is in its own manifest.
    let manifest = walk.snap.as_ref().and_then(|i| sq.file(i)).and_then(|b| found::text_of(&b, 64 << 10));
    if let Some(text) = &manifest {
        found.label = "Snap package".into();
        for key in ["name", "version", "summary", "base", "confinement", "grade", "type"] {
            found.kv_some(key, yaml(text, key));
        }
        let lead: Vec<&str> =
            [yaml(text, "name"), yaml(text, "version")].into_iter().filter(|v| !v.is_empty()).collect();
        found.lead.insert(0, lead.join(" "));
    }
    found.shape = Shape::List(walk.listing, manifest.map(|text| Peek { name: "meta/snap.yaml".into(), text }));
    Ok(found)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::found::Back;

    /// A metadata block, stored unpacked.
    fn block(data: &[u8]) -> Vec<u8> {
        [&(data.len() as u16 | 0x8000).to_le_bytes()[..], data].concat()
    }

    fn header(kind: u16, mode: u16, number: u32) -> Vec<u8> {
        [
            &kind.to_le_bytes()[..],
            &mode.to_le_bytes(),
            &0u16.to_le_bytes(),
            &1u16.to_le_bytes(),
            &86400u32.to_le_bytes(),
            &number.to_le_bytes(),
        ]
        .concat()
    }

    /// A version 4 image, nothing packed: `meta/snap.yaml` (its text in
    /// one data block), a link to it, and the two folders.
    pub(crate) fn image() -> Vec<u8> {
        let yaml = b"name: hello\nversion: '2.10'\nsummary: Says hello\n";
        let data_at = 96u32;
        // Inodes: the file, the link, `meta`, the root.
        let file = [
            header(2, 0o644, 1),
            data_at.to_le_bytes().to_vec(),
            u32::MAX.to_le_bytes().to_vec(),
            vec![0; 4],
            (yaml.len() as u32).to_le_bytes().to_vec(),
        ]
        .concat();
        let file = [file, (yaml.len() as u32 | 1 << 24).to_le_bytes().to_vec()].concat();
        let link =
            [header(3, 0o777, 2), 1u32.to_le_bytes().to_vec(), 9u32.to_le_bytes().to_vec(), b"snap.yaml".to_vec()]
                .concat();
        let entry = |offset: usize, kind: u16, name: &str| {
            [
                &(offset as u16).to_le_bytes()[..],
                &0u16.to_le_bytes(),
                &kind.to_le_bytes(),
                &(name.len() as u16 - 1).to_le_bytes(),
                name.as_bytes(),
            ]
            .concat()
        };
        let run = |entries: &[Vec<u8>]| {
            [&(entries.len() as u32 - 1).to_le_bytes()[..], &0u32.to_le_bytes(), &1u32.to_le_bytes(), &entries.concat()]
                .concat()
        };
        let meta_entries = run(&[entry(file.len(), 3, "link"), entry(0, 2, "snap.yaml")]);
        let meta_at = file.len() + link.len();
        let root_entries = run(&[entry(meta_at, 1, "meta")]);
        let dir = |start: usize, size: usize, number: u32| {
            [
                header(1, 0o755, number),
                0u32.to_le_bytes().to_vec(),
                2u32.to_le_bytes().to_vec(),
                (size as u16 + 3).to_le_bytes().to_vec(),
                (start as u16).to_le_bytes().to_vec(),
                vec![0; 4],
            ]
            .concat()
        };
        let meta = dir(0, meta_entries.len(), 3);
        let root_at = meta_at + meta.len();
        let root = dir(meta_entries.len(), root_entries.len(), 4);
        let inodes = block(&[file, link, meta, root].concat());
        let dirs = block(&[meta_entries, root_entries].concat());
        let ids = block(&[0u32.to_le_bytes(), 1000u32.to_le_bytes()].concat());
        let inodes_at = 96 + yaml.len() as u64;
        let dirs_at = inodes_at + inodes.len() as u64;
        let ids_at = dirs_at + dirs.len() as u64;
        let pointer_at = ids_at + ids.len() as u64;
        let mut sb = b"hsqs".to_vec();
        for v in [4u32, 86400, 131_072, 0] {
            sb.extend_from_slice(&v.to_le_bytes());
        }
        for v in [1u16, 17, 0x0010, 2, 4, 0] {
            sb.extend_from_slice(&v.to_le_bytes());
        }
        for v in [root_at as u64, pointer_at + 8, pointer_at, u64::MAX, inodes_at, dirs_at, u64::MAX, u64::MAX] {
            sb.extend_from_slice(&v.to_le_bytes());
        }
        [sb, yaml.to_vec(), inodes, dirs, ids, ids_at.to_le_bytes().to_vec()].concat()
    }

    #[test]
    fn a_squashfs_lists_its_tree_and_a_snap_says_its_name() {
        let back = Back::Mem(image());
        let f = read("snap", &Src::of(&back, "hello.snap")).unwrap().unwrap();
        let Shape::List(l, peek) = &f.shape else { panic!("not a listing") };
        let e = &l.entries;
        assert_eq!(
            (e[0].name.as_str(), e[0].method.as_str(), e[0].note.as_str()),
            ("meta", "folder", "1970-01-02 00:00:00 UTC · drwxr-xr-x · 0/1000")
        );
        assert_eq!((e[1].name.as_str(), e[1].method.as_str()), ("meta/link", "link → snap.yaml"));
        assert_eq!((e[2].name.as_str(), e[2].size, e[2].packed, l.members), ("meta/snap.yaml", 48, 48, 3));
        assert_eq!((f.label.as_str(), f.lead[0].as_str()), ("Snap package", "hello 2.10"));
        assert!(peek.as_ref().unwrap().text.contains("summary: Says hello"));
        assert!(f.meta.iter().any(|(k, v)| k == "compression" && v == "gzip"));
    }

    #[test]
    fn a_hostile_squashfs_is_never_a_panic() {
        let img = image();
        for cut in 0..img.len() {
            let back = Back::Mem(img[..cut].to_vec());
            _ = read("snap", &Src::of(&back, "a.sqfs")).unwrap();
        }
        for i in 4..img.len() {
            for x in [0u8, 0x7f, 0xff] {
                let mut lying = img.clone();
                lying[i] = x;
                let back = Back::Mem(lying);
                _ = read("snap", &Src::of(&back, "a.sqfs")).unwrap();
            }
        }
    }
}
