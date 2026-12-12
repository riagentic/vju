//! A spreadsheet's number formats: a value as its cell shows it.
//!
//! A code is up to four sections (`positive;negative;zero;text`), each a
//! run of placeholders and literals. The value is taken as its fifteen
//! significant decimal digits, the precision a sheet keeps, and rounded
//! half up in decimal: `1.005` as `0.00` is `1.01`, as a sheet shows it.

/// The longest code read; a longer one is shown as `General`.
const CODE_CAP: usize = 512;

/// The serials a date is drawn for (to the year 9999, and as far back).
const DAY_CAP: f64 = 2_958_465.0;

/// `value` as the format `code` shows it (`0.00%`, `#,##0`, `yyyy-mm-dd`).
/// `date1904` is the workbook's day zero (1904-01-01 instead of 1899-12-30).
/// Padding a code asks for at either end (`_)`, `?`) is not kept.
pub fn format(value: f64, code: &str, date1904: bool) -> String {
    if !value.is_finite() {
        return "#NUM!".into();
    }
    if code.len() > CODE_CAP || code.trim().is_empty() {
        return general(value);
    }
    let sections = sections(code);
    let Some((section, abs)) = choose(&sections, value) else { return general(value) };
    let dated = section.iter().any(|t| matches!(t, Tok::Date(..) | Tok::Elapsed(..) | Tok::AmPm(_)));
    let out = if dated {
        date(value, section, date1904)
    } else {
        let sign = if value < 0.0 && !abs { "-" } else { "" };
        format!("{sign}{}", number(value.abs(), section))
    };
    out.trim().to_string()
}

/// A built-in format's code by its number (`0` is `General`). The short
/// date (14) is written `yyyy-mm-dd`: the system's own is bound to a place.
pub fn builtin(id: u32) -> &'static str {
    match id {
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 => "$#,##0_);($#,##0)",
        6 => "$#,##0_);[Red]($#,##0)",
        7 => "$#,##0.00_);($#,##0.00)",
        8 => "$#,##0.00_);[Red]($#,##0.00)",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "yyyy-mm-dd",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "yyyy-mm-dd h:mm",
        // The East Asian date and time formats, as plain dates and times.
        27..=31 | 36 | 50..=58 => "yyyy-mm-dd",
        32 | 34 => "h:mm",
        33 | 35 => "h:mm:ss",
        37 => "#,##0_);(#,##0)",
        38 => "#,##0_);[Red](#,##0)",
        39 => "#,##0.00_);(#,##0.00)",
        40 => "#,##0.00_);[Red](#,##0.00)",
        41 => "_(* #,##0_);_(* (#,##0);_(* \"-\"_);_(@_)",
        42 => "_($* #,##0_);_($* (#,##0);_($* \"-\"_);_(@_)",
        43 => "_(* #,##0.00_);_(* (#,##0.00);_(* \"-\"??_);_(@_)",
        44 => "_($* #,##0.00_);_($* (#,##0.00);_($* \"-\"??_);_(@_)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => "General",
    }
}

// ---- a code's parts ----

/// One part of a format code.
#[derive(Clone, Debug, PartialEq)]
enum Tok {
    /// Text shown as it stands.
    Lit(String),
    /// A digit's place: `0`, `#` or `?`.
    Digit(u8),
    Point,
    Comma,
    Percent,
    /// `E+` (the sign always shown) or `E-`.
    Exp(bool),
    Slash,
    General,
    /// `@`: the cell's text.
    At,
    /// A run of one date letter (`y m d h s`) and its length.
    Date(u8, usize),
    /// `[h]`, `[mm]`, `[s]`: a duration's whole count.
    Elapsed(u8, usize),
    /// `AM/PM` (`true`) or `A/P`.
    AmPm(bool),
    /// `[>=100]`: when its section applies.
    Cond(u8, f64),
}

/// A code's sections, each as its parts.
fn sections(code: &str) -> Vec<Vec<Tok>> {
    let c: Vec<char> = code.trim().chars().collect();
    let mut out = vec![Vec::new()];
    let starts = |at: usize, word: &str| {
        word.chars().enumerate().all(|(i, w)| c.get(at + i).is_some_and(|x| x.eq_ignore_ascii_case(&w)))
    };
    let mut i = 0usize;
    while let Some(&ch) = c.get(i) {
        let mut step = 1usize;
        let tok = match ch {
            ';' => {
                out.push(Vec::new());
                None
            }
            '"' => {
                let end = c[i + 1..].iter().position(|x| *x == '"').map_or(c.len(), |n| i + 1 + n);
                step = end + 1 - i;
                Some(Tok::Lit(c[i + 1..end].iter().collect()))
            }
            '\\' => {
                step = 2;
                c.get(i + 1).map(|x| Tok::Lit(x.to_string()))
            }
            // `_x`: a space as wide as `x`. `*x`: `x` repeated to fill the cell, dropped.
            '_' => {
                step = 2;
                Some(Tok::Lit(" ".into()))
            }
            '*' => {
                step = 2;
                None
            }
            '[' => {
                let end = c[i + 1..].iter().position(|x| *x == ']').map_or(c.len(), |n| i + 1 + n);
                step = end + 1 - i;
                bracket(&c[i + 1..end].iter().collect::<String>())
            }
            '0' | '#' | '?' => Some(Tok::Digit(ch as u8)),
            '.' => Some(Tok::Point),
            ',' => Some(Tok::Comma),
            '%' => Some(Tok::Percent),
            '/' => Some(Tok::Slash),
            '@' => Some(Tok::At),
            _ if starts(i, "general") => {
                step = 7;
                Some(Tok::General)
            }
            _ if starts(i, "am/pm") => {
                step = 5;
                Some(Tok::AmPm(true))
            }
            _ if starts(i, "a/p") => {
                step = 3;
                Some(Tok::AmPm(false))
            }
            'E' | 'e' if matches!(c.get(i + 1), Some('+' | '-')) => {
                step = 2;
                Some(Tok::Exp(c[i + 1] == '+'))
            }
            'y' | 'm' | 'd' | 'h' | 's' | 'Y' | 'M' | 'D' | 'H' | 'S' => {
                step = c[i..].iter().take_while(|x| x.eq_ignore_ascii_case(&ch)).count();
                Some(Tok::Date(ch.to_ascii_lowercase() as u8, step))
            }
            _ => Some(Tok::Lit(ch.to_string())),
        };
        if let (Some(tok), Some(section)) = (tok, out.last_mut()) {
            section.push(tok);
        }
        i += step.max(1);
    }
    out
}

/// What a bracket says: a currency sign (`$€-407`), a duration (`h`), a
/// condition (`>=100`). A colour or a script name says nothing here.
fn bracket(inner: &str) -> Option<Tok> {
    let low = inner.to_ascii_lowercase();
    if let Some(money) = inner.strip_prefix('$') {
        let sign = money.split('-').next().unwrap_or("");
        return (!sign.is_empty()).then(|| Tok::Lit(sign.to_string()));
    }
    if let Some(unit @ (b'h' | b'm' | b's')) = low.bytes().next()
        && low.bytes().all(|b| b == unit)
    {
        return Some(Tok::Elapsed(unit, low.len()));
    }
    let (op, rest) = [("<=", b'l'), (">=", b'g'), ("<>", b'n'), ("<", b'<'), (">", b'>'), ("=", b'=')]
        .iter()
        .find_map(|(sign, op)| low.strip_prefix(sign).map(|rest| (*op, rest)))?;
    rest.trim().parse().ok().map(|n| Tok::Cond(op, n))
}

/// Whether a section's condition holds for `v`.
fn holds(op: u8, n: f64, v: f64) -> bool {
    match op {
        b'l' => v <= n,
        b'g' => v >= n,
        b'n' => v != n,
        b'<' => v < n,
        b'>' => v > n,
        _ => v == n,
    }
}

/// The section `v` is shown by, and whether it shows `v` without its
/// sign (a negative section writes its own). `None`: no section for a
/// number, the value is shown as `General`.
fn choose(sections: &[Vec<Tok>], v: f64) -> Option<(&[Tok], bool)> {
    // The fourth section, or a last one holding `@`, is for text.
    let texty = |s: &Vec<Tok>| s.contains(&Tok::At);
    let numeric = match sections {
        [a, b, c, _, ..] => &sections[..3.min([a, b, c].len())],
        [.., last] if texty(last) => &sections[..sections.len() - 1],
        all => all,
    };
    let cond = |i: usize| {
        numeric.get(i).and_then(|s| {
            s.iter().find_map(|t| match t {
                Tok::Cond(op, n) => Some((*op, *n)),
                _ => None,
            })
        })
    };
    let n = numeric.len();
    let at = match (cond(0), cond(1)) {
        _ if n == 0 => return None,
        (None, None) => match n {
            1 => 0,
            2 => usize::from(v < 0.0),
            _ if v > 0.0 => 0,
            _ if v < 0.0 => 1,
            _ => 2,
        },
        (c0, c1) => {
            let first = c0.map_or(v > 0.0, |(op, m)| holds(op, m, v));
            let second = match c1 {
                Some((op, m)) => holds(op, m, v),
                None => n == 2 || v < 0.0,
            };
            match (first, second) {
                (true, _) => 0,
                (_, true) if n > 1 => 1,
                _ if n > 2 => 2,
                _ => return None,
            }
        }
    };
    // A section only negative numbers reach shows them unsigned.
    let abs = match cond(at) {
        Some((b'<', m)) => m <= 0.0,
        Some((b'l', m)) => m < 0.0,
        Some(_) => false,
        None => at == 1 && cond(0).is_none(),
    };
    Some((numeric[at].as_slice(), abs))
}

// ---- decimal digits ----

/// A number's decimal digits: `0.d₁d₂… × 10^exp`, no zero at either end
/// (zero has no digit).
#[derive(Clone, Debug)]
struct Dec {
    digits: Vec<u8>,
    exp: i32,
}

impl Dec {
    /// `|v|` to fifteen significant digits: `0.1 + 0.2` is `0.3`.
    fn of(v: f64) -> Self {
        let text = format!("{:e}", v.abs());
        let (mantissa, exp) = text.split_once('e').unwrap_or((&text, "0"));
        let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).map(|b| b - b'0').collect();
        let mut dec = Self { digits, exp: exp.parse::<i32>().unwrap_or(0) + 1 };
        dec.keep(15);
        dec
    }

    /// Rounded half up to its first `n` digits.
    fn keep(&mut self, n: i64) {
        if n < 0 {
            self.digits.clear();
        } else if (n as usize) < self.digits.len() {
            let n = n as usize;
            let up = self.digits[n] >= 5;
            self.digits.truncate(n);
            if up {
                let mut at = n;
                loop {
                    if at == 0 {
                        self.digits.insert(0, 1);
                        self.exp += 1;
                        break;
                    }
                    at -= 1;
                    if self.digits[at] < 9 {
                        self.digits[at] += 1;
                        break;
                    }
                    self.digits[at] = 0;
                }
            }
        }
        while self.digits.last() == Some(&0) {
            self.digits.pop();
        }
        if self.digits.is_empty() {
            self.exp = 0;
        }
    }

    /// Rounded half up to `places` digits after the decimal point.
    fn round(&mut self, places: usize) {
        self.keep(i64::from(self.exp) + places as i64);
    }

    /// The digit at place `i` (0 is the first after the point of
    /// `0.d₁d₂…`), `0` outside the digits.
    fn digit(&self, i: i64) -> char {
        let d = usize::try_from(i).ok().and_then(|i| self.digits.get(i)).copied().unwrap_or(0);
        (b'0' + d) as char
    }

    /// The digits before the decimal point (none for a number under 1).
    fn whole(&self) -> String {
        (0..i64::from(self.exp.max(0))).map(|i| self.digit(i)).collect()
    }

    /// `places` digits after the decimal point.
    fn fraction(&self, places: usize) -> String {
        (0..places as i64).map(|i| self.digit(i64::from(self.exp) + i)).collect()
    }
}

// ---- numbers ----

/// A number with no format: an integer plain, a fraction to eleven
/// significant digits, the very large and very small as `1.23E+15`.
fn general(v: f64) -> String {
    if !v.is_finite() {
        return "#NUM!".into();
    }
    let mut dec = Dec::of(v);
    let sign = if v < 0.0 && !dec.digits.is_empty() { "-" } else { "" };
    if dec.digits.is_empty() {
        return "0".into();
    }
    let integer = dec.digits.len() as i64 <= i64::from(dec.exp);
    if dec.exp > 15 || dec.exp < -8 {
        // Scientific: six significant digits, the exponent two at least.
        dec.keep(6);
        let e = dec.exp - 1;
        let rest: String = dec.digits.iter().skip(1).map(|d| (b'0' + d) as char).collect();
        let point = if rest.is_empty() { "" } else { "." };
        return format!("{sign}{}{point}{rest}E{}{:02}", dec.digits[0], if e < 0 { '-' } else { '+' }, e.abs());
    }
    if !integer {
        dec.keep(i64::from(dec.exp.max(0)).max(11));
    }
    let whole = dec.whole();
    let places = (dec.digits.len() as i64 - i64::from(dec.exp)).max(0) as usize;
    let fraction = dec.fraction(places);
    let point = if fraction.is_empty() { "" } else { "." };
    format!("{sign}{}{point}{fraction}", if whole.is_empty() { "0" } else { &whole })
}

/// What a part that is no digit's place shows.
fn literal(t: &Tok, v: f64) -> String {
    match t {
        Tok::Lit(s) => s.clone(),
        Tok::Percent => "%".into(),
        Tok::Point => ".".into(),
        Tok::Comma => ",".into(),
        Tok::Slash => "/".into(),
        Tok::General => general(v),
        _ => String::new(),
    }
}

/// `digits` in a run of parts, right-aligned on its digit places: the
/// first place takes what the others cannot, an empty place shows its
/// own filler (`0`, nothing, a space). `group` writes thousands apart.
fn fill_whole(parts: &[Tok], digits: &str, group: bool, v: f64) -> String {
    let places = parts.iter().filter(|t| matches!(t, Tok::Digit(_))).count();
    let d: Vec<char> = digits.chars().collect();
    let mut out = String::new();
    let mut seen = 0usize;
    // A digit `from_right` places from the end, with its thousands mark.
    let put = |out: &mut String, c: char, from_right: usize| {
        out.push(c);
        if group && from_right > 0 && from_right.is_multiple_of(3) {
            out.push(',');
        }
    };
    for t in parts {
        let Tok::Digit(kind) = t else {
            out.push_str(&literal(t, v));
            continue;
        };
        let from_right = places - 1 - seen;
        if seen == 0 {
            for (i, c) in d.iter().enumerate().take(d.len().saturating_sub(from_right + 1)) {
                put(&mut out, *c, d.len() - 1 - i);
            }
        }
        seen += 1;
        match d.len().checked_sub(from_right + 1).and_then(|i| d.get(i)) {
            Some(c) => put(&mut out, *c, from_right),
            None if *kind == b'0' => put(&mut out, '0', from_right),
            None if *kind == b'?' => out.push(' '),
            None => {}
        }
    }
    out
}

/// `digits` in a run of parts after the decimal point, left-aligned: a
/// place past the last digit that counts shows its filler.
fn fill_fraction(parts: &[Tok], digits: &str, v: f64) -> String {
    let d = digits.as_bytes();
    let counts = d.iter().rposition(|b| *b != b'0').map_or(0, |i| i + 1);
    let mut out = String::new();
    let mut seen = 0usize;
    for t in parts {
        let Tok::Digit(kind) = t else {
            out.push_str(&literal(t, v));
            continue;
        };
        match d.get(seen) {
            Some(c) if seen < counts || *kind == b'0' => out.push(*c as char),
            _ if *kind == b'?' => out.push(' '),
            _ => {}
        }
        seen += 1;
    }
    out
}

/// A section's commas told apart: one between digit places writes
/// thousands apart, one after the last place divides by a thousand, any
/// other is text. The parts without the first two kinds, whether to
/// group, and the thousands to divide by.
fn commas(parts: &[Tok]) -> (Vec<Tok>, bool, i32) {
    let digit = |t: Option<&Tok>| matches!(t, Some(Tok::Digit(_)));
    let (mut out, mut group, mut scale) = (Vec::new(), false, 0i32);
    let mut i = 0usize;
    while let Some(t) = parts.get(i) {
        if *t != Tok::Comma {
            out.push(t.clone());
            i += 1;
            continue;
        }
        let run = parts[i..].iter().take_while(|t| **t == Tok::Comma).count();
        if !digit(i.checked_sub(1).and_then(|p| parts.get(p))) {
            out.extend(std::iter::repeat_n(Tok::Lit(",".into()), run));
        } else if digit(parts.get(i + run)) {
            group = true;
        } else {
            scale = scale.saturating_add(run as i32);
        }
        i += run;
    }
    (out, group, scale)
}

/// `v` (not negative) as a section of digit places shows it.
fn number(v: f64, parts: &[Tok]) -> String {
    let (parts, group, scale) = commas(parts);
    let digits = |t: &[Tok]| t.iter().filter(|t| matches!(t, Tok::Digit(_))).count();
    if digits(&parts) == 0 {
        return parts.iter().map(|t| literal(t, v)).collect();
    }
    let percents = parts.iter().filter(|t| **t == Tok::Percent).count() as i32;
    let mut dec = Dec::of(v);
    if !dec.digits.is_empty() {
        dec.exp = dec.exp.saturating_add(2 * percents).saturating_sub(3 * scale);
    }
    let point = parts.iter().position(|t| *t == Tok::Point);
    if let Some(e) = parts.iter().position(|t| matches!(t, Tok::Exp(_))) {
        return scientific(dec, &parts, e, group, v);
    }
    if point.is_none()
        && let Some(out) = fraction(&dec, &parts, v)
    {
        return out;
    }
    let (whole, after) = parts.split_at(point.unwrap_or(parts.len()));
    let after = after.get(1..).unwrap_or_default();
    dec.round(digits(after));
    let mut out = fill_whole(whole, &dec.whole(), group, v);
    if digits(whole) == 0 {
        // `.00` has no place for the whole digits: they stand before the point.
        out.push_str(&dec.whole());
    }
    if point.is_some() {
        out.push('.');
        out.push_str(&fill_fraction(after, &dec.fraction(digits(after)), v));
    }
    out
}

/// `0.00E+00`: the mantissa in the places before `E`, the exponent a
/// multiple of the whole places (`##0.0E+0` steps by three).
fn scientific(mut dec: Dec, parts: &[Tok], e: usize, group: bool, v: f64) -> String {
    let digits = |t: &[Tok]| t.iter().filter(|t| matches!(t, Tok::Digit(_))).count();
    let (mantissa, power) = (&parts[..e], parts.get(e + 1..).unwrap_or_default());
    let point = mantissa.iter().position(|t| *t == Tok::Point);
    let (whole, after) = mantissa.split_at(point.unwrap_or(mantissa.len()));
    let after = after.get(1..).unwrap_or_default();
    let step = digits(whole).clamp(1, 64) as i32;
    let mut exp = 0i32;
    if !dec.digits.is_empty() {
        exp = dec.exp - 1;
        exp -= exp.rem_euclid(step);
        dec.exp -= exp;
        dec.round(digits(after));
        if dec.exp > step {
            // The rounding carried into one place more: 9.99 is 1.00E+01.
            dec.exp -= step;
            exp += step;
        }
    }
    let mut out = fill_whole(whole, &dec.whole(), group, v);
    if point.is_some() {
        out.push('.');
        out.push_str(&fill_fraction(after, &dec.fraction(digits(after)), v));
    }
    out.push('E');
    match (exp < 0, &parts[e]) {
        (true, _) => out.push('-'),
        (false, Tok::Exp(true)) => out.push('+'),
        _ => {}
    }
    out.push_str(&fill_whole(power, &exp.unsigned_abs().to_string(), false, v));
    out
}

/// `# ?/?`: the whole part, then the nearest fraction whose denominator
/// fits its places (or is the number the code names: `# ?/8`). `None`
/// when the section is no fraction.
fn fraction(dec: &Dec, parts: &[Tok], v: f64) -> Option<String> {
    let digit = |t: &Tok| matches!(t, Tok::Digit(_));
    let slash = parts.iter().position(|t| *t == Tok::Slash)?;
    // The numerator: the digit places right before the slash.
    let top = parts[..slash].iter().rposition(|t| !digit(t)).map_or(0, |i| i + 1);
    if top == slash {
        return None;
    }
    // The denominator: digit places, or a number written out.
    let below = &parts[slash + 1..];
    let fixed = |t: &Tok| matches!(t, Tok::Lit(s) if s.len() == 1 && s.as_bytes()[0].is_ascii_digit());
    let len = below.iter().take_while(|t| digit(t) || fixed(t)).count().min(9);
    if len == 0 {
        return None;
    }
    let named: Option<u64> = below[..len].iter().any(fixed).then(|| {
        below[..len].iter().fold(0u64, |n, t| match t {
            Tok::Lit(s) => n * 10 + u64::from(s.as_bytes()[0] - b'0'),
            _ => n * 10,
        })
    });
    let mixed = parts[..top].iter().any(digit);
    // The value as the sheet keeps it, percent and scaling applied.
    let x: f64 = format!("0.{}e{}", dec.digits.iter().map(|d| (b'0' + d) as char).collect::<String>(), dec.exp)
        .parse()
        .unwrap_or(0.0);
    let mut whole = if mixed { x.floor() } else { 0.0 };
    let part = x - whole;
    let (mut n, d) = match named {
        Some(d) => ((part * d as f64).round() as u64, d.max(1)),
        None => nearest(part, 10u64.pow(len as u32) - 1),
    };
    if mixed && n >= d {
        whole += 1.0;
        n = 0;
    }
    let whole_digits = if whole >= 1.0 { format!("{whole:.0}") } else { String::new() };
    let mut out = String::new();
    if mixed && n == 0 {
        // No fraction left: the whole number alone.
        let alone = if whole_digits.is_empty() { "0" } else { &whole_digits };
        out.push_str(fill_whole(&parts[..top], alone, false, v).trim_end());
    } else {
        out.push_str(&fill_whole(&parts[..top], &whole_digits, false, v));
        out.push_str(&fill_whole(&parts[top..slash], &n.to_string(), false, v));
        out.push('/');
        out.push_str(&d.to_string());
    }
    out.extend(below[len..].iter().map(|t| literal(t, v)));
    Some(out)
}

/// The fraction nearest `x` (0 ≤ x, small) with a denominator of at most
/// `max`: every denominator tried when they are few, else the continued
/// fraction's last step that fits.
fn nearest(x: f64, max: u64) -> (u64, u64) {
    if max <= 999 {
        let mut best = (0u64, 1u64, f64::MAX);
        for d in 1..=max {
            let n = (x * d as f64).round();
            let miss = (x - n / d as f64).abs();
            if miss < best.2 - 1e-12 {
                best = (n as u64, d, miss);
            }
        }
        return (best.0, best.1);
    }
    let (mut p0, mut q0, mut p1, mut q1) = (0u64, 1u64, 1u64, 0u64);
    let mut rest = x;
    for _ in 0..40 {
        let a = rest.floor();
        let (Some(p), Some(q)) = (
            (a as u64).checked_mul(p1).and_then(|n| n.checked_add(p0)),
            (a as u64).checked_mul(q1).and_then(|n| n.checked_add(q0)),
        ) else {
            break;
        };
        if q > max {
            break;
        }
        (p0, q0, p1, q1) = (p1, q1, p, q);
        if rest - a < 1e-9 {
            break;
        }
        rest = 1.0 / (rest - a);
    }
    (p1, q1.max(1))
}

// ---- dates and times ----

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// A day serial's year, month, day and weekday (0 is Sunday). The 1900
/// system counts a 29 February 1900 that never was (serial 60): the days
/// before it are one later than the count from 1899-12-30 says.
fn day(serial: i64, date1904: bool) -> (i64, usize, i64, usize) {
    let serial = if date1904 { serial + 1462 } else { serial };
    if !date1904 && (0..=60).contains(&serial) {
        let weekday = ((serial + 6) % 7) as usize;
        return match serial {
            0 => (1900, 1, 0, weekday),
            1..=31 => (1900, 1, serial, weekday),
            _ => (1900, 2, serial - 31, weekday),
        };
    }
    // Days since 1970 to a civil date (H. Hinnant's `civil_from_days`).
    let days = serial - 25_569;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m as usize, d, (days + 4).rem_euclid(7) as usize)
}

/// A serial day and its fraction as a section of date letters shows
/// them. The time is rounded to the smallest part shown (a second, or
/// the fraction of one the code asks for), never up from a part hidden.
fn date(v: f64, parts: &[Tok], date1904: bool) -> String {
    if v.abs() > DAY_CAP {
        return general(v);
    }
    // The digits of a second shown: the zeros after a point.
    let sub_at = |i: usize| {
        (parts.get(i) == Some(&Tok::Point))
            .then(|| parts[i + 1..].iter().take_while(|t| **t == Tok::Digit(b'0')).count())
            .filter(|n| *n > 0)
    };
    let sub = (0..parts.len()).filter_map(sub_at).max().unwrap_or(0).min(3);
    let unit = 10i64.pow(sub as u32);
    let elapsed = parts.iter().any(|t| matches!(t, Tok::Elapsed(..)));
    let ticks = (v * 86_400.0 * unit as f64).round() as i64;
    // A duration counts on from zero; a negative one is its length, signed.
    let (ticks, sign) = if elapsed && ticks < 0 { (-ticks, "-") } else { (ticks, "") };
    let per_day = 86_400 * unit;
    let (serial, in_day) = (ticks.div_euclid(per_day), ticks.rem_euclid(per_day));
    let (year, month, dom, weekday) = day(serial, date1904);
    let (secs, fraction) = (in_day / unit, in_day % unit);
    let (h, mi, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let half = parts.iter().any(|t| matches!(t, Tok::AmPm(_)));
    let timed = |t: &Tok| matches!(t, Tok::Date(..) | Tok::Elapsed(..));
    // `m` is minutes after an hour or before seconds, else a month.
    let minutes = |i: usize| {
        let before = parts[..i].iter().rev().find(|t| timed(t));
        let after = parts[i + 1..].iter().find(|t| timed(t));
        matches!(before, Some(Tok::Date(b'h', _) | Tok::Elapsed(b'h', _)))
            || matches!(after, Some(Tok::Date(b's', _) | Tok::Elapsed(b's', _)))
    };
    let pad = |n: i64, width: usize| format!("{n:0width$}", width = width.min(20));
    let mut out = String::from(sign);
    let mut skip = 0usize;
    for (i, t) in parts.iter().enumerate() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        match t {
            Tok::Date(b'y', n) if *n <= 2 => out.push_str(&pad(year.rem_euclid(100), 2)),
            Tok::Date(b'y', _) => out.push_str(&pad(year, 4)),
            Tok::Date(b'm', n) if *n <= 2 && minutes(i) => out.push_str(&pad(mi, *n)),
            Tok::Date(b'm', n) => {
                let name = MONTHS[(month - 1).min(11)];
                match n {
                    1 | 2 => out.push_str(&pad(month as i64, *n)),
                    3 => out.push_str(&name[..3]),
                    5 => out.push_str(&name[..1]),
                    _ => out.push_str(name),
                }
            }
            Tok::Date(b'd', n) => match n {
                1 | 2 => out.push_str(&pad(dom, *n)),
                3 => out.push_str(&DAYS[weekday % 7][..3]),
                _ => out.push_str(DAYS[weekday % 7]),
            },
            Tok::Date(b'h', n) => out.push_str(&pad(if half { (h + 11) % 12 + 1 } else { h }, (*n).min(2))),
            Tok::Date(b's', n) => out.push_str(&pad(s, (*n).min(2))),
            Tok::Elapsed(b'h', n) => out.push_str(&pad(ticks / unit / 3600, *n)),
            Tok::Elapsed(b'm', n) => out.push_str(&pad(ticks / unit / 60, *n)),
            Tok::Elapsed(_, n) => out.push_str(&pad(ticks / unit, *n)),
            Tok::AmPm(true) => out.push_str(if h < 12 { "AM" } else { "PM" }),
            Tok::AmPm(false) => out.push_str(if h < 12 { "A" } else { "P" }),
            Tok::Point => match sub_at(i) {
                Some(n) => {
                    let shown = n.min(sub);
                    out.push('.');
                    out.push_str(&pad(fraction / 10i64.pow((sub - shown) as u32), shown));
                    skip = n;
                }
                None => out.push('.'),
            },
            Tok::Digit(_) | Tok::General => {}
            other => out.push_str(&literal(other, v)),
        }
    }
    out
}

#[cfg(test)]
// Numbers that look like constants are numbers a cell may hold.
#[allow(clippy::approx_constant, clippy::excessive_precision)]
mod tests {
    use super::*;

    fn shown(cases: &[(f64, &str, &str)]) {
        for (value, code, want) in cases {
            assert_eq!(format(*value, code, false), *want, "{value} as {code}");
        }
    }

    #[test]
    fn general_shows_a_number_plainly() {
        shown(&[
            (0.0, "General", "0"),
            (-0.0, "General", "0"),
            (1.0, "General", "1"),
            (-17.0, "general", "-17"),
            (0.1 + 0.2, "General", "0.3"),
            (1.0 / 3.0, "General", "0.33333333333"),
            (2.0 / 3.0, "General", "0.66666666667"),
            (1234567.891234, "General", "1234567.8912"),
            (123456789012345.0, "General", "123456789012345"),
            (123456789012.5, "General", "123456789013"),
            (1.23e15, "General", "1.23E+15"),
            (1.23e16, "General", "1.23E+16"),
            (1.23456789e20, "General", "1.23457E+20"),
            (1e300, "General", "1E+300"),
            (0.000012345, "General", "0.000012345"),
            (1.5e-10, "General", "1.5E-10"),
            (-2.5e-12, "General", "-2.5E-12"),
            (99.99, "", "99.99"),
            (5.0, "@", "5"),
            (0.5, "General\" units\"", "0.5 units"),
        ]);
    }

    #[test]
    fn digit_places_round_pad_and_group() {
        shown(&[
            (1234.5678, "0", "1235"),
            (1234.5678, "0.00", "1234.57"),
            (1.005, "0.00", "1.01"),
            (0.125, "0.00", "0.13"),
            (2.5, "0", "3"),
            (-2.5, "0", "-3"),
            (0.0, "0.00", "0.00"),
            (-0.001, "0.00", "-0.00"),
            (5.0, "000", "005"),
            (1234567.0, "#,##0", "1,234,567"),
            (999.0, "#,##0", "999"),
            (0.0, "#,##0", "0"),
            (1000.0, "#,##0.00", "1,000.00"),
            (-1234.5, "#,##0.00", "-1,234.50"),
            (5.0, "0,000", "0,005"),
            (0.0, "#", ""),
            (0.5, "#.##", ".5"),
            (5.0, "#.#", "5."),
            (12.5, ".00", "12.50"),
            (1.5, "0.0#", "1.5"),
            (1.25, "0.0#", "1.25"),
            (1.5, "0.0?", "1.5"),
            (1234567.0, "#,##0,", "1,235"),
            (1234567.0, "0.0,,", "1.2"),
            (1234567.0, "0,,\"M\"", "1M"),
            (0.256, "0%", "26%"),
            (0.256, "0.00%", "25.60%"),
            (1.0, "0%", "100%"),
            (123456789.0, "000-00-0000", "123-45-6789"),
            (5551234567.0, "(000) 000-0000", "(555) 123-4567"),
            (1e20, "0", "100000000000000000000"),
            (12.0, "0 \"kg\"", "12 kg"),
            (12.0, "\\x0", "x12"),
            (3.0, "\"no\"", "no"),
        ]);
    }

    #[test]
    fn sections_and_conditions_choose_how_a_value_is_shown() {
        shown(&[
            (5.0, "0.0;(0.0)", "5.0"),
            (-5.0, "0.0;(0.0)", "(5.0)"),
            (0.0, "0.0;(0.0)", "0.0"),
            (0.0, "0;-0;\"zero\"", "zero"),
            (-3.0, "0;-0;\"zero\"", "-3"),
            (-3.0, "0;;", ""),
            (7.0, "0;-0;;@", "7"),
            (7.0, "0;@", "7"),
            (150.0, "[>=100]\"big \"0;[<0]\"neg \"0;\"small \"0", "big 150"),
            (-4.0, "[>=100]\"big \"0;[<0]\"neg \"0;\"small \"0", "neg 4"),
            (4.0, "[>=100]\"big \"0;[<0]\"neg \"0;\"small \"0", "small 4"),
            (-5.0, "[>=100]0;0.0", "-5.0"),
            (1.0, "[=1]\"yes\";\"no\"", "yes"),
            (2.0, "[=1]\"yes\";\"no\"", "no"),
            (1234.0, "[Red]#,##0;[Blue](#,##0)", "1,234"),
            (-1234.0, "[Red]#,##0;[Blue](#,##0)", "(1,234)"),
            (1234.5, "[$€-407] #,##0.00", "€ 1,234.50"),
            (1234.5, "#,##0.00 [$zł-415]", "1,234.50 zł"),
            (1234.5, "[$-409]0.0", "1234.5"),
            (-1234.5, "$#,##0.00", "-$1,234.50"),
            (1234.0, "_(* #,##0_);_(* (#,##0);_(* \"-\"_);_(@_)", "1,234"),
            (-1234.0, "_($* #,##0.00_);_($* (#,##0.00);_($* \"-\"??_);_(@_)", "$(1,234.00)"),
            (0.0, "_(* #,##0_);_(* (#,##0);_(* \"-\"_);_(@_)", "-"),
        ]);
    }

    #[test]
    fn scientific_and_fractions() {
        shown(&[
            (12345.0, "0.00E+00", "1.23E+04"),
            (0.00012345, "0.00E+00", "1.23E-04"),
            (0.0, "0.00E+00", "0.00E+00"),
            (9.996, "0.00E+00", "1.00E+01"),
            (-12345.0, "0.00E+00", "-1.23E+04"),
            (12345.0, "0.0E-0", "1.2E4"),
            (0.012, "0.0E-0", "1.2E-2"),
            (12345.0, "##0.0E+0", "12.3E+3"),
            (1234567.0, "##0.0E+0", "1.2E+6"),
            (999960.0, "##0.0E+0", "1.0E+6"),
            (5.5, "# ?/?", "5 1/2"),
            (0.5, "# ?/?", "1/2"),
            (5.0, "# ?/?", "5"),
            (0.0, "# ?/?", "0"),
            (3.14159, "# ??/??", "3 14/99"),
            (0.333, "# ?/?", "1/3"),
            (2.999, "# ?/?", "3"),
            (1.75, "?/?", "7/4"),
            (0.3, "# ?/8", "2/8"),
            (1.5, "# ??/100", "1 50/100"),
            (-5.5, "# ?/?", "-5 1/2"),
            (3.14159265, "# ???/???", "3  16/113"),
            (0.14159265, "# ????/????", "16/113"),
        ]);
    }

    #[test]
    fn dates_and_times_are_read_from_a_serial_day() {
        shown(&[
            (45000.0, "yyyy-mm-dd", "2023-03-15"),
            (45000.0, "dddd, d mmmm yyyy", "Wednesday, 15 March 2023"),
            (45000.0, "ddd d-mmm-yy", "Wed 15-Mar-23"),
            (45000.0, "m/d/yy", "3/15/23"),
            (45000.0, "mmmmm", "M"),
            (45000.75, "yyyy-mm-dd hh:mm:ss", "2023-03-15 18:00:00"),
            (45000.75, "h:mm AM/PM", "6:00 PM"),
            (0.0, "h:mm AM/PM", "12:00 AM"),
            (0.5, "h:mm:ss A/P", "12:00:00 P"),
            (0.524259259, "hh:mm:ss", "12:34:56"),
            (0.524259259, "h:mm", "12:34"),
            (0.524259259, "mm:ss", "34:56"),
            (0.5242650463, "mm:ss.0", "34:56.5"),
            (0.5242650463, "h:mm:ss.00", "12:34:56.50"),
            (0.999999, "h:mm:ss", "0:00:00"),
            (1.5, "[h]:mm:ss", "36:00:00"),
            (1.5, "[mm]:ss", "2160:00"),
            (0.5, "[s]", "43200"),
            (-0.25, "[h]:mm", "-6:00"),
            (61.0, "yyyy-mm-dd", "1900-03-01"),
            (60.0, "yyyy-mm-dd", "1900-02-29"),
            (59.0, "yyyy-mm-dd", "1900-02-28"),
            (1.0, "yyyy-mm-dd dddd", "1900-01-01 Sunday"),
            (2958465.0, "yyyy-mm-dd", "9999-12-31"),
            (-1.0, "yyyy-mm-dd", "1899-12-29"),
            (1e9, "yyyy-mm-dd", "1000000000"),
            (45000.0, "[$-409]d\\ mmm\\ yyyy;@", "15 Mar 2023"),
            (45000.0, "yyyy\"年\"m\"月\"d\"日\"", "2023年3月15日"),
            (45000.5, "d/m/yyyy h.mm", "15/3/2023 12.00"),
        ]);
        assert_eq!(format(0.0, "yyyy-mm-dd", true), "1904-01-01");
        assert_eq!(format(43538.0, "yyyy-mm-dd", true), "2023-03-15");
    }

    #[test]
    fn every_built_in_format_is_a_code() {
        assert_eq!(
            (builtin(0), builtin(2), builtin(14), builtin(49), builtin(999)),
            ("General", "0.00", "yyyy-mm-dd", "@", "General")
        );
        for id in 0..200 {
            assert!(!format(-1234.5678, builtin(id), false).is_empty(), "{id}");
            if matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58) {
                assert!(format(45000.5, builtin(id), false).contains(['0', '1', '2']), "{id} is a date or a time");
            }
        }
        assert_eq!(format(45000.5, builtin(22), false), "2023-03-15 12:00");
        assert_eq!(format(-1234.5, builtin(39), false), "(1,234.50)");
        assert_eq!(format(1234567.0, builtin(48), false), "1.2E+6");
    }

    /// No code and no value panic or run long: a number comes back.
    #[test]
    fn hostile_codes_and_values_are_bounded() {
        let long = "0".repeat(400);
        let deep = format!("0.{long}E+{long}");
        let huge = "#".repeat(10_000);
        let codes = [
            "",
            ";",
            ";;;",
            ";;;;;;",
            "[",
            "[$",
            "[>",
            "[>=x]0",
            "\"",
            "\\",
            "_",
            "*",
            "E+",
            "0E+",
            "/",
            "?/",
            "/?",
            "0/0",
            "#/#######################",
            ".",
            ",",
            ",,,",
            "%%%%%%%%",
            "[h",
            "[hhhhhhhhhhhhhhhhhhhhhhhhhhhh]",
            "yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy",
            "s.000000000000",
            "AM/PM",
            "a/p",
            "General;General;General;General",
            "@@@",
            "0.0.0",
            "0,0,0,",
            "ñ0é",
            &long,
            &deep,
            &huge,
        ];
        let values = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.5,
            1e-320,
            f64::MIN_POSITIVE,
            f64::MAX,
            f64::MIN,
            1e308,
            -1e-308,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            2958465.99999,
            -2958465.5,
            1e15,
            123456789.123456789,
        ];
        for code in codes {
            for v in values {
                for date1904 in [false, true] {
                    assert!(format(v, code, date1904).len() < 4096, "{v} as {code}");
                }
            }
        }
        assert_eq!(format(f64::NAN, "0.00", false), "#NUM!");
        assert_eq!(format(1.0, &huge, false), "1");
    }
}
