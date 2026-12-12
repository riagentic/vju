//! A small XML reader for the media pack's formats (TTML, XSPF,
//! MusicXML, project files): tags, attributes and text as they come, no
//! tree, no DTD. Every step moves forward, so any bytes end.

use std::borrow::Cow;

/// One step through a document.
#[derive(Clone, Debug, PartialEq)]
pub enum Ev<'a> {
    /// `<name attrs>`: the name as written (see [`local`]), its attributes
    /// raw (see [`attr`]), and whether it closed itself (`<br/>`).
    Open(&'a str, &'a str, bool),
    /// `</name>`.
    Close(&'a str),
    /// Text between tags, its entities read; CDATA as it is.
    Text(Cow<'a, str>),
}

/// The steps of `xml`, in order. Comments, processing instructions and
/// the doctype are passed over; text of white space alone is not told.
pub fn events(xml: &str) -> impl Iterator<Item = Ev<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let rest = xml.get(at..).filter(|r| !r.is_empty())?;
            if let Some(tag) = rest.strip_prefix('<') {
                for (open, close) in [("!--", "-->"), ("![CDATA[", "]]>"), ("?", "?>"), ("!", ">")] {
                    let Some(body) = tag.strip_prefix(open) else { continue };
                    let end = body.find(close).unwrap_or(body.len());
                    at += 1 + open.len() + (end + close.len()).min(body.len());
                    if open == "![CDATA[" {
                        return Some(Ev::Text(Cow::Borrowed(&body[..end])));
                    }
                    break;
                }
                if tag.starts_with(['!', '?']) {
                    continue;
                }
                // A `>` inside a quoted attribute does not end the tag.
                let mut quote = None;
                let end = tag
                    .char_indices()
                    .find(|&(_, c)| {
                        match quote {
                            Some(q) if c == q => quote = None,
                            None if c == '"' || c == '\'' => quote = Some(c),
                            None if c == '>' => return true,
                            _ => {}
                        }
                        false
                    })
                    .map_or(tag.len(), |(i, _)| i);
                at += 1 + (end + 1).min(tag.len());
                let inner = &tag[..end];
                if let Some(name) = inner.strip_prefix('/') {
                    return Some(Ev::Close(name.trim()));
                }
                let (inner, closed) = inner.strip_suffix('/').map_or((inner, false), |i| (i, true));
                let split = inner.find(char::is_whitespace).unwrap_or(inner.len());
                return Some(Ev::Open(&inner[..split], &inner[split..], closed));
            }
            let end = rest.find('<').unwrap_or(rest.len());
            at += end;
            if !rest[..end].trim().is_empty() {
                return Some(Ev::Text(unescape(&rest[..end])));
            }
        }
    })
}

/// A tag's name without its namespace prefix: `tt:p` is `p`.
pub fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// The value of attribute `name` in a tag's raw attributes (a prefixed
/// `xml:lang` matches `lang` too), its entities read.
pub fn attr(raw: &str, name: &str) -> Option<String> {
    let mut rest = raw;
    loop {
        let eq = rest.find('=')?;
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let end = after[1..].find(quote)?;
        if key == name || local(key) == name {
            return Some(unescape(&after[1..1 + end]).into_owned());
        }
        rest = &after[end + 2..];
    }
}

/// `s` with its entities read: the five named ones and numbered ones.
pub fn unescape(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|e| *e <= 10);
        let c = end.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            n => {
                let n = n.strip_prefix('#')?;
                let code = match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok()?,
                    None => n.parse().ok()?,
                };
                char::from_u32(code)
            }
        });
        match (c, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// The text inside the first `<name>…</name>` of `xml` (tags within it
/// dropped), when it has one.
pub fn first_text(xml: &str, name: &str) -> Option<String> {
    let mut depth = 0usize;
    let mut out = String::new();
    for ev in events(xml) {
        match ev {
            Ev::Open(n, _, closed) if depth > 0 || local(n) == name => {
                if closed && depth == 0 {
                    return Some(String::new());
                }
                depth += usize::from(!closed);
            }
            Ev::Close(_) if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    return Some(out.trim().to_string());
                }
            }
            Ev::Text(t) if depth > 0 => out.push_str(&t),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_attributes_and_text_come_in_order() {
        let x = "<?xml version='1.0'?><!-- c --><a x=\"1 > 0\" xml:lang='en'><b/>T &amp; t<![CDATA[<raw&amp;>]]></a>";
        let ev: Vec<Ev> = events(x).collect();
        assert_eq!(ev[0], Ev::Open("a", " x=\"1 > 0\" xml:lang='en'", false));
        assert_eq!(ev[1], Ev::Open("b", "", true));
        assert_eq!(ev[2], Ev::Text("T & t".into()));
        assert_eq!(ev[3], Ev::Text("<raw&amp;>".into()));
        assert_eq!(ev[4], Ev::Close("a"));
        let Ev::Open(_, raw, _) = ev[0] else { panic!() };
        assert_eq!(attr(raw, "x").as_deref(), Some("1 > 0"));
        assert_eq!(attr(raw, "lang").as_deref(), Some("en"));
        assert_eq!(attr(raw, "y"), None);
    }

    #[test]
    fn entities_are_read_and_a_bare_ampersand_stands() {
        assert_eq!(unescape("a &lt; b &#65;&#x42; & c &bogus; d"), "a < b AB & c &bogus; d");
        assert_eq!(first_text("<r><t>Hi <i>there</i></t></r>", "t").as_deref(), Some("Hi there"));
        assert_eq!(first_text("<r><t/></r>", "t").as_deref(), Some(""));
    }

    #[test]
    fn broken_markup_ends() {
        for x in ["<", "<a", "<a x='", "<!--", "<![CDATA[x", "</", "&", "<?", "a<b>c</b", "<a/><"] {
            assert!(events(x).count() < 8, "{x}");
            _ = attr(x, "x");
            _ = first_text(x, "a");
        }
    }
}
