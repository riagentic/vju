//! PostScript Type 1: the font program behind `eexec` is decrypted, its
//! charstrings are decrypted again and run — a small stack machine whose
//! moves, lines and curves are the glyph's outline. Nothing of PostScript
//! itself is executed: the private dictionary is read as the tokens every
//! Type 1 font writes. The stack, the steps and the subroutine depth are
//! bounded; a broken charstring is a glyph not drawn, never a panic.

use crate::font_draw::{Glyph, Seg};

/// The most bytes decrypted, glyphs and subroutines kept, steps one
/// glyph runs, values on its stack, and nested calls.
const PRIVATE_CAP: usize = 8 * 1024 * 1024;
const MAX_GLYPHS: usize = 20_000;
const MAX_SUBRS: usize = 20_000;
const MAX_STEPS: usize = 50_000;
const MAX_STACK: usize = 48;
const MAX_DEPTH: usize = 10;

/// Adobe's StandardEncoding: `(code, glyph name)`. A Type 1 font's
/// default encoding, the names `seac` builds accents from, and — in this
/// order, from 1 — a CFF's first standard strings.
pub(crate) const STANDARD: &[(u8, &str)] = &[
    (32, "space"),
    (33, "exclam"),
    (34, "quotedbl"),
    (35, "numbersign"),
    (36, "dollar"),
    (37, "percent"),
    (38, "ampersand"),
    (39, "quoteright"),
    (40, "parenleft"),
    (41, "parenright"),
    (42, "asterisk"),
    (43, "plus"),
    (44, "comma"),
    (45, "hyphen"),
    (46, "period"),
    (47, "slash"),
    (48, "zero"),
    (49, "one"),
    (50, "two"),
    (51, "three"),
    (52, "four"),
    (53, "five"),
    (54, "six"),
    (55, "seven"),
    (56, "eight"),
    (57, "nine"),
    (58, "colon"),
    (59, "semicolon"),
    (60, "less"),
    (61, "equal"),
    (62, "greater"),
    (63, "question"),
    (64, "at"),
    (65, "A"),
    (66, "B"),
    (67, "C"),
    (68, "D"),
    (69, "E"),
    (70, "F"),
    (71, "G"),
    (72, "H"),
    (73, "I"),
    (74, "J"),
    (75, "K"),
    (76, "L"),
    (77, "M"),
    (78, "N"),
    (79, "O"),
    (80, "P"),
    (81, "Q"),
    (82, "R"),
    (83, "S"),
    (84, "T"),
    (85, "U"),
    (86, "V"),
    (87, "W"),
    (88, "X"),
    (89, "Y"),
    (90, "Z"),
    (91, "bracketleft"),
    (92, "backslash"),
    (93, "bracketright"),
    (94, "asciicircum"),
    (95, "underscore"),
    (96, "quoteleft"),
    (97, "a"),
    (98, "b"),
    (99, "c"),
    (100, "d"),
    (101, "e"),
    (102, "f"),
    (103, "g"),
    (104, "h"),
    (105, "i"),
    (106, "j"),
    (107, "k"),
    (108, "l"),
    (109, "m"),
    (110, "n"),
    (111, "o"),
    (112, "p"),
    (113, "q"),
    (114, "r"),
    (115, "s"),
    (116, "t"),
    (117, "u"),
    (118, "v"),
    (119, "w"),
    (120, "x"),
    (121, "y"),
    (122, "z"),
    (123, "braceleft"),
    (124, "bar"),
    (125, "braceright"),
    (126, "asciitilde"),
    (161, "exclamdown"),
    (162, "cent"),
    (163, "sterling"),
    (164, "fraction"),
    (165, "yen"),
    (166, "florin"),
    (167, "section"),
    (168, "currency"),
    (169, "quotesingle"),
    (170, "quotedblleft"),
    (171, "guillemotleft"),
    (172, "guilsinglleft"),
    (173, "guilsinglright"),
    (174, "fi"),
    (175, "fl"),
    (177, "endash"),
    (178, "dagger"),
    (179, "daggerdbl"),
    (180, "periodcentered"),
    (182, "paragraph"),
    (183, "bullet"),
    (184, "quotesinglbase"),
    (185, "quotedblbase"),
    (186, "quotedblright"),
    (187, "guillemotright"),
    (188, "ellipsis"),
    (189, "perthousand"),
    (191, "questiondown"),
    (193, "grave"),
    (194, "acute"),
    (195, "circumflex"),
    (196, "tilde"),
    (197, "macron"),
    (198, "breve"),
    (199, "dotaccent"),
    (200, "dieresis"),
    (202, "ring"),
    (203, "cedilla"),
    (205, "hungarumlaut"),
    (206, "ogonek"),
    (207, "caron"),
    (208, "emdash"),
    (225, "AE"),
    (227, "ordfeminine"),
    (232, "Lslash"),
    (233, "Oslash"),
    (234, "OE"),
    (235, "ordmasculine"),
    (241, "ae"),
    (245, "dotlessi"),
    (248, "lslash"),
    (249, "oslash"),
    (250, "oe"),
    (251, "germandbls"),
];

/// The glyph name StandardEncoding gives `code`.
pub(crate) fn standard_name(code: u8) -> Option<&'static str> {
    STANDARD.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

/// A Type 1 font program, decrypted: its charstrings by glyph name (in
/// the file's order), its subroutines, its encoding.
#[derive(Debug, Default)]
pub(crate) struct Type1 {
    pub glyphs: Vec<(String, Vec<u8>)>,
    subrs: Vec<Vec<u8>>,
    /// The font's own encoding as `(code, glyph name)`; empty when it
    /// uses StandardEncoding.
    pub encoding: Vec<(u8, String)>,
    /// Font units to the em, from the font matrix (1000 nearly always).
    pub upem: f32,
    /// `/FontBBox`: left, bottom, right, top.
    pub bbox: Option<[f32; 4]>,
}

/// PostScript's stream cipher, undone: each byte against a running key
/// (`eexec` starts it at 55665, a charstring at 4330).
fn decrypt(data: &[u8], mut r: u16) -> Vec<u8> {
    data.iter()
        .map(|&c| {
            let p = c ^ (r >> 8) as u8;
            r = (u16::from(c).wrapping_add(r)).wrapping_mul(52845).wrapping_add(22719);
            p
        })
        .collect()
}

/// The font program as its cleartext and its encrypted part: a PFB's
/// segments (0x80, kind, length — 1 text, 2 binary, 3 the end) put
/// together, or a PFA's text split after `eexec`, its hex read as bytes.
fn split(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    if bytes.first() == Some(&0x80) {
        let (mut clear, mut locked) = (Vec::new(), Vec::new());
        let mut rest = bytes;
        while let [0x80, kind @ (1 | 2), a, b, c, d, tail @ ..] = rest {
            let len = (u32::from_le_bytes([*a, *b, *c, *d]) as usize).min(tail.len());
            // Text after the binary part is the trailer of zeros: not kept.
            match kind {
                1 if locked.is_empty() => clear.extend_from_slice(&tail[..len]),
                2 if locked.len() + len <= PRIVATE_CAP => locked.extend_from_slice(&tail[..len]),
                _ => {}
            }
            rest = &tail[len..];
        }
        return (clear, locked);
    }
    let Some(at) = bytes.windows(5).position(|w| w == b"eexec") else { return (bytes.to_vec(), Vec::new()) };
    let rest = &bytes[at + 5..];
    let rest = &rest[rest.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(rest.len())..];
    let rest = &rest[..rest.len().min(2 * PRIVATE_CAP)];
    // Hex when its first four bytes are hex digits, as the format says.
    let locked = if rest.len() >= 4 && rest[..4].iter().all(u8::is_ascii_hexdigit) {
        let digits: Vec<u8> = rest
            .iter()
            .filter(|b| !b.is_ascii_whitespace())
            .map_while(|b| (*b as char).to_digit(16).map(|d| d as u8))
            .collect();
        digits.as_chunks::<2>().0.iter().map(|p| p[0] << 4 | p[1]).collect()
    } else {
        rest.to_vec()
    };
    (bytes[..at].to_vec(), locked)
}

/// The number that follows `key` in `text`.
fn number_after(text: &[u8], key: &[u8]) -> Option<f32> {
    let at = text.windows(key.len()).position(|w| w == key)? + key.len();
    let rest = &text[at..text.len().min(at + 64)];
    let s = String::from_utf8_lossy(rest);
    s.split(|c: char| c.is_ascii_whitespace() || "[]{}".contains(c)).find(|w| !w.is_empty())?.parse().ok()
}

/// The entries of a `/Subrs` array or a `/CharStrings` dictionary in
/// `text` from `at`: `<key> <length> <RD> <bytes>`, the key a number
/// after `dup` or a `/name`. `RD` is any one token, then one space.
fn entries(text: &[u8], mut at: usize, named: bool, cap: usize, len_iv: usize) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let token = |from: usize| -> Option<(usize, usize)> {
        let start = from + text.get(from..)?.iter().position(|b| !b.is_ascii_whitespace())?;
        let end = start + text[start..].iter().position(u8::is_ascii_whitespace).unwrap_or(text.len() - start);
        Some((start, end))
    };
    while out.len() < cap {
        let Some((s, e)) = token(at) else { break };
        let word = &text[s..e];
        at = e;
        let key = match word {
            b"dup" if !named => match token(at) {
                Some((s, e)) => {
                    at = e;
                    String::from_utf8_lossy(&text[s..e]).into_owned()
                }
                None => break,
            },
            [b'/', name @ ..] if named => String::from_utf8_lossy(name).into_owned(),
            // The array's or the dictionary's end.
            b"end" | b"ND" | b"|-" | b"def" | b"readonly" | b"noaccess" if !out.is_empty() || named => {
                if matches!(word, b"end") {
                    break;
                }
                continue;
            }
            _ => continue,
        };
        // The length, the read token, one space, the bytes.
        let Some((s, e)) = token(at) else { break };
        let Some(len) = std::str::from_utf8(&text[s..e]).ok().and_then(|n| n.parse::<usize>().ok()) else {
            at = e;
            continue;
        };
        let Some((_, e)) = token(e) else { break };
        let Some(body) = text.get(e + 1..(e + 1).saturating_add(len)) else { break };
        at = e + 1 + len;
        let plain = decrypt(body, 4330);
        out.push((key, plain.get(len_iv..).unwrap_or(&[]).to_vec()));
    }
    out
}

impl Type1 {
    /// The font program in `bytes` (a PFB or a PFA), or `None` when it
    /// holds no charstrings that can be read.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let (clear, locked) = split(bytes);
        // The first four decrypted bytes are random: dropped.
        let private = decrypt(&locked, 55665);
        let private = private.get(4..)?;
        let find = |key: &[u8]| private.windows(key.len()).position(|w| w == key);
        // `-1` is "no random bytes" in fonts that say so; four otherwise.
        let len_iv =
            number_after(private, b"/lenIV").map_or(4, |n| if (0.0..=64.0).contains(&n) { n as usize } else { 0 });
        let mut subrs: Vec<Vec<u8>> = Vec::new();
        if let Some(at) = find(b"/Subrs") {
            let upto = find(b"/CharStrings").filter(|c| *c > at).unwrap_or(private.len());
            for (key, code) in entries(&private[..upto], at + 6, false, MAX_SUBRS, len_iv) {
                let Ok(i) = key.parse::<usize>() else { continue };
                if i < MAX_SUBRS {
                    if subrs.len() <= i {
                        subrs.resize(i + 1, Vec::new());
                    }
                    subrs[i] = code;
                }
            }
        }
        let at = find(b"/CharStrings")?;
        // Past `/CharStrings N dict dup begin`: the first `/name` starts the entries.
        let begin = at + 12 + private[at + 12..].iter().position(|b| *b == b'/')?;
        let glyphs = entries(private, begin, true, MAX_GLYPHS, len_iv);
        if glyphs.is_empty() {
            return None;
        }
        // `dup 65 /A put` lines of the font's own encoding.
        let text = String::from_utf8_lossy(&clear);
        let mut encoding = Vec::new();
        if let Some(at) = text.find("/Encoding")
            && !text[at..].trim_start_matches("/Encoding").trim_start().starts_with("StandardEncoding")
        {
            let mut words = text[at..].split_ascii_whitespace().take(4 * 256 + 64);
            while let Some(w) = words.next() {
                if w == "def" {
                    break;
                }
                if w == "dup"
                    && let (Some(code), Some(name)) = (words.next(), words.next())
                    && let (Ok(code), Some(name)) = (code.parse::<u8>(), name.strip_prefix('/'))
                {
                    encoding.push((code, name.to_string()));
                }
            }
        }
        let matrix = number_after(&clear, b"/FontMatrix").filter(|m| *m > 0.0).map_or(1000.0, |m| (1.0 / m).round());
        let bbox = text.find("/FontBBox").and_then(|at| {
            let nums: Vec<f32> = text[at + 9..]
                .split(|c: char| c.is_ascii_whitespace() || "{}[]".contains(c))
                .filter(|w| !w.is_empty())
                .take(4)
                .map_while(|w| w.parse().ok())
                .collect();
            <[f32; 4]>::try_from(nums).ok()
        });
        Some(Self { glyphs, subrs, encoding, upem: matrix, bbox })
    }

    /// The glyph name the font's encoding gives `code`.
    pub fn encoded(&self, code: u8) -> Option<&str> {
        if self.encoding.is_empty() {
            return standard_name(code);
        }
        self.encoding.iter().find(|(c, _)| *c == code).map(|(_, n)| n.as_str())
    }

    /// The glyph named `name`: its outline and its advance.
    pub fn glyph(&self, name: &str) -> Option<Glyph> {
        let mut run = Run { font: self, glyph: Glyph::default(), steps: 0, x: 0.0, y: 0.0 };
        run.named(name, (0.0, 0.0), 0, false)?;
        Some(run.glyph)
    }
}

/// One glyph being run: the pen and what is drawn so far.
struct Run<'a> {
    font: &'a Type1,
    glyph: Glyph,
    steps: usize,
    x: f32,
    y: f32,
}

/// One charstring's own state (a `seac` part has its own).
struct State {
    stack: Vec<f32>,
    /// What `callothersubr` left for `pop`.
    ps: Vec<f32>,
    /// The points of a flex being gathered: its moves are not moves.
    flex: Option<Vec<(f32, f32)>>,
    /// Where the glyph's origin is: a `seac` accent is moved.
    origin: (f32, f32),
    /// A `seac` part: its width is not the glyph's.
    part: bool,
    /// The left side bearing `hsbw` gave.
    sbx: f32,
}

impl<'a> Run<'a> {
    /// Run the charstring of the glyph `name` with its origin at `origin`.
    fn named(&mut self, name: &str, origin: (f32, f32), depth: usize, part: bool) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        let font = self.font;
        let code = &font.glyphs.iter().find(|g| g.0 == name)?.1;
        let mut st = State { stack: Vec::new(), ps: Vec::new(), flex: None, origin, part, sbx: 0.0 };
        self.exec(code, &mut st, depth).map(|_| ())
    }

    fn move_by(&mut self, st: &mut State, dx: f32, dy: f32) {
        self.x += dx;
        self.y += dy;
        match &mut st.flex {
            Some(points) if points.len() < 16 => points.push((self.x, self.y)),
            Some(_) => {}
            None => self.glyph.path.push(Seg::M(self.x, self.y)),
        }
    }

    fn line_by(&mut self, dx: f32, dy: f32) {
        self.x += dx;
        self.y += dy;
        self.glyph.path.push(Seg::L(self.x, self.y));
    }

    fn curve_by(&mut self, d: [f32; 6]) {
        let (a, b) = (self.x + d[0], self.y + d[1]);
        let (c, e) = (a + d[2], b + d[3]);
        self.x = c + d[4];
        self.y = e + d[5];
        self.glyph.path.push(Seg::C(a, b, c, e, self.x, self.y));
    }

    /// Run `code`: `Some(true)` when the glyph ended, `Some(false)` when
    /// the charstring returned, `None` when it is broken or too long.
    fn exec(&mut self, code: &'a [u8], st: &mut State, depth: usize) -> Option<bool> {
        let mut i = 0;
        while let Some(&b) = code.get(i) {
            i += 1;
            self.steps += 1;
            if self.steps > MAX_STEPS || self.glyph.path.len() > MAX_STEPS {
                return None;
            }
            let number = match b {
                32..=246 => Some(f32::from(b) - 139.0),
                247..=254 => {
                    let w = f32::from(*code.get(i)?);
                    i += 1;
                    Some(if b < 251 {
                        f32::from(b - 247) * 256.0 + w + 108.0
                    } else {
                        -f32::from(b - 251) * 256.0 - w - 108.0
                    })
                }
                255 => {
                    let v = i32::from_be_bytes(code.get(i..i + 4)?.try_into().ok()?);
                    i += 4;
                    Some(v as f32)
                }
                _ => None,
            };
            if let Some(n) = number {
                if st.stack.len() >= MAX_STACK {
                    return None;
                }
                st.stack.push(n);
                continue;
            }
            let a = |n: usize| st.stack.get(n).copied().unwrap_or(0.0);
            match b {
                13 => {
                    st.sbx = a(0);
                    (self.x, self.y) = (st.origin.0 + a(0), st.origin.1);
                    if !st.part {
                        self.glyph.advance = a(1);
                    }
                }
                21 => self.move_by(st, a(0), a(1)),
                22 => self.move_by(st, a(0), 0.0),
                4 => self.move_by(st, 0.0, a(0)),
                5 => self.line_by(a(0), a(1)),
                6 => self.line_by(a(0), 0.0),
                7 => self.line_by(0.0, a(0)),
                8 => self.curve_by([a(0), a(1), a(2), a(3), a(4), a(5)]),
                30 => self.curve_by([0.0, a(0), a(1), a(2), a(3), 0.0]),
                31 => self.curve_by([a(0), 0.0, a(1), a(2), 0.0, a(3)]),
                9 => self.glyph.path.push(Seg::Z),
                10 => {
                    let n = st.stack.pop()?;
                    let font = self.font;
                    let sub = font.subrs.get(usize::try_from(n as i64).ok()?)?;
                    if depth >= MAX_DEPTH {
                        return None;
                    }
                    if self.exec(sub, st, depth + 1)? {
                        return Some(true);
                    }
                    continue;
                }
                11 => return Some(false),
                14 => return Some(true),
                12 => {
                    let op = *code.get(i)?;
                    i += 1;
                    match op {
                        // seac: a base letter and an accent, both by their
                        // StandardEncoding codes, the accent moved.
                        6 => {
                            let (asb, adx, ady) = (a(0), a(1), a(2));
                            let (base, accent) = (standard_name(a(3) as u8)?, standard_name(a(4) as u8)?);
                            let origin = st.origin;
                            self.named(base, origin, depth + 1, true)?;
                            self.named(accent, (origin.0 + st.sbx + adx - asb, origin.1 + ady), depth + 1, true)?;
                            return Some(true);
                        }
                        7 => {
                            st.sbx = a(0);
                            (self.x, self.y) = (st.origin.0 + a(0), st.origin.1 + a(1));
                            if !st.part {
                                self.glyph.advance = a(2);
                            }
                        }
                        12 => {
                            let (d, n) = (st.stack.pop()?, st.stack.pop()?);
                            st.stack.push(if d != 0.0 { n / d } else { 0.0 });
                            continue;
                        }
                        16 => {
                            let which = st.stack.pop()? as i32;
                            let n = (st.stack.pop()?.max(0.0) as usize).min(st.stack.len());
                            // The arguments wait for `pop`, the first on top.
                            for _ in 0..n {
                                st.ps.extend(st.stack.pop());
                            }
                            match which {
                                1 => st.flex = Some(Vec::new()),
                                // A flex's end: seven points gathered — the
                                // reference point, then two curves' six.
                                0 => {
                                    if let Some(p) = st.flex.take().filter(|p| p.len() >= 7) {
                                        for c in [&p[1..4], &p[4..7]] {
                                            self.glyph
                                                .path
                                                .push(Seg::C(c[0].0, c[0].1, c[1].0, c[1].1, c[2].0, c[2].1));
                                        }
                                    }
                                }
                                _ => {}
                            }
                            continue;
                        }
                        17 => {
                            let v = st.ps.pop().unwrap_or(0.0);
                            if st.stack.len() >= MAX_STACK {
                                return None;
                            }
                            st.stack.push(v);
                            continue;
                        }
                        // dotsection, the stem hints, setcurrentpoint (the
                        // pen is already where a flex ended).
                        _ => {}
                    }
                }
                // hstem, vstem and what is not an operator: no drawing.
                _ => {}
            }
            st.stack.clear();
        }
        Some(false)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The cipher, done: the inverse of [`decrypt`].
    fn encrypt(plain: &[u8], mut r: u16) -> Vec<u8> {
        plain
            .iter()
            .map(|&p| {
                let c = p ^ (r >> 8) as u8;
                r = (u16::from(c).wrapping_add(r)).wrapping_mul(52845).wrapping_add(22719);
                c
            })
            .collect()
    }

    /// A charstring number.
    fn n(v: i32) -> Vec<u8> {
        match v {
            -107..=107 => vec![(v + 139) as u8],
            108..=1131 => vec![((v - 108) / 256 + 247) as u8, ((v - 108) % 256) as u8],
            _ => [&[255u8][..], &v.to_be_bytes()].concat(),
        }
    }

    fn code(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    /// A small font as a PFB: `A` a square drawn with a subroutine, `B`
    /// one with a flex, `acute` a bar, `Aacute` a `seac` of `A` and `acute`.
    pub(crate) fn pfb() -> Vec<u8> {
        let clear = "%!PS-AdobeFont-1.0: Test-Regular 1.0\n/FontName /Test-Regular def\n\
            /FontInfo 3 dict dup begin /FullName (Test Regular) readonly def /FamilyName (Test) readonly def end def\n\
            /FontMatrix [0.001 0 0 0.001 0 0] readonly def\n/FontBBox {0 -200 1000 800} readonly def\n\
            /Encoding StandardEncoding def\ncurrentfile eexec\n";
        let entry = |key: &str, cs: Vec<u8>, end: &str| {
            let cs = encrypt(&[&[0u8; 4][..], &cs].concat(), 4330);
            [format!("{key} {} RD ", cs.len()).as_bytes(), &cs, format!(" {end}\n").as_bytes()].concat()
        };
        // Subroutine 0: a line 500 up, then back to the caller.
        let sub0 = code(&[&n(500), &[7, 11]]);
        let a =
            code(&[&n(50), &n(600), &[13], &n(0), &n(0), &[21], &n(500), &[6], &n(0), &[10], &n(-500), &[6, 9, 14]]);
        // `B`: a move, then a flex of seven points, then the end.
        let mut b = code(&[&n(0), &n(700), &[13], &n(100), &n(0), &[21], &n(0), &n(1), &[12, 16]]);
        for (dx, dy) in [(0, 0), (10, 5), (10, 5), (10, 0), (10, -5), (10, -5), (10, 0)] {
            b.extend(code(&[&n(dx), &n(dy), &[21], &n(0), &n(2), &[12, 16]]));
        }
        b.extend(code(&[&n(50), &n(160), &n(0), &n(3), &n(0), &[12, 16, 12, 17, 12, 17, 12, 33, 14]]));
        let acute = code(&[&n(20), &n(300), &[13], &n(0), &n(700), &[21], &n(100), &n(50), &[5, 9, 14]]);
        let aacute = code(&[&n(50), &n(600), &[13], &n(20), &n(200), &n(0), &n(65), &n(194), &[12, 6]]);
        let private = [
            b"dup /Private 5 dict dup begin\n/RD {string currentfile exch readstring pop} executeonly def\n\
              /lenIV 4 def\n/Subrs 1 array\n"
                .to_vec(),
            entry("dup 0", sub0, "NP"),
            b"ND\n2 index /CharStrings 4 dict dup begin\n".to_vec(),
            entry("/A", a, "ND"),
            entry("/B", b, "ND"),
            entry("/acute", acute, "ND"),
            entry("/Aacute", aacute, "ND"),
            b"end\nend\nreadonly put\n".to_vec(),
        ]
        .concat();
        let locked = encrypt(&[&[0u8; 4][..], &private].concat(), 55665);
        [
            &[0x80, 1][..],
            &(clear.len() as u32).to_le_bytes(),
            clear.as_bytes(),
            &[0x80, 2],
            &(locked.len() as u32).to_le_bytes(),
            &locked,
            &[0x80, 3],
        ]
        .concat()
    }

    #[test]
    fn a_type_1_program_is_decrypted_and_its_glyphs_run() {
        let pfb = pfb();
        let f = Type1::parse(&pfb).unwrap();
        assert_eq!(f.glyphs.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["A", "B", "acute", "Aacute"]);
        assert_eq!((f.upem, f.bbox), (1000.0, Some([0.0, -200.0, 1000.0, 800.0])));
        assert_eq!((f.encoded(65), f.encoded(194)), (Some("A"), Some("acute")));
        let a = f.glyph("A").unwrap();
        let square = [Seg::M(50.0, 0.0), Seg::L(550.0, 0.0), Seg::L(550.0, 500.0), Seg::L(50.0, 500.0), Seg::Z];
        assert_eq!((a.advance, a.path.as_slice()), (600.0, &square[..]));
        // The flex: its reference point is skipped, two curves stand.
        let b = f.glyph("B").unwrap();
        assert_eq!(
            b.path,
            [
                Seg::M(100.0, 0.0),
                Seg::C(110.0, 5.0, 120.0, 10.0, 130.0, 10.0),
                Seg::C(140.0, 5.0, 150.0, 0.0, 160.0, 0.0)
            ]
        );
        // The accent sits at the composite's bearing plus adx, less its own.
        let c = f.glyph("Aacute").unwrap();
        assert_eq!(c.advance, 600.0);
        assert_eq!(&c.path[..5], &square[..]);
        assert_eq!(&c.path[5..], &[Seg::M(250.0, 700.0), Seg::L(350.0, 750.0), Seg::Z]);
        assert!(f.glyph("nope").is_none());
    }

    #[test]
    fn a_pfa_reads_as_its_pfb() {
        let pfb = pfb();
        let clear_len = u32::from_le_bytes(pfb[2..6].try_into().unwrap()) as usize;
        let locked = &pfb[12 + clear_len..pfb.len() - 2];
        let hex: String = locked
            .iter()
            .enumerate()
            .map(|(i, b)| format!("{b:02x}{}", if i % 32 == 31 { "\n" } else { "" }))
            .collect();
        let pfa = [&pfb[6..6 + clear_len], hex.as_bytes(), b"\n0000000000\ncleartomark\n"].concat();
        let f = Type1::parse(&pfa).unwrap();
        assert_eq!(f.glyphs.len(), 4);
        assert_eq!(f.glyph("A").unwrap().advance, 600.0);
    }

    /// Cut anywhere, with lengths that lie, with a subroutine that calls
    /// itself: less or nothing, never a panic, never an endless run.
    #[test]
    fn a_broken_program_never_panics() {
        let pfb = pfb();
        for cut in 0..pfb.len() {
            if let Some(f) = Type1::parse(&pfb[..cut]) {
                for (name, _) in &f.glyphs {
                    f.glyph(name);
                }
            }
        }
        let own = Type1 {
            glyphs: vec![
                ("a".into(), code(&[&n(0), &[10, 14]])),
                ("b".into(), vec![255, 1]),
                ("c".into(), vec![139; 100]),
            ],
            subrs: vec![code(&[&n(0), &[10, 11]])],
            ..Type1::default()
        };
        assert!(own.glyph("a").is_none() && own.glyph("b").is_none() && own.glyph("c").is_none());
        // A `seac` of itself (code 65 is `A`).
        let seac = Type1 {
            glyphs: vec![("A".into(), code(&[&n(0), &n(0), &n(0), &n(65), &n(65), &[12, 6]]))],
            ..Type1::default()
        };
        assert!(seac.glyph("A").is_none());
    }
}
