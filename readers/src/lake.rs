//! What the columnar and row formats of data work share (Avro, Parquet,
//! Arrow, ORC): undoing a block's compression within a bound, and
//! writing a date, a time, a decimal or a nested value as a table cell.

use crate::dkit::Val;
use crate::util;

/// The most one block, page or buffer may expand to.
pub const BLOCK_CAP: usize = 256 * 1024 * 1024;

/// A raw Snappy block's bytes (no framing).
pub fn snappy(b: &[u8]) -> Result<Vec<u8>, String> {
    // The framed reader decodes it as a stream of one chunk; the four
    // bytes before the block are the checksum it skips.
    let len = b.len() + 4;
    if len >= 1 << 24 {
        return Err("snappy: a block too large to open".to_string());
    }
    let mut framed = vec![0, len as u8, (len >> 8) as u8, (len >> 16) as u8, 0, 0, 0, 0];
    framed.extend_from_slice(b);
    crate::codec::unsnappy(&framed)
}

/// A zlib stream's bytes.
pub fn zlib(b: &[u8]) -> Result<Vec<u8>, String> {
    util::expand(flate2::read::ZlibDecoder::new(b), "zlib")
}

/// A raw LZ4 block's bytes.
pub fn lz4_block(b: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    crate::codec::lz4_block(b, &mut out)?;
    Ok(out)
}

/// Days since 1970 as `2026-12-04`.
pub fn day(days: i64) -> String {
    match days.checked_mul(86_400) {
        Some(secs) if days.abs() < 100_000_000 => {
            view_doc::utc(secs)[..].split(' ').next().unwrap_or_default().to_string()
        }
        _ => format!("day {days}"),
    }
}

/// A moment counted in `per`-ths of a second since 1970 (1 000 for
/// milliseconds), as `2026-12-04 09:30:00.250`; ` UTC` follows when the
/// file says the moment is one.
pub fn stamp(count: i64, per: i64, utc: bool) -> String {
    if per <= 0 {
        return count.to_string();
    }
    let (secs, sub) = (count.div_euclid(per), count.rem_euclid(per));
    if secs.abs() > 4_000_000_000_000 {
        return count.to_string();
    }
    let at = view_doc::utc(secs);
    let at = at.strip_suffix(" UTC").unwrap_or(&at);
    let digits = per.ilog10() as usize;
    let frac = if sub == 0 || digits == 0 { String::new() } else { format!(".{sub:0digits$}") };
    format!("{at}{frac}{}", if utc { " UTC" } else { "" })
}

/// A time of day counted in `per`-ths of a second, as `09:30:00.250`.
pub fn time(count: i64, per: i64) -> String {
    if per <= 0 || count < 0 {
        return count.to_string();
    }
    let (secs, sub) = (count / per, count % per);
    let digits = per.ilog10() as usize;
    let frac = if sub == 0 || digits == 0 { String::new() } else { format!(".{sub:0digits$}") };
    format!("{:02}:{:02}:{:02}{frac}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// An unscaled integer's digits with its decimal point `scale` places
/// from the right: `12345`, 2 → `123.45`.
pub fn scaled(digits: &str, scale: usize) -> String {
    if scale == 0 {
        return digits.to_string();
    }
    let (sign, mag) = match digits.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", digits),
    };
    if !mag.bytes().all(|b| b.is_ascii_digit()) || scale > 400 {
        return format!("{digits}e-{scale}");
    }
    let mag = format!("{mag:0>width$}", width = scale + 1);
    let (whole, frac) = mag.split_at(mag.len() - scale);
    format!("{sign}{whole}.{frac}")
}

/// A two's-complement integer (big-endian when `big`) as a decimal of
/// `scale` places.
pub fn decimal(bytes: &[u8], big: bool, scale: usize) -> String {
    let be: Vec<u8> = if big { bytes.to_vec() } else { bytes.iter().rev().copied().collect() };
    let digits = match crate::serial::signed(&be) {
        Val::Int(n) => n.to_string(),
        other => other.shown(),
    };
    scaled(&digits, scale)
}

/// A number of a statistics file, where every number is a double: a
/// whole one reads as the count it is, any other by its own digits.
pub fn number(v: f64) -> String {
    if v.is_finite() && v == v.trunc() && v.abs() < 1e15 { format!("{v:.0}") } else { format!("{v:?}") }
}

/// Text in a single-byte code page read as Windows-1252 (Latin-1 with
/// its printable additions), unless it is valid UTF-8.
pub fn text(b: &[u8], utf8: bool) -> String {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) if utf8 => String::from_utf8_lossy(b).into_owned(),
        Err(_) => b
            .iter()
            .map(|c| if (0x80..0xa0).contains(c) { HIGH[usize::from(*c - 0x80)] } else { char::from(*c) })
            .collect(),
    }
}

/// A value as one table cell: a scalar as itself, a nested one as
/// compact JSON, cut when very long.
pub fn cell(v: &Val) -> String {
    let s = match v {
        Val::Str(s) => s.clone(),
        Val::List(_) | Val::Map(_) => {
            let mut out = String::new();
            crate::data::json::compact(v, &mut out);
            out
        }
        Val::Tag(_, inner) if matches!(**inner, Val::List(_) | Val::Map(_)) => cell(inner),
        Val::Null => String::new(),
        other => other.shown(),
    };
    if s.len() > 2000 {
        let end = (0..=2000).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0);
        format!("{}…", &s[..end])
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_times_and_decimals_read_as_written() {
        assert_eq!(day(0), "1970-01-01");
        assert_eq!(day(19_000), "2022-01-08");
        assert_eq!(day(-1), "1969-12-31");
        assert_eq!(stamp(1_500, 1000, true), "1970-01-01 00:00:01.500 UTC");
        assert_eq!(stamp(-1, 1_000_000, false), "1969-12-31 23:59:59.999999");
        assert_eq!(stamp(86_400, 1, false), "1970-01-02 00:00:00");
        assert_eq!(time(34_200_250, 1000), "09:30:00.250");
        assert_eq!(scaled("12345", 2), "123.45");
        assert_eq!(scaled("-5", 3), "-0.005");
        assert_eq!(scaled("7", 0), "7");
        assert_eq!(decimal(&[0xff, 0x85], true, 1), "-12.3");
        assert_eq!(decimal(&[0x39, 0x30], false, 2), "123.45");
    }

    #[test]
    fn numbers_and_code_page_text_read_as_meant() {
        assert_eq!(number(3.0), "3");
        assert_eq!(number(-0.5), "-0.5");
        assert_eq!(number(1e300), "1e300");
        assert_eq!(text(b"caf\xe9 \x80", false), "café €");
        assert_eq!(text("žo".as_bytes(), false), "žo");
    }

    #[test]
    fn a_nested_value_is_one_cell() {
        let v = Val::map([("a", Val::Int(1)), ("b", Val::List(vec![Val::str("x"), Val::Null]))]);
        assert_eq!(cell(&v), r#"{"a":1,"b":["x",null]}"#);
        assert_eq!(cell(&Val::Null), "");
        assert_eq!(cell(&Val::str("plain")), "plain");
    }
}
