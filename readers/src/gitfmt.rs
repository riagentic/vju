//! What Git keeps under `.git`: a loose object (a commit, a tree, a
//! blob or a tag, behind zlib), a pack and its index, and the staging
//! index. Each is read from its own bytes, bounded: a pack's objects are
//! walked from its start, never resolved through their deltas.

use crate::binkit::{LIST, Out, READ_CAP, Src, be, hex, text, unix_time};
use crate::schema::{Body, ROW_CAP};
use crate::sig::Hit;
use crate::util;

/// The most a loose object or one pack object is inflated to.
const INFLATE: usize = 4 << 20;

/// The most of a pack that is walked for its first objects.
const WALK: u64 = 8 << 20;

/// Inflate the zlib stream at the start of `b`: at most `cap` bytes of
/// it, and how many input bytes the whole stream took (`None` when the
/// input ends before the stream does).
pub(crate) fn inflate(b: &[u8], cap: usize) -> Option<(Vec<u8>, Option<usize>)> {
    use flate2::{Decompress, FlushDecompress, Status};
    let mut z = Decompress::new(true);
    let (mut out, mut scratch) = (Vec::new(), vec![0u8; 32 << 10]);
    loop {
        let (before_in, before_out) = (z.total_in(), z.total_out());
        let status = z.decompress(b.get(before_in as usize..)?, &mut scratch, FlushDecompress::None).ok()?;
        let made = (z.total_out() - before_out) as usize;
        let room = cap.saturating_sub(out.len());
        out.extend_from_slice(&scratch[..made.min(room)]);
        match status {
            Status::StreamEnd => return Some((out, Some(z.total_in() as usize))),
            // No progress: the input is cut.
            _ if z.total_in() == before_in && made == 0 => return Some((out, None)),
            _ => {}
        }
    }
}

/// A loose object's header: its kind and size, and where its body starts.
fn loose(inflated: &[u8]) -> Option<(&'static str, u64, usize)> {
    let end = inflated.iter().take(32).position(|c| *c == 0)?;
    let (kind, size) = std::str::from_utf8(&inflated[..end]).ok()?.split_once(' ')?;
    let kind = ["commit", "tree", "blob", "tag"].into_iter().find(|k| *k == kind)?;
    Some((kind, size.parse().ok()?, end + 1))
}

/// By signature: the file's first bytes (up to 1 MB), when no core
/// signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(b"PACK") && matches!(be(head, 4, 4), Some(2 | 3)) {
        return Some(("gitpack", "Git pack header"));
    }
    if head.starts_with(b"\xfftOc") && be(head, 4, 4) == Some(2) {
        return Some(("gitidx", "Git pack index header"));
    }
    if head.starts_with(b"DIRC") && matches!(be(head, 4, 4), Some(2..=4)) {
        return Some(("gitindex", "Git index header"));
    }
    is_loose(head).then_some(("gitobject", "a zlib stream that opens with a Git object header"))
}

/// A zlib stream whose first bytes say `commit 213\0`.
fn is_loose(head: &[u8]) -> bool {
    let zlib = head.len() > 2 && head[0] == 0x78 && (u16::from(head[0]) << 8 | u16::from(head[1])).is_multiple_of(31);
    zlib && inflate(&head[..head.len().min(256)], 64).is_some_and(|(b, _)| loose(&b).is_some())
}

/// A closer look at what the core named `id`: a zlib stream may be a
/// loose object.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    (id == "zlib" && is_loose(head)).then_some(("gitobject", "a zlib stream that opens with a Git object header"))
}

/// The view of a file of format `id`: nothing when the id is not this
/// module's, or the bytes are not what it says.
pub fn read(id: &str, src: &Src) -> Option<Out> {
    match id {
        "gitobject" => object(src),
        "gitpack" => pack(src),
        "gitidx" => idx(src),
        "gitindex" => index(src),
        _ => None,
    }
}

/// `Name <mail> 1796376600 +0100` as who, and when.
fn who(line: &str) -> (String, String) {
    let mut parts = line.rsplitn(3, ' ');
    let (zone, secs, name) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(line));
    let when = secs.parse().ok().and_then(unix_time).map(|t| format!("{t} (written at {zone})")).unwrap_or_default();
    (name.to_string(), when)
}

/// A commit's or a tag's headers into `o`; what is left is its message.
fn headers<'a>(body: &'a str, o: &mut Out) -> &'a str {
    let (head, message) = body.split_once("\n\n").unwrap_or((body, ""));
    let mut parents = 0;
    for line in head.lines() {
        let Some((key, value)) = line.split_once(' ') else { continue };
        match key {
            "tree" | "tag" => o.kv(key, value),
            // A tag's own words for what it names.
            "object" => o.kv("tagged object", value),
            "type" => o.kv("tagged kind", value),
            "parent" => {
                parents += 1;
                o.kv("parent", value);
            }
            "author" | "committer" | "tagger" => {
                let (name, when) = who(value);
                o.kv(key, name);
                if !when.is_empty() {
                    o.kv(&format!("{key} date"), when);
                }
            }
            "gpgsig" | "gpgsig-sha256" => o.kv("signature", "signed (not verified here)"),
            "encoding" => o.kv("encoding", value),
            _ => {}
        }
    }
    if parents > 1 {
        o.lead(format!("merge of {parents}"));
    }
    message
}

/// A tree's entries: `mode name\0` and a 20-byte id each.
fn tree_rows(mut b: &[u8]) -> (Vec<Vec<String>>, usize) {
    let (mut rows, mut total) = (Vec::new(), 0);
    while let Some(nul) = b.iter().position(|c| *c == 0) {
        let Some(id) = b.get(nul + 1..nul + 21) else { break };
        let entry = String::from_utf8_lossy(&b[..nul]).into_owned();
        let (mode, name) = entry.split_once(' ').unwrap_or(("", &entry));
        let kind = match mode {
            "40000" | "040000" => "folder",
            "100755" => "executable",
            "120000" => "symbolic link",
            "160000" => "submodule",
            _ => "file",
        };
        total += 1;
        if rows.len() < ROW_CAP {
            rows.push(vec![name.to_string(), kind.to_string(), mode.to_string(), hex(id)]);
        }
        b = &b[nul + 21..];
    }
    (rows, total)
}

/// A loose object: what it is, and its content as Git means it — a
/// commit's or a tag's headers and message, a tree's entries, a blob's
/// text.
fn object(src: &Src) -> Option<Out> {
    let (b, whole) = inflate(&src.upto(0, READ_CAP), INFLATE)?;
    let (kind, size, at) = loose(&b)?;
    let body = &b[at..];
    let mut o = Out { label: Some(format!("Git {kind}")), ..Out::default() };
    o.kv("object", kind);
    o.kv("size", util::size(size));
    if whole.is_none() || (body.len() as u64) < size {
        o.note(format!("the first {} of its {} are shown", util::size(body.len() as u64), util::size(size)));
    }
    match kind {
        "commit" | "tag" => {
            let all = String::from_utf8_lossy(body).into_owned();
            let message = headers(&all, &mut o).trim_end().to_string();
            o.lead.insert(0, message.lines().next().unwrap_or_default().to_string());
            if let Some(author) = o.get("author").or(o.get("tagger")) {
                o.lead(author.to_string());
            }
            o.body = Some(Body::Text { lines: message.lines().count(), text: message, lang: None, mono: false });
        }
        "tree" => {
            let (rows, total) = tree_rows(body);
            o.lead(util::counted(total, "entry", "entries"));
            o.table(&["name", "kind", "mode", "id"], rows, total);
        }
        _ => match std::str::from_utf8(body) {
            Ok(t) if !t.contains('\0') => {
                o.lead(util::size(size));
                o.kv("content", "text");
                o.body = Some(Body::Text { lines: t.lines().count(), text: t.to_string(), lang: None, mono: true });
            }
            _ => {
                o.lead(util::size(size));
                o.kv("content", "binary");
                let lines = util::hexdump(&body[..body.len().min(4096)], 0, 256);
                o.body = Some(Body::Hex { lines, start: 0, total: size });
            }
        },
    }
    Some(o)
}

/// A pack: its version and object count, its own checksum, and its
/// first objects walked — each one's kind and sizes, a commit's subject
/// and author — as far as a bounded walk gets.
fn pack(src: &Src) -> Option<Out> {
    let head = src.at(0, 12)?;
    let (version, count) = (be(&head, 4, 4)?, be(&head, 8, 4)?);
    let mut o = Out::default();
    o.both("objects", util::counted(count as usize, "object", "objects"));
    o.kv("pack version", version.to_string());
    if src.size() >= 32 {
        o.kv("checksum", format!("{} (its name: pack-….pack)", hex(&src.tail(20))));
    }
    let (mut at, mut rows, mut kinds) = (12u64, Vec::new(), [0usize; 8]);
    let window = src.upto(0, WALK as usize);
    for _ in 0..count.min(ROW_CAP as u64) {
        let start = at as usize;
        // The header: a kind in three bits, then the size seven bits a byte.
        let Some(&first) = window.get(start) else { break };
        let (kind, mut size, mut shift, mut p, mut c) = ((first >> 4) & 7, u64::from(first & 15), 4, start + 1, first);
        while c & 0x80 != 0 && shift < 60 {
            let Some(&next) = window.get(p) else { break };
            c = next;
            size |= u64::from(c & 0x7f) << shift;
            shift += 7;
            p += 1;
        }
        // A delta names its base first: an offset back, or an object id.
        let mut base = String::new();
        match kind {
            6 => {
                while window.get(p).is_some_and(|c| c & 0x80 != 0) {
                    p += 1;
                }
                p += 1;
                base = "a delta on an earlier object".into();
            }
            7 => {
                base = format!("a delta on {}", hex(window.get(p..p + 20).unwrap_or_default()));
                p += 20;
            }
            _ => {}
        }
        let Some((body, Some(used))) =
            window.get(p..).and_then(|b| inflate(b, if matches!(kind, 1 | 4) { 4096 } else { 0 }))
        else {
            break;
        };
        let name = ["", "commit", "tree", "blob", "tag", "", "delta", "delta"][kind as usize];
        if name.is_empty() {
            break;
        }
        kinds[kind as usize] += 1;
        let about = match kind {
            1 | 4 => {
                let text = String::from_utf8_lossy(&body).into_owned();
                let mut quiet = Out::default();
                let subject = headers(&text, &mut quiet).lines().next().unwrap_or_default().to_string();
                let by = quiet.get("author").or(quiet.get("tagger")).unwrap_or_default();
                format!("{subject} — {by}")
            }
            _ => base,
        };
        rows.push(vec![
            format!("0x{start:x}"),
            name.to_string(),
            util::size(size),
            util::size((p + used - start) as u64),
            about,
        ]);
        at = (p + used) as u64;
    }
    let walked = rows.len();
    let said: Vec<String> = [(kinds[1], "commit", "commits"), (kinds[2], "tree", "trees"), (kinds[3], "blob", "blobs")]
        .into_iter()
        .chain([(kinds[4], "tag", "tags"), (kinds[6] + kinds[7], "delta", "deltas")])
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, many)| util::counted(n, one, many))
        .collect();
    if (walked as u64) < count {
        o.kv("objects walked", format!("the first {walked}: {}", said.join(", ")));
        o.note(format!(
            "the first {walked} of {count} objects are listed: the rest lie past the first {}",
            util::size(at)
        ));
    } else {
        o.kv("holds", said.join(", "));
    }
    o.table(&["offset", "kind", "size", "packed", "about"], rows, count as usize);
    Some(o)
}

/// A pack index (version 2): how many objects its pack holds, which
/// pack that is, and the objects' ids with where each starts.
fn idx(src: &Src) -> Option<Out> {
    let fan = src.at(8, 1024)?;
    let count = be(&fan, 1020, 4)?;
    let mut o = Out::default();
    o.both("objects", util::counted(count as usize, "object", "objects"));
    o.kv("index version", "2");
    let tail = src.tail(40);
    if tail.len() == 40 && src.size() >= 1032 + count * 28 + 40 {
        o.kv("pack", format!("pack-{}.pack", hex(&tail[..20])));
    } else {
        o.note("the index is shorter than its object count says: it is cut");
    }
    let shown = (count as usize).min(LIST * 10);
    let ids = src.upto(1032, shown * 20);
    let offsets = src.upto(1032 + count * 24, shown * 4);
    let rows: Vec<Vec<String>> = ids
        .as_chunks::<20>()
        .0
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let off = be(&offsets, i * 4, 4).unwrap_or(0);
            // The top bit sends a large offset to the 64-bit table.
            vec![hex(id), if off >> 31 != 0 { "past 2 GB".into() } else { format!("0x{off:x}") }]
        })
        .collect();
    o.table(&["id", "offset in the pack"], rows, count as usize);
    Some(o)
}

/// The staging index: every path Git tracks, with its mode, size, time
/// and blob id, and the extensions the index carries.
fn index(src: &Src) -> Option<Out> {
    let b = src.upto(0, READ_CAP);
    let (version, count) = (be(&b, 4, 4)?, be(&b, 8, 4)?);
    let mut o = Out::default();
    o.both("entries", util::counted(count as usize, "tracked file", "tracked files"));
    o.kv("index version", version.to_string());
    let (mut at, mut rows, mut path, mut staged) = (12usize, Vec::new(), String::new(), 0usize);
    let mut read_all = true;
    for _ in 0..count {
        let Some(e) = b.get(at..at + 62) else {
            read_all = false;
            break;
        };
        let n = |off: usize, len: usize| be(e, off, len).unwrap_or(0);
        let (mtime, mode, size, flags) = (n(8, 4), n(24, 4), n(36, 4), n(60, 2));
        let mut p = at + 62 + if flags & 0x4000 != 0 && version >= 3 { 2 } else { 0 };
        if version == 4 {
            // The path drops some of the last one's end, then adds its own.
            let (mut strip, mut more) = (0usize, true);
            while more {
                let Some(&c) = b.get(p) else { break };
                strip = (strip << 7 | usize::from(c & 0x7f)).saturating_add(usize::from(strip != 0 || c & 0x80 != 0));
                more = c & 0x80 != 0;
                p += 1;
            }
            let Some(end) = b.get(p..).and_then(|r| r.iter().position(|c| *c == 0)) else { break };
            let keep = path.len().saturating_sub(strip);
            path = format!("{}{}", path.get(..keep).unwrap_or_default(), String::from_utf8_lossy(&b[p..p + end]));
            at = p + end + 1;
        } else {
            let Some(end) = b.get(p..).and_then(|r| r.iter().position(|c| *c == 0)) else { break };
            path = String::from_utf8_lossy(&b[p..p + end]).into_owned();
            // An entry ends on a multiple of eight, with at least one NUL.
            at += (p + end - at + 8) & !7;
        }
        let stage = flags >> 12 & 3;
        staged += usize::from(stage != 0);
        if rows.len() < ROW_CAP {
            let kind = match mode >> 12 {
                0o12 => "symbolic link",
                0o16 => "submodule",
                _ if mode & 0o111 != 0 => "executable",
                _ => "file",
            };
            let stage = ["", "base", "ours", "theirs"][stage as usize];
            rows.push(vec![
                path.clone(),
                kind.into(),
                util::size(size),
                unix_time(mtime).unwrap_or_default(),
                hex(&e[40..48]),
                stage.into(),
            ]);
        }
    }
    if staged > 0 {
        o.both("conflicts", format!("{staged} entries in a merge conflict"));
    }
    // Extensions: a four-letter name and a size, up to the closing hash.
    let mut names = Vec::new();
    while read_all && at + 8 <= b.len().saturating_sub(20) && names.len() < 16 {
        let (name, len) = (text(&b[at..at + 4]), be(&b, at + 4, 4).unwrap_or(0) as usize);
        if !name.bytes().all(|c| c.is_ascii_alphabetic()) || name.len() != 4 {
            break;
        }
        let said = match name.as_str() {
            "TREE" => "cached trees",
            "REUC" => "resolved conflicts",
            "UNTR" => "untracked cache",
            "FSMN" => "file system monitor",
            "EOIE" => "end of entries",
            "IEOT" => "entry offsets",
            "link" => "split index",
            "sdir" => "sparse directories",
            _ => "extension",
        };
        names.push((name, format!("{said}, {}", util::size(len as u64))));
        at = at.saturating_add(8 + len);
    }
    if !names.is_empty() {
        o.kv("extensions", names.iter().map(|(n, s)| format!("{n} ({s})")).collect::<Vec<_>>().join(", "));
    }
    if !read_all {
        o.note(format!(
            "the index is longer than the {} read: its first entries are listed",
            util::size(b.len() as u64)
        ));
    }
    o.table(&["path", "kind", "size", "modified", "blob", "stage"], rows, count as usize);
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn deflate(b: &[u8]) -> Vec<u8> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(b).unwrap();
        z.finish().unwrap()
    }

    fn obj(kind: &str, body: &[u8]) -> Vec<u8> {
        deflate(&[format!("{kind} {}\0", body.len()).as_bytes(), body].concat())
    }

    const COMMIT: &str = "tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\nparent 1111111111111111111111111111111111111111\nauthor Ada <ada@example.com> 1796376600 +0100\ncommitter Ada <ada@example.com> 1796376600 +0100\n\nRead Git objects\n\nA body line.\n";

    fn rows(o: &Out) -> Vec<String> {
        match &o.body {
            Some(Body::Table { rows, .. }) => rows.iter().map(|r| r.join(" | ")).collect(),
            other => panic!("no table: {other:?}"),
        }
    }

    #[test]
    fn a_loose_object_reads_as_what_git_means_by_it() {
        let b = obj("commit", COMMIT.as_bytes());
        // The archive pack names every zlib stream first (its signatures are
        // asked before these): until it yields, the hooks say it here.
        assert_eq!(magic(&b).map(|h| h.0), Some("gitobject"));
        assert_eq!(refine("zlib", &b).map(|h| h.0), Some("gitobject"));
        let o = read("gitobject", &Src::mem(&b)).unwrap();
        assert_eq!(
            (o.label.as_deref(), o.lead.as_slice()),
            (Some("Git commit"), &["Read Git objects".to_string(), "Ada <ada@example.com>".to_string()][..])
        );
        assert_eq!(o.get("author date"), Some("2026-12-04 09:30:00 UTC (written at +0100)"));
        assert_eq!(o.get("tree"), Some("4b825dc642cb6eb9a060e54bf8d69288fbee4904"));
        assert!(matches!(&o.body, Some(Body::Text { text, .. }) if text == "Read Git objects\n\nA body line."));
        let tree = [&b"100644 a.txt\0"[..], &[0xab; 20], b"40000 src\0", &[0xcd; 20]].concat();
        let o = read("gitobject", &Src::mem(&obj("tree", &tree))).unwrap();
        assert_eq!(o.lead, ["2 entries"]);
        assert_eq!(rows(&o)[1], format!("src | folder | 40000 | {}", "cd".repeat(20)));
        let o = read("gitobject", &Src::mem(&obj("blob", b"hello\n"))).unwrap();
        assert!(matches!(&o.body, Some(Body::Text { text, .. }) if text == "hello\n"));
        // A zlib stream of anything else is no Git object.
        assert!(magic(&deflate(b"just some words")).is_none());
        for cut in 0..b.len() {
            read("gitobject", &Src::mem(&b[..cut]));
        }
    }

    #[test]
    fn a_pack_and_its_index_list_their_objects() {
        let mut b = b"PACK\0\0\0\x02\0\0\0\x03".to_vec();
        // A commit (kind 1), a blob (kind 3) and a delta on an object id.
        let header = |kind: u8, size: usize| vec![0x80 | kind << 4 | (size & 15) as u8, (size >> 4) as u8];
        b.extend(header(1, COMMIT.len()));
        b.extend(deflate(COMMIT.as_bytes()));
        b.extend([0x30 | 6]);
        b.extend(deflate(b"hello\n"));
        b.extend([0x70 | 4]);
        b.extend([0xee; 20]);
        b.extend(deflate(b"\x06\x06\x90\x06"));
        b.extend([0x99; 20]);
        assert_eq!(crate::detect::detect_name(&b, "pack-1.pack").format.id, "gitpack");
        let o = read("gitpack", &Src::mem(&b)).unwrap();
        assert_eq!(
            (o.lead.as_slice(), o.get("holds")),
            (&["3 objects".to_string()][..], Some("1 commit, 1 blob, 1 delta"))
        );
        let r = rows(&o);
        assert!(
            r[0].starts_with("0xc | commit | 221 B | ") && r[0].ends_with("Read Git objects — Ada <ada@example.com>"),
            "{r:?}"
        );
        assert!(r[1].contains("| blob | 6 B |") && r[2].ends_with(&format!("a delta on {}", "ee".repeat(20))), "{r:?}");
        assert!(o.get("checksum").unwrap().starts_with(&"99".repeat(20)));
        for cut in 0..b.len() {
            read("gitpack", &Src::mem(&b[..cut]));
        }

        let mut b = b"\xfftOc\0\0\0\x02".to_vec();
        for i in 0..256u32 {
            b.extend(u32::from(i >= 0xab).to_be_bytes());
        }
        b.extend([0xab; 20]);
        b.extend([0; 4]);
        b.extend(12u32.to_be_bytes());
        b.extend([0x99; 20]);
        b.extend([0x77; 20]);
        assert_eq!(crate::detect::detect_name(&b, "pack-1.idx").format.id, "gitidx");
        let o = read("gitidx", &Src::mem(&b)).unwrap();
        assert_eq!(o.get("pack"), Some(format!("pack-{}.pack", "99".repeat(20)).as_str()));
        assert_eq!(rows(&o), [format!("{} | 0xc", "ab".repeat(20))]);
        for cut in 0..b.len() {
            read("gitidx", &Src::mem(&b[..cut]));
        }
    }

    #[test]
    fn the_staging_index_lists_the_tracked_files() {
        let mut b = b"DIRC\0\0\0\x02\0\0\0\x02".to_vec();
        for (path, mode, size) in [("README.md", 0o100644u32, 12u32), ("bin/run", 0o100755, 40)] {
            let start = b.len();
            b.extend([0; 8]);
            b.extend(1_796_376_600u32.to_be_bytes());
            b.extend([0; 12]);
            b.extend(mode.to_be_bytes());
            b.extend([0; 8]);
            b.extend(size.to_be_bytes());
            b.extend([0xab; 20]);
            b.extend((path.len() as u16).to_be_bytes());
            b.extend(path.bytes());
            let padded = (b.len() - start + 8) & !7;
            b.resize(start + padded, 0);
        }
        b.extend(b"TREE\0\0\0\x04abcd");
        b.extend([0x55; 20]);
        assert_eq!(crate::detect::detect_name(&b, "index").format.id, "gitindex");
        let o = read("gitindex", &Src::mem(&b)).unwrap();
        assert_eq!(
            (o.lead.as_slice(), o.get("extensions")),
            (&["2 tracked files".to_string()][..], Some("TREE (cached trees, 4 B)"))
        );
        assert_eq!(
            rows(&o),
            [
                "README.md | file | 12 B | 2026-12-04 09:30:00 UTC | abababababababab | ",
                "bin/run | executable | 40 B | 2026-12-04 09:30:00 UTC | abababababababab | "
            ]
        );
        for cut in 0..b.len() {
            read("gitindex", &Src::mem(&b[..cut]));
        }
    }
}
