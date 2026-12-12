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
    /// A picture's frames a second.
    pub fps: f64,
    /// More lines of the file's own, their keys made as it is read (a
    /// module's sample names, a film's chapters), after the tags.
    pub lines: Vec<(String, String)>,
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
            6 => s.push("5.1".into()),
            8 => s.push("7.1".into()),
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
    pub(crate) fn tag(&mut self, k: &'static str, v: impl AsRef<str>) {
        let v = v.as_ref().split('\0').next().unwrap_or("").trim();
        if !v.is_empty() && !self.tags.iter().any(|t| t.0 == k) {
            self.tags.push((k, v.chars().take(400).collect()));
        }
    }
}

/// Frames a second as they are said: `25`, `29.97`, `23.976`.
pub fn fps_text(fps: f64) -> String {
    let s = format!("{fps:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Milliseconds as a place in a recording: `1:02`, `1:02:03`.
pub(crate) fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s < 3600 {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    }
}

/// One stream of a container that holds several.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Stream {
    /// `video`, `audio` or `subtitles`.
    pub kind: &'static str,
    pub codec: String,
    pub lang: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub rate: u32,
    pub channels: u32,
    pub bits: u32,
}

impl Stream {
    /// `AC-3, 48 kHz, 5.1, eng, Commentary`: what is known of it.
    fn line(&self) -> String {
        let sound = Info { rate: self.rate, channels: self.channels, ..Info::default() };
        let mut s = vec![self.codec.clone()];
        if self.width > 0 && self.height > 0 {
            s.push(format!("{} × {}", self.width, self.height));
        }
        if self.fps > 0.0 {
            s.push(format!("{} fps", fps_text(self.fps)));
        }
        s.extend(sound.sound_parts());
        s.extend([self.lang.clone(), self.name.clone()]);
        s.retain(|p| !p.is_empty());
        s.join(", ")
    }
}

/// A container's streams, told: the first picture and the first sound
/// are the file's own numbers; when there is more to say (a second
/// sound track, subtitles) every stream gets a line, with its language.
pub(crate) fn streams(info: &mut Info, all: &[Stream]) {
    info.video = Some(all.iter().any(|s| s.kind == "video"));
    if let Some(v) = all.iter().find(|s| s.kind == "video") {
        (info.vcodec, info.width, info.height, info.fps) = (v.codec.clone(), v.width, v.height, v.fps);
    }
    if let Some(a) = all.iter().find(|s| s.kind == "audio") {
        (info.acodec, info.rate, info.channels, info.bits) = (a.codec.clone(), a.rate, a.channels, a.bits);
    }
    let count = |kind| all.iter().filter(|s| s.kind == kind).count();
    if count("audio") < 2 && count("subtitles") == 0 {
        if let Some(a) = all.iter().find(|s| s.kind == "audio") {
            info.tag("language", &a.lang);
        }
        return;
    }
    for kind in ["video", "audio", "subtitles"] {
        let of = all.iter().filter(|s| s.kind == kind).take(32);
        for (i, s) in of.enumerate() {
            let key = if count(kind) > 1 { format!("{kind} {}", i + 1) } else { kind.to_string() };
            info.lines.push((key, s.line()));
        }
    }
}

/// A chapter, as a line: its number, where it starts and its name.
pub(crate) fn chapter(info: &mut Info, ms: u64, title: &str) {
    let n = info.lines.iter().filter(|l| l.0.starts_with("chapter ")).count() + 1;
    if n <= 100 {
        info.lines.push((format!("chapter {n}"), format!("{} {}", clock(ms), title.trim()).trim().to_string()));
    }
}

/// An embedded picture, noted: its kind, its pixels (`dims`, or what its
/// own first bytes `data` say) and its `bytes`. The first one is told.
pub(crate) fn cover(info: &mut Info, mime: &str, data: &[u8], dims: (u64, u64), bytes: u64) {
    const KINDS: [(&[u8], &str); 5] =
        [(b"\xff\xd8", "JPEG"), (b"\x89PNG", "PNG"), (b"GIF8", "GIF"), (b"RIFF", "WebP"), (b"BM", "BMP")];
    let kind = KINDS
        .iter()
        .find(|(m, _)| data.starts_with(m))
        .map_or_else(|| mime.rsplit('/').next().unwrap_or("").to_ascii_uppercase(), |(_, k)| k.to_string());
    if bytes == 0 {
        return;
    }
    let dims = if dims.0 > 0 && dims.1 > 0 { Some(dims) } else { picture_size(data) };
    let mut parts = vec![if kind.is_empty() { "picture".to_string() } else { kind }];
    parts.extend(dims.map(|(w, h)| format!("{w} × {h}")));
    parts.push(crate::util::size(bytes));
    info.tag("cover", parts.join(", "));
}

/// A PNG's or a JPEG's pixel size, from its first bytes.
fn picture_size(b: &[u8]) -> Option<(u64, u64)> {
    if b.starts_with(b"\x89PNG") {
        return Some((be(b, 16, 4)?, be(b, 20, 4)?));
    }
    if !b.starts_with(b"\xff\xd8") {
        return None;
    }
    // JPEG: segments of a marker and a length, to the frame header.
    let mut at = 2;
    for _ in 0..64 {
        let (m, n) = (be(b, at, 2)?, be(b, at + 2, 2)?);
        if m >> 8 != 0xff {
            return None;
        }
        if matches!(m & 0xff, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
            return Some((be(b, at + 7, 2)?, be(b, at + 5, 2)?));
        }
        at += 2 + n;
    }
    None
}

/// What `path`'s header says, read as the container `id` names. Only the
/// head of the file is read, an Ogg's tail, and an MP4's `moov` wherever
/// its boxes put it.
pub fn probe(path: &Path, id: &str) -> Result<Info, String> {
    let mut f = File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    if matches!(id, "mp4" | "m4a" | "mov" | "3gp" | "3g2" | "m4v" | "f4v") {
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
            if info.tags.is_empty() {
                id3v1(&read_at(&mut f, size.saturating_sub(128), 128), &mut info);
            }
            info
        }
        "ogg" | "opus" | "speex" | "ogm" => {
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
        "flac" => flac_at(&mut |at, n| read_at(&mut f, at, n)),
        "matroska" | "webm" => matroska(&head),
        "aiff" | "aifc" => aiff(&head),
        "amr" => amr(&head, size),
        "flv" => flv(&head),
        "wmv" => asf(&head),
        "midi" => midi(&head),
        // A pack format: the module that knows its header.
        _ => crate::sound::probe(&mut f, id, &head, size)
            .or_else(|| crate::film::probe(&mut f, id, &head, size))
            .or_else(|| crate::tracker::probe(&mut f, id, &head, size))
            .or_else(|| crate::chiptune::probe(&mut f, id, &head, size))
            .unwrap_or_default(),
    })
}

/// Bytes as the text old headers hold: up to the first NUL, each byte a
/// Latin-1 letter, control bytes dropped, the ends trimmed.
pub(crate) fn latin(b: &[u8]) -> String {
    let s: String =
        b.iter().take_while(|&&c| c != 0).filter(|&&c| c >= 0x20 && c != 0x7f).map(|&c| c as char).collect();
    s.trim().to_string()
}

/// Up to `n` bytes of the file at `at`: what is really there, never a
/// length the file claimed.
pub(crate) fn read_at(f: &mut File, at: u64, n: u64) -> Vec<u8> {
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(at)).is_ok() {
        let _ = f.by_ref().take(n).read_to_end(&mut buf);
    }
    buf
}

/// The `n` bytes of `b` at `at`, when it holds them all.
pub(crate) fn cut(b: &[u8], at: u64, n: u64) -> Option<&[u8]> {
    let at = usize::try_from(at).ok()?;
    b.get(at..at.checked_add(usize::try_from(n).ok()?)?)
}

/// The `n` bytes of `b` at `at`, or as many of them as it holds.
pub(crate) fn part(b: &[u8], at: u64, n: u64) -> &[u8] {
    let rest = usize::try_from(at).ok().and_then(|at| b.get(at..)).unwrap_or(&[]);
    &rest[..usize::try_from(n).unwrap_or(usize::MAX).min(rest.len())]
}

/// A big-endian number of `n` (at most 8) bytes at `at`.
pub(crate) fn be(b: &[u8], at: u64, n: u64) -> Option<u64> {
    Some(cut(b, at, n)?.iter().fold(0, |a, &x| a << 8 | u64::from(x)))
}

/// A little-endian number of `n` (at most 8) bytes at `at`.
pub(crate) fn le(b: &[u8], at: u64, n: u64) -> Option<u64> {
    Some(cut(b, at, n)?.iter().rev().fold(0, |a, &x| a << 8 | u64::from(x)))
}

pub(crate) fn utf16(b: &[u8], big: bool) -> String {
    let units: Vec<u16> =
        b.as_chunks::<2>().0.iter().map(|&c| if big { u16::from_be_bytes(c) } else { u16::from_le_bytes(c) }).collect();
    String::from_utf16_lossy(&units)
}

/// A length measured on the part of a file that was walked, for the whole
/// of it: exact when all of it was walked, else in proportion.
pub(crate) fn scaled(ms: u64, walked: u64, bytes: u64) -> u64 {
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
        b"AC-3" => "AC-3".into(),
        b"DTSC" | b"DTSH" | b"DTSL" | b"DTSE" => "DTS".into(),
        b"MLPA" => "TrueHD".into(),
        b"APCH" | b"APCN" | b"APCS" | b"APCO" | b"AP4H" | b"AP4X" => "ProRes".into(),
        b"MJP2" => "JPEG 2000".into(),
        b"WVC1" => "VC-1".into(),
        b"WMV3" => "WMV 9".into(),
        b"WMV2" => "WMV 8".into(),
        b"WMV1" => "WMV 7".into(),
        b"MPG2" | b"MP2V" | b"HDV2" | b"XDV2" => "MPEG-2".into(),
        b"MPG1" | b"MP1V" => "MPEG-1".into(),
        b"DVSD" | b"DVC " | b"DVCP" | b"DV25" | b"DV50" | b"DVH1" => "DV".into(),
        b"ULAW" => "µ-law".into(),
        b"ALAW" => "A-law".into(),
        b"IMA4" => "IMA ADPCM".into(),
        b"FL32" | b"FL64" => "PCM float".into(),
        b"IN24" | b"IN32" => "PCM".into(),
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
pub(crate) fn wave_format(tag: u64) -> &'static str {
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
        0x2001 => "DTS",
        0x31 => "GSM",
        0x45 => "G.726",
        0x50 => "MP2",
        0x164 => "WMA Speech",
        0x165 | 0x166 => "XMA",
        0x270 => "ATRAC3",
        0x674f | 0x6750 | 0x6751 | 0x676f | 0x6770 | 0x6771 => "Vorbis",
        0x704f => "Opus",
        0xf1ac => "FLAC",
        _ => "",
    }
}

/// The meta key of a tag's name, as Vorbis comments, Matroska, APE tags
/// and ID3's free-text frames spell it.
pub(crate) fn tag_key(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_uppercase().as_str() {
        "TITLE" => "title",
        "ARTIST" => "artist",
        "ALBUM" => "album",
        "ALBUMARTIST" | "ALBUM ARTIST" | "ALBUM_ARTIST" => "album artist",
        "DATE" | "YEAR" | "DATE_RELEASED" | "DATE_RECORDED" => "date",
        "TRACKNUMBER" | "TRACK" | "PART_NUMBER" => "track",
        "DISCNUMBER" | "DISC" => "disc",
        "GENRE" => "genre",
        "COMPOSER" => "composer",
        "COMMENT" | "DESCRIPTION" => "comment",
        "COPYRIGHT" => "copyright",
        "LYRICS" | "UNSYNCEDLYRICS" | "UNSYNCED LYRICS" => "lyrics",
        "REPLAYGAIN_TRACK_GAIN" => "track gain",
        "REPLAYGAIN_TRACK_PEAK" => "track peak",
        "REPLAYGAIN_ALBUM_GAIN" => "album gain",
        "REPLAYGAIN_ALBUM_PEAK" => "album peak",
        _ => return None,
    })
}

/// ID3v1's genres by number (the first 80: the ones Winamp did not add).
const GENRES: [&str; 80] = [
    "Blues",
    "Classic Rock",
    "Country",
    "Dance",
    "Disco",
    "Funk",
    "Grunge",
    "Hip-Hop",
    "Jazz",
    "Metal",
    "New Age",
    "Oldies",
    "Other",
    "Pop",
    "R&B",
    "Rap",
    "Reggae",
    "Rock",
    "Techno",
    "Industrial",
    "Alternative",
    "Ska",
    "Death Metal",
    "Pranks",
    "Soundtrack",
    "Euro-Techno",
    "Ambient",
    "Trip-Hop",
    "Vocal",
    "Jazz+Funk",
    "Fusion",
    "Trance",
    "Classical",
    "Instrumental",
    "Acid",
    "House",
    "Game",
    "Sound Clip",
    "Gospel",
    "Noise",
    "AlternRock",
    "Bass",
    "Soul",
    "Punk",
    "Space",
    "Meditative",
    "Instrumental Pop",
    "Instrumental Rock",
    "Ethnic",
    "Gothic",
    "Darkwave",
    "Techno-Industrial",
    "Electronic",
    "Pop-Folk",
    "Eurodance",
    "Dream",
    "Southern Rock",
    "Comedy",
    "Cult",
    "Gangsta",
    "Top 40",
    "Christian Rap",
    "Pop/Funk",
    "Jungle",
    "Native American",
    "Cabaret",
    "New Wave",
    "Psychedelic",
    "Rave",
    "Showtunes",
    "Trailer",
    "Lo-Fi",
    "Tribal",
    "Acid Punk",
    "Acid Jazz",
    "Polka",
    "Retro",
    "Musical",
    "Rock & Roll",
    "Hard Rock",
];

/// A genre as a tag writes it: `(17)`, `17`, `(17)Rock` or its name.
pub(crate) fn genre(s: &str) -> String {
    let s = s.trim();
    let (number, rest) = match s.strip_prefix('(').and_then(|r| r.split_once(')')) {
        Some((n, rest)) => (n, rest.trim()),
        None => (s, ""),
    };
    match number.parse::<usize>().ok().and_then(|n| GENRES.get(n)) {
        _ if !rest.is_empty() => rest.to_string(),
        Some(name) => name.to_string(),
        None => s.to_string(),
    }
}

// ── ID3 ─────────────────────────────────────────────────────────────────

/// Four bytes of seven bits each.
fn syncsafe(b: &[u8], at: u64) -> Option<u64> {
    Some(cut(b, at, 4)?.iter().fold(0, |a, &x| a << 7 | u64::from(x & 0x7f)))
}

/// The length of the ID3v2 tag `b` starts with: 0 when there is none.
pub(crate) fn id3_len(b: &[u8]) -> u64 {
    match syncsafe(b, 6) {
        Some(n) if b.starts_with(b"ID3") => 10 + n + if b[5] & 0x10 != 0 { 10 } else { 0 },
        _ => 0,
    }
}

/// An ID3 text in the encoding its first byte named.
fn id3_text(enc: u8, t: &[u8]) -> String {
    match enc {
        1 if t.starts_with(b"\xfe\xff") => utf16(&t[2..], true),
        1 => utf16(t.strip_prefix(b"\xff\xfe").unwrap_or(t), false),
        2 => utf16(t, true),
        3 => String::from_utf8_lossy(t).into_owned(),
        _ => t.iter().map(|&c| c as char).collect(),
    }
}

/// An ID3 text that ends at its NUL, and what follows it: `(text, rest)`.
/// A UTF-16 text ends at two zero bytes on an even place.
fn id3_split(enc: u8, t: &[u8]) -> (String, &[u8]) {
    let wide = matches!(enc, 1 | 2);
    let end = if wide {
        t.as_chunks::<2>().0.iter().position(|c| *c == [0, 0]).map(|i| (i * 2, i * 2 + 2))
    } else {
        t.iter().position(|&c| c == 0).map(|i| (i, i + 1))
    };
    let (end, next) = end.unwrap_or((t.len(), t.len()));
    (id3_text(enc, &t[..end]), &t[next..])
}

/// The frames of an ID3v2.2, v2.3 or v2.4 tag: its texts (title, artist,
/// album, date, track, genre, composer…), its comment and lyrics, its
/// ReplayGain, and the kind and size of its cover.
pub(crate) fn id3(b: &[u8], info: &mut Info) {
    let b = part(b, 0, id3_len(b));
    let (Some(ver), Some(flags)) = (be(b, 3, 1), be(b, 5, 1)) else { return };
    if !(2..=4).contains(&ver) {
        return;
    }
    // v2.2 names a frame in three letters and sizes it in three bytes;
    // later ones in four and four, with two bytes of flags.
    let (letters, head) = if ver == 2 { (3, 6) } else { (4, 10) };
    let mut at = 10;
    if flags & 0x40 != 0 && ver > 2 {
        // The extended header: v2.4 counts its own four bytes, v2.3 does not.
        at += if ver == 4 { syncsafe(b, 10).unwrap_or(0) } else { be(b, 10, 4).unwrap_or(0) + 4 };
    }
    for _ in 0..512 {
        let n = match ver {
            2 => be(b, at + 3, 3),
            4 => syncsafe(b, at + 4),
            _ => be(b, at + 4, 4),
        };
        let (Some(id), Some(n)) = (cut(b, at, letters).filter(|id| id[0] != 0), n) else { break };
        // A set format flag is a compressed or encrypted frame: not text.
        let plain = ver == 2 || be(b, at + 9, 1) == Some(0);
        // A cover is often longer than the bytes in hand: its start is
        // enough; any other frame cut short ends the walk.
        let body = part(b, at + head, n);
        let whole = body.len() as u64 == n;
        at += head + n;
        let key = match id {
            b"TIT2" | b"TT2" => "title",
            b"TPE1" | b"TP1" => "artist",
            b"TALB" | b"TAL" => "album",
            b"TPE2" | b"TP2" => "album artist",
            b"TDRC" | b"TYER" | b"TYE" => "date",
            b"TRCK" | b"TRK" => "track",
            b"TPOS" | b"TPA" => "disc",
            b"TCON" | b"TCO" => "genre",
            b"TCOM" | b"TCM" => "composer",
            b"TBPM" | b"TBP" => "bpm",
            b"TCOP" | b"TCR" => "copyright",
            b"COMM" | b"COM" => "comment",
            b"USLT" | b"ULT" => "lyrics",
            b"TXXX" | b"TXX" => "",
            b"APIC" | b"PIC" => "cover",
            _ if whole => continue,
            _ => break,
        };
        let Some((&enc, t)) = body.split_first().filter(|_| plain && (whole || key == "cover")) else {
            if whole {
                continue;
            }
            break;
        };
        match key {
            "cover" => {
                // Its kind (three letters in v2.2, a MIME type to its NUL
                // later), the picture's role, a description, the picture.
                let (mime, rest) =
                    if ver == 2 { (latin(part(t, 0, 3)), part(t, 3, u64::MAX)) } else { id3_split(0, t) };
                let data = id3_split(enc, part(rest, 1, u64::MAX)).1;
                cover(info, &mime, data, (0, 0), n.saturating_sub((body.len() - data.len()) as u64));
            }
            // A language, a description, the text; iTunes keeps its own
            // numbers in comments, which are no one's comment.
            "comment" | "lyrics" => {
                let (about, text) = id3_split(enc, part(t, 3, u64::MAX));
                if !about.starts_with("iTun") {
                    info.tag(key, id3_text(enc, text));
                }
            }
            // A free text: its name, its value. ReplayGain lives here.
            "" => {
                let (name, value) = id3_split(enc, t);
                if let Some(k) = tag_key(&name).filter(|k| k.contains("gain") || k.contains("peak")) {
                    info.tag(k, id3_text(enc, value));
                }
            }
            "genre" => info.tag(key, genre(id3_text(enc, t).split('\0').next().unwrap_or(""))),
            _ => info.tag(key, id3_text(enc, t)),
        }
        if !whole {
            break;
        }
    }
}

/// An ID3v1 tag: the file's last 128 bytes, fixed fields of Latin-1.
pub(crate) fn id3v1(b: &[u8], info: &mut Info) {
    if b.len() != 128 || !b.starts_with(b"TAG") {
        return;
    }
    for (key, at, n) in [("title", 3, 30), ("artist", 33, 30), ("album", 63, 30), ("date", 93, 4), ("comment", 97, 28)]
    {
        info.tag(key, latin(&b[at..at + n]));
    }
    // v1.1: a zero, then the track's number, at the comment's end.
    if b[125] == 0 && b[126] != 0 {
        info.tag("track", b[126].to_string());
    }
    info.tag("genre", GENRES.get(usize::from(b[127])).copied().unwrap_or(""));
}

/// An APEv2 tag at the end of a file (WavPack, Monkey's Audio, Musepack,
/// TAK, OptimFROG): `tail` is the file's last bytes. Its items are a
/// length, flags, a name to its NUL and a value.
pub(crate) fn apetag(tail: &[u8], info: &mut Info) {
    // The footer is the last 32 bytes, before an ID3v1 tag when there is one.
    let end = tail.len() - if tail.len() >= 128 && tail[tail.len() - 128..].starts_with(b"TAG") { 128 } else { 0 };
    let Some(foot) = end.checked_sub(32).map(|at| &tail[at..end]).filter(|f| f.starts_with(b"APETAGEX")) else {
        return;
    };
    let (size, count) = (le(foot, 12, 4).unwrap_or(0), le(foot, 16, 4).unwrap_or(0));
    // The size counts the items and the footer, not the header.
    let Some(items) = (end as u64).checked_sub(size).map(|at| part(tail, at, size.saturating_sub(32))) else { return };
    let mut at = 0u64;
    for _ in 0..count.min(256) {
        let (Some(n), Some(flags)) = (le(items, at, 4), le(items, at + 4, 4)) else { break };
        let name = part(items, at + 8, 256);
        let Some(end) = name.iter().position(|&c| c == 0) else { break };
        let value = part(items, at + 9 + end as u64, n);
        at += 9 + end as u64 + n;
        let name = String::from_utf8_lossy(&name[..end]).into_owned();
        // Bit 1 of the flags: a binary value (a cover: its file name, a NUL, the picture).
        if flags & 6 == 2 {
            if name.to_ascii_lowercase().starts_with("cover art") {
                let data = value.iter().position(|&c| c == 0).map_or(value, |i| &value[i + 1..]);
                cover(info, "", data, (0, 0), n.saturating_sub((value.len() - data.len()) as u64));
            }
        } else if let Some(key) = tag_key(&name) {
            info.tag(key, String::from_utf8_lossy(value));
        }
    }
}

// ── MPEG audio, ADTS, AMR: frames ───────────────────────────────────────

/// MP3 (and MP2, MP1): the first frame's header, and the length from its
/// Xing/Info/VBRI frame count, else from `bytes` of sound at its bitrate.
pub(crate) fn mpeg_audio(b: &[u8], bytes: u64) -> Info {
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
pub(crate) fn amr(b: &[u8], size: u64) -> Info {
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

/// The text of a Vorbis comment block (FLAC, Ogg Vorbis, Opus), and the
/// kind and size of a picture it carries — never the picture.
pub(crate) fn vorbis_comments(b: &[u8], info: &mut Info) {
    let Some(vendor) = le(b, 0, 4) else { return };
    let mut at = 8 + vendor;
    for _ in 0..le(b, 4 + vendor, 4).unwrap_or(0).min(256) {
        let Some(n) = le(b, at, 4) else { break };
        // A comment the bytes cut short (a picture) still starts whole.
        let text = String::from_utf8_lossy(part(b, at + 4, n.min(8192)));
        at += 4 + n;
        let Some((k, v)) = text.split_once('=') else { continue };
        match k.to_ascii_uppercase().as_str() {
            // A FLAC picture block in base64: its head says all but the pixels.
            "METADATA_BLOCK_PICTURE" => {
                let head = v.get(..v.len().min(4096) & !3).and_then(crate::util::unbase64).unwrap_or_default();
                flac_picture(&head, info);
            }
            // Opus: 1/256 dB against the R128 reference loudness.
            k @ ("R128_TRACK_GAIN" | "R128_ALBUM_GAIN") => {
                if let Ok(q) = v.trim().parse::<i32>() {
                    let key = if k == "R128_TRACK_GAIN" { "track gain" } else { "album gain" };
                    info.tag(key, format!("{:+.2} dB (R128)", f64::from(q) / 256.0));
                }
            }
            "GENRE" => info.tag("genre", genre(v)),
            k => {
                if let Some(key) = tag_key(k) {
                    info.tag(key, v);
                }
            }
        }
    }
}

/// A FLAC PICTURE block: its role, MIME type, description, pixel size and
/// byte length, all said before the picture's own bytes.
fn flac_picture(b: &[u8], info: &mut Info) {
    let Some(mime_n) = be(b, 4, 4) else { return };
    let Some(about_n) = be(b, 8 + mime_n, 4) else { return };
    let at = 12 + mime_n + about_n;
    let (Some(w), Some(h), Some(n)) = (be(b, at, 4), be(b, at + 4, 4), be(b, at + 16, 4)) else { return };
    cover(info, &latin(part(b, 8, mime_n)), part(b, at + 20, 1 << 16), (w, h), n);
}

/// FLAC's STREAMINFO: rate, channels, bits and total samples, packed in
/// eight bytes; `ms` of it at that rate.
pub(crate) fn streaminfo(b: &[u8], info: &mut Info) {
    let Some(x) = be(b, 10, 8) else { return };
    info.rate = (x >> 44) as u32;
    info.channels = ((x >> 41) & 7) as u32 + 1;
    info.bits = ((x >> 36) & 31) as u32 + 1;
    info.ms = ((x & ((1 << 36) - 1)) * 1000).checked_div(x >> 44).unwrap_or(0);
}

/// FLAC: its metadata blocks — STREAMINFO, the Vorbis comments, a
/// picture's head — each read where it sits (`read(at, n)`: up to `n`
/// bytes of the file at `at`), however large the blocks between them.
fn flac_at(read: &mut dyn FnMut(u64, u64) -> Vec<u8>) -> Info {
    let mut info = Info::default();
    let mut at = id3_len(&read(0, 10));
    if read(at, 4) != b"fLaC" {
        return info;
    }
    info = Info { video: Some(false), acodec: "FLAC".into(), ..info };
    at += 4;
    for _ in 0..128 {
        let Some(h) = be(&read(at, 4), 0, 4) else { break };
        let n = h & 0xff_ffff;
        let body = read(at + 4, n.min(256 << 10));
        match (h >> 24) & 0x7f {
            0 => streaminfo(&body, &mut info),
            4 => vorbis_comments(&body, &mut info),
            6 => flac_picture(&body, &mut info),
            _ => {}
        }
        if h >> 31 != 0 {
            break;
        }
        at += 4 + n;
    }
    info
}

/// [`flac_at`] over bytes in hand.
#[cfg(test)]
fn flac(b: &[u8]) -> Info {
    flac_at(&mut |at, n| part(b, at, n).to_vec())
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
        } else if body.starts_with(b"Speex   ") {
            info.acodec = "Speex".into();
            info.rate = le(body, 36, 4).unwrap_or(0) as u32;
            info.channels = le(body, 48, 4).unwrap_or(0) as u32;
            sound = Some((serial, u64::from(info.rate), 1, 0, 0));
        } else if body.starts_with(b"\x7fFLAC") {
            // FLAC in Ogg: its STREAMINFO block follows the mapping's header.
            info.acodec = "FLAC".into();
            streaminfo(part(body, 17, 34), &mut info);
            sound = Some((serial, u64::from(info.rate), 1, 0, 0));
        } else if body.starts_with(b"\x80theora") {
            // A Theora granule is a keyframe's number and the frames since.
            info.vcodec = "Theora".into();
            info.width = be(body, 14, 3).unwrap_or(0) as u32;
            info.height = be(body, 17, 3).unwrap_or(0) as u32;
            let shift = (be(body, 40, 2).unwrap_or(0) >> 5) & 31;
            let (num, den) = (be(body, 22, 4).unwrap_or(0), be(body, 26, 4).unwrap_or(0));
            info.fps = if den > 0 { num as f64 / den as f64 } else { 0.0 };
            film = Some((serial, num, den, 0, shift));
        } else if body.starts_with(b"\x01video\0\0\0") {
            // OGM: a DirectShow stream header — the codec's four letters,
            // a frame's time in 100 ns, the picture size. A granule is a frame.
            info.vcodec = fourcc(part(body, 9, 4));
            let unit = le(body, 17, 8).unwrap_or(0);
            info.fps = if unit > 0 { 1e7 / unit as f64 } else { 0.0 };
            info.width = le(body, 45, 4).unwrap_or(0) as u32;
            info.height = le(body, 49, 4).unwrap_or(0) as u32;
            film = Some((serial, 10_000_000, unit, 0, 0));
        } else if body.starts_with(b"\x01audio\0\0\0") && info.acodec.is_empty() {
            // OGM sound: the WAVE format tag as four hex digits.
            let tag = u64::from_str_radix(&latin(part(body, 9, 4)), 16).unwrap_or(0);
            info.acodec = wave_format(tag).into();
            info.rate = le(body, 25, 8).unwrap_or(0) as u32;
            info.channels = le(body, 45, 2).unwrap_or(0) as u32;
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
    elements_sized(b).map(|(id, body, _)| (id, body))
}

/// [`elements`], each with the length it claims: `(id, payload, length)`.
fn elements_sized(b: &[u8]) -> impl Iterator<Item = (u64, &[u8], u64)> {
    let mut at = 0u64;
    std::iter::from_fn(move || {
        let (id, n) = vint(b, at, true)?;
        let (len, m) = vint(b, at + n, false)?;
        let start = at + n + m;
        cut(b, start, 0)?;
        at = start.saturating_add(len);
        Some((id, part(b, start, len), len))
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

/// One track entry: its kind, codec, language, name, and picture or
/// sound numbers.
fn mkv_track(b: &[u8]) -> Option<Stream> {
    let mut s = Stream::default();
    let mut kind = 0;
    for (id, v) in elements(b) {
        match id {
            0x83 => kind = uint(v),
            0x86 => s.codec = mkv_codec(&String::from_utf8_lossy(v)),
            0x22_B59C => s.lang = latin(v),
            0x536E => s.name = String::from_utf8_lossy(v).into_owned(),
            // Nanoseconds a frame.
            0x23_E383 if uint(v) > 0 => s.fps = 1e9 / uint(v) as f64,
            0xE0 => {
                for (id, v) in elements(v) {
                    match id {
                        0xB0 => s.width = uint(v) as u32,
                        0xBA => s.height = uint(v) as u32,
                        _ => {}
                    }
                }
            }
            0xE1 => {
                for (id, v) in elements(v) {
                    match id {
                        0xB5 => s.rate = float(v) as u32,
                        0x9F => s.channels = uint(v) as u32,
                        0x6264 => s.bits = uint(v) as u32,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    s.kind = match kind {
        1 => "video",
        2 => "audio",
        0x11 => "subtitles",
        _ => return None,
    };
    // Frames a second are a picture's; bits a sample are a fact of sound
    // kept whole, not of a lossy codec; "undetermined" is no language.
    if s.kind != "video" {
        s.fps = 0.0;
    }
    if !matches!(s.codec.as_str(), "PCM" | "FLAC" | "ALAC") {
        s.bits = 0;
    }
    if s.lang == "und" {
        s.lang.clear();
    }
    Some(s)
}

/// Matroska and WebM: the segment's Info (length, title), Tracks, Tags,
/// Chapters and Attachments (a cover's kind and size), up to its first
/// cluster.
fn matroska(b: &[u8]) -> Info {
    let mut info = Info::default();
    let (mut scale, mut length) = (1_000_000, 0.0);
    let mut files = Vec::new();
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
                    let all: Vec<Stream> =
                        elements(body).filter(|e| e.0 == 0xAE).filter_map(|e| mkv_track(e.1)).collect();
                    streams(&mut info, &all);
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
                // Chapters: each edition's atoms, a start in nanoseconds
                // and a display name.
                0x1043_A770 => {
                    for (_, atom) in elements(body).filter(|e| e.0 == 0x45B9).flat_map(|e| elements(e.1)) {
                        let (mut start, mut name) = (0, String::new());
                        for (id, v) in elements(atom) {
                            match id {
                                0x91 => start = uint(v),
                                0x80 if name.is_empty() => {
                                    name = elements(v)
                                        .find(|e| e.0 == 0x85)
                                        .map(|e| String::from_utf8_lossy(e.1).into_owned())
                                        .unwrap_or_default();
                                }
                                _ => {}
                            }
                        }
                        chapter(&mut info, start / 1_000_000, &name);
                    }
                }
                // Attachments: a picture is the cover; the rest (fonts) are named.
                0x1941_A469 => {
                    for (_, file) in elements(body).filter(|e| e.0 == 0x61A7) {
                        let (mut name, mut mime) = (String::new(), String::new());
                        for (id, v, n) in elements_sized(file) {
                            match id {
                                0x466E => name = String::from_utf8_lossy(v).into_owned(),
                                0x4660 => mime = latin(v),
                                0x465C if mime.starts_with("image/") => cover(&mut info, &mime, v, (0, 0), n),
                                0x465C => files.push(std::mem::take(&mut name)),
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    info.tag("attachments", files.join(", "));
    // The length is a float of timestamp ticks, a tick `scale` nanoseconds.
    info.ms = (length * scale as f64 / 1e6) as u64;
    info
}

// ── RIFF (WAV, AVI), AIFF ───────────────────────────────────────────────

/// The chunks of a RIFF file, its lists opened (but for an AVI's `movi`,
/// the frames): `(tag, body, claimed length)` in file order.
pub(crate) fn riff(b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8], u64)> {
    let mut at = 12u64;
    std::iter::from_fn(move || {
        let (tag, n) = (cut(b, at, 4)?, le(b, at + 4, 4)?);
        let body = part(b, at + 8, n);
        at += if tag == b"LIST" && !body.starts_with(b"movi") { 12 } else { 8 + n + (n & 1) };
        Some((tag, body, n))
    })
}

/// A RIFF `LIST INFO` text chunk, as a tag.
pub(crate) fn riff_tag(tag: &[u8], body: &[u8], info: &mut Info) {
    let key = match tag {
        b"INAM" => "title",
        b"IART" => "artist",
        b"IPRD" => "album",
        b"ICRD" => "date",
        b"IGNR" => "genre",
        b"ITRK" | b"IPRT" => "track",
        b"ICMT" => "comment",
        b"ICOP" => "copyright",
        b"ISFT" => "encoder",
        _ => return,
    };
    info.tag(key, String::from_utf8_lossy(body));
}

/// WAV, and RF64 (its 64-bit sizes in `ds64`): the `fmt ` chunk's codec,
/// rate, channels and bits, the length of `data` at its byte rate (`data`
/// never longer than the file's `size`), and a broadcast file's `bext`:
/// description, originator, date and the timecode it starts at.
pub(crate) fn wav(b: &[u8], size: u64) -> Info {
    let mut info = Info::default();
    let (mut byte_rate, mut data64, mut starts) = (0, None, None);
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
            b"ds64" => data64 = le(body, 8, 8),
            b"data" => {
                // RF64 says "see ds64" with a length of all ones.
                let n = if n == 0xffff_ffff { data64.unwrap_or(size) } else { n };
                info.ms = (u128::from(n.min(size)) * 1000).checked_div(byte_rate.into()).unwrap_or(0) as u64;
            }
            b"bext" => {
                info.tag("description", latin(part(body, 0, 256)));
                info.tag("originator", latin(part(body, 256, 32)));
                info.tag("originator reference", latin(part(body, 288, 32)));
                let when = format!("{} {}", latin(part(body, 320, 10)), latin(part(body, 330, 8)));
                info.tag("originated", when);
                starts = le(body, 338, 8).filter(|n| *n > 0);
            }
            _ => riff_tag(tag, body, &mut info),
        }
    }
    // Samples since midnight, at the rate `fmt ` gave (it may come later).
    if let Some(ms) = starts.and_then(|n| (u128::from(n) * 1000).checked_div(info.rate.into())) {
        let ms = ms as u64;
        info.tag(
            "timecode",
            format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000),
        );
    }
    info
}

/// AVI: `avih` (frame time × frames, picture size), each stream's
/// `strh`/`strf` (its kind and codec), and an OpenDML file's true frame
/// count (`dmlh`: `avih` counts only the first gigabyte's).
fn avi(b: &[u8]) -> Info {
    let mut info = Info::default();
    let mut kind: &[u8] = b"";
    let (mut frame_us, mut sounds) = (0, 0);
    for (tag, body, _) in riff(b) {
        match tag {
            b"avih" => {
                info.video = Some(false);
                frame_us = le(body, 0, 4).unwrap_or(0);
                info.ms = frame_us.saturating_mul(le(body, 16, 4).unwrap_or(0)) / 1000;
                info.fps = if frame_us > 0 { 1e6 / frame_us as f64 } else { 0.0 };
                info.width = le(body, 32, 4).unwrap_or(0) as u32;
                info.height = le(body, 36, 4).unwrap_or(0) as u32;
            }
            b"dmlh" => info.ms = frame_us.saturating_mul(le(body, 0, 4).unwrap_or(0)) / 1000,
            b"strh" => {
                kind = part(body, 0, 4);
                info.video = Some(info.video == Some(true) || kind == b"vids");
                sounds += usize::from(kind == b"auds");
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
    if sounds > 1 {
        info.tag("audio tracks", sounds.to_string());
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
/// A fragmented file whose `moov` says no length is as long as its
/// `sidx` boxes add up to, else as its last fragment ends.
fn iso(f: &mut File, size: u64) -> Info {
    let mut movie = None::<Movie>;
    let (mut indexed, mut last) = ((0u64, 0u64), None);
    let mut at = 0u64;
    for _ in 0..50_000 {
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
        match cut(&h, 4, 4) {
            Some(b"moov") => {
                let m = moov_all(&read_at(f, at + head, (n - head).min(MOOV)));
                if m.info.ms > 0 || !m.fragmented {
                    return m.info;
                }
                movie = Some(m);
            }
            // Segment index: a timescale, then each piece's length in it.
            Some(b"sidx") if movie.is_some() => {
                let b = read_at(f, at + head, (n - head).min(1 << 20));
                let (scale, refs) = (be(&b, 8, 4).unwrap_or(0), if b.first() == Some(&1) { 28 } else { 20 });
                let sum: u64 = (0..be(&b, refs + 2, 2).unwrap_or(0))
                    .map_while(|i| Some((be(&b, refs + 4 + i * 12, 4)?, be(&b, refs + 8 + i * 12, 4)?)))
                    // An entry that points at another index is counted there.
                    .filter(|(kind, _)| kind >> 31 == 0)
                    .map(|(_, length)| length)
                    .sum();
                if indexed.1 == 0 || indexed.1 == scale {
                    indexed = (indexed.0 + sum, scale);
                }
            }
            Some(b"moof") if movie.is_some() => last = Some((at + head, n - head)),
            _ => {}
        }
        let Some(next) = at.checked_add(n) else { break };
        at = next;
    }
    let Some(mut m) = movie else { return Info::default() };
    m.info.ms = match (indexed, last) {
        ((sum, scale), _) if sum > 0 && scale > 0 => sum.saturating_mul(1000) / scale,
        (_, Some((at, n))) => fragment_end(&read_at(f, at, n.min(1 << 20)), &m.traks),
        _ => 0,
    };
    m.info
}

/// What a `moov` says: the file's numbers, each track's id, timescale and
/// default sample length (for timing fragments), and whether the film
/// goes on in fragments.
#[derive(Default)]
struct Movie {
    info: Info,
    traks: Vec<(u64, u64, u64)>,
    fragmented: bool,
}

/// Where a `moof`'s samples end, in milliseconds: each track fragment's
/// start (`tfdt`) and its runs' sample lengths, in the track's timescale.
fn fragment_end(b: &[u8], traks: &[(u64, u64, u64)]) -> u64 {
    let mut end = 0;
    for (_, traf) in boxes(b).filter(|x| x.0 == b"traf") {
        let (mut trak, mut base, mut ticks) = (None, 0u64, 0u64);
        let mut default = 0;
        for (kind, x) in boxes(traf) {
            let flags = be(x, 1, 3).unwrap_or(0);
            match kind {
                b"tfhd" => {
                    trak = traks.iter().find(|t| Some(t.0) == be(x, 4, 4));
                    default = trak.map_or(0, |t| t.2);
                    // Optional fields, in the order of their flags.
                    let at = 8 + if flags & 1 != 0 { 8 } else { 0 } + if flags & 2 != 0 { 4 } else { 0 };
                    if flags & 8 != 0 {
                        default = be(x, at, 4).unwrap_or(default);
                    }
                }
                b"tfdt" => base = be(x, 4, if x.first() == Some(&1) { 8 } else { 4 }).unwrap_or(0),
                b"trun" => {
                    let count = be(x, 4, 4).unwrap_or(0);
                    ticks = ticks.saturating_add(if flags & 0x100 == 0 {
                        count.saturating_mul(default)
                    } else {
                        let first = 8 + if flags & 1 != 0 { 4 } else { 0 } + if flags & 4 != 0 { 4 } else { 0 };
                        let step = 4 * u64::from((flags >> 8 & 0xf).count_ones());
                        (0..count).map_while(|i| be(x, first + i * step, 4)).sum()
                    });
                }
                _ => {}
            }
        }
        let scale = trak.map_or(0, |t| t.1);
        end = end.max((u128::from(base.saturating_add(ticks)) * 1000).checked_div(scale.into()).unwrap_or(0) as u64);
    }
    end
}

/// A `moov` box's payload: `mvhd` (the length), each `trak`, `mvex` (a
/// fragmented film's length and defaults) and `udta` (the tags).
fn moov_all(b: &[u8]) -> Movie {
    let mut m = Movie { info: Info { video: Some(false), ..Info::default() }, ..Movie::default() };
    let (mut scale, mut length) = (None, None);
    let mut all = Vec::new();
    for (kind, body) in boxes(b) {
        match kind {
            // Version 1 keeps its times and its length in 64 bits.
            b"mvhd" if body.first() == Some(&1) => (scale, length) = (be(body, 20, 4), be(body, 24, 8)),
            b"mvhd" => (scale, length) = (be(body, 12, 4), be(body, 16, 4)),
            b"mvex" => {
                m.fragmented = true;
                // A fragmented file may say its whole length here.
                let mehd = child(body, b"mehd").unwrap_or(&[]);
                if length.unwrap_or(0) == 0 {
                    length = be(mehd, 4, if mehd.first() == Some(&1) { 8 } else { 4 });
                }
                for (_, trex) in boxes(body).filter(|x| x.0 == b"trex") {
                    if let Some(t) = m.traks.iter_mut().find(|t| Some(t.0) == be(trex, 4, 4)) {
                        t.2 = be(trex, 12, 4).unwrap_or(0);
                    }
                }
            }
            b"trak" => {
                let (id, scale, stream) = trak(body);
                m.traks.push((id, scale, 0));
                all.extend(stream);
            }
            b"udta" => udta(body, &mut m.info),
            _ => {}
        }
    }
    if !all.is_empty() {
        streams(&mut m.info, &all);
    }
    m.info.ms = length.unwrap_or(0).saturating_mul(1000).checked_div(scale.unwrap_or(0)).unwrap_or(0);
    m
}

/// [`moov_all`]'s numbers alone.
#[cfg(test)]
fn moov(b: &[u8]) -> Info {
    moov_all(b).info
}

/// One track: its id and timescale, and the stream it is — its handler
/// (picture, sound or subtitles), its first sample entry (the codec), its
/// language, a picture's size from `tkhd` and its frames a second from
/// the sample runs of `stts`.
fn trak(b: &[u8]) -> (u64, u64, Option<Stream>) {
    let tkhd = child(b, b"tkhd").unwrap_or(&[]);
    let id = be(tkhd, if tkhd.first() == Some(&1) { 20 } else { 12 }, 4).unwrap_or(0);
    let Some(mdia) = child(b, b"mdia") else { return (id, 0, None) };
    let mdhd = child(mdia, b"mdhd").unwrap_or(&[]);
    let (at, wide) = if mdhd.first() == Some(&1) { (20, 8) } else { (12, 4) };
    let (scale, length) = (be(mdhd, at, 4).unwrap_or(0), be(mdhd, at + 4, wide).unwrap_or(0));
    // Three letters of five bits each, less 0x60 (a Macintosh language
    // code is a small number instead); "undetermined" is no language.
    let lang = be(mdhd, at + 4 + wide, 2)
        .filter(|l| *l >= 0x400)
        .map(|l| (0..3).rev().map(|i| ((l >> (5 * i) & 31) as u8 + 0x60) as char).collect::<String>())
        .filter(|l| l != "und")
        .unwrap_or_default();
    let stbl = child(mdia, b"minf").and_then(|b| child(b, b"stbl")).unwrap_or(&[]);
    let entry = child(stbl, b"stsd").map_or(&[][..], |b| part(b, 8, u64::MAX));
    let kind = match child(mdia, b"hdlr").map(|h| part(h, 8, 4)) {
        Some(b"vide") => "video",
        Some(b"soun") => "audio",
        Some(b"sbtl" | b"subt" | b"clcp" | b"subp") => "subtitles",
        _ => return (id, scale, None),
    };
    let mut s = Stream { kind, codec: fourcc(part(entry, 4, 4)), lang, ..Stream::default() };
    if kind == "video" {
        // `tkhd` ends with its matrix, width and height (16.16); a
        // matrix that turns the picture a quarter swaps the two.
        let at = (tkhd.len() as u64).saturating_sub(44);
        let (w, h) = (be(tkhd, at + 36, 2).unwrap_or(0) as u32, be(tkhd, at + 40, 2).unwrap_or(0) as u32);
        let turned = be(tkhd, at, 4) == Some(0) && be(tkhd, at + 4, 4).is_some_and(|x| x != 0);
        (s.width, s.height) = if turned { (h, w) } else { (w, h) };
        // `stts`: runs of (samples, length of each); all of them over the
        // track's length are its frames a second.
        let stts = child(stbl, b"stts").unwrap_or(&[]);
        let frames: u64 = (0..be(stts, 4, 4).unwrap_or(0).min(1 << 16)).map_while(|i| be(stts, 8 + i * 8, 4)).sum();
        s.fps = if length > 0 { frames as f64 * scale as f64 / length as f64 } else { 0.0 };
    } else if kind == "audio" {
        s.channels = be(entry, 24, 2).unwrap_or(0) as u32;
        s.rate = be(entry, 32, 2).unwrap_or(0) as u32;
        if s.codec == "PCM" {
            s.bits = be(entry, 26, 2).unwrap_or(0) as u32;
        }
    }
    (id, scale, Some(s))
}

/// The tags: iTunes' `meta`/`ilst` items (texts, numbers, ReplayGain in
/// its free-form items, the cover's kind and size), QuickTime's own text
/// boxes, and Nero's chapter list.
fn udta(b: &[u8], info: &mut Info) {
    let key = |kind: &[u8]| match kind {
        b"\xa9nam" => Some("title"),
        b"\xa9ART" => Some("artist"),
        b"\xa9alb" => Some("album"),
        b"aART" => Some("album artist"),
        b"\xa9day" => Some("date"),
        b"\xa9gen" => Some("genre"),
        b"\xa9wrt" => Some("composer"),
        b"\xa9cmt" => Some("comment"),
        b"\xa9lyr" => Some("lyrics"),
        b"\xa9too" => Some("encoder"),
        b"cprt" => Some("copyright"),
        _ => None,
    };
    for (kind, body) in boxes(b) {
        if let Some(k) = key(kind).filter(|_| kind[0] == 0xa9) {
            // QuickTime: a length, a language, the text.
            info.tag(k, String::from_utf8_lossy(part(body, 4, be(body, 0, 2).unwrap_or(0))));
        }
        if kind == b"chpl" {
            // A version (1 adds four bytes), a count, then each chapter's
            // start in 100 ns and its name behind a length byte.
            let mut at = if body.first() == Some(&1) { 9 } else { 5 };
            for _ in 0..be(body, at - 1, 1).unwrap_or(0) {
                let (Some(start), Some(n)) = (be(body, at, 8), be(body, at + 8, 1)) else { break };
                chapter(info, start / 10_000, &String::from_utf8_lossy(part(body, at + 9, n)));
                at += 9 + n;
            }
        }
        if kind != b"meta" {
            continue;
        }
        // ISO's `meta` starts with a version and flags; QuickTime's does not.
        let inner = if child(body, b"hdlr").is_some() { body } else { part(body, 4, u64::MAX) };
        for (kind, item) in boxes(child(inner, b"ilst").unwrap_or(&[])) {
            let value = part(child(item, b"data").unwrap_or(&[]), 8, u64::MAX);
            let number = |at| be(value, at, 2).filter(|n| *n > 0).map(|n| n.to_string()).unwrap_or_default();
            match (key(kind), kind) {
                (Some(k), _) => info.tag(k, String::from_utf8_lossy(value)),
                (_, b"trkn") => info.tag("track", number(2)),
                (_, b"disk") => info.tag("disc", number(2)),
                (_, b"tmpo") => info.tag("bpm", number(0)),
                // ID3v1's genre number, plus one.
                (_, b"gnre") => info.tag(
                    "genre",
                    be(value, 0, 2).and_then(|n| GENRES.get((n as usize).checked_sub(1)?)).copied().unwrap_or(""),
                ),
                // The item holds one `data` box: its size is the picture's, plus 16.
                (_, b"covr") => cover(info, "", value, (0, 0), be(item, 0, 4).unwrap_or(0).saturating_sub(16)),
                // A free-form item: who names it, its name, its value.
                (_, b"----") => {
                    let name = latin(part(child(item, b"name").unwrap_or(&[]), 4, u64::MAX));
                    if let Some(k) = tag_key(&name).filter(|k| k.contains("gain") || k.contains("peak")) {
                        info.tag(k, String::from_utf8_lossy(value));
                    }
                }
                _ => {}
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
            // Extended Content Description: a count, then each one's name
            // (UTF-16), value type and value.
            0xD2D0_A440 => {
                let mut p = 2;
                for _ in 0..le(o, 0, 2).unwrap_or(0) {
                    let Some(name_n) = le(o, p, 2) else { break };
                    let name = utf16(part(o, p + 2, name_n), false);
                    let (Some(kind), Some(n)) = (le(o, p + 2 + name_n, 2), le(o, p + 4 + name_n, 2)) else { break };
                    let v = part(o, p + 6 + name_n, n);
                    p += 6 + name_n + n;
                    let key = match name.trim_end_matches('\0') {
                        "WM/AlbumTitle" => "album",
                        "WM/AlbumArtist" => "album artist",
                        "WM/Year" => "date",
                        "WM/Genre" => "genre",
                        "WM/TrackNumber" => "track",
                        "WM/Composer" => "composer",
                        "WM/Lyrics" => "lyrics",
                        // A role, a length, a MIME type and a description
                        // (UTF-16, to their NULs), the picture.
                        "WM/Picture" => {
                            let wide = part(v, 5, u64::MAX);
                            let ends = wide.as_chunks::<2>().0.iter().enumerate().filter(|c| *c.1 == [0, 0]);
                            let data = ends.map(|c| c.0 * 2 + 2).nth(1).map_or(&[][..], |at| &wide[at..]);
                            cover(&mut info, "", data, (0, 0), le(v, 1, 4).unwrap_or(0));
                            continue;
                        }
                        _ => continue,
                    };
                    match kind {
                        0 => info.tag(key, utf16(v, false)),
                        3 => info.tag(key, le(v, 0, 4).unwrap_or(0).to_string()),
                        _ => {}
                    }
                }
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
pub(crate) fn varlen(b: &[u8], at: u64) -> Option<(u64, u64)> {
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

/// General MIDI's instruments, by program number.
pub(crate) const GM: [&str; 128] = [
    "Acoustic Grand Piano",
    "Bright Acoustic Piano",
    "Electric Grand Piano",
    "Honky-tonk Piano",
    "Electric Piano 1",
    "Electric Piano 2",
    "Harpsichord",
    "Clavinet",
    "Celesta",
    "Glockenspiel",
    "Music Box",
    "Vibraphone",
    "Marimba",
    "Xylophone",
    "Tubular Bells",
    "Dulcimer",
    "Drawbar Organ",
    "Percussive Organ",
    "Rock Organ",
    "Church Organ",
    "Reed Organ",
    "Accordion",
    "Harmonica",
    "Tango Accordion",
    "Acoustic Guitar (nylon)",
    "Acoustic Guitar (steel)",
    "Electric Guitar (jazz)",
    "Electric Guitar (clean)",
    "Electric Guitar (muted)",
    "Overdriven Guitar",
    "Distortion Guitar",
    "Guitar Harmonics",
    "Acoustic Bass",
    "Electric Bass (finger)",
    "Electric Bass (pick)",
    "Fretless Bass",
    "Slap Bass 1",
    "Slap Bass 2",
    "Synth Bass 1",
    "Synth Bass 2",
    "Violin",
    "Viola",
    "Cello",
    "Contrabass",
    "Tremolo Strings",
    "Pizzicato Strings",
    "Orchestral Harp",
    "Timpani",
    "String Ensemble 1",
    "String Ensemble 2",
    "Synth Strings 1",
    "Synth Strings 2",
    "Choir Aahs",
    "Voice Oohs",
    "Synth Voice",
    "Orchestra Hit",
    "Trumpet",
    "Trombone",
    "Tuba",
    "Muted Trumpet",
    "French Horn",
    "Brass Section",
    "Synth Brass 1",
    "Synth Brass 2",
    "Soprano Sax",
    "Alto Sax",
    "Tenor Sax",
    "Baritone Sax",
    "Oboe",
    "English Horn",
    "Bassoon",
    "Clarinet",
    "Piccolo",
    "Flute",
    "Recorder",
    "Pan Flute",
    "Blown Bottle",
    "Shakuhachi",
    "Whistle",
    "Ocarina",
    "Lead 1 (square)",
    "Lead 2 (sawtooth)",
    "Lead 3 (calliope)",
    "Lead 4 (chiff)",
    "Lead 5 (charang)",
    "Lead 6 (voice)",
    "Lead 7 (fifths)",
    "Lead 8 (bass + lead)",
    "Pad 1 (new age)",
    "Pad 2 (warm)",
    "Pad 3 (polysynth)",
    "Pad 4 (choir)",
    "Pad 5 (bowed)",
    "Pad 6 (metallic)",
    "Pad 7 (halo)",
    "Pad 8 (sweep)",
    "FX 1 (rain)",
    "FX 2 (soundtrack)",
    "FX 3 (crystal)",
    "FX 4 (atmosphere)",
    "FX 5 (brightness)",
    "FX 6 (goblins)",
    "FX 7 (echoes)",
    "FX 8 (sci-fi)",
    "Sitar",
    "Banjo",
    "Shamisen",
    "Koto",
    "Kalimba",
    "Bagpipe",
    "Fiddle",
    "Shanai",
    "Tinkle Bell",
    "Agogo",
    "Steel Drums",
    "Woodblock",
    "Taiko Drum",
    "Melodic Tom",
    "Synth Drum",
    "Reverse Cymbal",
    "Guitar Fret Noise",
    "Breath Noise",
    "Seashore",
    "Bird Tweet",
    "Telephone Ring",
    "Helicopter",
    "Applause",
    "Gunshot",
];

/// One track of a MIDI file, as its events say.
#[derive(Clone, Debug, Default, PartialEq)]
struct MidiTrack {
    name: String,
    /// The instrument's name the track itself wrote.
    instrument: String,
    /// The first program each channel was given: `(channel, program)`.
    programs: Vec<(u8, u8)>,
    /// The channels that sound a note, one bit each.
    channels: u16,
    notes: u64,
    events: u64,
}

impl MidiTrack {
    /// The instruments it plays: its own word, else General MIDI's names
    /// for its programs; channel 10 is the drums.
    fn instruments(&self) -> String {
        if !self.instrument.is_empty() {
            return self.instrument.clone();
        }
        let mut names: Vec<&str> = Vec::new();
        for &(ch, program) in &self.programs {
            let name = if ch == 9 { "Drums" } else { GM[usize::from(program & 127)] };
            if !names.contains(&name) {
                names.push(name);
            }
        }
        if names.is_empty() && self.channels == 1 << 9 {
            names.push("Drums");
        }
        names.join(", ")
    }

    /// `1, 2, 10`: the channels it sounds on, counted from one.
    fn channels(&self) -> String {
        let on: Vec<String> = (0..16).filter(|c| self.channels >> c & 1 == 1).map(|c| (c + 1).to_string()).collect();
        on.join(", ")
    }
}

/// A MIDI file, walked: its header and every track's events.
#[derive(Default)]
struct Midi {
    format: u64,
    count: u64,
    division: u64,
    tracks: Vec<MidiTrack>,
    /// Tempo changes: `(tick, microseconds a quarter note)`.
    tempos: Vec<(u64, u64)>,
    /// The first time signature: beats, and the note that gets one.
    time: Option<(u64, u64)>,
    /// The first key signature: sharps (flats below zero), and minor.
    key: Option<(i8, bool)>,
    title: String,
    copyright: String,
    lyrics: String,
    /// The last tick any track reaches.
    end: u64,
}

/// A standard MIDI file: its header (format, tracks, division) and each
/// track's events walked — its name, its instruments (program changes),
/// its notes, the tempo, time and key signatures, and the words: lyric
/// events, and a karaoke file's text events (`@T` its title, `/` and
/// `\` its line breaks).
fn midi_walk(b: &[u8]) -> Option<Midi> {
    let (Some(b"MThd"), Some(format), Some(count), Some(division)) =
        (cut(b, 0, 4), be(b, 8, 2), be(b, 10, 2), be(b, 12, 2))
    else {
        return None;
    };
    let mut m = Midi { format, count, division, ..Midi::default() };
    let mut at = 8 + be(b, 4, 4).unwrap_or(6);
    for _ in 0..count {
        let (Some(tag), Some(n)) = (cut(b, at, 4), be(b, at + 4, 4)) else { break };
        let t = part(b, at + 8, n);
        at += 8 + n;
        if tag != b"MTrk" {
            continue;
        }
        let mut track = MidiTrack::default();
        let (mut p, mut tick, mut status) = (0u64, 0u64, 0u64);
        // A karaoke track says so in a text event that opens with `@`.
        let mut karaoke = false;
        while let Some((delta, w)) = varlen(t, p) {
            p += w;
            tick += delta;
            // A data byte first: the last status stands (running status).
            match be(t, p, 1) {
                Some(x) if x & 0x80 != 0 => (status, p) = (x, p + 1),
                Some(_) => {}
                None => break,
            }
            track.events += 1;
            let channel = (status & 15) as u8;
            match status {
                0xFF => {
                    let (Some(kind), Some((n, w))) = (be(t, p, 1), varlen(t, p + 1)) else { break };
                    let data = part(t, p + 1 + w, n);
                    p += 1 + w + n;
                    let text = || String::from_utf8_lossy(data).into_owned();
                    match kind {
                        0x01 if data.starts_with(b"@") => {
                            karaoke = true;
                            if data.starts_with(b"@T") && m.title.is_empty() {
                                m.title = text()[2..].trim().to_string();
                            }
                        }
                        0x01 | 0x05 if (kind == 0x05 || karaoke) && m.lyrics.len() < (64 << 10) => {
                            let word = text().replace(['/', '\r'], "\n").replace('\\', "\n\n");
                            m.lyrics.push_str(&word);
                        }
                        0x02 if m.copyright.is_empty() => m.copyright = text(),
                        0x03 if track.name.is_empty() => track.name = text().trim().to_string(),
                        0x04 if track.instrument.is_empty() => track.instrument = text().trim().to_string(),
                        0x51 if m.tempos.len() < 4096 => m.tempos.push((tick, be(data, 0, 3).unwrap_or(500_000))),
                        0x58 if m.time.is_none() => {
                            m.time = be(data, 0, 1).zip(be(data, 1, 1)).map(|(n, d)| (n, 1 << d.min(16)));
                        }
                        0x59 if m.key.is_none() => {
                            m.key = be(data, 0, 1).zip(be(data, 1, 1)).map(|(sf, mi)| (sf as u8 as i8, mi == 1));
                        }
                        0x2F => break,
                        _ => {}
                    }
                }
                0xF0 | 0xF7 => match varlen(t, p) {
                    Some((n, w)) => p += w + n,
                    None => break,
                },
                0xC0..=0xCF => {
                    if let Some(program) = be(t, p, 1).filter(|_| !track.programs.iter().any(|x| x.0 == channel)) {
                        track.programs.push((channel, program as u8));
                    }
                    p += 1;
                }
                0xD0..=0xDF => p += 1,
                0x90..=0x9F => {
                    // A note on of no velocity is a note's release.
                    if be(t, p + 1, 1).is_some_and(|v| v > 0) {
                        track.notes += 1;
                        track.channels |= 1 << channel;
                    }
                    p += 2;
                }
                0x80..=0xEF => p += 2,
                _ => break,
            }
        }
        m.end = m.end.max(tick);
        if m.tracks.len() < 256 {
            m.tracks.push(track);
        }
    }
    Some(m)
}

/// A MIDI file's facts: its length — the ticks played at its tempos —
/// its tempo, time and key, its words, and a line for each track.
pub(crate) fn midi(b: &[u8]) -> Info {
    let Some(mut m) = midi_walk(b) else { return Info::default() };
    let mut info = Info::default();
    let division = m.division;
    info.ms = if division & 0x8000 != 0 {
        // SMPTE time: frames a second (a negative byte), ticks a frame.
        (m.end * 1000).checked_div((256 - (division >> 8)) * (division & 0xff)).unwrap_or(0)
    } else {
        // Ticks a quarter note, a quarter note 500 000 µs until a tempo says.
        m.tempos.sort_by_key(|t| t.0);
        let (mut us, mut last, mut tempo) = (0u128, 0u64, 500_000u64);
        for &(tick, next) in m.tempos.iter().filter(|t| t.0 <= m.end).chain([&(m.end, 0)]) {
            us += u128::from(tick - last) * u128::from(tempo);
            (last, tempo) = (tick, next);
        }
        (us / 1000).checked_div(u128::from(division)).unwrap_or(0) as u64
    };
    let kind = ["0 (one track)", "1 (tracks played together)", "2 (separate patterns)"];
    info.tags.push(("format", kind.get(m.format as usize).map_or(m.format.to_string(), |k| k.to_string())));
    info.tags.push(("tracks", m.count.to_string()));
    info.tags.push((
        "division",
        if division & 0x8000 != 0 {
            format!("{} frames a second × {} ticks", 256 - (division >> 8), division & 0xff)
        } else {
            format!("{division} ticks a quarter note")
        },
    ));
    let bpm = |us: u64| (6e9 / us as f64).round() / 100.0;
    let tempos: Vec<f64> = m.tempos.iter().filter(|t| t.1 > 0).map(|t| bpm(t.1)).collect();
    if let Some(first) = tempos.first() {
        let (low, high) = tempos.iter().fold((*first, *first), |(l, h), t| (l.min(*t), h.max(*t)));
        info.tags.push(("tempo", format!("{first} BPM")));
        if low < high {
            let changes = crate::util::counted(tempos.len() - 1, "change", "changes");
            info.tag("tempo range", format!("{low}–{high} BPM, {changes}"));
        }
    }
    if let Some((beats, note)) = m.time {
        info.tag("time signature", format!("{beats}/{note}"));
    }
    if let Some((sharps, minor)) = m.key.filter(|k| (-7..=7).contains(&k.0)) {
        const MAJOR: [&str; 15] = ["C♭", "G♭", "D♭", "A♭", "E♭", "B♭", "F", "C", "G", "D", "A", "E", "B", "F♯", "C♯"];
        const MINOR: [&str; 15] = ["A♭", "E♭", "B♭", "F", "C", "G", "D", "A", "E", "B", "F♯", "C♯", "G♯", "D♯", "A♯"];
        let at = (sharps + 7) as usize;
        info.tag("key", if minor { format!("{} minor", MINOR[at]) } else { format!("{} major", MAJOR[at]) });
    }
    info.tag("title", &m.title);
    info.tag("copyright", &m.copyright);
    info.tag("notes", m.tracks.iter().map(|t| t.notes).sum::<u64>().to_string());
    // The words as they are sung: one tag, its lines kept.
    let words: Vec<&str> = m.lyrics.lines().map(str::trim).collect();
    info.tag("lyrics", words.join("\n").trim());
    for (i, t) in m.tracks.iter().enumerate().take(64) {
        let notes = if t.notes > 0 { crate::util::counted(t.notes as usize, "note", "notes") } else { String::new() };
        let mut parts = vec![t.name.clone(), t.instruments(), notes];
        parts.retain(|p| !p.is_empty());
        if !parts.is_empty() {
            info.lines.push((format!("track {}", i + 1), parts.join(" · ")));
        }
    }
    info
}

/// A MIDI file's tracks as a table: name, instruments, channels, notes
/// and events of each.
pub(crate) fn midi_tracks(b: &[u8]) -> Option<crate::schema::Body> {
    let m = midi_walk(b)?;
    let rows: Vec<Vec<String>> = m
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let n = |n: u64| if n > 0 { n.to_string() } else { String::new() };
            vec![(i + 1).to_string(), t.name.clone(), t.instruments(), t.channels(), n(t.notes), n(t.events)]
        })
        .collect();
    let columns = ["#", "name", "instrument", "channels", "notes", "events"].map(String::from).to_vec();
    let total = rows.len();
    (total > 0).then_some(crate::schema::Body::Table { columns, total, rows, mono: false })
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
        assert_eq!(info.codec(), "WMV 8, WMA, 44.1 kHz, stereo");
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
                ("tempo range", "120–240 BPM, 1 change"),
                ("notes", "1"),
            ]
        );
        // Each track says its name, its instrument and its notes.
        assert_eq!(
            info.lines,
            [("track 1".into(), "Lead".into()), ("track 2".into(), "Bass · Electric Piano 2 · 1 note".into())]
        );
        let Some(crate::schema::Body::Table { rows, .. }) = midi_tracks(&b) else { panic!("no table") };
        assert_eq!(rows[1], ["2", "Bass", "Electric Piano 2", "1", "1", "5"]);
        // SMPTE time: 25 frames a second, 40 ticks a frame, 1000 ticks.
        let b = cat(&[b"MThd\0\0\0\x06\0\0\0\x01\xe7\x28", &chunk(b"MTrk", b"\x87\x68\xff\x2f\0", true)]);
        assert_eq!(midi(&b).ms, 1000);
        // A track that claims more than the file holds, and events cut short.
        assert_eq!(midi(b"MThd\0\0\0\x06\0\x01\xff\xff\x01\xe0MTrk\xff\xff\xff\xff\0\x90\x3c").ms, 0);
        assert_eq!(midi(b"MTrk"), Info::default());
    }

    #[test]
    fn a_midi_says_its_signatures_and_its_words() {
        // 3/4 in D major; a karaoke track (`@T` its title, `/` a new line),
        // and a drum note on channel 10.
        let words = cat(&[
            b"\0\xff\x58\x04\x03\x02\x18\x08\0\xff\x59\x02\x02\0",
            b"\0\xff\x01\x06@TSong\0\xff\x01\x03One\0\xff\x01\x04/Two",
            b"\0\x99\x24\x40\0\xff\x2f\0",
        ]);
        let b = cat(&[b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0", &chunk(b"MTrk", &words, true)]);
        let info = midi(&b);
        let get = |k: &str| info.tags.iter().find(|t| t.0 == k).map(|t| t.1.as_str());
        assert_eq!((get("time signature"), get("key"), get("title")), (Some("3/4"), Some("D major"), Some("Song")));
        assert_eq!(get("lyrics"), Some("One\nTwo"));
        assert_eq!(info.lines, [("track 1".into(), "Drums · 1 note".into())]);
    }

    #[test]
    fn an_old_id3_tag_reads_like_a_new_one() {
        // v2.2: three letters, three bytes of size, no flags.
        let frame = |id: &[u8], body: &[u8]| cat(&[id, &(body.len() as u32).to_be_bytes()[1..], body]);
        let jpeg = cat(&[b"\xff\xd8\xff\xc0\0\x11\x08", &[0, 48, 0, 64], &[0; 12]]);
        let frames = cat(&[
            &frame(b"TT2", b"\0Sample"),
            &frame(b"TCO", b"\0(17)"),
            &frame(b"ULT", b"\0eng\0Line one\nLine two"),
            &frame(b"COM", b"\0engiTunNORM\0 0000"),
            &frame(b"TXX", b"\0replaygain_track_gain\0-6.5 dB"),
            &frame(b"PIC", &cat(&[b"\0JPG\x03\0", &jpeg])),
        ]);
        let b = cat(&[b"ID3\x02\0\0\0\0", &[(frames.len() >> 7) as u8, (frames.len() & 127) as u8], &frames]);
        let mut info = Info::default();
        id3(&b, &mut info);
        assert_eq!(
            tags(&info),
            [
                ("title", "Sample"),
                ("genre", "Rock"),
                ("lyrics", "Line one\nLine two"),
                ("track gain", "-6.5 dB"),
                ("cover", "JPEG, 64 × 48, 23 B"),
            ]
        );
        // A cover longer than the bytes in hand is still named, by its claimed size.
        let big = cat(&[b"ID3\x03\0\0\0\0\x7f\x7fAPIC\0\x01\0\0\0\0\0image/png\0\x03\0", b"\x89PNG"]);
        let mut info = Info::default();
        id3(&big, &mut info);
        assert_eq!(tags(&info), [("cover", "PNG, 64.0 KB")]);
        // ID3v1: the last 128 bytes.
        let mut v1 = [0u8; 128];
        v1[..9].copy_from_slice(b"TAGSample");
        (v1[126], v1[127]) = (7, 8);
        let mut info = Info::default();
        id3v1(&v1, &mut info);
        assert_eq!(tags(&info), [("title", "Sample"), ("track", "7"), ("genre", "Jazz")]);
        assert_eq!(
            (genre("12"), genre("(4)Eurodisco"), genre("Folk")),
            ("Other".into(), "Eurodisco".into(), "Folk".into())
        );
    }

    #[test]
    fn an_ape_tag_is_read_from_the_end_of_the_file() {
        let item =
            |flags: u32, k: &[u8], v: &[u8]| cat(&[&(v.len() as u32).to_le_bytes(), &flags.to_le_bytes(), k, &[0], v]);
        let items = cat(&[
            &item(0, b"Title", b"Sample"),
            &item(0, b"replaygain_album_gain", b"+1.00 dB"),
            &item(2, b"Cover Art (Front)", b"a.png\0\x89PNG....\0\0\0\rIHDR\0\0\0\x40\0\0\0\x30"),
        ]);
        let foot = cat(&[
            b"APETAGEX",
            &2000u32.to_le_bytes(),
            &(items.len() as u32 + 32).to_le_bytes(),
            &3u32.to_le_bytes(),
            &[0; 12],
        ]);
        let mut info = Info::default();
        apetag(&cat(&[b"sound", &items, &foot]), &mut info);
        assert_eq!(tags(&info), [("title", "Sample"), ("album gain", "+1.00 dB"), ("cover", "PNG, 64 × 48, 24 B")]);
    }

    #[test]
    fn a_flac_picture_is_noted_wherever_its_block_sits() {
        let x: u64 = 44100 << 44 | 1 << 41 | 15 << 36 | 88200;
        let picture = cat(&[
            &3u32.to_be_bytes(),
            &chunk(b"", b"image/jpeg", true)[..],
            &0u32.to_be_bytes(),
            &500u32.to_be_bytes(),
            &400u32.to_be_bytes(),
            &[0; 8],
            &200_000u32.to_be_bytes(),
        ]);
        // The picture's block claims 200 KB the bytes do not hold; the
        // comments after it are found where its length says.
        let mut b = cat(&[b"fLaC", &[0, 0, 0, 34], &[0; 10], &x.to_be_bytes(), &[0; 16]]);
        b.extend_from_slice(&cat(&[&[6], &(picture.len() as u32 + 200_000).to_be_bytes()[1..], &picture]));
        b.resize(b.len() + 200_000, 0);
        let comments = cat(&[&0u32.to_le_bytes(), &1u32.to_le_bytes(), &chunk(b"", b"LYRICS=La la", false)]);
        b.extend_from_slice(&cat(&[&[0x84, 0, 0, comments.len() as u8], &comments]));
        assert_eq!(tags(&flac(&b)), [("cover", "JPEG, 500 × 400, 195.3 KB"), ("lyrics", "La la")]);
    }

    #[test]
    fn a_fragmented_mp4_is_as_long_as_its_fragments() {
        let full = |kind: &[u8], body: &[u8]| bx(kind, &cat(&[&[0; 4], body]));
        let trak = bx(
            b"trak",
            &cat(&[
                &full(b"tkhd", &cat(&[&[0; 8], &1u32.to_be_bytes()])),
                &bx(
                    b"mdia",
                    &cat(&[&full(b"mdhd", &cat(&[&[0; 8], &1000u32.to_be_bytes()])), &full(b"hdlr", b"\0\0\0\0vide")]),
                ),
            ]),
        );
        let trex = full(b"trex", &cat(&[&1u32.to_be_bytes(), &[0; 4], &40u32.to_be_bytes()]));
        let moov = bx(
            b"moov",
            &cat(&[&bx(b"mvhd", &cat(&[&[0; 12], &1000u32.to_be_bytes(), &[0; 4]])), &trak, &bx(b"mvex", &trex)]),
        );
        // The last fragment starts at 2000 and holds 25 samples of the default 40.
        let moof = |base: u32| {
            let traf = cat(&[
                &bx(b"tfhd", &cat(&[&[0; 4], &1u32.to_be_bytes()])),
                &full(b"tfdt", &base.to_be_bytes()),
                &full(b"trun", &25u32.to_be_bytes()),
            ]);
            bx(b"moof", &bx(b"traf", &traf))
        };
        let b = cat(&[&bx(b"ftyp", b"iso5"), &moov, &moof(0), &bx(b"mdat", b"x"), &moof(2000), &bx(b"mdat", b"x")]);
        let f = crate::scratch::file("frag.mp4", &b);
        assert_eq!(probe(&f, "mp4").unwrap().ms, 3000);
        // A segment index says the length without the fragments: two pieces of 2.5 s.
        let entry = |ticks: u32| cat(&[&[0; 4], &ticks.to_be_bytes(), &[0; 4]]);
        let sidx =
            full(b"sidx", &cat(&[&[0; 4], &1000u32.to_be_bytes(), &[0; 8], &[0, 0, 0, 2], &entry(2500), &entry(2500)]));
        let b = cat(&[&bx(b"ftyp", b"iso5"), &moov, &sidx, &moof(0)]);
        let f = crate::scratch::file("dash.mp4", &b);
        assert_eq!(probe(&f, "mp4").unwrap().ms, 5000);
    }

    #[test]
    fn an_mp4_lists_its_tracks_chapters_and_cover() {
        let full = |kind: &[u8], body: &[u8]| bx(kind, &cat(&[&[0; 4], body]));
        // "eng" and "fra", packed five bits a letter.
        let trak = |handler: &[u8], entry: &[u8], lang: u16| {
            let mdhd =
                full(b"mdhd", &cat(&[&[0; 8], &600u32.to_be_bytes(), &1200u32.to_be_bytes(), &lang.to_be_bytes()]));
            let stsd = full(b"stsd", &cat(&[&[0; 4], &bx(entry, &cat(&[&[0; 16], &[0, 6], &[0; 6], &[0xBB, 0x80]]))]));
            let stts = full(b"stts", &cat(&[&1u32.to_be_bytes(), &50u32.to_be_bytes(), &24u32.to_be_bytes()]));
            let stbl = bx(b"stbl", &cat(&[&stsd, &stts]));
            bx(b"trak", &bx(b"mdia", &cat(&[&mdhd, &full(b"hdlr", &cat(&[&[0; 4], handler])), &bx(b"minf", &stbl)])))
        };
        let chpl = bx(
            b"chpl",
            &cat(&[&[1, 0, 0, 0, 0, 0, 0, 0, 2], &[0; 8], &[5], b"Intro", &600_000_000u64.to_be_bytes(), &[3], b"End"]),
        );
        let covr = bx(
            b"covr",
            &bx(b"data", &cat(&[&[0, 0, 0, 14, 0, 0, 0, 0], b"\x89PNG....\0\0\0\rIHDR\0\0\x02\0\0\0\x02\0"])),
        );
        let udta =
            bx(b"udta", &cat(&[&chpl, &bx(b"meta", &cat(&[&[0; 4], &bx(b"hdlr", &[0; 8]), &bx(b"ilst", &covr)]))]));
        let b = cat(&[
            &bx(b"mvhd", &cat(&[&[0; 12], &600u32.to_be_bytes(), &1200u32.to_be_bytes()])),
            &trak(b"vide", b"hvc1", 0x55c4),
            &trak(b"soun", b"ac-3", 0x15c7),
            &trak(b"soun", b"mp4a", 0x1a41),
            &trak(b"sbtl", b"tx3g", 0x15c7),
            &udta,
        ]);
        let info = moov(&b);
        assert_eq!((info.codec().as_str(), fps_text(info.fps)), ("HEVC, AC-3, 48 kHz, 5.1", "25".to_string()));
        assert_eq!(tags(&info), [("cover", "PNG, 512 × 512, 24 B")]);
        let lines: Vec<(&str, &str)> = info.lines.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            lines,
            [
                ("chapter 1", "0:00 Intro"),
                ("chapter 2", "1:00 End"),
                ("video", "HEVC, 25 fps"),
                ("audio 1", "AC-3, 48 kHz, 5.1, eng"),
                ("audio 2", "AAC, 48 kHz, 5.1, fra"),
                ("subtitles", "tx3g, eng"),
            ]
        );
    }

    #[test]
    fn a_matroska_lists_its_languages_chapters_and_attachments() {
        let track = |kind: u8, codec: &[u8], lang: &[u8]| {
            el(&[0xAE], &cat(&[&el(&[0x83], &[kind]), &el(&[0x86], codec), &el(&[0x22, 0xB5, 0x9C], lang)]))
        };
        let tracks = cat(&[
            &track(1, b"V_MPEGH/ISO/HEVC", b"und"),
            &track(2, b"A_AC3", b"eng"),
            &track(2, b"A_DTS", b"ger"),
            &track(0x11, b"S_TEXT/UTF8", b"eng"),
        ]);
        let atom = el(&[0xB6], &cat(&[&el(&[0x91], &[0x3B, 0x9A, 0xCA, 0x00]), &el(&[0x80], &el(&[0x85], b"Two"))]));
        let chapters = el(&[0x45, 0xB9], &atom);
        let file = |name: &[u8], mime: &[u8], data: &[u8]| {
            el(&[0x61, 0xA7], &cat(&[&el(&[0x46, 0x6E], name), &el(&[0x46, 0x60], mime), &el(&[0x46, 0x5C], data)]))
        };
        let attachments =
            cat(&[&file(b"cover.jpg", b"image/jpeg", b"\xff\xd8\xff\xe0"), &file(b"a.ttf", b"font/ttf", b"x")]);
        let body = cat(&[
            &el(&[0x16, 0x54, 0xAE, 0x6B], &tracks),
            &el(&[0x10, 0x43, 0xA7, 0x70], &chapters),
            &el(&[0x19, 0x41, 0xA4, 0x69], &attachments),
        ]);
        let info = matroska(&cat(&[&[0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff], &body]));
        assert_eq!(info.codec(), "HEVC, AC-3");
        assert_eq!(tags(&info), [("cover", "JPEG, 4 B"), ("attachments", "a.ttf")]);
        let lines: Vec<(&str, &str)> = info.lines.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            lines,
            [
                ("video", "HEVC"),
                ("audio 1", "AC-3, eng"),
                ("audio 2", "DTS, ger"),
                ("subtitles", "TEXT, eng"),
                ("chapter 1", "0:01 Two"),
            ]
        );
    }

    #[test]
    fn a_broadcast_wav_says_where_it_came_from() {
        let fmt = cat(&[&[1, 0, 2, 0], &48000u32.to_le_bytes(), &192_000u32.to_le_bytes(), &[4, 0, 16, 0]]);
        let mut bext = vec![0u8; 602];
        bext[..4].copy_from_slice(b"Take");
        bext[256..261].copy_from_slice(b"Mixer");
        bext[320..330].copy_from_slice(b"2026-01-02");
        bext[330..338].copy_from_slice(b"10:20:30");
        // An hour past midnight, in samples.
        bext[338..346].copy_from_slice(&(3600u64 * 48000).to_le_bytes());
        let ds64 = cat(&[&[0; 8], &384_000u64.to_le_bytes(), &[0; 12]]);
        let mut b = cat(&[b"RF64\xff\xff\xff\xffWAVE", &chunk(b"ds64", &ds64, false), &chunk(b"bext", &bext, false)]);
        b.extend_from_slice(&cat(&[&chunk(b"fmt ", &fmt, false), b"data\xff\xff\xff\xff"]));
        let info = wav(&b, u64::MAX);
        assert_eq!((info.ms, info.codec().as_str()), (2000, "PCM, 48 kHz, stereo, 16-bit"));
        assert_eq!(
            tags(&info),
            [
                ("description", "Take"),
                ("originator", "Mixer"),
                ("originated", "2026-01-02 10:20:30"),
                ("timecode", "01:00:00.000"),
            ]
        );
    }

    #[test]
    fn an_ogg_names_speex_and_an_ogm_film() {
        let mut head = [0u8; 80];
        head[..8].copy_from_slice(b"Speex   ");
        head[36..40].copy_from_slice(&16000u32.to_le_bytes());
        head[48] = 1;
        let speex = cat(&[&page(0, 3, &head), &page(32000, 3, b"sound")]);
        let info = ogg(&speex, &speex);
        assert_eq!((info.ms, info.codec().as_str()), (2000, "Speex, 16 kHz, mono"));
        // OGM: XVID at 25 frames a second (400 000 × 100 ns a frame), 50 frames.
        let mut video = [0u8; 56];
        video[..9].copy_from_slice(b"\x01video\0\0\0");
        video[9..13].copy_from_slice(b"XVID");
        video[17..25].copy_from_slice(&400_000u64.to_le_bytes());
        (video[45], video[49]) = (64, 48);
        let ogm = cat(&[&page(0, 1, &video), &page(50, 1, b"frames")]);
        let info = ogg(&ogm, &ogm);
        assert_eq!((info.width, info.height, info.ms, info.video), (64, 48, 2000, Some(true)));
        assert_eq!((info.vcodec.as_str(), fps_text(info.fps)), ("MPEG-4", "25".to_string()));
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
            b"ID3\x02\0\0\0\0\x7f\x7fPIC\0\0\x40\0JPG",
            b"ID3\x03\0\0\0\0\x7f\x7fTXXX\0\0\0\x20\0\0\x01",
            b"\xff\xd8\xff\xe0\0\x02",
            b"junkAPETAGEX\0\0\0\0\x10\0\0\0\x08\0\0\0",
            b"\x1a\x45\xdf\xa3\x80\x18\x53\x80\x67\xff",
            b"\0\0\0\x01moov",
        ] {
            let b = cat(&[magic, &[0xff; 96]]);
            for n in 0..=b.len() {
                let b = &b[..n];
                let mut info = Info::default();
                id3(b, &mut info);
                id3v1(b, &mut info);
                apetag(b, &mut info);
                flac_picture(b, &mut info);
                vorbis_comments(b, &mut info);
                let _ = (midi_tracks(b), fragment_end(b, &[(1, 0, 0)]), picture_size(b));
                let _ = (wav(b, u64::MAX), avi(b), flac(b), ogg(b, b), aiff(b), amr(b, 0), flv(b), asf(b), midi(b));
                let _ = (matroska(b), moov(b), mpeg_audio(b, u64::MAX), adts(b, u64::MAX));
            }
        }
    }
}
