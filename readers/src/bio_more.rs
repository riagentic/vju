//! More of biology's row files: BCF variants, CRAM containers, the
//! BAI, CSI and tabix indexes, BLAT's PSL alignments and GFA assembly
//! graphs. Each is a table of what it holds with the file's totals.

use crate::bio::{clip, empty, pct};
use crate::plot::rd;
use crate::schema::{Body, Doc, ROW_CAP};
use crate::sci::{Src, table};
use std::collections::BTreeMap;

/// The formats this module reads.
pub(crate) const IDS: &[&str] = &["bcf", "cram", "bai", "csi", "tbi", "psl", "gfa"];

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    match id {
        "bcf" => bcf(doc, src),
        "cram" => cram(doc, src),
        "bai" | "csi" | "tbi" => index(doc, src, id),
        "psl" => psl(doc, &src.text()),
        _ => gfa(doc, &src.text()),
    }
}

// ---- BCF ----

/// A typed value's descriptor at `at`: its type, how many, and where
/// the values begin.
fn typed(b: &[u8], at: usize) -> Option<(u8, usize, usize)> {
    let d = *b.get(at)?;
    if d >> 4 < 15 {
        return Some((d & 15, (d >> 4) as usize, at + 1));
    }
    // Fifteen or more: the count follows as a typed integer.
    let (t, _, body) = typed(b, at + 1)?;
    Some((d & 15, int(b, body, t)?.max(0) as usize, body + width(t)))
}

/// The bytes one value of type `t` takes.
fn width(t: u8) -> usize {
    match t {
        2 => 2,
        3 | 5 => 4,
        _ => 1,
    }
}

fn int(b: &[u8], at: usize, t: u8) -> Option<i64> {
    Some(match t {
        1 => i64::from(rd::u8(b, at)? as i8),
        2 => i64::from(rd::i16(b, at, true)?),
        3 => i64::from(rd::i32(b, at, true)?),
        _ => return None,
    })
}

/// BCF: `src.bytes` is the file inflated — the VCF header as text, then
/// the variants in binary. Its site columns are read back into VCF rows.
fn bcf(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let refused = |doc: Doc, why: &str| doc.note(why.to_string()).body(Body::None);
    if !b.starts_with(b"BCF\x02") {
        return refused(doc, "its blocks do not inflate to a BCF header");
    }
    let Some(header) = rd::u32(b, 5, true).and_then(|n| rd::bytes(b, 9, n as usize)) else {
        return refused(doc, "its header text ends early");
    };
    let header = String::from_utf8_lossy(header);
    let header = header.trim_end_matches('\0');
    // The dictionaries records refer to by number: contigs, and every
    // FILTER, INFO and FORMAT id (PASS is 0), unless `IDX=` says otherwise.
    let (mut contigs, mut names): (Vec<String>, Vec<String>) = (Vec::new(), vec!["PASS".into()]);
    for l in header.lines() {
        let Some((kind, rest)) = l.strip_prefix("##").and_then(|l| l.split_once("=<")) else { continue };
        let field = |key: &str| rest.split([',', '>']).find_map(|f| f.strip_prefix(key)).map(str::to_string);
        let (Some(id), idx) = (field("ID="), field("IDX=").and_then(|i| i.parse::<usize>().ok())) else { continue };
        let list = match kind {
            "contig" => &mut contigs,
            "FILTER" | "INFO" | "FORMAT" => &mut names,
            _ => continue,
        };
        match idx {
            Some(i) if i < 1 << 20 => {
                if list.len() <= i {
                    list.resize(i + 1, String::new());
                }
                list[i] = id;
            }
            _ if !list.contains(&id) => list.push(id),
            _ => {}
        }
    }
    doc = doc.meta("BCF version", format!("2.{}", b[4]));
    // The same file as VCF text: its header, then its site columns.
    let mut text = String::with_capacity(header.len() + 64);
    text.push_str(header);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let mut at = 9 + rd::u32(b, 5, true).unwrap_or(0) as usize;
    let string = |at: &mut usize| -> Option<String> {
        let (_, n, body) = typed(b, *at)?;
        let s = rd::bytes(b, body, n)?;
        *at = body + n;
        Some(String::from_utf8_lossy(s).trim_end_matches('\0').to_string())
    };
    while let (Some(shared), Some(indiv)) = (rd::u32(b, at, true), rd::u32(b, at + 4, true)) {
        let (start, next) = (at + 8, at + 8 + shared as usize + indiv as usize);
        if b.len() < next || shared < 24 || text.len() > 256 << 20 {
            break;
        }
        let chrom = rd::i32(b, start, true).unwrap_or(-1);
        let pos = i64::from(rd::i32(b, start + 4, true).unwrap_or(-1)) + 1;
        let qual = rd::f32(b, start + 12, true).unwrap_or(f32::NAN);
        let alleles = rd::u16(b, start + 18, true).unwrap_or(0) as usize;
        let mut cur = start + 24;
        let row = (|| {
            let id = string(&mut cur)?;
            let mut all = Vec::new();
            for _ in 0..alleles.min(10_000) {
                all.push(string(&mut cur)?);
            }
            let (t, n, body) = typed(b, cur)?;
            let filters: Vec<&str> = (0..n)
                .filter_map(|i| names.get(int(b, body + i * width(t), t)? as usize).map(String::as_str))
                .collect();
            let name =
                usize::try_from(chrom).ok().and_then(|c| contigs.get(c)).cloned().unwrap_or_else(|| chrom.to_string());
            let or_dot = |s: String| if s.is_empty() { ".".to_string() } else { s };
            Some(format!(
                "{name}\t{pos}\t{}\t{}\t{}\t{}\t{}\t.\n",
                or_dot(id),
                or_dot(all.first().cloned().unwrap_or_default()),
                or_dot(all.get(1..).unwrap_or_default().join(",")),
                // A missing quality is one bit pattern of NaN.
                if qual.is_nan() { ".".to_string() } else { crate::plot::num(f64::from(qual)) },
                or_dot(filters.join(";")),
            ))
        })();
        match row {
            Some(row) => text.push_str(&row),
            None => break,
        }
        at = next;
    }
    doc = doc.note("its INFO and genotype fields are not decoded: the info column is left as a dot");
    crate::bio_align::vcf(doc, &Src::of(src.path, text.as_bytes()))
}

// ---- CRAM ----

/// A CRAM integer of one to five bytes at `*at`.
fn itf8(b: &[u8], at: &mut usize) -> Option<i32> {
    let first = *b.get(*at)?;
    let n = first.leading_ones().min(4) as usize;
    let rest = rd::bytes(b, *at + 1, n)?;
    *at += 1 + n;
    let v = match n {
        0 => u32::from(first),
        4 => {
            u32::from(first & 15) << 28
                | u32::from(rest[0]) << 20
                | u32::from(rest[1]) << 12
                | u32::from(rest[2]) << 4
                | u32::from(rest[3] & 15)
        }
        _ => rest.iter().fold(u32::from(first) & (0x7f >> n), |v, r| v << 8 | u32::from(*r)),
    };
    Some(v as i32)
}

/// A CRAM integer of one to nine bytes at `*at`.
fn ltf8(b: &[u8], at: &mut usize) -> Option<i64> {
    let first = *b.get(*at)?;
    let n = first.leading_ones() as usize;
    let rest = rd::bytes(b, *at + 1, n)?;
    *at += 1 + n;
    let lead = if n >= 7 { 0 } else { u64::from(first) & (0x7f >> n) };
    Some(rest.iter().fold(lead, |v, r| v << 8 | u64::from(*r)) as i64)
}

/// CRAM: a file definition, a container that holds the SAM header, then
/// containers of alignments packed against their reference.
fn cram(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let (Some(major), Some(minor)) = (rd::u8(b, 4), rd::u8(b, 5)) else {
        return doc.note("its file definition is cut short: nothing to show").body(Body::None);
    };
    doc = doc.meta("CRAM version", format!("{major}.{minor}"));
    if !(2..=3).contains(&major) {
        return doc
            .note(format!("its containers are laid out as CRAM {major} lays them: this reader walks versions 2 and 3"))
            .body(Body::None);
    }
    let mut at = 26usize;
    let (mut rows, mut total, mut records, mut bases_all, mut names) =
        (Vec::new(), 0usize, 0u64, 0u64, Vec::<String>::new());
    let mut ended = false;
    while let Some(length) = rd::i32(b, at, true).map(|n| n.max(0) as usize) {
        let mut cur = at + 4;
        let head = (|| {
            let (reference, start, span, n) =
                (itf8(b, &mut cur)?, itf8(b, &mut cur)?, itf8(b, &mut cur)?, itf8(b, &mut cur)?);
            if major >= 3 {
                ltf8(b, &mut cur)?
            } else {
                i64::from(itf8(b, &mut cur)?)
            };
            let bases = ltf8(b, &mut cur)?;
            let _blocks = itf8(b, &mut cur)?;
            for _ in 0..itf8(b, &mut cur)?.clamp(0, 1 << 20) {
                itf8(b, &mut cur)?;
            }
            Some((reference, start, span, n, bases))
        })();
        let Some((reference, start, span, n, bases)) = head else { break };
        let blocks = cur + if major >= 3 { 4 } else { 0 };
        if total == 0 {
            // The first container's first block is the SAM header.
            let mut c = blocks;
            let method = rd::u8(b, c).unwrap_or(0);
            c += 2;
            let sizes = (|| Some((itf8(b, &mut c)?, itf8(b, &mut c)?, itf8(b, &mut c)?)))();
            if let Some(data) = sizes.and_then(|(_, size, _)| rd::bytes(b, c, size.max(0) as usize)) {
                let raw = if method == 1 { crate::sci::gunzip(data, 64 << 20).0 } else { data.to_vec() };
                let text = String::from_utf8_lossy(raw.get(4..).unwrap_or_default()).into_owned();
                names = text
                    .lines()
                    .filter(|l| l.starts_with("@SQ"))
                    .filter_map(|l| l.split('\t').find_map(|f| f.strip_prefix("SN:")))
                    .map(str::to_string)
                    .collect();
                doc = crate::bio_align::sam_header(doc, &text);
            }
        } else if n == 0 && reference == -1 && start == 4_542_278 {
            ended = true;
        } else {
            records += n.max(0) as u64;
            bases_all += bases.max(0) as u64;
            if rows.len() < ROW_CAP {
                let name = match reference {
                    -1 => "unmapped".to_string(),
                    -2 => "several references".to_string(),
                    r => names.get(r as usize).cloned().unwrap_or_else(|| r.to_string()),
                };
                let mapped = reference >= 0;
                rows.push(vec![
                    total.to_string(),
                    name,
                    if mapped { start.to_string() } else { String::new() },
                    if mapped { span.to_string() } else { String::new() },
                    n.to_string(),
                    bases.to_string(),
                    crate::util::size(length as u64),
                ]);
            }
        }
        total += 1;
        let Some(next) = blocks.checked_add(length) else { break };
        at = next;
    }
    doc = doc.meta("alignments", records.to_string()).meta("bases", bases_all.to_string());
    if !ended {
        doc = doc.note("it does not end with CRAM's end mark: it may be cut short");
    }
    doc = doc.note("its alignments are packed against their reference: its containers are listed, not its reads");
    doc.summary = format!("{} · {records} alignments", doc.summary);
    let containers = rows.len();
    table(
        doc,
        &["container", "reference", "start", "span", "alignments", "bases", "size"],
        rows,
        containers,
        "containers",
    )
}

// ---- BAI, CSI and tabix ----

/// An index over a BAM or a bgzipped table: for each reference, the
/// bins of its binning scheme and the chunks of the file they point at.
fn index(mut doc: Doc, src: &Src, id: &str) -> Doc {
    let b = src.bytes;
    let int = |at: usize| rd::i32(b, at, true).map(|n| n.max(0) as usize);
    let mut at = 4usize;
    let mut names: Vec<String> = Vec::new();
    // A tabix header: which columns hold the sequence, its start and end.
    let mut tabix = |doc: Doc, at: usize| -> Doc {
        let (Some(format), Some(seq), Some(beg), Some(end)) = (int(at), int(at + 4), int(at + 8), int(at + 12)) else {
            return doc;
        };
        let kind = match format & 0xffff {
            1 => "SAM".to_string(),
            2 => "VCF".to_string(),
            _ => format!(
                "a table: sequence in column {seq}, start in {beg}{}",
                if end > 0 && end != beg { format!(", end in {end}") } else { String::new() }
            ),
        };
        if let Some(text) = int(at + 24).and_then(|n| rd::bytes(b, at + 28, n)) {
            names = text
                .split(|c| *c == 0)
                .filter(|n| !n.is_empty())
                .take(1 << 20)
                .map(|n| String::from_utf8_lossy(n).into_owned())
                .collect();
        }
        doc.meta("indexes", kind)
    };
    let (shift, depth) = match id {
        "csi" => {
            let (Some(shift), Some(depth), Some(aux)) = (int(4), int(8), int(12)) else {
                return empty(doc, "index header");
            };
            if aux >= 28 {
                doc = tabix(doc, 16);
            }
            doc = doc.meta("smallest bin", format!("2^{shift} bases")).meta("levels", depth.to_string());
            at = 16 + aux;
            (shift as u32, depth as u32)
        }
        "tbi" => {
            doc = tabix(doc, 8);
            (14, 5)
        }
        _ => (14, 5),
    };
    // Tabix counts its references before its header, the others after.
    let Some(refs) = int(if id == "tbi" { 4 } else { at }) else { return empty(doc, "reference count") };
    at = if id == "tbi" { 36 + int(32).unwrap_or(0) } else { at + 4 };
    // The pseudo-bin after the last real one holds the mapped and unmapped counts.
    let meta_bin = ((1u64 << (3 * (depth + 1))) - 1) / 7 + 1;
    let (mut rows, mut seen, mut mapped_all, mut unmapped_all) = (Vec::new(), 0usize, 0u64, 0u64);
    'refs: for r in 0..refs.min(10_000_000) {
        let Some(bins) = int(at) else { break };
        at += 4;
        let (mut chunks, mut counts) = (0usize, None);
        for _ in 0..bins {
            let (Some(bin), Some(n)) = (rd::u32(b, at, true), int(at + if id == "csi" { 12 } else { 4 })) else {
                break 'refs;
            };
            at += if id == "csi" { 16 } else { 8 };
            if u64::from(bin) == meta_bin && n == 2 {
                counts = rd::u64(b, at + 16, true).zip(rd::u64(b, at + 24, true));
            } else {
                chunks += n;
            }
            let Some(next) = n.checked_mul(16).and_then(|len| at.checked_add(len)).filter(|next| *next <= b.len())
            else {
                break 'refs;
            };
            at = next;
        }
        // BAI and tabix keep a linear index of 16 kb windows as well.
        let mut windows = String::new();
        if id != "csi" {
            let Some(n) = int(at) else { break };
            windows = n.to_string();
            let Some(next) = n.checked_mul(8).and_then(|len| (at + 4).checked_add(len)).filter(|next| *next <= b.len())
            else {
                break;
            };
            at = next;
        }
        seen += 1;
        let (mapped, unmapped) = counts.map_or((String::new(), String::new()), |(m, u)| {
            mapped_all += m;
            unmapped_all += u;
            (m.to_string(), u.to_string())
        });
        if rows.len() < ROW_CAP {
            let real = bins - usize::from(counts.is_some());
            rows.push(vec![
                names.get(r).cloned().unwrap_or_else(|| (r + 1).to_string()),
                real.to_string(),
                chunks.to_string(),
                windows,
                mapped,
                unmapped,
            ]);
        }
    }
    doc = doc.meta("references", refs.to_string());
    if seen < refs {
        doc = doc.note(format!("{seen} of its {refs} references are in reach"));
    }
    if mapped_all + unmapped_all > 0 {
        doc = doc.meta("records indexed", format!("{mapped_all} placed, {unmapped_all} unplaced among them"));
    }
    if let Some(n) = rd::u64(b, at, true).filter(|_| seen == refs) {
        doc = doc.meta("records with no place", n.to_string());
    }
    let _ = shift;
    doc.summary = format!("{} · {refs} references", doc.summary);
    let columns = ["reference", "bins", "chunks", "16 kb windows", "placed", "unplaced"];
    table(doc, &columns, rows, seen, "references")
}

// ---- PSL ----

/// PSL: one alignment a line, 21 tabbed columns (23 with sequences),
/// under an optional header of five lines.
fn psl(mut doc: Doc, text: &str) -> Doc {
    let (mut rows, mut total, mut with_seq) = (Vec::new(), 0usize, false);
    let (mut queries, mut targets) = (BTreeMap::<String, u64>::new(), BTreeMap::<String, u64>::new());
    for l in text.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let n = |i: usize| f.get(i).and_then(|v| v.trim().parse::<u64>().ok());
        if f.len() < 21 || n(0).is_none() || n(10).is_none() {
            continue;
        }
        total += 1;
        with_seq |= f.len() >= 23;
        for (map, key) in [(&mut queries, f[9]), (&mut targets, f[13])] {
            if map.len() < 100_000 || map.contains_key(key) {
                *map.entry(key.to_string()).or_default() += 1;
            }
        }
        if rows.len() < ROW_CAP {
            let (matches, mis, rep) = (n(0).unwrap_or(0), n(1).unwrap_or(0), n(2).unwrap_or(0));
            let aligned = matches + mis + rep;
            rows.push(vec![
                clip(f[9], 60),
                format!("{} – {} of {}", n(11).unwrap_or(0) + 1, f[12], f[10]),
                f[8].to_string(),
                clip(f[13], 60),
                format!("{} – {} of {}", n(15).unwrap_or(0) + 1, f[16], f[14]),
                matches.to_string(),
                mis.to_string(),
                pct(matches + rep, aligned.max(1)),
                f[17].to_string(),
                (n(5).unwrap_or(0) + n(7).unwrap_or(0)).to_string(),
            ]);
        }
    }
    if total == 0 {
        return empty(doc, "alignments");
    }
    doc = doc
        .meta("alignments", total.to_string())
        .meta("queries", queries.len().to_string())
        .meta("targets", targets.len().to_string())
        .meta("layout", if with_seq { "PSLX: with the aligned sequences" } else { "PSL" });
    doc.summary = format!("{} · {total} alignments", doc.summary);
    let columns = [
        "query",
        "query range",
        "strand",
        "target",
        "target range",
        "matches",
        "mismatches",
        "identity",
        "blocks",
        "gap bases",
    ];
    table(doc, &columns, rows, total, "alignments")
}

// ---- GFA ----

/// GFA: a graph of sequence segments and the links between them, one
/// record a line, its first letter saying which.
fn gfa(mut doc: Doc, text: &str) -> Doc {
    let (mut rows, mut segments, mut length) = (Vec::new(), 0usize, 0u64);
    let mut kinds: BTreeMap<char, u64> = BTreeMap::new();
    let mut degree: BTreeMap<String, u32> = BTreeMap::new();
    let mut version = String::new();
    for l in text.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let Some(kind) = f[0].chars().next().filter(|_| f[0].len() == 1) else { continue };
        *kinds.entry(kind).or_default() += 1;
        match kind {
            'H' => {
                if let Some(v) = f.iter().find_map(|t| t.strip_prefix("VN:Z:")) {
                    version = v.to_string();
                }
            }
            'S' if f.len() >= 3 => {
                segments += 1;
                // GFA 2 puts the length before the sequence.
                let two = f.len() >= 4 && f[2].parse::<u64>().is_ok() && !f[3].contains(':');
                let seq = if two { f[3] } else { f[2] };
                let said = if two {
                    f[2].parse().ok()
                } else {
                    f.iter().find_map(|t| t.strip_prefix("LN:i:")).and_then(|v| v.parse::<u64>().ok())
                };
                let len = said.unwrap_or(if seq == "*" { 0 } else { seq.len() as u64 });
                length += len;
                if rows.len() < ROW_CAP {
                    let tags: Vec<&str> =
                        f.iter().skip(if two { 4 } else { 3 }).copied().filter(|t| !t.starts_with("LN:")).collect();
                    rows.push(vec![
                        clip(f[1], 60),
                        len.to_string(),
                        String::new(),
                        clip(seq, 60),
                        clip(&tags.join(" "), 120),
                    ]);
                }
            }
            // A link or an edge joins two segments.
            'L' | 'C' if f.len() >= 4 => {
                for name in [f[1], f[3]] {
                    if degree.len() < 1_000_000 || degree.contains_key(name) {
                        *degree.entry(name.to_string()).or_default() += 1;
                    }
                }
            }
            'E' if f.len() >= 4 => {
                for name in [f[2], f[3]] {
                    let name = name.trim_end_matches(['+', '-']);
                    if degree.len() < 1_000_000 || degree.contains_key(name) {
                        *degree.entry(name.to_string()).or_default() += 1;
                    }
                }
            }
            _ => {}
        }
    }
    if segments == 0 && kinds.is_empty() {
        return empty(doc, "graph records");
    }
    for r in &mut rows {
        r[2] = degree.get(&r[0]).copied().unwrap_or(0).to_string();
    }
    if !version.is_empty() {
        doc = doc.meta("version", version);
    }
    let name = |k: &char| match k {
        'H' => "header",
        'S' => "segments",
        'L' => "links",
        'C' => "containments",
        'P' => "paths",
        'W' => "walks",
        'E' => "edges",
        'F' => "fragments",
        'G' => "gaps",
        'O' | 'U' => "groups",
        _ => "other",
    };
    let said: Vec<String> =
        kinds.iter().filter(|(k, _)| **k != 'H' && **k != '#').map(|(k, n)| format!("{n} {}", name(k))).collect();
    doc = doc
        .meta("records", said.join(", "))
        .meta("segments", segments.to_string())
        .meta("total length", format!("{length} bases"));
    doc.summary = format!("{} · {segments} segments", doc.summary);
    table(doc, &["segment", "length", "links", "sequence", "tags"], rows, segments, "segments")
}

#[cfg(test)]
mod tests {
    use crate::sci::lab::{id, meta, open, table};

    fn gz(b: &[u8]) -> Vec<u8> {
        use std::io::Write as _;
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(b).unwrap();
        z.finish().unwrap()
    }

    #[test]
    fn a_bcf_reads_back_into_its_vcf_rows() {
        let header = "##fileformat=VCFv4.2\n##FILTER=<ID=PASS,Description=\"All filters passed\">\n##FILTER=<ID=q10,Description=\"Low\">\n\
            ##contig=<ID=chr1,length=1000>\n##contig=<ID=chr2,length=500>\n##INFO=<ID=DP,Number=1,Type=Integer,Description=\"Depth\">\n\
            #CHROM\tPOS\tID\tREF\tALT\tQUAL\tFILTER\tINFO\n\0";
        let mut b = b"BCF\x02\x02".to_vec();
        b.extend((header.len() as u32).to_le_bytes());
        b.extend(header.bytes());
        let string = |s: &str| [vec![(s.len() as u8) << 4 | 7], s.as_bytes().to_vec()].concat();
        let record = |chrom: i32, pos: i32, qual: f32, id: &str, alleles: &[&str], filter: Option<u8>| {
            let mut s = Vec::new();
            s.extend(chrom.to_le_bytes());
            s.extend(pos.to_le_bytes());
            s.extend(1i32.to_le_bytes());
            s.extend(qual.to_le_bytes());
            s.extend(((alleles.len() as u32) << 16).to_le_bytes());
            s.extend(0u32.to_le_bytes());
            s.extend(string(id));
            for a in alleles {
                s.extend(string(a));
            }
            match filter {
                Some(f) => s.extend([0x11, f]),
                None => s.push(0x01),
            }
            [(s.len() as u32).to_le_bytes().to_vec(), 0u32.to_le_bytes().to_vec(), s].concat()
        };
        b.extend(record(0, 99, 50.0, "rs1", &["A", "G"], Some(0)));
        b.extend(record(1, 299, f32::from_bits(0x7f80_0001), "", &["AT", "A", "ATT"], Some(1)));
        let bytes = gz(&b);
        let doc = open("calls.bcf", &bytes);
        assert_eq!(doc.format, "bcf");
        assert_eq!(
            (meta(&doc, "BCF version"), meta(&doc, "variants"), meta(&doc, "per chromosome")),
            ("2.2", "2", "chr1 1, chr2 1")
        );
        let (_, rows, _) = table(&doc);
        assert_eq!(rows[0][..7], ["chr1", "100", "rs1", "A", "G", "50", "PASS"]);
        assert_eq!(rows[1][..7], ["chr2", "300", ".", "AT", "A,ATT", ".", "q10"]);
        assert_eq!(id("calls.bin", &bytes), "bcf");
        for cut in [0, 5, 9, 60, b.len() - 3] {
            _ = crate::sci::read(&crate::scratch::file("cut.bcf", gz(&b[..cut])), Some("bcf")).unwrap();
        }
    }

    #[test]
    fn a_cram_lists_its_containers() {
        let mut b = b"CRAM\x03\x00".to_vec();
        b.extend([0u8; 20]);
        // The header container: one raw block of the SAM header.
        let sam = "@HD\tVN:1.6\tSO:coordinate\n@SQ\tSN:chr1\tLN:1000\n";
        let mut block = vec![0u8, 0, 0];
        let data = [(sam.len() as i32).to_le_bytes().to_vec(), sam.as_bytes().to_vec()].concat();
        block.extend([data.len() as u8, data.len() as u8]);
        block.extend(&data);
        block.extend([0u8; 4]);
        let container = |reference: &[u8], start: &[u8], span: u8, n: u8, bases: u8, body: &[u8]| {
            let mut c = (body.len() as i32).to_le_bytes().to_vec();
            c.extend(reference);
            c.extend(start);
            c.extend([span, n, 0, bases, 1, 0]);
            c.extend([0u8; 4]);
            c.extend(body);
            c
        };
        b.extend(container(&[0], &[0], 0, 0, 0, &block));
        b.extend(container(&[0], &[100], 50, 7, 70, &[1, 2, 3]));
        // The end mark: reference -1, start 4542278, no records.
        b.extend(container(&[0xff, 0xff, 0xff, 0xff, 0x0f], &[0xe0, 0x45, 0x4f, 0x46], 0, 0, 0, &[]));
        let doc = open("reads.cram", &b);
        assert_eq!(doc.format, "cram");
        assert_eq!(
            (meta(&doc, "CRAM version"), meta(&doc, "references"), meta(&doc, "alignments"), meta(&doc, "bases")),
            ("3.0", "1 (1000 bases)", "7", "70")
        );
        assert_eq!(table(&doc).1[0][..6], ["1", "chr1", "100", "50", "7", "70"]);
        assert!(!doc.notes.iter().any(|n| n.contains("cut short")), "{:?}", doc.notes);
        for cut in [0, 5, 26, 40, b.len() - 3] {
            _ = crate::sci::read(&crate::scratch::file("cut.cram", &b[..cut]), Some("cram")).unwrap();
        }
    }

    #[test]
    fn an_index_lists_its_references() {
        // A BAI of one reference: one real bin of two chunks, the
        // pseudo-bin with its counts, and three windows.
        let mut b = b"BAI\x01".to_vec();
        b.extend(1i32.to_le_bytes());
        b.extend(2i32.to_le_bytes());
        b.extend(4681u32.to_le_bytes());
        b.extend(2i32.to_le_bytes());
        b.extend([0u8; 32]);
        b.extend(37450u32.to_le_bytes());
        b.extend(2i32.to_le_bytes());
        b.extend([0u8; 16]);
        b.extend(90u64.to_le_bytes());
        b.extend(4u64.to_le_bytes());
        b.extend(3i32.to_le_bytes());
        b.extend([0u8; 24]);
        b.extend(5u64.to_le_bytes());
        let doc = open("reads.bam.bai", &b);
        assert_eq!(doc.format, "bai");
        assert_eq!(
            (meta(&doc, "references"), meta(&doc, "records indexed"), meta(&doc, "records with no place")),
            ("1", "90 placed, 4 unplaced among them", "5")
        );
        assert_eq!(table(&doc).1[0], ["1", "1", "2", "3", "90", "4"]);
        // A tabix index names its sequences.
        let mut t = b"TBI\x01".to_vec();
        for v in [1i32, 2, 1, 2, 0, 35, 0, 5] {
            t.extend(v.to_le_bytes());
        }
        t.extend(b"chr1\0");
        t.extend(0i32.to_le_bytes());
        t.extend(0i32.to_le_bytes());
        let bytes = gz(&t);
        let doc = open("calls.vcf.gz.tbi", &bytes);
        assert_eq!((doc.format.as_str(), meta(&doc, "indexes")), ("tbi", "VCF"));
        assert_eq!(table(&doc).1[0][..3], ["chr1", "0", "0"]);
        for cut in [0, 6, 20, 50, b.len() - 3] {
            _ = crate::sci::read(&crate::scratch::file("cut.bai", &b[..cut]), Some("bai")).unwrap();
        }
    }

    #[test]
    fn psl_and_gfa_are_tables() {
        let psl = "psLayout version 3\n\nmatch\tmis- \n     \tmatch\n-----\n\
            59\t1\t0\t0\t1\t10\t1\t20\t+\tquery1\t100\t10\t80\tchr1\t5000\t999\t1079\t2\t30,30,\t10,50,\t999,1049,\n";
        let doc = open("hits.psl", psl);
        assert_eq!(doc.format, "psl");
        assert_eq!((meta(&doc, "alignments"), meta(&doc, "queries"), meta(&doc, "layout")), ("1", "1", "PSL"));
        assert_eq!(
            table(&doc).1[0],
            ["query1", "11 – 80 of 100", "+", "chr1", "1000 – 1079 of 5000", "59", "1", "98.3 %", "2", "30"]
        );
        assert_eq!(id("hits.txt", psl), "psl");
        let gfa = "H\tVN:Z:1.0\nS\ts1\tACGTAC\tRC:i:4\nS\ts2\t*\tLN:i:100\nL\ts1\t+\ts2\t-\t3M\nP\tp1\ts1+,s2-\t3M\n";
        let doc = open("graph.gfa", gfa);
        assert_eq!(doc.format, "gfa");
        assert_eq!(
            (meta(&doc, "version"), meta(&doc, "records"), meta(&doc, "total length")),
            ("1.0", "1 links, 1 paths, 2 segments", "106 bases")
        );
        assert_eq!(table(&doc).1[0], ["s1", "6", "1", "ACGTAC", "RC:i:4"]);
        assert_eq!(table(&doc).1[1][..3], ["s2", "100", "1"]);
    }
}
