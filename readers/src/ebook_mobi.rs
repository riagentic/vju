//! Mobipocket and Kindle books (Palm databases): the record list, the
//! PalmDOC, MOBI and EXTH headers, the text records unpacked, and the
//! book's own HTML as one page with its pictures and its links.

use crate::office_kit::{Pics, Resolve, Rich, clean_html, cp1252, esc, html_text};
use crate::schema::{Body, Doc, TEXT_CAP};
use crate::sig::Hit;
use crate::util;

/// The most unpacked text one book is read for (its HTML is larger than
/// the text it shows).
const RAW_CAP: usize = 2 * TEXT_CAP;

/// Read a Mobipocket/Kindle book or a PalmDOC text from the file's `bytes`.
pub fn read(doc: Doc, _id: &str, bytes: &[u8]) -> Result<Doc, String> {
    let pdb = Pdb::open(bytes)?;
    match bytes.get(60..68) {
        Some(b"BOOKMOBI") => mobi(doc, &pdb),
        Some(b"TEXtREAd") => palmdoc(doc, &pdb),
        _ => Err("not a Mobipocket book: its Palm database type is neither BOOKMOBI nor TEXtREAd".into()),
    }
}

/// By signature, when no core signature matched (the core names these).
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// A closer look at what the core named `id` (nothing to add).
pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// A ZIP the core could not name (never one of these).
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead (never one of these).
pub fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// A Palm database: its name and where each record starts.
struct Pdb<'a> {
    bytes: &'a [u8],
    name: String,
    offsets: Vec<usize>,
}

impl<'a> Pdb<'a> {
    /// The 78-byte header and the record list after it (8 bytes a record).
    fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let cut = "the Palm database is cut: its record list runs past the file";
        let count = usize::from(be16(bytes, 76).ok_or(cut)?);
        let offsets = (0..count)
            .map(|i| be32(bytes, 78 + 8 * i).map(|o| o as usize).ok_or(cut))
            .collect::<Result<Vec<_>, _>>()?;
        let name = bytes.get(..32).unwrap_or_default();
        let name = cp1252(&name[..name.iter().position(|b| *b == 0).unwrap_or(name.len())]);
        Ok(Self { bytes, name, offsets })
    }

    /// Record `i`: from its offset to the next record's (the file's end
    /// for the last). `None` when the list places it outside the file.
    fn record(&self, i: usize) -> Option<&'a [u8]> {
        let start = *self.offsets.get(i)?;
        let end = self.offsets.get(i + 1).copied().unwrap_or(self.bytes.len());
        self.bytes.get(start..end)
    }
}

/// PalmDOC's LZ77, one record: literals, runs of 1–8 raw bytes, pairs
/// that copy 3–10 bytes from up to 2047 back, and a space joined to a
/// letter. A pair that points before the record's start is skipped.
fn unpalm(data: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(4096);
    let mut i = 0usize;
    while let Some(&b) = data.get(i) {
        i += 1;
        match b {
            1..=8 => {
                let raw = data.get(i..(i + usize::from(b)).min(data.len())).unwrap_or_default();
                out.extend_from_slice(raw);
                i += usize::from(b);
            }
            0 | 9..=0x7f => out.push(b),
            0x80..=0xbf => {
                let Some(&next) = data.get(i) else { break };
                i += 1;
                let pair = usize::from(b) << 8 | usize::from(next);
                let (back, len) = ((pair >> 3) & 0x7ff, (pair & 7) + 3);
                if back == 0 || back > out.len() {
                    continue;
                }
                for _ in 0..len {
                    out.push(out[out.len() - back]);
                }
            }
            _ => out.extend_from_slice(&[b' ', b ^ 0x80]),
        }
    }
    out
}

/// A text record without its trailing entries. Each set bit of `flags`
/// above the first is one entry whose size is written backwards at its
/// end (7 bits a byte, the first byte marked); the first bit is the
/// bytes of a character split across records, counted in the last
/// byte's low two bits.
fn trimmed(record: &[u8], flags: u32) -> &[u8] {
    let mut end = record.len();
    let mut bits = flags >> 1;
    while bits != 0 {
        if bits & 1 == 1 {
            let (mut size, mut shift, mut at) = (0usize, 0u32, end);
            while at > 0 {
                let v = record[at - 1];
                size |= usize::from(v & 0x7f) << shift;
                shift += 7;
                at -= 1;
                if v & 0x80 != 0 || shift >= 28 {
                    break;
                }
            }
            end = end.saturating_sub(size);
        }
        bits >>= 1;
    }
    if flags & 1 == 1 && end > 0 {
        end = end.saturating_sub(usize::from(record[end - 1] & 3) + 1);
    }
    &record[..end]
}

/// Record 0 of a book: the PalmDOC header, the MOBI header after it, the
/// EXTH records after that.
#[derive(Default)]
struct Head<'a> {
    compression: u16,
    text_length: usize,
    text_records: usize,
    encryption: u16,
    /// The MOBI header's file version (8 is Kindle Format 8); 0 without one.
    version: u32,
    /// 65001 is UTF-8; else Windows-1252.
    encoding: u32,
    name: String,
    first_image: usize,
    extra_flags: u32,
    /// KF8: the record that lists the text's flows.
    fdst: Option<usize>,
    exth: Vec<(u32, &'a [u8])>,
}

impl<'a> Head<'a> {
    fn parse(r: &'a [u8]) -> Result<Self, String> {
        let cut = "the book's first record is cut: no PalmDOC header";
        let mut h = Head {
            compression: be16(r, 0).ok_or(cut)?,
            text_length: be32(r, 4).ok_or(cut)? as usize,
            text_records: usize::from(be16(r, 8).ok_or(cut)?),
            encryption: be16(r, 12).ok_or(cut)?,
            first_image: usize::MAX,
            ..Head::default()
        };
        if r.get(16..20) != Some(b"MOBI") {
            return Ok(h);
        }
        let len = be32(r, 20).unwrap_or(0) as usize;
        // A field is the header's only when the header is long enough.
        let field = |at: usize| be32(r, at).filter(|_| at + 4 <= len.saturating_add(16));
        h.encoding = field(28).unwrap_or(0);
        h.version = field(36).unwrap_or(0);
        h.first_image = field(108).map_or(usize::MAX, |v| v as usize);
        if let (Some(at), Some(n)) = (field(84), field(88)) {
            let raw = r.get(at as usize..(at as usize).saturating_add((n as usize).min(1024))).unwrap_or_default();
            h.name = h.decode(raw);
        }
        h.extra_flags = field(240).map_or(0, |v| v & 0xffff);
        h.fdst = field(192).filter(|v| h.version == 8 && *v != u32::MAX).map(|v| v as usize);
        if field(128).is_some_and(|flags| flags & 0x40 != 0) {
            let at = len.saturating_add(16);
            if r.get(at..at.saturating_add(4)) == Some(b"EXTH") {
                let count = be32(r, at + 8).unwrap_or(0).min(4096);
                let mut q = at + 12;
                for _ in 0..count {
                    let (Some(kind), Some(size)) = (be32(r, q), be32(r, q + 4)) else { break };
                    let Some(data) = (size >= 8).then(|| r.get(q + 8..q.saturating_add(size as usize))).flatten()
                    else {
                        break;
                    };
                    h.exth.push((kind, data));
                    q += size as usize;
                }
            }
        }
        Ok(h)
    }

    /// The book's bytes as text, by its declared encoding.
    fn decode(&self, raw: &[u8]) -> String {
        if self.encoding == 65001 { String::from_utf8_lossy(raw).into_owned() } else { cp1252(raw) }
    }

    /// An EXTH record's text.
    fn fact(&self, kind: u32) -> String {
        self.all(kind).into_iter().next().unwrap_or_default()
    }

    /// Every EXTH record of `kind`, as text.
    fn all(&self, kind: u32) -> Vec<String> {
        let texts = self.exth.iter().filter(|(k, _)| *k == kind).map(|(_, d)| self.decode(d).trim().to_string());
        texts.filter(|t| !t.is_empty()).collect()
    }

    /// An EXTH record's number.
    fn number(&self, kind: u32) -> Option<u32> {
        self.exth.iter().find(|(k, _)| *k == kind).and_then(|(_, d)| be32(d, 0))
    }

    fn packing(&self) -> &'static str {
        match self.compression {
            1 => "none",
            2 => "PalmDOC",
            17480 => "HUFF/CDIC",
            _ => "unknown",
        }
    }
}

/// The text records after `first`, trimmed and unpacked, up to the raw
/// cap; whether the cap cut it. Only compressions 1 and 2 come here.
fn unpacked(pdb: &Pdb, head: &Head, first: usize) -> (Vec<u8>, bool) {
    let mut out: Vec<u8> = Vec::new();
    for i in 1..=head.text_records {
        let Some(record) = pdb.record(first + i) else { break };
        let record = trimmed(record, head.extra_flags);
        if head.compression == 2 {
            out.extend_from_slice(&unpalm(record));
        } else {
            out.extend_from_slice(record);
        }
        if out.len() >= RAW_CAP {
            out.truncate(RAW_CAP);
            return (out, i < head.text_records);
        }
    }
    if head.text_length > 0 {
        out.truncate(head.text_length);
    }
    (out, false)
}

/// A plain PalmDOC text (`TEXtREAd`): its records unpacked, as prose.
fn palmdoc(doc: Doc, pdb: &Pdb) -> Result<Doc, String> {
    let label = "PalmDOC text";
    let head = Head::parse(pdb.record(0).ok_or("the Palm database is cut: it has no first record")?)?;
    let doc = doc
        .meta("title", pdb.name.clone())
        .meta("kind", label)
        .meta("compression", head.packing())
        .meta("text length", util::size(head.text_length as u64));
    if !matches!(head.compression, 1 | 2) {
        return Ok(doc.body(Body::unsupported(format!(
            "{label}: its text is packed in a way ({}) this reader does not open",
            head.compression
        ))));
    }
    let (raw, cut) = unpacked(pdb, &head, 0);
    let text = match String::from_utf8(raw) {
        Ok(s) => s,
        Err(e) => cp1252(e.as_bytes()),
    };
    let (text, capped) = util::cap_text(&util::lf(&text));
    let words = text.split_whitespace().count();
    let mut doc = doc.meta("words", words.to_string());
    if cut || capped {
        doc = doc.note("only the first 2 MB of its text are shown");
    }
    let lines = text.lines().count();
    Ok(doc.summary(format!("{label} · {}", util::counted(words, "word", "words"))).body(Body::Text {
        text,
        lang: None,
        mono: false,
        lines,
    }))
}

/// Where `needle` first is in `hay` from `from` on.
fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|at| at + from)
}

/// Mobipocket's links made HTML's. A link says `filepos=N`: byte `N` of
/// the book's text. Each such place gets an anchor (at the start of the
/// tag it falls in, never inside a character), and each link an `href`
/// to it.
fn anchored(raw: &[u8], utf8: bool) -> Vec<u8> {
    // (where in `raw`, how many bytes it replaces, what is written)
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut places: Vec<usize> = Vec::new();
    let mut from = 0usize;
    while let Some(at) = find(raw, b"filepos=", from) {
        from = at + 8;
        let quote = usize::from(matches!(raw.get(from), Some(b'"' | b'\'')));
        let digits = raw[from + quote..].iter().take(12).take_while(|b| b.is_ascii_digit()).count();
        let number = std::str::from_utf8(&raw[from + quote..from + quote + digits]).ok().and_then(|d| d.parse().ok());
        let Some(target) = number.filter(|n: &usize| *n < raw.len()) else { continue };
        let mut place = target;
        while utf8 && place > 0 && raw[place] & 0xc0 == 0x80 {
            place -= 1;
        }
        let back = raw[place.saturating_sub(4096)..place].iter().rposition(|b| matches!(b, b'<' | b'>'));
        if let Some(n) = back.filter(|n| raw[place.saturating_sub(4096) + n] == b'<') {
            place = place.saturating_sub(4096) + n;
        }
        let closing = usize::from(quote == 1 && raw.get(from + 1 + digits) == Some(&raw[from]));
        edits.push((at, 8 + quote + digits + closing, format!("href=\"#fp{place}\"")));
        places.push(place);
        if edits.len() >= 20_000 {
            break;
        }
    }
    places.sort_unstable();
    places.dedup();
    edits.extend(places.into_iter().map(|p| (p, 0, format!("<a id=\"fp{p}\"></a>"))));
    edits.sort_by_key(|(at, len, _)| (*at, *len));
    let mut out = Vec::with_capacity(raw.len() + edits.len() * 24);
    let mut at = 0usize;
    for (pos, len, text) in edits {
        // An anchor never lands inside a link being rewritten: both start
        // at a tag's `<` or in its text.
        if pos < at {
            continue;
        }
        out.extend_from_slice(&raw[at..pos]);
        out.extend_from_slice(text.as_bytes());
        at = pos + len;
    }
    out.extend_from_slice(&raw[at.min(raw.len())..]);
    out
}

/// What the book's HTML refers to: pictures by record number, places by
/// the anchors this page has.
struct Records<'a> {
    pdb: &'a Pdb<'a>,
    first_image: usize,
    pics: Pics,
}

impl<'a> Records<'a> {
    /// Picture `n` of the book, counted from 1.
    fn picture(&self, n: usize) -> Option<&'a [u8]> {
        self.pdb.record(self.first_image.checked_add(n.checked_sub(1)?)?)
    }
}

impl Resolve for Records<'_> {
    /// `recindex="00003"` (Mobipocket) or `kindle:embed:0003?…` (KF8, in
    /// base 32).
    fn img(&mut self, src: &str) -> Option<String> {
        let n = match src.strip_prefix("kindle:embed:") {
            Some(rest) => usize::from_str_radix(rest.split('?').next()?, 32).ok()?,
            None => src.parse().ok()?,
        };
        let bytes = self.picture(n)?;
        self.pics.url(bytes)
    }

    fn href(&mut self, href: &str) -> Option<String> {
        href.starts_with('#').then(|| href.to_string())
    }

    fn id(&mut self, id: &str) -> Option<String> {
        Some(id.to_string())
    }
}

/// A Mobipocket or Kindle book.
fn mobi(doc: Doc, pdb: &Pdb) -> Result<Doc, String> {
    let label = doc.summary.clone();
    let head = Head::parse(pdb.record(0).ok_or("the Palm database is cut: it has no first record")?)?;
    // A file may hold the book twice: Mobipocket first, then Kindle
    // Format 8 after a BOUNDARY record. The Mobipocket part is the one
    // shown: its text is whole as it is stored.
    let joint = head
        .number(121)
        .filter(|at| *at != u32::MAX && *at > 0)
        .is_some_and(|at| pdb.record(at as usize - 1).is_some_and(|r| r.starts_with(b"BOUNDARY")));
    let kf8 = head.version == 8;
    let kind = match (kf8, joint) {
        (true, _) => "Kindle Format 8".to_string(),
        (false, true) => format!("Mobipocket {} with a Kindle Format 8 part", head.version),
        (false, false) if head.version > 0 => format!("Mobipocket {}", head.version),
        _ => "Mobipocket (no MOBI header)".to_string(),
    };
    let title = [head.fact(503), head.name.clone(), pdb.name.clone()].into_iter().find(|t| !t.is_empty());
    let title = title.unwrap_or_default();
    let authors = head.all(100).join(", ");
    let description = html_text(&head.fact(103)).split_whitespace().collect::<Vec<_>>().join(" ");
    let pictures = (0..4096usize)
        .map_while(|n| head.first_image.checked_add(n).and_then(|i| pdb.record(i)))
        .take_while(|r| crate::office_kit::image_mime(r).is_some())
        .count();
    let mut doc = doc;
    for (k, v) in [
        ("title", title.clone()),
        ("author", authors.clone()),
        ("publisher", head.fact(101)),
        ("subject", head.all(105).join(", ")),
        ("date", head.fact(106)),
        ("language", head.fact(524)),
        ("description", description.chars().take(300).collect()),
        ("kind", kind.clone()),
        ("compression", head.packing().to_string()),
        ("encoding", if head.encoding == 65001 { "UTF-8" } else { "Windows-1252" }.to_string()),
        ("text length", util::size(head.text_length as u64)),
        ("records", pdb.offsets.len().to_string()),
        ("pictures", pictures.to_string()),
    ] {
        if !v.is_empty() {
            doc = doc.meta(k, v);
        }
    }
    let mut rich = Rich::default();
    let cover = head
        .number(201)
        .or_else(|| head.number(202))
        .and_then(|n| pdb.record(head.first_image.checked_add(n as usize)?));
    if let Some(url) = cover.and_then(|bytes| rich.url(bytes)) {
        rich.push(&format!("<img class=\"cover\" src=\"{url}\" alt=\"Cover\">"));
    }
    if !title.is_empty() {
        rich.push(&format!("<p class=\"title\">{}</p>", esc(&title)));
    }
    if !authors.is_empty() {
        rich.push(&format!("<p class=\"subtitle\">{}</p>", esc(&authors)));
    }
    // What stands between the reader and the text, if anything does.
    let unread = if head.encryption != 0 {
        doc = doc.meta("encrypted", "yes (DRM)");
        Some("the book is encrypted (DRM): its text cannot be read without its key")
    } else if head.compression == 17480 {
        Some("the book's text is packed with HUFF/CDIC, which this reader does not unpack")
    } else if !matches!(head.compression, 1 | 2) {
        Some("the book's text is packed in a way this reader does not know")
    } else {
        None
    };
    if let Some(why) = unread {
        if !description.is_empty() {
            rich.push(&format!("<p>{}</p>", esc(&description)));
        }
        rich.push(&format!("<p class=\"aside\"><b>Not shown</b>{}</p>", esc(why)));
        let short = if head.encryption != 0 { "encrypted (DRM)" } else { "text not read" };
        return Ok(rich.into_doc(doc.note(why).summary(format!("{label} · {short}")), ""));
    }
    let (mut raw, cut) = unpacked(pdb, &head, 0);
    if kf8 {
        // KF8's text is its HTML, then its style sheets: the first flow
        // is the HTML (the FDST record says where it ends).
        let html_end = head
            .fdst
            .and_then(|i| pdb.record(i))
            .filter(|r| r.starts_with(b"FDST"))
            .and_then(|r| be32(r, 16))
            .map(|end| end as usize)
            .filter(|end| *end > 0 && *end <= raw.len())
            .or_else(|| raw.windows(7).rposition(|w| w.eq_ignore_ascii_case(b"</html>")).map(|at| at + 7));
        if let Some(end) = html_end {
            raw.truncate(end);
        }
    }
    let html = head.decode(&anchored(&raw, head.encoding == 65001)).replace("recindex=", "src=");
    let mut records = Records { pdb, first_image: head.first_image, pics: std::mem::take(&mut rich.pics) };
    // The book's page breaks part its text.
    let mut rest = html.as_str();
    let mut parts = 0usize;
    while !rest.is_empty() && rich.room() {
        let (part, after) = match rest.find("<mbp:pagebreak") {
            Some(at) => (&rest[..at], rest[at..].find('>').map_or("", |end| &rest[at + end + 1..])),
            None => (rest, ""),
        };
        rest = after;
        if part.trim().is_empty() {
            continue;
        }
        if parts > 0 {
            rich.push("<hr class=\"pb\">");
        }
        parts += 1;
        // The page's picture budget is the resolver's for the while.
        let before = rich.pics.cut;
        clean_html(part, &mut records, &mut rich);
        records.pics.cut += rich.pics.cut - before;
        rich.pics.cut = before;
    }
    rich.pics = records.pics;
    let words = rich.words();
    doc = doc.meta("words", words.to_string());
    if joint {
        doc = doc.note("the file holds the book twice (Mobipocket and Kindle Format 8): the Mobipocket part is shown");
    }
    if kf8 {
        doc = doc.note("Kindle Format 8: the text is shown in its stored order, without the book's style sheets");
    }
    if cut && !rich.cut {
        doc = doc.note(format!("only the first {} of the book's HTML are read", util::size(RAW_CAP as u64)));
    }
    Ok(rich.into_doc(doc.summary(format!("{label} · {}", util::counted(words, "word", "words"))), ""))
}

#[cfg(test)]
mod tests {
    use crate::office::read as open;
    use crate::schema::{Body, Doc};

    /// A Palm database of `records`, typed `kind` (`BOOKMOBI`…).
    fn pdb(kind: &[u8; 8], records: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0u8; 78];
        out[..4].copy_from_slice(b"Book");
        out[60..68].copy_from_slice(kind);
        out[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
        let mut at = 78 + records.len() * 8 + 2;
        for r in records {
            out.extend_from_slice(&(at as u32).to_be_bytes());
            out.extend_from_slice(&[0, 0, 0, 0]);
            at += r.len();
        }
        out.extend_from_slice(&[0, 0]);
        for r in records {
            out.extend_from_slice(r);
        }
        out
    }

    /// Record 0 of a Mobipocket book: the PalmDOC header, the MOBI
    /// header, the EXTH facts, the full name.
    fn head(compression: u16, encryption: u16, text: usize, exth: &[(u32, &[u8])]) -> Vec<u8> {
        let mut r = vec![0u8; 16 + 232];
        r[0..2].copy_from_slice(&compression.to_be_bytes());
        r[4..8].copy_from_slice(&(text as u32).to_be_bytes());
        r[8..10].copy_from_slice(&1u16.to_be_bytes());
        r[10..12].copy_from_slice(&4096u16.to_be_bytes());
        r[12..14].copy_from_slice(&encryption.to_be_bytes());
        r[16..20].copy_from_slice(b"MOBI");
        r[20..24].copy_from_slice(&232u32.to_be_bytes());
        r[28..32].copy_from_slice(&65001u32.to_be_bytes());
        r[36..40].copy_from_slice(&6u32.to_be_bytes());
        r[108..112].copy_from_slice(&2u32.to_be_bytes()); // the first picture's record
        r[128..132].copy_from_slice(&0x40u32.to_be_bytes()); // an EXTH follows
        let mut facts = Vec::new();
        for (kind, data) in exth {
            facts.extend_from_slice(&kind.to_be_bytes());
            facts.extend_from_slice(&(data.len() as u32 + 8).to_be_bytes());
            facts.extend_from_slice(data);
        }
        r.extend_from_slice(b"EXTH");
        r.extend_from_slice(&(facts.len() as u32 + 12).to_be_bytes());
        r.extend_from_slice(&(exth.len() as u32).to_be_bytes());
        r.extend_from_slice(&facts);
        let name = b"Full Name";
        let at = r.len() as u32;
        r[84..88].copy_from_slice(&at.to_be_bytes());
        r[88..92].copy_from_slice(&(name.len() as u32).to_be_bytes());
        r.extend_from_slice(name);
        r
    }

    fn html(doc: &Doc) -> &str {
        match &doc.body {
            Body::Html { html } => html.split_once("<body").map_or(html.as_str(), |(_, b)| b),
            other => panic!("not a page: {other:?}"),
        }
    }

    /// A Mobipocket book: its title and author from its EXTH, its text
    /// as the HTML it is, its pictures by their record, its page breaks.
    #[test]
    fn a_mobipocket_book_reads_its_text_facts_and_pictures() {
        let text = b"<html><body><p>Hello <b>book</b></p><script>x()</script><mbp:pagebreak/><p>Second <img recindex=\"00001\"/></p></body></html>";
        let book = pdb(
            b"BOOKMOBI",
            &[
                head(1, 0, text.len(), &[(100, b"Ada"), (503, b"The Title"), (201, &0u32.to_be_bytes())]),
                text.to_vec(),
                b"\x89PNG\r\n\x1a\n".to_vec(),
            ],
        );
        assert_eq!(crate::detect::detect_name(&book, "x").format.id, "mobi");
        let p = crate::scratch::file("a.mobi", &book);
        let doc = open(&p, Some("mobi")).unwrap();
        let h = html(&doc);
        assert!(h.contains("<img class=\"cover\" src=\"data:image/png;base64,"), "{h}");
        assert!(h.contains("<p class=\"title\">The Title</p><p class=\"subtitle\">Ada</p>"), "{h}");
        assert!(
            h.contains("<p>Hello <b>book</b></p><hr class=\"pb\"><p>Second <img src=\"data:image/png;base64,"),
            "{h}"
        );
        assert!(!h.contains("x()"), "{h}");
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!(
            (meta("title"), meta("author"), meta("compression")),
            (Some("The Title"), Some("Ada"), Some("none"))
        );
    }

    /// PalmDOC packing is undone: literals, a space with a letter, a
    /// run copied from behind.
    #[test]
    fn palmdoc_text_is_unpacked() {
        // "abcabc d": three literals, a copy of 3 from 3 back, a space+d.
        let packed = [b'a', b'b', b'c', 0x80, 0x18, 0xE4];
        assert_eq!(super::unpalm(&packed), b"abcabc d");
        let mut r0 = vec![0u8; 16];
        r0[0..2].copy_from_slice(&2u16.to_be_bytes());
        r0[4..8].copy_from_slice(&8u32.to_be_bytes());
        r0[8..10].copy_from_slice(&1u16.to_be_bytes());
        let file = pdb(b"TEXtREAd", &[r0, packed.to_vec()]);
        let p = crate::scratch::file("a.pdb", &file);
        let doc = open(&p, Some("mobi")).unwrap();
        assert!(matches!(&doc.body, Body::Text { text, .. } if text.trim() == "abcabc d"), "{:?}", doc.body);
    }

    /// A locked book says so and shows its facts; a cut file is refused
    /// with its reason, never read past its end.
    #[test]
    fn a_locked_or_cut_book_says_so() {
        let book = pdb(b"BOOKMOBI", &[head(2, 2, 10, &[(503, b"Locked")]), b"\x01\x02\x03".to_vec()]);
        let p = crate::scratch::file("drm.azw", &book);
        let doc = open(&p, Some("mobi")).unwrap();
        assert!(doc.summary.ends_with("encrypted (DRM)") && html(&doc).contains("Locked"), "{}", doc.summary);
        assert!(!html(&doc).contains('\u{1}'));
        for cut in [&book[..70], &book[..90], &book[..120]] {
            let p = crate::scratch::file("cut.mobi", cut);
            let _ = open(&p, Some("mobi"));
        }
    }
}
