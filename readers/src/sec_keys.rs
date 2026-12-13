//! Keys that are not X.509: OpenPGP (`pgp.rs`) and SSH (`sshkey.rs`).
//! This module is their door: what the detector asks, what a whole file
//! of theirs reads as, and which PEM labels are theirs.

use crate::registry::Format;
use crate::schema::{Body, Doc};
use crate::seckit::{self, Found};
use crate::sig::Hit;
use crate::sshkey::{hosts_like, key_line};
use crate::{pgp, sshkey, util};
use std::path::Path;

/// The lines of a text that hold an SSH key, as far as the detector looks.
fn key_lines(text: &str) -> Vec<sshkey::Line<'_>> {
    text.lines().take(64).filter_map(key_line).collect()
}

/// What a text of key lines is by the words before its first key's
/// type: host names (a `known_hosts`) or options (an `authorized_keys`).
/// Bare keys say neither: `None`, a public key file.
fn list_kind(text: &str) -> Option<Hit> {
    let lines = key_lines(text);
    let first = lines.first().filter(|l| !l.lead.is_empty())?;
    Some(if hosts_like(first.lead) {
        ("knownhosts", "host names before each key")
    } else {
        ("sshauth", "options before a key")
    })
}

/// By signature, when no core signature matched (see `sig/sec.rs`).
pub(crate) fn sig_magic(head: &[u8]) -> Option<Hit> {
    if head.get(8..12) == Some(b"KBXf") {
        Some(("kbx", "GnuPG keybox header"))
    } else if head.starts_with(b"SSHKRL\n\0") {
        Some(("sshkrl", "OpenSSH revocation list header"))
    } else if pgp::trustdb(head).is_some() {
        Some(("gpgtrust", "GnuPG trust database header"))
    } else if pgp::looks_like(head) {
        Some(("pgp", "OpenPGP packets"))
    } else {
        None
    }
}

/// A closer look at what the core named `id`: a file of several SSH
/// keys is a list, a PEM block labelled as a signature is one.
pub(crate) fn sig_refine(id: &str, head: &[u8]) -> Option<Hit> {
    let text = String::from_utf8_lossy(&head[..head.len().min(64 * 1024)]);
    match id {
        "sshkey" => list_kind(&text),
        "key" if text.trim_start().starts_with("-----BEGIN SSH SIGNATURE-----") => {
            Some(("sshsig", "an OpenSSH signature block"))
        }
        _ => None,
    }
}

/// A text file with no core lead: key lines behind hosts or options, a
/// PuTTY key, an RFC 4716 public key.
pub(crate) fn sig_text(text: &str) -> Option<(Hit, bool)> {
    let hit = if text.starts_with("PuTTY-User-Key-File-") {
        ("ppk", "a PuTTY key file header")
    } else if text.starts_with("---- BEGIN SSH2 PUBLIC KEY ----") {
        ("sshkey", "an SSH2 public key block")
    } else {
        list_kind(text)?
    };
    Some((hit, false))
}

/// The whole file, when it is one of this module's: a keybox, a trust
/// database, a revocation list, OpenPGP armour or packets, a PuTTY key,
/// SSH public keys — one, or a table of many. `None` is "not mine".
pub(crate) fn read(fmt: &'static Format, path: &Path, bytes: &[u8], now: i64) -> Option<Doc> {
    let doc = || fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    let tree = |found: Vec<Found>| (!found.is_empty()).then(|| seckit::tree_doc(doc(), fmt.label(), &found));
    if let Some(found) = pgp::keybox(bytes, now) {
        return tree(found);
    }
    if let Some(found) = pgp::trustdb(bytes).or_else(|| sshkey::krl(bytes)) {
        return tree(vec![found]);
    }
    let text = String::from_utf8_lossy(bytes);
    let blocks = text.matches("-----BEGIN ").count();
    if blocks > 0 {
        // Armour that is all OpenPGP's is read with its checksums; a file
        // that mixes labels goes block by block (see [`pem`]).
        return if blocks == text.matches("-----BEGIN PGP ").count() { tree(pgp::armored(&text, now)) } else { None };
    }
    if text.starts_with("PuTTY-User-Key-File-") {
        return tree(Vec::from_iter(sshkey::ppk(&text)));
    }
    let listed = match fmt.id {
        "knownhosts" => Some(true),
        "sshauth" => Some(false),
        // Several bare keys read better as rows than as a tree.
        _ => list_kind(&text).map(|hit| hit.0 == "knownhosts").or((key_lines(&text).len() > 1).then_some(false)),
    };
    if let Some(hosts) = listed {
        let (columns, rows, total) = sshkey::table(&text, hosts);
        if total > 0 {
            let what = if hosts { "known hosts" } else { "SSH public keys" };
            let summary = format!("{what} · {}", util::counted(total, "key", "keys"));
            let mut doc = doc().summary(summary).meta("keys", total.to_string());
            if total > rows.len() {
                doc = doc.note(format!("the first {} of {total} keys are listed", rows.len()));
            }
            return Some(doc.body(Body::Table { columns, rows, total, mono: false }));
        }
    }
    let keys = sshkey::ssh_keys(&text);
    if !keys.is_empty() {
        return tree(keys);
    }
    // A packet's first byte has its top bit set; DER's never has.
    let packets = fmt.id == "pgp" && bytes.first().is_some_and(|b| b & 0x80 != 0);
    if packets || pgp::looks_like(bytes) { tree(pgp::stream(bytes, now)) } else { None }
}

/// One PEM block whose `label` is this module's (`raw`: its decoded
/// bytes; `headers`: its armour headers). `None` is "not mine".
pub(crate) fn pem(label: &str, _headers: &[&str], raw: &[u8], now: i64) -> Option<Vec<Found>> {
    match label {
        _ if label.starts_with("PGP ") => Some(match pgp::stream(raw, now) {
            found if found.is_empty() => vec![Found::new("PGP block", label.to_lowercase())],
            found => found,
        }),
        "OPENSSH PRIVATE KEY" => Some(vec![sshkey::openssh_private(raw)]),
        "SSH SIGNATURE" => Some(vec![sshkey::sshsig(raw).unwrap_or_else(|| {
            Found::new("SSH signature", "not read").field("problem", "its fields do not read as a signature")
        })]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_name;

    /// Two throwaway keys `ssh-keygen` made for this test, and the
    /// fingerprints `ssh-keygen -l` prints for them.
    const ED: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEoRseH55oOUqPYbnFEU7UHKQwQ/+bPzQvgD75Ih04MT test@example.org";
    const ED_PRINT: &str = "SHA256:hU3SM1s/4TFWy+quvI40cX5RN32mDLA6BFM2thYT05g";
    const RSA: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQCr+uBNidfNZPkm80efEjKna1I1H2Wsw7KNxiNblDWIMBrSUjzYOYOVtCREPjoTDQnfcHJu+jp1g9lRcHbNTCdPFx6Jrz3m+keqZl/tuE5GlVBug8PjxtY2RWn4FFbkpB6+++1B9qmonk2OrV5HfYdxwEkVlWbnUHh9RDZFkuHsUqffMV00jVyzJ2Tjf1Z0NrYSAjMeUk1H/6fDhOn7gQjjOR2mWmtMtUADCIS4hNU6cfe6KTrfwF4/CMXRzloGDvu+zY0FmVnGQmi91YZSB3b84GGh+qFwaeX0E7nJpnnni5BivPeVxGU+NfrksjO3c0n1rTa9MSfvwaXDAVmKFx/BhTGD2p64+7xn+8PVyVAoHT3b926wX03054PzPGXk6upXhYR39EtCraoc0Ao8XV7sjopd2HOA+2vXSUdEjrblNBH/7C5uB8Nyvg0GPGSpQpEAosWcU5fj5iB6SB3VN3OlifHKSpBvS0+RuxcMmahdgt8l6VwiPouRZ3Zv74DZzGk= rsa@example.org";
    const RSA_PRINT: &str = "SHA256:hQ8MFhewZ1EyiCJAlTm7K1cSbbXltJSOMy4/rO8o7Ak";

    /// The file `name` holding `text`, detected and read as the window would.
    fn open(name: &str, text: &str) -> (String, Doc) {
        let id = detect_name(text.as_bytes(), name).format.id;
        let f = crate::scratch::file(name, text);
        (id.to_string(), crate::cert::read(&f, Some(id)).unwrap())
    }

    fn rows(doc: &Doc) -> &Vec<Vec<String>> {
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        rows
    }

    #[test]
    fn a_public_key_file_is_one_key_and_a_list_is_a_table() {
        let (id, doc) = open("id_ed25519.pub", &format!("{ED}\n"));
        assert_eq!((id.as_str(), doc.summary.as_str()), ("sshkey", "SSH public key · Ed25519"));
        assert!(doc.meta.iter().any(|m| m.k == "fingerprint" && m.v == ED_PRINT), "{:?}", doc.meta);
        // Options before a key: an authorized_keys, whatever it is called.
        let text = format!("# mine\ncommand=\"/bin/date\",no-pty {ED}\n{RSA}\n");
        let (id, doc) = open("keys.txt", &text);
        assert_eq!((id.as_str(), doc.summary.as_str()), ("sshauth", "SSH public keys · 2 keys"));
        assert_eq!(rows(&doc)[0], ["command=\"/bin/date\",no-pty", "Ed25519", "256", ED_PRINT, "test@example.org"]);
        assert_eq!(rows(&doc)[1][1..4], ["RSA 3072-bit", "3072", RSA_PRINT]);
        // Bare keys under the file's own name are the same table.
        let (id, doc) = open("authorized_keys", &format!("{ED}\n{RSA}\n"));
        assert_eq!((id.as_str(), rows(&doc).len()), ("sshkey", 2));
    }

    #[test]
    fn known_hosts_say_their_hosts_and_that_a_hashed_one_is_hashed() {
        let (kind, blob) = ED.split_once(' ').map(|(k, rest)| (k, rest.split(' ').next().unwrap())).unwrap();
        let text = format!(
            "host.example.org,192.0.2.1 {kind} {blob}\n@cert-authority *.example.org {kind} {blob}\n\
             |1|8fM3z1qvPQFq1yqXEw0o3T0ZC2U=|Zp3wWb5cO2nJwS9k1eHq7m4yX8A= {kind} {blob}\n"
        );
        let (id, doc) = open("known_hosts", &text);
        assert_eq!((id.as_str(), doc.summary.as_str()), ("knownhosts", "known hosts · 3 keys"));
        let rows = rows(&doc);
        assert_eq!(rows[0][..5], ["", "host.example.org,192.0.2.1", "Ed25519", "256", ED_PRINT]);
        assert_eq!(rows[1][..2], ["@cert-authority", "*.example.org"]);
        assert_eq!(rows[2][1], "hashed host");
        assert!(!format!("{rows:?}").contains("8fM3z1qv"), "a hashed host's salt and hash are not shown");
    }

    /// A PuTTY key, by its first line: its lock, its public part's
    /// fingerprint — and neither its private lines nor its MAC.
    #[test]
    fn a_putty_key_withholds_its_private_lines() {
        let blob = ED.split(' ').nth(1).unwrap();
        let text = format!(
            "PuTTY-User-Key-File-3: ssh-ed25519\nEncryption: aes256-cbc\nComment: test@example.org\nPublic-Lines: 2\n\
             {}\n{}\nKey-Derivation: Argon2id\nArgon2-Memory: 8192\nArgon2-Passes: 13\nArgon2-Parallelism: 1\n\
             Argon2-Salt: 0f1e2d3c4b5a69788796a5b4c3d2e1f0\nPrivate-Lines: 1\nU0VDUkVUU0VDUkVUU0VDUkVU\n\
             Private-MAC: 5ec4e75ec4e75ec4e75ec4e75ec4e75ec4\n",
            &blob[..64],
            &blob[64..]
        );
        let (id, doc) = open("key.ppk", &text);
        assert_eq!((id.as_str(), doc.summary.as_str()), ("ppk", "PuTTY private key · Ed25519"));
        let said = serde_json::to_string(&doc).unwrap();
        assert!(said.contains(ED_PRINT) && said.contains("Argon2id") && said.contains("withheld"), "{said}");
        for secret in ["U0VDUkVU", "SECRET", "5ec4e7", "0f1e2d3c"] {
            assert!(!said.contains(secret), "{secret} is shown: {said}");
        }
    }

    #[test]
    fn binaries_and_blocks_are_named_by_what_they_are() {
        // A version 4 Ed25519 public key packet, then a user.
        let key =
            [&[0xc6, 51, 4, 0, 0, 0, 1, 22, 9][..], &[0x2b, 6, 1, 4, 1, 0xda, 0x47, 0x0f, 1, 1, 7, 0x40], &[7; 32]]
                .concat();
        let packets = [&key[..], &[0xcd, 3], b"Ada"].concat();
        assert_eq!(sig_magic(&packets).map(|h| h.0), Some("pgp"));
        assert_eq!(sig_magic(b"\x80plain bytes that only start like a packet"), None);
        assert_eq!(sig_magic(&[&[0u8; 8][..], b"KBXf"].concat()).map(|h| h.0), Some("kbx"));
        assert_eq!(sig_magic(b"SSHKRL\n\0\0\0\0\x01").map(|h| h.0), Some("sshkrl"));
        let block = "-----BEGIN SSH SIGNATURE-----\nU1NIU0lH\n-----END SSH SIGNATURE-----\n";
        assert_eq!(sig_refine("key", block.as_bytes()).map(|h| h.0), Some("sshsig"));
        assert_eq!(sig_refine("key", b"-----BEGIN PRIVATE KEY-----\n"), None);
        assert_eq!(sig_text("---- BEGIN SSH2 PUBLIC KEY ----\n").map(|h| h.0.0), Some("sshkey"));
        // What is not this module's falls through.
        let f = crate::scratch::file("a.pem", "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n");
        let fmt = crate::registry::by_id("pem").unwrap();
        assert!(read(fmt, &f, &std::fs::read(&*f).unwrap(), 0).is_none());
        for cut in 0..packets.len() {
            sig_magic(&packets[..cut]);
            read(fmt, &f, &packets[..cut], 0);
        }
    }
}
