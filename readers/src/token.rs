//! Tokens and web keys: JWK and JWKS, compact and JSON JWS/JWE tokens,
//! PASETO, Sigstore bundles and DSSE envelopes. Everything is decoded,
//! nothing is verified — and a key's private members are never read past
//! their names.

use crate::seckit::{self, Found, b64url, hex, relative, sha256, unb64};
use crate::util::counted;
use serde_json::{Map, Value};

/// The most keys, signatures, log entries or certificates one file sends.
const CAP: usize = 64;
/// The most lines one JSON value becomes, and how deep they go.
const NODES: usize = 2000;
const DEPTH: u8 = 12;

/// The members of a JWK that are its private part (RFC 7518), `k` being
/// a symmetric key whole.
const PRIVATE: [&str; 8] = ["d", "p", "q", "dp", "dq", "qi", "oth", "k"];

/// The claims that are a time in seconds since 1970.
const TIMES: [&str; 5] = ["exp", "nbf", "iat", "auth_time", "updated_at"];

/// A time claim as a date and how far it is from now.
fn when(now: i64, at: i64) -> String {
    format!("{} ({})", view_doc::utc(at), relative(now, at))
}

/// A JSON value as fields of `f`, `depth` deep under it: an object's
/// members and an array's items each one level deeper, at most
/// [`NODES`] lines in all (`left`). A member whose key `secret` names is
/// replaced by its size, whatever it holds; `now`, when given, reads the
/// time claims as dates.
pub(crate) fn json_fields(
    mut f: Found,
    depth: u8,
    key: &str,
    v: &Value,
    left: &mut usize,
    secret: &dyn Fn(&str) -> bool,
    now: Option<i64>,
) -> Found {
    if *left == 0 {
        return f;
    }
    *left -= 1;
    if secret(key) {
        let size = match v {
            Value::String(s) => s.len(),
            other => other.to_string().len(),
        };
        return f.at(depth, key, seckit::withheld(size));
    }
    match v {
        Value::Object(m) if depth < DEPTH => {
            f = f.at(depth, key, counted(m.len(), "member", "members"));
            for (k, v) in m {
                f = json_fields(f, depth + 1, k, v, left, secret, now);
            }
            f
        }
        Value::Array(a) if depth < DEPTH => {
            f = f.at(depth, key, counted(a.len(), "item", "items"));
            for (i, v) in a.iter().enumerate() {
                f = json_fields(f, depth + 1, &(i + 1).to_string(), v, left, secret, now);
            }
            f
        }
        Value::Object(_) | Value::Array(_) => f.at(depth, key, "…"),
        Value::String(s) => f.at(depth, key, s.clone()),
        Value::Number(n) => match (now, n.as_i64()) {
            (Some(now), Some(at)) if TIMES.contains(&key) => f.at(depth, key, when(now, at)),
            _ => f.at(depth, key, n.to_string()),
        },
        other => f.at(depth, key, other.to_string()),
    }
}

/// An object's members as `f`'s own fields under one `title` line.
fn members(f: Found, title: &str, m: &Map<String, Value>, secret: &dyn Fn(&str) -> bool, now: Option<i64>) -> Found {
    let mut left = NODES;
    json_fields(f, 0, title, &Value::Object(m.clone()), &mut left, secret, now)
}

fn nothing(_: &str) -> bool {
    false
}

/// The kind of JSON document `v` is, when it is one of this module's.
pub(crate) fn json_kind(v: &Value) -> Option<&'static str> {
    let m = v.as_object()?;
    let str_of = |k: &str| m.get(k).and_then(Value::as_str);
    let protected = |m: &Map<String, Value>| m.get("protected").and_then(Value::as_str).is_some_and(is_header);
    if str_of("mediaType").is_some_and(|t| t.starts_with("application/vnd.dev.sigstore.bundle")) {
        Some("sigstore")
    } else if str_of("payloadType").is_some() && str_of("payload").is_some() && m.get("signatures").is_some() {
        Some("dsse")
    } else if str_of("kty").is_some() {
        Some("jwk")
    } else if m.get("keys").and_then(Value::as_array).is_some_and(|a| a.first().is_some_and(|k| k.get("kty").is_some()))
    {
        Some("jwks")
    } else if protected(m) && ["signature", "ciphertext"].iter().any(|k| m.contains_key(*k))
        || str_of("payload").is_some()
            && m.get("signatures")
                .and_then(Value::as_array)
                .is_some_and(|a| a.first().and_then(Value::as_object).is_some_and(protected))
    {
        Some("jwt")
    } else {
        None
    }
}

/// Whether `part` is a JOSE header: base64url of a JSON object with `alg`.
fn is_header(part: &str) -> bool {
    header(part).is_some_and(|h| h.contains_key("alg"))
}

/// A base64url part as the JSON object it holds.
fn header(part: &str) -> Option<Map<String, Value>> {
    match serde_json::from_slice(&unb64(part)?).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Whether `text` is one compact token: base64url parts joined by dots,
/// the first a JOSE header.
pub(crate) fn is_compact(text: &str) -> bool {
    let t = text.trim();
    t.starts_with("eyJ")
        && t.contains('.')
        && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'='))
        && t.split('.').next().is_some_and(is_header)
}

/// `v2.local.…`, `v4.public.…`: a PASETO's version and purpose.
pub(crate) fn is_paseto(text: &str) -> bool {
    let mut parts = text.trim().split('.');
    matches!(parts.next(), Some("v1" | "v2" | "v3" | "v4"))
        && matches!(parts.next(), Some("local" | "public"))
        && parts.next().is_some_and(|p| p.len() >= 16 && unb64(p).is_some())
        && text.trim().bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'='))
}

// ---- JWK ----

/// How many bits a big-endian number has.
fn bits(n: &[u8]) -> usize {
    let at = n.iter().position(|b| *b != 0).unwrap_or(n.len());
    n.get(at).map_or(0, |b| (n.len() - at) * 8 - b.leading_zeros() as usize)
}

/// The RFC 7638 thumbprint of a public key: SHA-256 over its required
/// members alone, in order, with no white space. A symmetric key has
/// none here — its thumbprint would be a digest of the secret.
fn thumbprint(m: &Map<String, Value>) -> Option<String> {
    let required: &[&str] = match m.get("kty")?.as_str()? {
        "RSA" => &["e", "kty", "n"],
        "EC" => &["crv", "kty", "x", "y"],
        "OKP" => &["crv", "kty", "x"],
        _ => return None,
    };
    let pairs: Option<Vec<String>> = required
        .iter()
        .map(|k| {
            Some(format!("{}:{}", serde_json::to_string(k).ok()?, serde_json::to_string(m.get(*k)?.as_str()?).ok()?))
        })
        .collect();
    Some(b64url(&sha256(format!("{{{}}}", pairs?.join(",")).as_bytes())))
}

/// One JSON Web Key: its kind and size, what it is for, its thumbprint
/// and the certificates it carries. Its private members are named as
/// present, never read; members this reader does not know are named only.
fn web_key(m: &Map<String, Value>, now: i64) -> Found {
    let s = |k: &str| m.get(k).and_then(Value::as_str);
    let raw = |k: &str| s(k).and_then(unb64);
    let kty = s("kty").unwrap_or("unknown");
    let private = PRIVATE.iter().any(|k| m.contains_key(*k));
    let title = match kty {
        "RSA" => raw("n").map_or("RSA".into(), |n| format!("RSA {}-bit", bits(&n))),
        "EC" => format!("EC {}", s("crv").unwrap_or("curve not named")),
        "OKP" => s("crv").unwrap_or("OKP").to_string(),
        "oct" => raw("k").map_or("symmetric".into(), |k| format!("symmetric {}-bit", k.len() * 8)),
        other => other.to_string(),
    };
    let kind = match (kty, private) {
        ("oct", _) => "symmetric web key",
        (_, true) => "private web key",
        _ => "public web key",
    };
    let mut f = Found::new(kind, title).field("key type", kty);
    if let Some(e) = raw("e").filter(|e| e.len() <= 8 && kty == "RSA") {
        f = f.field("public exponent", e.iter().fold(0u64, |a, b| a << 8 | u64::from(*b)).to_string());
    }
    let named = [("use", "use"), ("alg", "algorithm"), ("kid", "key id"), ("x5u", "certificate URL")];
    for (k, name) in named {
        if let Some(v) = s(k) {
            let v = match (k, v) {
                ("use", "sig") => "signing",
                ("use", "enc") => "encryption",
                _ => v,
            };
            f = f.field(name, v);
        }
    }
    if let Some(ops) = m.get("key_ops").and_then(Value::as_array) {
        f = f.field("operations", ops.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "));
    }
    if let Some(t) = thumbprint(m) {
        f = f.field("thumbprint", format!("SHA-256 {t}"));
    }
    for (k, name) in [("x5t", "certificate SHA-1"), ("x5t#S256", "certificate SHA-256")] {
        if let Some(d) = raw(k) {
            f = f.field(name, hex(&d, ":"));
        }
    }
    for cert in m.get("x5c").and_then(Value::as_array).into_iter().flatten().take(CAP) {
        f = certificate(f, cert.as_str().and_then(unb64).as_deref(), now);
    }
    if private {
        f = f.field("private part", format!("present: {}", seckit::WITHHELD));
    }
    const KNOWN: [&str; 15] =
        ["kty", "crv", "n", "e", "x", "y", "use", "alg", "kid", "x5u", "key_ops", "x5t", "x5t#S256", "x5c", "ext"];
    let other: Vec<&str> =
        m.keys().map(String::as_str).filter(|k| !KNOWN.contains(k) && !PRIVATE.contains(k)).take(CAP).collect();
    if !other.is_empty() {
        f = f.field("other members", format!("{} (not read)", other.join(", ")));
    }
    f
}

/// A certificate carried inside something else, as one field of `f` with
/// its subject, issuer and last day under it.
fn certificate(f: Found, der: Option<&[u8]>, now: i64) -> Found {
    match der.and_then(|d| crate::cert::der(d, now)) {
        Some(c) => {
            let mut f = f.field("certificate", c.title.clone());
            for k in ["subject", "issuer", "valid from", "valid to", "key", "names", "SHA-256"] {
                if !c.get(k).is_empty() {
                    f = f.sub(k, c.get(k));
                }
            }
            f.notes.extend(c.notes.iter().map(|n| format!("certificate {}: {n}", c.title)));
            f
        }
        None => f.field("certificate", "not read: no X.509 structure in it"),
    }
}

/// A JWK, or every key of a JWKS (the first [`CAP`]).
pub(crate) fn web_keys(v: &Value, now: i64) -> Option<Vec<Found>> {
    let m = v.as_object()?;
    if m.contains_key("kty") {
        return Some(vec![web_key(m, now)]);
    }
    let keys = m.get("keys")?.as_array()?;
    let mut out: Vec<Found> = keys.iter().take(CAP).filter_map(Value::as_object).map(|k| web_key(k, now)).collect();
    if keys.len() > CAP
        && let Some(first) = out.first_mut()
    {
        first.notes.push(format!("the first {CAP} of {} keys are shown", keys.len()));
    }
    (!out.is_empty()).then_some(out)
}

// ---- JWS, JWE ----

/// What a JOSE `alg` is, in words.
fn algorithm(alg: &str) -> String {
    let hash = |a: &str| format!("SHA-{}", &a[2..]);
    match alg {
        "none" => "none: unsigned".into(),
        "EdDSA" => "EdDSA".into(),
        "dir" => "direct use of a shared key".into(),
        a if a.len() == 5 && a.starts_with("HS") => format!("HMAC {}", hash(a)),
        a if a.len() == 5 && a.starts_with("RS") => format!("RSA PKCS#1 v1.5 {}", hash(a)),
        a if a.len() == 5 && a.starts_with("PS") => format!("RSA-PSS {}", hash(a)),
        "ES256" => "ECDSA P-256 SHA-256".into(),
        "ES384" => "ECDSA P-384 SHA-384".into(),
        "ES512" => "ECDSA P-521 SHA-512".into(),
        "ES256K" => "ECDSA secp256k1 SHA-256".into(),
        a => a.to_string(),
    }
}

/// A signed token's header, payload and signature: the claims as a tree
/// with their times as dates, the signature as its algorithm and size.
fn signed(head: &Map<String, Value>, payload: &[u8], signature: usize, now: i64) -> Found {
    let alg = head.get("alg").and_then(Value::as_str).unwrap_or("");
    let claims = match serde_json::from_slice::<Value>(payload) {
        Ok(Value::Object(m)) => Some(m),
        _ => None,
    };
    let claim = |k: &str| claims.as_ref().and_then(|c| c.get(k));
    let title = ["iss", "sub"].iter().find_map(|k| claim(k).and_then(Value::as_str)).unwrap_or(alg);
    let mut f = Found::new("signed token", title);
    f = members(f, "header", head, &nothing, None);
    match &claims {
        Some(c) => f = members(f, "claims", c, &nothing, Some(now)),
        None => f = f.field("payload", format!("{}, not a JSON object", crate::util::size(payload.len() as u64))),
    }
    let (exp, nbf) = (claim("exp").and_then(Value::as_i64), claim("nbf").and_then(Value::as_i64));
    match (exp, nbf) {
        (Some(exp), _) if now > exp => {
            f = f.field("validity", format!("expired {}", relative(now, exp)));
            f.notes.push(format!("expired on {}", view_doc::utc(exp)));
        }
        (_, Some(nbf)) if now < nbf => {
            f = f.field("validity", format!("not valid yet: valid {}", relative(now, nbf)));
            f.notes.push(format!("not valid before {}", view_doc::utc(nbf)));
        }
        (Some(exp), _) => f = f.field("validity", format!("in its dates: expires {}", relative(now, exp))),
        _ => {}
    }
    f = f.field(
        "signature",
        if alg == "none" || signature == 0 {
            "none".to_string()
        } else {
            format!("{} · {} · not verified", algorithm(alg), counted(signature, "byte", "bytes"))
        },
    );
    if alg == "none" || signature == 0 {
        f.notes.push("unsigned: anyone can have written these claims".into());
    } else {
        f.notes.push("the signature is not verified: the claims are what the token says, not what is true".into());
    }
    f
}

/// An encrypted token: its header, and the sizes of what it locks.
fn encrypted(head: &Map<String, Value>, sizes: [usize; 4]) -> Found {
    let s = |k: &str| head.get(k).and_then(Value::as_str).unwrap_or("");
    let title = [s("alg"), s("enc")].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" · ");
    let mut f = members(Found::new("encrypted token", title), "header", head, &nothing, None);
    for (name, n) in ["encrypted key", "initialization vector", "ciphertext", "authentication tag"].iter().zip(sizes) {
        f = f.field(*name, counted(n, "byte", "bytes"));
    }
    f.note("its claims are encrypted: only the header is read")
}

/// A compact JWS (three parts) or JWE (five).
pub(crate) fn compact(text: &str, now: i64) -> Option<Vec<Found>> {
    let parts: Vec<&str> = text.trim().split('.').collect();
    let head = header(parts.first()?)?;
    let len = |i: usize| parts.get(i).and_then(|p| unb64(p)).map_or(0, |b| b.len());
    match parts.len() {
        3 => Some(vec![signed(&head, &unb64(parts[1])?, len(2), now)]),
        5 => Some(vec![encrypted(&head, [len(1), len(2), len(3), len(4)])]),
        _ => None,
    }
}

/// A JWS or JWE in its JSON form: flattened, or with a list of signatures.
pub(crate) fn json_token(v: &Value, now: i64) -> Option<Vec<Found>> {
    let m = v.as_object()?;
    let s = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_str).map(str::to_string);
    let len = |m: &Map<String, Value>, k: &str| s(m, k).and_then(|p| unb64(&p)).map_or(0, |b| b.len());
    if m.contains_key("ciphertext") {
        let head = s(m, "protected").and_then(|p| header(&p))?;
        let key = m.get("recipients").and_then(Value::as_array).and_then(|r| r.first()).and_then(Value::as_object);
        let key = key.map_or_else(|| len(m, "encrypted_key"), |r| len(r, "encrypted_key"));
        return Some(vec![encrypted(&head, [key, len(m, "iv"), len(m, "ciphertext"), len(m, "tag")])]);
    }
    let payload = unb64(&s(m, "payload")?)?;
    let one =
        |sig: &Map<String, Value>| Some(signed(&header(&s(sig, "protected")?)?, &payload, len(sig, "signature"), now));
    let out: Vec<Found> = match m.get("signatures").and_then(Value::as_array) {
        Some(list) => list.iter().take(CAP).filter_map(Value::as_object).filter_map(one).collect(),
        None => one(m).into_iter().collect(),
    };
    (!out.is_empty()).then_some(out)
}

// ---- PASETO ----

/// An ISO 8601 time (`2039-01-01T00:00:00+00:00`, `…Z`) as seconds since 1970.
fn iso(s: &str) -> Option<i64> {
    let n = |at: usize, len: usize| s.get(at..at + len)?.parse::<i64>().ok();
    let (y, m, d, h, min, sec) = (n(0, 4)?, n(5, 2)?, n(8, 2)?, n(11, 2)?, n(14, 2)?, n(17, 2)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let zone = s.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone.as_bytes().first() {
        None | Some(b'Z') => 0,
        Some(sign @ (b'+' | b'-')) => {
            let (zh, zm) = (zone.get(1..3)?.parse::<i64>().ok()?, zone.get(4..6)?.parse::<i64>().ok()?);
            (zh * 3600 + zm * 60) * if *sign == b'-' { -1 } else { 1 }
        }
        _ => return None,
    };
    // Days since 1970-01-01 of a civil date (the era-of-400-years count).
    let y = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + h * 3600 + min * 60 + sec - offset)
}

/// A PASETO: `version.purpose.payload[.footer]`. A public token's claims
/// are read (its signature is the payload's tail); a local token's are
/// encrypted.
pub(crate) fn paseto(text: &str, now: i64) -> Option<Vec<Found>> {
    let parts: Vec<&str> = text.trim().split('.').collect();
    let [version, purpose, payload, ..] = parts[..] else { return None };
    let payload = unb64(payload)?;
    let (scheme, sig) = match (version, purpose) {
        ("v1", "public") => ("RSA-PSS SHA-384", 256),
        ("v2" | "v4", "public") => ("Ed25519", 64),
        ("v3", "public") => ("ECDSA P-384", 96),
        ("v1", "local") => ("AES-256-CTR with HMAC SHA-384", 0),
        ("v2", "local") => ("XChaCha20-Poly1305", 0),
        ("v3", "local") => ("AES-256-CTR with HMAC SHA-384", 0),
        ("v4", "local") => ("XChaCha20 with BLAKE2b", 0),
        _ => return None,
    };
    let mut f = Found::new("token", format!("{version}.{purpose}")).field("version", &version[1..]).field(
        "purpose",
        if purpose == "public" { "public: signed, readable" } else { "local: encrypted under a shared key" },
    );
    if purpose == "public" {
        let message = payload.get(..payload.len().checked_sub(sig)?)?;
        match serde_json::from_slice::<Value>(message) {
            Ok(Value::Object(c)) => {
                f = members(f, "claims", &c, &nothing, None);
                let at = |k: &str| c.get(k).and_then(Value::as_str).and_then(iso);
                match (at("exp"), at("nbf")) {
                    (Some(exp), _) if now > exp => {
                        f = f.field("validity", format!("expired {}", relative(now, exp)));
                        f.notes.push(format!("expired on {}", view_doc::utc(exp)));
                    }
                    (_, Some(nbf)) if now < nbf => {
                        f = f.field("validity", format!("not valid yet: valid {}", relative(now, nbf)));
                    }
                    (Some(exp), _) => f = f.field("validity", format!("in its dates: expires {}", relative(now, exp))),
                    _ => {}
                }
            }
            _ => f = f.field("message", format!("{}, not a JSON object", crate::util::size(message.len() as u64))),
        }
        f = f.field("signature", format!("{scheme} · {sig} bytes · not verified"));
        f.notes.push("the signature is not verified: the claims are what the token says, not what is true".into());
    } else {
        f = f.field("payload", format!("{scheme} · {} · encrypted", counted(payload.len(), "byte", "bytes")));
        f.notes.push("its claims are encrypted: nothing of them is read".into());
    }
    if let Some(footer) = parts.get(3).and_then(|p| unb64(p)).filter(|p| !p.is_empty()) {
        match serde_json::from_slice::<Value>(&footer) {
            Ok(Value::Object(m)) => f = members(f, "footer", &m, &nothing, None),
            _ => match std::str::from_utf8(&footer) {
                Ok(t) if !t.chars().any(char::is_control) => f = f.field("footer", t),
                _ => f = f.field("footer", counted(footer.len(), "byte", "bytes")),
            },
        }
    }
    Some(vec![f])
}

// ---- DSSE, in-toto, Sigstore ----

/// A DSSE envelope: its payload's type, who signed it (key ids and
/// signature sizes), and the payload itself when it is JSON — an in-toto
/// statement's subjects and predicate.
pub(crate) fn dsse(v: &Value) -> Option<Vec<Found>> {
    let m = v.as_object()?;
    let kind = m.get("payloadType")?.as_str()?;
    let payload = m.get("payload").and_then(Value::as_str).and_then(unb64);
    let mut f = Found::new("DSSE envelope", kind)
        .field("payload type", kind)
        .field("payload", payload.as_ref().map_or("not base64".into(), |p| crate::util::size(p.len() as u64)));
    let signatures = m.get("signatures").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    f = f.field("signatures", signatures.len().to_string());
    for s in signatures.iter().take(CAP) {
        let keyid = s.get("keyid").and_then(Value::as_str).filter(|k| !k.is_empty()).unwrap_or("no key id");
        let size = s.get("sig").and_then(Value::as_str).and_then(unb64).map_or(0, |b| b.len());
        f = f.sub(keyid, format!("{} · not verified", counted(size, "byte", "bytes")));
    }
    let mut out = vec![f];
    if let Some(Ok(Value::Object(p))) = payload.map(|p| serde_json::from_slice::<Value>(&p)) {
        let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("");
        let statement = !s("_type").is_empty();
        let mut f = Found::new(if statement { "in-toto statement" } else { "payload" }, s("predicateType"));
        let mut left = NODES;
        for (k, v) in &p {
            f = json_fields(f, 0, k, v, &mut left, &nothing, None);
        }
        out.push(f);
    }
    Some(out)
}

/// A Sigstore bundle: the signing certificate decoded, each transparency
/// log entry with its index and time, the signature or the envelope.
pub(crate) fn sigstore(v: &Value, now: i64) -> Option<Vec<Found>> {
    let m = v.as_object()?;
    let media = m.get("mediaType")?.as_str()?;
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let raw = |v: &Value, k: &str| s(v, k).and_then(|b| unb64(&b));
    // Protobuf's JSON writes a 64-bit number as a string.
    let int = |v: &Value, k: &str| v.get(k).and_then(|n| n.as_i64().or_else(|| n.as_str()?.parse().ok()));
    // `…bundle.v0.3+json`, or the older `…bundle+json;version=0.1`.
    let version = match media.split_once("version=") {
        Some((_, v)) => format!("v{v}"),
        None => media.split_once("bundle.").map_or("", |(_, v)| v.trim_end_matches("+json")).to_string(),
    };
    let mut f = Found::new("Sigstore bundle", version).field("media type", media);
    let material = m.get("verificationMaterial").cloned().unwrap_or(Value::Null);
    let mut certs: Vec<Option<Vec<u8>>> = material.get("certificate").map(|c| raw(c, "rawBytes")).into_iter().collect();
    let chain = material.get("x509CertificateChain").and_then(|c| c.get("certificates")).and_then(Value::as_array);
    certs.extend(chain.into_iter().flatten().take(CAP).map(|c| raw(c, "rawBytes")));
    for cert in &certs {
        f = certificate(f, cert.as_deref(), now);
    }
    if let Some(hint) = material.get("publicKey").and_then(|k| s(k, "hint")) {
        f = f.field("public key hint", hint);
    }
    if let Some(sig) = m.get("messageSignature") {
        let digest = sig.get("messageDigest").cloned().unwrap_or(Value::Null);
        f = f.field("signs", "a message, by its digest");
        f = f.sub("digest algorithm", s(&digest, "algorithm").unwrap_or_default());
        f = f.sub("digest", raw(&digest, "digest").map(|d| hex(&d, "")).unwrap_or_default());
        let size = raw(sig, "signature").map_or(0, |b| b.len());
        f = f.sub("signature", format!("{} · not verified", counted(size, "byte", "bytes")));
    }
    let stamps = material
        .get("timestampVerificationData")
        .and_then(|t| t.get("rfc3161Timestamps"))
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if stamps > 0 {
        f = f.field("RFC 3161 timestamps", stamps.to_string());
    }
    f.notes.push("nothing is verified: not the signature, the certificate or the log's proof".into());
    let mut out = vec![f];
    for entry in material.get("tlogEntries").and_then(Value::as_array).into_iter().flatten().take(CAP) {
        let kind = entry.get("kindVersion").cloned().unwrap_or(Value::Null);
        let index = int(entry, "logIndex").map_or("?".into(), |i| i.to_string());
        let mut e = Found::new("transparency log entry", format!("index {index}")).field("log index", index);
        if let Some(t) = int(entry, "integratedTime").filter(|t| *t > 0) {
            e = e.field("integrated", when(now, t));
        }
        let kinds = [s(&kind, "kind"), s(&kind, "version")].into_iter().flatten().collect::<Vec<_>>().join(" ");
        if !kinds.is_empty() {
            e = e.field("kind", kinds);
        }
        if let Some(id) = entry.get("logId").and_then(|l| raw(l, "keyId")) {
            e = e.field("log id", hex(&id, ""));
        }
        if let Some(proof) = entry.get("inclusionProof") {
            e = e.field("inclusion proof", "present, not checked");
            for (k, name) in [("logIndex", "index in the tree"), ("treeSize", "tree size")] {
                if let Some(n) = int(proof, k) {
                    e = e.sub(name, n.to_string());
                }
            }
            if let Some(root) = raw(proof, "rootHash") {
                e = e.sub("root hash", hex(&root, ""));
            }
        }
        if entry.get("inclusionPromise").is_some_and(|p| !p.is_null()) {
            e = e.field("inclusion promise", "a signed entry timestamp, not checked");
        }
        out.push(e);
    }
    out.extend(m.get("dsseEnvelope").and_then(dsse).unwrap_or_default());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// After every date the fixtures name.
    const NOW: i64 = 1_800_000_000;

    fn part(v: &Value) -> String {
        b64url(v.to_string().as_bytes())
    }

    /// RFC 7638's own example key and its thumbprint.
    #[test]
    fn a_jwk_says_its_size_and_its_rfc_7638_thumbprint() {
        let n = "0vx7agoebGcQSuuPiLJXZptN9nndrQmbXEps2aiAFbWhM78LhWx4cbbfAAtVT86zwu1RK7aPFFxuhDR1L6tSoc_BJECPebWKRXjBZCiFV4n3oknjhMstn64tZ_2W-5JsGY4Hc5n9yBXArwl93lqt7_RN5w6Cf0h4QyQ5v-65YGjQR0_FDW2QvzqY368QQMicAtaSqzs8KJZgnYb9c7d0zgdAZHzu6qMQvRL5hajrn1n91CbOpbISD08qNLyrdkt-bFTWhAI4vMQFh6WeZu0fM4lFd2NcRwr3XPksINHaQ-G_xBniIqbw0Ls1jF44-csFCur-kEgU8awapJzKnqDKgw";
        let key = json!({"kty": "RSA", "n": n, "e": "AQAB", "alg": "RS256", "kid": "2011-04-29", "use": "sig"});
        let f = &web_keys(&key, NOW).unwrap()[0];
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("public web key", "RSA 2048-bit"));
        assert_eq!(f.get("thumbprint"), "SHA-256 NzbLsXh8uDCcd-6MNwXF4W_7noWXFZAfHkxZsRGC9Xs");
        assert_eq!((f.get("public exponent"), f.get("use"), f.get("key id")), ("65537", "signing", "2011-04-29"));
        assert_eq!(json_kind(&key), Some("jwk"));
    }

    /// A private key, a symmetric key and a member nobody knows: named as
    /// present, and none of their bytes anywhere in what is told.
    #[test]
    fn a_private_jwk_withholds_its_private_members() {
        let secret = "c2VjcmV0LXNlY3JldC1zZWNyZXQtc2VjcmV0LXNlY3I";
        let set = json!({"keys": [
            {"kty": "EC", "crv": "P-256", "x": "eHh4", "y": "eXl5", "d": secret, "kid": "a"},
            {"kty": "oct", "k": secret, "alg": "HS256"},
            {"kty": "AKP", "alg": "ML-DSA-44", "pub": "cHVi", "priv": secret},
            {"kty": "RSA", "n": "AQAB", "e": "AQAB", "d": secret, "p": secret, "oth": [{"r": secret}]},
        ]});
        assert_eq!(json_kind(&set), Some("jwks"));
        let keys = web_keys(&set, NOW).unwrap();
        let kinds: Vec<&str> = keys.iter().map(|k| k.kind.as_str()).collect();
        assert_eq!(kinds, ["private web key", "symmetric web key", "public web key", "private web key"]);
        assert_eq!(keys[1].title, "symmetric 256-bit");
        assert!(keys[1].get("thumbprint").is_empty(), "a symmetric key's thumbprint would digest the secret");
        assert_eq!(keys[0].get("private part"), "present: withheld");
        assert!(keys[2].get("other members").contains("priv"));
        let told = format!("{keys:?}");
        assert!(!told.contains(secret) && !told.contains("secret-secret"), "{told}");
    }

    #[test]
    fn a_jwt_is_decoded_and_its_dates_are_weighed() {
        let head = json!({"alg": "HS256", "typ": "JWT"});
        let claims = json!({"iss": "https://example.org", "sub": "ada", "exp": 1_700_000_000, "iat": 1_600_000_000});
        let token = format!("{}.{}.{}", part(&head), part(&claims), b64url(&[7; 32]));
        assert!(is_compact(&token) && !is_compact("eyJ.not.a.token") && !is_compact("plain words"));
        let f = &compact(&token, NOW).unwrap()[0];
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("signed token", "https://example.org"));
        assert_eq!(f.get("exp"), "2023-11-14 22:13:20 UTC (3 years ago)");
        assert!(f.get("validity").starts_with("expired"), "{}", f.get("validity"));
        assert_eq!(f.get("signature"), "HMAC SHA-256 · 32 bytes · not verified");
        assert!(f.notes.iter().any(|n| n.contains("expired on 2023-11-14")), "{:?}", f.notes);
        assert!(f.notes.iter().any(|n| n.contains("not verified")));
        // The signature's bytes are a size, never a value.
        assert!(!format!("{f:?}").contains(&b64url(&[7; 32])));
        // In its dates, and unsigned.
        let claims = json!({"sub": "ada", "exp": NOW + 7200, "nbf": NOW - 5});
        let token = format!("{}.{}.", part(&json!({"alg": "none"})), part(&claims));
        let f = &compact(&token, NOW).unwrap()[0];
        assert_eq!((f.get("validity"), f.get("signature")), ("in its dates: expires in 2 hours", "none"));
        assert!(f.notes.iter().any(|n| n.contains("unsigned")));
        // The same token in its JSON form.
        let flat = json!({"protected": part(&head), "payload": part(&claims), "signature": b64url(&[1; 64])});
        assert_eq!(json_kind(&flat), Some("jwt"));
        assert_eq!(json_token(&flat, NOW).unwrap()[0].get("sub"), "ada");
    }

    #[test]
    fn a_jwe_says_its_header_and_sizes_only() {
        let head = json!({"alg": "RSA-OAEP-256", "enc": "A256GCM", "kid": "k1"});
        let token = format!(
            "{}.{}.{}.{}.{}",
            part(&head),
            b64url(&[1; 256]),
            b64url(&[2; 12]),
            b64url(&[3; 40]),
            b64url(&[4; 16])
        );
        let f = &compact(&token, NOW).unwrap()[0];
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("encrypted token", "RSA-OAEP-256 · A256GCM"));
        assert_eq!((f.get("encrypted key"), f.get("ciphertext"), f.get("kid")), ("256 bytes", "40 bytes", "k1"));
    }

    #[test]
    fn a_paseto_public_token_shows_its_claims_and_a_local_one_does_not() {
        let claims = json!({"sub": "ada", "exp": "2020-01-01T00:00:00+01:00"}).to_string();
        let payload = [claims.as_bytes(), &[9u8; 64]].concat();
        let token = format!("v4.public.{}.{}", b64url(&payload), b64url(br#"{"kid":"k4.pid.x"}"#));
        assert!(is_paseto(&token) && !is_paseto("v9.public.AAAAAAAAAAAAAAAAAAAAAAAA") && !is_paseto("v4.public."));
        let f = &paseto(&token, NOW).unwrap()[0];
        assert_eq!((f.title.as_str(), f.get("sub"), f.get("kid")), ("v4.public", "ada", "k4.pid.x"));
        assert!(f.notes.iter().any(|n| n.contains("expired on 2019-12-31 23:00:00")), "{:?}", f.notes);
        assert_eq!(f.get("signature"), "Ed25519 · 64 bytes · not verified");
        let f = &paseto(&format!("v2.local.{}", b64url(&[5; 80])), NOW).unwrap()[0];
        assert!(f.get("payload").contains("encrypted") && f.get("sub").is_empty());
        assert_eq!(iso("2026-12-04T09:30:00Z"), Some(1_796_376_600));
        assert_eq!(iso("2026-12-04T09:30:00.123-02:00"), Some(1_796_376_600 + 7200));
        assert_eq!(iso("yesterday"), None);
    }

    #[test]
    fn a_dsse_envelope_opens_its_in_toto_statement() {
        let statement = json!({
            "_type": "https://in-toto.io/Statement/v1",
            "subject": [{"name": "app.tar.gz", "digest": {"sha256": "abc123"}}],
            "predicateType": "https://slsa.dev/provenance/v1",
            "predicate": {"buildType": "x"},
        });
        let env = json!({
            "payloadType": "application/vnd.in-toto+json",
            "payload": seckit::b64(statement.to_string().as_bytes()),
            "signatures": [{"keyid": "key-1", "sig": seckit::b64(&[1; 70])}],
        });
        assert_eq!(json_kind(&env), Some("dsse"));
        let out = dsse(&env).unwrap();
        assert_eq!(
            (out[0].title.as_str(), out[0].get("key-1")),
            ("application/vnd.in-toto+json", "70 bytes · not verified")
        );
        assert_eq!(
            (out[1].kind.as_str(), out[1].title.as_str()),
            ("in-toto statement", "https://slsa.dev/provenance/v1")
        );
        assert_eq!((out[1].get("name"), out[1].get("sha256")), ("app.tar.gz", "abc123"));
    }

    #[test]
    fn a_sigstore_bundle_lists_its_log_entries() {
        let bundle = json!({
            "mediaType": "application/vnd.dev.sigstore.bundle.v0.3+json",
            "verificationMaterial": {
                "certificate": {"rawBytes": "AAAA"},
                "tlogEntries": [{
                    "logIndex": "25915956", "logId": {"keyId": "wNI9atQGlz+VWfO6LRygH4QUfY/8W4RFwiT5i5WRgB0="},
                    "kindVersion": {"kind": "hashedrekord", "version": "0.0.1"},
                    "integratedTime": "1712085549",
                    "inclusionProof": {"logIndex": "21752525", "treeSize": "21752526", "rootHash": "AQI="},
                }],
            },
            "messageSignature": {
                "messageDigest": {"algorithm": "SHA2_256", "digest": "AQID"},
                "signature": seckit::b64(&[1; 71]),
            },
        });
        assert_eq!(json_kind(&bundle), Some("sigstore"));
        let out = sigstore(&bundle, NOW).unwrap();
        assert_eq!((out[0].title.as_str(), out[0].get("digest")), ("v0.3", "010203"));
        assert_eq!(out[0].get("certificate"), "not read: no X.509 structure in it");
        assert_eq!(out[0].get("signature"), "71 bytes · not verified");
        let e = &out[1];
        assert_eq!(
            (e.title.as_str(), e.get("kind"), e.get("tree size")),
            ("index 25915956", "hashedrekord 0.0.1", "21752526")
        );
        assert!(e.get("integrated").starts_with("2024-04-02 19:19:09 UTC"), "{}", e.get("integrated"));
        assert!(e.get("log id").starts_with("c0d23d6a"));
    }

    /// A value nested past the depth, wider than the line budget, or cut
    /// anywhere: bounded, never a panic.
    #[test]
    fn hostile_json_and_cut_tokens_are_bounded() {
        let mut deep = json!(1);
        for _ in 0..40 {
            deep = json!({"a": [deep]});
        }
        let mut left = NODES;
        let f = json_fields(Found::default(), 0, "root", &deep, &mut left, &nothing, None);
        assert!(f.fields.iter().all(|x| x.0 <= DEPTH) && f.fields.last().unwrap().2 == "…");
        let wide = Value::Array(vec![json!(1); 5000]);
        let mut left = NODES;
        assert_eq!(json_fields(Found::default(), 0, "root", &wide, &mut left, &nothing, None).fields.len(), NODES);
        let token = format!("{}.{}.{}", part(&json!({"alg": "ES256"})), part(&json!({"sub": "a"})), b64url(&[7; 64]));
        for end in 0..token.len() {
            compact(&token[..end], NOW);
            paseto(&token[..end], NOW);
            is_compact(&token[..end]);
            paseto(&format!("v3.public.{}", &token[..end]), NOW);
        }
        for v in [json!(null), json!([]), json!({"keys": 3}), json!({"mediaType": 1}), json!({"payloadType": "x"})] {
            web_keys(&v, NOW);
            sigstore(&v, NOW);
            dsse(&v);
            json_token(&v, NOW);
            json_kind(&v);
        }
    }
}
