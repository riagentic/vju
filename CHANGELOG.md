# Changelog

All notable changes to view are written here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions are
SemVer tags that match the version the built app reports.

## [Unreleased]

### Added

- Markdown as GitHub shows it: tables, nested and task lists,
  strikethrough, footnotes, links to a section, and the pictures that
  lie beside the file.

### Fixed

- A file handed over by a file manager's "Open with" did not open: it
  comes as a `file://` address, which was passed over.
- Text with a byte order mark (Excel, Windows editors) opened as plain
  text under a note that its name lied: tables, JSON, XML, settings,
  contacts, keys, drawings and the rest now open as they do without one,
  in UTF-8 and UTF-16.
- A diff lost each changed line that began with `-- ` or `++ `, and
  counted a mailed patch's signature as a removed line. A diff without
  git's headers names its files too.
- A huge diff no longer floods the window: its first hunks and lines are
  shown, its true counts stand, and a note says there is more.
- A table's heads keep the letters the file has: they were all capitals.
- A SQLite row older than one of its table's columns shows the column's
  default. A `.db` file that is no SQLite database opens as what it is.
- A diff's files are named as they are: git's quotes around a name with
  accents, its double name without `a/` and `b/`, and a renamed file's
  old name stood there instead.
- The source view shows UTF-16 text as text, not as a hexdump, and a text
  over 2 MB no longer turns to garbled letters when the cut splits one.
- A file that crashes or hangs its reader no longer takes the window with
  it: its own bytes are shown, with the reason.
- A DOS program whose header overstates its last page shows its load size.
- A crafted JSON file could overflow its reader's stack.
- A click inside a web page, a mail or an office document no longer turns
  the shortcuts off (Ctrl+O, Esc, the arrows, c, s, m, f), and a link in
  one opens in the browser instead of putting an error in its place.
- The tray's "Open…" opens the dialog: nothing took its click.

## [0.1.249] - 2026-12-13

The thousand: 1107 formats now (291 before), listed in `formats.md`, and
the old ones read better. What real files could be found were checked
against another program: YAML against PyYAML, office files against LibreOffice,
archives against their own tools, pictures against Pillow and ImageMagick,
fonts against fontconfig, programs against readelf and objdump, sequences
against Biopython, chess against python-chess. A sweep over 18,000
installed files of 1,582 extensions found no crash and no hang. Formats
no real file was at hand for (some consoles, Outlook messages, password
vaults, old archivers, board and embroidery files) were checked on made
samples only.

### Added

- Data and configuration: MessagePack, CBOR, BSON, Protocol Buffers,
  pickle, property lists and many languages' own formats, as trees.
  Parquet, Avro and ORC files show their rows, HDF5 and NetCDF files
  their groups, datasets and attributes.
- Office: charts drawn with their numbers, Windows metafiles (WMF, EMF)
  as pictures, XPS page by page, comic books, the old StarOffice and
  flat OpenDocument files; a Word 97 file's emphasis, lists and text
  boxes; the formulas of Excel 97 and binary workbooks.
- Archives, packages, disk and file-system images; calendars, contacts,
  bank statements and mailboxes; camera raw, game and medical pictures.
- CAD and 3D: shaded models in their colours and textures, circuit
  boards, chip layouts, embroidery, G-code toolpaths.
- Games: ROM headers with their checksums proven, discs, saves,
  Minecraft worlds, chess and Go boards, home computers' tapes, disks
  and screens.
- Maps and science: tracks and shapes drawn as maps, molecules,
  proteins, sequences, spectra, sky images, DICOM and brain volumes —
  a patient's name and every date withheld.
- Fonts: Type 1, CFF and bitmap fonts drawn as glyph sheets; axes,
  features, scripts and licence. Keys, tokens and encrypted containers:
  what they are and how they are locked.
- Programs: what an ELF, PE or Mach-O needs, exports, was built with and
  is hardened by; installers, disk images, firmware, crash dumps, logs.

### Changed

- A name gives way to the bytes: a `.p8` is a key or a PICO-8 cartridge,
  an `.obj` a model or a compiler's object, a `.stp` a part or a script.
- A wide table scrolls with the window: its words stay whole, its heads
  and its scrollbar in sight.
- The window may be 20 MB (15 MB now): it carries every reader, for when
  its utils are missing.

### Fixed

- The bytes of a key or a certificate that cannot be read are no longer
  shown as text or hexdump, in the window or in a browser tab.
- Certificate fingerprints were wrong for some lengths (3 of 124 system
  certificates).
- A console's endless tune (SPC, NSF…) ran into the conversion's time
  limit and did not play; its first five minutes do, at once.
- Valid YAML was refused when a node began after a dash, `?` or `:`.
- Text in an encoding older than UTF-8 (Latin-1, Cyrillic, Shift-JIS…)
  was a hexdump unless its name was known.
- An initrd listed only its first part; a TIFF with transparency and a
  cut Netpbm picture showed wrong; a Rust file that opens with an
  attribute was a shell script.
- The browser version builds again.

## [0.1.68] - 2026-12-12

The format audit: every supported format was opened from a real sample
and its view checked against what the file holds. 291 formats now
(239 before), listed in `formats.md`.

### Added

- 52 formats: Dockerfile, Julia, Groovy, Lisp, Scheme, Fortran,
  Verilog, VHDL, Elm, Svelte, Vue, Astro, templates, Starlark, Just,
  Ninja, GDScript, Raku, PureScript, Lean, Thrift, G-code, OpenSCAD,
  gettext, AutoHotkey, AppleScript, NSIS; Apple icons; ARJ, LHA;
  PKCS#7, PGP, SSH keys; Flash, Windows shortcuts, KeePass, Java
  keystores, GGUF, safetensors, NumPy, HDF5, shapefiles; RealMedia,
  MXF, AC-3, WavPack, Monkey's Audio, Musepack, True Audio, Sun audio,
  Core Audio, tracker modules. Many more extensions for formats
  already known.
- A file is named by its whole name before its extension (`Makefile`,
  `Dockerfile`, `CMakeLists.txt`, `.env`, `go.mod`).
- `formats.md`: every format by family, generated from the registry;
  a test keeps the two the same.
- JSON5, JSONC and Hjson parse; a Jupyter notebook reads as its page.
- A table finds its delimiter (`,` `;` tab `|`) from its rows.
- `.lzma`, `.lz4` and `.Z` streams open; an RPM lists its files; wheels,
  extensions and packages show the member that explains them.
- A Photoshop file's composite and an Apple icon's largest picture are
  drawn; a photo shows its Exif; GIF, APNG and WebP count their frames.
- A 3DS model is drawn from its mesh chunks.
- Certificates, requests, revocation lists, PKCS#7, PKCS#12, PKCS#8,
  PGP blocks and SSH keys are read field by field, with SHA-256
  fingerprints; a private key's material is never shown.
- A SQLite file shows every table's columns, row count and first rows,
  and its views, indexes and triggers.
- Media duration, dimensions, codec and tags from the file's header for
  MP4, MOV, Matroska, WebM, MP3, FLAC, Ogg, WAV, AAC, AIFF, AVI, AMR,
  FLV and ASF; MIDI shows its tracks and length.
- A font is drawn in itself (TTF, OTF, WOFF, WOFF2, collections).
- Header facts for every binary format (Mach-O, PE, ELF, class, dex,
  disk images, ROMs, parquet, pcap, DICOM without patient data…).
- A workbook says its sheets; a document says its title, author and
  dates under their own names; an email its sender, subject and date.

### Fixed

- Every table was drawn broken — its header at the left, its rows in
  the middle: the table's class name, `grid`, was also the framework's
  layout class. It is `cells` now.
- A video in a container the window opens but with a codec it cannot
  decode (HEVC in MP4, MPEG-2 or AC-3 in Matroska, MPEG-PS) showed a
  dead player: it is converted through ffmpeg like any other.
- A ZIP is named by the members it holds, not by bytes that look like a
  name: a `password/` folder made a ZIP a Word document, and any
  package with `_rels/.rels` a `.docx`.
- A sheet's cell stays in its column when the cell before it is empty;
  a date shows as a date, not a serial number; a formula's text is no
  longer joined to its value; slide 10 comes after slide 2; a repeated
  OpenDocument cell is repeated.
- JSON keys keep the file's order. YAML and XML trees nest correctly
  past comments, CDATA and deep indents.
- Text under a binary's name (`notes.bin`) opens as text, not a hexdump;
  `.key`, `.pub` and `.bin` no longer raise a false "the name lies".
- An SVG's size is read from its `<svg>` tag, not from the first
  `width=` in the file.
- A hostile compound file's sector size could overflow a shift.
- The readers build for a browser tab and a phone again: external
  tools (7-Zip, Poppler, Ghostscript) are compiled only where a tool
  can be run.

## [0.1.52] - 2026-12-12

The enumeration-wall pass: a huge listing was cut only after it was
held whole. A 2 GB ZIP can carry tens of millions of directory
records, and a reader that kept every member spent gigabytes before
the row cap ever ran. Enumerations keep to the member cap now, and
walk on past it to count and sum what they do not keep.

### Fixed

- An archive enumeration keeps at most the member cap — the row cap —
  and walks on to know the true member count and sizes without
  keeping the members: a ZIP of tens of millions of directory
  records, a huge tar, ar, cpio or 7-Zip listing costs memory like a
  20 000-member listing, never like its file.
- An Office document's part count is the archive's true one, and a
  deck whose parts run past the cap is told only the first are shown.

### Added

- Tests: a huge ZIP directory is kept to the member cap with the true
  count beside it, and a member past the cap does not read; huge ar
  and cpio listings stop keeping and count truly.

## [0.1.51] - 2026-12-12

The content-strings pass: a document's own fields were the last
strings with no bound. A file could carry a 16 MB CSV cell, a 65 KB
ZIP member name, a million-member listing or a gigabyte of Office
text, and the window showed the whole wall. Every field a window
draws is bounded now, listings stop where the schema always promised
they would, and the Office and certificate text carries the cap
every other text carries.

### Fixed

- No single string inside a document is a wall: every name, cell,
  label, value, meta, note and reason a window draws is at most 400
  characters — head and tail around an ellipsis when it was longer —
  while content (text, pages, cues, a picture's source) keeps its
  own, larger cap. Every reader's answer passes through the net
  before it is shown, whatever the file made it hold.
- An archive's listing stops at the row cap the schema always
  promised: a ZIP, tar, ar or 7z with a million members lists the
  first 20 000, with the true member count, sizes and manifest peek
  beside it, and a note says there was more.
- Office and certificate text carries the text cap like every other
  text: a docx's paragraphs, a deck's slides, an ebook's chapters, a
  Word 97 or PowerPoint 97 stream and a certificate file shown as
  text are bounded to 2 MB, with a note when the rest is cut.

### Added

- Tests: the net bounds every field kind a document holds while
  content stands whole; a wall inside a file — a giant cell, a giant
  member name, a giant key — reaches the window bounded; a huge
  listing stops at the row cap with the true count beside it; huge
  Office and certificate text is capped and says so.

## [0.1.48] - 2026-12-12

The hostile-names pass: eleven files whose names carry tabs, C0
controls and an ANSI escape, an RTL override, a zero-width space,
quotes, a backslash, 255 bytes, an emoji and a literal `%41` were
opened live — every one renders, the DOM's text is inert — and the
window survives a 100 KB dragged path. What the pass fixed is what
those runs showed: the wall a long path made, and a name a plain
drag could not reach.

### Fixed

- A path longer than any file can have — a drag's text is as long
  as its source makes it — no longer fills the problem view or the
  title bar with its own characters: what the window shows of a
  path is bounded, head and tail around an ellipsis, while the path
  it holds and walks stays the true one.
- The title's name takes the platform's own separator: a backslash
  is a name on Linux, not a separator, so `back\slash.txt` is no
  longer titled `slash.txt`.
- A plain-text drag (a terminal, an editor) stands literal: only a
  `file://` URL's percent-escapes are decoded, so a file named
  `100%41.md` dragged as text stays reachable instead of opening
  `100A.md` beside it.

### Added

- Tests: a shortened path keeps its heads and its tail (and never
  panics on a budget of one); the title's name is the whole last
  part and never a wall; a wall of a path is refused with a bounded
  reason; a plain drag's `%XX` stays literal.

## [0.1.46] - 2026-12-12

The adversarial parser pass: every recursive-descent parser in the
readers was checked for a depth bound, and every one carries one but
the bencode reader — a crafted `.torrent` ran it into the stack and
killed the util. It is refused as not bencoded now, live-proven for
list and dict bombs alike.

### Fixed

- A `.torrent` nested deeper than any real torrent — a real one's
  deepest is a file path's list, five levels down — is refused as
  "not bencoded" instead of parsed: every nest level is a stack
  frame, and a 200k-deep one killed the reader util with a stack
  overflow (proven against the real binary, list and dict alike).
  The depth is capped at 32; the window says why and shows the
  file's bytes, never a dead-end.

### Added

- A test that a bencode stack bomb — list or dict, 100k deep — is
  refused, never run into.
- A test that a torrent nested as deep as real ones go still reads
  whole.

## [0.1.45] - 2026-12-12

The adversarial filesystem pass: a folder of a hundred thousand files
walks without stat-treading every entry, a dragged `~/` path reaches
the home folder, and a file that cannot be read says its own true
reason. Proven in a live window — the huge folder steps within a
normal round-trip, and a mode-000 file and a self-linking symlink each
land on the problem view with their reason, never a hang.

### Fixed

- The folder walk asks the directory read itself for each entry's
  type: a plain file or folder costs no syscall, only a link — whose
  own type says nothing of its target — is followed as before. On
  100k entries the walk went from ~100 ms to ~10 ms per arrow key;
  in the unoptimised dev build, from hundreds of ms.
- A dragged `~/x` path is expanded to the home folder's `x` (read
  sandbox-aware), not looked for as a folder called `~` beside the
  app — a path the drag handler accepted no longer dead-ends.
- When a util fails and the file's own bytes cannot be read either,
  the window is told the file's own open-or-read failure — "Permission
  denied" for a file nobody may read — not a util's confusion framed
  around the path a second time.

### Added

- A test that a folder of every kind — files, a folder, a file-link, a
  socket — walks only its files.
- A test that a dragged `~/` path names the home folder, percent-
  escapes decoded.
- Tests that a file nobody may read says why, and that a symlink
  leading to itself never opens.

## [0.1.42] - 2026-12-12

The window was driven hard and restarted on a hostile past: walks of
its whole folder, rapid-fire steps against paced ones, mode and
open/close storms, a read abandoned mid-Ghostscript — seven hundred
interactions, nothing leaked (every util tree died with its read),
nothing drifted (a storm lands where paced steps land), no dead-end
(a vanished file, a folder or a device says why when the window
restores onto it). The one fault the audit found is not this app's:
a corrupt saved snapshot leaves the runtime up but the window never
opening — an aio-rs matter. The two walk edges proved live now stand
as tests of their own.

### Added

- A test that the walk survives its file being deleted meanwhile: the
  next step is the folder's first, the previous its last.
- A test that a name no UTF-8 can hold is skipped by the walk, and
  the names beside it keep their order.

## [0.1.41] - 2026-12-12

### Added

- A test that proves the window's keys reach the cell: real keys are
  pressed at the mounted window — the arrows walk the folder, Enter
  walks it in the content view and nowhere else, `c`, `s` and `m`
  switch the view, `f` toggles fullscreen. The same keys were first
  proven end to end in a live window (state and render alike); the
  suite now holds the wiring too, so a swapped arrow or a stray Enter
  cannot ship unseen.

## [0.1.40] - 2026-12-12

Every reader was swept against every format it knows — 29,700 runs over
files truncated, bit-flipped, mangled, emptied, and stripped of their
names: not one crash, hang, or malformed answer, and every refusal a
reason. What the sweep did surface were two blemishes a person would
see: every count of one read as a plural, and some summaries said the
file's own label twice.

### Fixed

- Counts now take their noun's right form, in summaries and notes
  alike: "1 entry", "2 entries", "1 triangle is drawn", "3 triangles
  are drawn". A new `util::counted` carries each noun's pair through
  all the readers.
- A summary no longer repeats its own label: an executable reads
  "Windows executable · x86-64" — its machine, not the label a second
  time — and a Java class reads just "Java class", until a detail
  adds to it.

## [0.1.39] - 2026-12-12

The preview caches — drawn PDF pages, decoded pictures, PostScript first
pages — lived in the shared `/tmp`, world-readable and never pruned: on a
multi-user machine anyone could read the person's pages, a file planted at
a cache name could be served by the window instead, and the folders grew
without end. They now keep the media cache's discipline: owner-only,
bounded, and never taken on trust — a planted symlink is rebuilt, never
served or written through.

### Added

- `util::private` and `util::prune_dir`, lifted from the media cache to
  every cache: folders `700`, files `600`; past the cap the oldest entries
  go first, never the one just made (`view-pdf` 256 MB, `view-img` 512 MB,
  `view-ps` 64 MB, media unchanged at 1 GB).

### Fixed

- A cache entry that was a symlink (planted in the world-writable `/tmp`)
  is no longer served to the window or written through: each reader takes
  only regular files as its own, clears what is not, and remakes the copy.

## [0.1.38] - 2026-12-12

A file can be small and still lie: a few KB of compressed data claiming
gigabytes. Every decompression a reader does in-process now stops at an
upper bound — 512 MB per stream — so a bomb is refused with a reason
instead of filling memory: ZIP and PDF streams, SVGZ, gzip, xz, bzip2
and zstd. One nuance: lzma-rs buffers each xz block of its own before
writing, so a crafted single-block xz can still cost memory up to its
decoded size; what the reader keeps stays bounded.

### Added

- `util::EXPAND_CAP` (512 MB) with `util::expand`: a decoder's read-side
  bound — a stream that would expand past the cap is refused with a
  reason. `util::Capped` is its write-side twin, for a decoder that pushes
  its output (xz).

### Fixed

- A decompression bomb was decoded to its end into memory: deflate
  streams of ZIP members and PDF pages, SVGZ, `.gz` files, a package's
  `data.tar.*`, and lone xz, bzip2 and zstd streams. Each now stops at
  the cap — PDF streams and members are skipped, archives and images
  report the reason.

## [0.1.37] - 2026-12-12

A deadline now also cleans up after it. A `7z` or `pdftotext` log stopped
mid-write, or a page left half-drawn by `pdftoppm` or Ghostscript, used to
stay in `/tmp` — and a half-drawn page could be served as a finished render
the next time the file was opened. Every tool answer is now read with an
upper bound, and every run leaves nothing behind.

### Added

- `util::run_logged`, with an 8 MB `TOOL_CAP`: a tool's stdout is read
  with an upper bound — cut back to the last whole line — and its log file
  is removed on every path, the deadline included.

### Fixed

- A `7z` or `pdftotext` stopped at its deadline left its log — possibly
  hundreds of megabytes of half-written output — in `/tmp` forever.
- A `pdftoppm` run that failed or timed out left partial page PNGs in the
  render cache, and the next open served them as finished renders. A
  failed render now leaves nothing behind.
- Ghostscript left its half-written `.part.png` behind when stopped at
  its deadline.

## [0.1.36] - 2026-12-12

Every external tool the readers run now has a deadline: `7z`, `pdftoppm`,
`pdftotext` and Ghostscript can no longer hang a reader forever. A tool
that takes too long is killed and its failure is reported, leaving no
orphaned process or temporary file behind.

### Added

- A shared timeout helper (`util::run_with_timeout`) that runs a command
  to its end or stops it at a deadline, killing it cleanly and reporting
  why it took too long.
- Deadlines on every external tool: `7z` (10 s), `pdftoppm` (20 s),
  `pdftotext` (10 s), Ghostscript (15 s). ffmpeg already had one (40 s).

## [0.1.35] - 2026-12-12

A file cut off mid-structure now always answers with a document, never
a panic: every reader family faced its own samples cut, bit-flipped and
garbled — over 4,000 reads in all — and the one panic they surfaced is
fixed here.

### Fixed

- An ELF cut between 20 and 31 bytes long — past its header's first
  guard, short of its entry point — panicked the binary reader. It now
  answers with the header it has and a zero entry point.
- An ELF whose section table lies — an offset past the file, a name
  index past the string table — could walk out of bounds; every offset
  is now clamped or saturated, so a lying table shows fewer sections
  and never panics.

## [0.1.34] - 2026-12-12

Giant files open as fast as small ones: every reader now works from a
bounded head of the file, so time and memory no longer grow with its
size. Files of ordinary size open exactly as before.

### Changed

- A text file of any size opens from its head: a 200 MB log now opens in
  milliseconds, never loading the whole file.
- A giant table is parsed from its head, cut on a line boundary so every
  row stays whole: its row count remains exact, and a note says only the
  first part is parsed.
- A data file past 64 MB shows its text instead of building a tree; the
  note says why.
- A picture past 64 megapixels is described by its dimensions, not
  decoded, and a GIF's frame count walks the file as it streams — a
  giant animation costs no more memory than its largest block.

## [0.1.33] - 2026-12-11

Fullscreen (`f`) on a picture fills the screen: its shape kept —
letterboxed and centred — and re-fit while the window resizes. Leaving
fullscreen brings zoom and pan back.

### Added

- `f` on an image: the picture is stretched to fill the screen, its
  aspect ratio honoured, centred, and it follows the window while it
  resizes. Zoom and pan wait until the window is back.

## [0.1.32] - 2026-12-11

Nothing dead-ends, whatever the file system holds: a pipe, a device or a
giant file now opens with its reason and the file's first bytes — never
a hang, never a memory exhaustion.

### Fixed

- A named pipe, a device or a socket no longer opens — and never waits:
  reading one would block for a writer that may never come, or read a
  device like `/dev/zero` forever. The window says why instead, content
  and source alike.
- A file past 2 GiB is refused by its size alone, before a byte is
  loaded: the window shows its reason, its true size and its first
  bytes; a parse no view can show never spends gigabytes of memory.
- A refusal's preview reads the file's first bytes only, never the whole
  file however big it is.
- Arrow keys walk past a link to a file: it stands among the files
  beside it (a link to a folder, or one that leads nowhere, still
  does not).
- A certificate shown as text reads its bytes once, not twice.

## [0.1.31] - 2026-12-11

### Fixed

- Tests no longer write the person's real media cache: the audit that
  opens every registered extension left ffmpeg `.failed` markers in
  `~/.cache/view-media`. Test builds convert into their own per-process
  folder and remove it when the audit is done.

## [0.1.30] - 2026-12-11

Every one of the 239 registered formats audited with a real file — made,
read, truncated and mangled, through the utils and the window's own
reader. Three detections changed.

### Fixed

- A `.deb` is a Debian package: its ar wrapper alone said `ar archive`.
- A squashfs image is named Snap by its `hsqs` header; an Access database
  by its `Standard DB` header — neither needed its name to be itself.

## [0.1.29] - 2026-12-10

The containers the window could not play now play, when ffmpeg is there.

### Added

- AVI, WMV/WMA, FLV, 3GP, M2TS, AIFF and AMR are converted once with
  ffmpeg to WebM (VP8 and Opus) or Ogg Opus, cached per version of the
  file, and played by the window. A conversion has 40 s; the cache is
  pruned to a gigabyte. Without ffmpeg the details stay and name what to
  install.

### Fixed

- A conversion that fails keeps ffmpeg's last line as its reason, and is
  not retried for ten minutes. A `.wma` is named Windows Media audio, not
  video.

## [0.1.26] - 2026-12-10

An audit of real files, not just their names: every format that could be
made here was made, read, truncated and mangled.

### Fixed

- A ZIP or OLE2 container whose members name no kind keeps the name it
  was given: wheel, nupkg, vsix, ipa, xps, 3mf, dwf, Pages, Numbers,
  Keynote, xlsb, MSI, MDB. A PEM block is a certificate, request, key or
  CRL by its label, not always a private key. A notebook, GeoJSON or
  JSON5 keeps its own view over bare JSON or CSV.
- CSV rows are a lead, not a signature: `.swift`, `.r`, `.awk`, `.nim`
  and `.json5` stay themselves instead of opening as a table.
- TGA is told from ICO, AppImage from ELF, NES from a bare binary and
  Ogg Opus from Ogg by their own headers.
- PowerPoint 97 text reads: a slide's atoms live inside container
  records, which the walker skipped.
- DDS pictures decode: `image` ships the decoder but disables its
  loader, so the DXT kinds are decoded directly and an uncompressed
  surface from its channel masks.
- A cut SQLite header and a malformed MicroDVD line no longer panic.

## [0.1.21] - 2026-12-10

Every known file opens, a folder walks with the arrow keys, and `f` fills
the screen.

### Added

- The registry grows to 239 formats and every one of them opens: CAD
  (DXF drawn from its entities, STL/OBJ/PLY wireframes, DWG/3DS named),
  PostScript/EPS/AI, legacy Office, playlists, more image and archive
  formats. An extension in the registry never dead-ends: when its util
  is missing or fails, the same readers run in the window and the file's
  own bytes show as text or a hexdump under the reason.
- `←` / `→`: the previous / next file in the same folder, in natural
  name order, wrapping at the ends. `Enter` moves on in the content view
  only, so reading source or metadata is not interrupted.
- `f`: fullscreen, and back (desktop; the browser tab's own fullscreen).
- PDFs encrypted with an owner password only now render their pages.

### Fixed

- Password-protected Office files say what they are instead of showing
  gibberish: OOXML (`EncryptedPackage`), Word 97 (`fEncrypted`) and
  Excel 97 (`FILEPASS`).
- Detection: the longest signature wins; OLE2 streams carry UTF-16 names;
  gzipped SVG, `ftyp` brands, ISO 9660, TAR and CPIO are recognized;
  markdown front matter no longer hides the document.
- In-process reads (a fresh dev build, a browser tab, Android) attach the
  file's source preview under every refusal, not only after an error.
- The PDF content-stream parser no longer panics on truncated or
  unbalanced strings.
