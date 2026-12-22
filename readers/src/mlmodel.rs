//! Machine-learning model containers and the pickles they travel in:
//! GGUF's metadata and tensors, a safetensors header as its table of
//! tensors, and a Python pickle walked opcode by opcode.
//!
//! A pickle is a program: loading one imports modules and calls what
//! they hold. Nothing here does. The walk builds a description — what
//! would be built, by which callables — and says which imports a load
//! would make.

use crate::dkit::{self, Answer, DEPTH, Input, NODE_CAP, Rd, Val, View};
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["gguf", "safetensors", "pickle", "pytorch"];

type R<T> = Result<T, String>;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    match id {
        "gguf" => Some(gguf(input)),
        "safetensors" => Some(safetensors(input)),
        "pickle" => Some(pickle(input)),
        "pytorch" => Some(pytorch(input)),
        _ => None,
    }
}

/// By signature, when no core signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    // safetensors: its header's length, then the JSON it measures.
    if let Some(n) = Rd::new(head).le64()
        && (2..=100 << 20).contains(&n)
        && head.get(8) == Some(&b'{')
    {
        let json = &head[8..head.len().min(8 + 4096)];
        let find = |needle: &[u8]| json.windows(needle.len()).any(|w| w == needle);
        if find(b"\"dtype\"") || find(b"\"__metadata__\"") {
            return Some(("safetensors", "safetensors header"));
        }
    }
    // PyTorch before its ZIP archives: a pickled magic number first.
    if head.starts_with(TORCH_LEGACY) {
        return Some(("pytorch", "PyTorch's pickled magic number"));
    }
    // A pickle of protocol 2–5; a head shorter than the detector's
    // megabyte is the whole file, which then ends with its STOP.
    let whole = head.len() < 1 << 20;
    if let [0x80, proto @ 2..=5, next, ..] = head {
        let stops = !whole || head.last() == Some(&b'.');
        let framed = *proto >= 4 && *next == 0x95 && Rd::at(head, 3).le64().is_some_and(|n| n < 1 << 40);
        let opens = *proto < 4 && whole && b"}](cXKJMNG\x88\x89\x8a".contains(next);
        if stops && (framed || opens) {
            return Some(("pickle", "pickle protocol header"));
        }
    }
    None
}

/// A closer look at what the core named `id`.
pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// A ZIP the core could not name: PyTorch's archive holds a `data.pkl`
/// beside its tensors' bytes.
pub fn zip(names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    let pkl = names.iter().find(|n| n.ends_with("/data.pkl") || **n == "data.pkl")?;
    let root = pkl.trim_end_matches("data.pkl");
    names
        .iter()
        .any(|n| {
            n.strip_prefix(root).is_some_and(|rest| {
                rest.starts_with("data/") || rest == "version" || rest == ".format_version" || rest.starts_with("code/")
            })
        })
        .then_some(("pytorch", "a PyTorch archive: data.pkl and its tensors"))
}

/// A text with no core lead; `true` marks a weak one.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    // A pickle of protocol 0 is lines of text: a list or a dict put in the
    // memo, or an object rebuilt, and its STOP at the end of a whole file.
    let first = text.lines().next()?;
    let memo = ["(lp", "(dp"].iter().find_map(|p| first.strip_prefix(p));
    let opens = memo.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        || text.starts_with("ccopy_reg\n_reconstructor\n");
    let stops = text.len() >= 60 * 1024 || text.trim_end().ends_with('.');
    (opens && stops).then_some((("pickle", "pickle opcodes in text"), false))
}

/// A count as a person says it: `7.24 B`.
fn human(n: u128) -> String {
    let f = n as f64;
    match n {
        0..=9_999 => n.to_string(),
        10_000..=999_999 => format!("{:.1} K", f / 1e3),
        1_000_000..=999_999_999 => format!("{:.2} M", f / 1e6),
        1_000_000_000..=999_999_999_999 => format!("{:.2} B", f / 1e9),
        _ => format!("{:.2} T", f / 1e12),
    }
}

/// `dtype [d0, d1]`.
fn shaped(dtype: &str, dims: &[u64]) -> String {
    format!("{dtype} [{}]", dims.iter().map(u64::to_string).collect::<Vec<_>>().join(", "))
}

// ---- GGUF ----

/// The tensor types of GGML, by their number.
const GGML_TYPES: [&str; 31] = [
    "F32", "F16", "Q4_0", "Q4_1", "Q4_2", "Q4_3", "Q5_0", "Q5_1", "Q8_0", "Q8_1", "Q2_K", "Q3_K", "Q4_K", "Q5_K",
    "Q6_K", "Q8_K", "IQ2_XXS", "IQ2_XS", "IQ3_XXS", "IQ1_S", "IQ4_NL", "IQ3_S", "IQ2_S", "IQ4_XS", "I8", "I16", "I32",
    "I64", "F64", "IQ1_M", "BF16",
];

/// `general.file_type`: how most of a model's tensors are quantized.
fn file_type(n: i128) -> Option<&'static str> {
    Some(match n {
        0 => "all F32",
        1 => "mostly F16",
        2 => "mostly Q4_0",
        3 => "mostly Q4_1",
        7 => "mostly Q8_0",
        8 => "mostly Q5_0",
        9 => "mostly Q5_1",
        10 => "mostly Q2_K",
        11 => "mostly Q3_K (small)",
        12 => "mostly Q3_K (medium)",
        13 => "mostly Q3_K (large)",
        14 => "mostly Q4_K (small)",
        15 => "mostly Q4_K (medium)",
        16 => "mostly Q5_K (small)",
        17 => "mostly Q5_K (medium)",
        18 => "mostly Q6_K",
        _ => return None,
    })
}

/// A GGUF reader: version 1 counts in 32 bits, later ones in 64.
struct Gguf<'a> {
    r: Rd<'a>,
    v1: bool,
}

impl Gguf<'_> {
    fn count(&mut self) -> Option<u64> {
        if self.v1 { self.r.le32().map(u64::from) } else { self.r.le64() }
    }

    fn string(&mut self) -> Option<String> {
        let n = usize::try_from(self.count()?).ok()?;
        Some(String::from_utf8_lossy(self.r.take(n)?).into_owned())
    }

    /// A metadata value of type `ty`; an array keeps its first elements
    /// and walks past the rest.
    fn value(&mut self, ty: u32, depth: usize) -> Option<Val> {
        let r = &mut self.r;
        Some(match ty {
            0 => Val::Int(r.u8()?.into()),
            1 => Val::Int((r.u8()? as i8).into()),
            2 => Val::Int(r.le16()?.into()),
            3 => Val::Int((r.le16()? as i16).into()),
            4 => Val::Int(r.le32()?.into()),
            5 => Val::Int((r.le32()? as i32).into()),
            6 => Val::Float(r.lef32()?.into()),
            7 => Val::Bool(r.u8()? != 0),
            8 => Val::Str(self.string()?),
            9 => {
                let (of, n) = (r.le32()?, self.count()?);
                let fixed = match of {
                    0 | 1 | 7 => Some(1),
                    2 | 3 => Some(2),
                    4..=6 => Some(4),
                    10..=12 => Some(8),
                    _ => None,
                };
                if depth > 4 || n > self.r.left() as u64 {
                    return None;
                }
                let mut first = Vec::new();
                for i in 0..n {
                    // Past the first few, a fixed-size rest is skipped whole.
                    if i >= 8
                        && let Some(size) = fixed
                    {
                        self.r.skip(usize::try_from((n - i).checked_mul(size)?).ok()?)?;
                        break;
                    }
                    let v = self.value(of, depth + 1)?;
                    if i < 8 {
                        first.push(v);
                    }
                }
                if n > 8 {
                    first.push(Val::Raw(format!("… {n} in all")));
                }
                Val::List(first)
            }
            10 => Val::Int(r.le64()?.into()),
            11 => Val::Int((r.le64()? as i64).into()),
            12 => Val::Float(r.lef64()?),
            _ => return None,
        })
    }
}

fn gguf(input: &Input) -> R<View> {
    let b = input.head.strip_prefix(b"GGUF").ok_or("not GGUF: its header is missing")?;
    let mut g = Gguf { r: Rd::new(b), v1: false };
    let cut = || "its header is cut".to_string();
    let version = g.r.le32().ok_or_else(cut)?;
    if !(1..=3).contains(&version) {
        return Err(if (1..=3).contains(&version.swap_bytes()) {
            "a big-endian GGUF: this reader reads the little-endian form".into()
        } else {
            format!("GGUF version {version} is not one this reader knows")
        });
    }
    g.v1 = version == 1;
    let (tensor_count, kv_count) = (g.count().ok_or_else(cut)?, g.count().ok_or_else(cut)?);
    let mut meta: Vec<(Val, Val)> = Vec::new();
    let mut read_kv = 0u64;
    for _ in 0..kv_count {
        let Some((key, v)) =
            g.string().and_then(|k| Some((k, g.r.le32()?))).and_then(|(k, ty)| Some((k, g.value(ty, 0)?)))
        else {
            break;
        };
        read_kv += 1;
        if meta.len() < NODE_CAP {
            meta.push((Val::Str(key), v));
        }
    }
    let mut tensors: Vec<(Val, Val)> = Vec::new();
    let (mut read_tensors, mut params) = (0u64, 0u128);
    if read_kv == kv_count {
        for _ in 0..tensor_count {
            let info = (|| {
                let name = g.string()?;
                let rank = g.r.le32().filter(|n| *n <= 8)? as usize;
                let dims: Vec<u64> = (0..rank).map(|_| g.count()).collect::<Option<_>>()?;
                let (ty, _offset) = (g.r.le32()?, g.r.le64()?);
                Some((name, dims, ty))
            })();
            let Some((name, dims, ty)) = info else { break };
            read_tensors += 1;
            params = params.saturating_add(dims.iter().map(|d| u128::from(*d)).product::<u128>());
            if tensors.len() < NODE_CAP {
                let ty = GGML_TYPES.get(ty as usize).map_or(format!("type #{ty}"), |t| t.to_string());
                tensors.push((Val::Str(name), Val::Raw(shaped(&ty, &dims))));
            }
        }
    }
    let lookup = |key: &str| meta.iter().find(|(k, _)| k.as_str() == Some(key)).map(|(_, v)| v);
    let arch = lookup("general.architecture").and_then(Val::as_str).unwrap_or("").to_string();
    let mut view_meta = vec![("GGUF version".to_string(), version.to_string())];
    for (label, key) in [("architecture", "general.architecture"), ("name", "general.name")] {
        if let Some(v) = lookup(key).and_then(Val::as_str) {
            view_meta.push((label.into(), v.into()));
        }
    }
    if let Some(Val::Int(n)) = lookup("general.file_type") {
        view_meta.push(("quantization".into(), file_type(*n).map_or(format!("file type #{n}"), str::to_string)));
    }
    for (label, key) in
        [("context length", "context_length"), ("embedding length", "embedding_length"), ("layers", "block_count")]
    {
        if let Some(Val::Int(n)) = lookup(&format!("{arch}.{key}")) {
            view_meta.push((label.into(), n.to_string()));
        }
    }
    view_meta.push(("metadata keys".into(), kv_count.to_string()));
    view_meta.push(("tensors".into(), tensor_count.to_string()));
    let whole_list = read_tensors == tensor_count && read_kv == kv_count;
    view_meta.push((
        "parameters".into(),
        format!("{}{params} ({})", if whole_list { "" } else { "at least " }, human(params)),
    ));
    let summary = format!(
        "{}{} · {} parameters",
        if arch.is_empty() { String::new() } else { format!("{arch} · ") },
        util::counted(tensor_count as usize, "tensor", "tensors"),
        human(params)
    );
    let tree = Val::Map(vec![(Val::str("metadata"), Val::Map(meta)), (Val::str("tensors"), Val::Map(tensors))]);
    let mut view = View::of(&tree).summary(summary);
    view.meta = view_meta;
    if !whole_list {
        view = view.note(format!(
            "the header runs past the bytes read: {read_kv} of {kv_count} metadata keys and {read_tensors} of {tensor_count} tensors are listed"
        ));
    }
    if let Some(cut) = input.cut_note() {
        view = view.note(cut);
    }
    Ok(view)
}

// ---- safetensors ----

fn safetensors(input: &Input) -> R<View> {
    let n = Rd::new(input.head).le64().ok_or("not safetensors: it is shorter than its header's length")?;
    let len =
        usize::try_from(n).ok().filter(|n| *n <= 100 << 20).ok_or("not safetensors: its header length is no length")?;
    let json = input.head.get(8..8 + len).ok_or_else(|| {
        if 8 + len as u64 <= input.size {
            format!("its header is {}: more than the bytes read", util::size(n))
        } else {
            "not safetensors: its header runs past the file".to_string()
        }
    })?;
    let header: serde_json::Value =
        serde_json::from_slice(json).map_err(|e| format!("not safetensors: its header is no JSON: {e}"))?;
    let map = header.as_object().ok_or("not safetensors: its header is no object")?;
    let data = input.size.saturating_sub(8 + n);
    let mut view_meta: Vec<(String, String)> = Vec::new();
    let mut rows = Vec::new();
    let (mut params, mut bad, mut tensors) = (0u128, 0usize, 0usize);
    let mut by_dtype: Vec<(String, usize)> = Vec::new();
    for (name, t) in map {
        if name == "__metadata__" {
            for (k, v) in t.as_object().into_iter().flatten().take(40) {
                view_meta.push((k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string)));
            }
            continue;
        }
        let dtype = t.get("dtype").and_then(|d| d.as_str()).unwrap_or("?").to_string();
        let dims: Vec<u64> =
            t.get("shape").and_then(|s| s.as_array()).into_iter().flatten().filter_map(|d| d.as_u64()).collect();
        let count: u128 = dims.iter().map(|d| u128::from(*d)).product();
        let offsets: Vec<u64> =
            t.get("data_offsets").and_then(|s| s.as_array()).into_iter().flatten().filter_map(|d| d.as_u64()).collect();
        let bytes = match offsets[..] {
            [a, b] if a <= b && b <= data => util::size(b - a),
            [a, b] if a <= b => {
                bad += 1;
                format!("{} (past the file's end)", util::size(b - a))
            }
            _ => {
                bad += 1;
                "?".into()
            }
        };
        tensors += 1;
        params = params.saturating_add(count);
        match by_dtype.iter_mut().find(|(d, _)| *d == dtype) {
            Some((_, n)) => *n += 1,
            None => by_dtype.push((dtype.clone(), 1)),
        }
        if rows.len() < dkit::ROW_CAP {
            let shape = format!("[{}]", dims.iter().map(u64::to_string).collect::<Vec<_>>().join(", "));
            rows.push(vec![name.clone(), dtype, shape, count.to_string(), bytes]);
        }
    }
    if tensors == 0 && view_meta.is_empty() {
        return Err("not safetensors: its header names no tensor".into());
    }
    let columns = ["tensor", "dtype", "shape", "parameters", "bytes"].map(String::from).to_vec();
    let mut view = View::table(columns, rows, tensors)
        .summary(format!("{} · {} parameters", util::counted(tensors, "tensor", "tensors"), human(params)))
        .meta("tensors", tensors.to_string())
        .meta("parameters", format!("{params} ({})", human(params)))
        .meta("dtypes", by_dtype.iter().map(|(d, n)| format!("{d} × {n}")).collect::<Vec<_>>().join(", "))
        .meta("header", util::size(n));
    view.meta.extend(view_meta);
    if bad > 0 {
        view = view.note(format!(
            "{} {} outside the file's data: the file is cut or its header lies",
            util::counted(bad, "tensor", "tensors"),
            if bad == 1 { "lies" } else { "lie" }
        ));
    }
    Ok(view)
}

// ---- pickle ----

/// The most opcodes one walk follows.
const OPS: usize = 4_000_000;

/// The most values the stack and the memo may hold.
const HELD: usize = 1_000_000;

/// Callables whose presence means a load runs code of the file's
/// choosing: `(module, name)`; an empty name is the whole module.
const DANGER: &[(&str, &str)] = &[
    ("os", "system"),
    ("os", "popen"),
    ("os", "execv"),
    ("os", "execve"),
    ("os", "execl"),
    ("os", "spawnv"),
    ("os", "remove"),
    ("os", "unlink"),
    ("posix", ""),
    ("nt", ""),
    ("subprocess", ""),
    ("builtins", "eval"),
    ("builtins", "exec"),
    ("builtins", "compile"),
    ("builtins", "__import__"),
    ("builtins", "getattr"),
    ("builtins", "open"),
    ("builtins", "breakpoint"),
    ("__builtin__", "eval"),
    ("__builtin__", "execfile"),
    ("__builtin__", "compile"),
    ("__builtin__", "__import__"),
    ("__builtin__", "getattr"),
    ("__builtin__", "open"),
    ("runpy", ""),
    ("pty", ""),
    ("socket", ""),
    ("shutil", ""),
    ("webbrowser", ""),
    ("importlib", ""),
    ("pickle", "loads"),
    ("pickle", "load"),
    ("_pickle", "loads"),
    ("marshal", "loads"),
    ("types", "CodeType"),
    ("types", "FunctionType"),
    ("ctypes", ""),
    ("pip", ""),
    ("sys", ""),
    ("code", ""),
    ("timeit", ""),
    ("torch.hub", ""),
];

fn dangerous(global: &str) -> bool {
    DANGER.iter().any(|(module, name)| {
        global.strip_prefix(module).is_some_and(|rest| {
            if name.is_empty() { rest.starts_with('.') } else { rest.strip_prefix('.') == Some(name) }
        })
    })
}

/// The stack machine of the pickle protocols 0–5, building a
/// description instead of objects.
struct Machine<'a> {
    r: Rd<'a>,
    stack: Vec<Val>,
    /// How deep each stack value nests: nothing deeper than [`DEPTH`]
    /// is ever built, so nothing deep is ever walked or dropped.
    deep: Vec<usize>,
    /// The deepest value the current opcode took off the stack.
    took: usize,
    marks: Vec<usize>,
    memo: std::collections::HashMap<u64, Val>,
    imports: Vec<String>,
    proto: u8,
    ops: usize,
}

/// A global's name, as the walk keeps it on its stack.
fn global(v: &Val) -> String {
    match v {
        Val::Raw(name) => name.clone(),
        Val::Tag(name, _) => name.clone(),
        other => other.shown(),
    }
}

impl<'a> Machine<'a> {
    fn pop(&mut self) -> R<Val> {
        // A value below the last mark is not this opcode's to take.
        if self.marks.last().is_some_and(|m| self.stack.len() <= *m) {
            return Err("an opcode takes more than the stack holds".into());
        }
        self.took = self.took.max(self.deep.pop().unwrap_or(0));
        self.stack.pop().ok_or_else(|| "an opcode takes more than the stack holds".to_string())
    }

    /// The stack's top took in what this opcode popped: it nests one
    /// deeper than the deepest of it.
    fn grew(&mut self) -> R<()> {
        let top = self.deep.last_mut().ok_or("an opcode fills a value that is not there")?;
        *top = (*top).max(self.took + 1);
        if *top > DEPTH { Err(format!("nested deeper than {DEPTH}")) } else { Ok(()) }
    }

    /// The values above the last mark.
    fn pop_mark(&mut self) -> R<Vec<Val>> {
        let at = self.marks.pop().ok_or("an opcode needs a mark that is not there")?;
        if at > self.stack.len() {
            return Err("a mark above the stack".into());
        }
        let depths = self.deep.split_off(at.min(self.deep.len()));
        self.took = depths.into_iter().fold(self.took, usize::max);
        Ok(self.stack.split_off(at))
    }

    fn line(&mut self) -> R<String> {
        let line = self.r.until(b'\n').ok_or("a text opcode's line does not end")?;
        Ok(String::from_utf8_lossy(line).trim_end_matches('\r').to_string())
    }

    fn sized(&mut self, n: u64) -> R<&'a [u8]> {
        usize::try_from(n)
            .ok()
            .and_then(|n| self.r.take(n))
            .ok_or_else(|| format!("a length of {n} runs past the data"))
    }

    fn note_import(&mut self, name: &str) {
        if !self.imports.iter().any(|i| i == name) && self.imports.len() < 10_000 {
            self.imports.push(name.to_string());
        }
    }

    /// A memo entry as it comes back: a scalar or a name itself, a
    /// collection as a reference to it.
    fn recall(&self, key: u64) -> R<Val> {
        self.memo.get(&key).cloned().ok_or_else(|| format!("memo entry {key} is read before it is written"))
    }

    /// What is remembered of the stack's top: a scalar or a name whole;
    /// of a collection only a reference — its content is on the stack
    /// once, so a structure that holds itself is never copied round.
    fn remember(&mut self, key: u64) -> R<()> {
        let top = self.stack.last().ok_or("a memo opcode on an empty stack")?;
        let kept = Self::echo(top, &format!("→ memo {key}"));
        if self.memo.len() < HELD {
            self.memo.insert(key, kept);
        }
        Ok(())
    }

    /// A scalar again, or a collection as `what` and its kind.
    fn echo(v: &Val, what: &str) -> Val {
        match v {
            Val::List(_) | Val::Map(_) => Val::Raw(format!("{what} ({})", v.shown())),
            Val::Tag(name, inner) if matches!(**inner, Val::List(_) | Val::Map(_)) => {
                Val::Raw(format!("{what} ({name})"))
            }
            other => other.clone(),
        }
    }

    /// A big integer: little-endian two's complement.
    fn long(b: &[u8]) -> Val {
        if b.len() <= 16 {
            let mut v = b.iter().rev().fold(0i128, |v, c| v << 8 | i128::from(*c));
            if b.len() < 16 && b.last().is_some_and(|c| c & 0x80 != 0) {
                v -= 1i128 << (8 * b.len());
            }
            return Val::Int(v);
        }
        let hex: String = b.iter().rev().take(24).map(|c| format!("{c:02x}")).collect();
        Val::Raw(format!("0x{hex}… ({} bytes, two's complement)", b.len()))
    }

    fn bytes(b: &[u8]) -> Val {
        if b.len() <= 64 { Val::Bytes(b.to_vec()) } else { Val::Raw(dkit::blob(b)) }
    }

    /// `callable(args)` as a description; a few well-known shapes are
    /// said in a line.
    fn call(callable: &Val, args: Val) -> Val {
        let name = global(callable);
        let empty = matches!(&args, Val::List(a) if a.is_empty());
        match (name.as_str(), &args) {
            ("builtins.set" | "__builtin__.set", Val::List(a)) if a.len() == 1 => Val::tag("set", a[0].clone()),
            ("builtins.frozenset" | "__builtin__.frozenset", Val::List(a)) if a.len() == 1 => {
                Val::tag("frozenset", a[0].clone())
            }
            _ if empty => Val::Tag(name, Box::new(Val::Null)),
            _ => Val::Tag(name, Box::new(args)),
        }
    }

    /// An object given its state (`BUILD`): a NumPy array says its dtype
    /// and shape; anything else keeps its arguments and its state.
    fn build(obj: Val, state: Val) -> Val {
        let Val::Tag(name, inner) = obj else {
            return Val::Tag(
                "object".into(),
                Box::new(Val::Map(vec![(Val::str("built from"), obj), (Val::str("state"), state)])),
            );
        };
        if name.ends_with("multiarray._reconstruct")
            && let Val::List(s) = &state
            && let [_, Val::List(shape), dtype, ..] = &s[..]
        {
            let dims: Vec<String> = shape.iter().map(Val::shown).collect();
            // `numpy.dtype('f4', …)`: its first argument is the type.
            fn first(v: &Val) -> String {
                match v {
                    Val::Tag(_, inner) => first(inner),
                    Val::Map(_) => v.get("(arguments)").map(first).unwrap_or_default(),
                    Val::List(a) => a.first().map(Val::shown).unwrap_or_default(),
                    other => other.shown(),
                }
            }
            let descr = first(dtype);
            return Val::Raw(format!("ndarray {descr} [{}]", dims.join(", ")));
        }
        match *inner {
            Val::Null => Val::Tag(name, Box::new(state)),
            args => {
                Val::Tag(name, Box::new(Val::Map(vec![(Val::str("(arguments)"), args), (Val::str("(state)"), state)])))
            }
        }
    }

    /// The pairs of the dictionary at the stack's top, through its tag.
    fn pairs(target: &mut Val) -> &mut Vec<(Val, Val)> {
        if let Val::Tag(_, inner) = target {
            return Self::pairs(inner);
        }
        if !matches!(target, Val::Map(_)) {
            let was = std::mem::replace(target, Val::Null);
            *target = Val::Map(match was {
                Val::Null => Vec::new(),
                Val::List(l) if l.is_empty() => Vec::new(),
                other => vec![(Val::str("(arguments)"), other)],
            });
        }
        let Val::Map(pairs) = target else { unreachable!("made a map above") };
        pairs
    }

    /// The items of the list at the stack's top, through its tag.
    fn items(target: &mut Val) -> &mut Vec<Val> {
        if let Val::Tag(_, inner) = target {
            return Self::items(inner);
        }
        if !matches!(target, Val::List(_)) {
            let was = std::mem::replace(target, Val::Null);
            *target = Val::List(if matches!(was, Val::Null) { Vec::new() } else { vec![was] });
        }
        let Val::List(items) = target else { unreachable!("made a list above") };
        items
    }

    fn push(&mut self, v: Val) -> R<()> {
        if self.stack.len() >= HELD {
            return Err(format!("more than {HELD} values on the stack"));
        }
        let depth = if matches!(v, Val::List(_) | Val::Map(_) | Val::Tag(..)) { self.took + 1 } else { 0 };
        if depth > DEPTH {
            return Err(format!("nested deeper than {DEPTH}"));
        }
        self.stack.push(v);
        self.deep.push(depth);
        Ok(())
    }

    /// One pickle, to its STOP: the value it would build.
    fn run(&mut self) -> R<Val> {
        loop {
            self.ops += 1;
            self.took = 0;
            if self.ops > OPS {
                return Err(format!("more than {OPS} opcodes"));
            }
            let at = self.r.i;
            let op = self.r.u8().ok_or("the data ends before the pickle's STOP")?;
            let cut = || format!("opcode {op:#04x} at byte {at} is cut");
            let v = match op {
                b'(' => {
                    self.marks.push(self.stack.len());
                    continue;
                }
                b'.' => return self.pop(),
                b'0' => {
                    self.pop()?;
                    continue;
                }
                b'1' => {
                    self.pop_mark()?;
                    continue;
                }
                b'2' => Self::echo(self.stack.last().ok_or_else(cut)?, "the same again"),
                b'F' => {
                    let l = self.line()?;
                    l.parse().map(Val::Float).unwrap_or(Val::Raw(l))
                }
                b'I' => match self.line()?.as_str() {
                    "01" => Val::Bool(true),
                    "00" => Val::Bool(false),
                    l => l.parse().map(Val::Int).unwrap_or(Val::Raw(l.to_string())),
                },
                b'J' => Val::Int((self.r.le32().ok_or_else(cut)? as i32).into()),
                b'K' => Val::Int(self.r.u8().ok_or_else(cut)?.into()),
                b'M' => Val::Int(self.r.le16().ok_or_else(cut)?.into()),
                b'L' => {
                    let l = self.line()?;
                    let digits = l.trim_end_matches('L');
                    digits.parse().map(Val::Int).unwrap_or(Val::Raw(digits.to_string()))
                }
                0x8a => {
                    let n = self.r.u8().ok_or_else(cut)?;
                    Self::long(self.sized(n.into())?)
                }
                0x8b => {
                    let n = self.r.le32().ok_or_else(cut)?;
                    Self::long(self.sized(n.into())?)
                }
                b'G' => Val::Float(self.r.bef64().ok_or_else(cut)?),
                b'N' => Val::Null,
                0x88 => Val::Bool(true),
                0x89 => Val::Bool(false),
                b'S' => {
                    let l = self.line()?;
                    Val::Str(l.trim_matches(['\'', '"']).to_string())
                }
                b'V' => Val::Str(self.line()?),
                b'T' | b'X' | b'B' => {
                    let n = self.r.le32().ok_or_else(cut)?;
                    let b = self.sized(n.into())?;
                    if op == b'B' { Self::bytes(b) } else { Val::Str(String::from_utf8_lossy(b).into_owned()) }
                }
                b'U' | 0x8c | b'C' => {
                    let n = self.r.u8().ok_or_else(cut)?;
                    let b = self.sized(n.into())?;
                    if op == b'C' { Self::bytes(b) } else { Val::Str(String::from_utf8_lossy(b).into_owned()) }
                }
                0x8d | 0x8e | 0x96 => {
                    let n = self.r.le64().ok_or_else(cut)?;
                    let b = self.sized(n)?;
                    match op {
                        0x8d => Val::Str(String::from_utf8_lossy(b).into_owned()),
                        0x8e => Self::bytes(b),
                        _ => Val::tag("bytearray", Self::bytes(b)),
                    }
                }
                b']' | b')' => Val::List(Vec::new()),
                b'}' => Val::Map(Vec::new()),
                0x8f => Val::tag("set", Val::List(Vec::new())),
                b'l' | b't' => Val::List(self.pop_mark()?),
                0x91 => Val::tag("frozenset", Val::List(self.pop_mark()?)),
                0x85..=0x87 => {
                    let mut items = (0..op - 0x84).map(|_| self.pop()).collect::<R<Vec<Val>>>()?;
                    items.reverse();
                    Val::List(items)
                }
                b'd' => {
                    let mut flat = self.pop_mark()?.into_iter();
                    let mut pairs = Vec::new();
                    while let (Some(k), Some(v)) = (flat.next(), flat.next()) {
                        pairs.push((k, v));
                    }
                    Val::Map(pairs)
                }
                b'a' => {
                    let item = self.pop()?;
                    Self::items(self.stack.last_mut().ok_or_else(cut)?).push(item);
                    self.grew()?;
                    continue;
                }
                b'e' | 0x90 => {
                    let items = self.pop_mark()?;
                    Self::items(self.stack.last_mut().ok_or_else(cut)?).extend(items);
                    self.grew()?;
                    continue;
                }
                b's' => {
                    let (v, k) = (self.pop()?, self.pop()?);
                    Self::pairs(self.stack.last_mut().ok_or_else(cut)?).push((k, v));
                    self.grew()?;
                    continue;
                }
                b'u' => {
                    let mut flat = self.pop_mark()?.into_iter();
                    let pairs = Self::pairs(self.stack.last_mut().ok_or_else(cut)?);
                    while let (Some(k), Some(v)) = (flat.next(), flat.next()) {
                        pairs.push((k, v));
                    }
                    self.grew()?;
                    continue;
                }
                b'g' => {
                    let key = self.line()?.trim().parse().map_err(|_| cut())?;
                    self.recall(key)?
                }
                b'h' => {
                    let key = self.r.u8().ok_or_else(cut)?;
                    self.recall(key.into())?
                }
                b'j' => {
                    let key = self.r.le32().ok_or_else(cut)?;
                    self.recall(key.into())?
                }
                b'p' => {
                    let key = self.line()?.trim().parse().map_err(|_| cut())?;
                    self.remember(key)?;
                    continue;
                }
                b'q' => {
                    let key = self.r.u8().ok_or_else(cut)?;
                    self.remember(key.into())?;
                    continue;
                }
                b'r' => {
                    let key = self.r.le32().ok_or_else(cut)?;
                    self.remember(key.into())?;
                    continue;
                }
                0x94 => {
                    self.remember(self.memo.len() as u64)?;
                    continue;
                }
                b'c' => {
                    let name = format!("{}.{}", self.line()?, self.line()?);
                    self.note_import(&name);
                    Val::Raw(name)
                }
                0x93 => {
                    let (name, module) = (self.pop()?, self.pop()?);
                    let name = format!("{}.{}", module.shown(), name.shown());
                    self.note_import(&name);
                    Val::Raw(name)
                }
                b'i' => {
                    let name = format!("{}.{}", self.line()?, self.line()?);
                    self.note_import(&name);
                    Self::call(&Val::Raw(name), Val::List(self.pop_mark()?))
                }
                b'o' => {
                    let mut args = self.pop_mark()?;
                    if args.is_empty() {
                        return Err(cut());
                    }
                    let class = args.remove(0);
                    Self::call(&class, Val::List(args))
                }
                b'R' | 0x81 => {
                    let (args, callable) = (self.pop()?, self.pop()?);
                    Self::call(&callable, args)
                }
                0x92 => {
                    let (kwargs, args, class) = (self.pop()?, self.pop()?, self.pop()?);
                    Self::call(
                        &class,
                        Val::Map(vec![(Val::str("(arguments)"), args), (Val::str("(keywords)"), kwargs)]),
                    )
                }
                b'b' => {
                    let (state, obj) = (self.pop()?, self.pop()?);
                    Self::build(obj, state)
                }
                b'P' => Val::tag("persistent id", Val::Str(self.line()?)),
                b'Q' => Val::tag("persistent id", self.pop()?),
                0x82 => Val::tag("extension", Val::Int(self.r.u8().ok_or_else(cut)?.into())),
                0x83 => Val::tag("extension", Val::Int(self.r.le16().ok_or_else(cut)?.into())),
                0x84 => Val::tag("extension", Val::Int(self.r.le32().ok_or_else(cut)?.into())),
                0x97 => Val::Raw("an out-of-band buffer (not in this file)".into()),
                0x98 => continue,
                0x80 => {
                    self.proto = self.proto.max(self.r.u8().ok_or_else(cut)?);
                    continue;
                }
                0x95 => {
                    self.r.le64().ok_or_else(cut)?;
                    continue;
                }
                _ => return Err(format!("byte {op:#04x} at {at} is no pickle opcode")),
            };
            self.push(v)?;
        }
    }
}

/// The pickled magic number a PyTorch file opened with before 1.6.
const TORCH_LEGACY: &[u8] = b"\x80\x02\x8a\x0a\x6c\xfc\x9c\x46\xf9\x20\x6a\xa8\x50\x19\x2e";

/// A walked pickle stream: its values, what loading it would import,
/// and why the walk stopped early when it did.
struct Walked {
    values: Vec<Val>,
    imports: Vec<String>,
    broke: Option<String>,
}

/// At most `most` pickles of `b`, back to back, walked and never run.
fn walk(b: &[u8], most: usize) -> Walked {
    let mut m = Machine {
        r: Rd::new(b),
        stack: Vec::new(),
        deep: Vec::new(),
        took: 0,
        marks: Vec::new(),
        memo: std::collections::HashMap::new(),
        imports: Vec::new(),
        proto: 0,
        ops: 0,
    };
    let mut values = Vec::new();
    let mut broke = None;
    while !m.r.eof() && values.len() < most {
        m.stack.clear();
        m.deep.clear();
        m.marks.clear();
        m.memo.clear();
        match m.run() {
            Ok(v) => values.push(v),
            Err(why) => {
                broke = Some(why);
                break;
            }
        }
    }
    Walked { values, imports: m.imports, broke }
}

/// A storage class's element type: `torch.FloatStorage` holds float32.
fn storage_type(name: &str) -> String {
    let short = name.rsplit('.').next().unwrap_or(name).trim_end_matches("Storage");
    match short {
        "Float" => "float32".to_string(),
        "Double" => "float64".to_string(),
        "Half" => "float16".to_string(),
        "BFloat16" => "bfloat16".to_string(),
        "Long" => "int64".to_string(),
        "Int" => "int32".to_string(),
        "Short" => "int16".to_string(),
        "Char" => "int8".to_string(),
        "Byte" => "uint8".to_string(),
        "Bool" => "bool".to_string(),
        "ComplexFloat" => "complex64".to_string(),
        "ComplexDouble" => "complex128".to_string(),
        other => other.to_ascii_lowercase(),
    }
}

/// The tensors of a walked PyTorch pickle, each a row: its path, type,
/// shape, element count and device.
fn tensors(v: &Val, path: &mut Vec<String>, rows: &mut Vec<Vec<String>>, total: &mut u128, depth: usize) {
    if depth > DEPTH || rows.len() > 4 * dkit::NODE_CAP {
        return;
    }
    match v {
        Val::Tag(name, inner)
            if name.ends_with("_rebuild_tensor_v2")
                || name.ends_with("_rebuild_tensor")
                || name.ends_with("_rebuild_qtensor") =>
        {
            let Val::List(args) = &**inner else { return };
            let (Some(storage), Some(Val::List(size))) = (args.first(), args.get(2)) else { return };
            // The storage is a persistent id: its kind, class, key, device and length.
            let parts: Vec<&Val> = match storage {
                Val::Tag(_, id) => match &**id {
                    Val::List(parts) => parts.iter().collect(),
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            };
            let dtype = parts.get(1).map(|t| storage_type(&global(t))).unwrap_or_else(|| "?".to_string());
            let device = parts.get(3).map(|d| d.shown()).unwrap_or_default();
            let dims: Vec<u128> =
                size.iter().map(|d| if let Val::Int(n) = d { u128::try_from(*n).unwrap_or(0) } else { 0 }).collect();
            let count = dims.iter().fold(1u128, |a, d| a.saturating_mul(*d));
            *total = total.saturating_add(count);
            let shape = if dims.is_empty() {
                "scalar".to_string()
            } else {
                dims.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(" × ")
            };
            rows.push(vec![path.join("."), dtype, shape, count.to_string(), device]);
        }
        // A parameter wraps its tensor: the wrapper adds nothing to the name.
        Val::Tag(name, inner) if name.contains("_rebuild_parameter") => {
            if let Val::List(args) = &**inner
                && let Some(first) = args.first()
            {
                tensors(first, path, rows, total, depth + 1);
            }
        }
        // A constructor's single argument is the thing itself.
        Val::Tag(_, inner) => match &**inner {
            Val::List(args) if args.len() == 1 => tensors(&args[0], path, rows, total, depth + 1),
            inner => tensors(inner, path, rows, total, depth + 1),
        },
        Val::Map(pairs) => {
            for (k, v) in pairs {
                let key = k.shown();
                // The walk's own wrappers are not part of a tensor's name.
                let named = !matches!(
                    key.as_str(),
                    "(arguments)" | "(state)" | "state" | "built from" | "_parameters" | "_buffers" | "_modules"
                );
                if named {
                    path.push(key);
                }
                let v = match v {
                    Val::List(args) if !named && args.len() == 1 => &args[0],
                    v => v,
                };
                tensors(v, path, rows, total, depth + 1);
                if named {
                    path.pop();
                }
            }
        }
        // An ordered dict built from its pairs: each is a name and a value.
        Val::List(items)
            if !items.is_empty()
                && items
                    .iter()
                    .all(|i| matches!(i, Val::List(kv) if kv.len() == 2 && matches!(kv[0], Val::Str(_)))) =>
        {
            for item in items {
                if let Val::List(kv) = item {
                    path.push(kv[0].shown());
                    tensors(&kv[1], path, rows, total, depth + 1);
                    path.pop();
                }
            }
        }
        Val::List(items) => {
            for (i, v) in items.iter().enumerate() {
                path.push(i.to_string());
                tensors(v, path, rows, total, depth + 1);
                path.pop();
            }
        }
        _ => {}
    }
}

/// Where a ZIP member whose name ends with `suffix` keeps its bytes:
/// the data's offset, its packed size and method, and whether the
/// archive also holds TorchScript code. Read from the central directory,
/// which a large file still has in its tail.
fn member(input: &Input, suffix: &str) -> Option<(u64, u64, usize, bool)> {
    let tail = input.tail;
    let base = input.size - tail.len() as u64;
    let eocd = tail.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let le = |b: &[u8], at: usize, n: usize| Rd::at(b, at).uint(n, false);
    let (mut size, mut at) = (le(tail, eocd + 12, 4)?, le(tail, eocd + 16, 4)?);
    if at == 0xffff_ffff || size == 0xffff_ffff {
        // ZIP64: a locator before the record says where the real one is.
        let loc = eocd.checked_sub(20).filter(|l| tail[*l..].starts_with(b"PK\x06\x07"))?;
        let rec = input.at(le(tail, loc + 8, 8)?, 56).filter(|r| r.starts_with(b"PK\x06\x06"))?;
        (size, at) = (le(rec, 40, 8)?, le(rec, 48, 8)?);
    }
    let dir = input.at(at, usize::try_from(size).ok()?)?;
    let _ = base;
    let (mut i, mut found, mut script) = (0usize, None, false);
    while let Some(h) = dir.get(i..i + 46).filter(|h| h.starts_with(b"PK\x01\x02")) {
        let (method, mut packed, name_len, extra_len, comment) = (
            le(h, 10, 2)? as usize,
            le(h, 20, 4)?,
            le(h, 28, 2)? as usize,
            le(h, 30, 2)? as usize,
            le(h, 32, 2)? as usize,
        );
        let (plain, mut local) = (le(h, 24, 4)?, le(h, 42, 4)?);
        let name = dkit::text(dir.get(i + 46..i + 46 + name_len)?);
        // ZIP64 keeps what does not fit in an extra field, in this order.
        let mut extra = Rd::new(dir.get(i + 46 + name_len..i + 46 + name_len + extra_len)?);
        while let (Some(id), Some(n)) = (extra.le16(), extra.le16()) {
            let Some(body) = extra.take(usize::from(n)) else { break };
            if id == 1 {
                let mut r = Rd::new(body);
                if plain == 0xffff_ffff {
                    r.le64();
                }
                if packed == 0xffff_ffff {
                    packed = r.le64()?;
                }
                if local == 0xffff_ffff {
                    local = r.le64()?;
                }
            }
        }
        script |= name.contains("/code/") || name.ends_with("constants.pkl");
        if found.is_none() && (name == suffix || name.ends_with(&format!("/{suffix}"))) {
            found = Some((local, packed, method));
        }
        i += 46 + name_len + extra_len + comment;
    }
    let (local, packed, method) = found?;
    let h = input.at(local, 30).filter(|h| h.starts_with(b"PK\x03\x04"))?;
    let data = local + 30 + le(h, 26, 2)? + le(h, 28, 2)?;
    Some((data, packed, method, script))
}

/// A PyTorch file as its tensors: the pickle that describes them is
/// walked, never loaded.
fn pytorch(input: &Input) -> R<View> {
    let b = input.head;
    let (walked, layout) = if b.starts_with(TORCH_LEGACY) {
        // Magic number, protocol version, system facts, then the object.
        let mut w = walk(b, 4);
        if w.values.len() == 4 {
            w.values.drain(..3);
        }
        (w, "legacy (before PyTorch 1.6)")
    } else {
        let (data, packed, method, script) =
            member(input, "data.pkl").ok_or("no data.pkl in the archive: not a PyTorch file")?;
        // The pickle ends itself: what is in hand of it is enough to try.
        let have = usize::try_from(packed).ok().and_then(|n| input.at(data, n));
        let bytes = match have {
            Some(b) => b,
            None => usize::try_from(input.head.len() as u64 - data.min(input.head.len() as u64))
                .ok()
                .and_then(|n| input.at(data, n))
                .ok_or("data.pkl lies past what is read of the file")?,
        };
        let w = match method {
            0 => walk(bytes, 1),
            8 => walk(&crate::zip::inflate(bytes)?, 1),
            other => return Err(format!("data.pkl is packed by method {other}")),
        };
        (w, if script { "TorchScript archive" } else { "archive" })
    };
    let Some(top) = walked.values.first() else {
        return Err(format!(
            "the pickle that describes the tensors cannot be walked: {}",
            walked.broke.unwrap_or_default()
        ));
    };
    let (mut rows, mut total) = (Vec::new(), 0u128);
    tensors(top, &mut Vec::new(), &mut rows, &mut total, 0);
    let count = rows.len();
    let mut view = if rows.is_empty() {
        View::of(top).summary("no tensors: the object it holds is shown")
    } else {
        let names = ["tensor", "type", "shape", "values", "device"];
        View::table(names.iter().map(|s| s.to_string()).collect(), rows, count).summary(format!(
            "{}, {} values",
            util::counted(count, "tensor", "tensors"),
            human(total)
        ))
    };
    view = view.meta("layout", layout).meta("walked", "opcode by opcode: nothing was imported or called");
    let kind = match top {
        Val::Tag(name, _) => name.clone(),
        Val::Map(_) => "a dict".to_string(),
        other => other.shown(),
    };
    view = view.meta("holds", kind);
    if !walked.imports.is_empty() {
        let shown: Vec<&str> = walked.imports.iter().take(40).map(String::as_str).collect();
        let more =
            if walked.imports.len() > 40 { format!(", … {} in all", walked.imports.len()) } else { String::new() };
        view = view.meta("imports on load", format!("{}{more}", shown.join(", ")));
    }
    let risky: Vec<&str> = walked.imports.iter().filter(|i| dangerous(i)).map(String::as_str).collect();
    if !risky.is_empty() {
        view = view.note(format!(
            "loading this file would run code: it calls {}. It was not loaded here.",
            risky.iter().take(8).copied().collect::<Vec<_>>().join(", ")
        ));
    }
    if let Some(why) = walked.broke {
        view = view.note(format!("the walk stopped early: {why}"));
    }
    if let Some(cut) = input.cut_note() {
        view = view.note(cut);
    }
    Ok(view)
}

fn pickle(input: &Input) -> R<View> {
    let b = input.head;
    if b.is_empty() {
        return Err("not a pickle: the file is empty".into());
    }
    let mut m = Machine {
        r: Rd::new(b),
        stack: Vec::new(),
        deep: Vec::new(),
        took: 0,
        marks: Vec::new(),
        memo: std::collections::HashMap::new(),
        imports: Vec::new(),
        proto: 0,
        ops: 0,
    };
    let mut values = Vec::new();
    let mut broke = None;
    // Pickles back to back (`pickle.dump` called again) are each walked.
    while !m.r.eof() && values.len() < 1000 {
        m.stack.clear();
        m.deep.clear();
        m.marks.clear();
        m.memo.clear();
        match m.run() {
            Ok(v) => values.push(v),
            Err(why) => {
                broke = Some(why);
                break;
            }
        }
    }
    if values.is_empty() {
        return Err(format!("not a pickle this reader can walk: {}", broke.unwrap_or_default()));
    }
    let count = values.len();
    let top = if count == 1 { values.pop().unwrap() } else { Val::List(values) };
    let kind = match &top {
        Val::Tag(name, _) => name.clone(),
        Val::Raw(s) => s.clone(),
        other if count > 1 => other.shown().replace("items", "pickles").replace("item", "pickle"),
        Val::List(_) => format!("a list or tuple · {}", top.shown()),
        Val::Map(_) => format!("a dict · {}", top.shown()),
        other => other.shown(),
    };
    let mut view = View::of(&top)
        .summary(format!("protocol {} · {kind}", m.proto))
        .meta("protocol", m.proto.to_string())
        .meta("walked", "opcode by opcode: nothing was imported or called");
    if !m.imports.is_empty() {
        let shown: Vec<&str> = m.imports.iter().take(40).map(String::as_str).collect();
        let more = if m.imports.len() > 40 { format!(", … {} in all", m.imports.len()) } else { String::new() };
        view = view.meta("imports on load", format!("{}{more}", shown.join(", ")));
    }
    let risky: Vec<&str> = m.imports.iter().filter(|i| dangerous(i)).map(String::as_str).collect();
    if !risky.is_empty() {
        view = view.note(format!(
            "loading this file would run code: it calls {}. It was not loaded here.",
            risky.iter().take(8).copied().collect::<Vec<_>>().join(", ")
        ));
    }
    if let Some(why) = broke {
        view = view.note(format!("the walk stopped after {}: {why}", util::counted(count, "pickle", "pickles")));
    }
    if let Some(cut) = input.cut_note() {
        view = view.note(cut);
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_name;
    use crate::schema::Body;

    fn see(id: &str, bytes: &[u8]) -> View {
        view(id, &Input::of("x", bytes)).unwrap().unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    fn flat(v: &View) -> Vec<(usize, String, String)> {
        let Body::Tree { nodes } = &v.body else { panic!("{:?}", v.body) };
        nodes.iter().map(|n| (n.depth, n.label.clone(), n.value.clone())).collect()
    }

    fn has(v: &View, depth: usize, label: &str, value: &str) -> bool {
        flat(v).iter().any(|(d, l, x)| *d == depth && l == label && x == value)
    }

    fn meta<'a>(v: &'a View, k: &str) -> &'a str {
        v.meta.iter().find(|(key, _)| key == k).map_or("", |(_, v)| v.as_str())
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    fn gguf_file() -> Vec<u8> {
        let s = |t: &str| [&(t.len() as u64).to_le_bytes()[..], t.as_bytes()].concat();
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(2u64.to_le_bytes()); // tensors
        b.extend(4u64.to_le_bytes()); // metadata
        b.extend([s("general.architecture"), 8u32.to_le_bytes().to_vec(), s("llama")].concat());
        b.extend([s("general.file_type"), 4u32.to_le_bytes().to_vec(), 15u32.to_le_bytes().to_vec()].concat());
        b.extend([s("llama.context_length"), 4u32.to_le_bytes().to_vec(), 4096u32.to_le_bytes().to_vec()].concat());
        // An array of 12 strings: the first eight are kept.
        b.extend([s("tokenizer.ggml.tokens"), 9u32.to_le_bytes().to_vec(), 8u32.to_le_bytes().to_vec()].concat());
        b.extend(12u64.to_le_bytes());
        for i in 0..12 {
            b.extend(s(&format!("t{i}")));
        }
        for (name, dims, ty) in
            [("token_embd.weight", vec![4096u64, 32000], 12u32), ("blk.0.attn_q.weight", vec![4096, 4096], 0)]
        {
            b.extend(s(name));
            b.extend((dims.len() as u32).to_le_bytes());
            for d in dims {
                b.extend(d.to_le_bytes());
            }
            b.extend(ty.to_le_bytes());
            b.extend(0u64.to_le_bytes());
        }
        b
    }

    #[test]
    fn gguf_shows_its_metadata_and_tensors() {
        let b = gguf_file();
        assert_eq!(detect_name(&b, "model.bin").format.id, "gguf");
        let v = see("gguf", &b);
        assert!(has(&v, 1, "general.architecture", "llama") && has(&v, 2, "[0]", "t0"), "{:?}", flat(&v));
        assert!(has(&v, 2, "[8]", "… 12 in all"));
        assert!(
            has(&v, 1, "token_embd.weight", "Q4_K [4096, 32000]")
                && has(&v, 1, "blk.0.attn_q.weight", "F32 [4096, 4096]")
        );
        assert_eq!(meta(&v, "quantization"), "mostly Q4_K (medium)");
        assert_eq!(meta(&v, "context length"), "4096");
        assert_eq!(meta(&v, "parameters"), "147849216 (147.85 M)");
        assert_eq!(v.summary, "llama · 2 tensors · 147.85 M parameters");
        // Cut anywhere: what was read, said; counts that lie allocate nothing.
        for n in 0..b.len() {
            _ = view("gguf", &Input::of("x", &b[..n])).unwrap();
        }
        let cut = see("gguf", &b[..b.len() - 10]);
        assert!(cut.notes.iter().any(|n| n.contains("1 of 2 tensors")), "{:?}", cut.notes);
        let mut lying = b.clone();
        lying[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
        _ = see("gguf", &lying);
        assert!(view("gguf", &Input::of("x", b"GGUF\x09\0\0\0")).unwrap().is_err());
    }

    #[test]
    fn safetensors_is_a_table_of_its_tensors() {
        let json = br#"{"__metadata__":{"format":"pt"},"w":{"dtype":"F32","shape":[2,3],"data_offsets":[0,24]},"b":{"dtype":"I64","shape":[],"data_offsets":[24,32]}}"#;
        let mut b = (json.len() as u64).to_le_bytes().to_vec();
        b.extend(json);
        b.extend([0u8; 32]);
        assert_eq!(detect_name(&b, "model.bin").format.id, "safetensors");
        let v = see("safetensors", &b);
        let Body::Table { columns, rows, total, .. } = &v.body else { panic!("{:?}", v.body) };
        assert_eq!(columns, &["tensor", "dtype", "shape", "parameters", "bytes"]);
        assert_eq!(rows[0], ["w", "F32", "[2, 3]", "6", "24 B"]);
        assert_eq!(rows[1], ["b", "I64", "[]", "1", "8 B"]);
        assert_eq!((*total, meta(&v, "format"), meta(&v, "dtypes")), (2, "pt", "F32 × 1, I64 × 1"));
        assert!(v.notes.is_empty());
        // A file cut inside its data says so; a lying length is refused.
        let cut = see("safetensors", &b[..b.len() - 20]);
        assert!(cut.notes.iter().any(|n| n.contains("outside the file's data")), "{:?}", cut.notes);
        let mut lying = b.clone();
        lying[..8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(view("safetensors", &Input::of("x", &lying)).unwrap().is_err());
        assert!(view("safetensors", &Input::of("x", b"hello\n")).unwrap().is_err());
        assert!(magic(b"\x10\0\0\0\0\0\0\0{\"a\": 1}").is_none());
    }

    /// The bytes are Python 3's own: `pickle.dumps(obj, protocol)` of
    /// `{"name": "ada", "n": 2**70, "t": (1, 2.5, None, True),
    /// "s": {3}, "b": b"\xde\xad", "l": [l_itself]}`-like values.
    #[test]
    fn a_pickle_is_walked_into_what_it_would_build() {
        // protocol 4: {'name': 'ada', 'n': 2**70, 't': (1, 2.5, None, True), 's': {3}, 'b': b'\xde\xad'}
        let p4 =
            hex("80049548000000000000007d94288c046e616d65948c03616461948c016e948a090000000000000000408c017494284b0147\
             40040000000000004e8874948c0173948f94284b03908c0162944302dead94752e");
        assert_eq!(detect_name(&p4, "unknown").format.id, "pickle");
        let v = see("pickle", &p4);
        assert!(has(&v, 0, "name", "ada") && has(&v, 0, "n", "1180591620717411303424"), "{:?}", flat(&v));
        assert!(has(&v, 1, "[1]", "2.5") && has(&v, 1, "[2]", "null") && has(&v, 1, "[3]", "true"));
        assert!(has(&v, 0, "s", "set") && has(&v, 0, "b", "2 B · de ad"), "{:?}", flat(&v));
        assert_eq!(meta(&v, "protocol"), "4");
        assert!(v.notes.is_empty());
        // protocol 0 text opcodes: ['a', 1, 1.5, 10L].
        let p0 = b"(lp0\nVa\np1\naI1\naF1.5\naL10L\na.";
        let v = see("pickle", p0);
        assert!(
            has(&v, 0, "[0]", "a") && has(&v, 0, "[1]", "1") && has(&v, 0, "[2]", "1.5") && has(&v, 0, "[3]", "10")
        );
        assert_eq!(detect_name(p0, "a.pkl").format.id, "pickle");
        // `.pkl` is a configuration language's too: words stay its own.
        assert_eq!(detect_name(b"name = \"a\"\n", "a.pkl").format.id, "pkl");
        // An object: collections.OrderedDict([('k', 1)]) and a class with state.
        let obj = b"\x80\x02ccollections\nOrderedDict\nq\x00)Rq\x01X\x01\x00\x00\x00kq\x02K\x01s.";
        let v = see("pickle", obj);
        assert!(has(&v, 0, "k", "1") && v.summary.contains("collections.OrderedDict"), "{} {:?}", v.summary, flat(&v));
        assert_eq!(meta(&v, "imports on load"), "collections.OrderedDict");
        // A NumPy array inside (NumPy 1.26's own bytes): its dtype and shape.
        let np =
            hex("800495c1000000000000007d948c0177948c156e756d70792e636f72652e6d756c74696172726179948c0c5f7265636f6e73\
             74727563749493948c056e756d7079948c076e6461727261799493944b0085944301629487945294284b014b034b04869468\
             058c0564747970659493948c02663494898887945294284b038c013c944e4e4e4affffffff4affffffff4b00749462894330\
             000000000000803f0000004000004040000080400000a0400000c0400000e040000000410000104100002041000030419474\
             9462732e");
        let v = see("pickle", &np);
        assert!(has(&v, 0, "w", "ndarray f4 [3, 4]"), "{:?}", flat(&v));
        assert!(meta(&v, "imports on load").contains("numpy.core.multiarray._reconstruct"));
        // A list that holds itself: a reference, not a loop.
        let own = b"\x80\x02]q\x00h\x00a.";
        let v = see("pickle", own);
        assert!(flat(&v)[0].2.contains("memo 0"), "{:?}", flat(&v));
    }

    #[test]
    fn a_malicious_pickle_is_flagged_and_never_run() {
        // The classic: cos\nsystem\n(S'echo owned'\ntR.
        let evil = b"cos\nsystem\n(S'touch /tmp/vju-pickle-ran'\ntR.";
        let v = see("pickle", evil);
        assert!(v.notes.iter().any(|n| n.contains("would run code") && n.contains("os.system")), "{:?}", v.notes);
        assert!(v.summary.contains("os.system"));
        assert!(!std::path::Path::new("/tmp/vju-pickle-ran").exists());
        let v = see("pickle", b"\x80\x04\x8c\x08builtins\x8c\x04eval\x93\x8c\x031+1\x85R.");
        assert!(v.notes.iter().any(|n| n.contains("builtins.eval")), "{:?}", v.notes);
        assert!(dangerous("subprocess.Popen") && dangerous("posix.system") && !dangerous("collections.OrderedDict"));
        assert!(!dangerous("ossify.system") && !dangerous("os.path"));
    }

    /// The `data.pkl` torch.save wrote for `{"w": zeros(2, 3), "step": 7, "b": ones(3, int64)}`.
    const TORCH_PKL: &[u8] = &[
        128, 2, 125, 113, 0, 40, 88, 1, 0, 0, 0, 119, 113, 1, 99, 116, 111, 114, 99, 104, 46, 95, 117, 116, 105, 108,
        115, 10, 95, 114, 101, 98, 117, 105, 108, 100, 95, 116, 101, 110, 115, 111, 114, 95, 118, 50, 10, 113, 2, 40,
        40, 88, 7, 0, 0, 0, 115, 116, 111, 114, 97, 103, 101, 113, 3, 99, 116, 111, 114, 99, 104, 10, 70, 108, 111, 97,
        116, 83, 116, 111, 114, 97, 103, 101, 10, 113, 4, 88, 1, 0, 0, 0, 48, 113, 5, 88, 3, 0, 0, 0, 99, 112, 117,
        113, 6, 75, 6, 116, 113, 7, 81, 75, 0, 75, 2, 75, 3, 134, 113, 8, 75, 3, 75, 1, 134, 113, 9, 137, 99, 99, 111,
        108, 108, 101, 99, 116, 105, 111, 110, 115, 10, 79, 114, 100, 101, 114, 101, 100, 68, 105, 99, 116, 10, 113,
        10, 41, 82, 113, 11, 116, 113, 12, 82, 113, 13, 88, 4, 0, 0, 0, 115, 116, 101, 112, 113, 14, 75, 7, 88, 1, 0,
        0, 0, 98, 113, 15, 104, 2, 40, 40, 104, 3, 99, 116, 111, 114, 99, 104, 10, 76, 111, 110, 103, 83, 116, 111,
        114, 97, 103, 101, 10, 113, 16, 88, 1, 0, 0, 0, 49, 113, 17, 104, 6, 75, 3, 116, 113, 18, 81, 75, 0, 75, 3,
        133, 113, 19, 75, 1, 133, 113, 20, 137, 104, 10, 41, 82, 113, 21, 116, 113, 22, 82, 113, 23, 117, 46,
    ];

    /// A ZIP of stored members, as PyTorch writes its archives.
    fn stored_zip(members: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut dir) = (Vec::new(), Vec::new());
        for (name, data) in members {
            let at = out.len() as u32;
            let sizes = [(data.len() as u32).to_le_bytes(), (data.len() as u32).to_le_bytes()].concat();
            out.extend(b"PK\x03\x04\x14\0\0\0\0\0\0\0\0\0\0\0\0\0");
            out.extend(&sizes);
            out.extend((name.len() as u16).to_le_bytes());
            out.extend([0, 0]);
            out.extend(name.as_bytes());
            out.extend(*data);
            dir.extend(b"PK\x01\x02\x14\0\x14\0\0\0\0\0\0\0\0\0\0\0\0\0");
            dir.extend(&sizes);
            dir.extend((name.len() as u16).to_le_bytes());
            dir.extend([0; 12]);
            dir.extend(at.to_le_bytes());
            dir.extend(name.as_bytes());
        }
        let at = out.len() as u32;
        out.extend(&dir);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend([(members.len() as u16).to_le_bytes(), (members.len() as u16).to_le_bytes()].concat());
        out.extend((dir.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    #[test]
    fn a_pytorch_archive_is_a_table_of_its_tensors() {
        let b = stored_zip(&[("m/data/0", &[0; 24]), ("m/data.pkl", TORCH_PKL), ("m/version", b"3\n")]);
        assert_eq!(crate::detect::detect_name(&b, "x.bin").format.id, "pytorch");
        let v = see("pytorch", &b);
        assert_eq!(v.summary, "2 tensors, 9 values");
        assert_eq!(meta(&v, "layout"), "archive");
        assert!(meta(&v, "imports on load").contains("torch._utils._rebuild_tensor_v2"));
        let crate::schema::Body::Table { columns, rows, .. } = &v.body else { panic!() };
        assert_eq!(columns, &["tensor", "type", "shape", "values", "device"]);
        assert_eq!(rows, &[["w", "float32", "2 × 3", "6", "cpu"], ["b", "int64", "3", "3", "cpu"]]);
        // Cut anywhere, it is refused or read, never panicked on.
        for end in 0..b.len() {
            let _ = view("pytorch", &Input::of("x.pt", &b[..end]));
        }
        // The older layout: a pickled magic number, a version, system facts, the object.
        let mut old = TORCH_LEGACY.to_vec();
        old.extend(b"\x80\x02M\xe9\x03.\x80\x02}.");
        old.extend(TORCH_PKL);
        assert_eq!(crate::detect::detect_name(&old, "x.bin").format.id, "pytorch");
        let v = see("pytorch", &old);
        assert_eq!((v.summary.as_str(), meta(&v, "layout")), ("2 tensors, 9 values", "legacy (before PyTorch 1.6)"));
    }

    #[test]
    fn a_broken_pickle_stops_with_a_reason() {
        for bad in [
            &b"hello\n"[..],
            b"\x80\x04\x95",
            b"K\x01",
            b"t.",
            b"0.",
            b"\x8e\xff\xff\xff\xff\xff\xff\xff\xffx.",
            b"h\x07.",
        ] {
            assert!(view("pickle", &Input::of("x", bad)).unwrap().is_err(), "{bad:?}");
        }
        // A wall of nested lists is refused, a flood of marks is bounded.
        let deep = [b"]".repeat(300_000), b"a".repeat(299_999), b".".to_vec()].concat();
        assert!(view("pickle", &Input::of("x", &deep)).unwrap().unwrap_err().contains("deeper"));
        _ = view("pickle", &Input::of("x", &b"(".repeat(200_000))).unwrap();
        // Two pickles back to back, then noise.
        let v = see("pickle", b"K\x01.K\x02.\xff");
        assert!(
            has(&v, 0, "[1]", "2") && v.notes.iter().any(|n| n.contains("stopped after 2 pickles")),
            "{:?}",
            v.notes
        );
        let mut seed = 7u64;
        for round in 0..300 {
            let noise: Vec<u8> = (0..round)
                .map(|_| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    (seed >> 33) as u8
                })
                .collect();
            for id in IDS {
                _ = view(id, &Input::of("x", &noise)).unwrap();
                _ = view(id, &Input::of("x", &[&b"\x80\x04"[..], &noise].concat())).unwrap();
                _ = view(id, &Input::of("x", &[&b"GGUF\x03\0\0\0"[..], &noise].concat())).unwrap();
            }
            _ = magic(&noise);
        }
    }
}
