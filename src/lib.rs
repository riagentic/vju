//! The view: a window that shows any file and nothing else, by handing the
//! reading to a small util built for its format.
//!
//! The window never parses a file. One process (`vju-detect`) says what the
//! file really is; the util for its family (`vju-read-text`, `vju-read-img`,
//! … one binary each) reads it and answers with one document as JSON; the
//! views here draw exactly that. Only the util a file needs is ever started.
use aio::ui::prelude::*;

pub use vju_doc;

#[cfg(not(target_arch = "wasm32"))]
mod folder;
pub mod links;
#[cfg(not(target_arch = "wasm32"))]
mod reader;
mod ui;

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub use reader::as_util;

/// A file read: everything the window shows about it.
#[derive(Clone, Debug)]
pub struct Read {
    pub doc: vju_doc::Doc,
}

/// What the window shows of the file: `c`, `s` and `m` switch.
#[aio::data]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The file as it is meant to be seen: a picture, a table, a page.
    #[default]
    Content,
    /// Its own bytes: text when it is text, else a hexdump.
    Source,
    /// What it is: format, size, dates, what its reader found.
    Meta,
}

/// What the window keeps: the file shown and how. What the file *holds* is
/// not state: it is the answer of a util, read again when the window opens.
#[aio::cell(persist, coalesce, id = "viewer", version = 2)]
pub struct Viewer {
    /// The file shown (`""`: nothing open).
    pub current: String,
    /// Bumped by every open and close, so opening the same path again
    /// reads it again (it may have changed).
    pub seq: u64,
    pub mode: Mode,
    /// Fullscreen or not: window state, never saved — a window comes back
    /// the way the desktop left it, not the way it was left last time.
    #[transient]
    pub fullscreen: bool,
}

#[aio::methods]
impl Viewer {
    /// Show `path`'s content.
    pub fn open(&mut self, path: String) {
        let path = path.trim().to_string();
        if path.is_empty() {
            return;
        }
        self.current = path;
        self.seq = self.seq.wrapping_add(1);
        self.mode = Mode::Content;
    }

    /// Fullscreen on or off (`f`): the window's own fullscreen follows —
    /// the shell does that part; this is what the views read.
    pub fn set_fullscreen(&mut self, on: bool) {
        self.fullscreen = on;
    }

    /// Show a file the page holds (a browser tab, which has no path): its
    /// bytes stay in the page, only its name is state.
    pub fn hold(&mut self, name: String, bytes: Vec<u8>) {
        if name.is_empty() {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        vju_readers::inline::hold(&name, &bytes);
        // A window never holds bytes: it passes the path to its util.
        #[cfg(not(target_arch = "wasm32"))]
        let _ = &bytes;
        self.open(name);
    }

    /// Open the file `delta` places away in this file's folder (`1`: the
    /// next, `-1`: the previous), its name order wrapping at the ends. The
    /// mode stays: browsing a folder's sources stays on sources.
    pub fn step(&mut self, delta: i32) {
        if self.current.is_empty() || delta == 0 {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(next) = folder::step(&self.current, delta) {
                self.current = next;
                self.seq = self.seq.wrapping_add(1);
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = delta;
    }

    /// Show the file's content, source or metadata.
    pub fn show(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// Let the file go.
    pub fn close(&mut self) {
        self.current.clear();
        self.seq = self.seq.wrapping_add(1);
    }
}

aio::client!(Viewer, viewer);

/// The window: the file, nothing around it.
#[component]
pub fn App() -> View {
    use_live();
    let theme = aio::theme!();
    // A later launch (`vju a.png` while it runs) opens its file here and
    // brings the window forward.
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    aio_shell::desktop::use_asks(|_| false); // the tray's "Open…"; the app has no routes
    #[cfg(not(target_arch = "wasm32"))]
    once(|| {
        for path in links::launch_startup() {
            act!(open(path));
        }
        let mut later = aio_shell::launches();
        spawn_forever(async move {
            while let Ok(l) = later.recv().await {
                for path in l.args.iter().filter_map(|a| links::launched(&l.cwd, a)) {
                    act!(open(path));
                }
                aio_shell::page::show();
            }
        });
    });
    rsx! {
        style { {aio::use_css!(aio::ui::scheme(), &theme; "assets/style.css")} }
        aio::kit::GlobalKeys {
            ui::Shortcuts {}
            ui::Window {}
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use ui::open_dialog;

/// The browser build's entry (`ax dev vju --web`, `ax build vju --web`):
/// the cells run in the page, kept in its storage.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn web() {
    let id = option_env!("AIORT_APP_ID").unwrap_or(env!("CARGO_PKG_NAME"));
    _ = SOURCE.set(aio::Source::Local(aio::Handle::saved(id)));
    aio::web::launch(App);
}

#[cfg(test)]
mod tests {
    use super::*;
    use aio::testing::TestUi;

    #[test]
    fn opening_a_file_shows_its_content_and_keys_switch_the_view() {
        let h = aio::Handle::<Viewer>::memory();
        h.open("/a.md".into()).unwrap();
        h.show(Mode::Source).unwrap();
        assert_eq!(h.state().mode, Mode::Source);
        h.open("/b.png".into()).unwrap();
        let s = h.state();
        assert_eq!((s.current.as_str(), s.mode, s.seq), ("/b.png", Mode::Content, 2));
        h.close().unwrap();
        assert!(h.state().current.is_empty());
    }

    #[test]
    fn an_empty_path_opens_nothing() {
        let h = aio::Handle::<Viewer>::memory();
        h.open("   ".into()).unwrap();
        assert!(h.state().current.is_empty());
        assert_eq!(h.state().seq, 0);
    }

    /// Fullscreen is window state: `f` sets it, files and modes pass it by.
    /// It is transient — never saved, so a window comes back as the
    /// desktop left it.
    #[test]
    fn fullscreen_is_set_and_kept_across_files() {
        let h = aio::Handle::<Viewer>::memory();
        h.set_fullscreen(true).unwrap();
        assert!(h.state().fullscreen);
        h.open("/a.png".into()).unwrap();
        h.show(Mode::Source).unwrap();
        assert!(h.state().fullscreen, "opening and modes leave fullscreen alone");
        h.set_fullscreen(false).unwrap();
        assert!(!h.state().fullscreen);
    }

    /// The next file in the folder, and the previous one: the mode stays.
    #[test]
    fn stepping_walks_the_folder_and_wraps() {
        let dir = std::env::temp_dir().join(format!("vju-step-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.md"), dir.join("b.md"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let h = aio::Handle::<Viewer>::memory();
        h.open(a.to_string_lossy().into_owned()).unwrap();
        h.show(Mode::Meta).unwrap();
        h.step(1).unwrap();
        let s = h.state();
        assert_eq!(s.current, b.to_string_lossy());
        assert_eq!((s.seq, s.mode), (2, Mode::Meta), "stepping keeps the mode");
        h.step(1).unwrap();
        assert_eq!(h.state().current, a.to_string_lossy(), "the last wraps to the first");
        h.step(-1).unwrap();
        assert_eq!(h.state().current, b.to_string_lossy());
        h.close().unwrap();
        h.step(1).unwrap();
        assert!(h.state().current.is_empty(), "nothing open, nothing to step to");
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stepping_nowhere_changes_nothing() {
        let h = aio::Handle::<Viewer>::memory();
        h.open("/a.md".into()).unwrap();
        h.step(0).unwrap();
        assert_eq!((h.state().seq, h.state().current.as_str()), (1, "/a.md"));
    }

    /// The keys as a person presses them: what the window's `GlobalKeys`
    /// carry to the cell — the arrows walk the folder, Enter walks it in
    /// the content view and nowhere else, `c`, `s` and `m` switch the
    /// view, `f` toggles fullscreen. (That the window delivers the keys
    /// at all is the running app's job; this proves the wiring beside
    /// them, so a swapped arrow or a stray Enter cannot ship unseen.)
    #[test]
    fn the_keys_walk_the_folder_and_switch_the_view() {
        let dir = std::env::temp_dir().join(format!("vju-keys-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.md"), dir.join("b.md"));
        std::fs::write(&a, "# A\n").unwrap();
        std::fs::write(&b, "# B\n").unwrap();
        let (a, b) = (a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned());
        let mut ui = TestUi::new(App);
        ui.run(|| {
            _ = viewer().open(a.clone());
        });
        ui.expect_cell(&Ui, "a is open", |s: &Viewer| s.current == a);

        ui.press("window", "ArrowRight");
        ui.expect_cell(&Ui, "the right arrow walks on", |s: &Viewer| s.current == b);
        ui.press("window", "ArrowLeft");
        ui.expect_cell(&Ui, "the left arrow walks back", |s: &Viewer| s.current == a);

        // Enter walks the folder in the content, and only there.
        ui.press("window", "Enter");
        ui.expect_cell(&Ui, "Enter walks on in content", |s: &Viewer| s.current == b);
        ui.press("window", "s");
        ui.expect_cell(&Ui, "s shows the source", |s: &Viewer| s.mode == Mode::Source);
        ui.press("window", "Enter");
        ui.expect_cell(&Ui, "Enter stays put in source", |s: &Viewer| s.current == b);
        ui.press("window", "m");
        ui.expect_cell(&Ui, "m shows the metadata", |s: &Viewer| s.mode == Mode::Meta);
        ui.press("window", "Enter");
        ui.expect_cell(&Ui, "Enter stays put in metadata", |s: &Viewer| s.current == b);
        ui.press("window", "c");
        ui.expect_cell(&Ui, "c shows the content", |s: &Viewer| s.mode == Mode::Content);
        ui.press("window", "Enter");
        ui.expect_cell(&Ui, "Enter walks on again", |s: &Viewer| s.current == a);

        // f toggles fullscreen; the files and modes pass it by.
        ui.press("window", "f");
        ui.expect_cell(&Ui, "f makes it fullscreen", |s: &Viewer| s.fullscreen);
        ui.press("window", "f");
        ui.expect_cell(&Ui, "f again leaves fullscreen", |s: &Viewer| !s.fullscreen);

        _ = std::fs::remove_dir_all(&dir);
    }

    /// No file open: one line says how to open one and the keys.
    #[test]
    fn the_empty_window_says_how_to_open_a_file() {
        let ui = TestUi::new(App);
        let t = ui.text("empty");
        assert!(t.contains("Drop a file") && t.contains("s source"), "{t}");
    }
}
