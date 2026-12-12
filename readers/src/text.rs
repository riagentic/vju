//! Text: source code, prose, config, markdown, HTML and everything else
//! a person reads as characters.

use crate::registry;
use crate::schema::{Body, Doc};
use crate::util;
use std::path::Path;

/// How much of a big text file the body reads: enough to fill
/// [`TEXT_CAP`] after decoding in any encoding, so a huge log opens from its
/// head instead of being loaded whole. A file this size or smaller is read
/// whole (and one past the parse cap is still refused by its size).
const BODY_HEAD: usize = crate::schema::TEXT_CAP * 4;

/// Read a text-family file. `format` is what the detector decided.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let size = doc_size(path);
    let bytes = util::head(path, size, BODY_HEAD)?;
    let id = crate::format_of(path, format);
    let named = registry::of_name(&file_name(path));
    let (doc, _) = core(named, &id, path.to_string_lossy().into_owned(), file_name(path), size, &bytes);
    #[cfg_attr(any(test, target_arch = "wasm32", target_os = "android"), allow(unused_mut))]
    let mut doc = doc;

    // A PostScript or EPS page: Ghostscript (when installed) draws it; its
    // source stays one key away (s). Tests never depend on the tool.
    #[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
    if id == "ps"
        && let Some(page) = postscript_page(path, &bytes)
    {
        let label = registry::by_id(&id).map(|f| f.label()).unwrap_or("PostScript");
        doc = doc
            .summary(format!("{label} · first page rendered"))
            .note("the first page, drawn by Ghostscript; s shows its source")
            .body(page);
    }
    Ok(doc)
}

/// Keep the drawn first pages under 64 MB: the oldest go first, never the
/// one just made.
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
const PS_CACHE_MAX: u64 = 64 * 1024 * 1024;

/// The first page of a PostScript/EPS document as a PNG, through
/// Ghostscript, cached by the file's path, size and time. The folder and
/// its copies are kept to their owner, and a planted symlink is never
/// taken for a copy.
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
fn postscript_page(path: &Path, head: &[u8]) -> Option<Body> {
    use std::hash::{Hash, Hasher};
    use std::time::{Duration, Instant};
    // A PostScript program may be any text; EPS/AI is what people preview.
    if !head.starts_with(b"%!PS") && !head.windows(9).take(64).any(|w| w == b"%!PS-Adobe") {
        return None;
    }
    let md = std::fs::metadata(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (std::path::absolute(path).ok()?, md.len(), md.modified().ok()).hash(&mut h);
    let dir = std::env::temp_dir().join("view-ps");
    let out = dir.join(format!("{:016x}.png", h.finish()));
    // A regular file with data in it is a copy; anything else — a planted
    // symlink above all — is made afresh.
    let kept = std::fs::symlink_metadata(&out).map(|m| m.is_file() && m.len() > 0).unwrap_or(false);
    if !kept {
        std::fs::create_dir_all(&dir).ok()?;
        util::private(&dir, true);
        let part = out.with_extension(format!("{}.part.png", std::process::id()));
        // Ghostscript writes the part itself: a file planted at its name is
        // cleared first, so the page is never written through a symlink.
        if let Ok(m) = std::fs::symlink_metadata(&part)
            && !m.is_file()
        {
            let _ = std::fs::remove_file(&part);
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        let budget = Duration::from_secs(15);
        let mut cmd = std::process::Command::new("gs");
        cmd.args(["-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-dEPSCrop", "-sDEVICE=png16m", "-r96"])
            .args(["-dFirstPage=1", "-dLastPage=1"])
            .arg(format!("-sOutputFile={}", part.display()))
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let ok = util::run_with_timeout(cmd, deadline, budget, "gs").map(|s| s.success()).unwrap_or(false);
        if !ok || !part.is_file() {
            // A stopped or failed page leaves nothing behind, whole or half.
            _ = std::fs::remove_file(&part);
            return None;
        }
        std::fs::rename(&part, &out).ok()?;
        util::private(&out, false);
        util::prune_dir(&dir, PS_CACHE_MAX, Some(&out));
    }
    let (width, height) = png_size(&out).unwrap_or((0, 0));
    Some(Body::Image { src: util::file_url(&out.to_string_lossy()), width, height, frames: 1 })
}

/// A PNG's pixel size from its IHDR (the files Ghostscript writes).
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
fn png_size(path: &Path) -> Option<(u32, u32)> {
    let head = crate::detect::read_head(path, 24).ok()?;
    if head.len() < 24 || !head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let width = u32::from_be_bytes([head[16], head[17], head[18], head[19]]);
    let height = u32::from_be_bytes([head[20], head[21], head[22], head[23]]);
    Some((width, height))
}

/// The text reader's own work, for bytes in hand: a path and a name that
/// may be `""` (a page's file has no path), and the name's format when it
/// had an extension. Returns the document and its plain text.
pub fn core(
    named: Option<&registry::Format>,
    id: &str,
    path: String,
    name: String,
    size: u64,
    bytes: &[u8],
) -> (Doc, String) {
    let (decoded, encoding) = util::decode(bytes);
    let text = util::lf(&decoded);
    let (text, cut) = util::cap_text(&text);
    // An extension two languages share: the text says which of them.
    let kin = kin(id, &name, &text);
    let (id, named) = (kin.unwrap_or(id), named.filter(|_| kin.is_none()));
    let fmt = registry::by_id(id).unwrap_or_else(|| registry::by_id("txt").unwrap());
    let lines = text.lines().count();
    let mut doc = fmt
        .for_file(path, name, size)
        .summary(format!("{} · {} · {}", fmt.label(), util::counted(lines, "line", "lines"), encoding))
        .meta("size", util::size(size))
        .meta("encoding", encoding)
        .meta("lines", lines.to_string());
    if cut {
        doc = doc.note("the file is larger than 2 MB: only the first part is shown");
    }
    if bytes.is_empty() {
        doc = doc.note("the file is empty");
    }
    if text.len() > view_doc::highlight::CAP && !matches!(id, "markdown" | "html" | "rtf") {
        doc = doc.note("only the first megabyte is coloured");
    }
    // A file whose name says one text format and whose content is another
    // (a `.py` holding JSON) is still read; the view says so.
    if let Some(named) = named.filter(|n| n.id != id && n.family == registry::Family::Text) {
        doc = doc.note(format!(".{} names {}, the content reads as {}", named.exts[0], named.label(), fmt.label()));
    }
    let (text, summary) = match id {
        "rtf" => {
            let plain = rtf_plain(&text);
            let words = plain.split_whitespace().count();
            (plain, format!("{} · {}", fmt.label(), util::counted(words, "word", "words")))
        }
        _ => (text, format!("{} · {} · {}", fmt.label(), util::counted(lines, "line", "lines"), encoding)),
    };
    doc = doc.summary(summary);
    if id == "ps" {
        doc = postscript_meta(doc, &text);
    }
    if id == "eml" {
        doc = mail_meta(doc, &text, fmt.label());
    }
    // A man page reads as its page; its source stays one key away (s).
    let page = (id == "roff").then(|| crate::text_roff::markdown(&text)).flatten();
    if page.is_some() {
        doc = doc.note("a man page, rendered; s shows its source");
    }
    let body = match id {
        "roff" if page.is_some() => Body::Markdown { source: page.unwrap_or_default() },
        "markdown" => Body::Markdown { source: text.clone() },
        "html" => Body::Html { html: text.clone() },
        "rtf" => {
            let lines = text.lines().count();
            Body::Text { text: text.clone(), lang: None, mono: false, lines }
        }
        // The format is the language the window colours the text as
        // (`view_doc::highlight`).
        _ => Body::Text { text: text.clone(), lang: Some(fmt.id.into()), mono: true, lines },
    };
    (doc.body(body), text)
}

/// The language of a file whose extension two languages share, when the
/// text is the other one's: `.m` is Objective-C's and MATLAB's, `.pl`
/// Perl's and Prolog's, `.v` Verilog's, Coq's and V's, `.cls` Visual
/// Basic's and LaTeX's, `.pp` Puppet's and Free Pascal's. Only lines that one of them alone writes decide;
/// `None` leaves the format as it was named.
fn kin(id: &str, name: &str, text: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
    let lines = || text.lines().take(400).map(str::trim_start);
    let any = |leads: &[&str]| lines().any(|l| leads.iter().any(|lead| l.starts_with(lead)));
    match (id, ext.as_str()) {
        ("objc", "m") => (!any(&["#import", "#include", "@interface", "@implementation", "@end", "//", "/*"])
            && any(&["function ", "function[", "classdef ", "%"]))
        .then_some("matlab"),
        ("perl", "pl") => (!any(&["use ", "my ", "sub ", "package ", "#!", "$", "print "])
            && lines().any(|l| l.contains(":-") && l.ends_with(['.', ','])))
        .then_some("prolog"),
        ("verilog", "v") if any(&["endmodule", "`timescale", "`include"]) => None,
        ("verilog", "v") if any(&["Require ", "Theorem ", "Lemma ", "Definition ", "Inductive ", "Fixpoint "]) => {
            Some("coq")
        }
        ("verilog", "v") => any(&["fn ", "module main", "import "]).then_some("vlang"),
        // Free Pascal's units share `.pp` with Puppet's manifests.
        ("puppet", "pp") => {
            let low = text.get(..text.len().min(4096)).unwrap_or_default().to_ascii_lowercase();
            ["program ", "unit ", "library ", "{$", "uses "]
                .iter()
                .any(|l| low.trim_start().starts_with(l))
                .then_some("pascal")
        }
        ("vb", "cls") => any(&["\\NeedsTeXFormat", "\\ProvidesClass", "\\LoadClass"]).then_some("tex"),
        _ => None,
    }
}

/// An email's own header: who, to whom, about what, when — each with
/// its encoded words (`=?utf-8?B?…?=`) read; a mailbox says how many
/// messages it holds. The message itself stays as it was written.
fn mail_meta(mut doc: Doc, text: &str, label: &str) -> Doc {
    // A mailbox's messages each begin `From ` at a line's start.
    let messages = text.lines().filter(|l| l.starts_with("From ")).count();
    if messages > 1 {
        doc = doc.meta("messages", messages.to_string());
    }
    // The first header block, its folded lines joined.
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in text.lines().skip(usize::from(text.starts_with("From "))).take(500) {
        if line.is_empty() {
            break;
        }
        match (line.starts_with([' ', '\t']), fields.last_mut()) {
            (true, Some((_, value))) => value.push_str(&format!(" {}", line.trim())),
            _ => fields.extend(line.split_once(':').map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string()))),
        }
    }
    let field = |name: &str| fields.iter().find(|(k, _)| k == name).map(|(_, v)| mail_words(v));
    for (name, key) in [("from", "from"), ("to", "to"), ("cc", "cc"), ("subject", "subject"), ("date", "date")] {
        if let Some(v) = field(name).filter(|v| !v.is_empty()) {
            doc = doc.meta(key, v);
        }
    }
    match (messages > 1, field("subject").filter(|s| !s.is_empty())) {
        (true, _) => doc.summary(format!("{label} · {messages} messages")),
        (false, Some(subject)) => doc.summary(format!("{label} · {subject}")),
        _ => doc,
    }
}

/// A header value with its encoded words read: `=?charset?B?base64?=`
/// and `=?charset?Q?quoted=20printable?=`, in UTF-8 or Latin-1. A word in
/// a charset this reader does not know stays as it is written.
fn mail_words(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("=?") {
        let mut parts = rest[start + 2..].splitn(3, '?');
        let (Some(charset), Some(kind), Some(tail)) = (parts.next(), parts.next(), parts.next()) else { break };
        let Some(end) = tail.find("?=") else { break };
        let bytes = match kind {
            "B" | "b" => util::unbase64(&tail[..end]),
            "Q" | "q" => Some(quoted(&tail[..end].replace('_', " "))),
            _ => None,
        };
        let word = bytes.and_then(|b| match charset.to_ascii_lowercase().as_str() {
            "utf-8" | "utf8" | "us-ascii" => Some(String::from_utf8_lossy(&b).into_owned()),
            "iso-8859-1" | "latin1" | "windows-1252" => Some(b.iter().map(|c| *c as char).collect()),
            _ => None,
        });
        // Only white space between two encoded words is not text.
        let before = &rest[..start];
        if !(before.trim().is_empty() && !out.is_empty()) {
            out.push_str(before);
        }
        // The whole word: `=?`, its charset, its kind, its text, `?=`.
        let whole = charset.len() + kind.len() + end + 6;
        match word {
            Some(word) => out.push_str(&word),
            None => out.push_str(&rest[start..start + whole]),
        }
        rest = &rest[start + whole..];
    }
    out.push_str(rest);
    out
}

/// Quoted-printable bytes: `=C3=A9` is two bytes, the rest are themselves.
fn quoted(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut at = 0;
    while at < b.len() {
        let hex = (b[at] == b'=').then(|| s.get(at + 1..at + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[at]));
        at += if hex.is_some() { 3 } else { 1 };
    }
    out
}

/// The header lines of a PostScript document (EPS and AI included): what
/// the file itself says it is.
fn postscript_meta(mut doc: Doc, text: &str) -> Doc {
    let wanted =
        ["Title", "Creator", "CreationDate", "BoundingBox", "Pages", "LanguageLevel", "DocumentNeededResources"];
    for line in text.lines().take(400) {
        let Some(rest) = line.strip_prefix("%%") else { continue };
        let Some((key, value)) = rest.split_once(':') else { continue };
        if wanted.contains(&key.trim()) && !value.trim().is_empty() {
            doc = doc.meta(key.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    doc
}

/// One Windows-1252 byte as its character.
fn cp1252_byte(b: u8) -> char {
    match b {
        0x80 => '€',
        0x82 => '‚',
        0x83 => 'ƒ',
        0x84 => '„',
        0x85 => '…',
        0x86 => '†',
        0x87 => '‡',
        0x88 => 'ˆ',
        0x89 => '‰',
        0x8A => 'Š',
        0x8B => '‹',
        0x8C => 'Œ',
        0x8E => 'Ž',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0x98 => '˜',
        0x99 => '™',
        0x9A => 'š',
        0x9B => '›',
        0x9C => 'œ',
        0x9E => 'ž',
        0x9F => 'Ÿ',
        _ => b as char,
    }
}

/// RTF's text without its formatting: groups that are no text (fonts,
/// colours, the generator) dropped, `\par` and `\line` as line breaks,
/// `\uN` and `\'hh` decoded.
fn rtf_plain(s: &str) -> String {
    let mut out = String::new();
    let mut charset = Vec::new();
    let mut skip = false;
    let mut depth = 0usize;
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                depth += 1;
                // A destination (`{\*\generator`, `{\fonttbl`) is no text.
                let rest = &s[i + 1..];
                let name = rest.trim_start_matches('\\').split(['\\', '{', '}', ' ', ';']).next().unwrap_or("");
                if rest.starts_with("\\*")
                    || matches!(
                        name,
                        "fonttbl"
                            | "colortbl"
                            | "stylesheet"
                            | "info"
                            | "pict"
                            | "header"
                            | "footer"
                            | "footnote"
                            | "object"
                            | "theme"
                            | "listtable"
                            | "listoverridetable"
                            | "rsidtbl"
                            | "generator"
                    )
                {
                    charset.push(skip);
                    skip = true;
                } else {
                    charset.push(skip);
                }
                i += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                skip = charset.pop().unwrap_or(false);
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&c) = bytes.get(i) else { break };
                match c {
                    b'\'' => {
                        // \'hh: one byte in the document's code page.
                        if let Some(hex) = bytes.get(i + 1..i + 3)
                            && let Ok(v) = u8::from_str_radix(&String::from_utf8_lossy(hex), 16)
                            && !skip
                        {
                            out.push(cp1252_byte(v));
                        }
                        i += 3;
                    }
                    b'*' => i += 1,
                    b'\\' | b'{' | b'}' => {
                        if !skip {
                            out.push(c as char);
                        }
                        i += 1;
                    }
                    b'~' => {
                        if !skip {
                            out.push(' ');
                        }
                        i += 1;
                    }
                    c if c.is_ascii_alphabetic() => {
                        let start = i;
                        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                            i += 1;
                        }
                        let word = &s[start..i];
                        let mut param = String::new();
                        if bytes.get(i) == Some(&b'-') {
                            param.push('-');
                            i += 1;
                        }
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            param.push(bytes[i] as char);
                            i += 1;
                        }
                        if word == "u" {
                            let n: i64 = param.parse().unwrap_or(0);
                            let n = if n < 0 { n + 65536 } else { n };
                            if let Some(c) = char::from_u32(n as u32)
                                && !skip
                            {
                                out.push(c);
                            }
                            // The fallback after \uN is not text: `\'hh`, `?`,
                            // or one character.
                            if bytes.get(i) == Some(&b'\\') && bytes.get(i + 1) == Some(&b'\'') {
                                i += 4;
                            } else if matches!(bytes.get(i), Some(b'?') | Some(b' ')) {
                                i += 1;
                            }
                        } else if !skip {
                            match word {
                                "par" | "line" => out.push('\n'),
                                "tab" => out.push('\t'),
                                "emdash" => out.push('—'),
                                "endash" => out.push('–'),
                                "lquote" => out.push('‘'),
                                "rquote" => out.push('’'),
                                "ldblquote" => out.push('“'),
                                "rdblquote" => out.push('”'),
                                "bullet" => out.push('•'),
                                _ => {}
                            }
                        }
                        // A single space after a control word is its
                        // delimiter; after \uN's fallback it is text.
                        if word != "u" && bytes.get(i) == Some(&b' ') {
                            i += 1;
                        }
                    }
                    _ => {
                        i += 1;
                    }
                }
            }
            b'\r' | b'\n' => i += 1,
            b => {
                if !skip {
                    out.push(b as char);
                }
                i += 1;
            }
        }
    }
    let text = out.replace("\n\n\n", "\n\n");
    text.trim().to_string()
}

fn doc_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_email_says_who_and_what() {
        assert_eq!(mail_words("=?UTF-8?B?SMOpbGxv?= there"), "Héllo there");
        assert_eq!(mail_words("=?iso-8859-1?Q?caf=E9_au?= =?utf-8?q?_lait?="), "café au lait");
        assert_eq!(mail_words("Re: =?x-odd?B?AAAA?= plain =? cut"), "Re: =?x-odd?B?AAAA?= plain =? cut");
        let mail = b"From: Ada <ada@example.org>\nSubject: =?UTF-8?B?SMOpbGxv?=\n and more\nTo: bob@example.org\n\nSubject: not a header\n";
        let p = temp("a.eml", mail);
        let doc = read(&p, Some("eml")).unwrap();
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
        assert_eq!((meta("from"), meta("subject")), (Some("Ada <ada@example.org>"), Some("Héllo and more")));
        assert_eq!(doc.summary, "Email message · Héllo and more");
        let mbox =
            b"From a@x Mon Jan  1 2026\nSubject: one\n\nbody\n\nFrom b@x Mon Jan  1 2026\nSubject: two\n\nbody\n";
        let p = temp("a.mbox", mbox);
        assert_eq!(read(&p, Some("eml")).unwrap().summary, "Email message · 2 messages");
    }

    /// A man page is rendered; a `.1` that is no page stays text.
    #[test]
    fn a_man_page_is_rendered_and_other_text_is_not() {
        let p = temp("ls.1", b".TH LS 1\n.SH NAME\nls \\- list\n");
        let doc = read(&p, Some("roff")).unwrap();
        assert!(matches!(doc.body, Body::Markdown { ref source } if source.starts_with("# LS(1)")), "{:?}", doc.body);
        assert!(doc.notes.iter().any(|n| n.contains("rendered")), "{:?}", doc.notes);
        let p = temp("app.log.1", b"rotated log line\n");
        assert!(matches!(read(&p, Some("roff")).unwrap().body, Body::Text { .. }));
    }

    /// An extension two languages share opens as the one its text is.
    #[test]
    fn a_shared_extension_reads_as_the_language_its_text_is() {
        for (name, asked, text, want) in [
            ("a.m", "objc", "% area\nfunction y = f(x)\n  y = x';\nend\n", "matlab"),
            ("a.m", "objc", "#import <Foundation/Foundation.h>\n@interface A\n@end\n", "objc"),
            ("a.pl", "perl", "parent(X, Y) :- father(X, Y).\n", "prolog"),
            ("a.pl", "perl", "use strict;\nmy $x = 1;\n", "perl"),
            ("a.v", "verilog", "module m;\nendmodule\n", "verilog"),
            ("a.v", "verilog", "Require Import Arith.\nTheorem t : True.\n", "coq"),
            ("a.v", "verilog", "module main\nfn main() {}\n", "vlang"),
            ("a.cls", "vb", "\\NeedsTeXFormat{LaTeX2e}\n\\ProvidesClass{x}\n", "tex"),
            ("a.cls", "vb", "VERSION 1.0 CLASS\nOption Explicit\n", "vb"),
            ("a.pp", "puppet", "unit a;\ninterface\n", "pascal"),
            ("a.pp", "puppet", "class a { file { '/x': ensure => present } }\n", "puppet"),
        ] {
            let named = registry::of_name(name);
            let (doc, _) = core(named, asked, String::new(), name.into(), text.len() as u64, text.as_bytes());
            assert_eq!(doc.format, want, "{name}: {text}");
            assert!(doc.notes.is_empty(), "{name}: {:?}", doc.notes);
            assert!(matches!(doc.body, Body::Text { ref lang, .. } if lang.as_deref() == Some(want)), "{name}");
        }
    }

    fn temp(name: &str, bytes: &[u8]) -> crate::scratch::File {
        crate::scratch::file(name, bytes)
    }

    #[test]
    fn markdown_keeps_its_source() {
        let p = temp("n.md", b"# Title\n\nBody.\n");
        let doc = read(&p, Some("markdown")).unwrap();
        assert!(matches!(doc.body, Body::Markdown { ref source } if source.contains("# Title")));
        assert_eq!(doc.format, "markdown");
        assert!(doc.summary.contains("3 lines"), "{}", doc.summary);
    }

    #[test]
    fn html_is_handed_over_whole() {
        let p = temp("p.html", b"<!doctype html><h1>Hi</h1>");
        let doc = read(&p, Some("html")).unwrap();
        assert!(matches!(doc.body, Body::Html { ref html } if html.contains("<h1>")));
    }

    #[test]
    fn a_lying_name_is_noted_not_refused() {
        let p = temp("code.py", b"{\"not\": \"python\"}");
        let doc = read(&p, Some("json")).unwrap();
        assert!(doc.notes.iter().any(|n| n.contains("names")), "{:?}", doc.notes);
    }

    #[test]
    fn crlf_files_read_as_lf() {
        let p = temp("c.txt", b"a\r\nb\r\n");
        let doc = read(&p, Some("txt")).unwrap();
        assert!(matches!(doc.body, Body::Text { ref text, .. } if text == "a\nb\n"));
    }

    /// A file far bigger than the body's head still opens from its head: its
    /// true size is reported, only the first part is shown, and it says so.
    #[test]
    fn a_big_text_file_opens_from_its_head() {
        let line = "the quick brown fox jumps over the lazy dog\n";
        let mut big = String::with_capacity(9 * 1024 * 1024);
        while big.len() < 9 * 1024 * 1024 {
            big.push_str(line);
        }
        let p = temp("big.txt", big.as_bytes());
        let size = std::fs::metadata(&*p).unwrap().len();
        let doc = read(&p, Some("txt")).unwrap();
        assert_eq!(doc.size, size, "the file's true size is reported");
        let Body::Text { text, .. } = doc.body else { panic!("{:?}", doc.body) };
        assert!(text.len() <= crate::schema::TEXT_CAP, "only the head is shown");
        assert!(doc.notes.iter().any(|n| n.contains("larger than 2 MB")), "{:?}", doc.notes);
        assert!(doc.meta.iter().any(|m| m.k == "encoding" && m.v == "UTF-8"), "{:?}", doc.meta);
    }

    /// The head can end mid-character; trimming that tail keeps the file
    /// reading as UTF-8 instead of falling back to 8-bit.
    #[test]
    fn a_cut_character_at_the_head_does_not_make_the_file_eight_bit() {
        let mut big = vec![b'a'; super::BODY_HEAD - 1];
        big.extend_from_slice("é".as_bytes()); // straddles the head's end
        big.extend_from_slice(&[b'b'; 1024]);
        let p = temp("split.txt", &big);
        let doc = read(&p, Some("txt")).unwrap();
        assert!(
            doc.meta.iter().any(|m| m.k == "encoding" && m.v == "UTF-8"),
            "the split tail is trimmed, so the encoding stays UTF-8: {:?}",
            doc.meta
        );
    }

    /// A file past the parse cap is still refused by its size, as before.
    #[test]
    fn a_file_past_the_parse_cap_is_still_refused() {
        let dir = std::env::temp_dir().join(format!("view-text-huge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("big.txt");
        std::fs::write(&p, "a\n".repeat(512 * 1024)).unwrap();
        std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_len(crate::PARSE_CAP + 1).unwrap();
        let err = read(&p, Some("txt")).unwrap_err();
        assert!(err.contains("too big"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
