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
}

impl Format {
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

const fn f(
    id: &'static str,
    family: Family,
    mime: &'static str,
    label: &'static str,
    exts: &'static [&'static str],
) -> Format {
    Format { id, family, mime, label, exts }
}

/// The registry, in the order the view's legend reads it.
pub const FORMATS: &[Format] = &[
    // ---- text: source, prose and config the window shows as text ----
    f(
        "txt",
        Family::Text,
        "text/plain",
        "Plain text",
        &["txt", "text", "log", "nfo", "me", "man", "readme", "1", "2", "3", "4", "5", "6", "7", "8", "9"],
    ),
    f("markdown", Family::Text, "text/markdown", "Markdown", &["md", "markdown", "mdown", "mkdn", "mkd", "mdx"]),
    f("rst", Family::Text, "text/x-rst", "reStructuredText", &["rst"]),
    f("asciidoc", Family::Text, "text/asciidoc", "AsciiDoc", &["adoc", "asciidoc"]),
    f("org", Family::Text, "text/org", "Org mode", &["org"]),
    f("tex", Family::Text, "text/x-tex", "TeX / LaTeX", &["tex", "latex", "ltx", "bib"]),
    f("rtf", Family::Text, "application/rtf", "Rich Text", &["rtf"]),
    f("ps", Family::Text, "application/postscript", "PostScript / EPS", &["ps", "eps", "ai"]),
    f("step", Family::Text, "application/step", "STEP model", &["step", "stp"]),
    f("iges", Family::Text, "model/iges", "IGES model", &["iges", "igs"]),
    f("eml", Family::Text, "message/rfc822", "Email message", &["eml", "mbox"]),
    f("cue", Family::Text, "application/x-cue", "CUE sheet", &["cue"]),
    f("m3u", Family::Text, "audio/x-mpegurl", "Playlist", &["m3u", "m3u8"]),
    f("html", Family::Text, "text/html", "HTML", &["html", "htm", "xhtml", "shtml"]),
    f("css", Family::Text, "text/css", "CSS", &["css"]),
    f("scss", Family::Text, "text/x-scss", "Sass / SCSS", &["scss", "sass"]),
    f("less", Family::Text, "text/x-less", "Less", &["less"]),
    f("javascript", Family::Text, "text/javascript", "JavaScript", &["js", "mjs", "cjs"]),
    f("typescript", Family::Text, "text/typescript", "TypeScript", &["ts", "mts", "cts"]),
    f("jsx", Family::Text, "text/jsx", "JSX", &["jsx"]),
    f("tsx", Family::Text, "text/tsx", "TSX", &["tsx"]),
    f("c", Family::Text, "text/x-c", "C source", &["c", "h"]),
    f("cpp", Family::Text, "text/x-c++", "C++ source", &["cpp", "cxx", "cc", "hpp", "hxx", "hh"]),
    f("rust", Family::Text, "text/x-rust", "Rust source", &["rs"]),
    f("go", Family::Text, "text/x-go", "Go source", &["go"]),
    f("python", Family::Text, "text/x-python", "Python source", &["py", "pyw", "pyi"]),
    f("ruby", Family::Text, "text/x-ruby", "Ruby source", &["rb", "rake", "gemspec"]),
    f("php", Family::Text, "text/x-php", "PHP source", &["php", "phtml"]),
    f("java", Family::Text, "text/x-java", "Java source", &["java"]),
    f("kotlin", Family::Text, "text/x-kotlin", "Kotlin source", &["kt", "kts"]),
    f("swift", Family::Text, "text/x-swift", "Swift source", &["swift"]),
    f("csharp", Family::Text, "text/x-csharp", "C# source", &["cs"]),
    f("fsharp", Family::Text, "text/x-fsharp", "F# source", &["fs", "fsx", "fsi"]),
    f("sql", Family::Text, "text/x-sql", "SQL", &["sql"]),
    f("shell", Family::Text, "text/x-sh", "Shell script", &["sh", "bash", "zsh", "fish", "ksh"]),
    f("powershell", Family::Text, "text/x-powershell", "PowerShell", &["ps1", "psm1", "psd1"]),
    f("batch", Family::Text, "text/x-batch", "Batch file", &["bat", "cmd"]),
    f("lua", Family::Text, "text/x-lua", "Lua source", &["lua"]),
    f("perl", Family::Text, "text/x-perl", "Perl source", &["pl", "pm"]),
    f("vim", Family::Text, "text/x-vim", "Vim script", &["vim"]),
    f("asm", Family::Text, "text/x-asm", "Assembly", &["asm", "s", "nasm"]),
    f("make", Family::Text, "text/x-make", "Makefile", &["mk", "make", "mak"]),
    f("cmake", Family::Text, "text/x-cmake", "CMake", &["cmake"]),
    f("gradle", Family::Text, "text/x-gradle", "Gradle", &["gradle"]),
    f("protobuf", Family::Text, "text/x-protobuf", "Protocol Buffers", &["proto"]),
    f("graphql", Family::Text, "application/graphql", "GraphQL", &["graphql", "gql"]),
    f("r", Family::Text, "text/x-r", "R source", &["r", "rmd"]),
    f("objc", Family::Text, "text/x-objc", "Objective-C", &["m", "mm"]),
    f("vb", Family::Text, "text/x-vb", "Visual Basic", &["vb", "vbs", "bas", "cls"]),
    f("pascal", Family::Text, "text/x-pascal", "Pascal", &["pas", "pp"]),
    f("erlang", Family::Text, "text/x-erlang", "Erlang", &["erl", "hrl"]),
    f("elixir", Family::Text, "text/x-elixir", "Elixir", &["ex", "exs"]),
    f("haskell", Family::Text, "text/x-haskell", "Haskell", &["hs", "lhs"]),
    f("ocaml", Family::Text, "text/x-ocaml", "OCaml", &["ml", "mli"]),
    f("clojure", Family::Text, "text/x-clojure", "Clojure", &["clj", "cljs", "cljc", "edn"]),
    f("scala", Family::Text, "text/x-scala", "Scala", &["scala", "sc"]),
    f("terraform", Family::Text, "text/x-hcl", "Terraform / HCL", &["tf", "tfvars", "hcl"]),
    f("nix", Family::Text, "text/x-nix", "Nix", &["nix"]),
    f("zig", Family::Text, "text/x-zig", "Zig", &["zig"]),
    f("dart", Family::Text, "text/x-dart", "Dart", &["dart"]),
    f("dlang", Family::Text, "text/x-d", "D", &["d"]),
    f("awk", Family::Text, "text/x-awk", "AWK", &["awk"]),
    f("tcl", Family::Text, "text/x-tcl", "Tcl", &["tcl"]),
    f("cobol", Family::Text, "text/x-cobol", "COBOL", &["cob", "cbl", "cpy"]),
    f("ada", Family::Text, "text/x-ada", "Ada", &["adb", "ads"]),
    f("vala", Family::Text, "text/x-vala", "Vala", &["vala", "vapi"]),
    f("prolog", Family::Text, "text/x-prolog", "Prolog", &["prolog", "pro"]),
    f("glsl", Family::Text, "text/x-glsl", "GLSL shader", &["glsl", "vert", "frag", "comp", "geom"]),
    f("wgsl", Family::Text, "text/x-wgsl", "WGSL shader", &["wgsl"]),
    f("hlsl", Family::Text, "text/x-hlsl", "HLSL shader", &["hlsl", "fx", "fxh"]),
    f("solidity", Family::Text, "text/x-solidity", "Solidity", &["sol"]),
    f("nim", Family::Text, "text/x-nim", "Nim", &["nim"]),
    f("crystal", Family::Text, "text/x-crystal", "Crystal", &["cr"]),
    f("haxe", Family::Text, "text/x-haxe", "Haxe", &["hx"]),
    f("processing", Family::Text, "text/x-processing", "Processing", &["pde"]),
    f("qml", Family::Text, "text/x-qml", "QML", &["qml"]),
    f("wat", Family::Text, "text/x-wat", "WebAssembly text", &["wat"]),
    f("http", Family::Text, "message/http", "HTTP message", &["http", "rest"]),
    f("todo", Family::Text, "text/plain", "To-do list", &["todo"]),
    // ---- data: structured documents shown as a tree ----
    f("json", Family::Data, "application/json", "JSON", &["json", "gltf", "webmanifest"]),
    f("jsonl", Family::Data, "application/x-ndjson", "JSON lines", &["jsonl", "ndjson"]),
    f("geojson", Family::Data, "application/geo+json", "GeoJSON", &["geojson"]),
    f(
        "xml",
        Family::Data,
        "application/xml",
        "XML",
        &["xml", "xsd", "xsl", "xslt", "rss", "atom", "plist", "kml", "gpx", "fb2", "xspf"],
    ),
    f("toml", Family::Data, "application/toml", "TOML", &["toml"]),
    f("yaml", Family::Data, "application/yaml", "YAML", &["yaml", "yml"]),
    f("ini", Family::Data, "text/plain", "INI / config", &["ini", "cfg", "conf", "cnf", "properties", "reg", "pls"]),
    f("env", Family::Data, "text/x-env", "Environment file", &["env"]),
    f("ipynb", Family::Data, "application/x-ipynb+json", "Jupyter notebook", &["ipynb"]),
    f("hjson", Family::Data, "application/hjson", "HJSON", &["hjson"]),
    f("json5", Family::Data, "application/json5", "JSON5", &["json5"]),
    // ---- tables ----
    f("csv", Family::Table, "text/csv", "CSV table", &["csv"]),
    f("tsv", Family::Table, "text/tab-separated-values", "TSV table", &["tsv", "tab"]),
    f("psv", Family::Table, "text/plain", "Pipe-separated table", &["psv", "ssv"]),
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
    f("heic", Family::Img, "image/heic", "HEIC image", &["heic", "heif"]),
    f("jxl", Family::Img, "image/jxl", "JPEG XL image", &["jxl"]),
    f("psd", Family::Img, "image/vnd.adobe.photoshop", "Photoshop document", &["psd"]),
    f("xcf", Family::Img, "image/x-xcf", "GIMP image", &["xcf"]),
    f("dds", Family::Img, "image/vnd-ms.dds", "DirectDraw surface", &["dds"]),
    f("tga", Family::Img, "image/x-tga", "Targa image", &["tga", "targa"]),
    f("qoi", Family::Img, "image/qoi", "QOI image", &["qoi"]),
    f("pnm", Family::Img, "image/x-portable-anymap", "Netpbm image", &["pnm", "pbm", "pgm", "ppm"]),
    f("exr", Family::Img, "image/x-exr", "OpenEXR image", &["exr"]),
    f("hdr", Family::Img, "image/vnd.radiance", "Radiance HDR", &["hdr"]),
    // ---- CAD drawings and 3D models ----
    f("dxf", Family::Cad, "image/vnd.dxf", "DXF drawing", &["dxf"]),
    f("dwg", Family::Cad, "image/vnd.dwg", "DWG drawing", &["dwg"]),
    f("stl", Family::Cad, "model/stl", "STL model", &["stl"]),
    f("obj", Family::Cad, "model/obj", "Wavefront model", &["obj"]),
    f("3ds", Family::Cad, "application/x-3ds", "3D Studio model", &["3ds"]),
    f("ply", Family::Cad, "model/ply", "PLY model", &["ply"]),
    // ---- sound and video ----
    f("mp3", Family::Media, "audio/mpeg", "MP3 audio", &["mp3"]),
    f("wav", Family::Media, "audio/wav", "WAV audio", &["wav", "wave"]),
    f("ogg", Family::Media, "audio/ogg", "Ogg audio", &["ogg", "oga"]),
    f("opus", Family::Media, "audio/opus", "Opus audio", &["opus"]),
    f("flac", Family::Media, "audio/flac", "FLAC audio", &["flac"]),
    f("m4a", Family::Media, "audio/mp4", "M4A audio", &["m4a"]),
    f("aac", Family::Media, "audio/aac", "AAC audio", &["aac"]),
    f("mp4", Family::Media, "video/mp4", "MP4 video", &["mp4", "m4v"]),
    f("webm", Family::Media, "video/webm", "WebM video", &["webm"]),
    f("matroska", Family::Media, "video/x-matroska", "Matroska video", &["mkv", "mka"]),
    f("mov", Family::Media, "video/quicktime", "QuickTime movie", &["mov", "qt"]),
    f("avi", Family::Media, "video/x-msvideo", "AVI video", &["avi"]),
    f("wmv", Family::Media, "video/x-ms-wmv", "Windows Media video", &["wmv", "wma", "asf"]),
    f("flv", Family::Media, "video/x-flv", "Flash video", &["flv"]),
    f("3gp", Family::Media, "video/3gpp", "3GPP video", &["3gp", "3g2"]),
    f("mpeg", Family::Media, "video/mpeg", "MPEG video", &["mpeg", "mpg", "mpe"]),
    f("aiff", Family::Media, "audio/aiff", "AIFF audio", &["aiff", "aif", "aifc"]),
    f("midi", Family::Media, "audio/midi", "MIDI", &["mid", "midi"]),
    f("amr", Family::Media, "audio/amr", "AMR audio", &["amr"]),
    f("m2ts", Family::Media, "video/mp2t", "MPEG transport stream", &["m2ts"]),
    // ---- archives ----
    f("zip", Family::Archive, "application/zip", "ZIP archive", &["zip", "zipx", "cbz"]),
    f("tar", Family::Archive, "application/x-tar", "TAR archive", &["tar"]),
    f("gzip", Family::Archive, "application/gzip", "gzip archive", &["gz", "tgz", "unitypackage"]),
    f("bzip2", Family::Archive, "application/x-bzip2", "bzip2 archive", &["bz2", "tbz2"]),
    f("xz", Family::Archive, "application/x-xz", "XZ archive", &["xz", "txz", "lzma"]),
    f("zstd", Family::Archive, "application/zstd", "Zstandard archive", &["zst", "tzst"]),
    f("sevenz", Family::Archive, "application/x-7z-compressed", "7-Zip archive", &["7z", "cb7"]),
    f("rar", Family::Archive, "application/vnd.rar", "RAR archive", &["rar", "cbr"]),
    f("cab", Family::Archive, "application/vnd.ms-cab-compressed", "Cabinet archive", &["cab"]),
    f("deb", Family::Archive, "application/vnd.debian.binary-package", "Debian package", &["deb", "udeb"]),
    f("rpm", Family::Archive, "application/x-rpm", "RPM package", &["rpm"]),
    f("iso", Family::Archive, "application/x-iso9660-image", "Disc image", &["iso"]),
    f("jar", Family::Archive, "application/java-archive", "Java archive", &["jar", "war", "ear"]),
    f("apk", Family::Archive, "application/vnd.android.package-archive", "Android package", &["apk", "aab", "aar"]),
    f("crx", Family::Archive, "application/x-chrome-extension", "Chrome extension", &["crx", "xpi"]),
    f("lz4", Family::Archive, "application/x-lz4", "LZ4 archive", &["lz4"]),
    f("cpio", Family::Archive, "application/x-cpio", "cpio archive", &["cpio"]),
    f("ar", Family::Archive, "application/x-archive", "ar archive", &["a", "lib"]),
    f("brotli", Family::Archive, "application/x-brotli", "Brotli stream", &["br"]),
    f("compress", Family::Archive, "application/x-compress", "compress archive", &["z"]),
    f("whl", Family::Archive, "application/zip", "Python wheel", &["whl"]),
    f("nupkg", Family::Archive, "application/zip", "NuGet package", &["nupkg"]),
    f("vsix", Family::Archive, "application/zip", "VS Code extension", &["vsix"]),
    f("ipa", Family::Archive, "application/zip", "iOS app", &["ipa"]),
    f("xps", Family::Archive, "application/vnd.ms-xpsdocument", "XPS document", &["xps", "oxps"]),
    f("3mf", Family::Archive, "model/3mf", "3MF model", &["3mf"]),
    f("dwf", Family::Archive, "model/vnd.dwf", "DWF drawing", &["dwf"]),
    // ---- office documents ----
    f(
        "docx",
        Family::Office,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "Word document",
        &["docx", "docm"],
    ),
    f(
        "xlsx",
        Family::Office,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "Excel workbook",
        &["xlsx", "xlsm"],
    ),
    f(
        "pptx",
        Family::Office,
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "PowerPoint deck",
        &["pptx", "pptm"],
    ),
    f("doc", Family::Office, "application/msword", "Word 97 document", &["doc"]),
    f("xls", Family::Office, "application/vnd.ms-excel", "Excel 97 workbook", &["xls", "xlt"]),
    f("ppt", Family::Office, "application/vnd.ms-powerpoint", "PowerPoint 97 deck", &["ppt"]),
    f("odt", Family::Office, "application/vnd.oasis.opendocument.text", "OpenDocument text", &["odt", "ott"]),
    f("ods", Family::Office, "application/vnd.oasis.opendocument.spreadsheet", "OpenDocument sheet", &["ods", "ots"]),
    f("odp", Family::Office, "application/vnd.oasis.opendocument.presentation", "OpenDocument deck", &["odp", "otp"]),
    f("epub", Family::Office, "application/epub+zip", "EPUB book", &["epub"]),
    f("pages", Family::Office, "application/vnd.apple.pages", "Pages document", &["pages"]),
    f("numbers", Family::Office, "application/vnd.apple.numbers", "Numbers sheet", &["numbers"]),
    f("keynote", Family::Office, "application/vnd.apple.keynote", "Keynote deck", &["key"]),
    // ---- fonts ----
    f("ttf", Family::Font, "font/ttf", "TrueType font", &["ttf"]),
    f("otf", Family::Font, "font/otf", "OpenType font", &["otf"]),
    f("woff", Family::Font, "font/woff", "WOFF font", &["woff"]),
    f("woff2", Family::Font, "font/woff2", "WOFF2 font", &["woff2"]),
    f("ttc", Family::Font, "font/collection", "TrueType collection", &["ttc", "otc"]),
    f("pfb", Family::Font, "application/x-font-type1", "PostScript font", &["pfb", "pfa", "pfm"]),
    // ---- certificates and keys ----
    f("pem", Family::Cert, "application/x-pem-file", "PEM file", &["pem"]),
    f("crt", Family::Cert, "application/x-x509-ca-cert", "X.509 certificate", &["crt", "cer"]),
    f("der", Family::Cert, "application/x-x509-ca-cert", "DER certificate", &["der"]),
    f("p12", Family::Cert, "application/x-pkcs12", "PKCS#12 bundle", &["p12", "pfx"]),
    f("key", Family::Cert, "application/x-pem-file", "Private key", &[]),
    f("csr", Family::Cert, "application/pkcs10", "Certificate request", &["csr"]),
    f("crl", Family::Cert, "application/pkix-crl", "Revocation list", &["crl"]),
    // ---- databases ----
    f(
        "sqlite",
        Family::Sqlite,
        "application/vnd.sqlite3",
        "SQLite database",
        &["sqlite", "sqlite3", "db", "db3", "s3db", "sl3"],
    ),
    // ---- subtitles ----
    f("srt", Family::Sub, "application/x-subrip", "SubRip subtitles", &["srt"]),
    f("vtt", Family::Sub, "text/vtt", "WebVTT subtitles", &["vtt"]),
    f("ass", Family::Sub, "text/x-ssa", "ASS subtitles", &["ass", "ssa"]),
    f("lrc", Family::Sub, "text/x-lrc", "LRC lyrics", &["lrc"]),
    f("microdvd", Family::Sub, "text/x-microdvd", "MicroDVD subtitles", &["sub"]),
    // ---- executables, objects and other binary containers ----
    f("elf", Family::Bin, "application/x-elf", "ELF binary", &["elf", "so", "o", "ko", "dylib"]),
    f(
        "exe",
        Family::Bin,
        "application/vnd.microsoft.portable-executable",
        "Windows executable",
        &["exe", "dll", "sys", "scr", "ocx", "cpl", "drv", "efi", "com"],
    ),
    f("macho", Family::Bin, "application/x-mach-binary", "Mach-O binary", &["macho"]),
    f("class", Family::Bin, "application/java-vm", "Java class", &["class"]),
    f("pyc", Family::Bin, "application/x-python-code", "Python bytecode", &["pyc", "pyo"]),
    f("luac", Family::Bin, "application/x-lua-bytecode", "Lua bytecode", &["luac"]),
    f("dex", Family::Bin, "application/x-dex", "Dalvik executable", &["dex"]),
    f("msi", Family::Bin, "application/x-msi", "Windows installer", &["msi"]),
    f("dmg", Family::Bin, "application/x-apple-diskimage", "macOS disk image", &["dmg"]),
    f("pkg", Family::Bin, "application/x-newton-compatible-pkg", "macOS package", &["pkg", "mpkg"]),
    f("appimage", Family::Bin, "application/x-executable", "AppImage", &["appimage"]),
    f(
        "rom",
        Family::Bin,
        "application/octet-stream",
        "ROM image",
        &["nes", "gba", "gbc", "gb", "sfc", "smc", "n64", "z64", "nds"],
    ),
    f(
        "bin",
        Family::Bin,
        "application/octet-stream",
        "Binary data",
        &["bin", "dat", "img", "raw", "dump", "mem", "hex"],
    ),
    f("blend", Family::Bin, "application/x-blender", "Blender scene", &["blend"]),
    f("fbx", Family::Bin, "application/x-fbx", "FBX model", &["fbx"]),
    f("glb", Family::Bin, "model/gltf-binary", "glTF binary model", &["glb"]),
    f("skp", Family::Bin, "application/x-sketchup", "SketchUp model", &["skp"]),
    f("3dm", Family::Bin, "model/vnd.3dm", "Rhino model", &["3dm"]),
    f("max", Family::Bin, "application/x-3ds-max", "3ds Max scene", &["max"]),
    f("djvu", Family::Bin, "image/vnd.djvu", "DjVu document", &["djvu", "djv"]),
    f("chm", Family::Bin, "application/vnd.ms-htmlhelp", "CHM help", &["chm"]),
    f("mobi", Family::Bin, "application/x-mobipocket-ebook", "Mobipocket ebook", &["mobi", "azw", "azw3", "prc"]),
    f("lit", Family::Bin, "application/x-ms-reader", "Microsoft Reader book", &["lit"]),
    f("parquet", Family::Bin, "application/vnd.apache.parquet", "Parquet table", &["parquet"]),
    f("avro", Family::Bin, "application/avro", "Avro data", &["avro"]),
    f("orc", Family::Bin, "application/vnd.apache.orc", "ORC table", &["orc"]),
    f("pcap", Family::Bin, "application/vnd.tcpdump.pcap", "Packet capture", &["pcap", "pcapng", "cap"]),
    f("dcm", Family::Bin, "application/dicom", "DICOM image", &["dcm"]),
    f("wim", Family::Bin, "application/x-ms-wim", "Windows image", &["wim", "swm", "esd"]),
    f("vhd", Family::Bin, "application/x-vhd", "Virtual disk", &["vhd", "vhdx", "vmdk", "vdi", "qcow", "qcow2"]),
    f("xlsb", Family::Bin, "application/vnd.ms-excel.sheet.binary.macroEnabled.12", "Excel binary workbook", &["xlsb"]),
    f("snap", Family::Bin, "application/x-snap", "Snap package", &["snap"]),
    f("mdb", Family::Bin, "application/x-msaccess", "Access database", &["mdb", "accdb"]),
    f("vsd", Family::Bin, "application/vnd.visio", "Visio drawing", &["vsd", "vsdx", "vssx"]),
    f("pub", Family::Bin, "application/x-mspublisher", "Publisher document", &["pub"]),
    f("one", Family::Bin, "application/onenote", "OneNote notebook", &["one", "onetoc2"]),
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
    FORMATS.iter().find(|f| f.exts.contains(&ext.as_str()))
}

/// The format with that canonical id.
pub fn by_id(id: &str) -> Option<&'static Format> {
    FORMATS.iter().find(|f| f.id == id)
}

/// How many formats the readers know (the view shows it).
pub fn count() -> usize {
    FORMATS.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hundred_formats_and_every_extension_is_unique() {
        assert!(count() >= 100, "the registry holds {} formats", count());
        let mut seen = std::collections::HashMap::new();
        for f in FORMATS {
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
        for f in FORMATS {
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

    /// Every format has a name, a MIME and a family; every extension finds
    /// it; and every family has its util.
    #[test]
    fn every_format_is_whole() {
        for f in FORMATS {
            assert!(f.mime.contains('/'), "{} has no MIME: {}", f.id, f.mime);
            assert!(!f.label().is_empty(), "{} has no label", f.id);
            assert_eq!(by_id(f.id).unwrap().id, f.id);
            assert!(f.family.bin().starts_with("view-read-"));
            for e in f.exts {
                assert_eq!(by_ext(e).unwrap().id, f.id, "extension .{e} does not find {}", f.id);
            }
            assert!(!f.exts.is_empty() || f.id == "key", "{} has no extension and is no content-only key", f.id);
        }
    }
}
