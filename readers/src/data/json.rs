//! Strict JSON into a value, every number kept as it is written: a
//! 30-digit integer or a long decimal is shown exactly, not as the
//! nearest float. Nesting past [`DEPTH`] is skipped over, never
//! followed down the stack.

use crate::dkit::{DEPTH, Val};

/// A parsed document, and whether values nested too deep were left out.
pub struct Parsed {
    pub value: Val,
    pub deep: bool,
}

pub fn parse(text: &str) -> Result<Parsed, String> {
    let mut p = P { s: text, b: text.as_bytes(), i: 0, deep: false };
    p.ws();
    let value = p.value(0)?;
    p.ws();
    if p.i < p.b.len() {
        return Err(p.fail("something after the document's end"));
    }
    Ok(Parsed { value, deep: p.deep })
}

struct P<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    deep: bool,
}

impl P<'_> {
    fn fail(&self, why: &str) -> String {
        let line = self.b[..self.i.min(self.b.len())].iter().filter(|b| **b == b'\n').count() + 1;
        format!("{why} at line {line}")
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Result<Val, String> {
        match self.peek() {
            Some(b'{' | b'[') if depth >= DEPTH => {
                self.skip()?;
                self.deep = true;
                Ok(Val::Raw(format!("nested deeper than {DEPTH}: not shown")))
            }
            Some(b'{') => {
                self.i += 1;
                let mut pairs = Vec::new();
                self.ws();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                    return Ok(Val::Map(pairs));
                }
                loop {
                    self.ws();
                    if self.peek() != Some(b'"') {
                        return Err(self.fail("a key is missing"));
                    }
                    let key = self.string()?;
                    self.ws();
                    if self.peek() != Some(b':') {
                        return Err(self.fail("a key has no `:`"));
                    }
                    self.i += 1;
                    self.ws();
                    pairs.push((Val::Str(key), self.value(depth + 1)?));
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(Val::Map(pairs));
                        }
                        _ => return Err(self.fail("an object is not closed")),
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.peek() == Some(b']') {
                    self.i += 1;
                    return Ok(Val::List(items));
                }
                loop {
                    self.ws();
                    items.push(self.value(depth + 1)?);
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Val::List(items));
                        }
                        _ => return Err(self.fail("a list is not closed")),
                    }
                }
            }
            Some(b'"') => self.string().map(Val::Str),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => {
                for (word, v) in [("true", Val::Bool(true)), ("false", Val::Bool(false)), ("null", Val::Null)] {
                    if self.b[self.i..].starts_with(word.as_bytes()) {
                        self.i += word.len();
                        return Ok(v);
                    }
                }
                Err(self.fail("a value is missing"))
            }
            None => Err(self.fail("a value is missing")),
        }
    }

    /// A number, by JSON's grammar, as its own digits.
    fn number(&mut self) -> Result<Val, String> {
        let start = self.i;
        let digits = |p: &mut Self| {
            let from = p.i;
            while matches!(p.peek(), Some(b'0'..=b'9')) {
                p.i += 1;
            }
            p.i > from
        };
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        let whole = self.i;
        if !digits(self) || (self.b[whole] == b'0' && self.i > whole + 1) {
            return Err(self.fail("a number is malformed"));
        }
        if self.peek() == Some(b'.') {
            self.i += 1;
            if !digits(self) {
                return Err(self.fail("a number is malformed"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !digits(self) {
                return Err(self.fail("a number is malformed"));
            }
        }
        Ok(Val::Raw(self.s[start..self.i].to_string()))
    }

    /// A string, from its opening quote past its closing one.
    fn string(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut out = String::new();
        let mut run = self.i;
        loop {
            match self.peek() {
                None => return Err(self.fail("a string is not closed")),
                Some(b'"') => {
                    out.push_str(&self.s[run..self.i]);
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    out.push_str(&self.s[run..self.i]);
                    self.i += 1;
                    let c = self.peek().ok_or_else(|| self.fail("a string is not closed"))?;
                    self.i += 1;
                    out.push(match c {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'"' | b'\\' | b'/' => c as char,
                        b'u' => {
                            let hi = self.hex4()?;
                            // A surrogate pair is one character.
                            let low = (0xd800..0xdc00).contains(&hi) && self.b[self.i..].starts_with(b"\\u");
                            let code = if low {
                                self.i += 2;
                                let lo = self.hex4()?;
                                0x10000 + ((hi - 0xd800) << 10) + (lo.wrapping_sub(0xdc00) & 0x3ff)
                            } else {
                                hi
                            };
                            char::from_u32(code).unwrap_or('\u{fffd}')
                        }
                        _ => return Err(self.fail("a string has an unknown escape")),
                    });
                    run = self.i;
                }
                Some(c) if c < 0x20 => return Err(self.fail("a string holds a raw control character")),
                Some(_) => self.i += 1,
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let digits = self.b.get(self.i..self.i + 4).and_then(|d| std::str::from_utf8(d).ok());
        let n = digits
            .and_then(|d| u32::from_str_radix(d, 16).ok())
            .ok_or_else(|| self.fail("a \\u escape is malformed"))?;
        self.i += 4;
        Ok(n)
    }

    /// Past a collection without building it: brackets counted, strings
    /// stepped over.
    fn skip(&mut self) -> Result<(), String> {
        let mut depth = 0usize;
        loop {
            match self.peek() {
                None => return Err(self.fail("a collection is not closed")),
                Some(b'"') => {
                    self.string()?;
                    continue;
                }
                Some(b'{' | b'[') => depth += 1,
                Some(b'}' | b']') => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        self.i += 1;
                        return Ok(());
                    }
                }
                Some(_) => {}
            }
            self.i += 1;
        }
    }
}

/// A value as compact JSON: a table cell's nested value.
pub fn compact(v: &Val, out: &mut String) {
    match v {
        Val::Str(s) => out.push_str(&serde_json::to_string(s).unwrap_or_default()),
        Val::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                compact(item, out);
            }
            out.push(']');
        }
        Val::Map(pairs) => {
            out.push('{');
            for (i, (k, item)) in pairs.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                compact(k, out);
                out.push(':');
                compact(item, out);
            }
            out.push('}');
        }
        other => out.push_str(&other.shown()),
    }
}
