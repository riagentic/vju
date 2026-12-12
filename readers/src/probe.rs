//! A media file's own numbers — length, picture size, codec, sound, tags —
//! read from its header bytes: no decoder, no tool. Each parser is a pure
//! function over the bytes it is given, and every offset and length a file
//! claims is checked against what is really there.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The most of a file's start a probe reads.
const HEAD: usize = 1 << 20;
/// The most of a file's end a probe reads (an Ogg's last pages).
const TAIL: u64 = 128 << 10;
/// The most of an MP4's `moov` a probe reads: a long film's sample tables
/// are cut, its headers come first.
const MOOV: u64 = 8 << 20;

/// What a media file's header says of it; a zero or an empty is "not said".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub ms: u64,
    /// Whether it holds a picture track; `None` when the header did not say.
    pub video: Option<bool>,
    pub vcodec: String,
    pub acodec: String,
    pub kbps: u32,
    pub rate: u32,
    pub channels: u32,
    pub bits: u32,
    /// Its tags (title, artist…) and a score's facts, in reading order.
    pub tags: Vec<(&'static str, String)>,
}

impl Info {
    fn sound_parts(&self) -> Vec<String> {
        let mut s = Vec::new();
        if self.rate > 0 {
            s.push(format!("{} kHz", f64::from(self.rate) / 1000.0));
        }
        match self.channels {
            0 => {}
            1 => s.push("mono".into()),
            2 => s.push("stereo".into()),
            n => s.push(format!("{n} channels")),
        }
        s
    }

    /// `44.1 kHz stereo`: the sound's rate and channels, as far as known.
    pub fn sound(&self) -> String {
        self.sound_parts().join(" ")
    }

    /// `H.264, AAC, 44.1 kHz, stereo`: every codec fact, as far as known.
    pub fn codec(&self) -> String {
        let mut s: Vec<String> = [&self.vcodec, &self.acodec].into_iter().filter(|c| !c.is_empty()).cloned().collect();
        if self.kbps > 0 {
            s.push(format!("{} kbps", self.kbps));
        }
        s.extend(self.sound_parts());
        if self.bits > 0 {
            s.push(format!("{}-bit", self.bits));
        }
        s.join(", ")
    }

    /// Keep a tag's text: its first value, and the first one said per key.
    fn tag(&mut self, k: &'static str, v: impl AsRef<str>) {
        let v = v.as_ref().split('\0').next().unwrap_or("").trim();
        if !v.is_empty() && !self.tags.iter().any(|t| t.0 == k) {
            self.tags.push((k, v.chars().take(400).collect()));
        }
    }
}

/// What `path`'s header says, read as the container `id` names. Only the
/// head of the file is read, an Ogg's tail, and an MP4's `moov` wherever
/// its boxes put it.
pub fn probe(path: &Path, id: &str) -> Result<Info, String> {
    let mut f = File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    if matches!(id, "mp4" | "m4a" | "mov" | "3gp") {
        return Ok(iso(&mut f, size));
    }
    let head = crate::detect::read_head(path, HEAD)?;
    Ok(match id {
        "mp3" | "aac" => {
            // The sound starts after the ID3 tag, which a cover can make large.
            let skip = id3_len(&head);
            let far = if skip > 0 { read_at(&mut f, skip, HEAD as u64) } else { Vec::new() };
            let frames = if skip > 0 { &far } else { &head };
            let bytes = size.saturating_sub(skip);
            let mut info = if id == "mp3" { mpeg_audio(frames, bytes) } else { adts(frames, bytes) };
            id3(&head, &mut info);
            info
        }
        "ogg" | "opus" => {
            let far;
            let tail = if size > head.len() as u64 {
                far = read_at(&mut f, size.saturating_sub(TAIL), TAIL);
                &far
            } else {
                &head
            };
            ogg(&head, tail)
        }
        "wav" => wav(&head, size),
        "avi" => avi(&head),
        "flac" => flac(&head),
        "matroska" | "webm" => matroska(&head),
        "aiff" => aiff(&head),
        "amr" => amr(&head, size),
        "flv" => flv(&head),
        "wmv" => asf(&head),
        "midi" => midi(&head),
        _ => Info::default(),
    })
}

/// Up to `n` bytes of the file at `at`: what is really there, never a
/// length the file claimed.
fn read_at(f: &mut File, at: u64, n: u64) -> Vec<u8> {
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(at)).is_ok() {
        let _ = f.by_ref().take(n).read_to_end(&mut buf);
    }
    buf
}

/// The `n` bytes of `b` at `at`, when it holds them all.
fn cut(b: &[u8], at: u64, n: u64) -> Option<&[u8]> {
    let at = usize::try_from(at).ok()?;
    b.get(at..at.checked_add(usize::try_from(n).ok()?)?)
}

/// The `n` bytes of `b` at `at`, or as many of them as it holds.
fn part(b: &[u8], at: u64, n: u64) -> &[u8] {
    let rest = usize::try_from(at).ok().and_then(|at| b.get(at..)).unwrap_or(&[]);
    &rest[..usize::try_from(n).unwrap_or(usize::MAX).min(rest.len())]
}

/// A big-endian number of `n` (at most 8) bytes at `at`.
fn be(b: &[u8], at: u64, n: u64) -> Option<u64> {
    Some(cut(b, at, n)?.iter().fold(0, |a, &x| a << 8 | u64::from(x)))
}

/// A little-endian number of `n` (at most 8) bytes at `at`.
fn le(b: &[u8], at: u64, n: u64) -> Option<u64> {
    Some(cut(b, at, n)?.iter().rev().fold(0, |a, &x| a << 8 | u64::from(x)))
}

fn utf16(b: &[u8], big: bool) -> String {
    let units: Vec<u16> =
        b.as_chunks::<2>().0.iter().map(|&c| if big { u16::from_be_bytes(c) } else { u16::from_le_bytes(c) }).collect();
    String::from_utf16_lossy(&units)
}

/// A length measured on the part of a file that was walked, for the whole
/// of it: exact when all of it was walked, else in proportion.
fn scaled(ms: u64, walked: u64, bytes: u64) -> u64 {
    if walked == 0 || walked >= bytes {
        return ms;
    }
    (u128::from(ms) * u128::from(bytes) / u128::from(walked)) as u64
}

/// A sample entry's or a stream's four characters, as the codec is called.
fn fourcc(c: &[u8]) -> String {
    match &c.to_ascii_uppercase()[..] {
        b"AVC1" | b"AVC3" | b"H264" | b"X264" => "H.264".into(),
        b"HEV1" | b"HVC1" | b"HEVC" => "HEVC".into(),
        b"VP08" | b"VP80" => "VP8".into(),
        b"VP09" | b"VP90" => "VP9".into(),
        b"AV01" => "AV1".into(),
        b"MP4V" | b"XVID" | b"DIVX" | b"DX50" | b"FMP4" => "MPEG-4".into(),
        b"MJPG" | b"JPEG" => "Motion JPEG".into(),
        b"S263" | b"H263" => "H.263".into(),
        b"MP4A" => "AAC".into(),
        b"OPUS" => "Opus".into(),
        b".MP3" => "MP3".into(),
        b"EC-3" => "E-AC-3".into(),
        b"SAMR" => "AMR".into(),
        b"SAWB" => "AMR-WB".into(),
        b"SOWT" | b"TWOS" | b"LPCM" | b"NONE" => "PCM".into(),
        _ => c.iter().filter(|x| x.is_ascii_graphic()).map(|&x| x as char).collect(),
    }
}

/// A WAVE format tag (WAV, AVI, ASF), as the codec is called.
fn wave_format(tag: u64) -> &'static str {
    match tag {
        1 => "PCM",
        2 => "ADPCM",
        3 => "IEEE float",
        6 => "A-law",
        7 => "µ-law",
        0x11 => "IMA ADPCM",
        0x55 => "MP3",
        0xff => "AAC",
        0x160 => "WMA 1",
        0x161 => "WMA",
        0x162 => "WMA Pro",
        0x163 => "WMA Lossless",
        0x2000 => "AC-3",
        _ => "",
    }
}

/// The meta key of a Vorbis comment's or a Matroska tag's name.
fn tag_key(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_uppercase().as_str() {
        "TITLE" => "title",
        "ARTIST" => "artist",
        "ALBUM" => "album",
        "DATE" | "YEAR" | "DATE_RELEASED" | "DATE_RECORDED" => "date",
        "TRACKNUMBER" | "TRACK" | "PART_NUMBER" => "track",
        _ => return None,
    })
}

// ── ID3v2 ───────────────────────────────────────────────────────────────

/// Four bytes of seven bits each.
fn syncsafe(b: &[u8], at: u64) -> Option<u64> {
    Some(cut(b, at, 4)?.iter().fold(0, |a, &x| a << 7 | u64::from(x & 0x7f)))
}

/// The length of the ID3v2 tag `b` starts with: 0 when there is none.
fn id3_len(b: &[u8]) -> u64 {
    match syncsafe(b, 6) {
        Some(n) if b.starts_with(b"ID3") => 10 + n + if b[5] & 0x10 != 0 { 10 } else { 0 },
        _ => 0,
    }
}

/// The text tags of an ID3v2.3 or v2.4 tag: title, artist, album, date, track.
fn id3(b: &[u8], info: &mut Info) {
    let b = part(b, 0, id3_len(b));
    let (Some(ver), Some(flags)) = (be(b, 3, 1), be(b, 5, 1)) else { return };
    if !(3..=4).contains(&ver) {
        return;
    }
    let mut at = 10;
    if flags & 0x40 != 0 {
        // The extended header: v2.4 counts its own four bytes, v2.3 does not.
        at += if ver == 4 { syncsafe(b, 10).unwrap_or(0) } else { be(b, 10, 4).unwrap_or(0) + 4 };
    }
    for _ in 0..512 {
        let (Some(id), Some(n)) = (cut(b, at, 4), if ver == 4 { syncsafe(b, at + 4) } else { be(b, at + 4, 4) }) else {
            break;
        };
        // A set format flag is a compressed or encrypted frame: not text.
        let plain = be(b, at + 9, 1) == Some(0);
        let Some(body) = cut(b, at + 10, n) else { break };
        at += 10 + n;
        let key = match id {
            b"TIT2" => "title",
            b"TPE1" => "artist",
            b"TALB" => "album",
            b"TDRC" | b"TYER" => "date",
            b"TRCK" => "track",
            _ => continue,
        };
        if let (true, Some((enc, t))) = (plain, body.split_first()) {
            match enc {
                1 if t.starts_with(b"\xfe\xff") => info.tag(key, utf16(&t[2..], true)),
                1 => info.tag(key, utf16(t.strip_prefix(b"\xff\xfe").unwrap_or(t), false)),
                2 => info.tag(key, utf16(t, true)),
                3 => info.tag(key, String::from_utf8_lossy(t)),
                _ => info.tag(key, t.iter().map(|&c| c as char).collect::<String>()),
            }
        }
    }
}

// ── MPEG audio, ADTS, AMR: frames ───────────────────────────────────────

/// MP3 (and MP2, MP1): the first frame's header, and the length from its
/// Xing/Info/VBRI frame count, else from `bytes` of sound at its bitrate.
fn mpeg_audio(b: &[u8], bytes: u64) -> Info {
    // kbps by bitrate index 1..=14: V1 L1, V1 L2, V1 L3, V2 L1, V2 L2/L3.
    const KBPS: [[u64; 14]; 5] = [
        [32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
        [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
        [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
        [32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
        [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    ];
    let mut info = Info { video: Some(false), acodec: "MP3".into(), ..Info::default() };
    for at in 0..b.len().min(1 << 16) as u64 {
        let Some(h) = cut(b, at, 4) else { break };
        // version: 0 is 2.5, 2 is 2, 3 is 1; layer: 1 is III, 2 is II, 3 is I.
        let (ver, layer) = ((h[1] >> 3) & 3, (h[1] >> 1) & 3);
        let (bi, ri) = (usize::from(h[2] >> 4), usize::from((h[2] >> 2) & 3));
        if h[0] != 0xff || h[1] & 0xe0 != 0xe0 || ver == 1 || layer == 0 || bi == 0 || bi == 15 || ri == 3 {
            continue;
        }
        let (v1, mono) = (ver == 3, h[3] >> 6 == 3);
        let row = match (v1, layer) {
            (true, 3) => 0,
            (true, 2) => 1,
            (true, _) => 2,
            (false, 3) => 3,
            _ => 4,
        };
        let kbps = KBPS[row][bi - 1];
        let rate = [44100u64, 48000, 32000][ri] >> (3 - ver).min(2);
        let samples = match layer {
            3 => 384,
            2 => 1152,
            _ if v1 => 1152,
            _ => 576,
        };
        // The frame count sits after the side information (Xing, Info) or
        // 32 bytes in (VBRI).
        let x = at
            + 4
            + match (v1, mono) {
                (true, false) => 32,
                (false, true) => 9,
                _ => 17,
            };
        let xing = cut(b, x, 4);
        let frames = if matches!(xing, Some(b"Xing" | b"Info")) && be(b, x + 4, 4).is_some_and(|f| f & 1 != 0) {
            be(b, x + 8, 4).filter(|n| *n > 0)
        } else if cut(b, at + 36, 4) == Some(b"VBRI") {
            be(b, at + 50, 4).filter(|n| *n > 0)
        } else {
            None
        };
        info.ms = frames.map_or(bytes.saturating_mul(8) / kbps, |n| n * samples * 1000 / rate);
        // With a frame count the bitrate is the file's average: the frame
        // that carries the count is not coded at the sound's own rate.
        let bits = bytes.saturating_mul(8).saturating_add(info.ms / 2);
        info.kbps = frames.and_then(|_| bits.checked_div(info.ms)).unwrap_or(kbps) as u32;
        info.acodec = ["MP3", "MP2", "MP1"][usize::from(layer) - 1].into();
        info.rate = rate as u32;
        info.channels = if mono { 1 } else { 2 };
        break;
    }
    info
}

/// AAC in ADTS frames: the first header's profile, rate and channels, and
/// the length by the frames walked (1024 samples each) over `bytes` of sound.
fn adts(b: &[u8], bytes: u64) -> Info {
    const RATES: [u64; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    let mut info = Info::default();
    let (mut at, mut frames, mut rate) = (0u64, 0u64, 0u64);
    while let Some(h) = cut(b, at, 7) {
        let n = u64::from(h[3] & 3) << 11 | u64::from(h[4]) << 3 | u64::from(h[5] >> 5);
        if h[0] != 0xff || h[1] & 0xf6 != 0xf0 || n < 7 {
            break;
        }
        if frames == 0 {
            let channels = (h[2] & 1) << 2 | h[3] >> 6;
            rate = RATES.get(usize::from((h[2] >> 2) & 15)).copied().unwrap_or(0);
            info = Info {
                video: Some(false),
                acodec: ["AAC Main", "AAC-LC", "AAC SSR", "AAC LTP"][usize::from(h[2] >> 6)].into(),
                rate: rate as u32,
                channels: if channels == 7 { 8 } else { u32::from(channels) },
                ..Info::default()
            };
        }
        frames += 1;
        at += n;
    }
    info.ms = scaled((frames * 1024 * 1000).checked_div(rate).unwrap_or(0), at, bytes);
    info
}

/// AMR: 20 ms frames, each sized by the mode its first byte names.
fn amr(b: &[u8], size: u64) -> Info {
    const NB: [u64; 16] = [12, 13, 15, 17, 19, 20, 26, 31, 5, 0, 0, 0, 0, 0, 0, 0];
    const WB: [u64; 16] = [17, 23, 32, 36, 40, 46, 50, 58, 60, 5, 0, 0, 0, 0, 0, 0];
    let (wide, start) = if b.starts_with(b"#!AMR-WB\n") {
        (true, 9)
    } else if b.starts_with(b"#!AMR\n") {
        (false, 6)
    } else {
        return Info::default();
    };
    let (mut at, mut frames) = (start, 0u64);
    while let Some(h) = be(b, at, 1) {
        at += 1 + if wide { WB } else { NB }[(h >> 3) as usize & 15];
        frames += 1;
    }
    Info {
        video: Some(false),
        acodec: if wide { "AMR-WB" } else { "AMR-NB" }.into(),
        rate: if wide { 16000 } else { 8000 },
        channels: 1,
        ms: scaled(frames * 20, at.min(b.len() as u64) - start, size.saturating_sub(start)),
        ..Info::default()
    }
}

// ── FLAC, Vorbis comments, Ogg ──────────────────────────────────────────

/// The text of a Vorbis comment block (FLAC, Ogg Vorbis, Opus): never its
/// pictures.
fn vorbis_comments(b: &[u8], info: &mut Info) {
    let Some(vendor) = le(b, 0, 4) else { return };
    let mut at = 8 + vendor;
    for _ in 0..le(b, 4 + vendor, 4).unwrap_or(0).min(256) {
        let Some(c) = le(b, at, 4).and_then(|n| cut(b, at + 4, n)) else { break };
        at += 4 + c.len() as u64;
        if c.len() <= 4096
            && let Some((k, v)) = String::from_utf8_lossy(c).split_once('=')
            && let Some(key) = tag_key(k)
        {
            info.tag(key, v);
        }
    }
}

/// FLAC's STREAMINFO: rate, channels, bits and total samples, packed in
/// eight bytes; `ms` of it at that rate.
fn streaminfo(b: &[u8], info: &mut Info) {
    let Some(x) = be(b, 10, 8) else { return };
    info.rate = (x >> 44) as u32;
    info.channels = ((x >> 41) & 7) as u32 + 1;
    info.bits = ((x >> 36) & 31) as u32 + 1;
    info.ms = ((x & ((1 << 36) - 1)) * 1000).checked_div(x >> 44).unwrap_or(0);
}

/// FLAC: its metadata blocks, STREAMINFO and the Vorbis comments.
fn flac(b: &[u8]) -> Info {
    let mut info = Info::default();
    let mut at = id3_len(b);
    if cut(b, at, 4) != Some(b"fLaC") {
        return info;
    }
    info = Info { video: Some(false), acodec: "FLAC".into(), ..info };
    at += 4;
    for _ in 0..128 {
        let Some(h) = be(b, at, 4) else { break };
        let body = part(b, at + 4, h & 0xff_ffff);
        match (h >> 24) & 0x7f {
            0 => streaminfo(body, &mut info),
            4 => vorbis_comments(body, &mut info),
            _ => {}
        }
        if h >> 31 != 0 {
            break;
        }
        at += 4 + (h & 0xff_ffff);
    }
    info
}

/// The Ogg page of `b` at `at`: `(granule, serial, body, next)`. A body the
/// bytes cut short is given as far as it goes.
fn ogg_page(b: &[u8], at: u64) -> Option<(u64, u64, &[u8], u64)> {
    if cut(b, at, 4)? != b"OggS" {
        return None;
    }
    let segments = le(b, at + 26, 1)?;
    let n: u64 = cut(b, at + 27, segments)?.iter().map(|&x| u64::from(x)).sum();
    let start = at + 27 + segments;
    Some((le(b, at + 6, 8)?, le(b, at + 14, 4)?, part(b, start, n), start + n))
}

/// Ogg: each stream's first packets in `head` (Vorbis, Opus, Theora and
/// their comments), and the length from the last granule position `tail`
/// holds for the stream that counts time.
fn ogg(head: &[u8], tail: &[u8]) -> Info {
    let mut info = Info::default();
    // The stream whose granules count time: (serial, per second ×, ÷, skip, shift).
    let (mut sound, mut film) = (None, None);
    let mut at = 0;
    for _ in 0..64 {
        let Some((_, serial, body, next)) = ogg_page(head, at) else { break };
        at = next;
        if body.starts_with(b"\x01vorbis") {
            info.acodec = "Vorbis".into();
            info.channels = le(body, 11, 1).unwrap_or(0) as u32;
            info.rate = le(body, 12, 4).unwrap_or(0) as u32;
            sound = Some((serial, u64::from(info.rate), 1, 0, 0));
        } else if body.starts_with(b"OpusHead") {
            // Opus always counts at 48 kHz, after the samples it asks to skip.
            info.acodec = "Opus".into();
            info.channels = le(body, 9, 1).unwrap_or(0) as u32;
            info.rate = 48000;
            sound = Some((serial, 48000, 1, le(body, 10, 2).unwrap_or(0), 0));
        } else if body.starts_with(b"\x80theora") {
            // A Theora granule is a keyframe's number and the frames since.
            info.vcodec = "Theora".into();
            info.width = be(body, 14, 3).unwrap_or(0) as u32;
            info.height = be(body, 17, 3).unwrap_or(0) as u32;
            let shift = (be(body, 40, 2).unwrap_or(0) >> 5) & 31;
            film = Some((serial, be(body, 22, 4).unwrap_or(0), be(body, 26, 4).unwrap_or(0), 0, shift));
        } else if body.starts_with(b"\x03vorbis") || body.starts_with(b"\x81theora") {
            vorbis_comments(&body[7..], &mut info);
        } else if body.starts_with(b"OpusTags") {
            vorbis_comments(&body[8..], &mut info);
        }
    }
    if sound.is_some() || film.is_some() {
        info.video = Some(film.is_some());
    }
    if let Some((serial, num, den, skip, shift)) = sound.or(film) {
        let last = (0..tail.len()).rev().filter(|&i| tail[i..].starts_with(b"OggS")).find_map(|i| {
            let (granule, s, ..) = ogg_page(tail, i as u64)?;
            (s == serial && granule != u64::MAX).then_some(granule)
        });
        let count = last.map_or(0, |g| (g >> shift) + (g & ((1 << shift) - 1)));
        info.ms = (u128::from(count.saturating_sub(skip)) * 1000 * u128::from(den))
            .checked_div(u128::from(num))
            .unwrap_or(0) as u64;
    }
    info
}

// ── Matroska / WebM ─────────────────────────────────────────────────────

/// An EBML variable-length number at `at`: `(value, width)`. An element's
/// id keeps its length marker, a size drops it.
fn vint(b: &[u8], at: u64, id: bool) -> Option<(u64, u64)> {
    let n = u64::from(be(b, at, 1).filter(|x| *x != 0)?.leading_zeros()) - 55;
    let v = be(b, at, n)?;
    Some((if id { v } else { v & ((1 << (7 * n)) - 1) }, n))
}

/// The EBML elements of `b`, in order: `(id, payload)`. A payload the bytes
/// cut short (a segment is the whole file) is given as far as it goes.
fn elements(b: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    let mut at = 0u64;
    std::iter::from_fn(move || {
        let (id, n) = vint(b, at, true)?;
        let (len, m) = vint(b, at + n, false)?;
        let start = at + n + m;
        cut(b, start, 0)?;
        at = start.saturating_add(len);
        Some((id, part(b, start, len)))
    })
}

fn uint(b: &[u8]) -> u64 {
    be(b, 0, b.len() as u64).filter(|_| b.len() <= 8).unwrap_or(0)
}

fn float(b: &[u8]) -> f64 {
    match b.len() {
        4 => f64::from(f32::from_bits(uint(b) as u32)),
        8 => f64::from_bits(uint(b)),
        _ => 0.0,
    }
}

/// A Matroska codec id, as the codec is called.
fn mkv_codec(id: &str) -> String {
    match id {
        "V_MPEG4/ISO/AVC" => "H.264".into(),
        "V_MPEGH/ISO/HEVC" => "HEVC".into(),
        "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/AP" => "MPEG-4".into(),
        "V_MPEG2" => "MPEG-2".into(),
        "V_THEORA" => "Theora".into(),
        "A_OPUS" => "Opus".into(),
        "A_VORBIS" => "Vorbis".into(),
        "A_MPEG/L3" => "MP3".into(),
        "A_AC3" => "AC-3".into(),
        "A_EAC3" => "E-AC-3".into(),
        _ => id.get(2..).unwrap_or("").split('/').next().unwrap_or("").into(),
    }
}

/// One track entry: its kind, codec, and picture or sound numbers. The
/// first picture track and the first sound track are the ones told.
fn mkv_track(b: &[u8], info: &mut Info) {
    let (mut kind, mut codec) = (0, String::new());
    let (mut w, mut h, mut rate, mut channels, mut bits) = (0, 0, 0.0, 0, 0);
    for (id, v) in elements(b) {
        match id {
            0x83 => kind = uint(v),
            0x86 => codec = mkv_codec(&String::from_utf8_lossy(v)),
            0xE0 => {
                for (id, v) in elements(v) {
                    match id {
                        0xB0 => w = uint(v),
                        0xBA => h = uint(v),
                        _ => {}
                    }
                }
            }
            0xE1 => {
                for (id, v) in elements(v) {
                    match id {
                        0xB5 => rate = float(v),
                        0x9F => channels = uint(v),
                        0x6264 => bits = uint(v),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if kind == 1 && info.video != Some(true) {
        (info.video, info.vcodec, info.width, info.height) = (Some(true), codec, w as u32, h as u32);
    } else if kind == 2 && info.acodec.is_empty() {
        // Bits a sample are a fact of sound kept whole, not of a lossy codec.
        info.bits = if matches!(codec.as_str(), "PCM" | "FLAC" | "ALAC") { bits as u32 } else { 0 };
        (info.acodec, info.rate, info.channels) = (codec, rate as u32, channels as u32);
    }
}

/// Matroska and WebM: the segment's Info (length, title), Tracks and Tags,
/// up to its first cluster.
fn matroska(b: &[u8]) -> Info {
    let mut info = Info::default();
    let (mut scale, mut length) = (1_000_000, 0.0);
    for (_, segment) in elements(b).filter(|e| e.0 == 0x1853_8067) {
        for (id, body) in elements(segment) {
            match id {
                0x1F43_B675 => break,
                0x1549_A966 => {
                    for (id, v) in elements(body) {
                        match id {
                            0x2A_D7B1 => scale = uint(v),
                            0x4489 => length = float(v),
                            0x7BA9 => info.tag("title", String::from_utf8_lossy(v)),
                            _ => {}
                        }
                    }
                }
                0x1654_AE6B => {
                    info.video = info.video.or(Some(false));
                    for (_, track) in elements(body).filter(|e| e.0 == 0xAE) {
                        mkv_track(track, &mut info);
                    }
                }
                0x1254_C367 => {
                    // A tag aimed at one track (its own length, its encoder)
                    // is not the file's.
                    let whole = |tag: &[u8]| {
                        !elements(tag).any(|(id, t)| id == 0x63C0 && elements(t).any(|(id, _)| id == 0x63C5))
                    };
                    for (_, tag) in elements(body).filter(|e| e.0 == 0x7373 && whole(e.1)) {
                        for (_, simple) in elements(tag).filter(|e| e.0 == 0x67C8) {
                            let (mut key, mut text) = (None, String::new());
                            for (id, v) in elements(simple) {
                                match id {
                                    0x45A3 => key = tag_key(&String::from_utf8_lossy(v)),
                                    0x4487 => text = String::from_utf8_lossy(v).into_owned(),
                                    _ => {}
                                }
                            }
                            if let Some(key) = key {
                                info.tag(key, text);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // The length is a float of timestamp ticks, a tick `scale` nanoseconds.
    info.ms = (length * scale as f64 / 1e6) as u64;
    info
}

// ── RIFF (WAV, AVI), AIFF ───────────────────────────────────────────────

/// The chunks of a RIFF file, its lists opened (but for an AVI's `movi`,
/// the frames): `(tag, body, claimed length)` in file order.
fn riff(b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8], u64)> {
    let mut at = 12u64;
    std::iter::from_fn(move || {
        let (tag, n) = (cut(b, at, 4)?, le(b, at + 4, 4)?);
        let body = part(b, at + 8, n);
        at += if tag == b"LIST" && !body.starts_with(b"movi") { 12 } else { 8 + n + (n & 1) };
        Some((tag, body, n))
    })
}

/// A RIFF `LIST INFO` text chunk, as a tag.
fn riff_tag(tag: &[u8], body: &[u8], info: &mut Info) {
    let key = match tag {
        b"INAM" => "title",
        b"IART" => "artist",
        b"IPRD" => "album",
        b"ICRD" => "date",
        _ => return,
    };
    info.tag(key, String::from_utf8_lossy(body));
}

/// WAV: the `fmt ` chunk's codec, rate, channels and bits, and the length
/// of `data` at its byte rate (`data` never longer than the file's `size`).
fn wav(b: &[u8], size: u64) -> Info {
    let mut info = Info::default();
    let mut byte_rate = 0;
    for (tag, body, n) in riff(b) {
        match tag {
            b"fmt " => {
                // An extensible format names its real one in its sub-format.
                let format = le(body, 0, 2).filter(|f| *f != 0xfffe).or(le(body, 24, 2)).unwrap_or(0);
                info = Info {
                    video: Some(false),
                    acodec: wave_format(format).into(),
                    channels: le(body, 2, 2).unwrap_or(0) as u32,
                    rate: le(body, 4, 4).unwrap_or(0) as u32,
                    bits: le(body, 14, 2).unwrap_or(0) as u32,
                    ..info
                };
                byte_rate = le(body, 8, 4).unwrap_or(0);
            }
            b"data" => info.ms = (n.min(size) * 1000).checked_div(byte_rate).unwrap_or(0),
            _ => riff_tag(tag, body, &mut info),
        }
    }
    info
}

/// AVI: `avih` (frame time × frames, picture size) and each stream's
/// `strh`/`strf` (its kind and codec).
fn avi(b: &[u8]) -> Info {
    let mut info = Info::default();
    let mut kind: &[u8] = b"";
    for (tag, body, _) in riff(b) {
        match tag {
            b"avih" => {
                info.video = Some(false);
                info.ms = le(body, 0, 4).unwrap_or(0).saturating_mul(le(body, 16, 4).unwrap_or(0)) / 1000;
                info.width = le(body, 32, 4).unwrap_or(0) as u32;
                info.height = le(body, 36, 4).unwrap_or(0) as u32;
            }
            b"strh" => {
                kind = part(body, 0, 4);
                info.video = Some(info.video == Some(true) || kind == b"vids");
            }
            b"strf" if kind == b"vids" && info.vcodec.is_empty() => info.vcodec = fourcc(part(body, 16, 4)),
            b"strf" if kind == b"auds" && info.acodec.is_empty() => {
                info.acodec = wave_format(le(body, 0, 2).unwrap_or(0)).into();
                info.channels = le(body, 2, 2).unwrap_or(0) as u32;
                info.rate = le(body, 4, 4).unwrap_or(0) as u32;
            }
            _ => riff_tag(tag, body, &mut info),
        }
    }
    info
}

/// AIFF and AIFF-C: the `COMM` chunk's channels, frames, bits and rate (an
/// 80-bit float), and the name and author chunks.
fn aiff(b: &[u8]) -> Info {
    let mut info = Info::default();
    if !b.starts_with(b"FORM") {
        return info;
    }
    let mut at = 12;
    for _ in 0..64 {
        let (Some(tag), Some(n)) = (cut(b, at, 4), be(b, at + 4, 4)) else { break };
        let body = part(b, at + 8, n);
        match tag {
            b"COMM" => {
                // 15 bits of exponent, then 64 of mantissa with its one said.
                let exp = be(body, 8, 2).unwrap_or(0) & 0x7fff;
                let rate = be(body, 10, 8).unwrap_or(0) as f64 * 2f64.powi(exp as i32 - 16383 - 63);
                info = Info {
                    video: Some(false),
                    acodec: if cut(b, 8, 4) == Some(b"AIFC") { fourcc(part(body, 18, 4)) } else { "PCM".into() },
                    channels: be(body, 0, 2).unwrap_or(0) as u32,
                    bits: be(body, 6, 2).unwrap_or(0) as u32,
                    rate: rate as u32,
                    ms: if rate >= 1.0 { (be(body, 2, 4).unwrap_or(0) as f64 * 1000.0 / rate) as u64 } else { 0 },
                    ..info
                };
            }
            b"NAME" => info.tag("title", String::from_utf8_lossy(body)),
            b"AUTH" => info.tag("artist", String::from_utf8_lossy(body)),
            b"ID3 " => id3(body, &mut info),
            _ => {}
        }
        at += 8 + n + (n & 1);
    }
    info
}

// ── MP4 / MOV / 3GP ─────────────────────────────────────────────────────

/// The boxes of `b`, in order: `(type, payload)`. A payload the bytes cut
/// short is given as far as it goes.
fn boxes(b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut at = 0u64;
    std::iter::from_fn(move || {
        let (n, kind) = (be(b, at, 4)?, cut(b, at + 4, 4)?);
        // A size of 1 is said in the next eight bytes; of 0, "to the end".
        let (head, n) = match n {
            1 => (16, be(b, at + 8, 8)?),
            0 => (8, u64::MAX),
            n => (8, n),
        };
        let body = part(b, at.saturating_add(head), n.checked_sub(head)?);
        at = at.saturating_add(n);
        Some((kind, body))
    })
}

fn child<'a>(b: &'a [u8], kind: &[u8]) -> Option<&'a [u8]> {
    boxes(b).find(|(k, _)| *k == kind).map(|(_, body)| body)
}

/// An MP4 or MOV: its top-level boxes walked by seeking, to the `moov`
/// wherever it sits (a file not made for streaming keeps it at the end).
fn iso(f: &mut File, size: u64) -> Info {
    let mut at = 0u64;
    for _ in 0..1024 {
        let h = read_at(f, at, 16);
        let Some(n) = be(&h, 0, 4) else { break };
        let (head, n) = match n {
            1 => (16, be(&h, 8, 8).unwrap_or(0)),
            0 => (8, size.saturating_sub(at)),
            n => (8, n),
        };
        if n < head {
            break;
        }
        if cut(&h, 4, 4) == Some(b"moov") {
            return moov(&read_at(f, at + head, (n - head).min(MOOV)));
        }
        let Some(next) = at.checked_add(n) else { break };
        at = next;
    }
    Info::default()
}

/// A `moov` box's payload: `mvhd` (the length), each `trak`, and `udta`
/// (the tags).
fn moov(b: &[u8]) -> Info {
    let mut info = Info { video: Some(false), ..Info::default() };
    let (mut scale, mut length) = (None, None);
    for (kind, body) in boxes(b) {
        match kind {
            // Version 1 keeps its times and its length in 64 bits.
            b"mvhd" if body.first() == Some(&1) => (scale, length) = (be(body, 20, 4), be(body, 24, 8)),
            b"mvhd" => (scale, length) = (be(body, 12, 4), be(body, 16, 4)),
            // A fragmented file says its whole length here.
            b"mvex" if length.unwrap_or(0) == 0 => {
                let mehd = child(body, b"mehd").unwrap_or(&[]);
                length = be(mehd, 4, if mehd.first() == Some(&1) { 8 } else { 4 });
            }
            b"trak" => trak(body, &mut info),
            b"udta" => udta(body, &mut info),
            _ => {}
        }
    }
    info.ms = length.unwrap_or(0).saturating_mul(1000).checked_div(scale.unwrap_or(0)).unwrap_or(0);
    info
}

/// One track: its handler (picture or sound), its first sample entry (the
/// codec), and a picture's size from `tkhd`. The first of each kind is told.
fn trak(b: &[u8], info: &mut Info) {
    let Some(mdia) = child(b, b"mdia") else { return };
    let entry = child(mdia, b"minf")
        .and_then(|b| child(b, b"stbl"))
        .and_then(|b| child(b, b"stsd"))
        .map_or(&[][..], |b| part(b, 8, u64::MAX));
    let codec = fourcc(part(entry, 4, 4));
    match child(mdia, b"hdlr").map(|h| part(h, 8, 4)) {
        Some(b"vide") if info.video != Some(true) => {
            (info.video, info.vcodec) = (Some(true), codec);
            // `tkhd` ends with its matrix, width and height (16.16); a
            // matrix that turns the picture a quarter swaps the two.
            let t = child(b, b"tkhd").unwrap_or(&[]);
            let at = (t.len() as u64).saturating_sub(44);
            let (w, h) = (be(t, at + 36, 2).unwrap_or(0) as u32, be(t, at + 40, 2).unwrap_or(0) as u32);
            let turned = be(t, at, 4) == Some(0) && be(t, at + 4, 4).is_some_and(|x| x != 0);
            (info.width, info.height) = if turned { (h, w) } else { (w, h) };
        }
        Some(b"soun") if info.acodec.is_empty() => {
            info.acodec = codec;
            info.channels = be(entry, 24, 2).unwrap_or(0) as u32;
            info.rate = be(entry, 32, 2).unwrap_or(0) as u32;
        }
        _ => {}
    }
}

/// The tags: iTunes' `meta`/`ilst` items, or QuickTime's own text boxes.
fn udta(b: &[u8], info: &mut Info) {
    let key = |kind: &[u8]| match kind {
        b"\xa9nam" => Some("title"),
        b"\xa9ART" => Some("artist"),
        b"\xa9alb" => Some("album"),
        b"\xa9day" => Some("date"),
        _ => None,
    };
    for (kind, body) in boxes(b) {
        if let Some(k) = key(kind) {
            // QuickTime: a length, a language, the text.
            info.tag(k, String::from_utf8_lossy(part(body, 4, be(body, 0, 2).unwrap_or(0))));
        }
        if kind != b"meta" {
            continue;
        }
        // ISO's `meta` starts with a version and flags; QuickTime's does not.
        let inner = if child(body, b"hdlr").is_some() { body } else { part(body, 4, u64::MAX) };
        for (kind, item) in boxes(child(inner, b"ilst").unwrap_or(&[])) {
            let value = part(child(item, b"data").unwrap_or(&[]), 8, u64::MAX);
            match key(kind) {
                Some(k) => info.tag(k, String::from_utf8_lossy(value)),
                None if kind == b"trkn" => {
                    info.tag("track", be(value, 2, 2).filter(|n| *n > 0).map(|n| n.to_string()).unwrap_or_default())
                }
                None => {}
            }
        }
    }
}

// ── FLV, ASF ────────────────────────────────────────────────────────────

/// FLV: the header's stream flags, and the `onMetaData` script tag's
/// numbers (length, picture size, codecs).
fn flv(b: &[u8]) -> Info {
    let mut info = Info::default();
    if !b.starts_with(b"FLV") {
        return info;
    }
    info.video = be(b, 4, 1).map(|flags| flags & 1 != 0);
    // After the header and the first back-pointer: a script tag (18).
    let tag = be(b, 5, 4).unwrap_or(9) + 4;
    let d = if be(b, tag, 1) == Some(18) { part(b, tag + 11, be(b, tag + 1, 3).unwrap_or(0)) } else { &[] };
    // AMF0: the string "onMetaData", then an array (8) or object (3) of
    // name and value pairs.
    let mut at = match (d.starts_with(b"\x02\x00\x0aonMetaData"), d.get(13)) {
        (true, Some(8)) => 18,
        (true, Some(3)) => 14,
        _ => return info,
    };
    for _ in 0..256 {
        let Some(key) = be(d, at, 2).and_then(|n| cut(d, at + 2, n)) else { break };
        at += 2 + key.len() as u64;
        match be(d, at, 1) {
            Some(0) => {
                let Some(v) = be(d, at + 1, 8).map(f64::from_bits) else { break };
                at += 9;
                match key {
                    b"duration" => info.ms = (v * 1000.0) as u64,
                    b"width" => info.width = v as u32,
                    b"height" => info.height = v as u32,
                    b"audiosamplerate" => info.rate = v as u32,
                    b"videocodecid" => {
                        info.vcodec = match v as u32 {
                            2 => "Sorenson H.263",
                            4 | 5 => "VP6",
                            7 => "H.264",
                            _ => "",
                        }
                        .into();
                    }
                    b"audiocodecid" => {
                        info.acodec = match v as u32 {
                            0 | 3 => "PCM",
                            1 => "ADPCM",
                            2 => "MP3",
                            10 => "AAC",
                            11 => "Speex",
                            _ => "",
                        }
                        .into();
                    }
                    _ => {}
                }
            }
            Some(1) => {
                if key == b"stereo" {
                    info.channels = 1 + be(d, at + 1, 1).unwrap_or(0).min(1) as u32;
                }
                at += 2;
            }
            Some(2) => {
                let Some(v) = be(d, at + 1, 2).and_then(|n| cut(d, at + 3, n)) else { break };
                at += 3 + v.len() as u64;
                match key {
                    b"title" => info.tag("title", String::from_utf8_lossy(v)),
                    b"artist" => info.tag("artist", String::from_utf8_lossy(v)),
                    _ => {}
                }
            }
            _ => break,
        }
    }
    info
}

/// ASF (WMV, WMA): the header's objects, each named by a GUID (its first
/// four bytes tell them apart): File Properties (the play time, less the
/// preroll), Stream Properties (picture or sound) and Content Description.
fn asf(b: &[u8]) -> Info {
    let mut info = Info::default();
    if le(b, 0, 4) != Some(0x75B2_2630) {
        return info;
    }
    info.video = Some(false);
    let mut at = 30u64;
    for _ in 0..256 {
        let (Some(guid), Some(n)) = (le(b, at, 4), le(b, at + 16, 8)) else { break };
        let o = part(b, at + 24, n.saturating_sub(24));
        match guid {
            // 100 ns units, then milliseconds.
            0x8CAB_DCA1 => info.ms = (le(o, 40, 8).unwrap_or(0) / 10_000).saturating_sub(le(o, 56, 8).unwrap_or(0)),
            0xB7DC_0791 => match le(o, 0, 4) {
                // A WAVEFORMATEX.
                Some(0xF869_9E40) if info.acodec.is_empty() => {
                    info.acodec = wave_format(le(o, 54, 2).unwrap_or(0)).into();
                    info.channels = le(o, 56, 2).unwrap_or(0) as u32;
                    info.rate = le(o, 58, 4).unwrap_or(0) as u32;
                }
                // A size, then a BITMAPINFOHEADER.
                Some(0xBC19_EFC0) if info.video != Some(true) => {
                    info.video = Some(true);
                    info.width = le(o, 54, 4).unwrap_or(0) as u32;
                    info.height = le(o, 58, 4).unwrap_or(0) as u32;
                    info.vcodec = fourcc(part(o, 81, 4));
                }
                _ => {}
            },
            0x75B2_2633 => {
                let (title, author) = (le(o, 0, 2).unwrap_or(0), le(o, 2, 2).unwrap_or(0));
                info.tag("title", utf16(part(o, 10, title), false));
                info.tag("artist", utf16(part(o, 10 + title, author), false));
            }
            _ => {}
        }
        match at.checked_add(n) {
            Some(next) if n >= 24 => at = next,
            _ => break,
        }
    }
    info
}

// ── MIDI ────────────────────────────────────────────────────────────────

/// A MIDI variable-length number at `at`: `(value, width)`.
fn varlen(b: &[u8], at: u64) -> Option<(u64, u64)> {
    let mut v = 0;
    for i in 0..4 {
        let x = be(b, at + i, 1)?;
        v = v << 7 | (x & 0x7f);
        if x & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

/// A standard MIDI file: its header (format, tracks, division) and each
/// track's events walked for its name, the tempo changes and its last
/// tick; the length is the ticks played at those tempos.
fn midi(b: &[u8]) -> Info {
    let mut info = Info::default();
    let (Some(b"MThd"), Some(format), Some(count), Some(division)) =
        (cut(b, 0, 4), be(b, 8, 2), be(b, 10, 2), be(b, 12, 2))
    else {
        return info;
    };
    let (mut tempos, mut names, mut end) = (Vec::new(), Vec::new(), 0u64);
    let mut at = 8 + be(b, 4, 4).unwrap_or(6);
    for _ in 0..count {
        let (Some(tag), Some(n)) = (cut(b, at, 4), be(b, at + 4, 4)) else { break };
        let t = part(b, at + 8, n);
        at += 8 + n;
        if tag != b"MTrk" {
            continue;
        }
        let (mut p, mut tick, mut status) = (0u64, 0u64, 0u64);
        while let Some((delta, w)) = varlen(t, p) {
            p += w;
            tick += delta;
            // A data byte first: the last status stands (running status).
            match be(t, p, 1) {
                Some(x) if x & 0x80 != 0 => (status, p) = (x, p + 1),
                Some(_) => {}
                None => break,
            }
            match status {
                0xFF => {
                    let (Some(kind), Some((n, w))) = (be(t, p, 1), varlen(t, p + 1)) else { break };
                    let data = part(t, p + 1 + w, n);
                    p += 1 + w + n;
                    match kind {
                        0x03 if names.len() < 16 => names.push(String::from_utf8_lossy(data).trim().to_string()),
                        0x51 if tempos.len() < 4096 => tempos.push((tick, be(data, 0, 3).unwrap_or(500_000))),
                        0x2F => break,
                        _ => {}
                    }
                }
                0xF0 | 0xF7 => match varlen(t, p) {
                    Some((n, w)) => p += w + n,
                    None => break,
                },
                0xC0..=0xDF => p += 1,
                0x80..=0xEF => p += 2,
                _ => break,
            }
        }
        end = end.max(tick);
    }
    info.ms = if division & 0x8000 != 0 {
        // SMPTE time: frames a second (a negative byte), ticks a frame.
        (end * 1000).checked_div((256 - (division >> 8)) * (division & 0xff)).unwrap_or(0)
    } else {
        // Ticks a quarter note, a quarter note 500 000 µs until a tempo says.
        tempos.sort_by_key(|t| t.0);
        let (mut us, mut last, mut tempo) = (0u128, 0u64, 500_000u64);
        for &(tick, next) in tempos.iter().chain([&(end, 0)]) {
            us += u128::from(tick - last) * u128::from(tempo);
            (last, tempo) = (tick, next);
        }
        (us / 1000).checked_div(u128::from(division)).unwrap_or(0) as u64
    };
    let kind = ["0 (one track)", "1 (tracks played together)", "2 (separate patterns)"];
    info.tags.push(("format", kind.get(format as usize).map_or(format.to_string(), |k| k.to_string())));
    info.tags.push(("tracks", count.to_string()));
    info.tags.push((
        "division",
        if division & 0x8000 != 0 {
            format!("{} frames a second × {} ticks", 256 - (division >> 8), division & 0xff)
        } else {
            format!("{division} ticks a quarter note")
        },
    ));
    if let Some(&(_, us)) = tempos.first().filter(|t| t.1 > 0) {
        info.tags.push(("tempo", format!("{} BPM", (6e9 / us as f64).round() / 100.0)));
    }
    names.retain(|n| !n.is_empty());
    info.tag("track names", names.join(", "));
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    /// A chunk with a 4-byte length after its tag: big-endian (`true`) or little.
    fn chunk(tag: &[u8], body: &[u8], big: bool) -> Vec<u8> {
        let n = body.len() as u32;
        cat(&[tag, &if big { n.to_be_bytes() } else { n.to_le_bytes() }, body])
    }

    /// An MP4 box: its size (itself included), its type, its payload.
    fn bx(kind: &[u8], body: &[u8]) -> Vec<u8> {
        cat(&[&(body.len() as u32 + 8).to_be_bytes(), kind, body])
    }

    /// An EBML element with a one-byte size.
    fn el(id: &[u8], body: &[u8]) -> Vec<u8> {
        cat(&[id, &[0x80 | body.len() as u8], body])
    }

    fn tags(info: &Info) -> Vec<(&str, &str)> {
        info.tags.iter().map(|(k, v)| (*k, v.as_str())).collect()
    }

    #[test]
    fn a_wav_reports_its_length_and_its_sound() {
        let fmt = cat(&[&[1, 0, 1, 0], &8000u32.to_le_bytes(), &8000u32.to_le_bytes(), &[1, 0, 8, 0]]);
        let list = cat(&[b"INFO", &chunk(b"INAM", b"Sample\0\0", false)]);
        let mut b = cat(&[b"RIFF\0\0\0\0WAVE", &chunk(b"fmt ", &fmt, false), &chunk(b"LIST", &list, false)]);
        b.extend_from_slice(b"data");
        b.extend_from_slice(&16000u32.to_le_bytes());
        let info = wav(&b, 1 << 20);
        assert_eq!((info.ms, info.codec().as_str()), (2000, "PCM, 8 kHz, mono, 8-bit"));
        assert_eq!(tags(&info), [("title", "Sample")]);
        assert_eq!(info.video, Some(false));
        // A streamed WAV claims 4 GB of data: the file's size is the bound.
        assert_eq!(wav(&b, 8000).ms, 1000);
    }

    #[test]
    fn an_mp3_counts_its_frames_or_divides_by_its_bitrate() {
        // MPEG-1 Layer III, 128 kbps, 44.1 kHz, stereo.
        let head = [0xff, 0xfb, 0x90, 0x00];
        let cbr = mpeg_audio(&head, 16000);
        assert_eq!((cbr.ms, cbr.codec().as_str()), (1000, "MP3, 128 kbps, 44.1 kHz, stereo"));
        // A Xing frame after 32 bytes of side information: 38 frames of 1152.
        let xing = cat(&[b"junk", &head, &[0; 32], b"Xing", &[0, 0, 0, 1], &38u32.to_be_bytes()]);
        let vbr = mpeg_audio(&xing, 8000);
        assert_eq!((vbr.ms, vbr.kbps), (992, 65));
        // MPEG-2 Layer III, 64 kbps, 22.05 kHz, mono: its own table and rate.
        let v2 = mpeg_audio(&[0xff, 0xf3, 0x80, 0xc0], 8000);
        assert_eq!((v2.ms, v2.codec().as_str()), (1000, "MP3, 64 kbps, 22.05 kHz, mono"));
        assert_eq!(mpeg_audio(&[0xff, 0xff, 0xff, 0xff], 8000).ms, 0);
    }

    #[test]
    fn id3_text_is_read_in_each_encoding() {
        let frame = |id: &[u8], body: &[u8]| cat(&[&chunk(id, &[], true)[..8], &[0, 0], body]);
        let mut frames = frame(b"TIT2", b"\0Sample");
        frames[7] = 7;
        let mut artist = frame(b"TPE1", b"\x01\xff\xfeA\0d\0a\0");
        artist[7] = 9;
        let mut album = frame(b"TALB", b"\x03\xc3\x89t\xc3\xa9\0");
        album[7] = 6;
        let mut picture = frame(b"APIC", b"\0image");
        picture[7] = 6;
        frames = cat(&[&picture, &frames, &artist, &album]);
        let b = cat(&[b"ID3\x04\0\0\0\0\0", &[frames.len() as u8], &frames, &[0xff, 0xfb]]);
        assert_eq!(id3_len(&b), b.len() as u64 - 2);
        let mut info = Info::default();
        id3(&b, &mut info);
        assert_eq!(tags(&info), [("title", "Sample"), ("artist", "Ada"), ("album", "Été")]);
        // A frame longer than the tag stops the walk; nothing panics.
        let mut info = Info::default();
        id3(b"ID3\x03\0\0\0\0\0\x0eTIT2\0\0\xff\xff\0\0\0S", &mut info);
        assert!(info.tags.is_empty());
    }

    #[test]
    fn an_adts_file_counts_its_frames() {
        // AAC-LC, 44.1 kHz, stereo, frames of 7 bytes (a header alone).
        let b = [0xff, 0xf1, 0x50, 0x80, 0x00, 0xe0, 0xfc].repeat(43);
        let info = adts(&b, b.len() as u64);
        assert_eq!((info.ms, info.codec().as_str()), (998, "AAC-LC, 44.1 kHz, stereo"));
        // Half of the file walked: the length is in proportion.
        assert_eq!(adts(&b, 2 * b.len() as u64).ms, 1996);
        assert_eq!(adts(b"not aac", 7), Info::default());
    }

    #[test]
    fn an_amr_counts_its_frames() {
        let b = cat(&[b"#!AMR\n", &cat(&[&[0x3c], &[0; 31]]).repeat(50)]);
        let info = amr(&b, b.len() as u64);
        assert_eq!((info.ms, info.codec().as_str()), (1000, "AMR-NB, 8 kHz, mono"));
        assert_eq!(amr(b"#!AMR-WB\n\x04", 27).rate, 16000);
    }

    #[test]
    fn a_flac_reports_its_streaminfo_and_comments() {
        let x: u64 = 44100 << 44 | 1 << 41 | 15 << 36 | 88200;
        let info_block = cat(&[&[0; 10], &x.to_be_bytes(), &[0; 16]]);
        let comments = cat(&[
            &0u32.to_le_bytes(),
            &3u32.to_le_bytes(),
            &chunk(b"", b"TITLE=Sample", false),
            &chunk(b"", b"artist=Ada", false),
            &chunk(b"", b"ENCODER=x", false),
        ]);
        let b = cat(&[b"fLaC", &[0, 0, 0, 34], &info_block, &[0x84, 0, 0, comments.len() as u8], &comments]);
        let info = flac(&b);
        assert_eq!((info.ms, info.codec().as_str()), (2000, "FLAC, 44.1 kHz, stereo, 16-bit"));
        assert_eq!(tags(&info), [("title", "Sample"), ("artist", "Ada")]);
        // A comment count the block does not hold is only a claim.
        let mut info = Info::default();
        vorbis_comments(&[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff], &mut info);
        assert!(info.tags.is_empty());
    }

    fn page(granule: u64, serial: u32, body: &[u8]) -> Vec<u8> {
        cat(&[b"OggS\0\0", &granule.to_le_bytes(), &serial.to_le_bytes(), &[0; 8], &[1, body.len() as u8], body])
    }

    #[test]
    fn an_ogg_reads_its_length_from_its_last_page() {
        let opus = cat(&[
            &page(0, 7, &cat(&[b"OpusHead\x01\x02", &312u16.to_le_bytes(), &[0; 7]])),
            &page(0, 7, &cat(&[b"OpusTags", &[0; 4], &1u32.to_le_bytes(), &chunk(b"", b"TITLE=Sample", false)])),
            &page(48312, 7, b"sound"),
            &page(99999, 8, b"another stream"),
        ]);
        let info = ogg(&opus, &opus[40..]);
        assert_eq!((info.ms, info.codec().as_str(), info.video), (1000, "Opus, 48 kHz, stereo", Some(false)));
        assert_eq!(tags(&info), [("title", "Sample")]);
        let vorbis = cat(&[
            &page(0, 1, &cat(&[b"\x01vorbis", &[0; 4], &[2], &44100u32.to_le_bytes()])),
            &page(88200, 1, b"sound"),
        ]);
        let info = ogg(&vorbis, &vorbis);
        assert_eq!((info.ms, info.codec().as_str()), (2000, "Vorbis, 44.1 kHz, stereo"));
        assert_eq!(ogg(b"OggS", b"OggS"), Info::default());
    }

    #[test]
    fn a_matroska_reports_its_tracks_length_and_tags() {
        let video = cat(&[
            &el(&[0x83], &[1]),
            &el(&[0x86], b"V_VP9"),
            &el(&[0xE0], &cat(&[&el(&[0xB0], &[64]), &el(&[0xBA], &[48])])),
        ]);
        let audio = cat(&[
            &el(&[0x83], &[2]),
            &el(&[0x86], b"A_OPUS"),
            &el(&[0xE1], &cat(&[&el(&[0xB5], &48000f32.to_be_bytes()), &el(&[0x9F], &[2])])),
        ]);
        let info_el = cat(&[&el(&[0x2A, 0xD7, 0xB1], &[0x0F, 0x42, 0x40]), &el(&[0x44, 0x89], &1000f32.to_be_bytes())]);
        let tag = |targets: &[u8], name: &[u8], text: &[u8]| {
            el(
                &[0x73, 0x73],
                &cat(&[
                    &el(&[0x63, 0xC0], targets),
                    &el(&[0x67, 0xC8], &cat(&[&el(&[0x45, 0xA3], name), &el(&[0x44, 0x87], text)])),
                ]),
            )
        };
        let tags_el = cat(&[&tag(&el(&[0x63, 0xC5], &[1]), b"TITLE", b"a track's own"), &tag(&[], b"ARTIST", b"Ada")]);
        let segment = |tracks: &[u8]| {
            let body = cat(&[
                &el(&[0x15, 0x49, 0xA9, 0x66], &info_el),
                &el(&[0x16, 0x54, 0xAE, 0x6B], tracks),
                &el(&[0x12, 0x54, 0xC3, 0x67], &tags_el),
                &el(&[0x1F, 0x43, 0xB6, 0x75], &el(&[0x15, 0x49, 0xA9, 0x66], &el(&[0x44, 0x89], &9f32.to_be_bytes()))),
            ]);
            // The segment's size is "unknown": it runs to the end of the file.
            cat(&[
                &el(&[0x1A, 0x45, 0xDF, 0xA3], b""),
                &[0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
                &body,
            ])
        };
        let info = matroska(&segment(&cat(&[&el(&[0xAE], &audio), &el(&[0xAE], &video)])));
        assert_eq!((info.width, info.height, info.ms, info.video), (64, 48, 1000, Some(true)));
        assert_eq!(info.codec(), "VP9, Opus, 48 kHz, stereo");
        assert_eq!(tags(&info), [("artist", "Ada")]);
        // Sound alone is no film.
        assert_eq!(matroska(&segment(&el(&[0xAE], &audio))).video, Some(false));
        assert_eq!(matroska(&[0xff; 64]), Info::default());
    }

    #[test]
    fn an_aiff_reads_its_80_bit_rate() {
        let comm = cat(&[&[0, 2], &44100u32.to_be_bytes(), &[0, 16], &[0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0]]);
        let b = cat(&[b"FORM\0\0\0\0AIFF", &chunk(b"NAME", b"Sample", true), &chunk(b"COMM", &comm, true)]);
        let info = aiff(&b);
        assert_eq!((info.ms, info.codec().as_str()), (1000, "PCM, 44.1 kHz, stereo, 16-bit"));
        assert_eq!(tags(&info), [("title", "Sample")]);
    }

    #[test]
    fn an_avi_reports_its_frames_and_its_streams() {
        let mut avih = [0u8; 40];
        avih[0..4].copy_from_slice(&40_000u32.to_le_bytes());
        avih[16..20].copy_from_slice(&25u32.to_le_bytes());
        avih[32] = 64;
        avih[36] = 48;
        let strl = |kind: &[u8], strf: &[u8]| {
            chunk(b"LIST", &cat(&[b"strl", &chunk(b"strh", kind, false), &chunk(b"strf", strf, false)]), false)
        };
        let hdrl = cat(&[
            b"hdrl",
            &chunk(b"avih", &avih, false),
            &strl(b"vids", &cat(&[&[0; 16], b"FMP4"])),
            &strl(b"auds", &cat(&[&[0x55, 0, 2, 0], &44100u32.to_le_bytes()])),
        ]);
        let b = cat(&[b"RIFF\0\0\0\0AVI ", &chunk(b"LIST", &hdrl, false), &chunk(b"LIST", b"moviavih", false)]);
        let info = avi(&b);
        assert_eq!((info.width, info.height, info.ms, info.video), (64, 48, 1000, Some(true)));
        assert_eq!(info.codec(), "MPEG-4, MP3, 44.1 kHz, stereo");
    }

    fn movie(tkhd_tail: &[u8]) -> Vec<u8> {
        let mvhd = cat(&[&[0; 12], &600u32.to_be_bytes(), &1200u32.to_be_bytes()]);
        let media = |handler: &[u8], entry: &[u8]| {
            let stsd =
                bx(b"stsd", &cat(&[&[0; 8], &bx(entry, &[0; 28])[..24], &[0, 2, 0, 16, 0, 0, 0, 0, 0xAC, 0x44, 0, 0]]));
            bx(b"mdia", &cat(&[&bx(b"hdlr", &cat(&[&[0; 8], handler])), &bx(b"minf", &bx(b"stbl", &stsd))]))
        };
        let film = bx(b"trak", &cat(&[&bx(b"tkhd", &cat(&[&[0; 40], tkhd_tail])), &media(b"vide", b"avc1")]));
        let sound = bx(b"trak", &media(b"soun", b"mp4a"));
        let item = |kind: &[u8], value: &[u8]| bx(kind, &bx(b"data", &cat(&[&[0, 0, 0, 1, 0, 0, 0, 0], value])));
        let ilst = bx(
            b"ilst",
            &cat(&[&item(b"\xa9nam", b"Sample"), &item(b"\xa9ART", b"Ada"), &item(b"trkn", &[0, 0, 0, 3, 0, 9])]),
        );
        let udta = bx(b"udta", &bx(b"meta", &cat(&[&[0; 4], &bx(b"hdlr", &[0; 8]), &ilst])));
        cat(&[&bx(b"mvhd", &mvhd), &sound, &film, &udta])
    }

    fn matrix(a: u32, b: u32, w: u32, h: u32) -> Vec<u8> {
        cat(&[&a.to_be_bytes(), &b.to_be_bytes(), &[0; 28], &(w << 16).to_be_bytes(), &(h << 16).to_be_bytes()])
    }

    #[test]
    fn an_mp4_reports_its_size_length_codecs_and_tags() {
        let info = moov(&movie(&matrix(0x10000, 0, 64, 48)));
        assert_eq!((info.width, info.height, info.ms, info.video), (64, 48, 2000, Some(true)));
        assert_eq!(info.codec(), "H.264, AAC, 44.1 kHz, stereo");
        assert_eq!(tags(&info), [("title", "Sample"), ("artist", "Ada"), ("track", "3")]);
        // A phone's film, turned a quarter: the window gets the upright size.
        let turned = moov(&movie(&matrix(0, 0x10000, 64, 48)));
        assert_eq!((turned.width, turned.height), (48, 64));
        // Sizes that lie: a box larger than its parent, one smaller than its header.
        assert_eq!(moov(&[0xff, 0xff, 0xff, 0xff, b'm', b'v', b'h', b'd', 0]).ms, 0);
        assert_eq!(moov(&[0, 0, 0, 4, b't', b'r', b'a', b'k']).video, Some(false));
    }

    #[test]
    fn a_moov_at_the_end_of_the_file_is_found_by_seeking() {
        let b =
            cat(&[&bx(b"ftyp", b"isom"), &bx(b"mdat", &[7; 5000]), &bx(b"moov", &movie(&matrix(0x10000, 0, 64, 48)))]);
        let f = crate::scratch::file("late.mp4", &b);
        let info = probe(&f, "mp4").unwrap();
        assert_eq!((info.width, info.height, info.ms), (64, 48, 2000));
        // QuickTime's own tags sit in `udta` as length, language, text.
        let qt = bx(b"udta", &bx(b"\xa9nam", &cat(&[&[0, 6, 0, 0], b"Sample"])));
        assert_eq!(tags(&moov(&qt)), [("title", "Sample")]);
    }

    #[test]
    fn an_flv_reads_its_metadata_script() {
        let num = |k: &[u8], v: f64| cat(&[&(k.len() as u16).to_be_bytes(), k, &[0], &v.to_be_bytes()]);
        let data = cat(&[
            b"\x02\x00\x0aonMetaData\x08\0\0\0\x04",
            &num(b"duration", 1.5),
            &num(b"width", 64.0),
            &num(b"height", 48.0),
            &num(b"videocodecid", 7.0),
            b"\0\x06stereo\x01\x01",
            b"\0\x05title\x02\0\x06Sample",
        ]);
        let b = cat(&[b"FLV\x01\x05\0\0\0\x09\0\0\0\0\x12\0\0", &[data.len() as u8], &[0; 7], &data]);
        let info = flv(&b);
        assert_eq!((info.width, info.height, info.ms, info.video), (64, 48, 1500, Some(true)));
        assert_eq!((info.codec().as_str(), tags(&info)), ("H.264, stereo", vec![("title", "Sample")]));
        assert_eq!(flv(b"FLV\x01\x04\0\0\0\x09").video, Some(false));
    }

    #[test]
    fn an_asf_reads_its_header_objects() {
        let object = |guid: u32, body: &[u8]| {
            cat(&[&guid.to_le_bytes(), &[0; 12], &(body.len() as u64 + 24).to_le_bytes(), body])
        };
        let mut file = [0u8; 80];
        file[40..48].copy_from_slice(&40_000_000u64.to_le_bytes());
        file[56..64].copy_from_slice(&3000u64.to_le_bytes());
        let mut film = [0u8; 85];
        film[0..4].copy_from_slice(&0xBC19_EFC0u32.to_le_bytes());
        film[54] = 64;
        film[58] = 48;
        film[81..85].copy_from_slice(b"WMV2");
        let mut sound = [0u8; 72];
        sound[0..4].copy_from_slice(&0xF869_9E40u32.to_le_bytes());
        sound[54..56].copy_from_slice(&0x161u16.to_le_bytes());
        sound[56] = 2;
        sound[58..62].copy_from_slice(&44100u32.to_le_bytes());
        let text = cat(&[&[12, 0, 6, 0, 0, 0, 0, 0, 0, 0], b"S\0a\0m\0p\0l\0e\0A\0d\0a\0"]);
        let b = cat(&[
            &object(0x75B2_2630, &[0; 6])[..30],
            &object(0x8CAB_DCA1, &file),
            &object(0xB7DC_0791, &film),
            &object(0xB7DC_0791, &sound),
            &object(0x75B2_2633, &text),
        ]);
        let info = asf(&b);
        assert_eq!((info.width, info.height, info.ms, info.video), (64, 48, 1000, Some(true)));
        assert_eq!(info.codec(), "WMV2, WMA, 44.1 kHz, stereo");
        assert_eq!(tags(&info), [("title", "Sample"), ("artist", "Ada")]);
    }

    #[test]
    fn a_midi_is_timed_by_its_ticks_and_tempos() {
        // 480 ticks a quarter: 480 ticks at 120 BPM, then 480 at 240 BPM.
        let conductor = cat(&[
            b"\0\xff\x51\x03\x07\xa1\x20",
            b"\0\xff\x03\x04Lead",
            b"\x83\x60\xff\x51\x03\x03\xd0\x90",
            b"\x83\x60\xff\x2f\0",
        ]);
        // A note on, its release by running status, a program change.
        let notes = b"\0\x90\x3c\x40\x87\x40\x3c\0\0\xc0\x05\0\xff\x03\x04Bass\0\xff\x2f\0";
        let b = cat(&[
            b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0",
            &chunk(b"MTrk", &conductor, true),
            &chunk(b"MTrk", notes, true),
        ]);
        let info = midi(&b);
        assert_eq!(info.ms, 750);
        assert_eq!(
            tags(&info),
            [
                ("format", "1 (tracks played together)"),
                ("tracks", "2"),
                ("division", "480 ticks a quarter note"),
                ("tempo", "120 BPM"),
                ("track names", "Lead, Bass"),
            ]
        );
        // SMPTE time: 25 frames a second, 40 ticks a frame, 1000 ticks.
        let b = cat(&[b"MThd\0\0\0\x06\0\0\0\x01\xe7\x28", &chunk(b"MTrk", b"\x87\x68\xff\x2f\0", true)]);
        assert_eq!(midi(&b).ms, 1000);
        // A track that claims more than the file holds, and events cut short.
        assert_eq!(midi(b"MThd\0\0\0\x06\0\x01\xff\xff\x01\xe0MTrk\xff\xff\xff\xff\0\x90\x3c").ms, 0);
        assert_eq!(midi(b"MTrk"), Info::default());
    }

    #[test]
    fn hostile_bytes_never_panic() {
        // Every parser, over every prefix of bytes that open like its format
        // and then lie about every length.
        for magic in [
            &b"RIFF\xff\xff\xff\xffWAVEfmt "[..],
            b"RIFF\xff\xff\xff\xffAVI LIST",
            b"fLaC\0",
            b"OggS\0",
            b"FORM\0\0\0\0AIFFCOMM",
            b"#!AMR\n",
            b"FLV\x01\x05\0\0\0\x09\0\0\0\0\x12",
            b"\x30\x26\xb2\x75",
            b"MThd\0\0\0\x06\0\x01\xff\xff\0\x01MTrk",
            b"ID3\x04\0\x40",
            b"\x1a\x45\xdf\xa3\x80\x18\x53\x80\x67\xff",
            b"\0\0\0\x01moov",
        ] {
            let b = cat(&[magic, &[0xff; 96]]);
            for n in 0..=b.len() {
                let b = &b[..n];
                let mut info = Info::default();
                id3(b, &mut info);
                vorbis_comments(b, &mut info);
                let _ = (wav(b, u64::MAX), avi(b), flac(b), ogg(b, b), aiff(b), amr(b, 0), flv(b), asf(b), midi(b));
                let _ = (matroska(b), moov(b), mpeg_audio(b, u64::MAX), adts(b, u64::MAX));
            }
        }
    }
}
