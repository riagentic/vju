//! ORC: a file's rows as a table, read from its stripes by the footer's
//! types. Present bits, both generations of the integer run-length
//! encoding, dictionaries, decimals, timestamps, lists, maps and structs
//! are decoded; zlib, snappy, LZ4 and zstd streams undone. The tail is
//! Protocol Buffers: every length in it and in the streams is checked.

use crate::dkit::{Answer, Input, ROW_CAP, Rd, Val, View, float32, pb, zigzag};
use crate::lake;
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["orc"];

/// The most values of nested columns that are read for the rows shown.
const VALUE_CAP: usize = 2_000_000;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    (id == "orc").then(|| table(input))
}

/// By signature: `ORC` at the start, and the postscript's own `ORC` at
/// the end when the whole file is in hand.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if !head.starts_with(b"ORC") || head.len() < 16 {
        return None;
    }
    let tail = head.len() < 1 << 20 && head[..head.len() - 1].ends_with(b"ORC");
    let binary = head.len() >= 1 << 20 && head[3..64].iter().any(|b| *b < 9);
    (tail || binary).then_some(("orc", "ORC header and postscript"))
}

/// A stream's bytes with the file's compression undone: chunks, each
/// with a three-byte header that says its length and whether it is
/// stored as it is.
fn unpack(codec: u64, b: &[u8]) -> Result<Vec<u8>, String> {
    if codec == 0 {
        return Ok(b.to_vec());
    }
    let (mut r, mut out) = (Rd::new(b), Vec::new());
    while !r.eof() {
        let head = r.uint(3, false).ok_or("a stream's chunk header is cut")? as usize;
        let chunk = r.take(head >> 1).ok_or("a stream's chunk is cut")?;
        if head & 1 == 1 {
            out.extend_from_slice(chunk);
        } else {
            out.extend(match codec {
                1 => crate::zip::inflate(chunk)?,
                2 => lake::snappy(chunk)?,
                4 => lake::lz4_block(chunk)?,
                5 => crate::archive::unzstd(chunk)?,
                other => return Err(format!("streams packed with {}", codec_name(other))),
            });
        }
        if out.len() > lake::BLOCK_CAP {
            return Err("a stream too large to open".to_string());
        }
    }
    Ok(out)
}

fn codec_name(codec: u64) -> String {
    match codec {
        0 => "none".to_string(),
        1 => "zlib".to_string(),
        2 => "snappy".to_string(),
        3 => "lzo".to_string(),
        4 => "lz4".to_string(),
        5 => "zstd".to_string(),
        other => format!("codec {other}"),
    }
}

fn cut() -> String {
    "a stream ends before its values do".to_string()
}

/// `count` bytes of the byte run-length encoding.
fn byte_rle(r: &mut Rd, count: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(count.min(1 << 16));
    while out.len() < count {
        let control = r.u8().ok_or_else(cut)?;
        if control < 0x80 {
            let v = r.u8().ok_or_else(cut)?;
            out.extend(std::iter::repeat_n(v, usize::from(control) + 3));
        } else {
            out.extend_from_slice(r.take(0x100 - usize::from(control)).ok_or_else(cut)?);
        }
    }
    out.truncate(count);
    Ok(out)
}

/// `count` bits of the boolean run-length encoding.
fn bool_rle(r: &mut Rd, count: usize) -> Result<Vec<bool>, String> {
    let bytes = byte_rle(r, count.div_ceil(8))?;
    Ok((0..count).map(|i| bytes[i / 8] >> (7 - i % 8) & 1 == 1).collect())
}

/// `width` bits at bit `at` of `b`, most significant first.
fn bits_be(b: &[u8], at: usize, width: u32) -> Option<u64> {
    if width == 0 {
        return Some(0);
    }
    let end = at.checked_add(width as usize)?;
    if end > b.len().checked_mul(8)? {
        return None;
    }
    let mut v = 0u128;
    for byte in &b[at / 8..end.div_ceil(8)] {
        v = v << 8 | u128::from(*byte);
    }
    let spare = (8 - end % 8) % 8;
    let v = v >> spare;
    Some(if width >= 64 { v as u64 } else { (v as u64) & ((1u64 << width) - 1) })
}

/// The bit width a five-bit code stands for.
fn width_of(code: u8) -> u32 {
    match code {
        0..=23 => u32::from(code) + 1,
        24 => 26,
        25 => 28,
        26 => 30,
        27 => 32,
        28 => 40,
        29 => 48,
        30 => 56,
        _ => 64,
    }
}

/// The nearest width the format packs at.
fn closest(n: u32) -> u32 {
    match n {
        0..=24 => n.max(1),
        25..=26 => 26,
        27..=28 => 28,
        29..=30 => 30,
        31..=32 => 32,
        33..=40 => 40,
        41..=48 => 48,
        49..=56 => 56,
        _ => 64,
    }
}

/// `count` integers of the run-length encoding, version 1 or 2.
fn int_rle(r: &mut Rd, count: usize, signed: bool, v2: bool) -> Result<Vec<i64>, String> {
    let sign = |v: u64| if signed { zigzag(v) } else { v as i64 };
    let mut out: Vec<i64> = Vec::with_capacity(count.min(1 << 16));
    while out.len() < count {
        let head = r.u8().ok_or_else(cut)?;
        if !v2 {
            if head < 0x80 {
                let delta = i64::from(r.u8().ok_or_else(cut)? as i8);
                let base = sign(r.varint().ok_or_else(cut)?);
                out.extend((0..i64::from(head) + 3).map(|i| base.wrapping_add(i.wrapping_mul(delta))));
            } else {
                for _ in 0..0x100 - usize::from(head) {
                    out.push(sign(r.varint().ok_or_else(cut)?));
                }
            }
            continue;
        }
        match head >> 6 {
            0 => {
                let width = usize::from(head >> 3 & 7) + 1;
                let v = sign(r.uint(width, true).ok_or_else(cut)?);
                out.extend(std::iter::repeat_n(v, usize::from(head & 7) + 3));
            }
            1 => {
                let width = width_of(head >> 1 & 31);
                let n = (usize::from(head & 1) << 8 | usize::from(r.u8().ok_or_else(cut)?)) + 1;
                let packed = r.take((n * width as usize).div_ceil(8)).ok_or_else(cut)?;
                for i in 0..n {
                    out.push(sign(bits_be(packed, i * width as usize, width).ok_or_else(cut)?));
                }
            }
            2 => {
                let width = width_of(head >> 1 & 31);
                let n = (usize::from(head & 1) << 8 | usize::from(r.u8().ok_or_else(cut)?)) + 1;
                let (third, fourth) = (r.u8().ok_or_else(cut)?, r.u8().ok_or_else(cut)?);
                let base_bytes = usize::from(third >> 5 & 7) + 1;
                let patch_width = width_of(third & 31);
                let gap_width = u32::from(fourth >> 5 & 7) + 1;
                let patches = usize::from(fourth & 31);
                let raw = r.uint(base_bytes, true).ok_or_else(cut)?;
                let top = 1u64 << (base_bytes * 8 - 1);
                let base = if raw & top != 0 { -((raw & (top - 1)) as i64) } else { raw as i64 };
                let packed = r.take((n * width as usize).div_ceil(8)).ok_or_else(cut)?;
                let mut vals: Vec<u64> = (0..n)
                    .map(|i| bits_be(packed, i * width as usize, width))
                    .collect::<Option<_>>()
                    .ok_or_else(cut)?;
                let entry = closest(gap_width + patch_width);
                let list = r.take((patches * entry as usize).div_ceil(8)).ok_or_else(cut)?;
                let mut at = 0usize;
                for p in 0..patches {
                    let e = bits_be(list, p * entry as usize, entry).ok_or_else(cut)?;
                    let (gap, patch) = (
                        e.checked_shr(patch_width).unwrap_or(0),
                        if patch_width >= 64 { e } else { e & ((1u64 << patch_width) - 1) },
                    );
                    at = at.saturating_add(gap as usize);
                    if let Some(v) = vals.get_mut(at) {
                        *v |= patch.checked_shl(width).unwrap_or(0);
                    }
                }
                out.extend(vals.into_iter().map(|v| base.wrapping_add(v as i64)));
            }
            _ => {
                let code = head >> 1 & 31;
                let width = if code == 0 { 0 } else { width_of(code) };
                let n = (usize::from(head & 1) << 8 | usize::from(r.u8().ok_or_else(cut)?)) + 1;
                let first = sign(r.varint().ok_or_else(cut)?);
                out.push(first);
                if n > 1 {
                    let step = zigzag(r.varint().ok_or_else(cut)?);
                    let mut prev = first.wrapping_add(step);
                    out.push(prev);
                    let packed = r.take(((n - 2) * width as usize).div_ceil(8)).ok_or_else(cut)?;
                    for i in 0..n - 2 {
                        let d = if width == 0 {
                            step.unsigned_abs()
                        } else {
                            bits_be(packed, i * width as usize, width).ok_or_else(cut)?
                        };
                        prev = if step < 0 { prev.wrapping_sub(d as i64) } else { prev.wrapping_add(d as i64) };
                        out.push(prev);
                    }
                }
            }
        }
    }
    out.truncate(count);
    Ok(out)
}

/// One type of the footer's list.
struct Ty {
    kind: u64,
    kids: Vec<usize>,
    names: Vec<String>,
    scale: usize,
}

/// A stripe laid open: each stream's column, kind and bytes, and each
/// column's encoding.
struct Stripe<'a> {
    streams: Vec<(u64, u64, &'a [u8])>,
    /// Whether column `i` uses the second run-length encoding, and a
    /// dictionary.
    encodings: Vec<u64>,
    codec: u64,
    /// Values read so far, against [`VALUE_CAP`].
    read: usize,
}

impl Stripe<'_> {
    /// The stream of `kind` for `column`, unpacked; empty when absent.
    fn stream(&self, column: usize, kind: u64) -> Result<Option<Vec<u8>>, String> {
        match self.streams.iter().find(|s| s.0 == column as u64 && s.1 == kind) {
            Some(s) => unpack(self.codec, s.2).map(Some),
            None => Ok(None),
        }
    }

    /// `count` slots of `column`: a value each, `Null` where absent.
    fn column(&mut self, types: &[Ty], column: usize, count: usize, depth: usize) -> Result<Vec<Val>, String> {
        if depth > 64 {
            return Err("types nested too deep".to_string());
        }
        self.read = self.read.saturating_add(count);
        if self.read > VALUE_CAP {
            return Err("more nested values than are read for a preview".to_string());
        }
        let ty = types.get(column).ok_or("a column the footer has no type for")?;
        let present = match self.stream(column, 0)? {
            Some(b) => Some(bool_rle(&mut Rd::new(&b), count)?),
            None => None,
        };
        let n = present.as_ref().map_or(count, |p| p.iter().filter(|b| **b).count());
        let encoding = self.encodings.get(column).copied().unwrap_or(0);
        let (v2, dict) = (encoding >= 2, encoding == 1 || encoding == 3);
        let data = self.stream(column, 1)?.unwrap_or_default();
        let ints = |b: &[u8], n: usize, signed: bool| int_rle(&mut Rd::new(b), n, signed, v2);
        let lengths = |s: &Self, n: usize| -> Result<Vec<usize>, String> {
            let b = s.stream(column, 2)?.unwrap_or_default();
            Ok(ints(&b, n, false)?.into_iter().map(|v| usize::try_from(v).unwrap_or(usize::MAX)).collect())
        };
        let text = |b: &[u8]| Val::Str(String::from_utf8_lossy(b).into_owned());
        // Byte ranges of `lens` laid end to end over `b`.
        let slices = |b: &[u8], lens: &[usize], make: &dyn Fn(&[u8]) -> Val| -> Result<Vec<Val>, String> {
            let mut at = 0usize;
            lens.iter()
                .map(|len| {
                    let s = b.get(at..at.checked_add(*len).ok_or_else(cut)?).ok_or_else(cut)?;
                    at += len;
                    Ok(make(s))
                })
                .collect()
        };
        let vals: Vec<Val> = match ty.kind {
            0 => bool_rle(&mut Rd::new(&data), n)?.into_iter().map(Val::Bool).collect(),
            1 => byte_rle(&mut Rd::new(&data), n)?.into_iter().map(|b| Val::Int(i128::from(b as i8))).collect(),
            2..=4 => ints(&data, n, true)?.into_iter().map(|v| Val::Int(i128::from(v))).collect(),
            15 => ints(&data, n, true)?.into_iter().map(|v| Val::Raw(lake::day(v))).collect(),
            5 => {
                let b = data.get(..n.checked_mul(4).ok_or_else(cut)?).ok_or_else(cut)?;
                b.as_chunks::<4>().0.iter().map(|c| Val::Raw(float32(f32::from_le_bytes(*c)))).collect()
            }
            6 => {
                let b = data.get(..n.checked_mul(8).ok_or_else(cut)?).ok_or_else(cut)?;
                b.as_chunks::<8>().0.iter().map(|c| Val::Float(f64::from_le_bytes(*c))).collect()
            }
            7 | 16 | 17 if dict => {
                let size = self.encodings.get(types.len() + column).copied().unwrap_or(0) as usize;
                let words = self.stream(column, 3)?.unwrap_or_default();
                let entries = slices(&words, &lengths(self, size.min(words.len() + 1))?, &text)?;
                ints(&data, n, false)?
                    .into_iter()
                    .map(|i| entries.get(i as usize).cloned().ok_or_else(|| "an index past the dictionary".to_string()))
                    .collect::<Result<_, _>>()?
            }
            7 | 16 | 17 => slices(&data, &lengths(self, n)?, &text)?,
            8 => slices(&data, &lengths(self, n)?, &|b| Val::Bytes(b.to_vec()))?,
            9 | 18 => {
                let secs = ints(&data, n, true)?;
                let sub = self.stream(column, 5)?.unwrap_or_default();
                let nanos = ints(&sub, n, false)?;
                secs.into_iter()
                    .zip(nanos)
                    .map(|(s, v)| {
                        let zeros = (v & 7) as u32;
                        let nanos = (v >> 3).saturating_mul(if zeros == 0 { 1 } else { 10i64.pow(zeros + 1) });
                        // Seconds count from 2015; before 1970 a fraction borrows a second.
                        let mut secs = s.saturating_add(1_420_070_400);
                        if secs < 0 && nanos > 999_999 {
                            secs -= 1;
                        }
                        let at = secs.checked_mul(1_000_000_000).and_then(|t| t.checked_add(nanos));
                        Val::Raw(match at {
                            Some(at) => lake::stamp(at, 1_000_000_000, ty.kind == 18),
                            None => lake::stamp(secs, 1, ty.kind == 18),
                        })
                    })
                    .collect()
            }
            14 => {
                let sub = self.stream(column, 5)?.unwrap_or_default();
                let scales = ints(&sub, n, true)?;
                let mut r = Rd::new(&data);
                let mut out = Vec::with_capacity(n);
                for scale in scales {
                    // A varint as long as the number needs, zigzag.
                    let (mut v, mut shift) = (0u128, 0u32);
                    loop {
                        let b = r.u8().ok_or_else(cut)?;
                        if shift < 128 {
                            v |= u128::from(b & 0x7f) << shift;
                        }
                        shift += 7;
                        if b & 0x80 == 0 {
                            break;
                        }
                    }
                    let n = (v >> 1) as i128 ^ -((v & 1) as i128);
                    out.push(Val::Raw(lake::scaled(
                        &n.to_string(),
                        usize::try_from(scale).unwrap_or(ty.scale).min(400),
                    )));
                }
                out
            }
            10 | 11 => {
                let lens = lengths(self, n)?;
                let total = lens.iter().try_fold(0usize, |a, l| a.checked_add(*l)).ok_or_else(cut)?;
                let mut kids = Vec::new();
                for kid in &ty.kids {
                    kids.push(self.column(types, *kid, total, depth + 1)?.into_iter());
                }
                let mut out = Vec::with_capacity(n);
                for len in lens {
                    out.push(if ty.kind == 10 {
                        Val::List(kids.first_mut().map(|k| k.take(len).collect()).unwrap_or_default())
                    } else {
                        let keys: Vec<Val> = kids.first_mut().map(|k| k.take(len).collect()).unwrap_or_default();
                        let vals: Vec<Val> = kids.get_mut(1).map(|k| k.take(len).collect()).unwrap_or_default();
                        Val::Map(keys.into_iter().zip(vals).collect())
                    });
                }
                out
            }
            12 => {
                let mut kids = Vec::new();
                for kid in &ty.kids {
                    kids.push(self.column(types, *kid, n, depth + 1)?.into_iter());
                }
                (0..n)
                    .map(|_| {
                        Val::Map(
                            ty.names
                                .iter()
                                .zip(kids.iter_mut())
                                .map(|(name, k)| (Val::str(name.clone()), k.next().unwrap_or(Val::Null)))
                                .collect(),
                        )
                    })
                    .collect()
            }
            13 => {
                let tags = byte_rle(&mut Rd::new(&data), n)?;
                let mut kids = Vec::new();
                for (i, kid) in ty.kids.iter().enumerate() {
                    let count = tags.iter().filter(|t| usize::from(**t) == i).count();
                    kids.push(self.column(types, *kid, count, depth + 1)?.into_iter());
                }
                tags.iter()
                    .map(|t| kids.get_mut(usize::from(*t)).and_then(Iterator::next).unwrap_or(Val::Null))
                    .collect()
            }
            other => return Err(format!("a column of type {other}")),
        };
        Ok(match present {
            None => vals,
            Some(p) => {
                let mut vals = vals.into_iter();
                p.into_iter().map(|here| if here { vals.next().unwrap_or(Val::Null) } else { Val::Null }).collect()
            }
        })
    }
}

/// A type as a person names it.
fn type_name(types: &[Ty], i: usize, depth: usize) -> String {
    let Some(t) = types.get(i).filter(|_| depth < 5) else { return "…".to_string() };
    let kid = |k: usize| t.kids.get(k).map_or("?".to_string(), |c| type_name(types, *c, depth + 1));
    match t.kind {
        0 => "boolean".into(),
        1 => "tinyint".into(),
        2 => "smallint".into(),
        3 => "int".into(),
        4 => "bigint".into(),
        5 => "float".into(),
        6 => "double".into(),
        7 => "string".into(),
        8 => "binary".into(),
        9 => "timestamp".into(),
        10 => format!("array<{}>", kid(0)),
        11 => format!("map<{}, {}>", kid(0), kid(1)),
        12 => {
            let parts: Vec<String> = t
                .names
                .iter()
                .zip(&t.kids)
                .take(8)
                .map(|(n, k)| format!("{n}: {}", type_name(types, *k, depth + 1)))
                .collect();
            format!("struct<{}{}>", parts.join(", "), if t.kids.len() > 8 { ", …" } else { "" })
        }
        13 => "union".into(),
        14 => format!("decimal({})", t.scale),
        15 => "date".into(),
        16 => "varchar".into(),
        17 => "char".into(),
        18 => "timestamp with local time zone".into(),
        other => format!("type {other}"),
    }
}

/// The file as its rows.
fn table(input: &Input) -> Result<View, String> {
    if !input.head.starts_with(b"ORC") {
        return Err("no ORC header".to_string());
    }
    let no_tail = || "no postscript: the file is cut or still being written".to_string();
    let ps_len = usize::from(*input.end(1).and_then(|e| e.first()).ok_or_else(no_tail)?);
    let ps = input.end(ps_len + 1).ok_or_else(no_tail)?;
    let ps = pb::fields(&ps[..ps_len]).ok_or_else(no_tail)?;
    if pb::bytes(&ps, 8000) != Some(b"ORC") {
        return Err(no_tail());
    }
    let footer_len = usize::try_from(pb::varint(&ps, 1).unwrap_or(0)).map_err(|_| no_tail())?;
    let codec = pb::varint(&ps, 2).unwrap_or(0);
    let tail = input.end(ps_len + 1 + footer_len).ok_or("a footer longer than what is read of the file")?;
    let footer = unpack(codec, &tail[..footer_len])?;
    let footer = pb::fields(&footer).ok_or("a footer that cannot be read")?;
    let ints = |b: &[u8]| -> Vec<usize> {
        // Subtypes are packed varints, or one a field.
        let mut r = Rd::new(b);
        std::iter::from_fn(|| r.varint()).map(|v| v as usize).collect()
    };
    let mut types: Vec<Ty> = Vec::new();
    for t in pb::all(&footer, 4).take(100_000) {
        let f = pb::fields(t).ok_or("a type that cannot be read")?;
        let mut kids = Vec::new();
        for (n, w) in &f {
            match (n, w) {
                (2, pb::Wire::Len(b)) => kids.extend(ints(b)),
                (2, pb::Wire::Varint(v)) => kids.push(*v as usize),
                _ => {}
            }
        }
        types.push(Ty {
            kind: pb::varint(&f, 1).unwrap_or(0),
            kids,
            names: pb::all(&f, 3).map(|n| String::from_utf8_lossy(n).into_owned()).collect(),
            scale: usize::try_from(pb::varint(&f, 6).unwrap_or(0)).unwrap_or(0).min(400),
        });
    }
    let root = types.first().ok_or("a footer without types")?;
    // The root is a struct of the table's columns; anything else is one column.
    let (names, top): (Vec<String>, Vec<usize>) =
        if root.kind == 12 { (root.names.clone(), root.kids.clone()) } else { (vec!["value".to_string()], vec![0]) };
    let total = pb::varint(&footer, 6).unwrap_or(0);
    let stripes: Vec<Vec<(u32, pb::Wire)>> = pb::all(&footer, 3).take(100_000).filter_map(pb::fields).collect();

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut trouble: Option<String> = None;
    for (k, s) in stripes.iter().enumerate() {
        if rows.len() >= ROW_CAP || trouble.is_some() {
            break;
        }
        let get = |n: u32| pb::varint(s, n).unwrap_or(0);
        let (at, index, data, foot, count) = (get(1), get(2), get(3), get(4), get(5));
        let read = (|| -> Result<Vec<Vec<Val>>, String> {
            let past = || "it lies past what is read of the file".to_string();
            let foot_at = at.checked_add(index).and_then(|a| a.checked_add(data)).ok_or_else(past)?;
            let raw = input.at(foot_at, usize::try_from(foot).map_err(|_| past())?).ok_or_else(past)?;
            let sf = unpack(codec, raw)?;
            let sf = pb::fields(&sf).ok_or("its footer cannot be read")?;
            let mut streams = Vec::new();
            let mut pos = at;
            for st in pb::all(&sf, 1).take(1_000_000) {
                let f = pb::fields(st).ok_or("a stream that cannot be read")?;
                let len = pb::varint(&f, 3).unwrap_or(0);
                let (kind, column) = (pb::varint(&f, 1).unwrap_or(0), pb::varint(&f, 2).unwrap_or(0));
                // Index streams are skipped; data streams are kept when in reach.
                if kind < 6
                    && let Some(b) = usize::try_from(len).ok().and_then(|n| input.at(pos, n))
                {
                    streams.push((column, kind, b));
                }
                pos = pos.checked_add(len).ok_or_else(past)?;
            }
            // Each column's encoding, then (past them) its dictionary's size.
            let enc: Vec<Vec<(u32, pb::Wire)>> = pb::all(&sf, 2).take(1_000_000).filter_map(pb::fields).collect();
            let mut encodings: Vec<u64> =
                (0..types.len()).map(|i| enc.get(i).and_then(|e| pb::varint(e, 1)).unwrap_or(0)).collect();
            encodings.extend((0..types.len()).map(|i| enc.get(i).and_then(|e| pb::varint(e, 2)).unwrap_or(0)));
            let mut stripe = Stripe { streams, encodings, codec, read: 0 };
            let want = usize::try_from(count).unwrap_or(usize::MAX).min(ROW_CAP - rows.len());
            top.iter().map(|c| stripe.column(&types, *c, want, 0)).collect()
        })();
        match read {
            Ok(cols) => {
                let n = cols.iter().map(Vec::len).max().unwrap_or(0);
                for i in 0..n {
                    rows.push(cols.iter().map(|c| c.get(i).map(lake::cell).unwrap_or_default()).collect());
                }
            }
            Err(why) => trouble = Some(format!("stripe {}: {why}", k + 1)),
        }
    }
    let schema: Vec<String> =
        names.iter().zip(&top).take(64).map(|(n, c)| format!("{n}: {}", type_name(&types, *c, 0))).collect();
    let shown = rows.len();
    let mut view = View::table(names.clone(), rows, usize::try_from(total).unwrap_or(usize::MAX))
        .summary(format!("{total} rows, {}", util::counted(names.len(), "column", "columns")))
        .meta("stripes", stripes.len().to_string())
        .meta("compression", codec_name(codec))
        .meta("schema", format!("{}{}", schema.join(", "), if names.len() > 64 { ", …" } else { "" }));
    if let Some(by) = pb::string(&footer, 12) {
        view = view.meta("written by", by);
    }
    if let Some(why) = trouble {
        view = view.note(format!("{why}; {shown} rows were read before it"));
    }
    if let Some(note) = input.cut_note() {
        view = view.note(note);
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_length_encodings_decode() {
        // The format's own examples.
        assert_eq!(byte_rle(&mut Rd::new(&[0x61, 0x00]), 100).unwrap(), vec![0u8; 100]);
        assert_eq!(byte_rle(&mut Rd::new(&[0xfe, 0x44, 0x45]), 2).unwrap(), [0x44, 0x45]);
        assert_eq!(bool_rle(&mut Rd::new(&[0xff, 0x80]), 8).unwrap()[..2], [true, false]);
        let v1 = int_rle(&mut Rd::new(&[0x61, 0x00, 0x07]), 100, false, false).unwrap();
        assert_eq!((v1.len(), v1[0], v1[99]), (100, 7, 7));
        assert_eq!(int_rle(&mut Rd::new(&[0x61, 0xff, 0x64]), 100, false, false).unwrap()[..3], [100, 99, 98]);
        assert_eq!(
            int_rle(&mut Rd::new(&[0xfb, 0x02, 0x03, 0x06, 0x07, 0x0b]), 5, false, false).unwrap(),
            [2, 3, 6, 7, 11]
        );
        // Version 2: short repeat, direct, delta and patched base.
        assert_eq!(int_rle(&mut Rd::new(&[0x0a, 0x27, 0x10]), 5, false, true).unwrap(), [10000; 5]);
        let direct = [0x5e, 0x03, 0x5c, 0xa1, 0xab, 0x1e, 0xde, 0xad, 0xbe, 0xef];
        assert_eq!(int_rle(&mut Rd::new(&direct), 4, false, true).unwrap(), [23713, 43806, 57005, 48879]);
        let delta = [0xc6, 0x09, 0x02, 0x02, 0x22, 0x42, 0x42, 0x46];
        assert_eq!(int_rle(&mut Rd::new(&delta), 10, false, true).unwrap(), [2, 3, 5, 7, 11, 13, 17, 19, 23, 29]);
        let patched = [
            0x8e, 0x13, 0x2b, 0x21, 0x07, 0xd0, 0x1e, 0x00, 0x14, 0x70, 0x28, 0x32, 0x3c, 0x46, 0x50, 0x5a, 0x64, 0x6e,
            0x78, 0x82, 0x8c, 0x96, 0xa0, 0xaa, 0xb4, 0xbe, 0xfc, 0xe8,
        ];
        assert_eq!(
            int_rle(&mut Rd::new(&patched), 20, false, true).unwrap(),
            [
                2030, 2000, 2020, 1000000, 2040, 2050, 2060, 2070, 2080, 2090, 2100, 2110, 2120, 2130, 2140, 2150,
                2160, 2170, 2180, 2190
            ]
        );
        assert!(int_rle(&mut Rd::new(&[0x5e]), 4, false, true).is_err());
    }

    /// Written by pyarrow (the ORC C++ library), zlib.
    const FILE: &[u8] = &[
        79, 82, 67, 17, 0, 0, 10, 6, 18, 4, 8, 3, 80, 0, 44, 0, 0, 227, 18, 231, 98, 103, 128, 0, 33, 30, 14, 38, 33,
        54, 14, 86, 1, 38, 9, 230, 0, 70, 0, 56, 0, 0, 227, 146, 231, 226, 100, 128, 1, 33, 33, 14, 38, 37, 30, 46,
        230, 196, 188, 60, 33, 230, 163, 251, 242, 37, 120, 2, 24, 1, 44, 0, 0, 227, 18, 231, 98, 103, 128, 0, 33, 30,
        14, 166, 0, 198, 36, 54, 14, 6, 1, 38, 9, 38, 0, 48, 0, 0, 227, 18, 231, 98, 101, 0, 1, 33, 62, 14, 38, 37, 14,
        46, 198, 68, 33, 198, 36, 9, 150, 0, 6, 0, 82, 0, 0, 227, 210, 231, 226, 98, 128, 3, 33, 69, 14, 38, 47, 105,
        137, 191, 235, 191, 29, 93, 47, 164, 112, 96, 247, 186, 195, 111, 162, 53, 86, 54, 31, 254, 15, 6, 140, 6, 140,
        1, 140, 0, 5, 0, 0, 255, 160, 7, 0, 0, 70, 1, 37, 5, 0, 0, 255, 192, 7, 0, 0, 66, 1, 240, 13, 0, 0, 97, 110,
        110, 197, 190, 111, 5, 0, 0, 255, 192, 7, 0, 0, 66, 1, 128, 7, 0, 0, 64, 1, 192, 5, 0, 0, 97, 98, 5, 0, 0, 255,
        160, 21, 0, 0, 118, 1, 18, 209, 159, 74, 206, 233, 10, 253, 26, 0, 0, 171, 99, 100, 128, 0, 243, 255, 32, 208,
        250, 142, 11, 0, 184, 0, 0, 117, 140, 187, 13, 128, 48, 12, 5, 29, 127, 34, 8, 66, 138, 168, 12, 20, 44, 192,
        30, 84, 116, 236, 63, 11, 47, 38, 45, 141, 79, 119, 182, 92, 242, 144, 43, 249, 84, 26, 147, 175, 65, 246, 35,
        40, 221, 213, 247, 112, 243, 19, 36, 220, 25, 152, 192, 28, 206, 225, 12, 54, 79, 224, 24, 93, 122, 151, 232,
        92, 181, 239, 53, 58, 225, 223, 247, 199, 124, 134, 27, 188, 46, 138, 78, 152, 252, 63, 55, 185, 238, 231, 5,
        204, 0, 0, 227, 202, 228, 98, 225, 96, 14, 96, 224, 226, 225, 96, 18, 98, 227, 96, 21, 96, 146, 96, 14, 96,
        228, 18, 226, 96, 82, 226, 225, 98, 78, 204, 203, 19, 98, 62, 186, 47, 95, 130, 7, 40, 6, 84, 17, 192, 152,
        196, 198, 193, 0, 84, 195, 196, 197, 7, 84, 193, 193, 197, 152, 40, 196, 152, 36, 193, 2, 212, 175, 200, 193,
        228, 37, 45, 241, 119, 253, 183, 163, 235, 133, 20, 14, 236, 94, 119, 248, 77, 180, 198, 202, 230, 195, 255,
        193, 128, 209, 128, 49, 128, 17, 0, 120, 1, 0, 227, 96, 22, 184, 201, 36, 197, 205, 193, 44, 176, 152, 81, 34,
        92, 33, 94, 131, 89, 73, 137, 131, 71, 136, 133, 145, 137, 153, 85, 138, 41, 51, 69, 138, 37, 47, 49, 55, 85,
        138, 165, 36, 49, 189, 88, 138, 41, 177, 68, 129, 65, 131, 193, 128, 65, 137, 131, 131, 25, 206, 98, 135, 178,
        184, 57, 184, 132, 24, 89, 48, 132, 57, 56, 56, 33, 98, 6, 204, 86, 44, 28, 204, 1, 12, 86, 60, 28, 76, 66,
        108, 28, 172, 2, 76, 18, 204, 1, 140, 86, 66, 28, 76, 74, 60, 92, 204, 137, 121, 121, 66, 204, 71, 247, 229,
        75, 240, 0, 197, 128, 42, 2, 24, 147, 216, 56, 24, 128, 106, 152, 172, 248, 128, 42, 56, 184, 24, 19, 133, 24,
        147, 36, 88, 128, 250, 21, 57, 152, 188, 164, 37, 254, 174, 255, 118, 116, 189, 144, 194, 129, 221, 235, 14,
        191, 137, 214, 88, 217, 124, 248, 63, 24, 48, 26, 48, 6, 48, 58, 76, 240, 243, 96, 76, 98, 53, 210, 3, 66, 0,
        8, 191, 1, 16, 1, 24, 128, 128, 4, 34, 2, 0, 12, 40, 105, 48, 6, 130, 244, 3, 3, 79, 82, 67, 24,
    ];

    #[test]
    fn rows_are_read_from_the_stripes() {
        assert_eq!(crate::detect::detect_name(FILE, "x.dat").format.id, "orc");
        let v = table(&Input::of("x.orc", FILE)).unwrap();
        assert_eq!(v.summary, "3 rows, 4 columns");
        assert!(v.notes.is_empty(), "{:?}", v.notes);
        assert!(
            v.meta.contains(&(
                "schema".to_string(),
                "id: int, name: string, tags: array<string>, at: timestamp".to_string()
            )),
            "{:?}",
            v.meta
        );
        let crate::schema::Body::Table { columns, rows, .. } = v.body else { panic!() };
        assert_eq!(columns, ["id", "name", "tags", "at"]);
        assert_eq!(rows[0], ["1", "ann", r#"["a","b"]"#, "2020-01-02 03:04:05.600000000"]);
        assert_eq!(rows[1], ["", "žo", "[]", ""]);
        assert_eq!(rows[2], ["-3", "", "", "1960-01-01 00:00:00.000001000"]);
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        for end in 0..FILE.len() {
            let _ = table(&Input::of("x.orc", &FILE[..end]));
            let _ = magic(&FILE[..end]);
        }
        for at in 0..FILE.len() {
            for v in [0xff, 0x7f, 0x00] {
                let mut m = FILE.to_vec();
                m[at] = v;
                let _ = table(&Input::of("x.orc", &m));
            }
        }
    }

    #[test]
    fn a_file_without_its_tail_is_refused_not_panicked_on() {
        for b in [&b"ORC"[..], b"ORC\0\0\0\0", b"ORC\x08\x03\xff", b"ORC\x00"] {
            assert!(table(&Input::of("x.orc", b)).is_err());
        }
    }
}
