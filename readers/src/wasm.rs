//! WebAssembly modules: what a module asks of its host and offers it —
//! imports and exports with their signatures, memories and tables with
//! their limits — who built it (the `producers` section), and its
//! sections. A component is named as one and its sections listed by
//! kind. Every count and length is checked; nothing is instantiated.

use crate::binkit::{LIST, group};
use crate::registry;
use crate::schema::{Body, Doc, Node};
use crate::util;
use std::path::Path;

/// Bytes read front to back: every take is checked, a cut is `None`.
struct Cur<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Cur<'a> {
    fn u8(&mut self) -> Option<u8> {
        let c = *self.b.get(self.at)?;
        self.at += 1;
        Some(c)
    }

    /// An unsigned LEB128 of at most ten bytes.
    fn leb(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..10 {
            let c = self.u8()?;
            v |= u64::from(c & 0x7f) << (7 * i);
            if c & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }

    fn take(&mut self, n: u64) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(usize::try_from(n).ok()?)?)?;
        self.at += s.len();
        Some(s)
    }

    /// A length-prefixed name.
    fn name(&mut self) -> Option<String> {
        let n = self.leb()?;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }

    fn done(&self) -> bool {
        self.at >= self.b.len()
    }
}

fn valtype(t: u8) -> String {
    match t {
        0x7f => "i32".into(),
        0x7e => "i64".into(),
        0x7d => "f32".into(),
        0x7c => "f64".into(),
        0x7b => "v128".into(),
        0x70 => "funcref".into(),
        0x6f => "externref".into(),
        _ => format!("type 0x{t:02x}"),
    }
}

/// Limits: a flags byte (has a maximum, shared, 64-bit), then the bounds.
fn limits(c: &mut Cur, unit: &str, bytes: u64) -> Option<String> {
    let flags = c.u8()?;
    let min = c.leb()?;
    let max = if flags & 1 != 0 { Some(c.leb()?) } else { None };
    let size = |n: u64| if bytes > 0 { format!(" ({})", util::size(n.saturating_mul(bytes))) } else { String::new() };
    let mut s = format!("{min} {unit}{}", size(min));
    match max {
        Some(max) => s.push_str(&format!(" to {max}{}", size(max))),
        None => s.push_str(", no maximum"),
    }
    for (bit, word) in [(2, "shared"), (4, "64-bit")] {
        if flags & bit != 0 {
            s.push_str(&format!(", {word}"));
        }
    }
    Some(s)
}

/// What a module's sections said.
#[derive(Default)]
struct Module {
    /// Each function type, as `(i32, i32) -> i32`.
    types: Vec<String>,
    /// The type index of every function, imported ones first.
    funcs: Vec<u64>,
    imported_funcs: usize,
    imports: Vec<(String, String)>,
    exports: Vec<(String, String)>,
    n_imports: u64,
    n_exports: u64,
    memories: Vec<String>,
    tables: Vec<String>,
    globals: u64,
    start: Option<u64>,
    code: (u64, u64),
    data: (u64, u64),
    elements: u64,
    /// Function names from the `name` section.
    names: Vec<(u64, String)>,
    module_name: Option<String>,
    producers: Vec<(String, String)>,
    features: Vec<String>,
    debug: Vec<String>,
    source_map: Option<String>,
}

impl Module {
    fn signature(&self, type_index: u64) -> String {
        self.types.get(type_index as usize).cloned().unwrap_or_else(|| format!("type {type_index}"))
    }

    /// One section's body; a cut or odd one stops quietly where it is.
    fn section(&mut self, id: u8, body: &[u8]) -> Option<String> {
        let mut c = Cur { b: body, at: 0 };
        match id {
            0 => return self.custom(&mut c),
            1 => {
                let n = c.leb()?;
                for _ in 0..n {
                    // Only plain function types are spelled out.
                    if c.u8()? != 0x60 {
                        self.types.push("(a type this reader does not spell out)".into());
                        return Some(format!("{n} types"));
                    }
                    let side = |c: &mut Cur| -> Option<Vec<String>> {
                        let n = c.leb()?;
                        (0..n).map(|_| c.u8().map(valtype)).collect()
                    };
                    let (params, results) = (side(&mut c)?, side(&mut c)?);
                    let mut s = format!("({})", params.join(", "));
                    if !results.is_empty() {
                        s.push_str(&format!(" -> {}", results.join(", ")));
                    }
                    if self.types.len() < 1 << 16 {
                        self.types.push(s);
                    }
                }
                return Some(format!("{n} types"));
            }
            2 => {
                self.n_imports = c.leb()?;
                for _ in 0..self.n_imports {
                    let name = format!("{}.{}", c.name()?, c.name()?);
                    let what = match c.u8()? {
                        0 => {
                            let t = c.leb()?;
                            self.funcs.push(t);
                            self.imported_funcs += 1;
                            format!("func {}", self.signature(t))
                        }
                        1 => format!("table of {}: {}", valtype(c.u8()?), limits(&mut c, "elements", 0)?),
                        2 => format!("memory: {}", limits(&mut c, "pages", 65536)?),
                        3 => {
                            let t = valtype(c.u8()?);
                            format!("global {}{t}", if c.u8()? == 1 { "mut " } else { "" })
                        }
                        4 => {
                            c.u8()?;
                            format!("tag {}", self.signature(c.leb()?))
                        }
                        _ => return None,
                    };
                    if self.imports.len() < LIST {
                        self.imports.push((name, what));
                    }
                }
                return Some(format!("{} imports", self.n_imports));
            }
            3 => {
                let n = c.leb()?;
                for _ in 0..n {
                    let t = c.leb()?;
                    if self.funcs.len() < 1 << 20 {
                        self.funcs.push(t);
                    }
                }
                return Some(format!("{n} functions"));
            }
            4 => {
                for _ in 0..c.leb()?.min(64) {
                    // A table with an initialiser opens with 0x40 0x00.
                    if c.b.get(c.at) == Some(&0x40) {
                        break;
                    }
                    let t = valtype(c.u8()?);
                    self.tables.push(format!("{t}: {}", limits(&mut c, "elements", 0)?));
                }
            }
            5 => {
                for _ in 0..c.leb()?.min(64) {
                    self.memories.push(limits(&mut c, "pages", 65536)?);
                }
            }
            6 => self.globals = c.leb()?,
            7 => {
                self.n_exports = c.leb()?;
                for _ in 0..self.n_exports {
                    let (name, kind, index) = (c.name()?, c.u8()?, c.leb()?);
                    let what = match kind {
                        0 => format!(
                            "func {}",
                            self.funcs.get(index as usize).map_or_else(|| format!("#{index}"), |t| self.signature(*t))
                        ),
                        1 => format!("table {index}"),
                        2 => format!("memory {index}"),
                        3 => format!("global {index}"),
                        4 => format!("tag {index}"),
                        _ => return None,
                    };
                    if self.exports.len() < LIST {
                        self.exports.push((name, what));
                    }
                }
                return Some(format!("{} exports", self.n_exports));
            }
            8 => self.start = Some(c.leb()?),
            9 => self.elements = c.leb()?,
            10 => self.code = (c.leb()?, body.len() as u64),
            11 => self.data = (c.leb()?, body.len() as u64),
            _ => {}
        }
        None
    }

    /// A custom section: its name, and what the well-known ones hold.
    fn custom(&mut self, c: &mut Cur) -> Option<String> {
        let name = c.name()?;
        match name.as_str() {
            "name" => {
                while !c.done() {
                    let (id, len) = (c.u8()?, c.leb()?);
                    let mut sub = Cur { b: c.take(len)?, at: 0 };
                    match id {
                        0 => self.module_name = sub.name(),
                        1 => {
                            for _ in 0..sub.leb()? {
                                let (index, name) = (sub.leb()?, sub.name()?);
                                if self.names.len() < 1 << 16 {
                                    self.names.push((index, name));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            "producers" => {
                for _ in 0..c.leb()?.min(16) {
                    let field = c.name()?;
                    for _ in 0..c.leb()?.min(64) {
                        let (tool, version) = (c.name()?, c.name()?);
                        self.producers.push((field.clone(), format!("{tool} {version}").trim().to_string()));
                    }
                }
            }
            "target_features" => {
                for _ in 0..c.leb()?.min(256) {
                    let (prefix, feature) = (c.u8()?, c.name()?);
                    self.features.push(if prefix == b'-' { format!("no {feature}") } else { feature });
                }
            }
            "sourceMappingURL" => self.source_map = c.name(),
            n if n.starts_with(".debug_") => self.debug.push(n.to_string()),
            _ => {}
        }
        Some(name)
    }
}

fn section_name(kind: u8) -> &'static str {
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
        13 => "tag",
        _ => "unknown",
    }
}

fn component_section(kind: u8) -> &'static str {
    match kind {
        0 => "custom",
        1 => "core module",
        2 => "core instance",
        3 => "core type",
        4 => "component",
        5 => "instance",
        6 => "alias",
        7 => "type",
        8 => "canonical function",
        9 => "start",
        10 => "import",
        11 => "export",
        12 => "value",
        _ => "unknown",
    }
}

/// Read a `.wasm` file: a core module, or a component.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("wasm").unwrap());
    let bytes = crate::read_file(path)?;
    core(fmt.doc(path), &bytes)
}

/// [`read`] over the file's bytes, filling `doc`.
pub fn core(doc: Doc, bytes: &[u8]) -> Result<Doc, String> {
    if !bytes.starts_with(b"\x00asm") {
        return Err("not a WebAssembly module: the magic is missing".into());
    }
    if bytes.len() < 8 {
        return Err("the module's header is cut".into());
    }
    // A component's version field holds a layer: `0d 00 01 00`.
    let component = bytes[6..8] == [1, 0];
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    let mut doc = doc.meta("size", util::size(bytes.len() as u64)).meta(
        "binary version",
        if component { format!("component model, version 0x{version:x}") } else { version.to_string() },
    );
    let (mut m, mut rows, mut cut) = (Module::default(), Vec::new(), None);
    let mut c = Cur { b: bytes, at: 8 };
    while !c.done() {
        let (Some(kind), Some(len)) = (c.u8(), c.leb()) else {
            cut = Some("a section header is cut".to_string());
            break;
        };
        let at = c.at;
        let Some(body) = c.take(len) else {
            cut = Some(format!("the {} section runs past the file: it is cut", section_name(kind)));
            break;
        };
        let (name, note) = if component {
            let inner = (kind == 0).then(|| Cur { b: body, at: 0 }.name()).flatten();
            (component_section(kind), inner)
        } else {
            (section_name(kind), m.section(kind, body))
        };
        let mut v = format!("at 0x{at:x} · {}", util::size(len));
        if let Some(note) = note {
            v.push_str(&format!(" · {note}"));
        }
        if rows.len() < 4 * LIST {
            rows.push((name.to_string(), v));
        }
    }
    let total = rows.len();
    let mut lead = Vec::new();
    doc = doc.meta("sections", total.to_string());
    let mut nodes = Vec::new();
    if component {
        lead.push("component".to_string());
        let modules = rows.iter().filter(|r| r.0 == "core module").count();
        doc = doc.meta("core modules", modules.to_string());
        lead.push(util::counted(modules, "core module", "core modules"));
    } else {
        if let Some(name) = &m.module_name {
            doc = doc.meta("module name", name.clone());
        }
        doc = doc.meta("types", m.types.len().to_string()).meta(
            "functions",
            format!("{} ({} imported, {} defined)", m.funcs.len(), m.imported_funcs, m.funcs.len() - m.imported_funcs),
        );
        doc = doc.meta("imports", m.n_imports.to_string()).meta("exports", m.n_exports.to_string());
        lead.push(util::counted(m.n_imports as usize, "import", "imports"));
        lead.push(util::counted(m.n_exports as usize, "export", "exports"));
        if !m.memories.is_empty() {
            doc = doc.meta("memory", m.memories.join("; "));
        }
        if m.globals > 0 {
            doc = doc.meta("globals", m.globals.to_string());
        }
        if let Some(start) = m.start {
            let name = m.names.iter().find(|(i, _)| *i == start).map(|(_, n)| format!(" ({n})")).unwrap_or_default();
            doc = doc.meta("start function", format!("#{start}{name}"));
        }
        if m.code.0 > 0 {
            doc = doc.meta(
                "code",
                format!("{}, {}", util::counted(m.code.0 as usize, "body", "bodies"), util::size(m.code.1)),
            );
        }
        if m.data.0 > 0 {
            doc = doc.meta(
                "data",
                format!("{}, {}", util::counted(m.data.0 as usize, "segment", "segments"), util::size(m.data.1)),
            );
        }
        if m.elements > 0 {
            doc = doc.meta("element segments", m.elements.to_string());
        }
        for field in ["language", "processed-by", "sdk"] {
            let tools: Vec<&str> = m.producers.iter().filter(|(f, _)| f == field).map(|(_, t)| t.as_str()).collect();
            if !tools.is_empty() {
                doc = doc.meta(if field == "processed-by" { "built by" } else { field }, tools.join(", "));
            }
        }
        // Who built it leads: the first tool that processed it.
        lead.extend(m.producers.iter().find(|(f, _)| f == "processed-by").map(|(_, t)| t.clone()));
        if !m.features.is_empty() {
            doc = doc.meta("target features", m.features.join(", "));
        }
        if !m.debug.is_empty() {
            doc = doc.meta("debug info", format!("DWARF ({})", m.debug.join(", ")));
        }
        if !m.names.is_empty() {
            doc = doc.meta("function names", format!("{} kept (not stripped)", m.names.len()));
        }
        if let Some(url) = &m.source_map {
            doc = doc.meta("source map", url.clone());
        }
        group(&mut nodes, "imports", m.n_imports as usize, m.imports.iter().cloned());
        group(&mut nodes, "exports", m.n_exports as usize, m.exports.iter().cloned());
        group(
            &mut nodes,
            "memories",
            m.memories.len(),
            m.memories.iter().enumerate().map(|(i, l)| (format!("memory {i}"), l.clone())),
        );
        group(
            &mut nodes,
            "tables",
            m.tables.len(),
            m.tables.iter().enumerate().map(|(i, l)| (format!("table {i}"), l.clone())),
        );
    }
    group(&mut nodes, "sections", total, rows);
    if nodes.is_empty() {
        nodes.push(Node::new(0, "sections", "0"));
    }
    if let Some(why) = cut {
        doc = doc.note(why);
    }
    let label = if doc.summary.is_empty() { "WebAssembly module".to_string() } else { doc.summary.clone() };
    Ok(doc.summary(format!("{label} · {}", lead.join(" · "))).body(Body::Tree { nodes }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(id: u8, body: &[u8]) -> Vec<u8> {
        let len = body.len();
        let size = if len < 128 { vec![len as u8] } else { vec![len as u8 | 0x80, (len >> 7) as u8] };
        [vec![id], size, body.to_vec()].concat()
    }

    fn name(s: &str) -> Vec<u8> {
        [vec![s.len() as u8], s.as_bytes().to_vec()].concat()
    }

    /// A module that imports a function and a memory, defines one
    /// function, exports it, and says who built it.
    fn module() -> Vec<u8> {
        let mut b = b"\x00asm\x01\x00\x00\x00".to_vec();
        // Types: (i32, i32) -> i32 and () .
        b.extend(section(1, &[2, 0x60, 2, 0x7f, 0x7f, 1, 0x7f, 0x60, 0, 0]));
        let imports =
            [vec![2], name("env"), name("log"), vec![0, 1], name("env"), name("memory"), vec![2, 1, 2, 16]].concat();
        b.extend(section(2, &imports));
        b.extend(section(3, &[1, 0]));
        b.extend(section(7, &[vec![2], name("add"), vec![0, 1], name("memory"), vec![2, 0]].concat()));
        b.extend(section(10, &[1, 2, 0, 0x0b]));
        let names = [name("name"), vec![0, 4], name("app"), vec![1, 6, 1, 1], name("add")].concat();
        b.extend(section(0, &names));
        let producers =
            [name("producers"), vec![1], name("processed-by"), vec![1], name("rustc"), name("1.90.0")].concat();
        b.extend(section(0, &producers));
        b.extend(section(0, &name(".debug_info")));
        b
    }

    #[test]
    fn a_module_says_what_it_imports_exports_and_who_built_it() {
        let b = module();
        let p = crate::scratch::file("a.wasm", &b);
        assert_eq!(crate::detect::detect(&p).unwrap().format.id, "wasm");
        let doc = read(&p, Some("wasm")).unwrap();
        assert_eq!(doc.summary, "WebAssembly module · 2 imports · 2 exports · rustc 1.90.0");
        let get = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!((get("module name"), get("functions")), (Some("app"), Some("2 (1 imported, 1 defined)")));
        assert_eq!((get("built by"), get("debug info")), (Some("rustc 1.90.0"), Some("DWARF (.debug_info)")));
        assert_eq!(get("code"), Some("1 body, 4 B"));
        let Body::Tree { nodes } = &doc.body else { panic!("no tree") };
        let row = |l: &str| nodes.iter().find(|n| n.label == l).map(|n| n.value.as_str());
        assert_eq!(row("env.log"), Some("func ()"));
        assert_eq!(row("env.memory"), Some("memory: 2 pages (128.0 KB) to 16 (1.0 MB)"));
        assert_eq!((row("add"), row("memory")), (Some("func (i32, i32) -> i32"), Some("memory 0")));
        assert_eq!(row("type"), Some("at 0xa · 10 B · 2 types"));
        assert!(nodes.iter().any(|n| n.label == "custom" && n.value.ends_with("producers")));
        // Every cut: a note or fewer facts, never a panic.
        for cut in 8..b.len() {
            core(Doc::default(), &b[..cut]).unwrap();
        }
        for at in 8..b.len() {
            let mut bad = b.clone();
            bad[at] = 0xff;
            core(Doc::default(), &bad).unwrap();
        }
        assert!(core(Doc::default(), b"\x00as").is_err() && core(Doc::default(), b"\x00asm\x01").is_err());
    }

    #[test]
    fn a_component_is_named_as_one() {
        let mut b = b"\x00asm\x0d\x00\x01\x00".to_vec();
        b.extend(section(1, &module()));
        b.extend(section(11, &[0]));
        let doc = core(Doc::default(), &b).unwrap();
        assert_eq!(doc.summary, "WebAssembly module · component · 1 core module");
        let Body::Tree { nodes } = &doc.body else { panic!("no tree") };
        assert_eq!((nodes[1].label.as_str(), nodes[2].label.as_str()), ("core module", "export"));
    }
}
