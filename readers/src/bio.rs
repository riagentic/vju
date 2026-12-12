//! Biology: sequences and reads, alignments and variants, features,
//! trees and structures.
//!
//! This module reads the sequence files (FASTA and its index, FASTQ,
//! 2bit, GenBank and EMBL records); `bio_align` the alignments,
//! variants and features, `bio_tree` the trees, `bio_struct` the
//! structures.

use crate::plot::{num, rd};
use crate::schema::{Body, Doc};
use crate::sci::{Src, table};

/// The formats this module and its companions read.
pub(crate) const IDS: &[&str] = &[
    "fasta", "fastq", "fai", "twobit", "sam", "bam", "vcfv", "bed", "gff", "gtf", "genbank", "embl", "newick", "pdb",
    "mmcif",
];

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    use crate::{bio_align as a, bio_struct as s};
    match id {
        "fasta" => fasta(doc, src),
        "fastq" => fastq(doc, src),
        "fai" => fai(doc, src),
        "twobit" => twobit(doc, src),
        "genbank" | "embl" => records(doc, src, id == "embl"),
        "sam" => a::sam(doc, src),
        "bam" => a::bam(doc, src),
        "vcfv" => a::vcf(doc, src),
        "bed" => a::bed(doc, src),
        "gff" | "gtf" => a::gff(doc, src),
        "newick" => crate::bio_tree::newick(doc, src),
        "pdb" => s::pdb(doc, src),
        _ => s::mmcif(doc, src),
    }
}

/// At most `n` chars of `s`, an ellipsis when it was longer: a read of
/// 50 000 bases is one cell of a table.
pub(crate) fn clip(s: &str, n: usize) -> String {
    if s.len() <= n { s.to_string() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}

/// The lines of a file's bytes, their `\r` dropped.
pub(crate) fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|b| *b == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l))
}

/// `part` of `whole` as a percentage with one decimal.
pub(crate) fn pct(part: u64, whole: u64) -> String {
    if whole == 0 { "0 %".into() } else { format!("{:.1} %", part as f64 * 100.0 / whole as f64) }
}

/// The words of a file that holds none of what its format promises.
pub(crate) fn empty(doc: Doc, what: &str) -> Doc {
    doc.note(format!("no {what} in it")).body(Body::None)
}

/// The lengths of a file's sequences: their count and sum always, each
/// one only up to [`Lengths::KEEP`] (the median and N50 need them all).
#[derive(Default)]
pub(crate) struct Lengths {
    pub count: u64,
    pub sum: u64,
    pub min: u64,
    pub max: u64,
    kept: Vec<u32>,
}

impl Lengths {
    /// The most lengths kept: 64 MB of them.
    const KEEP: usize = 16_000_000;

    pub fn push(&mut self, n: u64) {
        self.min = if self.count == 0 { n } else { self.min.min(n) };
        self.max = self.max.max(n);
        self.count += 1;
        self.sum += n;
        if self.kept.len() < Self::KEEP {
            self.kept.push(n.min(u64::from(u32::MAX)) as u32);
        }
    }

    /// The median and the N50 (the length at which half of all residues
    /// are in sequences that long or longer), when every length was kept.
    pub fn median_n50(&mut self) -> Option<(u64, u64)> {
        if self.count == 0 || self.kept.len() as u64 != self.count {
            return None;
        }
        self.kept.sort_unstable();
        let median = u64::from(self.kept[self.kept.len() / 2]);
        let mut run = 0u64;
        let n50 = self.kept.iter().rev().find(|l| {
            run += u64::from(**l);
            run * 2 >= self.sum
        })?;
        Some((median, u64::from(*n50)))
    }

    /// The count, total and spread as facts.
    pub fn facts(&mut self, mut doc: Doc, things: &str, units: &str) -> Doc {
        doc = doc.meta(things, self.count.to_string()).meta(units, self.sum.to_string());
        if self.count > 0 {
            let mean = num((self.sum as f64 / self.count as f64 * 10.0).round() / 10.0);
            doc = doc.meta("length", format!("{} … {} (mean {mean})", self.min, self.max));
            if let Some((median, n50)) = self.median_n50() {
                doc = doc.meta("median length", median.to_string()).meta("N50", n50.to_string());
            }
        }
        doc
    }
}

/// What one sequence is made of.
#[derive(Default, Clone, Copy)]
struct Comp {
    /// Residues: letters and stops, gaps left out.
    len: u64,
    gc: u64,
    /// A, C, G, T, U and N.
    nuc: u64,
    gaps: u64,
}

impl Comp {
    fn add(&mut self, line: &[u8]) {
        for b in line {
            match b.to_ascii_uppercase() {
                b'G' | b'C' => {
                    self.gc += 1;
                    self.nuc += 1;
                    self.len += 1;
                }
                b'A' | b'T' | b'U' | b'N' => {
                    self.nuc += 1;
                    self.len += 1;
                }
                b'-' | b'.' => self.gaps += 1,
                b'A'..=b'Z' | b'*' => self.len += 1,
                _ => {}
            }
        }
    }

    fn merge(&mut self, o: &Comp) {
        self.len += o.len;
        self.gc += o.gc;
        self.nuc += o.nuc;
        self.gaps += o.gaps;
    }

    /// Nine residues in ten are nucleotide codes.
    fn nucleotide(&self) -> bool {
        self.len > 0 && self.nuc * 10 >= self.len * 9
    }
}

// ---- FASTA ----

fn fasta(mut doc: Doc, src: &Src) -> Doc {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut lengths, mut all) = (Lengths::default(), Comp::default());
    // The record being read: its header line and what its lines add up to.
    let mut open: Option<(String, Comp)> = None;
    let mut close = |open: &mut Option<(String, Comp)>, rows: &mut Vec<Vec<String>>| {
        let Some((head, c)) = open.take() else { return };
        lengths.push(c.len);
        all.merge(&c);
        if rows.len() < crate::schema::ROW_CAP {
            let (id, description) = head.split_once(char::is_whitespace).unwrap_or((&head, ""));
            let kind = if c.nucleotide() { pct(c.gc, c.nuc) } else { "protein".to_string() };
            rows.push(vec![id.to_string(), description.trim().to_string(), c.len.to_string(), kind]);
        }
    };
    for line in lines(src.bytes) {
        match line.first() {
            Some(b'>') => {
                close(&mut open, &mut rows);
                open = Some((String::from_utf8_lossy(&line[1..]).trim().to_string(), Comp::default()));
            }
            Some(b';') | None => {}
            Some(_) => {
                if let Some((_, c)) = &mut open {
                    c.add(line);
                }
            }
        }
    }
    close(&mut open, &mut rows);
    if lengths.count == 0 {
        return empty(doc, "sequences");
    }
    let nucleotide = all.nucleotide();
    doc = lengths.facts(doc, "sequences", "residues");
    doc = doc.meta("kind", if nucleotide { "nucleotide" } else { "protein" });
    if nucleotide {
        doc = doc.meta("GC content", pct(all.gc, all.nuc));
    }
    if all.gaps > 0 {
        doc = doc.meta("gaps", format!("{} (an alignment: lengths count residues only)", all.gaps));
    }
    table(
        doc,
        &["id", "description", "length", if nucleotide { "GC" } else { "kind" }],
        rows,
        lengths.count as usize,
        "sequences",
    )
}

// ---- FASTQ ----

fn fastq(mut doc: Doc, src: &Src) -> Doc {
    let mut rows = Vec::new();
    let (mut lengths, mut comp) = (Lengths::default(), Comp::default());
    // The lowest and highest quality char, and their sum over all bases.
    let (mut qlo, mut qhi, mut qsum) = (u8::MAX, 0u8, 0u64);
    let mut it = lines(src.bytes);
    while let Some(head) = it.next() {
        if head.is_empty() {
            continue;
        }
        // The bases run to the line of the `+`; the qualities are as many
        // as the bases, however the two are wrapped (a quality line may
        // begin with `@` or `+`).
        let (mut seq, mut plus) = (Vec::new(), false);
        if head[0] == b'@' {
            for line in it.by_ref() {
                plus = line.first() == Some(&b'+');
                if plus {
                    break;
                }
                seq.extend_from_slice(line);
            }
        }
        if !plus {
            doc = doc
                .note(format!("read {} is not @id, bases, + and qualities: reading stopped there", lengths.count + 1));
            break;
        }
        let mut qual = it.next().unwrap_or_default().to_vec();
        while qual.len() < seq.len() {
            let Some(line) = it.next() else { break };
            qual.extend_from_slice(line);
        }
        if qual.len() != seq.len() {
            doc = doc.note(format!(
                "read {} has {} bases and {} qualities: reading stopped there",
                lengths.count + 1,
                seq.len(),
                qual.len()
            ));
            break;
        }
        let (seq, qual) = (&seq[..], &qual[..]);
        lengths.push(seq.len() as u64);
        comp.add(seq);
        let sum: u64 = qual.iter().map(|q| u64::from(*q)).sum();
        qsum += sum;
        for q in qual {
            qlo = qlo.min(*q);
            qhi = qhi.max(*q);
        }
        if rows.len() < crate::schema::ROW_CAP {
            let name = String::from_utf8_lossy(&head[1..]);
            let (id, description) = name.split_once(char::is_whitespace).unwrap_or((&name, ""));
            rows.push(vec![
                id.to_string(),
                description.to_string(),
                seq.len().to_string(),
                // The offset is not known until every read is seen.
                if qual.is_empty() { String::new() } else { format!("{:.1}", sum as f64 / qual.len() as f64) },
                clip(&String::from_utf8_lossy(seq), 80),
            ]);
        }
    }
    if lengths.count == 0 {
        return empty(doc, "reads");
    }
    doc = lengths.facts(doc, "reads", "bases").meta("GC content", pct(comp.gc, comp.nuc));
    if qhi >= qlo {
        // Phred+33 reaches down to `!`; the old Illumina scales start at 59.
        let (offset, name) = match qlo {
            0..=58 => (33.0, "Phred+33 (Sanger, Illumina 1.8+)"),
            59..=63 => (64.0, "Solexa+64"),
            _ => (64.0, "Phred+64 (Illumina 1.3–1.7)"),
        };
        for row in &mut rows {
            if let Ok(mean) = row[3].parse::<f64>() {
                row[3] = format!("{:.1}", mean - offset);
            }
        }
        doc = doc
            .meta("quality encoding", format!("{name}: chars {:?} … {:?}", qlo as char, qhi as char))
            .meta("mean quality", format!("Q{:.1}", qsum as f64 / lengths.sum.max(1) as f64 - offset));
    }
    table(doc, &["read", "description", "length", "mean Q", "bases"], rows, lengths.count as usize, "reads")
}

// ---- FASTA index ----

fn fai(doc: Doc, src: &Src) -> Doc {
    let text = src.text();
    let (mut rows, mut total, mut bases) = (Vec::new(), 0usize, 0u64);
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let f: Vec<&str> = line.split('\t').collect();
        total += 1;
        bases += f.get(1).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        if rows.len() < crate::schema::ROW_CAP {
            rows.push((0..5).map(|i| f.get(i).unwrap_or(&"").to_string()).collect());
        }
    }
    if total == 0 {
        return empty(doc, "index lines");
    }
    let doc = doc.meta("sequences", total.to_string()).meta("residues", bases.to_string());
    table(doc, &["name", "length", "offset", "bases per line", "bytes per line"], rows, total, "sequences")
}

// ---- 2bit ----

fn twobit(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let le = b.starts_with(b"\x43\x27\x41\x1a");
    let Some(count) = rd::u32(b, 8, le) else { return empty(doc, "header") };
    let (mut rows, mut at, mut total, mut read) = (Vec::new(), 16usize, 0u64, 0usize);
    // The index: a name and its record's offset, one after another.
    for _ in 0..count {
        let Some(n) = rd::u8(b, at) else { break };
        let (name, Some(offset)) = (rd::text(b, at + 1, n as usize), rd::u32(b, at + 1 + n as usize, le)) else {
            break;
        };
        at += 5 + n as usize;
        read += 1;
        let offset = offset as usize;
        let Some(size) = rd::u32(b, offset, le) else { continue };
        total += u64::from(size);
        if rows.len() >= crate::schema::ROW_CAP {
            continue;
        }
        // A record: its size, its runs of N, its soft-masked runs.
        let runs = |at: usize| -> Option<(u64, usize)> {
            let n = rd::u32(b, at, le)? as usize;
            let sizes = rd::bytes(b, at.checked_add(4)?.checked_add(n.checked_mul(4)?)?, n.checked_mul(4)?)?;
            let sum = sizes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u64::from(if le { u32::from_le_bytes(*c) } else { u32::from_be_bytes(*c) }))
                .sum();
            Some((sum, at + 4 + n * 8))
        };
        let (unknown, masked) = match runs(offset + 4) {
            Some((n, next)) => (n.to_string(), runs(next).map(|(m, _)| m.to_string()).unwrap_or_default()),
            None => Default::default(),
        };
        rows.push(vec![name, size.to_string(), unknown, masked]);
    }
    doc = doc
        .meta("sequences", count.to_string())
        .meta("bases", total.to_string())
        .meta("byte order", if le { "little-endian" } else { "big-endian" });
    if read < count as usize {
        doc = doc.note(format!("the index ends after {read} of {count} sequences"));
    }
    table(doc, &["name", "bases", "unknown (N)", "soft-masked"], rows, read, "sequences")
}

// ---- GenBank and EMBL ----

/// One entry of a flat file.
#[derive(Default)]
struct Entry {
    name: String,
    /// The length its first line states, with its unit (`368 bp`).
    length: String,
    /// Molecule, topology, division, date: what else the first line says.
    kind: String,
    definition: String,
    accession: String,
    organism: String,
    lineage: String,
    references: usize,
    /// `(key, location, label)`, at most the row cap of them.
    features: Vec<[String; 3]>,
    feature_total: usize,
    /// Letters counted in the sequence itself.
    sequence: u64,
}

/// A feature's name for a person: its gene, product or tag.
fn label(qualifiers: &str) -> String {
    for key in ["/gene=", "/product=", "/locus_tag=", "/organism=", "/note=", "/label=", "/standard_name="] {
        if let Some(at) = qualifiers.find(key) {
            let v = &qualifiers[at + key.len()..];
            let v = match v.strip_prefix('"') {
                Some(q) => q.split('"').next().unwrap_or(q),
                None => v.split(" /").next().unwrap_or(v),
            };
            return v.trim().to_string();
        }
    }
    String::new()
}

/// A flat file's entries: GenBank's keywords in columns 1–12, EMBL's
/// two-letter line codes.
fn entries(text: &str, embl: bool) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut e = Entry::default();
    // Which multi-line field the next continuation line belongs to.
    let mut field = "";
    // The feature being read: `(key, location, qualifiers)`.
    let mut feature: Option<[String; 3]> = None;
    let shut = |e: &mut Entry, feature: &mut Option<[String; 3]>| {
        if let Some([key, location, q]) = feature.take() {
            e.feature_total += 1;
            if e.features.len() < crate::schema::ROW_CAP {
                e.features.push([key, location, label(&q)]);
            }
        }
    };
    let join = |to: &mut String, more: &str| {
        if !to.is_empty() {
            to.push(' ');
        }
        to.push_str(more.trim());
    };
    for line in text.lines() {
        if line.starts_with("//") {
            shut(&mut e, &mut feature);
            out.push(std::mem::take(&mut e));
            field = "";
            continue;
        }
        // (keyword, the rest) in either dialect; a feature line's key
        // sits at column 6, its location or qualifier at column 22.
        let (key, rest) = if embl {
            (line.get(..2).unwrap_or(line), line.get(5..).unwrap_or(""))
        } else {
            (line.get(..12).unwrap_or(line).trim(), line.get(12..).unwrap_or(""))
        };
        let feature_line = if embl { key == "FT" } else { field == "FEATURES" && line.starts_with(' ') };
        if feature_line {
            let (k, v) = (line.get(5..21).unwrap_or("").trim(), line.get(21..).unwrap_or("").trim());
            if !k.is_empty() {
                shut(&mut e, &mut feature);
                feature = Some([k.to_string(), v.to_string(), String::new()]);
            } else if let Some(f) = &mut feature {
                // A location runs on until the first qualifier.
                if f[2].is_empty() && !v.starts_with('/') {
                    f[1].push_str(v);
                } else {
                    join(&mut f[2], v);
                }
            }
            continue;
        }
        if field == "ORIGIN" && (line.starts_with(' ') || embl && key.trim().is_empty()) {
            e.sequence += line.bytes().filter(u8::is_ascii_alphabetic).count() as u64;
            continue;
        }
        match (embl, key) {
            (false, "LOCUS") => {
                let mut w = rest.split_whitespace();
                e.name = w.next().unwrap_or("").to_string();
                e.length = format!("{} {}", w.next().unwrap_or(""), w.next().unwrap_or("")).trim().to_string();
                e.kind = w.collect::<Vec<_>>().join(" ");
            }
            (true, "ID") => {
                let mut w = rest.split(';').map(str::trim);
                e.name = w.next().unwrap_or("").to_string();
                let parts: Vec<&str> = w.collect();
                if let Some((len, kind)) = parts.split_last() {
                    e.length = len.trim_end_matches('.').to_lowercase();
                    e.kind = kind.iter().filter(|k| !k.starts_with("SV")).copied().collect::<Vec<_>>().join(" ");
                }
            }
            (false, "DEFINITION") | (true, "DE") => {
                join(&mut e.definition, rest);
                field = "DEFINITION";
            }
            (false, "ACCESSION") | (true, "AC") => join(&mut e.accession, rest.trim_end_matches(';')),
            (false, "VERSION") => e.accession = rest.trim().to_string(),
            (false, "ORGANISM") | (true, "OS") => {
                join(&mut e.organism, rest);
                field = "ORGANISM";
            }
            (true, "OC") => join(&mut e.lineage, rest),
            (false, "REFERENCE") | (true, "RN") => {
                e.references += 1;
                field = "";
            }
            (false, "FEATURES") => field = "FEATURES",
            (false, "ORIGIN") | (true, "SQ") => {
                shut(&mut e, &mut feature);
                field = "ORIGIN";
            }
            (false, "") if field == "DEFINITION" => join(&mut e.definition, rest),
            (false, "") if field == "ORGANISM" => join(&mut e.lineage, rest),
            (false, k) if !k.is_empty() => field = "",
            _ => {}
        }
    }
    shut(&mut e, &mut feature);
    if !e.name.is_empty() {
        out.push(e);
    }
    out.retain(|e| !e.name.is_empty());
    out
}

fn records(mut doc: Doc, src: &Src, embl: bool) -> Doc {
    let text = src.text();
    let mut all = entries(&text, embl);
    if all.is_empty() {
        return empty(doc, "records");
    }
    // Many entries: a table of them. One: its features.
    if all.len() > 1 {
        let features: usize = all.iter().map(|e| e.feature_total).sum();
        doc = doc.meta("records", all.len().to_string()).meta("features", features.to_string());
        let total = all.len();
        let rows = all
            .drain(..)
            .take(crate::schema::ROW_CAP)
            .map(|e| vec![e.name, e.length, e.kind, e.definition, e.organism, e.feature_total.to_string()])
            .collect();
        return table(doc, &["record", "length", "kind", "definition", "organism", "features"], rows, total, "records");
    }
    let e = all.remove(0);
    for (k, v) in [
        ("record", &e.name),
        ("length", &e.length),
        ("kind", &e.kind),
        ("definition", &e.definition),
        ("accession", &e.accession),
        ("organism", &e.organism),
        ("lineage", &e.lineage),
    ] {
        if !v.is_empty() {
            doc = doc.meta(k, v.as_str());
        }
    }
    if e.references > 0 {
        doc = doc.meta("references", e.references.to_string());
    }
    if e.sequence > 0 {
        doc = doc.meta("sequence", format!("{} letters in the file", e.sequence));
    }
    // Which kinds of feature, most frequent first.
    let mut kinds: Vec<(String, usize)> = Vec::new();
    for f in &e.features {
        match kinds.iter_mut().find(|k| k.0 == f[0]) {
            Some(k) => k.1 += 1,
            None => kinds.push((f[0].clone(), 1)),
        }
    }
    kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
    if !kinds.is_empty() {
        let list: Vec<String> = kinds.iter().take(16).map(|(k, n)| format!("{k} {n}")).collect();
        doc = doc.meta("features", format!("{}: {}", e.feature_total, list.join(", ")));
    }
    let total = e.feature_total;
    let rows = e.features.into_iter().map(Vec::from).collect();
    table(doc, &["feature", "location", "name"], rows, total, "features")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sci::lab;

    #[test]
    fn a_fasta_lists_its_sequences_with_length_gc_and_n50() {
        let doc = lab::open("genome.txt", ">chr1 first\nACGT\nACGTNN\n>chr2\nGGGGCC\n\n>chr3 third one\nAT\n");
        assert_eq!(doc.format, "fasta");
        let (columns, rows, total) = lab::table(&doc);
        assert_eq!(columns, ["id", "description", "length", "GC"]);
        assert_eq!(total, 3);
        assert_eq!(rows[0], ["chr1", "first", "10", "40.0 %"]);
        assert_eq!(rows[1], ["chr2", "", "6", "100.0 %"]);
        assert_eq!(rows[2], ["chr3", "third one", "2", "0.0 %"]);
        assert_eq!(lab::meta(&doc, "sequences"), "3");
        assert_eq!(lab::meta(&doc, "residues"), "18");
        // 10 of 18 residues are in the longest: N50 is its length.
        assert_eq!(lab::meta(&doc, "N50"), "10");
        assert_eq!(lab::meta(&doc, "median length"), "6");
        assert_eq!(lab::meta(&doc, "GC content"), "55.6 %");
        assert_eq!(lab::meta(&doc, "kind"), "nucleotide");
    }

    #[test]
    fn a_protein_fasta_and_an_aligned_one_say_what_they_are() {
        let doc = lab::open("p.faa", ">sp|P69905|HBA_HUMAN Hemoglobin\nMVLSPADKTNVKAAWGKVGAHAGEYGAEALERMF\n");
        let (_, rows, _) = lab::table(&doc);
        assert_eq!(rows[0], ["sp|P69905|HBA_HUMAN", "Hemoglobin", "34", "protein"]);
        assert_eq!(lab::meta(&doc, "kind"), "protein");
        let doc = lab::open("a.a2m", ">s1\nAC--GT\n>s2\nACTTGT\n");
        assert_eq!(doc.format, "fasta");
        assert!(lab::meta(&doc, "gaps").starts_with("2 "));
        assert_eq!(lab::table(&doc).1[0][2], "4");
        // Prose that starts with `>` is no FASTA.
        assert_eq!(lab::id("mail.txt", "> quoted reply\nHello there\n"), "txt");
        assert!(matches!(lab::open("empty.fasta", "\n").body, Body::None));
    }

    #[test]
    fn a_gzipped_fasta_opens_as_its_sequences() {
        use std::io::Write as _;
        let mut w = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        w.write_all(b">one\nACGTACGT\n").unwrap();
        let doc = lab::open("one.fa.gz", w.finish().unwrap());
        assert_eq!(doc.format, "fasta");
        assert_eq!(lab::table(&doc).1[0][2], "8");
    }

    /// Bases and qualities may wrap, and a quality line may begin with
    /// `@` or `+`.
    #[test]
    fn a_wrapped_fastq_reads_as_its_reads() {
        let doc = lab::open("w.fastq", "@r1\nACGT\nAC\n+\n@III\n+I\n@r2\nGG\n+r2\nII\n");
        let (_, rows, total) = lab::table(&doc);
        assert_eq!((total, rows[0][2].as_str(), rows[1][0].as_str()), (2, "6", "r2"));
        let doc = lab::open("cut.fastq", "@r1\nACGT\n+\nIIII\n@r2\nGG\n+\nI");
        assert_eq!(lab::table(&doc).2, 1);
        assert!(doc.notes[0].contains("read 2 has 2 bases and 1 qualities"), "{:?}", doc.notes);
    }

    #[test]
    fn a_fastq_lists_its_reads_and_guesses_the_quality_scale() {
        let doc = lab::open("reads.fq", "@r1 lane1\nACGT\n+\nIIII\n@r2\nGGCCAT\n+r2\n!!!!II\n");
        assert_eq!(doc.format, "fastq");
        let (_, rows, total) = lab::table(&doc);
        assert_eq!(total, 2);
        // `I` is Q40 and `!` Q0 on Phred+33.
        assert_eq!(rows[0], ["r1", "lane1", "4", "40.0", "ACGT"]);
        assert_eq!(rows[1][3], "13.3");
        assert_eq!(lab::meta(&doc, "bases"), "10");
        assert_eq!(lab::meta(&doc, "length"), "4 … 6 (mean 5)");
        assert_eq!(lab::meta(&doc, "GC content"), "60.0 %");
        assert!(lab::meta(&doc, "quality encoding").starts_with("Phred+33"));
        assert_eq!(lab::meta(&doc, "mean quality"), "Q24.0");
        // The old Illumina scale: `h` is Q40 on Phred+64.
        let old = lab::open("old.fastq", "@r\nACGT\n+\nhhhh\n");
        assert!(lab::meta(&old, "quality encoding").starts_with("Phred+64"));
        assert_eq!(lab::table(&old).1[0][3], "40.0");
        // A broken read stops the reading and says where.
        let broken = lab::open("b.fastq", "@r\nACGT\n+\nIIII\nnot a read\nx\ny\nz\n");
        assert!(broken.notes.iter().any(|n| n.contains("read 2")), "{:?}", broken.notes);
        assert_eq!(lab::table(&broken).2, 1);
    }

    #[test]
    fn a_fasta_index_and_a_2bit_list_their_sequences() {
        let doc = lab::open("g.fa.fai", "chr1\t1000\t6\t60\t61\nchr2\t500\t1030\t60\t61\n");
        assert_eq!(doc.format, "fai");
        assert_eq!(lab::meta(&doc, "residues"), "1500");
        assert_eq!(lab::table(&doc).1[1], ["chr2", "500", "1030", "60", "61"]);

        // One sequence of 10 bases: a run of 3 N, a masked run of 4.
        let mut b = Vec::new();
        for v in [0x1A41_2743u32, 0, 1, 0] {
            b.extend(v.to_le_bytes());
        }
        b.extend([4]);
        b.extend(b"chrT");
        b.extend(25u32.to_le_bytes());
        for v in [10u32, 1, 2, 3, 1, 5, 4, 0] {
            b.extend(v.to_le_bytes());
        }
        b.extend([0u8; 3]);
        let doc = lab::open("g.2bit", &b);
        assert_eq!(doc.format, "twobit");
        assert_eq!(lab::table(&doc).1[0], ["chrT", "10", "3", "4"]);
        assert_eq!(lab::meta(&doc, "bases"), "10");
        // A cut file keeps what it could read.
        let cut = lab::open("cut.2bit", &b[..20]);
        assert!(cut.notes.iter().any(|n| n.contains("0 of 1")), "{:?}", cut.notes);
    }

    const GENBANK: &str = "LOCUS       AB000263                 368 bp    mRNA    linear   PRI 05-FEB-1999
DEFINITION  Homo sapiens mRNA for prepro cortistatin like peptide, complete
            cds.
ACCESSION   AB000263
VERSION     AB000263.1
SOURCE      Homo sapiens (human)
  ORGANISM  Homo sapiens
            Eukaryota; Metazoa; Chordata; Craniata; Vertebrata;
            Mammalia; Primates; Hominidae; Homo.
REFERENCE   1  (bases 1 to 368)
  AUTHORS   Someone,A.
FEATURES             Location/Qualifiers
     source          1..368
                     /organism=\"Homo sapiens\"
                     /mol_type=\"mRNA\"
     CDS             join(1..100,
                     150..368)
                     /gene=\"CORT\"
                     /product=\"cortistatin\"
     gene            1..368
                     /gene=\"CORT\"
ORIGIN
        1 acaagatgcc attgtccccc ggcctcctgc
       31 tgctgctgct
//
";

    #[test]
    fn a_genbank_record_shows_its_features_and_what_it_is() {
        let doc = lab::open("cort.gbk", GENBANK);
        assert_eq!(doc.format, "genbank");
        assert_eq!(lab::meta(&doc, "record"), "AB000263");
        assert_eq!(lab::meta(&doc, "length"), "368 bp");
        assert_eq!(lab::meta(&doc, "kind"), "mRNA linear PRI 05-FEB-1999");
        assert_eq!(
            lab::meta(&doc, "definition"),
            "Homo sapiens mRNA for prepro cortistatin like peptide, complete cds."
        );
        assert_eq!(lab::meta(&doc, "accession"), "AB000263.1");
        assert_eq!(lab::meta(&doc, "organism"), "Homo sapiens");
        assert!(lab::meta(&doc, "lineage").ends_with("Hominidae; Homo."));
        assert_eq!(lab::meta(&doc, "sequence"), "40 letters in the file");
        assert_eq!(lab::meta(&doc, "features"), "3: source 1, CDS 1, gene 1");
        let (_, rows, total) = lab::table(&doc);
        assert_eq!(total, 3);
        assert_eq!(rows[0], ["source", "1..368", "Homo sapiens"]);
        assert_eq!(rows[1], ["CDS", "join(1..100,150..368)", "CORT"]);
        // Two records: a table of them.
        let two = lab::open("two.gb.txt", format!("{GENBANK}{}", GENBANK.replace("AB000263", "AB000264")));
        assert_eq!(two.format, "genbank");
        let (_, rows, total) = lab::table(&two);
        assert_eq!((total, rows[1][0].as_str(), rows[1][5].as_str()), (2, "AB000264", "3"));
    }

    #[test]
    fn an_embl_record_reads_the_same() {
        let embl = "ID   X56734; SV 1; linear; mRNA; STD; PLN; 1859 BP.
XX
AC   X56734; S46826;
XX
DE   Trifolium repens mRNA for non-cyanogenic beta-glucosidase
XX
OS   Trifolium repens (white clover)
OC   Eukaryota; Viridiplantae; Streptophyta.
XX
RN   [1]
FH   Key             Location/Qualifiers
FT   source          1..1859
FT                   /organism=\"Trifolium repens\"
FT   CDS             14..1495
FT                   /product=\"beta-glucosidase\"
XX
SQ   Sequence 1859 BP; 609 A; 314 C; 355 G; 581 T; 0 other;
     aaacaaacca aatatggatt ttattgtagc        30
//
";
        let doc = lab::open("x.embl", embl);
        assert_eq!(doc.format, "embl");
        assert_eq!(lab::meta(&doc, "record"), "X56734");
        assert_eq!(lab::meta(&doc, "length"), "1859 bp");
        assert_eq!(lab::meta(&doc, "kind"), "linear mRNA STD PLN");
        assert_eq!(lab::meta(&doc, "organism"), "Trifolium repens (white clover)");
        assert_eq!(lab::meta(&doc, "sequence"), "30 letters in the file");
        let (_, rows, _) = lab::table(&doc);
        assert_eq!(rows[1], ["CDS", "14..1495", "beta-glucosidase"]);
    }
}
