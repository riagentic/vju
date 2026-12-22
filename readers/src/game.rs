//! Games and emulation: the `game` family's reader.
//!
//! One module per domain (`game/<module>.rs`), each with its own
//! detection rules and views; this file is what they share: the file's
//! bytes ([`Src`]), checked field reads, the text encodings old systems
//! wrote titles in, and pictures drawn from a file's own pixels.

mod board;
mod console;
mod gamedata;
mod retro;
mod rom;
mod saves;

use crate::schema::{Body, Doc, Entry, MEMBER_CAP};
use crate::sig::Hit;
use crate::{registry, util};
use std::path::Path;

/// By signature, when no core signature matched. Discs come first: a
/// Sega CD's boot sector carries a cartridge's header too.
pub(crate) fn magic(head: &[u8]) -> Option<Hit> {
    console::magic(head)
        .or_else(|| rom::magic(head))
        .or_else(|| retro::magic(head))
        .or_else(|| gamedata::magic(head))
        .or_else(|| saves::magic(head))
        .or_else(|| board::magic(head))
}

/// A closer look at what the core named `id`.
pub(crate) fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    console::refine(id, head)
        .or_else(|| rom::refine(id, head))
        .or_else(|| retro::refine(id, head))
        .or_else(|| gamedata::refine(id, head))
        .or_else(|| saves::refine(id, head))
        .or_else(|| board::refine(id, head))
}

/// A ZIP the core could not name, by its members' names.
pub(crate) fn zip(names: &[&str], mimetype: &[u8]) -> Option<Hit> {
    console::zip(names, mimetype)
        .or_else(|| rom::zip(names, mimetype))
        .or_else(|| retro::zip(names, mimetype))
        .or_else(|| gamedata::zip(names, mimetype))
        .or_else(|| saves::zip(names, mimetype))
        .or_else(|| board::zip(names, mimetype))
}

/// A text file with no core lead.
pub(crate) fn text(text: &str) -> Option<(Hit, bool)> {
    console::text(text)
        .or_else(|| rom::text(text))
        .or_else(|| retro::text(text))
        .or_else(|| gamedata::text(text))
        .or_else(|| saves::text(text))
        .or_else(|| board::text(text))
}

/// Read a file of the `game` family: the module that owns the format
/// answers; a format none owns shows its first bytes. A file whose name
/// promised a format its bytes do not carry, or whose reader found
/// nothing of its format in it, gives way to the bytes themselves.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let src = Src::open(path)?;
    let label = registry::by_id(&id).map_or("game file", |f| f.label());
    if !stands(&id, &src.head) {
        return src.plain(&id, unlike(&id));
    }
    let answer = rom::read(&id, &src)
        .or_else(|| console::read(&id, &src))
        .or_else(|| retro::read(&id, &src))
        .or_else(|| gamedata::read(&id, &src))
        .or_else(|| saves::read(&id, &src))
        .or_else(|| board::read(&id, &src));
    match answer {
        Some(Ok(doc)) => Ok(doc),
        Some(Err(why)) => src.plain(&id, format!("not shown as {label}: {why}")),
        None => Ok(src.bytes_view(src.doc(&id))),
    }
}

/// Why a file named as format `id` is shown as plain bytes.
fn unlike(id: &str) -> String {
    let label = registry::by_id(id).map_or("game file", |f| f.label());
    format!("its name says {label}, but its bytes carry no such header: shown as the bytes they are")
}

/// Formats whose every file opens with a signature this pack's own
/// rules know, and whose readers would otherwise read sizes and names
/// out of any bytes: under such a name, bytes without the signature are
/// not that format.
const SIGNED: &[&str] = &[
    "psx-exe", "cso", "self", "chd", "pbp", "nro", "nso", "nsp", "xci", "wbfs", "rvz", "gc-ciso", "gcz", "gamecube",
    "wii", "t64", "g64", "d2s", "dbpf", "bps", "ups", "aps", "tads", "wii-wad", "ps-pkg", "c64-crt",
];

/// Formats that are words: bytes that are no text are none of them.
const WORDS: &[&str] = &["pico8", "pgn", "fen", "sgf", "pbn", "gdi", "tiled-map", "tiled-tileset", "ldtk", "cht"];

/// Whether the bytes allow what the id says.
fn stands(id: &str, head: &[u8]) -> bool {
    if SIGNED.contains(&id) {
        return magic(&head[..head.len().min(1 << 20)]).is_some_and(|(found, _)| found == id);
    }
    !WORDS.contains(&id) || crate::detect::is_text(&head[..head.len().min(64 * 1024)])
}

/// The most of a file kept in memory whole; a longer one (a disc image,
/// a big archive) keeps its first [`LONG_HEAD`] bytes and reads the rest
/// where a header points ([`Src::at`]).
pub(crate) const WHOLE: u64 = 64 * 1024 * 1024;
const LONG_HEAD: usize = 4 * 1024 * 1024;

/// A file as a reader sees it: its first bytes in memory (all of them
/// when the file is at most [`WHOLE`]) and a door to any other span.
pub(crate) struct Src<'a> {
    pub path: &'a Path,
    pub size: u64,
    /// The whole file, or its first [`LONG_HEAD`] bytes.
    pub head: Vec<u8>,
}

impl<'a> Src<'a> {
    pub fn open(path: &'a Path) -> Result<Self, String> {
        let size = std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?.len();
        let head = if size <= WHOLE { crate::read_file(path)? } else { crate::detect::read_head(path, LONG_HEAD)? };
        // A game's notation saved with a byte order mark: its text alone.
        match crate::util::unmarked(&head).filter(|_| size <= WHOLE) {
            Some(text) => Ok(Self { path, size: text.len() as u64, head: text }),
            None => Ok(Self { path, size, head }),
        }
    }

    /// Whether `head` is the whole file.
    pub fn whole(&self) -> bool {
        self.head.len() as u64 == self.size
    }

    /// Exactly `n` bytes at `off` (at most [`WHOLE`]), from memory when
    /// they are there, else from the file; `None` past its end.
    pub fn at(&self, off: u64, n: usize) -> Option<Vec<u8>> {
        let end = off.checked_add(n as u64).filter(|end| *end <= self.size && n as u64 <= WHOLE)?;
        if end <= self.head.len() as u64 {
            return Some(self.head[off as usize..end as usize].to_vec());
        }
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(self.path).ok()?;
        f.seek(SeekFrom::Start(off)).ok()?;
        let mut buf = vec![0u8; n];
        f.read_exact(&mut buf).ok()?;
        Some(buf)
    }

    /// The last `n` bytes (fewer when the file is shorter).
    pub fn tail(&self, n: usize) -> Vec<u8> {
        let n = (n as u64).min(self.size);
        self.at(self.size - n, n as usize).unwrap_or_default()
    }

    /// A document of format `id` for this file (`rom` when the id is
    /// unknown), its size said.
    pub fn doc(&self, id: &str) -> Doc {
        let fmt = registry::by_id(id).or_else(|| registry::by_id("rom")).expect("the game pack holds `rom`");
        fmt.doc(self.path).meta("size", util::size(self.size))
    }

    /// The file as what it plainly is, with `why` it is not shown as
    /// more: its text when it is text (still under the format `id` its
    /// name gave, as every named text opens), else the view any unknown
    /// binary gets.
    pub fn plain(&self, id: &str, why: String) -> Result<Doc, String> {
        let lead = &self.head[..self.head.len().min(256 * 1024)];
        if !lead.is_empty() && !lead.contains(&0) && std::str::from_utf8(&lead[..lead.len().min(4096)]).is_ok() {
            let text = util::decode(lead).0;
            let lines = text.lines().count();
            let doc = self.doc(id).body(Body::Text { text, lang: None, mono: true, lines });
            let doc = if self.size > lead.len() as u64 { doc.note("the first 256 KB of the text") } else { doc };
            return Ok(doc.note(why));
        }
        crate::bin::read(self.path, Some("bin")).map(|doc| doc.note(why))
    }

    /// The view of a file in which the reader of `id` found no header
    /// of its format: the bytes as they are, saying so.
    pub fn not_a(&self, id: &str) -> Doc {
        self.plain(id, unlike(id)).unwrap_or_else(|_| self.bytes_view(self.doc(id).note(unlike(id))))
    }

    /// `doc` with the file's first bytes as its body: the view of a file
    /// whose header said nothing.
    pub fn bytes_view(&self, doc: Doc) -> Doc {
        let shown = &self.head[..self.head.len().min(4096)];
        let lines = util::hexdump(shown, 0, 512);
        doc.body(Body::Hex { lines, start: 0, total: self.size }).note(if self.size > 4096 {
            "the first 4 KB of the file"
        } else {
            "the whole file"
        })
    }
}

/// `n` bytes of `b` at `at`, when they are all there.
pub(crate) fn get(b: &[u8], at: usize, n: usize) -> Option<&[u8]> {
    b.get(at..at.checked_add(n)?)
}

/// A little-endian number of `n` bytes (1 to 8) at `at`.
pub(crate) fn le(b: &[u8], at: usize, n: usize) -> Option<u64> {
    get(b, at, n.min(8)).map(|s| s.iter().rev().fold(0, |v, c| v << 8 | u64::from(*c)))
}

/// A big-endian number of `n` bytes (1 to 8) at `at`.
pub(crate) fn be(b: &[u8], at: usize, n: usize) -> Option<u64> {
    get(b, at, n.min(8)).map(|s| s.iter().fold(0, |v, c| v << 8 | u64::from(*c)))
}

/// A fixed text field as a person reads it: up to its first NUL, padding
/// trimmed, every byte that is no printable ASCII shown as `.`.
pub(crate) fn ascii(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    let s: String = b[..end].iter().map(|c| if (0x20..0x7f).contains(c) { char::from(*c) } else { '.' }).collect();
    s.trim().to_string()
}

/// Whether every byte is printable ASCII (a field that should be text).
pub(crate) fn printable(b: &[u8]) -> bool {
    b.iter().all(|c| (0x20..0x7f).contains(c))
}

/// Bytes as lowercase hex, no separators.
pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|c| format!("{c:02x}")).collect()
}

/// `valid` or `invalid`: what a verified check says.
pub(crate) fn valid(ok: bool) -> &'static str {
    if ok { "valid" } else { "invalid" }
}

/// A Shift-JIS field (up to its first NUL) as text, and whether all of
/// it could be read: ASCII, half-width katakana, and the double-byte
/// rows of punctuation, full-width Latin, hiragana and katakana are
/// decoded; a kanji (the table is too big to carry) reads as `〓`.
pub(crate) fn sjis(b: &[u8]) -> (String, bool) {
    // Row 0x81's punctuation from 0x40, as far as titles use it.
    const PUNCT: &str = "　、。，．・：；？！゛゜´｀¨＾￣＿ヽヾゝゞ〃仝々〆〇ー―‐／＼～∥｜…‥‘’“”（）〔〕［］｛｝〈〉《》「」『』【】＋－±×";
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    let (b, mut out, mut whole, mut i) = (&b[..end], String::new(), true, 0);
    while i < b.len() {
        let c = b[i];
        i += 1;
        match c {
            0x20..=0x7e => out.push(char::from(c)),
            0xa1..=0xdf => out.push(char::from_u32(0xff61 + u32::from(c - 0xa1)).unwrap_or('?')),
            0x81..=0x9f | 0xe0..=0xfc => {
                let Some(&t) = b.get(i) else {
                    whole = false;
                    break;
                };
                i += 1;
                let t32 = u32::from(t);
                let ch = match (c, t) {
                    (0x81, 0x40..=0x7e) => PUNCT.chars().nth(usize::from(t - 0x40)),
                    (0x81, 0x80) => Some('÷'),
                    (0x82, 0x4f..=0x58) => char::from_u32(0xff10 + t32 - 0x4f),
                    (0x82, 0x60..=0x79) => char::from_u32(0xff21 + t32 - 0x60),
                    (0x82, 0x81..=0x9a) => char::from_u32(0xff41 + t32 - 0x81),
                    (0x82, 0x9f..=0xf1) => char::from_u32(0x3041 + t32 - 0x9f),
                    (0x83, 0x40..=0x7e) => char::from_u32(0x30a1 + t32 - 0x40),
                    (0x83, 0x80..=0x96) => char::from_u32(0x30a1 + t32 - 0x41),
                    _ => None,
                };
                whole &= ch.is_some();
                out.push(ch.unwrap_or('〓'));
            }
            _ => {
                whole = false;
                out.push('.');
            }
        }
    }
    (out.trim().trim_matches('　').to_string(), whole)
}

/// UTF-16 code units (little-endian when `little`) up to the first NUL.
pub(crate) fn utf16(b: &[u8], little: bool) -> String {
    let unit = |c: &[u8; 2]| if little { u16::from_le_bytes(*c) } else { u16::from_be_bytes(*c) };
    let units = b.as_chunks::<2>().0.iter().map(unit);
    String::from_utf16_lossy(&units.take_while(|u| *u != 0).collect::<Vec<_>>()).trim().to_string()
}

/// The widest picture drawn from a file's own pixels, a side.
const SIDE_CAP: u32 = 4096;

/// Pixels a file carries (`w`×`h` RGBA) as a picture: a PNG `data:`
/// URL, each pixel drawn `scale` wide so a 16×16 icon is seen. `None`
/// when the pixels are not `w`×`h`, or past any screen.
pub(crate) fn picture(w: u32, h: u32, rgba: &[u8], scale: u32) -> Option<Body> {
    let scale = scale.max(1);
    let (ow, oh) = (w.checked_mul(scale)?, h.checked_mul(scale)?);
    if w == 0 || h == 0 || ow > SIDE_CAP || oh > SIDE_CAP || rgba.len() != (w as usize * h as usize).checked_mul(4)? {
        return None;
    }
    let img = image::RgbaImage::from_raw(w, h, rgba.to_vec())?;
    let img = if scale > 1 { image::imageops::resize(&img, ow, oh, image::imageops::FilterType::Nearest) } else { img };
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    Some(Body::Image { src: util::data_url("image/png", &png), width: ow, height: oh, frames: 1 })
}

/// The most of an embedded picture file shown as it is.
const EMBED_CAP: usize = 8 * 1024 * 1024;

/// A picture file a container carries (a PNG, JPEG, GIF or BMP: an
/// icon, a cover, a thumbnail), shown as it is: `None` when its own
/// header does not say its size.
pub(crate) fn embedded(bytes: &[u8]) -> Option<Body> {
    let mime = match bytes {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'B', b'M', ..] => "image/bmp",
        _ => return None,
    };
    if bytes.len() > EMBED_CAP {
        return None;
    }
    let (width, height) =
        image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
    Some(Body::Image { src: util::data_url(mime, bytes), width, height, frames: 1 })
}

/// A container's members as they are walked: the first [`MEMBER_CAP`]
/// kept, every one counted and summed.
#[derive(Default)]
pub(crate) struct Members {
    entries: Vec<Entry>,
    pub count: usize,
    pub size: u64,
}

impl Members {
    pub fn push(&mut self, name: impl Into<String>, size: u64, packed: u64, method: &str) {
        self.count += 1;
        self.size = self.size.saturating_add(size);
        if self.entries.len() < MEMBER_CAP {
            self.entries.push(Entry { name: name.into(), size, packed, method: method.into(), note: String::new() });
        }
    }

    /// `doc` with the listing as its body, the true count said (as
    /// `what`: `("lump", "lumps")`) and the cut noted.
    pub fn listed(self, doc: Doc, what: (&str, &str)) -> Doc {
        let doc = doc.meta(what.1, self.count.to_string());
        let doc = if self.count > self.entries.len() {
            doc.note(format!("{} of {} are listed", self.entries.len(), util::counted(self.count, what.0, what.1)))
        } else {
            doc
        };
        doc.body(Body::Archive { entries: self.entries, peek: None })
    }
}

/// A table body of `rows` (the first [`crate::schema::ROW_CAP`] kept,
/// the true count said).
pub(crate) fn table(columns: &[&str], mut rows: Vec<Vec<String>>) -> Body {
    let total = rows.len();
    rows.truncate(crate::schema::ROW_CAP);
    Body::Table { columns: columns.iter().map(|c| c.to_string()).collect(), rows, total, mono: false }
}

/// What tests share: a sample on disk, named by detection, read by the
/// family's reader.
#[cfg(test)]
pub(crate) mod probe {
    use crate::schema::Doc;

    /// The format detection names `bytes` under the file name `name`,
    /// and the document the reader makes of it.
    pub fn view(name: &str, bytes: &[u8]) -> (&'static str, Doc) {
        let p = crate::scratch::file(name, bytes);
        let id = crate::detect::detect(&p).expect("a file is detected").format.id;
        (id, super::read(&p, Some(id)).expect("the reader answers"))
    }

    /// A meta value of `doc` (empty when the key is not there).
    pub fn meta(doc: &Doc, k: &str) -> String {
        doc.meta.iter().find(|m| m.k == k).map(|m| m.v.clone()).unwrap_or_default()
    }

    /// A document as a test reads it: what was detected, the summary,
    /// every meta line and note, and the body's kind (with the rows of
    /// a small table, tree, listing or text).
    pub fn said(name: &str, bytes: &[u8]) -> String {
        use crate::schema::Body;
        let (id, doc) = view(name, bytes);
        let mut out = format!("[{id} -> {}] {}\n", doc.format, doc.summary);
        doc.meta.iter().for_each(|m| out.push_str(&format!("  {}: {}\n", m.k, m.v)));
        doc.notes.iter().for_each(|n| out.push_str(&format!("  ! {n}\n")));
        match &doc.body {
            Body::Table { columns, rows, total, .. } => {
                out.push_str(&format!("  table {total}: {}\n", columns.join(" | ")));
                rows.iter().take(40).for_each(|r| out.push_str(&format!("    {}\n", r.join(" | "))));
            }
            Body::Tree { nodes } => nodes
                .iter()
                .take(60)
                .for_each(|n| out.push_str(&format!("    {}{} = {}\n", "  ".repeat(n.depth), n.label, n.value))),
            Body::Archive { entries, peek } => {
                entries.iter().take(40).for_each(|e| {
                    out.push_str(&format!("    {} {} {} {}\n", e.name, e.size, e.packed, e.method));
                });
                if let Some(p) = peek {
                    out.push_str(&format!("  peek {}: {}\n", p.name, p.text));
                }
            }
            Body::Sections { sections } => sections
                .iter()
                .take(40)
                .for_each(|s| out.push_str(&format!("    {} @{} +{} {}\n", s.name, s.offset, s.size, s.note))),
            Body::Cards { cards } => cards.iter().take(20).for_each(|c| {
                out.push_str(&format!("    card {} | {} | {}\n", c.kind, c.title, c.lines.join(" / ")));
            }),
            Body::Text { text, .. } => out.push_str(&format!("  text:\n{text}\n")),
            Body::Image { width, height, .. } => out.push_str(&format!("  image {width}x{height}\n")),
            Body::Hex { .. } => out.push_str("  hex\n"),
            Body::None => out.push_str("  none\n"),
            other => out.push_str(&format!("  {other:?}\n")),
        }
        out
    }

    /// Every cut of `bytes` detected by this pack's rules and read under
    /// `name`: none may panic.
    pub fn cuts(name: &str, bytes: &[u8]) {
        let step = (bytes.len() / 97).max(1);
        for cut in (0..bytes.len()).step_by(step) {
            let (p, part) = (crate::scratch::file(name, &bytes[..cut]), &bytes[..cut]);
            // The pack's own rules over the cut (the whole detector runs
            // other packs' rules too: theirs to test).
            _ = super::magic(part);
            for core in ["zip", "gzip", "png", "xml", "json", "aiff", "wav", "txt", "ini", "rom", "exe", "iso"] {
                _ = super::refine(core, part);
            }
            if let Ok(text) = std::str::from_utf8(part) {
                _ = super::text(text);
            }
            // The reader of the full file's format, whatever the cut is.
            let whole = crate::detect::detect_name(bytes, name).format.id;
            _ = super::read(&p, Some(whole));
        }
    }

    /// The picture of a drawn body written to `VIEW_GAME_PNG_DIR/<name>.png`
    /// when that is set: how a person looks at what a test drew.
    pub fn keep_png(doc: &Doc, name: &str) {
        let (Some(dir), crate::schema::Body::Image { src, .. }) = (std::env::var_os("VIEW_GAME_PNG_DIR"), &doc.body)
        else {
            return;
        };
        let b64 = src.split_once("base64,").expect("a data URL").1;
        let ext = if src.contains("image/jpeg") { "jpg" } else { "png" };
        _ = std::fs::write(
            std::path::Path::new(&dir).join(format!("{name}.{ext}")),
            crate::util::unbase64(b64).unwrap(),
        );
    }

    /// The decoded pixels of a drawn body: width, height, RGBA.
    pub fn pixels(doc: &Doc) -> (u32, u32, Vec<u8>) {
        let crate::schema::Body::Image { src, .. } = &doc.body else { panic!("no picture: {:?}", doc.body) };
        let b64 = src.split_once("base64,").expect("a data URL").1;
        let img = image::load_from_memory(&crate::util::unbase64(b64).unwrap()).unwrap().to_rgba8();
        (img.width(), img.height(), img.into_raw())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_read_checked() {
        let b = [0x34, 0x12, 0xff];
        assert_eq!(le(&b, 0, 2), Some(0x1234));
        assert_eq!(be(&b, 0, 2), Some(0x3412));
        assert_eq!(le(&b, 2, 2), None);
        assert_eq!(get(&b, usize::MAX, 2), None);
        assert_eq!(ascii(b"  GAME \x01\0junk"), "GAME .");
        assert_eq!(hex(&b), "3412ff");
    }

    /// A name is a promise the bytes must keep: without its header a
    /// file is shown as the bytes (or the text) it is, never as an
    /// error and never with facts read out of noise.
    #[test]
    fn a_name_without_its_header_gives_way_to_the_bytes() {
        let noise: Vec<u8> = (0..70_000u32).map(|i| 0x80 | (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for name in [
            "a.dem",
            "a.pck",
            "a.psx",
            "a.cso",
            "a.chd",
            "a.nro",
            "a.nso",
            "a.xci",
            "a.t64",
            "a.g64",
            "a.d2s",
            "a.package",
            "a.bps",
            "a.ups",
            "a.aps",
            "a.gam",
            "a.wad",
            "a.bsp",
            "a.mpq",
            "a.esp",
            "a.xbe",
            "a.ips",
            "a.z5",
            "a.nbs",
            "a.wld",
            "a.pgn",
            "a.sgf",
            "a.pbn",
            "a.fen",
            "a.ldtk",
            "a.tmj",
            "a.gcm",
            "a.wbfs",
            "a.love",
            "a.mcworld",
            "a.rvz",
            "a.gcz",
            "a.self",
            "a.pbp",
            "a.nsp",
            "a.rpa",
            "a.uasset",
        ] {
            let file = crate::scratch::file(name, &noise);
            let id = crate::detect::detect(&file).unwrap().format.id;
            let doc = read(&file, Some(id)).unwrap_or_else(|e| panic!("{name}: an error page: {e}"));
            if crate::registry::by_id(id).is_some_and(|f| f.family == registry::Family::Game) {
                assert_eq!(doc.format, "bin", "{name} as {id}: {}", doc.summary);
                assert!(
                    doc.notes.iter().any(|n| n.contains("its bytes carry no such header")),
                    "{name}: {:?}",
                    doc.notes
                );
            }
        }
        // Words under a record's name are shown as words.
        let file = crate::scratch::file("notes.pgn", b"Call the club about Thursday.\n");
        let doc = read(&file, Some("pgn")).unwrap();
        assert!(matches!(&doc.body, Body::Text { text, .. } if text.starts_with("Call the club")), "{}", doc.summary);
        assert_eq!(doc.notes, ["not shown as Chess games (PGN): no game: no tag pairs and no moves"]);
    }

    /// Kana and full-width Latin are decoded; a kanji is said, not guessed.
    #[test]
    fn shift_jis_titles_read_as_far_as_the_table_goes() {
        assert_eq!(sjis(b"ABC\xb1\xb2\0zz"), ("ABCｱｲ".to_string(), true));
        assert_eq!(sjis(b"\x82\xa0\x83\x41\x82\x60\x81\x5b"), ("あアＡー".to_string(), true));
        assert_eq!(sjis(b"\x83\x80\x83\x7e"), ("ムミ".to_string(), true));
        assert_eq!(sjis(b"\x93\xfa"), ("〓".to_string(), false));
        assert_eq!(sjis(b"A\x82"), ("A".to_string(), false));
        assert_eq!(utf16(b"H\0i\0\0\0x\0", true), "Hi");
    }

    /// A drawn icon is a PNG of the file's own pixels, each one `scale` wide.
    #[test]
    fn pixels_become_a_scaled_picture() {
        let rgba = [255, 0, 0, 255, 0, 255, 0, 255];
        let doc = Doc::default().body(picture(2, 1, &rgba, 4).unwrap());
        let (w, h, px) = probe::pixels(&doc);
        assert_eq!((w, h), (8, 4));
        assert_eq!((&px[..4], &px[px.len() - 4..]), (&rgba[..4], &rgba[4..]));
        assert!(picture(2, 2, &rgba, 1).is_none());
        assert!(picture(4096, 1, &vec![0; 4096 * 4], 2).is_none());
        assert!(embedded(b"\x89PNG broken").is_none());
    }

    /// A long listing keeps its first members and its true count.
    #[test]
    fn a_listing_counts_past_its_cap() {
        let mut m = Members::default();
        (0..MEMBER_CAP + 5).for_each(|i| m.push(format!("f{i}"), 2, 2, "stored"));
        let doc = m.listed(Doc::default(), ("lump", "lumps"));
        assert_eq!(probe::meta(&doc, "lumps"), (MEMBER_CAP + 5).to_string());
        assert!(doc.notes[0].contains("20000 of 20005 lumps"), "{:?}", doc.notes);
    }

    /// A format no module answers still opens: its bytes, never a refusal.
    #[test]
    fn an_unknown_rom_shows_its_bytes() {
        let (id, doc) = probe::view("a.rom", &[0xffu8; 100]);
        assert_eq!(id, "rom");
        assert!(matches!(doc.body, Body::Hex { .. }));
        let p = crate::scratch::file("big.rom", [7u8; 64]);
        let src = Src::open(&p).unwrap();
        assert!(src.whole());
        assert_eq!(src.at(60, 4), Some(vec![7; 4]));
        assert_eq!(src.at(61, 4), None);
        assert_eq!(src.tail(200).len(), 64);
    }
}
