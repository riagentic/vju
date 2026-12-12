//! OLE2 compound files (Word 97, Excel 97, PowerPoint 97): their streams,
//! read directly from the file's sectors. Enough of MS-CFB to get a
//! document's text, not a general compound-file library.

/// A stream in a compound file: its name, its size and where it starts.
pub struct Stream {
    pub name: String,
    pub size: u64,
    start: u32,
}

/// A compound file's directory and its sector tables.
pub struct Ole<'a> {
    bytes: &'a [u8],
    sector: usize,
    mini_sector: usize,
    cutoff: u32,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    mini: Vec<u8>,
    streams: Vec<Stream>,
}

const END: u32 = 0xFFFF_FFFE;

impl<'a> Ole<'a> {
    /// Read `bytes` as a compound file: its streams' names and data.
    pub fn open(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() < 512 || !bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
            return None;
        }
        let u16_at = |at: usize| Some(u16::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]));
        let u32_at = |at: usize| {
            let b = bytes.get(at..at + 4)?;
            Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        // A shift the file names: one past the word's width is no size.
        let sector = 1usize.checked_shl(u32::from(u16_at(30)?))?;
        let mini_sector = 1usize.checked_shl(u32::from(u16_at(32)?))?;
        if !(512..=4096).contains(&sector) || !(16..=sector).contains(&mini_sector) {
            return None;
        }
        let cutoff = u32_at(56)?;
        // The DIFAT: 109 entries in the header, then its own sectors.
        let mut fat_ids: Vec<u32> = (0..109).filter_map(|i| u32_at(76 + i * 4)).filter(|s| *s < END).collect();
        let mut difat = u32_at(68)?;
        let difat_count = u32_at(72)?;
        let mut guard = 0usize;
        while difat < END && guard < 1000 && (guard as u32) < difat_count.max(1) {
            guard += 1;
            let at = sector_at(difat, sector)?;
            let count = sector / 4 - 1;
            for i in 0..count {
                if let Some(s) = u32_at(at + i * 4)
                    && s < END
                {
                    fat_ids.push(s);
                }
            }
            difat = u32_at(at + count * 4)?;
        }
        // The FAT: each sector's 4-byte entries, joined.
        let mut fat = Vec::new();
        for id in fat_ids {
            let at = sector_at(id, sector)?;
            for i in 0..sector / 4 {
                fat.push(u32_at(at + i * 4)?);
            }
        }
        // The directory: a chain of sectors of 128-byte entries.
        let first_dir = u32_at(48)?;
        let dir_bytes = chain(bytes, first_dir, sector, &fat, 64 << 20)?;
        let mut entries: Vec<Raw> = Vec::new();
        for chunk in dir_bytes.as_chunks::<128>().0 {
            let len = u16::from_le_bytes([chunk[64], chunk[65]]) as usize;
            let kind = chunk[66];
            if kind == 0 {
                continue;
            }
            let name = if len >= 2 {
                let raw = &chunk[..(len.min(64)) - 2];
                let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            } else {
                String::new()
            };
            let start = u32::from_le_bytes([chunk[116], chunk[117], chunk[118], chunk[119]]);
            let size = u64::from_le_bytes([
                chunk[120], chunk[121], chunk[122], chunk[123], chunk[124], chunk[125], chunk[126], chunk[127],
            ]);
            entries.push(Raw { name, kind, start, size });
        }
        let root = entries.iter().find(|e| e.kind == 5)?;
        // The root's own chain is the mini stream (it is never mini itself).
        let mini = chain(bytes, root.start, sector, &fat, root.size as usize)?;
        // The mini FAT: a chain of sectors, then its 4-byte entries.
        let mut mini_fat = Vec::new();
        let mut next = u32_at(60)?;
        let mut guard = 0usize;
        while next < END && guard < 100_000 {
            guard += 1;
            let at = sector_at(next, sector)?;
            for i in 0..sector / 4 {
                mini_fat.push(u32_at(at + i * 4)?);
            }
            next = *fat.get(next as usize).unwrap_or(&END);
        }
        let streams = entries
            .into_iter()
            .filter(|e| e.kind == 2)
            .map(|e| Stream { name: e.name, size: e.size, start: e.start })
            .collect();
        Some(Self { bytes, sector, mini_sector, cutoff, fat, mini_fat, mini, streams })
    }

    /// Every stream, in directory order.
    pub fn streams(&self) -> &[Stream] {
        &self.streams
    }

    /// The bytes of the stream named `name` (otherwise the first stream
    /// whose name holds it), if it is one of this file's.
    pub fn stream(&self, name: &str) -> Option<Vec<u8>> {
        let entry = self.streams.iter().find(|s| s.name.eq_ignore_ascii_case(name)).or_else(|| {
            self.streams.iter().find(|s| s.name.to_ascii_lowercase().contains(&name.to_ascii_lowercase()))
        })?;
        self.data(entry)
    }

    fn data(&self, s: &Stream) -> Option<Vec<u8>> {
        let want = usize::try_from(s.size).ok()?;
        if s.size < u64::from(self.cutoff) {
            // A mini stream: mini sectors, inside the root's stream.
            let mut out = Vec::with_capacity(want);
            let mut at = s.start;
            let mut guard = 0usize;
            while at < END && out.len() < want && guard < 1_000_000 {
                guard += 1;
                let start = at as usize * self.mini_sector;
                let end = (start + self.mini_sector).min(self.mini.len());
                if start >= self.mini.len() {
                    break;
                }
                out.extend_from_slice(&self.mini[start..end]);
                at = *self.mini_fat.get(at as usize).unwrap_or(&END);
            }
            out.truncate(want);
            return Some(out);
        }
        let mut out = chain(self.bytes, s.start, self.sector, &self.fat, want)?;
        out.truncate(want);
        Some(out)
    }
}

/// What a compound document says of itself: its summary property sets
/// (`\u{5}SummaryInformation`, `\u{5}DocumentSummaryInformation`), each
/// fact under a plain name.
pub fn properties(ole: &Ole) -> Vec<(&'static str, String)> {
    const SUMMARY: [(u32, &str); 13] = [
        (2, "title"),
        (3, "subject"),
        (4, "author"),
        (5, "keywords"),
        (6, "comments"),
        (7, "template"),
        (8, "last changed by"),
        (9, "revision"),
        (12, "made"),
        (13, "changed"),
        (14, "pages"),
        (15, "words"),
        (18, "written by"),
    ];
    const DOCUMENT: [(u32, &str); 6] = [
        (2, "category"),
        (14, "manager"),
        (15, "company"),
        (7, "slides"),
        (8, "slides with notes"),
        (9, "hidden slides"),
    ];
    let mut out: Vec<(&'static str, String)> = Vec::new();
    for (name, known) in [("\u{5}SummaryInformation", &SUMMARY[..]), ("\u{5}DocumentSummaryInformation", &DOCUMENT[..])]
    {
        let Some(entry) = ole.streams.iter().find(|s| s.name == name) else { continue };
        let Some(set) = ole.data(entry) else { continue };
        for (id, value) in property_set(&set) {
            if let Some((_, key)) = known.iter().find(|(k, _)| *k == id)
                && !value.is_empty()
                && value != "0"
                && !out.iter().any(|(k, _)| k == key)
            {
                out.push((key, value.chars().take(300).collect()));
            }
        }
    }
    out
}

/// A property set's first section: `(property id, value as text)`.
/// Strings are read in the set's code page (UTF-8, else Windows-1252),
/// times as UTC.
fn property_set(b: &[u8]) -> Vec<(u32, String)> {
    let u32_at = |at: usize| b.get(at..at.checked_add(4)?).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    let mut out = Vec::new();
    let (Some(section), Some(0xFFFE)) =
        (u32_at(44).map(|v| v as usize), b.get(..2).map(|s| u16::from_le_bytes([s[0], s[1]])))
    else {
        return out;
    };
    let Some(count) = section.checked_add(4).and_then(u32_at) else { return out };
    let mut code_page = 1252u32;
    for i in 0..(count as usize).min(256) {
        let (Some(id), Some(offset)) = (u32_at(section + 8 + i * 8), u32_at(section + 12 + i * 8)) else { break };
        let Some(at) = section.checked_add(offset as usize) else { continue };
        let Some(kind) = u32_at(at) else { continue };
        let value = match kind & 0xFFFF {
            2 => b.get(at + 4..at + 6).map(|s| i16::from_le_bytes([s[0], s[1]]).to_string()),
            3 => u32_at(at + 4).map(|v| (v as i32).to_string()),
            30 => u32_at(at + 4).and_then(|len| b.get(at + 8..(at + 8).checked_add(len as usize)?)).map(|raw| {
                let raw = raw.split(|c| *c == 0).next().unwrap_or_default();
                if code_page == 65001 {
                    String::from_utf8_lossy(raw).into_owned()
                } else {
                    crate::office_kit::cp1252(raw)
                }
            }),
            31 => u32_at(at + 4)
                .and_then(|len| b.get(at + 8..(at + 8).checked_add((len as usize).checked_mul(2)?)?))
                .map(|raw| crate::office_kit::utf16le(raw).trim_end_matches('\0').to_string()),
            64 => b.get(at + 4..at + 12).map(|s| {
                let ticks = u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]);
                // 100 ns since 1601; nothing was written before 1900.
                match (ticks / 10_000_000).checked_sub(11_644_473_600) {
                    Some(secs) if ticks > 0 => view_doc::utc(secs as i64),
                    _ => String::new(),
                }
            }),
            _ => None,
        };
        let Some(value) = value else { continue };
        if id == 1 {
            // The code page, as a signed 16-bit number (-535 is 65001).
            code_page = value.parse::<i32>().map_or(1252, |v| (v as u16) as u32);
            continue;
        }
        out.push((id, value.trim().to_string()));
    }
    out
}

struct Raw {
    name: String,
    kind: u8,
    start: u32,
    size: u64,
}

fn sector_at(sector: u32, size: usize) -> Option<usize> {
    (sector as usize + 1).checked_mul(size)
}

/// A stream's bytes, following its FAT chain (never more than `limit`).
fn chain(bytes: &[u8], first: u32, sector: usize, fat: &[u32], limit: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = first;
    let mut guard = 0usize;
    while at < END && out.len() < limit && guard < 2_000_000 {
        guard += 1;
        let start = sector_at(at, sector)?;
        let end = (start + sector).min(bytes.len());
        if start >= bytes.len() {
            break;
        }
        out.extend_from_slice(&bytes[start..end]);
        at = *fat.get(at as usize).unwrap_or(&END);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_non_compound_file_is_refused() {
        assert!(Ole::open(b"not an OLE2 file at all").is_none());
        assert!(Ole::open(&[0u8; 512]).is_none());
    }

    /// A property set says its title in its code page and its times in
    /// UTC; a cut one says nothing, never panics.
    #[test]
    fn a_property_set_reads_its_strings_numbers_and_times() {
        let mut b = vec![0u8; 48];
        b[0..2].copy_from_slice(&0xFFFEu16.to_le_bytes());
        b[44..48].copy_from_slice(&48u32.to_le_bytes());
        // The section: size, count, then (id, offset) pairs and the values.
        let props: [(u32, Vec<u8>); 4] = [
            (1, [2u32.to_le_bytes().to_vec(), 1252u16.to_le_bytes().to_vec(), vec![0, 0]].concat()),
            (2, [30u32.to_le_bytes().to_vec(), 5u32.to_le_bytes().to_vec(), b"Caf\xe9\0\0\0\0".to_vec()].concat()),
            (14, [3u32.to_le_bytes().to_vec(), 7u32.to_le_bytes().to_vec()].concat()),
            (
                12,
                [64u32.to_le_bytes().to_vec(), (116_444_736_000_000_000u64 + 864_000_000_000).to_le_bytes().to_vec()]
                    .concat(),
            ),
        ];
        let mut section = vec![0u8; 8 + props.len() * 8];
        section[4..8].copy_from_slice(&(props.len() as u32).to_le_bytes());
        for (i, (id, value)) in props.iter().enumerate() {
            let at = section.len() as u32;
            section[8 + i * 8..12 + i * 8].copy_from_slice(&id.to_le_bytes());
            section[12 + i * 8..16 + i * 8].copy_from_slice(&at.to_le_bytes());
            section.extend_from_slice(value);
        }
        b.extend_from_slice(&section);
        let got = property_set(&b);
        assert_eq!(got, [(2, "Café".to_string()), (14, "7".into()), (12, "1970-01-02 00:00:00 UTC".into())]);
        for cut in 0..b.len() {
            let _ = property_set(&b[..cut]);
        }
    }

    #[test]
    fn a_sector_starts_after_the_header() {
        assert_eq!(sector_at(0, 512), Some(512));
        assert_eq!(sector_at(1, 512), Some(1024));
        assert_eq!(sector_at(0, 4096), Some(4096));
    }
}
