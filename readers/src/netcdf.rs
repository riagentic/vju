//! NetCDF's classic file (CDF-1, the 64-bit offset CDF-2 and CDF-5): its
//! dimensions, its attributes and its variables as a tree, each variable
//! with its type, its dimensions and its first values. A NetCDF-4 file is
//! HDF5 and is read as that. Every count and offset is checked.

use crate::dkit::{Answer, Input, NODE_CAP, Rd, View, float, float32};
use crate::schema::{Body, Node};
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["netcdf"];

/// The first values shown of a variable or an attribute.
const PEEK: usize = 8;

/// The longest text shown as one value.
const TEXT_CAP: usize = 2000;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    (id == "netcdf").then(|| tree(input))
}

/// By signature, when no core signature matched: the newer two versions.
pub fn magic(head: &[u8]) -> Option<Hit> {
    let known = head.len() >= 12 && head.starts_with(b"CDF") && matches!(head[3], 2 | 5);
    // What follows the record count is the dimension list's tag, or zero.
    let tag = if head.get(3) == Some(&5) { head.get(12..16) } else { head.get(8..12) };
    (known && matches!(tag, Some([0, 0, 0, 0 | 10]))).then_some(("netcdf", "NetCDF classic header"))
}

/// A closer look at what the core named `id`: its `CDF\x01` is the
/// classic file, not HDF5.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    (id == "hdf5" && head.starts_with(b"CDF\x01")).then_some(("netcdf", "NetCDF classic header"))
}

/// A header's reader: counts are 64-bit in CDF-5.
struct Head<'a> {
    r: Rd<'a>,
    version: u8,
}

/// An attribute or a variable's values: their type and their bytes.
struct Values<'a> {
    kind: u32,
    count: u64,
    data: &'a [u8],
}

struct Var<'a> {
    name: String,
    dims: Vec<u64>,
    attrs: Vec<(String, Values<'a>)>,
    kind: u32,
    begin: u64,
}

fn cut() -> String {
    "the header is cut".to_string()
}

/// A type's name and its size in bytes.
fn kind(k: u32) -> Option<(&'static str, usize)> {
    Some(match k {
        1 => ("byte", 1),
        2 => ("char", 1),
        3 => ("short", 2),
        4 => ("int", 4),
        5 => ("float", 4),
        6 => ("double", 8),
        7 => ("ubyte", 1),
        8 => ("ushort", 2),
        9 => ("uint", 4),
        10 => ("int64", 8),
        11 => ("uint64", 8),
        _ => return None,
    })
}

/// One value of type `k`.
fn one(k: u32, b: &[u8]) -> String {
    let mut r = Rd::new(b);
    (|| {
        Some(match k {
            1 => (r.u8()? as i8).to_string(),
            3 => (r.be16()? as i16).to_string(),
            4 => (r.be32()? as i32).to_string(),
            5 => float32(r.bef32()?),
            6 => float(r.bef64()?),
            7 => r.u8()?.to_string(),
            8 => r.be16()?.to_string(),
            9 => r.be32()?.to_string(),
            10 => (r.be64()? as i64).to_string(),
            11 => r.be64()?.to_string(),
            _ => return None,
        })
    })()
    .unwrap_or_else(|| "?".to_string())
}

/// The first of `count` values in `data`: text for characters, else a
/// list.
fn shown(v: &Values) -> String {
    let Some((_, size)) = kind(v.kind) else { return "?".to_string() };
    if v.kind == 2 {
        let s = crate::dkit::text(v.data);
        let s = s.trim_end_matches(' ');
        return if s.chars().count() > TEXT_CAP {
            format!("{}…", s.chars().take(TEXT_CAP).collect::<String>())
        } else {
            s.to_string()
        };
    }
    let list: Vec<String> = v.data.chunks_exact(size).take(PEEK).map(|b| one(v.kind, b)).collect();
    format!("{}{}", list.join(", "), if v.count > list.len() as u64 { ", …" } else { "" })
}

impl<'a> Head<'a> {
    /// A count: 64 bits in CDF-5, else 32.
    fn count(&mut self) -> Option<u64> {
        if self.version == 5 { self.r.be64() } else { self.r.be32().map(u64::from) }
    }

    fn name(&mut self) -> Option<String> {
        let n = usize::try_from(self.count()?).ok()?;
        let s = self.r.take(n)?;
        self.r.skip(n.wrapping_neg() & 3)?;
        Some(String::from_utf8_lossy(s).into_owned())
    }

    /// A list's length, after its tag (`0` then a count of zero when absent).
    fn list(&mut self, tag: u32) -> Result<u64, String> {
        let t = self.r.be32().ok_or_else(cut)?;
        let n = self.count().ok_or_else(cut)?;
        match (t, n) {
            (0, 0) => Ok(0),
            (t, n) if t == tag => Ok(n),
            (t, _) => Err(format!("a list tagged {t} where {tag} belongs: not a NetCDF header")),
        }
    }

    fn attrs(&mut self) -> Result<Vec<(String, Values<'a>)>, String> {
        let n = self.list(12)?;
        let mut out = Vec::new();
        for _ in 0..n {
            let name = self.name().ok_or_else(cut)?;
            let k = self.r.be32().ok_or_else(cut)?;
            let count = self.count().ok_or_else(cut)?;
            let (_, size) = kind(k).ok_or_else(|| format!("an attribute of unknown type {k}"))?;
            let bytes = usize::try_from(count).ok().and_then(|c| c.checked_mul(size)).ok_or_else(cut)?;
            let data = self.r.take(bytes).ok_or_else(cut)?;
            self.r.skip(bytes.wrapping_neg() & 3).ok_or_else(cut)?;
            if out.len() < NODE_CAP {
                out.push((name, Values { kind: k, count, data }));
            }
        }
        Ok(out)
    }
}

/// The file as its tree.
pub(crate) fn tree(input: &Input) -> Result<View, String> {
    let b = input.head;
    if b.starts_with(crate::hdf5::SIG) {
        // NetCDF-4 is HDF5 underneath.
        return crate::hdf5::tree(input);
    }
    if !b.starts_with(b"CDF") || b.len() < 8 {
        return Err("no NetCDF header".to_string());
    }
    let version = b[3];
    if !matches!(version, 1 | 2 | 5) {
        return Err(format!("NetCDF version {version}: not one this reads"));
    }
    let mut h = Head { r: Rd::at(b, 4), version };
    let records = h.count().ok_or_else(cut)?;
    let streaming = records == if version == 5 { u64::MAX } else { u64::from(u32::MAX) };
    let mut dims: Vec<(String, u64)> = Vec::new();
    for _ in 0..h.list(10)? {
        let name = h.name().ok_or_else(cut)?;
        let n = h.count().ok_or_else(cut)?;
        dims.push((name, n));
        if dims.len() > NODE_CAP {
            return Err("too many dimensions".to_string());
        }
    }
    let globals = h.attrs()?;
    let mut vars = Vec::new();
    for _ in 0..h.list(11)? {
        let name = h.name().ok_or_else(cut)?;
        let rank = h.count().ok_or_else(cut)?;
        if rank > 1024 {
            return Err(format!("a variable of {rank} dimensions"));
        }
        let ids: Vec<u64> = (0..rank).map(|_| h.count()).collect::<Option<_>>().ok_or_else(cut)?;
        let attrs = h.attrs()?;
        let k = h.r.be32().ok_or_else(cut)?;
        let _size = h.count().ok_or_else(cut)?;
        let begin = if version == 1 { h.r.be32().map(u64::from) } else { h.r.be64() }.ok_or_else(cut)?;
        if vars.len() < NODE_CAP {
            vars.push(Var { name, dims: ids, attrs, kind: k, begin });
        }
    }

    let mut nodes = Vec::new();
    let attr_nodes = |nodes: &mut Vec<Node>, depth: usize, attrs: &[(String, Values)]| {
        for (name, v) in attrs {
            let ty = kind(v.kind).map_or("?", |k| k.0);
            let what = if v.kind == 2 || v.count == 1 { String::new() } else { format!("  ({ty} · {})", v.count) };
            nodes.push(Node::new(depth, format!("@{name}"), format!("{}{what}", shown(v))));
        }
    };
    attr_nodes(&mut nodes, 0, &globals);
    if !dims.is_empty() {
        nodes.push(Node::new(0, "dimensions", dims.len().to_string()));
        for (name, n) in &dims {
            let value = if *n == 0 {
                if streaming {
                    "unlimited (records still being written)".to_string()
                } else {
                    format!("unlimited (now {records})")
                }
            } else {
                n.to_string()
            };
            nodes.push(Node::new(1, name.clone(), value));
        }
    }
    for v in &vars {
        let ty = kind(v.kind);
        let sizes: Option<Vec<(String, u64, bool)>> = v
            .dims
            .iter()
            .map(|id| {
                dims.get(usize::try_from(*id).ok()?)
                    .map(|(n, len)| (n.clone(), if *len == 0 { records } else { *len }, *len == 0))
            })
            .collect();
        let Some(sizes) = sizes else {
            nodes.push(Node::new(0, v.name.clone(), "a dimension that is not in the file"));
            continue;
        };
        let shape = if sizes.is_empty() {
            "scalar".to_string()
        } else {
            sizes.iter().map(|(n, len, _)| format!("{n} = {len}")).collect::<Vec<_>>().join(" × ")
        };
        nodes.push(Node::new(0, v.name.clone(), format!("{} · {shape}", ty.map_or("?", |t| t.0))));
        attr_nodes(&mut nodes, 1, &v.attrs);
        let Some((_, size)) = ty else { continue };
        let known = !(streaming && sizes.iter().any(|s| s.2));
        let total = sizes.iter().fold(1u64, |a, s| a.saturating_mul(s.1));
        // A record variable's first record is whole at its start; a
        // character variable shows its first row as text.
        let row = sizes.last().map_or(1, |s| s.1);
        let want = if v.kind == 2 { row.min(TEXT_CAP as u64) } else { (PEEK as u64).min(total) };
        let first = sizes.iter().skip(1).fold(1u64, |a, s| a.saturating_mul(s.1));
        let want = if sizes.first().is_some_and(|s| s.2) { want.min(first) } else { want };
        if !known || total == 0 || want == 0 {
            continue;
        }
        let bytes = (want as usize).saturating_mul(size);
        match input.at(v.begin, bytes) {
            Some(data) => {
                let vals = Values { kind: v.kind, count: total, data };
                nodes.push(Node::new(1, if total == 1 { "value" } else { "values" }, shown(&vals)));
            }
            None => nodes.push(Node::new(1, "values", "past the end of the file")),
        }
    }
    let total = nodes.len();
    nodes.truncate(NODE_CAP);
    let name = match version {
        1 => "classic",
        2 => "64-bit offset",
        _ => "CDF-5",
    };
    let mut view = View::new(Body::Tree { nodes })
        .summary(format!(
            "{}, {}",
            util::counted(vars.len(), "variable", "variables"),
            util::counted(dims.len(), "dimension", "dimensions")
        ))
        .meta("version", name);
    if dims.iter().any(|d| d.1 == 0) && !streaming {
        view = view.meta("records", records.to_string());
    }
    if total > NODE_CAP {
        view = view.note(format!("{total} entries: the first {NODE_CAP} are shown"));
    }
    if let Some(note) = input.cut_note() {
        view = view.note(note);
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(s: &str) -> Vec<u8> {
        let mut out = (s.len() as u32).to_be_bytes().to_vec();
        out.extend(s.as_bytes());
        out.resize(out.len() + (s.len().wrapping_neg() & 3), 0);
        out
    }

    /// A classic file: a record dimension `time` (2 records) and `x` = 3,
    /// a global text attribute, and an int variable `v(x)`.
    fn sample() -> Vec<u8> {
        let mut b = b"CDF\x01".to_vec();
        b.extend(2u32.to_be_bytes());
        b.extend([0, 0, 0, 10, 0, 0, 0, 2]);
        b.extend(name("time"));
        b.extend(0u32.to_be_bytes());
        b.extend(name("x"));
        b.extend(3u32.to_be_bytes());
        b.extend([0, 0, 0, 12, 0, 0, 0, 1]);
        b.extend(name("title"));
        b.extend([0, 0, 0, 2, 0, 0, 0, 5]);
        b.extend(b"hello\0\0\0");
        b.extend([0, 0, 0, 11, 0, 0, 0, 1]);
        b.extend(name("v"));
        b.extend([0, 0, 0, 1, 0, 0, 0, 1]);
        b.extend([0, 0, 0, 12, 0, 0, 0, 1]);
        b.extend(name("scale"));
        b.extend([0, 0, 0, 6, 0, 0, 0, 1]);
        b.extend(0.5f64.to_be_bytes());
        b.extend([0, 0, 0, 4, 0, 0, 0, 12]);
        let begin = b.len() as u32 + 4;
        b.extend(begin.to_be_bytes());
        for v in [7i32, -8, 9] {
            b.extend(v.to_be_bytes());
        }
        b
    }

    #[test]
    fn a_classic_file_is_its_dimensions_attributes_and_variables() {
        let b = sample();
        assert_eq!(crate::detect::detect_name(&b, "x.nc").format.id, "hdf5");
        let v = tree(&Input::of("x.nc", &b)).unwrap();
        assert_eq!(v.summary, "1 variable, 2 dimensions");
        let Body::Tree { nodes } = v.body else { panic!() };
        let got: Vec<(usize, &str, &str)> =
            nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect();
        assert_eq!(
            got,
            [
                (0, "@title", "hello"),
                (0, "dimensions", "2"),
                (1, "time", "unlimited (now 2)"),
                (1, "x", "3"),
                (0, "v", "int · x = 3"),
                (1, "@scale", "0.5"),
                (1, "values", "7, -8, 9"),
            ]
        );
    }

    #[test]
    fn the_newer_versions_are_told_by_their_own_bytes() {
        let mut b = b"CDF\x02\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec();
        assert_eq!(magic(&b).map(|h| h.0), Some("netcdf"));
        assert_eq!(tree(&Input::of("x.nc", &b)).unwrap().summary, "0 variables, 0 dimensions");
        b[3] = 5;
        b.extend([0; 16]);
        assert_eq!(tree(&Input::of("x.nc", &b)).unwrap().summary, "0 variables, 0 dimensions");
        assert_eq!(magic(b"CDF\x02 is not a header"), None);
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        let b = sample();
        for end in 0..b.len() {
            let _ = tree(&Input::of("x.nc", &b[..end]));
        }
        for at in 4..b.len() {
            let mut m = b.clone();
            m[at] = 0xff;
            let _ = tree(&Input::of("x.nc", &m));
        }
    }
}
