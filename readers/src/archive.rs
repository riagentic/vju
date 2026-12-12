//! Archives, packages and images: every member's name, size, method and
//! the rest its format keeps, with a peek inside the one that explains
//! the file (a package's manifest). This module is the family's door —
//! it opens the file, asks the reader that knows the format
//! ([`read_src`]), and turns what it found into the document.

use crate::found::{self, Back, Found, Item, Shape, Src, be, cstr};
use crate::registry::{self, Format};
use crate::schema::{Body, Doc, Listing, MEMBER_CAP, Peek, ROW_CAP};
use crate::{tar, util, zip};
use std::borrow::Cow;
use std::path::Path;

/// How deep one container may be opened inside another (a TAR in a gzip
/// in a Debian package): past it the inner one is named, not listed.
pub const DEPTH: usize = 3;

/// Read an archive, a package, a compressed stream or a disk image.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("zip").unwrap());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let doc = fmt.doc(path).meta("size", util::size(size));
    let file = std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let back = Back::File(file);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let src = Src::of(&back, &name);
    // The reader here first; the 7-Zip tool, when installed, for what it
    // could not list (a compressed directory, a method it does not carry).
    let found = match read_src(&id, &src, 0) {
        Ok(mut found) if found.ask_tool => {
            match seven_entries(path) {
                Some(listing) => {
                    found.note("listed by 7-Zip");
                    found.shape = Shape::List(listing, None);
                }
                None if found.notes.is_empty() => found.note("its members are not listed here"),
                None => {}
            }
            found
        }
        Ok(found) => found,
        Err(why) => match seven_entries(path) {
            Some(listing) => {
                let mut found = Found::list(listing);
                found.note("listed by 7-Zip");
                found
            }
            None => return Ok(unread(doc, fmt.label(), size, why)),
        },
    };
    Ok(render(doc, fmt, found, size))
}

/// A [`Found`] as the document the window draws.
fn render(mut doc: Doc, fmt: &Format, found: Found, size: u64) -> Doc {
    let label = if found.label.is_empty() { fmt.label().to_string() } else { found.label };
    let mut summary = vec![label];
    summary.extend(found.lead);
    for note in found.notes {
        doc = doc.note(note);
    }
    let facts: Vec<Vec<String>> = found.meta.iter().map(|(k, v)| vec![k.clone(), v.clone()]).collect();
    for (k, v) in found.meta {
        doc = doc.meta(k, v);
    }
    let body = match found.shape {
        Shape::List(listing, peek) => {
            // The listing stops at the member cap: an archive with a
            // million members is a listing wall like any other. The
            // totals, the count and the peek are the archive's true ones;
            // only the listing is cut, and the note says there was more.
            if listing.members > MEMBER_CAP {
                doc = doc.note(format!("more than {MEMBER_CAP} members: only the first are shown"));
            }
            // How much of its size the archive still takes: 25% is
            // packed to a quarter.
            let ratio = if listing.packed > 0 && listing.size > 0 {
                format!("{:.0}%", listing.packed as f64 / listing.size as f64 * 100.0)
            } else {
                "—".into()
            };
            doc = doc
                .meta("members", listing.members.to_string())
                .meta("unpacked", util::size(listing.size))
                .meta("packed", util::size(listing.packed))
                .meta("ratio", ratio);
            summary.push(util::counted(listing.members, "member", "members"));
            summary.push(util::size(listing.size));
            Body::Archive { entries: listing.entries, peek }
        }
        Shape::Facts if facts.is_empty() => {
            Body::unsupported(format!("{}: its header says nothing this reader knows", fmt.label()))
        }
        Shape::Facts => {
            summary.push(util::size(size));
            let total = facts.len();
            Body::Table { columns: vec!["field".into(), "value".into()], rows: facts, total, mono: false }
        }
        Shape::Table { columns, mut rows, total } => {
            rows.truncate(ROW_CAP);
            Body::Table { columns, rows, total, mono: false }
        }
        Shape::Sections(mut sections) => {
            sections.truncate(ROW_CAP);
            Body::Sections { sections }
        }
        Shape::Text(text) => {
            let lines = text.lines().count();
            Body::Text { text, lang: None, mono: true, lines }
        }
    };
    doc.summary(summary.join(" · ")).body(body)
}

/// An archive no reader here could list, and no 7-Zip to ask: what it
/// is, and why its members are not listed.
fn unread(doc: Doc, label: &str, size: u64, why: String) -> Doc {
    doc.summary(format!("{label} · {}", util::size(size)))
        .note(why.clone())
        .body(Body::unsupported(format!("{label}: {why}")))
}

/// One format module's door: `None` when the id is not its own.
type Reader = fn(&str, &Src) -> Option<Result<Found, String>>;

/// The modules that read formats of their own, asked in this order.
const READERS: &[Reader] = &[
    crate::rar::read,
    crate::sevenz::read,
    crate::cab::read,
    crate::fsimg::read,
    crate::disk::read,
    crate::optical::read,
    crate::wrap::read,
    crate::sqfs::read,
    crate::oldarc::read,
    crate::xar::read,
    crate::bundle::read,
];

/// Read the format `id` from `src`: the family's one switch. `depth`
/// counts the containers already opened around it.
pub fn read_src(id: &str, src: &Src, depth: usize) -> Result<Found, String> {
    if let Some(found) = READERS.iter().find_map(|read| read(id, src)) {
        return found;
    }
    if let Some(found) = crate::streams::read(id, src, depth) {
        return found;
    }
    match id {
        "tar" => tarred(&src.all()?),
        "cpio" => cpio(&src.all()?),
        "ar" => Ok(arred(&src.all()?)),
        "deb" => debian(&src.all()?, depth),
        "rpm" => rpm(&src.all()?).ok_or_else(|| "its RPM header could not be read".to_string()),
        // Everything else the family is asked for is ZIP-shaped: a JAR,
        // a wheel, an Office document handed over by another reader.
        _ => zipped(id, &src.all()?),
    }
}

/// What starts at `src`, when it is a filesystem or a disc image this
/// family knows: its format id and one line about it (`ext4 · "root" ·
/// 2.0 GB`). For a partition table's rows and a virtual disk's contents.
pub fn probe(src: &Src) -> Option<(&'static str, String)> {
    // Btrfs and ReiserFS keep their magic 64 KB in.
    let head = src.at(0, 128 << 10);
    let (id, _) = crate::fsimg::magic(&head)
        .or_else(|| crate::optical::magic(&head))
        .or_else(|| (head.get(0x8001..0x8006) == Some(b"CD001")).then_some(("iso", "ISO 9660 volume")))?;
    let fmt = registry::by_id(id)?;
    let said = read_src(id, src, DEPTH).ok();
    let mut line = vec![said.as_ref().map(|f| f.label.clone()).filter(|l| !l.is_empty()).unwrap_or(fmt.label().into())];
    line.extend(said.map(|f| f.lead).unwrap_or_default());
    Some((fmt.id, line.join(" · ")))
}

/// The archive `bytes` hold, when they are one this family reads — a
/// decoded stream's TAR or cpio, a disk image inside a compressor: its
/// format and what was found. `name` is what the stream would be called.
pub fn nested(bytes: Vec<u8>, name: &str, depth: usize) -> Result<(&'static Format, Found), Vec<u8>> {
    if depth >= DEPTH {
        return Err(bytes);
    }
    let head = &bytes[..bytes.len().min(1 << 20)];
    let guess = crate::detect::detect_name(head, name);
    let fmt = match guess.format {
        f if f.family == registry::Family::Archive && guess.sure != crate::detect::Sure::Guess => f,
        // An old TAR has no magic: its first header's checksum says it.
        _ if tar::is_header(head) => registry::by_id("tar").unwrap(),
        _ => return Err(bytes),
    };
    let back = Back::Mem(bytes);
    let found = read_src(fmt.id, &Src::of(&back, name), depth + 1);
    let Back::Mem(bytes) = back else { unreachable!() };
    match found {
        Ok(found) if !matches!(&found.shape, Shape::List(l, _) if l.entries.is_empty()) => Ok((fmt, found)),
        _ => Err(bytes),
    }
}

/// A ZIP, and every package that is one: the directory's members, what
/// the archive says of itself, and what the package inside says.
fn zipped(id: &str, bytes: &[u8]) -> Result<Found, String> {
    let dir = zip::zip_members(bytes).map_err(|e| format!("the ZIP directory could not be read: {e}"))?;
    let mut found = Found::default();
    let says = crate::pkg::zip(id, bytes, &dir);
    found.label = says.label;
    found.lead = says.lead;
    found.meta = says.meta;
    found.notes = says.notes;
    if dir.zip64 {
        found.kv("directory", "ZIP64");
    }
    if dir.prefix > 0 {
        let what = match bytes {
            [b'M', b'Z', ..] => "self-extracting: a Windows program, then the ZIP",
            [0x7f, b'E', b'L', b'F', ..] => "self-extracting: a Linux program, then the ZIP",
            [b'#', b'!', ..] => "self-extracting: a script, then the ZIP",
            [b'C', b'r', b'2', b'4', ..] => "the Chrome extension's signed header",
            [b'J', b'M', ..] => "the Java module header",
            _ => "bytes before the ZIP",
        };
        found.kv("prefix", format!("{} ({what})", util::size(dir.prefix as u64)));
    }
    if dir.encrypted > 0 {
        found.kv("encrypted", format!("{} of {} members", dir.encrypted, dir.count));
    }
    match dir.disk {
        (0, 0) if bytes.starts_with(b"PK\x07\x08") => found.note("written as a split archive that fit one file"),
        (0, 0) => {}
        (this, first) => found.note(format!(
            "the last part of a split ZIP (disk {}): the directory is whole here, members on disks before {} are not in this file",
            this + 1,
            first + 1
        )),
    }
    found.kv_some("comment", &dir.comment);
    found.shape = Shape::List(zip::listing(bytes, dir), says.peek);
    Ok(found)
}

/// A TAR: its members, its dialect, and the package it may be.
fn tarred(bytes: &[u8]) -> Result<Found, String> {
    let t = tar::list(bytes)?;
    let says = crate::pkg::tar(bytes, &t.listing.entries);
    let mut found =
        Found { label: says.label, lead: says.lead, meta: says.meta, notes: says.notes, ..Found::default() };
    found.kv("format", format!("{} TAR", t.dialect));
    found.notes.extend(t.notes);
    found.shape = Shape::List(t.listing, says.peek);
    Ok(found)
}

/// `b` unpacked by whichever compression its first bytes name; `None`
/// when they name none this reader opens.
pub(crate) fn unpacked(b: &[u8]) -> Option<Vec<u8>> {
    crate::streams::sniff(b).and_then(|id| crate::streams::decode(id, b).ok()).map(|(inner, _)| inner)
}

/// A Debian package (and an ipk, its sibling): the `control` file's
/// fields, and the files of `data.tar.*` — the archive a person wants,
/// not the package's wrapper. `get` finds a wrapper member by the start
/// of its name.
pub(crate) fn debian_parts(get: impl Fn(&str) -> Option<Vec<u8>>, wrapper: Listing, depth: usize) -> Found {
    let open = |raw: Vec<u8>| if tar::is_header(&raw) { Some(raw) } else { unpacked(&raw) };
    let mut found = Found::default();
    let control = get("control.tar").and_then(open).and_then(|t| {
        tar::member(&t, |n| n == "control").map(|(_, text)| util::decode(&text[..text.len().min(100_000)]).0)
    });
    if let Some(text) = &control {
        // The fields a person asks of a package; a description's first
        // line is its summary.
        for (key, name) in [
            ("Package", "package"),
            ("Version", "version"),
            ("Architecture", "architecture"),
            ("Maintainer", "maintainer"),
            ("Installed-Size", "installed size"),
            ("Depends", "depends"),
            ("Pre-Depends", "pre-depends"),
            ("Recommends", "recommends"),
            ("Section", "section"),
            ("Homepage", "homepage"),
            ("Description", "description"),
        ] {
            let value = text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':')).map(str::trim).unwrap_or("");
            match name {
                "installed size" if !value.is_empty() => {
                    found.kv(name, value.parse::<u64>().map_or(value.to_string(), |kb| util::size(kb * 1024)))
                }
                "package" | "version" | "architecture" if !value.is_empty() => found.both(name, value),
                _ => found.kv_some(name, value),
            }
        }
    }
    let peek = control.map(|text| Peek { name: "control".into(), text: text.trim().to_string() });
    let files = match depth < DEPTH {
        true => get("data.tar").and_then(open).and_then(|t| tar::list(&t).ok()).map(|t| t.listing),
        false => None,
    };
    let listing = match files {
        Some(files) if !files.entries.is_empty() => {
            found.note("the package's data files (its wrapper is not listed)");
            files
        }
        _ => {
            found.note("its data archive could not be opened: the wrapper's members are listed");
            wrapper
        }
    };
    found.shape = Shape::List(listing, peek);
    found
}

fn debian(bytes: &[u8], depth: usize) -> Result<Found, String> {
    let wrapper = ar_walk(bytes, "");
    if wrapper.0.entries.is_empty() {
        return Err("not a Debian package: its ar wrapper is missing".into());
    }
    let mut found = debian_parts(|want| ar_walk(bytes, want).1, wrapper.0, depth);
    if let Some(version) = ar_walk(bytes, "debian-binary").1 {
        found.kv_some("format", cstr(&version));
    }
    Ok(found)
}

/// One RPM header structure: its index of tags over its store of values.
struct RpmHeader<'a> {
    index: &'a [u8],
    store: &'a [u8],
    end: usize,
}

impl<'a> RpmHeader<'a> {
    fn at(b: &'a [u8], at: usize) -> Option<Self> {
        let h = b.get(at..at.checked_add(16)?)?;
        if h[..3] != [0x8e, 0xad, 0xe8] {
            return None;
        }
        let (count, store_len) = (be(h, 8, 4)? as usize, be(h, 12, 4)? as usize);
        let index_at = at + 16;
        let index = b.get(index_at..index_at.checked_add(count.checked_mul(16)?)?)?;
        let store_at = index_at + index.len();
        let store = b.get(store_at..store_at.checked_add(store_len)?)?;
        Some(Self { index, store, end: store_at + store_len })
    }

    /// The entry of `tag`: its type, the store from its offset, its count.
    fn entry(&self, tag: u32) -> Option<(u32, &'a [u8], usize)> {
        let e = self.index.as_chunks::<16>().0.iter().find(|e| be(&e[..], 0, 4) == Some(u64::from(tag)))?;
        let data = self.store.get(be(&e[..], 8, 4)? as usize..)?;
        Some((be(&e[..], 4, 4)? as u32, data, be(&e[..], 12, 4)? as usize))
    }

    /// A string (6), the first of a translated one (9) or of an array (8).
    fn text(&self, tag: u32) -> Option<String> {
        self.texts(tag, 1).into_iter().next()
    }

    /// Up to `most` strings of an array (8); one for a plain string.
    fn texts(&self, tag: u32, most: usize) -> Vec<String> {
        let Some((kind, data, count)) = self.entry(tag).filter(|(kind, ..)| matches!(kind, 6 | 8 | 9)) else {
            return Vec::new();
        };
        let n = if kind == 8 { count } else { 1 };
        data.split(|c| *c == 0).take(n.min(most)).map(|s| String::from_utf8_lossy(s).into_owned()).collect()
    }

    /// Up to `most` 32-bit numbers (type 4).
    fn numbers(&self, tag: u32, most: usize) -> Vec<u32> {
        let Some((4, data, count)) = self.entry(tag) else { return Vec::new() };
        data.as_chunks::<4>().0.iter().take(count.min(most)).map(|c| u32::from_be_bytes(*c)).collect()
    }
}

/// An RPM package: what its header says of it, and its files — from the
/// payload (a compressed cpio) when it opens, else from the header's own
/// file list. The lead is 96 bytes; the signature and the header that
/// follow are the same structure.
fn rpm(b: &[u8]) -> Option<Found> {
    if b.get(..4) != Some(b"\xed\xab\xee\xdb") {
        return None;
    }
    let signature = RpmHeader::at(b, 96)?;
    // The signature is padded to eight bytes; the header is not.
    let h = RpmHeader::at(b, signature.end.next_multiple_of(8))?;
    let mut found = Found::default();
    if let Some(name) = h.text(1000) {
        found.both("package", name);
    }
    if let Some(version) = h.text(1001) {
        found.both("version", h.text(1002).map_or(version.clone(), |release| format!("{version}-{release}")));
    }
    // A source package has no architecture a person installs for.
    let source = be(b, 6, 2) == Some(1);
    found.both("architecture", if source { "source".to_string() } else { h.text(1022).unwrap_or_default() });
    for (name, tag) in
        [("summary", 1004), ("license", 1014), ("vendor", 1011), ("url", 1020), ("group", 1016), ("source rpm", 1044)]
    {
        found.kv_some(name, h.text(tag).unwrap_or_default());
    }
    if let Some(built) = h.numbers(1006, 1).first() {
        found.kv("built", found::unix(i64::from(*built)));
    }
    // What it needs installed: the names, without rpmlib's own features.
    let requires: Vec<String> = h.texts(1049, 400).into_iter().filter(|r| !r.starts_with("rpmlib(")).take(40).collect();
    found.kv_some("requires", requires.join(", "));
    let payload = [h.text(1125), h.text(1124)].into_iter().flatten().collect::<Vec<_>>().join(" ");
    found.kv_some("payload", &payload);
    let files = b.get(h.end..).and_then(unpacked).and_then(|cpio| cpio_entries(&cpio).ok());
    let listing = match files {
        Some(files) if !files.entries.is_empty() => files,
        _ => {
            // The header lists every file too: folder names, base names
            // and which folder each is in, with sizes and modes.
            let (dirs, bases) = (h.texts(1118, MEMBER_CAP), h.texts(1117, MEMBER_CAP));
            let (index, sizes) = (h.numbers(1116, MEMBER_CAP), h.numbers(1028, MEMBER_CAP));
            let mut l = Listing::default();
            for (i, base) in bases.iter().enumerate() {
                let dir = index.get(i).and_then(|d| dirs.get(*d as usize)).map(String::as_str).unwrap_or("");
                let size = u64::from(sizes.get(i).copied().unwrap_or(0));
                found::add(
                    &mut l,
                    Item { name: format!("{dir}{base}"), size, method: "in payload".into(), ..Item::default() },
                );
            }
            if !l.entries.is_empty() {
                found.note(format!("its payload ({payload}) is not opened here: the files are the header's own list"));
            }
            l
        }
    };
    found.shape = Shape::List(listing, None);
    Some(found)
}

/// A cpio file: one archive, or the several a Linux boot image is (the
/// processor's microcode first, then the system, often compressed), each
/// after the zeros that end the one before.
fn cpio(b: &[u8]) -> Result<Found, String> {
    let mut listing = Listing::default();
    let mut rest = after_zeros(b, cpio_walk(b, &mut listing)?);
    let (mut parts, mut note) = (1usize, None);
    while !rest.is_empty() {
        parts += 1;
        if rest.starts_with(b"07070") {
            rest = after_zeros(rest, cpio_walk(rest, &mut listing)?);
            continue;
        }
        let size = util::size(rest.len() as u64);
        let opened = crate::streams::sniff(rest)
            .ok_or_else(|| "of no known kind".to_string())
            .and_then(|id| crate::streams::decode(id, rest));
        match opened {
            Ok((inner, method)) => match cpio_walk(&inner, &mut listing) {
                Ok(_) => note = Some(format!("its last part ({size}, {method}) is unpacked and listed too")),
                Err(why) => note = Some(format!("the {size} after its first part are not listed: {why}")),
            },
            Err(why) => note = Some(format!("the {size} after its first part are not listed: {why}")),
        }
        break;
    }
    let mut found = Found::list(listing);
    if parts > 1 {
        found.kv("archives", format!("{parts}, one after another"));
    }
    if let Some(note) = note {
        found.note(note);
    }
    Ok(found)
}

/// `b` from `at` on, past the zeros there.
fn after_zeros(b: &[u8], at: usize) -> &[u8] {
    let rest = b.get(at..).unwrap_or_default();
    &rest[rest.iter().position(|c| *c != 0).unwrap_or(rest.len())..]
}

/// A cpio archive's members: the `newc`/`crc` and `odc` text headers and
/// the old binary one, each with its mode, owner, time and link target.
/// The first are kept to the member cap; the walk past it counts and sums
/// the rest, its names borrowed and never kept.
pub(crate) fn cpio_entries(b: &[u8]) -> Result<Listing, String> {
    let mut listing = Listing::default();
    cpio_walk(b, &mut listing)?;
    Ok(listing)
}

/// One cpio archive's members, added to `listing`; where it ends.
fn cpio_walk(b: &[u8], listing: &mut Listing) -> Result<usize, String> {
    let cut = || "a cpio header is cut".to_string();
    let mut at = 0usize;
    while at + 6 <= b.len() {
        let magic = &b[at..at + 6];
        // (mode, uid, gid, mtime, size, name size, header length, padding)
        let (mode, uid, gid, mtime, size, name_len, hdr, pad) = if magic == b"070701" || magic == b"070702" {
            let field = |i: usize| -> Option<usize> {
                let s = b.get(at + 6 + i * 8..at + 6 + i * 8 + 8)?;
                usize::from_str_radix(std::str::from_utf8(s).ok()?, 16).ok()
            };
            let f = |i| field(i).ok_or_else(cut);
            (f(1)?, f(2)?, f(3)?, f(5)?, f(6)?, f(11)?, 110, 4)
        } else if magic == b"070707" {
            let field = |at: usize, len: usize| -> Option<usize> {
                usize::from_str_radix(std::str::from_utf8(b.get(at..at + len)?).ok()?, 8).ok()
            };
            let f = |off, len| field(at + off, len).ok_or_else(cut);
            (f(18, 6)?, f(24, 6)?, f(30, 6)?, f(48, 11)?, f(65, 11)?, f(59, 6)?, 76, 1)
        } else if magic[..2] == [0xc7, 0x71] || magic[..2] == [0x71, 0xc7] {
            // The binary header: 13 16-bit words in the writer's order.
            let big = magic[0] == 0x71;
            let word =
                |i: usize| found::span(b, at + i * 2, 2).map(|w| if big { be(w, 0, 2) } else { found::le(w, 0, 2) });
            let w = |i| word(i).flatten().map(|v| v as usize).ok_or_else(cut);
            (w(3)?, w(4)?, w(5)?, w(8)? << 16 | w(9)?, w(11)? << 16 | w(12)?, w(10)?, 26, 2)
        } else {
            return Err("not a cpio archive: the header is missing".into());
        };
        let name_at = at + hdr;
        let data_at = (name_at.saturating_add(name_len) + pad - 1) & !(pad - 1);
        // A name trimmed of its trailing NULs, without keeping it.
        let raw = b.get(name_at..name_at.saturating_add(name_len)).unwrap_or_default();
        let raw = &raw[..raw.iter().rposition(|c| *c != 0).map_or(0, |i| i + 1)];
        if raw == b"TRAILER!!!" {
            return Ok(data_at);
        }
        let (dir, link) = (mode & 0o170000 == 0o040000, mode & 0o170000 == 0o120000);
        if !raw.is_empty() {
            if found::full(listing) {
                found::tally(listing, if dir { 0 } else { size as u64 }, size as u64);
            } else {
                let target = b.get(data_at..data_at.saturating_add(size.min(4096))).filter(|_| link);
                found::add(
                    listing,
                    Item {
                        name: String::from_utf8_lossy(raw).into_owned(),
                        size: size as u64,
                        packed: size as u64,
                        method: "stored".into(),
                        dir,
                        link: target.map(|t| String::from_utf8_lossy(t).into_owned()).unwrap_or_default(),
                        time: found::unix(mtime as i64),
                        mode: found::mode(mode as u32),
                        owner: format!("{uid}/{gid}"),
                        ..Item::default()
                    },
                );
            }
        }
        at = (data_at.saturating_add(size).saturating_add(pad - 1)) & !(pad - 1);
    }
    Ok(b.len())
}

/// An `ar` archive: its members, and what kind of library it is.
fn arred(b: &[u8]) -> Found {
    let (listing, _) = ar_walk(b, "");
    let mut found = Found::list(listing);
    if b.starts_with(b"!<thin>\n") {
        found.note("a thin archive: it names its members' files, it does not hold them");
    }
    found
}

/// An `ar` archive's members (`!<arch>`) — GNU's long names resolved
/// from its name table, BSD's read from the member's start — and the
/// bytes of the first whose name starts with `want` (when `want` is not
/// empty). The first members are kept to the cap; the walk past it still
/// counts and sums.
pub(crate) fn ar_walk(b: &[u8], want: &str) -> (Listing, Option<Vec<u8>>) {
    let mut listing = Listing::default();
    let mut data = None;
    let thin = b.starts_with(b"!<thin>\n");
    if !b.starts_with(b"!<arch>\n") && !thin {
        return (listing, data);
    }
    // GNU keeps names longer than 15 bytes in a member called `//`.
    let mut names: &[u8] = &[];
    let mut at = 8usize;
    while let Some(h) = b.get(at..at + 60).filter(|h| &h[58..60] == b"`\n") {
        let number = |r: std::ops::Range<usize>, radix: u32| {
            std::str::from_utf8(&h[r]).ok().and_then(|s| u64::from_str_radix(s.trim(), radix).ok())
        };
        let Some(raw_size) = number(48..58, 10).and_then(|n| usize::try_from(n).ok()) else { break };
        let head = String::from_utf8_lossy(&h[0..16]);
        let raw = head.trim_end();
        let held = !thin || raw == "/" || raw == "//";
        let body = match held {
            true => &b[(at + 60).min(b.len())..(at + 60).saturating_add(raw_size).min(b.len())],
            false => &[][..],
        };
        // BSD's `#1/<n>` puts the name at the body's start; GNU's `/<n>`
        // is an offset into the name table; a plain GNU name ends in `/`.
        let (name, size, body): (Cow<'_, str>, usize, &[u8]) = if let Some(n) = raw.strip_prefix("#1/") {
            let n = n.parse::<usize>().unwrap_or(0).min(body.len());
            (
                String::from_utf8_lossy(&body[..n]).trim_end_matches('\0').to_string().into(),
                raw_size - n.min(raw_size),
                &body[n..],
            )
        } else if let Some(off) = raw.strip_prefix('/').and_then(|n| n.parse::<usize>().ok()) {
            let long = names.get(off..).unwrap_or_default();
            let end = long.iter().position(|c| *c == b'\n').unwrap_or(long.len());
            (String::from_utf8_lossy(&long[..end]).trim_end_matches('/').to_string().into(), raw_size, body)
        } else if raw == "/" || raw == "//" || raw == "/SYM64/" {
            (Cow::Borrowed(raw), raw_size, body)
        } else {
            (Cow::Borrowed(raw.trim_end_matches('/')), raw_size, body)
        };
        if name == "//" {
            names = body;
        } else if !name.is_empty() {
            if !want.is_empty() && data.is_none() && name.starts_with(want) {
                data = Some(body.to_vec());
            }
            if found::full(&listing) {
                found::tally(&mut listing, size as u64, size as u64);
            } else {
                let index = matches!(&*name, "/" | "/SYM64/" | "__.SYMDEF" | "__.SYMDEF SORTED");
                found::add(
                    &mut listing,
                    Item {
                        name: name.into_owned(),
                        size: size as u64,
                        packed: if thin { 0 } else { size as u64 },
                        method: if index { "symbol index".into() } else { "stored".into() },
                        time: found::unix(number(16..28, 10).unwrap_or(0) as i64),
                        mode: number(40..48, 8).filter(|m| *m != 0).map(|m| found::mode(m as u32)).unwrap_or_default(),
                        owner: match (number(28..34, 10), number(34..40, 10)) {
                            (Some(uid), Some(gid)) if !index => format!("{uid}/{gid}"),
                            _ => String::new(),
                        },
                        ..Item::default()
                    },
                );
            }
        }
        at += 60 + if held { raw_size + (raw_size & 1) } else { 0 };
    }
    (listing, data)
}

/// An archive a ZIP reader cannot open (7z, RAR, CAB…): its members from
/// the 7-Zip tool, when it is installed. Listing only; nothing is extracted.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn seven_entries(path: &Path) -> Option<Listing> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(10);
    let budget = Duration::from_secs(10);
    let log = std::env::temp_dir().join(format!("view-7z-{}.log", std::process::id()));
    let mut cmd = std::process::Command::new("7z");
    cmd.args(["l", "-slt", "-p", "--"]).arg(path).stdin(std::process::Stdio::null());
    if let Ok(file) = std::fs::File::create(&log) {
        cmd.stdout(file);
    } else {
        return None;
    }
    let text = util::run_logged(cmd, deadline, budget, "7z", &log, util::TOOL_CAP).ok()?;
    let listing = seven_list(&text);
    (!listing.entries.is_empty()).then_some(listing)
}

/// A browser tab and a phone have no 7-Zip to ask.
#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn seven_entries(_: &Path) -> Option<Listing> {
    None
}

/// `7z l -slt`'s entry blocks as an archive listing: the first blocks are
/// kept to the member cap; the rest are counted and summed (the tool's
/// own output cap bounds the walk).
#[cfg_attr(any(target_arch = "wasm32", target_os = "android"), allow(dead_code))]
fn seven_list(text: &str) -> Listing {
    #[derive(Default)]
    struct Fields {
        path: String,
        size: u64,
        packed: u64,
        method: String,
        folder: bool,
        encrypted: bool,
        modified: String,
        attributes: String,
    }
    fn flush(listing: &mut Listing, f: &mut Fields) {
        let f = std::mem::take(f);
        if !f.path.is_empty() {
            found::add(
                listing,
                Item {
                    name: f.path,
                    size: f.size,
                    packed: f.packed,
                    method: f.method,
                    dir: f.folder,
                    encrypted: f.encrypted,
                    time: f.modified,
                    mode: f.attributes,
                    ..Item::default()
                },
            );
        }
    }
    let mut listing = Listing::default();
    let mut f = Fields::default();
    let mut started = false;
    for line in text.lines() {
        if line.trim_start().starts_with("----------") {
            started = true;
            continue;
        }
        if !started {
            continue;
        }
        if line.trim().is_empty() {
            flush(&mut listing, &mut f);
            continue;
        }
        let Some((key, value)) = line.split_once(" = ") else { continue };
        match key.trim() {
            "Path" => f.path = value.trim().to_string(),
            "Size" => f.size = value.trim().parse().unwrap_or(0),
            "Packed Size" => f.packed = value.trim().parse().unwrap_or(0),
            "Method" => f.method = value.trim().to_string(),
            "Folder" => f.folder = value.trim() == "+",
            "Encrypted" => f.encrypted = value.trim() == "+",
            "Modified" => f.modified = value.trim().to_string(),
            "Attributes" => f.attributes = value.trim().to_string(),
            _ => {}
        }
    }
    flush(&mut listing, &mut f);
    listing
}

/// An xz stream's bytes (one file or a TAR), bounded by
/// [`util::EXPAND_CAP`]: lzma-rs writes its output, so the cap is a sink
/// that refuses past it. Note the bound is on what the reader keeps:
/// lzma-rs buffers each block of its own before writing, so a crafted
/// single-block file can still cost memory up to its decoded size first.
pub(crate) fn unxz(b: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut sink = util::Capped::new(&mut out, util::EXPAND_CAP);
    lzma_rs::xz_decompress(&mut std::io::Cursor::new(b), &mut sink)
        .map_err(|e| if sink.exceeded() { util::too_big("xz", util::EXPAND_CAP) } else { format!("xz: {e}") })?;
    Ok(out)
}

/// A bzip2 stream's bytes, bounded by [`util::EXPAND_CAP`].
pub(crate) fn bunzip2(b: &[u8]) -> Result<Vec<u8>, String> {
    util::expand(bzip2_rs::DecoderReader::new(b), "bzip2")
}

/// A zstd frame's bytes, bounded by [`util::EXPAND_CAP`].
pub(crate) fn unzstd(b: &[u8]) -> Result<Vec<u8>, String> {
    let decoder = ruzstd::decoding::StreamingDecoder::new(b).map_err(|e| format!("zstd: {e}"))?;
    util::expand(decoder, "zstd")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn temp(name: &str, bytes: &[u8]) -> crate::scratch::File {
        crate::scratch::file(name, bytes)
    }

    #[test]
    fn a_zip_lists_every_member() {
        let zip = zip::tests::stored_zip("a.txt", b"hello");
        let p = temp("a.zip", &zip);
        let doc = read(&p, Some("zip")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "a.txt");
        assert_eq!(doc.meta.iter().find(|m| m.k == "members").unwrap().v, "1");
    }

    /// A listing stops at the row cap the schema promises: the true
    /// member count is said, only the first are listed, and the note
    /// says there was more.
    #[test]
    fn a_huge_listing_stops_at_the_row_cap() {
        let n = crate::schema::ROW_CAP + 1;
        let mut t = vec![0u8; n * 512];
        for i in 0..n {
            let name = format!("f{i}");
            t[i * 512..i * 512 + name.len()].copy_from_slice(name.as_bytes());
        }
        let p = temp("many.tar", &t);
        let doc = read(&p, Some("tar")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!(entries.len(), crate::schema::ROW_CAP, "only the first are listed");
        assert_eq!(doc.meta.iter().find(|m| m.k == "members").unwrap().v, n.to_string(), "the true count");
        assert!(doc.notes.iter().any(|m| m.contains("only the first are shown")), "{:?}", doc.notes);
    }

    /// A ZIP past the member cap: the walk never kept more than the cap,
    /// the listing stops there, and the count and the note are true.
    #[test]
    fn a_huge_zip_listing_stops_at_the_member_cap() {
        let n = crate::schema::MEMBER_CAP + 5;
        let zip = zip::tests::stored_zips(n);
        let p = temp("huge.zip", &zip);
        let doc = read(&p, Some("zip")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!(entries.len(), crate::schema::MEMBER_CAP, "only the first are listed");
        assert_eq!(doc.meta.iter().find(|m| m.k == "members").unwrap().v, n.to_string(), "the true count");
        assert!(doc.notes.iter().any(|m| m.contains("only the first are shown")), "{:?}", doc.notes);
    }

    /// An `ar` past the member cap: kept to the cap, counted truly.
    #[test]
    fn an_ar_past_the_member_cap_stops_keeping() {
        let n = crate::schema::MEMBER_CAP + 3;
        let mut b = b"!<arch>\n".to_vec();
        for i in 0..n {
            let name = format!("m{i}/");
            b.extend_from_slice(format!("{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", name, 0, 0, 0, "100644", 0).as_bytes());
        }
        let p = temp("many.a", &b);
        let doc = read(&p, Some("ar")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!(entries.len(), crate::schema::MEMBER_CAP, "only the first are listed");
        assert_eq!(doc.meta.iter().find(|m| m.k == "members").unwrap().v, n.to_string(), "the true count");
        assert!(doc.notes.iter().any(|m| m.contains("only the first are shown")), "{:?}", doc.notes);
    }

    /// A cpio past the member cap: the walk counts the rest (its names
    /// borrowed, never kept) and says the true count.
    #[test]
    fn a_huge_cpio_listing_counts_past_the_cap() {
        let n = crate::schema::MEMBER_CAP + 7;
        let mut b = Vec::new();
        for i in 0..n {
            b.extend_from_slice(&cpio_newc(&format!("c{i}"), b""));
        }
        let p = temp("many.cpio", &b);
        let doc = read(&p, Some("cpio")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!(entries.len(), crate::schema::MEMBER_CAP, "only the first are listed");
        assert_eq!(doc.meta.iter().find(|m| m.k == "members").unwrap().v, n.to_string(), "the true count");
        assert!(doc.notes.iter().any(|m| m.contains("only the first are shown")), "{:?}", doc.notes);
    }

    /// Bytes no reader can list are said so, with the reason, never a
    /// failure: a ZIP with no directory, a cut TAR-less stream.
    #[test]
    fn what_cannot_be_listed_says_so_rather_than_fail() {
        let p = temp("a.zip", b"PK\x03\x04and then nothing a directory could be");
        let doc = read(&p, Some("zip")).unwrap();
        assert!(matches!(doc.body, Body::Unsupported { .. }));
        assert!(doc.notes.iter().any(|n| n.contains("central directory")), "{:?}", doc.notes);
    }

    /// The elder `.lzma`, an LZ4 frame and a `.Z`: each opens as the one
    /// file it holds; a gzip of a cpio (an initramfs) lists its files.
    #[test]
    fn the_small_compressors_open_and_name_their_member() {
        let mut lzma = Vec::new();
        lzma_rs::lzma_compress(&mut std::io::Cursor::new(b"hello"), &mut lzma).unwrap();
        let mut lz4 = b"\x04\x22\x4d\x18\x64\x40\xa7".to_vec();
        lz4.extend_from_slice(&0x8000_0005u32.to_le_bytes());
        lz4.extend_from_slice(b"hello");
        lz4.extend_from_slice(&0u32.to_le_bytes());
        let z = crate::codec::tests::lzw(b"hello", None);
        for (name, id, bytes, method) in
            [("a.lzma", "xz", &lzma, "lzma"), ("a.lz4", "lz4", &lz4, "LZ4"), ("a.Z", "compress", &z, "compress")]
        {
            let p = temp(name, bytes);
            let Body::Archive { entries, .. } = read(&p, Some(id)).unwrap().body else { panic!("{name}") };
            assert_eq!((entries[0].name.as_str(), entries[0].size, entries[0].method.as_str()), ("a", 5, method));
        }
        let mut gz = Vec::new();
        {
            use std::io::Write as _;
            let mut w = flate2::write::GzEncoder::new(&mut gz, flate2::Compression::fast());
            w.write_all(&cpio_newc("init", b"#!/bin/sh")).unwrap();
            w.finish().unwrap();
        }
        let p = temp("initrd.gz", &gz);
        let doc = read(&p, Some("gzip")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!(entries[0].name, "init");
        assert!(doc.notes.iter().any(|n| n.contains("cpio")), "{:?}", doc.notes);
    }

    /// An RPM: its header's own words, and the files of its payload.
    #[test]
    fn an_rpm_names_itself_and_lists_its_payload() {
        // One header structure: an index of (tag, type, offset, count) over
        // a store of NUL-ended strings.
        fn header(tags: &[(u32, &str)]) -> Vec<u8> {
            let mut index = Vec::new();
            let mut store = Vec::new();
            for (tag, text) in tags {
                for word in [*tag, 6, store.len() as u32, 1] {
                    index.extend_from_slice(&word.to_be_bytes());
                }
                store.extend_from_slice(text.as_bytes());
                store.push(0);
            }
            let mut h = b"\x8e\xad\xe8\x01\0\0\0\0".to_vec();
            h.extend_from_slice(&(tags.len() as u32).to_be_bytes());
            h.extend_from_slice(&(store.len() as u32).to_be_bytes());
            [h, index, store].concat()
        }
        let mut rpm = b"\xed\xab\xee\xdb".to_vec();
        rpm.resize(96, 0);
        rpm.extend(header(&[(1000, "sig")]));
        rpm.resize(rpm.len().next_multiple_of(8), 0);
        rpm.extend(header(&[(1000, "hello"), (1001, "2.10"), (1002, "3"), (1022, "noarch"), (1004, "A greeting")]));
        {
            use std::io::Write as _;
            let mut w = flate2::write::GzEncoder::new(&mut rpm, flate2::Compression::fast());
            w.write_all(&cpio_newc("./usr/bin/hello", b"hi")).unwrap();
            w.finish().unwrap();
        }
        let p = temp("hello.rpm", &rpm);
        let doc = read(&p, Some("rpm")).unwrap();
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!(
            (meta("package"), meta("version"), meta("architecture")),
            (Some("hello"), Some("2.10-3"), Some("noarch"))
        );
        let Body::Archive { entries, .. } = &doc.body else { panic!("not an archive") };
        assert_eq!(entries[0].name, "./usr/bin/hello");
        // A lying index (a count past the file) is no RPM to read, and no panic.
        let mut bad = rpm[..96].to_vec();
        bad.extend_from_slice(b"\x8e\xad\xe8\x01\0\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff");
        assert!(super::rpm(&bad).is_none());
    }

    /// A wheel's METADATA sits in a folder named by its version; an APK's
    /// compiled manifest is no text to peek at.
    #[test]
    fn a_package_peeks_at_the_member_that_explains_it() {
        let whl = zip::tests::stored_zip("a-1.0.dist-info/METADATA", b"Name: a\nVersion: 1.0\n");
        let p = temp("a.whl", &whl);
        let Body::Archive { peek, .. } = read(&p, Some("whl")).unwrap().body else { panic!("not an archive") };
        assert_eq!(peek.unwrap().name, "a-1.0.dist-info/METADATA");
        let apk = zip::tests::stored_zip("AndroidManifest.xml", b"\x03\x00\x08\x00\x00\x01\x02\x00");
        let p = temp("a.apk", &apk);
        let Body::Archive { peek, .. } = read(&p, Some("apk")).unwrap().body else { panic!("not an archive") };
        assert!(peek.is_none());
    }

    #[test]
    fn an_xz_stream_opens_and_names_its_member() {
        let mut compressed = Vec::new();
        lzma_rs::xz_compress(&mut std::io::Cursor::new(b"hello"), &mut compressed).unwrap();
        let p = temp("a.xz", &compressed);
        let doc = read(&p, Some("xz")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("a", 5));
    }

    #[test]
    fn a_zstd_stream_opens_and_names_its_member() {
        let compressed = ruzstd::encoding::compress_to_vec(&b"hello"[..], ruzstd::encoding::CompressionLevel::Fastest);
        let p = temp("a.zst", &compressed);
        let doc = read(&p, Some("zstd")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("a", 5));
    }

    #[test]
    fn a_7z_listing_reads_its_entry_blocks() {
        let text = "7-Zip\n\n--\nPath = t.7z\nType = 7z\n\n----------\n\
                    Path = one.txt\nSize = 6\nPacked Size = 16\nMethod = LZMA2:12\n\n\
                    Path = dir\nSize = 0\nPacked Size = \nFolder = +\n";
        let listing = seven_list(text);
        assert_eq!(listing.entries.len(), 2);
        assert_eq!(listing.members, 2);
        assert_eq!(
            (listing.entries[0].name.as_str(), listing.entries[0].size, listing.entries[0].method.as_str()),
            ("one.txt", 6, "LZMA2:12")
        );
        assert!(listing.entries[1].name == "dir" && listing.entries[1].method == "folder");
    }

    fn cpio_newc(name: &str, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"070701");
        let fields = [1, 0o100644, 0, 0, 1, 0, data.len() as u32, 0, 0, 0, 0, name.len() as u32 + 1, 0];
        for f in fields {
            out.extend_from_slice(format!("{f:08x}").as_bytes());
        }
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out.extend_from_slice(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out
    }

    #[test]
    fn a_cpio_lists_its_files() {
        let p = temp("a.cpio", &cpio_newc("docs/a.txt", b"hello"));
        let doc = read(&p, Some("cpio")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("docs/a.txt", 5));
    }

    /// A Linux boot image: an archive, zeros, then a compressed one.
    #[test]
    fn a_boot_image_lists_every_archive_in_it() {
        use std::io::Write as _;
        let one = |name: &str| [cpio_newc(name, b"x"), cpio_newc("TRAILER!!!", b"")].concat();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&one("sbin/init")).unwrap();
        let gz = gz.finish().unwrap();
        let names = |b: &[u8]| {
            let doc = read(&temp("initrd.img", b), Some("cpio")).unwrap();
            let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
            (entries.into_iter().map(|e| e.name).collect::<Vec<_>>(), doc.notes.join(" "))
        };
        let (got, notes) = names(&[one("microcode"), vec![0; 300], one("early"), vec![0; 8], gz].concat());
        assert_eq!(got, ["microcode", "early", "sbin/init"]);
        assert!(notes.contains("gzip"), "{notes}");
        let (got, notes) = names(&[one("microcode"), b"what is this".to_vec()].concat());
        assert_eq!(got, ["microcode"]);
        assert!(notes.contains("not listed"), "{notes}");
        assert!(names(&[one("only"), vec![0; 512]].concat()).1.is_empty());
    }

    #[test]
    fn an_ar_lists_its_members() {
        let mut b = b"!<arch>\n".to_vec();
        let data = b"hi";
        b.extend_from_slice(
            format!("{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", "a.txt/", 0, 0, 0, "100644", data.len()).as_bytes(),
        );
        b.extend_from_slice(data);
        b.push(b'\n');
        let p = temp("a.a", &b);
        let doc = read(&p, Some("ar")).unwrap();
        let Body::Archive { entries, .. } = doc.body else { panic!("not an archive") };
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("a.txt", 2));
    }
}
