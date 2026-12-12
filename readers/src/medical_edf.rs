//! EDF, EDF+ and BDF biosignal recordings: the signals drawn as traces,
//! one lane each, over the recording's first seconds. The header's
//! patient and recording fields and its start date are never shown.

use crate::plot::{Chart, Kind, Series, num, rd};
use crate::schema::{Body, Doc};
use crate::sci::Src;

/// The most signals one header may name, and the most drawn.
const SIGNAL_CAP: usize = 4096;
const LANES: usize = 16;
/// The seconds drawn, and the most points one trace keeps.
const SECONDS: f64 = 10.0;
const POINTS: usize = 3000;

/// One signal as its header describes it.
struct Signal {
    label: String,
    unit: String,
    physical: (f64, f64),
    digital: (f64, f64),
    prefilter: String,
    /// Samples in one data record.
    samples: usize,
}

/// The header field of `n` bytes at `at`, trimmed.
fn field(b: &[u8], at: usize, n: usize) -> Option<String> {
    Some(String::from_utf8_lossy(rd::bytes(b, at, n)?).trim().to_string())
}

/// An EDF or BDF recording.
pub(crate) fn edf(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let bdf = b.starts_with(b"\xffBIOSEMI");
    let refused = |doc: Doc, why: &str| doc.note(why.to_string()).body(Body::None);
    let number = |at: usize, n: usize| field(b, at, n).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
    let (Some(header), Some(records), Some(duration), Some(count)) =
        (number(184, 8), number(236, 8), number(244, 8), number(252, 4))
    else {
        return refused(doc, "its header is cut short or not numbers: nothing to show");
    };
    let count = count as usize;
    if count == 0 || count > SIGNAL_CAP {
        return refused(doc, "its header names no signals: nothing to show");
    }
    let reserved = field(b, 192, 44).unwrap_or_default();
    let kind = match (bdf, reserved.get(..5)) {
        (true, Some("BDF+C" | "BDF+D")) => "BDF+ (24-bit)",
        (true, _) => "BDF (24-bit)",
        (_, Some("EDF+C")) => "EDF+, continuous",
        (_, Some("EDF+D")) => "EDF+, with gaps",
        _ => "EDF",
    };
    // The signal fields lie one kind after another, each `count` times.
    let column = |skip: usize, width: usize, i: usize| field(b, 256 + skip * count + width * i, width);
    let mut signals = Vec::with_capacity(count);
    for i in 0..count {
        let real = |skip: usize| column(skip, 8, i).and_then(|v| v.parse::<f64>().ok());
        let (Some(label), Some(unit), Some(prefilter), Some(samples)) =
            (column(0, 16, i), column(96, 8, i), column(136, 80, i), real(216))
        else {
            return refused(doc, "its signal headers are cut short: nothing to show");
        };
        signals.push(Signal {
            label,
            unit,
            physical: (real(104).unwrap_or(0.0), real(112).unwrap_or(0.0)),
            digital: (real(120).unwrap_or(0.0), real(128).unwrap_or(0.0)),
            prefilter,
            samples: if samples.is_finite() && samples >= 0.0 { samples as usize } else { 0 },
        });
    }
    let annotations = |s: &Signal| s.label.ends_with("Annotations");
    let traces: Vec<&Signal> = signals.iter().filter(|s| !annotations(s) && s.samples > 0).collect();
    doc = doc.meta("kind", kind).meta("signals", traces.len().to_string());
    let records = if records >= 0.0 { records as u64 } else { 0 };
    doc = doc.meta("data records", format!("{records} of {} s", num(duration)));
    let total = records as f64 * duration;
    if total > 0.0 {
        let (h, m, s) = ((total / 3600.0) as u64, (total / 60.0) as u64 % 60, total % 60.0);
        doc = doc.meta(
            "duration",
            if h > 0 {
                format!("{h} h {m} min {s:.0} s")
            } else if m > 0 {
                format!("{m} min {s:.0} s")
            } else {
                format!("{} s", num(s))
            },
        );
    }
    let rate = |s: &Signal| if duration > 0.0 { s.samples as f64 / duration } else { 0.0 };
    // The signals said by what they share: `Fp1, Fp2 (µV, 256 Hz)`.
    let mut groups: Vec<(String, Vec<&str>)> = Vec::new();
    for s in &traces {
        let what =
            format!("{}{} Hz", if s.unit.is_empty() { String::new() } else { format!("{}, ", s.unit) }, num(rate(s)));
        match groups.iter_mut().find(|g| g.0 == what) {
            Some(g) => g.1.push(&s.label),
            None => groups.push((what, vec![&s.label])),
        }
    }
    for (what, labels) in groups.iter().take(8) {
        let shown: Vec<&str> = labels.iter().take(40).copied().collect();
        let more = if labels.len() > 40 { format!(", … ({} in all)", labels.len()) } else { String::new() };
        doc = doc.meta(format!("at {what}"), format!("{}{more}", shown.join(", ")));
    }
    if let Some(f) = traces.iter().map(|s| s.prefilter.as_str()).find(|f| !f.is_empty()) {
        let all = traces.iter().all(|s| s.prefilter == f);
        doc = doc.meta("filters", if all { f.to_string() } else { format!("{f} (the first signal's; others differ)") });
    }
    if signals.iter().any(annotations) {
        doc = doc.meta("annotations", "it carries an annotation signal: its text is not shown");
    }
    doc = doc.note("its patient and recording fields and its start date are withheld");
    doc.summary = format!("{} · {} signals", doc.summary, traces.len());
    if traces.is_empty() {
        return refused(doc, "it holds no signal samples");
    }
    // One data record: every signal's samples one after another.
    let width = if bdf { 3 } else { 2 };
    let record_len: usize = signals.iter().map(|s| s.samples.saturating_mul(width)).fold(0, usize::saturating_add);
    let start = header as usize;
    let have = b.len().saturating_sub(start) / record_len.max(1);
    if have == 0 {
        return refused(doc, "its samples are out of reach: only the header is shown");
    }
    if (have as u64) < records {
        doc = doc.note(format!("{have} of its {records} data records are in reach"));
    }
    let wanted = if duration > 0.0 { (SECONDS / duration).ceil() as usize } else { 1 }.clamp(1, have);
    let sample = |at: usize| -> Option<f64> {
        Some(if bdf {
            let v = rd::bytes(b, at, 3)?;
            f64::from((i32::from(v[2] as i8) << 16) | (i32::from(v[1]) << 8) | i32::from(v[0]))
        } else {
            f64::from(rd::i16(b, at, true)?)
        })
    };
    let mut series = Vec::new();
    let mut offset = 0usize;
    for s in &signals {
        let mine = offset;
        offset += s.samples * width;
        if annotations(s) || s.samples == 0 || series.len() >= LANES {
            continue;
        }
        // A stored value on the digital range is one on the physical range.
        let span = s.digital.1 - s.digital.0;
        let gain = if span != 0.0 && span.is_finite() { (s.physical.1 - s.physical.0) / span } else { 1.0 };
        let all = s.samples * wanted;
        let step = all.div_ceil(POINTS).max(1);
        let dt = if duration > 0.0 { duration / s.samples as f64 } else { 1.0 };
        let points = (0..all)
            .step_by(step)
            .filter_map(|i| {
                let at = start + (i / s.samples) * record_len + mine + (i % s.samples) * width;
                Some((i as f64 * dt, (sample(at)? - s.digital.0) * gain + s.physical.0))
            })
            .collect();
        let name = if s.unit.is_empty() { s.label.clone() } else { format!("{} ({})", s.label, s.unit) };
        series.push(Series { name, points });
    }
    if traces.len() > LANES {
        doc = doc.note(format!("the first {LANES} of its {} signals are drawn", traces.len()));
    }
    let shown = wanted as f64 * duration;
    let chart = Chart {
        title: if total > shown && shown > 0.0 {
            format!("The first {} s of {} s", num(shown), num(total))
        } else {
            "The recording".into()
        },
        x_label: if duration > 0.0 { "time (s)".into() } else { "sample".into() },
        y_label: String::new(),
        series,
        kind: Kind::Lanes,
        x_reversed: false,
    };
    match chart.body() {
        Some(body) => doc.body(body),
        None => refused(doc, "its samples hold no values"),
    }
}

#[cfg(test)]
mod tests {
    use crate::schema::Body;
    use crate::sci::lab;

    /// A recording of two signals at 4 Hz and 2 Hz, three records of 1 s.
    fn recording(bdf: bool) -> Vec<u8> {
        let pad = |s: &str, n: usize| format!("{s:<n$}").into_bytes();
        let mut b = if bdf { b"\xffBIOSEMI".to_vec() } else { pad("0", 8) };
        b.extend(pad("X F 01-JAN-1970 Jane_Doe", 80));
        b.extend(pad("Startdate 31-JAN-2024 ID1234 Dr_Welby Acme", 80));
        b.extend(pad("31.01.24", 8));
        b.extend(pad("10.20.30", 8));
        b.extend(pad("768", 8));
        b.extend(pad(if bdf { "24BIT" } else { "" }, 44));
        b.extend(pad("3", 8));
        b.extend(pad("1", 8));
        b.extend(pad("2", 4));
        for (width, values) in [
            (16, ["EEG Fp1", "ECG"]),
            (80, ["AgAgCl electrode", "AgAgCl electrode"]),
            (8, ["uV", "mV"]),
            (8, ["-100", "-5"]),
            (8, ["100", "5"]),
            (8, ["-1000", "-1000"]),
            (8, ["1000", "1000"]),
            (80, ["HP:0.1Hz LP:75Hz", "HP:0.1Hz LP:75Hz"]),
            (8, ["4", "2"]),
            (32, ["", ""]),
        ] {
            for v in values {
                b.extend(pad(v, width));
            }
        }
        assert_eq!(b.len(), 768);
        for record in 0..3i32 {
            for v in [0, 500, 1000, -500, 100 * record, -1000] {
                b.extend(if bdf { v.to_le_bytes()[..3].to_vec() } else { (v as i16).to_le_bytes().to_vec() });
            }
        }
        b
    }

    #[test]
    fn a_recording_is_its_traces_and_never_its_patient() {
        for (bdf, name, id, kind) in [(false, "sleep.edf", "edf", "EDF"), (true, "sleep.bdf", "bdf", "BDF (24-bit)")] {
            let bytes = recording(bdf);
            let doc = lab::open(name, &bytes);
            assert_eq!(doc.format, id);
            for (k, v) in [
                ("kind", kind),
                ("signals", "2"),
                ("data records", "3 of 1 s"),
                ("duration", "3 s"),
                ("at uV, 4 Hz", "EEG Fp1"),
                ("at mV, 2 Hz", "ECG"),
                ("filters", "HP:0.1Hz LP:75Hz"),
            ] {
                assert_eq!(lab::meta(&doc, k), v, "{name} {k}");
            }
            let svg = lab::svg(&doc);
            assert!(svg.contains("EEG Fp1 (uV)") && svg.contains("ECG (mV)") && svg.contains("time (s)"), "{svg}");
            // Stored 1000 is 100 µV, stored -1000 is -5 mV: each lane says its range.
            assert!(svg.contains(">-50 … 100<") && svg.contains(">-5 … 1<"), "{svg}");
            let said = format!("{}{svg}", serde_json::to_string(&doc).unwrap());
            for secret in ["Jane", "Doe", "1970", "ID1234", "Welby", "2024", "31.01", "10.20"] {
                assert!(!said.contains(secret), "{secret} must not be shown");
            }
            assert!(doc.notes.iter().any(|n| n.contains("withheld")));
            assert_eq!(lab::id("recording.bin", &bytes), id);
            // Cut anywhere, it holds.
            for cut in [0, 100, 256, 300, 767, 768, 770, bytes.len() - 1] {
                let f = crate::scratch::file(name, &bytes[..cut]);
                _ = crate::sci::read(&f, Some(id)).unwrap();
            }
        }
        // A header with no samples behind it still says what it is.
        let doc = lab::open("head.edf", &recording(false)[..768]);
        assert!(matches!(doc.body, Body::None));
        assert_eq!(lab::meta(&doc, "signals"), "2");
    }
}
