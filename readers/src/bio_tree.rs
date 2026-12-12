//! Phylogenetic trees in Newick notation: the first tree as a tree of
//! its clades and leaves with their branch lengths, and what the file's
//! trees add up to.

use crate::plot::num;
use crate::schema::{Body, Doc, Node};
use crate::sci::Src;

/// The most nodes one tree is read to, and the most the window is sent.
const NODE_CAP: usize = 2_000_000;
const SHOWN: usize = 20_000;

/// One node of a tree being read.
#[derive(Default)]
struct Clade {
    name: String,
    length: Option<f64>,
    children: Vec<usize>,
}

/// One tree from `s` at `*i`: its nodes (the root first) — `None` when
/// the text there is no tree. `*i` moves past the tree's `;`.
fn tree(s: &[u8], i: &mut usize) -> Option<Vec<Clade>> {
    let mut nodes = vec![Clade::default()];
    // The path from the root to the node being read.
    let mut path = vec![0usize];
    let mut opened = false;
    while let Some(&c) = s.get(*i) {
        match c {
            b';' => {
                *i += 1;
                return (opened || !nodes[0].name.is_empty()).then_some(nodes);
            }
            b'[' => *i += s[*i..].iter().position(|c| *c == b']')?,
            b'(' | b',' => {
                if c == b',' && path.len() < 2 {
                    return None;
                }
                if c == b',' {
                    path.pop();
                }
                opened = true;
                if nodes.len() >= NODE_CAP {
                    return None;
                }
                let parent = *path.last()?;
                nodes.push(Clade::default());
                let id = nodes.len() - 1;
                nodes[parent].children.push(id);
                path.push(id);
            }
            b')' => {
                path.pop();
                if path.is_empty() {
                    return None;
                }
            }
            b':' => {
                let start = *i + 1;
                let end = start
                    + s[start..]
                        .iter()
                        .position(|c| !(c.is_ascii_digit() || matches!(c, b'.' | b'-' | b'+' | b'e' | b'E')))
                        .unwrap_or(s.len() - start);
                nodes[*path.last()?].length = std::str::from_utf8(&s[start..end]).ok()?.parse().ok();
                *i = end;
                continue;
            }
            c if c.is_ascii_whitespace() => {}
            b'\'' => {
                // A quoted name: `''` inside it is one quote.
                let start = *i + 1;
                let mut end = start;
                while let Some(p) = s[end..].iter().position(|c| *c == b'\'') {
                    end += p;
                    if s.get(end + 1) == Some(&b'\'') {
                        end += 2;
                    } else {
                        break;
                    }
                }
                nodes[*path.last()?].name = String::from_utf8_lossy(s.get(start..end)?).replace("''", "'");
                *i = end;
            }
            _ => {
                let start = *i;
                while s.get(*i).is_some_and(|c| {
                    !matches!(c, b'(' | b')' | b',' | b':' | b';' | b'[' | b'\'') && !c.is_ascii_whitespace()
                }) {
                    *i += 1;
                }
                nodes[*path.last()?].name = String::from_utf8_lossy(&s[start..*i]).replace('_', " ");
                continue;
            }
        }
        *i += 1;
    }
    None
}

/// Whether `text` opens with a whole Newick tree.
pub(crate) fn parses(text: &str) -> bool {
    tree(text.as_bytes(), &mut 0).is_some()
}

/// Newick: one tree a `;`.
pub(crate) fn newick(mut doc: Doc, src: &Src) -> Doc {
    let s = src.bytes;
    let (mut i, mut trees, mut first) = (0usize, 0usize, None);
    while i < s.len() {
        match tree(s, &mut i) {
            Some(t) => {
                trees += 1;
                first.get_or_insert(t);
            }
            None => break,
        }
        while s.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
    }
    let Some(t) = first else { return crate::bio::empty(doc, "tree it can read") };
    let leaves = t.iter().filter(|n| n.children.is_empty()).count();
    let length: f64 = t.iter().filter_map(|n| n.length).sum();
    // The tree in the order it is written, each node under its parent.
    let mut out = Vec::new();
    let (mut stack, mut deepest) = (vec![(0usize, 0usize)], 0usize);
    while let Some((id, depth)) = stack.pop() {
        deepest = deepest.max(depth);
        let n = &t[id];
        if out.len() < SHOWN {
            let label = match (n.name.is_empty(), n.children.len()) {
                (false, _) => n.name.clone(),
                (true, 0) => "(unnamed)".to_string(),
                (true, k) if id == 0 => format!("root · {k} branches"),
                (true, k) => format!("clade · {k} branches"),
            };
            out.push(Node::new(depth, label, n.length.map(num).unwrap_or_default()));
        }
        stack.extend(n.children.iter().rev().map(|c| (*c, depth + 1)));
    }
    doc = doc
        .meta("trees", trees.to_string())
        .meta("leaves", leaves.to_string())
        .meta("inner nodes", (t.len() - leaves).to_string())
        .meta("depth", deepest.to_string());
    if length > 0.0 {
        doc = doc.meta("tree length", num(length));
    }
    if trees > 1 {
        doc = doc.note(format!("the first of its {trees} trees is shown"));
    }
    if t.len() > SHOWN {
        doc = doc.note(format!("the first {SHOWN} of {} nodes are shown", t.len()));
    }
    if i < s.len() && !s[i..].iter().all(u8::is_ascii_whitespace) {
        doc = doc.note("what follows its last whole tree is not Newick");
    }
    doc.summary = format!("{} · {leaves} leaves", doc.summary);
    doc.body(Body::Tree { nodes: out })
}

#[cfg(test)]
mod tests {
    use crate::schema::Body;
    use crate::sci::lab::{id, meta, open};

    #[test]
    fn a_newick_tree_is_its_clades_and_leaves() {
        let text = "((Homo_sapiens:0.1,'Pan troglodytes':0.2)Hominini:0.3,[a comment]Gorilla:0.5);\n(A,B);\n";
        let doc = open("apes.nwk", text);
        assert_eq!(doc.format, "newick");
        assert_eq!(
            (meta(&doc, "trees"), meta(&doc, "leaves"), meta(&doc, "inner nodes"), meta(&doc, "depth")),
            ("2", "3", "2", "2")
        );
        assert_eq!(meta(&doc, "tree length"), "1.1");
        let Body::Tree { nodes } = &doc.body else { panic!("a tree") };
        let rows: Vec<(usize, &str, &str)> =
            nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect();
        assert_eq!(
            rows,
            [
                (0, "root · 2 branches", ""),
                (1, "Hominini", "0.3"),
                (2, "Homo sapiens", "0.1"),
                (2, "Pan troglodytes", "0.2"),
                (1, "Gorilla", "0.5")
            ]
        );
        assert_eq!(id("apes.txt", text), "newick");
        assert_eq!(id("list.txt", "(see below), and more;\n"), "txt");
    }

    #[test]
    fn broken_and_deep_trees_hold() {
        for bad in ["(", "(A,B", "(A,B))", ",;", "('open", ""] {
            assert!(matches!(open("bad.nwk", bad).body, Body::None), "{bad}");
        }
        // A million nested clades are read without a deep stack.
        let deep = format!("{}A{};", "(".repeat(200_000), ")".repeat(200_000));
        let doc = open("deep.nwk", &deep);
        assert_eq!(meta(&doc, "depth"), "200000");
    }
}
