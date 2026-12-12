//! Windows Installer packages (`.msi`, and the `.msp`/`.msm` kin): an
//! OLE2 compound file that is a small database. Its tables are read from
//! their streams — the string pool, the column catalogue, then any
//! table's rows — to say what is installed: the product, its version and
//! codes, the files with their sizes, every table and how many rows it
//! holds. Nothing in it is run.

use crate::binkit::{LIST, Out, READ_CAP, Src, group, le};
use crate::ole::Ole;
use crate::schema::Node;
use crate::util;

/// The most strings of a pool that are indexed.
const STRINGS: usize = 1 << 20;

/// A stream's name as the installer means it: two of its 64 name
/// characters are packed into one code unit, and a table's stream opens
/// with U+4840.
fn name(raw: &str) -> String {
    const SET: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz._";
    let mut out = String::new();
    for c in raw.chars() {
        match c as u32 {
            u @ 0x3800..0x4800 => {
                out.push(char::from(SET[((u - 0x3800) & 63) as usize]));
                out.push(char::from(SET[((u - 0x3800) >> 6) as usize]));
            }
            u @ 0x4800..0x4840 => out.push(char::from(SET[(u - 0x4800) as usize])),
            0x4840 => {}
            _ => out.push(c),
        }
    }
    out
}

/// One column of a table: its name and its type word.
struct Column {
    name: String,
    kind: u64,
}

/// A cell: a string of the pool, or a number (`None`: null).
enum Cell {
    Text(String),
    Number(Option<i64>),
}

impl Cell {
    fn said(&self) -> String {
        match self {
            Cell::Text(s) => s.clone(),
            Cell::Number(n) => n.map(|n| n.to_string()).unwrap_or_default(),
        }
    }
}

/// The database: its streams, its strings and its column catalogue.
struct Db<'a> {
    ole: Ole<'a>,
    /// Each string's place in `data`.
    strings: Vec<(usize, usize)>,
    data: Vec<u8>,
    utf8: bool,
    /// A string reference is three bytes wide, not two.
    wide: bool,
    /// (table, column), in column order.
    columns: Vec<(String, Column)>,
}

impl Db<'_> {
    /// The table `table`'s stream.
    fn stream(&self, table: &str) -> Option<Vec<u8>> {
        let raw = self.ole.streams().iter().find(|s| s.name.starts_with('\u{4840}') && name(&s.name) == table)?;
        self.ole.stream(&raw.name)
    }

    fn string(&self, id: u64) -> String {
        let Some(&(at, len)) = (id as usize).checked_sub(1).and_then(|i| self.strings.get(i)) else {
            return String::new();
        };
        let b = self.data.get(at..at.saturating_add(len)).unwrap_or_default();
        if self.utf8 { String::from_utf8_lossy(b).into_owned() } else { b.iter().map(|c| char::from(*c)).collect() }
    }

    fn refs(&self) -> usize {
        if self.wide { 3 } else { 2 }
    }

    fn width(&self, c: &Column) -> usize {
        match c.kind {
            k if k & 0x800 != 0 => self.refs(),
            k if k & 0xff <= 2 => 2,
            _ => 4,
        }
    }

    fn columns_of<'s>(&'s self, table: &'s str) -> impl Iterator<Item = &'s Column> {
        self.columns.iter().filter(move |(t, _)| t == table).map(|(_, c)| c)
    }

    /// How many rows `table` holds, by its stream's size.
    fn count(&self, table: &str) -> usize {
        let row: usize = self.columns_of(table).map(|c| self.width(c)).sum();
        let size = self.ole.streams().iter().find(|s| s.name.starts_with('\u{4840}') && name(&s.name) == table);
        size.map_or(0, |s| s.size as usize).checked_div(row).unwrap_or(0)
    }

    /// The first `cap` rows of `table`: a table is kept column by column.
    fn rows(&self, table: &str, cap: usize) -> Vec<Vec<Cell>> {
        let cols: Vec<&Column> = self.columns_of(table).collect();
        let (Some(b), total) = (self.stream(table), self.count(table)) else { return Vec::new() };
        let mut rows: Vec<Vec<Cell>> = (0..total.min(cap)).map(|_| Vec::new()).collect();
        let mut at = 0usize;
        for c in cols {
            let w = self.width(c);
            for (i, row) in rows.iter_mut().enumerate() {
                let v = le(&b, at + i * w, w).unwrap_or(0);
                row.push(match (c.kind & 0x800 != 0, w) {
                    (true, _) => Cell::Text(self.string(v)),
                    // Numbers are kept shifted, so that zero is null.
                    (_, 2) => Cell::Number((v != 0).then(|| v as i64 - 0x8000)),
                    _ => Cell::Number((v != 0).then(|| v as i64 - 0x8000_0000)),
                });
            }
            at = at.saturating_add(total.saturating_mul(w));
        }
        rows
    }
}

/// Open the database in `bytes`: nothing when its string pool or its
/// column catalogue is not there.
fn open(bytes: &[u8]) -> Option<Db<'_>> {
    // The sector shifts are checked here: the compound-file reader
    // shifts by them before it looks at them.
    if !(9..=12).contains(&le(bytes, 30, 2)?) || le(bytes, 32, 2)? > 12 {
        return None;
    }
    let ole = Ole::open(bytes)?;
    let mut db = Db { ole, strings: Vec::new(), data: Vec::new(), utf8: false, wide: false, columns: Vec::new() };
    let pool = db.stream("_StringPool")?;
    db.data = db.stream("_StringData")?;
    let header = le(&pool, 0, 4)?;
    (db.utf8, db.wide) = (header & 0xffff == 65001, header & 0x8000_0000 != 0);
    let (mut i, mut at) = (1usize, 0usize);
    while let (Some(len), Some(count)) = (le(&pool, i * 4, 2), le(&pool, i * 4 + 2, 2)) {
        if db.strings.len() >= STRINGS {
            break;
        }
        // A string past 64 KB: an empty entry, then its length in whole.
        let len = if len == 0 && count != 0 {
            i += 1;
            le(&pool, i * 4, 4).unwrap_or(0) as usize
        } else {
            len as usize
        };
        db.strings.push((at, len));
        at = at.saturating_add(len);
        i += 1;
    }
    // The catalogue: table, number, name and type, column by column.
    let cat = db.stream("_Columns")?;
    let r = db.refs();
    let total = cat.len() / (2 * r + 4);
    let mut listed: Vec<(String, u64, Column)> = (0..total.min(1 << 16))
        .filter_map(|i| {
            let table = db.string(le(&cat, i * r, r)?);
            let number = le(&cat, total * r + i * 2, 2)? ^ 0x8000;
            let column = db.string(le(&cat, total * (r + 2) + i * r, r)?);
            let kind = le(&cat, total * (2 * r + 2) + i * 2, 2)? ^ 0x8000;
            Some((table, number, Column { name: column, kind }))
        })
        .collect();
    listed.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    db.columns = listed.into_iter().map(|(t, _, c)| (t, c)).collect();
    Some(db)
}

/// The view of an installer package.
pub fn read(src: &Src) -> Option<Out> {
    let bytes = src.upto(0, READ_CAP);
    let mut o = Out::default();
    let Some(db) = open(&bytes) else {
        // A compound file without the database: its streams at least.
        let ole = Ole::open(&bytes)
            .filter(|_| matches!(le(&bytes, 30, 2), Some(9..=12)) && le(&bytes, 32, 2).is_some_and(|m| m <= 12))?;
        o.both("streams", util::counted(ole.streams().len(), "stream", "streams"));
        o.note("its string pool or column catalogue could not be read: only its streams are counted");
        return Some(o);
    };
    if (bytes.len() as u64) < src.size() {
        o.note(format!("tables past the first {} are not read", util::size(bytes.len() as u64)));
    }
    // What the package says of itself, then what its Property table sets.
    let summary = crate::ole::properties(&db.ole);
    let said = |key: &str| summary.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str());
    let properties: Vec<(String, String)> =
        db.rows("Property", 2000).into_iter().filter_map(|r| Some((r.first()?.said(), r.get(1)?.said()))).collect();
    let property = |key: &str| properties.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    for (key, label) in [
        ("ProductName", "product"),
        ("ProductVersion", "version"),
        ("Manufacturer", "manufacturer"),
        ("ProductCode", "product code"),
        ("UpgradeCode", "upgrade code"),
        ("ProductLanguage", "language"),
    ] {
        if let Some(v) = property(key) {
            match label {
                "product" | "version" => o.both(label, v),
                _ => o.kv(label, v),
            }
        }
    }
    for (key, label) in [
        ("subject", "subject"),
        ("author", "author"),
        ("comments", "comments"),
        ("template", "platform; languages"),
        ("revision", "package code"),
        ("written by", "made with"),
        ("made", "made"),
    ] {
        if let Some(v) = said(key) {
            o.kv(label, v);
        }
    }
    // The table list is one column of string references, in no catalogue.
    let list = db.stream("_Tables").unwrap_or_default();
    let mut tables: Vec<String> = (0..(list.len() / db.refs()).min(4096))
        .filter_map(|i| le(&list, i * db.refs(), db.refs()))
        .map(|id| db.string(id))
        .collect();
    tables.sort();
    o.kv("tables", tables.len().to_string());

    let mut nodes: Vec<Node> = Vec::new();
    // The files it installs: `short|long` names, sizes and versions.
    let cols: Vec<&str> = db.columns_of("File").map(|c| c.name.as_str()).collect();
    let col = |want: &str| cols.iter().position(|c| *c == want);
    let files = db.count("File");
    if let (Some(file), Some(size)) = (col("FileName"), col("FileSize")) {
        let rows = db.rows("File", LIST);
        let all: i64 =
            db.rows("File", 1 << 16).iter().filter_map(|r| r.get(size)).map(|c| c.said().parse().unwrap_or(0)).sum();
        o.both("files", format!("{}, {}", util::counted(files, "file", "files"), util::size(all.max(0) as u64)));
        let listed = rows.iter().map(|r| {
            let name = r.get(file).map(Cell::said).unwrap_or_default();
            let long = name.rsplit_once('|').map_or(name.as_str(), |(_, long)| long).to_string();
            let bytes = r.get(size).and_then(|c| c.said().parse::<u64>().ok()).unwrap_or(0);
            let version = col("Version").and_then(|v| r.get(v)).map(Cell::said).filter(|v| !v.is_empty());
            (long, [Some(util::size(bytes)), version].into_iter().flatten().collect::<Vec<_>>().join(" · "))
        });
        group(&mut nodes, "files", files, listed.collect::<Vec<_>>());
    }
    group(&mut nodes, "properties", properties.len(), properties.iter().cloned());
    let about = tables.iter().map(|t| {
        let columns: Vec<&str> = db.columns_of(t).map(|c| c.name.as_str()).collect();
        (t.clone(), format!("{} · {}", util::counted(db.count(t), "row", "rows"), columns.join(", ")))
    });
    group(&mut nodes, "tables", tables.len(), about.collect::<Vec<_>>());
    // What rides along outside the tables: cabinets, icons, the summary.
    let other: Vec<(String, String)> = db
        .ole
        .streams()
        .iter()
        .filter(|s| !s.name.starts_with('\u{4840}'))
        .map(|s| (name(&s.name).chars().filter(|c| !c.is_control()).collect(), util::size(s.size)))
        .collect();
    group(&mut nodes, "other streams", other.len(), other);
    o.tree(nodes);
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `table`'s stream name, as the installer packs it.
    fn packed(table: &str) -> String {
        const SET: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz._";
        let at = |c: u8| SET.iter().position(|s| *s == c).unwrap() as u32;
        let units = table.as_bytes().chunks(2).map(|pair| match pair {
            [a, b] => char::from_u32(0x3800 + at(*a) + (at(*b) << 6)).unwrap(),
            _ => char::from_u32(0x4800 + at(pair[0])).unwrap(),
        });
        std::iter::once('\u{4840}').chain(units).collect()
    }

    /// A compound file of 512-byte sectors: a FAT, two sectors of
    /// directory, then every stream in a sector of its own.
    fn compound(streams: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut b = vec![0u8; 512 * (4 + streams.len())];
        let put = |b: &mut [u8], at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        b[..8].copy_from_slice(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
        b[30] = 9;
        b[32] = 6;
        put(&mut b, 44, 1);
        put(&mut b, 48, 1);
        put(&mut b, 60, 0xffff_fffe);
        put(&mut b, 68, 0xffff_fffe);
        b[76..512].fill(0xff);
        put(&mut b, 76, 0);
        // The FAT: itself, the directory's two sectors, one sector a stream.
        b[512..1024].fill(0xff);
        put(&mut b, 512, 0xffff_fffd);
        put(&mut b, 516, 2);
        for i in 2..3 + streams.len() {
            put(&mut b, 512 + 4 * i, 0xffff_fffe);
        }
        let entries = std::iter::once(("Root Entry".to_string(), 5u8, 0usize))
            .chain(streams.iter().map(|(n, d)| (n.clone(), 2, d.len())));
        for (i, (name, kind, size)) in entries.enumerate() {
            let at = 1024 + i * 128;
            let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            b[at..at + units.len()].copy_from_slice(&units);
            b[at + 64..at + 66].copy_from_slice(&(units.len() as u16 + 2).to_le_bytes());
            b[at + 66] = kind;
            put(&mut b, at + 116, if i == 0 { 0xffff_fffe } else { i as u32 + 2 });
            b[at + 120..at + 128].copy_from_slice(&(size as u64).to_le_bytes());
        }
        for (i, (_, data)) in streams.iter().enumerate() {
            b[512 * (4 + i)..512 * (4 + i) + data.len()].copy_from_slice(data);
        }
        b
    }

    fn sample() -> Vec<u8> {
        let strings = [
            "Property",
            "Value",
            "ProductName",
            "Example",
            "ProductVersion",
            "1.2.3",
            "File",
            "FileName",
            "FileSize",
            "a.txt|readme.txt",
        ];
        let words = |v: &[u16]| -> Vec<u8> { v.iter().flat_map(|w| w.to_le_bytes()).collect() };
        let mut pool = words(&[1252, 0]);
        for s in strings {
            pool.extend(words(&[s.len() as u16, 1]));
        }
        // The catalogue, column by column: table, number, name, type.
        let catalogue =
            [words(&[1, 1, 7, 7, 7]), words(&[0x8001, 0x8002, 0x8001, 0x8002, 0x8003]), words(&[1, 2, 7, 8, 9])]
                .concat();
        let types = words(&[0x2d48 ^ 0x8000, 0x1d00 ^ 0x8000, 0x2d48 ^ 0x8000, 0x0dff ^ 0x8000, 0x0104 ^ 0x8000]);
        let file = [words(&[7, 10]), (0x8000_0000u32 + 1234).to_le_bytes().to_vec()].concat();
        compound(&[
            (packed("_StringPool"), pool),
            (packed("_StringData"), strings.concat().into_bytes()),
            (packed("_Tables"), words(&[1, 7])),
            (packed("_Columns"), [catalogue, types].concat()),
            (packed("Property"), words(&[3, 5, 4, 6])),
            (packed("File"), file),
        ])
    }

    #[test]
    fn an_installer_says_its_product_its_files_and_its_tables() {
        let b = sample();
        assert_eq!(crate::detect::detect_name(&b, "setup.msi").format.id, "msi");
        let o = read(&Src::mem(&b)).unwrap();
        assert_eq!(o.lead, ["Example", "1.2.3", "1 file, 1.2 KB"]);
        assert_eq!(o.get("tables"), Some("2"));
        let Some(crate::schema::Body::Tree { nodes }) = &o.body else { panic!("no tree") };
        let said: Vec<String> = nodes.iter().map(|n| format!("{}={}", n.label, n.value)).collect();
        for want in [
            "readme.txt=1.2 KB",
            "ProductName=Example",
            "File=1 row · File, FileName, FileSize",
            "Property=2 rows · Property, Value",
        ] {
            assert!(said.iter().any(|s| s == want), "{want}: {said:?}");
        }
        for cut in (0..b.len()).step_by(7) {
            read(&Src::mem(&b[..cut]));
        }
        for at in (0..b.len()).step_by(3) {
            let mut bad = b.clone();
            bad[at] ^= 0xff;
            read(&Src::mem(&bad));
        }
    }
}
