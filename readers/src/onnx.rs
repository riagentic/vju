//! ONNX models: the graph's inputs and outputs with their shapes, its
//! nodes (operator, attributes, what flows in and out) and its weights
//! with their types and shapes. The file is Protocol Buffers and is
//! walked field by field, so a model larger than what is read still
//! shows what its first part holds; weights' bytes are skipped, never
//! loaded.

use crate::dkit::{Answer, Input, NODE_CAP, Rd, View, pb};
use crate::schema::{Body, Node};
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["onnx"];

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    (id == "onnx").then(|| model(input))
}

/// By signature: a message that opens like a model (an IR version, then
/// a producer or a graph) and whose fields are a model's.
pub fn magic(head: &[u8]) -> Option<Hit> {
    // ir_version (field 1, a small varint), then text or message fields
    // numbered as ModelProto numbers them.
    if head.len() < 16 || head[0] != 0x08 || !(1..=20).contains(&head[1]) {
        return None;
    }
    let input = Input::of("", head);
    let mut c = Cursor { input: &input, at: 2, end: head.len() as u64 };
    let (mut graph, mut seen) = (false, 0);
    while let Some(Ok((n, f))) = c.next() {
        match (n, f) {
            (2..=4 | 6 | 8 | 14 | 20, Field::Len(..)) | (5, Field::Varint(_)) => {}
            (7, Field::Len(at, len)) => {
                // The graph: its first field is a node, a name or an initializer.
                let first = head.get(at as usize).copied();
                graph = len > 2 && matches!(first, Some(0x0a | 0x12 | 0x2a | 0x5a | 0x62));
                break;
            }
            _ => return None,
        }
        seen += 1;
        if seen > 64 {
            return None;
        }
    }
    graph.then_some(("onnx", "ONNX model: a version, a producer and a graph"))
}

/// A field as the wire carries it: where a length-delimited one's bytes
/// are, not the bytes.
#[derive(Clone, Copy)]
enum Field {
    Varint(u64),
    Len(u64, u64),
    /// A fixed 32- or 64-bit value: nothing here needs one.
    Fixed,
}

/// A walk over a message's fields that never loads a field it is not
/// asked for: `Err` when the next field lies past what is in hand.
struct Cursor<'a> {
    input: &'a Input<'a>,
    at: u64,
    end: u64,
}

impl Cursor<'_> {
    fn next(&mut self) -> Option<Result<(u32, Field), ()>> {
        if self.at >= self.end {
            return None;
        }
        let want = (self.end - self.at).min(20) as usize;
        let Some(b) = self.input.at(self.at, want) else { return Some(Err(())) };
        let mut r = Rd::new(b);
        let read = (|| {
            let key = r.varint()?;
            let n = u32::try_from(key >> 3).ok().filter(|n| *n > 0)?;
            let f = match key & 7 {
                0 => Field::Varint(r.varint()?),
                1 => r.le64().map(|_| Field::Fixed)?,
                2 => Field::Len(0, r.varint()?),
                5 => r.le32().map(|_| Field::Fixed)?,
                _ => return None,
            };
            Some((n, f))
        })();
        let Some((n, f)) = read else { return Some(Err(())) };
        // Nothing moves until the field is known to fit.
        let after = self.at + r.i as u64;
        let f = match f {
            Field::Len(_, len) => {
                if len > self.end.saturating_sub(after) {
                    return Some(Err(()));
                }
                self.at = after + len;
                Field::Len(after, len)
            }
            other => {
                self.at = after;
                other
            }
        };
        Some(Ok((n, f)))
    }
}

fn type_name(t: u64) -> &'static str {
    match t {
        1 => "float32",
        2 => "uint8",
        3 => "int8",
        4 => "uint16",
        5 => "int16",
        6 => "int32",
        7 => "int64",
        8 => "string",
        9 => "bool",
        10 => "float16",
        11 => "float64",
        12 => "uint32",
        13 => "uint64",
        14 => "complex64",
        15 => "complex128",
        16 => "bfloat16",
        17 => "float8e4m3fn",
        21 => "uint4",
        22 => "int4",
        _ => "?",
    }
}

/// Repeated integers of a field, packed or one a field.
fn ints(fields: &[(u32, pb::Wire)], n: u32) -> Vec<i64> {
    let mut out = Vec::new();
    for (k, w) in fields {
        match (k, w) {
            (k, pb::Wire::Varint(v)) if *k == n => out.push(*v as i64),
            (k, pb::Wire::Len(b)) if *k == n => {
                let mut r = Rd::new(b);
                while let Some(v) = r.varint() {
                    out.push(v as i64);
                    if out.len() > 1 << 20 {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// A value's type and shape: `float32 · batch × 3 × 224 × 224`.
fn value_info(b: &[u8]) -> Option<(String, String)> {
    let f = pb::fields(b)?;
    let name = pb::string(&f, 1).unwrap_or_default();
    let ty = pb::bytes(&f, 2).and_then(pb::fields);
    let tensor = ty.as_ref().and_then(|t| pb::bytes(t, 1)).and_then(pb::fields);
    let what = match tensor {
        Some(t) => {
            let elem = type_name(pb::varint(&t, 1).unwrap_or(0));
            match pb::bytes(&t, 2).and_then(pb::fields) {
                Some(shape) => {
                    let dims: Vec<String> = pb::all(&shape, 1)
                        .filter_map(pb::fields)
                        .map(|d| match (pb::varint(&d, 1), pb::string(&d, 2)) {
                            (Some(v), _) => (v as i64).to_string(),
                            (None, Some(p)) => p,
                            _ => "?".to_string(),
                        })
                        .collect();
                    if dims.is_empty() {
                        format!("{elem} · scalar")
                    } else {
                        format!("{elem} · {}", dims.join(" × "))
                    }
                }
                None => format!("{elem} · any shape"),
            }
        }
        None if ty.as_ref().is_some_and(|t| pb::bytes(t, 4).is_some()) => "a sequence".to_string(),
        None if ty.as_ref().is_some_and(|t| pb::bytes(t, 5).is_some()) => "a map".to_string(),
        None if ty.as_ref().is_some_and(|t| pb::bytes(t, 9).is_some()) => "an optional value".to_string(),
        None => "untyped".to_string(),
    };
    Some((name, what))
}

/// An attribute as `name=value`.
fn attribute(b: &[u8]) -> Option<String> {
    let f = pb::fields(b)?;
    let name = pb::string(&f, 1).unwrap_or_default();
    let list = |items: Vec<String>| {
        let more = if items.len() > 8 { ", …" } else { "" };
        format!("[{}{more}]", items.iter().take(8).cloned().collect::<Vec<_>>().join(", "))
    };
    let floats: Vec<String> = f
        .iter()
        .flat_map(|(k, w)| match (k, w) {
            (7, pb::Wire::Fixed32(v)) => vec![crate::dkit::float32(f32::from_bits(*v))],
            (7, pb::Wire::Len(b)) => {
                b.as_chunks::<4>().0.iter().take(9).map(|c| crate::dkit::float32(f32::from_le_bytes(*c))).collect()
            }
            _ => Vec::new(),
        })
        .collect();
    let many = ints(&f, 8);
    let strings: Vec<String> = pb::all(&f, 9).take(9).map(|s| format!("{:?}", text(s))).collect();
    let value = if let Some(pb::Wire::Fixed32(v)) = f.iter().find(|x| x.0 == 2).map(|x| x.1) {
        crate::dkit::float32(f32::from_bits(v))
    } else if let Some(v) = pb::varint(&f, 3) {
        (v as i64).to_string()
    } else if let Some(s) = pb::bytes(&f, 4) {
        let s = text(s);
        if s.chars().count() > 60 {
            format!("{:?}…", s.chars().take(60).collect::<String>())
        } else {
            format!("{s:?}")
        }
    } else if pb::bytes(&f, 5).is_some() {
        match pb::bytes(&f, 5).and_then(|t| tensor(&Input::of("", t), 0, t.len() as u64)) {
            Some(t) => format!("tensor({})", t.what),
            None => "tensor".to_string(),
        }
    } else if pb::bytes(&f, 6).is_some() {
        "a subgraph".to_string()
    } else if !many.is_empty() {
        list(many.iter().map(|v| v.to_string()).collect())
    } else if !floats.is_empty() {
        list(floats)
    } else if !strings.is_empty() {
        list(strings)
    } else {
        match pb::varint(&f, 20) {
            Some(6..=8) | None => "[]".to_string(),
            Some(_) => "…".to_string(),
        }
    };
    Some(format!("{name}={value}"))
}

/// A weight: its name, its type and shape, and how many values.
struct Weight {
    name: String,
    what: String,
    count: u128,
    bytes: u64,
}

/// The tensor in `at..at + len`, its data skipped.
fn tensor(input: &Input, at: u64, len: u64) -> Option<Weight> {
    let mut c = Cursor { input, at, end: at.checked_add(len)? };
    let (mut dims, mut ty, mut name, mut bytes, mut external) = (Vec::new(), 0u64, String::new(), 0u64, false);
    while let Some(next) = c.next() {
        // A tensor cut by the file's end still says its head.
        let Ok((n, f)) = next else { break };
        match (n, f) {
            (1, Field::Varint(v)) => dims.push(v as i64),
            (1, Field::Len(at, len)) => {
                let mut r = Rd::new(input.at(at, usize::try_from(len).ok()?)?);
                while let Some(v) = r.varint() {
                    dims.push(v as i64);
                    if dims.len() > 64 {
                        break;
                    }
                }
            }
            (2, Field::Varint(v)) => ty = v,
            (8, Field::Len(at, len)) if len < 4096 => name = text(input.at(at, len as usize)?),
            (9, Field::Len(_, len)) => bytes = len,
            (4..=7 | 10 | 11, Field::Len(_, len)) => bytes = bytes.max(len),
            (13, _) => external = true,
            (14, Field::Varint(1)) => external = true,
            _ => {}
        }
    }
    let count = dims.iter().fold(1u128, |a, d| a.saturating_mul(u128::try_from(*d).unwrap_or(0)));
    let shape = if dims.is_empty() {
        "scalar".to_string()
    } else {
        dims.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(" × ")
    };
    let what = format!("{} · {shape}{}", type_name(ty), if external { " · stored in another file" } else { "" });
    Some(Weight { name, what, count, bytes })
}

/// Inputs or outputs: each by its name and what it is.
type Ports = Vec<(String, String)>;

/// The file as its graph.
fn model(input: &Input) -> Result<View, String> {
    let mut top = Cursor { input, at: 0, end: input.size };
    let mut facts: Vec<(String, String)> = Vec::new();
    let mut opsets = Vec::new();
    let mut graph: Option<(u64, u64)> = None;
    let mut cut = false;
    let small = |at: u64, len: u64| usize::try_from(len).ok().filter(|n| *n <= 1 << 20).and_then(|n| input.at(at, n));
    while let Some(next) = top.next() {
        let Ok((n, f)) = next else {
            cut = true;
            break;
        };
        match (n, f) {
            (1, Field::Varint(v)) => facts.push(("IR version".into(), v.to_string())),
            (2, Field::Len(at, len)) => facts.push(("producer".into(), small(at, len).map(text).unwrap_or_default())),
            (3, Field::Len(at, len)) => {
                let v = small(at, len).map(text).unwrap_or_default();
                if let Some(p) = facts.iter_mut().find(|f| f.0 == "producer") {
                    p.1 = format!("{} {v}", p.1);
                }
            }
            (4, Field::Len(at, len)) => facts.push(("domain".into(), small(at, len).map(text).unwrap_or_default())),
            (5, Field::Varint(v)) => facts.push(("model version".into(), v.to_string())),
            (7, Field::Len(at, len)) => graph = Some((at, len)),
            (8, Field::Len(at, len)) => {
                if let Some(f) = small(at, len).and_then(pb::fields) {
                    let domain = pb::string(&f, 1).filter(|d| !d.is_empty()).unwrap_or_else(|| "ai.onnx".to_string());
                    opsets.push(format!("{domain} {}", pb::varint(&f, 2).unwrap_or(0)));
                }
            }
            (14, Field::Len(at, len)) => {
                if let Some(f) = small(at, len).and_then(pb::fields)
                    && facts.len() < 40
                {
                    let v = pb::string(&f, 2).unwrap_or_default();
                    let v = if v.chars().count() > 200 {
                        format!("{}…", v.chars().take(200).collect::<String>())
                    } else {
                        v
                    };
                    facts.push((pb::string(&f, 1).unwrap_or_default(), v));
                }
            }
            _ => {}
        }
    }
    // The graph's own length may run past the file when the file is cut.
    let (g_at, g_len) = match graph {
        Some(g) => g,
        None if cut => {
            // The graph's header is where the walk stopped.
            let b = input.at(top.at, 12.min((input.size - top.at) as usize)).ok_or("no ONNX graph")?;
            let mut r = Rd::new(b);
            if r.varint() != Some(0x3a) {
                return Err("no ONNX graph".to_string());
            }
            let len = r.varint().ok_or("no ONNX graph")?;
            (top.at + r.i as u64, len.min(input.size - top.at - r.i as u64))
        }
        None => return Err("no ONNX graph".to_string()),
    };
    let mut c = Cursor { input, at: g_at, end: g_at + g_len };
    let (mut nodes, mut weights): (Vec<Node>, Vec<Weight>) = (Vec::new(), Vec::new());
    let (mut ins, mut outs): (Ports, Ports) = (Vec::new(), Vec::new());
    let (mut node_count, mut weight_count, mut params) = (0usize, 0usize, 0u128);
    let mut ops: Vec<(String, usize)> = Vec::new();
    let mut name = String::new();
    let mut stopped = false;
    while let Some(next) = c.next() {
        let Ok((n, f)) = next else {
            stopped = true;
            break;
        };
        match (n, f) {
            (1, Field::Len(at, len)) => {
                node_count += 1;
                let Some(f) = small(at, len).and_then(pb::fields) else { continue };
                let op = pb::string(&f, 4).unwrap_or_default();
                match ops.iter_mut().find(|o| o.0 == op) {
                    Some(o) => o.1 += 1,
                    None => ops.push((op.clone(), 1)),
                }
                if nodes.len() < NODE_CAP / 2 {
                    let list = |n: u32| pb::all(&f, n).map(text).collect::<Vec<_>>().join(", ");
                    let attrs: Vec<String> = pb::all(&f, 5).take(16).filter_map(attribute).collect();
                    let label = match pb::string(&f, 3).filter(|n| !n.is_empty()) {
                        Some(n) => format!("{op}  {n}"),
                        None => op,
                    };
                    let attrs = if attrs.is_empty() { String::new() } else { format!("  ({})", attrs.join(", ")) };
                    nodes.push(Node::new(1, label, format!("{} → {}{attrs}", list(1), list(2))));
                }
            }
            (2, Field::Len(at, len)) => name = small(at, len).map(text).unwrap_or_default(),
            (5, Field::Len(at, len)) => {
                weight_count += 1;
                if let Some(w) = tensor(input, at, len) {
                    params = params.saturating_add(w.count);
                    if weights.len() < NODE_CAP / 4 {
                        weights.push(w);
                    }
                }
            }
            (11, Field::Len(at, len)) => ins.extend(small(at, len).and_then(value_info)),
            (12, Field::Len(at, len)) => outs.extend(small(at, len).and_then(value_info)),
            _ => {}
        }
    }
    // An input that is a weight is a parameter, not something to feed.
    let fed: Vec<&(String, String)> = ins.iter().filter(|i| !weights.iter().any(|w| w.name == i.0)).collect();
    let mut out = Vec::new();
    let mut group = |label: &str, value: String, kids: Vec<Node>| {
        out.push(Node::new(0, label, value));
        out.extend(kids);
    };
    if !stopped || !ins.is_empty() {
        group("inputs", fed.len().to_string(), fed.iter().map(|(n, w)| Node::new(1, n.clone(), w.clone())).collect());
        group(
            "outputs",
            outs.len().to_string(),
            outs.iter().map(|(n, w)| Node::new(1, n.clone(), w.clone())).collect(),
        );
    }
    let shown = nodes.len();
    group(
        "nodes",
        if shown < node_count { format!("{node_count}: the first {shown} are shown") } else { node_count.to_string() },
        nodes,
    );
    let shown = weights.len();
    group(
        "weights",
        if shown < weight_count {
            format!("{weight_count}: the first {shown} are shown")
        } else {
            weight_count.to_string()
        },
        weights
            .iter()
            .map(|w| {
                let size = if w.bytes > 0 { format!(" · {}", util::size(w.bytes)) } else { String::new() };
                Node::new(1, w.name.clone(), format!("{}{size}", w.what))
            })
            .collect(),
    );
    ops.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mix: Vec<String> = ops.iter().take(24).map(|(op, n)| format!("{op} × {n}")).collect();
    let mut view = View::new(Body::Tree { nodes: out }).summary(format!(
        "{}, {} ({} values){}",
        util::counted(node_count, "node", "nodes"),
        util::counted(weight_count, "weight", "weights"),
        params,
        if stopped { " at least" } else { "" }
    ));
    if !name.is_empty() {
        view = view.meta("graph", name);
    }
    for (k, v) in facts.into_iter().filter(|f| !f.1.is_empty()) {
        view = view.meta(k, v);
    }
    if !opsets.is_empty() {
        view = view.meta("opset", opsets.join(", "));
    }
    if !mix.is_empty() {
        view = view.meta("operators", format!("{}{}", mix.join(", "), if ops.len() > 24 { ", …" } else { "" }));
    }
    if stopped {
        view = view.note(if input.whole() {
            "the graph ends before its fields do: the file is cut, and what precedes the cut is shown".to_string()
        } else {
            "the graph runs past what is read of the file: its nodes and weights up to there are shown".to_string()
        });
    }
    if let Some(note) = input.cut_note() {
        view = view.note(note);
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn varint(mut v: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return out;
            }
            out.push(b | 0x80);
        }
    }

    /// A length-delimited field.
    fn len(n: u32, body: &[u8]) -> Vec<u8> {
        [varint(u64::from(n << 3 | 2)), varint(body.len() as u64), body.to_vec()].concat()
    }

    fn var(n: u32, v: u8) -> Vec<u8> {
        [varint(u64::from(n << 3)), vec![v]].concat()
    }

    /// A value of float32 with a named and a fixed dimension.
    fn info(name: &str) -> Vec<u8> {
        let shape = [len(1, &len(2, b"N")), len(1, &var(1, 3))].concat();
        let tensor = [var(1, 1), len(2, &shape)].concat();
        [len(1, name.as_bytes()), len(2, &len(1, &tensor))].concat()
    }

    fn sample() -> Vec<u8> {
        let attr = [len(1, b"strides"), len(8, &[1, 1]), var(20, 7)].concat();
        let node =
            [len(1, b"x"), len(1, b"w"), len(2, b"y"), len(3, b"conv0"), len(4, b"Conv"), len(5, &attr)].concat();
        let weight = [var(1, 2), var(1, 3), var(2, 1), len(8, b"w"), len(9, &[0; 24])].concat();
        let graph = [
            len(1, &node),
            len(2, b"g"),
            len(5, &weight),
            len(11, &info("x")),
            len(11, &info("w")),
            len(12, &info("y")),
        ]
        .concat();
        [var(1, 8), len(2, b"tester"), len(3, b"1.0"), len(7, &graph), len(8, &var(2, 17))].concat()
    }

    #[test]
    fn a_model_is_its_graph() {
        let b = sample();
        assert_eq!(crate::detect::detect_name(&b, "x.bin").format.id, "onnx");
        let v = model(&Input::of("x.onnx", &b)).unwrap();
        assert_eq!(v.summary, "1 node, 1 weight (6 values)");
        assert!(v.meta.contains(&("producer".to_string(), "tester 1.0".to_string())), "{:?}", v.meta);
        assert!(v.meta.contains(&("opset".to_string(), "ai.onnx 17".to_string())), "{:?}", v.meta);
        let Body::Tree { nodes } = v.body else { panic!() };
        let got: Vec<(usize, &str, &str)> =
            nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect();
        assert_eq!(
            got,
            [
                (0, "inputs", "1"),
                (1, "x", "float32 · N × 3"),
                (0, "outputs", "1"),
                (1, "y", "float32 · N × 3"),
                (0, "nodes", "1"),
                (1, "Conv  conv0", "x, w → y  (strides=[1, 1])"),
                (0, "weights", "1"),
                (1, "w", "float32 · 2 × 3 · 24 B"),
            ]
        );
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        let b = sample();
        for end in 0..b.len() {
            let _ = model(&Input::of("x.onnx", &b[..end]));
            let _ = magic(&b[..end]);
        }
        for at in 0..b.len() {
            for v in [0xff, 0x7f, 0x00, 0x0a] {
                let mut m = b.clone();
                m[at] = v;
                let _ = model(&Input::of("x.onnx", &m));
                let _ = magic(&m);
            }
        }
        // A graph cut in its weights still shows the node before them.
        let cut = model(&Input::of("x.onnx", &b[..b.len() - 40])).unwrap();
        assert!(cut.summary.starts_with("1 node"), "{}", cut.summary);
        assert!(cut.notes.iter().any(|n| n.contains("cut")), "{:?}", cut.notes);
        assert_eq!(magic(b"\x08\x01 some words that are no model"), None);
    }
}
