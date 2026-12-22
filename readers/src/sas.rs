//! SAS transport files (XPORT, versions 5 and 8): the observations of
//! the first data set as a table, read by its variable descriptors. The
//! numbers are IBM floating point, converted exactly; every length is
//! checked.

use crate::dkit::{Answer, Input, ROW_CAP, Rd, View};
use crate::lake;
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["xpt"];

/// Days from SAS's day zero (1 January 1960) to 1970.
const EPOCH_DAYS: i64 = 3653;

/// What every header record opens with.
const HEADER: &[u8] = b"HEADER RECORD*******";

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    (id == "xpt").then(|| xport(input))
}

/// By signature: the library header record.
pub fn magic(head: &[u8]) -> Option<Hit> {
    (head.starts_with(b"HEADER RECORD*******LIBRARY HEADER RECORD!!!!!!!")
        || head.starts_with(b"HEADER RECORD*******LIBV8   HEADER RECORD!!!!!!!"))
    .then_some(("xpt", "SAS transport header"))
}

/// A variable of a data set.
struct Var {
    name: String,
    label: String,
    numeric: bool,
    len: usize,
    at: usize,
    format: String,
}

/// An IBM hexadecimal float of up to eight bytes; `None` for SAS's
/// missing values.
fn ibm(b: &[u8]) -> Option<f64> {
    let mut raw = [0u8; 8];
    raw[..b.len().min(8)].copy_from_slice(&b[..b.len().min(8)]);
    let frac = raw[1..].iter().fold(0u64, |v, x| v << 8 | u64::from(*x));
    if frac == 0 {
        if raw[0] == b'.' || raw[0] == b'_' || raw[0].is_ascii_uppercase() {
            return None;
        }
        return Some(0.0);
    }
    let exp = i32::from(raw[0] & 0x7f) - 64;
    let v = frac as f64 / 2f64.powi(56) * 16f64.powi(exp);
    Some(if raw[0] & 0x80 != 0 { -v } else { v })
}

/// A number shown by its SAS format's name: a date, a moment, a time or
/// the number itself.
pub(crate) fn shown(v: f64, format: &str) -> String {
    let f = format.to_ascii_uppercase();
    let date = [
        "DATE", "DDMMYY", "MMDDYY", "YYMMDD", "E8601DA", "B8601DA", "WEEKDATE", "WORDDAT", "NLDATE", "YYMM", "MONYY",
        "JULIAN", "EURDFDD",
    ];
    if f.starts_with("DATETIME") || f.starts_with("E8601DT") || f.starts_with("B8601DT") || f.starts_with("NLDATM") {
        lake::stamp(((v * 1000.0).round() as i64).saturating_sub(EPOCH_DAYS * 86_400_000), 1000, false)
    } else if date.iter().any(|d| f.starts_with(d)) {
        lake::day((v.floor() as i64).saturating_sub(EPOCH_DAYS))
    } else if (f.starts_with("TIME") || f.starts_with("HHMM") || f.starts_with("E8601TM")) && v >= 0.0 {
        lake::time((v * 1000.0).round() as i64, 1000)
    } else {
        lake::number(v)
    }
}

/// The transport file as its first data set's observations.
fn xport(input: &Input) -> Result<View, String> {
    let b = input.head;
    let cut = || "the headers are cut".to_string();
    let record = |i: usize| b.get(i * 80..i * 80 + 80);
    let is = |i: usize, kind: &[u8]| record(i).is_some_and(|r| r.starts_with(HEADER) && r[20..].starts_with(kind));
    let v8 = is(0, b"LIBV8");
    if !(is(0, b"LIBRARY") || v8) {
        return Err("no SAS transport header".to_string());
    }
    let text = |s: &[u8]| lake::text(s, false).trim().to_string();
    let lib = record(1).ok_or_else(cut)?;
    let (sas, os, created) = (text(&lib[24..32]), text(&lib[32..40]), text(&lib[64..80]));
    // The first member: its header, its descriptor, its variables.
    let mut i = 3;
    while !(is(i, b"MEMBER") || is(i, b"MEMBV8")) {
        record(i).ok_or("no data set in the library")?;
        i += 1;
    }
    let member = record(i).ok_or_else(cut)?;
    let namestr = text(&member[74..78]).parse::<usize>().ok().filter(|n| (88..=1024).contains(n)).unwrap_or(140);
    let desc = record(i + 2).ok_or_else(cut)?;
    let name = if v8 { text(&desc[8..40]) } else { text(&desc[8..16]) };
    let label = record(i + 3).map(|r| text(&r[32..72])).unwrap_or_default();
    i += 4;
    if !(is(i, b"NAMESTR") || is(i, b"NAMSTV8")) {
        return Err("a data set without its variables".to_string());
    }
    let count = text(&record(i).ok_or_else(cut)?[48..58]).parse::<usize>().map_err(|_| cut())?;
    let start = (i + 1) * 80;
    let mut vars = Vec::new();
    for k in 0..count {
        let n = b.get(start + k * namestr..start + (k + 1) * namestr).ok_or_else(cut)?;
        let short = |at: usize| Rd::at(n, at).be16().unwrap_or(0);
        let long = if v8 && namestr >= 120 { text(&n[88..120]) } else { String::new() };
        vars.push(Var {
            name: if long.is_empty() { text(&n[8..16]) } else { long },
            label: text(&n[16..56]),
            numeric: short(0) == 1,
            len: usize::from(short(4)),
            at: Rd::at(n, 84).be32().unwrap_or(0) as usize,
            format: text(&n[56..64]),
        });
    }
    // The observations follow their own header record.
    let mut i = (start + count * namestr).div_ceil(80);
    while !(is(i, b"OBS")) {
        record(i).ok_or("a data set without its observations")?;
        i += 1;
    }
    let data_at = (i + 1) * 80;
    let row = vars.iter().map(|v| v.at + v.len).max().unwrap_or(0);
    if row == 0 {
        return Err("a data set of no variables".to_string());
    }
    // The data ends at the next member, or at the file's end.
    let mut end = input.size as usize;
    let mut others = 0;
    let mut k = i + 1;
    while input.whole() && k * 80 + 80 <= b.len() {
        if is(k, b"MEMBER") || is(k, b"MEMBV8") {
            if others == 0 {
                end = k * 80;
            }
            others += 1;
        }
        k += 1;
        if k - i > 4_000_000 {
            break;
        }
    }
    let mut total = end.saturating_sub(data_at) / row;
    // The last record is padded with spaces: rows of nothing else, there, are padding.
    let padding = 80usize.div_ceil(row);
    for _ in 0..padding {
        let Some(last) = total.checked_sub(1).and_then(|t| b.get(data_at + t * row..data_at + (t + 1) * row)) else {
            break;
        };
        if last.iter().all(|c| *c == b' ') {
            total -= 1;
        } else {
            break;
        }
    }
    let mut rows = Vec::new();
    for r in 0..total.min(ROW_CAP) {
        let Some(bytes) = input.at((data_at + r * row) as u64, row) else { break };
        rows.push(
            vars.iter()
                .map(|v| {
                    let cell = bytes.get(v.at..v.at + v.len).unwrap_or(&[]);
                    if v.numeric {
                        ibm(cell).map(|x| shown(x, &v.format)).unwrap_or_default()
                    } else {
                        lake::text(cell, false).trim_end_matches([' ', '\0']).to_string()
                    }
                })
                .collect(),
        );
    }
    let schema: Vec<String> = vars
        .iter()
        .take(64)
        .map(|v| if v.numeric { format!("{}: number", v.name) } else { format!("{}: text({})", v.name, v.len) })
        .collect();
    let mut view = View::table(vars.iter().map(|v| v.name.clone()).collect(), rows, total)
        .summary(format!("{total} observations, {}", util::counted(vars.len(), "variable", "variables")))
        .meta("version", if v8 { "8" } else { "5" })
        .meta("data set", name)
        .meta("written by", format!("SAS {sas} on {os}"))
        .meta("created", created)
        .meta("schema", format!("{}{}", schema.join(", "), if vars.len() > 64 { ", …" } else { "" }));
    if !label.is_empty() {
        view = view.meta("label", label);
    }
    let labels: Vec<String> =
        vars.iter().filter(|v| !v.label.is_empty()).take(64).map(|v| format!("{}: {}", v.name, v.label)).collect();
    if !labels.is_empty() {
        view = view.meta("variable labels", labels.join("; "));
    }
    if others > 0 {
        view = view.note(format!(
            "the library holds {} more: the first is shown",
            util::counted(others, "data set", "data sets")
        ));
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

    fn record(s: &str) -> Vec<u8> {
        format!("{s:<80}").into_bytes()
    }

    fn namestr(numeric: bool, len: u16, name: &str, label: &str, format: &str, at: u32) -> Vec<u8> {
        let mut n = vec![0u8; 140];
        n[..2].copy_from_slice(&(if numeric { 1u16 } else { 2 }).to_be_bytes());
        n[4..6].copy_from_slice(&len.to_be_bytes());
        n[8..16].copy_from_slice(format!("{name:<8}").as_bytes());
        n[16..56].copy_from_slice(format!("{label:<40}").as_bytes());
        n[56..64].copy_from_slice(format!("{format:<8}").as_bytes());
        n[84..88].copy_from_slice(&at.to_be_bytes());
        n
    }

    fn sample() -> Vec<u8> {
        let mut b = record("HEADER RECORD*******LIBRARY HEADER RECORD!!!!!!!000000000000000000000000000000");
        b.extend(record("SAS     SAS     SASLIB  9.4     Linux                           13DEC26:01:30:00"));
        b.extend(record("13DEC26:01:30:00"));
        b.extend(record("HEADER RECORD*******MEMBER  HEADER RECORD!!!!!!!000000000000000001600000000140"));
        b.extend(record("HEADER RECORD*******DSCRPTR HEADER RECORD!!!!!!!000000000000000000000000000000"));
        b.extend(record("SAS     PEOPLE  SASDATA 9.4     Linux                           13DEC26:01:30:00"));
        b.extend(record("13DEC26:01:30:00                the people"));
        b.extend(record("HEADER RECORD*******NAMESTR HEADER RECORD!!!!!!!000000000300000000000000000000"));
        b.extend(namestr(true, 8, "X", "a measure", "", 0));
        b.extend(namestr(false, 5, "NAME", "", "", 8));
        b.extend(namestr(true, 8, "BORN", "", "DATE", 13));
        b.resize(b.len().div_ceil(80) * 80, b' ');
        b.extend(record("HEADER RECORD*******OBS     HEADER RECORD!!!!!!!000000000000000000000000000000"));
        // 1.0 is 0x41 10…; −2.5 is 0xc1 28…; 366 is 0x43 16 e0….
        b.extend([0x41, 0x10, 0, 0, 0, 0, 0, 0]);
        b.extend(b"Ann  ");
        b.extend([0x43, 0x16, 0xe0, 0, 0, 0, 0, 0]);
        b.extend([0xc1, 0x28, 0, 0, 0, 0, 0, 0]);
        b.extend(b"Bobby");
        b.extend([b'.', 0, 0, 0, 0, 0, 0, 0]);
        b.resize(b.len().div_ceil(80) * 80, b' ');
        b
    }

    #[test]
    fn a_transport_file_is_its_observations() {
        let b = sample();
        assert_eq!(crate::detect::detect_name(&b, "x.dat").format.id, "xpt");
        let v = xport(&Input::of("x.xpt", &b)).unwrap();
        assert_eq!(v.summary, "2 observations, 3 variables");
        assert!(v.meta.contains(&("data set".to_string(), "PEOPLE".to_string())), "{:?}", v.meta);
        assert!(v.meta.contains(&("label".to_string(), "the people".to_string())), "{:?}", v.meta);
        let Body::Table { columns, rows, .. } = v.body else { panic!() };
        assert_eq!(columns, ["X", "NAME", "BORN"]);
        assert_eq!(rows, [["1", "Ann", "1961-01-01"], ["-2.5", "Bobby", ""]]);
    }

    #[test]
    fn ibm_floats_convert_exactly() {
        assert_eq!(ibm(&[0x41, 0x10, 0, 0, 0, 0, 0, 0]), Some(1.0));
        assert_eq!(ibm(&[0xc1, 0x28, 0, 0, 0, 0, 0, 0]), Some(-2.5));
        assert_eq!(ibm(&[0x40, 0x19, 0x99, 0x99, 0x99, 0x99, 0x99, 0x9a]), Some(0.1));
        assert_eq!(ibm(&[0x42, 0x64]), Some(100.0));
        assert_eq!(ibm(&[0; 8]), Some(0.0));
        assert_eq!(ibm(&[b'A', 0, 0, 0, 0, 0, 0, 0]), None);
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        let b = sample();
        for end in 0..b.len() {
            let _ = xport(&Input::of("x.xpt", &b[..end]));
        }
        for at in 0..b.len() {
            for v in [0xff, 0x00, b'9'] {
                let mut m = b.clone();
                m[at] = v;
                let _ = xport(&Input::of("x.xpt", &m));
            }
        }
    }
}
