//! Disks: MBR and GPT partition tables, each partition named by what it
//! holds, and the virtual disks that wrap one — VHD, VHDX, VMDK, QCOW2
//! and VDI — read through their block maps, so the partitions and the
//! filesystem inside a sparse image are found as on a raw one.

use crate::found::{self, Back, Found, Shape, Src, be, cstr, le};
use crate::schema::Section;
use crate::sig::Hit;
use crate::util;

/// By signature: a partition table, or a VirtualBox disk (the other
/// virtual disks are the core's to name).
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.get(64..68) == Some(&[0x7f, 0x10, 0xda, 0xbe]) {
        Some(("vhd", "VirtualBox disk header"))
    } else if head.get(512..520) == Some(b"EFI PART") || head.get(4096..4104) == Some(b"EFI PART") {
        Some(("gpt", "GPT header"))
    } else if mbr_entries(head).is_some() {
        Some(("mbr", "MBR partition table"))
    } else {
        None
    }
}

/// Read `id` from `src`; `None` when `id` is not this module's.
pub fn read(id: &str, src: &Src) -> Option<Result<Found, String>> {
    Some(match id {
        // A fixed VHD is the raw disk and a footer: its head says only
        // "a partition table", its last sector says the rest.
        "mbr" | "gpt" if src.at(src.size.saturating_sub(512), 8) == b"conectix" => virtual_disk(src),
        "mbr" | "gpt" => {
            let mut found = Found::default();
            match table(src, &mut found) {
                true => Ok(found),
                false => Err("no partition table: neither an MBR nor a GPT reads as one".into()),
            }
        }
        "vhd" => virtual_disk(src),
        _ => return None,
    })
}

/// An MBR's four entries (type, first sector, sectors), when the sector
/// reads as a partition table: the signature, boot flags that are flags,
/// and at least one partition that lies on the disk.
fn mbr_entries(b: &[u8]) -> Option<Vec<(u8, u64, u64)>> {
    if b.get(510..512) != Some(&[0x55, 0xaa]) {
        return None;
    }
    let entries: Vec<(u8, u64, u64)> = b[446..510]
        .as_chunks::<16>()
        .0
        .iter()
        .map(|e| (e[0], e[4], le(e, 8, 4).unwrap_or(0), le(e, 12, 4).unwrap_or(0)))
        .map(|(flag, kind, start, len)| if flag & 0x7f == 0 { Some((kind, start, len)) } else { None })
        .collect::<Option<_>>()?;
    let real = |(kind, start, len): &(u8, u64, u64)| *kind != 0 && *start > 0 && *len > 0;
    // An unused entry is all zero; a used one starts past the table.
    let sane = entries.iter().all(|e| real(e) || *e == (0, 0, 0));
    (sane && entries.iter().any(real)).then_some(entries)
}

fn mbr_type(kind: u8) -> &'static str {
    match kind {
        0x01 => "FAT12",
        0x04 | 0x06 | 0x0e => "FAT16",
        0x0b | 0x0c => "FAT32",
        0x05 | 0x0f | 0x85 => "extended",
        0x07 => "NTFS / exFAT",
        0x11 | 0x14 | 0x16 | 0x1b | 0x1c | 0x1e => "hidden FAT",
        0x27 => "Windows recovery",
        0x42 => "Windows dynamic disk",
        0x82 => "Linux swap",
        0x83 => "Linux",
        0x8e => "Linux LVM",
        0xa5 => "FreeBSD",
        0xa6 => "OpenBSD",
        0xa8 | 0xab | 0xaf => "macOS",
        0xbe | 0xbf => "Solaris",
        0xda => "raw data",
        0xee => "GPT protective",
        0xef => "EFI System",
        0xfd => "Linux RAID",
        _ => "",
    }
}

fn gpt_type(guid: &str) -> &'static str {
    match guid {
        "c12a7328-f81f-11d2-ba4b-00a0c93ec93b" => "EFI System",
        "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7" => "Microsoft basic data",
        "e3c9e316-0b5c-4db8-817d-f92df00215ae" => "Microsoft reserved",
        "de94bba4-06d1-4d40-a16a-bfd50179d6ac" => "Windows recovery",
        "0fc63daf-8483-4772-8e79-3d69d8477de4" => "Linux filesystem",
        "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f" => "Linux swap",
        "e6d6d379-f507-44c2-a23c-238f2a3df928" => "Linux LVM",
        "a19d880f-05fc-4d3b-a006-743f0f84911e" => "Linux RAID",
        "933ac7e1-2eb4-4f13-b844-0e14e2aef915" => "Linux home",
        "4f68bce3-e8cd-4db1-96e7-fbcaf984b709" => "Linux root (x86-64)",
        "b921b045-1df0-41c3-af44-4c6f280d3fae" => "Linux root (ARM64)",
        "bc13c2ff-59e6-4262-a352-b275fd6f7172" => "Linux boot",
        "ca7d7ccb-63ed-4c53-861c-1742536059cc" => "LUKS",
        "21686148-6449-6e6f-744e-656564454649" => "BIOS boot",
        "48465300-0000-11aa-aa11-00306543ecac" => "Apple HFS+",
        "7c3457ef-0000-11aa-aa11-00306543ecac" => "Apple APFS",
        "426f6f74-0000-11aa-aa11-00306543ecac" => "Apple boot",
        "516e7cb4-6ecf-11d6-8ff8-00022d09712b" => "FreeBSD",
        "516e7cba-6ecf-11d6-8ff8-00022d09712b" => "FreeBSD ZFS",
        "fe3a2a5d-4f32-41a7-b725-accc3285a309" => "ChromeOS kernel",
        _ => "",
    }
}

/// One partition as a row: its number and name, where it is, and what
/// its type says and its first blocks hold.
fn row(src: &Src, n: usize, name: &str, kind: &str, start: u64, size: u64) -> Section {
    let held = crate::archive::probe(&src.part(start, size)).map(|(_, line)| line);
    let note = [kind.to_string(), held.unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
    let past = start.checked_add(size).is_none_or(|end| end > src.size);
    Section {
        name: if name.is_empty() { format!("partition {n}") } else { format!("partition {n}: {name}") },
        offset: start,
        size,
        note: note.join(" — ") + if past { " (runs past the end of the image)" } else { "" },
    }
}

/// The partition table of the disk `src`, as rows and facts in `found`;
/// `false` when it has none.
pub fn table(src: &Src, found: &mut Found) -> bool {
    let head = src.at(0, 8192);
    // GPT: its header is the second sector, of 512 or 4096 bytes.
    for sector in [512u64, 4096] {
        let h = match head.get(sector as usize..) {
            Some(h) if h.starts_with(b"EFI PART") => h,
            _ => continue,
        };
        let n = |at: usize, len: usize| le(h, at, len).unwrap_or(0);
        let (entries_at, count, each) = (n(72, 8), n(80, 4).min(1024), n(84, 4));
        if !(128..=4096).contains(&each) {
            continue;
        }
        let raw = src.at(entries_at.saturating_mul(sector), (count * each) as usize);
        let mut rows = Vec::new();
        for (i, e) in raw.chunks_exact(each as usize).enumerate() {
            if e[..16].iter().all(|b| *b == 0) {
                continue;
            }
            let guid = found::guid(&e[..16]);
            let (first, last) = (le(e, 32, 8).unwrap_or(0), le(e, 40, 8).unwrap_or(0));
            let kind = match gpt_type(&guid) {
                "" => guid,
                known => known.to_string(),
            };
            let size = last.saturating_sub(first).saturating_add(1).saturating_mul(sector);
            rows.push(row(
                src,
                i + 1,
                &found::utf16le(&e[56..e.len().min(128)]),
                &kind,
                first.saturating_mul(sector),
                size,
            ));
        }
        found.label = "Partitioned disk image (GPT)".into();
        found.lead(util::counted(rows.len(), "partition", "partitions"));
        found.kv("partition table", "GPT");
        found.kv("disk id", found::guid(&h[56..72]));
        found.kv("sector size", util::size(sector));
        found.kv("usable", format!("sectors {} to {}", n(40, 8), n(48, 8)));
        if src.size / sector > n(32, 8) + 1 {
            found.note("the disk is larger than its partition table covers (grown, or rounded up by its wrapper)");
        }
        found.shape = Shape::Sections(rows);
        return true;
    }
    let Some(entries) = mbr_entries(&head) else { return false };
    let mut rows = Vec::new();
    for (i, (kind, start, len)) in entries.iter().enumerate().filter(|(_, e)| e.0 != 0) {
        rows.push(row(src, i + 1, "", &format!("{} (type {kind:#04x})", mbr_type(*kind)), start * 512, len * 512));
        // An extended partition holds a chain of logical ones, each
        // behind a small table of its own.
        if matches!(kind, 0x05 | 0x0f | 0x85) {
            let (base, mut at) = (*start, *start);
            for n in 5..5 + 64 {
                let Some(inner) = mbr_entries(&src.at(at * 512, 512)) else { break };
                let Some((kind, start, len)) = inner.first().copied().filter(|e| e.0 != 0) else { break };
                rows.push(row(
                    src,
                    n,
                    "logical",
                    &format!("{} (type {kind:#04x})", mbr_type(kind)),
                    (at + start) * 512,
                    len * 512,
                ));
                match inner.get(1).filter(|e| e.0 != 0) {
                    Some((_, next, _)) => at = base + next,
                    None => break,
                }
            }
        }
    }
    found.label = "Partitioned disk image (MBR)".into();
    found.lead(util::counted(rows.len(), "partition", "partitions"));
    found.kv("partition table", "MBR");
    if let Some(id) = le(&head, 440, 4).filter(|id| *id != 0) {
        found.kv("disk id", format!("{id:08x}"));
    }
    found.shape = Shape::Sections(rows);
    true
}

/// A virtual disk's sectors, found block by block: `locate` says where
/// in the file a block of `block` bytes lives, or `None` for one never
/// written (it reads as zeros).
fn mapped<'a>(
    src: Src<'a>,
    block: u64,
    locate: impl Fn(u64) -> Option<u64> + 'a,
) -> Box<dyn Fn(u64, usize) -> Vec<u8> + 'a> {
    Box::new(move |off, len| {
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let at = off.saturating_add(out.len() as u64);
            let (index, within) = (at / block, at % block);
            let take = ((block - within) as usize).min(len - out.len());
            let mut got = locate(index).map(|phys| src.at(phys.saturating_add(within), take)).unwrap_or_default();
            got.resize(take, 0);
            out.extend(got);
        }
        out
    })
}

/// What the disk inside holds: its partition table, else the filesystem
/// that fills it.
fn inside(found: &mut Found, disk: &Back, size: u64) {
    let disk = Src::of(disk, "");
    let disk = disk.part(0, size);
    let mut inner = Found::default();
    if table(&disk, &mut inner) {
        found.lead.extend(inner.lead);
        // The wrapper's own facts stand; the table adds what is new.
        inner.meta.retain(|(k, _)| found.meta.iter().all(|(have, _)| have != k));
        found.meta.extend(inner.meta);
        found.notes.extend(inner.notes);
        found.shape = inner.shape;
    } else if let Some((_, line)) = crate::archive::probe(&disk) {
        found.kv("holds", line);
    } else {
        found.kv("holds", "no partition table or filesystem this reader knows");
    }
}

/// VHD, VHDX, VMDK, QCOW and VDI, told apart by their magic: the
/// header's facts, then the disk inside.
fn virtual_disk(src: &Src) -> Result<Found, String> {
    let head = src.at(0, 4096);
    let mut found = Found::default();
    let footer = src.at(src.size.saturating_sub(512), 512);
    if head.starts_with(b"QFI\xfb") {
        qcow(src, &head, &mut found);
    } else if head.starts_with(b"KDMV") {
        vmdk(src, &head, &mut found);
    } else if head.starts_with(b"vhdxfile") {
        vhdx(src, &head, &mut found);
    } else if head.get(64..68) == Some(&[0x7f, 0x10, 0xda, 0xbe]) {
        vdi(src, &head, &mut found);
    } else if footer.starts_with(b"conectix") || head.starts_with(b"conectix") {
        vhd(src, if footer.starts_with(b"conectix") { &footer } else { &head }, &mut found);
    } else if let Some(at) = head.windows(11).position(|w| w == b"createType=") {
        // A VMDK descriptor is text that names the files of the disk.
        let text = String::from_utf8_lossy(&head);
        found.label = "VMDK descriptor".into();
        found.kv("kind", text[at + 11..].lines().next().unwrap_or("").trim_matches('"'));
        let extents: Vec<&str> = text.lines().filter(|l| l.starts_with("RW ") || l.starts_with("RDONLY ")).collect();
        found.kv("extents", extents.join("; "));
        found.kv_some(
            "parent",
            text.lines().find_map(|l| l.strip_prefix("parentFileNameHint=")).unwrap_or("").trim_matches('"'),
        );
        found.note("this file describes the disk; its sectors are in the extent files it names");
    } else {
        return Err("not a virtual disk this reader knows: no VHD, VHDX, VMDK, QCOW or VDI header".into());
    }
    Ok(found)
}

fn qcow(src: &Src, h: &[u8], found: &mut Found) -> Option<()> {
    let n = |at: usize, len: usize| be(h, at, len);
    let version = n(4, 4)?;
    found.label =
        if version == 1 { "QCOW virtual disk".into() } else { format!("QCOW2 virtual disk (version {version})") };
    if version == 1 {
        found.both("virtual size", util::size(n(24, 8)?));
        return Some(());
    }
    let (bits, size, crypt) = (n(20, 4)?, n(24, 8)?, n(32, 4)?);
    found.both("virtual size", util::size(size));
    found.kv("cluster size", util::size(1u64.checked_shl(bits as u32)?));
    found.kv("encryption", ["none", "AES", "LUKS"].get(crypt as usize).copied().unwrap_or("unknown"));
    if n(8, 8)? != 0 {
        let name = src.at(n(8, 8)?, n(16, 4)?.min(1023) as usize);
        found.kv("backing file", String::from_utf8_lossy(&name));
    }
    found.kv("snapshots", n(60, 4)?.to_string());
    if !(9..=21).contains(&bits) || crypt != 0 {
        return Some(());
    }
    // Two levels of tables: the first says where each second-level
    // table is, the second where each cluster is.
    let (cluster, l1_at, l1_len) = (1u64 << bits, n(40, 8)?, n(36, 4)?);
    let per_table = cluster / 8;
    let source = *src;
    let packed = std::rc::Rc::new(std::cell::Cell::new(false));
    let saw_packed = packed.clone();
    let map = mapped(source, cluster, move |index| {
        let l1 = (index / per_table < l1_len)
            .then(|| be(&source.at(l1_at.saturating_add(index / per_table * 8), 8), 0, 8))
            .flatten()?;
        let l2 = be(&source.at((l1 & 0x00ff_ffff_ffff_fe00) + index % per_table * 8, 8), 0, 8)
            .filter(|_| l1 & 0x00ff_ffff_ffff_fe00 != 0)?;
        // A compressed cluster is not unpacked here: it reads as zeros.
        saw_packed.set(saw_packed.get() || l2 & 1 << 62 != 0);
        (l2 & 1 << 62 == 0 && l2 & 0x00ff_ffff_ffff_fe00 != 0).then_some(l2 & 0x00ff_ffff_ffff_fe00)
    });
    inside(found, &Back::Map(map, size), size);
    if packed.get() {
        found.meta.retain(|(k, _)| k != "holds");
        found.kv("compression", "its clusters are compressed: the disk inside is not read here");
    }
    Some(())
}

fn vmdk(src: &Src, h: &[u8], found: &mut Found) -> Option<()> {
    let n = |at: usize, len: usize| le(h, at, len);
    found.label = format!("VMDK virtual disk (sparse extent, version {})", n(4, 4)?);
    let (capacity, grain) = (n(12, 8)?.checked_mul(512)?, n(20, 8)?.checked_mul(512)?);
    found.both("virtual size", util::size(capacity));
    found.kv("grain size", util::size(grain));
    let desc = src.at(n(28, 8)?.checked_mul(512)?, n(36, 8)?.saturating_mul(512).min(64 << 10) as usize);
    let text = String::from_utf8_lossy(&desc);
    let field = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|v| v.trim().trim_matches('"').to_string())
            .unwrap_or_default()
    };
    found.kv_some("kind", field("createType="));
    found.kv_some("parent", field("parentFileNameHint="));
    found.kv_some("adapter", field("ddb.adapterType ="));
    let (per_table, directory) = (n(44, 4)?, n(56, 8)?);
    let compressed = n(77, 2)? != 0;
    if compressed {
        found.kv("compression", "deflate (stream-optimized): its sectors are not read here");
        return Some(());
    }
    if grain == 0 || per_table == 0 || directory == u64::MAX {
        return Some(());
    }
    // A directory of grain tables; each entry is a grain's first sector.
    let source = *src;
    let map = mapped(source, grain, move |index| {
        let table = le(&source.at(directory.saturating_mul(512).saturating_add(index / per_table * 4), 4), 0, 4)
            .filter(|t| *t != 0)?;
        le(&source.at(table * 512 + index % per_table * 4, 4), 0, 4).filter(|g| *g > 1).map(|g| g * 512)
    });
    inside(found, &Back::Map(map, capacity), capacity);
    Some(())
}

fn vdi(src: &Src, h: &[u8], found: &mut Found) -> Option<()> {
    let n = |at: usize, len: usize| le(h, at, len);
    found.label = "VirtualBox disk (VDI)".into();
    let version = n(68, 4)?;
    found.kv("format version", format!("{}.{}", version >> 16, version & 0xffff));
    found.kv_some("creator", cstr(&h[..64]).trim_matches(['<', '>', ' ']));
    if version >> 16 != 1 {
        return Some(());
    }
    let (kind, map_at, data_at, size, block, blocks) =
        (n(76, 4)?, n(340, 4)?, n(344, 4)?, n(368, 8)?, n(376, 4)?, n(384, 4)?);
    found.both("virtual size", util::size(size));
    found.kv("kind", ["", "dynamic", "fixed", "undo", "differencing"].get(kind as usize).copied().unwrap_or("unknown"));
    found.kv("block size", util::size(block));
    found.kv("allocated", format!("{} of {} blocks", n(388, 4)?, blocks));
    found.kv("UUID", found::guid(found::span(h, 392, 16)?));
    if block < 512 {
        return Some(());
    }
    let source = *src;
    let map = mapped(source, block, move |index| {
        let entry = (index < blocks).then(|| le(&source.at(map_at + index * 4, 4), 0, 4)).flatten()?;
        (entry < 0xffff_fffe).then(|| data_at + entry * block)
    });
    inside(found, &Back::Map(map, size), size);
    Some(())
}

fn vhd(src: &Src, k: &[u8], found: &mut Found) -> Option<()> {
    let n = |at: usize, len: usize| be(k, at, len);
    let (size, kind) = (n(48, 8)?, n(60, 4)?);
    found.label = "VHD virtual disk".into();
    found.both("virtual size", util::size(size));
    found.both("kind", ["", "", "fixed", "dynamic", "differencing"].get(kind as usize).copied().unwrap_or("unknown"));
    found.kv("made", found::unix(n(24, 4)? as i64 + 946_684_800));
    found.kv("creator", format!("{} {}.{}", cstr(found::span(k, 28, 4)?), n(32, 2)?, n(34, 2)?));
    found.kv("UUID", found::uuid(found::span(k, 68, 16)?));
    let source = *src;
    if kind == 2 {
        let disk = Back::Map(Box::new(move |off, len| source.at(off, len)), size.min(src.size));
        inside(found, &disk, size.min(src.size));
        return Some(());
    }
    // Dynamic: a header names the block table; each block is its sector
    // bitmap, then its data.
    let d = src.exact(n(16, 8)?, 1024)?;
    if !d.starts_with(b"cxsparse") {
        return Some(());
    }
    let (table, entries, block) = (be(&d, 16, 8)?, be(&d, 28, 4)?, be(&d, 32, 4)?);
    found.kv("block size", util::size(block));
    if kind == 4 {
        found.kv_some("parent", found::utf16be(&d[64..576]));
        found.note("a differencing disk holds only what changed: blocks not in it are its parent's");
    }
    if block < 512 {
        return Some(());
    }
    let bitmap = (block / 512).div_ceil(8).next_multiple_of(512);
    let map = mapped(source, block, move |index| {
        let entry = (index < entries).then(|| be(&source.at(table + index * 4, 4), 0, 4)).flatten()?;
        (entry != 0xffff_ffff).then(|| entry * 512 + bitmap)
    });
    inside(found, &Back::Map(map, size), size);
    Some(())
}

fn vhdx(src: &Src, h: &[u8], found: &mut Found) -> Option<()> {
    found.label = "VHDX virtual disk".into();
    found.kv_some("creator", found::utf16le(found::span(h, 8, 512)?));
    // The region table names the metadata and the block table.
    let regions = src.exact(0x30000, 0x10000)?;
    if !regions.starts_with(b"regi") {
        return Some(());
    }
    let region = |guid: &str| {
        regions[16..]
            .as_chunks::<32>()
            .0
            .iter()
            .take(le(&regions, 8, 4)?.min(2047) as usize)
            .find(|e| found::guid(&e[..16]) == guid)
            .and_then(|e| le(e, 16, 8))
    };
    let meta_at = region("8b7ca206-4790-4b9a-b8fe-575f050f886e")?;
    let meta = src.exact(meta_at, 0x10000)?;
    if !meta.starts_with(b"metadata") {
        return Some(());
    }
    let item = |guid: &str, len: usize| {
        let e = meta[32..]
            .as_chunks::<32>()
            .0
            .iter()
            .take(le(&meta, 10, 2)?.min(2047) as usize)
            .find(|e| found::guid(&e[..16]) == guid)?;
        le(&src.at(meta_at + le(e, 16, 4)?, len), 0, len)
    };
    let size = item("2fa54224-cd1b-4876-b211-5dbed83bf4b8", 8)?;
    let params = item("caa16737-fa36-4d43-b3b6-33f0aa44e76b", 8)?;
    let (block, sector) = (params & 0xffff_ffff, item("8141bf1d-a96f-4709-ba47-f233a8faab5f", 4)?);
    found.both("virtual size", util::size(size));
    found.both(
        "kind",
        if params >> 32 & 2 != 0 {
            "differencing"
        } else if params >> 32 & 1 != 0 {
            "fixed"
        } else {
            "dynamic"
        },
    );
    found.kv("block size", util::size(block));
    found.kv("sector size", util::size(sector));
    let bat = region("2dc27766-f623-4200-9d64-115e9bfd4a08")?;
    if block < 1 << 20 || sector == 0 {
        return Some(());
    }
    // The block table interleaves one sector-bitmap entry after every
    // `ratio` payload blocks; an entry's state 6 is "fully present".
    let ratio = ((1u64 << 23) * sector / block).max(1);
    let source = *src;
    let map = mapped(source, block, move |index| {
        let entry = le(&source.at(bat.saturating_add((index + index / ratio) * 8), 8), 0, 8)?;
        (entry & 7 == 6).then_some((entry >> 20) << 20)
    });
    inside(found, &Back::Map(map, size), size);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsimg::tests::{fat12, meta};

    fn open(id: &str, bytes: Vec<u8>) -> Found {
        let back = Back::Mem(bytes);
        read(id, &Src::of(&back, "x.img")).unwrap().unwrap()
    }

    /// A disk with an MBR whose one partition, at sector 8, holds the
    /// FAT12 floppy.
    fn mbr_disk() -> Vec<u8> {
        let fat = fat12();
        let mut d = vec![0u8; 8 * 512];
        d[440..444].copy_from_slice(&0xcafe_f00du32.to_le_bytes());
        d[446] = 0x80;
        d[450] = 0x01;
        d[454..458].copy_from_slice(&8u32.to_le_bytes());
        d[458..462].copy_from_slice(&((fat.len() / 512) as u32).to_le_bytes());
        d[510..512].copy_from_slice(&[0x55, 0xaa]);
        d.extend(fat);
        d
    }

    fn rows(f: &Found) -> &[Section] {
        match &f.shape {
            Shape::Sections(rows) => rows,
            _ => panic!("no partitions"),
        }
    }

    #[test]
    fn an_mbr_lists_its_partitions_and_what_each_holds() {
        let disk = mbr_disk();
        assert_eq!(magic(&disk).unwrap().0, "mbr");
        let f = open("mbr", disk);
        let r = rows(&f);
        assert_eq!((r.len(), r[0].name.as_str(), r[0].offset, r[0].size), (1, "partition 1", 4096, 32768));
        assert_eq!(r[0].note, "FAT12 (type 0x01) — FAT12 filesystem image · MYDISK · 32.0 KB");
        assert_eq!((f.label.as_str(), meta(&f, "disk id")), ("Partitioned disk image (MBR)", "cafef00d"));
        // A FAT boot sector also ends in 55 AA: it is no partition table.
        assert!(magic(&fat12()).is_none());
    }

    #[test]
    fn a_gpt_lists_its_partitions_by_name_and_type() {
        let fat = fat12();
        let mut d = vec![0u8; 40 * 512];
        d[510..512].copy_from_slice(&[0x55, 0xaa]);
        d[450] = 0xee;
        d[454] = 1;
        d[458] = 0xff;
        d[512..520].copy_from_slice(b"EFI PART");
        d[512 + 32..512 + 40].copy_from_slice(&103u64.to_le_bytes());
        d[512 + 72..512 + 80].copy_from_slice(&2u64.to_le_bytes());
        d[512 + 80..512 + 84].copy_from_slice(&4u32.to_le_bytes());
        d[512 + 84..512 + 88].copy_from_slice(&128u32.to_le_bytes());
        let e = 1024;
        d[e..e + 16].copy_from_slice(&[
            0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
        ]);
        d[e + 32..e + 40].copy_from_slice(&40u64.to_le_bytes());
        d[e + 40..e + 48].copy_from_slice(&103u64.to_le_bytes());
        for (i, u) in "EFI".encode_utf16().enumerate() {
            d[e + 56 + i * 2..e + 58 + i * 2].copy_from_slice(&u.to_le_bytes());
        }
        d.extend(fat);
        assert_eq!(magic(&d).unwrap().0, "gpt");
        let f = open("gpt", d);
        let r = rows(&f);
        assert_eq!((r[0].name.as_str(), r[0].offset, r[0].size), ("partition 1: EFI", 40 * 512, 64 * 512));
        assert_eq!(r[0].note, "EFI System — FAT12 filesystem image · MYDISK · 32.0 KB");
        assert_eq!(f.lead, ["1 partition"]);
    }

    /// A dynamic VHD whose one block holds the partitioned disk: read
    /// through its block table, the partition and its filesystem show.
    #[test]
    fn a_dynamic_vhd_is_read_through_its_block_table() {
        let disk = mbr_disk();
        let block = 2 << 20;
        let mut footer = vec![0u8; 512];
        footer[..8].copy_from_slice(b"conectix");
        footer[16..24].copy_from_slice(&512u64.to_be_bytes());
        footer[28..32].copy_from_slice(b"test");
        footer[48..56].copy_from_slice(&(block as u64).to_be_bytes());
        footer[60..64].copy_from_slice(&3u32.to_be_bytes());
        let mut dynamic = vec![0u8; 1024];
        dynamic[..8].copy_from_slice(b"cxsparse");
        dynamic[16..24].copy_from_slice(&1536u64.to_be_bytes());
        dynamic[28..32].copy_from_slice(&1u32.to_be_bytes());
        dynamic[32..36].copy_from_slice(&(block as u32).to_be_bytes());
        let mut table = vec![0xffu8; 512];
        table[..4].copy_from_slice(&4u32.to_be_bytes());
        let mut data = disk.clone();
        data.resize(block, 0);
        let vhd = [footer.clone(), dynamic, table, vec![0xff; 512], data, footer].concat();
        let f = open("vhd", vhd);
        assert_eq!(
            (f.label.as_str(), meta(&f, "kind"), meta(&f, "virtual size")),
            ("VHD virtual disk", "dynamic", "2.0 MB")
        );
        assert!(rows(&f)[0].note.contains("FAT12 filesystem image · MYDISK"), "{}", rows(&f)[0].note);
        // A fixed one is the disk, then the footer.
        let mut fixed = disk.clone();
        let mut footer = vec![0u8; 512];
        footer[..8].copy_from_slice(b"conectix");
        footer[48..56].copy_from_slice(&(disk.len() as u64).to_be_bytes());
        footer[60..64].copy_from_slice(&2u32.to_be_bytes());
        fixed.extend(footer);
        assert_eq!(rows(&open("vhd", fixed)).len(), 1);
    }

    #[test]
    fn a_hostile_disk_is_never_a_panic() {
        let disk = mbr_disk();
        for i in 440..512 {
            for x in [0u8, 0x7f, 0x80, 0xff] {
                let mut lying = disk.clone();
                lying[i] = x;
                let back = Back::Mem(lying);
                _ = read("mbr", &Src::of(&back, "x.img")).unwrap();
            }
        }
        for magic in [&b"QFI\xfb\0\0\0\x03"[..], b"KDMV\x01\0\0\0", b"vhdxfile", b"conectix"] {
            for fill in [0u8, 0xff, 0x11] {
                let mut b = vec![fill; 0x50000];
                b[..magic.len()].copy_from_slice(magic);
                let back = Back::Mem(b);
                _ = read("vhd", &Src::of(&back, "x.img")).unwrap();
            }
        }
        let mut v = vec![0xffu8; 4096];
        v[64..68].copy_from_slice(&[0x7f, 0x10, 0xda, 0xbe]);
        v[68..72].copy_from_slice(&0x0001_0001u32.to_le_bytes());
        let back = Back::Mem(v);
        _ = read("vhd", &Src::of(&back, "x.img")).unwrap();
        let back = Back::Mem(vec![0u8; 100]);
        assert!(read("vhd", &Src::of(&back, "x.img")).unwrap().is_err());
    }
}
