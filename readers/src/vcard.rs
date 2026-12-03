//! vCards: people and companies, with their names, phones, mail and notes.

use crate::registry;
use crate::schema::{Body, Card, Doc};
use crate::util;
use std::path::Path;

/// Read a contact file: one card per `VCARD`.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("vcard").unwrap());
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let (text, encoding) = util::decode(&bytes);
    let text = util::lf(&text);
    let mut cards = Vec::new();
    let mut unfolded: Vec<String> = Vec::new();
    for line in text.lines() {
        if (line.starts_with(' ') || line.starts_with('\t')) && !unfolded.is_empty() {
            let last = unfolded.len() - 1;
            unfolded[last].push_str(&line[1..]);
        } else {
            unfolded.push(line.to_string());
        }
    }
    let mut cur: Option<Vec<(String, String)>> = None;
    for line in unfolded {
        let Some((key, value)) = line.split_once(':') else { continue };
        let name = key.split(';').next().unwrap_or(key).to_ascii_uppercase();
        match name.as_str() {
            "BEGIN" => cur = Some(Vec::new()),
            "END" => {
                if let Some(fields) = cur.take() {
                    if !fields.is_empty() || value.trim().eq_ignore_ascii_case("VCARD") {
                        cards.push(card(fields));
                    }
                }
            }
            _ => {
                if let Some(fields) = cur.as_mut() {
                    fields.push((name, unescape(value)));
                }
            }
        }
    }
    Ok(fmt
        .doc(path)
        .meta("size", util::size(bytes.len() as u64))
        .meta("encoding", encoding)
        .meta("contacts", cards.len().to_string())
        .summary(format!("{} · {} contacts", fmt.label(), cards.len()))
        .body(Body::Cards { cards }))
}

fn card(fields: Vec<(String, String)>) -> Card {
    let get = |name: &str| fields.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_default();
    let title = {
        let n = get("FN");
        if !n.is_empty() {
            n
        } else {
            let structured = get("N");
            let parts: Vec<&str> = structured.split(';').collect();
            let joined = parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
            if joined.is_empty() { "(no name)".into() } else { joined }
        }
    };
    let mut lines = Vec::new();
    for (name, label) in [
        ("ORG", "company"),
        ("TITLE", "title"),
        ("TEL", "phone"),
        ("EMAIL", "email"),
        ("URL", "site"),
        ("ADR", "address"),
        ("BDAY", "birthday"),
        ("NOTE", "note"),
        ("NICKNAME", "nickname"),
    ] {
        for (k, v) in &fields {
            if k == name && !v.is_empty() {
                lines.push(format!("{label}: {}", v.replace(';', ", ").trim_end_matches(", ")));
            }
        }
    }
    Card { kind: "vcard".into(), title, lines }
}

fn unescape(v: &str) -> String {
    v.replace("\\n", "\n").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contact_keeps_its_name_and_lines() {
        let d = std::env::temp_dir().join(format!("view-vcard-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.vcf");
        std::fs::write(&p, "BEGIN:VCARD\nVERSION:3.0\nFN:Ada Lovelace\nEMAIL:ada@example.org\nTEL:+1 555\nEND:VCARD\n")
            .unwrap();
        let doc = read(&p, Some("vcard")).unwrap();
        let Body::Cards { cards } = doc.body else { panic!("no cards") };
        assert_eq!(cards[0].title, "Ada Lovelace");
        assert!(cards[0].lines.iter().any(|l| l.contains("ada@example.org")));
    }
}
