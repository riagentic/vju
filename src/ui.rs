//! The window's views: the toolbar, the file, the metadata panel and the
//! recent files. Every piece here draws what a util answered; none of it
//! reads a file.

use crate::Read;
use crate::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use crate::reader;
use view_doc::{Body, Doc, Entry, Node};

/// The window's keys: Open in the system dialog. Under `GlobalKeys` (the
/// app root), so the binding lives as long as the window does.
#[component]
pub fn Shortcuts() -> View {
    // A browser tab opens nothing with a key: it has a picker in the page.
    #[cfg(not(target_arch = "wasm32"))]
    aio::kit::use_global_key("Mod+O", |e| {
        e.prevent_default();
        _ = spawn(pick_and_open());
    });
    aio::kit::use_global_key("Escape", |_| {
        act!(close());
    });
    rsx! {}
}

/// The page: toolbar, the file, its details, the recent files.
#[component]
pub fn Shell() -> View {
    let current = part(|v| &v.current);
    let hovering = signal(|| false);
    let (enter, leave) = (hovering, hovering);
    rsx! {
        div {
            class: if hovering.get() { "shell is-dropping" } else { "shell" },
            "data-t": "shell",
            ondragover: move |e| {
                e.prevent_default();
                enter.set(true);
            },
            ondragleave: move |_| leave.set(false),
            ondrop: move |e| {
                e.prevent_default();
                hovering.set(false);
                if let Some(path) = e.data_transfer().get_as_text().and_then(|t| crate::links::dropped(&t)) {
                    act!(open(path));
                }
            },
            Top {}
            div { class: "body",
                sidebar::Recent {}
                section { class: "main", "data-t": "main",
                    if current.with(String::is_empty) {
                        Empty {}
                    } else {
                        Content { key: "{current}", path: current.get() }
                    }
                }
            }
        }
    }
}

/// The toolbar: Open, the file's name, its format, its size, Close.
#[component]
fn Top() -> View {
    let current = part(|v| &v.current);
    let name = current.with(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string());
    rsx! {
        header { class: "top",
            OpenButton {}
            div { class: "title",
                if name.is_empty() {
                    span { class: "name", "data-t": "name", "Nothing open" }
                } else {
                    span { class: "name", "data-t": "name", title: "{current}", "{name}" }
                    span { class: "where", "data-t": "where", "{current}" }
                }
            }
            if !name.is_empty() {
                button {
                    class: "aio-btn aio-btn--ghost", "data-t": "close",
                    onclick: move |_| act!(close()),
                    "Close"
                }
            }
        }
    }
}

/// The system's open dialog, then the file. A browser tab has no such
/// dialog: its picker is a file input (`Picker`).
#[cfg(not(target_arch = "wasm32"))]
async fn pick_and_open() {
    let ask = aio_shell::page::Pick { title: "Open a file".into(), folder: false, start_in: None, filters: Vec::new() };
    match aio_shell::page::pick(&ask).await {
        Ok(Some(path)) => open(&path),
        Ok(None) => {}
        Err(e) => aio::kit::toast(format!("No open dialog: {e}"), aio::kit::Tone::Error),
    }
}

/// Open, in whichever place this runs: a window asks the system's dialog,
/// a browser tab is a file input (the page reads the bytes). `tag` is its
/// `data-t`, when a view wants one of its own (`open-empty`).
#[component]
fn OpenButton(tag: Option<String>) -> View {
    let tag = tag.unwrap_or_else(|| "open".into());
    #[cfg(not(target_arch = "wasm32"))]
    rsx! {
        button {
            class: "aio-btn aio-btn--primary", "data-t": "{tag}",
            onclick: move |_| _ = spawn(pick_and_open()),
            "Open file…"
        }
    }
    #[cfg(target_arch = "wasm32")]
    rsx! {
        label { class: "aio-btn aio-btn--primary", "data-t": "{tag}",
            "Open file…"
            input {
                r#type: "file", hidden: true, "data-t": "pick",
                onchange: move |e| {
                    if let Some(f) = e.files().into_iter().next() {
                        _ = spawn(async move {
                            let bytes = f.read_bytes().await.unwrap_or_default();
                            act!(hold(f.name(), bytes));
                        });
                    }
                },
            }
        }
    }
}

/// Show `path` (an absolute one the dialog, a launch or a drop gave).
#[cfg(not(target_arch = "wasm32"))]
pub fn open(path: &str) {
    act!(open(path.to_string()));
}

/// The file, as its util answered: while it reads, what it holds.
/// (`path` is what the open asked for: a window's path, or a page's name.)
#[component]
fn Content(path: String) -> View {
    let path_now = path.clone();
    let read = resource(move || {
        let path = path_now.clone();
        async move {
            #[cfg(not(target_arch = "wasm32"))]
            {
                reader::read(path).await
            }
            #[cfg(target_arch = "wasm32")]
            {
                match view_readers::inline::held(&path) {
                    Some(bytes) => view_readers::inline::read_bytes(&path, &bytes).map(|doc| Read { doc }),
                    None => Err(format!("{path} was picked in another tab: pick it again")),
                }
            }
        }
    });
    rsx! {
        Suspense {
            fallback: rsx! { div { class: "loading", "data-t": "loading", aio::kit::Spinner { label: "Reading…" } } },
            Loading { read }
        }
    }
}

/// Waits for the read to finish (its `Suspense` shows the spinner), then
/// draws the document or the refusal.
#[component]
fn Loading(read: Prop<Resource<Result<Read, String>>>) -> View {
    // Hooks are matched by call order: a hook before the `?`, never after
    // it. The recent list says what the file turned out to be, once the
    // read said so (nothing the first time).
    let said = once(|| Signal::new(None::<(String, String)>));
    let got = read.with(|r| *r).suspend()?;
    if let Ok(read) = &got {
        let pair = (read.doc.path.clone(), read.doc.format.clone());
        if said.with_untracked(|s| *s != Some(pair.clone())) {
            said.set(Some(pair.clone()));
            act!(seen(pair.0, pair.1));
        }
    }
    match got {
        Ok(read) => rsx! { document::Document { read } },
        Err(why) => rsx! {
            div { class: "problem", "data-t": "problem",
                aio::kit::Alert { tone: aio::kit::Tone::Error, title: "Cannot show this file",
                    p { "{why}" }
                }
                button {
                    class: "aio-btn aio-btn--secondary",
                    onclick: move |_| act!(close()),
                    "Close"
                }
            }
        },
    }
}

/// What an empty window says.
#[component]
fn Empty() -> View {
    rsx! {
        div { class: "empty", "data-t": "empty",
            aio::kit::EmptyState {
                "data-t": "empty-state",
                title: rsx! { "Open a file" },
                description: rsx! {
                    p { "{view_doc::registry::count()} formats are known: pictures, documents, code, tables, archives, fonts, media and more." }
                    p { "Each is read by a small util of its own; only that one is started." }
                    p { class: "hint", "Or drop a file anywhere on this window, or run `view <file>`." }
                },
                action: rsx! { OpenButton { tag: "open-empty" } },
            }
        }
    }
}

/// The recent files, newest first.
mod sidebar {
    use super::*;

    #[component]
    pub fn Recent() -> View {
        let recent = part(|v| &v.recent);
        let current = part(|v| &v.current);
        rsx! {
            aside { class: "side",
                h2 { class: "side-title", "Recent" }
                if recent.with(Vec::is_empty) {
                    p { class: "side-empty", "data-t": "no-recent", "Files you open show here." }
                }
                ul { class: "recent", "data-t": "recent",
                    for r in recent.get() {
                        li { key: "{r.path}",
                            button {
                                class: if r.path == current.get() { "recent-row is-current" } else { "recent-row" },
                                title: "{r.path}",
                                onclick: { let p = r.path.clone(); move |_| act!(open(p.clone())) },
                                span { class: "recent-name", {super::file_name(&r.path)} }
                                if !r.format.is_empty() {
                                    span { class: "recent-format", "{r.format}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The last part of a path.
fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// The document itself: heading, details, and one body per kind.
mod document {
    use super::*;

    #[component]
    pub fn Document(read: Read) -> View {
        let (head, meta, notes) = (read.doc.clone(), read.doc.meta.clone(), read.doc.notes.clone());
        let doc = once(|| read.doc);
        rsx! {
            article { class: "doc", "data-t": "doc",
                Head { doc: head }
                details { class: "meta", "data-t": "meta", open: true,
                    summary { "Details" }
                    dl { class: "meta-grid",
                        for m in meta {
                            div { key: "{m.k}", class: "meta-row",
                                dt { "{m.k}" }
                                dd { "{m.v}" }
                            }
                        }
                    }
                }
                for note in notes {
                    aio::kit::Alert { key: "{note}", tone: aio::kit::Tone::Warn, p { "{note}" } }
                }
                Body { doc }
            }
        }
    }

    /// The title: the file's name, its format and size beneath it.
    #[component]
    fn Head(doc: Doc) -> View {
        let size = view_doc::human_size(doc.size);
        let label = view_doc::registry::by_id(&doc.format).map(|f| f.label()).unwrap_or(doc.mime.as_str()).to_string();
        rsx! {
            header { class: "doc-head",
                h1 { class: "doc-name", "data-t": "doc-name", "{doc.name}" }
                p { class: "doc-sub", "data-t": "doc-sub",
                    span { class: "chip", "{doc.format}" }
                    span { class: "sep", "·" }
                    span { "{label}" }
                    span { class: "sep", "·" }
                    span { "{size}" }
                }
            }
        }
    }

    /// One view per content kind: nothing is parsed here.
    #[component]
    fn Body(doc: Doc) -> View {
        match doc.body.clone() {
            Body::Text { text, lang, mono, lines } => text_view(text, lang, mono, lines),
            Body::Markdown { source } => rsx! {
                div { class: "md", "data-t": "md", aio::kit::Markdown { source } }
            },
            Body::Html { html } => rsx! {
                iframe { class: "html", "data-t": "html", sandbox: "allow-same-origin", srcdoc: "{html}" }
            },
            Body::Image { src, width, height, frames } => rsx! {
                div { class: "image", "data-t": "image",
                    aio::kit::ZoomPan { "data-t": "zoom", style: "width:100%;height:70vh",
                        img { src: "{src}", alt: "{doc.name}", loading: "eager" }
                    }
                    p { class: "image-note", "{width} × {height}" if frames > 1 { " · {frames} frames" } }
                }
            },
            Body::Audio { src, duration_ms, codec } => rsx! {
                div { class: "media", "data-t": "audio",
                    audio { src: "{src}", controls: true, preload: "metadata" }
                    p { class: "media-note",
                        if duration_ms > 0 { "{view_doc::duration(duration_ms)}" }
                        if !codec.is_empty() { " · {codec}" }
                    }
                }
            },
            Body::Video { src, width, height, duration_ms, codec } => rsx! {
                div { class: "media", "data-t": "video",
                    video { src: "{src}", controls: true, preload: "metadata", class: "player" }
                    p { class: "media-note",
                        if width > 0 { "{width} × {height}" }
                        if duration_ms > 0 { " · {view_doc::duration(duration_ms)}" }
                        if !codec.is_empty() { " · {codec}" }
                    }
                }
            },
            Body::Table { columns, rows, total, mono } => table_view(columns, rows, total, mono),
            Body::Tree { nodes } => tree_view(nodes),
            Body::Archive { entries, peek } => archive_view(entries, peek),
            Body::Hex { lines, start, total } => hex_view(lines, start, total),
            Body::Pages { pages } => pages_view(pages),
            Body::Cues { cues } => cues_view(cues),
            Body::Cards { cards } => cards_view(cards),
            Body::Diff { hunks } => diff_view(hunks),
            Body::Sections { sections } => sections_view(sections),
            Body::Font { families, style, glyphs, upem } => font_view(families, style, glyphs, upem),
            Body::Unsupported { why } => rsx! {
                div { class: "unsupported", "data-t": "unsupported",
                    aio::kit::EmptyState { title: rsx! { "No preview" }, description: rsx! { p { "{why}" } } }
                }
            },
            Body::None => rsx! { div { "data-t": "nothing" } },
        }
    }

    fn text_view(text: String, lang: Option<String>, mono: bool, lines: usize) -> View {
        let class = if mono { "pre" } else { "prose" };
        rsx! {
            div { class: "text-body", "data-t": "text",
                div { class: "text-bar",
                    span { class: "chip", "{lang.clone().unwrap_or_else(|| \"text\".into())}" }
                    span { class: "sep", "·" }
                    span { "{lines} lines" }
                }
                pre { class: "{class}", "data-t": "pre", {text} }
            }
        }
    }

    fn table_view(columns: Vec<String>, rows: Vec<Vec<String>>, total: usize, mono: bool) -> View {
        let shown = rows.len();
        let heads = columns;
        let width = heads.len();
        let body = rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| {
                let cells = (0..width)
                    .map(|j| {
                        let text = row.get(j).cloned().unwrap_or_default();
                        rsx! { td { key: "{j}", "{text}" } }
                    })
                    .collect::<Vec<_>>();
                rsx! {
                    tr { key: "{i}",
                        td { class: "num", "{i + 1}" }
                        {cells}
                    }
                }
            })
            .collect::<Vec<_>>();
        rsx! {
            div { class: "table-body", "data-t": "table",
                div { class: "text-bar",
                    span { "{width} columns" }
                    span { class: "sep", "·" }
                    span { "{total} rows" }
                    if shown < total {
                        span { class: "sep", "·" }
                        span { "showing the first {shown}" }
                    }
                }
                div { class: "scroll",
                    table { class: if mono { "grid mono" } else { "grid" },
                        thead { tr {
                            th { "#" }
                            for c in heads {
                                th { key: "{c}", "{c}" }
                            }
                        } }
                        tbody { {body} }
                    }
                }
            }
        }
    }

    fn tree_view(nodes: Vec<Node>) -> View {
        let rows = nodes
            .into_iter()
            .enumerate()
            .map(|(i, n)| {
                let pad = 8 + n.depth * 18;
                rsx! {
                    div { key: "{i}", class: "tree-row", style: "padding-left: {pad}px",
                        span { class: "tree-label", "{n.label}" }
                        if !n.value.is_empty() {
                            span { class: "tree-value", "{n.value}" }
                        }
                    }
                }
            })
            .collect::<Vec<_>>();
        rsx! { div { class: "tree-body scroll", "data-t": "tree", {rows} } }
    }

    fn archive_view(entries: Vec<Entry>, peek: Option<view_doc::Peek>) -> View {
        let count = entries.len();
        let rows = entries
            .into_iter()
            .enumerate()
            .map(|(i, e)| {
                let size = view_doc::human_size(e.size);
                let packed = if e.packed > 0 { view_doc::human_size(e.packed) } else { String::new() };
                rsx! {
                    tr { key: "{i}",
                        td { "{e.name}" }
                        td { class: "num", "{size}" }
                        td { class: "num", "{packed}" }
                        td { "{e.method}" }
                    }
                }
            })
            .collect::<Vec<_>>();
        rsx! {
            div { class: "archive-body", "data-t": "archive",
                div { class: "text-bar", span { "{count} members" } }
                div { class: "scroll",
                    table { class: "grid mono",
                        thead { tr { th { "name" } th { "size" } th { "packed" } th { "method" } } }
                        tbody { {rows} }
                    }
                }
                if let Some(p) = peek {
                    h3 { class: "sub-head", "{p.name}" }
                    pre { class: "pre", "data-t": "peek", {p.text} }
                }
            }
        }
    }

    fn hex_view(lines: Vec<String>, start: u64, total: u64) -> View {
        rsx! {
            div { class: "hex-body", "data-t": "hex",
                div { class: "text-bar",
                    span { "{start} – {start + lines.len() as u64 * 16} of {view_doc::human_size(total)}" }
                }
                pre { class: "pre hex", {lines.join("\n")} }
            }
        }
    }

    fn pages_view(pages: Vec<view_doc::Page>) -> View {
        let rows = pages
            .into_iter()
            .map(|p| {
                let (index, text) = (p.index, p.text);
                rsx! {
                    section { key: "{index}", class: "page",
                        h3 { class: "page-head", "Page {index}" }
                        div { class: "prose", {text} }
                    }
                }
            })
            .collect::<Vec<_>>();
        rsx! { div { class: "pages-body", "data-t": "pages", {rows} } }
    }

    fn cues_view(cues: Vec<view_doc::Cue>) -> View {
        let rows = cues
            .into_iter()
            .enumerate()
            .map(|(i, c)| {
                rsx! {
                    div { key: "{i}", class: "cue",
                        span { class: "cue-at", "{c.at}" }
                        if !c.to.is_empty() {
                            span { class: "cue-to", "→ {c.to}" }
                        }
                        span { class: "cue-text", "{c.text}" }
                    }
                }
            })
            .collect::<Vec<_>>();
        rsx! { div { class: "cues-body scroll", "data-t": "cues", {rows} } }
    }

    fn cards_view(cards: Vec<view_doc::Card>) -> View {
        let rows = cards
            .into_iter()
            .enumerate()
            .map(|(i, c)| {
                let (kind, title) = (c.kind, c.title);
                let lines = c
                    .lines
                    .into_iter()
                    .enumerate()
                    .map(|(j, l)| rsx! { p { key: "{j}", class: "card-line", "{l}" } })
                    .collect::<Vec<_>>();
                rsx! {
                    div { key: "{i}", class: "card",
                        div { class: "card-kind", "{kind}" }
                        h3 { class: "card-title", "{title}" }
                        {lines}
                    }
                }
            })
            .collect::<Vec<_>>();
        rsx! { div { class: "cards-body", "data-t": "cards", {rows} } }
    }

    fn diff_view(hunks: Vec<view_doc::Hunk>) -> View {
        let mut lines = Vec::new();
        for h in hunks {
            let head = h.header.clone();
            lines.push(rsx! { span { key: "head", class: "hunk-head", "{head}\n" } });
            for (j, l) in h.lines.into_iter().enumerate() {
                let class = match l.sign.as_str() {
                    "+" => "add",
                    "-" => "del",
                    _ => "same",
                };
                lines.push(rsx! { span { key: "{j}", class: "{class}", "{l.sign}{l.text}\n" } });
            }
        }
        rsx! { div { class: "diff-body scroll", "data-t": "diff", pre { class: "pre", {lines} } } }
    }

    fn sections_view(sections: Vec<view_doc::Section>) -> View {
        let rows = sections
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let offset = format!("0x{:x}", s.offset);
                let size = view_doc::human_size(s.size);
                rsx! {
                    tr { key: "{i}",
                        td { "{s.name}" }
                        td { class: "num", "{offset}" }
                        td { class: "num", "{size}" }
                        td { "{s.note}" }
                    }
                }
            })
            .collect::<Vec<_>>();
        rsx! {
            div { class: "sections-body scroll", "data-t": "sections",
                table { class: "grid mono",
                    thead { tr { th { "section" } th { "offset" } th { "size" } th { "note" } } }
                    tbody { {rows} }
                }
            }
        }
    }

    fn font_view(families: Vec<String>, style: String, glyphs: u32, upem: u16) -> View {
        let title = if families.is_empty() { "Untitled font".to_string() } else { families.join(", ") };
        let sample = title.clone();
        rsx! {
            div { class: "font-body", "data-t": "font",
                div { class: "font-sample",
                    p { style: "font-size: 44px; line-height: 1.2", "{sample}" }
                    p { style: "font-size: 20px", "The quick brown fox jumps over the lazy dog. 0123456789" }
                }
                p { class: "table-note",
                    "{style}"
                    if glyphs > 0 { " · {glyphs} glyphs" }
                    if upem > 0 { " · {upem} units/em" }
                }
            }
        }
    }
}
