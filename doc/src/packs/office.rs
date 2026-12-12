//! The `office` pack's formats: one registry line each, like the core
//! table's (`registry.rs`). An extension has one owner in the whole
//! registry; a format with none is named by its content alone.

use crate::registry::{Family, Format, f};

const fn o(id: &'static str, mime: &'static str, label: &'static str, exts: &'static [&'static str]) -> Format {
    f(id, Family::Office, mime, label, exts)
}

pub const FORMATS: &[Format] = &[
    // ---- pictures documents carry, and files of their own ----
    f("wmf", Family::Img, "image/wmf", "Windows Metafile", &["wmf", "wmz"]),
    f("emf", Family::Img, "image/emf", "Enhanced Metafile", &["emf"]).sharing(&["emz"]),
    // ---- documents ----
    // ---- comics: an archive of pictures ----
    o("cbz", "application/vnd.comicbook+zip", "Comic book (ZIP)", &["cbz"]).kind_of("zip"),
    o("cbt", "application/x-cbt", "Comic book (TAR)", &["cbt"]).kind_of("tar"),
    o("cbr", "application/vnd.comicbook-rar", "Comic book (RAR)", &["cbr"]).kind_of("rar"),
    o("cb7", "application/x-cb7", "Comic book (7z)", &["cb7"]).kind_of("sevenz"),
    o("rtf", "application/rtf", "Rich Text", &["rtf"]),
    o("xps", "application/vnd.ms-xpsdocument", "XPS document", &["xps", "oxps"]).kind_of("zip"),
    o("fodt", "application/vnd.oasis.opendocument.text-flat-xml", "Flat OpenDocument text", &["fodt"]).kind_of("xml"),
    o("sxw", "application/vnd.sun.xml.writer", "StarOffice text", &["sxw", "stw"]).kind_of("zip"),
    o("abw", "application/x-abiword", "AbiWord document", &["abw"]).kind_of("xml"),
    o("zabw", "application/x-abiword", "AbiWord document (compressed)", &["zabw"]).kind_of("gzip"),
    o("docbook", "application/docbook+xml", "DocBook", &["dbk", "docbook"]).kind_of("xml"),
    o("mht", "multipart/related", "MHTML web archive", &["mht", "mhtml"]).text(),
    o("enex", "application/enex+xml", "Evernote export", &["enex"]).kind_of("xml"),
    o("xfdf", "application/vnd.adobe.xfdf", "PDF form data (XFDF)", &["xfdf"]).kind_of("xml"),
    // ---- sheets ----
    o("xlsb", "application/vnd.ms-excel.sheet.binary.macroEnabled.12", "Excel binary workbook", &["xlsb"])
        .kind_of("zip"),
    o("fods", "application/vnd.oasis.opendocument.spreadsheet-flat-xml", "Flat OpenDocument sheet", &["fods"])
        .kind_of("xml"),
    o("sxc", "application/vnd.sun.xml.calc", "StarOffice sheet", &["sxc", "stc"]).kind_of("zip"),
    o("odc", "application/vnd.oasis.opendocument.chart", "OpenDocument chart", &["odc"]).kind_of("zip"),
    o("gnumeric", "application/x-gnumeric", "Gnumeric sheet", &["gnumeric"]).kind_of("gzip"),
    o("slk", "application/x-sylk", "SYLK sheet", &["slk", "sylk"]).text(),
    o("dif", "application/x-dif", "Data Interchange Format", &["dif"]).text(),
    // ---- decks and drawings ----
    o("fodp", "application/vnd.oasis.opendocument.presentation-flat-xml", "Flat OpenDocument deck", &["fodp"])
        .kind_of("xml"),
    o("fodg", "application/vnd.oasis.opendocument.graphics-flat-xml", "Flat OpenDocument drawing", &["fodg"])
        .kind_of("xml"),
    o("sxi", "application/vnd.sun.xml.impress", "StarOffice deck", &["sxi", "sti"]).kind_of("zip"),
    o("sxd", "application/vnd.sun.xml.draw", "StarOffice drawing", &["sxd", "std"]).kind_of("zip"),
    o("odg", "application/vnd.oasis.opendocument.graphics", "OpenDocument drawing", &["odg", "otg"]).kind_of("zip"),
    o("odf", "application/vnd.oasis.opendocument.formula", "OpenDocument formula", &["odf"]).kind_of("zip"),
    // ---- books ----
    o("fb2", "application/x-fictionbook+xml", "FictionBook", &["fb2"]).kind_of("xml"),
    o("fbz", "application/x-zip-compressed-fb2", "FictionBook (zipped)", &["fbz"]).kind_of("zip"),
    o("mobi", "application/x-mobipocket-ebook", "Mobipocket / Kindle book", &["mobi", "azw", "azw3", "prc"]),
    o("htmlz", "application/zip", "HTMLZ book", &["htmlz"]).kind_of("zip"),
    o("txtz", "application/zip", "TXTZ book", &["txtz"]).kind_of("zip"),
    o("tcr", "application/x-tcr-ebook", "TCR book", &["tcr"]),
];

/// Whole file names that are a format of this pack: lowercase,
/// `(name, format id)`.
pub const NAMES: &[(&str, &str)] = &[];
