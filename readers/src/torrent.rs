//! BitTorrent metainfo: the tracker, the name, the pieces and the files.

use crate::registry;
use crate::schema::{Body, Doc, Node};
use crate::util;
use std::path::Path;

/// Read a `.torrent` file's bencoding into a tree.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("torrent").unwrap());
    let bytes = crate::read_file(path)?;
    let (value, _) = bencode(&bytes, 0, 0).ok_or("not bencoded: the file is cut or not a torrent")?;
    let mut nodes = Vec::new();
    let mut total = 0u64;
    let mut files = 0usize;
    if let B::Dict(d) = &value {
        for (k, v) in d {
            match k.as_str() {
                "info" => {
                    nodes.push(Node::new(0, "info", ""));
                    if let B::Dict(info) = v {
                        for (ik, iv) in info {
                            match ik.as_str() {
                                "name" => nodes.push(Node::new(1, "name", text(iv))),
                                "piece length" => nodes.push(Node::new(1, "piece length", util::size(num(iv)))),
                                "length" => {
                                    total += num(iv);
                                    nodes.push(Node::new(1, "length", util::size(num(iv))));
                                }
                                "files" => {
                                    if let B::List(list) = iv {
                                        files = list.len();
                                        let mut shown = 0;
                                        for f in list {
                                            if let B::Dict(fd) = f {
                                                let name = fd
                                                    .iter()
                                                    .find(|(k, _)| k == "path")
                                                    .map(|(_, v)| path_text(v))
                                                    .unwrap_or_default();
                                                let len = fd
                                                    .iter()
                                                    .find(|(k, _)| k == "length")
                                                    .map(|(_, v)| num(v))
                                                    .unwrap_or(0);
                                                total += len;
                                                if shown < 200 {
                                                    nodes.push(Node::new(
                                                        2,
                                                        "file",
                                                        format!("{name} · {}", util::size(len)),
                                                    ));
                                                    shown += 1;
                                                }
                                            }
                                        }
                                        if list.len() > 200 {
                                            nodes.push(Node::new(2, "…", format!("{} more files", list.len() - 200)));
                                        }
                                    }
                                }
                                "pieces" => {
                                    let b = match iv {
                                        B::Bytes(b) => b,
                                        _ => &Vec::new(),
                                    };
                                    nodes.push(Node::new(1, "pieces", format!("{} pieces", b.len() / 20)));
                                }
                                "publisher" | "publisher-url" | "comment" | "created by" | "creation date"
                                | "encoding" => nodes.push(Node::new(1, ik.clone(), text(iv))),
                                _ => {}
                            }
                        }
                    }
                }
                "announce" => nodes.push(Node::new(0, "tracker", text(v))),
                "announce-list" => nodes.push(Node::new(0, "trackers", format!("{} lists", list_len(v)))),
                "comment" | "created by" => nodes.push(Node::new(0, k.clone(), text(v))),
                _ => {}
            }
        }
    }
    let mut doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    if total > 0 {
        doc = doc.meta("content", util::size(total));
    }
    if files > 0 {
        doc = doc.meta("files", files.to_string());
    }
    Ok(doc.summary(format!("{} · {} content", fmt.label(), util::size(total))).body(Body::Tree { nodes }))
}

#[derive(Debug)]
enum B {
    Str(String),
    Bytes(Vec<u8>),
    Int(i64),
    List(Vec<B>),
    Dict(Vec<(String, B)>),
}

/// The deepest a bencode nest may go: a real torrent's deepest is the
/// file path's list, five levels under the root. Past this the file is
/// not a torrent but a stack bomb — each level is a stack frame, and
/// the parser refuses it as "not bencoded" instead of running into it.
const MAX_DEPTH: usize = 32;

fn bencode(b: &[u8], at: usize, depth: usize) -> Option<(B, usize)> {
    if depth >= MAX_DEPTH {
        return None;
    }
    let c = *b.get(at)?;
    match c {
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
                let (k, next) = bencode(b, p, depth + 1)?;
                let (v, next2) = bencode(b, next, depth + 1)?;
                out.push((text(&k), v));
                p = next2;
            }
            Some((B::Dict(out), p + 1))
        }
        b'0'..=b'9' => {
            let colon = at + b[at..].iter().position(|c| *c == b':')?;
            let len: usize = std::str::from_utf8(&b[at..colon]).ok()?.parse().ok()?;
            let start = colon + 1;
            let raw = b.get(start..start + len)?.to_vec();
            match String::from_utf8(raw.clone()) {
                Ok(s) => Some((B::Str(s), start + len)),
                Err(_) => Some((B::Bytes(raw), start + len)),
            }
        }
        _ => None,
    }
}

fn text(b: &B) -> String {
    match b {
        B::Str(s) => s.clone(),
        B::Bytes(v) => format!("{} bytes", v.len()),
        B::Int(n) => n.to_string(),
        B::List(l) => format!("{} items", l.len()),
        B::Dict(d) => format!("{} keys", d.len()),
    }
}

fn num(b: &B) -> u64 {
    match b {
        B::Int(n) => (*n).max(0) as u64,
        _ => 0,
    }
}

fn list_len(b: &B) -> usize {
    match b {
        B::List(l) => l.len(),
        _ => 0,
    }
}

fn path_text(b: &B) -> String {
    match b {
        B::List(parts) => parts.iter().map(text).collect::<Vec<_>>().join("/"),
        other => text(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_torrent_reads_its_tracker_name_and_size() {
        // d8:announce..4:infod4:name4:test6:lengthi1024ee e
        let mut b = Vec::new();
        b.extend_from_slice(b"d8:announce17:http://t.example/4:infod4:name4:test6:lengthi1024eee");
        let p = crate::scratch::file("a.torrent", &b);
        let doc = read(&p, Some("torrent")).unwrap();
        let Body::Tree { nodes } = doc.body else { panic!("no tree") };
        assert!(nodes.iter().any(|n| n.label == "tracker" && n.value.contains("t.example")), "{nodes:?}");
        assert!(nodes.iter().any(|n| n.label == "name" && n.value == "test"), "{nodes:?}");
        assert_eq!(doc.meta.iter().find(|m| m.k == "content").unwrap().v, "1.0 KB");
    }

    /// A stack bomb — a nest deeper than any real torrent — is refused
    /// as not bencoded: every level of it is a stack frame, and the
    /// parser turns it away at the depth cap instead of running into
    /// the stack and dying on it.
    #[test]
    fn a_bencode_stack_bomb_is_refused() {
        for (open, tag) in [(b'l', "list"), (b'd', "dict")] {
            let mut b = vec![open; 100_000];
            b.extend(std::iter::repeat(b'e').take(100_000));
            let p = crate::scratch::file(&format!("bomb-{tag}.torrent"), &b);
            let err = read(&p, Some("torrent")).unwrap_err();
            assert!(err.contains("not bencoded"), "{tag}: {err}");
        }
    }

    /// A torrent nested as deep as real ones go — a file's path list,
    /// five levels under the root — still reads whole.
    #[test]
    fn a_torrent_nested_as_deep_as_real_ones_read() {
        // d4:infod5:filesld4:pathl1:ae6:lengthi10eeeee
        let p = crate::scratch::file("deep.torrent", b"d4:infod5:filesld4:pathl1:ae6:lengthi10eeeee");
        let doc = read(&p, Some("torrent")).unwrap();
        let Body::Tree { nodes } = doc.body else { panic!("no tree") };
        assert!(nodes.iter().any(|n| n.label == "file" && n.value.starts_with("a ·")), "{nodes:?}");
        assert_eq!(doc.meta.iter().find(|m| m.k == "files").unwrap().v, "1");
    }
}
