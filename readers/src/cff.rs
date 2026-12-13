//! Compact Font Format (CFF and CFF2): the indexes and dictionaries a
//! font is packed in, and its Type 2 charstrings run into outlines — on
//! its own (a bare `.cff`) or as an OpenType font's `CFF ` table. A
//! variable CFF2 font is drawn at its default instance. Every offset is
//! checked; the stack, the steps and the subroutine depth are bounded.

use crate::font_draw::{Glyph, Seg};
use crate::type1::STANDARD;

/// The most glyphs named, dictionaries read, steps one glyph runs,
/// values on its stack (CFF2's limit), and nested calls.
const MAX_GLYPHS: usize = 65_536;
const MAX_FDS: usize = 256;
const MAX_STEPS: usize = 100_000;
const MAX_STACK: usize = 513;
const MAX_DEPTH: usize = 10;

/// The standard strings 150–228, after the 149 names of StandardEncoding.
const MORE_STRINGS: &str = "onesuperior logicalnot mu trademark Eth onehalf plusminus Thorn onequarter divide \
    brokenbar degree thorn threequarters twosuperior registered minus eth multiply threesuperior copyright Aacute \
    Acircumflex Adieresis Agrave Aring Atilde Ccedilla Eacute Ecircumflex Edieresis Egrave Iacute Icircumflex \
    Idieresis Igrave Ntilde Oacute Ocircumflex Odieresis Ograve Otilde Scaron Uacute Ucircumflex Udieresis Ugrave \
    Yacute Ydieresis Zcaron aacute acircumflex adieresis agrave aring atilde ccedilla eacute ecircumflex edieresis \
    egrave iacute icircumflex idieresis igrave ntilde oacute ocircumflex odieresis ograve otilde scaron uacute \
    ucircumflex udieresis ugrave yacute ydieresis zcaron";

/// The standard strings 379–390: versions and weights.
const LAST_STRINGS: [&str; 12] = [
    "001.000", "001.001", "001.002", "001.003", "Black", "Bold", "Book", "Light", "Medium", "Regular", "Roman",
    "Semibold",
];

fn be16(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?)))
}

fn be32(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

/// An INDEX: counted byte strings, found by their offsets.
#[derive(Clone, Copy, Debug, Default)]
struct Index<'a> {
    data: &'a [u8],
    count: usize,
    off_size: usize,
    /// Where the offsets start, and the byte before the first object.
    offsets: usize,
    base: usize,
}

impl<'a> Index<'a> {
    /// The INDEX at `at` and where it ends (`wide`: CFF2's 32-bit count).
    fn parse(data: &'a [u8], at: usize, wide: bool) -> Option<(Self, usize)> {
        let (count, head) = if wide { (be32(data, at)?, 4) } else { (be16(data, at)?, 2) };
        if count == 0 {
            return Some((Self::default(), at + head));
        }
        let off_size = usize::from(*data.get(at + head)?);
        if !(1..=4).contains(&off_size) {
            return None;
        }
        let offsets = at + head + 1;
        let base = offsets.checked_add(count.checked_add(1)?.checked_mul(off_size)?)?.checked_sub(1)?;
        let index = Self { data, count, off_size, offsets, base };
        let end = base.checked_add(index.offset(count)?)?;
        (end <= data.len()).then_some((index, end))
    }

    fn offset(&self, i: usize) -> Option<usize> {
        let b = self.data.get(self.offsets + i * self.off_size..)?.get(..self.off_size)?;
        Some(b.iter().fold(0usize, |a, x| a << 8 | usize::from(*x)))
    }

    fn get(&self, i: usize) -> Option<&'a [u8]> {
        if i >= self.count {
            return None;
        }
        let (from, to) = (self.base.checked_add(self.offset(i)?)?, self.base.checked_add(self.offset(i + 1)?)?);
        self.data.get(from..to)
    }
}

/// A DICT's entries: the operator (a two-byte one as `0x0c00 | second`)
/// and the numbers before it.
fn dict(d: &[u8]) -> Vec<(u16, Vec<f64>)> {
    let mut out = Vec::new();
    let mut nums: Vec<f64> = Vec::new();
    let mut i = 0;
    while let Some(&b) = d.get(i) {
        i += 1;
        let byte = |i: usize| d.get(i).map(|x| f64::from(*x));
        let n = match b {
            28 => be16(d, i).map(|v| (f64::from(v as u16 as i16), 2)),
            29 => be32(d, i).map(|v| (f64::from(v as u32 as i32), 4)),
            // A real: nibbles of digits, `.`, `E`, `E-`, `-`, then the end.
            30 => {
                let mut s = String::new();
                let mut used = 0;
                'real: for x in d[i..].iter().take(32) {
                    used += 1;
                    for nibble in [x >> 4, x & 15] {
                        match nibble {
                            0..=9 => s.push((b'0' + nibble) as char),
                            10 => s.push('.'),
                            11 => s.push('E'),
                            12 => s.push_str("E-"),
                            14 => s.push('-'),
                            _ => break 'real,
                        }
                    }
                }
                Some((s.parse().unwrap_or(0.0), used))
            }
            32..=246 => Some((f64::from(b) - 139.0, 0)),
            247..=250 => byte(i).map(|w| ((f64::from(b) - 247.0) * 256.0 + w + 108.0, 1)),
            251..=254 => byte(i).map(|w| (-(f64::from(b) - 251.0) * 256.0 - w - 108.0, 1)),
            _ => None,
        };
        match n {
            Some((v, used)) => {
                i += used;
                if nums.len() < MAX_STACK {
                    nums.push(v);
                }
            }
            None if b <= 27 => {
                let op = if b == 12 {
                    i += 1;
                    0x0c00 | u16::from(d.get(i - 1).copied().unwrap_or(0))
                } else {
                    u16::from(b)
                };
                out.push((op, std::mem::take(&mut nums)));
                if out.len() >= 256 {
                    break;
                }
            }
            None => break,
        }
    }
    out
}

/// One font dictionary's private part: its subroutines and widths.
#[derive(Clone, Copy, Debug, Default)]
struct Private<'a> {
    subrs: Index<'a>,
    default_width: f32,
    nominal_width: f32,
}

/// A CFF font: what its top dictionary says and what draws its glyphs.
#[derive(Debug, Default)]
pub(crate) struct Cff<'a> {
    data: &'a [u8],
    /// A CFF2 table: no names, no widths, variations.
    pub v2: bool,
    /// The font's PostScript name (CFF only).
    pub name: String,
    top: Vec<(u16, Vec<f64>)>,
    strings: Index<'a>,
    gsubrs: Index<'a>,
    chars: Index<'a>,
    /// Each glyph's string id — or its CID, in a CID-keyed font.
    charset: Vec<u16>,
    /// A CID-keyed font: glyphs are numbered, not named.
    pub cid: bool,
    fds: Vec<Private<'a>>,
    /// Where FDSelect is, when glyphs choose among font dictionaries.
    fdselect: Option<usize>,
    /// CFF2: how many regions each variation data set blends over.
    regions: Vec<usize>,
}

impl<'a> Cff<'a> {
    /// The font in `data`: a CFF (the first of its fonts) or a CFF2 table.
    pub fn parse(data: &'a [u8]) -> Option<Self> {
        let (major, head) = (*data.first()?, usize::from(*data.get(2)?));
        let v2 = major == 2;
        if !matches!(major, 1 | 2) || head < 4 {
            return None;
        }
        let mut font = Self { data, v2, ..Self::default() };
        let top_bytes = if v2 {
            let len = be16(data, 3)?;
            let (gsubrs, _) = Index::parse(data, head.checked_add(len)?, true)?;
            font.gsubrs = gsubrs;
            data.get(head..head + len)?
        } else {
            let (names, at) = Index::parse(data, head, false)?;
            let (tops, at) = Index::parse(data, at, false)?;
            let (strings, at) = Index::parse(data, at, false)?;
            let (gsubrs, _) = Index::parse(data, at, false)?;
            font.name = String::from_utf8_lossy(names.get(0).unwrap_or(&[])).into_owned();
            (font.strings, font.gsubrs) = (strings, gsubrs);
            tops.get(0)?
        };
        let top = dict(top_bytes);
        let offset = |op: u16| top.iter().find(|e| e.0 == op).and_then(|e| e.1.first()).map(|v| *v as usize);
        font.chars = Index::parse(data, offset(17)?, v2)?.0;
        font.cid = !v2 && top.iter().any(|e| e.0 == 0x0c1e);
        // The private dictionaries: one per font dictionary, else the top's.
        let private = |d: &[(u16, Vec<f64>)]| -> Private<'a> {
            let Some([size, at, ..]) = d.iter().find(|e| e.0 == 18).map(|e| e.1.as_slice()) else {
                return Private::default();
            };
            let (size, at) = (*size as usize, *at as usize);
            let p = dict(at.checked_add(size).and_then(|end| data.get(at..end)).unwrap_or(&[]));
            let num = |op: u16| p.iter().find(|e| e.0 == op).and_then(|e| e.1.first()).copied();
            let subrs = num(19)
                .and_then(|off| Index::parse(data, at.checked_add(off as usize)?, v2))
                .map_or(Index::default(), |s| s.0);
            Private {
                subrs,
                default_width: num(20).unwrap_or(0.0) as f32,
                nominal_width: num(21).unwrap_or(0.0) as f32,
            }
        };
        font.fds = match offset(0x0c24).and_then(|at| Index::parse(data, at, v2)) {
            Some((fds, _)) => (0..fds.count.min(MAX_FDS)).map(|i| private(&dict(fds.get(i).unwrap_or(&[])))).collect(),
            None => vec![private(&top)],
        };
        font.fdselect = offset(0x0c25).filter(|at| *at > 0 && *at < data.len());
        if !v2 {
            font.charset = font.read_charset(offset(15).unwrap_or(0));
        }
        // CFF2's variation store: a length, then the store — its data
        // sets each say how many regions they blend.
        if let Some(store) = offset(24).and_then(|at| data.get(at.checked_add(2)?..)) {
            let sets = be16(store, 6).unwrap_or(0).min(MAX_FDS);
            font.regions = (0..sets)
                .map(|i| be32(store, 8 + i * 4).and_then(|at| be16(store, at.checked_add(4)?)).unwrap_or(0))
                .collect();
        }
        font.top = top;
        Some(font)
    }

    fn op(&self, op: u16) -> Option<&[f64]> {
        self.top.iter().find(|e| e.0 == op).map(|e| e.1.as_slice())
    }

    /// How many glyphs the font holds.
    pub fn count(&self) -> usize {
        self.chars.count
    }

    /// Each glyph's string id: the predefined ISOAdobe set, or the
    /// charset at `at` (a list, or ranges with a short or long count).
    fn read_charset(&self, at: usize) -> Vec<u16> {
        let n = self.count().min(MAX_GLYPHS);
        if at == 0 {
            return (0..n.min(229) as u16).collect();
        }
        let mut out = vec![0u16];
        let d = self.data.get(at..).unwrap_or(&[]);
        match d.first() {
            Some(0) => out.extend((1..n).map_while(|i| be16(d, 1 + (i - 1) * 2).map(|v| v as u16))),
            Some(format @ (1 | 2)) => {
                let wide = usize::from(*format == 2);
                let mut i = 1;
                while out.len() < n {
                    let (Some(first), Some(left)) =
                        (be16(d, i), if wide == 1 { be16(d, i + 2) } else { d.get(i + 2).map(|b| usize::from(*b)) })
                    else {
                        break;
                    };
                    i += 3 + wide;
                    out.extend((first..=first + left).take(n - out.len()).map(|v| v as u16));
                }
            }
            // The expert sets (1 and 2) are not spelled out here.
            _ => return Vec::new(),
        }
        out
    }

    /// The string a string id names.
    fn string(&self, sid: usize) -> String {
        match sid {
            0 => ".notdef".into(),
            1..=149 => STANDARD[sid - 1].1.into(),
            150..=228 => MORE_STRINGS.split_ascii_whitespace().nth(sid - 150).unwrap_or("").into(),
            379..=390 => LAST_STRINGS[sid - 379].into(),
            229..=378 => format!("SID {sid}"),
            _ => String::from_utf8_lossy(self.strings.get(sid - 391).unwrap_or(&[])).into_owned(),
        }
    }

    /// A top dictionary string (`FullName` 2, `FamilyName` 3, `Weight` 4,
    /// `Notice` 1, `version` 0, `Copyright` 0x0c00).
    pub fn text(&self, op: u16) -> Option<String> {
        let s = self.string(*self.op(op)?.first()? as usize);
        (!s.trim().is_empty()).then(|| s.trim().chars().take(512).collect())
    }

    /// A top dictionary's numbers (`FontBBox` 5, `FontMatrix` 0x0c07,
    /// `ItalicAngle` 0x0c02, `isFixedPitch` 0x0c01, `CIDCount` 0x0c22).
    pub fn numbers(&self, op: u16) -> Option<&[f64]> {
        self.op(op)
    }

    /// A CID-keyed font's character collection: `Adobe-Japan1-6`.
    pub fn ros(&self) -> Option<String> {
        let v = self.op(0x0c1e).filter(|v| v.len() >= 3)?;
        Some(format!("{}-{}-{}", self.string(v[0] as usize), self.string(v[1] as usize), v[2] as i64))
    }

    /// What glyph `gid` is called: its name, its CID, or its number.
    pub fn glyph_name(&self, gid: usize) -> String {
        match self.charset.get(gid) {
            Some(cid) if self.cid => format!("CID {cid}"),
            Some(sid) => self.string(usize::from(*sid)),
            None => format!("glyph {gid}"),
        }
    }

    /// The glyph named `name` (never in a CID-keyed font).
    pub fn glyph_named(&self, name: &str) -> Option<usize> {
        if self.cid {
            return None;
        }
        (0..self.charset.len()).find(|gid| self.glyph_name(*gid) == name)
    }

    /// The font dictionary glyph `gid` uses: FDSelect's list (format 0)
    /// or ranges (3; 4 with wider numbers).
    fn fd(&self, gid: usize) -> usize {
        let Some(d) = self.fdselect.and_then(|at| self.data.get(at..)) else { return 0 };
        match d.first() {
            Some(0) => d.get(1 + gid).map_or(0, |b| usize::from(*b)),
            Some(format @ (3 | 4)) => {
                let wide = *format == 4;
                let (count, step, head) = if wide { (be32(d, 1), 6, 5) } else { (be16(d, 1), 3, 3) };
                let first = |i: usize| if wide { be32(d, head + i * step) } else { be16(d, head + i * step) };
                let fd = |i: usize| {
                    if wide {
                        be16(d, head + i * step + 4)
                    } else {
                        d.get(head + i * step + 2).map(|b| usize::from(*b))
                    }
                };
                // The last range whose first glyph is not past `gid`.
                let (mut lo, mut hi) = (0, count.unwrap_or(0).min(MAX_GLYPHS));
                while lo + 1 < hi {
                    let mid = (lo + hi) / 2;
                    if first(mid).is_some_and(|f| f <= gid) { lo = mid } else { hi = mid }
                }
                fd(lo).unwrap_or(0)
            }
            _ => 0,
        }
    }

    /// Glyph `gid`: its outline and its advance (a CFF2 glyph's advance
    /// is in another table: its outline's right edge stands in).
    pub fn glyph(&self, gid: usize) -> Option<Glyph> {
        let mut run = Run {
            font: self,
            private: self.fds.get(self.fd(gid)).copied().unwrap_or_default(),
            glyph: Glyph::default(),
            stack: Vec::new(),
            x: 0.0,
            y: 0.0,
            stems: 0,
            width_read: self.v2,
            open: false,
            steps: 0,
            vsindex: 0,
        };
        run.glyph.advance = run.private.default_width;
        run.exec(self.chars.get(gid)?, 0)?;
        run.close();
        if self.v2 {
            let right = run.glyph.path.iter().filter_map(|s| match s {
                Seg::M(x, _) | Seg::L(x, _) | Seg::Q(_, _, x, _) | Seg::C(_, _, _, _, x, _) => Some(*x),
                Seg::Z => None,
            });
            run.glyph.advance = right.fold(0.0, f32::max) + 50.0;
        }
        Some(run.glyph)
    }
}

/// One glyph being run.
struct Run<'a, 'f> {
    font: &'f Cff<'a>,
    private: Private<'a>,
    glyph: Glyph,
    stack: Vec<f32>,
    x: f32,
    y: f32,
    /// Stem hints declared so far: a hint mask has one bit for each.
    stems: usize,
    /// Whether the width (an odd first argument) was looked for.
    width_read: bool,
    /// A subpath is being drawn: the next move closes it.
    open: bool,
    steps: usize,
    vsindex: usize,
}

/// The number added to a subroutine's index, by how many there are.
fn bias(count: usize) -> i64 {
    match count {
        0..=1239 => 107,
        1240..=33_899 => 1131,
        _ => 32_768,
    }
}

impl<'a> Run<'a, '_> {
    fn close(&mut self) {
        if std::mem::take(&mut self.open) {
            self.glyph.path.push(Seg::Z);
        }
    }

    fn move_by(&mut self, dx: f32, dy: f32) {
        self.close();
        self.x += dx;
        self.y += dy;
        self.glyph.path.push(Seg::M(self.x, self.y));
        self.open = true;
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

    /// The width: the first stack-clearing operator's first argument,
    /// when it has one more than it takes (`extra`).
    fn width(&mut self, extra: bool) {
        if std::mem::replace(&mut self.width_read, true) {
            return;
        }
        if extra && !self.stack.is_empty() {
            self.glyph.advance = self.private.nominal_width + self.stack.remove(0);
        }
    }

    /// Run `code`: `Some(true)` when the glyph ended.
    fn exec(&mut self, code: &'a [u8], depth: usize) -> Option<bool> {
        let mut i = 0;
        while let Some(&b) = code.get(i) {
            i += 1;
            self.steps += 1;
            if self.steps > MAX_STEPS || self.glyph.path.len() > MAX_STEPS {
                return None;
            }
            let number = match b {
                28 => {
                    i += 2;
                    Some(f32::from(be16(code, i - 2)? as u16 as i16))
                }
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
                    i += 4;
                    Some(be32(code, i - 4)? as u32 as i32 as f32 / 65536.0)
                }
                _ => None,
            };
            if let Some(n) = number {
                if self.stack.len() >= MAX_STACK {
                    return None;
                }
                self.stack.push(n);
                continue;
            }
            match b {
                1 | 3 | 18 | 23 => {
                    self.width(self.stack.len() % 2 == 1);
                    self.stems += self.stack.len() / 2;
                }
                19 | 20 => {
                    // Stems left on the stack are vertical ones, declared
                    // by the mask itself; then one bit a stem.
                    self.width(self.stack.len() % 2 == 1);
                    self.stems += self.stack.len() / 2;
                    i = i.checked_add(self.stems.div_ceil(8))?;
                }
                21 | 22 | 4 => {
                    self.width(self.stack.len() > if b == 21 { 2 } else { 1 });
                    let s = &self.stack;
                    let (dx, dy) = match (b, s.len()) {
                        (21, n) if n >= 2 => (s[n - 2], s[n - 1]),
                        (22, n) if n >= 1 => (s[n - 1], 0.0),
                        (4, n) if n >= 1 => (0.0, s[n - 1]),
                        _ => (0.0, 0.0),
                    };
                    self.move_by(dx, dy);
                }
                5 => {
                    for p in std::mem::take(&mut self.stack).as_chunks::<2>().0 {
                        self.line_by(p[0], p[1]);
                    }
                }
                6 | 7 => {
                    for (k, d) in std::mem::take(&mut self.stack).into_iter().enumerate() {
                        if (k % 2 == 0) == (b == 6) { self.line_by(d, 0.0) } else { self.line_by(0.0, d) }
                    }
                }
                8 | 24 | 25 => {
                    let s = std::mem::take(&mut self.stack);
                    // Lines first (25) or last (24), six numbers a curve.
                    let lines = if b == 25 { s.len().saturating_sub(6) / 2 * 2 } else { 0 };
                    for p in s[..lines].as_chunks::<2>().0 {
                        self.line_by(p[0], p[1]);
                    }
                    let (curves, rest) = s[lines..].as_chunks::<6>();
                    for c in curves {
                        self.curve_by(*c);
                    }
                    if let (24, [dx, dy]) = (b, rest) {
                        self.line_by(*dx, *dy);
                    }
                }
                26 | 27 => {
                    let s = std::mem::take(&mut self.stack);
                    // An odd first number bends the first curve's start.
                    let (mut first, s) = if s.len() % 2 == 1 { (s[0], &s[1..]) } else { (0.0, &s[..]) };
                    for c in s.as_chunks::<4>().0 {
                        if b == 26 {
                            self.curve_by([first, c[0], c[1], c[2], 0.0, c[3]]);
                        } else {
                            self.curve_by([c[0], first, c[1], c[2], c[3], 0.0]);
                        }
                        first = 0.0;
                    }
                }
                30 | 31 => {
                    let s = std::mem::take(&mut self.stack);
                    let (mut horizontal, mut k) = (b == 31, 0);
                    // Curves that start along one axis and end along the
                    // other, in turn; the last may end anywhere.
                    while s.len() - k >= 4 {
                        let last = if s.len() - k == 5 { s[k + 4] } else { 0.0 };
                        if horizontal {
                            self.curve_by([s[k], 0.0, s[k + 1], s[k + 2], last, s[k + 3]]);
                        } else {
                            self.curve_by([0.0, s[k], s[k + 1], s[k + 2], s[k + 3], last]);
                        }
                        horizontal = !horizontal;
                        k += 4;
                    }
                }
                10 | 29 => {
                    let subrs = if b == 10 { self.private.subrs } else { self.font.gsubrs };
                    let n = self.stack.pop()? as i64 + bias(subrs.count);
                    let sub = subrs.get(usize::try_from(n).ok()?)?;
                    if depth >= MAX_DEPTH {
                        return None;
                    }
                    if self.exec(sub, depth + 1)? {
                        return Some(true);
                    }
                    continue;
                }
                11 => return Some(false),
                14 => {
                    self.width(matches!(self.stack.len(), 1 | 5));
                    // Four numbers left: an accented letter, as Type 1's seac.
                    if let [adx, ady, base, accent] = self.stack[..] {
                        self.close();
                        let font = self.font;
                        let gid = |code: f32| {
                            let sid = STANDARD.iter().position(|(c, _)| f32::from(*c) == code)? + 1;
                            font.charset.iter().position(|s| usize::from(*s) == sid)
                        };
                        if depth >= MAX_DEPTH {
                            return None;
                        }
                        for (gid, dx, dy) in [(gid(base)?, 0.0, 0.0), (gid(accent)?, adx, ady)] {
                            self.stack.clear();
                            (self.x, self.y, self.stems, self.width_read) = (dx, dy, 0, true);
                            self.exec(font.chars.get(gid)?, depth + 1)?;
                            self.close();
                        }
                    }
                    return Some(true);
                }
                15 => {
                    self.vsindex = self.stack.pop()?.max(0.0) as usize;
                    continue;
                }
                16 => {
                    // blend: n values, then their deltas for each region —
                    // the default instance keeps the values alone.
                    let n = self.stack.pop()?.max(0.0) as usize;
                    let deltas = n.checked_mul(*self.font.regions.get(self.vsindex)?)?;
                    let keep = self.stack.len().checked_sub(deltas)?;
                    self.stack.truncate(keep);
                    continue;
                }
                12 => {
                    let op = *code.get(i)?;
                    i += 1;
                    let s = std::mem::take(&mut self.stack);
                    match (op, s.len()) {
                        (34, 7..) => {
                            self.curve_by([s[0], 0.0, s[1], s[2], s[3], 0.0]);
                            self.curve_by([s[4], 0.0, s[5], -s[2], s[6], 0.0]);
                        }
                        (35, 12..) => {
                            self.curve_by([s[0], s[1], s[2], s[3], s[4], s[5]]);
                            self.curve_by([s[6], s[7], s[8], s[9], s[10], s[11]]);
                        }
                        (36, 9..) => {
                            self.curve_by([s[0], s[1], s[2], s[3], s[4], 0.0]);
                            self.curve_by([s[5], 0.0, s[6], s[7], s[8], -(s[1] + s[3] + s[7])]);
                        }
                        (37, 11..) => {
                            let (dx, dy) = (s[0] + s[2] + s[4] + s[6] + s[8], s[1] + s[3] + s[5] + s[7] + s[9]);
                            self.curve_by([s[0], s[1], s[2], s[3], s[4], s[5]]);
                            // The last point returns to the start's line
                            // along the axis the flex runs on.
                            let (ex, ey) = if dx.abs() > dy.abs() { (s[10], -dy) } else { (-dx, s[10]) };
                            self.curve_by([s[6], s[7], s[8], s[9], ex, ey]);
                        }
                        // The arithmetic operators are not run: no font
                        // tool writes them, and the stack starts clean.
                        _ => {}
                    }
                }
                _ => {}
            }
            self.stack.clear();
        }
        // A CFF2 charstring ends where its bytes end.
        Some(self.font.v2 && depth == 0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn index(items: &[&[u8]]) -> Vec<u8> {
        let mut out = (items.len() as u16).to_be_bytes().to_vec();
        if items.is_empty() {
            return out;
        }
        out.push(2);
        let mut at = 1u16;
        out.extend(at.to_be_bytes());
        for item in items {
            at += item.len() as u16;
            out.extend(at.to_be_bytes());
        }
        out.extend(items.concat());
        out
    }

    /// A charstring or DICT number.
    pub(crate) fn n(v: i32) -> Vec<u8> {
        match v {
            -107..=107 => vec![(v + 139) as u8],
            _ => [&[28u8][..], &(v as i16).to_be_bytes()].concat(),
        }
    }

    /// A DICT offset: always five bytes, so offsets do not move sizes.
    fn off(v: usize) -> Vec<u8> {
        [&[29u8][..], &(v as u32).to_be_bytes()].concat()
    }

    /// A small CFF named `Test-Regular`: `.notdef`, `A` (a box with a
    /// width, drawn through a local and a global subroutine), `B` (a
    /// curve after a hint mask), `acute` and a custom-named `Aacute.alt`
    /// built of `A` and `acute` by `endchar`.
    pub(crate) fn cff() -> Vec<u8> {
        let cat = |parts: &[&[u8]]| parts.concat();
        let a = cat(&[&n(100), &n(50), &n(0), &[21], &n(500), &[6], &n(-107), &[10], &n(-107), &[29], &[14]]);
        let b = cat(&[&n(10), &n(20), &[1], &n(30), &n(40), &[19, 0xff], &n(0), &n(0), &[21]]);
        let b = cat(&[&b, &n(100), &n(0), &n(100), &n(100), &n(0), &n(100), &[8, 14]]);
        let acute = cat(&[&n(0), &n(700), &[21], &n(100), &n(50), &[5, 14]]);
        let aacute = cat(&[&n(200), &n(0), &n(65), &n(194), &[14]]);
        let chars = index(&[&[14], &a, &b, &acute, &aacute]);
        let gsubrs = index(&[&cat(&[&n(-500), &[6, 11]])]);
        let subrs = index(&[&cat(&[&n(500), &[7, 11]])]);
        let strings = index(&[b"Aacute.alt", b"Test Regular", b"Test"]);
        // Charset format 0: A (34), B (35), acute (125), then string 391.
        let charset = [&[0u8][..], &[0, 34, 0, 35, 0, 125], &391u16.to_be_bytes()].concat();
        let names = index(&[b"Test-Regular"]);
        let private_len = 10;
        let top = |charset_at: usize, chars_at: usize, private_at: usize| {
            cat(&[&n(392), &[2], &n(393), &[3], &n(384), &[4], &off(charset_at), &[15], &off(chars_at), &[17]])
                .into_iter()
                .chain(cat(&[&n(private_len), &off(private_at), &[18]]))
                .collect::<Vec<u8>>()
        };
        let top_len = index(&[&top(0, 0, 0)]).len();
        let charset_at = 4 + names.len() + top_len + strings.len() + gsubrs.len();
        let chars_at = charset_at + charset.len();
        let private_at = chars_at + chars.len();
        // Private: nominal width 500, subroutines right after it.
        let private = cat(&[&n(500), &[21], &off(private_len as usize), &[19]]);
        assert_eq!(private.len(), private_len as usize);
        let top = index(&[&top(charset_at, chars_at, private_at)]);
        [&[1, 0, 4, 2][..], &names, &top, &strings, &gsubrs, &charset, &chars, &private, &subrs].concat()
    }

    #[test]
    fn a_cff_names_itself_and_draws_its_glyphs() {
        let bytes = cff();
        let f = Cff::parse(&bytes).unwrap();
        assert_eq!((f.name.as_str(), f.count(), f.cid, f.v2), ("Test-Regular", 5, false, false));
        assert_eq!(f.text(2).as_deref(), Some("Test Regular"));
        assert_eq!((f.text(3).as_deref(), f.text(4).as_deref()), (Some("Test"), Some("Bold")));
        let names: Vec<String> = (0..5).map(|g| f.glyph_name(g)).collect();
        assert_eq!(names, [".notdef", "A", "B", "acute", "Aacute.alt"]);
        assert_eq!((f.glyph_named("B"), f.glyph_named("nope")), (Some(2), None));
        let a = f.glyph(1).unwrap();
        let square = [Seg::M(50.0, 0.0), Seg::L(550.0, 0.0), Seg::L(550.0, 500.0), Seg::L(50.0, 500.0), Seg::Z];
        assert_eq!((a.advance, a.path.as_slice()), (600.0, &square[..]), "the width is nominal + 100");
        // The hint mask's byte is skipped: two stems, one byte.
        let b = f.glyph(2).unwrap();
        assert_eq!(b.path, [Seg::M(0.0, 0.0), Seg::C(100.0, 0.0, 200.0, 100.0, 200.0, 200.0), Seg::Z]);
        let c = f.glyph(4).unwrap();
        assert_eq!(&c.path[..5], &square[..]);
        assert_eq!(&c.path[5..], &[Seg::M(200.0, 700.0), Seg::L(300.0, 750.0), Seg::Z]);
        assert_eq!(f.glyph(0).unwrap().path, []);
        assert!(f.glyph(5).is_none());
    }

    #[test]
    fn the_curve_operators_draw_what_they_say() {
        let run = |code: &[u8]| {
            let chars = index(&[code]);
            let top = [&off(0)[..], &[17]].concat();
            let top = index(&[&top]);
            let at = 4 + 2 + top.len() + 2 + 2;
            let top = index(&[&[&off(at)[..], &[17]].concat()]);
            let bytes = [&[1, 0, 4, 1][..], &index(&[]), &top, &index(&[]), &index(&[]), &chars].concat();
            Cff::parse(&bytes).unwrap().glyph(0).unwrap().path
        };
        let nums = |v: &[i32]| v.iter().flat_map(|v| n(*v)).collect::<Vec<u8>>();
        // hvcurveto with a fifth number; vvcurveto with an odd first.
        let p = run(&[&nums(&[0, 0])[..], &[21], &nums(&[10, 20, 30, 40, 5]), &[31, 14]].concat());
        assert_eq!(p[1], Seg::C(10.0, 0.0, 30.0, 30.0, 35.0, 70.0));
        let p = run(&[&nums(&[0, 0])[..], &[21], &nums(&[5, 10, 20, 30, 40]), &[26, 14]].concat());
        assert_eq!(p[1], Seg::C(5.0, 10.0, 25.0, 40.0, 25.0, 80.0));
        // hflex: two curves that come back to the starting height.
        let p = run(&[&nums(&[0, 0])[..], &[21], &nums(&[10, 10, 5, 10, 10, 10, 10]), &[12, 34, 14]].concat());
        assert_eq!(&p[1..3], &[Seg::C(10.0, 0.0, 20.0, 5.0, 30.0, 5.0), Seg::C(40.0, 5.0, 50.0, 0.0, 60.0, 0.0)]);
        // rlinecurve: a line, then a curve; a 16.16 number.
        let p =
            run(&[&nums(&[0, 0])[..], &[21], &nums(&[1, 2, 1, 1, 1, 1, 1, 1]), &[25], &[255, 0, 1, 0x80, 0, 6, 14]]
                .concat());
        assert_eq!(&p[1..4], &[Seg::L(1.0, 2.0), Seg::C(2.0, 3.0, 3.0, 4.0, 4.0, 5.0), Seg::L(5.5, 5.0)]);
    }

    /// Cut anywhere, a subroutine that calls itself, a stack that
    /// overflows: less or nothing, never a panic, never an endless run.
    #[test]
    fn a_broken_cff_never_panics() {
        let bytes = cff();
        for cut in 0..bytes.len() {
            if let Some(f) = Cff::parse(&bytes[..cut]) {
                for gid in 0..6 {
                    f.glyph(gid);
                    f.glyph_name(gid);
                }
            }
        }
        for at in 0..bytes.len() {
            let mut lie = bytes.clone();
            lie[at] = 0xff;
            if let Some(f) = Cff::parse(&lie) {
                for gid in 0..6 {
                    f.glyph(gid);
                }
                f.ros();
                f.text(2);
            }
        }
    }
}
