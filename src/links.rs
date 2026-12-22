//! Paths from outside the window: a drag, a launch.
//!
//! Both end in one place, `act!(open(path))`; what differs is only how the
//! path is spelled (a `file://` URL from a drag, an argument from the OS).

use vju_doc::source::percent_decode as decode;

/// A path on this machine from a drag (a `file://` URL or a plain path).
pub fn dropped(text: &str) -> Option<String> {
    let t = text.trim();
    if let Some(rest) = t.strip_prefix("file://") {
        // `file:///a/b` → `/a/b`; percent-escapes decode.
        let path = rest.strip_prefix("localhost").unwrap_or(rest);
        return Some(url_path(&decode(path), cfg!(windows)));
    }
    // A browser drags text as well as files: only a path looks like one.
    // Plain text stands literal — a terminal or an editor drags the name
    // as it is, and a file named `100%41.md` must stay reachable; only a
    // URL's escapes are guaranteed, and only those are decoded.
    let looks =
        t.starts_with('/') || t.starts_with("~/") || t.starts_with(r"\\") || (t.len() > 2 && t.as_bytes()[1] == b':');
    looks.then(|| home(t))
}

/// The path a `file://` URL's own names: on Windows `/C:/a` is `C:\a`, and
/// a host before the path (`server/share/a`) is a network share's.
fn url_path(path: &str, windows: bool) -> String {
    if !windows {
        return path.to_string();
    }
    let local = path.strip_prefix('/').filter(|p| p.as_bytes().get(1) == Some(&b':'));
    let path = local
        .map_or_else(|| if path.starts_with('/') { path.to_string() } else { format!("//{path}") }, str::to_string);
    path.replace('/', "\\")
}

/// `~/x` is the home folder's `x`: a dragged `~` names the person's home,
/// not a folder called `~` beside the app — and the test world's own, so a
/// test never reaches the person's files. With no home to find, the path
/// stands as it is — the open will say why it cannot.
#[cfg(not(target_arch = "wasm32"))]
fn home(path: &str) -> String {
    let Some(rest) = path.strip_prefix("~/") else { return path.to_string() };
    let h = aio::paths::user_home();
    if h.as_os_str().is_empty() {
        return path.to_string();
    }
    let mut p = h;
    p.push(rest);
    p.to_string_lossy().into_owned()
}

/// A browser tab knows no home folder: the path stands as it is.
#[cfg(target_arch = "wasm32")]
fn home(path: &str) -> String {
    path.to_string()
}

/// Where the window is served the picture `name` that the file at `file`
/// names by its path (escaped, perhaps with a `?query`). A browser tab
/// has no folder to look in.
pub fn beside(file: &str, name: &str) -> Option<String> {
    let folder = std::path::Path::new(file).parent().filter(|p| p.is_absolute())?;
    let name = decode(name.split(['?', '#']).next()?);
    (!name.is_empty()).then(|| vju_readers::util::file_url(&folder.join(name).to_string_lossy()))
}

/// The files this launch named, from its own arguments (the runtime took
/// its flags out: `Ask::app_args`). A URL is not a file. A browser tab has
/// no arguments: nothing is opened for it.
#[cfg(target_arch = "wasm32")]
pub fn launch_startup() -> Vec<String> {
    Vec::new()
}

/// [`launch_startup`], native.
#[cfg(not(target_arch = "wasm32"))]
pub fn launch_startup() -> Vec<String> {
    // A test's own process is no launch (`TestUi` runs in the test binary,
    // whose path is an argument to itself).
    if aio::paths::in_sandbox() {
        return Vec::new();
    }
    let me = std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned());
    let cwd = std::env::current_dir().unwrap_or_default();
    let args: Vec<String> = std::env::args().collect();
    aio::paths::Ask::app_args(&args)
        .into_iter()
        .filter(|a| Some(a) != me.as_ref())
        .filter_map(|a| launched(&cwd, &a))
        .collect()
}

/// The file a launch's argument names, from the folder it was typed in: a
/// path, or the `file://` URL a file manager's "Open with" hands over. A
/// flag or any other URL names none.
pub fn launched(cwd: &std::path::Path, arg: &str) -> Option<String> {
    if arg.starts_with("file://") {
        return dropped(arg);
    }
    (!arg.starts_with('-') && !arg.contains("://")).then(|| absolute(cwd, arg))
}

/// `arg` from the folder it was typed in: `vju a.png` names `<cwd>/a.png`
/// (the window serves and remembers absolute paths only).
pub fn absolute(cwd: &std::path::Path, arg: &str) -> String {
    let p = std::path::Path::new(arg);
    if p.is_absolute() { arg.to_string() } else { cwd.join(p).to_string_lossy().into_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An absolute folder on this system.
    const SRV: &str = if cfg!(windows) { "C:/srv" } else { "/srv" };

    fn own(path: &str) -> String {
        if cfg!(windows) { path.replace('/', "\\") } else { path.to_string() }
    }

    #[test]
    fn a_file_url_or_a_plain_path_is_a_file() {
        assert_eq!(dropped("file:///srv/a%20b.png"), Some(own("/srv/a b.png")));
        assert_eq!(dropped(" /srv/x.md ").as_deref(), Some("/srv/x.md"));
        assert_eq!(dropped("file:///tmp/é.md"), Some(own("/tmp/é.md")));
        assert_eq!(dropped(r"C:\a b.png").as_deref(), Some(r"C:\a b.png"));
        assert_eq!(dropped(r"\\server\share\a.png").as_deref(), Some(r"\\server\share\a.png"));
        assert_eq!(dropped("some words a browser dragged"), None);
    }

    /// Windows writes a drive or a server into the URL; elsewhere `/C:/a`
    /// is a path like any other.
    #[test]
    fn a_file_url_names_a_windows_drive_or_a_share() {
        assert_eq!(url_path("/C:/Users/u/a b.png", true), r"C:\Users\u\a b.png");
        assert_eq!(url_path("server/share/a.png", true), r"\\server\share\a.png");
        assert_eq!(url_path("/C:/a.png", false), "/C:/a.png");
    }

    #[test]
    fn a_relative_launch_path_becomes_absolute() {
        let cwd = std::path::Path::new("/home/u");
        assert_eq!(absolute(cwd, "a.png"), cwd.join("a.png").to_string_lossy());
        assert_eq!(absolute(cwd, "/srv/b.png"), "/srv/b.png");
    }

    #[test]
    fn a_picture_is_found_beside_its_page() {
        let (page, folder) = (format!("{SRV}/a.md"), vju_readers::util::file_url(SRV));
        assert_eq!(beside(&page, "img/b%20c.png?raw=1"), Some(format!("{folder}/img/b%20c.png")));
        assert_eq!(beside(&page, "#x"), None);
        assert_eq!(beside("a.md", "b.png"), None, "a tab holds a name, no folder");
    }

    /// "Open with" in a file manager hands over a URL, a terminal a path.
    #[test]
    fn a_launch_opens_a_path_and_a_file_url() {
        let cwd = std::path::Path::new("/srv");
        assert_eq!(launched(cwd, "file:///srv/a%20b.png"), Some(own("/srv/a b.png")));
        assert_eq!(launched(cwd, "a.png"), Some(absolute(cwd, "a.png")));
        assert_eq!(launched(cwd, "--flag"), None);
        assert_eq!(launched(cwd, "https://example.org/a.png"), None);
    }

    /// A dragged `~/x` is the home folder's file, not a folder called `~`
    /// beside the app. Plain text stands literal — only a URL's escapes
    /// are decoded — so a file whose name holds `%20` stays reachable.
    #[cfg(unix)]
    #[test]
    fn a_dragged_tilde_names_the_home_folder() {
        // One world for the whole test: another's may end meanwhile.
        let _world = aio::paths::sandbox().unwrap();
        let home = aio::paths::user_home();
        let want = home.join("a.md").to_string_lossy().into_owned();
        assert_eq!(dropped("~/a.md").as_deref(), Some(want.as_str()));
        let want = home.join("a%20b.md").to_string_lossy().into_owned();
        assert_eq!(dropped("~/a%20b.md").as_deref(), Some(want.as_str()), "plain text is literal");
        assert_eq!(dropped("/srv/100%41off.md").as_deref(), Some("/srv/100%41off.md"));
        assert_eq!(dropped("/srv/x.md").as_deref(), Some("/srv/x.md"), "an absolute path stands");
    }
}
