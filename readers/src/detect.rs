//! What a file really is: its magic bytes first, its extension second,
//! its content last. A file whose name lies is still read as what it is,
//! and the view is told which name lied.

use crate::registry::{self, Family, Format};
use std::path::Path;
pub use vju_doc::source::is_text;

/// How sure detection is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sure {
    /// Magic bytes named it.
    Certain,
    /// Content and name agree, or content decides a text format.
    Likely,
    /// Only the extension names it.
    Guess,
}

impl Sure {
    pub fn as_str(self) -> &'static str {
        match self {
            Sure::Certain => "certain",
            Sure::Likely => "likely",
            Sure::Guess => "guess",
        }
    }
}

/// What a detector found.
#[derive(Clone, Debug)]
pub struct Guess {
    pub format: &'static Format,
    pub mime: &'static str,
    pub sure: Sure,
    /// One line for the person: `PNG signature`, `looks like JSON`.
    pub why: String,
    /// The name's extension, if the file has one, and whether it agrees.
    pub ext: Option<String>,
    /// The format the name names — by its whole name (`Makefile`,
    /// `go.mod`) before its extension.
    pub named: Option<&'static Format>,
}

impl Guess {
    /// The file's name is not what the content is: said, never fatal.
    pub fn mismatch(&self) -> Option<String> {
        let ext = self.ext.as_deref()?;
        let named = self.named?;
        if named.id == self.format.id {
            return None;
        }
        // Names that promise nothing, or are shared by two formats: `.bin`
        // is any bytes; `.key` is a Keynote deck's and a PEM key's.
        if named.id == "bin"
            || named.id == "keynote" && self.format.family == Family::Cert
            || self.format.shares.contains(&ext)
        {
            return None;
        }
        // A family that reads several extensions (`tif` for `tiff`) is no lie.
        if named.family == self.format.family && self.sure != Sure::Certain {
            return None;
        }
        Some(format!(".{ext} names {}, the content is {}", named.label(), self.format.label()))
    }
}

/// A pack's hit as the core's own: the id's format, its MIME, why.
fn known((id, why): crate::sig::Hit) -> Option<(&'static str, &'static str, &'static str)> {
    registry::by_id(id).map(|f| (f.id, f.mime, why))
}

/// By signature: the core's own, then a pack's closer look at what the
/// core named, or a pack's signature when the core knew none.
fn magic(m: &[u8]) -> Option<(&'static str, &'static str, &'static str)> {
    match core_magic(m) {
        Some(core) => crate::sig::refine(core.0, m).and_then(known).or(Some(core)),
        // A pack's signature may be a container too: a Git object is a
        // zlib stream, and another pack knows it.
        None => {
            crate::sig::magic(m).and_then(|hit| crate::sig::refine(hit.0, m).and_then(known).or_else(|| known(hit)))
        }
    }
}

fn core_magic(m: &[u8]) -> Option<(&'static str, &'static str, &'static str)> {
    // (format id, mime, why)
    const SIGS: &[(&[u8], &str, &str, &str)] = &[
        (b"\x89PNG\r\n\x1a\n", "png", "image/png", "PNG signature"),
        (b"\xff\xd8\xff", "jpeg", "image/jpeg", "JPEG start-of-image"),
        (b"GIF87a", "gif", "image/gif", "GIF87a header"),
        (b"GIF89a", "gif", "image/gif", "GIF89a header"),
        (b"BM", "bmp", "image/bmp", "bitmap header"),
        (b"II*\x00", "tiff", "image/tiff", "TIFF little-endian header"),
        (b"MM\x00*", "tiff", "image/tiff", "TIFF big-endian header"),
        (b"\x00\x00\x01\x00", "ico", "image/x-icon", "icon header"),
        (b"\x00\x00\x02\x00", "ico", "image/x-icon", "cursor header"),
        (b"8BPS", "psd", "image/vnd.adobe.photoshop", "Photoshop header"),
        (b"gimp xcf ", "xcf", "image/x-xcf", "GIMP header"),
        (b"DDS ", "dds", "image/vnd-ms.dds", "DDS header"),
        (b"qoif", "qoi", "image/qoi", "QOI header"),
        (b"\x76\x2f\x31\x01", "exr", "image/x-exr", "OpenEXR header"),
        (b"#?RADIANCE", "hdr", "image/vnd.radiance", "Radiance header"),
        (b"%PDF-", "pdf", "application/pdf", "PDF header"),
        (b"PK\x03\x04", "zip", "application/zip", "ZIP header"),
        (b"PK\x05\x06", "zip", "application/zip", "empty ZIP header"),
        (b"PK\x07\x08", "zip", "application/zip", "ZIP stream header"),
        (b"\x1f\x8b", "gzip", "application/gzip", "gzip header"),
        (b"BZh", "bzip2", "application/x-bzip2", "bzip2 header"),
        (b"\xfd7zXZ\x00", "xz", "application/x-xz", "XZ header"),
        (b"\x28\xb5\x2f\xfd", "zstd", "application/zstd", "Zstandard header"),
        (b"7z\xbc\xaf\x27\x1c", "sevenz", "application/x-7z-compressed", "7-Zip header"),
        (b"Rar!\x1a\x07", "rar", "application/vnd.rar", "RAR header"),
        (b"MSCF", "cab", "application/vnd.ms-cab-compressed", "Cabinet header"),
        (b"\x04\x22\x4d\x18", "lz4", "application/x-lz4", "LZ4 header"),
        (b"!<arch>\n", "ar", "application/x-archive", "ar header"),
        (b"070701", "cpio", "application/x-cpio", "cpio newc header"),
        (b"070702", "cpio", "application/x-cpio", "cpio newc header"),
        (b"070707", "cpio", "application/x-cpio", "cpio odc header"),
        (b"\xed\xab\xee\xdb", "rpm", "application/x-rpm", "RPM header"),
        (b"hsqs", "snap", "application/x-snap", "Squashfs header"),
        (b"sqs ", "snap", "application/x-snap", "Squashfs header"),
        (b"\x00asm", "wasm", "application/wasm", "WebAssembly header"),
        (b"AC10", "dwg", "image/vnd.dwg", "DWG version header"),
        (b"\xff\x0a", "jxl", "image/jxl", "JPEG XL codestream"),
        (b"\x00\x00\x00\x0cJXL \r\n\x87\n", "jxl", "image/jxl", "JPEG XL container"),
        (
            b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1",
            "doc",
            "application/msword",
            "OLE2 container (Word, Excel or PowerPoint)",
        ),
        (b"\x7fELF", "elf", "application/x-elf", "ELF header"),
        (b"MZ", "exe", "application/vnd.microsoft.portable-executable", "DOS/PE header"),
        (b"\xca\xfe\xba\xbe", "class", "application/java-vm", "Java class header"),
        (b"dex\n", "dex", "application/x-dex", "Dalvik header"),
        (b"SQLite format 3\x00", "sqlite", "application/vnd.sqlite3", "SQLite header"),
        (b"d8:announce", "torrent", "application/x-bittorrent", "BitTorrent header"),
        (b"\x00\x01\x00\x00\x00", "ttf", "font/ttf", "TrueType header"),
        (b"\x00\x01\x00\x00Standard DB", "mdb", "application/x-msaccess", "Access database header"),
        (b"OTTO", "otf", "font/otf", "OpenType header"),
        (b"ttcf", "ttc", "font/collection", "TrueType collection header"),
        (b"wOFF", "woff", "font/woff", "WOFF header"),
        (b"wOF2", "woff2", "font/woff2", "WOFF2 header"),
        (b"\x80\x01", "pfb", "application/x-font-type1", "PostScript font header"),
        (b"\x1aE\xdf\xa3", "matroska", "video/x-matroska", "Matroska header"),
        (b"fLaC", "flac", "audio/flac", "FLAC header"),
        (b"ID3", "mp3", "audio/mpeg", "ID3 header"),
        (b"OggS", "ogg", "audio/ogg", "Ogg header"),
        (b"RIFF", "wav", "audio/wav", "RIFF container"),
        (b"\x30\x26\xb2\x75", "wmv", "video/x-ms-wmv", "ASF header"),
        (b"FLV\x01", "flv", "video/x-flv", "FLV header"),
        (b"FORM", "aiff", "audio/aiff", "AIFF header"),
        (b"MThd", "midi", "audio/midi", "MIDI header"),
        (b"#!AMR", "amr", "audio/amr", "AMR header"),
        (b"NES\x1a", "rom", "application/x-nes-rom", "NES header"),
        (b"\x00\x00\x01\xba", "mpeg", "video/mpeg", "MPEG program stream"),
        (b"\x00\x00\x01\xb3", "mpeg", "video/mpeg", "MPEG video stream"),
        (b"\xd4\xc3\xb2\xa1", "pcap", "application/vnd.tcpdump.pcap", "pcap header"),
        (b"\xa1\xb2\xc3\xd4", "pcap", "application/vnd.tcpdump.pcap", "pcap header"),
        (b"\x4d\x3c\xb2\xa1", "pcap", "application/vnd.tcpdump.pcap", "pcap header (nanoseconds)"),
        (b"\xa1\xb2\x3c\x4d", "pcap", "application/vnd.tcpdump.pcap", "pcap header (nanoseconds)"),
        (b"\x0a\x0d\x0d\x0a", "pcap", "application/vnd.tcpdump.pcap", "pcapng section header"),
        (b"PAR1", "parquet", "application/vnd.apache.parquet", "Parquet header"),
        (b"BLENDER", "blend", "application/x-blender", "Blender header"),
        (b"AT&TFORM", "djvu", "image/vnd.djvu", "DjVu header"),
        (b"Kaydara FBX Binary", "fbx", "application/x-fbx", "FBX header"),
        (b"glTF", "glb", "model/gltf-binary", "glTF binary header"),
        (b"\x1bLua", "luac", "application/x-lua-bytecode", "Lua bytecode header"),
        (b"Obj\x01", "avro", "application/avro", "Avro header"),
        (b"ITSF", "chm", "application/vnd.ms-htmlhelp", "CHM header"),
        (b"ITOLITLS", "lit", "application/x-ms-reader", "Microsoft Reader header"),
        (b"QFI\xfb", "vhd", "application/x-qemu-disk", "QCOW header"),
        (b"KDMV", "vhd", "application/x-vmdk", "VMDK header"),
        (b"vhdxfile", "vhd", "application/x-vhdx", "VHDX header"),
        (b"conectix", "vhd", "application/x-vhd", "VHD header"),
        (b"MSWIM\x00\x00\x00", "wim", "application/x-ms-wim", "WIM header"),
        (b"xar!", "pkg", "application/x-xar", "xar header"),
        (b"\xfe\xed\xfa\xce", "macho", "application/x-mach-binary", "Mach-O header"),
        (b"\xfe\xed\xfa\xcf", "macho", "application/x-mach-binary", "Mach-O 64-bit header"),
        (b"\xce\xfa\xed\xfe", "macho", "application/x-mach-binary", "Mach-O header"),
        (b"\xcf\xfa\xed\xfe", "macho", "application/x-mach-binary", "Mach-O 64-bit header"),
        (b"\x1f\x9d", "compress", "application/x-compress", "compress header"),
        (b"\x60\xea", "arj", "application/x-arj", "ARJ header"),
        (b"Cr24", "crx", "application/x-chrome-extension", "Chrome extension header"),
        (b"ply\n", "ply", "model/ply", "PLY header"),
        (b"ply\r\n", "ply", "model/ply", "PLY header"),
        (b"icns", "icns", "image/icns", "Apple icon header"),
        (b"3D Geometry File Format", "3dm", "model/vnd.3dm", "Rhino header"),
        (
            b"\xff\xfe\xff\x0eS\x00k\x00e\x00t\x00c\x00h\x00U\x00p\x00",
            "skp",
            "application/x-sketchup",
            "SketchUp header",
        ),
        (b"FWS", "swf", "application/x-shockwave-flash", "Flash header"),
        (b"CWS", "swf", "application/x-shockwave-flash", "compressed Flash header"),
        (b"ZWS", "swf", "application/x-shockwave-flash", "compressed Flash header"),
        (b"\x4c\x00\x00\x00\x01\x14\x02\x00", "lnk", "application/x-ms-shortcut", "Windows shortcut header"),
        (b"\x03\xd9\xa2\x9a\x67\xfb\x4b\xb5", "kdbx", "application/x-keepass2", "KeePass header"),
        (b"\xfe\xed\xfe\xed", "jks", "application/x-java-keystore", "Java keystore header"),
        (b"GGUF", "gguf", "application/x-gguf", "GGUF header"),
        (b"\x93NUMPY", "npy", "application/x-npy", "NumPy header"),
        (b"\x89HDF\r\n\x1a\n", "hdf5", "application/x-hdf5", "HDF5 header"),
        (b"CDF\x01", "hdf5", "application/x-netcdf", "NetCDF header"),
        (b"\x00\x00\x27\x0a", "shp", "application/x-esri-shape", "Shapefile header"),
        (b".RMF", "realmedia", "application/vnd.rn-realmedia", "RealMedia header"),
        (b"\x06\x0e\x2b\x34\x02\x05\x01\x01", "mxf", "application/mxf", "MXF header"),
        (b"\x0b\x77", "ac3", "audio/ac3", "AC-3 sync word"),
        (b"wvpk", "wavpack", "audio/x-wavpack", "WavPack header"),
        (b"MAC ", "ape", "audio/x-ape", "Monkey's Audio header"),
        (b"MPCK", "musepack", "audio/x-musepack", "Musepack header"),
        (b"MP+", "musepack", "audio/x-musepack", "Musepack header"),
        (b"TTA1", "tta", "audio/x-tta", "True Audio header"),
        (b".snd", "au", "audio/basic", "Sun audio header"),
        (b"caff", "caf", "audio/x-caf", "Core Audio header"),
        (b"Extended Module: ", "tracker", "audio/x-mod", "FastTracker header"),
        (b"IMPM", "tracker", "audio/x-mod", "Impulse Tracker header"),
        (b"\xff\xfb", "mp3", "audio/mpeg", "MPEG audio frame"),
        (b"\xff\xf3", "mp3", "audio/mpeg", "MPEG audio frame"),
        (b"\xff\xf2", "mp3", "audio/mpeg", "MPEG audio frame"),
        (b"\xff\xf1", "aac", "audio/aac", "AAC frame (ADTS)"),
        (b"\xff\xf9", "aac", "audio/aac", "AAC frame (ADTS)"),
        (b"#!", "shell", "text/x-sh", "shebang line"),
        (b"\xef\xbb\xbf", "txt", "text/plain", "UTF-8 byte order mark"),
        (b"\xff\xfe", "txt", "text/plain", "UTF-16 little-endian byte order mark"),
        (b"\xfe\xff", "txt", "text/plain", "UTF-16 big-endian byte order mark"),
    ];
    // The longest signature first: "PK\x03\x04" before "MZ" (a zip may
    // start with anything; a false early match is worse than a late one).
    let mut best: Option<(&'static str, &'static str, &'static str)> = None;
    let mut best_len = 0usize;
    for (sig, id, mime, why) in SIGS {
        if m.len() >= sig.len() && &m[..sig.len()] == *sig && sig.len() > best_len {
            best = Some((id, mime, why));
            best_len = sig.len();
        }
    }
    // `#![allow(…)]` opens a Rust file: an attribute, no interpreter.
    if m.starts_with(b"#![") {
        best = None;
    }
    // A font's table count is never zero, and its first table has a name
    // in plain letters (a GTK icon cache opens as a font does).
    if best.map(|(id, ..)| id) == Some("ttf")
        && m.starts_with(b"\x00\x01\x00\x00")
        && (m.get(4..6) == Some(b"\0\0") || m.get(12..16).is_some_and(|t| !t.iter().all(|c| (0x20..0x7f).contains(c))))
    {
        best = None;
    }
    // `#!` names an interpreter only when it really is one; a `#` comment
    // in a text file is not a script.
    if best.map(|(id, ..)| id) == Some("shell") {
        let line = m.split(|b| *b == b'\n').next().unwrap_or_default();
        let line = String::from_utf8_lossy(line);
        let id = if line.contains("python") {
            "python"
        } else if line.contains("node") {
            "javascript"
        } else if line.contains("perl") {
            "perl"
        } else if line.contains("ruby") {
            "ruby"
        } else if line.contains("lua") {
            "lua"
        } else if line.contains(" pwsh") || line.contains("powershell") {
            "powershell"
        } else if line.contains("bash") || line.contains("zsh") || line.contains("sh") {
            "shell"
        } else {
            return None;
        };
        best = Some((id, "text/x-sh", "interpreter line"));
    }
    // Two bytes are a thin signature: a sound frame's next bytes must be
    // a bitrate and a sample rate that exist.
    if matches!(best.map(|(id, ..)| id), Some("mp3" | "aac")) && best_len == 2 {
        let real = match (best.map(|(id, ..)| id), m.get(2)) {
            (Some("mp3"), Some(b)) => b >> 4 != 15 && b >> 4 != 0 && (b >> 2) & 3 != 3,
            (Some("aac"), Some(b)) => (b >> 2) & 15 < 13,
            _ => false,
        };
        if !real {
            best = None;
        }
    }
    // `FORM` opens every IFF file; only an AIFF is sound.
    if best.map(|(id, ..)| id) == Some("aiff") && !matches!(m.get(8..12), Some(b"AIFF" | b"AIFC")) {
        best = None;
    }
    // A pcapng's first block says its own length twice and carries the
    // byte-order magic; four bytes of line endings alone are no capture.
    if best.map(|(.., why)| why) == Some("pcapng section header")
        && !matches!(m.get(8..12), Some(b"\x4d\x3c\x2b\x1a" | b"\x1a\x2b\x3c\x4d"))
    {
        best = None;
    }
    // A 3D Studio scene: its main chunk, then its version or its editor.
    if m.starts_with(b"MM") && matches!(m.get(6..8), Some(b"\x02\x00" | b"\x3d\x3d")) {
        best = Some(("3ds", "application/x-3ds", "3D Studio header"));
    }
    // A TGA's header starts as an ICO's: `00 00 01 00` or `02 00`, with
    // zeros where an icon keeps its count. A count is never zero.
    if best.map(|(id, ..)| id) == Some("ico") && m.len() >= 18 && m[4] == 0 && m[5] == 0 {
        best = Some(("tga", "image/x-tga", "TGA header"));
    }
    // Four bytes as plain as `00 00 01 00` open other things too: an
    // icon's first picture lies past its directory, and its reserved
    // byte is zero.
    if best.map(|(id, ..)| id) == Some("ico") && m.len() >= 22 {
        let count = usize::from(u16::from_le_bytes([m[4], m[5]]));
        let at = u32::from_le_bytes([m[18], m[19], m[20], m[21]]) as usize;
        if count > 1024 || at < 6 + 16 * count || m[9] != 0 && m[9] != 255 {
            best = None;
        }
    }
    // A private key as DER (PKCS #8): a sequence of version 0 and an
    // algorithm's sequence. It must never open as bytes or as text.
    if best.is_none() && m.first() == Some(&0x30) {
        let body = match m.get(1) {
            Some(0x81) => 3,
            Some(0x82) => 4,
            _ => 2,
        };
        if matches!(m.get(body..body + 4), Some(b"\x02\x01\x00\x30" | b"\x02\x01\x01\x30")) {
            best = Some(("key", "application/pkcs8", "a DER private key (PKCS #8)"));
        }
    }
    // A shapefile's spatial index opens as the shapefile does, then says
    // -400 where that has zeros.
    if best.map(|(id, ..)| id) == Some("shp") && m.get(4..8) == Some(b"\xff\xff\xfe\x70") {
        best = None;
    }
    // An AppImage is an ELF whose header carries its own magic at 8.
    if best.map(|(id, ..)| id) == Some("elf") && m.len() >= 11 && &m[8..10] == b"AI" && matches!(m[10], 1 | 2) {
        best = Some(("appimage", "application/x-appimage", "AppImage header"));
    }
    // A Debian package is an ar archive whose first member is
    // `debian-binary`: the member's name says which.
    if best.map(|(id, ..)| id) == Some("ar") && m.windows(13).any(|w| w == b"debian-binary") {
        best = Some(("deb", "application/vnd.debian.binary-package", "Debian package"));
    }
    // Ogg carries Vorbis, Opus and others; `OpusHead` names one.
    if best.map(|(id, ..)| id) == Some("ogg") && m.windows(8).any(|w| w == b"OpusHead") {
        best = Some(("opus", "audio/opus", "Ogg Opus header"));
    }
    // RIFF holds WAV and AVI (and WebP).
    if best.map(|(id, ..)| id) == Some("wav") && m.len() >= 12 {
        best = match &m[8..12] {
            b"AVI " => Some(("avi", "video/x-msvideo", "RIFF AVI header")),
            b"WEBP" => Some(("webp", "image/webp", "RIFF WebP header")),
            _ => best,
        };
    }
    // The EBML header names WebM in its DocType: the same container as
    // Matroska, and its own format.
    if best.map(|(id, ..)| id) == Some("matroska") && m.windows(4).any(|w| w == b"webm") {
        best = Some(("webm", "video/webm", "WebM header"));
    }
    // A ZIP's kind is in its first member.
    if best.map(|(id, ..)| id) == Some("zip") {
        best = zip_kind(m).or(best);
    }
    // An OLE2 file's kind is in its directory names, further in.
    if best.map(|(id, ..)| id) == Some("doc") {
        best = ole_kind(m).or(best);
    }
    if best.is_none() {
        // ISO BMFF: the brand at bytes 8..12 names MP4's family.
        if m.len() >= 12 && &m[4..8] == b"ftyp" {
            best = match &m[8..12] {
                b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => Some(("heic", "image/heic", "HEIC brand")),
                b"avif" | b"avis" => Some(("avif", "image/avif", "AVIF brand")),
                b"qt  " => Some(("mov", "video/quicktime", "QuickTime brand")),
                b"M4A " | b"M4B " => Some(("m4a", "audio/mp4", "M4A brand")),
                b"3gp4" | b"3gp5" | b"3gp6" | b"3gp7" | b"3ge6" | b"3ge7" | b"3gg6" => {
                    Some(("3gp", "video/3gpp", "3GPP brand"))
                }
                b"isom" | b"iso2" | b"mp41" | b"mp42" | b"avc1" | b"dash" | b"M4V " | b"M4VH" => {
                    Some(("mp4", "video/mp4", "ISO media container"))
                }
                _ => best,
            };
        }
        // A Mobipocket book is a Palm database: its type and creator at 60.
        if matches!(m.get(60..68), Some(b"BOOKMOBI" | b"TEXtREAd")) {
            best = Some(("mobi", "application/x-mobipocket-ebook", "Palm database header"));
        }
        // A tracker module keeps its kind past its sample names.
        if matches!(m.get(1080..1084), Some(b"M.K." | b"M!K!" | b"FLT4" | b"8CHN")) || m.get(44..48) == Some(b"SCRM") {
            best = Some(("tracker", "audio/x-mod", "tracker module header"));
        }
        // DICOM: 128 bytes of preamble, then `DICM`.
        if m.get(128..132) == Some(b"DICM") {
            best = Some(("dcm", "application/dicom", "DICOM header"));
        }
        // A transport stream: a sync byte every 188 bytes (after four
        // bytes of timecode each, on a Blu-ray).
        for (first, step) in [(0, 188), (4, 192)] {
            if m.len() > first + 4 * step && (0..5).all(|i| m[first + i * step] == 0x47) {
                best = Some(("m2ts", "video/mp2t", "MPEG transport stream packets"));
            }
        }
        // ISO 9660: `CD001` at the primary volume descriptor (sector 16).
        if m.len() >= 0x8006 && &m[0x8001..0x8006] == b"CD001" {
            best = Some(("iso", "application/x-iso9660-image", "ISO 9660 volume"));
        }
        // A TAR: `ustar` at byte 257 (no other header bytes).
        if m.len() >= 262 && &m[257..262] == b"ustar" {
            best = Some(("tar", "application/x-tar", "TAR header"));
        }
    }
    best
}

/// A ZIP's real kind, from its members' names — each read from a local
/// header, so `password/` is never mistaken for `word/` — and, for the
/// formats that carry one, their first member's `mimetype`.
fn zip_kind(head: &[u8]) -> Option<(&'static str, &'static str, &'static str)> {
    let mut names: Vec<std::borrow::Cow<'_, str>> = Vec::new();
    let mut mimetype: &[u8] = &[];
    let mut at = 0usize;
    // Every local header in the head, found by its signature: a member
    // written as a stream does not say its size, so no walk can skip it.
    while let Some(found) = head.get(at..).and_then(|rest| rest.windows(4).position(|w| w == b"PK\x03\x04")) {
        at += found;
        let Some(h) = head.get(at..at + 30) else { break };
        let (name_len, extra_len) =
            (u16::from_le_bytes([h[26], h[27]]) as usize, u16::from_le_bytes([h[28], h[29]]) as usize);
        let Some(name) = head.get(at + 30..at + 30 + name_len) else { break };
        if name == b"mimetype" {
            let data = at + 30 + name_len + extra_len;
            mimetype = head.get(data..(data + 80).min(head.len())).unwrap_or_default();
        }
        names.push(String::from_utf8_lossy(name));
        at += 30 + name_len;
        if names.len() >= 4096 {
            break;
        }
    }
    let any = |test: &dyn Fn(&str) -> bool| names.iter().any(|n| test(n));
    let id = if mimetype.starts_with(b"application/epub+zip") {
        "epub"
    } else if mimetype.starts_with(b"application/vnd.oasis.opendocument.text") {
        "odt"
    } else if mimetype.starts_with(b"application/vnd.oasis.opendocument.spreadsheet") {
        "ods"
    } else if mimetype.starts_with(b"application/vnd.oasis.opendocument.presentation") {
        "odp"
    } else if any(&|n| n == "xl/workbook.bin") {
        "xlsb"
    } else if any(&|n| n.starts_with("word/")) {
        "docx"
    } else if any(&|n| n.starts_with("xl/")) {
        "xlsx"
    } else if any(&|n| n.starts_with("ppt/")) {
        "pptx"
    } else if any(&|n| n.starts_with("visio/")) {
        "vsd"
    } else if any(&|n| n == "AndroidManifest.xml") {
        "apk"
    } else if any(&|n| n == "META-INF/MANIFEST.MF") {
        "jar"
    } else if any(&|n| n.starts_with("OEBPS/")) {
        "epub"
    } else if any(&|n| n.starts_with("Payload/") && n.contains(".app/")) {
        "ipa"
    } else if any(&|n| n.ends_with(".dist-info/METADATA") || n.ends_with(".dist-info/WHEEL")) {
        "whl"
    } else if any(&|n| n == "extension.vsixmanifest") {
        "vsix"
    } else if any(&|n| n.ends_with(".nuspec") && !n.contains('/')) {
        "nupkg"
    } else if any(&|n| n.starts_with("3D/") && n.ends_with(".model")) {
        "3mf"
    } else if any(&|n| n.ends_with(".fdseq")) {
        "xps"
    } else {
        let names: Vec<&str> = names.iter().map(|n| n.as_ref()).collect();
        // A container file names its root document, a package file its
        // pages: a book's when no pack knows the members better (a
        // compressed score has the one, a zipped web page the other).
        let book = || {
            (names.contains(&"META-INF/container.xml") || names.iter().any(|n| n.ends_with(".opf")))
                .then_some(("epub", "its package file says so"))
        };
        return crate::sig::zip(&names, mimetype).or_else(book).and_then(known);
    };
    let format = registry::by_id(id)?;
    Some((format.id, format.mime, "its members say so"))
}

/// An OLE2 (Compound File) kind, from the names of its entries (a
/// `WordDocument` stream, a `Workbook` one). The directory stores them as
/// UTF-16, so the bytes are read both ways.
fn ole_kind(head: &[u8]) -> Option<(&'static str, &'static str, &'static str)> {
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    let wide: String = head
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .filter_map(|u| char::from_u32(u32::from(u)))
        .collect::<String>()
        .to_ascii_lowercase();
    for (needle, id, mime, why) in [
        ("worddocument", "doc", "application/msword", "Word 97 container"),
        ("workbook", "xls", "application/vnd.ms-excel", "Excel 97 container"),
        ("powerpoint", "ppt", "application/vnd.ms-powerpoint", "PowerPoint 97 container"),
        ("encryptedpackage", "doc", "application/msword", "encrypted Office container"),
    ] {
        if text.contains(needle) || wide.contains(needle) {
            return Some((id, mime, why));
        }
    }
    None
}

/// The text formats detection can recognize by content when the name
/// says nothing (or lies). The flag says a lead is weak: a line a named
/// text format may begin with too (markdown's `---` front matter is no
/// YAML).
fn textual(head: &[u8]) -> Option<(&'static str, &'static str, &'static str, bool)> {
    let t = String::from_utf8_lossy(&head[..head.len().min(64 * 1024)]);
    let s = t.trim_start();
    match core_textual(s) {
        // A pack may know a kind of what the core named (a GPX in XML).
        Some(core) => crate::sig::refine(core.0, head)
            .and_then(known)
            .map(|(id, mime, why)| (id, mime, why, false))
            .or(Some(core)),
        None => crate::sig::text(s).and_then(|(hit, weak)| known(hit).map(|(id, mime, why)| (id, mime, why, weak))),
    }
}

fn core_textual(s: &str) -> Option<(&'static str, &'static str, &'static str, bool)> {
    let lower = s.get(..512).unwrap_or(s).to_ascii_lowercase();
    // Ordered: the more specific first.
    let pairs: &[(&str, &str, &str, bool)] = &[
        ("%pdf", "pdf", "application/pdf", false),
        ("%!ps-adobefont", "pfb", "application/x-font-type1", false),
        ("%!ps", "ps", "application/postscript", false),
        ("0\nsection", "dxf", "image/vnd.dxf", false),
        ("0\r\nsection", "dxf", "image/vnd.dxf", false),
        ("<!doctype html", "html", "text/html", false),
        ("<html", "html", "text/html", false),
        ("<?xml", "xml", "application/xml", false),
        ("<svg", "svg", "image/svg+xml", false),
        ("<!doctype svg", "svg", "image/svg+xml", false),
        ("%yaml", "yaml", "application/yaml", false),
        ("<?php", "php", "text/x-php", false),
        // Rust's inner attribute, before any interpreter's `#!`.
        ("#![", "rust", "text/x-rust", true),
        ("#!", "shell", "text/x-sh", false),
        ("{\\rtf", "rtf", "application/rtf", false),
        ("---\n", "yaml", "application/yaml", true),
        ("---\r\n", "yaml", "application/yaml", true),
        ("diff --git", "diff", "text/x-diff", false),
        ("--- ", "diff", "text/x-diff", true),
        ("+++ ", "diff", "text/x-diff", true),
        ("BEGIN:VCALENDAR", "ical", "text/calendar", false),
        ("BEGIN:VCARD", "vcard", "text/vcard", false),
        ("WEBVTT", "vtt", "text/vtt", false),
        ("#EXTM3U", "m3u", "audio/x-mpegurl", true),
        ("#EXTINF", "txt", "text/plain", true),
        ("[core]", "ini", "text/plain", true),
        ("[settings]", "ini", "text/plain", true),
        ("[playlist]", "ini", "text/plain", true),
        ("[package]", "toml", "application/toml", true),
    ];
    for (prefix, id, mime, weak) in pairs {
        if lower.starts_with(&prefix.to_ascii_lowercase()) {
            // An XML declaration says little: the tag after it says
            // whether this is a picture or a page.
            let (id, mime) = match *id {
                "xml" if lower.contains("<svg") => ("svg", "image/svg+xml"),
                "xml" if lower.contains("<html") => ("html", "text/html"),
                _ => (*id, *mime),
            };
            let format = registry::by_id(id)?;
            return Some((format.id, mime, "its first line says so", *weak));
        }
    }
    // A PGP block is no certificate and no private key of the PEM kind.
    if lower.starts_with("-----begin pgp ") {
        let format = registry::by_id("pgp")?;
        return Some((format.id, format.mime, "a PGP block", false));
    }
    // An SSH public key: its type, then its base64 (`AAAA` opens every one).
    if ["ssh-", "ecdsa-sha2-", "sk-ssh-", "sk-ecdsa-"].iter().any(|p| lower.starts_with(p))
        && s.split_whitespace().nth(1).is_some_and(|k| k.starts_with("AAAA"))
    {
        let format = registry::by_id("sshkey")?;
        return Some((format.id, format.mime, "an SSH public key", false));
    }
    // A PEM block's label is its kind: a certificate is no private key.
    if lower.starts_with("-----begin ") {
        let label = lower.lines().next().unwrap_or("");
        let (id, why) = if label.contains("certificate request") {
            ("csr", "a certificate request")
        } else if label.contains("certificate") {
            ("pem", "a PEM certificate")
        } else if label.contains("crl") {
            ("crl", "a certificate revocation list")
        } else if label.contains("pkcs7") || label.contains("cms") {
            ("p7b", "a PKCS#7 bundle")
        } else {
            ("key", "a PEM key")
        };
        let format = registry::by_id(id)?;
        return Some((format.id, format.mime, why, false));
    }
    // An ASCII STL names its triangles (`facet normal …`).
    if lower.starts_with("solid") && lower.contains("facet") {
        let format = registry::by_id("stl")?;
        return Some((format.id, "model/stl", "its outer loop says so", false));
    }
    // A JSON document: starts a `{` or `[` and parses.
    let first = s.as_bytes().first().copied()?;
    if (first == b'{' || first == b'[') && serde_json::from_str::<serde_json::Value>(s).is_ok() {
        return Some(("json", "application/json", "parses as JSON", false));
    }
    // A CSV: three or more lines with the same comma count, each with a
    // comma (one line with a comma is a sentence, two are a greeting).
    let mut lines = s.lines().filter(|l| !l.trim().is_empty()).take(6);
    if let Some(h) = lines.next() {
        let rows = lines.clone().count() >= 2;
        let commas = h.matches(',').count();
        if rows && commas > 0 && lines.clone().take(3).all(|l| l.matches(',').count() == commas) {
            // Rows with commas are a lead, not a signature: a `.r` or
            // `.swift` file has them too, and its name is the better word.
            return Some(("csv", "text/csv", "comma-separated rows", true));
        }
        // The same lead for tabs: a table exported under another name.
        let tabs = h.matches('\t').count();
        if rows && tabs > 0 && lines.take(3).all(|l| l.matches('\t').count() == tabs) {
            return Some(("tsv", "text/tab-separated-values", "tab-separated rows", true));
        }
    }
    None
}

/// Detect `path`: magic bytes, then content for text, then its name.
pub fn detect(path: &Path) -> Result<Guess, String> {
    // Before any open: a pipe would wait for a writer, a device read
    // forever. Neither is a file whose bytes say what it is.
    crate::file(path)?;
    let head = read_head(path, 1 << 20)?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
    Ok(guess_named(&head, ext.as_deref(), &name))
}

/// [`detect`] over bytes already in hand (a browser tab has the file's
/// contents, not its path), with the name's extension when there is one.
pub fn detect_bytes(head: &[u8], ext: Option<&str>) -> Guess {
    let ext = ext.map(str::to_ascii_lowercase);
    let name = ext.as_deref().map(|e| format!("x.{e}")).unwrap_or_default();
    guess_named(head, ext.as_deref(), &name)
}

/// [`detect`] over bytes in hand and the file's whole name (`Makefile`
/// has no extension to give).
pub fn detect_name(head: &[u8], name: &str) -> Guess {
    let name = name.to_ascii_lowercase();
    let ext = Path::new(&name).extension().map(|e| e.to_string_lossy().into_owned());
    guess_named(head, ext.as_deref(), &name)
}

/// The rule, for bytes and, if any, the extension the name gave.
fn guess_named(head: &[u8], ext: Option<&str>, name: &str) -> Guess {
    let ext = ext.map(str::to_string);
    // A whole name that is a format (`Makefile`, `CMakeLists.txt`) says
    // more than its extension.
    let named = registry::of_name(name).filter(|n| !refuted(n.id, ext.as_deref().unwrap_or(""), head));
    let signed = magic(head);
    let named = named.filter(|n| signed.is_some() || !unsaid(n.id, head));
    // A byte order mark says how a text is written, not what it is: what
    // follows it is told as the same text without one would be.
    if signed.is_some_and(|(id, ..)| matches!(id, "txt" | "csv" | "tsv"))
        && let Some(text) = crate::util::unmarked(head)
    {
        let g = guess_named(&text, ext.as_deref(), name);
        if g.format.id != "txt" || signed.is_some_and(|(id, ..)| id == "txt") {
            return g;
        }
    }
    // 1. Magic bytes decide: a PNG named .txt is a PNG.
    if let Some((id, mime, why)) = signed {
        // Every OLE2 file opens the same way; when its streams did not say
        // which (an old `Book` instead of `Workbook`), its name still does.
        if id == "doc"
            && why.starts_with("OLE2")
            && let Some(n) = named.filter(|n| ole_named(n))
        {
            return Guess {
                format: n,
                mime: n.mime,
                sure: Sure::Guess,
                why: "an OLE2 document, by its name".into(),
                ext,
                named,
            };
        }
        if let Some(format) = registry::by_id(id) {
            // A gzipped SVG is an SVG, not an archive: the window unzips it.
            if id == "gzip"
                && let Some(n) = named.filter(|n| n.id == "svg")
            {
                return Guess {
                    format: n,
                    mime: n.mime,
                    sure: Sure::Guess,
                    why: "a gzipped SVG, by its name".into(),
                    ext,
                    named,
                };
            }
            // A container whose content names no kind of it (a ZIP whose
            // members did not say: an Excel binary workbook, an Apple
            // package, a wheel; a Chrome extension, a ZIP behind its own
            // header): a name that names a format of that container decides.
            // A macOS disk image opens with its first packed chunk, and
            // says what it is only at its end.
            let packed = |n: &Format| n.id == "dmg" && matches!(id, "bzip2" | "xz" | "lzma");
            if let Some(n) = named.filter(|n| n.parent == id || packed(n)) {
                return Guess {
                    format: n,
                    mime: n.mime,
                    sure: Sure::Guess,
                    why: format!("{}, by its name", format.label()),
                    ext,
                    named,
                };
            }
            // A text file that starts with a BOM or a shebang, named as
            // something else, is still named by its bytes; but a `.md`
            // whose first line is `# Title` is no shell script.
            let texty = matches!(format.family, Family::Text);
            if texty && named.is_some_and(|n| n.family == Family::Text) {
                let n = named.unwrap();
                let sure = if n.id == format.id { Sure::Certain } else { Sure::Guess };
                return Guess { format: n, mime: n.mime, sure, why: why.into(), ext, named };
            }
            if format.family == Family::Data && named.is_some_and(|n| n.family == Family::Data) {
                let n = named.unwrap();
                return Guess { format: n, mime: n.mime, sure: Sure::Guess, why: why.into(), ext, named };
            }
            return Guess { format, mime, sure: Sure::Certain, why: why.into(), ext, named };
        }
    }
    // 2. The content, for a text file.
    if is_text(head) {
        if let Some((id, mime, why, weak)) = textual(head) {
            // A named text format outranks a weak lead (markdown's `---` is
            // no YAML), not a real signature (`<svg>`, a JSON body).
            if weak
                && let Some(n) =
                    named.filter(|n| matches!(n.family, Family::Text | Family::Data | Family::Table) && n.id != "txt")
            {
                return Guess { format: n, mime: n.mime, sure: Sure::Guess, why: "its name".into(), ext, named };
            }
            // A certificate body named `.crt` is a CRT; its label already
            // said it is no private key.
            if let Some(n) = named.filter(|n| n.family == Family::Cert && pem_fits(id, n)) {
                return Guess { format: n, mime: n.mime, sure: Sure::Likely, why: why.into(), ext, named };
            }
            // A notebook or a GeoJSON file is JSON, and its name says
            // which: the reader has a better view than a bare tree.
            if id == "json"
                && let Some(n) = named.filter(|n| matches!(n.id, "ipynb" | "geojson" | "jsonl" | "hjson" | "json5"))
            {
                return Guess {
                    format: n,
                    mime: n.mime,
                    sure: Sure::Likely,
                    why: "its name, a JSON document".into(),
                    ext,
                    named,
                };
            }
            let format = registry::by_id(id).expect("a textual detection names a known format");
            // The same for a text container (XML, JSON, YAML): the name
            // says which kind of it this is.
            if let Some(n) = named.filter(|n| n.parent == id) {
                return Guess {
                    format: n,
                    mime: n.mime,
                    sure: Sure::Likely,
                    why: format!("its name, {}", format.label()),
                    ext,
                    named,
                };
            }
            // An SVG usually opens with the XML declaration: a file named
            // `.svg` whose content is XML is that SVG, not a plain XML.
            if id == "xml"
                && let Some(n) = named.filter(|n| n.id == "svg" && ext_names(n, name))
            {
                return Guess {
                    format: n,
                    mime: n.mime,
                    sure: Sure::Likely,
                    why: "its XML is an SVG".into(),
                    ext,
                    named,
                };
            }
            // An ISO media container with no brand of its own: the name
            // says whether it is a video, a sound or a book.
            if id == "mp4"
                && let Some(n) = named.filter(|n| n.family == Family::Media && n.id != "mp4")
            {
                return Guess { format: n, mime: n.mime, sure: Sure::Likely, why: why.into(), ext, named };
            }
            // A picture named .txt whose bytes are SVG text is an SVG; a JSON
            // named .txt is JSON. Either way the content wins.
            return Guess { format, mime, sure: Sure::Likely, why: why.into(), ext, named };
        }
        // Text under a name that promises a binary (a key named `.pub`, a
        // table named `.dat`, notes named `.bin`): its reader would show a
        // hexdump of words. It opens as the text it is.
        if let Some(n) = named.filter(|n| text_may_be(n)) {
            return Guess { format: n, mime: n.mime, sure: Sure::Guess, why: "its name".into(), ext, named };
        }
        return Guess {
            format: registry::by_id("txt").unwrap(),
            mime: "text/plain",
            sure: Sure::Likely,
            why: if named.is_some() { "text, whatever its name says" } else { "text, no known name" }.into(),
            ext,
            named,
        };
    }
    // 3. Binary, and its name is all there is.
    // A name that promises a kind of a container (an OLE2 message, a ZIP
    // package) cannot be right about bytes that are no such container.
    if let Some(n) = named.filter(|n| head.is_empty() || !matches!(n.parent, "doc" | "zip" | "gzip" | "sqlite")) {
        return Guess { format: n, mime: n.mime, sure: Sure::Guess, why: "its name".into(), ext, named };
    }
    // Words in an encoding older than UTF-8 (an Italian or a Russian
    // page): text, not bytes to dump.
    if eight_bit_text(head) {
        return Guess {
            format: registry::by_id("txt").unwrap(),
            mime: "text/plain",
            sure: Sure::Guess,
            why: "text in an 8-bit encoding".into(),
            ext,
            named,
        };
    }
    Guess {
        format: registry::by_id("bin").unwrap(),
        mime: "application/octet-stream",
        sure: Sure::Guess,
        why: "unknown bytes".into(),
        ext,
        named,
    }
}

/// Whether bytes that are no UTF-8 are still lines of words: no control
/// character at all, mostly letters and spaces, in lines.
fn eight_bit_text(head: &[u8]) -> bool {
    let lead = &head[..head.len().min(16 * 1024)];
    let control = |c: &u8| *c < 0x20 && !matches!(c, b'\t' | b'\n' | b'\r' | 0x0c) || *c == 0x7f;
    // Cyrillic, Greek or Thai text is mostly high letters, between plain
    // spaces and line ends; packed bytes have neither in such number.
    let plain = lead.iter().filter(|c| matches!(c, b' ' | b'\n' | b'a'..=b'z' | b'A'..=b'Z')).count();
    let spaces = lead.iter().filter(|c| matches!(c, b' ' | b'\n')).count();
    lead.len() >= 24
        && lead.contains(&b'\n')
        && !lead.iter().any(control)
        && 12 * spaces >= lead.len()
        && 8 * plain >= lead.len()
}

/// Whether the bytes deny what an extension two kinds of file share says:
/// `COPYING.GPL` is the licence, not a GIMP palette; a SystemTap script is
/// no STEP model; a compiler's `.obj` is no Wavefront one.
fn refuted(id: &str, ext: &str, head: &[u8]) -> bool {
    let says = |what: &[u8]| head[..head.len().min(2048)].to_ascii_uppercase().windows(what.len()).any(|w| w == what);
    match id {
        "gpl" => says(b"LICENSE"),
        // Many programs name their own databases `.db`.
        "sqlite" => !head.is_empty() && !head.starts_with(b"SQLite format 3\0"),
        // A signed JAR's digests are `.SF`; GIMP's tool presets `.gtp`;
        // `COPYING.MPL` a licence; a thesaurus' index `.idx`.
        "gds" => is_text(head),
        "gerber" => says(b"# GIMP"),
        "mpl2" => !head.trim_ascii_start().starts_with(b"["),
        "vobsub" => !says(b"VOBSUB") && !says(b"TIMESTAMP:"),
        // Fixed headers: a module's `IMPM`, and an Alias picture's two
        // sizes, two zeros and its depth.
        "it" => !head.starts_with(b"IMPM"),
        "pix" => !matches!(head.get(4..10), Some([0, 0, 0, 0, 0, 24 | 8])),
        // The spectra of a colour calibration, not SourcePawn.
        "sourcepawn" => head.starts_with(b"SPECT"),
        "step" => head.len() > 64 && !says(b"ISO-10303") && !says(b"HEADER;"),
        // A Commodore or CPC tape has the name of a drill's program.
        "obj" | "gcode" => !is_text(head),
        // A SMILES list is `.smi` too; an entity file of a DTD `.ent`.
        "sami" => std::str::from_utf8(&head[..head.len().min(2048)])
            .ok()
            .and_then(|t| crate::chem::smiles_atoms(t.split_whitespace().next()?))
            .is_some(),
        "pdb" => says(b"<!") || says(b"<?XML"),
        // A man page has requests: lines that begin with a dot or a
        // quote. `NUC.4.4` is a matrix, not section 4 of a manual.
        "roff" if ext.bytes().all(|c| c.is_ascii_digit()) => {
            !head[..head.len().min(4096)].split(|c| *c == b'\n').any(|l| matches!(l.first(), Some(b'.' | b'\'')))
        }
        // Variants are `.vcf` too: rows of eight tabbed columns or more,
        // which no contact card has.
        "vcard" => {
            !says(b"BEGIN:VCARD")
                && head
                    .split(|c| *c == b'\n')
                    .find(|l| !l.starts_with(b"#"))
                    .is_some_and(|l| l.iter().filter(|c| **c == b'\t').count() >= 7)
        }
        // A recfile is text: a scanner's `.REC` is voxels. A font's
        // metrics are not rows of numbers: a motif's `.pfm` is.
        "rec" => !is_text(head),
        "pfb" if ext == "pfm" => {
            let lead = &head[..head.len().min(2048)];
            is_text(head)
                && 2 * lead.iter().filter(|c| c.is_ascii_digit() || c.is_ascii_whitespace()).count() > lead.len()
        }
        // Formats whose first bytes are fixed: a name alone is no proof
        // (words under such a name are told, and called a mismatch).
        // Apple's and TLS private keys are `.p8` too.
        "pico8" => !is_text(head) || says(b"-----BEGIN"),
        "blorb" => !is_text(head) && !head.starts_with(b"FORM"),
        "godot-pck" => !is_text(head) && !head.starts_with(b"GDPC"),
        "sgi" => !is_text(head) && !head.starts_with(b"\x01\xda"),
        // A Z1013's program carries `D3 D3 D3` where a Spectrum snapshot
        // has registers.
        "z80" => head.get(13..16) == Some(b"\xd3\xd3\xd3"),
        _ => false,
    }
}

/// Whether a format whose files always say what they are is only claimed
/// by the name, over bytes no signature knows: `.pth` is a list of Python's
/// paths too, `.sav` a game's save, `.nib` a Mac's window.
fn unsaid(id: &str, head: &[u8]) -> bool {
    let words = is_text(head);
    let must_say = match id {
        "arrow" | "sav" | "dta" | "xpt" | "netcdf" | "icc" | "gresource" => true,
        "ab1" | "sff" | "nib" | "cram" | "bai" | "csi" | "tbi" | "bcf" => true,
        "mgh" | "trk" | "tck" | "parrec" | "afni" | "gifti" | "ecsv" | "stockholm" => true,
        // Some of these have no signature, but none of them is words.
        "mat" | "onnx" | "pytorch" | "rds" | "rda" => words,
        _ => false,
    };
    must_say && !head.is_empty() && !(words && textual(head).is_some_and(|(told, _, _, weak)| told == id || !weak))
}

/// Whether a file of this format can be plain text: the text families,
/// the drawings and models written as text, a PEM or an ASCII font, a
/// Netpbm picture, a torrent (bencoded words up to its hashes), a kind of
/// a text container (a DocBook part has no XML declaration).
fn text_may_be(f: &Format) -> bool {
    if f.text || matches!(f.parent, "xml" | "json" | "yaml") {
        return true;
    }
    match f.family {
        Family::Text | Family::Data | Family::Table | Family::Sub | Family::Diff | Family::Ical | Family::Vcard => true,
        Family::Cert | Family::Cad | Family::Torrent => true,
        Family::Img => matches!(f.id, "svg" | "pnm"),
        Family::Font => f.id == "pfb",
        _ => false,
    }
}

/// Whether the name says `format` (its extension is one of the format's).
fn ext_names(format: &registry::Format, name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    format.exts.contains(&ext)
}

/// A format an OLE2 container's name may name when its streams named no
/// Word, Excel or PowerPoint document of their own.
fn ole_named(f: &Format) -> bool {
    matches!(f.id, "doc" | "xls" | "ppt" | "msi" | "mdb" | "vsd" | "pub" | "one")
}

/// Whether a PEM block of kind `id` may carry the name `n`.
fn pem_fits(id: &str, n: &Format) -> bool {
    match id {
        "pem" => matches!(n.id, "pem" | "crt"),
        "csr" => n.id == "csr",
        "crl" => n.id == "crl",
        "key" => n.id == "key",
        "p7b" => n.id == "p7b",
        _ => false,
    }
}

/// The first `n` bytes of `path` (fewer if it is shorter).
pub fn read_head(path: &Path, n: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut buf = vec![0u8; n];
    let mut got = 0;
    while got < n {
        match f.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(k) => got += k,
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        }
    }
    buf.truncate(got);
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, bytes: &[u8]) -> crate::scratch::File {
        crate::scratch::file(name, bytes)
    }

    /// A device is not detected: its bytes never end, and a pipe's never
    /// come. Detection says so instead of waiting.
    #[cfg(unix)]
    #[test]
    fn a_device_is_not_detected() {
        let err = detect(Path::new("/dev/null")).unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");
    }

    #[test]
    fn a_png_named_txt_is_a_png() {
        let p = temp("lies.txt", b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR");
        let g = detect(&p).unwrap();
        assert_eq!(g.format.id, "png");
        assert_eq!(g.sure, Sure::Certain);
        assert_eq!(g.mismatch().unwrap(), ".txt names Plain text, the content is PNG image");
    }

    #[test]
    fn text_answers_by_content_before_its_name() {
        let p = temp("data.txt", br#"{"a": 1}"#);
        assert_eq!(detect(&p).unwrap().format.id, "json");
        let p = temp("page", b"<!doctype html><p>x");
        assert_eq!(detect(&p).unwrap().format.id, "html");
        let p = temp("rows.csv", b"a,b\n1,2\n3,4\n");
        assert_eq!(detect(&p).unwrap().format.id, "csv");
        // Rows named `.txt` are a table; a sentence with a comma is not.
        assert_eq!(detect_bytes(b"a,b\n1,2\n3,4\n", Some("txt")).format.id, "csv");
        assert_eq!(detect_bytes(b"Hello, world\n", Some("txt")).format.id, "txt");
        assert_eq!(detect_bytes(b"Dear Ada,\nthanks, bye\n", Some("txt")).format.id, "txt");
        let p = temp("noext", b"just some words\n");
        assert_eq!(detect(&p).unwrap().format.id, "txt");
    }

    /// A ZIP of members so named: each a local header, its name, some bytes.
    fn zip(names: &[&str]) -> Vec<u8> {
        let mut b = Vec::new();
        for name in names {
            b.extend_from_slice(b"PK\x03\x04");
            b.extend([0u8; 22]);
            b.extend((name.len() as u16).to_le_bytes());
            b.extend([0u8; 2]);
            b.extend_from_slice(name.as_bytes());
            b.extend_from_slice(b"some packed bytes");
        }
        b
    }

    #[test]
    fn a_zip_knows_what_it_holds() {
        let p = temp("thing.dat", &zip(&["word/document.xml"]));
        assert_eq!(detect(&p).unwrap().format.id, "docx");
    }

    #[test]
    fn a_markdown_file_is_not_a_shell_script() {
        let p = temp("notes.md", b"# Notes\n\nA list:\n- one\n");
        assert_eq!(detect(&p).unwrap().format.id, "markdown");
    }

    #[test]
    fn markdown_front_matter_is_markdown_not_yaml() {
        let p = temp("post.md", b"---\ntitle: A post\n---\n\n# A post\n");
        assert_eq!(detect(&p).unwrap().format.id, "markdown");
    }

    /// A key named as a game's cartridge is a key, whatever its form.
    #[test]
    fn a_private_key_named_p8_is_no_cartridge() {
        let der = b"\x30\x2e\x02\x01\x00\x30\x05\x06\x03\x2b\x65\x70\x04\x22\x04\x20secretsecretsecretsecretsecretse";
        assert_eq!(detect_name(der, "AuthKey.p8").format.id, "key");
        assert_eq!(
            detect_name(b"-----BEGIN PRIVATE KEY-----\nMC4C\n-----END PRIVATE KEY-----\n", "a.p8").format.id,
            "key"
        );
        assert_eq!(detect_name(b"pico-8 cartridge // http://www.pico-8.com\n", "a.p8").format.id, "pico8");
    }

    #[test]
    fn bytes_deny_an_extension_that_means_two_things() {
        assert_eq!(
            detect_name(&[0, 0, 1, 0, 8, 0, 9, 9, 9, 9, 0, 0, 9, 9, 9, 9, 9, 9, 1, 0, 0, 0], "a.lut").format.id,
            "bin"
        );
        assert_eq!(detect_name(b"#![allow(unused)]\nuse std::fs;\n", "lib.rs").format.id, "rust");
        assert_eq!(detect_name(b"\0\x01\0\0\0\0\0\x0c\0\0\0\x10\0\0\x01\x2b", "icon-theme.cache").format.id, "bin");
        assert_eq!(detect_name(b"Signature-Version: 1.0\n", "ECLIPSE_.SF").format.id, "txt");
        assert_eq!(detect_name(b"# GIMP tool preset\n", "a.gtp").format.id, "txt");
        assert_eq!(detect_name(b"CC(=O)Oc1ccccc1C(=O)O aspirin\n", "a.smi").format.id, "smiles");
        assert_eq!(detect_name(b"<SAMI><BODY><SYNC Start=1><P>hi", "a.smi").format.id, "sami");
        assert_eq!(detect_name(b"<!-- entities -->\n<!ENTITY a \"b\">\n", "a.ent").format.id, "txt");
        assert_eq!(detect_name(b"30.0\n0.0\n0.0\n-30.0\n440720.0\n3751320.0\n", "a.wld").format.id, "worldfile");
        assert_eq!(detect_name(b"\0\0\x27\x0a\xff\xff\xfe\x70\0\0\0\0", "a.sbn").format.id, "bin");
        assert_ne!(detect_name(b"\x1d\x00,COMMANDO\0\0\x01\xff\x02", "a.tap").format.id, "gcode");
        let script = "/* a tapset */\nprobe kernel.function(\"vfs_read\") { printf(\"%s\", execname()) }\n";
        assert_eq!(detect_name(script.as_bytes(), "io.stp").format.id, "txt");
        assert_eq!(detect_name(b"ISO-10303-21;\nHEADER;\n", "part.stp").format.id, "step");
        assert_ne!(detect_name(b"\x64\x86\x05\x00\x00\x00\x00\x00\xff\xfe\x00", "aes.obj").format.id, "obj");
        assert_eq!(detect_name(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n", "a.obj").format.id, "obj");
    }

    #[test]
    fn a_git_object_and_a_disk_image_are_told_from_their_packing() {
        use std::io::Write as _;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(b"blob 6\0hello\n").unwrap();
        assert_eq!(
            detect_name(&z.finish().unwrap(), "ce013625030ba8dba906f756967f9e9ca394464a").format.id,
            "gitobject"
        );
        assert_eq!(detect_name(b"BZh91AY&SY\0\0\0\0\0\0", "Example.dmg").format.id, "dmg");
        assert_eq!(detect_name(b"BZh91AY&SY\0\0\0\0\0\0", "Example.bin").format.id, "bzip2");
    }

    #[test]
    fn words_in_an_old_encoding_are_text() {
        let italian = b"Questa \xe8 la guida di Vim.\nPer continuare, premi il tasto gi\xf9.\n";
        assert_eq!(detect_name(italian, "tutor.it").format.id, "txt");
        assert_eq!(detect_name(italian, "LEGGIMI").format.id, "txt");
        let noise: Vec<u8> = (0..4000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        assert_eq!(detect_name(&noise, "x").format.id, "bin");
        assert_eq!(detect_name(&noise.iter().map(|b| b | 0x80).collect::<Vec<_>>(), "x").format.id, "bin");
    }

    #[test]
    fn a_licence_named_gpl_is_no_palette() {
        let g = detect_name(b"GNU GENERAL PUBLIC LICENSE\n", "COPYING.GPL");
        assert_eq!((g.format.id, g.mismatch()), ("txt", None));
        assert_eq!(detect_name(b"GIMP Palette\nName: x\n", "x.gpl").format.id, "gpl");
    }

    /// An Outlook message or a ZIP package is a container: a name cannot
    /// make other bytes one.
    #[test]
    fn a_name_does_not_make_a_container() {
        let g = detect_name(b"\x00\x01\x02 boot screen \xff", "sample.msg");
        assert_eq!(g.format.id, "bin");
        assert!(g.mismatch().is_some());
    }

    #[test]
    fn a_gzipped_svg_is_an_svg() {
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"3\"/>";
        let mut gz = Vec::new();
        {
            use std::io::Write as _;
            let mut w = flate2::write::GzEncoder::new(&mut gz, flate2::Compression::fast());
            w.write_all(svg).unwrap();
            w.finish().unwrap();
        }
        let g = detect_bytes(&gz, Some("svgz"));
        assert_eq!(g.format.id, "svg");
    }

    #[test]
    fn a_name_keeps_its_text_format_over_a_comma_lead() {
        for (name, body, id) in [
            ("a.swift", "func add(_ a: Int, _ b: Int) -> Int { a + b }\nprint(add(1, 2))\n", "swift"),
            ("a.r", "add <- function(a, b) a + b\nprint(add(1, 2))\n", "r"),
            ("a.awk", "BEGIN { FS = \",\" }\n{ print $1, $2 }\n", "awk"),
            ("a.nim", "proc add(a, b: int): int = a + b\necho add(1, 2)\n", "nim"),
            ("a.jsonl", "{\"a\": 1}\n{\"a\": 2}\n", "jsonl"),
            ("a.json5", "{name: \"Ada\", age: 36,}\n", "json5"),
        ] {
            let ext = name.rsplit('.').next().unwrap();
            let g = detect_bytes(body.as_bytes(), Some(ext));
            assert_eq!(g.format.id, id, "{name} detected as {} ({})", g.format.id, g.why);
        }
    }

    #[test]
    fn a_notebook_and_a_geojson_keep_their_own_view() {
        let nb = br#"{"cells": [], "metadata": {}, "nbformat": 4}"#;
        assert_eq!(detect_bytes(nb, Some("ipynb")).format.id, "ipynb");
        let geo = br#"{"type": "FeatureCollection", "features": []}"#;
        assert_eq!(detect_bytes(geo, Some("geojson")).format.id, "geojson");
        assert_eq!(detect_bytes(nb, Some("txt")).format.id, "json");
    }

    fn zip_head() -> Vec<u8> {
        zip(&["data.txt"])
    }

    #[test]
    fn a_zip_whose_members_say_nothing_takes_its_name() {
        for (ext, id) in [
            ("whl", "whl"),
            ("nupkg", "nupkg"),
            ("vsix", "vsix"),
            ("ipa", "ipa"),
            ("xps", "xps"),
            ("3mf", "3mf"),
            ("dwf", "dwf"),
            ("pages", "pages"),
            ("numbers", "numbers"),
            ("key", "keynote"),
            ("xlsb", "xlsb"),
        ] {
            assert_eq!(detect_bytes(&zip_head(), Some(ext)).format.id, id, ".{ext}");
        }
        assert_eq!(detect_bytes(&zip(&["word/document.xml"]), Some("zip")).format.id, "docx");
    }

    #[test]
    fn an_ole2_container_without_its_streams_takes_its_name() {
        let mut b = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec();
        b.extend([0u8; 504]);
        for (ext, id) in [("msi", "msi"), ("mdb", "mdb"), ("doc", "doc")] {
            assert_eq!(detect_bytes(&b, Some(ext)).format.id, id, ".{ext}");
        }
    }

    #[test]
    fn a_pem_block_is_named_by_its_label_and_its_name() {
        let cert = b"-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";
        assert_eq!(detect_bytes(cert, Some("pem")).format.id, "pem");
        assert_eq!(detect_bytes(cert, Some("crt")).format.id, "crt");
        assert_eq!(detect_bytes(cert, Some("txt")).format.id, "pem");
        let csr = b"-----BEGIN CERTIFICATE REQUEST-----\nMIIB\n-----END CERTIFICATE REQUEST-----\n";
        assert_eq!(detect_bytes(csr, Some("csr")).format.id, "csr");
        let key = b"-----BEGIN PRIVATE KEY-----\nMIIB\n-----END PRIVATE KEY-----\n";
        assert_eq!(detect_bytes(key, None).format.id, "key");
    }

    #[test]
    fn an_appimage_a_nes_a_tga_and_opus_are_named_by_their_headers() {
        let mut elf = b"\x7fELF\x02\x01\x01".to_vec();
        elf.extend([0u8; 1]);
        elf.extend_from_slice(b"AI\x02");
        elf.extend([0u8; 32]);
        assert_eq!(detect_bytes(&elf, None).format.id, "appimage");
        let mut plain = b"\x7fELF\x02\x01\x01".to_vec();
        plain.extend([0u8; 32]);
        assert_eq!(detect_bytes(&plain, None).format.id, "elf");
        assert_eq!(detect_bytes(b"NES\x1a\x01\x02", Some("nes")).format.id, "nes");
        let mut tga = vec![0u8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 6, 0, 24, 0];
        tga.extend([0u8; 4]);
        assert_eq!(detect_bytes(&tga, Some("tga")).format.id, "tga");
        let ico = b"\x00\x00\x01\x00\x01\x00\x10\x10\x00\x00\x01\x00\x20\x00";
        assert_eq!(detect_bytes(ico, Some("ico")).format.id, "ico");
        let mut opus = b"OggS\x00\x02".to_vec();
        opus.extend([0u8; 9]);
        opus.extend_from_slice(b"OpusHead");
        assert_eq!(detect_bytes(&opus, Some("ogg")).format.id, "opus");
    }

    #[test]
    fn a_script_with_a_shebang_is_named_by_it() {
        let p = temp("run", b"#!/usr/bin/env python3\nprint(1)\n");
        assert_eq!(detect(&p).unwrap().format.id, "python");
    }

    /// A `.deb`'s ar wrapper says Debian only in its first member; a
    /// squashfs and an Access database name themselves in their headers.
    #[test]
    fn a_debian_package_a_squashfs_and_an_access_database_are_named_by_their_headers() {
        let ar = b"!<arch>\ndebian-binary/    0           0         0         100644 `...\n2.0\n";
        assert_eq!(detect_bytes(ar, None).format.id, "deb");
        let plain = b"!<arch>\na.out/         0           0         0         100644 `...\n";
        assert_eq!(detect_bytes(plain, None).format.id, "ar");
        let mut sq = b"hsqs".to_vec();
        sq.extend([0u8; 32]);
        assert_eq!(detect_bytes(&sq, None).format.id, "snap");
        let mut sqb = b"sqs ".to_vec();
        sqb.extend([0u8; 32]);
        assert_eq!(detect_bytes(&sqb, None).format.id, "snap");
        let mut mdb = b"\x00\x01\x00\x00Standard DB".to_vec();
        mdb.extend([0u8; 32]);
        assert_eq!(detect_bytes(&mdb, None).format.id, "mdb");
    }

    /// Every extension in the registry detects as its own format when the
    /// content is plain text (no signature, no textual lead) — unless the
    /// format is a binary one, which words can never be: those open as
    /// the text they are, and the name's lie is said.
    #[test]
    fn a_name_gives_way_to_bytes_that_deny_it() {
        let id = |name: &str, bytes: &[u8]| detect_name(bytes, name).format.id;
        // A matrix is no manual's section 4, a tree file no section 6.
        assert_eq!(id("NUC.4.4", b"#  A matrix\n   A   T\nA  5  -4\n"), "txt");
        assert_eq!(id("ls.1", b".TH LS 1\n.SH NAME\n"), "roff");
        // A scanner's voxels are no recfile, a motif no font metrics.
        assert_eq!(id("scan.rec", &[0u8, 1, 2, 250, 251, 0, 0, 9]), "bin");
        assert_eq!(id("motif.pfm", b"12 0 3 4\n0 9 1 0\n4 4 12 0\n1 4 1 13\n"), "txt");
        // Variant rows are no contact card.
        assert_ne!(id("calls.vcf", b"1\t100\t.\tG\tA\t0\t.\tDP=1\n"), "vcard");
        assert_eq!(id("card.vcf", b"BEGIN:VCARD\nFN:A\nEND:VCARD\n"), "vcard");
    }

    /// A format with a fixed header is never told by its name alone, and
    /// the name is then no lie: other files carry it too.
    #[test]
    fn a_name_alone_is_no_header() {
        let plain = |name: &str, bytes: &[u8], want: &str| {
            let g = detect_name(bytes, name);
            assert_eq!((g.format.id, g.mismatch()), (want, None), "{name}");
        };
        for name in
            ["site.pth", "hint.pt", "inputrc.arrows", "notes.sav", "a.mat", "a.rds", "a.dta", "a.nc", "x.head", "x.par"]
        {
            plain(name, b"Some words.\nAnd some more of them.\n", "txt");
        }
        for name in ["game.sav", "window.nib", "a.trk", "a.nc", "a.icm", "a.csi"] {
            plain(name, &[0u8, 1, 2, 250, 251, 0, 0, 9, 200, 3], "bin");
        }
        plain("a.sav", b"$FL2@(#) SPSS DATA FILE                                         \x02\0\0\0", "sav");
        plain("a.nc", b"CDF\x02\0\0\0\0\0\0\0\x0a", "netcdf");
        plain("scan.par", b"# === DATA DESCRIPTION FILE ===\n#\n", "parrec");
        // A level 4 MAT-file has no signature: its name is all there is.
        plain("a.mat", &[0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, b'a', 0], "mat");
    }

    #[test]
    fn every_extension_names_its_format() {
        for f in registry::formats() {
            // Words that a format's own rules say it cannot be.
            if refuted(f.id, "", b"hello\n") || unsaid(f.id, b"hello\n") {
                continue;
            }
            for ext in f.exts {
                // A man page named by its section number shows a request.
                let numbered = f.id == "roff" && ext.bytes().all(|c| c.is_ascii_digit());
                let g = detect_bytes(if numbered { b".B hello\n" } else { b"hello\n" }, Some(ext));
                let want = if text_may_be(f) { f.id } else { "txt" };
                assert_eq!(g.format.id, want, ".{ext} detected as {}", g.format.id);
                assert_eq!(g.mismatch().is_some(), want != f.id && f.id != "bin", ".{ext}");
            }
        }
    }

    /// A byte order mark (Excel and Windows editors write one) changes
    /// how a text is written, not what it is.
    #[test]
    fn a_byte_order_mark_hides_no_format() {
        for (name, text) in [
            ("a.csv", "id,val\n1,ab\n"),
            ("a.tsv", "id\tval\n1\tab\n"),
            ("a.json", "{\"a\":1,\"b\":2}\n"),
            ("a.jsonl", "{\"a\":1,\"b\":2}\n{\"a\":1,\"b\":2}\n{\"a\":1,\"b\":2}\n"),
            ("a.xml", "<?xml version=\"1.0\"?><r/>\n"),
            ("a.ini", "[a]\nk=v\n"),
            ("a.vcf", "BEGIN:VCARD\nFN:A\nEND:VCARD\n"),
            ("a.md", "# T\n"),
            ("a.txt", "words\n"),
            ("a.png", "words\n"),
        ] {
            let plain = detect_name(text.as_bytes(), name).format.id;
            let utf8 = [b"\xef\xbb\xbf", text.as_bytes()].concat();
            let le: Vec<u8> = [0xfeff].into_iter().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect();
            let be: Vec<u8> = [0xfeff].into_iter().chain(text.encode_utf16()).flat_map(u16::to_be_bytes).collect();
            for marked in [utf8, le, be] {
                let g = detect_name(&marked, name);
                assert_eq!(g.format.id, plain, "{name}: {}", g.why);
            }
        }
        // A mark and nothing after it, or bytes that are no text.
        assert_eq!(detect_name(b"\xef\xbb\xbf", "a.json").format.id, "txt");
        _ = detect_name(b"\xff\xfe\0\0\x01", "a.json");
    }

    /// `.db` is many programs' name for their own files.
    #[test]
    fn a_db_file_is_sqlite_by_its_header_alone() {
        assert_eq!(detect_name(b"SQLite format 3\0", "a.db").format.id, "sqlite");
        assert_eq!(detect_name(b"RGDB\0\0\0\x14\0\0", "regulatory.db").format.id, "bin");
        assert_eq!(detect_name(b"plain words\n", "a.db").format.id, "txt");
    }

    /// A file named by its whole name, not an extension.
    #[test]
    fn a_whole_name_names_its_format() {
        let p = temp("Makefile", b"all:\n\techo hi\n");
        assert_eq!(detect(&p).unwrap().format.id, "make");
        let p = temp("CMakeLists.txt", b"project(a)\n");
        assert_eq!(detect(&p).unwrap().format.id, "cmake");
        assert_eq!(detect_name(b"FROM alpine\n", "Dockerfile.dev").format.id, "docker");
        assert_eq!(detect_name(b"A=1\n", ".env").format.id, "env");
    }

    /// A ZIP's kind is read from its members' own names: a folder that
    /// only ends like `word/` is no Word document, a package with
    /// relationships is not one either, and a streamed member (no size in
    /// its header) hides nothing after it.
    #[test]
    fn a_zip_is_named_by_its_members_names_not_by_substrings() {
        assert_eq!(detect_bytes(&zip(&["password/readme.txt", "xxl/a", "Contents/x"]), Some("zip")).format.id, "zip");
        assert_eq!(detect_bytes(&zip(&["_rels/.rels", "3D/3dmodel.model"]), Some("3mf")).format.id, "3mf");
        assert_eq!(detect_bytes(&zip(&["_rels/.rels", "3D/3dmodel.model"]), Some("zip")).format.id, "3mf");
        assert_eq!(detect_bytes(&zip(&["[Content_Types].xml", "word/document.xml"]), None).format.id, "docx");
        assert_eq!(detect_bytes(&zip(&["a-1.0.dist-info/METADATA"]), Some("zip")).format.id, "whl");
        assert_eq!(detect_bytes(&zip(&["manifest.json"]), Some("xpi")).format.id, "crx");
    }

    #[test]
    fn binaries_are_named_by_their_headers() {
        let pad = |sig: &[u8]| [sig, &[0u8; 64]].concat();
        for (sig, id) in [
            (&b"\xd4\xc3\xb2\xa1"[..], "pcap"),
            (b"PAR1", "parquet"),
            (b"BLENDER-v300", "blend"),
            (b"AT&TFORM", "djvu"),
            (b"glTF", "glb"),
            (b"\x1bLua\x54", "luac"),
            (b"QFI\xfb", "vhd"),
            (b"\xcf\xfa\xed\xfe", "macho"),
            (b"\x1f\x9d\x90", "compress"),
            (b"icns", "icns"),
            (b"GGUF", "gguf"),
            (b"\xff\xfb\x90\x00", "mp3"),
            (b"\xff\xf1\x50\x80", "aac"),
        ] {
            assert_eq!(detect_bytes(&pad(sig), None).format.id, id, "{sig:?}");
        }
        // Thin signatures need their next bytes: a bitrate that does not
        // exist is no MP3, an IFF that is no AIFF is no sound.
        assert_eq!(detect_bytes(&pad(b"\xff\xfb\xf0\x00"), None).format.id, "bin");
        assert_eq!(detect_bytes(b"FORM\0\0\0\x10ILBMBMHD", None).format.id, "ilbm");
        assert_eq!(detect_bytes(b"FORM\0\0\0\x10XXXXBMHD", None).format.id, "bin");
        assert_eq!(detect_bytes(b"FORM\0\0\0\x10AIFFCOMM", None).format.id, "aiff");
        let mut mobi = vec![0u8; 60];
        mobi.extend_from_slice(b"BOOKMOBI");
        assert_eq!(detect_bytes(&mobi, None).format.id, "mobi");
        let mut ts = vec![0u8; 188 * 6];
        (0..6).for_each(|i| ts[i * 188] = 0x47);
        assert_eq!(detect_bytes(&ts, Some("ts")).format.id, "m2ts");
    }

    /// Words under a binary's name open as words; a key named `.pub` and
    /// a `.key` of either kind are named for what they are, without a lie.
    #[test]
    fn text_under_a_binary_name_is_text() {
        let g = detect_bytes(b"notes, not a film\n", Some("mp4"));
        assert_eq!(g.format.id, "txt");
        assert!(g.mismatch().unwrap().contains("MP4"), "{:?}", g.mismatch());
        let g = detect_bytes(b"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA me@host\n", Some("pub"));
        assert_eq!(g.format.id, "sshkey");
        assert_eq!(g.mismatch(), None, "`.pub` is an SSH key's name too");
        assert_eq!(detect_bytes(b"words\n", Some("bin")).mismatch(), None, "`.bin` promises nothing");
        assert_eq!(detect_name(b"module x\n", "go.mod").mismatch(), None, "a whole name is no extension");
        let key = b"-----BEGIN PRIVATE KEY-----\nMIIB\n-----END PRIVATE KEY-----\n";
        let g = detect_bytes(key, Some("key"));
        assert_eq!((g.format.id, g.mismatch()), ("key", None));
        let pgp = b"-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nmQEN\n-----END PGP PUBLIC KEY BLOCK-----\n";
        assert_eq!(detect_bytes(pgp, Some("asc")).format.id, "pgp");
        assert_eq!(detect_bytes(b"a\tb\n1\t2\n3\t4\n", Some("xls")).format.id, "tsv");
        assert_eq!(detect_bytes(b"a\tb\n1\t2\n3\t4\n", Some("tsv")).format.id, "tsv");
        assert_eq!(detect_bytes(b"<?xml version=\"1.0\"?>\n<svg xmlns=\"x\"/>", None).format.id, "svg");
    }
}
