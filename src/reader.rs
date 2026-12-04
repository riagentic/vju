//! Running the utils: where their binaries are, and how a file becomes a
//! document. On a desktop every read is one `view-detect` process and one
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
use view_doc::Doc;

/// What `view-detect` answered.
#[cfg(not(target_os = "android"))]
#[derive(Clone, Debug, Deserialize)]
#[serde(crate = "aio::serde")]
pub struct Detected {
    pub format: String,
    pub label: String,
    /// The util that read it (`view-read-img`).
    pub bin: String,
    pub sure: String,
    pub why: String,
    #[serde(default)]
    pub mismatch: Option<String>,
}

/// The folder util binaries are found in: `VIEW_READERS` when set (a
/// release bundle's `readers/`), else beside this app's own executable.
#[cfg(not(target_os = "android"))]
pub fn tools_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("VIEW_READERS") {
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
    let name = if cfg!(windows) { "view-detect.exe" } else { "view-detect" };
    dir.join(name).is_file()
}

/// The util `bin`'s path, or why it is missing.
#[cfg(not(target_os = "android"))]
pub fn tool(bin: &str) -> Result<PathBuf, String> {
    let dir = tools_dir().ok_or_else(|| {
        "the reader utils are not installed beside this app: build them with `cargo build -p view-app` \
         (or set VIEW_READERS to the folder holding view-detect and view-read-*)"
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
#[cfg(not(target_os = "android"))]
pub async fn read(path: String) -> Result<Read, String> {
    // On the blocking pool, so the read does not hold the runtime's thread.
    let probe = path.clone();
    let said = aio::effect::blocking("view: stat", move |_| std::fs::metadata(&probe))
        .await
        .map_err(|e| format!("cannot open {path}: {e}"))?;
    let meta = said.map_err(|e| format!("cannot open {path}: {e}"))?;
    if meta.is_dir() {
        return Err(format!("{path} is a folder: open a file"));
    }
    let detect = tool("view-detect")?;
    let out = aio::process::Command::new(&detect)
        .arg(&path)
        .run(Some(Duration::from_secs(20)))
        .await
        .map_err(|e| format!("cannot run view-detect: {e}"))?;
    if out.timed_out {
        return Err("the detector took too long (20 s)".into());
    }
    let said = out.stdout.trim();
    if !out.status.success() || said.is_empty() {
        let why = failure(said, &out.stderr);
        return Err(format!("cannot tell what {path} is: {why}"));
    }
    let detected: Detected = aio::serde_json::from_str(said)
        .map_err(|e| format!("the detector answered something odd: {e}: {said:.300}"))?;
    let util = tool(&detected.bin)?;
    let out = aio::process::Command::new(&util)
        .arg(&path)
        .arg(&detected.format)
        .run(Some(Duration::from_secs(60)))
        .await
        .map_err(|e| format!("cannot run {}: {e}", detected.bin))?;
    if out.timed_out {
        return Err(format!("{} took too long (60 s)", detected.bin));
    }
    let said = out.stdout.trim();
    if !out.status.success() || said.is_empty() {
        let why = failure(said, &out.stderr);
        return Err(format!("{} could not read it: {why}", detected.bin));
    }
    let mut doc: Doc =
        aio::serde_json::from_str(said).map_err(|e| format!("the reader answered something odd: {e}"))?;
    // The util's own notes stand; the detector's verdict on the name is added
    // first, so a PNG named .txt says so where a person looks.
    if let Some(m) = &detected.mismatch {
        doc.notes.insert(0, m.clone());
    }
    doc.meta.insert(0, view_doc::Meta::new("detected", format!("{} ({})", detected.label, detected.why)));
    doc.meta.insert(1, view_doc::Meta::new("confidence", detected.sure.clone()));
    Ok(Read { doc })
}

/// [`read`] on Android: an APK holds the library, never the utils, so the
/// readers' own code reads the file in this process (the system picker
/// copies it into a real folder). Same document, same views.
#[cfg(target_os = "android")]
pub async fn read(path: String) -> Result<Read, String> {
    aio::effect::blocking("view: read", move |_| view_readers::inline::read_path(&path).map(|doc| Read { doc }))
        .await
        .map_err(|e| e.to_string())?
}

/// The file's own bytes as the source view shows them: its first
/// [`view_doc::schema::TEXT_CAP`] bytes, read here (no util: reading bytes
/// is not parsing them).
pub async fn source(path: String) -> Result<view_doc::Body, String> {
    aio::effect::blocking("view: source", move |_| {
        use std::io::Read as _;
        let f = std::fs::File::open(&path).map_err(|e| format!("cannot open {path}: {e}"))?;
        let total = f.metadata().map(|m| m.len()).unwrap_or(0);
        let mut head = Vec::new();
        f.take(view_doc::schema::TEXT_CAP as u64)
            .read_to_end(&mut head)
            .map_err(|e| format!("cannot read {path}: {e}"))?;
        Ok(view_doc::source::source(&head, total))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A failed util's message: its `{"error": …}` on stdout, else stderr.
#[cfg(not(target_os = "android"))]
fn failure(stdout: &str, stderr: &str) -> String {
    if let Some(e) = aio::serde_json::from_str::<aio::serde_json::Value>(stdout)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
    {
        return e;
    }
    let err = stderr.trim();
    if !err.is_empty() {
        return err.lines().last().unwrap_or(err).to_string();
    }
    if stdout.is_empty() { "it said nothing".into() } else { stdout.to_string() }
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
        let dir = std::env::temp_dir().join(format!("view-beside-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(beside(&dir.join("view")), None);
        std::fs::write(dir.join(if cfg!(windows) { "view-detect.exe" } else { "view-detect" }), "").unwrap();
        assert_eq!(beside(&dir.join("view")), Some(dir.clone()));
        assert_eq!(beside(&dir.join("build/view/0123/out/view-0123")), Some(dir.clone()));
        _ = std::fs::remove_dir_all(&dir);
    }
}
