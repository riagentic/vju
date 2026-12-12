use super::Kind::*;
use super::*;

/// The tokens of a text, each with its words.
fn tokens_of<'a>(text: &'a str, lang: &str) -> Vec<(&'a str, Kind)> {
    spans(text, lang).iter().map(|s| (&text[s.start..s.end], s.kind)).collect()
}

/// A language, a text in it, and tokens that text must have.
type Case<'a> = (&'a str, &'a str, &'a [(&'a str, Kind)]);

/// Each `(lang, sample, tokens)`: the sample read as that language has
/// every one of those tokens, whole and of that kind.
fn check(cases: &[Case<'_>]) {
    let mut missing = Vec::new();
    for (lang, sample, want) in cases {
        let got = tokens_of(sample, lang);
        for w in want.iter().filter(|w| !got.contains(w)) {
            missing.push(format!("{lang}: {w:?} is not in {got:?}"));
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

/// Spans come in order, never overlap, stay inside the text and cut no
/// character in two.
fn sound(text: &str, lang: &str) {
    let mut at = 0;
    for s in spans(text, lang) {
        assert!(s.start >= at && s.end > s.start && s.end <= text.len(), "{lang}: {s:?} after {at}");
        assert!(text.is_char_boundary(s.start) && text.is_char_boundary(s.end), "{lang}: {s:?} cuts a character");
        at = s.end;
    }
}

#[test]
fn the_core_languages_read_their_own_comments_strings_and_words() {
    check(&[
        (
            "rust",
            "// c\nfn main() { let s = r#\"a\"b\"#; let c = 'x'; let l: &'a str = \"s\"; }",
            &[
                ("// c", Comment),
                ("fn", Keyword),
                ("main", Func),
                ("r#\"a\"b\"#", String),
                ("'x'", String),
                ("str", Type),
                ("\"s\"", String),
            ],
        ),
        ("rust", "/* a /* b */ c */ x", &[("/* a /* b */ c */", Comment)]),
        (
            "c",
            "#include <stdio.h>\nint main(void) { return 0x1F; } /* c */",
            &[
                ("#include", Meta),
                ("int", Type),
                ("main", Func),
                ("return", Keyword),
                ("0x1F", Number),
                ("/* c */", Comment),
            ],
        ),
        (
            "cpp",
            "auto s = R\"x(a)\" b)x\"; int n = 1'000;",
            &[("auto", Keyword), ("R\"x(a)\" b)x\"", String), ("1'000", Number)],
        ),
        (
            "python",
            "@dec\ndef f(x):\n    \"\"\"doc\nstring\"\"\"\n    return rb'\\d' # c",
            &[
                ("@dec", Meta),
                ("def", Keyword),
                ("f", Func),
                ("\"\"\"doc\nstring\"\"\"", String),
                ("rb'\\d'", String),
                ("# c", Comment),
            ],
        ),
        (
            "javascript",
            "const re = /a\\/b[/]/g; let t = `a\n${b}`; // c\nx = a / b / c;",
            &[("const", Keyword), ("/a\\/b[/]/g", String), ("`a\n${b}`", String), ("// c", Comment), ("/", Op)],
        ),
        ("typescript", "interface A { x: number }", &[("interface", Keyword), ("A", Type), ("number", Type)]),
        (
            "go",
            "func main() { s := `raw\n` ; r := 'x' }",
            &[("func", Keyword), ("main", Func), ("`raw\n`", String), ("'x'", String)],
        ),
        (
            "java",
            "@Override public String f() { return null; }",
            &[("@Override", Meta), ("public", Keyword), ("String", Type), ("null", Const)],
        ),
        (
            "shell",
            "#!/bin/sh\nFOO=bar\ncat <<EOF | grep x\nhi $USER\nEOF\necho \"$HOME\" 'a\nb' # c",
            &[
                ("#!/bin/sh", Comment),
                ("FOO", Key),
                ("<<EOF", String),
                ("hi $USER\nEOF", String),
                ("echo", Builtin),
                ("'a\nb'", String),
                ("# c", Comment),
            ],
        ),
        (
            "ruby",
            "# c\ndef go(x)\n  @a = :sym; s = <<~EOS\n  text\n  EOS\nend",
            &[
                ("# c", Comment),
                ("def", Keyword),
                ("go", Func),
                ("@a", Var),
                (":sym", Const),
                ("  text\n  EOS", String),
                ("end", Keyword),
            ],
        ),
        (
            "php",
            "<p><?php echo $x; // c\n?></p>",
            &[
                ("<p", Tag),
                ("<?php", Meta),
                ("echo", Keyword),
                ("$x", Var),
                ("// c", Comment),
                ("?>", Meta),
                ("</p", Tag),
            ],
        ),
        (
            "sql",
            "SELECT a, 'it''s' FROM t -- c\nWHERE x = 1",
            &[("SELECT", Keyword), ("'it''s'", String), ("-- c", Comment), ("1", Number)],
        ),
        (
            "lua",
            "--[[ long\ncomment ]] local s = [==[a]]b]==] -- c",
            &[("--[[ long\ncomment ]]", Comment), ("local", Keyword), ("[==[a]]b]==]", String), ("-- c", Comment)],
        ),
        (
            "html",
            "<!-- c --><a href=\"x\" id=y>t &amp; u</a><script>let a = 1;</script><style>p { color: #fff; }</style>",
            &[
                ("<!-- c -->", Comment),
                ("<a", Tag),
                ("href", Attr),
                ("\"x\"", String),
                ("y", String),
                ("&amp;", Const),
                ("let", Keyword),
                ("color", Key),
                ("#fff", Number),
            ],
        ),
        (
            "css",
            "/* c */ a:hover { margin: 0 auto; background: url(\"x\"); }\n@media print {}",
            &[
                ("/* c */", Comment),
                ("margin", Key),
                ("0", Number),
                ("url", Func),
                ("\"x\"", String),
                ("@media", Keyword),
            ],
        ),
        ("json", "{\"a\": [1, true, \"s\"]}", &[("\"a\"", Key), ("1", Number), ("true", Const), ("\"s\"", String)]),
        (
            "yaml",
            "# c\nkey: value\n- name: \"x\"\n  on: true",
            &[("# c", Comment), ("key", Key), ("name", Key), ("\"x\"", String), ("true", Const)],
        ),
        (
            "toml",
            "[package]\nname = \"x\" # c",
            &[("[package]", Head), ("name", Key), ("\"x\"", String), ("# c", Comment)],
        ),
        ("ini", "; c\n[core]\neditor = vim", &[("; c", Comment), ("[core]", Head), ("editor", Key)]),
        (
            "make",
            "# c\nCC := gcc\nall: main.o\n\t$(CC) -o $@ $<",
            &[("# c", Comment), ("CC", Key), ("all", Key), ("$(CC)", Var), ("$@", Var)],
        ),
        (
            "docker",
            "# c\nFROM alpine AS base\nRUN adduser user",
            &[("# c", Comment), ("FROM", Keyword), ("RUN", Keyword)],
        ),
        (
            "haskell",
            "-- c\n{- b {- n -} -}\nmain :: IO ()\nmain = putStrLn \"hi\" where x' = 'a'",
            &[
                ("-- c", Comment),
                ("{- b {- n -} -}", Comment),
                ("IO", Type),
                ("\"hi\"", String),
                ("where", Keyword),
                ("'a'", String),
            ],
        ),
        (
            "lisp",
            "; c\n(defun f (x) \"doc\" (+ x 1))",
            &[("; c", Comment), ("defun", Keyword), ("f", Func), ("\"doc\"", String), ("1", Number)],
        ),
        (
            "tex",
            "% c\n\\section{T} 50\\% $x^2$",
            &[("% c", Comment), ("\\section", Keyword), ("\\%", Keyword), ("$x^2$", String)],
        ),
        (
            "markdown",
            "# Title\ntext `code`\n```rust\nfn x\n```\n> quote",
            &[("# Title", Head), ("`code`", String), ("```rust\nfn x\n```", String), ("> quote", Comment)],
        ),
        (
            "batch",
            "@echo off\nREM c\n:: c2\nset X=%PATH%\n:label",
            &[("REM c", Comment), (":: c2", Comment), ("set", Keyword), ("%PATH%", Var), (":label", Func)],
        ),
        (
            "vb",
            "' c\nDim x As Integer = &HFF\nREM c2",
            &[("' c", Comment), ("Dim", Keyword), ("Integer", Type), ("&HFF", Number), ("REM c2", Comment)],
        ),
        (
            "erlang",
            "% c\n-module(m).\nf(X) -> 'an atom', 16#FF.",
            &[("% c", Comment), ("-module", Meta), ("X", Var), ("'an atom'", Const), ("16#FF", Number)],
        ),
        ("vue", "<p :a=\"b\">{{ x + 1 }}</p>", &[("{{", Meta), ("1", Number), ("}}", Meta)]),
        (
            "template",
            "{# c #}<a href=\"{{ url }}\">{% if x %}y{% endif %}</a>",
            &[("{# c #}", Comment), ("{{", Meta), ("if", Keyword), ("endif", Keyword), ("\"", String)],
        ),
        (
            "diff",
            "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y",
            &[("--- a", Head), ("@@ -1 +1 @@", Meta), ("-x", Keyword), ("+y", String)],
        ),
        (
            "ps",
            "% c\n/F { (a (b) c) show } def",
            &[("% c", Comment), ("/F", Var), ("(a (b) c)", String), ("def", Keyword)],
        ),
        (
            "nim",
            "#[ block ]# proc f() = echo \"x\" # c",
            &[("#[ block ]#", Comment), ("proc", Keyword), ("f", Func), ("# c", Comment)],
        ),
        (
            "perl",
            "# c\nmy $x = 'a'; print \"$x\\n\" if $x =~ /a+/;\n=pod\ndoc\n=cut\n",
            &[("# c", Comment), ("my", Keyword), ("$x", Var), ("/a+/", String), ("=pod\ndoc\n=cut", Comment)],
        ),
    ]);
}

/// Every text format of the registry has a grammar of its own (plain
/// text's is no colour), and so has every data format shown as source.
#[test]
fn every_text_format_has_a_grammar() {
    for f in registry::formats().filter(|f| f.family == registry::Family::Text) {
        assert!(index(f.id).is_some(), "{} ({}) has no grammar", f.id, f.label());
    }
    for id in ["json", "yaml", "toml", "ini", "env", "xml", "svg", "diff", "plist", "rs", "c++", "Makefile", "yml"] {
        assert!(known(id), "{id}");
    }
    assert!(!known("no such language"));
    assert!(spans("fn main() {}", "no such language").is_empty());
}

/// A grammar's words are lowercase where case is ignored, a row's ids
/// are its own, and an embedded language exists.
#[test]
fn the_grammars_are_whole() {
    let mut seen = std::collections::HashSet::new();
    for (ids, g) in table() {
        for id in ids.split(' ') {
            assert!(!id.is_empty() && seen.insert(id), "grammar id {id:?} twice or empty");
        }
        if g.is(ICASE) {
            for list in [g.kw, g.ty, g.bi, g.co, g.defs] {
                assert_eq!(list, list.to_ascii_lowercase(), "{ids}: a list of a caseless language is lowercase");
            }
        }
        for e in g.embeds {
            assert!(e.lang.is_empty() || index(e.lang).is_some(), "{ids} embeds {}", e.lang);
        }
        for d in g.defs.split(' ').filter(|d| !d.is_empty()) {
            assert!(g.kw.split(' ').any(|k| k == d), "{ids}: {d} defines and is no keyword");
        }
    }
    assert_eq!(index("txt"), Some(0), "plain text is the first grammar");
}

/// Any bytes, read as any language: no panic, sound spans, and a text
/// that never closes what it opens costs no more than one pass.
#[test]
fn hostile_text_is_read_soundly_in_every_language() {
    let nasty = [
        "",
        "\n",
        "'",
        "\"",
        "/*",
        "<<EOF",
        "<<",
        "r#\"",
        "R\"(",
        "[==[",
        "--[[",
        "{{",
        "<?php",
        "<a b=\"",
        "<!--",
        "é'é'é",
        "x = 'ü",
        "\\",
        "$",
        "${",
        "$(",
        "%",
        "@",
        ":",
        "0x",
        "1e+",
        ".5",
        "'\\",
        "<",
        "</",
        "<a",
        "&#;",
        "a\u{0}b",
        "`",
        "#",
        "=begin",
        "(* (* *)",
        "\u{1F600}'\u{1F600}'",
        "<script>",
        "<style>a{",
        "---\n",
        "\t\r\n",
    ];
    let mut soup = std::string::String::new();
    for (i, n) in nasty.iter().cycle().take(600).enumerate() {
        soup.push_str(n);
        soup.push(if i % 7 == 0 { '\n' } else { ' ' });
    }
    for (ids, _) in table() {
        let lang = ids.split(' ').next().unwrap();
        for n in nasty {
            sound(n, lang);
        }
        sound(&soup, lang);
        // Every cut of the soup, on a character: no offset is trusted.
        for cut in (0..soup.len()).step_by(97).filter(|c| soup.is_char_boundary(*c)) {
            sound(&soup[cut..], lang);
        }
    }
}

/// Two megabytes of the worst a line can hold are read in one pass.
#[test]
fn a_big_hostile_text_is_read_in_linear_time() {
    for (lang, unit) in [
        ("javascript", "/[ "),
        ("shell", "${ <<A "),
        ("rust", "r#\" ' "),
        ("html", "<a b=\" {{ "),
        ("template", "{{ <% "),
    ] {
        let text = unit.repeat(2 * 1024 * 1024 / unit.len());
        let started = std::time::Instant::now();
        sound(&text, lang);
        assert!(started.elapsed().as_secs() < 20, "{lang}: {:?}", started.elapsed());
    }
}

#[test]
fn the_page_numbers_lines_escapes_text_and_blocks_them() {
    let html = page("let a = \"<b>\";\n// x & y\n", "javascript");
    assert_eq!(
        html,
        "<div class=\"k\"><i n=\"1\"></i><span class=\"tk\">let</span> a <span class=\"to\">=</span> \
         <span class=\"ts\">\"&lt;b&gt;\"</span>;\n<i n=\"2\"></i><span class=\"tc\">// x &amp; y</span>\n</div>"
    );
    // A token over lines is closed and opened again with each line.
    let html = page("/* a\nb */", "c");
    assert_eq!(
        html,
        "<div class=\"k\"><i n=\"1\"></i><span class=\"tc\">/* a\n</span><i n=\"2\"></i><span class=\"tc\">b */</span></div>"
    );
    let long = "x\n".repeat(LINES + 1);
    assert_eq!(page(&long, "txt").matches("<div class=\"k\">").count(), 2);
    assert_eq!(page("", "rust"), "");
    assert_eq!(inline("a < b", "txt"), "a &lt; b");
}

#[test]
fn markdown_is_cut_at_its_coloured_fences() {
    let md = "# T\n\n```rust\nfn a() {}\n```\ntext\n```\nplain\n```\n~~~py\nx = 1\n~~~\n- item\n  ```js\n  no\n  ```\n```sh\nopen";
    let pieces = fences(md);
    assert_eq!(pieces[0], Piece::Prose("# T\n\n"));
    assert_eq!(pieces[1], Piece::Code { lang: "rust", text: "fn a() {}\n" });
    assert_eq!(pieces[2], Piece::Prose("text\n```\nplain\n```\n"));
    assert_eq!(pieces[3], Piece::Code { lang: "py", text: "x = 1\n" });
    assert!(matches!(pieces[4], Piece::Prose(p) if p.contains("```js") && p.ends_with("```sh\nopen")), "{pieces:?}");
    assert_eq!(pieces.len(), 5);
    assert_eq!(fences("no fence"), [Piece::Prose("no fence")]);
}

/// A 2 MB source file (about 60 000 lines) is read and made a page well
/// inside a second, even unoptimized. `--nocapture` prints the times.
#[test]
fn two_megabytes_of_source_are_a_page_in_time() {
    let unit = "/// Doc of `f`.\npub fn f(a: u32, s: &str) -> Option<String> {\n    let x = a * 0x2A + 1; // sum\n    Some(format!(\"{s}{x}\"))\n}\n\n";
    let text = unit.repeat(2 * 1024 * 1024 / unit.len());
    let started = std::time::Instant::now();
    let tokens = spans(&text, "rust").len();
    let lexed = started.elapsed();
    let html = page(&text, "rust");
    let paged = started.elapsed();
    println!(
        "{} bytes, {} lines: {tokens} tokens in {lexed:?}, a {} byte page in {paged:?}",
        text.len(),
        text.lines().count(),
        html.len()
    );
    assert!(tokens > 100_000);
    assert!(paged.as_secs() < 10, "{paged:?}");
}

/// Every language of the text pack reads its own sample, and none is
/// without one.
#[test]
fn every_language_of_the_pack_reads_its_own_sample() {
    use super::samples::*;
    let all = || [CODE, CONF, PROSE].into_iter().flatten();
    let cases: Vec<_> =
        all().flat_map(|(ids, sample, want)| ids.split(' ').map(move |lang| (lang, *sample, *want))).collect();
    check(&cases);
    for f in crate::packs::text::FORMATS {
        assert!(all().any(|(ids, ..)| ids.split(' ').any(|id| id == f.id)), "{} has no sample", f.id);
    }
}
