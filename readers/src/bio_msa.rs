//! Multiple sequence alignments: Clustal, Stockholm, PHYLIP, NEXUS,
//! GCG MSF and NBRF/PIR are a table of their sequences — residues,
//! gaps, the first columns — with what the alignment adds up to; MAF
//! and XMFA, alignments of whole genomes, are a table of their blocks.

use crate::bio::{clip, empty, pct};
use crate::schema::{Doc, ROW_CAP};
use crate::sci::{Src, table};

/// The formats this module reads.
pub(crate) const IDS: &[&str] = &["clustal", "stockholm", "phylip", "nexus", "msf", "pir", "maf", "xmfa"];

/// The most sequences one alignment keeps, and the most residues read.
const SEQ_CAP: usize = 200_000;
const RESIDUE_CAP: usize = 256 << 20;
/// The columns of a sequence one cell shows.
const SHOWN: usize = 80;

/// An alignment as it is read: its rows by name, in the file's order.
#[derive(Default)]
struct Msa {
    rows: Vec<(String, Vec<u8>)>,
    residues: usize,
}

impl Msa {
    /// `text` appended to the row named `name`, made if new.
    fn add(&mut self, name: &str, text: &str) {
        if self.residues >= RESIDUE_CAP {
            return;
        }
        let at = match self.rows.iter().rposition(|r| r.0 == name) {
            Some(at) => at,
            None if self.rows.len() < SEQ_CAP => {
                self.rows.push((name.to_string(), Vec::new()));
                self.rows.len() - 1
            }
            None => return,
        };
        self.push(at, text);
    }

    fn push(&mut self, at: usize, text: &str) {
        let before = self.rows[at].1.len();
        self.rows[at].1.extend(text.bytes().filter(|c| !c.is_ascii_whitespace()));
        self.residues += self.rows[at].1.len() - before;
    }

    /// `doc` with the alignment's facts and its sequences as a table.
    fn finish(self, mut doc: Doc) -> Doc {
        if self.rows.is_empty() {
            return empty(doc, "aligned sequences");
        }
        let gap = |c: u8| matches!(c, b'-' | b'.' | b'~' | b'?');
        let columns = self.rows.iter().map(|r| r.1.len()).max().unwrap_or(0);
        let even = self.rows.iter().all(|r| r.1.len() == columns);
        doc = doc.meta("sequences", self.rows.len().to_string()).meta("columns", columns.to_string());
        if !even {
            doc = doc.note("its sequences are not all one length: the longest is counted");
        }
        // Nucleotides when nearly every letter is one of theirs.
        let (mut letters, mut nucleic, mut gaps) = (0u64, 0u64, 0u64);
        for c in self.rows.iter().take(200).flat_map(|r| r.1.iter().take(20_000)) {
            if gap(*c) {
                gaps += 1;
            } else {
                letters += 1;
                nucleic += u64::from(b"ACGTUNacgtun".contains(c));
            }
        }
        if letters > 0 {
            // A matrix that names its data type is not guessed at.
            if !doc.meta.iter().any(|m| m.k == "data type") {
                doc = doc.meta("kind", if nucleic * 10 >= letters * 9 { "nucleotide" } else { "protein" });
            }
            doc = doc.meta("gaps", pct(gaps, gaps + letters));
        }
        // Columns where every sequence has the same letter.
        if even && self.rows.len() > 1 && columns > 0 && self.rows.len().saturating_mul(columns) <= 50_000_000 {
            let first = &self.rows[0].1;
            let alike = (0..columns)
                .filter(|i| !gap(first[*i]) && self.rows.iter().all(|r| r.1[*i].eq_ignore_ascii_case(&first[*i])))
                .count();
            doc = doc.meta("columns all alike", format!("{alike} ({})", pct(alike as u64, columns as u64)));
        }
        let total = self.rows.len();
        doc.summary = format!("{} · {total} sequences × {columns} columns", doc.summary);
        let rows = self
            .rows
            .iter()
            .take(ROW_CAP)
            .map(|(name, seq)| {
                let gaps = seq.iter().filter(|c| gap(**c)).count();
                let shown = String::from_utf8_lossy(&seq[..seq.len().min(SHOWN)]).into_owned();
                vec![
                    clip(name, 60),
                    (seq.len() - gaps).to_string(),
                    gaps.to_string(),
                    if seq.len() > SHOWN { format!("{shown}…") } else { shown },
                ]
            })
            .collect();
        table(doc, &["name", "residues", "gaps", "sequence"], rows, total, "sequences")
    }
}

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    let text = src.text();
    match id {
        "clustal" => clustal(doc, &text),
        "stockholm" => stockholm(doc, &text),
        "phylip" => phylip(doc, &text),
        "nexus" => nexus(doc, &text, src),
        "msf" => msf(doc, &text),
        "pir" => pir(doc, &text),
        "maf" => maf(doc, &text),
        _ => xmfa(doc, &text),
    }
}

/// Clustal: a title line, then blocks of `name residues`, each closed
/// by a line of conservation marks.
fn clustal(mut doc: Doc, text: &str) -> Doc {
    let mut m = Msa::default();
    let mut lines = text.lines();
    if let Some(title) = lines.next() {
        doc = doc.meta("written by", clip(title.trim(), 120));
    }
    for l in lines {
        // A line of marks begins with a space; a row with its name.
        if l.starts_with([' ', '\t']) || l.trim().is_empty() {
            continue;
        }
        let mut t = l.split_whitespace();
        if let (Some(name), Some(seq)) = (t.next(), t.next()) {
            m.add(name, seq);
        }
    }
    m.finish(doc)
}

/// Stockholm: `name residues` lines, `#=G…` annotations, `//` at the
/// end of each alignment.
fn stockholm(mut doc: Doc, text: &str) -> Doc {
    let mut m = Msa::default();
    let (mut alignments, mut first_done) = (0usize, false);
    for l in text.lines() {
        let l = l.trim_end();
        if l == "//" {
            alignments += 1;
            first_done = true;
        } else if first_done || l.is_empty() {
        } else if let Some(rest) = l.strip_prefix("#=GF ") {
            let (k, v) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let label = match k {
                "ID" => "family",
                "AC" => "accession",
                "DE" => "description",
                "TP" => "type",
                "SQ" => "sequences said",
                _ => continue,
            };
            if !doc.meta.iter().any(|x| x.k == label) {
                doc = doc.meta(label, clip(v.trim(), 200));
            }
        } else if !l.starts_with('#') {
            let mut t = l.split_whitespace();
            if let (Some(name), Some(seq)) = (t.next(), t.next()) {
                m.add(name, seq);
            }
        }
    }
    if !first_done && !m.rows.is_empty() {
        alignments = 1;
    }
    if alignments > 1 {
        doc = doc
            .meta("alignments", alignments.to_string())
            .note(format!("the first of its {alignments} alignments is shown"));
    }
    m.finish(doc)
}

/// PHYLIP: the counts of sequences and columns, then the rows — each
/// whole (sequential) or in blocks (interleaved); a name is the first
/// word, or the first ten characters of the strict form.
fn phylip(doc: Doc, text: &str) -> Doc {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let counts: Vec<usize> = lines.next().unwrap_or("").split_whitespace().filter_map(|t| t.parse().ok()).collect();
    let (Some(&taxa), Some(&chars)) = (counts.first(), counts.get(1)) else {
        return empty(doc, "PHYLIP header");
    };
    let body: Vec<&str> = lines.take(SEQ_CAP * 4).collect();
    let taxa = taxa.min(SEQ_CAP);
    let residues = |s: &str| s.bytes().filter(|c| !c.is_ascii_whitespace()).count();
    // A named line: `(name, residues)`.
    let named = |l: &str, strict: bool| -> (String, String) {
        let cut = if strict {
            l.char_indices().nth(10).map_or(l.len(), |(i, _)| i)
        } else {
            l.find(char::is_whitespace).unwrap_or(l.len())
        };
        (l[..cut].trim().to_string(), l[cut..].to_string())
    };
    // Tried each way; the one whose rows have the header's length wins.
    let build = |strict: bool, interleaved: bool| -> Msa {
        let mut m = Msa::default();
        if interleaved {
            for (i, l) in body.iter().enumerate() {
                if i < taxa {
                    let (name, seq) = named(l, strict);
                    m.rows.push((name, Vec::new()));
                    m.push(i, &seq);
                } else if !m.rows.is_empty() {
                    m.push(i % taxa.max(1), l);
                }
            }
        } else {
            for l in &body {
                match m.rows.last() {
                    Some(last) if last.1.len() < chars => {
                        let at = m.rows.len() - 1;
                        m.push(at, l);
                    }
                    _ if m.rows.len() < taxa => {
                        let (name, seq) = named(l, strict);
                        m.rows.push((name, Vec::new()));
                        let at = m.rows.len() - 1;
                        m.push(at, &seq);
                    }
                    _ => break,
                }
            }
        }
        m
    };
    let fits = |m: &Msa| m.rows.len() == taxa && m.rows.iter().all(|r| r.1.len() == chars);
    let relaxed = body.first().is_some_and(|l| l.split_whitespace().count() >= 2 && residues(&named(l, false).1) > 0);
    let tries = [(!relaxed, true), (!relaxed, false), (relaxed, true), (relaxed, false)];
    let best =
        tries.iter().map(|(strict, inter)| build(*strict, *inter)).find(fits).unwrap_or_else(|| build(!relaxed, true));
    let doc = doc.meta("header", format!("{taxa} sequences × {chars} columns"));
    best.finish(doc)
}

/// NEXUS: blocks between `begin` and `end`; a data or characters block
/// holds a matrix, a trees block trees in Newick notation.
fn nexus(mut doc: Doc, text: &str, src: &Src) -> Doc {
    let mut m = Msa::default();
    let (mut block, mut in_matrix, mut trees, mut first_tree) = (String::new(), false, 0usize, None::<String>);
    let mut blocks: Vec<String> = Vec::new();
    let mut taxa = 0usize;
    // The matrix's rows in their first block's order, for unnamed lines.
    // A comment in square brackets may run over lines.
    let mut depth = 0u32;
    for raw in text.lines() {
        let mut l = String::with_capacity(raw.len());
        let mut quoted = false;
        for c in raw.chars() {
            match c {
                '\'' if depth == 0 => {
                    quoted = !quoted;
                    l.push(c);
                }
                '[' if !quoted => depth += 1,
                ']' if !quoted => depth = depth.saturating_sub(1),
                c if depth == 0 => l.push(c),
                _ => {}
            }
        }
        let l = l.trim();
        let lower = l.to_ascii_lowercase();
        if in_matrix {
            let done = l.ends_with(';');
            let l = l.trim_end_matches(';').trim();
            if !l.is_empty() {
                // A name may be quoted (a quote in it doubled) and hold
                // spaces; unquoted, its underscores stand for them.
                let (name, seq) = match l.strip_prefix('\'') {
                    Some(q) => {
                        let bytes = q.as_bytes();
                        let mut end = 0;
                        while end < bytes.len() && (bytes[end] != b'\'' || bytes.get(end + 1) == Some(&b'\'')) {
                            end += if bytes[end] == b'\'' { 2 } else { 1 };
                        }
                        let end = end.min(q.len());
                        (q[..end].replace("\'\'", "\'"), q.get(end + 1..).unwrap_or(""))
                    }
                    None => {
                        let (name, seq) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
                        (name.replace('_', " "), seq)
                    }
                };
                // A cell of several states, `(01)` or `{01}`, is one column.
                let mut cells = String::with_capacity(seq.len());
                let mut group = false;
                for c in seq.chars() {
                    match c {
                        '(' | '{' => {
                            group = true;
                            cells.push('?');
                        }
                        ')' | '}' => group = false,
                        c if !group => cells.push(c),
                        _ => {}
                    }
                }
                m.add(name.trim(), &cells);
            }
            in_matrix = !done;
        } else if let Some(name) = lower.strip_prefix("begin ") {
            block = name.trim_end_matches(';').trim().to_string();
            if blocks.len() < 40 {
                blocks.push(block.clone());
            }
        } else if lower.starts_with("end") {
            block.clear();
        } else if lower.starts_with("matrix") && matches!(block.as_str(), "data" | "characters") && m.rows.is_empty() {
            in_matrix = true;
        } else if lower.starts_with("dimensions") {
            for part in lower.split_whitespace() {
                if let Some(v) = part.strip_prefix("ntax=") {
                    taxa = v.trim_end_matches(';').parse().unwrap_or(0);
                }
            }
        } else if lower.starts_with("format") && block != "trees" {
            if let Some(kind) = lower.split("datatype=").nth(1).and_then(|k| k.split([' ', ';']).next()) {
                doc = doc.meta("data type", kind.to_string());
            }
        } else if block == "trees" && lower.starts_with("tree ") {
            trees += 1;
            if first_tree.is_none() {
                first_tree = l.split_once('=').map(|(_, t)| t.trim().to_string());
            }
        }
    }
    if !blocks.is_empty() {
        doc = doc.meta("blocks", blocks.join(", "));
    }
    if taxa > 0 {
        doc = doc.meta("taxa said", taxa.to_string());
    }
    if trees > 0 {
        doc = doc.meta("trees", trees.to_string());
    }
    if !m.rows.is_empty() {
        if trees > 0 {
            doc = doc.note("its trees are counted; its matrix is shown");
        }
        return m.finish(doc);
    }
    match first_tree {
        // With no matrix, the first tree is the view.
        Some(t) => {
            let t = if t.ends_with(';') { t } else { format!("{t};") };
            // A rooting mark `[&R]` was a comment; what is left is Newick.
            crate::bio_tree::newick(doc, &Src::of(src.path, t.as_bytes()))
        }
        None => empty(doc, "matrix or tree"),
    }
}

/// GCG MSF: a header that names each sequence, `//`, then blocks of
/// `name residues`.
fn msf(mut doc: Doc, text: &str) -> Doc {
    let mut m = Msa::default();
    let mut body = false;
    for l in text.lines() {
        let t = l.trim();
        if t == "//" {
            body = true;
        } else if !body {
            if let Some(rest) = t.split("MSF:").nth(1) {
                let said: Vec<&str> = rest.split_whitespace().collect();
                if let Some(n) = said.first() {
                    doc = doc.meta("columns said", (*n).to_string());
                }
                if let Some(kind) = said.iter().position(|w| *w == "Type:").and_then(|i| said.get(i + 1)) {
                    doc = doc.meta("type", if *kind == "P" { "protein" } else { "nucleotide" });
                }
            }
        } else if let Some((name, seq)) = t.split_once(char::is_whitespace) {
            // A ruler line is numbers only.
            if !name.bytes().all(|c| c.is_ascii_digit()) {
                m.add(name, seq);
            }
        }
    }
    m.finish(doc)
}

/// NBRF/PIR: `>P1;name`, a line of description, then residues to `*`.
fn pir(mut doc: Doc, text: &str) -> Doc {
    let (mut rows, mut total, mut residues) = (Vec::new(), 0usize, 0u64);
    let mut entries = text.split("\n>").map(|e| e.trim_start_matches('>'));
    for e in entries.by_ref() {
        let mut lines = e.lines();
        let Some((kind, name)) = lines.next().and_then(|h| h.split_once(';')) else { continue };
        let about = lines.next().unwrap_or("").trim();
        let seq: String = lines.flat_map(|l| l.chars()).filter(|c| !c.is_whitespace() && *c != '*').collect();
        total += 1;
        residues += seq.len() as u64;
        if rows.len() < ROW_CAP {
            let what = match kind.trim() {
                "P1" => "protein",
                "F1" => "protein fragment",
                "DL" | "D1" => "DNA",
                "DC" => "DNA, circular",
                "RL" | "N1" => "RNA",
                "RC" => "RNA, circular",
                other => other,
            };
            rows.push(vec![
                clip(name.trim(), 60),
                what.to_string(),
                seq.len().to_string(),
                clip(about, 120),
                clip(&seq, SHOWN),
            ]);
        }
    }
    if total == 0 {
        return empty(doc, "entries");
    }
    doc = doc.meta("sequences", total.to_string()).meta("residues", residues.to_string());
    doc.summary = format!("{} · {total} sequences", doc.summary);
    table(doc, &["name", "kind", "length", "description", "sequence"], rows, total, "sequences")
}

/// MAF: blocks that open with `a`, each `s` line one genome's stretch.
fn maf(mut doc: Doc, text: &str) -> Doc {
    let (mut rows, mut blocks, mut seqs) = (Vec::new(), 0usize, 0usize);
    let mut sources: Vec<String> = Vec::new();
    // The block being read: score, rows, columns, its first row's place.
    let mut open: Option<(String, usize, usize, String)> = None;
    let mut shut = |b: &mut Option<(String, usize, usize, String)>, rows: &mut Vec<Vec<String>>| {
        if let Some((score, n, columns, place)) = b.take() {
            blocks += 1;
            if rows.len() < ROW_CAP {
                rows.push(vec![blocks.to_string(), score, n.to_string(), columns.to_string(), place]);
            }
        }
    };
    for l in text.lines() {
        if let Some(rest) = l.strip_prefix("##maf") {
            doc = doc.meta("header", clip(rest.trim(), 200));
        } else if l.starts_with('a') && l[1..].chars().next().is_none_or(char::is_whitespace) {
            shut(&mut open, &mut rows);
            let score = l.split_whitespace().find_map(|t| t.strip_prefix("score=")).unwrap_or("").to_string();
            open = Some((score, 0, 0, String::new()));
        } else if let (Some(rest), Some(b)) = (l.strip_prefix("s "), open.as_mut()) {
            let f: Vec<&str> = rest.split_whitespace().collect();
            if f.len() >= 6 {
                seqs += 1;
                b.1 += 1;
                b.2 = b.2.max(f[5].len());
                if b.3.is_empty() {
                    b.3 = format!("{}:{} {} ({} bases)", clip(f[0], 60), f[1], f[3], f[2]);
                }
                let genome = f[0].split('.').next().unwrap_or(f[0]).to_string();
                if !sources.contains(&genome) && sources.len() < 200 {
                    sources.push(genome);
                }
            }
        }
    }
    shut(&mut open, &mut rows);
    if blocks == 0 {
        return empty(doc, "alignment blocks");
    }
    let shown: Vec<&str> = sources.iter().take(20).map(String::as_str).collect();
    doc = doc.meta("blocks", blocks.to_string()).meta("aligned rows", seqs.to_string()).meta(
        "genomes",
        format!("{}: {}{}", sources.len(), shown.join(", "), if sources.len() > 20 { ", …" } else { "" }),
    );
    doc.summary = format!("{} · {blocks} blocks", doc.summary);
    table(doc, &["block", "score", "rows", "columns", "first row"], rows, blocks, "blocks")
}

/// XMFA: `>n:start-end strand file` heads a stretch, `=` ends a block.
fn xmfa(mut doc: Doc, text: &str) -> Doc {
    let (mut rows, mut blocks, mut stretches) = (Vec::new(), 0usize, 0usize);
    let (mut n, mut columns, mut places, mut current) = (0usize, 0usize, Vec::<String>::new(), 0usize);
    let mut files: Vec<String> = Vec::new();
    for l in text.lines() {
        if let Some(head) = l.strip_prefix('>') {
            columns = columns.max(current);
            current = 0;
            n += 1;
            stretches += 1;
            let mut t = head.split_whitespace();
            let place = t.next().unwrap_or("");
            let strand = t.next().unwrap_or("");
            if places.len() < 6 {
                places.push(format!("{place} {strand}"));
            }
            if let Some(file) = t.next().filter(|f| !files.iter().any(|x| x == f) && files.len() < 100) {
                files.push(file.rsplit(['/', '\\']).next().unwrap_or(file).to_string());
            }
        } else if l.starts_with('=') {
            columns = columns.max(current);
            blocks += 1;
            if rows.len() < ROW_CAP {
                rows.push(vec![blocks.to_string(), n.to_string(), columns.to_string(), places.join(", ")]);
            }
            (n, columns, current) = (0, 0, 0);
            places.clear();
        } else if let Some(rest) = l.strip_prefix('#') {
            if let Some((k, v)) =
                rest.split_once(char::is_whitespace).filter(|(k, _)| matches!(*k, "FormatVersion" | "SequenceCount"))
            {
                doc = doc.meta(if k == "FormatVersion" { "version" } else { "sequences said" }, v.trim());
            }
        } else {
            current += l.trim().len();
        }
    }
    // A last block may lack its `=`.
    if n > 0 {
        blocks += 1;
        if rows.len() < ROW_CAP {
            rows.push(vec![blocks.to_string(), n.to_string(), columns.max(current).to_string(), places.join(", ")]);
        }
    }
    if blocks == 0 {
        return empty(doc, "alignment blocks");
    }
    doc = doc.meta("blocks", blocks.to_string()).meta("aligned stretches", stretches.to_string());
    if !files.is_empty() {
        doc = doc.meta("genomes", format!("{}: {}", files.len(), files.join(", ")));
    }
    doc.summary = format!("{} · {blocks} blocks", doc.summary);
    table(doc, &["block", "stretches", "columns", "places (sequence:start-end strand)"], rows, blocks, "blocks")
}

#[cfg(test)]
mod tests {
    use crate::schema::Body;
    use crate::sci::lab::{id, meta, open, table};

    /// The alignment's facts and first row.
    fn facts(doc: &crate::schema::Doc) -> (String, String, Vec<String>) {
        (meta(doc, "sequences").to_string(), meta(doc, "columns").to_string(), table(doc).1[0].clone())
    }

    #[test]
    fn clustal_stockholm_and_msf_read_their_blocks() {
        let aln = "CLUSTAL W (1.83) multiple sequence alignment\n\n\
            seqA   ACGT-ACGTA 10\nseqB   ACGTTACG-A 9\n       **** ***.*\n\n\
            seqA   GG-C\nseqB   GGTC\n       ** *\n";
        let doc = open("small.aln", aln);
        assert_eq!(doc.format, "clustal");
        assert_eq!(
            facts(&doc),
            ("2".into(), "14".into(), vec!["seqA".into(), "12".into(), "2".into(), "ACGT-ACGTAGG-C".into()])
        );
        assert_eq!((meta(&doc, "kind"), meta(&doc, "columns all alike")), ("nucleotide", "11 (78.6 %)"));
        assert_eq!(id("small.txt", aln), "clustal");
        let sth = "# STOCKHOLM 1.0\n#=GF ID   CBS\n#=GF AC   PF00571\n#=GS a/1-4 AC P1\na/1-4  MKV.L\nb/1-4  MRVAL\n#=GC SS_cons  HHHHH\n//\n# STOCKHOLM 1.0\nc  AA\n//\n";
        let doc = open("seed.sth", sth);
        assert_eq!(doc.format, "stockholm");
        assert_eq!(facts(&doc), ("2".into(), "5".into(), vec!["a/1-4".into(), "4".into(), "1".into(), "MKV.L".into()]));
        assert_eq!(
            (meta(&doc, "family"), meta(&doc, "accession"), meta(&doc, "alignments"), meta(&doc, "kind")),
            ("CBS", "PF00571", "2", "protein")
        );
        let msf = "!!AA_MULTIPLE_ALIGNMENT 1.0\n\n small.msf  MSF: 8  Type: P  Check: 1 ..\n\n Name: one  Len: 8  Check: 1  Weight: 1.0\n Name: two  Len: 8  Check: 2  Weight: 1.0\n\n//\n\n         1      8\none  MKVL ..AA\ntwo  MKIL GGAA\n";
        let doc = open("small.msf", msf);
        assert_eq!(doc.format, "msf");
        assert_eq!(
            facts(&doc),
            ("2".into(), "8".into(), vec!["one".into(), "6".into(), "2".into(), "MKVL..AA".into()])
        );
        assert_eq!(id("small.txt", msf), "msf");
    }

    #[test]
    fn phylip_reads_every_way_it_is_written() {
        let want =
            ("2".to_string(), "8".to_string(), vec!["Alpha".to_string(), "8".into(), "0".into(), "ACGTACGT".into()]);
        for text in [
            " 2 8\nAlpha     ACGT ACGT\nBeta      ACGA ACGA\n",
            " 2 8\nAlpha     ACGT\nBeta      ACGA\n\nACGT\nACGA\n",
            " 2 8\nAlpha     ACGT\nACGT\nBeta      ACGA\nACGA\n",
            "2 8\nAlpha ACGTACGT\nBeta ACGAACGA\n",
        ] {
            let doc = open("two.phy", text);
            assert_eq!(doc.format, "phylip", "{text}");
            assert_eq!(facts(&doc), want, "{text}");
        }
        // The strict form: a name of ten columns, residues at once.
        let doc = open("strict.phy", " 2 6\nHomo sapieACGTAC\nPan paniscACGTAA\n");
        assert_eq!(table(&doc).1[0][..2], ["Homo sapie", "6"]);
        assert!(matches!(open("bad.phy", "x y\n").body, Body::None));
    }

    #[test]
    fn nexus_shows_its_matrix_or_its_first_tree() {
        let nex = "#NEXUS\n[a comment]\nbegin taxa;\n dimensions ntax=2;\n taxlabels one two;\nend;\n\
            begin characters;\n dimensions nchar=6;\n format datatype=dna gap=-;\n matrix\n one   ACG-AC\n 'two b' ACGTAC\n ;\nend;\n";
        let doc = open("data.nex", nex);
        assert_eq!(doc.format, "nexus");
        assert_eq!(facts(&doc), ("2".into(), "6".into(), vec!["one".into(), "5".into(), "1".into(), "ACG-AC".into()]));
        assert_eq!(
            (meta(&doc, "blocks"), meta(&doc, "data type"), meta(&doc, "taxa said")),
            ("taxa, characters", "dna", "2")
        );
        assert_eq!(table(&doc).1[1][0], "two b");
        // Interleaved: a name quoted in one block, underscored in the next.
        let twice = "#NEXUS\nbegin data;\nmatrix\n'it''s [a] b'  ACG\none ACG\n\nit's_[a]_b TTT\none TTT\n;\nend;\n";
        let doc = open("twice.nex", twice);
        assert_eq!(
            facts(&doc),
            ("2".into(), "6".into(), vec!["it's [a] b".into(), "6".into(), "0".into(), "ACGTTT".into()])
        );
        let trees = "#NEXUS\nbegin trees;\n tree one = [&R] ((A:1,B:2):1,C:3);\n tree two = (A,B,C);\nend;\n";
        let doc = open("trees.nex", trees);
        assert_eq!((meta(&doc, "trees"), meta(&doc, "leaves")), ("2", "3"));
        assert!(matches!(doc.body, Body::Tree { .. }));
    }

    #[test]
    fn pir_maf_and_xmfa_list_what_they_hold() {
        let pir = ">P1;CRAB_ANAPL\nALPHA CRYSTALLIN B CHAIN.\n  MDITIHNPLI RRPLFSWLAP\n  SRIFDQIFGE*\n>DL;X1\nA gene.\nACGT*\n";
        let doc = open("two.pir", pir);
        assert_eq!(doc.format, "pir");
        let (_, rows, total) = table(&doc);
        assert_eq!((total, meta(&doc, "residues")), (2, "34"));
        assert_eq!(
            rows[0],
            ["CRAB_ANAPL", "protein", "30", "ALPHA CRYSTALLIN B CHAIN.", "MDITIHNPLIRRPLFSWLAPSRIFDQIFGE"]
        );
        assert_eq!(rows[1][1], "DNA");
        let maf = "##maf version=1 scoring=tba.v8\n\na score=23262.0\ns hg18.chr7    27578828 6 + 158545518 AAAGGG\ns panTro1.chr6 28741140 6 + 161576975 AAAGGG\n\na score=5062.0\ns hg18.chr7    27699739 4 + 158545518 TAAA\n";
        let doc = open("small.maf", maf);
        assert_eq!(doc.format, "maf");
        assert_eq!(
            (meta(&doc, "blocks"), meta(&doc, "aligned rows"), meta(&doc, "genomes")),
            ("2", "3", "2: hg18, panTro1")
        );
        assert_eq!(table(&doc).1[0], ["1", "23262.0", "2", "6", "hg18.chr7:27578828 + (6 bases)"]);
        let xmfa = "#FormatVersion Mauve1\n#SequenceCount 2\n> 1:1-8 + a.fa\nACGTACGT\n> 2:5-12 - b.fa\nACGTAC-T\n=\n> 1:20-23 + a.fa\nACGT\n=\n";
        let doc = open("small.xmfa", xmfa);
        assert_eq!(doc.format, "xmfa");
        assert_eq!(
            (meta(&doc, "blocks"), meta(&doc, "aligned stretches"), meta(&doc, "genomes")),
            ("2", "3", "2: a.fa, b.fa")
        );
        assert_eq!(table(&doc).1[0], ["1", "2", "8", "1:1-8 +, 2:5-12 -"]);
        assert_eq!(meta(&open("open.xmfa", "> 1:1-4 + a.fa\nACGT\n=\n> 1:9-12 + a.fa\nACGT\n"), "blocks"), "2");
    }
}
