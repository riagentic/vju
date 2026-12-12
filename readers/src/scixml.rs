//! XML as a stream of events, for the `geo` and `sci` readers: a GPX
//! track or a mass spectrometer's run is read tag by tag, never built
//! into a tree. Names come without their namespace prefix (`gml:pos` is
//! `pos`); comments, processing instructions and the doctype are skipped;
//! a broken tail ends the stream, it never panics.

/// One event of a document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ev<'a> {
    /// `<name attrs>`; `empty` for `<name/>` (no `Close` follows).
    Open { name: &'a str, attrs: &'a str, empty: bool },
    /// `</name>`.
    Close(&'a str),
    /// Text between tags, as written: [`unescape`] it. A CDATA block is
    /// text too.
    Text(&'a str),
}

/// The events of `xml`, in order.
pub fn events(xml: &str) -> Events<'_> {
    Events { s: xml, i: 0 }
}

pub struct Events<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Iterator for Events<'a> {
    type Item = Ev<'a>;

    fn next(&mut self) -> Option<Ev<'a>> {
        loop {
            let rest = self.s.get(self.i..)?;
            if rest.is_empty() {
                return None;
            }
            if !rest.starts_with('<') {
                let end = rest.find('<').unwrap_or(rest.len());
                self.i += end;
                if rest[..end].trim().is_empty() {
                    continue;
                }
                return Some(Ev::Text(&rest[..end]));
            }
            // What is skipped ends at its own closer, not at the first `>`.
            if let Some((open, close)) = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>"), ("<!", ">")]
                .into_iter()
                .find(|(o, _)| rest.starts_with(o))
            {
                let body = &rest[open.len()..];
                let end = body.find(close).unwrap_or(body.len());
                self.i += open.len() + (end + close.len()).min(body.len());
                if open == "<![CDATA[" {
                    return Some(Ev::Text(&body[..end]));
                }
                continue;
            }
            let end = tag_end(rest)?;
            self.i += end + 1;
            let tag = &rest[1..end];
            if let Some(name) = tag.strip_prefix('/') {
                return Some(Ev::Close(local(name.trim())));
            }
            let (tag, empty) = match tag.strip_suffix('/') {
                Some(t) => (t, true),
                None => (tag, false),
            };
            let cut = tag.find(|c: char| c.is_whitespace()).unwrap_or(tag.len());
            return Some(Ev::Open { name: local(&tag[..cut]), attrs: tag[cut..].trim(), empty });
        }
    }
}

/// Where a tag's `>` is: one inside a quoted attribute value is not it.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = 0u8;
    for (i, b) in tag.bytes().enumerate() {
        match b {
            b'"' | b'\'' if quote == 0 => quote = b,
            q if q == quote => quote = 0,
            b'>' if quote == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

/// A name without its namespace prefix.
pub fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// The value of attribute `key` (its local name) among a tag's
/// attributes, unescaped.
pub fn attr(attrs: &str, key: &str) -> Option<String> {
    let mut rest = attrs;
    while let Some(eq) = rest.find('=') {
        let name = local(rest[..eq].trim());
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let end = after[1..].find(quote)?;
        if name == key {
            return Some(unescape(&after[1..1 + end]));
        }
        rest = &after[end + 2..];
    }
    None
}

/// An attribute's value as a number.
pub fn attr_num(attrs: &str, key: &str) -> Option<f64> {
    attr(attrs, key)?.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

/// Text with its entities read: the five named ones and `&#…;`.
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(end) = rest.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let c = match &rest[1..end] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => n
                .strip_prefix("#x")
                .or_else(|| n.strip_prefix("#X"))
                .map(|h| u32::from_str_radix(h, 16))
                .or_else(|| n.strip_prefix('#').map(str::parse))
                .and_then(Result::ok)
                .and_then(char::from_u32),
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The document's root element: its local name and its attributes.
pub fn root(xml: &str) -> Option<(&str, &str)> {
    events(xml).find_map(|e| match e {
        Ev::Open { name, attrs, .. } => Some((name, attrs)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_is_its_events() {
        let xml = "<?xml version=\"1.0\"?><!DOCTYPE a><!-- <b> --><g:a x=\"1 > 0\" n:y='two'><b/>T &amp; t<![CDATA[<raw>]]></g:a>";
        let ev: Vec<Ev> = events(xml).collect();
        assert_eq!(
            ev,
            [
                Ev::Open { name: "a", attrs: "x=\"1 > 0\" n:y='two'", empty: false },
                Ev::Open { name: "b", attrs: "", empty: true },
                Ev::Text("T &amp; t"),
                Ev::Text("<raw>"),
                Ev::Close("a"),
            ]
        );
        assert_eq!(root(xml), Some(("a", "x=\"1 > 0\" n:y='two'")));
    }

    #[test]
    fn attributes_and_entities_read() {
        let a = "lat=\"48.8584\" lon='2.2945' xsi:type=\"a&amp;b\"";
        assert_eq!(attr_num(a, "lat"), Some(48.8584));
        assert_eq!(attr_num(a, "lon"), Some(2.2945));
        assert_eq!(attr(a, "type").as_deref(), Some("a&b"));
        assert_eq!(attr(a, "nope"), None);
        assert_eq!(unescape("&lt;&#65;&#x42;&gt; &bogus; & &"), "<AB> &bogus; & &");
    }

    #[test]
    fn a_broken_tail_ends_the_stream() {
        for xml in ["<a><b", "<a x=\"", "<!-- never closed", "<![CDATA[ open", "<", "&", ""] {
            assert!(events(xml).count() <= 2, "{xml}");
        }
        assert_eq!(attr("x=1 y=\"2\"", "y"), None, "an unquoted value ends the read");
    }
}
