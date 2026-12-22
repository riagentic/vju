//! Biology's result tables: UCSC chain files, HHsuite search results,
//! DSSP secondary structure and Gene Ontology annotations (GAF, GPAD).
//! Each is a table of its records with what they add up to.

use crate::bio::{clip, empty, pct};
use crate::schema::{Doc, ROW_CAP};
use crate::sci::{Src, table};
use std::collections::BTreeMap;

/// The formats this module reads.
pub(crate) const IDS: &[&str] = &["chain", "hhr", "dssp", "gaf"];

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    let text = src.text();
    match id {
        "chain" => chain(doc, &text),
        "hhr" => hhr(doc, &text),
        "dssp" => dssp(doc, &text),
        _ => gaf(doc, &text),
    }
}

/// Counts by name said as `a 12, b 9, …`, the most frequent first.
fn tally(counts: &BTreeMap<String, u64>) -> String {
    let mut v: Vec<(&String, &u64)> = counts.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let shown: Vec<String> = v.iter().take(12).map(|(k, n)| format!("{k} {n}")).collect();
    format!("{}{}", shown.join(", "), if v.len() > 12 { format!(", … ({} in all)", v.len()) } else { String::new() })
}

/// A chain file: each chain a header line, then its blocks as
/// `size gap-in-target gap-in-query`, the last a size alone.
fn chain(mut doc: Doc, text: &str) -> Doc {
    let (mut rows, mut total, mut aligned_all) = (Vec::new(), 0usize, 0u64);
    // The chain being read: its row, its blocks and aligned bases.
    let mut open: Option<(Vec<String>, u64, u64)> = None;
    let mut shut = |open: &mut Option<(Vec<String>, u64, u64)>, rows: &mut Vec<Vec<String>>| {
        if let Some((mut row, blocks, aligned)) = open.take() {
            aligned_all += aligned;
            row.extend([blocks.to_string(), aligned.to_string()]);
            if rows.len() < ROW_CAP {
                rows.push(row);
            }
        }
    };
    for l in text.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.first() == Some(&"chain") && f.len() >= 12 {
            shut(&mut open, &mut rows);
            total += 1;
            let place = |name: &str, size: &str, strand: &str, start: &str, end: &str| {
                format!("{}:{}-{} {strand} of {size}", clip(name, 40), start.parse::<u64>().map_or(0, |s| s + 1), end)
            };
            let row = vec![
                f.get(12).copied().unwrap_or("").to_string(),
                f[1].to_string(),
                place(f[2], f[3], f[4], f[5], f[6]),
                place(f[7], f[8], f[9], f[10], f[11]),
            ];
            open = Some((row, 0, 0));
        } else if let (Some(size), Some(o)) = (f.first().and_then(|v| v.parse::<u64>().ok()), open.as_mut()) {
            o.1 += 1;
            o.2 += size;
        }
    }
    shut(&mut open, &mut rows);
    if total == 0 {
        return empty(doc, "chains");
    }
    doc = doc.meta("chains", total.to_string()).meta("aligned bases", aligned_all.to_string());
    doc.summary = format!("{} · {total} chains", doc.summary);
    table(doc, &["id", "score", "target", "query", "blocks", "aligned bases"], rows, total, "chains")
}

/// An HHsuite result: what was searched with, then the hits in fixed
/// columns, then each hit's alignment (not shown).
fn hhr(mut doc: Doc, text: &str) -> Doc {
    let (mut rows, mut in_hits) = (Vec::new(), false);
    for l in text.lines() {
        if l.trim_start().starts_with("No Hit") {
            in_hits = true;
        } else if in_hits {
            if l.trim().is_empty() {
                break;
            }
            // The number, the hit's name in 30 columns, then the numbers.
            let (Some(no), Some(name), Some(rest)) = (l.get(..3), l.get(4..34), l.get(34..)) else { continue };
            let v: Vec<&str> = rest.split_whitespace().collect();
            if v.len() < 8 || no.trim().parse::<u32>().is_err() {
                continue;
            }
            if rows.len() < ROW_CAP {
                let mut row = vec![no.trim().to_string(), name.trim().to_string()];
                row.extend(v[..7].iter().map(|c| (*c).to_string()));
                row.push(v[7..].join(" "));
                rows.push(row);
            }
        } else if let Some((key, value)) = l.split_once(char::is_whitespace) {
            // The command and the date say where and when: not shown.
            let label = match key {
                "Query" => "query",
                "Match_columns" => "match columns",
                "No_of_seqs" => "sequences",
                "Neff" => "diversity (Neff)",
                "Searched_HMMs" => "profiles searched",
                _ => continue,
            };
            doc = doc.meta(label, clip(value.trim(), 160));
        }
    }
    if rows.is_empty() {
        return empty(doc, "hits");
    }
    let total = rows.len();
    doc = doc.meta("hits", total.to_string());
    if let Some(best) = rows.first() {
        doc = doc.meta("best hit", format!("{} · probability {} %, E-value {}", best[1], best[2], best[3]));
    }
    doc.summary = format!("{} · {total} hits", doc.summary);
    let columns = [
        "#",
        "hit",
        "probability (%)",
        "E-value",
        "P-value",
        "score",
        "SS score",
        "columns",
        "query range",
        "template range",
    ];
    table(doc, &columns, rows, total, "hits")
}

/// A chain: its letter, residues, residues by structure, surface, sequence.
type Chain = (char, u64, BTreeMap<char, u64>, f64, String);

/// DSSP: a header, then one line a residue in fixed columns — its
/// chain, amino acid, secondary structure and accessible surface.
fn dssp(mut doc: Doc, text: &str) -> Doc {
    let mut lines = text.lines();
    for l in lines.by_ref() {
        if l.starts_with("  #  RESIDUE") {
            break;
        }
        if let Some(v) = l.strip_prefix("HEADER") {
            doc = doc.meta("entry", clip(v.split_whitespace().rfind(|w| *w != ".").unwrap_or(""), 12));
        } else if let Some(v) = l.strip_prefix("COMPND") {
            let v = v.trim().trim_end_matches('.').trim();
            if !doc.meta.iter().any(|m| m.k == "compound") && !v.is_empty() {
                doc = doc.meta("compound", clip(v, 120));
            }
        }
    }
    // For each chain: residues, each structure's count, surface, the string.
    let mut chains: Vec<Chain> = Vec::new();
    for l in lines {
        let b = l.as_bytes();
        // A break between chains is marked `!`.
        let (Some(&aa), Some(&chain), Some(&ss)) = (b.get(13), b.get(11), b.get(16)) else { continue };
        if aa == b'!' || !aa.is_ascii_alphabetic() {
            continue;
        }
        let acc = l.get(34..38).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
        let at = match chains.iter().position(|c| c.0 == chain as char) {
            Some(i) => i,
            None => {
                chains.push((chain as char, 0, BTreeMap::new(), 0.0, String::new()));
                chains.len() - 1
            }
        };
        let c = &mut chains[at];
        let s = if ss == b' ' { '-' } else { ss as char };
        c.1 += 1;
        *c.2.entry(s).or_default() += 1;
        c.3 += acc;
        if c.4.len() < 400 {
            c.4.push(s);
        }
    }
    let residues: u64 = chains.iter().map(|c| c.1).sum();
    if residues == 0 {
        return empty(doc, "residues");
    }
    let share = |c: &BTreeMap<char, u64>, kinds: &str, n: u64| {
        pct(kinds.chars().map(|k| c.get(&k).copied().unwrap_or(0)).sum(), n.max(1))
    };
    let mut all: BTreeMap<char, u64> = BTreeMap::new();
    for c in &chains {
        for (k, n) in &c.2 {
            *all.entry(*k).or_default() += n;
        }
    }
    doc = doc
        .meta("residues", residues.to_string())
        .meta("chains", chains.len().to_string())
        .meta("helix (H, G, I)", share(&all, "HGI", residues))
        .meta("strand (E, B)", share(&all, "EB", residues))
        .meta("turn and bend (T, S)", share(&all, "TS", residues));
    doc.summary = format!("{} · {residues} residues", doc.summary);
    let rows: Vec<Vec<String>> = chains
        .iter()
        .take(ROW_CAP)
        .map(|c| {
            vec![
                c.0.to_string(),
                c.1.to_string(),
                share(&c.2, "HGI", c.1),
                share(&c.2, "EB", c.1),
                share(&c.2, "TS", c.1),
                format!("{:.0}", c.3),
                if c.1 > 400 { format!("{}…", c.4) } else { c.4.clone() },
            ]
        })
        .collect();
    let total = chains.len();
    table(
        doc,
        &[
            "chain",
            "residues",
            "helix",
            "strand",
            "turn and bend",
            "accessible surface (Å²)",
            "structure, residue by residue",
        ],
        rows,
        total,
        "chains",
    )
}

/// GAF and GPAD: Gene Ontology annotations, one a line in tabbed
/// columns, under `!` header lines.
fn gaf(mut doc: Doc, text: &str) -> Doc {
    let (mut rows, mut total, mut gpad) = (Vec::new(), 0usize, false);
    let (mut aspects, mut evidence, mut objects) =
        (BTreeMap::new(), BTreeMap::new(), std::collections::BTreeSet::new());
    for l in text.lines() {
        if let Some(h) = l.strip_prefix('!') {
            if let Some((k, v)) = h.split_once(':') {
                match k.trim() {
                    "gaf-version" => doc = doc.meta("GAF version", v.trim()),
                    "gpa-version" | "gpad-version" => {
                        gpad = true;
                        doc = doc.meta("GPAD version", v.trim());
                    }
                    _ => {}
                }
            }
            continue;
        }
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 10 {
            continue;
        }
        total += 1;
        // GPAD: object, qualifier, GO id, reference, evidence. GAF adds
        // a symbol and, further on, the aspect and the object's name.
        let (object, symbol, qualifier, go, reference, code, aspect, name) = if gpad {
            (format!("{}:{}", f[0], f[1]), "", f[2], f[3], f[4], f[5], "", "")
        } else {
            (format!("{}:{}", f[0], f[1]), f[2], f[3], f[4], f[5], f[6], f[8], f[9])
        };
        *evidence.entry(code.to_string()).or_insert(0u64) += 1;
        if !aspect.is_empty() {
            let word = match aspect {
                "P" => "process",
                "F" => "function",
                "C" => "component",
                other => other,
            };
            *aspects.entry(word.to_string()).or_insert(0u64) += 1;
        }
        if objects.len() < 1_000_000 {
            objects.insert(object.clone());
        }
        if rows.len() < ROW_CAP {
            rows.push(vec![
                clip(&object, 40),
                clip(symbol, 30),
                qualifier.to_string(),
                go.to_string(),
                aspect.to_string(),
                code.to_string(),
                clip(reference, 60),
                clip(name, 80),
            ]);
        }
    }
    if total == 0 {
        return empty(doc, "annotations");
    }
    doc = doc.meta("annotations", total.to_string()).meta("annotated objects", objects.len().to_string());
    if !aspects.is_empty() {
        doc = doc.meta("aspects", tally(&aspects));
    }
    doc = doc.meta("evidence", tally(&evidence));
    doc.summary = format!("{} · {total} annotations", doc.summary);
    table(
        doc,
        &["object", "symbol", "qualifier", "GO term", "aspect", "evidence", "reference", "name"],
        rows,
        total,
        "annotations",
    )
}

#[cfg(test)]
mod tests {
    use crate::sci::lab::{id, meta, open, table};

    #[test]
    fn a_chain_file_lists_its_chains() {
        let text = "chain 4900 chrY 58368225 + 25985403 25985638 chr5 151006098 - 43257292 43257528 1\n9\t1\t0\n10\t0\t5\n61\n\n\
            chain 100 chrY 58368225 + 100 150 chr5 151006098 + 200 250 2\n50\n\n";
        let doc = open("hg.chain", text);
        assert_eq!(doc.format, "chain");
        assert_eq!((meta(&doc, "chains"), meta(&doc, "aligned bases")), ("2", "130"));
        assert_eq!(
            table(&doc).1[0],
            ["1", "4900", "chrY:25985404-25985638 + of 58368225", "chr5:43257293-43257528 - of 151006098", "3", "80"]
        );
        assert_eq!(id("hg.txt", text), "chain");
    }

    #[test]
    fn an_hhsuite_result_lists_its_hits_and_not_its_command() {
        let text = "Query         2UVO:A|PDBID|CHAIN|SEQUENCE\nMatch_columns 171\nNo_of_seqs    1560 out of 4005\nNeff          8.3 \nSearched_HMMs 34\n\
            Date          Fri Feb 15 16:34:13 2019\nCommand       hhblits -i /home/jane/query.fasta -d /pdb70 \n\n\
            \x20No Hit                             Prob E-value P-value  Score    SS Cols Query HMM  Template HMM\n\
            \x20 1 2uvo_A Agglutinin isolectin 1; 100.0 3.7E-34 4.8E-38  210.3   0.0  171    1-171     1-171 (171)\n\
            \x20 2 2wga   ; lectin (agglutinin);   99.9 1.1E-30 1.4E-34  190.4   0.0  162    2-169     2-163 (164)\n\n\
            No 1\n>2uvo_A Agglutinin isolectin 1\n";
        let doc = open("search.hhr", text);
        assert_eq!(doc.format, "hhr");
        assert_eq!(
            (meta(&doc, "query"), meta(&doc, "match columns"), meta(&doc, "hits")),
            ("2UVO:A|PDBID|CHAIN|SEQUENCE", "171", "2")
        );
        assert_eq!(
            table(&doc).1[1],
            [
                "2",
                "2wga   ; lectin (agglutinin);",
                "99.9",
                "1.1E-30",
                "1.4E-34",
                "190.4",
                "0.0",
                "162",
                "2-169",
                "2-163 (164)"
            ]
        );
        let said = serde_json::to_string(&doc).unwrap();
        assert!(!said.contains("jane") && !said.contains("2019"), "the command and date are not shown");
    }

    #[test]
    fn dssp_says_each_chain_s_structure() {
        let mut text = String::from(
            "==== Secondary Structure Definition by the program DSSP, CMBI version by M.L. Hekkelman/2010-10-21 ==== DATE=2011-01-01        .\n\
            HEADER    PROTEIN FIBRIL                          27-OCT-05   2BEG                                                             .\n\
            COMPND   2 MOLECULE: AMYLOID BETA A4 PROTEIN;                                                                                   .\n\
            \x20 #  RESIDUE AA STRUCTURE BP1 BP2  ACC     N-H-->O    O-->H-N    N-H-->O    O-->H-N    TCO  KAPPA ALPHA  PHI   PSI    X-CA   Y-CA   Z-CA\n",
        );
        for (i, (chain, aa, ss, acc)) in
            [('A', 'L', ' ', 120), ('A', 'V', 'E', 98), ('A', 'F', 'E', 64), ('A', 'A', 'H', 10)].iter().enumerate()
        {
            text.push_str(&format!(
                "{:>5}{:>5} {chain} {aa}  {ss}           0   0 {acc:>4}      0, 0.0\n",
                i + 1,
                i + 17
            ));
        }
        text.push_str(
            "    5        !*             0   0    0      0, 0.0\n    6   17 B L  T           0   0   50      0, 0.0\n",
        );
        let doc = open("2beg.dssp", &text);
        assert_eq!(doc.format, "dssp");
        assert_eq!((meta(&doc, "entry"), meta(&doc, "residues"), meta(&doc, "chains")), ("2BEG", "5", "2"));
        assert_eq!((meta(&doc, "helix (H, G, I)"), meta(&doc, "strand (E, B)")), ("20.0 %", "40.0 %"));
        assert_eq!(table(&doc).1[0], ["A", "4", "25.0 %", "50.0 %", "0.0 %", "292", "-EEH"]);
    }

    #[test]
    fn gene_ontology_annotations_are_a_table() {
        let gaf = "!gaf-version: 2.2\n!generated-by: test\n\
            UniProtKB\tP12345\tABC1\tenables\tGO:0003677\tPMID:1\tIDA\t\tF\tDNA binding protein\tABC1_HUMAN\tprotein\ttaxon:9606\t20200101\tUniProt\t\t\n\
            UniProtKB\tP12345\tABC1\tinvolved_in\tGO:0006355\tPMID:2\tIEA\t\tP\tDNA binding protein\tABC1_HUMAN\tprotein\ttaxon:9606\t20200101\tUniProt\t\t\n";
        let doc = open("human.gaf", gaf);
        assert_eq!(doc.format, "gaf");
        assert_eq!(
            (meta(&doc, "GAF version"), meta(&doc, "annotations"), meta(&doc, "annotated objects")),
            ("2.2", "2", "1")
        );
        assert_eq!((meta(&doc, "aspects"), meta(&doc, "evidence")), ("function 1, process 1", "IDA 1, IEA 1"));
        assert_eq!(table(&doc).1[0][..6], ["UniProtKB:P12345", "ABC1", "enables", "GO:0003677", "F", "IDA"]);
        let gpad = "!gpa-version: 1.1\nUniProtKB\tP12345\tenables\tGO:0003677\tPMID:1\tECO:0000314\t\t\t20200101\tUniProt\t\t\n";
        let doc = open("human.gpa", gpad);
        assert_eq!((doc.format.as_str(), meta(&doc, "GPAD version")), ("gaf", "1.1"));
        assert_eq!(table(&doc).1[0][..6], ["UniProtKB:P12345", "", "enables", "GO:0003677", "", "ECO:0000314"]);
    }
}
