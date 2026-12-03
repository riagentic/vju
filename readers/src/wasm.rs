//! WebAssembly modules: their sections, their size and their imports.

use crate::registry;
use crate::schema::{Body, Doc, Section};
use crate::util;
use std::path::Path;

/// Read a `.wasm` module's section table.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("wasm").unwrap());
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if !bytes.starts_with(b"\x00asm") {
        return Err("not a WebAssembly module: the magic is missing".into());
    }
    if bytes.len() < 8 {
        return Err("the module's header is cut".into());
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let mut doc =
        fmt.doc(path).meta("size", util::size(bytes.len() as u64)).meta("binary version", version.to_string());
    let mut sections = Vec::new();
    let mut at = 8usize;
    let mut funcs = 0u32;
    let mut imports = 0u32;
    let mut exports = 0u32;
    while at < bytes.len() {
        let kind = bytes[at];
        at += 1;
        let (len, used) = leb(&bytes, at).ok_or("a section length is cut")?;
        at += used;
        let end = at + len;
        if end > bytes.len() {
            return Err(format!("the {} section runs past the file: it is cut", name(kind)));
        }
        let body = &bytes[at..end];
        match kind {
            2 => imports = count_entries(body),
            7 => exports = count_entries(body),
            3 => funcs = count_entries(body),
            _ => {}
        }
        sections.push(Section {
            name: name(kind).into(),
            offset: at as u64,
            size: len as u64,
            note: summary(kind, body),
        });
        at = end;
    }
    doc = doc.meta("sections", sections.len().to_string());
    if funcs > 0 {
        doc = doc.meta("functions", funcs.to_string());
    }
    if imports > 0 {
        doc = doc.meta("imports", imports.to_string());
    }
    if exports > 0 {
        doc = doc.meta("exports", exports.to_string());
    }
    Ok(doc.summary(format!("{} · {} sections", fmt.label(), sections.len())).body(Body::Sections { sections }))
}

fn name(kind: u8) -> &'static str {
    match kind {
        0 => "custom",
        1 => "type",
        2 => "import",
        3 => "function",
        4 => "table",
        5 => "memory",
        6 => "global",
        7 => "export",
        8 => "start",
        9 => "element",
        10 => "code",
        11 => "data",
        12 => "data count",
        _ => "unknown",
    }
}

fn summary(kind: u8, body: &[u8]) -> String {
    match kind {
        0 => {
            // A custom section's name comes first in it.
            let (len, used) = leb(body, 0).unwrap_or((0, 0));
            let s = body.get(used..used + len).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
            if s.is_empty() { "custom".into() } else { s }
        }
        5 => format!("{} memories", count_entries(body).min(16)),
        _ => String::new(),
    }
}

fn count_entries(body: &[u8]) -> u32 {
    leb(body, 0).map(|(n, _)| n as u32).unwrap_or(0)
}

fn leb(b: &[u8], at: usize) -> Option<(usize, usize)> {
    let mut v = 0usize;
    let mut shift = 0;
    for i in 0..5 {
        let byte = *b.get(at + i)?;
        v |= ((byte & 0x7f) as usize) << shift;
        if byte & 0x80 == 0 {
            return Some((v, i + 1));
        }
        shift += 7;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_module_lists_its_sections() {
        // magic, version, then a custom section named "name" and a type section of 0 entries.
        let mut b = b"\x00asm\x01\x00\x00\x00".to_vec();
        b.extend_from_slice(&[0, 5, 4, b'n', b'a', b'm', b'e']);
        b.extend_from_slice(&[1, 1, 0]);
        let d = std::env::temp_dir().join(format!("view-wasm-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.wasm");
        std::fs::write(&p, &b).unwrap();
        let doc = read(&p, Some("wasm")).unwrap();
        let Body::Sections { sections } = doc.body else { panic!("no sections") };
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].note, "name");
        assert_eq!(sections[1].name, "type");
    }
}
