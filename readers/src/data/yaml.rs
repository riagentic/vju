//! YAML into a value: block mappings and sequences by indentation, flow
//! collections, plain and quoted scalars (multi-line ones folded), block
//! scalars `|` and `>`, comments, and several documents in one stream.
//! An anchor is shown on its node and an alias as the `*name` it is —
//! never expanded, so a file of aliases of aliases costs its own size.
//! A tag is shown, not acted on.

use crate::dkit::{DEPTH, Val};

/// The stream's documents: one is itself, several are `document N`
/// each. `Err` says the line that broke it.
pub fn parse(text: &str) -> Result<Val, String> {
    let mut docs: Vec<Val> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut base = 0usize;
    let mut started = false;
    let mut flush = |lines: &mut Vec<String>, base: usize, force: bool| -> Result<(), String> {
        if force || lines.iter().any(|l| !blank(l)) {
            let mut p = P { lines: std::mem::take(lines), i: 0, base };
            let v = p.block(0, 0)?;
            p.skip_blank();
            if p.i < p.lines.len() {
                return Err(p.fail("a line that fits nowhere in the document"));
            }
            docs.push(v);
        }
        lines.clear();
        Ok(())
    };
    for (n, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line == "---" || line.starts_with("--- ") || line.starts_with("---\t") {
            flush(&mut lines, base, started)?;
            started = true;
            base = n;
            // Content may follow the marker on its line.
            lines.push(format!("   {}", &line[3..]));
        } else if line == "..." {
            flush(&mut lines, base, started)?;
            started = false;
            base = n + 1;
        } else if line.starts_with('%') && !started && lines.iter().all(|l| blank(l)) {
            // A directive (`%YAML 1.2`): nothing to show.
            base = n + 1;
        } else {
            lines.push(line.to_string());
        }
    }
    flush(&mut lines, base, started)?;
    Ok(match docs.len() {
        0 => Val::Null,
        1 => docs.pop().unwrap(),
        _ => {
            Val::Map(docs.into_iter().enumerate().map(|(i, d)| (Val::Str(format!("document {}", i + 1)), d)).collect())
        }
    })
}

/// A line with nothing but white space or a comment.
fn blank(line: &str) -> bool {
    let t = line.trim_start();
    t.is_empty() || t.starts_with('#')
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// A line's content without its trailing comment: a `#` after white
/// space, outside quotes.
fn uncomment(s: &str) -> &str {
    let (mut quote, mut prev) = (None::<char>, ' ');
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') if prev.is_whitespace() || i == 0 => quote = Some(c),
            (None, '#') if prev.is_whitespace() => return s[..i].trim_end(),
            _ => {}
        }
        prev = c;
    }
    s.trim_end()
}

/// `key: rest` of a mapping line: the key as written, and what follows
/// its colon. A colon counts when white space or the line's end follows.
fn entry(content: &str) -> Option<(&str, &str)> {
    if let Some(q) = content.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        // A quoted key ends at its closing quote.
        let mut end = None;
        let mut escaped = false;
        for (i, c) in content.char_indices().skip(1) {
            match c {
                _ if escaped => escaped = false,
                '\\' if q == '"' => escaped = true,
                _ if c == q => {
                    end = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let end = end?;
        let rest = content[end + 1..].trim_start().strip_prefix(':')?;
        return (rest.is_empty() || rest.starts_with([' ', '\t'])).then(|| (&content[..=end], rest.trim()));
    }
    if content.starts_with(['[', '{', '|', '>']) {
        return None;
    }
    let mut from = 0;
    while let Some(at) = content[from..].find(':') {
        let at = from + at;
        let after = &content[at + 1..];
        if after.is_empty() || after.starts_with([' ', '\t']) {
            return Some((content[..at].trim_end(), after.trim()));
        }
        from = at + 1;
    }
    None
}

/// A scalar as its value: quoted text decoded, `null` and booleans
/// themselves, anything else as written.
fn scalar(s: &str) -> Val {
    let s = s.trim();
    match s {
        "" | "~" | "null" | "Null" | "NULL" => Val::Null,
        "true" | "True" | "TRUE" => Val::Bool(true),
        "false" | "False" | "FALSE" => Val::Bool(false),
        _ if s.starts_with('*') && !s.contains(char::is_whitespace) => Val::Raw(s.to_string()),
        _ => match (s.chars().next(), s.chars().last()) {
            (Some('"'), Some('"')) if s.len() >= 2 => Val::Str(unescape(&s[1..s.len() - 1])),
            (Some('\''), Some('\'')) if s.len() >= 2 => Val::Str(s[1..s.len() - 1].replace("''", "'")),
            _ => Val::Str(s.to_string()),
        },
    }
}

/// A double-quoted scalar's escapes.
fn unescape(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let hex = |n: usize, chars: &mut std::str::Chars| {
            let digits: String = chars.by_ref().take(n).collect();
            u32::from_str_radix(&digits, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}')
        };
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some('a') => out.push('\u{7}'),
            Some('b') => out.push('\u{8}'),
            Some('e') => out.push('\u{1b}'),
            Some('f') => out.push('\u{c}'),
            Some('v') => out.push('\u{b}'),
            Some('N') => out.push('\u{85}'),
            Some('_') => out.push('\u{a0}'),
            Some('L') => out.push('\u{2028}'),
            Some('P') => out.push('\u{2029}'),
            Some('x') => out.push(hex(2, &mut chars)),
            Some('u') => out.push(hex(4, &mut chars)),
            Some('U') => out.push(hex(8, &mut chars)),
            Some(c) => out.push(c),
            None => out.push('\\'),
        }
    }
    out
}

/// A node's properties (`&anchor`, `!tag`) off the front of `s`.
fn properties(s: &str) -> (Vec<&str>, &str) {
    let mut props = Vec::new();
    let mut rest = s.trim_start();
    while rest.starts_with(['&', '!']) {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        props.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    (props, rest)
}

fn tagged(props: Vec<&str>, v: Val) -> Val {
    props.into_iter().rev().fold(v, |v, p| Val::tag(p, v))
}

struct P {
    lines: Vec<String>,
    i: usize,
    /// The stream's line the document's first line is.
    base: usize,
}

impl P {
    fn fail(&self, why: &str) -> String {
        format!("{why} at line {}", self.base + self.i + 1)
    }

    fn skip_blank(&mut self) {
        while self.lines.get(self.i).is_some_and(|l| blank(l)) {
            self.i += 1;
        }
    }

    /// The next line with content: its indent.
    fn next_indent(&mut self) -> Option<usize> {
        self.skip_blank();
        self.lines.get(self.i).map(|l| indent(l))
    }

    /// The current line's text from `at` on, left where it stands: a node
    /// after a `-`, `?` or `:` sits at its own column, under that mark's.
    fn after_mark(&mut self, at: usize, depth: usize) -> Result<Val, String> {
        let rest = uncomment(&self.lines[self.i][at + 1..]).to_string();
        let node = rest.trim_start();
        if node.is_empty() {
            self.i += 1;
        } else {
            self.lines[self.i] = format!("{}{node}", " ".repeat(at + 1 + rest.len() - node.len()));
        }
        self.block(at + 1, depth + 1)
    }

    /// The node that starts at the current line, if it is indented at
    /// least `min` (one more than its parent).
    fn block(&mut self, min: usize, depth: usize) -> Result<Val, String> {
        if depth > DEPTH {
            return Err(self.fail("nested too deep"));
        }
        let Some(ind) = self.next_indent().filter(|ind| *ind >= min) else { return Ok(Val::Null) };
        let content = self.lines[self.i][ind..].to_string();
        if content == "-" || content.starts_with("- ") {
            let mut items = Vec::new();
            while self.next_indent() == Some(ind) {
                let line = &self.lines[self.i][ind..];
                if !(line == "-" || line.starts_with("- ")) {
                    break;
                }
                items.push(self.after_mark(ind, depth)?);
            }
            return Ok(Val::List(items));
        }
        let explicit = content == "?" || content.starts_with("? ");
        if explicit || entry(uncomment(&content)).is_some() {
            let mut pairs = Vec::new();
            while self.next_indent() == Some(ind) {
                let line = uncomment(&self.lines[self.i][ind..]).to_string();
                if line == "-" || line.starts_with("- ") {
                    break;
                }
                if line == "?" || line.starts_with("? ") {
                    // `? key` then `: value`, each a node of its own.
                    let key = self.after_mark(ind, depth)?;
                    let mut value = Val::Null;
                    if self.next_indent() == Some(ind)
                        && matches!(&self.lines[self.i].as_bytes()[ind..], [b':'] | [b':', b' ' | b'\t', ..])
                    {
                        value = self.after_mark(ind, depth)?;
                    }
                    pairs.push((key, value));
                    continue;
                }
                let Some((key, rest)) = entry(&line) else { break };
                let (key, rest) = (scalar(key), rest.to_string());
                let value = self.value(Some(ind), &rest, depth)?;
                pairs.push((key, value));
            }
            return Ok(Val::Map(pairs));
        }
        // A scalar, a flow collection or a block scalar of its own.
        self.value(min.checked_sub(1), &content, depth)
    }

    /// The value that begins with `rest` on the current line, whose
    /// parent (a key, a dash) sits at `parent` (`None`: the document
    /// itself). The line is consumed, and as many after it as the value
    /// takes: those indented deeper than its parent.
    fn value(&mut self, parent: Option<usize>, rest: &str, depth: usize) -> Result<Val, String> {
        let floor = parent.map_or(0, |p| p + 1);
        let (props, rest) = properties(rest.trim());
        let rest = uncomment(rest).to_string();
        self.i += 1;
        let v = if rest.is_empty() {
            match self.next_indent() {
                Some(next) if next >= floor => self.block(floor, depth + 1)?,
                // A sequence may sit at its key's own indent.
                Some(next)
                    if Some(next) == parent
                        && matches!(&self.lines[self.i].as_bytes()[next..], [b'-'] | [b'-', b' ', ..]) =>
                {
                    self.block(next, depth + 1)?
                }
                _ => Val::Null,
            }
        } else if rest.starts_with(['|', '>']) {
            self.block_scalar(floor, &rest)
        } else if rest.starts_with(['[', '{']) {
            // A flow collection runs to its closing bracket, lines on.
            let mut text = rest.clone();
            while !balanced(&text) {
                let Some(line) = self.lines.get(self.i) else {
                    return Err(self.fail("a flow collection is not closed"));
                };
                text.push(' ');
                text.push_str(uncomment(line.trim()));
                self.i += 1;
            }
            let mut f = Flow { s: &text, i: 0 };
            f.value(depth + 1).map_err(|e| self.fail(&e))?
        } else if let Some(q) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            // A quoted scalar runs to its closing quote, lines folded.
            let mut text = rest.clone();
            while !closed(&text, q) {
                let Some(line) = self.lines.get(self.i) else { return Err(self.fail("a quoted scalar is not closed")) };
                text.push_str(if line.trim().is_empty() { "\n" } else { " " });
                text.push_str(line.trim());
                self.i += 1;
            }
            scalar(&text)
        } else {
            // A plain scalar goes on over the deeper lines below it.
            let mut text = rest.clone();
            while let Some(line) = self.lines.get(self.i) {
                if blank(line) || indent(line) < floor || parent.is_none() && entry(uncomment(line.trim())).is_some() {
                    break;
                }
                text.push(' ');
                text.push_str(uncomment(line.trim()));
                self.i += 1;
            }
            scalar(&text)
        };
        Ok(tagged(props, v))
    }

    /// A `|` or `>` scalar: the lines below its header indented at least
    /// `floor`.
    fn block_scalar(&mut self, floor: usize, header: &str) -> Val {
        let folded = header.starts_with('>');
        let chomp = header.chars().find(|c| matches!(c, '+' | '-'));
        let explicit = header.chars().find_map(|c| c.to_digit(10)).map(|n| floor.saturating_sub(1) + n as usize);
        let mut lines: Vec<&str> = Vec::new();
        let mut width = explicit;
        while let Some(line) = self.lines.get(self.i) {
            if line.trim().is_empty() {
                lines.push("");
            } else {
                let at = indent(line);
                let width = *width.get_or_insert(at);
                if at < floor || at < width {
                    break;
                }
                lines.push(&line[width..]);
            }
            self.i += 1;
        }
        let trailing = lines.iter().rev().take_while(|l| l.is_empty()).count();
        lines.truncate(lines.len() - trailing);
        let mut text = String::new();
        for (n, line) in lines.iter().enumerate() {
            if n > 0 {
                // Folding joins two plain lines with a space; each empty
                // line between them is one line end.
                let plain = |l: &str| !l.is_empty() && !l.starts_with(' ');
                let prev = lines[n - 1];
                if !folded || line.is_empty() || !(prev.is_empty() || plain(line) && plain(prev)) {
                    text.push('\n');
                } else if !prev.is_empty() {
                    text.push(' ');
                }
            }
            text.push_str(line);
        }
        match chomp {
            Some('-') => {}
            Some(_) => text.push_str(&"\n".repeat(trailing + 1)),
            None if !text.is_empty() => text.push('\n'),
            None => {}
        }
        Val::Str(text)
    }
}

/// Whether a flow collection's brackets all closed, outside quotes.
fn balanced(s: &str) -> bool {
    let (mut open, mut quote, mut escaped) = (0i64, None::<char>, false);
    for c in s.chars() {
        match (quote, c) {
            _ if escaped => escaped = false,
            (Some('"'), '\\') => escaped = true,
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[' | '{') => open += 1,
            (None, ']' | '}') => open -= 1,
            _ => {}
        }
    }
    open <= 0 && quote.is_none()
}

/// Whether a scalar opened with `q` has its closing quote.
fn closed(s: &str, q: char) -> bool {
    let mut chars = s.chars().skip(1).peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if q == '"' => {
                chars.next();
            }
            '\'' if q == '\'' && chars.peek() == Some(&'\'') => {
                chars.next();
            }
            _ if c == q => return true,
            _ => {}
        }
    }
    false
}

/// A flow collection: `[a, b]`, `{k: v}`, nested, on one joined line.
struct Flow<'a> {
    s: &'a str,
    i: usize,
}

impl Flow<'_> {
    fn ws(&mut self) {
        self.i += self.s[self.i..].len() - self.s[self.i..].trim_start().len();
    }

    fn peek(&self) -> Option<char> {
        self.s[self.i..].chars().next()
    }

    fn value(&mut self, depth: usize) -> Result<Val, String> {
        if depth > DEPTH {
            return Err("nested too deep".into());
        }
        self.ws();
        let (props, _) = properties(&self.s[self.i..]);
        for p in &props {
            self.i += p.len();
            self.ws();
        }
        let v = match self.peek() {
            Some('[') => {
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    self.ws();
                    match self.peek() {
                        Some(']') => {
                            self.i += 1;
                            break Val::List(items);
                        }
                        Some(',') => self.i += 1,
                        Some(_) => {
                            let before = self.i;
                            let item = self.value(depth + 1)?;
                            self.ws();
                            // A closer of the other kind moves nothing on.
                            if self.i == before && self.peek() != Some(':') {
                                return Err("a flow sequence holds a stray closer".into());
                            }
                            // `[a: 1]` is a list of one-pair mappings.
                            if self.peek() == Some(':') {
                                self.i += 1;
                                items.push(Val::Map(vec![(item, self.value(depth + 1)?)]));
                            } else {
                                items.push(item);
                            }
                        }
                        None => return Err("a flow sequence is not closed".into()),
                    }
                }
            }
            Some('{') => {
                self.i += 1;
                let mut pairs = Vec::new();
                loop {
                    self.ws();
                    match self.peek() {
                        Some('}') => {
                            self.i += 1;
                            break Val::Map(pairs);
                        }
                        Some(',') => self.i += 1,
                        Some(_) => {
                            let before = self.i;
                            let key = self.value(depth + 1)?;
                            self.ws();
                            if self.i == before && self.peek() != Some(':') {
                                return Err("a flow mapping holds a stray closer".into());
                            }
                            let value = if self.peek() == Some(':') {
                                self.i += 1;
                                self.value(depth + 1)?
                            } else {
                                Val::Null
                            };
                            pairs.push((key, value));
                        }
                        None => return Err("a flow mapping is not closed".into()),
                    }
                }
            }
            Some(q @ ('"' | '\'')) => {
                let rest = &self.s[self.i..];
                let mut end = None;
                let mut chars = rest.char_indices().skip(1).peekable();
                while let Some((at, c)) = chars.next() {
                    match c {
                        '\\' if q == '"' => {
                            chars.next();
                        }
                        '\'' if q == '\'' && chars.peek().is_some_and(|(_, n)| *n == '\'') => {
                            chars.next();
                        }
                        _ if c == q => {
                            end = Some(at);
                            break;
                        }
                        _ => {}
                    }
                }
                let end = end.ok_or("a quoted scalar is not closed")?;
                self.i += end + 1;
                scalar(&rest[..=end])
            }
            Some(_) => {
                // A plain scalar ends at a comma, a closer, or `: `.
                let rest = &self.s[self.i..];
                let mut end = rest.len();
                for (at, c) in rest.char_indices() {
                    let colon = c == ':' && rest[at + 1..].starts_with([' ', ',', ']', '}'])
                        || c == ':' && at + 1 == rest.len();
                    if matches!(c, ',' | ']' | '}') || colon {
                        end = at;
                        break;
                    }
                }
                self.i += end;
                scalar(&rest[..end])
            }
            None => Val::Null,
        };
        Ok(tagged(props, v))
    }
}
