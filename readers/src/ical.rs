//! iCalendar: events with their times, summary, place and details.

use crate::registry;
use crate::schema::{Body, Card, Doc};
use crate::util;
use std::path::Path;

/// Read a calendar: one card per `VEVENT` (or `VTODO`, `VJOURNAL`).
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("ical").unwrap());
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let (text, encoding) = util::decode(&bytes);
    let text = util::lf(&text);
    let mut cards = Vec::new();
    // A folded line continues the last one with a leading space or tab.
    let mut unfolded: Vec<String> = Vec::new();
    for line in text.lines() {
        if (line.starts_with(' ') || line.starts_with('\t')) && !unfolded.is_empty() {
            let last = unfolded.len() - 1;
            unfolded[last].push_str(&line[1..]);
        } else {
            unfolded.push(line.to_string());
        }
    }
    let mut cur: Option<(String, Vec<(String, String)>)> = None;
    for line in unfolded {
        let Some((key, value)) = line.split_once(':') else { continue };
        let key_name = key.split(';').next().unwrap_or(key).to_ascii_uppercase();
        match key_name.as_str() {
            "BEGIN" => {
                if matches!(value.trim().to_ascii_uppercase().as_str(), "VEVENT" | "VTODO" | "VJOURNAL") {
                    cur = Some((value.trim().to_ascii_uppercase(), Vec::new()));
                }
            }
            "END" => {
                if let Some((kind, fields)) = cur.take() {
                    cards.push(card(kind, fields));
                }
            }
            _ => {
                if let Some((_, fields)) = cur.as_mut() {
                    fields.push((key_name, unescape(value)));
                }
            }
        }
    }
    Ok(fmt
        .doc(path)
        .meta("size", util::size(bytes.len() as u64))
        .meta("encoding", encoding)
        .meta("events", cards.len().to_string())
        .summary(format!("{} · {} events", fmt.label(), cards.len()))
        .body(Body::Cards { cards }))
}

fn card(kind: String, fields: Vec<(String, String)>) -> Card {
    let get = |names: &[&str]| {
        fields.iter().find(|(k, _)| names.contains(&k.as_str())).map(|(_, v)| v.clone()).unwrap_or_default()
    };
    let title = get(&["SUMMARY"]);
    let mut lines = Vec::new();
    let at = get(&["DTSTART"]);
    if !at.is_empty() {
        lines.push(format!("when: {} → {}", nice(&at), nice(&get(&["DTEND"]))));
    }
    if fields.iter().any(|(k, v)| k.starts_with("RRULE") && !v.is_empty()) {
        lines.push(format!("repeats: {}", get(&["RRULE"])));
    }
    let place = get(&["LOCATION"]);
    if !place.is_empty() {
        lines.push(format!("where: {place}"));
    }
    for (k, label) in
        [("ORGANIZER", "organizer"), ("STATUS", "status"), ("PRIORITY", "priority"), ("CATEGORIES", "categories")]
    {
        let v = get(&[k]);
        if !v.is_empty() {
            lines.push(format!("{label}: {v}"));
        }
    }
    let details = get(&["DESCRIPTION"]);
    if !details.is_empty() {
        lines.push(details);
    }
    Card { kind, title: if title.is_empty() { "(no title)".into() } else { title }, lines }
}

/// `20260101T120000Z` as `2026-01-01 12:00 UTC`.
fn nice(v: &str) -> String {
    if v.is_empty() {
        return "—".into();
    }
    let (date, rest) = v.split_once('T').unwrap_or((v, ""));
    let mut out = String::new();
    if date.len() == 8 {
        out.push_str(&format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..8]));
    } else {
        out.push_str(date);
    }
    if !rest.is_empty() {
        let t = rest.trim_end_matches('Z');
        if t.len() >= 4 {
            out.push_str(&format!(" {}:{}", &t[..2], &t[2..4]));
        }
        if rest.ends_with('Z') {
            out.push_str(" UTC");
        }
    }
    out
}

fn unescape(v: &str) -> String {
    v.replace("\\n", "\n").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_keeps_its_time_and_summary() {
        let d = std::env::temp_dir().join(format!("view-ical-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.ics");
        std::fs::write(&p, "BEGIN:VCALENDAR\nBEGIN:VEVENT\nSUMMARY:Lunch\nDTSTART:20260101T120000Z\nDTEND:20260101T130000Z\nLOCATION:Home\\, table\nEND:VEVENT\nEND:VCALENDAR\n").unwrap();
        let doc = read(&p, Some("ical")).unwrap();
        let Body::Cards { cards } = doc.body else { panic!("no cards") };
        assert_eq!(cards[0].title, "Lunch");
        assert!(cards[0].lines[0].contains("12:00"), "{:?}", cards[0].lines);
        assert!(cards[0].lines.iter().any(|l| l.contains("Home, table")));
    }
}
