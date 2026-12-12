//! Certificates and keys: PEM blocks by their headers, DER ones by their
//! first structure. A self-check, not a trust decision.

use crate::registry;
use crate::schema::{Body, Doc, Node};
use crate::util;
use std::path::Path;

/// The most PEM blocks one file sends.
const CAP: usize = 64;

/// Read a certificate or key file.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("pem").unwrap());
    let bytes = crate::read_file(path)?;
    let mut doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    let text = String::from_utf8_lossy(&bytes);
    let mut nodes: Vec<Node> = Vec::new();
    let mut blocks = 0usize;
    let mut kinds: Vec<String> = Vec::new();
    let mut rest = text.as_ref();
    while let Some(begin) = rest.find("-----BEGIN ") {
        let after = &rest[begin + 11..];
        let Some(endrel) = after.find("-----") else { break };
        let label = after[..endrel].to_string();
        let body_at = begin + 11 + endrel + 5;
        let tail = &rest[body_at..];
        let Some(finish) = tail.find("-----END ") else { break };
        let payload: String = tail[..finish].split_whitespace().collect();
        let Some(der) = util::unbase64(&payload) else { break };
        nodes.push(Node::new(0, label.clone(), format!("{} · {} bytes DER", "PEM block", der.len())));
        if let Some(inner) = describe(&der) {
            for (k, v) in inner {
                nodes.push(Node::new(1, k, v));
            }
        }
        kinds.push(label);
        blocks += 1;
        rest = &tail[finish + 5..];
        if blocks >= CAP {
            break;
        }
    }
    if blocks == 0 && !bytes.is_empty() {
        // DER: its outer SEQUENCE's length and contents' first tags.
        if bytes[0] == 0x30 {
            let (len, hdr) = der_len(&bytes).unwrap_or((0, 0));
            doc = doc.meta("DER", format!("a SEQUENCE of {} bytes", len)).meta("header", format!("{hdr} bytes"));
            if let Some(inner) = describe(&bytes) {
                for (k, v) in inner {
                    nodes.push(Node::new(0, k, v));
                }
            }
        } else if let Ok(raw) = std::str::from_utf8(&bytes) {
            // Not PEM, not DER: still a text file worth showing — the bytes
            // already in hand, read once.
            let (text, cut) = util::cap_text(raw);
            doc = doc.note("no PEM or DER structure was found: shown as text");
            if cut {
                doc = doc.note("only the first 2 MB are shown");
            }
            return Ok(doc.body(Body::Text {
                text,
                lang: Some("text".into()),
                mono: true,
                lines: rest.lines().count(),
            }));
        }
    }
    let summary = match kinds.len() {
        0 => format!("{} · no PEM blocks", fmt.label()),
        n => format!("{} · {n} PEM block{}", fmt.label(), if n == 1 { "" } else { "s" }),
    };
    Ok(doc.summary(summary).body(Body::Tree { nodes }))
}

/// A short description of a DER structure's fields that matter: an X.509
/// certificate's subject, issuer and validity; a key's algorithm.
fn describe(der: &[u8]) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    // A certificate begins with tbsCertificate SEQUENCE [0] version.
    if der.len() > 2 && der[2..].first() == Some(&0x30) {
        out.push(("structure".into(), "a SEQUENCE (certificate or request)".into()));
    }
    // Look for the printable strings: the first two are usually issuer and subject.
    let strings = printable(der);
    if strings.len() >= 2 {
        out.push(("issuer".into(), strings[0].clone()));
        out.push(("subject".into(), strings[1].clone()));
    } else if strings.len() == 1 {
        out.push(("name".into(), strings[0].clone()));
    }
    // Validity: two UTCTime values (`YYMMDDHHMMSSZ`).
    let times = utc_times(der);
    if times.len() >= 2 {
        out.push(("valid from".into(), times[0].clone()));
        out.push(("valid to".into(), times[1].clone()));
    }
    (!out.is_empty()).then_some(out)
}

/// Every printable ASCII run of 4+ characters in `der` (a certificate's
/// names live as such runs).
fn printable(der: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for b in der {
        if (0x20..0x7f).contains(b) && *b != b'=' {
            cur.push(*b as char);
        } else {
            if cur.len() >= 4 && !cur.contains("-----") {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
        if out.len() >= 40 {
            break;
        }
    }
    if cur.len() >= 4 {
        out.push(cur);
    }
    out
}

/// `YYMMDDHHMMSSZ` / `YYYYMMDDHHMMSSZ` values in `der`.
fn utc_times(der: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 13 <= der.len() && out.len() < 8 {
        let w = &der[i..];
        let digits = w.iter().take(12).take_while(|b| b.is_ascii_digit()).count();
        if digits >= 12 && (w.get(12) == Some(&b'Z') || w.get(14) == Some(&b'Z')) {
            out.push(String::from_utf8_lossy(&w[..digits]).into_owned());
            i += digits + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// A DER length, and the header's byte count.
fn der_len(b: &[u8]) -> Option<(usize, usize)> {
    let first = *b.get(1)?;
    if first < 0x80 {
        return Some((first as usize, 2));
    }
    let n = (first & 0x7f) as usize;
    if n == 0 || n > 4 || b.len() < 2 + n {
        return None;
    }
    let mut len = 0usize;
    for i in 0..n {
        len = len << 8 | b[2 + i] as usize;
    }
    Some((len, 2 + n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pem_lists_its_blocks_and_its_names() {
        // A tiny "certificate" whose payload is printable enough to name.
        let body = "\x30\x20\x02\x01\x00\x06printable subject here\x55\x54\x30\x31\x32\x33\x30\x38\x31\x37\x30\x30\x30\x30\x30\x30\x5a\x30\x31\x32\x34\x30\x38\x31\x37\x30\x30\x30\x30\x30\x30\x5a";
        let b64 =
            util::data_url("application/octet-stream", body.as_bytes()).split_once("base64,").unwrap().1.to_string();
        let p =
            crate::scratch::file("a.pem", format!("-----BEGIN CERTIFICATE-----\n{b64}\n-----END CERTIFICATE-----\n"));
        let doc = read(&p, Some("pem")).unwrap();
        assert!(doc.summary.contains("1 PEM block"), "{}", doc.summary);
        let Body::Tree { nodes } = doc.body else { panic!("not a tree") };
        assert_eq!(nodes[0].label, "CERTIFICATE");
        assert!(nodes.iter().any(|n| n.label == "subject" || n.label == "name"), "{nodes:?}");
    }

    /// A file far too big to be a certificate but still text: shown as
    /// text, bounded to the text cap, and the notes say both.
    #[test]
    fn a_huge_plain_text_file_is_shown_bounded() {
        let p = crate::scratch::file("huge.pem", "x".repeat(3 * 1024 * 1024).as_bytes());
        let doc = read(&p, Some("pem")).unwrap();
        let Body::Text { text, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert!(text.len() <= crate::schema::TEXT_CAP, "only the head is shown: {}", text.len());
        assert!(doc.notes.iter().any(|n| n.contains("shown as text")), "{:?}", doc.notes);
        assert!(doc.notes.iter().any(|n| n.contains("only the first 2 MB")), "{:?}", doc.notes);
    }
}
