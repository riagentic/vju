//! Amstrad CPC: a disk image's tracks and AMSDOS directory, and a
//! snapshot's header.

use crate::game::{Src, ascii, get, le};
use crate::schema::{Body, Doc};
use crate::sig::Hit;
use crate::util;

pub(super) fn is_dsk(b: &[u8]) -> bool {
    b.starts_with(b"MV - CPC") || b.starts_with(b"EXTENDED CPC DSK File")
}

pub(super) fn magic(b: &[u8]) -> Option<Hit> {
    if is_dsk(b) && b.len() >= 256 {
        Some(("dsk", "CPC disk image header"))
    } else if b.starts_with(b"MV - SNA") && b.len() >= 256 {
        Some(("sna", "CPC snapshot header"))
    } else {
        None
    }
}

/// Where a track's block starts in the file, and how long it is.
fn track_at(b: &[u8], index: usize) -> Option<(usize, usize)> {
    if b.starts_with(b"EXTENDED") {
        // One size byte per track (in 256s); a zero is a track not kept.
        let sizes = get(b, 0x34, index + 1)?;
        let before: usize = sizes[..index].iter().map(|s| usize::from(*s) * 256).sum();
        Some((0x100 + before, usize::from(sizes[index]) * 256))
    } else {
        let size = le(b, 0x32, 2)? as usize;
        Some((0x100 + index * size, size))
    }
}

/// A sector of a track by its id, as the track's own list places it.
fn sector(b: &[u8], track: (usize, usize), id: u8) -> Option<&[u8]> {
    let t = get(b, track.0, track.1.max(0x100))?;
    if !t.starts_with(b"Track-Info") {
        return None;
    }
    let (count, extended) = (usize::from(t[0x15]), b.starts_with(b"EXTENDED"));
    let mut at = 0x100;
    for i in 0..count.min(29) {
        let info = get(t, 0x18 + i * 8, 8)?;
        // The size code is a power of two of 128; the extended kind says the bytes kept.
        let len = if extended { le(info, 6, 2)? as usize } else { 128usize << (info[3] & 7) };
        if info[2] == id {
            return get(t, at, len);
        }
        at += len;
    }
    None
}

pub(super) fn dsk(src: &Src, doc: Doc) -> Doc {
    let b = &src.head[..];
    let Some(h) = get(b, 0, 256) else {
        return src.bytes_view(doc.note("shorter than a disk image's header"));
    };
    let extended = b.starts_with(b"EXTENDED");
    let (tracks, sides) = (usize::from(h[0x30]), usize::from(h[0x31]).max(1));
    let mut doc = doc
        .meta("system", "Amstrad CPC (also ZX Spectrum +3 and PCW)")
        .meta("image", if extended { "extended (tracks of their own sizes)" } else { "standard" })
        .meta("tracks", tracks.to_string())
        .meta("sides", sides.to_string());
    let creator = ascii(&h[0x22..0x30]);
    if !creator.is_empty() {
        doc = doc.meta("written by", creator);
    }
    let first = track_at(b, 0).and_then(|t| get(b, t.0, 0x100).map(|info| (t, info)));
    let mut lead = vec![
        "Disk image".to_string(),
        "Amstrad CPC".to_string(),
        format!("{tracks} tracks, {}", util::counted(sides, "side", "sides")),
    ];
    let Some((_, info)) = first.filter(|(_, i)| i.starts_with(b"Track-Info")) else {
        return doc
            .summary(lead.join(" · "))
            .note("its first track's block is missing: the disk's format is not known")
            .body(Body::None);
    };
    doc = doc
        .meta("sectors a track", info[0x15].to_string())
        .meta("sector size", format!("{} B", 128u32 << (info[0x14] & 7)));
    // The lowest sector id says how the disk is laid out.
    let low =
        (0..usize::from(info[0x15]).min(29)).filter_map(|i| info.get(0x18 + i * 8 + 2)).min().copied().unwrap_or(0);
    let (format, dir_track) = match low & 0xc0 {
        0xc0 => ("AMSDOS data", Some(0)),
        0x40 => ("AMSDOS system (two reserved tracks)", Some(2)),
        _ => ("IBM, PCW or +3 layout", None),
    };
    doc = doc.meta("format", format);
    let Some(dir_track) = dir_track else {
        return doc.summary(lead.join(" · ")).note("not an AMSDOS layout: its directory is not read").body(Body::None);
    };
    // The directory: 64 entries of 32 bytes in the track's first four sectors.
    // user, name, bytes, read-only, hidden.
    type File = (u8, String, u64, bool, bool);
    let (mut files, mut cut): (Vec<File>, bool) = (Vec::new(), false);
    for s in 0..4u8 {
        let Some(data) = track_at(b, dir_track * sides).and_then(|t| sector(b, t, (low & 0xc0) + 1 + s)) else {
            cut = true;
            break;
        };
        for e in data.as_chunks::<32>().0 {
            let (user, name) = (e[0], &e[1..12]);
            if user > 15 || !name.iter().all(|c| (0x20..0x7f).contains(&(c & 0x7f))) {
                continue;
            }
            let text = |f: &[u8]| f.iter().map(|c| char::from(c & 0x7f)).collect::<String>().trim().to_string();
            let full = format!("{}.{}", text(&name[..8]), text(&name[8..]));
            let bytes = u64::from(e[15]) * 128;
            match files.iter_mut().find(|f| f.0 == user && f.1 == full) {
                Some(f) => f.2 += bytes,
                None => files.push((user, full, bytes, name[8] & 0x80 != 0, name[9] & 0x80 != 0)),
            }
        }
    }
    if cut {
        doc = doc.note("a directory sector is missing from the image: the listing may be short");
    }
    files.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let rows: Vec<Vec<String>> = files
        .iter()
        .map(|(user, name, bytes, ro, hidden)| {
            let flags = [(*ro, "read-only"), (*hidden, "hidden")]
                .iter()
                .filter(|f| f.0)
                .map(|f| f.1)
                .collect::<Vec<_>>()
                .join(", ");
            vec![name.clone(), user.to_string(), bytes.to_string(), flags]
        })
        .collect();
    lead.push(util::counted(rows.len(), "file", "files"));
    let doc = doc
        .meta("files", rows.len().to_string())
        .note("a file's size is its records' (128 bytes each): its true end lies in its own header");
    doc.summary(lead.join(" · ")).body(super::rows_or_none(&["name", "user", "bytes", "flags"], rows))
}

pub(super) fn sna(src: &Src) -> Doc {
    let (b, doc) = (&src.head[..], src.doc("sna"));
    let Some(h) = get(b, 0, 256) else {
        return src.bytes_view(doc.note("shorter than a snapshot's header"));
    };
    let version = h[0x10];
    let memory = le(h, 0x6b, 2).unwrap_or(0);
    let mut doc = doc
        .meta("system", "Amstrad CPC")
        .meta("snapshot version", version.to_string())
        .meta("memory", format!("{memory} KB"));
    let mut lead = vec!["Snapshot".to_string(), "Amstrad CPC".to_string()];
    if version >= 2 {
        let machine = ["CPC 464", "CPC 664", "CPC 6128", "unknown", "6128 Plus", "464 Plus", "GX4000"]
            .get(usize::from(h[0x6d]))
            .copied()
            .unwrap_or("unknown");
        doc = doc.meta("machine", machine);
        lead.push(machine.to_string());
    }
    doc = doc
        .meta("pc", super::addr(le(h, 0x23, 2).unwrap_or(0)))
        .meta("sp", super::addr(le(h, 0x21, 2).unwrap_or(0)))
        .meta("screen mode", (h[0x40] & 3).to_string());
    lead.push(format!("{memory} KB"));
    doc.summary(lead.join(" · "))
        .note("the screen is not drawn: its place and palette depend on the display chip's state")
        .body(Body::None)
}

#[cfg(test)]
mod tests {
    use super::super::tests::cuts;
    use crate::game::probe::{meta, view};
    use crate::schema::Body;

    /// A one-sided data-format disk: each track 9 sectors of 512 bytes,
    /// ids from 0xC1, written in an order of its own.
    fn disk(extended: bool) -> Vec<u8> {
        let track_size = 0x100 + 9 * 512;
        let mut b = vec![0u8; 256];
        let sig: &[u8] = if extended {
            b"EXTENDED CPC DSK File\r\nDisk-Info\r\n"
        } else {
            b"MV - CPCEMU Disk-File\r\nDisk-Info\r\n"
        };
        b[..sig.len()].copy_from_slice(sig);
        b[0x22..0x29].copy_from_slice(b"testgen");
        (b[0x30], b[0x31]) = (2, 1);
        if extended {
            b[0x34] = (track_size / 256) as u8;
            b[0x35] = (track_size / 256) as u8;
        } else {
            b[0x32..0x34].copy_from_slice(&(track_size as u16).to_le_bytes());
        }
        let order = [0xc1u8, 0xc6, 0xc2, 0xc7, 0xc3, 0xc8, 0xc4, 0xc9, 0xc5];
        for t in 0..2u8 {
            let mut track = vec![0xe5u8; track_size];
            track[..0x100].fill(0);
            track[..12].copy_from_slice(b"Track-Info\r\n");
            (track[0x10], track[0x14], track[0x15]) = (t, 2, 9);
            for (i, id) in order.iter().enumerate() {
                track[0x18 + i * 8..][..4].copy_from_slice(&[t, 0, *id, 2]);
                track[0x18 + i * 8 + 6..][..2].copy_from_slice(&512u16.to_le_bytes());
            }
            if t == 0 {
                // The directory's first sector is the first in the list; a
                // file of two extents, and a hidden one, lie in it.
                let dir = &mut track[0x100..0x100 + 512];
                let mut entry = |i: usize, name: &[u8; 11], extent: u8, records: u8| {
                    dir[i * 32] = 0;
                    dir[i * 32 + 1..i * 32 + 12].copy_from_slice(name);
                    dir[i * 32 + 12] = extent;
                    dir[i * 32 + 15] = records;
                };
                entry(0, b"GAME    BAS", 0, 0x80);
                entry(1, b"GAME    BAS", 1, 3);
                entry(2, b"LOADER  B\xc9N", 0, 10);
            }
            b.extend(track);
        }
        b
    }

    #[test]
    fn a_cpc_disk_lists_its_amsdos_directory() {
        for extended in [false, true] {
            let d = disk(extended);
            let (id, doc) = view("a.dsk", &d);
            assert_eq!(id, "dsk");
            assert_eq!(doc.summary, "Disk image · Amstrad CPC · 2 tracks, 1 side · 2 files");
            assert_eq!((meta(&doc, "format"), meta(&doc, "written by")), ("AMSDOS data".into(), "testgen".into()));
            let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
            assert_eq!(rows[0], ["GAME.BAS", "0", "16768", ""]);
            assert_eq!(rows[1], ["LOADER.BIN", "0", "1280", "hidden"]);
            assert_eq!(view("a.bin", &d).0, "dsk");
            cuts("a.dsk", &d);
        }
    }

    #[test]
    fn a_cpc_snapshot_says_its_machine() {
        let mut s = vec![0u8; 0x100 + 64 * 1024];
        s[..8].copy_from_slice(b"MV - SNA");
        (s[0x10], s[0x40], s[0x6b], s[0x6d]) = (2, 1, 64, 2);
        s[0x23..0x25].copy_from_slice(&0x4000u16.to_le_bytes());
        let (id, doc) = view("a.sna", &s);
        assert_eq!(id, "sna");
        assert_eq!(doc.summary, "Snapshot · Amstrad CPC · CPC 6128 · 64 KB");
        assert_eq!((meta(&doc, "pc"), meta(&doc, "screen mode")), ("$4000".into(), "1".into()));
    }
}
