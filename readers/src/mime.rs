//! An internet message's own grammar (RFC 5322 and MIME): its header
//! fields unfolded and decoded, its parameters, addresses and dates, its
//! transfer encodings, and its tree of parts. Pure functions over bytes;
//! every length is checked and every walk is bounded.

use crate::charset;

/// The most header fields one block keeps, and the most bytes it may be.
const FIELD_CAP: usize = 2000;
const HEAD_CAP: usize = 1 << 20;
/// The deepest a tree of parts is walked, and the most parts kept (the
/// true count is still said).
pub const DEPTH_CAP: usize = 16;
pub const PART_CAP: usize = 2000;

/// A header block: `(lowercase name, unfolded value)` in the file's order.
#[derive(Clone, Debug, Default)]
pub struct Headers(pub Vec<(String, String)>);

impl Headers {
    /// The first field named `name` (lowercase), as it is written.
    pub fn raw(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// The first field named `name`, its encoded words read; empty when
    /// the block has none.
    pub fn text(&self, name: &str) -> String {
        self.raw(name).map(words).unwrap_or_default()
    }

    /// Every field named `name`, in order.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.0.iter().filter(move |(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// Header bytes as text: UTF-8 when they are, else Windows-1252 (raw
/// 8-bit headers are one or the other).
fn raw_text(bytes: &[u8]) -> String {
    charset::decode(bytes, "").0
}

/// A message or a part split at its first empty line: its header block
/// and its body. An mbox `From ` line before the fields is skipped; text
/// that opens with no field at all is all body.
pub fn split(bytes: &[u8]) -> (Headers, &[u8]) {
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while at < bytes.len() && at < HEAD_CAP && fields.len() < FIELD_CAP {
        let end = bytes[at..].iter().position(|b| *b == b'\n').map_or(bytes.len(), |p| at + p);
        let line = &bytes[at..end];
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let next = (end + 1).min(bytes.len());
        if line.is_empty() {
            return (Headers(fields), &bytes[next..]);
        }
        if matches!(line[0], b' ' | b'\t') {
            if let Some((_, v)) = fields.last_mut() {
                v.push(' ');
                v.push_str(raw_text(line).trim());
            }
        } else if fields.is_empty() && (line.starts_with(b"From ") || line.starts_with(b">From ")) {
            // An mbox separator: not a field.
        } else {
            let colon = line.iter().position(|b| *b == b':');
            match colon.filter(|c| *c > 0 && line[..*c].iter().all(|b| b.is_ascii_graphic())) {
                Some(c) => fields.push((
                    String::from_utf8_lossy(&line[..c]).to_ascii_lowercase(),
                    raw_text(&line[c + 1..]).trim().to_string(),
                )),
                // No field here: the body began without its empty line.
                None => return (Headers(fields), &bytes[at..]),
            }
        }
        at = next;
    }
    (Headers(fields), &bytes[at.min(bytes.len())..])
}

/// A header value with its encoded words read (RFC 2047):
/// `=?charset?B?base64?=` and `=?charset?Q?quoted=20printable?=`. White
/// space between two words is not text, and neighbours in one charset are
/// decoded as one run, so a character split across two words survives.
pub fn words(value: &str) -> String {
    let mut out = String::new();
    // The run being gathered: its charset and its bytes.
    let mut run: Option<(String, Vec<u8>)> = None;
    let flush = |run: &mut Option<(String, Vec<u8>)>, out: &mut String| {
        if let Some((cs, bytes)) = run.take() {
            out.push_str(&charset::decode(&bytes, &cs).0);
        }
    };
    let mut rest = value;
    while let Some(start) = rest.find("=?") {
        let word = (|| {
            let mut it = rest[start + 2..].splitn(3, '?');
            let (cs, kind, tail) = (it.next()?, it.next()?, it.next()?);
            let end = tail.find("?=")?;
            let bytes = match kind {
                "B" | "b" => base64(&tail.as_bytes()[..end]),
                "Q" | "q" => quoted_printable(tail[..end].replace('_', " ").as_bytes()),
                _ => return None,
            };
            // A language tag after `*` is not the charset (RFC 2231).
            let len = cs.len() + kind.len() + end + 6;
            let cs = cs.split('*').next().unwrap_or(cs);
            (!cs.is_empty()).then(|| (cs.to_ascii_lowercase(), bytes, len))
        })();
        let before = &rest[..start];
        match word {
            Some((cs, bytes, len)) => {
                let glue = before.chars().all(char::is_whitespace) && run.is_some();
                match &mut run {
                    Some((was, acc)) if glue && *was == cs => acc.extend(bytes),
                    _ => {
                        flush(&mut run, &mut out);
                        if !glue {
                            out.push_str(before);
                        }
                        run = Some((cs, bytes));
                    }
                }
                rest = &rest[start + len..];
            }
            None => {
                flush(&mut run, &mut out);
                out.push_str(&rest[..start + 2]);
                rest = &rest[start + 2..];
            }
        }
    }
    flush(&mut run, &mut out);
    out.push_str(rest);
    out
}

/// A structured field's value and its parameters:
/// `text/plain; charset="utf-8"; name*0*=utf-8''a%20; name*1*=b` is
/// `("text/plain", [charset=utf-8, name="a b"])`. Parameter names are
/// lowercase; RFC 2231 continuations and charsets and RFC 2047 words in a
/// value are read.
pub fn params(value: &str) -> (String, Vec<(String, String)>) {
    let mut pieces = split_outside_quotes(value, ';').into_iter();
    let head = pieces.next().unwrap_or_default().trim().to_string();
    // (name, section, encoded, value)
    let mut raw: Vec<(String, u32, bool, String)> = Vec::new();
    for piece in pieces {
        let Some((k, v)) = piece.split_once('=') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        let v = match v.strip_prefix('"') {
            Some(q) => unquote(q),
            None => v.to_string(),
        };
        let encoded = k.ends_with('*');
        let k = k.trim_end_matches('*');
        let (name, section) = match k.split_once('*') {
            Some((n, s)) => (n.to_string(), s.parse().unwrap_or(0)),
            None => (k.to_string(), 0),
        };
        raw.push((name, section, encoded, v));
    }
    let mut out: Vec<(String, String)> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for (name, ..) in &raw {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    for name in names {
        let mut sections: Vec<&(String, u32, bool, String)> = raw.iter().filter(|r| r.0 == name).collect();
        sections.sort_by_key(|r| r.1);
        let value = if sections.iter().any(|r| r.2) {
            // `charset'language'percent-encoded`, the charset said once.
            let mut cs = String::new();
            let mut bytes = Vec::new();
            for (i, (_, _, encoded, v)) in sections.iter().enumerate() {
                let mut v = v.as_str();
                if i == 0
                    && *encoded
                    && let Some((c, tail)) = v.split_once('\'')
                {
                    cs = c.to_string();
                    v = tail.split_once('\'').map_or(tail, |(_, t)| t);
                }
                if *encoded { bytes.extend(percent(v)) } else { bytes.extend(v.bytes()) }
            }
            charset::decode(&bytes, if cs.is_empty() { "utf-8" } else { &cs }).0
        } else {
            words(&sections.iter().map(|r| r.3.as_str()).collect::<String>())
        };
        out.push((name, value));
    }
    (head, out)
}

/// The parameter named `name` (lowercase) of a parsed field.
pub fn param<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
    params.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// `value` cut at each `sep` that is outside a quoted string.
fn split_outside_quotes(value: &str, sep: char) -> Vec<String> {
    let mut out = vec![String::new()];
    let (mut quoted, mut escaped) = (false, false);
    for c in value.chars() {
        if escaped {
            escaped = false;
        } else if c == '\\' && quoted {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else if c == sep && !quoted {
            out.push(String::new());
            continue;
        }
        out.last_mut().unwrap().push(c);
    }
    out
}

/// A quoted string's text, from just past its opening quote.
fn unquote(q: &str) -> String {
    let mut out = String::new();
    let mut chars = q.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(chars.next()),
            '"' => break,
            c => out.push(c),
        }
    }
    out
}

/// `%41` as its byte; anything else as itself.
pub fn percent(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut at = 0;
    while at < b.len() {
        let hex = (b[at] == b'%').then(|| hex_pair(b.get(at + 1..at + 3)?)).flatten();
        match hex {
            Some(v) => {
                out.push(v);
                at += 3;
            }
            None => {
                out.push(b[at]);
                at += 1;
            }
        }
    }
    out
}

fn hex_pair(h: &[u8]) -> Option<u8> {
    let d = |c: u8| (c as char).to_digit(16);
    Some((d(*h.first()?)? * 16 + d(*h.get(1)?)?) as u8)
}

/// One mailbox of an address list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Addr {
    pub name: String,
    pub addr: String,
}

impl Addr {
    /// `Ada Lovelace <ada@example.org>`, or the half there is.
    pub fn shown(&self) -> String {
        match (self.name.is_empty(), self.addr.is_empty()) {
            // A name with a list's own marks in it is quoted, so the line
            // still reads as the list it is.
            (false, false) if self.name.contains([',', ';', '<', '>', '"', '@', ':']) => {
                format!("\"{}\" <{}>", self.name.replace('"', "'"), self.addr)
            }
            (false, false) => format!("{} <{}>", self.name, self.addr),
            (true, _) => self.addr.clone(),
            (false, true) => self.name.clone(),
        }
    }
}

/// An address list (`To`, `Cc`, `From`): each mailbox's name and address,
/// quoted names, comments and groups (`Team: a@x, b@y;`) read.
pub fn addresses(value: &str) -> Vec<Addr> {
    let mut out = Vec::new();
    let (mut name, mut addr, mut comment) = (String::new(), String::new(), String::new());
    let (mut quoted, mut angle, mut depth, mut escaped) = (false, false, 0usize, false);
    let mut push = |name: &mut String, addr: &mut String, comment: &mut String| {
        let mut n = words(name.trim());
        let mut a = addr.trim().to_string();
        // A bare word with an `@` is the address itself.
        if a.is_empty() && n.contains('@') && !n.contains(' ') {
            a = std::mem::take(&mut n);
        }
        if n.is_empty() {
            n = words(comment.trim());
        }
        if !(n.is_empty() && a.is_empty()) {
            out.push(Addr { name: n, addr: a });
        }
        name.clear();
        addr.clear();
        comment.clear();
    };
    for c in value.chars() {
        if escaped {
            escaped = false;
            if depth > 0 { comment.push(c) } else { name.push(c) }
        } else if c == '\\' && (quoted || depth > 0) {
            escaped = true;
        } else if quoted {
            if c == '"' { quoted = false } else { name.push(c) }
        } else if depth > 0 {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                c => comment.push(c),
            }
        } else {
            match c {
                '"' => quoted = true,
                '(' => depth = 1,
                '<' => angle = true,
                '>' => angle = false,
                ',' | ';' if !angle => push(&mut name, &mut addr, &mut comment),
                // A group's name is not a mailbox.
                ':' if !angle => name.clear(),
                c if angle => addr.push(c),
                c => name.push(c),
            }
        }
    }
    push(&mut name, &mut addr, &mut comment);
    out
}

/// An address list as one line.
pub fn address_line(value: &str) -> String {
    addresses(value).iter().map(Addr::shown).collect::<Vec<_>>().join(", ")
}

/// A moment a header names: seconds since 1970 in UTC, and the zone it
/// was written in (minutes east), when the header said one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct When {
    pub utc: i64,
    pub offset: Option<i32>,
}

impl When {
    /// `2026-12-04 10:30:00 +01:00`, in the zone the sender wrote; a
    /// time whose zone is not said is shown in UTC and says so.
    pub fn shown(&self) -> String {
        match self.offset {
            Some(0) | None => crate::schema::utc(self.utc),
            Some(m) => {
                let local = crate::schema::utc(self.utc + i64::from(m) * 60);
                let sign = if m < 0 { '-' } else { '+' };
                format!("{} {sign}{:02}:{:02}", local.trim_end_matches(" UTC"), m.abs() / 60, m.abs() % 60)
            }
        }
    }

    /// The same moment in UTC, when that is another line than [`shown`].
    pub fn utc_line(&self) -> Option<String> {
        self.offset.filter(|m| *m != 0).map(|_| crate::schema::utc(self.utc))
    }
}

/// Days since 1970-01-01 of a civil date (H. Hinnant's `days_from_civil`).
pub fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The month a three-letter English name names, 1 to 12.
pub fn month(name: &str) -> Option<i64> {
    const M: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let n = name.get(..3)?.to_ascii_lowercase();
    M.iter().position(|m| *m == n).map(|i| i as i64 + 1)
}

/// A `Date` field (RFC 5322, with the obsolete forms mail still carries:
/// two-digit years, zone names, a missing weekday or seconds), or the
/// `asctime` date of an mbox `From ` line (`Mon Jan  5 09:30:00 2026`).
pub fn date(value: &str) -> Option<When> {
    // Comments say nothing a parser needs.
    let mut clean = String::new();
    let mut depth = 0;
    for c in value.chars() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            c if depth == 0 => clean.push(c),
            _ => {}
        }
    }
    let tokens: Vec<&str> = clean.split(|c: char| c.is_whitespace() || c == ',').filter(|t| !t.is_empty()).collect();
    let (mut day, mut mon, mut year, mut time, mut zone) = (None, None, None, None, None);
    for t in &tokens {
        if t.contains(':') && time.is_none() {
            let mut p = t.split(':').map(|x| x.parse::<i64>().ok());
            time = Some((p.next()??, p.next()??, p.next().flatten().unwrap_or(0)));
        } else if let Ok(n) = t.parse::<i64>() {
            let signed = t.starts_with(['+', '-']);
            if signed && t.len() == 5 && time.is_some() {
                // `-0000` is UTC with the sender's zone unsaid.
                zone = Some((*t != "-0000").then_some((n / 100 * 60 + n % 100) as i32));
            } else if signed {
                return None;
            } else if day.is_none() && t.len() <= 2 {
                day = Some(n);
            } else if year.is_none() {
                year = Some(match (t.len(), n) {
                    (1..=2, n) if n < 50 => n + 2000,
                    (1..=3, n) => n + 1900,
                    (_, n) => n,
                });
            }
        } else if mon.is_none() && month(t).is_some() && t.len() == 3 {
            mon = month(t);
        } else if time.is_some() && zone.is_none() {
            zone = match t.to_ascii_uppercase().as_str() {
                "UT" | "GMT" | "UTC" | "Z" => Some(Some(0)),
                "EDT" => Some(Some(-240)),
                "EST" | "CDT" => Some(Some(-300)),
                "CST" | "MDT" => Some(Some(-360)),
                "MST" | "PDT" => Some(Some(-420)),
                "PST" => Some(Some(-480)),
                _ => None,
            };
        }
    }
    let (day, mon, year, (h, mi, s)) = (day?, mon?, year?, time?);
    if !(1..=31).contains(&day) || h > 23 || mi > 59 || s > 60 || !(1..=9999).contains(&year) {
        return None;
    }
    let offset = zone.flatten();
    let utc = days(year, mon, day) * 86_400 + h * 3600 + mi * 60 + s - i64::from(offset.unwrap_or(0)) * 60;
    Some(When { utc, offset })
}

/// Base64, as mail carries it: line breaks and stray bytes skipped, the
/// text ending at its padding.
pub fn base64(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut n) = (0u32, 0u32);
    for c in s {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
            acc &= (1 << n) - 1;
        }
    }
    out
}

/// Quoted-printable: `=C3=A9` is two bytes, `=` at a line's end joins it
/// to the next, the rest are themselves.
pub fn quoted_printable(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut at = 0;
    while at < b.len() {
        if b[at] != b'=' {
            out.push(b[at]);
            at += 1;
        } else if let Some(v) = b.get(at + 1..at + 3).and_then(hex_pair) {
            out.push(v);
            at += 3;
        } else if b.get(at + 1) == Some(&b'\n') {
            at += 2;
        } else if b.get(at + 1..at + 3) == Some(b"\r\n") {
            at += 3;
        } else {
            out.push(b'=');
            at += 1;
        }
    }
    out
}

/// A uuencoded body: the bytes between its `begin` and `end` lines (or
/// of bare encoded lines), and the file name `begin` gave.
pub fn uudecode(b: &[u8]) -> (Vec<u8>, String) {
    let mut out = Vec::new();
    let mut name = String::new();
    for line in b.split(|c| *c == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if let Some(rest) = line.strip_prefix(b"begin ") {
            name = String::from_utf8_lossy(rest).split_once(' ').map(|(_, n)| n.trim().to_string()).unwrap_or_default();
            continue;
        }
        if line == b"end" || line.is_empty() {
            continue;
        }
        let want = usize::from(line[0].wrapping_sub(32) & 63);
        let mut got = Vec::with_capacity(want + 3);
        for quad in line[1..].chunks(4) {
            let v = |i: usize| u32::from(quad.get(i).copied().unwrap_or(b' ').wrapping_sub(32) & 63);
            let n = v(0) << 18 | v(1) << 12 | v(2) << 6 | v(3);
            got.extend([(n >> 16) as u8, (n >> 8) as u8, n as u8]);
        }
        got.truncate(want);
        out.extend(got);
    }
    (out, name)
}

/// `body` as its transfer encoding left it: the bytes the sender meant.
pub fn transfer_decode(body: &[u8], encoding: &str) -> Vec<u8> {
    match encoding {
        "base64" => base64(body),
        "quoted-printable" => quoted_printable(body),
        "x-uuencode" | "uuencode" | "x-uue" | "uue" => uudecode(body).0,
        _ => body.to_vec(),
    }
}

/// How many bytes `body` decodes to, without decoding it.
pub fn decoded_len(body: &[u8], encoding: &str) -> u64 {
    match encoding {
        "base64" => {
            let chars = body
                .iter()
                .take_while(|c| **c != b'=')
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'-' | b'_'))
                .count() as u64;
            chars * 6 / 8
        }
        "quoted-printable" | "x-uuencode" | "uuencode" | "x-uue" | "uue" => {
            transfer_decode(body, encoding).len() as u64
        }
        _ => body.len() as u64,
    }
}

/// One node of a message's MIME tree: its header block parsed, its body
/// as the file holds it, and, for a multipart, its parts.
#[derive(Debug, Default)]
pub struct Part<'a> {
    pub headers: Headers,
    /// `text/plain`, lowercase; a part that says none is text.
    pub ctype: String,
    pub params: Vec<(String, String)>,
    /// `base64`, `quoted-printable`, `7bit`…, lowercase.
    pub encoding: String,
    /// `inline`, `attachment` or empty.
    pub disposition: String,
    pub dparams: Vec<(String, String)>,
    pub body: &'a [u8],
    pub kids: Vec<Part<'a>>,
}

/// What a walk over a tree found beyond the tree itself.
#[derive(Debug, Default)]
pub struct Walk {
    /// Every part the message holds, true past [`PART_CAP`].
    pub parts: usize,
    /// Whether a nest ran past [`DEPTH_CAP`] and was left as it is.
    pub too_deep: bool,
}

impl<'a> Part<'a> {
    /// The message or part in `bytes`, its multiparts split: at most
    /// [`PART_CAP`] parts kept and [`DEPTH_CAP`] levels walked. A nested
    /// `message/rfc822` stays one leaf: its reader opens it when it shows it.
    pub fn parse(bytes: &'a [u8], walk: &mut Walk) -> Part<'a> {
        Self::parse_at(bytes, walk, 0, "text/plain")
    }

    fn parse_at(bytes: &'a [u8], walk: &mut Walk, depth: usize, default: &str) -> Part<'a> {
        let (headers, body) = split(bytes);
        walk.parts += 1;
        let (ctype, cparams) = headers.raw("content-type").map(params).unwrap_or_default();
        let ctype = if ctype.contains('/') { ctype.to_ascii_lowercase() } else { default.to_string() };
        let (disposition, dparams) = headers.raw("content-disposition").map(params).unwrap_or_default();
        let encoding = headers.raw("content-transfer-encoding").unwrap_or("7bit").trim().to_ascii_lowercase();
        let mut part = Part {
            ctype,
            params: cparams,
            encoding,
            disposition: disposition.to_ascii_lowercase(),
            dparams,
            body,
            headers,
            kids: Vec::new(),
        };
        let boundary = param(&part.params, "boundary").filter(|b| !b.is_empty()).map(str::to_string);
        if let (true, Some(boundary)) = (part.ctype.starts_with("multipart/"), boundary) {
            if depth >= DEPTH_CAP {
                walk.too_deep = true;
                return part;
            }
            let default = if part.ctype == "multipart/digest" { "message/rfc822" } else { "text/plain" };
            for piece in pieces(body, boundary.as_bytes()) {
                if walk.parts >= PART_CAP {
                    // Counted, not kept: the true total stands.
                    walk.parts += 1;
                    continue;
                }
                part.kids.push(Self::parse_at(piece, walk, depth + 1, default));
            }
        }
        part
    }

    /// A parameter of the content type.
    pub fn param(&self, name: &str) -> Option<&str> {
        param(&self.params, name)
    }

    /// The file name the part gives itself.
    pub fn filename(&self) -> Option<String> {
        param(&self.dparams, "filename").or_else(|| self.param("name")).filter(|n| !n.trim().is_empty()).map(|n| {
            // A name is a name: no folder of the sender's comes with it.
            n.rsplit(['/', '\\']).next().unwrap_or(n).trim().to_string()
        })
    }

    /// The content id, without its angle brackets.
    pub fn cid(&self) -> Option<&str> {
        self.headers.raw("content-id").map(|c| c.trim().trim_start_matches('<').trim_end_matches('>'))
    }

    /// The body's bytes, its transfer encoding undone.
    pub fn decoded(&self) -> Vec<u8> {
        transfer_decode(self.body, &self.encoding)
    }

    /// The decoded size, without decoding.
    pub fn size(&self) -> u64 {
        decoded_len(self.body, &self.encoding)
    }

    /// A text part's text in its charset, and why when it could not be
    /// read faithfully. At most `cap` encoded bytes are read.
    pub fn text(&self, cap: usize) -> (String, Option<String>) {
        let body = &self.body[..self.body.len().min(cap)];
        let bytes = transfer_decode(body, &self.encoding);
        charset::decode(&bytes, self.param("charset").unwrap_or(""))
    }

    /// Every leaf under this part, itself when it is one.
    pub fn leaves<'s>(&'s self, out: &mut Vec<&'s Part<'a>>) {
        if self.kids.is_empty() {
            out.push(self);
        }
        for k in &self.kids {
            k.leaves(out);
        }
    }
}

/// A multipart body's pieces: what stands between its boundary lines,
/// the preamble and the epilogue left out. A body cut before its closing
/// boundary still gives its last piece.
fn pieces<'a>(body: &'a [u8], boundary: &[u8]) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut at = 0;
    while at <= body.len() {
        let end = body[at..].iter().position(|b| *b == b'\n').map_or(body.len(), |p| at + p);
        let line = &body[at..end];
        if let Some(rest) = line.strip_prefix(b"--").and_then(|l| l.strip_prefix(boundary)) {
            let rest = rest.trim_ascii_end();
            if rest.is_empty() || rest == b"--" {
                if let Some(s) = start {
                    // The line break before a boundary belongs to it.
                    let mut e = at.saturating_sub(1).max(s);
                    if e > s && body[e - 1] == b'\r' {
                        e -= 1;
                    }
                    out.push(&body[s..e]);
                }
                start = (rest.is_empty()).then_some((end + 1).min(body.len()));
                if start.is_none() {
                    return out;
                }
            }
        }
        if end >= body.len() {
            break;
        }
        at = end + 1;
    }
    if let Some(s) = start.filter(|s| *s < body.len()) {
        out.push(&body[s..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_words_are_read_in_their_charsets() {
        assert_eq!(words("=?UTF-8?B?SMOpbGxv?= there"), "Héllo there");
        assert_eq!(words("=?iso-8859-1?Q?caf=E9_au?= =?utf-8?q?_lait?="), "café au lait");
        assert_eq!(words("=?koi8-r?B?8NLJ18XU?="), "Привет");
        assert_eq!(words("=?windows-1251?Q?=CF=F0=E8=E2=E5=F2?= <a@example.org>"), "Привет <a@example.org>");
        assert_eq!(words("Re: =?x-odd?X?AAAA?= plain =? cut"), "Re: =?x-odd?X?AAAA?= plain =? cut");
        // One character split across two words is one character.
        assert_eq!(words("=?utf-8?Q?=C3?= =?utf-8?Q?=A9?="), "é");
        assert_eq!(words("=?utf-8*en?Q?a=20b?="), "a b");
    }

    #[test]
    fn parameters_are_unfolded_and_decoded() {
        let (v, p) = params("text/plain; charset=\"utf-8\"; format=flowed");
        assert_eq!(
            (v.as_str(), param(&p, "charset"), param(&p, "format")),
            ("text/plain", Some("utf-8"), Some("flowed"))
        );
        let (_, p) = params("attachment; filename*0*=utf-8''r%C3%A9sum; filename*1*=%C3%A9%20v2; filename*2=.pdf");
        assert_eq!(param(&p, "filename"), Some("résumé v2.pdf"));
        let (_, p) = params("attachment; filename*=iso-8859-1'en'caf%E9.txt");
        assert_eq!(param(&p, "filename"), Some("café.txt"));
        let (_, p) = params("attachment; filename=\"=?UTF-8?B?w6kudHh0?=\"; size=3");
        assert_eq!(param(&p, "filename"), Some("é.txt"));
        let (_, p) = params("inline; filename=\"a;b \\\"c\\\".txt\"");
        assert_eq!(param(&p, "filename"), Some("a;b \"c\".txt"));
    }

    #[test]
    fn address_lists_keep_names_and_addresses() {
        let a = addresses(
            "\"Lovelace, Ada\" <ada@example.org>, bob@example.org (Bob), =?utf-8?Q?Zo=C3=AB?= <z@example.org>",
        );
        assert_eq!(a.len(), 3);
        assert_eq!(a[0], Addr { name: "Lovelace, Ada".into(), addr: "ada@example.org".into() });
        assert_eq!(a[1], Addr { name: "Bob".into(), addr: "bob@example.org".into() });
        assert_eq!(a[2].shown(), "Zoë <z@example.org>");
        assert_eq!(
            address_line("Team: a@example.org, B <b@example.org>;, c@example.org"),
            "a@example.org, B <b@example.org>, c@example.org"
        );
        assert_eq!(address_line("undisclosed-recipients:;"), "");
    }

    #[test]
    fn dates_carry_their_zone() {
        let d = date("Fri, 4 Dec 2026 10:30:00 +0100 (CET)").unwrap();
        assert_eq!(d.shown(), "2026-12-04 10:30:00 +01:00");
        assert_eq!(d.utc_line().unwrap(), "2026-12-04 09:30:00 UTC");
        assert_eq!(date("4 Dec 26 09:30 GMT").unwrap().shown(), "2026-12-04 09:30:00 UTC");
        assert_eq!(date("Fri, 04 Dec 2026 04:30:00 EST").unwrap().utc, date("4 Dec 2026 09:30:00 +0000").unwrap().utc);
        assert_eq!(date("Fri Dec  4 09:30:00 2026").unwrap().shown(), "2026-12-04 09:30:00 UTC");
        assert_eq!(date("Fri, 4 Dec 2026 09:30:00 -0000").unwrap().offset, None);
        assert_eq!(date("Thu, 31 Dec 1998 23:59:59 -0800").unwrap().shown(), "1998-12-31 23:59:59 -08:00");
        assert!(date("not a date").is_none());
        assert!(date("99 Foo 2026 25:00").is_none());
    }

    #[test]
    fn transfer_encodings_are_undone() {
        assert_eq!(base64(b"SGVs\r\nbG8=\r\n"), b"Hello");
        assert_eq!(decoded_len(b"SGVs\r\nbG8=\r\n", "base64"), 5);
        assert_eq!(quoted_printable(b"caf=C3=A9 so=\r\nft =3D ok ="), "café soft = ok =".as_bytes());
        let (bytes, name) = uudecode(b"begin 644 cat.txt\n#0V%T\n`\nend\n");
        assert_eq!((bytes.as_slice(), name.as_str()), (&b"Cat"[..], "cat.txt"));
    }

    #[test]
    fn a_multipart_is_split_at_its_boundaries() {
        let mail = b"From: a@example.org\r\nContent-Type: multipart/mixed; boundary=\"XX\"\r\n\r\npreamble\r\n--XX\r\nContent-Type: text/plain\r\n\r\nhello\r\n--XX\r\nContent-Type: application/pdf; name=\"a.pdf\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment\r\n\r\nJVBERg==\r\n--XX--\r\nepilogue\r\n";
        let mut walk = Walk::default();
        let p = Part::parse(mail, &mut walk);
        assert_eq!((p.kids.len(), walk.parts), (2, 3));
        assert_eq!(p.kids[0].body, b"hello");
        assert_eq!(p.kids[1].filename().as_deref(), Some("a.pdf"));
        assert_eq!((p.kids[1].decoded().as_slice(), p.kids[1].size()), (&b"%PDF"[..], 4));
        // A body cut before its closing boundary still gives its part.
        let cut = b"Content-Type: multipart/mixed; boundary=XX\n\n--XX\n\nhalf";
        assert_eq!(Part::parse(cut, &mut Walk::default()).kids[0].body, b"half");
    }

    /// A nest past the depth cap is left as it is, and a flood of parts
    /// is counted, not kept: neither spends the stack or the memory.
    #[test]
    fn hostile_nests_and_floods_are_bounded() {
        let mut mail = Vec::new();
        for i in 0..200 {
            mail.extend(format!("Content-Type: multipart/mixed; boundary=b{i}\n\n--b{i}\n").bytes());
        }
        let mut walk = Walk::default();
        Part::parse(&mail, &mut walk);
        assert!(walk.too_deep && walk.parts <= DEPTH_CAP + 1, "{walk:?}");
        let mut mail = b"Content-Type: multipart/mixed; boundary=X\n\n".to_vec();
        for _ in 0..PART_CAP + 500 {
            mail.extend(b"--X\n\nx\n");
        }
        let mut walk = Walk::default();
        let p = Part::parse(&mail, &mut walk);
        assert_eq!(walk.parts, PART_CAP + 501);
        assert!(p.kids.len() < PART_CAP);
    }
}
