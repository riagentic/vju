//! Fonts: the names, the style, the glyphs and what kind of font it is —
//! sfnt (TrueType, OpenType), its WOFF and WOFF2 wrappers, collections and
//! PostScript Type 1. Every offset and length here comes from the file and
//! is checked: a cut or hostile font reads as less, never as a panic.

use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::borrow::Cow;
use std::path::Path;

type Tag = [u8; 4];

/// The tables listed from one font, the faces from one collection, the
/// records walked in one `name` table, the axes of one `fvar`.
const MAX_TABLES: usize = 128;
const MAX_FACES: usize = 64;
const MAX_NAMES: usize = 4096;
const MAX_AXES: usize = 64;
/// The most one WOFF table inflates to, whatever its header claims.
const TABLE_CAP: usize = 16 * 1024 * 1024;
/// The most bytes of one name read, and of a Type 1 font's cleartext.
const NAME_CAP: usize = 2048;
const TYPE1_CAP: usize = 64 * 1024;

/// The largest font handed to the window to draw: it travels whole, as a
/// `data:` URL, in the answer.
const DRAW_CAP: usize = 32 * 1024 * 1024;

/// What a font answers: its body's fields, its metadata, what to note,
/// and whether the window's engine can draw it from the file.
#[derive(Debug, Default)]
struct Face {
    families: Vec<String>,
    style: String,
    glyphs: u32,
    upem: u16,
    meta: Vec<(String, String)>,
    notes: Vec<String>,
    drawable: bool,
}

/// Read a font's tables and the names inside `name`.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("ttf").unwrap());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let bytes = crate::read_file(path)?;
    if bytes.len() < 12 {
        return Err("too short to be a font".into());
    }
    let pfm = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pfm"));
    let face = parse(&bytes, pfm);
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
    let src = if !face.drawable {
        String::new()
    } else if bytes.len() > DRAW_CAP {
        doc = doc.note(format!("the font is larger than {}: its sample is not drawn", util::size(DRAW_CAP as u64)));
        String::new()
    } else {
        util::data_url(&doc.mime, &bytes)
    };
    Ok(doc.body(Body::Font { families: face.families, style: face.style, glyphs: face.glyphs, upem: face.upem, src }))
}

/// The parts that are known, as one line: `Family · Style · N glyphs`.
fn line(parts: &[String]) -> String {
    parts.iter().filter(|p| !p.is_empty()).map(|p| &**p).collect::<Vec<_>>().join(" · ")
}

/// The font in `bytes`, by its first bytes (`pfm`: the file is named as a
/// Type 1 font's metrics).
fn parse(bytes: &[u8], pfm: bool) -> Face {
    let pfm_shaped = matches!(le16(bytes, 0), Some(0x100 | 0x200)) && le32(bytes, 2) == Some(bytes.len() as u32);
    match bytes.get(..4).unwrap_or(&[]) {
        b"ttcf" => collection(bytes),
        b"wOFF" => wrapped(bytes, &woff(bytes), None),
        b"wOF2" => wrapped(
            bytes,
            &woff2(bytes),
            Some(
                "WOFF2 packs its tables with Brotli, which this reader does not decode: \
                 the font's names and glyph count are not read",
            ),
        ),
        [0x80, 1, ..] | [b'%', b'!', ..] => type1(bytes),
        _ if pfm || pfm_shaped => metrics(bytes),
        _ => Face { drawable: true, ..describe(&sfnt(bytes, 0)) },
    }
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    be16(b, at).map(u16::swap_bytes)
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    be32(b, at).map(u32::swap_bytes)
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

/// A WOFF2's tables, by tag alone: its directory (after the 48-byte
/// header) is plain — a flags byte holding a known tag's number (63: the
/// tag follows), then the lengths as UIntBase128 — but the tables are one
/// Brotli stream, so none has bytes here.
fn woff2(bytes: &[u8]) -> Vec<Table<'_>> {
    // Past a UIntBase128: at most five bytes, the last without its top bit.
    let skip = |at: usize| (at..at + 5).find(|&i| bytes.get(i).is_none_or(|b| b & 0x80 == 0)).map(|i| i + 1);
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
        at += if known == 63 { 5 } else { 1 };
        // origLength, then transformLength when the table is transformed:
        // `glyf` and `loca` are at version 0, every other at any but 0.
        let transformed = (flags >> 6 == 0) == matches!(&tag, b"glyf" | b"loca");
        let Some(next) = skip(at).and_then(|a| if transformed { skip(a) } else { Some(a) }) else { break };
        if next > bytes.len() {
            break;
        }
        at = next;
        out.push(Table { tag, raw: &[], orig: None });
    }
    out
}

/// A WOFF or WOFF2: what its header says of the font inside, then the
/// font (`unread`: why its tables' bytes could not be read).
fn wrapped(bytes: &[u8], tables: &[Table], unread: Option<&str>) -> Face {
    let mut face = describe(tables);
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
    face.notes.extend(unread.map(str::to_string));
    face.drawable = true;
    face
}

/// A collection: each font's family and style (the first [`MAX_FACES`]),
/// then the first font in full — the one the body shows.
fn collection(bytes: &[u8]) -> Face {
    let count = be32(bytes, 8).unwrap_or(0) as usize;
    let mut faces =
        (0..count.min(MAX_FACES)).map_while(|i| be32(bytes, 12 + i * 4)).map(|at| describe(&sfnt(bytes, at as usize)));
    let mut first = faces.next().unwrap_or_default();
    let line = |f: &Face| line(&[f.families.join(", "), f.style.clone()]);
    let mut meta = vec![("fonts in the collection".to_string(), count.to_string()), ("font 1".into(), line(&first))];
    meta.extend(faces.enumerate().map(|(i, f)| (format!("font {}", i + 2), line(&f))));
    first.meta.splice(0..0, meta);
    if count > MAX_FACES {
        first.notes.push(format!("the first {MAX_FACES} fonts of the collection are listed"));
    }
    first.drawable = true;
    first
}

/// The name ids read: copyright, family, style, full name, version,
/// PostScript name, manufacturer, designer, license.
const NAME_IDS: [u16; 9] = [0, 1, 2, 4, 5, 6, 8, 9, 13];

/// The `name` table's strings for [`NAME_IDS`] as (id, text), the best
/// record first: Windows US English, Windows English, Unicode, Macintosh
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
            if !NAME_IDS.contains(&id) {
                return None;
            }
            let raw = slice(t, strings + be16(r, 10)? as usize, (be16(r, 8)? as usize).min(NAME_CAP));
            let text = if matches!(platform, 0 | 3) {
                let units = raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]]));
                char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
            } else {
                String::from_utf8_lossy(raw).into_owned()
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

/// The characters a `cmap` maps, when counting is cheap: a format 12
/// subtable's groups, else a format 4's segments; no other format is read.
fn mapped(t: &[u8]) -> Option<u64> {
    let subs: Vec<&[u8]> = t
        .get(4..)?
        .as_chunks::<8>()
        .0
        .iter()
        .take(usize::from(be16(t, 2)?).min(MAX_TABLES))
        .filter_map(|r| t.get(be32(r, 4)? as usize..))
        .collect();
    let of = |format: u16| subs.iter().find(|s| be16(s, 0) == Some(format));
    if let Some(s) = of(12) {
        let groups = s.get(16..)?.as_chunks::<12>().0.iter().take(be32(s, 12)? as usize);
        return Some(
            groups
                .map(|g| u64::from(be32(g, 4).unwrap_or(0)).saturating_sub(u64::from(be32(g, 0).unwrap_or(0))) + 1)
                .sum(),
        );
    }
    let s = of(4)?;
    let segs = usize::from(be16(s, 6)?) / 2;
    let (ends, starts) = (s.get(14..)?, s.get(16 + segs * 2..)?);
    let pairs = ends.as_chunks::<2>().0.iter().zip(starts.as_chunks::<2>().0.iter()).take(segs);
    Some(
        pairs
            .map(|(e, s)| (u16::from_be_bytes([s[0], s[1]]), u16::from_be_bytes([e[0], e[1]])))
            // The last segment (0xFFFF) ends the list: it maps nothing.
            .filter(|&(start, end)| start <= end && start != 0xFFFF)
            .map(|(start, end)| u64::from(end - start) + 1)
            .sum(),
    )
}

/// An sfnt font from its tables: names from `name`, units per em from
/// `head`, glyphs from `maxp`, weight and width from `OS/2`, pitch and
/// slant from `post`, axes from `fvar`, characters from `cmap`.
fn describe(tables: &[Table]) -> Face {
    let has = |tag: &Tag| tables.iter().any(|t| &t.tag == tag);
    let names = names(&table(tables, b"name"));
    let name = |id: u16| names.iter().find(|n| n.0 == id).map(|n| n.1.clone());
    let mut families: Vec<String> = Vec::new();
    for (_, text) in names.iter().filter(|n| n.0 == 1) {
        if !families.contains(text) && families.len() < 8 {
            families.push(text.clone());
        }
    }
    let mut meta: Vec<(String, String)> = Vec::new();
    let mut add = |k: &str, v: Option<String>| meta.extend(v.map(|v| (k.to_string(), v)));
    add("tables", Some(tables.len().to_string()));
    let tags: Vec<_> = tables.iter().map(|t| String::from_utf8_lossy(&t.tag).into_owned()).collect();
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
    add("outlines", outlines.iter().find(|(t, _)| has(t)).map(|(_, n)| n.to_string()));
    if has(b"fvar") {
        let fvar = table(tables, b"fvar");
        let (at, size) = (be16(&fvar, 4).unwrap_or(0) as usize, be16(&fvar, 10).unwrap_or(0) as usize);
        let axes: Vec<String> = slice(&fvar, at, fvar.len())
            .chunks_exact(size.max(20))
            .take(usize::from(be16(&fvar, 8).unwrap_or(0)).min(MAX_AXES))
            .filter_map(|a| {
                Some(format!("{} {}–{}", String::from_utf8_lossy(&a[..4]).trim(), fixed(a, 4)?, fixed(a, 12)?))
            })
            .collect();
        add("variable", Some(if axes.is_empty() { "yes".into() } else { axes.join(", ") }));
    }
    let colour: Vec<&str> = [(b"COLR", "COLR"), (b"CBDT", "CBDT"), (b"sbix", "sbix"), (b"SVG ", "SVG")]
        .iter()
        .filter(|(t, _)| has(t))
        .map(|(_, n)| *n)
        .collect();
    add("colour glyphs", (!colour.is_empty()).then(|| colour.join(" ")));
    add("characters mapped", mapped(&table(tables, b"cmap")).filter(|&n| n > 0).map(|n| n.to_string()));
    add("copyright", name(0));
    add("manufacturer", name(8));
    add("designer", name(9));
    add("license", name(13));
    let notes = if has(b"head") {
        vec![]
    } else {
        vec!["the font's `head` table was not found: it may be a PostScript or a broken file".to_string()]
    };
    Face {
        families,
        style: name(2).unwrap_or_default(),
        glyphs: u32::from(be16(&table(tables, b"maxp"), 4).unwrap_or(0)),
        upem: be16(&table(tables, b"head"), 18).unwrap_or(0),
        meta,
        notes,
        drawable: false,
    }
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
        Some(s) => s.split(')').next()?.trim(),
        None => rest.trim_start_matches('/').split_ascii_whitespace().next()?,
    };
    (!value.is_empty()).then(|| value.chars().take(512).collect())
}

/// A PostScript Type 1 font, from its cleartext header: a PFA is that
/// text; a PFB wraps it in a segment (0x80, type 1, length LE). What
/// follows `eexec` is encrypted and is not read.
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
    let meta = [
        ("kind", Some("PostScript Type 1".to_string())),
        ("full name", full),
        ("PostScript name", ps),
        ("version", get("/version")),
        ("weight", weight),
        ("monospaced", get("/isFixedPitch").map(|v| if v == "true" { "yes" } else { "no" }.to_string())),
        ("italic angle", get("/ItalicAngle").map(|a| format!("{}°", a.trim_end_matches(".0")))),
    ];
    Face {
        families: family.into_iter().collect(),
        style,
        meta: meta.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect(),
        notes: vec!["a PostScript Type 1 font: the window cannot draw it, so its header alone is shown".into()],
        ..Face::default()
    }
}

/// A `.pfm`: the metrics of a Type 1 font for Windows, not a font — its
/// copyright (60 bytes at 6) and the face it measures (named at the
/// offset held at 105).
fn metrics(bytes: &[u8]) -> Face {
    let text = |b: &[u8]| {
        let s = String::from_utf8_lossy(b.split(|&c| c == 0).next().unwrap_or(&[])).trim().to_string();
        (!s.is_empty()).then_some(s)
    };
    let face = le32(bytes, 105).and_then(|at| text(slice(bytes, at as usize, 256)));
    let meta = [("kind", Some("Type 1 font metrics (PFM)".to_string())), ("copyright", text(slice(bytes, 6, 60)))];
    Face {
        families: face.into_iter().collect(),
        style: "metrics".into(),
        meta: meta.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect(),
        notes: vec!["a metrics file: the widths of a Type 1 font, whose outlines are in its .pfb or .pfa".into()],
        ..Face::default()
    }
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
        assert!(f.notes.is_empty() && f.drawable, "{:?}", f.notes);
    }

    #[test]
    fn an_sfnt_says_its_names_and_its_tables() {
        let f = parse(&sfnt_at(&tables("Test Sans"), 0), false);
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
        let f = parse(&[head, dir, data].concat(), false);
        the_test_font(&f);
        assert_eq!((meta(&f, "flavor"), meta(&f, "unpacked size")), ("TrueType", util::size(1024).as_str()));
    }

    #[test]
    fn a_collection_names_each_font_and_shows_the_first() {
        let (a, b) = (tables("Test Sans"), tables("Test Mono"));
        let first = sfnt_at(&a, 20);
        let second = sfnt_at(&b, 20 + first.len());
        let head = [&b"ttcf"[..], &[0, 1, 0, 0, 0, 0, 0, 2, 0, 0, 0, 20], &(20 + first.len() as u32).to_be_bytes()];
        let f = parse(&[head.concat(), first, second].concat(), false);
        the_test_font(&f);
        assert_eq!(meta(&f, "fonts in the collection"), "2");
        assert_eq!((meta(&f, "font 1"), meta(&f, "font 2")), ("Test Sans · Bold", "Test Mono · Bold"));
    }

    #[test]
    fn a_woff2_lists_its_tables_and_says_what_it_cannot_read() {
        let mut bytes = [&b"wOF2"[..], b"OTTO", &[0; 4], &[0, 4], &[0; 34]].concat();
        // `head` (1) and `CFF ` (13) by number; `glyf` (10) transformed, so
        // two lengths (the first of two bytes); then a spelled-out tag.
        bytes.extend([1, 54, 13, 0x81, 0x00, 10, 0x82, 0x10, 5, 63]);
        bytes.extend(b"DSIG\x08");
        let f = parse(&bytes, false);
        assert_eq!(meta(&f, "table tags"), "head CFF  glyf DSIG");
        assert_eq!((meta(&f, "tables"), meta(&f, "flavor")), ("4", "OpenType (CFF)"));
        assert!(f.families.is_empty() && f.glyphs == 0 && f.drawable);
        assert!(f.notes.len() == 1 && f.notes[0].contains("Brotli"), "{:?}", f.notes);
    }

    #[test]
    fn a_type_1_font_is_read_from_its_header() {
        let text = "%!PS-AdobeFont-1.0: C059-BdIta 1.00\n/FontInfo 9 dict dup begin\n/version (1.00) readonly def\n\
            /FullName (C059 Bold Italic) readonly def\n/FamilyName (C059) readonly def\n/Weight (Bold) readonly def\n\
            /ItalicAngle -15 def\n/isFixedPitch false def\nend readonly def\n/FontName /C059-BdIta def\n\
            currentfile eexec\n/FamilyName (hidden)";
        let pfb =
            [&[0x80, 1][..], &(text.len() as u32).to_le_bytes(), text.as_bytes(), &[0x80, 2, 9, 9, 9, 9]].concat();
        for bytes in [pfb.as_slice(), text.as_bytes()] {
            let f = parse(bytes, false);
            assert_eq!((f.families.as_slice(), f.style.as_str()), (&["C059".to_string()][..], "Bold Italic"));
            assert_eq!((meta(&f, "PostScript name"), meta(&f, "version")), ("C059-BdIta", "1.00"));
            assert_eq!((meta(&f, "italic angle"), meta(&f, "monospaced")), ("-15°", "no"));
            assert!(!f.drawable && !f.notes.iter().any(|n| n.contains("`head`")), "{:?}", f.notes);
        }
    }

    #[test]
    fn a_pfm_is_named_as_metrics() {
        let mut bytes = vec![0; 130];
        bytes[..6].copy_from_slice(&[0, 1, 130, 0, 0, 0]);
        bytes[105] = 117;
        bytes[117..121].copy_from_slice(b"C059");
        let f = parse(&bytes, false);
        assert_eq!((f.families.as_slice(), f.style.as_str()), (&["C059".to_string()][..], "metrics"));
        assert!(!f.drawable && f.notes[0].contains("metrics"));
    }

    /// Every prefix of every kind of font, and lengths that lie: read as
    /// less, never a panic.
    #[test]
    fn a_cut_or_lying_font_never_panics() {
        let font = sfnt_at(&tables("Test Sans"), 0);
        for cut in 0..font.len() {
            parse(&font[..cut], false);
            for magic in [&b"wOFF"[..], b"wOF2", b"ttcf", &[0x80, 1], b"%!"] {
                parse(&[magic, &font[..cut]].concat(), false);
                parse(&[magic, &vec![0xFF; cut]].concat(), true);
            }
        }
        let cut = parse(&font[..font.len() - 40], false);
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
