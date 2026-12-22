//! What a sequencer writes: ABIF traces (`.ab1`, `.fsa`) drawn as
//! their chromatogram, 454 flowgram files (`.sff`) as a table of their
//! reads, and UCSC nib sequences.

use crate::bio::{clip, empty, pct};
use crate::plot::{Chart, Series, rd};
use crate::schema::{Body, Doc, ROW_CAP};
use crate::sci::{Src, table};

/// The formats this module reads.
pub(crate) const IDS: &[&str] = &["ab1", "sff", "nib"];

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    match id {
        "ab1" => abif(doc, src),
        "sff" => sff(doc, src),
        _ => nib(doc, src),
    }
}

// ---- ABIF ----

/// One directory entry: where its data is, how many elements of what size.
struct Entry {
    name: [u8; 4],
    number: u32,
    size: usize,
    count: usize,
    /// The data's place: in the file, or (four bytes or fewer) in the
    /// entry's own offset field.
    at: usize,
}

/// The directory of an ABIF file.
fn entries(b: &[u8]) -> Vec<Entry> {
    let entry = |at: usize| -> Option<Entry> {
        let (size, count) = (rd::u16(b, at + 10, false)? as usize, rd::u32(b, at + 12, false)? as usize);
        let bytes = rd::u32(b, at + 16, false)? as usize;
        Some(Entry {
            name: rd::bytes(b, at, 4)?.try_into().ok()?,
            number: rd::u32(b, at + 4, false)?,
            size,
            count,
            at: if bytes <= 4 { at + 20 } else { rd::u32(b, at + 20, false)? as usize },
        })
    };
    // The entry at byte 6 says where the directory is and how long.
    let Some(root) = entry(6) else { return Vec::new() };
    (0..root.count.min(100_000)).map_while(|i| entry(root.at.checked_add(i.checked_mul(28)?)?)).collect()
}

/// ABIF: a directory of named, numbered items — the four dyes' traces,
/// the bases called from them and where each was called.
fn abif(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let dir = entries(b);
    if dir.is_empty() {
        return doc.note("its directory is out of reach: nothing to show").body(Body::None);
    }
    let find = |name: &[u8; 4], number: u32| dir.iter().find(|e| &e.name == name && e.number == number);
    let bytes = |e: &Entry| rd::bytes(b, e.at, e.count.checked_mul(e.size.max(1))?);
    // Text as it lies, or a Pascal string behind its length byte.
    let text = |name: &[u8; 4], number: u32| -> Option<String> {
        let e = find(name, number)?;
        let raw = bytes(e)?;
        let raw = if raw.first().is_some_and(|n| *n as usize == raw.len() - 1) { &raw[1..] } else { raw };
        Some(String::from_utf8_lossy(raw).trim_matches(['\0', ' ']).to_string()).filter(|t| !t.is_empty())
    };
    let shorts = |name: &[u8; 4], number: u32| -> Vec<f64> {
        find(name, number)
            .filter(|e| e.size == 2)
            .and_then(bytes)
            .map(|d| d.as_chunks::<2>().0.iter().map(|c| f64::from(i16::from_be_bytes([c[0], c[1]]))).collect())
            .unwrap_or_default()
    };
    for (name, number, label) in
        [(b"SMPL", 1, "sample"), (b"MODL", 1, "instrument model"), (b"MCHN", 1, "machine"), (b"DySN", 1, "dye set")]
    {
        if let Some(v) = text(name, number) {
            doc = doc.meta(label, clip(&v, 120));
        }
    }
    // The bases as the base caller called them, else as edited.
    let bases = text(b"PBAS", 2).or_else(|| text(b"PBAS", 1)).unwrap_or_default();
    let calls = { Some(shorts(b"PLOC", 2)).filter(|p| !p.is_empty()).unwrap_or_else(|| shorts(b"PLOC", 1)) };
    if !bases.is_empty() {
        doc = doc.meta("bases called", bases.len().to_string()).meta("sequence", clip(&bases, 240));
        if let Some(q) = find(b"PCON", 2).or(find(b"PCON", 1)).and_then(bytes).filter(|q| !q.is_empty()) {
            let mean = q.iter().map(|v| f64::from(*v)).sum::<f64>() / q.len() as f64;
            let good = q.iter().filter(|v| **v >= 20).count();
            doc =
                doc.meta("quality", format!("mean Q{mean:.1} · {} at Q20 or better", pct(good as u64, q.len() as u64)));
        }
    }
    // The traces: analysed (9–12) when bases were called, else raw (1–4).
    let analysed = [9, 10, 11, 12].map(|n| shorts(b"DATA", n));
    let (traces, what) = if analysed.iter().any(|t| !t.is_empty()) {
        (analysed, "analysed")
    } else {
        ([1, 2, 3, 4].map(|n| shorts(b"DATA", n)), "raw")
    };
    let scans = traces.iter().map(Vec::len).max().unwrap_or(0);
    doc = doc.meta("scans", scans.to_string());
    doc.summary = if bases.is_empty() {
        format!("{} · {scans} scans", doc.summary)
    } else {
        format!("{} · {} bases", doc.summary, bases.len())
    };
    if scans == 0 {
        return doc.note("it holds no trace").body(Body::None);
    }
    // A sequencing run names each trace by its base (`FWO_`), a fragment
    // run by its dye.
    let order = text(b"FWO_", 1).unwrap_or_default();
    let names: Vec<String> = (0..4)
        .map(|i| match order.chars().nth(i).filter(|_| !bases.is_empty()) {
            Some(base) => base.to_string(),
            None => text(b"DyeN", i as u32 + 1).unwrap_or_else(|| format!("dye {}", i + 1)),
        })
        .collect();
    // A whole run is tens of thousands of scans: the drawing is a
    // stretch of it a person can read — 60 bases from the 30th, or
    // every scan of a short or baseless run thinned to the chart's width.
    let (from, to, title) = if calls.len() > 100 {
        let (a, z) = (calls[30].max(0.0) as usize, (calls[90].max(0.0) as usize).min(scans));
        (a.min(z), z, format!("Bases 31 to 90 of {} ({what} traces, scans {a} to {z})", bases.len()))
    } else {
        (0, scans, format!("All {scans} scans ({what} traces)"))
    };
    let step = (to - from).div_ceil(3000).max(1);
    let series = traces
        .iter()
        .zip(&names)
        .filter(|(t, _)| !t.is_empty())
        .map(|(t, name)| Series {
            name: name.clone(),
            points: (from..to.min(t.len())).step_by(step).map(|i| (i as f64, t[i])).collect(),
        })
        .collect();
    let chart = Chart { title, x_label: "scan".into(), y_label: "signal".into(), series, ..Chart::default() };
    match chart.body() {
        Some(body) => doc.body(body),
        None => doc.note("its traces hold no values").body(Body::None),
    }
}

// ---- SFF ----

/// SFF: a header, then each read's name, flowgram, bases and qualities,
/// everything padded to eight bytes; an index may lie among the reads.
fn sff(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let (Some(index_at), Some(index_len), Some(reads), Some(head), Some(key_len), Some(flows)) = (
        rd::u64(b, 8, false),
        rd::u32(b, 16, false),
        rd::u32(b, 20, false),
        rd::u16(b, 24, false),
        rd::u16(b, 26, false),
        rd::u16(b, 28, false),
    ) else {
        return doc.note("its header is cut short: nothing to show").body(Body::None);
    };
    let (flows, key_len) = (flows as usize, key_len as usize);
    doc = doc
        .meta("reads", reads.to_string())
        .meta("flows a read", flows.to_string())
        .meta("flow order", clip(&rd::text(b, 31, flows), 60))
        .meta("key", rd::text(b, 31 + flows, key_len));
    let pad = |n: usize| n.div_ceil(8) * 8;
    let (mut at, mut rows, mut seen, mut bases_all) = (pad(head as usize), Vec::new(), 0u32, 0u64);
    while seen < reads {
        // The index is skipped where it lies.
        if at as u64 == index_at && index_len > 0 {
            at = pad(at + index_len as usize);
        }
        let (Some(read_head), Some(name_len), Some(bases)) =
            (rd::u16(b, at, false), rd::u16(b, at + 2, false), rd::u32(b, at + 4, false))
        else {
            break;
        };
        let (name_len, bases) = (name_len as usize, bases as usize);
        let clip_at = |o: usize| rd::u16(b, at + o, false).unwrap_or(0) as usize;
        // The read as trimmed: past the quality and adapter clips.
        let left = clip_at(8).max(clip_at(12)).max(1);
        let right = [clip_at(10), clip_at(14)].into_iter().filter(|c| *c > 0).min().unwrap_or(bases).min(bases);
        let data = at + pad(read_head as usize);
        let seq_at = data + 2 * flows + bases;
        let Some(quals) = rd::bytes(b, seq_at + bases, bases) else { break };
        seen += 1;
        bases_all += bases as u64;
        if rows.len() < ROW_CAP {
            let mean = if bases > 0 { quals.iter().map(|q| f64::from(*q)).sum::<f64>() / bases as f64 } else { 0.0 };
            rows.push(vec![
                rd::text(b, at + 16, name_len),
                bases.to_string(),
                if right >= left { format!("{left} – {right} ({})", right + 1 - left) } else { "none".into() },
                format!("Q{mean:.1}"),
                clip(&rd::text(b, seq_at, bases), 80),
            ]);
        }
        at = data + pad(2 * flows + 3 * bases);
    }
    if seen < reads {
        doc = doc.note(format!("{seen} of its {reads} reads are in reach"));
    }
    doc = doc.meta("bases", bases_all.to_string());
    doc.summary = format!("{} · {reads} reads", doc.summary);
    table(doc, &["read", "bases", "kept after clipping", "mean quality", "sequence"], rows, seen as usize, "reads")
}

// ---- nib ----

/// nib: a signature, a base count, then two bases a byte — the high
/// bit of each four marks it masked (lower case).
fn nib(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let le = match (rd::u32(b, 0, true), rd::u32(b, 0, false)) {
        (Some(0x6BE9_3D3A), _) => true,
        (_, Some(0x6BE9_3D3A)) => false,
        _ => return empty(doc, "nib signature"),
    };
    let Some(n) = rd::u32(b, 4, le).map(|n| n as usize) else { return empty(doc, "base count") };
    let (mut counts, mut masked) = ([0u64; 5], 0u64);
    let mut shown = String::new();
    for i in 0..n {
        let Some(byte) = b.get(8 + i / 2) else { break };
        let v = if i % 2 == 0 { byte >> 4 } else { byte & 15 };
        counts[(v & 7).min(4) as usize] += 1;
        masked += u64::from(v & 8 != 0);
        if i < 4000 {
            let c = b"TCAGN"[(v & 7).min(4) as usize] as char;
            shown.push(if v & 8 != 0 { c.to_ascii_lowercase() } else { c });
        }
    }
    let read: u64 = counts.iter().sum();
    doc = doc
        .meta("bases", n.to_string())
        .meta("byte order", if le { "little-endian" } else { "big-endian" })
        .meta(
            "composition",
            format!("A {} · C {} · G {} · T {} · N {}", counts[2], counts[1], counts[3], counts[0], counts[4]),
        )
        .meta("GC content", pct(counts[1] + counts[3], (read - counts[4]).max(1)))
        .meta("masked (lower case)", format!("{masked} ({})", pct(masked, read.max(1))));
    if (read as usize) < n {
        doc = doc.note(format!("{read} of its {n} bases are in reach"));
    }
    if n > 4000 {
        doc = doc.note("its first 4000 bases are shown");
    }
    doc.summary = format!("{} · {n} bases", doc.summary);
    // The sequence itself, sixty bases a row.
    let rows: Vec<Vec<String>> = shown
        .as_bytes()
        .chunks(60)
        .enumerate()
        .map(|(i, c)| vec![(i * 60 + 1).to_string(), String::from_utf8_lossy(c).into_owned()])
        .collect();
    let total = n.div_ceil(60);
    table(doc, &["from base", "sequence"], rows, total, "rows of sixty bases")
}

#[cfg(test)]
mod tests {
    use crate::schema::Body;
    use crate::sci::lab;

    /// An ABIF file of the given items: (name, number, element size, data).
    fn abif(items: &[(&[u8; 4], u32, u16, Vec<u8>)]) -> Vec<u8> {
        let mut data: Vec<u8> = Vec::new();
        let mut dir = Vec::new();
        let base = 34usize;
        for (name, number, size, d) in items {
            dir.extend(*name);
            dir.extend(number.to_be_bytes());
            dir.extend(2u16.to_be_bytes());
            dir.extend(size.to_be_bytes());
            dir.extend(((d.len() / *size as usize) as u32).to_be_bytes());
            dir.extend((d.len() as u32).to_be_bytes());
            if d.len() <= 4 {
                let mut inline = d.clone();
                inline.resize(4, 0);
                dir.extend(inline);
            } else {
                dir.extend(((base + data.len()) as u32).to_be_bytes());
                data.extend(d);
            }
            dir.extend([0u8; 4]);
        }
        let mut b = b"ABIF\x00\x65tdir".to_vec();
        b.extend(1u32.to_be_bytes());
        b.extend(1023u16.to_be_bytes());
        b.extend(28u16.to_be_bytes());
        b.extend((items.len() as u32).to_be_bytes());
        b.extend((dir.len() as u32).to_be_bytes());
        b.extend(((base + data.len()) as u32).to_be_bytes());
        b.extend([0u8; 4]);
        assert_eq!(b.len(), base);
        b.extend(data);
        b.extend(dir);
        b
    }

    #[test]
    fn an_abif_trace_is_drawn_with_its_bases() {
        let trace =
            |peak: i16| (0..40i16).flat_map(|i| (peak - (i - 20).abs() * 10).max(0).to_be_bytes()).collect::<Vec<u8>>();
        let f = abif(&[
            (b"SMPL", 1, 1, b"\x08sample-7".to_vec()),
            (b"FWO_", 1, 1, b"GATC".to_vec()),
            (b"PBAS", 1, 1, b"GATTACA".to_vec()),
            (b"PCON", 1, 1, vec![30, 30, 30, 30, 10, 30, 30]),
            (b"PLOC", 1, 2, (0..7i16).flat_map(|i| (i * 5 + 3).to_be_bytes()).collect()),
            (b"DATA", 9, 2, trace(200)),
            (b"DATA", 10, 2, trace(150)),
            (b"DATA", 11, 2, trace(100)),
            (b"DATA", 12, 2, trace(50)),
        ]);
        let doc = lab::open("read.ab1", &f);
        assert_eq!(doc.format, "ab1");
        for (k, v) in [
            ("sample", "sample-7"),
            ("bases called", "7"),
            ("sequence", "GATTACA"),
            ("scans", "40"),
            ("quality", "mean Q27.1 · 85.7 % at Q20 or better"),
        ] {
            assert_eq!(lab::meta(&doc, k), v, "{k}");
        }
        let svg = lab::svg(&doc);
        assert!(svg.contains("All 40 scans (analysed traces)") && svg.contains(">scan<"), "{svg}");
        for base in ["G", "A", "T", "C"] {
            assert!(svg.contains(&format!(">{base}<")), "{base} in the legend");
        }
        assert_eq!(lab::id("read.bin", &f), "ab1");
        for cut in [0, 6, 20, 34, f.len() - 30, f.len() - 1] {
            _ = crate::sci::read(&crate::scratch::file("cut.ab1", &f[..cut]), Some("ab1")).unwrap();
        }
    }

    #[test]
    fn an_sff_lists_its_reads_past_an_index_among_them() {
        let pad = |b: &mut Vec<u8>| b.resize(b.len().div_ceil(8) * 8, 0);
        let mut b = b".sff\0\0\0\x01".to_vec();
        b.extend([0u8; 8]);
        b.extend(8u32.to_be_bytes());
        b.extend(2u32.to_be_bytes());
        b.extend(40u16.to_be_bytes());
        b.extend(4u16.to_be_bytes());
        b.extend(4u16.to_be_bytes());
        b.push(1);
        b.extend(b"TACGTCAG");
        pad(&mut b);
        assert_eq!(b.len(), 40);
        let read = |b: &mut Vec<u8>, name: &str, seq: &str, left: u16, right: u16| {
            let head = (16 + name.len()).div_ceil(8) * 8;
            b.extend((head as u16).to_be_bytes());
            b.extend((name.len() as u16).to_be_bytes());
            b.extend((seq.len() as u32).to_be_bytes());
            for v in [left, right, 0, 0] {
                b.extend(v.to_be_bytes());
            }
            b.extend(name.bytes());
            pad(b);
            b.extend([0u8; 8]);
            b.extend(vec![1u8; seq.len()]);
            b.extend(seq.bytes());
            b.extend(vec![30u8; seq.len()]);
            pad(b);
        };
        read(&mut b, "read-one", "TCAGACGT", 5, 8);
        // The index, where the header says it is.
        let at = b.len() as u64;
        b[8..16].copy_from_slice(&at.to_be_bytes());
        b.extend([0xee; 8]);
        read(&mut b, "read-two", "TCAGGG", 0, 0);
        let doc = lab::open("run.sff", &b);
        assert_eq!(doc.format, "sff");
        assert_eq!(
            (lab::meta(&doc, "reads"), lab::meta(&doc, "flow order"), lab::meta(&doc, "key"), lab::meta(&doc, "bases")),
            ("2", "TACG", "TCAG", "14")
        );
        let (_, rows, total) = lab::table(&doc);
        assert_eq!(total, 2);
        assert_eq!(rows[0], ["read-one", "8", "5 – 8 (4)", "Q30.0", "TCAGACGT"]);
        assert_eq!(rows[1][..3], ["read-two", "6", "1 – 6 (6)"]);
        for cut in [0, 20, 39, 50, b.len() - 4] {
            _ = crate::sci::read(&crate::scratch::file("cut.sff", &b[..cut]), Some("sff")).unwrap();
        }
    }

    #[test]
    fn a_nib_is_its_bases() {
        // T C A G N, then a masked a: two bases a byte.
        let mut b = 0x6BE9_3D3Au32.to_le_bytes().to_vec();
        b.extend(6u32.to_le_bytes());
        b.extend([0x01, 0x23, 0x4a]);
        let doc = lab::open("chr.nib", &b);
        assert_eq!(doc.format, "nib");
        assert_eq!((lab::meta(&doc, "bases"), lab::meta(&doc, "composition")), ("6", "A 2 · C 1 · G 1 · T 1 · N 1"));
        assert_eq!(lab::meta(&doc, "masked (lower case)"), "1 (16.7 %)");
        assert_eq!(lab::table(&doc).1[0], ["1", "TCAGNa"]);
        let cut = crate::sci::read(&crate::scratch::file("cut.nib", &b[..9]), Some("nib")).unwrap();
        assert!(cut.notes.iter().any(|n| n.contains("2 of its 6 bases")), "{:?}", cut.notes);
        assert!(matches!(
            crate::sci::read(&crate::scratch::file("no.nib", b"nope"), Some("nib")).unwrap().body,
            Body::None
        ));
    }
}
