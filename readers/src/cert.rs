//! Certificates, requests, revocation lists, keys and their kin: every PEM
//! block or DER structure read field by field (a real ASN.1 walk, never a
//! guess from printable bytes). CMS and its kin are in `cms.rs`, key
//! stores in `keystore.rs`; OpenPGP and SSH have their own readers. A
//! description, not a trust decision: no signature is verified, nothing
//! is decrypted — and never a private key's material, only what kind of
//! key it is.

use crate::registry;
use crate::schema::Doc;
use crate::seckit::{self, Found, WITHHELD, hex, relative, sha1, sha256, withheld};
use crate::sig::Hit;
use crate::util;
use std::borrow::Cow;
use std::path::Path;

/// The most PEM blocks one file sends.
const CAP: usize = 200;
/// The most elements read inside one constructed element, and how deep
/// an indefinite length or a nested structure is followed.
const MAX_CHILDREN: usize = 4096;
const MAX_DEPTH: usize = 32;
/// The most lines one list sends (names, entries, devices).
pub(crate) const LIST: usize = 100;

/// By signature, when no core signature matched: a DER structure whose
/// shape is one this reader knows.
pub(crate) fn sig_magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(&[0xce; 4]) && matches!(head.get(4..8), Some([0, 0, 0, 1 | 2])) {
        return Some(("jceks", "JCEKS key store header"));
    }
    let (top, rest) = tlv(head).filter(|(t, _)| t.tag == 0x30)?;
    // A structure is the whole file: bytes after it are another format's.
    if !rest.iter().all(|b| b.is_ascii_whitespace()) {
        return None;
    }
    der_all(top.raw, 0, 0).first().and_then(|f| id_of(&f.kind))
}

/// The format id of a thing by its kind, and why.
fn id_of(kind: &str) -> Option<Hit> {
    Some(match kind {
        "certificate" => ("crt", "an X.509 certificate's DER shape"),
        "certificate request" => ("csr", "a certificate request's DER shape"),
        "revocation list" => ("crl", "a revocation list's DER shape"),
        "PKCS#7 bundle" => ("p7b", "PKCS#7 signed data holding certificates only"),
        "CMS signed data" | "Authenticode signature" => ("p7s", "CMS signed data"),
        "CMS encrypted data" => ("p7m", "CMS enveloped or encrypted data"),
        "PKCS#12 bundle" => ("p12", "a PKCS#12 bundle's DER shape"),
        "PKCS#8 private key" | "private key" | "public key" => ("key", "a key's DER shape"),
        _ => return None,
    })
}

/// A closer look at what the core named `id`: a PEM block's label says
/// little of a PKCS#7 (a bundle, a signature, an encrypted message) —
/// its content does.
pub(crate) fn sig_refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "p7b" | "key" => {
            let text = String::from_utf8_lossy(head);
            let first = pem_blocks(&text[..text.len().min(256 * 1024)], 0).into_iter().next()?;
            id_of(&first.kind).filter(|hit| match id {
                "p7b" => hit.0 != "p7b",
                "key" => hit.0 == "p12",
                _ => false,
            })
        }
        _ => None,
    }
}

/// A text file with no core lead: none of this reader's formats is one.
pub(crate) fn sig_text(_text: &str) -> Option<(Hit, bool)> {
    None
}

/// Read a certificate or key file.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("pem").unwrap());
    let bytes = crate::read_unmarked(path)?;
    let doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    let now = seckit::now();
    // What a format of the keys' or the containers' readers is, they read
    // whole: each answers only for what is its own, by id or by content.
    if let Some(doc) = crate::sec_keys::read(fmt, path, &bytes, now) {
        return Ok(doc);
    }
    if let Some(doc) = crate::sec_vault::read(fmt, path, &bytes, now) {
        return Ok(doc);
    }
    let found = everything(&bytes, now);
    if found.is_empty() {
        // Nothing this reader knows. A file named as a key may be one in a
        // form not read here: its words are not shown, only how much there
        // is — a secret is never printed, not even as plain text.
        let what = match std::str::from_utf8(&bytes) {
            Ok(text) => util::counted(text.lines().count(), "line", "lines") + " of text",
            Err(_) => "binary data".to_string(),
        };
        return Ok(doc.summary(format!("{} · not read", fmt.label())).meta("holds", what).note(
            "no PEM, DER, PGP, SSH or token structure was found: its content is not shown here, since a file \
                 named as a key or certificate may hold a secret",
        ));
    }
    Ok(seckit::tree_doc(doc, fmt.label(), &found))
}

/// Everything `bytes` holds, whichever of this reader's forms it is in:
/// a Java key store, PEM blocks or a bare DER structure. Certificates that follow each
/// other say whether each names the next as its issuer.
fn everything(bytes: &[u8], now: i64) -> Vec<Found> {
    if let Some(found) = crate::keystore::read(bytes, now) {
        return found;
    }
    let text = String::from_utf8_lossy(bytes);
    let mut found = pem_blocks(&text, now);
    if found.is_empty() {
        // No armour: the bytes are the structure itself.
        found = der_all(bytes, now, 0);
    }
    if found.is_empty()
        && let Some((top, _)) = tlv(bytes).filter(|(t, rest)| t.tag == 0x30 && rest.len() < 16)
    {
        found.push(outline(
            Found::new("ASN.1 structure", "a DER sequence this reader does not name").note(
                "its elements are listed by kind and size: no value is shown, since it is not known what they are",
            ),
            top,
            0,
        ));
    }
    chain(&mut found);
    found
}

/// Certificates in the order the file holds them: each says whether the
/// next one's subject is its issuer. Names alone — no signature is checked.
fn chain(found: &mut [Found]) {
    let certs: Vec<usize> = (0..found.len()).filter(|i| found[*i].kind == "certificate").collect();
    for pair in certs.windows(2) {
        let (issuer, next) = (found[pair[0]].get("issuer").to_string(), &found[pair[1]]);
        let says = if issuer == next.get("subject") {
            format!("issued by the next certificate ({}), by name: signatures are not verified", next.title)
        } else if issuer == found[pair[0]].get("subject") {
            "its own issuer: the next certificate is not above it".to_string()
        } else {
            format!("not issued by the next certificate ({}): its issuer is another name", next.title)
        };
        found[pair[0]].fields.push((0, "chain".into(), says));
    }
}

/// Every `-----BEGIN x-----` block of `text`, read by its label and its
/// shape; each says its label, its armour headers and its size.
pub(crate) fn pem_blocks(text: &str, now: i64) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    let mut rest = text;
    let mut blocks = 0;
    while let Some(begin) = rest.find("-----BEGIN ") {
        if blocks == CAP {
            if let Some(first) = out.first_mut() {
                first.notes.push(format!("the file holds more PEM blocks: the first {CAP} are listed"));
            }
            break;
        }
        blocks += 1;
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
        let Some(raw) = util::unbase64(&payload) else {
            out.push(Found::new("PEM block", label).field("problem", "its base64 does not decode"));
            continue;
        };
        // A label the keys' or the containers' readers know is theirs.
        if let Some(found) = crate::sec_keys::pem(label, &headers, &raw, now)
            .or_else(|| crate::sec_vault::pem(label, &headers, &raw, now))
        {
            out.extend(found);
            continue;
        }
        let mut found = labelled(label, &headers, &raw, now);
        if let Some(first) = found.first_mut() {
            first.fields.push((0, "PEM block".into(), format!("{label} · {}", util::size(raw.len() as u64))));
            first.fields.extend(headers.iter().take(16).map(|h| (1, "header".to_string(), (*h).to_string())));
        }
        out.extend(found);
    }
    out
}

/// One PEM block's contents: what its label promises when the bytes
/// alone cannot say (parameters, a key under a passphrase), else what
/// its shape is; an unknown one is outlined, never dumped.
fn labelled(label: &str, headers: &[&str], raw: &[u8], now: i64) -> Vec<Found> {
    // One element that is the whole block: anything else is no structure.
    let top = tlv(raw).filter(|(_, rest)| rest.is_empty()).map(|(t, _)| t);
    let ints = |t: Tlv<'_>| children(t.body).into_iter().filter(|c| c.tag == 0x02).map(|c| bits(c.body)).next();
    // Legacy PEM encryption: the body is ciphertext, the headers say how.
    if headers.iter().any(|h| h.contains("ENCRYPTED")) {
        let cipher = headers
            .iter()
            .find_map(|h| h.strip_prefix("DEK-Info:"))
            .and_then(|v| v.split(',').next())
            .map_or("an unnamed cipher", str::trim);
        let kind = label.strip_suffix(" PRIVATE KEY").unwrap_or(label);
        return vec![
            Found::new("private key", format!("{kind} · encrypted"))
                .field("form", "legacy PEM (the key's own structure, encrypted whole)")
                .field("protection", format!("a passphrase ({cipher}, its key derived with one round of MD5)"))
                .field("material", format!("{WITHHELD}: {} encrypted", util::size(raw.len() as u64))),
        ];
    }
    let params = match (label, top) {
        ("DH PARAMETERS" | "X9.42 DH PARAMETERS", Some(t)) => {
            ints(t).map(|n| Found::new("Diffie-Hellman parameters", format!("{n}-bit prime")))
        }
        ("DSA PARAMETERS", Some(t)) => ints(t).map(|n| Found::new("DSA parameters", format!("{n}-bit prime"))),
        ("EC PARAMETERS", Some(t)) if t.tag == 0x06 => Some(Found::new("EC parameters", named(t.body))),
        ("EC PARAMETERS", Some(_)) => Some(Found::new("EC parameters", "an explicit curve")),
        _ => None,
    };
    if let Some(found) = params {
        return vec![found];
    }
    let found = der_all(raw, now, 0);
    if !found.is_empty() {
        return found;
    }
    let unknown = Found::new("PEM block", label);
    vec![match top {
        Some(top) => outline(
            unknown.field("parses as", "an ASN.1 structure this reader does not name: listed by kind and size"),
            top,
            1,
        ),
        None => unknown.field("parses as", "bytes that are no ASN.1 structure"),
    }]
}

/// `f` with the elements of `t` listed under it: each one's kind and
/// size, an identifier's name — and no other value, since an unknown
/// structure may hold a secret.
fn outline(mut f: Found, t: Tlv<'_>, depth: u8) -> Found {
    if f.fields.len() >= 2 * LIST {
        return f;
    }
    let size = util::counted(t.body.len(), "byte", "bytes");
    let (k, v) = match t.tag {
        0x30 | 0x31 => {
            let n = children(t.body).len();
            (if t.tag == 0x30 { "SEQUENCE" } else { "SET" }.to_string(), util::counted(n, "element", "elements"))
        }
        0x06 => ("OBJECT IDENTIFIER".into(), named(t.body)),
        0x02 => ("INTEGER".into(), format!("{} bits", bits(t.body))),
        0x03 => ("BIT STRING".into(), size),
        0x04 => ("OCTET STRING".into(), size),
        0x05 => ("NULL".into(), String::new()),
        0x01 => ("BOOLEAN".into(), String::new()),
        0x0c | 0x13 | 0x14 | 0x16 | 0x1e => ("string".into(), size),
        0x17 | 0x18 => ("time".into(), time(t).map(view_doc::utc).unwrap_or_default()),
        tag if tag & 0xc0 == 0x80 => (format!("[{}]", tag & 0x1f), size),
        tag => (format!("tag 0x{tag:02x}"), size),
    };
    f = f.at(depth, k, v);
    if t.tag & 0x20 != 0 && depth < 5 {
        for c in children(t.body).into_iter().take(LIST) {
            f = outline(f, c, depth + 1);
        }
    }
    f
}

// ---- ASN.1 DER ----

/// One DER element: its tag, its contents, and the whole of it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tlv<'a> {
    pub tag: u8,
    pub body: &'a [u8],
    pub raw: &'a [u8],
}

/// The first element of `b`, and what follows it. A length past the
/// bytes there are is no element. BER's indefinite length is followed
/// to its end mark (Apple's and NSS's CMS use it).
pub(crate) fn tlv(b: &[u8]) -> Option<(Tlv<'_>, &[u8])> {
    tlv_at(b, 0)
}

fn tlv_at(b: &[u8], depth: usize) -> Option<(Tlv<'_>, &[u8])> {
    let (tag, first) = (*b.first()?, *b.get(1)?);
    // A tag number past 30 takes more bytes: nothing here uses one.
    if tag & 0x1f == 0x1f {
        return None;
    }
    if first == 0x80 {
        // Indefinite: elements until two zero bytes. Each is at least two
        // bytes long, so the walk ends with the bytes.
        if tag & 0x20 == 0 || depth >= MAX_DEPTH {
            return None;
        }
        let mut at = 2;
        while b.get(at..at + 2)? != [0, 0] {
            at += tlv_at(&b[at..], depth + 1)?.0.raw.len();
        }
        return Some((Tlv { tag, body: &b[2..at], raw: &b[..at + 2] }, &b[at + 2..]));
    }
    let (len, head) = if first < 0x80 {
        (first as usize, 2)
    } else {
        let n = (first & 0x7f) as usize;
        if n > 4 {
            return None;
        }
        (b.get(2..2 + n)?.iter().fold(0usize, |a, x| a << 8 | *x as usize), 2 + n)
    };
    let end = head.checked_add(len)?;
    Some((Tlv { tag, body: b.get(head..end)?, raw: &b[..end] }, &b[end..]))
}

/// The elements inside a constructed one (at most [`MAX_CHILDREN`]).
pub(crate) fn children(b: &[u8]) -> Vec<Tlv<'_>> {
    let mut out = Vec::new();
    let mut rest = b;
    while out.len() < MAX_CHILDREN
        && let Some((t, r)) = tlv(rest)
    {
        out.push(t);
        rest = r;
    }
    out
}

/// How many elements `b` holds, past what [`children`] keeps.
pub(crate) fn count(b: &[u8]) -> usize {
    std::iter::successors(tlv(b), |(_, rest)| tlv(rest)).count()
}

/// The one element inside an explicit tag.
pub(crate) fn inside(t: Tlv<'_>) -> Option<Tlv<'_>> {
    tlv(t.body).map(|(t, _)| t)
}

/// An OCTET STRING's bytes: its own, or — BER may cut one in pieces —
/// its pieces joined.
pub(crate) fn octets(t: Tlv<'_>) -> Cow<'_, [u8]> {
    fn gather(t: Tlv<'_>, out: &mut Vec<u8>, depth: usize) {
        for c in children(t.body) {
            if c.tag & 0x20 != 0 && depth < MAX_DEPTH {
                gather(c, out, depth + 1);
            } else {
                out.extend_from_slice(c.body);
            }
        }
    }
    if t.tag & 0x20 == 0 {
        return Cow::Borrowed(t.body);
    }
    let mut out = Vec::new();
    gather(t, &mut out, 0);
    Cow::Owned(out)
}

/// An object identifier as its dotted numbers.
pub(crate) fn oid(b: &[u8]) -> String {
    let mut out = String::new();
    let mut n = 0u64;
    let mut first = true;
    for byte in b.iter().take(64) {
        n = n << 7 | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            if first {
                // The first two numbers share one: 40 × the first + the second.
                let top = (n / 40).min(2);
                out = format!("{top}.{}", n - top * 40);
                first = false;
            } else {
                out.push_str(&format!(".{n}"));
            }
            n = 0;
        }
    }
    out
}

/// The name people know an identifier by, when it has one here.
fn oid_name(dotted: &str) -> Option<&'static str> {
    Some(match dotted {
        // Names in a distinguished name.
        "2.5.4.3" => "CN",
        "2.5.4.4" => "SN",
        "2.5.4.5" => "serialNumber",
        "2.5.4.6" => "C",
        "2.5.4.7" => "L",
        "2.5.4.8" => "ST",
        "2.5.4.9" => "street",
        "2.5.4.10" => "O",
        "2.5.4.11" => "OU",
        "2.5.4.12" => "title",
        "2.5.4.13" => "description",
        "2.5.4.15" => "businessCategory",
        "2.5.4.17" => "postalCode",
        "2.5.4.42" => "GN",
        "2.5.4.43" => "initials",
        "2.5.4.46" => "dnQualifier",
        "2.5.4.65" => "pseudonym",
        "2.5.4.97" => "organizationIdentifier",
        "0.9.2342.19200300.100.1.25" => "DC",
        "0.9.2342.19200300.100.1.1" => "UID",
        "1.2.840.113549.1.9.1" => "emailAddress",
        "1.2.840.113549.1.9.2" => "unstructuredName",
        "1.3.6.1.4.1.311.60.2.1.1" => "jurisdictionL",
        "1.3.6.1.4.1.311.60.2.1.2" => "jurisdictionST",
        "1.3.6.1.4.1.311.60.2.1.3" => "jurisdictionC",
        // Keys and signatures.
        "1.2.840.113549.1.1.1" => "RSA",
        "1.2.840.113549.1.1.2" => "MD2 with RSA",
        "1.2.840.113549.1.1.4" => "MD5 with RSA",
        "1.2.840.113549.1.1.5" => "SHA-1 with RSA",
        "1.2.840.113549.1.1.7" => "RSA-OAEP",
        "1.2.840.113549.1.1.8" => "MGF1",
        "1.2.840.113549.1.1.10" => "RSA-PSS",
        "1.2.840.113549.1.1.11" => "SHA-256 with RSA",
        "1.2.840.113549.1.1.12" => "SHA-384 with RSA",
        "1.2.840.113549.1.1.13" => "SHA-512 with RSA",
        "1.2.840.113549.1.1.14" => "SHA-224 with RSA",
        "1.3.14.3.2.29" => "SHA-1 with RSA",
        "1.2.840.113549.1.3.1" => "DH",
        "1.2.840.10046.2.1" => "DH (X9.42)",
        "1.2.840.10040.4.1" => "DSA",
        "1.2.840.10040.4.3" => "SHA-1 with DSA",
        "2.16.840.1.101.3.4.3.1" => "SHA-224 with DSA",
        "2.16.840.1.101.3.4.3.2" => "SHA-256 with DSA",
        "1.2.840.10045.2.1" => "EC",
        "1.2.840.10045.4.1" => "SHA-1 with ECDSA",
        "1.2.840.10045.4.3.1" => "SHA-224 with ECDSA",
        "1.2.840.10045.4.3.2" => "SHA-256 with ECDSA",
        "1.2.840.10045.4.3.3" => "SHA-384 with ECDSA",
        "1.2.840.10045.4.3.4" => "SHA-512 with ECDSA",
        "1.2.840.10045.3.1.1" => "P-192",
        "1.2.840.10045.3.1.7" => "P-256",
        "1.3.132.0.33" => "P-224",
        "1.3.132.0.34" => "P-384",
        "1.3.132.0.35" => "P-521",
        "1.3.132.0.10" => "secp256k1",
        "1.3.36.3.3.2.8.1.1.7" => "brainpoolP256r1",
        "1.3.36.3.3.2.8.1.1.11" => "brainpoolP384r1",
        "1.3.36.3.3.2.8.1.1.13" => "brainpoolP512r1",
        "1.2.156.10197.1.301" => "SM2",
        "1.3.101.110" => "X25519",
        "1.3.101.111" => "X448",
        "1.3.101.112" => "Ed25519",
        "1.3.101.113" => "Ed448",
        "2.16.840.1.101.3.4.3.17" => "ML-DSA-44",
        "2.16.840.1.101.3.4.3.18" => "ML-DSA-65",
        "2.16.840.1.101.3.4.3.19" => "ML-DSA-87",
        "2.16.840.1.101.3.4.4.1" => "ML-KEM-512",
        "2.16.840.1.101.3.4.4.2" => "ML-KEM-768",
        "2.16.840.1.101.3.4.4.3" => "ML-KEM-1024",
        "1.2.643.7.1.1.1.1" => "GOST R 34.10-2012 (256-bit)",
        "1.2.643.7.1.1.1.2" => "GOST R 34.10-2012 (512-bit)",
        // Digests and MACs.
        "1.2.840.113549.2.2" => "MD2",
        "1.2.840.113549.2.5" => "MD5",
        "1.3.14.3.2.26" => "SHA-1",
        "2.16.840.1.101.3.4.2.1" => "SHA-256",
        "2.16.840.1.101.3.4.2.2" => "SHA-384",
        "2.16.840.1.101.3.4.2.3" => "SHA-512",
        "2.16.840.1.101.3.4.2.4" => "SHA-224",
        "2.16.840.1.101.3.4.2.5" => "SHA-512/224",
        "2.16.840.1.101.3.4.2.6" => "SHA-512/256",
        "2.16.840.1.101.3.4.2.8" => "SHA3-256",
        "2.16.840.1.101.3.4.2.9" => "SHA3-384",
        "2.16.840.1.101.3.4.2.10" => "SHA3-512",
        "1.2.840.113549.2.7" => "HMAC-SHA1",
        "1.2.840.113549.2.8" => "HMAC-SHA224",
        "1.2.840.113549.2.9" => "HMAC-SHA256",
        "1.2.840.113549.2.10" => "HMAC-SHA384",
        "1.2.840.113549.2.11" => "HMAC-SHA512",
        "2.16.840.1.101.3.4.2.13" => "HMAC-SHA3-224",
        "2.16.840.1.101.3.4.2.14" => "HMAC-SHA3-256",
        "2.16.840.1.101.3.4.2.15" => "HMAC-SHA3-384",
        "2.16.840.1.101.3.4.2.16" => "HMAC-SHA3-512",
        // Ciphers and password-based encryption.
        "1.2.840.113549.1.5.1" => "PBE MD2 DES-CBC",
        "1.2.840.113549.1.5.3" => "PBE MD5 DES-CBC",
        "1.2.840.113549.1.5.6" => "PBE MD5 RC2-CBC",
        "1.2.840.113549.1.5.10" => "PBE SHA-1 DES-CBC",
        "1.2.840.113549.1.5.11" => "PBE SHA-1 RC2-CBC",
        "1.2.840.113549.1.5.12" => "PBKDF2",
        "1.2.840.113549.1.5.13" => "PBES2",
        "1.2.840.113549.1.5.14" => "PBMAC1",
        "1.3.6.1.4.1.11591.4.11" => "scrypt",
        "1.2.840.113549.1.12.1.1" => "PBE SHA-1 RC4-128 (PKCS#12)",
        "1.2.840.113549.1.12.1.2" => "PBE SHA-1 RC4-40 (PKCS#12)",
        "1.2.840.113549.1.12.1.3" => "PBE SHA-1 3-key 3DES-CBC (PKCS#12)",
        "1.2.840.113549.1.12.1.4" => "PBE SHA-1 2-key 3DES-CBC (PKCS#12)",
        "1.2.840.113549.1.12.1.5" => "PBE SHA-1 RC2-128-CBC (PKCS#12)",
        "1.2.840.113549.1.12.1.6" => "PBE SHA-1 RC2-40-CBC (PKCS#12)",
        "1.3.6.1.4.1.42.2.17.1.1" => "the JKS key protector (SHA-1 keystream)",
        "1.3.6.1.4.1.42.2.19.1" => "PBE MD5 3DES (JCEKS)",
        "1.2.840.113549.3.2" => "RC2-CBC",
        "1.2.840.113549.3.4" => "RC4",
        "1.2.840.113549.3.7" => "3DES-CBC",
        "1.3.14.3.2.7" => "DES-CBC",
        "2.16.840.1.101.3.4.1.2" => "AES-128-CBC",
        "2.16.840.1.101.3.4.1.22" => "AES-192-CBC",
        "2.16.840.1.101.3.4.1.42" => "AES-256-CBC",
        "2.16.840.1.101.3.4.1.6" => "AES-128-GCM",
        "2.16.840.1.101.3.4.1.26" => "AES-192-GCM",
        "2.16.840.1.101.3.4.1.46" => "AES-256-GCM",
        "2.16.840.1.101.3.4.1.7" => "AES-128-CCM",
        "2.16.840.1.101.3.4.1.27" => "AES-192-CCM",
        "2.16.840.1.101.3.4.1.47" => "AES-256-CCM",
        "2.16.840.1.101.3.4.1.5" => "AES-128 key wrap",
        "2.16.840.1.101.3.4.1.25" => "AES-192 key wrap",
        "2.16.840.1.101.3.4.1.45" => "AES-256 key wrap",
        "1.2.840.113549.1.9.16.3.6" => "3DES key wrap",
        "1.2.840.113549.1.9.16.3.9" => "PWRI-KEK",
        "1.2.840.113549.1.9.16.3.18" => "ChaCha20-Poly1305",
        "1.3.132.1.11.0" => "ECDH (SHA-224 KDF)",
        "1.3.132.1.11.1" => "ECDH (SHA-256 KDF)",
        "1.3.132.1.11.2" => "ECDH (SHA-384 KDF)",
        "1.3.132.1.11.3" => "ECDH (SHA-512 KDF)",
        "1.3.133.16.840.63.0.2" => "ECDH (SHA-1 KDF)",
        // What a certificate may be used for.
        "2.5.29.37.0" => "any purpose",
        "1.3.6.1.5.5.7.3.1" => "TLS server",
        "1.3.6.1.5.5.7.3.2" => "TLS client",
        "1.3.6.1.5.5.7.3.3" => "code signing",
        "1.3.6.1.5.5.7.3.4" => "email",
        "1.3.6.1.5.5.7.3.5" => "IPsec end system",
        "1.3.6.1.5.5.7.3.6" => "IPsec tunnel",
        "1.3.6.1.5.5.7.3.7" => "IPsec user",
        "1.3.6.1.5.5.7.3.8" => "time stamping",
        "1.3.6.1.5.5.7.3.9" => "OCSP signing",
        "1.3.6.1.5.5.7.3.17" => "IPsec IKE",
        "1.3.6.1.5.5.7.3.36" => "document signing",
        "1.3.6.1.4.1.311.10.3.1" => "Microsoft trust list signing",
        "1.3.6.1.4.1.311.10.3.3" => "Microsoft server gated crypto",
        "1.3.6.1.4.1.311.10.3.4" => "Microsoft encrypting file system",
        "1.3.6.1.4.1.311.10.3.5" => "Windows hardware driver verification",
        "1.3.6.1.4.1.311.10.3.6" => "Windows system component verification",
        "1.3.6.1.4.1.311.10.3.12" => "Microsoft document signing",
        "1.3.6.1.4.1.311.20.2.2" => "smart card logon",
        "1.3.6.1.4.1.311.61.1.1" => "kernel mode code signing",
        "2.16.840.1.113730.4.1" => "Netscape server gated crypto",
        "1.3.6.1.5.2.3.5" => "Kerberos KDC",
        "1.3.6.1.5.2.3.4" => "Kerberos client",
        // Extensions.
        "2.5.29.9" => "subject directory attributes",
        "2.5.29.14" => "subject key identifier",
        "2.5.29.15" => "key usage",
        "2.5.29.16" => "private key usage period",
        "2.5.29.17" => "subject alternative names",
        "2.5.29.18" => "issuer alternative names",
        "2.5.29.19" => "basic constraints",
        "2.5.29.20" => "CRL number",
        "2.5.29.21" => "reason",
        "2.5.29.23" => "hold instruction",
        "2.5.29.24" => "invalidity date",
        "2.5.29.27" => "delta CRL indicator",
        "2.5.29.28" => "issuing distribution point",
        "2.5.29.29" => "certificate issuer",
        "2.5.29.30" => "name constraints",
        "2.5.29.31" => "CRL distribution points",
        "2.5.29.32" => "certificate policies",
        "2.5.29.33" => "policy mappings",
        "2.5.29.35" => "authority key identifier",
        "2.5.29.36" => "policy constraints",
        "2.5.29.37" => "extended key usage",
        "2.5.29.46" => "freshest CRL",
        "2.5.29.54" => "inhibit any policy",
        "2.5.29.55" => "target information",
        "2.5.29.56" => "no revocation available",
        "1.3.6.1.5.5.7.1.1" => "authority information access",
        "1.3.6.1.5.5.7.1.3" => "qualified certificate statements",
        "1.3.6.1.5.5.7.1.11" => "subject information access",
        "1.3.6.1.5.5.7.1.24" => "TLS feature",
        "1.3.6.1.5.5.7.48.1" => "OCSP",
        "1.3.6.1.5.5.7.48.2" => "CA issuers",
        "1.3.6.1.5.5.7.48.3" => "time stamping",
        "1.3.6.1.5.5.7.48.5" => "CA repository",
        "1.3.6.1.5.5.7.48.1.1" => "basic OCSP response",
        "1.3.6.1.5.5.7.48.1.2" => "OCSP nonce",
        "1.3.6.1.5.5.7.48.1.5" => "OCSP no check",
        "1.3.6.1.4.1.11129.2.4.2" => "signed certificate timestamps",
        "1.3.6.1.4.1.11129.2.4.3" => "precertificate poison",
        "1.3.6.1.4.1.11129.2.4.5" => "signed certificate timestamps (OCSP)",
        "2.16.840.1.113730.1.1" => "Netscape certificate type",
        "2.16.840.1.113730.1.13" => "Netscape comment",
        "1.3.6.1.4.1.311.20.2" => "Microsoft certificate template name",
        "1.3.6.1.4.1.311.21.1" => "Microsoft CA version",
        "1.3.6.1.4.1.311.21.7" => "Microsoft certificate template",
        "1.3.6.1.4.1.311.21.10" => "Microsoft application policies",
        "1.3.6.1.4.1.311.20.2.3" => "UPN",
        "1.2.840.113635.100.6.1.2" => "Apple iPhone developer",
        "1.2.840.113635.100.6.1.4" => "Apple iPhone distribution",
        "1.2.840.113635.100.6.1.12" => "Apple Mac developer",
        "1.2.840.113635.100.6.1.13" => "Apple Developer ID application",
        "1.2.840.113635.100.6.2.1" => "Apple worldwide developer relations",
        // Policies.
        "2.5.29.32.0" => "any policy",
        "2.23.140.1.1" => "extended validation (EV)",
        "2.23.140.1.2.1" => "domain validated (DV)",
        "2.23.140.1.2.2" => "organization validated (OV)",
        "2.23.140.1.2.3" => "individual validated (IV)",
        "2.23.140.1.3" => "extended validation code signing",
        "2.23.140.1.4.1" => "code signing baseline",
        "2.23.140.1.5.1.1" => "S/MIME mailbox validated",
        "1.3.6.1.5.5.7.2.1" => "CPS",
        "1.3.6.1.5.5.7.2.2" => "user notice",
        // PKCS#7, CMS, PKCS#9, PKCS#12.
        "1.2.840.113549.1.7.1" => "data",
        "1.2.840.113549.1.7.2" => "signed data",
        "1.2.840.113549.1.7.3" => "enveloped data",
        "1.2.840.113549.1.7.5" => "digested data",
        "1.2.840.113549.1.7.6" => "encrypted data",
        "1.2.840.113549.1.9.16.1.2" => "authenticated data",
        "1.2.840.113549.1.9.16.1.4" => "timestamp info",
        "1.2.840.113549.1.9.16.1.9" => "compressed data",
        "1.2.840.113549.1.9.16.1.23" => "authenticated enveloped data",
        "1.2.840.113549.1.9.3" => "content type",
        "1.2.840.113549.1.9.4" => "message digest",
        "1.2.840.113549.1.9.5" => "signing time",
        "1.2.840.113549.1.9.6" => "counter-signature",
        "1.2.840.113549.1.9.7" => "challenge password",
        "1.2.840.113549.1.9.14" => "extension request",
        "1.2.840.113549.1.9.15" => "S/MIME capabilities",
        "1.2.840.113549.1.9.20" => "friendly name",
        "1.2.840.113549.1.9.21" => "local key id",
        "1.2.840.113549.1.9.22.1" => "X.509 certificate",
        "1.2.840.113549.1.9.52" => "CMS algorithm protection",
        "1.2.840.113549.1.9.16.2.11" => "S/MIME encryption key preference",
        "1.2.840.113549.1.9.16.2.12" => "signing certificate",
        "1.2.840.113549.1.9.16.2.14" => "timestamp token",
        "1.2.840.113549.1.9.16.2.47" => "signing certificate (v2)",
        "1.2.840.113549.1.12.10.1.1" => "key bag",
        "1.2.840.113549.1.12.10.1.2" => "shrouded key bag",
        "1.2.840.113549.1.12.10.1.3" => "certificate bag",
        "1.2.840.113549.1.12.10.1.4" => "CRL bag",
        "1.2.840.113549.1.12.10.1.5" => "secret bag",
        "1.2.840.113549.1.12.10.1.6" => "nested bags",
        "2.16.840.1.113894.746875.1.1" => "Java trusted key usage",
        "1.3.6.1.4.1.311.17.1" => "Microsoft key provider name",
        "1.3.6.1.4.1.311.17.2" => "Microsoft local key set",
        "1.3.6.1.4.1.311.2.1.4" => "Authenticode indirect data",
        "1.3.6.1.4.1.311.2.1.11" => "Authenticode statement type",
        "1.3.6.1.4.1.311.2.1.12" => "Authenticode program info",
        "1.3.6.1.4.1.311.2.4.1" => "Authenticode nested signature",
        "1.3.6.1.4.1.311.3.3.1" => "Microsoft timestamp token",
        "1.3.6.1.4.1.311.10.1" => "certificate trust list",
        "1.3.6.1.4.1.311.13.2.2" => "Microsoft enrollment provider",
        "1.3.6.1.4.1.311.13.2.3" => "Microsoft OS version",
        "1.3.6.1.4.1.311.21.20" => "Microsoft request client info",
        _ => return None,
    })
}

/// The name people know an identifier by; the numbers when it has none here.
pub(crate) fn named(b: &[u8]) -> String {
    let dotted = oid(b);
    oid_name(&dotted).map_or(dotted, str::to_string)
}

/// A string element's text, whichever of ASN.1's string kinds it is.
pub(crate) fn string(t: Tlv<'_>) -> String {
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
pub(crate) fn name(t: Tlv<'_>) -> (String, String) {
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

/// A name's title: its common name, else the whole of it.
fn title_of((whole, common): &(String, String)) -> String {
    if common.is_empty() { whole.clone() } else { common.clone() }
}

/// A UTCTime or GeneralizedTime as seconds since 1970 (UTC).
pub(crate) fn time(t: Tlv<'_>) -> Option<i64> {
    let s = std::str::from_utf8(t.body).ok()?;
    let (year, rest) = match t.tag & 0x1f {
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
    days_of(year, month, day).map(|d| d * 86_400 + hour * 3600 + minute * 60 + second)
}

/// Days since 1970-01-01 of a civil date (the era-of-400-years count).
pub(crate) fn days_of(year: i64, month: i64, day: i64) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || !(0..=9999).contains(&year) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    Some(era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468)
}

/// A moment as its date and how far it is: `2030-01-01 00:00:00 UTC (in 4 years)`.
pub(crate) fn when(now: i64, at: i64) -> String {
    format!("{} ({})", view_doc::utc(at), relative(now, at))
}

/// How many bits a DER INTEGER's magnitude has (a modulus's size).
pub(crate) fn bits(int: &[u8]) -> usize {
    let at = int.iter().position(|b| *b != 0).unwrap_or(int.len());
    int.get(at).map_or(0, |b| (int.len() - at) * 8 - b.leading_zeros() as usize)
}

/// A small DER INTEGER's value (a version, a count of rounds).
pub(crate) fn small(t: Tlv<'_>) -> Option<u64> {
    let digits = t.body.strip_prefix(&[0]).filter(|d| !d.is_empty()).unwrap_or(t.body);
    (t.tag & 0x1f == 0x02 || t.tag == 0x0a).then_some(())?;
    (digits.len() <= 8 && !t.body.is_empty()).then(|| digits.iter().fold(0u64, |a, b| a << 8 | u64::from(*b)))
}

/// A serial number as openssl prints it: hex pairs, no sign byte.
pub(crate) fn serial(t: Tlv<'_>) -> String {
    hex(t.body.strip_prefix(&[0]).filter(|d| !d.is_empty()).unwrap_or(t.body), ":")
}

/// An algorithm identifier's own name: `SHA-256 with RSA`, and what an
/// RSA-PSS one's parameters add.
pub(crate) fn algorithm(t: Tlv<'_>) -> String {
    let parts = children(t.body);
    let Some(alg) = parts.first().filter(|a| a.tag == 0x06) else { return "unknown".into() };
    let name = named(alg.body);
    if name != "RSA-PSS" {
        return name;
    }
    // RSASSA-PSS-params: [0] hash, [1] mask generation, [2] salt length —
    // each absent when it is the default (SHA-1, MGF1 with SHA-1, 20).
    let params = parts.get(1).map(|p| children(p.body)).unwrap_or_default();
    let part = |tag: u8| params.iter().find(|p| p.tag == tag).and_then(|p| inside(*p));
    let hash = part(0xa0).map_or("SHA-1".into(), algorithm);
    let mask = part(0xa1)
        .and_then(|m| children(m.body).get(1).map(|h| algorithm(*h)))
        .map_or("MGF1 SHA-1".into(), |h| format!("MGF1 {h}"));
    let salt = part(0xa2).and_then(small).unwrap_or(20);
    format!("RSA-PSS ({hash}, {mask}, salt {salt} bytes)")
}

/// A public key from its SubjectPublicKeyInfo: what it is (`RSA
/// 2048-bit, exponent 65537`, `EC P-256`, `Ed25519`) and its identifier —
/// the SHA-1 of the key's own bits, as a certificate's key identifier is
/// made.
pub(crate) fn spki(t: Tlv<'_>) -> Option<(String, String)> {
    let [alg, key, ..] = children(t.body)[..] else { return None };
    if alg.tag != 0x30 || key.tag != 0x03 {
        return None;
    }
    // A BIT STRING's first byte counts its unused bits.
    let key = key.body.get(1..)?;
    let parts = children(alg.body);
    let kind = match named(parts.first().filter(|a| a.tag == 0x06)?.body).as_str() {
        kind @ ("RSA" | "RSA-PSS") => match tlv(key).map(|(seq, _)| children(seq.body)).as_deref() {
            Some([n, e, ..]) => match small(*e) {
                Some(e) => format!("{kind} {}-bit, exponent {e}", bits(n.body)),
                None => format!("{kind} {}-bit", bits(n.body)),
            },
            _ => kind.to_string(),
        },
        "EC" => match parts.get(1) {
            Some(curve) if curve.tag == 0x06 => format!("EC {}", named(curve.body)),
            Some(_) => "EC (an explicit curve)".into(),
            None => "EC".into(),
        },
        kind @ ("DSA" | "DH" | "DH (X9.42)") => match parts.get(1).map(|p| children(p.body)).as_deref() {
            Some([p, ..]) => format!("{kind} {}-bit", bits(p.body)),
            _ => kind.to_string(),
        },
        other => other.to_string(),
    };
    Some((kind, hex(&sha1(key), ":")))
}

/// A private key's kind and size, from its algorithm identifier and —
/// for RSA — the size of the modulus in `key`: never a number of it.
fn private_kind(alg: Tlv<'_>, key: &[u8]) -> String {
    let parts = children(alg.body);
    let Some(id) = parts.first().filter(|a| a.tag == 0x06) else { return "unknown".into() };
    match named(id.body).as_str() {
        kind @ ("RSA" | "RSA-PSS") => {
            match tlv(key).and_then(|(seq, _)| children(seq.body).get(1).map(|m| bits(m.body))) {
                Some(n) => format!("{kind} {n}-bit"),
                None => kind.to_string(),
            }
        }
        "EC" => {
            // The curve is the algorithm's parameter, or the key's own [0].
            let own = tlv(key).and_then(|(seq, _)| children(seq.body).into_iter().find(|t| t.tag == 0xa0));
            match parts.get(1).filter(|p| p.tag == 0x06).copied().or_else(|| own.and_then(inside)) {
                Some(curve) if curve.tag == 0x06 => format!("EC {}", named(curve.body)),
                _ => "EC".into(),
            }
        }
        kind @ ("DSA" | "DH") => match parts.get(1).map(|p| children(p.body)).as_deref() {
            Some([p, ..]) => format!("{kind} {}-bit", bits(p.body)),
            _ => kind.to_string(),
        },
        other => other.to_string(),
    }
}

/// How a password locks something, from the algorithm identifier of its
/// encryption: `PBES2: PBKDF2 (HMAC-SHA256, 2048 rounds), AES-256-CBC`.
/// Salts and IVs are no secrets, and no use either: they are not shown.
pub(crate) fn pbe(t: Tlv<'_>) -> String {
    let parts = children(t.body);
    let Some(alg) = parts.first().filter(|a| a.tag == 0x06) else { return "unknown".into() };
    let name = named(alg.body);
    let params = parts.get(1).map(|p| children(p.body)).unwrap_or_default();
    match (name.as_str(), params.as_slice()) {
        ("PBES2", [kdf_alg, cipher, ..]) => format!("PBES2: {}, {}", kdf(*kdf_alg), algorithm(*cipher)),
        ("PBKDF2" | "scrypt", _) => kdf(t),
        // PBES1 and PKCS#12's own: a salt and a count of rounds.
        (_, [salt, rounds, ..]) if salt.tag == 0x04 && rounds.tag == 0x02 => match small(*rounds) {
            Some(n) => format!("{name}, {n} rounds"),
            None => name,
        },
        _ => name,
    }
}

/// A key derivation's name and cost: PBKDF2's rounds and PRF, scrypt's
/// N, r and p.
pub(crate) fn kdf(t: Tlv<'_>) -> String {
    let parts = children(t.body);
    let Some(alg) = parts.first().filter(|a| a.tag == 0x06) else { return "unknown".into() };
    let name = named(alg.body);
    let params = parts.get(1).map(|p| children(p.body)).unwrap_or_default();
    let ints: Vec<u64> = params.iter().filter(|p| p.tag == 0x02).filter_map(|p| small(*p)).collect();
    match name.as_str() {
        "PBKDF2" => {
            // The PRF is HMAC-SHA1 unless one is named.
            let prf = params.iter().find(|p| p.tag == 0x30).map_or("HMAC-SHA1".into(), |p| algorithm(*p));
            match ints.first() {
                Some(n) => format!("PBKDF2 ({prf}, {n} rounds)"),
                None => format!("PBKDF2 ({prf})"),
            }
        }
        "scrypt" => match ints.as_slice() {
            [n, r, p, ..] => format!("scrypt (N={n}, r={r}, p={p})"),
            _ => name,
        },
        _ => name,
    }
}

/// An IP address of 4 or 16 bytes; of 8 or 32, an address and its mask
/// (a name constraint's).
fn ip(b: &[u8]) -> String {
    let one = |b: &[u8]| match b.len() {
        4 => std::net::Ipv4Addr::from(<[u8; 4]>::try_from(b).unwrap()).to_string(),
        _ => std::net::Ipv6Addr::from(<[u8; 16]>::try_from(b).unwrap()).to_string(),
    };
    match b.len() {
        4 | 16 => one(b),
        8 | 32 => format!("{}/{}", one(&b[..b.len() / 2]), one(&b[b.len() / 2..])),
        _ => format!("{} bytes", b.len()),
    }
}

/// One GeneralName, said with its kind: `DNS example.org`, `IP 10.0.0.1`.
pub(crate) fn general_name(n: Tlv<'_>) -> String {
    let text = || String::from_utf8_lossy(n.body).into_owned();
    match n.tag {
        0x81 => format!("email {}", text()),
        0x82 => format!("DNS {}", text()),
        0x86 => format!("URI {}", text()),
        0x87 => format!("IP {}", ip(n.body)),
        0x88 => format!("registered id {}", named(n.body)),
        0xa4 => format!("directory {}", inside(n).map(|d| name(d).0).unwrap_or_default()),
        // OtherName: a type, then [0] its value — a string more often than not.
        0xa0 => match children(n.body).as_slice() {
            [kind, value, ..] => {
                let value = inside(*value).filter(|v| matches!(v.tag, 0x0c | 0x13 | 0x16 | 0x1e)).map(string);
                match value {
                    Some(v) => format!("{} {v}", named(kind.body)),
                    None => format!("other name {}", named(kind.body)),
                }
            }
            _ => "other name".into(),
        },
        0xa3 => "X.400 address".into(),
        0xa5 => "EDI party name".into(),
        tag => format!("name of kind {}", tag & 0x1f),
    }
}

/// `names` as lines under a field, the first [`LIST`] of them.
fn listed(names: Vec<String>, key: &str) -> Vec<(String, String)> {
    let more = names.len().saturating_sub(LIST);
    let mut out: Vec<(String, String)> = names.into_iter().take(LIST).map(|n| (key.to_string(), n)).collect();
    if more > 0 {
        out.push(("…".into(), format!("and {more} more")));
    }
    out
}

/// A revocation reason's words.
fn reason(code: u64) -> &'static str {
    const REASONS: [&str; 11] = [
        "unspecified",
        "key compromise",
        "CA compromise",
        "affiliation changed",
        "superseded",
        "cessation of operation",
        "certificate hold",
        "reason 7",
        "remove from CRL",
        "privilege withdrawn",
        "AA compromise",
    ];
    REASONS.get(code as usize).copied().unwrap_or("an unknown reason")
}

/// The URIs (and other names) of a list of distribution points.
fn distribution_points(list: Tlv<'_>) -> Vec<String> {
    let mut out = Vec::new();
    for point in children(list.body) {
        // DistributionPoint: [0] its name — [0] full names — then reasons, issuer.
        for part in children(point.body).into_iter().filter(|p| p.tag == 0xa0) {
            for full in children(part.body).into_iter().filter(|f| f.tag == 0xa0) {
                out.extend(children(full.body).into_iter().map(general_name));
            }
        }
    }
    out
}

/// A list of signed certificate timestamps (RFC 6962, TLS-encoded): each
/// one's log and time.
pub(crate) fn scts(b: &[u8]) -> Vec<String> {
    let be =
        |b: &[u8], at: usize, n: usize| b.get(at..at + n).map(|x| x.iter().fold(0u64, |a, v| a << 8 | u64::from(*v)));
    let mut out = Vec::new();
    let mut at = 2;
    let end = be(b, 0, 2).map_or(0, |n| n as usize + 2).min(b.len());
    while at + 2 <= end && out.len() < LIST {
        let Some(len) = be(b, at, 2).map(|n| n as usize) else { break };
        let Some(sct) = b.get(at + 2..at + 2 + len) else { break };
        at += 2 + len;
        // Version, the log's id (32 bytes), the time in milliseconds.
        let (Some(log), Some(ms)) = (sct.get(1..33), be(sct, 33, 8)) else { continue };
        out.push(format!("log {} at {}", seckit::b64(log), view_doc::utc((ms / 1000) as i64)));
    }
    out
}

/// One extension's value in words, and its parts as lines under it.
fn extension(id: &str, v: Tlv<'_>, value: &[u8]) -> (String, Vec<(String, String)>) {
    let kids = children(v.body);
    let one = |s: String| (s, Vec::new());
    let many =
        |names: Vec<String>, what: &str| (util::counted(names.len(), what, &format!("{what}s")), listed(names, what));
    match id {
        "2.5.29.17" | "2.5.29.18" | "2.5.29.29" => many(kids.iter().map(|n| general_name(*n)).collect(), "name"),
        "2.5.29.19" => {
            let ca = kids.first().is_some_and(|c| c.tag == 0x01 && c.body != [0]);
            let path = kids.iter().find(|c| c.tag == 0x02).and_then(|c| small(*c));
            one(match (ca, path) {
                (true, Some(n)) => format!("a CA: it may sign other certificates, at most {n} CA levels below it"),
                (true, None) => "a CA: it may sign other certificates".into(),
                _ => "not a CA".into(),
            })
        }
        "2.5.29.15" => {
            const USES: [&str; 9] = [
                "digital signature",
                "non-repudiation",
                "key encipherment",
                "data encipherment",
                "key agreement",
                "signing certificates",
                "signing revocation lists",
                "encipher only",
                "decipher only",
            ];
            let set = |i: usize| v.body.get(1 + i / 8).is_some_and(|b| b & (0x80 >> (i % 8)) != 0);
            one(USES.iter().enumerate().filter(|(i, _)| set(*i)).map(|(_, u)| *u).collect::<Vec<_>>().join(", "))
        }
        "2.16.840.1.113730.1.1" => {
            const TYPES: [&str; 8] = [
                "TLS client",
                "TLS server",
                "S/MIME",
                "object signing",
                "reserved",
                "TLS CA",
                "S/MIME CA",
                "object CA",
            ];
            let set = |i: usize| v.body.get(1).is_some_and(|b| b & (0x80 >> i) != 0);
            one(TYPES.iter().enumerate().filter(|(i, _)| set(*i)).map(|(_, u)| *u).collect::<Vec<_>>().join(", "))
        }
        "2.5.29.37" | "1.3.6.1.4.1.311.21.10" => one(kids
            .iter()
            .map(|u| if u.tag == 0x06 { named(u.body) } else { inside(*u).map_or(String::new(), |o| named(o.body)) })
            .collect::<Vec<_>>()
            .join(", ")),
        "2.5.29.14" => one(hex(v.body, ":")),
        "2.5.29.35" => {
            // [0] the key's id, [1] the issuer's names, [2] its serial.
            let mut parts = Vec::new();
            let mut id = String::new();
            for k in &kids {
                match k.tag {
                    0x80 => id = hex(k.body, ":"),
                    0xa1 => parts.extend(children(k.body).into_iter().map(|n| ("issuer".to_string(), general_name(n)))),
                    0x82 => parts.push(("serial".into(), serial(*k))),
                    _ => {}
                }
            }
            (if id.is_empty() { "by issuer and serial".into() } else { id }, parts)
        }
        "2.5.29.31" | "2.5.29.46" => many(distribution_points(v), "URL"),
        "1.3.6.1.5.5.7.1.1" | "1.3.6.1.5.5.7.1.11" => {
            let parts: Vec<(String, String)> = kids
                .iter()
                .filter_map(|access| match children(access.body).as_slice() {
                    [method, place, ..] => Some((named(method.body), general_name(*place))),
                    _ => None,
                })
                .take(LIST)
                .collect();
            (parts.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", "), parts)
        }
        "2.5.29.32" => {
            let mut parts = Vec::new();
            let mut names = Vec::new();
            for policy in kids.iter().take(LIST) {
                let fields = children(policy.body);
                let Some(id) = fields.first().filter(|i| i.tag == 0x06) else { continue };
                names.push(named(id.body));
                parts.push(("policy".to_string(), named(id.body)));
                // Qualifiers: a CPS address, a notice's text.
                for q in fields.get(1).map(|q| children(q.body)).unwrap_or_default() {
                    match children(q.body).as_slice() {
                        [kind, value, ..] if value.tag == 0x16 => parts.push((named(kind.body), string(*value))),
                        [kind, value, ..] => parts.extend(
                            children(value.body)
                                .into_iter()
                                .filter(|t| matches!(t.tag, 0x0c | 0x16 | 0x1a | 0x1e))
                                .map(|t| (named(kind.body), string(t))),
                        ),
                        _ => {}
                    }
                }
            }
            (names.join(", "), parts)
        }
        "1.3.6.1.4.1.11129.2.4.2" | "1.3.6.1.4.1.11129.2.4.5" => {
            let list = scts(v.body);
            (format!("{} from certificate transparency logs", list.len()), listed(list, "SCT"))
        }
        "1.3.6.1.4.1.11129.2.4.3" => one("a precertificate: not a certificate to trust".into()),
        "2.5.29.30" => {
            // [0] permitted and [1] excluded subtrees, each a name's base.
            let mut parts = Vec::new();
            for (tag, what) in [(0xa0, "permitted"), (0xa1, "excluded")] {
                for tree in kids.iter().filter(|k| k.tag == tag).flat_map(|k| children(k.body)).take(LIST) {
                    parts.extend(children(tree.body).first().map(|base| (what.to_string(), general_name(*base))));
                }
            }
            let count = |what: &str| parts.iter().filter(|p| p.0 == what).count();
            (format!("{} permitted, {} excluded", count("permitted"), count("excluded")), parts)
        }
        "1.3.6.1.5.5.7.1.24" => one(kids
            .iter()
            .filter_map(|f| small(*f))
            .map(|f| match f {
                5 => "OCSP must-staple (status_request)".to_string(),
                17 => "OCSP must-staple (status_request_v2)".to_string(),
                n => format!("TLS extension {n}"),
            })
            .collect::<Vec<_>>()
            .join(", ")),
        "2.5.29.36" => one(kids
            .iter()
            .filter_map(|k| {
                let n = k.body.iter().fold(0u64, |a, b| a << 8 | u64::from(*b));
                match k.tag {
                    0x80 => Some(format!("an explicit policy is required after {n} certificates")),
                    0x81 => Some(format!("policy mapping is inhibited after {n} certificates")),
                    _ => None,
                }
            })
            .collect::<Vec<_>>()
            .join(", ")),
        "2.5.29.20" | "2.5.29.27" | "2.5.29.54" | "1.3.6.1.4.1.311.21.1" => {
            one(small(v).map_or_else(|| hex(v.body, ""), |n| n.to_string()))
        }
        "2.5.29.21" => one(small(v).map_or("unknown", reason).to_string()),
        "2.5.29.24" => one(time(v).map(view_doc::utc).unwrap_or_default()),
        "2.5.29.28" => {
            // [0] the point's name, then flags: only user, only CA, …
            let names: Vec<String> = kids
                .iter()
                .filter(|k| k.tag == 0xa0)
                .flat_map(|k| children(k.body))
                .filter(|f| f.tag == 0xa0)
                .flat_map(|f| children(f.body))
                .map(general_name)
                .collect();
            let flags: Vec<&str> = kids
                .iter()
                .filter(|k| k.body != [0])
                .filter_map(|k| match k.tag {
                    0x81 => Some("only user certificates"),
                    0x82 => Some("only CA certificates"),
                    0x84 => Some("an indirect CRL"),
                    0x85 => Some("only attribute certificates"),
                    _ => None,
                })
                .collect();
            (flags.join(", "), listed(names, "URL"))
        }
        "2.16.840.1.113730.1.13" | "1.3.6.1.4.1.311.20.2" => one(string(v)),
        "1.3.6.1.5.5.7.48.1.5" | "2.5.29.56" => one("yes".into()),
        _ => one(util::counted(value.len(), "byte", "bytes")),
    }
}

/// What a certificate's (or a request's, a list's) extensions say, under
/// one `extensions` field `depth` deep: each by its name, its value in
/// words, its parts under it. An unknown one is named by its number.
pub(crate) fn extensions(list: Tlv<'_>, mut f: Found, depth: u8) -> Found {
    let all = children(list.body);
    f = f.at(depth, "extensions", all.len().to_string());
    for ext in all.iter().take(LIST) {
        let parts = children(ext.body);
        let (Some(id), Some(value)) = (parts.first().filter(|i| i.tag == 0x06), parts.last().filter(|v| v.tag == 0x04))
        else {
            continue;
        };
        let critical = parts.get(1).is_some_and(|c| c.tag == 0x01 && c.body != [0]);
        let dotted = oid(id.body);
        let (said, lines) = match tlv(value.body) {
            Some((inner, _)) => extension(&dotted, inner, value.body),
            None => (util::counted(value.body.len(), "byte", "bytes"), Vec::new()),
        };
        let label = oid_name(&dotted).map_or(dotted, str::to_string);
        f = f.at(depth + 1, if critical { format!("{label} (critical)") } else { label }, said);
        for (k, v) in lines {
            f = f.at(depth + 2, k, v);
        }
    }
    f
}

/// Whether a list of extensions makes its certificate a CA.
fn is_ca(list: Tlv<'_>) -> bool {
    children(list.body).iter().any(|ext| {
        let parts = children(ext.body);
        parts.first().is_some_and(|i| oid(i.body) == "2.5.29.19")
            && parts
                .last()
                .and_then(|v| tlv(v.body))
                .is_some_and(|(inner, _)| children(inner.body).first().is_some_and(|c| c.tag == 0x01 && c.body != [0]))
    })
}

/// A certificate: `top` is the whole of it, `f` its fields from the
/// serial on.
fn certificate(top: Tlv<'_>, f: &[Tlv<'_>], now: i64) -> Option<Found> {
    let (issuer, subject) = (name(f[2]), name(f[4]));
    let [from, to, ..] = children(f[3].body)[..] else { return None };
    let (from, to) = (time(from)?, time(to)?);
    let (key, key_id) = spki(f[5]).unwrap_or_else(|| ("unknown".into(), String::new()));
    let exts = f.iter().find(|t| t.tag == 0xa3).and_then(|t| inside(*t));
    let own = f[2].body == f[4].body;
    let role = match (exts.is_some_and(is_ca), own) {
        (true, true) => "a CA, self-signed: a root",
        (true, false) => "a CA: an intermediate, it may sign other certificates",
        (false, true) => "self-signed, not a CA",
        (false, false) => "a leaf: an end-entity certificate",
    };
    let mut found = Found::new("certificate", title_of(&subject))
        .field("subject", subject.0)
        .field("issuer", issuer.0)
        .field("role", role)
        .field("valid from", when(now, from))
        .field("valid to", when(now, to))
        .field("key", key)
        .field("key id", key_id)
        .field("signature", algorithm(f[1]))
        .field("serial", serial(f[0]));
    if let Some(list) = exts {
        found = extensions(list, found, 0);
    }
    found = found.field("SHA-1", hex(&sha1(top.raw), ":")).field("SHA-256", hex(&sha256(top.raw), ":"));
    if own {
        found.notes.push("self-signed: its issuer is its own subject".into());
    }
    if now > to {
        found.notes.push(format!("expired {} (on {})", relative(now, to), view_doc::utc(to)));
    } else if now < from {
        found.notes.push(format!("not valid before {} ({})", view_doc::utc(from), relative(now, from)));
    }
    Some(found)
}

/// A revocation list: `f` its fields from the algorithm on.
fn revocation_list(top: Tlv<'_>, f: &[Tlv<'_>], signature: Tlv<'_>, now: i64) -> Found {
    let issuer = name(f[1]);
    let mut found = Found::new("revocation list", title_of(&issuer))
        .field("issuer", issuer.0)
        .field("this update", time(f[2]).map(|t| when(now, t)).unwrap_or_default());
    if let Some(next) = f.get(3).and_then(|t| time(*t)) {
        found = found.field("next update", when(now, next));
        if now > next {
            found.notes.push(format!("out of date since {} ({})", view_doc::utc(next), relative(now, next)));
        }
    }
    // The revoked: serial, when, and — in an entry extension — why.
    let list = f.iter().skip(3).find(|t| t.tag == 0x30);
    let total = list.map_or(0, |l| count(l.body));
    found = found.field("revoked", util::counted(total, "certificate", "certificates"));
    let mut reasons: Vec<(&str, usize)> = Vec::new();
    for (i, entry) in list.map(|l| children(l.body)).unwrap_or_default().into_iter().enumerate() {
        let parts = children(entry.body);
        let why = parts
            .iter()
            .find(|p| p.tag == 0x30)
            .into_iter()
            .flat_map(|exts| children(exts.body))
            .find(|ext| children(ext.body).first().is_some_and(|i| oid(i.body) == "2.5.29.21"))
            .and_then(|ext| children(ext.body).last().and_then(|v| inside(*v)).and_then(small))
            .map(reason);
        if let Some(why) = why {
            match reasons.iter_mut().find(|r| r.0 == why) {
                Some(r) => r.1 += 1,
                None => reasons.push((why, 1)),
            }
        }
        if let ([number, at, ..], true) = (parts.as_slice(), i < 20) {
            let at = time(*at).map(view_doc::utc).unwrap_or_default();
            found =
                found.sub(serial(*number), format!("revoked {at}{}", why.map_or(String::new(), |w| format!(" · {w}"))));
        }
    }
    if total > 20 {
        found = found.sub("…", format!("and {} more", total - 20));
    }
    if !reasons.is_empty() {
        let said: Vec<String> = reasons.iter().map(|(why, n)| format!("{why} {n}")).collect();
        found = found.field("reasons", said.join(", "));
    }
    found = found.field("signature", algorithm(signature));
    if let Some(list) = f.iter().find(|t| t.tag == 0xa0).and_then(|t| inside(*t)) {
        found = extensions(list, found, 0);
    }
    found.field("SHA-256", hex(&sha256(top.raw), ":"))
}

/// A certificate request: `info` its subject, key and attributes.
fn request(info: &[Tlv<'_>], signature: Tlv<'_>) -> Option<Found> {
    let subject = name(info[1]);
    let (key, key_id) = spki(info[2])?;
    let mut found = Found::new("certificate request", title_of(&subject))
        .field("subject", subject.0)
        .field("key", key)
        .field("key id", key_id)
        .field("signature", algorithm(signature));
    for attr in info.get(3).map(|a| children(a.body)).unwrap_or_default().into_iter().take(LIST) {
        let [id, set, ..] = children(attr.body)[..] else { continue };
        let value = inside(set);
        match (oid(id.body).as_str(), value) {
            // The extensions it asks for.
            ("1.2.840.113549.1.9.14", Some(list)) => found = extensions(list, found, 0),
            // A password between the requester and its CA: a secret.
            ("1.2.840.113549.1.9.7", _) => found = found.field("challenge password", WITHHELD),
            ("1.2.840.113549.1.9.2", Some(v)) => found = found.field("unstructured name", string(v)),
            (_, _) => found = found.field("attribute", named(id.body)),
        }
    }
    Some(found)
}

/// A PKCS#12 bundle, walked as far as it is in the clear: its integrity
/// check, each part and how it is locked, each bag and its names. A
/// certificate bag outside an encrypted part is read; nothing is
/// decrypted.
fn pkcs12(parts: &[Tlv<'_>], now: i64, depth: usize) -> Vec<Found> {
    let mut found = Found::new("PKCS#12 bundle", "");
    let mut certs: Vec<Found> = Vec::new();
    let (mut keys, mut locked) = (0, 0);
    // MacData: a digest and its algorithm, a salt, a count of rounds (1
    // when absent).
    match parts.get(2).map(|m| children(m.body)).as_deref() {
        Some([digest, rest @ ..]) => {
            let alg = children(digest.body).first().map_or("unknown".into(), |a| pbe(*a));
            let rounds = rest.iter().find(|r| r.tag == 0x02).and_then(|r| small(*r)).unwrap_or(1);
            found = found.field("integrity", format!("a password MAC: {alg}, {rounds} rounds (not checked)"));
        }
        _ => found = found.field("integrity", "none: no MAC over its contents"),
    }
    // The authenticated safe: data holding a sequence of ContentInfo.
    let safe = children(parts[1].body).get(1).and_then(|c| inside(*c)).map(octets).unwrap_or_default();
    let safes = tlv(&safe).map(|(s, _)| children(s.body)).unwrap_or_default();
    for content in safes.iter().take(LIST) {
        let [kind, value, ..] = children(content.body)[..] else { continue };
        match oid(kind.body).as_str() {
            "1.2.840.113549.1.7.1" => {
                let bags = inside(value).map(octets).unwrap_or_default();
                for bag in tlv(&bags).map(|(b, _)| children(b.body)).unwrap_or_default().into_iter().take(LIST) {
                    let [id, value, rest @ ..] = &children(bag.body)[..] else { continue };
                    let Some(value) = inside(*value) else { continue };
                    found = match oid(id.body).as_str() {
                        "1.2.840.113549.1.12.10.1.2" => {
                            keys += 1;
                            let how = children(value.body).first().map_or("unknown".into(), |a| pbe(*a));
                            found
                                .field("shrouded key bag", format!("a private key, encrypted: {how}"))
                                .sub("material", WITHHELD)
                        }
                        "1.2.840.113549.1.12.10.1.1" => {
                            keys += 1;
                            let kind = match children(value.body).as_slice() {
                                [_, alg, key, ..] => private_kind(*alg, key.body),
                                _ => "unknown".into(),
                            };
                            found
                                .field("key bag", format!("a private key, not encrypted: {kind}"))
                                .sub("material", WITHHELD)
                        }
                        "1.2.840.113549.1.12.10.1.3" => {
                            // CertBag: its type, then [0] the certificate in an OCTET STRING.
                            let cert = children(value.body)
                                .get(1)
                                .and_then(|c| inside(*c))
                                .filter(|_| depth < 2)
                                .and_then(|c| der_all(&octets(c), now, depth + 1).into_iter().next());
                            let title = cert.as_ref().map_or("not an X.509 certificate".into(), |c| c.title.clone());
                            certs.extend(cert);
                            found.field("certificate bag", title)
                        }
                        other => found.field(oid_name(other).unwrap_or("bag").to_string(), named(id.body)),
                    };
                    // Its attributes: a friendly name, the id that pairs a key with its certificate.
                    for attr in rest.first().map(|a| children(a.body)).unwrap_or_default().into_iter().take(16) {
                        let [id, set, ..] = children(attr.body)[..] else { continue };
                        let Some(v) = inside(set) else { continue };
                        found = match oid(id.body).as_str() {
                            "1.2.840.113549.1.9.20" => found.sub("friendly name", string(v)),
                            "1.2.840.113549.1.9.21" => found.sub("local key id", hex(v.body, ":")),
                            _ => found.sub("attribute", named(id.body)),
                        };
                    }
                }
            }
            "1.2.840.113549.1.7.6" => {
                // EncryptedData: a version, then the content's type, how it
                // is locked and its bytes.
                locked += 1;
                let info = inside(value).map(|e| children(e.body)).unwrap_or_default();
                let info = info.get(1).map(|i| children(i.body)).unwrap_or_default();
                let how = info.get(1).map_or("unknown".into(), |a| pbe(*a));
                let size = info.get(2).map_or(0, |c| c.body.len());
                found = found
                    .field("encrypted part", format!("{how} · {}", util::size(size as u64)))
                    .sub("contents", "its bags (certificates, usually) are not readable without the password");
            }
            _ => found = found.field("part", named(kind.body)),
        }
    }
    let mut holds = Vec::new();
    if !certs.is_empty() {
        holds.push(util::counted(certs.len(), "certificate", "certificates"));
    }
    if keys > 0 {
        holds.push(util::counted(keys, "private key", "private keys"));
    }
    if locked > 0 {
        holds.push(util::counted(locked, "encrypted part", "encrypted parts"));
    }
    found.title = if holds.is_empty() { "locked".into() } else { holds.join(", ") };
    found.notes.push("its keys and encrypted parts stay encrypted under its password: nothing was decrypted".into());
    let mut out = vec![found];
    out.extend(certs);
    out
}

/// A private key in the clear, said without a number of it: its kind,
/// its form, and that its material is withheld.
fn private_key(kind: &'static str, title: String, form: &str, bytes: usize) -> Found {
    Found::new(kind, title)
        .field("form", form)
        .field("protection", "none: the key is not encrypted")
        .field("material", withheld(bytes))
}

/// Whatever DER structure `b` is, told by its shape: a certificate, a
/// request, a revocation list, a PKCS#7 or PKCS#12 bundle, a key.
pub(crate) fn der(b: &[u8], now: i64) -> Option<Found> {
    der_all(b, now, 0).into_iter().next()
}

/// [`der`], and after the structure itself the certificates it carries
/// (a PKCS#7's, a PKCS#12's clear ones). `depth` counts structures
/// inside structures: past two, nothing more is opened.
pub(crate) fn der_all(b: &[u8], now: i64, depth: usize) -> Vec<Found> {
    let Some((top, _)) = tlv(b).filter(|(t, _)| t.tag == 0x30) else { return Vec::new() };
    let parts = children(top.body);
    let inner = parts.first().map(|p| children(p.body)).unwrap_or_default();
    let tags: Vec<u8> = inner.iter().map(|t| t.tag).collect();
    let first_tags: Vec<u8> = parts.iter().map(|t| t.tag).collect();
    let second: Vec<u8> = parts.get(1).map(|p| children(p.body).iter().map(|t| t.tag).collect()).unwrap_or_default();
    // The shape after an optional version: `tbs` structures differ in
    // their third and fourth fields.
    let skip = usize::from(matches!(tags.first(), Some(0xa0)));
    let one = |f: Option<Found>| f.into_iter().collect::<Vec<_>>();
    match (first_tags.as_slice(), tags.get(skip..).unwrap_or_default()) {
        // Certificate: serial, algorithm, issuer, validity, subject, key.
        ([0x30, 0x30, 0x03], [0x02, 0x30, 0x30, 0x30, 0x30, 0x30, ..]) => one(certificate(top, &inner[skip..], now)),
        // Revocation list: [version], algorithm, issuer, this update, …
        ([0x30, 0x30, 0x03], [0x02, 0x30, 0x30, 0x17 | 0x18, ..] | [0x30, 0x30, 0x17 | 0x18, ..]) => {
            vec![revocation_list(top, &inner[usize::from(tags[0] == 0x02)..], parts[1], now)]
        }
        // Request: version, subject, key, [attributes].
        ([0x30, 0x30, 0x03], [0x02, 0x30, 0x30, ..]) => one(request(&inner, parts[1])),
        // A ContentInfo: PKCS#7 and CMS, by its content type.
        ([0x06, 0xa0], _) => crate::cms::content(parts[0], parts[1], now, depth),
        // PKCS#12: version 3, the authenticated safe, the MAC.
        ([0x02, 0x30, ..], _) if parts[0].body == [3] && second.first() == Some(&0x06) => pkcs12(&parts, now, depth),
        // PKCS#8 private key: version, algorithm, the key in an OCTET STRING.
        ([0x02, 0x30, 0x04, ..], _) if second.first() == Some(&0x06) => vec![private_key(
            "PKCS#8 private key",
            private_kind(parts[1], parts[2].body),
            "PKCS#8",
            parts[2].body.len(),
        )],
        // PKCS#8 under a passphrase: the encryption's parameters, the bytes.
        ([0x30, 0x04], [0x06, ..]) => vec![
            Found::new("PKCS#8 private key", "encrypted")
                .field("form", "PKCS#8, encrypted")
                .field("protection", format!("a passphrase: {}", pbe(parts[0])))
                .field("material", format!("{WITHHELD}: {} encrypted", util::size(parts[1].body.len() as u64))),
        ],
        // A public key alone.
        ([0x30, 0x03], [0x06, ..]) => {
            one(spki(top).map(|(kind, id)| Found::new("public key", kind).field("key id", id)))
        }
        // PKCS#1 RSA: a public key is two integers, a private one nine —
        // and a DSA private key six.
        ([0x02, 0x02], _) => {
            let exponent = small(parts[1]).map_or(String::new(), |e| format!(", exponent {e}"));
            vec![
                Found::new("public key", format!("RSA {}-bit{exponent}", bits(parts[0].body)))
                    .field("form", "PKCS#1")
                    .field("key id", hex(&sha1(top.raw), ":")),
            ]
        }
        ([0x02, 0x02, 0x02, 0x02, 0x02, 0x02], _) => vec![private_key(
            "private key",
            format!("DSA {}-bit", bits(parts[1].body)),
            "the traditional DSA form",
            top.body.len(),
        )],
        ([0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, ..], _) => {
            vec![private_key("private key", format!("RSA {}-bit", bits(parts[1].body)), "PKCS#1", top.body.len())]
        }
        // SEC1 EC private key: version 1, the key, [0] its curve.
        ([0x02, 0x04, ..], _) if parts[0].body == [1] => {
            let curve = parts.iter().find(|t| t.tag == 0xa0).and_then(|t| inside(*t)).map(|c| named(c.body));
            let title = curve.map_or("EC".into(), |c| format!("EC {c}"));
            vec![private_key("private key", title, "SEC1", parts[1].body.len())]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::schema::Body;

    /// A DER element: its tag, its length, its contents.
    pub(crate) fn el(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        match body.len() {
            n @ 0..=127 => out.push(n as u8),
            n @ 128..=255 => out.extend([0x81, n as u8]),
            n => out.extend([0x82, (n >> 8) as u8, n as u8]),
        }
        out.extend_from_slice(body);
        out
    }

    pub(crate) fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
        el(0x30, &parts.concat())
    }

    /// `CN=<cn>, O=Sample` as a distinguished name.
    pub(crate) fn dn(cn: &str) -> Vec<u8> {
        let rdn = |oid: &[u8], v: &str| el(0x31, &seq(&[el(0x06, oid), el(0x0c, v.as_bytes())]));
        seq(&[rdn(&[0x55, 4, 10], "Sample"), rdn(&[0x55, 4, 3], cn)])
    }

    /// An EC P-256 key's SubjectPublicKeyInfo.
    fn ec_key() -> Vec<u8> {
        let alg =
            seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1]), el(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7])]);
        seq(&[alg, el(0x03, &[0, 4, 1, 2, 3])])
    }

    /// One extension: its id, its value.
    fn ext(oid: &[u8], value: &[u8]) -> Vec<u8> {
        seq(&[el(0x06, oid), el(0x04, value)])
    }

    /// A certificate from `issuer` to `subject`, valid 2020 to `to`, for
    /// the DNS name `example.org`: a CA when `ca`.
    pub(crate) fn certificate(issuer: &str, subject: &str, to: &str, ca: bool) -> Vec<u8> {
        let alg = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2])]);
        let san = ext(
            &[0x55, 0x1d, 0x11],
            &seq(&[
                el(0x82, b"example.org"),
                el(0x87, &[10, 0, 0, 1]),
                el(0x81, b"a@example.org"),
                el(0x86, b"https://example.org/"),
                el(0xa4, &dn("dir")),
                el(0x87, &[0x20, 1, 0xd, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]),
            ]),
        );
        let constraints = seq(&[
            el(0x06, &[0x55, 0x1d, 0x13]),
            el(0x01, &[0xff]),
            el(0x04, &seq(&if ca { vec![el(0x01, &[0xff]), el(0x02, &[0])] } else { vec![] })),
        ]);
        let usage = ext(&[0x55, 0x1d, 0x0f], &el(0x03, &[1, 0x86]));
        let purposes = ext(
            &[0x55, 0x1d, 0x25],
            &seq(&[el(0x06, &[0x2b, 6, 1, 5, 5, 7, 3, 1]), el(0x06, &[0x2b, 6, 1, 5, 5, 7, 3, 2])]),
        );
        let ski = ext(&[0x55, 0x1d, 0x0e], &el(0x04, &[0xaa, 0xbb]));
        let aki = ext(&[0x55, 0x1d, 0x23], &seq(&[el(0x80, &[0xcc, 0xdd])]));
        let crl =
            ext(&[0x55, 0x1d, 0x1f], &seq(&[seq(&[el(0xa0, &el(0xa0, &el(0x86, b"http://crl.example.org/a.crl")))])]));
        let aia = ext(
            &[0x2b, 6, 1, 5, 5, 7, 1, 1],
            &seq(&[
                seq(&[el(0x06, &[0x2b, 6, 1, 5, 5, 7, 0x30, 1]), el(0x86, b"http://ocsp.example.org")]),
                seq(&[el(0x06, &[0x2b, 6, 1, 5, 5, 7, 0x30, 2]), el(0x86, b"http://ca.example.org/ca.crt")]),
            ]),
        );
        let policies = ext(
            &[0x55, 0x1d, 0x20],
            &seq(&[seq(&[
                el(0x06, &[0x67, 0x81, 0x0c, 1, 2, 1]),
                seq(&[seq(&[el(0x06, &[0x2b, 6, 1, 5, 5, 7, 2, 1]), el(0x16, b"https://cps.example.org")])]),
            ])]),
        );
        // One SCT: version 0, a log id of 32 bytes, a time, no extensions.
        let mut sct = vec![0];
        sct.extend([7; 32]);
        sct.extend(1_600_000_000_000u64.to_be_bytes());
        sct.extend([0, 0, 4, 3, 0, 0]);
        let list = [&(sct.len() as u16 + 2).to_be_bytes()[..], &(sct.len() as u16).to_be_bytes(), &sct].concat();
        let scts = ext(&[0x2b, 6, 1, 4, 1, 0xd6, 0x79, 2, 4, 2], &el(0x04, &list));
        let staple = ext(&[0x2b, 6, 1, 5, 5, 7, 1, 24], &seq(&[el(0x02, &[5])]));
        let limits = ext(
            &[0x55, 0x1d, 0x1e],
            &seq(&[
                el(0xa0, &seq(&[el(0x82, b".example.org")])),
                el(0xa1, &seq(&[el(0x87, &[10, 0, 0, 0, 255, 0, 0, 0])])),
            ]),
        );
        let unknown = seq(&[el(0x06, &[0x2a, 3, 4]), el(0x01, &[0xff]), el(0x04, &[1, 2, 3])]);
        let tbs = seq(&[
            el(0xa0, &el(0x02, &[2])),
            el(0x02, &[0x01, 0xab]),
            alg.clone(),
            dn(issuer),
            seq(&[el(0x17, b"200101000000Z"), el(0x17, to.as_bytes())]),
            dn(subject),
            ec_key(),
            el(
                0xa3,
                &seq(&[san, constraints, usage, purposes, ski, aki, crl, aia, policies, scts, staple, limits, unknown]),
            ),
        ]);
        seq(&[tbs, alg, el(0x03, &[0, 9, 9])])
    }

    pub(crate) fn pem(label: &str, der: &[u8]) -> String {
        let b64 = util::data_url("", der);
        format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", b64.rsplit(',').next().unwrap())
    }

    /// The fields under the field `k`, as `key=value` lines.
    pub(crate) fn under(f: &Found, k: &str) -> Vec<String> {
        let at = f.fields.iter().position(|x| x.1.starts_with(k)).unwrap_or_else(|| panic!("no {k}: {:?}", f.fields));
        let depth = f.fields[at].0;
        f.fields[at + 1..].iter().take_while(|x| x.0 > depth).map(|x| format!("{}={}", x.1, x.2)).collect()
    }

    /// Every word a document says, as the window gets it.
    pub(crate) fn said(found: &[Found]) -> String {
        format!("{found:?}")
    }

    /// The year 2025, in seconds: between the test certificates' dates.
    pub(crate) const NOW: i64 = 1_750_000_000;

    /// A certificate openssl made for this test (`req -x509`, an RSA
    /// 1024-bit key thrown away): its own words are what openssl prints.
    const REAL: &str = include_str!("../tests/sec/example.crt.b64");

    #[test]
    fn a_certificate_is_read_field_by_field() {
        let f = der(&certificate("Root", "example.org", "300101000000Z", false), NOW).unwrap();
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("certificate", "example.org"));
        assert_eq!(f.get("subject"), "O=Sample, CN=example.org");
        assert_eq!(f.get("issuer"), "O=Sample, CN=Root");
        assert_eq!(f.get("valid from"), "2020-01-01 00:00:00 UTC (5 years ago)");
        assert_eq!(f.get("valid to"), "2030-01-01 00:00:00 UTC (in 4 years)");
        assert_eq!(f.get("key"), "EC P-256");
        assert_eq!(f.get("signature"), "SHA-256 with ECDSA");
        assert_eq!(f.get("serial"), "01:ab");
        assert!(f.get("role").starts_with("a leaf"), "{}", f.get("role"));
        assert_eq!(f.get("SHA-256").len(), 32 * 3 - 1);
        assert_eq!(f.get("SHA-1").len(), 20 * 3 - 1);
        assert!(f.notes.is_empty(), "{:?}", f.notes);
        // Its own issuer, a CA, and past its last day: all said.
        let f = der(&certificate("Root", "Root", "210101000000Z", true), NOW).unwrap();
        assert_eq!(f.get("role"), "a CA, self-signed: a root");
        assert!(f.notes.iter().any(|n| n.contains("self-signed")), "{:?}", f.notes);
        assert!(f.notes.iter().any(|n| n.contains("expired 4 years ago (on 2021-01-01")), "{:?}", f.notes);
    }

    #[test]
    fn every_extension_is_said_in_words() {
        let f = der(&certificate("Root", "Root", "300101000000Z", true), NOW).unwrap();
        assert_eq!(f.get("extensions"), "13");
        assert_eq!(
            under(&f, "subject alternative names"),
            [
                "name=DNS example.org",
                "name=IP 10.0.0.1",
                "name=email a@example.org",
                "name=URI https://example.org/",
                "name=directory O=Sample, CN=dir",
                "name=IP 2001:db8::1"
            ]
        );
        assert_eq!(f.get("subject alternative names"), "6 names");
        assert_eq!(
            f.get("basic constraints (critical)"),
            "a CA: it may sign other certificates, at most 0 CA levels below it"
        );
        assert_eq!(f.get("key usage"), "digital signature, signing certificates, signing revocation lists");
        assert_eq!(f.get("extended key usage"), "TLS server, TLS client");
        assert_eq!(f.get("subject key identifier"), "aa:bb");
        assert_eq!(f.get("authority key identifier"), "cc:dd");
        assert_eq!(under(&f, "CRL distribution points"), ["URL=URI http://crl.example.org/a.crl"]);
        assert_eq!(
            under(&f, "authority information access"),
            ["OCSP=URI http://ocsp.example.org", "CA issuers=URI http://ca.example.org/ca.crt"]
        );
        assert_eq!(f.get("certificate policies"), "domain validated (DV)");
        assert!(under(&f, "certificate policies").contains(&"CPS=https://cps.example.org".to_string()));
        assert_eq!(f.get("signed certificate timestamps"), "1 from certificate transparency logs");
        assert!(under(&f, "signed certificate timestamps")[0].ends_with("at 2020-09-13 12:26:40 UTC"));
        assert_eq!(f.get("TLS feature"), "OCSP must-staple (status_request)");
        assert_eq!(under(&f, "name constraints"), ["permitted=DNS .example.org", "excluded=IP 10.0.0.0/255.0.0.0"]);
        assert_eq!(f.get("1.2.3.4 (critical)"), "3 bytes");
    }

    /// What openssl says of its own certificate, this reader says too.
    #[test]
    fn a_real_certificate_reads_as_openssl_reads_it() {
        let f = der(&util::unbase64(REAL.trim()).unwrap(), NOW).unwrap();
        let facts: Vec<&str> = include_str!("../tests/sec/example.crt.facts").lines().collect();
        let fact = |k: &str| facts.iter().find_map(|l| l.strip_prefix(k)).unwrap_or_else(|| panic!("no fact {k}"));
        assert_eq!(f.get("SHA-1"), fact("sha1="));
        assert_eq!(f.get("SHA-256"), fact("sha256="));
        assert_eq!(f.get("serial"), fact("serial="));
        assert_eq!(f.get("subject key identifier"), fact("ski="));
        assert_eq!(f.get("key id"), fact("ski="), "the key id is the SHA-1 of the key, as openssl makes it");
        assert_eq!(f.get("key"), "RSA 1024-bit, exponent 65537");
        assert_eq!(f.get("signature"), "SHA-256 with RSA");
        assert_eq!(f.get("subject"), "CN=example.org");
        assert_eq!(under(&f, "subject alternative names"), ["name=DNS example.org", "name=DNS www.example.org"]);
    }

    #[test]
    fn a_pem_file_counts_what_it_holds_and_links_its_chain() {
        let chain = pem("CERTIFICATE", &certificate("Mid", "example.org", "300101000000Z", false))
            + &pem("CERTIFICATE", &certificate("Root", "Mid", "300101000000Z", true))
            + &pem("CERTIFICATE", &certificate("Other", "Other", "300101000000Z", true));
        let p = crate::scratch::file("chain.pem", chain);
        let doc = read(&p, Some("pem")).unwrap();
        assert_eq!(doc.summary, "PEM file · 3 certificates");
        let Body::Tree { nodes } = &doc.body else { panic!("not a tree") };
        assert_eq!((nodes[0].label.as_str(), nodes[0].value.as_str()), ("certificate", "example.org"));
        let chain: Vec<&str> = nodes.iter().filter(|n| n.label == "chain").map(|n| n.value.as_str()).collect();
        assert_eq!(chain.len(), 2, "{chain:?}");
        assert!(chain[0].starts_with("issued by the next certificate (Mid), by name"), "{chain:?}");
        assert!(chain[1].starts_with("not issued by the next certificate (Other)"), "{chain:?}");
        // The leaf's fields are the file's metadata too; each block says its label.
        assert!(doc.meta.iter().any(|m| m.k == "issuer" && m.v == "O=Sample, CN=Mid"), "{:?}", doc.meta);
        assert!(nodes.iter().any(|n| n.label == "PEM block" && n.value.starts_with("CERTIFICATE · ")));
        // One certificate alone names itself in the summary.
        let p = crate::scratch::file("a.crt", certificate("Root", "example.org", "300101000000Z", false));
        assert_eq!(read(&p, Some("crt")).unwrap().summary, "X.509 certificate · example.org");
    }

    /// A key whose every byte is a pattern: whatever form it is in, no
    /// rendering of the pattern reaches the document.
    const SECRET: [u8; 24] = [0xA5; 24];

    fn assert_withheld(found: &[Found]) {
        let all = said(found).to_lowercase();
        assert!(all.contains(WITHHELD), "{all}");
        for leak in ["a5a5", "a5:a5", "165, 165", "paWl", "pawl", "10863", "2779096485"] {
            assert!(!all.contains(leak), "the key's bytes leak as {leak}: {all}");
        }
    }

    #[test]
    fn requests_keys_and_bundles_are_told_by_their_shape() {
        // A request: version, subject, key; a challenge password is a secret.
        let password =
            seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 7]), el(0x31, &el(0x0c, b"hunter2"))]);
        let asked = seq(&[
            el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 14]),
            el(0x31, &seq(&[ext(&[0x55, 0x1d, 0x11], &seq(&[el(0x82, b"example.org")]))])),
        ]);
        let info = seq(&[el(0x02, &[0]), dn("example.org"), ec_key(), el(0xa0, &[password, asked].concat())]);
        let alg = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2])]);
        let f = der(&seq(&[info, alg, el(0x03, &[0])]), NOW).unwrap();
        assert_eq!(
            (f.kind.as_str(), f.title.as_str(), f.get("key")),
            ("certificate request", "example.org", "EC P-256")
        );
        assert_eq!((f.get("challenge password"), f.get("signature")), (WITHHELD, "SHA-256 with ECDSA"));
        assert_eq!(under(&f, "subject alternative names"), ["name=DNS example.org"]);
        assert!(!said(std::slice::from_ref(&f)).contains("hunter2"));
        // PKCS#8: an RSA key whose modulus is 16 bits — its size said, its bytes never.
        let rsa = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1]), el(0x05, &[])]);
        let inner = seq(&[el(0x02, &[0]), el(0x02, &[0, 0xff, 0xff]), el(0x02, &SECRET)]);
        let f = der(&seq(&[el(0x02, &[0]), rsa.clone(), el(0x04, &inner)]), NOW).unwrap();
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("PKCS#8 private key", "RSA 16-bit"));
        assert!(f.fields.iter().all(|f| !f.2.contains("ff")), "{:?}", f.fields);
        assert_withheld(&[f]);
        // A public key says its exponent, which is no secret, and its id.
        let key = seq(&[el(0x02, &[0x7f, 0xff]), el(0x02, &[1, 0, 1])]);
        let f = der(&seq(&[rsa, el(0x03, &[&[0u8][..], &key].concat())]), NOW).unwrap();
        assert_eq!((f.title.as_str(), f.get("key id")), ("RSA 15-bit, exponent 65537", hex(&sha1(&key), ":").as_str()));
        // SEC1, PKCS#1 and the DSA form: kind and size, the material withheld.
        let curve = el(0xa0, &el(0x06, &[0x2b, 0x81, 0x04, 0, 0x22]));
        let f = der(&seq(&[el(0x02, &[1]), el(0x04, &SECRET), curve]), NOW).unwrap();
        assert_eq!((f.title.as_str(), f.get("material")), ("EC P-384", "withheld (24 bytes)"));
        assert_withheld(&[f]);
        let ints =
            |n: usize| seq(&[vec![el(0x02, &[0]), el(0x02, &[0x7f, 0xff])], vec![el(0x02, &SECRET); n - 2]].concat());
        let f = der(&ints(9), NOW).unwrap();
        assert_eq!((f.title.as_str(), f.get("form")), ("RSA 15-bit", "PKCS#1"));
        assert_withheld(&[f]);
        let f = der(&ints(6), NOW).unwrap();
        assert_eq!(f.title, "DSA 15-bit");
        assert_withheld(&[f]);
    }

    #[test]
    fn a_locked_key_says_what_locks_it() {
        // PBES2: PBKDF2 with HMAC-SHA256 and 2048 rounds, then AES-256-CBC.
        let prf = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 2, 9]), el(0x05, &[])]);
        let pbkdf2 = seq(&[
            el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 12]),
            seq(&[el(0x04, &[1; 8]), el(0x02, &[8, 0]), prf]),
        ]);
        let aes = seq(&[el(0x06, &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 42]), el(0x04, &[2; 16])]);
        let pbes2 = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 13]), seq(&[pbkdf2, aes.clone()])]);
        let f = der(&seq(&[pbes2, el(0x04, &SECRET)]), NOW).unwrap();
        assert_eq!(f.title, "encrypted");
        assert_eq!(f.get("protection"), "a passphrase: PBES2: PBKDF2 (HMAC-SHA256, 2048 rounds), AES-256-CBC");
        assert_withheld(&[f]);
        // scrypt says its cost.
        let scrypt = seq(&[
            el(0x06, &[0x2b, 6, 1, 4, 1, 0xda, 0x47, 4, 11]),
            seq(&[el(0x04, &[1; 8]), el(0x02, &[0x40, 0]), el(0x02, &[8]), el(0x02, &[1])]),
        ]);
        let pbes2 = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 13]), seq(&[scrypt, aes])]);
        let f = der(&seq(&[pbes2, el(0x04, &SECRET)]), NOW).unwrap();
        assert_eq!(f.get("protection"), "a passphrase: PBES2: scrypt (N=16384, r=8, p=1), AES-256-CBC");
        // A legacy PEM under a passphrase names its cipher, whatever its bytes.
        let locked = "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,00\n\npaWlpaWl\n-----END RSA PRIVATE KEY-----\n";
        let f = pem_blocks(locked, NOW);
        assert_eq!(f[0].title, "RSA · encrypted");
        assert!(f[0].get("protection").contains("AES-128-CBC"), "{:?}", f[0]);
        assert_eq!(under(&f[0], "PEM block"), ["header=Proc-Type: 4,ENCRYPTED", "header=DEK-Info: AES-128-CBC,00"]);
        assert_withheld(&f);
    }

    #[test]
    fn a_pkcs12_lists_its_bags_and_opens_nothing() {
        let pbe = seq(&[
            el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 1, 3]),
            seq(&[el(0x04, &[1; 8]), el(0x02, &[8, 0])]),
        ]);
        let attrs = el(
            0x31,
            &[
                seq(&[
                    el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 20]),
                    el(0x31, &el(0x1e, &[0, b'm', 0, b'e'])),
                ]),
                seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 21]), el(0x31, &el(0x04, &[1, 2]))]),
            ]
            .concat(),
        );
        let bag = |n: u8, value: Vec<u8>| {
            seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 10, 1, n]), el(0xa0, &value), attrs.clone()])
        };
        let key = bag(2, seq(&[pbe.clone(), el(0x04, &SECRET)]));
        let cert = certificate("Root", "example.org", "300101000000Z", false);
        let x509 = el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 22, 1]);
        let cert = bag(3, seq(&[x509, el(0xa0, &el(0x04, &cert))]));
        let data = |bytes: Vec<u8>| {
            seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1]), el(0xa0, &el(0x04, &bytes))])
        };
        let encrypted = seq(&[
            el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 6]),
            el(
                0xa0,
                &seq(&[
                    el(0x02, &[0]),
                    seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1]), pbe, el(0x80, &SECRET)]),
                ]),
            ),
        ]);
        let safe = seq(&[data(seq(&[key, cert])), encrypted]);
        let sha1_alg = seq(&[el(0x06, &[0x2b, 0x0e, 3, 2, 26]), el(0x05, &[])]);
        let mac = seq(&[seq(&[sha1_alg, el(0x04, &[3; 20])]), el(0x04, &[4; 8]), el(0x02, &[8, 0])]);
        let found = der_all(&seq(&[el(0x02, &[3]), data(safe), mac]), NOW, 0);
        let f = &found[0];
        assert_eq!(
            (f.kind.as_str(), f.title.as_str()),
            ("PKCS#12 bundle", "1 certificate, 1 private key, 1 encrypted part")
        );
        assert_eq!(f.get("integrity"), "a password MAC: SHA-1, 2048 rounds (not checked)");
        assert_eq!(
            f.get("shrouded key bag"),
            "a private key, encrypted: PBE SHA-1 3-key 3DES-CBC (PKCS#12), 2048 rounds"
        );
        assert_eq!(under(f, "shrouded key bag"), ["material=withheld", "friendly name=me", "local key id=01:02"]);
        assert_eq!(f.get("certificate bag"), "example.org");
        assert!(f.get("encrypted part").starts_with("PBE SHA-1 3-key 3DES-CBC (PKCS#12), 2048 rounds · 24 B"));
        assert!(f.notes[0].contains("nothing was decrypted"));
        // The clear certificate is read as any other.
        assert_eq!((found[1].kind.as_str(), found[1].get("key")), ("certificate", "EC P-256"));
        assert_withheld(&found);
    }

    #[test]
    fn a_revocation_list_counts_and_says_why() {
        let alg = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2])]);
        let entry = |serial: u8, why: Option<u8>| {
            let mut parts = vec![el(0x02, &[serial]), el(0x17, b"240101000000Z")];
            parts.extend(why.map(|w| seq(&[ext(&[0x55, 0x1d, 0x15], &el(0x0a, &[w]))])));
            seq(&parts)
        };
        let number = seq(&[ext(&[0x55, 0x1d, 0x14], &el(0x02, &[7]))]);
        let tbs = seq(&[
            el(0x02, &[1]),
            alg.clone(),
            dn("Root"),
            el(0x17, b"240101000000Z"),
            el(0x17, b"240201000000Z"),
            seq(&[entry(1, Some(1)), entry(2, Some(1)), entry(3, None)]),
            el(0xa0, &number),
        ]);
        let f = der(&seq(&[tbs, alg, el(0x03, &[0])]), NOW).unwrap();
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("revocation list", "Root"));
        assert_eq!((f.get("revoked"), f.get("reasons")), ("3 certificates", "key compromise 2"));
        assert_eq!(under(&f, "revoked")[0], "01=revoked 2024-01-01 00:00:00 UTC · key compromise");
        assert_eq!(f.get("CRL number"), "7");
        assert!(f.get("next update").ends_with("(16 months ago)") || f.get("next update").contains("ago"));
        assert!(f.notes[0].starts_with("out of date since 2024-02-01"), "{:?}", f.notes);
    }

    #[test]
    fn rsa_pss_says_its_parameters() {
        let sha256 = seq(&[el(0x06, &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 1])]);
        let mgf = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 8]), sha256.clone()]);
        let params = seq(&[el(0xa0, &sha256), el(0xa1, &mgf), el(0xa2, &el(0x02, &[32]))]);
        let alg = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 10]), params]);
        assert_eq!(algorithm(tlv(&alg).unwrap().0), "RSA-PSS (SHA-256, MGF1 SHA-256, salt 32 bytes)");
        let bare = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 10]), seq(&[])]);
        assert_eq!(algorithm(tlv(&bare).unwrap().0), "RSA-PSS (SHA-1, MGF1 SHA-1, salt 20 bytes)");
    }

    #[test]
    fn every_pem_label_gets_a_view() {
        // Parameters by their label; an unknown label outlined, its values unsaid.
        let dh = pem("DH PARAMETERS", &seq(&[el(0x02, &[0x7f, 0xff]), el(0x02, &[2])]));
        let ec = pem("EC PARAMETERS", &el(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7]));
        let odd = pem("NOVEL THING", &seq(&[el(0x02, &SECRET), el(0x0c, b"hunter2"), el(0x06, &[0x55, 4, 3])]));
        let junk = "-----BEGIN JUNK-----\nAAECAw==\n-----END JUNK-----\n";
        let f = pem_blocks(&[dh, ec, odd, junk.into()].concat(), NOW);
        assert_eq!((f[0].kind.as_str(), f[0].title.as_str()), ("Diffie-Hellman parameters", "15-bit prime"));
        assert_eq!((f[1].kind.as_str(), f[1].title.as_str()), ("EC parameters", "P-256"));
        assert_eq!((f[2].kind.as_str(), f[2].title.as_str()), ("PEM block", "NOVEL THING"));
        assert_eq!(
            under(&f[2], "parses as"),
            ["SEQUENCE=3 elements", "INTEGER=192 bits", "string=7 bytes", "OBJECT IDENTIFIER=CN"]
        );
        assert!(!said(&f).contains("hunter2"));
        assert_withheld(&[f[2].clone().field("material", WITHHELD)]);
        assert_eq!(f[3].get("parses as"), "bytes that are no ASN.1 structure");
        assert!(f[3].get("PEM block").starts_with("JUNK · 4 B"), "{:?}", f[3]);
    }

    #[test]
    fn ber_lengths_and_cut_octets_are_followed() {
        // An indefinite length ends at its mark; an OCTET STRING in pieces is joined.
        let b = [0x30, 0x80, 0x24, 0x80, 0x04, 1, b'a', 0x04, 2, b'b', b'c', 0, 0, 0x02, 1, 5, 0, 0, 0xff];
        let (top, rest) = tlv(&b).unwrap();
        assert_eq!((top.raw.len(), rest), (18, &[0xff][..]));
        let kids = children(top.body);
        assert_eq!((kids.len(), &*octets(kids[0]), small(kids[1])), (2, &b"abc"[..], Some(5)));
        // No end mark, or nesting past the cap: no element, no overflow.
        assert!(tlv(&[0x30, 0x80, 0x02, 1, 5]).is_none());
        assert!(tlv(&[0x30, 0x80].repeat(100_000)).is_none());
        assert_eq!(oid(&[0x2a, 0x86, 0x48]), "1.2.840");
        assert_eq!(oid(&[0x88, 0x37, 3]), "2.999.3");
    }

    #[test]
    fn der_shapes_are_named_for_the_detector() {
        let id = |b: &[u8]| sig_magic(b).map(|h| h.0);
        assert_eq!(id(&certificate("Root", "example.org", "300101000000Z", false)), Some("crt"));
        let rsa = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1]), el(0x05, &[])]);
        assert_eq!(id(&seq(&[el(0x02, &[0]), rsa, el(0x04, &seq(&[el(0x02, &[0])]))])), Some("key"));
        assert_eq!(id(&seq(&[el(0x02, &[1]), el(0x04, &[9; 32])])), Some("key"));
        // Bytes after the structure, words, a bare sequence: not named.
        assert_eq!(id(&[&certificate("a", "b", "300101000000Z", false)[..], b"tail"].concat()), None);
        assert_eq!(id(b"0\nSECTION\n2\nHEADER\n"), None);
        assert_eq!(id(&seq(&[el(0x0c, b"hi")])), None);
    }

    /// Cut anywhere, a structure is read as far as it goes or not at
    /// all: never a panic, never a field from past the cut.
    #[test]
    fn a_cut_structure_never_panics() {
        let cert = certificate("Root", "example.org", "300101000000Z", true);
        let text = pem("CERTIFICATE", &cert);
        for end in 0..cert.len() {
            der_all(&cert[..end], NOW, 0);
            sig_magic(&cert[..end]);
            everything(&cert[..end], NOW);
            // A length that lies, at every place.
            let mut lie = cert.clone();
            lie[end] = 0xff;
            everything(&lie, NOW);
            lie[end] = 0x80;
            everything(&lie, NOW);
        }
        for end in 0..text.len() {
            pem_blocks(&text[..end], NOW);
        }
        assert!(der(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff], NOW).is_none(), "a length past the file");
    }

    /// Words under a key's name are not a structure this reader knows:
    /// they are counted, never shown — they may be a secret in a form
    /// not read here.
    #[test]
    fn an_unknown_file_named_as_a_key_is_not_printed() {
        let p = crate::scratch::file("odd.pem", "hunter2 is the passphrase\nsecond line\n");
        let doc = read(&p, Some("pem")).unwrap();
        assert!(matches!(doc.body, Body::None), "{:?}", doc.body);
        assert!(doc.meta.iter().any(|m| m.k == "holds" && m.v == "2 lines of text"), "{:?}", doc.meta);
        assert!(doc.notes[0].contains("not shown"), "{:?}", doc.notes);
        assert!(!serde_json::to_string(&doc).unwrap().contains("hunter2"));
    }
}
