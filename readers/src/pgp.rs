//! OpenPGP by its packets (RFC 4880, RFC 9580 and GnuPG's own): keys
//! with their fingerprints, the people they name, signatures with their
//! subpackets, messages with their recipients; GnuPG's keybox and trust
//! database. Nothing is decrypted or verified, and a secret key's
//! material is never read: the walk stops where it begins.

use crate::seckit::{Found, hex, relative, sha1, sha256};
use view_doc::utc;

/// The most keys (or messages, or armour blocks) one file sends, the
/// most fields one of them holds, and the most packets one walk reads.
const CAP: usize = 64;
const FIELDS: usize = 600;
const PACKETS: usize = 200_000;
/// The most subpackets read from one signature.
const SUBPACKETS: usize = 64;

/// One packet: its tag, the bytes of its body in hand (a stream's first
/// chunk, or less than `len` when the file is cut) and its whole length.
struct Packet<'a> {
    tag: u8,
    body: &'a [u8],
    len: usize,
    /// The length is not said up front (partial chunks, or "to the end").
    stream: bool,
}

/// The first packet of `b` and what follows it. A new-format header
/// counts its length in one, two or five bytes, or in chunks of a power
/// of two; an old one in the two low bits of its first byte.
fn packet(b: &[u8]) -> Option<(Packet<'_>, &[u8])> {
    let first = *b.first().filter(|f| **f & 0x80 != 0)?;
    let at = |i: usize| b.get(i).map(|x| *x as usize);
    let be = |i: usize, n: usize| b.get(i..i + n).map(|s| s.iter().fold(0usize, |a, x| a << 8 | *x as usize));
    let whole = |tag: u8, head: usize, len: usize| {
        let end = head.saturating_add(len).min(b.len());
        Some((Packet { tag, body: b.get(head..end)?, len, stream: false }, &b[end..]))
    };
    if first & 0x40 == 0 {
        let tag = (first >> 2) & 15;
        return match first & 3 {
            0 => whole(tag, 2, at(1)?),
            1 => whole(tag, 3, be(1, 2)?),
            2 => whole(tag, 5, be(1, 4)?),
            _ => Some((Packet { tag, body: &b[1..], len: b.len() - 1, stream: true }, &[])),
        };
    }
    let tag = first & 0x3f;
    match at(1)? {
        n @ 0..=191 => whole(tag, 2, n),
        n @ 192..=223 => whole(tag, 3, ((n - 192) << 8) + at(2)? + 192),
        255 => whole(tag, 6, be(2, 4)?),
        n => {
            // Partial lengths: chunks of 2^n, the last one with a real
            // length. The first chunk is the body in hand.
            let chunk = 1usize << (n & 0x1f);
            let body = &b[2..(2 + chunk).min(b.len())];
            let (mut pos, mut len) = (2 + chunk, chunk);
            for _ in 0..b.len() {
                let (head, n, last) = match at(pos) {
                    None => break,
                    Some(n @ 0..=191) => (1, n, true),
                    Some(n @ 192..=223) => (2, ((n - 192) << 8) + at(pos + 1).unwrap_or(0) + 192, true),
                    Some(255) => (5, be(pos + 1, 4).unwrap_or(0), true),
                    Some(n) => (1, 1usize << (n & 0x1f), false),
                };
                len = len.saturating_add(n);
                pos = pos.saturating_add(head).saturating_add(n);
                if last {
                    break;
                }
            }
            Some((Packet { tag, body, len, stream: true }, b.get(pos..).unwrap_or(&[])))
        }
    }
}

fn be16(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?)))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// A fingerprint or key id as GnuPG prints it.
fn upper(b: &[u8]) -> String {
    hex(b, "").to_uppercase()
}

fn pk_name(alg: u8) -> String {
    match alg {
        1 => "RSA".into(),
        2 => "RSA (encrypt only)".into(),
        3 => "RSA (sign only)".into(),
        16 | 20 => "ElGamal".into(),
        17 => "DSA".into(),
        18 => "ECDH".into(),
        19 => "ECDSA".into(),
        22 => "EdDSA".into(),
        25 => "X25519".into(),
        26 => "X448".into(),
        27 => "Ed25519".into(),
        28 => "Ed448".into(),
        n => format!("algorithm {n}"),
    }
}

fn hash_name(alg: u8) -> String {
    match alg {
        1 => "MD5".into(),
        2 => "SHA-1".into(),
        3 => "RIPEMD-160".into(),
        8 => "SHA-256".into(),
        9 => "SHA-384".into(),
        10 => "SHA-512".into(),
        11 => "SHA-224".into(),
        12 => "SHA3-256".into(),
        14 => "SHA3-512".into(),
        n => format!("hash {n}"),
    }
}

fn cipher_name(alg: u8) -> String {
    match alg {
        0 => "no encryption".into(),
        1 => "IDEA".into(),
        2 => "3DES".into(),
        3 => "CAST5".into(),
        4 => "Blowfish".into(),
        7 => "AES-128".into(),
        8 => "AES-192".into(),
        9 => "AES-256".into(),
        10 => "Twofish".into(),
        11 => "Camellia-128".into(),
        12 => "Camellia-192".into(),
        13 => "Camellia-256".into(),
        n => format!("cipher {n}"),
    }
}

fn aead_name(alg: u8) -> String {
    match alg {
        1 => "EAX".into(),
        2 => "OCB".into(),
        3 => "GCM".into(),
        n => format!("AEAD {n}"),
    }
}

fn compression_name(alg: u8) -> String {
    match alg {
        0 => "uncompressed".into(),
        1 => "ZIP".into(),
        2 => "ZLIB".into(),
        3 => "BZip2".into(),
        n => format!("compression {n}"),
    }
}

/// The curve an OID names.
fn curve(oid: &[u8]) -> String {
    match oid {
        [0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7] => "NIST P-256".into(),
        [0x2b, 0x81, 4, 0, 0x22] => "NIST P-384".into(),
        [0x2b, 0x81, 4, 0, 0x23] => "NIST P-521".into(),
        [0x2b, 0x81, 4, 0, 0x0a] => "secp256k1".into(),
        [0x2b, 0x24, 3, 3, 2, 8, 1, 1, 7] => "brainpoolP256r1".into(),
        [0x2b, 0x24, 3, 3, 2, 8, 1, 1, 11] => "brainpoolP384r1".into(),
        [0x2b, 0x24, 3, 3, 2, 8, 1, 1, 13] => "brainpoolP512r1".into(),
        [0x2b, 6, 1, 4, 1, 0xda, 0x47, 0x0f, 1] | [0x2b, 0x65, 0x70] => "Ed25519".into(),
        [0x2b, 6, 1, 4, 1, 0x97, 0x55, 1, 5, 1] | [0x2b, 0x65, 0x6e] => "Curve25519".into(),
        [0x2b, 0x65, 0x71] => "Ed448".into(),
        [0x2b, 0x65, 0x6f] => "X448".into(),
        other => format!("curve {}", hex(other, "")),
    }
}

/// Past one multiprecision integer at `at`: its bit count, where the
/// next thing starts.
fn mpi(m: &[u8], at: usize) -> Option<(usize, usize)> {
    let bits = be16(m, at)?;
    let next = at + 2 + bits.div_ceil(8);
    (next <= m.len()).then_some((bits, next))
}

/// A key's public material `m`, by its algorithm: what to call it
/// (`RSA 3072-bit`, `EdDSA Ed25519`) and how long it is — `None` when the
/// packet is cut before its end.
fn material(alg: u8, m: &[u8]) -> (String, Option<usize>) {
    let name = pk_name(alg);
    let mpis = |n: usize| (0..n).try_fold(0, |at, _| mpi(m, at).map(|(_, next)| next));
    // An MPI's size is said before its bytes: enough for a name.
    let sized = |n: usize| (be16(m, 0).map_or(name.clone(), |bits| format!("{name} {bits}-bit")), mpis(n));
    let oid = || {
        let len = usize::from(*m.first().filter(|l| !matches!(**l, 0 | 0xff))?);
        Some((curve(m.get(1..1 + len)?), 1 + len))
    };
    match alg {
        1..=3 => sized(2),
        16 | 20 => sized(3),
        17 => sized(4),
        19 | 22 => match oid() {
            Some((curve, at)) => (format!("{name} {curve}"), mpi(m, at).map(|(_, next)| next)),
            None => (name, None),
        },
        18 => match oid() {
            Some((curve, at)) => {
                // After the point: the KDF's parameters, their length first.
                let end = mpi(m, at)
                    .and_then(|(_, next)| Some(next + 1 + usize::from(*m.get(next)?)))
                    .filter(|end| *end <= m.len());
                (format!("{name} {curve}"), end)
            }
            None => (name, None),
        },
        25 | 27 => (name, (m.len() >= 32).then_some(32)),
        26 => (name, (m.len() >= 56).then_some(56)),
        28 => (name, (m.len() >= 57).then_some(57)),
        _ => (name, None),
    }
}

/// A key packet's public part.
struct Key {
    version: u8,
    created: u32,
    /// `RSA 3072-bit`, `EdDSA Ed25519`.
    what: String,
    /// Where the public part ends in the body, when it is whole.
    end: Option<usize>,
    /// Empty when the version has none this reader computes.
    fingerprint: Vec<u8>,
    id: Vec<u8>,
}

/// The key in a key packet's body. Version 4 names itself by the SHA-1
/// of its public part behind `0x99` and a two-byte length — its key id
/// that digest's last eight bytes; versions 5 and 6 by a SHA-256 behind
/// `0x9A`/`0x9B` and a four-byte length, the id its first eight.
fn key(body: &[u8]) -> Option<Key> {
    let version = *body.first()?;
    let created = be32(body, 1)?;
    let (alg_at, at) = match version {
        2 | 3 => (7, 8),
        4 => (5, 6),
        5 | 6 => (5, 10),
        _ => return None,
    };
    let alg = *body.get(alg_at)?;
    let (what, len) = material(alg, body.get(at..).unwrap_or(&[]));
    let end = len.map(|n| at + n);
    let public = end.and_then(|e| body.get(..e));
    let (fingerprint, id) = match (version, public) {
        (4, Some(p)) => {
            let f = sha1(&[&[0x99][..], &(p.len() as u16).to_be_bytes(), p].concat());
            (f.to_vec(), f[12..].to_vec())
        }
        (5 | 6, Some(p)) => {
            let f = sha256(&[&[0x95 + version][..], &(p.len() as u32).to_be_bytes(), p].concat());
            (f.to_vec(), f[..8].to_vec())
        }
        // Version 3: the id is the modulus's low 64 bits.
        (_, Some(p)) => {
            let n_end = mpi(p, at).map_or(p.len(), |(_, next)| next);
            (Vec::new(), p.get(n_end.saturating_sub(8)..n_end).unwrap_or(&[]).to_vec())
        }
        _ => (Vec::new(), Vec::new()),
    };
    Some(Key { version, created, what, end, fingerprint, id })
}

/// A string-to-key specifier in words, and its length.
fn s2k(b: &[u8]) -> Option<(String, usize)> {
    let hash = || b.get(1).map(|h| hash_name(*h));
    match *b.first()? {
        0 => Some((format!("simple S2K ({}, no salt)", hash()?), 2)),
        1 => Some((format!("salted S2K ({})", hash()?), 10)),
        3 => {
            let c = u32::from(*b.get(10)?);
            let count = (16 + (c & 15)) << ((c >> 4) + 6);
            Some((format!("iterated and salted S2K ({}, {count} bytes hashed)", hash()?), 11))
        }
        4 => {
            let (t, p, m) = (*b.get(17)?, *b.get(18)?, *b.get(19)?);
            let memory = 1u64.checked_shl(u32::from(m)).map_or("?".into(), |k| crate::util::size(k * 1024));
            Some((format!("Argon2 ({t} passes, {p} lanes, {memory})"), 20))
        }
        // GnuPG's own: a stub without the secret, or one kept on a card.
        101 if b.get(2..5) == Some(b"GNU") => match *b.get(5)? {
            1 => Some(("no secret material: a stub of the key (gnu-dummy)".into(), 6)),
            2 => {
                let n = usize::from(*b.get(6)?).min(16);
                let serial = b.get(7..7 + n)?;
                Some((format!("on a smartcard (serial {})", upper(serial)), 7 + n))
            }
            n => Some((format!("GnuPG extension {n}"), 6)),
        },
        n => Some((format!("S2K {n}"), 1)),
    }
}

/// How a secret key's material is locked, from the bytes after its
/// public part: the usage byte, the cipher and the S2K — never past them.
fn protection(version: u8, b: &[u8]) -> String {
    let Some(&usage) = b.first() else { return "not said: the packet is cut".into() };
    if usage == 0 {
        return "none: the secret material is not encrypted".into();
    }
    if version == 5 {
        return "a passphrase".into();
    }
    if !matches!(usage, 253..=255) {
        return format!("a passphrase ({}, a bare MD5 of the passphrase as the key)", cipher_name(usage));
    }
    // Version 6 counts its parameters, then its S2K specifier.
    let mut at = 1 + usize::from(version == 6);
    let Some(&cipher) = b.get(at) else { return "a passphrase".into() };
    at += 1;
    let mut parts = vec![cipher_name(cipher)];
    if usage == 253 {
        parts.extend(b.get(at).map(|a| aead_name(*a)));
        at += 1;
    }
    at += usize::from(version == 6);
    let spec = b.get(at..).and_then(s2k).map(|s| s.0);
    if let Some(spec) = &spec
        && (spec.starts_with("no secret") || spec.starts_with("on a smartcard"))
    {
        return spec.clone();
    }
    parts.extend(spec);
    parts.push(match usage {
        253 => "authenticated".into(),
        254 => "SHA-1 check".into(),
        _ => "checksum".into(),
    });
    format!("a passphrase ({})", parts.join(", "))
}

fn sig_type(t: u8) -> String {
    match t {
        0x00 => "signature of a binary document".into(),
        0x01 => "signature of a text document".into(),
        0x02 => "standalone signature".into(),
        0x10 => "generic certification".into(),
        0x11 => "persona certification".into(),
        0x12 => "casual certification".into(),
        0x13 => "positive certification".into(),
        0x18 => "subkey binding".into(),
        0x19 => "primary key binding".into(),
        0x1f => "direct key signature".into(),
        0x20 => "key revocation".into(),
        0x28 => "subkey revocation".into(),
        0x30 => "certification revocation".into(),
        0x40 => "timestamp".into(),
        0x50 => "third-party confirmation".into(),
        n => format!("signature type 0x{n:02x}"),
    }
}

/// The bits of `b` that are set, by their names (`names[i]` is bit `i`).
fn flags(b: &[u8], names: &[&str]) -> String {
    let set: Vec<&str> = names
        .iter()
        .enumerate()
        .filter(|(i, n)| !n.is_empty() && b.get(i / 8).is_some_and(|x| x >> (i % 8) & 1 == 1))
        .map(|(_, n)| *n)
        .collect();
    if set.is_empty() { "none".into() } else { set.join(", ") }
}

fn list(b: &[u8], name: fn(u8) -> String) -> String {
    b.iter().take(16).map(|x| name(*x)).collect::<Vec<_>>().join(", ")
}

/// What a signature says of itself.
#[derive(Default)]
struct Sig {
    kind: u8,
    /// `positive certification · SHA-512 with RSA · by key 0123… · made …`.
    line: String,
    /// Its subpackets worth a line, in the packet's order.
    subs: Vec<(String, String)>,
    created: Option<u32>,
    /// Seconds after the key was made that it expires.
    key_expires: Option<u32>,
    issuer: Vec<u8>,
}

/// One area of subpackets: a length (one, two or five bytes), a type
/// whose top bit says "critical", the data.
fn subpackets(mut b: &[u8], sig: &mut Sig) {
    for _ in 0..SUBPACKETS {
        let Some(&first) = b.first() else { break };
        let (head, len): (usize, usize) = match first {
            0..=191 => (1, usize::from(first)),
            192..=254 => match b.get(1) {
                Some(second) => (2, ((usize::from(first) - 192) << 8) + usize::from(*second) + 192),
                None => break,
            },
            255 => match be32(b, 1) {
                Some(n) => (5, n as usize),
                None => break,
            },
        };
        let Some(sub) = b.get(head..head.saturating_add(len)).filter(|s| !s.is_empty()) else { break };
        b = &b[head + len..];
        let d = &sub[1..];
        let text = || String::from_utf8_lossy(d).into_owned();
        let mut add = |k: &str, v: String| sig.subs.push((k.to_string(), v));
        match sub[0] & 0x7f {
            2 => sig.created = be32(d, 0),
            3 => {
                // Seconds after the signature was made.
                if let (Some(n), Some(made)) = (be32(d, 0).filter(|n| *n > 0), sig.created) {
                    add("signature expires", utc(i64::from(made) + i64::from(n)));
                }
            }
            4 if d == [0] => add("exportable", "no: a local signature".into()),
            5 if d.len() == 2 => add("trust", format!("level {}, amount {}", d[0], d[1])),
            7 if d == [0] => add("revocable", "no".into()),
            9 => sig.key_expires = be32(d, 0).filter(|n| *n > 0),
            11 => add("preferred ciphers", list(d, cipher_name)),
            16 if sig.issuer.is_empty() => sig.issuer = d.to_vec(),
            20 => {
                // Flags, the name's length, the value's, then both.
                if let (Some(n), Some(v)) = (be16(d, 4), be16(d, 6))
                    && let (Some(name), Some(value)) = (d.get(8..8 + n), d.get(8 + n..8 + n + v))
                {
                    let value = if d[0] & 0x80 != 0 {
                        String::from_utf8_lossy(value).into_owned()
                    } else {
                        crate::util::counted(v, "byte", "bytes")
                    };
                    add("notation", format!("{} = {value}", String::from_utf8_lossy(name)));
                }
            }
            21 => add("preferred hashes", list(d, hash_name)),
            22 => add("preferred compression", list(d, compression_name)),
            23 => add(
                "key server preferences",
                if d.first().is_some_and(|x| x & 0x80 != 0) { "no-modify" } else { "none" }.into(),
            ),
            24 => add("preferred key server", text()),
            25 if d != [0] => add("primary user id", "yes".into()),
            26 => add("policy", text()),
            27 => add(
                "key flags",
                flags(
                    d,
                    &[
                        "certify",
                        "sign",
                        "encrypt communications",
                        "encrypt storage",
                        "split key",
                        "authenticate",
                        "",
                        "shared key",
                    ],
                ),
            ),
            28 => add("signer's user id", text()),
            29 => {
                let code = match d.first() {
                    Some(0) => "no reason given".into(),
                    Some(1) => "the key is superseded".into(),
                    Some(2) => "the key is compromised".into(),
                    Some(3) => "the key is retired".into(),
                    Some(32) => "the user id is no longer valid".into(),
                    Some(n) => format!("reason {n}"),
                    None => continue,
                };
                let said = String::from_utf8_lossy(&d[1..]);
                add("revocation reason", if said.trim().is_empty() { code } else { format!("{code}: {said}") });
            }
            30 => add(
                "features",
                flags(d, &["integrity-protected data (MDC)", "AEAD (OCB)", "version 5 keys", "SEIPD version 2"]),
            ),
            32 => {
                // A signature made by the subkey itself, binding it back.
                if let Some(inner) = signature(d) {
                    add("embedded signature", inner.line);
                }
            }
            33 if d.len() > 1 => {
                add("issuer fingerprint", upper(&d[1..]));
                // The id of a version 4 fingerprint is its end, of a later one its start.
                sig.issuer =
                    if d[0] == 4 { d[d.len().saturating_sub(8)..].to_vec() } else { d[1..d.len().min(9)].to_vec() };
            }
            34 => add("preferred AEAD", list(d, aead_name)),
            35 if d.len() > 1 => add("intended recipient", upper(&d[1..])),
            _ => {}
        }
    }
}

/// A signature packet's body: its type, its algorithms, who made it and
/// when — its subpackets read, its numbers left alone.
fn signature(b: &[u8]) -> Option<Sig> {
    let version = *b.first()?;
    let mut sig = Sig::default();
    let (pk, hash) = match version {
        2 | 3 => {
            // A hashed length (5), the type, the time, the key id.
            sig.kind = *b.get(2)?;
            sig.created = be32(b, 3);
            sig.issuer = b.get(7..15)?.to_vec();
            (*b.get(15)?, *b.get(16)?)
        }
        4..=6 => {
            sig.kind = *b.get(1)?;
            // Two areas, each behind its length: two bytes, four in version 6.
            let wide: usize = if version == 6 { 4 } else { 2 };
            let len = |at: usize| if wide == 4 { be32(b, at).map(|n| n as usize) } else { be16(b, at) };
            let hashed = len(4)?;
            let unhashed_at = (4 + wide).saturating_add(hashed);
            subpackets(b.get(4 + wide..unhashed_at).unwrap_or(&[]), &mut sig);
            let unhashed = len(unhashed_at).unwrap_or(0);
            let from = unhashed_at.saturating_add(wide);
            subpackets(b.get(from..from.saturating_add(unhashed)).unwrap_or(&[]), &mut sig);
            (*b.get(2)?, *b.get(3)?)
        }
        _ => return None,
    };
    let mut parts = vec![sig_type(sig.kind), format!("{} with {}", hash_name(hash), pk_name(pk))];
    if !sig.issuer.is_empty() {
        parts.push(format!("by key {}", upper(&sig.issuer)));
    }
    parts.extend(sig.created.map(|t| format!("made {}", utc(i64::from(t)))));
    if version != 4 {
        parts.push(format!("version {version}"));
    }
    sig.line = parts.join(" · ");
    Some(sig)
}

/// A session key encrypted to a public key: whose, by which algorithm.
fn recipient(b: &[u8]) -> Option<String> {
    let (id, alg) = match *b.first()? {
        3 => (b.get(1..9)?, *b.get(9)?),
        6 => {
            // The key's version and fingerprint behind their length.
            let n = usize::from(*b.get(1)?);
            (b.get(2..2 + n)?.get(1..).unwrap_or(&[]), *b.get(2 + n)?)
        }
        _ => return None,
    };
    let who = if id.iter().all(|x| *x == 0) { "hidden recipient".into() } else { format!("key {}", upper(id)) };
    Some(format!("{who} · {}", pk_name(alg)))
}

/// A session key locked by a passphrase: the cipher and the S2K.
fn passphrase(b: &[u8]) -> Option<String> {
    let (cipher, aead, spec) = match *b.first()? {
        4 => (*b.get(1)?, None, b.get(2..)?),
        5 => (*b.get(1)?, b.get(2), b.get(3..)?),
        6 => (*b.get(2)?, b.get(3), b.get(5..)?),
        _ => return None,
    };
    let mut parts = vec![cipher_name(cipher)];
    parts.extend(aead.map(|a| aead_name(*a)));
    parts.extend(s2k(spec).map(|s| s.0));
    Some(parts.join(" · "))
}

/// One packet outside a key: its line for a message's tree.
fn message_part(p: &Packet) -> Option<(&'static str, String)> {
    let b = p.body;
    let size = if p.stream {
        format!("at least {}", crate::util::size(p.len as u64))
    } else {
        crate::util::size(p.len as u64)
    };
    Some(match p.tag {
        1 => ("recipient", recipient(b)?),
        3 => ("passphrase", passphrase(b)?),
        4 => {
            let (kind, hash, pk) = (*b.get(1)?, *b.get(2)?, *b.get(3)?);
            let by = b.get(4..12).map(|id| format!(" · by key {}", upper(id))).unwrap_or_default();
            ("one-pass signature", format!("{} · {} with {}{by}", sig_type(kind), hash_name(hash), pk_name(pk)))
        }
        8 => ("compressed data", format!("{} · {size}", compression_name(*b.first()?))),
        9 => ("encrypted data", format!("no integrity protection · {size}")),
        18 => match *b.first()? {
            2 => {
                let (cipher, aead) = (*b.get(1)?, *b.get(2)?);
                ("encrypted data", format!("{} with {} (version 2) · {size}", cipher_name(cipher), aead_name(aead)))
            }
            v => ("encrypted data", format!("integrity protected (MDC, version {v}) · {size}")),
        },
        20 => {
            let (cipher, aead) = (*b.get(1)?, *b.get(2)?);
            ("encrypted data", format!("{} with {} (GnuPG AEAD) · {size}", cipher_name(cipher), aead_name(aead)))
        }
        10 => ("marker", "an old PGP's greeting".into()),
        11 => {
            let form = match *b.first()? {
                b'b' => "binary",
                b't' => "text",
                b'u' => "UTF-8 text",
                _ => "data",
            };
            let n = usize::from(*b.get(1)?);
            let name = String::from_utf8_lossy(b.get(2..2 + n)?).into_owned();
            let date = be32(b, 2 + n)
                .filter(|t| *t > 0)
                .map(|t| format!(" · dated {}", utc(i64::from(t))))
                .unwrap_or_default();
            let data = crate::util::size(p.len.saturating_sub(6 + n) as u64);
            let name = if name.is_empty() || name == "_CONSOLE" { String::new() } else { format!(" · named {name}") };
            ("literal data", format!("{form}{name}{date} · {data}"))
        }
        _ => return None,
    })
}

/// What a packet of tag `tag` is called in the count.
fn packet_name(tag: u8) -> &'static str {
    match tag {
        1 | 3 => "session key",
        2 => "signature",
        4 => "one-pass signature",
        5 => "secret key",
        6 => "public key",
        7 => "secret subkey",
        14 => "public subkey",
        8 => "compressed data",
        9 | 18 | 20 => "encrypted data",
        10 => "marker",
        11 => "literal data",
        12 => "trust",
        13 => "user",
        17 => "user attribute",
        19 => "integrity check",
        21 => "padding",
        _ => "other",
    }
}

/// One thing being told: a key with what hangs on it, or a message.
struct Block {
    found: Found,
    counts: Vec<(&'static str, usize)>,
    /// The primary key, when this is one.
    key: Option<Key>,
    /// The key the next binding signature speaks of, and how deep its
    /// signatures sit.
    current: Option<(u32, Vec<u8>)>,
    depth: u8,
    /// The newest self-signature's word on when the primary key expires.
    expiry: Option<(u32, u32)>,
    recipients: usize,
    passphrases: usize,
    more: usize,
}

impl Block {
    fn new() -> Self {
        Self {
            found: Found::default(),
            counts: Vec::new(),
            key: None,
            current: None,
            depth: 0,
            expiry: None,
            recipients: 0,
            passphrases: 0,
            more: 0,
        }
    }

    fn add(&mut self, depth: u8, k: &str, v: String) {
        if self.found.fields.len() < FIELDS {
            self.found.fields.push((depth, k.to_string(), v));
        } else {
            self.more += 1;
        }
    }

    /// The block closed: its kind and title settled, its counts said.
    fn finish(mut self, now: i64) -> Option<Found> {
        let (first, _) = *self.counts.first()?;
        if let Some(key) = &self.key {
            if let Some((_, after)) = self.expiry {
                let at = i64::from(key.created) + i64::from(after);
                self.found.fields.push((0, "expires".into(), format!("{} ({})", utc(at), relative(now, at))));
                if at < now {
                    self.found.notes.push(format!("expired {}", relative(now, at)));
                }
            }
        } else {
            let signed = self.counts.iter().any(|c| matches!(c.0, "signature" | "one-pass signature"));
            self.found.kind = if first == "signature" { "PGP signature" } else { "PGP message" }.into();
            self.found.title = match (self.recipients, self.passphrases) {
                _ if first == "signature" => self
                    .found
                    .fields
                    .first()
                    .map(|f| f.2.split(" · ").next().unwrap_or("").to_string())
                    .unwrap_or_default(),
                (0, 0) if signed => "signed, not encrypted".into(),
                (0, 0) if self.counts.iter().any(|c| c.0 == "encrypted data") => "encrypted".into(),
                (0, 0) => first.to_string(),
                (0, _) => "encrypted with a passphrase".into(),
                (n, 0) => format!("encrypted for {}", crate::util::counted(n, "recipient", "recipients")),
                (n, _) => {
                    format!("encrypted for {} and a passphrase", crate::util::counted(n, "recipient", "recipients"))
                }
            };
            if self.counts.iter().any(|c| c.0 == "encrypted data") {
                self.found.notes.push("encrypted: what it holds is not read".into());
            }
        }
        if self.more > 0 {
            self.found.notes.push(format!("{} more lines are not listed", self.more));
        }
        let holds = self
            .counts
            .iter()
            .map(|(k, n)| if *n == 1 { (*k).to_string() } else { format!("{n} {k}s") })
            .collect::<Vec<_>>()
            .join(", ");
        Some(self.found.field("packets", holds))
    }
}

/// An OpenPGP packet stream as what it holds: one thing per key — its
/// fingerprint, its users, its subkeys, each with its signatures under
/// it — or one per message. The first [`CAP`] are told.
pub(crate) fn stream(mut b: &[u8], now: i64) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    let mut block = Block::new();
    let mut keys = 0usize;
    for _ in 0..PACKETS {
        let Some((p, rest)) = packet(b) else { break };
        b = rest;
        // A primary key opens a new block.
        if matches!(p.tag, 5 | 6) {
            keys += 1;
            if out.len() < CAP {
                out.extend(std::mem::replace(&mut block, Block::new()).finish(now));
            }
        }
        if out.len() >= CAP {
            continue;
        }
        let name = packet_name(p.tag);
        match block.counts.iter_mut().find(|(k, _)| *k == name) {
            Some((_, n)) => *n += 1,
            None => block.counts.push((name, 1)),
        }
        match p.tag {
            5 | 6 | 7 | 14 => {
                let Some(k) = key(p.body) else {
                    block.add(0, name, "a version this reader does not know".into());
                    continue;
                };
                block.add(0, name, format!("{} · made {}", k.what, utc(i64::from(k.created))));
                if !k.fingerprint.is_empty() {
                    block.add(1, "fingerprint", upper(&k.fingerprint));
                }
                if !k.id.is_empty() {
                    block.add(1, "key id", upper(&k.id));
                }
                if k.version != 4 {
                    block.add(1, "version", k.version.to_string());
                }
                if matches!(p.tag, 5 | 7) {
                    let lock =
                        k.end.map_or("not said: the packet is cut".into(), |e| protection(k.version, &p.body[e..]));
                    block.add(1, "protection", lock);
                    block.add(1, "secret material", crate::seckit::WITHHELD.into());
                }
                block.current = Some((k.created, k.id.clone()));
                if matches!(p.tag, 5 | 6) {
                    block.found.kind = if p.tag == 5 { "PGP secret key" } else { "PGP public key" }.into();
                    block.found.title = k.what.clone();
                    block.depth = 0;
                    block.key = Some(k);
                } else {
                    block.depth = 1;
                }
            }
            13 => {
                block.add(0, "user", String::from_utf8_lossy(&p.body[..p.body.len().min(1024)]).into_owned());
                block.depth = 1;
                block.current = block.key.as_ref().map(|k| (k.created, k.id.clone()));
            }
            17 => {
                // An image: a 16-byte header behind the subpacket's own.
                let kind_at = match p.body.first() {
                    Some(0..=191) => 1,
                    Some(192..=254) => 2,
                    _ => 5,
                };
                let what = match p.body.get(kind_at) {
                    Some(1) => format!("a picture · {}", crate::util::size(p.len as u64)),
                    _ => crate::util::size(p.len as u64),
                };
                block.add(0, "user attribute", what);
                block.depth = 1;
                block.current = block.key.as_ref().map(|k| (k.created, k.id.clone()));
            }
            2 => {
                let Some(sig) = signature(p.body) else {
                    block.add(block.depth, "signature", "a version this reader does not know".into());
                    continue;
                };
                let depth = if block.key.is_some() { block.depth } else { 0 };
                block.add(depth, "signature", sig.line.clone());
                for (k, v) in &sig.subs {
                    block.add(depth + 1, k, v.clone());
                }
                let Some(key) = &block.key else { continue };
                let own = sig.issuer == key.id;
                if let (Some(after), Some((made, _))) = (sig.key_expires, &block.current) {
                    let at = i64::from(*made) + i64::from(after);
                    block.add(depth + 1, "key expires", format!("{} ({})", utc(at), relative(now, at)));
                    // The primary key's own newest word on itself stands.
                    let newest = block.expiry.is_none_or(|(t, _)| sig.created.unwrap_or(0) >= t);
                    if own && block.depth < 2 && matches!(sig.kind, 0x10..=0x13 | 0x1f) && newest {
                        block.expiry = Some((sig.created.unwrap_or(0), after));
                    }
                }
                match sig.kind {
                    0x20 => block.found.notes.push("revoked: the key carries its revocation".into()),
                    0x28 => block.found.notes.push("a subkey is revoked".into()),
                    0x30 if own => block.found.notes.push("a user id's certification is revoked".into()),
                    _ => {}
                }
            }
            1 | 3 | 4 | 8..=11 | 18 | 20 => {
                if p.tag == 1 {
                    block.recipients += 1;
                } else if p.tag == 3 {
                    block.passphrases += 1;
                }
                if let Some((k, v)) = message_part(&p) {
                    block.add(0, k, v);
                }
            }
            _ => {}
        }
    }
    if out.len() < CAP {
        out.extend(block.finish(now));
    }
    if keys > CAP
        && let Some(first) = out.first_mut()
    {
        first.notes.push(format!("the first {CAP} of {keys} keys are listed"));
    }
    out
}

/// The first thing an OpenPGP packet stream holds (see [`stream`]).
#[cfg(test)]
fn pgp(b: &[u8]) -> Option<Found> {
    stream(b, crate::seckit::now()).into_iter().next()
}

/// Whether `head` opens an OpenPGP packet stream: a first packet of a
/// kind that opens one, whose version and algorithm bytes are real, and
/// behind it the file's end or another packet — never one byte's word.
pub(crate) fn looks_like(head: &[u8]) -> bool {
    let Some((p, rest)) = packet(head) else { return false };
    let b = p.body;
    let known_pk = |a: u8| matches!(a, 1..=3 | 16..=20 | 22 | 25..=28);
    let known_hash = |h: u8| matches!(h, 1..=3 | 8..=12 | 14);
    let known_cipher = |c: u8| matches!(c, 1..=4 | 7..=13);
    let real = match (p.tag, b) {
        (5 | 6, [3, _, _, _, _, _, _, alg, ..]) => known_pk(*alg),
        (5 | 6, [4, _, _, _, _, alg, ..]) => known_pk(*alg),
        (5 | 6, [5 | 6, _, _, _, _, alg, _, _, _, _, ..]) => known_pk(*alg),
        (2, [3, 5, ..]) => b.get(15).is_some_and(|a| known_pk(*a)) && b.get(16).is_some_and(|h| known_hash(*h)),
        (2, [4..=6, _, alg, hash, ..]) => known_pk(*alg) && known_hash(*hash),
        (1, [3, ..]) => b.get(9).is_some_and(|a| known_pk(*a)) && p.len > 12,
        (1, [6, n, ..]) => b.get(2 + usize::from(*n)).is_some_and(|a| known_pk(*a)),
        (3, [4, cipher, spec, hash, ..]) => known_cipher(*cipher) && matches!(spec, 0 | 1 | 3) && known_hash(*hash),
        (3, [5, cipher, 1..=3, ..]) | (3, [6, _, cipher, 1..=3, ..]) => known_cipher(*cipher),
        (4, [3, _, hash, alg, ..]) => known_hash(*hash) && known_pk(*alg) && p.len == 13,
        (8, [1..=3, ..]) => p.len > 2,
        (10, b"PGP") => true,
        (11, [b'b' | b't' | b'u', n, ..]) => b.len() >= 6 + usize::from(*n),
        (18, [1]) | (18, [1, _, ..]) => p.len > 20,
        (18, [2, cipher, 1..=3, ..]) | (20, [1, cipher, 1..=3, ..]) => known_cipher(*cipher),
        _ => false,
    };
    // A packet whose length is said ends where the next begins: a
    // packet again, or nothing (unless the head is only the file's start).
    let whole = p.stream
        || b.len() < p.len
        || rest.is_empty()
        || packet(rest).is_some_and(|(n, _)| packet_name(n.tag) != "other");
    real && whole
}

/// The checksum an armour block ends with: a CRC-24 of its bytes.
fn crc24(data: &[u8]) -> u32 {
    let mut crc = 0xb7_04ce_u32;
    for byte in data {
        crc ^= u32::from(*byte) << 16;
        for _ in 0..8 {
            crc <<= 1;
            if crc & 0x100_0000 != 0 {
                crc ^= 0x186_4cfb;
            }
        }
    }
    crc & 0xff_ffff
}

/// Every `-----BEGIN PGP …-----` block of `text`: its packets told, and
/// of its armour the kind, the headers and whether its checksum holds.
/// A cleartext-signed message says its hash and how long its text is.
pub(crate) fn armored(text: &str, now: i64) -> Vec<Found> {
    enum At {
        Outside,
        /// A signed message's headers, then its text: the hash, the length.
        SignedHead(String),
        SignedText(String, usize),
        Head,
        Body,
    }
    let mut out: Vec<Found> = Vec::new();
    let mut at = At::Outside;
    let (mut label, mut headers, mut payload, mut crc) =
        (String::new(), Vec::<String>::new(), String::new(), None::<String>);
    let mut signed: Option<(String, usize)> = None;
    for line in text.lines().map(str::trim_end) {
        if out.len() >= CAP {
            break;
        }
        let begin = line.strip_prefix("-----BEGIN PGP ").and_then(|l| l.strip_suffix("-----"));
        at = match at {
            At::Outside => match begin {
                Some("SIGNED MESSAGE") => At::SignedHead(String::new()),
                Some(l) => {
                    (label, headers, payload, crc) = (l.to_string(), Vec::new(), String::new(), None);
                    At::Head
                }
                None => At::Outside,
            },
            At::SignedHead(hash) => match line.strip_prefix("Hash:") {
                Some(h) => At::SignedHead(h.trim().to_string()),
                None if line.is_empty() => At::SignedText(hash, 0),
                None => At::SignedHead(hash),
            },
            At::SignedText(hash, len) => match begin {
                Some(l) => {
                    signed = Some((hash, len.saturating_sub(1)));
                    (label, headers, payload, crc) = (l.to_string(), Vec::new(), String::new(), None);
                    At::Head
                }
                // A line that starts with a dash is escaped by `- `.
                None => At::SignedText(hash, len + line.strip_prefix("- ").unwrap_or(line).len() + 1),
            },
            At::Head if line.is_empty() => At::Body,
            At::Head if line.contains(": ") => {
                if headers.len() < 16 {
                    headers.push(line.to_string());
                }
                At::Head
            }
            // No blank line: the data starts at once.
            At::Head | At::Body => {
                if line.starts_with("-----END PGP ") {
                    let mut found = match crate::util::unbase64(&payload) {
                        Some(raw) => {
                            let sum = match crc.as_deref().and_then(crate::util::unbase64) {
                                Some(c) if c.len() == 3 && crc24(&raw).to_be_bytes()[1..] == c[..] => "checksum holds",
                                Some(_) => "CHECKSUM FAILS",
                                None => "no checksum",
                            };
                            let mut found = stream(&raw, now);
                            if found.is_empty() {
                                found.push(
                                    Found::new("PGP block", label.to_lowercase())
                                        .field("problem", "no OpenPGP packet is in it"),
                                );
                            }
                            if sum == "CHECKSUM FAILS" {
                                found[0]
                                    .notes
                                    .push("the armour's checksum does not match its data: the block is damaged".into());
                            }
                            let first = std::mem::take(&mut found[0]);
                            found[0] = first.field("armour", format!("{} · {sum}", label.to_lowercase()));
                            found
                        }
                        None => vec![
                            Found::new("PGP block", label.to_lowercase())
                                .field("problem", "its base64 does not decode"),
                        ],
                    };
                    for h in &headers {
                        let (k, v) = h.split_once(": ").unwrap_or((h, ""));
                        let first = std::mem::take(&mut found[0]);
                        found[0] = first.sub(k.to_lowercase(), v);
                    }
                    if let Some((hash, len)) = signed.take() {
                        let first = std::mem::take(&mut found[0]);
                        let hash = if hash.is_empty() { "MD5".to_string() } else { hash };
                        found[0] = first
                            .field(
                                "signed text",
                                format!("{} in the clear above the signature", crate::util::size(len as u64)),
                            )
                            .sub("hash", hash);
                        found[0].kind = "PGP signed message".into();
                    }
                    out.extend(found);
                    At::Outside
                } else {
                    match line.strip_prefix('=').filter(|c| c.len() == 4) {
                        Some(c) => crc = Some(c.to_string()),
                        None => payload.push_str(line.trim()),
                    }
                    At::Body
                }
            }
        };
    }
    out.truncate(CAP);
    out
}

/// A GnuPG keybox (`pubring.kbx`): blobs behind a four-byte length — the
/// header, then one per OpenPGP key (its packets at an offset the blob
/// names) or X.509 certificate.
pub(crate) fn keybox(b: &[u8], now: i64) -> Option<Vec<Found>> {
    if b.get(8..12) != Some(b"KBXf") {
        return None;
    }
    let (mut pgp, mut x509, mut other, mut keys) = (0usize, 0usize, 0usize, Vec::new());
    let mut pos = be32(b, 0)? as usize;
    for _ in 0..PACKETS {
        let Some(len) = be32(b, pos).map(|n| n as usize).filter(|n| *n >= 16) else { break };
        let blob = &b[pos..pos.saturating_add(len).min(b.len())];
        pos = pos.saturating_add(len);
        let inner = be32(blob, 8)
            .zip(be32(blob, 12))
            .and_then(|(at, n)| blob.get(at as usize..(at as usize).checked_add(n as usize)?));
        match blob.get(4) {
            Some(2) => {
                pgp += 1;
                if keys.len() < CAP {
                    keys.extend(inner.map(|k| stream(k, now)).unwrap_or_default().into_iter().take(1));
                }
            }
            Some(3) => {
                x509 += 1;
                if keys.len() < CAP {
                    keys.extend(inner.and_then(|c| crate::cert::der(c, now)));
                }
            }
            _ => other += 1,
        }
    }
    let mut holds = vec![crate::util::counted(pgp, "OpenPGP key", "OpenPGP keys")];
    if x509 > 0 {
        holds.push(crate::util::counted(x509, "X.509 certificate", "X.509 certificates"));
    }
    let date = |at: usize| be32(b, at).filter(|t| *t > 0).map(|t| utc(i64::from(t)));
    let mut head =
        Found::new("keybox", holds.join(", ")).field("version", b.get(5).map_or(String::new(), u8::to_string));
    if let Some(t) = date(16) {
        head = head.field("created", t);
    }
    if let Some(t) = date(20) {
        head = head.field("last maintained", t);
    }
    if other > 0 {
        head = head.field("empty blobs", other.to_string());
    }
    if pgp + x509 > keys.len() {
        head = head.note(format!("the first {} of {} keys are listed", keys.len(), pgp + x509));
    }
    Some(std::iter::once(head).chain(keys).collect())
}

/// GnuPG's trust database (`trustdb.gpg`): 40-byte records, the first
/// its version record. Its settings and how many keys it rates — which
/// key is trusted how far stays in the file.
pub(crate) fn trustdb(b: &[u8]) -> Option<Found> {
    if b.get(..4) != Some(b"\x01gpg") || b.len() < 40 {
        return None;
    }
    let model = match b[8] {
        0 => "classic",
        1 => "PGP",
        2 => "external",
        3 => "always",
        4 => "direct",
        5 => "auto",
        6 => "TOFU",
        7 => "TOFU and PGP",
        _ => "unknown",
    };
    let count = |kind: u8| b.as_chunks::<40>().0.iter().filter(|r| r[0] == kind).count();
    let mut found =
        Found::new("GnuPG trust database", format!("{} rated", crate::util::counted(count(12), "key", "keys")))
            .field("version", b[4].to_string())
            .field("trust model", model)
            .field("marginals needed", b[5].to_string())
            .field("completes needed", b[6].to_string())
            .field("certification depth", b[7].to_string());
    for (k, at) in [("created", 12), ("next check", 16)] {
        if let Some(t) = be32(b, at).filter(|t| *t > 0) {
            found = found.field(k, utc(i64::from(t)));
        }
    }
    Some(
        found
            .field("trust records", count(12).to_string())
            .field("validity records", count(13).to_string())
            .field("records", (b.len() / 40).to_string())
            .note("which key is trusted how far is not shown: `gpg --export-ownertrust` lists it"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-01-01, in seconds.
    const NOW: i64 = 1_767_225_600;

    /// A new-format packet.
    fn pkt(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![0xc0 | tag];
        match body.len() {
            n @ 0..=191 => out.push(n as u8),
            n => out.extend([((n - 192) >> 8) as u8 + 192, (n - 192) as u8]),
        }
        out.extend_from_slice(body);
        out
    }

    /// A version 4 Ed25519 (EdDSA) public key body made at second 1000:
    /// the point is 0x40 then 32 bytes of `fill`.
    fn ed_key(fill: u8) -> Vec<u8> {
        let mut b = vec![4, 0, 0, 3, 0xe8, 22, 9, 0x2b, 6, 1, 4, 1, 0xda, 0x47, 0x0f, 1, 1, 7, 0x40];
        b.extend([fill; 32]);
        b
    }

    /// A version 4 signature of `kind` by key id `issuer`, made at 2000,
    /// with `hashed` extra subpackets.
    fn sig(kind: u8, issuer: &[u8], hashed: &[u8]) -> Vec<u8> {
        let hashed = [&[5, 2, 0, 0, 7, 0xd0][..], hashed].concat();
        let unhashed = [&[9, 16][..], issuer].concat();
        let mut b = vec![4, kind, 22, 10];
        b.extend((hashed.len() as u16).to_be_bytes());
        b.extend(&hashed);
        b.extend((unhashed.len() as u16).to_be_bytes());
        b.extend(&unhashed);
        b.extend([0xab, 0xcd, 0, 0]);
        b
    }

    fn id_of(key: &[u8]) -> Vec<u8> {
        super::key(key).unwrap().id
    }

    #[test]
    fn a_key_says_its_fingerprint_its_users_and_its_signatures() {
        let (primary, sub) = (ed_key(1), ed_key(2));
        let id = id_of(&primary);
        // Flags certify+sign; expires 86400 s after it was made: 1970.
        let own = sig(0x13, &id, &[2, 27, 3, 5, 9, 0, 1, 0x51, 0x80, 2, 25, 1]);
        let ring = [
            pkt(6, &primary),
            pkt(13, b"Ada <ada@example.org>"),
            pkt(2, &own),
            pkt(14, &sub),
            pkt(2, &sig(0x18, &id, &[2, 27, 12])),
        ]
        .concat();
        let found = stream(&ring, NOW);
        assert_eq!(found.len(), 1);
        let f = &found[0];
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("PGP public key", "EdDSA Ed25519"));
        assert_eq!(f.get("user"), "Ada <ada@example.org>");
        assert_eq!(f.get("public key"), "EdDSA Ed25519 · made 1970-01-01 00:16:40 UTC");
        // The fingerprint is the SHA-1 of 0x99, the length, the body.
        let digest = sha1(&[&[0x99, 0, primary.len() as u8][..], &primary].concat());
        assert_eq!(f.get("fingerprint"), upper(&digest));
        assert_eq!(f.get("key id"), upper(&digest[12..]));
        assert!(
            f.get("signature").starts_with("positive certification · SHA-512 with EdDSA · by key "),
            "{}",
            f.get("signature")
        );
        assert_eq!(f.get("key flags"), "certify, sign");
        assert_eq!(f.get("primary user id"), "yes");
        assert!(f.get("key expires").starts_with("1970-01-02 00:16:40 UTC"), "{}", f.get("key expires"));
        assert!(f.notes.iter().any(|n| n.starts_with("expired ")), "{:?}", f.notes);
        // The subkey's binding sits under the subkey, its flags under that.
        let at = f.fields.iter().position(|x| x.1 == "public subkey").unwrap();
        let depths: Vec<(u8, &str)> = f.fields[at..].iter().map(|x| (x.0, x.1.as_str())).collect();
        assert_eq!(
            depths[..5],
            [(0, "public subkey"), (1, "fingerprint"), (1, "key id"), (1, "signature"), (2, "key flags")]
        );
        assert_eq!(f.fields[at + 4].2, "encrypt communications, encrypt storage");
        assert_eq!(f.get("packets"), "public key, user, 2 signatures, public subkey");
        // Two keys are two things; a revocation is said.
        let two = [ring.clone(), pkt(6, &sub), pkt(2, &sig(0x20, &id_of(&sub), &[2, 29, 2]))].concat();
        let found = stream(&two, NOW);
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].get("revocation reason"), "the key is compromised");
        assert!(found[1].notes.iter().any(|n| n.contains("revoked")));
    }

    /// A secret key says how it is locked; its material is never read.
    #[test]
    fn a_secret_key_withholds_its_material() {
        let secret = [0x5a; 40];
        // Usage 254, AES-256, iterated S2K (SHA-256, salt, count byte 0xff), IV, the bytes.
        let locked = [&ed_key(1)[..], &[254, 9, 3, 8], &[7; 8], &[0xff], &[9; 16], &secret].concat();
        let open = [&ed_key(1)[..], &[0], &secret].concat();
        let stub = [&ed_key(1)[..], &[255, 0, 101, 0], b"GNU", &[1]].concat();
        let words = |body: &[u8]| {
            let f = pgp(&pkt(5, body)).unwrap();
            assert_eq!((f.kind.as_str(), f.get("secret material")), ("PGP secret key", "withheld"));
            let all = format!("{f:?}");
            assert!(!all.contains(&hex(&secret[..8], "")) && !all.contains("5a5a") && !all.contains("WlpaWl"), "{all}");
            f.get("protection").to_string()
        };
        assert_eq!(
            words(&locked),
            "a passphrase (AES-256, iterated and salted S2K (SHA-256, 65011712 bytes hashed), SHA-1 check)"
        );
        assert_eq!(words(&open), "none: the secret material is not encrypted");
        assert_eq!(words(&stub), "no secret material: a stub of the key (gnu-dummy)");
    }

    #[test]
    fn a_message_names_its_recipients_and_what_wraps_it() {
        let pkesk = [&[3][..], &[0x11; 8], &[18], &[0; 30]].concat();
        let hidden = [&[3][..], &[0; 8], &[1], &[0; 30]].concat();
        let skesk = [&[4, 9, 3, 8][..], &[1; 8], &[96]].concat();
        let msg = [pkt(1, &pkesk), pkt(1, &hidden), pkt(3, &skesk), pkt(18, &[&[1][..], &[7; 40]].concat())].concat();
        assert!(looks_like(&msg));
        let f = pgp(&msg).unwrap();
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("PGP message", "encrypted for 2 recipients and a passphrase"));
        assert_eq!(f.get("recipient"), "key 1111111111111111 · ECDH");
        assert!(f.fields.iter().any(|x| x.2 == "hidden recipient · RSA"));
        assert_eq!(f.get("passphrase"), "AES-256 · iterated and salted S2K (SHA-256, 65536 bytes hashed)");
        assert_eq!(f.get("encrypted data"), "integrity protected (MDC, version 1) · 41 B");
        // A literal packet says its name and size, not its bytes; a
        // partial length is walked chunk by chunk.
        let lit = [&[b'b', 5][..], b"a.txt", &[0, 0, 0, 0], b"hello"].concat();
        let f = pgp(&pkt(11, &lit)).unwrap();
        assert_eq!(f.get("literal data"), "binary · named a.txt · 5 B");
        let mut partial = vec![0xcb, 0xe4];
        partial.extend([b'b', 0, 0, 0, 0, 0]);
        partial.extend([b'x'; 10]);
        partial.extend([3, b'e', b'n', b'd']);
        let f = pgp(&partial).unwrap();
        assert_eq!(f.get("literal data"), "binary · 13 B");
        // A detached signature is named by what it signs.
        let f = pgp(&pkt(2, &sig(0, &[0x22; 8], &[]))).unwrap();
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("PGP signature", "signature of a binary document"));
        assert!(f.get("signature").contains("by key 2222222222222222 · made 1970-01-01 00:33:20 UTC"));
    }

    #[test]
    fn armour_is_checked_and_a_signed_message_says_its_text() {
        let raw = pkt(2, &sig(1, &[0x22; 8], &[]));
        let b64 = crate::util::data_url("", &raw);
        let b64 = b64.rsplit(',').next().unwrap();
        let sum = crate::util::data_url("", &crc24(&raw).to_be_bytes()[1..]);
        let sum = sum.rsplit(',').next().unwrap();
        let text = format!(
            "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA512\n\nhello\n- -dashed\n-----BEGIN PGP SIGNATURE-----\nVersion: Test 1\n\n{b64}\n={sum}\n-----END PGP SIGNATURE-----\n"
        );
        let found = armored(&text, NOW);
        assert_eq!(found.len(), 1);
        let f = &found[0];
        assert_eq!((f.kind.as_str(), f.get("armour")), ("PGP signed message", "signature · checksum holds"));
        assert_eq!((f.get("version"), f.get("hash")), ("Test 1", "SHA512"));
        assert_eq!(f.get("signed text"), "13 B in the clear above the signature");
        // A wrong checksum is said.
        let bad = armored(&text.replace(&format!("={sum}"), "=AAAA"), NOW);
        assert!(bad[0].get("armour").ends_with("CHECKSUM FAILS") && bad[0].notes[0].contains("damaged"));
        assert_eq!(crc24(b"123456789"), 0x21cf02);
    }

    #[test]
    fn a_keybox_and_a_trust_database_say_what_they_hold() {
        let key = pkt(6, &ed_key(1));
        let mut blob = vec![0; 32];
        blob[4] = 2;
        blob[8..12].copy_from_slice(&32u32.to_be_bytes());
        blob[12..16].copy_from_slice(&(key.len() as u32).to_be_bytes());
        blob.extend(&key);
        let len = blob.len() as u32;
        blob[..4].copy_from_slice(&len.to_be_bytes());
        let mut head = vec![0, 0, 0, 32, 1, 1, 0, 2];
        head.extend(b"KBXf");
        head.extend([0; 4]);
        head.extend(1_700_000_000u32.to_be_bytes());
        head.extend([0; 12]);
        let found = keybox(&[head.clone(), blob.clone(), blob].concat(), NOW).unwrap();
        assert_eq!((found[0].kind.as_str(), found[0].title.as_str()), ("keybox", "2 OpenPGP keys"));
        assert_eq!(found[0].get("created"), "2023-11-14 22:13:20 UTC");
        assert_eq!((found.len(), found[1].title.as_str()), (3, "EdDSA Ed25519"));
        let mut db = vec![0u8; 120];
        db[..9].copy_from_slice(&[1, b'g', b'p', b'g', 3, 3, 1, 5, 1]);
        db[40] = 10;
        db[80] = 12;
        db[82..102].copy_from_slice(&[0xee; 20]);
        let f = trustdb(&db).unwrap();
        assert_eq!((f.title.as_str(), f.get("trust model"), f.get("records")), ("1 key rated", "PGP", "3"));
        assert!(!format!("{f:?}").contains("eeee"), "whose key is rated stays in the file");
    }

    /// Cut anywhere or made of noise: read as far as it goes, no panic,
    /// and noise is no OpenPGP stream.
    #[test]
    fn cut_or_hostile_packets_never_panic() {
        let primary = ed_key(1);
        let id = id_of(&primary);
        let ring = [
            pkt(6, &primary),
            pkt(13, b"Ada"),
            pkt(2, &sig(0x13, &id, &[2, 27, 3, 5, 9, 0, 1, 0x51, 0x80])),
            pkt(5, &[&primary[..], &[254, 9, 3, 8], &[7; 30]].concat()),
        ]
        .concat();
        for end in 0..ring.len() {
            stream(&ring[..end], NOW);
            looks_like(&ring[..end]);
            keybox(&[&[0, 0, 0, 8, 1, 1, 0, 0][..], b"KBXf", &ring[..end]].concat(), NOW);
            trustdb(&[b"\x01gpg", &ring[..end]].concat());
            signature(&ring[end..]);
            for tag in [0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc8, 0xcb, 0xd1, 0xd2, 0x99, 0x88, 0x8b] {
                stream(&[&[tag, 0xff, 0xff, 0xff, 0xff, 0xff][..], &ring[end..]].concat(), NOW);
                stream(&[&[tag, 0xe1][..], &ring[end..]].concat(), NOW);
                stream(&[&[tag][..], &ring[end..]].concat(), NOW);
            }
            armored(&String::from_utf8_lossy(&ring[..end]), NOW);
        }
        assert!(looks_like(&ring) && looks_like(&pkt(6, &primary)));
        for noise in [
            &b"\x85plain words that are no packet"[..],
            &[0xff; 64],
            &[0x99, 0, 3, 4, 0, 0],
            &[0xc6, 2, 9, 9],
            b"\xd0\xcf\x11\xe0",
        ] {
            assert!(!looks_like(noise), "{noise:?}");
        }
        assert!(pgp(b"plain words").is_none());
    }
}
