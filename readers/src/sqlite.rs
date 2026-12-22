//! SQLite databases: every table, view, index and trigger of the schema,
//! each table's columns, its row count and its first rows — read from the
//! file's own pages (a viewer's walk, not a query; nothing is executed).
//!
//! Only the pages a walk needs are read, by seeking: a database of many
//! gigabytes costs its schema and a bounded number of page reads, never
//! its size in memory.

use crate::registry;
use crate::schema::{Body, Doc, Node};
use crate::util;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The most pages one file's walks may read in all: past it, a table's
/// count says it is a floor, and the rest are not walked.
const PAGE_BUDGET: usize = 50_000;

/// The first rows shown of each table.
const SAMPLE: usize = 20;

/// The most of one value's bytes that are read (its head is what is shown).
const VALUE_CAP: usize = 64 * 1024;

/// The most nodes the tree sends.
const NODE_CAP: usize = 20_000;

/// Read a SQLite database.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    // The pack's other databases (Access, Redis, LMDB…).
    if let Some(doc) = crate::dkit::read(path, &id) {
        return doc;
    }
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("sqlite").unwrap());
    let mut file = std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut head = [0u8; 100];
    let got = read_full(&mut file, &mut head);
    if !head[..got].starts_with(b"SQLite format 3\x00") {
        return Err("not a SQLite database: its header is missing".into());
    }
    // The 100-byte header holds every field below: a file cut inside it is
    // named, never read past its end.
    if got < 100 {
        return Err("its header is cut: the database is shorter than 100 bytes".into());
    }
    let be32 = |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let page_size = match u16::from_be_bytes([head[16], head[17]]) {
        1 => 65536,
        n if n.is_power_of_two() && n >= 512 => n as usize,
        _ => return Err("its header has no valid page size".into()),
    };
    let (write_version, read_version) = (head[18], head[19]);
    // Bytes at each page's end the b-trees leave alone (an extension's).
    let usable = page_size.saturating_sub(head[20] as usize).max(480);
    let encoding = match be32(56) {
        1 => "UTF-8",
        2 => "UTF-16 LE",
        3 => "UTF-16 BE",
        _ => "—",
    };
    let auto_vacuum = match (be32(52), be32(64)) {
        (0, _) => "none",
        (_, 0) => "full",
        _ => "incremental",
    };
    let mut doc = fmt
        .doc(path)
        .meta("size", util::size(size))
        .meta("page size", page_size.to_string())
        .meta("pages", size.div_ceil(page_size as u64).to_string())
        .meta("journal mode", if write_version == 2 { "WAL (write ahead log)" } else { "rollback journal" })
        .meta("encoding", encoding)
        .meta("schema format", be32(44).to_string())
        .meta("schema cookie", be32(40).to_string())
        .meta("change counter", be32(24).to_string())
        .meta("user version", be32(60).to_string())
        .meta("free pages", be32(36).to_string())
        .meta("auto-vacuum", auto_vacuum);
    if head[20] > 0 {
        doc = doc.meta("reserved bytes per page", head[20].to_string());
    }
    let app = be32(68);
    if app != 0 {
        doc = doc.meta("application id", application(app, be32(60)));
    }
    // The library version that last wrote it: X.Y.Z as X*1e6 + Y*1e3 + Z.
    let v = be32(96);
    if v > 0 {
        doc = doc.meta("written by", format!("SQLite {}.{}.{}", v / 1_000_000, v / 1000 % 1000, v % 1000));
    }
    if read_version != write_version {
        doc = doc.note("the read and write versions differ: the file may be a copy of a WAL database");
    }
    // The files a database keeps beside itself say what this one lacks.
    let beside = |suffix: &str| {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        std::fs::metadata(name).ok().filter(|m| m.is_file()).map(|m| m.len())
    };
    match beside("-wal") {
        Some(n) if n > 0 => {
            doc = doc
                .meta("write-ahead log", format!("beside it, {}", util::size(n)))
                .note("a -wal file sits beside it: changes not yet checkpointed live there and are not shown");
        }
        _ if write_version == 2 => {
            doc = doc.note("a WAL database with no -wal file beside it: this file holds all of it");
        }
        _ => {}
    }
    if let Some(n) = beside("-journal").filter(|n| *n > 0) {
        doc = doc
            .meta("rollback journal", format!("beside it, {}", util::size(n)))
            .note("a -journal file sits beside it: a transaction was interrupted, and this file may hold half of it");
    }
    if let Some(n) = beside("-shm") {
        doc = doc.meta("shared memory index", format!("beside it, {}", util::size(n)));
    }
    let mut db = Db {
        file,
        page_size,
        usable,
        pages: size.div_ceil(page_size as u64) as usize,
        budget: PAGE_BUDGET,
        utf16: be32(56),
    };
    // The schema is a table like any other, rooted at page 1.
    let mut objects: Vec<Object> = Vec::new();
    db.walk(1, &mut |_, values| {
        if let [Value::Text(kind), Value::Text(name), _, root, sql, ..] = &values[..] {
            let root = if let Value::Int(n) = root { *n as usize } else { 0 };
            let sql = if let Value::Text(s) = sql { s.clone() } else { String::new() };
            objects.push(Object { kind: kind.clone(), name: name.clone(), root, sql });
        }
        objects.len() < 10_000
    });
    // A virtual table's module, and the tables it keeps its data in.
    let virtuals: Vec<(&str, String)> =
        objects.iter().filter_map(|o| Some((o.name.as_str(), module(&o.sql)?))).collect();
    let shadow_of = |name: &str| {
        virtuals.iter().map(|(v, _)| *v).find(|v| {
            name.strip_prefix(v).and_then(|rest| rest.strip_prefix('_')).is_some_and(|suffix| SHADOWS.contains(&suffix))
        })
    };
    // What a person made first; the engine's own bookkeeping after it.
    let low_key = |o: &Object| o.name.starts_with("sqlite_") || shadow_of(&o.name).is_some();
    let ordered = objects.iter().filter(|o| !low_key(o)).chain(objects.iter().filter(|o| low_key(o)));
    let mut nodes: Vec<Node> = Vec::new();
    let mut partial = false;
    // A map's own words about itself: MBTiles' `metadata`, GeoPackage's `gpkg_contents`.
    let mut about: Vec<(String, String)> = Vec::new();
    for o in ordered {
        if nodes.len() >= NODE_CAP {
            break;
        }
        if o.kind != "table" {
            let auto = o.sql.is_empty();
            nodes.push(Node::new(
                0,
                format!("{} {}", o.kind, o.name),
                if auto { "made by the engine for a constraint" } else { "" },
            ));
            if !auto {
                nodes.push(Node::new(1, "sql", one_line(&o.sql, 400)));
            }
            continue;
        }
        if let Some(module) = module(&o.sql) {
            let shadows = objects.iter().filter(|s| shadow_of(&s.name) == Some(o.name.as_str())).count();
            nodes.push(Node::new(
                0,
                format!("virtual table {}", o.name),
                format!(
                    "module {module} · its data lives in {}",
                    util::counted(shadows, "shadow table", "shadow tables")
                ),
            ));
            nodes.push(Node::new(1, "sql", one_line(&o.sql, 400)));
            continue;
        }
        let columns = columns(&o.sql);
        // The columns a record holds, in its order: a virtual generated
        // column is computed, not stored; a table without row ids keeps
        // its primary key first.
        let stored: Vec<&str> = columns.iter().filter(|(_, kind)| !is_virtual(kind)).map(|(n, _)| n.as_str()).collect();
        let without_rowid = o.sql.rsplit(')').next().is_some_and(|t| t.to_ascii_uppercase().contains("WITHOUT"));
        let key = if without_rowid { primary_key(&o.sql, &columns) } else { Vec::new() };
        let order: Vec<&str> = if without_rowid {
            key.iter()
                .map(String::as_str)
                .filter(|k| stored.contains(k))
                .chain(stored.iter().copied().filter(|c| !key.iter().any(|k| k == c)))
                .collect()
        } else {
            stored
        };
        // The column a rowid table keeps in the row's id, not its record.
        let alias = columns
            .iter()
            .find(|(_, kind)| kind.to_ascii_uppercase().starts_with("INTEGER PRIMARY KEY"))
            .and_then(|(name, _)| order.iter().position(|c| c == name));
        let shadow = shadow_of(&o.name);
        let wanted = match o.name.as_str() {
            _ if shadow.is_some() => 0,
            "metadata" | "gpkg_contents" => 200,
            _ => SAMPLE,
        };
        let mut rows: Vec<Vec<String>> = Vec::new();
        let walked = db.walk(o.root, &mut |rowid, values| {
            if rows.len() < wanted {
                // A row older than a column (`ALTER TABLE … ADD COLUMN`)
                // holds nothing for it: its value is the column's default.
                let later = order.iter().skip(values.len()).map(|c| {
                    let kind = columns.iter().find(|(name, _)| name == c).map_or("", |(_, kind)| kind);
                    default(kind).unwrap_or_else(|| "NULL".into())
                });
                rows.push(
                    values
                        .iter()
                        .enumerate()
                        .map(|(i, v)| match (v, rowid) {
                            (Value::Null, Some(id)) if Some(i) == alias => id.to_string(),
                            _ => v.shown(),
                        })
                        .chain(later)
                        .collect(),
                );
            }
            rows.len() < wanted
        });
        partial |= !walked.whole;
        let count = if walked.whole {
            util::counted(walked.rows, "row", "rows")
        } else {
            format!("more than {} rows", walked.rows)
        };
        let cell = |row: &[String], name: &str| {
            order.iter().position(|c| c.eq_ignore_ascii_case(name)).and_then(|i| row.get(i)).cloned()
        };
        match o.name.as_str() {
            "metadata" => about.extend(rows.iter().filter_map(|r| Some((cell(r, "name")?, cell(r, "value")?)))),
            "gpkg_contents" => about.extend(rows.iter().filter_map(|r| {
                Some(("layer".to_string(), format!("{} ({})", cell(r, "table_name")?, cell(r, "data_type")?)))
            })),
            _ => {}
        }
        let what = match (shadow, without_rowid) {
            (Some(of), _) => format!("shadow table of {of} · {count}"),
            (None, true) => format!("{count} · {} · without rowid", util::counted(columns.len(), "column", "columns")),
            (None, false) => format!("{count} · {}", util::counted(columns.len(), "column", "columns")),
        };
        nodes.push(Node::new(0, format!("table {}", o.name), what));
        if shadow.is_some() {
            continue;
        }
        nodes.extend(columns.iter().map(|(name, kind)| Node::new(1, name.clone(), kind.clone())));
        nodes.extend(rows.into_iter().take(SAMPLE).enumerate().map(|(i, row)| {
            let line: Vec<String> = row
                .iter()
                .enumerate()
                .map(|(i, v)| match order.get(i) {
                    Some(name) => format!("{name}: {v}"),
                    None => v.clone(),
                })
                .collect();
            Node::new(1, format!("row {}", i + 1), line.join(" · "))
        }));
    }
    nodes.truncate(NODE_CAP);
    let count = |kind: &str| objects.iter().filter(|o| o.kind == kind).count();
    let mut parts = vec![util::counted(count("table"), "table", "tables")];
    for (kind, one, many) in
        [("view", "view", "views"), ("index", "index", "indexes"), ("trigger", "trigger", "triggers")]
    {
        doc = doc.meta(many, count(kind).to_string());
        if count(kind) > 0 {
            parts.push(util::counted(count(kind), one, many));
        }
    }
    doc = doc.meta("tables", count("table").to_string());
    // A map says what it is in its own tables.
    let said = |k: &str| about.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    let layers: Vec<&str> = about.iter().filter(|(k, _)| k == "layer").map(|(_, v)| v.as_str()).collect();
    if !layers.is_empty() {
        doc = doc.meta("layers", layers.join(", "));
        parts.push(util::counted(layers.len(), "layer", "layers"));
    } else if let Some(format) =
        said("format").filter(|_| count("table") > 0 && objects.iter().any(|o| o.name == "tiles"))
    {
        for k in ["name", "format", "bounds", "minzoom", "maxzoom", "type", "attribution", "description"] {
            if let Some(v) = said(k) {
                doc = doc.meta(format!("map {k}"), v);
            }
        }
        let zoom = match (said("minzoom"), said("maxzoom")) {
            (Some(a), Some(b)) => format!(" · zoom {a}–{b}"),
            _ => String::new(),
        };
        parts.push(format!("{} tiles{zoom}", said("name").map(|n| format!("{n}: {format}")).unwrap_or(format)));
    }
    if partial {
        doc = doc.note(format!("a large database: rows are counted over its first {PAGE_BUDGET} pages only"));
    }
    if objects.is_empty() {
        doc = doc.note("its schema is empty, or could not be read");
    }
    Ok(doc.summary(format!("{} · {}", fmt.label(), parts.join(" · "))).body(Body::Tree { nodes }))
}

/// The tables a virtual table's module keeps beside it, by suffix
/// (`<name>_data`): FTS3/4/5 and R*Tree.
const SHADOWS: &[&str] =
    &["data", "idx", "content", "docsize", "config", "segments", "segdir", "stat", "node", "rowid", "parent"];

/// The application a header's id names (the ids SQLite's own registry
/// lists), else the id as written.
fn application(id: u32, user_version: u32) -> String {
    let name = match id {
        0x4750_4b47 => {
            // GeoPackage 1.2 on keeps its version in the user version.
            let v = user_version;
            return format!("GeoPackage {}.{}.{} (GPKG)", v / 10000, v / 100 % 100, v % 100);
        }
        0x4750_3130 => "GeoPackage 1.0 (GP10)",
        0x4750_3131 => "GeoPackage 1.1 (GP11)",
        0x4d50_4258 => "MBTiles tileset (MPBX)",
        0x0f05_5111 => "Fossil repository",
        0x0f05_5112 => "Fossil checkout",
        0x0f05_5113 => "Fossil global configuration",
        0x4573_7269 => "Esri spatially-enabled database (Esri)",
        0x4265_4462 => "Bentley BeSQLite database (BeDb)",
        0x4265_4c6e => "Bentley localization database (BeLn)",
        0x5f4d_544e => "Monotone repository (_MTN)",
        0x5445_4953 => "TeXnicard card database (TEIS)",
        _ => {
            let ascii = id.to_be_bytes();
            return if ascii.iter().all(|b| b.is_ascii_graphic()) {
                format!("0x{id:08x} ({})", String::from_utf8_lossy(&ascii))
            } else {
                format!("0x{id:08x}")
            };
        }
    };
    name.to_string()
}

/// The module of a `CREATE VIRTUAL TABLE … USING module(…)`.
fn module(sql: &str) -> Option<String> {
    let upper = sql.to_ascii_uppercase();
    if !upper.trim_start().starts_with("CREATE VIRTUAL TABLE") {
        return None;
    }
    let rest = sql.get(upper.find(" USING ")? + 7..)?.trim_start();
    Some(rest[..rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len())].to_string())
}

/// Whether a column's definition makes it computed on read (a generated
/// column not `STORED`): a record holds no value for it.
fn is_virtual(kind: &str) -> bool {
    let k = kind.to_ascii_uppercase();
    (k.contains("GENERATED ALWAYS") || k.contains(" AS (") || k.starts_with("AS (")) && !k.contains("STORED")
}

/// One row of the schema.
struct Object {
    kind: String,
    name: String,
    root: usize,
    sql: String,
}

/// One value of a record.
enum Value {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    /// Its size, and its first bytes.
    Blob(usize, Vec<u8>),
}

impl Value {
    /// The value as one cell of a shown row.
    fn shown(&self) -> String {
        match self {
            Value::Null => "NULL".into(),
            Value::Int(n) => n.to_string(),
            Value::Real(x) => x.to_string(),
            Value::Text(s) => one_line(s, 80),
            Value::Blob(n, head) => blob(*n, head),
        }
    }
}

/// `s` on one line, at most `max` chars.
fn one_line(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > max { format!("{}…", flat.chars().take(max).collect::<String>()) } else { flat }
}

/// What one walk of a table found.
struct Walked {
    rows: usize,
    /// Whether every leaf was counted (the page budget did not run out).
    whole: bool,
}

/// The open database: its pages, read as they are asked for.
struct Db {
    file: std::fs::File,
    page_size: usize,
    usable: usize,
    pages: usize,
    /// Page reads left for this file's walks.
    budget: usize,
    /// The header's text encoding: 2 and 3 are UTF-16.
    utf16: u32,
}

impl Db {
    /// `len` bytes of page `n` (1-based), from its start.
    fn page(&mut self, n: usize, len: usize) -> Option<Vec<u8>> {
        if n == 0 || n > self.pages || self.budget == 0 {
            return None;
        }
        self.budget -= 1;
        self.file.seek(SeekFrom::Start((n as u64 - 1) * self.page_size as u64)).ok()?;
        let mut buf = vec![0u8; len.min(self.page_size)];
        let got = read_full(&mut self.file, &mut buf);
        buf.truncate(got);
        Some(buf)
    }

    /// Walk the table rooted at `root` in key order: every leaf's rows
    /// are counted; `row` is handed each row's id and values while it
    /// answers `true`, and after that the leaves are counted by their
    /// headers alone. A page seen twice (a damaged file's loop) is walked
    /// once. A table without row ids is an index b-tree: its entries are
    /// counted and shown the same way.
    fn walk(&mut self, root: usize, row: &mut dyn FnMut(Option<i64>, Vec<Value>) -> bool) -> Walked {
        let mut found = Walked { rows: 0, whole: true };
        let mut wanted = true;
        let mut todo = vec![root];
        let mut seen = std::collections::HashSet::new();
        while let Some(n) = todo.pop() {
            if !seen.insert(n) {
                continue;
            }
            // Page 1 starts with the file's header; its b-tree after it.
            let at = if n == 1 { 100 } else { 0 };
            // Counting alone needs a leaf's header, not its rows.
            let Some(page) = self.page(n, if wanted { self.page_size } else { at + 12 }) else {
                found.whole = false;
                continue;
            };
            let Some(head) = page.get(at..at + 8) else { continue };
            let cells = u16::from_be_bytes([head[3], head[4]]) as usize;
            let (leaf, index) = match head[0] {
                0x0d => (true, false),
                0x0a => (true, true),
                0x05 => (false, false),
                0x02 => (false, true),
                _ => continue,
            };
            // An index b-tree keeps an entry in each interior cell too.
            found.rows += if leaf || index { cells } else { 0 };
            if !leaf || wanted {
                // A leaf read whole, or an interior page: its cells are needed.
                let page = if page.len() < self.page_size && !leaf {
                    self.page(n, self.page_size).unwrap_or(page)
                } else {
                    page
                };
                let pointers = at + if leaf { 8 } else { 12 };
                let mut kids = Vec::new();
                for i in 0..cells.min(self.page_size / 2) {
                    let Some(p) = page.get(pointers + i * 2..pointers + i * 2 + 2) else { break };
                    let mut cell = u16::from_be_bytes([p[0], p[1]]) as usize;
                    if !leaf {
                        let Some(kid) = page.get(cell..cell + 4) else { break };
                        kids.push(u32::from_be_bytes([kid[0], kid[1], kid[2], kid[3]]) as usize);
                        cell += 4;
                    }
                    if wanted && (leaf || index) {
                        wanted = match self.record(&page, cell, index) {
                            Some((rowid, values)) => row(rowid, values),
                            None => wanted,
                        };
                    }
                }
                if !leaf {
                    if let Some(right) = page.get(at + 8..at + 12) {
                        kids.push(u32::from_be_bytes([right[0], right[1], right[2], right[3]]) as usize);
                    }
                    // The first child is walked first: rows come in order.
                    todo.extend(kids.into_iter().rev());
                }
            }
        }
        found
    }

    /// The record of the cell at `at`: its row id (a table's) and its
    /// values. A payload too long for its page goes on in overflow
    /// pages, followed as far as [`VALUE_CAP`].
    fn record(&mut self, page: &[u8], at: usize, index: bool) -> Option<(Option<i64>, Vec<Value>)> {
        let (len, used) = varint(page, at)?;
        let (rowid, used) = if index {
            (None, used)
        } else {
            let (id, n) = varint(page, at + used)?;
            (Some(id as i64), used + n)
        };
        let len = len as usize;
        // How much of a payload stays on its page: all of it when it fits,
        // else the format's own split (the constants are the file format's).
        let u = self.usable;
        let fits = if index { (u - 12) * 64 / 255 - 23 } else { u - 35 };
        let local = if len <= fits {
            len
        } else {
            let min = (u - 12) * 32 / 255 - 23;
            let k = min + (len - min) % (u - 4);
            if k <= fits { k } else { min }
        };
        let start = at + used;
        let mut payload = page.get(start..start + local)?.to_vec();
        if local < len {
            let next = page.get(start + local..start + local + 4)?;
            let mut next = u32::from_be_bytes([next[0], next[1], next[2], next[3]]) as usize;
            while next != 0 && payload.len() < len.min(VALUE_CAP) {
                let Some(more) = self.page(next, self.page_size) else { break };
                let Some(link) = more.get(..4) else { break };
                next = u32::from_be_bytes([link[0], link[1], link[2], link[3]]) as usize;
                let take = (len - payload.len()).min(u - 4);
                payload.extend_from_slice(more.get(4..4 + take).unwrap_or_default());
            }
        }
        Some((rowid, self.values(&payload)))
    }

    /// A record's values: a header of serial types, then the values in
    /// that order. A value past the bytes in hand (a long one, cut at the
    /// cap) is shown as far as it goes.
    fn values(&self, rec: &[u8]) -> Vec<Value> {
        let Some((header, mut p)) = varint(rec, 0) else { return Vec::new() };
        let header = (header as usize).min(rec.len());
        let mut out = Vec::new();
        let mut at = header;
        while p < header && out.len() < 2000 {
            let Some((kind, n)) = varint(rec, p) else { break };
            p += n;
            let len = match kind {
                0 | 8 | 9 => 0,
                1..=4 => kind as usize,
                5 => 6,
                6 | 7 => 8,
                10 | 11 => break,
                n => ((n - 12) / 2) as usize,
            };
            let raw = rec.get(at..(at + len).min(rec.len())).unwrap_or_default();
            at += len;
            out.push(match kind {
                0 => Value::Null,
                8 => Value::Int(0),
                9 => Value::Int(1),
                1..=6 if raw.len() == len => {
                    // Big-endian, signed: the first byte carries the sign.
                    Value::Int(
                        raw.iter().fold(if raw[0] & 0x80 != 0 { -1i64 } else { 0 }, |a, b| a << 8 | i64::from(*b)),
                    )
                }
                7 if raw.len() == 8 => Value::Real(f64::from_be_bytes(raw.try_into().unwrap_or_default())),
                n if n >= 12 && n % 2 == 0 => Value::Blob(len, raw[..raw.len().min(16)].to_vec()),
                n if n >= 13 => Value::Text(match self.utf16 {
                    2 => String::from_utf16_lossy(
                        &raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>(),
                    ),
                    3 => String::from_utf16_lossy(
                        &raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect::<Vec<_>>(),
                    ),
                    _ => String::from_utf8_lossy(raw).into_owned(),
                }),
                _ => Value::Null,
            });
        }
        out
    }
}

/// A blob as a person reads it: its size, what its first bytes say it
/// is, and those bytes.
fn blob(len: usize, head: &[u8]) -> String {
    let kind = match head {
        [0x89, b'P', b'N', b'G', ..] => "PNG image · ",
        [0xff, 0xd8, 0xff, ..] => "JPEG image · ",
        [b'G', b'I', b'F', b'8', ..] => "GIF image · ",
        [b'R', b'I', b'F', b'F', ..] => "RIFF (WebP, WAV) · ",
        [0x1f, 0x8b, ..] => "gzip · ",
        [b'%', b'P', b'D', b'F', ..] => "PDF · ",
        [b'P', b'K', 3, 4, ..] => "ZIP · ",
        [b'G', b'P', _, _, ..] => "GeoPackage geometry · ",
        [b'b', b'p', b'l', b'i', b's', b't', ..] => "binary property list · ",
        [0x1a, ..] => "protobuf (a vector tile?) · ",
        [b'{' | b'[', ..] if head.is_ascii() => "JSON text · ",
        _ => "",
    };
    let hex: Vec<String> = head.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("blob {} · {kind}{}{}", util::size(len as u64), hex.join(" "), if len > 8 { " …" } else { "" })
}

/// The parts between the outer parentheses of a `CREATE TABLE`, split
/// on its commas outside quotes and inner parentheses.
fn parts(sql: &str) -> Vec<&str> {
    let Some(open) = sql.find('(') else { return Vec::new() };
    let mut parts = Vec::new();
    let (mut depth, mut quote, mut start) = (0usize, None::<char>, open + 1);
    for (i, c) in sql.char_indices().skip_while(|(i, _)| *i < open) {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '[') => quote = Some(']'),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    parts.push(&sql[start..i]);
                    break;
                }
            }
            (None, ',') if depth == 1 => {
                parts.push(&sql[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts
}

/// A definition's leading name and what follows it: a quoted name may
/// hold spaces; a bare one ends at the first.
fn named(part: &str) -> Option<(&str, &str)> {
    let part = part.trim();
    Some(match part.chars().next()? {
        q @ ('"' | '`' | '\'') => part[1..].split_once(q)?,
        '[' => part[1..].split_once(']')?,
        _ => part.split_once(|c: char| c.is_whitespace() || c == '(').unwrap_or((part, "")),
    })
}

/// The constant a column's definition gives as its default.
fn default(kind: &str) -> Option<String> {
    let at = kind.to_ascii_uppercase().find("DEFAULT ")?;
    let value = kind[at + "DEFAULT ".len()..].trim_start();
    Some(match value.strip_prefix('\'') {
        // A quote inside is doubled.
        Some(text) => text.replace("''", "\0").split('\'').next()?.replace('\0', "'"),
        None => value.split_whitespace().next()?.to_string(),
    })
}

const CONSTRAINTS: [&str; 5] = ["PRIMARY", "UNIQUE", "CHECK", "FOREIGN", "CONSTRAINT"];

/// A table's columns from its `CREATE TABLE`: each one's name and what
/// follows it (its type, its constraints). Table constraints are no
/// columns and are left out.
fn columns(sql: &str) -> Vec<(String, String)> {
    parts(sql)
        .into_iter()
        .filter_map(|part| {
            let (name, _) = named(part)?;
            // What follows the name as written: `named` may have cut a `(`.
            let rest =
                part.trim().get(part.trim().find(name)? + name.len()..)?.trim_start_matches(['"', '`', '\'', ']']);
            (!CONSTRAINTS.contains(&name.to_ascii_uppercase().as_str()))
                .then(|| (name.to_string(), one_line(rest, 120)))
        })
        .collect()
}

/// The columns of a table's primary key, in the key's order: its table
/// constraint's, else the column that declares itself the key.
fn primary_key(sql: &str, columns: &[(String, String)]) -> Vec<String> {
    for part in parts(sql) {
        let upper = part.to_ascii_uppercase();
        let is_constraint = named(part).is_some_and(|(n, _)| CONSTRAINTS.contains(&n.to_ascii_uppercase().as_str()));
        if let Some(at) = upper.find("PRIMARY KEY").filter(|_| is_constraint)
            && let Some(open) = part[at..].find('(')
        {
            let inner = &part[at + open + 1..];
            let inner = &inner[..inner.rfind(')').unwrap_or(inner.len())];
            return inner.split(',').filter_map(|c| named(c).map(|(n, _)| n.to_string())).collect();
        }
    }
    columns
        .iter()
        .filter(|(_, kind)| kind.to_ascii_uppercase().contains("PRIMARY KEY"))
        .map(|(n, _)| n.clone())
        .collect()
}

/// A SQLite varint at `at`: its value and how many bytes it took (up to
/// nine: seven bits each, the ninth whole).
fn varint(b: &[u8], at: usize) -> Option<(u64, usize)> {
    let mut v = 0u64;
    for i in 0..9 {
        let byte = *b.get(at + i)?;
        if i == 8 {
            return Some((v << 8 | u64::from(byte), 9));
        }
        v = v << 7 | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

/// Fill `buf` from `r` as far as the file goes; how many bytes came.
fn read_full(r: &mut impl Read, buf: &mut [u8]) -> usize {
    let mut got = 0;
    while got < buf.len() {
        match r.read(&mut buf[got..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    got
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_cut_before_its_fields_is_named_not_indexed_past() {
        let p = crate::scratch::file("cut.sqlite", b"SQLite format 3\x00");
        let e = read(&p, Some("sqlite")).unwrap_err();
        assert!(e.contains("header is cut"), "{e}");
    }

    #[test]
    fn a_header_with_no_page_size_is_refused() {
        let mut b = b"SQLite format 3\x00".to_vec();
        b.resize(100, 0);
        let p = crate::scratch::file("zero.sqlite", &b);
        let e = read(&p, Some("sqlite")).unwrap_err();
        assert!(e.contains("page size"), "{e}");
    }

    /// A record: a header of serial types (each a varint), then the values.
    fn record(values: &[(u64, &[u8])]) -> Vec<u8> {
        let kinds: Vec<u8> =
            values
                .iter()
                .flat_map(|(kind, _)| {
                    if *kind < 128 { vec![*kind as u8] } else { vec![0x80 | (kind >> 7) as u8, (kind & 0x7f) as u8] }
                })
                .collect();
        let mut out = vec![kinds.len() as u8 + 1];
        out.extend(kinds);
        out.extend(values.iter().flat_map(|(_, raw)| raw.iter().copied()));
        out
    }

    fn text(s: &str) -> (u64, &[u8]) {
        (13 + 2 * s.len() as u64, s.as_bytes())
    }

    /// A table leaf page of 512 bytes holding `rows` (their ids 1, 2, …),
    /// its b-tree header at `at` (100 on page 1).
    fn leaf(at: usize, rows: &[Vec<u8>]) -> Vec<u8> {
        let mut page = vec![0u8; 512];
        page[at] = 0x0d;
        page[at + 3..at + 5].copy_from_slice(&(rows.len() as u16).to_be_bytes());
        let mut end = 512;
        for (i, rec) in rows.iter().enumerate() {
            let cell = [&[rec.len() as u8, i as u8 + 1][..], rec].concat();
            end -= cell.len();
            page[end..end + cell.len()].copy_from_slice(&cell);
            page[at + 8 + i * 2..at + 10 + i * 2].copy_from_slice(&(end as u16).to_be_bytes());
        }
        page
    }

    /// A two-page database made by hand: the schema on page 1, a table
    /// `people(id INTEGER PRIMARY KEY, name TEXT, age INT)` on page 2.
    fn database() -> Vec<u8> {
        let sql = "CREATE TABLE people(id INTEGER PRIMARY KEY, name TEXT, age INT)";
        let mut one = leaf(100, &[record(&[text("table"), text("people"), text("people"), (1, &[2]), text(sql)])]);
        one[..16].copy_from_slice(b"SQLite format 3\x00");
        one[16..18].copy_from_slice(&512u16.to_be_bytes());
        one[18..20].copy_from_slice(&[1, 1]);
        one[56..60].copy_from_slice(&1u32.to_be_bytes());
        let two = leaf(
            0,
            &[record(&[(0, &[]), text("Ada"), (1, &[36])]), record(&[(0, &[]), text("Bob"), (2, &[0xff, 0xfe])])],
        );
        [one, two].concat()
    }

    #[test]
    fn a_table_shows_its_columns_its_count_and_its_first_rows() {
        let p = crate::scratch::file("a.sqlite", database());
        let doc = read(&p, Some("sqlite")).unwrap();
        assert_eq!(doc.summary, "SQLite database · 1 table");
        let Body::Tree { nodes } = &doc.body else { panic!("not a tree") };
        let flat: Vec<(usize, &str, &str)> =
            nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect();
        assert_eq!(
            flat,
            [
                (0, "table people", "2 rows · 3 columns"),
                (1, "id", "INTEGER PRIMARY KEY"),
                (1, "name", "TEXT"),
                (1, "age", "INT"),
                // The id lives in the row's key, and is shown in its column.
                (1, "row 1", "id: 1 · name: Ada · age: 36"),
                (1, "row 2", "id: 2 · name: Bob · age: -2"),
            ]
        );
    }

    /// A column added later: the rows before it hold its default.
    #[test]
    fn a_column_added_later_shows_its_default_in_older_rows() {
        let mut db = database();
        let sql = "CREATE TABLE people(id INTEGER PRIMARY KEY, name TEXT, age INT, city TEXT DEFAULT 'Ústí', x INT)";
        let one = leaf(100, &[record(&[text("table"), text("people"), text("people"), (1, &[2]), text(sql)])]);
        db[100..512].copy_from_slice(&one[100..512]);
        let doc = read(&crate::scratch::file("a.sqlite", db), Some("sqlite")).unwrap();
        let Body::Tree { nodes } = &doc.body else { panic!("not a tree") };
        let row = nodes.iter().find(|n| n.label == "row 1").unwrap();
        assert_eq!(row.value, "id: 1 · name: Ada · age: 36 · city: Ústí · x: NULL");
        assert_eq!(default("INT DEFAULT -7 NOT NULL").as_deref(), Some("-7"));
        assert_eq!(default("TEXT default 'it''s'").as_deref(), Some("it's"));
        assert_eq!(default("TEXT"), None);
    }

    /// A root that points past the file, at itself, or at a page that is
    /// no b-tree: nothing is read out of bounds, and the walk ends.
    #[test]
    fn a_lying_root_is_walked_nowhere() {
        let mut b = database();
        // The schema row's root page: 2 → 99 (past the file).
        let at = b[..512].windows(6).position(|w| w == b"people").unwrap() + 12;
        assert_eq!(b[at], 2);
        b[at] = 99;
        let p = crate::scratch::file("lost.sqlite", &b);
        let doc = read(&p, Some("sqlite")).unwrap();
        let Body::Tree { nodes } = &doc.body else { panic!("not a tree") };
        assert!(nodes[0].value.starts_with("more than 0 rows"), "{:?}", nodes[0]);
        // Every cut of the file reads without a panic.
        let whole = database();
        for end in (100..whole.len()).step_by(7) {
            let p = crate::scratch::file("cut.sqlite", &whole[..end]);
            let _ = read(&p, Some("sqlite"));
        }
    }

    #[test]
    fn columns_are_read_from_the_create_statement() {
        let sql = "CREATE TABLE \"my t\" (\n  id INTEGER PRIMARY KEY,\n  [full name] TEXT NOT NULL DEFAULT 'a, b',\n  price NUMERIC(10, 2),\n  `x` ,\n  PRIMARY KEY (id), FOREIGN KEY (x) REFERENCES o(id)\n) WITHOUT ROWID";
        assert_eq!(
            columns(sql),
            [
                ("id".to_string(), "INTEGER PRIMARY KEY".to_string()),
                ("full name".to_string(), "TEXT NOT NULL DEFAULT 'a, b'".to_string()),
                ("price".to_string(), "NUMERIC(10, 2)".to_string()),
                ("x".to_string(), String::new()),
            ]
        );
        assert!(columns("CREATE VIRTUAL TABLE t USING fts5").is_empty());
        assert!(columns("CREATE TABLE t (a, b").len() <= 2);
    }
}
