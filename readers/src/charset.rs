//! Text in the charsets mail, contacts and old exports are written in:
//! UTF-8, UTF-16, UTF-7 and the single-byte Latin, Cyrillic, Greek,
//! Hebrew, Arabic, Baltic, Thai and Vietnamese sets. The multibyte CJK
//! sets need tables far past this reader's size: their text is named and
//! shown escaped, never guessed.

#[path = "charset_tables.rs"]
mod tables;

/// What a charset label names.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Utf8,
    Utf16(bool),
    Utf7,
    /// A single-byte set: its high half.
    Single(&'static str),
    /// A multibyte CJK set this reader names and does not decode.
    Cjk,
    Unknown,
}

/// The kind a label names, by its letters and digits alone (`ISO_8859-1`,
/// `iso8859-1` and `ISO-8859-1` are one name).
fn kind(label: &str) -> Kind {
    let n: String = label.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
    let n = n.strip_prefix("x").filter(|r| r.starts_with("cp") || r.starts_with("mac")).unwrap_or(&n);
    match n {
        "utf8" | "unicode11utf8" => Kind::Utf8,
        "utf16" | "utf16le" | "ucs2" | "ucs2le" | "unicode" => Kind::Utf16(false),
        "utf16be" | "ucs2be" | "unicodefffe" => Kind::Utf16(true),
        "utf7" | "unicode11utf7" => Kind::Utf7,
        // As every mail client reads them: Latin-1 and ASCII are
        // Windows-1252, whose extra characters the senders meant.
        "" | "usascii" | "ascii" | "ansix341968" | "iso646us" | "iso88591" | "latin1" | "l1" | "cp819" | "ibm819"
        | "cp1252" | "windows1252" | "8bit" | "7bit" | "binary" => Kind::Single(tables::CP1252),
        "iso88592" | "latin2" | "l2" => Kind::Single(tables::ISO_8859_2),
        "iso88593" | "latin3" => Kind::Single(tables::ISO_8859_3),
        "iso88594" | "latin4" => Kind::Single(tables::ISO_8859_4),
        "iso88595" | "cyrillic" => Kind::Single(tables::ISO_8859_5),
        "iso88596" | "arabic" | "iso88596i" => Kind::Single(tables::ISO_8859_6),
        "iso88597" | "greek" | "greek8" => Kind::Single(tables::ISO_8859_7),
        "iso88598" | "hebrew" | "iso88598i" => Kind::Single(tables::ISO_8859_8),
        "iso88599" | "latin5" => Kind::Single(tables::ISO_8859_9),
        "iso885910" | "latin6" => Kind::Single(tables::ISO_8859_10),
        "iso885911" | "tis620" => Kind::Single(tables::ISO_8859_11),
        "iso885913" | "latin7" => Kind::Single(tables::ISO_8859_13),
        "iso885914" | "latin8" => Kind::Single(tables::ISO_8859_14),
        "iso885915" | "latin9" | "latin0" => Kind::Single(tables::ISO_8859_15),
        "iso885916" | "latin10" => Kind::Single(tables::ISO_8859_16),
        "cp874" | "windows874" => Kind::Single(tables::CP874),
        "cp1250" | "windows1250" => Kind::Single(tables::CP1250),
        "cp1251" | "windows1251" => Kind::Single(tables::CP1251),
        "cp1253" | "windows1253" => Kind::Single(tables::CP1253),
        "cp1254" | "windows1254" => Kind::Single(tables::CP1254),
        "cp1255" | "windows1255" => Kind::Single(tables::CP1255),
        "cp1256" | "windows1256" => Kind::Single(tables::CP1256),
        "cp1257" | "windows1257" => Kind::Single(tables::CP1257),
        "cp1258" | "windows1258" => Kind::Single(tables::CP1258),
        "koi8r" | "koi8" => Kind::Single(tables::KOI8_R),
        "koi8u" | "koi8ru" => Kind::Single(tables::KOI8_U),
        "macintosh" | "mac" | "macroman" => Kind::Single(tables::MAC_ROMAN),
        "cp866" | "ibm866" | "866" => Kind::Single(tables::CP866),
        "cp437" | "ibm437" | "437" => Kind::Single(tables::CP437),
        "cp850" | "ibm850" | "850" => Kind::Single(tables::CP850),
        "iso2022jp" | "iso2022jp2" | "csiso2022jp" | "shiftjis" | "sjis" | "mskanji" | "cp932" | "windows31j"
        | "eucjp" | "gb2312" | "gbk" | "gb18030" | "cp936" | "hzgb2312" | "big5" | "big5hkscs" | "cp950" | "euckr"
        | "ksc56011987" | "cp949" | "iso2022kr" | "uhc" | "iso2022cn" | "euctw" => Kind::Cjk,
        _ => Kind::Unknown,
    }
}

/// The charset a Windows code page number names (MAPI and TNEF say
/// their text's charset this way).
pub fn code_page(cp: u32) -> String {
    match cp {
        65001 => "utf-8".into(),
        65000 => "utf-7".into(),
        1200 => "utf-16le".into(),
        1201 => "utf-16be".into(),
        20127 => "us-ascii".into(),
        20866 => "koi8-r".into(),
        21866 => "koi8-u".into(),
        10000 => "macintosh".into(),
        932 => "shift_jis".into(),
        936 => "gbk".into(),
        949 => "euc-kr".into(),
        950 => "big5".into(),
        50220..=50222 => "iso-2022-jp".into(),
        51932 => "euc-jp".into(),
        28591..=28606 => format!("iso-8859-{}", cp - 28590),
        n => format!("cp{n}"),
    }
}

/// `bytes` written in the charset `label`, as text; and, when the text
/// could not be read faithfully, why. A label that lies is caught where
/// the bytes prove it: valid UTF-8 with non-ASCII in it is UTF-8 whatever
/// it is called.
pub fn decode(bytes: &[u8], label: &str) -> (String, Option<String>) {
    let k = kind(label);
    if bytes.is_ascii() && !matches!(k, Kind::Utf7 | Kind::Utf16(_)) {
        // ASCII is itself in every set here; ISO-2022 alone hides text
        // behind escapes.
        let text = String::from_utf8_lossy(bytes).into_owned();
        if k == Kind::Cjk && bytes.contains(&0x1b) {
            return (text.replace('\u{1b}', "␛"), Some(undecoded(label)));
        }
        return (text, None);
    }
    match k {
        Kind::Utf8 => (String::from_utf8_lossy(bytes).into_owned(), None),
        Kind::Utf16(be) => (utf16(bytes, be), None),
        Kind::Utf7 => (utf7(bytes), None),
        // Latin-1 bytes that are whole UTF-8 sequences are UTF-8 under
        // the wrong label: the mistake senders make most.
        Kind::Single(table) if std::ptr::eq(table, tables::CP1252) && std::str::from_utf8(bytes).is_ok() => {
            (String::from_utf8_lossy(bytes).into_owned(), None)
        }
        Kind::Single(table) => {
            let high: Vec<char> = table.chars().collect();
            (bytes.iter().map(|b| if *b < 0x80 { *b as char } else { high[usize::from(*b - 0x80)] }).collect(), None)
        }
        Kind::Cjk | Kind::Unknown => match std::str::from_utf8(bytes) {
            Ok(s) => (s.to_string(), None),
            Err(_) => (escaped(bytes), Some(undecoded(label))),
        },
    }
}

fn undecoded(label: &str) -> String {
    format!("text in the charset {label} is not decoded by this reader: its bytes are shown escaped")
}

/// Bytes with everything past ASCII written `\xHH`.
fn escaped(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for b in bytes {
        match b {
            0x1b => out.push('␛'),
            b if b.is_ascii() => out.push(*b as char),
            b => out.push_str(&format!("\\x{b:02X}")),
        }
    }
    out
}

/// UTF-16 code units, a BOM deciding the byte order over the label.
pub fn utf16(bytes: &[u8], be: bool) -> String {
    let (bytes, be) = match bytes {
        [0xff, 0xfe, rest @ ..] => (rest, false),
        [0xfe, 0xff, rest @ ..] => (rest, true),
        _ => (bytes, be),
    };
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) })
        .collect();
    String::from_utf16_lossy(&units)
}

/// UTF-7 (RFC 2152): ASCII, with `+base64-` runs of UTF-16.
fn utf7(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'+' {
            out.push(bytes[at] as char);
            at += 1;
            continue;
        }
        let end = bytes[at + 1..]
            .iter()
            .position(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')))
            .map_or(bytes.len(), |p| at + 1 + p);
        let run = &bytes[at + 1..end];
        if run.is_empty() {
            out.push('+');
        } else if let Some(raw) = crate::util::unbase64(&String::from_utf8_lossy(run)) {
            out.push_str(&utf16(&raw[..raw.len() & !1], true));
        }
        // The run's closing `-` is not text.
        at = if bytes.get(end) == Some(&b'-') { end + 1 } else { end };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_holds_the_whole_high_half() {
        for label in ["iso-8859-2", "windows-1251", "koi8-r", "cp1258", "macintosh", "ISO_8859-15", "x-cp1250"] {
            let Kind::Single(t) = kind(label) else { panic!("{label} names no table") };
            assert_eq!(t.chars().count(), 128, "{label}");
        }
    }

    #[test]
    fn single_byte_sets_read_as_their_letters() {
        assert_eq!(decode(b"caf\xe9 \x80", "ISO-8859-1").0, "café €");
        assert_eq!(decode(b"\xcf\xf0\xe8\xe2\xe5\xf2", "windows-1251").0, "Привет");
        assert_eq!(decode(b"\xf0\xd2\xc9\xd7\xc5\xd4", "KOI8-R").0, "Привет");
        assert_eq!(decode(b"\xa3\xf3d\xbc", "iso-8859-2").0, "Łódź");
        assert_eq!(decode(b"\xc3\xe5\xe9\xdc", "ISO-8859-7").0, "Γειά");
        assert_eq!(decode(b"\xa4", "iso-8859-15").0, "€");
        assert_eq!(decode("naïve".as_bytes(), "iso-8859-1").0, "naïve", "UTF-8 under a Latin-1 label");
    }

    #[test]
    fn unicode_transformations_are_read() {
        assert_eq!(decode(b"Hi Mom -+Jjo--!", "UTF-7").0, "Hi Mom -☺-!");
        assert_eq!(decode(b"1 +- 1", "utf-7").0, "1 + 1");
        assert_eq!(decode(b"\xff\xfeh\x00i\x00", "utf-16").0, "hi");
        assert_eq!(decode(b"\x00h\x00i", "utf-16be").0, "hi");
    }

    /// A CJK set is named and shown escaped, never guessed; mislabelled
    /// UTF-8 is still read as what its bytes prove.
    #[test]
    fn a_cjk_charset_is_named_not_guessed() {
        let (text, why) = decode(b"\x82\xb1\x82\xf1 ok", "Shift_JIS");
        assert_eq!(text, "\\x82\\xB1\\x82\\xF1 ok");
        assert!(why.unwrap().contains("Shift_JIS"));
        let (text, why) = decode(b"\x1b$B$3$s\x1b(B", "iso-2022-jp");
        assert!(text.starts_with('␛') && why.is_some(), "{text}");
        assert_eq!(decode("日本".as_bytes(), "gb2312"), ("日本".to_string(), None));
        assert_eq!(decode(b"plain", "big5"), ("plain".to_string(), None));
        assert_eq!(code_page(28592), "iso-8859-2");
    }
}
