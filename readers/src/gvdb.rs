//! GVDB databases — what GLib compiles for fast lookup: a GResource
//! bundle (an application's icons, style sheets and interface files, by
//! path), the compiled settings schemas (`gschemas.compiled`) and a
//! dconf database. The hash table is walked from the root; a bundle
//! lists its files, any other database its keys with their value types.

use crate::binkit::{LIST, Out, Src, group, le};
use crate::schema::{Body, Entry, MEMBER_CAP, Node};
use crate::sig::Hit;
use crate::util;

/// The most of a database read into memory.
const READ: usize = 64 << 20;

/// The most items one table is walked for.
const ITEMS: usize = 1 << 16;

/// One hash item: its whole key, its kind and where its value lies.
struct Item {
    key: String,
    kind: u8,
    start: usize,
    end: usize,
}

/// The items of the hash table at `start..end`, keys joined to their
/// parents'.
fn table(b: &[u8], start: usize, end: usize) -> Option<Vec<Item>> {
    let t = b.get(start..end)?;
    let (bloom, buckets) = ((le(t, 0, 4)? & ((1 << 27) - 1)) as usize, le(t, 4, 4)? as usize);
    let at = 8usize.checked_add(bloom.checked_mul(4)?)?.checked_add(buckets.checked_mul(4)?)?;
    let raw = t.get(at..)?;
    let count = (raw.len() / 24).min(ITEMS);
    let field = |i: usize, off: usize, len: usize| le(raw, i * 24 + off, len).map(|v| v as usize);
    let part = |i: usize| -> Option<&[u8]> { b.get(field(i, 8, 4)?..field(i, 8, 4)?.checked_add(field(i, 12, 2)?)?) };
    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        // A key is its parents' parts, then its own: at most a few deep.
        let (mut parts, mut up, mut steps) = (vec![part(i)?], field(i, 4, 4)?, 0);
        while up != 0xffff_ffff && up < count && steps < 64 {
            parts.push(part(up)?);
            up = field(up, 4, 4)?;
            steps += 1;
        }
        let key: Vec<u8> = parts.iter().rev().flat_map(|p| p.iter().copied()).collect();
        items.push(Item {
            key: String::from_utf8_lossy(&key).into_owned(),
            kind: raw[i * 24 + 14],
            start: field(i, 16, 4)?,
            end: field(i, 20, 4)?,
        });
    }
    Some(items)
}

/// The header's root table, when the file is a GVDB of this byte order.
fn root(b: &[u8]) -> Option<Vec<Item>> {
    (b.get(..8)? == b"GVariant" && le(b, 8, 4)? == 0).then_some(())?;
    table(b, le(b, 16, 4)? as usize, le(b, 20, 4)? as usize)
}

/// A serialized variant's type string: what follows its last zero byte.
fn kind_of(value: &[u8]) -> Option<&str> {
    let at = value.iter().rposition(|c| *c == 0)?;
    let kind = std::str::from_utf8(&value[at + 1..]).ok()?;
    (!kind.is_empty() && kind.len() <= 64 && kind.bytes().all(|c| c.is_ascii_graphic())).then_some(kind)
}

/// A GResource bundle keeps `(uuay)` values: size, flags, bytes.
fn is_bundle(b: &[u8], items: &[Item]) -> bool {
    let mut values = items.iter().filter(|i| i.kind == b'v').peekable();
    values.peek().is_some() && values.all(|i| b.get(i.start..i.end).and_then(kind_of) == Some("(uuay)"))
}

/// By signature: `GVariant`, then what the root table holds.
pub fn magic(head: &[u8]) -> Option<Hit> {
    head.starts_with(b"GVariant").then_some(())?;
    Some(match root(head) {
        Some(items) if is_bundle(head, &items) => ("gresource", "a GVDB whose values are files"),
        _ => ("gvdb", "GVDB signature"),
    })
}

/// A value type in words, for the common ones.
fn type_words(kind: &str) -> String {
    let said = match kind {
        "b" => "boolean",
        "s" => "text",
        "i" | "u" | "x" | "t" | "n" | "q" | "y" => "number",
        "d" => "decimal number",
        "as" => "list of texts",
        "ai" | "au" => "list of numbers",
        "ay" => "bytes",
        _ => return kind.to_string(),
    };
    format!("{said} ({kind})")
}

/// The view of a database of format `id`.
pub fn read(id: &str, src: &Src) -> Option<Out> {
    if !matches!(id, "gresource" | "gvdb") {
        return None;
    }
    let b = src.upto(0, READ);
    if b.starts_with(b"GVariant") && le(&b, 8, 4) != Some(0) {
        let mut o = Out::default();
        o.note("a GVDB written on a big-endian machine: its tables are not read here");
        o.kv("byte order", "big-endian");
        return Some(o);
    }
    let items = root(&b)?;
    let mut o = Out::default();
    if (b.len() as u64) < src.size() {
        o.note(format!("the first {} are read", util::size(b.len() as u64)));
    }
    if is_bundle(&b, &items) {
        // Files: the size and flags, then the bytes (zlib when flagged).
        let mut files: Vec<Entry> = items
            .iter()
            .filter(|i| i.kind == b'v')
            .filter_map(|i| {
                let v = b.get(i.start..i.end)?;
                let (size, flags) = (le(v, 0, 4)?, le(v, 4, 4)?);
                // The stored bytes: all but the header, the closing zero and the type.
                let stored = (v.len() as u64).saturating_sub(8 + 1 + 6 + u64::from(flags & 1 == 0));
                let packed = flags & 1 != 0;
                Some(Entry {
                    name: i.key.clone(),
                    size,
                    packed: if packed { stored } else { size },
                    method: if packed { "zlib".into() } else { "stored".into() },
                    note: String::new(),
                })
            })
            .collect();
        files.sort_by(|a, b| a.name.cmp(&b.name));
        let total: u64 = files.iter().map(|f| f.size).sum();
        o.lead(format!("{}, {}", util::counted(files.len(), "file", "files"), util::size(total)));
        o.kv("files", files.len().to_string());
        o.kv("unpacked size", util::size(total));
        let packed = files.iter().filter(|f| f.method == "zlib").count();
        o.kv("compressed", format!("{packed} of {}", files.len()));
        // The prefix every path shares: the application's own.
        if let Some(first) = files.first() {
            let shared = files.iter().fold(first.name.len(), |n, f| {
                first.name.bytes().zip(f.name.bytes()).take(n).take_while(|(a, b)| a == b).count()
            });
            if let Some(cut) = first.name[..shared].rfind('/').filter(|c| *c > 0) {
                o.kv("prefix", &first.name[..=cut]);
            }
        }
        if files.len() > MEMBER_CAP {
            o.note(format!("the first {MEMBER_CAP} of {} files are listed", files.len()));
            files.truncate(MEMBER_CAP);
        }
        o.body = Some(Body::Archive { entries: files, peek: None });
        return Some(o);
    }
    // Tables of tables (settings schemas), or plain keys.
    let mut nodes: Vec<Node> = Vec::new();
    let (mut tables, mut keys) = (0usize, 0usize);
    let mut sorted: Vec<&Item> = items.iter().collect();
    sorted.sort_by(|a, b| a.key.cmp(&b.key));
    let value = |i: &Item| b.get(i.start..i.end).and_then(kind_of).map(type_words).unwrap_or_default();
    let mut plain: Vec<(String, String)> = Vec::new();
    for item in sorted {
        match item.kind {
            b'H' => {
                tables += 1;
                let mut inner = table(&b, item.start, item.end).unwrap_or_default();
                inner.sort_by(|a, b| a.key.cmp(&b.key));
                // A schema's own records (its path, its translation domain) start with a dot.
                let rows: Vec<(String, String)> = inner
                    .iter()
                    .filter(|i| i.kind == b'v' && !i.key.starts_with('.'))
                    .map(|i| (i.key.clone(), value(i)))
                    .collect();
                keys += rows.len();
                if nodes.len() < 20_000 {
                    group(&mut nodes, &item.key, rows.len(), rows.into_iter().take(LIST));
                }
            }
            b'v' => plain.push((item.key.clone(), value(item))),
            _ => {}
        }
    }
    keys += plain.len();
    if tables > 0 {
        o.both("tables", util::counted(tables, "schema", "schemas"));
    }
    o.both("keys", util::counted(keys, "key", "keys"));
    if !plain.is_empty() {
        let total = plain.len();
        group(&mut nodes, "keys", total, plain);
    }
    o.tree(nodes);
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A database of one table: `(key, parent, kind, value)` items.
    fn db(items: &[(&str, u32, u8, Vec<u8>)]) -> Vec<u8> {
        let mut b = b"GVariant".to_vec();
        b.extend([0u8; 16]);
        let table_at = 24usize;
        let items_at = table_at + 8 + 4;
        let mut data = Vec::new();
        let data_at = items_at + items.len() * 24;
        let mut records = Vec::new();
        for (key, parent, kind, value) in items {
            let key_at = data_at + data.len();
            data.extend(key.bytes());
            data.resize(data.len().next_multiple_of(8), 0);
            let value_at = data_at + data.len();
            data.extend(value);
            data.resize(data.len().next_multiple_of(8), 0);
            records.extend(0u32.to_le_bytes());
            records.extend(parent.to_le_bytes());
            records.extend((key_at as u32).to_le_bytes());
            records.extend((key.len() as u16).to_le_bytes());
            records.extend([*kind, 0]);
            records.extend((value_at as u32).to_le_bytes());
            records.extend(((value_at + value.len()) as u32).to_le_bytes());
        }
        b[16..20].copy_from_slice(&(table_at as u32).to_le_bytes());
        b[20..24].copy_from_slice(&(data_at as u32).to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend(records);
        b.extend(data);
        b
    }

    fn file(bytes: &[u8], flags: u32) -> Vec<u8> {
        [&(bytes.len() as u32).to_le_bytes()[..], &flags.to_le_bytes(), bytes, &[0], b"\0(uuay)"].concat()
    }

    #[test]
    fn a_resource_bundle_lists_its_files_by_path() {
        let none = 0xffff_ffff;
        let b = db(&[
            ("/org/", none, b'L', Vec::new()),
            ("app/", 0, b'L', Vec::new()),
            ("style.css", 1, b'v', file(b"a{}", 0)),
            ("icon.svg", 1, b'v', file(b"<svg/>", 0)),
        ]);
        assert_eq!(crate::detect::detect_name(&b, "app.gresource").format.id, "gresource");
        let o = read("gresource", &Src::mem(&b)).unwrap();
        assert_eq!(o.lead, ["2 files, 9 B"]);
        assert_eq!(o.get("prefix"), Some("/org/app/"));
        let Some(Body::Archive { entries, .. }) = &o.body else { panic!("no listing") };
        assert_eq!(
            entries.iter().map(|e| (e.name.as_str(), e.size)).collect::<Vec<_>>(),
            [("/org/app/icon.svg", 6), ("/org/app/style.css", 3)]
        );
        for cut in 0..b.len() {
            read("gresource", &Src::mem(&b[..cut]));
        }
        for at in 0..b.len() {
            let mut bad = b.clone();
            bad[at] ^= 0xff;
            read("gresource", &Src::mem(&bad));
        }
    }

    #[test]
    fn a_settings_database_lists_its_keys_and_their_types() {
        let b =
            db(&[("dark", 0xffff_ffff, b'v', b"\x01\0b".to_vec()), ("name", 0xffff_ffff, b'v', b"abc\0\0s".to_vec())]);
        assert_eq!(crate::detect::detect_name(&b, "gschemas.compiled").format.id, "gvdb");
        let o = read("gvdb", &Src::mem(&b)).unwrap();
        assert_eq!(o.lead, ["2 keys"]);
        let Some(Body::Tree { nodes }) = &o.body else { panic!("no tree") };
        assert_eq!(
            nodes.iter().map(|n| format!("{}={}", n.label, n.value)).collect::<Vec<_>>(),
            ["keys=2", "dark=boolean (b)", "name=text (s)"]
        );
    }
}
