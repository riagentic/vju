//! Arrow's IPC file and stream (Feather version 2 is the file) and the
//! older Feather version 1: the table's rows, read from the record
//! batches by the schema the file carries. Dictionaries, nested lists,
//! structs, maps and unions are followed; LZ4 and zstd bodies undone.
//! Every offset and length comes from the file and is checked; a value
//! is read only when its row is shown.

use crate::dkit::{Answer, Input, ROW_CAP, Val, View, float, float32};
use crate::flat::{Table, Vector};
use crate::lake;
use crate::sig::Hit;
use crate::util;
use std::borrow::Cow;
use std::collections::HashMap;

/// The formats this module reads.
pub const IDS: &[&str] = &["arrow"];

/// The most elements of one list shown in a cell.
const LIST_CAP: usize = 200;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    (id == "arrow").then(|| table(input))
}

/// By signature: the file's magic, Feather 1's, or a stream that opens
/// with a schema message.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(b"ARROW1\0\0") {
        return Some(("arrow", "Arrow file header"));
    }
    if head.starts_with(b"FEA1") {
        return Some(("arrow", "Feather header"));
    }
    let (len, at) = match head.get(..8)? {
        [0xff, 0xff, 0xff, 0xff, l @ ..] => (u32::from_le_bytes(l.try_into().ok()?) as usize, 8),
        [l @ .., _, _, _, _] => (u32::from_le_bytes(l.try_into().ok()?) as usize, 4),
        _ => return None,
    };
    if !(16..1 << 24).contains(&len) || len % 8 != 0 && at == 8 {
        return None;
    }
    let msg = Table::root(head.get(at..at + len.min(head.len() - at))?)?;
    (msg.u8(1) == Some(1) && msg.table(2)?.vec(1).is_some() && msg.i16(0).is_some_and(|v| (0..=4).contains(&v)))
        .then_some(("arrow", "Arrow stream: a schema message"))
}

/// A column's type.
#[derive(Clone, Debug)]
enum Ty {
    Null,
    Int(u8, bool),
    /// 0 half, 1 single, 2 double.
    Float(u8),
    Binary,
    Utf8,
    Bool,
    /// Decimal places, and the value's bytes.
    Decimal(usize, usize),
    /// Counted in days (else milliseconds).
    Date(bool),
    /// Parts of a second, and whether 64 bits wide.
    Time(i64, bool),
    /// Parts of a second, and whether a time zone is said.
    Stamp(i64, bool),
    Interval(i16),
    List,
    Struct,
    /// Dense (else sparse), and the type ids of its children.
    Union(bool, Vec<i32>),
    FixedBinary(usize),
    FixedList(usize),
    Map,
    Duration(i64),
    LargeBinary,
    LargeUtf8,
    LargeList,
    /// A view of text (else of bytes).
    View(bool),
    Other(u8),
}

/// A field of the schema.
#[derive(Clone, Debug)]
struct Field {
    name: String,
    ty: Ty,
    children: Vec<Field>,
    /// A dictionary's id, and its indexes' width and sign.
    dict: Option<(i64, u8, bool)>,
}

/// An array as its buffers: nothing is decoded until a row asks.
struct Arr<'a> {
    ty: Ty,
    len: usize,
    valid: Option<Cow<'a, [u8]>>,
    bufs: Vec<Cow<'a, [u8]>>,
    kids: Vec<Arr<'a>>,
    names: Vec<String>,
    dict: Option<(i64, u8, bool)>,
}

fn per(unit: i16) -> i64 {
    match unit {
        0 => 1,
        1 => 1_000,
        2 => 1_000_000,
        _ => 1_000_000_000,
    }
}

/// A schema's field.
fn field(t: Table, depth: usize) -> Option<Field> {
    if depth > 64 {
        return None;
    }
    let sub = t.table(3);
    let short = |i: usize, default: i16| sub.and_then(|s| s.i16(i)).unwrap_or(default);
    let int = |i: usize, default: i32| sub.and_then(|s| s.i32(i)).unwrap_or(default);
    let ty = match t.u8(2).unwrap_or(0) {
        1 => Ty::Null,
        2 => Ty::Int(int(0, 0).clamp(0, 64) as u8, sub.and_then(|s| s.bool(1)).unwrap_or(false)),
        3 => Ty::Float(short(0, 0).clamp(0, 2) as u8),
        4 => Ty::Binary,
        5 => Ty::Utf8,
        6 => Ty::Bool,
        7 => Ty::Decimal(int(1, 0).clamp(0, 400) as usize, (int(2, 128).clamp(8, 256) / 8) as usize),
        8 => Ty::Date(short(0, 1) == 0),
        9 => Ty::Time(per(short(0, 1)), int(1, 32) == 64),
        10 => Ty::Stamp(per(short(0, 0)), sub.and_then(|s| s.str(1)).is_some_and(|z| !z.is_empty())),
        11 => Ty::Interval(short(0, 0)),
        12 => Ty::List,
        13 => Ty::Struct,
        14 => {
            let ids = sub.and_then(|s| s.vec(1)).and_then(|v| v.bytes(4));
            let ids = ids.map(|b| b.as_chunks::<4>().0.iter().map(|c| i32::from_le_bytes(*c)).collect());
            Ty::Union(short(0, 0) == 1, ids.unwrap_or_default())
        }
        15 => Ty::FixedBinary(int(0, 0).max(0) as usize),
        16 => Ty::FixedList(int(0, 0).max(0) as usize),
        17 => Ty::Map,
        18 => Ty::Duration(per(short(0, 1))),
        19 => Ty::LargeBinary,
        20 => Ty::LargeUtf8,
        21 => Ty::LargeList,
        23 => Ty::View(false),
        24 => Ty::View(true),
        other => Ty::Other(other),
    };
    let children = match t.vec(5) {
        Some(v) => v.tables().take(4096).map(|c| field(c, depth + 1)).collect::<Option<_>>()?,
        None => Vec::new(),
    };
    let dict = t.table(4).map(|d| {
        let index = d.table(1);
        let bits = index.and_then(|i| i.i32(0)).unwrap_or(32).clamp(8, 64) as u8;
        (d.i64(0).unwrap_or(0), bits, index.and_then(|i| i.bool(1)).unwrap_or(true))
    });
    Some(Field { name: t.str(0).unwrap_or_default(), ty, children, dict })
}

/// A type as a person names it.
fn type_name(f: &Field, depth: usize) -> String {
    if depth > 4 {
        return "…".to_string();
    }
    let kid = |i: usize| f.children.get(i).map_or("?".to_string(), |c| type_name(c, depth + 1));
    let unit = |p: i64| match p {
        1 => "s",
        1_000 => "ms",
        1_000_000 => "us",
        _ => "ns",
    };
    let base = match &f.ty {
        Ty::Null => "null".to_string(),
        Ty::Int(bits, signed) => format!("{}int{bits}", if *signed { "" } else { "u" }),
        Ty::Float(0) => "float16".to_string(),
        Ty::Float(1) => "float".to_string(),
        Ty::Float(_) => "double".to_string(),
        Ty::Binary | Ty::LargeBinary | Ty::View(false) => "binary".to_string(),
        Ty::Utf8 | Ty::LargeUtf8 | Ty::View(true) => "string".to_string(),
        Ty::Bool => "bool".to_string(),
        Ty::Decimal(scale, _) => format!("decimal({scale})"),
        Ty::Date(_) => "date".to_string(),
        Ty::Time(p, _) => format!("time[{}]", unit(*p)),
        Ty::Stamp(p, tz) => format!("timestamp[{}{}]", unit(*p), if *tz { ", UTC" } else { "" }),
        Ty::Interval(_) => "interval".to_string(),
        Ty::Duration(p) => format!("duration[{}]", unit(*p)),
        Ty::List | Ty::LargeList => format!("list<{}>", kid(0)),
        Ty::FixedList(n) => format!("list<{}>[{n}]", kid(0)),
        Ty::Struct => {
            let parts: Vec<String> =
                f.children.iter().take(8).map(|c| format!("{}: {}", c.name, type_name(c, depth + 1))).collect();
            format!("struct<{}{}>", parts.join(", "), if f.children.len() > 8 { ", …" } else { "" })
        }
        Ty::Map => match f.children.first() {
            Some(e) => format!(
                "map<{}, {}>",
                e.children.first().map_or("?".to_string(), |c| type_name(c, depth + 1)),
                e.children.get(1).map_or("?".to_string(), |c| type_name(c, depth + 1))
            ),
            None => "map".to_string(),
        },
        Ty::Union(..) => "union".to_string(),
        Ty::FixedBinary(n) => format!("fixed_size_binary({n})"),
        Ty::Other(code) => format!("type {code}"),
    };
    if f.dict.is_some() { format!("dictionary<{base}>") } else { base }
}

/// A record batch being unpacked: its nodes and buffers are taken in
/// the schema's order.
struct Batch<'a> {
    body: &'a [u8],
    nodes: Vector<'a>,
    buffers: Vector<'a>,
    node: usize,
    buffer: usize,
    /// The body's compression: 0 LZ4 frames, 1 zstd.
    codec: Option<u8>,
    variadic: Vec<i64>,
    var: usize,
}

fn i64_at(b: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

impl<'a> Batch<'a> {
    fn of(batch: Table<'a>, body: &'a [u8]) -> Option<Self> {
        let codec = batch.table(3).map(|c| c.u8(0).unwrap_or(0));
        let variadic = batch
            .vec(4)
            .and_then(|v| v.bytes(8))
            .map(|b| b.as_chunks::<8>().0.iter().map(|c| i64::from_le_bytes(*c)).collect());
        Some(Self {
            body,
            nodes: batch.vec(1)?,
            buffers: batch.vec(2)?,
            node: 0,
            buffer: 0,
            codec,
            variadic: variadic.unwrap_or_default(),
            var: 0,
        })
    }

    /// The next buffer's bytes, its compression undone.
    fn next(&mut self) -> Result<Cow<'a, [u8]>, String> {
        let cut = || "a buffer lies outside the batch".to_string();
        let b = self.buffers.item(self.buffer, 16).ok_or_else(cut)?;
        self.buffer += 1;
        let (at, len) = (i64_at(b, 0).ok_or_else(cut)?, i64_at(b, 8).ok_or_else(cut)?);
        let (at, len) = (usize::try_from(at).map_err(|_| cut())?, usize::try_from(len).map_err(|_| cut())?);
        let raw = self.body.get(at..at.checked_add(len).ok_or_else(cut)?).ok_or_else(cut)?;
        let Some(codec) = self.codec else { return Ok(Cow::Borrowed(raw)) };
        if raw.is_empty() {
            return Ok(Cow::Borrowed(raw));
        }
        let plain = i64_at(raw, 0).ok_or_else(cut)?;
        if plain == -1 {
            return Ok(Cow::Borrowed(&raw[8..]));
        }
        let out = match codec {
            0 => crate::codec::unlz4(&raw[8..])?,
            1 => crate::archive::unzstd(&raw[8..])?,
            other => return Err(format!("buffers packed with codec {other}")),
        };
        if out.len() > lake::BLOCK_CAP {
            return Err("a buffer too large to open".to_string());
        }
        Ok(Cow::Owned(out))
    }

    /// The array of `f`, and of its children after it.
    fn array(&mut self, f: &Field, depth: usize) -> Result<Arr<'a>, String> {
        if depth > 64 {
            return Err("arrays nested too deep".to_string());
        }
        let node = self.nodes.item(self.node, 16).ok_or("a batch with fewer arrays than its schema")?;
        self.node += 1;
        let len = i64_at(node, 0).and_then(|n| usize::try_from(n).ok()).ok_or("an array of negative length")?;
        let mut a = Arr {
            ty: f.ty.clone(),
            len,
            valid: None,
            bufs: Vec::new(),
            kids: Vec::new(),
            names: Vec::new(),
            dict: f.dict,
        };
        let valid = |b: Cow<'a, [u8]>| if b.is_empty() { None } else { Some(b) };
        if f.dict.is_some() {
            a.valid = valid(self.next()?);
            a.bufs.push(self.next()?);
            return Ok(a);
        }
        match &f.ty {
            Ty::Null => {}
            Ty::Binary | Ty::Utf8 | Ty::LargeBinary | Ty::LargeUtf8 => {
                a.valid = valid(self.next()?);
                a.bufs = vec![self.next()?, self.next()?];
            }
            Ty::View(_) => {
                a.valid = valid(self.next()?);
                a.bufs.push(self.next()?);
                let n = self.variadic.get(self.var).copied().unwrap_or(0);
                self.var += 1;
                for _ in 0..n.clamp(0, 1 << 16) {
                    a.bufs.push(self.next()?);
                }
            }
            Ty::List | Ty::LargeList | Ty::Map => {
                a.valid = valid(self.next()?);
                a.bufs.push(self.next()?);
                let kid = f.children.first().ok_or("a list without its item type")?;
                a.kids.push(self.array(kid, depth + 1)?);
            }
            Ty::FixedList(_) => {
                a.valid = valid(self.next()?);
                let kid = f.children.first().ok_or("a list without its item type")?;
                a.kids.push(self.array(kid, depth + 1)?);
            }
            Ty::Struct => {
                a.valid = valid(self.next()?);
                for kid in &f.children {
                    a.names.push(kid.name.clone());
                    a.kids.push(self.array(kid, depth + 1)?);
                }
            }
            Ty::Union(dense, _) => {
                a.bufs.push(self.next()?);
                if *dense {
                    a.bufs.push(self.next()?);
                }
                for kid in &f.children {
                    a.names.push(kid.name.clone());
                    a.kids.push(self.array(kid, depth + 1)?);
                }
            }
            Ty::Other(code) => return Err(format!("a column of a type ({code}) this does not read")),
            _ => {
                a.valid = valid(self.next()?);
                a.bufs.push(self.next()?);
            }
        }
        Ok(a)
    }
}

/// The dictionaries read so far, by id.
type Dicts<'a> = HashMap<i64, Arr<'a>>;

impl Arr<'_> {
    /// A little-endian integer of `width` bytes, element `i` of buffer `k`.
    fn int(&self, k: usize, i: usize, width: usize, signed: bool) -> Option<i128> {
        let at = i.checked_mul(width)?;
        let b = self.bufs.get(k)?.get(at..at.checked_add(width)?)?;
        let v = b.iter().rev().fold(0u128, |v, x| v << 8 | u128::from(*x));
        let shift = 128 - 8 * width as u32;
        Some(if signed && width > 0 { ((v << shift) as i128) >> shift } else { v as i128 })
    }

    /// The range of child elements row `i` of a list holds.
    fn range(&self, i: usize, wide: bool) -> Option<(usize, usize)> {
        let w = if wide { 8 } else { 4 };
        let (a, b) = (self.int(0, i, w, true)?, self.int(0, i + 1, w, true)?);
        let (a, b) = (usize::try_from(a).ok()?, usize::try_from(b).ok()?);
        (a <= b).then_some((a, b))
    }

    /// Row `i` as a value.
    fn get(&self, i: usize, dicts: &Dicts, depth: usize) -> Val {
        if depth > 64 || i >= self.len {
            return Val::Raw("?".to_string());
        }
        if let Some(v) = &self.valid
            && v.get(i / 8).is_some_and(|b| b >> (i % 8) & 1 == 0)
        {
            return Val::Null;
        }
        let lost = || Val::Raw("?".to_string());
        if let Some((id, bits, signed)) = self.dict {
            let index = self.int(0, i, usize::from(bits / 8), signed).and_then(|v| usize::try_from(v).ok());
            return match (index, dicts.get(&id)) {
                (Some(index), Some(d)) => d.get(index, dicts, depth + 1),
                _ => lost(),
            };
        }
        let int = |w: usize, signed: bool| self.int(0, i, w, signed);
        let items = |kid: &Arr, a: usize, b: usize| {
            let mut out: Vec<Val> = (a..b.min(a + LIST_CAP)).map(|j| kid.get(j, dicts, depth + 1)).collect();
            if b - a > LIST_CAP {
                out.push(Val::Raw(format!("… {} more", b - a - LIST_CAP)));
            }
            out
        };
        let bytes = |b: &[u8], utf8: bool| {
            if utf8 { Val::Str(String::from_utf8_lossy(b).into_owned()) } else { Val::Bytes(b.to_vec()) }
        };
        (|| {
            Some(match &self.ty {
                Ty::Null => Val::Null,
                Ty::Int(bits, signed) => Val::Int(int(usize::from(*bits / 8), *signed)?),
                Ty::Float(0) => Val::Raw(float(crate::serial::half(int(2, false)? as u16))),
                Ty::Float(1) => Val::Raw(float32(f32::from_bits(int(4, false)? as u32))),
                Ty::Float(_) => Val::Float(f64::from_bits(int(8, false)? as u64)),
                Ty::Bool => Val::Bool(self.bufs.first()?.get(i / 8)? >> (i % 8) & 1 == 1),
                Ty::Decimal(scale, width) => {
                    let at = i.checked_mul(*width)?;
                    Val::Raw(lake::decimal(self.bufs.first()?.get(at..at.checked_add(*width)?)?, false, *scale))
                }
                Ty::Date(true) => Val::Raw(lake::day(int(4, true)? as i64)),
                Ty::Date(false) => Val::Raw(lake::day((int(8, true)? as i64).div_euclid(86_400_000))),
                Ty::Time(p, wide) => Val::Raw(lake::time(int(if *wide { 8 } else { 4 }, true)? as i64, *p)),
                Ty::Stamp(p, tz) => Val::Raw(lake::stamp(int(8, true)? as i64, *p, *tz)),
                Ty::Duration(p) => {
                    let unit = match p {
                        1 => "s",
                        1_000 => "ms",
                        1_000_000 => "us",
                        _ => "ns",
                    };
                    Val::Raw(format!("{} {unit}", int(8, true)?))
                }
                Ty::Interval(0) => Val::Raw(format!("{} months", int(4, true)?)),
                Ty::Interval(1) => {
                    let v = int(8, false)? as u64;
                    Val::Raw(format!("{} days {} ms", v as u32 as i32, (v >> 32) as u32 as i32))
                }
                Ty::Interval(_) => {
                    let v = int(16, false)? as u128;
                    Val::Raw(format!(
                        "{} months {} days {} ns",
                        v as u32 as i32,
                        (v >> 32) as u32 as i32,
                        (v >> 64) as u64 as i64
                    ))
                }
                Ty::FixedBinary(w) => {
                    let at = i.checked_mul(*w)?;
                    Val::Bytes(self.bufs.first()?.get(at..at.checked_add(*w)?)?.to_vec())
                }
                Ty::Binary | Ty::Utf8 | Ty::LargeBinary | Ty::LargeUtf8 => {
                    let (a, b) = self.range(i, matches!(self.ty, Ty::LargeBinary | Ty::LargeUtf8))?;
                    bytes(self.bufs.get(1)?.get(a..b)?, matches!(self.ty, Ty::Utf8 | Ty::LargeUtf8))
                }
                Ty::View(utf8) => {
                    let v = self.bufs.first()?.get(i.checked_mul(16)?..i.checked_mul(16)?.checked_add(16)?)?;
                    let n = u32::from_le_bytes([v[0], v[1], v[2], v[3]]) as usize;
                    if n <= 12 {
                        bytes(&v[4..4 + n], *utf8)
                    } else {
                        let k = u32::from_le_bytes([v[8], v[9], v[10], v[11]]) as usize;
                        let at = u32::from_le_bytes([v[12], v[13], v[14], v[15]]) as usize;
                        bytes(self.bufs.get(k.checked_add(1)?)?.get(at..at.checked_add(n)?)?, *utf8)
                    }
                }
                Ty::List | Ty::LargeList => {
                    let (a, b) = self.range(i, matches!(self.ty, Ty::LargeList))?;
                    Val::List(items(self.kids.first()?, a, b))
                }
                Ty::FixedList(n) => {
                    let a = i.checked_mul(*n)?;
                    Val::List(items(self.kids.first()?, a, a.checked_add(*n)?))
                }
                Ty::Map => {
                    let (a, b) = self.range(i, false)?;
                    let entries = self.kids.first()?;
                    let (keys, vals) = (entries.kids.first()?, entries.kids.get(1)?);
                    Val::Map(
                        (a..b.min(a + LIST_CAP))
                            .map(|j| (keys.get(j, dicts, depth + 1), vals.get(j, dicts, depth + 1)))
                            .collect(),
                    )
                }
                Ty::Struct => Val::Map(
                    self.names
                        .iter()
                        .zip(&self.kids)
                        .map(|(n, k)| (Val::str(n.clone()), k.get(i, dicts, depth + 1)))
                        .collect(),
                ),
                Ty::Union(dense, ids) => {
                    let id = i32::from(*self.bufs.first()?.get(i)? as i8);
                    let k =
                        if ids.is_empty() { usize::try_from(id).ok()? } else { ids.iter().position(|x| *x == id)? };
                    let at = if *dense { usize::try_from(self.int(1, i, 4, true)?).ok()? } else { i };
                    self.kids.get(k)?.get(at, dicts, depth + 1)
                }
                Ty::Other(_) => return None,
            })
        })()
        .unwrap_or_else(lost)
    }
}

/// The field a dictionary's values belong to, wherever it is nested.
fn dict_field(fields: &[Field], id: i64, depth: usize) -> Option<&Field> {
    if depth > 64 {
        return None;
    }
    fields
        .iter()
        .find_map(|f| if f.dict.is_some_and(|d| d.0 == id) { Some(f) } else { dict_field(&f.children, id, depth + 1) })
}

/// The file as its rows.
fn table(input: &Input) -> Result<View, String> {
    if input.head.starts_with(b"FEA1") {
        return feather1(input);
    }
    let file = input.head.starts_with(b"ARROW1\0\0");
    let mut at: u64 = if file { 8 } else { 0 };
    let mut fields: Vec<Field> = Vec::new();
    let mut dicts = Dicts::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut total, mut batches, mut whole, mut schema) = (0u64, 0usize, true, false);
    let mut trouble: Option<String> = None;
    let mut codec: Option<&str> = None;
    loop {
        let Some(h) = input.at(at, 8) else {
            whole = at >= input.size && !file;
            break;
        };
        let mut len = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
        at += 4;
        if len == u32::MAX {
            len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
            at += 4;
        }
        if len == 0 {
            break;
        }
        let Some(msg) = input.at(at, len as usize).and_then(Table::root) else {
            whole = false;
            break;
        };
        let body_at = at + u64::from(len);
        let body_len = u64::try_from(msg.i64(3).unwrap_or(0)).unwrap_or(0);
        at = body_at.saturating_add(body_len);
        match msg.u8(1) {
            Some(1) => {
                let s = msg.table(2).ok_or("a schema message without its schema")?;
                fields = match s.vec(1) {
                    Some(v) => v
                        .tables()
                        .take(100_000)
                        .map(|f| field(f, 0))
                        .collect::<Option<_>>()
                        .ok_or("a schema that cannot be read")?,
                    None => Vec::new(),
                };
                if s.i16(0) == Some(1) {
                    return Err("a big-endian Arrow file: not read".to_string());
                }
                schema = true;
            }
            Some(2) if schema => {
                let Some(body) = input.at(body_at, body_len as usize) else {
                    whole = false;
                    break;
                };
                let d = msg.table(2);
                let id = d.and_then(|d| d.i64(0)).unwrap_or(0);
                let read = d.and_then(|d| d.table(1)).and_then(|b| Batch::of(b, body)).zip(dict_field(&fields, id, 0));
                match read {
                    Some((mut batch, f)) => {
                        let values = Field { dict: None, ..f.clone() };
                        match batch.array(&values, 0) {
                            Ok(a) if d.and_then(|d| d.bool(2)) == Some(true) && dicts.contains_key(&id) => {
                                let _ = a;
                                trouble.get_or_insert(
                                    "a dictionary grows as the file goes on: later values of it show as ?".to_string(),
                                );
                            }
                            Ok(a) => {
                                dicts.insert(id, a);
                            }
                            Err(why) => {
                                trouble.get_or_insert(format!("a dictionary: {why}"));
                            }
                        }
                    }
                    None => {
                        trouble.get_or_insert("a dictionary no column uses".to_string());
                    }
                }
            }
            Some(3) if schema => {
                let Some(batch) = msg.table(2) else { continue };
                let n = u64::try_from(batch.i64(0).unwrap_or(0)).unwrap_or(0);
                total = total.saturating_add(n);
                batches += 1;
                if let Some(c) = batch.table(3) {
                    codec = Some(if c.u8(0).unwrap_or(0) == 1 { "zstd" } else { "lz4" });
                }
                if rows.len() >= ROW_CAP || trouble.is_some() {
                    continue;
                }
                let Some(body) = input.at(body_at, body_len as usize) else {
                    trouble = Some(
                        if input.whole() {
                            "a batch is cut short"
                        } else {
                            "a batch lies past what is read of the file"
                        }
                        .to_string(),
                    );
                    continue;
                };
                let arrays = Batch::of(batch, body)
                    .ok_or_else(|| "a batch without its buffers".to_string())
                    .and_then(|mut b| fields.iter().map(|f| b.array(f, 0)).collect::<Result<Vec<_>, _>>());
                match arrays {
                    Ok(arrays) => {
                        let take = (n as usize).min(ROW_CAP - rows.len());
                        for i in 0..take {
                            rows.push(arrays.iter().map(|a| lake::cell(&a.get(i, &dicts, 0))).collect());
                        }
                    }
                    Err(why) => trouble = Some(format!("batch {batches}: {why}")),
                }
            }
            Some(1..=5) => {}
            _ => {
                whole = false;
                break;
            }
        }
    }
    if !schema {
        return Err("no Arrow schema".to_string());
    }
    let names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
    let types: Vec<String> = fields.iter().take(64).map(|f| format!("{}: {}", f.name, type_name(f, 0))).collect();
    let shown = rows.len();
    let sure = whole && input.whole();
    let mut view = View::table(names, rows, usize::try_from(total).unwrap_or(usize::MAX))
        .summary(format!(
            "{total} rows{}, {}",
            if sure { "" } else { " at least" },
            util::counted(fields.len(), "column", "columns")
        ))
        .meta("layout", if file { "file (Feather 2)" } else { "stream" })
        .meta("batches", batches.to_string())
        .meta("compression", codec.unwrap_or("none"))
        .meta("schema", format!("{}{}", types.join(", "), if fields.len() > 64 { ", …" } else { "" }));
    if let Some(why) = trouble {
        view = view.note(format!("{why}; {shown} rows were read before it"));
    }
    if !whole && input.whole() {
        view = view.note("the file ends inside a message: it is cut or still being written");
    }
    if let Some(note) = input.cut_note() {
        view = view.note(note);
    }
    Ok(view)
}

/// Feather version 1: one array a column, described by the footer.
fn feather1(input: &Input) -> Result<View, String> {
    let end = input.end(8).filter(|e| &e[4..] == b"FEA1").ok_or("no Feather footer: the file is cut")?;
    let len = u32::from_le_bytes([end[0], end[1], end[2], end[3]]) as usize;
    let foot = input.end(len.saturating_add(8)).ok_or("a footer longer than what is read of the file")?;
    let meta = Table::root(&foot[..len]).ok_or("a footer that cannot be read")?;
    let total = usize::try_from(meta.i64(1).unwrap_or(0)).unwrap_or(0);
    let pad = |n: usize| n.div_ceil(8) * 8;
    // An array the footer describes, as its buffers.
    let array = |p: Table, len_hint: Option<usize>| -> Result<Arr, String> {
        let cut = || "a column lies past what is read of the file".to_string();
        let code = p.i8(0).unwrap_or(0);
        let at = u64::try_from(p.i64(2).unwrap_or(0)).map_err(|_| cut())?;
        let len = usize::try_from(p.i64(3).unwrap_or(0)).map_err(|_| cut())?;
        let len = len_hint.map_or(len, |h| h.min(len));
        let bytes = usize::try_from(p.i64(5).unwrap_or(0)).map_err(|_| cut())?;
        let all = input.at(at, bytes).ok_or_else(cut)?;
        let full = usize::try_from(p.i64(3).unwrap_or(0)).unwrap_or(0);
        let mut pos = 0usize;
        let valid = if p.i64(4).unwrap_or(0) > 0 {
            let n = pad(full.div_ceil(8));
            let v = all.get(..n).ok_or_else(cut)?;
            pos = n;
            Some(Cow::Borrowed(v))
        } else {
            None
        };
        let ty = match code {
            0 => Ty::Bool,
            1..=4 => Ty::Int(8 << (code - 1), true),
            5..=8 => Ty::Int(8 << (code - 5), false),
            9 => Ty::Float(1),
            10 => Ty::Float(2),
            11 => Ty::Utf8,
            12 => Ty::Binary,
            17 => Ty::LargeUtf8,
            18 => Ty::LargeBinary,
            other => return Err(format!("a column of type {other}")),
        };
        let mut bufs = Vec::new();
        if matches!(ty, Ty::Utf8 | Ty::Binary | Ty::LargeUtf8 | Ty::LargeBinary) {
            let w = if matches!(ty, Ty::LargeUtf8 | Ty::LargeBinary) { 8 } else { 4 };
            let n = pad(full.checked_add(1).and_then(|n| n.checked_mul(w)).ok_or_else(cut)?);
            bufs.push(Cow::Borrowed(all.get(pos..pos.checked_add(n).ok_or_else(cut)?).ok_or_else(cut)?));
            pos += n;
        }
        bufs.push(Cow::Borrowed(all.get(pos..).ok_or_else(cut)?));
        Ok(Arr { ty, len, valid, bufs, kids: Vec::new(), names: Vec::new(), dict: None })
    };
    let mut names = Vec::new();
    let mut arrays = Vec::new();
    let mut types = Vec::new();
    let mut dicts = Dicts::new();
    let mut trouble = Vec::new();
    for (k, col) in
        meta.vec(2).map(|v| v.tables().take(100_000).collect::<Vec<_>>()).unwrap_or_default().into_iter().enumerate()
    {
        let name = col.str(0).unwrap_or_default();
        let made = col.table(1).ok_or_else(|| "no values".to_string()).and_then(|p| array(p, None));
        let mut a = match made {
            Ok(a) => a,
            Err(why) => {
                if trouble.len() < 6 {
                    trouble.push(format!("column {name}: {why}"));
                }
                Arr {
                    ty: Ty::Null,
                    len: total,
                    valid: None,
                    bufs: Vec::new(),
                    kids: Vec::new(),
                    names: Vec::new(),
                    dict: None,
                }
            }
        };
        let extra = col.table(3);
        match (col.u8(2).unwrap_or(0), extra) {
            (1, Some(m)) => {
                if let (Ty::Int(bits, signed), Some(Ok(levels))) = (a.ty.clone(), m.table(0).map(|p| array(p, None))) {
                    a.dict = Some((k as i64, bits, signed));
                    a.ty = levels.ty.clone();
                    dicts.insert(k as i64, levels);
                }
            }
            (2, Some(m)) => {
                a.ty = Ty::Stamp(per(i16::from(m.i8(0).unwrap_or(0))), m.str(1).is_some_and(|z| !z.is_empty()))
            }
            (3, _) => a.ty = Ty::Date(true),
            (4, Some(m)) => a.ty = Ty::Time(per(i16::from(m.i8(0).unwrap_or(0))), true),
            _ => {}
        }
        let f = Field { name: name.clone(), ty: a.ty.clone(), children: Vec::new(), dict: a.dict };
        types.push(format!("{name}: {}", type_name(&f, 0)));
        names.push(name);
        arrays.push(a);
    }
    let rows: Vec<Vec<String>> =
        (0..total.min(ROW_CAP)).map(|i| arrays.iter().map(|a| lake::cell(&a.get(i, &dicts, 0))).collect()).collect();
    let mut view = View::table(names, rows, total)
        .summary(format!("{total} rows, {}", util::counted(arrays.len(), "column", "columns")))
        .meta("layout", "Feather 1")
        .meta(
            "schema",
            format!(
                "{}{}",
                types.iter().take(64).cloned().collect::<Vec<_>>().join(", "),
                if types.len() > 64 { ", …" } else { "" }
            ),
        );
    for why in trouble {
        view = view.note(format!("{why}; its cells are left empty"));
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

    /// Written by pyarrow.
    const STREAM: &[u8] = &[
        255, 255, 255, 255, 0, 1, 0, 0, 16, 0, 0, 0, 0, 0, 10, 0, 12, 0, 6, 0, 5, 0, 8, 0, 10, 0, 0, 0, 0, 1, 4, 0, 12,
        0, 0, 0, 8, 0, 8, 0, 0, 0, 4, 0, 8, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 156, 0, 0, 0, 92, 0, 0, 0, 4, 0, 0, 0,
        128, 255, 255, 255, 0, 0, 1, 12, 20, 0, 0, 0, 28, 0, 0, 0, 4, 0, 0, 0, 1, 0, 0, 0, 20, 0, 0, 0, 4, 0, 0, 0,
        116, 97, 103, 115, 0, 0, 0, 0, 176, 255, 255, 255, 172, 255, 255, 255, 0, 0, 1, 5, 16, 0, 0, 0, 24, 0, 0, 0, 4,
        0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 105, 116, 101, 109, 0, 0, 0, 0, 216, 255, 255, 255, 212, 255, 255, 255, 0, 0,
        1, 5, 16, 0, 0, 0, 28, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 110, 97, 109, 101, 0, 0, 0, 0, 4, 0, 4, 0,
        4, 0, 0, 0, 16, 0, 20, 0, 8, 0, 6, 0, 7, 0, 12, 0, 0, 0, 16, 0, 16, 0, 0, 0, 0, 0, 1, 2, 16, 0, 0, 0, 28, 0, 0,
        0, 4, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 105, 100, 0, 0, 8, 0, 12, 0, 8, 0, 7, 0, 8, 0, 0, 0, 0, 0, 0, 1, 32, 0,
        0, 0, 255, 255, 255, 255, 56, 1, 0, 0, 20, 0, 0, 0, 0, 0, 0, 0, 12, 0, 22, 0, 6, 0, 5, 0, 8, 0, 12, 0, 12, 0,
        0, 0, 0, 3, 4, 0, 24, 0, 0, 0, 104, 0, 0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 24, 0, 12, 0, 4, 0, 8, 0, 10, 0, 0, 0,
        188, 0, 0, 0, 16, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
        0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 12, 0, 0, 0, 0, 0, 0, 0, 24, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
        32, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 0, 0, 0, 0, 48, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0, 56, 0, 0, 0,
        0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 0, 0, 0, 0, 80, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 80, 0, 0, 0, 0, 0, 0, 0, 12, 0, 0, 0, 0, 0, 0, 0, 96, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1,
        0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 5, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 253, 255, 255, 255, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 3, 0, 0, 0, 6, 0, 0, 0, 6, 0, 0, 0, 97, 110, 110, 197, 190, 111, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 97, 98, 0, 0, 0,
        0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0,
    ];

    /// Written by pyarrow.
    const FILE: &[u8] = &[
        65, 82, 82, 79, 87, 49, 0, 0, 255, 255, 255, 255, 0, 1, 0, 0, 16, 0, 0, 0, 0, 0, 10, 0, 12, 0, 6, 0, 5, 0, 8,
        0, 10, 0, 0, 0, 0, 1, 4, 0, 12, 0, 0, 0, 8, 0, 8, 0, 0, 0, 4, 0, 8, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 156, 0, 0,
        0, 92, 0, 0, 0, 4, 0, 0, 0, 128, 255, 255, 255, 0, 0, 1, 12, 20, 0, 0, 0, 28, 0, 0, 0, 4, 0, 0, 0, 1, 0, 0, 0,
        20, 0, 0, 0, 4, 0, 0, 0, 116, 97, 103, 115, 0, 0, 0, 0, 176, 255, 255, 255, 172, 255, 255, 255, 0, 0, 1, 5, 16,
        0, 0, 0, 24, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 105, 116, 101, 109, 0, 0, 0, 0, 216, 255, 255, 255,
        212, 255, 255, 255, 0, 0, 1, 5, 16, 0, 0, 0, 28, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 110, 97, 109,
        101, 0, 0, 0, 0, 4, 0, 4, 0, 4, 0, 0, 0, 16, 0, 20, 0, 8, 0, 6, 0, 7, 0, 12, 0, 0, 0, 16, 0, 16, 0, 0, 0, 0, 0,
        1, 2, 16, 0, 0, 0, 28, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 105, 100, 0, 0, 8, 0, 12, 0, 8, 0, 7, 0, 8,
        0, 0, 0, 0, 0, 0, 1, 32, 0, 0, 0, 255, 255, 255, 255, 56, 1, 0, 0, 20, 0, 0, 0, 0, 0, 0, 0, 12, 0, 22, 0, 6, 0,
        5, 0, 8, 0, 12, 0, 12, 0, 0, 0, 0, 3, 4, 0, 24, 0, 0, 0, 104, 0, 0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 24, 0, 12, 0,
        4, 0, 8, 0, 10, 0, 0, 0, 188, 0, 0, 0, 16, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 12, 0, 0, 0, 0, 0, 0, 0, 24, 0, 0, 0, 0, 0, 0,
        0, 1, 0, 0, 0, 0, 0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 0, 0, 0, 0, 48, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0,
        0, 0, 0, 0, 0, 56, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 0, 0, 0,
        0, 80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 80, 0, 0, 0, 0, 0, 0, 0, 12, 0, 0, 0, 0, 0, 0, 0, 96, 0, 0,
        0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
        3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 253, 255, 255, 255, 0, 0, 0,
        0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 6, 0, 0, 0, 6, 0, 0, 0, 97, 110, 110, 197, 190, 111, 0, 0,
        3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0,
        0, 0, 0, 97, 98, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0, 16, 0, 0, 0, 12, 0, 20, 0, 6, 0, 8, 0, 12,
        0, 16, 0, 12, 0, 0, 0, 0, 0, 4, 0, 52, 0, 0, 0, 36, 0, 0, 0, 4, 0, 0, 0, 1, 0, 0, 0, 16, 1, 0, 0, 0, 0, 0, 0,
        64, 1, 0, 0, 0, 0, 0, 0, 104, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 8, 0, 0, 0, 4, 0, 8, 0, 0, 0, 4, 0, 0, 0,
        3, 0, 0, 0, 156, 0, 0, 0, 92, 0, 0, 0, 4, 0, 0, 0, 128, 255, 255, 255, 0, 0, 1, 12, 20, 0, 0, 0, 28, 0, 0, 0,
        4, 0, 0, 0, 1, 0, 0, 0, 20, 0, 0, 0, 4, 0, 0, 0, 116, 97, 103, 115, 0, 0, 0, 0, 176, 255, 255, 255, 172, 255,
        255, 255, 0, 0, 1, 5, 16, 0, 0, 0, 24, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 105, 116, 101, 109, 0, 0,
        0, 0, 216, 255, 255, 255, 212, 255, 255, 255, 0, 0, 1, 5, 16, 0, 0, 0, 28, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 4,
        0, 0, 0, 110, 97, 109, 101, 0, 0, 0, 0, 4, 0, 4, 0, 4, 0, 0, 0, 16, 0, 20, 0, 8, 0, 6, 0, 7, 0, 12, 0, 0, 0,
        16, 0, 16, 0, 0, 0, 0, 0, 1, 2, 16, 0, 0, 0, 28, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 105, 100, 0, 0,
        8, 0, 12, 0, 8, 0, 7, 0, 8, 0, 0, 0, 0, 0, 0, 1, 32, 0, 0, 0, 40, 1, 0, 0, 65, 82, 82, 79, 87, 49,
    ];

    /// Written by pyarrow.
    const FEATHER1: &[u8] = &[
        70, 69, 65, 49, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0, 97,
        110, 110, 197, 190, 111, 0, 0, 20, 0, 0, 0, 0, 0, 0, 0, 12, 0, 24, 0, 0, 0, 12, 0, 4, 0, 8, 0, 12, 0, 0, 0, 20,
        0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 100, 0, 0, 0, 4, 0, 0, 0, 172, 255, 255,
        255, 8, 0, 0, 0, 32, 0, 0, 0, 4, 0, 0, 0, 110, 97, 109, 101, 0, 0, 0, 0, 16, 0, 44, 0, 7, 0, 0, 0, 8, 0, 16, 0,
        24, 0, 32, 0, 16, 0, 0, 0, 0, 0, 0, 17, 32, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0,
        0, 48, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 12, 0, 4, 0, 8, 0, 8, 0, 0, 0, 8, 0, 0, 0, 28, 0, 0, 0, 2, 0, 0,
        0, 105, 100, 0, 0, 16, 0, 32, 0, 7, 0, 0, 0, 8, 0, 16, 0, 0, 0, 24, 0, 16, 0, 0, 0, 0, 0, 0, 4, 8, 0, 0, 0, 0,
        0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 24, 0, 0, 0, 0, 0, 0, 0, 216, 0, 0, 0, 70, 69, 65, 49,
    ];

    fn rows(b: &[u8]) -> (Vec<String>, Vec<Vec<String>>) {
        match table(&Input::of("x.arrow", b)).unwrap().body {
            Body::Table { columns, rows, .. } => (columns, rows),
            _ => panic!("not a table"),
        }
    }

    #[test]
    fn a_stream_and_a_file_are_their_rows() {
        for (b, layout) in [(STREAM, "stream"), (FILE, "file (Feather 2)")] {
            assert_eq!(crate::detect::detect_name(b, "x.dat").format.id, "arrow");
            let v = table(&Input::of("x.arrow", b)).unwrap();
            assert_eq!(v.summary, "3 rows, 3 columns");
            assert!(v.meta.contains(&("layout".to_string(), layout.to_string())));
            assert!(
                v.meta.contains(&("schema".to_string(), "id: int32, name: string, tags: list<string>".to_string())),
                "{:?}",
                v.meta
            );
            assert!(v.notes.is_empty(), "{:?}", v.notes);
            let (columns, rows) = rows(b);
            assert_eq!(columns, ["id", "name", "tags"]);
            assert_eq!(rows, [["1", "ann", r#"["a","b"]"#], ["", "žo", "[]"], ["-3", "", ""]]);
        }
    }

    #[test]
    fn feather_1_is_its_rows() {
        assert_eq!(crate::detect::detect_name(FEATHER1, "x.feather").format.id, "arrow");
        let (columns, rows) = rows(FEATHER1);
        assert_eq!(columns, ["id", "name"]);
        assert_eq!(rows, [["1", "ann"], ["2", "žo"], ["3", ""]]);
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        for b in [STREAM, FILE, FEATHER1] {
            for end in 0..b.len() {
                let _ = table(&Input::of("x.arrow", &b[..end]));
                let _ = magic(&b[..end]);
            }
            for at in 0..b.len() {
                for v in [0xff, 0x7f, 0x00] {
                    let mut m = b.to_vec();
                    m[at] = v;
                    let _ = table(&Input::of("x.arrow", &m));
                }
            }
        }
        let cut = table(&Input::of("x.arrow", &STREAM[..STREAM.len() - 40])).unwrap();
        assert!(cut.notes.iter().any(|n| n.contains("cut")), "{:?}", cut.notes);
    }
}
