//! Subtitles and lyrics: SRT, WebVTT, ASS/SSA, LRC and MicroDVD, as cues
//! with their times.

use crate::registry;
use crate::schema::{Body, Cue, Doc};
use crate::util;
use std::path::Path;

/// Read a subtitle file.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("srt").unwrap());
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let (text, encoding) = util::decode(&bytes);
    let text = util::lf(&text);
    let cues = match id.as_str() {
        "vtt" => parse_webvtt(&text),
        "ass" => parse_ass(&text),
        "lrc" => parse_lrc(&text),
        "microdvd" => parse_microdvd(&text),
        _ => parse_srt(&text),
    };
    let mut doc = fmt
        .doc(path)
        .meta("size", util::size(bytes.len() as u64))
        .meta("encoding", encoding)
        .meta("cues", cues.len().to_string());
    if let Some(last) = cues.last() {
        doc = doc.meta("ends at", last.to.clone());
    }
    Ok(doc.summary(format!("{} · {} cues", fmt.label(), cues.len())).body(Body::Cues { cues }))
}

/// `00:01:02,500` / `00:01:02.500` as `1:02.500`.
fn clock(s: &str) -> String {
    let s = s.trim().replace(',', ".");
    let parts: Vec<&str> = s.split(':').collect();
    let parse = |p: &str| p.trim().parse::<f64>().unwrap_or(0.0);
    let (h, m, sec) = match parts.as_slice() {
        [h, m, s] => (parse(h), parse(m), parse(s)),
        [m, s] => (0.0, parse(m), parse(s)),
        [s] => (0.0, 0.0, parse(s)),
        _ => return s,
    };
    let total = h * 3600.0 + m * 60.0 + sec;
    let mins = (total / 60.0).floor();
    format!("{mins:.0}:{:06.3}", total - mins * 60.0)
}

fn parse_srt(text: &str) -> Vec<Cue> {
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        // An index line, then a time line; otherwise treat the line as text.
        let next = lines.peek().map(|s| s.trim()).unwrap_or("");
        let (at, to) = if next.contains("-->") {
            lines.next();
            let (a, b) = next.split_once("-->").unwrap_or((next, ""));
            (clock(a), clock(b))
        } else if l.contains("-->") {
            let (a, b) = l.split_once("-->").unwrap_or((l, ""));
            (clock(a), clock(b))
        } else {
            out.push(Cue { at: String::new(), to: String::new(), text: l.to_string() });
            continue;
        };
        let mut body = Vec::new();
        while let Some(&n) = lines.peek() {
            if n.trim().is_empty() {
                lines.next();
                break;
            }
            body.push(n.trim_end().to_string());
            lines.next();
        }
        out.push(Cue { at, to, text: body.join("\n") });
    }
    out
}

fn parse_webvtt(text: &str) -> Vec<Cue> {
    // The format's header is not a cue.
    let text = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim().eq_ignore_ascii_case("WEBVTT") && !l.starts_with("NOTE"))
        .collect::<Vec<_>>()
        .join("\n");
    parse_srt(&text)
}

fn parse_ass(text: &str) -> Vec<Cue> {
    let mut out = Vec::new();
    let mut format: Vec<String> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Format:") {
            format = rest.split(',').map(|s| s.trim().to_ascii_lowercase()).collect();
        } else if let Some(rest) = t.strip_prefix("Dialogue:") {
            let fields: Vec<&str> = rest.splitn(format.len().max(10), ',').collect();
            let at = format.iter().position(|f| f == "start").unwrap_or(1);
            let to_i = format.iter().position(|f| f == "end").unwrap_or(2);
            let text_i = fields.len().saturating_sub(1);
            let text = fields.get(text_i).copied().unwrap_or("").replace("\\N", "\n").replace("{\\an8}", "");
            out.push(Cue {
                at: clock(fields.get(at).copied().unwrap_or("")),
                to: clock(fields.get(to_i).copied().unwrap_or("")),
                text: text.trim().to_string(),
            });
        }
    }
    out
}

fn parse_lrc(text: &str) -> Vec<Cue> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line.trim();
        let mut times = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let inside = &stripped[..end];
            if let Some((m, s)) = inside.split_once(':')
                && let (Ok(m), Ok(s)) = (m.trim().parse::<f64>(), s.trim().parse::<f64>())
            {
                times.push(format!("{m:.0}:{s:06.3}"));
            }
            rest = &stripped[end + 1..];
        }
        if times.is_empty() {
            continue;
        }
        for at in times {
            out.push(Cue { at: at.clone(), to: String::new(), text: rest.trim().to_string() });
        }
    }
    out.sort_by(|a, b| a.at.cmp(&b.at));
    out
}

fn parse_microdvd(text: &str) -> Vec<Cue> {
    // `{start}{end}text` at 25 frames a second.
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        let Some(first) = t.strip_prefix('{') else { continue };
        let Some(close) = first.find('}') else { continue };
        let start = first[..close].parse::<u64>().unwrap_or(0);
        let Some(second) = first.get(close + 1..).and_then(|r| r.strip_prefix('{')) else { continue };
        let Some(close2) = second.find('}') else { continue };
        let end = second[..close2].parse::<u64>().unwrap_or(0);
        let text = second[close2 + 1..].replace('|', "\n");
        if text.trim().is_empty() {
            continue;
        }
        out.push(Cue { at: format!("{:.3}", start as f64 / 25.0), to: format!("{:.3}", end as f64 / 25.0), text });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_cues_keep_their_times_and_lines() {
        let s = "1\n00:00:01,500 --> 00:00:03,000\nHello there\nsecond line\n\n2\n00:00:04,000 --> 00:00:05,000\nBye\n";
        let cues = parse_srt(s);
        assert_eq!(cues.len(), 2);
        assert_eq!((cues[0].at.as_str(), cues[0].to.as_str()), ("0:01.500", "0:03.000"));
        assert_eq!(cues[0].text, "Hello there\nsecond line");
    }

    #[test]
    fn webvtt_reads_as_srt_does() {
        let cues = parse_webvtt("WEBVTT\n\n00:01.000 --> 00:02.000\nHi\n");
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "Hi");
    }

    #[test]
    fn ass_dialogue_lines_split_on_their_format() {
        let s =
            "[Events]\nFormat: Layer, Start, End, Style, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,Hi\\Nthere\n";
        let cues = parse_ass(s);
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "Hi\nthere");
    }

    #[test]
    fn malformed_microdvd_text_is_skipped_not_sliced() {
        // A two-byte letter before `}` used to cut inside the character.
        let cues = parse_microdvd("Þ}\n{1}{2}Hi\n{}{}\n");
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "Hi");
    }

    #[test]
    fn lrc_orders_its_lines_by_time() {
        let cues = parse_lrc("[00:02.00]second\n[00:01.00]first\n");
        assert_eq!(cues[0].text, "first");
        assert_eq!(cues[1].text, "second");
    }
}
