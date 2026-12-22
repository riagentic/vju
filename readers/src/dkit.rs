//! The data pack's kit: what its readers share. A file comes in as an
//! [`Input`] (its bytes, or its two ends when it is big), a reader hands
//! back a [`View`], and [`read`] makes the document of it. Around them:
//! a checked cursor ([`Rd`]), a value any serialization decodes into
//! ([`Val`]) and its tree, an XML document ([`xml`]), and Protocol
//! Buffers' wire format ([`pb`]).
//!
//! Every reader here is a pure function of the bytes: nothing is
//! executed, imported or fetched, every offset is checked, and nesting
//! stops at [`DEPTH`].

use crate::schema::{Body, Card, Doc, Node, Section};
use crate::{registry, util};
use std::path::Path;

/// The most nodes one tree sends.
pub const NODE_CAP: usize = 20_000;

/// The most rows one table sends.
pub const ROW_CAP: usize = crate::schema::ROW_CAP;

/// The deepest nesting a parser follows.
pub const DEPTH: usize = 128;

/// The largest file read whole; a bigger one is read by its two ends.
pub const WHOLE_CAP: u64 = 64 * 1024 * 1024;

/// How much of a big file's start is read.
pub const HEAD: usize = 16 * 1024 * 1024;

/// How much of a big file's end is read (a footer lives there).
pub const TAIL: usize = 4 * 1024 * 1024;

/// A reader's answer: `None` is "not my format".
pub type Answer = Option<Result<View, String>>;

/// A file as a reader sees it: all of it, or — past [`WHOLE_CAP`] — its
/// head and its tail, with its true size.
pub struct Input<'a> {
    /// The file's name (lowercase), for the formats a name tells apart.
    pub name: &'a str,
    /// The file's first bytes: all of them when [`Input::whole`].
    pub head: &'a [u8],
    /// The file's last bytes (the head itself when the file is whole).
    pub tail: &'a [u8],
    /// The file's true size.
    pub size: u64,
}

impl<'a> Input<'a> {
    /// Bytes in hand that are a whole file.
    pub fn of(name: &'a str, bytes: &'a [u8]) -> Self {
        Self { name, head: bytes, tail: bytes, size: bytes.len() as u64 }
    }

    /// Whether the head is the whole file.
    pub fn whole(&self) -> bool {
        self.head.len() as u64 == self.size
    }

    /// `n` bytes at the file's offset `off`, when they are in hand.
    pub fn at(&self, off: u64, n: usize) -> Option<&'a [u8]> {
        let end = off.checked_add(n as u64)?;
        if end <= self.head.len() as u64 {
            return self.head.get(off as usize..end as usize);
        }
        let start = self.size.checked_sub(self.tail.len() as u64)?;
        let from = off.checked_sub(start)? as usize;
        self.tail.get(from..from.checked_add(n)?)
    }

    /// The file's last `n` bytes, when they are in hand.
    pub fn end(&self, n: usize) -> Option<&'a [u8]> {
        self.tail.get(self.tail.len().checked_sub(n)?..)
    }

    /// The note a reader adds when it worked from the two ends only.
    pub fn cut_note(&self) -> Option<String> {
        (!self.whole()).then(|| {
            format!(
                "the file is {}: its first {} and last {} are read",
                util::size(self.size),
                util::size(self.head.len() as u64),
                util::size(self.tail.len() as u64)
            )
        })
    }
}

/// What a reader found: the words after the format's name, its facts,
/// its notes and its body.
#[derive(Debug, Default)]
pub struct View {
    pub summary: String,
    pub meta: Vec<(String, String)>,
    pub notes: Vec<String>,
    pub body: Body,
}

impl View {
    pub fn new(body: Body) -> Self {
        Self { body, ..Self::default() }
    }

    /// A tree, cut at [`NODE_CAP`] with the true count said.
    pub fn tree(mut nodes: Vec<Node>) -> Self {
        let total = nodes.len();
        nodes.truncate(NODE_CAP);
        let v = Self::new(Body::Tree { nodes });
        if total > NODE_CAP { v.note(format!("{total} entries: the first {NODE_CAP} are shown")) } else { v }
    }

    /// The tree of a decoded value.
    pub fn of(v: &Val) -> Self {
        let (nodes, total) = nodes(v);
        let view = Self::new(Body::Tree { nodes });
        if total > NODE_CAP { view.note(format!("{total} entries: the first {NODE_CAP} are shown")) } else { view }
    }

    /// A table of `rows` (at most [`ROW_CAP`] are kept) out of `total`.
    pub fn table(columns: Vec<String>, mut rows: Vec<Vec<String>>, total: usize) -> Self {
        let total = total.max(rows.len());
        rows.truncate(ROW_CAP);
        let shown = rows.len();
        let v = Self::new(Body::Table { columns, rows, total, mono: false });
        if total > shown { v.note(format!("{total} rows: the first {shown} are shown")) } else { v }
    }

    pub fn sections(sections: Vec<Section>) -> Self {
        Self::new(Body::Sections { sections })
    }

    pub fn cards(mut cards: Vec<Card>) -> Self {
        let total = cards.len();
        cards.truncate(ROW_CAP);
        let v = Self::new(Body::Cards { cards });
        if total > ROW_CAP { v.note(format!("{total} items: the first {ROW_CAP} are shown")) } else { v }
    }

    pub fn summary(mut self, s: impl Into<String>) -> Self {
        self.summary = s.into();
        self
    }

    pub fn meta(mut self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.meta.push((k.into(), v.into()));
        self
    }

    pub fn note(mut self, n: impl Into<String>) -> Self {
        self.notes.push(n.into());
        self
    }
}

/// The ids the pack's own readers answer for.
fn owns(id: &str) -> bool {
    [
        crate::serial::IDS,
        crate::conf::IDS,
        crate::kinds::IDS,
        crate::stats::IDS,
        crate::columnar::IDS,
        crate::mlmodel::IDS,
        crate::onnx::IDS,
        crate::rdata::IDS,
        crate::sas::IDS,
        crate::stata::IDS,
        crate::spss::IDS,
        crate::matfile::IDS,
        crate::orc::IDS,
        crate::arrow::IDS,
        crate::parquet::IDS,
        crate::avro::IDS,
        crate::netcdf::IDS,
        crate::hdf5::IDS,
    ]
    .iter()
    .any(|ids| ids.contains(&id))
}

/// The reader that answers for `id`.
fn route(id: &str, input: &Input) -> Answer {
    None.or_else(|| crate::serial::view(id, input))
        .or_else(|| crate::conf::view(id, input))
        .or_else(|| crate::kinds::view(id, input))
        .or_else(|| crate::stats::view(id, input))
        .or_else(|| crate::columnar::view(id, input))
        .or_else(|| crate::mlmodel::view(id, input))
        .or_else(|| crate::onnx::view(id, input))
        .or_else(|| crate::rdata::view(id, input))
        .or_else(|| crate::sas::view(id, input))
        .or_else(|| crate::stata::view(id, input))
        .or_else(|| crate::spss::view(id, input))
        .or_else(|| crate::matfile::view(id, input))
        .or_else(|| crate::orc::view(id, input))
        .or_else(|| crate::arrow::view(id, input))
        .or_else(|| crate::parquet::view(id, input))
        .or_else(|| crate::avro::view(id, input))
        .or_else(|| crate::netcdf::view(id, input))
        .or_else(|| crate::hdf5::view(id, input))
}

/// Read `path` as the pack's format `id`: `None` when the id is one of
/// the older readers' (JSON, CSV, SQLite…), which then read it.
pub fn read(path: &Path, id: &str) -> Option<Result<Doc, String>> {
    if !owns(id) {
        return None;
    }
    Some(read_file(path, id))
}

fn read_file(path: &Path, id: &str) -> Result<Doc, String> {
    crate::file(path)?;
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let doc = |id: &str| {
        registry::by_id(id).unwrap_or_else(|| registry::by_id("bin").unwrap()).for_file(
            path.to_string_lossy().into_owned(),
            path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            size,
        )
    };
    if size <= WHOLE_CAP {
        let bytes = crate::read_file(path)?;
        return render(&doc, id, &Input::of(&name, &bytes));
    }
    let head = util::head(path, size, HEAD)?;
    let tail = tail(path, size)?;
    render(&doc, id, &Input { name: &name, head: &head, tail: &tail, size })
}

/// [`read`] over bytes in hand (a browser tab has no path).
pub fn read_bytes(doc: &Doc, id: &str, bytes: &[u8]) -> Option<Result<Doc, String>> {
    if !owns(id) {
        return None;
    }
    let name = doc.name.to_ascii_lowercase();
    let make = |id: &str| {
        registry::by_id(id).unwrap_or_else(|| registry::by_id("bin").unwrap()).for_file(
            doc.path.clone(),
            doc.name.clone(),
            doc.size,
        )
    };
    Some(render(&make, id, &Input::of(&name, bytes)))
}

/// The last [`TAIL`] bytes of a file of `size`.
fn tail(path: &Path, size: u64) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let fail = |e: std::io::Error| format!("cannot read {}: {e}", path.display());
    let mut f = std::fs::File::open(path).map_err(fail)?;
    f.seek(SeekFrom::Start(size.saturating_sub(TAIL as u64))).map_err(fail)?;
    let mut out = Vec::new();
    f.take(TAIL as u64).read_to_end(&mut out).map_err(fail)?;
    Ok(out)
}

/// The document of `id`'s view. A file that is not what `id` says is
/// read as what its signature says, or as the container its format is a
/// kind of (a `strings.xml` that holds no strings is still XML), with
/// the reason noted; only then is it refused.
fn render(doc: &dyn Fn(&str) -> Doc, id: &str, input: &Input) -> Result<Doc, String> {
    let why = match route(id, input) {
        Some(Ok(view)) => return Ok(finish(doc(id), id, view, input)),
        Some(Err(why)) => why,
        None => format!("no reader for {id}"),
    };
    let label = registry::by_id(id).map_or(id, |f| f.label());
    // Its own signature names another of the pack's formats.
    let real = crate::sig::data::magic(input.head)
        .or_else(|| {
            std::str::from_utf8(input.head).ok().and_then(|t| crate::sig::data::text(t.trim_start())).map(|h| h.0)
        })
        .map(|(real, _)| real)
        .filter(|real| *real != id && owns(real));
    if let Some(real) = real
        && let Some(Ok(view)) = route(real, input)
    {
        return Ok(finish(doc(real), real, view, input).note(format!("not {label}: {why}")));
    }
    // The container it is a kind of still reads it.
    let parent = registry::by_id(id).map_or("", |f| f.parent);
    if matches!(parent, "xml" | "json" | "yaml") && input.whole() {
        let shown = crate::data::core(&doc(id), parent, input.head)?;
        return Ok(shown.note(format!("not {label}: {why}")));
    }
    Err(why)
}

/// A view as its document: the format's name leads the summary, the
/// size leads the facts.
fn finish(doc: Doc, id: &str, view: View, input: &Input) -> Doc {
    let label = registry::by_id(id).map_or(id, |f| f.label());
    let mut doc = doc.meta("size", util::size(input.size));
    doc.summary = if view.summary.is_empty() { label.to_string() } else { format!("{label} · {}", view.summary) };
    for (k, v) in view.meta {
        doc = doc.meta(k, v);
    }
    doc.notes.extend(view.notes);
    doc.body(view.body)
}

/// A cursor over bytes: every read is checked, and a read past the end
/// is `None`, never a panic.
#[derive(Clone)]
pub struct Rd<'a> {
    pub b: &'a [u8],
    pub i: usize,
}

macro_rules! ints {
    ($($name:ident: $t:ty, $from:ident;)*) => {$(
        pub fn $name(&mut self) -> Option<$t> {
            let n = std::mem::size_of::<$t>();
            let s = self.take(n)?;
            Some(<$t>::$from(s.try_into().ok()?))
        }
    )*};
}

impl<'a> Rd<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, i: 0 }
    }

    /// A cursor at `at` (which may be past the end: every read fails).
    pub fn at(b: &'a [u8], at: usize) -> Self {
        Self { b, i: at }
    }

    pub fn left(&self) -> usize {
        self.b.len().saturating_sub(self.i)
    }

    pub fn eof(&self) -> bool {
        self.i >= self.b.len()
    }

    pub fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    /// The next `n` bytes.
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.i..self.i.checked_add(n)?)?;
        self.i += n;
        Some(s)
    }

    pub fn skip(&mut self, n: usize) -> Option<()> {
        self.take(n).map(|_| ())
    }

    pub fn u8(&mut self) -> Option<u8> {
        let v = self.peek()?;
        self.i += 1;
        Some(v)
    }

    ints! {
        le16: u16, from_le_bytes; le32: u32, from_le_bytes; le64: u64, from_le_bytes;
        be16: u16, from_be_bytes; be32: u32, from_be_bytes; be64: u64, from_be_bytes;
        lef32: f32, from_le_bytes; lef64: f64, from_le_bytes;
        bef32: f32, from_be_bytes; bef64: f64, from_be_bytes;
    }

    /// An unsigned integer of `n` bytes (at most 8), in either order.
    pub fn uint(&mut self, n: usize, big: bool) -> Option<u64> {
        let s = self.take(n.min(8))?;
        Some(s.iter().enumerate().fold(
            0u64,
            |v, (i, b)| {
                if big { v << 8 | u64::from(*b) } else { v | u64::from(*b) << (8 * i) }
            },
        ))
    }

    /// A LEB128 unsigned integer (Protocol Buffers' varint): at most ten
    /// bytes.
    pub fn varint(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..70).step_by(7) {
            let b = self.u8()?;
            if shift < 64 {
                v |= u64::from(b & 0x7f) << shift;
            }
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }

    /// Bytes up to (and past) the next `end` byte.
    pub fn until(&mut self, end: u8) -> Option<&'a [u8]> {
        let rest = self.b.get(self.i..)?;
        let n = rest.iter().position(|b| *b == end)?;
        self.i += n + 1;
        Some(&rest[..n])
    }
}

/// A zig-zag integer as the signed one it stands for.
pub fn zigzag(v: u64) -> i64 {
    (v >> 1) as i64 ^ -((v & 1) as i64)
}

/// Bytes as the text they are: UTF-8 when valid, else each byte its own
/// character (Latin-1), up to the first NUL.
pub fn text(b: &[u8]) -> String {
    let b = &b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())];
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|c| *c as char).collect(),
    }
}

/// UTF-16 bytes as text, up to the first NUL unit.
pub fn utf16(b: &[u8], big: bool) -> String {
    let units = b
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| if big { u16::from_be_bytes(*c) } else { u16::from_le_bytes(*c) })
        .take_while(|u| *u != 0);
    char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect()
}

/// Bytes as a person reads them: their count, and their first ones in hex.
pub fn blob(b: &[u8]) -> String {
    let hex: Vec<String> = b.iter().take(16).map(|c| format!("{c:02x}")).collect();
    format!("{} · {}{}", util::size(b.len() as u64), hex.join(" "), if b.len() > 16 { " …" } else { "" })
}

/// A value any serialization decodes into.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    Bytes(Vec<u8>),
    /// A value shown as written: a date, a number too big, a reference.
    Raw(String),
    List(Vec<Val>),
    /// Keys in the file's order; a key may be any value.
    Map(Vec<(Val, Val)>),
    /// A value with its type's or tag's name (`set`, `tag 32`, a class).
    Tag(String, Box<Val>),
}

impl Val {
    pub fn str(s: impl Into<String>) -> Val {
        Val::Str(s.into())
    }

    pub fn tag(name: impl Into<String>, v: Val) -> Val {
        Val::Tag(name.into(), Box::new(v))
    }

    /// A map of text keys.
    pub fn map<K: Into<String>>(pairs: impl IntoIterator<Item = (K, Val)>) -> Val {
        Val::Map(pairs.into_iter().map(|(k, v)| (Val::Str(k.into()), v)).collect())
    }

    /// The value under a text key of a map.
    pub fn get(&self, key: &str) -> Option<&Val> {
        match self {
            Val::Map(pairs) => pairs.iter().find(|(k, _)| matches!(k, Val::Str(s) if s == key)).map(|(_, v)| v),
            Val::Tag(_, inner) => inner.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Val::Str(s) | Val::Raw(s) => Some(s),
            _ => None,
        }
    }

    /// A scalar on one line; a collection as its size.
    pub fn shown(&self) -> String {
        match self {
            Val::Null => "null".into(),
            Val::Bool(b) => b.to_string(),
            Val::Int(n) => n.to_string(),
            Val::Float(f) => float(*f),
            Val::Str(s) => s.replace('\n', "↵"),
            Val::Raw(s) => s.clone(),
            Val::Bytes(b) => blob(b),
            Val::List(items) => util::counted(items.len(), "item", "items"),
            Val::Map(pairs) => util::counted(pairs.len(), "key", "keys"),
            Val::Tag(name, inner) => match &**inner {
                Val::List(_) | Val::Map(_) => format!("{name} · {}", inner.shown()),
                Val::Null => name.clone(),
                _ => format!("{name} {}", inner.shown()),
            },
        }
    }
}

/// A float as written: a whole one keeps its `.0`, so it is no integer.
pub fn float(f: f64) -> String {
    if f.is_finite() && f == f.trunc() && f.abs() < 1e15 { format!("{f:.1}") } else { format!("{f:?}") }
}

/// A single-precision float as written: its own shortest digits, not
/// those of the double it widens to.
pub fn float32(f: f32) -> String {
    if f.is_finite() && f == f.trunc() && f.abs() < 1e7 { format!("{f:.1}") } else { format!("{f:?}") }
}

/// The tree of a value: the kept nodes (at most [`NODE_CAP`]) and how
/// many the whole value makes.
pub fn nodes(v: &Val) -> (Vec<Node>, usize) {
    let mut out = Vec::new();
    let mut total = 0usize;
    match container(v) {
        Some(_) => walk(v, 0, &mut out, &mut total),
        None => {
            total = 1;
            out.push(Node::new(0, "value", v.shown()));
        }
    }
    (out, total)
}

/// The collection a value is, through its tags.
fn container(v: &Val) -> Option<&Val> {
    match v {
        Val::List(_) | Val::Map(_) => Some(v),
        Val::Tag(_, inner) => container(inner),
        _ => None,
    }
}

fn walk(v: &Val, depth: usize, out: &mut Vec<Node>, total: &mut usize) {
    let push = |label: String, item: &Val, out: &mut Vec<Node>, total: &mut usize| {
        *total += 1;
        let nested = container(item).is_some();
        if out.len() < NODE_CAP {
            let value = match item {
                // A plain collection's row needs no words; a tagged one says its tag.
                Val::List(_) | Val::Map(_) => String::new(),
                Val::Tag(name, _) if nested => name.clone(),
                _ => item.shown(),
            };
            out.push(Node::new(depth, label, value));
        }
        if nested {
            if depth + 1 >= DEPTH {
                *total += 1;
                if out.len() < NODE_CAP {
                    out.push(Node::new(depth + 1, "…", format!("nested deeper than {DEPTH}: not shown")));
                }
            } else {
                walk(item, depth + 1, out, total);
            }
        }
    };
    match container(v) {
        Some(Val::List(items)) => {
            for (i, item) in items.iter().enumerate() {
                push(format!("[{i}]"), item, out, total);
            }
        }
        Some(Val::Map(pairs)) => {
            for (k, item) in pairs {
                let label = match k {
                    Val::Str(s) if s.is_empty() => "·".to_string(),
                    other => other.shown(),
                };
                push(label, item, out, total);
            }
        }
        _ => {}
    }
}

/// Protocol Buffers' wire format: a message's fields without its schema.
pub mod pb {
    use super::Rd;

    /// One field's value as the wire carries it.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Wire<'a> {
        Varint(u64),
        Fixed64(u64),
        /// A string, bytes, a nested message or packed numbers.
        Len(&'a [u8]),
        Fixed32(u32),
    }

    /// The fields of a message, in order: `None` when the bytes are no
    /// well-formed message (a field 0, a group, a length past the end).
    pub fn fields(b: &[u8]) -> Option<Vec<(u32, Wire<'_>)>> {
        let mut r = Rd::new(b);
        let mut out = Vec::new();
        while !r.eof() {
            let key = r.varint()?;
            let field = u32::try_from(key >> 3).ok().filter(|f| *f != 0)?;
            let wire = match key & 7 {
                0 => Wire::Varint(r.varint()?),
                1 => Wire::Fixed64(r.le64()?),
                2 => {
                    let n = usize::try_from(r.varint()?).ok()?;
                    Wire::Len(r.take(n)?)
                }
                5 => Wire::Fixed32(r.le32()?),
                _ => return None,
            };
            out.push((field, wire));
        }
        Some(out)
    }

    /// The first field `n` that is length-delimited.
    pub fn bytes<'a>(fields: &[(u32, Wire<'a>)], n: u32) -> Option<&'a [u8]> {
        fields.iter().find_map(|(f, w)| match w {
            Wire::Len(b) if *f == n => Some(*b),
            _ => None,
        })
    }

    /// The first field `n` as text.
    pub fn string(fields: &[(u32, Wire<'_>)], n: u32) -> Option<String> {
        bytes(fields, n).and_then(|b| std::str::from_utf8(b).ok()).map(str::to_string)
    }

    /// The first field `n` that is a varint.
    pub fn varint(fields: &[(u32, Wire<'_>)], n: u32) -> Option<u64> {
        fields.iter().find_map(|(f, w)| match w {
            Wire::Varint(v) if *f == n => Some(*v),
            _ => None,
        })
    }

    /// Every length-delimited field `n` (a repeated message or string).
    pub fn all<'a, 'b>(fields: &'b [(u32, Wire<'a>)], n: u32) -> impl Iterator<Item = &'a [u8]> + 'b {
        fields.iter().filter_map(move |(f, w)| match w {
            Wire::Len(b) if *f == n => Some(*b),
            _ => None,
        })
    }
}

/// An XML document, read without ever leaving the file: a DOCTYPE is
/// skipped whole (nothing is fetched, no entity of its own is expanded),
/// only the five named entities and character references are decoded.
pub mod xml {
    use super::DEPTH;

    /// The most elements, texts and comments one document keeps.
    pub const NODE_CAP: usize = 400_000;

    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct El {
        /// The name as written, prefix and all (`atom:link`).
        pub name: String,
        pub attrs: Vec<(String, String)>,
        pub kids: Vec<Kid>,
    }

    #[derive(Clone, Debug, PartialEq)]
    pub enum Kid {
        El(El),
        Text(String),
        Comment(String),
    }

    /// A parsed document.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct Parsed {
        pub root: El,
        /// The XML declaration's content, if any (`version="1.0" …`).
        pub decl: String,
        /// The DOCTYPE's name, if any: it was skipped, never followed.
        pub doctype: String,
        /// The document was cut: at [`NODE_CAP`], or below [`DEPTH`].
        pub cut: bool,
    }

    impl El {
        /// The name without its namespace prefix.
        pub fn local(&self) -> &str {
            self.name.rsplit(':').next().unwrap_or(&self.name)
        }

        /// An attribute by its name (as written, else by its local name).
        pub fn attr(&self, name: &str) -> Option<&str> {
            self.attrs
                .iter()
                .find(|(k, _)| k == name)
                .or_else(|| self.attrs.iter().find(|(k, _)| k.rsplit(':').next() == Some(name)))
                .map(|(_, v)| v.as_str())
        }

        /// The child elements.
        pub fn els(&self) -> impl Iterator<Item = &El> {
            self.kids.iter().filter_map(|k| match k {
                Kid::El(e) => Some(e),
                _ => None,
            })
        }

        /// The child elements of that local name.
        pub fn all<'a>(&'a self, local: &'a str) -> impl Iterator<Item = &'a El> {
            self.els().filter(move |e| e.local() == local)
        }

        /// The first child element of that local name.
        pub fn child(&self, local: &str) -> Option<&El> {
            self.els().find(|e| e.local() == local)
        }

        /// The text of the first child of that local name, trimmed.
        pub fn child_text(&self, local: &str) -> Option<String> {
            self.child(local).map(El::text)
        }

        /// All the text below this element, in order, trimmed.
        pub fn text(&self) -> String {
            let mut out = String::new();
            let mut stack: Vec<std::slice::Iter<'_, Kid>> = vec![self.kids.iter()];
            while let Some(top) = stack.last_mut() {
                match top.next() {
                    Some(Kid::Text(t)) => out.push_str(t),
                    Some(Kid::El(e)) => stack.push(e.kids.iter()),
                    Some(Kid::Comment(_)) => {}
                    None => {
                        stack.pop();
                    }
                }
            }
            out.trim().to_string()
        }
    }

    /// The five named entities and character references decoded; any
    /// other `&name;` stays as written.
    pub fn unescape(s: &str) -> String {
        if !s.contains('&') {
            return s.to_string();
        }
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some(at) = rest.find('&') {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            let end = rest.bytes().take(12).position(|b| b == b';');
            let known = end.and_then(|end| {
                let name = &rest[1..end];
                let c = match name {
                    "lt" => '<',
                    "gt" => '>',
                    "amp" => '&',
                    "quot" => '"',
                    "apos" => '\'',
                    _ => {
                        let code = name.strip_prefix('#')?;
                        let n = match code.strip_prefix(['x', 'X']) {
                            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                            None => code.parse().ok()?,
                        };
                        char::from_u32(n)?
                    }
                };
                Some((c, end + 1))
            });
            match known {
                Some((c, len)) => {
                    out.push(c);
                    rest = &rest[len..];
                }
                None => {
                    out.push('&');
                    rest = &rest[1..];
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// Parse `text`. Lenient where a person's file is: an unclosed tag
    /// closes at its parent's end, a stray closer is ignored. Refused
    /// only when no element opens.
    pub fn parse(text: &str) -> Result<Parsed, String> {
        let mut doc = Parsed::default();
        // The open elements, the root's holder first.
        let mut stack: Vec<El> = vec![El::default()];
        let mut count = 0usize;
        let mut at = 0usize;
        let close = |stack: &mut Vec<El>| {
            if stack.len() > 1 {
                let done = stack.pop().unwrap();
                stack.last_mut().unwrap().kids.push(Kid::El(done));
            }
        };
        while let Some(open) = text[at..].find('<') {
            let open = at + open;
            if stack.len() > 1 {
                let before = &text[at..open];
                if !before.trim().is_empty() {
                    stack.last_mut().unwrap().kids.push(Kid::Text(unescape(before)));
                    count += 1;
                }
            }
            let rest = &text[open..];
            if let Some(body) = rest.strip_prefix("<!--") {
                let len = body.find("-->").unwrap_or(body.len());
                if stack.len() > 1 {
                    stack.last_mut().unwrap().kids.push(Kid::Comment(body[..len].trim().to_string()));
                    count += 1;
                }
                at = (open + 4 + len + 3).min(text.len());
            } else if let Some(body) = rest.strip_prefix("<![CDATA[") {
                let len = body.find("]]>").unwrap_or(body.len());
                if stack.len() > 1 {
                    stack.last_mut().unwrap().kids.push(Kid::Text(body[..len].to_string()));
                    count += 1;
                }
                at = (open + 9 + len + 3).min(text.len());
            } else if let Some(body) = rest.strip_prefix("<?") {
                let len = body.find("?>").unwrap_or(body.len());
                if let Some(decl) = body[..len].strip_prefix("xml").filter(|d| d.starts_with(char::is_whitespace)) {
                    doc.decl = decl.trim().to_string();
                }
                at = (open + 2 + len + 2).min(text.len());
            } else if let Some(body) = rest.strip_prefix("<!") {
                // A DOCTYPE ends at the `>` outside its `[…]` subset and
                // its quotes: skipped whole.
                let (mut square, mut quote, mut len) = (0usize, None::<u8>, body.len());
                for (i, b) in body.bytes().enumerate() {
                    match (quote, b) {
                        (Some(q), _) if b == q => quote = None,
                        (Some(_), _) => {}
                        (None, b'"' | b'\'') => quote = Some(b),
                        (None, b'[') => square += 1,
                        (None, b']') => square = square.saturating_sub(1),
                        (None, b'>') if square == 0 => {
                            len = i;
                            break;
                        }
                        _ => {}
                    }
                }
                if let Some(name) = body.strip_prefix("DOCTYPE") {
                    doc.doctype = name.split_whitespace().next().unwrap_or("").trim_end_matches(['>', '[']).to_string();
                }
                at = (open + 2 + len + 1).min(text.len());
            } else {
                // A tag ends at the `>` outside its quoted values.
                let (mut quote, mut len) = (None::<u8>, None);
                for (i, b) in rest.bytes().enumerate().skip(1) {
                    match (quote, b) {
                        (Some(q), _) if b == q => quote = None,
                        (Some(_), _) => {}
                        (None, b'"' | b'\'') => quote = Some(b),
                        (None, b'>') => {
                            len = Some(i);
                            break;
                        }
                        _ => {}
                    }
                }
                let Some(len) = len else { break };
                let body = &rest[1..len];
                at = open + len + 1;
                if let Some(name) = body.strip_prefix('/') {
                    // The closer of an open element closes it and all
                    // opened inside it; any other closer is stray.
                    let name = name.trim();
                    if let Some(depth) = stack.iter().rposition(|e| e.name == name).filter(|d| *d > 0) {
                        while stack.len() > depth {
                            close(&mut stack);
                        }
                    }
                } else {
                    let (body, empty) = match body.strip_suffix('/') {
                        Some(b) => (b, true),
                        None => (body, false),
                    };
                    let el = element(body);
                    if el.name.is_empty() {
                        continue;
                    }
                    count += 1;
                    if empty {
                        stack.last_mut().unwrap().kids.push(Kid::El(el));
                    } else if stack.len() > DEPTH {
                        // Deeper than a reader follows: its content is
                        // skipped to its own closer's level by not opening.
                        doc.cut = true;
                    } else {
                        stack.push(el);
                    }
                }
            }
            if count >= NODE_CAP {
                doc.cut = true;
                break;
            }
        }
        while stack.len() > 1 {
            close(&mut stack);
        }
        let holder = stack.pop().unwrap_or_default();
        doc.root = holder
            .kids
            .into_iter()
            .find_map(|k| match k {
                Kid::El(e) => Some(e),
                _ => None,
            })
            .ok_or("no XML element in it")?;
        Ok(doc)
    }

    /// A start tag's name and attributes.
    fn element(body: &str) -> El {
        let body = body.trim();
        let end = body.find(char::is_whitespace).unwrap_or(body.len());
        let mut el = El { name: body[..end].to_string(), ..El::default() };
        let mut rest = body[end..].trim_start();
        while !rest.is_empty() {
            let Some(eq) = rest.find('=') else { break };
            let key = rest[..eq].trim();
            let after = rest[eq + 1..].trim_start();
            let (value, next) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => match after[1..].find(q) {
                    Some(n) => (&after[1..1 + n], &after[n + 2..]),
                    None => (&after[1..], ""),
                },
                _ => {
                    let n = after.find(char::is_whitespace).unwrap_or(after.len());
                    (&after[..n], &after[n..])
                }
            };
            if !key.is_empty() {
                el.attrs.push((key.to_string(), unescape(value)));
            }
            rest = next.trim_start();
        }
        el
    }

    /// The root element's name in a document's first bytes, without
    /// parsing it: past the declaration, comments and DOCTYPE.
    pub fn root_name(head: &str) -> Option<&str> {
        let mut rest = head.trim_start_matches('\u{feff}').trim_start();
        loop {
            if let Some(r) = rest.strip_prefix("<?") {
                rest = r[r.find("?>")? + 2..].trim_start();
            } else if let Some(r) = rest.strip_prefix("<!--") {
                rest = r[r.find("-->")? + 3..].trim_start();
            } else if let Some(r) = rest.strip_prefix("<!") {
                // A DOCTYPE with a subset ends at `]>`.
                let end = match (r.find('['), r.find('>')?) {
                    (Some(sq), gt) if sq < gt => r.find("]>")? + 2,
                    (_, gt) => gt + 1,
                };
                rest = r[end..].trim_start();
            } else {
                let r = rest.strip_prefix('<')?;
                let end = r.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
                return (end > 0).then(|| &r[..end]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_reads_what_is_there_and_nothing_past_it() {
        let mut r = Rd::new(&[1, 2, 3, 4, 0x96, 0x01, 0xff]);
        assert_eq!(r.le16(), Some(0x0201));
        assert_eq!(r.be16(), Some(0x0304));
        assert_eq!(r.varint(), Some(150));
        assert_eq!(r.le32(), None);
        assert_eq!(r.u8(), Some(0xff));
        assert!(r.eof() && r.u8().is_none() && r.take(usize::MAX).is_none());
        assert_eq!(Rd::new(&[1, 2, 3]).uint(3, true), Some(0x010203));
        assert_eq!(Rd::new(&[1, 2, 3]).uint(3, false), Some(0x030201));
        assert_eq!(Rd::new(&[0xff; 11]).varint(), None);
        assert_eq!((zigzag(0), zigzag(1), zigzag(2), zigzag(3)), (0, -1, 1, -2));
        assert_eq!(Rd::new(b"ab\0cd").until(0), Some(&b"ab"[..]));
    }

    #[test]
    fn a_value_becomes_its_tree() {
        let v = Val::map([
            ("name", Val::str("ada")),
            ("tags", Val::List(vec![Val::Int(1), Val::tag("set", Val::List(vec![Val::Bool(true)]))])),
            ("when", Val::tag("date", Val::Raw("2024-01-02".into()))),
            ("raw", Val::Bytes(vec![0xde, 0xad])),
            ("f", Val::Float(2.0)),
        ]);
        let (nodes, total) = nodes(&v);
        let flat: Vec<(usize, &str, &str)> =
            nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect();
        assert_eq!(
            flat,
            [
                (0, "name", "ada"),
                (0, "tags", ""),
                (1, "[0]", "1"),
                (1, "[1]", "set"),
                (2, "[0]", "true"),
                (0, "when", "date 2024-01-02"),
                (0, "raw", "2 B · de ad"),
                (0, "f", "2.0"),
            ]
        );
        assert_eq!(total, 8);
        assert_eq!(v.get("name").and_then(Val::as_str), Some("ada"));
        // A scalar alone is one row; a wall of nesting stops at the cap.
        assert_eq!(super::nodes(&Val::Int(7)).0[0].value, "7");
        let mut deep = Val::List(vec![]);
        for _ in 0..300 {
            deep = Val::List(vec![deep]);
        }
        let (nodes, _) = super::nodes(&deep);
        assert!(nodes.len() <= DEPTH + 1 && nodes.last().unwrap().value.contains("deeper"), "{}", nodes.len());
        // A huge list is counted whole and kept to the cap.
        let (nodes, total) = super::nodes(&Val::List(vec![Val::Null; NODE_CAP + 5]));
        assert_eq!((nodes.len(), total), (NODE_CAP, NODE_CAP + 5));
    }

    #[test]
    fn a_protobuf_message_gives_its_fields() {
        // field 1 varint 150, field 2 "hi", field 3 fixed32 1.
        let b = [0x08, 0x96, 0x01, 0x12, 0x02, b'h', b'i', 0x1d, 1, 0, 0, 0];
        let f = pb::fields(&b).unwrap();
        assert_eq!(pb::varint(&f, 1), Some(150));
        assert_eq!(pb::string(&f, 2).as_deref(), Some("hi"));
        assert_eq!(f[2], (3, pb::Wire::Fixed32(1)));
        assert_eq!(pb::all(&f, 2).count(), 1);
        // A length past the end, a field 0 and a group are no message.
        assert!(pb::fields(&[0x12, 0x05, b'h']).is_none());
        assert!(pb::fields(&[0x00, 0x01]).is_none());
        assert!(pb::fields(&[0x0b]).is_none());
    }

    #[test]
    fn xml_parses_to_its_elements() {
        let src = "\u{feff}<?xml version=\"1.0\"?>\n<!DOCTYPE a [ <!ENTITY x \"boom\"> ]>\n<!-- c -->\n\
                   <a:root xmlns:a=\"urn:a\" id='1 > 0'><b>x &amp; y &#65;&#x42; &x;</b><c/><![CDATA[<raw>]]>\
                   <d>un<e>closed</d><!-- note --></a:root>";
        let doc = xml::parse(src).unwrap();
        assert_eq!(doc.decl, "version=\"1.0\"");
        assert_eq!(doc.doctype, "a");
        let root = &doc.root;
        assert_eq!((root.name.as_str(), root.local()), ("a:root", "root"));
        assert_eq!(root.attr("id"), Some("1 > 0"));
        assert_eq!(root.attr("a"), Some("urn:a"));
        // The DOCTYPE's own entity is never expanded.
        assert_eq!(root.child_text("b").as_deref(), Some("x & y AB &x;"));
        assert!(root.child("c").is_some());
        assert!(root.kids.contains(&xml::Kid::Text("<raw>".into())));
        assert_eq!(root.child("d").unwrap().text(), "unclosed");
        assert!(root.kids.contains(&xml::Kid::Comment("note".into())));
        assert_eq!(xml::root_name(src), Some("a:root"));
        assert_eq!(xml::root_name("<!-- x --><rss version=\"2.0\">"), Some("rss"));
        assert_eq!(xml::root_name("plain"), None);
        assert!(xml::parse("no tags").is_err());
        // A wall of nesting is cut, never followed down the stack.
        let deep = "<a>".repeat(100_000);
        assert!(xml::parse(&deep).unwrap().cut);
        assert!(xml::parse("<a><b></c></b></a>").unwrap().root.child("b").is_some());
    }

    /// Every reader of the pack, fed noise — raw bytes, then the marks
    /// its text formats are made of — answers or refuses: none panics.
    #[test]
    fn no_reader_panics_on_noise() {
        let ids = [
            crate::serial::IDS,
            crate::conf::IDS,
            crate::kinds::IDS,
            crate::stats::IDS,
            crate::columnar::IDS,
            crate::mlmodel::IDS,
            crate::onnx::IDS,
            crate::rdata::IDS,
            crate::sas::IDS,
            crate::stata::IDS,
            crate::spss::IDS,
            crate::matfile::IDS,
            crate::orc::IDS,
            crate::arrow::IDS,
            crate::parquet::IDS,
            crate::avro::IDS,
            crate::netcdf::IDS,
            crate::hdf5::IDS,
        ]
        .concat();
        let marks: Vec<char> = "{}[]()<>\"'=:;,.#@%&*!?/\\-+| \n\tabx019\u{e9}\u{d6}\u{2028}r\"sl".chars().collect();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..500usize {
            let raw: Vec<u8> = (0..round % 160).map(|_| (next() >> 24) as u8).collect();
            let text: String = (0..round % 120).map(|_| marks[next() as usize % marks.len()]).collect();
            for id in &ids {
                for bytes in [&raw[..], text.as_bytes()] {
                    let input = Input::of("x", bytes);
                    assert!(route(id, &input).is_some(), "{id} has no reader");
                }
            }
            // The older readers the pack rewrote read the same noise.
            for id in ["yaml", "toml", "json", "jsonl", "xml"] {
                for bytes in [&raw[..], text.as_bytes()] {
                    crate::data::core(&Doc::default(), id, bytes).unwrap();
                }
                let lines = text.replace(['%', '&'], "\n  ").replace('@', "\n- ");
                crate::data::core(&Doc::default(), id, lines.as_bytes()).unwrap();
            }
            _ = crate::sig::data::magic(&raw);
            _ = crate::sig::data::text(&text);
            for core in ["xml", "json", "txt", "zip", "gzip", "shell", "hdf5"] {
                _ = crate::sig::data::refine(core, &raw);
                _ = crate::sig::data::refine(core, text.as_bytes());
            }
        }
    }

    #[test]
    fn an_input_serves_its_two_ends() {
        let head = [1u8, 2, 3, 4];
        let tail = [9u8, 8];
        let i = Input { name: "x", head: &head, tail: &tail, size: 100 };
        assert!(!i.whole());
        assert_eq!(i.at(1, 2), Some(&[2u8, 3][..]));
        assert_eq!(i.at(98, 2), Some(&[9u8, 8][..]));
        assert_eq!(i.at(50, 2), None);
        assert_eq!(i.at(u64::MAX, 2), None);
        assert_eq!(i.end(1), Some(&[8u8][..]));
        assert!(i.cut_note().is_some());
        let w = Input::of("x", &head);
        assert!(w.whole() && w.end(2) == Some(&[3u8, 4][..]) && w.cut_note().is_none());
    }
}
