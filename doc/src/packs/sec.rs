//! The `sec` pack's formats: one registry line each, like the core
//! table's (`registry.rs`). An extension has one owner in the whole
//! registry; a format with none is named by its content alone.

#[allow(unused_imports)]
use crate::registry::{Family, Format, f};

pub const FORMATS: &[Format] = &[
    // ---- fonts: outlines, wrappers, sources of an sfnt ----
    f("cff", Family::Font, "application/font-cff", "CFF font program", &["cff"]),
    //
    //
    // ---- fonts: bitmap fonts, metrics, descriptors ----
    f("bdffont", Family::Font, "application/x-font-bdf", "BDF bitmap font", &[]).sharing(&["bdf"]).text(),
    f("pcf", Family::Font, "application/x-font-pcf", "PCF bitmap font", &["pcf"]),
    f("psfont", Family::Font, "application/x-font-linux-psf", "PC Screen Font", &["psf", "psfu"]),
    f("winfnt", Family::Font, "application/x-font-fon", "Windows bitmap font", &["fon", "fnt"]),
    f("unihex", Family::Font, "text/plain", "Unifont glyphs", &[]).sharing(&["hex"]).text(),
    f("afm", Family::Font, "application/x-font-afm", "Adobe font metrics", &["afm", "acfm", "amfm"]).text(),
    f("pfmetrics", Family::Font, "application/x-font-pfm", "Type 1 font metrics (PFM)", &["pfm"]),
    f("bmfont", Family::Font, "application/x-bmfont", "BMFont descriptor", &[]).sharing(&["fnt"]).text(),
    f("flf", Family::Font, "application/x-figlet-font", "FIGlet font", &["flf"]).text(),
    f("tlf", Family::Font, "application/x-toilet-font", "TOIlet font", &["tlf"]).text(),
    f("designspace", Family::Font, "application/x-designspace+xml", "Designspace document", &["designspace"])
        .kind_of("xml"),
    //
    //
    // ---- certificates and what is built of ASN.1; key stores ----
    f("p7s", Family::Cert, "application/pkcs7-signature", "CMS signature", &["p7s"]),
    f("p7m", Family::Cert, "application/pkcs7-mime", "CMS encrypted message", &["p7m"]),
    f("jceks", Family::Cert, "application/x-java-jce-keystore", "Java JCEKS key store", &["jceks"]),
    //
    //
    // ---- OpenPGP, SSH and the other keys ----
    f("sshauth", Family::Cert, "text/plain", "SSH authorized keys", &[]),
    f("knownhosts", Family::Cert, "text/plain", "SSH known hosts", &[]),
    f("ppk", Family::Cert, "application/x-putty-private-key", "PuTTY private key", &["ppk"]),
    f("sshsig", Family::Cert, "application/x-ssh-signature", "SSH signature", &[]).sharing(&["sig"]),
    f("sshkrl", Family::Cert, "application/x-ssh-krl", "SSH key revocation list", &["krl"]),
    f("kbx", Family::Cert, "application/x-gnupg-keybox", "GnuPG keybox", &["kbx"]),
    f("gpgtrust", Family::Cert, "application/x-gnupg-trustdb", "GnuPG trust database", &[]),
    //
    //
    // ---- tokens, encrypted containers, files of secrets ----
    f("jwk", Family::Cert, "application/jwk+json", "JSON Web Key", &["jwk"]).kind_of("json"),
    f("jwks", Family::Cert, "application/jwk-set+json", "JSON Web Key set", &["jwks"]).kind_of("json"),
    f("jwt", Family::Cert, "application/jwt", "JSON Web Token", &["jwt", "jws", "jwe"]),
    f("paseto", Family::Cert, "application/x-paseto", "PASETO token", &["paseto"]),
    f("dsse", Family::Cert, "application/vnd.dsse.envelope.v1+json", "Signed envelope (DSSE)", &["dsse"])
        .kind_of("json"),
    f("sigstore", Family::Cert, "application/vnd.dev.sigstore.bundle+json", "Sigstore bundle", &["sigstore"])
        .kind_of("json"),
    f("luks", Family::Cert, "application/x-luks", "LUKS encrypted volume", &["luks"]),
    f("kdb", Family::Cert, "application/x-keepass", "KeePass 1 database", &["kdb"]),
    f("psafe3", Family::Cert, "application/x-psafe3", "Password Safe database", &["psafe3"]),
    f("age", Family::Cert, "application/x-age-encryption", "age encrypted file", &["age"]),
    f("agekey", Family::Cert, "text/plain", "age keys", &[]).sharing(&["txt"]),
    f("opensslenc", Family::Cert, "application/x-openssl-enc", "OpenSSL encrypted file", &[]).sharing(&["enc"]),
    f("aescrypt", Family::Cert, "application/x-aes-encrypted", "AES Crypt file", &["aes"]),
    f("gocryptfs", Family::Cert, "application/json", "gocryptfs configuration", &[]).kind_of("json"),
    //
    //
];

/// Whole file names that are a format of this pack: lowercase,
/// `(name, format id)`.
pub const NAMES: &[(&str, &str)] = &[
    // ---- fonts ----
    //
    //
    // ---- certificates and key stores ----
    ("cacerts", "jks"),
    //
    //
    // ---- OpenPGP, SSH and the other keys ----
    ("authorized_keys", "sshauth"),
    ("authorized_keys2", "sshauth"),
    ("known_hosts", "knownhosts"),
    ("ssh_known_hosts", "knownhosts"),
    ("trustdb.gpg", "gpgtrust"),
    //
    //
    // ---- tokens, encrypted containers, files of secrets ----
    ("gocryptfs.conf", "gocryptfs"),
    //
    //
];
