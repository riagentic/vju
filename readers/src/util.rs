//! Helpers the readers share: sizes, text decoding, hexdumps, escaping,
//! and the head of a file a reader will not load whole.

use std::path::Path;
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
use std::time::{Duration, Instant};
pub use vju_doc::source::{cap_text, decode, fit, hexdump, lf, whole};

/// `n` bytes as a person reads them: `512 B`, `3.4 KB`, `1.2 MB`.
pub fn size(n: u64) -> String {
    crate::schema::human_size(n)
}

/// Milliseconds as `1:02` (or `3.250 s` under a minute).
pub fn duration(ms: u64) -> String {
    crate::schema::duration(ms)
}

/// A count and its noun, plural only when the count asks for it:
/// `counted(1, "entry", "entries")` is `1 entry`, `counted(3, …)` is
/// `3 entries`. Irregular plurals (`vertex`/`vertices`) need both forms.
pub fn counted(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// `aio://app/file/<abs path>`: the URL the window serves a local file
/// at (its own origin only), escaped so spaces and `#` survive. On Android
/// the page's origin is `https://app.invalid` (a reserved name), and the
/// WebView serves images from there: the same path, another origin.
pub fn file_url(abs: &str) -> String {
    let mut out = String::from(if cfg!(target_os = "android") { "https://app.invalid/file" } else { "aio://app/file" });
    let abs = if cfg!(windows) { abs.replace('\\', "/") } else { abs.to_string() };
    if !abs.starts_with('/') {
        out.push('/');
    }
    for b in abs.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// An outside tool, by the first of its `names` that is installed; with
/// none, its first name, which then says it cannot be run.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
pub fn tool(names: &[&str]) -> std::process::Command {
    find_tool(names).map_or_else(|| std::process::Command::new(names[0]), std::process::Command::new)
}

/// Where the first installed of `names` is: on `PATH`, or where its
/// installer puts it without a word to `PATH`. A Mac app opened in the
/// Finder is not told of Homebrew's folders; on Windows 7-Zip and
/// Ghostscript stay in their own.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
pub fn find_tool(names: &[&str]) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<_> = std::env::split_paths(&path).filter(|d| d.is_absolute()).collect();
    if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(Into::into));
    }
    if cfg!(windows)
        && let Some(programs) = std::env::var_os("ProgramFiles").map(std::path::PathBuf::from)
    {
        dirs.push(programs.join("7-Zip"));
        // One folder a version (`gs\gs10.04.0\bin`).
        let versions = std::fs::read_dir(programs.join("gs")).into_iter().flatten().flatten();
        dirs.extend(versions.map(|v| v.path().join("bin")));
    }
    let file = |n: &&str| format!("{n}{}", std::env::consts::EXE_SUFFIX);
    names.iter().map(file).find_map(|f| dirs.iter().map(|d| d.join(&f)).find(|p| p.is_file()))
}

/// The text behind a byte order mark, as UTF-8 without one; `None` when
/// there is no mark, or no text behind it.
pub fn unmarked(bytes: &[u8]) -> Option<Vec<u8>> {
    let text = match bytes {
        [0xef, 0xbb, 0xbf, rest @ ..] => rest.to_vec(),
        // Whole code units: a head may be cut inside one.
        [0xff, 0xfe, ..] | [0xfe, 0xff, ..] => decode(&bytes[..bytes.len() & !1]).0.into_bytes(),
        _ => return None,
    };
    (!text.is_empty() && !text.starts_with(b"\xef\xbb\xbf") && vju_doc::source::is_text(&text)).then_some(text)
}

/// What a person types after a `data:` URL of `mime`.
pub fn data_url(mime: &str, bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(4 * bytes.len().div_ceil(3) + mime.len() + 8);
    out.push_str("data:");
    out.push_str(mime);
    out.push_str(";base64,");
    for c in bytes.chunks(3) {
        let n =
            (c[0] as u32) << 16 | (c.get(1).copied().unwrap_or(0) as u32) << 8 | c.get(2).copied().unwrap_or(0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// The bytes a reader works from: the whole file when it is `cap` or
/// smaller, else its first `cap` bytes cut at a character boundary, so
/// decoding never sees a split one. A file past [`crate::PARSE_CAP`] goes
/// to [`crate::read_file`], which refuses it by its size alone.
pub fn head(path: &Path, size: u64, cap: usize) -> Result<Vec<u8>, String> {
    if size <= cap as u64 || size > crate::PARSE_CAP {
        return crate::read_file(path);
    }
    use std::io::Read as _;
    let f = std::fs::File::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut buf = Vec::with_capacity(cap);
    f.take(cap as u64).read_to_end(&mut buf).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    buf.truncate(whole(&buf).len());
    Ok(buf)
}

/// The most one in-process decompression may produce: a bomb — a few KB
/// that claim gigabytes — is refused here, never loaded.
pub const EXPAND_CAP: u64 = 512 * 1024 * 1024;

/// Decode `src` to its end, but never past [`EXPAND_CAP`]: whatever would
/// expand further is refused with a reason, never loaded.
pub fn expand<R: std::io::Read>(src: R, what: &str) -> Result<Vec<u8>, String> {
    expand_to(src, what, EXPAND_CAP)
}

fn expand_to<R: std::io::Read>(src: R, what: &str, cap: u64) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut out = Vec::new();
    src.take(cap.saturating_add(1)).read_to_end(&mut out).map_err(|e| format!("{what}: {e}"))?;
    if out.len() as u64 > cap {
        return Err(too_big(what, cap));
    }
    Ok(out)
}

/// The reason a decompression past `cap` is refused.
pub(crate) fn too_big(what: &str, cap: u64) -> String {
    format!("{what}: it would expand past the {} cap — a bomb, or far too large to open", size(cap))
}

/// A `Write` sink that refuses to take more than `cap` bytes in all: the
/// push-side twin of [`expand`], for a decoder that writes its output
/// (like lzma-rs) rather than being read from.
pub struct Capped<W: std::io::Write> {
    inner: W,
    left: u64,
    exceeded: bool,
}

impl<W: std::io::Write> Capped<W> {
    /// A sink over `inner` that takes at most `cap` bytes.
    pub fn new(inner: W, cap: u64) -> Self {
        Self { inner, left: cap, exceeded: false }
    }

    /// Whether a write was refused because the cap was reached.
    pub fn exceeded(&self) -> bool {
        self.exceeded
    }
}

impl<W: std::io::Write> std::io::Write for Capped<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = buf.len() as u64;
        if n > self.left {
            self.exceeded = true;
            return Err(std::io::Error::other("the expansion cap is reached"));
        }
        self.left -= n;
        self.inner.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Keep a cache to its owner: what it holds is the person's own pages,
/// decoded for the window, and a cache folder in `/tmp` or a shared cache
/// home is no place for them to be readable. Best-effort — a cache that
/// cannot be made private is still a cache, only not sealed.
#[cfg(unix)]
pub fn private(path: &Path, dir: bool) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(if dir { 0o700 } else { 0o600 }));
}

#[cfg(not(unix))]
pub fn private(_path: &Path, _dir: bool) {}

/// The person's own folder for what the readers make of kind `name`,
/// made when missing and closed to others: `$XDG_CACHE_HOME/vju/<name>`
/// (`%LOCALAPPDATA%` on Windows). Never the shared temp folder while there
/// is a home: a folder another user made there first is theirs to read.
pub fn cache_dir(name: &str) -> std::path::PathBuf {
    let var = |v: &str| std::env::var_os(v).map(std::path::PathBuf::from).filter(|p| p.is_absolute());
    let base = if cfg!(test) {
        None // a test never writes into the person's cache
    } else if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        // aio-ok(paths): a released util's cache; readers link no aio runtime to ask for a home.
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))
    };
    let dir = base.unwrap_or_else(std::env::temp_dir).join("vju").join(name);
    if std::fs::create_dir_all(&dir).is_ok() {
        private(&dir, true);
    }
    dir
}

/// Keep `dir` under `max` bytes: its oldest entries go first, never `keep`
/// (a file, or a folder holding it). An entry is a file, or a folder
/// counted by what it holds inside and as recent as its newest file.
pub fn prune_dir(dir: &Path, max: u64, keep: Option<&Path>) {
    use std::time::SystemTime;
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut items: Vec<(SystemTime, u64, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let md = e.metadata().ok()?;
            let at = |m: &std::fs::Metadata| m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let (n, t) = if md.is_dir() {
                let mut sum = 0u64;
                let mut newest: Option<SystemTime> = None;
                for i in
                    std::fs::read_dir(&path).ok()?.flatten().filter_map(|i| i.metadata().ok()).filter(|m| m.is_file())
                {
                    sum += i.len();
                    let at_i = at(&i);
                    newest = Some(newest.map_or(at_i, |n| n.max(at_i)));
                }
                (sum, newest.unwrap_or_else(|| at(&md)))
            } else if md.is_file() {
                (md.len(), at(&md))
            } else {
                return None;
            };
            Some((t, n, path))
        })
        .collect();
    let mut total: u64 = items.iter().map(|(_, n, _)| n).sum();
    if total <= max {
        return;
    }
    items.sort_by_key(|(t, ..)| *t);
    for (_, n, path) in items {
        if total <= max {
            break;
        }
        if keep.is_some_and(|k| path == k || (path.is_dir() && k.starts_with(&path))) {
            continue;
        }
        let removed =
            if path.is_dir() { std::fs::remove_dir_all(&path).is_ok() } else { std::fs::remove_file(&path).is_ok() };
        if removed {
            total = total.saturating_sub(n);
        }
    }
}

/// Run an external tool to its end, or stop it at `deadline`. The tool's
/// stdout and stderr are left as the caller set them (null, file, or pipe);
/// this only manages the timeout and cleanup.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
pub fn run_with_timeout(
    mut cmd: std::process::Command,
    deadline: Instant,
    budget: Duration,
    tool: &str,
) -> Result<std::process::ExitStatus, String> {
    let mut child = cmd.spawn().map_err(|e| format!("cannot run {tool}: {e}"))?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("cannot wait for {tool}: {e}"));
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{tool} took longer than {} s", budget.as_secs().max(1)));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The most one tool's answer may say: a listing or a text dump of a
/// pathological file stops here, so neither memory nor `/tmp` fills.
pub const TOOL_CAP: usize = 8 * 1024 * 1024;

/// Run a tool whose stdout is the file `log`, to its end or until
/// `deadline`. Its answer is read up to `cap` bytes — cut back to the last
/// whole line, so a cut never lands inside a character — and `log` is
/// removed whatever happened: a tool stopped at its deadline leaves nothing
/// behind, and a verbose one cannot fill memory or `/tmp`.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
pub fn run_logged(
    cmd: std::process::Command,
    deadline: Instant,
    budget: Duration,
    tool: &str,
    log: &Path,
    cap: usize,
) -> Result<String, String> {
    let outcome = run_with_timeout(cmd, deadline, budget, tool);
    let text = match outcome {
        Ok(status) if status.success() => read_whole_lines(log, cap),
        Ok(status) => Err(format!("{tool} exited with {status}")),
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_file(log);
    text
}

/// The first `cap` bytes of `path` as text, cut back to the last whole
/// line: half a line or a split character never reaches the reader.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
fn read_whole_lines(path: &Path, cap: usize) -> Result<String, String> {
    use std::io::Read as _;
    let f = std::fs::File::open(path).map_err(|e| format!("cannot read the tool's output: {e}"))?;
    let mut buf = Vec::new();
    f.take(cap as u64).read_to_end(&mut buf).map_err(|e| format!("cannot read the tool's output: {e}"))?;
    if let Some(at) = buf.iter().rposition(|b| *b == b'\n') {
        buf.truncate(at + 1);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// The bytes a base64 string holds (`data:` URLs, inline blobs).
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut acc = 0u32;
    let mut n = 0u32;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\n' | b'\r' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
            acc &= (1 << n) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_a_person_says_them() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(512), "512 B");
        assert_eq!(size(3 * 1024), "3.0 KB");
        assert_eq!(size(1_572_864), "1.5 MB");
    }

    #[test]
    fn counts_carry_their_noun_in_the_right_form() {
        assert_eq!(counted(1, "entry", "entries"), "1 entry");
        assert_eq!(counted(2, "entry", "entries"), "2 entries");
        assert_eq!(counted(0, "page", "pages"), "0 pages");
        assert_eq!(counted(3, "vertex", "vertices"), "3 vertices");
    }

    #[test]
    fn data_urls_round_trip() {
        let u = data_url("image/png", b"\x89PNG\r\n\x1a\n");
        assert!(u.starts_with("data:image/png;base64,"));
        let b64 = u.split_once("base64,").unwrap().1;
        assert_eq!(unbase64(b64).unwrap(), b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn expand_passes_what_fits_and_refuses_what_bombs() {
        // A stream under its cap comes through whole; the shipped cap lets
        // any real file's stream through, too.
        assert_eq!(expand(std::io::Cursor::new(b"hi"), "test").unwrap(), b"hi");
        assert_eq!(expand_to(std::io::Cursor::new(vec![7u8; 2048]), "test", 4096).unwrap().len(), 2048);
        assert_eq!(expand_to(std::io::Cursor::new(vec![0u8; 1024]), "test", 1024).unwrap().len(), 1024);
        // An endless stream — the shape of a bomb — stops at the cap and
        // is refused with a reason.
        let err = expand_to(std::io::repeat(0), "deflate", 1024).unwrap_err();
        assert!(err.contains("would expand past the 1.0 KB cap"), "{err}");
    }

    #[test]
    fn a_capped_sink_takes_up_to_its_cap_and_says_so() {
        use std::io::Write as _;
        let mut out = Vec::new();
        {
            let mut sink = Capped::new(&mut out, 8);
            assert!(!sink.exceeded());
            sink.write_all(b"12345678").unwrap();
            assert!(sink.write_all(b"9").is_err());
            assert!(sink.exceeded(), "the refusal is told apart from a decode error");
        }
        assert_eq!(out, b"12345678");
    }

    /// A line of this system's own shell.
    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    fn shell(unix: &str, windows: &str) -> std::process::Command {
        let (program, flag, line) = if cfg!(windows) { ("cmd", "/C", windows) } else { ("sh", "-c", unix) };
        let mut cmd = std::process::Command::new(program);
        cmd.args([flag, line]);
        cmd
    }

    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    #[test]
    fn a_tool_is_found_by_the_first_name_installed() {
        let name = if cfg!(windows) { "cmd" } else { "sh" };
        let at = find_tool(&["vju-no-such-tool", name]).unwrap();
        assert!(at.is_absolute() && at.file_stem().is_some_and(|s| s == name), "{}", at.display());
        assert_eq!(find_tool(&["vju-no-such-tool"]), None);
        assert_eq!(tool(&["vju-no-such-tool"]).get_program(), "vju-no-such-tool");
    }

    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    #[test]
    fn run_with_timeout_stops_a_hanging_tool() {
        use std::time::{Duration, Instant};
        // A tool that takes 10 s; a 1 s deadline should stop it.
        let deadline = Instant::now() + Duration::from_secs(1);
        let budget = Duration::from_secs(1);
        let mut cmd = shell("sleep 10", "ping -n 11 127.0.0.1");
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
        let result = run_with_timeout(cmd, deadline, budget, "sleep");
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("took longer than"));
    }

    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    #[test]
    fn run_with_timeout_lets_a_quick_tool_finish() {
        use std::time::{Duration, Instant};
        // One that exits at once; a 5 s deadline should let it finish.
        let deadline = Instant::now() + Duration::from_secs(5);
        let budget = Duration::from_secs(5);
        let mut cmd = shell("exit 0", "exit 0");
        cmd.stdin(std::process::Stdio::null());
        let result = run_with_timeout(cmd, deadline, budget, "true");
        assert!(result.is_ok());
        assert!(result.unwrap().success());
    }

    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    fn prune_test_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vju-prune-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An entry made `age` ago, so the eviction order is the making order.
    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    fn aged(path: &std::path::Path, bytes: usize, age: std::time::Duration) {
        std::fs::write(path, vec![7u8; bytes]).unwrap();
        let t = std::time::SystemTime::now().checked_sub(age).unwrap();
        // Windows changes a file's times only through a handle that may write.
        let file = std::fs::File::options().append(true).open(path).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(t)).unwrap();
    }

    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    #[test]
    fn pruning_keeps_the_newest_and_what_is_asked_to_be_kept() {
        let dir = prune_test_dir("flat");
        aged(&dir.join("old.bin"), 100, std::time::Duration::from_secs(30));
        aged(&dir.join("mid.bin"), 100, std::time::Duration::from_secs(20));
        aged(&dir.join("new.bin"), 100, std::time::Duration::from_secs(10));
        // 300 bytes under a 250 cap: the oldest goes, the rest stay.
        prune_dir(&dir, 250, None);
        assert!(!dir.join("old.bin").exists(), "the oldest entry is what goes");
        assert!(dir.join("mid.bin").exists());
        assert!(dir.join("new.bin").exists());
        // Same again, but the oldest is the one to keep: it stays, the next
        // oldest goes instead.
        aged(&dir.join("old.bin"), 100, std::time::Duration::from_secs(30));
        prune_dir(&dir, 250, Some(&dir.join("old.bin")));
        assert!(dir.join("old.bin").exists(), "what is kept is never evicted");
        assert!(!dir.join("mid.bin").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    #[test]
    fn pruning_counts_a_folder_by_what_it_holds_and_removes_it_whole() {
        let dir = prune_test_dir("nested");
        let old = dir.join("aaaa");
        std::fs::create_dir(&old).unwrap();
        aged(&old.join("p1.png"), 100, std::time::Duration::from_secs(30));
        aged(&old.join("p2.png"), 100, std::time::Duration::from_secs(30));
        aged(&dir.join("z9.png"), 100, std::time::Duration::from_secs(10));
        // 300 bytes under a 250 cap: the oldest folder goes, whole.
        prune_dir(&dir, 250, None);
        assert!(!old.exists(), "the folder is removed with what it holds");
        assert!(dir.join("z9.png").exists());
        // A folder holding the kept file is never removed, even the oldest.
        let old2 = dir.join("bbbb");
        std::fs::create_dir(&old2).unwrap();
        aged(&old2.join("q1.png"), 100, std::time::Duration::from_secs(30));
        prune_dir(&dir, 150, Some(&old2.join("q1.png")));
        assert!(old2.join("q1.png").exists(), "a folder holding the kept file stays");
        assert!(!dir.join("z9.png").exists(), "something newer is evicted instead");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(all(unix, not(target_arch = "wasm32"), not(target_os = "android"), test))]
    #[test]
    fn a_private_cache_is_readable_by_its_owner_alone() {
        let dir = prune_test_dir("private");
        private(&dir, true);
        let f = dir.join("page.png");
        std::fs::write(&f, b"x").unwrap();
        private(&f, false);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    fn logged_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vju-logged-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    #[test]
    fn run_logged_hears_only_its_share_and_leaves_no_log() {
        // 100 numbered lines; an 11-byte share is whole lines only.
        let dir = logged_dir("cap");
        let log = dir.join("tool.log");
        let mut cmd = shell("seq 1 100", "for /L %i in (1,1,100) do @echo %i");
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::fs::File::create(&log).unwrap());
        cmd.stderr(std::process::Stdio::null());
        let text =
            run_logged(cmd, Instant::now() + Duration::from_secs(5), Duration::from_secs(5), "seq", &log, 11).unwrap();
        // Windows ends a line in two bytes.
        assert_eq!(text, if cfg!(windows) { "1\r\n2\r\n3\r\n" } else { "1\n2\n3\n4\n5\n" });
        assert!(!log.exists(), "the log is removed once read");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    #[test]
    fn a_tool_stopped_at_its_deadline_leaves_no_log() {
        let dir = logged_dir("timeout");
        let log = dir.join("tool.log");
        // On Windows the tool itself, as every real one is started: a shell's
        // own child would outlive it, holding the log.
        let mut cmd = shell("echo half-written; sleep 5", "");
        if cfg!(windows) {
            cmd = std::process::Command::new("ping");
            cmd.args(["-n", "6", "127.0.0.1"]);
        }
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::fs::File::create(&log).unwrap());
        cmd.stderr(std::process::Stdio::null());
        let err =
            run_logged(cmd, Instant::now() + Duration::from_millis(300), Duration::from_secs(1), "slow", &log, 1024)
                .unwrap_err();
        assert!(err.contains("took longer than"), "{err}");
        assert!(!log.exists(), "a stopped tool leaves nothing behind");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    #[test]
    fn a_tool_that_fails_is_answered_with_its_exit_and_no_log() {
        let dir = logged_dir("fail");
        let log = dir.join("tool.log");
        let mut cmd = shell("exit 3", "exit 3");
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::fs::File::create(&log).unwrap());
        cmd.stderr(std::process::Stdio::null());
        let err = run_logged(cmd, Instant::now() + Duration::from_secs(5), Duration::from_secs(5), "no", &log, 1024)
            .unwrap_err();
        assert!(err.contains("exited with"), "{err}");
        assert!(!log.exists(), "a failed tool leaves nothing behind");
        std::fs::remove_dir_all(&dir).ok();
    }
}
