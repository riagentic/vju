//! How the formats of `bio.rs` are told from their content.

use super::{Hit, starts};

/// By signature: the file's first bytes (a gzipped file's inflated
/// ones: BAM and BCF are gzip blocks around their own magic).
pub fn magic(head: &[u8]) -> Option<Hit> {
    if starts(head, 0, b"BAM\x01") {
        Some(("bam", "BAM header"))
    } else if starts(head, 0, b"BCF\x02") {
        Some(("bcf", "BCF header"))
    } else if starts(head, 0, b"CRAM") && matches!(head.get(4), Some(1..=4)) {
        Some(("cram", "CRAM header"))
    } else if starts(head, 0, b"ABIF") && head.len() >= 34 {
        Some(("ab1", "ABIF header"))
    } else if starts(head, 0, b"BAI\x01") {
        Some(("bai", "BAM index header"))
    } else if starts(head, 0, b"CSI\x01") {
        Some(("csi", "CSI index header"))
    } else if starts(head, 0, b"TBI\x01") {
        Some(("tbi", "tabix index header"))
    } else if starts(head, 0, b".sff\0\0\0\x01") {
        Some(("sff", "SFF header"))
    } else if starts(head, 0, b"\x3a\x3d\xe9\x6b") || starts(head, 0, b"\x6b\xe9\x3d\x3a") {
        Some(("nib", "nib signature"))
    } else if starts(head, 0, b".scf") && head.len() >= 128 {
        Some(("scf", "SCF header"))
    } else if (starts(head, 0, b"\x43\x27\x41\x1a") || starts(head, 0, b"\x1a\x41\x27\x43")) && starts(head, 4, &[0; 4])
    {
        Some(("twobit", "2bit header"))
    } else {
        None
    }
}

/// An XML document, by its root element's local name.
pub fn xml(root: &str, _text: &str) -> Option<Hit> {
    (root == "phyloxml").then_some(("phyloxml", "a phyloxml root element"))
}

/// A JSON document's first 64 KB.
pub fn json(_text: &str) -> Option<Hit> {
    None
}

/// A ZIP, by its members' names.
pub fn zip(_names: &[&str]) -> Option<Hit> {
    None
}

/// Whether every char of `s` is a nucleotide code (IUPAC), a gap or a
/// stop: what a sequence line of DNA or RNA holds.
fn nucleotides(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b"ACGTUNRYKMSWBDHVacgtunrykmswbdhv-.*".contains(&b))
}

/// Whether `s` reads as a line of residues: letters, gaps and stops only.
fn residues(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphabetic() || b"-.*?".contains(&b))
}

fn int(s: &str) -> Option<u64> {
    s.parse().ok()
}

/// A chromosome's name as genomes write it: `chr7`, `X`, `12`, `MT`,
/// `scaffold_3`.
fn chromosome(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    ["chr", "scaffold", "contig"].iter().any(|p| l.starts_with(p))
        || matches!(l.as_str(), "x" | "y" | "m" | "mt" | "w" | "z")
        || (s.len() <= 2 && int(s).is_some())
}

/// Plain text (its first 64 KB, leading white space trimmed). `true`
/// marks a weak lead, one a named text format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    let hit = |id, why| Some(((id, why), false));
    let mut lines = text.lines();
    let first = lines.next()?.trim_end();
    let lower = first.to_ascii_lowercase();
    if first.starts_with("##fileformat=VCF") {
        return hit("vcfv", "its ##fileformat line");
    }
    if first.starts_with("##gff-version") {
        return hit("gff", "its ##gff-version line");
    }
    if lower.starts_with("#nexus") {
        return hit("nexus", "its #NEXUS line");
    }
    if first.starts_with("# STOCKHOLM 1.") {
        return hit("stockholm", "its # STOCKHOLM line");
    }
    if ["CLUSTAL", "PROBCONS", "MSAPROBS", "Kalign"].iter().any(|p| first.starts_with(p))
        || lower.contains("multiple sequence alignment")
    {
        return hit("clustal", "its CLUSTAL line");
    }
    if first.starts_with("chain ")
        && first.split_whitespace().count() >= 12
        && first.split_whitespace().nth(1).is_some_and(|s| int(s).is_some())
    {
        return hit("chain", "a chain header line");
    }
    if first.starts_with("Query  ") && text.contains("\nMatch_columns ") {
        return hit("hhr", "HHsuite's Query and Match_columns lines");
    }
    if first.starts_with("==== Secondary Structure Definition") {
        return hit("dssp", "DSSP's first line");
    }
    if first.starts_with("!gaf-version") || first.starts_with("!gpa-version") || first.starts_with("!gpad-version") {
        return hit("gaf", "its version line");
    }
    if first.starts_with("psLayout version") {
        return hit("psl", "its psLayout line");
    }
    if first.starts_with("##maf") || first.starts_with("a score=") {
        return hit("maf", "its ##maf line or an alignment block");
    }
    // XMFA: `> 1:1-5670 + file`, or Mauve's own first line.
    let place = |l: &str| {
        let mut t = l.trim_start_matches('>').split_whitespace();
        let spot = t.next().and_then(|p| p.split_once(':')).and_then(|(n, r)| Some((int(n)?, r.split_once('-')?)));
        spot.is_some_and(|(_, (a, b))| int(a).is_some() && int(b).is_some()) && matches!(t.next(), Some("+" | "-"))
    };
    if first.starts_with("#FormatVersion Mauve") || (first.starts_with('>') && place(first)) {
        return hit("xmfa", "Mauve's header or a stretch's place");
    }
    // NBRF/PIR: `>P1;name`, two letters of kind before the name.
    if first.as_bytes().first() == Some(&b'>')
        && first.as_bytes().get(3) == Some(&b';')
        && matches!(first.get(1..3), Some("P1" | "F1" | "DL" | "DC" | "RL" | "RC" | "N1" | "N3" | "XX"))
    {
        return hit("pir", "a >P1; line");
    }
    // GCG MSF: a header that says `MSF:` and `Check:`, closed by `//`.
    let lead = text.get(..text.len().min(4096)).unwrap_or(text);
    if lead.contains("MSF:") && lead.contains("Check:") && lead.contains("..") {
        return hit("msf", "its MSF: header line");
    }
    if first.starts_with("LOCUS   ")
        && ["\nDEFINITION", "\nORIGIN", "\nFEATURES", "\nACCESSION"].iter().any(|k| text.contains(k))
    {
        return hit("genbank", "its LOCUS line");
    }
    if first.starts_with("ID   ")
        && first.contains(';')
        && ["\nXX", "\nAC   ", "\nSQ   "].iter().any(|k| text.contains(k))
    {
        return hit("embl", "its ID line");
    }
    if ["@HD\t", "@SQ\t", "@RG\t", "@PG\t", "@CO\t"].iter().any(|p| first.starts_with(p)) {
        return hit("sam", "its header lines");
    }
    // FASTA: a `>` right before an id, then a line of residues. DNA in
    // either case; protein only in capitals (a quoted `>hello` is prose).
    if let Some(id) = first.strip_prefix('>') {
        let seq = lines.find(|l| !l.trim().is_empty()).unwrap_or("").trim_end();
        let protein = seq.len() >= 10 && seq.bytes().all(|b| b.is_ascii_uppercase() || b == b'*' || b == b'-');
        if id.starts_with(|c: char| !c.is_whitespace()) && (nucleotides(seq) || protein) {
            return hit("fasta", "a > line, then residues");
        }
        return None;
    }
    // FASTQ: `@id`, bases, `+`, as many quality chars as bases.
    if first.starts_with('@') {
        let (seq, plus, qual) = (lines.next()?.trim_end(), lines.next()?, lines.next()?.trim_end());
        if residues(seq) && plus.starts_with('+') && qual.len() == seq.len() {
            return hit("fastq", "a four-line read");
        }
        return None;
    }
    if first.starts_with("H\t") && first.contains("VN:Z:") {
        return hit("gfa", "its H line");
    }
    if first.starts_with("data_") || first.starts_with('#') && text.contains("\ndata_") {
        // mmCIF names its items `_category.item`; a small-molecule CIF
        // (`_cell_length_a`) has no dot.
        let dotted = text
            .lines()
            .filter(|l| l.starts_with('_'))
            .take(40)
            .any(|l| l.split_whitespace().next().is_some_and(|item| item.contains('.')));
        return if dotted { hit("mmcif", "its _category.item names") } else { None };
    }
    if pdb(text) {
        return hit("pdb", "its PDB records");
    }
    // Newick: parentheses that balance, a comma, a `;` at the end.
    if first.starts_with('(') {
        let t = text.trim_end();
        let whole = text.len() < 60_000;
        let (open, close) = (t.matches('(').count(), t.matches(')').count());
        if t.contains(',')
            && close > 0
            && (!whole || t.ends_with(';') && open == close && crate::bio_tree::parses(t))
            && !t.contains('{')
        {
            return hit("newick", "nested parentheses ending in ;");
        }
        return None;
    }
    // The tab-separated formats, by their first data row.
    let row = text.lines().find(|l| {
        !l.starts_with('#') && !l.starts_with("track") && !l.starts_with("browser") && !l.trim().is_empty()
    })?;
    let f: Vec<&str> = row.trim_end().split('\t').collect();
    if f.len() >= 11
        && int(f[1]).is_some()
        && int(f[3]).is_some()
        && int(f[4]).is_some()
        && (f[5] == "*" || f[5].bytes().all(|b| b.is_ascii_digit() || b"MIDNSHP=X".contains(&b)))
        && (f[9] == "*" || residues(f[9]))
    {
        return hit("sam", "alignment rows");
    }
    if f.len() == 9 && int(f[3]).is_some() && int(f[4]).is_some() && matches!(f[6], "+" | "-" | "." | "?") {
        if f[8].contains("gene_id \"") || f[8].contains("transcript_id \"") {
            return hit("gtf", "nine columns, gene_id attributes");
        }
        if f[8].contains('=') || f[8] == "." {
            return hit("gff", "nine columns, key=value attributes");
        }
    }
    if f.len() >= 3 && f[0] == "S" && (f[2] == "*" || residues(f[2])) && !f[1].is_empty() {
        return hit("gfa", "segment lines");
    }
    // A FASTA index: name, length, offset, bases and bytes per line.
    if f.len() == 5 && f[1..].iter().all(|v| int(v).is_some()) {
        let (bases, width) = (int(f[3])?, int(f[4])?);
        if (1..=2).contains(&width.wrapping_sub(bases)) {
            return hit("fai", "five columns of a FASTA index");
        }
    }
    // PSL with no header: 21 columns, counts first, a strand ninth,
    // comma-ended lists last.
    if f.len() >= 21
        && f[..8].iter().all(|v| int(v).is_some())
        && f[8].len() <= 2
        && f[8].starts_with(['+', '-'])
        && f[18].ends_with(',')
    {
        return hit("psl", "21 columns of a BLAT alignment");
    }
    // A VCF with no header: position, bases, and `key=value` info.
    if f.len() >= 8
        && int(f[1]).is_some()
        && residues(f[3])
        && !f[4].is_empty()
        && (f[7] == "." || f[7].contains('='))
        && (f[5] == "." || f[5].parse::<f64>().is_ok())
    {
        return hit("vcfv", "variant rows with no header");
    }
    // BED: chromosome, start < end, on every one of the first rows. A
    // chromosome named by a bare number needs tabs: columns of numbers
    // padded with spaces are a matrix.
    let bed = |l: &str| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() >= 3
            && chromosome(f[0])
            && (l.contains('\t') || int(f[0]).is_none())
            && matches!((int(f[1]), int(f[2])), (Some(a), Some(b)) if a <= b)
    };
    let rows: Vec<&str> = text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.starts_with("track") && !l.starts_with("browser") && !l.trim().is_empty())
        .take(8)
        .collect();
    // The head's last line may be cut in the middle.
    let sure = if text.len() >= 60_000 { rows.len().saturating_sub(1) } else { rows.len() };
    if sure > 0 && rows[..sure].iter().all(|l| bed(l)) {
        return hit("bed", "chromosome, start, end rows");
    }
    // PHYLIP: two counts, then a name and its residues.
    let mut counts = first.split_whitespace();
    if let (Some(Some(taxa)), Some(Some(chars)), None) = (counts.next().map(int), counts.next().map(int), counts.next())
    {
        let second = text.lines().nth(1).unwrap_or("");
        let seq: String = second.split_whitespace().skip(1).collect();
        let strict: String = second.chars().skip(10).filter(|c| !c.is_whitespace()).collect();
        let fits = |s: &str| s.len() >= 5 && s.len() as u64 <= chars && residues(s);
        if taxa > 0 && (fits(&seq) || fits(&strict)) {
            return hit("phylip", "two counts, then named residues");
        }
    }
    None
}

/// Whether the text is a PDB entry: one of its title records, or ATOM
/// lines in PDB's own columns (a PQR file keeps charge and radius where
/// PDB keeps occupancy and temperature factor, and is not one).
fn pdb(text: &str) -> bool {
    const TITLE: [&str; 10] =
        ["HEADER    ", "CRYST1", "COMPND ", "SEQRES ", "EXPDTA ", "TITLE  ", "NUMMDL ", "MODEL  ", "DBREF", "OBSLTE "];
    let mut title = false;
    for line in text.lines().take(400) {
        if line.starts_with("REMARK") && line.contains("PQR") {
            return false;
        }
        title |= TITLE.iter().any(|t| line.starts_with(t));
        if line.starts_with("ATOM  ") || line.starts_with("HETATM") {
            let num = |a: usize, b: usize| line.get(a..b).is_some_and(|s| s.trim().parse::<f64>().is_ok());
            return num(30, 38) && num(38, 46) && num(46, 54) && (title || num(54, 60) && num(60, 66));
        }
    }
    title && text.starts_with("HEADER    ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(t: &str) -> Option<&'static str> {
        text(t).map(|((id, _), _)| id)
    }

    #[test]
    fn text_formats_are_named_by_their_first_lines() {
        for (t, want) in [
            (">seq1 human\nACGTNNACGT\n", Some("fasta")),
            (">sp|P1|X\nMKVLAAGIVGLLLAQ\n", Some("fasta")),
            ("> quoted reply\nHello there\n", None),
            (">quote\nHello\n", None),
            ("@r1\nACGT\n+\nIIII\n", Some("fastq")),
            ("@someone said\nhello\nok\nfine\n", None),
            ("@HD\tVN:1.6\tSO:coordinate\n", Some("sam")),
            ("r1\t0\tchr1\t100\t60\t4M\t*\t0\t0\tACGT\tIIII\n", Some("sam")),
            ("##fileformat=VCFv4.2\n", Some("vcfv")),
            ("##gff-version 3\n", Some("gff")),
            ("chr1\tsrc\tgene\t1\t9\t.\t+\t.\tID=g1\n", Some("gff")),
            ("chr1\tsrc\texon\t1\t9\t.\t+\t.\tgene_id \"g1\"; transcript_id \"t1\";\n", Some("gtf")),
            ("H\tVN:Z:1.0\nS\ts1\tACGT\n", Some("gfa")),
            ("S\ts1\tACGT\nL\ts1\t+\ts1\t-\t0M\n", Some("gfa")),
            ("chr1\t100\t200\nchr2\t5\t50\n", Some("bed")),
            ("track name=x\nchr1 100 200 a\n", Some("bed")),
            ("name\t100\t200\n", None),
            ("30   0   0 100\n10   0   0   0\n", None),
            ("1\t100\t200\n2\t5\t50\n", Some("bed")),
            ("1\t10010000110\t.\tG\t<DEL>\t0\t.\tSVTYPE=DEL\tPL\t0,1,45\n", Some("vcfv")),
            ("chr1\t248956422\t112\t70\t71\n", Some("fai")),
            ("#NEXUS\nbegin taxa;\n", Some("nexus")),
            ("# STOCKHOLM 1.0\n", Some("stockholm")),
            ("CLUSTAL W (1.83) multiple sequence alignment\n", Some("clustal")),
            ("MUSCLE (3.8) multiple sequence alignment\n", Some("clustal")),
            ("##maf version=1\n", Some("maf")),
            ("> 1:1-5670 + mm9.fa\nACGT\n", Some("xmfa")),
            (">P1;CRAB_ANAPL\nALPHA CRYSTALLIN B CHAIN\nMDITIHNPLI*\n", Some("pir")),
            (" x.msf  MSF: 8  Type: P  Check: 1 ..\n", Some("msf")),
            ("LOCUS       AB000263  368 bp  mRNA linear PRI 05-FEB-1999\nDEFINITION  x\n", Some("genbank")),
            ("ID   X56734; SV 1; linear; mRNA; STD; PLN; 1859 BP.\nXX\n", Some("embl")),
            ("(A:0.1,(B:0.2,C:0.3):0.4);\n", Some("newick")),
            ("(define (f x)\n  (+ x 1))\n", None),
            (" 2 10\nTurkey    AAGCTNGGGC\nSalmo gairAAGCCTTGGC\n", Some("phylip")),
            ("3 4\nabc defg\n", None),
            ("data_1ABC\n_entry.id 1ABC\n", Some("mmcif")),
            ("data_quartz\n_cell_length_a 4.9\n", None),
            ("HEADER    OXYGEN TRANSPORT                        07-MAR-84   4HHB\n", Some("pdb")),
            ("ATOM      1  N   VAL A   1       6.204  16.869   4.854  1.00 49.05           N\n", Some("pdb")),
            ("ATOM      1  N   ALA     1      -0.677  -1.230  -0.491 -0.3000 1.8240\n", None),
            (
                "REMARK   1 PQR file generated by PDB2PQR\nATOM      1  N   VAL A   1       6.204  16.869   4.854  1.00 49.05\n",
                None,
            ),
            ("plain words\n", None),
        ] {
            assert_eq!(id(t), want, "{t}");
        }
    }

    #[test]
    fn signatures_name_the_binary_ones() {
        let pad = |sig: &[u8]| [sig, &[0u8; 200]].concat();
        for (sig, want) in [
            (&b"BAM\x01"[..], Some("bam")),
            (b"BCF\x02\x02", Some("bcf")),
            (b"CRAM\x03\x00", Some("cram")),
            (b"CRAMP", None),
            (b"ABIF\x00\x65", Some("ab1")),
            (b".scf", Some("scf")),
            (b"\x43\x27\x41\x1a", Some("twobit")),
            (b"\x1a\x41\x27\x43", Some("twobit")),
            (b"nope", None),
        ] {
            assert_eq!(magic(&pad(sig)).map(|h| h.0), want, "{sig:?}");
        }
        assert_eq!(magic(b"ABIF"), None, "a cut header");
        assert_eq!(xml("phyloxml", "").map(|h| h.0), Some("phyloxml"));
    }
}
