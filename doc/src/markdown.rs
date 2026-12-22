//! Markdown as the page the window shows: GitHub's flavour (tables, task
//! lists, strikethrough, footnotes), its code coloured. Safe by its making:
//! every tag in the answer is written here or by the parser's own writer,
//! what the file holds is escaped, and raw HTML in it stays words.

use crate::highlight;
use crate::source::percent_decode;
use pulldown_cmark::{CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd, html};
use std::collections::HashMap;

/// `source` as HTML. `place` says where a picture the file names by its
/// path is served; one it cannot place shows its description alone.
pub fn page(source: &str, place: impl Fn(&str) -> Option<String>) -> String {
    let (front, source) = front_matter(source);
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES;
    let events: Vec<Event> = Parser::new_ext(source, options).collect();
    let mut out = front.map(|yaml| code(yaml, "yaml")).unwrap_or_default();
    html::push_html(&mut out, shown(events, place).into_iter());
    out
}

/// The parser's events with what the window decides itself: headings a
/// link can name, coloured code, checked targets, HTML as words.
fn shown<'a>(events: Vec<Event<'a>>, place: impl Fn(&str) -> Option<String>) -> Vec<Event<'a>> {
    let mut out = Vec::with_capacity(events.len());
    let mut ids = HashMap::new();
    // The code block being read, the HTML block, whether each open picture
    // is shown.
    let mut block: Option<(String, String)> = None;
    let mut raw: Option<String> = None;
    let mut pictures: Vec<bool> = Vec::new();
    for (i, event) in events.iter().enumerate() {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info.split([' ', ',', '{']).next().unwrap_or(""),
                    CodeBlockKind::Indented => "",
                };
                block = Some((lang.to_string(), String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                let (lang, text) = block.take().unwrap_or_default();
                out.push(Event::Html(code(&text, &lang).into()));
            }
            Event::Text(text) if block.is_some() => {
                block.as_mut().expect("a code block is open").1.push_str(text);
            }
            Event::Start(Tag::HtmlBlock) => raw = Some(String::new()),
            Event::Html(text) if raw.is_some() => raw.as_mut().expect("an HTML block is open").push_str(text),
            Event::End(TagEnd::HtmlBlock) => {
                let text = raw.take().unwrap_or_default();
                if !is_comment(&text) {
                    let words = highlight::inline(text.trim_end(), "txt");
                    out.push(Event::Html(format!("<p class=\"raw\">{words}</p>\n").into()));
                }
            }
            Event::Html(text) | Event::InlineHtml(text) => {
                if matches!(text.to_ascii_lowercase().as_str(), "<br>" | "<br/>" | "<br />") {
                    out.push(Event::HardBreak);
                } else if !is_comment(text) {
                    out.push(Event::Text(text.clone()));
                }
            }
            Event::Start(Tag::Heading { level, .. }) => out.push(Event::Start(Tag::Heading {
                level: *level,
                id: Some(anchor(&words(&events[i + 1..]), &mut ids).into()),
                classes: Vec::new(),
                attrs: Vec::new(),
            })),
            Event::TaskListMarker(done) => {
                let (checked, said) = if *done { (" checked", "done") } else { ("", "to do") };
                let input = format!("<input type=\"checkbox\" disabled{checked} aria-label=\"{said}\"> ");
                out.push(Event::InlineHtml(input.into()));
            }
            // A picture's description is words: no link inside it.
            Event::Start(Tag::Link { .. }) | Event::End(TagEnd::Link) if !pictures.is_empty() => {}
            Event::Start(Tag::Link { dest_url, .. }) => out.push(Event::InlineHtml(link(dest_url).into())),
            Event::End(TagEnd::Link) => out.push(Event::InlineHtml("</a>".into())),
            Event::Start(Tag::Image { link_type, dest_url, title, id }) => {
                let src = if is_web(dest_url) || starts(dest_url, "data:image/") {
                    Some(dest_url.to_string())
                } else {
                    (!has_scheme(dest_url)).then(|| place(dest_url)).flatten()
                };
                pictures.push(src.is_some());
                if let Some(src) = src {
                    let (link_type, dest_url) = (*link_type, CowStr::from(src));
                    out.push(Event::Start(Tag::Image { link_type, dest_url, title: title.clone(), id: id.clone() }));
                }
            }
            Event::End(TagEnd::Image) => {
                if pictures.pop() == Some(true) {
                    out.push(event.clone());
                }
            }
            _ => out.push(event.clone()),
        }
    }
    out
}

/// A document's leading `---` block (its title and date, as YAML), and
/// the rest.
fn front_matter(source: &str) -> (Option<&str>, &str) {
    let split = || {
        let body = source.strip_prefix("---\n").filter(|b| !b.starts_with('\n'))?;
        let end = body.find("\n---\n")?;
        Some((&body[..end + 1], &body[end + 5..]))
    };
    split().map_or((None, source), |(yaml, rest)| (Some(yaml), rest))
}

/// A block of code, coloured when its language has a grammar.
fn code(text: &str, lang: &str) -> String {
    format!("<pre><code class=\"code\">{}</code></pre>\n", highlight::inline(text, lang))
}

/// A link's opening tag. The web opens outside, a `#section` is on this
/// page; another file, or a scheme that could run something, is no link
/// but says its target.
fn link(target: &str) -> String {
    let safe = highlight::inline(target, "txt").replace('"', "&quot;");
    match target.strip_prefix('#') {
        Some(section) => {
            format!(
                "<a href=\"#{}\">",
                highlight::inline(&slug(&percent_decode(section)), "txt").replace('"', "&quot;")
            )
        }
        None if is_web(target) || starts(target, "mailto:") => {
            format!("<a href=\"{safe}\" title=\"{safe}\" target=\"_blank\" rel=\"noopener noreferrer\">")
        }
        None => format!("<a title=\"{safe}\">"),
    }
}

fn starts(target: &str, with: &str) -> bool {
    target.get(..with.len()).is_some_and(|t| t.eq_ignore_ascii_case(with))
}

fn is_web(target: &str) -> bool {
    starts(target, "https://") || starts(target, "http://")
}

/// Whether a target names a scheme (`javascript:`), or a host (`//a`).
fn has_scheme(target: &str) -> bool {
    target.starts_with("//") || target.split(['/', '?', '#']).next().is_some_and(|first| first.contains(':'))
}

fn is_comment(html: &str) -> bool {
    let html = html.trim();
    html.starts_with("<!--") && html.find("-->") == Some(html.len().saturating_sub(3))
}

/// The words of a heading, from the events after its start.
fn words(events: &[Event]) -> String {
    events
        .iter()
        .take_while(|e| !matches!(e, Event::End(TagEnd::Heading(_))))
        .filter_map(|e| match e {
            Event::Text(t) | Event::Code(t) => Some(&**t),
            Event::SoftBreak | Event::HardBreak => Some(" "),
            _ => None,
        })
        .collect()
}

/// A heading's name in the page, as GitHub makes it: a second one alike
/// gets a number.
fn anchor(words: &str, seen: &mut HashMap<String, usize>) -> String {
    let name = slug(words);
    let n = seen.entry(name.clone()).and_modify(|n| *n += 1).or_insert(0);
    if *n == 0 { name } else { format!("{name}-{n}") }
}

/// Lower case, spaces as dashes, no punctuation. `md-` keeps the names
/// apart from the window's own.
fn slug(words: &str) -> String {
    let kept = words.trim().chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'));
    format!("md-{}", kept.collect::<String>().to_lowercase().replace(' ', "-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(source: &str) -> String {
        page(source, |p| Some(format!("aio://app/file/d/{p}")))
    }

    #[test]
    fn a_table_is_a_table() {
        let t = html("| a | b |\n|:--|--:|\n| `x\\|y` | **2** |\n");
        assert!(t.contains("<table>") && t.contains("<th style=\"text-align: right\">b</th>"), "{t}");
        assert!(t.contains("<code>x|y</code>") && t.contains("<strong>2</strong>"), "{t}");
    }

    #[test]
    fn lists_nest_and_tasks_are_boxes() {
        let t = html("- a\n  - b\n- [x] c\n- [ ] ~~d~~\n");
        assert!(t.contains("<li>a\n<ul>\n<li>b</li>"), "{t}");
        assert!(t.contains("disabled checked aria-label=\"done\"> c") && t.contains("disabled aria-label"), "{t}");
        assert!(t.contains("<del>d</del>"), "{t}");
    }

    #[test]
    fn code_is_coloured_and_escaped() {
        let t = html("```rust\nfn a() {}\n```\n\n    <b>\n");
        assert!(t.contains("<pre><code class=\"code\"><span class=\"tk\">fn</span>"), "{t}");
        assert!(t.contains("&lt;b&gt;"), "{t}");
    }

    /// Nothing a file holds becomes a tag, a script or an attribute.
    #[test]
    fn a_hostile_file_is_words() {
        let t = html(
            "<script>alert(1)</script>\n\nx <img src=x onerror=alert(1)> y\n\n[a](javascript:alert(1)) \
             [b](<https://e.org/\"onclick=\"x>) ![c](javascript:x) ![d](//e.org/p) [e](#\"><i>)\n\n\
             ```\"><script>\n</code><script>\n```\n\n# \"><script>\n\n![<b>[l](https://e.org)](p.png)\n",
        );
        for bad in
            ["<script", "<img src=x", "href=\"javascript", "src=\"javascript", "\"onclick", "<i>", "<b>", "//e.org/p"]
        {
            assert!(!t.contains(bad), "{bad}: {t}");
        }
        assert!(t.contains("&lt;script&gt;alert(1)"), "it is shown: {t}");
    }

    #[test]
    fn a_picture_beside_the_file_is_placed_or_described() {
        assert!(html("![p](a.png)").contains("<img src=\"aio://app/file/d/a.png\" alt=\"p\""));
        assert!(html("![p](https://e.org/a.png)").contains("src=\"https://e.org/a.png\""));
        assert_eq!(page("![a *b*](a.png)", |_| None), "<p>a <em>b</em></p>\n");
    }

    #[test]
    fn a_link_to_a_section_finds_its_heading() {
        let t = html("[go](#the-end-1)\n\n# The `End`!\n\n## The End\n");
        assert!(t.contains("<a href=\"#md-the-end-1\">"), "{t}");
        assert!(t.contains("<h1 id=\"md-the-end\">") && t.contains("<h2 id=\"md-the-end-1\">"), "{t}");
        // Tables of contents are often made with escaped links.
        assert!(html("[a](#caf%C3%A9)\n\n# Café\n").contains("<a href=\"#md-café\">"));
    }

    #[test]
    fn front_matter_is_code_and_a_comment_is_not_shown() {
        let t = html("---\ntitle: T\n---\n# H\n<!-- hidden\nmore -->\n\na <!-- b --> c<br>d\n");
        assert!(t.starts_with("<pre><code class=\"code\">") && t.contains("title"), "{t}");
        assert!(!t.contains("hidden") && !t.contains("b --") && t.contains("c<br />"), "{t}");
        assert!(html("---\n\ntext\n\n---\n").contains("<hr />"), "a rule is no front matter");
    }

    /// Deep or broken nesting ends, in time.
    #[test]
    fn a_wall_of_marks_ends() {
        for mark in [">", "[", "*a_", "![", "- ", "`", "|a", "<", "~~a"] {
            _ = html(&mark.repeat(20_000));
        }
    }
}
