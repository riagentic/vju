//! What the certificate, key and container readers share: the one shape
//! a found thing is told in, the tree a file's findings become, the
//! digests fingerprints are made of, and the word a secret is replaced by.
//! Nothing here reads a file.

use crate::schema::{Body, Doc, Node};

/// What stands where a secret would: a private key's numbers, a
/// password, a hash of one, a seed, a preshared or session key. A view
/// says the secret's kind and size and this word — never its bytes.
pub(crate) const WITHHELD: &str = "withheld";

/// `withheld (32 bytes)`: a secret of `bytes` bytes, not shown.
pub(crate) fn withheld(bytes: usize) -> String {
    format!("{WITHHELD} ({})", crate::util::counted(bytes, "byte", "bytes"))
}

/// One thing a file holds — a certificate, a key, a signature — and its
/// lines for the tree.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Found {
    /// `certificate`, `private key`, … — counted in the summary.
    pub kind: String,
    /// The one line that names it: a subject, a key's algorithm.
    pub title: String,
    /// Its fields in reading order: how deep under it (0: its own), the
    /// key, the value.
    pub fields: Vec<(u8, String, String)>,
    /// What a person should be told beside it (expired, self-signed).
    pub notes: Vec<String>,
}

impl Found {
    pub fn new(kind: impl Into<String>, title: impl Into<String>) -> Self {
        Self { kind: kind.into(), title: title.into(), ..Self::default() }
    }

    /// A field of its own.
    pub fn field(self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.at(0, k, v)
    }

    /// A field under the last field (a part of an extension, of a bag).
    pub fn sub(self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.at(1, k, v)
    }

    /// A field `depth` levels under it.
    pub fn at(mut self, depth: u8, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.fields.push((depth, k.into(), v.into()));
        self
    }

    pub fn note(mut self, why: impl Into<String>) -> Self {
        self.notes.push(why.into());
        self
    }

    /// The first field keyed `k`, at any depth (`""` when it has none).
    pub fn get(&self, k: &str) -> &str {
        self.fields.iter().find(|f| f.1 == k).map_or("", |f| f.2.as_str())
    }
}

/// `doc` filled from what its file holds: a summary that counts the
/// kinds (one thing alone names itself), the first thing's own fields
/// as metadata, every note, and the tree — each thing, its fields under it.
pub(crate) fn tree_doc(mut doc: Doc, label: &str, found: &[Found]) -> Doc {
    let Some(first) = found.first() else { return doc };
    let mut kinds: Vec<(&str, usize)> = Vec::new();
    for f in found {
        match kinds.iter_mut().find(|(k, _)| *k == f.kind) {
            Some((_, n)) => *n += 1,
            None => kinds.push((&f.kind, 1)),
        }
    }
    let said = |kinds: &[(&str, usize)]| {
        kinds
            .iter()
            .map(|(k, n)| if *n == 1 { (*k).to_string() } else { format!("{n} {k}s") })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let counted = said(&kinds);
    // A kind the label already says (a `PKCS#7 bundle` holding a PKCS#7
    // bundle and its certificates) is said once.
    let lower = label.to_lowercase();
    let beside: Vec<_> = kinds.iter().copied().filter(|(k, n)| *n > 1 || !lower.contains(&k.to_lowercase())).collect();
    let beside = if beside.is_empty() { counted.clone() } else { said(&beside) };
    let summary = if found.len() == 1 && !first.title.is_empty() {
        // A label that already says the kind (`SSH public key`) says it once.
        if label.to_lowercase().contains(&first.kind.to_lowercase()) {
            format!("{label} · {}", first.title)
        } else {
            format!("{label} · {} · {}", first.kind, first.title)
        }
    } else {
        format!("{label} · {beside}")
    };
    doc = doc.meta("holds", counted);
    for (_, k, v) in first.fields.iter().filter(|f| f.0 == 0) {
        doc = doc.meta(k.clone(), v.clone());
    }
    let mut nodes = Vec::new();
    for f in found {
        for note in &f.notes {
            doc = doc.note(if found.len() == 1 || f.title.is_empty() {
                note.clone()
            } else {
                format!("{}: {note}", f.title)
            });
        }
        nodes.push(Node::new(0, f.kind.clone(), f.title.clone()));
        nodes.extend(f.fields.iter().map(|(d, k, v)| Node::new(1 + usize::from(*d), k.clone(), v.clone())));
    }
    doc.summary(summary).body(Body::Tree { nodes })
}

/// Now, in seconds since 1970 (UTC).
pub(crate) fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// How far `at` is from `now`, in words: `in 12 days`, `3 hours ago`,
/// `in 2 years`.
pub(crate) fn relative(now: i64, at: i64) -> String {
    let d = (at - now).abs();
    let span = match d {
        0..=119 => crate::util::counted(d as usize, "second", "seconds"),
        120..=7199 => format!("{} minutes", d / 60),
        7200..=172_799 => format!("{} hours", d / 3600),
        172_800..=63_071_999 => format!("{} days", d / 86_400),
        _ => format!("{} years", d / 31_536_000),
    };
    if at >= now { format!("in {span}") } else { format!("{span} ago") }
}

/// Bytes as hex pairs joined by `sep`.
pub(crate) fn hex(b: &[u8], sep: &str) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(sep)
}

/// Bytes as base64 without padding (an SSH fingerprint's form).
pub(crate) fn b64(b: &[u8]) -> String {
    crate::util::data_url("", b).rsplit(',').next().unwrap_or_default().trim_end_matches('=').to_string()
}

/// Bytes as unpadded URL-safe base64 (a JWK thumbprint's form).
pub(crate) fn b64url(b: &[u8]) -> String {
    b64(b).replace('+', "-").replace('/', "_")
}

/// The bytes of a base64 string in either alphabet, padded or not;
/// white space is skipped, any other character is no base64.
pub(crate) fn unb64(s: &str) -> Option<Vec<u8>> {
    let std: String = s
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    crate::util::unbase64(&std)
}

/// A message padded as SHA-1 and SHA-256 ask: a 1 bit, zeros until
/// eight bytes are left in a block, then its length in bits.
fn padded(data: &[u8]) -> Vec<u8> {
    let mut m = data.to_vec();
    m.push(0x80);
    m.resize(m.len() + (120 - m.len() % 64) % 64, 0);
    m.extend((data.len() as u64 * 8).to_be_bytes());
    m
}

/// SHA-1 of `data`: a certificate's older fingerprint, a PGP key's, a
/// key identifier. A name for bytes, never a proof.
pub(crate) fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];
    for block in padded(data).as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => ((b & c) | (!b & d), 0x5a827999),
                1 => (b ^ c ^ d, 0x6ed9eba1),
                2 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6u32),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        *chunk = word.to_be_bytes();
    }
    out
}

/// SHA-256 of `data`: a certificate's fingerprint, an SSH key's.
pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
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
    for block in padded(data).as_chunks::<64>().0 {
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

    /// The fingerprints rest on these: the standards' own test vectors.
    #[test]
    fn the_digests_match_their_test_vectors() {
        assert_eq!(hex(&sha256(b"abc"), ""), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&sha256(b""), ""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(hex(&sha256(long), ""), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
        assert_eq!(hex(&sha1(b"abc"), ""), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha1(b""), ""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha1(long), ""), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
        assert_eq!(hex(&sha1(&[b'a'; 1000]), ""), "291e9a6c66994949b57ba5e650361e98fc36b1ba");
        // Lengths around a block's end: where the padding takes a block of its own.
        let m: Vec<u8> = (0..55u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(hex(&sha1(&m), ""), "8ae2d46729cfe68ff927af5eec9c7d1b66d65ac2");
        assert_eq!(hex(&sha256(&m), ""), "463eb28e72f82e0a96c0a4cc53690c571281131f672aa229e0d45ae59b598b59");
        let m: Vec<u8> = (0..56u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(hex(&sha1(&m), ""), "636e2ec698dac903498e648bd2f3af641d3c88cb");
        assert_eq!(hex(&sha256(&m), ""), "da2ae4d6b36748f2a318f23e7ab1dfdf45acdc9d049bd80e59de82a60895f562");
        let m: Vec<u8> = (0..63u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(hex(&sha1(&m), ""), "6d942da0c4392b123528f2905c713a3ce28364bd");
        assert_eq!(hex(&sha256(&m), ""), "29af2686fd53374a36b0846694cc342177e428d1647515f078784d69cdb9e488");
        let m: Vec<u8> = (0..64u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(hex(&sha1(&m), ""), "c6138d514ffa2135bfce0ed0b8fac65669917ec7");
        assert_eq!(hex(&sha256(&m), ""), "fdeab9acf3710362bd2658cdc9a29e8f9c757fcf9811603a8c447cd1d9151108");
        let m: Vec<u8> = (0..119u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(hex(&sha1(&m), ""), "41c89d06001bab4ab78736b44efe7ce18ce6ae08");
        assert_eq!(hex(&sha256(&m), ""), "da18797ed7c3a777f0847f429724a2d8cd5138e6ed2895c3fa1a6d39d18f7ec6");
    }

    #[test]
    fn base64_reads_both_alphabets() {
        assert_eq!(unb64("-_-_").unwrap(), unb64("+/+/").unwrap());
        assert_eq!(unb64("aGk").unwrap(), b"hi");
        assert_eq!((b64(b"hi"), b64url(&[0xfb, 0xff])), ("aGk".to_string(), "-_8".to_string()));
        assert!(unb64("a b!").is_none());
    }

    #[test]
    fn a_time_is_said_from_now() {
        assert_eq!(relative(0, 86_400 * 12), "in 12 days");
        assert_eq!(relative(86_400 * 800, 0), "2 years ago");
        assert_eq!(relative(0, 7200), "in 2 hours");
        assert_eq!(relative(10, 9), "1 second ago");
    }

    /// One thing names itself; several are counted; a nested field sits
    /// one level deeper, and only a thing's own fields are metadata.
    #[test]
    fn findings_become_a_tree() {
        let a = Found::new("certificate", "example.org").field("issuer", "Root").sub("part", "x").note("expired");
        let doc = tree_doc(Doc::default(), "PEM file", std::slice::from_ref(&a));
        assert_eq!(doc.summary, "PEM file · certificate · example.org");
        assert_eq!(doc.notes, ["expired"]);
        assert!(doc.meta.iter().any(|m| m.k == "issuer") && !doc.meta.iter().any(|m| m.k == "part"));
        let Body::Tree { nodes } = &doc.body else { panic!() };
        assert_eq!(nodes.iter().map(|n| n.depth).collect::<Vec<_>>(), [0, 1, 2]);
        let doc = tree_doc(Doc::default(), "PEM file", &[a.clone(), a]);
        assert_eq!(doc.summary, "PEM file · 2 certificates");
        assert_eq!(doc.notes[0], "example.org: expired");
        assert_eq!(withheld(32), "withheld (32 bytes)");
    }
}
