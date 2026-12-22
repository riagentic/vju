//! Stata's `.dta`: the observations as a table, in every layout from
//! format 102 to the tagged formats 117–119. Variable and value labels,
//! long strings (strL), dates and missing values are followed; every
//! offset and count is checked.

use crate::dkit::{Answer, Input, ROW_CAP, Rd, View, float32};
use crate::lake;
use crate::sig::Hit;
use crate::util;
use std::collections::HashMap;

/// The formats this module reads.
pub const IDS: &[&str] = &["dta"];

/// Days from Stata's day zero (1 January 1960) to 1970.
const EPOCH_DAYS: i64 = 3653;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    (id == "dta").then(|| table(input))
}

/// By signature: the tagged formats' opening, or an older header whose
/// every byte agrees.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(b"<stata_dta><header><release>") {
        return Some(("dta", "Stata header"));
    }
    let old = head.len() > 109
        && matches!(head[0], 102..=105 | 108 | 110..=115)
        && matches!(head[1], 1 | 2)
        && head[2] == 1
        && head[3] == 0
        // The label ends in a NUL, and the time stamp reads `dd Mon yyyy hh:mm`.
        && (head[0] < 108 || (head[90] == 0 && head[10..90].iter().all(|b| *b == 0 || *b >= 0x20)));
    old.then_some(("dta", "Stata header"))
}

/// How a variable is stored.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Str(usize),
    StrL,
    Byte,
    Int,
    Long,
    Float,
    Double,
}

impl Kind {
    fn width(self) -> usize {
        match self {
            Kind::Str(n) => n,
            Kind::StrL | Kind::Double => 8,
            Kind::Byte => 1,
            Kind::Int => 2,
            Kind::Long | Kind::Float => 4,
        }
    }

    fn name(self) -> String {
        match self {
            Kind::Str(n) => format!("str{n}"),
            Kind::StrL => "strL".into(),
            Kind::Byte => "byte".into(),
            Kind::Int => "int".into(),
            Kind::Long => "long".into(),
            Kind::Float => "float".into(),
            Kind::Double => "double".into(),
        }
    }
}

/// The file's layout, as its header describes it.
struct Layout<'a> {
    version: u32,
    big: bool,
    nobs: u64,
    kinds: Vec<Kind>,
    names: Vec<String>,
    formats: Vec<String>,
    label_names: Vec<String>,
    labels: Vec<String>,
    data_label: String,
    stamp: String,
    data_at: u64,
    /// Where the long strings and the value labels start, and end.
    strls: Option<(u64, u64)>,
    value_labels: Option<(u64, u64)>,
    input: &'a Input<'a>,
}

fn cut() -> String {
    "the header is cut".to_string()
}

/// `count` texts of `width` bytes each, NUL-ended.
fn texts(b: &[u8], count: usize, width: usize, utf8: bool) -> Option<Vec<String>> {
    let all = b.get(..count.checked_mul(width)?)?;
    Some(all.chunks(width).map(|c| lake::text(&c[..c.iter().position(|x| *x == 0).unwrap_or(c.len())], utf8)).collect())
}

/// The layout of a tagged file (formats 117–119).
fn tagged<'a>(input: &'a Input<'a>) -> Result<Layout<'a>, String> {
    let b = input.head;
    let mut r = Rd::new(b);
    let tag = |r: &mut Rd, t: &[u8]| {
        if r.take(t.len()) == Some(t) {
            Ok(())
        } else {
            Err(format!("a header without its {}", String::from_utf8_lossy(t)))
        }
    };
    tag(&mut r, b"<stata_dta><header><release>")?;
    let version: u32 =
        std::str::from_utf8(r.take(3).ok_or_else(cut)?).ok().and_then(|v| v.parse().ok()).ok_or_else(cut)?;
    if !(117..=121).contains(&version) {
        return Err(format!("format {version}: not one this reads"));
    }
    tag(&mut r, b"</release><byteorder>")?;
    let big = r.take(3).ok_or_else(cut)? == b"MSF";
    tag(&mut r, b"</byteorder><K>")?;
    let nvar = r.uint(if version >= 119 { 4 } else { 2 }, big).ok_or_else(cut)? as usize;
    tag(&mut r, b"</K><N>")?;
    let nobs = r.uint(if version >= 118 { 8 } else { 4 }, big).ok_or_else(cut)?;
    tag(&mut r, b"</N><label>")?;
    let n = r.uint(if version >= 118 { 2 } else { 1 }, big).ok_or_else(cut)? as usize;
    let utf8 = version >= 118;
    let data_label = lake::text(r.take(n).ok_or_else(cut)?, utf8);
    tag(&mut r, b"</label><timestamp>")?;
    let n = usize::from(r.u8().ok_or_else(cut)?);
    let stamp = lake::text(r.take(n).ok_or_else(cut)?, utf8);
    tag(&mut r, b"</timestamp></header><map>")?;
    let map: Vec<u64> = (0..14).map(|_| r.uint(8, big)).collect::<Option<_>>().ok_or_else(cut)?;
    // Each section starts past its opening tag.
    let section = |i: usize, tag: &str, n: usize| -> Result<&'a [u8], String> {
        input
            .at(map[i].checked_add(tag.len() as u64).ok_or_else(cut)?, n)
            .ok_or_else(|| format!("the {tag} section lies outside the file"))
    };
    let (name_w, fmt_w, label_w) = if utf8 { (129, 57, 321) } else { (33, 49, 81) };
    let size = |w: usize| nvar.checked_mul(w).ok_or_else(cut);
    let types = section(2, "<variable_types>", size(2)?)?;
    let kinds = types
        .chunks(2)
        .map(|c| {
            let t = Rd::new(c).uint(2, big).unwrap_or(0);
            Ok(match t {
                1..=2045 => Kind::Str(t as usize),
                32768 => Kind::StrL,
                65526 => Kind::Double,
                65527 => Kind::Float,
                65528 => Kind::Long,
                65529 => Kind::Int,
                65530 => Kind::Byte,
                other => return Err(format!("a variable of unknown type {other}")),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Layout {
        version,
        big,
        nobs,
        kinds,
        names: texts(section(3, "<varnames>", size(name_w)?)?, nvar, name_w, utf8).ok_or_else(cut)?,
        formats: texts(section(5, "<formats>", size(fmt_w)?)?, nvar, fmt_w, utf8).ok_or_else(cut)?,
        label_names: texts(section(6, "<value_label_names>", size(name_w)?)?, nvar, name_w, utf8).ok_or_else(cut)?,
        labels: texts(section(7, "<variable_labels>", size(label_w)?)?, nvar, label_w, utf8).ok_or_else(cut)?,
        data_label,
        stamp,
        data_at: map[9].saturating_add(6),
        strls: Some((map[10].saturating_add(7), map[11])),
        value_labels: Some((map[11].saturating_add(14), map[12])),
        input,
    })
}

/// The layout of an older file (formats 102–115).
fn plain<'a>(input: &'a Input<'a>) -> Result<Layout<'a>, String> {
    let b = input.head;
    let version = u32::from(*b.first().ok_or_else(cut)?);
    let big = b.get(1) == Some(&1);
    let mut r = Rd::at(b, 4);
    let nvar = r.uint(2, big).ok_or_else(cut)? as usize;
    let nobs = r.uint(4, big).ok_or_else(cut)?;
    let label_w = if version >= 108 { 81 } else { 32 };
    let data_label = lake::text(crate::dkit::text(r.take(label_w).ok_or_else(cut)?).as_bytes(), false);
    let stamp = if version >= 105 { crate::dkit::text(r.take(18).ok_or_else(cut)?) } else { String::new() };
    let types = r.take(nvar).ok_or_else(cut)?;
    let kinds = types
        .iter()
        .map(|t| {
            Ok(match (*t, version >= 111) {
                (251, true) | (b'b', false) => Kind::Byte,
                (252, true) | (b'i', false) => Kind::Int,
                (253, true) | (b'l', false) => Kind::Long,
                (254, true) | (b'f', false) => Kind::Float,
                (255, true) | (b'd', false) => Kind::Double,
                (1..=244, true) => Kind::Str(usize::from(*t)),
                (128..=255, false) => Kind::Str(usize::from(*t) - 127),
                (other, _) => return Err(format!("a variable of unknown type {other}")),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let name_w = if version >= 110 { 33 } else { 9 };
    let fmt_w = if version >= 114 {
        49
    } else if version >= 105 {
        12
    } else {
        7
    };
    let take = |r: &mut Rd<'a>, w: usize| r.take(nvar.checked_mul(w)?);
    let names = take(&mut r, name_w).and_then(|s| texts(s, nvar, name_w, false)).ok_or_else(cut)?;
    r.skip(2 * (nvar + 1)).ok_or_else(cut)?;
    let formats = take(&mut r, fmt_w).and_then(|s| texts(s, nvar, fmt_w, false)).ok_or_else(cut)?;
    let label_names = take(&mut r, name_w).and_then(|s| texts(s, nvar, name_w, false)).ok_or_else(cut)?;
    let labels = take(&mut r, label_w).and_then(|s| texts(s, nvar, label_w, false)).ok_or_else(cut)?;
    if version >= 105 {
        // Expansion fields: a type and a length each, to the empty one.
        loop {
            let kind = r.u8().ok_or_else(cut)?;
            let len = r.uint(if version >= 110 { 4 } else { 2 }, big).ok_or_else(cut)? as usize;
            if kind == 0 && len == 0 {
                break;
            }
            r.skip(len).ok_or_else(cut)?;
        }
    }
    let data_at = r.i as u64;
    let row: u64 = kinds.iter().map(|k| k.width() as u64).sum();
    let after = data_at.saturating_add(row.saturating_mul(nobs));
    Ok(Layout {
        version,
        big,
        nobs,
        kinds,
        names,
        formats,
        label_names,
        labels,
        data_label,
        stamp,
        data_at,
        strls: None,
        value_labels: (version >= 108).then_some((after, input.size)),
        input,
    })
}

/// The value label tables: each one's name, and its values and texts.
fn value_labels(l: &Layout) -> HashMap<String, HashMap<i32, String>> {
    let mut out = HashMap::new();
    let Some((start, end)) = l.value_labels else { return out };
    let Some(b) = usize::try_from(end.saturating_sub(start)).ok().and_then(|n| l.input.at(start, n)) else {
        return out;
    };
    let tagged = l.version >= 117;
    let name_w = if l.version >= 118 {
        129
    } else if l.version >= 110 {
        33
    } else {
        9
    };
    let mut r = Rd::new(b);
    while out.len() < 100_000 {
        if tagged && r.take(5) != Some(b"<lbl>") {
            break;
        }
        let read = (|| {
            let len = r.uint(4, l.big)? as usize;
            let name = lake::text(crate::dkit::text(r.take(name_w)?).as_bytes(), l.version >= 118);
            r.skip(3)?;
            let table = r.take(len)?;
            let mut t = Rd::new(table);
            let n = t.uint(4, l.big)? as usize;
            let text_len = t.uint(4, l.big)? as usize;
            let offs: Vec<usize> = (0..n).map(|_| t.uint(4, l.big).map(|v| v as usize)).collect::<Option<_>>()?;
            let vals: Vec<i32> = (0..n).map(|_| t.uint(4, l.big).map(|v| v as u32 as i32)).collect::<Option<_>>()?;
            let text = t.take(text_len)?;
            let map = vals
                .into_iter()
                .zip(offs)
                .filter_map(|(v, o)| {
                    Some((v, lake::text(crate::dkit::text(text.get(o..)?).as_bytes(), l.version >= 118)))
                })
                .collect();
            Some((name, map))
        })();
        let Some((name, map)) = read else { break };
        out.insert(name, map);
        if tagged && r.take(6) != Some(b"</lbl>") {
            break;
        }
    }
    out
}

/// The long strings, by the variable and observation that own each.
fn strls<'a>(l: &Layout<'a>) -> HashMap<(u64, u64), &'a [u8]> {
    let mut out = HashMap::new();
    let Some((start, end)) = l.strls else { return out };
    let Some(b) = usize::try_from(end.saturating_sub(start)).ok().and_then(|n| l.input.at(start, n)) else {
        return out;
    };
    let mut r = Rd::new(b);
    while out.len() < 4_000_000 && r.take(3) == Some(b"GSO") {
        let read = (|| {
            let v = r.uint(4, l.big)?;
            let o = r.uint(if l.version >= 118 { 8 } else { 4 }, l.big)?;
            let _kind = r.u8()?;
            let len = r.uint(4, l.big)? as usize;
            Some(((v, o), r.take(len)?))
        })();
        let Some((key, text)) = read else { break };
        out.insert(key, text);
    }
    out
}

/// Whether a display format shows days since 1960 as a date (`%td`, and
/// the older `%d`: a number's format has its width there).
fn is_date(fmt: &str) -> bool {
    let f = fmt.strip_prefix('%').map_or("", |f| f.strip_prefix('-').unwrap_or(f));
    f.starts_with("td") || f.starts_with('d')
}

/// Whether a display format shows milliseconds since 1960 as a moment.
fn is_clock(fmt: &str) -> bool {
    let f = fmt.strip_prefix('%').map_or("", |f| f.strip_prefix('-').unwrap_or(f));
    f.starts_with("tc") || f.starts_with("tC")
}

/// The file as its observations.
fn table(input: &Input) -> Result<View, String> {
    let l = if input.head.starts_with(b"<stata_dta>") { tagged(input)? } else { plain(input)? };
    let utf8 = l.version >= 118;
    let labels = value_labels(&l);
    let long = if l.kinds.contains(&Kind::StrL) { strls(&l) } else { HashMap::new() };
    let row: usize = l.kinds.iter().map(|k| k.width()).sum();
    let nobs = usize::try_from(l.nobs).unwrap_or(usize::MAX);
    // Missing values start past the largest value each type holds.
    let modern = l.version >= 113;
    let mut rows = Vec::new();
    for i in 0..nobs.min(ROW_CAP) {
        let Some(bytes) = (i as u64).checked_mul(row as u64).and_then(|o| input.at(l.data_at.checked_add(o)?, row))
        else {
            break;
        };
        let mut r = Rd::new(bytes);
        let mut cells = Vec::with_capacity(l.kinds.len());
        for (k, kind) in l.kinds.iter().enumerate() {
            let fmt = l.formats.get(k).map_or("", String::as_str);
            let whole = |v: i64, missing: bool| -> String {
                if missing {
                    return String::new();
                }
                let shown = if is_date(fmt) { lake::day(v - EPOCH_DAYS) } else { v.to_string() };
                match l.label_names.get(k).and_then(|n| labels.get(n)).and_then(|t| t.get(&(v as i32))) {
                    Some(text) => format!("{shown} ({text})"),
                    None => shown,
                }
            };
            let real = |v: f64, single: Option<f32>| -> String {
                if is_clock(fmt) {
                    lake::stamp((v.round() as i64).saturating_sub(EPOCH_DAYS * 86_400_000), 1000, false)
                } else if is_date(fmt) {
                    lake::day((v.floor() as i64).saturating_sub(EPOCH_DAYS))
                } else {
                    match single {
                        Some(s) if s != s.trunc() => float32(s),
                        _ => lake::number(v),
                    }
                }
            };
            let cell = (|| {
                Some(match kind {
                    Kind::Byte => {
                        let v = r.u8()? as i8;
                        whole(i64::from(v), if modern { v > 100 } else { v == 127 })
                    }
                    Kind::Int => {
                        let v = r.uint(2, l.big)? as u16 as i16;
                        whole(i64::from(v), if modern { v > 32740 } else { v == 32767 })
                    }
                    Kind::Long => {
                        let v = r.uint(4, l.big)? as u32 as i32;
                        whole(i64::from(v), if modern { v > 2_147_483_620 } else { v == i32::MAX })
                    }
                    Kind::Float => {
                        let bits = r.uint(4, l.big)? as u32;
                        let v = f32::from_bits(bits);
                        if v.is_nan() || v >= 1.701e38 { String::new() } else { real(f64::from(v), Some(v)) }
                    }
                    Kind::Double => {
                        let v = f64::from_bits(r.uint(8, l.big)?);
                        if v.is_nan() || v >= 8.988e307 { String::new() } else { real(v, None) }
                    }
                    Kind::Str(n) => lake::text(crate::dkit::text(r.take(*n)?).as_bytes(), utf8),
                    Kind::StrL => {
                        let raw = r.take(8)?;
                        // The variable's number, then the observation's: split
                        // 4 + 4 bytes, 2 + 6, or 3 + 5 by the format.
                        let split = match l.version {
                            117 => 4,
                            118 => 2,
                            _ => 3,
                        };
                        let (v, o) = if l.big {
                            (Rd::new(raw).uint(split, true)?, Rd::at(raw, split).uint(8 - split, true)?)
                        } else {
                            (Rd::new(raw).uint(split, false)?, Rd::at(raw, split).uint(8 - split, false)?)
                        };
                        match long.get(&(v, o)) {
                            Some(text) => lake::text(text.strip_suffix(&[0]).unwrap_or(text), utf8),
                            None => String::new(),
                        }
                    }
                })
            })();
            cells.push(cell.unwrap_or_default());
        }
        rows.push(cells);
    }
    let read = rows.len();
    let schema: Vec<String> =
        l.names.iter().zip(&l.kinds).take(64).map(|(n, k)| format!("{n}: {}", k.name())).collect();
    let stata = match l.version {
        102..=104 => "Stata 1–5",
        105 => "Stata 5",
        108 => "Stata 6",
        110..=112 => "Stata 7",
        113 => "Stata 8–9",
        114 | 115 => "Stata 10–12",
        117 => "Stata 13",
        118 => "Stata 14 and later",
        _ => "Stata 15 and later, more than 32,767 variables",
    };
    let mut view = View::table(l.names.clone(), rows, nobs)
        .summary(format!("{} observations, {}", l.nobs, util::counted(l.kinds.len(), "variable", "variables")))
        .meta("format", format!("{} ({stata})", l.version))
        .meta("schema", format!("{}{}", schema.join(", "), if l.kinds.len() > 64 { ", …" } else { "" }));
    if !l.data_label.is_empty() {
        view = view.meta("label", l.data_label.clone());
    }
    if !l.stamp.trim().is_empty() {
        view = view.meta("written", l.stamp.trim().to_string());
    }
    let named: Vec<String> = l
        .names
        .iter()
        .zip(&l.labels)
        .filter(|(_, label)| !label.is_empty())
        .take(64)
        .map(|(n, label)| format!("{n}: {label}"))
        .collect();
    if !named.is_empty() {
        view = view.meta("variable labels", named.join("; "));
    }
    if read < nobs.min(ROW_CAP) {
        view = view.note(format!("the header says {} observations; {read} could be read", l.nobs));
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

    fn fixed(s: &str, n: usize) -> Vec<u8> {
        let mut out = s.as_bytes().to_vec();
        out.resize(n, 0);
        out
    }

    /// A format 114 file: a labelled byte, a float, a 5-byte string and
    /// a date, two observations (the second mostly missing).
    fn sample() -> Vec<u8> {
        let mut b = vec![114, 2, 1, 0, 4, 0, 2, 0, 0, 0];
        b.extend(fixed("a label", 81));
        b.extend(fixed("13 Dec 2026 01:25", 18));
        b.extend([251, 254, 5, 253]);
        for name in ["sex", "x", "name", "born"] {
            b.extend(fixed(name, 33));
        }
        b.extend([0; 10]);
        for fmt in ["%8.0g", "%9.0g", "%5s", "%td"] {
            b.extend(fixed(fmt, 49));
        }
        for label in ["sexlbl", "", "", ""] {
            b.extend(fixed(label, 33));
        }
        for label in ["Sex of the person", "", "", ""] {
            b.extend(fixed(label, 81));
        }
        b.extend([0; 5]);
        b.push(1);
        b.extend(2.5f32.to_le_bytes());
        b.extend(b"Ann\0\0");
        b.extend(366i32.to_le_bytes());
        b.push(101);
        b.extend(f32::from_bits(0x7f00_0000).to_le_bytes());
        b.extend(b"Bobby");
        b.extend(2_147_483_621i32.to_le_bytes());
        // The value labels of sexlbl: 1 = Male.
        let mut table = [1u32.to_le_bytes(), 5u32.to_le_bytes(), 0u32.to_le_bytes(), 1u32.to_le_bytes()].concat();
        table.extend(b"Male\0");
        b.extend((table.len() as u32).to_le_bytes());
        b.extend(fixed("sexlbl", 33));
        b.extend([0; 3]);
        b.extend(table);
        b
    }

    #[test]
    fn observations_are_read_by_the_header() {
        let b = sample();
        assert_eq!(crate::detect::detect_name(&b, "x.dat").format.id, "dta");
        let v = table(&Input::of("x.dta", &b)).unwrap();
        assert_eq!(v.summary, "2 observations, 4 variables");
        assert!(
            v.meta.contains(&("schema".to_string(), "sex: byte, x: float, name: str5, born: long".to_string())),
            "{:?}",
            v.meta
        );
        assert!(v.meta.contains(&("variable labels".to_string(), "sex: Sex of the person".to_string())));
        assert!(v.notes.is_empty(), "{:?}", v.notes);
        let Body::Table { columns, rows, .. } = v.body else { panic!() };
        assert_eq!(columns, ["sex", "x", "name", "born"]);
        assert_eq!(rows, [["1 (Male)", "2.5", "Ann", "1961-01-01"], ["", "", "Bobby", ""]]);
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        let b = sample();
        for end in 0..b.len() {
            let _ = table(&Input::of("x.dta", &b[..end]));
            let _ = magic(&b[..end]);
        }
        for at in 0..b.len() {
            for v in [0xff, 0x7f, 0x00] {
                let mut m = b.clone();
                m[at] = v;
                let _ = table(&Input::of("x.dta", &m));
            }
        }
        assert!(table(&Input::of("x.dta", b"<stata_dta><header><release>118</release>")).is_err());
    }
}
