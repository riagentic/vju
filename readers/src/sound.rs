//! Sound containers and codecs past the core ones: each format's own
//! header, read for its length, rate, channels and tags. Sound banks
//! (SoundFont, DLS, SFZ) and other files that hold no recording are
//! read as what they list.

use crate::probe::{self, Info, apetag, be, cut, latin, le, part, read_at};
use crate::schema::{Body, Doc, ROW_CAP};
use crate::sig::Hit;
use crate::{registry, util};
use std::fs::File;
use std::path::Path;

/// The formats of this module ffmpeg is asked to convert, and whether
/// each is sound only: `(id, audio)`.
pub const CONVERT: &[(&str, bool)] = &[
    ("aifc", true),
    ("dsf", true),
    ("voc", true),
    ("w64", true),
    ("rf64", true),
    ("svx8", true),
    ("gsm", true),
    ("speex", true),
    ("dts", true),
    ("truehd", true),
    ("mlp", true),
    ("eac3", true),
    ("latm", true),
    ("amrwb", true),
    ("adx", true),
    ("brstm", true),
    ("sph", true),
    ("avr", true),
    ("vag", true),
    ("mp2", true),
    ("3g2", false),
    ("ogm", false),
];

/// By signature, when no core signature matched.
pub fn magic(m: &[u8]) -> Option<Hit> {
    let at = |n: usize, sig: &[u8]| m.get(n..n + sig.len()) == Some(sig);
    let brand = |b: &[u8]| at(4, b"ftyp") && at(8, b);
    Some(match () {
        _ if at(0, b"DSD ") && at(28, b"fmt ") => ("dsf", "DSD stream header"),
        _ if at(0, b"Creative Voice File\x1a") => ("voc", "Creative Voice header"),
        _ if at(0, b"riff\x2e\x91\xcf\x11\xa5\xd6\x28\xdb\x04\xc1\0\0") => ("w64", "Wave64 header"),
        _ if at(0, b"RF64") && at(8, b"WAVE") => ("rf64", "RF64 header"),
        _ if at(0, b"FORM") && (at(8, b"8SVX") || at(8, b"16SV")) => ("svx8", "IFF sampled voice header"),
        _ if dts_frame(m).is_some() => ("dts", "DTS sync word"),
        _ if at(4, b"\xf8\x72\x6f\xba") => ("truehd", "TrueHD major sync"),
        _ if at(4, b"\xf8\x72\x6f\xbb") => ("mlp", "MLP major sync"),
        _ if brand(b"3g2a") || brand(b"3g2b") || brand(b"3g2c") => ("3g2", "3GPP2 brand"),
        _ if brand(b"f4v ") || brand(b"F4V ") || brand(b"F4P ") => ("f4v", "Flash MP4 brand"),
        _ if at(0, b".ra\xfd") => ("realmedia", "RealAudio header"),
        _ if adx_header(m).is_some() => ("adx", "CRI ADX header"),
        _ if at(0, b"RSTM\xfe\xff") => ("brstm", "BRSTM header"),
        _ if at(0, b"NIST_1A\n") => ("sph", "NIST SPHERE header"),
        _ if at(0, b"2BIT") && m.len() >= 128 => ("avr", "AVR header"),
        _ if at(0, b"VAGp") => ("vag", "PlayStation VAG header"),
        _ if loas_frame(m, 0).is_some_and(|n| loas_frame(m, n).is_some()) => ("latm", "LOAS sync words"),
        _ if mp2_frames(m) => ("mp2", "MPEG audio layer II frames"),
        _ if m.len() >= 8 * 33 && (0..8).all(|i| m[i * 33] >> 4 == 0xd) => ("gsm", "GSM 06.10 frames"),
        _ => return None,
    })
}

/// A closer look at what the core named `id`: a RIFF form that is no
/// plain WAV, an AIFF that is AIFF-C, an Ogg of Speex, an MP4's kind.
pub fn refine(id: &str, m: &[u8]) -> Option<Hit> {
    let at = |n: usize, sig: &[u8]| m.get(n..n + sig.len()) == Some(sig);
    Some(match id {
        "wav" if at(8, b"sfbk") => ("sf2", "RIFF SoundFont header"),
        "wav" if at(8, b"RMID") => ("rmi", "RIFF MIDI header"),
        "wav" if at(8, b"CDDA") => ("cda", "RIFF CD audio track header"),
        "aiff" if at(8, b"AIFC") => ("aifc", "AIFF-C header"),
        "ac3" if m.get(5).is_some_and(|b| b >> 3 > 10) => ("eac3", "E-AC-3 sync frame"),
        "amr" if m.starts_with(b"#!AMR-WB") => ("amrwb", "AMR-WB header"),
        "ogg" => {
            let first = part(m, 0, 4096);
            if at(28, b"Speex   ") {
                ("speex", "Ogg Speex header")
            } else if first.windows(9).any(|w| w == b"\x01video\0\0\0") {
                ("ogm", "Ogg media stream header")
            } else {
                return None;
            }
        }
        "mp4" if at(8, b"M4V ") || at(8, b"M4VH") || at(8, b"M4VP") => ("m4v", "iTunes video brand"),
        _ => return None,
    })
}

/// A text with no core lead: an SFZ instrument names its regions.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    let head = text.get(..text.len().min(4096)).unwrap_or("");
    (head.contains("<region>") && head.contains("sample="))
        .then_some((("sfz", "its regions name their samples"), false))
}

/// What the header of a file of this module's format `id` says: `None`
/// when the format is not this module's. `head` is the file's start (up
/// to 1 MB); `f` is for what lies further in, read by seeking.
pub fn probe(f: &mut File, id: &str, head: &[u8], size: u64) -> Option<Info> {
    // A name alone may have named the format: its header must open as
    // the format's own, or nothing is said of it.
    let opens: &[u8] = match id {
        "tta" => b"TTA1",
        "au" => b".snd",
        "caf" => b"caff",
        "dsf" => b"DSD ",
        "voc" => b"Creative Voice File",
        "w64" => b"riff",
        "svx8" => b"FORM",
        "brstm" => b"RSTM",
        "sph" => b"NIST_1A",
        "avr" => b"2BIT",
        "vag" => b"VAGp",
        _ => b"",
    };
    let info = match id {
        _ if !head.starts_with(opens) => None,
        "ac3" | "eac3" => ac3(head, size),
        "wavpack" => wavpack(head),
        "ape" => ape(head),
        "musepack" => musepack(head),
        "tta" => tta(head),
        "au" => au(head, size),
        "caf" => caf(f),
        "realmedia" => realmedia(head),
        "mxf" => mxf(head),
        "dsf" => dsf(f, head),
        "voc" => voc(f, head),
        "w64" => w64(head, size),
        "rf64" => Some(probe::wav(head, size)),
        "svx8" => svx8(f, head),
        "gsm" => {
            Some(Info { acodec: "GSM 06.10".into(), rate: 8000, channels: 1, kbps: 13, ms: size / 33 * 20, ..d() })
        }
        "dts" => dts(head, size),
        "truehd" | "mlp" => mlp(head),
        "latm" => latm(head, size),
        "amrwb" => Some(probe::amr(head, size)),
        "adx" => adx(head),
        "brstm" => rstm(head),
        "sph" => sph(head, size),
        "avr" => avr(head),
        "vag" => vag(head, size),
        "mp2" => Some(probe::mpeg_audio(head, size)),
        "rmi" => Some(probe::midi(riff_data(head))),
        _ => return None,
    };
    let mut info = info.unwrap_or_default();
    // These keep their tags at the end of the file, in an APE tag.
    if matches!(id, "wavpack" | "ape" | "musepack" | "tta") {
        apetag(&read_at(f, size.saturating_sub(1 << 20), 1 << 20), &mut info);
    }
    info.video.get_or_insert(false);
    Some(info)
}

/// The file's own content as a view, shown under the reason when the
/// window cannot play it: a MIDI's tracks, a sample bank's samples.
pub fn detail(_f: &mut File, id: &str, head: &[u8]) -> Option<Body> {
    match id {
        "midi" => probe::midi_tracks(head),
        "rmi" => probe::midi_tracks(riff_data(head)),
        _ => None,
    }
}

/// Read a file that holds no recording to play: a sound bank lists its
/// instruments, an Extended MIDI its sequences, a CD track's stub says
/// where on the disc the track is. `None` when `id` is none of them.
pub fn read(path: &Path, id: &str) -> Option<Result<Doc, String>> {
    if !matches!(id, "sf2" | "sfz" | "cda") {
        return None;
    }
    let fmt = registry::by_id(id)?;
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let doc = fmt.doc(path).meta("size", util::size(size));
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(e) => return Some(Err(format!("cannot open {}: {e}", path.display()))),
    };
    let head = read_at(&mut f, 0, 1 << 20);
    Some(Ok(match id {
        "sf2" => soundfont(doc, &mut f, fmt.label()),
        "sfz" => sfz(doc, &util::lf(&util::decode(&head).0), fmt.label()),
        _ => cda(doc, &head, fmt.label()),
    }))
}

/// An `Info` of sound alone.
fn d() -> Info {
    Info { video: Some(false), ..Info::default() }
}

/// `a × 1000 / b`, in 128 bits: milliseconds of `a` units at `b` a second.
fn ms(a: u64, b: u64) -> u64 {
    (u128::from(a) * 1000).checked_div(u128::from(b)).unwrap_or(0) as u64
}

/// The bits of some bytes, most significant first.
struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// The next `n` (at most 64) bits as a number; `None` past the end.
    fn get(&mut self, n: usize) -> Option<u64> {
        let mut v = 0;
        for _ in 0..n {
            let byte = *self.b.get(self.at / 8)?;
            v = v << 1 | u64::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(v)
    }

    fn skip(&mut self, n: usize) {
        self.at += n;
    }
}

/// The `data` chunk of a RIFF file (an RMI's MIDI file).
fn riff_data(b: &[u8]) -> &[u8] {
    probe::riff(b).find(|c| c.0 == b"data").map_or(&[], |c| c.1)
}

// ── Dolby, DTS, MLP: frames with a sync word ────────────────────────────

/// AC-3 and E-AC-3: the first frame's rate, channels and bitrate; the
/// length is the file's bytes at that rate (every frame is alike).
fn ac3(b: &[u8], size: u64) -> Option<Info> {
    const KBPS: [u64; 19] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640];
    const RATES: [u64; 3] = [48000, 44100, 32000];
    const CHANNELS: [u64; 8] = [2, 1, 2, 3, 3, 4, 4, 5];
    if !b.starts_with(&[0x0b, 0x77]) {
        return None;
    }
    let bsid = be(b, 5, 1)? >> 3;
    let mut r = Bits { b, at: 16 };
    let (rate, channels, kbps, length, name);
    if bsid <= 10 {
        // A checksum, the rate and frame size codes, the stream's id and
        // mode, the channel layout and what it implies, the LFE flag.
        r.skip(16);
        let (fscod, code) = (r.get(2)? as usize, r.get(6)? as usize);
        r.skip(8);
        let acmod = r.get(3)? as usize;
        r.skip(2 * (usize::from(acmod & 1 != 0 && acmod != 1) + usize::from(acmod & 4 != 0) + usize::from(acmod == 2)));
        channels = CHANNELS[acmod] + r.get(1)?;
        rate = *RATES.get(fscod)? >> bsid.saturating_sub(8);
        kbps = *KBPS.get(code >> 1)?;
        length = size.saturating_mul(8) / kbps;
        name = "AC-3";
    } else {
        // The stream's kind and id, the frame's size in words, the rate
        // (or a half rate), the blocks a frame, the layout, the LFE flag.
        r.skip(5);
        let frame = (r.get(11)? + 1) * 2;
        let fscod = r.get(2)? as usize;
        let (r2, blocks) = if fscod == 3 {
            (RATES.get(r.get(2)? as usize)? / 2, 6)
        } else {
            (RATES[fscod], [1, 2, 3, 6][r.get(2)? as usize])
        };
        channels = CHANNELS[r.get(3)? as usize] + r.get(1)?;
        rate = r2;
        kbps = (frame * 8 * rate + blocks * 128_000) / (blocks * 256_000);
        length = ms(size / frame * blocks * 256, rate);
        name = "E-AC-3";
    }
    Some(Info {
        acodec: name.into(),
        rate: rate as u32,
        channels: channels as u32,
        kbps: kbps as u32,
        ms: length,
        ..d()
    })
}

/// A DTS core frame at the start of `b`, in any of its four byte orders,
/// as 16-bit big-endian bytes: the first 16 bytes of it.
fn dts_frame(b: &[u8]) -> Option<[u8; 16]> {
    let raw: [u8; 16] = b.get(..16)?.try_into().ok()?;
    let swapped = |mut x: [u8; 16]| {
        x.as_chunks_mut::<2>().0.iter_mut().for_each(|c| c.swap(0, 1));
        x
    };
    // 14 bits in each 16: the top two of every word dropped.
    let packed = |x: [u8; 16]| {
        let mut out = [0u8; 16];
        let mut w = Bits { b: &x, at: 0 };
        let mut bit = 0;
        for _ in 0..8 {
            w.skip(2);
            let v = w.get(14)?;
            for i in (0..14).rev() {
                out[bit / 8] |= ((v >> i & 1) as u8) << (7 - bit % 8);
                bit += 1;
            }
        }
        Some(out)
    };
    match raw {
        [0x7f, 0xfe, 0x80, 0x01, ..] => Some(raw),
        [0xfe, 0x7f, 0x01, 0x80, ..] => Some(swapped(raw)),
        [0x1f, 0xff, 0xe8, 0x00, 0x07, x, ..] if x >> 4 == 0xf => packed(raw),
        [0xff, 0x1f, 0x00, 0xe8, x, 0x07, ..] if x >> 4 == 0xf => packed(swapped(raw)),
        _ => None,
    }
}

/// DTS: the first core frame's header — its size, its samples, the
/// channel layout, the rate and the bitrate. Every core frame is alike,
/// so the file's bytes over a frame's are its frames.
fn dts(b: &[u8], size: u64) -> Option<Info> {
    const RATES: [u64; 16] =
        [0, 8000, 16000, 32000, 0, 0, 11025, 22050, 44100, 0, 0, 12000, 24000, 48000, 96000, 192000];
    const CHANNELS: [u64; 16] = [1, 2, 2, 2, 2, 3, 3, 4, 4, 5, 6, 6, 6, 7, 8, 8];
    const KBPS: [u64; 32] = [
        32, 56, 64, 96, 112, 128, 192, 224, 256, 320, 384, 448, 512, 576, 640, 768, 960, 1024, 1152, 1280, 1344, 1408,
        1411, 1472, 1536, 1920, 2048, 3072, 3840, 0, 0, 0,
    ];
    let head = dts_frame(b)?;
    // A 14-bit stream spends 16 bits on every 14.
    let wide = matches!(b[0], 0x1f | 0xff) && b[..4] != [0xff, 0x1f, 0x00, 0xe8] || b[..2] == [0xff, 0x1f];
    let mut r = Bits { b: &head, at: 32 };
    r.skip(7);
    let blocks = r.get(7)? + 1;
    let frame = (r.get(14)? + 1) * if wide { 8 } else { 7 } / 7;
    let (amode, sfreq, rate) = (r.get(6)? as usize, r.get(4)? as usize, r.get(5)? as usize);
    r.skip(10);
    let lfe = u64::from(r.get(2)? != 0);
    Some(Info {
        acodec: "DTS".into(),
        rate: RATES[sfreq] as u32,
        channels: (CHANNELS.get(amode).copied().unwrap_or(0) + lfe) as u32,
        kbps: KBPS[rate] as u32,
        ms: ms(size / frame * blocks * 32, RATES[sfreq]),
        ..d()
    })
}

/// TrueHD and MLP: the first access unit's major sync — the rate, and
/// the channels of the fullest presentation it carries.
fn mlp(b: &[u8]) -> Option<Info> {
    let rate_of = |bits: u64| if bits == 15 { 0 } else { (if bits & 8 != 0 { 44100 } else { 48000 }) << (bits & 7) };
    let mut r = Bits { b, at: 64 };
    let (name, rate, channels);
    if cut(b, 4, 4)? == b"\xf8\x72\x6f\xba" {
        // The rate, then each presentation's channel groups, one bit a
        // group: (channels in the group) for the 6- and the 8-channel one.
        const GROUPS: [u32; 13] = [2, 1, 1, 2, 2, 2, 2, 1, 1, 2, 2, 1, 1];
        name = "TrueHD";
        rate = rate_of(r.get(4)?);
        r.skip(8);
        let six = r.get(5)?;
        r.skip(2);
        let eight = r.get(13)?;
        let count = |mask: u64, n: usize| (0..n).filter(|i| mask >> i & 1 == 1).map(|i| GROUPS[i]).sum::<u32>();
        channels = if eight != 0 { count(eight, 13) } else { count(six, 5) };
    } else {
        // The sample sizes, the rate, then the layout's number.
        const LAYOUTS: [u32; 21] = [1, 2, 3, 4, 3, 4, 5, 3, 4, 5, 4, 5, 6, 4, 5, 4, 5, 6, 5, 5, 6];
        name = "MLP";
        r.skip(8);
        rate = rate_of(r.get(4)?);
        r.skip(4 + 11);
        channels = LAYOUTS.get(r.get(5)? as usize).copied().unwrap_or(0);
    }
    Some(Info { acodec: name.into(), rate: rate as u32, channels, ..d() })
}

/// The length of the LOAS frame at `at` (its sync word, 11 bits of
/// `0x2B7`, then 13 of length), header included.
fn loas_frame(b: &[u8], at: usize) -> Option<usize> {
    let h = b.get(at..at + 3)?;
    (h[0] == 0x56 && h[1] & 0xe0 == 0xe0).then(|| 3 + (usize::from(h[1] & 0x1f) << 8 | usize::from(h[2])))
}

/// AAC in LATM frames behind LOAS sync words: the stream's configuration
/// in the first frame (object type, rate, channels), and the length by
/// the frames walked (1024 samples each) over the file's size.
fn latm(b: &[u8], size: u64) -> Option<Info> {
    const RATES: [u64; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    let mut r = Bits { b, at: 24 };
    let mut info = Info { acodec: "AAC".into(), ..d() };
    // "Use the same configuration" is 0 in a frame that carries one.
    if r.get(1)? == 0 {
        let version = r.get(1)?;
        if version == 1 {
            // Version A (reserved), then a value of 1 to 4 bytes.
            r.skip(1);
            let bytes = r.get(2)? as usize + 1;
            r.skip(8 * bytes);
        }
        // Same time framing, sub-frames, programs, layers.
        r.skip(1 + 6 + 4 + 3);
        if version == 1 {
            let bytes = r.get(2)? as usize + 1;
            r.skip(8 * bytes);
        }
        let object = r.get(5)?;
        let rate = match r.get(4)? {
            15 => r.get(24)?,
            i => RATES.get(i as usize).copied().unwrap_or(0),
        };
        let channels = r.get(4)?;
        info.acodec = match object {
            2 => "AAC-LC",
            5 => "HE-AAC",
            29 => "HE-AAC v2",
            _ => "AAC",
        }
        .into();
        (info.rate, info.channels) = (rate as u32, if channels == 7 { 8 } else { channels as u32 });
    }
    let (mut at, mut frames) = (0, 0u64);
    while let Some(n) = loas_frame(b, at) {
        (at, frames) = (at + n, frames + 1);
    }
    info.ms = probe::scaled(ms(frames * 1024, u64::from(info.rate)), at as u64, size);
    Some(info)
}

/// Whether `m` opens with two MPEG audio layer II frames, the second
/// where the first one's length puts it.
fn mp2_frames(m: &[u8]) -> bool {
    let frame = |at: usize| {
        let h = m.get(at..at + 4)?;
        // Sync, a version that exists, layer II, a real bitrate and rate.
        let (bi, ri) = (usize::from(h[2] >> 4), usize::from(h[2] >> 2 & 3));
        if h[0] != 0xff || h[1] & 0xe6 != 0xe4 || h[1] >> 3 & 3 == 1 || bi == 0 || bi == 15 || ri == 3 {
            return None;
        }
        let v1 = h[1] >> 3 & 3 == 3;
        let kbps = if v1 {
            [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384][bi - 1]
        } else {
            [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][bi - 1]
        };
        let rate = [44100usize, 48000, 32000][ri] >> (3 - usize::from(h[1] >> 3 & 3)).min(2);
        Some(144_000 * kbps / rate + usize::from(h[2] >> 1 & 1))
    };
    frame(0).is_some_and(|n| frame(n).is_some())
}

// ── Lossless packers ────────────────────────────────────────────────────

/// WavPack: the first block's header — the samples of the whole file,
/// and flags that pack the sample size, the rate and mono; a stream of
/// more than two channels says so in a sub-block.
fn wavpack(b: &[u8]) -> Option<Info> {
    const RATES: [u32; 15] =
        [6000, 8000, 9600, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200, 96000, 192000];
    if !b.starts_with(b"wvpk") {
        return None;
    }
    let (block, flags) = (le(b, 4, 4)?, le(b, 24, 4)?);
    let samples = le(b, 12, 4).filter(|n| *n != 0xffff_ffff).map_or(0, |n| n | le(b, 11, 1).unwrap_or(0) << 32);
    let mut info = Info {
        acodec: if flags >> 31 != 0 {
            "WavPack DSD"
        } else if flags & 8 != 0 {
            "WavPack hybrid"
        } else {
            "WavPack"
        }
        .into(),
        rate: RATES.get((flags >> 23 & 15) as usize).copied().unwrap_or(0),
        channels: if flags & 4 != 0 { 1 } else { 2 },
        bits: ((flags & 3) as u32 + 1) * 8,
        ..d()
    };
    // Sub-blocks: an id, a length in words (one byte, or three when the
    // id's top bit is set), the data.
    let body = part(b, 32, block.saturating_sub(24));
    let mut at = 0u64;
    for _ in 0..64 {
        let Some(id) = le(body, at, 1) else { break };
        let (n, head) = if id & 0x80 != 0 { (le(body, at + 1, 3), 4) } else { (le(body, at + 1, 1), 2) };
        let Some(n) = n else { break };
        let data = part(body, at + head, n * 2);
        match id & 0x3f {
            0x0d => info.channels = le(data, 0, 1).unwrap_or(0) as u32,
            0x27 => info.rate = le(data, 0, 3).unwrap_or(0) as u32,
            _ => {}
        }
        at += head + n * 2;
    }
    info.ms = ms(samples, u64::from(info.rate));
    Some(info)
}

/// Monkey's Audio: the descriptor and header (version 3.98 on), or the
/// old header: frames, blocks in each, rate, channels and bits.
fn ape(b: &[u8]) -> Option<Info> {
    if !b.starts_with(b"MAC ") {
        return None;
    }
    let version = le(b, 4, 2)?;
    let (each, last, frames, bits, channels, rate);
    if version >= 3980 {
        // The descriptor says its own length; the header follows it.
        let h = le(b, 8, 4)?;
        (each, last, frames) = (le(b, h + 4, 4)?, le(b, h + 8, 4)?, le(b, h + 12, 4)?);
        (bits, channels, rate) = (le(b, h + 16, 2)?, le(b, h + 18, 2)?, le(b, h + 20, 4)?);
    } else {
        let (level, flags) = (le(b, 6, 2)?, le(b, 8, 2)?);
        (channels, rate, frames, last) = (le(b, 10, 2)?, le(b, 12, 4)?, le(b, 24, 4)?, le(b, 28, 4)?);
        each = match version {
            3950.. => 73728 * 4,
            3900.. => 73728,
            3800.. if level >= 4000 => 73728,
            _ => 9216,
        };
        bits = if flags & 1 != 0 {
            8
        } else if flags & 8 != 0 {
            24
        } else {
            16
        };
    }
    Some(Info {
        acodec: format!("Monkey's Audio {}.{:02}", version / 1000, version % 1000 / 10),
        rate: rate as u32,
        channels: channels as u32,
        bits: bits as u32,
        ms: ms(frames.saturating_sub(1) * each + last, rate),
        ..d()
    })
}

/// Musepack: stream version 7's fixed header (frames of 1152 samples, a
/// rate index), or version 8's packets, whose `SH` one says the samples,
/// the rate and the channels.
fn musepack(b: &[u8]) -> Option<Info> {
    const RATES: [u64; 4] = [44100, 48000, 37800, 32000];
    let mut info = Info { acodec: "Musepack".into(), ..d() };
    if b.starts_with(b"MP+") {
        let rate = RATES[(le(b, 8, 4)? >> 16 & 3) as usize];
        (info.acodec, info.rate, info.channels) = (format!("Musepack SV{}", b[3] & 15), rate as u32, 2);
        info.ms = ms(le(b, 4, 4)? * 1152, rate);
        return Some(info);
    }
    // A number in bytes of seven bits, the top bit saying "more".
    let varint = |at: &mut u64| {
        let mut v = 0u64;
        for _ in 0..9 {
            let x = be(b, *at, 1)?;
            *at += 1;
            v = v << 7 | (x & 0x7f);
            if x & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    };
    let mut at = 4u64;
    for _ in 0..32 {
        let start = at;
        let key = cut(b, at, 2)?;
        at += 2;
        let n = varint(&mut at)?;
        if key == b"SH" {
            at += 5;
            let samples = varint(&mut at)?;
            let silence = varint(&mut at)?;
            let rate = RATES[(be(b, at, 1)? >> 5 & 3) as usize];
            (info.acodec, info.rate) = ("Musepack SV8".into(), rate as u32);
            info.channels = (be(b, at + 1, 1)? >> 4) as u32 + 1;
            info.ms = ms(samples.saturating_sub(silence), rate);
            return Some(info);
        }
        at = start.checked_add(n.max(3))?;
    }
    None
}

/// True Audio: channels, bits, rate and samples, in its first 22 bytes.
fn tta(b: &[u8]) -> Option<Info> {
    let (channels, bits, rate, samples) = (le(b, 6, 2)?, le(b, 8, 2)?, le(b, 10, 4)?, le(b, 14, 4)?);
    Some(Info {
        acodec: "True Audio".into(),
        rate: rate as u32,
        channels: channels as u32,
        bits: bits as u32,
        ms: ms(samples, rate),
        ..d()
    })
}

// ── PCM and its relatives ───────────────────────────────────────────────

/// Sun audio: where the data starts, its length, its encoding, rate and
/// channels; the words between the header and the data are its note.
fn au(b: &[u8], size: u64) -> Option<Info> {
    let (start, n, kind, rate, channels) = (be(b, 4, 4)?, be(b, 8, 4)?, be(b, 12, 4)?, be(b, 16, 4)?, be(b, 20, 4)?);
    let (name, bits) = match kind {
        1 => ("µ-law", 8),
        2 => ("PCM", 8),
        3 => ("PCM", 16),
        4 => ("PCM", 24),
        5 => ("PCM", 32),
        6 => ("PCM float", 32),
        7 => ("PCM float", 64),
        23..=26 => ("G.72x ADPCM", 4),
        27 => ("A-law", 8),
        _ => ("", 0),
    };
    // A length of all ones is "to the end of the file".
    let n = if n == 0xffff_ffff { size.saturating_sub(start) } else { n.min(size.saturating_sub(start)) };
    let mut info = Info { acodec: name.into(), rate: rate as u32, channels: channels as u32, bits, ..d() };
    info.ms = ms(n * 8, u64::from(bits) * channels * rate);
    info.tag("description", latin(part(b, 24, start.saturating_sub(24))));
    Some(info)
}

/// Core Audio: chunks of a name and a 64-bit length, walked by seeking
/// (the sound itself is one of them): `desc` (rate, codec, channels,
/// bits), `pakt` (the frames of a packed codec), `data`, `info` (tags).
fn caf(f: &mut File) -> Option<Info> {
    let mut info = d();
    let (mut rate, mut packet_bytes, mut frames, mut data) = (0.0, 0, None, 0);
    let mut at = 8u64;
    for _ in 0..64 {
        let h = read_at(f, at, 12);
        let (Some(tag), Some(n)) = (cut(&h, 0, 4), be(&h, 4, 8)) else { break };
        let body = if tag == b"data" { Vec::new() } else { read_at(f, at + 12, n.min(64 << 10)) };
        match tag {
            b"desc" => {
                rate = f64::from_bits(be(&body, 0, 8)?);
                info.acodec = match cut(&body, 8, 4)? {
                    b"lpcm" => "PCM".into(),
                    b"aac " => "AAC".into(),
                    b"alac" => "ALAC".into(),
                    b"opus" => "Opus".into(),
                    b"ulaw" => "µ-law".into(),
                    b"alaw" => "A-law".into(),
                    b"ima4" => "IMA ADPCM".into(),
                    b".mp3" => "MP3".into(),
                    other => latin(other),
                };
                packet_bytes = be(&body, 16, 4)?;
                (info.rate, info.channels, info.bits) =
                    (rate as u32, be(&body, 24, 4)? as u32, be(&body, 28, 4)? as u32);
            }
            b"pakt" => frames = be(&body, 8, 8),
            // The sound, after four bytes of edit count; all ones: to the end.
            b"data" => data = if n == u64::MAX { 0 } else { n.saturating_sub(4) },
            b"info" => {
                let mut words = part(&body, 4, u64::MAX).split(|c| *c == 0).map(String::from_utf8_lossy);
                while let (Some(k), Some(v)) = (words.next(), words.next()) {
                    if let Some(key) = probe::tag_key(&k) {
                        info.tag(key, v);
                    }
                }
            }
            _ => {}
        }
        if n == u64::MAX {
            break;
        }
        let Some(next) = at.checked_add(12 + n) else { break };
        at = next;
    }
    let frames = frames.or_else(|| data.checked_div(packet_bytes)).unwrap_or(0);
    info.ms = if rate >= 1.0 { (frames as f64 * 1000.0 / rate) as u64 } else { 0 };
    Some(info)
}

/// Creative Voice: blocks of a type and a 24-bit length, walked by
/// seeking: sound data (type 1: a rate divisor and a codec; type 9: the
/// rate, bits, channels and codec said outright) and silence.
fn voc(f: &mut File, b: &[u8]) -> Option<Info> {
    let codec = |c: u64| match c {
        0 | 4 => "PCM",
        1..=3 | 0x200 => "Creative ADPCM",
        6 => "A-law",
        7 => "µ-law",
        _ => "",
    };
    let mut info = d();
    let mut at = le(b, 20, 2)?;
    let mut us = 0u128;
    // Bytes a second of the last block that said: what follows it continues it.
    let mut pace = 1u64;
    for _ in 0..4096 {
        let h = read_at(f, at, 16);
        let (Some(kind), Some(n)) = (le(&h, 0, 1).filter(|k| *k != 0), le(&h, 1, 3)) else { break };
        match kind {
            1 => {
                let rate = 1_000_000 / (256 - le(&h, 4, 1)?).max(1);
                if info.rate == 0 {
                    (info.rate, info.channels, info.bits) = (rate as u32, 1, 8);
                    info.acodec = codec(le(&h, 5, 1)?).into();
                }
                pace = rate.max(1);
                us += u128::from(n.saturating_sub(2)) * 1_000_000 / u128::from(pace);
            }
            // More of the last block's sound.
            2 => us += u128::from(n) * 1_000_000 / u128::from(pace),
            // Silence: its samples less one, and a rate divisor.
            3 => us += u128::from(le(&h, 4, 2)? + 1) * u128::from(256 - le(&h, 6, 1)?),
            9 => {
                let (rate, bits, channels) = (le(&h, 4, 4)?, le(&h, 8, 1)?, le(&h, 9, 1)?);
                if info.rate == 0 {
                    (info.rate, info.channels, info.bits) = (rate as u32, channels as u32, bits as u32);
                    info.acodec = codec(le(&h, 10, 2)?).into();
                }
                pace = (bits / 8 * channels * rate).max(1);
                us += u128::from(n.saturating_sub(12)) * 1_000_000 / u128::from(pace);
            }
            _ => {}
        }
        at += 4 + n;
    }
    info.ms = (us / 1000) as u64;
    Some(info)
}

/// Sony Wave64: RIFF with 16-byte names and 64-bit lengths (each counts
/// its own 24-byte header), chunks padded to eight bytes.
fn w64(b: &[u8], size: u64) -> Option<Info> {
    let mut info = d();
    let mut at = 40u64;
    let mut byte_rate = 0;
    for _ in 0..64 {
        let (Some(tag), Some(n)) = (cut(b, at, 4), le(b, at + 16, 8)) else { break };
        let body = part(b, at + 24, n.saturating_sub(24));
        match tag {
            b"fmt " => {
                let format = le(body, 0, 2).filter(|f| *f != 0xfffe).or(le(body, 24, 2))?;
                info.acodec = probe::wave_format(format).into();
                (info.channels, info.rate) = (le(body, 2, 2)? as u32, le(body, 4, 4)? as u32);
                (byte_rate, info.bits) = (le(body, 8, 4)?, le(body, 14, 2)? as u32);
            }
            b"data" => info.ms = ms(n.saturating_sub(24).min(size), byte_rate),
            _ => {}
        }
        if n < 24 {
            break;
        }
        at = at.checked_add(n.checked_add(7)? & !7)?;
    }
    Some(info)
}

/// An Amiga sampled voice (8SVX, 16SV): `VHDR` (the rate, the packing),
/// `CHAN` (6 is stereo), the name and author chunks, and the length of
/// `BODY`. Chunks are walked by seeking: the body may come first.
fn svx8(f: &mut File, b: &[u8]) -> Option<Info> {
    let wide = cut(b, 8, 4)? == b"16SV";
    let mut info = Info { channels: 1, bits: if wide { 16 } else { 8 }, ..d() };
    let (mut body_n, mut at) = (0, 12u64);
    for _ in 0..64 {
        let h = read_at(f, at, 8);
        let (Some(tag), Some(n)) = (cut(&h, 0, 4), be(&h, 4, 4)) else { break };
        let body = if tag == b"BODY" { Vec::new() } else { read_at(f, at + 8, n.min(4096)) };
        match tag {
            b"VHDR" => {
                info.rate = be(&body, 12, 2)? as u32;
                info.acodec = match be(&body, 15, 1)? {
                    0 => "PCM",
                    1 => "Fibonacci delta",
                    _ => "Exponential delta",
                }
                .into();
            }
            b"CHAN" if be(&body, 0, 4) == Some(6) => info.channels = 2,
            b"NAME" => info.tag("title", latin(&body)),
            b"AUTH" => info.tag("artist", latin(&body)),
            b"ANNO" => info.tag("comment", latin(&body)),
            b"(c) " => info.tag("copyright", latin(&body)),
            b"BODY" => body_n = n,
            _ => {}
        }
        at += 8 + n + (n & 1);
    }
    // A packed body holds two samples a byte.
    let packed = if info.acodec == "PCM" { 1 } else { 2 };
    info.ms = ms(body_n * packed * 8, u64::from(info.bits * info.channels * info.rate));
    Some(info)
}

/// NIST SPHERE: a text header of `name -type value` lines.
fn sph(b: &[u8], size: u64) -> Option<Info> {
    let text = String::from_utf8_lossy(part(b, 0, 1024)).into_owned();
    let get = |name: &str| {
        let line = text.lines().find(|l| l.split_whitespace().next() == Some(name))?;
        line.split_whitespace().nth(2).map(str::to_string)
    };
    let number = |name: &str| get(name).and_then(|v| v.parse::<u64>().ok());
    let (rate, channels) = (number("sample_rate")?, number("channel_count").unwrap_or(1));
    let bytes = number("sample_n_bytes").unwrap_or(2);
    let start = text.lines().nth(1).and_then(|l| l.trim().parse::<u64>().ok()).unwrap_or(1024);
    let samples = number("sample_count").unwrap_or(size.saturating_sub(start) / (bytes * channels).max(1));
    let coding = get("sample_coding").unwrap_or_else(|| "pcm".into());
    let name = if coding.contains("shorten") {
        "Shorten"
    } else if coding.contains("ulaw") {
        "µ-law"
    } else if coding.contains("alaw") {
        "A-law"
    } else {
        "PCM"
    };
    let mut info =
        Info { acodec: name.into(), rate: rate as u32, channels: channels as u32, bits: bytes as u32 * 8, ..d() };
    info.ms = ms(samples, rate);
    info.tag("speaker", get("speaker_id").unwrap_or_default());
    info.tag("database", get("database_id").unwrap_or_default());
    Some(info)
}

/// AVR (Audio Visual Research, Atari): a name, mono or stereo, the bits,
/// the rate (24 bits) and the samples.
fn avr(b: &[u8]) -> Option<Info> {
    let (channels, bits) = (if be(b, 12, 2)? == 0 { 1 } else { 2 }, be(b, 14, 2)?);
    let (rate, samples) = (be(b, 23, 3)?, be(b, 26, 4)?);
    let mut info = Info { acodec: "PCM".into(), rate: rate as u32, channels, bits: bits as u32, ..d() };
    info.ms = ms(samples / u64::from(channels), rate);
    info.tag("title", latin(part(b, 4, 8)));
    Some(info)
}

/// PlayStation VAG: the data's bytes, the rate and a name; each 16
/// bytes of ADPCM are 28 samples.
fn vag(b: &[u8], size: u64) -> Option<Info> {
    let (bytes, rate) = (be(b, 12, 4)?.min(size), be(b, 16, 4)?);
    let mut info = Info { acodec: "PlayStation ADPCM".into(), rate: rate as u32, channels: 1, ..d() };
    info.ms = ms(bytes / 16 * 28, rate);
    info.tag("title", latin(part(b, 32, 16)));
    Some(info)
}

// ── DSD ─────────────────────────────────────────────────────────────────

/// A DSD stream file: the `fmt ` chunk (channels, the 1-bit rate, the
/// samples), and the ID3 tag the header points at.
fn dsf(f: &mut File, b: &[u8]) -> Option<Info> {
    let (channels, rate, samples) = (le(b, 52, 4)?, le(b, 56, 4)?, le(b, 64, 8)?);
    let mut info = Info {
        acodec: "DSD".into(),
        rate: rate as u32,
        channels: channels as u32,
        bits: 1,
        ms: ms(samples, rate),
        ..d()
    };
    if let Some(at) = le(b, 20, 8).filter(|at| *at > 0) {
        probe::id3(&read_at(f, at, 1 << 20), &mut info);
    }
    Some(info)
}

// ── RealMedia, MXF, Audible, OpenMG ─────────────────────────────────────

/// A RealAudio stream header (`.ra\xfd`): its version, and for version 4
/// and 5 the rate, bits and channels and the codec's four letters.
fn real_audio(b: &[u8], info: &mut Info) {
    let Some(version) = be(b, 4, 2) else { return };
    let at = match version {
        4 => 48,
        5 => 54,
        _ => {
            info.acodec = "RealAudio 1".into();
            (info.rate, info.channels) = (8000, 1);
            return;
        }
    };
    info.rate = be(b, at, 2).unwrap_or(0) as u32;
    info.bits = be(b, at + 4, 2).unwrap_or(0) as u32;
    info.channels = be(b, at + 6, 2).unwrap_or(0) as u32;
    // Version 4 names its interleaver and codec behind length bytes;
    // version 5 as four letters each.
    let codec = if version == 5 { part(b, at + 12, 4) } else { part(b, at + 14, 4) };
    info.acodec = match codec {
        b"cook" => "Cook",
        b"sipr" => "Sipro",
        b"atrc" => "ATRAC3",
        b"raac" | b"racp" => "AAC",
        b"dnet" => "AC-3",
        b"14_4" => "RealAudio 14.4",
        b"28_8" => "RealAudio 28.8",
        b"ralf" => "RealAudio Lossless",
        _ => "RealAudio",
    }
    .into();
}

/// RealMedia: chunks of a name and a length — `PROP` (the bitrate and
/// the length), `CONT` (title, author, copyright, comment), and one
/// `MDPR` a stream (a picture's codec, size and frame rate; a sound's
/// RealAudio header). A bare RealAudio file is that header alone.
fn realmedia(b: &[u8]) -> Option<Info> {
    let mut info = d();
    if b.starts_with(b".ra\xfd") {
        real_audio(b, &mut info);
        return Some(info);
    }
    let mut at = 0u64;
    for _ in 0..64 {
        let (Some(tag), Some(n)) = (cut(b, at, 4), be(b, at + 4, 4)) else { break };
        let c = part(b, at + 10, n.saturating_sub(10));
        match tag {
            b"PROP" => {
                info.kbps = (be(c, 4, 4)? / 1000) as u32;
                info.ms = be(c, 20, 4)?;
            }
            b"CONT" => {
                let mut p = 0;
                for key in ["title", "artist", "copyright", "comment"] {
                    let n = be(c, p, 2)?;
                    info.tag(key, latin(part(c, p + 2, n)));
                    p += 2 + n;
                }
            }
            b"MDPR" => {
                // Past the stream's numbers: its name and MIME type behind
                // length bytes, then the codec's own data behind a length.
                let name_n = be(c, 30, 1)?;
                let mime_n = be(c, 31 + name_n, 1)?;
                let data = part(c, 36 + name_n + mime_n, be(c, 32 + name_n + mime_n, 4)?);
                if cut(data, 4, 4) == Some(b"VIDO") && info.video != Some(true) {
                    info.video = Some(true);
                    info.vcodec = match cut(data, 8, 4)? {
                        b"RV10" => "RealVideo 1".into(),
                        b"RV20" => "RealVideo 2".into(),
                        b"RV30" => "RealVideo 3".into(),
                        b"RV40" => "RealVideo 4".into(),
                        other => latin(other),
                    };
                    (info.width, info.height) = (be(data, 12, 2)? as u32, be(data, 14, 2)? as u32);
                    info.fps = be(data, 22, 4)? as f64 / 65536.0;
                } else if data.starts_with(b".ra\xfd") && info.acodec.is_empty() {
                    real_audio(data, &mut info);
                }
            }
            b"DATA" => break,
            _ => {}
        }
        if n < 10 {
            break;
        }
        at += n;
    }
    Some(info)
}

/// MXF: KLV packets — a 16-byte key, a BER length, a value. The header's
/// metadata sets are lists of a 2-byte tag, a 2-byte length and a value:
/// a picture descriptor's size, rate and length, a sound descriptor's
/// rate, channels and bits, the package's name, the writer's product.
fn mxf(b: &[u8]) -> Option<Info> {
    let mut info = d();
    let (mut edit, mut length, mut sets) = ((0u64, 0u64), 0u64, 0);
    // What one set says of its own rate and length: a picture's count.
    let (mut rate, mut span, mut picture);
    // A track's edit rate and the longest sequence: the length when no
    // descriptor says one.
    let (mut track, mut longest) = ((0u64, 0u64), 0u64);
    let mut at = 0u64;
    for _ in 0..4096 {
        let (Some(key), Some(first)) = (cut(b, at, 16), be(b, at + 16, 1)) else { break };
        // BER: a length under 128 in one byte, else that many bytes of it.
        let (n, head) =
            if first < 0x80 { (first, 17) } else { (be(b, at + 17, (first & 0x7f).min(8))?, 17 + (first & 0x7f)) };
        let v = part(b, at + head, n);
        at = at.checked_add(head + n)?;
        if key[..4] != [0x06, 0x0e, 0x2b, 0x34] {
            break;
        }
        // A local set: `02 53`, and the kind of set in the 15th byte.
        if key[4..6] != [0x02, 0x53] {
            continue;
        }
        sets += 1;
        (rate, span, picture) = ((0, 0), 0, false);
        let mut p = 0u64;
        while let (Some(tag), Some(n)) = (be(v, p, 2), be(v, p + 2, 2)) {
            let x = part(v, p + 4, n);
            p += 4 + n;
            let number = be(x, 0, x.len().min(8) as u64).unwrap_or(0);
            match tag {
                0x3203 => (info.width, picture) = (number as u32, true),
                0x3202 if info.height == 0 => info.height = number as u32,
                // Fields kept apart: the stored height is one field's.
                0x320c if number == 1 || number == 4 => info.height *= 2,
                0x3001 => rate = (be(x, 0, 4)?, be(x, 4, 4)?),
                0x3002 => span = number,
                0x4b01 => track = (be(x, 0, 4)?, be(x, 4, 4)?),
                // All ones: not yet known when the header was written.
                0x0202 if number < 1 << 40 => longest = longest.max(number),
                0x3d03 => info.rate = be(x, 0, 4)?.checked_div(be(x, 4, 4)?).unwrap_or(0) as u32,
                0x3d07 => info.channels = info.channels.max(number as u32),
                0x3d01 => info.bits = number as u32,
                // The picture's coding, a label: its family in bytes 13 on.
                0x3201 => {
                    info.video = Some(true);
                    info.vcodec = match x.get(11..14)? {
                        [0x02, 0x01, 0x20..=0x2f] => "MPEG-4",
                        [0x02, 0x01, 0x30..=0x3f] => "H.264",
                        [0x02, 0x01, _] => "MPEG-2",
                        [0x02, 0x02, _] => "DV",
                        [0x02, 0x03, 0x01] => "JPEG 2000",
                        [0x02, 0x03, 0x06] => "ProRes",
                        [0x02, 0x71, _] => "DNxHD",
                        [0x01, ..] => "uncompressed",
                        _ => "",
                    }
                    .into();
                }
                0x4402 => info.tag("title", probe::utf16(x, true)),
                0x3c01 => info.tag("company", probe::utf16(x, true)),
                0x3c02 => info.tag("product", probe::utf16(x, true)),
                _ => {}
            }
        }
        if picture {
            (edit, length) = (rate, span);
        }
    }
    if sets == 0 {
        return None;
    }
    if length == 0 || edit.1 == 0 {
        (edit, length) = (if edit.1 == 0 { track } else { edit }, longest);
    }
    if info.video == Some(true) && edit.1 > 0 {
        info.fps = edit.0 as f64 / edit.1 as f64;
    }
    if info.rate > 0 {
        info.acodec = "PCM".into();
    }
    info.ms = ms(length.saturating_mul(edit.1), edit.0);
    Some(info)
}

// ── Game audio ──────────────────────────────────────────────────────────

/// A CRI ADX header: `80 00`, where its copyright mark ends, and that
/// mark where it says: the bytes of the header.
fn adx_header(m: &[u8]) -> Option<&[u8]> {
    let end = 4 + usize::from(u16::from_be_bytes(m.get(2..4)?.try_into().ok()?));
    (m.starts_with(&[0x80, 0]) && m.get(end.checked_sub(6)?..end)? == b"(c)CRI").then(|| &m[..end])
}

/// CRI ADX: the channels, the rate and the samples.
fn adx(b: &[u8]) -> Option<Info> {
    let h = adx_header(b)?;
    let (channels, rate, samples) = (be(h, 7, 1)?, be(h, 8, 4)?, be(h, 12, 4)?);
    let name = match be(h, 4, 1)? {
        2..=4 => "CRI ADX ADPCM",
        0x10 => "AHX (MPEG-2 audio)",
        _ => "CRI ADX",
    };
    let mut info =
        Info { acodec: name.into(), rate: rate as u32, channels: channels as u32, ms: ms(samples, rate), ..d() };
    // Loop points: version 3 keeps them at 24, version 4 at 36.
    let at = if be(h, 18, 1) == Some(4) { 36 } else { 24 };
    if let (Some(1), Some(from), Some(to)) = (be(h, at, 4), be(h, at + 4, 4), be(h, at + 12, 4)) {
        info.tag("loop", format!("{} to {}", util::duration(ms(from, rate)), util::duration(ms(to, rate))));
    }
    Some(info)
}

/// Nintendo's streams (BRSTM, BCSTM, BFSTM): the byte order mark says
/// how numbers lie; the stream information says the codec, whether it
/// loops, the channels, the rate, the loop's start and the samples.
fn rstm(b: &[u8]) -> Option<Info> {
    let big = cut(b, 4, 2)? == [0xfe, 0xff];
    let n = |at: u64, w: u64| if big { be(b, at, w) } else { le(b, at, w) };
    let (codec, looped, channels, rate, from, samples);
    if b.starts_with(b"RSTM") {
        // The HEAD chunk's first part, by the offsets the header gives.
        let head = n(0x10, 4)?;
        let at = head + 8 + n(head + 0x0c, 4)?;
        (codec, looped, channels) = (n(at, 1)?, n(at + 1, 1)?, n(at + 2, 1)?);
        (rate, from, samples) = (n(at + 4, 2)?, n(at + 8, 4)?, n(at + 12, 4)?);
    } else {
        // A table of sections (id, offset); INFO (0x4000) points at the
        // stream information.
        let info =
            (0..n(0x10, 2)?.min(16)).find_map(|i| (n(0x14 + i * 12, 2)? == 0x4000).then(|| n(0x18 + i * 12, 4))?)?;
        let at = info + 8 + n(info + 0x0c, 4)?;
        (codec, looped, channels) = (n(at, 1)?, n(at + 1, 1)?, n(at + 2, 1)?);
        (rate, from, samples) = (n(at + 4, 4)?, n(at + 8, 4)?, n(at + 12, 4)?);
    }
    let name = match codec {
        0 => "PCM 8-bit",
        1 => "PCM 16-bit",
        2 => "Nintendo DSP ADPCM",
        3 => "IMA ADPCM",
        _ => "",
    };
    let mut info =
        Info { acodec: name.into(), rate: rate as u32, channels: channels as u32, ms: ms(samples, rate), ..d() };
    if looped != 0 {
        info.tag("loop", format!("from {}", util::duration(ms(from, rate))));
    }
    Some(info)
}

// ── Banks of instruments, and what holds no sound ───────────────────────

/// The chunks of a RIFF file's list `kind`, read by seeking: `(tag, body)`,
/// each body up to `cap` bytes. A list's own chunks are not opened.
fn riff_list(f: &mut File, kind: &[u8], cap: u64) -> Vec<([u8; 4], Vec<u8>)> {
    let mut at = 12u64;
    for _ in 0..64 {
        let h = read_at(f, at, 12);
        let (Some(tag), Some(n)) = (cut(&h, 0, 4), le(&h, 4, 4)) else { break };
        if tag == b"LIST" && cut(&h, 8, 4) == Some(kind) {
            let (mut out, mut p, end) = (Vec::new(), at + 12, at + 8 + n);
            for _ in 0..4096 {
                let h = read_at(f, p, 8);
                let (Some(tag), Some(n)) = (cut(&h, 0, 4), le(&h, 4, 4)) else { break };
                if p >= end {
                    break;
                }
                out.push((tag.try_into().unwrap_or([0; 4]), read_at(f, p + 8, n.min(cap))));
                p += 8 + n + (n & 1);
            }
            return out;
        }
        at += 8 + n + (n & 1);
    }
    Vec::new()
}

/// A SoundFont: what it is called and who made it (`INFO`), and its
/// presets — the instruments a player picks by bank and number — with
/// its instruments and samples counted.
fn soundfont(mut doc: Doc, f: &mut File, label: &str) -> Doc {
    for (tag, v) in riff_list(f, b"INFO", 4096) {
        let key = match &tag {
            b"INAM" => "name",
            b"isng" => "sound engine",
            b"IENG" => "engineers",
            b"IPRD" => "product",
            b"ICRD" => "created",
            b"ICOP" => "copyright",
            b"ICMT" => "comment",
            b"ISFT" => "tool",
            b"ifil" => {
                doc = doc.meta("version", format!("{}.{:02}", le(&v, 0, 2).unwrap_or(0), le(&v, 2, 2).unwrap_or(0)));
                continue;
            }
            _ => continue,
        };
        if !latin(&v).is_empty() {
            doc = doc.meta(key, latin(&v));
        }
    }
    // Fixed records, each list closed by a record that is no entry.
    let (mut presets, mut instruments, mut samples) = (Vec::new(), 0, 0);
    for (tag, v) in riff_list(f, b"pdta", 8 << 20) {
        match &tag {
            b"phdr" => {
                let all = v.as_chunks::<38>().0.iter();
                let n = all.len().saturating_sub(1);
                presets = all
                    .take(n)
                    .map(|r| (le(r, 22, 2).unwrap_or(0), le(r, 20, 2).unwrap_or(0), latin(&r[..20])))
                    .collect();
            }
            b"inst" => instruments = (v.len() / 22).saturating_sub(1),
            b"shdr" => samples = (v.len() / 46).saturating_sub(1),
            _ => {}
        }
    }
    presets.sort();
    let total = presets.len();
    let rows =
        presets.into_iter().take(ROW_CAP).map(|(bank, n, name)| vec![bank.to_string(), n.to_string(), name]).collect();
    let columns = ["bank", "preset", "name"].map(String::from).to_vec();
    doc.meta("presets", total.to_string())
        .meta("instruments", instruments.to_string())
        .meta("samples", samples.to_string())
        .summary(format!(
            "{label} · {} · {}",
            util::counted(total, "preset", "presets"),
            util::counted(samples, "sample", "samples")
        ))
        .body(Body::Table { columns, rows, total, mono: false })
}

/// An SFZ instrument: one row a region — its sample, keys, velocities
/// and root note — each inheriting what its group and the file's
/// global header set.
fn sfz(doc: Doc, text: &str, label: &str) -> Doc {
    use std::collections::HashMap;
    // Comments out; then headers `<name>` and opcodes `key=value`, a
    // value running to the next opcode (a sample's path may hold spaces).
    let clean: String = text.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    type Opcodes<'a> = HashMap<&'a str, &'a str>;
    let (mut global, mut group, mut control) = (Opcodes::new(), Opcodes::new(), Opcodes::new());
    let mut regions: Vec<Opcodes> = Vec::new();
    let (mut groups, mut header) = (0, "");
    let mut rest = clean.as_str();
    while !rest.trim_start().is_empty() {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix('<') {
            let end = r.find('>').unwrap_or(r.len());
            header = &r[..end];
            rest = r.get(end + 1..).unwrap_or("");
            match header {
                "group" => (groups, group) = (groups + 1, HashMap::new()),
                "region" if regions.len() < ROW_CAP => {
                    regions.push(global.iter().chain(group.iter()).map(|(k, v)| (*k, *v)).collect());
                }
                _ => {}
            }
            continue;
        }
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].trim();
        let value = &rest[eq + 1..];
        // The value ends where the next `word=` or header begins.
        let mut end = value.find(['<', '\n']).unwrap_or(value.len());
        if let Some(next) = value[..end].find('=') {
            end = value[..next].rfind(char::is_whitespace).unwrap_or(next);
        }
        let v = value[..end].trim();
        rest = &value[end..];
        match header {
            "global" => _ = global.insert(key, v),
            "group" => _ = group.insert(key, v),
            "control" => _ = control.insert(key, v),
            "region" => _ = regions.last_mut().map(|r| r.insert(key, v)),
            _ => {}
        }
    }
    let total = regions.len();
    let mut samples: Vec<&str> = regions.iter().filter_map(|r| r.get("sample").copied()).collect();
    samples.sort_unstable();
    samples.dedup();
    let rows = regions
        .iter()
        .map(|r| {
            let get = |k: &str| r.get(k).copied().unwrap_or("");
            let range = |lo: &str, hi: &str, one: &str| match (get(lo), get(hi), get(one)) {
                ("", "", one) => one.to_string(),
                (lo, hi, _) if lo == hi => lo.to_string(),
                (lo, hi, _) => format!("{lo}–{hi}"),
            };
            vec![
                get("sample").to_string(),
                range("lokey", "hikey", "key"),
                range("lovel", "hivel", ""),
                get("pitch_keycenter").to_string(),
            ]
        })
        .collect();
    let columns = ["sample", "keys", "velocity", "root"].map(String::from).to_vec();
    let mut doc = doc
        .meta("regions", total.to_string())
        .meta("groups", groups.to_string())
        .meta("samples", samples.len().to_string());
    if let Some(path) = control.get("default_path") {
        doc = doc.meta("sample folder", *path);
    }
    doc.summary(format!(
        "{label} · {} · {}",
        util::counted(total, "region", "regions"),
        util::counted(samples.len(), "sample", "samples")
    ))
    .body(Body::Table { columns, rows, total, mono: false })
}

/// A CD track's stub, as Windows shows a disc: the track's number, where
/// it starts and how long it is — the sound itself is on the disc.
fn cda(doc: Doc, b: &[u8], label: &str) -> Doc {
    let fmt = probe::riff(b).find(|c| c.0 == b"fmt ").map_or(&[][..], |c| c.1);
    let track = le(fmt, 2, 2).unwrap_or(0);
    // Frames (75 a second), seconds and minutes, a byte each.
    let time = |at: u64| {
        let (frames, s, m) =
            (le(fmt, at, 1).unwrap_or(0), le(fmt, at + 1, 1).unwrap_or(0), le(fmt, at + 2, 1).unwrap_or(0));
        format!("{m}:{s:02}.{:02}", frames * 100 / 75)
    };
    let doc = if fmt.len() >= 24 {
        doc.meta("track", track.to_string())
            .meta("starts at", time(16))
            .meta("length", time(20))
            .meta("disc serial", format!("{:08X}", le(fmt, 4, 4).unwrap_or(0)))
            .summary(format!("{label} · track {track} · {}", time(20)))
    } else {
        doc
    };
    doc.body(Body::unsupported("a CD track's stub holds no sound: it says where on the disc the track is"))
}

#[cfg(test)]
mod tests;
