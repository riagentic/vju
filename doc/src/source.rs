//! A file's own bytes as a person reads them (the window's source view,
//! and the readers' text helpers): pure functions over bytes in hand.

use crate::schema::{Body, TEXT_CAP};

/// Hexdump lines the source view of a binary file shows (64 KB).
pub const HEX_LINES: usize = 4096;

/// The source view of a file whose first bytes are `head` (at most
/// [`TEXT_CAP`] of them) and whose size is `total`: its text when it reads
/// as text, else a hexdump of its start.
pub fn source(head: &[u8], total: u64) -> Body {
    let kept = if (head.len() as u64) < total { whole(head) } else { head };
    let text = decode(kept).0;
    // UTF-16 is full of NULs: what it says is told by its text.
    let wide = head.starts_with(b"\xff\xfe") || head.starts_with(b"\xfe\xff");
    if !is_text(if wide { text.as_bytes() } else { head }) {
        let lines = hexdump(head, 0, HEX_LINES);
        return Body::Hex { lines, start: 0, total };
    }
    let (text, _) = cap_text(&lf(&text));
    let lines = text.lines().count();
    Body::Text { text, lang: None, mono: true, lines }
}

/// Whether `bytes` read as text: no NULs, few control bytes, valid UTF-8.
pub fn is_text(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    if bytes.iter().take(4096).any(|b| *b == 0) {
        return false;
    }
    let mut ctrl = 0usize;
    for b in bytes.iter().take(8192) {
        if *b < 0x09 || (*b > 0x0d && *b < 0x20 && *b != 0x1b) {
            ctrl += 1;
        }
    }
    if ctrl * 100 / bytes.len().clamp(1, 8192) > 2 {
        return false;
    }
    // A character the 1 MB cut splits is still text (`error_len` is None).
    match std::str::from_utf8(&bytes[..bytes.len().min(1 << 20)]) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    }
}

/// Decode a text file's bytes: UTF-8, UTF-16 with a BOM, else the 8-bit
/// reading that keeps every byte (Latin-1 / Windows-1252's shape).
pub fn decode(bytes: &[u8]) -> (String, &'static str) {
    if let Some(rest) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        return (String::from_utf8_lossy(rest).into_owned(), "UTF-8");
    }
    // UTF-16: a character outside the BMP is two units (a surrogate pair).
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = rest.as_chunks::<2>().0.iter().map(|c| unit(*c));
        char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect::<String>()
    };
    if let Some(rest) = bytes.strip_prefix(b"\xff\xfe") {
        return (utf16(rest, u16::from_le_bytes), "UTF-16 LE");
    }
    if let Some(rest) = bytes.strip_prefix(b"\xfe\xff") {
        return (utf16(rest, u16::from_be_bytes), "UTF-16 BE");
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_string(), "UTF-8"),
        Err(_) => (bytes.iter().map(|b| *b as char).collect(), "8-bit"),
    }
}

/// A cut file's head without the character the cut split: whole UTF-16
/// code units, or the longest whole UTF-8 prefix. An 8-bit file's bytes are
/// each a character, so they are left as they are.
pub fn whole(head: &[u8]) -> &[u8] {
    if head.starts_with(b"\xff\xfe") || head.starts_with(b"\xfe\xff") {
        return &head[..head.len() & !1];
    }
    match std::str::from_utf8(head) {
        // A cut at the very end is an incomplete sequence.
        Err(e) if e.error_len().is_none() => &head[..e.valid_up_to()],
        _ => head,
    }
}

/// `%20` and its kin, byte by byte (a path keeps its UTF-8 whole).
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hit = (bytes[i] == b'%' && i + 2 < bytes.len())
            .then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()))
            .flatten();
        out.push(hit.unwrap_or(bytes[i]));
        i += if hit.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The first `cap` bytes of `text`, cut on a character boundary, and
/// whether it was cut.
pub fn cap_text(text: &str) -> (String, bool) {
    if text.len() <= TEXT_CAP {
        return (text.to_string(), false);
    }
    (fit(text, TEXT_CAP).to_string(), true)
}

/// At most `room` bytes of `text`, cut on a character boundary: a running
/// budget's share of a long text, where [`cap_text`]'s one cap fits.
pub fn fit(text: &str, room: usize) -> &str {
    let mut end = text.len().min(room);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Line endings made `\n`, so a reader and its tests agree everywhere.
/// One pass over the text: a `\r` becomes `\n`, and a `\r\n` pair becomes
/// the one `\n` it stands for.
pub fn lf(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\r') {
        out.push_str(&rest[..at]);
        out.push('\n');
        let after = &rest[at + 1..];
        rest = after.strip_prefix('\n').unwrap_or(after);
    }
    out.push_str(rest);
    out
}

/// The classic hexdump: offset, 16 bytes in hex, then their characters.
pub fn hexdump(bytes: &[u8], offset: u64, lines: usize) -> Vec<String> {
    bytes
        .chunks(16)
        .take(lines)
        .enumerate()
        .map(|(i, row)| {
            let mut hex = String::new();
            for j in 0..16usize {
                match row.get(j) {
                    Some(b) => hex.push_str(&format!("{b:02x} ")),
                    None => hex.push_str("   "),
                }
                if j == 7 {
                    hex.push(' ');
                }
            }
            let ascii: String = row.iter().map(|b| if (0x20..0x7f).contains(b) { *b as char } else { '.' }).collect();
            format!("{:08x}  {hex} |{ascii}|", offset + (i * 16) as u64)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_shows_as_text_and_binary_as_a_hexdump() {
        let Body::Text { text, lines, .. } = source(b"a\r\nb\n", 5) else { panic!() };
        assert_eq!((text.as_str(), lines), ("a\nb\n", 2));
        let Body::Hex { lines, total, .. } = source(b"\x89PNG\0\0", 6) else { panic!() };
        assert!(lines[0].starts_with("00000000  89 50 4e 47"), "{lines:?}");
        assert_eq!(total, 6);
    }

    /// UTF-16 is text though half its bytes are NUL; bytes that only open
    /// like it are not.
    #[test]
    fn utf16_shows_as_text() {
        for unit in [u16::to_le_bytes, u16::to_be_bytes] {
            let b: Vec<u8> = [0xfeff].into_iter().chain("héllo\r\n".encode_utf16()).flat_map(unit).collect();
            let Body::Text { text, .. } = source(&b, b.len() as u64) else { panic!("a hexdump") };
            assert_eq!(text, "héllo\n");
        }
        assert!(matches!(source(b"\xff\xfe\0\0\x01\0\0\0", 8), Body::Hex { .. }));
    }

    /// A big file's head, cut inside a character, keeps every other one.
    #[test]
    fn a_cut_character_garbles_no_text() {
        let head = &"né".as_bytes()[..2];
        let Body::Text { text, .. } = source(&[b"\xc3\xa9 ", head].concat(), 100) else { panic!("a hexdump") };
        assert_eq!(text, "é n");
        assert_eq!(whole(b"\xff\xfeh\0i"), b"\xff\xfeh\0");
        assert_eq!(whole(b"caf\xe9 x"), b"caf\xe9 x", "8-bit text is left alone");
    }

    #[test]
    fn a_character_cut_at_the_end_is_still_text() {
        let mut b = "x".repeat((1 << 20) - 1).into_bytes();
        b.extend("é".as_bytes());
        assert!(is_text(&b));
        assert!(!is_text(b"\xc3\x28 broken"));
    }

    #[test]
    fn a_hexdump_shows_offset_hex_and_text() {
        let lines = hexdump(b"hello, world!\n\x00\x01", 0, 4);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("00000000  68 65 6c 6c 6f 2c 20 77"));
        assert!(lines[0].ends_with("|hello, world!...|"), "{}", lines[0]);
    }

    #[test]
    fn a_cut_lands_on_a_character_boundary() {
        let big = "é".repeat(TEXT_CAP);
        let (cut, was) = cap_text(&big);
        assert!(was);
        assert!(cut.len() <= TEXT_CAP);
        assert!(cut.chars().all(|c| c == 'é'));
    }

    #[test]
    fn fit_takes_at_most_its_room_on_a_boundary() {
        assert_eq!(fit(&"é".repeat(TEXT_CAP), 10), "é".repeat(5));
        assert_eq!(fit("abc", 10), "abc");
        assert_eq!(fit("abc", 0), "");
        // A room that lands inside a character backs up to its start.
        assert_eq!(fit("aé", 2), "a");
    }

    #[test]
    fn decode_reads_boms_and_utf8() {
        assert_eq!(decode("héllo".as_bytes()).1, "UTF-8");
        assert_eq!(decode(b"\xff\xfeh\x00i\x00").0, "hi");
        assert_eq!(decode(b"\xef\xbb\xbfhi").0, "hi");
        // 😀 is U+1F600: the pair D83D DE00.
        assert_eq!(decode(b"\xff\xfe\x3d\xd8\x00\xde").0, "😀");
        assert_eq!(decode(b"\xfe\xff\xd8\x3d\xde\x00").0, "😀");
    }

    /// Every `\r` becomes `\n`, and a `\r\n` pair becomes the one `\n` it
    /// stands for — the same the two-pass replace made, in one pass.
    #[test]
    fn lf_makes_line_endings_one_way() {
        assert_eq!(lf("a\r\nb\nc\r\rd\r"), "a\nb\nc\n\nd\n");
        assert_eq!(lf("\r\n\r\n"), "\n\n");
        assert_eq!(lf(""), "");
        assert_eq!(lf("no endings\n"), "no endings\n");
        assert_eq!(lf("\r"), "\n");
    }
}
