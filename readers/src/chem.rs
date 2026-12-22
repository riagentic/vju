//! Chemistry: molecules drawn from their atoms and bonds, spectra
//! drawn as plots, crystal structures and mass spectrometry runs.
//!
//! This file reads the molecule formats (Molfile and SDF, MOL2, XYZ,
//! CML, PQR, GROMACS) into one [`Mol`], and the lists of identifiers
//! (SMILES, InChI); `chem_draw` draws a `Mol` as a skeletal formula,
//! `chem_data` reads spectra, peak lists and CIF.

use crate::chem_draw;
use crate::plot::num;
use crate::schema::{Body, Doc};
use crate::sci::{Src, table};
use crate::scixml::{self, Ev};
use std::collections::BTreeMap;

/// The formats this module reads.
pub(crate) const IDS: &[&str] =
    &["mol", "sdf", "mol2", "xyz", "cml", "smiles", "inchi", "pqr", "gro", "cif", "jcamp", "mgf"];

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    let text = src.text();
    match id {
        "mol" | "sdf" => sdf(doc, &text),
        "mol2" => mol2(doc, &text),
        "xyz" => xyz(doc, &text),
        "cml" => cml(doc, &text),
        "smiles" => smiles(doc, &text),
        "inchi" => inchi(doc, &text),
        "pqr" => pqr(doc, &text),
        "gro" => gro(doc, &text),
        "cif" => crate::chem_data::cif(doc, &text),
        "jcamp" => crate::chem_data::jcamp(doc, &text),
        _ => crate::chem_data::mgf(doc, &text),
    }
}

// ---- elements ----

/// The elements by atomic number (from 1): symbol, standard atomic
/// weight, covalent radius in ångström.
const ELEMENTS: [(&str, f64, f64); 92] = [
    ("H", 1.008, 0.31),
    ("He", 4.0026, 0.28),
    ("Li", 6.94, 1.28),
    ("Be", 9.0122, 0.96),
    ("B", 10.81, 0.84),
    ("C", 12.011, 0.76),
    ("N", 14.007, 0.71),
    ("O", 15.999, 0.66),
    ("F", 18.998, 0.57),
    ("Ne", 20.180, 0.58),
    ("Na", 22.990, 1.66),
    ("Mg", 24.305, 1.41),
    ("Al", 26.982, 1.21),
    ("Si", 28.085, 1.11),
    ("P", 30.974, 1.07),
    ("S", 32.06, 1.05),
    ("Cl", 35.45, 1.02),
    ("Ar", 39.948, 1.06),
    ("K", 39.098, 2.03),
    ("Ca", 40.078, 1.76),
    ("Sc", 44.956, 1.70),
    ("Ti", 47.867, 1.60),
    ("V", 50.942, 1.53),
    ("Cr", 51.996, 1.39),
    ("Mn", 54.938, 1.39),
    ("Fe", 55.845, 1.32),
    ("Co", 58.933, 1.26),
    ("Ni", 58.693, 1.24),
    ("Cu", 63.546, 1.32),
    ("Zn", 65.38, 1.22),
    ("Ga", 69.723, 1.22),
    ("Ge", 72.630, 1.20),
    ("As", 74.922, 1.19),
    ("Se", 78.971, 1.20),
    ("Br", 79.904, 1.20),
    ("Kr", 83.798, 1.16),
    ("Rb", 85.468, 2.20),
    ("Sr", 87.62, 1.95),
    ("Y", 88.906, 1.90),
    ("Zr", 91.224, 1.75),
    ("Nb", 92.906, 1.64),
    ("Mo", 95.95, 1.54),
    ("Tc", 98.0, 1.47),
    ("Ru", 101.07, 1.46),
    ("Rh", 102.91, 1.42),
    ("Pd", 106.42, 1.39),
    ("Ag", 107.87, 1.45),
    ("Cd", 112.41, 1.44),
    ("In", 114.82, 1.42),
    ("Sn", 118.71, 1.39),
    ("Sb", 121.76, 1.39),
    ("Te", 127.60, 1.38),
    ("I", 126.90, 1.39),
    ("Xe", 131.29, 1.40),
    ("Cs", 132.91, 2.44),
    ("Ba", 137.33, 2.15),
    ("La", 138.91, 2.07),
    ("Ce", 140.12, 2.04),
    ("Pr", 140.91, 2.03),
    ("Nd", 144.24, 2.01),
    ("Pm", 145.0, 1.99),
    ("Sm", 150.36, 1.98),
    ("Eu", 151.96, 1.98),
    ("Gd", 157.25, 1.96),
    ("Tb", 158.93, 1.94),
    ("Dy", 162.50, 1.92),
    ("Ho", 164.93, 1.92),
    ("Er", 167.26, 1.89),
    ("Tm", 168.93, 1.90),
    ("Yb", 173.05, 1.87),
    ("Lu", 174.97, 1.87),
    ("Hf", 178.49, 1.75),
    ("Ta", 180.95, 1.70),
    ("W", 183.84, 1.62),
    ("Re", 186.21, 1.51),
    ("Os", 190.23, 1.44),
    ("Ir", 192.22, 1.41),
    ("Pt", 195.08, 1.36),
    ("Au", 196.97, 1.36),
    ("Hg", 200.59, 1.32),
    ("Tl", 204.38, 1.45),
    ("Pb", 207.2, 1.46),
    ("Bi", 208.98, 1.48),
    ("Po", 209.0, 1.40),
    ("At", 210.0, 1.50),
    ("Rn", 222.0, 1.50),
    ("Fr", 223.0, 2.60),
    ("Ra", 226.0, 2.21),
    ("Ac", 227.0, 2.15),
    ("Th", 232.04, 2.06),
    ("Pa", 231.04, 2.00),
    ("U", 238.03, 1.96),
];

/// An element's weight and covalent radius, by its symbol as [`symbol`]
/// writes it. Deuterium and tritium are hydrogens of their own weight.
pub(crate) fn element(sym: &str) -> Option<(f64, f64)> {
    match sym {
        "D" => Some((2.014, 0.31)),
        "T" => Some((3.016, 0.31)),
        _ => ELEMENTS.iter().find(|e| e.0 == sym).map(|e| (e.1, e.2)),
    }
}

/// A symbol as the table writes it (`CL` and `cl` are `Cl`); an atomic
/// number is its element's symbol. What is no element stays as written
/// (`R`, `X`, `*`), at most a few chars of it.
pub(crate) fn symbol(raw: &str) -> String {
    let raw = raw.trim();
    if let Ok(z) = raw.parse::<usize>() {
        return z.checked_sub(1).and_then(|i| ELEMENTS.get(i)).map_or_else(|| raw.to_string(), |e| e.0.to_string());
    }
    let mut c = raw.chars();
    let s: String =
        c.next().map(|f| f.to_ascii_uppercase()).into_iter().chain(c.map(|r| r.to_ascii_lowercase())).take(6).collect();
    if element(&s).is_some() || !raw.is_ascii() { s } else { raw.chars().take(6).collect() }
}

// ---- a molecule ----

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Atom {
    /// The element's symbol (see [`symbol`]).
    pub el: String,
    pub p: [f64; 3],
    pub charge: i32,
    /// The valence the file states, when it does.
    pub valence: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bond {
    pub a: usize,
    pub b: usize,
    /// 1, 2, 3, or 4 for aromatic.
    pub order: u8,
    /// 1: a wedge from `a` toward the reader; 6: a hashed one away.
    pub stereo: u8,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Mol {
    pub name: String,
    pub atoms: Vec<Atom>,
    pub bonds: Vec<Bond>,
    /// Hydrogens may be left out of the file: valence fills them in.
    pub implicit: bool,
}

impl Mol {
    /// The hydrogens each atom carries without the file listing them:
    /// counted only where valence leaves no doubt (B, C, N, O, Si, P, S
    /// and the halogens at their lowest valence).
    pub fn implicit_h(&self) -> Vec<u32> {
        let mut h = vec![0u32; self.atoms.len()];
        if !self.implicit {
            return h;
        }
        // (sum of bond orders, aromatic bonds) per atom.
        let mut sum = vec![(0u32, 0u32); self.atoms.len()];
        for b in &self.bonds {
            for i in [b.a, b.b] {
                if b.order == 4 {
                    sum[i].1 += 1;
                } else {
                    sum[i].0 += u32::from(b.order);
                }
            }
        }
        for (i, a) in self.atoms.iter().enumerate() {
            let (plain, aromatic) = sum[i];
            // An aromatic atom shares one double bond among its ring bonds.
            let used = plain + aromatic + u32::from(aromatic > 0);
            if let Some(v) = a.valence {
                h[i] = v.saturating_sub(used);
                continue;
            }
            let q = a.charge;
            let valence: u32 = match (a.el.as_str(), q) {
                ("B", 0) => 3,
                ("B", -1) => 4,
                ("C", 0) | ("Si", 0) => 4,
                ("C", 1 | -1) => 3,
                ("N", 0) | ("P", 0) if aromatic == 0 => 3,
                ("N", 1) | ("P", 1) => 4,
                ("N", -1) => 2,
                ("O", 0) | ("S", 0) if aromatic == 0 => 2,
                ("O", 1) | ("S", 1) => 3,
                ("O", -1) | ("S", -1) => 1,
                ("F" | "Cl" | "Br" | "I", 0) => 1,
                _ => 0,
            };
            h[i] = valence.saturating_sub(used);
        }
        h
    }

    /// The formula in Hill order with its net charge, and the molecular
    /// weight when every atom is an element.
    pub fn formula(&self) -> (String, Option<f64>) {
        let mut count: BTreeMap<&str, u32> = BTreeMap::new();
        for a in &self.atoms {
            *count.entry(a.el.as_str()).or_default() += 1;
        }
        let h: u32 = self.implicit_h().iter().sum();
        if h > 0 {
            *count.entry("H").or_default() += h;
        }
        formula_of(&count, self.atoms.iter().map(|a| a.charge).sum())
    }
}

/// Element counts as a Hill formula (carbon, hydrogen, then the rest by
/// name; all by name without carbon) and their weight.
pub(crate) fn formula_of(count: &BTreeMap<&str, u32>, charge: i32) -> (String, Option<f64>) {
    let mut order: Vec<&str> = count.keys().copied().collect();
    if count.contains_key("C") {
        order.sort_by_key(|e| (*e != "C", *e != "H", *e));
    }
    let mut out = String::new();
    let mut weight = Some(0.0);
    for e in order {
        let n = count[e];
        out.push_str(e);
        if n > 1 {
            out.push_str(&n.to_string());
        }
        weight = weight.zip(element(e)).map(|(w, (m, _))| w + m * f64::from(n));
    }
    if charge != 0 {
        let n = charge.unsigned_abs();
        out.push_str(&format!(
            " ({}{})",
            if n > 1 { n.to_string() } else { String::new() },
            if charge > 0 { '+' } else { '−' }
        ));
    }
    (out, weight.filter(|_| !count.is_empty()))
}

/// The most atoms a molecule is drawn at: a protein is a table.
const DRAW_CAP: usize = 1500;

/// `doc` with the molecule's facts, and its drawing — or, for one too
/// big to draw or without coordinates, its atoms as a table.
pub(crate) fn show(mut doc: Doc, mol: &Mol) -> Doc {
    let (formula, weight) = mol.formula();
    if !mol.name.trim().is_empty() {
        doc = doc.meta("name", mol.name.trim());
    }
    if !formula.is_empty() {
        doc.summary = format!("{} · {formula}", doc.summary);
        doc = doc.meta("formula", &formula);
    }
    if let Some(w) = weight {
        doc = doc.meta("molecular weight", format!("{} g/mol", num((w * 1000.0).round() / 1000.0)));
    }
    let hydrogens = mol.atoms.iter().filter(|a| a.el == "H").count();
    doc = doc
        .meta("atoms", format!("{} ({} heavy)", mol.atoms.len(), mol.atoms.len() - hydrogens))
        .meta("bonds", mol.bonds.len().to_string());
    if mol.atoms.is_empty() {
        return doc.note("no atoms in it: nothing to draw").body(Body::None);
    }
    let why = if mol.atoms.len() > DRAW_CAP {
        format!("{} atoms are too many to draw as a formula: its atoms are listed", mol.atoms.len())
    } else {
        match chem_draw::draw(mol) {
            Some((svg, w, h)) => return doc.body(crate::plot::svg_body(&svg, w, h)),
            None => "its atoms have no coordinates to draw from: they are listed".to_string(),
        }
    };
    let rows = mol
        .atoms
        .iter()
        .take(crate::schema::ROW_CAP)
        .enumerate()
        .map(|(i, a)| {
            vec![(i + 1).to_string(), a.el.clone(), num(a.p[0]), num(a.p[1]), num(a.p[2]), a.charge.to_string()]
        })
        .collect();
    table(doc.note(why), &["#", "element", "x", "y", "z", "charge"], rows, mol.atoms.len(), "atoms")
}

// ---- MDL Molfile and SDF ----

/// A value in fixed columns `a..b` of a line.
fn col<T: std::str::FromStr>(line: &str, a: usize, b: usize) -> Option<T> {
    line.get(a..b.min(line.len()))?.trim().parse().ok()
}

/// A Molfile's counts line: atoms, bonds, and whether it is V3000.
pub(crate) fn counts(line: &str) -> Option<(usize, usize, bool)> {
    let v3 = line.trim_end().ends_with("V3000");
    if !v3 && !line.trim_end().ends_with("V2000") {
        // The oldest files have no version: two counts in columns still.
        if !(6..=40).contains(&line.len()) {
            return None;
        }
        return col(line, 0, 3).zip(col(line, 3, 6)).map(|(a, b)| (a, b, false));
    }
    let fixed = col(line, 0, 3).zip(col(line, 3, 6));
    let mut split = line.split_whitespace().map(|t| t.parse().ok());
    let (a, b) = fixed.or_else(|| split.next()?.zip(split.next()?))?;
    Some((a, b, v3))
}

/// One Molfile block (its header, counts, atoms, bonds, properties).
pub(crate) fn molblock(lines: &[&str]) -> Option<Mol> {
    // The counts line is the fourth; a file that lost a header line
    // still has it among its first four.
    let at = (0..lines.len().min(4))
        .rev()
        .find(|i| lines[*i].trim_end().ends_with("V2000") || lines[*i].trim_end().ends_with("V3000"));
    let at = at.or_else(|| (lines.len() > 3 && counts(lines[3]).is_some()).then_some(3))?;
    let (na, nb, v3) = counts(lines[at])?;
    let mut mol = Mol {
        name: if at >= 3 { lines[at - 3].trim().to_string() } else { String::new() },
        implicit: true,
        ..Mol::default()
    };
    if v3 {
        return Some(v3000(mol, &lines[at + 1..]));
    }
    for l in lines.get(at + 1..)?.iter().take(na) {
        let fixed = (|| Some((col(l, 0, 10)?, col(l, 10, 20)?, col(l, 20, 30)?, l.get(31..34.min(l.len()))?.trim())))();
        let (x, y, z, sym) = fixed.filter(|f: &(f64, f64, f64, &str)| !f.3.is_empty()).or_else(|| {
            let mut t = l.split_whitespace();
            Some((t.next()?.parse().ok()?, t.next()?.parse().ok()?, t.next()?.parse().ok()?, t.next()?))
        })?;
        let charge = match col::<u8>(l, 36, 39) {
            Some(c @ 1..=3) => 4 - i32::from(c),
            Some(c @ 5..=7) => 4 - i32::from(c),
            _ => 0,
        };
        let valence = col::<u32>(l, 48, 51).filter(|v| *v > 0).map(|v| if v == 15 { 0 } else { v });
        mol.atoms.push(Atom { el: symbol(sym), p: [x, y, z], charge, valence });
    }
    if mol.atoms.len() < na {
        return Some(mol);
    }
    for l in lines[at + 1 + na..].iter().take(nb) {
        let fixed = (|| Some((col(l, 0, 3)?, col(l, 3, 6)?, col(l, 6, 9)?)))();
        let Some((a, b, order)) = fixed.or_else(|| {
            let mut t = l.split_whitespace().map(|t| t.parse::<usize>().ok());
            Some((t.next()??, t.next()??, t.next()??))
        }) else {
            break;
        };
        if a == 0 || b == 0 || a > na || b > na || a == b {
            continue;
        }
        let stereo = col::<u8>(l, 9, 12).unwrap_or(0);
        mol.bonds.push(Bond {
            a: a - 1,
            b: b - 1,
            order: if (1..=4).contains(&order) { order as u8 } else { 1 },
            stereo,
        });
    }
    for l in lines[(at + 1 + na + nb).min(lines.len())..].iter().take_while(|l| !l.starts_with("M  END")) {
        if let Some(rest) = l.strip_prefix("M  CHG") {
            let n: Vec<i32> = rest.split_whitespace().skip(1).filter_map(|t| t.parse().ok()).collect();
            for pair in n.as_chunks::<2>().0 {
                if let Some(a) = usize::try_from(pair[0]).ok().and_then(|i| mol.atoms.get_mut(i.wrapping_sub(1))) {
                    a.charge = pair[1].clamp(-15, 15);
                }
            }
        }
    }
    Some(mol)
}

/// A V3000 block's atoms and bonds (`M  V30 …` lines).
fn v3000(mut mol: Mol, lines: &[&str]) -> Mol {
    let mut index: BTreeMap<usize, usize> = BTreeMap::new();
    let mut block = "";
    for l in lines.iter().take_while(|l| !l.starts_with("M  END")) {
        let Some(l) = l.strip_prefix("M  V30 ") else { continue };
        let t: Vec<&str> = l.split_whitespace().collect();
        match t.as_slice() {
            ["BEGIN", b, ..] => {
                block = if *b == "ATOM" {
                    "atom"
                } else if *b == "BOND" {
                    "bond"
                } else {
                    ""
                }
            }
            ["END", ..] => block = "",
            [id, sym, x, y, z, _, rest @ ..] if block == "atom" => {
                let (Ok(id), Ok(x), Ok(y), Ok(z)) = (id.parse(), x.parse(), y.parse(), z.parse()) else { continue };
                let key = |k: &str| rest.iter().find_map(|r| r.strip_prefix(k)?.parse::<i32>().ok());
                index.insert(id, mol.atoms.len());
                mol.atoms.push(Atom {
                    el: symbol(sym),
                    p: [x, y, z],
                    charge: key("CHG=").unwrap_or(0).clamp(-15, 15),
                    valence: key("VAL=").map(|v| v.max(0) as u32),
                });
            }
            [_, order, a, b, rest @ ..] if block == "bond" => {
                let (Ok(order), Some(a), Some(b)) = (
                    order.parse::<u8>(),
                    a.parse().ok().and_then(|a| index.get(&a)),
                    b.parse().ok().and_then(|b| index.get(&b)),
                ) else {
                    continue;
                };
                let stereo = match rest.iter().find_map(|r| r.strip_prefix("CFG=")) {
                    Some("1") => 1,
                    Some("3") => 6,
                    _ => 0,
                };
                if a != b {
                    mol.bonds.push(Bond {
                        a: *a,
                        b: *b,
                        order: if (1..=4).contains(&order) { order } else { 1 },
                        stereo,
                    });
                }
            }
            _ => {}
        }
    }
    mol
}

/// The data items after a record's Molfile: `> <NAME>` and its value.
fn sd_fields<'a>(lines: &[&'a str]) -> Vec<(&'a str, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        i += 1;
        let Some(name) =
            l.strip_prefix('>').and_then(|l| l.split_once('<')).and_then(|(_, r)| r.split_once('>')).map(|(n, _)| n)
        else {
            continue;
        };
        let mut value = Vec::new();
        while i < lines.len() && !lines[i].trim().is_empty() && !lines[i].starts_with("> ") {
            value.push(lines[i].trim());
            i += 1;
        }
        out.push((name, value.join("; ")));
    }
    out
}

/// A Molfile, or an SDF's records: one is drawn, several are a table
/// of their names, formulas and data fields.
fn sdf(mut doc: Doc, text: &str) -> Doc {
    let lines: Vec<&str> = text.lines().collect();
    let mut records: Vec<&[&str]> = lines.split(|l| l.trim_end() == "$$$$").collect();
    if records.last().is_some_and(|r| r.iter().all(|l| l.trim().is_empty())) && records.len() > 1 {
        records.pop();
    }
    let fields_of =
        |r: &[&'_ str]| -> usize { r.iter().position(|l| l.starts_with("M  END")).map_or(r.len(), |e| e + 1) };
    if records.len() == 1 {
        let r = records[0];
        let Some(mol) = molblock(r) else {
            return doc.note("no Molfile counts line in it").body(Body::None);
        };
        for (k, v) in sd_fields(&r[fields_of(r)..]).into_iter().take(40) {
            doc = doc.meta(k, v);
        }
        return show(doc, &mol);
    }
    // The columns: the data fields of the first records, in file order.
    let mut keys: Vec<&str> = Vec::new();
    for r in records.iter().take(200) {
        for (k, _) in sd_fields(&r[fields_of(r)..]) {
            if !keys.contains(&k) && keys.len() < 24 {
                keys.push(k);
            }
        }
    }
    let rows = records
        .iter()
        .take(crate::schema::ROW_CAP)
        .enumerate()
        .map(|(i, r)| {
            let mol = molblock(r).unwrap_or_default();
            let (formula, weight) = mol.formula();
            let fields = sd_fields(&r[fields_of(r)..]);
            let mut row = vec![
                (i + 1).to_string(),
                mol.name.clone(),
                formula,
                weight.map(|w| num((w * 100.0).round() / 100.0)).unwrap_or_default(),
                mol.atoms.len().to_string(),
                mol.bonds.len().to_string(),
            ];
            row.extend(
                keys.iter().map(|k| fields.iter().find(|(f, _)| f == k).map(|(_, v)| v.clone()).unwrap_or_default()),
            );
            row
        })
        .collect();
    let mut columns = vec!["#", "name", "formula", "weight", "atoms", "bonds"];
    columns.extend(&keys);
    doc = doc
        .meta("structures", records.len().to_string())
        .note("several structures: each is a row with its data fields; a file of one is drawn");
    table(doc, &columns, rows, records.len(), "structures")
}

// ---- Tripos MOL2 ----

fn mol2(mut doc: Doc, text: &str) -> Doc {
    let mut mol = Mol::default();
    let (mut section, mut molecules, mut head) = ("", 0usize, 0usize);
    let mut index: BTreeMap<usize, usize> = BTreeMap::new();
    let mut kind = String::new();
    for l in text.lines() {
        if let Some(s) = l.trim().strip_prefix("@<TRIPOS>") {
            molecules += usize::from(s == "MOLECULE");
            // Only the first molecule is read.
            section = if molecules > 1 { "" } else { s };
            head = 0;
            continue;
        }
        let t: Vec<&str> = l.split_whitespace().collect();
        match section {
            "MOLECULE" => {
                match head {
                    0 => mol.name = l.trim().to_string(),
                    2 => kind = l.trim().to_string(),
                    _ => {}
                }
                head += 1;
            }
            "ATOM" => {
                let [id, name, x, y, z, ty, ..] = t.as_slice() else { continue };
                let (Ok(id), Ok(x), Ok(y), Ok(z)) = (id.parse(), x.parse(), y.parse(), z.parse()) else { continue };
                // The SYBYL type names the element before its dot (`C.ar`).
                let el = symbol(ty.split('.').next().unwrap_or(ty));
                let el = if element(&el).is_some() {
                    el
                } else {
                    symbol(name.trim_end_matches(|c: char| !c.is_ascii_alphabetic()))
                };
                index.insert(id, mol.atoms.len());
                mol.atoms.push(Atom { el, p: [x, y, z], ..Atom::default() });
            }
            "BOND" => {
                let [_, a, b, ty, ..] = t.as_slice() else { continue };
                let (Some(a), Some(b)) =
                    (a.parse().ok().and_then(|a| index.get(&a)), b.parse().ok().and_then(|b| index.get(&b)))
                else {
                    continue;
                };
                let order = match *ty {
                    "2" => 2,
                    "3" => 3,
                    "ar" => 4,
                    _ => 1,
                };
                if a != b {
                    mol.bonds.push(Bond { a: *a, b: *b, order, stereo: 0 });
                }
            }
            _ => {}
        }
    }
    if !kind.is_empty() {
        doc = doc.meta("kind", kind);
    }
    if molecules > 1 {
        doc = doc.meta("molecules", molecules.to_string()).note(format!("the first of {molecules} molecules is shown"));
    }
    show(doc, &mol)
}

// ---- XYZ ----

/// The most atoms bonds are looked for among (every pair is measured).
const BOND_SEARCH_CAP: usize = 3000;

/// Bonds by distance: two atoms closer than their covalent radii and
/// 0.45 Å are bonded. Their orders are not known.
pub(crate) fn infer_bonds(mol: &mut Mol) {
    if mol.atoms.len() > BOND_SEARCH_CAP {
        return;
    }
    let radius: Vec<f64> = mol.atoms.iter().map(|a| element(&a.el).map_or(0.0, |e| e.1)).collect();
    for i in 0..mol.atoms.len() {
        for j in i + 1..mol.atoms.len() {
            if radius[i] == 0.0 || radius[j] == 0.0 {
                continue;
            }
            let (p, q) = (mol.atoms[i].p, mol.atoms[j].p);
            let d2: f64 = (0..3).map(|k| (p[k] - q[k]).powi(2)).sum();
            let reach = radius[i] + radius[j] + 0.45;
            if d2 > 0.16 && d2 <= reach * reach {
                mol.bonds.push(Bond { a: i, b: j, order: 1, stereo: 0 });
            }
        }
    }
}

fn xyz(mut doc: Doc, text: &str) -> Doc {
    let mut lines = text.lines();
    let Some(n) = lines.next().and_then(|l| l.trim().parse::<usize>().ok()) else {
        return doc.note("its first line is not an atom count").body(Body::None);
    };
    let mut mol = Mol { name: lines.next().unwrap_or("").trim().to_string(), ..Mol::default() };
    for l in lines.by_ref().take(n) {
        let mut t = l.split_whitespace();
        let (Some(sym), Some(x), Some(y), Some(z)) = (t.next(), t.next(), t.next(), t.next()) else { break };
        let (Ok(x), Ok(y), Ok(z)) = (x.parse(), y.parse(), z.parse()) else { break };
        mol.atoms.push(Atom { el: symbol(sym), p: [x, y, z], ..Atom::default() });
    }
    if mol.atoms.len() < n {
        doc = doc.note(format!("it says {n} atoms and holds {}", mol.atoms.len()));
    }
    // More frames follow when the next line is a count again.
    let rest = lines.filter(|l| !l.trim().is_empty()).count();
    if rest > 0 && n > 0 {
        let frames = 1 + rest / (n + 2);
        doc = doc.meta("frames", frames.to_string()).note(format!("the first of {frames} frames is shown"));
    }
    infer_bonds(&mut mol);
    if !mol.bonds.is_empty() {
        doc = doc.note("bonds are inferred from the distances between atoms; their orders are not known");
    }
    show(doc, &mol)
}

// ---- CML ----

fn cml(mut doc: Doc, text: &str) -> Doc {
    let mut mol = Mol { implicit: true, ..Mol::default() };
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    // `molecules` counts those with atoms of their own; the first is
    // the one read, `past` it nothing more is.
    let (mut molecules, mut planar, mut in_name, mut fresh, mut past) = (0usize, true, false, false, false);
    let order_of = |o: Option<String>| match o.as_deref().map(str::trim) {
        Some("2" | "D" | "d") => 2,
        Some("3" | "T" | "t") => 3,
        Some("A" | "a" | "1.5") => 4,
        _ => 1,
    };
    for ev in scixml::events(text) {
        if fresh && matches!(ev, Ev::Open { name: "atom" | "atomArray", .. }) {
            fresh = false;
            molecules += 1;
            past = molecules > 1;
        }
        match ev {
            Ev::Open { name: "molecule", attrs, .. } => {
                fresh = true;
                if mol.name.is_empty() && molecules == 0 {
                    mol.name = scixml::attr(attrs, "title").or_else(|| scixml::attr(attrs, "id")).unwrap_or_default();
                }
            }
            Ev::Open { name: "name", .. } => in_name = true,
            Ev::Close("name") => in_name = false,
            Ev::Text(t) if in_name && (molecules == 0 || (molecules == 1 && !fresh)) => {
                // A name said in words is better than an id.
                mol.name = scixml::unescape(t.trim());
                in_name = false;
            }
            Ev::Open { name: "atom" | "atomArray" | "bond" | "bondArray", .. } if past => {}
            Ev::Open { name: "atom", attrs, .. } => {
                let n = |k: &str| scixml::attr_num(attrs, k);
                let p = match (n("x2"), n("y2"), n("x3"), n("y3"), n("z3")) {
                    (Some(x), Some(y), ..) => [x, y, 0.0],
                    (_, _, Some(x), Some(y), Some(z)) => {
                        planar = false;
                        [x, y, z]
                    }
                    _ => [f64::NAN; 3],
                };
                if let Some(id) = scixml::attr(attrs, "id") {
                    ids.insert(id, mol.atoms.len());
                }
                mol.atoms.push(Atom {
                    el: symbol(&scixml::attr(attrs, "elementType").unwrap_or_default()),
                    p,
                    charge: n("formalCharge").unwrap_or(0.0).clamp(-15.0, 15.0) as i32,
                    valence: None,
                });
            }
            // The array form: one attribute holds every atom's value.
            Ev::Open { name: "atomArray", attrs, .. } if scixml::attr(attrs, "elementType").is_some() => {
                let list = |k: &str| scixml::attr(attrs, k).unwrap_or_default();
                let nums =
                    |k: &str| -> Vec<f64> { list(k).split_whitespace().filter_map(|v| v.parse().ok()).collect() };
                let (els, id_list) = (list("elementType"), list("atomID"));
                let (x2, y2, x3, y3, z3) = (nums("x2"), nums("y2"), nums("x3"), nums("y3"), nums("z3"));
                planar &= !x2.is_empty();
                let mut id = id_list.split_whitespace();
                for (i, el) in els.split_whitespace().enumerate() {
                    let at = |v: &[f64]| v.get(i).copied();
                    let p = match (at(&x2), at(&y2)) {
                        (Some(x), Some(y)) => [x, y, 0.0],
                        _ => [at(&x3).unwrap_or(f64::NAN), at(&y3).unwrap_or(f64::NAN), at(&z3).unwrap_or(f64::NAN)],
                    };
                    if let Some(id) = id.next() {
                        ids.insert(id.to_string(), mol.atoms.len());
                    }
                    mol.atoms.push(Atom { el: symbol(el), p, ..Atom::default() });
                }
            }
            Ev::Open { name: "bond", attrs, .. } => {
                let refs = scixml::attr(attrs, "atomRefs2").unwrap_or_default();
                let mut r = refs.split_whitespace().map(|id| ids.get(id).copied());
                if let (Some(Some(a)), Some(Some(b))) = (r.next(), r.next())
                    && a != b
                {
                    mol.bonds.push(Bond { a, b, order: order_of(scixml::attr(attrs, "order")), stereo: 0 });
                }
            }
            Ev::Open { name: "bondArray", attrs, .. } if scixml::attr(attrs, "atomRef1").is_some() => {
                let list = |k: &str| scixml::attr(attrs, k).unwrap_or_default();
                let (a, b, o) = (list("atomRef1"), list("atomRef2"), list("order"));
                let mut o = o.split_whitespace();
                for (a, b) in a.split_whitespace().zip(b.split_whitespace()) {
                    let order = order_of(o.next().map(str::to_string));
                    if let (Some(a), Some(b)) = (ids.get(a), ids.get(b))
                        && a != b
                    {
                        mol.bonds.push(Bond { a: *a, b: *b, order, stereo: 0 });
                    }
                }
            }
            _ => {}
        }
    }
    if molecules > 1 {
        doc = doc
            .meta("molecules", molecules.to_string())
            .note(format!("the first of its {molecules} molecules is drawn"));
    }
    // Atoms with no position cannot be drawn: none of them is.
    if mol.atoms.iter().any(|a| a.p[0].is_nan()) {
        for a in &mut mol.atoms {
            a.p = [0.0; 3];
        }
    }
    if !planar {
        doc = doc.meta("coordinates", "3D, projected onto the molecule's plane");
    }
    show(doc, &mol)
}

// ---- PQR and GROMACS ----

fn pqr(mut doc: Doc, text: &str) -> Doc {
    let mut rows = Vec::new();
    let (mut total, mut charge) = (0usize, 0.0f64);
    let mut residues = std::collections::BTreeSet::new();
    for l in text.lines().filter(|l| l.starts_with("ATOM") || l.starts_with("HETATM")) {
        let t: Vec<&str> = l.split_whitespace().collect();
        // Read from the end: x y z charge radius close every record,
        // whether or not it names a chain.
        if t.len() < 10 || t[t.len() - 5..].iter().any(|v| v.parse::<f64>().is_err()) {
            continue;
        }
        let n = t.len();
        let (chain, seq) = if n >= 11 { (t[4], t[5]) } else { ("", t[4]) };
        total += 1;
        charge += t[n - 2].parse::<f64>().unwrap_or(0.0);
        residues.insert((chain.to_string(), seq.to_string()));
        if rows.len() < crate::schema::ROW_CAP {
            let mut row: Vec<String> = [t[1], t[2], t[3], chain, seq].iter().map(|s| s.to_string()).collect();
            row.extend(t[n - 5..].iter().map(|s| s.to_string()));
            rows.push(row);
        }
    }
    doc = doc
        .meta("atoms", total.to_string())
        .meta("residues", residues.len().to_string())
        .meta("total charge", format!("{} e", num((charge * 1000.0).round() / 1000.0)));
    table(
        doc,
        &["#", "atom", "residue", "chain", "residue #", "x (Å)", "y (Å)", "z (Å)", "charge (e)", "radius (Å)"],
        rows,
        total,
        "atoms",
    )
}

fn gro(mut doc: Doc, text: &str) -> Doc {
    let mut lines = text.lines();
    let title = lines.next().unwrap_or("").trim().to_string();
    let Some(n) = lines.next().and_then(|l| l.trim().parse::<usize>().ok()) else {
        return doc.note("its second line is not an atom count").body(Body::None);
    };
    let mut rows = Vec::new();
    let mut kinds: BTreeMap<String, (usize, std::collections::BTreeSet<String>)> = BTreeMap::new();
    let mut read = 0usize;
    for l in lines.by_ref().take(n) {
        // Fixed columns: residue number and name, atom name and number,
        // then the position in nanometres.
        let (Some(res), Some(name), Some(atom), Some(no)) = (l.get(0..5), l.get(5..10), l.get(10..15), l.get(15..20))
        else {
            break;
        };
        let xyz: Vec<f64> = l[20..].split_whitespace().take(3).filter_map(|v| v.parse().ok()).collect();
        if xyz.len() < 3 {
            break;
        }
        read += 1;
        let kind = kinds.entry(name.trim().to_string()).or_default();
        kind.0 += 1;
        kind.1.insert(res.trim().to_string());
        if rows.len() < crate::schema::ROW_CAP {
            let mut row: Vec<String> = [res, name, atom, no].iter().map(|s| s.trim().to_string()).collect();
            row.extend(xyz.iter().map(|v| num(*v)));
            rows.push(row);
        }
    }
    if !title.is_empty() {
        doc = doc.meta("title", title);
    }
    doc = doc.meta("atoms", n.to_string());
    if read < n {
        doc = doc.note(format!("it says {n} atoms and holds {read}"));
    }
    let mut by_count: Vec<(&String, &(usize, std::collections::BTreeSet<String>))> = kinds.iter().collect();
    by_count.sort_by_key(|k| std::cmp::Reverse(k.1.0));
    let said: Vec<String> = by_count.iter().take(12).map(|(k, (atoms, _))| format!("{k} ({atoms} atoms)")).collect();
    if !said.is_empty() {
        doc = doc.meta("residues", format!("{} kinds: {}", kinds.len(), said.join(", ")));
    }
    if let Some(b) = lines.next() {
        let v: Vec<f64> = b.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        if v.len() >= 3 {
            doc = doc.meta("box", format!("{} × {} × {} nm", num(v[0]), num(v[1]), num(v[2])));
        }
    }
    if lines.any(|l| !l.trim().is_empty()) {
        doc = doc.note("more frames follow: the first is shown");
    }
    table(doc, &["residue #", "residue", "atom", "#", "x (nm)", "y (nm)", "z (nm)"], rows, read, "atoms")
}

// ---- SMILES and InChI ----

/// Whether `s` reads as a SMILES string, and how many heavy atoms it
/// names. An aromatic (lowercase) atom needs a ring to be in: `cocoon`
/// is a word.
pub(crate) fn smiles_atoms(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let (mut atoms, mut depth, mut aromatic, mut digits, mut i) = (0usize, 0usize, false, false, 0usize);
    while i < b.len() {
        match b[i] {
            b'[' => {
                let end = i + b[i..].iter().position(|c| *c == b']')?;
                let inner = &s[i + 1..end];
                let sym = inner.trim_start_matches(|c: char| c.is_ascii_digit());
                if !sym.starts_with(|c: char| c.is_ascii_alphabetic() || c == '*') {
                    return None;
                }
                atoms += usize::from(
                    !sym.starts_with('H') || sym.starts_with("Hg") || sym.starts_with("Ho") || sym.starts_with("Hf"),
                );
                i = end;
            }
            b'C' | b'B' => {
                i += usize::from(matches!((b[i], b.get(i + 1)), (b'C', Some(b'l')) | (b'B', Some(b'r'))));
                atoms += 1;
            }
            b'N' | b'O' | b'P' | b'S' | b'F' | b'I' | b'*' => atoms += 1,
            b'c' | b'n' | b'o' | b'p' | b's' | b'b' => {
                atoms += 1;
                aromatic = true;
            }
            b'(' => depth += 1,
            b')' => depth = depth.checked_sub(1)?,
            b'0'..=b'9' | b'%' => digits = true,
            b'-' | b'=' | b'#' | b'$' | b':' | b'/' | b'\\' | b'.' | b'@' | b'+' => {}
            _ => return None,
        }
        i += 1;
    }
    (atoms > 0 && depth == 0 && (!aromatic || digits)).then_some(atoms)
}

fn smiles(doc: Doc, text: &str) -> Doc {
    let (mut rows, mut total, mut skipped) = (Vec::new(), 0usize, 0usize);
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (s, name) = l.split_once(|c: char| c.is_whitespace()).unwrap_or((l, ""));
        let Some(atoms) = smiles_atoms(s) else {
            // A header line, or a line that is no SMILES.
            skipped += 1;
            continue;
        };
        total += 1;
        if rows.len() < crate::schema::ROW_CAP {
            rows.push(vec![total.to_string(), s.to_string(), name.trim().to_string(), atoms.to_string()]);
        }
    }
    let mut doc = doc.meta("molecules", total.to_string());
    if skipped > 0 {
        doc = doc.note(format!("{skipped} lines are no SMILES and are left out"));
    }
    table(doc, &["#", "SMILES", "name", "heavy atoms"], rows, total, "molecules")
}

fn inchi(doc: Doc, text: &str) -> Doc {
    let (mut rows, mut total, mut standard) = (Vec::new(), 0usize, 0usize);
    let mut keys = 0usize;
    for l in text.lines().map(str::trim) {
        if let Some(key) = l.strip_prefix("InChIKey=") {
            // A key belongs to the identifier before it.
            keys += 1;
            if let Some(row) = rows.last_mut().filter(|r: &&mut Vec<String>| r[3].is_empty()) {
                row[3] = key.split_whitespace().next().unwrap_or("").to_string();
            }
            continue;
        }
        let Some(rest) = l.strip_prefix("InChI=") else { continue };
        let (id, name) = rest.split_once(|c: char| c.is_whitespace()).unwrap_or((rest, ""));
        let mut layers = id.split('/');
        let version = layers.next().unwrap_or("");
        let formula = layers
            .next()
            .filter(|f| f.starts_with(|c: char| c.is_ascii_uppercase() || c.is_ascii_digit()))
            .unwrap_or("");
        total += 1;
        standard += usize::from(version.ends_with('S'));
        if rows.len() < crate::schema::ROW_CAP {
            rows.push(vec![
                total.to_string(),
                formula.to_string(),
                format!("InChI={id}"),
                String::new(),
                name.trim().to_string(),
            ]);
        }
    }
    let mut doc = doc.meta("identifiers", total.to_string()).meta("standard", format!("{standard} of {total}"));
    if keys > 0 {
        doc = doc.meta("keys", keys.to_string());
    }
    table(doc, &["#", "formula", "InChI", "InChIKey", "name"], rows, total, "identifiers")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sci::lab;

    /// Caffeine as a V2000 Molfile: 14 heavy atoms, 15 bonds, hydrogens
    /// implicit (C8H10N4O2, 194.19 g/mol).
    pub(crate) const CAFFEINE: &str = "caffeine
  test

 14 15  0  0  0  0  0  0  0  0999 V2000
    1.2990    0.7500    0.0000 N   0  0
    2.5981    0.0000    0.0000 C   0  0
    2.5981   -1.5000    0.0000 N   0  0
    1.2990   -2.2500    0.0000 C   0  0
    0.0000   -1.5000    0.0000 C   0  0
    0.0000    0.0000    0.0000 C   0  0
   -1.4266    0.4635    0.0000 N   0  0
   -2.3083   -0.7500    0.0000 C   0  0
   -1.4266   -1.9635    0.0000 N   0  0
    1.2990    2.2500    0.0000 C   0  0
    3.8971    0.7500    0.0000 O   0  0
    3.8971   -2.2500    0.0000 C   0  0
    1.2990   -3.7500    0.0000 O   0  0
   -1.8901    1.8901    0.0000 C   0  0
  1  2  1  0
  2  3  1  0
  3  4  1  0
  4  5  1  0
  5  6  2  0
  6  1  1  0
  6  7  1  0
  7  8  1  0
  8  9  2  0
  9  5  1  0
  1 10  1  0
  2 11  2  0
  3 12  1  0
  4 13  2  0
  7 14  1  0
M  END
";

    const ETHANOL_XYZ: &str = "9
ethanol
C   -0.0469   0.6640   0.0000
C    1.2313  -0.1479   0.0000
O   -1.1543  -0.2144   0.0000
H   -0.0862   1.3057   0.8846
H   -0.0862   1.3057  -0.8846
H    1.2690  -0.7897   0.8860
H    1.2690  -0.7897  -0.8860
H    2.1048   0.5103   0.0000
H   -1.9505   0.3324   0.0000
";

    #[test]
    fn a_cml_of_several_molecules_draws_its_first() {
        let mol = |id: &str, el: &str| {
            format!(
                "<molecule id=\"{id}\"><atomArray><atom id=\"a1\" elementType=\"{el}\" x2=\"0\" y2=\"0\"/>\
                 <atom id=\"a2\" elementType=\"O\" x2=\"1.2\" y2=\"0\"/></atomArray>\
                 <bondArray><bond atomRefs2=\"a1 a2\" order=\"2\"/></bondArray></molecule>"
            )
        };
        let text = format!(
            "<cml xmlns=\"http://www.xml-cml.org/schema\">{}{}{}</cml>",
            mol("first", "C"),
            mol("second", "N"),
            mol("third", "S")
        );
        let doc = crate::sci::lab::open("three.cml", &text);
        assert_eq!(doc.format, "cml");
        let meta = |k| crate::sci::lab::meta(&doc, k);
        assert_eq!((meta("molecules"), meta("name"), meta("atoms"), meta("bonds")), ("3", "first", "2 (2 heavy)", "1"));
        assert!(doc.notes.iter().any(|n| n == "the first of its 3 molecules is drawn"), "{:?}", doc.notes);
    }

    #[test]
    fn a_molfile_is_drawn_with_its_formula_and_weight() {
        let doc = lab::open("caffeine.mol", CAFFEINE);
        assert_eq!(doc.format, "mol");
        assert_eq!(lab::meta(&doc, "formula"), "C8H10N4O2");
        assert_eq!(lab::meta(&doc, "molecular weight"), "194.194 g/mol");
        assert_eq!(lab::meta(&doc, "atoms"), "14 (14 heavy)");
        assert_eq!(lab::meta(&doc, "name"), "caffeine");
        let svg = lab::svg(&doc);
        // 15 bonds: 11 single lines, 4 double ones of two lines each.
        assert_eq!(svg.matches("<line").count(), 19, "{svg}");
        // Six hetero atoms are labelled, the eight carbons are not.
        assert_eq!(svg.matches("<text").count(), 6);
        assert!(svg.contains(">N<") && svg.contains(">O<") && !svg.contains(">C<"));
        // The content decides, whatever the name says.
        assert_eq!(lab::id("caffeine.txt", CAFFEINE), "mol");
        assert_eq!(lab::id("caffeine", CAFFEINE), "mol");
    }

    #[test]
    fn charges_and_implicit_hydrogens_follow_valence() {
        // Glycine zwitterion: H3N+ - CH2 - C(=O) - O-.
        let mol = "\n\n\n  5  4  0  0  0  0  0  0  0  0999 V2000
    0.0000    0.0000    0.0000 N   0  3
    1.3000    0.7500    0.0000 C   0  0
    2.6000    0.0000    0.0000 C   0  0
    2.6000   -1.5000    0.0000 O   0  0
    3.9000    0.7500    0.0000 O   0  5
  1  2  1  0
  2  3  1  0
  3  4  2  0
  3  5  1  0
M  END
";
        let lines: Vec<&str> = mol.lines().collect();
        let m = molblock(&lines).unwrap();
        assert_eq!(m.implicit_h(), [3, 2, 0, 0, 0]);
        assert_eq!(m.formula().0, "C2H5NO2");
        let doc = lab::open("glycine.mol", mol);
        let svg = lab::svg(&doc);
        assert!(svg.contains("+</tspan>") && svg.contains("−</tspan>"), "{svg}");
        // `M  CHG` overrides the atom block.
        let m =
            molblock(&mol.replace("M  END", "M  CHG  2   1   0   5  -2\nM  END").lines().collect::<Vec<_>>()).unwrap();
        assert_eq!((m.atoms[0].charge, m.atoms[4].charge), (0, -2));
    }

    #[test]
    fn a_v3000_molfile_reads() {
        let mol = "water\n\n\n  0  0  0     0  0            999 V3000
M  V30 BEGIN CTAB
M  V30 COUNTS 3 2 0 0 0
M  V30 BEGIN ATOM
M  V30 1 O 0 0 0 0
M  V30 2 H 0.76 0.59 0 0
M  V30 3 H -0.76 0.59 0 0
M  V30 END ATOM
M  V30 BEGIN BOND
M  V30 1 1 1 2
M  V30 2 1 1 3
M  V30 END BOND
M  V30 END CTAB
M  END
";
        let doc = lab::open("water.mol", mol);
        assert_eq!(lab::meta(&doc, "formula"), "H2O");
        assert_eq!(lab::meta(&doc, "molecular weight"), "18.015 g/mol");
        // The hydrogens fold into the oxygen's label.
        let svg = lab::svg(&doc);
        assert_eq!(svg.matches("<line").count(), 0);
        assert!(svg.contains(">H<") && svg.contains(">2</tspan>") && svg.contains(">O<"), "{svg}");
    }

    #[test]
    fn an_sdf_of_one_is_drawn_and_of_many_is_a_table() {
        let one = format!("{CAFFEINE}> <CAS>\n58-08-2\n\n> <MELTING.POINT>\n235\n\n$$$$\n");
        let doc = lab::open("one.sdf", &one);
        assert_eq!(doc.format, "sdf");
        assert_eq!(lab::meta(&doc, "CAS"), "58-08-2");
        assert_eq!(lab::svg(&doc).matches("<line").count(), 19);
        let water = "water\n\n\n  1  0  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 O   0  0\nM  END\n> <CAS>\n7732-18-5\n\n$$$$\n";
        let many = format!("{one}{water}");
        let doc = lab::open("many.sdf", &many);
        let (columns, rows, total) = lab::table(&doc);
        assert_eq!(columns, ["#", "name", "formula", "weight", "atoms", "bonds", "CAS", "MELTING.POINT"]);
        assert_eq!(total, 2);
        assert_eq!(rows[0][1..], ["caffeine", "C8H10N4O2", "194.19", "14", "15", "58-08-2", "235"]);
        assert_eq!(rows[1][1..], ["water", "H2O", "18.02", "1", "0", "7732-18-5", ""]);
        assert_eq!(lab::id("many.dat", &many), "sdf");
    }

    #[test]
    fn an_xyz_is_drawn_with_bonds_found_by_distance() {
        let doc = lab::open("ethanol.xyz", ETHANOL_XYZ);
        assert_eq!(doc.format, "xyz");
        assert_eq!(lab::meta(&doc, "formula"), "C2H6O");
        assert_eq!(lab::meta(&doc, "molecular weight"), "46.069 g/mol");
        assert_eq!(lab::meta(&doc, "bonds"), "8");
        assert_eq!(lab::meta(&doc, "name"), "ethanol");
        // Hydrogens are folded away: C-C and C-O remain, and an OH label.
        let svg = lab::svg(&doc);
        assert_eq!(svg.matches("<line").count(), 2, "{svg}");
        assert!(svg.contains(">O<") && svg.contains(">H<"));
        assert!(doc.notes.iter().any(|n| n.contains("inferred")));
        assert_eq!(lab::id("ethanol", ETHANOL_XYZ), "xyz");
        // Two frames.
        let doc = lab::open("two.xyz", format!("{ETHANOL_XYZ}{ETHANOL_XYZ}"));
        assert_eq!(lab::meta(&doc, "frames"), "2");
        // Atomic numbers name elements too.
        let doc = lab::open("n.xyz", "2\nhydrogen fluoride\n9 0 0 0\n1 0.92 0 0\n");
        assert_eq!(lab::meta(&doc, "formula"), "FH");
    }

    #[test]
    fn a_mol2_reads_its_atoms_and_aromatic_bonds() {
        let mut s = String::from(
            "# made for a test\n@<TRIPOS>MOLECULE\nbenzene\n 12 12 1\nSMALL\nNO_CHARGES\n\n@<TRIPOS>ATOM\n",
        );
        for i in 0..6 {
            let a = f64::from(i) * std::f64::consts::PI / 3.0;
            s.push_str(&format!(
                "{} C{} {:.4} {:.4} 0.0000 C.ar 1 BNZ 0.0\n",
                i + 1,
                i + 1,
                1.39 * a.cos(),
                1.39 * a.sin()
            ));
        }
        for i in 0..6 {
            let a = f64::from(i) * std::f64::consts::PI / 3.0;
            s.push_str(&format!(
                "{} H{} {:.4} {:.4} 0.0000 H 1 BNZ 0.0\n",
                i + 7,
                i + 1,
                2.47 * a.cos(),
                2.47 * a.sin()
            ));
        }
        s.push_str("@<TRIPOS>BOND\n");
        for i in 0..6 {
            s.push_str(&format!("{} {} {} ar\n", i + 1, i + 1, (i + 1) % 6 + 1));
        }
        for i in 0..6 {
            s.push_str(&format!("{} {} {} 1\n", i + 7, i + 1, i + 7));
        }
        let doc = lab::open("benzene.mol2", &s);
        assert_eq!(doc.format, "mol2");
        assert_eq!(lab::meta(&doc, "formula"), "C6H6");
        assert_eq!(lab::meta(&doc, "kind"), "SMALL");
        // Six ring bonds, each a line and a dashed inner line; no labels.
        let svg = lab::svg(&doc);
        assert_eq!(svg.matches("<line").count(), 12, "{svg}");
        assert_eq!(svg.matches("stroke-dasharray").count(), 6);
        assert_eq!(svg.matches("<text").count(), 0);
        assert_eq!(lab::id("benzene.txt", &s), "mol2");
    }

    #[test]
    fn a_cml_reads_both_its_forms() {
        let cml = "<?xml version=\"1.0\"?><cml xmlns=\"http://www.xml-cml.org/schema\"><molecule id=\"m1\"><name>methanol</name>\
            <atomArray><atom id=\"a1\" elementType=\"C\" x2=\"0\" y2=\"0\"/><atom id=\"a2\" elementType=\"O\" x2=\"1.4\" y2=\"0.5\"/></atomArray>\
            <bondArray><bond atomRefs2=\"a1 a2\" order=\"S\"/></bondArray></molecule></cml>";
        let doc = lab::open("methanol.cml", cml);
        assert_eq!(doc.format, "cml");
        assert_eq!(lab::meta(&doc, "formula"), "CH4O");
        assert_eq!(lab::meta(&doc, "name"), "methanol");
        assert_eq!(lab::svg(&doc).matches("<line").count(), 1);
        assert_eq!(lab::id("methanol.xml", cml), "cml");
        let arrays = "<molecule xmlns=\"http://www.xml-cml.org/schema\" title=\"carbon dioxide\">\
            <atomArray atomID=\"a1 a2 a3\" elementType=\"O C O\" x3=\"-1.16 0 1.16\" y3=\"0 0 0\" z3=\"0 0 0\"/>\
            <bondArray atomRef1=\"a1 a2\" atomRef2=\"a2 a3\" order=\"2 2\"/></molecule>";
        let doc = lab::open("co2.cml", arrays);
        assert_eq!(lab::meta(&doc, "formula"), "CO2");
        assert_eq!(lab::svg(&doc).matches("<line").count(), 4);
    }

    #[test]
    fn smiles_are_told_from_words_and_subtitles() {
        let list = "CN1C=NC2=C1C(=O)N(C(=O)N2C)C caffeine\nCCO ethanol\nc1ccccc1 benzene\n[Na+].[Cl-] salt\n";
        let doc = lab::open("list.smi", list);
        assert_eq!(doc.format, "smiles");
        let (columns, rows, total) = lab::table(&doc);
        assert_eq!((columns.len(), total), (4, 4));
        assert_eq!(rows[0][1..], ["CN1C=NC2=C1C(=O)N(C(=O)N2C)C", "caffeine", "14"]);
        assert_eq!(rows[3][1..], ["[Na+].[Cl-]", "salt", "2"]);
        // Tab-separated names are a table to the core: still SMILES.
        assert_eq!(lab::id("list.smiles", list.replace(' ', "\t")), "smiles");
        assert_eq!(lab::id("list", list), "smiles");
        for (name, not) in [
            ("a.smi", "<SAMI>\n<BODY>\n<SYNC Start=0><P>Hello\n</BODY>\n</SAMI>\n"),
            ("words.txt", "cocoon\nnoon\nboss\ncops\n"),
            ("words", "hello\nworld\nthese are words\n"),
            ("caps.txt", "NO\nSOS\nCNN\n"),
        ] {
            assert_ne!(lab::id(name, not), "smiles", "{name}");
        }
        assert_eq!(smiles_atoms("C(C"), None);
        assert_eq!(smiles_atoms("[2H]O[2H]"), Some(1));
        assert_eq!(smiles_atoms("ClCBr"), Some(3));
    }

    #[test]
    fn inchi_lists_say_their_formulas() {
        let s = "InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3 ethanol\nInChIKey=LFQSCWFLJHTTHZ-UHFFFAOYSA-N\nInChI=1/H2O/h1H2\n";
        let doc = lab::open("ids.inchi", s);
        assert_eq!(doc.format, "inchi");
        let (_, rows, total) = lab::table(&doc);
        assert_eq!(total, 2);
        assert_eq!(
            rows[0][1..],
            ["C2H6O", "InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3", "LFQSCWFLJHTTHZ-UHFFFAOYSA-N", "ethanol"]
        );
        assert_eq!(rows[1][1], "H2O");
        assert_eq!(lab::meta(&doc, "standard"), "1 of 2");
        assert_eq!(lab::id("ids.txt", s), "inchi");
    }

    #[test]
    fn pqr_and_gro_are_tables_of_atoms() {
        let pqr = "REMARK   1 PQR file\nATOM      1  N   ALA A   1      -0.677  -1.230  -0.491 -0.3000 1.8240\n\
                   ATOM      2  CA  ALA A   1      -0.001   0.064  -0.491  0.1000 1.9080\nHETATM    3  O   HOH     2       2.000   2.000   2.000 -0.8340 1.6612\nEND\n";
        let doc = lab::open("ala.pqr", pqr);
        assert_eq!(doc.format, "pqr");
        let (columns, rows, total) = lab::table(&doc);
        assert_eq!((columns.len(), total), (10, 3));
        assert_eq!(rows[0], ["1", "N", "ALA", "A", "1", "-0.677", "-1.230", "-0.491", "-0.3000", "1.8240"]);
        assert_eq!(rows[2][3..5], ["", "2"]);
        assert_eq!(lab::meta(&doc, "total charge"), "-1.034 e");
        assert_eq!(lab::meta(&doc, "residues"), "2");

        let gro = "Water in a box\n    3\n    1SOL     OW    1   0.126   1.624   1.679\n    1SOL    HW1    2   0.190   1.661   1.747\n    1SOL    HW2    3   0.177   1.568   1.613\n   1.86206   1.86206   1.86206\n";
        let doc = lab::open("water.gro", gro);
        assert_eq!(doc.format, "gro");
        let (_, rows, total) = lab::table(&doc);
        assert_eq!(total, 3);
        assert_eq!(rows[1], ["1", "SOL", "HW1", "2", "0.19", "1.661", "1.747"]);
        assert_eq!(lab::meta(&doc, "box"), "1.86206 × 1.86206 × 1.86206 nm");
        assert_eq!(lab::meta(&doc, "residues"), "1 kinds: SOL (3 atoms)");
        assert_eq!(lab::meta(&doc, "title"), "Water in a box");
    }

    #[test]
    fn a_big_or_flat_molecule_is_a_table() {
        let mut xyz = format!("{}\nchain\n", DRAW_CAP + 1);
        for i in 0..=DRAW_CAP {
            xyz.push_str(&format!("C {} 0 0\n", i as f64 * 1.5));
        }
        let doc = lab::open("chain.xyz", &xyz);
        let (_, rows, total) = lab::table(&doc);
        assert_eq!((rows.len(), total), (DRAW_CAP + 1, DRAW_CAP + 1));
        assert!(doc.notes.iter().any(|n| n.contains("too many to draw")));
        // No coordinates: every atom at the origin.
        let flat = CAFFEINE
            .lines()
            .map(|l| {
                if l.len() > 30 && l.contains('.') {
                    format!("    0.0000    0.0000    0.0000{}", &l[30..])
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let doc = lab::open("flat.mol", &flat);
        assert!(doc.notes.iter().any(|n| n.contains("no coordinates")), "{:?}", doc.notes);
        assert_eq!(lab::table(&doc).2, 14);
    }

    #[test]
    fn broken_files_do_not_panic() {
        for cut in [0, 10, 60, 200, 400, 700] {
            let part = &CAFFEINE[..cut.min(CAFFEINE.len())];
            for id in IDS {
                let f = crate::scratch::file("x.bin", part);
                _ = crate::sci::read(&f, Some(id)).unwrap();
            }
        }
        for junk in [
            "999999999999999999999\n\nC 0 0 0\n",
            "3\n\nC 1e999 nan inf\nC 0 0 0\nXx 0 0 0\n",
            "\n\n\n999999  V2000\n",
            "\n\n\n  2  1  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 C   0  0\n    0.0000    0.0000    0.0000 C   0  0\n  1  9  1\n  0  0  9\n",
            "@<TRIPOS>ATOM\n1 X 0 0 0 Du\n@<TRIPOS>BOND\n1 1 1 1\n1 5 6 ar\n",
            "<cml><atomArray elementType=\"C C\" x2=\"1\"/><bond atomRefs2=\"zz\"/><bond/></cml>",
            "InChI=\nInChIKey=\n",
            "t\n5\nshort\n",
            "ATOM 1 2 3 4 5 6 7 8 9 10 11 12\n",
        ] {
            for id in IDS {
                let f = crate::scratch::file("x.bin", junk);
                _ = crate::sci::read(&f, Some(id)).unwrap();
            }
        }
    }
}
