//! Optical disc images: an ISO 9660 volume's files — with their Rock
//! Ridge names, modes, owners and links, or their Joliet names — and
//! what the volume says of itself: label, publisher, dates, whether it
//! boots (El Torito) and whether it carries a UDF side too.

use crate::found::{self, Found, Item, Shape, Src, le};
use crate::schema::{Listing, MEMBER_CAP};
use crate::sig::Hit;
use crate::util;

const SECTOR: u64 = 2048;

/// How deep the tree is walked: ISO 9660 allows eight levels, Rock
/// Ridge more.
const DEPTH: usize = 32;

/// The most of one directory read.
const DIR_CAP: usize = 8 << 20;

/// By signature: the core names an ISO 9660 volume itself.
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// Read `id` from `src`; `None` when `id` is not this module's.
pub fn read(id: &str, src: &Src) -> Option<Result<Found, String>> {
    (id == "iso").then(|| iso(src))
}

/// A descriptor's text field: padded with spaces, sometimes with NULs.
fn field(d: &[u8], at: usize, len: usize) -> String {
    found::cstr(found::span(d, at, len).unwrap_or_default())
}

/// A volume descriptor's date: seventeen digits; all zeros is "not said".
fn long_date(d: &[u8], at: usize) -> String {
    let t = field(d, at, 16);
    if t.len() < 14 || !t.bytes().all(|c| c.is_ascii_digit()) || t.starts_with("0000") {
        return String::new();
    }
    format!("{}-{}-{} {}:{}:{}", &t[..4], &t[4..6], &t[6..8], &t[8..10], &t[10..12], &t[12..14])
}

/// What Rock Ridge says of one record, in its system-use area.
#[derive(Default)]
struct Rock {
    name: String,
    mode: Option<u32>,
    owner: String,
    link: String,
    time: String,
    /// The record stands for a folder moved elsewhere (deep trees).
    moved: bool,
}

/// A record's seven-byte time: years since 1900, then month to second.
fn short_date(t: &[u8]) -> String {
    match t {
        [y, mo @ 1..=12, d @ 1..=31, h, mi, s, ..] => {
            format!("{:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}", 1900 + u32::from(*y))
        }
        _ => String::new(),
    }
}

/// Read the system-use entries in `area` (and the continuation area one
/// of them may point to) into `rock`.
fn rock_ridge(src: &Src, mut area: Vec<u8>, rock: &mut Rock) -> bool {
    let mut any = false;
    for _ in 0..8 {
        let mut next = None;
        let mut at = 0usize;
        while let (Some(sig), Some(len)) = (area.get(at..at + 2), area.get(at + 2).map(|l| usize::from(*l))) {
            let Some(e) = area.get(at..at + len).filter(|_| len >= 4) else { break };
            match sig {
                b"NM" if len > 5 => rock.name.push_str(&String::from_utf8_lossy(&e[5..])),
                b"PX" => {
                    rock.mode = le(e, 4, 4).map(|m| m as u32);
                    if let (Some(uid), Some(gid)) = (le(e, 20, 4), le(e, 28, 4)) {
                        rock.owner = format!("{uid}/{gid}");
                    }
                }
                b"SL" => {
                    // Components: flags, a length, the text; joined by `/`.
                    let mut p = 5usize;
                    while let (Some(flags), Some(n)) = (e.get(p), e.get(p + 1).map(|n| usize::from(*n))) {
                        let part = match flags & 0x0e {
                            2 => ".".into(),
                            4 => "..".into(),
                            8 => String::new(),
                            _ => String::from_utf8_lossy(e.get(p + 2..p + 2 + n).unwrap_or_default()).into_owned(),
                        };
                        if !rock.link.is_empty() && !rock.link.ends_with('/') || flags & 8 != 0 {
                            rock.link.push('/');
                        }
                        rock.link.push_str(&part);
                        p += 2 + n;
                    }
                }
                b"TF" => {
                    // Which times are kept; the modification time is the
                    // second, after a creation time when there is one.
                    let flags = e[4];
                    let each = if flags & 0x80 != 0 { 17 } else { 7 };
                    let at = 5 + if flags & 1 != 0 { each } else { 0 };
                    if flags & 2 != 0 {
                        rock.time = match e.get(at..at + each) {
                            Some(t) if each == 7 => short_date(t),
                            Some(t) => long_date(t, 0),
                            None => String::new(),
                        };
                    }
                }
                b"RE" => rock.moved = true,
                b"CE" => next = Some((le(e, 4, 4), le(e, 12, 4), le(e, 20, 4))),
                b"ST" => break,
                _ => {}
            }
            any |= matches!(sig, b"NM" | b"PX" | b"SL" | b"TF" | b"RR" | b"SP" | b"CE" | b"ER");
            at += len;
        }
        match next {
            Some((Some(block), Some(offset), Some(len))) => {
                area = src.at(block * SECTOR + offset, (len as usize).min(1 << 16))
            }
            _ => break,
        }
    }
    any
}

/// How names are read in the tree being walked.
#[derive(Clone, Copy, PartialEq)]
enum Names {
    Plain,
    Joliet,
    Rock,
}

struct Walk<'a> {
    src: &'a Src<'a>,
    names: Names,
    listing: Listing,
    /// Folders already opened: a tree that points back at itself ends.
    seen: std::collections::HashSet<u64>,
}

impl Walk<'_> {
    fn dir(&mut self, extent: u64, size: u64, prefix: &str, depth: usize) {
        if depth > DEPTH || !self.seen.insert(extent) {
            return;
        }
        let data = self.src.at(extent * SECTOR, (size as usize).min(DIR_CAP));
        let mut at = 0usize;
        // A file in several extents is several records: summed.
        let mut carried = 0u64;
        while at + 34 <= data.len() && self.listing.entries.len() < MEMBER_CAP {
            let len = usize::from(data[at]);
            if len == 0 {
                // Records do not cross sectors: the rest of this one is padding.
                at = (at / SECTOR as usize + 1) * SECTOR as usize;
                continue;
            }
            let Some(rec) = data.get(at..at + len).filter(|_| len >= 34) else { break };
            at += len;
            let name_len = usize::from(rec[32]);
            let Some(raw) = rec.get(33..33 + name_len) else { continue };
            if raw == [0] || raw == [1] {
                continue;
            }
            let (extent, size, flags) = (le(rec, 2, 4).unwrap_or(0), le(rec, 10, 4).unwrap_or(0), rec[25]);
            if flags & 0x80 != 0 {
                carried += size;
                continue;
            }
            let size = size + std::mem::take(&mut carried);
            let mut rock = Rock::default();
            if self.names == Names::Rock {
                let system_use = 33 + name_len + usize::from(name_len.is_multiple_of(2));
                rock_ridge(self.src, rec.get(system_use..).unwrap_or_default().to_vec(), &mut rock);
            }
            if rock.moved {
                continue;
            }
            let name = match (self.names, rock.name.is_empty()) {
                (Names::Joliet, _) => found::utf16be(raw),
                (Names::Rock, false) => rock.name,
                _ => String::from_utf8_lossy(raw).into_owned(),
            };
            // A version (`;1`) and a lone trailing dot are the format's, not the name's.
            let name = name.split(';').next().unwrap_or("").to_string();
            let name = if self.names == Names::Rock { name } else { name.trim_end_matches('.').to_string() };
            let is_dir = flags & 2 != 0;
            let full = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            let attributes: Vec<&str> = [(1, "hidden"), (4, "associated")]
                .iter()
                .filter(|(bit, _)| flags & bit != 0)
                .map(|(_, s)| *s)
                .collect();
            found::add(
                &mut self.listing,
                Item {
                    name: full.clone(),
                    size,
                    packed: if is_dir { 0 } else { size },
                    method: "stored".into(),
                    dir: is_dir,
                    link: rock.link,
                    time: if rock.time.is_empty() { short_date(&rec[18..25]) } else { rock.time },
                    mode: rock.mode.map(found::mode).unwrap_or_default(),
                    owner: rock.owner,
                    extra: attributes.join(", "),
                    ..Item::default()
                },
            );
            if is_dir {
                self.dir(extent, size, &full, depth + 1);
            }
        }
    }
}

fn iso(src: &Src) -> Result<Found, String> {
    let mut found = Found::default();
    let (mut primary, mut joliet, mut boot, mut udf) = (None, None, None, false);
    // The descriptors start at sector 16 and end with a terminator; a
    // UDF bridge's own markers follow them.
    for sector in 16..64u64 {
        let d = src.at(sector * SECTOR, SECTOR as usize);
        match (d.first(), d.get(1..6)) {
            (Some(1), Some(b"CD001")) if primary.is_none() => primary = Some(d),
            (Some(2), Some(b"CD001")) if matches!(d.get(88..91), Some(b"%/@" | b"%/C" | b"%/E")) => joliet = Some(d),
            (Some(0), Some(b"CD001")) if d[7..].starts_with(b"EL TORITO SPECIFICATION") => boot = le(&d, 71, 4),
            (_, Some(b"NSR02" | b"NSR03" | b"BEA01")) => udf = true,
            (None, _) => break,
            _ => {}
        }
    }
    let pvd = primary.ok_or("not an ISO 9660 image: its volume descriptor is missing")?;
    let label = field(&pvd, 40, 32);
    if !label.is_empty() {
        found.both("label", label);
    }
    found.kv("volume size", util::size(le(&pvd, 80, 4).unwrap_or(0) * le(&pvd, 128, 2).unwrap_or(2048)));
    for (name, at, len) in [
        ("system", 8, 32),
        ("volume set", 190, 128),
        ("publisher", 318, 128),
        ("prepared by", 446, 128),
        ("application", 574, 128),
    ] {
        found.kv_some(name, field(&pvd, at, len));
    }
    found.kv_some("created", long_date(&pvd, 813));
    found.kv_some("modified", long_date(&pvd, 830));
    if let Some(catalog) = boot {
        found.kv("bootable", el_torito(&src.at(catalog * SECTOR, SECTOR as usize)));
    }
    // The tree to walk: Rock Ridge's when the root record carries it
    // (real names, modes, links), else Joliet's, else the plain one.
    let root_of = |d: &[u8]| (le(d, 158, 4).unwrap_or(0), le(d, 166, 4).unwrap_or(0));
    let (extent, size) = root_of(&pvd);
    let first = src.at(extent * SECTOR, SECTOR as usize);
    let rock = first.first().is_some_and(|len| {
        let use_at = 34 + usize::from(first.get(32).copied().unwrap_or(1).is_multiple_of(2));
        rock_ridge(
            src,
            first.get(use_at.min(first.len())..usize::from(*len).min(first.len())).unwrap_or_default().to_vec(),
            &mut Rock::default(),
        )
    });
    let (names, (extent, size)) = match (&joliet, rock) {
        (_, true) => (Names::Rock, (extent, size)),
        (Some(j), false) => (Names::Joliet, root_of(j)),
        (None, false) => (Names::Plain, (extent, size)),
    };
    let extensions: Vec<&str> = [(rock, "Rock Ridge"), (joliet.is_some(), "Joliet"), (udf, "UDF bridge")]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| *name)
        .collect();
    found.kv(
        "extensions",
        if extensions.is_empty() { "none (plain ISO 9660 names)".to_string() } else { extensions.join(", ") },
    );
    let mut walk = Walk { src, names, listing: Listing::default(), seen: Default::default() };
    walk.dir(extent, size, "", 0);
    if walk.listing.entries.len() >= MEMBER_CAP {
        found.note(format!("the walk stopped at {MEMBER_CAP} files: the image holds more"));
    }
    found.shape = Shape::List(walk.listing, None);
    Ok(found)
}

/// An El Torito boot catalog: which platforms it boots, and how.
fn el_torito(catalog: &[u8]) -> String {
    let platform = |id: u8| match id {
        0 => "BIOS (x86)",
        1 => "PowerPC",
        2 => "Mac",
        0xef => "UEFI",
        _ => "another platform",
    };
    let mut ways = Vec::new();
    // A validation entry, the default entry, then section headers each
    // followed by their entries — 32 bytes apiece.
    let mut current = catalog.get(1).copied().unwrap_or(0);
    for e in catalog.as_chunks::<32>().0.iter().skip(1).take(63) {
        match e[0] {
            0x88 => {
                let media = ["no emulation", "1.2 MB floppy", "1.44 MB floppy", "2.88 MB floppy", "hard disk"];
                ways.push(format!(
                    "{} ({})",
                    platform(current),
                    media.get(usize::from(e[1] & 15)).copied().unwrap_or("emulated")
                ));
            }
            0x90 | 0x91 => current = e[1],
            0 if e.iter().all(|b| *b == 0) => break,
            _ => {}
        }
    }
    ways.dedup();
    if ways.is_empty() { "El Torito catalog, no bootable entry".into() } else { format!("yes — {}", ways.join(", ")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::Back;

    const S: usize = SECTOR as usize;

    /// A directory record: where its data is, its flags, its name and
    /// its system-use bytes.
    fn record(extent: u32, size: u32, flags: u8, name: &[u8], system_use: &[u8]) -> Vec<u8> {
        let pad = usize::from(name.len().is_multiple_of(2));
        let mut r = vec![0u8; 33];
        r[2..6].copy_from_slice(&extent.to_le_bytes());
        r[10..14].copy_from_slice(&size.to_le_bytes());
        r[18..25].copy_from_slice(&[125, 4, 15, 9, 33, 0, 0]);
        r[25] = flags;
        r[32] = name.len() as u8;
        r.extend_from_slice(name);
        r.resize(33 + name.len() + pad, 0);
        r.extend_from_slice(system_use);
        r[0] = r.len() as u8;
        r
    }

    fn image(root: &[Vec<u8>], joliet_root: Option<&[Vec<u8>]>) -> Vec<u8> {
        let mut img = vec![0u8; 24 * S];
        let descriptor = |img: &mut Vec<u8>, sector: usize, kind: u8, root_at: u32| {
            let d = sector * S;
            img[d] = kind;
            img[d + 1..d + 6].copy_from_slice(b"CD001");
            img[d + 40..d + 46].copy_from_slice(b"MYDISC");
            img[d + 80..d + 84].copy_from_slice(&24u32.to_le_bytes());
            img[d + 128..d + 130].copy_from_slice(&2048u16.to_le_bytes());
            img[d + 813..d + 829].copy_from_slice(b"2025041509330000");
            let r = record(root_at, S as u32, 2, &[0], &[]);
            img[d + 156..d + 156 + r.len()].copy_from_slice(&r);
        };
        descriptor(&mut img, 16, 1, 20);
        img[17 * S] = 0;
        img[17 * S + 1..17 * S + 6].copy_from_slice(b"CD001");
        img[17 * S + 7..17 * S + 30].copy_from_slice(b"EL TORITO SPECIFICATION");
        img[17 * S + 71..17 * S + 75].copy_from_slice(&19u32.to_le_bytes());
        if joliet_root.is_some() {
            descriptor(&mut img, 18, 2, 21);
            img[18 * S + 88..18 * S + 91].copy_from_slice(b"%/E");
        }
        // The boot catalog: validation (x86), a bootable default entry,
        // an EFI section and its entry.
        let c = 19 * S;
        img[c] = 1;
        img[c + 32] = 0x88;
        img[c + 64..c + 66].copy_from_slice(&[0x91, 0xef]);
        img[c + 96] = 0x88;
        for (sector, records) in [(20, Some(root)), (21, joliet_root)] {
            let mut at = sector * S;
            for r in records.into_iter().flatten() {
                img[at..at + r.len()].copy_from_slice(r);
                at += r.len();
            }
        }
        img
    }

    fn open(img: Vec<u8>) -> Found {
        let back = Back::Mem(img);
        read("iso", &Src::of(&back, "a.iso")).unwrap().unwrap()
    }

    #[test]
    fn an_iso_lists_its_tree_and_says_what_the_volume_is() {
        let root = [
            record(20, S as u32, 2, &[0], &[]),
            record(20, S as u32, 2, &[1], &[]),
            record(22, 5, 0, b"HELLO.TXT;1", &[]),
            record(23, S as u32, 2, b"DOCS", &[]),
        ];
        let mut img = image(&root, None);
        let sub = record(22, 300, 0, b"A.;1", &[]);
        img[23 * S..23 * S + sub.len()].copy_from_slice(&sub);
        let f = open(img);
        let l = f.listing().unwrap();
        let e = &l.entries;
        assert_eq!((e[0].name.as_str(), e[0].size, e[0].note.as_str()), ("HELLO.TXT", 5, "2025-04-15 09:33:00"));
        assert_eq!((e[1].name.as_str(), e[1].method.as_str()), ("DOCS", "folder"));
        assert_eq!((e[2].name.as_str(), e[2].size, l.members), ("DOCS/A", 300, 3));
        let meta = |k: &str| f.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("");
        assert_eq!((meta("label"), meta("volume size"), meta("created")), ("MYDISC", "48.0 KB", "2025-04-15 09:33:00"));
        assert_eq!(meta("bootable"), "yes — BIOS (x86) (no emulation), UEFI (no emulation)");
        assert_eq!(meta("extensions"), "none (plain ISO 9660 names)");
    }

    /// Rock Ridge gives the real name, the mode, the owner and a link's
    /// target; without it, Joliet gives the long Unicode name.
    #[test]
    fn rock_ridge_and_joliet_give_the_real_names() {
        let px = |mode: u32| {
            let mut e = b"PX\x24\x01".to_vec();
            for v in [mode, 1, 1000, 100] {
                e.extend_from_slice(&v.to_le_bytes());
                e.extend_from_slice(&v.to_be_bytes());
            }
            e
        };
        let nm = |name: &str| [b"NM".as_slice(), &[5 + name.len() as u8, 1, 0], name.as_bytes()].concat();
        let sl = b"SL\x0f\x01\x00\x04\x00\x00\x06target".to_vec();
        let root = [
            record(20, S as u32, 2, &[0], &[b"SP\x07\x01\xbe\xef\x00".to_vec(), px(0o040755)].concat()),
            record(22, 5, 0, b"READ_ME.TXT;1", &[px(0o100644), nm("Read me, please.txt")].concat()),
            record(22, 0, 0, b"LINK.;1", &[px(0o120777), nm("link"), sl].concat()),
        ];
        let wide: Vec<u8> = "Ünïcode name.txt".encode_utf16().flat_map(u16::to_be_bytes).collect();
        let joliet = [record(21, S as u32, 2, &[0], &[]), record(22, 5, 0, &wide, &[])];
        let f = open(image(&root, Some(&joliet)));
        let e = &f.listing().unwrap().entries;
        assert_eq!(
            (e[0].name.as_str(), e[0].note.as_str()),
            ("Read me, please.txt", "2025-04-15 09:33:00 · -rw-r--r-- · 1000/100")
        );
        assert_eq!((e[1].name.as_str(), e[1].method.as_str()), ("link", "link → ../target"));
        assert!(f.meta.iter().any(|(k, v)| k == "extensions" && v == "Rock Ridge, Joliet"));
        let f =
            open(image(&[record(20, S as u32, 2, &[0], &[]), record(22, 5, 0, b"UNICOD~1.TXT;1", &[])], Some(&joliet)));
        assert_eq!(f.listing().unwrap().entries[0].name, "Ünïcode name.txt");
    }

    /// A folder that names itself as its child, a cut, a lie: the walk
    /// ends, never loops and never panics.
    #[test]
    fn a_hostile_iso_is_never_a_panic() {
        let root = [
            record(20, S as u32, 2, &[0], &[]),
            record(20, S as u32, 2, b"LOOP", &[]),
            record(22, u32::MAX, 0, b"BIG;1", &[]),
        ];
        let img = image(&root, None);
        let f = open(img.clone());
        assert_eq!(f.listing().unwrap().members, 2);
        for cut in (16 * S..img.len()).step_by(211) {
            let back = Back::Mem(img[..cut].to_vec());
            _ = read("iso", &Src::of(&back, "a.iso")).unwrap();
        }
        for i in (16 * S..21 * S).step_by(7) {
            let mut lying = img.clone();
            lying[i] = 0xff;
            let back = Back::Mem(lying);
            _ = read("iso", &Src::of(&back, "a.iso")).unwrap();
        }
    }
}
