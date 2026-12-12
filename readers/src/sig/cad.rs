//! How the `cad` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length.
//!
//! One part per reader module (`readers/src/{drawing,mesh,cloud,native,
//! cnc,eda}.rs`), each with the four questions the detector asks.

use super::Hit;

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB).
pub fn magic(head: &[u8]) -> Option<Hit> {
    drawing::magic(head)
        .or_else(|| mesh::magic(head))
        .or_else(|| cloud::magic(head))
        .or_else(|| native::magic(head))
        .or_else(|| cnc::magic(head))
        .or_else(|| eda::magic(head))
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    drawing::refine(id, head)
        .or_else(|| mesh::refine(id, head))
        .or_else(|| cloud::refine(id, head))
        .or_else(|| native::refine(id, head))
        .or_else(|| cnc::refine(id, head))
        .or_else(|| eda::refine(id, head))
}

/// A ZIP the core could not name: its members' names, and its
/// `mimetype` member's first bytes (empty when it has none).
pub fn zip(names: &[&str], mimetype: &[u8]) -> Option<Hit> {
    drawing::zip(names, mimetype)
        .or_else(|| mesh::zip(names, mimetype))
        .or_else(|| cloud::zip(names, mimetype))
        .or_else(|| native::zip(names, mimetype))
        .or_else(|| cnc::zip(names, mimetype))
        .or_else(|| eda::zip(names, mimetype))
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    drawing::text(text)
        .or_else(|| mesh::text(text))
        .or_else(|| cloud::text(text))
        .or_else(|| native::text(text))
        .or_else(|| cnc::text(text))
        .or_else(|| eda::text(text))
}

/// The text a head starts with, for a part that reads a refined text
/// kind (`xml`, `json`, `csv`…) by its words: the first 64 KB, leading
/// white space trimmed — what [`text`] is given.
#[allow(dead_code)]
fn words(head: &[u8]) -> std::borrow::Cow<'_, str> {
    match String::from_utf8_lossy(&head[..head.len().min(64 * 1024)]) {
        std::borrow::Cow::Borrowed(s) => std::borrow::Cow::Borrowed(s.trim_start()),
        std::borrow::Cow::Owned(s) => std::borrow::Cow::Owned(s.trim_start().to_string()),
    }
}

/// The name of an XML text's root element, without its namespace
/// prefix, and the element's own text (its tag, attributes included).
#[allow(dead_code)]
fn xml_root(text: &str) -> Option<(&str, &str)> {
    let mut rest = text;
    loop {
        let at = rest.find('<')?;
        rest = &rest[at + 1..];
        if rest.starts_with('?') || rest.starts_with('!') {
            continue;
        }
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        let name = tag.split(|c: char| c.is_whitespace() || c == '/').next()?;
        return Some((name.rsplit(':').next()?, tag));
    }
}

//
// ---- drawing: 2D CAD and exchange files (readers/src/drawing.rs) ----
//
mod drawing {
    #[allow(unused_imports)]
    use super::{Hit, hpgl, words, xml_root};

    pub fn magic(head: &[u8]) -> Option<Hit> {
        head.starts_with(b"AutoCAD Binary DXF\r\n\x1a\0").then_some(("dxf", "binary DXF sentinel"))
    }

    pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
        None
    }

    pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
        None
    }

    pub fn text(text: &str) -> Option<(Hit, bool)> {
        if hpgl(text) {
            return Some((("hpgl", "HP-GL instructions"), false));
        }
        // ISO 10303-21: a building when its schema is an IFC one.
        if text.starts_with("ISO-10303-21;") {
            let schema = text.find("FILE_SCHEMA").map(|i| &text[i..(i + 60).min(text.len())]).unwrap_or("");
            let ifc = schema.is_char_boundary(schema.len()) && schema.to_ascii_uppercase().contains("'IFC");
            return Some((
                if ifc { ("ifc", "a STEP file of an IFC schema") } else { ("step", "a STEP file's first record") },
                false,
            ));
        }
        // IGES: 80-column records, the first of the start section.
        let first = text.lines().next()?.as_bytes();
        if first.len() == 80
            && first[72] == b'S'
            && first[73..].iter().all(|c| *c == b' ' || c.is_ascii_digit())
            && first[79] == b'1'
        {
            return Some((("iges", "an IGES start record"), false));
        }
        None
    }
}

//
// ---- mesh: models and scenes (readers/src/mesh.rs) ----
//
/// HP-GL: it opens by initialising the plotter (after any printer
/// escapes), and goes on to pick a pen or move one.
fn hpgl(text: &str) -> bool {
    let head = &text.as_bytes()[..text.len().min(600)];
    let start = head.iter().position(|c| c.is_ascii_uppercase() && *c != b'X').unwrap_or(0);
    let body = &head[start..];
    let has = |w: &[u8]| body.windows(w.len()).any(|x| x == w);
    (body.starts_with(b"IN;")
        || body.starts_with(b"IN\n")
        || body.starts_with(b"IN\r")
        || body.starts_with(b"INPU")
        || body.starts_with(b"INSP")
        || body.starts_with(b"BPIN"))
        && (has(b"PU") || has(b"PD") || has(b"PA"))
        && (has(b"SP") || has(b"PD"))
}

mod mesh {
    #[allow(unused_imports)]
    use super::{Hit, words, xml_root};

    pub fn magic(_head: &[u8]) -> Option<Hit> {
        None
    }

    pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
        match id {
            "xml" => match xml_root(&words(head))?.0 {
                "amf" => Some(("amf3d", "an AMF document's root element")),
                "COLLADA" => Some(("dae", "a COLLADA document's root element")),
                "X3D" => Some(("x3d", "an X3D document's root element")),
                _ => None,
            },
            "json" => gltf(&words(head)),
            _ => None,
        }
    }

    /// A glTF document: its `asset` with a version, and one of the
    /// lists only a glTF has.
    fn gltf(text: &str) -> Option<Hit> {
        let has = |key: &str| text.contains(key);
        (text.starts_with('{')
            && has("\"asset\"")
            && has("\"version\"")
            && (has("\"scenes\"")
                || has("\"nodes\"")
                || has("\"meshes\"")
                || has("\"buffers\"")
                || has("\"accessors\"")))
        .then_some(("gltf", "a glTF document's asset and scene lists"))
    }

    pub fn zip(names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
        // An AMF is often stored zipped, alone in its archive.
        (names.len() == 1 && names[0].ends_with(".amf")).then_some(("amf3d", "a ZIP holding one AMF document"))
    }

    pub fn text(text: &str) -> Option<(Hit, bool)> {
        // The first line that is no comment.
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
        let first = lines.next()?;
        let numbers =
            |l: &str, n: usize| l.split_whitespace().take(n).filter(|w| w.parse::<f64>().is_ok()).count() == n;
        // `OFF`, alone or with its counts; then numbers.
        let (key, rest) = first.split_once(char::is_whitespace).unwrap_or((first, ""));
        if matches!(key, "OFF" | "COFF" | "NOFF" | "CNOFF" | "STOFF")
            && (numbers(rest, 3) || rest.trim().is_empty() && lines.next().is_some_and(|l| numbers(l, 3)))
        {
            return Some((("off", "an OFF mesh header"), false));
        }
        if key == "newmtl" && !rest.trim().is_empty() {
            return Some((("mtl", "a material library's first material"), false));
        }
        if text.starts_with("#VRML V") || text.starts_with("#X3D V") {
            return Some((("vrml", "a VRML world's header line"), false));
        }
        // A glTF too long for the core to parse whole.
        if let Some(hit) = gltf(text) {
            return Some((hit, false));
        }
        None
    }
}

//
// ---- cloud: voxels, point clouds, motion and scene descriptions (readers/src/cloud.rs) ----
//
mod cloud {
    #[allow(unused_imports)]
    use super::{Hit, words, xml_root};

    pub fn magic(head: &[u8]) -> Option<Hit> {
        // `VOX `, a version, then the main chunk.
        if head.starts_with(b"VOX ") && head.get(8..12) == Some(b"MAIN") {
            return Some(("vox", "MagicaVoxel header"));
        }
        // A PCD's points may be bytes: its header is still text.
        let text = match std::str::from_utf8(head) {
            Ok(text) => text,
            Err(e) => std::str::from_utf8(&head[..e.valid_up_to()]).unwrap_or(""),
        };
        pcd(text)
    }

    /// PCD: its comment line, or its version line, before the fields.
    fn pcd(text: &str) -> Option<Hit> {
        ((text.starts_with("# .PCD") || text.starts_with("VERSION ")) && text.contains("\nFIELDS "))
            .then_some(("pcdcloud", "a PCD header"))
    }

    pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
        None
    }

    pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
        None
    }

    pub fn text(text: &str) -> Option<(Hit, bool)> {
        if let Some(hit) = pcd(text) {
            return Some((hit, false));
        }
        // BVH: the skeleton's heading, then its root.
        let mut words = text.split_whitespace();
        (words.next() == Some("HIERARCHY") && words.next() == Some("ROOT"))
            .then_some((("bvh", "a BVH skeleton's heading"), false))
    }
}

//
// ---- native: CAD applications' own files (readers/src/native.rs) ----
//
mod native {
    #[allow(unused_imports)]
    use super::{Hit, words, xml_root};

    pub fn magic(_head: &[u8]) -> Option<Hit> {
        None
    }

    pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
        None
    }

    pub fn zip(names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
        // FreeCAD: its document, beside its view settings or shapes.
        let has = |n: &str| names.contains(&n);
        (has("Document.xml")
            && (has("GuiDocument.xml") || names.iter().any(|n| n.starts_with("thumbnails/") || n.ends_with(".brp"))))
        .then_some(("fcstd", "a FreeCAD document's members"))
    }

    pub fn text(_text: &str) -> Option<(Hit, bool)> {
        None
    }
}

//
// ---- cnc: toolpaths, print slices and stitch patterns (readers/src/cnc.rs) ----
//
mod cnc {
    #[allow(unused_imports)]
    use super::{Hit, words, xml_root};

    pub fn magic(head: &[u8]) -> Option<Hit> {
        if head.starts_with(b"#PES0") || head.starts_with(b"#PEC0") {
            return Some(("pes", "Brother embroidery header"));
        }
        // Tajima: a label of sixteen characters, then the stitch count.
        (head.starts_with(b"LA:") && head.get(20..23) == Some(b"ST:")).then_some(("dst", "Tajima embroidery header"))
    }

    pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
        None
    }

    pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
        None
    }

    pub fn text(text: &str) -> Option<(Hit, bool)> {
        if text.starts_with("LA:") && text.get(20..23) == Some("ST:") {
            return Some((("dst", "Tajima embroidery header"), false));
        }
        gcode(text).then_some((("gcode", "lines of G and M words with coordinates"), false))
    }

    /// G-code: among the first lines, several that are nothing but
    /// machine words and begin with a G or an M, one of them moving an
    /// axis. A Gerber's `*` line ends and a drill file's `M48` are not.
    fn gcode(text: &str) -> bool {
        let (mut commands, mut moves) = (0, 0);
        for line in text.lines().take(400) {
            let line = line.trim();
            if line.ends_with('*') || line.starts_with("M48") || line.starts_with("%F") || line.starts_with("%M") {
                return false;
            }
            // Without its comments and line number.
            let code = line.split(';').next().unwrap_or("").split('(').next().unwrap_or("").trim();
            let code =
                code.strip_prefix('N').map_or(code, |c| c.trim_start_matches(|d: char| d.is_ascii_digit()).trim());
            let mut chars = code.chars();
            let machine = code.len() >= 2
                && matches!(chars.next(), Some('G' | 'M'))
                && chars.next().is_some_and(|c| c.is_ascii_digit())
                && code
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, ' ' | '.' | '-' | '+' | '\t'));
            if machine {
                commands += 1;
                moves += usize::from(code.contains(['X', 'Y', 'Z']));
            } else if !code.is_empty() && !code.starts_with(['%', 'O', 'T', 'S', 'F', 'X', 'Y', 'Z']) {
                // Words that are no program.
                return false;
            }
            if commands >= 3 && moves >= 1 {
                return true;
            }
        }
        false
    }
}

//
// ---- eda: electronics design (readers/src/eda.rs) ----
//
mod eda {
    #[allow(unused_imports)]
    use super::{Hit, words, xml_root};

    pub fn magic(head: &[u8]) -> Option<Hit> {
        // GDSII: a six-byte header record, then the library's dates.
        (head.starts_with(&[0, 6, 0, 2]) && head.get(6..10) == Some(&[0, 28, 1, 2]))
            .then_some(("gds", "GDSII header record"))
    }

    pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
        None
    }

    pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
        None
    }

    pub fn text(text: &str) -> Option<(Hit, bool)> {
        let head = &text[..text.char_indices().nth(4000).map_or(text.len(), |c| c.0)];
        // Gerber: its format or unit statement, between `%` and `*%`.
        if (head.contains("%FS") || head.contains("%MO")) && head.contains("*%") {
            return Some((("gerber", "a Gerber format statement"), false));
        }
        // KiCad: one list, named for what the file is.
        if head.starts_with("(kicad_pcb") {
            return Some((("kicadpcb", "a KiCad board's first list"), false));
        }
        if head.starts_with("(footprint ") || head.starts_with("(module ") && head.contains("(layer ") {
            return Some((("kicadmod", "a KiCad footprint's first list"), false));
        }
        // Excellon: the header's first command.
        let first = head.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with(';'))?;
        if first == "M48" {
            return Some((("excellon", "an Excellon header's M48"), false));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_xml_root_is_found_past_its_prologue() {
        let x = "<?xml version=\"1.0\"?>\n<!-- made by hand -->\n<!DOCTYPE a>\n<c:COLLADA version=\"1.4.1\">\n<asset/>";
        assert_eq!(xml_root(x), Some(("COLLADA", "c:COLLADA version=\"1.4.1\"")));
        assert_eq!(xml_root("<a/>").map(|r| r.0), Some("a"));
        assert_eq!(xml_root("no tags"), None);
        assert_eq!(words(b"  \n hello"), "hello");
    }
}
