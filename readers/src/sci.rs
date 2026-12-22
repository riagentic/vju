//! Science: the `sci` family's reader, and what it shares with the
//! `geo` one — how a file's bytes are loaded ([`Src`]) and handed to the
//! module that knows the format.
//!
//! Each module names the ids it reads in `IDS` and answers
//! `view(id, doc, src)`.

use crate::schema::{Body, Doc};
use crate::{registry, util};
use std::borrow::Cow;
use std::path::Path;

/// The most bytes of one file a reader of these families loads, and the
/// most a gzipped one is inflated to: a 40 GB run of reads opens by its
/// first part, and says so.
pub const LOAD_CAP: usize = 256 * 1024 * 1024;

/// A file as its reader gets it.
pub struct Src<'a> {
    pub path: &'a Path,
    /// The file's bytes, inflated when it was gzipped; at most [`LOAD_CAP`].
    pub bytes: &'a [u8],
    /// The file's size on disk.
    pub size: u64,
    /// `bytes` is only the file's first part.
    pub cut: bool,
    /// The file was gzipped: `bytes` is what it holds.
    pub gzipped: bool,
}

impl<'a> Src<'a> {
    /// A source over bytes in hand (a member of an archive, a test).
    pub fn of(path: &'a Path, bytes: &'a [u8]) -> Self {
        Src { path, bytes, size: bytes.len() as u64, cut: false, gzipped: false }
    }

    /// The bytes as text: UTF-8, what is not kept as `�`.
    pub fn text(&self) -> Cow<'a, str> {
        String::from_utf8_lossy(self.bytes)
    }

    /// The file beside this one with the same stem and extension `ext`
    /// (a shapefile's `.dbf`, a header's `.img`), whatever its case; at
    /// most `cap` bytes of it.
    pub fn sibling(&self, ext: &str, cap: usize) -> Option<Vec<u8>> {
        let stem = self.path.file_stem()?.to_string_lossy().into_owned();
        [ext.to_ascii_lowercase(), ext.to_ascii_uppercase()].iter().find_map(|e| {
            let p = self.path.with_file_name(format!("{stem}.{e}"));
            p.is_file().then(|| head(&p, cap).ok()).flatten().map(|(b, _)| b)
        })
    }

    /// The note a reader adds when it saw only the file's first part.
    pub fn cut_note(&self) -> Option<String> {
        self.cut.then(|| {
            format!(
                "only the first {} of {} were read: counts and totals are of that part",
                util::size(self.bytes.len() as u64),
                if self.gzipped { "its inflated data".to_string() } else { util::size(self.size) }
            )
        })
    }
}

/// The first `cap` bytes of the file at `path`, and whether it is longer.
/// A text's byte order mark is taken off.
pub fn head(path: &Path, cap: usize) -> Result<(Vec<u8>, bool), String> {
    use std::io::Read as _;
    let f = std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut out = Vec::with_capacity(size.min(cap as u64) as usize);
    f.take(cap as u64).read_to_end(&mut out).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok((crate::util::unmarked(&out).unwrap_or(out), size > cap as u64))
}

/// A gzip stream (every member of it: BGZF is many) inflated to at most
/// `cap` bytes, and whether it holds more or ends broken. What inflated
/// before a broken end is kept: a cut download still shows its start.
pub fn gunzip(bytes: &[u8], cap: usize) -> (Vec<u8>, bool) {
    use std::io::Read as _;
    let mut z = flate2::read::MultiGzDecoder::new(bytes);
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match z.read(&mut buf) {
            Ok(0) => return (out, false),
            Ok(n) => {
                let room = cap - out.len();
                out.extend_from_slice(&buf[..n.min(room)]);
                if n >= room {
                    return (out, true);
                }
            }
            Err(_) => return (out, true),
        }
    }
}

/// Load `path` and hand it to `view`: the format's document, its bytes
/// (inflated when gzipped), and the notes every such read shares.
pub(crate) fn open(
    path: &Path,
    format: Option<&str>,
    fallback: &str,
    view: impl FnOnce(&str, Doc, &Src) -> Option<Doc>,
) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id(fallback).unwrap());
    let (raw, cut) = head(path, LOAD_CAP)?;
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(raw.len() as u64);
    let gzipped = raw.starts_with(b"\x1f\x8b");
    let (bytes, cut) = if gzipped {
        let (b, more) = gunzip(&raw, LOAD_CAP);
        (b, cut || more)
    } else {
        (raw, cut)
    };
    let src = Src { path, bytes: &bytes, size, cut, gzipped };
    let mut doc = fmt.doc(path).meta("size", util::size(size));
    if gzipped {
        doc = doc.meta(
            "compression",
            format!("gzip, {} inflated{}", util::size(bytes.len() as u64), if cut { " so far" } else { "" }),
        );
    }
    let mut doc = match view(fmt.id, doc.clone(), &src) {
        Some(doc) => doc,
        None => doc.body(Body::unsupported(format!("{}: this reader has no view of it", fmt.label()))),
    };
    if let Some(note) = src.cut_note() {
        doc = doc.note(note);
    }
    Ok(doc)
}

fn medical(id: &str) -> bool {
    crate::medical::IDS.contains(&id) || crate::medical_more::IDS.contains(&id)
}

/// Whether the detector calls the file `id` for its name only.
fn by_name_alone(path: &Path, id: &str) -> bool {
    crate::detect::detect(path).is_ok_and(|g| g.format.id == id && g.why == "its name")
}

/// Read a file of the `sci` family.
///
/// When a file only its name says is one holds nothing of the format, it
/// is refused: the window then shows its own words or bytes, not an empty
/// page. A medical file is not: its bytes may name a patient.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    let mut doc = page(path, format)?;
    if matches!(doc.body, Body::None) && !medical(&doc.format) && by_name_alone(path, &doc.format) {
        return Err(doc.notes.pop().unwrap_or_else(|| format!("nothing of its format, {}, in it", doc.format)));
    }
    Ok(doc)
}

/// The file's page, whatever it holds.
fn page(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    open(path, format, "bin", |id, doc, src| {
        Some(match id {
            id if crate::astro::IDS.contains(&id) => crate::astro::view(id, doc, src),
            id if crate::bio::IDS.contains(&id) => crate::bio::view(id, doc, src),
            id if crate::bio_msa::IDS.contains(&id) => crate::bio_msa::view(id, doc, src),
            id if crate::bio_more::IDS.contains(&id) => crate::bio_more::view(id, doc, src),
            id if crate::bio_tab::IDS.contains(&id) => crate::bio_tab::view(id, doc, src),
            id if crate::bio_trace::IDS.contains(&id) => crate::bio_trace::view(id, doc, src),
            id if crate::chem::IDS.contains(&id) => crate::chem::view(id, doc, src),
            id if crate::chem_more::IDS.contains(&id) => crate::chem_more::view(id, doc, src),
            id if crate::medical::IDS.contains(&id) => crate::medical::view(id, doc, src),
            id if crate::medical_more::IDS.contains(&id) => crate::medical_more::view(id, doc, src),
            _ => return None,
        })
    })
}

/// A table body of `rows`, at most the row cap of them, and the note
/// that says so when the file holds more (`total` is the true count).
pub fn table(mut doc: Doc, columns: &[&str], mut rows: Vec<Vec<String>>, total: usize, what: &str) -> Doc {
    let total = total.max(rows.len());
    if rows.len() > crate::schema::ROW_CAP {
        rows.truncate(crate::schema::ROW_CAP);
    }
    if total > rows.len() {
        doc = doc.note(format!("the first {} of {total} {what} are shown", rows.len()));
    }
    doc.body(Body::Table { columns: columns.iter().map(|c| c.to_string()).collect(), rows, total, mono: false })
}

/// What the tests of both families share: a file detected and read as
/// the window would, and its document taken apart.
#[cfg(test)]
pub(crate) mod lab {
    use crate::registry::Family;
    use crate::schema::{Body, Doc};

    /// The document of a file named `name` holding `bytes`, read by the
    /// reader of the family detection names. Its `format` is the id
    /// detection gave.
    pub fn open(name: &str, bytes: impl AsRef<[u8]>) -> Doc {
        let f = crate::scratch::file(name, bytes);
        open_at(&f)
    }

    /// The same for a file already written (one with siblings beside it).
    pub fn open_at(path: &std::path::Path) -> Doc {
        let g = crate::detect::detect(path).unwrap();
        let doc = match g.format.family {
            Family::Geo => crate::geo::read(path, Some(g.format.id)),
            Family::Sci => super::page(path, Some(g.format.id)),
            other => panic!("{} was detected as {} ({}), a {other:?} format", path.display(), g.format.id, g.why),
        }
        .unwrap();
        assert_eq!(doc.format, g.format.id);
        let doc = doc.bounded();
        // To look at what a test drew: `VJU_LAB_DUMP=<folder>` keeps each
        // document as `<file name>.json` there.
        if let Some(dir) = std::env::var_os("VJU_LAB_DUMP") {
            let name = format!("{}.json", path.file_name().unwrap().to_string_lossy());
            std::fs::write(std::path::Path::new(&dir).join(name), serde_json::to_string(&doc).unwrap()).unwrap();
        }
        doc
    }

    /// The format detection names for a file named `name` holding `bytes`.
    pub fn id(name: &str, bytes: impl AsRef<[u8]>) -> &'static str {
        crate::detect::detect_name(bytes.as_ref(), name).format.id
    }

    /// A fact of the document.
    pub fn meta<'a>(doc: &'a Doc, k: &str) -> &'a str {
        doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str()).unwrap_or_else(|| panic!("no {k} in {:?}", doc.meta))
    }

    /// The drawn SVG's source.
    pub fn svg(doc: &Doc) -> String {
        let Body::Image { src, .. } = &doc.body else { panic!("no picture: {:?}", doc.body) };
        let b64 = src.strip_prefix("data:image/svg+xml;base64,").expect("an SVG data URL");
        String::from_utf8(crate::util::unbase64(b64).unwrap()).unwrap()
    }

    /// The drawn PNG's size.
    pub fn png(doc: &Doc) -> (u32, u32) {
        let Body::Image { src, width, height, .. } = &doc.body else { panic!("no picture: {:?}", doc.body) };
        assert!(src.starts_with("data:image/png;base64,"), "a PNG data URL");
        (*width, *height)
    }

    /// The table's columns, rows and true total.
    pub fn table(doc: &Doc) -> (&[String], &[Vec<String>], usize) {
        let Body::Table { columns, rows, total, .. } = &doc.body else { panic!("no table: {:?}", doc.body) };
        (columns, rows, *total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gz(bytes: &[u8]) -> Vec<u8> {
        use std::io::Write as _;
        let mut w = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        w.write_all(bytes).unwrap();
        w.finish().unwrap()
    }

    /// The window shows the words of a file the reader refuses; one whose
    /// own bytes say its format keeps its page of facts, and a medical
    /// one is never handed over.
    #[test]
    fn a_name_with_nothing_behind_it_is_refused() {
        let open = |name: &str, bytes: &[u8]| {
            let f = crate::scratch::file(name, bytes);
            read(&f, Some(crate::detect::detect(&f).unwrap().format.id))
        };
        assert_eq!(open("server.chain", b"Words about a chain.\n").unwrap_err(), "no chains in it");
        assert!(open("notes.aln", b"Some words.\n").is_err());
        assert!(matches!(open("cut.rxn", b"$RXN\n\n\n\nnope\n").unwrap().body, Body::None));
        assert!(matches!(open("scan.dcm", &[8, 0, 0, 0, 1, 2, 3, 200]).map(|d| d.body), Ok(Body::None)));
    }

    #[test]
    fn gzip_inflates_every_member_up_to_the_cap() {
        let two = [gz(b"hello "), gz(b"world")].concat();
        assert_eq!(gunzip(&two, 100), (b"hello world".to_vec(), false));
        assert_eq!(gunzip(&two, 8), (b"hello wo".to_vec(), true));
        // A cut stream keeps what inflated before its end.
        let big = gz(&vec![b'a'; 100_000]);
        let (out, cut) = gunzip(&big[..big.len() - 12], usize::MAX);
        assert!(cut && out.iter().all(|b| *b == b'a'));
        assert_eq!(gunzip(b"\x1f\x8bnot gzip", 100), (Vec::new(), true));
    }

    #[test]
    fn a_source_finds_its_sibling_and_says_when_it_is_cut() {
        let f = crate::scratch::file("roads.shp", b"x");
        std::fs::write(f.with_file_name("roads.DBF"), b"table").unwrap();
        let src = Src::of(&f, b"x");
        assert_eq!(src.sibling("dbf", 3).as_deref(), Some(&b"tab"[..]));
        assert_eq!(src.sibling("prj", 100), None);
        assert_eq!(src.cut_note(), None);
        let cut = Src { cut: true, size: 4096, ..Src::of(&f, b"x") };
        assert!(cut.cut_note().unwrap().contains("first 1 B of 4.0 KB"), "{:?}", cut.cut_note());
    }

    #[test]
    fn a_long_table_is_cut_at_the_row_cap_and_says_its_total() {
        let rows = vec![vec!["x".to_string()]; crate::schema::ROW_CAP + 5];
        let doc = table(Doc::default(), &["c"], rows, 0, "reads");
        assert!(doc.notes[0].contains("of 20005 reads"), "{:?}", doc.notes);
        let (_, rows, total) = lab::table(&doc);
        assert_eq!((rows.len(), total), (crate::schema::ROW_CAP, 20_005));
    }
}
