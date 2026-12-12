//! Structured documents: JSON (strict, JSON5, JSONC, Hjson), JSON lines,
//! XML, TOML, YAML, INI and their kin, shown as an expandable tree; a
//! notebook as the page it is.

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
        .note(format!("the file is larger than {} MB: its text is shown, not parsed", DATA_CAP / (1024 * 1024)))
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
        "json" | "geojson" | "ipynb" | "hjson" | "json5" => {
            // Strict JSON first; what people write by hand (comments,
            // bare keys, trailing commas) second, whatever the name.
            let parsed = serde_json::from_str::<serde_json::Value>(&text).or_else(|strict| {
                relaxed::parse(&text).map_err(|e| if matches!(id, "hjson" | "json5") { e } else { strict.to_string() })
            });
            match parsed {
                Ok(v) if id == "ipynb" && v.get("cells").is_some_and(|c| c.is_array()) => {
                    return Ok(notebook(doc, fmt.label(), &v));
                }
                Ok(v) => {
                    if id == "geojson" {
                        doc = geo_meta(doc, &v);
                    }
                    json_tree(&v)
                }
                // Not the JSON its name promised: its text still opens, with
                // the parser's reason beside it.
                Err(e) => {
                    let (shown, cut) = util::cap_text(&text);
                    let mut doc = doc
                        .clone()
                        .summary(format!("{} · its text", fmt.label()))
                        .note(format!("it does not parse as {}: {e}", fmt.label()))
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
            }
        }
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

/// A notebook as the page it is: its markdown cells as markdown, its code
/// cells as fenced code in the kernel's language, their text outputs
/// under them. Pictures and widgets in outputs are named, not embedded.
fn notebook(doc: Doc, label: &str, v: &serde_json::Value) -> Doc {
    // A cell's `source` (and an output's `text`) is a string or its lines.
    let joined = |v: Option<&serde_json::Value>| match v {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Array(lines)) => lines.iter().filter_map(|l| l.as_str()).collect(),
        _ => String::new(),
    };
    // A fence longer than any backtick run inside what it holds.
    let fenced = |lang: &str, body: &str| {
        let longest = body.split(|c| c != '`').map(str::len).max().unwrap_or(0);
        let fence = "`".repeat(longest.max(2) + 1);
        format!("{fence}{lang}\n{}\n{fence}\n\n", body.trim_end_matches('\n'))
    };
    let lang = v
        .pointer("/metadata/kernelspec/language")
        .or_else(|| v.pointer("/metadata/language_info/name"))
        .and_then(|l| l.as_str())
        .unwrap_or("python");
    let cells = v["cells"].as_array().map(Vec::as_slice).unwrap_or_default();
    let (mut source, mut code, mut prose) = (String::new(), 0usize, 0usize);
    for cell in cells {
        if source.len() > crate::schema::TEXT_CAP {
            break;
        }
        let body = joined(cell.get("source"));
        match cell.get("cell_type").and_then(|t| t.as_str()) {
            Some("markdown") => {
                prose += 1;
                source.push_str(body.trim_end());
                source.push_str("\n\n");
            }
            Some("code") => {
                code += 1;
                source.push_str(&fenced(lang, &body));
                for out in cell.get("outputs").and_then(|o| o.as_array()).map(Vec::as_slice).unwrap_or_default() {
                    let text = match out.get("output_type").and_then(|t| t.as_str()) {
                        Some("stream") => joined(out.get("text")),
                        Some("error") => format!(
                            "{}: {}",
                            out.get("ename").and_then(|e| e.as_str()).unwrap_or("error"),
                            out.get("evalue").and_then(|e| e.as_str()).unwrap_or("")
                        ),
                        _ => match out.get("data").and_then(|d| d.as_object()) {
                            Some(data) if data.contains_key("text/plain") => joined(data.get("text/plain")),
                            Some(data) => data.keys().map(|k| format!("[{k}]")).collect::<Vec<_>>().join(" "),
                            None => String::new(),
                        },
                    };
                    if !text.trim().is_empty() {
                        source.push_str(&fenced("", &text));
                    }
                }
            }
            // A raw cell is text for another tool: shown as it is.
            _ => source.push_str(&fenced("", &body)),
        }
    }
    let (source, cut) = util::cap_text(&source);
    let mut doc = doc
        .meta("cells", cells.len().to_string())
        .meta("code cells", code.to_string())
        .meta("markdown cells", prose.to_string())
        .meta("language", lang)
        .summary(format!("{label} · {} · {lang}", util::counted(cells.len(), "cell", "cells")));
    if let Some(n) = v.get("nbformat").and_then(|n| n.as_u64()) {
        let minor = v.get("nbformat_minor").and_then(|n| n.as_u64()).unwrap_or(0);
        doc = doc.meta("notebook format", format!("{n}.{minor}"));
    }
    if cut {
        doc = doc.note("only the first 2 MB are shown");
    }
    doc.body(Body::Markdown { source })
}

/// What a GeoJSON document holds: its type, its features, their geometry.
fn geo_meta(mut doc: Doc, v: &serde_json::Value) -> Doc {
    if let Some(t) = v.get("type").and_then(|t| t.as_str()) {
        doc = doc.meta("type", t);
    }
    if let Some(features) = v.get("features").and_then(|f| f.as_array()) {
        doc = doc.meta("features", features.len().to_string());
        let mut kinds: Vec<&str> =
            features.iter().take(NODE_CAP).filter_map(|f| f.pointer("/geometry/type")?.as_str()).collect();
        kinds.sort_unstable();
        kinds.dedup();
        if !kinds.is_empty() {
            doc = doc.meta("geometry", kinds.join(", "));
        }
    }
    doc
}

/// JSON as people write it by hand — JSON5, JSONC and Hjson — into the
/// value strict JSON gives: comments (`//`, `/* */`, `#`), bare keys,
/// single-quoted and `\'\'\'` strings, trailing or missing commas, hex and
/// signed numbers, an Hjson quoteless value up to its line's end, and a
/// root object without its braces.
mod relaxed {
    use serde_json::{Map, Value};

    /// Nesting past this is refused, as strict JSON's parser refuses it:
    /// a file of `[[[[…` must not spend the stack.
    const DEPTH: usize = 128;

    pub fn parse(text: &str) -> Result<Value, String> {
        let mut p = P { s: text, i: 0 };
        p.skip();
        let v = if matches!(p.peek(), Some(b'{' | b'[')) { p.value(0, false)? } else { p.object(0, false)? };
        p.skip();
        if p.i < p.s.len() { Err(p.fail("something after the document's end")) } else { Ok(v) }
    }

    struct P<'a> {
        s: &'a str,
        i: usize,
    }

    impl<'a> P<'a> {
        fn peek(&self) -> Option<u8> {
            self.s.as_bytes().get(self.i).copied()
        }

        fn rest(&self) -> &'a str {
            &self.s[self.i..]
        }

        fn fail(&self, why: &str) -> String {
            format!("{why} at line {}", self.s[..self.i].matches('\n').count() + 1)
        }

        /// Past whitespace and comments.
        fn skip(&mut self) {
            loop {
                let rest = self.rest();
                let trimmed = rest.trim_start();
                self.i += rest.len() - trimmed.len();
                if trimmed.starts_with('#') || trimmed.starts_with("//") {
                    self.i += trimmed.find('\n').unwrap_or(trimmed.len());
                } else if trimmed.starts_with("/*") {
                    self.i += trimmed.find("*/").map_or(trimmed.len(), |e| e + 2);
                } else {
                    return;
                }
            }
        }

        fn value(&mut self, depth: usize, listed: bool) -> Result<Value, String> {
            if depth > DEPTH {
                return Err(self.fail("nested too deep"));
            }
            match self.peek() {
                Some(b'{') => {
                    self.i += 1;
                    self.object(depth + 1, true)
                }
                Some(b'[') => {
                    self.i += 1;
                    let mut items = Vec::new();
                    loop {
                        self.skip();
                        match self.peek() {
                            Some(b']') => {
                                self.i += 1;
                                return Ok(Value::Array(items));
                            }
                            Some(b',') => self.i += 1,
                            Some(_) => items.push(self.value(depth + 1, true)?),
                            None => return Err(self.fail("a list is not closed")),
                        }
                    }
                }
                Some(b'"' | b'\'') => self.string().map(Value::String),
                Some(_) => self.bare(listed),
                None => Err(self.fail("a value is missing")),
            }
        }

        /// An object's members up to its `}` — or, for a root without
        /// braces, up to the text's end.
        fn object(&mut self, depth: usize, braced: bool) -> Result<Value, String> {
            let mut map = Map::new();
            loop {
                self.skip();
                let key = match self.peek() {
                    Some(b'}') if braced => {
                        self.i += 1;
                        return Ok(Value::Object(map));
                    }
                    None if braced => return Err(self.fail("an object is not closed")),
                    None => return Ok(Value::Object(map)),
                    Some(b',') => {
                        self.i += 1;
                        continue;
                    }
                    Some(b'"' | b'\'') => self.string()?,
                    Some(_) => {
                        let rest = self.rest();
                        let end = rest.find([':', '\n', '{', '}', '[', ']', ',']).unwrap_or(rest.len());
                        let key = rest[..end].trim();
                        if key.is_empty() {
                            return Err(self.fail("a key is missing"));
                        }
                        self.i += end;
                        key.to_string()
                    }
                };
                self.skip();
                if self.peek() != Some(b':') {
                    return Err(self.fail("a key has no `:`"));
                }
                self.i += 1;
                self.skip();
                map.insert(key, self.value(depth, false)?);
            }
        }

        /// A quoted string: `"…"`, `'…'` with JSON's escapes, or Hjson's
        /// `\'\'\'…\'\'\'` taken as it is written.
        fn string(&mut self) -> Result<String, String> {
            if let Some(body) = self.rest().strip_prefix("\'\'\'") {
                let end = body.find("\'\'\'").ok_or_else(|| self.fail("a \'\'\' string is not closed"))?;
                self.i += end + 6;
                return Ok(body[..end].trim_matches('\n').to_string());
            }
            let quote = self.rest().chars().next().unwrap_or('"');
            let mut out = String::new();
            let mut chars = self.rest().char_indices().skip(1);
            while let Some((at, c)) = chars.next() {
                if c == quote {
                    self.i += at + 1;
                    return Ok(out);
                }
                if c != '\\' {
                    out.push(c);
                    continue;
                }
                let hex = |n: usize, chars: &mut dyn Iterator<Item = (usize, char)>| {
                    let digits: String = chars.take(n).map(|(_, c)| c).collect();
                    u32::from_str_radix(&digits, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}')
                };
                match chars.next().map(|(_, c)| c) {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('b') => out.push('\u{8}'),
                    Some('f') => out.push('\u{c}'),
                    Some('0') => out.push('\0'),
                    Some('u') => out.push(hex(4, &mut chars)),
                    Some('x') => out.push(hex(2, &mut chars)),
                    // A backslash before a line's end joins the lines.
                    Some('\n') => {}
                    Some(c) => out.push(c),
                    None => break,
                }
            }
            Err(self.fail("a string is not closed"))
        }

        /// A value without quotes: a number, `true`, `false`, `null` —
        /// or, as Hjson allows, a string that runs to its line's end (in
        /// a list, `listed`, to the item's end: `[a, b]` is two items).
        fn bare(&mut self, listed: bool) -> Result<Value, String> {
            let rest = self.rest();
            let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
            let token = line[..line.find([',', ']', '}']).unwrap_or(line.len())].trim();
            // A comment may follow a number on its line.
            let token = token.split("//").next().unwrap_or(token).split("/*").next().unwrap_or(token).trim();
            let known = match token {
                "true" => Some(Value::Bool(true)),
                "false" => Some(Value::Bool(false)),
                "null" => Some(Value::Null),
                _ => number(token),
            };
            match known {
                None if token.is_empty() => Err(self.fail("a value is missing")),
                None if !listed => {
                    self.i += line.len();
                    Ok(Value::String(line.trim().to_string()))
                }
                known => {
                    self.i += line.find(token).unwrap_or(0) + token.len();
                    Ok(known.unwrap_or_else(|| Value::String(token.to_string())))
                }
            }
        }
    }

    /// A JSON5 number: signed, hex, a bare `.5` or `5.`; what JSON cannot
    /// hold (`Infinity`, `NaN`) keeps its word.
    fn number(t: &str) -> Option<Value> {
        let (neg, digits) = match t.strip_prefix('-') {
            Some(d) => (true, d),
            None => (false, t.strip_prefix('+').unwrap_or(t)),
        };
        if matches!(digits, "Infinity" | "NaN") {
            return Some(Value::String(t.to_string()));
        }
        if let Some(hex) = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
            let n = i64::from_str_radix(hex, 16).ok()?;
            return Some(Value::from(if neg { -n } else { n }));
        }
        if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return None;
        }
        if let Ok(n) = t.parse::<i64>() {
            return Some(Value::from(n));
        }
        serde_json::Number::from_f64(t.parse::<f64>().ok()?).map(Value::Number)
    }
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
            nodes.push(Node::new(depth, "#text", entities(before).chars().take(120).collect::<String>()));
        }
        // A comment or a CDATA block ends at its own closer: a `>` inside
        // it closes nothing.
        let whole = [("<!--", "-->", "#comment"), ("<![CDATA[", "]]>", "#text")]
            .into_iter()
            .find(|(start, ..)| text[open..].starts_with(start));
        if let Some((start, end, label)) = whole {
            let body = &text[open + start.len()..];
            let len = body.find(end).unwrap_or(body.len());
            nodes.push(Node::new(depth, label, body[..len].trim().chars().take(120).collect::<String>()));
            at = (open + start.len() + len + end.len()).min(text.len());
            if nodes.len() >= NODE_CAP {
                return (nodes, Some("more than 20,000 nodes: only the first are shown".into()));
            }
            continue;
        }
        let Some(close) = text[open..].find('>') else { break };
        let close = open + close;
        let body = &text[open + 1..close];
        if body.starts_with('?') || body.starts_with('!') {
            // declaration, doctype: shown flat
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

/// XML's five named entities, as the characters they stand for.
fn entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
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
/// also takes nested lists. Flow collections, anchors and block scalars
/// are shown as they are written, not resolved.
fn yaml_tree(text: &str) -> (Vec<Node>, Option<String>) {
    let mut nodes = Vec::new();
    // The indents open above this line: a line's depth is how many of
    // them are shallower than its own, whatever width the file indents by.
    let mut open: Vec<usize> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') || matches!(line.trim_end(), "---" | "...") {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        open.retain(|i| *i < indent);
        let depth = open.len();
        open.push(indent);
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

    /// A JSON file's keys read in the file's order, not the alphabet's.
    #[test]
    fn json_keeps_its_keys_in_file_order() {
        let p = temp("a.json", br#"{"zeta":1,"alpha":2}"#);
        let Body::Tree { nodes } = read(&p, Some("json")).unwrap().body else { panic!("not a tree") };
        assert_eq!(nodes.iter().map(|n| n.label.as_str()).collect::<Vec<_>>(), ["zeta", "alpha"]);
    }

    #[test]
    fn json5_and_hjson_parse_as_people_write_them() {
        let v = relaxed::parse("{a: 1, b: 'x', /* c */ d: [1, 2,], e: 0x10, f: -.5, // end\n}").unwrap();
        assert_eq!(v, serde_json::json!({"a": 1, "b": "x", "d": [1, 2], "e": 16, "f": -0.5}));
        let v = relaxed::parse(
            "{\n  # a comment\n  a: 1\n  b: some text, with a comma\n  c: \'\'\'\n  two\n  lines\n  \'\'\'\n}",
        )
        .unwrap();
        assert_eq!(v["a"], 1);
        assert_eq!(v["b"], "some text, with a comma");
        assert_eq!(v["c"], "  two\n  lines\n  ");
        // A root without braces; escapes; strict JSON is relaxed JSON too.
        assert_eq!(
            relaxed::parse("name: view\nlist: [a, b]\n").unwrap(),
            serde_json::json!({"name": "view", "list": ["a", "b"]})
        );
        assert_eq!(relaxed::parse(r#"{"s": "a\u00e9\n"}"#).unwrap()["s"], "a\u{e9}\n");
        // A broken one says where; a wall of brackets never spends the stack.
        assert!(relaxed::parse("{a: [1, 2").unwrap_err().contains("line 1"));
        assert!(relaxed::parse("[}").is_err() && relaxed::parse("{a: }").is_err());
        assert!(relaxed::parse(&"[".repeat(100_000)).unwrap_err().contains("too deep"));
        let p = temp("a.json5", b"{a: 1, b: 'x',}\n");
        let Body::Tree { nodes } = read(&p, Some("json5")).unwrap().body else { panic!("not a tree") };
        assert_eq!(nodes.len(), 2);
        // A config with comments named `.json` (a tsconfig) opens as its tree too.
        let p = temp("tsconfig.json", b"{\n  // comment\n  \"strict\": true,\n}\n");
        assert!(matches!(read(&p, Some("json")).unwrap().body, Body::Tree { .. }));
    }

    #[test]
    fn a_notebook_reads_as_its_page() {
        let nb = br##"{"cells": [
            {"cell_type": "markdown", "source": ["# Title\n", "words"]},
            {"cell_type": "code", "source": "print(1+2)", "outputs": [
                {"output_type": "stream", "text": ["3\n"]},
                {"output_type": "display_data", "data": {"image/png": "AAAA"}}]}],
            "metadata": {"kernelspec": {"language": "python"}}, "nbformat": 4, "nbformat_minor": 5}"##;
        let p = temp("a.ipynb", nb);
        let doc = read(&p, Some("ipynb")).unwrap();
        let Body::Markdown { source } = &doc.body else { panic!("{:?}", doc.body) };
        assert!(source.starts_with("# Title\nwords\n\n```python\nprint(1+2)\n```\n\n```\n3\n```"), "{source}");
        assert!(source.contains("[image/png]") && !source.contains("AAAA"), "{source}");
        assert!(doc.summary.contains("2 cells"), "{}", doc.summary);
        // JSON that is no notebook keeps its tree.
        let p = temp("b.ipynb", br#"{"a": 1}"#);
        assert!(matches!(read(&p, Some("ipynb")).unwrap().body, Body::Tree { .. }));
    }

    #[test]
    fn yaml_depth_follows_any_indent_width() {
        let (nodes, _) = yaml_tree("---\na:\n    b:\n        c: 1\n    d: 2\ne: 3\n");
        let flat: Vec<(usize, &str)> = nodes.iter().map(|n| (n.depth, n.label.as_str())).collect();
        assert_eq!(flat, [(0, "a"), (1, "b"), (2, "c"), (1, "d"), (0, "e")]);
    }

    #[test]
    fn xml_comments_and_cdata_end_at_their_own_closers() {
        let (nodes, _) = xml_tree("<a><!-- x > y --><b><![CDATA[1 < 2 > 0]]></b><c>&lt;tag&gt; &amp; more</c></a>");
        let flat: Vec<(usize, &str, &str)> =
            nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect();
        assert_eq!(
            flat,
            [
                (0, "a", ""),
                (1, "#comment", "x > y"),
                (1, "b", ""),
                (2, "#text", "1 < 2 > 0"),
                (1, "c", ""),
                (2, "#text", "<tag> & more")
            ]
        );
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
