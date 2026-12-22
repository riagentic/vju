//! More of medicine's volumes and what goes with them: FreeSurfer MGH
//! and MGZ, Philips PAR with its REC, AFNI HEAD with its BRIK — each
//! drawn by its middle slices — TrackVis and MRtrix streamlines drawn
//! as their fibres, and GIFTI surfaces as a table of their arrays.
//! What names a patient is never shown.

use crate::medical::{Grid, Sample, times};
use crate::plot::{PALETTE, esc, num, rd};
use crate::schema::{Body, Doc};
use crate::sci::{LOAD_CAP, Src, table};
use crate::scixml::{self, Ev};

/// The formats this module reads.
pub(crate) const IDS: &[&str] = &["mgh", "parrec", "afni", "trk", "tck", "gifti"];

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    match id {
        "mgh" => mgh(doc, src),
        "parrec" => parrec(doc, src),
        "afni" => afni(doc, src),
        "trk" => trk(doc, src),
        "tck" => tck(doc, src),
        _ => gifti(doc, &src.text()),
    }
}

// ---- FreeSurfer MGH ----

/// MGH: a big-endian header of 284 bytes, then the voxels.
fn mgh(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let int = |i: usize| rd::i32(b, 4 * i, false).map(|v| v.max(0) as usize);
    let (Some(1), Some(w), Some(h), Some(d), Some(frames), Some(kind)) =
        (int(0), int(1), int(2), int(3), int(4), int(5))
    else {
        return doc.note("its header is cut short or not version 1: nothing to show").body(Body::None);
    };
    let sample = match kind {
        0 => Some((Sample::U8, "8-bit unsigned")),
        1 => Some((Sample::I32, "32-bit signed")),
        3 => Some((Sample::F32, "32-bit float")),
        4 => Some((Sample::I16, "16-bit signed")),
        _ => None,
    };
    doc = doc.meta("dimensions", format!("{} voxels", times(&[w, h, d])));
    if frames > 1 {
        doc = doc.meta("frames", frames.to_string());
    }
    doc = doc.meta("data type", sample.map_or(format!("code {kind}, not drawn"), |s| s.1.to_string()));
    // The voxel sizes are there when the header says its geometry is good.
    let good = rd::i16(b, 28, false) == Some(1);
    let size = [30, 34, 38].map(|at| rd::f32(b, at, false).map_or(1.0, f64::from));
    if good {
        doc = doc.meta("voxel size", format!("{} mm", size.iter().map(|s| num(*s)).collect::<Vec<_>>().join(" × ")));
    }
    doc.summary = format!("{} · {}", doc.summary, times(&[w, h, d]));
    let Some((sample, _)) = sample else {
        return doc.note("its data type is not one this reader draws").body(Body::None);
    };
    if frames > 1 {
        doc = doc.note("the first frame is drawn");
    }
    Grid {
        dims: [w, h, d],
        spacing: if good { size } else { [1.0; 3] },
        data: b.get(284..).unwrap_or_default(),
        sample,
        le: false,
        channels: 1,
        scale: (1.0, 0.0),
        y_up: true,
    }
    .draw(doc)
}

// ---- Philips PAR/REC ----

/// The general lines of a PAR a view may say: none names the patient,
/// the examination or its date.
const PAR_SAID: [(&str, &str); 9] = [
    ("Technique", "technique"),
    ("Scan mode", "scan mode"),
    ("Scan resolution", "scan resolution"),
    ("Repetition time", "repetition time (ms)"),
    ("FOV", "field of view (mm)"),
    ("Max. number of slices/locations", "slices"),
    ("Max. number of dynamics", "dynamics"),
    ("Max. number of echoes", "echoes"),
    ("Patient position", "patient position"),
];

/// PAR: the scanner's text header; its pictures lie in the REC beside it.
fn parrec(mut doc: Doc, src: &Src) -> Doc {
    let text = src.text();
    let mut rows: Vec<Vec<f64>> = Vec::new();
    for l in text.lines() {
        let l = l.trim();
        if let Some(rest) = l.strip_prefix('.') {
            if let Some((k, v)) = rest.split_once(':') {
                let k = k.trim();
                if let Some((_, label)) = PAR_SAID.iter().find(|(key, _)| k.starts_with(key)) {
                    doc = doc.meta(*label, v.split_whitespace().collect::<Vec<_>>().join(" "));
                }
            }
        } else if let Some(v) = l.strip_prefix("# CLINICAL TRYOUT").or(l.strip_prefix("#  CLINICAL TRYOUT")) {
            doc = doc.meta("version", v.trim().trim_start_matches("Research image export tool").trim());
        } else if !l.is_empty() && !l.starts_with('#') {
            // An image line: numbers only.
            let v: Vec<f64> = l.split_whitespace().map_while(|t| t.parse().ok()).collect();
            if v.len() >= 11 && v.len() == l.split_whitespace().count() && rows.len() < 1_000_000 {
                rows.push(v);
            }
        }
    }
    doc = doc.note("its patient, examination and date lines are withheld");
    let Some(first) = rows.first() else {
        return doc.note("it lists no images").body(Body::None);
    };
    // The columns every version shares: slice 0, index in the REC 6,
    // bits 7, reconstruction 9 and 10, then intercept and two slopes.
    let (w, h, bits) = (first[9] as usize, first[10] as usize, first[7] as usize);
    let slices = rows.iter().map(|r| r[0] as usize).max().unwrap_or(1).max(1);
    let volumes = rows.len() / slices;
    let mut dims = vec![w, h, slices];
    if volumes > 1 {
        dims.push(volumes);
    }
    doc = doc.meta("dimensions", format!("{} voxels", times(&dims[..3]))).meta("images", rows.len().to_string());
    if volumes > 1 {
        doc = doc.meta("volumes", volumes.to_string());
    }
    doc = doc.meta("data type", format!("{bits}-bit"));
    // Versions 4 and later say the pixel spacing (columns 28 and 29)
    // and the slice's thickness and gap (22 and 23).
    let spacing = match (first.get(28), first.get(29), first.get(22), first.get(23)) {
        (Some(x), Some(y), Some(t), Some(g)) if *x > 0.0 && *y > 0.0 => [*x, *y, (t + g).max(1e-6)],
        _ => [1.0; 3],
    };
    if spacing != [1.0; 3] {
        doc = doc.meta("voxel size", format!("{} mm", spacing.iter().map(|s| num(*s)).collect::<Vec<_>>().join(" × ")));
    }
    doc.summary = format!("{} · {}", doc.summary, times(&dims));
    let sample = match bits {
        8 => Sample::U8,
        16 => Sample::I16,
        _ => return doc.note("its pixel size is not one this reader draws").body(Body::None),
    };
    let Some(rec) = src.sibling("rec", LOAD_CAP) else {
        return doc
            .note("its pictures are in a .REC file that is not beside it: only the header is shown")
            .body(Body::None);
    };
    // The first volume: each slice's first image, wherever the REC holds it.
    let image = w.saturating_mul(h).saturating_mul(bits / 8);
    if image == 0 || image.checked_mul(slices).is_none_or(|n| n > LOAD_CAP) {
        return doc.note("its pictures' size is not one to draw").body(Body::None);
    }
    let mut data = vec![0u8; image * slices];
    for s in 1..=slices {
        if let Some(part) = rows
            .iter()
            .find(|r| r[0] as usize == s)
            .and_then(|r| rec.get((r[6] as usize).checked_mul(image)?..)?.get(..image))
        {
            data[(s - 1) * image..s * image].copy_from_slice(part);
        }
    }
    if volumes > 1 {
        doc = doc.note("the first volume is drawn");
    }
    // A stored value is shown as value × slope + intercept.
    let scale = match (first.get(12), first.get(11)) {
        (Some(s), Some(i)) if *s != 0.0 => (*s, *i),
        _ => (1.0, 0.0),
    };
    Grid { dims: [w, h, slices], spacing, data: &data, sample, le: true, channels: 1, scale, y_up: false }
        .draw(doc.meta("data", "in the .REC file beside it"))
}

// ---- AFNI HEAD/BRIK ----

/// HEAD: named attributes, each a type, a count and its values; the
/// voxels lie in the BRIK beside it.
fn afni(mut doc: Doc, src: &Src) -> Doc {
    let text = src.text();
    // Each attribute's values, as the words after its `count` line.
    let mut attrs: Vec<(String, bool, String)> = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(l) = lines.next() {
        let Some(kind) = l.trim().strip_prefix("type") else { continue };
        let (Some(name), Some(_count)) = (lines.next(), lines.next()) else { break };
        let name = name.split('=').nth(1).unwrap_or("").trim().to_string();
        let mut value = String::new();
        while let Some(v) = lines.peek().filter(|v| !v.trim().is_empty() && !v.trim_start().starts_with("type")) {
            if value.len() < 1 << 20 {
                value.push_str(v);
                value.push(' ');
            }
            lines.next();
        }
        if attrs.len() < 10_000 {
            attrs.push((name, kind.contains("string"), value));
        }
    }
    let get = |name: &str| attrs.iter().find(|a| a.0 == name).map(|a| a.2.as_str());
    let numbers = |name: &str| -> Vec<f64> {
        get(name).unwrap_or("").split_whitespace().filter_map(|v| v.parse().ok()).collect()
    };
    let string = |name: &str| get(name).map(|v| v.trim().trim_start_matches('\'').trim_end_matches('~').to_string());
    let dims: Vec<usize> = numbers("DATASET_DIMENSIONS").iter().take(3).map(|v| *v as usize).collect();
    if dims.len() < 3 || dims.contains(&0) {
        return doc.note("it names no dimensions: nothing to show").body(Body::None);
    }
    let volumes = numbers("DATASET_RANK").get(1).map_or(1, |v| *v as usize).max(1);
    doc = doc.meta("dimensions", format!("{} voxels", times(&dims)));
    if volumes > 1 {
        doc = doc.meta("volumes", volumes.to_string());
    }
    let delta: Vec<f64> = numbers("DELTA").iter().take(3).map(|v| v.abs()).collect();
    if delta.len() == 3 {
        doc = doc.meta("voxel size", format!("{} mm", delta.iter().map(|s| num(*s)).collect::<Vec<_>>().join(" × ")));
    }
    let kind = numbers("BRICK_TYPES").first().map_or(-1, |v| *v as i64);
    let sample = match kind {
        0 => Some((Sample::U8, "8-bit unsigned")),
        1 => Some((Sample::I16, "16-bit signed")),
        3 => Some((Sample::F32, "32-bit float")),
        _ => None,
    };
    doc = doc.meta("data type", sample.map_or(format!("code {kind}, not drawn"), |s| s.1.to_string()));
    for (name, label) in [("TYPESTRING", "kind"), ("ORIENT_SPECIFIC", "orientation codes"), ("TEMPLATE_SPACE", "space")]
    {
        if let Some(v) = string(name)
            .filter(|v| !v.is_empty())
            .or_else(|| get(name).map(|v| v.split_whitespace().collect::<Vec<_>>().join(" ")))
        {
            doc = doc.meta(label, v);
        }
    }
    doc.summary = format!("{} · {}", doc.summary, times(&dims));
    doc = doc.note("its history and notes are not shown");
    let Some((sample, _)) = sample else {
        return doc.note("its data type is not one this reader draws").body(Body::None);
    };
    // `x+orig.HEAD` has `x+orig.BRIK` beside it, gzipped or not.
    let brik = src.sibling("brik", LOAD_CAP).or_else(|| {
        let stem = src.path.file_stem()?.to_string_lossy().into_owned();
        ["BRIK.gz", "brik.gz"].iter().find_map(|e| {
            let p = src.path.with_file_name(format!("{stem}.{e}"));
            let (b, _) = crate::sci::head(&p, LOAD_CAP).ok()?;
            Some(crate::sci::gunzip(&b, LOAD_CAP).0)
        })
    });
    let Some(brik) = brik else {
        return doc
            .note("its voxels are in a .BRIK file that is not beside it: only the header is shown")
            .body(Body::None);
    };
    if volumes > 1 {
        doc = doc.note("the first volume is drawn");
    }
    let factor = numbers("BRICK_FLOAT_FACS").first().copied().filter(|f| *f != 0.0).unwrap_or(1.0);
    let le = !string("BYTEORDER_STRING").is_some_and(|s| s.starts_with("MSB"));
    let spacing = if delta.len() == 3 { [delta[0], delta[1], delta[2]] } else { [1.0; 3] };
    Grid {
        dims: [dims[0], dims[1], dims[2]],
        spacing,
        data: &brik,
        sample,
        le,
        channels: 1,
        scale: (factor, 0.0),
        y_up: true,
    }
    .draw(doc.meta("data", "in the .BRIK file beside it"))
}

// ---- streamlines ----

/// The most points kept for a drawing, and the most streamlines walked.
const POINT_CAP: usize = 120_000;
const LINE_CAP: usize = 5_000_000;

/// Streamlines as they are read: those kept for the drawing, and the
/// counts of all.
#[derive(Default)]
struct Fibres {
    kept: Vec<Vec<[f32; 3]>>,
    points_kept: usize,
    lines: usize,
    points: usize,
}

impl Fibres {
    fn add(&mut self, line: Vec<[f32; 3]>, n: usize) {
        self.lines += 1;
        self.points += n;
        if self.points_kept + line.len() <= POINT_CAP && line.len() >= 2 {
            self.points_kept += line.len();
            self.kept.push(line);
        }
    }

    /// `doc` with the counts and the fibres drawn from above, the front
    /// and the side, each coloured by the way it runs.
    fn finish(self, mut doc: Doc, unit: &str) -> Doc {
        doc = doc.meta("streamlines", self.lines.to_string()).meta("points", self.points.to_string());
        doc.summary = format!("{} · {} streamlines", doc.summary, self.lines);
        let all = || self.kept.iter().flatten();
        let finite = all().all(|p| p.iter().all(|v| v.is_finite()));
        if self.kept.is_empty() || !finite {
            return doc.note("it holds no streamline of two points or more to draw").body(Body::None);
        }
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for p in all() {
            for a in 0..3 {
                (lo[a], hi[a]) = (lo[a].min(p[a]), hi[a].max(p[a]));
            }
        }
        let span = |a: usize| f64::from(hi[a] - lo[a]).max(1e-6);
        doc = doc.meta("extent", format!("{} × {} × {}{unit}", num(span(0)), num(span(1)), num(span(2))));
        if self.kept.len() < self.lines {
            doc = doc.note(format!(
                "{} of its {} streamlines are drawn: the first with two points or more",
                self.kept.len(),
                self.lines
            ));
        }
        // Three views side by side, to one scale: (across, up).
        let views =
            [(0usize, 1usize, "from above (x, y)"), (0, 2, "from the front (x, z)"), (1, 2, "from the side (y, z)")];
        let widest: f64 = views.iter().map(|v| span(v.0)).sum();
        let scale = (840.0 / widest).min(400.0 / span(1).max(span(2)));
        let (gap, top) = (20.0, 40.0);
        let height = span(1).max(span(2)) * scale;
        let w = widest * scale + gap * 4.0;
        let h = height + top + 16.0;
        let mut o = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{h:.0}\" viewBox=\"0 0 {w:.0} {h:.0}\" \
             font-family=\"sans-serif\" font-size=\"12\"><rect width=\"{w:.0}\" height=\"{h:.0}\" fill=\"#fff\"/>"
        );
        let mut left = gap;
        let stroke = if self.kept.len() > 400 { 0.5 } else { 1.2 };
        for (across, up, label) in views {
            o.push_str(&format!("<text x=\"{left:.0}\" y=\"24\" fill=\"#444\">{}</text>", esc(label)));
            for (i, line) in self.kept.iter().enumerate() {
                o.push_str(&format!(
                    "<path fill=\"none\" stroke=\"{}\" stroke-width=\"{stroke}\" stroke-opacity=\"0.7\" d=\"",
                    PALETTE[i % PALETTE.len()]
                ));
                for (k, p) in line.iter().enumerate() {
                    let (x, y) = (
                        left + f64::from(p[across] - lo[across]) * scale,
                        top + height - f64::from(p[up] - lo[up]) * scale,
                    );
                    o.push_str(&format!("{}{x:.1} {y:.1}", if k == 0 { 'M' } else { 'L' }));
                }
                o.push_str("\"/>");
            }
            left += span(across) * scale + gap;
        }
        o.push_str("</svg>");
        doc.body(crate::plot::svg_body(&o, w.round() as u32, h.round() as u32))
    }
}

/// TrackVis: a header of 1000 bytes, then each track's point count and
/// its points with their scalars and properties.
fn trk(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    // The header's own size, read both ways, says the byte order.
    let le = match (rd::u32(b, 996, true), rd::u32(b, 996, false)) {
        (Some(1000), _) => true,
        (_, Some(1000)) => false,
        _ => return doc.note("its header is cut short or not 1000 bytes: nothing to show").body(Body::None),
    };
    let short = |at: usize| rd::i16(b, at, le).map_or(0, |v| v.max(0) as usize);
    let (scalars, properties) = (short(36).min(10), short(238).min(10));
    let dims = [short(6), short(8), short(10)];
    let voxel: Vec<String> = [12, 16, 20].iter().map(|at| num(f64::from(rd::f32(b, *at, le).unwrap_or(0.0)))).collect();
    doc = doc
        .meta("version", rd::i32(b, 992, le).unwrap_or(0).to_string())
        .meta("byte order", if le { "little-endian" } else { "big-endian" })
        .meta("volume", format!("{} voxels of {} mm", times(&dims), voxel.join(" × ")));
    let names = |at: usize, n: usize| {
        (0..n).map(|i| rd::text(b, at + 20 * i, 20)).filter(|name| !name.is_empty()).collect::<Vec<_>>().join(", ")
    };
    if scalars > 0 {
        doc = doc.meta("scalars a point", format!("{scalars}: {}", names(38, scalars)));
    }
    if properties > 0 {
        doc = doc.meta("properties a track", format!("{properties}: {}", names(240, properties)));
    }
    let order = rd::text(b, 948, 4);
    if !order.is_empty() {
        doc = doc.meta("voxel order", order);
    }
    let mut f = Fibres::default();
    let mut at = 1000usize;
    while f.lines < LINE_CAP {
        let Some(n) = rd::i32(b, at, le).map(|n| n.max(0) as usize) else { break };
        let step = 4 * (3 + scalars);
        let Some(len) = n.checked_mul(step).filter(|len| at + 4 + len + 4 * properties <= b.len()) else { break };
        let body = at + 4;
        // A long track is drawn by every `k`th of its points.
        let k = n.div_ceil(400).max(1);
        let line = (0..n)
            .step_by(k)
            .map(|i| [0, 4, 8].map(|o| rd::f32(b, body + i * step + o, le).unwrap_or(f32::NAN)))
            .collect();
        f.add(line, n);
        at = body + len + 4 * properties;
    }
    let said = rd::i32(b, 988, le).unwrap_or(0);
    if said > 0 && said as usize != f.lines {
        doc = doc.note(format!("its header counts {said} streamlines; {} were read", f.lines));
    }
    f.finish(doc, " mm")
}

/// MRtrix tracks: a text header, then triplets of floats — a triplet of
/// NaN ends a streamline, one of infinity the file.
fn tck(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let end = b.windows(4).take(1 << 20).position(|w| w == b"END\n").map_or(b.len().min(1 << 20), |p| p + 4);
    let header = String::from_utf8_lossy(&b[..end]);
    let get = |key: &str| {
        header
            .lines()
            .find_map(|l| l.split_once(':').filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_string()))
    };
    let datatype = get("datatype").unwrap_or_else(|| "Float32LE".into());
    let le = !datatype.ends_with("BE");
    let wide = datatype.starts_with("Float64");
    doc = doc.meta("data type", &datatype);
    for (key, label) in [
        ("count", "streamlines said"),
        ("step_size", "step size"),
        ("method", "method"),
        ("mrtrix_version", "written by MRtrix"),
    ] {
        if let Some(v) = get(key).filter(|v| !v.is_empty() && v.len() < 200) {
            doc = doc.meta(label, v);
        }
    }
    // `file: . 67` says where the triplets begin.
    let Some(start) = get("file").and_then(|f| f.split_whitespace().last()?.parse::<usize>().ok()) else {
        return doc.note("its header does not say where its data begins: nothing to show").body(Body::None);
    };
    let size = if wide { 8 } else { 4 };
    let value = |at: usize| if wide { rd::f64(b, at, le).map(|v| v as f32) } else { rd::f32(b, at, le) };
    let mut f = Fibres::default();
    let (mut at, mut line): (usize, Vec<[f32; 3]>) = (start, Vec::new());
    let mut n = 0usize;
    while f.lines < LINE_CAP {
        let (Some(x), Some(y), Some(z)) = (value(at), value(at + size), value(at + 2 * size)) else { break };
        at += 3 * size;
        if x.is_infinite() {
            break;
        }
        if x.is_nan() {
            f.add(std::mem::take(&mut line), n);
            n = 0;
            continue;
        }
        n += 1;
        // A long track keeps its first 400 points and then every tenth.
        if line.len() < 400 || n.is_multiple_of(10) {
            line.push([x, y, z]);
        }
    }
    f.finish(doc, " mm")
}

// ---- GIFTI ----

/// GIFTI: an XML of data arrays — a surface's points and triangles, or
/// values on them.
fn gifti(mut doc: Doc, text: &str) -> Doc {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut labels, mut in_name, mut name, mut depth_array) = (0usize, false, String::new(), false);
    // The structure a surface is of: the one fact of its metadata shown.
    let mut wanted: Option<&'static str> = None;
    for ev in scixml::events(text) {
        match ev {
            Ev::Open { name: "GIFTI", attrs, .. } => {
                if let Some(v) = scixml::attr(attrs, "Version") {
                    doc = doc.meta("version", v);
                }
            }
            Ev::Open { name: "DataArray", attrs, .. } => {
                depth_array = true;
                let a = |k: &str| scixml::attr(attrs, k).unwrap_or_default();
                let n: usize = a("Dimensionality").parse().unwrap_or(0).min(6);
                let dims: Vec<String> = (0..n).map(|i| a(&format!("Dim{i}"))).collect();
                rows.push(vec![
                    (rows.len() + 1).to_string(),
                    a("Intent").trim_start_matches("NIFTI_INTENT_").to_lowercase().replace('_', " "),
                    a("DataType").trim_start_matches("NIFTI_TYPE_").to_lowercase(),
                    dims.join(" × "),
                    a("Encoding"),
                    a("ExternalFileName"),
                ]);
            }
            Ev::Close("DataArray") => depth_array = false,
            Ev::Open { name: "Label", .. } => labels += 1,
            Ev::Open { name: "Name", .. } => in_name = true,
            Ev::Close("Name") => in_name = false,
            Ev::Text(t) if in_name => name = scixml::unescape(t.trim()).trim_matches(['[', ']']).replace("CDATA[", ""),
            Ev::Open { name: "Value", .. } => {
                wanted = match name.as_str() {
                    "AnatomicalStructurePrimary" => Some("structure"),
                    "AnatomicalStructureSecondary" => Some("layer"),
                    "GeometricType" => Some("geometry"),
                    "TopologicalType" => Some("topology"),
                    _ => None,
                };
            }
            Ev::Text(t) if wanted.is_some() => {
                let v = scixml::unescape(t.trim()).replace("<![CDATA[", "").replace("]]>", "");
                if let Some(k) =
                    wanted.take().filter(|k| !v.is_empty() && v.len() < 80 && !doc.meta.iter().any(|m| m.k == *k))
                {
                    doc = doc.meta(k, v);
                }
            }
            _ => {}
        }
    }
    _ = depth_array;
    if rows.is_empty() {
        return doc.note("it holds no data array").body(Body::None);
    }
    // What the arrays make together.
    let has = |intent: &str| rows.iter().any(|r| r[1] == intent);
    let what = match (has("pointset"), has("triangle")) {
        (true, true) => "a surface: points and the triangles between them",
        (true, false) => "points",
        _ if has("label") => "a label on every point",
        _ if has("time series") => "a time series on every point",
        _ if has("shape") => "a shape measure on every point",
        _ => "values on a surface",
    };
    doc = doc.meta("holds", what);
    if labels > 0 {
        doc = doc.meta("labels", labels.to_string());
    }
    doc = doc.note("its other metadata (user, date, file names) is not shown");
    doc.summary = format!("{} · {} arrays", doc.summary, rows.len());
    let total = rows.len();
    table(doc, &["#", "intent", "data type", "dimensions", "encoding", "external file"], rows, total, "data arrays")
}

#[cfg(test)]
mod tests {
    use crate::schema::Body;
    use crate::sci::lab;

    /// An MGH header of a 4 × 3 × 2 volume of 16-bit values, 1 × 2 × 3 mm.
    fn mgh() -> Vec<u8> {
        let mut b = Vec::new();
        for v in [1i32, 4, 3, 2, 1, 4, 0] {
            b.extend(v.to_be_bytes());
        }
        b.extend(1i16.to_be_bytes());
        for v in [1f32, 2.0, 3.0] {
            b.extend(v.to_be_bytes());
        }
        b.resize(284, 0);
        b.extend((0..24i16).flat_map(|v| (v * 10).to_be_bytes()));
        b
    }

    #[test]
    fn an_mgh_volume_plain_or_gzipped_draws_its_slices() {
        let f = mgh();
        let doc = lab::open("brain.mgh", &f);
        assert_eq!(doc.format, "mgh");
        assert_eq!(
            (lab::meta(&doc, "dimensions"), lab::meta(&doc, "voxel size")),
            ("4 × 3 × 2 voxels", "1 × 2 × 3 mm")
        );
        assert_eq!((lab::meta(&doc, "data type"), lab::png(&doc)), ("16-bit signed", (26, 6)));
        use std::io::Write as _;
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&f).unwrap();
        let doc = lab::open("brain.mgz", z.finish().unwrap());
        assert_eq!((doc.format.as_str(), lab::png(&doc)), ("mgh", (26, 6)));
        for cut in [0, 10, 28, 283, 290] {
            _ = crate::sci::read(&crate::scratch::file("cut.mgh", &f[..cut]), Some("mgh")).unwrap();
        }
    }

    const PAR: &str = "# === DATA DESCRIPTION FILE ======================================================\n\
        # CLINICAL TRYOUT             Research image export tool     V4.2\n\
        # === GENERAL INFORMATION ========================================================\n\
        .    Patient name                       :   Doe Jane\n\
        .    Examination name                   :   Knee of Jane\n\
        .    Examination date/time              :   2024.01.31 / 10:20:30\n\
        .    Technique                          :   T1TFE\n\
        .    Max. number of slices/locations    :   2\n\
        .    Repetition time [ms]               :   8.1\n\
        # === IMAGE INFORMATION ==========================================================\n\
        1 1 1 1 0 2 0 16 62 4 3 0.0 2.0 1.0 1070 1860 0 0 0 0 0 0 3.0 0.0 0 1 0 2 1.0 2.0 0 0 0 0 0 0 0 0 0 0 0 0\n\
        2 1 1 1 0 2 1 16 62 4 3 0.0 2.0 1.0 1070 1860 0 0 0 0 0 0 3.0 0.0 0 1 0 2 1.0 2.0 0 0 0 0 0 0 0 0 0 0 0 0\n\
        # === END OF DATA DESCRIPTION FILE ===============================================\n";

    #[test]
    fn a_par_reads_its_rec_and_never_its_patient() {
        let par = crate::scratch::file("scan.PAR", PAR);
        let doc = lab::open_at(&par);
        assert_eq!(doc.format, "parrec");
        assert_eq!(
            (lab::meta(&doc, "technique"), lab::meta(&doc, "dimensions"), lab::meta(&doc, "voxel size")),
            ("T1TFE", "4 × 3 × 2 voxels", "1 × 2 × 3 mm")
        );
        assert_eq!((lab::meta(&doc, "version"), lab::meta(&doc, "repetition time (ms)")), ("V4.2", "8.1"));
        assert!(matches!(doc.body, Body::None));
        let voxels: Vec<u8> = (0..24i16).flat_map(|v| (v * 10).to_le_bytes()).collect();
        std::fs::write(par.with_file_name("scan.REC"), voxels).unwrap();
        let doc = lab::open_at(&par);
        assert_eq!(lab::png(&doc), (26, 6));
        // Stored 0 … 230, shown × 2: the middle slices hold 40 … 460.
        assert!(lab::meta(&doc, "shown").contains("black 40 to white 460"), "{}", lab::meta(&doc, "shown"));
        let said = serde_json::to_string(&doc).unwrap();
        for secret in ["Doe", "Jane", "Knee", "2024", "10:20"] {
            assert!(!said.contains(secret), "{secret} must not be shown");
        }
    }

    #[test]
    fn an_afni_head_reads_its_brik() {
        let head = "\ntype = integer-attribute\nname = DATASET_DIMENSIONS\ncount = 5\n 4 3 2 0 0\n\n\
            type = integer-attribute\nname = DATASET_RANK\ncount = 8\n 3 1 0 0 0 0 0 0\n\n\
            type = integer-attribute\nname = BRICK_TYPES\ncount = 1\n 1\n\n\
            type = float-attribute\nname = DELTA\ncount = 3\n 1 -2 3\n\n\
            type = string-attribute\nname = BYTEORDER_STRING\ncount = 10\n'LSB_FIRST~\n\n\
            type = string-attribute\nname = HISTORY_NOTE\ncount = 20\n'run by Jane Doe~\n";
        let f = crate::scratch::file("scan+orig.HEAD", head);
        let doc = lab::open_at(&f);
        assert_eq!(doc.format, "afni");
        assert_eq!(
            (lab::meta(&doc, "dimensions"), lab::meta(&doc, "voxel size"), lab::meta(&doc, "data type")),
            ("4 × 3 × 2 voxels", "1 × 2 × 3 mm", "16-bit signed")
        );
        assert!(matches!(doc.body, Body::None));
        let voxels: Vec<u8> = (0..24i16).flat_map(|v| (v * 10).to_le_bytes()).collect();
        std::fs::write(f.with_file_name("scan+orig.BRIK"), voxels).unwrap();
        let doc = lab::open_at(&f);
        assert_eq!(lab::png(&doc), (26, 6));
        assert!(!serde_json::to_string(&doc).unwrap().contains("Jane"));
    }

    /// A TrackVis file of two tracks, one scalar a point.
    fn trk_file() -> Vec<u8> {
        let mut b = vec![0u8; 1000];
        b[..5].copy_from_slice(b"TRACK");
        b[6..8].copy_from_slice(&10i16.to_le_bytes());
        b[8..10].copy_from_slice(&10i16.to_le_bytes());
        b[10..12].copy_from_slice(&10i16.to_le_bytes());
        for at in [12, 16, 20] {
            b[at..at + 4].copy_from_slice(&2f32.to_le_bytes());
        }
        b[36..38].copy_from_slice(&1i16.to_le_bytes());
        b[38..40].copy_from_slice(b"fa");
        b[988..992].copy_from_slice(&2i32.to_le_bytes());
        b[992..996].copy_from_slice(&2i32.to_le_bytes());
        b[996..1000].copy_from_slice(&1000i32.to_le_bytes());
        for line in
            [vec![[0f32, 0.0, 0.0], [10.0, 5.0, 1.0], [20.0, 5.0, 2.0]], vec![[0.0, 10.0, 0.0], [5.0, 10.0, 4.0]]]
        {
            b.extend((line.len() as i32).to_le_bytes());
            for p in line {
                for v in p {
                    b.extend(v.to_le_bytes());
                }
                b.extend(0.5f32.to_le_bytes());
            }
        }
        b
    }

    #[test]
    fn streamlines_are_drawn_from_three_sides() {
        let f = trk_file();
        let doc = lab::open("fibres.trk", &f);
        assert_eq!(doc.format, "trk");
        assert_eq!(
            (lab::meta(&doc, "streamlines"), lab::meta(&doc, "points"), lab::meta(&doc, "scalars a point")),
            ("2", "5", "1: fa")
        );
        assert_eq!(
            (lab::meta(&doc, "extent"), lab::meta(&doc, "volume")),
            ("20 × 10 × 4 mm", "10 × 10 × 10 voxels of 2 × 2 × 2 mm")
        );
        let svg = lab::svg(&doc);
        assert_eq!(svg.matches("<path").count(), 6, "two tracks in three views");
        assert!(svg.contains("from above"));
        for cut in [0, 500, 999, 1002, f.len() - 3] {
            _ = crate::sci::read(&crate::scratch::file("cut.trk", &f[..cut]), Some("trk")).unwrap();
        }
        // The same two tracks as MRtrix writes them.
        let head = "mrtrix tracks\ncount: 2\ndatatype: Float32LE\nfile: . ";
        let offset = head.len() + 3 + 5;
        let mut t = format!("{head}{offset:<3}\nEND\n").into_bytes();
        assert_eq!(t.len(), offset);
        let nan = [f32::NAN; 3];
        for p in [
            [0f32, 0.0, 0.0],
            [10.0, 5.0, 1.0],
            [20.0, 5.0, 2.0],
            nan,
            [0.0, 10.0, 0.0],
            [5.0, 10.0, 4.0],
            nan,
            [f32::INFINITY; 3],
        ] {
            t.extend(p.iter().flat_map(|v| v.to_le_bytes()));
        }
        let doc = lab::open("fibres.tck", &t);
        assert_eq!(doc.format, "tck");
        assert_eq!(
            (lab::meta(&doc, "streamlines"), lab::meta(&doc, "points"), lab::meta(&doc, "extent")),
            ("2", "5", "20 × 10 × 4 mm")
        );
        assert_eq!(lab::svg(&doc).matches("<path").count(), 6);
    }

    #[test]
    fn a_gifti_lists_its_arrays() {
        let text = "<?xml version=\"1.0\"?>\n<GIFTI Version=\"1.0\" NumberOfDataArrays=\"2\">\n\
            <MetaData><MD><Name><![CDATA[UserName]]></Name><Value><![CDATA[jane]]></Value></MD></MetaData>\n\
            <DataArray Intent=\"NIFTI_INTENT_POINTSET\" DataType=\"NIFTI_TYPE_FLOAT32\" Dimensionality=\"2\" Dim0=\"12\" Dim1=\"3\" Encoding=\"GZipBase64Binary\">\
            <MetaData><MD><Name><![CDATA[AnatomicalStructurePrimary]]></Name><Value><![CDATA[CortexLeft]]></Value></MD></MetaData><Data>eJw=</Data></DataArray>\n\
            <DataArray Intent=\"NIFTI_INTENT_TRIANGLE\" DataType=\"NIFTI_TYPE_INT32\" Dimensionality=\"2\" Dim0=\"20\" Dim1=\"3\" Encoding=\"ASCII\"><Data>0 1 2</Data></DataArray>\n</GIFTI>\n";
        let doc = lab::open("lh.surf.gii", text);
        assert_eq!(doc.format, "gifti");
        assert_eq!(
            (lab::meta(&doc, "holds"), lab::meta(&doc, "structure")),
            ("a surface: points and the triangles between them", "CortexLeft")
        );
        let (_, rows, total) = lab::table(&doc);
        assert_eq!(total, 2);
        assert_eq!(rows[0][1..5], ["pointset", "float32", "12 × 3", "GZipBase64Binary"]);
        assert!(!serde_json::to_string(&doc).unwrap().contains("jane"));
    }
}
