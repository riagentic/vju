//! Java key stores (JKS and JCEKS) read without their password: every
//! entry's alias, kind and date, and its certificates, which the store
//! keeps in the clear. A private key stays encrypted under its own
//! password and is sized, never shown.

use crate::cert::{der, when};
use crate::seckit::{Found, withheld};
use crate::util;

/// The most entries, and certificates of one entry, listed.
const ENTRIES: usize = 500;
const CHAIN: usize = 32;

/// A reader over the store's bytes: big-endian numbers, length-prefixed
/// fields, every step checked.
struct Cur<'a>(&'a [u8]);

impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u16(&mut self) -> Option<usize> {
        self.take(2).map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
    }

    fn u32(&mut self) -> Option<usize> {
        self.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take(8).and_then(|b| b.try_into().ok()).map(u64::from_be_bytes)
    }

    /// Java's `writeUTF`: two bytes of length, then the text.
    fn utf(&mut self) -> Option<String> {
        let n = self.u16()?;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }

    /// One certificate: its type (from version 2), then its bytes.
    fn certificate(&mut self, version: usize) -> Option<&'a [u8]> {
        if version == 2 {
            self.utf()?;
        }
        let n = self.u32()?;
        self.take(n)
    }
}

/// `f` with one certificate under its last field: who it is for, until
/// when, its fingerprint.
fn certificate(f: Found, bytes: &[u8], now: i64) -> Found {
    match der(bytes, now) {
        Some(cert) if cert.kind == "certificate" => {
            let f = f.sub("certificate", cert.get("subject")).at(2, "issuer", cert.get("issuer"));
            f.at(2, "valid to", cert.get("valid to")).at(2, "SHA-256", cert.get("SHA-256"))
        }
        _ => f.sub("certificate", format!("not read ({})", util::size(bytes.len() as u64))),
    }
}

/// A JKS (`FEEDFEED`) or JCEKS (`CECECECE`) store: the store itself, then
/// each entry. `None` when the bytes are neither.
pub(crate) fn read(b: &[u8], now: i64) -> Option<Vec<Found>> {
    let kind = match b.get(..4)? {
        [0xfe, 0xed, 0xfe, 0xed] => "JKS",
        [0xce, 0xce, 0xce, 0xce] => "JCEKS",
        _ => return None,
    };
    let mut c = Cur(&b[4..]);
    let (version, count) = (c.u32()?, c.u32()?);
    if !(1..=2).contains(&version) {
        return None;
    }
    let mut out = Vec::new();
    let mut stopped = None;
    for _ in 0..count.min(ENTRIES) {
        let mut entry = || -> Option<Found> {
            let (tag, alias, made) = (c.u32()?, c.utf()?, c.u64()?);
            let made = when(now, (made / 1000) as i64);
            match tag {
                1 => {
                    let key = c.u32().and_then(|n| c.take(n))?;
                    let mut f = Found::new("private key entry", alias)
                        .field("created", made)
                        .field("private key", format!("encrypted under its own password: {}", withheld(key.len())));
                    let chain = c.u32()?;
                    f = f.field("certificate chain", util::counted(chain, "certificate", "certificates"));
                    for i in 0..chain {
                        let cert = c.certificate(version)?;
                        if i < CHAIN {
                            f = certificate(f, cert, now);
                        }
                    }
                    Some(f)
                }
                2 => {
                    let cert = c.certificate(version)?;
                    let f = Found::new("trusted certificate entry", alias).field("created", made);
                    Some(certificate(f.field("trusts", "1 certificate"), cert, now))
                }
                // A JCEKS secret key is a serialized Java object: its
                // length is not written, so nothing after it can be found.
                _ => {
                    stopped = Some(format!(
                        "the entry {alias} is a secret key, sealed as a Java object: it and what follows it are not read"
                    ));
                    Some(
                        Found::new("secret key entry", alias)
                            .field("created", made)
                            .field("secret key", "sealed under its password: withheld"),
                    )
                }
            }
        };
        match entry() {
            Some(f) => out.push(f),
            None => {
                stopped.get_or_insert("the store is cut short: the entries before the cut are listed".to_string());
                break;
            }
        }
        if stopped.is_some() {
            break;
        }
    }
    let mut store = Found::new("Java key store", util::counted(count, "entry", "entries"))
        .field("format", format!("{kind}, version {version}"))
        .field("entries", count.to_string())
        .field("integrity", "a SHA-1 over the store and its password: not checked")
        .note("read without its password: certificates are in the clear, private keys stay encrypted");
    if count > ENTRIES {
        store = store.note(format!("the first {ENTRIES} entries are listed"));
    }
    if let Some(why) = stopped {
        store = store.note(why);
    }
    out.insert(0, store);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cert::tests::{NOW, certificate as cert};

    fn utf(s: &str) -> Vec<u8> {
        [&(s.len() as u16).to_be_bytes()[..], s.as_bytes()].concat()
    }

    fn sized(b: &[u8]) -> Vec<u8> {
        [&(b.len() as u32).to_be_bytes()[..], b].concat()
    }

    /// A version 2 store: a private key with a chain of one, then a
    /// trusted certificate.
    fn store() -> Vec<u8> {
        let der = cert("Root", "example.org", "300101000000Z", false);
        let x509 = [utf("X.509"), sized(&der)].concat();
        let made = 1_700_000_000_000u64.to_be_bytes();
        [
            &[0xfe, 0xed, 0xfe, 0xed, 0, 0, 0, 2, 0, 0, 0, 2][..],
            &[0, 0, 0, 1],
            &utf("leaf"),
            &made,
            &sized(&[0xA5; 40]),
            &[0, 0, 0, 1],
            &x509,
            &[0, 0, 0, 2],
            &utf("root"),
            &made,
            &x509,
            &[0x11; 20],
        ]
        .concat()
    }

    #[test]
    fn a_keystore_lists_its_entries_and_withholds_its_keys() {
        let found = read(&store(), NOW).unwrap();
        assert_eq!((found[0].title.as_str(), found[0].get("format")), ("2 entries", "JKS, version 2"));
        let key = &found[1];
        assert_eq!((key.kind.as_str(), key.title.as_str()), ("private key entry", "leaf"));
        assert_eq!(key.get("private key"), "encrypted under its own password: withheld (40 bytes)");
        assert_eq!(key.get("certificate"), "O=Sample, CN=example.org");
        assert!(key.get("created").starts_with("2023-11-14 22:13:20 UTC"), "{key:?}");
        assert_eq!((found[2].kind.as_str(), found[2].title.as_str()), ("trusted certificate entry", "root"));
        assert_eq!(found[2].get("SHA-256").len(), 95);
        assert!(!format!("{found:?}").contains("a5a5"), "an encrypted key is a size");
        // Cut anywhere: the entries before the cut, a note, never a panic.
        let whole = store();
        for end in 0..whole.len() {
            read(&whole[..end], NOW);
        }
        let cut = read(&whole[..whole.len() - 60], NOW).unwrap();
        assert!(cut.len() == 2 && cut[0].notes.iter().any(|n| n.contains("cut short")), "{cut:?}");
        assert!(read(b"\xfe\xed\xfe\xed\0\0\0\x09\0\0\0\0", NOW).is_none(), "an unknown version is no store");
    }
}
