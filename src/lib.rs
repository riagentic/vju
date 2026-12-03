//! The view: a window that shows any file, by handing the reading to a small
//! util built for its format.
//!
//! The window never parses a file. One process (`view-detect`) says what the
//! file really is; the util for its family (`view-read-text`, `view-read-img`,
//! … one binary each) reads it and answers with one document as JSON; the
//! views here draw exactly that. Only the util a file needs is ever started.
use aio::prelude::Cx;
use aio::ui::prelude::*;

pub use view_doc;

pub mod links;
#[cfg(not(target_arch = "wasm32"))]
mod reader;
mod ui;

/// A file read: everything the window shows about it.
#[derive(Clone, Debug)]
pub struct Read {
    pub doc: view_doc::Doc,
}

/// A file this app read before: where, what it turned out to be, when.
#[aio::data]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recent {
    pub path: String,
    pub format: String,
    pub at: i64,
}

/// What the window keeps: the file being read and the ones read before. What
/// the file *holds* is not state: it is the answer of a util, loaded again
/// when the window opens ([`ui::Content`]).
#[aio::cell(persist, coalesce, id = "viewer")]
pub struct Viewer {
    /// The file shown (`""`: nothing open).
    pub current: String,
    /// Bumped by every open and close, so a view loading the file again
    /// runs again even for the same path.
    pub seq: u64,
    /// The last files opened, newest first.
    pub recent: Vec<Recent>,
}

/// How many recent files the window keeps.
pub const RECENT_KEEP: usize = 20;

#[aio::methods]
impl Viewer {
    /// Show `path`: the window asks its util for the file again.
    pub fn open(&mut self, cx: &Cx, path: String) {
        let path = path.trim().to_string();
        if path.is_empty() {
            return;
        }
        self.current = path.clone();
        self.seq = self.seq.wrapping_add(1);
        self.recent.retain(|r| r.path != path);
        self.recent.insert(0, Recent { path, format: String::new(), at: cx.now() });
        self.recent.truncate(RECENT_KEEP);
    }

    /// Say what the file turned out to be, once a util said so.
    pub fn seen(&mut self, path: String, format: String) {
        if let Some(r) = self.recent.iter_mut().find(|r| r.path == path) {
            r.format = format;
        }
    }

    /// Show a file the page holds (a browser tab, which has no path): its
    /// bytes stay in the page, only its name and place in the list are state.
    /// A window never holds bytes: it passes the path to a util (`open`).
    pub fn hold(&mut self, cx: &Cx, name: String, bytes: Vec<u8>) {
        if name.is_empty() {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        view_readers::inline::hold(&name, &bytes);
        // A window never holds bytes: it passes the path to its util.
        #[cfg(not(target_arch = "wasm32"))]
        let _ = &bytes;
        self.current = name.clone();
        self.seq = self.seq.wrapping_add(1);
        self.recent.retain(|r| r.path != name);
        self.recent.insert(0, Recent { path: name, format: String::new(), at: cx.now() });
        self.recent.truncate(RECENT_KEEP);
    }

    /// Close the file (`seq` moves, so the view lets go of it).
    pub fn close(&mut self) {
        self.current.clear();
        self.seq = self.seq.wrapping_add(1);
    }
}

aio::client!(Viewer, viewer);

/// The window: a toolbar, the file, and what the util said about it.
#[component]
pub fn App() -> View {
    use_live();
    let theme = aio::theme!();
    // A later launch (`view notes.md` while it runs) opens its file here.
    #[cfg(not(target_arch = "wasm32"))]
    once(|| {
        for path in links::launch_startup() {
            act!(open(path));
        }
        let mut later = aio_shell::launches();
        spawn_forever(async move {
            while let Ok(l) = later.recv().await {
                for a in l.args.iter().filter(|a| !a.starts_with('-')) {
                    act!(open(l.path(a)));
                }
            }
        });
    });
    rsx! {
        style { {aio::use_css!(aio::ui::scheme(), &theme; "assets/style.css")} }
        aio::kit::GlobalKeys {
            ui::Shortcuts {}
            ui::Shell {}
        }
    }
}

/// Open `path` from outside the window: a launch (`view notes.md`), a drop.
pub fn open_path(path: String) {
    act!(open(path));
}

/// The browser build's entry (`ax dev view --web`, `ax build view --web`):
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
    fn opening_a_file_keeps_it_and_its_recent_list_tidy() {
        let h = aio::Handle::<Viewer>::memory();
        h.open("/a.md".into()).unwrap();
        h.open("/b.png".into()).unwrap();
        h.open("/a.md".into()).unwrap();
        let s = h.state();
        assert_eq!(s.current, "/a.md");
        assert_eq!(s.recent.len(), 2, "no duplicates");
        assert_eq!(s.recent[0].path, "/a.md");
        assert_eq!(s.seq, 3);
        h.seen("/a.md".into(), "markdown".into()).unwrap();
        assert_eq!(h.state().recent[0].format, "markdown");
        h.close().unwrap();
        assert!(h.state().current.is_empty());
    }

    #[test]
    fn an_empty_path_opens_nothing() {
        let h = aio::Handle::<Viewer>::memory();
        h.open("   ".into()).unwrap();
        assert!(h.state().current.is_empty());
        assert!(h.state().recent.is_empty());
    }

    /// The window's own page: no file open, it says how to open one.
    #[test]
    fn the_empty_window_invites_a_file() {
        let ui = TestUi::new(App);
        assert!(ui.text("empty").contains("Open a file"), "{}", ui.text("empty"));
        let n = view_doc::registry::count();
        assert!(ui.text("empty").contains(&format!("{n} formats")), "{}", ui.text("empty"));
        assert!(ui.present("open-empty"));
    }
}
