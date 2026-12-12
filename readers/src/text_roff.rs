//! A man page as Markdown: the `man(7)` macros a page is written with
//! (`.TH`, `.SH`, `.TP`, `.B`…) and roff's escapes (`\fB`, `\-`,
//! `\(bu`) read into headings, paragraphs, lists and literal blocks.
//! Best effort: a macro this does not know is passed by, and a page in
//! another macro set (`mdoc`) is left as its source.

/// A font a run of text is set in.
#[derive(Clone, Copy, PartialEq)]
enum Font {
    Roman,
    Bold,
    Italic,
}

/// The page as Markdown, when it is written with the man macros.
pub fn markdown(text: &str) -> Option<String> {
    let man = |l: &str| l.starts_with(".TH ") || l.starts_with(".SH ");
    if !text.lines().take(400).any(man) {
        return None;
    }
    let mut out = String::new();
    // The paragraph being gathered; what a list item starts with.
    let mut para = String::new();
    let (mut literal, mut tag_next, mut skip) = (false, false, false);
    let flush = |out: &mut String, para: &mut String| {
        if !para.trim().is_empty() {
            out.push_str(para.trim_end());
            out.push_str("\n\n");
        }
        para.clear();
    };
    // Text for the page: a list item's tag after `.TP`, else more of the paragraph.
    let say = |out: &mut String, para: &mut String, tag_next: &mut bool, piece: String| {
        if std::mem::take(tag_next) {
            flush(out, para);
            *para = format!("- {piece} — ");
        } else if !piece.is_empty() {
            if !para.is_empty() && !para.ends_with([' ', '\n']) {
                para.push(' ');
            }
            para.push_str(&piece);
        }
    };
    for line in text.lines() {
        // A macro's definition is no text: skipped to its `..`.
        if skip {
            skip = line != "..";
            continue;
        }
        let Some(request) = line.strip_prefix(['.', '\'']) else {
            if literal {
                out.push_str(&plain(line));
                out.push('\n');
            } else if line.trim().is_empty() {
                flush(&mut out, &mut para);
            } else {
                say(&mut out, &mut para, &mut tag_next, inline(line.trim_start()));
            }
            continue;
        };
        let request = request.trim_start();
        let (name, rest) = request.split_once([' ', '\t']).unwrap_or((request, ""));
        let args = arguments(rest);
        match name {
            _ if name.starts_with("\\\"") => {}
            "TH" => {
                let (title, section) = (args.first().map_or("", String::as_str), args.get(1));
                out.push_str(&format!(
                    "# {}{}\n\n",
                    plain(title),
                    section.map(|s| format!("({s})")).unwrap_or_default()
                ));
            }
            "SH" | "SS" => {
                flush(&mut out, &mut para);
                tag_next = false;
                out.push_str(&format!("{} {}\n\n", if name == "SH" { "##" } else { "###" }, plain(&args.join(" "))));
            }
            "PP" | "P" | "LP" | "sp" | "br" | "RS" | "RE" => flush(&mut out, &mut para),
            "TP" | "TQ" => {
                flush(&mut out, &mut para);
                tag_next = true;
            }
            "IP" => {
                flush(&mut out, &mut para);
                let tag = args.first().map_or("", String::as_str);
                let bullet = matches!(plain(tag).trim(), "" | "•" | "*" | "-" | "o" | "·");
                para = if bullet { "- ".into() } else { format!("- {} — ", inline(tag)) };
            }
            "B" | "I" | "SM" | "SB" => {
                let font = if name == "I" { Font::Italic } else { Font::Bold };
                say(&mut out, &mut para, &mut tag_next, set(font, &plain(&args.join(" "))));
            }
            "BR" | "RB" | "BI" | "IB" | "IR" | "RI" => {
                let fonts: Vec<Font> = name
                    .chars()
                    .map(|c| match c {
                        'B' => Font::Bold,
                        'I' => Font::Italic,
                        _ => Font::Roman,
                    })
                    .collect();
                let piece: String = args.iter().enumerate().map(|(i, a)| set(fonts[i % 2], &plain(a))).collect();
                say(&mut out, &mut para, &mut tag_next, piece);
            }
            "UR" | "MT" => say(&mut out, &mut para, &mut tag_next, plain(&args.join(" "))),
            "nf" | "EX" if !literal => {
                flush(&mut out, &mut para);
                literal = true;
                out.push_str("```\n");
            }
            "fi" | "EE" if literal => {
                literal = false;
                out.push_str("```\n\n");
            }
            "de" | "ig" => skip = true,
            _ => {}
        }
    }
    if literal {
        out.push_str("```\n");
    }
    flush(&mut out, &mut para);
    Some(out)
}

/// A request's arguments: words, or `"quoted words"` with `""` a quote.
fn arguments(rest: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut chars = rest.trim().chars().peekable();
    while let Some(&c) = chars.peek() {
        let mut arg = String::new();
        if c == '"' {
            chars.next();
            while let Some(c) = chars.next() {
                match c {
                    '"' if chars.peek() == Some(&'"') => {
                        chars.next();
                        arg.push('"');
                    }
                    '"' => break,
                    c => arg.push(c),
                }
            }
        } else {
            while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                arg.push(c);
                // An escaped space stays in the word.
                if c == '\\'
                    && let Some(next) = chars.next()
                {
                    arg.push(next);
                }
            }
        }
        args.push(arg);
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
    }
    args
}

/// A special character by its roff name (`\(bu`, `\[em]`).
fn named(name: &str) -> &'static str {
    match name {
        "bu" => "•",
        "em" => "—",
        "en" => "–",
        "hy" | "mi" => "-",
        "co" => "©",
        "rg" => "®",
        "tm" => "™",
        "aq" | "cq" | "oq" => "'",
        "dq" => "\"",
        "lq" => "“",
        "rq" => "”",
        "ha" => "^",
        "ti" => "~",
        "rs" => "\\",
        "ga" => "`",
        "aa" => "´",
        "pc" => "·",
        "de" => "°",
        "mu" => "×",
        "+-" => "±",
        "->" => "→",
        "<-" => "←",
        "<=" => "≤",
        ">=" => "≥",
        "!=" => "≠",
        "sc" => "§",
        "dg" => "†",
        "lB" => "[",
        "rB" => "]",
        _ => "",
    }
}

/// A line's text in the runs of its fonts, every escape read.
fn runs(line: &str) -> Vec<(Font, String)> {
    let mut runs = vec![(Font::Roman, String::new())];
    let mut chars = line.chars().peekable();
    // A name after an escape: one character, `(xx`, or `[name]`.
    let name = |chars: &mut std::iter::Peekable<std::str::Chars<'_>>| -> String {
        match chars.next() {
            Some('(') => chars.by_ref().take(2).collect(),
            Some('[') => chars.by_ref().take_while(|c| *c != ']').take(32).collect(),
            Some(c) => c.to_string(),
            None => String::new(),
        }
    };
    while let Some(c) = chars.next() {
        let text = &mut runs.last_mut().expect("a run is always open").1;
        if c != '\\' {
            text.push(c);
            continue;
        }
        match chars.next() {
            Some('f') => {
                let font = match name(&mut chars).as_str() {
                    "B" | "3" | "CB" => Font::Bold,
                    "I" | "2" | "CI" => Font::Italic,
                    _ => Font::Roman,
                };
                runs.push((font, String::new()));
            }
            Some('(') => text.push_str(named(&chars.by_ref().take(2).collect::<String>())),
            Some('[') => text.push_str(named(&chars.by_ref().take_while(|c| *c != ']').take(32).collect::<String>())),
            // A string (`\*(lq`): the quotes pages define; any other is dropped.
            Some('*') => text.push_str(match name(&mut chars).as_str() {
                "lq" => "“",
                "rq" => "”",
                "R" => "®",
                "Tm" => "™",
                _ => "",
            }),
            Some('-') => text.push('-'),
            Some('e') | Some('\\') => text.push('\\'),
            Some(' ') | Some('~') | Some('0') => text.push(' '),
            Some('"') => break,
            Some('&') | Some('|') | Some('^') | Some('%') | Some(':') | Some('/') | Some(',') | Some('c') => {}
            // A size change and its amount: `\s-1`, `\s0`.
            Some('s') => {
                chars.next_if(|c| matches!(c, '+' | '-'));
                chars.next_if(char::is_ascii_digit);
            }
            Some(c) => text.push(c),
            None => {}
        }
    }
    runs
}

/// A line's text alone: no font, every escape read.
fn plain(line: &str) -> String {
    runs(line).into_iter().map(|(_, text)| text).collect()
}

/// Text set in a font, as Markdown. The page's Markdown knows no
/// escape, so a word that holds one of its marks (`size_t`, `*.c`) is
/// shown as code, where marks are literal.
fn set(font: Font, text: &str) -> String {
    let text = text.replace('`', "'").replace("](", "] (");
    let core = text.trim();
    if core.is_empty() {
        return text;
    }
    let (lead, tail) = (&text[..text.len() - text.trim_start().len()], &text[text.trim_end().len()..]);
    let marked = |s: &str| s.contains(['*', '_']);
    let body = match font {
        Font::Roman => core
            .split(' ')
            .map(|w| if marked(w) { format!("`{w}`") } else { w.to_string() })
            .collect::<Vec<_>>()
            .join(" "),
        _ if marked(core) => format!("`{core}`"),
        Font::Bold => format!("**{core}**"),
        Font::Italic => format!("*{core}*"),
    };
    format!("{lead}{body}{tail}")
}

/// A line of the page as Markdown: its fonts as bold and italic.
fn inline(line: &str) -> String {
    runs(line).into_iter().map(|(font, text)| set(font, &text)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_man_page_reads_as_headings_paragraphs_lists_and_code() {
        let page = ".\\\" a comment\n.TH LS 1 \"2024-01-01\" \"GNU\"\n.SH NAME\nls \\- list directory contents\n\
                    .SH SYNOPSIS\n.B ls\n[\\fIOPTION\\fR]... [\\fIFILE\\fR]...\n.SH OPTIONS\n.TP\n\\fB\\-a\\fR, \\fB\\-\\-all\\fR\n\
                    do not ignore entries starting with .\n.TP\n.B \\-l\nuse a long listing format\n.IP \\(bu 2\na bullet\n\
                    .PP\nSee\n.BR size_t (3),\n.IR file ,\nand *.c files.\n.nf\n$ ls \\-l\n  total 0\n.fi\n.de XX\nhidden\n..\nEnd.\n";
        let md = markdown(page).unwrap();
        assert_eq!(
            md,
            "# LS(1)\n\n## NAME\n\nls - list directory contents\n\n## SYNOPSIS\n\n**ls** [*OPTION*]... [*FILE*]...\n\n\
             ## OPTIONS\n\n- **-a**, **--all** — do not ignore entries starting with .\n\n\
             - **-l** — use a long listing format\n\n- a bullet\n\n\
             See `size_t`(3), *file*, and `*.c` files.\n\n```\n$ ls -l\n  total 0\n```\n\nEnd.\n\n"
        );
    }

    #[test]
    fn what_is_no_man_page_is_left_as_it_is() {
        assert_eq!(markdown("plain words\n.. and dots\n"), None);
        assert_eq!(markdown(".Dd June 1, 2024\n.Dt LS 1\n.Sh NAME\n"), None, "mdoc is another macro set");
    }

    /// Any bytes after any request: nothing panics, nothing loops.
    #[test]
    fn hostile_pages_are_read_whole() {
        for tail in ["\\", "\\f", "\\(", "\\[", "\\*", "\\*(", "\\s", "\"", "\"a", "\\fB\\fI\\", "é\\(é", ".TP", ".de"]
        {
            let page =
                format!(".TH X 1\n.SH A\n{tail}\n.B {tail}\n.BR {tail} {tail}\n.IP {tail}\n.TP\n{tail}\n.nf\n{tail}");
            assert!(markdown(&page).is_some(), "{tail}");
        }
    }
}
