//! Structured documents: JSON (strict, JSON5, JSONC, Hjson), JSON lines,
//! XML, TOML, YAML, INI and their kin, shown as an expandable tree; a
//! notebook as the page it is.

use crate::dkit::{self, Val};
use crate::registry;
use crate::schema::{Body, Doc, Node};
use crate::util;
use std::path::Path;

pub(crate) mod json;
mod toml;
mod yaml;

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
    // The pack's own formats (binary serializations, feeds, models…).
    if let Some(doc) = crate::dkit::read(path, &id) {
        return doc;
    }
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
    if let Some(doc) = crate::dkit::read_bytes(doc, id, bytes) {
        return doc;
    }
    let fmt = registry::by_id(id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let (decoded, _) = util::decode(bytes);
    let text = decoded;
    let mut doc = doc.clone().meta("size", util::size(bytes.len() as u64));
    // Strict JSON keeps every number as it is written; rows of like
    // objects are a table.
    if id == "json"
        && let Ok(parsed) = json::parse(&text)
    {
        return Ok(json_doc(doc, fmt.label(), parsed));
    }
    if matches!(id, "jsonl" | "ndjson")
        && let Some(doc) = json_lines(&doc, fmt.label(), &text)
    {
        return Ok(doc);
    }
    if id == "xml" {
        return Ok(xml_doc(doc, fmt.label(), &text));
    }
    if id == "yaml" {
        match yaml::parse(&text) {
            Ok(value) => {
                let (nodes, total) = dkit::nodes(&value);
                if total > NODE_CAP {
                    doc = doc.note(format!("{total} entries: the first {NODE_CAP} are shown"));
                }
                return Ok(doc
                    .meta("entries", total.to_string())
                    .summary(format!("{} · {}", fmt.label(), util::counted(total, "entry", "entries")))
                    .body(Body::Tree { nodes }));
            }
            // Not YAML this reader follows: its lines, by their indents,
            // with the reason.
            Err(why) => {
                doc = doc.note(format!("it does not parse as YAML ({why}): its lines are shown by their indentation"))
            }
        }
    }
    if id == "toml" {
        let (value, why) = toml::parse(&text);
        let (nodes, total) = dkit::nodes(&value);
        if let Some(why) = why {
            doc = doc.note(format!("it stops parsing as TOML: {why}; what came before is shown"));
        }
        if total > NODE_CAP {
            doc = doc.note(format!("{total} entries: the first {NODE_CAP} are shown"));
        }
        return Ok(doc
            .meta("entries", total.to_string())
            .summary(format!("{} · {}", fmt.label(), util::counted(total, "entry", "entries")))
            .body(Body::Tree { nodes }));
    }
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

/// The most columns a table of objects shows.
const COLUMNS: usize = 200;

/// Objects that share their keys, as a table's columns and rows: at
/// least two, each an object, and no wider together than twice the
/// first (a list of unlike things stays a tree).
fn uniform(items: &[Val]) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    let [Val::Map(first), _, ..] = items else { return None };
    let mut columns: Vec<String> = Vec::new();
    for item in items {
        let Val::Map(pairs) = item else { return None };
        for (k, _) in pairs {
            let k = k.shown();
            if !columns.contains(&k) {
                columns.push(k);
            }
        }
        if columns.len() > COLUMNS.min((first.len() * 2).max(first.len() + 8)) {
            return None;
        }
    }
    if columns.is_empty() {
        return None;
    }
    let cell = |v: &Val| match v {
        Val::List(_) | Val::Map(_) => {
            let mut out = String::new();
            json::compact(v, &mut out);
            out
        }
        Val::Null => String::new(),
        other => other.shown(),
    };
    let rows = items
        .iter()
        .take(dkit::ROW_CAP)
        .map(|item| columns.iter().map(|c| item.get(c).map(cell).unwrap_or_default()).collect())
        .collect();
    Some((columns, rows))
}

/// A table of like objects as its document; `what` says where the rows
/// came from.
fn objects_table(doc: Doc, label: &str, columns: Vec<String>, rows: Vec<Vec<String>>, total: usize, what: &str) -> Doc {
    let mut doc = doc
        .meta("rows", total.to_string())
        .meta("columns", columns.len().to_string())
        .summary(format!(
            "{label} · {} × {}",
            util::counted(total, "row", "rows"),
            util::counted(columns.len(), "column", "columns")
        ))
        .note(format!("{what}: shown as a table, a row per object (nested values as JSON)"));
    if total > rows.len() {
        doc = doc.note(format!("{total} rows: the first {} are shown", rows.len()));
    }
    doc.body(Body::Table { columns, rows, total, mono: false })
}

/// A strict JSON document: a table when it is rows of like objects,
/// else its tree, every number as written.
fn json_doc(doc: Doc, label: &str, parsed: json::Parsed) -> Doc {
    let mut doc = doc;
    if parsed.deep {
        doc = doc.note(format!("nested deeper than {}: what is below is left out", dkit::DEPTH));
    }
    if let Val::List(items) = &parsed.value
        && let Some((columns, rows)) = uniform(items)
    {
        return objects_table(doc, label, columns, rows, items.len(), "an array of objects with the same keys");
    }
    let (nodes, total) = dkit::nodes(&parsed.value);
    if total > NODE_CAP {
        doc = doc.note(format!("{total} entries: the first {NODE_CAP} are shown"));
    }
    doc.meta("entries", total.to_string())
        .summary(format!("{label} · {}", util::counted(total, "entry", "entries")))
        .body(Body::Tree { nodes })
}

/// JSON lines whose every line is a like object, as a table; `None`
/// when they are not (the tree shows them line by line).
fn json_lines(doc: &Doc, label: &str, text: &str) -> Option<Doc> {
    let mut items = Vec::new();
    let mut total = 0usize;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        total += 1;
        if items.len() < dkit::ROW_CAP {
            items.push(json::parse(line).ok()?.value);
        }
    }
    let (columns, rows) = uniform(&items)?;
    Some(objects_table(doc.clone(), label, columns, rows, total, "every line is an object with the same keys"))
}

/// An XML document as its tree: an element with its text as its value,
/// its attributes as `@name` rows, mixed text and comments in place.
/// Its DOCTYPE is never followed.
fn xml_doc(doc: Doc, label: &str, text: &str) -> Doc {
    let parsed = match dkit::xml::parse(text) {
        Ok(p) => p,
        Err(why) => {
            let (shown, _) = util::cap_text(text);
            return doc
                .summary(format!("{label} · its text"))
                .note(format!("it does not parse as XML: {why}"))
                .body(Body::Text { text: shown, lang: Some("xml".into()), mono: true, lines: text.lines().count() });
        }
    };
    let mut nodes = Vec::new();
    let mut total = 0usize;
    xml_rows(&parsed.root, 0, &mut nodes, &mut total);
    let mut doc = doc;
    if !parsed.decl.is_empty() {
        doc = doc.meta("declaration", parsed.decl.clone());
    }
    let spaces: Vec<String> = parsed
        .root
        .attrs
        .iter()
        .filter(|(k, _)| k == "xmlns" || k.starts_with("xmlns:"))
        .map(|(k, v)| match k.strip_prefix("xmlns:") {
            Some(prefix) => format!("{prefix} = {v}"),
            None => v.clone(),
        })
        .collect();
    if !spaces.is_empty() {
        doc = doc.meta("namespaces", spaces.join(", "));
    }
    doc = doc.meta("root", parsed.root.name.clone()).meta("entries", total.to_string());
    if !parsed.doctype.is_empty() {
        doc = doc.note(format!(
            "a DOCTYPE ({}) is present: it is not fetched, and its entities are not expanded",
            parsed.doctype
        ));
    }
    if parsed.cut {
        doc = doc.note("the document is cut: it is larger or nested deeper than is read");
    }
    if total > NODE_CAP {
        doc = doc.note(format!("{total} entries: the first {NODE_CAP} are shown"));
    }
    doc.summary(format!("{label} · {}", util::counted(total, "entry", "entries"))).body(Body::Tree { nodes })
}

/// One element's rows (the parser bounds the depth).
fn xml_rows(e: &dkit::xml::El, depth: usize, out: &mut Vec<Node>, total: &mut usize) {
    use dkit::xml::Kid;
    let mut push = |depth: usize, label: &str, value: String| {
        *total += 1;
        if out.len() < NODE_CAP {
            out.push(Node::new(depth, label, value));
        }
    };
    // Text alone is the element's value; among elements it is a row.
    let nested = e.kids.iter().any(|k| !matches!(k, Kid::Text(_)));
    let one_line = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    push(depth, &e.name, if nested { String::new() } else { one_line(&e.text()) });
    for (k, v) in &e.attrs {
        push(depth + 1, &format!("@{k}"), v.clone());
    }
    if !nested {
        return;
    }
    for kid in &e.kids {
        match kid {
            Kid::El(child) => xml_rows(child, depth + 1, out, total),
            Kid::Text(t) => {
                let mut push = |value: String| {
                    *total += 1;
                    if out.len() < NODE_CAP {
                        out.push(Node::new(depth + 1, "#text", value));
                    }
                };
                push(one_line(t));
            }
            Kid::Comment(c) => {
                *total += 1;
                if out.len() < NODE_CAP {
                    out.push(Node::new(depth + 1, "#comment", one_line(c)));
                }
            }
        }
    }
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

    fn tree(doc: &Doc) -> Vec<(usize, &str, &str)> {
        let Body::Tree { nodes } = &doc.body else { panic!("{:?}", doc.body) };
        nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect()
    }

    #[test]
    fn xml_nests_by_its_tags() {
        let p = temp("a.xml", b"<rss><channel><title>Hi</title></channel></rss>");
        let doc = read(&p, Some("xml")).unwrap();
        assert_eq!(tree(&doc), [(0, "rss", ""), (1, "channel", ""), (2, "title", "Hi")]);
    }

    #[test]
    fn xml_shows_attributes_namespaces_and_mixed_content() {
        let src = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE doc [<!ENTITY lol \"lol\"><!ENTITY big \"&lol;&lol;\">]>\n\
                   <doc xmlns=\"urn:d\" xmlns:x=\"urn:x\" id=\"1\"><x:item a='b &amp; c'>one</x:item>\
                   <p>mixed <b>bold</b> tail &big; &#233;</p><empty/></doc>";
        let p = temp("a.xml", src.as_bytes());
        let doc = read(&p, Some("xml")).unwrap();
        assert_eq!(
            tree(&doc),
            [
                (0, "doc", ""),
                (1, "@xmlns", "urn:d"),
                (1, "@xmlns:x", "urn:x"),
                (1, "@id", "1"),
                (1, "x:item", "one"),
                (2, "@a", "b & c"),
                (1, "p", ""),
                (2, "#text", "mixed"),
                (2, "b", "bold"),
                (2, "#text", "tail &big; \u{e9}"),
                (1, "empty", ""),
            ]
        );
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str()).unwrap();
        assert_eq!(meta("namespaces"), "urn:d, x = urn:x");
        assert_eq!(meta("declaration"), "version=\"1.0\" encoding=\"UTF-8\"");
        // The DOCTYPE's entities are said, never expanded.
        assert!(doc.notes.iter().any(|n| n.contains("not expanded")), "{:?}", doc.notes);
        // Words under the name open as text with the reason.
        let p = temp("b.xml", b"no tags here");
        let doc = read(&p, Some("xml")).unwrap();
        assert!(matches!(doc.body, Body::Text { .. }) && doc.notes[0].contains("does not parse as XML"));
    }

    #[test]
    fn json_keeps_big_numbers_and_tables_like_objects() {
        let p =
            temp("n.json", br#"{"big": 123456789012345678901234567890, "f": 0.1000000000000000000001, "e": 1e400}"#);
        let doc = read(&p, Some("json")).unwrap();
        assert_eq!(
            tree(&doc),
            [(0, "big", "123456789012345678901234567890"), (0, "f", "0.1000000000000000000001"), (0, "e", "1e400")]
        );
        // Rows of like objects are a table; unlike things stay a tree.
        let p = temp(
            "rows.json",
            br#"[{"id": 1, "name": "ada", "tags": ["x"]}, {"id": 2, "name": null, "extra": {"k": 1}}]"#,
        );
        let doc = read(&p, Some("json")).unwrap();
        let Body::Table { columns, rows, total, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(columns, &["id", "name", "tags", "extra"]);
        assert_eq!(rows, &[vec!["1", "ada", "[\"x\"]", ""], vec!["2", "", "", "{\"k\":1}"]]);
        assert_eq!(*total, 2);
        assert!(doc.notes.iter().any(|n| n.contains("shown as a table")), "{:?}", doc.notes);
        let p = temp("mixed.json", br#"[{"a": 1}, 2, "x"]"#);
        assert!(matches!(read(&p, Some("json")).unwrap().body, Body::Tree { .. }));
        // A wall of brackets is cut and said, never followed down the stack.
        let p = temp("deep.json", "[".repeat(50_000).as_bytes());
        _ = read(&p, Some("json")).unwrap();
        let deep = format!("{}1{}", "[".repeat(500), "]".repeat(500));
        let p = temp("deep2.json", deep.as_bytes());
        let doc = read(&p, Some("json")).unwrap();
        assert!(doc.notes.iter().any(|n| n.contains("nested deeper")), "{:?}", doc.notes);
    }

    /// The expected tree is what Python's `tomllib` loads from the same text.
    #[test]
    fn toml_parses_tables_arrays_and_every_string() {
        let src = "# top\ntitle = \"TOML \\\"x\\\" \\u00e9\"\nn = 0xDEAD_BEEF\nwhen = 1979-05-27T07:32:00-08:00\nflag = true\n\
                   [owner]\nname = 'Tom'\n\"quoted key\".sub = 1\n[[fruit]]\nname = \"apple\"\ncolors = [\"red\",\n  \"green\", # c\n]\n\
                   [fruit.physical]\nshape = \"round\"\n[[fruit]]\nname = \"banana\"\npoint = { x = 1, y = { z = 2 } }\n\
                   multi = \"\"\"\nline one \\\n   joined\ntwo\"\"\"\nlit = '''\nraw \\n'''\n";
        let p = temp("a.toml", src.as_bytes());
        let doc = read(&p, Some("toml")).unwrap();
        assert!(doc.notes.is_empty(), "{:?}", doc.notes);
        assert_eq!(
            tree(&doc),
            [
                (0, "title", "TOML \"x\" \u{e9}"),
                (0, "n", "0xDEAD_BEEF"),
                (0, "when", "1979-05-27T07:32:00-08:00"),
                (0, "flag", "true"),
                (0, "owner", ""),
                (1, "name", "Tom"),
                (1, "quoted key", ""),
                (2, "sub", "1"),
                (0, "fruit", ""),
                (1, "[0]", ""),
                (2, "name", "apple"),
                (2, "colors", ""),
                (3, "[0]", "red"),
                (3, "[1]", "green"),
                (2, "physical", ""),
                (3, "shape", "round"),
                (1, "[1]", ""),
                (2, "name", "banana"),
                (2, "point", ""),
                (3, "x", "1"),
                (3, "y", ""),
                (4, "z", "2"),
                (2, "multi", "line one joined\u{21b5}two"),
                (2, "lit", "raw \\n"),
            ]
        );
        // A break keeps what came before it, and says its line.
        let p = temp("b.toml", b"a = 1\n[t]\nb = \nc = 3\n");
        let doc = read(&p, Some("toml")).unwrap();
        assert_eq!(tree(&doc), [(0, "a", "1"), (0, "t", "")]);
        assert!(doc.notes[0].contains("line 3"), "{:?}", doc.notes);
        for bad in ["a = 1\na = 2\n", "a = \"open\n", "[t\n", "a = [1, 2\n", "a = {x = 1\n", "= 1\n", "a = 1 b = 2\n"] {
            let p = temp("c.toml", bad.as_bytes());
            assert!(!read(&p, Some("toml")).unwrap().notes.is_empty(), "{bad}");
        }
        let p = temp("d.toml", format!("a = {}", "[".repeat(100_000)).as_bytes());
        assert!(read(&p, Some("toml")).unwrap().notes[0].contains("too deep"));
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

    fn yaml(src: &str) -> Doc {
        let p = temp("a.yaml", src.as_bytes());
        read(&p, Some("yaml")).unwrap()
    }

    #[test]
    fn yaml_parses_blocks_flows_and_scalars() {
        let doc = yaml(
            "# a config\nname: view  # trailing\nurl: http://example.org/a#frag\nquoted: \"a # b\\n\\u00e9\"\nsingle: 'it''s'\n\
             empty:\nnull_value: ~\nflag: true\nlist:\n- one\n- two: 2\n  three: 3\n- - nested\n  - deeper\nmap:\n    a: 1\n    b:\n        - x\n\
             flow: {k: [1, 2, {z: 'q'}], \"s\": yes}\nmulti: [a,\n  b,\n  c]\nplain: several words\n  go on here\n\
             literal: |\n  line 1\n    indented # kept\n\n  line 3\nfolded: >-\n  joined\n  words\n\n  new para\nlast: 12:30\n",
        );
        assert!(doc.notes.is_empty(), "{:?}", doc.notes);
        assert_eq!(
            tree(&doc),
            [
                (0, "name", "view"),
                (0, "url", "http://example.org/a#frag"),
                (0, "quoted", "a # b\u{21b5}\u{e9}"),
                (0, "single", "it's"),
                (0, "empty", "null"),
                (0, "null_value", "null"),
                (0, "flag", "true"),
                (0, "list", ""),
                (1, "[0]", "one"),
                (1, "[1]", ""),
                (2, "two", "2"),
                (2, "three", "3"),
                (1, "[2]", ""),
                (2, "[0]", "nested"),
                (2, "[1]", "deeper"),
                (0, "map", ""),
                (1, "a", "1"),
                (1, "b", ""),
                (2, "[0]", "x"),
                (0, "flow", ""),
                (1, "k", ""),
                (2, "[0]", "1"),
                (2, "[1]", "2"),
                (2, "[2]", ""),
                (3, "z", "q"),
                (1, "s", "yes"),
                (0, "multi", ""),
                (1, "[0]", "a"),
                (1, "[1]", "b"),
                (1, "[2]", "c"),
                (0, "plain", "several words go on here"),
                (0, "literal", "line 1\u{21b5}  indented # kept\u{21b5}\u{21b5}line 3\u{21b5}"),
                (0, "folded", "joined words\u{21b5}new para"),
                (0, "last", "12:30"),
            ]
        );
    }

    /// What follows a dash, a `?` or a `:` is a node at its own column,
    /// under the mark's: a block scalar's lines, an anchored mapping.
    #[test]
    fn yaml_measures_a_node_from_its_mark() {
        let has = |doc: &Doc, d: usize, k: &str, v: &str| {
            assert!(doc.notes.iter().all(|n| !n.contains("does not parse")), "{:?}", doc.notes);
            let nodes = tree(doc);
            assert!(nodes.iter().any(|n| *n == (d, k, v)), "{d} {k} {v}: {nodes:?}");
        };
        let ci = yaml(
            "script:\n  - |\n    set -e\n      run\n  - &a\n    name: one\n    with: 2\n  - !T\n    url: x\nlast: 1\n",
        );
        has(&ci, 1, "[0]", "set -e↵  run↵");
        has(&ci, 2, "with", "2");
        has(&ci, 2, "url", "x");
        has(&ci, 0, "last", "1");
        has(&yaml("&id\na: 1\nb: 2\n"), 0, "b", "2");
        has(&yaml("--- !Foo\na: 1\nb: 2\n"), 0, "b", "2");
        has(&yaml("? - x\n  - y\n:\n  - z\nk: 1\n"), 0, "k", "1");
    }

    #[test]
    fn yaml_shows_anchors_aliases_tags_and_documents() {
        let doc = yaml(
            "%YAML 1.2\n---\nbase: &base\n  x: 1\nuse:\n  <<: *base\n  y: !!str 2\nref: *base\n? complex\n: value\n...\n--- # second\n- a\n---\njust text\n",
        );
        assert!(doc.notes.is_empty(), "{:?}", doc.notes);
        assert_eq!(
            tree(&doc),
            [
                (0, "document 1", ""),
                (1, "base", "&base"),
                (2, "x", "1"),
                (1, "use", ""),
                (2, "<<", "*base"),
                (2, "y", "!!str 2"),
                (1, "ref", "*base"),
                (1, "complex", "value"),
                (0, "document 2", ""),
                (1, "[0]", "a"),
                (0, "document 3", "just text"),
            ]
        );
        // A billion laughs is its own few lines: aliases are never expanded.
        let bomb = "a: &a [x, x]\nb: &b [*a, *a]\nc: &c [*b, *b]\nd: [*c, *c, *c, *c]\n";
        assert!(tree(&yaml(bomb)).len() < 20);
        // What it cannot follow opens by indentation, with the reason.
        for bad in ["a: [1, 2\n", "a: \"open\n", "a: 1\n  stray: 2\nb\n"] {
            let doc = yaml(bad);
            assert!(doc.notes.iter().any(|n| n.contains("does not parse as YAML")), "{bad}: {:?}", doc.notes);
            assert!(matches!(doc.body, Body::Tree { .. }));
        }
        let deep = (0..5000).map(|i| format!("{}k:\n", " ".repeat(i))).collect::<String>();
        assert!(yaml(&deep).notes.iter().any(|n| n.contains("too deep")));
        _ = yaml(&"- ".repeat(50_000));
        _ = yaml(&"[".repeat(50_000));
        // A closer of the wrong kind ends the parse; it never loops.
        assert!(yaml("a: [1, }, 2]\n").notes[0].contains("stray closer"));
        assert!(yaml("{a: 1, ]}\n").notes[0].contains("stray closer"));
    }

    #[test]
    fn xml_comments_and_cdata_end_at_their_own_closers() {
        let p = temp("c.xml", b"<a><!-- x > y --><b><![CDATA[1 < 2 > 0]]></b><c>&lt;tag&gt; &amp; more</c></a>");
        let doc = read(&p, Some("xml")).unwrap();
        assert_eq!(
            tree(&doc),
            [(0, "a", ""), (1, "#comment", "x > y"), (1, "b", "1 < 2 > 0"), (1, "c", "<tag> & more")]
        );
    }

    #[test]
    fn jsonl_is_a_table_of_like_objects_or_a_tree_of_lines() {
        let p = temp("a.jsonl", b"{\"a\":1,\"b\":\"x\"}\n\n{\"a\":2}\n");
        let doc = read(&p, Some("jsonl")).unwrap();
        let Body::Table { columns, rows, total, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!((columns.as_slice(), *total), (&["a".to_string(), "b".to_string()][..], 2));
        assert_eq!(rows, &[vec!["1", "x"], vec!["2", ""]]);
        // A line that is no object, or no JSON, keeps the tree of lines.
        let p = temp("b.jsonl", b"{\"a\":1}\n[2]\nnot json\n");
        let doc = read(&p, Some("jsonl")).unwrap();
        let Body::Tree { nodes } = doc.body else { panic!("not a tree") };
        assert!(
            nodes.iter().any(|n| n.label == "line 1") && nodes.iter().any(|n| n.label.starts_with("line 3 (not JSON"))
        );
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
