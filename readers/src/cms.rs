//! CMS (PKCS#7) by its content type: signed data — a bundle of
//! certificates, or a signature with its signers — and enveloped or
//! encrypted data with its recipients. A description: no signature is
//! verified, nothing is decrypted.

use crate::cert::{Tlv, algorithm, children, count, inside, name, named, octets, oid, serial, time, when};
use crate::seckit::{Found, WITHHELD, hex};
use crate::util;

/// The most signers, recipients and certificates one structure lists.
const LIST: usize = 64;

/// Who a signer or a recipient is: the subject of the certificate among
/// `certs` that its issuer and serial number name, else that issuer and
/// number, or the certificate's key identifier.
fn who(id: Tlv<'_>, certs: &[Tlv<'_>]) -> String {
    match (id.tag, &children(id.body)[..]) {
        (0x30, [issuer, number, ..]) => {
            let title = |n: Tlv<'_>| {
                let (whole, common) = name(n);
                if common.is_empty() { whole } else { common }
            };
            // A certificate's own fields: [version], serial, algorithm,
            // issuer, validity, subject.
            let holder = certs.iter().find_map(|c| {
                let tbs = children(children(c.body).first()?.body);
                let f = tbs.get(usize::from(tbs.first()?.tag == 0xa0)..)?;
                let (subject, same) = (*f.get(4)?, f.first()?.body == number.body && f.get(2)?.raw == issuer.raw);
                same.then(|| title(subject))
            });
            let by = format!("certificate {} issued by {}", serial(*number), title(*issuer));
            match holder {
                Some(subject) => format!("{subject} ({by})"),
                None => by,
            }
        }
        (0x80, _) => format!("the holder of key {}", hex(id.body, ":")),
        _ => "not named".into(),
    }
}

/// A ContentInfo: `kind` its content type, `wrapped` the `[0]` holding
/// the content. After a signed data's own lines, the certificates it
/// carries (`depth` counts structures inside structures).
pub(crate) fn content(kind: Tlv<'_>, wrapped: Tlv<'_>, now: i64, depth: usize) -> Vec<Found> {
    let Some(body) = inside(wrapped).filter(|b| b.tag == 0x30) else { return Vec::new() };
    let parts = children(body.body);
    match oid(kind.body).as_str() {
        "1.2.840.113549.1.7.2" => signed(&parts, now, depth),
        "1.2.840.113549.1.7.3" => vec![enveloped(&parts)],
        "1.2.840.113549.1.7.6" => {
            let found = Found::new("CMS encrypted data", "under a key agreed elsewhere");
            vec![parts.iter().find(|p| p.tag == 0x30).map_or(found.clone(), |info| encrypted(found, *info))]
        }
        "1.2.840.113549.1.7.1" => vec![
            Found::new("CMS data", util::size(body.body.len() as u64))
                .field("content", "plain data, neither signed nor encrypted"),
        ],
        _ => vec![Found::new("CMS content", named(kind.body)).field("size", util::size(body.raw.len() as u64))],
    }
}

/// What a signed attribute says, for the ones a person reads.
fn attribute(attr: Tlv<'_>, now: i64) -> Option<(&'static str, String)> {
    let [id, values, ..] = children(attr.body)[..] else { return None };
    let value = children(values.body).into_iter().next()?;
    match oid(id.body).as_str() {
        "1.2.840.113549.1.9.5" => Some(("signing time", when(now, time(value)?))),
        "1.2.840.113549.1.9.3" => Some(("content type", named(value.body))),
        "1.2.840.113549.1.9.4" => Some(("message digest", hex(value.body, ":"))),
        _ => None,
    }
}

/// SignedData: version, digest algorithms, the content, `[0]`
/// certificates, `[1]` revocation lists, the signers.
fn signed(parts: &[Tlv<'_>], now: i64, depth: usize) -> Vec<Found> {
    let sets: Vec<&Tlv> = parts.iter().filter(|p| p.tag == 0x31).collect();
    let signers = sets.last().filter(|_| sets.len() >= 2).map(|s| children(s.body)).unwrap_or_default();
    let certs = parts.iter().find(|p| p.tag == 0xa0).map(|c| children(c.body)).unwrap_or_default();
    let crls = parts.iter().find(|p| p.tag == 0xa1).map_or(0, |c| count(c.body));
    let info = parts.iter().find(|p| p.tag == 0x30).map(|i| children(i.body)).unwrap_or_default();
    let carried = info.get(1).and_then(|c| inside(*c)).map(|c| octets(c).len());
    let mut found = if signers.is_empty() {
        Found::new("PKCS#7 bundle", util::counted(certs.len(), "certificate", "certificates"))
    } else {
        let first = children(signers[0].body).get(1).map_or("not named".to_string(), |id| who(*id, &certs));
        let more = if signers.len() > 1 { format!(" and {} more", signers.len() - 1) } else { String::new() };
        Found::new("CMS signed data", format!("signed by {first}{more}"))
    };
    if let Some(kind) = info.first() {
        found = found.field("content type", named(kind.body));
    }
    if !signers.is_empty() {
        found = found.field(
            "content",
            match carried {
                Some(n) => format!("carried inside, {}", util::size(n as u64)),
                None => "detached: the signed data is in another file".into(),
            },
        );
        let digests: Vec<String> =
            sets.first().map(|s| children(s.body).iter().map(|a| algorithm(*a)).collect()).unwrap_or_default();
        found = found.field("digest algorithms", digests.join(", "));
    }
    for signer in signers.iter().take(LIST) {
        let s = children(signer.body);
        let Some(id) = s.get(1) else { continue };
        found = found.field("signer", who(*id, &certs));
        let algorithms: Vec<String> = s.iter().skip(2).filter(|p| p.tag == 0x30).map(|a| algorithm(*a)).collect();
        if let [digest, signature, ..] = &algorithms[..] {
            found = found.sub("digest", digest.clone()).sub("signature algorithm", signature.clone());
        }
        for attr in s.iter().find(|p| p.tag == 0xa0).map(|a| children(a.body)).unwrap_or_default() {
            if let Some((k, v)) = attribute(attr, now) {
                found = found.sub(k, v);
            }
        }
        if let Some(sig) = s.iter().find(|p| p.tag == 0x04) {
            found = found.sub("signature", format!("{}, not verified", util::counted(sig.body.len(), "byte", "bytes")));
        }
    }
    found = found.field("certificates", certs.len().to_string());
    if crls > 0 {
        found = found.field("revocation lists", crls.to_string());
    }
    if !signers.is_empty() {
        found = found.note("the signature is described, not verified");
    }
    let mut out = vec![found];
    if depth < 2 {
        out.extend(
            certs.iter().take(LIST).filter_map(|c| crate::cert::der_all(c.raw, now, depth + 1).into_iter().next()),
        );
    }
    out
}

/// `found` with what an EncryptedContentInfo says: the content's type,
/// the cipher, and how much ciphertext there is.
fn encrypted(mut found: Found, info: Tlv<'_>) -> Found {
    let parts = children(info.body);
    if let Some(kind) = parts.first().filter(|k| k.tag == 0x06) {
        found = found.field("content type", named(kind.body));
    }
    if let Some(cipher) = parts.get(1).filter(|c| c.tag == 0x30) {
        found = found.field("content encryption", algorithm(*cipher));
    }
    let size = parts.iter().find(|p| p.tag & 0x1f == 0 && p.tag & 0x80 != 0).map(|c| octets(*c).len());
    found.field(
        "content",
        match size {
            Some(n) => format!("{WITHHELD}: {} encrypted", util::size(n as u64)),
            None => "encrypted, in another file".into(),
        },
    )
}

/// EnvelopedData: version, `[0]` originator, the recipients, the
/// encrypted content.
fn enveloped(parts: &[Tlv<'_>]) -> Found {
    let recipients = parts.iter().find(|p| p.tag == 0x31).map(|r| children(r.body)).unwrap_or_default();
    let mut found =
        Found::new("CMS encrypted data", format!("for {}", util::counted(recipients.len(), "recipient", "recipients")));
    for r in recipients.iter().take(LIST) {
        let fields = children(r.body);
        let key = fields.iter().filter(|p| p.tag == 0x30).nth(usize::from(r.tag == 0x30)).map(|a| algorithm(*a));
        found = match r.tag {
            // Key transport: the content key encrypted to a certificate's key.
            0x30 => found.field("recipient", fields.get(1).map_or("not named".to_string(), |id| who(*id, &[]))),
            0xa1 => found.field("recipient", "by key agreement"),
            0xa2 => found.field("recipient", "by a shared key-encryption key"),
            0xa3 => found.field("recipient", "by a password"),
            _ => found.field("recipient", "of another kind"),
        };
        if let Some(key) = key.filter(|_| r.tag == 0x30) {
            found = found.sub("key encryption", key);
        }
    }
    match parts.iter().find(|p| p.tag == 0x30) {
        Some(info) => encrypted(found, *info),
        None => found,
    }
}

#[cfg(test)]
mod tests {
    use crate::cert::der_all;
    use crate::cert::tests::{NOW, certificate, dn, el, seq, under};

    const SIGNED: [u8; 9] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 2];
    const DATA: [u8; 9] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1];
    const SHA256: [u8; 9] = [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 1];
    const RSA: [u8; 9] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1];

    fn alg(oid: &[u8]) -> Vec<u8> {
        seq(&[el(0x06, oid)])
    }

    /// Signed data over detached content: `signers` of them, each the
    /// holder of the test certificate (serial 01:ab, issued by Root).
    fn signed_data(signers: usize) -> Vec<u8> {
        let cert = certificate("Root", "example.org", "300101000000Z", false);
        let time =
            seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 5]), el(0x31, &el(0x17, b"240101000000Z"))]);
        let signer = seq(&[
            el(0x02, &[1]),
            seq(&[dn("Root"), el(0x02, &[0x01, 0xab])]),
            alg(&SHA256),
            el(0xa0, &time),
            alg(&RSA),
            el(0x04, &[0xA5; 64]),
        ]);
        let body = seq(&[
            el(0x02, &[1]),
            el(0x31, &alg(&SHA256)),
            seq(&[el(0x06, &DATA)]),
            el(0xa0, &cert),
            el(0x31, &vec![signer; signers].concat()),
        ]);
        seq(&[el(0x06, &SIGNED), el(0xa0, &body)])
    }

    #[test]
    fn a_signature_names_its_signer_by_the_certificate_it_carries() {
        let found = der_all(&signed_data(1), NOW, 0);
        let f = &found[0];
        assert_eq!(f.kind, "CMS signed data");
        assert_eq!(f.title, "signed by example.org (certificate 01:ab issued by Root)");
        assert_eq!(f.get("content"), "detached: the signed data is in another file");
        let signer = under(f, "signer");
        assert!(
            signer.contains(&"digest=SHA-256".to_string()) && signer.contains(&"signature algorithm=RSA".to_string())
        );
        assert!(signer.iter().any(|l| l.starts_with("signing time=2024-01-01 00:00:00 UTC")), "{signer:?}");
        // The signature is sized, never shown; the certificate follows as its own thing.
        assert!(
            signer.contains(&"signature=64 bytes, not verified".to_string()) && !format!("{found:?}").contains("a5a5")
        );
        assert_eq!((found[1].kind.as_str(), found[1].title.as_str()), ("certificate", "example.org"));
        // No signer: a bundle of certificates.
        let found = der_all(&signed_data(0), NOW, 0);
        assert_eq!(
            (found[0].kind.as_str(), found[0].title.as_str(), found.len()),
            ("PKCS#7 bundle", "1 certificate", 2)
        );
    }

    #[test]
    fn an_encrypted_message_names_its_recipients_and_its_cipher() {
        let aes = [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 42];
        let recipient = seq(&[el(0x02, &[0]), seq(&[dn("Root"), el(0x02, &[7])]), alg(&RSA), el(0x04, &[9; 32])]);
        let info = seq(&[el(0x06, &DATA), seq(&[el(0x06, &aes), el(0x04, &[0; 16])]), el(0x80, &[0x5A; 48])]);
        let body = seq(&[el(0x02, &[0]), el(0x31, &recipient), info]);
        let der = seq(&[el(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 3]), el(0xa0, &body)]);
        let found = der_all(&der, NOW, 0);
        let f = &found[0];
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("CMS encrypted data", "for 1 recipient"));
        assert_eq!(f.get("recipient"), "certificate 07 issued by Root");
        assert_eq!((f.get("key encryption"), f.get("content encryption")), ("RSA", "AES-256-CBC"));
        assert_eq!(f.get("content"), "withheld: 48 B encrypted");
        assert!(!format!("{found:?}").contains("5a5a"));
        // Cut anywhere: less, or nothing — never a panic.
        for end in 0..der.len() {
            der_all(&der[..end], NOW, 0);
            der_all(&signed_data(2)[..end.min(200)], NOW, 0);
        }
    }
}
