# Changelog

All notable changes to view are written here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions are
SemVer tags that match the version the built app reports.

## [Unreleased]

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
