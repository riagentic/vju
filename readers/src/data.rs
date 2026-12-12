//! Structured documents: JSON, JSON lines, XML, TOML, YAML, INI, notebooks
//! and their kin, shown as an expandable tree.

use crate::registry;
use crate::schema::{Body, Doc, Node};
use crate::util;
use std::path::Path;

/// The most nodes one document sends.
const NODE_CAP: usize = 20_000;

/// The most of a data file the reader parses whole: past it, the file's
/// head is shown as text instead — a giant JSON's tree costs more memory
/// than a preview is worth.
const DATA_CAP: u64 = 64 * 1024 * 1024;

/// How much of a too-big data file is read: enough to fill [`TEXT_CAP`]
/// after decoding in any encoding.
const TEXT_HEAD: usize = crate::schema::TEXT_CAP * 4;

/// Read a data-family file into a tree.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let size = doc_size(path);
    let doc = registry::by_id(&id).unwrap_or_else(|| registry::by_id("bin").unwrap()).for_file(
        path.to_string_lossy().into_owned(),
        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        size,
    );
    if size > DATA_CAP && size <= crate::PARSE_CAP {
        return too_big(doc, &id, path, size);
    }
    let bytes = crate::read_file(path)?;
    core(&doc, &id, &bytes)
}

/// A data file past [`DATA_CAP`]: its head as text, with the reason. The
/// parse it would need is skipped — the tree costs more memory than the
/// preview is worth — and the text says so.
fn too_big(doc: Doc, id: &str, path: &Path, size: u64) -> Result<Doc, String> {
    let head = util::head(path, size, TEXT_HEAD)?;
    let (decoded, _) = util::decode(&head);
    let (shown, cut) = util::cap_text(&decoded);
    let lines = shown.lines().count();
    let fmt = registry::by_id(id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let mut doc = doc
        .summary(format!("{} · its text", fmt.label()))
        .meta("size", util::size(size))
        .note(format!(
            "the file is larger than {} MB: its text is shown, not parsed",
            DATA_CAP / (1024 * 1024)
        ))
        .body(Body::Text { text: shown, lang: Some(id.to_string()), mono: true, lines });
    if cut {
        doc = doc.note("only the first 2 MB are shown");
    }
    Ok(doc)
}

/// The data reader's own work, for bytes in hand.
pub fn core(doc: &Doc, id: &str, bytes: &[u8]) -> Result<Doc, String> {
    let fmt = registry::by_id(id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let (decoded, _) = util::decode(bytes);
    let text = decoded;
    let mut doc = doc.clone().meta("size", util::size(bytes.len() as u64));
    let (nodes, note) = match id {
        "json" | "geojson" | "ipynb" | "hjson" | "json5" => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(v) => json_tree(&v),
            // Not the JSON its name promised: its text still opens, with
            // the parser's reason beside it.
            Err(e) => {
                let (shown, cut) = util::cap_text(&text);
                let mut doc = doc
                    .clone()
                    .summary(format!("{} · its text", fmt.label()))
                    .note(format!("it does not parse as JSON: {e}"))
                    .body(Body::Text {
                        text: shown,
                        lang: Some("json".into()),
                        mono: true,
                        lines: text.lines().count(),
                    });
                if cut {
                    doc = doc.note("only the first 2 MB are shown");
                }
                return Ok(doc);
            }
        },
        "jsonl" | "ndjson" => {
            let mut nodes = Vec::new();
            for (i, line) in text.lines().enumerate().take(NODE_CAP) {
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<serde_json::Value>(line) {
                    Ok(v) => {
                        nodes.push(Node::new(0, format!("line {}", i + 1), ""));
                        flatten(&v, 1, &mut nodes);
                    }
                    Err(e) => nodes.push(Node::new(0, format!("line {} (not JSON: {e})", i + 1), line.trim())),
                }
            }
            (nodes, None)
        }
        "xml" => xml_tree(&text),
        "toml" => toml_tree(&text),
        "yaml" => yaml_tree(&text),
        "ini" | "env" => ini_tree(&text),
        "csv" => csv_tree(&text),
        _ => (vec![Node::new(0, "content", text.lines().take(200).collect::<Vec<_>>().join("\n"))], None),
    };
    let cut = nodes.len() > NODE_CAP;
    let mut nodes = nodes;
    nodes.truncate(NODE_CAP);
    doc = doc.meta("entries", nodes.len().to_string());
    if cut {
        doc = doc.note("more than 20,000 entries: only the first are shown");
    }
    if let Some(note) = note {
        doc = doc.note(note);
    }
    Ok(doc
        .summary(format!("{} · {}", fmt.label(), util::counted(nodes.len(), "entry", "entries")))
        .body(Body::Tree { nodes }))
}

fn json_tree(v: &serde_json::Value) -> (Vec<Node>, Option<String>) {
    let mut nodes = Vec::new();
    flatten(v, 0, &mut nodes);
    (nodes, None)
}

fn flatten(v: &serde_json::Value, depth: usize, out: &mut Vec<Node>) {
    if out.len() >= NODE_CAP {
        return;
    }
    match v {
        serde_json::Value::Object(map) => {
            for (k, item) in map {
                let label = if k.is_empty() { "·" } else { k.as_str() };
                match item {
                    serde_json::Value::Object(_) | serde_json::Value::Array(_) => {
                        out.push(Node::new(depth, label, ""));
                        flatten(item, depth + 1, out);
                    }
                    _ => out.push(Node::new(depth, label, scalar(item))),
                }
            }
        }
        serde_json::Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                let label = format!("[{i}]");
                match item {
                    serde_json::Value::Object(_) | serde_json::Value::Array(_) => {
                        out.push(Node::new(depth, label, ""));
                        flatten(item, depth + 1, out);
                    }
                    _ => out.push(Node::new(depth, label, scalar(item))),
                }
            }
        }
        _ => out.push(Node::new(depth, "value", scalar(v))),
    }
}

fn scalar(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => {
            let one = s.replace('\n', "↵");
            if one.chars().count() > 200 { format!("{}…", one.chars().take(200).collect::<String>()) } else { one }
        }
        other => other.to_string(),
    }
}

/// Tags of an XML document as a tree (no DTD, no namespace work: the
/// shape is what a person reads).
fn xml_tree(text: &str) -> (Vec<Node>, Option<String>) {
    let mut nodes = Vec::new();
    let mut depth = 0usize;
    let mut at = 0usize;
    while let Some(open) = text[at..].find('<') {
        let open = at + open;
        let before = text[at..open].trim();
        if !before.is_empty() && depth > 0 {
            nodes.push(Node::new(depth, "#text", before.chars().take(120).collect::<String>()));
        }
        let Some(close) = text[open..].find('>') else { break };
        let close = open + close;
        let body = &text[open + 1..close];
        if body.starts_with('?') || body.starts_with('!') {
            // declaration, doctype, comment: shown flat
            nodes.push(Node::new(depth, "#decl", body.chars().take(120).collect::<String>()));
        } else if body.starts_with('/') {
            depth = depth.saturating_sub(1);
        } else if body.ends_with('/') {
            nodes.push(Node::new(depth, tag_name(body), attributes(body)));
        } else {
            nodes.push(Node::new(depth, tag_name(body), attributes(body)));
            depth += 1;
        }
        at = close + 1;
        if nodes.len() >= NODE_CAP {
            return (nodes, Some("more than 20,000 nodes: only the first are shown".into()));
        }
    }
    (nodes, None)
}

fn tag_name(body: &str) -> String {
    body.split_whitespace().next().unwrap_or(body).trim_end_matches('/').to_string()
}

fn attributes(body: &str) -> String {
    let rest = body.split_once(char::is_whitespace).map(|(_, r)| r).unwrap_or("");
    rest.trim_end_matches('/').trim().chars().take(200).collect()
}

/// TOML: `value` as one line, `[table]` as a heading.
fn toml_tree(text: &str) -> (Vec<Node>, Option<String>) {
    let mut nodes = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if t.starts_with('[') {
            nodes.push(Node::new(0, t, ""));
        } else if let Some((k, v)) = t.split_once('=') {
            nodes.push(Node::new(1, k.trim(), v.trim().chars().take(200).collect::<String>()));
        }
        if nodes.len() >= NODE_CAP {
            break;
        }
    }
    (nodes, None)
}

/// YAML: indentation is the depth; a plain one-key-per-line reader that
/// also takes nested lists.
fn yaml_tree(text: &str) -> (Vec<Node>, Option<String>) {
    let mut nodes = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let depth = indent / 2;
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("- ") {
            nodes.push(Node::new(depth, "-", rest.chars().take(200).collect::<String>()));
        } else if let Some((k, v)) = t.split_once(':') {
            nodes.push(Node::new(depth, k.trim(), v.trim().chars().take(200).collect::<String>()));
        } else {
            nodes.push(Node::new(depth, t.chars().take(200).collect::<String>(), ""));
        }
        if nodes.len() >= NODE_CAP {
            return (nodes, Some("more than 20,000 lines: only the first are shown".into()));
        }
    }
    (nodes, None)
}

/// INI, .env and Java properties: `[section]`, then `key = value`.
fn ini_tree(text: &str) -> (Vec<Node>, Option<String>) {
    let mut nodes = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with(';') {
            continue;
        }
        if t.starts_with('[') {
            nodes.push(Node::new(0, t, ""));
        } else if let Some((k, v)) = t.split_once('=').or_else(|| t.split_once(':')) {
            nodes.push(Node::new(1, k.trim(), v.trim().chars().take(200).collect::<String>()));
        } else {
            nodes.push(Node::new(1, t, ""));
        }
        if nodes.len() >= NODE_CAP {
            break;
        }
    }
    (nodes, None)
}

/// A table's first rows as rows of a tree (the table reader shows all).
fn csv_tree(text: &str) -> (Vec<Node>, Option<String>) {
    let mut nodes = Vec::new();
    for (i, line) in text.lines().take(200).enumerate() {
        nodes.push(Node::new(0, format!("row {}", i + 1), line.chars().take(200).collect::<String>()));
    }
    (nodes, Some("the table reader shows all of it".into()))
}

fn doc_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, bytes: &[u8]) -> crate::scratch::File {
        crate::scratch::file(name, bytes)
    }

    #[test]
    fn json_becomes_a_tree_with_its_scalars() {
        let p = temp("a.json", br#"{"name":"ada","tags":["x","y"],"n":3}"#);
        let doc = read(&p, Some("json")).unwrap();
        let Body::Tree { nodes } = doc.body else { panic!("not a tree") };
        let flat: Vec<(usize, &str, &str)> =
            nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect();
        assert!(flat.contains(&(0, "name", "ada")), "{flat:?}");
        assert!(flat.contains(&(0, "tags", "")));
        assert!(flat.contains(&(1, "[0]", "x")));
        assert!(flat.contains(&(0, "n", "3")));
    }

    #[test]
    fn xml_nests_by_its_tags() {
        let p = temp("a.xml", b"<rss><channel><title>Hi</title></channel></rss>");
        let doc = read(&p, Some("xml")).unwrap();
        let Body::Tree { nodes } = doc.body else { panic!("not a tree") };
        assert_eq!(nodes[0].label, "rss");
        assert_eq!(nodes[1].label, "channel");
        assert_eq!(nodes[2].label, "title");
        assert_eq!(nodes[3].label, "#text");
        assert_eq!(nodes[3].depth, 3);
    }

    #[test]
    fn toml_keeps_its_table_names() {
        let p = temp("a.toml", b"title = \"x\"\n[a]\nb = 2\n");
        let doc = read(&p, Some("toml")).unwrap();
        let Body::Tree { nodes } = doc.body else { panic!("not a tree") };
        assert_eq!((nodes[0].label.as_str(), nodes[0].value.as_str()), ("title", "\"x\""));
        assert_eq!(nodes[1].label, "[a]");
        assert_eq!((nodes[2].label.as_str(), nodes[2].value.as_str()), ("b", "2"));
    }

    #[test]
    fn jsonl_counts_its_lines() {
        let p = temp("a.jsonl", b"{\"a\":1}\n{\"a\":2}\n");
        let doc = read(&p, Some("jsonl")).unwrap();
        let Body::Tree { nodes } = doc.body else { panic!("not a tree") };
        assert!(nodes.iter().any(|n| n.label == "line 1"));
        assert!(nodes.iter().any(|n| n.label == "line 2"));
    }

    /// A data file past the parse cap opens as its text, with the reason:
    /// a giant document's tree is not built for a preview.
    #[test]
    fn a_giant_data_file_shows_its_text_noted() {
        let mut s = String::with_capacity(65 * 1024 * 1024);
        s.push_str("{\"items\":[");
        while s.len() < 65 * 1024 * 1024 {
            s.push_str("{\"id\":1,\"name\":\"x\"},");
        }
        s.push_str("{}]}");
        let p = temp("big.json", s.as_bytes());
        let size = std::fs::metadata(&*p).unwrap().len();
        assert!(size > DATA_CAP);
        let doc = read(&p, Some("json")).unwrap();
        let Body::Text { text, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert!(text.len() <= crate::schema::TEXT_CAP, "only the head is shown");
        assert!(doc.notes.iter().any(|n| n.contains("shown, not parsed")), "{:?}", doc.notes);
        assert!(doc.meta.iter().any(|m| m.k == "size" && m.v == crate::util::size(size)), "{:?}", doc.meta);
    }
}
