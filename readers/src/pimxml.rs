//! A small XML reader for the personal-data formats written in it
//! (statements, contacts, calendars, message backups, bookmarks):
//! elements, attributes, text and CDATA. No DTD is read and no entity is
//! defined, so nothing expands; depth and node count are bounded.

use crate::letter::entities;

/// One piece of a document, in file order.
#[derive(Debug, PartialEq)]
pub enum Ev<'a> {
    /// An opening tag: its name without a namespace prefix, its raw
    /// attributes (see [`attrs`]), and whether it closes itself.
    Open(&'a str, &'a str, bool),
    Close(&'a str),
    Text(String),
}

/// The pieces of `text`, pulled one at a time: a file of any size costs
/// one tag at a time.
pub struct Pull<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Pull<'a> {
    pub fn new(s: &'a str) -> Self {
        Self { s, i: 0 }
    }
}

/// A name without its namespace prefix.
pub fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

impl<'a> Iterator for Pull<'a> {
    type Item = Ev<'a>;

    fn next(&mut self) -> Option<Ev<'a>> {
        loop {
            let rest = self.s.get(self.i..).filter(|r| !r.is_empty())?;
            if !rest.starts_with('<') {
                let end = rest.find('<').unwrap_or(rest.len());
                self.i += end;
                if rest[..end].trim().is_empty() {
                    continue;
                }
                return Some(Ev::Text(entities(&rest[..end])));
            }
            if let Some(body) = rest.strip_prefix("<![CDATA[") {
                let end = body.find("]]>").unwrap_or(body.len());
                self.i += 9 + end + 3;
                return Some(Ev::Text(body[..end].to_string()));
            }
            if rest.starts_with("<!--") {
                self.i += rest.find("-->").map_or(rest.len(), |p| p + 3);
                continue;
            }
            if rest.starts_with("<?") {
                self.i += rest.find("?>").map_or(rest.len(), |p| p + 2);
                continue;
            }
            if rest.starts_with("<!") {
                // A DOCTYPE, with or without an internal subset: skipped whole.
                let mut depth = 0i32;
                let end = rest.char_indices().find(|(_, c)| {
                    match c {
                        '[' => depth += 1,
                        ']' => depth -= 1,
                        _ => {}
                    }
                    *c == '>' && depth <= 0
                });
                self.i += end.map_or(rest.len(), |(p, _)| p + 1);
                continue;
            }
            // A tag: its `>` outside any quoted value.
            let mut quote = '\0';
            let end = rest.char_indices().find(|(_, c)| {
                if quote != '\0' {
                    if *c == quote {
                        quote = '\0';
                    }
                    false
                } else if matches!(c, '"' | '\'') {
                    quote = *c;
                    false
                } else {
                    *c == '>'
                }
            });
            let Some((end, _)) = end else {
                self.i = self.s.len();
                return None;
            };
            self.i += end + 1;
            let tag = &rest[1..end];
            if let Some(name) = tag.strip_prefix('/') {
                return Some(Ev::Close(local(name.trim())));
            }
            let (tag, empty) = match tag.strip_suffix('/') {
                Some(t) => (t, true),
                None => (tag, false),
            };
            let name_end = tag.find(char::is_whitespace).unwrap_or(tag.len());
            return Some(Ev::Open(local(&tag[..name_end]), &tag[name_end..], empty));
        }
    }
}

/// A tag's attributes, as written (`name`, value with references read).
pub fn attrs(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = raw.trim_start();
    while let Some(eq) = rest.find('=') {
        let name = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let Some(q) = after.chars().next().filter(|c| matches!(c, '"' | '\'')) else { break };
        let Some(end) = after[1..].find(q) else { break };
        out.push((name.to_string(), entities(&after[1..1 + end])));
        rest = after[end + 2..].trim_start();
    }
    out
}

/// The value of the attribute `name` in a tag's raw attributes.
pub fn attr(raw: &str, name: &str) -> Option<String> {
    attrs(raw).into_iter().find(|(k, _)| k == name).map(|(_, v)| v)
}

/// One element: its name without a prefix, its attributes as written,
/// its own text (pieces around children joined) and its children.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct El {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub text: String,
    pub kids: Vec<El>,
}

/// The deepest nest kept, and the most elements: past either the rest of
/// the document is left out, never the reader's memory spent.
const DEPTH: usize = 96;
pub const NODES: usize = 500_000;

/// The document's root element with everything under it (within the
/// bounds), or `None` when the text holds no element.
pub fn parse(text: &str) -> Option<El> {
    let mut stack: Vec<El> = Vec::new();
    let mut root = None;
    let (mut nodes, mut skipped) = (0usize, 0usize);
    let close = |stack: &mut Vec<El>, root: &mut Option<El>| {
        if let Some(el) = stack.pop() {
            match stack.last_mut() {
                Some(parent) => parent.kids.push(el),
                None => *root = root.take().or(Some(el)),
            }
        }
    };
    for ev in Pull::new(text) {
        match ev {
            Ev::Open(name, raw, empty) => {
                if skipped > 0 || stack.len() >= DEPTH || nodes >= NODES {
                    skipped += usize::from(!empty);
                    continue;
                }
                nodes += 1;
                stack.push(El { name: name.to_string(), attrs: attrs(raw), ..El::default() });
                if empty {
                    close(&mut stack, &mut root);
                }
            }
            Ev::Close(_) if skipped > 0 => skipped -= 1,
            Ev::Close(_) => close(&mut stack, &mut root),
            Ev::Text(t) => {
                if let (0, Some(top)) = (skipped, stack.last_mut()) {
                    top.text.push_str(&t);
                }
            }
        }
    }
    // A document cut short still gives what it held.
    while !stack.is_empty() {
        close(&mut stack, &mut root);
    }
    root
}

impl El {
    /// The attribute `name`, or `""`.
    pub fn attr(&self, name: &str) -> &str {
        self.attrs.iter().find(|(k, _)| k == name || local(k) == name).map_or("", |(_, v)| v.as_str())
    }

    /// The first child named `name`.
    pub fn kid(&self, name: &str) -> Option<&El> {
        self.kids.iter().find(|k| k.name == name)
    }

    /// Every child named `name`.
    pub fn named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a El> {
        self.kids.iter().filter(move |k| k.name == name)
    }

    /// The element at `a/b/c` under this one (first child each step).
    pub fn at(&self, path: &str) -> Option<&El> {
        path.split('/').try_fold(self, |el, name| el.kid(name))
    }

    /// The trimmed text of the element at `path`, or `""`.
    pub fn t(&self, path: &str) -> &str {
        self.at(path).map_or("", |e| e.text.trim())
    }

    /// Every element named `name` at any depth under this one.
    pub fn all<'a>(&'a self, name: &str, out: &mut Vec<&'a El>) {
        for k in &self.kids {
            if k.name == name {
                out.push(k);
            }
            k.all(name, out);
        }
    }

    /// All the text under this element, in order.
    pub fn deep_text(&self) -> String {
        let mut out = self.text.clone();
        for k in &self.kids {
            out.push_str(&k.deep_text());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_is_read_as_its_elements() {
        let x = "<?xml version=\"1.0\"?><!DOCTYPE a [<!ENTITY e \"boom\">]><!-- c --><ns:a xmlns:ns=\"urn:x\" id='1'>\
                 <b k=\"a &amp; b\">one &lt; two</b><b/><c><![CDATA[<raw>]]></c>tail</ns:a>";
        let root = parse(x).unwrap();
        assert_eq!((root.name.as_str(), root.attr("id"), root.attr("xmlns:ns")), ("a", "1", "urn:x"));
        assert_eq!(root.named("b").count(), 2);
        assert_eq!((root.t("b"), root.kid("b").unwrap().attr("k")), ("one < two", "a & b"));
        assert_eq!((root.t("c"), root.text.as_str()), ("<raw>", "tail"));
        assert_eq!(attr(" a=\"1\" b='x>y'", "b").as_deref(), Some("x>y"));
    }

    /// A nest past the depth cap, an undefined entity and a cut document
    /// all read without a panic and without the stack.
    #[test]
    fn hostile_documents_are_bounded() {
        let deep = "<a>".repeat(100_000);
        let root = parse(&deep).unwrap();
        let mut depth = 0;
        let mut el = &root;
        while let Some(k) = el.kids.first() {
            el = k;
            depth += 1;
        }
        assert_eq!(depth, DEPTH - 1);
        assert_eq!(parse("<a>&e; &#x41;</a>").unwrap().text, "&e; A");
        assert_eq!(parse("<a><b>cut").unwrap().t("b"), "cut");
        assert!(parse("no markup").is_none());
        assert!(parse("<a b=\"never closed").is_none());
    }
}
