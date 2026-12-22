//! R's saved objects: a single object (`.rds`) or a workspace of named
//! ones (`.rda`, `.RData`). A data frame is a table of its rows (factors
//! by their levels, dates as dates); anything else is the tree of its
//! values. The serialization is read in its XDR, native and ASCII forms
//! under gzip, bzip2 or xz; code and environments are named, never
//! run. Lengths are checked against the bytes left, depth and counts
//! are capped.

use crate::dkit::{Answer, DEPTH, Input, ROW_CAP, Rd, Val, View, float};
use crate::lake;
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["rds", "rda"];

/// The elements of a vector shown in a tree.
const PEEK: usize = 64;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    matches!(id, "rds" | "rda").then(|| read(input))
}

/// What an uncompressed file opens with: `rda` for a workspace, `rds`
/// for one object.
fn kind(plain: &[u8]) -> Option<&'static str> {
    let version = |b: &[u8]| matches!(b, [0, 0, 0, 2 | 3, ..] | [2 | 3, 0, 0, 0, ..]);
    if plain.starts_with(b"RDX") || plain.starts_with(b"RDA") || plain.starts_with(b"RDB") {
        return matches!(plain.get(3..5), Some([b'2' | b'3', b'\n'])).then_some("rda");
    }
    match plain {
        [b'X' | b'B', b'\n', rest @ ..] if version(rest) => Some("rds"),
        [b'A', b'\n', b'2' | b'3', b'\n', ..] => Some("rds"),
        _ => None,
    }
}

/// By signature, when no core signature matched: an uncompressed file.
pub fn magic(head: &[u8]) -> Option<Hit> {
    kind(head).map(|id| (id, "R serialization header"))
}

/// A closer look at what the core named `id`: a gzip or bzip2 stream
/// that opens with R's header (an xz one is told by its name).
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    use std::io::Read as _;
    let mut first = [0u8; 16];
    let n = match id {
        "gzip" => flate2::read::GzDecoder::new(head).read(&mut first).ok()?,
        "bzip2" => bzip2_rs::DecoderReader::new(head).read(&mut first).ok()?,
        _ => return None,
    };
    kind(&first[..n]).map(|id| (id, "R serialization header, compressed"))
}

/// A value.
#[derive(Clone, Debug)]
enum R {
    Null,
    Sym(String),
    Lgl(Vec<i32>),
    Int(Vec<i32>),
    Real(Vec<f64>),
    Cplx(Vec<(f64, f64)>),
    Str(Vec<Option<String>>),
    List(Vec<Obj>),
    /// A pairlist or a call: each element with its tag.
    Pair(Vec<(Option<String>, Obj)>),
    Raw(Vec<u8>),
    /// A sequence kept compact: its length, start and step.
    Seq(u64, f64, f64),
    /// Something named, not opened: an environment, a function, code.
    Other(String),
}

/// A value and its attributes.
#[derive(Clone, Debug)]
struct Obj {
    v: R,
    attrs: Vec<(String, Obj)>,
}

impl Obj {
    fn of(v: R) -> Self {
        Self { v, attrs: Vec::new() }
    }

    fn attr(&self, name: &str) -> Option<&Obj> {
        self.attrs.iter().find(|a| a.0 == name).map(|a| &a.1)
    }

    fn strings(&self) -> Vec<String> {
        match &self.v {
            R::Str(s) => s.iter().map(|s| s.clone().unwrap_or_default()).collect(),
            _ => Vec::new(),
        }
    }

    fn is(&self, class: &str) -> bool {
        self.attr("class").is_some_and(|c| c.strings().iter().any(|s| s == class))
    }

    fn len(&self) -> usize {
        match &self.v {
            R::Lgl(v) | R::Int(v) => v.len(),
            R::Real(v) => v.len(),
            R::Cplx(v) => v.len(),
            R::Str(v) => v.len(),
            R::List(v) => v.len(),
            R::Pair(v) => v.len(),
            R::Raw(v) => v.len(),
            R::Seq(n, ..) => usize::try_from(*n).unwrap_or(usize::MAX),
            R::Null => 0,
            _ => 1,
        }
    }
}

/// Where the values come from: binary (XDR or native) or ASCII.
enum Src<'a> {
    Binary(Rd<'a>, bool),
    Ascii(Rd<'a>),
}

struct Reader<'a> {
    src: Src<'a>,
    /// Symbols and environments already met, which later items refer to.
    refs: Vec<R>,
    budget: usize,
}

type Res<T> = Result<T, String>;

fn cut() -> String {
    "the data ends before the object does".to_string()
}

impl Reader<'_> {
    /// The next whitespace-separated word of an ASCII file.
    fn word(r: &mut Rd) -> Res<String> {
        while r.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            r.i += 1;
        }
        let start = r.i;
        while r.peek().is_some_and(|c| !c.is_ascii_whitespace()) {
            r.i += 1;
        }
        if r.i == start {
            return Err(cut());
        }
        Ok(String::from_utf8_lossy(&r.b[start..r.i]).into_owned())
    }

    fn int(&mut self) -> Res<i32> {
        match &mut self.src {
            Src::Binary(r, big) => r.uint(4, *big).map(|v| v as u32 as i32).ok_or_else(cut),
            Src::Ascii(r) => {
                let w = Self::word(r)?;
                if w == "NA" {
                    Ok(i32::MIN)
                } else {
                    w.parse().map_err(|_| format!("{w:?} where a whole number belongs"))
                }
            }
        }
    }

    fn real(&mut self) -> Res<f64> {
        match &mut self.src {
            Src::Binary(r, big) => r.uint(8, *big).map(f64::from_bits).ok_or_else(cut),
            Src::Ascii(r) => {
                let w = Self::word(r)?;
                Ok(match w.as_str() {
                    "NA" => f64::from_bits(0x7ff0_0000_0000_07a2),
                    "NaN" => f64::NAN,
                    "Inf" => f64::INFINITY,
                    "-Inf" => f64::NEG_INFINITY,
                    w => w.parse().map_err(|_| format!("{w:?} where a number belongs"))?,
                })
            }
        }
    }

    /// `n` bytes of text.
    fn bytes(&mut self, n: usize) -> Res<Vec<u8>> {
        match &mut self.src {
            Src::Binary(r, _) => r.take(n).map(<[u8]>::to_vec).ok_or_else(cut),
            Src::Ascii(r) => {
                while r.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                    r.i += 1;
                }
                // Escapes stand for the bytes they name.
                let mut out = Vec::with_capacity(n.min(1 << 16));
                while out.len() < n {
                    let c = r.u8().ok_or_else(cut)?;
                    if c != b'\\' {
                        out.push(c);
                        continue;
                    }
                    let e = r.u8().ok_or_else(cut)?;
                    out.push(match e {
                        b'n' => b'\n',
                        b't' => b'\t',
                        b'v' => 0x0b,
                        b'b' => 0x08,
                        b'r' => b'\r',
                        b'f' => 0x0c,
                        b'a' => 0x07,
                        b'0'..=b'7' => {
                            let mut v = u32::from(e - b'0');
                            for _ in 0..2 {
                                match r.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        v = v * 8 + u32::from(d - b'0');
                                        r.i += 1;
                                    }
                                    _ => break,
                                }
                            }
                            v as u8
                        }
                        other => other,
                    });
                }
                Ok(out)
            }
        }
    }

    /// A vector's length, checked against what is left to read.
    fn length(&mut self, each: usize) -> Res<usize> {
        let n = self.int()?;
        let n = if n == -1 {
            let (hi, lo) = (self.int()? as u32, self.int()? as u32);
            u64::from(hi) << 32 | u64::from(lo)
        } else {
            u64::try_from(n).map_err(|_| "a vector of negative length".to_string())?
        };
        let left = match &self.src {
            Src::Binary(r, _) => r.left() / each.max(1),
            Src::Ascii(r) => r.left(),
        };
        if n > left as u64 {
            return Err(cut());
        }
        Ok(n as usize)
    }

    /// A value's attributes: a pairlist of names and values.
    fn attrs(&mut self, depth: usize) -> Res<Vec<(String, Obj)>> {
        Ok(match self.item(depth + 1)?.v {
            R::Pair(pairs) => pairs.into_iter().map(|(tag, v)| (tag.unwrap_or_default(), v)).collect(),
            _ => Vec::new(),
        })
    }

    fn item(&mut self, depth: usize) -> Res<Obj> {
        let flags = self.int()?;
        self.item_of(flags, depth)
    }

    fn item_of(&mut self, flags: i32, depth: usize) -> Res<Obj> {
        if depth > DEPTH {
            return Err("an object nested too deep".to_string());
        }
        self.budget = self.budget.checked_sub(1).ok_or("an object of too many parts")?;
        let ty = flags & 0xff;
        let (has_attr, has_tag) = (flags & 0x200 != 0, flags & 0x400 != 0);
        let mut obj = Obj::of(match ty {
            254 | 0 => R::Null,
            253 => R::Other("the global environment".into()),
            252 => R::Other("an unbound value".into()),
            251 => R::Other("a missing argument".into()),
            250 => R::Other("the base namespace".into()),
            242 => R::Other("the empty environment".into()),
            241 => R::Other("the base environment".into()),
            255 => {
                let i = if flags >> 8 == 0 { self.int()? } else { flags >> 8 };
                let at = usize::try_from(i).ok().and_then(|i| i.checked_sub(1));
                // The flags' upper bits are the index here, not attribute marks.
                return at
                    .and_then(|i| self.refs.get(i))
                    .cloned()
                    .map(Obj::of)
                    .ok_or_else(|| "a reference to nothing read before".to_string());
            }
            1 => {
                let name = match self.item(depth + 1)?.v {
                    R::Str(mut s) => s.pop().flatten().unwrap_or_default(),
                    _ => String::new(),
                };
                self.refs.push(R::Sym(name.clone()));
                R::Sym(name)
            }
            2 | 3 | 5 | 6 | 17 | 239 | 240 => {
                // A chain of cells: read along its tail, not down it.
                let mut pairs = Vec::new();
                let mut first_attrs = Vec::new();
                let mut flags = flags;
                loop {
                    if flags & 0x200 != 0 || matches!(flags & 0xff, 239 | 240) {
                        let attrs = self.attrs(depth)?;
                        if pairs.is_empty() {
                            first_attrs = attrs;
                        }
                    }
                    let tag = if flags & 0x400 != 0 {
                        match self.item(depth + 1)?.v {
                            R::Sym(s) => Some(s),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let car = self.item(depth + 1)?;
                    pairs.push((tag, car));
                    self.budget = self.budget.checked_sub(1).ok_or("an object of too many parts")?;
                    let next = self.int()?;
                    if next & 0xff == ty && ty == 2 {
                        flags = next;
                        continue;
                    }
                    let tail = self.item_of(next, depth + 1)?;
                    if !matches!(tail.v, R::Null) {
                        pairs.push((None, tail));
                    }
                    break;
                }
                let v = match ty {
                    3 => R::Other("a function".into()),
                    5 => R::Other("a promise".into()),
                    6 | 240 => R::Other(format!("a call to {}", call_name(&pairs))),
                    _ => R::Pair(pairs),
                };
                return Ok(Obj { v, attrs: first_attrs });
            }
            4 => {
                self.int()?;
                self.refs.push(R::Other("an environment".into()));
                for _ in 0..4 {
                    self.item(depth + 1)?;
                }
                R::Other("an environment".into())
            }
            247..=249 => {
                self.int()?;
                let n = self.length(4)?;
                let mut words = Vec::new();
                for _ in 0..n {
                    if let R::Str(mut s) = self.item(depth + 1)?.v {
                        words.push(s.pop().flatten().unwrap_or_default());
                    }
                }
                let what = match ty {
                    249 => format!("the namespace {}", words.first().cloned().unwrap_or_default()),
                    248 => format!("the package {}", words.first().cloned().unwrap_or_default()),
                    _ => "a persistent object".to_string(),
                };
                self.refs.push(R::Other(what.clone()));
                R::Other(what)
            }
            22 => {
                self.refs.push(R::Other("an external pointer".into()));
                self.item(depth + 1)?;
                self.item(depth + 1)?;
                R::Other("an external pointer".into())
            }
            23 => {
                self.refs.push(R::Other("a weak reference".into()));
                R::Other("a weak reference".into())
            }
            7 | 8 => {
                let n = self.length(1)?;
                R::Other(format!("the built-in {}", String::from_utf8_lossy(&self.bytes(n)?)))
            }
            9 => {
                let n = self.int()?;
                if n == -1 {
                    R::Str(vec![None])
                } else {
                    let n = usize::try_from(n).map_err(|_| cut())?;
                    let b = self.bytes(n)?;
                    // Bit 2 of the levels marks Latin-1.
                    let text = if flags >> 12 & 4 != 0 {
                        b.iter().map(|c| char::from(*c)).collect()
                    } else {
                        lake::text(&b, true)
                    };
                    R::Str(vec![Some(text)])
                }
            }
            10 | 13 => {
                let n = self.length(4)?;
                let v = (0..n).map(|_| self.int()).collect::<Res<Vec<_>>>()?;
                if ty == 10 { R::Lgl(v) } else { R::Int(v) }
            }
            14 => {
                let n = self.length(8)?;
                R::Real((0..n).map(|_| self.real()).collect::<Res<_>>()?)
            }
            15 => {
                let n = self.length(16)?;
                R::Cplx((0..n).map(|_| Ok((self.real()?, self.real()?))).collect::<Res<_>>()?)
            }
            16 => {
                let n = self.length(4)?;
                let mut out = Vec::with_capacity(n);
                for _ in 0..n {
                    out.push(match self.item(depth + 1)?.v {
                        R::Str(mut s) => s.pop().flatten(),
                        _ => None,
                    });
                }
                R::Str(out)
            }
            19 | 20 => {
                let n = self.length(4)?;
                let mut out = Vec::with_capacity(n);
                for _ in 0..n {
                    out.push(self.item(depth + 1)?);
                }
                R::List(out)
            }
            24 => {
                let n = self.length(1)?;
                match &mut self.src {
                    Src::Binary(..) => R::Raw(self.bytes(n)?),
                    Src::Ascii(r) => {
                        let mut out = Vec::with_capacity(n);
                        for _ in 0..n {
                            out.push(
                                u8::from_str_radix(&Self::word(r)?, 16)
                                    .map_err(|_| "a raw byte that is not hex".to_string())?,
                            );
                        }
                        R::Raw(out)
                    }
                }
            }
            25 => R::Other("an S4 object".into()),
            21 => {
                let n = self.length(1)?;
                let _ = n;
                self.bytecode(depth + 1)?;
                R::Other("compiled code".into())
            }
            238 => {
                let info = self.item(depth + 1)?;
                let state = self.item(depth + 1)?;
                let attrs = self.attrs(depth)?;
                let class = match &info.v {
                    R::Pair(p) => match p.first().map(|p| &p.1.v) {
                        Some(R::Sym(s)) => s.clone(),
                        _ => String::new(),
                    },
                    _ => String::new(),
                };
                let v = altrep(&class, state);
                return Ok(Obj { v, attrs });
            }
            other => return Err(format!("a value of type {other}: not one this reads")),
        });
        if has_attr && ty != 9 {
            obj.attrs = self.attrs(depth)?;
        }
        let _ = has_tag;
        Ok(obj)
    }

    /// Compiled code: its instructions and constants are read past.
    fn bytecode(&mut self, depth: usize) -> Res<()> {
        if depth > DEPTH {
            return Err("code nested too deep".to_string());
        }
        self.item(depth + 1)?;
        let n = self.int()?;
        for _ in 0..n.max(0) {
            let ty = self.int()?;
            match ty {
                21 => self.bytecode(depth + 1)?,
                2 | 6 | 239 | 240 | 243 | 244 => self.code_lang(ty, depth + 1)?,
                _ => {
                    self.item(depth + 1)?;
                }
            }
        }
        Ok(())
    }

    /// A call inside compiled code.
    fn code_lang(&mut self, ty: i32, depth: usize) -> Res<()> {
        if depth > 4 * DEPTH {
            return Err("code nested too deep".to_string());
        }
        self.budget = self.budget.checked_sub(1).ok_or("an object of too many parts")?;
        let mut ty = ty;
        loop {
            match ty {
                243 => {
                    self.int()?;
                    return Ok(());
                }
                244 => {
                    self.int()?;
                    ty = self.int()?;
                }
                2 | 6 | 239 | 240 => {
                    if matches!(ty, 239 | 240) {
                        self.item(depth + 1)?;
                    }
                    self.item(depth + 1)?;
                    let car = self.int()?;
                    self.code_lang(car, depth + 1)?;
                    // The tail is read along, not down.
                    ty = self.int()?;
                }
                _ => {
                    self.item(depth + 1)?;
                    return Ok(());
                }
            }
        }
    }
}

/// The name a call calls.
fn call_name(pairs: &[(Option<String>, Obj)]) -> String {
    match pairs.first().map(|p| &p.1.v) {
        Some(R::Sym(s)) => s.clone(),
        _ => "…".to_string(),
    }
}

/// A compact representation as the vector it stands for.
fn altrep(class: &str, state: Obj) -> R {
    let first = |o: Obj| match o.v {
        R::List(mut l) if !l.is_empty() => l.swap_remove(0).v,
        R::Pair(mut p) if !p.is_empty() => p.swap_remove(0).1.v,
        v => v,
    };
    match class {
        "compact_intseq" | "compact_realseq" => match state.v {
            R::Real(v) if v.len() == 3 && v[0] >= 0.0 => R::Seq(v[0] as u64, v[1], v[2]),
            _ => R::Other(format!("a compact sequence ({class})")),
        },
        "deferred_string" => match first(state) {
            R::Int(v) => R::Str(v.iter().map(|x| (*x != i32::MIN).then(|| x.to_string())).collect()),
            R::Real(v) => R::Str(v.iter().map(|x| (!is_na(*x)).then(|| lake::number(*x))).collect()),
            R::Seq(n, start, step) => {
                R::Str((0..n.min(4_000_000)).map(|i| Some(lake::number(start + step * i as f64))).collect())
            }
            other => other,
        },
        c if c.starts_with("wrap_") => first(state),
        _ => R::Other(format!("a compact vector ({class})")),
    }
}

/// R's missing real: a NaN that carries 1954.
fn is_na(x: f64) -> bool {
    x.is_nan() && x.to_bits() & 0xffff_ffff == 1954
}

/// Element `i` of a vector as a table cell, by the vector's class.
fn cell(o: &Obj, i: usize) -> String {
    let int = |x: i32| -> String {
        if x == i32::MIN {
            return String::new();
        }
        if let Some(levels) = o.attr("levels") {
            return match &levels.v {
                R::Str(l) => usize::try_from(x)
                    .ok()
                    .and_then(|x| x.checked_sub(1))
                    .and_then(|x| l.get(x))
                    .cloned()
                    .flatten()
                    .unwrap_or_else(|| x.to_string()),
                _ => x.to_string(),
            };
        }
        if o.is("Date") { lake::day(i64::from(x)) } else { x.to_string() }
    };
    let real = |x: f64| -> String {
        if is_na(x) {
            String::new()
        } else if x.is_nan() {
            "NaN".to_string()
        } else if o.is("Date") {
            lake::day(x.floor() as i64)
        } else if o.is("POSIXct") {
            lake::stamp((x * 1000.0).round() as i64, 1000, true)
        } else {
            lake::number(x)
        }
    };
    match &o.v {
        R::Lgl(v) => v.get(i).map_or(String::new(), |x| match *x {
            i32::MIN => String::new(),
            0 => "FALSE".to_string(),
            _ => "TRUE".to_string(),
        }),
        R::Int(v) => v.get(i).map_or(String::new(), |x| int(*x)),
        R::Real(v) => v.get(i).map_or(String::new(), |x| real(*x)),
        R::Seq(n, start, step) if (i as u64) < *n => {
            let x = start + step * i as f64;
            if o.is("Date") { lake::day(x as i64) } else { lake::number(x) }
        }
        R::Cplx(v) => v.get(i).map_or(String::new(), |(re, im)| {
            format!("{}{}{}i", float(*re), if *im < 0.0 { "-" } else { "+" }, float(im.abs()))
        }),
        R::Str(v) => v.get(i).cloned().flatten().unwrap_or_default(),
        R::List(v) => v.get(i).map_or(String::new(), |x| lake::cell(&value(x, 0))),
        R::Raw(v) => v.get(i).map_or(String::new(), |x| format!("{x:02x}")),
        _ => String::new(),
    }
}

/// An object as a value for the tree.
fn value(o: &Obj, depth: usize) -> Val {
    if depth > DEPTH {
        return Val::Raw("…".to_string());
    }
    let n = o.len();
    let names = o.attr("names").map(Obj::strings).unwrap_or_default();
    let class = o.attr("class").map(|c| c.strings().join(", "));
    let dim = o.attr("dim").map(|d| (0..d.len()).map(|i| cell(d, i)).collect::<Vec<_>>().join(" × "));
    let scalar = |i: usize| -> Val {
        match &o.v {
            R::Str(_) => Val::Str(cell(o, i)),
            R::Lgl(v) => match v.get(i) {
                Some(&i32::MIN) | None => Val::Null,
                Some(x) => Val::Bool(*x != 0),
            },
            R::Int(v) if o.attr("levels").is_none() && !o.is("Date") => match v.get(i) {
                Some(&i32::MIN) | None => Val::Null,
                Some(x) => Val::Int(i128::from(*x)),
            },
            _ => {
                let s = cell(o, i);
                if s.is_empty() { Val::Null } else { Val::Raw(s) }
            }
        }
    };
    let inner = match &o.v {
        R::Null => Val::Null,
        R::Sym(s) => Val::Raw(format!("`{s}`")),
        R::Other(what) => Val::Raw(what.clone()),
        R::Raw(b) => Val::Bytes(b.clone()),
        R::Pair(pairs) => Val::Map(
            pairs
                .iter()
                .take(PEEK * 4)
                .enumerate()
                .map(|(i, (tag, v))| {
                    (Val::Str(tag.clone().unwrap_or_else(|| format!("[{}]", i + 1))), value(v, depth + 1))
                })
                .collect(),
        ),
        R::List(items) => {
            let shown = items.iter().take(PEEK * 4);
            if names.is_empty() {
                Val::List(shown.map(|v| value(v, depth + 1)).collect())
            } else {
                Val::Map(
                    shown
                        .enumerate()
                        .map(|(i, v)| {
                            let name = names
                                .get(i)
                                .filter(|n| !n.is_empty())
                                .cloned()
                                .unwrap_or_else(|| format!("[{}]", i + 1));
                            (Val::Str(name), value(v, depth + 1))
                        })
                        .collect(),
                )
            }
        }
        _ if n == 1 && names.is_empty() => scalar(0),
        _ => {
            let mut out: Vec<Val> = (0..n.min(PEEK)).map(scalar).collect();
            if n > PEEK {
                out.push(Val::Raw(format!("… {} more", n - PEEK)));
            }
            if names.is_empty() {
                Val::List(out)
            } else {
                Val::Map(
                    out.into_iter()
                        .enumerate()
                        .map(|(i, v)| (Val::Str(names.get(i).cloned().unwrap_or_default()), v))
                        .collect(),
                )
            }
        }
    };
    // A matrix reads by its rows (it is stored by its columns).
    let shape: Vec<usize> = match o.attr("dim").map(|d| &d.v) {
        Some(R::Int(d)) => d.iter().map(|x| usize::try_from(*x).unwrap_or(0)).collect(),
        _ => Vec::new(),
    };
    let atomic = matches!(o.v, R::Lgl(_) | R::Int(_) | R::Real(_) | R::Cplx(_) | R::Str(_) | R::Seq(..));
    let inner = match shape[..] {
        [rows, cols] if atomic && rows.checked_mul(cols) == Some(n) && n > 0 => {
            let labels = match o.attr("dimnames").map(|d| &d.v) {
                Some(R::List(l)) => l.first().map(Obj::strings).unwrap_or_default(),
                _ => Vec::new(),
            };
            let mut out: Vec<(Val, Val)> = (0..rows.min(PEEK))
                .map(|i| {
                    let mut row: Vec<Val> = (0..cols.min(PEEK)).map(|j| scalar(i + j * rows)).collect();
                    if cols > PEEK {
                        row.push(Val::Raw(format!("… {} more", cols - PEEK)));
                    }
                    (Val::Str(labels.get(i).cloned().unwrap_or_else(|| format!("[{},]", i + 1))), Val::List(row))
                })
                .collect();
            if rows > PEEK {
                out.push((Val::str("…"), Val::Raw(format!("{} more rows", rows - PEEK))));
            }
            Val::Map(out)
        }
        _ => inner,
    };
    // What else the object carries: its other attributes, an S4 object's slots.
    let extra: Vec<(Val, Val)> = o
        .attrs
        .iter()
        .filter(|a| !matches!(a.0.as_str(), "names" | "class" | "dim" | "levels" | "row.names"))
        .take(PEEK)
        .map(|(name, a)| (Val::Str(format!("@{name}")), value(a, depth + 1)))
        .collect();
    let inner = match (inner, extra.is_empty()) {
        (inner, true) => inner,
        (Val::Map(mut pairs), false) => {
            pairs.extend(extra);
            Val::Map(pairs)
        }
        (Val::Raw(what), false) => Val::tag(what, Val::Map(extra)),
        (inner, false) => Val::Map(std::iter::once((Val::str("values"), inner)).chain(extra).collect()),
    };
    let kind = match (&o.v, class, dim) {
        (_, Some(c), Some(d)) => Some(format!("{c} {d}")),
        (_, Some(c), None) => Some(c),
        (R::Lgl(_) | R::Int(_) | R::Real(_) | R::Cplx(_) | R::Str(_) | R::Seq(..), None, Some(d)) => {
            Some(format!("matrix {d}"))
        }
        (R::Lgl(_), ..) if n != 1 => Some(format!("logical {n}")),
        (R::Int(_) | R::Seq(..), ..) if n != 1 => Some(format!("integer {n}")),
        (R::Real(_), ..) if n != 1 => Some(format!("numeric {n}")),
        (R::Cplx(_), ..) if n != 1 => Some(format!("complex {n}")),
        (R::Str(_), ..) if n != 1 => Some(format!("character {n}")),
        _ => None,
    };
    match kind {
        Some(k) => Val::tag(k, inner),
        None => inner,
    }
}

/// A data frame as its rows.
fn frame(o: &Obj) -> Option<View> {
    let R::List(cols) = &o.v else { return None };
    if !o.is("data.frame") {
        return None;
    }
    let names = o.attr("names").map(Obj::strings).unwrap_or_default();
    let total = cols.iter().map(Obj::len).max().unwrap_or(0);
    let rows: Vec<Vec<String>> = (0..total.min(ROW_CAP)).map(|i| cols.iter().map(|c| cell(c, i)).collect()).collect();
    let kind = |c: &Obj| -> String {
        if c.attr("levels").is_some() {
            return "factor".to_string();
        }
        if let Some(class) = c.attr("class").and_then(|c| c.strings().into_iter().next()) {
            return class;
        }
        match &c.v {
            R::Lgl(_) => "logical",
            R::Int(_) | R::Seq(..) => "integer",
            R::Real(_) => "numeric",
            R::Cplx(_) => "complex",
            R::Str(_) => "character",
            R::List(_) => "list",
            _ => "?",
        }
        .to_string()
    };
    let columns: Vec<String> =
        (0..cols.len()).map(|i| names.get(i).cloned().unwrap_or_else(|| format!("V{}", i + 1))).collect();
    let schema: Vec<String> = columns.iter().zip(cols).take(64).map(|(n, c)| format!("{n}: {}", kind(c))).collect();
    Some(
        View::table(columns, rows, total)
            .summary(format!("data frame of {total} rows, {}", util::counted(cols.len(), "column", "columns")))
            .meta("schema", format!("{}{}", schema.join(", "), if cols.len() > 64 { ", …" } else { "" })),
    )
}

/// The file's bytes with its compression undone.
fn plain(input: &Input) -> Result<Vec<u8>, String> {
    let b = input.head;
    if !input.whole() {
        return Err("too large to open: an R file is read whole".to_string());
    }
    match b {
        [0x1f, 0x8b, ..] => crate::zip::gunzip(b),
        [b'B', b'Z', b'h', ..] => crate::archive::bunzip2(b),
        [0xfd, b'7', b'z', b'X', b'Z', 0, ..] => crate::archive::unxz(b),
        _ => Ok(b.to_vec()),
    }
}

/// The file as a table or a tree.
fn read(input: &Input) -> Result<View, String> {
    let raw = plain(input)?;
    let workspace = raw.starts_with(b"RD");
    let body = if workspace { raw.get(5..).unwrap_or(&[]) } else { &raw[..] };
    let src = match body {
        [b'X', b'\n', rest @ ..] => Src::Binary(Rd::new(rest), true),
        [b'B', b'\n', rest @ ..] => Src::Binary(Rd::new(rest), false),
        [b'A', b'\n', rest @ ..] => Src::Ascii(Rd::new(rest)),
        _ => return Err("no R serialization header".to_string()),
    };
    let form = match src {
        Src::Binary(_, true) => "XDR",
        Src::Binary(..) => "native binary",
        Src::Ascii(_) => "ASCII",
    };
    let mut r = Reader { src, refs: Vec::new(), budget: 40_000_000 };
    let version = r.int()?;
    let writer = r.int()?;
    r.int()?;
    if !(2..=3).contains(&version) {
        return Err(format!("serialization version {version}: not one this reads"));
    }
    if version == 3 {
        let n = usize::try_from(r.int()?).map_err(|_| cut())?;
        r.bytes(n)?;
    }
    let top = r.item(0)?;
    let by = format!("R {}.{}.{}", writer >> 16, writer >> 8 & 0xff, writer & 0xff);
    let packing = match input.head {
        [0x1f, 0x8b, ..] => "gzip",
        [b'B', b'Z', b'h', ..] => "bzip2",
        [0xfd, ..] => "xz",
        _ => "none",
    };
    let facts = |v: View| {
        v.meta("written by", by.clone())
            .meta("serialization", format!("version {version}, {form}"))
            .meta("compression", packing)
    };
    if !workspace {
        if let Some(view) = frame(&top) {
            return Ok(facts(view));
        }
        let v = value(&top, 0);
        let summary = match &v {
            Val::Tag(kind, _) => kind.clone(),
            Val::Map(_) | Val::List(_) => format!("a list of {}", top.len()),
            _ => "one value".to_string(),
        };
        // A lone scalar still shows as a row of the tree.
        let shown = if matches!(v, Val::Map(_) | Val::List(_) | Val::Tag(..)) { v } else { Val::map([("value", v)]) };
        return Ok(facts(View::of(&shown).summary(summary)));
    }
    let R::Pair(objects) = &top.v else { return Err("a workspace that holds no named objects".to_string()) };
    if let [(Some(name), only)] = &objects[..]
        && let Some(view) = frame(only)
    {
        return Ok(facts(view).meta("object", name.clone()));
    }
    let tree =
        Val::Map(objects.iter().map(|(name, o)| (Val::Str(name.clone().unwrap_or_default()), value(o, 0))).collect());
    Ok(facts(View::of(&tree).summary(util::counted(objects.len(), "object", "objects"))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Body;

    fn int(v: i32) -> Vec<u8> {
        v.to_be_bytes().to_vec()
    }

    fn chars(s: &str) -> Vec<u8> {
        [int(0x4_0009), int(s.len() as i32), s.as_bytes().to_vec()].concat()
    }

    fn strs(items: &[&str]) -> Vec<u8> {
        let mut out = [int(16), int(items.len() as i32)].concat();
        for s in items {
            out.extend(chars(s));
        }
        out
    }

    /// One attribute: a tagged cell (the symbol new, or a reference to
    /// the `back`-th one read).
    fn attr(name: &str, back: Option<i32>, value: Vec<u8>) -> Vec<u8> {
        let tag = match back {
            Some(i) => int(i << 8 | 0xff),
            None => [int(1), chars(name)].concat(),
        };
        [int(0x402), tag, value].concat()
    }

    /// A data frame of a factor, a number and text, as R writes it (XDR,
    /// version 2).
    fn frame_bytes() -> Vec<u8> {
        let mut b = b"X\n".to_vec();
        b.extend([int(2), int(0x0004_0403), int(0x0002_0300)].concat());
        b.extend([int(0x313), int(3)].concat());
        // A factor: codes, then levels and class.
        b.extend([int(0x30d), int(3), int(1), int(2), int(i32::MIN)].concat());
        b.extend(attr("levels", None, strs(&["a", "b"])));
        b.extend(attr("class", None, strs(&["factor"])));
        b.extend(int(0xfe));
        b.extend([int(14), int(3)].concat());
        for x in [1.5f64, 2.0, f64::from_bits(0x7ff0_0000_0000_07a2)] {
            b.extend(x.to_be_bytes());
        }
        b.extend(strs(&["x", "žo", "z"]));
        b.extend(attr("names", None, strs(&["kind", "n", "t"])));
        b.extend(attr("class", Some(2), strs(&["data.frame"])));
        b.extend(attr("row.names", None, [int(13), int(2), int(i32::MIN), int(-3)].concat()));
        b.extend(int(0xfe));
        b
    }

    #[test]
    fn a_data_frame_is_its_rows() {
        let b = frame_bytes();
        assert_eq!(crate::detect::detect_name(&b, "x.dat").format.id, "rds");
        let v = read(&Input::of("x.rds", &b)).unwrap();
        assert_eq!(v.summary, "data frame of 3 rows, 3 columns");
        assert!(
            v.meta.contains(&("schema".to_string(), "kind: factor, n: numeric, t: character".to_string())),
            "{:?}",
            v.meta
        );
        assert!(v.meta.contains(&("written by".to_string(), "R 4.4.3".to_string())), "{:?}", v.meta);
        let Body::Table { columns, rows, .. } = v.body else { panic!() };
        assert_eq!(columns, ["kind", "n", "t"]);
        assert_eq!(rows, [["a", "1.5", "x"], ["b", "2", "žo"], ["", "", "z"]]);
    }

    #[test]
    fn a_workspace_is_its_objects_and_gzip_is_seen_through() {
        // RDX2, then a pairlist of one tagged value: v = c(1L, 2L).
        let mut b = b"RDX2\nX\n".to_vec();
        b.extend([int(2), int(0x0004_0403), int(0x0002_0300)].concat());
        b.extend(attr("v", None, [int(13), int(2), int(1), int(2)].concat()));
        b.extend(int(0xfe));
        let v = read(&Input::of("x.rda", &b)).unwrap();
        assert_eq!(v.summary, "1 object");
        let Body::Tree { nodes } = v.body else { panic!() };
        assert_eq!((nodes[0].label.as_str(), nodes[0].value.as_str()), ("v", "integer 2"));
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut z, &b).unwrap();
        let packed = z.finish().unwrap();
        assert_eq!(crate::detect::detect_name(&packed, "x.bin").format.id, "rda");
        assert_eq!(read(&Input::of("x.rda", &packed)).unwrap().summary, "1 object");
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        let b = frame_bytes();
        for end in 0..b.len() {
            let _ = read(&Input::of("x.rds", &b[..end]));
        }
        for at in 2..b.len() {
            for v in [0xff, 0x7f, 0x00, 0x02] {
                let mut m = b.clone();
                m[at] = v;
                let _ = read(&Input::of("x.rds", &m));
            }
        }
    }
}
