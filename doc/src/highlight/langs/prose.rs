//! The grammars of the text pack's document, markup, notation and
//! template languages.

use super::*;

/// A template's comment, as one token.
const fn note(open: &'static str, close: &'static str) -> Embed {
    Embed { open, close, lang: "", kind: K::Comment }
}

/// A quoted form of a kind other than a string: a link, a tag.
const fn span(open: &'static str, close: &'static str, kind: Kind, how: u8) -> Q {
    Q { open, close, kind, how }
}

pub(super) static LANGS: &[(&str, Grammar)] = &[
    // ---- documents ----
    (
        "roff",
        Grammar {
            rules: &[
                rule(".\\\"", K::Comment, LINE),
                rule("'\\\"", K::Comment, LINE),
                rule(".", K::Keyword, WORD),
                rule("'", K::Keyword, WORD | COL0),
            ],
            ..PROSE_G
        },
    ),
    (
        "texinfo",
        Grammar {
            line: &["@c ", "@comment "],
            block: &[("@ignore", "@end ignore")],
            sigils: &[(b'@', K::Keyword)],
            ..PROSE_G
        },
    ),
    (
        "bibtex",
        Grammar {
            line: PERCENT,
            quotes: &[q("\"", "\"", MULTI)],
            sigils: &[(b'@', K::Keyword)],
            cont: "-:.",
            flags: KEY_EQ,
            ..CODE
        },
    ),
    (
        "textile",
        Grammar {
            quotes: &[q("@", "@", LEFT)],
            rules: &[
                rule("h1.", K::Head, LINE),
                rule("h2.", K::Head, LINE),
                rule("h3.", K::Head, LINE),
                rule("h4.", K::Head, LINE),
                rule("h5.", K::Head, LINE),
                rule("h6.", K::Head, LINE),
                rule("bq.", K::Comment, LINE),
                rule("bc.", K::String, LINE),
                rule("pre.", K::String, LINE),
            ],
            ..PROSE_G
        },
    ),
    (
        "mediawiki",
        Grammar {
            block: &[("<!--", "-->")],
            quotes: &[
                span("[[", "]]", K::Tag, 0),
                span("{{", "}}", K::Meta, MULTI),
                q("<nowiki>", "</nowiki>", MULTI),
                q("<code>", "</code>", 0),
            ],
            rules: &[
                rule("=", K::Head, LINE | COL0),
                rule("{|", K::Meta, LINE),
                rule("|}", K::Meta, LINE),
                rule("|-", K::Meta, LINE),
            ],
            ..PROSE_G
        },
    ),
    (
        "creole",
        Grammar {
            quotes: &[q("{{{", "}}}", MULTI), span("[[", "]]", K::Tag, 0), span("{{", "}}", K::Tag, 0)],
            rules: &[rule("=", K::Head, LINE)],
            ..PROSE_G
        },
    ),
    (
        "pod",
        Grammar {
            quotes: &[q("C<", ">", 0), span("L<", ">", K::Tag, 0), span("F<", ">", K::Const, 0)],
            rules: &[rule("=", K::Keyword, WORD | COL0)],
            ..PROSE_G
        },
    ),
    (
        "rdoc",
        Grammar {
            quotes: &[q("+", "+", LEFT), q("<tt>", "</tt>", 0)],
            rules: &[rule("=", K::Head, LINE | COL0), rule(":", K::Meta, WORD | COL0)],
            ..PROSE_G
        },
    ),
    (
        "djot",
        Grammar {
            block: &[("{%", "%}")],
            quotes: &[q("`", "`", 0)],
            rules: &[
                Rule { at: "```", to: "\n```", kind: K::String, how: BLOCK },
                rule("#", K::Head, LINE),
                rule(">", K::Comment, LINE),
                rule(":::", K::Meta, LINE),
            ],
            ..PROSE_G
        },
    ),
    (
        "gemini",
        Grammar {
            rules: &[
                Rule { at: "```", to: "\n```", kind: K::String, how: BLOCK | COL0 },
                rule("#", K::Head, LINE | COL0),
                rule("=>", K::Tag, LINE | COL0),
                rule(">", K::Comment, LINE | COL0),
            ],
            ..PROSE_G
        },
    ),
    (
        "fountain",
        Grammar {
            block: &[("/*", "*/")],
            quotes: &[span("[[", "]]", K::Comment, MULTI)],
            rules: &[
                rule("INT", K::Head, LINE | COL0),
                rule("EXT", K::Head, LINE | COL0),
                rule("EST", K::Head, LINE | COL0),
                rule("I/E", K::Head, LINE | COL0),
                rule("#", K::Head, LINE | COL0),
                rule("=", K::Meta, LINE | COL0),
                rule(">", K::Keyword, LINE | COL0),
            ],
            ..PROSE_G
        },
    ),
    ("bbcode", Grammar { quotes: &[span("[", "]", K::Tag, 0)], ..PROSE_G }),
    ("sgml dtd", XML),
    (
        "typst",
        Grammar {
            line: SLASHES,
            block: C_BLOCK,
            quotes: &[q("\"", "\"", ESC), q("`", "`", 0), q("$", "$", MULTI)],
            rules: &[rule("=", K::Head, LINE)],
            sigils: &[(b'#', K::Keyword)],
            flags: PROSE | NEST,
            ..PROSE_G
        },
    ),
    // ---- diagrams and notation ----
    (
        "dot",
        Grammar {
            line: &["//", "#"],
            block: C_BLOCK,
            quotes: &[q("\"", "\"", ESC | MULTI)],
            kw: "graph digraph subgraph node edge strict",
            flags: ICASE | KEY_EQ | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "plantuml",
        Grammar {
            line: &["'"],
            block: &[("/'", "'/")],
            quotes: DQ,
            rules: &[rule("@", K::Meta, WORD), rule("!", K::Meta, WORD)],
            kw: "participant actor boundary control entity database collections queue class interface enum \
                 abstract annotation package namespace node component usecase object state note end as of over \
                 left right top bottom if else elseif endif while endwhile repeat fork again start stop title \
                 header footer legend skinparam hide show activate deactivate return alt opt loop par break \
                 critical group box autonumber together rectangle folder frame cloud partition extends implements",
            flags: COMMENT_BOL,
            ..CODE
        },
    ),
    (
        "mermaid",
        Grammar {
            line: &["%%"],
            quotes: DQ,
            kw: "graph flowchart sequenceDiagram classDiagram stateDiagram stateDiagram-v2 erDiagram gantt pie \
                 journey gitGraph mindmap timeline subgraph end participant actor as note over loop alt else opt \
                 par and rect activate deactivate class state title section direction click style classDef \
                 linkStyle dateFormat axisFormat",
            co: "TB TD BT RL LR",
            cont: "-",
            ..CODE
        },
    ),
    (
        "abc",
        Grammar {
            line: PERCENT,
            quotes: DQ,
            rules: &[
                rule("X:", K::Head, LINE | COL0),
                rule("T:", K::Head, LINE | COL0),
                rule("K:", K::Meta, LINE | COL0),
                rule("M:", K::Meta, LINE | COL0),
                rule("L:", K::Meta, LINE | COL0),
                rule("Q:", K::Meta, LINE | COL0),
                rule("C:", K::Meta, LINE | COL0),
                rule("R:", K::Meta, LINE | COL0),
                rule("V:", K::Meta, LINE | COL0),
                rule("P:", K::Meta, LINE | COL0),
                rule("O:", K::Meta, LINE | COL0),
                rule("N:", K::Meta, LINE | COL0),
                rule("Z:", K::Meta, LINE | COL0),
                rule("S:", K::Meta, LINE | COL0),
                rule("B:", K::Meta, LINE | COL0),
                rule("W:", K::Comment, LINE | COL0),
                rule("w:", K::Comment, LINE | COL0),
            ],
            ..PROSE_G
        },
    ),
    (
        "lilypond",
        Grammar {
            line: PERCENT,
            block: &[("%{", "%}")],
            quotes: DQ,
            sigils: &[(b'\\', K::Keyword), (b'#', K::Const)],
            ..CODE
        },
    ),
    ("ris", Grammar { flags: KEY_FIRST, ..CODE }),
    (
        "ledger",
        Grammar {
            line: SEMI,
            quotes: DQ,
            rules: &[rule("#", K::Comment, LINE | COL0), rule("*", K::Comment, LINE | COL0)],
            kw: "account commodity include alias payee tag year apply end bucket define",
            cont: ":",
            flags: KW_LED | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "beancount",
        Grammar {
            line: SEMI,
            quotes: DQ,
            kw: "open close balance pad note document event price commodity txn option plugin include query custom \
                 pushtag poptag",
            sigils: &[(b'#', K::Tag), (b'^', K::Tag)],
            cont: ":-",
            flags: CAPS,
            ..CODE
        },
    ),
    // ---- stories ----
    (
        "twee",
        Grammar {
            block: &[("/*", "*/"), ("<!--", "-->")],
            quotes: &[span("[[", "]]", K::Tag, 0), span("<<", ">>", K::Meta, 0)],
            rules: &[rule("::", K::Head, LINE | COL0)],
            ..PROSE_G
        },
    ),
    (
        "ink",
        Grammar {
            line: SLASHES,
            block: C_BLOCK,
            quotes: &[span("{", "}", K::Var, 0)],
            rules: &[
                rule("===", K::Head, LINE),
                rule("=", K::Head, LINE),
                rule("~", K::Meta, LINE),
                rule("VAR", K::Keyword, WORD),
                rule("CONST", K::Keyword, WORD),
                rule("INCLUDE", K::Meta, LINE),
                rule("EXTERNAL", K::Meta, LINE),
                rule("TODO", K::Comment, LINE),
                rule("->", K::Tag, LINE),
            ],
            ..PROSE_G
        },
    ),
    // ---- templates ----
    (
        "jinja nunjucks twig liquid",
        Grammar {
            embeds: &[note("{#", "#}"), embed("{{", "}}", "template-code"), embed("{%", "%}", "template-code")],
            ..HTML
        },
    ),
    (
        "handlebars mustache",
        Grammar {
            embeds: &[
                note("{{!--", "--}}"),
                note("{{!", "}}"),
                embed("{{{", "}}}", "handlebars-code"),
                embed("{{", "}}", "handlebars-code"),
            ],
            ..HTML
        },
    ),
    (
        "handlebars-code",
        Grammar {
            quotes: STR,
            sigils: &[(b'#', K::Keyword), (b'/', K::Keyword), (b'@', K::Var), (b'>', K::Meta), (b'^', K::Keyword)],
            kw: "if unless each with else as lookup log this",
            co: "true false null undefined",
            cont: "-.",
            ..CODE
        },
    ),
    ("ejs", Grammar { embeds: &[note("<%#", "%>"), embed("<%", "%>", "javascript")], ..HTML }),
    ("erb", Grammar { embeds: &[note("<%#", "%>"), embed("<%", "%>", "ruby")], ..HTML }),
    ("eex", Grammar { embeds: &[note("<%#", "%>"), note("<%!--", "--%>"), embed("<%", "%>", "elixir")], ..HTML }),
    ("jsp", Grammar { embeds: &[note("<%--", "--%>"), embed("<%", "%>", "java"), embed("${", "}", "java")], ..HTML }),
    ("asp", Grammar { embeds: &[embed("<%", "%>", "vb")], ..HTML }),
    ("aspx", Grammar { embeds: &[note("<%--", "--%>"), embed("<%", "%>", "csharp")], ..HTML }),
    (
        "freemarker",
        Grammar {
            embeds: &[
                note("<#--", "-->"),
                embed("</#", ">", "template-code"),
                embed("<#", ">", "template-code"),
                embed("</@", ">", "template-code"),
                embed("<@", ">", "template-code"),
                embed("${", "}", "template-code"),
            ],
            ..HTML
        },
    ),
    (
        "pug",
        Grammar {
            line: SLASHES,
            quotes: STR_JS,
            sigils: &[(b'#', K::Attr), (b'.', K::Attr)],
            kw: "doctype if else unless each in while case when default mixin include extends block append prepend",
            cont: "-",
            flags: KEY_FIRST | COMMENT_BOL,
            ..CODE
        },
    ),
    (
        "haml slim",
        Grammar {
            quotes: STR,
            rules: &[
                rule("-#", K::Comment, LINE),
                rule("/", K::Comment, LINE),
                rule("!!!", K::Meta, LINE),
                rule("doctype", K::Meta, LINE),
                rule("%", K::Tag, WORD),
                rule(".", K::Attr, WORD),
                rule("#", K::Attr, WORD),
            ],
            sigils: &[(b'@', K::Var), (b':', K::Const)],
            kw: "if else elsif end unless do each case when def yield render in",
            co: "true false nil",
            flags: FUNC,
            ..CODE
        },
    ),
];
