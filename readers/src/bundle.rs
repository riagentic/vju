//! Three bundles with a directory of their own kind: an Electron app's
//! `asar` (a JSON index before the files), an Android backup (a header,
//! then a packed TAR) and a Nix archive (a tree written as strings).

use crate::found::{self, Found, Item, READ_CAP, Shape, Src, le};
use crate::schema::{Listing, Peek};
use crate::sig::Hit;
use crate::util;
use serde_json::Value;

/// How deep a tree is walked.
const DEPTH: usize = 128;

/// A file read whole (a manifest) is no larger than this.
const SMALL: u64 = 1 << 20;

/// By signature: the first bytes. `None` is "not mine".
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(b"ANDROID BACKUP\n") {
        Some(("abackup", "Android backup header"))
    } else if head.starts_with(b"\x0d\0\0\0\0\0\0\0nix-archive-1\0\0\0") {
        Some(("nar", "Nix archive header"))
    } else if asar_index(head).is_some() && head.get(16) == Some(&b'{') {
        Some(("asar", "asar index header"))
    } else {
        None
    }
}

/// Read `id` from `src`; `None` when `id` is not this module's.
pub fn read(id: &str, src: &Src) -> Option<Result<Found, String>> {
    Some(match id {
        "asar" => asar(src),
        "abackup" => android_backup(src),
        "nar" => nar(src),
        _ => return None,
    })
}

// ---- asar ----

/// An asar's index: where its JSON is, how long, and where the files'
/// bytes start. Four sizes open the file, each counting the next.
fn asar_index(head: &[u8]) -> Option<(u64, u64, u64)> {
    let (four, outer, inner, json) = (le(head, 0, 4)?, le(head, 4, 4)?, le(head, 8, 4)?, le(head, 12, 4)?);
    (four == 4 && inner.checked_add(4)? == outer && json.checked_add(4)? <= inner).then_some((16, json, 8 + outer))
}

fn asar(src: &Src) -> Result<Found, String> {
    let (at, len, base) = asar_index(&src.at(0, 16)).ok_or("no asar index header")?;
    if len > READ_CAP as u64 {
        return Err("its index is larger than this reader takes".into());
    }
    let json = src.exact(at, len as usize).ok_or("its index is cut")?;
    let index: Value = serde_json::from_slice(&json).map_err(|_| "its index is not the JSON it should be")?;
    let mut found = Found::default();
    let mut listing = Listing::default();
    let (mut outside, mut manifest) = (0usize, None);
    // The index is a tree: a folder has `files`, a file its size and
    // where it is, a link its target.
    fn walk(
        node: &Value,
        prefix: &str,
        depth: usize,
        l: &mut Listing,
        outside: &mut usize,
        manifest: &mut Option<(u64, u64)>,
    ) {
        let Some(files) = node.get("files").and_then(Value::as_object).filter(|_| depth < DEPTH) else { return };
        for (name, entry) in files {
            let full = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            let size = entry.get("size").and_then(Value::as_u64).unwrap_or(0);
            let unpacked = entry.get("unpacked").and_then(Value::as_bool).unwrap_or(false);
            let dir = entry.get("files").is_some();
            let offset = entry.get("offset").and_then(|o| o.as_str().and_then(|s| s.parse().ok()).or(o.as_u64()));
            if found::full(l) {
                found::tally(l, size, if unpacked { 0 } else { size });
            } else {
                let mut extra = Vec::new();
                if entry.get("executable").and_then(Value::as_bool) == Some(true) {
                    extra.push("executable".to_string());
                }
                if let Some(algorithm) = entry.pointer("/integrity/algorithm").and_then(Value::as_str) {
                    extra.push(format!("{algorithm} kept"));
                }
                found::add(
                    l,
                    Item {
                        name: full.clone(),
                        size,
                        packed: if unpacked { 0 } else { size },
                        method: if unpacked { "kept beside the archive".into() } else { "stored".into() },
                        dir,
                        link: entry.get("link").and_then(Value::as_str).unwrap_or("").to_string(),
                        extra: extra.join(", "),
                        ..Item::default()
                    },
                );
            }
            *outside += usize::from(unpacked);
            if full == "package.json" && !unpacked {
                *manifest = offset.map(|o| (o, size));
            }
            walk(entry, &full, depth + 1, l, outside, manifest);
        }
    }
    walk(&index, "", 0, &mut listing, &mut outside, &mut manifest);
    found.kv("index", util::size(len));
    if outside > 0 {
        let files = util::counted(outside, "file is", "files are");
        found.note(format!("{files} kept beside the archive, in the folder named after it with .unpacked"));
    }
    // An app says what it is in its package.json.
    let text = manifest
        .filter(|(_, size)| *size <= SMALL)
        .and_then(|(offset, size)| src.exact(base.checked_add(offset)?, size as usize))
        .and_then(|b| found::text_of(&b, 64 << 10));
    if let Some(package) = text.as_deref().and_then(|t| serde_json::from_str::<Value>(t).ok()) {
        let get = |key: &str| package.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        found.label = "Electron app archive".into();
        let lead: Vec<String> = [get("productName"), get("name")]
            .into_iter()
            .filter(|v| !v.is_empty())
            .take(1)
            .chain([get("version")])
            .collect();
        found.lead(lead.join(" ").trim().to_string());
        for key in ["name", "version", "description", "main", "homepage", "license"] {
            found.kv_some(key, get(key));
        }
        let author = package.get("author").map(|a| a.get("name").unwrap_or(a)).and_then(Value::as_str).unwrap_or("");
        found.kv_some("author", author);
    }
    found.shape = Shape::List(listing, text.map(|text| Peek { name: "package.json".into(), text }));
    Ok(found)
}

// ---- Android backup ----

fn android_backup(src: &Src) -> Result<Found, String> {
    let head = src.at(0, 2048);
    let mut lines = head.split(|c| *c == b'\n').map(|l| String::from_utf8_lossy(l).into_owned());
    let (_, version, compressed, encryption) = (lines.next(), lines.next(), lines.next(), lines.next());
    let (Some(version), Some(compressed), Some(encryption)) = (version, compressed, encryption) else {
        return Err("the Android backup header is cut".into());
    };
    let mut found = Found::default();
    found.kv("backup version", &version);
    found.kv("compression", if compressed == "1" { "deflate" } else { "none" });
    found.both("encryption", if encryption == "none" { "not encrypted" } else { encryption.as_str() });
    if encryption != "none" {
        // Five more lines: salts, the key-derivation rounds, an IV, the
        // wrapped key.
        let rest: Vec<String> = lines.take(5).collect();
        found.kv_some(
            "key derivation",
            rest.get(2).filter(|r| r.parse::<u32>().is_ok()).map(|r| format!("PBKDF2, {r} rounds")).unwrap_or_default(),
        );
        found.note("encrypted with the backup's password: its files cannot be listed");
        return Ok(found);
    }
    let start = 15 + version.len() + compressed.len() + encryption.len() + 3;
    let all = src.all()?;
    let body = all.get(start..).unwrap_or_default();
    let tar = match compressed.as_str() {
        "1" => crate::streams::decode("zlib", body)?.0,
        _ => body.to_vec(),
    };
    let tar = crate::tar::list(&tar)?;
    // `apps/<package>/…` holds each app's data; `shared/` the storage.
    let mut apps: Vec<&str> =
        tar.listing.entries.iter().filter_map(|e| e.name.strip_prefix("apps/")?.split('/').next()).collect();
    apps.dedup();
    apps.sort_unstable();
    apps.dedup();
    found.lead(util::counted(apps.len(), "app", "apps"));
    let more = if apps.len() > 40 { format!(" and {} more", apps.len() - 40) } else { String::new() };
    found.kv_some("apps", apps.iter().take(40).copied().collect::<Vec<_>>().join(", ") + &more);
    if tar.listing.entries.iter().any(|e| e.name.starts_with("shared/")) {
        found.kv("shared storage", "included");
    }
    found.notes.extend(tar.notes);
    let mut listing = tar.listing;
    listing.packed = src.size;
    found.shape = Shape::List(listing, None);
    Ok(found)
}

// ---- Nix archive ----

/// A cursor over a NAR's strings: each a 64-bit length, the bytes, and
/// zeros up to a multiple of eight.
struct Nar<'a> {
    src: &'a Src<'a>,
    pos: u64,
    /// Strings left to read before the walk gives up.
    budget: usize,
    /// What a lone file is called: a NAR of one file holds no name.
    root: &'a str,
}

impl Nar<'_> {
    /// The next string's length, with the cursor at its bytes.
    fn len(&mut self) -> Option<u64> {
        self.budget = self.budget.checked_sub(1)?;
        let len = le(&self.src.exact(self.pos, 8)?, 0, 8)?;
        self.pos += 8;
        Some(len)
    }

    /// The next string, when it is a short one (a word, a name, a target).
    fn word(&mut self) -> Option<String> {
        let len = self.len().filter(|len| *len <= 4096)?;
        let raw = self.src.exact(self.pos, len as usize)?;
        self.pos += len.next_multiple_of(8);
        Some(String::from_utf8_lossy(&raw).into_owned())
    }

    fn expect(&mut self, word: &str) -> Option<()> {
        (self.word()? == word).then_some(())
    }

    /// One node at `path`, added to `l` with all below it.
    fn node(&mut self, path: &str, depth: usize, l: &mut Listing) -> Option<()> {
        self.expect("(")?;
        self.expect("type")?;
        let path = if path.is_empty() && depth == 0 { self.root } else { path };
        let root = depth == 0;
        let item = |name: &str| Item { name: name.to_string(), method: "stored".into(), ..Item::default() };
        match self.word()?.as_str() {
            "regular" => {
                let mut next = self.word()?;
                let executable = next == "executable";
                if executable {
                    self.expect("")?;
                    next = self.word()?;
                }
                // The contents are passed over, never read.
                let size = if next == "contents" { self.len()? } else { 0 };
                self.pos = self.pos.checked_add(size.checked_next_multiple_of(8)?).filter(|p| *p <= self.src.size)?;
                if next == "contents" {
                    self.expect(")")?;
                }
                let mode = found::mode(if executable { 0o100555 } else { 0o100444 });
                match found::full(l) {
                    true => found::tally(l, size, size),
                    false => found::add(l, Item { size, packed: size, mode, ..item(path) }),
                }
            }
            "symlink" => {
                self.expect("target")?;
                let link = self.word()?;
                self.expect(")")?;
                match found::full(l) {
                    true => found::tally(l, 0, 0),
                    false => found::add(l, Item { link, ..item(path) }),
                }
            }
            "directory" if depth < DEPTH => {
                let path = if root { "" } else { path };
                if !root {
                    match found::full(l) {
                        true => found::tally(l, 0, 0),
                        false => found::add(l, Item { dir: true, ..item(path) }),
                    }
                }
                loop {
                    match self.word()?.as_str() {
                        ")" => break,
                        "entry" => {
                            self.expect("(")?;
                            self.expect("name")?;
                            let name = self.word()?;
                            self.expect("node")?;
                            let full = if path.is_empty() { name } else { format!("{path}/{name}") };
                            self.node(&full, depth + 1, l)?;
                            self.expect(")")?;
                        }
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
        Some(())
    }
}

fn nar(src: &Src) -> Result<Found, String> {
    // A NAR of one file has no names: the file is called as the archive is.
    let stem = src.name.rsplit_once('.').map_or(src.name, |(stem, _)| stem);
    let mut nar = Nar { src, pos: 0, budget: 40_000_000, root: stem };
    if nar.expect("nix-archive-1").is_none() {
        return Err("no Nix archive header".into());
    }
    let mut found = Found::default();
    let mut listing = Listing::default();
    let whole = nar.node("", 0, &mut listing).is_some();
    if !whole {
        found.note(
            "the archive is cut or not as a Nix archive is written: the listing stops where it could not be read",
        );
    }
    found.note("a Nix archive keeps names, contents, links and the executable bit; no owners or times");
    found.shape = Shape::List(listing, None);
    Ok(found)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::found::Back;
    use std::io::Write;

    fn open(id: &str, name: &str, bytes: Vec<u8>) -> Found {
        let back = Back::Mem(bytes);
        read(id, &Src::of(&back, name)).unwrap().unwrap()
    }

    fn meta<'a>(f: &'a Found, k: &str) -> &'a str {
        f.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    pub(crate) fn asar_sample() -> Vec<u8> {
        let package = br#"{"name":"my-app","productName":"My App","version":"3.1.4","main":"main.js","author":{"name":"Someone"}}"#;
        let index = format!(
            r#"{{"files":{{"package.json":{{"size":{},"offset":"0","integrity":{{"algorithm":"SHA256","hash":"00"}}}},"src":{{"files":{{"main.js":{{"size":5,"offset":"{}","executable":true}},"native.node":{{"size":900,"unpacked":true}},"alias":{{"link":"src/main.js"}}}}}}}}}}"#,
            package.len(),
            package.len()
        );
        let padded = index.len().next_multiple_of(4);
        let mut a = Vec::new();
        for v in [4, padded + 8, padded + 4, index.len()] {
            a.extend_from_slice(&(v as u32).to_le_bytes());
        }
        a.extend_from_slice(index.as_bytes());
        a.resize(16 + padded, 0);
        [a, package.to_vec(), b"hello".to_vec()].concat()
    }

    #[test]
    fn an_asar_lists_its_files_and_says_which_app_it_is() {
        let sample = asar_sample();
        assert_eq!(magic(&sample).unwrap().0, "asar");
        let f = open("asar", "app.asar", sample);
        let Shape::List(l, peek) = &f.shape else { panic!("not a listing") };
        let e = &l.entries;
        assert_eq!((e[0].name.as_str(), e[0].size, e[0].note.as_str()), ("package.json", 103, "SHA256 kept"));
        assert_eq!((e[1].name.as_str(), e[1].method.as_str()), ("src", "folder"));
        assert_eq!((e[2].name.as_str(), e[2].size, e[2].note.as_str()), ("src/main.js", 5, "executable"));
        assert_eq!(
            (e[3].method.as_str(), e[3].packed, e[4].method.as_str()),
            ("kept beside the archive", 0, "link → src/main.js")
        );
        assert_eq!(
            (f.label.as_str(), f.lead[0].as_str(), meta(&f, "author")),
            ("Electron app archive", "My App 3.1.4", "Someone")
        );
        assert!(peek.as_ref().unwrap().text.contains("productName"));
        assert!(f.notes[0].starts_with("1 file is kept beside"), "{:?}", f.notes);
    }

    pub(crate) fn backup_sample(packed: bool) -> Vec<u8> {
        let tar = crate::tar::tests::tar(&[
            ("apps/org.example.one/_manifest", &b"m"[..]),
            ("apps/org.example.one/f/a.txt", b"hello"),
            ("apps/org.example.two/_manifest", b"m"),
            ("shared/0/Pictures/p.jpg", b"jpg"),
        ]);
        let body = match packed {
            true => {
                let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                z.write_all(&tar).unwrap();
                z.finish().unwrap()
            }
            false => tar,
        };
        [format!("ANDROID BACKUP\n5\n{}\nnone\n", u8::from(packed)).into_bytes(), body].concat()
    }

    #[test]
    fn an_android_backup_lists_the_apps_it_holds() {
        for packed in [true, false] {
            let sample = backup_sample(packed);
            assert_eq!(magic(&sample).unwrap().0, "abackup");
            let f = open("abackup", "phone.ab", sample);
            let l = f.listing().unwrap();
            assert_eq!(
                (l.members, l.entries[1].name.as_str(), l.entries[1].size),
                (4, "apps/org.example.one/f/a.txt", 5)
            );
            assert_eq!(
                (meta(&f, "apps"), meta(&f, "shared storage"), meta(&f, "backup version")),
                ("org.example.one, org.example.two", "included", "5")
            );
            assert_eq!(f.lead, ["not encrypted", "2 apps"]);
        }
        let locked = b"ANDROID BACKUP\n5\n1\nAES-256\nAA\nBB\n10000\nCC\nDD\n\x01\x02".to_vec();
        let f = open("abackup", "phone.ab", locked);
        assert_eq!((meta(&f, "encryption"), meta(&f, "key derivation")), ("AES-256", "PBKDF2, 10000 rounds"));
        assert!(f.listing().is_none() && f.notes[0].contains("password"));
    }

    fn s(word: &[u8]) -> Vec<u8> {
        let mut out = (word.len() as u64).to_le_bytes().to_vec();
        out.extend_from_slice(word);
        out.resize(8 + word.len().next_multiple_of(8), 0);
        out
    }

    pub(crate) fn nar_sample() -> Vec<u8> {
        let words = |list: &[&[u8]]| list.iter().flat_map(|w| s(w)).collect::<Vec<u8>>();
        let file = |exec: bool, data: &[u8]| {
            let flag: &[&[u8]] = if exec { &[b"executable", b""] } else { &[] };
            [words(&[b"(", b"type", b"regular"]), words(flag), words(&[b"contents", data, b")"])].concat()
        };
        let entry = |name: &[u8], node: Vec<u8>| {
            [words(&[b"entry", b"(", b"name", name, b"node"]), node, words(&[b")"])].concat()
        };
        let link = words(&[b"(", b"type", b"symlink", b"target", b"../bin/tool", b")"]);
        let bin = [words(&[b"(", b"type", b"directory"]), entry(b"tool", file(true, b"#!/bin/sh\n")), words(&[b")"])]
            .concat();
        let root = [
            words(&[b"(", b"type", b"directory"]),
            entry(b"bin", bin),
            entry(b"link", link),
            entry(b"readme", file(false, b"hi")),
            words(&[b")"]),
        ]
        .concat();
        [s(b"nix-archive-1"), root].concat()
    }

    #[test]
    fn a_nix_archive_lists_its_tree() {
        let sample = nar_sample();
        assert_eq!(magic(&sample).unwrap().0, "nar");
        let f = open("nar", "pkg.nar", sample);
        let l = f.listing().unwrap();
        let e = &l.entries;
        assert_eq!((e[0].name.as_str(), e[0].method.as_str()), ("bin", "folder"));
        assert_eq!((e[1].name.as_str(), e[1].size, e[1].note.as_str()), ("bin/tool", 10, "-r-xr-xr-x"));
        assert_eq!((e[2].name.as_str(), e[2].method.as_str()), ("link", "link → ../bin/tool"));
        assert_eq!((e[3].name.as_str(), e[3].size, e[3].note.as_str(), l.members), ("readme", 2, "-r--r--r--", 4));
        assert_eq!(f.notes.len(), 1, "{:?}", f.notes);
        // One file alone: named after the archive.
        let one =
            [s(b"nix-archive-1"), s(b"("), s(b"type"), s(b"regular"), s(b"contents"), s(b"abc"), s(b")")].concat();
        let f = open("nar", "tool.nar", one);
        assert_eq!((f.listing().unwrap().entries[0].name.as_str(), f.listing().unwrap().entries[0].size), ("tool", 3));
    }

    #[test]
    fn a_hostile_bundle_is_never_a_panic() {
        for (id, sample) in [("asar", asar_sample()), ("abackup", backup_sample(true)), ("nar", nar_sample())] {
            for cut in 0..sample.len() {
                let back = Back::Mem(sample[..cut].to_vec());
                _ = read(id, &Src::of(&back, "a")).unwrap();
            }
            for i in 0..sample.len() {
                for x in [0u8, 0x7f, 0xff] {
                    let mut lying = sample.clone();
                    lying[i] = x;
                    let back = Back::Mem(lying);
                    _ = read(id, &Src::of(&back, "a")).unwrap();
                }
            }
        }
        // A folder inside itself, deeper than any real tree: the walk ends.
        let deep =
            [s(b"("), s(b"type"), s(b"directory"), s(b"entry"), s(b"("), s(b"name"), s(b"d"), s(b"node")].concat();
        let back = Back::Mem([s(b"nix-archive-1"), deep.repeat(400)].concat());
        assert!(read("nar", &Src::of(&back, "a.nar")).unwrap().is_ok());
    }
}
