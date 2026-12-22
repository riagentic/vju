//! MATLAB's MAT-files: the variables as a tree, each with its class,
//! its size and its values (a matrix by its first rows, text as text,
//! a struct by its fields, a cell array by its cells). Level 5 files are
//! read with their compressed variables inflated, level 4 files by their
//! plain headers; a 7.3 file is HDF5 and is read as that. Every size is
//! checked, nesting and node counts are capped.

use crate::dkit::{Answer, DEPTH, Input, NODE_CAP, Rd, View, float, float32};
use crate::schema::{Body, Node};
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["mat"];

/// The rows and columns shown of a matrix, and the cells of a cell array.
const ROWS: usize = 6;
const COLS: usize = 8;
const CELLS: usize = 64;

/// The most one compressed variable may inflate to.
const VAR_CAP: u64 = 256 * 1024 * 1024;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    (id == "mat").then(|| tree(input))
}

/// Whether `head` opens a level 5 file: the version and the byte-order
/// mark that end its 128-byte header.
fn level5(head: &[u8]) -> Option<bool> {
    match head.get(124..128)? {
        [0, 1, b'I', b'M'] => Some(false),
        [1, 0, b'M', b'I'] => Some(true),
        _ => None,
    }
    .filter(|_| head[..4].iter().all(|b| *b != 0))
}

/// By signature: a level 5 header.
pub fn magic(head: &[u8]) -> Option<Hit> {
    level5(head).map(|_| ("mat", "MAT-file header"))
}

/// What is gathered while the variables are walked.
struct Out {
    nodes: Vec<Node>,
    total: usize,
    notes: Vec<String>,
}

impl Out {
    fn push(&mut self, depth: usize, label: impl Into<String>, value: impl Into<String>) {
        self.total += 1;
        if self.nodes.len() < NODE_CAP {
            self.nodes.push(Node::new(depth, label, value));
        }
    }

    fn note(&mut self, why: &str) {
        if !self.notes.iter().any(|n| n == why) && self.notes.len() < 8 {
            self.notes.push(why.to_string());
        }
    }
}

/// One data element: its type and its bytes.
struct El<'a> {
    ty: u32,
    data: &'a [u8],
}

/// The next element, past its padding.
fn element<'a>(r: &mut Rd<'a>, big: bool) -> Option<El<'a>> {
    let word = r.uint(4, big)? as u32;
    if word >> 16 != 0 {
        // The small form: type and size share the first word.
        let (ty, n) = (word & 0xffff, (word >> 16) as usize);
        let data = r.take(4)?.get(..n)?;
        return Some(El { ty, data });
    }
    let n = r.uint(4, big)? as usize;
    let data = r.take(n)?;
    if word != 15 {
        let pad = n.wrapping_neg() & 7;
        r.skip(pad.min(r.left()))?;
    }
    Some(El { ty: word, data })
}

/// The bytes one value of a stored type takes.
fn width(ty: u32) -> Option<usize> {
    Some(match ty {
        1 | 2 | 16 => 1,
        3 | 4 | 17 => 2,
        5..=7 | 18 => 4,
        9 | 12 | 13 => 8,
        _ => return None,
    })
}

/// Value `i` of an element's numbers.
fn number(e: &El, i: usize, big: bool) -> Option<String> {
    let w = width(e.ty)?;
    let b = e.data.get(i.checked_mul(w)?..i.checked_mul(w)?.checked_add(w)?)?;
    let v = Rd::new(b).uint(w, big)?;
    Some(match e.ty {
        1 => (v as u8 as i8).to_string(),
        3 => (v as u16 as i16).to_string(),
        5 => (v as u32 as i32).to_string(),
        12 => (v as i64).to_string(),
        7 => float32(f32::from_bits(v as u32)),
        9 => float(f64::from_bits(v)),
        _ => v.to_string(),
    })
}

/// Value `i` as a count or an index.
fn whole(e: &El, i: usize, big: bool) -> Option<usize> {
    let w = width(e.ty)?;
    let b = e.data.get(i.checked_mul(w)?..i.checked_mul(w)?.checked_add(w)?)?;
    usize::try_from(Rd::new(b).uint(w, big)?).ok()
}

fn class_name(class: u32) -> &'static str {
    match class {
        1 => "cell",
        2 => "struct",
        3 => "object",
        4 => "char",
        5 => "sparse",
        6 => "double",
        7 => "single",
        8 => "int8",
        9 => "uint8",
        10 => "int16",
        11 => "uint16",
        12 => "int32",
        13 => "uint32",
        14 => "int64",
        15 => "uint64",
        16 => "function handle",
        17 => "opaque",
        _ => "unknown",
    }
}

fn size(dims: &[usize]) -> String {
    dims.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(" × ")
}

/// A value of the real part and, when there is one, the imaginary.
fn complex(re: &El, im: Option<&El>, i: usize, big: bool, logical: bool) -> String {
    let real = number(re, i, big).unwrap_or_else(|| "?".to_string());
    match im.and_then(|im| number(im, i, big)) {
        Some(im) if im.starts_with('-') => format!("{real} - {}i", &im[1..]),
        Some(im) => format!("{real} + {im}i"),
        None if logical => (real != "0").to_string(),
        None => real,
    }
}

/// A character array's rows as text.
fn chars(e: &El, dims: &[usize], big: bool) -> Vec<String> {
    let (rows, cols) = (dims.first().copied().unwrap_or(0), dims.get(1).copied().unwrap_or(0));
    if e.ty == 16 {
        // UTF-8 is not one value a character: the text is kept whole.
        return vec![String::from_utf8_lossy(e.data).into_owned()];
    }
    (0..rows.min(ROWS))
        .map(|i| {
            let units: Vec<u32> =
                (0..cols.min(4096)).filter_map(|j| whole(e, i + j * rows, big).map(|v| v as u32)).collect();
            if e.ty == 17 || e.ty == 4 || e.ty == 3 {
                char::decode_utf16(units.iter().map(|u| *u as u16)).map(|c| c.unwrap_or('\u{fffd}')).collect()
            } else {
                units.iter().map(|u| char::from_u32(*u).unwrap_or('\u{fffd}')).collect()
            }
        })
        .collect()
}

/// The numbers of an array as nodes: one line for a vector, the first
/// rows for a matrix.
fn numbers(out: &mut Out, depth: usize, dims: &[usize], re: &El, im: Option<&El>, big: bool, logical: bool) {
    let count = dims.iter().fold(1usize, |a, d| a.saturating_mul(*d));
    let (rows, cols) = (dims.first().copied().unwrap_or(0), dims.get(1).copied().unwrap_or(0));
    let line = |idx: &mut dyn Iterator<Item = usize>| {
        idx.map(|i| complex(re, im, i, big, logical)).collect::<Vec<_>>().join(", ")
    };
    if dims.len() == 2 && rows > 1 && cols > 1 {
        for i in 0..rows.min(ROWS) {
            let more = if cols > COLS { ", …" } else { "" };
            out.push(
                depth,
                format!("row {}", i + 1),
                format!("{}{more}", line(&mut (0..cols.min(COLS)).map(|j| i + j * rows))),
            );
        }
        if rows > ROWS {
            out.push(depth, "…", format!("{} more rows", rows - ROWS));
        }
    } else if count > 0 {
        let more = if count > COLS { ", …" } else { "" };
        out.push(depth, "values", format!("{}{more}", line(&mut (0..count.min(COLS)))));
    }
}

/// One matrix element's bytes as nodes under `label` (its own name when
/// `None`).
fn matrix(out: &mut Out, b: &[u8], big: bool, depth: usize, label: Option<String>) -> Option<()> {
    if out.nodes.len() >= NODE_CAP {
        out.total += 1;
        return Some(());
    }
    let mut r = Rd::new(b);
    if r.eof() {
        // An empty element: a cell or a field that holds nothing.
        out.push(depth, label.unwrap_or_default(), "empty");
        return Some(());
    }
    let flags = element(&mut r, big)?;
    let word = whole(&El { ty: 6, data: flags.data }, 0, big)? as u32;
    let (class, bits) = (word & 0xff, word >> 8);
    let dims_el = element(&mut r, big)?;
    let dims: Vec<usize> =
        (0..dims_el.data.len() / 4).map(|i| whole(&El { ty: 5, data: dims_el.data }, i, big)).collect::<Option<_>>()?;
    let name = String::from_utf8_lossy(element(&mut r, big)?.data).into_owned();
    let label = label.unwrap_or(name);
    let count = dims.iter().fold(1usize, |a, d| a.saturating_mul(*d));
    let mut what = format!("{} · {}", class_name(class), size(&dims));
    for (bit, word) in [(0x08, "complex"), (0x04, "global"), (0x02, "logical")] {
        if bits & bit != 0 {
            what.push_str(&format!(" · {word}"));
        }
    }
    let logical = bits & 0x02 != 0;
    match class {
        4 => {
            let e = element(&mut r, big)?;
            let rows = chars(&e, &dims, big);
            if rows.len() == 1 {
                out.push(depth, label, format!("{:?}  ({what})", rows[0]));
            } else {
                out.push(depth, label, what);
                for (i, row) in rows.iter().enumerate() {
                    out.push(depth + 1, format!("row {}", i + 1), format!("{row:?}"));
                }
            }
        }
        6..=15 => {
            let re = element(&mut r, big)?;
            let im = if bits & 0x08 != 0 { element(&mut r, big) } else { None };
            if count == 1 {
                out.push(depth, label, format!("{}  ({what})", complex(&re, im.as_ref(), 0, big, logical)));
            } else {
                out.push(depth, label, what);
                numbers(out, depth + 1, &dims, &re, im.as_ref(), big, logical);
            }
        }
        5 => {
            let (ir, jc, re) = (element(&mut r, big)?, element(&mut r, big)?, element(&mut r, big)?);
            let im = if bits & 0x08 != 0 { element(&mut r, big) } else { None };
            let cols = dims.get(1).copied().unwrap_or(0);
            let nnz = whole(&jc, cols, big).unwrap_or(0);
            out.push(depth, label, format!("{what} · {}", util::counted(nnz, "nonzero", "nonzeros")));
            let mut col = 0usize;
            for k in 0..nnz.min(COLS) {
                while col < cols && whole(&jc, col + 1, big).is_some_and(|end| end <= k) {
                    col += 1;
                }
                let row = whole(&ir, k, big)?;
                out.push(depth + 1, format!("({}, {})", row + 1, col + 1), complex(&re, im.as_ref(), k, big, logical));
            }
            if nnz > COLS {
                out.push(depth + 1, "…", format!("{} more", nnz - COLS));
            }
        }
        1 => {
            out.push(depth, label, what);
            if depth + 1 >= DEPTH {
                out.note("cells nested deeper than is shown");
                return Some(());
            }
            for i in 0..count {
                let Some(e) = element(&mut r, big) else { break };
                if i < CELLS {
                    matrix(out, e.data, big, depth + 1, Some(format!("{{{}}}", i + 1)));
                }
            }
            if count > CELLS {
                out.push(depth + 1, "…", format!("{} more cells", count - CELLS));
            }
        }
        2 | 3 => {
            if class == 3 {
                let of = String::from_utf8_lossy(element(&mut r, big)?.data).into_owned();
                what = format!("object of {of} · {}", size(&dims));
            }
            let len = whole(&element(&mut r, big)?, 0, big)?;
            let names_el = element(&mut r, big)?;
            let names: Vec<String> =
                if len == 0 { Vec::new() } else { names_el.data.chunks(len).map(crate::dkit::text).collect() };
            out.push(depth, label, format!("{what} · {}", util::counted(names.len(), "field", "fields")));
            if depth + 1 >= DEPTH {
                out.note("structs nested deeper than is shown");
                return Some(());
            }
            'all: for i in 0..count {
                for name in &names {
                    let Some(e) = element(&mut r, big) else { break 'all };
                    if i < CELLS {
                        let label = if count == 1 { name.clone() } else { format!("({}).{name}", i + 1) };
                        matrix(out, e.data, big, depth + 1, Some(label));
                    }
                }
            }
            if count > CELLS {
                out.push(depth + 1, "…", format!("{} more elements", count - CELLS));
            }
        }
        _ => out.push(depth, label, what),
    }
    Some(())
}

/// A level 5 file's variables.
fn level5_tree(input: &Input, big: bool, out: &mut Out) -> usize {
    use std::io::Read as _;
    let b = input.head;
    let (mut at, mut vars) = (128usize, 0usize);
    while at + 8 <= b.len() {
        let mut r = Rd::at(b, at);
        let Some(e) = element(&mut r, big) else {
            out.note("the last variable is cut short");
            break;
        };
        at = r.i;
        vars += 1;
        match e.ty {
            15 => {
                let mut plain = Vec::new();
                let read = flate2::read::ZlibDecoder::new(e.data).take(VAR_CAP).read_to_end(&mut plain);
                if read.is_err() && plain.is_empty() {
                    out.push(0, "?", "a compressed variable that does not inflate");
                    continue;
                }
                if read.is_err() {
                    out.note("a compressed variable is damaged: what inflated of it is shown");
                }
                let inner = element(&mut Rd::new(&plain), big);
                if inner.and_then(|inner| matrix(out, inner.data, big, 0, None)).is_none() {
                    out.push(0, "?", "a variable that cannot be read");
                }
            }
            14 => {
                if matrix(out, e.data, big, 0, None).is_none() {
                    out.push(0, "?", "a variable that cannot be read");
                }
            }
            other => out.push(0, "?", format!("an element of type {other}")),
        }
    }
    vars
}

/// A level 4 file's variables: `None` when the bytes are no such file.
fn level4_tree(b: &[u8], out: &mut Out) -> Option<usize> {
    let (mut at, mut vars) = (0usize, 0usize);
    while at < b.len() {
        let head = b.get(at..at + 20)?;
        let big = head[0] == 0 && head[1] == 0 && (head[2] != 0 || head[3] != 0);
        let mut r = Rd::new(head);
        let (mopt, rows, cols, imag, namlen) = (
            r.uint(4, big)?,
            r.uint(4, big)? as usize,
            r.uint(4, big)? as usize,
            r.uint(4, big)?,
            r.uint(4, big)? as usize,
        );
        let (m, o, p, t) = (mopt / 1000, mopt / 100 % 10, mopt / 10 % 10, mopt % 10);
        if m > 1 || o != 0 || p > 5 || t > 2 || imag > 1 || namlen == 0 || namlen > 64 {
            return None;
        }
        let name = crate::dkit::text(b.get(at + 20..at + 20 + namlen)?);
        let ty = [9u32, 7, 5, 3, 4, 2][p as usize];
        let count = rows.checked_mul(cols)?;
        let bytes = count.checked_mul(width(ty)?)?;
        let start = at + 20 + namlen;
        let re = El { ty, data: b.get(start..start.checked_add(bytes)?)? };
        let im = if imag == 1 {
            Some(El { ty, data: b.get(start + bytes..(start + bytes).checked_add(bytes)?)? })
        } else {
            None
        };
        at = start + bytes * if imag == 1 { 2 } else { 1 };
        vars += 1;
        let dims = [rows, cols];
        let what =
            format!("{} · {}", ["double", "single", "int32", "int16", "uint16", "uint8"][p as usize], size(&dims));
        match t {
            1 => {
                // Text is stored as numbers, one a character.
                let text: Vec<String> = (0..rows.min(ROWS))
                    .map(|i| {
                        (0..cols.min(4096))
                            .filter_map(|j| number(&re, i + j * rows, big)?.parse::<f64>().ok())
                            .filter_map(|c| char::from_u32(c as u32))
                            .collect()
                    })
                    .collect();
                out.push(0, name, format!("{:?}  (text · {})", text.join("\n"), size(&dims)));
            }
            2 => {
                out.push(0, name, format!("sparse · {} rows of row, column, value", rows.saturating_sub(1)));
                numbers(out, 1, &dims, &re, None, big, false);
            }
            _ if count == 1 => out.push(0, name, format!("{}  ({what})", complex(&re, im.as_ref(), 0, big, false))),
            _ => {
                out.push(0, name, format!("{what}{}", if imag == 1 { " · complex" } else { "" }));
                numbers(out, 1, &dims, &re, im.as_ref(), big, false);
            }
        }
    }
    (vars > 0).then_some(vars)
}

/// The file as its variables.
fn tree(input: &Input) -> Result<View, String> {
    let b = input.head;
    if b.get(512..520) == Some(crate::hdf5::SIG) || b.starts_with(crate::hdf5::SIG) {
        // MATLAB 7.3 writes HDF5.
        return crate::hdf5::tree(input);
    }
    let mut out = Out { nodes: Vec::new(), total: 0, notes: Vec::new() };
    let (vars, level, by) = match level5(b) {
        Some(big) => {
            let by = crate::dkit::text(&b[..116]).trim().to_string();
            (level5_tree(input, big, &mut out), "5", by)
        }
        None => match level4_tree(b, &mut out) {
            Some(vars) => (vars, "4", String::new()),
            None => return Err("no MAT-file header".to_string()),
        },
    };
    let total = out.total;
    let mut view = View::new(Body::Tree { nodes: out.nodes })
        .summary(util::counted(vars, "variable", "variables"))
        .meta("level", level);
    if !by.is_empty() {
        view = view.meta("written by", by);
    }
    if total > NODE_CAP {
        view = view.note(format!("{total} entries: the first {NODE_CAP} are shown"));
    }
    for n in out.notes {
        view = view.note(n);
    }
    if let Some(note) = input.cut_note() {
        view = view.note(note);
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A data element: its tag, its bytes and its padding.
    fn el(ty: u32, data: &[u8]) -> Vec<u8> {
        let mut out = ty.to_le_bytes().to_vec();
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out.resize(out.len() + (data.len().wrapping_neg() & 7), 0);
        out
    }

    fn i32s(v: &[i32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    /// A matrix element of `class` named `name`, with `rest` after its name.
    fn mat(class: u32, dims: &[i32], name: &str, rest: &[u8]) -> Vec<u8> {
        let mut body = el(6, &[class.to_le_bytes(), [0; 4]].concat());
        body.extend(el(5, &i32s(dims)));
        body.extend(el(1, name.as_bytes()));
        body.extend(rest);
        el(14, &body)
    }

    fn sample() -> Vec<u8> {
        let mut b = vec![b' '; 128];
        b[..19].copy_from_slice(b"MATLAB 5.0 MAT-file");
        b[124..128].copy_from_slice(&[0, 1, b'I', b'M']);
        let doubles: Vec<u8> = [1.0f64, 3.0, 2.0, 4.5].iter().flat_map(|x| x.to_le_bytes()).collect();
        b.extend(mat(6, &[2, 2], "m", &el(9, &doubles)));
        let text: Vec<u8> = "héllo".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        b.extend(mat(4, &[1, 5], "t", &el(4, &text)));
        // A struct with one field, compressed as MATLAB compresses variables.
        let mut fields = el(5, &i32s(&[8]));
        fields.extend(el(1, b"count\0\0\0"));
        fields.extend(mat(12, &[1, 1], "", &el(5, &i32s(&[-7]))));
        let plain = mat(2, &[1, 1], "s", &fields);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut z, &plain).unwrap();
        let packed = z.finish().unwrap();
        b.extend(15u32.to_le_bytes());
        b.extend((packed.len() as u32).to_le_bytes());
        b.extend(packed);
        b
    }

    fn nodes(b: &[u8]) -> Vec<(usize, String, String)> {
        match tree(&Input::of("x.mat", b)).unwrap().body {
            Body::Tree { nodes } => nodes.into_iter().map(|n| (n.depth, n.label, n.value)).collect(),
            _ => panic!("not a tree"),
        }
    }

    #[test]
    fn a_level_5_file_is_its_variables() {
        let b = sample();
        assert_eq!(crate::detect::detect_name(&b, "x.dat").format.id, "mat");
        assert_eq!(tree(&Input::of("x.mat", &b)).unwrap().summary, "3 variables");
        let n = nodes(&b);
        let want = [
            (0, "m", "double · 2 × 2"),
            (1, "row 1", "1.0, 2.0"),
            (1, "row 2", "3.0, 4.5"),
            (0, "t", "\"héllo\"  (char · 1 × 5)"),
            (0, "s", "struct · 1 × 1 · 1 field"),
            (1, "count", "-7  (int32 · 1 × 1)"),
        ];
        assert_eq!(n.iter().map(|n| (n.0, n.1.as_str(), n.2.as_str())).collect::<Vec<_>>(), want);
    }

    #[test]
    fn a_level_4_file_is_its_matrices() {
        let mut b = Vec::new();
        for v in [0u32, 1, 3, 0, 2] {
            b.extend(v.to_le_bytes());
        }
        b.extend(b"v\0");
        for x in [1.5f64, -2.0, 3.0] {
            b.extend(x.to_le_bytes());
        }
        let n = nodes(&b);
        assert_eq!(n[0], (0, "v".to_string(), "double · 1 × 3".to_string()));
        assert_eq!(n[1], (1, "values".to_string(), "1.5, -2.0, 3.0".to_string()));
        assert!(tree(&Input::of("x.mat", b"not a mat file at all, just words")).is_err());
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        let b = sample();
        for end in 0..b.len() {
            let _ = tree(&Input::of("x.mat", &b[..end]));
        }
        for at in 0..b.len() {
            for v in [0xff, 0x7f, 0x00] {
                let mut m = b.clone();
                m[at] = v;
                let _ = tree(&Input::of("x.mat", &m));
            }
        }
    }
}
