//! TOML into a value: tables and arrays of tables, dotted and quoted
//! keys, inline tables, arrays, every kind of string. Numbers and dates
//! stay as they are written. A broken document keeps what parsed before
//! the break, with the reason and its line.

use crate::dkit::{DEPTH, Val};

/// The document's root table, and where and why parsing stopped.
pub fn parse(text: &str) -> (Val, Option<String>) {
    let mut p = P { s: text, i: 0 };
    let mut root = Val::Map(Vec::new());
    let why = p.document(&mut root).err();
    (root, why)
}

struct P<'a> {
    s: &'a str,
    i: usize,
}

/// The table under `key` of the table `v` (the last one, when `v` is an
/// array of tables), made when it is not there yet.
fn child<'a>(v: &'a mut Val, key: &str) -> Result<&'a mut Val, String> {
    let v = match v {
        Val::List(items) => items.last_mut().ok_or_else(|| format!("`{key}` is under an empty array"))?,
        other => other,
    };
    let Val::Map(pairs) = v else { return Err(format!("`{key}` is under a value that is no table")) };
    let at = match pairs.iter().position(|(k, _)| k.as_str() == Some(key)) {
        Some(at) => at,
        None => {
            pairs.push((Val::str(key), Val::Map(Vec::new())));
            pairs.len() - 1
        }
    };
    Ok(&mut pairs[at].1)
}

/// The table a dotted path's last key lives in.
fn parent<'a>(root: &'a mut Val, path: &[String]) -> Result<&'a mut Vec<(Val, Val)>, String> {
    let mut at = root;
    for key in &path[..path.len().saturating_sub(1)] {
        at = child(at, key)?;
    }
    let at = match at {
        Val::List(items) => items.last_mut().ok_or("a key under an empty array")?,
        other => other,
    };
    match at {
        Val::Map(pairs) => Ok(pairs),
        _ => Err(format!("`{}` is under a value that is no table", path.join("."))),
    }
}

/// `path = value`: a key is set once.
fn set(root: &mut Val, path: &[String], value: Val) -> Result<(), String> {
    let Some(last) = path.last() else { return Err("a value without a key".into()) };
    let pairs = parent(root, path)?;
    if pairs.iter().any(|(k, _)| k.as_str() == Some(last)) {
        return Err(format!("`{}` is set twice", path.join(".")));
    }
    pairs.push((Val::str(last.as_str()), value));
    Ok(())
}

impl<'a> P<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn eat(&mut self, lead: &str) -> bool {
        let hit = self.rest().starts_with(lead);
        if hit {
            self.i += lead.len();
        }
        hit
    }

    fn fail(&self, why: &str) -> String {
        format!("{why} at line {}", self.s[..self.i].matches('\n').count() + 1)
    }

    /// Past spaces and tabs.
    fn ws(&mut self) {
        self.i += self.rest().len() - self.rest().trim_start_matches([' ', '\t']).len();
    }

    /// Past white space, line ends and comments.
    fn blank(&mut self) {
        loop {
            self.i += self.rest().len() - self.rest().trim_start().len();
            if !self.rest().starts_with('#') {
                return;
            }
            self.i += self.rest().find('\n').unwrap_or(self.rest().len());
        }
    }

    /// The rest of a line holds nothing but a comment.
    fn line_end(&mut self) -> Result<(), String> {
        self.ws();
        if self.rest().starts_with('#') {
            self.i += self.rest().find('\n').unwrap_or(self.rest().len());
        }
        match self.peek() {
            None => Ok(()),
            Some('\n') => {
                self.i += 1;
                Ok(())
            }
            Some('\r') if self.rest().starts_with("\r\n") => {
                self.i += 2;
                Ok(())
            }
            Some(_) => Err(self.fail("something after a value")),
        }
    }

    fn document(&mut self, root: &mut Val) -> Result<(), String> {
        // The table the plain `key = value` lines belong to.
        let mut table: Vec<String> = Vec::new();
        loop {
            self.blank();
            if self.peek().is_none() {
                return Ok(());
            }
            let (text, fail_at) = (self.s, self.i);
            let at = move |why: String| format!("{why} at line {}", text[..fail_at].matches('\n').count() + 1);
            if self.eat("[[") {
                let path = self.key()?;
                if !self.eat("]]") {
                    return Err(self.fail("an array of tables' name is not closed"));
                }
                self.line_end()?;
                // Each `[[name]]` adds a table to the array under that name.
                let Some(last) = path.last() else { return Err(self.fail("an empty table name")) };
                let pairs = parent(root, &path).map_err(at)?;
                match pairs.iter_mut().find(|(k, _)| k.as_str() == Some(last)) {
                    Some((_, Val::List(items))) => items.push(Val::Map(Vec::new())),
                    Some(_) => return Err(at(format!("`{}` is both a value and an array of tables", path.join(".")))),
                    None => pairs.push((Val::str(last.as_str()), Val::List(vec![Val::Map(Vec::new())]))),
                }
                table = path;
            } else if self.eat("[") {
                let path = self.key()?;
                if !self.eat("]") {
                    return Err(self.fail("a table's name is not closed"));
                }
                self.line_end()?;
                let mut t = &mut *root;
                for key in &path {
                    t = child(t, key).map_err(at)?;
                }
                table = path;
            } else {
                let key = self.key()?;
                if !self.eat("=") {
                    return Err(self.fail("a key has no `=`"));
                }
                self.ws();
                let value = self.value(0)?;
                self.line_end()?;
                set(root, &[table.clone(), key].concat(), value).map_err(at)?;
            }
        }
    }

    /// A key, dotted or not: bare words and quoted parts.
    fn key(&mut self) -> Result<Vec<String>, String> {
        let mut parts = Vec::new();
        loop {
            self.ws();
            let part = match self.peek() {
                Some('"' | '\'') => self.string()?,
                _ => {
                    let rest = self.rest();
                    let n =
                        rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(rest.len());
                    if n == 0 {
                        return Err(self.fail("a key is missing"));
                    }
                    self.i += n;
                    rest[..n].to_string()
                }
            };
            parts.push(part);
            self.ws();
            if !self.eat(".") {
                return Ok(parts);
            }
            if parts.len() > DEPTH {
                return Err(self.fail("a key's path is too deep"));
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Val, String> {
        if depth > DEPTH {
            return Err(self.fail("nested too deep"));
        }
        match self.peek() {
            Some('"' | '\'') => self.string().map(Val::Str),
            Some('[') => {
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    self.blank();
                    match self.peek() {
                        Some(']') => {
                            self.i += 1;
                            return Ok(Val::List(items));
                        }
                        Some(',') if !items.is_empty() => self.i += 1,
                        Some(_) => items.push(self.value(depth + 1)?),
                        None => return Err(self.fail("an array is not closed")),
                    }
                }
            }
            Some('{') => {
                self.i += 1;
                let mut table = Val::Map(Vec::new());
                loop {
                    self.blank();
                    match self.peek() {
                        Some('}') => {
                            self.i += 1;
                            return Ok(table);
                        }
                        Some(',') => self.i += 1,
                        Some(_) => {
                            let key = self.key()?;
                            if !self.eat("=") {
                                return Err(self.fail("a key has no `=`"));
                            }
                            self.ws();
                            let value = self.value(depth + 1)?;
                            set(&mut table, &key, value).map_err(|e| self.fail(&e))?;
                        }
                        None => return Err(self.fail("an inline table is not closed")),
                    }
                }
            }
            _ => {
                // A number, a date, a boolean: as written, to its end.
                let rest = self.rest();
                let n = rest.find([',', ']', '}', '\n', '\r', '#']).unwrap_or(rest.len());
                let word = rest[..n].trim_end();
                let plain = !word.is_empty()
                    && word.chars().all(|c| c.is_ascii_alphanumeric() || "+-_.: ".contains(c))
                    && word.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.');
                if !plain {
                    return Err(self.fail("a value is missing or is no TOML value"));
                }
                self.i += word.len();
                Ok(match word {
                    "true" => Val::Bool(true),
                    "false" => Val::Bool(false),
                    _ => Val::Raw(word.to_string()),
                })
            }
        }
    }

    /// A string of any of the four kinds, its escapes decoded.
    fn string(&mut self) -> Result<String, String> {
        for (quote, literal) in [("\"\"\"", false), ("'''", true)] {
            if self.eat(quote) {
                // A line end right after the opening is not content.
                if !self.eat("\r\n") {
                    self.eat("\n");
                }
                let body = self.rest();
                let mut end = if literal { body.find(quote) } else { closing(body) }
                    .ok_or_else(|| self.fail("a multi-line string is not closed"))?;
                // Up to two quotes may sit just inside the closing three.
                let mut extra = 0;
                while extra < 2 && body[end + 3..].starts_with(&quote[..1]) {
                    end += 1;
                    extra += 1;
                }
                self.i += end + 3;
                return Ok(if literal { body[..end].to_string() } else { unescape(&body[..end], true) });
            }
        }
        if self.eat("'") {
            let body = self.rest();
            let end = body
                .find(['\'', '\n'])
                .filter(|e| body[*e..].starts_with('\''))
                .ok_or_else(|| self.fail("a string is not closed"))?;
            self.i += end + 1;
            return Ok(body[..end].to_string());
        }
        self.i += 1;
        let body = self.rest();
        let mut escaped = false;
        for (at, c) in body.char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => {
                    self.i += at + 1;
                    return Ok(unescape(&body[..at], false));
                }
                '\n' => break,
                _ => {}
            }
        }
        Err(self.fail("a string is not closed"))
    }
}

/// Where a multi-line basic string's closing `"""` is: past escapes.
fn closing(body: &str) -> Option<usize> {
    let b = body.as_bytes();
    let mut at = 0;
    while at < b.len() {
        match b[at] {
            b'\\' => at += 2,
            b'"' if b[at..].starts_with(b"\"\"\"") => return Some(at),
            _ => at += 1,
        }
    }
    None
}

/// A basic string's escapes; in a multi-line one a backslash at a
/// line's end joins it to the next line's first word.
fn unescape(raw: &str, multiline: bool) -> String {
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
        let hex = |n: usize, chars: &mut std::iter::Peekable<std::str::Chars>| {
            let digits: String = chars.by_ref().take(n).collect();
            u32::from_str_radix(&digits, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}')
        };
        match chars.next() {
            Some('b') => out.push('\u{8}'),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('f') => out.push('\u{c}'),
            Some('r') => out.push('\r'),
            Some('e') => out.push('\u{1b}'),
            Some('u') => out.push(hex(4, &mut chars)),
            Some('U') => out.push(hex(8, &mut chars)),
            Some('x') => out.push(hex(2, &mut chars)),
            Some(c) if multiline && c.is_whitespace() => {
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
            }
            Some(c) => out.push(c),
            None => out.push('\\'),
        }
    }
    out
}
