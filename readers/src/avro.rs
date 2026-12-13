//! Avro's object container file: its records as a table, decoded by the
//! schema the file carries. Blocks are read one after another (null,
//! deflate, snappy, zstandard, bzip2 and xz codecs); every length is
//! checked, nesting is capped, and a schema that names itself is
//! followed only as far as the data goes.

use crate::dkit::{Answer, DEPTH, Input, ROW_CAP, Rd, Val, View, zigzag};
use crate::lake;
use std::collections::HashMap;

/// The formats this module reads.
pub const IDS: &[&str] = &["avro"];

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    (id == "avro").then(|| table(input))
}

/// A schema's type.
#[derive(Clone, Debug)]
enum Ty {
    Null,
    Bool,
    Int,
    Long,
    Float,
    Double,
    Bytes,
    Str,
    Record(Vec<(String, Ty)>),
    Enum(Vec<String>),
    Array(Box<Ty>),
    Map(Box<Ty>),
    Union(Vec<Ty>),
    Fixed(usize),
    /// A named type used by its name.
    Named(String),
    /// A base type read as a date, a time or a decimal (with its scale).
    Logical(String, usize, Box<Ty>),
}

/// The schema's named types, by full name and by short name.
type Names = HashMap<String, Ty>;

fn cut() -> String {
    "the file is cut".to_string()
}

/// A JSON number that is a whole, non-negative one.
fn whole(v: &Val) -> Option<usize> {
    match v {
        Val::Int(n) => usize::try_from(*n).ok(),
        Val::Raw(s) => s.parse().ok(),
        _ => None,
    }
}

/// A JSON schema as its type; named types are kept in `names`.
fn schema(v: &Val, space: &str, names: &mut Names, depth: usize) -> Result<Ty, String> {
    if depth > DEPTH {
        return Err("a schema nested too deep".to_string());
    }
    let primitive = |s: &str| {
        Some(match s {
            "null" => Ty::Null,
            "boolean" => Ty::Bool,
            "int" => Ty::Int,
            "long" => Ty::Long,
            "float" => Ty::Float,
            "double" => Ty::Double,
            "bytes" => Ty::Bytes,
            "string" => Ty::Str,
            _ => return None,
        })
    };
    match v {
        Val::Str(s) => Ok(primitive(s).unwrap_or_else(|| {
            Ty::Named(if s.contains('.') || space.is_empty() { s.clone() } else { format!("{space}.{s}") })
        })),
        Val::List(items) => {
            Ok(Ty::Union(items.iter().map(|i| schema(i, space, names, depth + 1)).collect::<Result<_, _>>()?))
        }
        Val::Map(_) => {
            let text = |k: &str| v.get(k).and_then(Val::as_str);
            let kind = match v.get("type") {
                Some(Val::Str(s)) => s.as_str(),
                Some(inner) => return schema(inner, space, names, depth + 1),
                None => return Err("a schema without a type".to_string()),
            };
            let own = text("namespace").unwrap_or(space).to_string();
            let name = text("name")
                .map(|n| if n.contains('.') || own.is_empty() { n.to_string() } else { format!("{own}.{n}") });
            let ty = match kind {
                "record" | "error" => {
                    let name = name.clone().ok_or("a record without a name")?;
                    // Its own name is known while its fields are read.
                    names.insert(name.clone(), Ty::Named(name.clone()));
                    let mut fields = Vec::new();
                    if let Some(Val::List(list)) = v.get("fields") {
                        for f in list {
                            let label = f.get("name").and_then(Val::as_str).unwrap_or("?").to_string();
                            let ty = f.get("type").ok_or("a field without a type")?;
                            fields.push((label, schema(ty, &own, names, depth + 1)?));
                        }
                    }
                    Ty::Record(fields)
                }
                "enum" => {
                    let symbols = match v.get("symbols") {
                        Some(Val::List(l)) => l.iter().filter_map(|s| s.as_str().map(str::to_string)).collect(),
                        _ => Vec::new(),
                    };
                    Ty::Enum(symbols)
                }
                "array" => Ty::Array(Box::new(schema(
                    v.get("items").ok_or("an array without items")?,
                    space,
                    names,
                    depth + 1,
                )?)),
                "map" => {
                    Ty::Map(Box::new(schema(v.get("values").ok_or("a map without values")?, space, names, depth + 1)?))
                }
                "fixed" => match v.get("size").and_then(whole) {
                    Some(n) if n <= 1 << 30 => Ty::Fixed(n),
                    _ => return Err("a fixed type without a size".to_string()),
                },
                other => schema(&Val::str(other), space, names, depth + 1)?,
            };
            if let Some(name) = name
                && matches!(kind, "record" | "error" | "enum" | "fixed")
            {
                names.insert(name, ty.clone());
            }
            Ok(match text("logicalType") {
                Some(l) => {
                    let scale = v.get("scale").and_then(whole).filter(|n| *n <= 400).unwrap_or(0);
                    Ty::Logical(l.to_string(), scale, Box::new(ty))
                }
                None => ty,
            })
        }
        _ => Err("a schema that is no name, list or object".to_string()),
    }
}

/// A type as a person names it.
fn name(t: &Ty, depth: usize) -> String {
    if depth > 6 {
        return "…".to_string();
    }
    match t {
        Ty::Null => "null".into(),
        Ty::Bool => "boolean".into(),
        Ty::Int => "int".into(),
        Ty::Long => "long".into(),
        Ty::Float => "float".into(),
        Ty::Double => "double".into(),
        Ty::Bytes => "bytes".into(),
        Ty::Str => "string".into(),
        Ty::Record(f) => format!("record of {}", f.len()),
        Ty::Enum(_) => "enum".into(),
        Ty::Array(i) => format!("array of {}", name(i, depth + 1)),
        Ty::Map(v) => format!("map of {}", name(v, depth + 1)),
        Ty::Union(u) => {
            // A union with null is an optional value.
            let rest: Vec<String> = u.iter().filter(|t| !matches!(t, Ty::Null)).map(|t| name(t, depth + 1)).collect();
            let opt = if rest.len() < u.len() { "?" } else { "" };
            format!("{}{opt}", rest.join(" | "))
        }
        Ty::Fixed(n) => format!("fixed({n})"),
        Ty::Named(n) => n.rsplit('.').next().unwrap_or(n).to_string(),
        Ty::Logical(l, _, _) => l.clone(),
    }
}

/// A reader of one block's values.
struct Dec<'a> {
    r: Rd<'a>,
    names: &'a Names,
    /// Values still allowed: a lying count cannot build past it.
    budget: usize,
}

impl Dec<'_> {
    fn long(&mut self) -> Result<i64, String> {
        self.r.varint().map(zigzag).ok_or_else(cut)
    }

    fn bytes(&mut self) -> Result<&[u8], String> {
        let n = usize::try_from(self.long()?).map_err(|_| "a negative length".to_string())?;
        self.r.take(n).ok_or_else(cut)
    }

    /// The blocks of an array or a map: `each` is called once an item.
    fn blocks(&mut self, mut each: impl FnMut(&mut Self) -> Result<(), String>) -> Result<(), String> {
        loop {
            let mut n = self.long()?;
            if n == 0 {
                return Ok(());
            }
            if n < 0 {
                n = n.checked_neg().ok_or_else(cut)?;
                self.long()?;
            }
            for _ in 0..n {
                each(self)?;
            }
        }
    }

    fn value(&mut self, t: &Ty, depth: usize) -> Result<Val, String> {
        if depth > DEPTH {
            return Err("values nested too deep".to_string());
        }
        self.budget = self.budget.checked_sub(1).ok_or("a block of too many values")?;
        Ok(match t {
            Ty::Null => Val::Null,
            Ty::Bool => Val::Bool(self.r.u8().ok_or_else(cut)? != 0),
            Ty::Int | Ty::Long => Val::Int(i128::from(self.long()?)),
            Ty::Float => Val::Raw(crate::dkit::float32(self.r.lef32().ok_or_else(cut)?)),
            Ty::Double => Val::Float(self.r.lef64().ok_or_else(cut)?),
            Ty::Bytes => Val::Bytes(self.bytes()?.to_vec()),
            Ty::Str => Val::Str(String::from_utf8_lossy(self.bytes()?).into_owned()),
            Ty::Fixed(n) => Val::Bytes(self.r.take(*n).ok_or_else(cut)?.to_vec()),
            Ty::Enum(symbols) => {
                let i = self.long()?;
                match usize::try_from(i).ok().and_then(|i| symbols.get(i)) {
                    Some(s) => Val::Str(s.clone()),
                    None => Val::Raw(format!("symbol {i}")),
                }
            }
            Ty::Record(fields) => {
                let mut out = Vec::with_capacity(fields.len());
                for (label, ty) in fields {
                    out.push((Val::str(label.clone()), self.value(ty, depth + 1)?));
                }
                Val::Map(out)
            }
            Ty::Array(item) => {
                let mut out = Vec::new();
                self.blocks(|d| {
                    out.push(d.value(item, depth + 1)?);
                    Ok(())
                })?;
                Val::List(out)
            }
            Ty::Map(item) => {
                let mut out = Vec::new();
                self.blocks(|d| {
                    let key = String::from_utf8_lossy(d.bytes()?).into_owned();
                    out.push((Val::Str(key), d.value(item, depth + 1)?));
                    Ok(())
                })?;
                Val::Map(out)
            }
            Ty::Union(types) => {
                let i = self.long()?;
                let ty = usize::try_from(i)
                    .ok()
                    .and_then(|i| types.get(i))
                    .ok_or_else(|| format!("a union's branch {i} that is not in the schema"))?;
                self.value(ty, depth + 1)?
            }
            Ty::Named(n) => {
                let names = self.names;
                let ty = names.get(n).or_else(|| names.get(n.rsplit('.').next().unwrap_or(n)));
                match ty {
                    Some(Ty::Named(_)) | None => return Err(format!("a type {n} the schema never defines")),
                    Some(ty) => self.value(ty, depth + 1)?,
                }
            }
            Ty::Logical(kind, scale, base) => {
                let v = self.value(base, depth + 1)?;
                match (kind.as_str(), &v) {
                    ("date", Val::Int(n)) => Val::Raw(lake::day(*n as i64)),
                    ("time-millis", Val::Int(n)) => Val::Raw(lake::time(*n as i64, 1000)),
                    ("time-micros", Val::Int(n)) => Val::Raw(lake::time(*n as i64, 1_000_000)),
                    ("timestamp-millis", Val::Int(n)) => Val::Raw(lake::stamp(*n as i64, 1000, true)),
                    ("timestamp-micros", Val::Int(n)) => Val::Raw(lake::stamp(*n as i64, 1_000_000, true)),
                    ("timestamp-nanos", Val::Int(n)) => Val::Raw(lake::stamp(*n as i64, 1_000_000_000, true)),
                    ("local-timestamp-millis", Val::Int(n)) => Val::Raw(lake::stamp(*n as i64, 1000, false)),
                    ("local-timestamp-micros", Val::Int(n)) => Val::Raw(lake::stamp(*n as i64, 1_000_000, false)),
                    ("local-timestamp-nanos", Val::Int(n)) => Val::Raw(lake::stamp(*n as i64, 1_000_000_000, false)),
                    ("decimal", Val::Bytes(b)) => Val::Raw(lake::decimal(b, true, *scale)),
                    ("uuid", Val::Bytes(b)) if b.len() == 16 => Val::Raw(crate::serial::uuid(b)),
                    _ => v,
                }
            }
        })
    }
}

/// A block's bytes with its codec undone.
fn unpack(codec: &str, b: &[u8]) -> Result<Vec<u8>, String> {
    match codec {
        "null" | "" => Ok(b.to_vec()),
        "deflate" => crate::zip::inflate(b),
        // The block is followed by the checksum of its plain bytes.
        "snappy" => lake::snappy(&b[..b.len().saturating_sub(4)]),
        "zstandard" => crate::archive::unzstd(b),
        "bzip2" => crate::archive::bunzip2(b),
        "xz" => crate::archive::unxz(b),
        other => Err(format!("blocks packed with {other}: rows not shown")),
    }
}

/// The file as its rows.
fn table(input: &Input) -> Result<View, String> {
    let b = input.head;
    if !b.starts_with(b"Obj\x01") {
        return Err("no Avro header".to_string());
    }
    let none = Names::new();
    let mut head = Dec { r: Rd::at(b, 4), names: &none, budget: 100_000 };
    let mut meta: Vec<(String, Vec<u8>)> = Vec::new();
    head.blocks(|d| {
        let key = String::from_utf8_lossy(d.bytes()?).into_owned();
        let value = d.bytes()?.to_vec();
        d.budget = d.budget.checked_sub(1).ok_or("a header of too many entries")?;
        meta.push((key, value));
        Ok(())
    })?;
    let sync = head.r.take(16).ok_or_else(cut)?;
    let mut at = head.r.i;
    let find = |k: &str| meta.iter().find(|m| m.0 == k).map(|m| String::from_utf8_lossy(&m.1).into_owned());
    let codec = find("avro.codec").unwrap_or_else(|| "null".to_string());
    let text = find("avro.schema").ok_or("no schema in the header")?;
    let json = crate::data::json::parse(&text).map_err(|e| format!("the schema is not JSON: {e}"))?;
    let mut names = Names::new();
    let top = schema(&json.value, "", &mut names, 0)?;
    // Short names stand for full ones where no two share one.
    for (full, ty) in names.clone() {
        if let Some(short) = full.rsplit('.').next() {
            names.entry(short.to_string()).or_insert(ty);
        }
    }
    let fields = match &top {
        Ty::Record(f) => Some(f),
        _ => None,
    };
    let columns: Vec<String> = match fields {
        Some(f) => f.iter().map(|f| f.0.clone()).collect(),
        None => vec!["value".to_string()],
    };

    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut total, mut blocks, mut whole) = (0u64, 0usize, true);
    let mut trouble: Option<String> = None;
    while at < b.len() {
        let mut r = Rd::at(b, at);
        let header = (|| Some((zigzag(r.varint()?), zigzag(r.varint()?))))();
        let Some((count, size)) = header else {
            whole = false;
            break;
        };
        let (Ok(count), Ok(size)) = (u64::try_from(count), usize::try_from(size)) else {
            trouble = Some("a block with a negative count: the rest is not read".to_string());
            break;
        };
        let Some(data) = r.take(size) else {
            whole = false;
            break;
        };
        if r.take(16) != Some(sync) {
            whole = false;
        }
        at = r.i;
        blocks += 1;
        total = total.saturating_add(count);
        if rows.len() < ROW_CAP && trouble.is_none() {
            let decoded = unpack(&codec, data).and_then(|plain| {
                let mut d = Dec { r: Rd::new(&plain), names: &names, budget: 4_000_000 };
                for _ in 0..count {
                    if rows.len() >= ROW_CAP {
                        break;
                    }
                    let v = d.value(&top, 0)?;
                    rows.push(match (fields, v) {
                        (Some(_), Val::Map(pairs)) => pairs.iter().map(|(_, v)| lake::cell(v)).collect(),
                        (_, v) => vec![lake::cell(&v)],
                    });
                }
                Ok(())
            });
            if let Err(why) = decoded {
                trouble = Some(format!("block {blocks}: {why}"));
            }
        }
    }
    let shown = rows.len();
    let mut view = View::table(columns, rows, usize::try_from(total).unwrap_or(usize::MAX))
        .summary(format!("{total} records{}", if input.whole() && whole { "" } else { " at least" }))
        .meta("codec", codec.clone())
        .meta("blocks", blocks.to_string());
    if let Ty::Record(f) = &top {
        let cols: Vec<String> = f.iter().take(64).map(|(n, t)| format!("{n}: {}", name(t, 0))).collect();
        view = view.meta("schema", format!("{}{}", cols.join(", "), if f.len() > 64 { ", …" } else { "" }));
        if let Some(n) = json.value.get("name").and_then(Val::as_str) {
            view = view.meta("record", n.to_string());
        }
    } else {
        view = view.meta("schema", name(&top, 0));
    }
    for (k, v) in meta.iter().filter(|m| !m.0.starts_with("avro.")).take(16) {
        view = view.meta(k.clone(), lake::cell(&Val::Str(String::from_utf8_lossy(v).into_owned())));
    }
    if let Some(why) = trouble {
        view = view.note(format!("{why}; {shown} rows were read before it"));
    }
    if !whole && input.whole() {
        view =
            view.note("the last block is cut or its sync marker is wrong: the file is damaged or still being written");
    }
    if let Some(note) = input.cut_note() {
        view = view.note(note);
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Body;

    fn long(n: i64) -> Vec<u8> {
        let mut v = ((n << 1) ^ (n >> 63)) as u64;
        let mut out = Vec::new();
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return out;
            }
            out.push(b | 0x80);
        }
    }

    fn bytes(b: &[u8]) -> Vec<u8> {
        let mut out = long(b.len() as i64);
        out.extend(b);
        out
    }

    const SCHEMA: &str = r#"{"type":"record","name":"Row","namespace":"t","fields":[
        {"name":"id","type":"long"},
        {"name":"name","type":["null","string"]},
        {"name":"day","type":{"type":"int","logicalType":"date"}},
        {"name":"tags","type":{"type":"array","items":"string"}},
        {"name":"kind","type":{"type":"enum","name":"Kind","symbols":["A","B"]}},
        {"name":"next","type":["null","Row"]}]}"#;

    /// A file of two records, in one block packed with `codec`.
    fn sample(codec: &str) -> Vec<u8> {
        let mut rows = Vec::new();
        // id 1, name "ann", day 19000, tags [x, y], kind B, next null
        rows.extend(long(1));
        rows.extend(long(1));
        rows.extend(bytes(b"ann"));
        rows.extend(long(19_000));
        rows.extend(long(2));
        rows.extend(bytes(b"x"));
        rows.extend(bytes(b"y"));
        rows.extend(long(0));
        rows.extend(long(1));
        rows.extend(long(0));
        // id -2, name null, day 0, tags [], kind A, next a nested Row
        rows.extend(long(-2));
        rows.extend(long(0));
        rows.extend(long(0));
        rows.extend(long(0));
        rows.extend(long(0));
        rows.extend(long(1));
        rows.extend([long(7), long(0), long(1), long(0), long(0), long(0)].concat());
        let data = match codec {
            "deflate" => {
                use std::io::Write as _;
                let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                z.write_all(&rows).unwrap();
                z.finish().unwrap()
            }
            _ => rows,
        };
        let mut out = b"Obj\x01".to_vec();
        out.extend(long(2));
        out.extend(bytes(b"avro.schema"));
        out.extend(bytes(SCHEMA.as_bytes()));
        out.extend(bytes(b"avro.codec"));
        out.extend(bytes(codec.as_bytes()));
        out.extend(long(0));
        out.extend([7u8; 16]);
        out.extend(long(2));
        out.extend(long(data.len() as i64));
        out.extend(data);
        out.extend([7u8; 16]);
        out
    }

    #[test]
    fn records_become_rows_by_the_files_own_schema() {
        for codec in ["null", "deflate"] {
            let b = sample(codec);
            assert_eq!(crate::detect::detect_name(&b, "x.avro").format.id, "avro");
            let v = table(&Input::of("x.avro", &b)).unwrap();
            assert_eq!(v.summary, "2 records");
            assert!(v.notes.is_empty(), "{:?}", v.notes);
            let Body::Table { columns, rows, total, .. } = v.body else { panic!() };
            assert_eq!(columns, ["id", "name", "day", "tags", "kind", "next"]);
            assert_eq!(total, 2);
            assert_eq!(rows[0], ["1", "ann", "2022-01-08", r#"["x","y"]"#, "B", ""]);
            assert_eq!(rows[1][..5], ["-2", "", "1970-01-01", "[]", "A"]);
            assert!(rows[1][5].starts_with(r#"{"id":7,"name":null,"day":1970-01-02"#), "{}", rows[1][5]);
        }
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        let b = sample("null");
        for end in 0..b.len() {
            let _ = table(&Input::of("x.avro", &b[..end]));
        }
        for at in 4..b.len() {
            for v in [0xff, 0x7f, 0x01] {
                let mut m = b.clone();
                m[at] = v;
                let _ = table(&Input::of("x.avro", &m));
            }
        }
        let cut = table(&Input::of("x.avro", &b[..b.len() - 3])).unwrap();
        assert!(cut.notes.iter().any(|n| n.contains("cut")), "{:?}", cut.notes);
    }
}
