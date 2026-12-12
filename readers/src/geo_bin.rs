//! Binary geodata: shapefiles, Garmin FIT activities, WKB geometry,
//! OpenStreetMap PBF extracts, PMTiles archives and LAS point clouds.
//! The grids and the small files that place a picture on the earth are
//! `geo_grid`'s.
//!
//! Every count a file states is checked against the bytes in hand
//! before it sizes anything; what is kept for the drawing is capped,
//! and the true totals are said.

use crate::geo_map::{Fix, Journey, Map, P};
use crate::plot::{self, num, rd};
use crate::schema::{Body, Doc};
use crate::sci::Src;
use std::collections::{BTreeMap, HashMap};

/// The formats this module (and `geo_grid`) reads.
pub(crate) const IDS: &[&str] =
    &["shp", "fit", "wkb", "osmpbf", "pmtiles", "las", "hgt", "asciigrid", "surfer", "prj", "qgs", "qgz", "worldfile"];

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    match id {
        "shp" => shp(doc, src),
        "fit" => fit(doc, src.bytes),
        "wkb" => wkb(doc, src.bytes),
        "osmpbf" => osmpbf(doc, src),
        "pmtiles" => pmtiles(doc, src.bytes),
        "las" => las(doc, src),
        _ => crate::geo_grid::view(id, doc, src),
    }
}

/// `doc` with a detail after its format's name in the summary.
pub(crate) fn titled(doc: Doc, detail: impl std::fmt::Display) -> Doc {
    let s = format!("{} · {detail}", doc.summary);
    doc.summary(s)
}

/// `doc` refused: the reason, the file's own bytes under it.
pub(crate) fn refused(doc: Doc, why: &str) -> Doc {
    doc.note(why).body(Body::unsupported(why))
}

/// Fixed-width bytes as text: UTF-8 when they are, else Latin-1.
fn text_of(b: &[u8]) -> String {
    let b = b.split(|c| *c == 0).next().unwrap_or_default();
    match std::str::from_utf8(b) {
        Ok(s) => s.trim().to_string(),
        Err(_) => b.iter().map(|c| *c as char).collect::<String>().trim().to_string(),
    }
}

// ---- ESRI Shapefile ----

/// The most records whose shapes are kept for the drawing, and the most
/// vertices: the walk past either only counts.
const SHAPE_CAP: usize = 200_000;
const SHAPE_VERTICES: usize = 2_000_000;

fn shape_name(t: i32) -> &'static str {
    match t {
        0 => "null",
        1 => "point",
        3 => "polyline",
        5 => "polygon",
        8 => "multipoint",
        11 => "point Z",
        13 => "polyline Z",
        15 => "polygon Z",
        18 => "multipoint Z",
        21 => "point M",
        23 => "polyline M",
        25 => "polygon M",
        28 => "multipoint M",
        31 => "multipatch",
        _ => "unknown",
    }
}

/// A dBase table's layout: where its rows are and what its fields are.
struct Dbf {
    records: usize,
    header: usize,
    row: usize,
    /// `(name, type, offset in the row, length)`.
    fields: Vec<(String, char, usize, usize)>,
}

fn dbf(b: &[u8]) -> Option<Dbf> {
    let records = rd::u32(b, 4, true)? as usize;
    let (header, row) = (rd::u16(b, 8, true)? as usize, rd::u16(b, 10, true)? as usize);
    let mut fields = Vec::new();
    let (mut at, mut offset) = (32usize, 1usize);
    while at + 32 <= header.min(b.len()) && b[at] != 0x0d && fields.len() < 1024 {
        let len = b[at + 16] as usize;
        fields.push((text_of(&b[at..at + 11]), b[at + 11] as char, offset, len));
        offset += len;
        at += 32;
    }
    (row > 0 && !fields.is_empty()).then_some(Dbf { records, header, row, fields })
}

impl Dbf {
    /// The value of field `f` in row `i`.
    fn value(&self, b: &[u8], i: usize, f: usize) -> Option<String> {
        let (_, _, offset, len) = self.fields.get(f)?;
        let at = self.header.checked_add(i.checked_mul(self.row)?)?.checked_add(*offset)?;
        rd::bytes(b, at, *len).map(text_of)
    }

    /// The field a shape is best named by: a text one called a name,
    /// else the first text one.
    fn naming(&self) -> Option<usize> {
        let text = |f: &(String, char, usize, usize)| f.1 == 'C';
        self.fields
            .iter()
            .position(|f| text(f) && f.0.to_ascii_lowercase().contains("name"))
            .or_else(|| self.fields.iter().position(text))
    }
}

fn shp(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    if rd::u32(b, 0, false) != Some(9994) || b.len() < 100 {
        return refused(doc, "not a shapefile: its 100-byte header is missing");
    }
    let kind = rd::i32(b, 32, true).unwrap_or(0);
    doc = doc.meta("shape type", shape_name(kind));
    // The index has the same header; its first entry is the offset of the
    // first record (word 50), where a shapefile keeps record number 1.
    if rd::u32(b, 100, false) == Some(50) && (b.len() - 100).is_multiple_of(8) {
        let n = (b.len() - 100) / 8;
        return titled(doc, format!("index of {n} records"))
            .meta("records", n.to_string())
            .note("this is a shapefile's index (.shx): it says where each record is; the shapes are in the .shp beside it")
            .body(Body::None);
    }
    let table = src.sibling("dbf", crate::sci::LOAD_CAP);
    let layout = table.as_deref().and_then(dbf);
    let naming = layout.as_ref().and_then(Dbf::naming);
    let label = |i: usize| -> String {
        // Names are written beside the first points only.
        match (&layout, &table, naming) {
            (Some(l), Some(t), Some(f)) if i < 2000 => l.value(t, i, f).unwrap_or_default(),
            _ => String::new(),
        }
    };
    let mut map = Map::default();
    let (mut at, mut records, mut nulls, mut unknown, mut vertices) = (100usize, 0usize, 0usize, 0usize, 0usize);
    // What the walk counted and did not keep: (points, lines, areas).
    let mut extra = (0usize, 0usize, 0usize);
    while let (Some(_), Some(words)) = (rd::u32(b, at, false), rd::u32(b, at + 4, false)) {
        let len = (words as usize).saturating_mul(2);
        let Some(rec) = rd::bytes(b, at + 8, len) else { break };
        at += 8 + len;
        records += 1;
        let keep = records <= SHAPE_CAP && vertices < SHAPE_VERTICES;
        let xy = |at: usize| Some((rd::f64(rec, at, true)?, rd::f64(rec, at.checked_add(8)?, true)?));
        let count = |at: usize| rd::i32(rec, at, true).map_or(0, |n| n.max(0) as usize).min(rec.len() / 4);
        match rd::i32(rec, 0, true).unwrap_or(0) {
            0 => nulls += 1,
            1 | 11 | 21 => match xy(4).filter(|_| keep) {
                Some(p) => map.pin(p, label(records - 1)),
                None => extra.0 += 1,
            },
            8 | 18 | 28 => {
                let n = count(36).min(rec.len().saturating_sub(40) / 16);
                if keep {
                    (0..n).filter_map(|i| xy(40 + i * 16)).for_each(|p| map.pin(p, ""));
                    vertices += n;
                } else {
                    extra.0 += n;
                }
            }
            t @ (3 | 5 | 13 | 15 | 23 | 25 | 31) => {
                let area = matches!(t, 5 | 15 | 25);
                let parts = count(36);
                let first = 44 + parts * if t == 31 { 8 } else { 4 };
                let points = count(40).min(rec.len().saturating_sub(first) / 16);
                if !keep {
                    if area {
                        extra.2 += 1;
                    } else {
                        extra.1 += parts;
                    }
                    continue;
                }
                let starts: Vec<usize> = (0..parts).map(|i| count(44 + i * 4).min(points)).collect();
                let rings = starts.iter().enumerate().map(|(i, s)| {
                    let end = starts.get(i + 1).copied().unwrap_or(points).max(*s);
                    (*s..end).filter_map(|k| xy(first + k * 16)).collect::<Vec<P>>()
                });
                if area {
                    map.area(rings, 0);
                } else {
                    rings.for_each(|r| map.line(r, 0));
                }
                vertices += points;
            }
            _ => unknown += 1,
        }
    }
    doc = doc.meta("records", records.to_string());
    for (k, n) in [("null shapes", nulls), ("shapes of an unknown type", unknown)] {
        if n > 0 {
            doc = doc.meta(k, n.to_string());
        }
    }
    let said = rd::u32(b, 24, false).map_or(0, |w| u64::from(w) * 2);
    if !src.cut && said > b.len() as u64 {
        doc = doc.note(format!("the file is cut: its header says {said} bytes, it holds {}", b.len()));
    }
    if let Some(l) = &layout {
        let fields: Vec<String> = l.fields.iter().take(40).map(|f| format!("{} ({}{})", f.0, f.1, f.3)).collect();
        doc = doc.meta("attribute rows", l.records.to_string()).meta(
            "attributes",
            format!(
                "{}{}",
                fields.join(", "),
                if l.fields.len() > 40 { format!(" … {} in all", l.fields.len()) } else { String::new() }
            ),
        );
    }
    if let Some((name, projected)) =
        src.sibling("prj", 64 * 1024).and_then(|p| crate::geo_grid::crs_name(&String::from_utf8_lossy(&p)))
    {
        doc = doc.meta("coordinate system", name);
        map.projected = projected;
    }
    if extra != (0, 0, 0) {
        map.total = Some((map.pins.len() + extra.0, map.lines.len() + extra.1, map.areas.len() + extra.2));
    }
    map.finish(titled(doc, format!("{records} {} records", shape_name(kind))))
}

// ---- Garmin FIT ----

/// Seconds from 1970 to the FIT epoch (1989-12-31 00:00 UTC).
const FIT_EPOCH: f64 = 631_065_600.0;

/// One local message type's definition.
#[derive(Clone, Default)]
struct FitDef {
    le: bool,
    global: u16,
    /// `(field number, size, base type)`.
    fields: Vec<(u8, u8, u8)>,
    /// The bytes of developer fields after them.
    dev: usize,
}

/// A field's value when it is an integer of its base type and not the
/// type's "invalid" value.
fn fit_int(d: &[u8], base: u8, le: bool) -> Option<i64> {
    let (v, invalid): (i64, i64) = match (base & 0x1f, d.len()) {
        (0 | 2, 1) => (i64::from(d[0]), 0xff),
        (10, 1) => (i64::from(d[0]), 0),
        (1, 1) => (i64::from(d[0] as i8), 0x7f),
        (3, 2) => (i64::from(rd::i16(d, 0, le)?), 0x7fff),
        (4, 2) => (i64::from(rd::u16(d, 0, le)?), 0xffff),
        (11, 2) => (i64::from(rd::u16(d, 0, le)?), 0),
        (5, 4) => (i64::from(rd::i32(d, 0, le)?), 0x7fff_ffff),
        (6, 4) => (i64::from(rd::u32(d, 0, le)?), 0xffff_ffff),
        (12, 4) => (i64::from(rd::u32(d, 0, le)?), 0),
        _ => return None,
    };
    (v != invalid).then_some(v)
}

fn fit_message(global: u16) -> String {
    match global {
        0 => "file_id",
        2 => "device_settings",
        3 => "user_profile",
        12 => "sport",
        18 => "session",
        19 => "lap",
        20 => "record",
        21 => "event",
        23 => "device_info",
        26 => "workout",
        27 => "workout_step",
        31 => "course",
        32 => "course_point",
        34 => "activity",
        49 => "file_creator",
        55 => "monitoring",
        78 => "hrv",
        101 => "length",
        206 => "field_description",
        207 => "developer_data_id",
        n => return format!("message {n}"),
    }
    .to_string()
}

fn fit_sport(v: i64) -> String {
    const SPORTS: [&str; 20] = [
        "generic",
        "running",
        "cycling",
        "transition",
        "fitness equipment",
        "swimming",
        "basketball",
        "soccer",
        "tennis",
        "American football",
        "training",
        "walking",
        "cross-country skiing",
        "alpine skiing",
        "snowboarding",
        "rowing",
        "mountaineering",
        "hiking",
        "multisport",
        "paddling",
    ];
    usize::try_from(v).ok().and_then(|i| SPORTS.get(i)).map_or_else(|| format!("sport {v}"), |s| s.to_string())
}

/// What one FIT file's messages say.
#[derive(Default)]
struct Fit {
    fixes: Vec<Fix>,
    messages: BTreeMap<u16, usize>,
    /// The `file_id` and `session` fields kept: `(message, field) → value`.
    kept: BTreeMap<(u16, u8), i64>,
    sports: Vec<String>,
    heart: (u64, u64, i64),
    last_time: i64,
    files: usize,
}

/// One FIT file at `b[at..]`: its messages added to `out`. Where it
/// ends (the next chained file starts there), or `None` when no file
/// starts here.
fn fit_file(b: &[u8], at: usize, out: &mut Fit) -> Option<usize> {
    let size = rd::u8(b, at)? as usize;
    if size < 12 || rd::bytes(b, at + 8, 4)? != b".FIT" {
        return None;
    }
    let end = at.checked_add(size)?.checked_add(rd::u32(b, at + 4, true)? as usize)?;
    let data = &b[..end.min(b.len())];
    let mut defs: Vec<Option<FitDef>> = vec![None; 16];
    let mut i = at + size;
    while let Some(h) = rd::u8(data, i) {
        i += 1;
        if h & 0x80 == 0 && h & 0x40 != 0 {
            // A definition: the layout of the data messages that follow.
            let Some(n) = rd::u8(data, i + 4) else { break };
            let le = rd::u8(data, i + 1) == Some(0);
            let mut def = FitDef { le, global: rd::u16(data, i + 2, le).unwrap_or(0), ..FitDef::default() };
            i += 5;
            let Some(fields) = rd::bytes(data, i, n as usize * 3) else { break };
            def.fields = fields.as_chunks::<3>().0.iter().map(|f| (f[0], f[1], f[2])).collect();
            i += fields.len();
            if h & 0x20 != 0 {
                let Some(n) = rd::u8(data, i) else { break };
                let Some(dev) = rd::bytes(data, i + 1, n as usize * 3) else { break };
                def.dev = dev.as_chunks::<3>().0.iter().map(|f| f[1] as usize).sum();
                i += 1 + dev.len();
            }
            defs[(h & 0x0f) as usize] = Some(def);
            continue;
        }
        // A data message, its time maybe packed into the header.
        let (local, packed) = if h & 0x80 != 0 { ((h >> 5) & 3, Some(i64::from(h & 31))) } else { (h & 0x0f, None) };
        let Some(def) = &defs[local as usize] else { break };
        let len = def.fields.iter().map(|f| f.1 as usize).sum::<usize>() + def.dev;
        let Some(msg) = rd::bytes(data, i, len) else { break };
        i += len;
        *out.messages.entry(def.global).or_default() += 1;
        if let Some(offset) = packed {
            out.last_time = (out.last_time & !31) + offset + if offset < out.last_time & 31 { 32 } else { 0 };
        }
        let mut field_at = 0usize;
        let mut get = BTreeMap::new();
        for (num, size, base) in &def.fields {
            if let Some(v) = fit_int(&msg[field_at..field_at + *size as usize], *base, def.le) {
                get.insert(*num, v);
            }
            field_at += *size as usize;
        }
        if let Some(t) = get.get(&253) {
            out.last_time = *t;
        }
        match def.global {
            0 | 18 => {
                if def.global == 18
                    && let Some(s) = get.get(&5)
                {
                    out.sports.push(fit_sport(*s));
                }
                // The first session's totals stand for the file.
                for (k, v) in get {
                    out.kept.entry((def.global, k)).or_insert(v);
                }
            }
            20 => {
                if let Some(hr) = get.get(&3) {
                    out.heart = (out.heart.0 + *hr as u64, out.heart.1 + 1, out.heart.2.max(*hr));
                }
                if let (Some(lat), Some(lon)) = (get.get(&0), get.get(&1)) {
                    let degrees = |v: &i64| *v as f64 * (180.0 / 2_147_483_648.0);
                    out.fixes.push(Fix {
                        at: (degrees(lon), degrees(lat)),
                        ele: get.get(&78).or(get.get(&2)).map(|v| *v as f64 / 5.0 - 500.0),
                        time: (out.last_time > 0).then_some(out.last_time as f64 + FIT_EPOCH),
                    });
                }
            }
            _ => {}
        }
    }
    out.files += 1;
    // Its checksum follows the data.
    Some(end.saturating_add(2))
}

fn fit(mut doc: Doc, b: &[u8]) -> Doc {
    let mut f = Fit::default();
    let mut at = 0;
    // Several files may be chained in one.
    while f.files < 64
        && let Some(next) = fit_file(b, at, &mut f)
    {
        at = next;
    }
    if f.files == 0 {
        return refused(doc, "not a FIT file: its header is missing");
    }
    if at > b.len().saturating_add(2) {
        doc = doc.note("the file is cut: its header says more data than it holds");
    }
    let id = |k: u8| f.kept.get(&(0, k)).copied();
    let session = |k: u8| f.kept.get(&(18, k)).copied();
    if let Some(t) = id(0) {
        let kind = match t {
            1 => "device",
            2 => "settings",
            3 => "sport",
            4 => "activity",
            5 => "workout",
            6 => "course",
            7 => "schedules",
            9 => "weight",
            10 => "totals",
            11 => "goals",
            14 => "blood pressure",
            15 | 32 => "monitoring",
            20 => "activity summary",
            28 => "daily monitoring",
            34 => "segment",
            35 => "segment list",
            _ => "",
        };
        doc = doc.meta("file type", if kind.is_empty() { format!("type {t}") } else { kind.to_string() });
    }
    if let Some(m) = id(1) {
        let name = match m {
            1 => "Garmin",
            15 => "Dynastream",
            23 => "Suunto",
            32 => "Wahoo Fitness",
            255 => "development",
            260 => "Zwift",
            265 => "Strava",
            _ => "",
        };
        let product = id(2).map(|p| format!(", product {p}")).unwrap_or_default();
        doc = doc.meta(
            "manufacturer",
            if name.is_empty() { format!("maker {m}{product}") } else { format!("{name}{product}") },
        );
    }
    if let Some(t) = id(4) {
        doc = doc.meta("created", view_doc::utc(t + FIT_EPOCH as i64));
    }
    if !f.sports.is_empty() {
        f.sports.dedup();
        doc = doc.meta("sport", f.sports.join(", "));
    }
    if let Some(d) = session(9) {
        doc = doc.meta("recorded distance", crate::geo_map::km(d as f64 / 100_000.0));
    }
    if let Some(t) = session(7) {
        doc = doc.meta("recorded time", crate::util::duration(t.max(0) as u64));
    }
    if let Some(c) = session(11) {
        doc = doc.meta("calories", format!("{c} kcal"));
    }
    if let (Some(up), Some(down)) = (session(22), session(23)) {
        doc = doc.meta("recorded climb", format!("{up} m up, {down} m down"));
    }
    let heart = match (session(16), session(17), f.heart) {
        (Some(avg), Some(max), _) => Some((avg, max)),
        (_, _, (sum, n, max)) if n > 0 => Some(((sum as f64 / n as f64).round() as i64, max)),
        _ => None,
    };
    if let Some((avg, max)) = heart {
        doc = doc.meta("heart rate", format!("{avg} bpm average, {max} bpm highest"));
    }
    doc = Journey::of([&f.fixes[..]]).facts(doc);
    let messages: Vec<(String, usize)> = f.messages.iter().map(|(g, n)| (fit_message(*g), *n)).collect();
    let total: usize = messages.iter().map(|m| m.1).sum();
    doc = doc.meta("messages", total.to_string());
    if f.files > 1 {
        doc = doc.meta("chained files", f.files.to_string());
    }
    if f.fixes.is_empty() {
        // No position was recorded (an indoor session, a settings file):
        // what the file holds, message by message.
        let rows = messages.into_iter().map(|(name, n)| vec![name, n.to_string()]).collect();
        return crate::sci::table(
            titled(doc, format!("{total} messages")),
            &["message", "count"],
            rows,
            0,
            "message kinds",
        )
        .note("no position is recorded in it: its messages are listed instead of a map");
    }
    let mut map = Map { journeys: true, ..Map::default() };
    let n = f.fixes.len();
    map.line(f.fixes.iter().map(|x| x.at), 0);
    map.finish(titled(doc, format!("{n} positions")))
}

// ---- WKB ----

/// What a WKB stream holds.
#[derive(Default)]
pub(crate) struct Wkb {
    pub map: Map,
    pub srid: Option<u32>,
    /// How many of each kind, nested ones too.
    pub kinds: BTreeMap<&'static str, usize>,
    pub extra: &'static str,
}

/// One geometry at `*at`, added to `out`; `None` when the bytes are no
/// geometry (or end inside one). `*at` moves past what was read.
fn wkb_geometry(b: &[u8], at: &mut usize, depth: usize, out: &mut Wkb) -> Option<()> {
    if depth > 16 {
        return None;
    }
    let le = match rd::u8(b, *at)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let raw = rd::u32(b, *at + 1, le)?;
    let mut next = *at + 5;
    // PostGIS marks dimensions and an SRID in the type's high bits; ISO
    // adds a thousand per dimension kind.
    let (mut z, mut m) = (raw & 0x8000_0000 != 0, raw & 0x4000_0000 != 0);
    if raw & 0x2000_0000 != 0 {
        out.srid = Some(rd::u32(b, next, le)?);
        next += 4;
    }
    let code = raw & 0x1fff_ffff;
    match code / 1000 {
        0 => {}
        1 => z = true,
        2 => m = true,
        3 => (z, m) = (true, true),
        _ => return None,
    }
    out.extra = match (z, m) {
        (true, true) => "XYZM",
        (true, false) => "XYZ",
        (false, true) => "XYM",
        (false, false) => out.extra,
    };
    let step = 16 + 8 * usize::from(z) + 8 * usize::from(m);
    let point = |at: &mut usize| -> Option<P> {
        let p = (rd::f64(b, *at, le)?, rd::f64(b, *at + 8, le)?);
        rd::bytes(b, *at, step)?;
        *at += step;
        Some(p)
    };
    // A count can never pass the bytes that are left.
    let count = |at: &mut usize| -> Option<usize> {
        let n = rd::u32(b, *at, le)? as usize;
        *at += 4;
        (n <= b.len() - *at).then_some(n)
    };
    let name = match code % 1000 {
        1 => {
            let p = point(&mut next)?;
            out.map.pin(p, "");
            "point"
        }
        2 => {
            let n = count(&mut next)?;
            let line = (0..n).map(|_| point(&mut next)).collect::<Option<Vec<P>>>()?;
            out.map.line(line, 0);
            "line"
        }
        3 => {
            let rings = count(&mut next)?;
            let mut all = Vec::new();
            for _ in 0..rings {
                let n = count(&mut next)?;
                all.push((0..n).map(|_| point(&mut next)).collect::<Option<Vec<P>>>()?);
            }
            out.map.area(all, 0);
            "polygon"
        }
        k @ 4..=7 => {
            for _ in 0..count(&mut next)? {
                wkb_geometry(b, &mut next, depth + 1, out)?;
            }
            ["multipoint", "multiline", "multipolygon", "collection"][k as usize - 4]
        }
        _ => return None,
    };
    *out.kinds.entry(name).or_default() += 1;
    *at = next;
    Some(())
}

/// The geometries of `b`, one after another: what they hold, how many
/// there are at the top, and how many bytes they took.
pub(crate) fn wkb_read(b: &[u8]) -> (Wkb, usize, usize) {
    let (mut out, mut at, mut n) = (Wkb::default(), 0, 0);
    while at < b.len() && wkb_geometry(b, &mut at, 0, &mut out).is_some() {
        n += 1;
    }
    (out, n, at)
}

/// WKB written as hex digits (a database's export), as its bytes.
pub(crate) fn unhex(text: &[u8]) -> Option<Vec<u8>> {
    let digits: Vec<u8> = text.iter().copied().filter(|c| !c.is_ascii_whitespace()).collect();
    if digits.is_empty() || !digits.len().is_multiple_of(2) {
        return None;
    }
    let nibble = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    digits.as_chunks::<2>().0.iter().map(|p| Some(nibble(p[0])? << 4 | nibble(p[1])?)).collect()
}

fn wkb(mut doc: Doc, b: &[u8]) -> Doc {
    let hex = if b.first().is_some_and(u8::is_ascii_hexdigit) { unhex(b) } else { None };
    if hex.is_some() {
        doc = doc.meta("encoding", "hexadecimal text");
    }
    let bytes = hex.as_deref().unwrap_or(b);
    let (mut out, n, used) = wkb_read(bytes);
    if n == 0 {
        return refused(doc, "no WKB geometry in it");
    }
    if used < bytes.len() {
        doc = doc.note(format!("{} bytes after the last whole geometry are not WKB", bytes.len() - used));
    }
    let kinds: Vec<String> = out.kinds.iter().map(|(k, n)| format!("{k} {n}")).collect();
    doc = doc.meta("geometries", n.to_string()).meta("kinds", kinds.join(", "));
    if !out.extra.is_empty() {
        doc = doc.meta("dimensions", out.extra);
    }
    if let Some(srid) = out.srid {
        doc = doc.meta("SRID", srid.to_string());
        // Anything but the geographic systems is in its own units.
        out.map.projected = !matches!(srid, 0 | 4326 | 4269 | 4258 | 4979);
    }
    out.map.finish(titled(doc, crate::util::counted(n, "geometry", "geometries")))
}

// ---- OpenStreetMap PBF ----

/// A protobuf message's fields, one after another. A field that is cut
/// or of a wire type no longer written ends the walk.
struct Pb<'a>(&'a [u8]);

enum V<'a> {
    Int(u64),
    Bytes(&'a [u8]),
}

impl<'a> Pb<'a> {
    fn varint(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..10 {
            let (b, rest) = self.0.split_first()?;
            self.0 = rest;
            v |= u64::from(b & 0x7f) << (7 * i);
            if *b < 0x80 {
                return Some(v);
            }
        }
        None
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }
}

impl<'a> Iterator for Pb<'a> {
    type Item = (u64, V<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let key = self.varint()?;
        let v = match key & 7 {
            0 => V::Int(self.varint()?),
            1 => V::Int(u64::from_le_bytes(self.take(8)?.try_into().ok()?)),
            2 => {
                let n = usize::try_from(self.varint()?).ok()?;
                V::Bytes(self.take(n)?)
            }
            5 => V::Int(u64::from(u32::from_le_bytes(self.take(4)?.try_into().ok()?))),
            _ => return None,
        };
        Some((key >> 3, v))
    }
}

fn zigzag(v: u64) -> i64 {
    (v >> 1) as i64 ^ -((v & 1) as i64)
}

/// A packed field's signed values, each the sum of the deltas so far.
fn deltas(b: &[u8]) -> impl Iterator<Item = i64> + '_ {
    let mut pb = Pb(b);
    let mut sum = 0i64;
    std::iter::from_fn(move || {
        sum = sum.wrapping_add(zigzag(pb.varint()?));
        Some(sum)
    })
}

fn packed(b: &[u8]) -> impl Iterator<Item = u64> + '_ {
    let mut pb = Pb(b);
    std::iter::from_fn(move || pb.varint())
}

/// The most one PBF blob inflates to (the format's own limit), and the
/// most all the decoded ones may: past it the blobs are only counted.
const BLOB_CAP: u64 = 32 * 1024 * 1024;
const PBF_BUDGET: usize = 96 * 1024 * 1024;
/// The most node positions and ways kept to draw the extract.
const NODE_CAP: usize = 1_500_000;
const WAY_CAP: usize = 200_000;

/// A blob's data: stored raw, or zlib. Another compression is named.
fn pbf_blob(blob: &[u8]) -> Result<Vec<u8>, &'static str> {
    use std::io::Read as _;
    for (field, v) in Pb(blob) {
        match (field, v) {
            (1, V::Bytes(raw)) => return Ok(raw.to_vec()),
            (3, V::Bytes(z)) => {
                let mut out = Vec::new();
                // What inflated before a broken end still counts.
                _ = flate2::read::ZlibDecoder::new(z).take(BLOB_CAP).read_to_end(&mut out);
                return Ok(out);
            }
            (4, _) => return Err("LZMA"),
            (6, _) => return Err("LZ4"),
            (7, _) => return Err("Zstandard"),
            _ => {}
        }
    }
    Err("an unknown compression")
}

/// What the decoded data blocks of a PBF hold.
#[derive(Default)]
struct Osm {
    nodes: usize,
    ways: usize,
    relations: usize,
    at: HashMap<i64, (f32, f32)>,
    kept_ways: Vec<Vec<i64>>,
    /// Named places: `(position, name)`.
    places: Vec<(P, String)>,
}

fn pbf_block(block: &[u8], osm: &mut Osm) {
    let mut strings: Vec<&[u8]> = Vec::new();
    let mut groups: Vec<&[u8]> = Vec::new();
    let (mut granularity, mut lat0, mut lon0) = (100.0, 0.0, 0.0);
    for (field, v) in Pb(block) {
        match (field, v) {
            (1, V::Bytes(table)) => {
                strings = Pb(table).filter_map(|(_, v)| if let V::Bytes(s) = v { Some(s) } else { None }).collect()
            }
            (2, V::Bytes(g)) => groups.push(g),
            (17, V::Int(g)) => granularity = g as f64,
            (19, V::Int(o)) => lat0 = o as i64 as f64,
            (20, V::Int(o)) => lon0 = o as i64 as f64,
            _ => {}
        }
    }
    let degrees = |v: i64, offset: f64| (offset + granularity * v as f64) * 1e-9;
    let string = |i: u64| usize::try_from(i).ok().and_then(|i| strings.get(i)).map(|s| String::from_utf8_lossy(s));
    for (field, v) in groups.into_iter().flat_map(Pb) {
        let V::Bytes(b) = v else { continue };
        match field {
            // A node written by itself.
            1 => {
                osm.nodes += 1;
                let (mut id, mut lat, mut lon) = (0, 0, 0);
                for (f, v) in Pb(b) {
                    match (f, v) {
                        (1, V::Int(v)) => id = zigzag(v),
                        (8, V::Int(v)) => lat = zigzag(v),
                        (9, V::Int(v)) => lon = zigzag(v),
                        _ => {}
                    }
                }
                if osm.at.len() < NODE_CAP {
                    osm.at.insert(id, (degrees(lon, lon0) as f32, degrees(lat, lat0) as f32));
                }
            }
            // Dense nodes: ids, latitudes and longitudes as deltas, the
            // tags of all of them in one run, a zero after each node's.
            2 => {
                let field_of = |n: u64| {
                    Pb(b).find_map(|(f, v)| if let (true, V::Bytes(x)) = (f == n, v) { Some(x) } else { None })
                };
                let (ids, lats, lons) = (field_of(1), field_of(8), field_of(9));
                let mut tags = packed(field_of(10).unwrap_or_default());
                let all = deltas(ids.unwrap_or_default())
                    .zip(deltas(lats.unwrap_or_default()))
                    .zip(deltas(lons.unwrap_or_default()));
                for ((id, lat), lon) in all {
                    osm.nodes += 1;
                    let at = (degrees(lon, lon0), degrees(lat, lat0));
                    if osm.at.len() < NODE_CAP {
                        osm.at.insert(id, (at.0 as f32, at.1 as f32));
                    }
                    let (mut place, mut name) = (false, None);
                    while let Some(k) = tags.next().filter(|k| *k != 0) {
                        let v = tags.next().unwrap_or(0);
                        match string(k).as_deref() {
                            Some("place") => place = matches!(string(v).as_deref(), Some("city" | "town" | "village")),
                            Some("name") => name = string(v).map(|s| s.into_owned()),
                            _ => {}
                        }
                    }
                    if let (true, Some(name), true) = (place, name, osm.places.len() < 200) {
                        osm.places.push((at, name));
                    }
                }
            }
            3 => {
                osm.ways += 1;
                if osm.kept_ways.len() < WAY_CAP
                    && let Some(refs) =
                        Pb(b).find_map(|(f, v)| if let (8, V::Bytes(x)) = (f, v) { Some(x) } else { None })
                {
                    osm.kept_ways.push(deltas(refs).collect());
                }
            }
            4 => osm.relations += 1,
            _ => {}
        }
    }
}

fn osmpbf(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    let mut osm = Osm::default();
    let (mut at, mut blocks, mut decoded, mut spent) = (0usize, 0usize, 0usize, 0usize);
    let mut unread: Option<&str> = None;
    let mut header = false;
    while let Some(len) = rd::u32(b, at, false).map(|l| l as usize).filter(|l| *l <= 64 * 1024) {
        let Some(head) = rd::bytes(b, at + 4, len) else { break };
        let (mut kind, mut size) = (&b""[..], 0usize);
        for (field, v) in Pb(head) {
            match (field, v) {
                (1, V::Bytes(t)) => kind = t,
                (3, V::Int(n)) => size = n as usize,
                _ => {}
            }
        }
        let Some(blob) = rd::bytes(b, at + 4 + len, size) else { break };
        at += 4 + len + size;
        if kind == b"OSMData" {
            blocks += 1;
        }
        if kind != b"OSMHeader" && (kind != b"OSMData" || spent >= PBF_BUDGET) {
            continue;
        }
        let data = match pbf_blob(blob) {
            Ok(data) => data,
            Err(how) => {
                unread = Some(how);
                continue;
            }
        };
        spent += data.len();
        if kind == b"OSMData" {
            decoded += 1;
            pbf_block(&data, &mut osm);
            continue;
        }
        header = true;
        let mut features = (Vec::new(), Vec::new());
        for (field, v) in Pb(&data) {
            match (field, v) {
                (1, V::Bytes(bbox)) => {
                    let mut edge = [0.0f64; 5];
                    for (f, v) in Pb(bbox) {
                        if let (1..=4, V::Int(v)) = (f, v) {
                            edge[f as usize] = zigzag(v) as f64 * 1e-9;
                        }
                    }
                    // Left, right, top, bottom, in that order.
                    doc = doc.meta(
                        "declared bounds",
                        format!(
                            "{} … {}",
                            crate::geo_map::place((edge[1], edge[4])),
                            crate::geo_map::place((edge[2], edge[3]))
                        ),
                    );
                }
                (4, V::Bytes(s)) => features.0.push(String::from_utf8_lossy(s).into_owned()),
                (5, V::Bytes(s)) => features.1.push(String::from_utf8_lossy(s).into_owned()),
                (16, V::Bytes(s)) => doc = doc.meta("written by", String::from_utf8_lossy(s)),
                (17, V::Bytes(s)) => doc = doc.meta("source", String::from_utf8_lossy(s)),
                (32, V::Int(t)) => doc = doc.meta("data as of", view_doc::utc(t as i64)),
                (33, V::Int(n)) => doc = doc.meta("replication sequence", n.to_string()),
                (34, V::Bytes(s)) => doc = doc.meta("replication from", String::from_utf8_lossy(s)),
                _ => {}
            }
        }
        for (k, list) in [("required features", features.0), ("optional features", features.1)] {
            if !list.is_empty() {
                doc = doc.meta(k, list.join(", "));
            }
        }
    }
    if !header && blocks == 0 {
        return refused(doc, "no OpenStreetMap PBF block in it");
    }
    doc = doc.meta("data blocks", blocks.to_string());
    let whole = decoded == blocks && !src.cut;
    let scope = if whole { String::new() } else { format!(" (in the first {decoded} of {blocks} blocks)") };
    for (k, n) in [("nodes", osm.nodes), ("ways", osm.ways), ("relations", osm.relations)] {
        doc = doc.meta(k, format!("{n}{scope}"));
    }
    if let Some(how) = unread {
        doc = doc.note(format!("blocks packed with {how} are counted, not read"));
    }
    if !whole && decoded > 0 {
        doc = doc
            .note(format!("the map draws the first {decoded} of {blocks} data blocks: the rest are counted, not read"));
    }
    let mut map = Map::default();
    for (at, name) in std::mem::take(&mut osm.places) {
        map.pin(at, name);
    }
    for way in &osm.kept_ways {
        map.line(way.iter().filter_map(|id| osm.at.get(id)).map(|(x, y)| (f64::from(*x), f64::from(*y))), 0);
    }
    if map.lines.is_empty() {
        // No way to draw (or their nodes are far behind): the nodes
        // themselves show where the extract lies.
        let step = osm.at.len().div_ceil(20_000).max(1);
        for (x, y) in osm.at.values().step_by(step) {
            map.pin((f64::from(*x), f64::from(*y)), "");
        }
    }
    let doc = titled(doc, format!("{blocks} data blocks"));
    if map.is_empty() {
        return doc.note("its header's facts are shown: no node or way was read to draw").body(Body::None);
    }
    // The map's own counts would be of what was drawn, not of the file.
    let mut drawn = map.finish(Doc::default());
    drawn.meta.retain(|m| m.k == "bounds");
    let mut doc = doc.body(drawn.body);
    doc.meta.extend(drawn.meta);
    doc.notes.extend(drawn.notes);
    doc
}

// ---- PMTiles ----

fn pmtiles(mut doc: Doc, b: &[u8]) -> Doc {
    if !b.starts_with(b"PMTiles") || b.len() < 127 {
        return refused(doc, "not a PMTiles archive: its 127-byte header is missing");
    }
    if b[7] != 3 {
        return refused(doc.meta("version", b[7].to_string()), "only version 3 of PMTiles is read");
    }
    let u = |at: usize| rd::u64(b, at, true).unwrap_or(0);
    let e7 = |at: usize| f64::from(rd::i32(b, at, true).unwrap_or(0)) / 1e7;
    let packing = |c: u8| match c {
        1 => "none",
        2 => "gzip",
        3 => "Brotli",
        4 => "Zstandard",
        _ => "unknown",
    };
    let tiles = match b[99] {
        1 => "vector tiles (MVT)",
        2 => "PNG",
        3 => "JPEG",
        4 => "WebP",
        5 => "AVIF",
        _ => "unknown",
    };
    doc = doc
        .meta("version", "3")
        .meta("tiles", tiles)
        .meta("zoom levels", format!("{} … {}", b[100], b[101]))
        .meta(
            "bounds",
            format!("{} … {}", crate::geo_map::place((e7(102), e7(106))), crate::geo_map::place((e7(110), e7(114)))),
        )
        .meta("centre", format!("{} at zoom {}", crate::geo_map::place((e7(119), e7(123))), b[118]))
        .meta("addressed tiles", u(72).to_string())
        .meta("tile entries", u(80).to_string())
        .meta("tile contents", u(88).to_string())
        .meta("tile data", crate::util::size(u(64)))
        .meta("tile compression", packing(b[98]))
        .meta("directory compression", packing(b[97]))
        .meta("clustered", if b[96] == 1 { "yes" } else { "no" });
    // The archive's own description: JSON, packed like the directories.
    let json =
        usize::try_from(u(24)).ok().zip(usize::try_from(u(32)).ok()).and_then(|(at, n)| rd::bytes(b, at, n)).and_then(
            |raw| {
                let text = match b[97] {
                    1 => raw.to_vec(),
                    2 => crate::sci::gunzip(raw, 8 * 1024 * 1024).0,
                    _ => return None,
                };
                serde_json::from_slice::<serde_json::Value>(&text).ok()
            },
        );
    let doc = titled(doc, format!("{tiles}, zoom {} … {}", b[100], b[101]));
    let Some(json) = json else {
        return doc.note("its header's facts are shown: the tiles themselves are not drawn").body(Body::None);
    };
    let mut doc = doc;
    for k in ["name", "description", "attribution", "type", "version", "format"] {
        if let Some(v) = json.get(k).and_then(|v| v.as_str()).filter(|v| !v.is_empty()) {
            doc = doc.meta(format!("archive {k}"), v);
        }
    }
    let layers: Vec<Vec<String>> = json
        .get("vector_layers")
        .and_then(|l| l.as_array())
        .map(|layers| {
            layers
                .iter()
                .map(|l| {
                    let text = |k: &str| match l.get(k) {
                        Some(serde_json::Value::String(s)) => s.clone(),
                        Some(serde_json::Value::Null) | None => String::new(),
                        Some(v) => v.to_string(),
                    };
                    let fields = l
                        .get("fields")
                        .and_then(|f| f.as_object())
                        .map(|f| f.keys().cloned().collect::<Vec<_>>().join(", "));
                    vec![text("id"), text("minzoom"), text("maxzoom"), fields.unwrap_or_default(), text("description")]
                })
                .collect()
        })
        .unwrap_or_default();
    if layers.is_empty() {
        return doc.note("its header's facts are shown: the tiles themselves are not drawn").body(Body::None);
    }
    crate::sci::table(doc, &["layer", "from zoom", "to zoom", "fields", "description"], layers, 0, "layers")
        .note("its vector layers are listed: the tiles themselves are not drawn")
}

// ---- LAS point clouds ----

/// The most points one cloud's picture is made from.
const CLOUD_POINTS: usize = 2_000_000;

fn las(mut doc: Doc, src: &Src) -> Doc {
    let b = src.bytes;
    if !b.starts_with(b"LASF") || b.len() < 227 {
        return refused(doc, "not a LAS file: its header is missing");
    }
    let f = |at: usize| rd::f64(b, at, true).unwrap_or(f64::NAN);
    let (major, minor) = (b[24], b[25]);
    let header = rd::u16(b, 94, true).unwrap_or(227) as usize;
    let data = rd::u32(b, 96, true).unwrap_or(0) as usize;
    let (raw_format, record) = (b[104], rd::u16(b, 105, true).unwrap_or(0) as usize);
    let (format, mut packed) = (raw_format & 0x3f, raw_format & 0x80 != 0);
    let legacy = u64::from(rd::u32(b, 107, true).unwrap_or(0));
    let points = if (major, minor) >= (1, 4) && header >= 375 {
        rd::u64(b, 247, true).unwrap_or(legacy).max(legacy)
    } else {
        legacy
    };
    let (scale, offset) = ([f(131), f(139), f(147)], [f(155), f(163), f(171)]);
    let (max, min) = ([f(179), f(195), f(211)], [f(187), f(203), f(219)]);
    let holds = match format {
        0 => "position, intensity, return, class",
        1 => "+ GPS time",
        2 => "+ colour",
        3 => "+ GPS time, colour",
        4 => "+ GPS time, waveform",
        5 => "+ GPS time, colour, waveform",
        6 => "LAS 1.4 base: + GPS time",
        7 => "LAS 1.4: + colour",
        8 => "LAS 1.4: + colour, near infrared",
        9 => "LAS 1.4: + waveform",
        10 => "LAS 1.4: + colour, near infrared, waveform",
        _ => "unknown",
    };
    doc = doc
        .meta("version", format!("{major}.{minor}"))
        .meta("points", points.to_string())
        .meta("point format", format!("{format} ({holds}), {record} bytes each"));
    for (k, at) in [("system", 26), ("software", 58)] {
        let v = rd::text(b, at, 32);
        if !v.is_empty() {
            doc = doc.meta(k, v);
        }
    }
    let (day, year) = (rd::u16(b, 90, true).unwrap_or(0), rd::u16(b, 92, true).unwrap_or(0));
    if year > 0 {
        doc = doc.meta("created", format!("day {day} of {year}"));
    }
    doc = doc
        .meta("x", format!("{} … {}", num(min[0]), num(max[0])))
        .meta("y", format!("{} … {}", num(min[1]), num(max[1])))
        .meta("z", format!("{} … {}", num(min[2]), num(max[2])))
        .meta("scale", format!("{}, {}, {}", num(scale[0]), num(scale[1]), num(scale[2])));
    // The variable records after the header: where the coordinate system
    // is, and whether the points are compressed.
    let (mut at, records) = (header, rd::u32(b, 100, true).unwrap_or(0));
    doc = doc.meta("variable records", records.to_string());
    for _ in 0..records.min(4096) {
        let (Some(id), Some(len)) = (rd::u16(b, at + 18, true), rd::u16(b, at + 20, true)) else { break };
        let user = rd::text(b, at + 2, 16);
        let Some(body) = rd::bytes(b, at + 54, len as usize) else { break };
        at += 54 + len as usize;
        match (user.as_str(), id) {
            ("LASF_Projection", 2112) => {
                if let Some((name, _)) = crate::geo_grid::crs_name(&String::from_utf8_lossy(body)) {
                    doc = doc.meta("coordinate system", name);
                }
            }
            ("LASF_Projection", 34735) => {
                // GeoTIFF keys: four numbers each, after a header of four.
                let key = |want: u16| {
                    body.as_chunks::<8>().0.iter().skip(1).find_map(|k| {
                        let (id, place) = (rd::u16(k, 0, true)?, rd::u16(k, 2, true)?);
                        (id == want && place == 0).then(|| rd::u16(k, 6, true)).flatten()
                    })
                };
                if let Some(code) = key(3072).or(key(2048)).filter(|c| *c != 0 && *c != 32767) {
                    doc = doc.meta("coordinate system", format!("EPSG:{code}"));
                }
            }
            ("laszip encoded", _) => packed = true,
            _ => {}
        }
    }
    if packed {
        return titled(doc, format!("{points} points, compressed"))
            .meta("compression", "LASzip (LAZ)")
            .note("its header's facts are shown: the points are LASzip-compressed and are not drawn")
            .body(Body::None);
    }
    let doc = titled(doc, format!("{points} points"));
    // A view from above: each cell the height of its highest point.
    let have = if record >= 12 { b.len().saturating_sub(data) / record } else { 0 };
    let n = usize::try_from(points).unwrap_or(usize::MAX).min(have);
    let (dx, dy) = (max[0] - min[0], max[1] - min[1]);
    if n == 0 || !(dx.is_finite() && dy.is_finite()) || dx < 0.0 || dy < 0.0 {
        return doc.note("its header's facts are shown: no point could be read to draw").body(Body::None);
    }
    let (dx, dy) = (dx.max(1e-9), dy.max(1e-9));
    // As many cells a side as the points can fill: a sparse cloud is
    // drawn coarse, so a point is a square a person can see.
    let side = ((n as f64).sqrt() * 2.5).clamp(48.0, 640.0);
    let k = (side / dx).min(side / dy);
    let (w, h) = (((dx * k).round() as usize).clamp(8, 640), ((dy * k).round() as usize).clamp(8, 640));
    let mut cells = vec![f64::NAN; w * h];
    let step = n.div_ceil(CLOUD_POINTS).max(1);
    for i in (0..n).step_by(step) {
        let p = data + i * record;
        let (Some(x), Some(y), Some(z)) = (rd::i32(b, p, true), rd::i32(b, p + 4, true), rd::i32(b, p + 8, true))
        else {
            break;
        };
        let (x, y, z) = (
            f64::from(x) * scale[0] + offset[0],
            f64::from(y) * scale[1] + offset[1],
            f64::from(z) * scale[2] + offset[2],
        );
        let (cx, cy) = (((x - min[0]) / dx * w as f64) as usize, ((max[1] - y) / dy * h as f64) as usize);
        if x >= min[0] && y <= max[1] && z.is_finite() {
            let c = &mut cells[cy.min(h - 1) * w + cx.min(w - 1)];
            *c = if c.is_nan() { z } else { c.max(z) };
        }
    }
    let Some((lo, hi)) = plot::percentiles(&cells, 0.01, 0.99) else {
        return doc
            .note("its header's facts are shown: no point falls inside the bounds its header states")
            .body(Body::None);
    };
    let span = if hi > lo { hi - lo } else { 1.0 };
    let px: Vec<u8> = cells
        .iter()
        .flat_map(|z| if z.is_finite() { plot::terrain((z - lo) / span) } else { [236, 239, 241] })
        .collect();
    let frame = plot::Frame {
        title: format!("Seen from above, coloured by height ({} low … {} high)", num(lo), num(hi)),
        x_label: "x".into(),
        y_label: "y".into(),
        x: (min[0], max[0]),
        y: (max[1], min[1]),
        fill: false,
    };
    let mut doc = doc;
    if step > 1 {
        doc = doc.note(format!("the picture is made from every {step}. of {n} points"));
    }
    match frame.body(w, h, px, 3) {
        Some(body) => doc.body(body),
        None => doc.body(Body::None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sci::lab;

    // Well-known places: (longitude, latitude).
    const PARIS: P = (2.2945, 48.8584);
    const LONDON: P = (-0.1276, 51.5072);
    const BERLIN: P = (13.405, 52.52);

    fn be(v: u32) -> [u8; 4] {
        v.to_be_bytes()
    }

    /// A shapefile of `kind` holding `records` (each a record's content).
    fn shapefile(kind: i32, records: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        for (i, r) in records.iter().enumerate() {
            body.extend(be(i as u32 + 1));
            body.extend(be(r.len() as u32 / 2));
            body.extend(r);
        }
        let mut f = Vec::new();
        f.extend(be(9994));
        f.extend([0u8; 20]);
        f.extend(be((100 + body.len() as u32) / 2));
        f.extend(1000i32.to_le_bytes());
        f.extend(kind.to_le_bytes());
        f.extend([0u8; 64]);
        f.extend(body);
        f
    }

    fn xy(p: P) -> Vec<u8> {
        [p.0.to_le_bytes(), p.1.to_le_bytes()].concat()
    }

    fn shp_point(p: P) -> Vec<u8> {
        [1i32.to_le_bytes().to_vec(), xy(p)].concat()
    }

    /// A polyline (3) or polygon (5) record of `parts`.
    fn shp_parts(kind: i32, parts: &[&[P]]) -> Vec<u8> {
        let mut r = kind.to_le_bytes().to_vec();
        r.extend([0u8; 32]);
        r.extend((parts.len() as i32).to_le_bytes());
        r.extend((parts.iter().map(|p| p.len()).sum::<usize>() as i32).to_le_bytes());
        let mut start = 0i32;
        for p in parts {
            r.extend(start.to_le_bytes());
            start += p.len() as i32;
        }
        for p in parts.iter().flat_map(|p| p.iter()) {
            r.extend(xy(*p));
        }
        r
    }

    /// A dBase table of one text field `NAME` (width 12).
    fn dbf_names(names: &[&str]) -> Vec<u8> {
        let mut f = vec![3u8, 124, 1, 1];
        f.extend((names.len() as u32).to_le_bytes());
        f.extend(65u16.to_le_bytes());
        f.extend(13u16.to_le_bytes());
        f.extend([0u8; 20]);
        let mut field = b"NAME\0\0\0\0\0\0\0C".to_vec();
        field.extend([0, 0, 0, 0, 12, 0]);
        field.resize(32, 0);
        f.extend(field);
        f.push(0x0d);
        for n in names {
            f.extend(format!(" {n:<12}").bytes());
        }
        f
    }

    #[test]
    fn a_point_shapefile_draws_its_points_named_by_its_table() {
        let f = crate::scratch::file("cities.shp", shapefile(1, &[shp_point(PARIS), shp_point(LONDON), vec![0; 4]]));
        std::fs::write(f.with_file_name("cities.dbf"), dbf_names(&["Paris", "London", ""])).unwrap();
        std::fs::write(f.with_file_name("cities.prj"), "GEOGCS[\"GCS_WGS_1984\",DATUM[\"D_WGS_1984\"]]").unwrap();
        let doc = lab::open_at(&f);
        assert_eq!(doc.format, "shp");
        assert_eq!(doc.summary, "Shapefile · 3 point records");
        assert_eq!(lab::meta(&doc, "records"), "3");
        assert_eq!(lab::meta(&doc, "null shapes"), "1");
        assert_eq!(lab::meta(&doc, "points"), "2");
        assert_eq!(lab::meta(&doc, "attributes"), "NAME (C12)");
        assert_eq!(lab::meta(&doc, "coordinate system"), "GCS_WGS_1984");
        let svg = lab::svg(&doc);
        assert_eq!(svg.matches("r=\"4\"").count(), 2);
        assert!(svg.contains(">Paris<") && svg.contains(">London<"));
    }

    #[test]
    fn polygons_and_polylines_draw_their_parts() {
        let ring: &[P] = &[(2.0, 48.0), (3.0, 48.0), (3.0, 49.0), (2.0, 49.0), (2.0, 48.0)];
        let hole: &[P] = &[(2.4, 48.4), (2.4, 48.6), (2.6, 48.6), (2.4, 48.4)];
        let doc = lab::open("areas.shp", shapefile(5, &[shp_parts(5, &[ring, hole]), shp_parts(5, &[ring])]));
        assert_eq!(lab::meta(&doc, "areas"), "2");
        assert_eq!(lab::svg(&doc).matches("fill-rule=\"evenodd\"").count(), 2);
        let doc = lab::open("roads.shp", shapefile(3, &[shp_parts(3, &[&[PARIS, LONDON], &[LONDON, BERLIN]])]));
        assert_eq!(lab::meta(&doc, "lines"), "2");
        assert_eq!(lab::svg(&doc).matches("<path fill=\"none\"").count(), 2);
        // A projected system says so, and is drawn in its own units.
        let f = crate::scratch::file(
            "utm.shp",
            shapefile(3, &[shp_parts(3, &[&[(448_000.0, 5_411_000.0), (449_500.0, 5_412_000.0)]])]),
        );
        std::fs::write(f.with_file_name("utm.prj"), "PROJCS[\"WGS_1984_UTM_Zone_31N\",GEOGCS[\"GCS_WGS_1984\"]]")
            .unwrap();
        let doc = lab::open_at(&f);
        assert!(lab::meta(&doc, "coordinates").starts_with("projected"));
        assert_eq!(lab::meta(&doc, "coordinate system"), "WGS_1984_UTM_Zone_31N");
    }

    #[test]
    fn an_index_says_what_it_is_and_a_broken_shapefile_holds() {
        let shp = shapefile(1, &[shp_point(PARIS), shp_point(LONDON)]);
        let mut shx = shp[..100].to_vec();
        shx.extend([be(50), be(10), be(64), be(10)].concat());
        let doc = lab::open("cities.shx", &shx);
        assert_eq!(lab::meta(&doc, "records"), "2");
        assert!(doc.notes[0].contains("index"));
        // Cut anywhere, with counts that lie: never a panic.
        for cut in [0, 50, 100, 104, 113, shp.len() - 1] {
            let _ = lab::open("cut.shp", &shp[..cut.max(4)]);
        }
        let mut lie = shapefile(5, &[shp_parts(5, &[&[PARIS, LONDON, BERLIN]])]);
        lie[144..148].copy_from_slice(&i32::MAX.to_le_bytes());
        lie[148..152].copy_from_slice(&(-5i32).to_le_bytes());
        let doc = lab::open("lie.shp", &lie);
        assert_eq!(lab::meta(&doc, "records"), "1");
    }

    /// A FIT definition message of `local` for `global`: fields
    /// `(number, size, base type)`.
    fn fit_def(local: u8, global: u16, fields: &[(u8, u8, u8)]) -> Vec<u8> {
        let mut m = vec![0x40 | local, 0, 0];
        m.extend(global.to_le_bytes());
        m.push(fields.len() as u8);
        for f in fields {
            m.extend([f.0, f.1, f.2]);
        }
        m
    }

    fn fit_wrap(data: &[u8]) -> Vec<u8> {
        let mut f = vec![14, 0x20, 0, 0];
        f.extend((data.len() as u32).to_le_bytes());
        f.extend(b".FIT\0\0");
        f.extend(data);
        f.extend([0, 0]);
        f
    }

    fn semicircles(deg: f64) -> [u8; 4] {
        ((deg * 2_147_483_648.0 / 180.0).round() as i32).to_le_bytes()
    }

    fn fit_sample() -> Vec<u8> {
        let mut d = Vec::new();
        // file_id: type 4 (activity), maker 1, created.
        d.extend(fit_def(0, 0, &[(0, 1, 0), (1, 2, 0x84), (4, 4, 0x86)]));
        d.push(0);
        d.push(4);
        d.extend(1u16.to_le_bytes());
        d.extend(1_000_000_000u32.to_le_bytes());
        // record: time, lat, lon, altitude, heart rate.
        d.extend(fit_def(1, 20, &[(253, 4, 0x86), (0, 4, 0x85), (1, 4, 0x85), (2, 2, 0x84), (3, 1, 2)]));
        for (i, (lat, alt, hr)) in
            [(48.8584, 35.0, 120u8), (48.8684, 36.0, 130), (48.8784, 85.0, 140)].into_iter().enumerate()
        {
            d.push(1);
            d.extend((1_000_000_000u32 + i as u32 * 600).to_le_bytes());
            d.extend(semicircles(lat));
            d.extend(semicircles(2.2945));
            d.extend((((alt + 500.0) * 5.0) as u16).to_le_bytes());
            d.push(hr);
        }
        // A record with no position: its fields say "invalid".
        d.push(1);
        d.extend(1_000_001_800u32.to_le_bytes());
        d.extend([0xff, 0xff, 0xff, 0x7f, 0xff, 0xff, 0xff, 0x7f, 0xff, 0xff, 0xff]);
        // session: sport 2 (cycling), distance 2224 m, calories 150.
        d.extend(fit_def(2, 18, &[(5, 1, 0), (9, 4, 0x86), (11, 2, 0x84)]));
        d.push(2);
        d.push(2);
        d.extend(222_400u32.to_le_bytes());
        d.extend(150u16.to_le_bytes());
        fit_wrap(&d)
    }

    #[test]
    fn a_fit_activity_draws_its_track_and_adds_it_up() {
        // Garmin FIT by content: FITS owns no claim on a `.fit` like this.
        assert_eq!(lab::id("ride.bin", fit_sample()), "fit");
        let doc = lab::open("ride.fit", fit_sample());
        assert_eq!(doc.summary, "Garmin FIT activity · 3 positions");
        for (k, v) in [
            ("file type", "activity"),
            ("manufacturer", "Garmin"),
            ("created", "2021-09-08 01:46:40 UTC"),
            ("sport", "cycling"),
            ("recorded distance", "2.22 km"),
            ("calories", "150 kcal"),
            ("heart rate", "130 bpm average, 140 bpm highest"),
            ("track points", "3"),
            ("length", "2.22 km"),
            ("climb", "50 m up, 0 m down"),
            ("duration", "20:00"),
            ("messages", "6"),
        ] {
            assert_eq!(lab::meta(&doc, k), v, "{k}");
        }
        let svg = lab::svg(&doc);
        assert_eq!(svg.matches("<path fill=\"none\"").count(), 1);
        assert!(svg.contains("fill=\"#2e7d32\""), "a start mark");
    }

    #[test]
    fn a_fit_with_no_position_lists_its_messages_and_garbage_holds() {
        let mut d = fit_def(0, 0, &[(0, 1, 0)]);
        d.extend([0, 2]);
        // A compressed-timestamp data message of local type 0.
        d.extend([0x85, 2]);
        let doc = lab::open("settings.fit", fit_wrap(&d));
        let (columns, rows, _) = lab::table(&doc);
        assert_eq!(columns, ["message", "count"]);
        assert_eq!(rows, [["file_id", "2"]]);
        assert_eq!(lab::meta(&doc, "file type"), "settings");
        let whole = fit_sample();
        for cut in [12, 14, 15, 20, 40, whole.len() - 3] {
            let _ = lab::open("cut.fit", &whole[..cut]);
        }
        let mut noise = whole.clone();
        for b in noise[14..].iter_mut().step_by(3) {
            *b = b.wrapping_mul(31).wrapping_add(7);
        }
        let _ = lab::open("noise.fit", &noise);
    }

    fn wkb_point(p: P) -> Vec<u8> {
        [vec![1u8], 1u32.to_le_bytes().to_vec(), xy(p)].concat()
    }

    fn wkb_polygon(ring: &[P]) -> Vec<u8> {
        let mut g = vec![1u8];
        g.extend(3u32.to_le_bytes());
        g.extend(1u32.to_le_bytes());
        g.extend((ring.len() as u32).to_le_bytes());
        ring.iter().for_each(|p| g.extend(xy(*p)));
        g
    }

    #[test]
    fn wkb_draws_binary_and_hex_and_knows_its_srid() {
        let ring = [(2.0, 48.0), (3.0, 48.0), (3.0, 49.0), (2.0, 48.0)];
        // A collection of a point and a polygon, then a big-endian line with Z.
        let mut all = vec![1u8];
        all.extend(7u32.to_le_bytes());
        all.extend(2u32.to_le_bytes());
        all.extend(wkb_point(PARIS));
        all.extend(wkb_polygon(&ring));
        all.push(0);
        all.extend(1002u32.to_be_bytes());
        all.extend(2u32.to_be_bytes());
        for p in [LONDON, BERLIN] {
            all.extend([p.0.to_be_bytes(), p.1.to_be_bytes(), 10f64.to_be_bytes()].concat());
        }
        let doc = lab::open("shapes.wkb", &all);
        assert_eq!(doc.format, "wkb");
        assert_eq!(lab::meta(&doc, "geometries"), "2");
        assert_eq!(lab::meta(&doc, "kinds"), "collection 1, line 1, point 1, polygon 1");
        assert_eq!(lab::meta(&doc, "dimensions"), "XYZ");
        let svg = lab::svg(&doc);
        assert_eq!(
            (
                svg.matches("evenodd").count(),
                svg.matches("<path fill=\"none\"").count(),
                svg.matches("r=\"4\"").count()
            ),
            (1, 1, 1)
        );
        // Named by its content alone.
        assert_eq!(lab::id("shapes", &all), "wkb");
        // PostGIS hex with an SRID: a projected one is drawn in its units.
        let mut ewkb = vec![1u8];
        ewkb.extend(0x2000_0001u32.to_le_bytes());
        ewkb.extend(3857u32.to_le_bytes());
        ewkb.extend(xy((255_422.0, 6_250_868.0)));
        let hex: String = ewkb.iter().map(|b| format!("{b:02X}")).collect();
        assert_eq!(lab::id("export.txt", &hex), "wkb");
        let doc = lab::open("point.wkb", format!("{hex}\n"));
        assert_eq!(lab::meta(&doc, "SRID"), "3857");
        assert_eq!(lab::meta(&doc, "encoding"), "hexadecimal text");
        assert!(lab::meta(&doc, "coordinates").starts_with("projected"));
    }

    #[test]
    fn wkb_that_lies_or_ends_early_holds() {
        let ring = [(2.0, 48.0), (3.0, 48.0), (3.0, 49.0), (2.0, 48.0)];
        let whole = wkb_polygon(&ring);
        for cut in [1, 5, 9, 13, 30, whole.len() - 1] {
            let (_, n, _) = wkb_read(&whole[..cut]);
            assert_eq!(n, 0, "{cut}");
        }
        // A count of four thousand million points in a few bytes.
        let mut lie = whole.clone();
        lie[9..13].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(wkb_read(&lie).1, 0);
        // Collections nested without end.
        let mut deep = Vec::new();
        for _ in 0..40 {
            deep.push(1u8);
            deep.extend(7u32.to_le_bytes());
            deep.extend(1u32.to_le_bytes());
        }
        assert_eq!(wkb_read(&deep).1, 0);
        // Bytes that only start like WKB are not named WKB.
        assert_ne!(lab::id("x", [&whole[..], b"tail"].concat()), "wkb");
        assert_ne!(lab::id("x", [1u8, 1, 0, 0, 0, 9, 9]), "wkb");
        let doc = lab::open("tail.wkb", [&whole[..], b"tail"].concat());
        assert!(doc.notes.iter().any(|n| n.contains("4 bytes after")), "{:?}", doc.notes);
    }

    fn varint(mut v: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return out;
            }
            out.push(b | 0x80);
        }
    }

    fn zz(v: i64) -> u64 {
        ((v << 1) ^ (v >> 63)) as u64
    }

    fn field(n: u64, payload: &[u8]) -> Vec<u8> {
        [varint(n << 3 | 2), varint(payload.len() as u64), payload.to_vec()].concat()
    }

    fn int(n: u64, v: u64) -> Vec<u8> {
        [varint(n << 3), varint(v)].concat()
    }

    fn pbf_blob_of(kind: &str, data: &[u8], zlib: bool) -> Vec<u8> {
        use std::io::Write as _;
        let blob = if zlib {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            z.write_all(data).unwrap();
            [int(2, data.len() as u64), field(3, &z.finish().unwrap())].concat()
        } else {
            field(1, data)
        };
        let head = [field(1, kind.as_bytes()), int(3, blob.len() as u64)].concat();
        [be(head.len() as u32).to_vec(), head, blob].concat()
    }

    fn pbf_sample() -> Vec<u8> {
        let nano = |deg: f64| (deg * 1e9).round() as i64;
        let bbox =
            [int(1, zz(nano(-0.2))), int(2, zz(nano(13.5))), int(3, zz(nano(52.6))), int(4, zz(nano(48.8)))].concat();
        let header = [
            field(1, &bbox),
            field(4, b"OsmSchema-V0.6"),
            field(4, b"DenseNodes"),
            field(16, b"osmium/1.16"),
            int(32, 1_700_000_000),
        ]
        .concat();
        // Three dense nodes (ids 10, 11, 12), the first a named city.
        let strings: Vec<u8> = [&b""[..], b"place", b"city", b"name", b"Paris", b"highway", b"primary"]
            .iter()
            .flat_map(|s| field(1, s))
            .collect();
        let unit = |deg: f64| (deg * 1e7).round() as i64;
        let places = [PARIS, LONDON, BERLIN];
        let delta = |get: &dyn Fn(P) -> i64| -> Vec<u8> {
            let mut last = 0;
            places
                .iter()
                .flat_map(|p| {
                    let v = get(*p);
                    let d = v - last;
                    last = v;
                    varint(zz(d))
                })
                .collect()
        };
        let ids: Vec<u8> = [10u64, 1, 1].iter().flat_map(|d| varint(zz(*d as i64))).collect();
        let tags: Vec<u8> = [1u64, 2, 3, 4, 0, 0, 0].iter().flat_map(|v| varint(*v)).collect();
        let dense =
            [field(1, &ids), field(8, &delta(&|p| unit(p.1))), field(9, &delta(&|p| unit(p.0))), field(10, &tags)]
                .concat();
        // One way through all three, and a relation.
        let refs: Vec<u8> = [10i64, 1, 1].iter().flat_map(|d| varint(zz(*d))).collect();
        let way = [int(1, 500), field(8, &refs)].concat();
        let groups =
            [field(2, &field(2, &dense)), field(2, &field(3, &way)), field(2, &field(4, &int(1, 900)))].concat();
        let block = [field(1, &strings), groups].concat();
        [pbf_blob_of("OSMHeader", &header, true), pbf_blob_of("OSMData", &block, true)].concat()
    }

    #[test]
    fn an_osm_pbf_says_its_header_and_draws_its_ways() {
        let doc = lab::open("extract.osm.pbf", pbf_sample());
        assert_eq!(doc.format, "osmpbf");
        for (k, v) in [
            ("written by", "osmium/1.16"),
            ("required features", "OsmSchema-V0.6, DenseNodes"),
            ("data as of", "2023-11-14 22:13:20 UTC"),
            ("data blocks", "1"),
            ("nodes", "3"),
            ("ways", "1"),
            ("relations", "1"),
            ("declared bounds", "48.80000° N, 0.20000° W … 52.60000° N, 13.50000° E"),
        ] {
            assert_eq!(lab::meta(&doc, k), v, "{k}");
        }
        let svg = lab::svg(&doc);
        assert_eq!(svg.matches("<path fill=\"none\"").count(), 1, "the way");
        assert!(svg.contains(">Paris<"), "the named city");
        assert_eq!(lab::id("extract", pbf_sample()), "osmpbf");
    }

    #[test]
    fn a_pbf_of_nodes_alone_or_broken_holds() {
        let whole = pbf_sample();
        for cut in [3, 9, 20, 60, whole.len() - 5] {
            let _ = lab::open("cut.pbf", &whole[..cut]);
        }
        // A block packed in a way this reader does not inflate.
        let other = [int(2, 10), field(7, b"zstd bytes")].concat();
        let head = [field(1, b"OSMData"), int(3, other.len() as u64)].concat();
        let doc = lab::open("zstd.pbf", [&whole[..], &be(head.len() as u32), &head, &other].concat());
        assert_eq!(lab::meta(&doc, "data blocks"), "2");
        assert!(doc.notes.iter().any(|n| n.contains("Zstandard")), "{:?}", doc.notes);
        // Varints that never end, lengths past the end.
        let noise = pbf_blob_of("OSMData", &[0xff; 64], false);
        let _ = lab::open("noise.pbf", [&whole[..], &noise].concat());
    }

    fn pmtiles_sample(metadata: &[u8]) -> Vec<u8> {
        let mut h = b"PMTiles\x03".to_vec();
        for v in [127u64, 0, 127, metadata.len() as u64, 0, 0, 500, 4096, 85, 80, 70] {
            h.extend(v.to_le_bytes());
        }
        h.extend([1, 2, 2, 1, 0, 14]);
        for deg in [-0.5, 51.3, 0.3, 51.7] {
            h.extend(((deg * 1e7) as i32).to_le_bytes());
        }
        h.push(10);
        for deg in [-0.1276, 51.5072] {
            h.extend(((deg * 1e7_f64).round() as i32).to_le_bytes());
        }
        assert_eq!(h.len(), 127);
        h.extend(metadata);
        h
    }

    #[test]
    fn a_pmtiles_archive_says_its_header_and_lists_its_layers() {
        use std::io::Write as _;
        let json = br#"{"name":"City","vector_layers":[{"id":"roads","minzoom":0,"maxzoom":14,"fields":{"kind":"String","ref":"String"}},{"id":"water"}]}"#;
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(json).unwrap();
        let doc = lab::open("city.pmtiles", pmtiles_sample(&z.finish().unwrap()));
        for (k, v) in [
            ("tiles", "vector tiles (MVT)"),
            ("zoom levels", "0 … 14"),
            ("bounds", "51.30000° N, 0.50000° W … 51.70000° N, 0.30000° E"),
            ("centre", "51.50720° N, 0.12760° W at zoom 10"),
            ("addressed tiles", "85"),
            ("tile data", "4.0 KB"),
            ("tile compression", "gzip"),
            ("archive name", "City"),
        ] {
            assert_eq!(lab::meta(&doc, k), v, "{k}");
        }
        let (_, rows, _) = lab::table(&doc);
        assert_eq!(rows[0], ["roads", "0", "14", "kind, ref", ""]);
        assert_eq!(rows[1][0], "water");
        // No metadata, a cut header, another version: facts or a reason.
        let bare = lab::open("bare.pmtiles", pmtiles_sample(b""));
        assert!(matches!(bare.body, Body::None) && bare.notes[0].contains("header"));
        assert_eq!(lab::id("x", pmtiles_sample(b"")), "pmtiles");
        let _ = lab::open("cut.pmtiles", &pmtiles_sample(b"")[..60]);
    }

    /// A LAS 1.2 file of `points` (x, y, z in metres), format 0.
    fn las_sample(points: &[(f64, f64, f64)], format: u8) -> Vec<u8> {
        let mut h = b"LASF".to_vec();
        h.resize(24, 0);
        h.extend([1, 2]);
        let pad = |h: &mut Vec<u8>, s: &str| {
            let mut t = s.as_bytes().to_vec();
            t.resize(32, 0);
            h.extend(t);
        };
        pad(&mut h, "survey");
        pad(&mut h, "generic writer");
        h.extend(40u16.to_le_bytes());
        h.extend(2024u16.to_le_bytes());
        h.extend(227u16.to_le_bytes());
        h.extend((227u32 + 54 + 16).to_le_bytes());
        h.extend(1u32.to_le_bytes());
        h.push(format);
        h.extend(20u16.to_le_bytes());
        h.extend((points.len() as u32).to_le_bytes());
        h.extend([0u8; 20]);
        for v in [0.01, 0.01, 0.01, 0.0, 0.0, 0.0] {
            h.extend(f64::to_le_bytes(v));
        }
        let range = |get: fn(&(f64, f64, f64)) -> f64| {
            let all = points.iter().map(get);
            [all.clone().fold(f64::MIN, f64::max), all.fold(f64::MAX, f64::min)]
        };
        for v in [range(|p| p.0), range(|p| p.1), range(|p| p.2)].concat() {
            h.extend(v.to_le_bytes());
        }
        assert_eq!(h.len(), 227);
        // One variable record: GeoTIFF keys naming EPSG:32631.
        h.extend([0, 0]);
        let mut user = b"LASF_Projection".to_vec();
        user.resize(16, 0);
        h.extend(user);
        h.extend(34735u16.to_le_bytes());
        h.extend(16u16.to_le_bytes());
        h.extend([0u8; 32]);
        for v in [1u16, 1, 0, 1, 3072, 0, 1, 32631] {
            h.extend(v.to_le_bytes());
        }
        for p in points {
            for v in [p.0, p.1, p.2] {
                h.extend(((v * 100.0).round() as i32).to_le_bytes());
            }
            h.extend([0u8; 8]);
        }
        h
    }

    #[test]
    fn a_las_cloud_says_its_header_and_is_drawn_from_above() {
        let points: Vec<(f64, f64, f64)> = (0..4000)
            .map(|i| (f64::from(i % 80), f64::from(i / 80), f64::from(i % 80) * 0.5 + f64::from(i / 80) * 0.2))
            .collect();
        let doc = lab::open("cloud.las", las_sample(&points, 0));
        assert_eq!(doc.format, "las");
        for (k, v) in [
            ("version", "1.2"),
            ("points", "4000"),
            ("point format", "0 (position, intensity, return, class), 20 bytes each"),
            ("system", "survey"),
            ("software", "generic writer"),
            ("created", "day 40 of 2024"),
            ("x", "0 … 79"),
            ("y", "0 … 49"),
            ("z", "0 … 49.3"),
            ("coordinate system", "EPSG:32631"),
        ] {
            assert_eq!(lab::meta(&doc, k), v, "{k}");
        }
        let svg = lab::svg(&doc);
        assert!(svg.contains("Seen from above") && svg.contains("href=\"data:image/png"));
        // A well log named `.las` is not this; a cloud under any name is.
        assert_eq!(lab::id("cloud.bin", las_sample(&points, 0)), "las");
    }

    #[test]
    fn a_laz_says_it_is_compressed_and_a_broken_las_holds() {
        let doc = lab::open("cloud.laz", las_sample(&[(1.0, 2.0, 3.0)], 0x80 | 1));
        assert_eq!(lab::meta(&doc, "compression"), "LASzip (LAZ)");
        assert!(matches!(doc.body, Body::None) && doc.notes[0].contains("compressed"));
        let whole = las_sample(&[(1.0, 2.0, 3.0), (4.0, 5.0, 6.0)], 0);
        for cut in [4, 100, 226, 227, 240, 290, whole.len() - 1] {
            let _ = lab::open("cut.las", &whole[..cut]);
        }
        // A point count and offsets that lie.
        let mut lie = whole.clone();
        lie[107..111].copy_from_slice(&u32::MAX.to_le_bytes());
        lie[96..100].copy_from_slice(&u32::MAX.to_le_bytes());
        lie[100..104].copy_from_slice(&u32::MAX.to_le_bytes());
        let _ = lab::open("lie.las", &lie);
        let mut nan = whole;
        nan[179..187].copy_from_slice(&f64::NAN.to_le_bytes());
        let _ = lab::open("nan.las", &nan);
    }
}
