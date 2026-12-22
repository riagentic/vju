//! Fonts: the names, the style, the glyphs and what kind of font it is —
//! sfnt (TrueType, OpenType), its WOFF and WOFF2 wrappers, collections,
//! PostScript Type 1 and bare CFF. What the window's engine can set a sample in is
//! handed to it; what it cannot — or would set in another font, the
//! sample being Latin — is drawn here as a sheet of the font's own
//! glyphs. Every offset and length comes from the file and is checked: a
//! cut or hostile font reads as less, never as a panic.

use crate::cff::Cff;
use crate::font_draw::{self, Glyf, Glyph, Metrics};
use crate::registry;
use crate::schema::{Body, Doc};
use crate::sig::Hit;
use crate::type1::{self, Type1};
use crate::util;
use std::borrow::Cow;
use std::path::Path;

type Tag = [u8; 4];

/// The tables listed from one font, the faces from one collection, the
/// records walked in one `name` table, the axes and instances of one
/// `fvar`, the characters walked in one `cmap`.
const MAX_TABLES: usize = 128;
const MAX_FACES: usize = 64;
const MAX_NAMES: usize = 4096;
const MAX_AXES: usize = 64;
const MAX_INSTANCES: usize = 64;
const CMAP_CAP: usize = 300_000;
/// The most one WOFF table inflates to, whatever its header claims.
const TABLE_CAP: usize = 16 * 1024 * 1024;
/// The most bytes of one name read, and of a Type 1 font's cleartext.
const NAME_CAP: usize = 2048;
const TYPE1_CAP: usize = 64 * 1024;
/// The most chars a list takes in one line of metadata.
const LIST_CAP: usize = 340;

/// The largest font handed to the window to draw: it travels whole, as a
/// `data:` URL, in the answer.
const DRAW_CAP: usize = 32 * 1024 * 1024;

/// The sentence a sample line is set in, when the font has its letters.
const PANGRAM: &str = "The quick brown fox jumps over the lazy dog";

/// How a font is shown.
#[derive(Debug, Default)]
enum Draw {
    /// Its names alone: the engine cannot load it and no outline was read.
    #[default]
    No,
    /// By the window's engine, from the file as it is.
    File,
    /// As a sheet drawn here: the SVG, its width and height.
    Sheet(String, u32, u32),
}

/// What a font answers: its body's fields, its metadata, what to note,
/// and how it is shown.
#[derive(Debug, Default)]
struct Face {
    pub families: Vec<String>,
    pub style: String,
    pub glyphs: u32,
    pub upem: u16,
    pub meta: Vec<(String, String)>,
    pub notes: Vec<String>,
    pub draw: Draw,
}

/// By signature, when no core signature matched (see `sig/sec.rs`).
pub(crate) fn sig_magic(head: &[u8]) -> Option<Hit> {
    // A PostScript font whose program is binary: not text to the core.
    if head.starts_with(b"%!PS-AdobeFont") || head.starts_with(b"%!FontType1") {
        return Some(("pfb", "PostScript font header"));
    }
    // A bare CFF has no magic: its header, then indexes that all agree
    // and a top dictionary that points at charstrings.
    if matches!(head, [1, 0, 4..=8, 1..=4, ..] | [2, 0, 5..=8, ..]) && Cff::parse(head).is_some_and(|f| f.count() > 0) {
        return Some(("cff", "CFF header and indexes"));
    }
    None
}

/// A closer look at what the core named `id`.
pub(crate) fn sig_refine(id: &str, head: &[u8]) -> Option<Hit> {
    (id == "ps" && head.starts_with(b"%!FontType1")).then_some(("pfb", "PostScript font header"))
}

/// A text file with no core lead: none of these fonts is one.
pub(crate) fn sig_text(_text: &str) -> Option<(Hit, bool)> {
    None
}

/// Read a font's tables and the names inside `name`.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("ttf").unwrap());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let bytes = crate::read_unmarked(path)?;
    // A bitmap font or a font's description is read by its own module.
    if let Some(doc) = crate::bitmapfont::read(fmt, path, &bytes) {
        return Ok(doc);
    }
    if bytes.len() < 12 {
        return Err("too short to be a font".into());
    }
    let face = parse(&bytes, fmt.id);
    let glyphs = if face.glyphs > 0 { format!("{} glyphs", face.glyphs) } else { String::new() };
    let summary = Some(line(&[face.families.join(", "), face.style.clone(), glyphs])).filter(|s| !s.is_empty());
    let summary = summary.unwrap_or_else(|| fmt.label().to_string());
    let mut doc = fmt.doc(path).meta("size", util::size(size)).summary(summary);
    for (k, v) in face.meta {
        doc = doc.meta(k, v);
    }
    for n in face.notes {
        doc = doc.note(n);
    }
    // The window's page takes a font from a `data:` URL alone (its file
    // route serves pictures and media, its policy no font by address).
    let font = |doc: Doc, bytes: &[u8], mime: &str| -> (Doc, String) {
        if bytes.len() > DRAW_CAP {
            let why = format!("the font is larger than {}: its sample is not drawn", util::size(DRAW_CAP as u64));
            (doc.note(why), String::new())
        } else {
            (doc, util::data_url(mime, bytes))
        }
    };
    let (doc, src) = match face.draw {
        Draw::Sheet(svg, width, height) => {
            let src = util::data_url("image/svg+xml", svg.as_bytes());
            return Ok(doc.body(Body::Image { src, width, height, frames: 1 }));
        }
        Draw::No => (doc, String::new()),
        Draw::File => {
            let mime = doc.mime.clone();
            font(doc, &bytes, &mime)
        }
    };
    Ok(doc.body(Body::Font { families: face.families, style: face.style, glyphs: face.glyphs, upem: face.upem, src }))
}

/// The parts that are known, as one line: `Family · Style · N glyphs`.
fn line(parts: &[String]) -> String {
    parts.iter().filter(|p| !p.is_empty()).map(|p| &**p).collect::<Vec<_>>().join(" · ")
}

/// `items` as one line of at most [`LIST_CAP`] chars: what fits, then
/// how many more there are.
fn listed(items: &[String]) -> String {
    let mut out = String::new();
    for (i, item) in items.iter().enumerate() {
        if out.len() + item.len() + 2 > LIST_CAP {
            return format!("{out} … and {} more", items.len() - i);
        }
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(item);
    }
    out
}

/// The font in `bytes`, by its first bytes — and, where bytes say too
/// little (an XML dump, a bare CFF), by the format `id` it was named.
fn parse(bytes: &[u8], id: &str) -> Face {
    match bytes.get(..4).unwrap_or(&[]) {
        b"ttcf" => collection(bytes),
        b"wOFF" => wrapped(bytes, describe(&woff(bytes), true)),
        b"wOF2" => woff2_face(bytes),
        [0x80, 1, ..] | [b'%', b'!', ..] => type1(bytes),
        [0, 1, 0, 0] | b"OTTO" | b"true" | b"typ1" => sfnt_face(bytes),
        _ if id == "cff" || sig_magic(bytes).is_some_and(|h| h.0 == "cff") => bare_cff(bytes),
        _ => sfnt_face(bytes),
    }
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn i16_at(b: &[u8], at: usize) -> Option<i16> {
    be16(b, at).map(|v| v as i16)
}

/// `len` bytes of `b` from `off`, or as many as the file still holds.
fn slice(b: &[u8], off: usize, len: usize) -> &[u8] {
    let rest = b.get(off..).unwrap_or(&[]);
    &rest[..len.min(rest.len())]
}

/// A 16.16 fixed-point number, at most two decimals, no trailing zeros.
fn fixed(b: &[u8], at: usize) -> Option<String> {
    let v = format!("{:.2}", f64::from(be32(b, at)? as i32) / 65536.0);
    Some(v.trim_end_matches('0').trim_end_matches('.').to_string())
}

/// One table of a font: its tag and its bytes as the file holds them —
/// `orig` is the size they inflate to when the file (WOFF) deflated them.
struct Table<'a> {
    tag: Tag,
    raw: &'a [u8],
    orig: Option<usize>,
}

/// The bytes of the first table tagged `tag`, inflated (to at most
/// [`TABLE_CAP`]) if they were packed: empty when the font has none.
fn table<'a>(tables: &[Table<'a>], tag: &Tag) -> Cow<'a, [u8]> {
    use std::io::Read as _;
    match tables.iter().find(|t| &t.tag == tag) {
        None => Cow::Borrowed(&[]),
        Some(Table { raw, orig: None, .. }) => Cow::Borrowed(raw),
        Some(Table { raw, orig: Some(orig), .. }) => {
            let mut out = Vec::new();
            // A stream cut short still gave its head: what was read stands.
            _ = flate2::read::ZlibDecoder::new(*raw).take((*orig).min(TABLE_CAP) as u64).read_to_end(&mut out);
            Cow::Owned(out)
        }
    }
}

/// The tables of the sfnt whose offset table starts at `at`: 16 bytes
/// each (tag, checksum, offset, length), the offsets from the file's start.
fn sfnt(bytes: &[u8], at: usize) -> Vec<Table<'_>> {
    let count = be16(bytes, at.saturating_add(4)).unwrap_or(0) as usize;
    let dir = bytes.get(at.saturating_add(12)..).unwrap_or(&[]);
    dir.as_chunks::<16>()
        .0
        .iter()
        .take(count.min(MAX_TABLES))
        .map(|r| Table {
            tag: [r[0], r[1], r[2], r[3]],
            raw: slice(bytes, be32(r, 8).unwrap_or(0) as usize, be32(r, 12).unwrap_or(0) as usize),
            orig: None,
        })
        .collect()
}

/// The sfnt at the start of `bytes`, in full: set by the window's
/// engine from the file — or shown as a sheet of its own glyphs when it
/// has no Latin letters to set the window's sample in.
fn sfnt_face(bytes: &[u8]) -> Face {
    let mut face = describe(&sfnt(bytes, 0), true);
    if matches!(face.draw, Draw::No) {
        face.draw = Draw::File;
    }
    face
}

/// A WOFF's tables: 20 bytes each (tag, offset, compLength, origLength,
/// origChecksum) after the 44-byte header; a table shorter than its
/// original length is zlib-deflated.
fn woff(bytes: &[u8]) -> Vec<Table<'_>> {
    let count = be16(bytes, 12).unwrap_or(0) as usize;
    let dir = bytes.get(44..).unwrap_or(&[]);
    dir.as_chunks::<20>()
        .0
        .iter()
        .take(count.min(MAX_TABLES))
        .map(|r| {
            let (comp, orig) = (be32(r, 8).unwrap_or(0) as usize, be32(r, 12).unwrap_or(0) as usize);
            Table {
                tag: [r[0], r[1], r[2], r[3]],
                raw: slice(bytes, be32(r, 4).unwrap_or(0) as usize, comp),
                orig: (comp < orig).then_some(orig),
            }
        })
        .collect()
}

/// The tags a WOFF2 directory names by number instead of spelling out.
const WOFF2_TAGS: &[u8; 252] =
    b"cmapheadhheahmtxmaxpnameOS/2postcvt fpgmglyflocaprepCFF VORGEBDTEBLCgasphdmxkernLTSHPCLT\
VDMXvheavmtxBASEGDEFGPOSGSUBEBSCJSTFMATHCBDTCBLCCOLRCPALSVG sbixacntavarbdatblocbslncvarfdscfeatfmtxfvargvarhsty\
justlcarmortmorxopbdproptrakZapfSilfGlatGlocFeatSill";

/// A UIntBase128 at `*at`, which moves past it: at most five bytes, the
/// last without its top bit.
fn base128(b: &[u8], at: &mut usize) -> Option<usize> {
    let mut v = 0u64;
    for _ in 0..5 {
        let x = *b.get(*at)?;
        *at += 1;
        v = v << 7 | u64::from(x & 0x7f);
        if x & 0x80 == 0 {
            return usize::try_from(v).ok();
        }
    }
    None
}

/// A 255UInt16 at `*at`, which moves past it.
fn short255(b: &[u8], at: &mut usize) -> Option<usize> {
    let code = usize::from(*b.get(*at)?);
    *at += 1;
    let more = match code {
        253 => 2,
        254 | 255 => 1,
        _ => return Some(code),
    };
    let v = if more == 2 { usize::from(be16(b, *at)?) } else { usize::from(*b.get(*at)?) };
    *at += more;
    Some(match code {
        255 => v + 253,
        254 => v + 506,
        _ => v,
    })
}

/// A WOFF2's table directory (after the 48-byte header) — each table's
/// tag, its length in the unpacked stream and whether it is transformed
/// there (a `glyf`, `loca` or `hmtx` rewritten to pack better: not the
/// table's own bytes) — and where the directory ends. An entry is a
/// flags byte holding a known tag's number (63: the tag follows), then
/// the lengths as UIntBase128.
fn woff2(bytes: &[u8]) -> (Vec<(Tag, usize, bool)>, usize) {
    let count = be16(bytes, 12).unwrap_or(0) as usize;
    let mut at = 48;
    let mut out = Vec::new();
    for _ in 0..count.min(MAX_TABLES) {
        let Some(&flags) = bytes.get(at) else { break };
        let known = usize::from(flags & 63);
        let Some(tag) =
            slice(if known == 63 { bytes } else { WOFF2_TAGS }, if known == 63 { at + 1 } else { known * 4 }, 4)
                .try_into()
                .ok()
        else {
            break;
        };
        let mut next = at + if known == 63 { 5 } else { 1 };
        // origLength, then transformLength when the table is transformed:
        // `glyf` and `loca` are at version 0, every other at any but 0.
        let transformed = (flags >> 6 == 0) == matches!(&tag, b"glyf" | b"loca");
        let Some(mut len) = base128(bytes, &mut next) else { break };
        if transformed {
            let Some(packed) = base128(bytes, &mut next) else { break };
            len = packed;
        }
        at = next;
        out.push((tag, len, transformed));
    }
    (out, at)
}

/// A WOFF2: its tables unpacked from their one Brotli stream and read
/// as the font they are; a stream that does not unpack still names its
/// tables. The window's engine draws it from the file either way.
fn woff2_face(bytes: &[u8]) -> Face {
    let (dir, mut at) = woff2(bytes);
    // A collection lists each font's tables by their number in the
    // directory: the first font's are the ones read.
    let mut first: Option<Vec<usize>> = None;
    let mut fonts = 0;
    if bytes.get(4..8) == Some(b"ttcf") {
        let mut walk = || -> Option<()> {
            at = at.checked_add(4)?;
            fonts = short255(bytes, &mut at)?;
            for i in 0..fonts.min(4096) {
                let tables = short255(bytes, &mut at)?;
                at = at.checked_add(4)?;
                let mut mine = Vec::new();
                for _ in 0..tables.min(MAX_TABLES) {
                    mine.push(short255(bytes, &mut at)?);
                }
                if i == 0 {
                    first = Some(mine);
                }
            }
            Some(())
        };
        if walk().is_none() {
            first = None;
        }
    }
    let packed = slice(bytes, at, be32(bytes, 20).unwrap_or(0) as usize);
    let (data, failed) = match crate::codec::unbrotli(packed) {
        Ok(data) => (data, None),
        Err(why) => (Vec::new(), Some(why)),
    };
    let mut off = 0usize;
    let all: Vec<Table> = dir
        .iter()
        .map(|(tag, len, transformed)| {
            let raw = if *transformed { &[][..] } else { slice(&data, off, *len) };
            off = off.saturating_add(*len);
            Table { tag: *tag, raw, orig: None }
        })
        .collect();
    let tables: Vec<Table> = match &first {
        Some(mine) => mine.iter().filter_map(|i| all.get(*i)).map(|t| Table { ..*t }).collect(),
        None => all,
    };
    let mut face = wrapped(bytes, describe(&tables, true));
    if fonts > 0 {
        face.meta.insert(0, ("fonts in the collection".into(), fonts.to_string()));
    }
    if let Some(why) = failed {
        face.notes.push(format!("its Brotli stream does not unpack ({why}): only its table names are read"));
    }
    face
}

/// A WOFF or WOFF2: what its header says of the font inside, before
/// that font's own lines.
fn wrapped(bytes: &[u8], mut face: Face) -> Face {
    let flavor = match bytes.get(4..8).unwrap_or(&[]) {
        [0, 1, 0, 0] | b"true" => "TrueType".to_string(),
        b"OTTO" => "OpenType (CFF)".to_string(),
        b"ttcf" => "collection".to_string(),
        other => String::from_utf8_lossy(other).into_owned(),
    };
    let mut meta = vec![("flavor".to_string(), flavor)];
    if let Some(n) = be32(bytes, 16) {
        meta.push(("unpacked size".into(), util::size(u64::from(n))));
    }
    face.meta.splice(0..0, meta);
    // The engine sets the sample: a sheet is drawn only for a font
    // without the sample's letters.
    if matches!(face.draw, Draw::No) {
        face.draw = Draw::File;
    }
    face
}

/// A collection: each font's family, style and glyph count (the first
/// [`MAX_FACES`]), then the first font in full — the one the body shows.
fn collection(bytes: &[u8]) -> Face {
    let count = be32(bytes, 8).unwrap_or(0) as usize;
    let mut faces = (0..count.min(MAX_FACES))
        .map_while(|i| be32(bytes, 12 + i * 4))
        .map(|at| describe(&sfnt(bytes, at as usize), false));
    let mut first = faces.next().unwrap_or_default();
    let line = |f: &Face| {
        let glyphs = if f.glyphs > 0 { format!("{} glyphs", f.glyphs) } else { String::new() };
        line(&[f.families.join(", "), f.style.clone(), glyphs])
    };
    let mut meta = vec![("fonts in the collection".to_string(), count.to_string()), ("font 1".into(), line(&first))];
    meta.extend(faces.enumerate().map(|(i, f)| (format!("font {}", i + 2), line(&f))));
    first.meta.splice(0..0, meta);
    if count > MAX_FACES {
        first.notes.push(format!("the first {MAX_FACES} fonts of the collection are listed"));
    }
    first.draw = Draw::File;
    first
}

/// The `name` table's strings as (id, text), the best record of each id
/// first: Windows US English, Windows English, Unicode, Macintosh
/// English, then whatever else the font names itself in.
fn names(t: &[u8]) -> Vec<(u16, String)> {
    let count = be16(t, 2).unwrap_or(0) as usize;
    let strings = be16(t, 4).unwrap_or(0) as usize;
    let mut out: Vec<(u8, u16, String)> = t
        .get(6..)
        .unwrap_or(&[])
        .as_chunks::<12>()
        .0
        .iter()
        .take(count.min(MAX_NAMES))
        .filter_map(|r| {
            let (platform, lang, id) = (be16(r, 0)?, be16(r, 4)?, be16(r, 6)?);
            let raw = slice(t, strings + be16(r, 10)? as usize, (be16(r, 8)? as usize).min(NAME_CAP));
            let text = if matches!(platform, 0 | 3) {
                let units = raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]]));
                char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
            } else {
                // Mac Roman: its ASCII half is what names are written in.
                raw.iter()
                    .map(|b| if b.is_ascii() { *b as char } else { char::REPLACEMENT_CHARACTER })
                    .collect::<String>()
            };
            let rank = match (platform, lang) {
                (3, 0x409) => 0,
                (3, l) if l & 0x3ff == 9 => 1,
                (0, _) => 2,
                (1, 0) => 3,
                _ => 4,
            };
            let text = text.trim();
            (!text.is_empty()).then(|| (rank, id, text.to_string()))
        })
        .collect();
    out.sort_by_key(|n| n.0);
    out.into_iter().map(|(_, id, text)| (id, text)).collect()
}

/// What a `cmap` maps: (character, glyph) pairs in character order, at
/// most [`CMAP_CAP`] of them, and whether the characters are Unicode
/// (a symbol font's are private codes, an old Mac font's Mac Roman).
/// The widest Unicode subtable is the one read; formats 0, 4, 6, 12 and 13.
fn cmap(t: &[u8]) -> (Vec<(u32, u32)>, bool) {
    let subs = t.get(4..).unwrap_or(&[]).as_chunks::<8>().0.iter().take(usize::from(be16(t, 2).unwrap_or(0)).min(64));
    let best = subs
        .filter_map(|r| {
            let (platform, encoding) = (be16(r, 0)?, be16(r, 2)?);
            let s = t.get(be32(r, 4)? as usize..)?;
            let format = be16(s, 0)?;
            if !matches!(format, 0 | 4 | 6 | 12 | 13) {
                return None;
            }
            let rank = match (platform, encoding) {
                (3, 10) | (0, 4 | 6) => 0,
                (3, 1) | (0, _) => 1,
                (3, 0) => 2,
                _ => 3,
            };
            Some((rank, s, format))
        })
        .min_by_key(|s| s.0);
    let Some((rank, s, format)) = best else { return (Vec::new(), true) };
    let mut out: Vec<(u32, u32)> = Vec::new();
    let mut push = |c: u32, g: u32| {
        if g != 0 && out.len() < CMAP_CAP {
            out.push((c, g));
        }
        out.len() < CMAP_CAP
    };
    match format {
        0 => {
            for (c, g) in slice(s, 6, 256).iter().enumerate() {
                push(c as u32, u32::from(*g));
            }
        }
        4 => {
            let segs = usize::from(be16(s, 6).unwrap_or(0)) / 2;
            let word = |at: usize, i: usize| be16(s, at + i * 2).map(u32::from);
            'segs: for i in 0..segs {
                let (Some(end), Some(start), Some(delta), Some(ro)) =
                    (word(14, i), word(16 + segs * 2, i), word(16 + segs * 4, i), word(16 + segs * 6, i))
                else {
                    break;
                };
                if start > end || start == 0xFFFF {
                    continue;
                }
                for c in start..=end.min(0xFFFE) {
                    let g = if ro == 0 {
                        (c + delta) & 0xFFFF
                    } else {
                        let at = 16 + segs * 6 + i * 2 + ro as usize + (c - start) as usize * 2;
                        match be16(s, at) {
                            Some(0) | None => 0,
                            Some(g) => (u32::from(g) + delta) & 0xFFFF,
                        }
                    };
                    if !push(c, g) {
                        break 'segs;
                    }
                }
            }
        }
        6 => {
            let first = u32::from(be16(s, 6).unwrap_or(0));
            let glyphs = slice(s, 10, usize::from(be16(s, 8).unwrap_or(0)) * 2);
            for (i, g) in glyphs.as_chunks::<2>().0.iter().enumerate() {
                push(first + i as u32, u32::from(u16::from_be_bytes(*g)));
            }
        }
        _ => {
            let groups = s.get(16..).unwrap_or(&[]).as_chunks::<12>().0.iter();
            'groups: for g in groups.take(be32(s, 12).unwrap_or(0) as usize) {
                let (start, end, glyph) = (be32(g, 0).unwrap_or(0), be32(g, 4).unwrap_or(0), be32(g, 8).unwrap_or(0));
                if start > end || end > 0x10FFFF {
                    continue;
                }
                for c in start..=end {
                    // Format 13 gives every character of a group one glyph.
                    if !push(c, if format == 13 { glyph } else { glyph.saturating_add(c - start) }) {
                        break 'groups;
                    }
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup_by_key(|p| p.0);
    (out, rank < 2)
}

/// Unicode's blocks a font is likely to cover: first, last, name.
const BLOCKS: &[(u32, u32, &str)] = &[
    (0x20, 0x7F, "Basic Latin"),
    (0xA0, 0xFF, "Latin-1 Supplement"),
    (0x100, 0x17F, "Latin Extended-A"),
    (0x180, 0x24F, "Latin Extended-B"),
    (0x250, 0x2AF, "IPA Extensions"),
    (0x2B0, 0x2FF, "Spacing Modifier Letters"),
    (0x300, 0x36F, "Combining Diacritical Marks"),
    (0x370, 0x3FF, "Greek and Coptic"),
    (0x400, 0x4FF, "Cyrillic"),
    (0x500, 0x52F, "Cyrillic Supplement"),
    (0x530, 0x58F, "Armenian"),
    (0x590, 0x5FF, "Hebrew"),
    (0x600, 0x6FF, "Arabic"),
    (0x700, 0x74F, "Syriac"),
    (0x750, 0x77F, "Arabic Supplement"),
    (0x780, 0x7BF, "Thaana"),
    (0x7C0, 0x7FF, "NKo"),
    (0x900, 0x97F, "Devanagari"),
    (0x980, 0x9FF, "Bengali"),
    (0xA00, 0xA7F, "Gurmukhi"),
    (0xA80, 0xAFF, "Gujarati"),
    (0xB00, 0xB7F, "Oriya"),
    (0xB80, 0xBFF, "Tamil"),
    (0xC00, 0xC7F, "Telugu"),
    (0xC80, 0xCFF, "Kannada"),
    (0xD00, 0xD7F, "Malayalam"),
    (0xD80, 0xDFF, "Sinhala"),
    (0xE00, 0xE7F, "Thai"),
    (0xE80, 0xEFF, "Lao"),
    (0xF00, 0xFFF, "Tibetan"),
    (0x1000, 0x109F, "Myanmar"),
    (0x10A0, 0x10FF, "Georgian"),
    (0x1100, 0x11FF, "Hangul Jamo"),
    (0x1200, 0x137F, "Ethiopic"),
    (0x13A0, 0x13FF, "Cherokee"),
    (0x1400, 0x167F, "Canadian Aboriginal Syllabics"),
    (0x1680, 0x169F, "Ogham"),
    (0x16A0, 0x16FF, "Runic"),
    (0x1780, 0x17FF, "Khmer"),
    (0x1800, 0x18AF, "Mongolian"),
    (0x1D00, 0x1DBF, "Phonetic Extensions"),
    (0x1E00, 0x1EFF, "Latin Extended Additional"),
    (0x1F00, 0x1FFF, "Greek Extended"),
    (0x2000, 0x206F, "General Punctuation"),
    (0x2070, 0x209F, "Superscripts and Subscripts"),
    (0x20A0, 0x20CF, "Currency Symbols"),
    (0x20D0, 0x20FF, "Combining Marks for Symbols"),
    (0x2100, 0x214F, "Letterlike Symbols"),
    (0x2150, 0x218F, "Number Forms"),
    (0x2190, 0x21FF, "Arrows"),
    (0x2200, 0x22FF, "Mathematical Operators"),
    (0x2300, 0x23FF, "Miscellaneous Technical"),
    (0x2400, 0x243F, "Control Pictures"),
    (0x2460, 0x24FF, "Enclosed Alphanumerics"),
    (0x2500, 0x257F, "Box Drawing"),
    (0x2580, 0x259F, "Block Elements"),
    (0x25A0, 0x25FF, "Geometric Shapes"),
    (0x2600, 0x26FF, "Miscellaneous Symbols"),
    (0x2700, 0x27BF, "Dingbats"),
    (0x27C0, 0x27EF, "Miscellaneous Mathematical Symbols-A"),
    (0x27F0, 0x27FF, "Supplemental Arrows-A"),
    (0x2800, 0x28FF, "Braille Patterns"),
    (0x2900, 0x297F, "Supplemental Arrows-B"),
    (0x2980, 0x29FF, "Miscellaneous Mathematical Symbols-B"),
    (0x2A00, 0x2AFF, "Supplemental Mathematical Operators"),
    (0x2B00, 0x2BFF, "Miscellaneous Symbols and Arrows"),
    (0x2C60, 0x2C7F, "Latin Extended-C"),
    (0x2D30, 0x2D7F, "Tifinagh"),
    (0x2DE0, 0x2DFF, "Cyrillic Extended-A"),
    (0x2E00, 0x2E7F, "Supplemental Punctuation"),
    (0x2E80, 0x2FDF, "CJK Radicals"),
    (0x3000, 0x303F, "CJK Symbols and Punctuation"),
    (0x3040, 0x309F, "Hiragana"),
    (0x30A0, 0x30FF, "Katakana"),
    (0x3100, 0x312F, "Bopomofo"),
    (0x3130, 0x318F, "Hangul Compatibility Jamo"),
    (0x3200, 0x32FF, "Enclosed CJK Letters and Months"),
    (0x3300, 0x33FF, "CJK Compatibility"),
    (0x3400, 0x4DBF, "CJK Unified Ideographs Extension A"),
    (0x4E00, 0x9FFF, "CJK Unified Ideographs"),
    (0xA000, 0xA4CF, "Yi"),
    (0xA640, 0xA69F, "Cyrillic Extended-B"),
    (0xA720, 0xA7FF, "Latin Extended-D"),
    (0xAC00, 0xD7AF, "Hangul Syllables"),
    (0xE000, 0xF8FF, "Private Use Area"),
    (0xF900, 0xFAFF, "CJK Compatibility Ideographs"),
    (0xFB00, 0xFB4F, "Alphabetic Presentation Forms"),
    (0xFB50, 0xFDFF, "Arabic Presentation Forms-A"),
    (0xFE20, 0xFE2F, "Combining Half Marks"),
    (0xFE30, 0xFE4F, "CJK Compatibility Forms"),
    (0xFE70, 0xFEFF, "Arabic Presentation Forms-B"),
    (0xFF00, 0xFFEF, "Halfwidth and Fullwidth Forms"),
    (0x10000, 0x1007F, "Linear B Syllabary"),
    (0x10330, 0x1034F, "Gothic"),
    (0x12000, 0x123FF, "Cuneiform"),
    (0x13000, 0x1342F, "Egyptian Hieroglyphs"),
    (0x1D100, 0x1D1FF, "Musical Symbols"),
    (0x1D400, 0x1D7FF, "Mathematical Alphanumeric Symbols"),
    (0x1F000, 0x1F02F, "Mahjong Tiles"),
    (0x1F0A0, 0x1F0FF, "Playing Cards"),
    (0x1F100, 0x1F1FF, "Enclosed Alphanumeric Supplement"),
    (0x1F300, 0x1F5FF, "Miscellaneous Symbols and Pictographs"),
    (0x1F600, 0x1F64F, "Emoticons"),
    (0x1F650, 0x1F67F, "Ornamental Dingbats"),
    (0x1F680, 0x1F6FF, "Transport and Map Symbols"),
    (0x1F700, 0x1F77F, "Alchemical Symbols"),
    (0x1F780, 0x1F7FF, "Geometric Shapes Extended"),
    (0x1F800, 0x1F8FF, "Supplemental Arrows-C"),
    (0x1F900, 0x1F9FF, "Supplemental Symbols and Pictographs"),
    (0x1FA70, 0x1FAFF, "Symbols and Pictographs Extended-A"),
    (0x20000, 0x2A6DF, "CJK Unified Ideographs Extension B"),
    (0x2A700, 0x2EBEF, "CJK Unified Ideographs Extensions C–F"),
    (0xF0000, 0x10FFFF, "Supplementary Private Use"),
];

/// The blocks `chars` (in order) fall in, each with how many of its
/// characters are mapped: `Basic Latin 95`, … and what is in no block
/// listed here as `other`.
fn coverage(chars: &[(u32, u32)]) -> Vec<String> {
    let mut counts = vec![0usize; BLOCKS.len() + 1];
    let mut block = 0;
    for (c, _) in chars {
        while block < BLOCKS.len() && *c > BLOCKS[block].1 {
            block += 1;
        }
        let known = block < BLOCKS.len() && *c >= BLOCKS[block].0;
        counts[if known { block } else { BLOCKS.len() }] += 1;
    }
    let name = |i: usize| BLOCKS.get(i).map_or("other", |b| b.2);
    counts.iter().enumerate().filter(|(_, n)| **n > 0).map(|(i, n)| format!("{} {n}", name(i))).collect()
}

/// The script and feature tags of a `GSUB` or `GPOS` table, each once,
/// in the table's order.
fn layout(t: &[u8]) -> (Vec<Tag>, Vec<Tag>) {
    let tags = |at: Option<u16>| -> Vec<Tag> {
        let list = at.and_then(|at| t.get(usize::from(at)..)).unwrap_or(&[]);
        let records = list.get(2..).unwrap_or(&[]).as_chunks::<6>().0.iter();
        let mut out: Vec<Tag> = Vec::new();
        for r in records.take(usize::from(be16(list, 0).unwrap_or(0)).min(2048)) {
            let tag = [r[0], r[1], r[2], r[3]];
            if !out.contains(&tag) && out.len() < 256 {
                out.push(tag);
            }
        }
        out
    };
    (tags(be16(t, 4)), tags(be16(t, 6)))
}

/// What a feature tag does, for the ones people meet.
fn feature_name(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "liga" => "ligatures",
        "dlig" => "discretionary ligatures",
        "hlig" => "historical ligatures",
        "clig" => "contextual ligatures",
        "rlig" => "required ligatures",
        "calt" => "contextual alternates",
        "salt" => "stylistic alternates",
        "swsh" => "swashes",
        "smcp" => "small capitals",
        "c2sc" => "capitals to small capitals",
        "pcap" => "petite capitals",
        "case" => "case-sensitive forms",
        "cpsp" => "capital spacing",
        "kern" => "kerning",
        "mark" => "mark positioning",
        "mkmk" => "mark-to-mark positioning",
        "curs" => "cursive attachment",
        "ccmp" => "glyph composition",
        "locl" => "localized forms",
        "frac" => "fractions",
        "numr" => "numerators",
        "dnom" => "denominators",
        "sups" => "superscript",
        "subs" => "subscript",
        "sinf" => "scientific inferiors",
        "ordn" => "ordinals",
        "lnum" => "lining figures",
        "onum" => "old-style figures",
        "pnum" => "proportional figures",
        "tnum" => "tabular figures",
        "zero" => "slashed zero",
        "hist" => "historical forms",
        "titl" => "titling",
        "aalt" => "access all alternates",
        "init" => "initial forms",
        "medi" => "medial forms",
        "fina" => "final forms",
        "isol" => "isolated forms",
        "vert" => "vertical writing",
        "vrt2" => "vertical alternates and rotation",
        "rvrn" => "required variation alternates",
        "size" => "optical size",
        "ornm" => "ornaments",
        "nalt" => "alternate annotation forms",
        "dist" => "distances",
        "abvm" => "above-base mark positioning",
        "blwm" => "below-base mark positioning",
        "abvs" => "above-base substitutions",
        "blws" => "below-base substitutions",
        "pres" => "pre-base substitutions",
        "psts" => "post-base substitutions",
        "akhn" => "akhands",
        "half" => "half forms",
        "nukt" => "nukta forms",
        "rphf" => "reph forms",
        "haln" => "halant forms",
        "jp78" | "jp83" | "jp90" | "jp04" => "JIS forms",
        "fwid" => "full widths",
        "hwid" => "half widths",
        "pwid" => "proportional widths",
        "palt" => "proportional alternate widths",
        "ruby" => "ruby notation forms",
        _ => return None,
    })
}

/// The script a script tag names.
fn script_name(tag: &str) -> Option<&'static str> {
    Some(match tag.trim() {
        "DFLT" => "default",
        "latn" => "Latin",
        "grek" => "Greek",
        "cyrl" => "Cyrillic",
        "armn" => "Armenian",
        "hebr" => "Hebrew",
        "arab" => "Arabic",
        "syrc" => "Syriac",
        "thaa" => "Thaana",
        "nko" => "NKo",
        "deva" | "dev2" => "Devanagari",
        "beng" | "bng2" => "Bengali",
        "guru" | "gur2" => "Gurmukhi",
        "gujr" | "gjr2" => "Gujarati",
        "orya" | "ory2" => "Oriya",
        "taml" | "tml2" => "Tamil",
        "telu" | "tel2" => "Telugu",
        "knda" | "knd2" => "Kannada",
        "mlym" | "mlm2" => "Malayalam",
        "sinh" => "Sinhala",
        "thai" => "Thai",
        "lao" => "Lao",
        "tibt" => "Tibetan",
        "mymr" | "mym2" => "Myanmar",
        "geor" => "Georgian",
        "hang" | "jamo" => "Hangul",
        "ethi" => "Ethiopic",
        "cher" => "Cherokee",
        "cans" => "Canadian Syllabics",
        "khmr" => "Khmer",
        "mong" => "Mongolian",
        "hani" => "CJK ideographs",
        "kana" => "Kana",
        "bopo" => "Bopomofo",
        "math" => "mathematics",
        "musc" => "music",
        "brai" => "Braille",
        "copt" => "Coptic",
        "goth" => "Gothic",
        "runr" => "Runic",
        "ogam" => "Ogham",
        "tfng" => "Tifinagh",
        _ => return None,
    })
}

/// `OS/2.fsType` in words: what a document may do with the font.
fn embedding(fs_type: u16) -> String {
    let mut parts = vec![match fs_type & 0xF {
        0 => "installable: may be embedded and installed",
        v if v & 2 != 0 => "restricted: may not be embedded",
        v if v & 4 != 0 => "preview and print: embedded read-only",
        _ => "editable: may be embedded in documents that are edited",
    }];
    if fs_type & 0x100 != 0 {
        parts.push("no subsetting");
    }
    if fs_type & 0x200 != 0 {
        parts.push("bitmaps only");
    }
    parts.join(", ")
}

/// A sheet of an sfnt's own glyphs, when its outlines can be read here
/// (`glyf`, `CFF `, `CFF2`): the mapped characters' glyphs in character
/// order, each over its code — the glyphs by number when nothing is
/// mapped. With it, how many glyphs it shows.
fn sfnt_sheet(tables: &[Table], chars: &[(u32, u32)], unicode: bool, m: Metrics) -> Option<(Draw, usize)> {
    let (head, hhea, hmtx) = (table(tables, b"head"), table(tables, b"hhea"), table(tables, b"hmtx"));
    let (glyf, loca) = (table(tables, b"glyf"), table(tables, b"loca"));
    let cff = [b"CFF ", b"CFF2"].iter().map(|t| table(tables, t)).find(|t| !t.is_empty()).unwrap_or_default();
    let cff = Cff::parse(&cff);
    let truetype = Glyf { glyf: &glyf, loca: &loca, long: be16(&head, 50) == Some(1) };
    let wide = usize::from(be16(&hhea, 34).unwrap_or(0));
    let glyph = |gid: u32| -> Option<Glyph> {
        let gid = gid as usize;
        match &cff {
            Some(cff) => cff.glyph(gid),
            None => {
                let path = truetype.outline(gid)?;
                let advance = be16(&hmtx, 4 * gid.min(wide.saturating_sub(1))).map_or(m.upem, f32::from);
                Some(Glyph { path, advance })
            }
        }
    };
    let numbered: Vec<(u32, u32)> = if chars.is_empty() { (1..4096).map(|g| (g, g)).collect() } else { Vec::new() };
    let by_number = chars.is_empty();
    let chars = if by_number { &numbered[..] } else { chars };
    let label = |c: u32| match (by_number, unicode) {
        (true, _) => format!("glyph {c}"),
        (_, true) => format!("U+{c:04X}"),
        _ => format!("0x{c:02X}"),
    };
    let mut cells = Vec::new();
    // A glyph that fails or is empty (a space) is passed over; the walk
    // itself is bounded, however many characters map to nothing drawn.
    for (c, gid) in chars.iter().take(8 * font_draw::SHEET_GLYPHS) {
        if cells.len() == font_draw::SHEET_GLYPHS {
            break;
        }
        if let Some(g) = glyph(*gid).filter(|g| !g.path.is_empty()) {
            cells.push((label(*c), g));
        }
    }
    if cells.is_empty() {
        return None;
    }
    let (svg, w, h) = font_draw::sheet(m, &[], &cells);
    Some((Draw::Sheet(svg, w, h), cells.len()))
}

/// An sfnt font from its tables: names from `name`, measures from `head`,
/// `hhea` and `OS/2`, glyphs from `maxp`, pitch and slant from `post`,
/// axes and instances from `fvar`, characters from `cmap`, features and
/// scripts from `GSUB` and `GPOS`. `sheet`: draw its own glyphs when it
/// has no Latin letters for the window's sample.
fn describe(tables: &[Table], sheet: bool) -> Face {
    let has = |tag: &Tag| tables.iter().any(|t| &t.tag == tag);
    let names = names(&table(tables, b"name"));
    let name = |id: u16| names.iter().find(|n| n.0 == id).map(|n| n.1.clone());
    let mut families: Vec<String> = Vec::new();
    // The typographic family (16) is the one a person knows; 1 is the
    // four-style group older software asks for.
    for (_, text) in names.iter().filter(|n| n.0 == 16).chain(names.iter().filter(|n| n.0 == 1)) {
        if !families.contains(text) && families.len() < 8 {
            families.push(text.clone());
        }
    }
    let tag_text = |t: &Tag| String::from_utf8_lossy(t).into_owned();
    let mut meta: Vec<(String, String)> = Vec::new();
    let mut add = |k: &str, v: Option<String>| meta.extend(v.map(|v| (k.to_string(), v)));
    add("tables", Some(tables.len().to_string()));
    let tags: Vec<_> = tables.iter().map(|t| tag_text(&t.tag)).collect();
    add("table tags", (!tags.is_empty()).then(|| tags.join(" ")));
    add("full name", name(4));
    add("PostScript name", name(6));
    add("version", name(5));
    let os2 = table(tables, b"OS/2");
    add(
        "weight",
        be16(&os2, 4).map(|w| {
            const NAMES: [&str; 9] =
                ["Thin", "Extra-light", "Light", "Regular", "Medium", "Semi-bold", "Bold", "Extra-bold", "Black"];
            match NAMES.get((usize::from(w) / 100).wrapping_sub(1)) {
                Some(n) if w % 100 == 0 => format!("{w} ({n})"),
                _ => w.to_string(),
            }
        }),
    );
    add(
        "width",
        be16(&os2, 6).and_then(|w| {
            const NAMES: [&str; 9] = [
                "Ultra-condensed",
                "Extra-condensed",
                "Condensed",
                "Semi-condensed",
                "Normal",
                "Semi-expanded",
                "Expanded",
                "Extra-expanded",
                "Ultra-expanded",
            ];
            NAMES.get(usize::from(w).wrapping_sub(1)).map(|n| n.to_string())
        }),
    );
    let post = table(tables, b"post");
    add("monospaced", be32(&post, 12).map(|v| if v == 0 { "no" } else { "yes" }.to_string()));
    add("italic angle", fixed(&post, 4).map(|a| format!("{a}°")));
    let outlines = [(b"glyf", "TrueType (glyf)"), (b"CFF ", "PostScript (CFF)"), (b"CFF2", "PostScript (CFF2)")];
    let outline = outlines.iter().find(|(t, _)| has(t)).map(|(_, n)| n.to_string());
    let strikes = has(b"EBDT") || has(b"bdat") || has(b"CBDT") || has(b"sbix");
    add("outlines", outline.clone().or_else(|| strikes.then(|| "none: bitmap strikes only".to_string())));
    // Measures, in font units.
    let (head, hhea) = (table(tables, b"head"), table(tables, b"hhea"));
    let upem = be16(&head, 18).unwrap_or(0);
    add("units per em", (upem > 0).then(|| upem.to_string()));
    let (ascent, descent) = (i16_at(&hhea, 4), i16_at(&hhea, 6));
    add("ascender", ascent.map(|v| v.to_string()));
    add("descender", descent.map(|v| v.to_string()));
    add("line gap", i16_at(&hhea, 8).filter(|v| *v != 0).map(|v| v.to_string()));
    // `OS/2` version 2 and later say the x-height and the cap height.
    let tall = be16(&os2, 0).is_some_and(|v| v >= 2);
    add("x-height", i16_at(&os2, 86).filter(|v| tall && *v != 0).map(|v| v.to_string()));
    add("cap height", i16_at(&os2, 88).filter(|v| tall && *v != 0).map(|v| v.to_string()));
    if has(b"fvar") {
        let fvar = table(tables, b"fvar");
        let (at, size) = (be16(&fvar, 4).unwrap_or(0) as usize, usize::from(be16(&fvar, 10).unwrap_or(0)).max(20));
        let count = usize::from(be16(&fvar, 8).unwrap_or(0)).min(MAX_AXES);
        let axes: Vec<String> = slice(&fvar, at, fvar.len())
            .chunks_exact(size)
            .take(count)
            .filter_map(|a| {
                let tag = String::from_utf8_lossy(&a[..4]).trim().to_string();
                let range = format!("{}–{} (default {})", fixed(a, 4)?, fixed(a, 12)?, fixed(a, 8)?);
                Some(match be16(a, 18).and_then(&name) {
                    Some(n) => format!("{n} ({tag}) {range}"),
                    None => format!("{tag} {range}"),
                })
            })
            .collect();
        add("variable axes", Some(if axes.is_empty() { "yes".into() } else { axes.join(", ") }));
        // Named instances: a name, then one coordinate per axis.
        let each = usize::from(be16(&fvar, 14).unwrap_or(0));
        let all = usize::from(be16(&fvar, 12).unwrap_or(0));
        let instances: Vec<String> = if each >= 4 + 4 * count {
            slice(&fvar, at + count * size, fvar.len())
                .chunks_exact(each)
                .take(all.min(MAX_INSTANCES))
                .filter_map(|i| {
                    let coords: Vec<String> = (0..count).filter_map(|c| fixed(i, 4 + 4 * c)).collect();
                    Some(format!("{} ({})", be16(i, 0).and_then(&name)?, coords.join(" ")))
                })
                .collect()
        } else {
            Vec::new()
        };
        add("named instances", (!instances.is_empty()).then(|| format!("{}: {}", all, listed(&instances))));
    }
    let mut colour: Vec<String> = Vec::new();
    if has(b"COLR") {
        let v = be16(&table(tables, b"COLR"), 0).unwrap_or(0);
        let palettes = be16(&table(tables, b"CPAL"), 4).filter(|_| has(b"CPAL"));
        colour.push(match palettes {
            Some(n) => format!("layered vectors (COLR v{v}, {})", util::counted(usize::from(n), "palette", "palettes")),
            None => format!("layered vectors (COLR v{v})"),
        });
    }
    let kinds = [(b"SVG ", "SVG documents (SVG)"), (b"CBDT", "bitmaps (CBDT)"), (b"sbix", "bitmaps (sbix)")];
    colour.extend(kinds.iter().filter(|(t, _)| has(t)).map(|(_, n)| n.to_string()));
    add("colour glyphs", (!colour.is_empty()).then(|| colour.join(", ")));
    let (chars, unicode) = cmap(&table(tables, b"cmap"));
    add(
        "characters mapped",
        (!chars.is_empty()).then(|| {
            let n = chars.len();
            if n >= CMAP_CAP { format!("{n} or more") } else { n.to_string() }
        }),
    );
    if unicode {
        add("coverage", Some(listed(&coverage(&chars))).filter(|c| !c.is_empty()));
    } else if !chars.is_empty() {
        add("coverage", Some("its own codes, not Unicode (a symbol or an old Macintosh encoding)".into()));
    }
    // What the layout tables do, and for which scripts.
    let (gsub, gpos) = (layout(&table(tables, b"GSUB")), layout(&table(tables, b"GPOS")));
    let both = |a: &[Tag], b: &[Tag]| -> Vec<Tag> {
        let mut out = a.to_vec();
        out.extend(b.iter().filter(|t| !a.contains(t)));
        out
    };
    let (scripts, features) = (both(&gsub.0, &gpos.0), both(&gsub.1, &gpos.1));
    let worded = |tags: &[Tag], word: fn(&str) -> Option<&'static str>| -> Vec<String> {
        tags.iter()
            .map(|t| {
                let tag = tag_text(t);
                match word(&tag) {
                    Some(w) => format!("{} ({w})", tag.trim()),
                    None => tag.trim().to_string(),
                }
            })
            .collect()
    };
    add("scripts", (!scripts.is_empty()).then(|| listed(&worded(&scripts, script_name))));
    add("features", (!features.is_empty()).then(|| listed(&worded(&features, feature_name))));
    let pair_kerning = gpos.1.contains(b"kern");
    add(
        "kerning",
        has(b"head").then(|| {
            match (pair_kerning, has(b"kern")) {
                (true, true) => "yes (GPOS and a kern table)",
                (true, false) => "yes (GPOS)",
                (false, true) => "yes (kern table)",
                _ => "no",
            }
            .to_string()
        }),
    );
    if has(b"glyf") {
        let hinted = has(b"fpgm") || has(b"prep") || has(b"cvt ");
        add("hinting", Some(if hinted { "TrueType instructions" } else { "none" }.to_string()));
    }
    add("embedding", be16(&os2, 8).map(embedding));
    add(
        "vendor",
        os2.get(58..62)
            .map(|v| String::from_utf8_lossy(v).trim().to_string())
            .filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_graphic() || c == ' ')),
    );
    add("copyright", name(0));
    add("trademark", name(7));
    add("manufacturer", name(8));
    add("designer", name(9));
    add("description", name(10));
    add("vendor URL", name(11));
    add("designer URL", name(12));
    add("license", name(13));
    add("license URL", name(14));
    add("sample text", name(19));
    let mut notes = if has(b"head") {
        vec![]
    } else {
        vec!["the font's `head` table was not found: it may be a PostScript or a broken file".to_string()]
    };
    if outline.is_none() && strikes {
        notes.push("its glyphs are bitmaps at fixed sizes: the window draws it only if its engine reads them".into());
    }
    let glyphs = u32::from(be16(&table(tables, b"maxp"), 4).unwrap_or(0));
    // The window's sample is Latin: a font without those letters would be
    // shown in another font's. Its own glyphs are drawn instead.
    let letters = chars.iter().filter(|(c, _)| unicode && char::from_u32(*c).is_some_and(|c| c.is_ascii_alphabetic()));
    let latin = letters.count() >= 40;
    let mut draw = Draw::No;
    if sheet && !latin && outline.is_some() {
        let m = Metrics::sane(f32::from(upem), ascent.map_or(0.0, f32::from), descent.map_or(0.0, f32::from));
        if let Some((sheet, shown)) = sfnt_sheet(tables, &chars, unicode, m) {
            let of = if chars.is_empty() { glyphs as usize } else { chars.len() };
            notes.push(format!(
                "it has no Latin alphabet for a sample line: {shown} of its {of} {} are drawn as a sheet",
                if chars.is_empty() { "glyphs" } else { "mapped characters" }
            ));
            draw = sheet;
        }
    }
    Face { families, style: name(17).or_else(|| name(2)).unwrap_or_default(), glyphs, upem, meta, notes, draw }
}

/// The value after `key` in a Type 1 font's cleartext: a `(string)`, a
/// `/Name` or a bare word.
fn type1_value(text: &str, key: &str) -> Option<String> {
    let rest = text
        .match_indices(key)
        .map(|(i, _)| &text[i + key.len()..])
        .find(|r| r.starts_with(|c: char| c.is_ascii_whitespace() || c == '(' || c == '/'))?
        .trim_start();
    let value = match rest.strip_prefix('(') {
        // A string ends at the parenthesis that closes it: it may hold pairs.
        Some(s) => {
            let mut depth = 1;
            let end = s.find(|c| {
                depth += i32::from(c == '(') - i32::from(c == ')');
                depth == 0
            });
            s[..end?].trim()
        }
        None => rest.trim_start_matches('/').split_ascii_whitespace().next()?,
    };
    (!value.is_empty()).then(|| value.chars().take(512).collect())
}

/// The glyphs of [`PANGRAM`] as `glyph` finds them by character: the
/// whole line, or nothing when the font lacks too many of its letters.
fn sample_line(glyph: impl Fn(u8) -> Option<Glyph>, space: f32) -> Vec<Glyph> {
    let line: Vec<Option<Glyph>> = PANGRAM.bytes().map(&glyph).collect();
    let found =
        line.iter().zip(PANGRAM.bytes()).filter(|(g, c)| *c != b' ' && g.as_ref().is_some_and(|g| !g.path.is_empty()));
    if found.count() < 30 {
        return Vec::new();
    }
    line.into_iter().map(|g| g.unwrap_or(Glyph { path: Vec::new(), advance: space })).collect()
}

/// A PostScript Type 1 font: its names from the cleartext header (a PFA
/// is that text; a PFB wraps it in a segment — 0x80, type 1, length LE),
/// its glyphs from the program after `eexec`, decrypted and run
/// (`type1.rs`) and drawn as a sheet: the engine draws no Type 1.
fn type1(bytes: &[u8]) -> Face {
    let clear = match bytes {
        [0x80, ..] => slice(bytes, 6, le32(bytes, 2).unwrap_or(0) as usize),
        _ => bytes,
    };
    let text = String::from_utf8_lossy(slice(clear, 0, TYPE1_CAP));
    let text = text.split("eexec").next().unwrap_or("");
    let get = |key| type1_value(text, key);
    let (ps, full, family, weight) = (get("/FontName"), get("/FullName"), get("/FamilyName"), get("/Weight"));
    let family = family.or_else(|| ps.clone());
    // "C059 Bold Italic" of the family "C059" is the style "Bold Italic".
    let style = full
        .as_deref()
        .zip(family.as_deref())
        .and_then(|(full, family)| full.strip_prefix(family))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| weight.clone())
        .unwrap_or_default();
    let font = Type1::parse(bytes);
    let upem = font.as_ref().map_or(0.0, |f| f.upem);
    let meta = [
        ("kind", Some("PostScript Type 1".to_string())),
        ("full name", full),
        ("PostScript name", ps),
        ("version", get("/version")),
        ("weight", weight),
        ("monospaced", get("/isFixedPitch").map(|v| if v == "true" { "yes" } else { "no" }.to_string())),
        ("italic angle", get("/ItalicAngle").map(|a| format!("{}°", a.trim_end_matches(".0")))),
        ("units per em", font.as_ref().map(|_| format!("{upem}"))),
        ("bounding box", font.as_ref().and_then(|f| f.bbox).map(|b| format!("{} {} {} {}", b[0], b[1], b[2], b[3]))),
        ("underline position", get("/UnderlinePosition")),
        ("underline thickness", get("/UnderlineThickness")),
        (
            "encoding",
            font.as_ref().map(|f| {
                if f.encoding.is_empty() {
                    "StandardEncoding".to_string()
                } else {
                    format!("its own ({} codes)", f.encoding.len())
                }
            }),
        ),
        ("copyright", get("/Notice").or_else(|| get("/Copyright"))),
    ];
    let mut face = Face {
        families: family.into_iter().collect(),
        style,
        meta: meta.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect(),
        upem: upem as u16,
        ..Face::default()
    };
    let Some(font) = font else {
        face.notes
            .push("a PostScript Type 1 font whose glyph programs could not be read: its header alone is shown".into());
        return face;
    };
    face.glyphs = font.glyphs.len() as u32;
    let b = font.bbox.unwrap_or_default();
    let m = Metrics::sane(font.upem, b[3], b[1]);
    let sample = sample_line(|c| font.glyph(font.encoded(c)?), m.upem / 4.0);
    let cells: Vec<(String, Glyph)> = font
        .glyphs
        .iter()
        .take(8 * font_draw::SHEET_GLYPHS)
        .filter_map(|(name, _)| Some((name.clone(), font.glyph(name).filter(|g| !g.path.is_empty())?)))
        .take(font_draw::SHEET_GLYPHS)
        .collect();
    if cells.is_empty() {
        face.notes.push("none of its glyph programs draws an outline: its header alone is shown".into());
        return face;
    }
    face.notes.push(drawn_note(cells.len(), font.glyphs.len()));
    let (svg, w, h) = font_draw::sheet(m, &sample.iter().collect::<Vec<_>>(), &cells);
    face.draw = Draw::Sheet(svg, w, h);
    face
}

/// What a sheet drawn here says of itself.
fn drawn_note(shown: usize, of: usize) -> String {
    format!(
        "drawn here from its own outlines, {shown} of {of} glyphs: the window's engine does not load this kind of font"
    )
}

/// A bare CFF or CFF2 font program (what an OpenType font keeps in its
/// `CFF ` table, alone in a file): its top dictionary's names, its
/// glyphs run and drawn as a sheet.
fn bare_cff(bytes: &[u8]) -> Face {
    let Some(font) = Cff::parse(bytes) else {
        return Face { notes: vec!["no CFF font program was found in it".into()], ..Face::default() };
    };
    let matrix = font.numbers(0x0c07).and_then(|m| m.first().copied()).filter(|m| *m > 0.0);
    let upem = matrix.map_or(1000.0, |m| (1.0 / m).round() as f32);
    let bbox: Vec<f32> = font.numbers(5).unwrap_or(&[]).iter().map(|v| *v as f32).collect();
    let family = font.text(3).or_else(|| Some(font.name.clone()).filter(|n| !n.is_empty()));
    let full = font.text(2);
    let style = full
        .as_deref()
        .zip(family.as_deref())
        .and_then(|(full, family)| full.strip_prefix(family))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| font.text(4))
        .unwrap_or_default();
    let flag = |op| font.numbers(op).and_then(|v| v.first().copied());
    let meta = [
        ("kind", Some(if font.v2 { "CFF2 font program" } else { "CFF font program" }.to_string())),
        ("full name", full),
        ("PostScript name", Some(font.name.clone()).filter(|n| !n.is_empty())),
        ("version", font.text(0)),
        ("weight", font.text(4)),
        ("character collection", font.ros()),
        ("monospaced", flag(0x0c01).map(|v| if v != 0.0 { "yes" } else { "no" }.to_string())),
        ("italic angle", flag(0x0c02).map(|a| format!("{a}°"))),
        ("units per em", Some(format!("{upem}"))),
        ("bounding box", (bbox.len() == 4).then(|| format!("{} {} {} {}", bbox[0], bbox[1], bbox[2], bbox[3]))),
        ("copyright", font.text(0x0c00).or_else(|| font.text(1))),
    ];
    let mut face = Face {
        families: family.into_iter().collect(),
        style,
        glyphs: font.count() as u32,
        upem: upem as u16,
        meta: meta.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect(),
        ..Face::default()
    };
    let m = Metrics::sane(upem, bbox.get(3).copied().unwrap_or(0.0), bbox.get(1).copied().unwrap_or(0.0));
    let sample = sample_line(|c| font.glyph(font.glyph_named(type1::standard_name(c)?)?), m.upem / 4.0);
    let cells: Vec<(String, Glyph)> = (1..font.count().min(8 * font_draw::SHEET_GLYPHS))
        .filter_map(|gid| Some((font.glyph_name(gid), font.glyph(gid).filter(|g| !g.path.is_empty())?)))
        .take(font_draw::SHEET_GLYPHS)
        .collect();
    if cells.is_empty() {
        face.notes.push("none of its glyph programs draws an outline: its names alone are shown".into());
        return face;
    }
    face.notes.push(drawn_note(cells.len(), font.count()));
    let (svg, w, h) = font_draw::sheet(m, &sample.iter().collect::<Vec<_>>(), &cells);
    face.draw = Draw::Sheet(svg, w, h);
    face
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    be32(b, at).map(u32::swap_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_be_bytes).collect()
    }

    /// A `name` table of Windows US English records.
    fn name_table(names: &[(u16, &str)]) -> Vec<u8> {
        let mut t =
            [0u16.to_be_bytes(), (names.len() as u16).to_be_bytes(), (6 + 12 * names.len() as u16).to_be_bytes()]
                .concat();
        let mut strings = Vec::new();
        for (id, s) in names {
            let s = utf16(s);
            for v in [3, 1, 0x409, *id, s.len() as u16, strings.len() as u16] {
                t.extend(v.to_be_bytes());
            }
            strings.extend(s);
        }
        [t, strings].concat()
    }

    /// The tables of a small font named `family`: 1000 units per em, 7
    /// glyphs, bold, monospaced, three characters mapped.
    fn tables(family: &str) -> Vec<(Tag, Vec<u8>)> {
        let mut head = vec![0; 54];
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        let mut os2 = vec![0; 78];
        os2[4..8].copy_from_slice(&[0x02, 0xBC, 0, 5]);
        let mut post = vec![0; 32];
        post[4..8].copy_from_slice(&(-12i32 << 16).to_be_bytes());
        post[15] = 1;
        // One format 4 subtable: the segments A–C and the closing 0xFFFF.
        let mut cmap = vec![0, 0, 0, 1, 0, 3, 0, 1, 0, 0, 0, 12, 0, 4, 0, 32, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0];
        cmap.extend([0, 0x43, 0xFF, 0xFF, 0, 0, 0, 0x41, 0xFF, 0xFF]);
        // Their deltas (A is glyph 1) and no range offsets.
        cmap.extend([0xFF, 0xC0, 0, 1, 0, 0, 0, 0]);
        vec![
            (*b"OS/2", os2),
            (*b"cmap", cmap),
            (*b"glyf", vec![0; 4]),
            (*b"head", head),
            (*b"maxp", vec![0, 0, 0x50, 0, 0, 7]),
            (*b"name", name_table(&[(1, family), (2, "Bold"), (4, "Test Sans Bold"), (6, "TestSans-Bold")])),
            (*b"post", post),
        ]
    }

    /// `tables` as an sfnt whose offsets start at `base` in its file.
    fn sfnt_at(tables: &[(Tag, Vec<u8>)], base: usize) -> Vec<u8> {
        let mut out = [&[0, 1, 0, 0][..], &(tables.len() as u16).to_be_bytes(), &[0; 6]].concat();
        let mut data = Vec::new();
        for (tag, t) in tables {
            let at = (base + 12 + 16 * tables.len() + data.len()) as u32;
            out.extend([&tag[..], &[0; 4], &at.to_be_bytes(), &(t.len() as u32).to_be_bytes()].concat());
            data.extend(t);
        }
        [out, data].concat()
    }

    fn meta<'a>(f: &'a Face, k: &str) -> &'a str {
        f.meta.iter().find(|m| m.0 == k).map(|m| m.1.as_str()).unwrap_or("")
    }

    fn the_test_font(f: &Face) {
        assert_eq!((f.families.as_slice(), f.style.as_str()), (&["Test Sans".to_string()][..], "Bold"));
        assert_eq!((f.glyphs, f.upem), (7, 1000));
        assert_eq!(meta(f, "full name"), "Test Sans Bold");
        assert_eq!(meta(f, "PostScript name"), "TestSans-Bold");
        assert_eq!(meta(f, "weight"), "700 (Bold)");
        assert_eq!(meta(f, "width"), "Normal");
        assert_eq!(meta(f, "monospaced"), "yes");
        assert_eq!(meta(f, "italic angle"), "-12°");
        assert_eq!(meta(f, "outlines"), "TrueType (glyf)");
        assert_eq!(meta(f, "characters mapped"), "3");
        assert!(f.notes.is_empty() && matches!(f.draw, Draw::File), "{:?}", f.notes);
    }

    #[test]
    fn an_sfnt_says_its_names_and_its_tables() {
        let f = parse(&sfnt_at(&tables("Test Sans"), 0), "ttf");
        the_test_font(&f);
        assert_eq!(meta(&f, "table tags"), "OS/2 cmap glyf head maxp name post");
    }

    #[test]
    fn a_woff_is_inflated_table_by_table() {
        use std::io::Write as _;
        let tables = tables("Test Sans");
        let mut dir = Vec::new();
        let mut data = Vec::new();
        for (tag, t) in &tables {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(t).unwrap();
            let z = z.finish().unwrap();
            // As WOFF asks: a table is stored packed only when that is smaller.
            let stored = if z.len() < t.len() { &z } else { t };
            let at = (44 + 20 * tables.len() + data.len()) as u32;
            let lens = [at, stored.len() as u32, t.len() as u32, 0].map(u32::to_be_bytes).concat();
            dir.extend([&tag[..], &lens].concat());
            data.extend(stored);
        }
        let head =
            [&b"wOFF"[..], &[0, 1, 0, 0, 0, 0, 0, 0, 0, tables.len() as u8, 0, 0, 0, 0, 4, 0], &[0; 24]].concat();
        let f = parse(&[head, dir, data].concat(), "ttf");
        the_test_font(&f);
        assert_eq!((meta(&f, "flavor"), meta(&f, "unpacked size")), ("TrueType", util::size(1024).as_str()));
    }

    #[test]
    fn a_collection_names_each_font_and_shows_the_first() {
        let (a, b) = (tables("Test Sans"), tables("Test Mono"));
        let first = sfnt_at(&a, 20);
        let second = sfnt_at(&b, 20 + first.len());
        let head = [&b"ttcf"[..], &[0, 1, 0, 0, 0, 0, 0, 2, 0, 0, 0, 20], &(20 + first.len() as u32).to_be_bytes()];
        let f = parse(&[head.concat(), first, second].concat(), "ttf");
        the_test_font(&f);
        assert_eq!(meta(&f, "fonts in the collection"), "2");
        assert_eq!(
            (meta(&f, "font 1"), meta(&f, "font 2")),
            ("Test Sans · Bold · 7 glyphs", "Test Mono · Bold · 7 glyphs")
        );
    }

    /// A WOFF2 whose tables are the test font's, in one stored Brotli
    /// stream (`brotli`: the stream's bytes; none is a broken file).
    fn woff2_of(tables: &[(Tag, Vec<u8>)], stream: Option<Vec<u8>>) -> Vec<u8> {
        let data: Vec<u8> = tables.iter().flat_map(|t| t.1.clone()).collect();
        // One uncompressed meta-block, then the empty last one.
        let n = data.len() - 1;
        let stored = [&[(n << 4) as u8, (n >> 4) as u8, (n >> 12) as u8 | 0x10][..], &data, &[3]].concat();
        let stream = stream.unwrap_or(stored);
        let mut dir = Vec::new();
        for (tag, t) in tables {
            dir.extend([&[0x3F][..], tag].concat());
            dir.extend([0x80 | (t.len() >> 7) as u8, (t.len() & 0x7f) as u8]);
        }
        let mut head = [&b"wOF2"[..], &[0, 1, 0, 0], &[0; 4], &(tables.len() as u16).to_be_bytes(), &[0; 34]].concat();
        head[20..24].copy_from_slice(&(stream.len() as u32).to_be_bytes());
        [head, dir, stream].concat()
    }

    #[test]
    fn a_woff2_is_unpacked_and_read_as_its_font() {
        // Every tag spelled out, at version 0: its own bytes (a `glyf` there would be transformed).
        let tables: Vec<_> = tables("Test Sans").into_iter().filter(|t| &t.0 != b"glyf").collect();
        let f = parse(&woff2_of(&tables, None), "woff2");
        assert_eq!((f.families.as_slice(), f.style.as_str()), (&["Test Sans".to_string()][..], "Bold"));
        assert_eq!((f.glyphs, meta(&f, "flavor"), meta(&f, "characters mapped")), (7, "TrueType", "3"));
        assert!(matches!(f.draw, Draw::File) && f.notes.is_empty(), "{:?}", f.notes);
        // A stream that is no Brotli: the tables are still named, and it says why no more.
        let f = parse(&woff2_of(&tables, Some(vec![0xff; 9])), "woff2");
        assert_eq!(meta(&f, "table tags"), "OS/2 cmap head maxp name post");
        assert!(f.families.is_empty() && f.notes.iter().any(|n| n.contains("Brotli")), "{:?}", f.notes);
    }

    #[test]
    fn a_woff2_directory_reads_known_and_spelled_tags() {
        let mut bytes = [&b"wOF2"[..], b"OTTO", &[0; 4], &[0, 4], &[0; 34]].concat();
        // `head` (1) and `CFF ` (13) by number; `glyf` (10) transformed, so
        // two lengths (the first of two bytes); then a spelled-out tag.
        bytes.extend([1, 54, 13, 0x81, 0x00, 10, 0x82, 0x10, 5, 63]);
        bytes.extend(b"DSIG\x08");
        let (dir, end) = woff2(&bytes);
        let tags: Vec<_> = dir.iter().map(|t| (String::from_utf8_lossy(&t.0).into_owned(), t.1, t.2)).collect();
        let want = [("head", 54, false), ("CFF ", 128, false), ("glyf", 5, true), ("DSIG", 8, false)];
        assert_eq!(tags, want.map(|(t, n, x)| (t.to_string(), n, x)));
        assert_eq!(end, bytes.len());
    }

    #[test]
    fn a_type_1_font_is_read_from_its_header() {
        let text = "%!PS-AdobeFont-1.0: C059-BdIta 1.00\n/FontInfo 9 dict dup begin\n/version (1.00) readonly def\n\
            /FullName (C059 Bold Italic) readonly def\n/FamilyName (C059) readonly def\n/Weight (Bold) readonly def\n/Notice ((URW)++, Copyright 2014) readonly def\n\
            /ItalicAngle -15 def\n/isFixedPitch false def\nend readonly def\n/FontName /C059-BdIta def\n\
            currentfile eexec\n/FamilyName (hidden)";
        let pfb =
            [&[0x80, 1][..], &(text.len() as u32).to_le_bytes(), text.as_bytes(), &[0x80, 2, 9, 9, 9, 9]].concat();
        for bytes in [pfb.as_slice(), text.as_bytes()] {
            let f = parse(bytes, "ttf");
            assert_eq!((f.families.as_slice(), f.style.as_str()), (&["C059".to_string()][..], "Bold Italic"));
            assert_eq!((meta(&f, "PostScript name"), meta(&f, "version")), ("C059-BdIta", "1.00"));
            assert_eq!((meta(&f, "italic angle"), meta(&f, "monospaced")), ("-15°", "no"));
            assert_eq!(meta(&f, "copyright"), "(URW)++, Copyright 2014");
            // No program after `eexec`: the header alone, and it says so.
            assert!(matches!(f.draw, Draw::No) && f.notes[0].contains("header alone"), "{:?}", f.notes);
        }
    }

    /// A font of symbols: private codes, no Latin alphabet. Its own glyphs
    /// are drawn as a sheet, each over its code, and the note says so.
    #[test]
    fn a_font_without_latin_is_drawn_as_a_sheet_of_its_glyphs() {
        let mut t = tables("Test Icons");
        // Glyph 1 is a square (one contour, four on-curve points); A–C map to 1–3.
        let square = [
            &[0u8, 1, 0, 0, 0, 0, 1, 0xF4, 1, 0xF4, 0, 3, 0, 0][..],
            &[1, 1, 1, 1],
            &[0, 0, 1, 0xF4, 0, 0, 0xFE, 0x0C],
            &[0, 0, 0, 0, 1, 0xF4, 0, 0],
        ]
        .concat();
        let n = square.len() as u16;
        let loca: Vec<u8> =
            [0, 0, n / 2, n / 2, n / 2, n / 2, n / 2, n / 2].iter().flat_map(|v| v.to_be_bytes()).collect();
        for (tag, table) in t.iter_mut() {
            match &*tag {
                b"glyf" => *table = square.clone(),
                // The same three characters, in the Private Use Area.
                b"cmap" => {
                    table[26..28].copy_from_slice(&[0xE0, 0x02]);
                    table[32..34].copy_from_slice(&[0xE0, 0x00]);
                    table[36..38].copy_from_slice(&0x2001u16.to_be_bytes());
                }
                _ => {}
            }
        }
        t.push((*b"loca", loca));
        let f = parse(&sfnt_at(&t, 0), "ttf");
        assert_eq!(meta(&f, "coverage"), "Private Use Area 3");
        let Draw::Sheet(svg, ..) = &f.draw else { panic!("{:?}", f.draw) };
        assert!(svg.contains("U+E000") && !svg.contains("U+E001"), "the glyph with an outline is the one drawn");
        assert!(f.notes.iter().any(|n| n.contains("1 of its 3 mapped characters")), "{:?}", f.notes);
    }

    /// What `fvar`, `OS/2`, `hhea`, `GSUB` and the name table add.
    #[test]
    fn a_variable_font_says_its_axes_instances_measures_and_features() {
        let mut t = tables("Test Sans");
        let mut fvar = [&[0u8, 1, 0, 0, 0, 16, 0, 2, 0, 1, 0, 20, 0, 1, 0, 8][..]].concat();
        // wght 100–900, default 400, named by id 256; one instance at 700, id 257.
        fvar.extend([&b"wght"[..], &[0, 100, 0, 0, 1, 0x90, 0, 0, 3, 0x84, 0, 0, 0, 0, 1, 0]].concat());
        fvar.extend([1, 1, 0, 0, 2, 0xBC, 0, 0]);
        t.push((*b"fvar", fvar));
        // One script (latn), two features (liga, smcp).
        let mut gsub = vec![0, 1, 0, 0, 0, 10, 0, 18, 0, 0];
        gsub.extend([&[0u8, 1][..], b"latn", &[0, 0]].concat());
        gsub.extend([&[0u8, 2][..], b"liga", &[0, 0], b"smcp", &[0, 0]].concat());
        t.push((*b"GSUB", gsub));
        let mut hhea = vec![0; 36];
        hhea[4..8].copy_from_slice(&[3, 0x20, 0xFF, 0x38]);
        t.push((*b"hhea", hhea));
        for (tag, table) in t.iter_mut() {
            match &*tag {
                b"OS/2" => {
                    table.resize(96, 0);
                    table[1] = 4;
                    table[8..10].copy_from_slice(&[0, 4]);
                    table[58..62].copy_from_slice(b"TEST");
                    table[86..90].copy_from_slice(&[1, 0xF4, 2, 0xBC]);
                }
                b"name" => {
                    *table = name_table(&[
                        (1, "Test Sans"),
                        (2, "Bold"),
                        (4, "Test Sans Bold"),
                        (6, "TestSans-Bold"),
                        (13, "SIL OFL 1.1"),
                        (14, "https://example.org/ofl"),
                        (256, "Weight"),
                        (257, "Heavy"),
                    ])
                }
                _ => {}
            }
        }
        let f = parse(&sfnt_at(&t, 0), "ttf");
        assert_eq!(meta(&f, "variable axes"), "Weight (wght) 100–900 (default 400)");
        assert_eq!(meta(&f, "named instances"), "1: Heavy (700)");
        assert_eq!((meta(&f, "ascender"), meta(&f, "descender")), ("800", "-200"));
        assert_eq!((meta(&f, "x-height"), meta(&f, "cap height"), meta(&f, "units per em")), ("500", "700", "1000"));
        assert_eq!(meta(&f, "scripts"), "latn (Latin)");
        assert_eq!(meta(&f, "features"), "liga (ligatures), smcp (small capitals)");
        assert_eq!(meta(&f, "embedding"), "preview and print: embedded read-only");
        assert_eq!((meta(&f, "vendor"), meta(&f, "kerning"), meta(&f, "hinting")), ("TEST", "no", "none"));
        assert_eq!((meta(&f, "license"), meta(&f, "license URL")), ("SIL OFL 1.1", "https://example.org/ofl"));
        assert_eq!(meta(&f, "coverage"), "Basic Latin 3");
    }

    #[test]
    fn coverage_counts_by_block() {
        let chars: Vec<(u32, u32)> =
            [0x41, 0x42, 0x416, 0x4E00, 0x4E01, 0x1F600, 0x90000].iter().map(|c| (*c, 1)).collect();
        assert_eq!(
            coverage(&chars),
            ["Basic Latin 2", "Cyrillic 1", "CJK Unified Ideographs 2", "Emoticons 1", "other 1"]
        );
        assert_eq!(embedding(0), "installable: may be embedded and installed");
        assert_eq!(embedding(0x102), "restricted: may not be embedded, no subsetting");
    }

    /// A Type 1 font and a bare CFF are drawn here: a sheet, and a note.
    #[test]
    fn a_type_1_font_and_a_bare_cff_are_drawn_from_their_outlines() {
        let f = parse(&crate::type1::tests::pfb(), "pfb");
        let Draw::Sheet(svg, ..) = &f.draw else { panic!("{:?} {:?}", f.draw, f.notes) };
        assert!(svg.contains("<path") && f.glyphs > 0 && f.notes[0].contains("drawn here"), "{:?}", f.notes);
        let cff = crate::cff::tests::cff();
        assert_eq!(sig_magic(&cff).map(|h| h.0), Some("cff"));
        let f = parse(&cff, "cff");
        assert!(matches!(f.draw, Draw::Sheet(..)) && f.glyphs > 0, "{:?} {:?}", f.draw, f.notes);
        assert_eq!(meta(&f, "kind"), "CFF font program");
    }

    /// Every prefix of every kind of font, and lengths that lie: read as
    /// less, never a panic.
    #[test]
    fn a_cut_or_lying_font_never_panics() {
        let font = sfnt_at(&tables("Test Sans"), 0);
        for cut in 0..font.len() {
            parse(&font[..cut], "ttf");
            for magic in [&b"wOFF"[..], b"wOF2", b"ttcf", &[0x80, 1], b"%!"] {
                parse(&[magic, &font[..cut]].concat(), "ttf");
                parse(&[magic, &vec![0xFF; cut]].concat(), "cff");
            }
        }
        let cut = parse(&font[..font.len() - 40], "ttf");
        assert_eq!(cut.families, ["Test Sans"], "a cut font still says what it holds");
    }

    #[test]
    fn a_non_font_fails_kindly() {
        let p = crate::scratch::file("a.ttf", b"not a font at all");
        // The tag is unknown, so it reads as a broken TrueType: a doc, not an Err.
        let doc = read(&p, Some("ttf")).unwrap();
        assert!(doc.notes.iter().any(|n| n.contains("head")), "{:?}", doc.notes);
    }
}
