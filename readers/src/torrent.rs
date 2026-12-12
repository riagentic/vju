//! BitTorrent: a `.torrent` as what it would fetch — its name, its files
//! as a listing, its piece size, its trackers by tier, its info-hash
//! (computed here) and its magnet link; magnet links themselves; and a
//! client's resume file as its facts.

use crate::registry::{self, Format};
use crate::schema::{Body, Card, Doc, Entry, MEMBER_CAP, Node};
use crate::util;
use std::path::Path;

/// Read a file of the BitTorrent family.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("torrent").unwrap());
    let bytes = crate::read_file(path)?;
    let doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    if fmt.id == "magnet" {
        return magnets(doc, fmt, &String::from_utf8_lossy(&bytes));
    }
    let (value, _) = bencode(&bytes, 0, 0).ok_or("not bencoded: the file is cut or not a torrent")?;
    match fmt.id {
        "fastresume" => resume(doc, fmt, &value),
        _ => torrent(doc, fmt, &bytes, &value),
    }
}

/// One bencoded value. A dictionary keeps where each value stands in
/// the file: the info-hash is a hash of the `info` value's own bytes.
#[derive(Debug)]
enum B<'a> {
    Bytes(&'a [u8]),
    Int(i64),
    List(Vec<B<'a>>),
    Dict(Vec<(&'a [u8], B<'a>, std::ops::Range<usize>)>),
}

/// The deepest a bencode nest may go: a real torrent's deepest is a v2
/// file tree, a few levels per folder. Past this the file is not a
/// torrent but a stack bomb — each level is a stack frame, and the
/// parser refuses it as "not bencoded" instead of running into it.
const MAX_DEPTH: usize = 64;

fn bencode(b: &[u8], at: usize, depth: usize) -> Option<(B<'_>, usize)> {
    if depth >= MAX_DEPTH {
        return None;
    }
    match *b.get(at)? {
        b'i' => {
            let end = at + b[at..].iter().position(|c| *c == b'e')?;
            let n = std::str::from_utf8(&b[at + 1..end]).ok()?.parse().ok()?;
            Some((B::Int(n), end + 1))
        }
        b'l' => {
            let mut out = Vec::new();
            let mut p = at + 1;
            while *b.get(p)? != b'e' {
                let (v, next) = bencode(b, p, depth + 1)?;
                out.push(v);
                p = next;
            }
            Some((B::List(out), p + 1))
        }
        b'd' => {
            let mut out = Vec::new();
            let mut p = at + 1;
            while *b.get(p)? != b'e' {
                let (B::Bytes(k), next) = bencode(b, p, depth + 1)? else { return None };
                let (v, end) = bencode(b, next, depth + 1)?;
                out.push((k, v, next..end));
                p = end;
            }
            Some((B::Dict(out), p + 1))
        }
        b'0'..=b'9' => {
            let colon = at + b[at..].iter().take(20).position(|c| *c == b':')?;
            let len: usize = std::str::from_utf8(&b[at..colon]).ok()?.parse().ok()?;
            let start = colon + 1;
            Some((B::Bytes(b.get(start..start.checked_add(len)?)?), start + len))
        }
        _ => None,
    }
}

impl<'a> B<'a> {
    fn get(&self, key: &str) -> Option<&B<'a>> {
        match self {
            B::Dict(d) => d.iter().find(|(k, ..)| *k == key.as_bytes()).map(|(_, v, _)| v),
            _ => None,
        }
    }

    /// Where the value of `key` stands in the file.
    fn span(&self, key: &str) -> Option<std::ops::Range<usize>> {
        match self {
            B::Dict(d) => d.iter().find(|(k, ..)| *k == key.as_bytes()).map(|(.., r)| r.clone()),
            _ => None,
        }
    }

    fn text(&self) -> String {
        match self {
            B::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
            B::Int(n) => n.to_string(),
            _ => String::new(),
        }
    }

    fn num(&self) -> u64 {
        match self {
            B::Int(n) => (*n).max(0) as u64,
            _ => 0,
        }
    }

    fn list(&self) -> &[B<'a>] {
        match self {
            B::List(l) => l,
            _ => &[],
        }
    }
}

/// Bytes as lowercase hex.
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// SHA-1 (FIPS 180-4): what a v1 info-hash is.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];
    let mut msg = data.to_vec();
    msg.push(0x80);
    msg.resize((msg.len() + 8).next_multiple_of(64), 0);
    let n = msg.len();
    msg[n - 8..].copy_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, c) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*c);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => ((b & c) | (!b & d), 0x5a82_7999),
                1 => (b ^ c ^ d, 0x6ed9_eba1),
                2 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6u32),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

/// SHA-256 (FIPS 180-4): what a v2 info-hash is.
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
        0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
        0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
        0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
        0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
        0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] =
        [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    msg.push(0x80);
    msg.resize((msg.len() + 8).next_multiple_of(64), 0);
    let n = msg.len();
    msg[n - 8..].copy_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, c) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*c);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            v = [t1.wrapping_add(s0.wrapping_add(maj)), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (x, y) in h.iter_mut().zip(v) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 32];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

/// A value for a URL's query: everything but the unreserved characters
/// percent-encoded.
fn query(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A listing's running totals: the files kept, and every file counted.
#[derive(Default)]
struct Files {
    entries: Vec<Entry>,
    count: usize,
    size: u64,
    padding: usize,
}

impl Files {
    fn add(&mut self, name: String, size: u64) {
        self.count += 1;
        self.size = self.size.saturating_add(size);
        if self.entries.len() < MEMBER_CAP {
            self.entries.push(Entry { name, size, ..Entry::default() });
        }
    }
}

/// A v2 file tree's files: a folder is a dictionary of names, a file is
/// one whose only key is the empty one.
fn tree(node: &B, path: &str, files: &mut Files, depth: usize) {
    let B::Dict(d) = node else { return };
    for (name, v, _) in d {
        if name.is_empty() {
            files.add(path.to_string(), v.get("length").map_or(0, B::num));
        } else if depth < MAX_DEPTH {
            let name = String::from_utf8_lossy(name);
            let path = if path.is_empty() { name.into_owned() } else { format!("{path}/{name}") };
            tree(v, &path, files, depth + 1);
        }
    }
}

/// A `.torrent`: its files as a listing, the rest as its facts.
fn torrent(mut doc: Doc, fmt: &Format, bytes: &[u8], root: &B) -> Result<Doc, String> {
    let info = root
        .get("info")
        .filter(|i| matches!(i, B::Dict(_)))
        .ok_or("no info dictionary: this bencoded file is not a torrent")?;
    let name = info.get("name.utf-8").or(info.get("name")).map(B::text).unwrap_or_default();
    let v1 = info.get("pieces").is_some();
    let v2 = info.get("meta version").map(B::num) == Some(2) || info.get("file tree").is_some();
    let mut files = Files::default();
    if let Some(list) = info.get("files").filter(|_| v1 || !v2) {
        for f in list.list() {
            let path = f
                .get("path.utf-8")
                .or(f.get("path"))
                .map(|p| p.list().iter().map(B::text).collect::<Vec<_>>().join("/"))
                .unwrap_or_default();
            // Padding between files is no file of the torrent's.
            if f.get("attr").is_some_and(|a| a.text().contains('p')) || path.contains("_____padding_file_") {
                files.padding += 1;
                continue;
            }
            files.add(if name.is_empty() { path } else { format!("{name}/{path}") }, f.get("length").map_or(0, B::num));
        }
    } else if let Some(t) = info.get("file tree") {
        tree(t, "", &mut files, 0);
        // A lone file is the torrent itself; more live under its name.
        if !(files.count == 1 && files.entries.first().is_some_and(|e| e.name == name)) && !name.is_empty() {
            for e in &mut files.entries {
                e.name = format!("{name}/{}", e.name);
            }
        }
    } else if let Some(len) = info.get("length") {
        files.add(name.clone(), len.num());
    }
    let span = root.span("info").and_then(|r| bytes.get(r));
    let hash1 = span.filter(|_| v1).map(|s| hex(&sha1(s)));
    let hash2 = span.filter(|_| v2).map(|s| hex(&sha256(s)));
    // Trackers, a tier a line: a client tries a tier's trackers together.
    let mut tiers: Vec<Vec<String>> = root
        .get("announce-list")
        .map(|l| l.list().iter().map(|t| t.list().iter().map(B::text).filter(|u| !u.is_empty()).collect()).collect())
        .unwrap_or_default();
    tiers.retain(|t: &Vec<String>| !t.is_empty());
    let announce = root.get("announce").map(B::text).filter(|a| !a.is_empty());
    if let Some(a) = announce.filter(|a| !tiers.iter().flatten().any(|u| u == a)) {
        tiers.insert(0, vec![a]);
    }
    let seeds: Vec<String> = match root.get("url-list") {
        Some(B::List(l)) => l.iter().map(B::text).collect(),
        Some(one) => vec![one.text()],
        None => Vec::new(),
    };
    let nodes: Vec<String> = root
        .get("nodes")
        .map(|l| {
            l.list()
                .iter()
                .filter_map(|n| Some(format!("{}:{}", n.list().first()?.text(), n.list().get(1)?.text())))
                .collect()
        })
        .unwrap_or_default();
    let piece = info.get("piece length").map_or(0, B::num);
    let pieces = match info.get("pieces") {
        Some(B::Bytes(p)) => p.len() / 20,
        _ if piece > 0 => files.size.div_ceil(piece) as usize,
        _ => 0,
    };
    let mut put = |k: &str, v: String| {
        if !v.trim().is_empty() {
            doc.meta.push(crate::schema::Meta::new(k, v.trim()));
        }
    };
    put("name", name.clone());
    put("content", util::size(files.size));
    put("files", files.count.to_string());
    put(
        "version",
        match (v1, v2) {
            (true, true) => "hybrid (v1 and v2)".into(),
            (false, true) => "v2".into(),
            _ => "v1".into(),
        },
    );
    put("info hash", hash1.clone().unwrap_or_default());
    put("info hash (v2)", hash2.clone().unwrap_or_default());
    put("pieces", if piece > 0 { format!("{pieces} of {}", util::size(piece)) } else { String::new() });
    if info.get("private").map(B::num) == Some(1) {
        put("private", "yes: only its own trackers, no DHT or peer exchange".into());
    }
    for (i, tier) in tiers.iter().enumerate().take(20) {
        put(
            &if tiers.len() == 1 { "tracker".to_string() } else { format!("trackers, tier {}", i + 1) },
            tier.join(" · "),
        );
    }
    put("web seeds", seeds.join(" · "));
    put("DHT nodes", nodes.join(" · "));
    put("created by", root.get("created by").map(B::text).unwrap_or_default());
    if let Some(t) = root.get("creation date").map(B::num).filter(|t| *t > 0) {
        put("created", crate::schema::utc(t as i64));
    }
    put("comment", root.get("comment.utf-8").or(root.get("comment")).map(B::text).unwrap_or_default());
    put("source", info.get("source").map(B::text).unwrap_or_default());
    put("publisher", info.get("publisher").map(B::text).unwrap_or_default());
    // The link that names the same content: both hashes when it has both.
    let mut magnet = String::from("magnet:?");
    magnet.extend(hash1.iter().map(|h| format!("xt=urn:btih:{h}&")));
    magnet.extend(hash2.iter().map(|h| format!("xt=urn:btmh:1220{h}&")));
    if hash1.is_some() || hash2.is_some() {
        magnet.push_str(&format!("dn={}", query(&name)));
        magnet.extend(tiers.iter().flatten().take(20).map(|t| format!("&tr={}", query(t))));
        put("magnet link", magnet);
    }
    if files.padding > 0 {
        doc = doc
            .note(format!("{} left out of the listing", util::counted(files.padding, "padding file", "padding files")));
    }
    if files.count > files.entries.len() {
        doc = doc.note(format!(
            "{} files: the first {} are listed; the totals are of them all",
            files.count,
            files.entries.len()
        ));
    }
    let what = if name.is_empty() { fmt.label().to_string() } else { name };
    Ok(doc
        .summary(format!("{what} · {} in {}", util::size(files.size), util::counted(files.count, "file", "files")))
        .body(Body::Archive { entries: files.entries, peek: None }))
}

/// A client's resume file (libtorrent, qBittorrent): where the download
/// lives and how far it is, as the client last wrote it.
fn resume(doc: Doc, fmt: &Format, root: &B) -> Result<Doc, String> {
    if !matches!(root, B::Dict(_)) {
        return Err("not a resume file: its bencoding is no dictionary".into());
    }
    let mut nodes = Vec::new();
    let text = |k: &str| root.get(k).map(B::text).unwrap_or_default();
    let name = [text("qBt-name"), text("name")].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
    let mut put = |label: &str, v: String| {
        if !v.is_empty() {
            nodes.push(Node::new(0, label, v));
        }
    };
    put("name", name.clone());
    put(
        "info hash",
        match root.get("info-hash") {
            Some(B::Bytes(h)) => hex(h),
            _ => String::new(),
        },
    );
    put(
        "info hash (v2)",
        match root.get("info-hash2") {
            Some(B::Bytes(h)) => hex(h),
            _ => String::new(),
        },
    );
    put("saved to", [text("qBt-savePath"), text("save_path")].into_iter().find(|n| !n.is_empty()).unwrap_or_default());
    put("category", text("qBt-category"));
    for (key, label) in [("total_downloaded", "downloaded"), ("total_uploaded", "uploaded")] {
        put(label, root.get(key).map(|v| util::size(v.num())).unwrap_or_default());
    }
    for (key, label) in [
        ("added_time", "added"),
        ("completed_time", "completed"),
        ("last_seen_complete", "last seen complete"),
        ("finished_time", ""),
    ] {
        if let Some(t) = root.get(key).map(B::num).filter(|t| *t > 0 && !label.is_empty()) {
            put(label, crate::schema::utc(t as i64));
        }
    }
    for (key, label) in [("active_time", "active for"), ("seeding_time", "seeding for")] {
        if let Some(t) = root.get(key).map(B::num).filter(|t| *t > 0) {
            put(label, format!("{} h {} min", t / 3600, t % 3600 / 60));
        }
    }
    for (key, label) in [
        ("paused", "paused"),
        ("auto_managed", "queued by the client"),
        ("seed_mode", "seed mode"),
        ("sequential_download", "in order"),
    ] {
        if let Some(v) = root.get(key) {
            put(label, if v.num() == 1 { "yes".into() } else { "no".into() });
        }
    }
    let pieces = match root.get("pieces") {
        Some(B::Bytes(p)) if !p.is_empty() => {
            format!("{} of {} held", p.iter().filter(|b| **b & 1 == 1).count(), p.len())
        }
        _ => String::new(),
    };
    put("pieces", pieces);
    let trackers: Vec<String> = root
        .get("trackers")
        .map(|l| l.list().iter().flat_map(|t| t.list().iter().map(B::text)).collect())
        .unwrap_or_default();
    if !trackers.is_empty() {
        nodes.push(Node::new(0, "trackers", trackers.len().to_string()));
        nodes.extend(trackers.iter().take(200).map(|t| Node::new(1, "tracker", t)));
    }
    if nodes.is_empty() {
        return Err("not a resume file: none of a resume file's keys are here".into());
    }
    let what = if name.is_empty() { fmt.label().to_string() } else { format!("{} · {name}", fmt.label()) };
    Ok(doc.summary(what).body(Body::Tree { nodes }))
}

/// Base32 (RFC 4648) as bytes: how an old magnet link writes its hash.
fn base32(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut n) = (0u32, 0);
    for c in s.bytes() {
        let v = match c.to_ascii_uppercase() {
            c @ b'A'..=b'Z' => c - b'A',
            c @ b'2'..=b'7' => c - b'2' + 26,
            _ => return None,
        };
        acc = acc << 5 | u32::from(v);
        n += 5;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
            acc &= (1 << n) - 1;
        }
    }
    Some(out)
}

/// Magnet links, one card each: what they name, by which hash, how big,
/// and where a client would ask.
fn magnets(doc: Doc, fmt: &Format, text: &str) -> Result<Doc, String> {
    let mut cards = Vec::new();
    for link in
        text.split_whitespace().filter(|l| l.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("magnet:?"))).take(1000)
    {
        let mut name = String::new();
        let mut lines = Vec::new();
        let mut trackers = Vec::new();
        for (k, v) in link[8..].split('&').filter_map(|p| p.split_once('=')) {
            let v = String::from_utf8_lossy(&crate::mime::percent(&v.replace('+', " "))).into_owned();
            // `tr.1`, `xt.2`: a numbered parameter is its plain one.
            let key = k.to_ascii_lowercase();
            let numbered = key.rsplit_once('.').filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            match numbered.map_or(key.as_str(), |(base, _)| base) {
                "dn" => name = v,
                "xt" => {
                    let lower = v.to_ascii_lowercase();
                    if let Some(h) = lower.strip_prefix("urn:btih:") {
                        // 40 hex digits, or the same 20 bytes in base32.
                        let h = if h.len() == 32 {
                            base32(h).map(|b| hex(&b)).unwrap_or(h.to_string())
                        } else {
                            h.to_string()
                        };
                        lines.push(format!("info hash: {h}"));
                    } else if let Some(h) = lower.strip_prefix("urn:btmh:1220") {
                        lines.push(format!("info hash (v2): {h}"));
                    } else {
                        lines.push(format!("names: {v}"));
                    }
                }
                "xl" => lines.push(format!("size: {}", v.parse().map_or(v.clone(), util::size))),
                "tr" => trackers.push(v),
                "ws" => lines.push(format!("web seed: {v}")),
                "xs" | "as" => lines.push(format!("source: {v}")),
                "kt" => lines.push(format!("keywords: {v}")),
                "x.pe" => lines.push(format!("peer: {v}")),
                "so" => lines.push(format!("files selected: {v}")),
                _ => {}
            }
        }
        lines.extend(trackers.iter().map(|t| format!("tracker: {t}")));
        let title = if name.is_empty() { "(no name: the link gives only a hash)".to_string() } else { name };
        cards.push(Card { kind: "magnet link".into(), title, lines });
    }
    if cards.is_empty() {
        return Err("no magnet link here: one begins `magnet:?`".into());
    }
    let what = match cards.as_slice() {
        [one] => one.title.clone(),
        many => util::counted(many.len(), "link", "links"),
    };
    Ok(doc
        .meta("links", cards.len().to_string())
        .summary(format!("{} · {what}", fmt.label()))
        .body(Body::Cards { cards }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta<'a>(doc: &'a Doc, k: &str) -> &'a str {
        doc.meta.iter().find(|m| m.k == k).map_or("", |m| m.v.as_str())
    }

    #[test]
    fn the_hashes_are_the_standard_ones() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        // Lengths at the padding's edges: the length field just fits, or needs a block more.
        assert_eq!(hex(&sha1(&[b'a'; 119])), "ee971065aaa017e0632a8ca6c77bb3bf8b1dfc56");
        assert_eq!(hex(&sha1(&[b'a'; 55])), "c1c8bbdc22796e28c0e15163d20899b65621d65a");
        assert_eq!(hex(&sha256(&[b'a'; 119])), "31eba51c313a5c08226adf18d4a359cfdfd8d2e816b13f4af952f7ea6584dcfb");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(
            hex(&base32("WFR7LV73FUO2IEKPV6WXBMBBIB7LP7ZG").unwrap()),
            "b163f5d7fb2d1da4114fafad70b021407eb7ff26"
        );
    }

    #[test]
    fn a_torrent_says_what_it_fetches_and_its_info_hash() {
        let b = b"d8:announce17:http://t.example/7:comment4:demo13:creation datei1796376600e4:infod6:lengthi1024e4:name4:test12:piece lengthi16384e6:pieces20:AAAAAAAAAAAAAAAAAAAAee";
        let p = crate::scratch::file("a.torrent", b);
        let doc = read(&p, Some("torrent")).unwrap();
        assert_eq!(doc.summary, "test · 1.0 KB in 1 file");
        // The hash is of the info dictionary's own bytes, as a client computes it.
        assert_eq!(meta(&doc, "info hash"), "b163f5d7fb2d1da4114fafad70b021407eb7ff26");
        assert_eq!(
            meta(&doc, "magnet link"),
            "magnet:?xt=urn:btih:b163f5d7fb2d1da4114fafad70b021407eb7ff26&dn=test&tr=http%3A%2F%2Ft.example%2F"
        );
        assert_eq!(
            (meta(&doc, "tracker"), meta(&doc, "pieces"), meta(&doc, "version")),
            ("http://t.example/", "1 of 16.0 KB", "v1")
        );
        assert_eq!((meta(&doc, "created"), meta(&doc, "comment")), ("2026-12-04 09:30:00 UTC", "demo"));
        let Body::Archive { entries, .. } = &doc.body else { panic!("no listing") };
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("test", 1024));
    }

    #[test]
    fn many_files_tiers_seeds_and_the_private_flag_are_read() {
        let b = b"d13:announce-listll14:http://a.test/14:http://b.test/el13:udp://c.test/ee4:infod5:filesld6:lengthi10e4:pathl3:sub5:a.txteed4:attr1:p6:lengthi6e4:pathl4:.padeed6:lengthi20e4:pathl5:b.bineee4:name3:top12:piece lengthi16e6:pieces40:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA7:privatei1ee5:nodesll9:127.0.0.1i6881eee8:url-list19:http://seed.test/x/e";
        let p = crate::scratch::file("b.torrent", b);
        let doc = read(&p, Some("torrent")).unwrap();
        assert_eq!(doc.summary, "top · 30 B in 2 files");
        assert_eq!(meta(&doc, "trackers, tier 1"), "http://a.test/ · http://b.test/");
        assert_eq!(meta(&doc, "trackers, tier 2"), "udp://c.test/");
        assert_eq!((meta(&doc, "web seeds"), meta(&doc, "DHT nodes")), ("http://seed.test/x/", "127.0.0.1:6881"));
        assert!(meta(&doc, "private").starts_with("yes"));
        let Body::Archive { entries, .. } = &doc.body else { panic!("no listing") };
        assert_eq!(
            entries.iter().map(|e| (e.name.as_str(), e.size)).collect::<Vec<_>>(),
            [("top/sub/a.txt", 10), ("top/b.bin", 20)]
        );
        assert!(doc.notes.iter().any(|n| n.contains("1 padding file")), "{:?}", doc.notes);
    }

    #[test]
    fn a_v2_torrent_reads_its_file_tree_and_both_hashes() {
        let b = b"d4:infod9:file treed1:ad1:bd0:d6:lengthi5e11:pieces root32:RRRRRRRRRRRRRRRRRRRRRRRRRRRRRRRReee5:c.txtd0:d6:lengthi7eeee12:meta versioni2e4:name3:top12:piece lengthi16384eee";
        let p = crate::scratch::file("v2.torrent", b);
        let doc = read(&p, Some("torrent")).unwrap();
        assert_eq!((meta(&doc, "version"), meta(&doc, "info hash")), ("v2", ""));
        assert_eq!(meta(&doc, "info hash (v2)"), "d5ae37c0bfafd44373af7c1353c40065599f85d04d4245a97f934d2ba7877f21");
        assert!(meta(&doc, "magnet link").starts_with("magnet:?xt=urn:btmh:1220d5ae37"));
        let Body::Archive { entries, .. } = &doc.body else { panic!("no listing") };
        assert_eq!(
            entries.iter().map(|e| (e.name.as_str(), e.size)).collect::<Vec<_>>(),
            [("top/a/b", 5), ("top/c.txt", 7)]
        );
    }

    #[test]
    fn magnet_links_and_resume_files_say_their_facts() {
        let p = crate::scratch::file(
            "a.magnet",
            "magnet:?xt=urn:btih:WFR7LV73FUO2IEKPV6WXBMBBIB7LP7ZG&dn=Some+File%20v2&xl=1048576&tr=udp%3A%2F%2Ft.test%3A80&tr.1=http%3A%2F%2Fu.test%2Fa\n",
        );
        let doc = read(&p, Some("magnet")).unwrap();
        assert_eq!(doc.summary, "Magnet link · Some File v2");
        let Body::Cards { cards } = &doc.body else { panic!("no cards") };
        assert_eq!(
            cards[0].lines,
            [
                "info hash: b163f5d7fb2d1da4114fafad70b021407eb7ff26",
                "size: 1.0 MB",
                "tracker: udp://t.test:80",
                "tracker: http://u.test/a"
            ]
        );
        let p = crate::scratch::file("x.fastresume", b"d10:added_timei1796376600e11:file-format22:libtorrent resume file9:info-hash20:AAAAAAAAAAAAAAAAAAAA6:pausedi1e6:pieces4:\x01\x01\x00\x019:save_path10:/downloads16:total_downloadedi2048e8:trackersll13:udp://c.test/eee");
        let doc = read(&p, Some("fastresume")).unwrap();
        let Body::Tree { nodes } = &doc.body else { panic!("no tree") };
        let get = |k: &str| nodes.iter().find(|n| n.label == k).map_or("", |n| n.value.as_str());
        assert_eq!(
            (get("info hash"), get("saved to"), get("downloaded")),
            ("4141414141414141414141414141414141414141", "/downloads", "2.0 KB")
        );
        assert_eq!(
            (get("added"), get("paused"), get("pieces"), get("tracker")),
            ("2026-12-04 09:30:00 UTC", "yes", "3 of 4 held", "udp://c.test/")
        );
    }

    /// A stack bomb — a nest deeper than any real torrent — is refused
    /// as not bencoded; cut and lying files are refused, never run into.
    #[test]
    fn hostile_bencoding_is_refused() {
        for (open, tag) in [(b'l', "list"), (b'd', "dict")] {
            let mut b = vec![open; 100_000];
            b.extend(std::iter::repeat_n(b'e', 100_000));
            let p = crate::scratch::file(&format!("bomb-{tag}.torrent"), &b);
            let err = read(&p, Some("torrent")).unwrap_err();
            assert!(err.contains("not bencoded"), "{tag}: {err}");
        }
        let good =
            b"d4:infod5:filesld6:lengthi10e4:pathl1:aeee4:name1:t12:piece lengthi16e6:pieces20:AAAAAAAAAAAAAAAAAAAAee";
        for cut in 0..good.len() {
            for id in ["torrent", "fastresume", "magnet"] {
                _ = read(&crate::scratch::file("c.torrent", &good[..cut]), Some(id));
            }
        }
        for junk in [
            &b"d4:infoi1ee"[..],
            b"99999999999999999999:x",
            b"d4:info18446744073709551615:xe",
            b"i99999999999999999999e",
            b"d1:ad1:ad1:ae",
        ] {
            _ = read(&crate::scratch::file("j.torrent", junk), Some("torrent"));
        }
    }
}
