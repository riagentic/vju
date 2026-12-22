# Changelog

All notable changes to vju are written here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions are
SemVer tags that match the version the built app reports.

## [Unreleased]

## [0.2.60] - 2026-12-22

### Added

- 47 formats, 1,154 in all:
  - data: Arrow and Feather, MATLAB, SPSS, Stata, SAS transport, R objects
    and workspaces, ONNX, PyTorch, and NetCDF as a format of its own;
  - biology: Clustal, Stockholm, PHYLIP, NEXUS, MSF, PIR, MAF and XMFA
    alignments, sequencer traces, SFF, nib, BCF, CRAM, BAM, CSI and tabix
    indexes, PSL, GFA, chains, HHsuite, DSSP, gene annotations;
  - chemistry: reactions, ChemDraw XML, KET, Maestro;
  - medicine and astronomy: FreeSurfer, Philips and AFNI volumes, TrackVis
    and MRtrix streamlines, GIFTI, ECSV;
  - system: ICC colour profiles, terminfo, GResource and GVDB.

### Fixed

- A science file that is not what its name says shows its own text or bytes
  with the reason, not an empty page.

## [0.2.40] - 2026-12-22

The first release with downloads, for Linux, Windows and macOS.

### Added

- Windows and macOS: tested and packaged there on every push, as on Linux.

### Changed

- The app is one file: it starts itself as the detector and the readers. The
  Linux package is 7.6 MB, was 30 MB; `ax build vju` makes it, not `pack.sh`.

### Fixed

- On Windows a `file://` link to a drive or a network share opens.
- 7-Zip and Ghostscript are found where Windows installs them, and
  Homebrew's tools when a Mac app is opened from the Finder.
- On Windows `convert`, a disk tool there, is never run for a picture.
- A release holds none of the folder names of the machine that built it.

## [0.2.37] - 2026-12-22

The first release on GitHub.

### Changed

- Built on aio-rs 0.8.2, from crates.io (was 0.6.3, from git).

## [0.2.35] - 2026-12-22

The first release under its new name: `vju`, once `view`. It opens
1,107 formats, listed in `formats.md`.

### Added

- Markdown as GitHub shows it: tables, nested and task lists,
  strikethrough, footnotes, links to a section, and the pictures that
  lie beside the file.

### Changed

- The app, its utils and its variables are named `vju`, `vju-*` and
  `VJU_*`. Its data starts afresh in a folder of its own.
- A table that numbers its rows itself is not numbered twice.

### Security

- Decoded pictures and pages, and the text taken from a PDF or an archive,
  are kept in the person's own cache (`~/.cache/vju`), no longer in the
  shared `/tmp`, where another user could have made the folder first and
  read them.
- A crafted JSON file could overflow its reader's stack.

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
- A click inside a web page, a mail or an office document no longer turns
  the shortcuts off (Ctrl+O, Esc, the arrows, c, s, m, f), and a link in
  one opens in the browser instead of putting an error in its place.
- The tray's "Open…" opens the dialog: nothing took its click.

## 0.1.0 to 0.1.249 - 2026-12-03 to 2026-12-13

Before the first public release: one small process per format family, the
window that draws their answers, and the formats, from a handful to 1,107.
