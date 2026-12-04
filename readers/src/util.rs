//! Helpers the readers share: sizes, text decoding, hexdumps, escaping.

pub use view_doc::source::{cap_text, decode, hexdump, lf};

/// `n` bytes as a person reads them: `512 B`, `3.4 KB`, `1.2 MB`.
pub fn size(n: u64) -> String {
    crate::schema::human_size(n)
}

/// Milliseconds as `1:02` (or `3.250 s` under a minute).
pub fn duration(ms: u64) -> String {
    crate::schema::duration(ms)
}

/// `aio://app/file/<abs path>`: the URL the window serves a local file
/// at (its own origin only), escaped so spaces and `#` survive. On Android
/// the page's origin is `https://app.invalid` (a reserved name), and the
/// WebView serves images from there: the same path, another origin.
pub fn file_url(abs: &str) -> String {
    let mut out = String::from(if cfg!(target_os = "android") { "https://app.invalid/file" } else { "aio://app/file" });
    let abs = if cfg!(windows) { abs.replace('\\', "/") } else { abs.to_string() };
    if !abs.starts_with('/') {
        out.push('/');
    }
    for b in abs.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// What a person types after a `data:` URL of `mime`.
pub fn data_url(mime: &str, bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(4 * bytes.len().div_ceil(3) + mime.len() + 8);
    out.push_str("data:");
    out.push_str(mime);
    out.push_str(";base64,");
    for c in bytes.chunks(3) {
        let n =
            (c[0] as u32) << 16 | (c.get(1).copied().unwrap_or(0) as u32) << 8 | c.get(2).copied().unwrap_or(0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// The bytes a base64 string holds (`data:` URLs, inline blobs).
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut acc = 0u32;
    let mut n = 0u32;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\n' | b'\r' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
            acc &= (1 << n) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_a_person_says_them() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(512), "512 B");
        assert_eq!(size(3 * 1024), "3.0 KB");
        assert_eq!(size(1_572_864), "1.5 MB");
    }

    #[test]
    fn data_urls_round_trip() {
        let u = data_url("image/png", b"\x89PNG\r\n\x1a\n");
        assert!(u.starts_with("data:image/png;base64,"));
        let b64 = u.split_once("base64,").unwrap().1;
        assert_eq!(unbase64(b64).unwrap(), b"\x89PNG\r\n\x1a\n");
    }
}
