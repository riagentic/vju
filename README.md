# vju

**One window. Any file.** vju opens 1,154 file formats and shows nothing but
the file: a picture as a picture, a table as a table, a 3D model as a model,
an archive as its members. When a file's name lies, vju reads it as what it
really is.

```sh
vju notes.md      # open a file
vju               # then Ctrl+O, or drop a file on the window
```

<table>
<tr>
<td width="50%"><img src="docs/gallery/photo.webp" alt="A picture no browser opens, open in vju"><br>A picture no browser opens · <code>.tiff</code></td>
<td width="50%"><img src="docs/gallery/model.webp" alt="A 3D model, turned with the mouse, open in vju"><br>A 3D model, turned with the mouse · <code>.ply</code></td>
</tr>
<tr>
<td width="50%"><img src="docs/gallery/board.webp" alt="A circuit board, open in vju"><br>A circuit board · <code>.kicad_pcb</code></td>
<td width="50%"><img src="docs/gallery/print.webp" alt="A 3D print, layer by layer, open in vju"><br>A 3D print, layer by layer · <code>.gcode</code></td>
</tr>
<tr>
<td width="50%"><img src="docs/gallery/map.webp" alt="A map, open in vju"><br>A map · <code>.geojson</code></td>
<td width="50%"><img src="docs/gallery/markdown.webp" alt="Markdown, with its pictures, open in vju"><br>Markdown, with its pictures · <code>.md</code></td>
</tr>
<tr>
<td width="50%"><img src="docs/gallery/protein.webp" alt="A protein, open in vju"><br>A protein · <code>.pdb</code></td>
<td width="50%"><img src="docs/gallery/chess.webp" alt="A chess game, open in vju"><br>A chess game · <code>.pgn</code></td>
</tr>
<tr>
<td width="50%"><img src="docs/gallery/plan.webp" alt="A floor plan, open in vju"><br>A floor plan · <code>.dxf</code></td>
<td width="50%"><img src="docs/gallery/sheet.webp" alt="A workbook, open in vju"><br>A workbook · <code>.xlsx</code></td>
</tr>
<tr>
<td width="50%"><img src="docs/gallery/word.webp" alt="A Word document, open in vju"><br>A Word document · <code>.docx</code></td>
<td width="50%"><img src="docs/gallery/code.webp" alt="Code in 290 languages and text formats, open in vju"><br>Code in 290 languages and text formats · <code>.rs</code></td>
</tr>
<tr>
<td width="50%"><img src="docs/gallery/font.webp" alt="A font, in its own letters, open in vju"><br>A font, in its own letters · <code>.ttf</code></td>
<td width="50%"><img src="docs/gallery/table.webp" alt="A table, open in vju"><br>A table · <code>.csv</code></td>
</tr>
</table>

<sub>Map: Natural Earth. Protein: PDB entry 4HHB. Both public domain.</sub>

## What it opens

| | |
|---|---|
| **Text and code** | 290 languages and text formats, coloured; Markdown as GitHub shows it |
| **Office and books** | Word, Excel, PowerPoint (new and 97), OpenDocument, RTF, PDF, EPUB, comics |
| **Pictures** | what a browser shows, plus RAW, PSD, XCF, TIFF, HEIC, EXR and many old systems' |
| **Sound and video** | what a browser plays; the rest through ffmpeg; subtitles, playlists, tracker modules |
| **Data** | JSON, YAML, TOML, CSV, SQLite, Parquet, Arrow, HDF5, NumPy, MATLAB, SPSS, Stata, R, ONNX; PyTorch and pickle (never run) |
| **3D, CAD and boards** | STL, OBJ, glTF, 3MF, DXF, G-code, Gerber, KiCad, GDSII |
| **Archives and disks** | ZIP, TAR, RAR, 7z, ISO, RPM, deb, disk and file-system images |
| **Science and maps** | GPX, shapefiles, molecules, reactions, sequences and alignments, FITS, DICOM (patient names withheld) |
| **Programs** | ELF, PE, Mach-O, Java, WebAssembly, firmware, crash dumps, Git objects |
| **Keys and mail** | certificates, SSH and PGP keys (private parts never shown), mailboxes, Outlook files |
| **Games** | ROMs, saves, Minecraft worlds, chess and Go games |

[formats.md](formats.md) lists every one. A format with no picture to show, or
a damaged file, opens as its own text or a hexdump, with the reason.

## Keys

| key | does |
|---|---|
| `c` · `s` · `m` | content · source (text or hexdump) · metadata |
| `←` `→` | previous · next file in the folder |
| `Enter` | next file (in the content) |
| `f` | fullscreen |
| `Ctrl+O` (`Cmd+O` on a Mac) | open dialog |
| `Esc` | hide to the tray; the next `vju <file>` shows at once |

## Private and safe

- It works offline. A page's remote pictures and scripts are blocked; a link
  opens in your browser only when you click it.
- Each file is read by a small separate process. One that crashes or hangs
  leaves the window standing, with the file's bytes and the reason.
- Pickles, macros, scripts and database triggers are never run.
- What it converts is kept in `~/.cache/vju`, open to you alone, and pruned.

## Install

Download it from the [latest release](https://github.com/riagentic/vju/releases/latest):

| system | file | then |
|---|---|---|
| Linux (x64) | `linux-x64.tar.gz` | unpack it and run `install.sh`, or start `vju` from the folder |
| Windows (x64) | `windows-x64.exe` | run it: it installs itself, no admin rights needed |
| macOS, Apple chip | `macos-arm64.zip` | unpack it and drag vju to Applications |
| macOS, Intel | `macos-x64.zip` | the same |

The first start fetches the window's runtime (Electron), once. The downloads are
not signed with a paid certificate, so Windows and macOS warn at the first
start: on Windows choose "More info", then "Run anyway"; on a Mac allow vju
under System Settings, Privacy & Security. On a Mac, open files from vju's own
window (`Cmd+O`, or drop them): the Finder's "Open with" does not reach it yet.

Or build it, with Rust and [aio-rs](https://github.com/riagentic/aio-rs)'s `ax`
tool. The code also targets Android and the browser.

```sh
cargo install --locked aio-rs-cli --version 0.8.2
ax setup                          # once per machine

git clone https://github.com/riagentic/vju
cd vju
ax build vju                      # makes this system's package in dist/
```

Some formats use a tool when it is installed, and say so when it is not:

| tool | for |
|---|---|
| ffmpeg | video and sound a browser cannot play |
| Poppler (`pdftoppm`, `pdftotext`) | PDF pages as pictures |
| Ghostscript | PostScript and EPS |
| 7-Zip | some archives, RAR and 7z comics |
| a HEIC, JPEG XL or JPEG 2000 decoder | those pictures |

## How it works

```
vju <file>
 ├─ vju-detect            what is it really? (bytes first, name last)
 └─ vju-read-<family>     one of 23 small readers → a document as JSON
      └─ the window draws it: one view per kind of content
```

The window parses nothing itself. The app is one file: it starts itself again as
the detector or the reader, unless their own programs lie beside it, as a
development build has them. Android and a browser tab start no processes, so
there the same code runs in the window.

| folder | holds |
|---|---|
| `src/`, `app/` | the window and its launcher |
| `doc/` | the document shape, the format list, the highlighter, Markdown |
| `readers/` | the detector and the readers |

| variable | sets |
|---|---|
| `VJU_READERS` | the folder of the reader programs (default: beside `vju`, else `vju` itself) |
| `VJU_FFMPEG` | the ffmpeg to use |
| `VJU_MEDIA_CACHE` | where converted media is kept |

## Develop

```sh
ax dev vju                              # run it; edits show at once
cargo test --workspace
cargo clippy --workspace --all-targets
```

To add a format:

1. **List it** in its pack in `doc/src/packs/`, then run
   `VJU_WRITE_FORMATS=1 cargo test -p vju-doc formats_md` to update
   `formats.md`.
2. **Detect it**: its signature goes in `readers/src/sig/`. If its extension
   also means something else, `refuted` in `detect.rs` tells them apart.
3. **Read it** in its family's module in `readers/src/`, with a test.
4. Only for a new kind of content: a `Body` variant in `doc/src/schema.rs` and
   its view in `src/ui.rs`.

## License

[MIT](LICENSE)
