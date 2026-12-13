//! Subtitles and lyrics, as cues with their times: the text formats
//! (SubRip, WebVTT, ASS, LRC, MicroDVD, MPL2, SAMI, TTML, SubViewer, SBV,
//! SCC, USF, JACOsub, RealText, PJS, VPlayer, AQTitle, QuickTime text,
//! Spruce STL, MPlayer's, a VobSub index) and the binary ones (EBU STL,
//! PGS, a VobSub stream). Markup is dropped, a speaker's name is kept.

use crate::mxml::{self, Ev};
use crate::probe::{be, cut, latin, part};
use crate::registry;
use crate::schema::{Body, Cue, Doc, ROW_CAP};
use crate::sig::Hit;
use crate::util;
use std::path::Path;

/// By signature, when no core signature matched (a binary subtitle).
pub fn magic(head: &[u8]) -> Option<Hit> {
    // EBU STL: a code page number, then the disk format code.
    let digits = |at, n| cut(head, at, n).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    if digits(0, 3) && cut(head, 3, 3) == Some(b"STL") && digits(6, 2) && cut(head, 8, 3) == Some(b".01") {
        return Some(("ebustl", "EBU STL general information block"));
    }
    // PGS: a segment of a known kind, and another right behind it.
    if head.starts_with(b"PG")
        && matches!(be(head, 10, 1), Some(0x14..=0x17 | 0x80))
        && cut(head, 13 + be(head, 11, 2)?, 2) == Some(b"PG")
    {
        return Some(("pgs", "PGS segment headers"));
    }
    None
}

/// A closer look at what the core named `id`: a subtitle behind a byte
/// order mark (`txt`), in rows that look like a table (`csv`), in XML, or
/// a VobSub picture stream in an MPEG program stream.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "txt" | "csv" | "tsv" | "xml" => {
            let (text, _) = util::decode(&head[..head.len().min(64 * 1024)]);
            sniff(text.trim_start()).filter(|(_, weak)| !weak).map(|(hit, _)| hit)
        }
        "mpeg" => {
            // The first packet after the pack header: private stream 1,
            // its first byte a subpicture stream's number.
            let at = pack_len(head, 0)?;
            let sub = be(head, at + 9 + be(head, at + 8, 1)?, 1)?;
            (be(head, at, 4) == Some(0x1BD) && (0x20..=0x3f).contains(&sub))
                .then_some(("vobsub", "an MPEG program stream of subpictures"))
        }
        _ => None,
    }
}

/// A text with no core lead; `true` marks a weak lead.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    sniff(text)
}

/// `s` after a prefix of the shape `pat`: `9` is one digit, `#` one or
/// more, anything else itself.
fn eat<'a>(s: &'a str, pat: &str) -> Option<&'a str> {
    let mut rest = s;
    for p in pat.chars() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        rest = match p {
            '9' if digits >= 1 => &rest[1..],
            '#' if digits >= 1 => &rest[digits..],
            '9' | '#' => return None,
            c => rest.strip_prefix(c)?,
        };
    }
    Some(rest)
}

/// Which subtitle format a text is, by the shape of its first lines: a
/// header that names it, or timing lines only that format writes — two of
/// them, unless the text has one line.
fn sniff(text: &str) -> Option<(Hit, bool)> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(16).collect();
    let first = *lines.first()?;
    let lower = first.to_ascii_lowercase();
    let strong = |id, why| Some(((id, why), false));
    for (lead, id, why) in [
        ("<sami", "sami", "a SAMI document"),
        ("<window ", "realtext", "a RealText window"),
        ("<window>", "realtext", "a RealText window"),
        ("{qttext}", "qttext", "QuickTime text header"),
        ("scenarist_scc v1.0", "scc", "Scenarist header"),
        ("# vobsub index file", "vobsub", "VobSub index header"),
        ("[script info]", "ass", "its script header"),
        ("[v4+ styles]", "ass", "its styles header"),
        ("[v4 styles]", "ass", "its styles header"),
        ("webvtt", "vtt", "WebVTT header"),
    ] {
        if lower.starts_with(lead) {
            return strong(id, why);
        }
    }
    if first.starts_with('<') {
        let root = mxml::events(text).find_map(|ev| match ev {
            Ev::Open(name, ..) => Some(mxml::local(name).to_ascii_lowercase()),
            _ => None,
        });
        return match root.as_deref() {
            Some("tt") => strong("ttml", "a timed text document"),
            Some("usfsubtitles") => strong("usf", "a Universal Subtitle Format document"),
            Some("textstream") => strong("ttxt", "a GPAC text stream"),
            Some("sami") => strong("sami", "a SAMI document"),
            _ => None,
        };
    }
    let need = lines.len().min(2);
    let count = |shape: &dyn Fn(&str) -> bool| lines.iter().filter(|l| shape(l)).count();
    let pair = |l: &str, frac: &str| {
        let shape = format!("#:99:99.{frac}");
        l.split_once(',').is_some_and(|(a, b)| eat(a, &shape) == Some("") && eat(b, &shape) == Some(""))
    };
    let frames = |l: &str| eat(l.trim(), "99:99:99:99") == Some("");
    if lower.starts_with("[information]") && count(&|l| pair(l, "99") || l.starts_with("[SUBTITLE]")) > 0 {
        return strong("subviewer", "SubViewer header");
    }
    if lines.iter().take(4).any(|l| l.strip_prefix("FORMAT=").is_some_and(|f| f == "TIME" || f.parse::<f64>().is_ok()))
    {
        return strong("mpsub", "MPlayer subtitle header");
    }
    if count(&|l| {
        l.split_once("-->").is_some_and(|(a, b)| a.contains(':') && ms_of(a).is_some() && end_of(b).is_some())
    }) > 0
    {
        return strong("srt", "SubRip timing lines");
    }
    if count(&|l| l.strip_prefix("-->> ").is_some_and(|n| eat(n, "#") == Some(""))) > 0 {
        return strong("aqtitle", "AQTitle frame lines");
    }
    if count(&|l| pair(l, "99")) > 0 {
        return strong("subviewer", "SubViewer timing lines");
    }
    if count(&|l| pair(l, "999")) > 0 {
        return strong("sbv", "SBV timing lines");
    }
    if count(&|l| eat(l, "{#}{#}").is_some() || eat(l, "{#}{}").is_some()) >= need {
        return strong("microdvd", "MicroDVD frame lines");
    }
    if count(&|l| eat(l, "[#][#]").is_some()) >= need {
        return strong("mpl2", "MPL2 timing lines");
    }
    if count(&|l| {
        let mut f = l.splitn(3, ',');
        f.next().is_some_and(frames) && f.next().is_some_and(frames) && f.next().is_some()
    }) >= need
    {
        return strong("sprucestl", "Spruce STL timing lines");
    }
    if count(&|l| {
        let mut f = l.splitn(3, ',');
        let n = |f: Option<&str>| f.is_some_and(|f| eat(f.trim(), "#") == Some(""));
        n(f.next()) && n(f.next()) && f.next().is_some_and(|t| t.trim_start().starts_with('"'))
    }) >= need
    {
        return strong("pjs", "PJS timing lines");
    }
    if count(&|l| eat(l, "#:99:99.99 #:99:99.99 ").is_some()) >= need {
        return strong("jacosub", "JACOsub timing lines");
    }
    // A bracketed time alone on its line is SubViewer 1's; with words
    // after it, a lyric's.
    let bracket =
        |l: &str| l.strip_prefix('[').and_then(|l| l.split_once(']')).is_some_and(|(t, _)| lrc_time(t).is_some());
    if count(&|l| eat(l, "[99:99:99]") == Some("")) >= 2 {
        return strong("subviewer", "SubViewer 1 timing lines");
    }
    if count(&|l| bracket(l)) >= need {
        return strong("lrc", "LRC time tags");
    }
    // `h:mm:ss:text` is VPlayer's line; a log puts a space before its
    // words. A lead, no more: a name that says text keeps the file.
    let vplayer =
        |l: &str| eat(l, "#:99:99:").is_some_and(|t| !t.starts_with(|c: char| c.is_ascii_digit() || c == ' '));
    if lines.len() >= 3 && lines.iter().take(3).all(|l| vplayer(l)) {
        return Some((("vplayer", "VPlayer timing lines"), true));
    }
    None
}

/// What one file holds: its cues, and what it says of itself.
#[derive(Default)]
struct Subs {
    /// The cues kept: at most the row cap.
    cues: Vec<Cue>,
    /// Every cue the file holds, kept or not.
    total: usize,
    facts: Vec<(&'static str, String)>,
    lang: String,
    /// What the cues are when they are no text (pictures).
    what: &'static str,
}

impl Subs {
    /// One cue; times that were not said stay empty.
    fn push(&mut self, at: Option<u64>, to: Option<u64>, text: impl Into<String>) {
        self.total += 1;
        if self.cues.len() < ROW_CAP {
            let text: String = text.into();
            let text = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
            self.cues.push(Cue { at: at.map(stamp).unwrap_or_default(), to: to.map(stamp).unwrap_or_default(), text });
        }
    }

    /// The last cue ends at `t`, when it did not say when itself.
    fn close(&mut self, t: u64) {
        if let Some(last) = self.cues.last_mut().filter(|c| c.to.is_empty() && self.total <= ROW_CAP) {
            last.to = stamp(t);
        }
    }

    /// A cue that lasts until the next one: `text` from `at`, the cue
    /// before it ended there. No text only ends that one.
    fn next(&mut self, at: u64, text: &str) {
        self.close(at);
        if !text.trim().is_empty() {
            self.push(Some(at), None, text);
        }
    }

    /// Keep a fact: the first one said per key, when it says anything.
    fn fact(&mut self, k: &'static str, v: impl AsRef<str>) {
        let v = v.as_ref().trim();
        if !v.is_empty() && !self.facts.iter().any(|f| f.0 == k) {
            self.facts.push((k, v.to_string()));
        }
    }

    /// Cues that all carry the same label (one language, one stream) drop
    /// it: it tells nothing apart.
    fn unlabel(&mut self) {
        if let Some(first) = self.cues.first().map(|c| c.text.clone())
            && self.cues.iter().all(|c| c.text == first)
        {
            self.cues.iter_mut().for_each(|c| c.text.clear());
        }
    }
}

/// Read a subtitle file.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("srt").unwrap());
    let bytes = crate::read_file(path)?;
    let mut out = Subs::default();
    let mut encoding = "";
    match id.as_str() {
        "ebustl" => parse_ebu_stl(&bytes, &mut out),
        "pgs" => parse_pgs(&bytes, &mut out),
        "vobsub" if bytes.starts_with(b"\0\0\x01\xba") => parse_vobsub_stream(&bytes, &mut out),
        id => {
            let (text, said) = util::decode(&bytes);
            encoding = said;
            let text = util::lf(&text);
            let text = text.trim_start_matches('\u{feff}');
            match id {
                "vtt" => parse_webvtt(text, &mut out),
                "ass" => parse_ass(text, &mut out),
                "lrc" => parse_lrc(text, &mut out),
                "microdvd" => parse_microdvd(text, &mut out),
                "mpl2" => parse_mpl2(text, &mut out),
                "sami" => parse_sami(text, &mut out),
                "ttml" | "usf" => parse_xml(text, &mut out),
                "ttxt" => parse_ttxt(text, &mut out),
                "realtext" => parse_realtext(text, &mut out),
                "subviewer" | "sbv" => parse_subviewer(text, &mut out),
                "qttext" => parse_qttext(text, &mut out),
                "aqtitle" => parse_aqtitle(text, &mut out),
                "scc" => parse_scc(text, &mut out),
                "jacosub" => parse_jacosub(text, &mut out),
                "pjs" => parse_pjs(text, &mut out),
                "vplayer" => parse_vplayer(text, &mut out),
                "sprucestl" => parse_spruce(text, &mut out),
                "mpsub" => parse_mpsub(text, &mut out),
                "vobsub" => parse_vobsub_index(text, &mut out),
                _ => parse_srt(text, &mut out),
            }
        }
    }
    let mut doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    if !encoding.is_empty() {
        doc = doc.meta("encoding", encoding);
    }
    doc = doc.meta("cues", out.total.to_string());
    if let Some(last) = out.cues.last() {
        doc = doc.meta("ends at", if last.to.is_empty() { &last.at } else { &last.to });
    }
    if !out.lang.is_empty() {
        doc = doc.meta("language", &out.lang);
    }
    for (k, v) in &out.facts {
        doc = doc.meta(*k, v);
    }
    let overlapping = overlapping(&out.cues);
    if overlapping > 0 {
        doc = doc.meta("overlapping", util::counted(overlapping, "cue", "cues"));
    }
    if out.total > out.cues.len() {
        doc = doc.note(format!("{} cues: the first {} are shown", out.total, out.cues.len()));
    }
    let mut summary = format!("{} · {}", fmt.label(), util::counted(out.total, "cue", "cues"));
    for more in [out.lang.as_str(), out.what] {
        if !more.is_empty() {
            summary = format!("{summary} · {more}");
        }
    }
    Ok(doc.summary(summary).body(Body::Cues { cues: out.cues }))
}

/// How many cues start before one ahead of them has ended.
fn overlapping(cues: &[Cue]) -> usize {
    let mut end = 0;
    cues.iter()
        .filter(|c| {
            let (Some(at), Some(to)) = (ms_of(&c.at), ms_of(&c.to)) else { return false };
            let over = at < end;
            end = end.max(to);
            over
        })
        .count()
}

// ── times ───────────────────────────────────────────────────────────────

/// Milliseconds as `1:02.500`, and `1:01:02.500` past an hour.
fn stamp(ms: u64) -> String {
    let (h, m, s, f) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    if h > 0 { format!("{h}:{m:02}:{s:02}.{f:03}") } else { format!("{m}:{s:02}.{f:03}") }
}

/// `1:02:03,5`, `02:03.500` or `3.5` as milliseconds: up to three fields
/// of whole numbers, the last with a fraction after `.` or `,`.
fn ms_of(s: &str) -> Option<u64> {
    let s = s.trim();
    let (whole, frac) = s.rsplit_once(['.', ',']).unwrap_or((s, ""));
    if !frac.bytes().all(|c| c.is_ascii_digit()) || whole.split(':').count() > 3 {
        return None;
    }
    let mut secs = 0u64;
    for field in whole.split(':') {
        if !field.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        secs = secs.checked_mul(60)?.checked_add(field.parse().ok()?)?;
    }
    let ms: u64 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    secs.checked_mul(1000)?.checked_add(ms)
}

/// A timing line's end: the time after the arrow, before any settings.
fn end_of(s: &str) -> Option<u64> {
    ms_of(s.split_whitespace().next()?)
}

/// `hh:mm:ss:ff` (or `;ff`) as milliseconds, at `fps` frames a second.
fn timecode(s: &str, fps: f64) -> Option<u64> {
    let (clock, frames) = s.trim().rsplit_once([':', ';'])?;
    let frames: u64 = frames.parse().ok()?;
    Some(ms_of(&clock.replace(';', ":"))? + frames_ms(frames, fps))
}

/// `n` frames as milliseconds at `fps`.
fn frames_ms(n: u64, fps: f64) -> u64 {
    if fps > 0.0 { (n as f64 * 1000.0 / fps).round() as u64 } else { 0 }
}

/// A lyric's time tag: `mm:ss`, `mm:ss.xx`, or `mm:ss:xx` (hundredths).
fn lrc_time(s: &str) -> Option<u64> {
    let mut fields = s.splitn(3, ':');
    let (m, sec, hundredths) = (fields.next()?, fields.next()?, fields.next());
    if m.is_empty() || sec.is_empty() {
        return None;
    }
    match hundredths {
        Some(x) => ms_of(&format!("{m}:{sec}.{x}")),
        None => ms_of(&format!("{m}:{sec}")),
    }
}

// ── markup ──────────────────────────────────────────────────────────────

/// Text without its markup: `<i>`, `<font …>` and `<c.class>` dropped,
/// `<br>` and `<p>` a line break, `<v Name>` the speaker's name, `{\an8}`
/// override blocks dropped, entities read.
fn untag(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(['<', '{']) {
        out.push_str(&rest[..i]);
        let angle = rest[i..].starts_with('<');
        let tag = &rest[i + 1..];
        let real =
            if angle { tag.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/') } else { tag.starts_with('\\') };
        let Some(end) = tag.find(if angle { '>' } else { '}' }).filter(|_| real) else {
            out.push_str(&rest[i..=i]);
            rest = tag;
            continue;
        };
        let inner = tag[..end].trim_end_matches('/').trim();
        let name = inner.split([' ', '.']).next().unwrap_or("").to_ascii_lowercase();
        match name.as_str() {
            "br" | "p" if angle => out.push('\n'),
            "v" if angle => {
                let speaker = inner.split_once(' ').map_or("", |(_, n)| n.trim());
                if !speaker.is_empty() {
                    out.push_str(speaker);
                    out.push_str(": ");
                }
            }
            _ => {}
        }
        rest = &tag[end + 1..];
    }
    out.push_str(rest);
    mxml::unescape(&out).into_owned()
}

/// Text without any `{…}` block (a style code, a comment).
fn unbrace(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = rest[i..].find('}').map_or("", |end| &rest[i + end + 1..]);
    }
    out + rest
}

/// `a|b` as two lines, each without the `/` that marks it italic.
fn bars(s: &str) -> String {
    s.split('|').map(|l| l.trim().trim_start_matches('/')).collect::<Vec<_>>().join("\n")
}

// ── SubRip, WebVTT ──────────────────────────────────────────────────────

/// SubRip: a number, a timing line, the text, a blank line. A number
/// glued to the text before it and a line with no timing are both read.
fn parse_srt(text: &str, out: &mut Subs) {
    let mut cur: Option<(u64, Option<u64>, Vec<&str>)> = None;
    // A line after a blank one: the next cue's number, or loose text.
    let mut held: Option<&str> = None;
    fn flush(cur: &mut Option<(u64, Option<u64>, Vec<&str>)>, out: &mut Subs) {
        if let Some((at, to, lines)) = cur.take() {
            out.push(Some(at), to, untag(&lines.join("\n")));
        }
    }
    for line in text.lines().map(str::trim) {
        let timing = line.split_once("-->").and_then(|(a, b)| Some((ms_of(a)?, end_of(b))));
        if let Some((at, to)) = timing {
            if let Some((.., lines)) = &mut cur
                && lines.last().is_some_and(|l| l.bytes().all(|c| c.is_ascii_digit()))
            {
                lines.pop();
            }
            flush(&mut cur, out);
            held = None;
            cur = Some((at, to, Vec::new()));
        } else if line.is_empty() {
            flush(&mut cur, out);
            if let Some(loose) = held.take() {
                out.push(None, None, untag(loose));
            }
        } else if let Some((.., lines)) = &mut cur {
            lines.push(line);
        } else if let Some(loose) = held.replace(line) {
            out.push(None, None, untag(loose));
        }
    }
    flush(&mut cur, out);
    if let Some(loose) = held {
        out.push(None, None, untag(loose));
    }
}

/// WebVTT: SubRip's cues after a header; `NOTE`, `STYLE` and `REGION`
/// blocks are no cues, and a cue's settings no part of its end.
fn parse_webvtt(text: &str, out: &mut Subs) {
    let mut kept = Vec::new();
    let (mut header, mut skip) = (text.starts_with("WEBVTT"), false);
    for line in text.lines() {
        let l = line.trim();
        if header {
            if let Some(lang) = l.strip_prefix("Language:") {
                out.lang = lang.trim().to_string();
            }
            header = !l.is_empty() && !l.contains("-->");
            if header || l.is_empty() {
                continue;
            }
        }
        if l.is_empty() {
            skip = false;
        } else if ["NOTE", "STYLE", "REGION"]
            .iter()
            .any(|b| l == *b || l.strip_prefix(b).is_some_and(|r| r.starts_with(' ')))
        {
            skip = true;
        }
        if !skip {
            kept.push(l);
        }
    }
    parse_srt(&kept.join("\n"), out);
}

// ── ASS, SSA ────────────────────────────────────────────────────────────

/// A dialogue line's text without its override blocks: `{\pos…}`, `{\k…}`
/// and the rest dropped, a drawing (`\p1` … `\p0`) with them; `\N` and
/// `\n` break the line, `\h` is a space.
fn ass_text(s: &str) -> String {
    let (mut out, mut rest, mut drawing) = (String::new(), s, false);
    while let Some(i) = rest.find('{') {
        if !drawing {
            out.push_str(&rest[..i]);
        }
        let Some(end) = rest[i..].find('}') else {
            rest = "";
            break;
        };
        for code in rest[i..i + end].split('\\') {
            if let Some(scale) = code.strip_prefix('p').and_then(|n| n.trim().parse::<u32>().ok()) {
                drawing = scale > 0;
            }
        }
        rest = &rest[i + end + 1..];
    }
    if !drawing {
        out.push_str(rest);
    }
    out.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ")
}

/// ASS and SSA: the `[Events]` section's `Dialogue` lines, split as its
/// `Format` line says; a line's actor is its speaker. Comments are no cues.
fn parse_ass(text: &str, out: &mut Subs) {
    let mut format: Vec<String> = Vec::new();
    let (mut events, mut styles, mut width, mut height) = (false, 0usize, "", "");
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            events = line.eq_ignore_ascii_case("[events]");
        } else if let Some(rest) = line.strip_prefix("Format:").filter(|_| events) {
            format = rest.split(',').map(|s| s.trim().to_ascii_lowercase()).collect();
        } else if let Some(rest) = line.strip_prefix("Dialogue:") {
            let fields: Vec<&str> = rest.splitn(format.len().max(10), ',').collect();
            let field = |names: &[&str], or: usize| {
                let i = format.iter().position(|f| names.contains(&f.as_str())).unwrap_or(or);
                fields.get(i).copied().unwrap_or("").trim()
            };
            let text = ass_text(fields.last().copied().unwrap_or(""));
            let speaker =
                if format.iter().any(|f| f == "name" || f == "actor") { field(&["name", "actor"], 4) } else { "" };
            let text = if speaker.is_empty() { text } else { format!("{speaker}: {text}") };
            if !text.trim().is_empty() {
                out.push(ms_of(field(&["start"], 1)), ms_of(field(&["end"], 2)), text);
            }
        } else if let Some(v) = line.strip_prefix("Title:") {
            out.fact("title", v);
        } else if let Some(v) = line.strip_prefix("PlayResX:") {
            width = v.trim();
        } else if let Some(v) = line.strip_prefix("PlayResY:") {
            height = v.trim();
        } else if line.starts_with("Style:") {
            styles += 1;
        }
    }
    if !width.is_empty() && !height.is_empty() {
        out.fact("script size", format!("{width} × {height}"));
    }
    if styles > 0 {
        out.fact("styles", styles.to_string());
    }
}

// ── LRC ─────────────────────────────────────────────────────────────────

/// LRC: each line under every time tag before it, in time order; the id
/// tags (`[ti:]`, `[ar:]`…) are the song's facts, and a word's own time
/// (`<00:01.50>`) is dropped from the words.
fn parse_lrc(text: &str, out: &mut Subs) {
    let mut cues = Vec::new();
    for line in text.lines() {
        let mut rest = line.trim();
        let mut times = Vec::new();
        while let Some((inside, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            if let Some(t) = lrc_time(inside) {
                times.push(t);
            } else if let Some((k, v)) = inside.split_once(':').filter(|_| times.is_empty()) {
                let key = match k.trim().to_ascii_lowercase().as_str() {
                    "ti" => "title",
                    "ar" => "artist",
                    "al" => "album",
                    "au" => "author",
                    "by" => "made by",
                    "length" => "length",
                    "offset" => "offset",
                    _ => "",
                };
                if key == "offset" {
                    out.fact(key, format!("{} ms", v.trim()));
                } else if !key.is_empty() {
                    out.fact(key, v);
                }
            } else {
                break;
            }
            rest = after;
        }
        let mut words = String::new();
        while let Some(i) = rest.find('<') {
            words.push_str(&rest[..i]);
            match rest[i..].find('>').filter(|end| lrc_time(&rest[i + 1..i + end]).is_some()) {
                Some(end) => rest = &rest[i + end + 1..],
                None => {
                    words.push('<');
                    rest = &rest[i + 1..];
                }
            }
        }
        words.push_str(rest);
        let words = untag(&words).split_whitespace().collect::<Vec<_>>().join(" ");
        cues.extend(times.into_iter().map(|t| (t, words.clone())));
    }
    cues.sort_by_key(|c| c.0);
    for (at, words) in cues {
        out.push(Some(at), None, words);
    }
}

// ── frames and tenths: MicroDVD, MPL2, PJS, AQTitle ─────────────────────

/// MicroDVD: `{start}{end}text`, in frames. A first line whose text is a
/// number says the frames a second; 25 is assumed when none does.
fn parse_microdvd(text: &str, out: &mut Subs) {
    let mut fps = None;
    for line in text.lines().map(str::trim) {
        let Some((start, rest)) = line.strip_prefix('{').and_then(|l| l.split_once('}')) else { continue };
        let Some((end, words)) = rest.strip_prefix('{').and_then(|l| l.split_once('}')) else { continue };
        let Ok(start) = start.parse::<u64>() else { continue };
        if fps.is_none()
            && out.total == 0
            && let Some(said) = words.trim().parse::<f64>().ok().filter(|f| *f > 0.0)
        {
            fps = Some(said);
            continue;
        }
        let words = bars(&unbrace(words));
        if !words.trim().is_empty() {
            let rate = fps.unwrap_or(25.0);
            out.push(Some(frames_ms(start, rate)), end.parse().ok().map(|e| frames_ms(e, rate)), words);
        }
    }
    out.fact("frames a second", fps.map_or("25 (assumed: the file names none)".into(), |f| f.to_string()));
}

/// MPL2: `[start][end]text`, in tenths of a second.
fn parse_mpl2(text: &str, out: &mut Subs) {
    for line in text.lines().map(str::trim) {
        let Some((start, rest)) = line.strip_prefix('[').and_then(|l| l.split_once(']')) else { continue };
        let Some((end, words)) = rest.strip_prefix('[').and_then(|l| l.split_once(']')) else { continue };
        let (Ok(start), Ok(end)) = (start.parse::<u64>(), end.parse::<u64>()) else { continue };
        out.push(Some(start.saturating_mul(100)), Some(end.saturating_mul(100)), bars(words));
    }
}

/// PJS: `start,end,"text"`, in tenths of a second.
fn parse_pjs(text: &str, out: &mut Subs) {
    for line in text.lines() {
        let mut fields = line.splitn(3, ',');
        let mut tenths = || fields.next().and_then(|f| f.trim().parse::<u64>().ok());
        let (Some(start), Some(end)) = (tenths(), tenths()) else { continue };
        let words = fields.next().unwrap_or("").trim().trim_matches('"');
        out.push(Some(start.saturating_mul(100)), Some(end.saturating_mul(100)), bars(words));
    }
}

/// Lines of text under a line that says when they start, each stanza
/// shown until the next: `time` reads such a line, `clean` the text.
fn stanzas(text: &str, out: &mut Subs, time: impl Fn(&str) -> Option<u64>, clean: impl Fn(&str) -> String) {
    let mut cur: Option<(u64, Vec<String>)> = None;
    for line in text.lines().map(str::trim) {
        if let Some(t) = time(line) {
            if let Some((at, lines)) = cur.replace((t, Vec::new())) {
                out.next(at, &lines.join("\n"));
            }
        } else if let Some((_, lines)) = &mut cur {
            lines.push(clean(line));
        }
    }
    if let Some((at, lines)) = cur {
        out.next(at, &lines.join("\n"));
    }
}

/// AQTitle: `-->> frame`, then the text; a frame with no text ends the
/// one before. 25 frames a second, as the format's own player takes it.
fn parse_aqtitle(text: &str, out: &mut Subs) {
    let time = |l: &str| Some(frames_ms(l.strip_prefix("-->>")?.trim().parse().ok()?, 25.0));
    stanzas(text, out, time, str::to_string);
    out.fact("frames a second", "25 (assumed: the file names none)");
}

/// QuickTime text: `[hh:mm:ss.ff]` lines, the fraction in the header's
/// `{timescale:n}` units, each followed by its text.
fn parse_qttext(text: &str, out: &mut Subs) {
    let scale = text
        .to_ascii_lowercase()
        .split_once("{timescale:")
        .and_then(|(_, r)| r.split('}').next()?.trim().parse::<u64>().ok())
        .filter(|s| *s > 0)
        .unwrap_or(600);
    let time = |l: &str| {
        let inside = l.strip_prefix('[')?.strip_suffix(']')?;
        let (clock, units) = inside.rsplit_once('.').unwrap_or((inside, "0"));
        ms_of(clock)?.checked_add(units.parse::<u64>().ok()?.checked_mul(1000)? / scale)
    };
    stanzas(text, out, time, unbrace);
    out.fact("timescale", scale.to_string());
}

// ── SubViewer, SBV ──────────────────────────────────────────────────────

/// SubViewer 2 and YouTube's SBV: `start,end`, then the text up to a blank
/// line (`[br]` breaks a line). SubViewer 1: `[hh:mm:ss]`, then the text.
fn parse_subviewer(text: &str, out: &mut Subs) {
    let pair = |l: &str| {
        let (a, b) = l.split_once(',')?;
        (eat(a, "#:99:99.#") == Some("") && eat(b, "#:99:99.#") == Some("")).then_some((ms_of(a)?, ms_of(b)?))
    };
    if !text.lines().any(|l| pair(l.trim()).is_some()) {
        let time = |l: &str| ms_of(l.strip_prefix('[')?.strip_suffix(']').filter(|t| t.contains(':'))?);
        return stanzas(text, out, time, bars);
    }
    let mut cur: Option<(u64, u64, Vec<&str>)> = None;
    for line in text.lines().map(str::trim).chain([""]) {
        if let Some((at, to)) = pair(line) {
            cur = Some((at, to, Vec::new()));
        } else if line.is_empty() {
            if let Some((at, to, lines)) = cur.take() {
                out.push(Some(at), Some(to), untag(&lines.join("\n").replace("[br]", "\n")));
            }
        } else if let Some((.., lines)) = &mut cur {
            lines.push(line);
        } else {
            for (tag, key) in [("[TITLE]", "title"), ("[AUTHOR]", "author"), ("[SOURCE]", "source")] {
                if let Some(v) = line.strip_prefix(tag) {
                    out.fact(key, v);
                }
            }
        }
    }
}

// ── JACOsub, VPlayer, Spruce, MPlayer ───────────────────────────────────

/// JACOsub: `start end directives text`, a time's last field counted in
/// the `#T` units a second (30 when not said). `{…}` is a comment, `\n` a
/// line break, `\I` and its kind are styles.
fn parse_jacosub(text: &str, out: &mut Subs) {
    let mut res = 30;
    for line in text.lines().map(str::trim) {
        if let Some(directive) = line.strip_prefix('#') {
            let (name, value) = directive.split_once(char::is_whitespace).unwrap_or((directive, ""));
            if matches!(name.to_ascii_uppercase().as_str(), "T" | "TIMERES") {
                res = value.trim().parse().ok().filter(|r| *r > 0).unwrap_or(res);
            }
            continue;
        }
        let time = |s: &str| {
            let (clock, units) = s.rsplit_once('.')?;
            ms_of(clock)?.checked_add(units.parse::<u64>().ok()?.checked_mul(1000)? / res)
        };
        let mut fields = line.splitn(3, char::is_whitespace);
        let (Some(at), Some(to)) = (fields.next().and_then(time), fields.next().and_then(time)) else { continue };
        let mut words = fields.next().unwrap_or("").trim_start();
        // The directives stand before the text, unless a comment does.
        if words.starts_with(|c: char| c.is_ascii_alphabetic() || c == '[') {
            words = words.split_once(char::is_whitespace).map_or("", |(_, w)| w);
        }
        let mut clean = String::new();
        let mut chars = unbrace(words).replace("\\n", "\n").replace('~', " ").chars().collect::<Vec<_>>().into_iter();
        while let Some(c) = chars.next() {
            if c != '\\' {
                clean.push(c);
            } else if let Some(next) = chars.next().filter(|n| !n.is_ascii_alphabetic()) {
                clean.push(next);
            }
        }
        out.push(Some(at), Some(to), clean);
    }
    out.fact("time units a second", res.to_string());
}

/// VPlayer (and TMPlayer): `h:mm:ss:text`, each line shown until the next.
fn parse_vplayer(text: &str, out: &mut Subs) {
    for line in text.lines().map(str::trim) {
        let Some(rest) = eat(line, "#:99:99") else { continue };
        let clock = &line[..line.len() - rest.len()];
        let rest = eat(rest, ".#").unwrap_or(rest);
        let (Some(at), Some(words)) = (ms_of(clock), rest.strip_prefix([':', ' ', '='])) else { continue };
        out.next(at, &bars(words));
    }
}

/// Spruce STL: `start , end , text`, timecodes in frames (30 a second
/// assumed); `$` lines are settings, `|` breaks a line, `^I` is a style.
fn parse_spruce(text: &str, out: &mut Subs) {
    for line in text.lines().map(str::trim).filter(|l| !l.starts_with(['$', '/'])) {
        let mut fields = line.splitn(3, ',');
        let mut time = || fields.next().and_then(|f| timecode(f, 30.0));
        let (Some(at), Some(to)) = (time(), time()) else { continue };
        let words = fields.next().unwrap_or("").replace("^I", "").replace("^B", "").replace("^U", "");
        out.push(Some(at), Some(to), bars(&words));
    }
    out.fact("frames a second", "30 (assumed: the file names none)");
}

/// MPlayer's own: `wait length` (seconds, or frames after `FORMAT=n`),
/// then the text up to a blank line; each wait counts from the last end.
fn parse_mpsub(text: &str, out: &mut Subs) {
    let (mut fps, mut clock) = (None::<f64>, 0f64);
    let mut cur: Option<(f64, f64, Vec<&str>)> = None;
    for line in text.lines().map(str::trim).chain([""]) {
        if let Some((.., lines)) = &mut cur {
            if !line.is_empty() {
                lines.push(line);
            } else if let Some((at, to, lines)) = cur.take() {
                let ms = |t: f64| (t * 1000.0 / fps.unwrap_or(1.0)) as u64;
                out.push(Some(ms(at)), Some(ms(to)), lines.join("\n"));
            }
        } else if let Some(v) = line.strip_prefix("FORMAT=") {
            fps = v.parse().ok().filter(|f| *f > 0.0);
        } else if let Some(v) = line.strip_prefix("TITLE=") {
            out.fact("title", v);
        } else if let Some(v) = line.strip_prefix("AUTHOR=") {
            out.fact("author", v);
        } else if let Some((wait, length)) = line.split_once(char::is_whitespace)
            && let (Ok(wait), Ok(length)) = (wait.parse::<f64>(), length.trim().parse::<f64>())
            && wait >= 0.0
            && length >= 0.0
            && clock < 1e12
        {
            cur = Some((clock + wait, clock + wait + length, Vec::new()));
            clock += wait + length;
        }
    }
    if let Some(f) = fps {
        out.fact("frames a second", f.to_string());
    }
}

// ── SAMI, TTML, USF, TTXT, RealText ─────────────────────────────────────

/// SAMI: each `<SYNC Start=ms>` shows its text until the next; one that
/// holds a hard space alone clears the screen.
fn parse_sami(text: &str, out: &mut Subs) {
    // ASCII case folding keeps every byte offset.
    let low = text.to_ascii_lowercase();
    if let Some(i) = low.find("lang:") {
        out.lang = text[i + 5..].split([';', '}', '\n']).next().unwrap_or("").trim().to_string();
    }
    if let Some((i, end)) = low.find("<title>").and_then(|i| Some((i + 7, i + 7 + low[i + 7..].find("</title>")?))) {
        out.fact("title", mxml::unescape(&text[i..end]));
    }
    let mut at = 0;
    while let Some(tag) = low[at..].find("<sync").map(|i| at + i) {
        let Some(open) = low[tag..].find('>').map(|i| tag + i + 1) else { break };
        let end = low[open..].find("<sync").map_or(low.len(), |i| open + i);
        let end = low[open..end].find("</body").map_or(end, |i| open + i);
        at = end.max(open);
        let start = low[tag..open].split_once("start").map(|(_, v)| {
            v.trim_start_matches(|c: char| !c.is_ascii_digit())
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .unwrap_or("")
        });
        let Some(ms) = start.and_then(|s| s.parse::<u64>().ok()) else { continue };
        let words = untag(&text[open..end].replace('\n', " ")).replace('\u{a0}', " ");
        out.next(ms, &words);
    }
}

/// A TTML time: a clock (`hh:mm:ss.fff`, or `hh:mm:ss:ff` in frames) or
/// a count with its unit (`12.5s`, `300f`, `1000t`).
fn ttml_time(s: &str, fps: f64, ticks: f64) -> Option<u64> {
    let s = s.trim();
    if s.contains(':') {
        return if s.split(':').count() == 4 { timecode(s.split('.').next()?, fps) } else { ms_of(s) };
    }
    let split = s.find(|c: char| c.is_ascii_alphabetic())?;
    let n: f64 = s[..split].parse().ok().filter(|n| (0.0..1e12).contains(n))?;
    let ms = match &s[split..] {
        "h" => n * 3_600_000.0,
        "m" => n * 60_000.0,
        "s" => n * 1000.0,
        "ms" => n,
        "f" if fps > 0.0 => n * 1000.0 / fps,
        "t" if ticks > 0.0 => n * 1000.0 / ticks,
        _ => return None,
    };
    Some(ms as u64)
}

/// TTML (and DFXP, iTT) and USF: each `<p begin end>` or `<subtitle
/// start stop>` is a cue, a `<br/>` in it a line break; the root says the
/// language and how frames and ticks are counted.
fn parse_xml(text: &str, out: &mut Subs) {
    let (mut fps, mut ticks) = (30.0, 1.0);
    let mut cur: Option<(Option<u64>, Option<u64>, String)> = None;
    let mut title = false;
    for ev in mxml::events(text) {
        match ev {
            Ev::Open(name, attrs, closed) => {
                let attr = |k: &str| mxml::attr(attrs, k);
                match mxml::local(name) {
                    "tt" => {
                        out.lang = attr("lang").unwrap_or_default();
                        fps = attr("frameRate").and_then(|f| f.parse().ok()).unwrap_or(fps);
                        if let Some(m) = attr("frameRateMultiplier")
                            && let Some((Ok(a), Ok(b))) =
                                m.split_once(' ').map(|(a, b)| (a.parse::<f64>(), b.parse::<f64>()))
                            && b > 0.0
                        {
                            fps = fps * a / b;
                        }
                        ticks = attr("tickRate").and_then(|t| t.parse().ok()).unwrap_or(ticks);
                    }
                    "language" if out.lang.is_empty() => out.lang = attr("code").unwrap_or_default(),
                    "p" | "subtitle" => {
                        let time = |k: &str| attr(k).and_then(|t| ttml_time(&t, fps, ticks));
                        let at = time("begin").or_else(|| time("start"));
                        let to = time("end").or_else(|| time("stop")).or_else(|| Some(at? + time("dur")?));
                        if !closed {
                            cur = Some((at, to, String::new()));
                        }
                    }
                    "br" => {
                        if let Some((.., words)) = &mut cur {
                            words.push('\n');
                        }
                    }
                    "title" => title = cur.is_none() && !closed,
                    _ => {}
                }
            }
            Ev::Close(name) => match mxml::local(name) {
                "p" | "subtitle" => {
                    if let Some((at, to, words)) = cur.take().filter(|c| !c.2.trim().is_empty()) {
                        out.push(at, to, words);
                    }
                }
                "title" => title = false,
                _ => {}
            },
            Ev::Text(t) => {
                // White space in the source is one space; only `<br/>` breaks.
                let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
                if let Some((.., words)) = &mut cur {
                    if !words.is_empty() && !words.ends_with('\n') {
                        words.push(' ');
                    }
                    words.push_str(&t);
                } else if title {
                    out.fact("title", t);
                }
            }
        }
    }
}

/// GPAC's TTXT: each `<TextSample sampleTime>` shows its text (an
/// attribute or its content) until the next sample.
fn parse_ttxt(text: &str, out: &mut Subs) {
    let mut at = None;
    for ev in mxml::events(text) {
        match ev {
            Ev::Open(name, attrs, _) if mxml::local(name) == "TextSample" => {
                at = mxml::attr(attrs, "sampleTime").and_then(|t| ms_of(&t));
                if let Some(t) = at {
                    let words = mxml::attr(attrs, "text").unwrap_or_default();
                    out.next(t, &words.replace("''", "\n").replace('\'', ""));
                }
            }
            Ev::Open(name, attrs, _) if mxml::local(name) == "TextStreamHeader" => {
                if let (Some(w), Some(h)) = (mxml::attr(attrs, "width"), mxml::attr(attrs, "height")) {
                    out.fact("picture", format!("{w} × {h}"));
                }
            }
            Ev::Close(name) if mxml::local(name) == "TextSample" => at = None,
            Ev::Text(t) => {
                if let Some(t0) = at.take() {
                    out.push(Some(t0), None, t.as_ref());
                }
            }
            _ => {}
        }
    }
}

/// RealText: the text after each `<time begin>` shows until its `end`
/// or the next one.
fn parse_realtext(text: &str, out: &mut Subs) {
    let mut cur: Option<(u64, Option<u64>, String)> = None;
    let flush = |cur: Option<(u64, Option<u64>, String)>, next: Option<u64>, out: &mut Subs| {
        if let Some((at, to, words)) = cur.filter(|c| !c.2.trim().is_empty()) {
            out.push(Some(at), to, words);
        }
        if let Some(t) = next {
            out.close(t);
        }
    };
    for ev in mxml::events(text) {
        match ev {
            Ev::Open(name, attrs, _) => match mxml::local(name).to_ascii_lowercase().as_str() {
                "time" => {
                    let time = |k: &str| mxml::attr(attrs, k).and_then(|t| ms_of(&t));
                    let Some(at) = time("begin") else { continue };
                    flush(cur.take(), Some(at), out);
                    cur = Some((at, time("end"), String::new()));
                }
                "br" | "p" => {
                    if let Some((.., words)) = &mut cur {
                        words.push('\n');
                    }
                }
                "window" => out.fact("length", mxml::attr(attrs, "duration").unwrap_or_default()),
                _ => {}
            },
            Ev::Text(t) => {
                if let Some((.., words)) = &mut cur {
                    words.push_str(&t.split_whitespace().collect::<Vec<_>>().join(" "));
                }
            }
            Ev::Close(_) => {}
        }
    }
    flush(cur, None, out);
}

// ── SCC: CEA-608 ────────────────────────────────────────────────────────

/// The basic characters that are not ASCII's.
fn basic_608(c: u8) -> char {
    match c {
        0x2a => 'á',
        0x5c => 'é',
        0x5e => 'í',
        0x5f => 'ó',
        0x60 => 'ú',
        0x7b => 'ç',
        0x7c => '÷',
        0x7d => 'Ñ',
        0x7e => 'ñ',
        0x7f => '█',
        c => c as char,
    }
}

/// The sixteen special characters, and the two extended sets of 32.
const SPECIAL_608: &str = "®°½¿™¢£♪à èâêîôû";
const EXTENDED_608: [&str; 2] = ["ÁÉÓÚÜü‘¡*'—©℠•“”ÀÂÇÈÊËëÎÏïÔÙùÛ«»", "ÃãÍÌìÒòÕõ{}\\^_|~ÄäÖöß¥¤│ÅåØø┌┐└┘"];

/// Scenarist closed captions: a timecode and the byte pairs sent from
/// it, one a frame, decoded as CEA-608's first channel. A pop-on caption
/// shows at its end-of-caption code; rolled-up and painted text as it
/// comes; an erase, a flip or a roll ends what is shown.
fn parse_scc(text: &str, out: &mut Subs) {
    let (mut buf, mut shown, mut live) = (String::new(), None::<(u64, String)>, false);
    let (mut last, mut other) = (0u16, false);
    fn end(shown: &mut Option<(u64, String)>, t: u64, out: &mut Subs) {
        if let Some((at, words)) = shown.take().filter(|s| !s.1.trim().is_empty()) {
            out.push(Some(at), Some(t), words);
        }
    }
    for line in text.lines() {
        let Some((code, words)) = line.trim().split_once(char::is_whitespace) else { continue };
        let Some(t0) = timecode(code, 29.97) else { continue };
        for (i, word) in words.split_whitespace().enumerate() {
            let Ok(word) = u16::from_str_radix(word, 16) else { continue };
            let t = t0 + frames_ms(i as u64, 29.97);
            // The top bit of each byte is parity.
            let (a, b) = ((word >> 8) as u8 & 0x7f, word as u8 & 0x7f);
            // Where text goes: on screen from now, or into the caption
            // being loaded.
            macro_rules! pen {
                () => {
                    if live { &mut shown.get_or_insert((t, String::new())).1 } else { &mut buf }
                };
            }
            if !(0x10..0x20).contains(&a) {
                last = 0;
                if !other {
                    pen!().extend([a, b].into_iter().filter(|c| *c >= 0x20).map(basic_608));
                }
                continue;
            }
            // A control code is sent twice: the second is the same one.
            if std::mem::replace(&mut last, word & 0x7f7f) == word & 0x7f7f {
                last = 0;
                continue;
            }
            // Bit 3 names the second channel: another caption stream.
            other = a & 8 != 0;
            if other {
                continue;
            }
            match (a, b) {
                (0x14, 0x20) => live = false,
                (0x14, 0x25..=0x27 | 0x29) => live = true,
                (0x14, 0x2f) => {
                    end(&mut shown, t, out);
                    shown = Some((t, std::mem::take(&mut buf)));
                }
                (0x14, 0x2c) => end(&mut shown, t, out),
                (0x14, 0x2d) if live => end(&mut shown, t, out),
                (0x14, 0x2e) => buf.clear(),
                (0x14, 0x21) => _ = pen!().pop(),
                (0x11, 0x30..=0x3f) => pen!().extend(SPECIAL_608.chars().nth(usize::from(b - 0x30))),
                (0x12 | 0x13, 0x20..=0x3f) => {
                    // An extended letter replaces the plain one sent before it.
                    let pen = pen!();
                    pen.pop();
                    pen.extend(EXTENDED_608[usize::from(a - 0x12)].chars().nth(usize::from(b - 0x20)));
                }
                (0x11, 0x20..=0x2f) => pen!().push(' '),
                // A row address: what follows starts a line.
                (0x10..=0x17, 0x40..=0x7f) => {
                    let pen = if live { shown.as_mut().map(|s| &mut s.1) } else { Some(&mut buf) };
                    if let Some(pen) = pen.filter(|p| !p.is_empty() && !p.ends_with('\n')) {
                        pen.push('\n');
                    }
                }
                _ => {}
            }
        }
    }
    if let Some((at, words)) = shown.filter(|s| !s.1.trim().is_empty()) {
        out.push(Some(at), None, words);
    }
}

// ── EBU STL ─────────────────────────────────────────────────────────────

/// An EBU STL text field's bytes as text, by the file's character table
/// (`00` Latin with floating accents, `01` Cyrillic, `02` Arabic, `03`
/// Greek, `04` Hebrew): `8A` breaks the line, `8F` is unused space, the
/// other control codes (colours, italics, boxes) are dropped.
fn ebu_text(b: &[u8], table: &str) -> String {
    let mut out = String::new();
    let mut accent = None;
    for &c in b {
        match c {
            0x8f => break,
            0x8a => out.push('\n'),
            0x20..=0x7e => out.push(c as char),
            0xa0..=0xff => match table {
                "00" => match c {
                    // ISO 6937: the accent comes first; Unicode's follows.
                    0xc1..=0xcf => {
                        accent = "\u{300}\u{301}\u{302}\u{303}\u{304}\u{306}\u{307}\u{308}\0\u{30a}\u{327}\0\u{30b}\u{328}\u{30c}"
                            .chars()
                            .nth(usize::from(c - 0xc1))
                            .filter(|a| *a != '\0');
                        continue;
                    }
                    0xa0..=0xbf => out.push(c as char),
                    _ => out.push(match c {
                        0xe1 => 'Æ',
                        0xe2 => 'Đ',
                        0xe8 => 'Ł',
                        0xe9 => 'Ø',
                        0xea => 'Œ',
                        0xf1 => 'æ',
                        0xf2 => 'đ',
                        0xf8 => 'ł',
                        0xf9 => 'ø',
                        0xfa => 'œ',
                        0xfb => 'ß',
                        _ => '\u{fffd}',
                    }),
                },
                // ISO 8859-5 to -8: each a block of Unicode, shifted.
                "01" => out.extend(char::from_u32(u32::from(c) - 0xa0 + 0x400)),
                "02" => out.extend(char::from_u32(u32::from(c) - 0xa0 + 0x600)),
                "03" => out.extend(char::from_u32(u32::from(c) - 0xa0 + 0x370)),
                "04" if c >= 0xe0 => out.extend(char::from_u32(u32::from(c) - 0xe0 + 0x5d0)),
                _ => out.push('\u{fffd}'),
            },
            _ => {}
        }
        out.extend(accent.take());
    }
    out
}

/// EBU STL: a 1024-byte general block (the programme, the language, the
/// frame rate), then 128-byte text blocks, each with its timecodes in
/// and out; a subtitle too long for one block goes on in the next.
fn parse_ebu_stl(b: &[u8], out: &mut Subs) {
    let field = |at, n| latin(part(b, at, n));
    let fps = if field(3, 8) == "STL30.01" { 30.0 } else { 25.0 };
    let table = field(12, 2);
    out.lang = match field(14, 2).as_str() {
        "06" => "Czech",
        "07" => "Danish",
        "08" => "German",
        "09" => "English",
        "0A" => "Spanish",
        "0F" => "French",
        "15" => "Italian",
        "1B" => "Hungarian",
        "1D" => "Dutch",
        "1E" => "Norwegian",
        "20" => "Polish",
        "21" => "Portuguese",
        "27" => "Finnish",
        "28" => "Swedish",
        "56" => "Russian",
        _ => "",
    }
    .to_string();
    out.fact("title", field(16, 32));
    out.fact("episode", field(48, 32));
    out.fact("translated title", field(80, 32));
    out.fact("frames a second", fps.to_string());
    out.fact(
        "character table",
        match table.as_str() {
            "00" => "Latin",
            "01" => "Cyrillic",
            "02" => "Arabic",
            "03" => "Greek",
            "04" => "Hebrew",
            _ => "",
        },
    );
    let mut words = String::new();
    for block in b.get(1024..).unwrap_or(&[]).as_chunks::<128>().0 {
        // A user-data block and a comment are no subtitle.
        if block[3] == 0xfe || block[15] != 0 {
            continue;
        }
        words.push_str(&ebu_text(&block[16..], &table));
        if block[3] != 0xff {
            continue;
        }
        let time = |at: usize| {
            let t = &block[at..at + 4];
            (u64::from(t[0]) * 3600 + u64::from(t[1]) * 60 + u64::from(t[2])) * 1000 + frames_ms(u64::from(t[3]), fps)
        };
        let text = std::mem::take(&mut words);
        if !text.trim().is_empty() {
            out.push(Some(time(5)), Some(time(9)), text);
        }
    }
}

// ── pictures: PGS, VobSub ───────────────────────────────────────────────

/// PGS (a Blu-ray's `.sup`): segments, each `PG`, its time, its kind and
/// its length. A composition that holds objects shows a picture at its
/// time; the next composition ends it.
fn parse_pgs(b: &[u8], out: &mut Subs) {
    let mut at = 0;
    while let (Some(b"PG"), Some(pts), Some(kind), Some(n)) =
        (cut(b, at, 2), be(b, at + 2, 4), be(b, at + 10, 1), be(b, at + 11, 2))
    {
        if kind == 0x16 {
            let body = part(b, at + 13, n);
            if let (Some(w), Some(h)) = (be(body, 0, 2), be(body, 2, 2)) {
                out.fact("picture", format!("{w} × {h}"));
            }
            out.close(pts / 90);
            if be(body, 10, 1).is_some_and(|objects| objects > 0) {
                out.push(Some(pts / 90), None, "");
            }
        }
        at += 13 + n;
    }
    out.what = "pictures, not text";
}

/// The length of the MPEG pack header at `at`: MPEG-2's 14 bytes and its
/// stuffing, MPEG-1's 12.
fn pack_len(b: &[u8], at: u64) -> Option<u64> {
    if be(b, at, 4)? != 0x1BA {
        return None;
    }
    Some(at + if be(b, at + 4, 1)? & 0xc0 == 0x40 { 14 + (be(b, at + 13, 1)? & 7) } else { 12 })
}

/// A VobSub `.sub`: an MPEG program stream whose private-stream packets
/// are subpictures. Each packet with a time starts one; how long it
/// stays is inside the picture's own commands, not read here.
fn parse_vobsub_stream(b: &[u8], out: &mut Subs) {
    let mut at = 0;
    let mut streams = Vec::new();
    while let Some(code) = be(b, at, 4) {
        at = match code {
            0x1BA => match pack_len(b, at) {
                Some(next) => next,
                None => break,
            },
            0x1BB..=0x1FF => {
                let Some(n) = be(b, at + 4, 2) else { break };
                let (flags, header) = (be(b, at + 7, 1).unwrap_or(0), be(b, at + 8, 1).unwrap_or(0));
                let stream = be(b, at + 9 + header, 1).filter(|s| code == 0x1BD && (0x20..=0x3f).contains(s));
                if let (Some(stream), true, Some(p)) = (stream, flags & 0x80 != 0, cut(b, at + 9, 5)) {
                    let p = p.iter().map(|&x| u64::from(x)).collect::<Vec<_>>();
                    let pts = (p[0] >> 1 & 7) << 30 | p[1] << 22 | (p[2] >> 1) << 15 | p[3] << 7 | p[4] >> 1;
                    if !streams.contains(&stream) {
                        streams.push(stream);
                    }
                    out.push(Some(pts / 90), None, format!("stream {}", stream - 0x20));
                }
                at + 6 + n
            }
            // Not a start code: the next byte may begin one.
            _ => at + 1,
        };
    }
    out.unlabel();
    out.fact("streams", streams.len().to_string());
    out.what = "pictures, not text";
}

/// A VobSub `.idx`: the picture size, each language's stream, and when
/// each picture shows; the pictures are in the `.sub` beside it.
fn parse_vobsub_index(text: &str, out: &mut Subs) {
    let (mut langs, mut lang) = (Vec::new(), "");
    for line in text.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("size:") {
            out.fact("picture", v.trim().replace('x', " × "));
        } else if let Some(v) = line.strip_prefix("id:") {
            lang = v.split(',').next().unwrap_or("").trim();
            if !lang.is_empty() && !langs.contains(&lang) {
                langs.push(lang);
            }
        } else if let Some(v) = line.strip_prefix("timestamp:") {
            // `hh:mm:ss:mmm`: the last field is milliseconds.
            let stamp = v.split(',').next().unwrap_or("").trim();
            if let Some(at) = stamp.rsplit_once(':').and_then(|(clock, ms)| ms_of(&format!("{clock}.{ms}"))) {
                out.push(Some(at), None, lang);
            }
        }
    }
    out.unlabel();
    out.lang = langs.join(", ");
    out.what = "its pictures are in the .sub beside it";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(parse: fn(&str, &mut Subs), text: &str) -> Subs {
        let mut out = Subs::default();
        parse(text, &mut out);
        out
    }

    /// The cues as `(at, to, text)`.
    fn cues(out: &Subs) -> Vec<(&str, &str, &str)> {
        out.cues.iter().map(|c| (c.at.as_str(), c.to.as_str(), c.text.as_str())).collect()
    }

    fn detected(bytes: &[u8], name: &str) -> &'static str {
        crate::detect::detect_name(bytes, name).format.id
    }

    #[test]
    fn srt_cues_keep_their_times_and_lines() {
        let s = "1\n00:00:01,500 --> 00:00:03,000\nHello there\nsecond line\n\n2\n00:00:04,000 --> 00:00:05,000\nBye\n";
        let out = parsed(parse_srt, s);
        assert_eq!(cues(&out), [("0:01.500", "0:03.000", "Hello there\nsecond line"), ("0:04.000", "0:05.000", "Bye")]);
        assert_eq!(detected(s.as_bytes(), "a.txt"), "srt");
    }

    #[test]
    fn srt_reads_past_an_hour_through_markup_and_sloppy_blocks() {
        // Past an hour, tags, a position block, a number glued to the text
        // before it, and a line with no timing at all.
        let s = "1\n01:02:03,004 --> 01:02:05,000 X1:10 Y1:20\n<i>Hi</i> <font color=\"#fff\">you</font>\n{\\an8}Up &amp; 1 < 2\n2\n01:02:06,000 --> 01:02:07,000\n- <b>A</b>\n- B\n\nloose\n";
        let out = parsed(parse_srt, s);
        assert_eq!(
            cues(&out),
            [
                ("1:02:03.004", "1:02:05.000", "Hi you\nUp & 1 < 2"),
                ("1:02:06.000", "1:02:07.000", "- A\n- B"),
                ("", "", "loose")
            ]
        );
    }

    #[test]
    fn a_subtitle_behind_a_byte_order_mark_with_crlf_is_still_one() {
        let s = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,000\r\nHi\r\n";
        assert_eq!(detected(s.as_bytes(), "a.srt"), "srt");
        let f = crate::scratch::file("a.srt", s);
        let doc = read(&f, None).unwrap();
        assert_eq!(doc.summary, "SubRip subtitles · 1 cue");
        assert!(matches!(&doc.body, Body::Cues { cues } if cues[0].text == "Hi" && cues[0].to == "0:02.000"));
        // UTF-16 too.
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(s[3..].encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(detected(&wide, "a.srt"), "srt");
    }

    #[test]
    fn webvtt_reads_as_srt_does() {
        let out = parsed(parse_webvtt, "WEBVTT\n\n00:01.000 --> 00:02.000\nHi\n");
        assert_eq!(cues(&out), [("0:01.000", "0:02.000", "Hi")]);
    }

    #[test]
    fn webvtt_drops_its_header_notes_styles_and_settings() {
        let s = "WEBVTT - a title\nKind: captions\nLanguage: en\n\nSTYLE\n::cue { color: red }\n\nNOTE a\nnote --> x\n\nintro\n00:01.000 --> 00:02.000 position:10% align:start\n<v Ann>Hello <c.loud>there</c>\n\n01:00:00.000 --> 01:00:01.500\n<00:00:01.000>Late\n";
        let out = parsed(parse_webvtt, s);
        assert_eq!(
            cues(&out),
            [("0:01.000", "0:02.000", "Ann: Hello there"), ("1:00:00.000", "1:00:01.500", "<00:00:01.000>Late")]
        );
        assert_eq!(out.lang, "en");
    }

    #[test]
    fn ass_dialogue_lines_split_on_their_format() {
        let s =
            "[Events]\nFormat: Layer, Start, End, Style, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,Hi\\Nthere\n";
        assert_eq!(cues(&parsed(parse_ass, s)), [("0:01.000", "0:02.000", "Hi\nthere")]);
    }

    #[test]
    fn ass_drops_overrides_drawings_and_comments_and_keeps_the_speaker() {
        let s = "[Script Info]\nTitle: Demo\nPlayResX: 640\nPlayResY: 480\n\n[V4+ Styles]\nFormat: Name, Fontname\nStyle: Default,Arial\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,1:00:01.00,1:00:02.50,Default,Ann,0,0,0,,{\\pos(1,2)\\an8}Hi, {\\k20}you\\hall\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\p1}m 0 0 l 1 1{\\p0}\nComment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,no\n";
        let out = parsed(parse_ass, s);
        assert_eq!(cues(&out), [("1:00:01.000", "1:00:02.500", "Ann: Hi, you all")]);
        assert_eq!(out.facts, [("title", "Demo".into()), ("script size", "640 × 480".into()), ("styles", "1".into())]);
        assert_eq!(detected(s.as_bytes(), "a.txt"), "ass");
    }

    #[test]
    fn malformed_microdvd_text_is_skipped_not_sliced() {
        // A two-byte letter before `}` used to cut inside the character.
        let out = parsed(parse_microdvd, "Þ}\n{1}{2}Hi\n{}{}\n");
        assert_eq!(out.cues.len(), 1);
        assert_eq!(out.cues[0].text, "Hi");
    }

    #[test]
    fn microdvd_takes_its_frame_rate_from_its_first_line() {
        let s = "{1}{1}23.976\n{24}{48}{y:i}Hi|/there\n{100}{}open\n";
        let out = parsed(parse_microdvd, s);
        assert_eq!(cues(&out), [("0:01.001", "0:02.002", "Hi\nthere"), ("0:04.171", "", "open")]);
        assert_eq!(out.facts[0].1, "23.976");
        assert!(parsed(parse_microdvd, "{25}{50}Hi\n").facts[0].1.starts_with("25 (assumed"));
        assert_eq!(detected(s.as_bytes(), "a.sub"), "microdvd");
        assert_eq!(detected(s.as_bytes(), "a.txt"), "microdvd");
    }

    #[test]
    fn lrc_orders_its_lines_by_time() {
        let out = parsed(parse_lrc, "[00:02.00]second\n[00:01.00]first\n");
        assert_eq!(cues(&out), [("0:01.000", "", "first"), ("0:02.000", "", "second")]);
    }

    #[test]
    fn lrc_reads_its_tags_repeats_and_word_times() {
        let s = "[ti:Song]\n[ar:Band]\n[offset:+250]\n[00:01.00][01:02:50]<00:01.00>La <00:01.50>la\n[61:05]end\n";
        let out = parsed(parse_lrc, s);
        assert_eq!(cues(&out), [("0:01.000", "", "La la"), ("1:02.500", "", "La la"), ("1:01:05.000", "", "end")]);
        assert_eq!(out.facts, [("title", "Song".into()), ("artist", "Band".into()), ("offset", "+250 ms".into())]);
        assert_eq!(detected(s.as_bytes(), "a.txt"), "lrc");
    }

    #[test]
    fn mpl2_counts_in_tenths() {
        let s = "[10][25]Hi|/there\n[30][600]Bye\n";
        assert_eq!(
            cues(&parsed(parse_mpl2, s)),
            [("0:01.000", "0:02.500", "Hi\nthere"), ("0:03.000", "1:00.000", "Bye")]
        );
        assert_eq!(detected(s.as_bytes(), "a.txt"), "mpl2");
        assert_eq!(detected(s.as_bytes(), "a.mpl"), "mpl2");
    }

    #[test]
    fn sami_shows_each_sync_until_the_next() {
        let s = "<SAMI>\n<HEAD><TITLE>Film</TITLE><STYLE TYPE=\"text/css\"><!--\n.ENCC {Name: English; lang: en-US;}\n--></STYLE></HEAD>\n<BODY>\n<SYNC Start=1000><P Class=ENCC>Hello<br>you &amp; me\n<SYNC Start=\"2500\"><P Class=ENCC>&nbsp;\n<SYNC Start=3600000><P>Late\n</BODY></SAMI>\n";
        let out = parsed(parse_sami, s);
        assert_eq!(cues(&out), [("0:01.000", "0:02.500", "Hello\nyou & me"), ("1:00:00.000", "", "Late")]);
        assert_eq!((out.lang.as_str(), out.facts[0].1.as_str()), ("en-US", "Film"));
        assert_eq!(detected(s.as_bytes(), "a.smi"), "sami");
        assert_eq!(detected(s.as_bytes(), "a.txt"), "sami");
    }

    #[test]
    fn ttml_reads_clocks_offsets_frames_and_breaks() {
        let s = "<?xml version=\"1.0\"?>\n<tt xmlns=\"http://www.w3.org/ns/ttml\" xmlns:ttp=\"http://www.w3.org/ns/ttml#parameter\" xml:lang=\"en\" ttp:frameRate=\"25\">\n<head><metadata><ttm:title>Film</ttm:title></metadata></head>\n<body><div>\n<p begin=\"00:00:01.000\" end=\"00:00:02.500\">Hello<br/>\n  <span tts:fontStyle=\"italic\">you</span></p>\n<p begin=\"3s\" dur=\"500ms\">Off</p>\n<p begin=\"01:00:00:05\" end=\"90000f\">Frames</p>\n</div></body></tt>";
        let out = parsed(parse_xml, s);
        assert_eq!(
            cues(&out),
            [
                ("0:01.000", "0:02.500", "Hello\nyou"),
                ("0:03.000", "0:03.500", "Off"),
                ("1:00:00.200", "1:00:00.000", "Frames")
            ]
        );
        assert_eq!((out.lang.as_str(), out.facts[0].1.as_str()), ("en", "Film"));
        for name in ["a.ttml", "a.dfxp", "a.itt", "a.xml"] {
            assert_eq!(detected(s.as_bytes(), name), "ttml", "{name}");
        }
        // No declaration: the root alone says it.
        assert_eq!(detected(b"<tt xml:lang=\"en\"><body/></tt>", "a.txt"), "ttml");
    }

    #[test]
    fn usf_reads_its_subtitles_and_language() {
        let s = "<?xml version=\"1.0\"?><USFSubtitles version=\"1.0\"><metadata><title>T</title><language code=\"eng\">English</language></metadata><subtitles><subtitle start=\"00:00:01.000\" stop=\"00:00:02.000\"><text style=\"x\">Hi<br/>you</text></subtitle></subtitles></USFSubtitles>";
        let out = parsed(parse_xml, s);
        assert_eq!(cues(&out), [("0:01.000", "0:02.000", "Hi\nyou")]);
        assert_eq!(out.lang, "eng");
        assert_eq!(detected(s.as_bytes(), "a.usf"), "usf");
    }

    #[test]
    fn ttxt_shows_each_sample_until_the_next() {
        let s = "<?xml version=\"1.0\"?><TextStream version=\"1.1\"><TextStreamHeader width=\"400\" height=\"60\"/><TextSample sampleTime=\"00:00:01.000\" text=\"'Hi' 'you'\"/><TextSample sampleTime=\"00:00:02.000\" xml:space=\"preserve\">In</TextSample><TextSample sampleTime=\"00:00:03.000\" text=\"\"/></TextStream>";
        let out = parsed(parse_ttxt, s);
        assert_eq!(cues(&out), [("0:01.000", "0:02.000", "Hi you"), ("0:02.000", "0:03.000", "In")]);
        assert_eq!(out.facts, [("picture", "400 × 60".into())]);
        assert_eq!(detected(s.as_bytes(), "a.ttxt"), "ttxt");
    }

    #[test]
    fn realtext_shows_each_time_until_its_end_or_the_next() {
        let s = "<window duration=\"0:10\" bgcolor=\"black\">\n<time begin=\"1.5\"/>Hello<br/>you\n<time begin=\"0:03\" end=\"0:04.2\"/><clear/>Bye\n<time begin=\"1:00:00\"/>Late\n</window>";
        let out = parsed(parse_realtext, s);
        assert_eq!(
            cues(&out),
            [("0:01.500", "0:03.000", "Hello\nyou"), ("0:03.000", "0:04.200", "Bye"), ("1:00:00.000", "", "Late")]
        );
        assert_eq!(detected(s.as_bytes(), "a.rt"), "realtext");
    }

    #[test]
    fn subviewer_and_sbv_read_their_pairs() {
        let s = "[INFORMATION]\n[TITLE]Film\n[AUTHOR]Me\n[END INFORMATION]\n[SUBTITLE]\n[COLF]&HFFFFFF,[STYLE]bd,[SIZE]18,[FONT]Arial\n00:00:01.00,00:00:02.50\nHi[br]you\n\n01:00:00.00,01:00:01.00\nLate\n";
        let out = parsed(parse_subviewer, s);
        assert_eq!(cues(&out), [("0:01.000", "0:02.500", "Hi\nyou"), ("1:00:00.000", "1:00:01.000", "Late")]);
        assert_eq!(out.facts, [("title", "Film".into()), ("author", "Me".into())]);
        assert_eq!(detected(s.as_bytes(), "a.sub"), "subviewer");
        let sbv = "0:00:01.000,0:00:02.500\nHi, you\nthere\n\n0:00:03.000,0:00:04.000\nBye, now\n";
        assert_eq!(cues(&parsed(parse_subviewer, sbv))[0], ("0:01.000", "0:02.500", "Hi, you\nthere"));
        assert_eq!(detected(sbv.as_bytes(), "a.sbv"), "sbv");
        assert_eq!(detected(sbv.as_bytes(), "a.txt"), "sbv");
        // The first version: a time alone on its line, then the text.
        let one = "[TITLE]\nFilm\n[BEGIN]\n******** START SCRIPT ********\n[00:00:01]\nHi|you\n[00:00:03]\n\n[00:00:05]\nBye\n";
        assert_eq!(cues(&parsed(parse_subviewer, one)), [("0:01.000", "0:03.000", "Hi\nyou"), ("0:05.000", "", "Bye")]);
        assert_eq!(detected(one.as_bytes(), "a.sub"), "subviewer");
    }

    #[test]
    fn qttext_counts_its_fraction_in_its_timescale() {
        let s = "{QTtext}{timescale:100}{font:Geneva}{size:12}\n[00:00:01.50]\n{justify:center}Hi\nyou\n[00:00:03.00]\n\n[01:00:00.00]\nLate\n";
        let out = parsed(parse_qttext, s);
        assert_eq!(cues(&out), [("0:01.500", "0:03.000", "Hi\nyou"), ("1:00:00.000", "", "Late")]);
        assert_eq!(detected(s.as_bytes(), "a.txt"), "qttext");
    }

    #[test]
    fn aqtitle_counts_frames() {
        let s = "-->> 000025\nHi\nyou\n\n-->> 000050\n\n-->> 000100\nBye\n";
        let out = parsed(parse_aqtitle, s);
        assert_eq!(cues(&out), [("0:01.000", "0:02.000", "Hi\nyou"), ("0:04.000", "", "Bye")]);
        assert_eq!(detected(s.as_bytes(), "a.aqt"), "aqtitle");
        assert_eq!(detected(s.as_bytes(), "a.txt"), "aqtitle");
    }

    #[test]
    fn scc_decodes_a_pop_on_caption_and_a_roll_up() {
        // Load, a row, "Hello", a second row, "you" and a note, flip; then erase.
        let s = "Scenarist_SCC V1.0\n\n00:00:01:00\t9420 9420 9470 9470 c8e5 ecec ef80 94f2 94f2 79ef 7580 9137 9137 942f 942f\n\n00:00:03:00\t942c 942c\n\n01:00:00:00\t9425 9425 94ad 94ad c1e2 9220 9220\n\n01:00:02:00\t94ad 94ad\n";
        let out = parsed(parse_scc, s);
        let c = cues(&out);
        assert_eq!(c[0].2, "Hello\nyou♪");
        assert_eq!((c[0].0, c[0].1), ("0:01.434", "0:03.000"));
        // Rolled up: shown as it comes, "Ab" with its b made Á, until the roll.
        assert_eq!(c[1], ("1:00:00.133", "1:00:02.000", "AÁ"));
        assert_eq!(detected(s.as_bytes(), "a.scc"), "scc");
        assert_eq!(detected(s.as_bytes(), "a.txt"), "scc");
    }

    #[test]
    fn jacosub_counts_its_last_field_in_its_time_units() {
        let s = "#TITLE Film\n#T 100\n0:00:01.50 0:00:02.00 D Hi\\nyou {a comment}\n0:00:03.00 0:00:04.00 {c} \\Ibold\\i~text\n";
        let out = parsed(parse_jacosub, s);
        assert_eq!(cues(&out), [("0:01.500", "0:02.000", "Hi\nyou"), ("0:03.000", "0:04.000", "bold text")]);
        assert_eq!(detected(s.as_bytes(), "a.jss"), "jacosub");
        assert_eq!(detected(s.as_bytes(), "a.txt"), "jacosub");
        // Thirty units a second when the file names none.
        assert_eq!(cues(&parsed(parse_jacosub, "0:00:01.15 0:00:02.00 D Hi\n"))[0].0, "0:01.500");
    }

    #[test]
    fn pjs_counts_in_tenths() {
        let s = "   10,   25,\"Hi|you\"\n   30,   40,\"Bye, now\"\n   50,   60,\"x\"\n";
        assert_eq!(
            cues(&parsed(parse_pjs, s))[..2],
            [("0:01.000", "0:02.500", "Hi\nyou"), ("0:03.000", "0:04.000", "Bye, now")]
        );
        assert_eq!(detected(s.as_bytes(), "a.pjs"), "pjs");
        assert_eq!(detected(s.as_bytes(), "a.txt"), "pjs");
    }

    #[test]
    fn vplayer_shows_each_line_until_the_next() {
        let s = "0:00:01:Hi|you\n0:00:03:\n1:00:00:Late\n";
        let out = parsed(parse_vplayer, s);
        assert_eq!(cues(&out), [("0:01.000", "0:03.000", "Hi\nyou"), ("1:00:00.000", "", "Late")]);
        // A lead only: a name that says text keeps it.
        assert_eq!(detected(s.as_bytes(), "a.sub"), "vplayer");
        assert_eq!(detected(s.as_bytes(), "a.md"), "markdown");
    }

    #[test]
    fn spruce_stl_reads_its_timecodes() {
        let s = "$FontName = Arial\n//a comment\n00:00:01:15 , 00:00:02:00 , Hi | ^Iyou^I\n01:00:00:00 , 01:00:01:00 , Late, really\n";
        let out = parsed(parse_spruce, s);
        assert_eq!(cues(&out), [("0:01.500", "0:02.000", "Hi\nyou"), ("1:00:00.000", "1:00:01.000", "Late, really")]);
        assert_eq!(detected(s.as_bytes(), "a.stl"), "sprucestl");
        assert_eq!(detected(s.as_bytes(), "a.txt"), "sprucestl");
    }

    #[test]
    fn mpsub_counts_each_wait_from_the_last_end() {
        let s = "TITLE=Film\nFORMAT=TIME\n\n1 1.5\nHi\nyou\n\n0.5 2\nBye\n";
        let out = parsed(parse_mpsub, s);
        assert_eq!(cues(&out), [("0:01.000", "0:02.500", "Hi\nyou"), ("0:03.000", "0:05.000", "Bye")]);
        assert_eq!(detected(s.as_bytes(), "a.sub"), "mpsub");
        assert_eq!(cues(&parsed(parse_mpsub, "FORMAT=25\n\n25 50\nHi\n")), [("0:01.000", "0:03.000", "Hi")]);
    }

    #[test]
    fn a_vobsub_index_lists_when_each_picture_shows() {
        let s = "# VobSub index file, v7 (do not modify this line!)\nsize: 720x576\nid: en, index: 0\ntimestamp: 00:00:01:500, filepos: 000000000\ntimestamp: 01:00:00:000, filepos: 000001000\nid: de, index: 1\ntimestamp: 00:00:02:000, filepos: 000002000\n";
        let out = parsed(parse_vobsub_index, s);
        assert_eq!(cues(&out), [("0:01.500", "", "en"), ("1:00:00.000", "", "en"), ("0:02.000", "", "de")]);
        assert_eq!((out.lang.as_str(), out.facts[0].1.as_str()), ("en, de", "720 × 576"));
        assert_eq!(detected(s.as_bytes(), "a.idx"), "vobsub");
        let f = crate::scratch::file("a.idx", s);
        assert_eq!(
            read(&f, None).unwrap().summary,
            "VobSub subtitles · 3 cues · en, de · its pictures are in the .sub beside it"
        );
    }

    /// A PES packet of private stream 1 with a time, for subpicture stream 0.
    fn subpicture(pts: u64) -> Vec<u8> {
        let p = [
            0x21 | (pts >> 29 & 0xe) as u8,
            (pts >> 22) as u8,
            1 | (pts >> 14) as u8,
            (pts >> 7) as u8,
            1 | (pts << 1) as u8,
        ];
        let mut b = b"\0\0\x01\xba\x44\0\x04\0\x04\x01\x01\x89\xc3\xf8\0\0\x01\xbd\0\x0b\x81\x80\x05".to_vec();
        b.extend_from_slice(&p);
        b.extend_from_slice(&[0x20, 0, 0]);
        b
    }

    #[test]
    fn a_vobsub_stream_counts_its_timed_packets() {
        let b = [subpicture(90_000), subpicture(90_000 * 3600)].concat();
        assert_eq!(detected(&b, "a.sub"), "vobsub");
        let mut out = Subs::default();
        parse_vobsub_stream(&b, &mut out);
        assert_eq!(cues(&out), [("0:01.000", "", ""), ("1:00:00.000", "", "")]);
        assert_eq!(out.facts, [("streams", "1".into())]);
        // A program stream of anything else stays one.
        assert_eq!(
            detected(
                b"\0\0\x01\xba\x44\0\x04\0\x04\x01\x01\x89\xc3\xf8\0\0\x01\xe0\0\x08\x81\x80\x05\x21\0\x01\0\x01",
                "a.mpg"
            ),
            "mpeg"
        );
    }

    /// A PGS segment: its time, its kind, its body.
    fn segment(pts: u32, kind: u8, body: &[u8]) -> Vec<u8> {
        [b"PG", &pts.to_be_bytes()[..], &[0; 4], &[kind], &(body.len() as u16).to_be_bytes(), body].concat()
    }

    #[test]
    fn pgs_shows_a_picture_from_one_composition_to_the_next() {
        let pcs = |objects: u8| [&[7, 0x80, 4, 0x38, 0x10, 0, 1, 0x80, 0, 0][..], &[objects]].concat();
        let b = [
            segment(90_000, 0x16, &pcs(1)),
            segment(90_000, 0x80, &[]),
            segment(270_000, 0x16, &pcs(0)),
            segment(270_000, 0x80, &[]),
        ]
        .concat();
        assert_eq!(detected(&b, "a.sup"), "pgs");
        assert_eq!(detected(&b, "a.bin"), "pgs");
        let f = crate::scratch::file("a.sup", &b);
        let doc = read(&f, None).unwrap();
        assert_eq!(doc.summary, "PGS subtitles · 1 cue · pictures, not text");
        assert!(
            matches!(&doc.body, Body::Cues { cues } if (cues[0].at.as_str(), cues[0].to.as_str()) == ("0:01.000", "0:03.000"))
        );
        assert!(doc.meta.iter().any(|m| m.k == "picture" && m.v == "1920 × 1080"), "{:?}", doc.meta);
    }

    /// An EBU STL text block: its extension number, its times in and out, its text.
    type Block<'a> = (u8, [u8; 4], [u8; 4], &'a [u8]);

    /// An EBU STL file: its general block, then its text blocks.
    fn ebu(blocks: &[Block]) -> Vec<u8> {
        let mut b = vec![b' '; 1024];
        b[..16].copy_from_slice(b"850STL25.0110009");
        b[16..20].copy_from_slice(b"Film");
        for (n, (ebn, tci, tco, text)) in blocks.iter().enumerate() {
            let mut t = vec![0x8f; 128];
            t[..16].copy_from_slice(&[
                0, n as u8, 0, *ebn, 0, tci[0], tci[1], tci[2], tci[3], tco[0], tco[1], tco[2], tco[3], 20, 2, 0,
            ]);
            t[16..16 + text.len()].copy_from_slice(text);
            b.extend_from_slice(&t);
        }
        b
    }

    #[test]
    fn an_ebu_stl_reads_its_blocks_and_its_accents() {
        // Italics on, "H", an acute e, a line break, a colour code; a long
        // subtitle goes on in a second block; a user-data block is none.
        let b = ebu(&[
            (0xff, [0, 0, 1, 0], [0, 0, 2, 12], b"\x80H\xc2e\x8a\x07you"),
            (0x00, [1, 0, 0, 0], [1, 0, 1, 0], b"Long "),
            (0xff, [1, 0, 0, 0], [1, 0, 1, 0], b"one"),
            (0xfe, [0; 4], [0; 4], b"data"),
        ]);
        assert_eq!(detected(&b, "a.stl"), "ebustl");
        assert_eq!(detected(&b, "a.bin"), "ebustl");
        let f = crate::scratch::file("a.stl", &b);
        let doc = read(&f, None).unwrap();
        assert_eq!(doc.summary, "EBU STL subtitles · 2 cues · English");
        let Body::Cues { cues } = &doc.body else { panic!() };
        assert_eq!(
            (cues[0].at.as_str(), cues[0].to.as_str(), cues[0].text.as_str()),
            ("0:01.000", "0:02.480", "He\u{301}\nyou")
        );
        assert_eq!((cues[1].at.as_str(), cues[1].text.as_str()), ("1:00:00.000", "Long one"));
        assert!(doc.meta.iter().any(|m| m.k == "title" && m.v == "Film"), "{:?}", doc.meta);
    }

    #[test]
    fn overlapping_cues_are_counted() {
        let s = "1\n00:00:01,000 --> 00:00:05,000\nA\n\n2\n00:00:02,000 --> 00:00:03,000\nB\n\n3\n00:00:04,000 --> 00:00:06,000\nC\n\n4\n00:00:06,000 --> 00:00:07,000\nD\n";
        let f = crate::scratch::file("a.srt", s);
        let doc = read(&f, None).unwrap();
        assert!(doc.meta.iter().any(|m| m.k == "overlapping" && m.v == "2 cues"), "{:?}", doc.meta);
        assert!(doc.meta.iter().any(|m| m.k == "ends at" && m.v == "0:07.000"));
    }

    #[test]
    fn plain_words_and_tables_are_no_subtitles() {
        for s in [
            "hello\n",
            "Dear Ann,\nsee you at 10:30, or 11:00.\n",
            "a,b,c\n1,2,3\n4,5,6\n",
            "[section]\nkey=value\n",
            "12:00:01 started\n12:00:02 stopped\n12:00:03 done\n",
            "12:00:01: started\n12:00:02: stopped\n12:00:03: done\n",
            "{\"a\": 1}\n",
            "<html><body>x</body></html>",
            "1 --> 2",
            "[1] a footnote\n[2] another\n",
        ] {
            assert_eq!(sniff(s).map(|(hit, _)| hit.0), None, "{s}");
        }
        assert_eq!(magic(b"PGP MESSAGE and more bytes"), None);
        assert_eq!(magic(b"123STLab.01"), None);
    }

    #[test]
    fn hostile_text_and_bytes_never_panic() {
        let texts = [
            "",
            "-->",
            "é --> é\né",
            "99999999999999999999:00:00,000 --> 1\nx",
            "[",
            "[]",
            "[é:é]é",
            "[00:01.00]<é",
            "{",
            "{1}{",
            "{é}{é}é",
            "[1][",
            "Dialogue:",
            "Dialogue: ,,,,{\\p",
            "Format:\nDialogue: {",
            "<SYNC",
            "<sync start=é><sync start=99999999999999999999999>",
            "<tt><p begin=\"é\" end=\"1e999s\" dur=\"-1s\">é<br/></tt>",
            "<TextSample sampleTime=\"é\">",
            "<time begin=\"é\"/>é<time begin=\"1\"",
            "[00:00:01.é]\né",
            "-->> é",
            "00:00:01:00\tzz 9420 94 é 9137 9220 9320 942f 9421 9421",
            "#T 0\n0:00:01.99999999999999999999 0:00:02.00 \\",
            "1,2,\"",
            "0:00:01",
            "é:00:01:é",
            "00:00:01:00 , é",
            "FORMAT=é\n1e308 1e308\nx\n\n1e308 1e308\ny",
            "timestamp: é\nid:\nsize:",
            "00:00:01.00,é",
        ];
        let parsers: [fn(&str, &mut Subs); 19] = [
            parse_srt,
            parse_webvtt,
            parse_ass,
            parse_lrc,
            parse_microdvd,
            parse_mpl2,
            parse_sami,
            parse_xml,
            parse_ttxt,
            parse_realtext,
            parse_subviewer,
            parse_qttext,
            parse_aqtitle,
            parse_scc,
            parse_jacosub,
            parse_pjs,
            parse_vplayer,
            parse_spruce,
            parse_mpsub,
        ];
        for t in texts {
            for parse in parsers {
                parse(t, &mut Subs::default());
            }
            parse_vobsub_index(t, &mut Subs::default());
            _ = sniff(t);
            _ = untag(t);
            for id in ["txt", "csv", "xml", "mpeg"] {
                _ = refine(id, t.as_bytes());
            }
        }
        // Every binary reader over cut and lying bytes.
        let good = [ebu(&[(0xff, [0, 0, 1, 0], [0, 0, 2, 0], b"Hi")]), subpicture(90_000), segment(1, 0x16, &[0; 11])];
        for b in &good {
            for cut in 0..b.len() {
                for bytes in [&b[..cut], &[&b[..cut], &[0xff; 9][..]].concat()[..]] {
                    parse_ebu_stl(bytes, &mut Subs::default());
                    parse_pgs(bytes, &mut Subs::default());
                    parse_vobsub_stream(bytes, &mut Subs::default());
                    _ = magic(bytes);
                    _ = refine("mpeg", bytes);
                }
            }
        }
    }
}
