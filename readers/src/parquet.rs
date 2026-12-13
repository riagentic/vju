//! Parquet: a file's rows as a table, read from its column chunks by
//! the footer's schema. Pages are decoded in every encoding the format
//! has (plain, dictionary, run-length, the delta family, byte stream
//! split) under snappy, gzip, zstd, brotli and LZ4; a nested column is
//! one column per leaf, a list its values. A file whose rows are out of
//! reach is its columns with the footer's statistics. The footer is
//! Thrift: it is read by a decoder of its own, every length checked.

use crate::dkit::{Answer, Input, ROW_CAP, Rd, Val, View, float, float32, zigzag};
use crate::lake;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["parquet"];

/// The most values of one repeated column that are read for the rows shown.
const VALUE_CAP: usize = 400_000;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    (id == "parquet").then(|| table(input))
}

/// A Thrift value, as the compact protocol writes it.
#[derive(Debug)]
pub enum T<'a> {
    Bool(bool),
    Int(i64),
    Double(f64),
    Bin(&'a [u8]),
    List(Vec<T<'a>>),
    Struct(Vec<(i16, T<'a>)>),
}

/// A reader of Thrift's compact protocol.
pub struct Thrift<'a> {
    pub r: Rd<'a>,
    /// Values still allowed.
    budget: usize,
}

impl<'a> Thrift<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { r: Rd::new(b), budget: 8_000_000 }
    }

    fn value(&mut self, ty: u8, depth: usize) -> Option<T<'a>> {
        if depth > 64 {
            return None;
        }
        self.budget = self.budget.checked_sub(1)?;
        Some(match ty {
            1 => T::Bool(true),
            2 => T::Bool(false),
            3 => T::Int(i64::from(self.r.u8()? as i8)),
            4..=6 => T::Int(zigzag(self.r.varint()?)),
            7 => T::Double(self.r.lef64()?),
            8 => {
                let n = usize::try_from(self.r.varint()?).ok()?;
                T::Bin(self.r.take(n)?)
            }
            9 | 10 => {
                let head = self.r.u8()?;
                let (mut n, each) = (u64::from(head >> 4), head & 15);
                if n == 15 {
                    n = self.r.varint()?;
                }
                if n > self.r.left() as u64 {
                    return None;
                }
                let mut items = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    items.push(if each <= 2 { T::Bool(self.r.u8()? == 1) } else { self.value(each, depth + 1)? });
                }
                T::List(items)
            }
            11 => {
                let n = self.r.varint()?;
                if n == 0 {
                    return Some(T::List(Vec::new()));
                }
                let kinds = self.r.u8()?;
                if n > self.r.left() as u64 {
                    return None;
                }
                let mut items = Vec::new();
                for _ in 0..n {
                    let k = self.value(kinds >> 4, depth + 1)?;
                    let v = self.value(kinds & 15, depth + 1)?;
                    items.push(T::Struct(vec![(1, k), (2, v)]));
                }
                T::List(items)
            }
            12 => self.structure(depth + 1)?,
            _ => return None,
        })
    }

    /// A struct: its fields to the stop byte.
    pub fn structure(&mut self, depth: usize) -> Option<T<'a>> {
        let (mut fields, mut last) = (Vec::new(), 0i16);
        loop {
            let head = self.r.u8()?;
            if head == 0 {
                return Some(T::Struct(fields));
            }
            let id = match head >> 4 {
                0 => zigzag(self.r.varint()?) as i16,
                delta => last.wrapping_add(i16::from(delta)),
            };
            last = id;
            fields.push((id, self.value(head & 15, depth)?));
        }
    }
}

impl<'a> T<'a> {
    /// The field `id` of a struct.
    pub fn f(&self, id: i16) -> Option<&T<'a>> {
        match self {
            T::Struct(fields) => fields.iter().find(|f| f.0 == id).map(|f| &f.1),
            _ => None,
        }
    }

    pub fn int(&self, id: i16) -> Option<i64> {
        match self.f(id)? {
            T::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn bin(&self, id: i16) -> Option<&'a [u8]> {
        match self.f(id)? {
            T::Bin(b) => Some(b),
            _ => None,
        }
    }

    pub fn str(&self, id: i16) -> Option<String> {
        self.bin(id).map(|b| String::from_utf8_lossy(b).into_owned())
    }

    pub fn list(&self, id: i16) -> &[T<'a>] {
        match self.f(id) {
            Some(T::List(items)) => items,
            _ => &[],
        }
    }
}

/// How a column's stored values are read.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Plain,
    Text,
    /// A decimal of so many places.
    Decimal(usize),
    Date,
    /// A time of day, counted in so many parts of a second.
    Time(i64),
    /// A moment so counted; `true` when it is UTC.
    Stamp(i64, bool),
    /// An integer of so many bits, signed or not.
    Int(u8, bool),
    Uuid,
    Half,
}

/// A leaf of the schema: one column of the file.
#[derive(Debug)]
struct Leaf {
    name: String,
    physical: i64,
    /// A fixed-length value's bytes.
    len: usize,
    kind: Kind,
    /// The definition level of a present value, the repetition level of
    /// the deepest list, and the definition level from which the deepest
    /// list has an entry.
    max_def: u32,
    max_rep: u32,
    rep_def: u32,
}

/// The reading of a schema element's annotations.
fn kind(e: &T) -> Kind {
    let unit = |t: &T| match t.f(2) {
        Some(u) if u.f(1).is_some() => 1_000,
        Some(u) if u.f(2).is_some() => 1_000_000,
        _ => 1_000_000_000,
    };
    let utc = |t: &T| matches!(t.f(1), Some(T::Bool(true)));
    let scale = |n: Option<i64>| n.and_then(|n| usize::try_from(n).ok()).filter(|n| *n <= 400).unwrap_or(0);
    if let Some(T::Struct(fields)) = e.f(10)
        && let Some((id, inner)) = fields.first()
    {
        match id {
            1 | 4 | 12 => return Kind::Text,
            5 => return Kind::Decimal(scale(inner.int(1))),
            6 => return Kind::Date,
            7 => return Kind::Time(unit(inner)),
            8 => return Kind::Stamp(unit(inner), utc(inner)),
            10 => {
                let bits = inner.int(1).and_then(|b| u8::try_from(b).ok()).unwrap_or(64);
                return Kind::Int(bits, !matches!(inner.f(2), Some(T::Bool(false))));
            }
            14 => return Kind::Uuid,
            15 => return Kind::Half,
            _ => {}
        }
    }
    match e.int(6) {
        Some(0 | 4 | 19) => Kind::Text,
        Some(5) => Kind::Decimal(scale(e.int(7))),
        Some(6) => Kind::Date,
        Some(7) => Kind::Time(1_000),
        Some(8) => Kind::Time(1_000_000),
        Some(9) => Kind::Stamp(1_000, true),
        Some(10) => Kind::Stamp(1_000_000, true),
        Some(c @ 11..=14) => Kind::Int(8 << (c - 11), false),
        Some(c @ 15..=18) => Kind::Int(8 << (c - 15), true),
        _ => Kind::Plain,
    }
}

/// The schema's leaves, in the order their column chunks are stored.
fn leaves(schema: &[T]) -> Option<Vec<Leaf>> {
    // Each frame: children still to read, the path's length, and the
    // levels reached.
    let mut out = Vec::new();
    let mut path: Vec<String> = Vec::new();
    let mut stack: Vec<(i64, u32, u32, u32)> = Vec::new();
    let root = schema.first()?;
    stack.push((root.int(5).unwrap_or(0), 0, 0, 0));
    for e in schema.iter().skip(1) {
        while let Some(top) = stack.last() {
            if top.0 > 0 {
                break;
            }
            stack.pop();
            path.pop();
        }
        let top = stack.last_mut()?;
        top.0 -= 1;
        let (mut def, mut rep, mut rep_def) = (top.1, top.2, top.3);
        match e.int(3) {
            Some(1) => def += 1,
            Some(2) => {
                def += 1;
                rep += 1;
                rep_def = def;
            }
            _ => {}
        }
        let name = e.str(4).unwrap_or_default();
        match e.int(5) {
            Some(n) if n > 0 => {
                if stack.len() > 64 {
                    return None;
                }
                path.push(name);
                stack.push((n, def, rep, rep_def));
            }
            _ => {
                let full = path.iter().map(String::as_str).chain([name.as_str()]).collect::<Vec<_>>().join(".");
                out.push(Leaf {
                    name: tidy(&full),
                    physical: e.int(1).unwrap_or(-1),
                    len: e.int(2).and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
                    kind: kind(e),
                    max_def: def,
                    max_rep: rep,
                    rep_def,
                });
            }
        }
    }
    Some(out)
}

/// A leaf's path without the layers a list or a map adds.
fn tidy(path: &str) -> String {
    let mut s = path.to_string();
    for wrap in [".list.element", ".list.item", ".bag.array_element", ".list.array"] {
        s = s.replace(wrap, "");
    }
    s.replace(".key_value.", ".").replace(".map.", ".")
}

impl Leaf {
    /// The column's type as a person names it.
    fn type_name(&self) -> String {
        let base = match (self.kind, self.physical) {
            (Kind::Text, _) => "string".to_string(),
            (Kind::Decimal(s), _) => format!("decimal({s})"),
            (Kind::Date, _) => "date".to_string(),
            (Kind::Time(_), _) => "time".to_string(),
            (Kind::Stamp(per, utc), _) => {
                let unit = match per {
                    1_000 => "ms",
                    1_000_000 => "us",
                    _ => "ns",
                };
                format!("timestamp[{unit}{}]", if utc { ", UTC" } else { "" })
            }
            (Kind::Uuid, _) => "uuid".to_string(),
            (Kind::Half, _) => "float16".to_string(),
            (Kind::Int(bits, signed), _) => format!("{}int{bits}", if signed { "" } else { "u" }),
            (Kind::Plain, 0) => "boolean".to_string(),
            (Kind::Plain, 1) => "int32".to_string(),
            (Kind::Plain, 2) => "int64".to_string(),
            (Kind::Plain, 3) => "int96 timestamp".to_string(),
            (Kind::Plain, 4) => "float".to_string(),
            (Kind::Plain, 5) => "double".to_string(),
            (Kind::Plain, 6) => "binary".to_string(),
            (Kind::Plain, 7) => format!("fixed({})", self.len),
            _ => "?".to_string(),
        };
        let base = (0..self.max_rep).fold(base, |b, _| format!("list<{b}>"));
        if self.max_def > self.max_rep { format!("{base}?") } else { base }
    }

    /// An integer the column stores, as the value it stands for.
    fn int(&self, v: i64) -> Val {
        match self.kind {
            Kind::Date => Val::Raw(lake::day(v)),
            Kind::Time(per) => Val::Raw(lake::time(v, per)),
            Kind::Stamp(per, utc) => Val::Raw(lake::stamp(v, per, utc)),
            Kind::Decimal(scale) => Val::Raw(lake::scaled(&v.to_string(), scale)),
            Kind::Int(_, false) if self.physical == 1 => Val::Int(i128::from(v as u32)),
            Kind::Int(_, false) => Val::Int(i128::from(v as u64)),
            _ => Val::Int(i128::from(v)),
        }
    }

    /// Bytes the column stores, as the value they stand for.
    fn bytes(&self, b: &[u8]) -> Val {
        match self.kind {
            Kind::Text => Val::Str(String::from_utf8_lossy(b).into_owned()),
            Kind::Decimal(scale) => Val::Raw(lake::decimal(b, true, scale)),
            Kind::Uuid if b.len() == 16 => Val::Raw(crate::serial::uuid(b)),
            Kind::Half if b.len() == 2 => Val::Raw(float(crate::serial::half(u16::from_le_bytes([b[0], b[1]])))),
            _ => match std::str::from_utf8(b) {
                // Many writers leave text unmarked.
                Ok(s)
                    if self.physical == 6 && !s.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) =>
                {
                    Val::Str(s.to_string())
                }
                _ => Val::Bytes(b.to_vec()),
            },
        }
    }

    /// At most `count` plain-encoded values.
    fn plain(&self, data: &[u8], count: usize) -> Result<Vec<Val>, String> {
        let cut = || "a page's values are cut".to_string();
        let mut r = Rd::new(data);
        let mut out = Vec::with_capacity(count.min(1 << 16));
        for i in 0..count {
            out.push(match self.physical {
                0 => Val::Bool(data.get(i / 8).ok_or_else(cut)? >> (i % 8) & 1 == 1),
                1 => self.int(i64::from(r.le32().ok_or_else(cut)? as i32)),
                2 => self.int(r.le64().ok_or_else(cut)? as i64),
                3 => {
                    let nanos = i128::from(r.le64().ok_or_else(cut)?);
                    let day = i128::from(r.le32().ok_or_else(cut)?) - 2_440_588;
                    let at = day * 86_400_000_000_000 + nanos;
                    // Nanoseconds while they fit, else microseconds.
                    Val::Raw(match i64::try_from(at) {
                        Ok(at) => lake::stamp(at, 1_000_000_000, false),
                        Err(_) => lake::stamp(i64::try_from(at / 1000).unwrap_or(i64::MAX), 1_000_000, false),
                    })
                }
                4 => Val::Raw(float32(r.lef32().ok_or_else(cut)?)),
                5 => Val::Float(r.lef64().ok_or_else(cut)?),
                6 => {
                    let n = r.le32().ok_or_else(cut)? as usize;
                    self.bytes(r.take(n).ok_or_else(cut)?)
                }
                7 => self.bytes(r.take(self.len).ok_or_else(cut)?),
                other => return Err(format!("a column of unknown physical type {other}")),
            });
        }
        Ok(out)
    }

    /// The width of a fixed-size value, when the type has one.
    fn width(&self) -> Option<usize> {
        match self.physical {
            1 | 4 => Some(4),
            2 | 5 => Some(8),
            7 if self.len > 0 => Some(self.len),
            _ => None,
        }
    }
}

/// `width` bits at bit `at` of `b` (least significant first).
fn bits(b: &[u8], at: usize, width: u32) -> u64 {
    let mut v = 0u128;
    let first = at / 8;
    for (i, byte) in b.iter().skip(first).take(9).enumerate() {
        v |= u128::from(*byte) << (8 * i);
    }
    let v = v >> (at % 8);
    if width >= 64 { v as u64 } else { (v as u64) & ((1u64 << width) - 1) }
}

/// At most `count` values of the run-length and bit-packing hybrid.
fn hybrid(data: &[u8], width: u32, count: usize) -> Result<Vec<u32>, String> {
    if width > 32 {
        return Err(format!("levels of {width} bits"));
    }
    let mut r = Rd::new(data);
    let mut out = Vec::with_capacity(count.min(1 << 16));
    while out.len() < count {
        let Some(head) = r.varint() else { break };
        let left = count - out.len();
        if head & 1 == 0 {
            let n = usize::try_from(head >> 1).unwrap_or(usize::MAX).min(left);
            let v = r.uint(width.div_ceil(8) as usize, false).ok_or("a run is cut")? as u32;
            out.extend(std::iter::repeat_n(v, n));
        } else {
            let n = usize::try_from(head >> 1).ok().and_then(|g| g.checked_mul(8)).ok_or("a run too long")?;
            let size = (n.saturating_mul(width as usize)).div_ceil(8).min(r.left());
            let packed = r.take(size).unwrap_or(&[]);
            let have = if width == 0 { n } else { (packed.len() * 8 / width as usize).min(n) };
            for i in 0..have.min(left) {
                out.push(bits(packed, i * width as usize, width) as u32);
            }
            if have < n.min(left) {
                break;
            }
        }
    }
    if out.len() < count {
        if width == 0 {
            out.resize(count, 0);
        } else {
            return Err("a page's levels or indexes are cut".to_string());
        }
    }
    Ok(out)
}

/// A delta-packed run of integers: at most `keep` of them are kept, all
/// are read (what follows them starts where they end). The true count is
/// returned beside them.
fn delta(r: &mut Rd, keep: usize) -> Result<(Vec<i64>, usize), String> {
    let cut = || "delta-packed values are cut".to_string();
    let block = usize::try_from(r.varint().ok_or_else(cut)?).map_err(|_| cut())?;
    let minis = usize::try_from(r.varint().ok_or_else(cut)?).map_err(|_| cut())?;
    let total = usize::try_from(r.varint().ok_or_else(cut)?).map_err(|_| cut())?;
    let mut prev = zigzag(r.varint().ok_or_else(cut)?);
    if minis == 0 || block == 0 || block % minis != 0 || block > 1 << 24 {
        return Err("delta-packed values with a block size that makes no sense".to_string());
    }
    let per = block / minis;
    let mut out = Vec::with_capacity(keep.min(total).min(1 << 16));
    if total > 0 && keep > 0 {
        out.push(prev);
    }
    let mut left = total.saturating_sub(1);
    while left > 0 {
        let min = zigzag(r.varint().ok_or_else(cut)?);
        let widths = r.take(minis).ok_or_else(cut)?;
        for w in widths {
            if left == 0 {
                break;
            }
            let w = u32::from(*w);
            if w > 64 {
                return Err("delta-packed values wider than 64 bits".to_string());
            }
            let n = per.min(left);
            if w == 0 && out.len() >= keep {
                // Nothing stored and nothing kept: the run is skipped whole.
                prev = prev.wrapping_add(min.wrapping_mul(n as i64));
                left -= n;
                continue;
            }
            let packed = r.take((per * w as usize).div_ceil(8)).ok_or_else(cut)?;
            for i in 0..n {
                prev = prev.wrapping_add(min).wrapping_add(bits(packed, i * w as usize, w) as i64);
                if out.len() < keep {
                    out.push(prev);
                }
            }
            left -= n;
        }
    }
    Ok((out, total))
}

/// A page's bytes with the column's compression undone.
fn unpack(codec: i64, b: &[u8]) -> Result<Vec<u8>, String> {
    let out = match codec {
        0 => b.to_vec(),
        1 => lake::snappy(b)?,
        2 => crate::zip::gunzip(b)?,
        4 => crate::codec::unbrotli(b)?,
        5 => {
            // Hadoop's framing: plain and packed lengths before each block;
            // some writers store the bare block instead.
            let framed = (|| {
                let (mut r, mut out) = (Rd::new(b), Vec::new());
                while !r.eof() {
                    let plain = r.be32()? as usize;
                    let start = out.len();
                    while out.len() - start < plain {
                        let n = r.be32()? as usize;
                        crate::codec::lz4_block(r.take(n)?, &mut out).ok()?;
                    }
                }
                Some(out)
            })();
            match framed {
                Some(out) => out,
                None => lake::lz4_block(b)?,
            }
        }
        6 => crate::archive::unzstd(b)?,
        7 => lake::lz4_block(b)?,
        other => return Err(format!("pages packed with {}", codec_name(other))),
    };
    if out.len() > lake::BLOCK_CAP { Err("a page too large to open".to_string()) } else { Ok(out) }
}

fn codec_name(codec: i64) -> String {
    match codec {
        0 => "none".to_string(),
        1 => "snappy".to_string(),
        2 => "gzip".to_string(),
        3 => "lzo".to_string(),
        4 => "brotli".to_string(),
        5 | 7 => "lz4".to_string(),
        6 => "zstd".to_string(),
        other => format!("codec {other}"),
    }
}

/// `n` bytes at `off`, or as many as the file has in hand there.
fn upto<'a>(input: &Input<'a>, off: u64, n: usize) -> Option<&'a [u8]> {
    let left = input.size.checked_sub(off)?;
    let n = (n as u64).min(left) as usize;
    input.at(off, n).or_else(|| {
        let have = (input.head.len() as u64).checked_sub(off)? as usize;
        input.at(off, have.min(n))
    })
}

/// A page's values: at most `keep` of the `count` it holds.
fn values(
    leaf: &Leaf,
    encoding: i64,
    data: &[u8],
    count: usize,
    keep: usize,
    dict: &[Val],
) -> Result<Vec<Val>, String> {
    let n = count.min(keep);
    match encoding {
        0 => leaf.plain(data, n),
        2 | 8 => {
            let width = u32::from(*data.first().ok_or("a page without its index width")?);
            hybrid(&data[1..], width, n)?
                .into_iter()
                .map(|i| dict.get(i as usize).cloned().ok_or_else(|| "an index past the dictionary".to_string()))
                .collect()
        }
        3 => {
            let len = Rd::new(data).le32().ok_or("a run-length page is cut")? as usize;
            let runs = data.get(4..4 + len.min(data.len().saturating_sub(4))).unwrap_or(&[]);
            Ok(hybrid(runs, 1, n)?.into_iter().map(|b| Val::Bool(b == 1)).collect())
        }
        5 => {
            let (ints, _) = delta(&mut Rd::new(data), n)?;
            Ok(ints
                .into_iter()
                .map(|v| if leaf.physical == 1 { leaf.int(i64::from(v as i32)) } else { leaf.int(v) })
                .collect())
        }
        6 => {
            let mut r = Rd::new(data);
            let (lens, _) = delta(&mut r, n)?;
            lens.into_iter()
                .map(|len| {
                    usize::try_from(len)
                        .ok()
                        .and_then(|len| r.take(len))
                        .map(|b| leaf.bytes(b))
                        .ok_or_else(|| "a text page is cut".to_string())
                })
                .collect()
        }
        7 => {
            let mut r = Rd::new(data);
            let (prefixes, _) = delta(&mut r, n)?;
            let (suffixes, _) = delta(&mut r, n)?;
            let mut prev: Vec<u8> = Vec::new();
            let mut out = Vec::with_capacity(n);
            for (p, s) in prefixes.into_iter().zip(suffixes) {
                let (p, s) = (usize::try_from(p).unwrap_or(usize::MAX), usize::try_from(s).unwrap_or(usize::MAX));
                let suffix = r.take(s).ok_or("a text page is cut")?;
                let mut v = prev.get(..p).ok_or("a prefix longer than the value before it")?.to_vec();
                v.extend_from_slice(suffix);
                out.push(leaf.bytes(&v));
                prev = v;
            }
            Ok(out)
        }
        9 => {
            let w = leaf.width().ok_or("a split stream of values without a width")?;
            if data.len() < count.saturating_mul(w) {
                return Err("a split stream is cut".to_string());
            }
            let mut joined = Vec::with_capacity(n * w);
            for i in 0..n {
                for k in 0..w {
                    joined.push(data[k * count + i]);
                }
            }
            leaf.plain(&joined, n)
        }
        other => Err(format!("values in encoding {other}")),
    }
}

/// The first `want` rows of one column chunk, each a cell.
fn column(input: &Input, leaf: &Leaf, meta: &T, want: usize) -> Result<Vec<String>, String> {
    let cut = || "a page is past what is read of the file".to_string();
    let codec = meta.int(4).unwrap_or(0);
    let data_at = meta.int(9).ok_or("a column without its data offset")?;
    let start = meta.int(11).filter(|d| *d > 0 && *d < data_at).unwrap_or(data_at);
    let mut at = u64::try_from(start).map_err(|_| cut())?;
    let end = at.saturating_add(u64::try_from(meta.int(7).unwrap_or(0)).unwrap_or(0));
    let mut left = usize::try_from(meta.int(5).unwrap_or(0)).unwrap_or(0);
    let width = |max: u32| 32 - max.leading_zeros();
    let mut dict: Vec<Val> = Vec::new();
    let mut cells: Vec<String> = Vec::new();
    // A repeated column's row being gathered, and the values read for it.
    let mut open: Option<Vec<Val>> = None;
    let mut read = 0usize;
    while cells.len() < want && at < end && left > 0 {
        let head = upto(input, at, ((end - at).min(1 << 20)) as usize).ok_or_else(cut)?;
        let mut t = Thrift::new(head);
        let page = t.structure(0).ok_or("a page header that cannot be read")?;
        let packed = usize::try_from(page.int(3).unwrap_or(-1)).map_err(|_| "a page of negative size".to_string())?;
        let body_at = at + t.r.i as u64;
        let body = input.at(body_at, packed).ok_or_else(cut)?;
        at = body_at + packed as u64;
        let kind = page.int(1).unwrap_or(-1);
        if kind == 2 {
            let plain = unpack(codec, body)?;
            let n = usize::try_from(page.f(7).and_then(|d| d.int(1)).unwrap_or(0)).unwrap_or(0);
            dict = leaf.plain(&plain, n.min(4_000_000))?;
            continue;
        }
        let (n, encoding, reps, defs, data): (usize, i64, Vec<u32>, Vec<u32>, Vec<u8>) = match kind {
            0 => {
                let h = page.f(5).ok_or("a data page without its header")?;
                let n = usize::try_from(h.int(1).unwrap_or(0)).unwrap_or(0);
                let plain = unpack(codec, body)?;
                let mut r = Rd::new(&plain);
                let mut levels = |max: u32| -> Result<Vec<u32>, String> {
                    if max == 0 {
                        return Ok(Vec::new());
                    }
                    let len = r.le32().ok_or("a page's levels are cut")? as usize;
                    hybrid(r.take(len).ok_or("a page's levels are cut")?, width(max), n)
                };
                let reps = levels(leaf.max_rep)?;
                let defs = levels(leaf.max_def)?;
                (n, h.int(2).unwrap_or(0), reps, defs, plain[r.i..].to_vec())
            }
            3 => {
                let h = page.f(8).ok_or("a data page without its header")?;
                let n = usize::try_from(h.int(1).unwrap_or(0)).unwrap_or(0);
                let (dl, rl) = (
                    usize::try_from(h.int(5).unwrap_or(0)).unwrap_or(usize::MAX),
                    usize::try_from(h.int(6).unwrap_or(0)).unwrap_or(usize::MAX),
                );
                let mut r = Rd::new(body);
                let reps = hybrid(
                    r.take(rl).ok_or("a page's levels are cut")?,
                    width(leaf.max_rep),
                    if leaf.max_rep > 0 { n } else { 0 },
                )?;
                let defs = hybrid(
                    r.take(dl).ok_or("a page's levels are cut")?,
                    width(leaf.max_def),
                    if leaf.max_def > 0 { n } else { 0 },
                )?;
                let packed = !matches!(h.f(7), Some(T::Bool(false)));
                let data = if packed { unpack(codec, &body[r.i..])? } else { body[r.i..].to_vec() };
                (n, h.int(4).unwrap_or(0), reps, defs, data)
            }
            // An index page, or one of a kind not known: nothing to show.
            _ => continue,
        };
        left = left.saturating_sub(n);
        let present = if defs.is_empty() { n } else { defs.iter().filter(|d| **d == leaf.max_def).count() };
        // A flat column needs no more values than the rows still wanted.
        let keep = if leaf.max_rep == 0 {
            let rows = (want - cells.len()).min(n);
            if defs.is_empty() { rows } else { defs[..rows].iter().filter(|d| **d == leaf.max_def).count() }
        } else {
            present.min(VALUE_CAP.saturating_sub(read))
        };
        let vals = values(leaf, encoding, &data, present, keep, &dict)?;
        read += vals.len();
        let mut vals = vals.into_iter();
        for i in 0..n {
            let def = defs.get(i).copied().unwrap_or(leaf.max_def);
            if leaf.max_rep == 0 {
                if cells.len() >= want {
                    break;
                }
                cells.push(if def == leaf.max_def {
                    vals.next().map(|v| lake::cell(&v)).unwrap_or_default()
                } else {
                    String::new()
                });
                continue;
            }
            if reps.get(i).copied().unwrap_or(0) == 0 {
                if let Some(row) = open.take() {
                    cells.push(lake::cell(&Val::List(row)));
                }
                if cells.len() >= want {
                    break;
                }
                open = Some(Vec::new());
            }
            let row = open.get_or_insert_with(Vec::new);
            if def == leaf.max_def {
                match vals.next() {
                    Some(v) => row.push(v),
                    None => return Err("a list column of more values than are read for a preview".to_string()),
                }
            } else if def >= leaf.rep_def {
                row.push(Val::Null);
            } else if def + 1 < leaf.rep_def && row.is_empty() && reps.get(i).copied().unwrap_or(0) == 0 {
                // The list itself is null, not empty.
                open = None;
                cells.push(String::new());
            }
        }
    }
    if let Some(row) = open.take()
        && cells.len() < want
    {
        cells.push(lake::cell(&Val::List(row)));
    }
    Ok(cells)
}

/// A statistics value: one plain value without a length.
fn stat(leaf: &Leaf, b: Option<&[u8]>) -> String {
    let Some(b) = b else { return String::new() };
    let v = match leaf.physical {
        6 | 7 => Some(leaf.bytes(b)),
        0 => b.first().map(|v| Val::Bool(*v != 0)),
        _ => leaf.plain(b, 1).ok().and_then(|mut v| v.pop()),
    };
    v.map(|v| lake::cell(&v)).unwrap_or_default()
}

/// The file as its rows.
fn table(input: &Input) -> Result<View, String> {
    if !input.head.starts_with(b"PAR1") {
        return Err("no Parquet header".to_string());
    }
    let end = input.end(8).ok_or("no footer: the file is cut or still being written")?;
    if &end[4..] == b"PARE" {
        return Err("the footer is encrypted: nothing can be read without its key".to_string());
    }
    if &end[4..] != b"PAR1" {
        return Err("no footer: the file is cut or still being written".to_string());
    }
    let len = u32::from_le_bytes([end[0], end[1], end[2], end[3]]) as usize;
    let foot = input.end(len.saturating_add(8)).ok_or("a footer longer than what is read of the file")?;
    let meta = Thrift::new(&foot[..len]).structure(0).ok_or("a footer that cannot be read")?;
    let leaves = leaves(meta.list(2)).ok_or("a footer without a schema")?;
    let groups = meta.list(4);
    let total = u64::try_from(meta.int(3).unwrap_or(0)).unwrap_or(0);

    let mut columns: Vec<Vec<String>> = vec![Vec::new(); leaves.len()];
    let mut trouble: Vec<String> = Vec::new();
    let mut failed = vec![false; leaves.len()];
    let mut rows = 0usize;
    for group in groups {
        if rows >= ROW_CAP {
            break;
        }
        let want = usize::try_from(group.int(3).unwrap_or(0)).unwrap_or(0).min(ROW_CAP - rows);
        let chunks = group.list(1);
        for (i, leaf) in leaves.iter().enumerate() {
            let cells = match chunks.get(i).and_then(|c| c.f(3)) {
                _ if failed[i] => Vec::new(),
                Some(m) => column(input, leaf, m, want).unwrap_or_else(|why| {
                    failed[i] = true;
                    if trouble.len() < 6 {
                        trouble.push(format!("column {}: {why}", leaf.name));
                    }
                    Vec::new()
                }),
                None => {
                    failed[i] = true;
                    Vec::new()
                }
            };
            columns[i].extend(cells);
            columns[i].resize(rows + want, String::new());
        }
        rows += want;
    }

    let mut codecs: Vec<String> = Vec::new();
    for c in groups.iter().flat_map(|g| g.list(1)).filter_map(|c| c.f(3)?.int(4)).take(100_000) {
        let name = codec_name(c);
        if !codecs.contains(&name) {
            codecs.push(name);
        }
    }
    let schema: Vec<String> = leaves.iter().take(64).map(|l| format!("{}: {}", l.name, l.type_name())).collect();
    let facts = |view: View| {
        let mut view = view
            .summary(format!("{total} rows, {}", util::counted(leaves.len(), "column", "columns")))
            .meta("row groups", groups.len().to_string())
            .meta("compression", if codecs.is_empty() { "none".to_string() } else { codecs.join(", ") })
            .meta("schema", format!("{}{}", schema.join(", "), if leaves.len() > 64 { ", …" } else { "" }));
        if let Some(by) = meta.str(6) {
            view = view.meta("written by", by);
        }
        if let Some(note) = input.cut_note() {
            view = view.note(note);
        }
        view
    };

    if leaves.is_empty() || (failed.iter().all(|f| *f) && total > 0) {
        // No rows in reach: the columns, with what the footer says of each.
        let mut list = Vec::new();
        for (i, leaf) in leaves.iter().enumerate() {
            let metas: Vec<&T> = groups.iter().filter_map(|g| g.list(1).get(i)?.f(3)).collect();
            let sum = |id: i16| metas.iter().filter_map(|m| m.int(id)).fold(0i64, i64::saturating_add);
            let stats: Vec<&T> = metas.iter().filter_map(|m| m.f(12)).collect();
            let nulls = stats.iter().filter_map(|s| s.int(3)).fold(0i64, i64::saturating_add);
            let first = stats.first();
            list.push(vec![
                leaf.name.clone(),
                leaf.type_name(),
                sum(5).to_string(),
                if stats.is_empty() { String::new() } else { nulls.to_string() },
                stat(leaf, first.and_then(|s| s.bin(6).or(s.bin(2)))),
                stat(leaf, first.and_then(|s| s.bin(5).or(s.bin(1)))),
                util::size(u64::try_from(sum(7)).unwrap_or(0)),
            ]);
        }
        let names = ["column", "type", "values", "nulls", "min (first row group)", "max (first row group)", "stored"];
        let n = list.len();
        let mut view = facts(View::table(names.iter().map(|s| s.to_string()).collect(), list, n))
            .note("the rows could not be read: the columns are listed with the footer's statistics");
        for why in trouble {
            view = view.note(why);
        }
        return Ok(view);
    }

    let table: Vec<Vec<String>> =
        (0..rows).map(|r| columns.iter().map(|c| c.get(r).cloned().unwrap_or_default()).collect()).collect();
    let mut view = facts(View::table(
        leaves.iter().map(|l| l.name.clone()).collect(),
        table,
        usize::try_from(total).unwrap_or(usize::MAX),
    ));
    if leaves.iter().any(|l| l.max_rep > 1) {
        view = view.note("lists inside lists are shown as one list of their values");
    }
    for why in trouble {
        view = view.note(format!("{why}; its cells are left empty"));
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Body;

    fn varint(mut v: u64) -> Vec<u8> {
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

    fn zz(n: i64) -> Vec<u8> {
        varint(((n << 1) ^ (n >> 63)) as u64)
    }

    /// A Thrift struct of `fields` (id, wire type, bytes), ids rising.
    fn st(fields: &[(i16, u8, Vec<u8>)]) -> Vec<u8> {
        let (mut out, mut last) = (Vec::new(), 0i16);
        for (id, ty, body) in fields {
            out.push((((id - last) as u8) << 4) | ty);
            out.extend(body);
            last = *id;
        }
        out.push(0);
        out
    }

    fn i(id: i16, n: i64) -> (i16, u8, Vec<u8>) {
        (id, 5, zz(n))
    }

    fn s(id: i16, text: &str) -> (i16, u8, Vec<u8>) {
        (id, 8, [varint(text.len() as u64), text.as_bytes().to_vec()].concat())
    }

    fn list(id: i16, items: &[Vec<u8>]) -> (i16, u8, Vec<u8>) {
        (id, 9, [vec![(items.len() as u8) << 4 | 12], items.concat()].concat())
    }

    /// A file of one row group: `id` (int32, required) and `name`
    /// (optional text, its second value null), three rows.
    fn sample() -> Vec<u8> {
        let mut out = b"PAR1".to_vec();
        let mut chunk = |values: Vec<u8>, n: i64| {
            let at = out.len() as i64;
            let page = st(&[
                i(1, 0),
                i(2, values.len() as i64),
                i(3, values.len() as i64),
                (5, 12, st(&[i(1, n), i(2, 0), i(3, 3), i(4, 3)])),
            ]);
            out.extend(&page);
            out.extend(&values);
            (at, (page.len() + values.len()) as i64)
        };
        let ids: Vec<u8> = [7i32, -8, 9].iter().flat_map(|v| v.to_le_bytes()).collect();
        let (id_at, id_len) = chunk(ids, 3);
        // Definition levels (1, 0, 1) as one bit-packed run, then two texts.
        let mut names = vec![2, 0, 0, 0, 0x03, 0b101];
        for t in ["ann", "žo"] {
            names.extend((t.len() as u32).to_le_bytes());
            names.extend(t.as_bytes());
        }
        let (name_at, name_len) = chunk(names, 3);
        let col = |ty: i64, name: &str, at: i64, len: i64| {
            st(&[(
                3,
                12,
                st(&[i(1, ty), s(3, name), i(4, 0), (5, 6, zz(3)), (6, 6, zz(len)), (7, 6, zz(len)), (9, 6, zz(at))]),
            )])
        };
        let footer = st(&[
            i(1, 2),
            list(
                2,
                &[
                    st(&[s(4, "schema"), i(5, 2)]),
                    st(&[i(1, 1), i(3, 0), s(4, "id")]),
                    st(&[i(1, 6), i(3, 1), s(4, "name"), i(6, 0)]),
                ],
            ),
            (3, 6, zz(3)),
            list(
                4,
                &[st(&[
                    list(1, &[col(1, "id", id_at, id_len), col(6, "name", name_at, name_len)]),
                    (2, 6, zz(0)),
                    (3, 6, zz(3)),
                ])],
            ),
            s(6, "a test"),
        ]);
        out.extend(&footer);
        out.extend((footer.len() as u32).to_le_bytes());
        out.extend(b"PAR1");
        out
    }

    #[test]
    fn rows_are_read_from_the_column_chunks() {
        let b = sample();
        assert_eq!(crate::detect::detect_name(&b, "x.parquet").format.id, "parquet");
        let v = table(&Input::of("x.parquet", &b)).unwrap();
        assert_eq!(v.summary, "3 rows, 2 columns");
        assert!(v.notes.is_empty(), "{:?}", v.notes);
        assert!(v.meta.contains(&("schema".to_string(), "id: int32, name: string?".to_string())), "{:?}", v.meta);
        assert!(v.meta.contains(&("written by".to_string(), "a test".to_string())));
        let Body::Table { columns, rows, total, .. } = v.body else { panic!() };
        assert_eq!(columns, ["id", "name"]);
        assert_eq!(total, 3);
        assert_eq!(rows, [["7", "ann"], ["-8", ""], ["9", "žo"]]);
    }

    #[test]
    fn the_packings_decode() {
        // A run of three 5s, then eight bit-packed values of 3 bits.
        assert_eq!(
            hybrid(&[6, 5, 3, 0b10001000, 0b11000110, 0b11111010], 3, 11).unwrap(),
            [5, 5, 5, 0, 1, 2, 3, 4, 5, 6, 7]
        );
        assert_eq!(hybrid(&[], 0, 4).unwrap(), [0, 0, 0, 0]);
        assert!(hybrid(&[], 2, 4).is_err());
        // Delta: block 8, one miniblock, 5 values from 7, each +1 (min delta 1, width 0).
        let d = [8, 1, 5, 14, 2, 0];
        assert_eq!(delta(&mut Rd::new(&d), 9).unwrap(), (vec![7, 8, 9, 10, 11], 5));
        assert_eq!(bits(&[0b1010_1100, 0b1], 2, 4), 0b1011);
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        let b = sample();
        for end in 0..b.len() {
            let _ = table(&Input::of("x.parquet", &b[..end]));
        }
        for at in 4..b.len() - 8 {
            for v in [0xff, 0x7f, 0x00, 0x15] {
                let mut m = b.clone();
                m[at] = v;
                let _ = table(&Input::of("x.parquet", &m));
            }
        }
        assert!(table(&Input::of("x.parquet", b"PAR1 no footer yet")).is_err());
    }
}
