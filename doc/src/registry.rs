//! Every format the readers know: its canonical id, the util family that
//! reads it, its MIME type and the extensions that name it.

use crate::schema::Doc;
use std::path::Path;

/// Which binary reads a format family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Text,
    Img,
    Cad,
    Media,
    Data,
    Table,
    Archive,
    Office,
    Font,
    Cert,
    Sqlite,
    Sub,
    Bin,
    Wasm,
    Torrent,
    Diff,
    Ical,
    Vcard,
    Pdf,
    Geo,
    Sci,
    Game,
    Mail,
}

impl Family {
    pub fn as_str(self) -> &'static str {
        match self {
            Family::Text => "text",
            Family::Img => "img",
            Family::Cad => "cad",
            Family::Media => "media",
            Family::Data => "data",
            Family::Table => "table",
            Family::Archive => "archive",
            Family::Office => "office",
            Family::Font => "font",
            Family::Cert => "cert",
            Family::Sqlite => "sqlite",
            Family::Sub => "sub",
            Family::Bin => "bin",
            Family::Wasm => "wasm",
            Family::Torrent => "torrent",
            Family::Diff => "diff",
            Family::Ical => "ical",
            Family::Vcard => "vcard",
            Family::Pdf => "pdf",
            Family::Geo => "geo",
            Family::Sci => "sci",
            Family::Game => "game",
            Family::Mail => "mail",
        }
    }

    /// Every family, in the order the registry lists its formats.
    pub const ALL: [Family; 23] = [
        Family::Text,
        Family::Data,
        Family::Table,
        Family::Img,
        Family::Cad,
        Family::Media,
        Family::Archive,
        Family::Office,
        Family::Font,
        Family::Cert,
        Family::Sqlite,
        Family::Sub,
        Family::Bin,
        Family::Wasm,
        Family::Torrent,
        Family::Diff,
        Family::Ical,
        Family::Vcard,
        Family::Pdf,
        Family::Geo,
        Family::Sci,
        Family::Game,
        Family::Mail,
    ];

    /// The family's name for a person, and what the window shows of its
    /// files: `formats.md` is made of these.
    pub fn shows(self) -> (&'static str, &'static str) {
        match self {
            Family::Text => (
                "Text, code and prose",
                "As text, its lines numbered and its syntax coloured by the format's own grammar. Markdown, \
                 HTML and man pages are rendered (their source one key away); RTF is read as its plain text; \
                 a PostScript or EPS first page is drawn by Ghostscript when it is installed; an email names \
                 its sender, subject and date.",
            ),
            Family::Data => (
                "Structured data",
                "As a tree, keys in the file's own order, every number as written. JSON5, JSONC and Hjson parse \
                 like JSON; a Jupyter notebook reads as its page (markdown, code, outputs). Binary \
                 serializations (MessagePack, CBOR, BSON, UBJSON, property lists, Protocol Buffers, Bencode) \
                 are decoded into the same tree; RON, KDL, HOCON, CSON, Java properties and registry files \
                 parse into theirs; a feed shows its items as cards. A pickle is walked, never loaded: what it \
                 would build and what it would import. GGUF and safetensors show their tensors.",
            ),
            Family::Table => (
                "Tables",
                "As a table: real quoting, the delimiter the rows agree on (`,` `;` tab `|`), a header row \
                 when there is one. A translation catalog is source beside translation, with what is \
                 untranslated counted; a dBase table, an ARFF dataset and a NumPy array show their rows; an \
                 HTTP archive its requests; a sitemap its URLs; an access log and a system log their lines.",
            ),
            Family::Img => (
                "Pictures",
                "As the picture. PNG, JPEG, GIF, WebP, BMP, SVG and AVIF are drawn by the window itself; the \
                 rest are decoded first: TIFF (every page), Photoshop (its composite), GIMP (its layers, \
                 flattened), icons (their largest size), DDS, Netpbm, OpenEXR, Radiance HDR, QOI and the \
                 rasters of older systems; a sprite or a layered drawing as its flattened picture; a palette \
                 as a sheet of its colours. A camera RAW file shows the preview its camera kept inside; HEIC, \
                 JPEG XL, JPEG 2000 and JPEG-LS are decoded by an installed tool. A photo also says what its \
                 camera wrote (Exif); an animation counts its frames.",
            ),
            Family::Cad => (
                "Drawings and 3D models",
                "As a picture of what the file describes. Meshes and scenes (STL, OBJ, PLY, OFF, 3DS, glTF, \
                 3MF, AMF, COLLADA, X3D, VRML, FBX, MagicaVoxel) are shaded from a fixed viewpoint in their \
                 own colours, with counts, size and units; point clouds and motion-capture skeletons the same \
                 way. Line work is drawn flat: DXF with its blocks, hatches and dimensions, HP-GL plots, \
                 G-code toolpaths, Gerber and drill files, KiCad boards, GDSII layouts, embroidery stitches. \
                 DWG, Blender, FreeCAD, SketchUp and SolidWorks files show the preview picture they carry; \
                 STEP, IFC and IGES say what they hold. Nothing turns or zooms in depth: it is one picture.",
            ),
            Family::Media => (
                "Sound and video",
                "In a player, with duration, size, codecs, frame rate, tracks, chapters and tags read from the \
                 file's own header. What the window's engine cannot play — a container or a codec (HEVC, \
                 MPEG-2, AC-3…), a tracker module, a chiptune — is converted once with ffmpeg when it is \
                 installed; without it the file's own facts stand, and its samples or streams are listed. \
                 A MIDI file shows its tracks and instruments; a playlist or a CUE sheet its entries; a \
                 score, a sound bank or a project its parts.",
            ),
            Family::Archive => (
                "Archives and packages",
                "As a list of members with sizes and methods, and the member that explains a package (a \
                 manifest, a control file). ZIP, TAR, cpio, ar, deb, RPM, ISO 9660 and the gzip, xz, lzma, \
                 bzip2, zstd, LZ4 and compress streams are read here; 7z, RAR, CAB, ARJ and LHA through the \
                 7-Zip tool when it is installed.",
            ),
            Family::Office => (
                "Office documents and books",
                "Text documents (Word, OpenDocument, RTF, AbiWord, DocBook) as a page with their headings, \
                 emphasis, lists, tables, links, notes and pictures; workbooks (Excel, OpenDocument, Gnumeric, \
                 SYLK, DIF) with a tab a sheet, numbers as their formats show them, merged cells and \
                 formulas; decks slide by slide with titles, bullets, notes and hidden slides; books (EPUB, \
                 FictionBook, Mobipocket) in reading order with their contents and cover; comic archives and \
                 XPS documents page by page. Charts and Windows metafiles inside a document are drawn. \
                 Pages, Numbers and Keynote show the preview they carry. Nothing in a document runs or is fetched.",
            ),
            Family::Font => (
                "Fonts",
"A sample set in the font itself (TTF, OTF, WOFF, WOFF2, collections), with its names, measures, \
                 licence, axes and instances, features, scripts and the Unicode blocks it covers. What the \
                 window's engine cannot set — a PostScript Type 1 font, a bare CFF, a bitmap font — or would \
                 set in another font (a font of symbols, of a script without Latin letters) is drawn from \
                 its own glyphs as a sheet.",
            ),
            Family::Cert => (
                "Certificates and keys",
"Field by field, with fingerprints and expiry said plainly: certificates (every extension in \
                 words, a chain's links by name), requests, revocation lists, PKCS#7/CMS, PKCS#12; OpenPGP \
                 keys, signatures and messages; SSH keys, certificates, known_hosts and authorized_keys; \
                 JSON Web Keys and Tokens; the headers of encrypted containers (LUKS, KeePass, age). \
                 Nothing is verified or decrypted, and a secret — a private key, a password, a token's \
                 signature — is named and sized, never shown.",
            ),
            Family::Sqlite => (
                "Databases",
                "Every table with its columns, row count and first rows; views, indexes and triggers with \
                 their SQL. Read from the file's pages: nothing is executed.",
            ),
            Family::Sub => (
                "Subtitles and lyrics",
                "As timed cues: each with its start, its end and its text, markup dropped and a speaker's name \
                 kept. Closed captions (SCC) are decoded; a format that counts in frames says the rate it was \
                 read at; picture subtitles (PGS, VobSub) list when each picture shows.",
            ),
            Family::Bin => (
                "Executables and binary containers",
                "The header's own facts (machine, version, sizes, counts), sections or streams where the \
                 format has them, else a hexdump of its first bytes.",
            ),
            Family::Wasm => ("WebAssembly", "Its sections, imports and exports."),
            Family::Torrent => (
                "BitTorrent",
                "A torrent as what it would fetch: its files as a listing with their sizes, and beside it the \
                 info-hash (computed here, v1 and v2), the magnet link, piece size, trackers by tier, web seeds \
                 and the private flag. A magnet link says what it names; a client's resume file its progress.",
            ),
            Family::Diff => ("Diffs and patches", "Hunk by hunk, added and removed lines marked."),
            Family::Ical => (
                "Calendars and tasks",
                "As an agenda: one card per event, to-do, journal entry or free/busy block, in the order they \
                 happen — when (in its own time zone, or said to be floating), how long, the recurrence in \
                 words, place, organizer, attendees with their replies, reminders. A holiday list is a table; \
                 a todo.txt list is its tasks, open ones first by priority.",
            ),
            Family::Vcard => (
                "Contacts",
                "One card per person, sorted by name: every phone, email and address with the label the file \
                 gives it, company and title, dates, notes, accounts; a photo is said (its kind and size), a \
                 linked one is never fetched. A directory export (LDIF) lists its entries and never shows a \
                 password attribute.",
            ),
            Family::Pdf => {
                ("PDF", "Its pages, drawn by Poppler when it is installed, and their text; the text alone otherwise.")
            }
            Family::Geo => (
                "Maps and geodata",
                "As a map drawn from the file's own shapes — points, lines and areas on a graticule with a scale \
                 bar and a few names — with its bounds, counts and names beside it. A track (GPX, TCX, FIT, IGC, \
                 NMEA, OziExplorer) also says its length, climb, times and speed; a shapefile reads the `.dbf` \
                 and `.prj` beside it; an OpenStreetMap extract draws its ways; a LAS cloud is seen from above; \
                 elevation grids are shaded relief inside their coordinates. PMTiles and LASzip say their \
                 header's facts; a coordinate system is a tree of its definition; a world file explains its \
                 six numbers.",
            ),
            Family::Sci => (
                "Science",
                "What the file measures or describes, read from its own records. A protein or nucleic acid \
                 (PDB, mmCIF) is drawn as its backbone, one colour a chain, with its title, method, resolution \
                 and chains. A molecule (Molfile, SDF, MOL2, XYZ, CML) is drawn as a chemist draws it — a \
                 skeletal formula from its atoms and bonds — with its formula and weight; an SDF of many \
                 structures is a table of them with their data fields. A JCAMP-DX spectrum is drawn as a plot \
                 with its axes; a CIF says its cell and symmetry and lists its atom sites. Sequences (FASTA, \
                 FASTQ, 2bit, GenBank, EMBL), alignments (SAM, BAM), variants (VCF), intervals and features \
                 (BED, GFF, GTF) are tables of their records with the file's totals: lengths, N50, GC content, \
                 quality encoding, mapped reads, kinds of variant. A Newick file is its tree. SMILES, InChI, \
                 PQR, GROMACS and Mascot peak lists are tables. A FITS file lists its HDUs and draws its first image in grey \
                 between its 1st and 99th percentiles (a spectrum as a line), else shows its first table; a \
                 VOTable is its first table, a ROOT file its keys, a set of orbital elements one row a \
                 satellite with its period and altitudes. A DICOM file says how its picture was made and \
                 draws it (plain, run-length packed or baseline JPEG); a NIfTI, Analyze, NRRD or MetaImage \
                 volume is drawn by its three middle slices; an EDF or BDF recording as its traces, a lane a \
                 signal. What names a patient, a study or a place, and every date, is never shown: the view \
                 says it is withheld. A gzipped file opens as what it holds.",
            ),
            Family::Game => (
                "Games and emulation",
                "What the file's own header says, its checksums verified: a cartridge's or a disc's title, system, \
                 region and sizes; a save's player and place; a patch's records. What a file carries is drawn — a \
                 DS banner icon, memory card icons, a Spectrum or C64 screen, a save's screenshot, the board a \
                 chess or Go game ends on — and game archives are listed (WAD, PAK, VPK, MPQ, BSA, Godot, \
                 Ren'Py, RPG Maker). Minecraft data reads as a tree, a region file as a map of its chunks; tile \
                 maps list their layers. Nothing a file carries is run.",
            ),
            Family::Mail => (
                "Mail, messages and personal records",
                "A message as a message: subject, who wrote to whom and when, then its body and its \
                 attachments by name, type and size. The MIME tree is walked (alternatives, related pictures, \
                 forwarded messages, delivery reports, invitations, signed and encrypted parts named), headers \
                 and text are decoded in their charsets, and an HTML body is drawn sanitized: no script, no \
                 remote load, links shown and never followed. Outlook messages and TNEF open the same way; a \
                 mailbox lists its messages with their true count. Beside mail: chat and SMS exports as a \
                 table of messages, bank statements as their transactions with the stated balances and exact \
                 totals, bookmarks as their folder tree, e-reader clippings as cards.",
            ),
        }
    }

    /// The util binary that reads this family: one small process, started
    /// only when a file needs it.
    pub fn bin(self) -> &'static str {
        match self {
            Family::Text => "view-read-text",
            Family::Img => "view-read-img",
            Family::Cad => "view-read-cad",
            Family::Media => "view-read-media",
            Family::Data => "view-read-data",
            Family::Table => "view-read-table",
            Family::Archive => "view-read-archive",
            Family::Office => "view-read-office",
            Family::Font => "view-read-font",
            Family::Cert => "view-read-cert",
            Family::Sqlite => "view-read-sqlite",
            Family::Sub => "view-read-sub",
            Family::Bin => "view-read-bin",
            Family::Wasm => "view-read-wasm",
            Family::Torrent => "view-read-torrent",
            Family::Diff => "view-read-diff",
            Family::Ical => "view-read-ical",
            Family::Vcard => "view-read-vcard",
            Family::Pdf => "view-read-pdf",
            Family::Geo => "view-read-geo",
            Family::Sci => "view-read-sci",
            Family::Game => "view-read-game",
            Family::Mail => "view-read-mail",
        }
    }
}

/// One format: what it is called, what reads it, how it is typed.
#[derive(Clone, Copy, Debug)]
pub struct Format {
    /// The canonical id: `png`, `markdown`, `xlsx`.
    pub id: &'static str,
    pub family: Family,
    pub mime: &'static str,
    /// Every extension that names it, without the dot, lowercase.
    pub exts: &'static [&'static str],
    /// A name to show (`PNG image`, `Python source`). The id when empty.
    pub label: &'static str,
    /// The container this format is a kind of, by that container's id
    /// (`zip`, `xml`, `json`, `doc` for OLE2, `gzip`, `tar`, `tiff`…), or
    /// empty. When a file's content says only the container, a name that
    /// names this format decides.
    pub parent: &'static str,
    /// A format of another family than the text ones whose files may be
    /// plain text: words under its name are not a lie.
    pub text: bool,
    /// Extensions another format owns that files of this one carry too
    /// (a VobSub's `.sub`, an SSH key's `.pub`): the content tells them
    /// apart, and neither name is a lie.
    pub shares: &'static [&'static str],
}

/// Why the bytes of a key or a certificate are not shown unasked.
pub const SECRET: &str =
    "its bytes are not shown: a file of this kind may hold a secret key (s shows them all the same)";

impl Format {
    /// Whether a file of this format may be a private key: a reader that
    /// fails on one must not lead to its bytes.
    pub fn may_hold_secret(&self) -> bool {
        self.family == Family::Cert
    }

    /// This format, as a kind of the container `parent` (see [`Format::parent`]).
    pub const fn kind_of(mut self, parent: &'static str) -> Format {
        self.parent = parent;
        self
    }

    /// This format, whose files may be plain text (see [`Format::text`]).
    pub const fn text(mut self) -> Format {
        self.text = true;
        self
    }

    /// This format, whose files share `exts` with another (see [`Format::shares`]).
    pub const fn sharing(mut self, exts: &'static [&'static str]) -> Format {
        self.shares = exts;
        self
    }

    pub fn label(&self) -> &'static str {
        if self.label.is_empty() { self.id } else { self.label }
    }

    /// A document of this format for `path`, filled with its size.
    pub fn doc(&self, path: &Path) -> Doc {
        Doc::new(path, self.id, self.family.as_str(), self.mime).summary(self.label())
    }

    /// A document for a file named `name` at `path` (either may be `""`: a
    /// page's file has a name and no path).
    pub fn for_file(&self, path: impl Into<String>, name: impl Into<String>, size: u64) -> Doc {
        Doc {
            path: path.into(),
            name: name.into(),
            format: self.id.into(),
            family: self.family.as_str().into(),
            mime: self.mime.into(),
            size,
            ..Doc::default()
        }
        .summary(self.label())
    }
}

/// One registry line: id, family, MIME, label, extensions.
pub(crate) const fn f(
    id: &'static str,
    family: Family,
    mime: &'static str,
    label: &'static str,
    exts: &'static [&'static str],
) -> Format {
    Format { id, family, mime, label, exts, parent: "", text: false, shares: &[] }
}

/// The registry's tables: the core one, then each pack's
/// (`doc/src/packs/`). A pack is one domain's formats, kept in a file of
/// its own so two domains never meet in one list.
const TABLES: &[&[Format]] = &[
    CORE,
    crate::packs::text::FORMATS,
    crate::packs::office::FORMATS,
    crate::packs::img::FORMATS,
    crate::packs::media::FORMATS,
    crate::packs::archive::FORMATS,
    crate::packs::data::FORMATS,
    crate::packs::sci::FORMATS,
    crate::packs::cad::FORMATS,
    crate::packs::bin::FORMATS,
    crate::packs::game::FORMATS,
    crate::packs::sec::FORMATS,
    crate::packs::pim::FORMATS,
];

/// The whole-name tables, core first (see [`by_name`]).
const NAME_TABLES: &[&[(&str, &str)]] = &[
    NAMES,
    crate::packs::text::NAMES,
    crate::packs::office::NAMES,
    crate::packs::img::NAMES,
    crate::packs::media::NAMES,
    crate::packs::archive::NAMES,
    crate::packs::data::NAMES,
    crate::packs::sci::NAMES,
    crate::packs::cad::NAMES,
    crate::packs::bin::NAMES,
    crate::packs::game::NAMES,
    crate::packs::sec::NAMES,
    crate::packs::pim::NAMES,
];

/// Every format, in the order the view's legend reads it.
pub fn formats() -> impl Iterator<Item = &'static Format> + Clone {
    TABLES.iter().flat_map(|t| t.iter())
}

/// Every whole file name that is a format: `(name, format id)`.
pub fn names() -> impl Iterator<Item = (&'static str, &'static str)> + Clone {
    NAME_TABLES.iter().flat_map(|t| t.iter().copied())
}

/// The core table: the formats the first readers were written for.
const CORE: &[Format] = &[
    // ---- text: source, prose and config the window shows as text ----
    f(
        "txt",
        Family::Text,
        "text/plain",
        "Plain text",
        &["txt", "text", "log", "nfo", "me", "readme", "out", "err", "lst"],
    ),
    f("markdown", Family::Text, "text/markdown", "Markdown", &["md", "markdown", "mdown", "mkdn", "mkd", "mdx", "qmd"]),
    f("rst", Family::Text, "text/x-rst", "reStructuredText", &["rst"]),
    f("asciidoc", Family::Text, "text/asciidoc", "AsciiDoc", &["adoc", "asciidoc"]),
    f("org", Family::Text, "text/org", "Org mode", &["org"]),
    f("tex", Family::Text, "text/x-tex", "TeX / LaTeX", &["tex", "latex", "ltx", "sty", "dtx"]),
    f("ps", Family::Text, "application/postscript", "PostScript / EPS", &["ps", "eps", "ai"]),
    f("step", Family::Cad, "application/step", "STEP model", &["step", "stp"]),
    f("iges", Family::Cad, "model/iges", "IGES model", &["iges", "igs"]),
    f("eml", Family::Mail, "message/rfc822", "Email message", &["eml"]).text(),
    f("cue", Family::Media, "application/x-cue", "CUE sheet", &["cue"]).text(),
    f("m3u", Family::Media, "audio/x-mpegurl", "Playlist", &["m3u", "m3u8"]).text(),
    f("html", Family::Text, "text/html", "HTML", &["html", "htm", "xhtml", "shtml"]),
    f("css", Family::Text, "text/css", "CSS", &["css", "pcss"]),
    f("scss", Family::Text, "text/x-scss", "Sass / SCSS", &["scss", "sass"]),
    f("less", Family::Text, "text/x-less", "Less", &["less"]),
    f("javascript", Family::Text, "text/javascript", "JavaScript", &["js", "mjs", "cjs"]),
    f("typescript", Family::Text, "text/typescript", "TypeScript", &["ts", "mts", "cts"]),
    f("jsx", Family::Text, "text/jsx", "JSX", &["jsx"]),
    f("tsx", Family::Text, "text/tsx", "TSX", &["tsx"]),
    f("c", Family::Text, "text/x-c", "C source", &["c", "h"]),
    f(
        "cpp",
        Family::Text,
        "text/x-c++",
        "C++ source",
        &["cpp", "cxx", "cc", "hpp", "hxx", "hh", "c++", "h++", "ipp", "tpp", "inl", "cu", "cuh", "ino"],
    ),
    f("rust", Family::Text, "text/x-rust", "Rust source", &["rs"]),
    f("go", Family::Text, "text/x-go", "Go source", &["go"]),
    f("python", Family::Text, "text/x-python", "Python source", &["py", "pyw", "pyi"]),
    f("ruby", Family::Text, "text/x-ruby", "Ruby source", &["rb", "rake", "gemspec", "ru", "podspec", "rbw"]),
    f("php", Family::Text, "text/x-php", "PHP source", &["php", "phtml"]),
    f("java", Family::Text, "text/x-java", "Java source", &["java"]),
    f("kotlin", Family::Text, "text/x-kotlin", "Kotlin source", &["kt", "kts"]),
    f("swift", Family::Text, "text/x-swift", "Swift source", &["swift"]),
    f("csharp", Family::Text, "text/x-csharp", "C# source", &["cs"]),
    f("fsharp", Family::Text, "text/x-fsharp", "F# source", &["fs", "fsx", "fsi"]),
    f("sql", Family::Text, "text/x-sql", "SQL", &["sql", "ddl", "pgsql", "psql", "mysql", "plsql"]),
    f(
        "shell",
        Family::Text,
        "text/x-sh",
        "Shell script",
        &["sh", "bash", "zsh", "ksh", "command", "ash", "dash", "bats"],
    ),
    f("powershell", Family::Text, "text/x-powershell", "PowerShell", &["ps1", "psm1", "psd1"]),
    f("batch", Family::Text, "text/x-batch", "Batch file", &["bat", "cmd"]),
    f("lua", Family::Text, "text/x-lua", "Lua source", &["lua", "rockspec"]),
    f("perl", Family::Text, "text/x-perl", "Perl source", &["pl", "pm"]),
    f("vim", Family::Text, "text/x-vim", "Vim script", &["vim"]),
    f("asm", Family::Text, "text/x-asm", "Assembly", &["asm", "s", "nasm", "masm", "fasm"]),
    f("make", Family::Text, "text/x-make", "Makefile", &["mk", "make", "mak"]),
    f("cmake", Family::Text, "text/x-cmake", "CMake", &["cmake"]),
    f("gradle", Family::Text, "text/x-gradle", "Gradle", &["gradle"]),
    f("protobuf", Family::Text, "text/x-protobuf", "Protocol Buffers", &["proto"]),
    f("graphql", Family::Text, "application/graphql", "GraphQL", &["graphql", "gql", "graphqls"]),
    f("r", Family::Text, "text/x-r", "R source", &["r", "rmd"]),
    f("objc", Family::Text, "text/x-objc", "Objective-C", &["m", "mm"]),
    f("vb", Family::Text, "text/x-vb", "Visual Basic", &["vb", "vbs", "bas", "cls"]),
    f("pascal", Family::Text, "text/x-pascal", "Pascal", &["pas", "dpr", "lpr"]),
    f("erlang", Family::Text, "text/x-erlang", "Erlang", &["erl", "hrl", "escript"]),
    f("elixir", Family::Text, "text/x-elixir", "Elixir", &["ex", "exs"]),
    f("haskell", Family::Text, "text/x-haskell", "Haskell", &["hs", "lhs", "hsc"]),
    f("ocaml", Family::Text, "text/x-ocaml", "OCaml", &["ml", "mli"]),
    f("clojure", Family::Text, "text/x-clojure", "Clojure", &["clj", "cljs", "cljc", "edn"]),
    f("scala", Family::Text, "text/x-scala", "Scala", &["scala", "sc", "sbt"]),
    f("terraform", Family::Text, "text/x-hcl", "Terraform / HCL", &["tf", "tfvars", "hcl", "nomad"]),
    f("nix", Family::Text, "text/x-nix", "Nix", &["nix"]),
    f("zig", Family::Text, "text/x-zig", "Zig", &["zig", "zon"]),
    f("dart", Family::Text, "text/x-dart", "Dart", &["dart"]),
    f("dlang", Family::Text, "text/x-d", "D", &["d", "di"]),
    f("awk", Family::Text, "text/x-awk", "AWK", &["awk", "gawk"]),
    f("tcl", Family::Text, "text/x-tcl", "Tcl", &["tcl", "tk"]),
    f("cobol", Family::Text, "text/x-cobol", "COBOL", &["cob", "cbl", "cpy", "cobol"]),
    f("ada", Family::Text, "text/x-ada", "Ada", &["adb", "ads", "ada"]),
    f("vala", Family::Text, "text/x-vala", "Vala", &["vala", "vapi"]),
    f("prolog", Family::Text, "text/x-prolog", "Prolog", &["prolog", "pro"]),
    f("glsl", Family::Text, "text/x-glsl", "GLSL shader", &["glsl", "vert", "frag", "comp", "geom", "tesc", "tese"]),
    f("wgsl", Family::Text, "text/x-wgsl", "WGSL shader", &["wgsl"]),
    f("hlsl", Family::Text, "text/x-hlsl", "HLSL shader", &["hlsl", "fx", "fxh", "hlsli", "cginc"]),
    f("solidity", Family::Text, "text/x-solidity", "Solidity", &["sol"]),
    f("nim", Family::Text, "text/x-nim", "Nim", &["nim", "nims", "nimble"]),
    f("crystal", Family::Text, "text/x-crystal", "Crystal", &["cr"]),
    f("haxe", Family::Text, "text/x-haxe", "Haxe", &["hx"]),
    f("processing", Family::Text, "text/x-processing", "Processing", &["pde"]),
    f("qml", Family::Text, "text/x-qml", "QML", &["qml", "qbs"]),
    f("wat", Family::Text, "text/x-wat", "WebAssembly text", &["wat", "wast"]),
    f("http", Family::Text, "message/http", "HTTP message", &["http", "rest"]),
    f("todo", Family::Text, "text/plain", "To-do list", &["todo"]),
    f("docker", Family::Text, "text/x-dockerfile", "Dockerfile", &["dockerfile", "containerfile"]),
    f("julia", Family::Text, "text/x-julia", "Julia", &["jl"]),
    f("groovy", Family::Text, "text/x-groovy", "Groovy", &["groovy", "gvy", "gsh"]),
    f("lisp", Family::Text, "text/x-lisp", "Lisp", &["lisp", "lsp", "cl"]),
    f("scheme", Family::Text, "text/x-scheme", "Scheme", &["scm", "ss", "sld", "sls"]),
    f("fortran", Family::Text, "text/x-fortran", "Fortran", &["f", "for", "f90", "f95", "f03", "f08", "f77", "fpp"]),
    f("verilog", Family::Text, "text/x-verilog", "Verilog", &["v", "vh"]),
    f("vhdl", Family::Text, "text/x-vhdl", "VHDL", &["vhdl"]),
    f("elm", Family::Text, "text/x-elm", "Elm", &["elm"]),
    f("svelte", Family::Text, "text/x-svelte", "Svelte component", &["svelte"]),
    f("vue", Family::Text, "text/x-vue", "Vue component", &["vue"]),
    f("astro", Family::Text, "text/x-astro", "Astro component", &["astro"]),
    f("template", Family::Text, "text/x-template", "Go template", &["tmpl", "gotmpl", "gohtml"]),
    f("starlark", Family::Text, "text/x-starlark", "Starlark / Bazel", &["bzl", "bazel", "star"]),
    f("just", Family::Text, "text/x-just", "Justfile", &["just"]),
    f("ninja", Family::Text, "text/x-ninja", "Ninja build", &["ninja"]),
    f("gdscript", Family::Text, "text/x-gdscript", "GDScript", &["gd"]),
    f("raku", Family::Text, "text/x-raku", "Raku", &["raku", "rakumod", "p6"]),
    f("purescript", Family::Text, "text/x-purescript", "PureScript", &["purs"]),
    f("lean", Family::Text, "text/x-lean", "Lean", &["lean"]),
    f("thrift", Family::Text, "text/x-thrift", "Thrift", &["thrift"]),
    f("gcode", Family::Cad, "text/x-gcode", "G-code", &["gcode", "gco", "ngc", "gc", "tap", "cnc"]).sharing(&["nc"]),
    f("openscad", Family::Text, "text/x-openscad", "OpenSCAD", &["scad"]),
    f("gettext", Family::Table, "text/x-gettext-translation", "gettext translation", &["po", "pot"]),
    f("autohotkey", Family::Text, "text/x-autohotkey", "AutoHotkey", &["ahk"]),
    f("applescript", Family::Text, "text/x-applescript", "AppleScript", &["applescript"]),
    f("nsis", Family::Text, "text/x-nsis", "Installer script", &["nsi", "nsh", "iss"]),
    // ---- data: structured documents shown as a tree ----
    f(
        "json",
        Family::Data,
        "application/json",
        "JSON",
        &["json", "webmanifest", "jsonld", "map", "tfstate", "avsc", "code-workspace"],
    ),
    f("jsonl", Family::Data, "application/x-ndjson", "JSON lines", &["jsonl", "ndjson"]),
    f(
        "xml",
        Family::Data,
        "application/xml",
        "XML",
        &[
            "xml",
            "xsd",
            "xsl",
            "xslt",
            "xaml",
            "csproj",
            "vbproj",
            "fsproj",
            "vcxproj",
            "props",
            "targets",
            "nuspec",
            "wsdl",
            "drawio",
            "ui",
            "qrc",
            "pom",
            "iml",
            "storyboard",
            "xib",
            "glade",
            "rdf",
            "owl",
            "urdf",
            "ncx",
            "opf",
            "xmp",
            "mpd",
            "wxs",
        ],
    ),
    f("toml", Family::Data, "application/toml", "TOML", &["toml"]),
    f("yaml", Family::Data, "application/yaml", "YAML", &["yaml", "yml"]),
    f(
        "ini",
        Family::Data,
        "text/plain",
        "INI / config",
        &["ini", "cfg", "conf", "cnf", "desktop", "service", "timer", "socket", "inf", "url", "ovpn"],
    ),
    f("env", Family::Data, "text/x-env", "Environment file", &["env"]),
    f("ipynb", Family::Data, "application/x-ipynb+json", "Jupyter notebook", &["ipynb"]),
    f("hjson", Family::Data, "application/hjson", "HJSON", &["hjson"]),
    f("json5", Family::Data, "application/json5", "JSON5", &["json5", "jsonc"]),
    // ---- tables ----
    f("csv", Family::Table, "text/csv", "CSV table", &["csv"]),
    f("tsv", Family::Table, "text/tab-separated-values", "TSV table", &["tsv", "tab"]),
    f("psv", Family::Table, "text/plain", "Delimited table", &["psv", "ssv", "dsv"]),
    // ---- pictures ----
    f("png", Family::Img, "image/png", "PNG image", &["png", "apng"]),
    f("jpeg", Family::Img, "image/jpeg", "JPEG image", &["jpg", "jpeg", "jpe", "jfif"]),
    f("gif", Family::Img, "image/gif", "GIF image", &["gif"]),
    f("webp", Family::Img, "image/webp", "WebP image", &["webp"]),
    f("bmp", Family::Img, "image/bmp", "Bitmap", &["bmp", "dib"]),
    f("ico", Family::Img, "image/x-icon", "Icon", &["ico", "cur"]),
    f("tiff", Family::Img, "image/tiff", "TIFF image", &["tif", "tiff"]),
    f("svg", Family::Img, "image/svg+xml", "SVG vector image", &["svg", "svgz"]),
    f("avif", Family::Img, "image/avif", "AVIF image", &["avif"]),
    f("heic", Family::Img, "image/heic", "HEIC image", &["heic", "heif", "hif"]),
    f("jxl", Family::Img, "image/jxl", "JPEG XL image", &["jxl"]),
    f("psd", Family::Img, "image/vnd.adobe.photoshop", "Photoshop document", &["psd", "psb", "pdd"]),
    f("xcf", Family::Img, "image/x-xcf", "GIMP image", &["xcf"]),
    f("dds", Family::Img, "image/vnd-ms.dds", "DirectDraw surface", &["dds"]),
    f("tga", Family::Img, "image/x-tga", "Targa image", &["tga", "targa"]),
    f("qoi", Family::Img, "image/qoi", "QOI image", &["qoi"]),
    f("pnm", Family::Img, "image/x-portable-anymap", "Netpbm image", &["pnm", "pbm", "pgm", "ppm", "pam"]),
    f("exr", Family::Img, "image/x-exr", "OpenEXR image", &["exr"]),
    f("hdr", Family::Img, "image/vnd.radiance", "Radiance HDR", &["hdr"]),
    f("icns", Family::Img, "image/icns", "Apple icon", &["icns"]),
    // ---- CAD drawings and 3D models ----
    f("dxf", Family::Cad, "image/vnd.dxf", "DXF drawing", &["dxf"]),
    f("dwg", Family::Cad, "image/vnd.dwg", "DWG drawing", &["dwg"]),
    f("stl", Family::Cad, "model/stl", "STL model", &["stl"]),
    f("obj", Family::Cad, "model/obj", "Wavefront model", &["obj"]),
    f("3ds", Family::Cad, "application/x-3ds", "3D Studio model", &["3ds"]),
    f("ply", Family::Cad, "model/ply", "PLY model", &["ply"]),
    // ---- sound and video ----
    f("mp3", Family::Media, "audio/mpeg", "MP3 audio", &["mp3"]),
    f("wav", Family::Media, "audio/wav", "WAV audio", &["wav", "wave", "bwf"]),
    f("ogg", Family::Media, "audio/ogg", "Ogg media", &["ogg", "oga", "ogv", "ogx"]),
    f("opus", Family::Media, "audio/opus", "Opus audio", &["opus"]),
    f("flac", Family::Media, "audio/flac", "FLAC audio", &["flac"]),
    f("m4a", Family::Media, "audio/mp4", "M4A audio", &["m4a", "m4b", "m4r"]),
    f("aac", Family::Media, "audio/aac", "AAC audio", &["aac"]),
    f("mp4", Family::Media, "video/mp4", "MP4 video", &["mp4"]),
    f("webm", Family::Media, "video/webm", "WebM video", &["webm", "weba"]),
    f("matroska", Family::Media, "video/x-matroska", "Matroska video", &["mkv", "mka"]),
    f("mov", Family::Media, "video/quicktime", "QuickTime movie", &["mov", "qt"]),
    f("avi", Family::Media, "video/x-msvideo", "AVI video", &["avi", "divx"]),
    f("wmv", Family::Media, "video/x-ms-wmv", "Windows Media video", &["wmv", "wma", "asf"]),
    f("flv", Family::Media, "video/x-flv", "Flash video", &["flv"]),
    f("3gp", Family::Media, "video/3gpp", "3GPP video", &["3gp"]),
    f("mpeg", Family::Media, "video/mpeg", "MPEG video", &["mpeg", "mpg", "mpe", "vob", "m2p"]),
    f("aiff", Family::Media, "audio/aiff", "AIFF audio", &["aiff", "aif"]),
    f("midi", Family::Media, "audio/midi", "MIDI", &["mid", "midi", "kar"]),
    f("amr", Family::Media, "audio/amr", "AMR audio", &["amr"]),
    f("m2ts", Family::Media, "video/mp2t", "MPEG transport stream", &["m2ts", "m2t", "trp", "tp"]).sharing(&["ts"]),
    f("realmedia", Family::Media, "application/vnd.rn-realmedia", "RealMedia", &["rm", "rmvb", "ra"]),
    f("mxf", Family::Media, "application/mxf", "MXF video", &["mxf"]),
    f("ac3", Family::Media, "audio/ac3", "Dolby Digital audio", &["ac3"]),
    f("wavpack", Family::Media, "audio/x-wavpack", "WavPack audio", &["wv"]),
    f("ape", Family::Media, "audio/x-ape", "Monkey's Audio", &["ape"]),
    f("musepack", Family::Media, "audio/x-musepack", "Musepack audio", &["mpc"]),
    f("tta", Family::Media, "audio/x-tta", "True Audio", &["tta"]),
    f("au", Family::Media, "audio/basic", "Sun audio", &["au", "snd"]),
    f("caf", Family::Media, "audio/x-caf", "Core Audio", &["caf"]),
    f("tracker", Family::Media, "audio/x-mod", "ProTracker module", &["mod"]),
    // ---- archives ----
    f(
        "zip",
        Family::Archive,
        "application/zip",
        "ZIP archive",
        &["zip", "zipx", "sb3", "pk3", "usdz", "npz", "oxt"],
    )
    // A self-extracting archive is a program by name, an archive by content.
    .sharing(&["exe"]),
    f("tar", Family::Archive, "application/x-tar", "TAR archive", &["tar", "ova", "gem", "pax", "gtar", "ustar"]),
    f("gzip", Family::Archive, "application/gzip", "gzip archive", &["gz", "tgz", "unitypackage", "crate", "emz"]),
    f("bzip2", Family::Archive, "application/x-bzip2", "bzip2 archive", &["bz2", "tbz2", "tbz"]),
    f("xz", Family::Archive, "application/x-xz", "XZ archive", &["xz", "txz", "lzma"]),
    f("zstd", Family::Archive, "application/zstd", "Zstandard archive", &["zst", "tzst"]),
    f("sevenz", Family::Archive, "application/x-7z-compressed", "7-Zip archive", &["7z"]),
    f("rar", Family::Archive, "application/vnd.rar", "RAR archive", &["rar"]),
    f("cab", Family::Archive, "application/vnd.ms-cab-compressed", "Cabinet archive", &["cab"]),
    f("deb", Family::Archive, "application/vnd.debian.binary-package", "Debian package", &["deb", "udeb"]),
    f("rpm", Family::Archive, "application/x-rpm", "RPM package", &["rpm"]),
    f("iso", Family::Archive, "application/x-iso9660-image", "Disc image", &["iso"]),
    f("jar", Family::Archive, "application/java-archive", "Java archive", &["jar", "war", "ear"]).kind_of("zip"),
    f("apk", Family::Archive, "application/vnd.android.package-archive", "Android package", &["apk", "aab", "aar"])
        .kind_of("zip"),
    f("crx", Family::Archive, "application/x-chrome-extension", "Browser extension", &["crx", "xpi"]).kind_of("zip"),
    f("lz4", Family::Archive, "application/x-lz4", "LZ4 archive", &["lz4"]),
    f("cpio", Family::Archive, "application/x-cpio", "cpio archive", &["cpio"]),
    f("ar", Family::Archive, "application/x-archive", "ar archive", &["a", "lib"]),
    f("brotli", Family::Archive, "application/x-brotli", "Brotli stream", &["br"]),
    f("compress", Family::Archive, "application/x-compress", "compress archive", &["z", "taz"]),
    f("whl", Family::Archive, "application/zip", "Python wheel", &["whl"]).kind_of("zip"),
    f("nupkg", Family::Archive, "application/zip", "NuGet package", &["nupkg"]).kind_of("zip"),
    f("vsix", Family::Archive, "application/zip", "VS Code extension", &["vsix"]).kind_of("zip"),
    f("ipa", Family::Archive, "application/zip", "iOS app", &["ipa"]).kind_of("zip"),
    f("3mf", Family::Cad, "model/3mf", "3MF model", &["3mf"]).kind_of("zip"),
    f("dwf", Family::Archive, "model/vnd.dwf", "DWF drawing", &["dwf"]).kind_of("zip"),
    f("arj", Family::Archive, "application/x-arj", "ARJ archive", &["arj"]).sharing(&["exe"]),
    f("lzh", Family::Archive, "application/x-lzh-compressed", "LHA archive", &["lzh", "lha"]),
    // Taken over from the binary containers: read through its block map here.
    f("vhd", Family::Archive, "application/x-vhd", "Virtual disk", &["vhd", "vhdx", "vmdk", "vdi", "qcow", "qcow2"]),
    f("snap", Family::Archive, "application/vnd.squashfs", "SquashFS image", &["snap", "squashfs", "sqfs", "sfs"]),
    f("pkg", Family::Archive, "application/x-newton-compatible-pkg", "macOS package", &["pkg", "mpkg", "xar", "safariextz"]),
    f("wim", Family::Archive, "application/x-ms-wim", "Windows image", &["wim", "swm", "esd"]),
    // ---- office documents ----
    f(
        "docx",
        Family::Office,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "Word document",
        &["docx", "docm", "dotx", "dotm"],
    )
    .kind_of("zip"),
    f(
        "xlsx",
        Family::Office,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "Excel workbook",
        &["xlsx", "xlsm", "xltx", "xltm"],
    )
    .kind_of("zip"),
    f(
        "pptx",
        Family::Office,
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "PowerPoint deck",
        &["pptx", "pptm", "potx", "potm", "ppsx", "ppsm"],
    )
    .kind_of("zip"),
    f("doc", Family::Office, "application/msword", "Word 97 document", &["doc", "dot"]),
    f("xls", Family::Office, "application/vnd.ms-excel", "Excel 97 workbook", &["xls", "xlt"]),
    f("ppt", Family::Office, "application/vnd.ms-powerpoint", "PowerPoint 97 deck", &["ppt", "pps"]),
    f(
        "odt",
        Family::Office,
        "application/vnd.oasis.opendocument.text",
        "OpenDocument text",
        &["odt", "ott", "odm", "oth"],
    )
    .kind_of("zip"),
    f("ods", Family::Office, "application/vnd.oasis.opendocument.spreadsheet", "OpenDocument sheet", &["ods", "ots"])
        .kind_of("zip"),
    f("odp", Family::Office, "application/vnd.oasis.opendocument.presentation", "OpenDocument deck", &["odp", "otp"])
        .kind_of("zip"),
    f("epub", Family::Office, "application/epub+zip", "EPUB book", &["epub"]).kind_of("zip"),
    f("pages", Family::Office, "application/vnd.apple.pages", "Pages document", &["pages"]).kind_of("zip"),
    f("numbers", Family::Office, "application/vnd.apple.numbers", "Numbers sheet", &["numbers"]).kind_of("zip"),
    f("keynote", Family::Office, "application/vnd.apple.keynote", "Keynote deck", &["key"]).kind_of("zip"),
    // ---- fonts ----
    f("ttf", Family::Font, "font/ttf", "TrueType font", &["ttf"]),
    f("otf", Family::Font, "font/otf", "OpenType font", &["otf"]),
    f("woff", Family::Font, "font/woff", "WOFF font", &["woff"]),
    f("woff2", Family::Font, "font/woff2", "WOFF2 font", &["woff2"]),
    f("ttc", Family::Font, "font/collection", "TrueType collection", &["ttc", "otc"]),
    f("pfb", Family::Font, "application/x-font-type1", "PostScript font", &["pfb", "pfa"]),
    // ---- certificates and keys ----
    f("pem", Family::Cert, "application/x-pem-file", "PEM file", &["pem"]),
    f("crt", Family::Cert, "application/x-x509-ca-cert", "X.509 certificate", &["crt", "cer", "der"]),
    f("p12", Family::Cert, "application/x-pkcs12", "PKCS#12 bundle", &["p12", "pfx"]),
    f("key", Family::Cert, "application/x-pem-file", "Key", &[]).sharing(&["key"]),
    f("csr", Family::Cert, "application/pkcs10", "Certificate request", &["csr"]),
    f("crl", Family::Cert, "application/pkix-crl", "Revocation list", &["crl"]),
    f("p7b", Family::Cert, "application/x-pkcs7-certificates", "PKCS#7 bundle", &["p7b", "p7c"]),
    f("pgp", Family::Cert, "application/pgp-encrypted", "PGP data", &["asc", "gpg", "pgp", "sig"]),
    f("sshkey", Family::Cert, "text/plain", "SSH public key", &[]).sharing(&["pub"]),
    // ---- databases ----
    f(
        "sqlite",
        Family::Sqlite,
        "application/vnd.sqlite3",
        "SQLite database",
        &["sqlite", "sqlite3", "db", "db3", "s3db", "sl3", "gpkg", "mbtiles"],
    ),
    // ---- subtitles ----
    f("srt", Family::Sub, "application/x-subrip", "SubRip subtitles", &["srt"]),
    f("vtt", Family::Sub, "text/vtt", "WebVTT subtitles", &["vtt"]),
    f("ass", Family::Sub, "text/x-ssa", "ASS subtitles", &["ass", "ssa"]),
    f("lrc", Family::Sub, "text/x-lrc", "LRC lyrics", &["lrc"]),
    f("microdvd", Family::Sub, "text/x-microdvd", "MicroDVD subtitles", &["sub"]),
    // ---- executables, objects and other binary containers ----
    f("elf", Family::Bin, "application/x-elf", "ELF binary", &["elf", "so", "o", "ko", "axf"]),
    f(
        "exe",
        Family::Bin,
        "application/vnd.microsoft.portable-executable",
        "Windows executable",
        &["exe", "dll", "sys", "scr", "ocx", "cpl", "drv", "efi", "com", "mui", "pyd"],
    ),
    f("macho", Family::Bin, "application/x-mach-binary", "Mach-O binary", &["macho", "dylib"]),
    f("class", Family::Bin, "application/java-vm", "Java class", &["class"]),
    f("pyc", Family::Bin, "application/x-python-code", "Python bytecode", &["pyc", "pyo"]),
    f("luac", Family::Bin, "application/x-lua-bytecode", "Lua bytecode", &["luac"]),
    f("dex", Family::Bin, "application/x-dex", "Dalvik executable", &["dex"]),
    f("msi", Family::Bin, "application/x-msi", "Windows installer", &["msi"]),
    // Most images open with their first zlib chunk: the name says which zlib stream this is.
    f("dmg", Family::Bin, "application/x-apple-diskimage", "macOS disk image", &["dmg"]).kind_of("zlib"),
    f("appimage", Family::Bin, "application/x-executable", "AppImage", &["appimage"]),
    f(
        "bin",
        Family::Bin,
        "application/octet-stream",
        "Binary data",
        &["bin", "dat", "img", "raw", "dump", "mem"],
    ),
    f("blend", Family::Cad, "application/x-blender", "Blender scene", &["blend"]),
    f("fbx", Family::Cad, "application/x-fbx", "FBX model", &["fbx"]),
    f("glb", Family::Cad, "model/gltf-binary", "glTF binary model", &["glb"]),
    f("skp", Family::Cad, "application/x-sketchup", "SketchUp model", &["skp"]),
    f("3dm", Family::Bin, "model/vnd.3dm", "Rhino model", &["3dm"]),
    f("max", Family::Bin, "application/x-3ds-max", "3ds Max scene", &["max"]),
    f("lit", Family::Bin, "application/x-ms-reader", "Microsoft Reader book", &["lit"]),
    f("parquet", Family::Table, "application/vnd.apache.parquet", "Parquet table", &["parquet"]),
    f("avro", Family::Table, "application/avro", "Avro data", &["avro"]),
    f("orc", Family::Table, "application/vnd.apache.orc", "ORC table", &["orc"]),
    f("pcap", Family::Bin, "application/vnd.tcpdump.pcap", "Packet capture", &["pcap", "pcapng", "cap"]),
    f("mdb", Family::Bin, "application/x-msaccess", "Access database", &["mdb", "accdb"]),
    f("djvu", Family::Bin, "image/vnd.djvu", "DjVu document", &["djvu", "djv"]),
    f("chm", Family::Bin, "application/vnd.ms-htmlhelp", "CHM help", &["chm"]),
    f("vsd", Family::Bin, "application/vnd.visio", "Visio drawing", &["vsd", "vsdx", "vssx"]).kind_of("zip"),
    f("pub", Family::Bin, "application/x-mspublisher", "Publisher document", &["pub"]),
    f("one", Family::Bin, "application/onenote", "OneNote notebook", &["one", "onetoc2"]),
    f("swf", Family::Bin, "application/x-shockwave-flash", "Flash movie", &["swf"]),
    f("lnk", Family::Bin, "application/x-ms-shortcut", "Windows shortcut", &["lnk"]),
    f("kdbx", Family::Cert, "application/x-keepass2", "KeePass database", &["kdbx"]),
    f("jks", Family::Cert, "application/x-java-keystore", "Java keystore", &["jks", "keystore"]),
    f("gguf", Family::Data, "application/x-gguf", "GGUF model", &["gguf"]),
    f("safetensors", Family::Data, "application/x-safetensors", "Safetensors weights", &["safetensors"]),
    f("npy", Family::Table, "application/x-npy", "NumPy array", &["npy"]),
    f("hdf5", Family::Data, "application/x-hdf5", "HDF5 / NetCDF data", &["h5", "hdf5", "he5", "nc"]),
    f("wasm", Family::Wasm, "application/wasm", "WebAssembly module", &["wasm"]),
    f("torrent", Family::Torrent, "application/x-bittorrent", "BitTorrent file", &["torrent"]),
    f("diff", Family::Diff, "text/x-diff", "Diff / patch", &["diff", "patch"]),
    f("ical", Family::Ical, "text/calendar", "iCalendar", &["ics", "ifb", "ical", "icalendar"]),
    f("vcard", Family::Vcard, "text/vcard", "vCard", &["vcf", "vcard"]),
    f("pdf", Family::Pdf, "application/pdf", "PDF document", &["pdf"]),
];

/// The format an extension names (case-insensitive, with or without the dot).
pub fn by_ext(ext: &str) -> Option<&'static Format> {
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    formats().find(|f| f.exts.contains(&ext.as_str()))
}

/// File names that are a format by themselves: no extension says what a
/// `Makefile` is. Lowercase; `(name, format id)`.
const NAMES: &[(&str, &str)] = &[
    ("makefile", "make"),
    ("gnumakefile", "make"),
    ("dockerfile", "docker"),
    ("containerfile", "docker"),
    ("cmakelists.txt", "cmake"),
    ("justfile", "just"),
    ("jenkinsfile", "groovy"),
    ("rakefile", "ruby"),
    ("gemfile", "ruby"),
    ("vagrantfile", "ruby"),
    ("brewfile", "ruby"),
    ("podfile", "ruby"),
    ("pkgbuild", "shell"),
    ("apkbuild", "shell"),
    (".bashrc", "shell"),
    (".bash_profile", "shell"),
    (".bash_aliases", "shell"),
    (".zshrc", "shell"),
    (".zprofile", "shell"),
    (".zshenv", "shell"),
    (".profile", "shell"),
    (".env", "env"),
    (".envrc", "shell"),
    (".gitconfig", "ini"),
    (".gitmodules", "ini"),
    (".editorconfig", "ini"),
    (".npmrc", "ini"),
    (".pylintrc", "ini"),
    (".flake8", "ini"),
    (".clang-format", "yaml"),
    (".clang-tidy", "yaml"),
    ("cargo.lock", "toml"),
    ("poetry.lock", "toml"),
    ("uv.lock", "toml"),
    ("pipfile", "toml"),
    ("pipfile.lock", "json"),
    ("flake.lock", "json"),
    (".babelrc", "json5"),
    (".eslintrc", "json5"),
    (".prettierrc", "json5"),
    ("build", "starlark"),
    ("workspace", "starlark"),
    ("meson.build", "python"),
    ("sconstruct", "python"),
    (".vimrc", "vim"),
    // Names whose "extension" is another format's: these are plain text.
    ("go.mod", "txt"),
    ("go.sum", "txt"),
];

/// The format a file's whole name names, before its extension is asked:
/// `Makefile`, `Dockerfile.dev`, `.env.local`, `CMakeLists.txt`.
pub fn by_name(name: &str) -> Option<&'static Format> {
    let name = name.to_ascii_lowercase();
    let id = names().find(|(n, _)| *n == name).map(|(_, id)| id).or_else(|| {
        // A variant keeps its family: `Dockerfile.dev`, `.env.local` —
        // unless its extension is a format's own: `Makefile.toml` is TOML.
        let (_, ext) = name.rsplit_once('.')?;
        if by_ext(ext).is_some() {
            return None;
        }
        [("dockerfile.", "docker"), (".env.", "env"), ("makefile.", "make")]
            .into_iter()
            .find(|(prefix, _)| name.starts_with(prefix))
            .map(|(_, id)| id)
    })?;
    by_id(id)
}

/// `formats.md`: every format the registry holds, by family, with what
/// the window shows of each family. The file in the repository is this
/// text, and a test keeps it so.
pub fn formats_md() -> String {
    let extensions: usize = formats().map(|f| f.exts.len()).sum();
    let families = Family::ALL.iter().filter(|family| formats().any(|f| f.family == **family)).count();
    let mut out = format!(
        "# Formats\n\n\
         view opens **{} formats** ({extensions} extensions, {} file names) in {} families. A file is named by \
         its content first — its signature, then its text — and by its name last, so a wrong extension \
         still opens as what the file is.\n\n\
         This file is generated from `doc/src/registry.rs`: after a change there, \
         `VIEW_WRITE_FORMATS=1 cargo test -p view-doc formats_md` rewrites it.\n",
        count(),
        names().count(),
        families,
    );
    for family in Family::ALL {
        let (title, shows) = family.shows();
        let formats: Vec<&Format> = formats().filter(|f| f.family == family).collect();
        // A family no pack has filled yet has nothing to list.
        if formats.is_empty() {
            continue;
        }
        out.push_str(&format!("\n## {title} ({})\n\n{shows}\n\n| format | extensions |\n|---|---|\n", formats.len()));
        for f in formats {
            let code = |exts: &[&str]| exts.iter().map(|e| format!("`.{e}`")).collect::<Vec<_>>().join(" ");
            let exts = match (f.exts, f.shares) {
                ([], []) => "by its name or content".to_string(),
                (own, []) => code(own),
                ([], shared) => format!("{} by its content", code(shared)),
                (own, shared) => format!("{}, and {} by its content", code(own), code(shared)),
            };
            out.push_str(&format!("| {} | {exts} |\n", f.label()));
        }
    }
    out.push_str("\n## File names\n\nNames that are a format by themselves, whatever their extension.\n\n| name | opens as |\n|---|---|\n");
    for (name, id) in names() {
        out.push_str(&format!("| `{name}` | {} |\n", by_id(id).map_or(id, |f| f.label())));
    }
    out
}

/// The format a file's name names: its whole name when that is one
/// ([`by_name`]), else its extension.
pub fn of_name(name: &str) -> Option<&'static Format> {
    by_name(name).or_else(|| Path::new(name).extension().and_then(|e| by_ext(&e.to_string_lossy())))
}

/// The format with that canonical id.
pub fn by_id(id: &str) -> Option<&'static Format> {
    formats().find(|f| f.id == id)
}

/// How many formats the readers know (the view shows it).
pub fn count() -> usize {
    formats().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hundred_formats_and_every_extension_is_unique() {
        assert!(count() >= 100, "the registry holds {} formats", count());
        let mut seen = std::collections::HashMap::new();
        for f in formats() {
            for e in f.exts {
                if *e == "iso? " {
                    continue;
                }
                if let Some(was) = seen.insert(*e, f.id) {
                    panic!("extension .{e} is claimed by {was} and {}", f.id);
                }
            }
        }
    }

    #[test]
    fn ids_are_unique_and_bins_are_named() {
        let mut ids = std::collections::HashSet::new();
        for f in formats() {
            assert!(ids.insert(f.id), "format id {} twice", f.id);
            assert!(f.family.bin().starts_with("view-read-"), "{}", f.family.bin());
        }
    }

    #[test]
    fn extensions_find_their_format() {
        assert_eq!(by_ext(".PNG").unwrap().id, "png");
        assert_eq!(by_ext("gz").unwrap().id, "gzip");
        assert_eq!(by_ext("rs").unwrap().family, Family::Text);
        assert_eq!(by_ext("docx").unwrap().family, Family::Office);
        assert!(by_ext("nope").is_none());
    }

    /// `formats.md` is the registry, written out: a format added or
    /// renamed without it fails here, and `VIEW_WRITE_FORMATS=1` rewrites it.
    #[test]
    fn formats_md_is_the_registry_written_out() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../formats.md");
        if std::env::var_os("VIEW_WRITE_FORMATS").is_some() {
            std::fs::write(&path, formats_md()).unwrap();
        }
        let kept = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(kept == formats_md(), "formats.md is stale: VIEW_WRITE_FORMATS=1 cargo test -p view-doc formats_md");
        // Every format has its family, and a whole name its format.
        assert!(formats().all(|f| Family::ALL.contains(&f.family)));
        for (name, id) in names() {
            assert!(by_id(id).is_some(), "{name} names {id}, which is no format");
            assert_eq!(name, name.to_ascii_lowercase(), "a whole name is kept lowercase");
        }
        // A format that is a kind of a container names a real one.
        for f in formats().filter(|f| !f.parent.is_empty()) {
            assert!(by_id(f.parent).is_some(), "{} is a kind of {}, which is no format", f.id, f.parent);
        }
    }

    #[test]
    fn whole_names_find_their_format() {
        for (name, id) in [
            ("Makefile", "make"),
            ("Dockerfile", "docker"),
            ("Dockerfile.dev", "docker"),
            ("CMakeLists.txt", "cmake"),
            (".env", "env"),
            (".env.local", "env"),
            ("Cargo.lock", "toml"),
        ] {
            assert_eq!(by_name(name).map(|f| f.id), Some(id), "{name}");
        }
        assert!(by_name("notes.txt").is_none());
        assert_eq!(of_name("notes.TXT").map(|f| f.id), Some("txt"));
        assert_eq!(of_name("CMakeLists.txt").map(|f| f.id), Some("cmake"));
        // Every name in the table points at a format that exists.
        for (name, id) in NAMES {
            assert!(by_id(id).is_some(), "{name} names {id}, which is no format");
        }
        // An extension that is a format's own says more than a prefix.
        assert_eq!(of_name("Makefile.toml").unwrap().id, "toml");
    }

    /// Every format has a name, a MIME and a family; every extension finds
    /// it; and every family has its util.
    #[test]
    fn every_format_is_whole() {
        for f in formats() {
            assert!(f.mime.contains('/'), "{} has no MIME: {}", f.id, f.mime);
            assert!(!f.label().is_empty(), "{} has no label", f.id);
            assert_eq!(by_id(f.id).unwrap().id, f.id);
            assert!(f.family.bin().starts_with("view-read-"));
            for e in f.exts {
                assert_eq!(by_ext(e).unwrap().id, f.id, "extension .{e} does not find {}", f.id);
            }
            // A format no extension names is named by a whole file name, or
            // says which extensions it shares.
            let named = names().any(|(_, id)| id == f.id);
            assert!(!f.exts.is_empty() || !f.shares.is_empty() || named, "{} has no extension", f.id);
            for e in f.shares {
                assert!(!f.exts.contains(e), "{} both owns and shares .{e}", f.id);
            }
        }
    }
}
