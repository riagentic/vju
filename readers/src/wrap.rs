//! Files wrapped for a mail, a newsgroup or another system — uuencode,
//! Base64, yEnc, BinHex — decoded here and shown as what they hold; and
//! the lists that travel with files: checksum lists, SFV, PAR2 recovery
//! sets, NZB indexes, and web archives (WARC) record by record.

use crate::found::{self, Found, Item, Shape, Src, be, le};
use crate::schema::{Listing, Peek, ROW_CAP};
use crate::sig::Hit;
use crate::util;

/// The most text of a decoded file shown under its row.
const PEEK: usize = 64 << 10;

/// The line a BinHex file opens with, up to its version.
const HQX: &[u8] = b"(This file must be converted with BinHex";

/// By signature: the first bytes (up to 1 MB). `None` is "not mine".
pub fn magic(head: &[u8]) -> Option<Hit> {
    let line = head.split(|c| *c == b'\n').next().unwrap_or_default();
    let line = &line[..line.len().min(300)];
    if head.starts_with(b"PAR2\0PKT") {
        Some(("par2", "PAR2 packet header"))
    } else if head.starts_with(b"WARC/1.") || head.starts_with(b"WARC/0.") {
        Some(("warc", "WARC record header"))
    } else if head.starts_with(b"=ybegin ") {
        Some(("yenc", "yEnc header line"))
    } else if head[..head.len().min(2048)].windows(HQX.len()).any(|w| w == HQX) {
        Some(("hqx", "BinHex header line"))
    } else if uu_begin(&String::from_utf8_lossy(line)).is_some() {
        Some(("uue", "uuencode header line"))
    } else {
        None
    }
}

/// A closer look at what the core named `id`: an NZB is XML.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    let lead = &head[..head.len().min(4096)];
    (id == "xml" && lead.windows(4).any(|w| w == b"<nzb")).then_some(("nzb", "its root element is <nzb>"))
}

/// A text file with no core lead: a checksum list or an SFV, when every
/// line of it is one.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    // The wrappers are text too: their first line says which.
    if let Some(hit) = magic(text.get(..text.len().min(4096)).unwrap_or(text).as_bytes()) {
        return Some((hit, false));
    }
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(200).collect();
    let data: Vec<&str> = lines.iter().copied().filter(|l| !l.starts_with([';', '#'])).collect();
    if !data.is_empty() && data.iter().all(|l| sum_line(l).is_some()) {
        return Some((("sums", "every line is a digest and a file name"), false));
    }
    let sfv = data.len() >= 2 && data.iter().all(|l| sfv_line(l).is_some());
    (sfv && lines.iter().any(|l| l.starts_with(';')) || sfv && data.len() >= 3)
        .then_some((("sfv", "every line is a file name and a CRC-32"), true))
}

/// Read `id` from `src`; `None` when `id` is not this module's.
pub fn read(id: &str, src: &Src) -> Option<Result<Found, String>> {
    Some(match id {
        "sums" | "sfv" => src.all().map(|b| sums(id, &String::from_utf8_lossy(&b), &src.ext())),
        "uue" => src.all().and_then(|b| uue(&String::from_utf8_lossy(&b))),
        "b64" => src.all().and_then(|b| b64(&b, src.name)),
        "yenc" => src.all().and_then(|b| yenc(&b)),
        "hqx" => src.all().and_then(|b| hqx(&b)),
        "par2" => par2(src),
        "nzb" => src.all().map(|b| nzb(&String::from_utf8_lossy(&b))),
        "warc" => warc(src),
        _ => return None,
    })
}

/// A decoded file as a row, with what it is and — when it is text — its
/// words.
fn decoded(found: &mut Found, listing: &mut Listing, mut item: Item, bytes: &[u8]) {
    let kind = crate::detect::detect_name(&bytes[..bytes.len().min(1 << 20)], &item.name);
    item.extra = [item.extra, format!("holds {}", kind.format.label())]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    item.size = bytes.len() as u64;
    let name = item.name.clone();
    found::add(listing, item);
    if let Shape::List(_, peek @ None) = &mut found.shape {
        *peek = found::text_of(bytes, PEEK).map(|text| Peek { name, text });
    }
}

// ---- checksum lists ----

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// The algorithm a digest's length names.
fn algorithm(hex_len: usize) -> Option<&'static str> {
    Some(match hex_len {
        32 => "MD5",
        40 => "SHA-1",
        56 => "SHA-224",
        64 => "SHA-256",
        96 => "SHA-384",
        128 => "SHA-512",
        _ => return None,
    })
}

/// One line of a checksum list: the file, the digest, the algorithm.
/// `<digest>  <file>` (a `*` marks binary mode) or BSD's `ALGO (file) = digest`.
fn sum_line(line: &str) -> Option<(&str, &str, String)> {
    if let Some((left, digest)) = line.rsplit_once(") = ") {
        let (algo, file) = left.split_once(" (")?;
        return (is_hex(digest) && !algo.contains(' ') && !algo.is_empty()).then(|| (file, digest, algo.to_string()));
    }
    let (digest, file) = line.split_once([' ', '\t'])?;
    let file = file.trim_start().trim_start_matches('*');
    let algo = algorithm(digest.len()).filter(|_| is_hex(digest) && !file.is_empty())?;
    Some((file, digest, algo.to_string()))
}

/// One line of an SFV: the file, then eight hex digits.
fn sfv_line(line: &str) -> Option<(&str, &str)> {
    let (file, crc) = line.rsplit_once([' ', '\t'])?;
    (crc.len() == 8 && is_hex(crc) && !file.trim().is_empty()).then_some((file.trim().trim_matches('"'), crc))
}

fn sums(id: &str, text: &str, ext: &str) -> Found {
    let mut found = Found::default();
    let (mut rows, mut total, mut odd, mut algos) = (Vec::new(), 0usize, 0usize, Vec::<String>::new());
    let mut comments = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with(';') || line.starts_with('#') {
            comments.push(line.trim_start_matches([';', '#']).trim());
            continue;
        }
        let parsed = match id {
            "sfv" => sfv_line(line).map(|(file, crc)| (file, crc, "CRC-32".to_string())),
            _ => sum_line(line),
        };
        let Some((file, digest, mut algo)) = parsed else {
            odd += 1;
            continue;
        };
        // A length two algorithms share is told by the list's name.
        if algo == "SHA-512" && ext.starts_with("b2") {
            algo = "BLAKE2b".into();
        }
        total += 1;
        if !algos.contains(&algo) {
            algos.push(algo.clone());
        }
        if rows.len() < ROW_CAP {
            rows.push(vec![file.to_string(), digest.to_ascii_lowercase(), algo]);
        }
    }
    found.lead(util::counted(total, "file", "files"));
    found.both("algorithm", algos.join(", "));
    found.kv("files", total.to_string());
    found.kv_some("comment", comments.iter().take(3).copied().collect::<Vec<_>>().join(" · "));
    if odd > 0 {
        found.note(format!("{} are no checksum line and are left out", util::counted(odd, "line", "lines")));
    }
    found.note("the digests are listed as written: the files are not here to be checked against them");
    found.shape = Shape::Table { columns: vec!["file".into(), "digest".into(), "algorithm".into()], rows, total };
    found
}

// ---- uuencode, Base64, yEnc ----

/// A uuencode header line: `begin <mode> <name>` or `begin-base64 …`;
/// answers whether it is the Base64 kind, the mode and the name.
fn uu_begin(line: &str) -> Option<(bool, u32, &str)> {
    let (base64, rest) = match line.strip_prefix("begin-base64 ") {
        Some(rest) => (true, rest),
        None => (false, line.strip_prefix("begin ")?),
    };
    let (mode, name) = rest.trim_end().split_once(' ')?;
    let mode = u32::from_str_radix(mode, 8).ok().filter(|m| *m <= 0o7777 && mode.len() >= 3)?;
    (!name.trim().is_empty()).then_some((base64, mode, name.trim()))
}

fn uue(text: &str) -> Result<Found, String> {
    let mut found = Found::list(Listing::default());
    let mut listing = Listing::default();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some((base64, mode, name)) = uu_begin(line) else { continue };
        let mut bytes = Vec::new();
        let mut closed = false;
        for line in lines.by_ref() {
            if line == "end" || line == "====" {
                closed = true;
                break;
            }
            if base64 {
                bytes.extend(util::unbase64(line.trim()).ok_or("its Base64 lines hold a character that is none")?);
                continue;
            }
            // A line: its length as one character, then four characters
            // for every three bytes; a backquote is a zero.
            let raw = line.as_bytes();
            let six = |c: u8| (c.wrapping_sub(32)) & 63;
            let want = raw.first().map_or(0, |c| usize::from(six(*c)));
            let mut out = Vec::with_capacity(want);
            for quad in raw.get(1..).unwrap_or_default().chunks(4) {
                let q = [0, 1, 2, 3].map(|i| six(quad.get(i).copied().unwrap_or(b' ')));
                out.extend_from_slice(&[q[0] << 2 | q[1] >> 4, q[1] << 4 | q[2] >> 2, q[2] << 6 | q[3]]);
            }
            out.truncate(want);
            bytes.extend(out);
            if bytes.len() as u64 > util::EXPAND_CAP {
                return Err("it would decode past the cap".into());
            }
        }
        let item = Item {
            name: name.to_string(),
            packed: 0,
            method: if base64 { "Base64".into() } else { "uuencode".into() },
            mode: found::mode(mode | 0o100000),
            extra: if closed { String::new() } else { "cut: no end line".into() },
            ..Item::default()
        };
        decoded(&mut found, &mut listing, item, &bytes);
    }
    if listing.entries.is_empty() {
        return Err("no `begin` line: not a uuencoded file".into());
    }
    listing.packed = text.len() as u64;
    if let Shape::List(l, _) = &mut found.shape {
        *l = listing;
    }
    Ok(found)
}

fn b64(raw: &[u8], name: &str) -> Result<Found, String> {
    let text = String::from_utf8_lossy(raw);
    // A data: URL's or a PEM block's body is the same alphabet; here the
    // whole file must be it.
    let body: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = util::unbase64(&body.replace('-', "+").replace('_', "/")).filter(|b| !b.is_empty() || body.is_empty());
    let bytes = bytes.ok_or("not Base64: it holds characters outside the alphabet")?;
    let mut found = Found::list(Listing::default());
    let mut listing = Listing::default();
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    decoded(
        &mut found,
        &mut listing,
        Item { name: stem.to_string(), method: "Base64".into(), ..Item::default() },
        &bytes,
    );
    listing.packed = raw.len() as u64;
    if let Shape::List(l, _) = &mut found.shape {
        *l = listing;
    }
    Ok(found)
}

/// A `key=value` of a yEnc control line; `name` runs to the line's end.
fn y_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let at = line.find(&format!(" {key}="))? + key.len() + 2;
    let rest = &line[at..];
    Some(if key == "name" { rest.trim_end() } else { rest.split(' ').next().unwrap_or("").trim_end() })
}

fn yenc(b: &[u8]) -> Result<Found, String> {
    let mut found = Found::list(Listing::default());
    let mut listing = Listing::default();
    let mut lines = b.split(|c| *c == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    while let Some(line) = lines.next() {
        if !line.starts_with(b"=ybegin ") {
            continue;
        }
        let head = String::from_utf8_lossy(line).into_owned();
        let (mut bytes, mut part, mut end) = (Vec::new(), String::new(), None);
        for line in lines.by_ref() {
            if line.starts_with(b"=ypart ") {
                part = String::from_utf8_lossy(line).into_owned();
            } else if line.starts_with(b"=yend") {
                end = Some(String::from_utf8_lossy(line).into_owned());
                break;
            } else {
                // Each byte is 42 too high; `=` escapes one that is 64 higher still.
                let mut escaped = false;
                for c in line {
                    match (*c, escaped) {
                        (b'=', false) => escaped = true,
                        (c, true) => {
                            bytes.push(c.wrapping_sub(106));
                            escaped = false;
                        }
                        (c, false) => bytes.push(c.wrapping_sub(42)),
                    }
                }
                if bytes.len() as u64 > util::EXPAND_CAP {
                    return Err("it would decode past the cap".into());
                }
            }
        }
        let mut notes = Vec::new();
        if let (Some(n), Some(total)) = (y_field(&head, "part"), y_field(&head, "total")) {
            notes.push(format!("part {n} of {total}"));
        } else if let Some(n) = y_field(&head, "part") {
            notes.push(format!("part {n}"));
        }
        if let (Some(from), Some(to)) = (y_field(&part, "begin"), y_field(&part, "end")) {
            notes.push(format!("bytes {from}–{to} of {}", y_field(&head, "size").unwrap_or("?")));
        }
        // The checksum of what was decoded: the part's, else the file's.
        let said = end.as_deref().and_then(|e| y_field(e, "pcrc32").or_else(|| y_field(e, "crc32")));
        notes.push(match said.and_then(|s| u32::from_str_radix(s, 16).ok()) {
            Some(crc) if crc == found::crc32(&bytes) => "CRC-32 matches".into(),
            Some(_) => "CRC-32 does not match: damaged".into(),
            None if end.is_none() => "cut: no =yend line".into(),
            None => "no checksum".into(),
        });
        let item = Item {
            name: y_field(&head, "name").unwrap_or("").to_string(),
            method: "yEnc".into(),
            extra: notes.join(", "),
            ..Item::default()
        };
        decoded(&mut found, &mut listing, item, &bytes);
    }
    if listing.entries.is_empty() {
        return Err("no `=ybegin` line: not a yEnc file".into());
    }
    listing.packed = b.len() as u64;
    if let Shape::List(l, _) = &mut found.shape {
        *l = listing;
    }
    Ok(found)
}

// ---- BinHex 4.0 ----

fn hqx(b: &[u8]) -> Result<Found, String> {
    const ALPHABET: &[u8; 64] = b"!\"#$%&'()*+,-012345689@ABCDEFGHIJKLMNPQRSTUVXYZ[`abcdefhijklmpqr";
    let cut = || "the BinHex data is cut".to_string();
    let marker = b.windows(HQX.len()).position(|w| w == HQX).ok_or("no BinHex header line")?;
    let start = marker + b[marker..].iter().position(|c| *c == b':').ok_or_else(cut)? + 1;
    // Six bits a character, between two colons; then runs: a byte, 0x90
    // and a count repeat the byte (0x90 0x00 is a literal 0x90).
    let (mut packed, mut acc, mut bits) = (Vec::new(), 0u32, 0u32);
    for c in &b[start..] {
        match c {
            b':' => break,
            b'\r' | b'\n' | b' ' | b'\t' => continue,
            c => {
                let v = ALPHABET.iter().position(|a| a == c).ok_or("a character outside the BinHex alphabet")? as u32;
                acc = acc << 6 | v;
                bits += 6;
                if bits >= 8 {
                    bits -= 8;
                    packed.push((acc >> bits) as u8);
                }
            }
        }
    }
    let mut raw: Vec<u8> = Vec::with_capacity(packed.len());
    let mut i = 0;
    while i < packed.len() {
        match (packed[i], packed.get(i + 1)) {
            (0x90, Some(0)) => raw.push(0x90),
            (0x90, Some(n)) => {
                let last = *raw.last().ok_or_else(cut)?;
                raw.extend(std::iter::repeat_n(last, usize::from(*n) - 1));
            }
            (0x90, None) => break,
            (c, _) => {
                raw.push(c);
                i += 1;
                continue;
            }
        }
        i += 2;
        if raw.len() as u64 > util::EXPAND_CAP {
            return Err("it would decode past the cap".into());
        }
    }
    // The header: the name, the Finder's type and creator, both forks' lengths.
    let name_len = usize::from(*raw.first().ok_or_else(cut)?);
    let h = found::span(&raw, 1 + name_len, 21).ok_or_else(cut)?;
    let (data_len, rsrc_len) = (be(h, 11, 4).unwrap_or(0) as usize, be(h, 15, 4).unwrap_or(0) as usize);
    let name = found::cp437(&raw[1..1 + name_len]);
    let code = |c: &[u8]| {
        c.iter().map(|x| if x.is_ascii_graphic() || *x == b' ' { *x as char } else { '?' }).collect::<String>()
    };
    let mut found = Found::list(Listing::default());
    found.both("name", &name);
    found.kv("type", code(&h[1..5]));
    found.kv("creator", code(&h[5..9]));
    let mut listing = Listing::default();
    let data_at = 1 + name_len + 21;
    let data = raw.get(data_at..data_at + data_len).unwrap_or(&raw[data_at.min(raw.len())..]);
    if data.len() < data_len {
        found.note("the data fork is cut short");
    }
    decoded(
        &mut found,
        &mut listing,
        Item { name, method: "BinHex".into(), extra: "data fork".into(), ..Item::default() },
        data,
    );
    if rsrc_len > 0 {
        let item = Item {
            name: "(resource fork)".into(),
            size: rsrc_len as u64,
            method: "BinHex".into(),
            extra: "icons, code and other Mac resources".into(),
            ..Item::default()
        };
        found::add(&mut listing, item);
    }
    listing.packed = b.len() as u64;
    if let Shape::List(l, _) = &mut found.shape {
        *l = listing;
    }
    Ok(found)
}

// ---- PAR2 ----

fn par2(src: &Src) -> Result<Found, String> {
    let mut found = Found::default();
    let mut listing = Listing::default();
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let (mut pos, mut recovery, mut packets) = (0u64, 0u64, 0u64);
    // Packets: a magic, a length, two digests, a 16-byte type, the body.
    // Recovery data is passed over, never read.
    while let Some(h) = src.exact(pos, 64).filter(|h| h.starts_with(b"PAR2\0PKT")) {
        let len = le(&h, 8, 8).unwrap_or(0);
        if len < 64 || !len.is_multiple_of(4) || packets > 1 << 22 {
            break;
        }
        packets += 1;
        match &h[48..64] {
            b"PAR 2.0\0FileDesc" => {
                let body = src.at(pos + 64, (len - 64).min(1 << 16) as usize);
                if let Some(id) = body.get(..16).filter(|id| !seen.iter().any(|s| s == id)) {
                    seen.push(id.to_vec());
                    let item = Item {
                        name: found::cstr(body.get(56..).unwrap_or_default()),
                        size: le(&body, 48, 8).unwrap_or(0),
                        method: "protected".into(),
                        extra: format!("MD5 {}", found::hex(body.get(16..32).unwrap_or_default())),
                        ..Item::default()
                    };
                    found::add(&mut listing, item);
                }
            }
            b"PAR 2.0\0Main\0\0\0\0" => {
                let body = src.at(pos + 64, 12);
                if found.meta.iter().all(|(k, _)| k != "slice size") {
                    found.kv("slice size", util::size(le(&body, 0, 8).unwrap_or(0)));
                    found.kv("files in the set", le(&body, 8, 4).unwrap_or(0).to_string());
                }
            }
            b"PAR 2.0\0RecvSlic" => recovery += 1,
            b"PAR 2.0\0Creator\0" => {
                let body = src.at(pos + 64, (len - 64).min(256) as usize);
                if found.meta.iter().all(|(k, _)| k != "created by") {
                    found.kv_some("created by", found::cstr(&body));
                }
            }
            _ => {}
        }
        pos = match pos.checked_add(len) {
            Some(p) => p,
            None => break,
        };
    }
    if packets == 0 {
        return Err("no PAR2 packet: not a PAR2 file".into());
    }
    found.both("recovery blocks", recovery.to_string());
    found.kv("set id", found::hex(&src.at(32, 16)));
    found.note(if recovery == 0 {
        "an index file: it names and checks the files; the recovery blocks are in the volume files beside it"
    } else {
        "the files this set protects are listed; they are beside this file, not in it"
    });
    // The files are elsewhere: no packed size to compare with.
    listing.packed = 0;
    found.shape = Shape::List(listing, None);
    Ok(found)
}

// ---- NZB ----

/// An XML attribute's value in a tag's text.
pub(crate) fn attr<'a>(tag: &'a str, name: &str) -> &'a str {
    let key = format!("{name}=\"");
    // The whole name: `version`, not the end of `format-version`.
    let whole = |at: usize| !tag[..at].ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_' || c == ':');
    let at = tag.match_indices(&key).map(|(at, _)| at).find(|at| whole(*at));
    at.and_then(|at| tag[at + key.len()..].split('"').next()).unwrap_or("")
}

/// The usual XML entities, undone.
pub(crate) fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&apos;", "'").replace("&amp;", "&")
}

fn nzb(text: &str) -> Found {
    let mut found = Found::default();
    let mut listing = Listing::default();
    let mut groups_all: Vec<String> = Vec::new();
    for file in text.split("<file ").skip(1) {
        let (tag, body) = file.split_once('>').unwrap_or((file, ""));
        let body = body.split("</file>").next().unwrap_or("");
        let between = |open: &str, close: &str| -> Vec<&str> {
            body.split(open).skip(1).filter_map(|s| s.split(close).next()).collect()
        };
        let groups: Vec<String> = between("<group>", "</group>").iter().map(|g| g.trim().to_string()).collect();
        for g in &groups {
            if !groups_all.contains(g) && groups_all.len() < 50 {
                groups_all.push(g.clone());
            }
        }
        let segments: Vec<u64> = body
            .split("<segment ")
            .skip(1)
            .map(|s| attr(s.split('>').next().unwrap_or(""), "bytes").parse().unwrap_or(0))
            .collect();
        let size: u64 = segments.iter().sum();
        if found::full(&listing) {
            found::tally(&mut listing, size, 0);
            continue;
        }
        // The subject usually quotes the file's name.
        let subject = unescape(attr(tag, "subject"));
        let name = subject.split('"').nth(1).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or(subject);
        found::add(
            &mut listing,
            Item {
                name,
                size,
                method: format!("{} segments", segments.len()),
                time: found::unix(attr(tag, "date").parse().unwrap_or(0)),
                owner: unescape(attr(tag, "poster")),
                extra: groups.join(", "),
                ..Item::default()
            },
        );
    }
    for meta in text.split("<meta ").skip(1).take(20) {
        let (tag, value) = meta.split_once('>').unwrap_or((meta, ""));
        found.kv_some(attr(tag, "type"), unescape(value.split('<').next().unwrap_or("")));
    }
    found.kv("newsgroups", groups_all.join(", "));
    found.note("an index of Usenet posts: the files are downloaded from the newsgroups, they are not in this file");
    found.shape = Shape::List(listing, None);
    found
}

// ---- WARC ----

fn warc(src: &Src) -> Result<Found, String> {
    let mut found = Found::default();
    let mut listing = Listing::default();
    let (mut pos, mut kinds) = (0u64, std::collections::BTreeMap::<String, usize>::new());
    // Records: a version line, headers, a blank line, then as many bytes
    // as Content-Length says and two line ends.
    while listing.members < 4_000_000 {
        let h = src.at(pos, 16 << 10);
        if !h.starts_with(b"WARC/") {
            break;
        }
        let Some(end) = h
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|i| i + 4)
            .or_else(|| h.windows(2).position(|w| w == b"\n\n").map(|i| i + 2))
        else {
            break;
        };
        let head = String::from_utf8_lossy(&h[..end]);
        let get = |key: &str| {
            head.lines()
                .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.trim()))
                .unwrap_or("")
        };
        let size: u64 = get("Content-Length").parse().unwrap_or(0);
        let kind = get("WARC-Type").to_string();
        *kinds.entry(kind.clone()).or_default() += 1;
        if kind == "warcinfo" && found.meta.is_empty() {
            let body = src.at(pos + end as u64, (size as usize).min(8192));
            let body = String::from_utf8_lossy(&body);
            for key in ["software", "format", "isPartOf", "description", "operator", "hostname"] {
                found.kv_some(key, body.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':')).unwrap_or(""));
            }
        }
        if found::full(&listing) {
            found::tally(&mut listing, size, size);
        } else {
            let uri = get("WARC-Target-URI").trim_matches(['<', '>']);
            found::add(
                &mut listing,
                Item {
                    name: if uri.is_empty() { format!("({kind})") } else { uri.to_string() },
                    size,
                    packed: size,
                    method: kind,
                    time: get("WARC-Date").to_string(),
                    extra: get("Content-Type").to_string(),
                    ..Item::default()
                },
            );
        }
        pos = match pos.checked_add(end as u64).and_then(|p| p.checked_add(size)).and_then(|p| p.checked_add(4)) {
            Some(p) if p < src.size => p,
            _ => break,
        };
    }
    if listing.members == 0 {
        return Err("no WARC record: not a web archive".into());
    }
    found.kv("WARC version", String::from_utf8_lossy(&src.at(5, 3)).trim().to_string());
    found.kv("records", kinds.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", "));
    found.shape = Shape::List(listing, None);
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::Back;

    fn open(id: &str, name: &str, bytes: &[u8]) -> Found {
        let back = Back::Mem(bytes.to_vec());
        read(id, &Src::of(&back, name)).unwrap().unwrap()
    }

    fn meta<'a>(f: &'a Found, k: &str) -> &'a str {
        f.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    #[test]
    fn a_checksum_list_is_a_table_of_files_and_digests() {
        let md5 = "d41d8cd98f00b204e9800998ecf8427e";
        let sha = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let text = format!(
            "# made today\n{md5}  empty.txt\n{sha} *dir/with space.bin\nSHA256 (bsd file) = {sha}\nnot a line\n"
        );
        let f = open("sums", "SHA256SUMS", text.as_bytes());
        let Shape::Table { rows, total, .. } = &f.shape else { panic!("not a table") };
        assert_eq!((*total, rows[0].join("|")), (3, format!("empty.txt|{md5}|MD5")));
        assert_eq!(
            (rows[1][0].as_str(), rows[1][2].as_str(), rows[2][0].as_str(), rows[2][2].as_str()),
            ("dir/with space.bin", "SHA-256", "bsd file", "SHA256")
        );
        assert_eq!((meta(&f, "algorithm"), meta(&f, "comment")), ("MD5, SHA-256, SHA256", "made today"));
        assert!(f.notes[0].starts_with("1 line "), "{:?}", f.notes);
        let sfv = "; Generated by a tool\nfile one.bin 1A2B3C4D\nb.txt deadbeef\n";
        let f = open("sfv", "a.sfv", sfv.as_bytes());
        let Shape::Table { rows, .. } = &f.shape else { panic!("not a table") };
        assert_eq!(rows[0].join("|"), "file one.bin|1a2b3c4d|CRC-32");
        // Detection: every line must be one; prose is not.
        assert_eq!(text_id(&format!("{md5}  a\n{md5}  b\n")), Some("sums"));
        assert_eq!(text_id(sfv), Some("sfv"));
        assert_eq!(text_id("hello world 12345678\n"), None);
        assert_eq!(text_id(&format!("{md5}  a\nand some prose\n")), None);
    }

    fn text_id(t: &str) -> Option<&'static str> {
        text(t).map(|((id, _), _)| id)
    }

    #[test]
    fn a_uuencoded_file_is_decoded_and_named() {
        // What `uuencode` makes of "hello world\n" called notes.txt.
        let uu = "begin 644 notes.txt\n,:&5L;&\\@=V]R;&0*\n`\nend\n";
        assert_eq!(magic(uu.as_bytes()).unwrap().0, "uue");
        let f = open("uue", "a.uu", uu.as_bytes());
        let Shape::List(l, peek) = &f.shape else { panic!("not a listing") };
        assert_eq!(
            (l.entries[0].name.as_str(), l.entries[0].size, l.entries[0].method.as_str()),
            ("notes.txt", 12, "uuencode")
        );
        assert_eq!(l.entries[0].note, "-rw-r--r-- · holds Plain text");
        assert_eq!(peek.as_ref().unwrap().text, "hello world");
        let b = "begin-base64 600 a.bin\naGVsbG8=\n====\n";
        let f = open("uue", "a.uu", b.as_bytes());
        assert_eq!(
            (f.listing().unwrap().entries[0].size, f.listing().unwrap().entries[0].method.as_str()),
            (5, "Base64")
        );
        assert!(magic(b"begin the story\n").is_none() && magic(b"begin 644\n").is_none());
        let f = open("b64", "photo.png.b64", b"iVBORw0KGgoAAAAN\nSUhEUgAAAAEAAAAB\n");
        assert_eq!(f.listing().unwrap().entries[0].name, "photo.png");
        assert!(f.listing().unwrap().entries[0].note.contains("PNG"));
        let back = Back::Mem(b"not base64 at all!".to_vec());
        assert!(read("b64", &Src::of(&back, "a.b64")).unwrap().is_err());
    }

    #[test]
    fn a_yenc_post_is_decoded_and_checked() {
        let data = b"hello\0=\r\nworld";
        let mut body = Vec::new();
        for c in data {
            let e = c.wrapping_add(42);
            if matches!(e, 0 | b'\n' | b'\r' | b'=') {
                body.extend_from_slice(&[b'=', e.wrapping_add(64)]);
            } else {
                body.push(e);
            }
        }
        let crc = found::crc32(data);
        let post = [
            format!("=ybegin line=128 size={} name=my file.bin\r\n", data.len()).into_bytes(),
            body,
            format!("\r\n=yend size={} crc32={crc:08x}\r\n", data.len()).into_bytes(),
        ]
        .concat();
        assert_eq!(magic(&post).unwrap().0, "yenc");
        let f = open("yenc", "a.ync", &post);
        let e = &f.listing().unwrap().entries[0];
        assert_eq!((e.name.as_str(), e.size), ("my file.bin", data.len() as u64));
        assert!(e.note.starts_with("CRC-32 matches"), "{}", e.note);
        let mut bad = post.clone();
        bad[50] ^= 1;
        assert!(open("yenc", "a.ync", &bad).listing().unwrap().entries[0].note.contains("does not match"));
    }

    /// A BinHex file made as the format says: header, forks and their
    /// CRC fields, run-length packed, six bits a character.
    #[test]
    fn a_binhex_file_names_its_type_and_forks() {
        const ALPHABET: &[u8; 64] = b"!\"#$%&'()*+,-012345689@ABCDEFGHIJKLMNPQRSTUVXYZ[`abcdefhijklmpqr";
        let mut raw = vec![8];
        raw.extend_from_slice(b"note.txt\0TEXTttxt\0\0");
        raw.extend_from_slice(&11u32.to_be_bytes());
        raw.extend_from_slice(&4u32.to_be_bytes());
        raw.extend_from_slice(b"\0\0hello\x90world\0\0rsrc\0\0");
        // A literal 0x90 is escaped; nothing else is run-packed here.
        let packed: Vec<u8> = raw.iter().flat_map(|c| if *c == 0x90 { vec![0x90, 0] } else { vec![*c] }).collect();
        let mut text = b"(This file must be converted with BinHex 4.0)\r\n:".to_vec();
        let (mut acc, mut bits) = (0u32, 0);
        for c in &packed {
            acc = acc << 8 | u32::from(*c);
            bits += 8;
            while bits >= 6 {
                bits -= 6;
                text.push(ALPHABET[(acc >> bits & 63) as usize]);
            }
        }
        if bits > 0 {
            text.push(ALPHABET[(acc << (6 - bits) & 63) as usize]);
        }
        text.extend_from_slice(b":\r\n");
        assert_eq!(magic(&text).unwrap().0, "hqx");
        let f = open("hqx", "a.hqx", &text);
        let l = f.listing().unwrap();
        assert_eq!((l.entries[0].name.as_str(), l.entries[0].size, l.entries[1].size), ("note.txt", 11, 4));
        assert_eq!((meta(&f, "type"), meta(&f, "creator")), ("TEXT", "ttxt"));
        for cut in 0..text.len() {
            let back = Back::Mem(text[..cut].to_vec());
            _ = read("hqx", &Src::of(&back, "a.hqx")).unwrap();
        }
    }

    #[test]
    fn a_par2_set_lists_the_files_it_protects() {
        let packet = |kind: &[u8; 16], body: &[u8]| {
            let mut p = b"PAR2\0PKT".to_vec();
            p.extend_from_slice(&((64 + body.len()) as u64).to_le_bytes());
            p.extend_from_slice(&[1; 16]);
            p.extend_from_slice(&[2; 16]);
            p.extend_from_slice(kind);
            p.extend_from_slice(body);
            p
        };
        let desc = [&[7u8; 16][..], &[8; 16], &[9; 16], &4096u64.to_le_bytes(), b"movie.mkv\0\0\0"].concat();
        let main = [&2048u64.to_le_bytes()[..], &1u32.to_le_bytes()].concat();
        let set = [
            packet(b"PAR 2.0\0Main\0\0\0\0", &main),
            packet(b"PAR 2.0\0FileDesc", &desc),
            packet(b"PAR 2.0\0FileDesc", &desc),
            packet(b"PAR 2.0\0RecvSlic", &[0; 8]),
            packet(b"PAR 2.0\0RecvSlic", &[0; 8]),
            packet(b"PAR 2.0\0Creator\0", b"a tool 1.0\0\0"),
        ]
        .concat();
        assert_eq!(magic(&set).unwrap().0, "par2");
        let f = open("par2", "a.par2", &set);
        let l = f.listing().unwrap();
        assert_eq!((l.members, l.entries[0].name.as_str(), l.entries[0].size), (1, "movie.mkv", 4096));
        assert_eq!(
            (meta(&f, "recovery blocks"), meta(&f, "slice size"), meta(&f, "created by")),
            ("2", "2.0 KB", "a tool 1.0")
        );
        for cut in 0..set.len() {
            let back = Back::Mem(set[..cut].to_vec());
            _ = read("par2", &Src::of(&back, "a.par2")).unwrap();
        }
    }

    #[test]
    fn an_nzb_lists_its_files_with_their_sizes() {
        let xml = r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
<head><meta type="title">A title</meta></head>
<file poster="a &lt;a@example.org&gt;" date="86400" subject="[1/2] - &quot;file.rar&quot; yEnc (1/2)">
<groups><group>alt.binaries.test</group></groups>
<segments><segment bytes="1000" number="1">a@b</segment><segment bytes="500" number="2">c@d</segment></segments></file></nzb>"#;
        assert_eq!(refine("xml", xml.as_bytes()).unwrap().0, "nzb");
        let f = open("nzb", "a.nzb", xml.as_bytes());
        let e = &f.listing().unwrap().entries[0];
        assert_eq!((e.name.as_str(), e.size, e.method.as_str()), ("file.rar", 1500, "2 segments"));
        assert_eq!(e.note, "1970-01-02 00:00:00 UTC · a <a@example.org> · alt.binaries.test");
        assert_eq!((meta(&f, "title"), meta(&f, "newsgroups")), ("A title", "alt.binaries.test"));
    }

    #[test]
    fn a_warc_lists_its_records() {
        let record = |kind: &str, uri: &str, body: &str| {
            let uri = if uri.is_empty() { String::new() } else { format!("WARC-Target-URI: {uri}\r\n") };
            format!(
                "WARC/1.0\r\nWARC-Type: {kind}\r\n{uri}WARC-Date: 2024-01-02T03:04:05Z\r\nContent-Type: application/http\r\nContent-Length: {}\r\n\r\n{body}\r\n\r\n",
                body.len()
            )
        };
        let w = [
            record("warcinfo", "", "software: a crawler 1.0\r\nformat: WARC File Format 1.0\r\n"),
            record("response", "https://example.org/", "HTTP/1.1 200 OK\r\n\r\nhi"),
            record("request", "https://example.org/", "GET / HTTP/1.1\r\n\r\n"),
        ]
        .concat();
        assert_eq!(magic(w.as_bytes()).unwrap().0, "warc");
        let f = open("warc", "a.warc", w.as_bytes());
        let l = f.listing().unwrap();
        assert_eq!(
            (l.members, l.entries[1].name.as_str(), l.entries[1].size, l.entries[1].method.as_str()),
            (3, "https://example.org/", 21, "response")
        );
        assert_eq!(l.entries[1].note, "2024-01-02T03:04:05Z · application/http");
        assert_eq!((meta(&f, "software"), meta(&f, "records")), ("a crawler 1.0", "1 request, 1 response, 1 warcinfo"));
        for cut in 0..w.len() {
            let back = Back::Mem(w.as_bytes()[..cut].to_vec());
            _ = read("warc", &Src::of(&back, "a.warc")).unwrap();
        }
    }
}
