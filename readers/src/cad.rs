//! Drawings, 3D models and machine files. One module per kind of file
//! reads them — `drawing` (2D CAD and exchange files), `mesh` (models and
//! scenes), `cloud` (voxels, point clouds, motion), `native` (CAD
//! applications' own files), `cnc` (toolpaths, slices, stitches), `eda`
//! (boards, schematics, masks) — and two renderers draw them: `render3d`
//! for everything with depth, `draw2d` for all line work. What they
//! share is here.

use crate::registry;
use crate::schema::{Body, Doc, Node};
use crate::util;
use crate::{cloud, cnc, drawing, eda, mesh, native};
use std::path::Path;

/// Read a drawing, a model or a machine file.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let id = id.as_str();
    let fmt = registry::by_id(id).unwrap_or_else(|| registry::by_id("dxf").unwrap());
    let readers: [(&[&str], Reader); 6] = [
        (drawing::IDS, drawing::read_as),
        (mesh::IDS, mesh::read_as),
        (cloud::IDS, cloud::read_as),
        (native::IDS, native::read_as),
        (cnc::IDS, cnc::read_as),
        (eda::IDS, eda::read_as),
    ];
    let Some((_, reader)) = readers.iter().find(|(ids, _)| ids.contains(&id)) else {
        return Err(format!("no drawing reader for {id}"));
    };
    let bytes = crate::read_unmarked(path)?;
    let doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    Ok(reader(id, doc, &bytes, path))
}

/// One module's reader: the format's id, the document so far, the
/// file's bytes and its path (for a file that names a sibling).
type Reader = fn(&str, Doc, &[u8], &Path) -> Doc;

// ---- bytes ----

/// `N` bytes at `at`, when the file has them.
pub(crate) fn bytes_at<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..at.checked_add(N)?)?.try_into().ok()
}

macro_rules! numbers_at {
    ($($name:ident: $t:ty, $from:ident;)*) => {$(
        /// The number at `at`, when the file has its bytes.
        #[allow(dead_code)]
        pub(crate) fn $name(b: &[u8], at: usize) -> Option<$t> {
            bytes_at(b, at).map(<$t>::$from)
        }
    )*};
}

numbers_at! {
    u16le: u16, from_le_bytes; i16le: i16, from_le_bytes; u32le: u32, from_le_bytes; i32le: i32, from_le_bytes;
    u64le: u64, from_le_bytes; i64le: i64, from_le_bytes; f32le: f32, from_le_bytes; f64le: f64, from_le_bytes;
    u16be: u16, from_be_bytes; i16be: i16, from_be_bytes; u32be: u32, from_be_bytes; i32be: i32, from_be_bytes;
    u64be: u64, from_be_bytes; i64be: i64, from_be_bytes; f32be: f32, from_be_bytes; f64be: f64, from_be_bytes;
}

/// The text up to the first NUL (or the end) of `b`, as Latin-1 keeps
/// every byte: a fixed-width name field.
#[allow(dead_code)]
pub(crate) fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    util::decode(&b[..end]).0.trim().to_string()
}

/// Every number in `s`, split at white space and commas; a word that is
/// no number is skipped.
#[allow(dead_code)]
pub(crate) fn numbers(s: &str) -> impl Iterator<Item = f64> + '_ {
    s.split(|c: char| c.is_whitespace() || c == ',').filter_map(|w| w.parse().ok())
}

// ---- colours ----

/// A colour from its three channels.
#[allow(dead_code)]
pub(crate) fn rgb(r: u8, g: u8, b: u8) -> u32 {
    u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
}

/// A colour from three channels of 0 to 1 (a material's diffuse).
#[allow(dead_code)]
pub(crate) fn rgb_f(r: f32, g: f32, b: f32) -> u32 {
    let ch = |v: f32| if v.is_nan() { 0 } else { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
    rgb(ch(r), ch(g), ch(b))
}

/// A colour for the place `t` (0 to 1) between two ends: blue, cyan,
/// green, yellow, red — a height, a layer, a time.
#[allow(dead_code)]
pub(crate) fn ramp(t: f32) -> u32 {
    const STOPS: [u32; 5] = [0x30_4ffe, 0x00_b8d4, 0x2e_b85c, 0xf4_b400, 0xe5_3935];
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) } * 4.0;
    let i = (t as usize).min(3);
    crate::render3d::mix(STOPS[i], STOPS[i + 1], t - i as f32)
}

/// The `i`-th of ten colours told apart on white and on black: one per
/// layer, tool or net.
#[allow(dead_code)]
pub(crate) fn tint(i: usize) -> u32 {
    const TINTS: [u32; 10] =
        [0xe5_3935, 0x1e_88e5, 0x43_a047, 0xfb_8c00, 0x8e_24aa, 0x00_acc1, 0xd8_1b60, 0x7c_b342, 0x6d_4c41, 0x54_6e7a];
    TINTS[i % TINTS.len()]
}

// ---- pictures a file carries ----

/// What picture `b` starts with, of the kinds the window draws itself:
/// its MIME type, width and height.
#[allow(dead_code)]
pub(crate) fn picture_kind(b: &[u8]) -> Option<(&'static str, u32, u32)> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("image/png", u32be(b, 16)?, u32be(b, 20)?));
    }
    if b.starts_with(b"BM") {
        return Some(("image/bmp", u32le(b, 18)?, i32le(b, 22)?.unsigned_abs()));
    }
    if b.starts_with(b"GIF8") {
        return Some(("image/gif", u32::from(u16le(b, 6)?), u32::from(u16le(b, 8)?)));
    }
    if b.starts_with(b"\xff\xd8") {
        // The frame header (SOF0…SOF15, but not the tables that share
        // the range) says the size; segments before it are skipped.
        let mut at = 2;
        for _ in 0..4096 {
            let (marker, len) = (*b.get(at + 1)?, usize::from(u16be(b, at + 2)?));
            if *b.get(at)? != 0xff {
                return None;
            }
            if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
                return Some(("image/jpeg", u32::from(u16be(b, at + 7)?), u32::from(u16be(b, at + 5)?)));
            }
            at += 2 + len.max(2);
        }
    }
    None
}

/// The first whole PNG inside `b` at or after `from`: an application's
/// own preview of its file.
#[allow(dead_code)]
pub(crate) fn find_png(b: &[u8], from: usize) -> Option<&[u8]> {
    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    let start = from + b.get(from..)?.windows(SIG.len()).position(|w| w == SIG)?;
    let mut at = start + SIG.len();
    // Chunk by chunk to IEND: a length, a type, the data, a checksum.
    for _ in 0..100_000 {
        let len = u32be(b, at)? as usize;
        let kind = b.get(at + 4..at + 8)?;
        at = at.checked_add(12)?.checked_add(len)?;
        if kind == b"IEND" {
            return b.get(start..at);
        }
    }
    None
}

/// A picture the file carries, as the document's body, with its kind
/// and size as `(body, "256 × 256 PNG")`; `None` when it is no picture
/// the window draws.
#[allow(dead_code)]
pub(crate) fn embedded(picture: &[u8]) -> Option<(Body, String)> {
    let (mime, width, height) = picture_kind(picture)?;
    if width == 0 || height == 0 {
        return None;
    }
    let kind = mime.trim_start_matches("image/").to_ascii_uppercase();
    Some((
        Body::Image { src: util::data_url(mime, picture), width, height, frames: 1 },
        format!("{width} × {height} {kind}"),
    ))
}

/// Pixels as a PNG: `rgba` is four bytes a pixel, row by row from the
/// top. `None` when the size and the bytes disagree.
#[allow(dead_code)]
pub(crate) fn png(width: u32, height: u32, rgba: Vec<u8>) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_raw(width, height, rgba)?.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// Pixels as the document's body (see [`png`]).
#[allow(dead_code)]
pub(crate) fn pixels(width: u32, height: u32, rgba: Vec<u8>) -> Option<Body> {
    let png = png(width, height, rgba)?;
    Some(Body::Image { src: util::data_url("image/png", &png), width, height, frames: 1 })
}

// ---- ZIP packages ----

/// A ZIP's members; `None` when it is no whole ZIP.
pub(crate) fn zip_members(b: &[u8]) -> Option<Vec<crate::zip::Member>> {
    crate::zip::zip_members(b).ok().map(|d| d.members)
}

/// One member's bytes, by its exact name.
pub(crate) fn zip_read(b: &[u8], name: &str) -> Option<Vec<u8>> {
    crate::zip::zip_read(b, name).ok()
}

// ---- facts ----

/// A document whose content is what the file's header says: `nodes` as a
/// tree, and `said` — one sentence on what is shown and what is not —
/// as its first note.
#[allow(dead_code)]
pub(crate) fn facts(doc: Doc, said: &str, nodes: Vec<Node>) -> Doc {
    doc.note(said).body(Body::Tree { nodes })
}

// ---- XML ----

/// One piece of an XML text.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Xml<'a> {
    /// `<name attrs>`, or `<name attrs/>` when `empty`.
    Open { name: &'a str, attrs: &'a str, empty: bool },
    /// `</name>`.
    Close(&'a str),
    /// The characters between tags, as written (see [`unescape`]).
    Text(&'a str),
}

/// The tags and text of `s`, in order: comments, declarations and
/// processing instructions skipped, a CDATA section given as text. No
/// tree is built and nothing is checked — a cut or broken file gives
/// what it has.
#[allow(dead_code)]
pub(crate) fn xml(s: &str) -> impl Iterator<Item = Xml<'_>> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        loop {
            let rest = s.get(at..).filter(|r| !r.is_empty())?;
            let skip_past = |end: &str| rest.find(end).map_or(rest.len(), |i| i + end.len());
            if let Some(body) = rest.strip_prefix("<![CDATA[") {
                let end = body.find("]]>").unwrap_or(body.len());
                at += skip_past("]]>");
                return Some(Xml::Text(&body[..end]));
            }
            if rest.starts_with("<!--") {
                at += skip_past("-->");
            } else if rest.starts_with("<?") {
                at += skip_past("?>");
            } else if rest.starts_with("<!") {
                at += skip_past(">");
            } else if let Some(body) = rest.strip_prefix("</") {
                let end = body.find('>').unwrap_or(body.len());
                at += skip_past(">");
                return Some(Xml::Close(body[..end].trim()));
            } else if let Some(body) = rest.strip_prefix('<') {
                // The tag ends at the first `>` outside a quoted value.
                let mut quote = None;
                let end = body
                    .char_indices()
                    .find(|(_, c)| match quote {
                        Some(q) => {
                            if *c == q {
                                quote = None;
                            }
                            false
                        }
                        None if *c == '"' || *c == '\'' => {
                            quote = Some(*c);
                            false
                        }
                        None => *c == '>',
                    })
                    .map_or(body.len(), |(i, _)| i);
                at += (end + 2).min(rest.len());
                let tag = &body[..end];
                let (tag, empty) = match tag.strip_suffix('/') {
                    Some(t) => (t, true),
                    None => (tag, false),
                };
                let cut = tag.find(char::is_whitespace).unwrap_or(tag.len());
                return Some(Xml::Open { name: &tag[..cut], attrs: tag[cut..].trim(), empty });
            } else {
                let end = rest.find('<').unwrap_or(rest.len());
                at += end;
                return Some(Xml::Text(&rest[..end]));
            }
        }
    })
}

/// A tag's name without its namespace prefix.
#[allow(dead_code)]
pub(crate) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// The value of the attribute `name` among a tag's `attrs`.
#[allow(dead_code)]
pub(crate) fn attr(attrs: &str, name: &str) -> Option<String> {
    let mut rest = attrs;
    loop {
        rest = rest.trim_start();
        let eq = rest.find('=')?;
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let value = &after[1..];
        let end = value.find(quote)?;
        if key == name {
            return Some(unescape(&value[..end]));
        }
        rest = &value[end + 1..];
    }
}

/// The attribute `name` as a number.
#[allow(dead_code)]
pub(crate) fn attr_f(attrs: &str, name: &str) -> Option<f64> {
    attr(attrs, name)?.trim().parse().ok()
}

/// XML text with its entities read: `&lt;`, `&amp;`, `&#65;`, `&#x41;`.
#[allow(dead_code)]
pub(crate) fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|e| *e <= 10);
        let ch = end.and_then(|e| match &rest[1..e] {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => {
                let code = match n.strip_prefix("#x").or_else(|| n.strip_prefix("#X")) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => n.strip_prefix('#')?.parse().ok(),
                };
                code.and_then(char::from_u32)
            }
        });
        match (ch, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A ZIP of stored members, for the tests of the formats that are one.
#[cfg(test)]
pub(crate) fn zip_of(members: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (name, data) in members {
        let at = out.len() as u32;
        let sizes = [(data.len() as u32).to_le_bytes(), (data.len() as u32).to_le_bytes()].concat();
        let tail = [&[0u8; 4][..], &sizes, &(name.len() as u16).to_le_bytes(), &[0, 0]].concat();
        out.extend([&b"PK\x03\x04\x14\0\0\0\0\0\0\0\0\0"[..], &tail, name.as_bytes(), data].concat());
        dir.extend(
            [&b"PK\x01\x02\x14\0\x14\0\0\0\0\0\0\0\0\0"[..], &tail, &[0u8; 10], &at.to_le_bytes(), name.as_bytes()]
                .concat(),
        );
    }
    let n = (members.len() as u16).to_le_bytes();
    let end = [
        &b"PK\x05\x06\0\0\0\0"[..],
        &n,
        &n,
        &(dir.len() as u32).to_le_bytes(),
        &(out.len() as u32).to_le_bytes(),
        &[0, 0],
    ]
    .concat();
    [out, dir, end].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_where_the_file_has_them() {
        let b = [1u8, 2, 3, 4, 0, 0, 128, 63];
        assert_eq!((u16le(&b, 0), u16be(&b, 0), u32le(&b, 0)), (Some(0x0201), Some(0x0102), Some(0x04030201)));
        assert_eq!((f32le(&b, 4), u32le(&b, 5), u16le(&b, usize::MAX)), (Some(1.0), None, None));
        assert_eq!(cstr(b"Cube\0junk"), "Cube");
        assert_eq!(numbers("1, 2.5\t-3e2 x 4").collect::<Vec<_>>(), [1.0, 2.5, -300.0, 4.0]);
        assert_eq!(
            (rgb_f(1.0, 0.5, f32::NAN), ramp(0.0), ramp(1.0), ramp(f32::NAN)),
            (0xff8000, 0x304ffe, 0xe53935, 0x304ffe)
        );
        assert_ne!(tint(0), tint(9));
        assert_eq!(tint(3), tint(13));
    }

    #[test]
    fn xml_is_read_tag_by_tag() {
        let s = "<?xml version=\"1.0\"?><!-- c --><a:mesh unit='mm' name=\"a &gt; b\"><v x=\"1\" y=\"2>3\"/>t &amp; u\
                 <![CDATA[<raw>]]></a:mesh>";
        let all: Vec<Xml> = xml(s).collect();
        assert_eq!(
            all,
            [
                Xml::Open { name: "a:mesh", attrs: "unit='mm' name=\"a &gt; b\"", empty: false },
                Xml::Open { name: "v", attrs: "x=\"1\" y=\"2>3\"", empty: true },
                Xml::Text("t &amp; u"),
                Xml::Text("<raw>"),
                Xml::Close("a:mesh"),
            ]
        );
        let Xml::Open { name, attrs, .. } = all[0] else { panic!() };
        assert_eq!(
            (local(name), attr(attrs, "unit"), attr(attrs, "name")),
            ("mesh", Some("mm".into()), Some("a > b".into()))
        );
        assert_eq!((attr(attrs, "nam"), attr_f("x=\"1.5\"", "x")), (None, Some(1.5)));
        assert_eq!(unescape("&#65;&#x42;&amp;&nope;&"), "AB&&nope;&");
        // A cut file gives what it has, and ends.
        for end in 0..s.len() {
            if s.is_char_boundary(end) {
                assert!(xml(&s[..end]).count() <= 5);
            }
        }
    }

    #[test]
    fn a_picture_inside_a_file_is_found_and_sized() {
        let png = png(3, 2, vec![255; 24]).unwrap();
        assert_eq!(picture_kind(&png), Some(("image/png", 3, 2)));
        let file = [&b"header"[..], &png, b"trailer"].concat();
        assert_eq!(find_png(&file, 0), Some(&png[..]));
        assert_eq!(find_png(&file[..file.len() - 10], 0), None);
        let (body, said) = embedded(&png).unwrap();
        assert_eq!(said, "3 × 2 PNG");
        assert!(matches!(body, Body::Image { width: 3, height: 2, .. }));
        let jpeg = b"\xff\xd8\xff\xe0\x00\x04ab\xff\xc0\x00\x0b\x08\x00\x10\x00\x20\x01\x01\x11\x00";
        assert_eq!(picture_kind(jpeg), Some(("image/jpeg", 32, 16)));
        assert_eq!((picture_kind(b"\xff\xd8\xff"), embedded(b"nothing")), (None, None));
        assert!(pixels(2, 2, vec![0; 3]).is_none());
    }
}
