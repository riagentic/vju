//! A small, dependency-free reader for the archive formats a person opens:
//! ZIP (and every ZIP-shaped document), TAR (plain and inside gzip), and
//! the single-stream compressors' metadata.

use crate::schema::Entry;
use std::io::Read;

/// A ZIP's central directory: every member's name, sizes and method.
pub fn zip_entries(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    // The end-of-central-directory record is within the last 64 KiB + 22.
    let tail_at = bytes.len().saturating_sub(66_000);
    let tail = &bytes[tail_at..];
    let eocd = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or("no ZIP central directory: the file is cut or not a ZIP")?;
    let e = &tail[eocd..];
    let count = u16::from_le_bytes([e[10], e[11]]) as usize;
    let cd = u32::from_le_bytes([e[16], e[17], e[18], e[19]]) as usize + tail_at;
    if cd >= bytes.len() {
        return Err("the ZIP's central directory is past the file: it is cut".into());
    }
    let mut out = Vec::with_capacity(count);
    let mut at = cd;
    while at + 46 <= bytes.len() && &bytes[at..at + 4] == b"PK\x01\x02" {
        let method = u16::from_le_bytes([bytes[at + 10], bytes[at + 11]]);
        let packed = u32::from_le_bytes([bytes[at + 20], bytes[at + 21], bytes[at + 22], bytes[at + 23]]) as u64;
        let size = u32::from_le_bytes([bytes[at + 24], bytes[at + 25], bytes[at + 26], bytes[at + 27]]) as u64;
        let name_len = u16::from_le_bytes([bytes[at + 28], bytes[at + 29]]) as usize;
        let extra = u16::from_le_bytes([bytes[at + 30], bytes[at + 31]]) as usize;
        let comment = u16::from_le_bytes([bytes[at + 32], bytes[at + 33]]) as usize;
        let name_at = at + 46;
        if name_at + name_len > bytes.len() {
            return Err("the ZIP's names run past the file: it is cut".into());
        }
        let name = String::from_utf8_lossy(&bytes[name_at..name_at + name_len]).into_owned();
        out.push(Entry {
            name,
            size,
            packed,
            method: match method {
                0 => "stored",
                8 => "deflate",
                9 => "deflate64",
                12 => "bzip2",
                14 => "lzma",
                93 => "zstd",
                _ => "other",
            }
            .into(),
            note: String::new(),
        });
        at = name_at + name_len + extra + comment;
    }
    Ok(out)
}

/// One ZIP member's bytes (stored or deflated).
pub fn zip_read(bytes: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let at = bytes.windows(4).position(|w| w == b"PK\x03\x04").ok_or("not a ZIP")?;
    let mut at = at;
    while at + 30 <= bytes.len() && &bytes[at..at + 4] == b"PK\x03\x04" {
        let method = u16::from_le_bytes([bytes[at + 8], bytes[at + 9]]);
        let packed = u32::from_le_bytes([bytes[at + 18], bytes[at + 19], bytes[at + 20], bytes[at + 21]]) as usize;
        let name_len = u16::from_le_bytes([bytes[at + 26], bytes[at + 27]]) as usize;
        let extra = u16::from_le_bytes([bytes[at + 28], bytes[at + 29]]) as usize;
        let name_at = at + 30;
        let got = String::from_utf8_lossy(&bytes[name_at..(name_at + name_len).min(bytes.len())]).into_owned();
        let data_at = name_at + name_len + extra;
        if data_at + packed > bytes.len() {
            return Err(format!("{name}: its bytes run past the file: it is cut"));
        }
        if got == name || got.trim_end_matches('/') == name {
            let raw = &bytes[data_at..data_at + packed];
            return match method {
                0 => Ok(raw.to_vec()),
                8 => inflate(raw),
                m => Err(format!("{name}: compressed with method {m}, which this reader does not open")),
            };
        }
        at = data_at + packed;
    }
    Err(format!("{name}: no such member"))
}

/// Raw DEFLATE (RFC 1951), for ZIP members and PDF streams.
pub fn inflate(raw: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(raw).read_to_end(&mut out).map_err(|e| format!("deflate: {e}"))?;
    Ok(out)
}

/// Raw DEFLATE wrapped in gzip's header and trailer (RFC 1952).
pub fn gunzip(raw: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(raw).read_to_end(&mut out).map_err(|e| format!("gzip: {e}"))?;
    Ok(out)
}

/// A TAR's members (ustar and the older formats).
pub fn tar_entries(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 512 <= bytes.len() {
        let h = &bytes[at..at + 512];
        if h.iter().all(|b| *b == 0) {
            break;
        }
        let name = cstr(&h[0..100]);
        let prefix = cstr(&h[345..500]);
        let name = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        let size = octal(&h[124..136]);
        let kind = h[156];
        let packed = size;
        out.push(Entry {
            name,
            size,
            packed,
            method: if kind == b'g' { "pax header" } else { "stored" }.into(),
            note: String::new(),
        });
        at += 512 + (size as usize).div_ceil(512) * 512;
    }
    Ok(out)
}

/// A whole file's bytes, read once (a reader is one process per file).
pub fn slurp(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut v = Vec::new();
    f.read_to_end(&mut v).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok(v)
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

fn octal(b: &[u8]) -> u64 {
    let s = cstr(b);
    u64::from_str_radix(s.trim_start_matches('0'), 8).unwrap_or(0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A stored ZIP of one file, made here so the test needs no fixture.
    pub(crate) fn stored_zip(name: &str, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let crc = crc32(data);
        // Local header
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&[20, 0]);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(name.as_bytes());
        let local_len = out.len();
        out.extend_from_slice(data);
        let cd_at = out.len();
        // Central directory
        out.extend_from_slice(b"PK\x01\x02");
        out.extend_from_slice(&[20, 0, 20, 0]);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        let cd_len = out.len() - cd_at;
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&(cd_len as u32).to_le_bytes());
        out.extend_from_slice(&(cd_at as u32).to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        let _ = local_len;
        out
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for b in data {
            c ^= *b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
            }
        }
        !c
    }

    #[test]
    fn a_stored_zip_lists_and_reads_its_member() {
        let zip = stored_zip("hello.txt", b"hi there");
        let entries = zip_entries(&zip).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!((entries[0].name.as_str(), entries[0].size), ("hello.txt", 8));
        assert_eq!(zip_read(&zip, "hello.txt").unwrap(), b"hi there");
    }
}
