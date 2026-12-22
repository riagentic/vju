//! The window's views: the file and nothing around it. `c`, `s` and `m`
//! show its content, its source and its metadata; every piece here draws
//! what a util answered or the file's own bytes, and parses nothing.

use crate::prelude::*;
use crate::{Mode, Read};
use vju_doc::schema::Sheet;
use vju_doc::{Body, Doc, Entry, Node};

/// The window's keys. Under `GlobalKeys` (the app root), so they live as
/// long as the window does.
#[component]
pub fn Shortcuts() -> View {
    let mode = part(|v| &v.mode);
    let full = part(|v| &v.fullscreen);
    aio::kit::use_global_keys([
        ("c", Box::new(|_| _ = act!(show(Mode::Content))) as Box<dyn FnMut(_)>),
        ("s", Box::new(|_| _ = act!(show(Mode::Source)))),
        ("m", Box::new(|_| _ = act!(show(Mode::Meta)))),
        // The folder is the playlist: an arrow steps through it, Enter too
        // (in the content, where a reader is not moving through a file).
        (
            "ArrowLeft",
            Box::new(|e: aio::ui::prelude::KeyboardEvent| {
                e.prevent_default();
                _ = act!(step(-1));
            }),
        ),
        (
            "ArrowRight",
            Box::new(|e: aio::ui::prelude::KeyboardEvent| {
                e.prevent_default();
                _ = act!(step(1));
            }),
        ),
        (
            "Enter",
            Box::new(move |e: aio::ui::prelude::KeyboardEvent| {
                if mode.get_untracked() == Mode::Content {
                    e.prevent_default();
                    _ = act!(step(1));
                }
            }),
        ),
        (
            "f",
            Box::new(move |_| {
                let on = !full.get_untracked();
                _ = act!(set_fullscreen(on));
                fullscreen(on);
            }),
        ),
        // Out of sight, still running: the next `vju <file>` shows at once.
        #[cfg(not(target_arch = "wasm32"))]
        ("Escape", Box::new(|_| aio_shell::page::close())),
        #[cfg(not(target_arch = "wasm32"))]
        (
            "Mod+O",
            Box::new(|e: aio::ui::prelude::KeyboardEvent| {
                e.prevent_default();
                _ = spawn(pick_and_open());
            }),
        ),
    ]);
    rsx! {}
}

/// The window fullscreen, or back to its own size: the desktop's own
/// (Electron's `setFullScreen`), a browser tab's through the DOM.
fn fullscreen(on: bool) {
    #[cfg(not(target_arch = "wasm32"))]
    aio_shell::page::fullscreen(on);
    #[cfg(target_arch = "wasm32")]
    {
        let js = if on {
            "document.documentElement.requestFullscreen?.().catch(() => {})"
        } else {
            "document.exitFullscreen?.().catch(() => {})"
        };
        _ = aio::ui::eval(js);
    }
}

/// The whole window: the file, or a line saying how to open one. A file
/// dropped anywhere opens.
#[component]
pub fn Window() -> View {
    let current = part(|v| &v.current);
    let seq = part(|v| &v.seq);
    let mode = part(|v| &v.mode);
    aio::head::use_head(move || {
        let name = current.with(|p| file_name(p));
        let title = match mode.get() {
            _ if name.is_empty() => "vju".to_string(),
            Mode::Content => name,
            Mode::Source => format!("{name} · source"),
            Mode::Meta => format!("{name} · metadata"),
        };
        aio::head::Head::title(title)
    });
    rsx! {
        main {
            class: "window",
            "data-t": "window",
            ondragover: move |e| e.prevent_default(),
            ondrop: move |e| {
                e.prevent_default();
                if let Some(path) = e.data_transfer().get_as_text().and_then(|t| crate::links::dropped(&t)) {
                    act!(open(path));
                }
            },
            if current.with(String::is_empty) {
                Empty {}
            } else {
                File { key: "{seq}", path: current.get() }
            }
        }
    }
}

/// The system's open dialog, then the file.
#[cfg(not(target_arch = "wasm32"))]
async fn pick_and_open() {
    let ask = aio_shell::page::Pick { title: "Open a file".into(), folder: false, start_in: None, filters: Vec::new() };
    match aio_shell::page::pick(&ask).await {
        Ok(Some(path)) => _ = act!(open(path)),
        Ok(None) => {}
        Err(e) => aio::kit::toast(format!("No open dialog: {e}"), aio::kit::Tone::Error),
    }
}

/// Open from the tray's menu.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_dialog() {
    aio_shell::page::show();
    _ = spawn(pick_and_open());
}

/// Nothing open: how to open a file, and the keys. A browser tab picks
/// with a file input (it has no dialog and no paths).
#[component]
fn Empty() -> View {
    rsx! {
        div { class: "empty", "data-t": "empty",
            p { "Drop a file · Ctrl+O" }
            p { class: "keys", "c content · s source · m metadata · ← → next file · Enter next · f fullscreen · Esc hide" }
            Picker {}
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[component]
fn Picker() -> View {
    rsx! {}
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Picker() -> View {
    rsx! {
        input {
            r#type: "file", "data-t": "pick", "aria-label": "Open a file",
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

/// One open file. Its util runs once per open (`key` is the open's `seq`):
/// switching between content and metadata reads nothing again. The source
/// is read only when asked for.
#[component]
fn File(path: String) -> View {
    let mode = part(|v| &v.mode);
    let at = path.clone();
    let read = resource(move || read_file(at.clone()));
    rsx! {
        if mode.get() == Mode::Source {
            Source { path: path.clone() }
        } else {
            Suspense { fallback: rsx! { Waiting {} }, Loading { read, meta: mode.get() == Mode::Meta } }
        }
    }
}

async fn read_file(path: String) -> Result<Read, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::reader::read(path).await
    }
    #[cfg(target_arch = "wasm32")]
    {
        match vju_readers::inline::held(&path) {
            Some(bytes) => vju_readers::inline::read_bytes(&path, &bytes).map(|doc| Read { doc }),
            None => Err(format!("{path} was picked in another tab: pick it again")),
        }
    }
}

/// A spinner, only once a read is slow enough to see (a fast one never
/// flashes it).
#[component]
fn Waiting() -> View {
    rsx! { div { class: "loading", "data-t": "loading", aio::kit::Spinner { label: "Reading…" } } }
}

/// The file's own bytes: text, or a hexdump of a binary's start.
#[component]
fn Source(path: String) -> View {
    // The name says which language the text is coloured as.
    let lang = vju_doc::registry::of_name(&file_name(&path)).map(|f| f.id).unwrap_or_default();
    let read = resource(move || {
        let path = path.clone();
        async move {
            #[cfg(not(target_arch = "wasm32"))]
            {
                crate::reader::source(path).await
            }
            #[cfg(target_arch = "wasm32")]
            {
                vju_readers::inline::held(&path)
                    .map(|b| vju_doc::source::source(&b[..b.len().min(vju_doc::schema::TEXT_CAP)], b.len() as u64))
                    .ok_or_else(|| format!("{path} was picked in another tab: pick it again"))
            }
        }
    });
    rsx! {
        Suspense { fallback: rsx! { Waiting {} }, Sourced { read, lang } }
    }
}

#[component]
fn Sourced(read: Prop<Resource<Result<Body, String>>>, lang: &'static str) -> View {
    match read.with(|r| *r).suspend()? {
        Ok(Body::Text { text, .. }) => code("source", &text, lang),
        Ok(Body::Hex { lines, .. }) => rsx! { pre { class: "pre hex", "data-t": "source", {lines.join("\n")} } },
        Ok(_) => rsx! {},
        Err(why) => problem(why),
    }
}

/// The read's answer: its content, or its metadata (`meta`).
#[component]
fn Loading(read: Prop<Resource<Result<Read, String>>>, meta: bool) -> View {
    match read.with(|r| *r).suspend()? {
        Ok(read) if meta => rsx! { Metadata { doc: read.doc } },
        Ok(read) => document::body(read.doc),
        Err(why) => problem(why),
    }
}

/// Text as code: every line numbered, its tokens coloured as `lang`
/// reads them (`vju_doc::highlight`). The page is made of the text
/// escaped, so nothing a file holds is markup; `--digits` is the width
/// the line numbers take.
fn code(t: &'static str, text: &str, lang: &str) -> View {
    let digits = text.lines().count().max(1).to_string().len();
    let html = vju_doc::highlight::page(text, lang);
    rsx! { pre { class: "pre code", "data-t": t, style: "--digits: {digits}", dangerous_inner_html: html } }
}

fn problem(why: String) -> View {
    rsx! {
        div { class: "problem", "data-t": "problem",
            aio::kit::Alert { tone: aio::kit::Tone::Error, title: "Cannot show this file", p { "{why}" } }
        }
    }
}

/// Everything known about the file: what it is, then what its reader and
/// the file system said, then what the reader noticed.
#[component]
fn Metadata(doc: Doc) -> View {
    let label = vju_doc::registry::by_id(&doc.format).map(|f| f.label()).unwrap_or(doc.mime.as_str()).to_string();
    let mut rows = vec![
        vju_doc::Meta::new("name", doc.name.clone()),
        vju_doc::Meta::new("format", format!("{label} ({})", doc.format)),
        vju_doc::Meta::new("mime", doc.mime.clone()),
        vju_doc::Meta::new("reader", doc.family.clone()),
    ];
    if !doc.summary.is_empty() {
        rows.push(vju_doc::Meta::new("summary", doc.summary.clone()));
    }
    rows.extend(doc.meta.iter().cloned());
    rsx! {
        div { class: "meta", "data-t": "meta",
            for note in doc.notes.clone() {
                aio::kit::Alert { key: "{note}", tone: aio::kit::Tone::Warn, p { "{note}" } }
            }
            dl { class: "meta-grid",
                for (i, m) in rows.into_iter().enumerate() {
                    div { key: "{i}", class: "meta-row",
                        dt { "{m.k}" }
                        dd { "{m.v}" }
                    }
                }
            }
        }
    }
}

/// The smallest view the window shrinks to for small content (a 16 px
/// icon still gets a window a person can see and grab), in CSS px.
const MIN_VIEW: (u32, u32) = (320, 240);

/// The window sized to show `width` × `height` CSS px of content whole: as
/// large as that, at most 90 % of the screen (keeping its shape), at least
/// [`MIN_VIEW`]; centred on the screen it is on. A size of 0 changes
/// nothing. Answers the view's size once the page has laid out again.
async fn fit_window(width: u32, height: u32) -> (f64, f64) {
    use aio::ui::EvalExt;
    let js = format!(
        "const [iw, ih] = [{width}, {height}];
        if (iw > 0 && ih > 0) {{
          const k = Math.min(1, screen.availWidth * 0.9 / iw, screen.availHeight * 0.9 / ih);
          const w = Math.max({mw}, Math.round(iw * k)), h = Math.max({mh}, Math.round(ih * k));
          const [fw, fh] = [outerWidth - innerWidth, outerHeight - innerHeight];
          resizeTo(w + fw, h + fh);
          moveTo(screen.availLeft + (screen.availWidth - w - fw) / 2, screen.availTop + (screen.availHeight - h - fh) / 2);
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        }}
        return [innerWidth, innerHeight];",
        mw = MIN_VIEW.0,
        mh = MIN_VIEW.1,
    );
    aio::ui::eval(&js).join().await.unwrap_or((f64::from(width), f64::from(height)))
}

/// The last part of a path, as the title shows it: the platform's own
/// separator decides where the name starts (a backslash is a name on
/// Linux, not a separator), and no title is ever longer than a title
/// needs — a dragged wall of text says its head and tail, not itself.
fn file_name(path: &str) -> String {
    let name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    vju_doc::clip(&name, 120)
}

/// A page in its frame, once clicked, has the keyboard: its keys are handed
/// to the window's own shortcuts, but for typing in a field and Enter on a
/// link. A link opens outside, as Markdown's do: followed in the frame it
/// would put an error page in the file's place.
const FRAME: &str = r#"for (const f of document.querySelectorAll('iframe.html')) {
  const hook = () => {
    const d = f.contentDocument;
    if (!d || d.vjuHooked) return;
    d.vjuHooked = true;
    d.addEventListener('keydown', (e) => {
      if (e.target.closest?.('input, textarea, select') || (e.key === 'Enter' && e.target.closest?.('a, button, summary'))) return;
      const { key, code, ctrlKey, shiftKey, altKey, metaKey, repeat } = e;
      const copy = new KeyboardEvent('keydown', { key, code, ctrlKey, shiftKey, altKey, metaKey, repeat, bubbles: true, cancelable: true });
      if (!document.querySelector('[data-aio-keys]').dispatchEvent(copy)) e.preventDefault();
    });
    const follow = (e) => {
      const a = e.target.closest?.('a, area');
      const to = a?.getAttribute('href') ?? a?.getAttribute('xlink:href');
      if (to == null) return;
      e.preventDefault();
      if (to.startsWith('#')) {
        let id = to.slice(1);
        try { id = decodeURIComponent(id); } catch {}
        (d.getElementById(id) ?? d.getElementsByName(id)[0])?.scrollIntoView();
      } else if (/^(https?|mailto):/i.test(to)) window.open(to, '_blank', 'noopener');
    };
    d.addEventListener('click', follow);
    d.addEventListener('auxclick', follow);
  };
  f.addEventListener('load', hook);
  if (f.contentDocument?.readyState === 'complete' && f.contentDocument.URL === 'about:srcdoc') hook();
}"#;

/// The content: one view per kind, nothing parsed here.
mod document {
    use super::*;

    pub fn body(doc: Doc) -> View {
        content(doc.name, doc.path, doc.body)
    }

    /// One body, by kind: the reader decided, the window paints.
    fn content(name: String, path: String, body: Body) -> View {
        match body {
            Body::Text { text, lang, mono: true, .. } => code("text", &text, lang.as_deref().unwrap_or_default()),
            Body::Text { text, .. } => rsx! { pre { class: "pre prose", "data-t": "text", {text} } },
            Body::Markdown { source } => markdown(&source, &path),
            Body::Html { html } => rsx! {
                iframe {
                    class: "html",
                    "data-t": "html",
                    sandbox: "allow-same-origin",
                    srcdoc: "{html}",
                    onmounted: move |_| _ = aio::ui::eval(FRAME),
                }
            },
            Body::Image { src, width, height, .. } => rsx! { Picture { src, name, width, height } },
            Body::Audio { src, .. } => rsx! {
                div { class: "media", "data-t": "audio",
                    audio { src: "{src}", controls: true, preload: "metadata" }
                }
            },
            Body::Video { src, width, height, .. } => rsx! {
                div {
                    class: "media",
                    "data-t": "video",
                    onmounted: move |_| _ = spawn(async move { _ = fit_window(width, height).await }),
                    video { src: "{src}", controls: true, preload: "metadata", class: "player" }
                }
            },
            Body::Table { columns, rows, total, mono } => table_view(columns, rows, total, mono),
            Body::Sheets { sheets } => rsx! { SheetsView { sheets } },
            Body::Tree { nodes } => tree_view(nodes),
            Body::Archive { entries, peek } => archive_view(entries, peek),
            Body::Hex { lines, .. } => rsx! { pre { class: "pre hex", "data-t": "hex", {lines.join("\n")} } },
            Body::Pages { pages } => pages_view(pages),
            Body::Cues { cues } => cues_view(cues),
            Body::Cards { cards } => cards_view(cards),
            Body::Diff { hunks } => diff_view(hunks),
            Body::Sections { sections } => sections_view(sections),
            Body::Font { families, style, glyphs, upem, src } => rsx! {
                FontView { name, families, style, glyphs, upem, src }
            },
            Body::Unsupported { why, preview } => rsx! {
                div { class: "unsupported", "data-t": "unsupported",
                    aio::kit::EmptyState { title: rsx! { "No preview" }, description: rsx! { p { "{why}" } } }
                    if let Some(preview) = preview {
                        {content(name, path, *preview)}
                    }
                }
            },
            Body::None => rsx! { div { "data-t": "nothing" } },
        }
    }

    /// Markdown as a page (`vju_doc::markdown`): what the file holds is
    /// escaped there, so nothing in it is markup but what the page made. A
    /// picture it names by path is the one beside `file`.
    fn markdown(source: &str, file: &str) -> View {
        let html = vju_doc::markdown::page(source, |picture| crate::links::beside(file, picture));
        rsx! { div { class: "aio-md md", "data-t": "md", dangerous_inner_html: html } }
    }

    /// A picture at its own size: the window takes the picture's size
    /// (shrunk to fit the screen, never below [`MIN_VIEW`]), then shows it
    /// whole and centred, never enlarged; then zoom and pan. No size known
    /// (an SVG without one): centred by the page alone, the window as it is.
    ///
    /// Fullscreen (`f`) is another way of showing it: the picture fills the
    /// screen, its shape kept — letterboxed and centred by the page itself.
    /// Zoom and pan wait until the window is back.
    #[component]
    fn Picture(src: String, name: String, width: u32, height: u32) -> View {
        let full = part(|v| &v.fullscreen);
        let fit = signal(|| None::<aio::kit::ZoomView>);
        let size = (f64::from(width), f64::from(height));
        rsx! {
            div {
                // The two ways are different mounts: fullscreen fits nothing
                // (the page fills it), windowed fits the window — so `f`
                // remounts, and each mount starts clean.
                key: "{full.get()}",
                class: "image",
                "data-t": "image",
                onmounted: move |_| {
                    if full.get_untracked() {
                        return;
                    }
                    _ = spawn(async move {
                        let view = fit_window(width, height).await;
                        fit.set(Some(aio::kit::fit_view(size, view, 0.0, (0.001, 1.0))));
                    });
                },
                if full.get() {
                    img { class: "fill", src: "{src}", alt: "{name}" }
                } else if width == 0 || height == 0 {
                    img { class: "plain", src: "{src}", alt: "{name}" }
                } else if let Some(v) = fit.get() {
                    aio::kit::ZoomPan { "data-t": "zoom", initial: v, min_scale: 0.01, max_scale: 64.0,
                        img { src: "{src}", alt: "{name}", width: "{width}", height: "{height}" }
                    }
                }
            }
        }
    }

    fn table_view(columns: Vec<String>, rows: Vec<Vec<String>>, total: usize, mono: bool) -> View {
        let shown = rows.len();
        let width = columns.len();
        // A table that numbers its rows itself needs no second count.
        let count = columns.first().is_none_or(|c| c != "#");
        // A column of amounts alone lines up on the right, its name too.
        let classes: Vec<&str> = (0..width)
            .map(|j| {
                let mut cells = rows.iter().filter_map(|r| r.get(j)).filter(|c| !c.is_empty()).peekable();
                if cells.peek().is_some() && cells.all(|c| is_amount(c)) { "amount" } else { "" }
            })
            .collect();
        let body = rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| {
                let cells = (0..width)
                    .map(|j| {
                        let text = row.get(j).cloned().unwrap_or_default();
                        rsx! { td { key: "{j}", class: classes[j], "{text}" } }
                    })
                    .collect::<Vec<_>>();
                rsx! {
                    tr { key: "{i}",
                        if count { td { class: "num", "{i + 1}" } }
                        {cells}
                    }
                }
            })
            .collect::<Vec<_>>();
        let heads: Vec<(String, &str)> = columns.into_iter().zip(classes).collect();
        rsx! {
            div { class: "table-body", "data-t": "table",
                div { class: "scroll",
                    table { class: if mono { "cells mono" } else { "cells" },
                        thead { tr {
                            if count { th { class: "num", "#" } }
                            // By place: two columns may share a name.
                            for (j, (c, class)) in heads.into_iter().enumerate() {
                                th { key: "{j}", class, "{c}" }
                            }
                        } }
                        tbody { {body} }
                    }
                }
                if shown < total {
                    p { class: "table-note", "The first {shown} of {total} rows." }
                }
            }
        }
    }

    /// A workbook: a tab a sheet (under the cells, where a spreadsheet
    /// keeps them), and the open sheet. It opens on its first sheet that
    /// is not hidden.
    #[component]
    fn SheetsView(sheets: Vec<Sheet>) -> View {
        let first = sheets.iter().position(|s| !s.hidden).unwrap_or(0);
        let open = signal(move || first);
        let tabs: Vec<(usize, String, bool)> =
            sheets.iter().enumerate().map(|(i, s)| (i, s.name.clone(), s.hidden)).collect();
        let many = sheets.len() > 1 || sheets.iter().any(|s| s.hidden);
        // The body runs once: what follows the open tab reads it in a hole.
        rsx! {
            div { class: "sheets-body", "data-t": "sheets",
                {sheets.get(open.get()).cloned().map(|sheet| rsx! { div { class: "sheet", {sheet_view(sheet)} } })}
                if many {
                    div { class: "sheet-tabs", role: "tablist",
                        for (i, name, hidden) in tabs {
                            button {
                                key: "{i}",
                                class: if i == open.get() { "sheet-tab on" } else { "sheet-tab" },
                                role: "tab",
                                "aria-selected": "{i == open.get()}",
                                "data-t": "sheet-tab",
                                onclick: move |_| open.set(i),
                                "{name}"
                                if hidden {
                                    span { class: "sheet-hidden", " (hidden)" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// One sheet: its cells under their letters and row numbers, merged
    /// cells merged, a computed cell marked and saying its formula.
    fn sheet_view(sheet: Sheet) -> View {
        use std::collections::HashMap;
        let (height, width) = (sheet.rows.len() as u32, sheet.columns.len() as u32);
        let (note, columns) = (sheet.note, sheet.columns);
        // A merge's first cell spans it; the cells it covers are not drawn.
        let mut spans: HashMap<(u32, u32), (u32, u32)> = HashMap::new();
        for [row, col, rows, cols] in sheet.merges {
            let (rows, cols) = (rows.min(height.saturating_sub(row)), cols.min(width.saturating_sub(col)));
            if rows == 0 || cols == 0 || spans.len() as u64 > u64::from(height) * u64::from(width) {
                continue;
            }
            for r in row..row + rows {
                for c in col..col + cols {
                    spans.insert((r, c), (0, 0));
                }
            }
            spans.insert((row, col), (rows, cols));
        }
        let formulas: HashMap<(u32, u32), String> =
            sheet.formulas.into_iter().map(|f| ((f.row, f.col), f.text)).collect();
        let body = sheet
            .rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| {
                let cells = row
                    .into_iter()
                    .enumerate()
                    .filter_map(|(j, text)| {
                        let at = (i as u32, j as u32);
                        let (rows, cols) = spans.get(&at).copied().unwrap_or((1, 1));
                        if rows == 0 {
                            return None;
                        }
                        let formula = formulas.get(&at).cloned().unwrap_or_default();
                        Some(rsx! {
                            td {
                                key: "{j}",
                                class: match (formula.is_empty(), is_amount(&text)) {
                                    (true, false) => "",
                                    (true, true) => "amount",
                                    (false, false) => "fx",
                                    (false, true) => "fx amount",
                                },
                                rowspan: "{rows}",
                                colspan: "{cols}",
                                title: "{formula}",
                                "{text}"
                            }
                        })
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
            div { class: "scroll",
                table { class: "cells sheet-cells",
                    thead { tr {
                        th { class: "num" }
                        for (j, c) in columns.into_iter().enumerate() {
                            th { key: "{j}", "{c}" }
                        }
                    } }
                    tbody { {body} }
                }
            }
            if !note.is_empty() {
                p { class: "table-note", "{note}" }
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
        rsx! { div { class: "tree-body", "data-t": "tree", {rows} } }
    }

    fn archive_view(entries: Vec<Entry>, peek: Option<vju_doc::Peek>) -> View {
        // What else the archive says of a member (its date, its rights)
        // gets a column when one does.
        let noted = entries.iter().any(|e| !e.note.is_empty());
        let rows = entries
            .into_iter()
            .enumerate()
            .map(|(i, e)| {
                let size = vju_doc::human_size(e.size);
                let packed = if e.packed > 0 { vju_doc::human_size(e.packed) } else { String::new() };
                rsx! {
                    tr { key: "{i}",
                        td { "{e.name}" }
                        td { class: "num", "{size}" }
                        td { class: "num", "{packed}" }
                        td { "{e.method}" }
                        if noted {
                            td { class: "about", "{e.note}" }
                        }
                    }
                }
            })
            .collect::<Vec<_>>();
        rsx! {
            div { class: "archive-body", "data-t": "archive",
                div { class: "scroll",
                    table { class: "cells mono",
                        thead { tr { th { "name" } th { "size" } th { "packed" } th { "method" } if noted { th { "details" } } } }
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

    fn pages_view(pages: Vec<vju_doc::Page>) -> View {
        let rows = pages
            .into_iter()
            .map(|p| {
                let (index, text, image) = (p.index, p.text, p.image);
                rsx! {
                    section { key: "{index}", class: "page",
                        h3 { class: "page-head", "Page {index}" }
                        if !image.is_empty() {
                            img { class: "page-img", src: "{image}", alt: "Page {index}", loading: "lazy" }
                        }
                        if !text.is_empty() {
                            div { class: "prose", {text} }
                        }
                    }
                }
            })
            .collect::<Vec<_>>();
        rsx! { div { class: "pages-body", "data-t": "pages", {rows} } }
    }

    fn cues_view(cues: Vec<vju_doc::Cue>) -> View {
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

    fn cards_view(cards: Vec<vju_doc::Card>) -> View {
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

    fn diff_view(hunks: Vec<vju_doc::Hunk>) -> View {
        let mut lines = Vec::new();
        for (i, h) in hunks.into_iter().enumerate() {
            let head = h.header.clone();
            lines.push(rsx! { span { key: "{i}", class: "hunk-head", "{head}\n" } });
            for (j, l) in h.lines.into_iter().enumerate() {
                let class = match l.sign.as_str() {
                    "+" => "add",
                    "-" => "del",
                    _ => "same",
                };
                lines.push(rsx! { span { key: "{i}-{j}", class: "{class}", "{l.sign}{l.text}\n" } });
            }
        }
        rsx! { div { class: "diff-body scroll", "data-t": "diff", pre { class: "pre", {lines} } } }
    }

    fn sections_view(sections: Vec<vju_doc::Section>) -> View {
        let rows = sections
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let offset = format!("0x{:x}", s.offset);
                let size = vju_doc::human_size(s.size);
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
                table { class: "cells mono",
                    thead { tr { th { "section" } th { "offset" } th { "size" } th { "note" } } }
                    tbody { {rows} }
                }
            }
        }
    }

    /// A font drawn in itself: `src` (the font, as a `data:` URL) is loaded
    /// as a face of its own — an `@font-face` under a family name no other
    /// font has — and the sample is set in it once the engine took it. A
    /// font the engine cannot load (no `src`: a Type 1; or a broken file)
    /// shows its name in the window's own font, and says so instead of
    /// passing for a sample.
    #[component]
    fn FontView(name: String, families: Vec<String>, style: String, glyphs: u32, upem: u16, src: String) -> View {
        use aio::ui::EvalExt;
        use std::hash::{Hash, Hasher};
        // It goes into a CSS string: one that could end that string is no font.
        let src = if src.contains(['"', '\\', '\n']) { String::new() } else { src };
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        src.hash(&mut hash);
        let face = format!("vju-font-{:x}", hash.finish());
        // `None` while the engine loads it, then whether it took it.
        let drawn = signal(|| if src.is_empty() { Some(false) } else { None });
        let load = (!src.is_empty()).then(|| {
            format!(
                "try {{ return (await document.fonts.load('16px \"{face}\"')).some((f) => f.status === 'loaded'); }}
                catch {{ return false; }}"
            )
        });
        let title = if families.is_empty() { name } else { families.join(", ") };
        rsx! {
            div {
                key: "{src}",
                class: "font-body",
                "data-t": "font",
                onmounted: move |_| {
                    if let Some(js) = load.clone() {
                        _ = spawn(async move { drawn.set(Some(aio::ui::eval(&js).join().await.unwrap_or(false))) });
                    }
                },
                if !src.is_empty() {
                    style { "@font-face {{ font-family: \"{face}\"; src: url(\"{src}\"); }}" }
                }
                if drawn.get() == Some(true) {
                    div { class: "font-sample drawn", "data-t": "font-sample", style: "--vju-font: \"{face}\"",
                        p { class: "font-title", "{title}" }
                        for px in [14, 20, 28, 40] {
                            p { key: "{px}", style: "font-size: {px}px", "The quick brown fox jumps over the lazy dog" }
                        }
                        p { "ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz" }
                        p { "0123456789 .,:;!? ()[]{{}} &@#%*+-=/ \"'" }
                    }
                } else if drawn.get() == Some(false) {
                    div { class: "font-sample", "data-t": "font-plain",
                        p { class: "font-title", "{title}" }
                        p { class: "table-note", "Not drawn in this font: the window cannot load it." }
                    }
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

/// Whether a cell reads as a number, an amount or a share: those line up
/// on their right, as a spreadsheet sets them.
fn is_amount(cell: &str) -> bool {
    let digit = |c: char| c.is_ascii_digit();
    // A sign leads, or follows an exponent: `2024-01-02` is a date.
    let signed = |c: char, before: Option<char>| {
        matches!(c, '-' | '−' | '+') && before.is_none_or(|b| !digit(b) && b != ' ' || b == 'E')
    };
    cell.len() <= 40
        && cell.contains(digit)
        && cell
            .chars()
            .scan(None, |prev, c| Some((prev.replace(c), c)))
            .all(|(before, c)| digit(c) || " .,%()$€£¥eE\u{a0}\u{202f}".contains(c) || signed(c, before))
}

#[cfg(test)]
mod tests {
    use super::{file_name, is_amount};

    #[test]
    fn numbers_and_amounts_line_up_on_the_right() {
        for yes in ["0", "-1,234.50", "12 %", "€3.20", "1.5E-07", "(12)"] {
            assert!(is_amount(yes), "{yes}");
        }
        for no in ["", "-", "e", "Model 01", "3 cars", "0x1f", "v1.2", "2024-01-02", "03:04", "1/2"] {
            assert!(!is_amount(no), "{no}");
        }
    }

    /// The title's name: the platform's own separator decides where it
    /// starts — a backslash is a name on Linux, not a separator — and it
    /// is never longer than a title needs: a dragged wall of text says
    /// its head and its tail, not itself.
    #[test]
    fn the_titles_name_is_the_whole_last_part_and_never_a_wall() {
        assert_eq!(file_name("/tmp/a.md"), "a.md");
        assert_eq!(file_name("Cargo.toml"), "Cargo.toml");
        assert_eq!(file_name(""), "", "nothing open: no name");
        #[cfg(not(windows))]
        assert_eq!(file_name("/tmp/back\\slash.txt"), "back\\slash.txt", "a backslash is a name on Linux");
        let long = format!("/tmp/{}", "a".repeat(500));
        let shown = file_name(&long);
        assert_eq!(shown.chars().count(), 120, "{shown}");
        assert!(shown.contains('…'), "{shown}");
        assert!(shown.starts_with('a') && shown.ends_with('a'), "head and tail of the wall: {shown}");
    }
}
