//! Excel binary workbooks: the parts of an `.xlsx`, written as BIFF12
//! records instead of XML. Every sheet, its cells as their formats show
//! them, merged cells, hidden sheets.

use crate::office_kit::{Grid, Pack, natural, utf16le, workbook};
use crate::office_numfmt;
use crate::office_ooxml::{properties, rels};
use crate::schema::{Doc, ROW_CAP};
use crate::sig::Hit;
use crate::util;

fn u32le(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// A part's records: `(kind, data)`. A kind is one or two bytes, a
/// length one to four, seven bits each.
fn records(b: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        let first = *b.get(at)?;
        at += 1;
        let mut kind = u32::from(first & 0x7F);
        if first & 0x80 != 0 {
            kind |= u32::from(*b.get(at)? & 0x7F) << 7;
            at += 1;
        }
        let mut len = 0usize;
        for i in 0..4 {
            let byte = *b.get(at)?;
            at += 1;
            len |= usize::from(byte & 0x7F) << (7 * i);
            if byte & 0x80 == 0 {
                break;
            }
        }
        let data = b.get(at..at.checked_add(len)?)?;
        at += len;
        Some((kind, data))
    })
}

/// A string as these records write it: its length in characters, then
/// UTF-16. With it, where the next field starts.
fn wide(d: &[u8], at: usize) -> Option<(String, usize)> {
    let len = u32le(d, at)? as usize;
    let end = (at + 4).checked_add(len.checked_mul(2)?)?;
    Some((utf16le(d.get(at + 4..end)?), end))
}

/// A cell error's own text.
fn error_text(code: u8) -> &'static str {
    match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        0x2A => "#N/A",
        0x2B => "#GETTING_DATA",
        _ => "#ERROR",
    }
}

/// An RK number: a float or a small integer, optionally divided by 100.
fn rk(v: u32) -> f64 {
    let n = if v & 2 != 0 { f64::from((v as i32) >> 2) } else { f64::from_bits(u64::from(v & 0xFFFF_FFFC) << 32) };
    if v & 1 != 0 { n / 100.0 } else { n }
}

/// The number format code of each cell style, in the styles part's order.
fn style_formats(b: &[u8]) -> Vec<String> {
    let mut custom: Vec<(u32, String)> = Vec::new();
    let mut ids: Vec<u32> = Vec::new();
    let mut in_cells = false;
    for (kind, d) in records(b) {
        match kind {
            0x2C => {
                if let (Some(id), Some((code, _))) =
                    (d.get(..2).map(|s| u32::from(u16::from_le_bytes([s[0], s[1]]))), wide(d, 2))
                {
                    custom.push((id, code));
                }
            }
            0x269 => in_cells = true,
            0x26A => in_cells = false,
            0x2F if in_cells && ids.len() < 70_000 => {
                ids.push(d.get(2..4).map_or(0, |s| u32::from(u16::from_le_bytes([s[0], s[1]]))));
            }
            _ => {}
        }
    }
    ids.into_iter()
        .map(|id| {
            custom
                .iter()
                .find(|(n, _)| *n == id)
                .map_or_else(|| office_numfmt::builtin(id).to_string(), |(_, c)| c.clone())
        })
        .collect()
}

/// One sheet part's cells into `grid`; the formulas it holds, counted.
fn sheet(b: &[u8], grid: &mut Grid, shared: &[String], formats: &[String], date1904: bool) -> usize {
    let mut row = 0usize;
    let mut formulas = 0usize;
    for (kind, d) in records(b) {
        if kind == 0x00 {
            row = u32le(d, 0).unwrap_or(0) as usize;
            continue;
        }
        if kind == 0xB0 {
            if let (Some(r0), Some(r1), Some(c0), Some(c1)) = (u32le(d, 0), u32le(d, 4), u32le(d, 8), u32le(d, 12)) {
                let span = |from: u32, to: u32| (to.saturating_sub(from) as usize).saturating_add(1);
                grid.merge(r0 as usize, c0 as usize, span(r0, r1), span(c0, c1));
            }
            continue;
        }
        if !(0x01..=0x0B).contains(&kind) {
            continue;
        }
        // Every cell starts with its column and its style.
        let (Some(col), Some(style)) = (u32le(d, 0), u32le(d, 4)) else { continue };
        let col = col as usize;
        // A formula's tokens follow its value: a flag word, their length.
        if kind >= 0x08 {
            let after = match kind {
                0x08 => wide(d, 8).map(|(_, end)| end),
                0x09 => Some(16),
                _ => Some(9),
            };
            let tokens = after.and_then(|at| {
                let len = u32le(d, at + 2)? as usize;
                d.get(at + 6..(at + 6).checked_add(len)?)
            });
            let context = crate::office_formula::Context { wide: true, row, col, sheet: &|_| None, names: &[] };
            match tokens.and_then(|t| crate::office_formula::text(t, &context)) {
                Some(text) if row < ROW_CAP => grid.formula(row, col, format!("={text}")),
                _ => formulas += 1,
            }
        }
        if row >= ROW_CAP {
            // Past the cap a row is only counted.
            grid.reach(row, col);
            continue;
        }
        let shown = |n: f64| {
            let code = formats.get((style & 0xFF_FFFF) as usize).map_or("General", String::as_str);
            office_numfmt::format(n, code, date1904)
        };
        let real = || d.get(8..16).map(|s| f64::from_le_bytes(s.try_into().unwrap_or_default()));
        let value = match kind {
            0x02 => u32le(d, 8).map(|v| shown(rk(v))),
            0x03 | 0x0B => d.get(8).map(|c| error_text(*c).to_string()),
            0x04 | 0x0A => d.get(8).map(|v| if *v != 0 { "TRUE" } else { "FALSE" }.to_string()),
            0x05 | 0x09 => real().map(shown),
            0x06 | 0x08 => wide(d, 8).map(|(text, _)| text),
            0x07 => u32le(d, 8).map(|i| shared.get(i as usize).cloned().unwrap_or_default()),
            _ => None,
        };
        if let Some(value) = value {
            grid.set(row, col, value);
        }
    }
    formulas
}

/// Read an Excel binary workbook.
pub fn read(doc: Doc, _id: &str, bytes: &[u8]) -> Result<Doc, String> {
    let pack = Pack::open(bytes)?;
    let mut doc = properties(doc, &pack);
    let book_part = "xl/workbook.bin";
    let book = pack.read(book_part).ok_or("Excel binary workbook: its workbook part (xl/workbook.bin) is missing")?;
    let book_rels = rels(&pack, book_part);
    let part_of = |kind: &str, default: &str| {
        book_rels.values().find(|r| r.kind == kind).map_or_else(|| default.to_string(), |r| r.target.clone())
    };
    // Shared strings: each item's text follows one flag byte.
    let shared: Vec<String> = pack
        .read(&part_of("sharedStrings", "xl/sharedStrings.bin"))
        .map(|b| {
            records(&b)
                .filter(|(kind, _)| *kind == 0x13)
                .map(|(_, d)| wide(d, 1).map(|(s, _)| s).unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();
    let formats = pack.read(&part_of("styles", "xl/styles.bin")).map(|b| style_formats(&b)).unwrap_or_default();
    let mut date1904 = false;
    // The sheets in the workbook's order: name, part, hidden, kind.
    let mut listed: Vec<(String, Option<String>, bool, String)> = Vec::new();
    for (kind, d) in records(&book) {
        match kind {
            0x99 => date1904 = u32le(d, 0).is_some_and(|flags| flags & 1 != 0),
            0x9C => {
                let Some((rel, at)) = wide(d, 8) else { continue };
                let name = wide(d, at).map(|(s, _)| s).unwrap_or_default();
                let rel = book_rels.get(&rel);
                listed.push((
                    name,
                    rel.map(|r| r.target.clone()),
                    u32le(d, 0).is_some_and(|state| state != 0),
                    rel.map(|r| r.kind.clone()).unwrap_or_default(),
                ));
            }
            _ => {}
        }
        if listed.len() >= 1000 {
            break;
        }
    }
    // A workbook part that names no sheet: the sheet parts themselves.
    if listed.is_empty() {
        let mut parts: Vec<&String> =
            pack.names.iter().filter(|n| n.starts_with("xl/worksheets/") && n.ends_with(".bin")).collect();
        parts.sort_by_key(|n| natural(n));
        listed = parts
            .into_iter()
            .enumerate()
            .map(|(i, p)| (format!("Sheet{}", i + 1), Some(p.clone()), false, "worksheet".into()))
            .collect();
    }
    let (mut grids, mut other, mut formulas) = (Vec::new(), Vec::new(), 0usize);
    for (name, part, hidden, kind) in listed {
        if kind != "worksheet" && !kind.is_empty() {
            other.push(format!("{name} ({kind})"));
            continue;
        }
        let mut grid = Grid::new(name);
        grid.hidden = hidden;
        if let Some(b) = part.and_then(|p| pack.read(&p)) {
            formulas += sheet(&b, &mut grid, &shared, &formats, date1904);
        }
        grids.push(grid);
    }
    if date1904 {
        doc = doc.meta("date system", "1904");
    }
    if formulas > 0 {
        doc = doc.note(format!(
            "{}: only the result is shown, for its text uses something this reader does not know for certain",
            util::counted(formulas, "formula has no text here", "formulas have no text here")
        ));
    }
    if !other.is_empty() {
        doc = doc.note(format!("not a grid of cells, so not shown: {}", other.join(", ")));
    }
    if pack.names.iter().any(|n| n.ends_with("vbaProject.bin")) {
        doc = doc.note("it carries macros (a VBA project); they are not run or shown");
    }
    Ok(workbook(doc, "Excel binary workbook", grids))
}

/// The core names this ZIP by its `xl/workbook.bin`.
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

pub fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Body;
    use crate::zip::tests::stored_members;

    fn rec(kind: u32, data: &[u8]) -> Vec<u8> {
        let mut out = if kind < 0x80 { vec![kind as u8] } else { vec![(kind & 0x7F) as u8 | 0x80, (kind >> 7) as u8] };
        let mut len = data.len();
        loop {
            let byte = (len & 0x7F) as u8;
            len >>= 7;
            out.push(if len > 0 { byte | 0x80 } else { byte });
            if len == 0 {
                break;
            }
        }
        out.extend_from_slice(data);
        out
    }

    fn w(s: &str) -> Vec<u8> {
        let units: Vec<u16> = s.encode_utf16().collect();
        [(units.len() as u32).to_le_bytes().to_vec(), units.iter().flat_map(|u| u.to_le_bytes()).collect()].concat()
    }

    fn cell(col: u32, style: u32, rest: &[u8]) -> Vec<u8> {
        [&col.to_le_bytes()[..], &style.to_le_bytes(), rest].concat()
    }

    /// Every sheet is a tab, in the workbook's order by its
    /// relationships: shared and inline strings, numbers through their
    /// styles' formats, a date, an error, a boolean, a formula's result,
    /// a merged range, a hidden sheet; a record longer than 127 bytes
    /// has a two-byte length.
    #[test]
    fn an_excel_binary_workbook_gives_every_sheet() {
        let rels =
            br#"<Relationships><Relationship Id="rId1" Type="http://x/worksheet" Target="worksheets/sheet1.bin"/>
            <Relationship Id="rId2" Type="http://x/worksheet" Target="worksheets/sheet2.bin"/>
            <Relationship Id="rId3" Type="http://x/sharedStrings" Target="sharedStrings.bin"/>
            <Relationship Id="rId4" Type="http://x/styles" Target="styles.bin"/></Relationships>"#;
        let bundle = |state: u32, id: u32, rel: &str, name: &str| {
            rec(0x9C, &[&state.to_le_bytes()[..], &id.to_le_bytes(), &w(rel), &w(name)].concat())
        };
        let book = [rec(0x99, &[0; 8]), bundle(0, 1, "rId2", "Second first"), bundle(1, 2, "rId1", "Secret")].concat();
        let long = "long ".repeat(40);
        let strings =
            [rec(0x13, &[&[0u8][..], &w("Hi")].concat()), rec(0x13, &[&[0u8][..], &w(&long)].concat())].concat();
        let xf = |fmt: u16| rec(0x2F, &[&[0u8, 0][..], &fmt.to_le_bytes(), &[0; 12]].concat());
        let styles = [
            rec(0x2C, &[&164u16.to_le_bytes()[..], &w("yyyy-mm-dd")].concat()),
            rec(0x272, &[]),
            xf(9),
            rec(0x273, &[]),
            rec(0x269, &[]),
            xf(0),
            xf(10),
            xf(164),
            rec(0x26A, &[]),
        ]
        .concat();
        let row = |n: u32| rec(0x00, &[&n.to_le_bytes()[..], &[0; 21]].concat());
        let one = [
            row(0),
            rec(0x07, &cell(0, 0, &0u32.to_le_bytes())),
            rec(0x07, &cell(1, 0, &1u32.to_le_bytes())),
            rec(0x06, &cell(2, 0, &w("inline"))),
            row(1),
            rec(0x05, &cell(0, 1, &0.125f64.to_le_bytes())),
            rec(0x02, &cell(1, 2, &((45292u32 << 2) | 2).to_le_bytes())),
            rec(0x03, &cell(2, 0, &[0x07])),
            rec(0x04, &cell(3, 0, &[1])),
            row(2),
            rec(
                0x09,
                &cell(
                    0,
                    0,
                    &[
                        &2.5f64.to_le_bytes()[..],
                        &[0, 0],
                        &11u32.to_le_bytes(),
                        &[0x24, 0, 0, 0, 0, 0, 0xC0, 0x1E, 2, 0, 0x05],
                    ]
                    .concat(),
                ),
            ),
            rec(0x08, &cell(1, 0, &[&w("made")[..], &[0; 8]].concat())),
            rec(
                0xB0,
                &[&0u32.to_le_bytes()[..], &1u32.to_le_bytes(), &0u32.to_le_bytes(), &0u32.to_le_bytes()].concat(),
            ),
        ]
        .concat();
        let two = [row(0), rec(0x06, &cell(0, 0, &w("two")))].concat();
        let zip = stored_members(&[
            ("[Content_Types].xml", b"<Types/>"),
            ("xl/workbook.bin", &book),
            ("xl/_rels/workbook.bin.rels", rels),
            ("xl/sharedStrings.bin", &strings),
            ("xl/styles.bin", &styles),
            ("xl/worksheets/sheet1.bin", &one),
            ("xl/worksheets/sheet2.bin", &two),
        ]);
        assert_eq!(crate::detect::detect_name(&zip, "x.zip").format.id, "xlsb");
        let p = crate::scratch::file("a.xlsb", &zip);
        let doc = crate::office::read(&p, Some("xlsb")).unwrap();
        assert_eq!(doc.summary, "Excel binary workbook · 2 sheets · 4 rows");
        assert!(doc.notes.iter().any(|n| n.starts_with("1 formula has no text here")), "{:?}", doc.notes);
        let Body::Sheets { sheets } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(
            (sheets[0].name.as_str(), sheets[0].hidden, sheets[0].rows[0][0].as_str()),
            ("Second first", false, "two")
        );
        let s = &sheets[1];
        assert_eq!((s.name.as_str(), s.hidden), ("Secret", true));
        assert_eq!(s.rows[0], ["Hi", long.as_str(), "inline", ""]);
        assert_eq!(s.rows[1], ["12.50%", "2024-01-01", "#DIV/0!", "TRUE"]);
        assert_eq!(s.rows[2], ["2.5", "made", "", ""]);
        assert_eq!(s.merges, [[0, 0, 2, 1]]);
        assert_eq!(s.formulas.iter().map(|f| (f.row, f.col, f.text.as_str())).collect::<Vec<_>>(), [(2, 0, "=A1*2")]);
        // Cut anywhere, a part reads what is whole.
        for cut in 0..one.len() {
            let _ = sheet(&one[..cut], &mut Grid::new("x"), &[], &[], false);
        }
        let p = crate::scratch::file("b.xlsb", stored_members(&[("xl/styles.bin", b"\xff\xff\xff")]));
        assert!(crate::office::read(&p, Some("xlsb")).is_err());
    }
}
