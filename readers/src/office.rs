//! Office documents and books: which reader a format goes to. Each
//! reader makes the whole document — its page, its sheets, its facts.

use crate::registry;
use crate::schema::Doc;
use crate::util;
use crate::zip;
use crate::{
    ebook, ebook_mobi, office_legacy, office_more, office_odf, office_ooxml, office_rtf, office_xlsb, office_xml,
};
use std::path::Path;

/// Read a document by its format's own reader.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("docx").unwrap());
    let bytes = zip::slurp(path)?;
    let doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    let bytes = bytes.as_slice();
    // A password-protected OOXML file is an OLE2 container around the
    // real package: the compound-file reader says so.
    let ole = bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
    match fmt.id {
        "docx" | "xlsx" | "pptx" | "xlsb" if ole => office_legacy::read(doc, fmt.id, bytes),
        "docx" | "xlsx" | "pptx" | "pages" | "numbers" | "keynote" => office_ooxml::read(doc, fmt.id, bytes),
        "doc" | "xls" | "ppt" => office_legacy::read(doc, fmt.id, bytes),
        "odt" | "ods" | "odp" | "odg" | "odf" | "odc" | "fodt" | "fods" | "fodp" | "fodg" | "sxw" | "sxc" | "sxi"
        | "sxd" => office_odf::read(doc, fmt.id, bytes),
        "rtf" => office_rtf::read(doc, fmt.id, bytes),
        "xlsb" => office_xlsb::read(doc, fmt.id, bytes),
        "xps" => crate::office_xps::read(doc, fmt.id, bytes),
        "cbz" | "cbt" | "cbr" | "cb7" => crate::comic::read(doc.summary(fmt.label()), fmt.id, bytes, path),
        "epub" | "fb2" | "fbz" | "htmlz" | "txtz" | "tcr" => ebook::read(doc, fmt.id, bytes),
        "mobi" => ebook_mobi::read(doc, fmt.id, bytes),
        "abw" | "zabw" | "gnumeric" | "docbook" | "enex" | "xfdf" => office_xml::read(doc, fmt.id, bytes),
        _ => office_more::read(doc, fmt.id, bytes),
    }
}
