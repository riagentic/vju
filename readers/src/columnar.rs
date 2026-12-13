//! NumPy's array files: a `.npy` array as a table of its first values,
//! a `.npz` archive as its arrays. The header is a Python literal: it is
//! read by a scanner of its own, never evaluated, and an array of
//! pickled objects is named, never loaded.

use crate::dkit::{Answer, Input, ROW_CAP, Rd, View};
use crate::schema::Node;
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["npy", "npz"];

/// The most columns of a matrix that are shown.
const COLUMNS: usize = 64;

/// The first values shown of each array in an archive.
const PEEK: usize = 8;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    match id {
        "npy" => Some(npy_view(input)),
        "npz" => Some(npz_view(input)),
        _ => None,
    }
}

/// By signature, when no core signature matched.
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// A closer look at what the core named `id`.
pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// A ZIP the core could not name: one whose every member is an array.
pub fn zip(names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    (!names.is_empty() && names.iter().all(|n| n.ends_with(".npy") && n.len() > 4))
        .then_some(("npz", "every member is a NumPy array"))
}

/// A text with no core lead; `true` marks a weak one.
pub fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

/// One element type: `<f8`, `|S3`, `<M8[ns]`.
#[derive(Clone, Debug, PartialEq)]
struct Dtype {
    big: bool,
    kind: u8,
    /// Bytes per element.
    size: usize,
    /// A datetime's or timedelta's unit.
    unit: String,
}

impl Dtype {
    fn parse(descr: &str) -> Option<Dtype> {
        let (order, rest) = match descr.as_bytes().first()? {
            b'<' | b'>' | b'|' | b'=' => (descr.as_bytes()[0], descr.get(1..)?),
            _ => (b'=', descr),
        };
        let kind = *rest.as_bytes().first()?;
        let tail = rest.get(1..)?;
        let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
        let n: usize = if kind == b'O' { 8 } else { digits.parse().ok()? };
        let unit = tail[digits.len()..].trim_matches(['[', ']']).to_string();
        let size = if kind == b'U' { n.checked_mul(4)? } else { n };
        let known = match kind {
            b'b' | b'?' => size == 1,
            b'i' | b'u' => matches!(size, 1 | 2 | 4 | 8),
            b'f' => matches!(size, 2 | 4 | 8),
            b'c' => matches!(size, 8 | 16),
            b'M' | b'm' => size == 8,
            b'S' | b'a' | b'U' | b'V' => size <= 1 << 20,
            b'O' => true,
            _ => false,
        };
        known.then_some(Dtype { big: order == b'>', kind, size, unit })
    }

    /// The type as a person names it.
    fn name(&self) -> String {
        let bits = self.size * 8;
        match self.kind {
            b'b' | b'?' => "bool".into(),
            b'i' => format!("int{bits}"),
            b'u' => format!("uint{bits}"),
            b'f' => format!("float{bits}"),
            b'c' => format!("complex{bits}"),
            b'M' => format!("datetime64[{}]", self.unit),
            b'm' => format!("timedelta64[{}]", self.unit),
            b'S' | b'a' => format!("bytes[{}]", self.size),
            b'U' => format!("str[{}]", self.size / 4),
            b'V' => format!("void[{}]", self.size),
            _ => "object (pickled)".into(),
        }
    }

    /// One element, as written.
    fn shown(&self, b: &[u8]) -> String {
        let mut r = Rd::new(b);
        let int = |r: &mut Rd| r.uint(self.size, self.big).unwrap_or(0);
        let signed = |v: u64| {
            let shift = 64 - 8 * self.size.min(8) as u32;
            ((v << shift) as i64) >> shift
        };
        let float = |r: &mut Rd, size: usize| match size {
            2 => half(r.uint(2, self.big).unwrap_or(0) as u16),
            4 => f64::from(f32::from_bits(r.uint(4, self.big).unwrap_or(0) as u32)),
            _ => f64::from_bits(r.uint(8, self.big).unwrap_or(0)),
        };
        match self.kind {
            b'b' | b'?' => if b.first() == Some(&0) { "False" } else { "True" }.into(),
            b'i' => signed(int(&mut r)).to_string(),
            b'u' => int(&mut r).to_string(),
            b'f' => number(float(&mut r, self.size)),
            b'c' => {
                let (re, im) = (float(&mut r, self.size / 2), float(&mut r, self.size / 2));
                format!("{}{}{}j", number(re), if im.is_sign_negative() { "" } else { "+" }, number(im))
            }
            b'M' | b'm' => {
                let v = signed(int(&mut r));
                let secs = match self.unit.as_str() {
                    _ if v == i64::MIN => return "NaT".into(),
                    _ if self.kind == b'm' => None,
                    "D" => v.checked_mul(86_400),
                    "h" => v.checked_mul(3600),
                    "m" => v.checked_mul(60),
                    "s" => Some(v),
                    "ms" => Some(v.div_euclid(1000)),
                    "us" => Some(v.div_euclid(1_000_000)),
                    "ns" => Some(v.div_euclid(1_000_000_000)),
                    _ => None,
                };
                match secs {
                    Some(s) if self.unit == "D" => view_doc::utc(s).chars().take(10).collect(),
                    Some(s) => view_doc::utc(s),
                    None => format!("{v} {}", self.unit),
                }
            }
            b'S' | b'a' => crate::dkit::text(b),
            b'U' => b
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| if self.big { u32::from_be_bytes(*c) } else { u32::from_le_bytes(*c) })
                .take_while(|c| *c != 0)
                .map(|c| char::from_u32(c).unwrap_or('\u{fffd}'))
                .collect(),
            _ => b.iter().map(|c| format!("{c:02x}")).collect(),
        }
    }
}

/// A float as NumPy prints it: a whole one keeps its point.
fn number(f: f64) -> String {
    crate::dkit::float(f)
}

/// An IEEE half as a double.
fn half(h: u16) -> f64 {
    let (sign, exp, frac) = (if h >> 15 == 1 { -1.0 } else { 1.0 }, (h >> 10) & 0x1f, f64::from(h & 0x3ff));
    sign * match exp {
        0 => frac * 2f64.powi(-24),
        31 if frac == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        e => (1.0 + frac / 1024.0) * 2f64.powi(i32::from(e) - 15),
    }
}

/// A parsed array header and where its data starts.
struct Array<'a> {
    version: (u8, u8),
    /// The fields: one unnamed for a plain array.
    fields: Vec<(String, Dtype)>,
    descr: String,
    fortran: bool,
    shape: Vec<u64>,
    data: &'a [u8],
}

impl Array<'_> {
    fn item(&self) -> usize {
        self.fields.iter().map(|(_, d)| d.size).sum()
    }

    fn elements(&self) -> u128 {
        self.shape.iter().map(|d| u128::from(*d)).product()
    }

    fn object(&self) -> bool {
        self.fields.iter().any(|(_, d)| d.kind == b'O')
    }

    fn dtype(&self) -> String {
        match &self.fields[..] {
            [(name, d)] if name.is_empty() => d.name(),
            fields => {
                let parts: Vec<String> = fields.iter().map(|(n, d)| format!("{n}: {}", d.name())).collect();
                format!("record ({})", parts.join(", "))
            }
        }
    }

    fn dims(&self) -> String {
        let dims: Vec<String> = self.shape.iter().map(u64::to_string).collect();
        format!("[{}]", dims.join(", "))
    }

    /// Element `i` in storage order: one text per field.
    fn element(&self, i: usize) -> Option<Vec<String>> {
        let item = self.item();
        let b = self.data.get(i.checked_mul(item)?..i.checked_mul(item)?.checked_add(item)?)?;
        let mut at = 0;
        Some(
            self.fields
                .iter()
                .map(|(_, d)| {
                    at += d.size;
                    d.shown(&b[at - d.size..at])
                })
                .collect(),
        )
    }
}

/// The value after `'key':` in the header's dictionary.
fn after<'a>(header: &'a str, key: &str) -> Option<&'a str> {
    let at = header.find(&format!("'{key}'"))?;
    Some(header[at + key.len() + 2..].trim_start().strip_prefix(':')?.trim_start())
}

/// The quoted strings of a Python literal, in order, up to its closer.
fn quoted(s: &str) -> Vec<&str> {
    s.split('\'').skip(1).step_by(2).collect()
}

fn parse(b: &[u8]) -> Result<Array<'_>, String> {
    let rest = b.strip_prefix(b"\x93NUMPY").ok_or("not a NumPy array: its header is missing")?;
    let mut r = Rd::new(rest);
    let cut = || "its header is cut".to_string();
    let version = (r.u8().ok_or_else(cut)?, r.u8().ok_or_else(cut)?);
    let len = match version.0 {
        1 => usize::from(r.le16().ok_or_else(cut)?),
        2 | 3 => r.le32().ok_or_else(cut)? as usize,
        v => return Err(format!("format version {v} is not one this reader knows")),
    };
    let header = String::from_utf8_lossy(r.take(len).ok_or_else(cut)?).into_owned();
    let data = &rest[r.i..];
    let bad = |what: &str| format!("its header has no readable {what}: {}", header.trim());
    let descr = after(&header, "descr").ok_or_else(|| bad("descr"))?;
    let (fields, descr_text) = if descr.starts_with('[') {
        // A record: `[('name', '<i4'), ('x', '<f8', (2,)), …]`.
        let end = descr.find(']').ok_or_else(|| bad("descr"))?;
        let mut fields = Vec::new();
        for tuple in descr[1..end].split('(').skip(1) {
            if tuple.contains(')') && tuple.split(')').next().is_some_and(|t| t.matches(',').count() > 1) {
                return Err("a record with sub-array fields: its values are not decoded".into());
            }
            match quoted(tuple)[..] {
                [name, ty, ..] => fields.push((name.to_string(), Dtype::parse(ty).ok_or_else(|| bad("field type"))?)),
                // The shape tuple of a sub-array field opens another `(`.
                _ => return Err("a record with sub-array fields: its values are not decoded".into()),
            }
        }
        (fields, descr[..=end].to_string())
    } else {
        let ty = quoted(descr).first().copied().ok_or_else(|| bad("descr"))?;
        (vec![(String::new(), Dtype::parse(ty).ok_or_else(|| bad("descr"))?)], ty.to_string())
    };
    if fields.is_empty() || fields.len() > 4096 {
        return Err(bad("descr"));
    }
    let fortran = after(&header, "fortran_order").ok_or_else(|| bad("fortran_order"))?.starts_with("True");
    let shape = after(&header, "shape").and_then(|s| s.strip_prefix('(')).ok_or_else(|| bad("shape"))?;
    let shape: Vec<u64> = shape[..shape.find(')').ok_or_else(|| bad("shape"))?]
        .split(',')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        // Python 2 wrote a long as `1L`.
        .map(|d| d.trim_end_matches('L').parse().map_err(|_| bad("shape")))
        .collect::<Result<_, _>>()?;
    if shape.len() > 64 {
        return Err(bad("shape"));
    }
    Ok(Array { version, fields, descr: descr_text, fortran, shape, data })
}

fn npy_view(input: &Input) -> Result<View, String> {
    let a = parse(input.head)?;
    let elements = a.elements();
    let rank = a.shape.len();
    let record = a.fields.len() > 1 || !a.fields[0].0.is_empty();
    // How many elements the bytes in hand hold.
    let item = a.item();
    let held = a.data.len().checked_div(item).unwrap_or(0);
    let reach = usize::try_from(elements).unwrap_or(usize::MAX).min(held);
    let mut notes = Vec::new();
    let (columns, rows, total) = if a.object() {
        notes.push("an array of Python objects is a pickle: it is not loaded, so its values are not shown".to_string());
        (vec!["index".to_string(), "value".to_string()], Vec::new(), 0)
    } else if rank == 2 && !record {
        // A matrix: a row per first index, a column per second.
        let (n, m) = (a.shape[0] as usize, a.shape[1] as usize);
        let shown = m.min(COLUMNS);
        if m > shown {
            notes.push(format!("{m} columns: the first {shown} are shown"));
        }
        let at = |i: usize, j: usize| {
            if a.fortran { j.checked_mul(n)?.checked_add(i) } else { i.checked_mul(m)?.checked_add(j) }
        };
        let mut rows = Vec::new();
        'rows: for i in 0..n.min(ROW_CAP) {
            let mut row = vec![i.to_string()];
            for j in 0..shown {
                match at(i, j).filter(|e| *e < reach).and_then(|e| a.element(e)) {
                    Some(mut v) => row.push(v.pop().unwrap_or_default()),
                    None => break 'rows,
                }
            }
            rows.push(row);
        }
        let mut columns = vec!["row".to_string()];
        columns.extend((0..shown).map(|j| j.to_string()));
        (columns, rows, n)
    } else {
        // Anything else in storage order: each element under its index.
        if rank > 1 {
            notes.push(format!(
                "{rank} dimensions: the elements are listed in storage order ({}), each under its index",
                if a.fortran { "first index fastest" } else { "last index fastest" }
            ));
        }
        let index = |mut e: u64| -> String {
            if rank <= 1 {
                return e.to_string();
            }
            let mut parts = vec![0u64; rank];
            let order: Vec<usize> = if a.fortran { (0..rank).collect() } else { (0..rank).rev().collect() };
            for d in order {
                let n = a.shape[d].max(1);
                parts[d] = e % n;
                e /= n;
            }
            format!("({})", parts.iter().map(u64::to_string).collect::<Vec<_>>().join(", "))
        };
        let rows: Vec<Vec<String>> = (0..reach.min(ROW_CAP))
            .filter_map(|e| {
                let mut row = vec![index(e as u64)];
                row.extend(a.element(e)?);
                Some(row)
            })
            .collect();
        let mut columns = vec!["index".to_string()];
        if record {
            columns.extend(a.fields.iter().map(|(n, _)| n.clone()));
        } else {
            columns.push("value".into());
        }
        (columns, rows, usize::try_from(elements).unwrap_or(usize::MAX))
    };
    let expected = elements.saturating_mul(item as u128);
    let have = u128::from(input.size).saturating_sub((input.head.len() - a.data.len()) as u128);
    if !a.object() && have < expected {
        notes.push(format!(
            "the file is cut: its shape needs {} of values and it holds {}",
            util::size(expected.min(u128::from(u64::MAX)) as u64),
            util::size(have as u64)
        ));
    }
    let mut view = View::table(columns, rows, total)
        .meta("dtype", format!("{} ({})", a.dtype(), a.descr))
        .meta("shape", a.dims())
        .meta("elements", elements.to_string())
        .meta("order", if a.fortran { "Fortran (column-major)" } else { "C (row-major)" })
        .meta("format version", format!("{}.{}", a.version.0, a.version.1));
    view.summary = format!("{} {} · {}", a.dtype(), a.dims(), util::counted(total, "row", "rows"));
    view.notes.extend(notes);
    if let Some(cut) = input.cut_note() {
        view = view.note(cut);
    }
    Ok(view)
}

fn npz_view(input: &Input) -> Result<View, String> {
    if !input.whole() {
        return Err("an archive past 64 MB is not opened here: its arrays are too big to read whole".into());
    }
    let dir = crate::zip::zip_members(input.head).map_err(|e| format!("not a NumPy archive: {e}"))?;
    let mut nodes = Vec::new();
    let (mut arrays, mut values) = (0usize, 0u128);
    for m in dir.members.iter().filter(|m| m.name.ends_with(".npy")) {
        let name = m.name.trim_end_matches(".npy");
        match crate::zip::zip_read(input.head, &m.name).and_then(|bytes| {
            let a = parse(&bytes)?;
            let peek: Vec<String> = if a.object() {
                Vec::new()
            } else {
                (0..PEEK).map_while(|e| a.element(e)).map(|v| v.join(" · ")).collect()
            };
            Ok((a.dtype(), a.dims(), a.elements(), a.object(), peek))
        }) {
            Ok((dtype, dims, elements, object, peek)) => {
                arrays += 1;
                values = values.saturating_add(elements);
                nodes.push(Node::new(0, name, format!("{dtype} {dims}")));
                nodes.push(Node::new(1, "elements", elements.to_string()));
                nodes.push(Node::new(1, "stored", format!("{} ({} packed)", util::size(m.size), util::size(m.packed))));
                if object {
                    nodes.push(Node::new(1, "values", "Python objects (a pickle): not loaded"));
                } else {
                    let more = if elements > peek.len() as u128 { ", …" } else { "" };
                    nodes.push(Node::new(1, "values", format!("{}{more}", peek.join(", "))));
                }
            }
            Err(why) => nodes.push(Node::new(0, name, format!("not read: {why}"))),
        }
    }
    if arrays == 0 {
        return Err("not a NumPy archive: no array in it could be read".into());
    }
    let mut view = View::tree(nodes)
        .summary(format!("{} · {values} values", util::counted(arrays, "array", "arrays")))
        .meta("arrays", dir.count.to_string())
        .meta("values", values.to_string());
    if dir.count > dir.members.len() {
        view = view.note(format!("{} members: the first {} are read", dir.count, dir.members.len()));
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_name;
    use crate::schema::Body;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    /// A file as `numpy.save` writes it: version 1.0, the header padded.
    fn npy(header: &str, data: &[u8]) -> Vec<u8> {
        let mut h = header.to_string();
        while !(10 + h.len() + 1).is_multiple_of(64) {
            h.push(' ');
        }
        h.push('\n');
        [b"\x93NUMPY\x01\x00", &(h.len() as u16).to_le_bytes()[..], h.as_bytes(), data].concat()
    }

    fn table(bytes: &[u8]) -> (Vec<String>, Vec<Vec<String>>, usize, View) {
        let v = view("npy", &Input::of("a.npy", bytes)).unwrap().unwrap();
        let Body::Table { columns, rows, total, .. } = &v.body else { panic!("{:?}", v.body) };
        (columns.clone(), rows.clone(), *total, v)
    }

    /// The headers are the ones NumPy 1.26 writes (`numpy.save`); the
    /// values are what it holds for them.
    #[test]
    fn an_array_shows_its_values_by_its_shape() {
        let ints: Vec<u8> = (0..6i32).flat_map(i32::to_le_bytes).collect();
        let a = npy("{'descr': '<i4', 'fortran_order': False, 'shape': (2, 3), }", &ints);
        assert_eq!(detect_name(&a, "x.bin").format.id, "npy");
        let (columns, rows, total, v) = table(&a);
        assert_eq!(columns, ["row", "0", "1", "2"]);
        assert_eq!(rows, [["0", "0", "1", "2"], ["1", "3", "4", "5"]]);
        assert_eq!(total, 2);
        assert_eq!(v.summary, "int32 [2, 3] · 2 rows");
        // The same matrix stored column by column, big-endian doubles.
        let cols: Vec<u8> = [0.0f64, 3.0, 1.0, 4.0, 2.0, 5.0].iter().flat_map(|f| f.to_be_bytes()).collect();
        let f = npy("{'descr': '>f8', 'fortran_order': True, 'shape': (2, 3), }", &cols);
        assert_eq!(table(&f).1, [["0", "0.0", "1.0", "2.0"], ["1", "3.0", "4.0", "5.0"]]);
        // A record array: a column per field.
        let rec = hex("01000000204061620300000090406300");
        let s = npy(
            "{'descr': [('id', '<i2'), ('x', '<f4'), ('s', '|S2')], 'fortran_order': False, 'shape': (2,), }",
            &rec,
        );
        let (columns, rows, ..) = table(&s);
        assert_eq!(columns, ["index", "id", "x", "s"]);
        assert_eq!(rows, [["0", "1", "2.5", "ab"], ["1", "3", "4.5", "c"]]);
        // Text, dates, booleans, a complex scalar, halves.
        let u =
            npy("{'descr': '<U2', 'fortran_order': False, 'shape': (2,), }", &hex("68000000690000007e01000078000000"));
        assert_eq!(table(&u).1, [["0", "hi"], ["1", "\u{17e}x"]]);
        let d = npy(
            "{'descr': '<M8[D]', 'fortran_order': False, 'shape': (2,), }",
            &hex("0c4d0000000000000000000000000000"),
        );
        assert_eq!(table(&d).1, [["0", "2024-01-02"], ["1", "1970-01-01"]]);
        let b = npy("{'descr': '|b1', 'fortran_order': False, 'shape': (2,), }", &[1, 0]);
        assert_eq!(table(&b).1, [["0", "True"], ["1", "False"]]);
        let c =
            npy("{'descr': '<c16', 'fortran_order': False, 'shape': (), }", &hex("000000000000f03f0000000000000040"));
        assert_eq!(table(&c).1, [["0", "1.0+2.0j"]]);
        let h = npy("{'descr': '<f2', 'fortran_order': False, 'shape': (2,), }", &hex("003e00c0"));
        assert_eq!(table(&h).1, [["0", "1.5"], ["1", "-2.0"]]);
        // Three dimensions: each element under its index.
        let old = npy("{'descr': '<i4', 'fortran_order': False, 'shape': (1L,), }", &[7, 0, 0, 0]);
        assert_eq!(parse(&old).unwrap().shape, [1]);
        let t = npy("{'descr': '|u1', 'fortran_order': False, 'shape': (2, 1, 2), }", &[1, 2, 3, 4]);
        let (_, rows, _, v) = table(&t);
        assert_eq!(rows[3], ["(1, 0, 1)", "4"]);
        assert!(v.notes.iter().any(|n| n.contains("storage order")));
    }

    #[test]
    fn a_lying_or_cut_array_is_said_not_indexed_past() {
        // A shape of billions over four bytes; objects; a broken header.
        let a = npy("{'descr': '<i4', 'fortran_order': False, 'shape': (4000000000, 4000000000), }", &[1, 0, 0, 0]);
        let (_, rows, _, v) = table(&a);
        assert!(rows.is_empty() && v.notes.iter().any(|n| n.contains("the file is cut")), "{:?}", v.notes);
        let o = npy("{'descr': '|O', 'fortran_order': False, 'shape': (2,), }", b"\x80\x04cos\nsystem\n");
        let (_, rows, _, v) = table(&o);
        assert!(rows.is_empty() && v.notes.iter().any(|n| n.contains("not loaded")));
        for bad in [
            &b"\x93NUMPY\x01\x00\xff\xff{"[..],
            b"\x93NUMPY\x09\x00\x02\x00{}",
            b"\x93NUMPY\x01\x00\x02\x00{}",
            b"hello\n",
        ] {
            assert!(view("npy", &Input::of("x", bad)).unwrap().is_err());
        }
        let z = npy("{'descr': '<V0', 'fortran_order': False, 'shape': (3,), }", &[]);
        _ = view("npy", &Input::of("x", &z)).unwrap();
        let sub = npy("{'descr': [('c', '<f4', (2,))], 'fortran_order': False, 'shape': (1,), }", &[0; 8]);
        assert!(view("npy", &Input::of("x", &sub)).unwrap().unwrap_err().contains("sub-array"));
        for n in 0..a.len() {
            _ = view("npy", &Input::of("x", &a[..n])).unwrap();
        }
    }

    /// The bytes are `numpy.savez_compressed(first=arange(3, uint8),
    /// second=[[1.5, 2.5]])` from NumPy 1.26.
    #[test]
    fn an_archive_lists_its_arrays() {
        let z = hex(
            "504b03042d00000008000000210048ea66ecffffffffffffffff0900140066697273742e6e707901001000830000000000000047\
             000000000000009bec17ea1b10c9c850c650ad9e925a9c5ca46ea5a05e536aa8aea3a09e965f54529498179f5f94920a12774bcc\
             294e058a17672416a402f91ac63a9a3a0ab50a14002e06462600504b03042d000000080000002100519e65f7ffffffffffffffff\
             0a0014007365636f6e642e6e70790100100090000000000000004e000000000000009bec17ea1b10c9c850c650ad9e925a9c5ca4\
             6ea5a06e9366a1aea3a09e965f54529498179f5f94920a12774bcc294e058a17672416a402f91a863a0a469a3a0ab50a64032e06\
             30f8610fa1591c00504b01022d032d00000008000000210048ea66ec470000008300000009000000000000000000000080010000\
             000066697273742e6e7079504b01022d032d000000080000002100519e65f74e000000900000000a000000000000000000000080\
             01820000007365636f6e642e6e7079504b050600000000020002006f0000000c0100000000",
        );
        assert_eq!(detect_name(&z, "weights.zip").format.id, "npz");
        let v = view("npz", &Input::of("a.npz", &z)).unwrap().unwrap();
        let Body::Tree { nodes } = &v.body else { panic!("{:?}", v.body) };
        let flat: Vec<(usize, &str, &str)> =
            nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect();
        assert!(flat.contains(&(0, "first", "uint8 [3]")) && flat.contains(&(1, "values", "0, 1, 2")), "{flat:?}");
        assert!(
            flat.contains(&(0, "second", "float64 [1, 2]")) && flat.contains(&(1, "values", "1.5, 2.5")),
            "{flat:?}"
        );
        assert_eq!(v.summary, "2 arrays · 5 values");
        assert!(view("npz", &Input::of("x", b"hello\n")).unwrap().is_err());
        assert!(zip(&["a.npy", "b.txt"], b"").is_none() && zip(&[], b"").is_none());
    }
}
