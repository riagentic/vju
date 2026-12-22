# view

One window that opens any file, and shows nothing but the file. A picture
opens as a picture, a table as a table, a document as a document, an
archive as its members, a drawing as a drawing — and a format whose
extension lies is read for what it really is.

```
view notes.md             # open a file from a terminal
view                      # then Ctrl+O, or drop a file on the window
```

| key | shows |
|---|---|
| `c` | the content (what it opens with) |
| `s` | the source: its text, or a hexdump of a binary's first 64 KB |
| `m` | the metadata: format, detection, what its reader found, path, times, permissions |
| `←` `→` | the previous / next file in this file's folder (names in natural order, wrapping) |
| `Enter` | the next file, in the content (in source or metadata it stays) |
| `f` | fullscreen, or back |
| `Esc` | hides the window to the tray; the app keeps running |
| `Ctrl+O` | the open dialog (the tray's Open… too) |

A picture or a video sizes the window to itself: its own size, shrunk to
90 % of the screen when larger, at least 320 × 240, centred. Other files
keep the window as it is.

Closing the window hides it to the tray (a desktop without a tray
minimizes it): the app stays up, so the next `view <file>` hands its path
to it and the file shows at once.

Every known format opens: when its reader has no picture of it (a STEP
part, a picture packed in a way no decoder here knows, a damaged file),
the window says why and shows the file's own bytes as text or a
hexdump under it. Nothing dead-ends. Only a key or a certificate that
cannot be read keeps its bytes to itself: it may hold a secret.

1107 formats open today: [formats.md](formats.md) lists every one, by
family, with what the window shows of it.

## How it is put together

The window does no parsing of its own. For each file it starts two small
processes and draws their answers:

```
view (aio-rs + Electron)
  └─ view-detect <file>            what is it really?  (signature, not just the name)
       └─ view-read-<family> <file> <format>   one util per family, reading it
            └─ JSON: { meta, body: { kind, … } }
```

When those utils are not beside the app (a fresh `ax dev` builds the
window alone) or one fails, the same readers run inside the window, so
the file still opens — the window then reads it in-process (the metadata
says so). A browser tab and Android always read in-process: neither has
utils.

| crate | what it is |
|---|---|
| `src/`, `app/` | the window: the file in one of three modes, one view per content kind; the tray |
| `doc/` | `view-doc`: the one document shape (`Doc`, `Body`, …), the format registry (1107 formats, written out in `formats.md`; one file a family of them in `doc/src/packs/`) and the source view's text helpers. No I/O, no heavy dependency |
| `readers/` | `view-readers`: the detector and 23 utils, one binary each |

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

**What a file is.** Its content says first: a signature, then the shape
of its text (a ZIP is named by the members it really holds). Its name
says last — its whole name (`Makefile`, `Dockerfile`, `.env`) before its
extension. Text under a binary's name opens as text.

**Drawings and documents.** Models (STL, OBJ, glTF, PLY, 3MF, COLLADA,
VRML, voxels…) are drawn shaded, in their colours and textures; DXF from
its own 2D entities; boards (KiCad, Gerber, Excellon), chip layouts,
plotter files, embroidery and G-code as what they make. STEP, IGES, IFC
and DWG tell their facts, and a DWG's or a FreeCAD file's own preview is
shown. Office 97's compound files (`.doc`, `.xls`, `.ppt`) are read by
their own streams, with their emphasis, lists and formulas; OOXML and
OpenDocument by their XML parts — tables, lists, notes, pictures, charts
drawn with their numbers under them, a sheet's cells with their number
formats. PDF and PostScript pages are drawn through Poppler and
Ghostscript when those are installed, and read as text when they are not.
XPS pages and comic books show page by page. Archives list their members:
ZIP, TAR, RPM, deb, ISO 9660, disk and file-system images, installers and
the old packers; some need the 7-Zip tool, and say so.

**Markdown** shows as GitHub shows it: tables, task lists, footnotes,
coloured code, the pictures beside the file. HTML inside it stays words,
and a link opens only the web, mail or a section of the page.

**Data, keys and databases.** JSON keeps its keys in the file's order;
JSON5, JSONC and Hjson parse like it; a notebook reads as its page. A
table finds its own delimiter. A certificate, a request, a revocation
list, a PKCS#7 or PKCS#12 bundle, a PGP block and an SSH key are read
field by field from their DER or packets — a private key's material is
never shown: it is named, sized and fingerprinted. A SQLite file shows
every table's columns and first rows,
read from its pages: nothing is executed.

**Sound and video.** Duration, size, codec and tags come from the file's
own header. What the window's engine plays, it plays. What it cannot —
a container (AVI, WMV/WMA, FLV, 3GP, MPEG, M2TS, AIFF, AMR, AC-3,
WavPack, RealMedia, tracker modules…) or a codec inside a container it
does open (HEVC, MPEG-2, AC-3, ALAC) — goes through ffmpeg when it is
installed: converted once (WebM with VP8 and Opus for a film, Ogg Opus
for sound) into `$XDG_CACHE_HOME/view-media`, kept under a gigabyte.
Without ffmpeg they open with their container, codec and duration, and say
so. `$VIEW_FFMPEG` names another ffmpeg; `$VIEW_MEDIA_CACHE` another
folder.

**Pictures and fonts.** TIFF, TGA, DDS, Netpbm, OpenEXR, HDR, QOI, a
Photoshop file's composite and an Apple icon's largest picture are
decoded to a PNG; a photo says what its camera wrote; an animation counts
its frames. Windows metafiles are played into drawings. A font is drawn
in itself: the window loads the file as a web font and sets a sample in
it, and a font no browser loads (Type 1, console and X11 bitmaps) is a
sheet of its glyphs.

**Science, maps and games.** Tracks, shapes and map extracts are drawn on
a graticule; molecules as a chemist draws them, proteins by their
backbone; sequences, alignments and variants are tables; sky images,
DICOM pictures and brain volumes are drawn. What names a patient, and
every date, is withheld from a medical file (a label burned into the
picture itself is drawn). A ROM tells its header, its checksums proven; a
chess or Go game is played to its last position; a Minecraft world is its
tree.

**The browser does the easy half.** HTML opens in a sandboxed frame;
pictures, audio and video are served over the window's own
`aio://app/file/…` route. Only what a browser cannot show (PDF text,
Office, archives, fonts, executables, SQLite, subtitles …) needs real
parsing in its util — the same readers' code a browser tab or an APK
calls in-process.

## Adding a format

1. Add it to its pack in `doc/src/packs/`: id, family, MIME, label,
   extensions (a whole file name goes in `NAMES`; an extension has one
   owner, others share it by content). Then
   `VIEW_WRITE_FORMATS=1 cargo test -p view-doc formats_md` rewrites
   `formats.md`; a test fails while the two differ.
2. Teach the detector its signature in the pack's `readers/src/sig/` file
   (or let the extension name it); when the extension means something else
   too, the bytes that deny the name go in `refuted` (`detect.rs`). A lie
   between name and content is reported as a note.
3. Implement `read` in the family's module under `readers/src/` (add one
   module, its `src/bin/` main and one `[[bin]]` in `app/Cargo.toml` only
   when it is a new family).
4. If the content needs a view the window lacks, add one `Body` variant in
   `doc/src/schema.rs` and one `match` arm in `src/ui.rs`.

A new format in an existing family is a registry line and a branch — no
new process.

## The utils' binaries

A release puts them beside the app; `$VIEW_READERS` points the window at
another folder of them. `ax dev` builds the window alone, so a fresh clone
reads every file in-process (the same readers' code, the same views) until
a release build — or `cargo build -p view-app --bins` — puts the utils in
the folder the window looks in.

A browser tab (it holds a file's bytes, never a path) and Android (an APK
holds the library, no utils) always read in the page/app through the
readers' own code (`readers/src/inline.rs`), so the same document and the
same views come out.

`ax build` packs the window alone (its `stage`/`mac_app` copy one binary),
so the release artifact is one `sh pack.sh` away: it runs `ax build`, then
puts `view-detect` and every `view-read-*` beside the binary and repacks.
Linux sizes of what that makes:

| | release |
|---|---|
| the window (readers linked for the in-process fallback) | 17.3 MB |
| the detector and all 23 utils together | 52.9 MB |
| `view-read-text` (code, config, logs) | 1.55 MB |

Only the util a file needs is started, so the sum is disk, not memory or
start-up time. On macOS the utils must go inside the `.app`'s
`Contents/MacOS/` (codesign will not take code in `Resources/`); on
Windows, beside `view.exe`. The window names the util and the folder it
looked in when one is missing.

## Development

```sh
ax dev view       # the window; a Rust edit hot-patches, CSS shows at once
ax test view      # its tests: schema, registry, every util, the window
ax lint view      # hooks, a11y, contrast, clippy
```

A fresh clone builds as it is: Cargo.toml takes aio-rs from git (v0.6.3),
Cargo.lock pins its commit. Needs `ax`
(`cargo install --locked --git https://github.com/riagentic/aio-rs aio-rs-cli`),
then `ax setup` once per machine.
