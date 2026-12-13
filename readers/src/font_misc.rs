//! Files that describe a font without being one the engine draws: Adobe
//! and Windows metrics, a BMFont atlas descriptor, FIGlet and TOIlet
//! text-art fonts (set as a sample) and a designspace document.
//! Each is read from its own records; every offset and count is checked.

use crate::bitmapfont::{cstr, part, u16le, u32le};
use crate::schema::{Body, Doc, Node, ROW_CAP};
use crate::util;

/// `doc` with each fact that has a value, in order.
fn facts(mut doc: Doc, facts: Vec<(&str, String)>) -> Doc {
    for (k, v) in facts {
        if !v.trim().is_empty() {
            doc = doc.meta(k, v.trim().to_string());
        }
    }
    doc
}

/// A table body of `rows`, the first [`ROW_CAP`] of `total`.
fn table(columns: &[&str], mut rows: Vec<Vec<String>>, total: usize) -> Body {
    rows.truncate(ROW_CAP);
    Body::Table { columns: columns.iter().map(|c| c.to_string()).collect(), rows, total, mono: true }
}

/// A character for a table cell: itself when it prints, else nothing.
fn shown(code: u32) -> String {
    char::from_u32(code).filter(|c| !c.is_control() && *c != ' ').map(String::from).unwrap_or_default()
}

// ---- Adobe font metrics ----

/// An AFM, ACFM or AMFM: the header's keywords as facts, and each
/// character's code, name, width and box.
pub(crate) fn afm(doc: Doc, text: &str) -> Option<Doc> {
    let kind = match text.split_whitespace().next()? {
        "StartFontMetrics" => "font metrics",
        "StartCompFontMetrics" => "composite font metrics",
        "StartMasterFontMetrics" => "multiple master font metrics",
        _ => return None,
    };
    let mut head: Vec<(&str, &str)> = Vec::new();
    let (mut rows, mut chars, mut pairs, mut composites, mut tracks) = (Vec::new(), 0usize, 0usize, 0usize, 0usize);
    for line in text.lines().map(str::trim) {
        let (key, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(k, r)| (k, r.trim()));
        match key {
            "C" | "CH" => {
                chars += 1;
                if rows.len() < ROW_CAP {
                    // `C 65 ; WX 722 ; N A ; B 15 0 706 674 ;`
                    let field = |k: &str| {
                        line.split(';').map(str::trim).find_map(|f| f.strip_prefix(k)?.strip_prefix(' ')).unwrap_or("")
                    };
                    let code = if key == "CH" { rest.split(';').next().unwrap_or("").trim() } else { field("C") };
                    let width = [field("WX"), field("W0X"), field("W")].into_iter().find(|w| !w.is_empty());
                    rows.push([code, field("N"), width.unwrap_or(""), field("B")].map(str::to_string).to_vec());
                }
            }
            "KPX" | "KP" | "KPH" | "KPY" => pairs += 1,
            "CC" => composites += 1,
            "TrackKern" => tracks += 1,
            "Comment" | "" => {}
            _ if key.starts_with("Start") || key.starts_with("End") => {}
            _ if head.len() < 256 && !head.iter().any(|h| h.0 == key) => head.push((key, rest)),
            _ => {}
        }
    }
    let get = |k: &str| head.iter().find(|h| h.0 == k).map_or(String::new(), |h| h.1.to_string());
    let name =
        [get("FullName"), get("FontName"), get("FamilyName")].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
    let summary = [name, format!("Adobe {kind}"), util::counted(chars, "character", "characters")];
    let doc = facts(
        doc.summary(summary.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")),
        vec![
            ("kind", format!("Adobe {kind}")),
            ("font name", get("FontName")),
            ("full name", get("FullName")),
            ("family", get("FamilyName")),
            ("weight", get("Weight")),
            ("version", get("Version")),
            ("italic angle", get("ItalicAngle")),
            ("monospaced", get("IsFixedPitch")),
            ("bounding box", get("FontBBox")),
            ("encoding", get("EncodingScheme")),
            ("character set", get("CharacterSet")),
            ("cap height", get("CapHeight")),
            ("x-height", get("XHeight")),
            ("ascender", get("Ascender")),
            ("descender", get("Descender")),
            ("underline position", get("UnderlinePosition")),
            ("masters", get("Masters")),
            ("axes", get("BlendAxisTypes")),
            ("descendents", get("Descendents")),
            ("character metrics", chars.to_string()),
            ("kerning pairs", pairs.to_string()),
            ("track kerns", if tracks > 0 { tracks.to_string() } else { String::new() }),
            ("composites", if composites > 0 { composites.to_string() } else { String::new() }),
            ("notice", get("Notice")),
        ],
    );
    Some(if rows.is_empty() {
        // No character of its own (a master or a composite): its header.
        let n = head.len();
        doc.body(table(&["keyword", "value"], head.iter().map(|h| vec![h.0.to_string(), h.1.to_string()]).collect(), n))
    } else {
        doc.body(table(&["code", "name", "width", "box"], rows, chars))
    })
}

// ---- Windows PFM ----

/// A `.pfm`: the Windows metrics of a Type 1 font — its header, its
/// extended metrics, and each character's width.
pub(crate) fn pfm(doc: Doc, b: &[u8]) -> Option<Doc> {
    if u16le(b, 0)? != 0x100 || b.len() < 117 {
        return None;
    }
    let (v16, v8) = (|at: usize| u16le(b, at).unwrap_or(0), |at: usize| b.get(at).copied().unwrap_or(0));
    let string = |at: usize| {
        u32le(b, at).filter(|o| *o != 0).map(|o| cstr(b.get(o as usize..).unwrap_or(&[]))).unwrap_or_default()
    };
    let (face, ps) = (string(105), string(139));
    let (first, last) = (usize::from(v8(95)), usize::from(v8(96)));
    // The extended metrics: 26 words, by their place.
    let etm = u32le(b, 119).filter(|o| *o != 0).map(|o| o as usize);
    let ext = |i: usize| etm.and_then(|o| u16le(b, o + 2 * i)).map(|v| (v as i16).to_string()).unwrap_or_default();
    let pairs = u32le(b, 131).filter(|o| *o != 0).and_then(|o| u16le(b, o as usize)).map(|n| n.to_string());
    let mut rows = Vec::new();
    if let Some(extents) = u32le(b, 123).filter(|o| *o != 0).map(|o| o as usize) {
        for code in first..=last.max(first) {
            let Some(w) = u16le(b, extents + 2 * (code - first)) else { break };
            rows.push(vec![format!("{code} (0x{code:02X})"), shown(code as u32), w.to_string()]);
        }
    }
    let style = [(v16(83) >= 600).then_some("Bold"), (v8(80) != 0).then_some("Italic")];
    let doc = facts(
        doc.summary(
            [face.as_str(), "Type 1 font metrics"]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
        ),
        vec![
            ("kind", "Type 1 font metrics for Windows (PFM)".into()),
            ("face", face.clone()),
            ("PostScript name", ps),
            ("style", style.into_iter().flatten().collect::<Vec<_>>().join(" ")),
            ("weight", v16(83).to_string()),
            ("device", string(101)),
            ("point size", v16(68).to_string()),
            ("ascent", v16(74).to_string()),
            ("pixel height", v16(88).to_string()),
            ("average width", v16(91).to_string()),
            ("maximum width", v16(93).to_string()),
            ("pitch", if v8(90) & 1 != 0 { "proportional" } else { "fixed" }.into()),
            ("characters", format!("{first}–{last}")),
            ("cap height", ext(7)),
            ("x-height", ext(8)),
            ("lowercase ascent", ext(9)),
            ("lowercase descent", ext(10)),
            ("slant", ext(11)),
            ("kerning pairs", pairs.unwrap_or_default()),
            ("copyright", cstr(part(b, 6, 60)?)),
        ],
    )
    .note("a metrics file: the widths of a Type 1 font, whose outlines are in its .pfb or .pfa");
    let n = rows.len();
    Some(if n == 0 { doc } else { doc.body(table(&["code", "character", "width"], rows, n)) })
}

// ---- markup shared by BMFont and designspace ----

/// One tag of an XML text: its name, its attributes, and whether it
/// closes (`</x>`) an element.
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    close: bool,
}

impl Tag {
    fn get(&self, k: &str) -> &str {
        self.attrs.iter().find(|a| a.0 == k).map_or("", |a| a.1.as_str())
    }
}

/// `key=value` pairs of one tag or one BMFont line: a value is quoted
/// or runs to the next space.
fn pairs(mut s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while out.len() < 64 {
        let Some(eq) = s.find('=') else { break };
        let key = s[..eq].trim().rsplit(char::is_whitespace).next().unwrap_or("").to_string();
        let rest = s[eq + 1..].trim_start();
        let (value, after) = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => match rest[1..].find(q) {
                Some(end) => (&rest[1..1 + end], &rest[end + 2..]),
                None => (&rest[1..], ""),
            },
            _ => rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len())),
        };
        let value = value.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">");
        out.push((key, value.replace("&amp;", "&")));
        s = after;
    }
    out
}

/// The tags of an XML text, in order (at most 200 000): comments and
/// declarations are passed over.
fn tags(text: &str) -> Vec<Tag> {
    let mut out = Vec::new();
    let mut rest = text;
    while out.len() < 200_000 {
        let Some(lt) = rest.find('<') else { break };
        rest = &rest[lt + 1..];
        if let Some(r) = rest.strip_prefix("!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        let Some(gt) = rest.find('>') else { break };
        let inner = &rest[..gt];
        rest = &rest[gt + 1..];
        if inner.starts_with(['?', '!']) {
            continue;
        }
        let close = inner.starts_with('/');
        let inner = inner.trim_start_matches('/').trim_end_matches('/');
        let (name, attrs) = inner.split_at(inner.find(char::is_whitespace).unwrap_or(inner.len()));
        out.push(Tag { name: name.to_string(), attrs: pairs(attrs), close });
    }
    out
}

// ---- BMFont ----

/// A BMFont descriptor — text, XML or binary: the face it was made of,
/// the atlas pictures its glyphs are cut from, and each character's
/// place in them.
pub(crate) fn bmfont(doc: Doc, b: &[u8]) -> Option<Doc> {
    let records: Vec<Tag> = if b.starts_with(b"BMF") {
        bmfont_binary(b)?
    } else {
        let text = String::from_utf8_lossy(b);
        if text.trim_start().starts_with('<') {
            tags(&text).into_iter().filter(|t| !t.close).collect()
        } else {
            let line = |l: &str| {
                let (name, rest) = l.trim().split_once(char::is_whitespace)?;
                Some(Tag { name: name.to_string(), attrs: pairs(rest), close: false })
            };
            text.lines().take(2_000_000).filter_map(line).collect()
        }
    };
    let one = |name: &str| records.iter().find(|r| r.name == name);
    let (info, common) = (one("info")?, one("common"));
    let get = |t: Option<&Tag>, k: &str| t.map_or(String::new(), |t| t.get(k).to_string());
    let pages: Vec<&Tag> = records.iter().filter(|r| r.name == "page").collect();
    let chars = records.iter().filter(|r| r.name == "char").count();
    let kernings = records.iter().filter(|r| r.name == "kerning").count();
    let form = if b.starts_with(b"BMF") {
        "binary"
    } else if b.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'<') {
        "XML"
    } else {
        "text"
    };
    let flag = |k: &'static str| if info.get(k) == "1" { k } else { "" };
    let style = [flag("bold"), flag("italic")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    let face = info.get("face").to_string();
    let size = info.get("size").trim_start_matches('-').to_string();
    let summary = [face.clone(), format!("{size} px"), util::counted(chars, "character", "characters")];
    let mut doc = facts(
        doc.summary(summary.into_iter().filter(|s| !s.is_empty() && s != " px").collect::<Vec<_>>().join(" · ")),
        vec![
            ("kind", format!("BMFont descriptor ({form})")),
            ("face", face),
            ("font size", format!("{size} px")),
            ("style", style),
            (
                "character set",
                if info.get("unicode") == "1" { "Unicode".into() } else { info.get("charset").to_string() },
            ),
            ("line height", get(common, "lineHeight")),
            ("baseline", get(common, "base")),
            ("atlas size", format!("{}×{}", get(common, "scaleW"), get(common, "scaleH"))),
            ("pages", pages.len().to_string()),
            ("characters", chars.to_string()),
            ("kerning pairs", kernings.to_string()),
        ],
    );
    for p in pages.iter().take(32) {
        doc = doc.meta(format!("page {}", p.get("id")), p.get("file").to_string());
    }
    doc = doc.note("a descriptor: the glyphs are pictures in the atlas files it names");
    const COLS: [&str; 9] = ["id", "x", "y", "width", "height", "xoffset", "yoffset", "xadvance", "page"];
    let rows = records.iter().filter(|r| r.name == "char").take(ROW_CAP).map(|c| {
        let mut row: Vec<String> = COLS.iter().map(|k| c.get(k).to_string()).collect();
        row.insert(1, c.get("id").parse().map(shown).unwrap_or_default());
        row
    });
    let columns = ["id", "character", "x", "y", "width", "height", "x offset", "y offset", "advance", "page"];
    Some(doc.body(table(&columns, rows.collect(), chars)))
}

/// A binary BMFont's blocks as the records the text form would give.
fn bmfont_binary(b: &[u8]) -> Option<Vec<Tag>> {
    let mut out = Vec::new();
    let tag = |name: &str, attrs: Vec<(&str, String)>| Tag {
        name: name.into(),
        attrs: attrs.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        close: false,
    };
    let mut at = 4;
    while let (Some(&kind), Some(len)) = (b.get(at), u32le(b, at + 1)) {
        let d = b.get(at + 5..)?;
        let d = &d[..d.len().min(len as usize)];
        at = (at + 5).checked_add(len as usize)?;
        let (s16, n16) = (
            |at: usize| u16le(d, at).map_or(0, |v| v as i16).to_string(),
            |at: usize| u16le(d, at).unwrap_or(0).to_string(),
        );
        match kind {
            1 => {
                let bits = d.get(2).copied().unwrap_or(0);
                let flag = |bit: u8| u8::from(bits & bit != 0).to_string();
                out.push(tag(
                    "info",
                    vec![
                        ("face", cstr(d.get(14..).unwrap_or(&[]))),
                        ("size", s16(0)),
                        ("bold", flag(0x10)),
                        ("italic", flag(0x20)),
                        ("unicode", flag(0x40)),
                        ("charset", d.get(3).copied().unwrap_or(0).to_string()),
                    ],
                ));
            }
            2 => out.push(tag(
                "common",
                vec![
                    ("lineHeight", n16(0)),
                    ("base", n16(2)),
                    ("scaleW", n16(4)),
                    ("scaleH", n16(6)),
                    ("pages", n16(8)),
                ],
            )),
            3 => {
                for (i, name) in d.split(|c| *c == 0).filter(|n| !n.is_empty()).take(256).enumerate() {
                    out.push(tag("page", vec![("id", i.to_string()), ("file", cstr(name))]));
                }
            }
            4 => {
                for c in d.as_chunks::<20>().0.iter().take(1 << 20) {
                    let (s, n) = (
                        |at: usize| u16le(c, at).map_or(0, |v| v as i16).to_string(),
                        |at: usize| u16le(c, at).unwrap_or(0).to_string(),
                    );
                    out.push(tag(
                        "char",
                        vec![
                            ("id", u32le(c, 0).unwrap_or(0).to_string()),
                            ("x", n(4)),
                            ("y", n(6)),
                            ("width", n(8)),
                            ("height", n(10)),
                            ("xoffset", s(12)),
                            ("yoffset", s(14)),
                            ("xadvance", s(16)),
                            ("page", c[18].to_string()),
                        ],
                    ));
                }
            }
            5 => out.extend(d.as_chunks::<10>().0.iter().take(1 << 20).map(|_| tag("kerning", vec![]))),
            _ => {}
        }
    }
    Some(out)
}

// ---- FIGlet and TOIlet ----

/// The widest a line of the sample is set before it wraps.
const FIG_WIDTH: usize = 100;

/// A FIGlet or TOIlet font: its header's facts, and a sample — the
/// file's own name, a pangram, the digits — set in it at full width.
pub(crate) fn figlet(doc: Doc, b: &[u8], name: &str) -> Option<Doc> {
    let text = match std::str::from_utf8(b) {
        Ok(t) => t.to_string(),
        // An old font is Latin-1.
        Err(_) => b.iter().map(|c| *c as char).collect(),
    };
    let mut lines = text.lines();
    let head = lines.next()?;
    let mut words = head.split_whitespace();
    let sig = words.next()?;
    let hardblank = sig.strip_prefix("flf2a").or_else(|| sig.strip_prefix("tlf2a"))?.chars().next().unwrap_or('$');
    let nums: Vec<i64> = words.take(8).filter_map(|w| w.parse().ok()).collect();
    let [height, baseline, max, layout, comments, ..] = nums[..] else { return None };
    if !(1..=200).contains(&height) || !(0..=100_000).contains(&comments) {
        return None;
    }
    let height = height as usize;
    let comment: Vec<&str> =
        lines.by_ref().take(comments as usize).map(str::trim).filter(|l| !l.is_empty()).take(3).collect();
    // A character: `height` lines, each ended by an end mark (the last
    // of them by two), which is whatever its last character is.
    let glyph = |lines: &mut std::str::Lines| -> Option<Vec<String>> {
        let mut rows = Vec::with_capacity(height);
        for _ in 0..height {
            let l = lines.next()?.trim_end_matches(['\r', ' ']);
            let mark = l.chars().next_back();
            let row = mark.map_or(l, |m| l.trim_end_matches(m));
            rows.push(row.chars().take(1000).map(|c| if c == hardblank { ' ' } else { c }).collect());
        }
        Some(rows)
    };
    let mut glyphs: Vec<(u32, Vec<String>)> = Vec::new();
    for code in (32..=126).chain([196, 214, 220, 228, 246, 252, 223]) {
        let Some(g) = glyph(&mut lines) else { break };
        glyphs.push((code, g));
    }
    // Then the tagged ones: a line naming the code, then the character.
    while glyphs.len() < 1 << 16 {
        let Some(tag) = lines.next() else { break };
        let word = tag.split_whitespace().next().unwrap_or("");
        let code = match word.strip_prefix("0x").or_else(|| word.strip_prefix("0X")) {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => word.parse().ok(),
        };
        let Some(g) = glyph(&mut lines) else { break };
        glyphs.extend(code.map(|c| (c, g)));
    }
    if glyphs.is_empty() {
        return None;
    }
    let find = |c: char| glyphs.iter().find(|g| g.0 == c as u32).map(|g| &g.1);
    // One block of rows per line of the sample; a word that would pass
    // the width starts the next block.
    let mut out: Vec<String> = Vec::new();
    for sample in [name, "The quick brown fox jumps over the lazy dog", "0123456789"] {
        let mut block = vec![String::new(); height];
        let flush = |block: &mut Vec<String>, out: &mut Vec<String>| {
            if block.iter().any(|r| !r.trim().is_empty()) {
                out.extend(block.iter().map(|r| r.trim_end().to_string()));
                out.push(String::new());
            }
            block.iter_mut().for_each(String::clear);
        };
        for word in sample.split_whitespace().take(64) {
            let cells: Vec<&Vec<String>> = format!("{word} ").chars().take(32).filter_map(find).collect();
            let width: usize = cells.iter().map(|g| g[0].chars().count()).sum();
            if block[0].chars().count() + width > FIG_WIDTH {
                flush(&mut block, &mut out);
            }
            for g in cells {
                for (row, part) in block.iter_mut().zip(g) {
                    row.push_str(part);
                }
            }
        }
        flush(&mut block, &mut out);
    }
    let kind = if sig.starts_with("tlf") { "TOIlet font" } else { "FIGlet font" };
    let doc = facts(
        doc.summary(format!(
            "{kind} · {height} lines high · {}",
            util::counted(glyphs.len(), "character", "characters")
        )),
        vec![
            ("height", format!("{height} lines")),
            ("baseline", format!("line {baseline}")),
            ("widest character", format!("{max} columns")),
            ("characters", glyphs.len().to_string()),
            (
                "layout",
                match layout {
                    ..=-1 => "full width".to_string(),
                    0 => "fitted (characters touch)".to_string(),
                    n => format!("smushed (rules {n})"),
                },
            ),
            (
                "direction",
                match nums.get(5) {
                    Some(1) => "right to left".to_string(),
                    Some(_) => "left to right".to_string(),
                    None => String::new(),
                },
            ),
            ("comment", comment.join(" · ")),
        ],
    )
    .note("the sample is set at full width: the font's own fitting or smushing is not applied");
    let n = out.len();
    Some(doc.body(Body::Text { text: out.join("\n"), lang: None, mono: true, lines: n }))
}

// ---- designspace ----

/// A designspace document: the axes a family varies along, the sources
/// it is built from and the instances it makes, each at its place.
pub(crate) fn designspace(doc: Doc, text: &str) -> Option<Doc> {
    let tags = tags(text);
    let root = tags.iter().find(|t| t.name == "designspace")?;
    let mut nodes: Vec<Node> = Vec::new();
    let (mut axes, mut sources, mut instances, mut rules) = (Vec::new(), 0usize, 0usize, 0usize);
    // The section a tag is in, and the place being read.
    let (mut section, mut place) = ("", Vec::<String>::new());
    let named =
        |t: &Tag, keys: &[&str]| keys.iter().map(|k| t.get(k)).filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" ");
    for t in &tags {
        if nodes.len() >= ROW_CAP {
            break;
        }
        match (t.name.as_str(), t.close) {
            ("axes" | "sources" | "instances" | "rules" | "variable-fonts", false) => {
                section = ["axes", "sources", "instances", "rules", "variable-fonts"]
                    .into_iter()
                    .find(|s| *s == t.name)
                    .unwrap_or("");
                nodes.push(Node::new(0, section, ""));
            }
            ("axes" | "sources" | "instances" | "rules" | "variable-fonts", true) => section = "",
            ("axis", false) if section == "axes" => {
                let range = if t.get("values").is_empty() {
                    format!("{} – {} (default {})", t.get("minimum"), t.get("maximum"), t.get("default"))
                } else {
                    format!("{} (default {})", t.get("values"), t.get("default"))
                };
                axes.push(format!("{} ({})", t.get("name"), t.get("tag")));
                nodes.push(Node::new(1, format!("{} ({})", t.get("name"), t.get("tag")), range));
            }
            ("source", false) if section == "sources" => {
                sources += 1;
                nodes.push(Node::new(1, named(t, &["familyname", "stylename", "name"]), t.get("filename")));
            }
            ("instance", false) if section == "instances" => {
                instances += 1;
                nodes.push(Node::new(1, named(t, &["familyname", "stylename", "name"]), t.get("filename")));
            }
            ("rule", false) if section == "rules" => {
                rules += 1;
                nodes.push(Node::new(1, "rule", t.get("name")));
            }
            ("variable-font", false) if section == "variable-fonts" => {
                nodes.push(Node::new(1, t.get("name"), t.get("filename")))
            }
            ("sub", false) if section == "rules" => {
                nodes.push(Node::new(2, t.get("name"), format!("→ {}", t.get("with"))))
            }
            ("location", false) => place.clear(),
            ("dimension", false) if matches!(section, "sources" | "instances") => {
                place.push(format!("{} {}", t.get("name"), [t.get("xvalue"), t.get("uservalue")].concat()));
            }
            ("location", true) if matches!(section, "sources" | "instances") && !place.is_empty() => {
                nodes.push(Node::new(2, "at", place.join(", ")));
                place.clear();
            }
            _ => {}
        }
    }
    let summary = format!(
        "Designspace · {} · {} · {}",
        util::counted(axes.len(), "axis", "axes"),
        util::counted(sources, "source", "sources"),
        util::counted(instances, "instance", "instances")
    );
    let doc = facts(
        doc.summary(summary),
        vec![
            ("format", root.get("format").to_string()),
            ("axes", axes.join(", ")),
            ("sources", sources.to_string()),
            ("instances", instances.to_string()),
            ("rules", if rules > 0 { rules.to_string() } else { String::new() }),
        ],
    );
    Some(doc.body(Body::Tree { nodes }))
}
