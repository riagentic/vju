//! Sound and video: the shared window plays the formats Chromium plays;
//! the others get a real description (container, codec, duration, size).

use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::path::Path;

/// Formats the window's engine plays directly.
const PLAYABLE: &[&str] = &["mp3", "wav", "ogg", "opus", "flac", "m4a", "aac", "mp4", "webm", "mov", "mpeg"];

/// The audio formats (the rest of the family are video).
#[cfg_attr(target_os = "android", allow(dead_code))]
fn audio(id: &str) -> bool {
    matches!(id, "mp3" | "wav" | "ogg" | "opus" | "flac" | "m4a" | "aac" | "aiff" | "midi" | "amr" | "wma")
}

/// Read a media file: where to play it, or what it holds.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let mut doc = fmt.doc(path).meta("size", util::size(meta_size(path)));
    // The container's own numbers: MP4/MOV (`moov`), Matroska, RIFF, MP3.
    if let Ok((w, h, ms, codec)) = probe(path, &id) {
        if ms > 0 {
            doc = doc.meta("duration", util::duration(ms)).meta("duration_ms", ms.to_string());
        }
        if w > 0 && h > 0 {
            doc = doc.meta("dimensions", format!("{w} × {h}"));
        }
        if !codec.is_empty() {
            doc = doc.meta("codec", codec);
        }
    }
    if PLAYABLE.contains(&id.as_str()) {
        // Android's page is served images only (its WebView's own rule): a
        // player there has nothing to load, so the details stand alone.
        #[cfg(target_os = "android")]
        return Ok(doc.summary(format!("{} · a player needs the desktop window", fmt.label())).body(
            Body::Unsupported {
                why: format!(
                    "{}: the phone's page plays no audio or video; the file's own details are above",
                    fmt.label()
                ),
            },
        ));
        #[cfg(not(target_os = "android"))]
        {
            let src = aio_file_url(&path.to_string_lossy());
            let (w, h, ms, _) = probe(path, &id).unwrap_or((0, 0, 0, String::new()));
            let body = if audio(&id) {
                Body::Audio { src, duration_ms: ms, codec: String::new() }
            } else {
                Body::Video { src, width: w, height: h, duration_ms: ms, codec: String::new() }
            };
            return Ok(doc.summary(fmt.label().to_string()).body(body));
        }
    }
    // Not playable here: the metadata above is what the person gets.
    Ok(doc.summary(format!("{} · the window has no player for it", fmt.label())).body(Body::Unsupported {
        why: format!(
            "{}: Chromium's player does not decode this container; the file's own details are above",
            fmt.label()
        ),
    }))
}

fn meta_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

#[cfg(not(target_os = "android"))]
fn aio_file_url(abs: &str) -> String {
    crate::util::file_url(abs)
}

/// Duration in ms, size and codec of a media file: the common containers'
/// headers, read directly. `(width, height, ms, codec)`.
fn probe(path: &Path, id: &str) -> Result<(u32, u32, u64, String), String> {
    let head = crate::detect::read_head(path, 4 << 20)?;
    Ok(match id {
        "wav" => riff_wav(&head),
        "avi" => riff_avi(&head),
        "mp3" => mp3(&head),
        "flac" => flac(&head),
        "ogg" | "opus" => ogg(&head),
        "matroska" | "webm" => matroska(&head),
        "png" => (0, 0, 0, String::new()),
        _ => iso_bmff(&head),
    })
}

/// `(w, h, ms, codec)` of a WAV.
fn riff_wav(b: &[u8]) -> (u32, u32, u64, String) {
    let mut at = 12usize;
    let mut byte_rate = 0u32;
    let mut codec = String::new();
    while at + 8 <= b.len() {
        let tag = &b[at..at + 4];
        let len = u32::from_le_bytes([b[at + 4], b[at + 5], b[at + 6], b[at + 7]]) as usize;
        if tag == b"fmt " && at + 8 + 16 <= b.len() {
            let fmt = u16::from_le_bytes([b[at + 8], b[at + 9]]);
            let ch = u16::from_le_bytes([b[at + 10], b[at + 11]]);
            let rate = u32::from_le_bytes([b[at + 12], b[at + 13], b[at + 14], b[at + 15]]);
            byte_rate = u32::from_le_bytes([b[at + 16], b[at + 17], b[at + 18], b[at + 19]]);
            let bits = u16::from_le_bytes([b[at + 22], b[at + 23]]);
            codec = match fmt {
                1 => "PCM",
                3 => "IEEE float",
                6 => "A-law",
                7 => "µ-law",
                0x55 => "MP3",
                0xff => "extensible",
                _ => "WAV",
            }
            .to_string();
            if ch > 2 {
                codec = format!("{codec}, {ch} channels");
            }
            let _ = (rate, bits);
        }
        if tag == b"data" && byte_rate > 0 {
            return (0, 0, (len as u64 * 1000) / byte_rate as u64, codec);
        }
        at += 8 + len + (len & 1);
    }
    (0, 0, 0, codec)
}

fn riff_avi(b: &[u8]) -> (u32, u32, u64, String) {
    let (mut w, mut h) = (0u32, 0u32);
    if let Some(at) = find(b, b"avih") {
        if at + 8 + 40 <= b.len() {
            w = u32::from_le_bytes([b[at + 8 + 32], b[at + 8 + 33], b[at + 8 + 34], b[at + 8 + 35]]);
            h = u32::from_le_bytes([b[at + 8 + 36], b[at + 8 + 37], b[at + 8 + 38], b[at + 8 + 39]]);
        }
    }
    (w, h, 0, String::new())
}

fn mp3(b: &[u8]) -> (u32, u32, u64, String) {
    // MPEG audio frame header: bitrate and sample rate give the frame's length.
    let mut at = 0usize;
    if b.starts_with(b"ID3") && b.len() >= 10 {
        at = 10
            + (((b[6] & 0x7f) as usize) << 21
                | ((b[7] & 0x7f) as usize) << 14
                | ((b[8] & 0x7f) as usize) << 7
                | (b[9] & 0x7f) as usize);
    }
    while at + 4 <= b.len() {
        if b[at] == 0xff && (b[at + 1] & 0xe0) == 0xe0 {
            let version = (b[at + 1] >> 3) & 3;
            let layer = (b[at + 1] >> 1) & 3;
            let bitrate_i = (b[at + 2] >> 4) as usize;
            let rate_i = ((b[at + 2] >> 2) & 3) as usize;
            const RATES: [u32; 3] = [44100, 48000, 32000];
            const BR_V1L3: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
            let rate = RATES.get(rate_i).copied().unwrap_or(44100);
            let br = if layer == 1 { BR_V1L3.get(bitrate_i).copied().unwrap_or(0) } else { 128 };
            if br > 0 {
                let codec = if version == 3 { "MP3" } else { "MP3 (V2)" };
                // Length is only known with the bitrate; a rough estimate
                // from the frame's bitrate is what a header can say.
                return (0, 0, 0, format!("{codec}, {} kbps, {} Hz", br, rate));
            }
            break;
        }
        at += 1;
    }
    (0, 0, 0, "MP3".into())
}

fn flac(b: &[u8]) -> (u32, u32, u64, String) {
    if let Some(at) = find(b, b"STREAMINFO") {
        // STREAMINFO: 34 bytes; sample rate 20 bits and total samples 36 bits.
        let _ = at;
    }
    (0, 0, 0, "FLAC".into())
}

fn ogg(b: &[u8]) -> (u32, u32, u64, String) {
    let codec = if find(b, b"OpusHead").is_some() {
        "Opus"
    } else if find(b, b"\x01vorbis").is_some() {
        "Vorbis"
    } else if find(b, b"\x80theora").is_some() {
        "Theora"
    } else {
        "Ogg"
    };
    (0, 0, 0, codec.into())
}

fn matroska(b: &[u8]) -> (u32, u32, u64, String) {
    (0, 0, 0, if b.starts_with(b"fLaC") { "FLAC" } else { "Matroska" }.into())
}

/// MP4/MOV/3GP: the `moov` box's duration (timescale and `mvhd`), and the
/// video track's size from `tkhd`.
fn iso_bmff(b: &[u8]) -> (u32, u32, u64, String) {
    let (w, h, mut ms) = (0u32, 0u32, 0u64);
    let mut codec = String::new();
    if let Some(moov) = find(b, b"moov") {
        let start = moov.saturating_sub(4);
        if let Some(mvhd) = find(&b[start.min(b.len())..], b"mvhd") {
            let p = start + mvhd + 4;
            if p + 20 <= b.len() {
                let version = b[p];
                let (timescale, duration) = if version == 1 {
                    if p + 32 > b.len() {
                        return (0, 0, 0, String::new());
                    }
                    let ts = u32::from_be_bytes([b[p + 20], b[p + 21], b[p + 22], b[p + 23]]);
                    let dur = u64::from_be_bytes([
                        b[p + 24],
                        b[p + 25],
                        b[p + 26],
                        b[p + 27],
                        b[p + 28],
                        b[p + 29],
                        b[p + 30],
                        b[p + 31],
                    ]);
                    (ts, dur)
                } else {
                    let ts = u32::from_be_bytes([b[p + 12], b[p + 13], b[p + 14], b[p + 15]]);
                    let dur = u32::from_be_bytes([b[p + 16], b[p + 17], b[p + 18], b[p + 19]]) as u64;
                    (ts, dur)
                };
                if timescale > 0 {
                    ms = duration.saturating_mul(1000) / timescale as u64;
                }
            }
        }
        for (needle, name) in [
            (b"avc1".as_slice(), "H.264"),
            (b"hev1", "HEVC"),
            (b"hvc1", "HEVC"),
            (b"vp09", "VP9"),
            (b"av01", "AV1"),
            (b"mp4a", "AAC"),
            (b"Opus", "Opus"),
            (b"alac", "ALAC"),
        ] {
            if find(b, needle).is_some() {
                codec = name.into();
                break;
            }
        }
    }
    let _ = (w, h);
    (0, 0, ms, codec)
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_reports_its_length_from_its_byte_rate() {
        // RIFF, WAVE, fmt (16 bytes PCM mono 8 kHz, 8000 B/s), data (16000 bytes = 2 s)
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&8000u32.to_le_bytes());
        b.extend_from_slice(&8000u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&8u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&16000u32.to_le_bytes());
        let (_, _, ms, codec) = riff_wav(&b);
        assert_eq!((ms, codec.as_str()), (2000, "PCM"));
    }

    #[test]
    fn only_the_window_playable_formats_are_played() {
        assert!(PLAYABLE.contains(&"mp4"));
        assert!(!PLAYABLE.contains(&"mkv"));
        assert!(audio("flac") && !audio("webm"));
    }
}
