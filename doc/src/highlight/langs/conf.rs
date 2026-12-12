//! The grammars of the text pack's config, build, schema and query
//! languages.

use super::*;

const IDL_C: Grammar = Grammar { flags: FUNC | CAPS, ..C };

pub(super) static LANGS: &[(&str, Grammar)] = &[
    // ---- servers and systems ----
    (
        "nginx",
        Grammar {
            quotes: STR,
            kw: "server location upstream http events stream map types if include return rewrite set geo \
                 limit_except match",
            co: "on off",
            cont: "_",
            ..DIRECTIVES
        },
    ),
    (
        "apache",
        Grammar {
            quotes: DQ,
            rules: &[rule("</", K::Tag, WORD), rule("<", K::Tag, WORD)],
            sigils: &[(b'%', K::Var), (b'$', K::Var)],
            co: "on off all none",
            flags: KEY_FIRST | COMMENT_BOL | ICASE,
            ..DIRECTIVES
        },
    ),
    ("caddy", Grammar { quotes: &[q("\"", "\"", ESC), q("`", "`", MULTI)], cont: "_.-:/*", ..DIRECTIVES }),
    (
        "crontab",
        Grammar {
            line: HASH,
            quotes: DQ,
            sigils: &[(b'@', K::Keyword)],
            cont: "-./",
            flags: KEY_EQ | COMMENT_BOL,
            ..CODE
        },
    ),
    ("ignore", Grammar { rules: &[rule("#", K::Comment, LINE), rule("!", K::Keyword, LINE)], ..PLAIN }),
    (
        "gitattributes",
        Grammar {
            line: HASH,
            quotes: DQ,
            co: "auto true false lf crlf binary text diff merge union set unset input",
            start: "*./-[!",
            cont: "*./-[]!",
            flags: KEY_FIRST | COMMENT_BOL,
            ..CODE
        },
    ),
    ("hosts", Grammar { line: HASH, cont: ".-", flags: COMMENT_WS, ..CODE }),
    (
        "tmux",
        Grammar {
            quotes: STR_SH,
            kw: "set set-option setw set-window-option bind bind-key unbind unbind-key source source-file run \
                 run-shell if if-shell new-session new-window split-window select-pane display-message set-hook \
                 set-environment",
            co: "on off",
            cont: "-",
            ..DIRECTIVES
        },
    ),
    (
        "xresources",
        Grammar { line: &["!"], rules: PREPROC, start: "*?", cont: "*?.-", flags: KEY_COLON | COMMENT_BOL, ..CODE },
    ),
    (
        "inputrc",
        Grammar {
            line: HASH,
            quotes: DQ,
            rules: &[rule("$", K::Meta, WORD)],
            kw: "set",
            co: "on off",
            cont: "-",
            flags: KEY_COLON | KEY_STR | COMMENT_BOL,
            ..CODE
        },
    ),
    (
        "zone",
        Grammar {
            line: SEMI,
            quotes: DQ,
            rules: &[rule("$", K::Meta, WORD)],
            kw: "in a aaaa cname mx ns ptr soa srv txt caa dnskey ds rrsig nsec nsec3 tlsa sshfp naptr hinfo spf ch",
            start: "@",
            cont: ".-",
            flags: ICASE,
            ..CODE
        },
    ),
    (
        "vcl",
        Grammar {
            line: &["//", "#"],
            quotes: &[q("{\"", "\"}", MULTI), q("\"", "\"", 0)],
            kw: "vcl backend sub if else elsif elseif return set unset call import include acl probe new synthetic \
                 ban hash_data rollback",
            bi: "req resp bereq beresp obj client server local remote now",
            co: "true false",
            ..C
        },
    ),
    // ---- build and packaging ----
    (
        "rpmspec",
        Grammar {
            line: HASH,
            quotes: DQ,
            rules: &[rule("%", K::Meta, WORD)],
            sigils: &[(b'%', K::Var), (b'$', K::Var)],
            cont: "-",
            flags: KEY_COLON | COMMENT_BOL,
            ..CODE
        },
    ),
    (
        "ebuild",
        Grammar {
            line: HASH,
            quotes: STR_SH,
            sigils: &[(b'$', K::Var)],
            kw: SH_KW,
            bi: "inherit die use usex use_enable use_with emake econf einstall einfo ewarn eerror elog dodoc dobin \
                 dosbin doins dolib newbin newins insinto exeinto into dosym keepdir eapply eapply_user \
                 default echo cd",
            flags: FUNC | HEREDOC_ANY | COMMENT_WS | KEY_EQ,
            ..CODE
        },
    ),
    (
        "bitbake",
        Grammar {
            line: HASH,
            quotes: &[q("\"", "\"", ESC | MULTI), q("'", "'", ESC | MULTI)],
            sigils: &[(b'$', K::Var)],
            kw: "inherit include require export addtask addhandler deltask python def after before fakeroot",
            cont: "-.:",
            defs: "python def",
            flags: FUNC | KEY_EQ | COMMENT_BOL,
            ..CODE
        },
    ),
    (
        "earthfile",
        Grammar {
            line: HASH,
            quotes: STR_CONF,
            sigils: &[(b'$', K::Var), (b'+', K::Func)],
            kw: "from run cmd label expose env add copy entrypoint volume user workdir arg healthcheck shell save \
                 build locally git with end if else for wait try finally cache import version function do command \
                 project host pipeline trigger let set",
            cont: "-",
            flags: ICASE | COMMENT_BOL | KW_LED | KEY_COLON,
            ..CODE
        },
    ),
    (
        "kconfig",
        Grammar {
            line: HASH,
            quotes: STR,
            kw: "config menuconfig choice endchoice menu endmenu if endif source mainmenu comment bool tristate \
                 string hex int default depends on select imply prompt help range visible optional def_bool \
                 def_tristate modules",
            co: "y n m",
            flags: COMMENT_WS,
            ..CODE
        },
    ),
    (
        "gn",
        Grammar {
            line: HASH,
            quotes: DQ,
            kw: "if else foreach import template declare_args",
            bi: "executable static_library shared_library source_set group action action_foreach copy config \
                 component test assert print defined rebase_path get_target_outputs",
            co: "true false",
            flags: FUNC | KEY_EQ,
            ..CODE
        },
    ),
    (
        "cabal",
        Grammar {
            line: DASHES,
            quotes: DQ,
            kw: "library executable test-suite benchmark common flag source-repository if else elif import \
                 foreign-library",
            co: "True False",
            cont: "-",
            flags: KEY_COLON | COMMENT_BOL,
            ..CODE
        },
    ),
    (
        "opam",
        Grammar {
            line: HASH,
            quotes: &[q("\"\"\"", "\"\"\"", MULTI), q("\"", "\"", ESC | MULTI)],
            co: "true false",
            cont: "-",
            flags: KEY_COLON | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "puppet",
        Grammar {
            line: HASH,
            block: C_BLOCK,
            quotes: &[q("\"", "\"", ESC | MULTI), q("'", "'", ESC | MULTI)],
            sigils: &[(b'$', K::Var)],
            kw: "class define node inherits if elsif else unless case default and or in function type plan include \
                 require contain import",
            bi: "file package service exec user group cron notify",
            co: "true false undef present absent",
            cont: ":",
            defs: "class define",
            flags: FUNC | CAPS | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "bicep",
        Grammar {
            quotes: &[q("'''", "'''", MULTI), q("'", "'", ESC)],
            sigils: &[(b'@', K::Meta)],
            kw: "param var resource module output targetScope existing if for in import type func metadata \
                 extension provider using with as",
            ty: "string int bool object array",
            co: "true false null",
            flags: FUNC | KEY_COLON,
            ..C
        },
    ),
    (
        "pkl",
        Grammar {
            quotes: &[q("\"\"\"", "\"\"\"", ESC | MULTI), q("\"", "\"", ESC)],
            sigils: &[(b'@', K::Meta)],
            kw: "abstract amends as class const else extends external fixed for function hidden if import in is \
                 let local module new open out outer read super this throw trace typealias when",
            ty: "String Int Float Boolean Duration DataSize List Map Set Listing Mapping Any Dynamic",
            co: "true false null nothing unknown",
            defs: "function class",
            flags: FUNC | CAPS | KEY_EQ,
            ..C
        },
    ),
    (
        "moddef",
        Grammar {
            line: SEMI,
            quotes: DQ,
            sigils: &[(b'@', K::Number)],
            kw: "LIBRARY EXPORTS NAME DESCRIPTION STACKSIZE HEAPSIZE SECTIONS VERSION STUB IMPORTS",
            co: "PRIVATE DATA NONAME CONSTANT",
            ..CODE
        },
    ),
    // ---- text tools ----
    (
        "sed",
        Grammar {
            line: HASH,
            quotes: &[
                Q { open: "s/", close: "/", kind: K::String, how: ESC | LEFT },
                Q { open: "y/", close: "/", kind: K::String, how: ESC | LEFT },
            ],
            flags: REGEX | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "jq",
        Grammar {
            line: HASH,
            quotes: DQ,
            sigils: &[(b'$', K::Var), (b'@', K::Builtin), (b'.', K::Var)],
            kw: "def if then elif else end as reduce foreach try catch label import include and or not",
            bi: "map select keys values length has in to_entries from_entries with_entries add any all range floor \
                 sqrt tostring tonumber type sort sort_by group_by unique unique_by min max join split test match \
                 capture sub gsub empty error env input inputs first last nth limit until recurse paths del",
            co: "true false null",
            defs: "def",
            flags: FUNC | COMMENT_WS,
            ..CODE
        },
    ),
    // ---- tests and policy ----
    (
        "rego",
        Grammar {
            line: HASH,
            quotes: &[q("\"", "\"", ESC), q("`", "`", MULTI)],
            kw: "package import default not some every in if else with as contains",
            bi: "count sum max min sprintf input data",
            co: "true false null",
            flags: FUNC,
            ..CODE
        },
    ),
    (
        "gherkin",
        Grammar {
            line: HASH,
            quotes: &[q("\"\"\"", "\"\"\"", MULTI), q("\"", "\"", 0)],
            sigils: &[(b'@', K::Meta)],
            kw: "Feature Background Scenario Examples Given When Then And But Rule Example Scenarios",
            flags: KW_LED | COMMENT_BOL,
            ..CODE
        },
    ),
    (
        "robot",
        Grammar {
            line: HASH,
            quotes: &[Q { open: "[", close: "]", kind: K::Meta, how: LEFT }],
            rules: &[rule("***", K::Head, LINE)],
            sigils: &[(b'$', K::Var), (b'@', K::Var), (b'&', K::Var), (b'%', K::Var)],
            flags: PROSE | COMMENT_WS,
            ..PLAIN
        },
    ),
    // ---- queries ----
    (
        "prisma",
        Grammar {
            block: &[],
            quotes: DQ,
            sigils: &[(b'@', K::Meta)],
            kw: "model enum datasource generator type view",
            ty: "String Int BigInt Float Decimal Boolean DateTime Json Bytes Unsupported",
            co: "true false",
            defs: "model enum type datasource generator",
            flags: FUNC | KEY_EQ,
            ..C
        },
    ),
    (
        "cypher",
        Grammar {
            quotes: STR,
            sigils: &[(b'$', K::Var)],
            kw: "match optional where return with create merge delete detach set remove unwind order by skip limit \
                 as and or not xor in is distinct union all call yield on case when then else end exists contains \
                 starts ends foreach load csv from headers index constraint drop unique asc desc",
            bi: "count collect sum avg min max size length type id labels keys nodes relationships coalesce head \
                 last tolower toupper",
            co: "true false null",
            flags: ICASE | FUNC,
            ..C
        },
    ),
    (
        "sparql",
        Grammar {
            line: HASH,
            quotes: &[
                q("\"\"\"", "\"\"\"", MULTI),
                q("\"", "\"", ESC),
                q("'", "'", ESC),
                Q { open: "<http", close: ">", kind: K::Const, how: 0 },
                Q { open: "<urn:", close: ">", kind: K::Const, how: 0 },
            ],
            sigils: &[(b'?', K::Var), (b'$', K::Var)],
            kw: "select construct describe ask where filter optional union graph prefix base distinct reduced from \
                 named order by group having limit offset values bind as service minus insert delete data with \
                 using load clear create drop a in not exists asc desc",
            bi: "str lang datatype bound regex count sum avg min max sample concat contains strstarts strends iri \
                 uri isiri isliteral coalesce if",
            co: "true false",
            flags: ICASE | FUNC | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "promql",
        Grammar {
            line: HASH,
            quotes: &[q("\"", "\"", ESC), q("'", "'", ESC), q("`", "`", 0)],
            kw: "by without on ignoring group_left group_right offset bool and or unless",
            bi: "sum avg min max count rate irate increase delta histogram_quantile topk bottomk abs ceil floor \
                 round label_replace label_join absent time vector scalar avg_over_time max_over_time \
                 min_over_time sum_over_time count_over_time quantile stddev stdvar changes resets deriv \
                 predict_linear clamp_max clamp_min sort sort_desc",
            cont: ":",
            flags: FUNC,
            ..CODE
        },
    ),
    (
        "kusto",
        Grammar {
            line: SLASHES,
            quotes: &[q("@\"", "\"", TWICE), q("\"", "\"", ESC), q("'", "'", ESC)],
            kw: "let where project extend summarize by join on union take limit top sort order asc desc count \
                 distinct evaluate render parse mv-expand make-series range print search in has contains \
                 startswith endswith matches regex between and or not as kind inner outer leftouter datatable \
                 materialize toscalar invoke",
            ty: "string int long real bool datetime timespan dynamic guid decimal",
            bi: "ago now bin sum avg min max dcount countif sumif strcat tostring toint tolong todouble todatetime \
                 isnull isempty iff case format_datetime",
            co: "true false null",
            cont: "-",
            flags: FUNC,
            ..CODE
        },
    ),
    (
        "edgeql",
        Grammar {
            line: HASH,
            quotes: STR,
            sigils: &[(b'$', K::Var)],
            kw: "select insert update delete with filter order by limit offset for in union set module type \
                 abstract scalar extending link property required multi single optional constraint index function \
                 alias create alter drop if else and or not like ilike is exists distinct detached group using \
                 start transaction commit rollback migration",
            ty: "str int16 int32 int64 float32 float64 bool uuid datetime duration json bigint decimal bytes",
            co: "true false",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    (
        "xquery",
        Grammar {
            block: &[("(:", ":)")],
            quotes: STR_TWICE,
            sigils: &[(b'$', K::Var)],
            kw: "xquery version module namespace declare function variable import schema at as let for in where \
                 order by return if then else some every satisfies typeswitch case default element attribute \
                 text comment document node instance of treat castable cast to union intersect except div idiv \
                 mod and or eq ne lt le gt ge is ascending descending collation external option try catch group \
                 count",
            cont: "-",
            flags: FUNC | NEST,
            ..CODE
        },
    ),
    // ---- schemas and grammars ----
    (
        "capnp",
        Grammar {
            line: HASH,
            quotes: DQ,
            sigils: &[(b'@', K::Meta)],
            kw: "struct enum interface union group const annotation using import extends namespace",
            ty: "Void Bool Int8 Int16 Int32 Int64 UInt8 UInt16 UInt32 UInt64 Float32 Float64 Text Data List \
                 AnyPointer",
            co: "true false void",
            defs: "struct enum interface",
            flags: CAPS,
            ..CODE
        },
    ),
    (
        "flatbuffers",
        Grammar {
            quotes: DQ,
            kw: "namespace table struct enum union root_type file_identifier file_extension attribute include \
                 rpc_service native_include",
            ty: "bool byte ubyte short ushort int uint long ulong float double string int8 uint8 int16 uint16 \
                 int32 uint32 int64 uint64 float32 float64",
            co: "true false",
            defs: "table struct enum union",
            ..IDL_C
        },
    ),
    (
        "avroidl",
        Grammar {
            quotes: &[q("\"", "\"", ESC), q("`", "`", 0)],
            sigils: &[(b'@', K::Meta)],
            kw: "protocol record enum error fixed union import idl schema throws oneway namespace",
            ty: "null boolean int long float double bytes string array map date time_ms timestamp_ms decimal uuid \
                 void",
            co: "true false",
            defs: "protocol record enum error",
            ..IDL_C
        },
    ),
    (
        "smithy",
        Grammar {
            block: &[],
            quotes: &[q("\"\"\"", "\"\"\"", ESC | MULTI), q("\"", "\"", ESC)],
            sigils: &[(b'@', K::Meta), (b'$', K::Var)],
            kw: "namespace use metadata service resource operation structure union list set map enum intEnum apply \
                 with for",
            ty: "blob boolean string byte short integer long float double bigInteger bigDecimal timestamp document",
            co: "true false null",
            defs: "service resource operation structure union enum",
            flags: CAPS | KEY_COLON,
            ..C
        },
    ),
    (
        "asn1",
        Grammar {
            line: DASHES,
            block: C_BLOCK,
            quotes: DQ,
            kw: "DEFINITIONS BEGIN END IMPORTS EXPORTS FROM SEQUENCE SET CHOICE OF OPTIONAL DEFAULT SIZE EXPLICIT \
                 IMPLICIT TAGS AUTOMATIC ENUMERATED COMPONENTS WITH CONSTRAINED BY CLASS UNIQUE SYNTAX IDENTIFIER \
                 OBJECT MIN MAX APPLICATION PRIVATE UNIVERSAL CONTAINING",
            ty: "INTEGER BOOLEAN NULL OCTET BIT STRING REAL UTF8String IA5String PrintableString NumericString \
                 VisibleString BMPString GeneralizedTime UTCTime",
            co: "TRUE FALSE",
            flags: CAPS,
            ..CODE
        },
    ),
    (
        "wit",
        Grammar {
            sigils: &[(b'@', K::Meta)],
            kw: "package world interface import export use func type record variant enum flags resource include as \
                 static constructor async",
            ty: "bool u8 u16 u32 u64 s8 s16 s32 s64 f32 f64 char string list option result tuple borrow own stream \
                 future",
            cont: "-",
            defs: "record variant enum flags resource interface world",
            flags: KEY_COLON,
            ..C
        },
    ),
    (
        "idl",
        Grammar {
            rules: PREPROC,
            kw: "interface partial dictionary enum callback typedef namespace mixin includes attribute readonly \
                 static const getter setter deleter stringifier iterable maplike setlike constructor inherit \
                 required optional module struct union exception in out inout oneway raises import library \
                 coclass dispinterface cpp_quote",
            ty: "any boolean byte octet short long float double unsigned unrestricted DOMString USVString \
                 ByteString object symbol void undefined sequence record Promise bigint string wstring char wchar",
            co: "true false null",
            defs: "interface dictionary enum struct",
            ..IDL_C
        },
    ),
    (
        "ebnf",
        Grammar {
            line: SEMI,
            block: ML_BLOCK,
            quotes: &[q("\"", "\"", 0), q("'", "'", 0), Q { open: "<", close: ">", kind: K::Type, how: LEFT }],
            cont: "-",
            flags: KEY_EQ | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "peg",
        Grammar {
            line: &["//", "#"],
            block: C_BLOCK,
            quotes: &[q("\"", "\"", ESC), q("'", "'", ESC), q("[", "]", ESC)],
            flags: KEY_EQ,
            ..CODE
        },
    ),
    (
        "lex yacc",
        Grammar { rules: &[rule("%", K::Meta, WORD)], kw: C_KW, ty: C_TY, flags: FUNC | CAPS | KEY_COLON, ..C },
    ),
    (
        "antlr",
        Grammar {
            quotes: &[q("'", "'", ESC), q("\"", "\"", ESC)],
            sigils: &[(b'@', K::Meta), (b'#', K::Meta)],
            kw: "grammar lexer parser options tokens channels import fragment returns locals throws catch finally \
                 mode",
            flags: CAPS | KEY_COLON,
            ..C
        },
    ),
    (
        "rnc",
        Grammar {
            line: HASH,
            quotes: &[q("\"\"\"", "\"\"\"", MULTI), q("\"", "\"", 0), q("'", "'", 0)],
            kw: "attribute default datatypes div element empty external grammar include inherit list mixed \
                 namespace notAllowed parent start string text token",
            cont: "-.",
            flags: KEY_EQ,
            ..CODE
        },
    ),
];
