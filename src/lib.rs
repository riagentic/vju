//! The view: a window that shows any file and nothing else, by handing the
//! reading to a small util built for its format.
//!
//! The window never parses a file. One process (`view-detect`) says what the
//! file really is; the util for its family (`view-read-text`, `view-read-img`,
//! … one binary each) reads it and answers with one document as JSON; the
//! views here draw exactly that. Only the util a file needs is ever started.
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

    /// Show a file the page holds (a browser tab, which has no path): its
    /// bytes stay in the page, only its name is state.
    pub fn hold(&mut self, name: String, bytes: Vec<u8>) {
        if name.is_empty() {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        view_readers::inline::hold(&name, &bytes);
        // A window never holds bytes: it passes the path to its util.
        #[cfg(not(target_arch = "wasm32"))]
        let _ = &bytes;
        self.open(name);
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
    // A later launch (`view a.png` while it runs) opens its file here and
    // brings the window forward.
    #[cfg(not(target_arch = "wasm32"))]
    once(|| {
        for path in links::launch_startup() {
            act!(open(path));
        }
        let mut later = aio_shell::launches();
        spawn_forever(async move {
            while let Ok(l) = later.recv().await {
                for a in l.args.iter().filter(|a| !a.starts_with('-') && !a.contains("://")) {
                    act!(open(l.path(a)));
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

    /// No file open: one line says how to open one and the keys.
    #[test]
    fn the_empty_window_says_how_to_open_a_file() {
        let ui = TestUi::new(App);
        let t = ui.text("empty");
        assert!(t.contains("Drop a file") && t.contains("s source"), "{t}");
    }
}
