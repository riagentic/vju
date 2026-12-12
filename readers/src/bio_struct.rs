//! Macromolecular structures: PDB entries and mmCIF. What the entry
//! is (title, method, resolution, cell) is said as facts; its chains
//! are drawn as their backbone — the C-alpha trace of a protein, the
//! phosphorus trace of a nucleic acid — laid on the plane the molecule
//! spreads widest in, one colour a chain.

use crate::bio::clip;
use crate::chem_data::{Block, cif_blocks};
use crate::plot::{PALETTE, esc, num};
use crate::schema::Doc;
use crate::sci::{Src, table};

/// The most backbone positions one drawing keeps, and the most ligand
/// atoms it dots.
const TRACE_CAP: usize = 60_000;
const HET_CAP: usize = 4_000;

/// One atom site, as either format states it.
struct Site<'a> {
    hetero: bool,
    atom: &'a str,
    residue: &'a str,
    chain: &'a str,
    seq: &'a str,
    p: [f64; 3],
}

/// One chain: its backbone positions and what it is made of.
#[derive(Default)]
struct Chain {
    id: String,
    trace: Vec<[f64; 3]>,
    residues: usize,
    last_seq: String,
    nucleic: bool,
}

/// A structure as it is read: its first model's chains and ligands, and
/// the counts of everything.
#[derive(Default)]
struct Structure {
    chains: Vec<Chain>,
    ligands: Vec<[f64; 3]>,
    ligand_names: Vec<String>,
    atoms: usize,
    hetero: usize,
    waters: usize,
    kept: usize,
    /// The first atoms, for a structure with no backbone to draw.
    rows: Vec<Vec<String>>,
}

impl Structure {
    fn add(&mut self, s: &Site) {
        self.atoms += 1;
        if self.rows.len() < 2000 {
            self.rows.push(vec![
                self.atoms.to_string(),
                s.atom.to_string(),
                s.residue.to_string(),
                s.chain.to_string(),
                s.seq.to_string(),
                num(s.p[0]),
                num(s.p[1]),
                num(s.p[2]),
            ]);
        }
        if s.hetero {
            if matches!(s.residue, "HOH" | "WAT" | "DOD" | "H2O") {
                self.waters += 1;
                return;
            }
            self.hetero += 1;
            if !self.ligand_names.iter().any(|n| n == s.residue) && self.ligand_names.len() < 24 {
                self.ligand_names.push(s.residue.to_string());
            }
            if self.ligands.len() < HET_CAP && s.p.iter().all(|v| v.is_finite()) {
                self.ligands.push(s.p);
            }
            return;
        }
        let chain = match self.chains.iter().position(|c| c.id == s.chain) {
            Some(i) => &mut self.chains[i],
            None => {
                if self.chains.len() >= 2000 {
                    return;
                }
                self.chains.push(Chain { id: s.chain.to_string(), ..Chain::default() });
                self.chains.last_mut().unwrap()
            }
        };
        if chain.last_seq != s.seq {
            chain.residues += 1;
            chain.last_seq = s.seq.to_string();
        }
        // The backbone: a protein's C-alpha, a nucleic acid's phosphorus.
        let nucleic = s.atom == "P";
        if (s.atom == "CA" || nucleic) && self.kept < TRACE_CAP && s.p.iter().all(|v| v.is_finite()) {
            chain.nucleic |= nucleic;
            chain.trace.push(s.p);
            self.kept += 1;
        }
    }

    /// The backbone drawing, or `None` when there is no backbone.
    fn svg(&self, title: &str) -> Option<(String, u32, u32)> {
        let all: Vec<[f64; 3]> = self.chains.iter().flat_map(|c| c.trace.iter().copied()).collect();
        if all.len() < 2 {
            return None;
        }
        let (u, v) = crate::chem_draw::plane(&all);
        let on = |p: &[f64; 3]| -> (f64, f64) {
            (p[0] * u[0] + p[1] * u[1] + p[2] * u[2], -(p[0] * v[0] + p[1] * v[1] + p[2] * v[2]))
        };
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in &all {
            let (x, y) = on(p);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        let span = (x1 - x0).max(y1 - y0).max(1e-6);
        let scale = 760.0 / span;
        let legend = self.chains.iter().filter(|c| !c.trace.is_empty()).count().min(16);
        let (left, top) = (20.0, 44.0);
        let (w, h) = (
            (x1 - x0) * scale + 2.0 * left + 150.0,
            ((y1 - y0) * scale + top + 24.0).max(top + 20.0 + legend as f64 * 18.0),
        );
        let at = |p: &[f64; 3]| {
            let (x, y) = on(p);
            (left + (x - x0) * scale, top + (y - y0) * scale)
        };
        let mut o = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{h:.0}\" viewBox=\"0 0 {w:.0} {h:.0}\" \
             font-family=\"sans-serif\" font-size=\"12\"><rect width=\"{w:.0}\" height=\"{h:.0}\" fill=\"#fff\"/>\
             <text x=\"{left}\" y=\"24\" font-size=\"15\" font-weight=\"bold\" fill=\"#222\">{}</text>",
            esc(&clip(title, 90))
        );
        // Ligands under the chains: small grey dots.
        for p in &self.ligands {
            let (x, y) = at(p);
            o.push_str(&format!("<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"2\" fill=\"#757575\"/>"));
        }
        let stroke = (scale * 0.9).clamp(1.2, 3.0);
        let mut row = 0;
        for (i, c) in self.chains.iter().enumerate().filter(|(_, c)| !c.trace.is_empty()) {
            let color = PALETTE[i % PALETTE.len()];
            // A gap in the chain (missing residues) breaks the line.
            let gap = if c.nucleic { 8.5 } else { 4.3 };
            o.push_str(&format!(
                "<path fill=\"none\" stroke=\"{color}\" stroke-width=\"{stroke:.1}\" stroke-linejoin=\"round\" stroke-linecap=\"round\" d=\""
            ));
            for (k, p) in c.trace.iter().enumerate() {
                let far = k > 0 && {
                    let q = c.trace[k - 1];
                    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt() > gap
                };
                let (x, y) = at(p);
                o.push_str(&format!("{}{x:.1} {y:.1}", if k == 0 || far { 'M' } else { 'L' }));
            }
            o.push_str("\"/>");
            if row < 16 {
                let (lx, ly) = (w - 140.0, top + 8.0 + row as f64 * 18.0);
                o.push_str(&format!(
                    "<line x1=\"{lx:.0}\" y1=\"{ly:.0}\" x2=\"{:.0}\" y2=\"{ly:.0}\" stroke=\"{color}\" stroke-width=\"3\"/>\
                     <text x=\"{:.0}\" y=\"{:.0}\" fill=\"#222\">{} · {} {}</text>",
                    lx + 22.0,
                    lx + 28.0,
                    ly + 4.0,
                    esc(&clip(if c.id.is_empty() { "–" } else { &c.id }, 6)),
                    c.residues,
                    if c.nucleic { "nucleotides" } else { "residues" }
                ));
                row += 1;
            }
        }
        o.push_str("</svg>");
        Some((o, w.round() as u32, h.round() as u32))
    }

    /// `doc` with the counts, and the drawing (or, without a backbone,
    /// the first atoms as a table).
    fn finish(self, mut doc: Doc, title: &str, models: usize) -> Doc {
        let polymers: Vec<&Chain> = self.chains.iter().collect();
        doc = doc.meta("atoms", format!("{}{}", self.atoms, if models > 1 { " in the first model" } else { "" }));
        if models > 1 {
            doc = doc.meta("models", models.to_string());
        }
        if !polymers.is_empty() {
            let shown: Vec<String> = polymers
                .iter()
                .take(16)
                .map(|c| format!("{} ({})", if c.id.is_empty() { "–" } else { &c.id }, c.residues))
                .collect();
            let more = if polymers.len() > 16 { ", …" } else { "" };
            doc = doc
                .meta("chains", format!("{}: {}{more}", polymers.len(), shown.join(", ")))
                .meta("residues", polymers.iter().map(|c| c.residues).sum::<usize>().to_string());
        }
        if self.hetero > 0 {
            doc = doc.meta("ligand atoms", format!("{} ({})", self.hetero, self.ligand_names.join(", ")));
        }
        if self.waters > 0 {
            doc = doc.meta("waters", self.waters.to_string());
        }
        match self.svg(title) {
            Some((svg, w, h)) => {
                if self.kept >= TRACE_CAP {
                    doc = doc.note(format!("the drawing shows the first {TRACE_CAP} backbone positions"));
                }
                doc.body(crate::plot::svg_body(&svg, w, h))
            }
            None => {
                let total = self.atoms;
                let doc = doc.note("no protein or nucleic acid backbone in it: its atoms are listed");
                table(
                    doc,
                    &["#", "atom", "residue", "chain", "residue #", "x (Å)", "y (Å)", "z (Å)"],
                    self.rows,
                    total,
                    "atoms",
                )
            }
        }
    }
}

/// A PDB entry: fixed-column records.
pub(crate) fn pdb(mut doc: Doc, src: &Src) -> Doc {
    let text = src.text();
    let mut s = Structure::default();
    let (mut title, mut id, mut models, mut in_first) = (String::new(), String::new(), 0usize, true);
    let (mut organisms, mut method): (Vec<String>, String) = (Vec::new(), String::new());
    let col = |l: &str, a: usize, b: usize| l.get(a..b.min(l.len())).unwrap_or("").trim().to_string();
    for l in text.lines() {
        let rec = l.get(..6).unwrap_or(l).trim_end();
        match rec {
            "HEADER" => {
                doc = crate::geo_vec::fact(doc, "classification", &col(l, 10, 50));
                doc = crate::geo_vec::fact(doc, "deposited", &col(l, 50, 59));
                id = col(l, 62, 66);
            }
            "TITLE" if title.len() < 400 => {
                title.push_str(&col(l, 10, 80));
                title.push(' ');
            }
            "EXPDTA" if method.is_empty() => method = col(l, 10, 79),
            "SOURCE" => {
                if let Some(o) = l.split("ORGANISM_SCIENTIFIC:").nth(1) {
                    let o = o.trim().trim_end_matches(';').trim().to_string();
                    if !organisms.contains(&o) && organisms.len() < 6 && !o.is_empty() {
                        organisms.push(o);
                    }
                }
            }
            "REMARK" => {
                // `REMARK   2 RESOLUTION.    1.74 ANGSTROMS.`
                if l.get(6..10).map(str::trim) == Some("2")
                    && l.contains("RESOLUTION.")
                    && let Some(r) = l
                        .split("RESOLUTION.")
                        .nth(1)
                        .and_then(|r| r.split_whitespace().next())
                        .filter(|r| r.parse::<f64>().is_ok())
                {
                    doc = doc.meta("resolution", format!("{r} Å"));
                }
            }
            // An NMR entry writes a unit cell of 1 Å: it has none.
            "CRYST1" if col(l, 6, 15) != "1.000" => {
                let n = |a, b| col(l, a, b);
                doc = doc.meta(
                    "cell",
                    format!(
                        "a {} Å, b {} Å, c {} Å, α {}°, β {}°, γ {}°",
                        n(6, 15),
                        n(15, 24),
                        n(24, 33),
                        n(33, 40),
                        n(40, 47),
                        n(47, 54)
                    ),
                );
                doc = crate::geo_vec::fact(doc, "space group", &col(l, 55, 66));
            }
            "MODEL" => {
                models += 1;
                in_first = models == 1;
            }
            "ATOM" | "HETATM" if in_first => {
                let p = [col(l, 30, 38), col(l, 38, 46), col(l, 46, 54)].map(|v| v.parse::<f64>().unwrap_or(f64::NAN));
                // The first of alternate positions stands for its atom.
                if !matches!(l.as_bytes().get(16), Some(b' ' | b'A') | None) {
                    continue;
                }
                s.add(&Site {
                    hetero: rec == "HETATM",
                    atom: &col(l, 12, 16),
                    residue: &col(l, 17, 20),
                    chain: &col(l, 21, 22),
                    seq: &col(l, 22, 27),
                    p,
                });
            }
            _ => {}
        }
    }
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if !id.is_empty() {
        doc = doc.meta("entry", &id);
    }
    doc = crate::geo_vec::fact(doc, "title", &title);
    doc = crate::geo_vec::fact(doc, "method", &method);
    doc = crate::geo_vec::fact(doc, "organism", &organisms.join(", "));
    if s.atoms == 0 {
        return crate::bio::empty(doc, "atoms");
    }
    let heading =
        [id.as_str(), title.as_str()].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" · ");
    doc.summary = format!("{} · {} atoms", doc.summary, s.atoms);
    s.finish(doc, if heading.is_empty() { "Backbone" } else { &heading }, models.max(1))
}

/// An item of a block, single or the first row of its loop.
fn item<'a>(b: &'a Block, tag: &str) -> Option<&'a str> {
    b.get(tag).or_else(|| {
        let l = b.table(tag)?;
        l.rows.first()?.get(l.col(tag)?).map(String::as_str).filter(|v| !matches!(*v, "?" | "."))
    })
}

/// An mmCIF entry: the same structure in named columns.
pub(crate) fn mmcif(mut doc: Doc, src: &Src) -> Doc {
    let text = src.text();
    let blocks = cif_blocks(&text);
    let Some(b) = blocks.iter().find(|b| b.table("_atom_site.Cartn_x").is_some()).or(blocks.first()) else {
        return crate::bio::empty(doc, "data block");
    };
    let id = item(b, "_entry.id").unwrap_or(&b.name).to_string();
    doc = doc.meta("entry", &id);
    let title = item(b, "_struct.title").unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    for (label, tags) in [
        ("classification", &["_struct_keywords.pdbx_keywords"][..]),
        ("deposited", &["_pdbx_database_status.recvd_initial_deposition_date"]),
        ("method", &["_exptl.method"]),
        (
            "organism",
            &[
                "_entity_src_gen.pdbx_gene_src_scientific_name",
                "_entity_src_nat.pdbx_organism_scientific",
                "_pdbx_entity_src_syn.organism_scientific",
            ],
        ),
        ("space group", &["_symmetry.space_group_name_H-M"]),
    ] {
        if let Some(v) = tags.iter().find_map(|t| item(b, t)) {
            doc = doc.meta(label, v.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }
    doc = crate::geo_vec::fact(doc, "title", &title);
    if let Some(r) = ["_refine.ls_d_res_high", "_em_3d_reconstruction.resolution", "_reflns.d_resolution_high"]
        .iter()
        .find_map(|t| item(b, t))
    {
        doc = doc.meta("resolution", format!("{r} Å"));
    }
    let cell = ["length_a", "length_b", "length_c", "angle_alpha", "angle_beta", "angle_gamma"]
        .map(|k| item(b, &format!("_cell.{k}")));
    if let [Some(a), Some(bb), Some(c), Some(al), Some(be), Some(ga)] = cell {
        doc = doc.meta("cell", format!("a {a} Å, b {bb} Å, c {c} Å, α {al}°, β {be}°, γ {ga}°"));
    }
    let Some(sites) = b.table("_atom_site.Cartn_x") else {
        return crate::bio::empty(doc, "atom sites");
    };
    let col = |tags: &[&str]| tags.iter().find_map(|t| sites.col(t));
    let (Some(cx), Some(cy), Some(cz)) =
        (col(&["_atom_site.Cartn_x"]), col(&["_atom_site.Cartn_y"]), col(&["_atom_site.Cartn_z"]))
    else {
        return crate::bio::empty(doc, "atom positions");
    };
    let group = col(&["_atom_site.group_PDB"]);
    let atom = col(&["_atom_site.label_atom_id", "_atom_site.auth_atom_id"]);
    let residue = col(&["_atom_site.label_comp_id", "_atom_site.auth_comp_id"]);
    let chain = col(&["_atom_site.auth_asym_id", "_atom_site.label_asym_id"]);
    let seq = col(&["_atom_site.auth_seq_id", "_atom_site.label_seq_id"]);
    let model = col(&["_atom_site.pdbx_PDB_model_num"]);
    let alt = col(&["_atom_site.label_alt_id"]);
    let mut s = Structure::default();
    let mut models: Vec<&str> = Vec::new();
    for r in &sites.rows {
        let get = |i: Option<usize>| i.and_then(|i| r.get(i)).map_or("", String::as_str);
        let m = get(model);
        if !models.contains(&m) && models.len() < 10_000 {
            models.push(m);
        }
        if models.first() != Some(&m) || !matches!(get(alt), "" | "." | "?" | "A") {
            continue;
        }
        let p = [cx, cy, cz].map(|i| r.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(f64::NAN));
        s.add(&Site {
            hetero: get(group) == "HETATM",
            atom: get(atom).trim_matches('"'),
            residue: get(residue),
            chain: get(chain),
            seq: get(seq),
            p,
        });
    }
    if sites.total > sites.rows.len() {
        doc = doc.note(format!("the first {} of {} atom sites were read", sites.rows.len(), sites.total));
    }
    if s.atoms == 0 {
        return crate::bio::empty(doc, "atoms");
    }
    let heading =
        [id.as_str(), title.as_str()].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" · ");
    doc.summary = format!("{} · {} atoms", doc.summary, s.atoms);
    s.finish(doc, &heading, models.len().max(1))
}

#[cfg(test)]
mod tests {
    use crate::schema::Body;
    use crate::sci::lab::{id, meta, open, svg, table};

    /// A PDB ATOM line in its columns.
    fn atom(rec: &str, n: usize, name: &str, res: &str, chain: char, seq: usize, p: [f64; 3]) -> String {
        format!(
            "{rec:<6}{n:>5} {name:<4} {res:>3} {chain}{seq:>4}    {:>8.3}{:>8.3}{:>8.3}  1.00 20.00           C\n",
            p[0], p[1], p[2]
        )
    }

    fn entry() -> String {
        let mut s = String::from(
            "HEADER    HYDROLASE                               01-JAN-00   1ABC              \n\
             TITLE     A SMALL TEST PROTEIN                                                  \n\
             EXPDTA    X-RAY DIFFRACTION                                                     \n\
             REMARK   2 RESOLUTION.    1.80 ANGSTROMS.                                       \n\
             CRYST1   50.000   60.000   70.000  90.00  90.00  90.00 P 21 21 21    4          \n",
        );
        let mut n = 0;
        // Chain A: five residues 3.8 Å apart, then a gap, then two more; chain B: three.
        for (chain, seqs) in [('A', vec![1, 2, 3, 4, 5, 9, 10]), ('B', vec![1, 2, 3])] {
            for seq in seqs {
                for name in ["N", "CA", "C"] {
                    n += 1;
                    let y = if chain == 'A' { 0.0 } else { 10.0 };
                    s.push_str(&atom("ATOM", n, name, "ALA", chain, seq, [seq as f64 * 3.8, y, 0.0]));
                }
            }
        }
        s.push_str(&atom("HETATM", 99, "FE", "HEM", 'A', 101, [5.0, 5.0, 0.0]));
        s.push_str(&atom("HETATM", 100, "O", "HOH", 'A', 201, [6.0, 6.0, 0.0]));
        s.push_str("END\n");
        s
    }

    #[test]
    fn a_pdb_entry_draws_its_chains_and_says_what_it_is() {
        let text = entry();
        let doc = open("1abc.pdb", &text);
        assert_eq!(doc.format, "pdb");
        for (k, v) in [
            ("entry", "1ABC"),
            ("title", "A SMALL TEST PROTEIN"),
            ("classification", "HYDROLASE"),
            ("method", "X-RAY DIFFRACTION"),
            ("resolution", "1.80 Å"),
            ("space group", "P 21 21 21"),
            ("atoms", "32"),
            ("chains", "2: A (7), B (3)"),
            ("residues", "10"),
            ("ligand atoms", "1 (HEM)"),
            ("waters", "1"),
        ] {
            assert_eq!(meta(&doc, k), v, "{k}");
        }
        let svg = svg(&doc);
        assert_eq!(svg.matches("<path").count(), 2, "one line a chain");
        // Chain A breaks once, at its missing residues.
        assert_eq!(svg.split("<path").nth(1).unwrap().matches('M').count(), 2);
        assert!(svg.contains("A · 7 residues") && svg.contains("B · 3 residues") && svg.contains("1ABC"));
        assert_eq!(svg.matches("<circle").count(), 1, "the ligand");
        assert_eq!(id("structure.txt", &text), "pdb");
    }

    #[test]
    fn a_small_molecule_pdb_lists_its_atoms_and_broken_ones_hold() {
        let text = format!(
            "HEADER    LIGAND\n{}{}",
            atom("HETATM", 1, "C1", "LIG", 'A', 1, [0.0; 3]),
            atom("HETATM", 2, "O1", "LIG", 'A', 1, [1.2, 0.0, 0.0])
        );
        let doc = open("lig.pdb", &text);
        assert_eq!(table(&doc).2, 2);
        for bad in
            ["HEADER    X\nATOM", "HEADER    X\nATOM      1  CA  ALA A   1      xx.xxx  yy.yyy\n", "HEADER    X\n"]
        {
            _ = open("bad.pdb", bad);
        }
    }

    #[test]
    fn an_mmcif_entry_reads_the_same() {
        let mut text = String::from(
            "data_1ABC\n_entry.id 1ABC\n_struct.title 'A small test protein'\n_exptl.method 'X-RAY DIFFRACTION'\n_refine.ls_d_res_high 1.80\n\
             _cell.length_a 50.0\n_cell.length_b 60.0\n_cell.length_c 70.0\n_cell.angle_alpha 90\n_cell.angle_beta 90\n_cell.angle_gamma 90\n\
             loop_\n_atom_site.group_PDB\n_atom_site.id\n_atom_site.type_symbol\n_atom_site.label_atom_id\n_atom_site.label_alt_id\n\
             _atom_site.label_comp_id\n_atom_site.label_asym_id\n_atom_site.label_seq_id\n_atom_site.Cartn_x\n_atom_site.Cartn_y\n_atom_site.Cartn_z\n\
             _atom_site.auth_seq_id\n_atom_site.auth_asym_id\n_atom_site.pdbx_PDB_model_num\n",
        );
        for seq in 1..=4 {
            text.push_str(&format!("ATOM {seq} C CA . GLY A {seq} {} 0.0 0.0 {seq} A 1\n", seq as f64 * 3.8));
        }
        text.push_str("HETATM 5 O O . HOH B . 1.0 1.0 1.0 101 A 1\nATOM 6 C CA . GLY A 1 0.0 0.0 0.0 1 A 2\n#\n");
        let doc = open("1abc.cif", &text);
        assert_eq!(doc.format, "mmcif");
        assert_eq!(
            (meta(&doc, "entry"), meta(&doc, "title"), meta(&doc, "resolution")),
            ("1ABC", "A small test protein", "1.80 Å")
        );
        assert_eq!(
            (meta(&doc, "atoms"), meta(&doc, "models"), meta(&doc, "chains"), meta(&doc, "waters")),
            ("5 in the first model", "2", "1: A (4)", "1")
        );
        assert_eq!(svg(&doc).matches("<path").count(), 1);
        assert!(matches!(open("empty.mmcif", "data_x\n_entry.id x\n").body, Body::None));
    }
}
