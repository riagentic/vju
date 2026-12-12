//! Syntax colours for the text view: a text and its language in, token
//! spans out. Not a parser: each language is a row of data ([`Grammar`]:
//! its comments, its strings, its words, a few flags) read by one lexer,
//! so a wrong guess costs a colour, never the text. Pure, linear in the
//! text (every look ahead that may fail is bounded), and no input makes
//! it panic: every offset is checked.

mod langs;

use crate::registry;
use std::collections::HashMap;
use std::sync::OnceLock;

/// What a token is; the window gives each kind a colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Comment,
    String,
    Number,
    Keyword,
    Type,
    Builtin,
    /// A function's name, where it is defined or called.
    Func,
    /// `true`, `nil`, a symbol, an entity.
    Const,
    /// `$name`, `@name`: a name its sigil marks.
    Var,
    Op,
    /// A markup tag: `<p`, `>`.
    Tag,
    /// A tag's attribute name.
    Attr,
    /// A setting's or a property's name.
    Key,
    /// A directive: `#include`, `@Override`, `<!DOCTYPE`, `{{`.
    Meta,
    /// A heading line of a prose format.
    Head,
}

impl Kind {
    /// The CSS class of a token of this kind (`assets/style.css`).
    pub const fn class(self) -> &'static str {
        match self {
            Kind::Comment => "tc",
            Kind::String => "ts",
            Kind::Number => "tn",
            Kind::Keyword => "tk",
            Kind::Type => "tt",
            Kind::Builtin => "tb",
            Kind::Func => "tf",
            Kind::Const => "tl",
            Kind::Var => "tv",
            Kind::Op => "to",
            Kind::Tag => "tg",
            Kind::Attr => "ta",
            Kind::Key => "ty",
            Kind::Meta => "tm",
            Kind::Head => "th",
        }
    }
}

/// One token: bytes `start..end` of the text, on character boundaries.
/// Spans come in order and never overlap; text between them is plain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

// ---- a grammar: one language, as data ----

/// A quoted form: a string, a character, a regex.
pub struct Q {
    open: &'static str,
    close: &'static str,
    kind: Kind,
    how: u8,
}

/// A backslash escapes the next character.
const ESC: u8 = 1;
/// May run over lines (else an open one ends with its line).
const MULTI: u8 = 2;
/// The closer written twice is itself (`'it''s'`).
const TWICE: u8 = 4;
/// A character literal: `'a'`, `'\n'`; an apostrophe that closes
/// nothing (a lifetime, a prime) is left alone.
const CHAR: u8 = 8;
/// Never right after a word: `don't` opens nothing.
const LEFT: u8 = 16;
/// The opener inside nests: `(a (b) c)`.
const PAIRS: u8 = 32;

const fn q(open: &'static str, close: &'static str, how: u8) -> Q {
    Q { open, close, kind: Kind::String, how }
}

/// What a line may begin with, and what that makes of it.
pub struct Rule {
    at: &'static str,
    /// Where a [`BLOCK`] rule's run ends.
    to: &'static str,
    kind: Kind,
    how: u8,
}

/// The whole line.
const LINE: u8 = 1;
/// The lead and the word after it; the rest of the line is read on.
const WORD: u8 = 2;
/// From the lead to its closer `to`, over lines.
const BLOCK: u8 = 4;
/// Only at column 0 (else after leading blanks too).
const COL0: u8 = 8;

const fn rule(at: &'static str, kind: Kind, how: u8) -> Rule {
    Rule { at, to: "", kind, how }
}

/// A language inside another: `<?php … ?>`, `{{ … }}`. No `lang`: the
/// whole run is one token of `kind`.
pub struct Embed {
    open: &'static str,
    close: &'static str,
    lang: &'static str,
    kind: Kind,
}

const fn embed(open: &'static str, close: &'static str, lang: &'static str) -> Embed {
    Embed { open, close, lang, kind: Kind::Meta }
}

/// One language. Word lists are space-separated (lowercase when the
/// language ignores case).
pub struct Grammar {
    /// What starts a comment that ends with its line.
    line: &'static [&'static str],
    /// Comments with an opener and a closer.
    block: &'static [(&'static str, &'static str)],
    quotes: &'static [Q],
    rules: &'static [Rule],
    embeds: &'static [Embed],
    /// A character that, before a name, makes it one token of a kind.
    sigils: &'static [(u8, Kind)],
    kw: &'static str,
    ty: &'static str,
    bi: &'static str,
    co: &'static str,
    /// Keywords the name after which is a function's (`fn`, `def`).
    defs: &'static str,
    /// Characters a name may start with, besides letters and `_`.
    start: &'static str,
    /// Characters a name may go on with, besides letters, digits and `_`.
    cont: &'static str,
    /// Letters that may prefix a string (`r"…"`, `f'…'`); `r` is raw.
    prefix: &'static str,
    flags: u32,
}

/// Keywords in any case.
const ICASE: u32 = 1;
/// Block comments nest.
const NEST: u32 = 1 << 1;
/// `CamelCase` is a type, `ALL_CAPS` a constant.
const CAPS: u32 = 1 << 2;
/// A name before `(` is a function.
const FUNC: u32 = 1 << 3;
/// A name after `(` is a function (Lisp).
const HEAD: u32 = 1 << 4;
/// `/…/` is a regex where a value cannot stand.
const REGEX: u32 = 1 << 5;
/// `<<EOF` here-documents, the marker quoted or in capitals.
const HEREDOC: u32 = 1 << 6;
/// Here-documents with any marker (shells).
const HEREDOC_ANY: u32 = 1 << 7;
/// Lua's long brackets: `[[…]]`, `--[==[…]==]`.
const LUA: u32 = 1 << 8;
/// Rust's raw strings: `r#"…"#`.
const RUSTRAW: u32 = 1 << 9;
/// C++'s raw strings: `R"x(…)x"`.
const CPPRAW: u32 = 1 << 10;
/// Words are prose: no keywords, numbers or operators.
const PROSE: u32 = 1 << 11;
/// A line's first name before `=` is a key.
const KEY_EQ: u32 = 1 << 12;
/// A line's first name before `: ` is a key.
const KEY_COLON: u32 = 1 << 13;
/// A line's first name is a key.
const KEY_FIRST: u32 = 1 << 14;
/// A string before `:` is a key (JSON).
const KEY_STR: u32 = 1 << 15;
/// `'` inside a number: `1'000`, `8'hFF`.
const NUM_TICK: u32 = 1 << 16;
/// `#` inside a number: `16#FF#`.
const NUM_HASH: u32 = 1 << 17;
/// `$FF` is a number.
const HEX_DOLLAR: u32 = 1 << 18;
/// `#fff` is a number inside braces (CSS colours).
const HEX_HASH: u32 = 1 << 19;
/// `&HFF` is a number.
const HEX_AMP: u32 = 1 << 20;
/// `%NAME%` is a variable.
const PCT_VAR: u32 = 1 << 21;
/// Tags and attributes, not code.
const MARKUP: u32 = 1 << 22;
/// A comment starts only where a word could: after a blank.
const COMMENT_WS: u32 = 1 << 23;
/// A comment starts only a line.
const COMMENT_BOL: u32 = 1 << 24;
/// `$(NAME)` is a variable.
const PAREN_VAR: u32 = 1 << 25;
/// A markup's `<script>` and `<style>` hold JavaScript and CSS.
const SCRIPTS: u32 = 1 << 26;
/// A keyword is one only as its line's first word.
const KW_LED: u32 = 1 << 27;
/// A capitalized name is a variable (Erlang, Prolog), not a type.
const CAPS_VAR: u32 = 1 << 28;

/// Nothing: plain text.
const PLAIN: Grammar = Grammar {
    line: &[],
    block: &[],
    quotes: &[],
    rules: &[],
    embeds: &[],
    sigils: &[],
    kw: "",
    ty: "",
    bi: "",
    co: "",
    defs: "",
    start: "",
    cont: "",
    prefix: "",
    flags: PROSE,
};

// ---- finding a grammar ----

/// Every grammar, each with the ids it answers to; the first is plain text.
fn table() -> &'static [&'static (&'static str, Grammar)] {
    static TABLE: OnceLock<Vec<&'static (&'static str, Grammar)>> = OnceLock::new();
    TABLE.get_or_init(|| langs::TABLES.iter().flat_map(|t| t.iter()).collect())
}

/// The grammar's place in the table, by its own id alone.
fn index(id: &str) -> Option<usize> {
    table().iter().position(|(ids, _)| ids.split(' ').any(|i| i == id))
}

/// The grammar for a language named by a format id, a whole file name or
/// an extension (`rust`, `Makefile`, `rs`, `c++`): a format with no
/// grammar of its own takes its container's (an SVG is XML).
fn lang(name: &str) -> Option<usize> {
    let name = name.trim().to_ascii_lowercase();
    let of = |f: &registry::Format| index(f.id).or_else(|| index(f.parent));
    index(&name)
        .or_else(|| registry::by_id(&name).and_then(of))
        .or_else(|| registry::by_name(&name).and_then(of))
        .or_else(|| registry::by_ext(&name).and_then(of))
}

/// Whether `lang` has a grammar (plain text has one: nothing).
pub fn known(name: &str) -> bool {
    lang(name).is_some()
}

/// Every grammar's words, by kind: made once.
fn words(li: usize) -> &'static HashMap<&'static str, Kind> {
    static WORDS: OnceLock<Vec<HashMap<&'static str, Kind>>> = OnceLock::new();
    let all = WORDS.get_or_init(|| {
        table()
            .iter()
            .map(|(_, g)| {
                let mut map = HashMap::new();
                // The first list a word is in names it: a keyword stays one.
                for (list, kind) in
                    [(g.co, Kind::Const), (g.bi, Kind::Builtin), (g.ty, Kind::Type), (g.kw, Kind::Keyword)]
                {
                    map.extend(list.split(' ').filter(|w| !w.is_empty()).map(|w| (w, kind)));
                }
                map
            })
            .collect()
    });
    &all[li]
}

/// The tokens of `text` read as `lang` (a format id, a file name, an
/// extension). An unknown language has none.
pub fn spans(text: &str, name: &str) -> Vec<Span> {
    let mut out = Vec::new();
    if let Some(li) = lang(name) {
        lex(text.as_bytes(), 0, li, &mut out);
    }
    out
}

fn lex(b: &[u8], base: usize, li: usize, out: &mut Vec<Span>) {
    if table()[li].1.flags & MARKUP != 0 { markup(b, base, li, out) } else { code(b, base, li, out) }
}

// ---- bytes ----

fn at(b: &[u8], i: usize) -> u8 {
    b.get(i).copied().unwrap_or(0)
}

fn starts(b: &[u8], i: usize, s: &str) -> bool {
    !s.is_empty() && b.get(i..i + s.len()).is_some_and(|w| w == s.as_bytes())
}

fn starts_nocase(b: &[u8], i: usize, s: &str) -> bool {
    !s.is_empty() && b.get(i..i + s.len()).is_some_and(|w| w.eq_ignore_ascii_case(s.as_bytes()))
}

/// Where `needle` next starts at or after `from`.
fn find(b: &[u8], from: usize, needle: &str) -> Option<usize> {
    let n = needle.as_bytes();
    let first = *n.first()?;
    let mut i = from;
    while let Some(p) = b.get(i..)?.iter().position(|c| *c == first) {
        if b[i + p..].starts_with(n) {
            return Some(i + p);
        }
        i += p + 1;
    }
    None
}

fn find_nocase(b: &[u8], from: usize, needle: &str) -> Option<usize> {
    let n = needle.as_bytes();
    (from..b.len().saturating_sub(n.len().saturating_sub(1))).find(|i| b[*i..*i + n.len()].eq_ignore_ascii_case(n))
}

/// The end of the line `i` is on: its `\n`, or the text's end.
fn eol(b: &[u8], i: usize) -> usize {
    b.get(i..).and_then(|r| r.iter().position(|c| *c == b'\n')).map_or(b.len(), |p| i + p)
}

fn blank(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r')
}

/// A byte of a word in any language: a letter, a digit, `_`, or a part
/// of a character past ASCII (so no token ever splits one).
fn wordy(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

fn push(out: &mut Vec<Span>, base: usize, start: usize, end: usize, kind: Kind) {
    if end > start {
        out.push(Span { start: base + start, end: base + end, kind });
    }
}

// ---- code ----

/// How far a look ahead that may find nothing goes.
const NEAR: usize = 256;

impl Grammar {
    fn is(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    fn starts_name(&self, c: u8) -> bool {
        c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 || self.start.as_bytes().contains(&c)
    }

    fn in_name(&self, c: u8) -> bool {
        wordy(c) || self.cont.as_bytes().contains(&c) || self.start.as_bytes().contains(&c)
    }

    /// The end of the name starting at `i`.
    fn name_end(&self, b: &[u8], mut i: usize) -> usize {
        while i < b.len() && self.in_name(b[i]) {
            i += 1;
        }
        i
    }

    /// A comment starting at `i`: its end.
    fn comment(&self, b: &[u8], i: usize) -> Option<usize> {
        if self.is(LUA)
            && starts(b, i, "--[")
            && let Some(end) = long_bracket(b, i + 2)
        {
            return Some(end);
        }
        // The longer opener first: `#[` before `#`.
        for (open, close) in self.block {
            if starts(b, i, open) {
                return Some(self.block_end(b, i + open.len(), open, close));
            }
        }
        for s in self.line {
            let hit = if self.is(ICASE) { starts_nocase(b, i, s) } else { starts(b, i, s) };
            // A comment that is a word (`rem`) ends as a word does.
            let wordlike = s.as_bytes().last().is_some_and(|c| c.is_ascii_alphabetic());
            if hit && !(wordlike && wordy(at(b, i + s.len()))) {
                return Some(eol(b, i));
            }
        }
        None
    }

    /// Where a block comment whose opener ended at `i` closes.
    fn block_end(&self, b: &[u8], mut i: usize, open: &str, close: &str) -> usize {
        let mut depth = 1usize;
        while i < b.len() {
            if starts(b, i, close) {
                i += close.len();
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            } else if self.is(NEST) && starts(b, i, open) {
                i += open.len();
                depth += 1;
            } else {
                i += 1;
            }
        }
        b.len()
    }

    /// A quoted form opening at `i`: its end and kind.
    fn quote(&self, b: &[u8], i: usize) -> Option<(usize, Kind)> {
        for q in self.quotes {
            if !starts(b, i, q.open) || (q.how & LEFT != 0 && i > 0 && wordy(b[i - 1])) {
                continue;
            }
            if q.how & CHAR != 0 {
                return char_end(b, i).map(|end| (end, q.kind));
            }
            return Some((quoted(b, i + q.open.len(), q, q.how), q.kind));
        }
        None
    }
}

/// The end of a quoted run whose opener ended at `i`.
fn quoted(b: &[u8], mut i: usize, q: &Q, how: u8) -> usize {
    let close = q.close;
    let mut depth = 1usize;
    while i < b.len() {
        let c = b[i];
        if how & ESC != 0 && c == b'\\' {
            // An escaped line end goes on with the next line.
            i += 2;
        } else if starts(b, i, close) {
            i += close.len();
            depth -= 1;
            if how & TWICE != 0 && starts(b, i, close) {
                (i, depth) = (i + close.len(), depth + 1);
            } else if depth == 0 {
                return i;
            }
        } else if how & PAIRS != 0 && starts(b, i, q.open) {
            (i, depth) = (i + q.open.len(), depth + 1);
        } else if c == b'\n' && how & MULTI == 0 {
            return i;
        } else {
            i += 1;
        }
    }
    b.len()
}

/// A character literal at `i` (`'a'`, `'\n'`, `'\u{1F600}'`): its end.
fn char_end(b: &[u8], i: usize) -> Option<usize> {
    let j = i + 1;
    if at(b, j) == b'\\' {
        return (j + 2..(j + 12).min(b.len())).find(|k| b[*k] == b'\'').map(|k| k + 1);
    }
    let len = match at(b, j) {
        0..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    };
    (at(b, j) != b'\'' && at(b, j) != b'\n' && at(b, j + len) == b'\'').then_some(j + len + 1)
}

/// Lua's long bracket opening at `i` (`[[`, `[==[`): the end of its run.
fn long_bracket(b: &[u8], i: usize) -> Option<usize> {
    if at(b, i) != b'[' {
        return None;
    }
    let level = b.get(i + 1..)?.iter().take(NEAR).take_while(|c| **c == b'=').count();
    if at(b, i + 1 + level) != b'[' {
        return None;
    }
    let mut j = i + 2 + level;
    while let Some(p) = b.get(j..)?.iter().position(|c| *c == b']') {
        let k = j + p;
        if b[k + 1..].iter().take(level).all(|c| *c == b'=') && at(b, k + 1 + level) == b']' {
            return Some(k + 2 + level);
        }
        j = k + 1;
    }
    Some(b.len())
}

/// A number starting at `i`: its end.
fn number(b: &[u8], i: usize, g: &Grammar) -> usize {
    let hex = at(b, i) == b'0' && matches!(at(b, i + 1), b'x' | b'X');
    let mut dot = false;
    let mut j = i + 1;
    while j < b.len() {
        let c = b[j];
        let ok = match c {
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'_' => true,
            b'.' => !dot && !hex && at(b, j + 1).is_ascii_digit(),
            b'+' | b'-' => {
                let before = b[j - 1].to_ascii_lowercase();
                (before == b'e' && !hex || before == b'p' && hex) && at(b, j + 1).is_ascii_digit()
            }
            b'\'' => g.is(NUM_TICK) && at(b, j + 1).is_ascii_alphanumeric(),
            b'#' => g.is(NUM_HASH),
            _ => false,
        };
        if !ok {
            break;
        }
        dot |= c == b'.';
        j += 1;
    }
    j
}

/// Where the here-document whose body starts at `i` ends: after the line
/// that is its marker.
fn heredoc_end(b: &[u8], mut i: usize, marker: &[u8]) -> usize {
    while i < b.len() {
        let end = eol(b, i);
        if b[i..end].trim_ascii() == marker {
            return end;
        }
        i = end + 1;
    }
    b.len()
}

/// A here-document's marker after `<<` at `i` (`<<EOF`, `<<-'EOF'`,
/// `<<~EOS`, `<<<EOT`): its bytes, and where the opener ends.
fn heredoc_marker(b: &[u8], i: usize, any: bool) -> Option<(usize, usize, usize)> {
    let mut j = i + 2;
    if at(b, j) == b'<' {
        j += 1;
    }
    if matches!(at(b, j), b'-' | b'~') {
        j += 1;
    }
    let quote = matches!(at(b, j), b'"' | b'\'').then(|| at(b, j));
    j += usize::from(quote.is_some());
    let start = j;
    while j < b.len() && j - start < NEAR && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
        j += 1;
    }
    let lead = at(b, start);
    let named = j > start && (any || quote.is_some() || lead.is_ascii_uppercase() || lead == b'_');
    if !named || lead.is_ascii_digit() || quote.is_some_and(|q| at(b, j) != q) {
        return None;
    }
    Some((start, j, j + usize::from(quote.is_some())))
}

/// A regex literal at `i` (`/…/flags`), closed on its line and near.
fn regex_end(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    let mut class = false;
    while j < b.len() && j - i < NEAR {
        match b[j] {
            b'\n' => return None,
            b'\\' => j += 1,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => {
                j += 1;
                while j < b.len() && b[j].is_ascii_alphabetic() {
                    j += 1;
                }
                return Some(j);
            }
            _ => {}
        }
        j += 1;
    }
    None
}

fn is_op(c: u8) -> bool {
    matches!(c, b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'<' | b'>' | b'!' | b'&' | b'|' | b'^' | b'~' | b'?' | b':')
}

/// `CamelCase` (a type) or `ALL_CAPS` (a constant), if either.
fn caps(w: &[u8]) -> Option<Kind> {
    if !w.first()?.is_ascii_uppercase() {
        return None;
    }
    // One capital or two are a type too: `T`, `IO`.
    if w.len() <= 2 || w.iter().any(u8::is_ascii_lowercase) {
        return Some(Kind::Type);
    }
    Some(Kind::Const)
}

/// The lexer for code, config and prose: comments, quoted forms, numbers,
/// names by their word lists, sigils, operators.
fn code(b: &[u8], base: usize, li: usize, out: &mut Vec<Span>) {
    let g = &table()[li].1;
    let words = words(li);
    let n = b.len();
    let mut i = 0;
    // Nothing but blanks on this line yet, and where the line began.
    let (mut first, mut line_start) = (true, 0);
    // The last token was a value (a `/` after it divides), or a keyword
    // that names what follows.
    let (mut value, mut def) = (false, false);
    // No name, number or string on this line yet: the next may be its key.
    let mut unnamed = true;
    let mut depth = 0usize;
    let mut heredoc: Option<(usize, usize)> = None;
    while i < n {
        let c = b[i];
        if c == b'\n' {
            i += 1;
            if let Some((ms, me)) = heredoc.take() {
                let end = heredoc_end(b, i, &b[ms..me]);
                push(out, base, i, end, Kind::String);
                i = end;
            }
            (first, unnamed, line_start, value) = (true, true, i, false);
            continue;
        }
        if blank(c) {
            i += 1;
            continue;
        }
        let (led, spaced) = (first, i == line_start || blank(b[i - 1]));
        first = false;
        if led {
            // A lead that is a word (`rem`) ends as a word does.
            let hit = g.rules.iter().find(|r| {
                (r.how & COL0 == 0 || i == line_start)
                    && if g.is(ICASE) { starts_nocase(b, i, r.at) } else { starts(b, i, r.at) }
                    && !(r.at.as_bytes().last().is_some_and(u8::is_ascii_alphabetic) && wordy(at(b, i + r.at.len())))
            });
            if let Some(r) = hit {
                let end = if r.how & LINE != 0 {
                    eol(b, i)
                } else if r.how & BLOCK != 0 {
                    let from = i + r.at.len();
                    let close = if g.is(ICASE) { find_nocase(b, from, r.to) } else { find(b, from, r.to) };
                    close.map_or(n, |p| p + r.to.len())
                } else {
                    let mut j = i + r.at.len();
                    while j < n && (wordy(b[j]) || b[j] == b'-') {
                        j += 1;
                    }
                    j
                };
                push(out, base, i, end, r.kind);
                i = end;
                continue;
            }
        }
        // A comment, where this language lets one start.
        let may = if g.is(COMMENT_BOL) { led } else { !g.is(COMMENT_WS) || spaced };
        if may && let Some(end) = g.comment(b, i) {
            push(out, base, i, end, Kind::Comment);
            i = end;
            continue;
        }
        if g.is(HEREDOC | HEREDOC_ANY)
            && starts(b, i, "<<")
            && heredoc.is_none()
            && let Some((ms, me, end)) = heredoc_marker(b, i, g.is(HEREDOC_ANY))
        {
            push(out, base, i, end, Kind::String);
            heredoc = Some((ms, me));
            (i, value) = (end, true);
            continue;
        }
        if g.is(LUA)
            && let Some(end) = long_bracket(b, i)
        {
            push(out, base, i, end, Kind::String);
            (i, value) = (end, true);
            continue;
        }
        let heads = unnamed;
        unnamed &= !(c.is_ascii_digit() || g.starts_name(c));
        if let Some((end, kind)) = g.quote(b, i) {
            unnamed = false;
            // A string that names what follows it: `"key": …`.
            let mut after = end;
            while after < n && blank(b[after]) {
                after += 1;
            }
            let key = g.is(KEY_STR) && kind == Kind::String && at(b, after) == b':';
            push(out, base, i, end, if key { Kind::Key } else { kind });
            (i, value) = (end, true);
            continue;
        }
        let prose = g.is(PROSE);
        // A number: a digit, or a point before one where no value stands.
        let digit = c.is_ascii_digit() || c == b'.' && !value && at(b, i + 1).is_ascii_digit();
        let hex = c == b'$' && g.is(HEX_DOLLAR) && at(b, i + 1).is_ascii_hexdigit()
            || c == b'&' && g.is(HEX_AMP) && matches!(at(b, i + 1), b'h' | b'H' | b'o' | b'O')
            || c == b'#' && g.is(HEX_HASH) && depth > 0 && at(b, i + 1).is_ascii_hexdigit();
        if digit || hex {
            let end = if hex { g.name_end(b, i + 1).max(i + 2) } else { number(b, i, g) };
            if !prose {
                push(out, base, i, end, Kind::Number);
            }
            (i, value) = (end, true);
            continue;
        }
        if g.starts_name(c) {
            let end = g.name_end(b, i + 1);
            let w = &b[i..end];
            // A prefixed string: `r"…"`, `b'…'`, `R"x(…)x"`, `r#"…"#`.
            if !g.prefix.is_empty()
                && w.len() <= 3
                && w.iter().all(|c| g.prefix.as_bytes().contains(c))
                && let Some(close) = prefixed(g, b, w, end)
            {
                push(out, base, i, close, Kind::String);
                (i, value) = (close, true);
                continue;
            }
            let mut after = end;
            while after < n && blank(b[after]) {
                after += 1;
            }
            let mut low = [0u8; 40];
            let word = match (g.is(ICASE), low.get_mut(..w.len())) {
                (true, Some(low)) => {
                    low.copy_from_slice(w);
                    low.make_ascii_lowercase();
                    &*low
                }
                _ => w,
            };
            let listed = std::str::from_utf8(word).ok().and_then(|w| words.get(w).copied());
            let next = at(b, after);
            let kind = if prose {
                None
            } else if listed == Some(Kind::Keyword) && (led || !g.is(KW_LED)) {
                listed
            } else if def && listed.is_none() {
                // What a keyword defines: a function, or a type by its capital.
                caps(w).filter(|k| g.is(CAPS) && *k == Kind::Type && at(b, end) != b'(').or(Some(Kind::Func))
            } else if listed.is_some_and(|k| k != Kind::Keyword) {
                listed
            } else if heads
                && (g.is(KEY_FIRST)
                    || g.is(KEY_EQ) && next == b'=' && !matches!(at(b, after + 1), b'=' | b'~')
                    || g.is(KEY_EQ) && matches!(next, b':' | b'+' | b'?') && at(b, after + 1) == b'='
                    || g.is(KEY_COLON)
                        && at(b, end) == b':'
                        && matches!(at(b, end + 1), b' ' | b'\t' | b'\n' | b'\r' | 0))
            {
                Some(Kind::Key)
            } else if g.is(FUNC) && at(b, end) == b'(' || g.is(HEAD) && i > 0 && b[i - 1] == b'(' {
                Some(Kind::Func)
            } else if g.is(CAPS_VAR) {
                (w[0].is_ascii_uppercase() || w[0] == b'_').then_some(Kind::Var)
            } else if g.is(CAPS) {
                caps(w)
            } else {
                None
            };
            if let Some(kind) = kind {
                push(out, base, i, end, kind);
            }
            let keyword = kind == Some(Kind::Keyword);
            // A type between the keyword and the name it defines: `cdef int f`.
            def = keyword && std::str::from_utf8(word).is_ok_and(|w| g.defs.split(' ').any(|d| d == w))
                || def && listed.is_some() && !keyword;
            (i, value) = (end, !keyword && kind != Some(Kind::Key));
            continue;
        }
        def = false;
        if let Some(end) = sigil(g, b, i, value) {
            push(out, base, i, end.0, end.1);
            (i, value) = (end.0, true);
            continue;
        }
        if c == b'/'
            && g.is(REGEX)
            && !value
            && let Some(end) = regex_end(b, i)
        {
            push(out, base, i, end, Kind::String);
            (i, value) = (end, true);
            continue;
        }
        if is_op(c) && !prose {
            let mut end = i + 1;
            // A run of signs, up to where a comment or a marked name starts.
            while end < n && is_op(b[end]) && g.comment(b, end).is_none() && sigil(g, b, end, false).is_none() {
                end += 1;
            }
            push(out, base, i, end, Kind::Op);
            (i, value) = (end, false);
            continue;
        }
        match c {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        // What follows `{`, `[`, `;` or `,` may be a key again.
        unnamed |= matches!(c, b'{' | b'[' | b';' | b',');
        value = matches!(c, b')' | b']' | b'}');
        i += 1;
    }
}

/// A string whose prefix `w` ended at `i`: its end.
fn prefixed(g: &Grammar, b: &[u8], w: &[u8], i: usize) -> Option<usize> {
    let raw = w.iter().any(|c| matches!(c, b'r' | b'R'));
    if g.is(RUSTRAW) && raw {
        let hashes = b.get(i..)?.iter().take(NEAR).take_while(|c| **c == b'#').count();
        if at(b, i + hashes) != b'"' {
            return None;
        }
        let mut j = i + hashes + 1;
        while let Some(p) = b.get(j..)?.iter().position(|c| *c == b'"') {
            let k = j + p + 1;
            if b[k..].iter().take(hashes).filter(|c| **c == b'#').count() == hashes {
                return Some(k + hashes);
            }
            j = k;
        }
        return Some(b.len());
    }
    if g.is(CPPRAW) && raw && at(b, i) == b'"' {
        let open = (i + 1..(i + 18).min(b.len())).find(|k| b[*k] == b'(')?;
        let mut j = open + 1;
        while let Some(p) = b.get(j..)?.iter().position(|c| *c == b')') {
            let k = j + p + 1;
            if b[k..].starts_with(&b[i + 1..open]) && at(b, k + open - i - 1) == b'"' {
                return Some(k + open - i);
            }
            j = k;
        }
        return Some(b.len());
    }
    let q = g.quotes.iter().find(|q| starts(b, i, q.open) && q.how & CHAR == 0)?;
    Some(quoted(b, i + q.open.len(), q, if raw { q.how & !ESC } else { q.how }))
}

/// A name its sigil marks, at `i`: its end and kind.
fn sigil(g: &Grammar, b: &[u8], i: usize, value: bool) -> Option<(usize, Kind)> {
    let c = b[i];
    if c == b'%' && g.is(PCT_VAR) {
        let end = g.name_end(b, i + 1);
        if end > i + 1 && at(b, end) == b'%' {
            return Some((end + 1, Kind::Var));
        }
    }
    let kind = g.sigils.iter().find(|(s, _)| *s == c)?.1;
    if c == b'\\' {
        // A command (`\section`), or one escaped character (`\%`).
        let letters = b[i + 1..].iter().take_while(|c| c.is_ascii_alphabetic() || **c == b'@').count();
        return match letters {
            0 if at(b, i + 1) > b' ' => {
                Some((i + 2 + b[i + 2..].iter().take_while(|c| **c & 0xc0 == 0x80).count(), kind))
            }
            0 => None,
            n => Some((i + 1 + n, kind)),
        };
    }
    let before = if i > 0 { b[i - 1] } else { b' ' };
    let mut j = i + 1;
    if at(b, j) == c && c != b':' {
        j += 1;
    }
    let next = at(b, j);
    match c {
        // `a::b` and `a ? b : c` are no symbols; `a@b` is no name.
        b':' if wordy(before) || before == b':' || before == b')' || next == b':' => return None,
        b'$' => {}
        _ if wordy(before) || value && matches!(c, b'%' | b'&' | b'*') && next != b'{' => return None,
        _ => {}
    }
    if g.starts_name(next) || next.is_ascii_digit() && c != b':' {
        return Some((g.name_end(b, j), kind));
    }
    // A braced name (`${x}`, `%{x}`), a shell's or a makefile's own.
    let closer = match next {
        b'{' if matches!(c, b'$' | b'%' | b'@' | b'&') => b'}',
        b'(' if c == b'$' && g.is(PAREN_VAR) => b')',
        b'@' | b'*' | b'#' | b'?' | b'!' | b'$' | b'<' | b'^' | b'-' if c == b'$' => return Some((j + 1, kind)),
        _ => return None,
    };
    let end = (j + 1..(j + NEAR).min(b.len())).find(|k| b[*k] == closer || b[*k] == b'\n')?;
    if b[end] == closer {
        return Some((end + 1, kind));
    }
    None
}

// ---- markup ----

/// The embedded run opening at `i`, lexed: its end.
fn embedded(g: &Grammar, b: &[u8], base: usize, i: usize, out: &mut Vec<Span>) -> Option<usize> {
    let e = g.embeds.iter().find(|e| starts(b, i, e.open))?;
    let inner = i + e.open.len();
    let close = find(b, inner, e.close);
    let end = close.map_or(b.len(), |c| c + e.close.len());
    match index(e.lang) {
        Some(li) => {
            push(out, base, i, inner, e.kind);
            let stop = close.unwrap_or(b.len());
            lex(&b[inner..stop], base + inner, li, out);
            push(out, base, stop, end, e.kind);
        }
        None => push(out, base, i, end, e.kind),
    }
    Some(end)
}

/// The lexer for markup: tags, attributes and their values, comments,
/// entities; the languages its tags and delimiters embed.
fn markup(b: &[u8], base: usize, li: usize, out: &mut Vec<Span>) {
    let g = &table()[li].1;
    let n = b.len();
    let mut i = 0;
    while i < n {
        if let Some(end) = embedded(g, b, base, i, out) {
            i = end;
            continue;
        }
        let c = b[i];
        if c == b'&' {
            // An entity: `&amp;`, `&#x20;`.
            let end = (i + 1..(i + 12).min(n)).find(|k| !(b[*k].is_ascii_alphanumeric() || b[*k] == b'#'));
            if let Some(end) = end.filter(|e| b[*e] == b';' && *e > i + 1) {
                push(out, base, i, end + 1, Kind::Const);
                i = end + 1;
                continue;
            }
        }
        if c != b'<' {
            i += 1;
            continue;
        }
        if starts(b, i, "<!--") {
            let end = find(b, i + 4, "-->").map_or(n, |p| p + 3);
            push(out, base, i, end, Kind::Comment);
            i = end;
            continue;
        }
        if starts(b, i, "<![CDATA[") {
            let end = find(b, i + 9, "]]>").map_or(n, |p| p + 3);
            push(out, base, i, end, Kind::String);
            i = end;
            continue;
        }
        let lead = at(b, i + 1);
        let declaration = matches!(lead, b'!' | b'?');
        let name = i + 1 + usize::from(lead == b'/' || declaration);
        if !at(b, name).is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let mut j = name;
        while j < n && !blank(b[j]) && !matches!(b[j], b'\n' | b'>' | b'/' | b'<') {
            j += 1;
        }
        let tag = &b[name..j];
        push(out, base, i, j, if declaration { Kind::Meta } else { Kind::Tag });
        i = tag_body(g, b, base, j, declaration, out);
        // What a script or a style holds is no markup.
        let holds = [("script", "javascript"), ("style", "css")]
            .into_iter()
            .find(|(t, _)| tag.eq_ignore_ascii_case(t.as_bytes()));
        if let Some((t, inner)) = holds.filter(|_| g.is(SCRIPTS) && lead != b'/' && at(b, i.saturating_sub(2)) != b'/')
            && let Some(li) = index(inner)
        {
            let end = find_nocase(b, i, &format!("</{t}")).unwrap_or(n);
            lex(&b[i..end], base + i, li, out);
            i = end;
        }
    }
}

/// A tag's attributes, from `i` to its `>`: the end, past it.
fn tag_body(g: &Grammar, b: &[u8], base: usize, mut i: usize, declaration: bool, out: &mut Vec<Span>) -> usize {
    let n = b.len();
    let mut assigned = false;
    while i < n {
        if let Some(end) = embedded(g, b, base, i, out) {
            i = end;
            continue;
        }
        match b[i] {
            b'<' => return i,
            b'>' => {
                // The closer with its `/` or `?`: `/>`, `?>`.
                let from = i - usize::from(matches!(b[i - 1], b'/' | b'?'));
                push(out, base, from, i + 1, if declaration { Kind::Meta } else { Kind::Tag });
                return i + 1;
            }
            b'=' => (assigned, i) = (true, i + 1),
            q @ (b'"' | b'\'') => {
                // A value, with what a template put inside it.
                let mut from = i;
                i += 1;
                while i < n && b[i] != q {
                    match embedded_after(g, b, base, from, i, out) {
                        Some(end) => (from, i) = (end, end),
                        None => i += 1,
                    }
                }
                i = (i + 1).min(n);
                push(out, base, from, i, Kind::String);
                assigned = false;
            }
            c if blank(c) || c == b'\n' || c == b'/' || c == b'?' => i += 1,
            _ => {
                let start = i;
                while i < n && !blank(b[i]) && !matches!(b[i], b'\n' | b'=' | b'>' | b'<' | b'"' | b'\'') {
                    if matches!(b[i], b'/' | b'?') && at(b, i + 1) == b'>' {
                        break;
                    }
                    i += 1;
                }
                i = i.max(start + 1);
                push(out, base, start, i, if assigned { Kind::String } else { Kind::Attr });
                assigned = false;
            }
        }
    }
    n
}

/// An embedded run at `i` inside a quoted value begun at `from`: the
/// value so far is a string, then the run; its end.
fn embedded_after(g: &Grammar, b: &[u8], base: usize, from: usize, i: usize, out: &mut Vec<Span>) -> Option<usize> {
    g.embeds.iter().find(|e| starts(b, i, e.open))?;
    push(out, base, from, i, Kind::String);
    embedded(g, b, base, i, out)
}

// ---- the page ----

/// Lines per block of the page: a block out of sight is not laid out.
pub const LINES: usize = 100;

/// How much of a text is coloured: past this it is plain (and says so).
pub const CAP: usize = 1024 * 1024;

fn escape(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            // The page's parser has no place for a NUL.
            '\0' => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
}

/// `text[from..to]` with its tokens as elements, the spans' cursor moved on.
fn tokens(out: &mut String, text: &str, from: usize, to: usize, spans: &[Span], at: &mut usize) {
    let mut pos = from;
    while let Some(s) = spans.get(*at).filter(|s| s.start < to) {
        let (start, end) = (s.start.max(pos), s.end.min(to));
        if let (Some(plain), Some(token)) = (text.get(pos..start), text.get(start..end)) {
            escape(out, plain);
            out.push_str("<span class=\"");
            out.push_str(s.kind.class());
            out.push_str("\">");
            escape(out, token);
            out.push_str("</span>");
            pos = end;
        }
        if s.end > to {
            break;
        }
        *at += 1;
    }
    escape(out, text.get(pos..to).unwrap_or_default());
}

/// A text as the page's HTML: every line numbered (`<i n="7">`), its
/// tokens as `<span class="tk">`, in blocks of [`LINES`] lines. The text
/// itself is escaped: nothing in it is markup. Only the first [`CAP`]
/// bytes are coloured.
pub fn page(text: &str, lang: &str) -> String {
    let head = if text.len() > CAP { text.get(..eol(text.as_bytes(), CAP)).unwrap_or(text) } else { text };
    let spans = spans(head, lang);
    let mut out = String::with_capacity(text.len() + text.len() / 2 + spans.len() * 24);
    let (mut at, mut from) = (0, 0);
    for (n, line) in text.split_inclusive('\n').enumerate() {
        if n % LINES == 0 {
            out.push_str(if n == 0 { "<div class=\"k\">" } else { "</div><div class=\"k\">" });
        }
        out.push_str("<i n=\"");
        out.push_str(&(n + 1).to_string());
        out.push_str("\"></i>");
        tokens(&mut out, text, from, from + line.len(), &spans, &mut at);
        from += line.len();
    }
    if !out.is_empty() {
        out.push_str("</div>");
    }
    out
}

/// A text's tokens as HTML and nothing else: no lines, no blocks (a code
/// fence in a page of prose).
pub fn inline(text: &str, lang: &str) -> String {
    let spans = spans(text, lang);
    let mut out = String::with_capacity(text.len() * 2);
    tokens(&mut out, text, 0, text.len(), &spans, &mut 0);
    out
}

/// A piece of a Markdown source: prose, or a fenced block of code in a
/// language with a grammar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    Prose(&'a str),
    Code { lang: &'a str, text: &'a str },
}

/// A Markdown source cut at its top-level code fences whose language has
/// a grammar, so each can be coloured; the rest stays Markdown. A fence
/// inside a list or a quote, or of an unknown language, stays in its prose.
pub fn fences(source: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut prose = 0;
    // An open fence: its ticks, its language (one with a grammar), where
    // it and its text start.
    let mut open: Option<(&str, Option<&str>, usize, usize)> = None;
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        let (start, end) = (at, at + line.len());
        at = end;
        let body = line.trim_end();
        let lead = body.trim_start_matches(' ');
        let ticks = &lead[..lead.len() - lead.trim_start_matches(['`', '~']).len()];
        // At the margin only: an indented fence may be a list's.
        let fence = body.len() == lead.len() && ticks.len() >= 3 && ticks.bytes().all(|c| c == ticks.as_bytes()[0]);
        match open {
            None if fence => {
                let lang = lead[ticks.len()..].split_whitespace().next().unwrap_or("");
                // Plain text has a grammar and no colour: it stays prose.
                let known = lang.chars().all(|c| c.is_ascii_alphanumeric() || "+-#_.".contains(c))
                    && self::lang(lang).is_some_and(|li| li != 0);
                open = Some((ticks, known.then_some(lang), start, end));
            }
            Some((opener, lang, fence_start, text)) if fence && lead == ticks && ticks.starts_with(opener) => {
                if let Some(lang) = lang {
                    out.extend([
                        Piece::Prose(&source[prose..fence_start]),
                        Piece::Code { lang, text: &source[text..start] },
                    ]);
                    prose = end;
                }
                open = None;
            }
            _ => {}
        }
    }
    // A fence never closed is what Markdown makes of it: left in the prose.
    out.push(Piece::Prose(&source[prose..]));
    out.retain(|p| !matches!(p, Piece::Prose(s) if s.trim().is_empty()));
    out
}

#[cfg(test)]
mod samples;
#[cfg(test)]
mod tests;
