//! Tokens (`token.rs`) and encrypted containers (`cryptfs.rs`): what is
//! neither an X.509 structure nor a PGP or SSH key. This module is their
//! door: what the detector asks, what a whole file of theirs reads as,
//! and which PEM labels are theirs.

use crate::registry::Format;
use crate::schema::Doc;
use crate::seckit::{self, Found};
use crate::sig::Hit;
use crate::{cryptfs, token, util};
use serde_json::Value;
use std::path::Path;

/// The most JSON parsed to tell what a document is.
const JSON_CAP: usize = 4 * 1024 * 1024;

/// A container's id as the registry knows it, and why.
fn container(kind: &str) -> Option<Hit> {
    Some(match kind {
        "luks" => ("luks", "LUKS header"),
        "kdb" => ("kdb", "KeePass 1 header"),
        "kdbx" => ("kdbx", "KeePass header"),
        "opensslenc" => ("opensslenc", "OpenSSL salted header"),
        "age" => ("age", "age header"),
        "psafe3" => ("psafe3", "Password Safe header"),
        "aescrypt" => ("aescrypt", "AES Crypt header"),
        _ => return None,
    })
}

/// The JSON document `text` is, when it is one and small enough to ask.
fn json(text: &str) -> Option<Value> {
    let t = text.trim_start();
    (t.starts_with('{') && t.len() <= JSON_CAP).then(|| serde_json::from_str(t).ok())?
}

/// What a JSON document of this module's is.
fn json_kind(v: &Value) -> Option<Hit> {
    if cryptfs::is_gocryptfs(v) {
        return Some(("gocryptfs", "a gocryptfs configuration's keys"));
    }
    Some(match token::json_kind(v)? {
        "sigstore" => ("sigstore", "a Sigstore bundle's media type"),
        "dsse" => ("dsse", "a signed envelope's payload and signatures"),
        "jwk" => ("jwk", "a JSON Web Key's members"),
        "jwks" => ("jwks", "a set of JSON Web Keys"),
        _ => ("jwt", "a JSON Web Signature or Encryption"),
    })
}

/// Whether `text` is `openssl enc -a` output: base64 that opens with
/// `Salted__`, and nothing else.
fn salted_base64(text: &str) -> bool {
    text.starts_with("U2FsdGVkX1") && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=\r\n".contains(&b))
}

/// By signature, when no core signature matched (see `sig/sec.rs`).
pub(crate) fn sig_magic(head: &[u8]) -> Option<Hit> {
    cryptfs::magic(head).and_then(container)
}

/// A closer look at what the core named `id`: a JSON document that is a
/// key, a token or a configuration; an armoured age file.
pub(crate) fn sig_refine(id: &str, head: &[u8]) -> Option<Hit> {
    let text = String::from_utf8_lossy(head);
    match id {
        "json" => json_kind(&json(&text)?),
        "key" if text.trim_start().starts_with("-----BEGIN AGE ENCRYPTED FILE-----") => {
            Some(("age", "an armoured age file"))
        }
        _ => None,
    }
}

/// A text file with no core lead: a compact token, age keys, an
/// `openssl enc` file in base64.
pub(crate) fn sig_text(text: &str) -> Option<(Hit, bool)> {
    let hit = if token::is_compact(text) {
        ("jwt", "a compact token: a JOSE header, then its parts")
    } else if token::is_paseto(text) {
        ("paseto", "a PASETO's version and purpose")
    } else if salted_base64(text) {
        ("opensslenc", "OpenSSL salted header, in base64")
    } else if cryptfs::age_keys(text).is_some() {
        ("agekey", "age keys, one per line")
    } else {
        return None;
    };
    Some((hit, false))
}

/// The whole file, when its content is one of this module's. `None` is
/// "not mine" — whatever the file is named.
pub(crate) fn read(fmt: &'static Format, path: &Path, bytes: &[u8], now: i64) -> Option<Doc> {
    let found: Vec<Found> = match cryptfs::magic(bytes) {
        Some("luks") => cryptfs::luks(bytes)?,
        Some(kind) => Vec::from_iter(match kind {
            "kdb" => cryptfs::kdb(bytes),
            "kdbx" => cryptfs::kdbx(bytes),
            "opensslenc" => cryptfs::openssl_enc(bytes, false),
            "age" => cryptfs::age(bytes, false),
            "psafe3" => cryptfs::psafe3(bytes),
            "aescrypt" => cryptfs::aescrypt(bytes),
            _ => None,
        }),
        None => {
            let text = std::str::from_utf8(bytes).ok()?;
            if token::is_compact(text) {
                token::compact(text, now)?
            } else if token::is_paseto(text) {
                token::paseto(text, now)?
            } else if salted_base64(text) {
                vec![cryptfs::openssl_enc(&seckit::unb64(text)?, true)?]
            } else if let Some(v) = json(text) {
                match json_kind(&v)?.0 {
                    "gocryptfs" => vec![cryptfs::gocryptfs(&v)?],
                    "sigstore" => token::sigstore(&v, now)?,
                    "dsse" => token::dsse(&v)?,
                    "jwk" | "jwks" => token::web_keys(&v, now)?,
                    _ => token::json_token(&v, now)?,
                }
            } else {
                vec![cryptfs::age_keys(text)?]
            }
        }
    };
    let doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    (!found.is_empty()).then(|| seckit::tree_doc(doc, fmt.label(), &found))
}

/// One PEM block whose `label` is this module's (`raw`: its decoded
/// bytes; `headers`: its armour headers). `None` is "not mine".
pub(crate) fn pem(label: &str, _headers: &[&str], raw: &[u8], _now: i64) -> Option<Vec<Found>> {
    (label == "AGE ENCRYPTED FILE").then(|| Vec::from_iter(cryptfs::age(raw, true)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_name;

    /// The file `name` holding `bytes`, detected and read as the window
    /// would: its format id and everything its document says, as JSON.
    fn open(name: &str, bytes: &[u8]) -> (String, String) {
        let id = detect_name(bytes, name).format.id;
        let f = crate::scratch::file(name, bytes);
        let doc = crate::cert::read(&f, Some(id)).unwrap();
        (id.to_string(), serde_json::to_string(&doc).unwrap())
    }

    fn b64(v: &str) -> String {
        seckit::b64url(v.as_bytes())
    }

    /// A token under any name is a token: its claims are read, its
    /// signature is sized and never shown.
    #[test]
    fn a_token_is_told_by_its_shape_and_its_signature_is_withheld() {
        let signature = seckit::b64url(&[0xA5; 32]);
        let token = format!(
            "{}.{}.{signature}",
            b64(r#"{"alg":"HS256","typ":"JWT"}"#),
            b64(r#"{"sub":"alice","exp":4102444800}"#)
        );
        let (id, said) = open("token.txt", token.as_bytes());
        assert_eq!(id, "jwt");
        assert!(
            said.contains("alice") && said.contains("2100-01-01 00:00:00 UTC") && said.contains("not verified"),
            "{said}"
        );
        assert!(!said.contains(&signature) && !said.contains("a5a5"), "{said}");
        // Words with dots are no token.
        assert!(sig_text("eyJ.not.a.token").is_none() && sig_text("v1.2.3 released").is_none());
    }

    /// A private web key in a `.json` file: named for what it is, its
    /// private members withheld.
    #[test]
    fn a_web_key_and_a_folder_config_are_told_from_plain_json() {
        let d = "jpsQnnGQmL-YBIffH1136cspYG6-0iY7X1fCE9-E9LI";
        let key = format!(
            r#"{{"kty":"EC","crv":"P-256","x":"f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU","y":"x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0","d":"{d}"}}"#
        );
        let (id, said) = open("key.json", key.as_bytes());
        assert_eq!(id, "jwk");
        assert!(said.contains("EC P-256") && said.contains("withheld") && !said.contains(d), "{said}");
        let conf = r#"{"Creator":"gocryptfs v2.4.0","EncryptedKey":"U0VDUkVUS0VZU0VDUkVUS0VZ","ScryptObject":{"Salt":"U0FMVA==","N":65536,"R":8,"P":1,"KeyLen":32},"Version":2}"#;
        let (id, said) = open("gocryptfs.conf", conf.as_bytes());
        assert_eq!(id, "gocryptfs");
        assert!(said.contains("65536") && !said.contains("U0VDUkVU"), "{said}");
        // Any other JSON stays JSON.
        assert!(sig_refine("json", br#"{"name":"x","keys":[1,2]}"#).is_none());
    }

    #[test]
    fn containers_are_named_by_their_headers() {
        let mut luks = vec![0u8; 4096];
        luks[..8].copy_from_slice(b"LUKS\xba\xbe\x00\x01");
        luks[8..11].copy_from_slice(b"aes");
        luks[40..51].copy_from_slice(b"xts-plain64");
        luks[72..78].copy_from_slice(b"sha256");
        let (id, said) = open("disk.img", &luks);
        assert_eq!(id, "luks");
        assert!(said.contains("aes-xts-plain64") && said.contains("only its header is read"), "{said}");
        // `openssl enc -a`: base64 of `Salted__`, a salt and ciphertext.
        let enc = seckit::b64(&[&b"Salted__"[..], &[1, 2, 3, 4, 5, 6, 7, 8], &[0xEE; 32]].concat());
        let (id, said) = open("backup.enc", format!("{enc}=\n").as_bytes());
        assert_eq!(id, "opensslenc");
        assert!(said.contains("0102030405060708") && said.contains("does not record"), "{said}");
        // age, armoured: the PEM block's label says it.
        let age = b"age-encryption.org/v1\n-> X25519 abc\nwrapped\n--- mac\npayload";
        let block =
            format!("-----BEGIN AGE ENCRYPTED FILE-----\n{}\n-----END AGE ENCRYPTED FILE-----\n", seckit::b64(age));
        let (id, said) = open("secret.txt", block.as_bytes());
        assert_eq!(id, "age");
        assert!(said.contains("X25519") && !said.contains("wrapped\""), "{said}");
        // An identity file: the key is withheld.
        let secret = "AGE-SECRET-KEY-1QQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQ";
        let (id, said) = open("key.txt", format!("# created: 2026-01-01T00:00:00Z\n{secret}\n").as_bytes());
        assert_eq!(id, "agekey");
        assert!(said.contains("withheld") && !said.contains("QQQQ"), "{said}");
        // Cut anywhere: named or not, never a panic.
        for end in 0..luks.len().min(700) {
            sig_magic(&luks[..end]);
            sig_text(&block[..end.min(block.len())]);
            sig_refine("json", &luks[..end]);
        }
    }
}
