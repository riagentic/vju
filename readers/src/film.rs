//! Video containers and elementary streams past the core ones: each
//! format's own header, read for its picture size, length and codecs.
//! MPEG program and transport streams are read from the stream itself:
//! their packs, tables and the first headers of each elementary stream.

use crate::probe::{Info, be, cut, latin, le, part, read_at, scaled};
use crate::schema::Body;
use crate::sig::Hit;
use std::fs::File;

/// The formats of this module ffmpeg is asked to convert, and whether
/// each is sound only: `(id, audio)`.
pub const CONVERT: &[(&str, bool)] = &[
    ("h264", false),
    ("hevc", false),
    ("obu", false),
    ("m2v", false),
    ("dirac", false),
    ("nut", false),
    ("ivf", false),
    ("y4m", false),
    ("dv", false),
    ("gxf", false),
    ("bink", false),
    ("smacker", false),
    ("roq", false),
    ("flic", false),
];

/// The most of a stream's end read for its last time stamp.
const TAIL: u64 = 1 << 20;
/// A 33-bit time stamp's range: it wraps every 26.5 hours.
const WRAP: u64 = (1 << 33) - 1;

/// By signature, when no core signature matched.
pub fn magic(b: &[u8]) -> Option<Hit> {
    let at = |n: u64, s: &[u8]| cut(b, n, s.len() as u64) == Some(s);
    Some(if at(0, b"nut/multimedia container\0") {
        ("nut", "NUT header")
    } else if at(0, b"DKIF\0\0") {
        ("ivf", "IVF header")
    } else if at(0, b"YUV4MPEG2 ") {
        ("y4m", "YUV4MPEG2 header")
    } else if at(0, b"\0\0\0\0\x01\xbc") && at(14, b"\xe1\xe2") {
        ("gxf", "GXF map packet")
    } else if bink(b).is_some() {
        ("bink", "Bink header")
    } else if at(0, b"SMK2") || at(0, b"SMK4") {
        ("smacker", "Smacker header")
    } else if at(0, b"\x84\x10\xff\xff\xff\xff") {
        ("roq", "RoQ header")
    } else if at(0, b"\x1f\x07\x00") && at(80, b"\x3f\x07\x00") {
        ("dv", "DV frame header")
    } else if at(0, b"BBCD\0") && dirac(b).is_some() {
        ("dirac", "Dirac sequence header")
    } else if obu(b).is_some() {
        ("obu", "AV1 sequence header")
    } else if h264(b).is_some() {
        ("h264", "H.264 parameter set")
    } else if hevc(b).is_some() {
        ("hevc", "HEVC parameter set")
    } else if flic(b).is_some() {
        ("flic", "FLIC header")
    } else {
        return None;
    })
}

/// A closer look at what the core named `id`: a bare MPEG video stream
/// among the MPEG files, an AMV or a 4X movie among the RIFF ones.
pub fn refine(id: &str, b: &[u8]) -> Option<Hit> {
    match (id, cut(b, 8, 4)) {
        ("mpeg", _) if b.starts_with(b"\0\0\x01\xb3") => Some(("m2v", "MPEG video sequence header")),
        _ => None,
    }
}

/// What the header of a file of this module's format `id` says: `None`
/// when the format is not this module's. `head` is the file's start (up
/// to 1 MB); `f` is for what lies further in, read by seeking.
pub fn probe(f: &mut File, id: &str, head: &[u8], size: u64) -> Option<Info> {
    let info = match id {
        "mpeg" | "m2ts" => Some(streams(f, id, head, size).info()),
        "h264" => h264(head),
        "hevc" => hevc(head),
        "obu" => obu(head),
        "m2v" => m2v(head),
        "dirac" => dirac(head),
        "nut" => nut(head),
        "ivf" => ivf(head),
        "y4m" => y4m(head, size),
        "dv" => dv(head, size),
        "gxf" => gxf(head),
        "bink" => bink(head),
        "smacker" => smacker(head),
        "roq" => roq(head, size),
        "flic" => flic(head),
        _ => return None,
    };
    // A format of this module whose header was cut still is one.
    info.or(Some(Info::default()))
}

/// The file's own content as a view: an MPEG stream's elementary
/// streams, one row each, shown under the reason when the window cannot
/// play it.
pub fn detail(f: &mut File, id: &str, head: &[u8]) -> Option<Body> {
    if !matches!(id, "mpeg" | "m2ts") {
        return None;
    }
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let found = streams(f, id, head, size);
    if found.streams.is_empty() {
        return None;
    }
    let rows: Vec<Vec<String>> = found
        .streams
        .iter()
        .map(|s| vec![s.id.clone(), s.kind.to_string(), s.codec.clone(), s.lang.clone(), s.facts()])
        .collect();
    Some(Body::Table {
        columns: ["stream", "kind", "codec", "language", "facts"].map(String::from).to_vec(),
        total: rows.len(),
        rows,
        mono: false,
    })
}

// ── Shared: numbers, bits ───────────────────────────────────────────────

/// A film of `codec`, `w` × `h`.
fn film(codec: &str, w: u64, h: u64) -> Info {
    Info { video: Some(true), vcodec: codec.into(), width: dim(w), height: dim(h), ..Info::default() }
}

/// A picture's side: 0 when the header's number is no side at all.
fn dim(x: u64) -> u32 {
    u32::try_from(x).ok().filter(|x| *x <= 1 << 16).unwrap_or(0)
}

/// `frames` shown at `fps`, in milliseconds.
fn span(frames: u64, fps: f64) -> u64 {
    if fps > 0.0 { (frames as f64 * 1000.0 / fps) as u64 } else { 0 }
}

/// `num / den`, 0 when there is no denominator.
fn ratio(num: u64, den: u64) -> f64 {
    if den == 0 { 0.0 } else { num as f64 / den as f64 }
}

/// A rate as it is said: `25`, `29.97`.
fn num(x: f64) -> String {
    format!("{x:.3}").trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Four characters of a codec, as the codec is called.
fn codec4(c: &[u8]) -> String {
    match c.to_ascii_uppercase().as_slice() {
        b"H264" | b"AVC1" | b"X264" => "H.264".into(),
        b"HEVC" | b"HVC1" | b"H265" => "HEVC".into(),
        b"VP80" => "VP8".into(),
        b"VP90" => "VP9".into(),
        b"AV01" => "AV1".into(),
        b"VP60" | b"VP61" | b"VP62" => "VP6".into(),
        b"VP30" | b"VP31" | b"VP3 " => "VP3".into(),
        b"MP4V" | b"XVID" | b"DIVX" | b"FMP4" => "MPEG-4".into(),
        b"MPG2" => "MPEG-2".into(),
        b"MPG1" => "MPEG-1".into(),
        b"MJPG" => "Motion JPEG".into(),
        b"CVID" => "Cinepak".into(),
        b"MP3 " | b".MP3" => "MP3".into(),
        b"AAC " | b"MP4A" | b"AACP" => "AAC".into(),
        b"OPUS" => "Opus".into(),
        b"VRBS" => "Vorbis".into(),
        b"SPX " => "Speex".into(),
        [b'P', _, b'D', _] | [_, b'D', _, b'P'] => "PCM".into(),
        b"NONE" => String::new(),
        // A wave format's number in place of the characters.
        [tag, 0, 0, 0] => match tag {
            0x01 => "PCM",
            0x50 => "MP2",
            0x55 => "MP3",
            0xff => "AAC",
            _ => "",
        }
        .into(),
        _ => latin(c),
    }
}

/// A reader of bits, most significant first: every read is checked.
struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// The next `n` (at most 32) bits.
    fn u(&mut self, n: usize) -> Option<u64> {
        let mut v = 0;
        for _ in 0..n {
            let byte = *self.b.get(self.at / 8)?;
            v = v << 1 | u64::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(v)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.at = self.at.checked_add(n).filter(|at| *at <= self.b.len() * 8)?;
        Some(())
    }

    /// An unsigned exp-Golomb number.
    fn ue(&mut self) -> Option<u64> {
        let mut zeros = 0;
        while self.u(1)? == 0 {
            zeros += 1;
            if zeros > 32 {
                return None;
            }
        }
        Some((1u64 << zeros) - 1 + self.u(zeros)?)
    }

    /// A signed exp-Golomb number (its size is all that is read here).
    fn se(&mut self) -> Option<i64> {
        let v = self.ue()? as i64;
        Some(if v & 1 == 1 { (v + 1) / 2 } else { -(v / 2) })
    }

    /// Dirac's interleaved exp-Golomb number.
    fn dirac(&mut self) -> Option<u64> {
        let mut v = 1u64;
        for _ in 0..32 {
            if self.u(1)? == 1 {
                return Some(v - 1);
            }
            v = v << 1 | self.u(1)?;
        }
        None
    }
}

/// The units of an Annex B stream (H.264, HEVC): what follows each
/// `00 00 01`, to the next one. At most the first 64 are told.
fn nals(b: &[u8]) -> impl Iterator<Item = &[u8]> {
    let next = |from: usize| b.get(from..).and_then(|r| r.windows(3).position(|w| w == [0, 0, 1])).map(|i| from + i);
    let mut start = next(0);
    std::iter::from_fn(move || {
        let s = start? + 3;
        start = next(s);
        b.get(s..start.unwrap_or(b.len()))
    })
    .take(64)
}

/// A unit's payload without its emulation prevention bytes (`00 00 03`
/// is `00 00`): at most its first kilobyte, where a parameter set ends.
fn rbsp(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len().min(1024));
    for (i, &x) in nal.iter().take(1024).enumerate() {
        if !(x == 3 && i >= 2 && nal[i - 1] == 0 && nal[i - 2] == 0) {
            out.push(x);
        }
    }
    out
}

// ── Elementary streams ──────────────────────────────────────────────────

/// What a parameter set says of its picture.
#[derive(Default)]
struct Sps {
    w: u64,
    h: u64,
    fps: f64,
    /// `High 4.1`: the profile and the level.
    profile: String,
}

impl Sps {
    /// A picture a decoder could hold.
    fn sane(self) -> Option<Self> {
        ((8..=16384).contains(&self.w) && (8..=16384).contains(&self.h)).then_some(self)
    }

    fn info(self, codec: &str) -> Info {
        let mut info = film(codec, self.w, self.h);
        info.fps = self.fps;
        info.tag("profile", self.profile);
        info
    }
}

/// An H.264 sequence parameter set (after its unit header byte).
fn h264_sps(nal: &[u8]) -> Option<Sps> {
    let raw = rbsp(nal);
    let mut r = Bits { b: &raw, at: 0 };
    let (profile, _, level) = (r.u(8)?, r.u(8)?, r.u(8)?);
    r.ue()?;
    let mut chroma = 1;
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        chroma = r.ue()?;
        if chroma == 3 {
            r.skip(1)?;
        }
        r.ue()?;
        r.ue()?;
        r.skip(1)?;
        if r.u(1)? == 1 {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if r.u(1)? == 1 {
                    let (mut last, mut next) = (8i64, 8i64);
                    for _ in 0..if i < 6 { 16 } else { 64 } {
                        if next != 0 {
                            next = (last + r.se()?).rem_euclid(256);
                        }
                        last = if next == 0 { last } else { next };
                    }
                }
            }
        }
    }
    r.ue()?;
    match r.ue()? {
        0 => _ = r.ue()?,
        1 => {
            r.skip(1)?;
            r.se()?;
            r.se()?;
            for _ in 0..r.ue()?.min(255) {
                r.se()?;
            }
        }
        _ => {}
    }
    r.ue()?;
    r.skip(1)?;
    let (w, h) = (r.ue()?.checked_add(1)?, r.ue()?.checked_add(1)?);
    let frames = r.u(1)?;
    if frames == 0 {
        r.skip(1)?;
    }
    r.skip(1)?;
    let (mut cx, mut cy) = (0, 0);
    if r.u(1)? == 1 {
        let (l, rt, t, bt) = (r.ue()?, r.ue()?, r.ue()?, r.ue()?);
        let (sw, sh) = match chroma {
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        };
        cx = l.saturating_add(rt).saturating_mul(sw);
        cy = t.saturating_add(bt).saturating_mul(sh * (2 - frames));
    }
    let mut fps = 0.0;
    // The picture is whole here; the timing further in may be cut.
    let mut vui = || -> Option<()> {
        if r.u(1)? == 0 {
            return None;
        }
        if r.u(1)? == 1 && r.u(8)? == 255 {
            r.skip(32)?;
        }
        if r.u(1)? == 1 {
            r.skip(1)?;
        }
        if r.u(1)? == 1 {
            r.skip(4)?;
            if r.u(1)? == 1 {
                r.skip(24)?;
            }
        }
        if r.u(1)? == 1 {
            r.ue()?;
            r.ue()?;
        }
        if r.u(1)? == 1 {
            let (tick, scale) = (r.u(32)?, r.u(32)?);
            fps = ratio(scale, tick * 2);
        }
        Some(())
    };
    vui();
    let name = match profile {
        66 => "Baseline".into(),
        77 => "Main".into(),
        88 => "Extended".into(),
        100 => "High".into(),
        110 => "High 10".into(),
        122 => "High 4:2:2".into(),
        244 => "High 4:4:4 Predictive".into(),
        p => format!("profile {p}"),
    };
    Sps {
        w: (w * 16).saturating_sub(cx),
        h: ((2 - frames) * h * 16).saturating_sub(cy),
        fps,
        profile: format!("{name} {}", num(level as f64 / 10.0)),
    }
    .sane()
}

/// HEVC's profile, tier and level block: `(profile, level)`.
fn hevc_ptl(r: &mut Bits, sub_layers: u64) -> Option<String> {
    r.skip(3)?;
    let profile = r.u(5)?;
    r.skip(32 + 48)?;
    let level = r.u(8)?;
    let present: Vec<(u64, u64)> = (0..sub_layers).map(|_| Some((r.u(1)?, r.u(1)?))).collect::<Option<_>>()?;
    if sub_layers > 0 {
        r.skip(2 * (8 - sub_layers as usize))?;
    }
    for (p, l) in present {
        r.skip(p as usize * 88 + l as usize * 8)?;
    }
    let name = match profile {
        1 => "Main".into(),
        2 => "Main 10".into(),
        3 => "Main Still Picture".into(),
        4 => "Range Extensions".into(),
        p => format!("profile {p}"),
    };
    Some(format!("{name} {}", num(level as f64 / 30.0)))
}

/// An HEVC sequence parameter set (after its two header bytes).
fn hevc_sps(nal: &[u8]) -> Option<Sps> {
    let raw = rbsp(nal);
    let mut r = Bits { b: &raw, at: 0 };
    r.skip(4)?;
    let sub = r.u(3)?;
    r.skip(1)?;
    let profile = hevc_ptl(&mut r, sub)?;
    r.ue()?;
    let chroma = r.ue()?;
    if chroma == 3 {
        r.skip(1)?;
    }
    let (mut w, mut h) = (r.ue()?, r.ue()?);
    if r.u(1)? == 1 {
        let (l, rt, t, bt) = (r.ue()?, r.ue()?, r.ue()?, r.ue()?);
        let (sw, sh) = match chroma {
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        };
        w = w.saturating_sub(l.saturating_add(rt).saturating_mul(sw));
        h = h.saturating_sub(t.saturating_add(bt).saturating_mul(sh));
    }
    let fps = hevc_timing(&mut r, sub).unwrap_or(0.0);
    Sps { w, h, fps, profile }.sane()
}

/// The rest of an HEVC sequence parameter set after its picture, each
/// part passed over by its own rule, to the frame rate its usability
/// information says.
fn hevc_timing(r: &mut Bits, sub: u64) -> Option<f64> {
    r.ue()?;
    r.ue()?;
    let poc = r.ue()?.min(12) as usize + 4;
    for _ in if r.u(1)? == 1 { 0 } else { sub }..=sub {
        r.ue()?;
        r.ue()?;
        r.ue()?;
    }
    for _ in 0..6 {
        r.ue()?;
    }
    // Scaling lists: four sizes, six matrices each (two of the largest).
    if r.u(1)? == 1 && r.u(1)? == 1 {
        for size in 0..4 {
            for _ in 0..if size == 3 { 2 } else { 6 } {
                if r.u(1)? == 0 {
                    r.ue()?;
                    continue;
                }
                if size > 1 {
                    r.se()?;
                }
                for _ in 0..(16usize << (size << 1)).min(64) {
                    r.se()?;
                }
            }
        }
    }
    r.skip(2)?;
    if r.u(1)? == 1 {
        r.skip(8)?;
        r.ue()?;
        r.ue()?;
        r.skip(1)?;
    }
    // The sets of reference pictures: one told whole, or as a change of
    // the one before it, whose size it then needs.
    let mut last = 0;
    for i in 0..r.ue()?.min(64) {
        if i != 0 && r.u(1)? == 1 {
            r.skip(1)?;
            r.ue()?;
            let mut n = 0;
            for _ in 0..=last {
                n += if r.u(1)? == 1 { 1 } else { r.u(1)? };
            }
            last = n;
        } else {
            last = r.ue()?.saturating_add(r.ue()?).min(64);
            for _ in 0..last {
                r.ue()?;
                r.skip(1)?;
            }
        }
    }
    if r.u(1)? == 1 {
        for _ in 0..r.ue()?.min(32) {
            r.skip(poc + 1)?;
        }
    }
    r.skip(2)?;
    if r.u(1)? == 0 {
        return None;
    }
    if r.u(1)? == 1 && r.u(8)? == 255 {
        r.skip(32)?;
    }
    if r.u(1)? == 1 {
        r.skip(1)?;
    }
    if r.u(1)? == 1 {
        r.skip(4)?;
        if r.u(1)? == 1 {
            r.skip(24)?;
        }
    }
    if r.u(1)? == 1 {
        r.ue()?;
        r.ue()?;
    }
    r.skip(3)?;
    if r.u(1)? == 1 {
        for _ in 0..4 {
            r.ue()?;
        }
    }
    if r.u(1)? == 0 {
        return None;
    }
    let (tick, scale) = (r.u(32)?, r.u(32)?);
    Some(ratio(scale, tick))
}

/// The frame rate an HEVC video parameter set says, when it says one.
fn hevc_vps_fps(nal: &[u8]) -> Option<f64> {
    let raw = rbsp(nal);
    let mut r = Bits { b: &raw, at: 0 };
    r.skip(12)?;
    let sub = r.u(3)?;
    r.skip(17)?;
    hevc_ptl(&mut r, sub)?;
    for _ in if r.u(1)? == 1 { 0 } else { sub }..=sub {
        r.ue()?;
        r.ue()?;
        r.ue()?;
    }
    let (max_id, sets) = (r.u(6)?, r.ue()?);
    r.skip(usize::try_from(sets.checked_mul(max_id + 1)?).ok()?)?;
    if r.u(1)? == 0 {
        return None;
    }
    let (tick, scale) = (r.u(32)?, r.u(32)?);
    Some(ratio(scale, tick)).filter(|f| *f > 0.0)
}

/// The first sane H.264 parameter set among a stream's units.
fn h264_units(b: &[u8]) -> Option<Sps> {
    nals(b).filter(|n| n.first().is_some_and(|x| x & 0x9f == 7)).find_map(|n| h264_sps(&n[1..]))
}

/// The first sane HEVC parameter set among a stream's units, with the
/// frame rate of its video parameter set.
fn hevc_units(b: &[u8]) -> Option<Sps> {
    let kind = |n: &[u8], k: u8| n.len() > 2 && n[0] == k << 1 && n[1] == 1;
    let mut sps = nals(b).filter(|n| kind(n, 33)).find_map(|n| hevc_sps(&n[2..]))?;
    if sps.fps == 0.0 {
        sps.fps = nals(b).filter(|n| kind(n, 32)).find_map(|n| hevc_vps_fps(&n[2..])).unwrap_or(0.0);
    }
    Some(sps)
}

/// A bare H.264 stream: it opens with a start code and a parameter set,
/// a delimiter or a note, and holds a parameter set that makes sense.
fn h264(b: &[u8]) -> Option<Info> {
    let first = b.strip_prefix(b"\0\0\0\x01").or_else(|| b.strip_prefix(b"\0\0\x01"))?.first()?;
    if !matches!(first & 0x9f, 6 | 7 | 9) {
        return None;
    }
    Some(h264_units(part(b, 0, 1 << 16))?.info("H.264"))
}

/// A bare HEVC stream, known the same way.
fn hevc(b: &[u8]) -> Option<Info> {
    let first = b.strip_prefix(b"\0\0\0\x01").or_else(|| b.strip_prefix(b"\0\0\x01"))?;
    if !(matches!(first.first()? >> 1, 32 | 33 | 35 | 39) && first.get(1) == Some(&1)) {
        return None;
    }
    Some(hevc_units(part(b, 0, 1 << 16))?.info("HEVC"))
}

/// A bare AV1 stream of low-overhead units: a temporal delimiter, then
/// the sequence header (profile, level, the largest picture).
fn obu(b: &[u8]) -> Option<Info> {
    let body = b.strip_prefix(b"\x12\x00\x0a")?;
    let n = usize::from(*body.first()?);
    let mut r = Bits { b: body.get(1..1 + n)?, at: 0 };
    let profile = r.u(3)?;
    r.skip(1)?;
    let (mut fps, mut level) = (0.0, 0);
    if r.u(1)? == 1 {
        level = r.u(5)?;
    } else {
        let (mut model, mut delay) = (false, 0);
        if r.u(1)? == 1 {
            let (tick, scale) = (r.u(32)?, r.u(32)?);
            fps = ratio(scale, tick);
            if r.u(1)? == 1 {
                // The ticks a picture lasts, less one: a number of zeros,
                // a one, as many bits again.
                let mut zeros = 0;
                while r.u(1)? == 0 {
                    zeros += 1;
                    if zeros > 32 {
                        return None;
                    }
                }
                fps /= ((1u64 << zeros) + r.u(zeros)?) as f64;
            }
            model = r.u(1)? == 1;
            if model {
                delay = r.u(5)? as usize + 1;
                r.skip(32 + 10)?;
            }
        }
        let display = r.u(1)? == 1;
        for i in 0..=r.u(5)? {
            r.skip(12)?;
            let idx = r.u(5)?;
            if idx > 7 {
                r.skip(1)?;
            }
            if model && r.u(1)? == 1 {
                r.skip(2 * delay + 1)?;
            }
            if display && r.u(1)? == 1 {
                r.skip(4)?;
            }
            if i == 0 {
                level = idx;
            }
        }
    }
    let (wb, hb) = (r.u(4)? as usize + 1, r.u(4)? as usize + 1);
    let (w, h) = (r.u(wb)? + 1, r.u(hb)? + 1);
    let name = ["Main", "High", "Professional"].get(profile as usize)?;
    Some(Sps { w, h, fps, profile: format!("{name} {}.{}", 2 + (level >> 2), level & 3) }.sane()?.info("AV1"))
}

/// The frame rates an MPEG video sequence header names by number.
const MPEG_FPS: [f64; 9] = [0.0, 24000.0 / 1001.0, 24.0, 25.0, 30000.0 / 1001.0, 30.0, 50.0, 60000.0 / 1001.0, 60.0];

/// An MPEG-1 or MPEG-2 video sequence header at the start of `b` (after
/// its start code), and the extension that makes it MPEG-2: the
/// picture, its shape, its rate, its profile and level.
fn mpeg_seq(b: &[u8]) -> Option<Info> {
    let mut r = Bits { b, at: 0 };
    let (w, h, aspect, rate, bitrate) = (r.u(12)?, r.u(12)?, r.u(4)?, r.u(4)?, r.u(18)?);
    if w == 0 || h == 0 || rate == 0 || rate > 8 {
        return None;
    }
    let mut info = film("MPEG-1", w, h);
    info.fps = MPEG_FPS[rate as usize];
    // The extension, when it comes within the header's own reach.
    let ext = part(b, 0, 160).windows(4).position(|w| w == [0, 0, 1, 0xb5]).and_then(|i| b.get(i + 4..i + 10));
    if let Some(e) = ext.filter(|e| e[0] >> 4 == 1) {
        info.vcodec = "MPEG-2".into();
        let mut r = Bits { b: e, at: 4 };
        // Its six bytes: profile and level, the scan, more bits of the
        // size and the bit rate, and a fraction the frame rate is times.
        let mut bits = |n| r.u(n).unwrap_or(0);
        let (pl, progressive, _, wide, high, _, n, d) =
            (bits(8), bits(1), bits(2), bits(2), bits(2), bits(22), bits(2), bits(5));
        (info.width, info.height) = (dim(wide << 12 | w), dim(high << 12 | h));
        info.fps *= (n + 1) as f64 / (d + 1) as f64;
        let profile = ["", "High", "Spatially Scalable", "SNR Scalable", "Main", "Simple"].get((pl >> 4 & 7) as usize);
        let level = match pl & 15 {
            4 => "High",
            6 => "High 1440",
            8 => "Main",
            10 => "Low",
            _ => "",
        };
        if let Some(p) = profile.filter(|p| !p.is_empty() && !level.is_empty()) {
            info.tag("profile", format!("{p}@{level}"));
        }
        info.tag("scan", if progressive == 1 { "progressive" } else { "interlaced" });
        info.tag("aspect", ["", "1:1 pixels", "4:3", "16:9", "2.21:1"].get(aspect as usize).copied().unwrap_or(""));
    }
    // All ones is "variable": no rate to say.
    if bitrate != 0x3ffff {
        info.kbps = (bitrate * 400 / 1000) as u32;
    }
    Some(info)
}

/// A bare MPEG video stream.
fn m2v(b: &[u8]) -> Option<Info> {
    mpeg_seq(b.strip_prefix(b"\0\0\x01\xb3")?)
}

/// Dirac's preset pictures, by number: `(width, height, frames a second)`.
const DIRAC: [(u64, u64, f64); 21] = [
    (640, 480, 24000.0 / 1001.0),
    (176, 120, 15000.0 / 1001.0),
    (176, 144, 12.5),
    (352, 240, 15000.0 / 1001.0),
    (352, 288, 12.5),
    (704, 480, 15000.0 / 1001.0),
    (704, 576, 12.5),
    (720, 480, 30000.0 / 1001.0),
    (720, 576, 25.0),
    (1280, 720, 60000.0 / 1001.0),
    (1280, 720, 50.0),
    (1920, 1080, 30000.0 / 1001.0),
    (1920, 1080, 25.0),
    (1920, 1080, 60000.0 / 1001.0),
    (1920, 1080, 50.0),
    (2048, 1080, 24.0),
    (4096, 2160, 24.0),
    (3840, 2160, 60000.0 / 1001.0),
    (3840, 2160, 50.0),
    (7680, 4320, 60000.0 / 1001.0),
    (7680, 4320, 50.0),
];

/// A bare Dirac (VC-2) stream: its sequence header, a preset picture
/// and what the header changes of it.
fn dirac(b: &[u8]) -> Option<Info> {
    let mut r = Bits { b: b.strip_prefix(b"BBCD\0")?.get(8..)?, at: 0 };
    let (major, _, _, _, base) = (r.dirac()?, r.dirac()?, r.dirac()?, r.dirac()?, r.dirac()?);
    let (mut w, mut h, mut fps) = *DIRAC.get(base as usize)?;
    if r.u(1)? == 1 {
        (w, h) = (r.dirac()?, r.dirac()?);
    }
    for _ in 0..2 {
        if r.u(1)? == 1 {
            r.dirac()?;
        }
    }
    if r.u(1)? == 1 {
        fps = match r.dirac()? {
            0 => ratio(r.dirac()?, r.dirac()?),
            i => *[
                24000.0 / 1001.0,
                24.0,
                25.0,
                30000.0 / 1001.0,
                30.0,
                50.0,
                60000.0 / 1001.0,
                60.0,
                15000.0 / 1001.0,
                12.5,
            ]
            .get(i as usize - 1)?,
        };
    }
    Some(Sps { w, h, fps, profile: String::new() }.sane()?.info(if major >= 3 { "VC-2" } else { "Dirac" }))
}

// ── Sound headers inside a stream ───────────────────────────────────────

/// What a sound frame's header says: `(codec, rate, channels, kbps)`.
type Sound = (&'static str, u32, u32, u32);

/// The first MPEG audio frame header in `b`.
fn mpa(b: &[u8]) -> Option<Sound> {
    const KBPS: [[u32; 14]; 5] = [
        [32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
        [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
        [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
        [32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
        [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    ];
    part(b, 0, 2048).windows(4).find_map(|w| {
        let h = u32::from_be_bytes([w[0], w[1], w[2], w[3]]);
        let (ver, layer, br, sr) = (h >> 19 & 3, h >> 17 & 3, h >> 12 & 15, h >> 10 & 3);
        if h >> 21 != 0x7ff || ver == 1 || layer == 0 || br == 0 || br == 15 || sr == 3 {
            return None;
        }
        let row = match (ver == 3, layer) {
            (true, l) => 3 - l as usize,
            (false, 3) => 3,
            _ => 4,
        };
        let rate = [44100, 48000, 32000][sr as usize] >> [2, 0, 1, 0][ver as usize];
        let channels = if h >> 6 & 3 == 3 { 1 } else { 2 };
        Some((["", "MP3", "MP2", "MP1"][layer as usize], rate, channels, KBPS[row][br as usize - 1]))
    })
}

/// The first AAC frame header (ADTS) in `b`.
fn adts(b: &[u8]) -> Option<Sound> {
    const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    part(b, 0, 2048).windows(4).find_map(|w| {
        let rate = *RATES.get(usize::from(w[2] >> 2 & 15))?;
        (w[0] == 0xff && w[1] & 0xf6 == 0xf0).then_some(("AAC", rate, u32::from((w[2] & 1) << 2 | w[3] >> 6), 0))
    })
}

/// The first AC-3 frame header in `b`.
fn ac3(b: &[u8]) -> Option<Sound> {
    const KBPS: [u32; 19] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640];
    let at = part(b, 0, 2048).windows(2).position(|w| w == [0x0b, 0x77])?;
    let f = b.get(at..at + 8)?;
    let rate = *[48000, 44100, 32000].get(usize::from(f[4] >> 6))?;
    if f[5] >> 3 > 10 {
        return None;
    }
    let mut r = Bits { b: &f[6..], at: 0 };
    let mode = r.u(3)?;
    r.skip(2 * (usize::from(mode & 1 == 1 && mode != 1) + usize::from(mode & 4 != 0) + usize::from(mode == 2)))?;
    let channels = [2, 1, 2, 3, 3, 4, 4, 5][mode as usize] + r.u(1)? as u32;
    Some(("AC-3", rate, channels, *KBPS.get(usize::from(f[4] & 0x3f) >> 1)?))
}

// ── MPEG program and transport streams ──────────────────────────────────

/// One elementary stream of an MPEG stream.
#[derive(Clone, Default)]
struct Stream {
    /// Where it lives: a transport stream's PID, a program stream's id.
    id: String,
    /// `video`, `audio`, `subtitles` or `data`.
    kind: &'static str,
    codec: String,
    lang: String,
    width: u32,
    height: u32,
    fps: f64,
    rate: u32,
    channels: u32,
    kbps: u32,
    /// A picture's profile and level.
    profile: String,
    /// The stream's first bytes, kept until its header is read.
    buf: Vec<u8>,
    /// Whether its header was read, or given up.
    done: bool,
}

impl Stream {
    fn new(id: String, kind: &'static str, codec: &str) -> Self {
        Self { id, kind, codec: codec.into(), ..Self::default() }
    }

    /// `720 × 576, 25 fps, Main@Main` or `48 kHz, 6 channels, 384 kbps`.
    fn facts(&self) -> String {
        let mut s = Vec::new();
        if self.width > 0 {
            s.push(format!("{} × {}", self.width, self.height));
        }
        if self.fps > 0.0 {
            s.push(format!("{} fps", num(self.fps)));
        }
        s.push(self.profile.clone());
        if self.rate > 0 {
            s.push(format!("{} kHz", f64::from(self.rate) / 1000.0));
        }
        match self.channels {
            0 => {}
            1 => s.push("mono".into()),
            2 => s.push("stereo".into()),
            n => s.push(format!("{n} channels")),
        }
        if self.kbps > 0 {
            s.push(format!("{} kbps", self.kbps));
        }
        s.retain(|p| !p.is_empty());
        s.join(", ")
    }

    /// Read the stream's own first header from `payload`, once.
    fn feed(&mut self, payload: &[u8]) {
        if self.done {
            return;
        }
        // A picture's header may come after a megabyte's tenth; a sound
        // frame's is in the first packets.
        let cap = if self.kind == "video" { 128 << 10 } else { 4 << 10 };
        self.buf.extend_from_slice(part(payload, 0, (cap - self.buf.len().min(cap)) as u64));
        let buf = std::mem::take(&mut self.buf);
        let b = &buf;
        let found = match (self.kind, self.codec.as_str()) {
            ("video", "MPEG-1" | "MPEG-2") => b.windows(4).position(|w| w == [0, 0, 1, 0xb3]).and_then(|i| {
                // The extension follows the header: wait for it.
                let seq = mpeg_seq(&b[i + 4..]).filter(|_| b.len() >= i + 160 || b.len() >= cap)?;
                let profile = seq.tags.iter().find(|t| t.0 == "profile").map(|t| t.1.clone()).unwrap_or_default();
                self.codec = seq.vcodec.clone();
                Some((seq.width, seq.height, seq.fps, profile))
            }),
            ("video", "H.264") => h264_units(b).map(|s| (s.w as u32, s.h as u32, s.fps, s.profile)),
            ("video", "HEVC") => hevc_units(b).map(|s| (s.w as u32, s.h as u32, s.fps, s.profile)),
            ("audio", codec) => {
                let sound = match codec {
                    "MPEG audio" => mpa(b),
                    "AAC" => adts(b),
                    "AC-3" => ac3(b),
                    _ => None,
                };
                if let Some((codec, rate, channels, kbps)) = sound.filter(|_| b.len() >= 64) {
                    (self.codec, self.rate, self.channels, self.kbps) = (codec.into(), rate, channels, kbps);
                    self.done = true;
                }
                None
            }
            _ => None,
        };
        if let Some((w, h, fps, profile)) = found {
            (self.width, self.height, self.fps, self.profile) = (w, h, fps, profile);
            self.done = true;
        }
        // Read, or given up: the bytes are kept no longer.
        self.done |= buf.len() >= cap;
        if !self.done {
            self.buf = buf;
        }
    }
}

/// What walking an MPEG stream found.
#[derive(Default)]
struct Found {
    streams: Vec<Stream>,
    /// The first time stamp, and the longest way from it (90 kHz ticks).
    first: Option<u64>,
    ticks: u64,
    /// The same, of the pictures' stamps alone.
    seen: u64,
    /// A transport stream's programs and its first service's name.
    programs: usize,
    service: String,
    /// A program stream's kind and its mux rate in bytes a second.
    system: &'static str,
    mux: u64,
}

impl Found {
    /// Keep a time stamp: the earliest is the start, the farthest from it
    /// the end. A stamp a little before the start (a picture sent ahead of
    /// ones shown before it) moves the start; the 33 bits wrap.
    fn stamp(&mut self, pts: u64, picture: bool) {
        let Some(first) = self.first else { return self.first = Some(pts) };
        let (back, on) = (first.wrapping_sub(pts) & WRAP, pts.wrapping_sub(first) & WRAP);
        if back != 0 && back < 900_000 {
            self.first = Some(pts);
            self.ticks += back;
            self.seen += if self.seen > 0 { back } else { 0 };
        } else if on < 1 << 32 {
            self.ticks = self.ticks.max(on);
            self.seen = self.seen.max(if picture { on } else { 0 });
        }
    }

    /// The stream with `id`, made by `new` when it is first seen (at
    /// most 64 are kept).
    fn stream(&mut self, id: &str, new: impl FnOnce() -> Stream) -> Option<&mut Stream> {
        match self.streams.iter().position(|s| s.id == id) {
            Some(i) => self.streams.get_mut(i),
            None if self.streams.len() < 64 => {
                self.streams.push(new());
                self.streams.last_mut()
            }
            None => None,
        }
    }

    /// The streams as one file's facts: the first picture and the first
    /// sound, the length between the first and the last time stamp, and
    /// a line for every stream.
    fn info(&self) -> Info {
        let of = |kind: &'static str| self.streams.iter().filter(move |s| s.kind == kind);
        let mut info = Info::default();
        if !self.streams.is_empty() {
            info.video = Some(of("video").next().is_some());
        }
        if let Some(v) = of("video").next() {
            (info.vcodec, info.width, info.height, info.fps) = (v.codec.clone(), v.width, v.height, v.fps);
        }
        if let Some(a) = of("audio").next() {
            (info.acodec, info.rate, info.channels, info.kbps) = (a.codec.clone(), a.rate, a.channels, a.kbps);
        }
        if self.ticks > 0 {
            // The last picture is shown too; a sound may end after it.
            let shown = if self.seen > 0 { self.seen / 90 + span(1, info.fps) } else { 0 };
            info.ms = shown.max(self.ticks / 90);
        }
        info.tag("system", self.system);
        if self.programs > 1 {
            info.tag("programs", self.programs.to_string());
        }
        info.tag("service", &self.service);
        for kind in ["video", "audio", "subtitles", "data"] {
            let many = of(kind).count() > 1;
            for (i, s) in of(kind).enumerate() {
                let key = if many { format!("{kind} {}", i + 1) } else { kind.to_string() };
                let mut parts = vec![s.codec.clone(), s.lang.clone(), s.facts(), s.id.clone()];
                parts.retain(|p| !p.is_empty());
                info.lines.push((key, parts.join(", ")));
            }
        }
        info
    }
}

/// An MPEG stream walked: its head for the streams and the first time
/// stamp, its tail (when the head is not all of it) for the last.
fn streams(f: &mut File, id: &str, head: &[u8], size: u64) -> Found {
    let mut found = Found::default();
    let walk = if id == "m2ts" || ts_sync(head).is_some() && !head.starts_with(b"\0\0\x01") { ts } else { ps };
    walk(head, &mut found);
    if size > head.len() as u64 {
        walk(&read_at(f, size - TAIL.min(size), TAIL), &mut found);
    }
    // A bare video stream under a program stream's name.
    if found.streams.is_empty()
        && let Some(seq) = m2v(head)
    {
        let mut s = Stream::new(String::new(), "video", &seq.vcodec);
        (s.width, s.height, s.fps) = (seq.width, seq.height, seq.fps);
        found.streams.push(s);
    }
    found
}

/// A PES packet after its length field: its time stamp, when it has one,
/// and its payload. MPEG-2's header says its own length; MPEG-1's is
/// stuffing, a buffer size and the stamps.
fn pes(p: &[u8]) -> (Option<u64>, &[u8]) {
    let stamp = |at: u64| {
        let t = cut(p, at, 5)?;
        Some(u64::from(t[0] >> 1 & 7) << 30 | be(t, 1, 2)? >> 1 << 15 | be(t, 3, 2)? >> 1)
    };
    if p.first().is_some_and(|x| x & 0xc0 == 0x80) {
        let pts = if p.get(1).is_some_and(|x| x & 0x80 != 0) { stamp(3) } else { None };
        return (pts, part(p, 3 + be(p, 2, 1).unwrap_or(0), u64::MAX));
    }
    let mut at = p.iter().take(16).take_while(|x| **x == 0xff).count() as u64;
    if be(p, at, 1).is_some_and(|x| x & 0xc0 == 0x40) {
        at += 2;
    }
    match be(p, at, 1).map(|x| x >> 4) {
        Some(2) => (stamp(at), part(p, at + 5, u64::MAX)),
        Some(3) => (stamp(at), part(p, at + 10, u64::MAX)),
        _ => (None, part(p, at + 1, u64::MAX)),
    }
}

/// A program stream: its packs (MPEG-1 or MPEG-2, the mux rate) and each
/// PES packet's stream, time stamp and first bytes. A walk that loses
/// its place finds the next pack.
fn ps(b: &[u8], found: &mut Found) {
    let mut at = 0u64;
    for _ in 0..1 << 20 {
        let Some(code) = be(b, at, 4) else { break };
        if code >> 8 != 1 || code & 0xff < 0xb9 {
            let rest = part(b, at + 1, u64::MAX);
            let Some(i) = rest.windows(4).position(|w| w == [0, 0, 1, 0xba]) else { break };
            at += 1 + i as u64;
            continue;
        }
        let id = code & 0xff;
        if id == 0xb9 {
            at += 4;
            continue;
        }
        if id == 0xba {
            let Some(kind) = be(b, at + 4, 1) else { break };
            if kind >> 6 == 1 {
                found.system = "MPEG-2 program stream";
                found.mux = be(b, at + 10, 3).unwrap_or(0) >> 2;
                at += 14 + (be(b, at + 13, 1).unwrap_or(0) & 7);
            } else {
                found.system = "MPEG-1 system stream";
                found.mux = be(b, at + 9, 3).unwrap_or(0) >> 1 & 0x3f_ffff;
                at += 12;
            }
            found.mux *= 50;
            continue;
        }
        let Some(n) = be(b, at + 4, 2) else { break };
        let packet = part(b, at + 6, n);
        at += 6 + n;
        if !matches!(id, 0xbd | 0xc0..=0xef) {
            continue;
        }
        let (pts, payload) = pes(packet);
        if let Some(pts) = pts {
            found.stamp(pts, matches!(id, 0xe0..=0xef));
        }
        // A private stream's first byte says which of its streams this is.
        let sub = payload.first().copied().unwrap_or(0);
        let (name, payload) = if id == 0xbd {
            (format!("0xBD/0x{sub:02X}"), part(payload, 4, u64::MAX))
        } else {
            (format!("0x{id:02X}"), payload)
        };
        let mpeg2 = found.system.starts_with("MPEG-2");
        let new = || match (id, sub) {
            (0xe0..=0xef, _) => Stream::new(name.clone(), "video", if mpeg2 { "MPEG-2" } else { "MPEG-1" }),
            (0xc0..=0xdf, _) => Stream::new(name.clone(), "audio", "MPEG audio"),
            (_, 0x20..=0x3f) => Stream::new(name.clone(), "subtitles", "DVD subpicture"),
            (_, 0x80..=0x87) => Stream::new(name.clone(), "audio", "AC-3"),
            (_, 0x88..=0x8f) => Stream::new(name.clone(), "audio", "DTS"),
            (_, 0xa0..=0xaf) => {
                // A DVD's PCM says itself in three bytes: bits, rate, channels.
                let q = payload.get(1).copied().unwrap_or(0);
                let mut s = Stream::new(name.clone(), "audio", "PCM");
                (s.rate, s.channels, s.done) =
                    (if q >> 4 & 3 == 1 { 96000 } else { 48000 }, u32::from(q & 7) + 1, true);
                s.profile = format!("{}-bit", [16, 20, 24, 16][usize::from(q >> 6)]);
                s
            }
            _ => Stream::new(name.clone(), "data", "private stream"),
        };
        if let Some(s) = found.stream(&name, new) {
            s.feed(payload);
        }
    }
}

/// Where a transport stream's packets start and how long each is: 188
/// bytes, 192 with a Blu-ray's time code before each, 204 with a
/// broadcast's checks after — five sync bytes in a row say which.
fn ts_sync(b: &[u8]) -> Option<(usize, usize)> {
    [188, 192, 204].into_iter().find_map(|step| {
        (0..step).find(|first| (0..5).all(|i| b.get(first + i * step) == Some(&0x47))).map(|first| (first, step))
    })
}

/// What a program map's stream type and descriptors name: the kind of
/// stream, its codec, its language.
fn ts_stream(ty: u8, hdmv: bool, descs: &[u8]) -> (&'static str, &'static str, String) {
    let (mut kind, mut codec) = match ty {
        0x01 => ("video", "MPEG-1"),
        0x02 => ("video", "MPEG-2"),
        0x03 | 0x04 => ("audio", "MPEG audio"),
        0x0f => ("audio", "AAC"),
        0x11 => ("audio", "AAC (LATM)"),
        0x10 => ("video", "MPEG-4"),
        0x1b => ("video", "H.264"),
        0x24 => ("video", "HEVC"),
        0x33 => ("video", "VVC"),
        0xd1 => ("video", "Dirac"),
        0xea => ("video", "VC-1"),
        0x81 => ("audio", "AC-3"),
        0x87 => ("audio", "E-AC-3"),
        0x80 if hdmv => ("audio", "PCM"),
        0x82 if hdmv => ("audio", "DTS"),
        0x83 if hdmv => ("audio", "TrueHD"),
        0x84 if hdmv => ("audio", "E-AC-3"),
        0x85 if hdmv => ("audio", "DTS-HD"),
        0x86 if hdmv => ("audio", "DTS-HD Master Audio"),
        0x90 if hdmv => ("subtitles", "PGS"),
        0x92 if hdmv => ("subtitles", "Blu-ray text"),
        0x82 => ("subtitles", "SCTE-27"),
        0x86 => ("data", "SCTE-35 cues"),
        0x15 => ("data", "metadata"),
        _ => ("data", "private stream"),
    };
    let mut lang = String::new();
    let mut at = 0u64;
    while let (Some(tag), Some(n)) = (be(descs, at, 1), be(descs, at + 1, 1)) {
        let d = part(descs, at + 2, n);
        at += 2 + n;
        let code = |d: &[u8]| {
            let l = part(d, 0, 3);
            if l.len() == 3 && l.iter().all(u8::is_ascii_alphabetic) { latin(l) } else { String::new() }
        };
        // A private stream (type 6) is named by its descriptor alone.
        let named = match (tag, d) {
            (0x0a, _) => {
                lang = code(d);
                None
            }
            (0x6a, _) | (0x05, b"AC-3") => Some(("audio", "AC-3")),
            (0x7a, _) | (0x05, b"EAC3") => Some(("audio", "E-AC-3")),
            (0x7b, _) | (0x05, b"DTS1" | b"DTS2" | b"DTS3") => Some(("audio", "DTS")),
            (0x05, b"Opus") => Some(("audio", "Opus")),
            (0x05, b"BSSD") => Some(("audio", "PCM")),
            (0x05, b"HEVC") => Some(("video", "HEVC")),
            (0x05, b"VC-1") => Some(("video", "VC-1")),
            (0x05, b"AV01") => Some(("video", "AV1")),
            (0x59, _) | (0x56, _) => {
                lang = code(d);
                Some(("subtitles", if tag == 0x59 { "DVB subtitles" } else { "teletext" }))
            }
            _ => None,
        };
        if let Some(n) = named.filter(|_| ty == 0x06) {
            (kind, codec) = n;
        }
    }
    (kind, codec, lang)
}

/// A transport stream: the program table, each program's map (its
/// streams, with their types and languages), the service's name, and
/// each stream's time stamps and first bytes.
fn ts(b: &[u8], found: &mut Found) {
    let Some((first, step)) = ts_sync(b) else { return };
    // Tables being put together, by PID: `(pid, bytes)`; a table read
    // whole is not read again.
    let mut tables: Vec<(u64, Vec<u8>)> = Vec::new();
    let (mut maps, mut read): (Vec<u64>, Vec<u64>) = (Vec::new(), Vec::new());
    // A tail's walk knows the streams already and only wants their times.
    let known = !found.streams.is_empty();
    for p in b[first..].chunks_exact(step) {
        if p[0] != 0x47 {
            break;
        }
        let pid = u64::from(p[1] & 0x1f) << 8 | u64::from(p[2]);
        let start = p[1] & 0x40 != 0;
        let payload = match p[3] >> 4 & 3 {
            1 => &p[4..188],
            3 => part(p, 5 + u64::from(p[4]), 183u64.saturating_sub(u64::from(p[4]))),
            _ => continue,
        };
        let name = format!("PID 0x{pid:04X}");
        if (pid == 0 || pid == 0x11 || maps.contains(&pid)) && !read.contains(&pid) && !known {
            let i = match tables.iter().position(|t| t.0 == pid) {
                Some(i) => i,
                None => {
                    tables.push((pid, Vec::new()));
                    tables.len() - 1
                }
            };
            let t = &mut tables[i].1;
            if start {
                *t = part(payload, 1 + u64::from(payload.first().copied().unwrap_or(0)), u64::MAX).to_vec();
            } else if !t.is_empty() && t.len() < 4096 {
                t.extend_from_slice(payload);
            }
            // A section: its table's number, its length, then (for these
            // three) five bytes of ids and versions, the entries, a check.
            let Some(body) = be(t, 1, 2).and_then(|n| cut(t, 3, n & 0xfff)) else { continue };
            let entries = part(body, 5, (body.len() as u64).saturating_sub(9));
            match (pid, t[0]) {
                (0, 0) => {
                    maps = entries
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .filter(|e| e[0] | e[1] != 0)
                        .map(|e| be(e, 2, 2).unwrap_or(0) & 0x1fff)
                        .collect();
                    maps.truncate(64);
                    found.programs = maps.len();
                }
                (0x11, 0x42) => {
                    // The first service: its descriptors hold its name
                    // after its kind and its provider's name.
                    let descs = part(entries, 8, be(entries, 6, 2).unwrap_or(0) & 0xfff);
                    if descs.first() == Some(&0x48) {
                        let at = 4 + be(descs, 3, 1).unwrap_or(0);
                        let text = part(descs, at + 1, be(descs, at, 1).unwrap_or(0));
                        // A first byte under 0x20 names the text's alphabet.
                        found.service = latin(text.strip_prefix(&[0x15]).unwrap_or(text));
                    }
                }
                (_, 2) if pid != 0 && pid != 0x11 => {
                    let info = be(entries, 2, 2).unwrap_or(0) & 0xfff;
                    let hdmv = part(entries, 4, info).windows(4).any(|w| w == b"HDMV");
                    let mut at = 4 + info;
                    while let (Some(ty), Some(es), Some(n)) =
                        (be(entries, at, 1), be(entries, at + 1, 2), be(entries, at + 3, 2))
                    {
                        let (kind, codec, lang) = ts_stream(ty as u8, hdmv, part(entries, at + 5, n & 0xfff));
                        at += 5 + (n & 0xfff);
                        let id = format!("PID 0x{:04X}", es & 0x1fff);
                        if let Some(s) = found.stream(&id, || Stream::new(id.clone(), kind, codec)) {
                            s.lang = lang;
                        }
                    }
                }
                _ => continue,
            }
            read.push(pid);
            continue;
        }
        let Some(s) = found.streams.iter_mut().find(|s| s.id == name) else { continue };
        if start && payload.starts_with(&[0, 0, 1]) {
            let (pts, rest) = pes(part(payload, 6, u64::MAX));
            s.feed(rest);
            let picture = s.kind == "video";
            if let Some(pts) = pts {
                found.stamp(pts, picture);
            }
        } else if !s.buf.is_empty() {
            s.feed(payload);
        }
    }
    found.system = match step {
        192 => "MPEG transport stream (Blu-ray packets)",
        204 => "MPEG transport stream (204-byte packets)",
        _ => "MPEG transport stream",
    };
}

// ── Containers ──────────────────────────────────────────────────────────

/// A NUT number: seven bits a byte, the high bit says another follows.
fn nut_v(b: &[u8], at: &mut u64) -> Option<u64> {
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
}

/// NUT: each stream's header (its class, its codec's four characters, a
/// picture's size or a sound's rate and channels).
fn nut(b: &[u8]) -> Option<Info> {
    let b = part(b, 0, 1 << 16);
    let mut info = Info { video: Some(false), ..Info::default() };
    let (mut from, mut count) = (0usize, 0);
    while let Some(i) = b.get(from..).and_then(|r| r.windows(8).position(|w| w == b"NS\x11\x40\x5b\xf2\xf9\xdb")) {
        from += i + 8;
        count += 1;
        if count > 32 {
            break;
        }
        let mut at = from as u64;
        let mut stream = || -> Option<()> {
            if nut_v(b, &mut at)? > 4096 {
                at += 4;
            }
            let (_, class, n) = (nut_v(b, &mut at)?, nut_v(b, &mut at)?, nut_v(b, &mut at)?);
            let codec = codec4(cut(b, at, n)?);
            at += n;
            for _ in 0..5 {
                nut_v(b, &mut at)?;
            }
            at += nut_v(b, &mut at)?;
            match class {
                0 if info.video != Some(true) => {
                    (info.video, info.vcodec) = (Some(true), codec);
                    (info.width, info.height) = (dim(nut_v(b, &mut at)?), dim(nut_v(b, &mut at)?));
                }
                1 if info.acodec.is_empty() => {
                    info.acodec = codec;
                    let (num, den) = (nut_v(b, &mut at)?, nut_v(b, &mut at)?);
                    info.rate = ratio(num, den) as u32;
                    info.channels = nut_v(b, &mut at)?.min(255) as u32;
                }
                _ => {}
            }
            Some(())
        };
        stream();
    }
    info.tag("streams", count.to_string());
    Some(info)
}

/// IVF: the codec, the picture, the time base and the frame count.
fn ivf(b: &[u8]) -> Option<Info> {
    let mut info = film(&codec4(cut(b, 8, 4)?), le(b, 12, 2)?, le(b, 14, 2)?);
    let (rate, scale, frames) = (le(b, 16, 4)?, le(b, 20, 4)?, le(b, 24, 4)?);
    info.fps = ratio(rate, scale);
    info.ms = span(frames, info.fps);
    Some(info)
}

/// YUV4MPEG2: the header line's picture, rate, scan and sampling; the
/// frames are counted from the file's size, each one a line and a
/// picture of known size.
fn y4m(b: &[u8], size: u64) -> Option<Info> {
    let line = part(b, 0, 256).split(|c| *c == b'\n').next()?;
    let text = String::from_utf8_lossy(line.strip_prefix(b"YUV4MPEG2 ")?).into_owned();
    let field = |k: char| text.split(' ').find_map(|f| f.strip_prefix(k));
    let (w, h) = (field('W')?.parse::<u64>().ok()?, field('H')?.parse::<u64>().ok()?);
    let mut info = film("raw video", w, h);
    if info.width == 0 || info.height == 0 {
        return None;
    }
    if let Some((n, d)) = field('F').and_then(|f| f.split_once(':')) {
        info.fps = ratio(n.parse().unwrap_or(0), d.parse().unwrap_or(0));
    }
    let sampling = field('C').unwrap_or("420");
    info.tag("sampling", sampling);
    info.tag(
        "scan",
        match field('I') {
            Some("p") => "progressive",
            Some("t") => "interlaced, top field first",
            Some("b") => "interlaced, bottom field first",
            _ => "",
        },
    );
    let half = w.div_ceil(2);
    let samples = match sampling.get(..3) {
        Some("420") => w * h + 2 * half * h.div_ceil(2),
        Some("422") => w * h + 2 * half * h,
        Some("444") if sampling.contains("alpha") => 4 * w * h,
        Some("444") => 3 * w * h,
        Some("411") => w * h + 2 * w.div_ceil(4) * h,
        Some("mon") => w * h,
        _ => 0,
    };
    let deep = sampling.contains("p1") || sampling.contains("16");
    if samples > 0 {
        let frames = size.saturating_sub(line.len() as u64 + 1) / (samples * if deep { 2 } else { 1 } + 6);
        info.ms = span(frames, info.fps);
        info.tag("frames", frames.to_string());
    }
    Some(info)
}

/// DV: the first frame's header says the system (525 lines at 29.97 or
/// 625 at 25) and the kind of tape, and so each frame's size in bytes:
/// the length is the file's size in frames. The sound's rate is in the
/// first audio block.
fn dv(b: &[u8], size: u64) -> Option<Info> {
    let pal = cut(b, 0, 4)?[3] & 0x80 != 0;
    // The video's source pack (`0x60`), in the last block before the
    // picture, says the kind of tape.
    let kind = cut(b, 80 * 5 + 48 + 3, 5).filter(|p| p[0] == 0x60).map_or(0, |p| p[3] & 0x1f);
    let (codec, w, h, frame, fps) = match (kind, pal) {
        (0x04, false) => ("DVCPRO50", 720, 480, 240_000, 30000.0 / 1001.0),
        (0x04, true) => ("DVCPRO50", 720, 576, 288_000, 25.0),
        (0x14, _) => ("DVCPRO HD", 1280, 1080, 480_000, 30000.0 / 1001.0),
        (0x15, _) => ("DVCPRO HD", 1440, 1080, 576_000, 25.0),
        (0x18, false) => ("DVCPRO HD", 960, 720, 240_000, 60000.0 / 1001.0),
        (0x18, true) => ("DVCPRO HD", 960, 720, 288_000, 50.0),
        (_, false) => ("DV", 720, 480, 120_000, 30000.0 / 1001.0),
        (_, true) => ("DV", 720, 576, 144_000, 25.0),
    };
    let mut info = film(codec, w, h);
    info.fps = fps;
    info.ms = span(size / frame, fps);
    info.kbps = (frame as f64 * 8.0 * fps / 1000.0) as u32;
    info.tag("system", if pal { "625 lines, 50 fields (PAL)" } else { "525 lines, 60 fields (NTSC)" });
    // The sound's source pack (`0x50`), in the fourth audio block: its
    // rate, its width, its channels (12 bits at 32 kHz are two pairs).
    if let Some(p) = cut(b, 80 * 6 + 80 * 16 * 3 + 3, 5).filter(|p| p[0] == 0x50) {
        info.acodec = "PCM".into();
        info.rate = [48000, 44100, 32000].get(usize::from(p[4] >> 3 & 7)).copied().unwrap_or(0);
        info.bits = if p[4] & 7 == 0 { 16 } else { 12 };
        let pairs = [1, 0, 2, 4].get(usize::from(p[3] & 0x1f)).copied().unwrap_or(0);
        info.channels = 2 * if pairs == 1 && info.bits == 12 && info.rate == 32000 { 2 } else { pairs };
    }
    Some(info)
}

/// GXF: the map packet's material (first and last field, so the length)
/// and its tracks (each one's kind and frame rate).
fn gxf(b: &[u8]) -> Option<Info> {
    if cut(b, 16, 2)? != [0xe0, 0xff] {
        return None;
    }
    let material = part(b, 20, be(b, 18, 2)?);
    let (mut first, mut last, mut at) = (0, 0, 0);
    while let (Some(tag), Some(n)) = (be(material, at, 1), be(material, at + 1, 1)) {
        match (tag, be(material, at + 2, 4).filter(|_| n == 4)) {
            (0x41, Some(v)) => first = v,
            (0x42, Some(v)) => last = v,
            _ => {}
        }
        at += 2 + n;
    }
    let from = 20 + material.len() as u64;
    let tracks = part(b, from + 2, be(b, from, 2)?);
    let mut info = Info { video: Some(false), ..Info::default() };
    let (mut at, mut fields, mut sounds) = (0, 2, 0);
    for _ in 0..64 {
        let (Some(kind), Some(n)) = (be(tracks, at, 1), be(tracks, at + 2, 2)) else { break };
        let tags = part(tracks, at + 4, n);
        at += 4 + n;
        let (mut fps, mut t) = (0.0, 0);
        while let (Some(tag), Some(n)) = (be(tags, t, 1), be(tags, t + 1, 1)) {
            match (tag, be(tags, t + 2, 4).filter(|_| n == 4)) {
                (0x50, Some(v)) => {
                    fps = [0.0, 60.0, 60000.0 / 1001.0, 50.0, 30.0, 30000.0 / 1001.0, 25.0, 24.0, 24000.0 / 1001.0]
                        .get(v as usize)
                        .copied()
                        .unwrap_or(0.0)
                }
                (0x52, Some(v)) if v > 0 => fields = v,
                _ => {}
            }
            t += 2 + n;
        }
        let (video, codec) = match kind & 0x7f {
            3 | 4 => (true, "Motion JPEG"),
            11 | 12 | 20 => (true, "MPEG-2"),
            22 | 23 => (true, "MPEG-1"),
            13..=16 | 25 => (true, "DV"),
            9 | 10 => (false, "PCM"),
            17 => (false, "AC-3"),
            _ => continue,
        };
        if video && info.video != Some(true) {
            (info.video, info.vcodec, info.fps) = (Some(true), codec.into(), fps);
        } else if !video {
            sounds += 1;
            if info.acodec.is_empty() {
                (info.acodec, info.rate) = (codec.into(), 48000);
            }
        }
    }
    // The material is counted in fields.
    info.ms = span(last.saturating_sub(first), info.fps * fields as f64);
    if sounds > 0 {
        info.tag("sound tracks", sounds.to_string());
    }
    Some(info)
}

/// Bink: the picture, the frame count and rate, and each sound track's
/// rate and channels.
fn bink(b: &[u8]) -> Option<Info> {
    let sig = cut(b, 0, 4)?;
    let two = sig.starts_with(b"KB2");
    if !(two || sig.starts_with(b"BIK")) || !sig[3].is_ascii_lowercase() {
        return None;
    }
    let (frames, w, h, rate, per) = (le(b, 8, 4)?, le(b, 20, 4)?, le(b, 24, 4)?, le(b, 28, 4)?, le(b, 32, 4)?);
    let tracks = le(b, 40, 4)?;
    if w == 0 || h == 0 || w > 7680 || h > 4800 || frames == 0 || rate == 0 || per == 0 || tracks > 256 {
        return None;
    }
    let mut info = film(if two { "Bink 2" } else { "Bink" }, w, h);
    info.fps = ratio(rate, per);
    info.ms = span(frames, info.fps);
    info.tag("frames", frames.to_string());
    if tracks > 0 {
        // After the count: a newer file's four bytes more, a size for
        // each track, then each track's rate and flags.
        let at = 44 + if two && sig[3] >= b'i' { 4 } else { 0 } + 4 * tracks;
        info.acodec = "Bink Audio".into();
        info.rate = le(b, at, 2).unwrap_or(0) as u32;
        info.channels = if le(b, at + 2, 2).unwrap_or(0) & 0x2000 != 0 { 2 } else { 1 };
        info.tag("sound tracks", tracks.to_string());
    }
    Some(info)
}

/// Smacker: the picture, the frame count, a frame's time, and the first
/// sound track's rate, width and channels.
fn smacker(b: &[u8]) -> Option<Info> {
    let (w, h, frames) = (le(b, 4, 4)?, le(b, 8, 4)?, le(b, 12, 4)?);
    let mut info = film("Smacker", w, h);
    // A frame's time: milliseconds, or (negative) hundredths of them.
    let rate = le(b, 16, 4)? as u32 as i32;
    info.fps = match rate {
        0 => 10.0,
        r if r > 0 => 1000.0 / f64::from(r),
        r => 100_000.0 / -f64::from(r),
    };
    info.ms = span(frames, info.fps);
    info.tag("frames", frames.to_string());
    let tracks: Vec<u64> = (0..7).filter_map(|i| le(b, 72 + 4 * i, 4)).filter(|t| t >> 24 & 0x40 != 0).collect();
    if let Some(t) = tracks.first() {
        info.acodec = if t >> 24 & 0x80 != 0 { "Smacker audio" } else { "PCM" }.into();
        info.rate = (t & 0xff_ffff) as u32;
        info.bits = if t >> 24 & 0x20 != 0 { 16 } else { 8 };
        info.channels = if t >> 24 & 0x10 != 0 { 2 } else { 1 };
        info.tag("sound tracks", tracks.len().to_string());
    }
    Some(info)
}

/// RoQ: the frame rate, then the chunks: the picture's size, the sound's
/// channels, and the pictures counted (in proportion past the head).
fn roq(b: &[u8], size: u64) -> Option<Info> {
    let mut info = film("RoQ", 0, 0);
    info.fps = le(b, 6, 2)? as f64;
    let (mut at, mut frames) = (8u64, 0u64);
    for _ in 0..1 << 16 {
        let (Some(id), Some(n)) = (le(b, at, 2), le(b, at + 2, 4)) else { break };
        match id {
            0x1001 => (info.width, info.height) = (dim(le(b, at + 8, 2)?), dim(le(b, at + 10, 2)?)),
            0x1011 => frames += 1,
            0x1020 | 0x1021 if info.acodec.is_empty() => {
                (info.acodec, info.rate, info.channels) = ("RoQ DPCM".into(), 22050, id as u32 - 0x101f)
            }
            _ => {}
        }
        at += 8 + n;
    }
    info.ms = scaled(span(frames, info.fps), at.min(b.len() as u64), size);
    Some(info)
}

/// FLIC (FLI, FLC): a header with no signature at its start — its magic
/// is at byte 4 — so its size, depth and counts must make sense too.
fn flic(b: &[u8]) -> Option<Info> {
    let (bytes, magic, frames) = (le(b, 0, 4)?, le(b, 4, 2)?, le(b, 6, 2)?);
    let (w, h, depth, speed) = (le(b, 8, 2)?, le(b, 10, 2)?, le(b, 12, 2)?, le(b, 16, 4)?);
    let sane = matches!(magic, 0xaf11 | 0xaf12)
        && bytes >= 128
        && bytes >= (b.len() as u64).min(1 << 20)
        && depth == 8
        && frames > 0
        && (1..=4096).contains(&w)
        && (1..=4096).contains(&h);
    if !sane {
        return None;
    }
    let mut info = film(if magic == 0xaf11 { "FLI" } else { "FLC" }, w, h);
    // A frame's time: an FLI's in 70ths of a second, an FLC's in ms.
    let ms = if magic == 0xaf11 { speed * 1000 / 70 } else { speed };
    info.fps = ratio(1000, ms);
    info.ms = frames.saturating_mul(ms);
    info.tag("frames", frames.to_string());
    Some(info)
}

#[cfg(test)]
mod tests;
