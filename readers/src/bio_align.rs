//! Biology's row files: SAM and BAM alignments, VCF variants, BED
//! intervals and GFF/GTF features. Each is a table of its first rows
//! with the header's facts and the whole file's counts beside it.

use crate::bio::{clip, empty, lines};
use crate::plot::rd;
use crate::schema::{Doc, ROW_CAP};
use crate::sci::{Src, table};
use std::collections::BTreeMap;

/// The longest sequence or attribute text one cell shows.
const CELL: usize = 80;

/// A line as text, what is not UTF-8 kept as `�`.
fn text(line: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(line)
}

/// Counts by name, said as `exon 12, CDS 9, …` from the most frequent.
#[derive(Default)]
struct Tally(BTreeMap<String, u64>);

impl Tally {
    fn add(&mut self, key: &str) {
        if self.0.len() < 10_000 || self.0.contains_key(key) {
            *self.0.entry(key.to_string()).or_default() += 1;
        }
    }

    fn fact(&self, doc: Doc, key: &str) -> Doc {
        if self.0.is_empty() {
            return doc;
        }
        let mut v: Vec<(&String, &u64)> = self.0.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let shown: Vec<String> = v.iter().take(12).map(|(k, n)| format!("{} {n}", clip(k, 30))).collect();
        let more = if v.len() > 12 { format!(", … ({} in all)", v.len()) } else { String::new() };
        doc.meta(key, format!("{}{more}", shown.join(", ")))
    }
}

// ---- SAM and BAM ----

/// What a SAM header's `@` lines say, as facts.
pub(crate) fn sam_header(mut doc: Doc, header: &str) -> Doc {
    let tag = |line: &str, key: &str| {
        line.split('\t').find_map(|f| f.strip_prefix(key).and_then(|v| v.strip_prefix(':'))).map(str::to_string)
    };
    let (mut refs, mut length, mut groups, mut programs, mut samples) = (0u64, 0u64, 0u64, Vec::new(), Vec::new());
    for l in header.lines() {
        match l.get(..3) {
            Some("@HD") => {
                if let Some(v) = tag(l, "VN") {
                    doc = doc.meta("SAM version", v);
                }
                if let Some(v) = tag(l, "SO") {
                    doc = doc.meta("sorted", v);
                }
            }
            Some("@SQ") => {
                refs += 1;
                length += tag(l, "LN").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            }
            Some("@RG") => {
                groups += 1;
                if let Some(s) = tag(l, "SM").filter(|s| !samples.contains(s) && samples.len() < 8) {
                    samples.push(s);
                }
            }
            Some("@PG") => {
                let name = tag(l, "PN").or_else(|| tag(l, "ID")).unwrap_or_default();
                let version = tag(l, "VN").map(|v| format!(" {v}")).unwrap_or_default();
                if programs.len() < 8 && !name.is_empty() {
                    programs.push(format!("{name}{version}"));
                }
            }
            _ => {}
        }
    }
    if refs > 0 {
        doc = doc.meta("references", format!("{refs} ({length} bases)"));
    }
    if groups > 0 {
        doc = doc.meta("read groups", groups.to_string());
    }
    if !samples.is_empty() {
        doc = doc.meta("samples", samples.join(", "));
    }
    if !programs.is_empty() {
        doc = doc.meta("programs", programs.join(", "));
    }
    doc
}

/// A flag's bits in words.
fn flag_words(flag: u16) -> String {
    const BITS: [(u16, &str); 12] = [
        (1, "paired"),
        (2, "proper pair"),
        (4, "unmapped"),
        (8, "mate unmapped"),
        (16, "reverse"),
        (32, "mate reverse"),
        (64, "first"),
        (128, "second"),
        (256, "secondary"),
        (512, "failed QC"),
        (1024, "duplicate"),
        (2048, "supplementary"),
    ];
    let words: Vec<&str> = BITS.iter().filter(|(b, _)| flag & b != 0).map(|(_, w)| *w).collect();
    if words.is_empty() { flag.to_string() } else { format!("{flag} ({})", words.join(", ")) }
}

const SAM_COLUMNS: [&str; 10] =
    ["read", "flag", "reference", "position", "MAPQ", "CIGAR", "mate", "insert", "length", "sequence"];

/// What the alignments add up to.
#[derive(Default)]
struct Reads {
    rows: Vec<Vec<String>>,
    total: usize,
    mapped: usize,
    duplicates: usize,
    bases: u64,
}

impl Reads {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        name: &str,
        flag: u16,
        rname: &str,
        pos: i64,
        mapq: u8,
        cigar: &str,
        mate: String,
        tlen: i64,
        len: usize,
        seq: &str,
    ) {
        self.total += 1;
        self.mapped += usize::from(flag & 4 == 0);
        self.duplicates += usize::from(flag & 1024 != 0);
        self.bases += len as u64;
        if self.rows.len() < ROW_CAP {
            self.rows.push(vec![
                clip(name, CELL),
                flag_words(flag),
                rname.to_string(),
                if pos > 0 { pos.to_string() } else { String::new() },
                mapq.to_string(),
                clip(cigar, CELL),
                mate,
                if tlen != 0 { tlen.to_string() } else { String::new() },
                len.to_string(),
                clip(seq, CELL),
            ]);
        }
    }

    fn finish(self, mut doc: Doc) -> Doc {
        doc = doc.meta("alignments", self.total.to_string());
        if self.total > 0 {
            doc = doc
                .meta("mapped", format!("{} ({})", self.mapped, crate::bio::pct(self.mapped as u64, self.total as u64)))
                .meta("bases", self.bases.to_string());
            if self.duplicates > 0 {
                doc = doc.meta("duplicates", self.duplicates.to_string());
            }
        }
        doc.summary = format!("{} · {} alignments", doc.summary, self.total);
        table(doc, &SAM_COLUMNS, self.rows, self.total, "alignments")
    }
}

/// SAM: its header lines, then one alignment a line.
pub(crate) fn sam(doc: Doc, src: &Src) -> Doc {
    let mut header = String::new();
    let mut reads = Reads::default();
    for line in lines(src.bytes) {
        if line.first() == Some(&b'@') {
            if header.len() < 4 << 20 {
                header.push_str(&text(line));
                header.push('\n');
            }
            continue;
        }
        let l = text(line);
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 11 {
            continue;
        }
        let mate = match (f[6], f[7]) {
            ("*", _) => String::new(),
            ("=", p) => format!("= {p}"),
            (r, p) => format!("{r} {p}"),
        };
        let len = if f[9] == "*" { 0 } else { f[9].len() };
        reads.add(
            f[0],
            f[1].parse().unwrap_or(0),
            f[2],
            f[3].parse().unwrap_or(0),
            f[4].parse().unwrap_or(0),
            f[5],
            mate,
            f[8].parse().unwrap_or(0),
            len,
            f[9],
        );
    }
    if header.is_empty() && reads.total == 0 {
        return empty(doc, "header lines or alignments");
    }
    reads.finish(sam_header(doc, &header))
}

/// BAM: `src.bytes` is the file inflated — its header text, its
/// references, then its alignments in binary.
pub(crate) fn bam(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let refused = |doc: Doc, why: &str| doc.note(why.to_string()).body(crate::schema::Body::unsupported(why));
    if !b.starts_with(b"BAM\x01") {
        return refused(doc, "its blocks do not inflate to a BAM header");
    }
    let Some(l_text) = rd::u32(b, 4, true).map(|n| n as usize) else { return refused(doc, "the header ends early") };
    let Some(header) = rd::bytes(b, 8, l_text) else { return refused(doc, "the header text ends early") };
    doc = sam_header(doc, &text(header));
    let mut at = 8 + l_text;
    let Some(n_ref) = rd::u32(b, at, true) else { return refused(doc, "the reference list ends early") };
    at += 4;
    // The reference names, by index; past a cap they are counted only.
    let mut names: Vec<String> = Vec::new();
    let mut whole = true;
    for _ in 0..n_ref {
        let Some(l_name) = rd::u32(b, at, true).map(|n| n as usize) else {
            whole = false;
            break;
        };
        let Some(name) = rd::bytes(b, at + 4, l_name) else {
            whole = false;
            break;
        };
        if names.len() < 100_000 {
            names.push(rd::text(name, 0, l_name));
        }
        at += 8 + l_name;
    }
    if !doc.meta.iter().any(|m| m.k == "references") {
        doc = doc.meta("references", n_ref.to_string());
    }
    let mut reads = Reads::default();
    // Without its whole reference list there is no telling where the
    // alignments start.
    while whole && let Some(size) = rd::u32(b, at, true).map(|n| n as usize) {
        let Some(r) = rd::bytes(b, at + 4, size).filter(|r| r.len() >= 32) else { break };
        at += 4 + size;
        let int = |o: usize| rd::i32(r, o, true).unwrap_or(0);
        let (l_name, mapq) = (r[8] as usize, r[9]);
        let (n_cigar, flag) = (rd::u16(r, 12, true).unwrap_or(0) as usize, rd::u16(r, 14, true).unwrap_or(0));
        let l_seq = int(16).max(0) as usize;
        let name = rd::text(r, 32, l_name);
        let cigar_at = 32 + l_name;
        let mut cigar = String::new();
        for i in 0..n_cigar.min(4096) {
            let Some(c) = rd::u32(r, cigar_at + 4 * i, true) else { break };
            cigar.push_str(&format!("{}{}", c >> 4, b"MIDNSHP=X???????"[(c & 15) as usize] as char));
        }
        let seq_at = cigar_at + 4 * n_cigar;
        // Two bases a byte, four bits each; the cell shows the first ones.
        let seq: String = (0..l_seq.min(CELL + 1))
            .map_while(|i| {
                r.get(seq_at + i / 2)
                    .map(|byte| b"=ACMGRSVTWYHKDBN"[(if i % 2 == 0 { byte >> 4 } else { byte & 15 }) as usize] as char)
            })
            .collect();
        let refname = |id: i32| usize::try_from(id).ok().and_then(|i| names.get(i)).map_or("*", String::as_str);
        let (rid, mate_id) = (int(0), int(20));
        let mate = match mate_id {
            m if m < 0 => String::new(),
            m if m == rid => format!("= {}", int(24) + 1),
            m => format!("{} {}", refname(m), int(24) + 1),
        };
        reads.add(
            &name,
            flag,
            refname(rid),
            i64::from(int(4)) + 1,
            mapq,
            if cigar.is_empty() { "*" } else { &cigar },
            mate,
            i64::from(int(28)),
            l_seq,
            &seq,
        );
    }
    reads.finish(doc)
}

// ---- VCF ----

/// VCF: `##` meta lines, a `#CHROM` header naming the samples, then one
/// variant a line.
pub(crate) fn vcf(mut doc: Doc, src: &Src) -> Doc {
    let (mut contigs, mut infos, mut formats, mut filters) = (0u64, 0u64, 0u64, 0u64);
    let mut samples: Vec<String> = Vec::new();
    let (mut rows, mut total, mut snv, mut indel, mut pass, mut multi) =
        (Vec::new(), 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut chroms = Tally::default();
    // The sample columns one table shows.
    const SAMPLES: usize = 12;
    for line in lines(src.bytes) {
        if line.starts_with(b"##") {
            let l = text(line);
            let l = &l[2..];
            if l.starts_with("contig=") {
                contigs += 1;
            } else if l.starts_with("INFO=") {
                infos += 1;
            } else if l.starts_with("FORMAT=") {
                formats += 1;
            } else if l.starts_with("FILTER=") {
                filters += 1;
            } else if let Some((k, v)) =
                l.split_once('=').filter(|(k, _)| matches!(*k, "fileformat" | "reference" | "source" | "fileDate"))
            {
                doc = doc.meta(
                    match k {
                        "fileformat" => "version",
                        "fileDate" => "date",
                        k => k,
                    },
                    clip(v, 200),
                );
            }
            continue;
        }
        if line.starts_with(b"#") {
            samples = text(line).split('\t').skip(9).map(str::to_string).collect();
            continue;
        }
        let l = text(line);
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 8 {
            continue;
        }
        total += 1;
        chroms.add(f[0]);
        let alts: Vec<&str> = f[4].split(',').collect();
        multi += usize::from(alts.len() > 1);
        pass += usize::from(f[6] == "PASS");
        // A variant is a substitution when every allele is as long as the reference.
        if alts.iter().all(|a| a.len() == f[3].len() && !a.starts_with('<') && *a != "*" && *a != ".") {
            snv += usize::from(f[3].len() == 1);
        } else if alts.iter().any(|a| !a.starts_with('<') && a.len() != f[3].len()) {
            indel += 1;
        }
        if rows.len() < ROW_CAP {
            let mut row: Vec<String> = f[..8].iter().map(|c| clip(c, CELL)).collect();
            if f.len() > 8 {
                row.extend(f[8..].iter().take(SAMPLES + 1).map(|c| clip(c, CELL)));
            }
            rows.push(row);
        }
    }
    if total == 0 && samples.is_empty() && contigs + infos + formats == 0 {
        return empty(doc, "VCF header or variants");
    }
    for (k, n) in [("contigs", contigs), ("INFO fields", infos), ("FORMAT fields", formats), ("filters", filters)] {
        if n > 0 {
            doc = doc.meta(k, n.to_string());
        }
    }
    if !samples.is_empty() {
        let first: Vec<&str> = samples.iter().take(8).map(String::as_str).collect();
        let more = if samples.len() > 8 { ", …" } else { "" };
        doc = doc.meta("samples", format!("{}: {}{more}", samples.len(), first.join(", ")));
    }
    doc = doc.meta("variants", total.to_string());
    if total > 0 {
        doc = doc
            .meta("kinds", format!("{snv} single-base, {indel} insertions or deletions, {multi} with several alleles"));
        doc = doc.meta("passing every filter", pass.to_string());
        doc = chroms.fact(doc, "per chromosome");
    }
    let mut columns: Vec<String> =
        ["chromosome", "position", "id", "reference", "alternative", "quality", "filter", "info"]
            .map(String::from)
            .to_vec();
    let width = rows.iter().map(Vec::len).max().unwrap_or(8);
    if width > 8 {
        columns.push("format".into());
        columns.extend(samples.iter().take(width - 9).cloned());
        if samples.len() > SAMPLES {
            doc = doc.note(format!("the table shows the first {SAMPLES} of {} samples", samples.len()));
        }
    }
    // Every row as wide as the header.
    for r in &mut rows {
        r.resize(columns.len().max(width), String::new());
    }
    columns.resize(columns.len().max(width), String::new());
    let names: Vec<&str> = columns.iter().map(String::as_str).collect();
    doc.summary = format!("{} · {total} variants", doc.summary);
    table(doc, &names, rows, total, "variants")
}

// ---- BED ----

const BED_COLUMNS: [&str; 12] = [
    "chromosome",
    "start",
    "end",
    "name",
    "score",
    "strand",
    "thick start",
    "thick end",
    "colour",
    "blocks",
    "block sizes",
    "block starts",
];

/// BED: intervals, zero-based and half-open; a bedGraph's fourth column
/// is a value.
pub(crate) fn bed(mut doc: Doc, src: &Src) -> Doc {
    let (mut rows, mut total, mut covered, mut width) = (Vec::new(), 0usize, 0u64, 0usize);
    let mut chroms = Tally::default();
    let (mut graph, mut numeric) = (false, true);
    for line in lines(src.bytes) {
        let l = text(line);
        let l = l.trim_end();
        if l.is_empty() || l.starts_with('#') || l.starts_with("browser") {
            continue;
        }
        if let Some(track) = l.strip_prefix("track") {
            graph |= track.contains("type=bedGraph");
            if let Some(name) = track.split("name=").nth(1) {
                let name = name.strip_prefix('"').map_or_else(
                    || name.split_whitespace().next().unwrap_or(""),
                    |q| q.split('"').next().unwrap_or(""),
                );
                doc = doc.meta("track", clip(name, 120));
            }
            continue;
        }
        let f: Vec<&str> = if l.contains('\t') { l.split('\t').collect() } else { l.split_whitespace().collect() };
        let (Some(start), Some(end)) =
            (f.get(1).and_then(|v| v.parse::<u64>().ok()), f.get(2).and_then(|v| v.parse::<u64>().ok()))
        else {
            continue;
        };
        total += 1;
        covered += end.saturating_sub(start);
        chroms.add(f[0]);
        width = width.max(f.len().min(12));
        numeric &= f.len() == 4 && f[3].parse::<f64>().is_ok();
        if rows.len() < ROW_CAP {
            rows.push(f.iter().take(12).map(|c| clip(c, CELL)).collect::<Vec<String>>());
        }
    }
    if total == 0 {
        return empty(doc, "intervals");
    }
    let graph = graph || (numeric && width == 4);
    let mut columns: Vec<&str> = BED_COLUMNS[..width.max(3)].to_vec();
    if graph && width == 4 {
        columns[3] = "value";
        doc = doc.meta("kind", "bedGraph: a value over each interval");
    }
    for r in &mut rows {
        r.resize(columns.len(), String::new());
    }
    doc = doc.meta("intervals", total.to_string()).meta("bases covered", format!("{covered} (overlaps counted twice)"));
    doc = chroms.fact(doc, "per chromosome");
    doc.summary = format!("{} · {total} intervals", doc.summary);
    table(doc, &columns, rows, total, "intervals")
}

// ---- GFF and GTF ----

/// The name a feature's attributes give it: GFF3's `ID`/`Name`, GTF's
/// `gene_name`/`gene_id`.
fn feature_name(attributes: &str) -> String {
    for key in ["Name=", "ID=", "gene_name \"", "gene_id \"", "gene="] {
        if let Some(rest) = attributes.split(';').map(str::trim).find_map(|a| a.strip_prefix(key)) {
            return rest.trim_end_matches('"').to_string();
        }
    }
    String::new()
}

/// GFF3 and GTF: nine tab-separated columns a feature.
pub(crate) fn gff(mut doc: Doc, src: &Src) -> Doc {
    let (mut rows, mut total, mut regions) = (Vec::new(), 0usize, 0u64);
    let (mut types, mut seqs, mut sources) = (Tally::default(), Tally::default(), Tally::default());
    for line in lines(src.bytes) {
        if line.starts_with(b"#") {
            let l = text(line);
            if let Some(v) = l.strip_prefix("##gff-version") {
                doc = doc.meta("GFF version", v.trim());
            } else if l.starts_with("##sequence-region") {
                regions += 1;
            } else if l.starts_with("##FASTA") {
                doc = doc.note("sequences follow its features (##FASTA): they are not listed");
                break;
            }
            continue;
        }
        let l = text(line);
        let f: Vec<&str> = l.trim_end().split('\t').collect();
        if f.len() < 8 || f[3].parse::<u64>().is_err() {
            continue;
        }
        total += 1;
        types.add(f[2]);
        seqs.add(f[0]);
        sources.add(f[1]);
        if rows.len() < ROW_CAP {
            let attributes = f.get(8).copied().unwrap_or("");
            let mut row: Vec<String> = f[..8].iter().map(|c| clip(c, CELL)).collect();
            row.insert(3, clip(&feature_name(attributes), CELL));
            row.push(clip(attributes, 200));
            rows.push(row);
        }
    }
    if total == 0 {
        return empty(doc, "features");
    }
    doc = doc.meta("features", total.to_string());
    if regions > 0 {
        doc = doc.meta("sequence regions", regions.to_string());
    }
    doc = types.fact(doc, "types");
    doc = seqs.fact(doc, "per sequence");
    doc = sources.fact(doc, "sources");
    doc.summary = format!("{} · {total} features", doc.summary);
    table(
        doc,
        &["sequence", "source", "type", "name", "start", "end", "score", "strand", "phase", "attributes"],
        rows,
        total,
        "features",
    )
}

#[cfg(test)]
mod tests {
    use crate::sci::lab::{id, meta, open, table as rows_of};

    const SAM: &str = "@HD\tVN:1.6\tSO:coordinate\n@SQ\tSN:chr1\tLN:1000\n@SQ\tSN:chr2\tLN:500\n@RG\tID:g1\tSM:sample-a\n@PG\tID:bwa\tPN:bwa\tVN:0.7.17\n\
        r1\t99\tchr1\t101\t60\t8M\t=\t301\t208\tACGTACGT\tIIIIIIII\n\
        r1\t147\tchr1\t301\t60\t8M\t=\t101\t-208\tTTTTACGT\tIIIIIIII\n\
        r2\t4\t*\t0\t0\t*\t*\t0\t0\tACGT\tIIII\n";

    #[test]
    fn a_sam_says_its_header_and_lists_its_alignments() {
        let doc = open("reads.sam", SAM);
        assert_eq!(doc.format, "sam");
        assert_eq!((meta(&doc, "SAM version"), meta(&doc, "sorted")), ("1.6", "coordinate"));
        assert_eq!(
            (meta(&doc, "references"), meta(&doc, "samples"), meta(&doc, "programs")),
            ("2 (1500 bases)", "sample-a", "bwa 0.7.17")
        );
        assert_eq!((meta(&doc, "alignments"), meta(&doc, "mapped"), meta(&doc, "bases")), ("3", "2 (66.7 %)", "20"));
        let (columns, rows, total) = rows_of(&doc);
        assert_eq!((columns.len(), total), (10, 3));
        assert_eq!(
            rows[0],
            [
                "r1",
                "99 (paired, proper pair, mate reverse, first)",
                "chr1",
                "101",
                "60",
                "8M",
                "= 301",
                "208",
                "8",
                "ACGTACGT"
            ]
        );
        assert_eq!(rows[2][1..4], ["4 (unmapped)", "*", ""]);
        assert_eq!(id("reads.txt", SAM), "sam");
    }

    /// The same alignments as a BAM, in gzip blocks.
    fn bam_of() -> Vec<u8> {
        let header = "@HD\tVN:1.6\tSO:coordinate\n@SQ\tSN:chr1\tLN:1000\n";
        let mut b = b"BAM\x01".to_vec();
        b.extend((header.len() as u32).to_le_bytes());
        b.extend(header.as_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(5u32.to_le_bytes());
        b.extend(b"chr1\0");
        b.extend(1000u32.to_le_bytes());
        // r1: chr1:101, MAPQ 60, 8M, flag 99, mate at 301, insert 208, ACGTACGT.
        let mut r = Vec::new();
        r.extend(0i32.to_le_bytes());
        r.extend(100i32.to_le_bytes());
        r.extend([3u8, 60]);
        r.extend(0u16.to_le_bytes());
        r.extend(1u16.to_le_bytes());
        r.extend(99u16.to_le_bytes());
        r.extend(8i32.to_le_bytes());
        r.extend(0i32.to_le_bytes());
        r.extend(300i32.to_le_bytes());
        r.extend(208i32.to_le_bytes());
        r.extend(b"r1\0");
        r.extend((8u32 << 4).to_le_bytes());
        r.extend([0x12, 0x48, 0x12, 0x48]);
        r.extend([40u8; 8]);
        b.extend((r.len() as u32).to_le_bytes());
        b.extend(&r);
        use std::io::Write as _;
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&b).unwrap();
        z.finish().unwrap()
    }

    #[test]
    fn a_bam_reads_like_its_sam() {
        let bytes = bam_of();
        let doc = open("reads.bam", &bytes);
        assert_eq!(doc.format, "bam");
        assert_eq!(
            (meta(&doc, "references"), meta(&doc, "alignments"), meta(&doc, "sorted")),
            ("1 (1000 bases)", "1", "coordinate")
        );
        let (_, rows, _) = rows_of(&doc);
        assert_eq!(
            rows[0],
            [
                "r1",
                "99 (paired, proper pair, mate reverse, first)",
                "chr1",
                "101",
                "60",
                "8M",
                "= 301",
                "208",
                "8",
                "ACGTACGT"
            ]
        );
        assert_eq!(id("reads.bin", &bytes), "bam");
        // Cut anywhere, it holds.
        for cut in [0, 10, 30, 60, bytes.len() - 5] {
            let f = crate::scratch::file("cut.bam", &bytes[..cut]);
            _ = crate::sci::read(&f, Some("bam")).unwrap();
        }
    }

    const VCF: &str = "##fileformat=VCFv4.2\n##reference=GRCh38\n##contig=<ID=chr1,length=1000>\n##INFO=<ID=DP,Number=1,Type=Integer,Description=\"Depth\">\n\
        ##FORMAT=<ID=GT,Number=1,Type=String,Description=\"Genotype\">\n#CHROM\tPOS\tID\tREF\tALT\tQUAL\tFILTER\tINFO\tFORMAT\tNA001\tNA002\n\
        chr1\t100\trs1\tA\tG\t50\tPASS\tDP=10\tGT\t0/1\t1/1\n\
        chr1\t200\t.\tAT\tA\t20\tq10\tDP=3\tGT\t0/1\t0/0\n\
        chr2\t300\t.\tC\tG,T\t99\tPASS\tDP=30\tGT\t1/2\t0/1\n";

    #[test]
    fn a_vcf_of_variants_is_not_a_contact_card() {
        let doc = open("calls.vcf", VCF);
        assert_eq!(doc.format, "vcfv");
        assert_eq!(
            (meta(&doc, "version"), meta(&doc, "reference"), meta(&doc, "samples")),
            ("VCFv4.2", "GRCh38", "2: NA001, NA002")
        );
        assert_eq!(meta(&doc, "variants"), "3");
        assert_eq!(meta(&doc, "kinds"), "2 single-base, 1 insertions or deletions, 1 with several alleles");
        assert_eq!((meta(&doc, "passing every filter"), meta(&doc, "per chromosome")), ("2", "chr1 2, chr2 1"));
        let (columns, rows, total) = rows_of(&doc);
        assert_eq!((columns.len(), total), (11, 3));
        assert_eq!(columns[8..], ["format", "NA001", "NA002"]);
        assert_eq!(rows[1][..5], ["chr1", "200", ".", "AT", "A"]);
        assert!(doc.notes.is_empty(), "{:?}", doc.notes);
        assert_eq!(id("card.vcf", "BEGIN:VCARD\nVERSION:3.0\nFN:A Person\nEND:VCARD\n"), "vcard");
    }

    #[test]
    fn bed_and_bedgraph_are_intervals() {
        let bed = "track name=\"genes\" description=\"x\"\nchr1\t100\t200\tgeneA\t0\t+\nchr1\t300\t450\tgeneB\t0\t-\nchrX\t5\t10\tgeneC\t0\t+\n";
        let doc = open("genes.bed", bed);
        assert_eq!(doc.format, "bed");
        assert_eq!(
            (meta(&doc, "intervals"), meta(&doc, "track"), meta(&doc, "per chromosome")),
            ("3", "genes", "chr1 2, chrX 1")
        );
        assert_eq!(meta(&doc, "bases covered"), "255 (overlaps counted twice)");
        let (columns, rows, _) = rows_of(&doc);
        assert_eq!(columns, ["chromosome", "start", "end", "name", "score", "strand"]);
        assert_eq!(rows[1][3], "geneB");
        let doc = open("cov.bedgraph", "chr1\t0\t100\t1.5\nchr1\t100\t200\t3\n");
        assert_eq!(rows_of(&doc).0[3], "value");
        assert_eq!(id("genes.txt", "chr1\t100\t200\tgeneA\nchr2\t5\t9\tgeneB\n"), "bed");
    }

    #[test]
    fn gff_and_gtf_list_their_features() {
        let gff = "##gff-version 3\n##sequence-region chr1 1 1000\nchr1\tsrc\tgene\t100\t900\t.\t+\t.\tID=gene1;Name=ABC1\n\
                   chr1\tsrc\tmRNA\t100\t900\t.\t+\t.\tID=tx1;Parent=gene1\nchr1\tsrc\texon\t100\t200\t.\t+\t.\tParent=tx1\n\
                   chr1\tsrc\texon\t800\t900\t.\t+\t.\tParent=tx1\n##FASTA\n>chr1\nACGT\n";
        let doc = open("genes.gff3", gff);
        assert_eq!(doc.format, "gff");
        assert_eq!(
            (meta(&doc, "GFF version"), meta(&doc, "features"), meta(&doc, "types")),
            ("3", "4", "exon 2, gene 1, mRNA 1")
        );
        let (columns, rows, total) = rows_of(&doc);
        assert_eq!((columns.len(), total), (10, 4));
        assert_eq!(rows[0][2..6], ["gene", "ABC1", "100", "900"]);
        assert!(doc.notes.iter().any(|n| n.contains("##FASTA")));
        let gtf = "chr1\tsrc\texon\t100\t200\t.\t+\t.\tgene_id \"G1\"; transcript_id \"T1\";\n";
        let doc = open("genes.gtf", gtf);
        assert_eq!(doc.format, "gtf");
        assert_eq!(rows_of(&doc).1[0][3], "G1");
        assert_eq!(id("genes.txt", gtf), "gtf");
    }

    #[test]
    fn garbage_rows_hold() {
        for (name, junk) in
            [("a.sam", "@HD\n\t\t\t\n"), ("a.bed", "chr1\tx\ty\n"), ("a.gff", "##gff-version 3\na\tb\n"), ("a.sam", "")]
        {
            let f = crate::scratch::file(name, junk);
            for id in ["sam", "bam", "vcfv", "bed", "gff", "gtf"] {
                // A page or a refusal, never a panic.
                _ = crate::sci::read(&f, Some(id));
            }
        }
    }
}
