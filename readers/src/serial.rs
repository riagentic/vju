//! Binary serializations, each decoded into the tree of its values:
//! MessagePack, CBOR, BSON, UBJSON, property lists, Protocol Buffers'
//! wire format, Bencode and Mozilla's LZ4 JSON.
//!
//! Each decoder is a walk over the bytes: nothing is instantiated, run
//! or imported. A count the file claims is checked against the bytes
//! left before anything is allocated for it, nesting stops at
//! [`DEPTH`], and one decode makes at most [`VALUES`] values.

use crate::dkit::{self, Answer, DEPTH, Input, Rd, Val, View};
use crate::sig::Hit;
use crate::util;

/// The formats this module reads.
pub const IDS: &[&str] = &["msgpack", "cbor", "bson", "ubjson", "plist", "pbwire", "bencode", "mozlz4"];

/// The most values one decode makes: past it the file is refused, never
/// held.
const VALUES: usize = 1_000_000;

type R<T> = Result<T, String>;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    let read: fn(&Input) -> R<View> = match id {
        "msgpack" => msgpack::view,
        "cbor" => cbor::view,
        "bson" => bson::view,
        "ubjson" => ubjson::view,
        "plist" => plist::view,
        "pbwire" => pbwire::view,
        "bencode" => bencode::view,
        "mozlz4" => mozlz4::view,
        _ => return None,
    };
    Some(read(input))
}

/// By signature, when no core signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(b"bplist00") {
        Some(("plist", "binary property list header"))
    } else if head.starts_with(b"mozLz40\0") {
        Some(("mozlz4", "Mozilla LZ4 header"))
    } else if head.starts_with(&[0xd9, 0xd9, 0xf7]) && head.len() > 3 {
        Some(("cbor", "self-described CBOR tag"))
    } else {
        None
    }
}

/// A closer look at what the core named `id`.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    if id != "xml" {
        return None;
    }
    let text = String::from_utf8_lossy(&head[..head.len().min(4096)]);
    (dkit::xml::root_name(&text) == Some("plist")).then_some(("plist", "an XML property list"))
}

/// A ZIP the core could not name, by its members.
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text with no core lead; `true` marks a weak one.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    if text.starts_with('<') && dkit::xml::root_name(text) == Some("plist") {
        return Some((("plist", "an XML property list"), false));
    }
    None
}

/// `None` as the reason a value could not be read to its end.
trait Need<T> {
    fn need(self) -> R<T>;
}

impl<T> Need<T> for Option<T> {
    fn need(self) -> R<T> {
        self.ok_or_else(|| "the data ends inside a value".to_string())
    }
}

/// How many more values a decode may make.
struct Budget(usize);

impl Budget {
    fn new() -> Self {
        Self(VALUES)
    }

    fn spend(&mut self) -> R<()> {
        self.0 = self.0.checked_sub(1).ok_or_else(|| format!("more than {VALUES} values: too many to show"))?;
        Ok(())
    }
}

/// Nesting past [`DEPTH`] is refused: a wall of brackets never spends
/// the stack.
fn deep(depth: usize) -> R<()> {
    if depth > DEPTH { Err(format!("nested deeper than {DEPTH}")) } else { Ok(()) }
}

/// A count the file claims, of items at least `each` bytes long: one
/// that the bytes left cannot hold is a lie, refused before anything is
/// allocated for it.
fn count(n: u64, each: usize, r: &Rd) -> R<usize> {
    let fits = usize::try_from(n).ok().filter(|n| n.checked_mul(each.max(1)).is_some_and(|need| need <= r.left()));
    fits.ok_or_else(|| format!("a count of {n} at byte {} is more than the bytes left hold", r.i))
}

/// Whether text is a person's: no control characters but line ends and
/// tabs.
fn printable(s: &str) -> bool {
    s.chars().all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
}

/// Bytes as the text they are when they are text, else as bytes.
fn textual(b: &[u8]) -> Val {
    match std::str::from_utf8(b) {
        Ok(s) if printable(s) => Val::str(s),
        _ => Val::Bytes(b.to_vec()),
    }
}

/// Whether a file is plain printable ASCII: no binary serialization a
/// name alone promised is that.
fn plain(b: &[u8]) -> bool {
    !b.is_empty() && b.iter().all(|c| matches!(c, 0x20..=0x7e | b'\n' | b'\r' | b'\t'))
}

/// A moment: seconds since 1970 and the nanoseconds past them.
fn date(secs: i64, nanos: u32) -> Val {
    let at = view_doc::utc(secs);
    Val::tag("date", Val::Raw(if nanos == 0 { at } else { format!("{at} +{:.9} s", f64::from(nanos) / 1e9) }))
}

/// A moment given as fractional seconds since 1970.
fn date_f(secs: f64) -> Val {
    if !secs.is_finite() {
        return Val::tag("date", Val::Raw(secs.to_string()));
    }
    let whole = secs.floor();
    date(whole as i64, ((secs - whole) * 1e9) as u32)
}

/// A big-endian magnitude as its decimal digits, exact. Past 4 KB of
/// magnitude the hex is the number: ten thousand digits are no reading.
pub(crate) fn decimal(mag: &[u8]) -> String {
    let mag = &mag[mag.iter().position(|b| *b != 0).unwrap_or(mag.len())..];
    if mag.len() > 4096 {
        let hex: String = mag.iter().take(32).map(|b| format!("{b:02x}")).collect();
        return format!("0x{hex}… ({} bytes of magnitude)", mag.len());
    }
    if mag.len() <= 16 {
        return mag.iter().fold(0u128, |v, b| v << 8 | u128::from(*b)).to_string();
    }
    // Limbs of 32 bits, most significant first, divided by 10^9 in turn.
    let mut limbs: Vec<u32> = Vec::new();
    let lead = mag.len() % 4;
    if lead > 0 {
        limbs.push(mag[..lead].iter().fold(0, |v, b| v << 8 | u32::from(*b)));
    }
    limbs.extend(mag[lead..].as_chunks::<4>().0.iter().map(|c| u32::from_be_bytes(*c)));
    let mut groups: Vec<u32> = Vec::new();
    while limbs.iter().any(|l| *l != 0) {
        let mut rem = 0u64;
        for l in limbs.iter_mut() {
            let cur = rem << 32 | u64::from(*l);
            *l = (cur / 1_000_000_000) as u32;
            rem = cur % 1_000_000_000;
        }
        groups.push(rem as u32);
    }
    let mut out = groups.pop().map_or_else(|| "0".to_string(), |g| g.to_string());
    for g in groups.iter().rev() {
        out.push_str(&format!("{g:09}"));
    }
    out
}

/// A magnitude and its sign as an integer: an `Int` while it fits, else
/// its exact digits.
fn big(negative: bool, mag_be: &[u8]) -> Val {
    let mag = &mag_be[mag_be.iter().position(|b| *b != 0).unwrap_or(mag_be.len())..];
    if mag.len() < 16 {
        let v = mag.iter().fold(0i128, |v, b| v << 8 | i128::from(*b));
        return Val::Int(if negative { -v } else { v });
    }
    Val::Raw(format!("{}{}", if negative { "-" } else { "" }, decimal(mag)))
}

/// A two's-complement big-endian integer.
pub(crate) fn signed(be: &[u8]) -> Val {
    if be.first().is_some_and(|b| b & 0x80 != 0) {
        // The magnitude of a negative: invert and add one.
        let mut mag: Vec<u8> = be.iter().map(|b| !b).collect();
        for b in mag.iter_mut().rev() {
            let (v, carry) = b.overflowing_add(1);
            *b = v;
            if !carry {
                break;
            }
        }
        big(true, &mag)
    } else {
        big(false, be)
    }
}

/// Sixteen bytes as a UUID.
pub(crate) fn uuid(b: &[u8]) -> String {
    let hex: String = b.iter().map(|c| format!("{c:02x}")).collect();
    match hex.len() {
        32 => format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]),
        _ => hex,
    }
}

/// An IEEE 754 half-precision float.
pub(crate) fn half(h: u16) -> f64 {
    let (sign, exp, frac) = (if h >> 15 == 1 { -1.0 } else { 1.0 }, (h >> 10) & 0x1f, f64::from(h & 0x3ff));
    sign * match exp {
        0 => frac * 2f64.powi(-24),
        31 if frac == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        e => (1.0 + frac / 1024.0) * 2f64.powi(i32::from(e) - 15),
    }
}

/// Values one after another to the bytes' end: one alone is itself,
/// several are a list. A cut file (`whole` false) keeps the values read
/// before the cut; the flag says it was cut.
fn sequence(r: &mut Rd, whole: bool, mut one: impl FnMut(&mut Rd) -> R<Val>) -> R<(Val, usize, bool)> {
    let mut items = Vec::new();
    let mut cut = false;
    while !r.eof() {
        match one(r) {
            Ok(v) => items.push(v),
            Err(_) if !whole && !items.is_empty() => {
                cut = true;
                break;
            }
            Err(e) => return Err(e),
        }
    }
    let n = items.len();
    match n {
        0 => Err("it holds no value".into()),
        1 => Ok((items.pop().unwrap(), 1, cut)),
        _ => Ok((Val::List(items), n, cut)),
    }
}

/// What a value is, in a word, for the summary.
fn kind(v: &Val) -> String {
    match v {
        Val::List(items) => util::counted(items.len(), "item", "items"),
        Val::Map(pairs) => util::counted(pairs.len(), "key", "keys"),
        Val::Tag(name, inner) => match &**inner {
            Val::List(_) | Val::Map(_) => format!("{name} · {}", kind(inner)),
            _ => name.clone(),
        },
        Val::Null => "null".into(),
        Val::Bool(_) => "a boolean".into(),
        Val::Int(_) => "an integer".into(),
        Val::Float(_) => "a float".into(),
        Val::Str(_) => "a string".into(),
        Val::Bytes(_) => "bytes".into(),
        Val::Raw(_) => "a value".into(),
    }
}

/// The view of a decoded value: its tree, its kind in the summary, and
/// the cut said when the file was read by its head only.
fn shown(v: &Val, docs: usize, cut: bool, input: &Input) -> View {
    let mut view = View::of(v);
    view = if docs > 1 {
        view.summary(util::counted(docs, "value", "values")).meta("values", docs.to_string())
    } else {
        view.summary(kind(v))
    };
    if let Some(note) = input.cut_note() {
        view = view.note(note);
    }
    if cut {
        view = view.note("the last value is cut by the read: the values before it are shown");
    }
    view
}

/// The refusal of words under a binary format's name.
fn not_text(b: &[u8], what: &str) -> R<()> {
    if plain(b) { Err(format!("not {what}: the file is plain text")) } else { Ok(()) }
}

/// The next `n` bytes, `n` being a length the file claims.
fn bytes<'a>(r: &mut Rd<'a>, n: u64) -> R<&'a [u8]> {
    let n = count(n, 1, r)?;
    r.take(n).need()
}

/// Bytes as text, a wrong byte replaced: for names and keys.
fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// MessagePack: every type of the specification, the timestamp
/// extension as a date, objects one after another as a list.
mod msgpack {
    use super::*;

    pub fn view(input: &Input) -> R<View> {
        not_text(input.head, "MessagePack")?;
        let mut budget = Budget::new();
        let mut r = Rd::new(input.head);
        let (v, n, cut) = sequence(&mut r, input.whole(), |r| value(r, 0, &mut budget))
            .map_err(|e| format!("not MessagePack: {e}"))?;
        Ok(shown(&v, n, cut, input))
    }

    fn value(r: &mut Rd, depth: usize, budget: &mut Budget) -> R<Val> {
        deep(depth)?;
        budget.spend()?;
        let b = r.u8().need()?;
        // A length of 1, 2, 4 or 8 bytes, by the type's place in its row.
        let len = |r: &mut Rd, first: u8, base: usize| r.uint(base << (b - first), true).need();
        Ok(match b {
            0x00..=0x7f => Val::Int(b.into()),
            0x80..=0x8f => map(r, (b & 15).into(), depth, budget)?,
            0x90..=0x9f => list(r, (b & 15).into(), depth, budget)?,
            0xa0..=0xbf => string(r, (b & 31).into())?,
            0xc0 => Val::Null,
            0xc1 => return Err("0xc1 is no MessagePack type".into()),
            0xc2 => Val::Bool(false),
            0xc3 => Val::Bool(true),
            0xc4..=0xc6 => {
                let n = len(r, 0xc4, 1)?;
                Val::Bytes(bytes(r, n)?.to_vec())
            }
            0xc7..=0xc9 => {
                let n = len(r, 0xc7, 1)?;
                ext(r, n)?
            }
            0xca => Val::Float(r.bef32().need()?.into()),
            0xcb => Val::Float(r.bef64().need()?),
            0xcc..=0xcf => Val::Int(len(r, 0xcc, 1)?.into()),
            0xd0 => Val::Int((r.u8().need()? as i8).into()),
            0xd1 => Val::Int((r.be16().need()? as i16).into()),
            0xd2 => Val::Int((r.be32().need()? as i32).into()),
            0xd3 => Val::Int((r.be64().need()? as i64).into()),
            0xd4..=0xd8 => ext(r, 1 << (b - 0xd4))?,
            0xd9..=0xdb => {
                let n = len(r, 0xd9, 1)?;
                string(r, n)?
            }
            0xdc | 0xdd => {
                let n = len(r, 0xdc, 2)?;
                list(r, n, depth, budget)?
            }
            0xde | 0xdf => {
                let n = len(r, 0xde, 2)?;
                map(r, n, depth, budget)?
            }
            0xe0..=0xff => Val::Int((b as i8).into()),
        })
    }

    fn string(r: &mut Rd, n: u64) -> R<Val> {
        let b = bytes(r, n)?;
        Ok(std::str::from_utf8(b).map_or_else(|_| Val::Bytes(b.to_vec()), Val::str))
    }

    fn list(r: &mut Rd, n: u64, depth: usize, budget: &mut Budget) -> R<Val> {
        let mut items = Vec::new();
        for _ in 0..count(n, 1, r)? {
            items.push(value(r, depth + 1, budget)?);
        }
        Ok(Val::List(items))
    }

    fn map(r: &mut Rd, n: u64, depth: usize, budget: &mut Budget) -> R<Val> {
        let mut pairs = Vec::new();
        for _ in 0..count(n, 2, r)? {
            pairs.push((value(r, depth + 1, budget)?, value(r, depth + 1, budget)?));
        }
        Ok(Val::Map(pairs))
    }

    /// An extension: its type and its bytes; type −1 is a timestamp.
    fn ext(r: &mut Rd, n: u64) -> R<Val> {
        let kind = r.u8().need()? as i8;
        let data = bytes(r, n)?;
        let mut d = Rd::new(data);
        Ok(match (kind, data.len()) {
            (-1, 4) => date(d.be32().need()?.into(), 0),
            (-1, 8) => {
                let v = d.be64().need()?;
                date((v & 0x3_ffff_ffff) as i64, (v >> 34) as u32)
            }
            (-1, 12) => {
                let nanos = d.be32().need()?;
                date(d.be64().need()? as i64, nanos)
            }
            _ => Val::tag(format!("ext {kind}"), Val::Bytes(data.to_vec())),
        })
    }
}

/// CBOR (RFC 8949): every major type, indefinite lengths, the three
/// floats, the registered tags by name, sequences as a list.
mod cbor {
    use super::*;

    const BREAK: &str = "a break where a value belongs";

    pub fn view(input: &Input) -> R<View> {
        not_text(input.head, "CBOR")?;
        let mut budget = Budget::new();
        let mut r = Rd::new(input.head);
        let (v, n, cut) = sequence(&mut r, input.whole(), |r| value(r, 0, &mut budget)?.ok_or_else(|| BREAK.into()))
            .map_err(|e| format!("not CBOR: {e}"))?;
        Ok(shown(&v, n, cut, input))
    }

    /// A head's argument: `None` is the indefinite length.
    fn arg(r: &mut Rd, info: u8) -> R<Option<u64>> {
        Ok(Some(match info {
            0..=23 => info.into(),
            24 => r.u8().need()?.into(),
            25 => r.be16().need()?.into(),
            26 => r.be32().need()?.into(),
            27 => r.be64().need()?,
            31 => return Ok(None),
            _ => return Err(format!("a head with the reserved length {info}")),
        }))
    }

    /// One data item; `None` is a break.
    fn value(r: &mut Rd, depth: usize, budget: &mut Budget) -> R<Option<Val>> {
        deep(depth)?;
        budget.spend()?;
        let b = r.u8().need()?;
        let (major, info) = (b >> 5, b & 31);
        let n = arg(r, info)?;
        let sized = || n.ok_or_else(|| format!("type {major} has no indefinite length"));
        let item = |r: &mut Rd, budget: &mut Budget| value(r, depth + 1, budget)?.ok_or_else(|| BREAK.to_string());
        Ok(Some(match major {
            0 => Val::Int(sized()?.into()),
            1 => Val::Int(-1 - i128::from(sized()?)),
            2 | 3 => {
                let data = match n {
                    Some(n) => bytes(r, n)?.to_vec(),
                    // Chunks of the same type, to the break.
                    None => {
                        let mut out = Vec::new();
                        loop {
                            let c = r.u8().need()?;
                            if c == 0xff {
                                break;
                            }
                            let len = arg(r, c & 31)?.filter(|_| c >> 5 == major).ok_or("a chunk of another type")?;
                            out.extend_from_slice(bytes(r, len)?);
                        }
                        out
                    }
                };
                match (major, String::from_utf8(data)) {
                    (3, Ok(s)) => Val::Str(s),
                    (_, Ok(s)) => Val::Bytes(s.into_bytes()),
                    (_, Err(e)) => Val::Bytes(e.into_bytes()),
                }
            }
            4 => {
                let mut items = Vec::new();
                match n {
                    Some(n) => {
                        for _ in 0..count(n, 1, r)? {
                            items.push(item(r, budget)?);
                        }
                    }
                    None => {
                        while let Some(v) = value(r, depth + 1, budget)? {
                            items.push(v);
                        }
                    }
                }
                Val::List(items)
            }
            5 => {
                let mut pairs = Vec::new();
                match n {
                    Some(n) => {
                        for _ in 0..count(n, 2, r)? {
                            pairs.push((item(r, budget)?, item(r, budget)?));
                        }
                    }
                    None => {
                        while let Some(k) = value(r, depth + 1, budget)? {
                            pairs.push((k, item(r, budget)?));
                        }
                    }
                }
                Val::Map(pairs)
            }
            6 => {
                let inner = item(r, budget)?;
                tagged(sized()?, inner, depth, budget)
            }
            _ => match (info, n) {
                (20, _) => Val::Bool(false),
                (21, _) => Val::Bool(true),
                (22, _) => Val::Null,
                (23, _) => Val::Raw("undefined".into()),
                (25, Some(h)) => Val::Float(half(h as u16)),
                (26, Some(f)) => Val::Float(f32::from_bits(f as u32).into()),
                (27, Some(f)) => Val::Float(f64::from_bits(f)),
                (_, None) => return Ok(None),
                (_, Some(n)) => Val::Raw(format!("simple({n})")),
            },
        }))
    }

    /// A tagged value under its tag's registered name.
    fn tagged(tag: u64, inner: Val, depth: usize, budget: &mut Budget) -> Val {
        let named = |name: &str, v: Val| Val::tag(name, v);
        match (tag, inner) {
            (0, Val::Str(s)) => named("date", Val::Raw(s)),
            (1, Val::Int(n)) => date(i64::try_from(n).unwrap_or(i64::MAX), 0),
            (1, Val::Float(f)) => date_f(f),
            (2, Val::Bytes(b)) => big(false, &b),
            (3, Val::Bytes(b)) => {
                // −1 − n: the magnitude is n + 1.
                let mut mag = [&[0u8][..], &b].concat();
                for d in mag.iter_mut().rev() {
                    let (v, carry) = d.overflowing_add(1);
                    *d = v;
                    if !carry {
                        break;
                    }
                }
                big(true, &mag)
            }
            (4, Val::List(p)) if p.len() == 2 => {
                named("decimal", Val::Raw(format!("{}e{}", p[1].shown(), p[0].shown())))
            }
            (5, Val::List(p)) if p.len() == 2 => {
                named("bigfloat", Val::Raw(format!("{}×2^{}", p[1].shown(), p[0].shown())))
            }
            (21, v) => named("expected base64url", v),
            (22, v) => named("expected base64", v),
            (23, v) => named("expected base16", v),
            (24, Val::Bytes(b)) => {
                // CBOR inside a byte string: decoded when it is one item.
                let mut r = Rd::new(&b);
                match value(&mut r, depth + 1, budget) {
                    Ok(Some(v)) if r.eof() => named("embedded CBOR", v),
                    _ => named("embedded CBOR", Val::Bytes(b)),
                }
            }
            (32, v) => named("URI", v),
            (33, v) => named("base64url", v),
            (34, v) => named("base64", v),
            (35, v) => named("regex", v),
            (36, v) => named("MIME", v),
            (37, Val::Bytes(b)) if b.len() == 16 => named("UUID", Val::Raw(uuid(&b))),
            (55799, v) => named("self-described CBOR", v),
            (tag, v) => Val::tag(format!("tag {tag}"), v),
        }
    }
}

/// BSON: a document, or a dump's documents one after another.
mod bson {
    use super::*;

    pub fn view(input: &Input) -> R<View> {
        let b = input.head;
        let first = Rd::new(b).le32().map_or(0, u64::from);
        if first < 5 || first > input.size {
            return Err("not BSON: its first four bytes are no document's length".into());
        }
        let mut budget = Budget::new();
        let mut r = Rd::new(b);
        let (v, n, cut) = sequence(&mut r, input.whole(), |r| document(r, 0, &mut budget, false))
            .map_err(|e| format!("not BSON: {e}"))?;
        let mut view = shown(&v, n, cut, input);
        if n > 1 {
            view = view.summary(util::counted(n, "document", "documents"));
        }
        Ok(view)
    }

    /// A document (or, `array`, the list its numbered keys spell).
    fn document(r: &mut Rd, depth: usize, budget: &mut Budget, array: bool) -> R<Val> {
        deep(depth)?;
        let start = r.i;
        let len = r.le32().need()? as usize;
        let body = start.checked_add(len).and_then(|end| r.b.get(start..end)).filter(|_| len >= 5);
        let body = body.ok_or_else(|| format!("a document's length {len} at byte {start} does not fit"))?;
        if body.last() != Some(&0) {
            return Err(format!("the document at byte {start} does not end in 0x00"));
        }
        let mut d = Rd::at(&body[..len - 1], 4);
        let mut pairs = Vec::new();
        while !d.eof() {
            budget.spend()?;
            let kind = d.u8().need()?;
            let name = lossy(d.until(0).need()?);
            pairs.push((Val::Str(name), element(&mut d, kind, depth, budget)?));
        }
        r.i = start + len;
        Ok(if array { Val::List(pairs.into_iter().map(|p| p.1).collect()) } else { Val::Map(pairs) })
    }

    /// A string: its length (with its NUL), its bytes, its NUL.
    fn string(d: &mut Rd) -> R<String> {
        let n = d.le32().need()? as usize;
        let s = d.take(n).need()?;
        match s.split_last() {
            Some((0, text)) => Ok(lossy(text)),
            _ => Err("a string without its closing NUL".into()),
        }
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|c| format!("{c:02x}")).collect()
    }

    fn element(d: &mut Rd, kind: u8, depth: usize, budget: &mut Budget) -> R<Val> {
        Ok(match kind {
            0x01 => Val::Float(d.lef64().need()?),
            0x02 => Val::Str(string(d)?),
            0x03 => document(d, depth + 1, budget, false)?,
            0x04 => document(d, depth + 1, budget, true)?,
            0x05 => {
                let n = d.le32().need()? as usize;
                let sub = d.u8().need()?;
                let mut data = d.take(n).need()?;
                // The old binary subtype repeats its length inside.
                if sub == 2 && data.len() >= 4 {
                    data = &data[4..];
                }
                let name = match sub {
                    0 => "binary",
                    1 => "function",
                    2 => "binary (old)",
                    3 => "UUID (old)",
                    4 => "UUID",
                    5 => "MD5",
                    6 => "encrypted",
                    7 => "compressed column",
                    8 => "sensitive",
                    9 => "vector",
                    _ => "user binary",
                };
                match sub {
                    3 | 4 if data.len() == 16 => Val::tag(name, Val::Raw(uuid(data))),
                    5 => Val::tag(name, Val::Raw(hex(data))),
                    _ => Val::tag(name, Val::Bytes(data.to_vec())),
                }
            }
            0x06 => Val::Raw("undefined".into()),
            0x07 => {
                let id = d.take(12).need()?;
                let made = u32::from_be_bytes([id[0], id[1], id[2], id[3]]);
                Val::tag("ObjectId", Val::Raw(format!("{} · made {}", hex(id), view_doc::utc(made.into()))))
            }
            0x08 => Val::Bool(d.u8().need()? != 0),
            0x09 => {
                let ms = d.le64().need()? as i64;
                date(ms.div_euclid(1000), (ms.rem_euclid(1000) * 1_000_000) as u32)
            }
            0x0a => Val::Null,
            0x0b => {
                let pattern = lossy(d.until(0).need()?);
                let options = lossy(d.until(0).need()?);
                Val::tag("regex", Val::Raw(format!("/{pattern}/{options}")))
            }
            0x0c => {
                let ns = string(d)?;
                Val::tag("DBPointer", Val::Raw(format!("{ns} {}", hex(d.take(12).need()?))))
            }
            0x0d => Val::tag("JavaScript", Val::Str(string(d)?)),
            0x0e => Val::tag("symbol", Val::Str(string(d)?)),
            0x0f => {
                d.le32().need()?;
                let code = string(d)?;
                let scope = document(d, depth + 1, budget, false)?;
                Val::tag("JavaScript with scope", Val::map([("code", Val::Str(code)), ("scope", scope)]))
            }
            0x10 => Val::Int((d.le32().need()? as i32).into()),
            0x11 => {
                let v = d.le64().need()?;
                Val::tag("timestamp", Val::Raw(format!("{} · increment {}", view_doc::utc((v >> 32) as i64), v as u32)))
            }
            0x12 => Val::Int((d.le64().need()? as i64).into()),
            0x13 => {
                let b: [u8; 16] = d.take(16).need()?.try_into().map_err(|_| "a short decimal")?;
                Val::tag("decimal128", Val::Raw(decimal128(u128::from_le_bytes(b))))
            }
            0xff => Val::Raw("MinKey".into()),
            0x7f => Val::Raw("MaxKey".into()),
            _ => return Err(format!("element type {kind:#04x} is no BSON type")),
        })
    }

    /// An IEEE 754-2008 decimal128 (binary integer significand), exact.
    pub(super) fn decimal128(v: u128) -> String {
        let sign = if v >> 127 == 1 { "-" } else { "" };
        let (exp, coefficient) = if (v >> 125) & 3 == 3 {
            match (v >> 122) & 0x1f {
                0x1e => return format!("{sign}Infinity"),
                0x1f => return "NaN".into(),
                // The long form's significand is past 34 digits: it reads as zero.
                _ => (((v >> 111) & 0x3fff) as i32, 0),
            }
        } else {
            (((v >> 113) & 0x3fff) as i32, v & ((1 << 113) - 1))
        };
        let exp = exp - 6176;
        let digits = if coefficient > 9_999_999_999_999_999_999_999_999_999_999_999 {
            "0".into()
        } else {
            coefficient.to_string()
        };
        match exp {
            0 => format!("{sign}{digits}"),
            -40..=-1 => {
                let places = exp.unsigned_abs() as usize;
                let padded = format!("{digits:0>width$}", width = places + 1);
                let (whole, frac) = padded.split_at(padded.len() - places);
                format!("{sign}{whole}.{frac}")
            }
            _ => format!("{sign}{digits}E{exp:+}"),
        }
    }
}

/// UBJSON (draft 12) and BJData: values, strongly typed and counted
/// containers, a typed array of bytes as the bytes it is.
mod ubjson {
    use super::*;

    struct Dec {
        /// BJData: little-endian, with unsigned and half-float types.
        bjdata: bool,
        budget: Budget,
    }

    pub fn view(input: &Input) -> R<View> {
        let bjdata = input.name.ends_with(".bjd");
        let what = if bjdata { "BJData" } else { "UBJSON" };
        let mut dec = Dec { bjdata, budget: Budget::new() };
        let mut r = Rd::new(input.head);
        let mut items = Vec::new();
        let mut cut = false;
        loop {
            // A no-op between values is nothing.
            while r.peek() == Some(b'N') {
                r.i += 1;
            }
            if r.eof() {
                break;
            }
            let read = r.u8().need().and_then(|m| dec.value(&mut r, m, 0));
            match read {
                Ok(v) => items.push(v),
                Err(_) if !input.whole() && !items.is_empty() => {
                    cut = true;
                    break;
                }
                Err(e) => return Err(format!("not {what}: {e}")),
            }
        }
        let n = items.len();
        let v = match n {
            0 => return Err(format!("not {what}: it holds no value")),
            1 => items.pop().unwrap(),
            _ => Val::List(items),
        };
        let dialect = if bjdata { "BJData (little-endian), by its extension" } else { "UBJSON (big-endian)" };
        Ok(shown(&v, n, cut, input).meta("dialect", dialect))
    }

    /// The next marker that is no no-op.
    fn marker(r: &mut Rd) -> R<u8> {
        loop {
            match r.u8().need()? {
                b'N' => {}
                m => return Ok(m),
            }
        }
    }

    /// How many bytes a value of a fixed-size type takes (0: none, or
    /// not fixed).
    fn width(marker: u8) -> usize {
        match marker {
            b'i' | b'U' | b'C' | b'B' => 1,
            b'I' | b'u' | b'h' => 2,
            b'l' | b'd' | b'm' => 4,
            b'L' | b'D' | b'M' => 8,
            b'Z' | b'T' | b'F' | b'N' => 0,
            _ => 1,
        }
    }

    impl Dec {
        /// An integer of the type `m`, when `m` is one.
        fn int(&self, r: &mut Rd, m: u8) -> R<Option<i128>> {
            let mut raw = |n: usize| r.uint(n, !self.bjdata).need();
            Ok(Some(match m {
                b'i' => (raw(1)? as i8).into(),
                b'U' => raw(1)?.into(),
                b'I' => (raw(2)? as i16).into(),
                b'l' => (raw(4)? as i32).into(),
                b'L' => (raw(8)? as i64).into(),
                b'u' if self.bjdata => raw(2)?.into(),
                b'm' if self.bjdata => raw(4)?.into(),
                b'M' if self.bjdata => raw(8)?.into(),
                _ => return Ok(None),
            }))
        }

        /// A length: an integer value with its marker, never negative.
        fn length(&self, r: &mut Rd) -> R<u64> {
            let m = r.u8().need()?;
            let n = self.int(r, m)?.ok_or_else(|| format!("a length of type {:?}", m as char))?;
            u64::try_from(n).map_err(|_| "a negative length".into())
        }

        fn value(&mut self, r: &mut Rd, m: u8, depth: usize) -> R<Val> {
            deep(depth)?;
            self.budget.spend()?;
            if let Some(n) = self.int(r, m)? {
                return Ok(Val::Int(n));
            }
            let big = !self.bjdata;
            Ok(match m {
                b'Z' => Val::Null,
                b'T' => Val::Bool(true),
                b'F' => Val::Bool(false),
                b'd' => Val::Float(f32::from_bits(r.uint(4, big).need()? as u32).into()),
                b'D' => Val::Float(f64::from_bits(r.uint(8, big).need()?)),
                b'h' if self.bjdata => Val::Float(half(r.uint(2, big).need()? as u16)),
                b'B' if self.bjdata => Val::Int(r.u8().need()?.into()),
                b'C' => Val::Str((r.u8().need()? as char).to_string()),
                b'H' => {
                    let n = self.length(r)?;
                    Val::tag("high-precision", Val::Raw(lossy(bytes(r, n)?)))
                }
                b'S' => {
                    let n = self.length(r)?;
                    Val::Str(lossy(bytes(r, n)?))
                }
                b'[' => self.array(r, depth)?,
                b'{' => self.object(r, depth)?,
                _ => return Err(format!("byte {m:#04x} at {} is no type marker", r.i - 1)),
            })
        }

        /// A container's optional `$type` and `#count`; BJData's count
        /// may be the dimensions of an N-D array.
        fn header(&mut self, r: &mut Rd, depth: usize) -> R<(Option<u8>, Option<u64>, Option<String>)> {
            let mut kind = None;
            if r.peek() == Some(b'$') {
                r.i += 1;
                kind = Some(r.u8().need()?);
                if r.peek() != Some(b'#') {
                    return Err("a typed container without its count".into());
                }
            }
            if r.peek() != Some(b'#') {
                return Ok((kind, None, None));
            }
            r.i += 1;
            if self.bjdata && r.peek() == Some(b'[') {
                r.i += 1;
                let Val::List(dims) = self.array(r, depth + 1)? else {
                    return Err("dimensions that are no list".into());
                };
                let sizes: Vec<u64> = dims
                    .iter()
                    .map(|d| if let Val::Int(n) = d { u64::try_from(*n).ok() } else { None })
                    .collect::<Option<_>>()
                    .ok_or("a dimension that is no size")?;
                let total = sizes.iter().try_fold(1u64, |t, s| t.checked_mul(*s)).ok_or("dimensions past any file")?;
                let shape = sizes.iter().map(u64::to_string).collect::<Vec<_>>().join(" × ");
                return Ok((kind, Some(total), Some(shape)));
            }
            Ok((kind, Some(self.length(r)?), None))
        }

        fn array(&mut self, r: &mut Rd, depth: usize) -> R<Val> {
            let (kind, n, shape) = self.header(r, depth)?;
            let mut items = Vec::new();
            match (kind, n) {
                // Bytes, typed and counted, are the bytes they are.
                (Some(b'U' | b'B'), Some(n)) => return Ok(Val::Bytes(bytes(r, n)?.to_vec())),
                (Some(kind), Some(n)) => {
                    let n = if width(kind) > 0 { count(n, width(kind), r)? as u64 } else { n };
                    for _ in 0..n {
                        items.push(self.value(r, kind, depth + 1)?);
                    }
                }
                (None, Some(n)) => {
                    for _ in 0..count(n, 1, r)? {
                        let m = marker(r)?;
                        items.push(self.value(r, m, depth + 1)?);
                    }
                }
                (_, None) => loop {
                    match marker(r)? {
                        b']' => break,
                        m => items.push(self.value(r, m, depth + 1)?),
                    }
                },
            }
            Ok(match shape {
                Some(shape) => Val::tag(format!("array {shape}"), Val::List(items)),
                None => Val::List(items),
            })
        }

        fn object(&mut self, r: &mut Rd, depth: usize) -> R<Val> {
            let (kind, n, _) = self.header(r, depth)?;
            let mut pairs = Vec::new();
            let mut left = match n {
                Some(n) => Some(count(n, 1, r)?),
                None => None,
            };
            loop {
                match &mut left {
                    Some(0) => break,
                    Some(n) => *n -= 1,
                    None => {
                        while r.peek() == Some(b'N') {
                            r.i += 1;
                        }
                        if r.peek() == Some(b'}') {
                            r.i += 1;
                            break;
                        }
                    }
                }
                let len = self.length(r)?;
                let key = lossy(bytes(r, len)?);
                let m = match kind {
                    Some(kind) => kind,
                    None => marker(r)?,
                };
                pairs.push((Val::Str(key), self.value(r, m, depth + 1)?));
            }
            Ok(Val::Map(pairs))
        }
    }
}

/// A JSON value as the kit's value.
fn from_json(v: &serde_json::Value) -> Val {
    match v {
        serde_json::Value::Null => Val::Null,
        serde_json::Value::Bool(b) => Val::Bool(*b),
        serde_json::Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => Val::Int(i.into()),
            (_, Some(u)) => Val::Int(u.into()),
            _ => Val::Raw(n.to_string()),
        },
        serde_json::Value::String(s) => Val::str(s.as_str()),
        serde_json::Value::Array(items) => Val::List(items.iter().map(from_json).collect()),
        serde_json::Value::Object(map) => {
            Val::Map(map.iter().map(|(k, v)| (Val::str(k.as_str()), from_json(v))).collect())
        }
    }
}

/// Property lists: Apple's binary form (`bplist00`) and its XML form,
/// both into the same values. Dates count from 2001; an object that
/// points back into itself is shown as a reference, never followed.
mod plist {
    use super::*;

    /// Seconds from 1970 to 2001, where a property list's dates start.
    const EPOCH_2001: f64 = 978_307_200.0;

    pub fn view(input: &Input) -> R<View> {
        let v = if input.head.starts_with(b"bplist00") {
            binary(input)?
        } else if input.head.starts_with(b"bplist") {
            return Err("not a property list this reader knows: only version 00 of the binary form is read".into());
        } else {
            xml(input)?
        };
        let mut view =
            shown(&v, 1, false, input).meta("form", if input.head.starts_with(b"bplist") { "binary" } else { "XML" });
        if v.get("$archiver").is_some() {
            view = view.note(
                "a keyed archive (NSKeyedArchiver): `$top` names the roots, `$objects` holds them, and a UID points at one of them",
            );
        }
        Ok(view)
    }

    struct Bin<'a> {
        b: &'a [u8],
        /// Where the offset table starts, its entry size and its count.
        table: usize,
        offset_size: usize,
        ref_size: usize,
        objects: usize,
        budget: Budget,
    }

    fn binary(input: &Input) -> R<Val> {
        if !input.whole() {
            return Err("a binary property list is read from its end: this one is too big to read whole".into());
        }
        let b = input.head;
        let t = b.len().checked_sub(32).and_then(|at| b.get(at..)).ok_or("not a property list: it has no trailer")?;
        let (offset_size, ref_size) = (usize::from(t[6]), usize::from(t[7]));
        let mut r = Rd::at(t, 8);
        let (objects, top, table) = (r.be64().need()?, r.be64().need()?, r.be64().need()?);
        let fits = (1..=8).contains(&offset_size)
            && (1..=8).contains(&ref_size)
            && usize::try_from(objects).ok().and_then(|n| n.checked_mul(offset_size)).is_some_and(|need| {
                usize::try_from(table).ok().and_then(|t| t.checked_add(need)).is_some_and(|end| end <= b.len() - 32)
            });
        if !fits || top >= objects {
            return Err("not a property list: its trailer points outside the file".into());
        }
        let mut bin =
            Bin { b, table: table as usize, offset_size, ref_size, objects: objects as usize, budget: Budget::new() };
        bin.object(top as usize, &mut Vec::new())
    }

    impl Bin<'_> {
        /// The object numbered `n`; `path` holds the objects it is inside.
        fn object(&mut self, id: usize, path: &mut Vec<usize>) -> R<Val> {
            deep(path.len())?;
            self.budget.spend()?;
            if id >= self.objects {
                return Err(format!("object {id} is past the {} the list holds", self.objects));
            }
            if path.contains(&id) {
                return Ok(Val::Raw(format!("→ object {id} (it holds itself)")));
            }
            let at = Rd::at(self.b, self.table + id * self.offset_size).uint(self.offset_size, true).need()?;
            let mut r = Rd::at(self.b, usize::try_from(at).map_err(|_| "an offset past the file")?);
            let marker = r.u8().need()?;
            let (kind, low) = (marker >> 4, marker & 15);
            // A count of 15 is followed by the real one, an integer object.
            let count = |r: &mut Rd| -> R<usize> {
                if low != 15 {
                    return Ok(low.into());
                }
                let m = r.u8().need()?;
                if m >> 4 != 1 {
                    return Err("a count that is no integer".into());
                }
                usize::try_from(r.uint(1 << (m & 3), true).need()?).map_err(|_| "a count too big".to_string())
            };
            Ok(match kind {
                0 => match low {
                    0 => Val::Null,
                    8 => Val::Bool(false),
                    9 => Val::Bool(true),
                    _ => Val::Raw(format!("fill byte {marker:#04x}")),
                },
                1 => signed_wide(r.take(1usize << low.min(4)).need()?, low),
                2 if low == 2 => Val::Float(r.bef32().need()?.into()),
                2 => Val::Float(r.bef64().need()?),
                3 => date_f(r.bef64().need()? + EPOCH_2001),
                4 => {
                    let n = count(&mut r)?;
                    Val::Bytes(bytes(&mut r, n as u64)?.to_vec())
                }
                5 => {
                    let n = count(&mut r)?;
                    Val::Str(lossy(bytes(&mut r, n as u64)?))
                }
                6 => {
                    let n = count(&mut r)?;
                    Val::Str(dkit::utf16(bytes(&mut r, (n as u64).saturating_mul(2))?, true))
                }
                8 => Val::tag("UID", Val::Int(r.uint(usize::from(low) + 1, true).need()?.into())),
                10 | 12 | 13 => {
                    let n = count(&mut r)?;
                    let slots = if kind == 13 { n.checked_mul(2).ok_or("a count too big")? } else { n };
                    let refs: Vec<usize> = bytes(&mut r, (slots as u64).saturating_mul(self.ref_size as u64))?
                        .chunks_exact(self.ref_size)
                        .map(|c| c.iter().fold(0usize, |v, b| v.wrapping_shl(8) | usize::from(*b)))
                        .collect();
                    path.push(id);
                    let made = self.container(kind, n, &refs, path);
                    path.pop();
                    made?
                }
                _ => return Err(format!("an object of unknown kind {marker:#04x}")),
            })
        }

        fn container(&mut self, kind: u8, n: usize, refs: &[usize], path: &mut Vec<usize>) -> R<Val> {
            if kind == 13 {
                let mut pairs = Vec::new();
                for i in 0..n {
                    let key = self.object(refs[i], path)?;
                    pairs.push((key, self.object(refs[n + i], path)?));
                }
                return Ok(Val::Map(pairs));
            }
            let items = refs.iter().map(|r| self.object(*r, path)).collect::<R<Vec<Val>>>()?;
            Ok(if kind == 12 { Val::tag("set", Val::List(items)) } else { Val::List(items) })
        }
    }

    /// An integer of 1–16 bytes: up to 4 bytes unsigned, 8 and 16 signed.
    fn signed_wide(be: &[u8], low: u8) -> Val {
        if low >= 3 { signed(be) } else { Val::Int(be.iter().fold(0i128, |v, b| v << 8 | i128::from(*b))) }
    }

    fn xml(input: &Input) -> R<Val> {
        let (text, _) = util::decode(input.head);
        let doc = dkit::xml::parse(&text).map_err(|e| format!("not a property list: {e}"))?;
        if doc.root.local() != "plist" {
            return Err(format!(
                "not a property list: its root is <{}> (an old-style text list is not read)",
                doc.root.name
            ));
        }
        let first = doc.root.els().next().ok_or("an empty property list")?;
        let mut budget = Budget::new();
        element(first, 0, &mut budget)
    }

    fn element(e: &dkit::xml::El, depth: usize, budget: &mut Budget) -> R<Val> {
        deep(depth)?;
        budget.spend()?;
        let text = e.text();
        Ok(match e.local() {
            "dict" => {
                let mut pairs = Vec::new();
                let mut key = None;
                for kid in e.els() {
                    match (kid.local(), key.take()) {
                        ("key", _) => key = Some(kid.text()),
                        (_, Some(k)) => pairs.push((Val::Str(k), element(kid, depth + 1, budget)?)),
                        (_, None) => return Err("a dict value without its key".into()),
                    }
                }
                Val::Map(pairs)
            }
            "array" => Val::List(e.els().map(|k| element(k, depth + 1, budget)).collect::<R<_>>()?),
            "string" => Val::Str(text),
            "integer" => text.parse().map(Val::Int).unwrap_or(Val::Raw(text)),
            "real" => text.parse().map(Val::Float).unwrap_or(Val::Raw(text)),
            "true" => Val::Bool(true),
            "false" => Val::Bool(false),
            "date" => Val::tag("date", Val::Raw(text)),
            "data" => {
                let packed: String = text.split_whitespace().collect();
                util::unbase64(&packed).map(Val::Bytes).unwrap_or(Val::Raw(text))
            }
            other => return Err(format!("<{other}> is no property list value")),
        })
    }
}

/// Bencode, whatever it carries: integers as written, byte strings as
/// text when they are text, lists, dictionaries.
mod bencode {
    use super::*;

    pub fn view(input: &Input) -> R<View> {
        let mut budget = Budget::new();
        let mut r = Rd::new(input.head);
        let v = value(&mut r, 0, &mut budget).map_err(|e| format!("not Bencode: {e}"))?;
        // A line end after the value is an editor's, not the format's.
        if input.whole() && !r.b[r.i.min(r.b.len())..].iter().all(u8::is_ascii_whitespace) {
            return Err(format!("not Bencode: bytes follow its value at {}", r.i));
        }
        Ok(shown(&v, 1, false, input))
    }

    fn value(r: &mut Rd, depth: usize, budget: &mut Budget) -> R<Val> {
        deep(depth)?;
        budget.spend()?;
        match r.peek().need()? {
            b'i' => {
                r.i += 1;
                let digits = lossy(r.until(b'e').need()?);
                let whole = digits.strip_prefix('-').unwrap_or(&digits);
                if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(format!("`i{digits}e` is no integer"));
                }
                Ok(digits.parse().map(Val::Int).unwrap_or(Val::Raw(digits)))
            }
            b'l' => {
                r.i += 1;
                let mut items = Vec::new();
                while r.peek().need()? != b'e' {
                    items.push(value(r, depth + 1, budget)?);
                }
                r.i += 1;
                Ok(Val::List(items))
            }
            b'd' => {
                r.i += 1;
                let mut pairs = Vec::new();
                while r.peek().need()? != b'e' {
                    let key = value(r, depth + 1, budget)?;
                    pairs.push((key, value(r, depth + 1, budget)?));
                }
                r.i += 1;
                Ok(Val::Map(pairs))
            }
            b'0'..=b'9' => {
                let digits = lossy(r.until(b':').need()?);
                let n: u64 = digits.parse().map_err(|_| format!("`{digits}` is no length"))?;
                Ok(textual(bytes(r, n)?))
            }
            other => Err(format!("byte {other:#04x} at {} starts no value", r.i)),
        }
    }
}

/// A Protocol Buffers message without its schema: each field by its
/// number, its type the best guess the wire allows. A set of file
/// descriptors — a schema itself — is read by name.
mod pbwire {
    use super::*;
    use dkit::pb::{self, Wire};

    pub fn view(input: &Input) -> R<View> {
        not_text(input.head, "a Protocol Buffers message")?;
        let b = input.head;
        let fields = pb::fields(b).filter(|f| !f.is_empty()).ok_or_else(|| match input.cut_note() {
            Some(cut) => format!("{cut}: a message cut short cannot be decoded"),
            None => "not a Protocol Buffers message: its bytes are no well-formed fields".to_string(),
        })?;
        if let Some(schema) = descriptors(&fields) {
            let files = fields.len();
            return Ok(View::of(&schema)
                .summary(format!("a schema · {}", util::counted(files, "file", "files")))
                .meta("kind", "FileDescriptorSet (the compiled form of .proto files)"));
        }
        let mut budget = Budget::new();
        let v = message(&fields, 0, &mut budget)?;
        Ok(View::of(&v)
            .summary(util::counted(fields.len(), "field", "fields"))
            .meta("fields", fields.len().to_string())
            .note("decoded without its schema: field numbers stand for names, and each type is the wire's best guess"))
    }

    /// A message's fields as a map of `field N`, a repeated one as a list.
    fn message(fields: &[(u32, Wire)], depth: usize, budget: &mut Budget) -> R<Val> {
        let mut grouped: Vec<(u32, Vec<Val>)> = Vec::new();
        for (n, wire) in fields {
            budget.spend()?;
            let v = match wire {
                Wire::Varint(v) => Val::Int((*v).into()),
                Wire::Fixed64(v) => fixed(*v, f64::from_bits(*v), "fixed64"),
                Wire::Fixed32(v) => fixed((*v).into(), f32::from_bits(*v).into(), "fixed32"),
                Wire::Len(b) => match std::str::from_utf8(b) {
                    Ok(s) if printable(s) => Val::str(s),
                    _ => match pb::fields(b).filter(|f| !f.is_empty() && depth < DEPTH) {
                        Some(inner) => Val::tag("message", message(&inner, depth + 1, budget)?),
                        None => Val::Bytes(b.to_vec()),
                    },
                },
            };
            match grouped.iter_mut().find(|(g, _)| g == n) {
                Some((_, vs)) => vs.push(v),
                None => grouped.push((*n, vec![v])),
            }
        }
        Ok(Val::Map(
            grouped
                .into_iter()
                .map(|(n, mut vs)| {
                    (Val::Str(format!("field {n}")), if vs.len() == 1 { vs.pop().unwrap() } else { Val::List(vs) })
                })
                .collect(),
        ))
    }

    /// A fixed-width number: its integer, and its float reading when
    /// that is a number a person would write.
    fn fixed(int: u64, float: f64, what: &str) -> Val {
        let nice = float.is_finite() && (float == 0.0 || (1e-6..1e15).contains(&float.abs()));
        Val::Raw(if nice && int != 0 {
            format!("{int} ({what}; as a float {float})")
        } else {
            format!("{int} ({what})")
        })
    }

    /// The schema of a `FileDescriptorSet`: every field is a file whose
    /// name ends `.proto`.
    fn descriptors(fields: &[(u32, Wire)]) -> Option<Val> {
        const TYPES: [&str; 19] = [
            "?", "double", "float", "int64", "uint64", "int32", "fixed64", "fixed32", "bool", "string", "group",
            "message", "bytes", "uint32", "enum", "sfixed32", "sfixed64", "sint32", "sint64",
        ];
        fn messages(file: &[(u32, Wire)], field: u32, depth: usize) -> Vec<(Val, Val)> {
            let mut out = Vec::new();
            for m in pb::all(file, field).filter_map(pb::fields).take(10_000) {
                let mut rows: Vec<(Val, Val)> = pb::all(&m, 2)
                    .filter_map(pb::fields)
                    .map(|f| {
                        let ty =
                            pb::string(&f, 6).map(|t| t.trim_start_matches('.').to_string()).unwrap_or_else(|| {
                                TYPES.get(pb::varint(&f, 5).unwrap_or(0) as usize).copied().unwrap_or("?").to_string()
                            });
                        let repeated = if pb::varint(&f, 4) == Some(3) { "repeated " } else { "" };
                        (
                            Val::Str(pb::string(&f, 1).unwrap_or_default()),
                            Val::Raw(format!("{repeated}{ty} = {}", pb::varint(&f, 3).unwrap_or(0))),
                        )
                    })
                    .collect();
                if depth < 16 {
                    rows.extend(messages(&m, 3, depth + 1));
                }
                rows.extend(enums(&m, 4));
                out.push((Val::Str(format!("message {}", pb::string(&m, 1).unwrap_or_default())), Val::Map(rows)));
            }
            out
        }
        fn enums(of: &[(u32, Wire)], field: u32) -> Vec<(Val, Val)> {
            pb::all(of, field)
                .filter_map(pb::fields)
                .map(|e| {
                    let values = pb::all(&e, 2)
                        .filter_map(pb::fields)
                        .map(|v| {
                            (
                                Val::Str(pb::string(&v, 1).unwrap_or_default()),
                                Val::Int(pb::varint(&v, 2).unwrap_or(0).into()),
                            )
                        })
                        .collect();
                    (Val::Str(format!("enum {}", pb::string(&e, 1).unwrap_or_default())), Val::Map(values))
                })
                .collect()
        }
        let mut files = Vec::new();
        for (n, wire) in fields {
            let Wire::Len(b) = wire else { return None };
            let file = pb::fields(b).filter(|_| *n == 1)?;
            let name = pb::string(&file, 1).filter(|n| n.ends_with(".proto"))?;
            let mut rows = Vec::new();
            if let Some(package) = pb::string(&file, 2) {
                rows.push((Val::str("package"), Val::Str(package)));
            }
            if let Some(syntax) = pb::string(&file, 12) {
                rows.push((Val::str("syntax"), Val::Str(syntax)));
            }
            for dep in pb::all(&file, 3) {
                rows.push((Val::str("import"), Val::Str(lossy(dep))));
            }
            rows.extend(messages(&file, 4, 0));
            rows.extend(enums(&file, 5));
            for s in pb::all(&file, 6).filter_map(pb::fields) {
                let rpcs = pb::all(&s, 2)
                    .filter_map(pb::fields)
                    .map(|m| {
                        let side = |n| pb::string(&m, n).unwrap_or_default().trim_start_matches('.').to_string();
                        (
                            Val::Str(pb::string(&m, 1).unwrap_or_default()),
                            Val::Raw(format!("{} → {}", side(2), side(3))),
                        )
                    })
                    .collect();
                rows.push((Val::Str(format!("service {}", pb::string(&s, 1).unwrap_or_default())), Val::Map(rpcs)));
            }
            files.push((Val::Str(name), Val::Map(rows)));
        }
        Some(Val::Map(files))
    }
}

/// Mozilla's LZ4 JSON (a Firefox session, its search engines, its
/// bookmark backups): one LZ4 block behind a header, then JSON.
mod mozlz4 {
    use super::*;

    /// The largest text one file may unpack to.
    const CAP: usize = 256 * 1024 * 1024;

    pub fn view(input: &Input) -> R<View> {
        let b = input.head.strip_prefix(b"mozLz40\0").ok_or("not Mozilla LZ4 JSON: its header is missing")?;
        if !input.whole() {
            return Err("its one compressed block is read whole: this file is too big".into());
        }
        let size = Rd::new(b).le32().need()? as usize;
        if size > CAP {
            return Err(format!("it says it unpacks to {}: more than is read", util::size(size as u64)));
        }
        let text = unpack(&b[4..], size)?;
        let json: serde_json::Value =
            serde_json::from_slice(&text).map_err(|e| format!("its unpacked text is no JSON: {e}"))?;
        let v = from_json(&json);
        Ok(shown(&v, 1, false, input)
            .meta("packed", util::size(input.size))
            .meta("unpacked", util::size(text.len() as u64)))
    }

    /// One LZ4 block into at most `size` bytes: every match offset is
    /// checked against what is already written.
    fn unpack(src: &[u8], size: usize) -> R<Vec<u8>> {
        let mut out: Vec<u8> = Vec::new();
        let mut r = Rd::new(src);
        let bad = || "its LZ4 block is damaged".to_string();
        let length = |r: &mut Rd, nibble: u8| -> R<usize> {
            let mut n = usize::from(nibble);
            if nibble == 15 {
                loop {
                    let b = r.u8().ok_or_else(bad)?;
                    n = n.checked_add(b.into()).ok_or_else(bad)?;
                    if b != 255 {
                        break;
                    }
                }
            }
            Ok(n)
        };
        while !r.eof() {
            let token = r.u8().ok_or_else(bad)?;
            let literals = length(&mut r, token >> 4)?;
            out.extend_from_slice(r.take(literals).ok_or_else(bad)?);
            if out.len() > size {
                return Err("it unpacks to more than it says".into());
            }
            if r.eof() {
                break;
            }
            let offset = usize::from(r.le16().ok_or_else(bad)?);
            let n = length(&mut r, token & 15)?.checked_add(4).ok_or_else(bad)?;
            if offset == 0 || offset > out.len() || out.len().saturating_add(n) > size {
                return Err(bad());
            }
            let from = out.len() - offset;
            for i in 0..n {
                out.push(out[from + i]);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_name;

    fn see(id: &str, name: &str, bytes: &[u8]) -> View {
        view(id, &Input::of(name, bytes)).unwrap().unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    fn refuse(id: &str, bytes: &[u8]) -> String {
        view(id, &Input::of("x", bytes)).unwrap().unwrap_err()
    }

    fn flat(v: &View) -> Vec<(usize, String, String)> {
        let crate::schema::Body::Tree { nodes } = &v.body else { panic!("{:?}", v.body) };
        nodes.iter().map(|n| (n.depth, n.label.clone(), n.value.clone())).collect()
    }

    fn has(v: &View, depth: usize, label: &str, value: &str) -> bool {
        flat(v).iter().any(|(d, l, x)| *d == depth && l == label && x == value)
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn messagepack_decodes_its_values() {
        let b = hex("82a16101a16293c3c0a178");
        assert_eq!(detect_name(&b, "a.msgpack").format.id, "msgpack");
        let v = see("msgpack", "a.msgpack", &b);
        assert!(has(&v, 0, "a", "1") && has(&v, 1, "[0]", "true") && has(&v, 1, "[1]", "null"), "{:?}", flat(&v));
        assert!(has(&v, 1, "[2]", "x"));
        // A map that claims more pairs than bytes, a wall of arrays, words.
        assert!(refuse("msgpack", &hex("dfffffffff01")).contains("not MessagePack"));
        assert!(refuse("msgpack", &[0x91; 100_000]).contains("deeper"));
        assert!(refuse("msgpack", b"hello\n").contains("plain text"));
    }

    #[test]
    fn cbor_decodes_its_values_and_names_its_tags() {
        let b = hex("d9d9f7a2616101616283f5f6c11a65937d05");
        assert_eq!(detect_name(&b, "unknown").format.id, "cbor");
        let v = see("cbor", "a.cbor", &b);
        let f = flat(&v);
        assert!(f.iter().any(|(_, l, x)| l == "a" && x == "1"), "{f:?}");
        assert!(f.iter().any(|(_, l, x)| l == "[0]" && x == "true"), "{f:?}");
        assert!(f.iter().any(|(_, _, x)| x.contains("2024-01-02")), "{f:?}");
        // An indefinite array never closed, and a wall of nesting.
        assert!(view("cbor", &Input::of("x", &hex("9f0102"))).unwrap().is_err());
        assert!(refuse("cbor", &[0x81; 100_000]).contains("deeper"));
    }

    #[test]
    fn bson_decodes_its_documents() {
        let b = hex("16000000106100010000000273000300000068690000");
        assert_eq!(detect_name(&b, "dump.bson").format.id, "bson");
        let v = see("bson", "dump.bson", &b);
        assert!(has(&v, 0, "a", "1") && has(&v, 0, "s", "hi"), "{:?}", flat(&v));
        assert!(view("bson", &Input::of("x", &hex("ff000000100000"))).unwrap().is_err());
        assert!(view("bson", &Input::of("x", b"hello\n")).unwrap().is_err());
    }

    #[test]
    fn ubjson_decodes_its_values() {
        let b = b"{i\x01ai\x01i\x01l[T]}";
        assert_eq!(detect_name(b, "a.ubj").format.id, "ubjson");
        let v = see("ubjson", "a.ubj", b);
        assert!(has(&v, 0, "a", "1") && has(&v, 1, "[0]", "true"), "{:?}", flat(&v));
        assert!(view("ubjson", &Input::of("x", &b"[".repeat(100_000))).unwrap().is_err());
        assert!(view("ubjson", &Input::of("x", b"hello\n")).unwrap().is_err());
    }

    /// The binary bytes are Python's `plistlib` output for the same
    /// dictionary the XML holds.
    #[test]
    fn a_property_list_reads_the_same_in_both_forms() {
        let bin =
            hex("62706c6973743030d90102030405060708090a0b0c0d0e0f101114546e616d65516e536269675166526f6b547768656e5464\
             617461546c69737453756e6954766965771007130000010000000000233ff8000000000000093341c5a1da5280000042dead\
             a2121310015374776f64017e006c00750165081b202226282b30353a3e43454e5758616467696d0000000000000101000000\
             000000001500000000000000000000000000000076");
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
                   \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>name</key>\
                   <string>view</string><key>n</key><integer>7</integer><key>big</key><integer>1099511627776</integer>\
                   <key>f</key><real>1.5</real><key>ok</key><true/><key>when</key><date>2024-01-02T03:04:05Z</date>\
                   <key>data</key><data>\n3q0=\n</data><key>list</key><array><integer>1</integer><string>two</string>\
                   </array><key>uni</key><string>\u{17e}lu\u{165}</string></dict></plist>";
        assert_eq!(detect_name(&bin, "unknown").format.id, "plist");
        assert_eq!(detect_name(xml.as_bytes(), "Info.plist").format.id, "plist");
        assert_eq!(detect_name(xml.as_bytes(), "a.xml").format.id, "plist");
        assert_eq!(detect_name(&xml.as_bytes()[xml.find("<plist").unwrap()..], "a.txt").format.id, "plist");
        for (form, bytes) in [("binary", &bin[..]), ("XML", xml.as_bytes())] {
            let v = see("plist", "a.plist", bytes);
            assert!(has(&v, 0, "name", "view") && has(&v, 0, "n", "7"), "{form}: {:?}", flat(&v));
            assert!(has(&v, 0, "big", "1099511627776") && has(&v, 0, "f", "1.5") && has(&v, 0, "ok", "true"), "{form}");
            assert!(has(&v, 0, "data", "2 B · de ad") && has(&v, 1, "[1]", "two"), "{form}: {:?}", flat(&v));
            assert!(has(&v, 0, "uni", "\u{17e}lu\u{165}"), "{form}");
            assert!(flat(&v).iter().any(|(_, l, x)| l == "when" && x.contains("2024-01-02")), "{form}: {:?}", flat(&v));
        }
        // Cut anywhere, and an object that holds itself: an answer, never a panic.
        for n in 0..bin.len() {
            _ = view("plist", &Input::of("x", &bin[..n])).unwrap();
        }
        let mut looped = bin.clone();
        let at = bin.len() - 32 - 21 + 20;
        looped[at] = 8; // the last object's offset → the top dictionary
        _ = view("plist", &Input::of("x", &looped)).unwrap();
        assert!(refuse("plist", b"hello\n").contains("not a property list"));
        assert!(refuse("plist", b"<a/>").contains("root"));
    }

    #[test]
    fn bencode_reads_any_dictionary() {
        let b = b"d3:fooi-7e4:listl1:a1:be3:raw2:\xff\xfee";
        assert_eq!(detect_name(b, "a.bencode").format.id, "bencode");
        let v = see("bencode", "a.bencode", b);
        assert!(
            has(&v, 0, "foo", "-7") && has(&v, 1, "[1]", "b") && has(&v, 0, "raw", "2 B · ff fe"),
            "{:?}",
            flat(&v)
        );
        assert!(refuse("bencode", b"hello\n").contains("not Bencode"));
        assert!(refuse("bencode", b"i1ei2e").contains("follow"));
        assert!(refuse("bencode", b"5:ab").contains("not Bencode"));
        assert!(refuse("bencode", &b"l".repeat(100_000)).contains("deeper"));
    }

    #[test]
    fn a_protobuf_message_reads_by_field_number_and_a_schema_by_name() {
        // field 1 = 150, field 2 = "hi", field 3 = { field 1 = 1 } twice.
        let b = hex("089601120268691a0208011a020802");
        assert_eq!(detect_name(&b, "msg.binpb").format.id, "pbwire");
        let v = see("pbwire", "msg.binpb", &b);
        assert!(has(&v, 0, "field 1", "150") && has(&v, 0, "field 2", "hi"), "{:?}", flat(&v));
        assert!(has(&v, 1, "[1]", "message") && has(&v, 2, "field 1", "2"), "{:?}", flat(&v));
        assert!(refuse("pbwire", b"hello\n").contains("plain text"));
        assert!(refuse("pbwire", &[0xff; 40]).contains("not a Protocol Buffers message"));
        // A FileDescriptorSet: a.proto, package p, message M { int32 id = 1; }.
        let len = |tag: u8, body: &[u8]| [&[tag, body.len() as u8][..], body].concat();
        let field = [len(0x0a, b"id"), vec![0x18, 1, 0x28, 5]].concat();
        let msg = [len(0x0a, b"M"), len(0x12, &field)].concat();
        let file = [len(0x0a, b"a.proto"), len(0x12, b"p"), len(0x22, &msg)].concat();
        let v = see("pbwire", "set.pb", &len(0x0a, &file));
        assert!(has(&v, 0, "a.proto", "") && has(&v, 1, "package", "p"), "{:?}", flat(&v));
        assert!(has(&v, 1, "message M", "") && has(&v, 2, "id", "int32 = 1"), "{:?}", flat(&v));
        assert!(v.summary.contains("schema"));
    }

    #[test]
    fn mozilla_lz4_json_unpacks_to_its_tree() {
        // `{"a":[1,1,1,1,1,1,1,1]}`: literals, then a match of 12 over 2 back.
        let text = br#"{"a":[1,1,1,1,1,1,1,1]}"#;
        let mut b = b"mozLz40\0".to_vec();
        b.extend((text.len() as u32).to_le_bytes());
        b.push(0x88);
        b.extend(&text[..8]);
        b.extend([2, 0]);
        b.push(0x30);
        b.extend(b"1]}");
        assert_eq!(detect_name(&b, "unknown").format.id, "mozlz4");
        let v = see("mozlz4", "s.jsonlz4", &b);
        assert!(has(&v, 0, "a", "") && has(&v, 1, "[7]", "1"), "{:?}", flat(&v));
        // A match before the start, a size past the cap, a lying size.
        let mut bad = b.clone();
        bad[21] = 200;
        assert!(refuse("mozlz4", &bad).contains("damaged"));
        bad = b.clone();
        bad[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(refuse("mozlz4", &bad).contains("more than is read"));
        bad = b.clone();
        bad[8] = 3;
        assert!(view("mozlz4", &Input::of("x", &bad)).unwrap().is_err());
    }

    #[test]
    fn nothing_here_panics_on_noise() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for round in 0..400 {
            let len = (round * 7) % 300;
            let noise: Vec<u8> = (0..len)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed >> 24) as u8
                })
                .collect();
            for id in IDS {
                for lead in [&b""[..], b"bplist00", b"mozLz40\0", b"\xd9\xd9\xf7", b"d", b"{", b"\x16\0\0\0"] {
                    _ = view(id, &Input::of("x", &[lead, &noise].concat())).unwrap();
                }
            }
            _ = magic(&noise);
        }
    }
}
