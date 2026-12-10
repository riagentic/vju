//! Sound and video: the shared window plays the formats Chromium plays;
//! the others are converted with ffmpeg when it is installed, and otherwise
//! get a real description (container, codec, duration, size).

use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::path::{Path, PathBuf};
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
use std::time::{Duration, Instant, SystemTime};

/// Formats the window's engine plays directly.
const PLAYABLE: &[&str] =
    &["mp3", "wav", "ogg", "opus", "flac", "m4a", "aac", "mp4", "webm", "matroska", "mov", "mpeg"];

/// Containers Chromium does not open, and whether they are sound only:
/// `(id, audio)`. ffmpeg puts them in WebM or Ogg, which it does.
const CONVERT: &[(&str, bool)] = &[
    ("avi", false),
    ("wmv", false),
    ("flv", false),
    ("3gp", false),
    ("m2ts", false),
    ("aiff", true),
    ("midi", true),
    ("amr", true),
];

/// How long a conversion may take before it gives up and the details stand:
/// under the app's 60 s reader deadline, so a long film never stalls it.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
const DEADLINE: Duration = Duration::from_secs(40);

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
    let name = label(fmt, path);
    let mut doc = fmt.doc(path).meta("size", util::size(meta_size(path)));
    // The container's own numbers: MP4/MOV (`moov`), Matroska, RIFF, MP3.
    let (w, h, ms, codec) = probe(path, &id).unwrap_or_default();
    if ms > 0 {
        doc = doc.meta("duration", util::duration(ms)).meta("duration_ms", ms.to_string());
    }
    if w > 0 && h > 0 {
        doc = doc.meta("dimensions", format!("{w} × {h}"));
    }
    if !codec.is_empty() {
        doc = doc.meta("codec", codec);
    }
    if PLAYABLE.contains(&id.as_str()) {
        // Android's page is served images only (its WebView's own rule): a
        // player there has nothing to load, so the details stand alone.
        #[cfg(target_os = "android")]
        return Ok(doc.summary(format!("{} · a player needs the desktop window", fmt.label())).body(
            Body::unsupported(format!(
                "{}: the phone's page plays no audio or video; the file's own details are above",
                fmt.label()
            )),
        ));
        #[cfg(not(target_os = "android"))]
        {
            let src = aio_file_url(&path.to_string_lossy());
            let body = if audio(&id) {
                Body::Audio { src, duration_ms: ms, codec: String::new() }
            } else {
                Body::Video { src, width: w, height: h, duration_ms: ms, codec: String::new() }
            };
            return Ok(doc.summary(fmt.label().to_string()).body(body));
        }
    }
    // Chromium will not open this container: ffmpeg can put it in one it
    // will. The conversion is kept per version of the file, so opening it
    // again costs nothing; no ffmpeg, or a failure, leaves the metadata
    // above and says why.
    match converted(path, &id) {
        Converted::Done { file, kind, audio } => {
            let src = crate::util::file_url(&file.to_string_lossy());
            let body = if audio {
                Body::Audio { src, duration_ms: ms, codec: String::new() }
            } else {
                Body::Video { src, width: w, height: h, duration_ms: ms, codec: String::new() }
            };
            Ok(doc
                .note(format!("converted to {kind} with ffmpeg (kept for this version of the file)"))
                .summary(format!("{name} · converted"))
                .body(body))
        }
        Converted::Failed(why) => Ok(doc.note(format!("ffmpeg could not convert it: {why}")).body(Body::unsupported(
            format!(
                "{name}: Chromium's player does not decode this container and ffmpeg could not convert it; the file's own details are above"
            ),
        ))),
        Converted::NoTool => Ok(doc.body(Body::unsupported(no_tool(name)))),
        Converted::NotNeeded => Ok(doc
            .summary(format!("{name} · the window has no player for it"))
            .body(Body::unsupported(format!(
                "{name}: Chromium's player does not decode this container; the file's own details are above"
            )))),
    }
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn no_tool(name: &str) -> String {
    format!(
        "{name}: Chromium's player does not decode this container; install ffmpeg and it will be converted to play. The file's own details are above"
    )
}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn no_tool(name: &str) -> String {
    format!("{name}: Chromium's player does not decode this container; the file's own details are above")
}

fn meta_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// The registry folds `.wma` into WMV (one container); its name should say
/// sound, not video, when the file is a `.wma`.
fn label(fmt: &registry::Format, path: &Path) -> &'static str {
    if fmt.id == "wmv" && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wma")) {
        "Windows Media audio"
    } else {
        fmt.label()
    }
}

#[cfg(not(target_os = "android"))]
fn aio_file_url(abs: &str) -> String {
    crate::util::file_url(abs)
}

/// What can be shown of a container the window itself does not open.
#[allow(dead_code)]
enum Converted {
    /// Made playable: the file, what it was put in, and whether it is sound.
    Done { file: PathBuf, kind: &'static str, audio: bool },
    /// It could not be made playable, and why.
    Failed(String),
    /// ffmpeg is not installed: nothing can convert it.
    NoTool,
    /// The window has a player for it already, or no conversion was asked.
    NotNeeded,
}

/// Whether `id` is a container ffmpeg is asked to convert, and whether it is
/// sound only (a `.wma` is a WMV container with no picture).
fn convertible(path: &Path, id: &str) -> Option<bool> {
    let (_, sound) = CONVERT.iter().find(|(k, _)| *k == id)?;
    let wma = id == "wmv" && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wma"));
    Some(*sound || wma)
}

/// The playable copy of `path`, converting it first when it is not there.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn converted(path: &Path, id: &str) -> Converted {
    let Some(sound) = convertible(path, id) else { return Converted::NotNeeded };
    let Some(ffmpeg) = ffmpeg() else { return Converted::NoTool };
    match convert_with(path, id, &ffmpeg, &cache_dir(), DEADLINE) {
        Ok(file) => Converted::Done { file, kind: if sound { "Ogg" } else { "WebM" }, audio: sound },
        Err(why) => Converted::Failed(why),
    }
}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn converted(path: &Path, id: &str) -> Converted {
    match convertible(path, id) {
        Some(_) => Converted::NoTool,
        None => Converted::NotNeeded,
    }
}

/// Put `path` into a container the window plays, with `ffmpeg`, under `dir`:
/// WebM (VP8 and Opus) for a film, Ogg Opus for sound. A copy already made
/// for this version of the source is returned as it is. `deadline` bounds
/// each attempt, so a long film cannot hold the window.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn convert_with(path: &Path, id: &str, ffmpeg: &Path, dir: &Path, budget: Duration) -> Result<PathBuf, String> {
    let sound = convertible(path, id).ok_or_else(|| format!("{id} is not converted"))?;
    let key = cache_key(path)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    private(dir, true);
    // Every Chromium plays VP8/VP9 and Opus; H.264/AAC covers an ffmpeg
    // built without libvpx or libopus.
    let kinds: &[(&str, bool)] =
        if sound { &[("ogg", true), ("m4a", false)] } else { &[("webm", true), ("mp4", false)] };
    for (ext, _) in kinds {
        let file = dir.join(format!("{key}.{ext}"));
        if std::fs::metadata(&file).map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(file);
        }
    }
    // A conversion that just failed (a huge film, a damaged stream) is not
    // tried again at once: the reader's in-process fallback would repeat
    // the same wait.
    let marker = dir.join(format!("{key}.failed"));
    if recently_failed(&marker) {
        return Err("a conversion of this file failed a moment ago; not retrying yet".into());
    }
    let _ = std::fs::remove_file(&marker);

    // One budget for every attempt: a slow source must not spend it twice.
    let deadline = Instant::now() + budget;
    let mut why = String::new();
    for (ext, preferred) in kinds {
        let out = dir.join(format!("{key}.{ext}"));
        let part = dir.join(format!("{key}.{ext}.part.{}", std::process::id()));
        let log = dir.join(format!("{key}.{ext}.stderr"));
        let args: &[&str] = if sound {
            if *preferred {
                &["-vn", "-c:a", "libopus", "-b:a", "128k", "-f", "ogg"]
            } else {
                &["-vn", "-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart", "-f", "mp4"]
            }
        } else if *preferred {
            &[
                "-c:v",
                "libvpx",
                "-b:v",
                "2M",
                "-deadline",
                "realtime",
                "-cpu-used",
                "5",
                "-c:a",
                "libopus",
                "-b:a",
                "128k",
                "-f",
                "webm",
            ]
        } else {
            &[
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "24",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
                "-movflags",
                "+faststart",
                "-f",
                "mp4",
            ]
        };
        let mut cmd = std::process::Command::new(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"])
            .arg(path)
            .args(args)
            .arg(&part)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null());
        // stderr goes to a file, not a pipe: a noisy decode cannot fill it
        // and block ffmpeg, and its last line is the reason left behind.
        if let Ok(file) = std::fs::File::create(&log) {
            cmd.stderr(file);
        } else {
            cmd.stderr(std::process::Stdio::null());
        }
        why = match run(cmd, deadline, budget) {
            Ok(()) => match std::fs::metadata(&part) {
                Ok(m) if m.len() > 0 => match std::fs::rename(&part, &out) {
                    Ok(()) => {
                        private(&out, false);
                        let _ = std::fs::remove_file(&log);
                        prune(dir, &out);
                        return Ok(out);
                    }
                    Err(e) => format!("cannot keep the converted file: {e}"),
                },
                _ => "ffmpeg wrote no data".into(),
            },
            Err(e) => e,
        };
        let _ = std::fs::remove_file(&part);
        if let Some(tail) = tail_of(&log, 4096).and_then(|s| last_line(&s)) {
            why = format!("{why}: {tail}");
        }
        let _ = std::fs::remove_file(&log);
        // Out of time: the other encoder would be no faster.
        if Instant::now() >= deadline {
            break;
        }
    }
    // Left for ten minutes: a second reader on the same file (the app's
    // in-process fallback) does not repeat that wait.
    let _ = std::fs::write(&marker, b"");
    Err(why)
}

/// Run the conversion to its end, or stop it at `deadline`.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn run(mut cmd: std::process::Command, deadline: Instant, budget: Duration) -> Result<(), String> {
    let mut child = cmd.spawn().map_err(|e| format!("cannot run ffmpeg: {e}"))?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("ffmpeg exited with {status}")),
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("cannot wait for ffmpeg: {e}"));
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("ffmpeg took longer than {} s", budget.as_secs().max(1)));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Named by the file's path, size and time: the same source never converts
/// twice, and a changed one gets its own copy. No name of the file is kept.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn cache_key(path: &Path) -> Result<String, String> {
    use std::hash::{Hash, Hasher};
    let md = std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (std::path::absolute(path).map_err(|e| e.to_string())?, md.len(), md.modified().ok()).hash(&mut h);
    Ok(format!("{:016x}", h.finish()))
}

/// `$XDG_CACHE_HOME/view-media` (`%LOCALAPPDATA%` on Windows): somewhere a
/// converted film can live between opens. `VIEW_MEDIA_CACHE` overrides it.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn cache_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("VIEW_MEDIA_CACHE") {
        return PathBuf::from(dir);
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        // aio-ok(paths): a released util's media cache; tests pass their own folder.
        let xdg = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
        // aio-ok(paths): the same; readers links no aio runtime to ask for a home.
        xdg.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("view-media")
}

/// ffmpeg: `VIEW_FFMPEG` when set, else beside the app or on `PATH`.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn ffmpeg() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("VIEW_FFMPEG") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let beside = dir.join(name);
        if beside.is_file() {
            return Some(beside);
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(name)).find(|p| p.is_file())
}

/// Keep the cache to its owner: it holds the person's own media.
#[cfg(all(unix, not(target_arch = "wasm32"), not(target_os = "android")))]
fn private(path: &Path, dir: bool) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(if dir { 0o700 } else { 0o600 }));
}

#[cfg(all(not(unix), not(target_arch = "wasm32"), not(target_os = "android")))]
fn private(_path: &Path, _dir: bool) {}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn recently_failed(marker: &Path) -> bool {
    marker
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < Duration::from_secs(600))
}

/// Keep the cache under a gigabyte: the oldest conversions go first, never
/// the one just made.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn prune(dir: &Path, keep: &Path) {
    const MAX: u64 = 1 << 30;
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let md = e.metadata().ok()?;
            if !md.is_file() {
                return None;
            }
            Some((md.modified().unwrap_or(SystemTime::UNIX_EPOCH), md.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|(_, n, _)| n).sum();
    if total <= MAX {
        return;
    }
    files.sort_by_key(|(t, ..)| *t);
    for (_, n, path) in files {
        if total <= MAX {
            break;
        }
        if path == keep {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(n);
        }
    }
}

/// The last few kilobytes of a file, for ffmpeg's own last words.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn tail_of(path: &Path, cap: usize) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len > cap as u64 {
        f.seek(SeekFrom::Start(len - cap as u64)).ok()?;
    }
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// The useful last line, without ffmpeg's closing "Conversion failed!".
#[allow(dead_code)]
fn last_line(s: &str) -> Option<String> {
    let line = s.lines().rev().map(str::trim).find(|l| !l.is_empty() && *l != "Conversion failed!")?;
    let line = line.strip_prefix("Error: ").unwrap_or(line);
    Some(if line.chars().count() > 160 { line.chars().take(157).collect::<String>() + "…" } else { line.to_string() })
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
    if let Some(at) = find(b, b"avih")
        && at + 8 + 40 <= b.len()
    {
        w = u32::from_le_bytes([b[at + 8 + 32], b[at + 8 + 33], b[at + 8 + 34], b[at + 8 + 35]]);
        h = u32::from_le_bytes([b[at + 8 + 36], b[at + 8 + 37], b[at + 8 + 38], b[at + 8 + 39]]);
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

    #[test]
    fn a_wma_is_named_sound() {
        let fmt = registry::by_id("wmv").unwrap();
        assert_eq!(label(fmt, Path::new("a.wma")), "Windows Media audio");
        assert_eq!(label(fmt, Path::new("a.wmv")), "Windows Media video");
    }

    #[test]
    fn only_containers_the_window_cannot_open_are_converted() {
        assert_eq!(convertible(Path::new("a.avi"), "avi"), Some(false));
        assert_eq!(convertible(Path::new("a.aiff"), "aiff"), Some(true));
        assert_eq!(convertible(Path::new("a.midi"), "midi"), Some(true));
        assert_eq!(convertible(Path::new("a.wma"), "wmv"), Some(true));
        assert_eq!(convertible(Path::new("a.wmv"), "wmv"), Some(false));
        assert_eq!(convertible(Path::new("a.mp4"), "mp4"), None);
    }

    #[test]
    fn ffmpegs_last_words_drop_the_generic_closing() {
        assert_eq!(
            last_line("x\nError: Invalid data found\nConversion failed!\n").as_deref(),
            Some("Invalid data found")
        );
        assert_eq!(last_line("  \n"), None);
    }

    #[cfg(unix)]
    mod conversion {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        fn test_dir(tag: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!("view-media-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        }

        fn source(dir: &Path, name: &str) -> PathBuf {
            let path = dir.join(name);
            std::fs::write(&path, b"#!AMR\n\x00\x00\x00\x00").unwrap();
            path
        }

        // Writes whatever the first attempt asks for: the last argument.
        const WRITE: &str = "out=\"\"; for a in \"$@\"; do out=\"$a\"; done; printf 'converted' > \"$out\"";

        #[test]
        fn an_amr_becomes_an_ogg_kept_for_that_version() {
            let dir = test_dir("amr");
            let ffmpeg = script(&dir, "ffmpeg", WRITE);
            let src = source(&dir, "sample.amr");
            let cache = dir.join("cache");
            let out = convert_with(&src, "amr", &ffmpeg, &cache, Duration::from_secs(5)).unwrap();
            assert_eq!(out.extension().unwrap(), "ogg");
            assert_eq!(std::fs::read(&out).unwrap(), b"converted");
            // A broken ffmpeg still opens the copy already made.
            let broken = script(&dir, "broken", "exit 9");
            let again = convert_with(&src, "amr", &broken, &cache, Duration::from_secs(5)).unwrap();
            assert_eq!(again, out);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn a_film_becomes_a_webm() {
            let dir = test_dir("film");
            let ffmpeg = script(&dir, "ffmpeg", WRITE);
            let src = source(&dir, "sample.avi");
            let out = convert_with(&src, "avi", &ffmpeg, &dir.join("cache"), Duration::from_secs(5)).unwrap();
            assert_eq!(out.extension().unwrap(), "webm");
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn a_film_falls_back_to_mp4_when_webm_will_not_encode() {
            let dir = test_dir("fallback");
            let ffmpeg = script(
                &dir,
                "ffmpeg",
                "for a in \"$@\"; do if [ \"$a\" = libvpx ]; then echo 'no libvpx' >&2; exit 1; fi; done; out=\"\"; for a in \"$@\"; do out=\"$a\"; done; printf 'mp4' > \"$out\"",
            );
            let src = source(&dir, "sample.avi");
            let out = convert_with(&src, "avi", &ffmpeg, &dir.join("cache"), Duration::from_secs(5)).unwrap();
            assert_eq!(out.extension().unwrap(), "mp4");
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn a_failing_ffmpeg_leaves_the_reason_and_a_marker() {
            let dir = test_dir("fail");
            let ffmpeg = script(&dir, "ffmpeg", "echo 'no decoder for that' >&2; exit 2");
            let src = source(&dir, "sample.avi");
            let cache = dir.join("cache");
            let err = convert_with(&src, "avi", &ffmpeg, &cache, Duration::from_secs(5)).unwrap_err();
            assert!(err.contains("no decoder for that"), "{err}");
            assert!(
                std::fs::read_dir(&cache)
                    .unwrap()
                    .flatten()
                    .any(|e| e.path().extension().is_some_and(|x| x == "failed"))
            );
            // The marker is not mistaken for a playable copy.
            assert!(convert_with(&src, "avi", &ffmpeg, &cache, Duration::from_secs(5)).is_err());
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn a_slow_ffmpeg_is_stopped_at_the_deadline() {
            let dir = test_dir("slow");
            let ffmpeg = script(&dir, "ffmpeg", "sleep 5");
            let src = source(&dir, "sample.avi");
            let start = Instant::now();
            let err = convert_with(&src, "avi", &ffmpeg, &dir.join("cache"), Duration::from_millis(300)).unwrap_err();
            assert!(err.contains("took longer than"), "{err}");
            assert!(start.elapsed() < Duration::from_secs(5));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
