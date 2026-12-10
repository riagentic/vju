# Changelog

All notable changes to view are written here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions are
SemVer tags that match the version the built app reports.

## [Unreleased]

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
