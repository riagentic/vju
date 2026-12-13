//! Encrypted volumes, vaults and files, by their headers: what locks
//! them (cipher, key derivation and its cost), never what is inside. A
//! salt's size is said; a seed, a wrapped key or a digest of one is not
//! shown. Every offset is checked: the bytes may be a cut head of the file.

use crate::seckit::{self, Found, hex};
use crate::token::json_fields;
use crate::util::{counted, size};
use serde_json::Value;

/// The most header fields, slots, blocks or stanzas walked in one file.
const CAP: usize = 64;

const AGE: &[u8] = b"age-encryption.org/v1\n";

fn at<const N: usize>(b: &[u8], off: usize) -> Option<[u8; N]> {
    b.get(off..off.checked_add(N)?)?.try_into().ok()
}
fn le16(b: &[u8], off: usize) -> Option<u16> {
    at(b, off).map(u16::from_le_bytes)
}
fn le32(b: &[u8], off: usize) -> Option<u32> {
    at(b, off).map(u32::from_le_bytes)
}
fn le64(b: &[u8], off: usize) -> Option<u64> {
    at(b, off).map(u64::from_le_bytes)
}
fn be16(b: &[u8], off: usize) -> Option<u16> {
    at(b, off).map(u16::from_be_bytes)
}
fn be32(b: &[u8], off: usize) -> Option<u32> {
    at(b, off).map(u32::from_be_bytes)
}
fn be64(b: &[u8], off: usize) -> Option<u64> {
    at(b, off).map(u64::from_be_bytes)
}

/// The text of a NUL-padded field of `len` bytes at `off`.
fn cstr(b: &[u8], off: usize, len: usize) -> String {
    let field = b.get(off..).unwrap_or(&[]);
    let field = &field[..len.min(field.len())];
    String::from_utf8_lossy(field.split(|c| *c == 0).next().unwrap_or(&[])).trim().to_string()
}

/// The format a binary head is, when its signature is one of this
/// module's (KeePass 2's own is the core detector's, and is known here
/// for a file read under another name).
pub(crate) fn magic(b: &[u8]) -> Option<&'static str> {
    let aes = || {
        // `AES`, a version, a zero; from version 2 a list of extensions
        // that must end.
        matches!(b.get(3), Some(1..=3)) && b.get(4) == Some(&0) && (b[3] == 1 || aes_extensions(b).is_some())
    };
    match b {
        [b'L', b'U', b'K', b'S', 0xba, 0xbe, 0, 1 | 2, ..] => Some("luks"),
        [0x03, 0xd9, 0xa2, 0x9a, 0x65, 0xfb, 0x4b, 0xb5, ..] => Some("kdb"),
        [0x03, 0xd9, 0xa2, 0x9a, 0x67, 0xfb, 0x4b, 0xb5, ..] => Some("kdbx"),
        _ if b.starts_with(b"Salted__") && b.len() >= 16 => Some("opensslenc"),
        _ if b.starts_with(AGE) => Some("age"),
        _ if b.starts_with(b"PWS3") && b.len() >= 72 => Some("psafe3"),
        _ if b.starts_with(b"AES") && aes() => Some("aescrypt"),
        _ => None,
    }
}

// ---- KeePass ----

/// A KeePass 2 database's outer header: its version, cipher, compression
/// and key derivation with its cost. The seeds and the IV are sizes only.
pub(crate) fn kdbx(b: &[u8]) -> Option<Found> {
    let (minor, major) = (le16(b, 8)?, le16(b, 10)?);
    let mut f = Found::new("KeePass database", format!("KDBX {major}.{minor}"))
        .field("format", format!("KDBX {major}.{minor} (KeePass 2)"));
    let mut off = 12usize;
    let mut kdf = false;
    for _ in 0..CAP {
        let Some(id) = b.get(off).copied() else { break };
        let (len, head) =
            if major >= 4 { (le32(b, off + 1).map(|n| n as usize), 5) } else { (le16(b, off + 1).map(usize::from), 3) };
        let Some(v) = len.and_then(|len| b.get(off + head..(off + head).checked_add(len)?)) else {
            f.notes.push("the header is cut short".into());
            break;
        };
        off += head + v.len();
        match id {
            0 => break,
            2 => {
                let name = match hex(v, "").as_str() {
                    "31c1f2e6bf714350be5805216afc5aff" => "AES-256 (CBC)".to_string(),
                    "d6038a2b8b6f4cb5a524339a31dbb59a" => "ChaCha20".to_string(),
                    "ad68f29f576f4bb9a36ad47af965346c" => "Twofish (CBC)".to_string(),
                    other => format!("unknown ({other})"),
                };
                f = f.field("cipher", name);
            }
            3 => f = f.field("compression", if le32(v, 0) == Some(1) { "gzip" } else { "none" }),
            4 => f = f.field("master seed", counted(v.len(), "byte", "bytes")),
            5 => {
                kdf = true;
                f = f.field("key derivation", "AES-KDF").sub("seed", counted(v.len(), "byte", "bytes"));
            }
            6 => {
                let rounds = le64(v, 0).map_or("?".into(), |r| r.to_string());
                f = if kdf {
                    f.sub("rounds", rounds)
                } else {
                    f.field("key derivation", "AES-KDF").sub("rounds", rounds)
                };
                kdf = true;
            }
            7 => f = f.field("cipher IV", counted(v.len(), "byte", "bytes")),
            10 => {
                let name = match le32(v, 0) {
                    Some(0) => "none",
                    Some(1) => "ARC4",
                    Some(2) => "Salsa20",
                    Some(3) => "ChaCha20",
                    _ => "unknown",
                };
                f = f.field("inner stream cipher", name);
            }
            11 => f = variant_kdf(f, v),
            12 => f = f.field("public custom data", size(v.len() as u64)),
            _ => {}
        }
    }
    if major >= 4 {
        f = f.field("inner stream cipher", "named inside the encrypted part");
    }
    Some(f.note("its groups and entries are encrypted under the master key: nothing of them is read"))
}

/// KDBX 4's key derivation parameters, a VariantDictionary: a version,
/// then `type, key length, key, value length, value` until a zero type.
fn variant_kdf(mut f: Found, v: &[u8]) -> Found {
    let mut items: Vec<(String, &[u8])> = Vec::new();
    let mut off = 2usize;
    for _ in 0..CAP {
        if matches!(v.get(off), None | Some(0)) {
            break;
        }
        let Some(klen) = le32(v, off + 1).map(|n| n as usize) else { break };
        let Some(key) = v.get(off + 5..(off + 5).saturating_add(klen)) else { break };
        let voff = off + 5 + klen;
        let Some(vlen) = le32(v, voff).map(|n| n as usize) else { break };
        let Some(value) = v.get(voff + 4..(voff + 4).saturating_add(vlen)) else { break };
        items.push((String::from_utf8_lossy(key).into_owned(), value));
        off = voff + 4 + vlen;
    }
    let get = |k: &str| items.iter().find(|i| i.0 == k).map(|i| i.1);
    let num = |k: &str| get(k).and_then(|v| le64(v, 0).or_else(|| le32(v, 0).map(u64::from)));
    let name = match get("$UUID").map(|u| hex(u, "")).as_deref() {
        Some("c9d9f39a628a4460bf740d08c18a4fea") => "AES-KDF",
        Some("ef636ddf8c29444b91f7a9a403e30a0c") => "Argon2d",
        Some("9e298b1956db4773b23dfc3ec6f0a1e6") => "Argon2id",
        _ => "unknown",
    };
    f = f.field("key derivation", name);
    for (k, label) in [("R", "rounds"), ("I", "iterations"), ("P", "parallelism")] {
        if let Some(n) = num(k) {
            f = f.sub(label, n.to_string());
        }
    }
    if let Some(m) = num("M") {
        f = f.sub("memory", size(m));
    }
    if let Some(v) = num("V") {
        f = f.sub("Argon2 version", format!("{}.{}", v >> 4, v & 15));
    }
    if let Some(s) = get("S") {
        f = f.sub("salt", counted(s.len(), "byte", "bytes"));
    }
    f
}

/// A KeePass 1 database's 124-byte header.
pub(crate) fn kdb(b: &[u8]) -> Option<Found> {
    let (flags, version) = (le32(b, 8)?, le32(b, 12)?);
    let cipher = [(2, "AES-256 (Rijndael)"), (4, "ARC4"), (8, "Twofish")]
        .iter()
        .find(|(bit, _)| flags & bit != 0)
        .map_or("unknown", |(_, n)| n);
    let mut f = Found::new("KeePass database", format!("KDB {}.{}", version >> 16, (version >> 8) & 0xff))
        .field("format", "KDB (KeePass 1)")
        .field("cipher", cipher)
        .field("key hash", if flags & 1 != 0 { "SHA-256" } else { "unknown" });
    if let (Some(groups), Some(entries)) = (le32(b, 48), le32(b, 52)) {
        f = f.field("groups", groups.to_string()).field("entries", entries.to_string());
    }
    if let Some(rounds) = le32(b, 120) {
        f = f.field("key derivation", "AES-KDF").sub("rounds", rounds.to_string());
    }
    Some(f.note("its groups and entries are encrypted under the master key: nothing of them is read"))
}

/// A Password Safe 3 database: `PWS3`, a 32-byte salt, the iterations.
pub(crate) fn psafe3(b: &[u8]) -> Option<Found> {
    let iterations = le32(b, 36)?;
    let whole = b.len() >= 48 && b.get(b.len() - 48..b.len() - 32) == Some(b"PWS3-EOFPWS3-EOF");
    Some(
        Found::new("Password Safe database", "version 3")
            .field("cipher", "Twofish-256 (CBC)")
            .field("key derivation", "stretched SHA-256")
            .sub("iterations", iterations.to_string())
            .sub("salt", "32 bytes")
            .field("end marker", if whole { "present: the file is whole" } else { "not found: the file may be cut" })
            .note("its records are encrypted under the passphrase: nothing of them is read"),
    )
}

// ---- LUKS ----

/// A key in LUKS2's metadata whose value is key material's kin: a salt,
/// a digest of the volume key, a sealed or wrapped blob.
fn luks_secret(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    // `digests` and `hash` are a section and an algorithm's name: said.
    matches!(k.as_str(), "salt" | "digest") || ["blob", "credential", "secret", "pcrlock"].iter().any(|w| k.contains(w))
}

/// A LUKS header: version 1's cipher and eight key slots, or version 2's
/// binary header and its JSON metadata as a tree — salts and digests as
/// their sizes.
pub(crate) fn luks(b: &[u8]) -> Option<Vec<Found>> {
    match be16(b, 6)? {
        1 => {
            let cipher = format!("{}-{}", cstr(b, 8, 32), cstr(b, 40, 32));
            let mut f = Found::new("LUKS volume", format!("LUKS1 · {cipher}"))
                .field("version", "1")
                .field("cipher", cipher)
                .field("hash", cstr(b, 72, 32))
                .field("payload offset", format!("{} sectors", be32(b, 104)?))
                .field("volume key", format!("{} bits", u64::from(be32(b, 108)?) * 8))
                .field("volume key digest", "PBKDF2")
                .sub("iterations", be32(b, 164)?.to_string())
                .field("UUID", cstr(b, 168, 40));
            let slots: Vec<(usize, u32, u32, u32)> = (0..8)
                .filter_map(|i| {
                    let s = 208 + i * 48;
                    (be32(b, s)? == 0x00ac_71f3).then_some((i, be32(b, s + 4)?, be32(b, s + 40)?, be32(b, s + 44)?))
                })
                .collect();
            f = f.field("key slots", format!("{} of 8 in use", slots.len()));
            for (i, iterations, offset, stripes) in slots {
                f = f.sub(
                    format!("slot {i}"),
                    format!("PBKDF2, {iterations} iterations · key material at sector {offset}, {stripes} stripes"),
                );
            }
            Some(vec![f.note("the volume is encrypted: only its header is read")])
        }
        2 => {
            let header = be64(b, 8)?;
            let mut f = Found::new("LUKS volume", "LUKS2").field("version", "2");
            for (k, v) in [("label", cstr(b, 24, 48)), ("subsystem", cstr(b, 208, 48)), ("UUID", cstr(b, 168, 40))] {
                if !v.is_empty() {
                    f = f.field(k, v);
                }
            }
            f = f
                .field("header checksum", cstr(b, 72, 32))
                .field("sequence id", be64(b, 16)?.to_string())
                .field("header size", size(header));
            // The JSON area: from 4096 to the header's end, NUL-padded.
            let area = b.get(4096..).map(|a| &a[..a.len().min(header.saturating_sub(4096) as usize)]).unwrap_or(&[]);
            let json = area.split(|c| *c == 0).next().unwrap_or(&[]);
            let mut out = Vec::new();
            match serde_json::from_slice::<Value>(json) {
                Ok(Value::Object(m)) => {
                    let str_at = |v: &Value, path: &[&str]| {
                        path.iter().try_fold(v, |v, k| v.get(*k)).and_then(Value::as_str).map(str::to_string)
                    };
                    let segment = m.get("segments").and_then(Value::as_object).and_then(|s| s.values().next());
                    if let Some(cipher) = segment.and_then(|s| str_at(s, &["encryption"])) {
                        f.title = format!("LUKS2 · {cipher}");
                        f = f.field("cipher", cipher);
                    }
                    let slots = m.get("keyslots").and_then(Value::as_object);
                    f = f.field("key slots", format!("{} in use", slots.map_or(0, |s| s.len())));
                    for (id, slot) in slots.into_iter().flatten().take(CAP) {
                        let kdf = slot.get("kdf").cloned().unwrap_or(Value::Null);
                        let n = |k: &str| kdf.get(k).and_then(Value::as_u64);
                        let cost = match (n("time"), n("memory"), n("cpus"), n("iterations")) {
                            (Some(t), Some(m), Some(c), _) => {
                                format!(" (time {t}, memory {}, {c} threads)", size(m * 1024))
                            }
                            (.., Some(i)) => format!(" ({i} iterations)"),
                            _ => String::new(),
                        };
                        let key = slot
                            .get("key_size")
                            .and_then(Value::as_u64)
                            .map_or(String::new(), |k| format!(" · {}-bit key", k * 8));
                        let kind = str_at(slot, &["type"]).unwrap_or_default();
                        f = f.sub(
                            format!("slot {id}"),
                            format!("{kind} · {}{cost}{key}", str_at(&kdf, &["type"]).unwrap_or_default()),
                        );
                    }
                    let mut meta = Found::new("LUKS2 metadata", "the header's JSON area");
                    let mut left = 2000;
                    for (k, v) in &m {
                        meta = json_fields(meta, 0, k, v, &mut left, &luks_secret, None);
                    }
                    out.push(meta);
                }
                _ if area.is_empty() => f.notes.push("the file ends before the header's JSON metadata".into()),
                _ => f.notes.push("the header's JSON metadata does not parse".into()),
            }
            out.insert(0, f.note("the volume is encrypted: only its header is read"));
            Some(out)
        }
        _ => None,
    }
}

// ---- encrypted files ----

/// An `openssl enc` file: `Salted__` and eight bytes of salt. The cipher
/// and the key derivation are not recorded in it.
pub(crate) fn openssl_enc(b: &[u8], base64: bool) -> Option<Found> {
    let salt = b.get(8..16)?;
    let payload = b.len() - 16;
    let mut f = Found::new("OpenSSL encrypted file", format!("salted, {}", size(payload as u64)))
        .field("form", if base64 { "base64 (openssl enc -a)" } else { "binary" })
        .field("salt", hex(salt, ""))
        .field("ciphertext", counted(payload, "byte", "bytes"))
        .field("cipher", "unknown: the file does not record it")
        .field("key derivation", "unknown: PBKDF2 or the legacy EVP_BytesToKey, with a digest it does not record");
    if payload > 0 && payload.is_multiple_of(16) {
        f = f.field("shape", "whole 16-byte blocks: fits AES or another 128-bit block cipher in CBC");
    } else if payload > 0 && payload.is_multiple_of(8) {
        f = f.field("shape", "whole 8-byte blocks: fits a 64-bit block cipher in CBC");
    }
    Some(f)
}

/// An AES Crypt file's extensions (from version 2): `length, identifier,
/// NUL, contents` until a zero length. The identifiers with their
/// contents, and where the list ends.
fn aes_extensions(b: &[u8]) -> Option<(Vec<(String, String)>, usize)> {
    let mut out = Vec::new();
    let mut off = 5usize;
    for _ in 0..CAP {
        let len = usize::from(be16(b, off)?);
        off += 2;
        if len == 0 {
            return Some((out, off));
        }
        let ext = b.get(off..off + len)?;
        off += len;
        let mut parts = ext.splitn(2, |c| *c == 0);
        let (id, data) = (parts.next().unwrap_or(&[]), parts.next().unwrap_or(&[]));
        // An empty identifier is the container tools leave for later tags.
        if !id.is_empty() && out.len() < 16 {
            let text = std::str::from_utf8(data).ok().filter(|t| !t.chars().any(char::is_control));
            out.push((
                String::from_utf8_lossy(id).into_owned(),
                text.map_or_else(|| counted(data.len(), "byte", "bytes"), str::to_string),
            ));
        }
    }
    None
}

/// An AES Crypt file: its stream version and what its tags say.
pub(crate) fn aescrypt(b: &[u8]) -> Option<Found> {
    let version = *b.get(3)?;
    let mut f = Found::new("AES Crypt file", format!("stream format {version}"))
        .field("stream format", version.to_string())
        .field("cipher", "AES-256 (CBC)");
    let mut off = 5usize;
    if version >= 2 {
        match aes_extensions(b) {
            Some((tags, end)) => {
                for (id, text) in tags {
                    f = f.field(id, text);
                }
                off = end;
            }
            None => return Some(f.note("its extension list is cut short")),
        }
    }
    f = match version {
        0 => f.field("key derivation", "SHA-256 of the IV and the password, 8192 rounds"),
        1 | 2 => f.field("key derivation", "SHA-256 of the IV and the password, 8192 rounds"),
        _ => match be32(b, off) {
            Some(n) => f.field("key derivation", "PBKDF2 with HMAC SHA-512").sub("iterations", n.to_string()),
            None => f,
        },
    };
    Some(f.note("its contents are encrypted under the password: only the header is read"))
}

// ---- age ----

/// An age file's header: each recipient stanza's kind, and the payload's
/// size. The stanzas' bodies — the wrapped file key — are not shown.
pub(crate) fn age(b: &[u8], armored: bool) -> Option<Found> {
    let head = &b[..b.len().min(1 << 20)];
    let rest = head.strip_prefix(AGE)?;
    let mut recipients: Vec<String> = Vec::new();
    let mut end = None;
    let mut off = AGE.len();
    for line in rest.split(|c| *c == b'\n') {
        if line.starts_with(b"---") {
            end = Some(off + line.len() + 1);
            break;
        }
        if let Some(stanza) = line.strip_prefix(b"-> ")
            && recipients.len() < 4096
        {
            let stanza = String::from_utf8_lossy(stanza);
            let mut args = stanza.split(' ');
            recipients.push(match (args.next().unwrap_or(""), args.next(), args.next()) {
                ("X25519", ..) => "X25519: an age recipient".into(),
                ("scrypt", _, Some(n)) => format!("scrypt: a passphrase, work factor 2^{n}"),
                ("scrypt", ..) => "scrypt: a passphrase".into(),
                (t @ ("ssh-ed25519" | "ssh-rsa"), Some(tag), _) => format!("{t}: an SSH key, tag {tag}"),
                ("piv-p256", ..) => "piv-p256: a YubiKey (age-plugin-yubikey)".into(),
                (other, ..) => format!("{other}: a plugin's or an unknown kind"),
            });
        }
        off += line.len() + 1;
    }
    let passphrase = recipients.len() == 1 && recipients[0].starts_with("scrypt");
    let title = if passphrase { "passphrase".into() } else { counted(recipients.len(), "recipient", "recipients") };
    let mut f = Found::new("age encrypted file", title)
        .field("format", if armored { "age v1, armored" } else { "age v1" })
        .field("recipients", recipients.len().to_string());
    for r in recipients.iter().take(CAP) {
        let (kind, what) = r.split_once(": ").unwrap_or((r, ""));
        f = f.sub(kind, what);
    }
    match end {
        Some(end) => {
            let payload = b.len().saturating_sub(end);
            f = f.field("payload", format!("{} · ChaCha20-Poly1305", counted(payload, "byte", "bytes")));
        }
        None => f.notes.push("the header does not end: the file is cut".into()),
    }
    Some(f.note("its contents are encrypted: only the header's recipient kinds are read"))
}

/// A file of age identities (secret keys, withheld) or of recipients.
pub(crate) fn age_keys(text: &str) -> Option<Found> {
    let lines = || text.lines().map(str::trim).filter(|l| !l.is_empty());
    let secrets: Vec<&str> =
        lines().filter(|l| l.starts_with("AGE-SECRET-KEY-1") || l.starts_with("AGE-PLUGIN-")).collect();
    let comment =
        |key: &str| lines().find_map(|l| l.strip_prefix('#')?.trim().strip_prefix(key).map(|v| v.trim().to_string()));
    if !secrets.is_empty() {
        let mut f = Found::new("age identity file", counted(secrets.len(), "identity", "identities"));
        for (k, name) in [("created:", "created"), ("public key:", "public key")] {
            if let Some(v) = comment(k) {
                f = f.field(name, v);
            }
        }
        for s in secrets.iter().take(CAP) {
            let kind = if s.starts_with("AGE-PLUGIN-") { "plugin identity" } else { "X25519 secret key" };
            f = f.field(kind, seckit::withheld(s.len()));
        }
        return Some(f);
    }
    let recipients: Vec<&str> = lines().filter(|l| !l.starts_with('#')).collect();
    let all =
        !recipients.is_empty() && recipients.iter().all(|l| l.starts_with("age1") && l.len() >= 50 && !l.contains(' '));
    all.then(|| {
        let mut f = Found::new("age recipients file", counted(recipients.len(), "recipient", "recipients"));
        for r in recipients.iter().take(CAP) {
            f = f.field("recipient", *r);
        }
        f
    })
}

// ---- encrypted folders' configs ----

/// Whether `v` is a `gocryptfs.conf`.
pub(crate) fn is_gocryptfs(v: &Value) -> bool {
    ["Creator", "EncryptedKey", "ScryptObject"].iter().all(|k| v.get(*k).is_some())
}

/// A `gocryptfs.conf`: who made it, the scrypt cost, the feature flags.
/// The wrapped master key and the salt are sizes.
pub(crate) fn gocryptfs(v: &Value) -> Option<Found> {
    let s = |k: &str| v.get(k).and_then(Value::as_str);
    let scrypt = v.get("ScryptObject")?;
    let n = |k: &str| scrypt.get(k).and_then(Value::as_u64);
    let raw = |v: Option<&str>| v.and_then(seckit::unb64).map_or(0, |b| b.len());
    let mut f = Found::new("gocryptfs config", s("Creator").unwrap_or("")).field("creator", s("Creator").unwrap_or(""));
    if let Some(version) = v.get("Version").and_then(Value::as_u64) {
        f = f.field("on-disk version", version.to_string());
    }
    let flags: Vec<&str> = v
        .get("FeatureFlags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(CAP)
        .collect();
    f = f.field("feature flags", flags.join(", "));
    f = f.field("key derivation", "scrypt");
    if let Some(cost) = n("N") {
        f = f.sub(
            "N",
            if cost.is_power_of_two() { format!("{cost} (2^{})", cost.trailing_zeros()) } else { cost.to_string() },
        );
    }
    for k in ["R", "P", "KeyLen"] {
        if let Some(x) = n(k) {
            f = f.sub(k, x.to_string());
        }
    }
    f = f.sub("salt", counted(raw(scrypt.get("Salt").and_then(Value::as_str)), "byte", "bytes"));
    f = f.field("master key", format!("wrapped under the password: {}", seckit::withheld(raw(s("EncryptedKey")))));
    Some(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A KDBX header field: `id`, its length (`wide`: four bytes), `v`.
    fn field(id: u8, v: &[u8], wide: bool) -> Vec<u8> {
        let len = if wide { (v.len() as u32).to_le_bytes().to_vec() } else { (v.len() as u16).to_le_bytes().to_vec() };
        [&[id][..], &len, v].concat()
    }

    fn variant(kind: u8, key: &str, v: &[u8]) -> Vec<u8> {
        [&[kind][..], &(key.len() as u32).to_le_bytes(), key.as_bytes(), &(v.len() as u32).to_le_bytes(), v].concat()
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect()
    }

    const SEED: [u8; 32] = [0xA7; 32];

    fn kdbx4() -> Vec<u8> {
        let kdf = [
            &[0, 1][..],
            &variant(0x42, "$UUID", &unhex("9e298b1956db4773b23dfc3ec6f0a1e6")),
            &variant(0x05, "I", &12u64.to_le_bytes()),
            &variant(0x05, "M", &(64u64 << 20).to_le_bytes()),
            &variant(0x04, "P", &4u32.to_le_bytes()),
            &variant(0x42, "S", &SEED),
            &variant(0x04, "V", &0x13u32.to_le_bytes()),
            &[0],
        ]
        .concat();
        [
            &unhex("03d9a29a67fb4bb5")[..],
            &[1, 0, 4, 0],
            &field(2, &unhex("d6038a2b8b6f4cb5a524339a31dbb59a"), true),
            &field(3, &1u32.to_le_bytes(), true),
            &field(4, &SEED, true),
            &field(7, &[0xA7; 12], true),
            &field(11, &kdf, true),
            &field(0, b"\r\n\r\n", true),
            &[0xA7; 64],
        ]
        .concat()
    }

    #[test]
    fn a_kdbx_says_its_cipher_and_its_key_derivation() {
        let f = kdbx(&kdbx4()).unwrap();
        assert_eq!((f.title.as_str(), f.get("cipher"), f.get("compression")), ("KDBX 4.1", "ChaCha20", "gzip"));
        assert_eq!((f.get("key derivation"), f.get("iterations"), f.get("memory")), ("Argon2id", "12", "64.0 MB"));
        assert_eq!((f.get("parallelism"), f.get("Argon2 version"), f.get("salt")), ("4", "1.3", "32 bytes"));
        assert_eq!(f.get("master seed"), "32 bytes");
        assert!(!format!("{f:?}").contains("a7a7"), "a seed is a size, never its bytes");
        // Version 3: two-byte lengths, AES-KDF rounds, the inner stream named.
        let v3 = [
            &unhex("03d9a29a67fb4bb5")[..],
            &[1, 0, 3, 0],
            &field(2, &unhex("31c1f2e6bf714350be5805216afc5aff"), false),
            &field(5, &SEED, false),
            &field(6, &60_000u64.to_le_bytes(), false),
            &field(10, &2u32.to_le_bytes(), false),
            &field(0, &[], false),
        ]
        .concat();
        let f = kdbx(&v3).unwrap();
        assert_eq!(
            (f.title.as_str(), f.get("cipher"), f.get("key derivation")),
            ("KDBX 3.1", "AES-256 (CBC)", "AES-KDF")
        );
        assert_eq!((f.get("rounds"), f.get("inner stream cipher")), ("60000", "Salsa20"));
        assert_eq!(magic(&v3), Some("kdbx"));
    }

    #[test]
    fn a_kdb_and_a_psafe3_say_their_rounds() {
        let mut b = vec![0u8; 124];
        b[..8].copy_from_slice(&unhex("03d9a29a65fb4bb5"));
        b[8..12].copy_from_slice(&3u32.to_le_bytes());
        b[12..16].copy_from_slice(&0x0003_0004u32.to_le_bytes());
        b[48..52].copy_from_slice(&5u32.to_le_bytes());
        b[52..56].copy_from_slice(&42u32.to_le_bytes());
        b[120..124].copy_from_slice(&6000u32.to_le_bytes());
        assert_eq!(magic(&b), Some("kdb"));
        let f = kdb(&b).unwrap();
        assert_eq!(
            (f.title.as_str(), f.get("cipher"), f.get("entries"), f.get("rounds")),
            ("KDB 3.0", "AES-256 (Rijndael)", "42", "6000")
        );
        let mut p = [&b"PWS3"[..], &[9; 32], &2048u32.to_le_bytes(), &[9; 64]].concat();
        p.extend(b"PWS3-EOFPWS3-EOF");
        p.extend([9; 32]);
        assert_eq!(magic(&p), Some("psafe3"));
        let f = psafe3(&p).unwrap();
        assert_eq!(f.get("iterations"), "2048");
        assert!(f.get("end marker").starts_with("present"));
    }

    fn luks1() -> Vec<u8> {
        let mut b = vec![0u8; 592];
        b[..8].copy_from_slice(b"LUKS\xba\xbe\x00\x01");
        b[8..11].copy_from_slice(b"aes");
        b[40..53].copy_from_slice(b"xts-plain64\0\0");
        b[72..78].copy_from_slice(b"sha256");
        b[104..108].copy_from_slice(&4096u32.to_be_bytes());
        b[108..112].copy_from_slice(&64u32.to_be_bytes());
        b[112..132].fill(0xA7);
        b[164..168].copy_from_slice(&111_000u32.to_be_bytes());
        b[168..204].copy_from_slice(b"0f3b1a2c-0000-4000-8000-000000000001");
        for i in 0..8 {
            b[208 + i * 48..212 + i * 48].copy_from_slice(&0xdeadu32.to_be_bytes());
        }
        b[208..212].copy_from_slice(&0x00ac_71f3u32.to_be_bytes());
        b[212..216].copy_from_slice(&1_500_000u32.to_be_bytes());
        b[216..248].fill(0xA7);
        b[248..252].copy_from_slice(&8u32.to_be_bytes());
        b[252..256].copy_from_slice(&4000u32.to_be_bytes());
        b
    }

    #[test]
    fn a_luks1_header_says_its_cipher_and_slots() {
        let f = &luks(&luks1()).unwrap()[0];
        assert_eq!(
            (f.title.as_str(), f.get("hash"), f.get("volume key")),
            ("LUKS1 · aes-xts-plain64", "sha256", "512 bits")
        );
        assert_eq!((f.get("UUID"), f.get("key slots")), ("0f3b1a2c-0000-4000-8000-000000000001", "1 of 8 in use"));
        assert_eq!(f.get("slot 0"), "PBKDF2, 1500000 iterations · key material at sector 8, 4000 stripes");
        assert!(!format!("{f:?}").contains("a7a7"), "a salt and a digest are never shown");
    }

    #[test]
    fn a_luks2_header_shows_its_json_with_salts_as_sizes() {
        let json = serde_json::json!({
            "keyslots": {"0": {"type": "luks2", "key_size": 64,
                "kdf": {"type": "argon2id", "time": 4, "memory": 1048576, "cpus": 4, "salt": "c2FsdHNhbHRzYWx0c2FsdA=="},
                "af": {"type": "luks1", "stripes": 4000, "hash": "sha256"}}},
            "segments": {"0": {"type": "crypt", "offset": "16777216", "encryption": "aes-xts-plain64", "sector_size": 512}},
            "digests": {"0": {"type": "pbkdf2", "hash": "sha256", "iterations": 100000, "salt": "c2FsdHk=", "digest": "ZGlnZXN0ZGlnZXN0"}},
            "tokens": {"0": {"type": "systemd-tpm2", "tpm2-blob": "YmxvYmJsb2I="}},
            "config": {"json_size": "12288", "keyslots_size": "16744448"},
        })
        .to_string();
        let mut b = vec![0u8; 16384];
        b[..8].copy_from_slice(b"LUKS\xba\xbe\x00\x02");
        b[8..16].copy_from_slice(&16384u64.to_be_bytes());
        b[16..24].copy_from_slice(&3u64.to_be_bytes());
        b[24..28].copy_from_slice(b"data");
        b[72..78].copy_from_slice(b"sha256");
        b[168..172].copy_from_slice(b"abcd");
        b[4096..4096 + json.len()].copy_from_slice(json.as_bytes());
        assert_eq!(magic(&b), Some("luks"));
        let out = luks(&b).unwrap();
        let f = &out[0];
        assert_eq!((f.title.as_str(), f.get("label"), f.get("sequence id")), ("LUKS2 · aes-xts-plain64", "data", "3"));
        assert_eq!(f.get("slot 0"), "luks2 · argon2id (time 4, memory 1.0 GB, 4 threads) · 512-bit key");
        let meta = &out[1];
        assert_eq!(
            (meta.get("salt"), meta.get("digest"), meta.get("tpm2-blob")),
            ("withheld (24 bytes)", "withheld (16 bytes)", "withheld (12 bytes)")
        );
        // A digest's algorithm is a name, not a secret.
        assert_eq!(meta.get("encryption"), "aes-xts-plain64");
        assert!(meta.fields.iter().any(|x| x.1 == "hash" && x.2 == "sha256"));
        let told = format!("{out:?}");
        for secret in ["c2FsdH", "ZGlnZXN0", "YmxvYm"] {
            assert!(!told.contains(secret), "{secret} in {told}");
        }
        // Cut before its JSON: the binary header still reads.
        let cut = luks(&b[..4096]).unwrap();
        assert!(cut[0].notes.iter().any(|n| n.contains("ends before")), "{:?}", cut[0].notes);
    }

    #[test]
    fn encrypted_files_say_what_their_headers_hold() {
        let enc = [&b"Salted__"[..], &[1, 2, 3, 4, 5, 6, 7, 8], &[0xEE; 32]].concat();
        assert_eq!(magic(&enc), Some("opensslenc"));
        let f = openssl_enc(&enc, false).unwrap();
        assert_eq!((f.get("salt"), f.get("ciphertext")), ("0102030405060708", "32 bytes"));
        assert!(f.get("cipher").starts_with("unknown") && f.get("shape").contains("16-byte"));
        // AES Crypt 2: a tag, an empty container, the end of the list.
        let tag = b"CREATED_BY\0aescrypt 3.10";
        let aes =
            [&b"AES\x02\x00"[..], &(tag.len() as u16).to_be_bytes(), tag, &[0, 4, 0, 0, 0, 0], &[0, 0], &[0xEE; 130]]
                .concat();
        assert_eq!(magic(&aes), Some("aescrypt"));
        let f = aescrypt(&aes).unwrap();
        assert_eq!((f.title.as_str(), f.get("CREATED_BY")), ("stream format 2", "aescrypt 3.10"));
        assert_eq!(magic(b"AES\x02\x00\xff\xff"), None, "a list that never ends is no AES Crypt file");
        assert_eq!(magic(b"AES is a cipher"), None);
    }

    #[test]
    fn an_age_file_names_its_recipient_kinds() {
        let file = b"age-encryption.org/v1\n-> X25519 TEiF0ypqr+bpvcqXNyCVJpL7OuwPdVwPL7KQEbFDOCc\nEmECAEcKN+n/Vs9SbWiV+Hu0r+E8R77DdWYyd83nw7U\n-> scrypt bBjlhJVYZeE4aqUdmtRHfw 18\nZV/AhotwSGqaPCU43cepl4WYUouAa17a3xpu4G2yi5k\n-> ssh-ed25519 abCd wrapped\nbody\n--- Vn+54jqiiUCE+WZcEVY3f1sqHjlu/z1LCQ/T7Xm7qI0\nPAYLOADPAYLOAD";
        assert_eq!(magic(file), Some("age"));
        let f = age(file, false).unwrap();
        assert_eq!((f.title.as_str(), f.get("recipients")), ("3 recipients", "3"));
        assert_eq!((f.get("scrypt"), f.get("ssh-ed25519")), ("a passphrase, work factor 2^18", "an SSH key, tag abCd"));
        assert_eq!(f.get("payload"), "14 bytes · ChaCha20-Poly1305");
        assert!(!format!("{f:?}").contains("EmECAEcKN"), "a wrapped file key is not shown");
        let cut = age(&file[..80], false).unwrap();
        assert!(cut.notes.iter().any(|n| n.contains("cut")));
        // Identities are withheld; recipients are public.
        let secret = "AGE-SECRET-KEY-1QQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQ";
        let public = "age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8p";
        let f = age_keys(&format!("# created: 2026-01-01T00:00:00Z\n# public key: {public}\n{secret}\n")).unwrap();
        assert_eq!(
            (f.kind.as_str(), f.get("public key"), f.get("X25519 secret key")),
            ("age identity file", public, "withheld (74 bytes)")
        );
        assert!(!format!("{f:?}").contains("QQQQ"));
        assert_eq!(age_keys(&format!("# team\n{public}\n")).unwrap().get("recipient"), public);
        assert!(age_keys("plain words\n").is_none());
    }

    #[test]
    fn folder_configs_say_their_cost_and_withhold_their_keys() {
        let conf = serde_json::json!({
            "Creator": "gocryptfs v2.4.0",
            "EncryptedKey": "U0VDUkVUS0VZU0VDUkVUS0VZU0VDUkVUS0VZ",
            "ScryptObject": {"Salt": "U0FMVFNBTFQ=", "N": 65536, "R": 8, "P": 1, "KeyLen": 32},
            "Version": 2,
            "FeatureFlags": ["HKDF", "GCMIV128", "DirIV"],
        });
        assert!(is_gocryptfs(&conf));
        let f = gocryptfs(&conf).unwrap();
        assert_eq!(
            (f.title.as_str(), f.get("N"), f.get("feature flags")),
            ("gocryptfs v2.4.0", "65536 (2^16)", "HKDF, GCMIV128, DirIV")
        );
        assert_eq!(f.get("master key"), "wrapped under the password: withheld (27 bytes)");
        assert!(!format!("{f:?}").contains("U0VDUkVU") && !format!("{f:?}").contains("U0FMVF"));
    }

    /// Every prefix of every header, and bytes that lie: less is read,
    /// nothing panics.
    #[test]
    fn a_cut_or_lying_header_never_panics() {
        let age_file = b"age-encryption.org/v1\n-> X25519 abc\nbody\n--- mac\npayload".to_vec();
        let samples: Vec<Vec<u8>> = vec![
            kdbx4(),
            luks1(),
            age_file,
            [&b"AES\x02\x00"[..], &[0, 3, b'a', 0, b'b', 0, 0], &[1; 40]].concat(),
            [&b"PWS3"[..], &[0xff; 100]].concat(),
            [&b"Salted__"[..], &[0xff; 20]].concat(),
        ];
        for s in &samples {
            for end in 0..=s.len() {
                let b = &s[..end];
                magic(b);
                kdbx(b);
                kdb(b);
                psafe3(b);
                luks(b);
                openssl_enc(b, false);
                aescrypt(b);
                age(b, false);
                age_keys(&String::from_utf8_lossy(b));
            }
        }
        // Lengths that point past the file.
        let mut lying = kdbx4();
        lying[13..17].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(kdbx(&lying).unwrap().notes.iter().any(|n| n.contains("cut short")));
        let mut l2 = vec![0xffu8; 5000];
        l2[..8].copy_from_slice(b"LUKS\xba\xbe\x00\x02");
        assert!(luks(&l2).is_some());
    }
}
