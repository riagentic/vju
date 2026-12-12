//! Tracker modules: each format's own header, read for its title,
//! channels, patterns and the names of its instruments and samples.
//!
//! A module's sample names are its liner notes — greetings, credits, a
//! message a line at a time — so they are told in order, as written. No
//! header here says how long the song plays: that comes from the copy
//! ffmpeg (libopenmpt) makes of it.

use crate::probe::{Info, be, cut, latin, le, part, read_at};
use crate::schema::Body;
use crate::sig::Hit;
use std::fs::File;

/// The formats of this module ffmpeg is asked to convert, and whether
/// each is sound only: `(id, audio)`. Each is one libopenmpt plays.
pub const CONVERT: &[(&str, bool)] = &[
    ("xm", true),
    ("s3m", true),
    ("it", true),
    ("mptm", true),
    ("mtm", true),
    ("669", true),
    ("med", true),
    ("stm", true),
    ("ult", true),
    ("okt", true),
    ("amf", true),
    ("dsm", true),
    ("far", true),
    ("psm", true),
    ("umx", true),
    ("ptm", true),
    ("gdm", true),
    ("dbm", true),
    ("dmf", true),
    ("mdl", true),
    ("mt2", true),
];

/// The most one read past the head takes.
const FAR: u64 = 1 << 16;
/// The most name lines one module tells before it only counts the rest.
const LINES: usize = 128;

/// By signature, when no core signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    let at = |at: usize, sig: &[u8]| head.get(at..at + sig.len()) == Some(sig);
    // A short signature also opens words: a module is never plain text.
    let binary = || !crate::detect::is_text(head);
    Some(if at(0, b"tpm.") {
        ("mptm", "OpenMPT module header")
    } else if at(0, b"MAS_UTrack_V00") {
        ("ult", "UltraTracker header")
    } else if at(0, b"OKTASONG") {
        ("okt", "Oktalyzer header")
    } else if at(0, b"ASYLUM Music Format V1.0") {
        ("amf", "ASYLUM module header")
    } else if at(0, b"FAR\xfe") {
        ("far", "Farandole header")
    } else if at(0, b"PSM\xfe") || at(0, b"PSM ") && at(8, b"FILE") {
        ("psm", "Protracker Studio header")
    } else if at(0, b"GDM\xfe") && at(71, b"GMFS") {
        ("gdm", "General Digital Music header")
    } else if at(0, b"DBM0") {
        ("dbm", "DigiBooster Pro header")
    } else if at(0, b"DDMF") {
        ("dmf", "X-Tracker header")
    } else if at(0, b"DMDL") {
        ("mdl", "DigiTrakker header")
    } else if at(0, b"MT20") {
        ("mt2", "MadTracker header")
    } else if at(44, b"PTMF") {
        ("ptm", "PolyTracker header")
    } else if head.starts_with(b"MMD") && matches!(head.get(3), Some(b'0'..=b'3')) && be(head, 8, 4)? != 0 {
        ("med", "OctaMED header")
    } else if matches!(head.get(20..28), Some(b"!Scream!" | b"BMOD2STM" | b"WUZAMOD!" | b"SWavePro"))
        && matches!(head.get(28), Some(0x1a | 2))
        && head.get(29) == Some(&2)
    {
        ("stm", "Scream Tracker 2 header")
    } else if at(0, b"MTM\x10") && binary() {
        ("mtm", "MultiTracker header")
    } else if at(0, b"AMF") && matches!(head.get(3), Some(8..=14)) && binary() && head.len() > 41 {
        ("amf", "DSMI module header")
    } else if is_669(head) {
        ("669", "Composer 669 header")
    } else if at(0, b"\xc1\x83\x2a\x9e") && umx_names(head).iter().any(|n| n == "Music") {
        ("umx", "Unreal package holding music")
    } else if mod_channels(head.get(1080..1084)?).is_some() && mod_sane(head) {
        ("tracker", "tracker module header")
    } else {
        return None;
    })
}

/// A closer look at what the core named `id`: the core calls every
/// module `tracker`, and a RIFF file `wav`.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "tracker" if head.starts_with(b"Extended Module: ") => Some(("xm", "FastTracker header")),
        "tracker" if head.starts_with(b"IMPM") => Some(("it", "Impulse Tracker header")),
        "tracker" if head.get(44..48) == Some(b"SCRM") => Some(("s3m", "Scream Tracker 3 header")),
        "wav" if head.get(8..12) == Some(b"DSMF") => Some(("dsm", "DSIK module header")),
        _ => None,
    }
}

/// What the header of a module says: `None` when `id` is no module.
pub fn probe(f: &mut File, id: &str, head: &[u8], _size: u64) -> Option<Info> {
    let m = parse(&mut Src { f, head, base: 0 }, id)?;
    let mut info = Info { acodec: m.kind.into(), video: Some(false), ..Info::default() };
    info.tag("title", &m.title);
    info.tag("artist", &m.artist);
    info.tag("tracker", &m.tracker);
    // A module's channels are its voices, not the sound's: a tag, so
    // two of them are never called stereo.
    for (k, n) in [
        ("channels", m.channels),
        ("orders", m.orders),
        ("patterns", m.patterns),
        ("instruments", m.instruments.len() as u32),
        ("samples", (m.samples.len() as u32).max(m.sample_count)),
        ("speed", m.speed),
    ] {
        if n > 0 {
            info.tags.push((k, n.to_string()));
        }
    }
    if m.tempo > 0 {
        info.tags.push(("tempo", format!("{} BPM", m.tempo)));
    }
    info.tag("message", m.message.replace('\r', "\n"));
    // The names, in the file's order: they read as one text.
    let names = (m.instruments.iter().enumerate().map(|(i, n)| ("instrument", i, n)))
        .chain(m.samples.iter().enumerate().map(|(i, s)| ("sample", i, &s.name)))
        .filter(|(.., n)| !n.is_empty());
    for (kind, i, name) in names.clone().take(LINES) {
        info.lines.push((format!("{kind} {:02}", i + 1), name.clone()));
    }
    let more = names.count().saturating_sub(LINES);
    if more > 0 {
        info.lines.push(("more names".into(), format!("{more} not shown")));
    }
    Some(info)
}

/// A module's instruments and samples as a table, for when it cannot
/// be played.
pub fn detail(f: &mut File, id: &str, head: &[u8]) -> Option<Body> {
    let m = parse(&mut Src { f, head, base: 0 }, id)?;
    let mut rows: Vec<Vec<String>> = (m.instruments.iter().enumerate())
        .filter(|(_, n)| !n.is_empty())
        .map(|(i, n)| vec![format!("instrument {}", i + 1), n.clone(), String::new(), String::new(), String::new()])
        .collect();
    for (i, s) in m.samples.iter().enumerate().filter(|(_, s)| !s.name.is_empty() || s.len > 0) {
        rows.push(vec![
            format!("sample {}", i + 1),
            s.name.clone(),
            if s.len > 0 { s.len.to_string() } else { String::new() },
            s.vol.map(|v| v.to_string()).unwrap_or_default(),
            s.lp.map(|(a, b)| format!("{a}–{b}")).unwrap_or_default(),
        ]);
    }
    let total = rows.len();
    let columns = ["#", "name", "length", "volume", "loop"].map(String::from).to_vec();
    (total > 0).then_some(Body::Table { columns, rows, total, mono: false })
}

/// A module's bytes: its head in hand, the rest by seeking. `base` is
/// where the module starts (one inside an Unreal package starts late).
struct Src<'a> {
    f: &'a mut File,
    head: &'a [u8],
    base: u64,
}

impl Src<'_> {
    /// Up to `n` bytes at `at`: what is really there, never more than
    /// [`FAR`] past the head.
    fn get(&mut self, at: u64, n: u64) -> Vec<u8> {
        let Some(at) = at.checked_add(self.base) else { return Vec::new() };
        match cut(self.head, at, n) {
            Some(b) => b.to_vec(),
            None => read_at(self.f, at, n.min(FAR)),
        }
    }
}

/// One sample: its name, its length (as the format counts it), its
/// volume and its loop's ends, each when the format says.
#[derive(Default)]
struct Sample {
    name: String,
    len: u64,
    vol: Option<u64>,
    lp: Option<(u64, u64)>,
}

/// What a module's header says; a zero or an empty is "not said".
#[derive(Default)]
struct Module {
    /// The format's own name, told where a codec would be.
    kind: &'static str,
    title: String,
    artist: String,
    tracker: String,
    message: String,
    channels: u32,
    orders: u32,
    patterns: u32,
    speed: u32,
    tempo: u32,
    /// Instrument names, for the formats that keep them apart from samples.
    instruments: Vec<String>,
    samples: Vec<Sample>,
    /// How many samples, when the header counts them and names none.
    sample_count: u32,
}

fn parse(s: &mut Src, id: &str) -> Option<Module> {
    match id {
        "tracker" => protracker(s),
        "xm" => xm(s),
        "s3m" => s3m(s),
        "it" | "mptm" => it(s),
        "mtm" => mtm(s),
        "669" => c669(s),
        "med" => med(s),
        "stm" => stm(s),
        "ult" => ult(s),
        "okt" => okt(s),
        "amf" => amf(s),
        "dsm" => dsm(s),
        "far" => far(s),
        "psm" => psm(s),
        "umx" => umx(s),
        "ptm" => ptm(s),
        "gdm" => gdm(s),
        "dbm" => dbm(s),
        "dmf" => dmf(s),
        "mdl" => mdl(s),
        "mt2" => mt2(s),
        _ => None,
    }
}

/// A little-endian number, 0 when the bytes are not there.
fn l(b: &[u8], at: u64, n: u64) -> u64 {
    le(b, at, n).unwrap_or(0)
}

/// A big-endian number, 0 when the bytes are not there.
fn b(b: &[u8], at: u64, n: u64) -> u64 {
    be(b, at, n).unwrap_or(0)
}

/// The text of a fixed field.
fn txt(b: &[u8], at: u64, n: u64) -> String {
    latin(part(b, at, n))
}

/// A message kept as fixed lines of `width` bytes: its lines, joined.
fn lines(b: &[u8], width: usize) -> String {
    let lines: Vec<String> = b.chunks(width.max(1)).map(latin).collect();
    lines.join("\n").trim().to_string()
}

/// A loop's ends, when it is one: `on`, and an end past its start.
fn lp(start: u64, end: u64, on: bool) -> Option<(u64, u64)> {
    (on && end > start).then_some((start, end))
}

/// How many entries of an order list come before its end marker.
fn orders(list: &[u8], end: u8) -> u32 {
    list.iter().take_while(|&&o| o < end).count() as u32
}

// ── ProTracker and its kin ──────────────────────────────────────────────

/// The channel count a MOD's tag at 1080 names.
fn mod_channels(tag: &[u8]) -> Option<u32> {
    let digit = |c: u8| c.is_ascii_digit().then(|| u32::from(c - b'0'));
    match tag {
        b"M.K." | b"M!K!" | b"M&K!" | b"FLT4" | b"N.T." => Some(4),
        b"FLT8" | b"CD81" | b"OKTA" | b"OCTA" => Some(8),
        [n, b'C', b'H', b'N'] | [b'T', b'D', b'Z', n] => digit(*n).filter(|n| *n > 0),
        [a, b, b'C', b'H' | b'N'] => Some(digit(*a)? * 10 + digit(*b)?).filter(|n| (10..=32).contains(n)),
        _ => None,
    }
}

/// Whether a MOD's 31 sample headers and its length are ones a tracker
/// writes: a volume to 64, a finetune to 15, a length to 128.
fn mod_sane(head: &[u8]) -> bool {
    (0..31)
        .all(|i| matches!(head.get(20 + 30 * i + 24..20 + 30 * i + 26), Some([fine, vol]) if *fine <= 15 && *vol <= 64))
        && matches!(head.get(950), Some(1..=128))
}

/// MOD: the title, 31 samples, the order list and the tag that names
/// its channels.
fn protracker(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 1084);
    let channels = mod_channels(cut(&h, 1080, 4)?)?;
    let tracker = match cut(&h, 1080, 4)? {
        b"M.K." | b"M!K!" | b"M&K!" => "ProTracker",
        b"FLT4" | b"FLT8" => "StarTrekker",
        b"CD81" | b"OKTA" | b"OCTA" => "Oktalyzer (Atari)",
        b"N.T." => "NoiseTracker",
        [b'T', b'D', b'Z', _] => "TakeTracker",
        _ => "FastTracker (MOD)",
    };
    let samples = (0..31)
        .map(|i| {
            let e = part(&h, 20 + 30 * i, 30);
            let (start, len) = (b(e, 26, 2) * 2, b(e, 28, 2) * 2);
            Sample {
                name: txt(e, 0, 22),
                len: b(e, 22, 2) * 2,
                vol: Some(b(e, 25, 1)),
                lp: lp(start, start + len, len > 2),
            }
        })
        .collect();
    Some(Module {
        kind: "ProTracker",
        title: txt(&h, 0, 20),
        tracker: tracker.into(),
        channels,
        orders: b(&h, 950, 1) as u32,
        patterns: part(&h, 952, 128).iter().max().map_or(0, |m| u32::from(*m) + 1),
        samples,
        ..Module::default()
    })
}

/// XM: the header, then the patterns and instruments walked by seeking
/// (each instrument's sample data follows its headers).
fn xm(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 80);
    if !h.starts_with(b"Extended Module: ") || h.len() < 80 {
        return None;
    }
    let mut m = Module {
        kind: "FastTracker 2",
        title: txt(&h, 17, 20),
        tracker: format!("{} (XM {}.{:02})", txt(&h, 38, 20), l(&h, 59, 1), l(&h, 58, 1)).trim().to_string(),
        orders: l(&h, 64, 2) as u32,
        channels: l(&h, 68, 2) as u32,
        patterns: l(&h, 70, 2) as u32,
        speed: l(&h, 76, 2) as u32,
        tempo: l(&h, 78, 2) as u32,
        ..Module::default()
    };
    let mut at = 60 + l(&h, 60, 4);
    for _ in 0..m.patterns.min(256) {
        let p = s.get(at, 9);
        let (Some(n), Some(packed)) = (le(&p, 0, 4), le(&p, 7, 2)) else { return Some(m) };
        at = at.saturating_add(n + packed);
    }
    for _ in 0..l(&h, 72, 2).min(256) {
        let i = s.get(at, 33);
        let (Some(size), Some(n)) = (le(&i, 0, 4).filter(|n| *n >= 29), le(&i, 27, 2).filter(|n| *n <= 128)) else {
            break;
        };
        m.instruments.push(txt(&i, 4, 22));
        at = at.saturating_add(size);
        let each = l(&i, 29, 4).min(FAR);
        let mut data = 0u64;
        for k in 0..n {
            let e = s.get(at + k * each, 40);
            let (len, start, on) = (l(&e, 0, 4), l(&e, 4, 4), l(&e, 14, 1) & 3 != 0);
            data = data.saturating_add(len);
            m.samples.push(Sample {
                name: txt(&e, 18, 22),
                len,
                vol: Some(l(&e, 12, 1)),
                lp: lp(start, start + l(&e, 8, 4), on),
            });
        }
        at = at.saturating_add(n * each).saturating_add(data);
    }
    Some(m)
}

/// Who wrote an S3M or an IT: the "created with" word's top nibble.
fn made_with(cwt: u64, own: &str) -> String {
    let who = match cwt >> 12 {
        0 | 1 if own == "Scream Tracker" => own,
        0 => own,
        1 => "Schism Tracker",
        2 => "Imago Orpheus",
        3 => "Impulse Tracker",
        4 => "Schism Tracker",
        5 => "OpenMPT",
        6 => "BeRoTracker",
        7 => "CreamTracker",
        _ => return format!("tracker {cwt:04x}"),
    };
    format!("{who} {:x}.{:02x}", cwt >> 8 & 15, cwt & 0xff)
}

/// S3M: the header, the channel settings, and each instrument found by
/// its parapointer.
fn s3m(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 96);
    if cut(&h, 44, 4)? != b"SCRM" {
        return None;
    }
    let (ord, ins) = (l(&h, 32, 2), l(&h, 34, 2).min(256));
    let mut m = Module {
        kind: "Scream Tracker 3",
        title: txt(&h, 0, 28),
        tracker: made_with(l(&h, 40, 2), "Scream Tracker"),
        channels: part(&h, 64, 32).iter().filter(|c| **c & 0x80 == 0).count() as u32,
        orders: s.get(96, ord).iter().filter(|o| **o < 254).count() as u32,
        patterns: l(&h, 36, 2) as u32,
        speed: l(&h, 49, 1) as u32,
        tempo: l(&h, 50, 1) as u32,
        ..Module::default()
    };
    let ptrs = s.get(96 + ord, 2 * ins);
    for i in 0..ins {
        let e = s.get(l(&ptrs, 2 * i, 2) * 16, 80);
        m.samples.push(Sample {
            name: txt(&e, 48, 28),
            len: if l(&e, 0, 1) == 1 { l(&e, 16, 4) } else { 0 },
            vol: (l(&e, 0, 1) == 1).then(|| l(&e, 28, 1)),
            lp: lp(l(&e, 20, 4), l(&e, 24, 4), l(&e, 31, 1) & 1 != 0),
        });
    }
    Some(m)
}

/// IT and MPTM: the header, the instruments and samples by their
/// offsets, and the channels its patterns really use.
fn it(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 192);
    let mptm = h.starts_with(b"tpm.");
    if !(mptm || h.starts_with(b"IMPM")) || h.len() < 192 {
        return None;
    }
    let (ord, ins, smp, pat) = (l(&h, 32, 2), l(&h, 34, 2).min(256), l(&h, 36, 2).min(512), l(&h, 38, 2).min(256));
    let mut m = Module {
        kind: if mptm { "OpenMPT" } else { "Impulse Tracker" },
        title: txt(&h, 4, 26),
        tracker: made_with(l(&h, 40, 2), "Impulse Tracker"),
        orders: s.get(192, ord).iter().filter(|o| **o < 254).count() as u32,
        patterns: pat as u32,
        speed: l(&h, 50, 1) as u32,
        tempo: l(&h, 51, 1) as u32,
        ..Module::default()
    };
    if l(&h, 46, 2) & 1 != 0 {
        m.message = latin(&s.get(l(&h, 56, 4), l(&h, 54, 2)));
    }
    let table = s.get(192 + ord, 4 * (ins + smp + pat));
    for i in 0..ins {
        let e = s.get(l(&table, 4 * i, 4), 64);
        m.instruments.push(if e.starts_with(b"IMPI") { txt(&e, 32, 26) } else { String::new() });
    }
    for i in ins..ins + smp {
        let e = s.get(l(&table, 4 * i, 4), 80);
        let (flags, real) = (l(&e, 18, 1), e.starts_with(b"IMPS"));
        m.samples.push(Sample {
            name: if real { txt(&e, 20, 26) } else { String::new() },
            len: if real && flags & 1 != 0 { l(&e, 48, 4) } else { 0 },
            vol: (real && flags & 1 != 0).then(|| l(&e, 19, 1)),
            lp: lp(l(&e, 52, 4), l(&e, 56, 4), real && flags & 0x10 != 0),
        });
    }
    // The header's 64 channel slots say nothing of use: the patterns do.
    let mut top = None;
    for i in ins + smp..ins + smp + pat {
        let at = l(&table, 4 * i, 4);
        if at == 0 {
            continue;
        }
        let n = l(&s.get(at, 2), 0, 2);
        top = top.max(it_top_channel(&s.get(at + 8, n)));
    }
    m.channels = top.map_or(0, |c| u32::from(c) + 1);
    Some(m)
}

/// The highest channel one packed IT pattern writes to.
fn it_top_channel(data: &[u8]) -> Option<u8> {
    let (mut top, mut masks, mut i) = (None, [0u8; 64], 0);
    while let Some(&var) = data.get(i) {
        i += 1;
        if var == 0 {
            continue;
        }
        let ch = (var - 1) & 63;
        top = top.max(Some(ch));
        if var & 0x80 != 0 {
            masks[ch as usize] = *data.get(i)?;
            i += 1;
        }
        let mask = masks[ch as usize];
        i += [1, 2, 4].iter().filter(|bit| mask & **bit != 0).count() + if mask & 8 != 0 { 2 } else { 0 };
    }
    top
}

// ── The PC trackers of the early nineties ───────────────────────────────

/// MTM: MultiTracker's header and its 37-byte samples.
fn mtm(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 66);
    if !h.starts_with(b"MTM") || h.len() < 66 {
        return None;
    }
    let samples = (0..l(&h, 30, 1))
        .map(|i| {
            let e = s.get(66 + 37 * i, 37);
            let (start, end) = (l(&e, 26, 4), l(&e, 30, 4));
            Sample { name: txt(&e, 0, 22), len: l(&e, 22, 4), vol: Some(l(&e, 35, 1)), lp: lp(start, end, end > 2) }
        })
        .collect();
    Some(Module {
        kind: "MultiTracker",
        title: txt(&h, 4, 20),
        tracker: format!("MultiTracker {}.{}", l(&h, 3, 1) >> 4, l(&h, 3, 1) & 15),
        channels: l(&h, 33, 1) as u32,
        orders: l(&h, 27, 1) as u32 + 1,
        patterns: l(&h, 26, 1) as u32 + 1,
        samples,
        ..Module::default()
    })
}

/// Whether `head` is a 669: two letters, then counts and lists only a
/// 669 keeps in range (64 samples, 128 patterns, a tempo to 15, a break
/// to 63 for every order played).
fn is_669(head: &[u8]) -> bool {
    let Some(h) = head.get(..497) else { return false };
    (h.starts_with(b"if") || h.starts_with(b"JN"))
        && h[110] <= 64
        && (1..=128).contains(&h[111])
        && h[112] < 128
        && h[113] < 128
        && (0..128).all(|i| match h[113 + i] {
            o if o < 128 => o < h[111] && h[241 + i] <= 15 && h[369 + i] < 64,
            o => o >= 0xfe,
        })
}

/// 669: the three-line message, the lists and the 25-byte samples.
fn c669(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 497);
    if h.len() < 497 {
        return None;
    }
    let samples = (0..l(&h, 110, 1).min(64))
        .map(|i| {
            let e = s.get(497 + 25 * i, 25);
            let len = l(&e, 13, 4);
            Sample { name: txt(&e, 0, 13), len, vol: None, lp: lp(l(&e, 17, 4), l(&e, 21, 4), l(&e, 21, 4) <= len) }
        })
        .collect();
    Some(Module {
        kind: "Composer 669",
        tracker: if h.starts_with(b"JN") { "UNIS 669 Composer" } else { "Composer 669" }.into(),
        message: lines(part(&h, 2, 108), 36),
        channels: 8,
        orders: orders(part(&h, 113, 128), 128),
        patterns: l(&h, 111, 1) as u32,
        samples,
        ..Module::default()
    })
}

/// STM: Scream Tracker 2's header, 31 samples and its order list.
fn stm(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 48);
    if h.len() < 48 {
        return None;
    }
    let samples = (0..31)
        .map(|i| {
            let e = s.get(48 + 32 * i, 32);
            let (start, end) = (l(&e, 18, 2), l(&e, 20, 2));
            Sample {
                name: txt(&e, 0, 12),
                len: l(&e, 16, 2),
                vol: Some(l(&e, 22, 1)),
                lp: lp(start, end, end != 0xffff),
            }
        })
        .collect();
    Some(Module {
        kind: "Scream Tracker 2",
        title: txt(&h, 0, 20),
        tracker: format!("{} {}.{:02}", txt(&h, 20, 8), l(&h, 30, 1), l(&h, 31, 1)),
        channels: 4,
        orders: orders(&s.get(1040, 128), 99),
        patterns: l(&h, 33, 1) as u32,
        samples,
        ..Module::default()
    })
}

/// ULT: UltraTracker's title, its text lines, its samples (two bytes
/// longer from 1.6), then the order list and the counts after them.
fn ult(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 48);
    let ver = h.get(14)?.checked_sub(b'0').filter(|v| (1..=4).contains(v))?;
    let text = u64::from(*h.get(47)?) * 32;
    let at = 48 + text;
    let (n, each) = (l(&s.get(at, 1), 0, 1), if ver >= 4 { 66 } else { 64 });
    let samples = (0..n)
        .map(|i| {
            let e = s.get(at + 1 + each * i, each);
            let flags = l(&e, 61, 1);
            Sample {
                name: txt(&e, 0, 32),
                len: l(&e, 56, 4).saturating_sub(l(&e, 52, 4)),
                vol: Some(l(&e, 60, 1)),
                lp: lp(l(&e, 44, 4), l(&e, 48, 4), flags & 8 != 0),
            }
        })
        .collect();
    let t = s.get(at + 1 + each * n, 258);
    Some(Module {
        kind: "UltraTracker",
        title: txt(&h, 15, 32),
        tracker: format!("UltraTracker {}", ["1.0", "1.4", "1.5", "1.6"][ver as usize - 1]),
        message: lines(&s.get(48, text), 32),
        channels: t.get(256).map_or(0, |c| u32::from(*c) + 1),
        orders: orders(part(&t, 0, 256), 0xff),
        patterns: t.get(257).map_or(0, |c| u32::from(*c) + 1),
        samples,
        ..Module::default()
    })
}

/// A file of tagged chunks walked by seeking: each chunk's tag, its
/// size and where its body starts. `big` is the size's byte order,
/// `tag` the tag's width; at most `most` chunks.
fn chunks(s: &mut Src, mut at: u64, tag: u64, big: bool, most: usize) -> Vec<(Vec<u8>, u64, u64)> {
    let mut out = Vec::new();
    for _ in 0..most {
        let c = s.get(at, tag + 4);
        let Some(n) = (if big { be(&c, tag, 4) } else { le(&c, tag, 4) }) else { break };
        out.push((c[..tag as usize].to_vec(), n, at + tag + 4));
        at = at.saturating_add(tag + 4 + n);
    }
    out
}

/// OKT: Oktalyzer's chunks — the channel modes, 36 samples, the speed
/// and the counts.
fn okt(s: &mut Src) -> Option<Module> {
    if s.get(0, 8) != b"OKTASONG" {
        return None;
    }
    let mut m = Module { kind: "Oktalyzer", tracker: "Oktalyzer".into(), ..Module::default() };
    for (tag, n, at) in chunks(s, 8, 4, true, 16) {
        let body = s.get(at, n.min(36 * 32));
        match &tag[..] {
            // A channel pair that is split plays two voices where one was.
            b"CMOD" => m.channels = 4 + body.chunks(2).take(4).filter(|c| c != &[0, 0]).count() as u32,
            b"SAMP" => {
                m.samples = body
                    .chunks(32)
                    .map(|e| {
                        let (start, len) = (b(e, 24, 2) * 2, b(e, 26, 2) * 2);
                        Sample {
                            name: txt(e, 0, 20),
                            len: b(e, 20, 4),
                            vol: Some(b(e, 29, 1)),
                            lp: lp(start, start + len, len > 2),
                        }
                    })
                    .collect()
            }
            b"SPEE" => m.speed = b(&body, 0, 2) as u32,
            b"SLEN" => m.patterns = b(&body, 0, 2) as u32,
            b"PLEN" => m.orders = b(&body, 0, 2) as u32,
            b"PBOD" => break,
            _ => {}
        }
    }
    Some(m)
}

/// AMF: ASYLUM's fixed header and 64 samples, or DSMI's header, whose
/// samples follow the order table (each order one track per channel).
fn amf(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 75);
    if h.starts_with(b"ASYLUM Music Format V1.0") {
        let samples = (0..l(&h, 34, 1).min(64))
            .map(|i| {
                let e = s.get(294 + 37 * i, 37);
                let (start, len) = (l(&e, 29, 4), l(&e, 33, 4));
                Sample {
                    name: txt(&e, 0, 22),
                    len: l(&e, 25, 4),
                    vol: Some(l(&e, 23, 1)),
                    lp: lp(start, start + len, len > 2),
                }
            })
            .collect();
        return Some(Module {
            kind: "ASYLUM",
            tracker: "ASYLUM Music Format 1.0".into(),
            channels: 8,
            orders: l(&h, 36, 1) as u32,
            patterns: l(&h, 35, 1) as u32,
            speed: l(&h, 32, 1) as u32,
            tempo: l(&h, 33, 1) as u32,
            samples,
            ..Module::default()
        });
    }
    let ver = *h.get(3).filter(|_| h.starts_with(b"AMF"))?;
    let (n, ords) = (l(&h, 36, 1), l(&h, 37, 1));
    // Version 9 adds the channel count, then a map or a panning table;
    // 13 a tempo and a speed.
    let (channels, mut at) = match ver {
        ..9 => (4, 40),
        9..=12 => (l(&h, 40, 1), 41 + 16),
        _ => (l(&h, 40, 1), 41 + 32),
    };
    let mut m = Module {
        kind: "DSMI",
        title: txt(&h, 4, 32),
        tracker: format!("DSMI Advanced Module Format {ver}"),
        channels: channels as u32,
        orders: ords as u32,
        sample_count: n as u32,
        ..Module::default()
    };
    if ver >= 13 {
        (m.tempo, m.speed) = (l(&h, at, 1) as u32, l(&h, at + 1, 1) as u32);
        at += 2;
    }
    at += ords * (channels * 2 + if ver >= 14 { 2 } else { 0 });
    // A sample: its kind, two names, then its numbers (a short length
    // before version 10). One that is no sample ends the reading.
    let each = if ver >= 10 { 65 } else { 59 };
    for i in 0..n {
        let e = s.get(at + each * i, each);
        if e.len() < each as usize || e[0] > 1 {
            m.samples.clear();
            break;
        }
        let (len, rest) = if ver >= 10 { (l(&e, 50, 4), 54) } else { (l(&e, 50, 2), 52) };
        m.samples.push(Sample {
            name: txt(&e, 1, 32),
            len,
            vol: Some(l(&e, rest + 2, 1)),
            lp: (ver >= 10).then(|| lp(l(&e, 57, 4), l(&e, 61, 4), true)).flatten(),
        });
    }
    Some(m)
}

/// DSM: DSIK's RIFF chunks — `SONG` (the header), one `INST` a sample.
fn dsm(s: &mut Src) -> Option<Module> {
    if cut(&s.get(0, 12), 8, 4)? != b"DSMF" {
        return None;
    }
    let mut m = Module { kind: "DSIK", tracker: "Digital Sound Interface Kit".into(), ..Module::default() };
    for (tag, _, at) in chunks(s, 12, 4, false, 1024) {
        let e = s.get(at, 64);
        match &tag[..] {
            b"SONG" => {
                m.title = txt(&e, 0, 28);
                (m.orders, m.patterns, m.channels) = (l(&e, 36, 2) as u32, l(&e, 40, 2) as u32, l(&e, 42, 2) as u32);
                (m.speed, m.tempo) = (l(&e, 46, 1) as u32, l(&e, 47, 1) as u32);
            }
            b"INST" => m.samples.push(Sample {
                name: txt(&e, 36, 28),
                len: l(&e, 16, 4),
                vol: Some(l(&e, 15, 1)),
                lp: lp(l(&e, 20, 4), l(&e, 24, 4), l(&e, 13, 2) & 1 != 0),
            }),
            _ => {}
        }
    }
    Some(m)
}

/// FAR: Farandole's header and message, the pattern sizes, then the
/// samples the map after the patterns marks, each before its data.
fn far(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 98);
    if !h.starts_with(b"FAR\xfe") || h.len() < 98 {
        return None;
    }
    let text = l(&h, 96, 2);
    let t = s.get(98 + text, 771);
    let sizes: Vec<u64> = (0..256).map(|i| l(&t, 259 + 2 * i, 2)).collect();
    let mut m = Module {
        kind: "Farandole",
        title: txt(&h, 4, 40),
        tracker: format!("Farandole Composer {}.{}", l(&h, 49, 1) >> 4, l(&h, 49, 1) & 15),
        message: lines(&s.get(98, text), 132),
        channels: 16,
        orders: l(&t, 257, 1) as u32,
        patterns: sizes.iter().filter(|n| **n > 0).count() as u32,
        tempo: 0,
        speed: l(&h, 75, 1) as u32,
        ..Module::default()
    };
    let mut at = l(&h, 47, 2) + sizes.iter().sum::<u64>();
    let map = s.get(at, 8);
    at += 8;
    for i in 0..64 {
        if l(&map, i / 8, 1) >> (i % 8) & 1 == 0 {
            m.samples.push(Sample::default());
            continue;
        }
        let e = s.get(at, 48);
        if e.len() < 48 {
            break;
        }
        let len = l(&e, 32, 4);
        m.samples.push(Sample {
            name: txt(&e, 0, 32),
            len,
            vol: Some(l(&e, 37, 1)),
            lp: lp(l(&e, 38, 4), l(&e, 42, 4), l(&e, 47, 1) & 8 != 0),
        });
        at = at.saturating_add(48 + len);
    }
    while m.samples.last().is_some_and(|s| s.name.is_empty() && s.len == 0) {
        m.samples.pop();
    }
    Some(m)
}

/// PSM: Epic's chunked format (`TITL`, `SONG`, a `DSMP` a sample, a
/// `PBOD` a pattern), or the older PSM16 with its fixed header.
fn psm(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 106);
    if h.starts_with(b"PSM\xfe") {
        let at = l(&h, 94, 4);
        let samples = (0..l(&h, 76, 2).min(256))
            .map(|i| {
                let e = s.get(at + 64 * i, 64);
                Sample {
                    name: txt(&e, 13, 24),
                    len: l(&e, 48, 4),
                    vol: Some(l(&e, 61, 1)),
                    lp: lp(l(&e, 52, 4), l(&e, 56, 4), l(&e, 47, 1) & 0x80 != 0),
                }
            })
            .collect();
        return Some(Module {
            kind: "Protracker Studio",
            title: txt(&h, 4, 59),
            tracker: "Protracker Studio 16".into(),
            channels: l(&h, 78, 2) as u32,
            orders: l(&h, 70, 2) as u32,
            patterns: l(&h, 74, 2) as u32,
            speed: l(&h, 67, 1) as u32,
            tempo: l(&h, 68, 1) as u32,
            samples,
            ..Module::default()
        });
    }
    if !h.starts_with(b"PSM ") {
        return None;
    }
    let mut m = Module { kind: "Protracker Studio", tracker: "Epic MegaGames MASI".into(), ..Module::default() };
    for (tag, n, at) in chunks(s, 12, 4, false, 4096) {
        match &tag[..] {
            b"TITL" => m.title = latin(&s.get(at, n.min(256))),
            b"SONG" => m.channels = l(&s.get(at, 11), 10, 1) as u32,
            b"PBOD" => m.patterns += 1,
            b"DSMP" => {
                let e = s.get(at, 96);
                m.samples.push(Sample {
                    name: txt(&e, 13, 33),
                    len: l(&e, 54, 4),
                    vol: Some(l(&e, 69, 1)),
                    lp: lp(l(&e, 58, 4), l(&e, 62, 4), l(&e, 0, 1) & 0x80 != 0),
                });
            }
            _ => {}
        }
    }
    Some(m)
}

/// The first names of an Unreal package's name table (a string, then
/// its flags; from version 64 the string says its length first).
fn umx_names(head: &[u8]) -> Vec<String> {
    let (ver, count, mut at) = (l(head, 4, 2), l(head, 12, 4).min(64), l(head, 16, 4));
    let mut out = Vec::new();
    for _ in 0..count {
        if ver >= 64 {
            at += 1;
        }
        let name = latin(part(head, at, 64));
        let Some(end) = part(head, at, 65).iter().position(|c| *c == 0) else { break };
        at += end as u64 + 5;
        out.push(name);
    }
    out
}

/// UMX: an Unreal package's version and the module it wraps, found by
/// that module's own signature and read as itself.
fn umx(s: &mut Src) -> Option<Module> {
    let head = s.head;
    if !head.starts_with(b"\xc1\x83\x2a\x9e") {
        return None;
    }
    let find = |sig: &[u8], back: usize| head.windows(sig.len()).position(|w| w == sig)?.checked_sub(back);
    let inner = [
        ("it", find(b"IMPM", 0)),
        ("xm", find(b"Extended Module: ", 0)),
        ("s3m", find(b"SCRM", 44)),
        ("tracker", find(b"M.K.", 1080)),
    ];
    let wrapped = inner
        .into_iter()
        .filter_map(|(id, at)| Some((at?, id)))
        .min()
        .and_then(|(at, id)| parse(&mut Src { f: &mut *s.f, head, base: at as u64 }, id));
    let package = format!("Unreal package {}", l(head, 4, 2));
    let mut m = wrapped.unwrap_or_default();
    m.tracker = if m.kind.is_empty() { package } else { format!("{package}, holding {} ({})", m.kind, m.tracker) };
    m.kind = "Unreal music";
    if m.title.is_empty() {
        m.title = umx_names(head).into_iter().find(|n| n != "Music" && n != "None").unwrap_or_default();
    }
    Some(m)
}

/// PTM: PolyTracker's header and its 80-byte samples.
fn ptm(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 96);
    if cut(&h, 44, 4)? != b"PTMF" {
        return None;
    }
    let samples = (0..l(&h, 34, 2).min(255))
        .map(|i| {
            let e = s.get(608 + 80 * i, 80);
            let flags = l(&e, 0, 1);
            Sample {
                name: txt(&e, 48, 28),
                len: l(&e, 22, 4),
                vol: Some(l(&e, 13, 1)),
                lp: lp(l(&e, 26, 4), l(&e, 30, 4), flags & 4 != 0),
            }
        })
        .collect();
    Some(Module {
        kind: "PolyTracker",
        title: txt(&h, 0, 28),
        tracker: format!("PolyTracker {}.{:02x}", l(&h, 30, 1), l(&h, 29, 1)),
        channels: l(&h, 38, 2) as u32,
        orders: l(&h, 32, 2) as u32,
        patterns: l(&h, 36, 2) as u32,
        samples,
        ..Module::default()
    })
}

/// GDM: General Digital Music's header (2GDM's copy of another
/// tracker's module) and its 62-byte samples.
fn gdm(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 137);
    if !h.starts_with(b"GDM\xfe") || h.len() < 137 {
        return None;
    }
    let at = l(&h, 128, 4);
    let samples = (0..=l(&h, 136, 1))
        .map(|i| {
            let e = s.get(at + 62 * i, 62);
            Sample {
                name: txt(&e, 0, 32),
                len: l(&e, 45, 4),
                vol: Some(l(&e, 60, 1)).filter(|v| *v <= 64),
                lp: lp(l(&e, 49, 4), l(&e, 53, 4), l(&e, 57, 1) & 1 != 0),
            }
        })
        .collect();
    let from = ["", "MOD", "MTM", "S3M", "669", "FAR", "ULT", "STM", "MED", "PSM"];
    let from = from.get(l(&h, 116, 2) as usize).filter(|f| !f.is_empty());
    Some(Module {
        kind: "General Digital Music",
        title: txt(&h, 4, 32),
        artist: txt(&h, 36, 32),
        tracker: format!("2GDM {}.{:02}", l(&h, 79, 1), l(&h, 80, 1))
            + &from.map(|f| format!(", from {f}")).unwrap_or_default(),
        channels: part(&h, 81, 32).iter().filter(|p| **p != 0xff).count() as u32,
        orders: l(&h, 122, 1) as u32 + 1,
        patterns: l(&h, 127, 1) as u32 + 1,
        speed: l(&h, 114, 1) as u32,
        tempo: l(&h, 115, 1) as u32,
        samples,
        ..Module::default()
    })
}

/// DBM: DigiBooster Pro's chunks — `NAME`, `INFO` (the counts), `SONG`
/// (the first song's orders), `INST` (50 bytes an instrument).
fn dbm(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 8);
    if !h.starts_with(b"DBM0") {
        return None;
    }
    let tracker = format!("DigiBooster Pro {:x}.{:02x}", b(&h, 4, 1), b(&h, 5, 1));
    let mut m = Module { kind: "DigiBooster Pro", tracker, ..Module::default() };
    for (tag, n, at) in chunks(s, 8, 4, true, 64) {
        let body = s.get(at, n.min(256 * 50));
        match &tag[..] {
            b"NAME" => m.title = latin(part(&body, 0, 44)),
            b"INFO" => {
                (m.sample_count, m.patterns, m.channels) =
                    (b(&body, 2, 2) as u32, b(&body, 6, 2) as u32, b(&body, 8, 2) as u32)
            }
            b"SONG" => m.orders = b(&body, 44, 2) as u32,
            b"INST" => {
                m.samples = body
                    .as_chunks::<50>()
                    .0
                    .iter()
                    .map(|e| {
                        let e = &e[..];
                        let (start, len) = (b(e, 38, 4), b(e, 42, 4));
                        Sample {
                            name: txt(e, 0, 30),
                            len: 0,
                            vol: Some(b(e, 32, 2)),
                            lp: lp(start, start + len, b(e, 48, 2) & 3 != 0),
                        }
                    })
                    .collect()
            }
            _ => {}
        }
    }
    Some(m)
}

/// DMF: X-Tracker's header (title, composer, date) and its chunks'
/// counts: the orders, the patterns and tracks, the samples.
fn dmf(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 66);
    if !h.starts_with(b"DDMF") || h.len() < 66 {
        return None;
    }
    let mut m = Module {
        kind: "X-Tracker",
        title: txt(&h, 13, 30),
        artist: txt(&h, 43, 20),
        tracker: format!("{} (DMF {})", txt(&h, 5, 8), l(&h, 4, 1)),
        ..Module::default()
    };
    for (tag, n, at) in chunks(s, 66, 4, false, 16) {
        match &tag[..] {
            b"CMSG" => m.message = lines(&s.get(at + 1, n.saturating_sub(1)), 40),
            b"SEQU" => m.orders = (n.saturating_sub(4) / 2) as u32,
            b"PATT" => (m.patterns, m.channels) = (l(&s.get(at, 3), 0, 2) as u32, l(&s.get(at, 3), 2, 1) as u32),
            b"SMPI" => m.sample_count = l(&s.get(at, 1), 0, 1) as u32,
            _ => {}
        }
    }
    Some(m)
}

/// MDL: DigiTrakker's chunks — `IN` (title, composer, speed, channel
/// setup), `PA` (patterns), `II` (instruments), `IS` (samples).
fn mdl(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 5);
    if !h.starts_with(b"DMDL") || h.len() < 5 {
        return None;
    }
    let ver = h[4];
    let tracker = format!("DigiTrakker (MDL {}.{})", ver >> 4, ver & 15);
    let mut m = Module { kind: "DigiTrakker", tracker, ..Module::default() };
    for (tag, n, at) in chunks(s, 5, 2, false, 32) {
        let body = s.get(at, n);
        match &tag[..] {
            b"IN" => {
                (m.title, m.artist) = (txt(&body, 0, 32), txt(&body, 32, 20));
                (m.orders, m.speed, m.tempo) = (l(&body, 52, 2) as u32, l(&body, 57, 1) as u32, l(&body, 58, 1) as u32);
                m.channels = part(&body, 59, 32).iter().rposition(|c| c & 0x80 == 0).map_or(0, |i| i as u32 + 1);
            }
            b"PA" => m.patterns = l(&body, 0, 1) as u32,
            b"II" => {
                let mut p = 1;
                for _ in 0..l(&body, 0, 1) {
                    let Some(e) = cut(&body, p, 34) else { break };
                    m.instruments.push(txt(e, 2, 32));
                    p += 34 + 14 * u64::from(e[1]);
                }
            }
            b"IS" => {
                // A rate of four bytes from version 1.0, two before it.
                let rate = if ver >= 0x10 { 4 } else { 2 };
                for e in part(&body, 1, u64::MAX).chunks_exact(55 + rate as usize).take(l(&body, 0, 1) as usize) {
                    let (len, start) = (l(e, 41 + rate, 4), l(e, 45 + rate, 4));
                    let end = start + l(e, 49 + rate, 4);
                    m.samples.push(Sample { name: txt(e, 1, 32), len, vol: None, lp: lp(start, end, true) });
                }
            }
            _ => {}
        }
    }
    Some(m)
}

/// MT2: MadTracker 2's header — its names and its counts.
fn mt2(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 126);
    if !h.starts_with(b"MT20") || h.len() < 126 {
        return None;
    }
    Some(Module {
        kind: "MadTracker 2",
        title: txt(&h, 42, 64),
        tracker: format!("{} (MT2 {}.{:02x})", txt(&h, 10, 32), l(&h, 9, 1), l(&h, 8, 1)),
        channels: l(&h, 112, 2) as u32,
        orders: l(&h, 106, 2) as u32,
        patterns: l(&h, 110, 2) as u32,
        speed: l(&h, 116, 1) as u32,
        instruments: Vec::new(),
        sample_count: l(&h, 124, 2) as u32,
        ..Module::default()
    })
}

/// MED and OctaMED: the song structure the header points at (63 sample
/// slots, the counts, the tempo), the first block's track count, and
/// the names and the annotation the expansion block points at.
fn med(s: &mut Src) -> Option<Module> {
    let h = s.get(0, 52);
    let ver = h.get(3).filter(|_| h.starts_with(b"MMD"))?.checked_sub(b'0')?;
    let song = s.get(b(&h, 8, 4), 788);
    if song.len() < 788 {
        return None;
    }
    let first = b(&s.get(b(&h, 16, 4), 4), 0, 4);
    let block = s.get(first, 4);
    let exp = s.get(b(&h, 32, 4), 52);
    let (info, named, each) = (b(&exp, 20, 4), b(&exp, 24, 2), b(&exp, 26, 2));
    let lens = match b(&h, 24, 4) {
        0 => Vec::new(),
        at => s.get(at, 4 * 63),
    };
    let samples = (0..b(&song, 787, 1).min(63))
        .map(|i| {
            let e = part(&song, 8 * i, 8);
            let (start, len) = (b(e, 0, 2) * 2, b(e, 2, 2) * 2);
            let at = b(&lens, 4 * i, 4);
            Sample {
                name: if i < named { latin(&s.get(info + i * each, each.min(40))) } else { String::new() },
                len: if at > 0 { b(&s.get(at, 4), 0, 4) } else { 0 },
                vol: Some(b(e, 6, 1)),
                lp: lp(start, start + len, len > 2),
            }
        })
        .collect();
    Some(Module {
        kind: "OctaMED",
        title: latin(&s.get(b(&exp, 44, 4), b(&exp, 48, 4).min(256))),
        tracker: format!("OctaMED (MMD{ver})"),
        message: latin(&s.get(b(&exp, 12, 4), b(&exp, 16, 4))),
        channels: if ver == 0 { b(&block, 0, 1) } else { b(&block, 0, 2) } as u32,
        // The old song keeps one order list; a newer one keeps sections.
        orders: if ver < 2 { b(&song, 506, 2) as u32 } else { 0 },
        patterns: b(&song, 504, 2) as u32,
        speed: b(&song, 769, 1) as u32,
        tempo: if b(&song, 768, 1) & 0x20 != 0 { b(&song, 764, 2) as u32 } else { 0 },
        samples,
        ..Module::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detected(bytes: &[u8], name: &str) -> &'static str {
        crate::detect::detect_name(bytes, name).format.id
    }

    /// What `probe` says of `bytes` read as `id`.
    fn probed(bytes: &[u8], id: &str) -> Info {
        let p = crate::scratch::file("m.bin", bytes);
        let head = crate::detect::read_head(&p, 1 << 20).unwrap();
        probe(&mut File::open(&*p).unwrap(), id, &head, bytes.len() as u64).unwrap()
    }

    fn table(bytes: &[u8], id: &str) -> Vec<Vec<String>> {
        let p = crate::scratch::file("m.bin", bytes);
        match detail(&mut File::open(&*p).unwrap(), id, bytes) {
            Some(Body::Table { rows, .. }) => rows,
            other => panic!("{other:?}"),
        }
    }

    fn tag<'a>(info: &'a Info, k: &str) -> &'a str {
        info.tags.iter().find(|t| t.0 == k).map_or("", |t| t.1.as_str())
    }

    fn chans(info: &Info) -> u32 {
        tag(info, "channels").parse().unwrap_or(0)
    }

    fn line<'a>(info: &'a Info, k: &str) -> &'a str {
        info.lines.iter().find(|t| t.0 == k).map_or("", |t| t.1.as_str())
    }

    /// `bytes` written into `b` at `at`, the buffer grown to hold them.
    fn put(b: &mut Vec<u8>, at: usize, bytes: &[u8]) {
        if b.len() < at + bytes.len() {
            b.resize(at + bytes.len(), 0);
        }
        b[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn le16(n: u16) -> [u8; 2] {
        n.to_le_bytes()
    }

    fn le32(n: u32) -> [u8; 4] {
        n.to_le_bytes()
    }

    /// A MOD with two named samples, three orders and the tag `tag`.
    fn a_mod(tag: &[u8]) -> Vec<u8> {
        let mut m = vec![0; 1084];
        put(&mut m, 0, b"cold fusion");
        put(&mut m, 20, b"greets to all");
        put(&mut m, 42, &[0, 100, 0, 64, 0, 10, 0, 20]);
        put(&mut m, 50, b"  -- from me --");
        put(&mut m, 950, &[3, 127, 0, 1, 1]);
        put(&mut m, 1080, tag);
        m
    }

    #[test]
    fn a_mod_tells_its_title_channels_and_sample_names() {
        let m = a_mod(b"M.K.");
        assert_eq!(detected(&m, "a.mod"), "tracker");
        let info = probed(&m, "tracker");
        assert_eq!((info.acodec.as_str(), chans(&info), info.ms), ("ProTracker", 4, 0));
        assert_eq!((tag(&info, "title"), tag(&info, "orders"), tag(&info, "patterns")), ("cold fusion", "3", "2"));
        assert_eq!((line(&info, "sample 01"), line(&info, "sample 02")), ("greets to all", "-- from me --"));
        let rows = table(&m, "tracker");
        assert_eq!(rows[0], ["sample 1", "greets to all", "200", "64", "20–60"]);
        // A tag the core does not know still names a module, with its channels.
        let m = a_mod(b"12CH");
        assert_eq!(detected(&m, "a.bin"), "tracker");
        assert_eq!(chans(&probed(&m, "tracker")), 12);
        // A tag over sample headers no tracker writes is no module.
        let mut junk = a_mod(b"6CHN");
        junk[45] = 200;
        assert_eq!(detected(&junk, "a.bin"), "bin");
    }

    #[test]
    fn an_xm_walks_its_instruments_past_their_sample_data() {
        let mut m = b"Extended Module: ".to_vec();
        put(&mut m, 17, b"night ride");
        put(&mut m, 37, b"\x1aFastTracker v2.00   \x04\x01");
        put(&mut m, 60, &le32(276));
        // 1 order, restart 0, 6 channels, 1 pattern, 2 instruments, flags, speed 6, 125 BPM.
        for (i, n) in [1u16, 0, 6, 1, 2, 1, 6, 125].into_iter().enumerate() {
            put(&mut m, 64 + 2 * i, &le16(n));
        }
        m.resize(336, 0);
        // One pattern: a 9-byte header and 5 bytes of packed data.
        m.extend_from_slice(&[9, 0, 0, 0, 0, 64, 0, 5, 0, 1, 2, 3, 4, 5]);
        // An instrument with one sample of 4 bytes, then an empty one.
        let mut ins = vec![0; 263];
        put(&mut ins, 0, &le32(263));
        put(&mut ins, 4, b"lead");
        put(&mut ins, 27, &[1, 0, 40, 0, 0, 0]);
        let mut smp = vec![0; 40];
        put(&mut smp, 0, &le32(4));
        put(&mut smp, 12, &[48]);
        put(&mut smp, 18, b"saw wave");
        m.extend_from_slice(&[ins, smp, vec![9; 4]].concat());
        let mut empty = vec![0; 29];
        put(&mut empty, 0, &le32(29));
        put(&mut empty, 4, b"(c) 1996");
        m.extend_from_slice(&empty);
        assert_eq!(detected(&m, "a.xm"), "xm");
        let info = probed(&m, "xm");
        assert_eq!((info.acodec.as_str(), chans(&info)), ("FastTracker 2", 6));
        assert_eq!((tag(&info, "title"), tag(&info, "tempo"), tag(&info, "speed")), ("night ride", "125 BPM", "6"));
        assert_eq!(tag(&info, "tracker"), "FastTracker v2.00 (XM 1.04)");
        assert_eq!((tag(&info, "instruments"), tag(&info, "samples")), ("2", "1"));
        assert_eq!((line(&info, "instrument 01"), line(&info, "instrument 02")), ("lead", "(c) 1996"));
        assert_eq!(line(&info, "sample 01"), "saw wave");
    }

    #[test]
    fn an_s3m_finds_its_instruments_by_their_pointers() {
        let mut m = vec![0; 96];
        put(&mut m, 0, b"second reality");
        put(&mut m, 28, &[0x1a, 16]);
        put(&mut m, 32, &[2, 0, 1, 0, 1, 0, 0, 0, 0x20, 0x13, 2, 0]);
        put(&mut m, 44, b"SCRM");
        put(&mut m, 49, &[6, 125]);
        put(&mut m, 64, &[0, 8, 1, 9]);
        put(&mut m, 68, &[255; 28]);
        m.extend_from_slice(&[0, 255, 7, 0]); // two orders, then the instrument's parapointer: 7 × 16
        m.resize(112, 0);
        let mut ins = vec![0; 80];
        put(&mut ins, 0, &[1]);
        put(&mut ins, 16, &le32(5000));
        put(&mut ins, 28, &[40]);
        put(&mut ins, 48, b"bass drum");
        put(&mut ins, 76, b"SCRS");
        m.extend_from_slice(&ins);
        assert_eq!(detected(&m, "a.s3m"), "s3m");
        let info = probed(&m, "s3m");
        assert_eq!((info.acodec.as_str(), chans(&info)), ("Scream Tracker 3", 4));
        assert_eq!((tag(&info, "title"), tag(&info, "tracker")), ("second reality", "Scream Tracker 3.20"));
        assert_eq!((tag(&info, "orders"), line(&info, "sample 01")), ("1", "bass drum"));
        assert_eq!(table(&m, "s3m")[0], ["sample 1", "bass drum", "5000", "40", ""]);
    }

    /// An IT (or, under `magic`, an MPTM) with a message, one instrument,
    /// one sample and one pattern that writes to channel 3.
    fn an_it(magic: &[u8]) -> Vec<u8> {
        let mut m = magic.to_vec();
        put(&mut m, 4, b"spring");
        // 1 order, 1 instrument, 1 sample, 1 pattern, made with IT 2.14.
        put(&mut m, 32, &[1, 0, 1, 0, 1, 0, 1, 0, 0x14, 0x02, 0x14, 0x02, 0, 0, 1, 0, 128, 48, 6, 125]);
        put(&mut m, 54, &le16(5));
        put(&mut m, 56, &le32(500));
        m.resize(192, 0);
        m.push(0);
        for at in [210u32, 300, 400] {
            m.extend_from_slice(&le32(at));
        }
        put(&mut m, 210, b"IMPI");
        put(&mut m, 242, b"piano");
        put(&mut m, 300, b"IMPS");
        put(&mut m, 318, &[1, 64]);
        put(&mut m, 320, b"c5 grand");
        put(&mut m, 348, &le32(999));
        // A pattern of 3 bytes: channel 3 (variable 0x83), mask 1, a note.
        put(&mut m, 400, &[3, 0, 1, 0, 0, 0, 0, 0, 0x83, 1, 60]);
        put(&mut m, 500, b"hello");
        m
    }

    #[test]
    fn an_it_tells_its_message_names_and_the_channels_it_uses() {
        let m = an_it(b"IMPM");
        assert_eq!(detected(&m, "a.it"), "it");
        let info = probed(&m, "it");
        assert_eq!((info.acodec.as_str(), chans(&info)), ("Impulse Tracker", 3));
        assert_eq!(
            (tag(&info, "title"), tag(&info, "tracker"), tag(&info, "message")),
            ("spring", "Impulse Tracker 2.14", "hello")
        );
        assert_eq!((line(&info, "instrument 01"), line(&info, "sample 01")), ("piano", "c5 grand"));
        let m = an_it(b"tpm.");
        assert_eq!(detected(&m, "a.bin"), "mptm");
        assert_eq!(probed(&m, "mptm").acodec, "OpenMPT");
    }

    #[test]
    fn the_early_pc_trackers_each_read_their_own_header() {
        // MTM: one sample, 8 channels.
        let mut m = b"MTM\x10ice river".to_vec();
        put(&mut m, 24, &[1, 0, 0, 2, 0, 0, 1, 0, 64, 8]);
        m.resize(66, 0);
        let mut smp = vec![0; 37];
        put(&mut smp, 0, b"choir");
        put(&mut smp, 22, &le32(321));
        put(&mut smp, 35, &[50]);
        m.extend_from_slice(&smp);
        m.push(0xff);
        assert_eq!(detected(&m, "a.mtm"), "mtm");
        let info = probed(&m, "mtm");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "orders")), (8, "ice river", "3"));
        assert_eq!((tag(&info, "tracker"), line(&info, "sample 01")), ("MultiTracker 1.0", "choir"));

        // 669: a message, one sample, two orders.
        let mut m = b"if".to_vec();
        put(&mut m, 2, b"composed in 1993");
        put(&mut m, 38, b"for the party");
        put(&mut m, 110, &[1, 2, 0, 0, 1]);
        put(&mut m, 115, &[0xff; 126]);
        put(&mut m, 241, &[4; 128]);
        put(&mut m, 369, &[63; 128]);
        m.resize(497, 0);
        let mut smp = b"kick.smp\0\0\0\0\0".to_vec();
        smp.extend_from_slice(&[le32(700), le32(0), le32(0xfffff)].concat());
        m.extend_from_slice(&smp);
        assert_eq!(detected(&m, "a.669"), "669");
        let info = probed(&m, "669");
        assert_eq!((chans(&info), tag(&info, "orders"), tag(&info, "patterns")), (8, "2", "2"));
        assert_eq!((tag(&info, "message"), line(&info, "sample 01")), ("composed in 1993\nfor the party", "kick.smp"));
        // Words that begin `if` are no module.
        let text = format!("if x:\n{}", "    pass  # nothing here\n".repeat(40));
        assert_ne!(detected(text.as_bytes(), "a.py"), "669");

        // STM: a title, the tracker's name, one sample.
        let mut m = b"future crew".to_vec();
        put(&mut m, 20, b"!Scream!\x1a\x02\x02\x15\x60\x03");
        put(&mut m, 48, b"snare.raw");
        put(&mut m, 64, &[0x10, 0x27, 0, 0, 0xff, 0xff, 33]);
        put(&mut m, 1040, &[0, 1, 2, 99]);
        m.resize(1168, 99);
        assert_eq!(detected(&m, "a.stm"), "stm");
        let info = probed(&m, "stm");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "tracker")), (4, "future crew", "!Scream! 2.21"));
        assert_eq!((tag(&info, "orders"), tag(&info, "patterns"), line(&info, "sample 01")), ("3", "3", "snare.raw"));
        assert_eq!(table(&m, "stm")[0], ["sample 1", "snare.raw", "10000", "33", ""]);

        // ULT 1.6: one line of text, one 66-byte sample, then the lists.
        let mut m = b"MAS_UTrack_V004".to_vec();
        put(&mut m, 15, b"ultra song");
        put(&mut m, 47, &[1]);
        put(&mut m, 48, b"greetings fly out");
        m.resize(80, b' ');
        m.push(1);
        let mut smp = vec![0; 66];
        put(&mut smp, 0, b"strings");
        put(&mut smp, 52, &[le32(100), le32(900)].concat());
        put(&mut smp, 60, &[200]);
        m.extend_from_slice(&smp);
        let mut lists = vec![0xff; 256];
        lists[..2].copy_from_slice(&[0, 1]);
        m.extend_from_slice(&[lists, vec![15, 4]].concat());
        assert_eq!(detected(&m, "a.ult"), "ult");
        let info = probed(&m, "ult");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "tracker")), (16, "ultra song", "UltraTracker 1.6"));
        assert_eq!(
            (tag(&info, "orders"), tag(&info, "patterns"), tag(&info, "message")),
            ("2", "5", "greetings fly out")
        );
        assert_eq!(table(&m, "ult")[0], ["sample 1", "strings", "800", "200", ""]);
    }

    /// A chunk: its tag, its size (big-endian or little), its body.
    fn chunk(tag: &[u8], body: &[u8], big: bool) -> Vec<u8> {
        let n = body.len() as u32;
        [tag, &if big { n.to_be_bytes() } else { n.to_le_bytes() }, body].concat()
    }

    #[test]
    fn the_chunked_formats_are_walked_chunk_by_chunk() {
        // OKT: two split channel pairs, one sample, speed 6.
        let mut smp = vec![0; 32];
        put(&mut smp, 0, b"amiga bass");
        put(&mut smp, 20, &4000u32.to_be_bytes());
        put(&mut smp, 29, &[64]);
        let m = [
            b"OKTASONG".to_vec(),
            chunk(b"CMOD", &[0, 1, 0, 0, 0, 1, 0, 0], true),
            chunk(b"SAMP", &smp, true),
            chunk(b"SPEE", &[0, 6], true),
            chunk(b"SLEN", &[0, 9], true),
            chunk(b"PLEN", &[0, 12], true),
            chunk(b"PBOD", &[0; 4], true),
        ]
        .concat();
        assert_eq!(detected(&m, "a.okt"), "okt");
        let info = probed(&m, "okt");
        assert_eq!((chans(&info), tag(&info, "speed"), tag(&info, "patterns")), (6, "6", "9"));
        assert_eq!((tag(&info, "orders"), line(&info, "sample 01")), ("12", "amiga bass"));

        // DSM: a RIFF the core calls WAV until its form says DSMF.
        let mut song = vec![0; 64];
        put(&mut song, 0, b"dsik tune");
        put(&mut song, 36, &[5, 0, 1, 0, 4, 0, 8, 0, 64, 64, 6, 125]);
        let mut inst = vec![0; 64];
        put(&mut inst, 15, &[60]);
        put(&mut inst, 16, &le32(1234));
        put(&mut inst, 36, b"hi-hat");
        let m = [b"RIFF\0\0\0\0DSMF".to_vec(), chunk(b"SONG", &song, false), chunk(b"INST", &inst, false)].concat();
        assert_eq!(detected(&m, "a.dsm"), "dsm");
        let info = probed(&m, "dsm");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "tempo")), (8, "dsik tune", "125 BPM"));
        assert_eq!((tag(&info, "orders"), tag(&info, "patterns"), line(&info, "sample 01")), ("5", "4", "hi-hat"));

        // PSM: a title, a song of 6 channels, a pattern, a sample.
        let mut smp = vec![0; 96];
        put(&mut smp, 13, b"jazz guitar");
        put(&mut smp, 54, &le32(77));
        let mut song = vec![0; 11];
        song[10] = 6;
        let m = [
            b"PSM \0\0\0\0FILE".to_vec(),
            chunk(b"TITL", b"jill of the jungle", false),
            chunk(b"SONG", &song, false),
            chunk(b"PBOD", &[0; 8], false),
            chunk(b"DSMP", &smp, false),
        ]
        .concat();
        assert_eq!(detected(&m, "a.psm"), "psm");
        let info = probed(&m, "psm");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "patterns")), (6, "jill of the jungle", "1"));
        assert_eq!(line(&info, "sample 01"), "jazz guitar");

        // DBM: its name, its counts, one instrument.
        let mut inst = vec![0; 50];
        put(&mut inst, 0, b"pad");
        put(&mut inst, 32, &[0, 64]);
        let mut song = vec![0; 46];
        song[45] = 7;
        let m = [
            b"DBM0\x02\x21\0\0".to_vec(),
            chunk(b"NAME", b"deep", true),
            chunk(b"INFO", &[0, 1, 0, 1, 0, 1, 0, 3, 0, 10], true),
            chunk(b"SONG", &song, true),
            chunk(b"INST", &inst, true),
        ]
        .concat();
        assert_eq!(detected(&m, "a.dbm"), "dbm");
        let info = probed(&m, "dbm");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "tracker")), (10, "deep", "DigiBooster Pro 2.21"));
        assert_eq!((tag(&info, "orders"), tag(&info, "patterns"), line(&info, "sample 01")), ("7", "3", "pad"));

        // MDL: the info chunk, the patterns, one instrument, one sample.
        let mut inf = vec![0x80; 91];
        put(&mut inf, 0, &[0; 59]);
        put(&mut inf, 0, b"digi dream");
        put(&mut inf, 32, b"a composer");
        put(&mut inf, 52, &[3, 0, 0, 0, 64, 6, 125, 0, 0, 0, 0]);
        let mut ins = vec![1, 1, 0];
        put(&mut ins, 3, b"flute");
        ins.resize(49, 0);
        let mut smp = vec![1, 1];
        put(&mut smp, 2, b"flute c4");
        put(&mut smp, 46, &le32(640));
        smp.resize(60, 0);
        let m = [
            b"DMDL\x11".to_vec(),
            chunk(b"IN", &inf, false),
            chunk(b"PA", &[2], false),
            chunk(b"II", &ins, false),
            chunk(b"IS", &smp, false),
        ]
        .concat();
        assert_eq!(detected(&m, "a.mdl"), "mdl");
        let info = probed(&m, "mdl");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "artist")), (4, "digi dream", "a composer"));
        assert_eq!((tag(&info, "tracker"), tag(&info, "patterns")), ("DigiTrakker (MDL 1.1)", "2"));
        assert_eq!((line(&info, "instrument 01"), line(&info, "sample 01")), ("flute", "flute c4"));
        assert_eq!(table(&m, "mdl")[1], ["sample 1", "flute c4", "640", "", ""]);

        // DMF: the header, then the pattern and sample counts.
        let mut m = b"DDMF\x08XTRACKER".to_vec();
        put(&mut m, 13, b"x marks");
        put(&mut m, 43, b"somebody");
        m.resize(66, 0);
        m.extend_from_slice(
            &[chunk(b"SEQU", &[0; 10], false), chunk(b"PATT", &[2, 0, 6], false), chunk(b"SMPI", &[9], false)].concat(),
        );
        assert_eq!(detected(&m, "a.dmf"), "dmf");
        let info = probed(&m, "dmf");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "artist")), (6, "x marks", "somebody"));
        assert_eq!((tag(&info, "orders"), tag(&info, "patterns"), tag(&info, "samples")), ("3", "2", "9"));
    }

    #[test]
    fn the_fixed_header_formats_read_their_fields() {
        // AMF (DSMI 14): a title, 4 channels, one order, one sample.
        let mut m = b"AMF\x0e".to_vec();
        put(&mut m, 4, b"amf song");
        put(&mut m, 36, &[1, 1, 4, 0, 4]);
        m.resize(73, 0);
        m.extend_from_slice(&[125, 6]);
        m.extend_from_slice(&[0; 10]); // one order: a length, a track for each channel
        let mut smp = vec![1];
        put(&mut smp, 1, b"organ");
        put(&mut smp, 50, &le32(2222));
        put(&mut smp, 56, &[64]);
        smp.resize(65, 0);
        m.extend_from_slice(&smp);
        assert_eq!(detected(&m, "a.amf"), "amf");
        let info = probed(&m, "amf");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "tempo")), (4, "amf song", "125 BPM"));
        assert_eq!((tag(&info, "samples"), line(&info, "sample 01")), ("1", "organ"));
        assert_eq!(table(&m, "amf")[0], ["sample 1", "organ", "2222", "64", ""]);
        // ASYLUM: no title, 8 channels, its 37-byte samples.
        let mut m = b"ASYLUM Music Format V1.0\0".to_vec();
        put(&mut m, 32, &[6, 125, 1, 3, 2]);
        put(&mut m, 294, b"crusader lead");
        put(&mut m, 317, &[40]);
        put(&mut m, 319, &le32(555));
        m.resize(331, 0);
        assert_eq!(detected(&m, "a.amf"), "amf");
        let info = probed(&m, "amf");
        assert_eq!((info.acodec.as_str(), chans(&info), tag(&info, "patterns")), ("ASYLUM", 8, "3"));
        assert_eq!(line(&info, "sample 01"), "crusader lead");

        // FAR: a message, one pattern, the sample its map marks.
        let mut m = b"FAR\xfe".to_vec();
        put(&mut m, 4, b"far away");
        put(&mut m, 44, &[13, 10, 26]);
        put(&mut m, 47, &le16(98 + 4 + 771));
        put(&mut m, 49, &[0x10]);
        put(&mut m, 75, &[4]);
        put(&mut m, 96, &le16(4));
        put(&mut m, 98, b"hi!!");
        let mut lists = vec![0; 771];
        put(&mut lists, 256, &[1, 2, 0]);
        put(&mut lists, 259, &le16(6));
        m.extend_from_slice(&lists);
        m.extend_from_slice(&[0; 6]);
        m.extend_from_slice(&[2, 0, 0, 0, 0, 0, 0, 0]);
        let mut smp = vec![0; 48];
        put(&mut smp, 0, b"far bell");
        put(&mut smp, 32, &le32(2));
        put(&mut smp, 37, &[15]);
        m.extend_from_slice(&[smp, vec![1, 2]].concat());
        assert_eq!(detected(&m, "a.far"), "far");
        let info = probed(&m, "far");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "message")), (16, "far away", "hi!!"));
        assert_eq!((tag(&info, "orders"), tag(&info, "patterns"), line(&info, "sample 02")), ("2", "1", "far bell"));

        // PSM16: the old fixed header and a sample table it points at.
        let mut m = b"PSM\xfe".to_vec();
        put(&mut m, 4, b"silverball");
        put(&mut m, 63, &[0x1a, 0, 0x10, 0, 6, 125, 64]);
        put(&mut m, 70, &[le16(9), le16(9), le16(4), le16(1), le16(8), le16(8)].concat());
        put(&mut m, 94, &le32(150));
        put(&mut m, 146, b"PSAH");
        put(&mut m, 163, b"pinball flip");
        put(&mut m, 198, &le32(88));
        m.resize(214, 0);
        assert_eq!(detected(&m, "a.psm"), "psm");
        let info = probed(&m, "psm");
        assert_eq!(
            (chans(&info), tag(&info, "title"), tag(&info, "tracker")),
            (8, "silverball", "Protracker Studio 16")
        );
        assert_eq!((tag(&info, "patterns"), line(&info, "sample 01")), ("4", "pinball flip"));

        // PTM: PolyTracker 2.03.
        let mut m = b"poly song".to_vec();
        put(&mut m, 28, &[0x1a, 3, 2, 0]);
        put(&mut m, 32, &[le16(4), le16(1), le16(2), le16(6)].concat());
        put(&mut m, 44, b"PTMF");
        put(&mut m, 608 + 13, &[55]);
        put(&mut m, 608 + 22, &le32(4096));
        put(&mut m, 608 + 48, b"poly kick");
        m.resize(688, 0);
        assert_eq!(detected(&m, "a.ptm"), "ptm");
        let info = probed(&m, "ptm");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "tracker")), (6, "poly song", "PolyTracker 2.03"));
        assert_eq!(table(&m, "ptm")[0], ["sample 1", "poly kick", "4096", "55", ""]);

        // GDM: a module 2GDM made from an S3M.
        let mut m = b"GDM\xfe".to_vec();
        put(&mut m, 4, b"gdm title");
        put(&mut m, 36, b"gdm author");
        put(&mut m, 68, b"\r\n\x1aGMFS\x01\0\0\0\x01\x15");
        put(&mut m, 81, &[0xff; 32]);
        put(&mut m, 81, &[0, 15, 8]);
        put(&mut m, 114, &[6, 125, 3, 0]);
        put(&mut m, 122, &[4]);
        put(&mut m, 127, &[2]);
        put(&mut m, 128, &le32(140));
        put(&mut m, 136, &[0]);
        put(&mut m, 140, b"gdm sample");
        put(&mut m, 185, &le32(31));
        put(&mut m, 200, &[64, 8]);
        assert_eq!(detected(&m, "a.gdm"), "gdm");
        let info = probed(&m, "gdm");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "artist")), (3, "gdm title", "gdm author"));
        assert_eq!((tag(&info, "tracker"), tag(&info, "orders")), ("2GDM 1.21, from S3M", "5"));
        assert_eq!(line(&info, "sample 01"), "gdm sample");

        // MT2: names and counts.
        let mut m = b"MT20\0\0\0\0\x63\x02".to_vec();
        put(&mut m, 10, b"MadTracker 2.0");
        put(&mut m, 42, b"mad world");
        put(&mut m, 106, &[le16(7), le16(0), le16(5), le16(12)].concat());
        put(&mut m, 116, &[6, 4]);
        put(&mut m, 122, &[le16(3), le16(9)].concat());
        assert_eq!(detected(&m, "a.mt2"), "mt2");
        let info = probed(&m, "mt2");
        assert_eq!((chans(&info), tag(&info, "title"), tag(&info, "samples")), (12, "mad world", "9"));
        assert_eq!(tag(&info, "tracker"), "MadTracker 2.0 (MT2 2.63)");
    }

    #[test]
    fn a_med_follows_its_pointers_to_the_song_the_block_and_the_names() {
        let mut m = b"MMD1".to_vec();
        put(&mut m, 8, &52u32.to_be_bytes()); // the song
        put(&mut m, 16, &840u32.to_be_bytes()); // the block array
        put(&mut m, 32, &860u32.to_be_bytes()); // the expansion
        // The song: one sample slot (volume 64), 3 blocks, 5 orders, 125 BPM.
        put(&mut m, 52 + 6, &[64]);
        put(&mut m, 52 + 504, &[0, 3, 0, 5]);
        put(&mut m, 52 + 764, &[0, 125, 0, 0, 0x20, 6]);
        put(&mut m, 52 + 787, &[1]);
        put(&mut m, 840, &848u32.to_be_bytes());
        put(&mut m, 848, &[0, 8, 0, 63]);
        // The expansion: one 40-byte name at 920, the song's name at 960.
        put(&mut m, 860 + 20, &[0, 0, 3, 152, 0, 1, 0, 40]);
        put(&mut m, 860 + 44, &[0, 0, 3, 192, 0, 0, 0, 9]);
        put(&mut m, 920, b"amiga organ");
        put(&mut m, 960, b"med song\0");
        assert_eq!(detected(&m, "a.med"), "med");
        let info = probed(&m, "med");
        assert_eq!((info.acodec.as_str(), chans(&info)), ("OctaMED", 8));
        assert_eq!(
            (tag(&info, "title"), tag(&info, "tracker"), tag(&info, "tempo")),
            ("med song", "OctaMED (MMD1)", "125 BPM")
        );
        assert_eq!((tag(&info, "orders"), tag(&info, "patterns"), line(&info, "sample 01")), ("5", "3", "amiga organ"));
    }

    #[test]
    fn an_unreal_package_of_music_shows_the_module_it_wraps() {
        // Version 61: names are plain strings, each with four bytes of flags.
        let mut m = b"\xc1\x83\x2a\x9e\x3d\0\0\0\0\0\0\0\x02\0\0\0\x24\0\0\0".to_vec();
        put(&mut m, 36, b"Music\0\0\0\0\0Wargate\0\0\0\0\0");
        let at = m.len();
        m.extend_from_slice(&an_it(b"IMPM"));
        assert_eq!(detected(&m, "a.umx"), "umx");
        let info = probed(&m, "umx");
        assert_eq!((info.acodec.as_str(), chans(&info), tag(&info, "title")), ("Unreal music", 3, "spring"));
        assert_eq!(tag(&info, "tracker"), "Unreal package 61, holding Impulse Tracker (Impulse Tracker 2.14)");
        assert_eq!(line(&info, "sample 01"), "c5 grand");
        // A package with no music is not this module's.
        let mut other = m[..at].to_vec();
        put(&mut other, 36, b"Sound");
        assert_ne!(detected(&other, "a.bin"), "umx");
    }

    #[test]
    fn many_names_are_told_to_a_cap_and_then_counted() {
        let mut m = b"IMPM".to_vec();
        put(&mut m, 36, &le16(200));
        m.resize(192, 0);
        for i in 0..200u32 {
            m.extend_from_slice(&le32(1000 + 80 * i));
        }
        m.resize(1000, 0);
        for i in 0..200 {
            let mut smp = b"IMPS".to_vec();
            put(&mut smp, 20, format!("line {i}").as_bytes());
            smp.resize(80, 0);
            m.extend_from_slice(&smp);
        }
        let info = probed(&m, "it");
        assert_eq!(info.lines.len(), LINES + 1);
        assert_eq!(info.lines.last().unwrap(), &("more names".to_string(), "72 not shown".to_string()));
    }

    /// Every parser, over cut, empty and lying files: none panics, and
    /// none reads forever.
    #[test]
    fn hostile_modules_never_panic() {
        let ids: Vec<&str> = CONVERT.iter().map(|c| c.0).chain(["tracker"]).collect();
        let mut files: Vec<Vec<u8>> =
            vec![Vec::new(), vec![0xff; 4096], a_mod(b"M.K."), an_it(b"IMPM"), an_it(b"tpm.")];
        for sig in [
            &b"Extended Module: "[..],
            b"MTM\x10",
            b"if",
            b"MMD3",
            b"MAS_UTrack_V004",
            b"OKTASONG",
            b"AMF\x0e",
            b"AMF\x08",
            b"ASYLUM Music Format V1.0\0",
            b"RIFF\xff\xff\xff\xffDSMF",
            b"FAR\xfe",
            b"PSM \xff\xff\xff\xffFILE",
            b"PSM\xfe",
            b"\xc1\x83\x2a\x9e",
            b"GDM\xfe",
            b"DBM0",
            b"DDMF",
            b"DMDL\x11",
            b"MT20",
        ] {
            // The signature alone, then over bytes that claim the largest of everything.
            files.push(sig.to_vec());
            let mut lying = vec![0xff; 2048];
            lying[..sig.len()].copy_from_slice(sig);
            files.push(lying);
        }
        for bytes in &files {
            _ = magic(bytes);
            let p = crate::scratch::file("m.bin", bytes);
            for cut in [bytes.len(), bytes.len() / 2, 97, 5] {
                let head = &bytes[..cut.min(bytes.len())];
                for id in &ids {
                    _ = probe(&mut File::open(&*p).unwrap(), id, head, bytes.len() as u64);
                    _ = detail(&mut File::open(&*p).unwrap(), id, head);
                }
            }
        }
    }
}
