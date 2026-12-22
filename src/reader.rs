//! Running the utils: where their binaries are, and how a file becomes a
//! document. On a desktop every read is one `vju-detect` process and one
//! reader process; nothing else is loaded, ever. Android has no utils to
//! start (an APK holds the library): there the readers' own code reads.

use crate::Read;
#[cfg(not(target_os = "android"))]
use aio::serde::Deserialize;
#[cfg(not(target_os = "android"))]
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "android"))]
use std::time::Duration;
#[cfg(not(target_os = "android"))]
use vju_doc::Doc;

/// What `vju-detect` answered.
#[cfg(not(target_os = "android"))]
#[derive(Clone, Debug, Deserialize)]
#[serde(crate = "aio::serde")]
pub struct Detected {
    pub format: String,
    pub label: String,
    /// The util that read it (`vju-read-img`).
    pub bin: String,
    pub sure: String,
    pub why: String,
    #[serde(default)]
    pub mismatch: Option<String>,
}

/// The folder util binaries are found in: `VJU_READERS` when set (a
/// release bundle's `readers/`), else beside this app's own executable.
#[cfg(not(target_os = "android"))]
pub fn tools_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("VJU_READERS") {
        let dir = PathBuf::from(dir);
        if dir.is_dir() {
            return Some(dir);
        }
    }
    beside(&std::env::current_exe().ok()?)
}

/// The utils' folder for this executable: its own, or one a few above (a
/// test binary sits in `<target>/<profile>/build/<pkg>/<hash>/out/`).
#[cfg(not(target_os = "android"))]
fn beside(exe: &Path) -> Option<PathBuf> {
    exe.ancestors().skip(1).take(6).find(|d| has_tools(d)).map(Path::to_path_buf)
}

#[cfg(not(target_os = "android"))]
fn has_tools(dir: &Path) -> bool {
    let name = if cfg!(windows) { "vju-detect.exe" } else { "vju-detect" };
    dir.join(name).is_file()
}

/// The argument that makes the app's own program a util: its name follows,
/// then the util's arguments.
#[cfg(not(target_os = "android"))]
const AS_UTIL: &str = "--as-util";

/// The app's own program, once its launcher said it answers [`AS_UTIL`] (a
/// test's never does: it would run the tests again).
#[cfg(not(target_os = "android"))]
static MYSELF: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The launcher's first call. Started as a util, this process is one, and
/// its exit code comes back; else it may be started as one from now on.
#[cfg(not(target_os = "android"))]
pub fn as_util() -> Option<std::process::ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == AS_UTIL) {
        let bin = args.next().unwrap_or_default();
        return Some(vju_readers::util_main(&bin.to_string_lossy(), args));
    }
    if let Ok(me) = std::env::current_exe() {
        _ = MYSELF.set(me);
    }
    None
}

/// How the util `bin` is started: its own program beside the app, else the
/// app itself as one, so a crash stays out of the window either way.
#[cfg(not(target_os = "android"))]
fn util(bin: &str) -> Result<aio::process::Command, String> {
    match (tool(bin), MYSELF.get()) {
        (Ok(own), _) => Ok(aio::process::Command::new(own)),
        (Err(_), Some(me)) => Ok(aio::process::Command::new(me).arg(AS_UTIL).arg(bin)),
        (Err(why), None) => Err(why),
    }
}

/// The util `bin`'s own program, or why it is missing.
#[cfg(not(target_os = "android"))]
pub fn tool(bin: &str) -> Result<PathBuf, String> {
    let dir = tools_dir().ok_or_else(|| {
        "the reader utils are not installed beside this app: build them with `cargo build -p vju-app` \
         (or set VJU_READERS to the folder holding vju-detect and vju-read-*)"
            .to_string()
    })?;
    let name = if cfg!(windows) { format!("{bin}.exe") } else { bin.to_string() };
    let path = dir.join(&name);
    if !path.is_file() {
        return Err(format!("the {} util is missing from {}", name, dir.display()));
    }
    Ok(path)
}

/// Read `path`: detect it, then let the util for its family read it.
///
/// The two processes are the whole cost of a file: the detector is small,
/// and only the one family's util is started (`aio::process` keeps each in
/// its own group and kills it on a stop or a deadline).
///
/// Nothing dead-ends: a detector or util that fails (or is missing) hands
/// the file to the same readers in this process; a refusal there shows the
/// file's own bytes, text or hexdump, with the reason beside them. So does
/// one that crashed or never ended: in this process the same code would take
/// the window down with it. Only a file that cannot be read at all is an
/// error.
#[cfg(not(target_os = "android"))]
pub async fn read(path: String) -> Result<Read, String> {
    // On the blocking pool, so the read does not hold the runtime's thread.
    let probe = path.clone();
    let shown = vju_doc::clip(&path, 200);
    let said = aio::effect::blocking("vju: stat", move |_| std::fs::metadata(&probe))
        .await
        .map_err(|e| format!("cannot open {shown}: {e}"))?;
    let meta = said.map_err(|e| format!("cannot open {shown}: {e}"))?;
    if meta.is_dir() {
        return Err(format!("{shown} is a folder: open a file"));
    }
    if !meta.is_file() {
        // Before any util is started: one would wait for a pipe's writer or
        // read a device forever, and the in-process readers refuse too.
        return Err(format!("{shown} is not a regular file: a pipe, device or socket holds no bytes"));
    }
    let Ok(detect) = util("vju-detect") else {
        return fallback(path, "the detector util is not installed".into(), None).await;
    };
    let out = match detect.arg(&path).run(Some(Duration::from_secs(20))).await {
        Ok(out) => out,
        Err(e) => return fallback(path, format!("cannot run vju-detect: {e}"), None).await,
    };
    if out.timed_out {
        return refused(path, "the detector took too long (20 s)".into(), None).await;
    }
    if crashed(out.status) {
        return refused(path, format!("the detector crashed ({})", out.status), None).await;
    }
    let said = out.stdout.trim();
    if !out.status.success() || said.is_empty() {
        let why = failure(said, &out.stderr);
        return fallback(path, format!("cannot tell what it is: {why}"), None).await;
    }
    let detected: Detected = match aio::serde_json::from_str(said) {
        Ok(d) => d,
        Err(e) => return fallback(path, format!("the detector answered something odd: {e}"), None).await,
    };
    let Ok(util) = util(&detected.bin) else {
        return fallback(path, format!("the {} util is not installed", detected.bin), Some(detected)).await;
    };
    let out = match util.arg(&path).arg(&detected.format).run(Some(Duration::from_secs(60))).await {
        Ok(out) => out,
        Err(e) => return fallback(path, format!("cannot run {}: {e}", detected.bin), Some(detected)).await,
    };
    if out.timed_out {
        return refused(path, format!("{} took too long (60 s)", detected.bin), Some(detected)).await;
    }
    if crashed(out.status) {
        return refused(path, format!("{} crashed ({})", detected.bin, out.status), Some(detected)).await;
    }
    let said = out.stdout.trim();
    if !out.status.success() || said.is_empty() {
        let why = failure(said, &out.stderr);
        return fallback(path, format!("{} could not read it: {why}", detected.bin), Some(detected)).await;
    }
    let mut doc: Doc = match aio::serde_json::from_str(said) {
        Ok(doc) => doc,
        Err(e) => return fallback(path, format!("the reader answered something odd: {e}"), Some(detected)).await,
    };
    // The util's own notes stand; the detector's verdict on the name is added
    // first, so a PNG named .txt says so where a person looks.
    if let Some(m) = &detected.mismatch {
        doc.notes.insert(0, m.clone());
    }
    doc.meta.insert(0, vju_doc::Meta::new("detected", format!("{} ({})", detected.label, detected.why)));
    doc.meta.insert(1, vju_doc::Meta::new("confidence", detected.sure.clone()));
    let _ = with_preview(&mut doc, &path).await;
    Ok(Read { doc })
}

/// Whether a util was ended by the system (out of stack or memory, a bad
/// access), not by its own word: a signal, or Windows' code for one.
#[cfg(not(target_os = "android"))]
fn crashed(status: std::process::ExitStatus) -> bool {
    status.code().is_none_or(|c| !(0..=255).contains(&c))
}

/// A file no util read: the same readers in this process when the utils
/// are missing (a fresh `ax dev` builds the window alone) or one failed;
/// failing that, [`refused`].
#[cfg(not(target_os = "android"))]
async fn fallback(path: String, why: String, detected: Option<Detected>) -> Result<Read, String> {
    // The readers' own code, in this process: no util means no reason not
    // to read, and a util that crashed may still be proven wrong here.
    let p = path.clone();
    if let Ok(Ok(mut doc)) = aio::effect::blocking("vju: read", move |_| vju_readers::inline::read_path(&p)).await {
        doc.notes.insert(0, format!("read in this process ({why})"));
        let _ = with_preview(&mut doc, &path).await;
        return Ok(Read { doc });
    }
    refused(path, why, detected).await
}

/// A file whose reader refused it: what its name says it is, why, and its
/// own bytes.
#[cfg(not(target_os = "android"))]
async fn refused(path: String, why: String, detected: Option<Detected>) -> Result<Read, String> {
    // No bytes either: the file's own open-or-read failure is the reason —
    // the true one, not a util's confusion framed around it.
    let body = own_bytes(&path).await?;
    let secret = detected.as_ref().is_some_and(|d| may_hold_secret(&d.format));
    let fmt = detected
        .as_ref()
        .and_then(|d| vju_doc::registry::by_id(&d.format))
        .or_else(|| Path::new(&path).extension().and_then(|e| vju_doc::registry::by_ext(&e.to_string_lossy())));
    let mut doc = match fmt {
        Some(f) => f.doc(Path::new(&path)),
        None => Doc::new(Path::new(&path), "bin", "bin", "application/octet-stream"),
    };
    doc.summary = format!("{} · not shown", fmt.map(|f| f.label()).unwrap_or("File"));
    doc.meta.push(vju_doc::Meta::new("size", vju_doc::human_size(doc.size)));
    if let Some(d) = detected {
        doc.meta.push(vju_doc::Meta::new("detected", format!("{} ({})", d.label, d.why)));
        doc.meta.push(vju_doc::Meta::new("confidence", d.sure));
    }
    doc.notes.push(format!("its reader could not show it: {why}"));
    doc.body = vju_doc::Body::Unsupported { why, preview: (!secret).then(|| Box::new(body)) };
    if secret {
        doc.notes.push(vju_doc::registry::SECRET.into());
    }
    Ok(Read { doc })
}

/// Whether a file of `format` may be a private key.
fn may_hold_secret(format: &str) -> bool {
    vju_doc::registry::by_id(format).is_some_and(|f| f.may_hold_secret())
}

/// Fill a refusal's preview with the file's own bytes (text or hexdump):
/// every file shows something, even when its reader has no picture of it.
async fn with_preview(doc: &mut Doc, path: &str) -> Option<()> {
    let needs = matches!(&doc.body, vju_doc::Body::Unsupported { preview: None, .. });
    if !needs {
        return Some(());
    }
    if may_hold_secret(&doc.format) {
        doc.notes.push(vju_doc::registry::SECRET.into());
        return Some(());
    }
    if let Ok(body) = own_bytes(path).await
        && let vju_doc::Body::Unsupported { preview, .. } = &mut doc.body
    {
        *preview = Some(Box::new(body));
    }
    Some(())
}

/// The file's first [`vju_doc::schema::TEXT_CAP`] bytes as the source
/// view shows them: text, else a hexdump. The error is the file's own
/// open-or-read failure: the true reason, in the window's words.
#[cfg(not(target_os = "android"))]
async fn own_bytes(path: &str) -> Result<vju_doc::Body, String> {
    let p = path.to_string();
    aio::effect::blocking("vju: source", move |_| {
        use std::io::Read as _;
        let shown = vju_doc::clip(&Path::new(&p).display().to_string(), 200);
        let f = std::fs::File::open(&p).map_err(|e| format!("cannot open {shown}: {e}"))?;
        let total = f.metadata().ok().map(|m| m.len()).unwrap_or(0);
        let mut head = Vec::new();
        f.take(vju_doc::schema::TEXT_CAP as u64)
            .read_to_end(&mut head)
            .map_err(|e| format!("cannot read {shown}: {e}"))?;
        Ok(vju_doc::source::source(&head, total))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// [`read`] on Android: an APK holds the library, never the utils, so the
/// readers' own code reads the file in this process (the system picker
/// copies it into a real folder). Same document, same views.
#[cfg(target_os = "android")]
pub async fn read(path: String) -> Result<Read, String> {
    aio::effect::blocking("vju: read", move |_| vju_readers::inline::read_path(&path).map(|doc| Read { doc }))
        .await
        .map_err(|e| e.to_string())?
}

/// The file's own bytes as the source view shows them: its first
/// [`vju_doc::schema::TEXT_CAP`] bytes, read here (no util: reading bytes
/// is not parsing them).
pub async fn source(path: String) -> Result<vju_doc::Body, String> {
    // The same guard as the content read: `s` on a pipe or a device must
    // say why, not wait for bytes that cannot come.
    let probe = path.clone();
    let shown = vju_doc::clip(&path, 200);
    let meta = aio::effect::blocking("vju: stat", move |_| std::fs::metadata(&probe))
        .await
        .map_err(|e| format!("cannot open {shown}: {e}"))?
        .map_err(|e| format!("cannot open {shown}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{shown} is not a regular file: a pipe, device or socket holds no bytes"));
    }
    aio::effect::blocking("vju: source", move |_| {
        use std::io::Read as _;
        let f = std::fs::File::open(&path).map_err(|e| format!("cannot open {shown}: {e}"))?;
        let total = f.metadata().map(|m| m.len()).unwrap_or(0);
        let mut head = Vec::new();
        f.take(vju_doc::schema::TEXT_CAP as u64)
            .read_to_end(&mut head)
            .map_err(|e| format!("cannot read {shown}: {e}"))?;
        Ok(vju_doc::source::source(&head, total))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A failed util's message: its `{"error": …}` on stdout, else stderr.
/// The reason is a field: whatever the util said, it is bounded.
#[cfg(not(target_os = "android"))]
fn failure(stdout: &str, stderr: &str) -> String {
    let why = if let Some(e) = aio::serde_json::from_str::<aio::serde_json::Value>(stdout)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
    {
        e
    } else {
        let err = stderr.trim();
        if !err.is_empty() {
            err.lines().last().unwrap_or(err).to_string()
        } else if stdout.is_empty() {
            "it said nothing".into()
        } else {
            stdout.to_string()
        }
    };
    vju_doc::clip(&why, vju_doc::schema::FIELD_CAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_util_that_failed_says_why() {
        assert_eq!(failure(r#"{"error":"not JSON: eof"}"#, ""), "not JSON: eof");
        assert_eq!(failure("", "boom\nand the reason"), "and the reason");
        assert_eq!(failure("", ""), "it said nothing");
    }

    #[test]
    fn the_utils_are_found_beside_the_app_or_above_a_test_binary() {
        let dir = std::env::temp_dir().join(format!("vju-beside-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(beside(&dir.join("vju")), None);
        std::fs::write(dir.join(if cfg!(windows) { "vju-detect.exe" } else { "vju-detect" }), "").unwrap();
        assert_eq!(beside(&dir.join("vju")), Some(dir.clone()));
        assert_eq!(beside(&dir.join("build/vju/0123/out/view-0123")), Some(dir.clone()));
        _ = std::fs::remove_dir_all(&dir);
    }

    /// When no util answers (a fresh `ax dev`, a missing one), the same
    /// readers read the file in this process: it still opens.
    #[test]
    fn a_failed_util_still_opens_in_process() {
        let dir = std::env::temp_dir().join(format!("vju-fallback-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("shape.dxf");
        std::fs::write(&p, "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n10\n21\n10\n0\nENDSEC\n0\nEOF\n")
            .unwrap();
        let read = aio::rt().block_on(fallback(p.to_string_lossy().into_owned(), "no util".into(), None));
        let read = read.expect("the file opens in-process");
        assert!(matches!(read.doc.body, vju_doc::Body::Image { .. }), "{:?}", read.doc.body);
        assert!(read.doc.notes.iter().any(|n| n.contains("read in this process")), "{:?}", read.doc.notes);
        _ = std::fs::remove_dir_all(&dir);
    }

    /// A util the system ended is not run again in this process: the file's
    /// own bytes are shown, with the reason.
    #[cfg(unix)]
    #[test]
    fn a_crashed_util_shows_the_files_own_bytes() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::ExitStatus;
        assert!(crashed(ExitStatus::from_raw(11)), "SIGSEGV");
        assert!(!crashed(ExitStatus::from_raw(1 << 8)), "a refusal is exit 1");
        let p = std::env::temp_dir().join(format!("vju-crashed-{}.json", std::process::id()));
        std::fs::write(&p, "{}").unwrap();
        let read = aio::rt().block_on(refused(p.to_string_lossy().into_owned(), "it crashed".into(), None)).unwrap();
        _ = std::fs::remove_file(&p);
        let vju_doc::Body::Unsupported { why, preview: Some(preview) } = read.doc.body else { panic!("no preview") };
        assert!(why == "it crashed" && matches!(*preview, vju_doc::Body::Text { ref text, .. } if text == "{}"));
    }

    /// A pipe, a device or a socket never opens — and never waits: the
    /// window is told why instead of hanging on a read that cannot finish.
    #[cfg(unix)]
    #[test]
    fn a_device_is_refused_not_waited_on() {
        let err = aio::rt().block_on(read("/dev/null".into())).unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");
        let err = aio::rt().block_on(source("/dev/null".into())).unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");
    }

    /// A file nobody may read refuses with its own true reason — not a
    /// util's confusion framed around it, and never a wait.
    #[cfg(unix)]
    #[test]
    fn a_file_without_read_permission_says_why() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("vju-noread-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("secret.txt");
        std::fs::write(&p, b"hidden\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
        let err = aio::rt().block_on(read(p.to_string_lossy().into_owned())).unwrap_err();
        assert!(err.contains("Permission denied"), "{err}");
        assert!(err.contains("secret.txt"), "{err}");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        _ = std::fs::remove_dir_all(&dir);
    }

    /// A link that leads to itself never opens: the probe says why, and no
    /// util is started on a path that cannot be resolved.
    #[cfg(unix)]
    #[test]
    fn a_symlink_loop_says_why() {
        let dir = std::env::temp_dir().join(format!("vju-loop-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("loop.md");
        std::os::unix::fs::symlink(&p, &p).unwrap();
        let err = aio::rt().block_on(read(p.to_string_lossy().into_owned())).unwrap_err();
        assert!(err.contains("cannot open"), "{err}");
        _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder says so, in the window's own words.
    #[test]
    fn a_folder_says_so() {
        let dir = std::env::temp_dir().to_string_lossy().into_owned();
        let err = aio::rt().block_on(read(dir)).unwrap_err();
        assert!(err.contains("folder"), "{err}");
    }

    /// A path longer than any file can have — a dragged wall of text — is
    /// refused with the file system's own reason, and the sentence the
    /// window is told is bounded: the path's head and tail, never its
    /// whole length, so the problem view stays a problem view.
    #[cfg(unix)]
    #[test]
    fn a_wall_of_a_path_is_refused_with_a_bounded_reason() {
        let long = format!("/{}", "a".repeat(100_000));
        let err = aio::rt().block_on(read(long.clone())).unwrap_err();
        assert!(err.chars().count() < 400, "the reason is bounded: {}", err.chars().count());
        assert!(err.starts_with("cannot open /aaa"), "{err}");
        assert!(err.contains("File name too long"), "the file system's own reason: {err}");
        let err = aio::rt().block_on(source(long)).unwrap_err();
        assert!(err.chars().count() < 400 && err.contains("File name too long"), "{err}");
    }
}
