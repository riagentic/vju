//! Configuration languages and system records as their tree or table:
//! RON, KDL, HOCON, CSON, Java properties, Windows registry exports,
//! hives and policy files, web server access logs, system logs, GNU
//! recfiles.
//!
//! Each is parsed, never evaluated: a HOCON `include` is shown, not
//! followed; a substitution stays the reference it is written as.

use crate::dkit::{self, Answer, DEPTH, Input, NODE_CAP, ROW_CAP, Rd, Val, View};
use crate::schema::{Body, Node};
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] =
    &["ron", "kdl", "hocon", "cson", "properties", "reg", "regf", "regpol", "accesslog", "syslog", "rec"];

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    let found = match id {
        "ron" => ron_view(input),
        "kdl" => kdl_view(input),
        "hocon" => hocon_view(input),
        "cson" => cson_view(input),
        "properties" => properties_view(input),
        "reg" => reg_view(input),
        "regf" => regf_view(input),
        "regpol" => regpol_view(input),
        "accesslog" => accesslog_view(input),
        "syslog" => syslog_view(input),
        "rec" => rec_view(input),
        _ => return None,
    };
    Some(found.map(|v| match input.cut_note() {
        Some(note) => v.note(note),
        None => v,
    }))
}

/// By signature, when no core signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(b"PReg\x01\x00\x00\x00") {
        return Some(("regpol", "Registry policy header"));
    }
    // A hive: its header's versions, its root inside its bins, and the
    // first bin where the header ends.
    if head.starts_with(b"regf") && head.get(4096..4100) == Some(b"hbin") {
        let le = |at: usize| Rd::at(head, at).le32();
        let plausible = le(20) == Some(1)
            && matches!(le(24), Some(2..=6))
            && le(36).zip(le(40)).is_some_and(|(root, bins)| root < bins);
        if plausible {
            return Some(("regf", "Registry hive header"));
        }
    }
    None
}

/// A closer look at what the core named `id`: a registry export behind
/// its byte order mark, which the core calls plain text.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    // RON's extensions line opens like an interpreter line.
    if id == "shell" && head.starts_with(b"#![enable(") {
        return Some(("ron", "RON extensions line"));
    }
    if id != "txt" {
        return None;
    }
    let (first, _) = util::decode(&head[..head.len().min(256) & !1]);
    reg_version(&first).map(|_| ("reg", "Registry export header"))
}

/// A ZIP the core could not name, by its members.
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text with no core lead; `true` marks a weak one.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    if reg_version(text).is_some() {
        return Some((("reg", "Registry export header"), false));
    }
    if text.starts_with("%rec:") {
        return Some((("rec", "a recfile's record descriptor"), false));
    }
    // A log: its first lines, three at least, all of one shape.
    let lines: Vec<&str> = text.lines().take(3).collect();
    if lines.len() >= 3 {
        if lines.iter().all(|l| clf(l).is_some()) {
            return Some((("accesslog", "Common Log Format lines"), false));
        }
        let shape = sys(lines[0]).map(|s| s.0);
        if shape.is_some() && lines.iter().all(|l| sys(l).map(|s| s.0) == shape) {
            return Some((("syslog", "syslog lines"), false));
        }
    }
    None
}

/// The file's text in its own encoding; bytes that are no text are
/// refused as not `what`.
fn text_of(input: &Input, what: &str) -> Result<(String, &'static str), String> {
    let b = input.head;
    let wide = b.starts_with(b"\xff\xfe") || b.starts_with(b"\xfe\xff");
    if !wide && b.iter().take(4096).any(|c| *c == 0) {
        return Err(format!("not {what}: its bytes are no text"));
    }
    Ok(util::decode(b))
}

/// The tree of a decoded value, its entries counted.
fn tree_of(v: &Val) -> View {
    let (nodes, total) = dkit::nodes(v);
    let view = View::new(Body::Tree { nodes }).summary(util::counted(total, "entry", "entries"));
    if total > NODE_CAP { view.note(format!("{total} entries: the first {NODE_CAP} are shown")) } else { view }
}

/// A tree written row by row: the rows kept (at most [`NODE_CAP`]) and
/// how many there are.
#[derive(Default)]
struct Out {
    nodes: Vec<Node>,
    total: usize,
    /// Count only: a walk that measures before it is made.
    dry: bool,
}

impl Out {
    fn push(&mut self, depth: usize, label: impl Into<String>, value: impl Into<String>) {
        self.total += 1;
        if !self.dry && self.nodes.len() < NODE_CAP {
            self.nodes.push(Node::new(depth, label, value));
        }
    }

    fn view(self) -> View {
        let total = self.total;
        let view = View::new(Body::Tree { nodes: self.nodes });
        if total > NODE_CAP { view.note(format!("{total} entries: the first {NODE_CAP} are shown")) } else { view }
    }
}

/// A cursor over text, for the parsers below.
struct P<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> P<'a> {
    fn new(s: &'a str) -> Self {
        Self { s, i: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn eof(&self) -> bool {
        self.i >= self.s.len()
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, t: &str) -> bool {
        let hit = self.rest().starts_with(t);
        if hit {
            self.i += t.len();
        }
        hit
    }

    fn take_while(&mut self, f: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let n = rest.find(|c| !f(c)).unwrap_or(rest.len());
        self.i += n;
        &rest[..n]
    }

    /// Characters since the line's start.
    fn col(&self) -> usize {
        let before = &self.s[..self.i];
        before[before.rfind('\n').map_or(0, |n| n + 1)..].chars().count()
    }

    fn fail(&self, why: &str) -> String {
        format!("{why} at line {}", self.s[..self.i.min(self.s.len())].matches('\n').count() + 1)
    }

    /// Past a `/* … */` comment whose opener is consumed; they nest.
    fn block_comment(&mut self) -> Result<(), String> {
        let mut depth = 1usize;
        while depth > 0 {
            if self.eat("/*") {
                depth += 1;
            } else if self.eat("*/") {
                depth -= 1;
            } else if self.bump().is_none() {
                return Err(self.fail("a comment is not closed"));
            }
        }
        Ok(())
    }

    /// A string up to its closing `quote` (the opener is consumed), its
    /// escapes decoded.
    fn quoted(&mut self, quote: char, kdl: bool) -> Result<String, String> {
        let rest = self.rest();
        let end = quote_end(rest, quote).ok_or_else(|| self.fail("a string is not closed"))?;
        self.i += end + quote.len_utf8();
        Ok(unescape(&rest[..end], kdl))
    }

    /// The body of a string closed by `end` (the opener is consumed).
    fn until(&mut self, end: &str) -> Result<&'a str, String> {
        let rest = self.rest();
        let n = rest.find(end).ok_or_else(|| self.fail("a string is not closed"))?;
        self.i += n + end.len();
        Ok(&rest[..n])
    }
}

/// Where the unescaped `quote` that closes a string is.
fn quote_end(s: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return Some(i);
        }
    }
    None
}

/// A string's backslash escapes decoded: the common letters, `\uXXXX`,
/// `\u{…}`, `\xXX`, a line's end joined; any other escaped character is
/// itself. KDL adds `\s` and swallows the white space after a backslash.
fn unescape(raw: &str, kdl: bool) -> String {
    if !raw.contains('\\') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let hex = |digits: String| u32::from_str_radix(&digits, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}');
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('0') => out.push('\0'),
            Some('s') if kdl => out.push(' '),
            Some('u') if chars.peek() == Some(&'{') => {
                chars.next();
                let mut digits = String::new();
                for d in chars.by_ref().take(8) {
                    if d == '}' {
                        break;
                    }
                    digits.push(d);
                }
                out.push(hex(digits));
            }
            Some('u') => out.push(hex(chars.by_ref().take(4).collect())),
            Some('x') => out.push(hex(chars.by_ref().take(2).collect())),
            Some(w) if w == '\n' || w == '\r' || (kdl && w.is_whitespace()) => {
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// A block string's lines without the indent they share, and without the
/// line breaks next to its quotes.
fn dedent(body: &str) -> String {
    let body = body.strip_prefix("\r\n").or_else(|| body.strip_prefix('\n')).unwrap_or(body);
    let indent =
        body.lines().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let lines: Vec<&str> = body.lines().map(|l| l.get(indent..).unwrap_or(l.trim_start())).collect();
    let mut out = lines.join("\n");
    if body.lines().last().is_some_and(|l| l.trim().is_empty()) {
        out.truncate(out.trim_end().len());
    }
    out
}

/// A number as its value when it is a plain one, else as written (hex,
/// underscores, a suffix).
fn number(t: &str) -> Option<Val> {
    if !t.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
        || !t.contains(|c: char| c.is_ascii_digit())
    {
        return None;
    }
    if let Ok(n) = t.parse::<i128>() {
        return Some(Val::Int(n));
    }
    match t.parse::<f64>() {
        Ok(f) if f.is_finite() => Some(Val::Float(f)),
        _ => Some(Val::Raw(t.to_string())),
    }
}

// ---- RON ----

fn ron_view(input: &Input) -> Result<View, String> {
    let (text, _) = text_of(input, "RON")?;
    let (v, extensions) = ron::parse(&text).map_err(|e| format!("not RON: {e}"))?;
    if matches!(v, Val::Raw(_)) {
        return Err("not RON: a bare word".into());
    }
    let mut view = tree_of(&v);
    if let Val::Tag(name, _) = &v {
        view = view.meta("root", name.clone());
    }
    if !extensions.is_empty() {
        view = view.meta("extensions", extensions.join(", "));
    }
    Ok(view)
}

/// Rusty Object Notation: structs, tuples, variants, maps, lists.
mod ron {
    use super::{DEPTH, P, Val, number};

    pub fn parse(text: &str) -> Result<(Val, Vec<String>), String> {
        let mut p = P::new(text.trim_start_matches('\u{feff}'));
        let mut extensions = Vec::new();
        loop {
            ws(&mut p)?;
            if !p.eat("#![") {
                break;
            }
            extensions.push(p.take_while(|c| c != ']').trim().to_string());
            p.eat("]");
        }
        let v = value(&mut p, 0)?;
        ws(&mut p)?;
        if p.eof() { Ok((v, extensions)) } else { Err(p.fail("something after the value")) }
    }

    /// Past white space and comments.
    fn ws(p: &mut P) -> Result<(), String> {
        loop {
            p.take_while(char::is_whitespace);
            if p.rest().starts_with("//") {
                p.take_while(|c| c != '\n');
            } else if p.eat("/*") {
                p.block_comment()?;
            } else {
                return Ok(());
            }
        }
    }

    fn ident<'a>(p: &mut P<'a>) -> &'a str {
        p.eat("r#");
        p.take_while(|c| c.is_alphanumeric() || c == '_')
    }

    fn expect(p: &mut P, t: &str, why: &str) -> Result<(), String> {
        if p.eat(t) { Ok(()) } else { Err(p.fail(why)) }
    }

    fn value(p: &mut P, depth: usize) -> Result<Val, String> {
        if depth > DEPTH {
            return Err(p.fail("nested too deep"));
        }
        ws(p)?;
        let rest = p.rest();
        match p.peek() {
            None => Err(p.fail("a value is missing")),
            Some('(') => {
                p.bump();
                parens(p, depth)
            }
            Some('[') => {
                p.bump();
                let mut items = Vec::new();
                loop {
                    ws(p)?;
                    if p.eat("]") {
                        return Ok(Val::List(items));
                    }
                    items.push(value(p, depth + 1)?);
                    ws(p)?;
                    if !p.eat(",") {
                        expect(p, "]", "a list is not closed")?;
                        return Ok(Val::List(items));
                    }
                }
            }
            Some('{') => {
                p.bump();
                let mut pairs = Vec::new();
                loop {
                    ws(p)?;
                    if p.eat("}") {
                        return Ok(Val::Map(pairs));
                    }
                    let k = value(p, depth + 1)?;
                    ws(p)?;
                    expect(p, ":", "a map key has no `:`")?;
                    pairs.push((k, value(p, depth + 1)?));
                    ws(p)?;
                    if !p.eat(",") {
                        expect(p, "}", "a map is not closed")?;
                        return Ok(Val::Map(pairs));
                    }
                }
            }
            Some('"') => {
                p.bump();
                p.quoted('"', false).map(Val::Str)
            }
            Some('\'') => {
                p.bump();
                p.quoted('\'', false).map(Val::Str)
            }
            Some(c) if c.is_ascii_digit() || matches!(c, '-' | '+' | '.') => {
                let t = p.take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-' | '+'));
                Ok(number(t).unwrap_or_else(|| Val::Raw(t.to_string())))
            }
            Some(_) => {
                // A raw string `r#"…"#`, a byte string `b"…"`, else a name.
                let hashes = rest.bytes().skip(1).take_while(|b| *b == b'#').count();
                if rest.starts_with('r') && rest[1 + hashes..].starts_with('"') {
                    p.i += 2 + hashes;
                    let end = format!("\"{}", "#".repeat(hashes));
                    return p.until(&end).map(Val::str);
                }
                if p.eat("b\"") {
                    return p.quoted('"', false).map(|s| Val::tag("bytes", Val::Str(s)));
                }
                let name = ident(p);
                if name.is_empty() {
                    return Err(p.fail("an unexpected character"));
                }
                let at = p.i;
                ws(p)?;
                if p.eat("(") {
                    return Ok(match parens(p, depth)? {
                        Val::List(items) if items.is_empty() => Val::Raw(format!("{name}()")),
                        Val::List(mut items) if items.len() == 1 => Val::tag(name, items.remove(0)),
                        inner => Val::tag(name, inner),
                    });
                }
                p.i = at;
                Ok(match name {
                    "true" => Val::Bool(true),
                    "false" => Val::Bool(false),
                    _ => Val::Raw(name.to_string()),
                })
            }
        }
    }

    /// What `( … )` holds, its opener consumed: named fields make a map,
    /// bare values a tuple.
    fn parens(p: &mut P, depth: usize) -> Result<Val, String> {
        ws(p)?;
        let at = p.i;
        let name = ident(p);
        ws(p)?;
        let fields = !name.is_empty() && p.rest().starts_with(':') && !p.rest().starts_with("::");
        p.i = at;
        let mut pairs = Vec::new();
        let mut items = Vec::new();
        loop {
            ws(p)?;
            if p.eat(")") {
                break;
            }
            if fields {
                let name = ident(p);
                if name.is_empty() {
                    return Err(p.fail("a field name is missing"));
                }
                ws(p)?;
                expect(p, ":", "a field has no `:`")?;
                pairs.push((Val::str(name), value(p, depth + 1)?));
            } else {
                items.push(value(p, depth + 1)?);
            }
            ws(p)?;
            if !p.eat(",") {
                expect(p, ")", "a `(` is not closed")?;
                break;
            }
        }
        Ok(if fields { Val::Map(pairs) } else { Val::List(items) })
    }
}

// ---- KDL ----

fn kdl_view(input: &Input) -> Result<View, String> {
    let (text, _) = text_of(input, "KDL")?;
    let doc = kdl::parse(&text).map_err(|e| format!("not KDL: {e}"))?;
    let mut out = Out::default();
    for n in &doc.nodes {
        kdl::emit(n, 0, &mut out);
    }
    let mut view = out.view().summary(util::counted(doc.count, "node", "nodes")).meta("nodes", doc.count.to_string());
    if doc.skipped > 0 {
        view = view.meta("commented out (/-)", doc.skipped.to_string());
    }
    if doc.cut {
        view = view.note(format!("more than {} nodes: the rest is not parsed", kdl::LIMIT));
    }
    Ok(view)
}

/// KDL, versions 1 and 2: nodes with arguments, properties and children.
mod kdl {
    use super::{DEPTH, Out, P, dedent, unescape};

    /// The most nodes one document keeps.
    pub const LIMIT: usize = 200_000;

    #[derive(Default)]
    pub struct KNode {
        name: String,
        args: Vec<String>,
        props: Vec<(String, String)>,
        kids: Vec<KNode>,
    }

    #[derive(Default)]
    pub struct Doc {
        pub nodes: Vec<KNode>,
        /// Nodes, arguments and blocks behind a `/-`.
        pub skipped: usize,
        pub count: usize,
        pub cut: bool,
    }

    pub fn parse(text: &str) -> Result<Doc, String> {
        let mut p = P::new(text.trim_start_matches('\u{feff}'));
        let mut doc = Doc::default();
        doc.nodes = nodes(&mut p, 0, &mut doc)?;
        if doc.cut || p.eof() { Ok(doc) } else { Err(p.fail("an unexpected `}`")) }
    }

    /// A node's row, its properties and its children below it.
    pub fn emit(n: &KNode, depth: usize, out: &mut Out) {
        let shown: Vec<String> = n
            .args
            .iter()
            .map(|a| if a.is_empty() || a.contains(char::is_whitespace) { format!("{a:?}") } else { a.clone() })
            .collect();
        out.push(depth, n.name.as_str(), shown.join(" "));
        for (k, v) in &n.props {
            out.push(depth + 1, k.as_str(), v.as_str());
        }
        for kid in &n.kids {
            emit(kid, depth + 1, out);
        }
    }

    /// Past white space, line breaks, comments and stray `;`.
    fn linespace(p: &mut P) -> Result<(), String> {
        loop {
            p.take_while(|c| c.is_whitespace() || c == ';');
            if p.rest().starts_with("//") {
                p.take_while(|c| c != '\n');
            } else if p.eat("/*") {
                p.block_comment()?;
            } else {
                return Ok(());
            }
        }
    }

    /// Past the white space inside a node: blanks, block comments, and a
    /// `\` that joins the next line.
    fn nodespace(p: &mut P) -> Result<(), String> {
        loop {
            p.take_while(|c| c.is_whitespace() && c != '\n' && c != '\r');
            if p.eat("/*") {
                p.block_comment()?;
            } else if p.eat("\\") {
                p.take_while(|c| c.is_whitespace() && c != '\n' && c != '\r');
                if p.rest().starts_with("//") {
                    p.take_while(|c| c != '\n');
                }
                p.eat("\r");
                p.eat("\n");
            } else {
                return Ok(());
            }
        }
    }

    fn nodes(p: &mut P, depth: usize, doc: &mut Doc) -> Result<Vec<KNode>, String> {
        if depth > DEPTH {
            return Err(p.fail("nested too deep"));
        }
        let mut out = Vec::new();
        loop {
            linespace(p)?;
            if p.eof() || p.rest().starts_with('}') || doc.cut {
                return Ok(out);
            }
            let dashed = p.eat("/-");
            if dashed {
                linespace(p)?;
            }
            let n = node(p, depth, doc)?;
            if dashed {
                doc.skipped += 1;
            } else if doc.count >= LIMIT {
                doc.cut = true;
            } else {
                doc.count += 1;
                out.push(n);
            }
        }
    }

    fn node(p: &mut P, depth: usize, doc: &mut Doc) -> Result<KNode, String> {
        let ty = annotation(p)?;
        let mut n = KNode { name: typed(ty, value(p)?), ..KNode::default() };
        loop {
            nodespace(p)?;
            match p.peek() {
                None | Some('\n' | '\r' | '}') => break,
                Some(';') => {
                    p.bump();
                    break;
                }
                Some('/') if p.rest().starts_with("//") => break,
                _ => {}
            }
            let dashed = p.eat("/-");
            if dashed {
                linespace(p)?;
            }
            if p.eat("{") {
                let kids = nodes(p, depth + 1, doc)?;
                if !doc.cut && !p.eat("}") {
                    return Err(p.fail("a children block is not closed"));
                }
                if dashed {
                    doc.skipped += 1;
                } else {
                    n.kids.extend(kids);
                }
                continue;
            }
            let ty = annotation(p)?;
            let v = value(p)?;
            if ty.is_none() && p.eat("=") {
                let ty = annotation(p)?;
                let v2 = typed(ty, value(p)?);
                if !dashed {
                    n.props.push((v, v2));
                }
            } else if !dashed {
                n.args.push(typed(ty, v));
            }
            if dashed {
                doc.skipped += 1;
            }
        }
        Ok(n)
    }

    fn typed(ty: Option<String>, v: String) -> String {
        match ty {
            Some(t) => format!("({t}){v}"),
            None => v,
        }
    }

    /// A `(type)` before a name or a value.
    fn annotation(p: &mut P) -> Result<Option<String>, String> {
        if !p.eat("(") {
            return Ok(None);
        }
        nodespace(p)?;
        let t = value(p)?;
        nodespace(p)?;
        if p.eat(")") { Ok(Some(t)) } else { Err(p.fail("a type annotation is not closed")) }
    }

    /// A string (quoted, raw, multi-line), a keyword, a number or a bare
    /// identifier, as the text it stands for.
    fn value(p: &mut P) -> Result<String, String> {
        let rest = p.rest();
        if p.eat("\"\"\"") {
            return Ok(unescape(&dedent(p.until("\"\"\"")?), true));
        }
        if p.eat("\"") {
            return p.quoted('"', true);
        }
        // A raw string: `#"…"#` (v2) or `r#"…"#` (v1), any count of `#`.
        let lead = usize::from(rest.starts_with('r'));
        let hashes = rest[lead..].bytes().take_while(|b| *b == b'#').count();
        if rest[lead + hashes..].starts_with('"') && (lead == 1 || hashes > 0) {
            p.i += lead + hashes;
            let quotes = if p.eat("\"\"\"") {
                "\"\"\""
            } else {
                p.eat("\"");
                "\""
            };
            let body = p.until(&format!("{quotes}{}", "#".repeat(hashes)))?;
            return Ok(if quotes.len() == 3 { dedent(body) } else { body.to_string() });
        }
        // `#true`, `#null`, `#inf`: version 2's keywords.
        p.eat("#");
        let word = p.take_while(|c| !c.is_whitespace() && !"(){};[]=\"\\/#".contains(c));
        if word.is_empty() { Err(p.fail("an unexpected character")) } else { Ok(word.to_string()) }
    }
}

// ---- HOCON ----

fn hocon_view(input: &Input) -> Result<View, String> {
    let (text, _) = text_of(input, "HOCON")?;
    let v = hocon::parse(&text).map_err(|e| format!("not HOCON: {e}"))?;
    let view = tree_of(&v);
    let includes = match &v {
        Val::Map(pairs) => {
            pairs.iter().filter(|(k, v)| matches!((k, v), (Val::Str(k), Val::Raw(_)) if k == "include")).count()
        }
        _ => 0,
    };
    Ok(if includes > 0 {
        view.note(format!("{} shown as written, not followed", util::counted(includes, "include", "includes")))
    } else {
        view
    })
}

/// HOCON: JSON with unquoted words, paths for keys, merged objects.
mod hocon {
    use super::{DEPTH, P, Val, number};

    pub fn parse(text: &str) -> Result<Val, String> {
        let mut p = P::new(text.trim_start_matches('\u{feff}'));
        skip(&mut p);
        let v = if p.eat("[") {
            array(&mut p, 0)?
        } else {
            let braced = p.eat("{");
            object(&mut p, 0, braced)?
        };
        skip(&mut p);
        if p.eof() { Ok(v) } else { Err(p.fail("something after the document's end")) }
    }

    /// Past white space and comments.
    fn skip(p: &mut P) {
        loop {
            p.take_while(char::is_whitespace);
            if p.rest().starts_with('#') || p.rest().starts_with("//") {
                p.take_while(|c| c != '\n');
            } else {
                return;
            }
        }
    }

    fn object(p: &mut P, depth: usize, braced: bool) -> Result<Val, String> {
        if depth > DEPTH {
            return Err(p.fail("nested too deep"));
        }
        let mut pairs: Vec<(Val, Val)> = Vec::new();
        loop {
            skip(p);
            match p.peek() {
                None if braced => return Err(p.fail("an object is not closed")),
                None => break,
                Some('}') if braced => {
                    p.bump();
                    break;
                }
                Some(',') => {
                    p.bump();
                    continue;
                }
                _ => {}
            }
            // An include is shown as written: nothing is fetched.
            if let Some(after) = p.rest().strip_prefix("include")
                && after.starts_with(|c: char| c.is_whitespace() || c == '"')
            {
                let line = p.take_while(|c| c != '\n');
                pairs.push((Val::str("include"), Val::Raw(line[7..].trim().to_string())));
                continue;
            }
            let path = key(p)?;
            p.take_while(|c| c == ' ' || c == '\t');
            let append = p.eat("+=");
            if !append && !p.eat("=") && !p.eat(":") && !p.rest().starts_with('{') {
                return Err(p.fail("a key has no value"));
            }
            skip(p);
            let v = value(p, depth + 1)?;
            set(&mut pairs, &path, v, append);
        }
        Ok(Val::Map(pairs))
    }

    /// A key's path: `a.b."c.d"` is three segments.
    fn key(p: &mut P) -> Result<Vec<String>, String> {
        let mut path = Vec::new();
        loop {
            let seg = if p.eat("\"") {
                p.quoted('"', false)?
            } else {
                let s = p.take_while(|c| !".:={}[]+,#\n\"".contains(c)).trim();
                if s.is_empty() {
                    return Err(p.fail("a key is missing"));
                }
                s.to_string()
            };
            path.push(seg);
            if path.len() > DEPTH {
                return Err(p.fail("a key's path is too deep"));
            }
            if !p.eat(".") {
                return Ok(path);
            }
        }
    }

    fn array(p: &mut P, depth: usize) -> Result<Val, String> {
        if depth > DEPTH {
            return Err(p.fail("nested too deep"));
        }
        let mut items = Vec::new();
        loop {
            skip(p);
            match p.peek() {
                None => return Err(p.fail("a list is not closed")),
                Some(']') => {
                    p.bump();
                    return Ok(Val::List(items));
                }
                Some(',') => {
                    p.bump();
                }
                Some(_) => items.push(value(p, depth)?),
            }
        }
    }

    fn value(p: &mut P, depth: usize) -> Result<Val, String> {
        if p.eat("{") {
            return object(p, depth + 1, true);
        }
        if p.eat("[") {
            return array(p, depth + 1);
        }
        // A scalar: its pieces up to the line's or the item's end.
        let mut pieces: Vec<(String, u8)> = Vec::new();
        loop {
            match p.peek() {
                None | Some('\n' | ',' | '}' | ']' | '#') => break,
                Some('/') if p.rest().starts_with("//") => break,
                Some('"') => {
                    let s = if p.eat("\"\"\"") {
                        p.until("\"\"\"")?.to_string()
                    } else {
                        p.bump();
                        p.quoted('"', false)?
                    };
                    pieces.push((s, b'q'));
                }
                Some('$') if p.rest().starts_with("${") => {
                    let rest = p.rest();
                    let n = rest.find('}').map_or(rest.len(), |n| n + 1);
                    p.i += n;
                    pieces.push((rest[..n].to_string(), b's'));
                }
                Some(c) => {
                    let at = p.i;
                    p.i += c.len_utf8();
                    p.take_while(|c| !"\n,}]#\"$".contains(c));
                    // `//` opens a comment inside a bare word too.
                    if let Some(n) = p.s[at..p.i].find("//") {
                        p.i = at + n;
                    }
                    pieces.push((p.s[at..p.i].to_string(), b'u'));
                }
            }
        }
        match pieces.as_slice() {
            [] => Err(p.fail("a value is missing")),
            [(s, b'q')] => Ok(Val::Str(s.clone())),
            [(s, b's')] => Ok(Val::Raw(s.clone())),
            [(s, _)] => Ok(match s.trim() {
                "true" => Val::Bool(true),
                "false" => Val::Bool(false),
                "null" => Val::Null,
                t => number(t).unwrap_or_else(|| Val::str(t)),
            }),
            many => Ok(Val::Str(many.iter().map(|(s, _)| s.as_str()).collect::<String>().trim().to_string())),
        }
    }

    /// `path = v` into `pairs`: a path makes objects, an object set twice
    /// is merged, `+=` appends to a list.
    fn set(pairs: &mut Vec<(Val, Val)>, path: &[String], v: Val, append: bool) {
        let Some((key, deeper)) = path.split_first() else { return };
        // Past a few thousand keys a repeat is shown twice, not searched for.
        let at = if pairs.len() <= 4096 {
            pairs.iter().position(|(k, _)| matches!(k, Val::Str(s) if s == key))
        } else {
            None
        };
        if !deeper.is_empty() {
            let at = match at {
                Some(i) => i,
                None => {
                    pairs.push((Val::str(key.as_str()), Val::Map(Vec::new())));
                    pairs.len() - 1
                }
            };
            if !matches!(pairs[at].1, Val::Map(_)) {
                pairs[at].1 = Val::Map(Vec::new());
            }
            if let Val::Map(inner) = &mut pairs[at].1 {
                set(inner, deeper, v, append);
            }
            return;
        }
        match at {
            None => pairs.push((Val::str(key.as_str()), if append { Val::List(vec![v]) } else { v })),
            Some(i) => match (&mut pairs[i].1, v, append) {
                (Val::List(items), v, true) => items.push(v),
                (old, v, true) => *old = Val::List(vec![v]),
                (Val::Map(a), Val::Map(b), false) => {
                    for (k, item) in b {
                        match k {
                            Val::Str(k) => set(a, &[k], item, false),
                            k => a.push((k, item)),
                        }
                    }
                }
                (old, v, false) => *old = v,
            },
        }
    }
}

// ---- CSON ----

fn cson_view(input: &Input) -> Result<View, String> {
    let (text, _) = text_of(input, "CSON")?;
    let v = cson::parse(&text).map_err(|e| format!("not CSON: {e}"))?;
    Ok(tree_of(&v))
}

/// CoffeeScript object notation: objects by indentation or braces.
mod cson {
    use super::{DEPTH, P, Val, dedent, number, quote_end};

    pub fn parse(text: &str) -> Result<Val, String> {
        let mut p = P::new(text.trim_start_matches('\u{feff}'));
        blank(&mut p)?;
        let v = match p.peek() {
            Some('{' | '[') => value(&mut p, 0)?,
            _ if key_ahead(&p) => {
                let col = p.col();
                block(&mut p, col, 0)?
            }
            _ => return Err(p.fail("no `key: value`")),
        };
        blank(&mut p)?;
        if p.eof() { Ok(v) } else { Err(p.fail("something after the document's end")) }
    }

    /// Past white space, line breaks and comments.
    fn blank(p: &mut P) -> Result<(), String> {
        loop {
            p.take_while(char::is_whitespace);
            if p.eat("###") {
                p.until("###").map_err(|_| p.fail("a comment is not closed"))?;
            } else if p.rest().starts_with('#') {
                p.take_while(|c| c != '\n');
            } else {
                return Ok(());
            }
        }
    }

    fn bare(c: char) -> bool {
        c.is_alphanumeric() || "_$.-".contains(c)
    }

    /// Whether a `key:` starts here.
    fn key_ahead(p: &P) -> bool {
        let mut q = P { s: p.s, i: p.i };
        match q.peek() {
            Some(c @ ('"' | '\'')) => {
                q.bump();
                match quote_end(q.rest(), c) {
                    Some(n) => q.i += n + 1,
                    None => return false,
                }
            }
            _ if q.take_while(bare).is_empty() => return false,
            _ => {}
        }
        q.take_while(|c| c == ' ' || c == '\t');
        q.rest().starts_with(':')
    }

    /// A key and its `:`.
    fn key(p: &mut P) -> Result<String, String> {
        let k = match p.peek() {
            Some(c @ ('"' | '\'')) => {
                p.bump();
                p.quoted(c, false)?
            }
            _ => p.take_while(bare).to_string(),
        };
        p.take_while(|c| c == ' ' || c == '\t');
        if k.is_empty() || !p.eat(":") { Err(p.fail("a key is missing")) } else { Ok(k) }
    }

    /// The members indented at `indent`, up to the first line left of it.
    fn block(p: &mut P, indent: usize, depth: usize) -> Result<Val, String> {
        if depth > DEPTH {
            return Err(p.fail("nested too deep"));
        }
        let mut pairs = Vec::new();
        loop {
            blank(p)?;
            if p.eof() || p.col() < indent || !key_ahead(p) {
                return Ok(Val::Map(pairs));
            }
            let col = p.col();
            let k = key(p)?;
            pairs.push((Val::Str(k), member(p, col, depth)?));
            p.take_while(|c| c == ' ' || c == '\t');
            p.eat(",");
        }
    }

    /// What follows a key at column `col`: a value on its line, or the
    /// block indented under it.
    fn member(p: &mut P, col: usize, depth: usize) -> Result<Val, String> {
        p.take_while(|c| c == ' ' || c == '\t');
        if !matches!(p.peek(), None | Some('\n' | '\r' | '#')) {
            return value(p, depth + 1);
        }
        blank(p)?;
        if p.eof() || p.col() <= col {
            return Ok(Val::Null);
        }
        if key_ahead(p) {
            let inner = p.col();
            return block(p, inner, depth + 1);
        }
        value(p, depth + 1)
    }

    fn value(p: &mut P, depth: usize) -> Result<Val, String> {
        if depth > DEPTH {
            return Err(p.fail("nested too deep"));
        }
        match p.peek() {
            Some('{') => {
                p.bump();
                let mut pairs = Vec::new();
                loop {
                    blank(p)?;
                    if p.eat("}") {
                        return Ok(Val::Map(pairs));
                    }
                    if p.eat(",") {
                        continue;
                    }
                    if p.eof() {
                        return Err(p.fail("an object is not closed"));
                    }
                    let col = p.col();
                    let k = key(p)?;
                    pairs.push((Val::Str(k), member(p, col, depth)?));
                }
            }
            Some('[') => {
                p.bump();
                let mut items = Vec::new();
                loop {
                    blank(p)?;
                    if p.eat("]") {
                        return Ok(Val::List(items));
                    }
                    if p.eat(",") {
                        continue;
                    }
                    if p.eof() {
                        return Err(p.fail("a list is not closed"));
                    }
                    if key_ahead(p) {
                        let col = p.col();
                        items.push(block(p, col, depth + 1)?);
                    } else {
                        items.push(value(p, depth + 1)?);
                    }
                }
            }
            Some(c @ ('"' | '\'')) => {
                let triple = if c == '"' { "\"\"\"" } else { "'''" };
                if p.eat(triple) {
                    return Ok(Val::Str(dedent(p.until(triple)?)));
                }
                p.bump();
                p.quoted(c, false).map(Val::Str)
            }
            _ => {
                let t = p.take_while(|c| !"\n,]}#".contains(c)).trim();
                Ok(match t {
                    "" => return Err(p.fail("a value is missing")),
                    "true" | "yes" | "on" => Val::Bool(true),
                    "false" | "no" | "off" => Val::Bool(false),
                    "null" | "undefined" => Val::Null,
                    t => number(t).unwrap_or_else(|| Val::str(t)),
                })
            }
        }
    }
}

// ---- Java properties ----

fn properties_view(input: &Input) -> Result<View, String> {
    let (text, encoding) = text_of(input, "Java properties")?;
    let mut out = Out::default();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let t = line.trim_start();
        if t.is_empty() || t.starts_with(['#', '!']) {
            continue;
        }
        // A line ending in an odd run of `\` goes on in the next one.
        let mut logical = t.to_string();
        while logical.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1 {
            logical.pop();
            match lines.next() {
                Some(next) => logical.push_str(next.trim_start()),
                None => break,
            }
        }
        // The key ends at the first unescaped `=`, `:` or white space.
        let mut end = logical.len();
        let mut escaped = false;
        for (i, c) in logical.char_indices() {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '=' || c == ':' || c.is_whitespace() {
                end = i;
                break;
            }
        }
        let mut value = logical[end..].trim_start();
        if let Some(rest) = value.strip_prefix(['=', ':']) {
            value = rest.trim_start();
        }
        out.push(0, unescape(&logical[..end], false), unescape(value, false));
    }
    let keys = out.total;
    Ok(out.view().summary(util::counted(keys, "key", "keys")).meta("keys", keys.to_string()).meta("encoding", encoding))
}

// ---- the Windows registry: exports, hives, policy files ----

/// The version line a registry export opens with.
fn reg_version(text: &str) -> Option<&'static str> {
    let first = text.trim_start_matches('\u{feff}').lines().next()?.trim_end();
    ["Windows Registry Editor Version 5.00", "REGEDIT4"].into_iter().find(|v| first == *v)
}

/// A registry value type's name.
fn reg_type(ty: u32) -> String {
    match ty {
        0 => "REG_NONE".into(),
        1 => "REG_SZ".into(),
        2 => "REG_EXPAND_SZ".into(),
        3 => "REG_BINARY".into(),
        4 => "REG_DWORD".into(),
        5 => "REG_DWORD_BIG_ENDIAN".into(),
        6 => "REG_LINK".into(),
        7 => "REG_MULTI_SZ".into(),
        8 => "REG_RESOURCE_LIST".into(),
        9 => "REG_FULL_RESOURCE_DESCRIPTOR".into(),
        10 => "REG_RESOURCE_REQUIREMENTS_LIST".into(),
        11 => "REG_QWORD".into(),
        n => format!("type {n:#x}"),
    }
}

/// A registry value's data as its type reads it: strings from UTF-16
/// (`wide`) or 8-bit text, numbers in both bases, the rest as bytes.
fn reg_data(ty: u32, b: &[u8], wide: bool) -> String {
    let string = |b: &[u8]| -> String {
        let s: String = if wide {
            let units = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c));
            char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect()
        } else {
            b.iter().map(|c| *c as char).collect()
        };
        s.trim_end_matches('\0').to_string()
    };
    match ty {
        1 | 2 | 6 => string(b),
        7 => string(b).split('\0').filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" | "),
        4 | 5 if b.len() >= 4 => {
            let n = Rd::new(b).uint(4, ty == 5).unwrap_or(0);
            format!("{n} (0x{n:08x})")
        }
        11 if b.len() >= 8 => {
            let n = Rd::new(b).le64().unwrap_or(0);
            format!("{n} (0x{n:x})")
        }
        _ if b.is_empty() => String::new(),
        _ => dkit::blob(b),
    }
}

/// A value as a tree row's words: its type, then its data.
fn reg_shown(ty: u32, b: &[u8], wide: bool) -> String {
    format!("{}: {}", reg_type(ty), reg_data(ty, b, wide))
}

fn reg_view(input: &Input) -> Result<View, String> {
    let (text, encoding) = text_of(input, "a registry export")?;
    let version = reg_version(text.trim_start()).ok_or("not a registry export: its version line is missing")?;
    // Version 5 writes its typed strings as UTF-16, REGEDIT4 as 8-bit.
    let wide = version != "REGEDIT4";
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Out::default();
    let (mut keys, mut values, mut bad) = (0usize, 0usize, 0usize);
    let mut i = lines.iter().position(|l| !l.trim().is_empty()).map_or(0, |n| n + 1);
    while i < lines.len() {
        let line = lines[i].trim();
        i += 1;
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(key) = line.strip_prefix('[') {
            let key = key.strip_suffix(']').unwrap_or(key);
            keys += 1;
            match key.strip_prefix('-') {
                Some(gone) => out.push(0, gone, "deleted by this file"),
                None => out.push(0, key, ""),
            }
            continue;
        }
        let (name, rest) = if let Some(rest) = line.strip_prefix('@') {
            ("(Default)".to_string(), rest)
        } else if let Some(n) = line.strip_prefix('"').and_then(|l| quote_end(l, '"')) {
            (unescape_reg(&line[1..1 + n]), &line[n + 2..])
        } else {
            bad += 1;
            continue;
        };
        let Some(v) = rest.trim_start().strip_prefix('=') else {
            bad += 1;
            continue;
        };
        let mut v = v.trim().to_string();
        // Binary data runs over lines joined by `\`; a string may hold
        // line breaks of its own.
        if v.starts_with("hex") {
            while v.ends_with('\\') && i < lines.len() {
                v.pop();
                v.push_str(lines[i].trim());
                i += 1;
            }
        } else if v.starts_with('"') {
            let mut joined = 0;
            while quote_end(&v[1..], '"').is_none() && i < lines.len() && joined < 1000 {
                v.push('\n');
                v.push_str(lines[i]);
                i += 1;
                joined += 1;
            }
        }
        values += 1;
        out.push(1, name, reg_value(&v, wide));
    }
    let mut view = out
        .view()
        .summary(format!("{} · {}", util::counted(keys, "key", "keys"), util::counted(values, "value", "values")))
        .meta("version", version)
        .meta("encoding", encoding)
        .meta("keys", keys.to_string())
        .meta("values", values.to_string());
    if bad > 0 {
        view = view.note(format!("{} not read as a key or a value", util::counted(bad, "line is", "lines are")));
    }
    Ok(view)
}

/// A `.reg` string's escapes: `\\` and `\"`.
fn unescape_reg(s: &str) -> String {
    s.replace("\\\\", "\u{0}").replace("\\\"", "\"").replace('\u{0}', "\\")
}

/// A `.reg` value as written, decoded: a string, `dword:`, `hex:`,
/// `hex(type):`, or `-` for a deletion.
fn reg_value(v: &str, wide: bool) -> String {
    if v == "-" {
        return "deleted by this file".into();
    }
    if let Some(body) = v.strip_prefix('"') {
        return unescape_reg(&body[..quote_end(body, '"').unwrap_or(body.len())]);
    }
    if let Some(hex) = v.strip_prefix("dword:") {
        return match u32::from_str_radix(hex.trim(), 16) {
            Ok(n) => format!("REG_DWORD: {n} (0x{n:08x})"),
            Err(_) => v.to_string(),
        };
    }
    let typed = v.strip_prefix("hex").and_then(|rest| {
        let (ty, data) = match rest.strip_prefix('(') {
            Some(r) => {
                let (ty, data) = r.split_once("):")?;
                (u32::from_str_radix(ty, 16).ok()?, data)
            }
            None => (3, rest.strip_prefix(':')?),
        };
        let bytes: Option<Vec<u8>> =
            data.split(',').map(str::trim).filter(|b| !b.is_empty()).map(|b| u8::from_str_radix(b, 16).ok()).collect();
        Some(reg_shown(ty, &bytes?, wide))
    });
    typed.unwrap_or_else(|| v.to_string())
}

/// A FILETIME (100 ns since 1601) as UTC.
fn filetime(ft: u64) -> String {
    if ft == 0 {
        return "—".into();
    }
    view_doc::utc((ft / 10_000_000) as i64 - 11_644_473_600)
}

/// A registry hive's cells, read where they lie.
struct Hive<'a, 'b> {
    input: &'b Input<'a>,
    /// Cells asked for that lie outside the bytes in hand.
    missing: std::cell::Cell<usize>,
}

/// A key node (`nk`).
struct Key {
    name: String,
    written: u64,
    subkeys: u32,
    list: u32,
    values: u32,
    value_list: u32,
}

impl<'a> Hive<'a, '_> {
    /// The data of the cell at `off` (from the first bin).
    fn cell(&self, off: u32) -> Option<&'a [u8]> {
        if off == u32::MAX {
            return None;
        }
        let at = 4096 + u64::from(off);
        let found = self.input.at(at, 4).and_then(|s| {
            let len = i32::from_le_bytes(s.try_into().ok()?).unsigned_abs() as usize;
            self.input.at(at + 4, len.checked_sub(4)?)
        });
        if found.is_none() {
            self.missing.set(self.missing.get() + 1);
        }
        found
    }

    fn key(&self, off: u32) -> Option<Key> {
        let c = self.cell(off).filter(|c| c.starts_with(b"nk"))?;
        let le = |at: usize| Rd::at(c, at).le32();
        let flags = Rd::at(c, 2).le16()?;
        let len = Rd::at(c, 72).le16()? as usize;
        let raw = c.get(76..76 + len)?;
        Some(Key {
            name: if flags & 0x20 != 0 { dkit::text(raw) } else { dkit::utf16(raw, false) },
            written: Rd::at(c, 4).le64()?,
            subkeys: le(20)?,
            list: le(28)?,
            values: le(36)?,
            value_list: le(40)?,
        })
    }

    /// The key offsets a subkey list holds (`lf`, `lh`, `li`, or an `ri`
    /// of lists).
    fn subkeys(&self, list: u32, depth: usize, out: &mut Vec<u32>) {
        let Some(c) = self.cell(list) else { return };
        let count = Rd::at(c, 2).le16().unwrap_or(0) as usize;
        let step = match c.get(..2) {
            Some(b"lf" | b"lh") => 8,
            Some(b"li" | b"ri") => 4,
            _ => return,
        };
        let offsets = c.get(4..).unwrap_or_default().chunks_exact(step).take(count).filter_map(|e| Rd::new(e).le32());
        if &c[..2] == b"ri" {
            for sub in offsets {
                if depth < 4 {
                    self.subkeys(sub, depth + 1, out);
                }
            }
        } else {
            out.extend(offsets);
        }
    }

    /// A key's values: each name and its typed data.
    fn values(&self, k: &Key) -> Vec<(String, String)> {
        let Some(list) = (k.values > 0).then(|| self.cell(k.value_list)).flatten() else { return Vec::new() };
        list.as_chunks::<4>()
            .0
            .iter()
            .take(k.values as usize)
            .filter_map(|e| {
                let c = self.cell(u32::from_le_bytes(*e)).filter(|c| c.starts_with(b"vk"))?;
                let name_len = Rd::at(c, 2).le16()? as usize;
                let (size, at, ty) = (Rd::at(c, 4).le32()?, Rd::at(c, 8).le32()?, Rd::at(c, 12).le32()?);
                let raw = c.get(20..20 + name_len)?;
                let name = match (name_len, Rd::at(c, 16).le16()? & 1) {
                    (0, _) => "(Default)".to_string(),
                    (_, 1) => dkit::text(raw),
                    _ => dkit::utf16(raw, false),
                };
                let len = (size & 0x7fff_ffff) as usize;
                let shown = if size & 0x8000_0000 != 0 {
                    // Up to four bytes live in the offset field itself.
                    reg_shown(ty, c.get(8..8 + len.min(4))?, true)
                } else {
                    match self.cell(at) {
                        Some(d) if len > 16_344 && d.starts_with(b"db") => {
                            format!("{}: {} in a big-data cell (not read)", reg_type(ty), util::size(len as u64))
                        }
                        Some(d) => reg_shown(ty, &d[..len.min(d.len())], true),
                        None => {
                            format!("{}: {} (its cell is not in the bytes read)", reg_type(ty), util::size(len as u64))
                        }
                    }
                };
                Some((name, shown))
            })
            .collect()
    }

    /// The key at `off` and what is below it, `levels` deep; a key at
    /// the last level says what it holds instead. `path` (the keys above)
    /// stops a hive that points back into itself; the walk ends once
    /// `out` counts past `stop`.
    fn walk(&self, off: u32, depth: usize, levels: usize, path: &mut Vec<u32>, out: &mut Out, stop: usize) {
        if out.total > stop || path.contains(&off) {
            return;
        }
        let Some(k) = self.key(off) else {
            out.push(depth, "?", "a key cell that cannot be read");
            return;
        };
        let mut words = format!("key · last written {}", filetime(k.written));
        if depth >= levels {
            if k.subkeys > 0 || k.values > 0 {
                words.push_str(&format!(
                    " · {}, {} below",
                    util::counted(k.subkeys as usize, "subkey", "subkeys"),
                    util::counted(k.values as usize, "value", "values")
                ));
            }
            out.push(depth, k.name, words);
            return;
        }
        out.push(depth, k.name.as_str(), words);
        for (name, shown) in self.values(&k) {
            out.push(depth + 1, name, shown);
        }
        let mut subs = Vec::new();
        self.subkeys(k.list, 0, &mut subs);
        path.push(off);
        for sub in subs {
            if out.total > stop {
                break;
            }
            self.walk(sub, depth + 1, levels, path, out, stop);
        }
        path.pop();
    }
}

fn regf_view(input: &Input) -> Result<View, String> {
    let b = input.head;
    if !b.starts_with(b"regf") {
        return Err("not a registry hive: its `regf` signature is missing".into());
    }
    let le = |at: usize| Rd::at(b, at).le32();
    let cut = || "not a registry hive: its header is cut".to_string();
    let (seq1, seq2) = (le(4).ok_or_else(cut)?, le(8).ok_or_else(cut)?);
    let written = Rd::at(b, 12).le64().ok_or_else(cut)?;
    let (major, minor, root, bins) =
        (le(20).ok_or_else(cut)?, le(24).ok_or_else(cut)?, le(36).ok_or_else(cut)?, le(40).ok_or_else(cut)?);
    let name = b.get(48..112).map(|n| dkit::utf16(n, false)).unwrap_or_default();
    let sum = b.get(..508).map(|h| h.as_chunks::<4>().0.iter().fold(0u32, |x, c| x ^ u32::from_le_bytes(*c)));
    let hive = Hive { input, missing: std::cell::Cell::new(0) };
    let root_name = hive.key(root).map(|k| k.name).unwrap_or_default();
    // The deepest listing that fits the tree: measured, then made.
    let mut levels = 1;
    for l in [64, 16, 8, 6, 5, 4, 3, 2] {
        let mut dry = Out { dry: true, ..Out::default() };
        hive.walk(root, 0, l, &mut Vec::new(), &mut dry, NODE_CAP);
        if dry.total <= NODE_CAP {
            levels = l;
            break;
        }
    }
    hive.missing.set(0);
    let mut out = Out::default();
    hive.walk(root, 0, levels, &mut Vec::new(), &mut out, usize::MAX);
    let whole = levels == 64;
    let mut view = out
        .view()
        .summary(if whole {
            format!("{root_name} · every key listed")
        } else {
            format!("{root_name} · keys {levels} levels deep")
        })
        .meta("last written", filetime(written))
        .meta("version", format!("{major}.{minor}"))
        .meta("hive name", name)
        .meta("root key", format!("{root_name} (cell {root:#x})"))
        .meta("hive bins", util::size(u64::from(bins)))
        .meta("state", if seq1 == seq2 { "clean".to_string() } else { format!("dirty (sequence {seq1} ≠ {seq2})") });
    if let Some(sum) = sum {
        view = view.meta("checksum", if le(508) == Some(sum) { "matches" } else { "does not match the header" });
    }
    if seq1 != seq2 {
        view = view.note("the hive was not closed cleanly: changes still in its transaction logs (.LOG1, .LOG2) are not in this file");
    }
    if !whole {
        view = view.note(format!("keys below level {levels} are counted on their parent, not listed"));
    }
    if hive.missing.get() > 0 {
        view = view.note(format!(
            "{} outside the bytes read: shown as far as they are",
            util::counted(hive.missing.get(), "cell lies", "cells lie")
        ));
    }
    Ok(view)
}

fn regpol_view(input: &Input) -> Result<View, String> {
    let b = input.head;
    if !b.starts_with(b"PReg") {
        return Err("not a registry policy file: its `PReg` signature is missing".into());
    }
    let version = Rd::at(b, 4).le32().ok_or("not a registry policy file: its header is cut")?;
    let mut r = Rd::at(b, 8);
    let mut rows = Vec::new();
    let mut total = 0usize;
    let mut broken = false;
    // A UTF-16 string up to its NUL.
    fn wide(r: &mut Rd) -> Option<String> {
        let start = r.i;
        while r.le16()? != 0 {}
        Some(dkit::utf16(&r.b[start..r.i], false))
    }
    while !r.eof() {
        let entry = (|| {
            let mark = |r: &mut Rd, c: u8| (r.le16()? == u16::from(c)).then_some(());
            mark(&mut r, b'[')?;
            let key = wide(&mut r)?;
            mark(&mut r, b';')?;
            let value = wide(&mut r)?;
            mark(&mut r, b';')?;
            let ty = r.le32()?;
            mark(&mut r, b';')?;
            let size = r.le32()? as usize;
            mark(&mut r, b';')?;
            let data = r.take(size)?;
            mark(&mut r, b']')?;
            // A `**` value is an order, not a value.
            let lower = value.to_ascii_lowercase();
            let (value, ty_shown) = if let Some(name) = lower.strip_prefix("**del.") {
                (value[value.len() - name.len()..].to_string(), "delete this value".to_string())
            } else if lower.starts_with("**delvals") {
                (String::new(), "delete every value of the key".to_string())
            } else if lower.starts_with("**deletevalues") {
                (String::new(), "delete the values named".to_string())
            } else if lower.starts_with("**deletekeys") {
                (String::new(), "delete the subkeys named".to_string())
            } else {
                (value, reg_type(ty))
            };
            Some(vec![key, value, ty_shown, reg_data(ty, data, true)])
        })();
        match entry {
            Some(row) => {
                total += 1;
                if rows.len() < ROW_CAP {
                    rows.push(row);
                }
            }
            None => {
                broken = true;
                break;
            }
        }
    }
    let columns = ["key", "value", "type", "data"].map(String::from).to_vec();
    let mut view = View::table(columns, rows, total)
        .summary(util::counted(total, "entry", "entries"))
        .meta("version", version.to_string())
        .meta("entries", total.to_string());
    if broken {
        view = view.note(format!("entry {} is cut or malformed: the entries before it are shown", total + 1));
    }
    Ok(view)
}

// ---- logs ----

/// The lines of a log's text; a file cut at its head loses its last,
/// half-made line.
fn log_lines<'t>(text: &'t str, input: &Input) -> Vec<&'t str> {
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if !input.whole() {
        lines.pop();
    }
    lines
}

/// One Common or Combined Log Format line: host, ident, user, time,
/// method, path, protocol, status, bytes, referer, user agent.
fn clf(line: &str) -> Option<[String; 11]> {
    let (host, rest) = line.split_once(' ')?;
    let (ident, rest) = rest.split_once(' ')?;
    let (user, rest) = rest.split_once(" [")?;
    let (time, rest) = rest.split_once("] \"")?;
    let t = time.as_bytes();
    let timed = t.len() >= 20
        && t[0].is_ascii_digit()
        && t[2] == b'/'
        && t[6] == b'/'
        && [11, 14, 17].iter().all(|i| t[*i] == b':');
    if !timed || host.is_empty() || host.contains(['"', '[']) || ident.is_empty() || user.is_empty() {
        return None;
    }
    let end = quote_end(rest, '"')?;
    let request = &rest[..end];
    let mut tail = rest[end + 1..].strip_prefix(' ')?.splitn(3, ' ');
    let status = tail.next().filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()))?;
    let bytes = tail.next().filter(|s| *s == "-" || (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())))?;
    // Combined adds the referer and the user agent, each quoted.
    let quoted = |s: &str| -> Option<(String, String)> {
        let body = s.trim_start().strip_prefix('"')?;
        let end = quote_end(body, '"')?;
        Some((body[..end].to_string(), body[end + 1..].to_string()))
    };
    let (referer, after) = quoted(tail.next().unwrap_or("")).unwrap_or_default();
    let (agent, _) = quoted(&after).unwrap_or_default();
    let (method, path, protocol) = match request.split_once(' ') {
        Some((m, rest)) => match rest.rsplit_once(' ') {
            Some((path, proto)) if proto.starts_with("HTTP/") => (m, path, proto),
            _ => (m, rest, ""),
        },
        None => ("", request, ""),
    };
    Some(
        [host, ident, user, time, method, path, protocol, status, bytes, referer.as_str(), agent.as_str()]
            .map(String::from),
    )
}

fn accesslog_view(input: &Input) -> Result<View, String> {
    let (text, _) = text_of(input, "an access log")?;
    let lines = log_lines(&text, input);
    let mut rows = Vec::new();
    let (mut total, mut bad, mut sent, mut combined) = (0usize, 0usize, 0u64, false);
    let mut classes = [0usize; 6];
    let (mut first, mut last) = (String::new(), String::new());
    for line in &lines {
        let Some(row) = clf(line) else {
            bad += 1;
            continue;
        };
        total += 1;
        classes[(row[7].as_bytes()[0] - b'0').min(5) as usize] += 1;
        sent += row[8].parse::<u64>().unwrap_or(0);
        combined |= !row[9].is_empty() || !row[10].is_empty();
        if first.is_empty() {
            first = row[3].clone();
        }
        last = row[3].clone();
        if rows.len() < ROW_CAP {
            rows.push(row.to_vec());
        }
    }
    if total == 0 {
        return Err("not an access log: no line is in the Common Log Format".into());
    }
    let mut columns: Vec<String> =
        ["host", "ident", "user", "time", "method", "path", "protocol", "status", "bytes", "referer", "user agent"]
            .map(String::from)
            .to_vec();
    if !combined {
        columns.truncate(9);
        rows.iter_mut().for_each(|r| r.truncate(9));
    }
    let mut view = View::table(columns, rows, total)
        .summary(format!(
            "{} · {}",
            util::counted(total, "request", "requests"),
            if combined { "Combined Log Format" } else { "Common Log Format" }
        ))
        .meta("requests", total.to_string());
    for (class, n) in classes.iter().enumerate().filter(|(_, n)| **n > 0) {
        view = view.meta(format!("{class}xx"), n.to_string());
    }
    view = view.meta("bytes sent", util::size(sent)).meta("from", first).meta("to", last);
    if bad > 0 {
        view = view.note(format!("{} not in the log format: not shown", util::counted(bad, "line is", "lines are")));
    }
    Ok(view)
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const SEVERITY: [&str; 8] = ["emergency", "alert", "critical", "error", "warning", "notice", "info", "debug"];
const FACILITY: [&str; 24] = [
    "kern", "user", "mail", "daemon", "auth", "syslog", "lpr", "news", "uucp", "cron", "authpriv", "ftp", "ntp",
    "audit", "alert", "clock", "local0", "local1", "local2", "local3", "local4", "local5", "local6", "local7",
];

/// One syslog line and its shape (1: RFC 3164, 2: RFC 5424, 3: an ISO
/// timestamp before host and tag): time, host, process, pid, severity,
/// message.
fn sys(line: &str) -> Option<(u8, [String; 6])> {
    let (pri, rest) = match line.strip_prefix('<') {
        Some(r) => {
            let (n, rest) = r.split_once('>')?;
            (Some(n.parse::<u8>().ok().filter(|n| *n < 192)?), rest)
        }
        None => (None, line),
    };
    let severity =
        pri.map(|p| format!("{}.{}", FACILITY[(p >> 3) as usize], SEVERITY[(p & 7) as usize])).unwrap_or_default();
    let iso = |s: &str| {
        let b = s.as_bytes();
        b.len() >= 19
            && b[..4].iter().all(u8::is_ascii_digit)
            && b[4] == b'-'
            && b[7] == b'-'
            && b[10] == b'T'
            && b[13] == b':'
    };
    // `tag[pid]: message`: a tag holds no blank.
    let tagged = |s: &str| -> Option<[String; 3]> {
        let (tag, msg) = s.split_once(':')?;
        if tag.is_empty() || tag.contains(char::is_whitespace) {
            return None;
        }
        let (process, pid) = match tag.strip_suffix(']').and_then(|t| t.split_once('[')) {
            Some((p, pid)) => (p, pid),
            None => (tag, ""),
        };
        Some([process, pid, msg.trim_start()].map(String::from))
    };
    if pri.is_some()
        && let Some(r) = rest.strip_prefix("1 ")
    {
        let mut it = r.splitn(6, ' ');
        let (ts, host, app, procid, _msgid) = (it.next()?, it.next()?, it.next()?, it.next()?, it.next()?);
        if !iso(ts) && ts != "-" {
            return None;
        }
        let msg = it.next().unwrap_or("");
        let msg = msg.strip_prefix("- ").unwrap_or(msg);
        let dash = |s: &str| if s == "-" { String::new() } else { s.to_string() };
        return Some((2, [ts.to_string(), dash(host), dash(app), dash(procid), severity, msg.to_string()]));
    }
    if iso(rest) {
        let (ts, r) = rest.split_once(' ')?;
        let (host, r) = r.split_once(' ')?;
        let [process, pid, msg] = tagged(r)?;
        return Some((3, [ts.to_string(), host.to_string(), process, pid, severity, msg]));
    }
    // `Mmm dd HH:MM:SS host tag: message`.
    let month = rest.get(..3).filter(|m| MONTHS.contains(m))?;
    let r = rest.get(3..)?.strip_prefix(' ')?.trim_start();
    let (day, r) = r.split_once(' ')?;
    let (time, r) = r.split_once(' ')?;
    let t = time.as_bytes();
    let good = !day.is_empty()
        && day.len() <= 2
        && day.bytes().all(|b| b.is_ascii_digit())
        && t.len() == 8
        && t[2] == b':'
        && t[5] == b':';
    if !good {
        return None;
    }
    let (host, r) = r.split_once(' ')?;
    let [process, pid, msg] = tagged(r)?;
    Some((1, [format!("{month} {day:>2} {time}"), host.to_string(), process, pid, severity, msg]))
}

fn syslog_view(input: &Input) -> Result<View, String> {
    let (text, _) = text_of(input, "a system log")?;
    let lines = log_lines(&text, input);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut total, mut bad, mut graded) = (0usize, 0usize, false);
    let mut shapes = [0usize; 4];
    let (mut first, mut last) = (String::new(), String::new());
    for line in &lines {
        let Some((shape, row)) = sys(line) else {
            bad += 1;
            continue;
        };
        total += 1;
        shapes[shape as usize] += 1;
        graded |= !row[4].is_empty();
        if first.is_empty() {
            first = row[0].clone();
        }
        last = row[0].clone();
        if rows.len() < ROW_CAP {
            rows.push(row.to_vec());
        }
    }
    if total == 0 {
        return Err("not a system log: no line is a syslog line".into());
    }
    let mut columns: Vec<String> = ["time", "host", "process", "pid", "severity", "message"].map(String::from).to_vec();
    if !graded {
        columns.remove(4);
        rows.iter_mut().for_each(|r| {
            r.remove(4);
        });
    }
    let shape = match shapes.iter().enumerate().max_by_key(|(_, n)| **n).map(|(i, _)| i) {
        Some(2) => "RFC 5424",
        Some(3) => "ISO timestamps",
        _ => "RFC 3164",
    };
    let mut view = View::table(columns, rows, total)
        .summary(format!("{} · {shape}", util::counted(total, "message", "messages")))
        .meta("messages", total.to_string())
        .meta("from", first)
        .meta("to", last);
    if bad > 0 {
        view = view.note(format!(
            "{} no syslog line (a message's further lines): not shown",
            util::counted(bad, "line is", "lines are")
        ));
    }
    Ok(view)
}

// ---- GNU recfiles ----

/// One record type: its name (empty before any `%rec:`), its descriptor's
/// other fields, its records.
#[derive(Default)]
struct RecType {
    name: String,
    special: Vec<(String, String)>,
    records: Vec<Vec<(String, String)>>,
    total: usize,
}

fn rec_view(input: &Input) -> Result<View, String> {
    let (text, _) = text_of(input, "a recfile")?;
    let mut types: Vec<RecType> = vec![RecType::default()];
    let mut record: Vec<(String, String)> = Vec::new();
    let close = |record: &mut Vec<(String, String)>, types: &mut Vec<RecType>| {
        let fields = std::mem::take(record);
        match fields.first() {
            None => {}
            Some((k, name)) if k == "%rec" => {
                // The type's name is the descriptor's first word.
                let name = name.split_whitespace().next().unwrap_or("").to_string();
                types.push(RecType { name, special: fields[1..].to_vec(), ..RecType::default() });
            }
            Some(_) => {
                let t = types.last_mut().unwrap();
                t.total += 1;
                if t.records.len() < ROW_CAP {
                    t.records.push(fields);
                }
            }
        }
    };
    let mut kept: Vec<&str> = text.lines().collect();
    if !input.whole() {
        // The head's last line may be half a line.
        kept.pop();
    }
    let lines = kept.into_iter().enumerate().peekable();
    for (n, line) in lines {
        if line.trim().is_empty() {
            close(&mut record, &mut types);
        } else if line.starts_with('#') {
        } else if let Some(more) = line.strip_prefix('+') {
            let last = record.last_mut().ok_or_else(|| format!("not a recfile: line {} continues nothing", n + 1))?;
            last.1.push('\n');
            last.1.push_str(more.strip_prefix(' ').unwrap_or(more));
        } else if record.last().is_some_and(|(_, v)| v.ends_with('\\')) {
            let last = record.last_mut().unwrap();
            last.1.pop();
            last.1.push_str(line);
        } else {
            let field = line.split_once(':').filter(|(k, v)| {
                let mut c = k.chars();
                c.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '%')
                    && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && (v.is_empty() || v.starts_with([' ', '\t']))
            });
            let (k, v) = field.ok_or_else(|| format!("not a recfile: line {} is no `Field: value`", n + 1))?;
            record.push((k.to_string(), v.trim_start().to_string()));
        }
    }
    close(&mut record, &mut types);
    // The unnamed type exists only when records came before any `%rec:`.
    types.retain(|t| !t.name.is_empty() || t.total > 0);
    let total: usize = types.iter().map(|t| t.total).sum();
    if types.is_empty() {
        return Err("not a recfile: it holds no record".into());
    }
    let special = |mut view: View| {
        for t in &types {
            for (k, v) in &t.special {
                view = view
                    .meta(if types.len() > 1 { format!("{} {k}", t.name) } else { k.clone() }, v.replace('\n', " "));
            }
        }
        view
    };
    if let [t] = types.as_slice() {
        // One type: a table, its columns the fields in first-seen order.
        let mut columns: Vec<String> = Vec::new();
        for (k, _) in t.records.iter().flatten() {
            if !columns.contains(k) && columns.len() < 256 {
                columns.push(k.clone());
            }
        }
        let rows = t
            .records
            .iter()
            .map(|r| {
                columns
                    .iter()
                    .map(|c| r.iter().filter(|(k, _)| k == c).map(|(_, v)| v.as_str()).collect::<Vec<_>>().join("; "))
                    .collect()
            })
            .collect();
        let named = if t.name.is_empty() { String::new() } else { format!("{} · ", t.name) };
        let view = View::table(columns, rows, t.total)
            .summary(format!("{named}{}", util::counted(t.total, "record", "records")));
        return Ok(special(view.meta("records", t.total.to_string())));
    }
    let mut out = Out::default();
    for t in &types {
        let name = if t.name.is_empty() { "(untyped)" } else { t.name.as_str() };
        out.push(0, name, util::counted(t.total, "record", "records"));
        for (i, r) in t.records.iter().enumerate() {
            out.push(1, format!("[{i}]"), r.first().map(|(_, v)| v.replace('\n', "↵")).unwrap_or_default());
            for (k, v) in r {
                out.push(2, k.as_str(), v.replace('\n', "↵"));
            }
        }
    }
    let view = out
        .view()
        .summary(format!(
            "{} · {}",
            util::counted(types.len(), "type", "types"),
            util::counted(total, "record", "records")
        ))
        .meta("types", types.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", "))
        .meta("records", total.to_string());
    Ok(special(view))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_name;

    fn see(id: &str, name: &str, bytes: &[u8]) -> View {
        view(id, &Input::of(name, bytes)).unwrap().unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    fn refuse(id: &str, bytes: &[u8]) -> String {
        view(id, &Input::of("x", bytes)).unwrap().expect_err("refused")
    }

    fn flat(v: &View) -> Vec<(usize, String, String)> {
        let Body::Tree { nodes } = &v.body else { panic!("not a tree: {:?}", v.body) };
        nodes.iter().map(|n| (n.depth, n.label.clone(), n.value.clone())).collect()
    }

    fn has(v: &View, depth: usize, label: &str, value: &str) -> bool {
        flat(v).iter().any(|(d, l, x)| (*d, l.as_str(), x.as_str()) == (depth, label, value))
    }

    fn rows(v: &View) -> (Vec<String>, Vec<Vec<String>>, usize) {
        let Body::Table { columns, rows, total, .. } = &v.body else { panic!("not a table: {:?}", v.body) };
        (columns.clone(), rows.clone(), *total)
    }

    fn meta<'v>(v: &'v View, k: &str) -> &'v str {
        v.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or_else(|| panic!("no {k}"))
    }

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn every_id_answers_and_words_are_refused_not_panicked_on() {
        for id in IDS {
            // No panic; `hello` is a valid KDL node and a valid property.
            let r = view(id, &Input::of("x", b"hello\n")).unwrap();
            assert_eq!(r.is_ok(), matches!(*id, "kdl" | "properties"), "{id}");
            _ = view(id, &Input::of("x", b"")).unwrap();
            _ = view(id, &Input::of("x", &[0xff, 0x00, 0x5b, 0x7b, 0x28, 0x22, 0x27, 0x5c])).unwrap();
        }
        assert!(view("json", &Input::of("x", b"{}")).is_none());
    }

    #[test]
    fn ron_reads_structs_variants_and_collections() {
        let src = br##"#![enable(implicit_some)]
// a scene
Scene( /* nested /* comment */ */
    name: "main\tstage",
    size: (1920, 1080),
    mode: Windowed,
    title: Some("hi"),
    none: None,
    tags: ["a", 'b', r#"raw "x""#,],
    map: { "k": 1.5, 2: true },
    unit: (),
    hex: 0xFF_u8,
    pos: Vec2(x: -1, y: 2.0),
)"##;
        assert_eq!(detect_name(src, "scene.ron").format.id, "ron");
        let v = see("ron", "scene.ron", src);
        assert_eq!(meta(&v, "root"), "Scene");
        assert_eq!(meta(&v, "extensions"), "enable(implicit_some)");
        assert!(has(&v, 0, "name", "main\tstage"), "{:?}", flat(&v));
        assert!(has(&v, 1, "[0]", "1920") && has(&v, 0, "mode", "Windowed"));
        assert!(has(&v, 0, "title", "Some hi") && has(&v, 0, "none", "None"));
        assert!(has(&v, 1, "[2]", "raw \"x\"") && has(&v, 1, "k", "1.5") && has(&v, 1, "2", "true"));
        assert!(has(&v, 0, "hex", "0xFF_u8") && has(&v, 0, "pos", "Vec2") && has(&v, 1, "x", "-1"));
        assert!(has(&v, 1, "y", "2.0"));
        assert!(refuse("ron", b"(a: 1").contains("line 1"));
        assert!(refuse("ron", b"(a: 1) trailing").contains("after the value"));
        assert!(refuse("ron", "(".repeat(100_000).as_bytes()).contains("too deep"));
        assert!(refuse("ron", b"/* open").contains("comment"));
    }

    #[test]
    fn kdl_reads_nodes_arguments_properties_and_children() {
        let src = br##"// a package
package "view" version="1.0" (u8)3 {
    author "Ada L" email="ada@example.org" active=#true
    /- skipped "node"
    deps {
        serde "1" /- "dropped" features="derive"
        long \
          "joined"
    }
    raw r#"a "q" b"# #"v2 raw"#
    text """
        two
          lines
        """
}
(tagged)last; other 0x1F null
"##;
        assert_eq!(detect_name(src, "pkg.kdl").format.id, "kdl");
        let v = see("kdl", "pkg.kdl", src);
        assert!(has(&v, 0, "package", "view (u8)3"), "{:?}", flat(&v));
        assert!(has(&v, 1, "version", "1.0") && has(&v, 1, "author", "\"Ada L\""));
        assert!(has(&v, 2, "email", "ada@example.org") && has(&v, 2, "active", "true"));
        assert!(has(&v, 2, "serde", "1") && has(&v, 3, "features", "derive") && has(&v, 2, "long", "joined"));
        assert!(has(&v, 1, "raw", "\"a \\\"q\\\" b\" \"v2 raw\""));
        assert!(has(&v, 1, "text", "\"two\\n  lines\""));
        assert!(has(&v, 0, "(tagged)last", "") && has(&v, 0, "other", "0x1F null"));
        assert_eq!(meta(&v, "commented out (/-)"), "2");
        assert!(!flat(&v).iter().any(|(_, l, x)| l == "skipped" || x.contains("dropped")));
        assert_eq!(meta(&v, "nodes"), "9");
        assert!(refuse("kdl", b"a {\n b\n").contains("not closed"));
        assert!(refuse("kdl", b"a }\n").contains("unexpected"));
        assert!(refuse("kdl", "a {".repeat(50_000).as_bytes()).contains("too deep"));
        assert!(refuse("kdl", b"a \"open").contains("string"));
    }

    #[test]
    fn hocon_merges_paths_and_keeps_references() {
        let src = br#"# settings
include "base.conf"
app.name = view
app { port: 8080, debug = true }
app.paths += /tmp
app.paths += "/var"
home = ${HOME}/bin   // joined
ref = ${?app.name}
text = """a "b" c"""
list = [1, 2.5, x y, {k: null}]
"quoted.key" : 1
url = "http://x"
"#;
        assert_eq!(detect_name(src, "app.hocon").format.id, "hocon");
        let v = see("hocon", "app.hocon", src);
        assert!(has(&v, 0, "include", "\"base.conf\""), "{:?}", flat(&v));
        assert!(has(&v, 1, "name", "view") && has(&v, 1, "port", "8080") && has(&v, 1, "debug", "true"));
        assert!(has(&v, 2, "[0]", "/tmp") && has(&v, 2, "[1]", "/var"));
        assert!(has(&v, 0, "home", "${HOME}/bin") && has(&v, 0, "ref", "${?app.name}"));
        assert!(has(&v, 0, "text", "a \"b\" c") && has(&v, 1, "[2]", "x y") && has(&v, 2, "k", "null"));
        assert!(has(&v, 0, "quoted.key", "1") && has(&v, 0, "url", "http://x"));
        assert_eq!(flat(&v).iter().filter(|(d, l, _)| *d == 0 && l == "app").count(), 1);
        assert!(v.notes.iter().any(|n| n.contains("not followed")), "{:?}", v.notes);
        // Braces at the root, and a list at the root.
        assert!(has(&see("hocon", "x", b"{ a { b = 1 } }"), 1, "b", "1"));
        assert!(has(&see("hocon", "x", b"[1, 2]"), 0, "[1]", "2"));
        assert!(refuse("hocon", b"a = {").contains("not closed"));
        assert!(refuse("hocon", "[".repeat(50_000).as_bytes()).contains("too deep"));
        assert!(refuse("hocon", format!("{}=1", "a.".repeat(5000)).as_bytes()).contains("key"));
    }

    #[test]
    fn cson_nests_by_indentation_and_by_braces() {
        let src = br##"# a grammar
name: 'Example'
scopeName: "source.example"
fileTypes: [
  'ex'
  'exa',
]
settings:
  tabLength: 2
  nested:
    on: yes
  inline: {a: 1, b: [true, null]}
patterns: [
  match: 'x'
  name: 'y'
,
  {match: 'z'}
]
doc: '''
  first
    second
  '''
###
block comment: ignored
###
last: -1.5 # trailing
"##;
        assert_eq!(detect_name(src, "g.cson").format.id, "cson");
        let v = see("cson", "g.cson", src);
        assert!(has(&v, 0, "name", "Example") && has(&v, 1, "[1]", "exa"), "{:?}", flat(&v));
        assert!(has(&v, 1, "tabLength", "2") && has(&v, 2, "on", "true") && has(&v, 2, "a", "1"));
        assert!(has(&v, 3, "[1]", "null") && has(&v, 2, "match", "x") && has(&v, 2, "name", "y"));
        assert!(has(&v, 2, "match", "z") && has(&v, 0, "doc", "first↵  second") && has(&v, 0, "last", "-1.5"));
        assert!(!flat(&v).iter().any(|(_, l, _)| l.contains("block comment")));
        assert!(has(&see("cson", "x", b"{a: {b: 'c'}}"), 1, "b", "c"));
        assert!(refuse("cson", b"a: [1, 2").contains("not closed"));
        assert!(refuse("cson", "a: [".repeat(50_000).as_bytes()).contains("too deep"));
        assert!(refuse("cson", b"a: 'open").contains("string"));
    }

    #[test]
    fn properties_split_keys_join_lines_and_decode_escapes() {
        let src = b"# comment\n! another\nname = view\npath:C:\\\\dir\nspaced key\\ here value with = sign\n\
                    long = one, \\\n       two\nuni=caf\\u00e9\\ttab\nempty\n\\#not=a comment\nlatin=\xe9\n";
        assert_eq!(detect_name(src, "app.properties").format.id, "properties");
        let v = see("properties", "app.properties", src);
        assert_eq!(
            flat(&v),
            [
                (0, "name", "view"),
                (0, "path", "C:\\dir"),
                (0, "spaced", "key\\ here value with = sign"),
                (0, "long", "one, two"),
                (0, "uni", "caf\u{e9}\ttab"),
                (0, "empty", ""),
                (0, "#not", "a comment"),
                (0, "latin", "\u{e9}"),
            ]
            .map(|(d, l, x)| (
                d,
                l.to_string(),
                if l == "spaced" { "key here value with = sign".to_string() } else { x.to_string() }
            ))
        );
        assert_eq!(meta(&v, "keys"), "8");
        assert!(refuse("properties", b"a=\x00\x01").contains("no text"));
    }

    const REG: &str = "Windows Registry Editor Version 5.00\r\n\r\n; a comment\r\n\
        [HKEY_CURRENT_USER\\Software\\View]\r\n@=\"default \\\"quoted\\\"\"\r\n\"Path\"=\"C:\\\\Program Files\\\\View\"\r\n\
        \"Count\"=dword:0000002a\r\n\"Blob\"=hex:01,02,ff\r\n\
        \"Expand\"=hex(2):25,00,50,00,41,00,54,00,48,00,25,00,\\\r\n  00,00\r\n\
        \"Multi\"=hex(7):61,00,00,00,62,00,63,00,00,00,00,00\r\n\"Big\"=hex(b):01,00,00,00,00,00,00,00\r\n\
        \"Gone\"=-\r\n\r\n[-HKEY_CURRENT_USER\\Software\\Old]\r\n";

    #[test]
    fn a_registry_export_reads_in_both_encodings() {
        let mut wide = vec![0xff, 0xfe];
        wide.extend(utf16(REG));
        assert_eq!(detect_name(&wide, "a.reg").format.id, "reg");
        assert_eq!(detect_name(&wide, "a.txt").format.id, "reg");
        assert_eq!(detect_name(REG.as_bytes(), "notes.txt").format.id, "reg");
        for bytes in [wide.as_slice(), REG.as_bytes()] {
            let v = see("reg", "a.reg", bytes);
            assert_eq!(meta(&v, "version"), "Windows Registry Editor Version 5.00");
            assert!(has(&v, 0, "HKEY_CURRENT_USER\\Software\\View", ""), "{:?}", flat(&v));
            assert!(has(&v, 1, "(Default)", "default \"quoted\"") && has(&v, 1, "Path", "C:\\Program Files\\View"));
            assert!(has(&v, 1, "Count", "REG_DWORD: 42 (0x0000002a)"));
            assert!(has(&v, 1, "Blob", "REG_BINARY: 3 B · 01 02 ff"));
            assert!(has(&v, 1, "Expand", "REG_EXPAND_SZ: %PATH%") && has(&v, 1, "Multi", "REG_MULTI_SZ: a | bc"));
            assert!(has(&v, 1, "Big", "REG_QWORD: 1 (0x1)") && has(&v, 1, "Gone", "deleted by this file"));
            assert!(has(&v, 0, "HKEY_CURRENT_USER\\Software\\Old", "deleted by this file"));
            assert_eq!((meta(&v, "keys"), meta(&v, "values")), ("2", "8"));
        }
        // REGEDIT4 writes its typed strings in 8 bits.
        let old = b"REGEDIT4\r\n\r\n[HKEY_LOCAL_MACHINE\\X]\r\n\"E\"=hex(2):25,54,25,00\r\nnonsense\r\n";
        assert_eq!(detect_name(old, "old.reg").format.id, "reg");
        let v = see("reg", "old.reg", old);
        assert!(has(&v, 1, "E", "REG_EXPAND_SZ: %T%") && v.notes.iter().any(|n| n.contains("1 line is")));
        assert!(refuse("reg", b"[HKEY]\n").contains("version line"));
    }

    /// A hive: ROOT { "Name"="view", "N"=dword 7 (inline), Sub { } }.
    fn hive() -> Vec<u8> {
        let mut bins = b"hbin".to_vec();
        bins.resize(32, 0);
        fn cell(bins: &mut Vec<u8>, data: &[u8]) -> u32 {
            let off = bins.len() as u32;
            let len = (data.len() + 4).next_multiple_of(8);
            bins.extend((-(len as i32)).to_le_bytes());
            bins.extend(data);
            bins.resize(off as usize + len, 0);
            off
        }
        fn nk(name: &str, subkeys: u32, list: u32, values: u32, value_list: u32) -> Vec<u8> {
            let mut c = b"nk".to_vec();
            c.extend(0x20u16.to_le_bytes());
            c.extend(132_223_104_000_000_000u64.to_le_bytes());
            c.resize(20, 0);
            c.extend(subkeys.to_le_bytes());
            c.resize(28, 0);
            c.extend(list.to_le_bytes());
            c.resize(36, 0);
            c.extend(values.to_le_bytes());
            c.extend(value_list.to_le_bytes());
            c.resize(72, 0);
            c.extend((name.len() as u16).to_le_bytes());
            c.extend([0, 0]);
            c.extend(name.as_bytes());
            c
        }
        fn vk(name: &str, size: u32, data: u32, ty: u32) -> Vec<u8> {
            let mut c = b"vk".to_vec();
            c.extend((name.len() as u16).to_le_bytes());
            c.extend(size.to_le_bytes());
            c.extend(data.to_le_bytes());
            c.extend(ty.to_le_bytes());
            c.extend(1u16.to_le_bytes());
            c.extend([0, 0]);
            c.extend(name.as_bytes());
            c
        }
        let text = utf16("view\0");
        let data = cell(&mut bins, &text);
        let v1 = cell(&mut bins, &vk("Name", text.len() as u32, data, 1));
        let v2 = cell(&mut bins, &vk("N", 0x8000_0004, 7, 4));
        let values = cell(&mut bins, &[v1.to_le_bytes(), v2.to_le_bytes()].concat());
        let sub = cell(&mut bins, &nk("Sub", 0, u32::MAX, 0, u32::MAX));
        let mut lf = b"lf".to_vec();
        lf.extend(1u16.to_le_bytes());
        lf.extend(sub.to_le_bytes());
        lf.extend(*b"Sub\0");
        let list = cell(&mut bins, &lf);
        let root = cell(&mut bins, &nk("ROOT", 1, list, 2, values));
        bins.resize(4096, 0);
        let mut h = b"regf".to_vec();
        h.extend(5u32.to_le_bytes());
        h.extend(5u32.to_le_bytes());
        h.extend(132_223_104_000_000_000u64.to_le_bytes());
        h.extend(1u32.to_le_bytes());
        h.extend(5u32.to_le_bytes());
        h.extend([0; 8]);
        h.extend(root.to_le_bytes());
        h.extend(4096u32.to_le_bytes());
        h.extend(1u32.to_le_bytes());
        h.extend(utf16("\\hive\\TEST"));
        h.resize(508, 0);
        let sum = h.as_chunks::<4>().0.iter().fold(0u32, |x, c| x ^ u32::from_le_bytes(*c));
        h.extend(sum.to_le_bytes());
        h.resize(4096, 0);
        h.extend(bins);
        h
    }

    #[test]
    fn a_registry_hive_lists_its_keys_and_values() {
        let h = hive();
        assert_eq!(detect_name(&h, "unknown").format.id, "regf");
        assert_eq!(detect_name(&h, "NTUSER.DAT").format.id, "regf");
        let v = see("regf", "ntuser.dat", &h);
        assert_eq!(meta(&v, "version"), "1.5");
        assert_eq!(meta(&v, "hive name"), "\\hive\\TEST");
        assert_eq!(meta(&v, "last written"), "2020-01-01 00:00:00 UTC");
        assert_eq!((meta(&v, "state"), meta(&v, "checksum")), ("clean", "matches"));
        let f = flat(&v);
        assert_eq!(f.len(), 4, "{f:?}");
        assert_eq!((f[0].0, f[0].1.as_str()), (0, "ROOT"));
        assert!(f[0].2.contains("2020-01-01"), "{f:?}");
        assert!(has(&v, 1, "Name", "REG_SZ: view") && has(&v, 1, "N", "REG_DWORD: 7 (0x00000007)"));
        assert_eq!((f[3].0, f[3].1.as_str()), (1, "Sub"));
        assert!(v.summary.contains("every key"), "{}", v.summary);
        // Dirty sequences are said; a hive that points into itself ends.
        let mut dirty = h.clone();
        dirty[4] = 6;
        let v = see("regf", "x", &dirty);
        assert!(meta(&v, "state").starts_with("dirty") && v.notes.iter().any(|n| n.contains("transaction logs")));
        assert_eq!(meta(&v, "checksum"), "does not match the header");
        let mut looped = h.clone();
        let root = u32::from_le_bytes(h[36..40].try_into().unwrap());
        let at = h.windows(4).rposition(|w| w == b"Sub\0").unwrap() - 4;
        looped[at..at + 4].copy_from_slice(&root.to_le_bytes());
        assert_eq!(flat(&see("regf", "x", &looped)).len(), 3);
        // Cut anywhere, lying anywhere: an answer, never a panic.
        for n in [4, 40, 600, 4096, 4200, h.len() - 10] {
            _ = view("regf", &Input::of("x", &h[..n])).unwrap();
        }
        let mut lying = h.clone();
        for b in lying.iter_mut().skip(4096 + 32) {
            *b = 0xff;
        }
        _ = view("regf", &Input::of("x", &lying)).unwrap();
        assert!(magic(&h[..4000]).is_none() && magic(b"regf\0\0\0\0").is_none());
    }

    #[test]
    fn a_registry_policy_lists_its_entries() {
        let entry = |key: &str, value: &str, ty: u32, data: &[u8]| {
            let mut e = utf16("[");
            e.extend(utf16(&format!("{key}\0;{value}\0;")));
            e.extend(ty.to_le_bytes());
            e.extend(utf16(";"));
            e.extend((data.len() as u32).to_le_bytes());
            e.extend(utf16(";"));
            e.extend(data);
            e.extend(utf16("]"));
            e
        };
        let mut b = b"PReg\x01\x00\x00\x00".to_vec();
        b.extend(entry("Software\\Policies\\X", "Enabled", 4, &1u32.to_le_bytes()));
        b.extend(entry("Software\\Policies\\X", "Home", 1, &utf16("https://example.org\0")));
        b.extend(entry("Software\\Policies\\X", "**del.Old", 1, &utf16(" \0")));
        assert_eq!(detect_name(&b, "Registry.pol").format.id, "regpol");
        assert_eq!(detect_name(&b, "unknown").format.id, "regpol");
        let v = see("regpol", "registry.pol", &b);
        let (columns, rows, total) = rows(&v);
        assert_eq!(columns, ["key", "value", "type", "data"]);
        assert_eq!(total, 3);
        assert_eq!(rows[0], ["Software\\Policies\\X", "Enabled", "REG_DWORD", "1 (0x00000001)"]);
        assert_eq!(rows[1][1..], ["Home", "REG_SZ", "https://example.org"]);
        assert_eq!(rows[2][1..3], ["Old", "delete this value"]);
        // A size past the end stops the listing where it lies.
        let mut lying = b.clone();
        lying.extend(entry("K", "V", 3, &[1, 2, 3]));
        let n = lying.len();
        lying[n - 3 - 2 - 2 - 4] = 0xff;
        let v = see("regpol", "x", &lying);
        assert_eq!(rows_total(&v), 3);
        assert!(v.notes.iter().any(|n| n.contains("entry 4")), "{:?}", v.notes);
        assert!(refuse("regpol", b"PRe").contains("signature"));
    }

    fn rows_total(v: &View) -> usize {
        rows(v).2
    }

    #[test]
    fn an_access_log_becomes_its_requests() {
        let log = "192.0.2.1 - - [10/Oct/2023:13:55:36 +0000] \"GET /index.html HTTP/1.1\" 200 2326\n\
                   192.0.2.2 - ada [10/Oct/2023:13:55:37 +0000] \"POST /api?q=\\\"x\\\" HTTP/2.0\" 404 -\n\
                   2001:db8::1 - - [10/Oct/2023:13:56:00 +0000] \"-\" 400 0\n\
                   not a log line\n";
        assert_eq!(detect_name(log.as_bytes(), "server.log").format.id, "accesslog");
        assert_eq!(detect_name(log.as_bytes(), "access.log").format.id, "accesslog");
        let v = see("accesslog", "access.log", log.as_bytes());
        let (columns, rows, total) = rows(&v);
        assert_eq!(columns.len(), 9);
        assert_eq!(total, 3);
        assert_eq!(
            rows[0],
            ["192.0.2.1", "-", "-", "10/Oct/2023:13:55:36 +0000", "GET", "/index.html", "HTTP/1.1", "200", "2326"]
        );
        assert_eq!(rows[1][2..8], ["ada", "10/Oct/2023:13:55:37 +0000", "POST", "/api?q=\\\"x\\\"", "HTTP/2.0", "404"]);
        assert_eq!(rows[2][4..7], ["", "-", ""]);
        assert_eq!((meta(&v, "2xx"), meta(&v, "4xx"), meta(&v, "bytes sent")), ("1", "2", util::size(2326).as_str()));
        assert_eq!(meta(&v, "to"), "10/Oct/2023:13:56:00 +0000");
        assert!(v.notes.iter().any(|n| n.contains("1 line is")), "{:?}", v.notes);
        let combined = "203.0.113.9 - - [01/Jan/2024:00:00:00 +0100] \"GET / HTTP/1.1\" 301 169 \"https://example.org/\" \"Mozilla/5.0 (X11)\"\n".repeat(3);
        assert_eq!(detect_name(combined.as_bytes(), "x.txt").format.id, "accesslog");
        let v = see("accesslog", "x", combined.as_bytes());
        let (columns, rows, _) = self::rows(&v);
        assert_eq!(columns.len(), 11);
        assert_eq!(rows[0][9..], ["https://example.org/", "Mozilla/5.0 (X11)"]);
        assert!(v.summary.contains("Combined"));
        // Two lines are no lead; prose with brackets is no log.
        let two: String = log.lines().take(2).map(|l| format!("{l}\n")).collect();
        assert_ne!(detect_name(two.as_bytes(), "x.txt").format.id, "accesslog");
        assert!(clf("a b c [not a time] \"GET /\" 200 1").is_none());
        assert!(refuse("accesslog", b"hello\nworld\n").contains("Common Log Format"));
    }

    #[test]
    fn a_system_log_becomes_its_messages() {
        let old = "Oct  5 06:25:01 host1 CRON[1234]: (root) CMD (run-parts)\n\
                   Oct  5 06:25:02 host1 kernel: [  1.5] usb 1-1: new device\n\
                   Oct 15 06:25:03 host1 sshd[99]: Accepted publickey\n    a continued line\n";
        assert_eq!(detect_name(old.as_bytes(), "messages.log").format.id, "syslog");
        assert_eq!(detect_name(old.as_bytes(), "syslog").format.id, "syslog");
        let v = see("syslog", "syslog", old.as_bytes());
        let (columns, rows, total) = rows(&v);
        assert_eq!(columns, ["time", "host", "process", "pid", "message"]);
        assert_eq!(total, 3);
        assert_eq!(rows[0], ["Oct  5 06:25:01", "host1", "CRON", "1234", "(root) CMD (run-parts)"]);
        assert_eq!(rows[1][2..], ["kernel", "", "[  1.5] usb 1-1: new device"]);
        assert!(v.summary.contains("RFC 3164") && v.notes.iter().any(|n| n.contains("1 line is")));
        let new = "<34>1 2023-10-11T22:14:15.003Z mymachine su - ID47 - 'su root' failed\n\
                   <165>1 2023-10-11T22:14:16Z mymachine app 42 ID1 [x@1 a=\"b\"] started\n\
                   <13>1 2023-10-11T22:14:17Z - - - - - plain\n";
        assert_eq!(detect_name(new.as_bytes(), "x.log").format.id, "syslog");
        let v = see("syslog", "x", new.as_bytes());
        let (columns, rows, _) = self::rows(&v);
        assert_eq!(columns[4], "severity");
        assert_eq!(rows[0], ["2023-10-11T22:14:15.003Z", "mymachine", "su", "", "auth.critical", "'su root' failed"]);
        assert_eq!(rows[1][3..], ["42", "local4.notice", "[x@1 a=\"b\"] started"]);
        assert_eq!(rows[2][1..], ["", "", "", "user.notice", "plain"]);
        let iso = "2024-01-02T03:04:05.123456+00:00 box systemd[1]: Started x.\n".repeat(3);
        assert_eq!(detect_name(iso.as_bytes(), "x.log").format.id, "syslog");
        assert_eq!(
            rows_of(&see("syslog", "x", iso.as_bytes()))[0][..4],
            ["2024-01-02T03:04:05.123456+00:00", "box", "systemd", "1"]
        );
        // Prose that opens with a month is no log.
        let prose = "May 5 was a fine day for it\nMay 6 was not so fine\nMay 7 nobody remembers\n";
        assert_eq!(detect_name(prose.as_bytes(), "x.txt").format.id, "txt");
        assert!(sys("<999>1 x").is_none() && sys("<1").is_none() && sys("Oct é").is_none());
    }

    fn rows_of(v: &View) -> Vec<Vec<String>> {
        rows(v).1
    }

    #[test]
    fn a_recfile_is_a_table_or_a_tree_of_types() {
        let one = "# books\n%rec: Book\n%key: Id\n%type: Id int\n\nId: 1\nTitle: GNU Emacs Manual\nAuthor: A\nAuthor: B\n\n\
                   Id: 2\nTitle: A long\n+ title\nNote: joined \\\nhere\n";
        assert_eq!(detect_name(one.as_bytes(), "books.rec").format.id, "rec");
        assert_eq!(detect_name(&one.as_bytes()["# books\n".len()..], "notes.txt").format.id, "rec");
        let v = see("rec", "books.rec", one.as_bytes());
        let (columns, rows, total) = rows(&v);
        assert_eq!(columns, ["Id", "Title", "Author", "Note"]);
        assert_eq!(total, 2);
        assert_eq!(rows[0], ["1", "GNU Emacs Manual", "A; B", ""]);
        assert_eq!(rows[1], ["2", "A long\ntitle", "", "joined here"]);
        assert_eq!((meta(&v, "%key"), meta(&v, "%type")), ("Id", "Id int"));
        assert!(v.summary.starts_with("Book · 2 records"), "{}", v.summary);
        let two = "%rec: A\n\nX: 1\n\n%rec: B\n%doc: second\n\nY: 2\n\nY: 3\n";
        let v = see("rec", "x.rec", two.as_bytes());
        assert!(has(&v, 0, "A", "1 record") && has(&v, 0, "B", "2 records") && has(&v, 2, "Y", "3"), "{:?}", flat(&v));
        assert_eq!((meta(&v, "types"), meta(&v, "B %doc")), ("A, B", "second"));
        assert!(refuse("rec", b"Name: x\nnot a field\n").contains("line 2"));
        assert!(refuse("rec", b"+ nothing\n").contains("continues nothing"));
        assert!(refuse("rec", b"# only a comment\n").contains("no record"));
    }

    #[test]
    fn a_big_file_is_read_by_its_head_and_says_so() {
        let line = "192.0.2.1 - - [10/Oct/2023:13:55:36 +0000] \"GET / HTTP/1.1\" 200 1\n";
        let head = format!("{}192.0.2.1 - - [10/Oct", line.repeat(4));
        let input = Input { name: "access.log", head: head.as_bytes(), tail: b"", size: 1 << 30 };
        let v = view("accesslog", &input).unwrap().unwrap();
        assert_eq!(rows_total(&v), 4);
        assert!(
            v.notes.iter().any(|n| n.contains("are read")) && !v.notes.iter().any(|n| n.contains("not in the log"))
        );
        // A wall of rows is counted whole and kept to the cap.
        let many = line.repeat(ROW_CAP + 7);
        let v = see("accesslog", "x", many.as_bytes());
        let (_, rows, total) = rows(&v);
        assert_eq!((rows.len(), total), (ROW_CAP, ROW_CAP + 7));
        let props: String = (0..NODE_CAP + 3).map(|i| format!("k{i}=v\n")).collect();
        let v = see("properties", "x", props.as_bytes());
        assert_eq!(flat(&v).len(), NODE_CAP);
        assert!(v.notes.iter().any(|n| n.contains(&format!("{} entries", NODE_CAP + 3))));
    }
}
