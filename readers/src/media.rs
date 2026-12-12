//! Sound and video: the shared window plays the formats Chromium plays;
//! the others are converted with ffmpeg when it is installed, and otherwise
//! get a real description (container, codec, duration, size).

use crate::probe::Info;
use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::path::{Path, PathBuf};
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
use std::time::{Duration, Instant, SystemTime};

/// Formats the window's engine plays directly.
const PLAYABLE: &[&str] =
    &["mp3", "wav", "ogg", "opus", "flac", "m4a", "aac", "mp4", "m4v", "f4v", "webm", "matroska", "mov"];

/// The picture codecs the window's engine decodes inside those containers
/// (an unnamed one is taken as playable: the header did not say).
const ENGINE_VIDEO: &[&str] = &["", "H.264", "VP8", "VP9", "AV1"];

/// Sound codecs the engine does not decode, whatever the container.
const NOT_ENGINE_AUDIO: &[&str] =
    &["AC-3", "E-AC-3", "DTS", "ALAC", "AMR", "AMR-WB", "TrueHD", "Speex", "MP2", "MP1", "ADPCM", "IMA ADPCM", "GSM"];

/// Containers Chromium does not open, and whether they are sound only:
/// `(id, audio)`. ffmpeg puts them in WebM or Ogg, which it does.
const CONVERT: &[(&str, bool)] = &[
    ("avi", false),
    ("wmv", false),
    ("flv", false),
    ("3gp", false),
    ("m2ts", false),
    ("mpeg", false),
    ("realmedia", false),
    ("mxf", false),
    ("aiff", true),
    ("amr", true),
    ("ac3", true),
    ("wavpack", true),
    ("ape", true),
    ("musepack", true),
    ("tta", true),
    ("au", true),
    ("caf", true),
    ("tracker", true),
];

/// How long a conversion may take before it gives up and the details stand:
/// under the app's 60 s reader deadline, so a long film never stalls it.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
const DEADLINE: Duration = Duration::from_secs(40);
/// The seconds of a console's tune that are converted: most loop without
/// an end, and a conversion of all of one never finishes.
const LOOP_SECS: u64 = 300;

/// The audio formats (the rest of the family are video).
#[cfg_attr(target_os = "android", allow(dead_code))]
fn audio(id: &str) -> bool {
    matches!(id, "mp3" | "wav" | "ogg" | "opus" | "flac" | "m4a" | "aac" | "aiff" | "midi" | "amr" | "wma")
        || convertible(Path::new(""), id) == Some(true)
}

/// Whether a file holds a codec the window's engine does not decode.
fn undecodable(info: &Info, sound_only: bool) -> bool {
    !sound_only && !ENGINE_VIDEO.contains(&info.vcodec.as_str()) || NOT_ENGINE_AUDIO.contains(&info.acodec.as_str())
}

/// Read a media file: where to play it, or what it holds.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    // What is no recording — a playlist, a score, a project, a bank of
    // instruments — is read by the module that knows it.
    for read in [crate::playlist::read, crate::score::read, crate::sound::read] {
        if let Some(doc) = read(path, &id) {
            return doc;
        }
    }
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let name = label(fmt, path);
    let mut doc = fmt.doc(path).meta("size", util::size(meta_size(path)));
    // The container's own numbers and tags, from its header bytes.
    let info = crate::probe::probe(path, &id).unwrap_or_default();
    let (w, h, ms, codec) = (info.width, info.height, info.ms, info.codec());
    if ms > 0 {
        doc = doc.meta("duration", util::duration(ms)).meta("duration_ms", ms.to_string());
    }
    if w > 0 && h > 0 {
        doc = doc.meta("dimensions", format!("{w} × {h}"));
    }
    if !codec.is_empty() {
        doc = doc.meta("codec", codec.clone());
    }
    if info.fps > 0.0 {
        doc = doc.meta("frame rate", format!("{} fps", crate::probe::fps_text(info.fps)));
    }
    // The whole file over its length: what a second of it costs.
    if let Some(kbps) = (meta_size(path) * 8).checked_div(ms).filter(|k| *k > 0 && info.kbps == 0) {
        let rate = if kbps >= 1000 { format!("{:.1} Mbps", kbps as f64 / 1000.0) } else { format!("{kbps} kbps") };
        doc = doc.meta("bitrate", rate);
    }
    for (k, v) in &info.tags {
        doc = doc.meta(*k, v);
    }
    for (k, v) in &info.lines {
        doc = doc.meta(k, v);
    }
    let facts = facts(name, &info);
    if id == "midi" || id == "rmi" {
        // ffmpeg reads no MIDI either: there is nothing recorded to convert.
        return Ok(doc.summary(facts).body(unplayed(
            "MIDI is a score, not recorded sound: the window has no synthesizer for it".into(),
            path,
            &id,
        )));
    }
    // A container the engine opens may still hold a codec it does not
    // decode (an iPhone's HEVC in an MP4, AC-3 in a Matroska): that file
    // is converted like a container it cannot open.
    let sound_only = info.video.map_or(audio(&id), |video| !video);
    let undecodable = undecodable(&info, sound_only);
    if PLAYABLE.contains(&id.as_str()) && !undecodable {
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
            // A container with no picture track is sound, whatever its name
            // (`.mka`, an MP4 or WebM of sound alone); one that did not say
            // goes by its format.
            let body = if sound_only {
                Body::Audio { src, duration_ms: ms, codec }
            } else {
                Body::Video { src, width: w, height: h, duration_ms: ms, codec }
            };
            return Ok(doc.summary(facts).body(body));
        }
    }
    // Chromium will not open this container: ffmpeg can put it in one it
    // will. The conversion is kept per version of the file, so opening it
    // again costs nothing; no ffmpeg, or a failure, leaves the metadata
    // above and says why.
    let what = if undecodable { "codec" } else { "container" };
    match converted(path, &id, undecodable.then_some(sound_only)) {
        Converted::Done { file, kind, audio } => {
            // A container whose own header gave no numbers (an MPEG
            // stream, a tracker module) takes them from its playable copy.
            let copy = crate::probe::probe(&file, if kind == "WebM" { "webm" } else { "ogg" }).unwrap_or_default();
            let endless = loops(&id) && copy.ms + 1000 >= LOOP_SECS * 1000;
            if endless {
                doc = doc.note(format!("only its first {} minutes play: such a tune may loop without an end", LOOP_SECS / 60));
            } else if ms == 0 && copy.ms > 0 {
                doc = doc.meta("duration", util::duration(copy.ms)).meta("duration_ms", copy.ms.to_string());
            }
            if (w == 0 || h == 0) && copy.width > 0 && copy.height > 0 && !audio {
                doc = doc.meta("dimensions", format!("{} × {}", copy.width, copy.height));
            }
            let (w, h) = if w == 0 || h == 0 { (copy.width, copy.height) } else { (w, h) };
            let ms = if ms == 0 { copy.ms } else { ms };
            // The codec stays the file's own: the copy's is not what it holds.
            let facts = self::facts(name, &Info { width: w, height: h, ms: if endless { info.ms } else { ms }, ..info.clone() });
            let src = crate::util::file_url(&file.to_string_lossy());
            let body = if audio {
                Body::Audio { src, duration_ms: ms, codec }
            } else {
                Body::Video { src, width: w, height: h, duration_ms: ms, codec }
            };
            Ok(doc
                .note(format!("converted to {kind} with ffmpeg (kept for this version of the file)"))
                .summary(format!("{facts} · converted"))
                .body(body))
        }
        Converted::Failed(why) => Ok(doc.note(format!("ffmpeg could not convert it: {why}")).summary(facts).body(
            unplayed(
                format!(
                    "{name}: Chromium's player does not decode this {what} and ffmpeg could not convert it; the file's own details are above"
                ),
                path,
                &id,
            ),
        )),
        Converted::NoTool => Ok(doc.summary(facts).body(unplayed(no_tool(name, what), path, &id))),
        Converted::NotNeeded => Ok(doc.summary(format!("{facts} · the window has no player for it")).body(unplayed(
            format!("{name}: Chromium's player does not decode this container; the file's own details are above"),
            path,
            &id,
        ))),
    }
}

/// What stands where a player would: the reason, over the file's own
/// content when its module has a view of it (a module's samples, a
/// stream's tracks).
fn unplayed(why: String, path: &Path, id: &str) -> Body {
    let detail = std::fs::File::open(path).ok().and_then(|mut f| {
        let head = crate::detect::read_head(path, 1 << 20).ok()?;
        crate::sound::detail(&mut f, id, &head)
            .or_else(|| crate::film::detail(&mut f, id, &head))
            .or_else(|| crate::tracker::detail(&mut f, id, &head))
            .or_else(|| crate::chiptune::detail(&mut f, id, &head))
    });
    Body::Unsupported { why, preview: detail.map(Box::new) }
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn no_tool(name: &str, what: &str) -> String {
    format!(
        "{name}: Chromium's player does not decode this {what}; install ffmpeg and it will be converted to play. The file's own details are above"
    )
}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn no_tool(name: &str, what: &str) -> String {
    format!("{name}: Chromium's player does not decode this {what}; the file's own details are above")
}

/// One line of what a file is, from the parts its header gave:
/// `MP4 video · 64 × 48 · 0:01 · H.264`, `FLAC audio · 0:01 · 44.1 kHz stereo`.
/// Sound names its codec when the format's name does not already.
fn facts(name: &str, info: &Info) -> String {
    let mut parts = vec![name.to_string()];
    if info.width > 0 && info.height > 0 {
        parts.push(format!("{} × {}", info.width, info.height));
    }
    if info.ms > 0 {
        let s = (info.ms + 500) / 1000;
        parts.push(if s < 3600 {
            format!("{}:{:02}", s / 60, s % 60)
        } else {
            format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
        });
    }
    if info.video == Some(true) {
        parts.push(info.vcodec.clone());
    } else {
        if !name.to_ascii_lowercase().contains(&info.acodec.to_ascii_lowercase()) {
            parts.push(info.acodec.clone());
        }
        parts.push(info.sound());
    }
    if let Some((_, n)) = info.tags.iter().find(|t| t.0 == "tracks") {
        parts.push(util::counted(n.parse().unwrap_or(0), "track", "tracks"));
    }
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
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

/// Whether `id` is a tune a console's chip plays, often without an end.
fn loops(id: &str) -> bool {
    crate::chiptune::CONVERT.iter().any(|(k, _)| *k == id)
}

/// Whether `id` is a container ffmpeg is asked to convert, and whether it is
/// sound only (a `.wma` is a WMV container with no picture).
fn convertible(path: &Path, id: &str) -> Option<bool> {
    let packs =
        [CONVERT, crate::sound::CONVERT, crate::film::CONVERT, crate::tracker::CONVERT, crate::chiptune::CONVERT];
    let (_, sound) = packs.iter().flat_map(|p| p.iter()).find(|(k, _)| *k == id)?;
    let wma = id == "wmv" && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wma"));
    Some(*sound || wma)
}

/// The playable copy of `path`, converting it first when it is not there.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn converted(path: &Path, id: &str, codec: Option<bool>) -> Converted {
    // `codec`: a codec the engine lacks forces the conversion, and says
    // whether the file is sound alone.
    let Some(sound) = codec.or_else(|| convertible(path, id)) else { return Converted::NotNeeded };
    let Some(ffmpeg) = ffmpeg() else { return Converted::NoTool };
    match convert_as(path, sound, loops(id), &ffmpeg, &cache_dir(), DEADLINE) {
        Ok(file) => Converted::Done { file, kind: if sound { "Ogg" } else { "WebM" }, audio: sound },
        Err(why) => Converted::Failed(why),
    }
}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn converted(path: &Path, id: &str, codec: Option<bool>) -> Converted {
    match codec.or_else(|| convertible(path, id)) {
        Some(_) => Converted::NoTool,
        None => Converted::NotNeeded,
    }
}

/// Put `path` into a container the window plays, with `ffmpeg`, under `dir`:
/// WebM (VP8 and Opus) for a film, Ogg Opus for sound. A copy already made
/// for this version of the source is returned as it is. `deadline` bounds
/// each attempt, so a long film cannot hold the window.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
#[cfg(test)]
fn convert_with(path: &Path, id: &str, ffmpeg: &Path, dir: &Path, budget: Duration) -> Result<PathBuf, String> {
    let sound = convertible(path, id).ok_or_else(|| format!("{id} is not converted"))?;
    convert_as(path, sound, loops(id), ffmpeg, dir, budget)
}

/// [`convert_with`]'s work, for a file known to be `sound` alone or a film.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn convert_as(
    path: &Path,
    sound: bool,
    loops: bool,
    ffmpeg: &Path,
    dir: &Path,
    budget: Duration,
) -> Result<PathBuf, String> {
    let key = cache_key(path)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    util::private(dir, true);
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
            .args(loops.then(|| ["-t".to_string(), LOOP_SECS.to_string()]).into_iter().flatten())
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
                        util::private(&out, false);
                        let _ = std::fs::remove_file(&log);
                        util::prune_dir(dir, CACHE_MAX, Some(&out));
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

/// A test build converts into its own per-process folder: the audit opens
/// every convertible extension, and none of that may touch the person's cache.
#[cfg(all(test, not(target_arch = "wasm32"), not(target_os = "android")))]
fn cache_dir() -> PathBuf {
    test_cache_dir()
}

/// `$XDG_CACHE_HOME/view-media` (`%LOCALAPPDATA%` on Windows): somewhere a
/// converted film can live between opens. `VIEW_MEDIA_CACHE` overrides it.
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
fn cache_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("VIEW_MEDIA_CACHE") {
        return PathBuf::from(dir);
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        // aio-ok(paths): a released util's media cache.
        let xdg = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
        // aio-ok(paths): the same; readers links no aio runtime to ask for a home.
        xdg.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("view-media")
}

/// The folder test builds convert into; removed once the audit is done.
#[cfg(test)]
pub(crate) fn test_cache_dir() -> PathBuf {
    std::env::temp_dir().join(format!("view-media-test-{}", std::process::id()))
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

/// Keep the cache under a gigabyte: the oldest conversions go first, never
/// the one just made.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
const CACHE_MAX: u64 = 1 << 30;

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn recently_failed(marker: &Path) -> bool {
    marker
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < Duration::from_secs(600))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_says_only_what_the_header_gave() {
        let film =
            Info { width: 64, height: 48, ms: 1000, video: Some(true), vcodec: "H.264".into(), ..Info::default() };
        assert_eq!(facts("MP4 video", &film), "MP4 video · 64 × 48 · 0:01 · H.264");
        let sound = Info { ms: 3_725_000, acodec: "FLAC".into(), rate: 44100, channels: 2, ..Info::default() };
        assert_eq!(facts("FLAC audio", &sound), "FLAC audio · 1:02:05 · 44.1 kHz stereo");
        // A name that does not say the codec gets it said.
        assert_eq!(facts("Ogg audio", &Info { acodec: "Vorbis".into(), ..Info::default() }), "Ogg audio · Vorbis");
        assert_eq!(facts("MPEG video", &Info::default()), "MPEG video");
    }

    #[test]
    fn a_midi_is_described_not_converted() {
        let f = crate::scratch::file("a.mid", b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x05\x87\x40\xff\x2f\0");
        let doc = read(&f, Some("midi")).unwrap();
        assert_eq!(doc.summary, "MIDI · 0:01 · 1 track");
        assert!(doc.notes.is_empty(), "{:?}", doc.notes);
        assert!(matches!(&doc.body, Body::Unsupported { why, .. } if why.starts_with("MIDI is a score")));
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn a_container_of_sound_alone_gets_the_sound_player() {
        // A Matroska segment whose only track is sound (type 2).
        let b = b"\x18\x53\x80\x67\x88\x16\x54\xae\x6b\x83\xae\x81\x83\x81\x02";
        let f = crate::scratch::file("a.mka", b);
        assert!(matches!(read(&f, Some("matroska")).unwrap().body, Body::Audio { .. }));
        // No header to say: the format's own kind stands.
        let f = crate::scratch::file("a.mkv", b"");
        assert!(matches!(read(&f, Some("matroska")).unwrap().body, Body::Video { .. }));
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
        // A score is not recorded sound: ffmpeg has nothing to convert.
        assert_eq!(convertible(Path::new("a.midi"), "midi"), None);
        assert_eq!(convertible(Path::new("a.wma"), "wmv"), Some(true));
        assert_eq!(convertible(Path::new("a.wmv"), "wmv"), Some(false));
        assert_eq!(convertible(Path::new("a.mp4"), "mp4"), None);
    }

    /// An MP4 the engine opens may hold a picture it cannot decode: that
    /// one is converted; H.264 and an unnamed codec play as they are.
    #[test]
    fn a_codec_the_engine_lacks_is_converted() {
        let film = |v: &str, a: &str| Info { vcodec: v.into(), acodec: a.into(), video: Some(true), ..Info::default() };
        assert!(undecodable(&film("HEVC", "AAC"), false));
        assert!(undecodable(&film("MPEG-2", ""), false));
        assert!(undecodable(&film("H.264", "AC-3"), false));
        assert!(!undecodable(&film("H.264", "AAC"), false));
        assert!(!undecodable(&film("", ""), false));
        // Sound alone is judged by its sound.
        assert!(!undecodable(&film("", "Opus"), true));
        assert!(undecodable(&film("", "ALAC"), true));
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

        fn test_dir(tag: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!("view-media-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        /// An executable script, written by a shell and not by this
        /// process: a descriptor held open for writing here is copied into
        /// any child another test's thread forks at that moment, and until
        /// that child execs, running the script fails "text file busy".
        fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
            let path = dir.join(name);
            let wrote = std::process::Command::new("/bin/sh")
                .args(["-c", "printf '#!/bin/sh\\n%s\\n' \"$1\" > \"$0\" && chmod 755 \"$0\""])
                .arg(&path)
                .arg(body)
                .status()
                .unwrap();
            assert!(wrote.success());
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
