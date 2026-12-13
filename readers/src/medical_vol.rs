//! Volumes: NIfTI-1 and -2, Analyze 7.5, NRRD and MetaImage. Each is a
//! small header and a block of voxels — in the same file or in one
//! beside it — drawn by its middle slices ([`Grid`]).

use crate::medical::{Grid, Sample, beside, times};
use crate::plot::{num, rd};
use crate::schema::{Body, Doc};
use crate::sci::{LOAD_CAP, Src};
use std::borrow::Cow;

// ---- NIfTI and Analyze ----

/// A NIfTI or Analyze header's fields, whichever of the three layouts
/// the file has.
struct Nifti {
    v2: bool,
    le: bool,
    /// `dim[1..]`: the sizes of the axes in use.
    dims: Vec<usize>,
    datatype: i64,
    bitpix: i64,
    pixdim: [f64; 8],
    vox_offset: f64,
    slope: f64,
    inter: f64,
    units: u8,
    descrip: String,
    qform: i64,
    sform: i64,
    /// `n+1`, `ni1`, `n+2`, `ni2`; empty for Analyze.
    magic: String,
}

fn nifti_header(b: &[u8]) -> Option<Nifti> {
    let v2 = [true, false].iter().any(|le| rd::i32(b, 0, *le) == Some(540));
    let dim = |i: usize, le: bool| {
        if v2 { rd::i64(b, 16 + 8 * i, le) } else { rd::i16(b, 40 + 2 * i, le).map(i64::from) }
    };
    let le = [true, false].into_iter().find(|le| dim(0, *le).is_some_and(|n| (1..=7).contains(&n)))?;
    let rank = dim(0, le)? as usize;
    let dims: Vec<usize> = (1..=rank).map(|i| dim(i, le).map(|n| n.max(0) as usize)).collect::<Option<_>>()?;
    let f32_at = |at: usize| rd::f32(b, at, le).map(f64::from);
    let mut pixdim = [0.0; 8];
    for (i, p) in pixdim.iter_mut().enumerate() {
        *p = if v2 { rd::f64(b, 104 + 8 * i, le)? } else { f32_at(76 + 4 * i)? };
    }
    Some(if v2 {
        Nifti {
            v2,
            le,
            dims,
            datatype: rd::i16(b, 12, le)?.into(),
            bitpix: rd::i16(b, 14, le)?.into(),
            pixdim,
            vox_offset: rd::i64(b, 168, le)? as f64,
            slope: rd::f64(b, 176, le)?,
            inter: rd::f64(b, 184, le)?,
            units: rd::i32(b, 500, le)? as u8,
            descrip: rd::text(b, 240, 80),
            qform: rd::i32(b, 344, le)?.into(),
            sform: rd::i32(b, 348, le)?.into(),
            magic: rd::text(b, 4, 3),
        }
    } else {
        let magic = rd::text(b, 344, 3);
        let nifti = matches!(magic.as_str(), "n+1" | "ni1");
        Nifti {
            v2,
            le,
            dims,
            datatype: rd::i16(b, 70, le)?.into(),
            bitpix: rd::i16(b, 72, le)?.into(),
            pixdim,
            vox_offset: f32_at(108)?,
            // Analyze keeps other things where NIfTI keeps its scaling.
            slope: if nifti { f32_at(112)? } else { 0.0 },
            inter: if nifti { f32_at(116)? } else { 0.0 },
            units: if nifti { rd::u8(b, 123)? } else { 0 },
            descrip: rd::text(b, 148, 80),
            qform: if nifti { rd::i16(b, 252, le)?.into() } else { 0 },
            sform: if nifti { rd::i16(b, 254, le)?.into() } else { 0 },
            magic: if nifti { magic } else { String::new() },
        }
    })
}

/// A NIfTI or Analyze data type code: how a value is stored, how many a
/// voxel holds, and its name.
fn nifti_type(code: i64) -> Option<(Sample, usize, &'static str)> {
    Some(match code {
        2 => (Sample::U8, 1, "8-bit unsigned"),
        4 => (Sample::I16, 1, "16-bit signed"),
        8 => (Sample::I32, 1, "32-bit signed"),
        16 => (Sample::F32, 1, "32-bit float"),
        32 => (Sample::F32, 2, "complex, two 32-bit floats"),
        64 => (Sample::F64, 1, "64-bit float"),
        128 => (Sample::U8, 3, "RGB, 8 bits a channel"),
        256 => (Sample::I8, 1, "8-bit signed"),
        512 => (Sample::U16, 1, "16-bit unsigned"),
        768 => (Sample::U32, 1, "32-bit unsigned"),
        1024 => (Sample::I64, 1, "64-bit signed"),
        1280 => (Sample::U64, 1, "64-bit unsigned"),
        1792 => (Sample::F64, 2, "complex, two 64-bit floats"),
        2304 => (Sample::U8, 4, "RGBA, 8 bits a channel"),
        _ => return None,
    })
}

/// A NIfTI volume (`.nii`, or `.hdr` with its `.img`) or an Analyze 7.5
/// one: its grid, voxel size and type, and its middle slices.
pub(crate) fn nifti(doc: Doc, src: &Src) -> Doc {
    let Some(h) = nifti_header(src.bytes) else {
        return doc.note("its header is cut short or names no axes: nothing to show").body(Body::None);
    };
    let analyze = h.magic.is_empty();
    let mut doc = doc.meta(
        "version",
        match (analyze, h.v2) {
            (true, _) => "Analyze 7.5".to_string(),
            (_, true) => format!("NIfTI-2 ({})", h.magic),
            _ => format!("NIfTI-1 ({})", h.magic),
        },
    );
    // A CIFTI matrix lies along the fifth and sixth axes: the first
    // four are one long.
    let cifti = h.dims.len() >= 5 && h.dims[..4].iter().all(|n| *n == 1);
    let dimensions = if cifti {
        format!("{} (a CIFTI matrix, not a volume)", times(&h.dims[4..]))
    } else {
        format!("{} voxels", times(&h.dims[..h.dims.len().min(3)]))
    };
    doc = doc.meta("dimensions", dimensions).meta("byte order", if h.le { "little-endian" } else { "big-endian" });
    if let Some(n) = h.dims.get(3).filter(|n| **n > 1) {
        doc = doc.meta("volumes", n.to_string());
    }
    let space = match h.units & 7 {
        1 => " m",
        2 => " mm",
        3 => " µm",
        _ if analyze => " mm",
        _ => "",
    };
    let sizes: Vec<String> = (1..=h.dims.len().min(3)).map(|i| num(h.pixdim[i].abs())).collect();
    doc = doc.meta("voxel size", format!("{}{space}", sizes.join(" × ")));
    if h.dims.len() > 3 && h.pixdim[4] > 0.0 {
        let time = match h.units & 0x38 {
            8 => " s",
            16 => " ms",
            24 => " µs",
            _ => "",
        };
        doc = doc.meta("time step", format!("{}{time}", num(h.pixdim[4])));
    }
    let kind = nifti_type(h.datatype);
    doc = doc.meta(
        "data type",
        kind.map_or(format!("code {} ({} bits), not drawn", h.datatype, h.bitpix), |k| k.2.to_string()),
    );
    let scale =
        if h.slope != 0.0 && h.slope.is_finite() && h.inter.is_finite() { (h.slope, h.inter) } else { (1.0, 0.0) };
    if scale != (1.0, 0.0) {
        doc = doc.meta("scaling", format!("value × {} + {}", num(scale.0), num(scale.1)));
    }
    if !analyze {
        let frame = |code: i64| match code {
            1 => "scanner",
            2 => "aligned to another scan",
            3 => "Talairach",
            4 => "MNI 152",
            _ => "",
        };
        let frames: Vec<&str> = [frame(h.sform), frame(h.qform)].into_iter().filter(|f| !f.is_empty()).collect();
        if let Some(f) = frames.first() {
            doc = doc.meta("space", *f);
        }
    } else {
        let orient = match rd::u8(src.bytes, 252) {
            Some(0) => "transverse",
            Some(1) => "coronal",
            Some(2) => "sagittal",
            Some(3) => "transverse, flipped",
            Some(4) => "coronal, flipped",
            Some(5) => "sagittal, flipped",
            _ => "",
        };
        if !orient.is_empty() {
            doc = doc.meta("orientation", orient);
        }
        doc = doc.note("its patient, scan and database fields are withheld");
    }
    if !h.descrip.is_empty() {
        doc = doc.meta("description", h.descrip.clone());
    }
    let Some((sample, channels, _)) = kind else {
        return doc.note("its data type is not one this reader draws").body(Body::None);
    };
    // The voxels: after the header, or in the `.img` beside it.
    let paired = analyze || h.magic.starts_with("ni");
    let offset = if h.vox_offset.is_finite() && h.vox_offset >= 0.0 { h.vox_offset as usize } else { 0 };
    let data: Cow<[u8]> = if paired {
        match src.sibling("img", LOAD_CAP) {
            Some(img) => {
                doc = doc.meta("data", "in the .img file beside it");
                Cow::Owned(img)
            }
            None => {
                return doc
                    .note("its voxels are in an .img file that is not beside it: only the header is shown")
                    .body(Body::None);
            }
        }
    } else {
        Cow::Borrowed(src.bytes)
    };
    if channels > 1 {
        doc = doc.note("a voxel holds several values: the first of each is drawn");
    }
    if h.dims.get(3).is_some_and(|n| *n > 1) {
        doc = doc.note("the first volume is drawn");
    }
    let dim = |i: usize| h.dims.get(i).copied().unwrap_or(1);
    Grid {
        dims: if cifti { [dim(4), dim(5), 1] } else { [dim(0), dim(1), dim(2)] },
        spacing: if cifti { [1.0; 3] } else { [h.pixdim[1].abs(), h.pixdim[2].abs(), h.pixdim[3].abs()] },
        data: data.get(offset..).unwrap_or_default(),
        sample,
        le: h.le,
        channels,
        scale,
        y_up: true,
    }
    .draw(doc)
}

// ---- NRRD and MetaImage: a text header, then the voxels ----

/// A block of voxels as its header says it is packed, unpacked: raw as
/// it is, else inflated (never past the load cap). `None` names a
/// packing this reader does not undo.
fn unpack<'a>(data: &'a [u8], packing: &str) -> Option<(Cow<'a, [u8]>, bool)> {
    use std::io::Read as _;
    let read = |r: &mut dyn std::io::Read| {
        let mut out = Vec::new();
        // What inflated before a broken end is kept.
        let broken = r.take(LOAD_CAP as u64 + 1).read_to_end(&mut out).is_err();
        let over = out.len() > LOAD_CAP;
        out.truncate(LOAD_CAP);
        (Cow::Owned(out), broken || over)
    };
    Some(match packing {
        "raw" => (Cow::Borrowed(data), false),
        "gzip" => {
            let (out, cut) = crate::sci::gunzip(data, LOAD_CAP);
            (Cow::Owned(out), cut)
        }
        "zlib" => read(&mut flate2::read::ZlibDecoder::new(data)),
        "bzip2" => read(&mut bzip2_rs::DecoderReader::new(data)),
        _ => return None,
    })
}

/// The most values a text-encoded volume is parsed to.
const TEXT_VALUES: usize = 8_000_000;

/// Numbers written as text, as little-endian doubles.
fn text_values(data: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(data)
        .split_ascii_whitespace()
        .take(TEXT_VALUES)
        .flat_map(|t| t.parse::<f64>().unwrap_or(f64::NAN).to_le_bytes())
        .collect()
}

/// A text header's end: the byte after its first blank line.
fn blank_line(b: &[u8]) -> usize {
    let lf = b.windows(2).position(|w| w == b"\n\n").map(|i| i + 2);
    let crlf = b.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
    match (lf, crlf) {
        (Some(a), Some(c)) => a.min(c),
        (a, c) => a.or(c).unwrap_or(b.len()),
    }
}

fn nrrd_type(name: &str) -> Option<Sample> {
    Some(match name {
        "signed char" | "int8" | "int8_t" => Sample::I8,
        "uchar" | "unsigned char" | "uint8" | "uint8_t" => Sample::U8,
        "short" | "short int" | "signed short" | "signed short int" | "int16" | "int16_t" => Sample::I16,
        "ushort" | "unsigned short" | "unsigned short int" | "uint16" | "uint16_t" => Sample::U16,
        "int" | "signed int" | "int32" | "int32_t" => Sample::I32,
        "uint" | "unsigned int" | "uint32" | "uint32_t" => Sample::U32,
        "longlong"
        | "long long"
        | "long long int"
        | "signed long long"
        | "signed long long int"
        | "int64"
        | "int64_t" => Sample::I64,
        "ulonglong" | "unsigned long long" | "unsigned long long int" | "uint64" | "uint64_t" => Sample::U64,
        "float" => Sample::F32,
        "double" => Sample::F64,
        _ => return None,
    })
}

/// An NRRD volume: its header's fields, and its middle slices.
pub(crate) fn nrrd(doc: Doc, src: &Src) -> Doc {
    let end = blank_line(src.bytes);
    let header = String::from_utf8_lossy(&src.bytes[..end.min(1 << 20)]);
    let mut lines = header.lines();
    let mut doc = doc.meta("version", lines.next().unwrap_or_default().trim().to_string());
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut keys = 0usize;
    for line in lines.take(10_000) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // `key:=value` is the file's own note; `field: value` is the format's.
        if line.contains(":=") {
            keys += 1;
        } else if let Some((k, v)) = line.split_once(':') {
            fields.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let get = |names: &[&str]| fields.iter().find(|(k, _)| names.contains(&k.as_str())).map(|(_, v)| v.as_str());
    let sizes: Vec<usize> =
        get(&["sizes"]).unwrap_or_default().split_whitespace().map(|s| s.parse().unwrap_or(0)).take(16).collect();
    if sizes.is_empty() {
        return doc.note("its header names no sizes: nothing to show").body(Body::None);
    }
    let type_name = get(&["type"]).unwrap_or_default().to_ascii_lowercase();
    let encoding = get(&["encoding"]).unwrap_or("raw").to_ascii_lowercase();
    let le = !get(&["endian"]).is_some_and(|e| e.eq_ignore_ascii_case("big"));
    doc = doc.meta("dimensions", times(&sizes)).meta("data type", type_name.clone()).meta("encoding", encoding.clone());
    for (label, names) in [
        ("space", &["space"][..]),
        ("kinds", &["kinds"]),
        ("spacings", &["spacings"]),
        ("space directions", &["space directions"]),
        ("space origin", &["space origin"]),
        ("units", &["units", "space units"]),
        ("content", &["content"]),
    ] {
        if let Some(v) = get(names) {
            doc = doc.meta(label, v);
        }
    }
    if keys > 0 {
        doc = doc.note(format!("its {keys} key/value notes are not shown: they are free text that may name a person"));
    }
    // A leading axis that is no axis of space holds a voxel's values.
    let kinds: Vec<&str> = get(&["kinds"]).unwrap_or_default().split_whitespace().collect();
    let directions = directions(get(&["space directions"]).unwrap_or_default());
    let spatial = |i: usize| match (kinds.get(i), directions.get(i)) {
        (Some(k), _) => matches!(*k, "domain" | "space"),
        (None, Some(d)) => d.is_some(),
        (None, None) => true,
    };
    let lead = usize::from(sizes.len() > 2 && !spatial(0));
    let channels = if lead == 1 { sizes[0].max(1) } else { 1 };
    let spacings: Vec<f64> =
        get(&["spacings"]).unwrap_or_default().split_whitespace().map(|s| s.parse().unwrap_or(f64::NAN)).collect();
    let spacing = |i: usize| {
        directions
            .get(i)
            .copied()
            .flatten()
            .or(spacings.get(i).copied())
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(1.0)
    };
    let dim = |i: usize| sizes.get(lead + i).copied().unwrap_or(1);

    let Some(sample) = nrrd_type(&type_name) else {
        return doc.note(format!("its data type ({type_name}) is not one this reader draws")).body(Body::None);
    };
    // The voxels: after the header's blank line, or in the file it names.
    let detached = get(&["data file", "datafile"]);
    let raw: Cow<[u8]> = match detached {
        Some(name) => match beside(src, name) {
            Some((data, _)) => {
                doc = doc.meta("data", "in the file beside it its header names");
                Cow::Owned(data)
            }
            None => {
                return doc
                    .note("its voxels are in another file (or a list of files) that is not beside it: only the header is shown")
                    .body(Body::None);
            }
        },
        None => Cow::Borrowed(src.bytes.get(end..).unwrap_or_default()),
    };
    let mut raw: &[u8] = &raw;
    // `line skip` and `byte skip` pass over another format's own header.
    let skip = |name: &str| get(&[name, &name.replace(' ', "")]).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    for _ in 0..skip("line skip").clamp(0, 1 << 20) {
        raw = raw.iter().position(|b| *b == b'\n').map_or(&[][..], |i| &raw[i + 1..]);
    }
    let packing = match encoding.as_str() {
        "raw" => "raw",
        "gz" | "gzip" => "gzip",
        "bz2" | "bzip2" => "bzip2",
        "txt" | "text" | "ascii" => "text",
        other => {
            return doc
                .note(format!("its voxels are {other}-encoded, which this reader does not decode"))
                .body(Body::None);
        }
    };
    let (data, cut) = match packing {
        "text" => (Cow::Owned(text_values(raw)), false),
        _ => unpack(raw, packing).unwrap_or((Cow::Borrowed(&[][..]), false)),
    };
    if cut {
        doc = doc.note("its compressed voxels end early or pass the load cap: what inflated is drawn");
    }
    let (sample, le) = if packing == "text" { (Sample::F64, true) } else { (sample, le) };
    let total = sizes.iter().try_fold(1usize, |n, s| n.checked_mul(*s)).and_then(|n| n.checked_mul(sample.bytes()));
    let mut data: &[u8] = &data;
    match skip("byte skip") {
        // −1: the voxels are the file's last bytes, whatever leads them.
        -1 if packing == "raw" => data = total.and_then(|n| data.len().checked_sub(n)).map_or(data, |at| &data[at..]),
        n if n > 0 => data = data.get(n as usize..).unwrap_or_default(),
        _ => {}
    }
    if channels > 1 {
        doc = doc.note(format!("a voxel holds {channels} values: the first of each is drawn"));
    }
    if sizes.len() > lead + 3 {
        doc = doc.note("the first volume is drawn");
    }
    Grid {
        dims: [dim(0), dim(1), dim(2)],
        spacing: [spacing(lead), spacing(lead + 1), spacing(lead + 2)],
        data,
        sample,
        le,
        channels,
        scale: (1.0, 0.0),
        y_up: false,
    }
    .draw(doc)
}

/// The length of each axis's direction vector in `(1,0,0) (0,1,0) none`:
/// `None` for an axis that is no axis of space.
fn directions(s: &str) -> Vec<Option<f64>> {
    s.split_whitespace()
        .take(16)
        .map(|v| {
            let v = v.trim_matches(|c| c == '(' || c == ')');
            let parts: Vec<f64> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            (!parts.is_empty()).then(|| parts.iter().map(|p| p * p).sum::<f64>().sqrt())
        })
        .collect()
}

fn meta_type(name: &str) -> Option<Sample> {
    Some(match name {
        "MET_CHAR" => Sample::I8,
        "MET_UCHAR" => Sample::U8,
        "MET_SHORT" => Sample::I16,
        "MET_USHORT" => Sample::U16,
        "MET_INT" | "MET_LONG" => Sample::I32,
        "MET_UINT" | "MET_ULONG" => Sample::U32,
        "MET_LONG_LONG" => Sample::I64,
        "MET_ULONG_LONG" => Sample::U64,
        "MET_FLOAT" => Sample::F32,
        "MET_DOUBLE" => Sample::F64,
        _ => return None,
    })
}

/// A MetaImage volume (`.mha`, or `.mhd` with its data file): its
/// header's fields, and its middle slices.
pub(crate) fn metaimage(doc: Doc, src: &Src) -> Doc {
    // The header is `Key = Value` lines; `ElementDataFile` is its last.
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut at = 0usize;
    let mut local = None;
    while at < src.bytes.len() && fields.len() < 1000 {
        let line_end = src.bytes[at..].iter().position(|b| *b == b'\n').map_or(src.bytes.len(), |i| at + i + 1);
        let line = String::from_utf8_lossy(&src.bytes[at..line_end.min(at + 4096)]);
        at = line_end;
        let Some((k, v)) = line.split_once('=') else { break };
        let (k, v) = (k.trim().to_string(), v.trim().to_string());
        let last = k == "ElementDataFile";
        fields.push((k, v));
        if last {
            local = Some(at);
            break;
        }
    }
    let get = |k: &str| fields.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
    let yes = |k: &str| get(k).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let numbers = |k: &str| -> Vec<f64> {
        get(k).unwrap_or_default().split_whitespace().take(16).map(|s| s.parse().unwrap_or(f64::NAN)).collect()
    };
    let sizes: Vec<usize> = numbers("DimSize").iter().map(|n| if *n >= 1.0 { *n as usize } else { 0 }).collect();
    if sizes.is_empty() {
        return doc.note("its header names no DimSize: nothing to show").body(Body::None);
    }
    let type_name = get("ElementType").unwrap_or_default().to_string();
    let channels = get("ElementNumberOfChannels").and_then(|c| c.parse::<usize>().ok()).unwrap_or(1).max(1);
    let spacings = if get("ElementSpacing").is_some() { numbers("ElementSpacing") } else { numbers("ElementSize") };
    let mut doc = doc
        .meta("object", get("ObjectType").unwrap_or("Image"))
        .meta("dimensions", format!("{} voxels", times(&sizes)))
        .meta("data type", type_name.clone());
    if !spacings.is_empty() {
        doc = doc.meta("voxel size", spacings.iter().map(|s| num(*s)).collect::<Vec<_>>().join(" × "));
    }
    if channels > 1 {
        doc = doc.meta("channels", channels.to_string());
    }
    for (label, key) in [
        ("orientation", "AnatomicalOrientation"),
        ("origin", "Offset"),
        ("origin", "Position"),
        ("origin", "Origin"),
        ("transform", "TransformMatrix"),
        ("modality", "Modality"),
    ] {
        if let Some(v) = get(key) {
            doc = doc.meta(label, v);
        }
    }
    let compressed = yes("CompressedData");
    doc = doc.meta("compression", if compressed { "zlib" } else { "none" });
    let Some(sample) = meta_type(&type_name) else {
        return doc.note(format!("its data type ({type_name}) is not one this reader draws")).body(Body::None);
    };
    let file = get("ElementDataFile").unwrap_or_default();
    let raw: Cow<[u8]> = match (file, local) {
        ("LOCAL" | "Local" | "local", Some(at)) => Cow::Borrowed(&src.bytes[at..]),
        _ => match beside(src, file) {
            Some((data, _)) => {
                doc = doc.meta("data", "in the file beside it its header names");
                Cow::Owned(data)
            }
            None => {
                return doc
                    .note("its voxels are in another file (or a list of files) that is not beside it: only the header is shown")
                    .body(Body::None);
            }
        },
    };
    let (data, cut) = unpack(&raw, if compressed { "zlib" } else { "raw" }).unwrap_or((Cow::Borrowed(&[][..]), false));
    if cut {
        doc = doc.note("its compressed voxels end early or pass the load cap: what inflated is drawn");
    }
    let total = sizes.iter().try_fold(channels, |n, s| n.checked_mul(*s)).and_then(|n| n.checked_mul(sample.bytes()));
    let mut data: &[u8] = &data;
    match get("HeaderSize").and_then(|h| h.parse::<i64>().ok()) {
        // −1: the voxels are the data file's last bytes.
        Some(-1) => data = total.and_then(|n| data.len().checked_sub(n)).map_or(data, |at| &data[at..]),
        Some(n) if n > 0 => data = data.get(n as usize..).unwrap_or_default(),
        _ => {}
    }
    if channels > 1 {
        doc = doc.note(format!("a voxel holds {channels} values: the first of each is drawn"));
    }
    if sizes.len() > 3 {
        doc = doc.note("the first volume is drawn");
    }
    let dim = |i: usize| sizes.get(i).copied().unwrap_or(1);
    let spacing = |i: usize| spacings.get(i).copied().unwrap_or(1.0);
    Grid {
        dims: [dim(0), dim(1), dim(2)],
        spacing: [spacing(0), spacing(1), spacing(2)],
        data,
        sample,
        le: !(yes("BinaryDataByteOrderMSB") || yes("ElementByteOrderMSB")),
        channels,
        scale: (1.0, 0.0),
        y_up: false,
    }
    .draw(doc)
}

#[cfg(test)]
mod tests {
    use crate::schema::Body;
    use crate::sci::lab;

    /// A NIfTI-1 (or, with no magic, Analyze) header of a 4 × 3 × 2
    /// volume of 16-bit values, voxels 1 × 2 × 3 mm.
    fn header(magic: &[u8], offset: f32) -> Vec<u8> {
        let mut h = vec![0u8; 348];
        h[..4].copy_from_slice(&348i32.to_le_bytes());
        h[38] = b'r';
        for (i, v) in [3i16, 4, 3, 2, 1, 1, 1, 1].iter().enumerate() {
            h[40 + 2 * i..42 + 2 * i].copy_from_slice(&v.to_le_bytes());
        }
        h[70..72].copy_from_slice(&4i16.to_le_bytes());
        h[72..74].copy_from_slice(&16i16.to_le_bytes());
        for (i, v) in [1f32, 1.0, 2.0, 3.0].iter().enumerate() {
            h[76 + 4 * i..80 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        h[108..112].copy_from_slice(&offset.to_le_bytes());
        h[112..116].copy_from_slice(&2f32.to_le_bytes());
        h[116..120].copy_from_slice(&10f32.to_le_bytes());
        h[123] = 2;
        h[148..156].copy_from_slice(b"test vol");
        h[254..256].copy_from_slice(&4i16.to_le_bytes());
        h[344..344 + magic.len()].copy_from_slice(magic);
        h
    }

    /// The volume's 24 values: 0, 10, …
    fn voxels() -> Vec<u8> {
        (0..24i16).flat_map(|v| (v * 10).to_le_bytes()).collect()
    }

    #[test]
    fn a_nifti_volume_says_its_grid_and_draws_its_slices() {
        let mut f = header(b"n+1\0", 352.0);
        f.extend([0u8; 4]);
        f.extend(voxels());
        let doc = lab::open("brain.nii", &f);
        assert_eq!(doc.format, "nifti");
        for (k, v) in [
            ("version", "NIfTI-1 (n+1)"),
            ("dimensions", "4 × 3 × 2 voxels"),
            ("voxel size", "1 × 2 × 3 mm"),
            ("data type", "16-bit signed"),
            ("scaling", "value × 2 + 10"),
            ("space", "MNI 152"),
            ("description", "test vol"),
        ] {
            assert_eq!(lab::meta(&doc, k), v, "{k}");
        }
        // Three slices in their true shapes (4 × 6, 4 × 6, 6 × 6 mm), gaps between.
        assert_eq!(lab::png(&doc), (4 + 6 + 4 + 6 + 6, 6));
        assert!(lab::meta(&doc, "shown").starts_with("the middle slices: axial (z 1), coronal (y 1), sagittal (x 2)"));
        // Gzipped, it is the same volume.
        use std::io::Write as _;
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&f).unwrap();
        let doc = lab::open("brain.nii.gz", z.finish().unwrap());
        assert_eq!((doc.format.as_str(), lab::png(&doc)), ("nifti", (26, 6)));
        // Cut or lying, it holds.
        for cut in [0, 40, 347, 348, 353, f.len() - 3] {
            let cut = crate::scratch::file("cut.nii", &f[..cut]);
            _ = crate::sci::read(&cut, Some("nifti")).unwrap();
        }
        let mut huge = f.clone();
        huge[42..48].copy_from_slice(&[0xff, 0x7f, 0xff, 0x7f, 0xff, 0x7f]);
        _ = lab::open("huge.nii", &huge);
    }

    #[test]
    fn an_analyze_header_finds_its_voxels_beside_it() {
        let hdr = crate::scratch::file("scan.hdr", header(b"", 0.0));
        let doc = lab::open_at(&hdr);
        assert_eq!((doc.format.as_str(), lab::meta(&doc, "version")), ("analyze", "Analyze 7.5"));
        assert!(matches!(doc.body, Body::None));
        assert!(doc.notes.iter().any(|n| n.contains("not beside it")), "{:?}", doc.notes);
        std::fs::write(hdr.with_file_name("scan.img"), voxels()).unwrap();
        let doc = lab::open_at(&hdr);
        assert_eq!(lab::png(&doc), (26, 6));
        assert!(doc.notes.iter().any(|n| n.contains("withheld")));
        // A NIfTI pair is told from Analyze by its magic.
        assert_eq!(lab::id("pair.hdr", header(b"ni1\0", 0.0)), "nifti");
        assert_eq!(lab::id("sky.hdr", b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 1\n"), "hdr");
    }

    #[test]
    fn nrrd_and_metaimage_read_their_text_headers() {
        let mut nrrd = b"NRRD0004\n# a comment\ntype: short\ndimension: 3\nsizes: 4 3 2\nspacings: 1 2 3\nendian: little\nencoding: raw\npatient:=Jane Doe\n\n".to_vec();
        nrrd.extend(voxels());
        let doc = lab::open("vol.nrrd", &nrrd);
        assert_eq!(doc.format, "nrrd");
        assert_eq!(
            (lab::meta(&doc, "version"), lab::meta(&doc, "dimensions"), lab::meta(&doc, "data type")),
            ("NRRD0004", "4 × 3 × 2", "short")
        );
        assert_eq!(lab::png(&doc), (26, 6));
        assert!(!serde_json::to_string(&doc).unwrap().contains("Jane"), "a key's value is never shown");
        let mut mha = b"ObjectType = Image\nNDims = 3\nDimSize = 4 3 2\nElementSpacing = 1 2 3\nElementType = MET_SHORT\nElementDataFile = LOCAL\n".to_vec();
        mha.extend(voxels());
        let doc = lab::open("vol.mha", &mha);
        assert_eq!(doc.format, "metaimage");
        assert_eq!(
            (lab::meta(&doc, "dimensions"), lab::meta(&doc, "data type"), lab::meta(&doc, "voxel size")),
            ("4 × 3 × 2 voxels", "MET_SHORT", "1 × 2 × 3")
        );
        assert_eq!(lab::png(&doc), (26, 6));
        // A header whose voxels are in a file beside it.
        let mhd = crate::scratch::file(
            "vol.mhd",
            "NDims = 3\nDimSize = 4 3 2\nElementType = MET_SHORT\nElementDataFile = vol.raw\n",
        );
        assert!(matches!(lab::open_at(&mhd).body, Body::None));
        std::fs::write(mhd.with_file_name("vol.raw"), voxels()).unwrap();
        // Voxels of no stated size are square: 4 × 3, 4 × 2 and 3 × 2.
        assert_eq!(lab::png(&lab::open_at(&mhd)), (4 + 6 + 4 + 6 + 3, 3));
        for bad in [
            "NRRD0004\n",
            "NRRD0004\ntype: short\nsizes: 9999999 9999999 9999999\ndimension: 3\nencoding: raw\n\n",
            "NRRD0004\ntype: nope\n\n",
        ] {
            _ = lab::open("bad.nrrd", bad);
        }
    }
}
