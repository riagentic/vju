# view

One window that opens any file, and shows nothing but the file. A picture
opens as a picture, a table as a table, a document as a document, an
archive as its members — and a format whose extension lies is read for
what it really is.

```
view notes.md             # open a file from a terminal
view                      # then Ctrl+O, or drop a file on the window
```

| key | shows |
|---|---|
| `c` | the content (what it opens with) |
| `s` | the source: its text, or a hexdump of a binary's first 64 KB |
| `m` | the metadata: format, detection, what its reader found, path, times, permissions |
| `Esc` | hides the window to the tray; the app keeps running |
| `Ctrl+O` | the open dialog (the tray's Open… too) |

A picture or a video sizes the window to itself: its own size, shrunk to
90 % of the screen when larger, at least 320 × 240, centred. Other files
keep the window as it is.

Closing the window hides it to the tray (a desktop without a tray
minimizes it): the app stays up, so the next `view <file>` hands its path
to it and the file shows at once.

## How it is put together

The window does no parsing at all. For each file it starts two small
processes and draws their answers:

```
view (aio-rs + Electron)
  └─ view-detect <file>            what is it really?  (signature, not just the name)
       └─ view-read-<family> <file> <format>   one util per family, reading it
            └─ JSON: { meta, body: { kind, … } }
```

| crate | what it is |
|---|---|
| `src/`, `app/` | the window: the file in one of three modes, one view per content kind; the tray |
| `doc/` | `view-doc`: the one document shape (`Doc`, `Body`, …), the format registry (201 formats) and the source view's text helpers. No I/O, no heavy dependency |
| `readers/` | `view-readers`: the detector and 18 utils, one binary each |

**Why one process per file.** A reader that linked every decoder would be
large and slow to start, and 10 000 formats would make it enormous. Here
`view-read-text` starts in a few milliseconds and holds no image codec;
only the util for the file's family is ever run. The detector is a
separate, tiny process so a wrong extension or a missing one costs one
fork — not a mis-parse.

**What the util decides.** Each util reads the file's bytes and answers
with metadata plus exactly one body kind: `text`, `markdown`, `html`,
`image`, `audio`, `video`, `table`, `tree`, `archive`, `hex`, `pages`,
`cues`, `cards`, `diff`, `sections`, `font`, `unsupported`, `none`. The
window has one view per kind (`src/ui.rs`) and paints what it is given —
it never parses the file. The source view (`s`) is the one thing it reads
itself, and only when asked: the file's first 2 MB, shown as text or as
a hexdump (`view-doc`'s `source`). Every util's metadata ends with what
the file system says (path, times, permissions, owner), added once in
`run()`.

**The browser does the easy half.** HTML opens in a sandboxed frame;
pictures, audio and video are served over the window's own
`aio://app/file/…` route. Only what a browser cannot show (PDF text,
Office, archives, fonts, executables, SQLite, subtitles …) needs real
parsing in its util — the same readers' code a browser tab or an APK
calls in-process.

## Adding a format

1. Add it to `doc/src/registry.rs`: id, family, MIME, label, extensions.
2. Teach the detector its signature in `readers/src/detect.rs` (or let the
   extension name it). A lie between name and content is reported as a note.
3. Implement `read` in the family's module under `readers/src/` (add one
   module, its `src/bin/` main and one `[[bin]]` in `app/Cargo.toml` only
   when it is a new family).
4. If the content needs a view the window lacks, add one `Body` variant in
   `doc/src/schema.rs` and one `match` arm in `src/ui.rs`.

A new format in an existing family is a registry line and a branch — no
new process.

## The utils' binaries

`ax dev` and `ax test` build them beside the app (they are bins of the
launcher package, which is what makes `ax` build them). The window finds
them next to its own executable, or in `$VIEW_READERS`.

Two builds start no util: a browser tab (it holds a file's bytes, never a
path) and Android (an APK holds the library, no utils). Both read in the
page/app through the readers' own code (`readers/src/inline.rs`), so the
same document and the same views come out.

`ax build` packs the window alone (its `stage`/`mac_app` copy one binary),
so the release artifact is one `sh pack.sh` away: it runs `ax build`, then
puts `view-detect` and every `view-read-*` beside the binary and repacks.
Linux sizes of what that makes:

| | release |
|---|---|
| the window | 6.7 MB |
| all 19 utils together | 10.3 MB |
| `view-read-text` (code, config, logs) | 473 KB |

Only the util a file needs is started, so the sum is disk, not memory or
start-up time. On macOS the utils must go inside the `.app`'s
`Contents/MacOS/` (codesign will not take code in `Resources/`); on
Windows, beside `view.exe`. The window names the util and the folder it
looked in when one is missing.

## Development

```sh
ax dev view       # the window; a Rust edit hot-patches, CSS shows at once
ax test view      # 65 tests: schema, registry, every util, the window
ax lint view      # hooks, a11y, contrast, clippy
```

A fresh clone builds as it is: Cargo.toml takes aio-rs from git (v0.6.1),
Cargo.lock pins its commit. Needs `ax`
(`cargo install --locked --git https://github.com/riagentic/aio-rs aio-rs-cli`),
then `ax setup` once per machine.
