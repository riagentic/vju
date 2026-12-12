//! Bytecode and shader binaries: what a virtual machine or a GPU driver
//! loads. Each is read from its own tables — nothing is run, loaded or
//! unmarshalled by an interpreter — and a cut or lying file keeps the
//! facts read before the cut.

use crate::binkit::{Out, Src, be, group, hex, le, num, pick, text as cstr};
use crate::schema::Node;
use crate::sig::Hit;
use crate::util;

/// By signature: the file's first bytes (up to 1 MB), when no core
/// signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(b"\x1bLJ") {
        return Some(("luac", "LuaJIT bytecode header"));
    }
    // A Python cache: a magic number its interpreter knows, then `\r\n`.
    if head.get(2..4) == Some(b"\r\n") && le(head, 0, 2).and_then(python).is_some() && head.len() >= 8 {
        return Some(("pyc", "Python bytecode magic number"));
    }
    None
}

/// A closer look at what the core named `id`.
pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead: its first 64 KB, leading white space
/// trimmed. `true` marks a weak lead, one a named text format outranks.
pub fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

/// The view of a file of format `id` named `name` (lowercase): nothing
/// when the id is not this module's, or the bytes are not what it says.
pub fn read(id: &str, src: &Src, _name: &str) -> Option<Out> {
    match id {
        "class" => class(src),
        "dex" => dex(src),
        "pyc" => pyc(src),
        "swf" => swf(src),
        _ => None,
    }
}

/// A Flash movie: its version and how it is packed, and — from the
/// first bytes of its body, inflated when zlib packs it — the stage's
/// size, the frame rate and the frame count.
fn swf(src: &Src) -> Option<Out> {
    let h = src.upto(0, 4096);
    let packing = match h.get(..3)? {
        b"FWS" => "not compressed",
        b"CWS" => "zlib compressed",
        b"ZWS" => "LZMA compressed",
        _ => return None,
    };
    let mut o = Out::default();
    o.both("flash", format!("Flash {}", h.get(3)?));
    o.kv("packing", packing);
    o.kv("unpacked size", util::size(le(&h, 4, 4)?));
    let body = match h[0] {
        b'F' => h[8..].to_vec(),
        b'C' => crate::gitfmt::inflate(&h[8..], 64)?.0,
        _ => {
            o.note("its header past the first eight bytes is LZMA-packed: the stage and frames are not read here");
            return Some(o);
        }
    };
    // The stage: five bits of width, then four numbers that wide, in twips.
    let bits = usize::from(*body.first()? >> 3);
    let field = |i: usize| -> Option<i64> {
        let v = (0..bits).try_fold(0i64, |v, k| {
            let at = 5 + i * bits + k;
            Some(v << 1 | i64::from(body.get(at / 8)? >> (7 - at % 8) & 1))
        })?;
        // The numbers are signed.
        Some(if bits > 0 && v >> (bits - 1) & 1 == 1 { v - (1 << bits) } else { v })
    };
    let (x0, x1, y0, y1) = (field(0)?, field(1)?, field(2)?, field(3)?);
    o.both("stage", format!("{}×{} px", (x1 - x0) / 20, (y1 - y0) / 20));
    let at = (5 + 4 * bits).div_ceil(8);
    let (fraction, whole, frames) = (*body.get(at)?, *body.get(at + 1)?, le(&body, at + 2, 2)?);
    let rate = f64::from(whole) + f64::from(fraction) / 256.0;
    o.both("frames", format!("{} at {rate} fps", util::counted(frames as usize, "frame", "frames")));
    if rate > 0.0 {
        o.kv("duration", format!("{:.1} s", frames as f64 / rate));
    }
    Some(o)
}

/// Bytes read front to back: every take is checked, a cut is `None`.
struct Cur<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Cur<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, at: 0 }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }

    /// A length the file claimed, as bytes.
    fn span(&mut self, n: u64) -> Option<&'a [u8]> {
        self.take(usize::try_from(n).ok()?)
    }

    fn be(&mut self, n: usize) -> Option<u64> {
        self.take(n).and_then(|s| be(s, 0, n))
    }

    fn le(&mut self, n: usize) -> Option<u64> {
        self.take(n).and_then(|s| le(s, 0, n))
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }

    /// An unsigned LEB128 of at most ten bytes.
    fn uleb(&mut self) -> Option<u64> {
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
}

/// The names of the bits of `v` that `table` knows, in the table's order.
fn words(v: u64, table: &[(u64, &'static str)]) -> Vec<&'static str> {
    table.iter().filter(|(m, _)| v & m != 0).map(|(_, n)| *n).collect()
}

// ---- Java class ----

/// A class's binary name as source writes it: dots, and `java.lang`
/// left out as source leaves it out.
fn jname(b: &[u8]) -> String {
    if b.first() == Some(&b'[') {
        return jtype(b, &mut 0).unwrap_or_else(|| cstr(b));
    }
    let s = cstr(b).replace('/', ".");
    match s.strip_prefix("java.lang.") {
        Some(short) if !short.contains('.') => short.to_string(),
        _ => s,
    }
}

/// One type of a descriptor at `at` as source writes it: `[I` is `int[]`,
/// `Ljava/lang/String;` is `String`.
fn jtype(d: &[u8], at: &mut usize) -> Option<String> {
    let mut dims = 0usize;
    while *d.get(*at)? == b'[' {
        dims += 1;
        *at += 1;
    }
    let c = *d.get(*at)?;
    *at += 1;
    let base = match c {
        b'B' => "byte".to_string(),
        b'C' => "char".into(),
        b'D' => "double".into(),
        b'F' => "float".into(),
        b'I' => "int".into(),
        b'J' => "long".into(),
        b'S' => "short".into(),
        b'Z' => "boolean".into(),
        b'V' => "void".into(),
        b'L' => {
            let end = *at + d.get(*at..)?.iter().position(|c| *c == b';')?;
            let name = jname(&d[*at..end]);
            *at = end + 1;
            name
        }
        _ => return None,
    };
    Some(base + &"[]".repeat(dims.min(255)))
}

/// A method descriptor's parameters and return type: `(I[B)V` is
/// `(["int", "byte[]"], "void")`.
fn jmethod(d: &[u8]) -> Option<(Vec<String>, String)> {
    let mut at = 1;
    let mut params = Vec::new();
    if d.first() != Some(&b'(') {
        return None;
    }
    while *d.get(at)? != b')' {
        params.push(jtype(d, &mut at)?);
    }
    at += 1;
    Some((params, jtype(d, &mut at)?))
}

/// One constant: what the tables after the pool point at.
#[derive(Clone, Copy)]
enum Cp<'a> {
    Utf8(&'a [u8]),
    /// A class, string, module or package: the index of its name.
    Ref(u64),
    Int(i32),
    Other,
}

struct Pool<'a>(Vec<Cp<'a>>);

impl<'a> Pool<'a> {
    fn utf8(&self, i: u64) -> Option<&'a [u8]> {
        match self.0.get(usize::try_from(i).ok()?)? {
            Cp::Utf8(s) => Some(s),
            _ => None,
        }
    }

    /// The name a class, module or package constant points at.
    fn name(&self, i: u64) -> Option<&'a [u8]> {
        match self.0.get(usize::try_from(i).ok()?)? {
            Cp::Ref(n) => self.utf8(*n),
            _ => None,
        }
    }

    fn class(&self, i: u64) -> Option<String> {
        self.name(i).map(jname)
    }

    /// A `ConstantValue` as source writes it.
    fn value(&self, i: u64) -> Option<String> {
        match self.0.get(usize::try_from(i).ok()?)? {
            Cp::Int(v) => Some(v.to_string()),
            Cp::Ref(n) => self.utf8(*n).map(|s| format!("{:?}", cstr(s))),
            _ => None,
        }
    }
}

/// The constant pool: `count - 1` entries, a long or a double taking two.
fn pool<'a>(c: &mut Cur<'a>) -> Option<Pool<'a>> {
    let count = c.be(2)? as usize;
    let mut cp = vec![Cp::Other; count.max(1)];
    let mut i = 1;
    while i < count {
        cp[i] = match c.u8()? {
            1 => {
                let n = c.be(2)?;
                Cp::Utf8(c.span(n)?)
            }
            3 => Cp::Int(c.be(4)? as u32 as i32),
            4 => c.take(4).map(|_| Cp::Other)?,
            5 | 6 => {
                c.take(8)?;
                i += 1;
                Cp::Other
            }
            7 | 8 | 16 | 19 | 20 => Cp::Ref(c.be(2)?),
            9..=12 | 17 | 18 => c.take(4).map(|_| Cp::Other)?,
            15 => c.take(3).map(|_| Cp::Other)?,
            _ => return None,
        };
        i += 1;
    }
    Some(Pool(cp))
}

/// A member's or a class's attributes: each name and its bytes.
fn attributes<'a>(c: &mut Cur<'a>, cp: &Pool<'a>) -> Option<Vec<(String, &'a [u8])>> {
    let mut out = Vec::new();
    for _ in 0..c.be(2)? {
        let name = cp.utf8(c.be(2)?).map(cstr).unwrap_or_default();
        let len = c.be(4)?;
        out.push((name, c.span(len)?));
    }
    Some(out)
}

/// Past one annotation element value, whatever it nests.
fn element_value(c: &mut Cur, depth: u32) -> Option<()> {
    if depth > 16 {
        return None;
    }
    match c.u8()? {
        b'e' => c.take(4).map(|_| ()),
        b'@' => annotation(c, depth + 1).map(|_| ()),
        b'[' => {
            for _ in 0..c.be(2)? {
                element_value(c, depth + 1)?;
            }
            Some(())
        }
        _ => c.take(2).map(|_| ()),
    }
}

/// One annotation: the index of its type's descriptor.
fn annotation(c: &mut Cur, depth: u32) -> Option<u64> {
    let kind = c.be(2)?;
    for _ in 0..c.be(2)? {
        c.take(2)?;
        element_value(c, depth)?;
    }
    Some(kind)
}

const CLASS_FLAGS: [(u64, &str); 3] = [(0x0001, "public"), (0x0010, "final"), (0x0400, "abstract")];

const FIELD_FLAGS: [(u64, &str); 8] = [
    (0x0001, "public"),
    (0x0002, "private"),
    (0x0004, "protected"),
    (0x0008, "static"),
    (0x0010, "final"),
    (0x0040, "volatile"),
    (0x0080, "transient"),
    (0x1000, "synthetic"),
];

const METHOD_FLAGS: [(u64, &str); 11] = [
    (0x0001, "public"),
    (0x0002, "private"),
    (0x0004, "protected"),
    (0x0008, "static"),
    (0x0010, "final"),
    (0x0020, "synchronized"),
    (0x0100, "native"),
    (0x0400, "abstract"),
    (0x0800, "strictfp"),
    (0x0040, "bridge"),
    (0x1000, "synthetic"),
];

/// A Java class: its release, its declaration as source writes it, and
/// its fields and methods with their descriptors made readable.
fn class(src: &Src) -> Option<Out> {
    let data = src.upto(0, 8 << 20);
    let mut c = Cur::new(&data);
    if c.be(4)? != 0xcafe_babe {
        return None;
    }
    let (minor, major) = (c.be(2)?, c.be(2)?);
    if major < 45 {
        return None;
    }
    let mut o = Out::default();
    o.kv("class format", format!("{major}.{minor}"));
    o.both(
        "java version",
        match major {
            45 => "Java 1.1".to_string(),
            46..=48 => format!("Java 1.{}", major - 44),
            _ => format!("Java {}", major - 44),
        },
    );
    let mut nodes = Vec::new();
    if class_body(&mut c, &mut o, &mut nodes).is_none() {
        o.note("the class is cut or malformed: what was read before that is shown");
    }
    o.tree(nodes);
    Some(o)
}

fn class_body(c: &mut Cur, o: &mut Out, nodes: &mut Vec<Node>) -> Option<()> {
    let cp = pool(c)?;
    o.kv("constant pool", util::counted(cp.0.len().saturating_sub(1), "entry", "entries"));
    let (access, this, parent) = (c.be(2)?, c.be(2)?, c.be(2)?);
    let name = cp.class(this).unwrap_or_else(|| "?".into());
    let simple = name.rsplit('.').next().unwrap_or(&name).to_string();
    let mut interfaces = Vec::new();
    for _ in 0..c.be(2)? {
        interfaces.push(cp.class(c.be(2)?).unwrap_or_else(|| "?".into()));
    }
    // Members first: the class's own attributes, which say whether it
    // is a record or a module, come after them.
    let mut members = [Vec::new(), Vec::new()];
    for (kind, rows) in members.iter_mut().enumerate() {
        for _ in 0..c.be(2)? {
            let (flags, name, desc) = (c.be(2)?, c.be(2)?, c.be(2)?);
            let attrs = attributes(c, &cp)?;
            let name = cp.utf8(name).map(cstr).unwrap_or_else(|| "?".into());
            let desc = cp.utf8(desc).unwrap_or_default();
            rows.push(if kind == 0 {
                field(&cp, flags, &name, desc, &attrs)
            } else {
                method(&cp, flags, &name, desc, &simple, &attrs)
            });
        }
    }
    let attrs = attributes(c, &cp)?;
    let attr = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, b)| *b);
    let kind = match access {
        a if a & 0x8000 != 0 => "module",
        a if a & 0x2000 != 0 => "@interface",
        a if a & 0x0200 != 0 => "interface",
        a if a & 0x4000 != 0 => "enum",
        _ if attr("Record").is_some() => "record",
        _ => "class",
    };
    // An interface is abstract by being one; a record and an enum say
    // their own parents.
    let mut decl: Vec<String> = words(access, &CLASS_FLAGS)
        .into_iter()
        .filter(|w| !(kind.ends_with("interface") && *w == "abstract" || kind == "module"))
        .map(str::to_string)
        .collect();
    decl.push(kind.to_string());
    decl.push(name.clone());
    let parent = cp.class(parent);
    if let Some(p) = parent.as_ref().filter(|p| p.as_str() != "Object" && kind == "class") {
        decl.push(format!("extends {p}"));
    }
    let decl = decl.join(" ");
    o.lead(decl.clone());
    o.kv("class", name);
    if let Some(p) = parent {
        o.kv("super class", p);
    }
    if !interfaces.is_empty() {
        o.kv("interfaces", interfaces.join(", "));
    }
    let utf8 = |b: &[u8]| be(b, 0, 2).and_then(|i| cp.utf8(i)).map(cstr);
    if let Some(s) = attr("SourceFile").and_then(utf8) {
        o.kv("source file", s);
    }
    if let Some(s) = attr("Signature").and_then(utf8) {
        o.kv("generic signature", s);
    }
    if let Some(a) = attr("RuntimeVisibleAnnotations") {
        let mut c = Cur::new(a);
        let mut names = Vec::new();
        for _ in 0..c.be(2).unwrap_or(0).min(64) {
            let Some(kind) = annotation(&mut c, 0) else { break };
            names.push(format!("@{}", cp.utf8(kind).and_then(|d| jtype(d, &mut 0)).unwrap_or_else(|| "?".into())));
        }
        o.kv("annotations", names.join(", "));
    }
    if attr("Deprecated").is_some() {
        o.kv("deprecated", "yes");
    }
    for (key, what) in [
        ("InnerClasses", "inner classes"),
        ("BootstrapMethods", "bootstrap methods"),
        ("Record", "record components"),
        ("PermittedSubclasses", "permitted subclasses"),
    ] {
        if let Some(n) = attr(key).and_then(|b| be(b, 0, 2)) {
            o.kv(what, n.to_string());
        }
    }
    if let Some(host) = attr("NestHost").and_then(|b| be(b, 0, 2)).and_then(|i| cp.class(i)) {
        o.kv("nest host", host);
    }
    o.kv("fields", members[0].len().to_string());
    o.kv("methods", members[1].len().to_string());
    let implements = match (kind, interfaces.is_empty()) {
        (_, true) => String::new(),
        ("interface" | "@interface", _) => format!(" extends {}", interfaces.join(", ")),
        _ => format!(" implements {}", interfaces.join(", ")),
    };
    nodes.push(Node::new(0, "declaration", decl + &implements));
    if let Some(m) = attr("Module") {
        module(&cp, m, o, nodes);
    }
    let [fields, methods] = members;
    group(nodes, "interfaces", interfaces.len(), interfaces.into_iter().map(|i| (i, String::new())));
    group(nodes, "fields", fields.len(), fields);
    group(nodes, "methods", methods.len(), methods);
    Some(())
}

/// A field as source declares it, and its constant when it has one.
fn field(cp: &Pool, flags: u64, name: &str, desc: &[u8], attrs: &[(String, &[u8])]) -> (String, String) {
    let mut decl: Vec<String> = words(flags, &FIELD_FLAGS).into_iter().map(str::to_string).collect();
    decl.push(jtype(desc, &mut 0).unwrap_or_else(|| cstr(desc)));
    decl.push(name.to_string());
    let mut said = Vec::new();
    for (k, b) in attrs {
        match k.as_str() {
            "ConstantValue" => said.extend(be(b, 0, 2).and_then(|i| cp.value(i)).map(|v| format!("= {v}"))),
            "Deprecated" => said.push("deprecated".into()),
            _ => {}
        }
    }
    (decl.join(" "), said.join(" · "))
}

/// A method as source declares it, and how much bytecode it holds.
fn method(cp: &Pool, flags: u64, name: &str, desc: &[u8], class: &str, attrs: &[(String, &[u8])]) -> (String, String) {
    let mut decl: Vec<String> = words(flags, &METHOD_FLAGS).into_iter().map(str::to_string).collect();
    let (mut params, ret) = jmethod(desc).unwrap_or_else(|| (vec![cstr(desc)], String::new()));
    // A varargs method's last array is written `T...`.
    if flags & 0x0080 != 0
        && let Some(last) = params.last_mut()
        && let Some(base) = last.strip_suffix("[]")
    {
        *last = format!("{base}...");
    }
    let params = params.join(", ");
    decl.push(match name {
        "<clinit>" => "static {}".into(),
        "<init>" => format!("{class}({params})"),
        _ => format!("{ret} {name}({params})"),
    });
    let mut said = Vec::new();
    for (k, b) in attrs {
        match k.as_str() {
            "Code" => {
                said.extend(be(b, 4, 4).map(|n| format!("{} of bytecode", util::counted(n as usize, "byte", "bytes"))))
            }
            "Exceptions" => {
                let thrown: Vec<String> = b
                    .get(2..)
                    .unwrap_or_default()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .filter_map(|i| cp.class(be(i, 0, 2)?))
                    .collect();
                said.push(format!("throws {}", thrown.join(", ")));
            }
            "Deprecated" => said.push("deprecated".into()),
            _ => {}
        }
    }
    (decl.join(" "), said.join(" · "))
}

/// A `module-info`'s module: its name and version, what it requires and
/// what it exports.
fn module(cp: &Pool, m: &[u8], o: &mut Out, nodes: &mut Vec<Node>) -> Option<()> {
    let mut c = Cur::new(m);
    let (name, _flags, version) = (c.be(2)?, c.be(2)?, c.be(2)?);
    let dotted = |b: &[u8]| cstr(b).replace('/', ".");
    let name = cp.name(name).map(dotted)?;
    let version = cp.utf8(version).map(cstr);
    o.kv("module", version.map_or(name.clone(), |v| format!("{name}@{v}")));
    let mut requires = Vec::new();
    for _ in 0..c.be(2)? {
        let (module, flags, _version) = (c.be(2)?, c.be(2)?, c.be(2)?);
        let how = words(flags, &[(0x20, "transitive"), (0x40, "static"), (0x8000, "mandated")]).join(" ");
        requires.push((cp.name(module).map(dotted).unwrap_or_else(|| "?".into()), how));
    }
    let mut exports = Vec::new();
    for _ in 0..c.be(2)? {
        let (package, _flags, to) = (c.be(2)?, c.be(2)?, c.be(2)?);
        c.span(to * 2)?;
        let to =
            if to == 0 { String::new() } else { format!("to {}", util::counted(to as usize, "module", "modules")) };
        exports.push((cp.name(package).map(dotted).unwrap_or_else(|| "?".into()), to));
    }
    group(nodes, "requires", requires.len(), requires);
    group(nodes, "exports", exports.len(), exports);
    Some(())
}

// ---- Dalvik executable ----

const DEX_MAP: [(u64, &str); 21] = [
    (0x0000, "header"),
    (0x0001, "string ids"),
    (0x0002, "type ids"),
    (0x0003, "proto ids"),
    (0x0004, "field ids"),
    (0x0005, "method ids"),
    (0x0006, "class defs"),
    (0x0007, "call site ids"),
    (0x0008, "method handles"),
    (0x1000, "map list"),
    (0x1001, "type lists"),
    (0x1002, "annotation set ref lists"),
    (0x1003, "annotation sets"),
    (0x2000, "class data"),
    (0x2001, "code items"),
    (0x2002, "string data"),
    (0x2003, "debug info"),
    (0x2004, "annotations"),
    (0x2005, "encoded arrays"),
    (0x2006, "annotation directories"),
    (0xf000, "hidden API flags"),
];

/// A Dalvik executable: its header and the tables it counts, what its
/// map lists, and its first classes — each with its superclass, its
/// source file and how many members it declares.
fn dex(src: &Src) -> Option<Out> {
    let h = src.at(0, 112)?;
    let version = cstr(h.strip_prefix(b"dex\n")?.get(..3)?);
    let mut o = Out::default();
    o.both("dex version", format!("version {version}"));
    let big = le(&h, 40, 4)? == 0x7856_3412;
    let n = |at: usize| num(&h, at, 4, big);
    o.kv("checksum", format!("adler32 {:08x}", n(8)?));
    o.kv("signature", format!("sha1 {}", hex(&h[12..32])));
    o.kv("declared size", util::size(n(32)?));
    o.kv("byte order", if big { "big-endian" } else { "little-endian" });
    let table = |at: usize| Some((n(at)?, n(at + 4)?));
    let (strings, types, classes) = (table(56)?, table(64)?, table(96)?);
    for (key, at) in
        [("strings", 56), ("types", 64), ("prototypes", 72), ("fields", 80), ("methods", 88), ("classes", 96)]
    {
        o.kv(key, n(at)?.to_string());
    }
    o.lead(util::counted(classes.0 as usize, "class", "classes"));
    o.lead(util::counted(n(88)? as usize, "method", "methods"));
    o.kv("data", format!("{} at 0x{:x}", util::size(n(104)?), n(108)?));
    let word = |off: u64| src.at(off, 4).and_then(|b| num(&b, 0, 4, big));
    // The map: what the file holds beyond the header's own tables.
    if let Some(count) = word(n(52)?).filter(|_| n(52) != Some(0)) {
        let items = src.upto(n(52)? + 4, (count.min(64) * 12) as usize);
        let said: Vec<String> = items
            .as_chunks::<12>()
            .0
            .iter()
            .filter_map(|i| Some((num(i, 0, 2, big)?, num(i, 4, 4, big)?)))
            .filter(|(kind, _)| *kind >= 0x1000)
            .map(|(kind, size)| format!("{} {size}", pick(&DEX_MAP, kind, "item")))
            .collect();
        o.kv("map", said.join(", "));
    }
    // A string: its id's offset, a length in UTF-16 units, then MUTF-8.
    let string = |i: u64| -> Option<String> {
        let off = word(strings.1.checked_add(i.checked_mul(4)?)?).filter(|_| i < strings.0)?;
        let data = src.upto(off, 512);
        let mut c = Cur::new(&data);
        c.uleb()?;
        Some(cstr(&data[c.at..]))
    };
    let kind = |i: u64| -> Option<String> {
        let name = string(word(types.1.checked_add(i.checked_mul(4)?)?).filter(|_| i < types.0)?)?;
        jtype(name.as_bytes(), &mut 0)
    };
    let mut rows = Vec::new();
    for i in 0..classes.0.min(crate::binkit::LIST as u64) {
        let Some(def) = src.at(classes.1.saturating_add(i * 32), 32) else { break };
        let d = |at: usize| num(&def, at, 4, big).unwrap_or(0);
        let access = d(4);
        let what = match access {
            a if a & 0x2000 != 0 => "@interface",
            a if a & 0x0200 != 0 => "interface",
            a if a & 0x4000 != 0 => "enum",
            _ => "class",
        };
        let mut decl = words(access, &CLASS_FLAGS);
        decl.retain(|w| !(what.ends_with("interface") && *w == "abstract"));
        decl.push(what);
        // The class data opens with four counts: static and instance
        // fields, direct and virtual methods.
        let members = (d(24) != 0).then(|| src.upto(d(24), 40)).and_then(|data| {
            let mut c = Cur::new(&data);
            let n = [c.uleb()?, c.uleb()?, c.uleb()?, c.uleb()?];
            let (fields, methods) = (n[0].saturating_add(n[1]) as usize, n[2].saturating_add(n[3]) as usize);
            Some(format!(
                "{} · {}",
                util::counted(fields, "field", "fields"),
                util::counted(methods, "method", "methods")
            ))
        });
        rows.push(vec![
            kind(d(0)).unwrap_or_else(|| format!("type {}", d(0))),
            decl.join(" "),
            kind(d(8)).unwrap_or_default(),
            string(d(16)).unwrap_or_default(),
            members.unwrap_or_else(|| "no members".into()),
        ]);
    }
    o.table(&["class", "declared", "extends", "source", "members"], rows, classes.0 as usize);
    Some(o)
}

/// The Python release a magic number belongs to.
fn python(magic: u64) -> Option<(u32, u32)> {
    // The last magic number of each 3.x release, 3.0 first.
    const LAST: [u64; 15] = [3131, 3151, 3180, 3230, 3310, 3351, 3379, 3394, 3413, 3425, 3439, 3495, 3531, 3571, 3649];
    match magic {
        62171..=62211 => Some((2, 7)),
        3000..=3649 => LAST.iter().position(|last| magic <= *last).map(|minor| (3, minor as u32)),
        _ => None,
    }
}

/// What a marshalled code object says without being run.
#[derive(Default)]
struct Code {
    name: String,
    file: String,
    line: u64,
    flags: u64,
    size: usize,
    consts: usize,
    names: Vec<String>,
    /// The code objects among its constants: its functions and classes.
    inner: Vec<(String, u64)>,
}

/// A marshal stream walked object by object: nothing is built but the
/// strings a later reference may name.
struct Marshal<'a> {
    c: Cur<'a>,
    version: (u32, u32),
    refs: Vec<Option<String>>,
    /// Objects still allowed: a hostile stream ends the walk, not the reader.
    budget: u32,
}

/// What one marshalled object was, as far as the view asks.
enum Obj {
    Str(String),
    Code(Box<Code>),
    Seq(Vec<Obj>),
    Other,
}

impl Marshal<'_> {
    fn obj(&mut self, depth: u32) -> Option<Obj> {
        self.budget = self.budget.checked_sub(1)?;
        if depth > 64 {
            return None;
        }
        let byte = self.c.u8()?;
        let (kind, flagged) = (byte & 0x7f, byte & 0x80 != 0);
        // A container's slot is taken before its members' slots.
        let slot = flagged.then(|| {
            self.refs.push(None);
            self.refs.len() - 1
        });
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        let obj = match kind {
            b'0' | b'N' | b'F' | b'T' | b'S' | b'.' => Obj::Other,
            b'i' => self.c.take(4).map(|_| Obj::Other)?,
            b'I' | b'g' => self.c.take(8).map(|_| Obj::Other)?,
            b'y' => self.c.take(16).map(|_| Obj::Other)?,
            b'f' => {
                let n = self.c.u8()?;
                self.c.take(n.into()).map(|_| Obj::Other)?
            }
            b'x' => {
                for _ in 0..2 {
                    let n = self.c.u8()?;
                    self.c.take(n.into())?;
                }
                Obj::Other
            }
            b'l' => {
                let n = self.c.le(4)? as u32 as i32;
                self.c.span(u64::from(n.unsigned_abs()) * 2).map(|_| Obj::Other)?
            }
            b's' => {
                let n = self.c.le(4)?;
                self.c.span(n).map(|_| Obj::Other)?
            }
            b't' | b'u' | b'a' | b'A' => {
                let n = self.c.le(4)?;
                Obj::Str(text(self.c.span(n)?))
            }
            b'z' | b'Z' => {
                let n = self.c.u8()?;
                Obj::Str(text(self.c.take(n.into())?))
            }
            b'(' | b'[' | b'<' | b'>' | b')' => {
                let n = if kind == b')' { u64::from(self.c.u8()?) } else { self.c.le(4)? };
                let mut items = Vec::new();
                for _ in 0..n {
                    let item = self.obj(depth + 1)?;
                    if items.len() < 4096 {
                        items.push(item);
                    }
                }
                Obj::Seq(items)
            }
            b'{' => {
                // Pairs, until a null key.
                while self.c.b.get(self.c.at)? != &b'0' {
                    self.obj(depth + 1)?;
                    self.obj(depth + 1)?;
                }
                self.c.u8()?;
                Obj::Other
            }
            b':' => {
                for _ in 0..3 {
                    self.obj(depth + 1)?;
                }
                Obj::Other
            }
            b'r' => match self.refs.get(self.c.le(4)? as usize)? {
                Some(s) => Obj::Str(s.clone()),
                None => Obj::Other,
            },
            b'c' => Obj::Code(Box::new(self.code(depth)?)),
            _ => return None,
        };
        if let (Some(slot), Obj::Str(s)) = (slot, &obj) {
            self.refs[slot] = Some(s.clone());
        }
        Some(obj)
    }

    /// A code object: its counts, then its parts in the order its
    /// Python release marshals them.
    fn code(&mut self, depth: u32) -> Option<Code> {
        let v = self.version;
        let mut code = Code::default();
        self.c.take(4)?;
        // posonly (3.8+), kwonly (3+), nlocals (before 3.11), stacksize.
        let skip = usize::from(v >= (3, 8)) + usize::from(v.0 == 3) + usize::from(v < (3, 11)) + 1;
        self.c.take(4 * skip)?;
        code.flags = self.c.le(4)?;
        let str_of = |o: Obj| if let Obj::Str(s) = o { s } else { String::new() };
        let before = self.c.at;
        self.obj(depth + 1)?;
        code.size = (self.c.at - before).saturating_sub(5);
        if let Obj::Seq(consts) = self.obj(depth + 1)? {
            code.consts = consts.len();
            code.inner = consts
                .into_iter()
                .filter_map(|c| if let Obj::Code(c) = c { Some((c.name, c.line)) } else { None })
                .collect();
        }
        if let Obj::Seq(names) = self.obj(depth + 1)? {
            code.names = names.into_iter().map(str_of).filter(|s| !s.is_empty()).collect();
        }
        // varnames, freevars, cellvars — or, from 3.11, the locals' names and kinds.
        for _ in 0..if v >= (3, 11) { 2 } else { 3 } {
            self.obj(depth + 1)?;
        }
        code.file = str_of(self.obj(depth + 1)?);
        code.name = str_of(self.obj(depth + 1)?);
        if v >= (3, 11) {
            self.obj(depth + 1)?;
        }
        code.line = self.c.le(4)?;
        // The line table, and from 3.11 the exception table.
        for _ in 0..if v >= (3, 11) { 2 } else { 1 } {
            self.obj(depth + 1)?;
        }
        Some(code)
    }
}

/// Python bytecode: the interpreter its magic number names, how the
/// cache is checked against its source, and the module's code object —
/// its source file, the names it uses, the functions and classes it
/// defines — walked from the marshal stream, never unmarshalled.
fn pyc(src: &Src) -> Option<Out> {
    let b = src.upto(0, 8 << 20);
    let magic = le(&b, 0, 2)?;
    if b.get(2..4)? != b"\r\n" {
        return None;
    }
    let mut o = Out::default();
    let Some(version) = python(magic) else {
        o.kv("magic number", format!("{magic} (not a Python this reader knows)"));
        return Some(o);
    };
    o.both("python", format!("Python {}.{}", version.0, version.1));
    o.kv("magic number", magic.to_string());
    let mut body = 8;
    if version >= (3, 7) {
        let flags = le(&b, 4, 4)?;
        body = 16;
        if flags & 1 != 0 {
            o.kv("checked by", if flags & 2 != 0 { "source hash" } else { "source hash (never checked)" });
            o.kv("source hash", hex(b.get(8..16)?));
        } else {
            o.kv("checked by", "source timestamp");
            o.kv("source modified", crate::schema::utc(le(&b, 8, 4)? as i64));
            o.kv("source size", util::size(le(&b, 12, 4)?));
        }
    } else {
        o.kv("source modified", crate::schema::utc(le(&b, 4, 4)? as i64));
        if version >= (3, 3) {
            body = 12;
            o.kv("source size", util::size(le(&b, 8, 4)?));
        }
    }
    // Python 2 marshals another code object; its header facts stand.
    if version.0 < 3 || version < (3, 4) {
        return Some(o);
    }
    let mut m = Marshal { c: Cur::new(b.get(body..)?), version, refs: Vec::new(), budget: 2_000_000 };
    let Some(Obj::Code(code)) = m.obj(0) else {
        o.note("its code object could not be walked: the header's facts are shown");
        return Some(o);
    };
    o.both("source file", code.file.clone());
    o.kv("code object", format!("{}, from line {}", code.name, code.line));
    o.kv("bytecode", util::size(code.size as u64));
    o.kv("constants", code.consts.to_string());
    let mut nodes = Vec::new();
    group(
        &mut nodes,
        "defines",
        code.inner.len(),
        code.inner.iter().map(|(n, line)| (n.clone(), format!("line {line}"))),
    );
    group(&mut nodes, "names it uses", code.names.len(), code.names.iter().map(|n| (n.clone(), String::new())));
    if !code.inner.is_empty() {
        o.lead(util::counted(code.inner.len(), "definition", "definitions"));
    }
    o.tree(nodes);
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flash_movie_says_its_stage_and_frames() {
        // A stage of 550×400 px: 15 bits a number, in twips.
        let mut bits = format!("{:05b}", 15);
        for v in [0, 11000, 0, 8000] {
            bits.push_str(&format!("{v:015b}"));
        }
        bits.push_str(&"0".repeat(bits.len().next_multiple_of(8) - bits.len()));
        let rect: Vec<u8> = bits
            .as_bytes()
            .chunks(8)
            .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 2).unwrap())
            .collect();
        let body = [&rect[..], &[0, 24, 48, 0]].concat();
        let plain = [&b"FWS\x0a"[..], &100u32.to_le_bytes(), &body].concat();
        assert_eq!(crate::detect::detect_name(&plain, "movie.swf").format.id, "swf");
        let o = read("swf", &Src::mem(&plain), "").unwrap();
        assert_eq!(o.lead, ["Flash 10", "550×400 px", "48 frames at 24 fps"]);
        assert_eq!((o.get("packing"), o.get("duration")), (Some("not compressed"), Some("2.0 s")));
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&body).unwrap();
        let packed = [&b"CWS\x0a"[..], &100u32.to_le_bytes(), &z.finish().unwrap()].concat();
        let o = read("swf", &Src::mem(&packed), "").unwrap();
        assert_eq!(o.lead, ["Flash 10", "550×400 px", "48 frames at 24 fps"]);
        for cut in 0..plain.len() {
            read("swf", &Src::mem(&plain[..cut]), "");
        }
    }
    use crate::schema::Body;

    fn labels(o: &Out) -> Vec<String> {
        match &o.body {
            Some(Body::Tree { nodes }) => nodes.iter().map(|n| n.label.clone()).collect(),
            other => panic!("no tree: {other:?}"),
        }
    }

    /// `public final class com.example.Main implements Runnable`, with a
    /// private field, a static method and its source file.
    fn class_file() -> Vec<u8> {
        let utf8 = |s: &str| [vec![1], (s.len() as u16).to_be_bytes().to_vec(), s.as_bytes().to_vec()].concat();
        let class = |i: u16| [vec![7], i.to_be_bytes().to_vec()].concat();
        let pool = [
            utf8("com/example/Main"),
            class(1),
            utf8("java/lang/Object"),
            class(3),
            utf8("run"),
            utf8("(I[Ljava/lang/String;)[B"),
            utf8("count"),
            utf8("I"),
            utf8("SourceFile"),
            utf8("Main.java"),
            utf8("java/lang/Runnable"),
            class(11),
        ];
        let mut b = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 52];
        let words = |b: &mut Vec<u8>, v: &[u16]| v.iter().for_each(|w| b.extend(w.to_be_bytes()));
        words(&mut b, &[pool.len() as u16 + 1]);
        b.extend(pool.concat());
        // access, this, super, interfaces; one field; one method; SourceFile.
        words(&mut b, &[0x0011, 2, 4, 1, 12]);
        words(&mut b, &[1, 0x0002, 7, 8, 0]);
        words(&mut b, &[1, 0x0009, 5, 6, 0]);
        words(&mut b, &[1, 9, 0, 2, 10]);
        b
    }

    #[test]
    fn a_java_class_reads_as_its_declaration_and_its_members() {
        let b = class_file();
        assert_eq!(crate::detect::detect_name(&b, "Main.class").format.id, "class");
        let o = read("class", &Src::mem(&b), "").unwrap();
        assert_eq!(o.lead, ["Java 8", "public final class com.example.Main"]);
        assert_eq!((o.get("super class"), o.get("interfaces")), (Some("Object"), Some("Runnable")));
        assert_eq!(
            (o.get("source file"), o.get("fields"), o.get("methods")),
            (Some("Main.java"), Some("1"), Some("1"))
        );
        let rows = labels(&o);
        assert!(rows.contains(&"private int count".to_string()), "{rows:?}");
        assert!(rows.contains(&"public static byte[] run(int, String[])".to_string()), "{rows:?}");
        for cut in 0..b.len() {
            read("class", &Src::mem(&b[..cut]), "");
        }
        for at in 8..b.len() {
            let mut bad = b.clone();
            bad[at] = 0xff;
            read("class", &Src::mem(&bad), "");
        }
    }

    #[test]
    fn a_dex_lists_its_classes() {
        let strings = ["LMain;", "Ljava/lang/Object;", "Main.java"];
        let mut b = vec![0u8; 112];
        b[..8].copy_from_slice(b"dex\n035\0");
        let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut b, 40, 0x1234_5678);
        // String ids at 112, type ids at 124, the class at 132, its data at 164.
        for (at, v) in [(56, 3), (60, 112), (64, 2), (68, 124), (88, 2), (96, 1), (100, 132)] {
            put(&mut b, at, v);
        }
        b.resize(168, 0);
        b[164..168].copy_from_slice(&[0, 1, 1, 1]);
        for (i, s) in strings.iter().enumerate() {
            let at = b.len() as u32;
            put(&mut b, 112 + 4 * i, at);
            b.push(s.len() as u8);
            b.extend(s.bytes());
            b.push(0);
        }
        put(&mut b, 124, 0);
        put(&mut b, 128, 1);
        for (at, v) in [(132, 0), (136, 1), (140, 1), (148, 2), (156, 164)] {
            put(&mut b, at, v);
        }
        let size = b.len() as u32;
        put(&mut b, 32, size);
        assert_eq!(crate::detect::detect_name(&b, "classes.dex").format.id, "dex");
        let o = read("dex", &Src::mem(&b), "").unwrap();
        assert_eq!(o.lead, ["version 035", "1 class", "2 methods"]);
        let Some(Body::Table { rows, total, .. }) = &o.body else { panic!("no table") };
        assert_eq!(
            (*total, rows[0].join(" | ").as_str()),
            (1, "Main | public class | Object | Main.java | 1 field · 2 methods")
        );
        for cut in 0..b.len() {
            read("dex", &Src::mem(&b[..cut]), "");
        }
    }

    /// A Python 3.12 code object as marshal writes it.
    fn code(name: &str, line: u32, consts: &[Vec<u8>]) -> Vec<u8> {
        let short = |s: &str| [vec![b'z', s.len() as u8], s.as_bytes().to_vec()].concat();
        let mut b = vec![0xe3];
        b.extend([0u8; 20]);
        b.extend(b"s\x02\0\0\0\x97\0");
        b.extend([b')', consts.len() as u8]);
        b.extend(consts.concat());
        b.extend([&b")\x02"[..], &short("os"), &short("main")].concat());
        b.extend(b")\0s\0\0\0\0");
        b.extend(short("m.py"));
        b.extend(short(name));
        b.extend(short(name));
        b.extend(line.to_le_bytes());
        b.extend(b"s\0\0\0\0s\0\0\0\0");
        b
    }

    #[test]
    fn python_bytecode_names_its_source_and_what_it_defines() {
        let mut b = b"\xcb\x0d\r\n\0\0\0\0".to_vec();
        b.extend(1_796_376_600u32.to_le_bytes());
        b.extend(2048u32.to_le_bytes());
        b.extend(code("<module>", 1, &[b"N".to_vec(), code("main", 3, &[])]));
        assert_eq!(crate::detect::detect_name(&b, "m.cpython-312.pyc").format.id, "pyc");
        assert_eq!(crate::detect::detect_name(&b, "cache.bin").format.id, "pyc");
        let o = read("pyc", &Src::mem(&b), "").unwrap();
        assert_eq!(o.lead, ["Python 3.12", "m.py", "1 definition"]);
        assert_eq!((o.get("checked by"), o.get("source size")), (Some("source timestamp"), Some("2.0 KB")));
        assert_eq!(o.get("source modified"), Some("2026-12-04 09:30:00 UTC"));
        assert_eq!((o.get("code object"), o.get("constants")), (Some("<module>, from line 1"), Some("2")));
        assert_eq!(labels(&o), ["defines", "main", "names it uses", "os", "main"]);
        // A hash-checked cache says so; a cut one keeps its header's facts.
        let mut hashed = b.clone();
        hashed[4] = 3;
        assert_eq!(read("pyc", &Src::mem(&hashed), "").unwrap().get("checked by"), Some("source hash"));
        for cut in 0..b.len() {
            read("pyc", &Src::mem(&b[..cut]), "");
        }
        for at in 16..b.len() {
            let mut bad = b.clone();
            bad[at] = 0x7b;
            read("pyc", &Src::mem(&bad), "");
        }
        assert!(python(1).is_none() && python(3495) == Some((3, 11)) && python(62211) == Some((2, 7)));
    }
}
