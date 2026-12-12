//! The `img` pack's formats: one registry line each, like the core
//! table's (`registry.rs`). An extension has one owner in the whole
//! registry; a format with none is named by its content alone.

#[allow(unused_imports)]
use crate::registry::{Family, Format, f};

pub const FORMATS: &[Format] = &[
    // Camera RAW: the embedded preview and the camera's own facts (`img_raw.rs`).
    f("cr2", Family::Img, "image/x-canon-cr2", "Canon RAW image", &["cr2"]).kind_of("tiff"),
    f("cr3", Family::Img, "image/x-canon-cr3", "Canon RAW 3 image", &["cr3"]),
    f("nef", Family::Img, "image/x-nikon-nef", "Nikon RAW image", &["nef"]).kind_of("tiff"),
    f("nrw", Family::Img, "image/x-nikon-nrw", "Nikon Coolpix RAW image", &["nrw"]).kind_of("tiff"),
    f("arw", Family::Img, "image/x-sony-arw", "Sony RAW image", &["arw", "sr2", "srf"]).kind_of("tiff"),
    f("dng", Family::Img, "image/x-adobe-dng", "Digital Negative", &["dng"]).kind_of("tiff"),
    f("orf", Family::Img, "image/x-olympus-orf", "Olympus RAW image", &["orf"]),
    f("rw2", Family::Img, "image/x-panasonic-rw2", "Panasonic RAW image", &["rw2", "rwl"]),
    f("pef", Family::Img, "image/x-pentax-pef", "Pentax RAW image", &["pef"]).kind_of("tiff"),
    f("srw", Family::Img, "image/x-samsung-srw", "Samsung RAW image", &["srw"]).kind_of("tiff"),
    f("raf", Family::Img, "image/x-fuji-raf", "Fujifilm RAW image", &["raf"]),
    f("3fr", Family::Img, "image/x-hasselblad-3fr", "Hasselblad RAW image", &["3fr", "fff"]).kind_of("tiff"),
    f("erf", Family::Img, "image/x-epson-erf", "Epson RAW image", &["erf"]).kind_of("tiff"),
    f("mrw", Family::Img, "image/x-minolta-mrw", "Minolta RAW image", &["mrw"]),
    f("kdc", Family::Img, "image/x-kodak-kdc", "Kodak RAW image", &["kdc"]).kind_of("tiff"),
    f("dcr", Family::Img, "image/x-kodak-dcr", "Kodak professional RAW image", &["dcr"]).kind_of("tiff"),
    f("mef", Family::Img, "image/x-mamiya-mef", "Mamiya RAW image", &["mef"]).kind_of("tiff"),
    f("iiq", Family::Img, "image/x-phaseone-iiq", "Phase One RAW image", &["iiq"]).kind_of("tiff"),
    f("x3f", Family::Img, "image/x-sigma-x3f", "Sigma RAW image", &["x3f"]),
    // Decoded by an installed tool, described from their own headers (`img_tool.rs`).
    f("jp2", Family::Img, "image/jp2", "JPEG 2000 image", &["jp2", "j2k", "j2c", "jpc", "jpf", "jpx", "jpm"]),
    f("jls", Family::Img, "image/jls", "JPEG-LS image", &["jls"]),
    // Drawing programs' files and the kin of PNG and JPEG (`img_app.rs`).
    f("aseprite", Family::Img, "image/x-aseprite", "Aseprite sprite", &["ase", "aseprite"]),
    f("ora", Family::Img, "image/openraster", "OpenRaster image", &["ora"]).kind_of("zip"),
    f("kra", Family::Img, "application/x-krita", "Krita document", &["kra"]).kind_of("zip"),
    f("mng", Family::Img, "video/x-mng", "MNG animation", &["mng"]),
    f("jng", Family::Img, "image/x-jng", "JNG image", &["jng"]),
    f("mpo", Family::Img, "image/x-mpo", "Multi-picture JPEG", &["mpo"]),
    f("gbr", Family::Img, "image/x-gimp-gbr", "GIMP brush", &["gbr"]),
    f("gih", Family::Img, "image/x-gimp-gih", "GIMP brush pipe", &["gih"]),
    f("gpat", Family::Img, "image/x-gimp-pat", "GIMP pattern", &[]).sharing(&["pat"]),
    // Colour palettes, drawn as swatches (`img_pal.rs`).
    f("gpl", Family::Img, "application/x-gimp-palette", "GIMP palette", &["gpl"]).text(),
    f("aco", Family::Img, "application/x-adobe-aco", "Adobe colour swatches", &["aco"]),
    f("act", Family::Img, "application/x-adobe-act", "Adobe colour table", &["act"]),
    f("asef", Family::Img, "application/x-adobe-ase", "Adobe swatch exchange", &[]).sharing(&["ase"]),
    f("ani", Family::Img, "application/x-navi-animation", "Animated cursor", &["ani"]),
    // Older systems' rasters (`img_old.rs`).
    f("pcx", Family::Img, "image/x-pcx", "PC Paintbrush image", &["pcx", "pcc"]),
    f("dcx", Family::Img, "image/x-dcx", "Multi-page Paintbrush image", &["dcx"]),
    f("ilbm", Family::Img, "image/x-ilbm", "Amiga IFF picture", &["lbm", "ilbm", "ham", "ham6", "ham8", "bbm"]),
    f("sgi", Family::Img, "image/x-sgi", "Silicon Graphics image", &["sgi", "rgb", "rgba", "bw"]),
    f(
        "sunras",
        Family::Img,
        "image/x-sun-raster",
        "Sun raster image",
        &["ras", "sun", "rast", "im1", "im8", "im24", "im32"],
    ),
    f("xbm", Family::Img, "image/x-xbitmap", "X bitmap", &["xbm"]).text(),
    f("xpm", Family::Img, "image/x-xpixmap", "X pixmap", &["xpm"]).text(),
    f("wbmp", Family::Img, "image/vnd.wap.wbmp", "Wireless bitmap", &["wbmp"]),
    f("farbfeld", Family::Img, "image/x-farbfeld", "farbfeld image", &["ff"]),
    f("xwd", Family::Img, "image/x-xwindowdump", "X window dump", &["xwd"]),
    f("macpaint", Family::Img, "image/x-macpaint", "MacPaint image", &["pntg", "pnt"]),
    f("pict", Family::Img, "image/x-pict", "QuickDraw picture", &["pict", "pct"]),
    f("degas", Family::Img, "image/x-degas", "Atari Degas picture", &["pi1", "pi2", "pi3", "pc1", "pc2", "pc3"]),
    f("neo", Family::Img, "image/x-neo", "Atari NEOchrome picture", &["neo"]),
    f("msp", Family::Img, "image/x-msp", "Microsoft Paint image", &["msp"]),
    f("dpx", Family::Img, "image/x-dpx", "DPX film image", &["dpx"]),
    f("cineon", Family::Img, "image/x-cineon", "Cineon film image", &["cin"]),
    f("pfm", Family::Img, "image/x-portable-floatmap", "Portable float map", &["phm"]).sharing(&["pfm"]),
    f("sixel", Family::Img, "image/x-sixel", "Sixel graphics", &["six", "sixel"]),
    f("viff", Family::Img, "image/x-viff", "Khoros VIFF image", &["viff", "xv"]),
    f("mtv", Family::Img, "image/x-mtv", "MTV ray tracer image", &["mtv"]),
    f("otb", Family::Img, "image/x-otb", "Nokia over-the-air bitmap", &["otb"]),
    f("pgx", Family::Img, "image/x-pgx", "PGX image", &["pgx"]),
    f("pix", Family::Img, "image/x-alias-pix", "Alias PIX image", &["pix", "alias"]),
    f("pcd", Family::Img, "image/x-photo-cd", "Kodak Photo CD image", &["pcd"]),
    f("tim", Family::Img, "image/x-tim", "PlayStation TIM texture", &["tim"]),
];

/// Whole file names that are a format of this pack: lowercase,
/// `(name, format id)`.
pub const NAMES: &[(&str, &str)] = &[];
