//! More chemistry drawn: MDL reactions (`.rxn`) as reactants, an
//! arrow and products; ChemDraw XML and Indigo KET sketches as the
//! page they are; Maestro structures as their first molecule.

use crate::chem::{Atom, Bond, Mol, molblock, show, symbol};
use crate::chem_draw;
use crate::plot::esc;
use crate::schema::{Body, Doc};
use crate::sci::Src;
use crate::scixml::{self, Ev};
use std::collections::BTreeMap;

/// The formats this module reads.
pub(crate) const IDS: &[&str] = &["rxn", "cdxml", "ket", "mae"];

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    let text = src.text();
    match id {
        "rxn" => rxn(doc, &text),
        "cdxml" => cdxml(doc, &text),
        "ket" => ket(doc, &text),
        _ => mae(doc, &text),
    }
}

/// The element of atomic number `z`.
fn element_of(z: usize) -> String {
    const SYMBOLS: &str = "H He Li Be B C N O F Ne Na Mg Al Si P S Cl Ar K Ca Sc Ti V Cr Mn Fe Co Ni Cu Zn Ga Ge As Se Br Kr Rb Sr Y Zr \
                           Nb Mo Tc Ru Rh Pd Ag Cd In Sn Sb Te I Xe Cs Ba La Ce Pr Nd Pm Sm Eu Gd Tb Dy Ho Er Tm Yb Lu Hf Ta W Re Os \
                           Ir Pt Au Hg Tl Pb Bi Po At Rn Fr Ra Ac Th Pa U";
    z.checked_sub(1).and_then(|i| SYMBOLS.split_whitespace().nth(i)).unwrap_or("*").to_string()
}

/// How many separate molecules a sketch's atoms and bonds make.
fn fragments(mol: &Mol) -> usize {
    let mut group: Vec<usize> = (0..mol.atoms.len()).collect();
    fn root(g: &mut [usize], mut i: usize) -> usize {
        while g[i] != i {
            g[i] = g[g[i]];
            i = g[i];
        }
        i
    }
    for b in &mol.bonds {
        if b.a < group.len() && b.b < group.len() {
            let (a, c) = (root(&mut group, b.a), root(&mut group, b.b));
            group[a] = c;
        }
    }
    (0..group.len()).filter(|i| root(&mut group, *i) == *i).count()
}

/// `doc` with a sketch of several molecules drawn as the page it is.
fn page(mut doc: Doc, mol: &Mol) -> Doc {
    let n = fragments(mol);
    if n > 1 {
        doc = doc
            .meta("molecules", n.to_string())
            .note(format!("the formula and weight are of its {n} molecules together"));
    }
    show(doc, mol)
}

// ---- MDL reaction ----

/// RXN: a header, the counts of reactants and products, then each as
/// `$MOL` and a molfile.
fn rxn(mut doc: Doc, text: &str) -> Doc {
    let lines: Vec<&str> = text.lines().collect();
    let v3000 = lines.first().is_some_and(|l| l.contains("V3000"));
    if let Some(name) = lines.get(1).map(|l| l.trim()).filter(|n| !n.is_empty()) {
        doc = doc.meta("name", name);
    }
    // The molfiles, each from its `$MOL` to the next.
    let starts: Vec<usize> =
        lines.iter().enumerate().filter(|(_, l)| l.trim_end() == "$MOL").map(|(i, _)| i + 1).collect();
    let mols: Vec<Mol> = starts
        .iter()
        .enumerate()
        .take(64)
        .map(|(k, s)| molblock(&lines[*s..starts.get(k + 1).map_or(lines.len(), |e| e - 1)]).unwrap_or_default())
        .collect();
    // `rrrppp`: three columns each.
    let counts = lines.iter().take(6).skip(1).rev().find_map(|l| {
        let n = |a: usize, b: usize| l.get(a..b.min(l.len()))?.trim().parse::<usize>().ok();
        n(0, 3).zip(n(3, 6)).filter(|_| l.trim().bytes().all(|c| c.is_ascii_digit() || c == b' '))
    });
    let Some((reactants, products)) = counts.filter(|(r, p)| r + p <= mols.len().max(r + p)) else {
        return doc
            .note(if v3000 {
                "it is a V3000 reaction: this reader draws V2000 ones"
            } else {
                "its counts line is not one: nothing to draw"
            })
            .body(Body::None);
    };
    let formula = |m: &Mol| {
        let (f, _) = m.formula();
        if f.is_empty() { "no structure".to_string() } else { f }
    };
    let side = |ms: &[Mol]| {
        if ms.is_empty() { "nothing".to_string() } else { ms.iter().map(formula).collect::<Vec<_>>().join(" + ") }
    };
    let reactants = reactants.min(mols.len());
    let (left, right) = mols.split_at(reactants);
    let right = &right[..products.min(right.len())];
    doc = doc
        .meta("reactants", reactants.to_string())
        .meta("products", right.len().to_string())
        .meta("reaction", format!("{} → {}", side(left), side(right)));
    doc.summary = format!("{} · {} → {}", doc.summary, side(left), side(right));
    // Each molecule's own drawing, laid in a row: + between, → in the middle.
    let cell = |m: &Mol| {
        chem_draw::draw(m).unwrap_or_else(|| {
        let label = if m.atoms.is_empty() { "no structure".to_string() } else { formula(m) };
        (
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"130\" height=\"60\"><text x=\"65\" y=\"34\" text-anchor=\"middle\" \
                 font-family=\"sans-serif\" font-size=\"13\" fill=\"#555\">{}</text></svg>",
                esc(&label)
            ),
            130,
            60,
        )
    })
    };
    let (cells_l, cells_r): (Vec<_>, Vec<_>) = (left.iter().map(cell).collect(), right.iter().map(cell).collect());
    let height = cells_l.iter().chain(&cells_r).map(|c| c.2).max().unwrap_or(60).max(60);
    let (mut out, mut x) = (String::new(), 10u32);
    let mid = height / 2;
    let row = |cells: &[(String, u32, u32)], out: &mut String, x: &mut u32| {
        for (i, (svg, w, h)) in cells.iter().enumerate() {
            if i > 0 {
                out.push_str(&format!(
                    "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"22\" fill=\"#222\">+</text>",
                    *x + 14,
                    mid + 8
                ));
                *x += 28;
            }
            // A drawing is an SVG of its own: nested where it belongs.
            out.push_str(&svg.replacen("<svg ", &format!("<svg x=\"{}\" y=\"{}\" ", *x, (height - h) / 2), 1));
            *x += w;
        }
    };
    row(&cells_l, &mut out, &mut x);
    out.push_str(&format!(
        "<path d=\"M{} {mid}H{}m-9 -6l9 6l-9 6\" fill=\"none\" stroke=\"#222\" stroke-width=\"2\" stroke-linejoin=\"round\"/>",
        x + 12,
        x + 68
    ));
    x += 80;
    row(&cells_r, &mut out, &mut x);
    let width = x + 10;
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">\
         <rect width=\"{width}\" height=\"{height}\" fill=\"#fff\"/>{out}</svg>"
    );
    doc.body(crate::plot::svg_body(&svg, width, height))
}

// ---- ChemDraw XML ----

/// CDXML: pages of fragments, each of nodes `n` at `p="x y"` and bonds
/// `b` from `B` to `E`; a node inside a node spells out an abbreviation.
fn cdxml(doc: Doc, text: &str) -> Doc {
    let mut mol = Mol { implicit: true, ..Mol::default() };
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    // How deep inside a node the reader is: what is in there is the
    // abbreviation's own structure, not the page's.
    let (mut inside, mut label_of, mut captions) = (0u32, None::<usize>, 0usize);
    for ev in scixml::events(text) {
        match ev {
            Ev::Open { name: "n", attrs, empty } => {
                if inside == 0 {
                    let p: Vec<f64> = scixml::attr(attrs, "p")
                        .unwrap_or_default()
                        .split_whitespace()
                        .filter_map(|v| v.parse().ok())
                        .collect();
                    let z = scixml::attr_num(attrs, "Element").map_or(6, |z| z as usize);
                    let kind = scixml::attr(attrs, "NodeType").unwrap_or_default();
                    if let Some(id) = scixml::attr(attrs, "id") {
                        ids.insert(id, mol.atoms.len());
                    }
                    // An abbreviation is named by its text, read below.
                    label_of = matches!(kind.as_str(), "Fragment" | "Nickname" | "Unspecified" | "GenericNickname")
                        .then_some(mol.atoms.len());
                    mol.atoms.push(Atom {
                        el: if label_of.is_some() { "*".into() } else { element_of(z) },
                        // The page's y grows downward.
                        p: [p.first().copied().unwrap_or(f64::NAN), -p.get(1).copied().unwrap_or(f64::NAN), 0.0],
                        charge: scixml::attr_num(attrs, "Charge").unwrap_or(0.0).clamp(-15.0, 15.0) as i32,
                        valence: None,
                    });
                }
                if !empty {
                    inside += 1;
                }
            }
            Ev::Close("n") => {
                inside = inside.saturating_sub(1);
                if inside == 0 {
                    label_of = None;
                }
            }
            Ev::Text(t) if inside == 1 => {
                if let Some(i) = label_of {
                    let t = scixml::unescape(t.trim());
                    if !t.is_empty() && t.len() <= 12 && mol.atoms[i].el == "*" {
                        mol.atoms[i].el = t;
                    }
                }
            }
            Ev::Open { name: "b", attrs, .. } if inside == 0 => {
                let end = |k: &str| scixml::attr(attrs, k).and_then(|id| ids.get(&id).copied());
                let (Some(a), Some(b)) = (end("B"), end("E")) else { continue };
                let order = match scixml::attr(attrs, "Order").as_deref() {
                    Some("2") => 2,
                    Some("3") => 3,
                    Some("1.5") => 4,
                    _ => 1,
                };
                let stereo = match scixml::attr(attrs, "Display").as_deref() {
                    Some("WedgeBegin") => 1,
                    Some("WedgedHashBegin") => 6,
                    _ => 0,
                };
                if a != b {
                    mol.bonds.push(Bond { a, b, order, stereo });
                }
            }
            Ev::Open { name: "t", .. } if inside == 0 => captions += 1,
            _ => {}
        }
    }
    // A node placed nowhere cannot be drawn: none of them is.
    if mol.atoms.iter().any(|a| a.p[0].is_nan() || a.p[1].is_nan()) {
        for a in &mut mol.atoms {
            a.p = [0.0; 3];
        }
    }
    let doc = if captions > 0 { doc.meta("captions", format!("{captions}, not drawn")) } else { doc };
    page(doc, &mol)
}

// ---- Indigo KET ----

/// KET: JSON whose `root.nodes` name the molecules, each with `atoms`
/// (a label and a location) and `bonds` (a type and two atoms).
fn ket(mut doc: Doc, text: &str) -> Doc {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(text) else {
        return doc.note("it is not whole JSON: nothing to draw").body(Body::None);
    };
    let mut mol = Mol { implicit: true, ..Mol::default() };
    let nodes = json["root"]["nodes"].as_array().cloned().unwrap_or_default();
    let (mut arrows, mut pluses, mut texts) = (0usize, 0usize, 0usize);
    for node in nodes.iter().take(10_000) {
        match node["type"].as_str() {
            Some("arrow") => arrows += 1,
            Some("plus") => pluses += 1,
            Some("text") => texts += 1,
            _ => {}
        }
        let Some(m) = node["$ref"].as_str().map(|r| &json[r]).filter(|m| m["type"] == "molecule") else { continue };
        let base = mol.atoms.len();
        for a in m["atoms"].as_array().into_iter().flatten().take(1_000_000) {
            let at = |i: usize| a["location"][i].as_f64().unwrap_or(f64::NAN);
            mol.atoms.push(Atom {
                el: symbol(a["label"].as_str().unwrap_or("*")),
                p: [at(0), at(1), 0.0],
                charge: a["charge"].as_i64().unwrap_or(0).clamp(-15, 15) as i32,
                valence: None,
            });
        }
        let count = mol.atoms.len() - base;
        for b in m["bonds"].as_array().into_iter().flatten().take(1_000_000) {
            let end = |i: usize| b["atoms"][i].as_u64().map(|v| v as usize).filter(|v| *v < count);
            let (Some(x), Some(y)) = (end(0), end(1)) else { continue };
            let order = match b["type"].as_u64() {
                Some(2) => 2,
                Some(3) => 3,
                Some(4) => 4,
                _ => 1,
            };
            let stereo = match b["stereo"].as_u64() {
                Some(1) => 1,
                Some(6) => 6,
                _ => 0,
            };
            if x != y {
                mol.bonds.push(Bond { a: base + x, b: base + y, order, stereo });
            }
        }
    }
    if mol.atoms.iter().any(|a| a.p[0].is_nan() || a.p[1].is_nan()) {
        for a in &mut mol.atoms {
            a.p = [0.0; 3];
        }
    }
    if arrows > 0 {
        doc = doc.meta(
            "reaction",
            format!(
                "{arrows} arrow{}, {pluses} plus signs: drawn as its molecules, where the sketch put them",
                if arrows == 1 { "" } else { "s" }
            ),
        );
    }
    if texts > 0 {
        doc = doc.meta("captions", format!("{texts}, not drawn"));
    }
    page(doc, &mol)
}

// ---- Maestro ----

/// The tokens of a Maestro file: words, and strings in double quotes.
fn mae_tokens(text: &str) -> Vec<&str> {
    let (mut out, mut rest) = (Vec::new(), text);
    while out.len() < 50_000_000 {
        rest = rest.trim_start();
        let Some(first) = rest.chars().next() else { break };
        let end = match first {
            '"' => rest[1..].find('"').map_or(rest.len(), |e| e + 2),
            '#' => {
                // A comment runs to the next `#` on its line.
                rest = rest[1..].split_once(['#', '\n']).map_or("", |(_, r)| r);
                continue;
            }
            _ => rest.find(char::is_whitespace).unwrap_or(rest.len()),
        };
        out.push(&rest[..end]);
        rest = &rest[end..];
    }
    out
}

/// Maestro: blocks in braces; a structure `f_m_ct` holds an `m_atom[n]`
/// and an `m_bond[n]` table — field names, `:::`, rows, `:::`.
fn mae(mut doc: Doc, text: &str) -> Doc {
    let t = mae_tokens(text);
    let structures = t.iter().filter(|w| **w == "f_m_ct").count();
    let Some(start) = t.iter().position(|w| *w == "f_m_ct") else {
        return doc.note("it holds no structure").body(Body::None);
    };
    let end = t[start + 1..].iter().position(|w| *w == "f_m_ct").map_or(t.len(), |e| start + 1 + e);
    let ct = &t[start..end];
    // The structure's own properties: names, `:::`, values.
    if let Some(sep) = ct.iter().position(|w| *w == ":::") {
        let names = &ct[2.min(sep)..sep];
        if let Some(i) = names.iter().position(|n| *n == "s_m_title")
            && let Some(title) = ct.get(sep + 1 + i).map(|v| v.trim_matches('"')).filter(|v| !v.is_empty())
        {
            doc = doc.meta("title", title);
        }
    }
    // A table `name[n] { fields ::: rows ::: }` as its rows by field.
    let rows_of = |name: &str| -> Vec<BTreeMap<&str, &str>> {
        let Some(at) = ct.iter().position(|w| w.starts_with(name) && w[name.len()..].starts_with('[')) else {
            return Vec::new();
        };
        let n: usize = ct[at][name.len() + 1..].trim_end_matches(']').parse().unwrap_or(0);
        let body = &ct[(at + 2).min(ct.len())..];
        let Some(sep) = body.iter().position(|w| *w == ":::") else { return Vec::new() };
        let fields = &body[..sep];
        // A row is its index, then one value a field.
        body[sep + 1..]
            .chunks(fields.len() + 1)
            .take(n.min(5_000_000))
            .filter(|r| r.len() == fields.len() + 1)
            .map(|r| fields.iter().copied().zip(r[1..].iter().copied()).collect())
            .collect()
    };
    let mut mol = Mol::default();
    for a in rows_of("m_atom") {
        let num = |k: &str| a.get(k).and_then(|v| v.parse::<f64>().ok());
        mol.atoms.push(Atom {
            el: element_of(num("i_m_atomic_number").unwrap_or(0.0) as usize),
            p: [
                num("r_m_x_coord").unwrap_or(f64::NAN),
                num("r_m_y_coord").unwrap_or(f64::NAN),
                num("r_m_z_coord").unwrap_or(0.0),
            ],
            charge: num("i_m_formal_charge").unwrap_or(0.0).clamp(-15.0, 15.0) as i32,
            valence: None,
        });
    }
    for b in rows_of("m_bond") {
        let n = |k: &str| b.get(k).and_then(|v| v.parse::<usize>().ok());
        if let (Some(from), Some(to)) = (n("i_m_from"), n("i_m_to"))
            && from != to
            && (1..=mol.atoms.len()).contains(&from)
            && (1..=mol.atoms.len()).contains(&to)
        {
            mol.bonds.push(Bond {
                a: from - 1,
                b: to - 1,
                order: n("i_m_order").unwrap_or(1).clamp(1, 3) as u8,
                stereo: 0,
            });
        }
    }
    if structures > 1 {
        doc = doc
            .meta("structures", structures.to_string())
            .note(format!("the first of its {structures} structures is drawn"));
    }
    if mol.atoms.iter().any(|a| a.p[0].is_nan() || a.p[1].is_nan()) {
        for a in &mut mol.atoms {
            a.p = [0.0; 3];
        }
    }
    show(doc, &mol)
}

#[cfg(test)]
mod tests {
    use crate::schema::Body;
    use crate::sci::lab::{id, meta, open, svg};

    /// A V2000 molfile of `atoms` in a row, bonded in a chain.
    fn molfile(atoms: &[&str]) -> String {
        let mut s = format!("\n  test\n\n{:>3}{:>3}  0  0  0  0  0  0  0  0999 V2000\n", atoms.len(), atoms.len() - 1);
        for (i, a) in atoms.iter().enumerate() {
            s.push_str(&format!(
                "{:>10.4}{:>10.4}{:>10.4} {a:<3} 0  0  0  0  0  0  0  0  0  0  0  0\n",
                i as f64 * 1.3,
                0.0,
                0.0
            ));
        }
        for i in 1..atoms.len() {
            s.push_str(&format!("{:>3}{:>3}  1  0\n", i, i + 1));
        }
        s + "M  END\n"
    }

    #[test]
    fn a_reaction_is_drawn_from_reactants_to_products() {
        let text = format!(
            "$RXN\nesterification\n      test\n\n  2  1\n$MOL\n{}$MOL\n{}$MOL\n{}",
            molfile(&["C", "O"]),
            molfile(&["C", "C", "O"]),
            molfile(&["C", "O", "C", "C"])
        );
        let doc = open("ester.rxn", &text);
        assert_eq!(doc.format, "rxn");
        assert_eq!((meta(&doc, "name"), meta(&doc, "reactants"), meta(&doc, "products")), ("esterification", "2", "1"));
        assert_eq!(meta(&doc, "reaction"), "CH4O + C2H6O → C3H8O");
        let svg = svg(&doc);
        assert_eq!(svg.matches("<svg ").count(), 4, "the page and three molecules");
        assert_eq!(svg.matches(">+<").count(), 1);
        assert!(svg.contains("l9 6l-9 6"), "an arrow");
        assert_eq!(id("ester.txt", &text), "rxn");
        // No product at all is still a reaction.
        let none = format!("$RXN\n\n\n\n  1  0\n$MOL\n{}", molfile(&["C", "O"]));
        assert_eq!(meta(&open("none.rxn", &none), "reaction"), "CH4O → nothing");
        assert!(matches!(open("bad.rxn", "$RXN\n\n\n\nnope\n").body, Body::None));
    }

    #[test]
    fn chemdraw_and_ket_sketches_are_drawn_as_their_page() {
        let cdxml = "<?xml version=\"1.0\"?><CDXML><page><fragment>\
            <n id=\"1\" p=\"10 10\"/><n id=\"2\" p=\"24 18\" Element=\"8\"/>\
            <n id=\"3\" p=\"40 10\" NodeType=\"Nickname\"><fragment><n id=\"9\" p=\"0 0\"/></fragment><t p=\"40 10\"><s>Ph</s></t></n>\
            <b B=\"1\" E=\"2\" Order=\"2\"/><b B=\"2\" E=\"3\"/></fragment>\
            <fragment><n id=\"5\" p=\"80 10\" Element=\"7\"/></fragment><t p=\"5 50\"><s>a caption</s></t></page></CDXML>";
        let doc = open("sketch.cdxml", cdxml);
        assert_eq!(doc.format, "cdxml");
        assert_eq!(
            (meta(&doc, "atoms"), meta(&doc, "bonds"), meta(&doc, "molecules"), meta(&doc, "captions")),
            ("4 (4 heavy)", "2", "2", "1, not drawn")
        );
        assert!(svg(&doc).contains("Ph"), "the abbreviation is its label");
        let ket = r#"{"root":{"nodes":[{"$ref":"mol0"},{"type":"arrow","data":{}},{"$ref":"mol1"}]},
            "mol0":{"type":"molecule","atoms":[{"label":"C","location":[0,0,0]},{"label":"O","location":[1.2,0,0]}],"bonds":[{"type":2,"atoms":[0,1]}]},
            "mol1":{"type":"molecule","atoms":[{"label":"N","location":[5,0,0],"charge":1}]}}"#;
        let doc = open("sketch.ket", ket);
        assert_eq!(doc.format, "ket");
        assert_eq!((meta(&doc, "atoms"), meta(&doc, "bonds"), meta(&doc, "molecules")), ("3 (3 heavy)", "1", "2"));
        assert!(meta(&doc, "reaction").starts_with("1 arrow"));
        assert!(matches!(open("bad.ket", "{\"root\":").body, Body::None));
    }

    #[test]
    fn a_maestro_file_draws_its_first_structure() {
        let mae = "{\n s_m_m2io_version\n :::\n 2.0.0\n}\n\nf_m_ct {\n s_m_title\n :::\n \"formic acid\"\n m_atom[3] {\n  # First column is atom index #\n  i_m_mmod_type\n  r_m_x_coord\n  r_m_y_coord\n  r_m_z_coord\n  i_m_atomic_number\n  s_m_pdb_atom_name\n  :::\n\
            1 2 0.0 0.0 0.0 6 \" C1 \"\n  2 15 1.2 0.0 0.0 8 \" O1 \"\n  3 16 -0.6 1.0 0.0 8 \" O2 \"\n  :::\n }\n m_bond[2] {\n  i_m_from\n  i_m_to\n  i_m_order\n  :::\n  1 1 2 2\n  2 1 3 1\n  :::\n }\n}\n\nf_m_ct {\n s_m_title\n :::\n other\n}\n";
        let doc = open("acid.mae", mae);
        assert_eq!(doc.format, "mae");
        assert_eq!(
            (meta(&doc, "title"), meta(&doc, "atoms"), meta(&doc, "bonds"), meta(&doc, "structures")),
            ("formic acid", "3 (3 heavy)", "2", "2")
        );
        assert!(svg(&doc).contains("<line"));
        assert!(matches!(open("none.mae", "{\n s_m_m2io_version\n :::\n 2.0.0\n}\n").body, Body::None));
    }
}
