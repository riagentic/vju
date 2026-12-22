//! SPSS's system file (`.sav`, and the zlib-packed `.zsav`): the cases
//! as a table, read by the file's own dictionary. Long variable names,
//! very long strings, value labels, dates and both compressions are
//! followed; every count and length is checked.

use crate::dkit::{Answer, Input, ROW_CAP, Rd, View};
use crate::lake;
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["sav"];

/// Seconds from SPSS's day zero (14 October 1582) to 1970.
const EPOCH: f64 = 12_219_379_200.0;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    (id == "sav").then(|| table(input))
}

/// By signature: the record type that opens a system file.
pub fn magic(head: &[u8]) -> Option<Hit> {
    let layout = head.get(64..68)?;
    let known = matches!(layout, [2 | 3, 0, 0, 0] | [0, 0, 0, 2 | 3]);
    ((head.starts_with(b"$FL2") || head.starts_with(b"$FL3")) && known).then_some(("sav", "SPSS system file header"))
}

/// A variable of the dictionary.
struct Var {
    name: String,
    /// A string's width in bytes; 0 for a number.
    width: usize,
    label: String,
    /// The print format's type.
    format: u8,
    /// The value labels that apply: an index into the label sets.
    labels: Option<usize>,
    /// A very long string's true length, and whether this variable is a
    /// later piece of one (shown as part of the first).
    long: Option<usize>,
    hidden: bool,
}

fn cut() -> String {
    "the dictionary is cut".to_string()
}

/// The 8-byte slots of the data, one after another, whatever the
/// compression.
struct Slots<'a> {
    r: Rd<'a>,
    packed: bool,
    bias: f64,
    big: bool,
    /// The command bytes of the block being read, and the next of them.
    block: [u8; 8],
    next: usize,
    done: bool,
}

impl Slots<'_> {
    /// The next slot's eight bytes; `None` at the data's end.
    fn slot(&mut self) -> Option<[u8; 8]> {
        if !self.packed {
            return self.r.take(8)?.try_into().ok();
        }
        loop {
            if self.done {
                return None;
            }
            if self.next == 8 {
                self.block = self.r.take(8)?.try_into().ok()?;
                self.next = 0;
            }
            let code = self.block[self.next];
            self.next += 1;
            let num = |v: f64| if self.big { v.to_be_bytes() } else { v.to_le_bytes() };
            match code {
                0 => continue,
                252 => {
                    self.done = true;
                    return None;
                }
                253 => return self.r.take(8)?.try_into().ok(),
                254 => return Some(*b"        "),
                255 => return Some(num(-f64::MAX)),
                c => return Some(num(f64::from(c) - self.bias)),
            }
        }
    }
}

/// The file as its cases.
fn table(input: &Input) -> Result<View, String> {
    let b = input.head;
    if !(b.starts_with(b"$FL2") || b.starts_with(b"$FL3")) || b.len() < 176 {
        return Err("no SPSS system file header".to_string());
    }
    let big = matches!(b[64..68], [0, 0, 0, 2 | 3]);
    let int = |r: &mut Rd| r.uint(4, big).map(|v| v as u32 as i32).ok_or_else(cut);
    let mut r = Rd::at(b, 68);
    let _case_size = int(&mut r)?;
    let compression = int(&mut r)?;
    let _weight = int(&mut r)?;
    let cases = int(&mut r)?;
    let bias = f64::from_bits(r.uint(8, big).ok_or_else(cut)?);
    let created = format!("{} {}", lake::text(&b[92..101], false), lake::text(&b[101..109], false));
    let file_label = lake::text(&b[109..173], false).trim().to_string();
    let product = lake::text(&b[4..64], false).trim().trim_start_matches("@(#) SPSS DATA FILE").trim().to_string();
    r = Rd::at(b, 176);

    let mut vars: Vec<Var> = Vec::new();
    // Each dictionary record's variable: `None` for a string's later slots.
    let mut index: Vec<Option<usize>> = Vec::new();
    let mut sets: Vec<Vec<([u8; 8], Vec<u8>)>> = Vec::new();
    let (mut utf8, mut encoding) = (false, String::new());
    let (mut long_names, mut long_strings): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    loop {
        match int(&mut r)? {
            2 => {
                let kind = int(&mut r)?;
                let has_label = int(&mut r)?;
                let missing = int(&mut r)?;
                let print = int(&mut r)?;
                r.skip(4).ok_or_else(cut)?;
                let name = r.take(8).ok_or_else(cut)?;
                let mut label = Vec::new();
                if has_label == 1 {
                    let n = usize::try_from(int(&mut r)?).map_err(|_| cut())?;
                    label = r.take(n).ok_or_else(cut)?.to_vec();
                    r.skip(n.wrapping_neg() & 3).ok_or_else(cut)?;
                }
                r.skip(8 * missing.unsigned_abs().min(3) as usize).ok_or_else(cut)?;
                if kind < 0 {
                    index.push(None);
                    continue;
                }
                index.push(Some(vars.len()));
                vars.push(Var {
                    name: String::from_utf8_lossy(name).trim_end().to_string(),
                    width: kind as usize,
                    label: String::from_utf8_lossy(&label).into_owned(),
                    format: (print >> 16) as u8,
                    labels: None,
                    long: None,
                    hidden: false,
                });
                if vars.len() > 1_000_000 {
                    return Err("too many variables".to_string());
                }
            }
            3 => {
                let n = usize::try_from(int(&mut r)?).map_err(|_| cut())?;
                let mut set = Vec::new();
                for _ in 0..n {
                    let value: [u8; 8] = r.take(8).and_then(|v| v.try_into().ok()).ok_or_else(cut)?;
                    let len = usize::from(r.u8().ok_or_else(cut)?);
                    let text = r.take((len + 1).div_ceil(8) * 8 - 1).ok_or_else(cut)?;
                    set.push((value, text[..len].to_vec()));
                }
                if int(&mut r)? != 4 {
                    return Err("value labels without the variables they belong to".to_string());
                }
                let n = usize::try_from(int(&mut r)?).map_err(|_| cut())?;
                for _ in 0..n {
                    let at = usize::try_from(int(&mut r)?).unwrap_or(0);
                    if let Some(Some(v)) = at.checked_sub(1).and_then(|i| index.get(i)) {
                        vars[*v].labels = Some(sets.len());
                    }
                }
                sets.push(set);
            }
            6 => {
                let n = usize::try_from(int(&mut r)?).map_err(|_| cut())?;
                r.skip(n.checked_mul(80).ok_or_else(cut)?).ok_or_else(cut)?;
            }
            7 => {
                let subtype = int(&mut r)?;
                let (size, count) = (int(&mut r)?, int(&mut r)?);
                let n = usize::try_from(i64::from(size) * i64::from(count)).map_err(|_| cut())?;
                let data = r.take(n).ok_or_else(cut)?;
                match subtype {
                    3 if data.len() >= 32 => utf8 |= Rd::at(data, 28).uint(4, big) == Some(65001),
                    13 => long_names = data.to_vec(),
                    14 => long_strings = data.to_vec(),
                    20 => {
                        encoding = lake::text(data, false);
                        utf8 |= encoding.eq_ignore_ascii_case("utf-8");
                    }
                    _ => {}
                }
            }
            999 => {
                r.skip(4).ok_or_else(cut)?;
                break;
            }
            other => return Err(format!("a dictionary record of type {other}: not a system file, or damaged")),
        }
    }
    let text = |b: &[u8]| lake::text(b, utf8);
    for v in vars.iter_mut() {
        v.label = text(v.label.as_bytes());
    }
    // Very long strings: a variable and the pieces that follow it.
    for pair in long_strings.split(|c| *c == 0 || *c == b'\t').filter(|p| !p.is_empty()) {
        let pair = String::from_utf8_lossy(pair);
        if let Some((name, len)) = pair.split_once('=')
            && let (Some(at), Ok(len)) =
                (vars.iter().position(|v| v.name.eq_ignore_ascii_case(name)), len.trim().parse::<usize>())
        {
            vars[at].long = Some(len);
            for piece in vars.iter_mut().skip(at + 1).take(len.div_ceil(252).saturating_sub(1)) {
                piece.hidden = true;
            }
        }
    }
    for pair in long_names.split(|c| *c == b'\t') {
        let pair = text(pair);
        if let Some((short, long)) = pair.split_once('=')
            && let Some(v) = vars.iter_mut().find(|v| v.name.eq_ignore_ascii_case(short))
        {
            v.name = long.to_string();
        }
    }

    // The data: plain, byte-coded, or byte-coded inside zlib blocks.
    let need = vars.iter().map(|v| v.width.div_ceil(8).max(1)).sum::<usize>().saturating_mul(8);
    let mut inflated = Vec::new();
    let data: &[u8] = if compression == 2 {
        let cut = || "the compressed data's index is cut".to_string();
        let head = r.take(24).ok_or_else(cut)?;
        let trailer_at = Rd::at(head, 8).uint(8, big).ok_or_else(cut)?;
        let trailer_len = usize::try_from(Rd::at(head, 16).uint(8, big).ok_or_else(cut)?).map_err(|_| cut())?;
        let trailer = input.at(trailer_at, trailer_len).ok_or("the compressed data's index lies past what is read")?;
        let blocks = Rd::at(trailer, 20).uint(4, big).ok_or_else(cut)? as usize;
        for k in 0..blocks {
            let mut e = Rd::at(trailer, 24 + 24 * k);
            e.skip(8).ok_or_else(cut)?;
            let at = e.uint(8, big).ok_or_else(cut)?;
            e.skip(4).ok_or_else(cut)?;
            let len = e.uint(4, big).ok_or_else(cut)? as usize;
            let Some(packed) = input.at(at, len) else { break };
            inflated.extend(lake::zlib(packed)?);
            // Enough for the rows shown, whatever the packing.
            if inflated.len() > need.saturating_mul(ROW_CAP + 1).min(lake::BLOCK_CAP) {
                break;
            }
        }
        &inflated
    } else {
        b.get(r.i..).unwrap_or(&[])
    };
    let mut slots =
        Slots { r: Rd::new(data), packed: compression != 0, bias, big, block: [0; 8], next: 8, done: false };

    let shown: Vec<usize> = (0..vars.len()).filter(|i| !vars[*i].hidden).collect();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut ended = false;
    'rows: while rows.len() < ROW_CAP {
        let mut row = Vec::with_capacity(shown.len());
        let mut pending: Option<(Vec<u8>, usize)> = None;
        for (i, v) in vars.iter().enumerate() {
            if v.width == 0 {
                let Some(raw) = slots.slot() else {
                    ended = true;
                    break 'rows;
                };
                let x = f64::from_bits(Rd::new(&raw).uint(8, big).unwrap_or(0));
                let cell = if x == -f64::MAX || x.is_nan() {
                    String::new()
                } else {
                    let label = v.labels.and_then(|s| sets.get(s)).and_then(|s| s.iter().find(|l| l.0 == raw));
                    let shown = match v.format {
                        20 | 23 | 24 | 28 | 29 | 30 | 38 | 39 => lake::day(((x - EPOCH) / 86_400.0).floor() as i64),
                        22 | 41 => lake::stamp(((x - EPOCH) * 1000.0).round() as i64, 1000, false),
                        21 | 25 | 40 if x >= 0.0 => lake::time((x * 1000.0).round() as i64, 1000),
                        _ => lake::number(x),
                    };
                    match label {
                        Some((_, l)) => format!("{shown} ({})", text(l)),
                        None => shown,
                    }
                };
                row.push(cell);
                continue;
            }
            let mut bytes = Vec::with_capacity(v.width);
            for _ in 0..v.width.div_ceil(8) {
                let Some(raw) = slots.slot() else {
                    ended = true;
                    break 'rows;
                };
                bytes.extend_from_slice(&raw);
            }
            bytes.truncate(v.width);
            // A very long string gathers its pieces, 255 bytes of each.
            if let Some(len) = v.long {
                pending = Some((bytes, len));
                if len <= 255 || vars.get(i + 1).is_none_or(|n| !n.hidden) {
                    let (mut all, len) = pending.take().unwrap_or_default();
                    all.truncate(len);
                    row.push(text(&all).trim_end_matches(' ').to_string());
                }
                continue;
            }
            if v.hidden {
                if let Some((all, len)) = pending.as_mut() {
                    all.truncate(all.len() / 255 * 255);
                    all.extend_from_slice(&bytes);
                    if vars.get(i + 1).is_none_or(|n| !n.hidden) {
                        all.truncate(*len);
                        row.push(text(all).trim_end_matches(' ').to_string());
                        pending = None;
                    }
                }
                continue;
            }
            let label = v.labels.and_then(|s| sets.get(s)).and_then(|s| {
                let mut key = [b' '; 8];
                let n = bytes.len().min(8);
                key[..n].copy_from_slice(&bytes[..n]);
                s.iter().find(|l| l.0 == key)
            });
            let shown = text(&bytes).trim_end_matches(' ').to_string();
            row.push(match label {
                Some((_, l)) => format!("{shown} ({})", text(l)),
                None => shown,
            });
        }
        if row.len() != shown.len() {
            break;
        }
        rows.push(row);
    }
    let known = usize::try_from(cases).ok();
    let total = known.unwrap_or(rows.len());
    let more = known.is_none() && !ended && rows.len() == ROW_CAP;
    let n = rows.len();
    let mut view = View::table(shown.iter().map(|i| vars[*i].name.clone()).collect(), rows, total)
        .summary(format!(
            "{}{} cases, {}",
            if more { "at least " } else { "" },
            total,
            util::counted(shown.len(), "variable", "variables")
        ))
        .meta("written by", product)
        .meta("created", created.trim().to_string())
        .meta(
            "compression",
            match compression {
                0 => "none",
                1 => "byte codes",
                _ => "zlib",
            },
        );
    if !encoding.is_empty() {
        view = view.meta("encoding", encoding);
    }
    if !file_label.is_empty() {
        view = view.meta("label", file_label);
    }
    let labels: Vec<String> = shown
        .iter()
        .map(|i| &vars[*i])
        .filter(|v| !v.label.is_empty())
        .take(64)
        .map(|v| format!("{}: {}", v.name, v.label))
        .collect();
    if !labels.is_empty() {
        view = view.meta("variable labels", labels.join("; "));
    }
    if known.is_some_and(|k| k > n && n < ROW_CAP) {
        view = view.note(format!("the header says {total} cases; {n} could be read"));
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

    fn i(v: i32) -> [u8; 4] {
        v.to_le_bytes()
    }

    fn var(kind: i32, name: &str, label: &str, format: i32) -> Vec<u8> {
        let mut out = [i(2), i(kind), i(i32::from(!label.is_empty())), i(0), i(format), i(format)].concat();
        out.extend(format!("{name:<8}").as_bytes());
        if !label.is_empty() {
            out.extend(i(label.len() as i32));
            out.extend(label.as_bytes());
            out.resize(out.len() + (label.len().wrapping_neg() & 3), b' ');
        }
        out
    }

    /// A file of two cases: a number with value labels, a 12-byte string
    /// and a date; byte-coded when `packed`.
    fn sample(packed: bool) -> Vec<u8> {
        let mut b = b"$FL2".to_vec();
        b.extend(format!("{:<60}", "@(#) SPSS DATA FILE a test").as_bytes());
        b.extend([i(2), i(4), i(i32::from(packed)), i(0), i(2)].concat());
        b.extend(100f64.to_le_bytes());
        b.extend(b"01 Jan 2012:00:00");
        b.extend(format!("{:<64}", "a label").as_bytes());
        b.extend([0; 3]);
        assert_eq!(b.len(), 176);
        b.extend(var(0, "SEX", "Sex of the person", 5 << 16 | 8 << 8));
        b.extend(var(12, "NAME", "", 1 << 16 | 12 << 8));
        b.extend(var(-1, "", "", 0));
        b.extend(var(0, "BORN", "", 20 << 16 | 11 << 8));
        // Value labels for SEX: 1 = Male, 2 = Female.
        b.extend([i(3), i(2)].concat());
        for (v, l) in [(1f64, "Male"), (2f64, "Female")] {
            b.extend(v.to_le_bytes());
            b.push(l.len() as u8);
            b.extend(format!("{l:<7}").as_bytes());
        }
        b.extend([i(4), i(1), i(1)].concat());
        b.extend([i(7), i(20), i(1), i(5)].concat());
        b.extend(b"UTF-8");
        b.extend([i(7), i(13), i(1), i(16)].concat());
        b.extend(b"BORN=dateOfBirth");
        b.extend([i(999), i(0)].concat());
        let day = |d: f64| ((d + 141_428.0) * 86_400.0).to_le_bytes();
        if packed {
            // Codes: 1 (101 − 100), a literal, eight spaces, a literal; then
            // 2, a literal, a literal, system-missing; then the end.
            b.extend([101, 253, 254, 253, 102, 253, 253, 255]);
            b.extend(b"Ann     ");
            b.extend(day(365.0));
            b.extend(b"Bob Mari");
            b.extend(b"e       ");
            b.extend([252, 0, 0, 0, 0, 0, 0, 0]);
        } else {
            b.extend(1f64.to_le_bytes());
            b.extend(b"Ann             ");
            b.extend(day(365.0));
            b.extend(2f64.to_le_bytes());
            b.extend(b"Bob Marie       ");
            b.extend((-f64::MAX).to_le_bytes());
        }
        b
    }

    #[test]
    fn cases_are_read_by_the_dictionary() {
        for packed in [false, true] {
            let b = sample(packed);
            assert_eq!(crate::detect::detect_name(&b, "x.dat").format.id, "sav");
            let v = table(&Input::of("x.sav", &b)).unwrap();
            assert_eq!(v.summary, "2 cases, 3 variables");
            assert!(
                v.meta.contains(&("variable labels".to_string(), "SEX: Sex of the person".to_string())),
                "{:?}",
                v.meta
            );
            assert!(v.notes.is_empty(), "{:?}", v.notes);
            let Body::Table { columns, rows, .. } = v.body else { panic!() };
            assert_eq!(columns, ["SEX", "NAME", "dateOfBirth"]);
            assert_eq!(rows, [["1 (Male)", "Ann", "1971-01-01"], ["2 (Female)", "Bob Marie", ""]]);
        }
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        for packed in [false, true] {
            let b = sample(packed);
            for end in 0..b.len() {
                let _ = table(&Input::of("x.sav", &b[..end]));
            }
            for at in 64..b.len() {
                for v in [0xff, 0x7f, 0x00] {
                    let mut m = b.clone();
                    m[at] = v;
                    let _ = table(&Input::of("x.sav", &m));
                }
            }
        }
    }
}
