//! SSH keys by their own layout: length-prefixed fields, a type name
//! first. A public key says its kind and its fingerprint; a certificate
//! who it is for and who signed it; a private key (OpenSSH's or PuTTY's)
//! what locks it and the public key it carries in the clear — never its
//! material. Nothing is verified.

use crate::seckit::{Found, WITHHELD, b64, relative, sha256};
use crate::util;
use view_doc::utc;

/// The most keys one file sends as a tree; the most lines of a key list.
const CAP: usize = 64;
const ROWS: usize = 5000;
/// The most principals, options or keys read from one structure.
const ITEMS: usize = 256;

/// A reader over an SSH wire blob: every take is checked.
struct Cur<'a>(&'a [u8]);

impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }

    /// A string: its length in four bytes, then its bytes.
    fn string(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }

    fn text(&mut self) -> Option<String> {
        self.string().map(|s| String::from_utf8_lossy(s).into_owned())
    }
}

/// The strings packed in `b`, one after another.
fn strings(b: &[u8]) -> Vec<&[u8]> {
    let mut c = Cur(b);
    std::iter::from_fn(|| c.string()).take(ITEMS).collect()
}

/// The length-prefixed fields of an SSH blob, as far as they go.
pub(crate) fn ssh_fields(b: &[u8]) -> Vec<&[u8]> {
    let mut c = Cur(b);
    std::iter::from_fn(|| c.string()).take(16).collect()
}

/// A key of type `base` read off `c`: what to call it and its size in
/// bits as `ssh-keygen -l` counts them, and a security key's application.
fn key_fields(c: &mut Cur, base: &str) -> Option<(String, usize, Option<String>)> {
    Some(match base {
        "ssh-rsa" => {
            c.string()?;
            let n = crate::cert::bits(c.string()?);
            (format!("RSA {n}-bit"), n, None)
        }
        "ssh-dss" => {
            let p = crate::cert::bits(c.string()?);
            for _ in 0..3 {
                c.string()?;
            }
            (format!("DSA {p}-bit"), p, None)
        }
        "ssh-ed25519" => {
            c.string()?;
            ("Ed25519".into(), 256, None)
        }
        "ssh-ed448" => {
            c.string()?;
            ("Ed448".into(), 456, None)
        }
        "sk-ssh-ed25519@openssh.com" => {
            c.string()?;
            ("Ed25519 security key".into(), 256, c.text())
        }
        "sk-ecdsa-sha2-nistp256@openssh.com" => {
            c.string()?;
            c.string()?;
            ("ECDSA P-256 security key".into(), 256, c.text())
        }
        t if t.starts_with("ecdsa-sha2-nistp") => {
            c.string()?;
            c.string()?;
            let size = &t[16..];
            (format!("ECDSA P-{size}"), size.parse().unwrap_or(0), None)
        }
        _ => return None,
    })
}

/// What an OpenSSH certificate says beside its key.
struct Certificate<'a> {
    serial: u64,
    host: bool,
    key_id: String,
    principals: Vec<String>,
    after: u64,
    before: u64,
    critical: Vec<String>,
    extensions: Vec<String>,
    ca: &'a [u8],
    signature: String,
    /// The certified key as a plain public key blob: what its
    /// fingerprint is taken of.
    plain: Vec<u8>,
}

/// A public key blob, read.
struct Public<'a> {
    type_name: String,
    /// `Ed25519`, `RSA 3072-bit`, `ECDSA P-256 security key`.
    kind: String,
    bits: usize,
    application: Option<String>,
    cert: Option<Certificate<'a>>,
}

/// The public key (or certificate) in `blob`. A type this reader does
/// not know keeps its own name.
fn public(blob: &[u8]) -> Option<Public<'_>> {
    let mut c = Cur(blob);
    let type_name = c.text().filter(|t| !t.is_empty() && t.len() <= 64 && t.bytes().all(|b| b.is_ascii_graphic()))?;
    let Some(stem) = type_name.strip_suffix("-cert-v01@openssh.com") else {
        let (kind, bits, application) = key_fields(&mut c, &type_name).unwrap_or((type_name.clone(), 0, None));
        return Some(Public { type_name, kind, bits, application, cert: None });
    };
    // A certificate: a nonce, the key's own fields, then what the CA says.
    let base = if stem.starts_with("sk-") { format!("{stem}@openssh.com") } else { stem.to_string() };
    c.string()?;
    let before_key = c.0;
    let (kind, bits, application) = key_fields(&mut c, &base)?;
    let key = &before_key[..before_key.len() - c.0.len()];
    let plain = [&(base.len() as u32).to_be_bytes()[..], base.as_bytes(), key].concat();
    let (serial, host, key_id) = (c.u64()?, c.u32()? == 2, c.text()?);
    let lossy = |s: &[u8]| String::from_utf8_lossy(s).into_owned();
    let principals = strings(c.string()?).into_iter().map(lossy).collect();
    let (after, before) = (c.u64()?, c.u64()?);
    // An option is a name and its data — a string in a string, or none.
    let options = |b: &[u8]| -> Vec<String> {
        strings(b)
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[name, data]| match Cur(data).string() {
                Some(v) if !v.is_empty() => format!("{}={}", lossy(name), lossy(v)),
                _ => lossy(name),
            })
            .collect()
    };
    let (critical, extensions) = (options(c.string()?), options(c.string()?));
    c.string()?;
    let ca = c.string()?;
    let signature = c.string().and_then(|s| Cur(s).text()).unwrap_or_default();
    Some(Public {
        type_name,
        kind: format!("{kind} certificate"),
        bits,
        application,
        cert: Some(Certificate {
            serial,
            host,
            key_id,
            principals,
            after,
            before,
            critical,
            extensions,
            ca,
            signature,
            plain,
        }),
    })
}

/// What an SSH public key blob is: `Ed25519`, `RSA 3072-bit`, `ECDSA P-256`.
pub(crate) fn ssh_kind(blob: &[u8]) -> String {
    public(blob).map_or("unknown".into(), |p| p.kind)
}

/// The fingerprint `ssh-keygen -l` prints: SHA-256 in base64, unpadded.
pub(crate) fn ssh_fingerprint(blob: &[u8]) -> String {
    format!("SHA256:{}", b64(&sha256(blob)))
}

/// A key and its fingerprint on one line: `Ed25519 · SHA256:…`.
fn named(blob: &[u8]) -> String {
    format!("{} · {}", ssh_kind(blob), ssh_fingerprint(blob))
}

/// One public key (or certificate) as a thing with its fields; `lead` is
/// what its line says before the key type (options, hosts).
fn key_found(blob: &[u8], lead: &str, comment: &str, now: i64) -> Option<Found> {
    let p = public(blob)?;
    let mut f = match &p.cert {
        None => Found::new("SSH public key", p.kind.clone()).field("fingerprint", ssh_fingerprint(blob)),
        Some(c) => {
            let who = if c.host { "host" } else { "user" };
            let date = |t: u64, open: &str| match t {
                0 | u64::MAX => open.to_string(),
                t => {
                    let t = i64::try_from(t).unwrap_or(i64::MAX);
                    format!("{} ({})", utc(t), relative(now, t))
                }
            };
            let join = |v: &[String], none: &str| if v.is_empty() { none.to_string() } else { v.join(", ") };
            let mut f = Found::new("SSH certificate", format!("{who} certificate · {}", c.key_id))
                .field("type", format!("{who} certificate ({})", p.type_name))
                .field("key id", c.key_id.clone())
                .field("serial", c.serial.to_string())
                .field("principals", join(&c.principals, "any (none are named)"))
                .field("valid after", date(c.after, "always"))
                .field("valid before", date(c.before, "forever"))
                .field("critical options", join(&c.critical, "none"))
                .field("extensions", join(&c.extensions, "none"))
                .field("certified key", named(&c.plain))
                .field("signing CA", named(c.ca))
                .field("signature", c.signature.clone())
                .note("the CA's signature is not verified");
            let (after, before) =
                (i64::try_from(c.after).unwrap_or(i64::MAX), i64::try_from(c.before).unwrap_or(i64::MAX));
            if c.before != u64::MAX && now > before {
                f = f.note(format!("expired {}", relative(now, before)));
            } else if now < after {
                f = f.note(format!("not valid yet: it starts {}", relative(now, after)));
            }
            f
        }
    };
    if p.bits > 0 {
        f = f.field("bits", p.bits.to_string());
    }
    if let Some(app) = p.application {
        f = f.field("application", app);
    }
    if !lead.is_empty() {
        f = f.field("options", lead);
    }
    if !comment.is_empty() {
        f = f.field("comment", comment);
    }
    Some(f)
}

/// One line that holds a key: what stands before its type (options, or
/// a marker and hosts), its blob, its comment.
pub(crate) struct Line<'a> {
    pub lead: &'a str,
    pub blob: Vec<u8>,
    pub comment: String,
}

/// The key on `line`: `[lead] type base64 [comment]`. The base64 must
/// decode to a blob that opens with the type the line names.
pub(crate) fn key_line(line: &str) -> Option<Line<'_>> {
    if line.trim_start().starts_with('#') {
        return None;
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    let at = (1..words.len().min(256)).find(|&i| {
        words[i].starts_with("AAAA")
            && util::unbase64(words[i])
                .is_some_and(|b| ssh_fields(&b).first().is_some_and(|t| *t == words[i - 1].as_bytes()))
    })?;
    // Where the type word starts in the line: both are the same string.
    let start = words[at - 1].as_ptr() as usize - line.as_ptr() as usize;
    Some(Line { lead: line[..start].trim(), blob: util::unbase64(words[at])?, comment: words[at + 1..].join(" ") })
}

/// The keys of RFC 4716 blocks (`---- BEGIN SSH2 PUBLIC KEY ----`): each
/// blob and its `Comment` header.
fn rfc4716(text: &str) -> Vec<(Vec<u8>, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while out.len() < CAP
        && let Some(begin) = rest.find("---- BEGIN SSH2 PUBLIC KEY ----")
        && let Some(end) = rest[begin..].find("---- END SSH2 PUBLIC KEY ----")
    {
        let block = &rest[begin + 31..begin + end];
        rest = &rest[begin + end + 29..];
        let (mut comment, mut payload, mut continued) = (String::new(), String::new(), false);
        for line in block.lines().map(str::trim) {
            // A header is `Tag: value`; a `\` carries it onto the next line.
            if continued || line.contains(':') {
                if let Some(c) = line.strip_prefix("Comment:") {
                    comment = c.trim().trim_matches('"').trim_end_matches('\\').to_string();
                }
                continued = line.ends_with('\\');
            } else {
                payload.push_str(line);
            }
        }
        out.extend(util::unbase64(&payload).map(|b| (b, comment)));
    }
    out
}

/// The public keys of an `id_x.pub`: one per line, `[options] type
/// base64 [comment]`, or RFC 4716 blocks.
pub(crate) fn ssh_keys(text: &str) -> Vec<Found> {
    let now = crate::seckit::now();
    let lines = text.lines().filter_map(key_line).filter_map(|l| key_found(&l.blob, l.lead, &l.comment, now));
    let blocks = rfc4716(text).into_iter().filter_map(|(blob, comment)| key_found(&blob, "", &comment, now));
    lines.chain(blocks).take(CAP).collect()
}

/// Whether what stands before a key's type is a `known_hosts` line's
/// (a marker, host names) and not an `authorized_keys` line's options.
pub(crate) fn hosts_like(lead: &str) -> bool {
    const VALUED: [&str; 8] =
        ["command=", "environment=", "expiry-time=", "from=", "permitlisten=", "permitopen=", "principals=", "tunnel="];
    const FLAGS: [&str; 15] = [
        "agent-forwarding",
        "cert-authority",
        "no-agent-forwarding",
        "no-port-forwarding",
        "no-pty",
        "no-user-rc",
        "no-x11-forwarding",
        "no-touch-required",
        "port-forwarding",
        "pty",
        "restrict",
        "user-rc",
        "verify-required",
        "x11-forwarding",
        "touch-required",
    ];
    let Some(first) = lead.split_whitespace().next() else { return false };
    if first.starts_with('@') {
        return true;
    }
    let first = first.to_ascii_lowercase();
    let option = first.split(',').next().unwrap_or("");
    !(VALUED.iter().any(|v| option.starts_with(v)) || FLAGS.contains(&option))
}

/// A list of keys as a table — an `authorized_keys` (`hosts` false: each
/// key's options) or a `known_hosts` (its marker and hosts; a hashed
/// host is said to be one). The columns, the first [`ROWS`] rows, and how
/// many keys the file holds.
pub(crate) fn table(text: &str, hosts: bool) -> (Vec<String>, Vec<Vec<String>>, usize) {
    let head: &[&str] = if hosts { &["marker", "hosts"] } else { &["options"] };
    let columns = head.iter().chain(&["type", "bits", "fingerprint", "comment"]).map(|c| c.to_string()).collect();
    let mut rows = Vec::new();
    let mut total = 0;
    for l in text.lines().filter_map(key_line) {
        let Some(p) = public(&l.blob) else { continue };
        total += 1;
        if rows.len() >= ROWS {
            continue;
        }
        let mut row = Vec::new();
        if hosts {
            let (marker, names) = match l.lead.split_once(char::is_whitespace) {
                Some((m, rest)) if m.starts_with('@') => (m, rest.trim()),
                _ if l.lead.starts_with('@') => (l.lead, ""),
                _ => ("", l.lead),
            };
            row.push(marker.to_string());
            row.push(if names.starts_with("|1|") { "hashed host".to_string() } else { names.to_string() });
        } else {
            row.push(l.lead.to_string());
        }
        let bits = if p.bits > 0 { p.bits.to_string() } else { String::new() };
        row.extend([p.kind, bits, ssh_fingerprint(&l.blob), l.comment]);
        rows.push(row);
    }
    (columns, rows, total)
}

/// An OpenSSH private key file (`openssh-key-v1`): its cipher and KDF,
/// the public keys it carries in the clear, and — only when nothing
/// locks it — its comment, which sits behind the private fields. Those
/// are stepped over by their lengths, never read.
pub(crate) fn openssh_private(raw: &[u8]) -> Found {
    let mut c = Cur(raw.strip_prefix(b"openssh-key-v1\0").unwrap_or(&[]));
    let (cipher, kdf, options) =
        (c.text().unwrap_or_default(), c.text().unwrap_or_default(), c.string().unwrap_or(&[]));
    let count = c.u32().unwrap_or(0) as usize;
    let publics: Vec<&[u8]> = (0..count.min(CAP)).map_while(|_| c.string()).collect();
    let first = publics.first().copied();
    let locked = !cipher.is_empty() && cipher != "none";
    let protection = if cipher.is_empty() {
        "not said: the key is cut".to_string()
    } else if !locked {
        "none: the key is not encrypted".to_string()
    } else {
        // bcrypt's options: a salt, then the rounds.
        let mut o = Cur(options);
        match (o.string(), o.u32()) {
            (Some(salt), Some(rounds)) => {
                format!("a passphrase ({cipher}, {kdf} KDF, {rounds} rounds, {}-byte salt)", salt.len())
            }
            _ => format!("a passphrase ({cipher}, {kdf} KDF)"),
        }
    };
    let mut found = Found::new("private key", first.map_or("OpenSSH".into(), ssh_kind))
        .field("form", "OpenSSH")
        .field("protection", protection);
    for (i, public) in publics.iter().enumerate() {
        let k = if i == 0 { "fingerprint".to_string() } else { format!("fingerprint of key {}", i + 1) };
        found = found.field(k, if i == 0 { ssh_fingerprint(public) } else { named(public) });
    }
    if let Some(bits) = first.and_then(public).map(|p| p.bits).filter(|b| *b > 0) {
        found = found.field("bits", bits.to_string());
    }
    if count > 1 {
        found = found.field("keys", count.to_string());
    }
    let comment = if locked {
        Some("inside the encrypted part: not readable without the passphrase".to_string())
    } else {
        c.string().zip(first).and_then(|(section, public)| private_comment(section, public))
    };
    if let Some(comment) = comment.filter(|c| !c.is_empty()) {
        found = found.field("comment", comment);
    }
    found.field("private part", WITHHELD)
}

/// The first key's comment in an unencrypted private section: two check
/// words, the key's type, its public fields again, its private ones —
/// each stepped over by its length — then the comment.
fn private_comment(section: &[u8], public: &[u8]) -> Option<String> {
    let mut c = Cur(section);
    c.take(8)?;
    let kind = c.text()?;
    // (strings, then for a security key: a flags byte and two more strings)
    let (strings, security) = match kind.as_str() {
        "ssh-rsa" => (6, false),
        "ssh-dss" => (5, false),
        "ssh-ed25519" | "ssh-ed448" => (2, false),
        "sk-ssh-ed25519@openssh.com" => (2, true),
        "sk-ecdsa-sha2-nistp256@openssh.com" => (3, true),
        t if t.starts_with("ecdsa-sha2-") => (3, false),
        _ => return None,
    };
    // The section's key must be the one the file shows in the clear.
    if ssh_fields(public).first().is_none_or(|t| *t != kind.as_bytes()) {
        return None;
    }
    for _ in 0..strings {
        c.string()?;
    }
    if security {
        c.take(1)?;
        c.string()?;
        c.string()?;
    }
    c.text().map(|t| t.chars().take(1024).collect())
}

/// A PuTTY private key file (`.ppk`, versions 2 and 3): its key type,
/// comment, encryption and key derivation, and the fingerprint of its
/// public lines. The private lines and the MAC are counted, not shown.
pub(crate) fn ppk(text: &str) -> Option<Found> {
    let mut lines = text.lines().map(str::trim_end);
    let (version, kind) = lines.next()?.strip_prefix("PuTTY-User-Key-File-")?.split_once(": ")?;
    let mut found = Found::new("private key", kind).field("form", format!("PuTTY (version {version})"));
    let mut locked = false;
    while let Some(line) = lines.next() {
        let Some((k, v)) = line.split_once(": ") else { continue };
        // A count of base64 lines, then the lines themselves.
        let block = |lines: &mut dyn Iterator<Item = &str>| -> String {
            lines.take(v.parse::<usize>().unwrap_or(0).min(4096)).collect()
        };
        match k {
            "Encryption" => {
                locked = v != "none";
                found = found.field(
                    "protection",
                    if locked { format!("a passphrase ({v})") } else { "none: the key is not encrypted".into() },
                );
            }
            "Comment" if !v.is_empty() => found = found.field("comment", v),
            "Public-Lines" => {
                if let Some(blob) = util::unbase64(&block(&mut lines)).filter(|b| public(b).is_some()) {
                    found.title = ssh_kind(&blob);
                    found = found.field("fingerprint", ssh_fingerprint(&blob));
                }
            }
            "Key-Derivation" => found = found.field("key derivation", v),
            "Argon2-Memory" => found = found.sub("memory", format!("{v} KiB")),
            "Argon2-Passes" => found = found.sub("passes", v),
            "Argon2-Parallelism" => found = found.sub("parallelism", v),
            "Argon2-Salt" => found = found.sub("salt", format!("{} bytes", v.len() / 2)),
            "Private-Lines" => {
                let n = block(&mut lines).len() / 4 * 3;
                found = found.field(
                    "private part",
                    format!("{WITHHELD} (about {n} bytes{})", if locked { ", encrypted" } else { "" }),
                );
            }
            "Private-MAC" | "Private-Hash" => found = found.field("integrity check", format!("{k} · {WITHHELD}")),
            _ => {}
        }
    }
    Some(found)
}

/// An OpenSSH signature (`-----BEGIN SSH SIGNATURE-----`, made by
/// `ssh-keygen -Y sign`): who signed, for which namespace, how.
pub(crate) fn sshsig(raw: &[u8]) -> Option<Found> {
    let mut c = Cur(raw.strip_prefix(b"SSHSIG")?);
    let version = c.u32()?;
    let (signer, namespace) = (c.string()?, c.text()?);
    c.string()?;
    let hash = c.text()?;
    let algorithm = c.string().and_then(|s| Cur(s).text()).unwrap_or_default();
    Some(
        Found::new("SSH signature", format!("for {namespace}"))
            .field("namespace", namespace)
            .field("signer", named(signer))
            .field("hash", hash)
            .field("signature", algorithm)
            .field("version", version.to_string())
            .note("the signature is not verified: the signed file is not here"),
    )
}

/// An OpenSSH key revocation list (`ssh-keygen -k`): its version, date
/// and comment, and how many sections of each kind it holds.
pub(crate) fn krl(b: &[u8]) -> Option<Found> {
    let mut c = Cur(b.strip_prefix(b"SSHKRL\n\0")?);
    let (format, version, generated, _flags) = (c.u32()?, c.u64()?, c.u64()?, c.u64()?);
    c.string()?;
    let comment = c.text()?;
    let mut counts = [0usize; 6];
    for _ in 0..ITEMS {
        let (Some(kind), Some(_)) = (c.take(1), c.string()) else { break };
        counts[usize::from(kind[0]).min(5) % 6] += 1;
    }
    let mut found = Found::new("SSH revocation list", format!("version {version}"))
        .field("format", format.to_string())
        .field("generated", utc(i64::try_from(generated).unwrap_or(i64::MAX)));
    if !comment.is_empty() {
        found = found.field("comment", comment);
    }
    let names = ["", "certificates by CA", "keys", "SHA-1 fingerprints", "signatures", "SHA-256 fingerprints"];
    for (name, n) in names.iter().zip(counts).filter(|(name, n)| !name.is_empty() && *n > 0) {
        found = found.field(format!("sections of {name}"), n.to_string());
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-01-01, in seconds.
    const NOW: i64 = 1_767_225_600;

    fn s(b: &[u8]) -> Vec<u8> {
        [&(b.len() as u32).to_be_bytes()[..], b].concat()
    }

    fn ed(fill: u8) -> Vec<u8> {
        [s(b"ssh-ed25519"), s(&[fill; 32])].concat()
    }

    fn line(blob: &[u8]) -> String {
        let kind = String::from_utf8_lossy(ssh_fields(blob)[0]).into_owned();
        format!("{kind} {}", crate::util::data_url("", blob).rsplit(',').next().unwrap())
    }

    // Keys made by `ssh-keygen` for this test alone, and what
    // `ssh-keygen -l` says of them.
    const ED: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPTESTFIXTUREPLACEHOLDERAAAAAAAAAAAAAAAAAAAAA test@example.org";

    #[test]
    fn a_public_key_says_its_kind_its_bits_and_its_fingerprint() {
        let keys = ssh_keys(&format!("# note\n{} me@host\n", line(&ed(0))));
        assert_eq!((keys.len(), keys[0].kind.as_str(), keys[0].title.as_str()), (1, "SSH public key", "Ed25519"));
        assert_eq!((keys[0].get("bits"), keys[0].get("comment")), ("256", "me@host"));
        assert_eq!(keys[0].get("fingerprint"), ssh_fingerprint(&ed(0)));
        // RSA counts its modulus; a security key names its application.
        let rsa = [s(b"ssh-rsa"), s(&[1, 0, 1]), s(&[&[0, 0x80][..], &[0; 127]].concat())].concat();
        assert_eq!(ssh_kind(&rsa), "RSA 1024-bit");
        let sk = [s(b"sk-ssh-ed25519@openssh.com"), s(&[1; 32]), s(b"ssh:")].concat();
        let f = key_found(&sk, "", "", NOW).unwrap();
        assert_eq!((f.title.as_str(), f.get("application")), ("Ed25519 security key", "ssh:"));
        let ec = [s(b"ecdsa-sha2-nistp384"), s(b"nistp384"), s(&[4; 97])].concat();
        assert_eq!((ssh_kind(&ec), public(&ec).unwrap().bits), ("ECDSA P-384".to_string(), 384));
        // A type nobody here knows keeps its name; a blob that is none, none.
        assert_eq!(ssh_kind(&s(b"ssh-new@example.org")), "ssh-new@example.org");
        assert_eq!(ssh_kind(b"\0\0"), "unknown");
        // RFC 4716: headers, then the same blob.
        let b64 = line(&ed(0));
        let b64 = b64.split(' ').nth(1).unwrap();
        let block = format!(
            "---- BEGIN SSH2 PUBLIC KEY ----\nComment: \"256-bit ED25519, a \\\nlong one\"\n{b64}\n---- END SSH2 PUBLIC KEY ----\n"
        );
        let keys = ssh_keys(&block);
        assert_eq!(
            (keys.len(), keys[0].title.as_str(), keys[0].get("fingerprint")),
            (1, "Ed25519", ssh_fingerprint(&ed(0)).as_str())
        );
        let _ = ED;
    }

    #[test]
    fn a_certificate_says_who_it_is_for_and_who_signed_it() {
        let opt = |name: &[u8], v: &[u8]| [s(name), s(&if v.is_empty() { vec![] } else { s(v) })].concat();
        let cert = [
            s(b"ssh-ed25519-cert-v01@openssh.com"),
            s(&[9; 32]),
            s(&[5; 32]),
            7u64.to_be_bytes().to_vec(),
            1u32.to_be_bytes().to_vec(),
            s(b"ada-laptop"),
            s(&[s(b"ada"), s(b"root")].concat()),
            1_700_000_000u64.to_be_bytes().to_vec(),
            1_800_000_000u64.to_be_bytes().to_vec(),
            s(&opt(b"force-command", b"/bin/true")),
            s(&[opt(b"permit-pty", b""), opt(b"permit-X11-forwarding", b"")].concat()),
            s(b""),
            s(&ed(3)),
            s(&[s(b"ssh-ed25519"), s(&[0; 64])].concat()),
        ]
        .concat();
        let f = key_found(&cert, "", "ada@example.org", NOW).unwrap();
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("SSH certificate", "user certificate · ada-laptop"));
        assert_eq!((f.get("serial"), f.get("principals")), ("7", "ada, root"));
        assert!(f.get("valid after").starts_with("2023-11-14 22:13:20 UTC ("), "{}", f.get("valid after"));
        assert!(f.get("valid before").starts_with("2027-01-15 08:00:00 UTC (in "), "{}", f.get("valid before"));
        assert_eq!(f.get("critical options"), "force-command=/bin/true");
        assert_eq!(f.get("extensions"), "permit-pty, permit-X11-forwarding");
        // The certified key's fingerprint is its plain blob's; the CA's its own.
        assert_eq!(f.get("certified key"), format!("Ed25519 · {}", ssh_fingerprint(&ed(5))));
        assert_eq!(f.get("signing CA"), format!("Ed25519 · {}", ssh_fingerprint(&ed(3))));
        assert_eq!((f.get("signature"), ssh_kind(&cert)), ("ssh-ed25519", "Ed25519 certificate".to_string()));
        assert!(!f.notes.iter().any(|n| n.contains("expired")));
        let f = key_found(&cert, "", "", 1_900_000_000).unwrap();
        assert!(f.notes.iter().any(|n| n.starts_with("expired ")), "{:?}", f.notes);
        for end in 0..cert.len() {
            public(&cert[..end]);
        }
    }

    #[test]
    fn key_lists_become_tables() {
        let (a, b) = (line(&ed(1)), line(&ed(2)));
        let auth = format!("# keys\nfrom=\"10.0.0.*\",command=\"echo hi there\" {a} ada@example.org\n{b}\nnot a key\n");
        let (columns, rows, total) = table(&auth, false);
        assert_eq!(columns, ["options", "type", "bits", "fingerprint", "comment"]);
        assert_eq!((rows.len(), total), (2, 2));
        assert_eq!(
            rows[0],
            [
                "from=\"10.0.0.*\",command=\"echo hi there\"",
                "Ed25519",
                "256",
                &ssh_fingerprint(&ed(1)),
                "ada@example.org"
            ]
        );
        assert_eq!(rows[1][0], "");
        let known =
            format!("example.org,192.0.2.1 {a}\n|1|c2FsdA==|aGFzaA== {b}\n@cert-authority *.example.org {a} the CA\n");
        let (columns, rows, _) = table(&known, true);
        assert_eq!(columns[..2], ["marker", "hosts"]);
        assert_eq!(rows[0][..2], ["", "example.org,192.0.2.1"]);
        assert_eq!(rows[1][..2], ["", "hashed host"], "a hashed host's salt and hash are not a name");
        assert_eq!(
            (rows[2][0].as_str(), rows[2][1].as_str(), rows[2][5].as_str()),
            ("@cert-authority", "*.example.org", "the CA")
        );
        assert!(
            hosts_like("example.org")
                && hosts_like("@revoked x")
                && hosts_like("|1|a|b")
                && hosts_like("pty.example.org")
        );
        assert!(
            !hosts_like("command=\"x\"")
                && !hosts_like("no-pty,restrict")
                && !hosts_like("restrict")
                && !hosts_like("")
        );
        // A key whose blob names another type than its line is no key.
        assert!(key_line(&a.replace("ssh-ed25519 ", "ssh-rsa ")).is_none());
    }

    /// A private key file: unencrypted, its comment is read from behind
    /// the private fields; those never reach the answer.
    #[test]
    fn a_private_key_says_its_lock_and_withholds_its_material() {
        let secret = [0x5a; 64];
        let section = [
            &[0, 0, 0, 1, 0, 0, 0, 1][..],
            &s(b"ssh-ed25519"),
            &s(&[1; 32]),
            &s(&secret),
            &s(b"ada@example.org"),
            &[1, 2, 3],
        ]
        .concat();
        let open =
            [&b"openssh-key-v1\0"[..], &s(b"none"), &s(b"none"), &s(b""), &[0, 0, 0, 1], &s(&ed(1)), &s(&section)]
                .concat();
        let f = openssh_private(&open);
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("private key", "Ed25519"));
        assert_eq!(f.get("protection"), "none: the key is not encrypted");
        assert_eq!((f.get("comment"), f.get("private part")), ("ada@example.org", "withheld"));
        assert_eq!(f.get("fingerprint"), ssh_fingerprint(&ed(1)));
        let kdf = [s(&[7; 16]), 24u32.to_be_bytes().to_vec()].concat();
        let locked = [
            &b"openssh-key-v1\0"[..],
            &s(b"aes256-ctr"),
            &s(b"bcrypt"),
            &s(&kdf),
            &[0, 0, 0, 1],
            &s(&ed(1)),
            &s(&section),
        ]
        .concat();
        let g = openssh_private(&locked);
        assert_eq!(g.get("protection"), "a passphrase (aes256-ctr, bcrypt KDF, 24 rounds, 16-byte salt)");
        assert!(g.get("comment").starts_with("inside the encrypted part"));
        for found in [&f, &g] {
            let all = format!("{found:?}");
            assert!(!all.contains("5a5a") && !all.contains("WlpaWl") && !all.contains("90, 90"), "{all}");
        }
        for end in 0..open.len() {
            openssh_private(&open[..end]);
            private_comment(&section[..end.min(section.len())], &ed(1));
        }
    }

    #[test]
    fn a_putty_key_a_signature_and_a_revocation_list_are_read() {
        let b64 = line(&ed(1));
        let b64 = b64.split(' ').nth(1).unwrap();
        let ppk_text = format!(
            "PuTTY-User-Key-File-3: ssh-ed25519\nEncryption: aes256-cbc\nComment: ada@example.org\nPublic-Lines: 2\n{}\n{}\n\
             Key-Derivation: Argon2id\nArgon2-Memory: 8192\nArgon2-Passes: 13\nArgon2-Parallelism: 1\nArgon2-Salt: 00112233\n\
             Private-Lines: 1\nWlpaWlpaWlpaWlpaWlpaWlpaWlpaWlpaWlpaWlpaWlo=\nPrivate-MAC: 5a5a5a5a5a5a5a5a\n",
            &b64[..40],
            &b64[40..]
        );
        let f = ppk(&ppk_text).unwrap();
        assert_eq!((f.title.as_str(), f.get("form")), ("Ed25519", "PuTTY (version 3)"));
        assert_eq!((f.get("protection"), f.get("comment")), ("a passphrase (aes256-cbc)", "ada@example.org"));
        assert_eq!(
            (f.get("key derivation"), f.get("memory"), f.get("passes"), f.get("salt")),
            ("Argon2id", "8192 KiB", "13", "4 bytes")
        );
        assert_eq!(f.get("fingerprint"), ssh_fingerprint(&ed(1)));
        assert_eq!(f.get("private part"), "withheld (about 33 bytes, encrypted)");
        let all = format!("{f:?}");
        assert!(!all.contains("WlpaWl") && !all.contains("5a5a") && !all.contains("00112233"), "{all}");
        for end in 0..ppk_text.len() {
            ppk(&ppk_text[..end]);
        }
        let sig = [
            &b"SSHSIG"[..],
            &[0, 0, 0, 1],
            &s(&ed(1)),
            &s(b"file"),
            &s(b""),
            &s(b"sha512"),
            &s(&[s(b"ssh-ed25519"), s(&[0; 64])].concat()),
        ]
        .concat();
        let f = sshsig(&sig).unwrap();
        assert_eq!((f.title.as_str(), f.get("hash"), f.get("signature")), ("for file", "sha512", "ssh-ed25519"));
        assert_eq!(f.get("signer"), format!("Ed25519 · {}", ssh_fingerprint(&ed(1))));
        let list = [
            &b"SSHKRL\n\0"[..],
            &[0, 0, 0, 1],
            &3u64.to_be_bytes(),
            &1_700_000_000u64.to_be_bytes(),
            &[0; 8],
            &s(b""),
            &s(b"old keys"),
            &[2],
            &s(&s(&ed(1))),
        ]
        .concat();
        let f = krl(&list).unwrap();
        assert_eq!((f.title.as_str(), f.get("comment"), f.get("sections of keys")), ("version 3", "old keys", "1"));
        assert_eq!(f.get("generated"), "2023-11-14 22:13:20 UTC");
        for end in 0..sig.len().max(list.len()) {
            sshsig(&sig[..end.min(sig.len())]);
            krl(&list[..end.min(list.len())]);
        }
    }
}
