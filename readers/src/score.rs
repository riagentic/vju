//! Scores and music or video projects: their real facts (title,
//! composer, parts or tracks, tempo), read from the file itself. Each
//! parser is a pure function over the file's bytes; nothing is played.

use crate::mxml::{self, Ev};
use crate::playlist::{El, View, clock, finish, load, root, text_of, tree, words};
use crate::probe::{be, cut, latin, le};
use crate::schema::{Body, Card, Doc};
use crate::sig::Hit;
use crate::util;
use std::path::Path;

// ── detection ───────────────────────────────────────────────────────────

/// By signature: an FL Studio project, a Guitar Pro 3–5 tab, a Power Tab.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(b"FLhd") && cut(head, 10, 4).is_some() {
        return Some(("flp", "FL Studio header"));
    }
    if head.starts_with(b"ptab") {
        return Some(("ptb", "Power Tab header"));
    }
    // A length byte, then the version in thirty bytes.
    let gp = head.get(1..25)?;
    (gp.starts_with(b"FICHIER GUITAR PRO v") && matches!(gp[20], b'3'..=b'5'))
        .then_some(("guitarpro", "Guitar Pro version line"))
}

/// A closer look at what the core named `id`: an XML score or project by
/// its root, a gzipped one by the root inside, an Audacity project in a
/// SQLite file, an OpenShot project in JSON, a compressed MusicXML the
/// core took for a book.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    let cut64 = &head[..head.len().min(64 << 10)];
    match id {
        "xml" => xml(&String::from_utf8_lossy(cut64)),
        "gzip" => {
            // The first bytes of what is inside: enough for its root tag.
            use std::io::Read as _;
            let mut inside = Vec::new();
            _ = flate2::read::GzDecoder::new(head).take(2048).read_to_end(&mut inside);
            match root(&String::from_utf8_lossy(&inside))?.0.as_str() {
                "ableton" => Some(("als", "a gzipped Ableton Live set")),
                "rosegarden-data" => Some(("rg", "a gzipped Rosegarden composition")),
                "premieredata" => Some(("prproj", "a gzipped Premiere project")),
                _ => None,
            }
        }
        "sqlite" => (head.get(68..72) == Some(b"AUDY")).then_some(("aup3", "SQLite application id AUDY")),
        "json" => {
            let t = String::from_utf8_lossy(cut64);
            (t.contains("\"clips\"") && t.contains("\"layers\"") && t.contains("\"fps\""))
                .then_some(("osp", "an OpenShot project's keys"))
        }
        // The core names every ZIP with a `META-INF/container.xml` a book.
        "epub" => {
            let has = |needle: &[u8]| head.windows(needle.len()).any(|w| w == needle);
            (!has(b"application/epub+zip") && !has(b"OEBPS/") && (has(b"vnd.recordare.musicxml") || has(b".musicxml")))
                .then_some(("mxl", "a compressed MusicXML package"))
        }
        _ => None,
    }
}

/// An XML score or project, by its first tag.
fn xml(text: &str) -> Option<Hit> {
    let (name, raw) = root(text)?;
    Some(match name.as_str() {
        "score-partwise" | "score-timewise" => ("musicxml", "a MusicXML score element"),
        "musescore" => ("mscx", "a MuseScore element"),
        "audacityproject" => ("aup", "an Audacity project element"),
        "project" if raw.contains("audacity") => ("aup", "an Audacity project element"),
        "lmms-project" | "multimedia-project" => ("mmp", "an LMMS project element"),
        "song" if text.contains("<instrumentList") => ("h2song", "a Hydrogen song element"),
        "mlt" => ("mlt", "an MLT element"),
        "fcpxml" => ("fcpxml", "a Final Cut Pro XML element"),
        "session" if text.contains("<Routes") || raw.contains("sample-rate") => ("ardour", "an Ardour session element"),
        "reaper_project" => ("rpp", "a REAPER project line"),
        _ => return None,
    })
}

/// A ZIP the core could not name: a Guitar Pro 7 tab, a MuseScore
/// score, a Finale document, a compressed MusicXML.
pub fn zip(names: &[&str], mimetype: &[u8]) -> Option<Hit> {
    let any = |test: &dyn Fn(&str) -> bool| names.iter().any(|n| test(n));
    if any(&|n| n == "Content/score.gpif") {
        Some(("gp", "its score.gpif member"))
    } else if any(&|n| n.ends_with(".mscx")) {
        Some(("mscz", "its .mscx member"))
    } else if any(&|n| n == "NotationMetadata.xml") && any(&|n| n == "score.dat") {
        Some(("musx", "its score.dat and metadata members"))
    } else if mimetype.starts_with(b"application/vnd.recordare.musicxml") {
        Some(("mxl", "its mimetype member"))
    } else {
        None
    }
}

/// A timecode as an edit list writes it: `01:00:00:00`, `;` before a
/// dropped frame.
fn timecode(t: &str) -> bool {
    t.len() >= 11 && t.contains(':') && t.chars().all(|c| c.is_ascii_digit() || matches!(c, ':' | ';' | '.'))
}

/// An edit list's event line: its number, then reel, track and
/// transition, then four timecodes.
fn edl_event(line: &str) -> Option<Vec<&str>> {
    let w: Vec<&str> = line.split_whitespace().collect();
    let digits = w.first()?.chars().all(|c| c.is_ascii_digit());
    (digits && w.len() >= 7 && w[w.len() - 4..].iter().all(|t| timecode(t))).then_some(w)
}

/// A text with no core lead: an XML project with no declaration, a
/// REAPER project, a NoteWorthy score, an edit decision list.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    if text.starts_with('<') {
        return xml(text).map(|hit| (hit, false));
    }
    if text.starts_with("!NoteWorthyComposer") {
        return Some((("nwctxt", "its NoteWorthyComposer line"), false));
    }
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(12);
    let titled = lines.next().is_some_and(|l| l.starts_with("TITLE:"));
    if titled && lines.any(|l| l.starts_with("FCM:") || edl_event(l).is_some()) {
        return Some((("edl", "its TITLE line and its events"), false));
    }
    None
}

// ── reading ─────────────────────────────────────────────────────────────

/// Read a score or a project: `None` when `id` is neither.
pub fn read(path: &Path, id: &str) -> Option<Result<Doc, String>> {
    if id == "aup3" {
        // A database of sound: only its header is read.
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        return Some(crate::detect::read_head(path, 100).map(|head| finish(path, id, size, aup3(&head))));
    }
    if !IDS.contains(&id) {
        return None;
    }
    Some(load(path).and_then(|(bytes, size, cut)| {
        let mut view = parse(id, &bytes).unwrap_or_else(|| Err("not a score".into()))?;
        view.notes.extend(cut);
        Ok(finish(path, id, size, view))
    }))
}

/// The formats [`parse`] reads.
const IDS: [&str; 23] = [
    "musicxml",
    "mscx",
    "aup",
    "mmp",
    "h2song",
    "mlt",
    "fcpxml",
    "ardour",
    "rpp",
    "edl",
    "nwctxt",
    "osp",
    "als",
    "prproj",
    "rg",
    "mmpz",
    "mxl",
    "mscz",
    "gp",
    "musx",
    "flp",
    "guitarpro",
    "ptb",
];

/// What the file `bytes` of format `id` holds: `None` when the format
/// is not this module's.
fn parse(id: &str, bytes: &[u8]) -> Option<Result<View, String>> {
    let xml = |f: fn(&El) -> View| Ok(f(&tree(&text_of(bytes))));
    let gz = || crate::zip::gunzip(bytes).map(|b| text_of(&b));
    Some(match id {
        "musicxml" => xml(musicxml),
        "mscx" => xml(mscx),
        "aup" => xml(aup),
        "mmp" => xml(mmp),
        "h2song" => xml(h2song),
        "mlt" => xml(mlt),
        "fcpxml" => xml(fcpxml),
        "ardour" => xml(ardour),
        "rpp" => Ok(rpp(&text_of(bytes))),
        "edl" => Ok(edl(&text_of(bytes))),
        "nwctxt" => Ok(nwctxt(&text_of(bytes))),
        "osp" => Ok(osp(&text_of(bytes))),
        "als" => gz().map(|t| als(&t)),
        "prproj" => gz().map(|t| prproj(&t)),
        "rg" => gz().map(|t| rg(&tree(&t))),
        // Qt's qCompress: the length, then a zlib stream.
        "mmpz" => util::expand(flate2::read::ZlibDecoder::new(bytes.get(4..).unwrap_or(&[])), "zlib")
            .map(|b| mmp(&tree(&text_of(&b)))),
        "mxl" => mxl(bytes),
        "mscz" => mscz(bytes),
        "gp" => member(bytes, "Content/score.gpif").map(|t| gpif(&tree(&t))),
        "musx" => member(bytes, "NotationMetadata.xml").map(|t| musx(&tree(&t))),
        "flp" => Ok(flp(bytes)),
        "guitarpro" => Ok(guitarpro(bytes)),
        "ptb" => Ok(ptb(bytes)),
        _ => return None,
    })
}

/// A ZIP member's text.
fn member(zip: &[u8], name: &str) -> Result<String, String> {
    crate::zip::zip_read(zip, name).map(|b| text_of(&b))
}

/// `Title — Composer` from the meta lines `title` and `by`, whichever
/// are known, for the summary line.
fn headline(view: &mut View, title: &str, by: &str) {
    let line = [view.get(title), view.get(by)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" — ");
    view.facts.push(line);
}

/// The meta line `key` as a summary fact.
fn fact(view: &mut View, key: &str) {
    let v = view.get(key).to_string();
    view.facts.push(v);
}

/// A count as a summary fact and a meta line.
fn count(view: &mut View, n: usize, one: &str, many: &str) {
    view.facts.push(util::counted(n, one, many));
    view.meta(many, n.to_string());
}

/// Rows numbered from one.
fn numbered(rows: impl IntoIterator<Item = Vec<String>>) -> Vec<Vec<String>> {
    rows.into_iter()
        .enumerate()
        .map(|(i, mut r)| {
            r.insert(0, (i + 1).to_string());
            r
        })
        .collect()
}

/// A tempo as it is said: `120 BPM`, `92.5 BPM`.
fn bpm(v: f64) -> String {
    if v > 0.0 && v.is_finite() { format!("{} BPM", (v * 100.0).round() / 100.0) } else { String::new() }
}

/// The body as one card of the facts read: for a format whose header
/// says who and what, and no more.
fn card(view: &mut View, kind: &str, title: &str) {
    let lines = view.meta.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    view.body = Body::Cards { cards: vec![Card { kind: kind.into(), title: title.into(), lines }] };
}

// ── scores ──────────────────────────────────────────────────────────────

/// A key signature's name from its count of sharps (flats below zero).
fn key_name(fifths: &str, mode: &str) -> String {
    const MAJOR: [&str; 15] = ["C♭", "G♭", "D♭", "A♭", "E♭", "B♭", "F", "C", "G", "D", "A", "E", "B", "F♯", "C♯"];
    const MINOR: [&str; 15] = ["A♭", "E♭", "B♭", "F", "C", "G", "D", "A", "E", "B", "F♯", "C♯", "G♯", "D♯", "A♯"];
    let Some(i) = fifths.parse::<i32>().ok().and_then(|f| usize::try_from(f.checked_add(7)?).ok()).filter(|i| *i < 15)
    else {
        return String::new();
    };
    if mode == "minor" { format!("{} minor", MINOR[i]) } else { format!("{} major", MAJOR[i]) }
}

/// MusicXML: the work, its makers, each part with its instrument and
/// its measures, and the first key, time and tempo.
fn musicxml(doc: &El) -> View {
    let mut view = View::default();
    let score = doc.kids.iter().find(|k| k.is("score-partwise") || k.is("score-timewise")).unwrap_or(doc);
    let work = score.kid("work").map_or("", |w| w.txt("work-title"));
    let movement = score.txt("movement-title");
    view.meta("title", if work.is_empty() { movement } else { work });
    view.meta("movement", if work.is_empty() { "" } else { movement });
    let id = score.kid("identification");
    for c in id.into_iter().flat_map(|i| i.kids("creator")) {
        view.meta(if c.at("type").is_empty() { "creator" } else { c.at("type") }, &c.text);
    }
    view.meta("rights", id.map_or("", |i| i.txt("rights")));
    view.meta("software", id.and_then(|i| i.kid("encoding")).map_or("", |e| e.txt("software")));
    view.meta("version", score.at("version"));
    let first = score.find("measure");
    let attributes = first.and_then(|m| m.find("attributes"));
    let key = attributes.and_then(|a| a.kid("key"));
    view.meta("key", key.map_or(String::new(), |k| key_name(k.txt("fifths"), k.txt("mode"))));
    let time = attributes.and_then(|a| a.kid("time")).filter(|t| !t.txt("beats").is_empty());
    view.meta("time", time.map_or(String::new(), |t| format!("{}/{}", t.txt("beats"), t.txt("beat-type"))));
    let mut sounds = Vec::new();
    score.all("sound", &mut sounds);
    let tempo = sounds.iter().map(|s| s.at("tempo")).find(|t| !t.is_empty());
    let tempo = tempo.or(score.find("per-minute").map(|p| p.text.trim())).unwrap_or("");
    view.meta("tempo", bpm(tempo.parse().unwrap_or(0.0)));
    // A timewise score keeps its parts inside each measure.
    let timewise = score.kids("measure").count();
    let parts: Vec<&El> = score.kid("part-list").into_iter().flat_map(|l| l.kids("score-part")).collect();
    let mut measures = timewise;
    let rows = parts.iter().map(|p| {
        let own = score.kids("part").find(|s| s.at("id") == p.at("id")).map_or(timewise, |s| s.kids("measure").count());
        measures = measures.max(own);
        let instrument = p.kid("score-instrument").map_or("", |i| i.txt("instrument-name"));
        vec![p.txt("part-name").to_string(), instrument.to_string(), own.to_string()]
    });
    let rows = numbered(rows.collect::<Vec<_>>());
    headline(&mut view, "title", "composer");
    count(&mut view, parts.len(), "part", "parts");
    count(&mut view, measures, "measure", "measures");
    view.table(&["#", "part", "instrument", "measures"], rows);
    view
}

/// Compressed MusicXML: the score its `META-INF/container.xml` names.
fn mxl(zip: &[u8]) -> Result<View, String> {
    let container = member(zip, "META-INF/container.xml").unwrap_or_default();
    let named = tree(&container).find("rootfile").map(|r| r.at("full-path").to_string()).filter(|p| !p.is_empty());
    let name = match named {
        Some(name) => name,
        None => crate::zip::zip_members(zip)?
            .members
            .into_iter()
            .map(|m| m.name)
            .find(|n| !n.starts_with("META-INF/") && (n.ends_with(".xml") || n.ends_with(".musicxml")))
            .ok_or("no score in the package")?,
    };
    let mut view = musicxml(&tree(&member(zip, &name)?));
    view.meta("score member", name);
    Ok(view)
}

/// A MuseScore score: its tags, and each part with its instrument and
/// staves.
fn mscx(doc: &El) -> View {
    let mut view = View::default();
    let top = doc.kid("museScore").unwrap_or(doc);
    let score = top.kid("Score").unwrap_or(top);
    for tag in score.kids("metaTag") {
        let key = match tag.at("name") {
            "workTitle" => "title",
            "movementTitle" => "movement",
            k @ ("composer" | "lyricist" | "arranger" | "copyright" | "source") => k,
            _ => continue,
        };
        view.meta(key, &tag.text);
    }
    view.meta(
        "written by",
        match top.txt("programVersion") {
            "" => String::new(),
            v => format!("MuseScore {v}"),
        },
    );
    view.meta("format version", top.at("version"));
    let parts: Vec<&El> = score.kids("Part").collect();
    let rows = parts.iter().map(|p| {
        let instrument = p.kid("Instrument");
        let long = instrument
            .map_or("", |i| if i.txt("longName").is_empty() { i.txt("trackName") } else { i.txt("longName") });
        let name = if p.txt("trackName").is_empty() { long } else { p.txt("trackName") };
        vec![name.to_string(), long.to_string(), p.kids("Staff").count().to_string()]
    });
    let rows = numbered(rows.collect::<Vec<_>>());
    // The score's own staves come after its parts: each holds its measures.
    let mut measures = Vec::new();
    if let Some(staff) = score.kids("Staff").find(|s| s.find("Measure").is_some()) {
        staff.all("Measure", &mut measures);
    }
    headline(&mut view, "title", "composer");
    count(&mut view, parts.len(), "part", "parts");
    count(&mut view, measures.len(), "measure", "measures");
    view.table(&["#", "part", "instrument", "staves"], rows);
    view
}

/// A compressed MuseScore score: its `.mscx` member's facts, under the
/// thumbnail the program drew of its first page.
fn mscz(zip: &[u8]) -> Result<View, String> {
    let names: Vec<String> = crate::zip::zip_members(zip)?.members.into_iter().map(|m| m.name).collect();
    let name = names.iter().find(|n| n.ends_with(".mscx")).ok_or("no .mscx member in the package")?;
    let mut view = mscx(&tree(&member(zip, name)?));
    let png = crate::zip::zip_read(zip, "Thumbnails/thumbnail.png").ok().filter(|p| p.starts_with(b"\x89PNG"));
    if let Some(png) = png
        && let (Some(width), Some(height)) = (be(&png, 16, 4), be(&png, 20, 4))
    {
        // The picture takes the body: the parts move to a line of their own.
        if let Body::Table { rows, .. } = &view.body {
            let parts = rows.iter().filter_map(|r| r.get(1).cloned()).collect::<Vec<_>>().join(", ");
            view.meta("part names", parts);
        }
        view.notes.push("the picture is the thumbnail of the first page kept in the file".into());
        let src = util::data_url("image/png", &png);
        view.body = Body::Image { src, width: width as u32, height: height as u32, frames: 1 };
    }
    Ok(view)
}

/// A Guitar Pro 7 tab's `score.gpif`: its credits, tempo and tracks.
fn gpif(doc: &El) -> View {
    let mut view = View::default();
    let top = doc.kid("GPIF").unwrap_or(doc);
    let score = top.kid("Score");
    let fields = [("Title", "title"), ("SubTitle", "subtitle"), ("Artist", "artist"), ("Album", "album")];
    let more = [("Words", "words"), ("Music", "music"), ("Copyright", "copyright"), ("Tabber", "tab by")];
    for (tag, key) in fields.into_iter().chain(more) {
        view.meta(key, score.map_or("", |s| s.txt(tag)));
    }
    let mut automations = Vec::new();
    top.kid("MasterTrack").unwrap_or(top).all("Automation", &mut automations);
    let tempo = automations.iter().find(|a| a.txt("Type") == "Tempo").map_or("", |a| a.txt("Value"));
    view.meta("tempo", bpm(tempo.split_whitespace().next().and_then(|t| t.parse().ok()).unwrap_or(0.0)));
    view.meta("format version", top.txt("GPVersion"));
    let tracks: Vec<&El> = top.kid("Tracks").into_iter().flat_map(|t| t.kids("Track")).collect();
    let rows = tracks.iter().map(|t| {
        let set = t.kid("InstrumentSet").map_or("", |i| i.txt("Name"));
        vec![t.txt("Name").to_string(), t.txt("ShortName").to_string(), set.to_string()]
    });
    let rows = numbered(rows.collect::<Vec<_>>());
    headline(&mut view, "title", "artist");
    count(&mut view, tracks.len(), "track", "tracks");
    fact(&mut view, "tempo");
    view.table(&["#", "track", "short name", "instrument"], rows);
    view
}

/// A Finale document's `NotationMetadata.xml`: every field it states.
fn musx(doc: &El) -> View {
    fn leaves<'a>(el: &'a El, out: &mut Vec<&'a El>) {
        for k in &el.kids {
            if k.kids.is_empty() { out.push(k) } else { leaves(k, out) }
        }
    }
    let mut view = View::default();
    let mut found = Vec::new();
    leaves(doc, &mut found);
    for leaf in found.iter().filter(|l| !l.text.trim().is_empty()).take(40) {
        view.meta(&leaf.name, &leaf.text);
    }
    let title = view.get("title").to_string();
    headline(&mut view, "title", "");
    view.facts.push("its metadata member's fields (the notation itself is Finale's own binary)".into());
    card(&mut view, "score", &title);
    view
}

/// A Guitar Pro 3, 4 or 5 tab: the version line and the credits that
/// follow it, each a counted string. The tracks lie past tables whose
/// layout differs by version: they are not walked.
fn guitarpro(b: &[u8]) -> View {
    let mut view = View::default();
    let line = latin(cut(b, 1, u64::from(*b.first().unwrap_or(&0)).min(30)).unwrap_or(&[]));
    let version = line.rsplit('v').next().unwrap_or("").to_string();
    view.meta("format version", &version);
    let keys: &[&str] = if version.starts_with('5') {
        &["title", "subtitle", "artist", "album", "words", "music", "copyright", "tab by", "instructions"]
    } else {
        &["title", "subtitle", "artist", "album", "author", "copyright", "tab by", "instructions"]
    };
    let mut at = 31;
    for key in keys {
        // The whole field's length, then the string's own, then its bytes.
        let (Some(whole), Some(n)) = (le(b, at, 4), le(b, at + 4, 1)) else { break };
        let Some(text) = cut(b, at + 5, n).filter(|_| whole == n + 1) else { break };
        view.meta(key, latin(text));
        at += 5 + n;
    }
    let title = view.get("title").to_string();
    headline(&mut view, "title", "artist");
    view.facts.push(format!("version {version}"));
    view.facts.push("its header's credits".into());
    card(&mut view, "tab", &title);
    view
}

/// A Power Tab document: its version, and a song's title and artist (a
/// counted string each).
fn ptb(b: &[u8]) -> View {
    let mut view = View::default();
    view.meta("format version", le(b, 4, 2).map_or(String::new(), |v| v.to_string()));
    let song = le(b, 6, 1) == Some(0);
    view.meta("kind", if song { "song" } else { "lesson" });
    // A song's content type comes first; then each string behind its
    // length (a byte, or 0xFF and two).
    let mut at = if song { 8 } else { 7 };
    for key in if song { &["title", "artist"][..] } else { &["title"][..] } {
        let (n, head) = match le(b, at, 1) {
            Some(0xff) => (le(b, at + 1, 2).unwrap_or(u64::MAX), 3),
            Some(n) => (n, 1),
            None => break,
        };
        let Some(text) = cut(b, at + head, n) else { break };
        view.meta(key, latin(text));
        at += head + n;
    }
    let title = view.get("title").to_string();
    headline(&mut view, "title", "artist");
    view.facts.push("its header's credits".into());
    card(&mut view, "tab", &title);
    view
}

/// A NoteWorthy Composer score in its text form: the song's credits and
/// each staff with its instrument and bars.
fn nwctxt(text: &str) -> View {
    let mut view = View::default();
    let mut staves: Vec<(String, String, usize)> = Vec::new();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("!NoteWorthyComposer(") {
            view.meta("format version", v.trim_end_matches(')'));
        }
        let mut fields = line.split('|').skip(1);
        let Some(cmd) = fields.next() else { continue };
        let fields: Vec<(&str, &str)> = fields.filter_map(|f| f.split_once(':')).collect();
        let get = |k: &str| fields.iter().find(|f| f.0 == k).map_or("", |f| f.1.trim_matches('"'));
        match (cmd, staves.last_mut()) {
            ("SongInfo", _) => {
                for (k, key) in
                    [("Title", "title"), ("Author", "author"), ("Lyricist", "lyricist"), ("Copyright1", "copyright")]
                {
                    view.meta(key, get(k));
                }
            }
            ("AddStaff", _) => staves.push((get("Name").to_string(), String::new(), 0)),
            ("StaffInstrument", Some(s)) => s.1 = get("Name").to_string(),
            ("Bar", Some(s)) => s.2 += 1,
            ("Tempo", _) => view.meta("tempo", bpm(get("Tempo").parse().unwrap_or(0.0))),
            _ => {}
        }
    }
    let n = staves.len();
    let rows = numbered(staves.into_iter().map(|(name, instrument, bars)| vec![name, instrument, bars.to_string()]));
    headline(&mut view, "title", "author");
    count(&mut view, n, "staff", "staves");
    view.table(&["#", "staff", "instrument", "bar lines"], rows);
    view
}

// ── music projects ──────────────────────────────────────────────────────

/// An Ableton Live set: the program that wrote it, its tempo, and each
/// track's kind and name. The set is read as it comes, never held as a
/// tree: a large one is hundreds of megabytes of devices.
fn als(xml: &str) -> View {
    let mut view = View::default();
    let (mut rows, mut pending, mut in_tempo) = (Vec::new(), None, false);
    for ev in mxml::events(xml) {
        match ev {
            Ev::Open("Ableton", raw, _) => view.meta("written by", mxml::attr(raw, "Creator").unwrap_or_default()),
            Ev::Open(kind @ ("AudioTrack" | "MidiTrack" | "ReturnTrack" | "GroupTrack"), _, false) => {
                pending = Some(kind.trim_end_matches("Track").to_ascii_lowercase());
            }
            Ev::Open("EffectiveName", raw, _) => {
                if let Some(kind) = pending.take() {
                    rows.push(vec![kind, mxml::attr(raw, "Value").unwrap_or_default()]);
                }
            }
            Ev::Open("Tempo", _, false) => in_tempo = true,
            Ev::Close("Tempo") => in_tempo = false,
            Ev::Open("Manual", raw, _) if in_tempo => {
                view.meta("tempo", bpm(mxml::attr(raw, "Value").and_then(|v| v.parse().ok()).unwrap_or(0.0)));
            }
            _ => {}
        }
    }
    count(&mut view, rows.len(), "track", "tracks");
    fact(&mut view, "tempo");
    fact(&mut view, "written by");
    view.table(&["#", "kind", "track"], numbered(rows));
    view
}

/// An FL Studio event's text: UTF-16 since version 11.5, one byte a
/// letter before.
fn fl_text(b: &[u8]) -> String {
    let wide = b.len() >= 2 && b.len().is_multiple_of(2) && b[1] == 0;
    let s = if wide { crate::probe::utf16(b, false) } else { b.iter().map(|&c| c as char).collect() };
    s.split('\0').next().unwrap_or("").trim().to_string()
}

/// An FL Studio project: the header's channel count and resolution, and
/// the events that name things — version, title, genre, artists, tempo,
/// and each channel, pattern, sample and mixer track that has a name.
fn flp(b: &[u8]) -> View {
    let mut view = View::default();
    view.meta("channels", le(b, 10, 2).map_or(String::new(), |n| n.to_string()));
    view.meta("resolution", le(b, 12, 2).map_or(String::new(), |n| format!("{n} ticks a quarter note")));
    let mut rows = Vec::new();
    // The events follow the `FLdt` chunk's header: an id, then a byte, a
    // word, a double word or a counted run of bytes, by the id's range.
    let mut at = 8 + le(b, 4, 4).unwrap_or(6) + 8;
    while let Some(id) = le(b, at, 1) {
        at += 1;
        let (n, data_at) = match id {
            0..=63 => (1, at),
            64..=127 => (2, at),
            128..=191 => (4, at),
            _ => {
                let (mut n, mut shift) = (0u64, 0);
                while let Some(x) = le(b, at, 1) {
                    at += 1;
                    n |= (x & 0x7f) << shift;
                    shift += 7;
                    if x & 0x80 == 0 || shift > 28 {
                        break;
                    }
                }
                (n, at)
            }
        };
        let Some(data) = cut(b, data_at, n) else { break };
        at = data_at + n;
        let kind = match id {
            66 => {
                view.meta("tempo", bpm(le(data, 0, 2).unwrap_or(0) as f64));
                continue;
            }
            156 => {
                view.meta("tempo", bpm(le(data, 0, 4).unwrap_or(0) as f64 / 1000.0));
                continue;
            }
            194 | 199 | 206 | 207 => {
                let key = ["title", "written by", "genre", "artists"]
                    [[194, 199, 206, 207].iter().position(|k| *k == id).unwrap()];
                let text = fl_text(data);
                view.meta(key, if id == 199 && !text.is_empty() { format!("FL Studio {text}") } else { text });
                continue;
            }
            192 => "channel",
            193 => "pattern",
            196 => "sample",
            204 => "mixer track",
            205 => "time marker",
            _ => continue,
        };
        let name = fl_text(data);
        if !name.is_empty() && rows.len() <= crate::schema::ROW_CAP {
            rows.push(vec![kind.to_string(), name]);
        }
    }
    headline(&mut view, "title", "artists");
    fact(&mut view, "tempo");
    fact(&mut view, "written by");
    count(&mut view, rows.len(), "named part", "named parts");
    view.table(&["#", "kind", "name"], numbered(rows));
    view
}

/// A REAPER project: its tempo and rate, and each track with its items.
fn rpp(text: &str) -> View {
    let mut view = View::default();
    let mut tracks: Vec<(String, usize)> = Vec::new();
    let (mut depth, mut sources) = (0usize, 0usize);
    for line in text.lines().map(str::trim) {
        let w = words(line);
        let arg = |i: usize| w.get(i).copied().unwrap_or("");
        match arg(0) {
            ">" => depth = depth.saturating_sub(1),
            "<REAPER_PROJECT" => view.meta("written by", format!("REAPER {}", arg(2))),
            "<TRACK" if depth == 1 => tracks.push(Default::default()),
            "<ITEM" => tracks.last_mut().map_or((), |t| t.1 += 1),
            "<SOURCE" => sources += 1,
            "NAME" if depth == 2 => tracks.last_mut().map_or((), |t| t.0 = arg(1).to_string()),
            "TEMPO" if depth == 1 => {
                view.meta("tempo", bpm(arg(1).parse().unwrap_or(0.0)));
                view.meta("time", format!("{}/{}", arg(2), arg(3)));
            }
            "SAMPLERATE" if depth == 1 => view.meta("sample rate", format!("{} Hz", arg(1))),
            _ => {}
        }
        depth += usize::from(line.starts_with('<'));
    }
    let n = tracks.len();
    let items: usize = tracks.iter().map(|t| t.1).sum();
    let rows = numbered(tracks.into_iter().map(|(name, items)| vec![name, items.to_string()]));
    count(&mut view, n, "track", "tracks");
    count(&mut view, items, "item", "items");
    view.meta("sources", sources.to_string());
    fact(&mut view, "tempo");
    view.table(&["#", "track", "items"], rows);
    view
}

/// An Audacity project (the XML of versions before 3): its rate, its
/// tags and its tracks.
fn aup(doc: &El) -> View {
    let mut view = View::default();
    let top = doc.kids.first().unwrap_or(doc);
    view.meta(
        "written by",
        match top.at("audacityversion") {
            "" => String::new(),
            v => format!("Audacity {v}"),
        },
    );
    let rate = top.at("rate").parse::<f64>().unwrap_or(0.0);
    view.meta("sample rate", if rate > 0.0 { format!("{rate} Hz") } else { String::new() });
    for tag in top.kid("tags").into_iter().flat_map(|t| t.kids("tag")) {
        view.meta(&tag.at("name").to_ascii_lowercase(), tag.at("value"));
    }
    let kinds = [("wavetrack", "sound"), ("labeltrack", "labels"), ("notetrack", "notes"), ("timetrack", "time")];
    let rows = top.kids.iter().filter_map(|k| {
        let kind = kinds.iter().find(|(tag, _)| k.is(tag))?.1;
        let detail = match (kind, k.at("channel")) {
            ("sound", "0") => "left".into(),
            ("sound", "1") => "right".into(),
            ("sound", _) => "mono".into(),
            ("labels", _) => format!("{} labels", k.at("numlabels")),
            _ => String::new(),
        };
        let rate = if k.at("rate").is_empty() { String::new() } else { format!("{} Hz", k.at("rate")) };
        Some(vec![kind.to_string(), k.at("name").to_string(), rate, detail])
    });
    let rows = numbered(rows.collect::<Vec<_>>());
    headline(&mut view, "title", "artist");
    count(&mut view, rows.len(), "track", "tracks");
    view.table(&["#", "kind", "track", "rate", "detail"], rows);
    view
}

/// An Audacity 3 project: a SQLite database of sound blocks. Only its
/// header's facts are read: the format version and the database's size.
fn aup3(head: &[u8]) -> View {
    let mut view = View::default();
    // The format's version is the database's user version, a byte a part.
    if let Some(v) = cut(head, 60, 4).filter(|v| v[0] > 0) {
        view.meta("project format", format!("{}.{}.{}", v[0], v[1], v[2]));
    }
    let page = match be(head, 16, 2) {
        Some(1) => 65536,
        Some(n) => n,
        None => 0,
    };
    view.meta("pages", be(head, 28, 4).map_or(String::new(), |n| format!("{n} of {}", util::size(page))));
    view.facts.push(match view.get("project format") {
        "" => String::new(),
        v => format!("project format {v}"),
    });
    view.facts.push("its database header's facts (the sound is kept in SQLite blocks)".into());
    view
}

/// An LMMS project: its tempo and time signature, and each track.
fn mmp(doc: &El) -> View {
    let mut view = View::default();
    let top = doc.kids.first().unwrap_or(doc);
    view.meta("written by", format!("{} {}", top.at("creator"), top.at("creatorversion")));
    let head = top.kid("head");
    let at = |k: &str| {
        head.map_or("", |h| if h.at(k).is_empty() { h.kid(k).map_or("", |c| c.at("value")) } else { h.at(k) })
    };
    view.meta("tempo", bpm(at("bpm").parse().unwrap_or(0.0)));
    let (num, den) = (at("timesig_numerator"), at("timesig_denominator"));
    view.meta("time", if num.is_empty() { String::new() } else { format!("{num}/{den}") });
    // The song's own tracks: a pattern track holds a container of its own.
    let tracks: Vec<&El> = top.find("trackcontainer").into_iter().flat_map(|c| c.kids("track")).collect();
    let rows = tracks.iter().map(|t| {
        let kind = match t.at("type") {
            "0" => "instrument",
            "1" => "pattern",
            "2" => "sample",
            "5" | "6" => "automation",
            other => other,
        };
        let muted = if t.at("muted") == "1" { "muted" } else { "" };
        vec![t.at("name").to_string(), kind.to_string(), muted.to_string()]
    });
    let rows = numbered(rows.collect::<Vec<_>>());
    count(&mut view, tracks.len(), "track", "tracks");
    fact(&mut view, "tempo");
    view.table(&["#", "track", "kind", "state"], rows);
    view
}

/// A Hydrogen song: its name, author and tempo, its instruments and
/// its patterns.
fn h2song(doc: &El) -> View {
    let mut view = View::default();
    let song = doc.kid("song").unwrap_or(doc);
    for k in ["name", "author", "license", "version"] {
        view.meta(k, song.txt(k));
    }
    view.meta("tempo", bpm(song.txt("bpm").parse().unwrap_or(0.0)));
    let list = |list: &str, item: &str| -> Vec<String> {
        let items = song.kid(list).into_iter().flat_map(|l| l.kids(item));
        items.map(|i| if i.txt("name").is_empty() { i.at("name") } else { i.txt("name") }.to_string()).collect()
    };
    let (instruments, patterns) = (list("instrumentList", "instrument"), list("patternList", "pattern"));
    headline(&mut view, "name", "author");
    count(&mut view, instruments.len(), "instrument", "instruments");
    count(&mut view, patterns.len(), "pattern", "patterns");
    fact(&mut view, "tempo");
    let rows = instruments.into_iter().map(|n| vec!["instrument".to_string(), n]);
    let rows = rows.chain(patterns.into_iter().map(|n| vec!["pattern".to_string(), n]));
    view.table(&["#", "kind", "name"], numbered(rows.collect::<Vec<_>>()));
    view
}

/// A Rosegarden composition: its tempo, and each track with its segments.
fn rg(doc: &El) -> View {
    let mut view = View::default();
    let top = doc.kid("rosegarden-data").unwrap_or(doc);
    view.meta("format version", top.at("version"));
    let comp = top.kid("composition");
    // The tempo is kept as beats a minute times 100 000.
    let tempo = comp.map_or("", |c| c.at("compositionDefaultTempo")).parse::<f64>().unwrap_or(0.0) / 100_000.0;
    view.meta("tempo", bpm(tempo));
    for p in comp.and_then(|c| c.kid("metadata")).into_iter().flat_map(|m| m.kids("property")).take(12) {
        view.meta(&p.at("name").to_ascii_lowercase(), p.at("value"));
    }
    let tracks: Vec<&El> = comp.into_iter().flat_map(|c| c.kids("track")).collect();
    let mut segments = Vec::new();
    top.all("segment", &mut segments);
    let rows = tracks.iter().map(|t| {
        let own = segments.iter().filter(|s| s.at("track") == t.at("id")).count();
        let muted = if t.at("muted") == "true" { "muted" } else { "" };
        vec![t.at("label").to_string(), own.to_string(), muted.to_string()]
    });
    let rows = numbered(rows.collect::<Vec<_>>());
    count(&mut view, tracks.len(), "track", "tracks");
    count(&mut view, segments.len(), "segment", "segments");
    fact(&mut view, "tempo");
    view.table(&["#", "track", "segments", "state"], rows);
    view
}

/// An Ardour session: its name and rate, and each route.
fn ardour(doc: &El) -> View {
    let mut view = View::default();
    let top = doc.kid("Session").unwrap_or(doc);
    view.meta("name", top.at("name"));
    view.meta(
        "sample rate",
        if top.at("sample-rate").is_empty() { String::new() } else { format!("{} Hz", top.at("sample-rate")) },
    );
    view.meta("format version", top.at("version"));
    view.meta("written by", top.kid("ProgramVersion").map_or("", |p| p.at("modified-with")));
    let tempo =
        top.find("Tempo").map_or("", |t| if t.at("npm").is_empty() { t.at("beats-per-minute") } else { t.at("npm") });
    view.meta("tempo", bpm(tempo.parse().unwrap_or(0.0)));
    let routes: Vec<&El> = top.kid("Routes").into_iter().flat_map(|r| r.kids("Route")).collect();
    let rows = routes.iter().map(|r| {
        let role = r.kid("PresentationInfo").map_or(r.at("flags"), |p| p.at("flags"));
        vec![r.at("name").to_string(), r.at("default-type").to_string(), role.to_string()]
    });
    let rows = numbered(rows.collect::<Vec<_>>());
    view.meta("sources", top.kid("Sources").map_or(String::new(), |s| s.kids("Source").count().to_string()));
    headline(&mut view, "name", "");
    count(&mut view, routes.len(), "route", "routes");
    fact(&mut view, "tempo");
    view.table(&["#", "route", "type", "role"], rows);
    view
}

// ── video projects ──────────────────────────────────────────────────────

/// An MLT project (Kdenlive, Shotcut): its profile, and each clip with
/// its service, source and in and out points.
fn mlt(doc: &El) -> View {
    let mut view = View::default();
    let top = doc.kid("mlt").unwrap_or(doc);
    view.meta("title", top.at("title"));
    view.meta(
        "written by",
        match top.at("version") {
            "" => String::new(),
            v => format!("MLT {v}"),
        },
    );
    let prop = |el: &El, name: &str| {
        el.kids("property").find(|p| p.at("name") == name).map_or(String::new(), |p| p.text.trim().into())
    };
    if let Some(p) = top.kid("profile") {
        let fps =
            p.at("frame_rate_num").parse::<f64>().unwrap_or(0.0) / p.at("frame_rate_den").parse::<f64>().unwrap_or(1.0);
        let fps = if fps > 0.0 && fps.is_finite() {
            format!(" at {} frames a second", (fps * 1000.0).round() / 1000.0)
        } else {
            String::new()
        };
        view.meta("profile", format!("{} × {}{fps}", p.at("width"), p.at("height")));
    }
    let bin = top.kids("playlist").find(|p| p.at("id") == "main_bin");
    view.meta("kdenlive", bin.map_or(String::new(), |b| prop(b, "kdenlive:docproperties.kdenliveversion")));
    let clips: Vec<&El> = top.kids.iter().filter(|k| k.is("producer") || k.is("chain")).collect();
    let rows = clips.iter().map(|c| {
        let name = prop(c, "kdenlive:clipname");
        vec![
            c.at("id").to_string(),
            name,
            prop(c, "mlt_service"),
            prop(c, "resource"),
            c.at("in").into(),
            c.at("out").into(),
        ]
    });
    let rows = numbered(rows.collect::<Vec<_>>());
    let tracks = top.kids("playlist").filter(|p| p.at("id") != "main_bin").count();
    headline(&mut view, "title", "");
    fact(&mut view, "profile");
    count(&mut view, clips.len(), "clip", "clips");
    count(&mut view, tracks, "track", "tracks");
    view.table(&["#", "id", "name", "service", "source", "in", "out"], rows);
    view
}

/// A Final Cut time `3003/1000s` as a clock.
fn rational(s: &str) -> String {
    let s = s.trim_end_matches('s');
    let (n, d) = s.split_once('/').unwrap_or((s, "1"));
    match (n.parse::<f64>(), d.parse::<f64>()) {
        (Ok(n), Ok(d)) if d > 0.0 && n >= 0.0 && n / d < 1e9 => clock((n / d * 1000.0).round() as u64),
        _ => String::new(),
    }
}

/// Final Cut Pro XML: its formats and assets, and each event's projects
/// with their sequences' lengths.
fn fcpxml(doc: &El) -> View {
    let mut view = View::default();
    let top = doc.kid("fcpxml").unwrap_or(doc);
    view.meta("format version", top.at("version"));
    let (mut formats, mut assets, mut projects) = (Vec::new(), Vec::new(), Vec::new());
    top.all("format", &mut formats);
    top.all("asset", &mut assets);
    top.all("project", &mut projects);
    let size = |f: &El| {
        if f.at("width").is_empty() { String::new() } else { format!("{} × {}", f.at("width"), f.at("height")) }
    };
    let mut rows = Vec::new();
    for p in &projects {
        let seq = p.kid("sequence");
        let format = seq.and_then(|s| formats.iter().find(|f| f.at("id") == s.at("format")));
        let detail = format.map_or(String::new(), |f| [f.at("name").to_string(), size(f)].join(" ").trim().to_string());
        rows.push(vec![
            "project".into(),
            p.at("name").to_string(),
            seq.map_or(String::new(), |s| rational(s.at("duration"))),
            detail,
        ]);
    }
    for a in &assets {
        let src = if a.at("src").is_empty() { a.kid("media-rep").map_or("", |m| m.at("src")) } else { a.at("src") };
        rows.push(vec!["asset".into(), a.at("name").to_string(), rational(a.at("duration")), src.to_string()]);
    }
    for f in &formats {
        rows.push(vec!["format".into(), f.at("name").to_string(), String::new(), size(f)]);
    }
    let mut events = Vec::new();
    top.all("event", &mut events);
    view.meta("events", events.iter().map(|e| e.at("name")).collect::<Vec<_>>().join(", "));
    count(&mut view, projects.len(), "project", "projects");
    count(&mut view, assets.len(), "asset", "assets");
    view.table(&["#", "kind", "name", "length", "detail"], numbered(rows));
    view
}

/// An edit decision list (CMX 3600): each event's reel, track,
/// transition and its source and record times, with the clip's name
/// when a comment gives it.
fn edl(text: &str) -> View {
    let mut view = View::default();
    let mut rows: Vec<Vec<String>> = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(title) = line.strip_prefix("TITLE:") {
            view.meta("title", title);
        } else if let Some(mode) = line.strip_prefix("FCM:") {
            view.meta("frame count", mode.trim().to_lowercase());
        } else if let Some(name) = line.strip_prefix("* FROM CLIP NAME:") {
            if let Some(clip) = rows.last_mut().and_then(|r| r.last_mut()) {
                *clip = name.trim().to_string();
            }
        } else if let Some(w) = edl_event(line) {
            let n = w.len();
            let cells = [w[0], w[1], w[2], &w[3..n - 4].join(" "), w[n - 4], w[n - 3], w[n - 2], w[n - 1], ""];
            rows.push(cells.map(str::to_string).to_vec());
        }
    }
    headline(&mut view, "title", "");
    count(&mut view, rows.len(), "event", "events");
    fact(&mut view, "frame count");
    view.table(
        &["#", "reel", "track", "transition", "source in", "source out", "record in", "record out", "clip"],
        rows,
    );
    view
}

/// A Premiere Pro project: the names of its sequences, bins and items,
/// read as the XML comes (a project is large, and mostly settings).
fn prproj(xml: &str) -> View {
    let mut view = View::default();
    let mut open: Vec<&str> = Vec::new();
    let (mut rows, mut naming, mut sequences) = (Vec::new(), None, 0);
    for ev in mxml::events(xml) {
        match ev {
            Ev::Open(name, raw, closed) => {
                if name == "PremiereData" {
                    view.meta("format version", mxml::attr(raw, "Version").unwrap_or_default());
                }
                if name == "Name" && !closed {
                    naming = match open.as_slice() {
                        [.., "Sequence"] => Some("sequence"),
                        [.., "BinProjectItem", "ProjectItem"] => Some("bin"),
                        [.., "ClipProjectItem", "ProjectItem"] => Some("item"),
                        _ => None,
                    };
                }
                if !closed && open.len() < 4096 {
                    open.push(name);
                }
            }
            Ev::Close(name) => {
                naming = None;
                if open.last() == Some(&name) {
                    open.pop();
                }
            }
            Ev::Text(t) => {
                if let Some(kind) = naming.take()
                    && rows.len() <= crate::schema::ROW_CAP
                {
                    sequences += usize::from(kind == "sequence");
                    rows.push(vec![kind.to_string(), t.trim().to_string()]);
                }
            }
        }
    }
    // Sequences first: they are what the project is.
    rows.sort_by_key(|r| r[0] != "sequence");
    count(&mut view, sequences, "sequence", "sequences");
    count(&mut view, rows.len() - sequences, "bin item", "bin items");
    view.table(&["#", "kind", "name"], numbered(rows));
    view
}

/// An OpenShot project: its picture, rate and sound, and each clip on
/// its layer.
fn osp(text: &str) -> View {
    let mut view = View::default();
    let doc: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let num = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0);
    let fps = num(&doc["fps"]["num"]) / num(&doc["fps"]["den"]).max(1.0);
    if num(&doc["width"]) > 0.0 {
        view.meta(
            "profile",
            format!("{} × {} at {} frames a second", doc["width"], doc["height"], (fps * 1000.0).round() / 1000.0),
        );
    }
    view.meta(
        "sound",
        if num(&doc["sample_rate"]) > 0.0 {
            format!("{} Hz, {} channels", doc["sample_rate"], doc["channels"])
        } else {
            String::new()
        },
    );
    view.meta("written by", doc["version"]["openshot-qt"].as_str().map_or(String::new(), |v| format!("OpenShot {v}")));
    let list = |k: &str| doc[k].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let ms = |v: f64| {
        if v.is_finite() && (0.0..1e9).contains(&v) { clock((v * 1000.0).round() as u64) } else { String::new() }
    };
    let rows = list("clips").iter().map(|c| {
        let title = c["title"].as_str().unwrap_or("").to_string();
        vec![title, c["layer"].to_string(), ms(num(&c["position"])), ms(num(&c["end"]) - num(&c["start"]))]
    });
    let rows = numbered(rows.collect::<Vec<_>>());
    fact(&mut view, "profile");
    count(&mut view, rows.len(), "clip", "clips");
    count(&mut view, list("layers").len(), "layer", "layers");
    view.meta("files", list("files").len().to_string());
    view.table(&["#", "clip", "layer", "position", "length"], rows);
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip::tests::stored_members;

    fn id(bytes: &[u8], name: &str) -> &'static str {
        crate::detect::detect_name(bytes, name).format.id
    }

    fn open(name: &str, bytes: &[u8]) -> Doc {
        let f = crate::scratch::file(name, bytes);
        crate::media::read(&f, Some(id(bytes, name))).unwrap()
    }

    fn rows(doc: &Doc) -> &[Vec<String>] {
        match &doc.body {
            Body::Table { rows, .. } => rows,
            other => panic!("{other:?}"),
        }
    }

    fn meta<'a>(doc: &'a Doc, k: &str) -> &'a str {
        doc.meta.iter().find(|m| m.k == k).map_or("", |m| &m.v)
    }

    fn gz(text: &str) -> Vec<u8> {
        use std::io::Write as _;
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(text.as_bytes()).unwrap();
        e.finish().unwrap()
    }

    const MUSICXML: &str = "<?xml version=\"1.0\"?>\n<!DOCTYPE score-partwise PUBLIC \"-//Recordare//DTD MusicXML 4.0 Partwise//EN\" \"http://www.musicxml.org/dtds/partwise.dtd\">\n<score-partwise version=\"4.0\"><work><work-title>Suite</work-title></work><movement-title>Air</movement-title><identification><creator type=\"composer\">Ada</creator><encoding><software>Editor 1</software></encoding></identification><part-list><score-part id=\"P1\"><part-name>Violin</part-name><score-instrument id=\"I1\"><instrument-name>Violin solo</instrument-name></score-instrument></score-part><score-part id=\"P2\"><part-name>Cello</part-name></score-part></part-list><part id=\"P1\"><measure number=\"1\"><attributes><key><fifths>-3</fifths><mode>minor</mode></key><time><beats>3</beats><beat-type>4</beat-type></time></attributes><direction><sound tempo=\"96\"/></direction></measure><measure number=\"2\"/></part><part id=\"P2\"><measure number=\"1\"/><measure number=\"2\"/></part></score-partwise>";

    #[test]
    fn a_musicxml_score_lists_its_parts() {
        let b = MUSICXML.as_bytes();
        assert_eq!(id(b, "a.musicxml"), "musicxml");
        assert_eq!(id(b, "a.xml"), "musicxml");
        let doc = open("a.musicxml", b);
        assert_eq!(doc.summary, "MusicXML score · Suite — Ada · 2 parts · 2 measures");
        let m = |k| meta(&doc, k);
        assert_eq!(
            (m("movement"), m("key"), m("time"), m("tempo"), m("software")),
            ("Air", "C minor", "3/4", "96 BPM", "Editor 1")
        );
        assert_eq!(rows(&doc), [["1", "Violin", "Violin solo", "2"], ["2", "Cello", "", "2"]]);
    }

    #[test]
    fn a_compressed_musicxml_reads_the_score_its_container_names() {
        let container = b"<?xml version=\"1.0\"?><container><rootfiles><rootfile full-path=\"score.musicxml\"/></rootfiles></container>";
        let b = stored_members(&[("META-INF/container.xml", container), ("score.musicxml", MUSICXML.as_bytes())]);
        assert_eq!(id(&b, "a.mxl"), "mxl");
        assert_eq!(id(&b, "a.zip"), "mxl");
        let doc = open("a.mxl", &b);
        assert_eq!(doc.summary, "Compressed MusicXML score · Suite — Ada · 2 parts · 2 measures");
        assert_eq!(rows(&doc).len(), 2);
        // A book keeps its name.
        let book = stored_members(&[("mimetype", b"application/epub+zip"), ("META-INF/container.xml", container)]);
        assert_eq!(id(&book, "a.epub"), "epub");
        // By its mimetype member, or by its name alone.
        let typed =
            stored_members(&[("mimetype", b"application/vnd.recordare.musicxml"), ("s.xml", MUSICXML.as_bytes())]);
        assert_eq!(id(&typed, "a.zip"), "mxl");
        let bare = stored_members(&[("META-INF/container.xml", container), ("s.xml", b"<x/>")]);
        assert_eq!(id(&bare, "a.mxl"), "mxl");
    }

    const MSCX: &str = "<?xml version=\"1.0\"?><museScore version=\"4.20\"><programVersion>4.2.1</programVersion><Score><metaTag name=\"workTitle\">Etude</metaTag><metaTag name=\"composer\">Ada</metaTag><metaTag name=\"platform\">x</metaTag><Part><Staff id=\"1\"/><Staff id=\"2\"/><trackName>Piano</trackName><Instrument><longName>Grand Piano</longName></Instrument></Part><Staff id=\"1\"><Measure/><Measure/><Measure/></Staff><Staff id=\"2\"><Measure/></Staff></Score></museScore>";

    #[test]
    fn a_musescore_score_lists_its_parts_and_shows_its_thumbnail() {
        let b = MSCX.as_bytes();
        assert_eq!(id(b, "a.mscx"), "mscx");
        let doc = open("a.mscx", b);
        assert_eq!(doc.summary, "MuseScore score · Etude — Ada · 1 part · 3 measures");
        assert_eq!(meta(&doc, "written by"), "MuseScore 4.2.1");
        assert_eq!(rows(&doc), [["1", "Piano", "Grand Piano", "2"]]);

        let png = [
            b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".as_slice(),
            &40u32.to_be_bytes(),
            &56u32.to_be_bytes(),
            &[8, 6, 0, 0, 0],
        ]
        .concat();
        let z = stored_members(&[("Etude.mscx", b), ("Thumbnails/thumbnail.png", &png)]);
        assert_eq!(id(&z, "a.mscz"), "mscz");
        assert_eq!(id(&z, "a.zip"), "mscz");
        let doc = open("a.mscz", &z);
        assert_eq!(doc.summary, "MuseScore score (compressed) · Etude — Ada · 1 part · 3 measures");
        assert_eq!(meta(&doc, "part names"), "Piano");
        assert!(
            matches!(&doc.body, Body::Image { src, width: 40, height: 56, .. } if src.starts_with("data:image/png;base64,"))
        );
        // No thumbnail: the parts stand.
        let doc = open("b.mscz", &stored_members(&[("Etude.mscx", b)]));
        assert_eq!(rows(&doc).len(), 1);
    }

    /// A Guitar Pro counted string: the field's length, the string's, its bytes.
    fn gp_str(s: &str) -> Vec<u8> {
        [&(s.len() as u32 + 1).to_le_bytes()[..], &[s.len() as u8], s.as_bytes()].concat()
    }

    #[test]
    fn guitar_pro_tabs_say_their_credits_and_tracks() {
        let mut b = b"\x18FICHIER GUITAR PRO v5.10".to_vec();
        b.resize(31, 0);
        for s in ["Song", "", "Band", "LP", "W", "M", "(c)", "Me", ""] {
            b.extend(gp_str(s));
        }
        assert_eq!(id(&b, "a.gp5"), "guitarpro");
        assert_eq!(id(&b, "a.bin"), "guitarpro");
        let doc = open("a.gp5", &b);
        assert_eq!(doc.summary, "Guitar Pro tab · Song — Band · version 5.10 · its header's credits");
        assert_eq!((meta(&doc, "album"), meta(&doc, "music"), meta(&doc, "tab by")), ("LP", "M", "Me"));
        assert!(
            matches!(&doc.body, Body::Cards { cards } if cards[0].title == "Song" && cards[0].lines.contains(&"artist: Band".to_string()))
        );

        let gpif = b"<?xml version=\"1.0\"?><GPIF><GPVersion>7.5</GPVersion><Score><Title><![CDATA[Riff]]></Title><Artist><![CDATA[Band]]></Artist></Score><MasterTrack><Automations><Automation><Type>Tempo</Type><Value>132 2</Value></Automation></Automations></MasterTrack><Tracks><Track id=\"0\"><Name><![CDATA[Lead]]></Name><ShortName>ld.</ShortName></Track><Track id=\"1\"><Name>Bass</Name></Track></Tracks></GPIF>";
        let z = stored_members(&[("VERSION", b"7.0"), ("Content/score.gpif", gpif)]);
        assert_eq!(id(&z, "a.gp"), "gp");
        let doc = open("a.gp", &z);
        assert_eq!(doc.summary, "Guitar Pro 7 tab · Riff — Band · 2 tracks · 132 BPM");
        assert_eq!(rows(&doc), [["1", "Lead", "ld."], ["2", "Bass", ""]]);

        let b = b"ptab\x04\x00\x00\x00\x04Tune\x03Ada";
        assert_eq!(id(b, "a.ptb"), "ptb");
        let doc = open("a.ptb", b);
        assert_eq!(doc.summary, "Power Tab document · Tune — Ada · its header's credits");
    }

    #[test]
    fn gzipped_projects_are_named_by_what_is_inside() {
        let als_xml = "<?xml version=\"1.0\"?><Ableton MajorVersion=\"5\" Creator=\"Ableton Live 11.3\"><LiveSet><Tracks><MidiTrack Id=\"1\"><Name><EffectiveName Value=\"Keys\"/><UserName Value=\"\"/></Name><ClipName><EffectiveName Value=\"no\"/></ClipName></MidiTrack><AudioTrack Id=\"2\"><Name><EffectiveName Value=\"Vox\"/></Name></AudioTrack></Tracks><MasterTrack><Mixer><Tempo><Manual Value=\"124.5\"/></Tempo></Mixer></MasterTrack></LiveSet></Ableton>";
        let b = gz(als_xml);
        assert_eq!(id(&b, "a.als"), "als");
        assert_eq!(id(&b, "a.gz"), "als");
        let doc = open("a.als", &b);
        assert_eq!(doc.summary, "Ableton Live set · 2 tracks · 124.5 BPM · Ableton Live 11.3");
        assert_eq!(rows(&doc), [["1", "midi", "Keys"], ["2", "audio", "Vox"]]);

        let b = gz(
            "<?xml version=\"1.0\"?><rosegarden-data version=\"4-0.9\"><composition compositionDefaultTempo=\"9000000\"><track id=\"0\" label=\"Flute\" muted=\"false\"/><track id=\"1\" label=\"Oboe\" muted=\"true\"/><metadata><property name=\"Title\" value=\"Duo\"/></metadata></composition><segment track=\"0\"/><segment track=\"0\"/></rosegarden-data>",
        );
        assert_eq!(id(&b, "a.rg"), "rg");
        let doc = open("a.rg", &b);
        assert_eq!(doc.summary, "Rosegarden composition · 2 tracks · 2 segments · 90 BPM");
        assert_eq!(meta(&doc, "title"), "Duo");
        assert_eq!(rows(&doc), [["1", "Flute", "2", ""], ["2", "Oboe", "0", "muted"]]);

        let b = gz(
            "<?xml version=\"1.0\"?><PremiereData Version=\"3\"><Sequence ObjectUID=\"a\"><Node><Name>no</Name></Node><Name>Main cut</Name></Sequence><BinProjectItem><ProjectItem><Name>Footage</Name></ProjectItem></BinProjectItem><ClipProjectItem><ProjectItem><Name>shot.mov</Name></ProjectItem></ClipProjectItem></PremiereData>",
        );
        assert_eq!(id(&b, "a.prproj"), "prproj");
        let doc = open("a.prproj", &b);
        assert_eq!(doc.summary, "Premiere Pro project · 1 sequence · 2 bin items");
        assert_eq!(rows(&doc), [["1", "sequence", "Main cut"], ["2", "bin", "Footage"], ["3", "item", "shot.mov"]]);
        // Any gzip under the name is still read by this reader, and says why it cannot.
        assert_eq!(id(&gz("plain"), "a.als"), "als");
        assert_eq!(id(&gz("plain"), "a.gz"), "gzip");
    }

    #[test]
    fn an_fl_studio_project_reads_its_events() {
        let mut events = vec![199, 7];
        events.extend(b"20.8.3\0");
        events.extend([194, 10]);
        events.extend("Beat\0".encode_utf16().flat_map(u16::to_le_bytes));
        events.extend([156]);
        events.extend(140_000u32.to_le_bytes());
        events.extend([0, 1, 193, 6]);
        events.extend(b"Intro\0");
        events.extend([196, 9]);
        events.extend(b"kick.wav\0");
        let b =
            [b"FLhd\x06\0\0\0\0\0\x03\0\x60\0FLdt".as_slice(), &(events.len() as u32).to_le_bytes(), &events].concat();
        assert_eq!(id(&b, "a.flp"), "flp");
        let doc = open("a.flp", &b);
        assert_eq!(doc.summary, "FL Studio project · Beat · 140 BPM · FL Studio 20.8.3 · 2 named parts");
        assert_eq!((meta(&doc, "channels"), meta(&doc, "resolution")), ("3", "96 ticks a quarter note"));
        assert_eq!(rows(&doc), [["1", "pattern", "Intro"], ["2", "sample", "kick.wav"]]);
    }

    #[test]
    fn text_projects_are_read_line_by_line() {
        let b = b"<REAPER_PROJECT 0.1 \"7.11/linux-x86_64\" 1700000000\n  TEMPO 98.5 6 8\n  SAMPLERATE 48000 0 0\n  <TRACK {A}\n    NAME \"Lead vox\"\n    <ITEM\n      NAME take1\n      <SOURCE WAVE\n        FILE \"a.wav\"\n      >\n    >\n  >\n  <TRACK {B}\n    NAME Drums\n  >\n>\n";
        assert_eq!(id(b, "a.rpp"), "rpp");
        assert_eq!(id(b, "a.txt"), "rpp");
        let doc = open("a.rpp", b);
        assert_eq!(doc.summary, "REAPER project · 2 tracks · 1 item · 98.5 BPM");
        assert_eq!(
            (meta(&doc, "time"), meta(&doc, "sample rate"), meta(&doc, "written by")),
            ("6/8", "48000 Hz", "REAPER 7.11/linux-x86_64")
        );
        assert_eq!(rows(&doc), [["1", "Lead vox", "1"], ["2", "Drums", "0"]]);

        let b = b"TITLE: Reel One\nFCM: NON-DROP FRAME\n\n001  AX       V     C        00:00:01:00 00:00:05:00 01:00:00:00 01:00:04:00\n* FROM CLIP NAME: shot one.mov\n002  B7       AA/V  D    030 00:00:00:00 00:00:02:00 01:00:04:00 01:00:06:00\n";
        assert_eq!(id(b, "a.edl"), "edl");
        assert_eq!(id(b, "a.txt"), "edl");
        let doc = open("a.edl", b);
        assert_eq!(doc.summary, "Edit decision list · Reel One · 2 events · non-drop frame");
        let r = rows(&doc);
        assert_eq!(
            r[0],
            ["001", "AX", "V", "C", "00:00:01:00", "00:00:05:00", "01:00:00:00", "01:00:04:00", "shot one.mov"]
        );
        assert_eq!((r[1][2].as_str(), r[1][3].as_str(), r[1][8].as_str()), ("AA/V", "D 030", ""));

        let b = b"!NoteWorthyComposer(2.751)\n|SongInfo|Title:\"Hymn\"|Author:\"Ada\"\n|AddStaff|Name:\"Soprano\"\n|StaffInstrument|Name:\"Choir Aahs\"|Patch:52\n|Tempo|Tempo:72\n|Note|Dur:4th|Pos:0\n|Bar\n|Bar\n|AddStaff|Name:\"Bass\"\n!NoteWorthyComposer-End\n";
        assert_eq!(id(b, "a.nwctxt"), "nwctxt");
        let doc = open("a.nwctxt", b);
        assert_eq!(doc.summary, "NoteWorthy Composer score · Hymn — Ada · 2 staves");
        assert_eq!(meta(&doc, "tempo"), "72 BPM");
        assert_eq!(rows(&doc), [["1", "Soprano", "Choir Aahs", "2"], ["2", "Bass", "", "0"]]);
    }

    #[test]
    fn audacity_projects_say_their_tracks_or_their_header() {
        let b = b"<?xml version=\"1.0\"?><project xmlns=\"http://audacity.sourceforge.net/xml/\" projname=\"a_data\" audacityversion=\"2.4.2\" rate=\"44100.0\"><tags><tag name=\"TITLE\" value=\"Demo\"/></tags><wavetrack name=\"Guitar\" channel=\"0\" rate=\"44100\"/><wavetrack name=\"Guitar\" channel=\"1\" rate=\"44100\"/><labeltrack name=\"Marks\" numlabels=\"3\"/></project>";
        assert_eq!(id(b, "a.aup"), "aup");
        let doc = open("a.aup", b);
        assert_eq!(doc.summary, "Audacity project · Demo · 3 tracks");
        assert_eq!((meta(&doc, "written by"), meta(&doc, "sample rate")), ("Audacity 2.4.2", "44100 Hz"));
        let r = rows(&doc);
        assert_eq!(r[0], ["1", "sound", "Guitar", "44100 Hz", "left"]);
        assert_eq!(r[2], ["3", "labels", "Marks", "", "3 labels"]);

        let mut b = b"SQLite format 3\0".to_vec();
        b.resize(100, 0);
        b[16..18].copy_from_slice(&4096u16.to_be_bytes());
        b[28..32].copy_from_slice(&7u32.to_be_bytes());
        b[60..64].copy_from_slice(&[3, 1, 0, 0]);
        b[68..72].copy_from_slice(b"AUDY");
        assert_eq!(id(&b, "a.aup3"), "aup3");
        assert_eq!(id(&b, "a.db"), "aup3");
        let doc = open("a.aup3", &b);
        assert!(
            doc.summary.starts_with("Audacity 3 project · project format 3.1.0 · its database header's facts"),
            "{}",
            doc.summary
        );
        assert_eq!(meta(&doc, "pages"), "7 of 4.0 KB");
    }

    #[test]
    fn lmms_hydrogen_and_ardour_list_their_tracks() {
        let x = "<?xml version=\"1.0\"?><!DOCTYPE lmms-project><lmms-project version=\"1.0\" creator=\"LMMS\" creatorversion=\"1.2.2\" type=\"song\"><head bpm=\"140\" timesig_numerator=\"4\" timesig_denominator=\"4\"/><song><trackcontainer type=\"song\"><track name=\"Lead\" type=\"0\" muted=\"0\"/><track name=\"Beat\" type=\"1\" muted=\"1\"><bbtrack><trackcontainer><track name=\"inner\" type=\"0\"/></trackcontainer></bbtrack></track></trackcontainer></song></lmms-project>";
        assert_eq!(id(x.as_bytes(), "a.mmp"), "mmp");
        let doc = open("a.mmp", x.as_bytes());
        assert_eq!(doc.summary, "LMMS project · 2 tracks · 140 BPM");
        assert_eq!((meta(&doc, "time"), meta(&doc, "written by")), ("4/4", "LMMS 1.2.2"));
        assert_eq!(rows(&doc), [["1", "Lead", "instrument", ""], ["2", "Beat", "pattern", "muted"]]);
        // Compressed: the length, then a zlib stream.
        use std::io::Write as _;
        let mut e =
            flate2::write::ZlibEncoder::new((x.len() as u32).to_be_bytes().to_vec(), flate2::Compression::default());
        e.write_all(x.as_bytes()).unwrap();
        let z = e.finish().unwrap();
        assert_eq!(id(&z, "a.mmpz"), "mmpz");
        assert_eq!(rows(&open("a.mmpz", &z)).len(), 2);

        let b = b"<?xml version=\"1.0\"?><song><version>1.2</version><bpm>110</bpm><name>Groove</name><author>Ada</author><instrumentList><instrument><id>0</id><name>Kick</name></instrument></instrumentList><patternList><pattern><name>Verse</name></pattern></patternList></song>";
        assert_eq!(id(b, "a.h2song"), "h2song");
        let doc = open("a.h2song", b);
        assert_eq!(doc.summary, "Hydrogen song · Groove — Ada · 1 instrument · 1 pattern · 110 BPM");
        assert_eq!(rows(&doc), [["1", "instrument", "Kick"], ["2", "pattern", "Verse"]]);

        let b = b"<?xml version=\"1.0\"?><Session version=\"7003\" name=\"Live\" sample-rate=\"48000\"><ProgramVersion modified-with=\"Ardour 8.4\"/><Sources><Source name=\"a.wav\"/></Sources><Routes><Route name=\"Master\" default-type=\"audio\"><PresentationInfo flags=\"MasterOut\"/></Route><Route name=\"Gtr\" default-type=\"audio\"/></Routes><TempoMap><Tempo npm=\"100\"/></TempoMap></Session>";
        assert_eq!(id(b, "a.ardour"), "ardour");
        let doc = open("a.ardour", b);
        assert_eq!(doc.summary, "Ardour session · Live · 2 routes · 100 BPM");
        assert_eq!(rows(&doc)[0], ["1", "Master", "audio", "MasterOut"]);
    }

    #[test]
    fn video_projects_list_their_clips() {
        let b = b"<?xml version=\"1.0\"?><mlt version=\"7.22.0\" title=\"Cut\" producer=\"main_bin\"><profile width=\"1920\" height=\"1080\" frame_rate_num=\"30000\" frame_rate_den=\"1001\"/><chain id=\"chain0\" in=\"00:00:00.000\" out=\"00:00:09.000\"><property name=\"resource\">shot.mp4</property><property name=\"mlt_service\">avformat-novalidate</property><property name=\"kdenlive:clipname\">Shot</property></chain><producer id=\"black\" in=\"0\" out=\"500\"><property name=\"resource\">black</property><property name=\"mlt_service\">color</property></producer><playlist id=\"main_bin\"><property name=\"kdenlive:docproperties.kdenliveversion\">23.08.4</property></playlist><playlist id=\"playlist0\"/><tractor id=\"t\"/></mlt>";
        assert_eq!(id(b, "a.kdenlive"), "mlt");
        assert_eq!(id(b, "a.mlt"), "mlt");
        let doc = open("a.kdenlive", b);
        assert_eq!(doc.summary, "MLT video project · Cut · 1920 × 1080 at 29.97 frames a second · 2 clips · 1 track");
        assert_eq!(meta(&doc, "kdenlive"), "23.08.4");
        assert_eq!(
            rows(&doc)[0],
            ["1", "chain0", "Shot", "avformat-novalidate", "shot.mp4", "00:00:00.000", "00:00:09.000"]
        );

        let b = b"<?xml version=\"1.0\"?><!DOCTYPE fcpxml><fcpxml version=\"1.10\"><resources><format id=\"r1\" name=\"FFVideoFormat1080p25\" width=\"1920\" height=\"1080\"/><asset id=\"r2\" name=\"clip\" duration=\"250/25s\"><media-rep src=\"file:///clip.mov\"/></asset></resources><library><event name=\"Day 1\"><project name=\"Edit\"><sequence duration=\"7500/25s\" format=\"r1\"/></project></event></library></fcpxml>";
        assert_eq!(id(b, "a.fcpxml"), "fcpxml");
        let doc = open("a.fcpxml", b);
        assert_eq!(doc.summary, "Final Cut Pro XML · 1 project · 1 asset");
        assert_eq!(meta(&doc, "events"), "Day 1");
        let r = rows(&doc);
        assert_eq!(r[0], ["1", "project", "Edit", "5:00.000", "FFVideoFormat1080p25 1920 × 1080"]);
        assert_eq!(r[1], ["2", "asset", "clip", "0:10.000", "file:///clip.mov"]);

        let b = br#"{"version":{"openshot-qt":"3.1.1"},"fps":{"num":24,"den":1},"width":1280,"height":720,"sample_rate":44100,"channels":2,"layers":[{"number":1}],"files":[{"path":"a.mp4"}],"clips":[{"title":"a.mp4","layer":1,"position":1.5,"start":0,"end":4}]}"#;
        assert_eq!(id(b, "a.osp"), "osp");
        assert_eq!(id(b, "a.json"), "osp");
        let doc = open("a.osp", b);
        assert_eq!(doc.summary, "OpenShot project · 1280 × 720 at 24 frames a second · 1 clip · 1 layer");
        assert_eq!(rows(&doc), [["1", "a.mp4", "1", "0:01.500", "0:04.000"]]);
    }

    #[test]
    fn a_finale_document_says_its_metadata() {
        let meta_xml = b"<?xml version=\"1.0\"?><metadata><fileInfo><title>Sonata</title><composer>Ada</composer><pageCount>4</pageCount></fileInfo></metadata>";
        let z = stored_members(&[
            ("mimetype", b"application/vnd.makemusic.notation"),
            ("NotationMetadata.xml", meta_xml),
            ("score.dat", b"\0\0"),
        ]);
        assert_eq!(id(&z, "a.musx"), "musx");
        let doc = open("a.musx", &z);
        assert!(doc.summary.starts_with("Finale document · Sonata · its metadata member's fields"), "{}", doc.summary);
        assert_eq!((meta(&doc, "composer"), meta(&doc, "pageCount")), ("Ada", "4"));
    }

    #[test]
    fn hostile_bytes_never_panic() {
        let samples: [&[u8]; 12] = [
            b"",
            b"\xff",
            b"FLhd\xff\xff\xff\xffFLdt\xff\xff\xff\xff\xc0\xff\xff\xff\xff\xff\xff",
            b"FLhd\x06\0\0\0\0\0\0\0\0\0FLdt\0\0\0\0\xc7\x80\x80\x80\x80\x80\x80",
            b"\xffFICHIER GUITAR PRO v5.00\0\0\0\0\0\0\0\xff\xff\xff\xff\xff",
            b"ptab\0\0\0\0\xff\xff\xff",
            b"PK\x03\x04",
            b"\x1f\x8b\x08\0\0\0\0\0",
            b"<score-partwise><part-list><score-part/><part><measure><attributes><key><fifths>99</fifths>",
            b"<REAPER_PROJECT\n>\n>\n>\nNAME\nTEMPO\n<ITEM\n",
            b"TITLE:\n1 2 3\n* FROM CLIP NAME: x\n001 A V C 00:00:00:00 00:00:00:00 00:00:00:00\n",
            b"{\"fps\":{\"den\":0},\"clips\":[{\"position\":1e308,\"end\":-1e308}],\"width\":1}",
        ];
        for s in samples {
            for id in IDS {
                _ = parse(id, s).unwrap();
            }
            _ = aup3(s);
            _ = magic(s);
            _ = text(&String::from_utf8_lossy(s));
            for id in ["xml", "gzip", "sqlite", "json", "epub"] {
                _ = refine(id, s);
            }
        }
        assert!(parse("srt", b"").is_none());
    }
}
