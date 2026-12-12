//! Certificates, requests, revocation lists, keys and their kin: every PEM
//! block or DER structure read field by field (a real ASN.1 walk, never a
//! guess from printable bytes), PGP packets and SSH public keys by their
//! own layouts. A description, not a trust decision — and never a private
//! key's material, only what kind of key it is.

use crate::registry;
use crate::schema::{Body, Doc, Node};
use crate::util;
use std::path::Path;

/// The most PEM blocks (or SSH keys, or PGP packets) one file sends.
const CAP: usize = 64;

/// What one block turned out to be, and its lines for the tree.
struct Found {
    /// `certificate`, `private key`, … — counted in the summary.
    kind: &'static str,
    /// The one line that names it: a subject, a key's algorithm.
    title: String,
    /// Its fields, in reading order.
    fields: Vec<(&'static str, String)>,
    /// What a person should be told beside it (expired, self-signed).
    notes: Vec<String>,
}

impl Found {
    fn new(kind: &'static str, title: impl Into<String>) -> Self {
        Self { kind, title: title.into(), fields: Vec::new(), notes: Vec::new() }
    }

    fn field(mut self, k: &'static str, v: impl Into<String>) -> Self {
        self.fields.push((k, v.into()));
        self
    }
}

/// Read a certificate or key file.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("pem").unwrap());
    let bytes = crate::read_file(path)?;
    let mut doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let text = String::from_utf8_lossy(&bytes);
    let mut found = pem_blocks(&text, now);
    if found.is_empty() {
        found = ssh_keys(&text);
    }
    if found.is_empty() {
        // No armour: the bytes are the structure itself.
        found.extend(der(&bytes, now).or_else(|| pgp(&bytes)));
    }
    if found.is_empty() {
        // Not PEM, not DER, no key: still a text file worth showing — the
        // bytes already in hand, read once.
        if let Ok(raw) = std::str::from_utf8(&bytes) {
            let (text, cut) = util::cap_text(raw);
            doc = doc.note("no PEM or DER structure was found: shown as text");
            if cut {
                doc = doc.note("only the first 2 MB are shown");
            }
            let lines = raw.lines().count();
            return Ok(doc.body(Body::Text { text, lang: Some("text".into()), mono: true, lines }));
        }
        return Ok(doc
            .summary(format!("{} · not read", fmt.label()))
            .body(Body::unsupported(format!("{}: no PEM, DER, PGP or SSH structure was found in it", fmt.label()))));
    }
    // The summary counts what the file holds; the first thing in it — the
    // leaf of a chain, the one key — names it.
    let mut kinds: Vec<(&str, usize)> = Vec::new();
    for f in &found {
        match kinds.iter_mut().find(|(k, _)| *k == f.kind) {
            Some((_, n)) => *n += 1,
            None => kinds.push((f.kind, 1)),
        }
    }
    let counted = kinds
        .iter()
        .map(|(k, n)| if *n == 1 { (*k).to_string() } else { format!("{n} {k}s") })
        .collect::<Vec<_>>()
        .join(", ");
    let first = &found[0];
    let summary = if found.len() == 1 && !first.title.is_empty() {
        // A label that already says the kind (`SSH public key`) says it once.
        let said = fmt.label().to_lowercase().contains(&first.kind.to_lowercase());
        if said {
            format!("{} · {}", fmt.label(), first.title)
        } else {
            format!("{} · {} · {}", fmt.label(), first.kind, first.title)
        }
    } else {
        format!("{} · {counted}", fmt.label())
    };
    doc = doc.meta("holds", counted);
    for (k, v) in &first.fields {
        doc = doc.meta(*k, v.clone());
    }
    let mut nodes = Vec::new();
    for f in &found {
        for note in &f.notes {
            doc = doc.note(if found.len() == 1 { note.clone() } else { format!("{}: {note}", f.title) });
        }
        nodes.push(Node::new(0, f.kind, f.title.clone()));
        nodes.extend(f.fields.iter().map(|(k, v)| Node::new(1, *k, v.clone())));
    }
    Ok(doc.summary(summary).body(Body::Tree { nodes }))
}

/// Every `-----BEGIN x-----` block of `text`, read by its label.
fn pem_blocks(text: &str, now: i64) -> Vec<Found> {
    let mut out = Vec::new();
    let mut rest = text;
    while out.len() < CAP
        && let Some(begin) = rest.find("-----BEGIN ")
    {
        let after = &rest[begin + 11..];
        let Some(end) = after.find("-----") else { break };
        let label = after[..end].trim();
        let tail = &after[end + 5..];
        // A signed message is words, then a signature block of its own.
        if label == "PGP SIGNED MESSAGE" {
            out.push(Found::new("PGP signed message", ""));
            rest = tail;
            continue;
        }
        let Some(finish) = tail.find("-----END ") else { break };
        rest = &tail[finish + 9..];
        // Armour headers (`Proc-Type:`, `Version:`) come before a blank
        // line; a PGP checksum line starts with `=`.
        let mut headers = Vec::new();
        let mut payload = String::new();
        for line in tail[..finish].lines().map(str::trim) {
            if payload.is_empty() && line.contains(':') {
                headers.push(line);
            } else if !line.starts_with('=') {
                payload.push_str(line);
            }
        }
        let locked = headers.iter().any(|h| h.contains("ENCRYPTED"));
        let Some(raw) = util::unbase64(&payload) else {
            out.push(Found::new("PEM block", label).field("problem", "its base64 does not decode"));
            continue;
        };
        out.push(match label {
            _ if label.starts_with("PGP ") => {
                pgp(&raw).unwrap_or_else(|| Found::new("PGP block", label.to_lowercase()))
            }
            "OPENSSH PRIVATE KEY" => openssh_private(&raw),
            _ if locked => {
                Found::new("private key", "encrypted").field("protection", "a passphrase (legacy PEM encryption)")
            }
            _ => der(&raw, now).unwrap_or_else(|| Found::new("PEM block", label.to_lowercase())),
        });
    }
    out
}

// ---- ASN.1 DER ----

/// One DER element: its tag, its contents, and the whole of it.
#[derive(Clone, Copy)]
struct Tlv<'a> {
    tag: u8,
    body: &'a [u8],
    raw: &'a [u8],
}

/// The first element of `b`, and what follows it. A length past the
/// bytes there are is no element.
fn tlv(b: &[u8]) -> Option<(Tlv<'_>, &[u8])> {
    let (tag, first) = (*b.first()?, *b.get(1)?);
    let (len, head) = if first < 0x80 {
        (first as usize, 2)
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 {
            return None;
        }
        (b.get(2..2 + n)?.iter().fold(0usize, |a, x| a << 8 | *x as usize), 2 + n)
    };
    let end = head.checked_add(len)?;
    Some((Tlv { tag, body: b.get(head..end)?, raw: &b[..end] }, &b[end..]))
}

/// The elements inside a constructed one (at most 4096 of them).
fn children(b: &[u8]) -> Vec<Tlv<'_>> {
    let mut out = Vec::new();
    let mut rest = b;
    while out.len() < 4096
        && let Some((t, r)) = tlv(rest)
    {
        out.push(t);
        rest = r;
    }
    out
}

/// An object identifier as its dotted numbers.
fn oid(b: &[u8]) -> String {
    let Some((first, rest)) = b.split_first() else { return String::new() };
    let mut out = format!("{}.{}", (first / 40).min(2), if *first >= 80 { first - 80 } else { first % 40 });
    let mut n = 0u64;
    for byte in rest {
        n = n << 7 | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            out.push_str(&format!(".{n}"));
            n = 0;
        }
    }
    out
}

/// The name people know an identifier by; the numbers when it has none here.
fn named(b: &[u8]) -> String {
    let dotted = oid(b);
    let name = match dotted.as_str() {
        "2.5.4.3" => "CN",
        "2.5.4.5" => "serialNumber",
        "2.5.4.6" => "C",
        "2.5.4.7" => "L",
        "2.5.4.8" => "ST",
        "2.5.4.9" => "street",
        "2.5.4.10" => "O",
        "2.5.4.11" => "OU",
        "2.5.4.12" => "title",
        "2.5.4.97" => "organizationIdentifier",
        "0.9.2342.19200300.100.1.25" => "DC",
        "0.9.2342.19200300.100.1.1" => "UID",
        "1.2.840.113549.1.9.1" => "emailAddress",
        "1.2.840.113549.1.1.1" => "RSA",
        "1.2.840.113549.1.1.4" => "MD5 with RSA",
        "1.2.840.113549.1.1.5" => "SHA-1 with RSA",
        "1.2.840.113549.1.1.10" => "RSA-PSS",
        "1.2.840.113549.1.1.11" => "SHA-256 with RSA",
        "1.2.840.113549.1.1.12" => "SHA-384 with RSA",
        "1.2.840.113549.1.1.13" => "SHA-512 with RSA",
        "1.2.840.10040.4.1" => "DSA",
        "1.2.840.10040.4.3" => "SHA-1 with DSA",
        "1.2.840.10045.2.1" => "EC",
        "1.2.840.10045.4.1" => "SHA-1 with ECDSA",
        "1.2.840.10045.4.3.2" => "SHA-256 with ECDSA",
        "1.2.840.10045.4.3.3" => "SHA-384 with ECDSA",
        "1.2.840.10045.4.3.4" => "SHA-512 with ECDSA",
        "1.2.840.10045.3.1.7" => "P-256",
        "1.3.132.0.34" => "P-384",
        "1.3.132.0.35" => "P-521",
        "1.3.132.0.10" => "secp256k1",
        "1.3.101.110" => "X25519",
        "1.3.101.111" => "X448",
        "1.3.101.112" => "Ed25519",
        "1.3.101.113" => "Ed448",
        "1.3.6.1.5.5.7.3.1" => "TLS server",
        "1.3.6.1.5.5.7.3.2" => "TLS client",
        "1.3.6.1.5.5.7.3.3" => "code signing",
        "1.3.6.1.5.5.7.3.4" => "email",
        "1.3.6.1.5.5.7.3.8" => "time stamping",
        "1.3.6.1.5.5.7.3.9" => "OCSP signing",
        _ => return dotted,
    };
    name.to_string()
}

/// A string element's text, whichever of ASN.1's string kinds it is.
fn string(t: Tlv<'_>) -> String {
    match t.tag {
        // BMPString: UTF-16, big end first.
        0x1e => {
            let units: Vec<u16> = t.body.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
            String::from_utf16_lossy(&units)
        }
        // TeletexString: read as Latin-1, which is how it is used.
        0x14 => t.body.iter().map(|b| *b as char).collect(),
        _ => String::from_utf8_lossy(t.body).into_owned(),
    }
}

/// A distinguished name as `C=…, O=…, CN=…`, and its common name.
fn name(t: Tlv<'_>) -> (String, String) {
    let mut parts = Vec::new();
    let mut common = String::new();
    for set in children(t.body) {
        for pair in children(set.body) {
            if let [key, value, ..] = children(pair.body)[..] {
                let (key, value) = (named(key.body), string(value));
                if key == "CN" {
                    common = value.clone();
                }
                parts.push(format!("{key}={value}"));
            }
        }
    }
    (parts.join(", "), common)
}

/// A UTCTime or GeneralizedTime as seconds since 1970 (UTC).
fn time(t: Tlv<'_>) -> Option<i64> {
    let s = std::str::from_utf8(t.body).ok()?;
    let (year, rest) = match t.tag {
        0x17 => {
            let yy: i64 = s.get(..2)?.parse().ok()?;
            (if yy < 50 { 2000 + yy } else { 1900 + yy }, s.get(2..)?)
        }
        0x18 => (s.get(..4)?.parse().ok()?, s.get(4..)?),
        _ => return None,
    };
    let two = |at: usize| rest.get(at..at + 2)?.parse::<i64>().ok();
    let (month, day, hour, minute) = (two(0)?, two(2)?, two(4)?, two(6)?);
    let second = two(8).unwrap_or(0);
    // Days since 1970-01-01 of a civil date (the era-of-400-years count).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// How many bits a DER INTEGER's magnitude has (a modulus's size).
fn bits(int: &[u8]) -> usize {
    let at = int.iter().position(|b| *b != 0).unwrap_or(int.len());
    int.get(at).map_or(0, |b| (int.len() - at) * 8 - b.leading_zeros() as usize)
}

/// A key's kind and size, from its algorithm identifier and — for RSA —
/// the modulus inside `key` (a SEQUENCE of integers).
fn key_kind(algorithm: Tlv<'_>, modulus_in: Option<&[u8]>, modulus_at: usize) -> String {
    let parts = children(algorithm.body);
    let Some(alg) = parts.first().filter(|a| a.tag == 0x06) else { return "unknown".into() };
    match named(alg.body).as_str() {
        "RSA" | "RSA-PSS" => {
            let modulus =
                modulus_in.and_then(tlv).and_then(|(seq, _)| children(seq.body).get(modulus_at).map(|m| bits(m.body)));
            modulus.map_or("RSA".into(), |n| format!("RSA {n}-bit"))
        }
        "EC" => match parts.get(1).filter(|p| p.tag == 0x06) {
            Some(curve) => format!("EC {}", named(curve.body)),
            None => "EC".into(),
        },
        other => other.to_string(),
    }
}

/// A SubjectPublicKeyInfo's key: `RSA 2048-bit`, `EC P-256`, `Ed25519`.
fn spki(t: Tlv<'_>) -> Option<String> {
    let [algorithm, key, ..] = children(t.body)[..] else { return None };
    if algorithm.tag != 0x30 || key.tag != 0x03 {
        return None;
    }
    // A BIT STRING's first byte counts its unused bits.
    Some(key_kind(algorithm, key.body.get(1..), 0))
}

/// What a certificate's (or a request's) extensions add: the names it
/// is for, whether it may sign others, and what it may be used for.
fn extensions(list: Tlv<'_>, mut f: Found) -> Found {
    for ext in children(list.body) {
        let parts = children(ext.body);
        let (Some(id), Some(value)) = (parts.first(), parts.last().filter(|v| v.tag == 0x04)) else { continue };
        let Some((inner, _)) = tlv(value.body) else { continue };
        match oid(id.body).as_str() {
            "2.5.29.17" => {
                let names: Vec<String> = children(inner.body)
                    .iter()
                    .filter_map(|n| match n.tag {
                        0x81 | 0x82 | 0x86 => Some(String::from_utf8_lossy(n.body).into_owned()),
                        0x87 if n.body.len() == 4 => {
                            Some(n.body.iter().map(u8::to_string).collect::<Vec<_>>().join("."))
                        }
                        0x87 if n.body.len() == 16 => {
                            let groups =
                                n.body.as_chunks::<2>().0.iter().map(|c| format!("{:x}", u16::from_be_bytes(*c)));
                            Some(groups.collect::<Vec<_>>().join(":"))
                        }
                        _ => None,
                    })
                    .collect();
                let shown = names.iter().take(40).cloned().collect::<Vec<_>>().join(", ");
                let more = names.len().saturating_sub(40);
                f = f.field("names", if more > 0 { format!("{shown} … and {more} more") } else { shown });
            }
            "2.5.29.19" => {
                let ca = children(inner.body).first().is_some_and(|c| c.tag == 0x01 && c.body != [0]);
                f = f.field("authority", if ca { "yes: it may sign other certificates" } else { "no" });
            }
            "2.5.29.15" => {
                const USES: [&str; 9] = [
                    "signing",
                    "non-repudiation",
                    "key encipherment",
                    "data encipherment",
                    "key agreement",
                    "signing certificates",
                    "signing revocation lists",
                    "encipher only",
                    "decipher only",
                ];
                let set = |i: usize| inner.body.get(1 + i / 8).is_some_and(|b| b & (0x80 >> (i % 8)) != 0);
                let uses: Vec<&str> = USES.iter().enumerate().filter(|(i, _)| set(*i)).map(|(_, u)| *u).collect();
                f = f.field("key usage", uses.join(", "));
            }
            "2.5.29.37" => {
                let uses: Vec<String> = children(inner.body).iter().map(|u| named(u.body)).collect();
                f = f.field("purposes", uses.join(", "));
            }
            _ => {}
        }
    }
    f
}

/// Whatever DER structure `b` is, told by its shape: a certificate, a
/// request, a revocation list, a PKCS#7 or PKCS#12 bundle, a key.
fn der(b: &[u8], now: i64) -> Option<Found> {
    let (top, _) = tlv(b).filter(|(t, _)| t.tag == 0x30)?;
    let parts = children(top.body);
    let inner = parts.first().map(|p| children(p.body)).unwrap_or_default();
    let tags: Vec<u8> = inner.iter().map(|t| t.tag).collect();
    let first_tags: Vec<u8> = parts.iter().map(|t| t.tag).collect();
    // The shape after an optional version: `tbs` structures differ in
    // their third and fourth fields.
    let skip = usize::from(matches!(tags.first(), Some(0xa0)));
    match (first_tags.as_slice(), tags.get(skip..).unwrap_or_default()) {
        // Certificate: serial, algorithm, issuer, validity, subject, key.
        ([0x30, 0x30, 0x03], [0x02, 0x30, 0x30, 0x30, 0x30, 0x30, ..]) => {
            let f = &inner[skip..];
            let (issuer, _) = name(f[2]);
            let (subject, common) = name(f[4]);
            let [from, to, ..] = children(f[3].body)[..] else { return None };
            let (from, to) = (time(from)?, time(to)?);
            let mut found = Found::new("certificate", if common.is_empty() { subject.clone() } else { common })
                .field("subject", subject.clone())
                .field("issuer", issuer.clone())
                .field("valid from", view_doc::utc(from))
                .field("valid to", view_doc::utc(to))
                .field("key", spki(f[5]).unwrap_or_else(|| "unknown".into()))
                .field("signature", children(f[1].body).first().map(|a| named(a.body)).unwrap_or_default())
                .field("serial", hex(f[0].body, ":"));
            if let Some(list) = f.iter().find(|t| t.tag == 0xa3).and_then(|t| tlv(t.body)) {
                found = extensions(list.0, found);
            }
            found = found.field("SHA-256", hex(&sha256(top.raw), ":"));
            if subject == issuer {
                found.notes.push("self-signed: its issuer is its own subject".into());
            }
            if now > to {
                found.notes.push(format!("expired on {}", view_doc::utc(to)));
            } else if now < from {
                found.notes.push(format!("not valid before {}", view_doc::utc(from)));
            }
            Some(found)
        }
        // Revocation list: [version], algorithm, issuer, this update, …
        ([0x30, 0x30, 0x03], [0x02, 0x30, 0x30, 0x17 | 0x18, ..] | [0x30, 0x30, 0x17 | 0x18, ..]) => {
            let f = &inner[usize::from(tags[0] == 0x02)..];
            let (issuer, common) = name(f[1]);
            let mut found = Found::new("revocation list", if common.is_empty() { issuer.clone() } else { common })
                .field("issuer", issuer)
                .field("this update", time(f[2]).map(view_doc::utc).unwrap_or_default());
            if let Some(next) = f.get(3).and_then(|t| time(*t)) {
                found = found.field("next update", view_doc::utc(next));
                if now > next {
                    found.notes.push(format!("out of date since {}", view_doc::utc(next)));
                }
            }
            let revoked = f.iter().skip(3).find(|t| t.tag == 0x30).map_or(0, |t| children(t.body).len());
            Some(found.field("revoked", revoked.to_string()))
        }
        // Request: version, subject, key, [attributes].
        ([0x30, 0x30, 0x03], [0x02, 0x30, 0x30, ..]) => {
            let (subject, common) = name(inner[1]);
            let mut found = Found::new("certificate request", if common.is_empty() { subject.clone() } else { common })
                .field("subject", subject)
                .field("key", spki(inner[2])?);
            // The names it asks for sit in an extension request attribute.
            for attr in inner.get(3).map(|a| children(a.body)).unwrap_or_default() {
                if let [id, set, ..] = children(attr.body)[..]
                    && oid(id.body) == "1.2.840.113549.1.9.14"
                    && let Some((list, _)) = tlv(set.body)
                {
                    found = extensions(list, found);
                }
            }
            Some(found)
        }
        // PKCS#7 signed data: its certificates, the first of them told.
        ([0x06, 0xa0], _) if oid(parts[0].body) == "1.2.840.113549.1.7.2" => {
            let signed = tlv(parts[1].body).map(|(s, _)| children(s.body)).unwrap_or_default();
            let certs: Vec<Found> = signed
                .iter()
                .find(|t| t.tag == 0xa0)
                .map(|set| children(set.body).iter().take(CAP).filter_map(|c| der(c.raw, now)).collect())
                .unwrap_or_default();
            let mut found = Found::new("PKCS#7 bundle", format!("{} certificates", certs.len()));
            for cert in &certs {
                found = found.field("certificate", cert.title.clone());
            }
            Some(found)
        }
        // PKCS#12: what it holds is locked by its password.
        ([0x02, 0x30, ..], _)
            if parts[0].body == [3] && children(parts[1].body).first().is_some_and(|t| t.tag == 0x06) =>
        {
            Some(
                Found::new("PKCS#12 bundle", "locked")
                    .field("contents", "certificates and private keys, encrypted under its password"),
            )
        }
        // PKCS#8 private key: version, algorithm, the key in an OCTET STRING.
        ([0x02, 0x30, 0x04, ..], _) => {
            Some(Found::new("private key", key_kind(parts[1], Some(parts[2].body), 1)).field("form", "PKCS#8"))
        }
        // PKCS#8 under a passphrase: the encryption's parameters, the bytes.
        ([0x30, 0x04], [0x06, ..]) => {
            Some(Found::new("private key", "encrypted").field("protection", "a passphrase (PKCS#8 encryption)"))
        }
        // A public key alone.
        ([0x30, 0x03], [0x06, ..]) => Some(Found::new("public key", spki(top)?)),
        // PKCS#1 RSA: a public key is two integers, a private one nine.
        ([0x02, 0x02], _) => Some(Found::new("public key", format!("RSA {}-bit", bits(parts[0].body)))),
        ([0x02, 0x02, 0x02, 0x02, 0x02, ..], _) => {
            Some(Found::new("private key", format!("RSA {}-bit", bits(parts[1].body))).field("form", "PKCS#1"))
        }
        // SEC1 EC private key: version 1, the key, [0] its curve.
        ([0x02, 0x04, ..], _) if parts[0].body == [1] => {
            let curve = parts.iter().find(|t| t.tag == 0xa0).and_then(|t| tlv(t.body)).map(|(c, _)| named(c.body));
            let title = curve.map_or("EC".into(), |c| format!("EC {c}"));
            Some(Found::new("private key", title).field("form", "SEC1"))
        }
        _ => None,
    }
}

// ---- SSH ----

/// The length-prefixed fields of an SSH blob, as far as they go.
fn ssh_fields(mut b: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    while out.len() < 16
        && let Some(len) = b.get(..4).map(|l| u32::from_be_bytes([l[0], l[1], l[2], l[3]]) as usize)
        && let Some(field) = b.get(4..4usize.saturating_add(len))
    {
        out.push(field);
        b = &b[4 + len..];
    }
    out
}

/// What an SSH public key blob is: `Ed25519`, `RSA 3072-bit`, `ECDSA P-256`.
fn ssh_kind(blob: &[u8]) -> String {
    let fields = ssh_fields(blob);
    match fields.first().map(|t| String::from_utf8_lossy(t).into_owned()).as_deref() {
        Some("ssh-rsa") => fields.get(2).map_or("RSA".into(), |n| format!("RSA {}-bit", bits(n))),
        Some("ssh-ed25519") => "Ed25519".into(),
        Some("ssh-dss") => "DSA".into(),
        Some(t) if t.starts_with("ecdsa-sha2-nistp") => format!("ECDSA P-{}", &t[16..]),
        Some(t) if t.starts_with("sk-") => format!("{t} (security key)"),
        Some(t) => t.to_string(),
        None => "unknown".into(),
    }
}

/// The fingerprint `ssh-keygen -l` prints: SHA-256 in base64, unpadded.
fn ssh_fingerprint(blob: &[u8]) -> String {
    let b64 = util::data_url("", &sha256(blob));
    format!("SHA256:{}", b64.rsplit(',').next().unwrap_or_default().trim_end_matches('='))
}

/// The public keys of an `id_x.pub` or an `authorized_keys`: one per line,
/// `[options] type base64 [comment]`.
fn ssh_keys(text: &str) -> Vec<Found> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().skip_while(|w| !w.starts_with("AAAA"));
            let blob = util::unbase64(words.next()?)?;
            let comment = words.collect::<Vec<_>>().join(" ");
            ssh_fields(&blob).first()?;
            let mut found = Found::new("SSH public key", ssh_kind(&blob)).field("fingerprint", ssh_fingerprint(&blob));
            if !comment.is_empty() {
                found = found.field("comment", comment);
            }
            Some(found)
        })
        .take(CAP)
        .collect()
}

/// An OpenSSH private key file: whether a passphrase locks it, and the
/// public key it carries in the clear.
fn openssh_private(raw: &[u8]) -> Found {
    let fields = raw.strip_prefix(b"openssh-key-v1\0").map(ssh_fields).unwrap_or_default();
    let cipher = fields.first().map(|c| String::from_utf8_lossy(c).into_owned()).unwrap_or_default();
    // After the cipher, the KDF and its options: a count of keys (four
    // bytes, not a field), then the public key.
    let public = raw
        .strip_prefix(b"openssh-key-v1\0")
        .and_then(|b| b.get(fields.iter().take(3).map(|f| f.len() + 4).sum::<usize>() + 4..))
        .and_then(|b| ssh_fields(b).first().copied());
    let mut found =
        Found::new("private key", public.map_or("OpenSSH".into(), ssh_kind)).field("form", "OpenSSH").field(
            "protection",
            if cipher == "none" {
                "none: the key is not encrypted".to_string()
            } else {
                format!("a passphrase ({cipher})")
            },
        );
    if let Some(public) = public {
        found = found.field("fingerprint", ssh_fingerprint(public));
    }
    found
}

// ---- OpenPGP ----

/// An OpenPGP packet stream: its key, the people it names, what else it
/// holds. Packet headers only — nothing is decrypted or verified.
fn pgp(mut b: &[u8]) -> Option<Found> {
    let mut title = String::new();
    let mut fields: Vec<(&'static str, String)> = Vec::new();
    let mut counts: Vec<(&'static str, usize)> = Vec::new();
    for _ in 0..4096 {
        let Some(first) = b.first().filter(|f| **f & 0x80 != 0) else { break };
        let at = |i: usize| b.get(i).map(|x| *x as usize);
        // A new-format header counts its length in one, two or five
        // bytes; an old one in the two low bits of its first byte.
        let (tag, head, len): (u8, usize, usize) = if first & 0x40 != 0 {
            match at(1)? {
                n @ 0..=191 => (first & 0x3f, 2, n),
                n @ 192..=223 => (first & 0x3f, 3, ((n - 192) << 8) + at(2)? + 192),
                255 => (first & 0x3f, 6, at(2)? << 24 | at(3)? << 16 | at(4)? << 8 | at(5)?),
                // A partial length: a stream, told by its first packet.
                _ => (first & 0x3f, 2, b.len().saturating_sub(2)),
            }
        } else {
            match first & 3 {
                0 => ((first >> 2) & 15, 2, at(1)?),
                1 => ((first >> 2) & 15, 3, at(1)? << 8 | at(2)?),
                2 => ((first >> 2) & 15, 5, at(1)? << 24 | at(2)? << 16 | at(3)? << 8 | at(4)?),
                _ => ((first >> 2) & 15, 1, b.len() - 1),
            }
        };
        let body = b.get(head..head.checked_add(len)?)?;
        b = &b[head + len..];
        let kind = match tag {
            1 | 3 => "session key",
            2 => "signature",
            5 => "secret key",
            6 => "public key",
            7 => "secret subkey",
            14 => "public subkey",
            8 => "compressed data",
            9 | 18 | 20 => "encrypted data",
            11 => "literal data",
            13 => "user",
            17 => "user attribute",
            _ => continue,
        };
        match counts.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, n)) => *n += 1,
            None => counts.push((kind, 1)),
        }
        if tag == 13 && fields.len() < CAP {
            fields.push(("user", String::from_utf8_lossy(body).into_owned()));
        }
        // A version 4 key: when it was made, its algorithm, an RSA's size.
        if matches!(tag, 5 | 6 | 7 | 14) && body.first() == Some(&4) && body.len() >= 8 && fields.len() < CAP {
            let made = u32::from_be_bytes([body[1], body[2], body[3], body[4]]);
            let algorithm = match body[5] {
                1..=3 => format!("RSA {}-bit", u16::from_be_bytes([body[6], body[7]])),
                16 => "ElGamal".into(),
                17 => "DSA".into(),
                18 => "ECDH".into(),
                19 => "ECDSA".into(),
                22 => "EdDSA".into(),
                n => format!("algorithm {n}"),
            };
            if title.is_empty() {
                title = algorithm.clone();
            }
            fields.push((kind, format!("{algorithm} · made {}", view_doc::utc(i64::from(made)))));
        }
    }
    let (first, _) = counts.first()?;
    let kind = match *first {
        "public key" => "PGP public key",
        "secret key" => "PGP secret key",
        "signature" => "PGP signature",
        _ => "PGP message",
    };
    let holds = counts
        .iter()
        .map(|(k, n)| if *n == 1 { (*k).to_string() } else { format!("{n} {k}s") })
        .collect::<Vec<_>>()
        .join(", ");
    let mut found = Found::new(kind, title);
    found.fields = fields;
    Some(found.field("packets", holds))
}

// ---- helpers ----

/// Bytes as hex pairs joined by `sep`.
fn hex(b: &[u8], sep: &str) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(sep)
}

/// SHA-256 of `data`: a certificate's fingerprint, an SSH key's.
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
        0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
        0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
        0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
        0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
        0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] =
        [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    // The message, a 1 bit, zeros to 56 mod 64, then its length in bits.
    let mut message = data.to_vec();
    message.push(0x80);
    message.resize(message.len().next_multiple_of(64) + if message.len() % 64 > 56 { 64 } else { 0 }, 0);
    let end = message.len();
    message[end - 8..].copy_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in message.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let t2 = s0.wrapping_add((v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]));
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (a, b) in h.iter_mut().zip(v) {
            *a = a.wrapping_add(b);
        }
    }
    let mut out = [0u8; 32];
    for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        *chunk = word.to_be_bytes();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A DER element: its tag, its length, its contents.
    fn el(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        match body.len() {
            n @ 0..=127 => out.push(n as u8),
            n @ 128..=255 => out.extend([0x81, n as u8]),
            n => out.extend([0x82, (n >> 8) as u8, n as u8]),
        }
        out.extend_from_slice(body);
        out
    }

    fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
        el(0x30, &parts.concat())
    }

    /// `CN=<cn>, O=Sample` as a distinguished name.
    fn dn(cn: &str) -> Vec<u8> {
        let rdn = |oid: &[u8], v: &str| el(0x31, &seq(&[el(0x06, oid), el(0x0c, v.as_bytes())]));
        seq(&[rdn(&[0x55, 4, 10], "Sample"), rdn(&[0x55, 4, 3], cn)])
    }

    /// An EC P-256 key's SubjectPublicKeyInfo.
    fn ec_key() -> Vec<u8> {
        let alg =
            seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1]), el(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7])]);
        seq(&[alg, el(0x03, &[0, 4, 1, 2, 3])])
    }

    /// A certificate from `issuer` to `subject`, valid 2020 to `to`, for
    /// the DNS name `example.org`.
    fn certificate(issuer: &str, subject: &str, to: &str) -> Vec<u8> {
        let alg = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2])]);
        let san = seq(&[
            el(0x06, &[0x55, 0x1d, 0x11]),
            el(0x04, &seq(&[el(0x82, b"example.org"), el(0x87, &[10, 0, 0, 1])])),
        ]);
        let ca = seq(&[el(0x06, &[0x55, 0x1d, 0x13]), el(0x01, &[0xff]), el(0x04, &seq(&[el(0x01, &[0xff])]))]);
        let tbs = seq(&[
            el(0xa0, &el(0x02, &[2])),
            el(0x02, &[0x01, 0xab]),
            alg.clone(),
            dn(issuer),
            seq(&[el(0x17, b"200101000000Z"), el(0x17, to.as_bytes())]),
            dn(subject),
            ec_key(),
            el(0xa3, &seq(&[san, ca])),
        ]);
        seq(&[tbs, alg, el(0x03, &[0, 9, 9])])
    }

    fn pem(label: &str, der: &[u8]) -> String {
        let b64 = util::data_url("", der);
        format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", b64.rsplit(',').next().unwrap())
    }

    fn get<'a>(f: &'a Found, k: &str) -> &'a str {
        f.fields.iter().find(|(key, _)| *key == k).map_or("", |(_, v)| v.as_str())
    }

    /// The year 2025, in seconds: between the test certificates' dates.
    const NOW: i64 = 1_750_000_000;

    #[test]
    fn a_certificate_is_read_field_by_field() {
        let f = der(&certificate("Root", "example.org", "300101000000Z"), NOW).unwrap();
        assert_eq!((f.kind, f.title.as_str()), ("certificate", "example.org"));
        assert_eq!(get(&f, "subject"), "O=Sample, CN=example.org");
        assert_eq!(get(&f, "issuer"), "O=Sample, CN=Root");
        assert_eq!(get(&f, "valid from"), "2020-01-01 00:00:00 UTC");
        assert_eq!(get(&f, "valid to"), "2030-01-01 00:00:00 UTC");
        assert_eq!(get(&f, "key"), "EC P-256");
        assert_eq!(get(&f, "signature"), "SHA-256 with ECDSA");
        assert_eq!(get(&f, "serial"), "01:ab");
        assert_eq!(get(&f, "names"), "example.org, 10.0.0.1");
        assert!(get(&f, "authority").starts_with("yes"));
        assert_eq!(get(&f, "SHA-256").len(), 32 * 3 - 1);
        assert!(f.notes.is_empty(), "{:?}", f.notes);
        // Its own issuer, and past its last day: both said.
        let f = der(&certificate("Root", "Root", "210101000000Z"), NOW).unwrap();
        assert!(f.notes.iter().any(|n| n.contains("self-signed")), "{:?}", f.notes);
        assert!(f.notes.iter().any(|n| n.contains("expired on 2021-01-01")), "{:?}", f.notes);
    }

    #[test]
    fn a_pem_file_counts_what_it_holds() {
        let chain = pem("CERTIFICATE", &certificate("Root", "example.org", "300101000000Z"))
            + &pem("CERTIFICATE", &certificate("Root", "Root", "300101000000Z"));
        let p = crate::scratch::file("chain.pem", chain);
        let doc = read(&p, Some("pem")).unwrap();
        assert_eq!(doc.summary, "PEM file · 2 certificates");
        let Body::Tree { nodes } = &doc.body else { panic!("not a tree") };
        assert_eq!((nodes[0].label.as_str(), nodes[0].value.as_str()), ("certificate", "example.org"));
        // The leaf's fields are the file's metadata too.
        assert!(doc.meta.iter().any(|m| m.k == "issuer" && m.v == "O=Sample, CN=Root"), "{:?}", doc.meta);
        // One certificate alone names itself in the summary.
        let p = crate::scratch::file("a.crt", certificate("Root", "example.org", "300101000000Z"));
        assert_eq!(read(&p, Some("crt")).unwrap().summary, "X.509 certificate · example.org");
    }

    #[test]
    fn requests_keys_and_bundles_are_told_by_their_shape() {
        // A request: version, subject, key.
        let info = seq(&[el(0x02, &[0]), dn("example.org"), ec_key(), el(0xa0, &[])]);
        let f = der(&seq(&[info, seq(&[el(0x06, &[0x2a])]), el(0x03, &[0])]), NOW).unwrap();
        assert_eq!((f.kind, f.title.as_str(), get(&f, "key")), ("certificate request", "example.org", "EC P-256"));
        // PKCS#8: an RSA key whose modulus is 16 bits — its size said, its bytes never.
        let rsa = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1]), el(0x05, &[])]);
        let inner = seq(&[el(0x02, &[0]), el(0x02, &[0, 0xff, 0xff]), el(0x02, &[3])]);
        let f = der(&seq(&[el(0x02, &[0]), rsa.clone(), el(0x04, &inner)]), NOW).unwrap();
        assert_eq!((f.kind, f.title.as_str()), ("private key", "RSA 16-bit"));
        assert!(f.fields.iter().all(|(_, v)| !v.contains("ff")), "{:?}", f.fields);
        // A public key; a SEC1 EC key with its curve; a locked PKCS#12.
        let f =
            der(&seq(&[rsa, el(0x03, &[&[0u8][..], &seq(&[el(0x02, &[0x7f, 0xff]), el(0x02, &[3])])].concat())]), NOW);
        assert_eq!(f.unwrap().title, "RSA 15-bit");
        let curve = el(0xa0, &el(0x06, &[0x2b, 0x81, 0x04, 0, 0x22]));
        assert_eq!(der(&seq(&[el(0x02, &[1]), el(0x04, &[9; 4]), curve]), NOW).unwrap().title, "EC P-384");
        let p12 = seq(&[el(0x02, &[3]), seq(&[el(0x06, &[0x2a]), el(0xa0, &[])])]);
        assert_eq!(der(&p12, NOW).unwrap().kind, "PKCS#12 bundle");
        // A legacy PEM under a passphrase says so, whatever its bytes.
        let locked = "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,00\n\nAAAA\n-----END RSA PRIVATE KEY-----\n";
        assert_eq!(pem_blocks(locked, NOW)[0].title, "encrypted");
    }

    #[test]
    fn ssh_and_pgp_keys_are_read_by_their_own_layouts() {
        // An Ed25519 public key, as `ssh-keygen` writes it.
        let line = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA me@host";
        let keys = ssh_keys(&format!("# a comment\n{line}\nno key here\n"));
        assert_eq!(keys.len(), 1);
        assert_eq!(
            (keys[0].kind, keys[0].title.as_str(), get(&keys[0], "comment")),
            ("SSH public key", "Ed25519", "me@host")
        );
        assert!(get(&keys[0], "fingerprint").starts_with("SHA256:"));
        // A PGP public key packet (v4 RSA 2048, made at second 1) and a user.
        let mut packets = vec![0xc6, 8, 4, 0, 0, 0, 1, 1, 8, 0];
        packets.extend([0xcd, 3]);
        packets.extend(b"Ada");
        let f = pgp(&packets).unwrap();
        assert_eq!((f.kind, f.title.as_str(), get(&f, "user")), ("PGP public key", "RSA 2048-bit", "Ada"));
        assert!(get(&f, "public key").contains("1970-01-01"));
        assert!(pgp(b"plain words").is_none());
    }

    /// The fingerprints rest on this: the standard's own test vectors.
    #[test]
    fn sha256_matches_its_test_vectors() {
        assert_eq!(hex(&sha256(b"abc"), ""), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&sha256(b""), ""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(hex(&sha256(long), ""), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    }

    /// Cut anywhere, a structure is read as far as it goes or not at
    /// all: never a panic, never a field from past the cut.
    #[test]
    fn a_cut_structure_never_panics() {
        let cert = certificate("Root", "example.org", "300101000000Z");
        for end in 0..cert.len() {
            der(&cert[..end], NOW);
            pgp(&cert[..end]);
            ssh_fields(&cert[..end]);
        }
        assert!(der(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff], NOW).is_none(), "a length past the file");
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
