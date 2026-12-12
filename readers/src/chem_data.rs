//! Chemistry's measured data: a JCAMP-DX spectrum drawn as a plot, a
//! CIF crystal structure as its cell and its atoms, a Mascot peak list
//! as its spectra. The CIF tokenizer here reads mmCIF for `bio` too.

use crate::plot::{Chart, Kind, Series, num};
use crate::schema::{Body, Doc};
use crate::sci::table;

// ---- JCAMP-DX ----

/// A label as the standard compares them: upper case, without spaces,
/// dashes, slashes and underscores (`##Data Type=` is `DATATYPE`).
fn ldr(label: &str) -> String {
    label.chars().filter(|c| !matches!(c, ' ' | '-' | '/' | '_')).flat_map(char::to_uppercase).collect()
}

/// The most points one spectrum keeps.
const POINT_CAP: usize = 4_000_000;

/// One line of `(X++(Y..Y))` data: its X, and its Y values decoded
/// from AFFN or ASDF (squeezed, difference and duplicate forms).
/// `carry` is the last Y of the line before when that line ended on a
/// difference: this line's first Y repeats it as a check, and is dropped.
fn asdf_line(line: &str, carry: &mut Option<f64>, out: &mut Vec<f64>) -> Option<f64> {
    #[derive(PartialEq)]
    enum Form {
        Plain,
        Dif,
        Dup,
    }
    let b = line.as_bytes();
    let mut i = 0;
    let mut tokens: Vec<(Form, f64)> = Vec::new();
    while i < b.len() {
        let c = b[i];
        // The token's form and how it opens, by its first character.
        let (form, mut text): (Form, String) = match c {
            b' ' | b'\t' | b',' | b';' => {
                i += 1;
                continue;
            }
            b'@' => (Form::Plain, "0".into()),
            b'A'..=b'I' => (Form::Plain, (c - b'A' + 1).to_string()),
            b'a'..=b'i' => (Form::Plain, format!("-{}", c - b'a' + 1)),
            b'%' => (Form::Dif, "0".into()),
            b'J'..=b'R' => (Form::Dif, (c - b'J' + 1).to_string()),
            b'j'..=b'r' => (Form::Dif, format!("-{}", c - b'j' + 1)),
            b'S'..=b'Z' => (Form::Dup, (c - b'S' + 1).to_string()),
            b's' => (Form::Dup, "9".into()),
            b'0'..=b'9' | b'+' | b'-' | b'.' => (Form::Plain, (c as char).to_string()),
            _ => return None,
        };
        i += 1;
        // The rest of the number: digits, a point, an exponent with its sign.
        while i < b.len() {
            let d = b[i];
            let exponent_sign = matches!(d, b'+' | b'-') && matches!(b[i - 1], b'E' | b'e');
            if d.is_ascii_digit()
                || d == b'.'
                || exponent_sign
                || (matches!(d, b'E' | b'e')
                    && b.get(i + 1).is_some_and(|n| n.is_ascii_digit() || matches!(n, b'+' | b'-')))
            {
                text.push(d as char);
                i += 1;
            } else {
                break;
            }
        }
        tokens.push((form, text.parse().ok()?));
    }
    let mut tokens = tokens.into_iter();
    let x = tokens.next()?.1;
    let start = out.len();
    let (mut last_dif, mut ends_on_dif) = (None::<f64>, false);
    for (form, v) in tokens {
        if out.len() >= POINT_CAP {
            break;
        }
        match form {
            Form::Plain => {
                out.push(v);
                (last_dif, ends_on_dif) = (None, false);
            }
            Form::Dif => {
                let prev = out.last().copied().filter(|_| out.len() > start).or(*carry)?;
                out.push(prev + v);
                (last_dif, ends_on_dif) = (Some(v), true);
            }
            Form::Dup => {
                // The value before, written `v` times in all.
                for _ in 1..(v as usize).min(POINT_CAP) {
                    let prev = *out.last()?;
                    out.push(prev + last_dif.unwrap_or(0.0));
                }
            }
        }
    }
    // The check value: this line's first Y repeats the last of the one before.
    if carry.is_some() && out.len() > start {
        out.remove(start);
    }
    *carry = if ends_on_dif { out.last().copied() } else { None };
    Some(x)
}

/// `x, y` pairs, whatever stands between them: commas, spaces, `;`, lines.
fn pairs(text: &str, out: &mut Vec<(f64, f64)>) {
    let mut n =
        text.split([',', ';', ' ', '\t', '\n', '\r']).filter(|w| !w.is_empty()).map_while(|w| w.parse::<f64>().ok());
    while let (Some(x), Some(y)) = (n.next(), n.next()) {
        if out.len() < POINT_CAP {
            out.push((x, y));
        }
    }
}

/// A JCAMP-DX file: its first block's header, and its spectrum drawn.
pub(crate) fn jcamp(mut doc: Doc, text: &str) -> Doc {
    // The labelled records: `##LABEL=value`, a value running on to the next `##`.
    let mut records: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let line = line.split("$$").next().unwrap_or("");
        match line.strip_prefix("##").and_then(|l| l.split_once('=')) {
            Some((label, value)) => records.push((ldr(label), value.trim().to_string())),
            None => {
                if let Some((_, value)) = records.last_mut() {
                    value.push('\n');
                    value.push_str(line);
                }
            }
        }
        if records.len() > 4096 {
            break;
        }
    }
    if records.is_empty() {
        return doc.note("no labelled record (##LABEL=) in it").body(Body::None);
    }
    let get = |k: &str| records.iter().find(|(l, _)| l == k).map(|(_, v)| v.lines().next().unwrap_or("").trim());
    let number = |k: &str| get(k).and_then(|v| v.replace(',', ".").parse::<f64>().ok());
    for (k, label) in [
        ("TITLE", "title"),
        ("JCAMPDX", "JCAMP-DX version"),
        ("DATATYPE", "data type"),
        ("ORIGIN", "origin"),
        ("OWNER", "owner"),
        ("DATE", "date"),
        ("LONGDATE", "date"),
        ("SPECTROMETERDATASYSTEM", "instrument"),
        ("CASREGISTRYNO", "CAS number"),
        ("MOLFORM", "formula"),
        (".OBSERVEFREQUENCY", "observe frequency (MHz)"),
        (".OBSERVENUCLEUS", "nucleus"),
        ("RESOLUTION", "resolution"),
    ] {
        if let Some(v) = get(k).filter(|v| !v.is_empty()) {
            doc = doc.meta(label, v);
        }
    }
    let blocks = records.iter().filter(|(l, _)| l == "TITLE").count();
    if blocks > 1 {
        doc = doc.meta("blocks", blocks.to_string()).note("a compound file: the first block with data is drawn");
    }
    let (x_unit, y_unit) = (get("XUNITS").unwrap_or("").to_string(), get("YUNITS").unwrap_or("").to_string());
    let (xf, yf) = (number("XFACTOR").unwrap_or(1.0), number("YFACTOR").unwrap_or(1.0));
    let mut points: Vec<(f64, f64)> = Vec::new();
    let mut kind = Kind::Line;
    let mut labels = (x_unit.clone(), y_unit.clone());
    for (label, value) in &records {
        let (form, data) = value.split_once('\n').unwrap_or((value, ""));
        let form: String = form.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
        match label.as_str() {
            "XYDATA" | "DATATABLE" if form.starts_with("(X++(") => {
                let (mut ys, mut xs, mut carry) = (Vec::new(), Vec::new(), None);
                for line in data.lines().filter(|l| !l.trim().is_empty()) {
                    let before = ys.len();
                    match asdf_line(line, &mut carry, &mut ys) {
                        Some(x) => xs.push((before, x)),
                        None => break,
                    }
                }
                if ys.is_empty() {
                    continue;
                }
                // The abscissa: evenly from FIRSTX to LASTX when the header
                // says both, else stepped from each line's own X.
                let n = ys.len();
                let (first, last) =
                    if label == "DATATABLE" { (None, None) } else { (number("FIRSTX"), number("LASTX")) };
                match (first, last) {
                    (Some(a), Some(b)) if n > 1 => {
                        points = ys
                            .iter()
                            .enumerate()
                            .map(|(i, y)| (a + (b - a) * i as f64 / (n - 1) as f64, y * yf))
                            .collect();
                    }
                    _ => {
                        // Between two lines the step is their X difference over their count.
                        let step = match (xs.first(), xs.get(1)) {
                            (Some((i0, x0)), Some((i1, x1))) if i1 > i0 => (x1 - x0) * xf / (i1 - i0) as f64,
                            _ => number("DELTAX").unwrap_or(1.0),
                        };
                        let x0 = xs.first().map_or(0.0, |x| x.1 * xf);
                        points = ys.iter().enumerate().map(|(i, y)| (x0 + step * i as f64, y * yf)).collect();
                    }
                }
                break;
            }
            "XYDATA" | "XYPOINTS" | "PEAKTABLE" | "DATATABLE" if form.starts_with("(XY") => {
                pairs(data, &mut points);
                if points.is_empty() {
                    continue;
                }
                for p in &mut points {
                    *p = (p.0 * xf, p.1 * yf);
                }
                if label == "PEAKTABLE" || form.contains("PEAKS") {
                    kind = Kind::Sticks;
                }
                break;
            }
            _ => {}
        }
    }
    // An NTUPLES file names its axes in its own table.
    if let (Some(symbols), Some(units)) = (get("SYMBOL"), get("UNITS")) {
        let units: Vec<&str> = units.split(',').map(str::trim).collect();
        let symbols: Vec<&str> = symbols.split(',').map(str::trim).collect();
        if labels.0.is_empty() {
            labels.0 = symbols.iter().position(|s| *s == "X").and_then(|i| units.get(i)).unwrap_or(&"").to_string();
        }
        if labels.1.is_empty() {
            labels.1 = symbols
                .iter()
                .position(|s| matches!(*s, "Y" | "R"))
                .and_then(|i| units.get(i))
                .unwrap_or(&"")
                .to_string();
        }
    }
    if points.is_empty() {
        let rows: Vec<Vec<String>> =
            records.iter().map(|(l, v)| vec![l.clone(), v.lines().next().unwrap_or("").trim().to_string()]).collect();
        let total = rows.len();
        return table(
            doc.note("no spectrum data it can read: its records are listed"),
            &["record", "value"],
            rows,
            total,
            "records",
        );
    }
    let (x_lo, x_hi) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.0), b.max(p.0)));
    let (y_lo, y_hi) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.1), b.max(p.1)));
    doc = doc
        .meta("points", points.len().to_string())
        .meta("x", format!("{} … {} {}", num(x_lo), num(x_hi), labels.0).trim().to_string())
        .meta("y", format!("{} … {} {}", num(y_lo), num(y_hi), labels.1).trim().to_string());
    if let Some(declared) = number("NPOINTS").filter(|n| *n as usize != points.len() && kind == Kind::Line) {
        doc = doc.note(format!("its header counts {} points, its data holds {}", num(declared), points.len()));
    }
    // An infrared spectrum's wavenumbers and an NMR spectrum's shifts
    // are drawn falling to the right, as their fields do.
    let kind_of_data = get("DATATYPE").unwrap_or("").to_uppercase();
    let x_reversed = kind_of_data.contains("INFRARED") || kind_of_data.contains("NMR");
    let name = |unit: &str, axis: &str| if unit.is_empty() { axis.to_string() } else { unit.to_lowercase() };
    let chart = Chart {
        title: get("TITLE").unwrap_or("Spectrum").to_string(),
        x_label: name(&labels.0, "x"),
        y_label: name(&labels.1, "y"),
        series: vec![Series { name: String::new(), points }],
        kind,
        x_reversed,
    };
    match chart.body() {
        Some(body) => doc.body(body),
        None => doc.note("its data holds no finite point").body(Body::None),
    }
}

// ---- CIF ----

/// One loop of a CIF block: its tags, and its rows of as many values.
#[derive(Debug, Default)]
pub(crate) struct Loop {
    pub tags: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Rows in the file, kept or not.
    pub total: usize,
}

impl Loop {
    /// The column of the tag that ends in `suffix`, any case.
    pub fn col(&self, tag: &str) -> Option<usize> {
        self.tags.iter().position(|t| t.eq_ignore_ascii_case(tag))
    }
}

/// One `data_` block: its single items and its loops.
#[derive(Debug, Default)]
pub(crate) struct Block {
    pub name: String,
    pub items: Vec<(String, String)>,
    pub loops: Vec<Loop>,
}

impl Block {
    pub fn get(&self, tag: &str) -> Option<&str> {
        self.items
            .iter()
            .find(|(t, _)| t.eq_ignore_ascii_case(tag))
            .map(|(_, v)| v.as_str())
            .filter(|v| !matches!(*v, "?" | "."))
    }

    /// The loop that holds `tag`.
    pub fn table(&self, tag: &str) -> Option<&Loop> {
        self.loops.iter().find(|l| l.col(tag).is_some())
    }
}

/// The most rows one loop keeps, and the most blocks one file is read to.
pub(crate) const LOOP_ROWS: usize = 200_000;
const BLOCKS: usize = 64;

/// A CIF's tokens: bare words, quoted strings, and `;` text fields.
/// `true` marks a quoted one (never a tag or a keyword).
fn cif_tokens(text: &str) -> impl Iterator<Item = (String, bool)> + '_ {
    let mut lines = text.lines().peekable();
    let mut rest = "";
    std::iter::from_fn(move || {
        loop {
            let s = rest.trim_start();
            if s.is_empty() || s.starts_with('#') {
                let line = lines.next()?;
                // A text field: from a line that opens with `;` to the next that does.
                if let Some(first) = line.strip_prefix(';') {
                    let mut field = first.to_string();
                    for l in lines.by_ref() {
                        if let Some(after) = l.strip_prefix(';') {
                            rest = after;
                            break;
                        }
                        if field.len() < 64 * 1024 {
                            field.push('\n');
                            field.push_str(l);
                        }
                    }
                    return Some((field.trim().to_string(), true));
                }
                rest = line;
                continue;
            }
            let quote = s.chars().next().filter(|c| *c == '\'' || *c == '"');
            if let Some(q) = quote {
                // A quote closes only before white space (or the line's end).
                let body = &s[1..];
                let end = body
                    .char_indices()
                    .find(|(i, c)| *c == q && body[i + 1..].chars().next().is_none_or(char::is_whitespace))
                    .map_or(body.len(), |(i, _)| i);
                rest = body.get(end + 1..).unwrap_or("");
                return Some((body[..end].to_string(), true));
            }
            let end = s.find(char::is_whitespace).unwrap_or(s.len());
            rest = &s[end..];
            return Some((s[..end].to_string(), false));
        }
    })
}

/// The blocks of a CIF or mmCIF file.
pub(crate) fn cif_blocks(text: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut tokens = cif_tokens(text).peekable();
    while let Some((tok, quoted)) = tokens.next() {
        let lower = tok.to_ascii_lowercase();
        if !quoted && lower.starts_with("data_") {
            if blocks.len() >= BLOCKS {
                break;
            }
            blocks.push(Block { name: tok[5..].to_string(), ..Block::default() });
            continue;
        }
        let Some(block) = blocks.last_mut() else { continue };
        if !quoted && lower == "loop_" {
            let mut l = Loop::default();
            while let Some((t, false)) = tokens.peek().filter(|(t, q)| !q && t.starts_with('_')) {
                l.tags.push(t.clone());
                tokens.next();
            }
            let width = l.tags.len().max(1);
            let mut row = Vec::with_capacity(width);
            // Values until the next tag, loop or block.
            while let Some((t, q)) = tokens.peek() {
                let low = t.to_ascii_lowercase();
                if !q && (t.starts_with('_') || low == "loop_" || low.starts_with("data_") || low.starts_with("save_"))
                {
                    break;
                }
                row.push(tokens.next().unwrap().0);
                if row.len() == width {
                    l.total += 1;
                    let full = std::mem::replace(&mut row, Vec::with_capacity(width));
                    if l.rows.len() < LOOP_ROWS {
                        l.rows.push(full);
                    }
                }
            }
            block.loops.push(l);
        } else if !quoted
            && tok.starts_with('_')
            && let Some((value, _)) = tokens.next_if(|(t, q)| *q || !t.starts_with('_'))
            && block.items.len() < 20_000
        {
            block.items.push((tok, value));
        }
    }
    blocks
}

/// A number without the uncertainty in brackets after it: `5.431(2)`.
pub(crate) fn cif_number(s: &str) -> Option<f64> {
    s.split('(').next()?.parse().ok()
}

/// A CIF crystal structure: its cell, symmetry and formula, and its
/// atom sites as a table.
pub(crate) fn cif(mut doc: Doc, text: &str) -> Doc {
    let blocks = cif_blocks(text);
    // The first block that describes a crystal; else the first of all.
    let Some(b) = blocks.iter().find(|b| b.get("_cell_length_a").is_some()).or(blocks.first()) else {
        return doc.note("no data block (data_…) in it").body(Body::None);
    };
    doc = doc.meta("block", &b.name);
    if blocks.len() > 1 {
        doc = doc.meta("blocks", blocks.len().to_string());
    }
    let first = |tags: &[&str]| tags.iter().find_map(|t| b.get(t));
    for (label, tags) in [
        ("name", &["_chemical_name_common", "_chemical_name_mineral", "_chemical_name_systematic"][..]),
        ("formula", &["_chemical_formula_sum", "_chemical_formula_structural"]),
        ("formula weight", &["_chemical_formula_weight"]),
        ("crystal system", &["_space_group_crystal_system", "_symmetry_cell_setting"]),
        ("space group", &["_space_group_name_H-M_alt", "_symmetry_space_group_name_H-M"]),
        ("space group number", &["_space_group_IT_number", "_symmetry_Int_Tables_number"]),
        ("Z", &["_cell_formula_units_Z"]),
        ("density (g/cm³)", &["_exptl_crystal_density_diffrn"]),
        ("temperature (K)", &["_diffrn_ambient_temperature", "_cell_measurement_temperature"]),
        ("R factor", &["_refine_ls_R_factor_gt", "_refine_ls_R_factor_all"]),
        ("journal", &["_journal_name_full"]),
        ("year", &["_journal_year"]),
    ] {
        if let Some(v) = first(tags) {
            doc = doc.meta(label, v.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }
    let cell = [
        "_cell_length_a",
        "_cell_length_b",
        "_cell_length_c",
        "_cell_angle_alpha",
        "_cell_angle_beta",
        "_cell_angle_gamma",
    ]
    .map(|t| b.get(t).and_then(cif_number));
    if let [Some(a), Some(bb), Some(c), Some(al), Some(be), Some(ga)] = cell {
        doc = doc.meta(
            "cell",
            format!("a {} Å, b {} Å, c {} Å, α {}°, β {}°, γ {}°", num(a), num(bb), num(c), num(al), num(be), num(ga)),
        );
        // The volume of the cell its edges and angles span.
        let (ca, cb, cg) = (al.to_radians().cos(), be.to_radians().cos(), ga.to_radians().cos());
        let v = a * bb * c * (1.0 - ca * ca - cb * cb - cg * cg + 2.0 * ca * cb * cg).max(0.0).sqrt();
        doc = doc.meta("cell volume", format!("{} Å³", num((v * 100.0).round() / 100.0)));
    }
    let symmetry =
        b.table("_space_group_symop_operation_xyz").or(b.table("_symmetry_equiv_pos_as_xyz")).map_or(0, |l| l.total);
    if symmetry > 0 {
        doc = doc.meta("symmetry operations", symmetry.to_string());
    }
    let Some(sites) = b.table("_atom_site_label").or(b.table("_atom_site_type_symbol")) else {
        // No atoms: what the block states, item by item.
        let rows: Vec<Vec<String>> = b.items.iter().map(|(t, v)| vec![t.clone(), v.clone()]).collect();
        let total = rows.len();
        return table(doc.note("no atom sites in it: its items are listed"), &["item", "value"], rows, total, "items");
    };
    let columns = [
        ("_atom_site_label", "label"),
        ("_atom_site_type_symbol", "element"),
        ("_atom_site_fract_x", "x"),
        ("_atom_site_fract_y", "y"),
        ("_atom_site_fract_z", "z"),
        ("_atom_site_occupancy", "occupancy"),
        ("_atom_site_U_iso_or_equiv", "U iso"),
        ("_atom_site_symmetry_multiplicity", "multiplicity"),
        ("_atom_site_Wyckoff_symbol", "Wyckoff"),
    ];
    let have: Vec<(usize, &str)> =
        columns.iter().filter_map(|(tag, name)| sites.col(tag).map(|i| (i, *name))).collect();
    let rows: Vec<Vec<String>> =
        sites.rows.iter().map(|r| have.iter().map(|(i, _)| r.get(*i).cloned().unwrap_or_default()).collect()).collect();
    let names: Vec<&str> = have.iter().map(|(_, n)| *n).collect();
    doc.summary = format!("{} · {} atom sites", doc.summary, sites.total);
    table(doc.meta("atom sites", sites.total.to_string()), &names, rows, sites.total, "atom sites")
}

// ---- Mascot generic format ----

/// A Mascot peak list: one row a spectrum.
pub(crate) fn mgf(mut doc: Doc, text: &str) -> Doc {
    let (mut rows, mut total, mut peaks_all) = (Vec::new(), 0usize, 0usize);
    // (title, precursor m/z, charge, retention time, peaks, base peak m/z, its intensity)
    let mut cur: Option<(String, String, String, String, usize, f64, f64)> = None;
    for line in text.lines().map(str::trim) {
        match (line, &mut cur) {
            ("BEGIN IONS", _) => {
                cur = Some((String::new(), String::new(), String::new(), String::new(), 0, 0.0, f64::NEG_INFINITY))
            }
            ("END IONS", Some(_)) => {
                let s = cur.take().unwrap();
                total += 1;
                peaks_all += s.4;
                if rows.len() < crate::schema::ROW_CAP {
                    let base = if s.4 > 0 { num(s.5) } else { String::new() };
                    rows.push(vec![total.to_string(), s.0, s.1, s.2, s.3, s.4.to_string(), base]);
                }
            }
            (l, Some(s)) => match l.split_once('=') {
                Some((k, v)) if k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') => match k {
                    "TITLE" => s.0 = v.to_string(),
                    "PEPMASS" => s.1 = v.split_whitespace().next().unwrap_or("").to_string(),
                    "CHARGE" => s.2 = v.to_string(),
                    "RTINSECONDS" => s.3 = v.to_string(),
                    _ => {}
                },
                _ => {
                    let mut n = l.split_whitespace().map(|w| w.parse::<f64>());
                    if let (Some(Ok(mz)), Some(Ok(i))) = (n.next(), n.next()) {
                        s.4 += 1;
                        if i > s.6 {
                            (s.5, s.6) = (mz, i);
                        }
                    }
                }
            },
            // Before the first spectrum: the search's own parameters.
            (l, None) => {
                if let Some((k, v)) = l
                    .split_once('=')
                    .filter(|(k, _)| matches!(*k, "COM" | "INSTRUMENT" | "CHARGE" | "MASS") && total == 0)
                {
                    doc = doc.meta(k.to_lowercase(), v);
                }
            }
        }
    }
    doc = doc.meta("spectra", total.to_string()).meta("peaks", peaks_all.to_string());
    doc.summary = format!("{} · {total} spectra", doc.summary);
    table(
        doc,
        &["#", "title", "precursor m/z", "charge", "retention (s)", "peaks", "base peak m/z"],
        rows,
        total,
        "spectra",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sci::lab::{id, meta, open, svg, table as rows_of};

    #[test]
    fn asdf_forms_decode_to_the_same_values() {
        // The standard's own example: one series in each form.
        let want = [1000.0, 2000.0, 2001.0, 2002.0, 2003.0, 2003.0, 2003.0];
        for lines in [
            &["1 1000 2000 2001 2002 2003 2003 2003"][..],
            &["1+1000+2000+2001+2002+2003+2003+2003"],
            &["1A000B000B001B002B003B003B003"],
            &["1A000J000JJJ%%"],
            &["1A000J000JU%T"],
            // A line that ends on a difference: the next repeats its last Y.
            &["1A000J000J", "3B001JJ%%"],
        ] {
            let (mut out, mut carry) = (Vec::new(), None);
            for l in lines {
                assert!(asdf_line(l, &mut carry, &mut out).is_some(), "{l}");
            }
            assert_eq!(out, want, "{lines:?}");
        }
        assert!(asdf_line("1 2 x", &mut None, &mut Vec::new()).is_none());
        assert!(asdf_line("", &mut None, &mut Vec::new()).is_none());
    }

    const IR: &str = "##TITLE=Sample infrared spectrum\n##JCAMP-DX=4.24\n##DATA TYPE=INFRARED SPECTRUM\n##ORIGIN=A laboratory\n\
        ##XUNITS=1/CM\n##YUNITS=TRANSMITTANCE\n##XFACTOR=1.0\n##YFACTOR=0.001\n##FIRSTX=400\n##LASTX=412\n##NPOINTS=7\n\
        ##XYDATA=(X++(Y..Y))\n400 900 880 700 $$ a comment\n406 400J00J00K00\n##END=\n";

    #[test]
    fn a_jcamp_spectrum_is_drawn_with_its_axes() {
        let doc = open("ir.jdx", IR);
        assert_eq!(doc.format, "jcamp");
        assert_eq!((meta(&doc, "title"), meta(&doc, "data type")), ("Sample infrared spectrum", "INFRARED SPECTRUM"));
        assert_eq!(meta(&doc, "points"), "7");
        assert_eq!(meta(&doc, "x"), "400 … 412 1/CM");
        assert_eq!(meta(&doc, "y"), "0.4 … 0.9 TRANSMITTANCE");
        let drawn = svg(&doc);
        assert_eq!(drawn.matches("<path").count(), 1);
        for word in ["Sample infrared spectrum", ">1/cm<", ">transmittance<"] {
            assert!(drawn.contains(word), "{word}");
        }
        assert_eq!(id("ir.txt", IR), "jcamp");
        let peaks = "##TITLE=Peaks\n##JCAMP-DX=5.0\n##DATA TYPE=MASS SPECTRUM\n##XUNITS=M/Z\n##YUNITS=RELATIVE ABUNDANCE\n\
                     ##NPOINTS=3\n##PEAK TABLE=(XY..XY)\n15,20 28,100;\n44,60\n##END=\n";
        let doc = open("ms.jdx", peaks);
        assert_eq!((meta(&doc, "points"), meta(&doc, "x")), ("3", "15 … 44 M/Z"));
        assert_eq!(svg(&doc).matches('V').count(), 3);
        let doc = open("bare.jdx", "##TITLE=Nothing\n##JCAMP-DX=5.0\n##END=\n");
        assert_eq!(rows_of(&doc).2, 3);
    }

    const SALT: &str = "#a comment\ndata_NaCl\n_chemical_name_mineral 'Halite'\n_chemical_formula_sum 'Cl Na'\n\
        _cell_length_a 5.6402(2)\n_cell_length_b 5.6402\n_cell_length_c 5.6402\n_cell_angle_alpha 90\n_cell_angle_beta 90\n_cell_angle_gamma 90\n\
        _symmetry_space_group_name_H-M 'F m -3 m'\n_symmetry_Int_Tables_number 225\n_publ_section_title\n;\n A title\n over two lines\n;\n\
        loop_\n_atom_site_label\n_atom_site_type_symbol\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\n_atom_site_occupancy\n\
        Na1 Na 0.0 0.0 0.0 1.0\nCl1 Cl 0.5 0.5 0.5 1.0\nloop_\n_symmetry_equiv_pos_as_xyz\n'x, y, z'\n'-x, -y, z'\n";

    #[test]
    fn a_cif_says_its_cell_and_lists_its_atoms() {
        let doc = open("salt.cif", SALT);
        assert_eq!(doc.format, "cif");
        assert_eq!(
            (meta(&doc, "name"), meta(&doc, "formula"), meta(&doc, "space group")),
            ("Halite", "Cl Na", "F m -3 m")
        );
        assert_eq!(meta(&doc, "cell"), "a 5.6402 Å, b 5.6402 Å, c 5.6402 Å, α 90°, β 90°, γ 90°");
        assert_eq!(meta(&doc, "cell volume"), "179.43 Å³");
        assert_eq!(meta(&doc, "symmetry operations"), "2");
        let (columns, rows, total) = rows_of(&doc);
        assert_eq!((columns, total), (&["label", "element", "x", "y", "z", "occupancy"].map(String::from)[..], 2));
        assert_eq!(rows[1], ["Cl1", "Cl", "0.5", "0.5", "0.5", "1.0"]);
        assert_eq!(id("salt.txt", SALT), "cif");
        let blocks = cif_blocks(SALT);
        assert_eq!(blocks[0].get("_publ_section_title"), Some("A title\n over two lines"));
        for bad in ["data_x\nloop_\n", "data_x\n_a\n", "loop_ _a 1 2 3", "data_x\n;\nnever closed", "data_x _a 'open"] {
            _ = cif_blocks(bad);
            _ = open("bad.cif", bad);
        }
    }

    #[test]
    fn a_peak_list_is_one_row_a_spectrum() {
        let text = "COM=A search\nBEGIN IONS\nTITLE=Scan 1\nPEPMASS=445.12 1000\nCHARGE=2+\nRTINSECONDS=61.5\n100.1 5\n200.2 50\n300.3 7\nEND IONS\n\
                    BEGIN IONS\nTITLE=Scan 2\nPEPMASS=500.5\nEND IONS\n";
        let doc = open("run.mgf", text);
        assert_eq!(doc.format, "mgf");
        assert_eq!((meta(&doc, "spectra"), meta(&doc, "peaks"), meta(&doc, "com")), ("2", "3", "A search"));
        let (_, rows, _) = rows_of(&doc);
        assert_eq!(rows[0][1..], ["Scan 1", "445.12", "2+", "61.5", "3", "200.2"]);
        assert_eq!(rows[1][5..], ["0", ""]);
        assert_eq!(id("run.txt", text), "mgf");
    }
}
