# Changelog

All notable changes to view are written here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions are
SemVer tags that match the version the built app reports.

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
