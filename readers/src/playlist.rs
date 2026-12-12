//! Playlists and CUE sheets: a table of entries, each with its title,
//! length and location. Each parser is a pure function over the file's
//! text; the helpers a text or XML format needs are shared with the
//! scores and projects (`score.rs`).

use crate::mxml::{self, Ev};
use crate::schema::{Body, Doc, ROW_CAP};
use crate::sig::Hit;
use crate::{registry, util};
use std::path::Path;

/// The most of a playlist or project file that is read: past it the
/// view says it was cut.
const CAP: usize = 64 << 20;

// ── what every reader here hands back ───────────────────────────────────

/// What a parser found: facts for the summary line, meta lines, the
/// body and notes.
#[derive(Default, Debug)]
pub(crate) struct View {
    pub facts: Vec<String>,
    pub meta: Vec<(String, String)>,
    pub body: Body,
    pub notes: Vec<String>,
}

impl View {
    /// Keep a meta line when it says something.
    pub fn meta(&mut self, k: &str, v: impl AsRef<str>) {
        let v = v.as_ref().trim();
        if !v.is_empty() && !self.meta.iter().any(|m| m.0 == k) {
            self.meta.push((k.into(), v.into()));
        }
    }

    /// The meta line `k`, or nothing.
    pub fn get(&self, k: &str) -> &str {
        self.meta.iter().find(|m| m.0 == k).map_or("", |m| &m.1)
    }

    /// The body as a table: columns no row fills are dropped, rows past
    /// the row cap are counted and not kept.
    pub fn table(&mut self, columns: &[&str], mut rows: Vec<Vec<String>>) {
        let total = rows.len();
        rows.truncate(ROW_CAP);
        let used: Vec<bool> =
            (0..columns.len()).map(|i| rows.iter().any(|r| r.get(i).is_some_and(|c| !c.is_empty()))).collect();
        let pick = |i: &usize| used[*i] || total == 0;
        let columns = (0..columns.len()).filter(pick).map(|i| columns[i].to_string()).collect();
        let rows = rows
            .into_iter()
            .map(|r| r.into_iter().enumerate().filter(|(i, _)| used.get(*i) == Some(&true)).map(|(_, c)| c).collect())
            .collect();
        self.body = Body::Table { columns, rows, total, mono: false };
    }
}

/// The document of `view` for the file at `path`, of format `id`.
pub(crate) fn finish(path: &Path, id: &str, size: u64, view: View) -> Doc {
    let fmt = registry::by_id(id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let mut doc = fmt.doc(path).meta("size", util::size(size));
    for (k, v) in &view.meta {
        doc = doc.meta(k, v);
    }
    let mut facts = vec![fmt.label().to_string()];
    facts.extend(view.facts.into_iter().filter(|f| !f.is_empty()));
    doc.notes.extend(view.notes);
    doc.summary(facts.join(" · ")).body(view.body)
}

/// The file's bytes, at most [`CAP`] of them, and a note when it was cut.
pub(crate) fn load(path: &Path) -> Result<(Vec<u8>, u64, Option<String>), String> {
    crate::file(path)?;
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let bytes = util::head(path, size, CAP)?;
    let cut = ((bytes.len() as u64) < size)
        .then(|| format!("the file is {}: its first {} are read", util::size(size), util::size(bytes.len() as u64)));
    Ok((bytes, size, cut))
}

/// Bytes as text: decoded by their byte order mark or as UTF-8, with
/// plain line ends.
pub(crate) fn text_of(bytes: &[u8]) -> String {
    util::lf(&util::decode(bytes).0)
}

/// Milliseconds as `m:ss.mmm` (`h:mm:ss.mmm` from an hour on).
pub(crate) fn clock(ms: u64) -> String {
    let (h, m, s, f) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    if h > 0 { format!("{h}:{m:02}:{s:02}.{f:03}") } else { format!("{m}:{s:02}.{f:03}") }
}

/// A length for a cell: `1:02`, or nothing when it is not known.
fn length(ms: u64) -> String {
    if ms > 0 { util::duration(ms) } else { String::new() }
}

/// A count of entries and their whole length, for the summary line.
fn counted(view: &mut View, n: usize, one: &str, many: &str, ms: u64) {
    view.facts.push(util::counted(n, one, many));
    view.meta("entries", n.to_string());
    if ms > 0 {
        view.facts.push(util::duration(ms));
        view.meta("duration", util::duration(ms));
    }
}

// ── a small XML tree ────────────────────────────────────────────────────

/// One XML element: its name without a prefix, its attributes, its own
/// text and its children. Names compare without case (ASX is written
/// either way).
#[derive(Default, Debug)]
pub(crate) struct El {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub text: String,
    pub kids: Vec<El>,
}

/// The most elements a tree keeps, and how deep it goes: past either the
/// rest of the document is not kept.
const NODES: usize = 400_000;
const DEPTH: usize = 64;

/// A tag's attributes: each name without its prefix, its value read.
pub(crate) fn attrs(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = raw;
    while let Some(eq) = rest.find('=') {
        let key = mxml::local(rest[..eq].trim());
        let after = rest[eq + 1..].trim_start();
        let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else { break };
        let Some(end) = after[1..].find(quote) else { break };
        out.push((key.to_string(), mxml::unescape(&after[1..1 + end]).into_owned()));
        rest = &after[end + 2..];
    }
    out
}

/// The document as a tree under a nameless root.
pub(crate) fn tree(xml: &str) -> El {
    let mut stack = vec![El::default()];
    let (mut nodes, mut skip) = (0usize, 0usize);
    let close = |stack: &mut Vec<El>| {
        if stack.len() > 1 {
            let el = stack.pop().unwrap();
            stack.last_mut().unwrap().kids.push(el);
        }
    };
    for ev in mxml::events(xml) {
        match ev {
            Ev::Open(_, _, closed) if skip > 0 || stack.len() >= DEPTH || nodes >= NODES => {
                skip += usize::from(!closed);
            }
            Ev::Open(name, raw, closed) => {
                nodes += 1;
                stack.push(El { name: mxml::local(name).to_string(), attrs: attrs(raw), ..El::default() });
                if closed {
                    close(&mut stack);
                }
            }
            Ev::Close(_) if skip > 0 => skip -= 1,
            Ev::Close(_) => close(&mut stack),
            Ev::Text(t) if skip == 0 => stack.last_mut().unwrap().text.push_str(&t),
            Ev::Text(_) => {}
        }
    }
    while stack.len() > 1 {
        close(&mut stack);
    }
    stack.pop().unwrap_or_default()
}

impl El {
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    /// The attribute `k`, or nothing.
    pub fn at(&self, k: &str) -> &str {
        self.attrs.iter().find(|a| a.0.eq_ignore_ascii_case(k)).map_or("", |a| a.1.trim())
    }

    /// The children named `name`.
    pub fn kids<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a El> {
        self.kids.iter().filter(move |k| k.is(name))
    }

    pub fn kid(&self, name: &str) -> Option<&El> {
        self.kids.iter().find(|k| k.is(name))
    }

    /// The text of the child `name`, or nothing.
    pub fn txt(&self, name: &str) -> &str {
        self.kid(name).map_or("", |k| k.text.trim())
    }

    /// Every element under this one named `name`, in document order.
    pub fn all<'a>(&'a self, name: &str, out: &mut Vec<&'a El>) {
        for k in &self.kids {
            if k.is(name) {
                out.push(k);
            }
            k.all(name, out);
        }
    }

    /// The first element under this one named `name`.
    pub fn find(&self, name: &str) -> Option<&El> {
        self.kids.iter().find_map(|k| if k.is(name) { Some(k) } else { k.find(name) })
    }
}

/// The first tag of a text: its name in lowercase without a prefix, and
/// its raw attributes. Only the first 64 KB are looked at.
pub(crate) fn root(text: &str) -> Option<(String, &str)> {
    let mut end = text.len().min(64 << 10);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    mxml::events(&text[..end]).take(64).find_map(|ev| match ev {
        Ev::Open(name, raw, _) => Some((mxml::local(name).to_ascii_lowercase(), raw)),
        _ => None,
    })
}

// ── detection ───────────────────────────────────────────────────────────

/// By signature: none of these formats has one of its own.
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// A closer look at what the core named `id`: an XML playlist by its
/// root, a PLS in an INI, an M3U without its first line, a JSON XSPF, an
/// AIMP list behind its byte order mark.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    let cut = &head[..head.len().min(64 << 10)];
    match id {
        "xml" => xml(&String::from_utf8_lossy(cut)),
        "ini" => String::from_utf8_lossy(cut)
            .trim_start()
            .get(..10)
            .is_some_and(|s| s.eq_ignore_ascii_case("[playlist]"))
            .then_some(("pls", "its [playlist] section")),
        "json" => {
            let t = String::from_utf8_lossy(cut);
            (t.trim_start().starts_with('{') && t.contains("\"playlist\"") && t.contains("\"track\""))
                .then_some(("jspf", "a JSON playlist with its tracks"))
        }
        "txt" => {
            let t = text_of(cut);
            let t = t.trim_start();
            if t.starts_with("#EXTINF") { Some(("m3u", "its #EXTINF lines")) } else { text(t).map(|(hit, _)| hit) }
        }
        _ => None,
    }
}

/// An XML playlist, by its first tag.
fn xml(text: &str) -> Option<Hit> {
    let (name, raw) = root(text)?;
    // A tag cut right after its `<` has no name.
    let first = name.chars().next()?;
    let lead = text.get(..text.find(&format!("<{first}")).unwrap_or(0)).unwrap_or("");
    match name.as_str() {
        "playlist" if raw.contains("xspf.org") => Some(("xspf", "an XSPF playlist element")),
        "asx" => Some(("asx", "an ASX element")),
        "winampxml" => Some(("b4s", "a WinampXML element")),
        "smil" if lead.contains("<?wpl") || lead.contains("<?zpl") || text.trim_start().starts_with("<?wpl") => {
            Some(("wpl", "a Windows Media playlist"))
        }
        "smil" if text.trim_start().starts_with("<?zpl") => Some(("wpl", "a Zune playlist")),
        "smil" => Some(("smil", "a SMIL element")),
        _ => None,
    }
}

/// A text with no core lead: an XML playlist with no declaration, a CUE
/// sheet, a player's own list, a list of stream addresses.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    if text.starts_with('<') {
        return xml(text).map(|hit| (hit, false));
    }
    let first = text.lines().next().unwrap_or("").trim();
    if first == "DAUMPLAYLIST" {
        return Some((("dpl", "its DAUMPLAYLIST line"), false));
    }
    if first == "MPCPLAYLIST" {
        return Some((("mpcpl", "its MPCPLAYLIST line"), false));
    }
    if first == "#-----SUMMARY-----#" {
        return Some((("aimppl4", "its summary section"), false));
    }
    let lines = || text.lines().take(400).map(str::trim).filter(|l| !l.is_empty());
    // A CUE sheet: a track of a known kind and an index under it.
    let track = lines().any(|l| {
        let mut w = l.split_whitespace();
        w.next() == Some("TRACK") && w.nth(1).is_some_and(|k| k == "AUDIO" || k.starts_with("MODE") || k == "CDG")
    });
    if track && lines().any(|l| l.starts_with("INDEX 0")) {
        return Some((("cue", "its TRACK and INDEX lines"), false));
    }
    // A RealAudio metafile: nothing but addresses, one of them a stream's.
    let stream = |l: &str| l.starts_with("rtsp://") || l.starts_with("pnm://") || l.starts_with("rtmp://");
    let url = |l: &str| stream(l) || l.starts_with("http://") || l.starts_with("https://") || l.starts_with('#');
    if lines().all(url) && lines().any(stream) {
        return Some((("ram", "a list of stream addresses"), true));
    }
    None
}

/// A ZIP is no playlist.
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

// ── reading ─────────────────────────────────────────────────────────────

/// Read a playlist or a CUE sheet: `None` when `id` is neither.
pub fn read(path: &Path, id: &str) -> Option<Result<Doc, String>> {
    let parse: fn(&str) -> View = match id {
        "m3u" => m3u,
        "cue" => cue,
        "pls" => pls,
        "xspf" => xspf,
        "asx" => asx,
        "wpl" => wpl,
        "b4s" => b4s,
        "smil" => smil,
        "ram" => ram,
        "dpl" => dpl,
        "mpcpl" => mpcpl,
        "aimppl4" => aimppl,
        "jspf" => jspf,
        _ => return None,
    };
    Some(load(path).map(|(bytes, size, cut)| {
        let mut view = parse(&text_of(&bytes));
        view.notes.extend(cut);
        finish(path, id, size, view)
    }))
}

/// The entries of a simple playlist as a table: `(title, artist, album,
/// milliseconds, location)` each.
fn entries(view: &mut View, items: Vec<[String; 5]>, ms: Vec<u64>) {
    let total = ms.iter().sum();
    counted(view, items.len(), "entry", "entries", total);
    let rows = items
        .into_iter()
        .enumerate()
        .map(|(i, [title, artist, album, len, at])| vec![(i + 1).to_string(), title, artist, album, len, at])
        .collect();
    view.table(&["#", "title", "artist", "album", "length", "location"], rows);
}

/// `KEY=value,KEY="quoted, value"`: an HLS tag's attributes.
fn attr_list(s: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some((key, after)) = rest.split_once('=') {
        let (value, next) = match after.strip_prefix('"') {
            Some(q) => match q.split_once('"') {
                Some((v, n)) => (v, n.trim_start_matches(',')),
                None => (q, ""),
            },
            None => after.split_once(',').unwrap_or((after, "")),
        };
        out.push((key.trim(), value.trim()));
        rest = next;
    }
    out
}

fn pick<'a>(attrs: &[(&str, &'a str)], key: &str) -> &'a str {
    attrs.iter().find(|a| a.0 == key).map_or("", |a| a.1)
}

/// Seconds written as a number, in milliseconds: nothing for a negative
/// or a missing one (`-1` is "not known").
fn secs(s: &str) -> u64 {
    s.trim().parse::<f64>().ok().filter(|v| *v > 0.0 && v.is_finite()).map_or(0, |v| (v * 1000.0).round() as u64)
}

/// M3U: one location a line, each after its `#EXTINF` length and title.
/// A list with `#EXT-X-` tags is an HLS playlist.
fn m3u(text: &str) -> View {
    if text.lines().any(|l| l.starts_with("#EXT-X-")) {
        return hls(text);
    }
    let mut view = View::default();
    let (mut items, mut lens) = (Vec::new(), Vec::new());
    let (mut title, mut ms) = (String::new(), 0);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let (len, name) = rest.split_once(',').unwrap_or((rest, ""));
            // The length may carry attributes after it (`-1 tvg-id="…"`).
            ms = secs(len.split_whitespace().next().unwrap_or(""));
            title = name.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("#PLAYLIST:") {
            view.meta("playlist", rest);
        } else if let Some(rest) = line.strip_prefix("#EXTALB:") {
            view.meta("album", rest);
        } else if let Some(rest) = line.strip_prefix("#EXTART:") {
            view.meta("artist", rest);
        } else if !line.starts_with('#') {
            // `Artist - Title` is the convention, not a rule: it stays whole.
            items.push([std::mem::take(&mut title), String::new(), String::new(), length(ms), line.to_string()]);
            lens.push(std::mem::take(&mut ms));
        }
    }
    entries(&mut view, items, lens);
    view
}

/// An HLS playlist: a master one lists its variants and renditions, a
/// media one its segments.
fn hls(text: &str) -> View {
    let mut view = View::default();
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let tag = |name: &str| lines.iter().find_map(|l| l.strip_prefix(name)?.strip_prefix(':'));
    view.meta("version", tag("#EXT-X-VERSION").unwrap_or(""));
    if lines.iter().any(|l| l.starts_with("#EXT-X-STREAM-INF") || l.starts_with("#EXT-X-MEDIA:")) {
        let mut rows = Vec::new();
        let mut pending: Option<Vec<String>> = None;
        let (mut variants, mut renditions) = (0, 0);
        let kbps = |a: &[(&str, &str)]| {
            pick(a, "BANDWIDTH").parse::<u64>().map_or(String::new(), |b| format!("{} kbps", b.div_ceil(1000)))
        };
        for line in &lines {
            let (kind, rest) = match line.split_once(':') {
                Some((k @ ("#EXT-X-STREAM-INF" | "#EXT-X-I-FRAME-STREAM-INF" | "#EXT-X-MEDIA"), rest)) => (k, rest),
                _ => {
                    if !line.starts_with('#')
                        && let Some(mut row) = pending.take()
                    {
                        row.push(line.to_string());
                        rows.push(row);
                    }
                    continue;
                }
            };
            let a = attr_list(rest);
            let own = |k: &str| pick(&a, k).to_string();
            if kind == "#EXT-X-MEDIA" {
                renditions += 1;
                let (kind, group, name, lang) =
                    (own("TYPE").to_lowercase(), own("GROUP-ID"), own("NAME"), own("LANGUAGE"));
                rows.push(vec![
                    kind,
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    group,
                    name,
                    lang,
                    own("URI"),
                ]);
            } else {
                variants += 1;
                let group = [own("AUDIO"), own("SUBTITLES")].into_iter().filter(|g| !g.is_empty()).collect::<Vec<_>>();
                let stream = kind == "#EXT-X-STREAM-INF";
                let mut row = vec![
                    if stream { "variant" } else { "I-frame variant" }.to_string(),
                    own("RESOLUTION").replace('x', " × "),
                    kbps(&a),
                    own("CODECS"),
                    own("FRAME-RATE"),
                    group.join(", "),
                    own("NAME"),
                    String::new(),
                ];
                if stream {
                    // Its address is the next line that is no tag.
                    pending = Some(row);
                } else {
                    row.push(own("URI"));
                    rows.push(row);
                }
            }
        }
        rows.extend(pending.map(|mut row| {
            row.push(String::new());
            row
        }));
        view.facts.push("HLS master playlist".into());
        view.facts.push(util::counted(variants, "variant", "variants"));
        if renditions > 0 {
            view.facts.push(util::counted(renditions, "rendition", "renditions"));
        }
        view.meta("kind", "HLS master playlist");
        view.meta("variants", variants.to_string());
        view.meta("renditions", renditions.to_string());
        let rows = rows
            .into_iter()
            .enumerate()
            .map(|(i, mut r)| {
                r.insert(0, (i + 1).to_string());
                r
            })
            .collect();
        view.table(
            &["#", "kind", "resolution", "bitrate", "codecs", "frame rate", "group", "name", "language", "location"],
            rows,
        );
        return view;
    }
    let (mut rows, mut total) = (Vec::new(), 0u64);
    let (mut ms, mut range, mut note) = (0u64, String::new(), Vec::new());
    for line in &lines {
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let (len, title) = rest.split_once(',').unwrap_or((rest, ""));
            ms = secs(len);
            note.extend((!title.trim().is_empty()).then(|| title.trim().to_string()));
        } else if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            range = rest.to_string();
        } else if *line == "#EXT-X-DISCONTINUITY" {
            note.push("discontinuity".into());
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            // The method only: a key's address or value is not shown.
            view.meta("encryption", pick(&attr_list(rest), "METHOD"));
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            view.meta("initialization", pick(&attr_list(rest), "URI"));
        } else if !line.starts_with('#') {
            total += ms;
            let len = if ms > 0 { format!("{:.3} s", ms as f64 / 1000.0) } else { String::new() };
            rows.push(vec![
                (rows.len() + 1).to_string(),
                len,
                line.to_string(),
                std::mem::take(&mut range),
                note.join(", "),
            ]);
            (ms, note) = (0, Vec::new());
        }
    }
    let kind = match (tag("#EXT-X-PLAYLIST-TYPE"), lines.contains(&"#EXT-X-ENDLIST")) {
        (Some("VOD"), _) | (_, true) => "on demand (its end is marked)",
        (Some("EVENT"), _) => "an event (segments are added)",
        _ => "live (no end marked)",
    };
    view.meta("kind", format!("HLS media playlist, {kind}"));
    view.meta("target duration", tag("#EXT-X-TARGETDURATION").map_or(String::new(), |t| format!("{t} s")));
    view.meta("first sequence number", tag("#EXT-X-MEDIA-SEQUENCE").unwrap_or(""));
    view.facts.push("HLS media playlist".into());
    view.facts.push(util::counted(rows.len(), "segment", "segments"));
    view.meta("segments", rows.len().to_string());
    if total > 0 {
        view.facts.push(util::duration(total));
        view.meta("duration", util::duration(total));
    }
    view.facts.push(kind.split(' ').take(if kind.starts_with("on") { 2 } else { 1 }).collect::<Vec<_>>().join(" "));
    view.table(&["#", "length", "location", "byte range", "note"], rows);
    view
}

/// A line's words, a quoted one whole.
pub(crate) fn words(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line.trim();
    while !rest.is_empty() {
        let (word, next) = match rest.strip_prefix('"') {
            Some(q) => q.split_once('"').unwrap_or((q, "")),
            None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
        };
        out.push(word);
        rest = next.trim_start();
    }
    out
}

/// A CUE time `mm:ss:ff` (75 frames a second), in milliseconds.
fn frames(s: &str) -> Option<u64> {
    let mut p = s.split(':').map(|p| p.parse::<u64>().ok());
    let (m, s, f) = (p.next()??, p.next()??, p.next()??);
    m.checked_mul(60_000)?.checked_add(s.checked_mul(1000)?)?.checked_add(f.checked_mul(1000)? / 75)
}

/// A CUE sheet: each track with its title, performer, start, the length
/// to the next track of its file, and that file.
fn cue(text: &str) -> View {
    #[derive(Default)]
    struct Track {
        n: String,
        kind: String,
        title: String,
        performer: String,
        file: String,
        start: Option<u64>,
        before: Option<u64>,
        pregap: Option<u64>,
    }
    let mut view = View::default();
    let (mut tracks, mut file, mut files) = (Vec::<Track>::new(), String::new(), 0usize);
    for line in text.lines() {
        let w = words(line);
        let (Some(cmd), arg) = (w.first().map(|c| c.to_ascii_uppercase()), w.get(1).copied().unwrap_or("")) else {
            continue;
        };
        let rest = || w.get(1..).unwrap_or(&[]).join(" ");
        match (cmd.as_str(), tracks.last_mut()) {
            ("FILE", _) => {
                file = arg.to_string();
                files += 1;
            }
            ("TRACK", _) => tracks.push(Track {
                n: arg.to_string(),
                kind: w.get(2).copied().unwrap_or("").to_string(),
                file: file.clone(),
                ..Track::default()
            }),
            ("TITLE", Some(t)) => t.title = rest(),
            ("PERFORMER", Some(t)) => t.performer = rest(),
            ("INDEX", Some(t)) if arg.parse() == Ok(0) => t.before = w.get(2).and_then(|t| frames(t)),
            ("INDEX", Some(t)) if arg.parse() == Ok(1) => t.start = w.get(2).and_then(|t| frames(t)),
            ("PREGAP", Some(t)) => t.pregap = frames(arg),
            ("TITLE", None) => view.meta("album", rest()),
            ("PERFORMER", None) => view.meta("performer", rest()),
            ("SONGWRITER", None) => view.meta("songwriter", rest()),
            ("CATALOG", None) => view.meta("catalog", arg),
            ("REM", None) => {
                let key = arg.to_ascii_lowercase();
                if matches!(key.as_str(), "genre" | "date" | "discid" | "comment") {
                    view.meta(&key, w.get(2..).unwrap_or(&[]).join(" "));
                }
            }
            _ => {}
        }
    }
    let rows: Vec<Vec<String>> = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            // The length runs to the next track's start in the same file;
            // a file's last track ends where its sound does.
            let next = tracks.get(i + 1).filter(|n| n.file == t.file).and_then(|n| n.start);
            let len = next.zip(t.start).and_then(|(n, s)| n.checked_sub(s)).map_or(String::new(), clock);
            let gap = t.pregap.or(t.start.zip(t.before).and_then(|(s, b)| s.checked_sub(b))).filter(|g| *g > 0);
            vec![
                t.n.clone(),
                t.title.clone(),
                t.performer.clone(),
                t.start.map_or(String::new(), clock),
                len,
                gap.map_or(String::new(), clock),
                if t.kind == "AUDIO" { String::new() } else { t.kind.clone() },
                t.file.clone(),
            ]
        })
        .collect();
    view.facts.push(util::counted(rows.len(), "track", "tracks"));
    if files > 1 {
        view.facts.push(util::counted(files, "file", "files"));
    }
    let title = [view.get("performer"), view.get("album")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
    view.facts.push(title.join(" — "));
    view.meta("tracks", rows.len().to_string());
    view.meta("files", files.to_string());
    view.table(&["#", "title", "performer", "start", "length", "pregap", "kind", "file"], rows);
    view
}

/// PLS: an INI section of `FileN`, `TitleN` and `LengthN` keys.
fn pls(text: &str) -> View {
    let mut view = View::default();
    let mut items: std::collections::BTreeMap<u32, ([String; 5], u64)> = Default::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        let digits = key.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        let Ok(n) = digits.parse::<u32>() else {
            if key == "version" {
                view.meta("version", value);
            }
            continue;
        };
        if items.len() >= ROW_CAP * 2 && !items.contains_key(&n) {
            continue;
        }
        let item = items.entry(n).or_default();
        match &key[..key.len() - digits.len()] {
            "file" => item.0[4] = value.to_string(),
            "title" => item.0[0] = value.to_string(),
            "length" => (item.0[3], item.1) = (length(secs(value)), secs(value)),
            _ => {}
        }
    }
    let (items, lens) = items.into_values().filter(|i| !i.0[4].is_empty()).unzip();
    entries(&mut view, items, lens);
    view
}

/// A length in milliseconds, as XSPF and Winamp write it.
fn millis(s: &str) -> u64 {
    s.trim().parse().unwrap_or(0)
}

/// XSPF: each track's title, creator, album, length and location.
fn xspf(text: &str) -> View {
    let mut view = View::default();
    let doc = tree(text);
    let list = doc.kid("playlist").unwrap_or(&doc);
    for k in ["title", "creator", "annotation", "date"] {
        view.meta(k, list.txt(k));
    }
    let mut tracks = Vec::new();
    list.all("track", &mut tracks);
    let (items, lens) = tracks
        .iter()
        .map(|t| {
            let ms = millis(t.txt("duration"));
            let item = [t.txt("title"), t.txt("creator"), t.txt("album"), &length(ms), t.txt("location")];
            (item.map(str::to_string), ms)
        })
        .unzip();
    entries(&mut view, items, lens);
    view
}

/// JSPF: XSPF's fields as JSON.
fn jspf(text: &str) -> View {
    let mut view = View::default();
    let doc: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let list = &doc["playlist"];
    let s = |v: &serde_json::Value| match v {
        serde_json::Value::String(s) => s.clone(),
        // A location may be a list of addresses: the first is shown.
        serde_json::Value::Array(a) => a.first().and_then(|v| v.as_str()).unwrap_or("").to_string(),
        _ => String::new(),
    };
    for k in ["title", "creator", "annotation", "date"] {
        view.meta(k, s(&list[k]));
    }
    let (items, lens) = list["track"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .map(|t| {
            let ms = t["duration"].as_u64().unwrap_or(0);
            ([s(&t["title"]), s(&t["creator"]), s(&t["album"]), length(ms), s(&t["location"])], ms)
        })
        .unzip();
    entries(&mut view, items, lens);
    view
}

/// ASX: each entry's title, author and the address its `ref` names.
fn asx(text: &str) -> View {
    let mut view = View::default();
    let doc = tree(text);
    let list = doc.kid("asx").unwrap_or(&doc);
    view.meta("title", list.txt("title"));
    view.meta("author", list.txt("author"));
    view.meta("version", list.at("version"));
    let mut found = Vec::new();
    list.all("entry", &mut found);
    let items = found
        .iter()
        .map(|e| {
            let href = e.kid("ref").map_or("", |r| r.at("href"));
            // `hh:mm:ss.ff`, as the entry wrote it.
            let len = e.kid("duration").map_or("", |d| d.at("value"));
            [e.txt("title"), e.txt("author"), "", len, href].map(str::to_string)
        })
        .collect::<Vec<_>>();
    let lens = vec![0; items.len()];
    entries(&mut view, items, lens);
    view
}

/// A Windows Media or Zune playlist: a SMIL sequence of `media` items.
fn wpl(text: &str) -> View {
    let mut view = View::default();
    let doc = tree(text);
    let head = doc.find("head");
    view.meta("title", head.map_or("", |h| h.txt("title")));
    for m in head.into_iter().flat_map(|h| h.kids("meta")) {
        if matches!(m.at("name").to_ascii_lowercase().as_str(), "generator" | "author" | "subtitle") {
            view.meta(&m.at("name").to_ascii_lowercase(), m.at("content"));
        }
    }
    let mut media = Vec::new();
    doc.all("media", &mut media);
    let (items, lens) = media
        .iter()
        .map(|m| {
            // Zune writes each track's own tags beside its address.
            let ms = millis(m.at("duration"));
            (
                [m.at("trackTitle"), m.at("trackArtist"), m.at("albumTitle"), &length(ms), m.at("src")]
                    .map(str::to_string),
                ms,
            )
        })
        .unzip();
    entries(&mut view, items, lens);
    view
}

/// A Winamp B4S playlist: each entry's name, length and address.
fn b4s(text: &str) -> View {
    let mut view = View::default();
    let doc = tree(text);
    view.meta("label", doc.find("playlist").map_or("", |p| p.at("label")));
    let mut found = Vec::new();
    doc.all("entry", &mut found);
    let (items, lens) = found
        .iter()
        .map(|e| {
            let ms = millis(e.txt("Length"));
            ([e.txt("Name"), "", "", &length(ms), e.at("Playstring")].map(str::to_string), ms)
        })
        .unzip();
    entries(&mut view, items, lens);
    view
}

/// SMIL: the media a presentation plays — each element's kind, source,
/// start, length and region.
fn smil(text: &str) -> View {
    let mut view = View::default();
    let doc = tree(text);
    let head = doc.find("head");
    for m in head.into_iter().flat_map(|h| h.kids("meta")) {
        if matches!(m.at("name").to_ascii_lowercase().as_str(), "title" | "author" | "copyright" | "abstract") {
            view.meta(&m.at("name").to_ascii_lowercase(), m.at("content"));
        }
    }
    let layout = doc.find("root-layout");
    let size = layout.map_or(String::new(), |l| format!("{} × {}", l.at("width"), l.at("height")));
    view.meta("layout", if size.len() > 3 { &size } else { "" });
    fn walk<'a>(el: &'a El, out: &mut Vec<&'a El>) {
        for k in &el.kids {
            let kind = k.name.to_ascii_lowercase();
            if matches!(kind.as_str(), "audio" | "video" | "img" | "ref" | "text" | "textstream" | "animation") {
                out.push(k);
            }
            walk(k, out);
        }
    }
    let mut media = Vec::new();
    walk(doc.find("body").unwrap_or(&doc), &mut media);
    let rows = media
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let cells = [m.name.as_str(), m.at("src"), m.at("begin"), m.at("dur"), m.at("region"), m.at("title")];
            std::iter::once((i + 1).to_string()).chain(cells.map(str::to_string)).collect()
        })
        .collect();
    view.facts.push(util::counted(media.len(), "media element", "media elements"));
    view.meta("media elements", media.len().to_string());
    view.table(&["#", "kind", "source", "begins", "lasts", "region", "title"], rows);
    view
}

/// A RealAudio metafile: one address a line.
fn ram(text: &str) -> View {
    let mut view = View::default();
    let items = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| [String::new(), String::new(), String::new(), String::new(), l.to_string()])
        .collect::<Vec<_>>();
    let lens = vec![0; items.len()];
    entries(&mut view, items, lens);
    view
}

/// Numbered `N<sep>key<sep>value` lines (PotPlayer's `*`, MPC's `,`) as
/// entries: the keys that name a file, a title and a length in ms.
fn numbered(text: &str, sep: char, file: &str, title: &str, ms: &str) -> View {
    let mut view = View::default();
    let mut items: std::collections::BTreeMap<u32, ([String; 5], u64)> = Default::default();
    for line in text.lines() {
        let mut p = line.splitn(3, sep);
        let (Some(Ok(n)), Some(key), Some(value)) = (p.next().map(|n| n.trim().parse::<u32>()), p.next(), p.next())
        else {
            continue;
        };
        if items.len() >= ROW_CAP * 2 && !items.contains_key(&n) {
            continue;
        }
        let item = items.entry(n).or_default();
        if key == file {
            item.0[4] = value.to_string();
        } else if key == title {
            item.0[0] = value.to_string();
        } else if key == ms {
            (item.0[3], item.1) = (length(millis(value)), millis(value));
        }
    }
    let (items, lens) = items.into_values().filter(|i| !i.0[4].is_empty()).unzip();
    entries(&mut view, items, lens);
    view
}

/// A PotPlayer playlist.
fn dpl(text: &str) -> View {
    numbered(text, '*', "file", "title", "duration2")
}

/// A Media Player Classic playlist.
fn mpcpl(text: &str) -> View {
    numbered(text, ',', "filename", "label", "")
}

/// An AIMP playlist: a summary, then one track a line, its fields
/// between bars (path, title, artist, album… length in ms the 15th).
fn aimppl(text: &str) -> View {
    let mut view = View::default();
    let (mut section, mut items, mut lens) = ("", Vec::new(), Vec::new());
    for line in text.lines().map(|l| l.trim_end()).filter(|l| !l.is_empty()) {
        if line.starts_with("#-----") {
            section = line.trim_matches(|c| c == '#' || c == '-');
        } else if section == "SUMMARY" {
            if let Some(("Name", v)) = line.split_once('=') {
                view.meta("name", v);
            }
        } else if section == "CONTENT" && !line.starts_with('-') {
            let f: Vec<&str> = line.split('|').collect();
            let get = |i: usize| f.get(i).copied().unwrap_or("").to_string();
            let ms = millis(&get(14));
            items.push([get(1), get(2), get(3), length(ms), get(0)]);
            lens.push(ms);
        }
    }
    entries(&mut view, items, lens);
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(bytes: &[u8], name: &str) -> &'static str {
        crate::detect::detect_name(bytes, name).format.id
    }

    fn open(name: &str, bytes: &[u8]) -> Doc {
        let f = crate::scratch::file(name, bytes);
        let id = id(bytes, name);
        crate::media::read(&f, Some(id)).unwrap()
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

    #[test]
    fn an_m3u_lists_its_entries_with_titles_and_lengths() {
        let b = b"#EXTM3U\n#PLAYLIST:Mix\n#EXTINF:125,Ada - First\nmusic/first.mp3\n#EXTINF:-1 tvg-id=\"x\",Radio\nhttp://example.org/live\nplain.ogg\n";
        assert_eq!(id(b, "a.m3u"), "m3u");
        assert_eq!(id(b, "a.m3u8"), "m3u");
        assert_eq!(id(b, "a.txt"), "m3u");
        let doc = open("a.m3u", b);
        assert_eq!(doc.summary, "Playlist · 3 entries · 2:05");
        assert_eq!(doc.family, "media");
        assert_eq!(meta(&doc, "playlist"), "Mix");
        let r = rows(&doc);
        assert_eq!(r[0], ["1", "Ada - First", "2:05", "music/first.mp3"]);
        assert_eq!(r[1], ["2", "Radio", "", "http://example.org/live"]);
        assert_eq!(r[2], ["3", "", "", "plain.ogg"]);
        // No first line: the name, or the #EXTINF lines, still say it.
        assert_eq!(id(b"one.mp3\ntwo.mp3\n", "a.m3u"), "m3u");
        assert_eq!(id(b"#EXTINF:3,x\none.mp3\n", "a.txt"), "m3u");
        assert_eq!(rows(&open("b.m3u", b"one.mp3\r\ntwo.mp3\r\n")).len(), 2);
    }

    #[test]
    fn an_hls_master_playlist_lists_its_variants() {
        let b = b"#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English, stereo\",LANGUAGE=\"en\",URI=\"a/en.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=1280000,RESOLUTION=1280x720,CODECS=\"avc1.64001f,mp4a.40.2\",FRAME-RATE=29.970,AUDIO=\"aud\"\nv/720.m3u8\n#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=86000,URI=\"v/iframe.m3u8\"\n";
        let doc = open("master.m3u8", b);
        assert_eq!(doc.summary, "Playlist · HLS master playlist · 2 variants · 1 rendition");
        let r = rows(&doc);
        assert_eq!(r[0], ["1", "audio", "", "", "", "", "aud", "English, stereo", "en", "a/en.m3u8"]);
        assert_eq!(
            r[1],
            ["2", "variant", "1280 × 720", "1280 kbps", "avc1.64001f,mp4a.40.2", "29.970", "aud", "", "", "v/720.m3u8"]
        );
        assert_eq!(
            (r[2][1].as_str(), r[2][3].as_str(), r[2][9].as_str()),
            ("I-frame variant", "86 kbps", "v/iframe.m3u8")
        );
    }

    #[test]
    fn an_hls_media_playlist_lists_its_segments_and_never_its_key() {
        let b = b"#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:10\n#EXT-X-MEDIA-SEQUENCE:7\n#EXT-X-KEY:METHOD=AES-128,URI=\"https://example.org/key\",IV=0x1234\n#EXTINF:9.009,\nseg7.ts\n#EXT-X-DISCONTINUITY\n#EXT-X-BYTERANGE:1000@0\n#EXTINF:3.003,\nseg8.ts\n#EXT-X-ENDLIST\n";
        let doc = open("media.m3u8", b);
        assert_eq!(doc.summary, "Playlist · HLS media playlist · 2 segments · 12.012 s · on demand");
        assert_eq!(meta(&doc, "encryption"), "AES-128");
        assert_eq!(meta(&doc, "target duration"), "10 s");
        assert!(!serde_json::to_string(&doc).unwrap().contains("example.org/key"));
        let r = rows(&doc);
        assert_eq!(r[0], ["1", "9.009 s", "seg7.ts", "", ""]);
        assert_eq!(r[1], ["2", "3.003 s", "seg8.ts", "1000@0", "discontinuity"]);
        let live = open("live.m3u8", b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\na.ts\n");
        assert!(live.summary.ends_with("live"), "{}", live.summary);
    }

    #[test]
    fn a_cue_sheet_lists_its_tracks_with_times_and_files() {
        let b = b"\xef\xbb\xbfREM GENRE \"Art Rock\"\r\nREM DATE 1999\r\nCATALOG 0123456789012\r\nPERFORMER \"The Band\"\r\nTITLE \"An Album\"\r\nFILE \"disc one.flac\" WAVE\r\n  TRACK 01 AUDIO\r\n    TITLE \"Opening Song\"\r\n    PERFORMER \"The Band\"\r\n    INDEX 01 00:00:00\r\n  TRACK 02 AUDIO\r\n    TITLE \"Second\"\r\n    INDEX 00 03:58:00\r\n    INDEX 01 04:00:37\r\nFILE \"two.flac\" WAVE\r\n  TRACK 03 AUDIO\r\n    INDEX 01 00:00:00\r\n";
        assert_eq!(id(b, "a.cue"), "cue");
        assert_eq!(id(&b[3..], "a.txt"), "cue");
        let doc = open("a.cue", b);
        assert_eq!(doc.summary, "CUE sheet · 3 tracks · 2 files · The Band — An Album");
        assert_eq!(
            (meta(&doc, "genre"), meta(&doc, "date"), meta(&doc, "catalog")),
            ("Art Rock", "1999", "0123456789012")
        );
        let r = rows(&doc);
        assert_eq!(r[0], ["01", "Opening Song", "The Band", "0:00.000", "4:00.493", "", "disc one.flac"]);
        assert_eq!(r[1], ["02", "Second", "", "4:00.493", "", "0:02.493", "disc one.flac"]);
        assert_eq!(r[2][6], "two.flac");
    }

    #[test]
    fn a_pls_lists_its_numbered_entries() {
        let b = b"[playlist]\nNumberOfEntries=2\nFile2=http://example.org/b\nFile1=a.mp3\nTitle1=First\nLength1=61\nLength2=-1\nVersion=2\n";
        assert_eq!(id(b, "a.pls"), "pls");
        assert_eq!(id(b, "a.ini"), "pls");
        let doc = open("a.pls", b);
        assert_eq!(doc.summary, "PLS playlist · 2 entries · 1:01");
        assert_eq!(rows(&doc), [["1", "First", "1:01", "a.mp3"], ["2", "", "", "http://example.org/b"]]);
        // Another INI stays an INI.
        assert_eq!(id(b"[core]\nx=1\n", "a.ini"), "ini");
    }

    #[test]
    fn an_xspf_and_its_json_twin_list_their_tracks() {
        let b = b"<?xml version=\"1.0\"?>\n<playlist version=\"1\" xmlns=\"http://xspf.org/ns/0/\"><title>Mix &amp; more</title><trackList><track><location>file:///a.mp3</location><title>One</title><creator>Ada</creator><album>LP</album><duration>90000</duration></track><track><location>b.ogg</location></track></trackList></playlist>";
        assert_eq!(id(b, "a.xspf"), "xspf");
        assert_eq!(id(b, "a.xml"), "xspf");
        let doc = open("a.xspf", b);
        assert_eq!(doc.summary, "XSPF playlist · 2 entries · 1:30");
        assert_eq!(meta(&doc, "title"), "Mix & more");
        assert_eq!(rows(&doc)[0], ["1", "One", "Ada", "LP", "1:30", "file:///a.mp3"]);
        // XML with another root goes by its name, and lists nothing.
        let other = b"<?xml version=\"1.0\"?><x/>";
        assert_eq!(id(other, "a.xspf"), "xspf");
        assert_eq!(open("a.xspf", other).summary, "XSPF playlist \u{b7} 0 entries");
        let j = br#"{"playlist":{"title":"J","track":[{"location":["http://example.org/a"],"title":"One","duration":2000}]}}"#;
        assert_eq!(id(j, "a.jspf"), "jspf");
        assert_eq!(id(j, "a.json"), "jspf");
        let doc = open("a.jspf", j);
        assert_eq!(rows(&doc), [["1", "One", "2.000 s", "http://example.org/a"]]);
    }

    #[test]
    fn asx_wpl_b4s_and_smil_list_what_they_play() {
        let b = b"<ASX Version=\"3.0\"><Title>Show</Title><Entry><Title>Part 1</Title><Author>Ada</Author><Ref HREF=\"mms://example.org/1\"/></Entry></ASX>";
        assert_eq!(id(b, "a.asx"), "asx");
        assert_eq!(id(b, "a.txt"), "asx");
        let doc = open("a.asx", b);
        assert_eq!(rows(&doc), [["1", "Part 1", "Ada", "mms://example.org/1"]]);
        assert_eq!(meta(&doc, "title"), "Show");

        let b = b"<?wpl version=\"1.0\"?>\n<smil><head><meta name=\"Generator\" content=\"WMP\"/><title>Faves</title></head><body><seq><media src=\"a.wma\"/><media src=\"b.wma\"/></seq></body></smil>";
        assert_eq!(id(b, "a.wpl"), "wpl");
        let doc = open("a.wpl", b);
        assert_eq!(doc.summary, "Windows Media playlist · 2 entries");
        assert_eq!((meta(&doc, "title"), meta(&doc, "generator")), ("Faves", "WMP"));
        assert_eq!(rows(&doc)[1], ["2", "b.wma"]);
        let z = b"<?zpl version=\"2.0\"?><smil><body><seq><media src=\"a.mp3\" trackTitle=\"T\" trackArtist=\"A\" albumTitle=\"L\" duration=\"61000\"/></seq></body></smil>";
        assert_eq!(id(z, "a.zpl"), "wpl");
        assert_eq!(rows(&open("a.zpl", z)), [["1", "T", "A", "L", "1:01", "a.mp3"]]);

        let b = b"<?xml version=\"1.0\"?><WinampXML><playlist num_entries=\"1\" label=\"Mine\"><entry Playstring=\"file:a.mp3\"><Name>Song</Name><Length>3000</Length></entry></playlist></WinampXML>";
        assert_eq!(id(b, "a.b4s"), "b4s");
        let doc = open("a.b4s", b);
        assert_eq!(rows(&doc), [["1", "Song", "3.000 s", "file:a.mp3"]]);
        assert_eq!(meta(&doc, "label"), "Mine");

        let b = b"<smil><head><meta name=\"title\" content=\"Talk\"/><layout><root-layout width=\"320\" height=\"240\"/></layout></head><body><par><video src=\"v.rm\" region=\"main\" dur=\"30s\"/><audio src=\"a.ra\" begin=\"2s\"/></par></body></smil>";
        assert_eq!(id(b, "a.smil"), "smil");
        let doc = open("a.smil", b);
        assert_eq!(doc.summary, "SMIL presentation · 2 media elements");
        assert_eq!((meta(&doc, "title"), meta(&doc, "layout")), ("Talk", "320 × 240"));
        assert_eq!(rows(&doc)[0], ["1", "video", "v.rm", "", "30s", "main"]);
        assert_eq!(rows(&doc)[1], ["2", "audio", "a.ra", "2s", "", ""]);
    }

    #[test]
    fn players_own_lists_are_read() {
        let b = b"rtsp://example.org/a.rm\n# note\nhttp://example.org/b.ra\n";
        assert_eq!(id(b, "a.ram"), "ram");
        assert_eq!(id(b, "a.txt"), "ram");
        assert_eq!(id(b"http://example.org/\n", "a.txt"), "txt");
        assert_eq!(rows(&open("a.ram", b)), [["1", "rtsp://example.org/a.rm"], ["2", "http://example.org/b.ra"]]);

        let b = b"DAUMPLAYLIST\nplaytime=0\n1*file*a.mkv\n1*title*Film\n1*duration2*61000\n2*file*b.mkv\n";
        assert_eq!(id(b, "a.dpl"), "dpl");
        let doc = open("a.dpl", b);
        assert_eq!(doc.summary, "PotPlayer playlist · 2 entries · 1:01");
        assert_eq!(rows(&doc)[0], ["1", "Film", "1:01", "a.mkv"]);

        let b = b"MPCPLAYLIST\n1,type,0\n1,label,Film\n1,filename,a.mkv\n";
        assert_eq!(id(b, "a.mpcpl"), "mpcpl");
        assert_eq!(rows(&open("a.mpcpl", b)), [["1", "Film", "a.mkv"]]);

        // AIMP writes UTF-16 behind a byte order mark.
        let t = "#-----SUMMARY-----#\nName=Mine\n\n#-----CONTENT-----#\n-Group\na.mp3|Song|Ada|LP|||||||||||61000|\n";
        let b: Vec<u8> = [0xff, 0xfe].into_iter().chain(t.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(id(&b, "a.aimppl4"), "aimppl4");
        assert_eq!(id(t.as_bytes(), "a.txt"), "aimppl4");
        let doc = open("a.aimppl4", &b);
        assert_eq!(meta(&doc, "name"), "Mine");
        assert_eq!(rows(&doc), [["1", "Song", "Ada", "LP", "1:01", "a.mp3"]]);
    }

    #[test]
    fn a_tree_is_bounded_in_depth() {
        let deep = "<a>".repeat(5000) + "x" + &"</a>".repeat(5000);
        let t = tree(&deep);
        let mut found = Vec::new();
        t.all("a", &mut found);
        assert_eq!(found.len(), DEPTH - 1);
        assert_eq!(attrs(" a='1' ns:b=\"2 &amp; 3\" c"), [("a".into(), "1".into()), ("b".into(), "2 & 3".into())]);
    }

    #[test]
    fn hostile_text_never_panics() {
        let samples = [
            "",
            "#EXTINF:",
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=,X=\"\n#EXT-X-MEDIA:\n#EXT-X-KEY:\n",
            "#EXT-X-BYTERANGE:\n#EXTINF:nan,\nx\n",
            "FILE \"\nTRACK\nINDEX 01 99999999999999999999:00:00\nINDEX 01 1:2\nTRACK 1 AUDIO\nINDEX 00 9:00:00\nINDEX 01 0:00:00\n",
            "[playlist]\nFile=\nFile99999999999=x\nLengthé1=2\n=\n",
            "<playlist><trackList><track><duration>-1</duration></track>",
            "<asx><entry><ref",
            "{\"playlist\":{\"track\":[1,{\"location\":[]}]}}",
            "1*file\n*\n1**\n99999999999*file*x\n",
            "#-----CONTENT-----#\n|\n",
            "<smil><body><video/>",
        ];
        for s in samples {
            for parse in [m3u, cue, pls, xspf, asx, wpl, b4s, smil, ram, dpl, mpcpl, aimppl, jspf] {
                _ = parse(s);
            }
            _ = text(s);
            for id in ["xml", "ini", "json", "txt"] {
                _ = refine(id, s.as_bytes());
            }
        }
    }
}
