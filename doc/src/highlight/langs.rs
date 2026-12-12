//! The grammars: one row per language, the ids it answers to (format
//! ids of the registry, and names only an embedding grammar uses) and
//! its data. What languages share is said once here.

use super::*;
use Kind as K;

mod code;
mod conf;
mod core;
mod prose;

/// Every table of grammars; plain text is the first row of the first.
pub(super) static TABLES: &[&[(&str, Grammar)]] = &[core::LANGS, code::LANGS, conf::LANGS, prose::LANGS];

/// Code: words are names, digits numbers, signs operators.
const CODE: Grammar = Grammar { flags: 0, ..PLAIN };

const SLASHES: &[&str] = &["//"];
const HASH: &[&str] = &["#"];
const DASHES: &[&str] = &["--"];
const SEMI: &[&str] = &[";"];
const PERCENT: &[&str] = &["%"];
const C_BLOCK: &[(&str, &str)] = &[("/*", "*/")];
const ML_BLOCK: &[(&str, &str)] = &[("(*", "*)")];

/// `"…"` with escapes, on one line.
const DQ: &[Q] = &[q("\"", "\"", ESC)];
/// `"…"` and `'…'` with escapes, each on one line.
const STR: &[Q] = &[q("\"", "\"", ESC), q("'", "'", ESC)];
/// `"…"` a string, `'a'` a character.
const STR_CHAR: &[Q] = &[q("\"", "\"", ESC), q("'", "'", CHAR)];
/// `"…"` and `'…'` with no escapes: a quote is doubled instead.
const STR_TWICE: &[Q] = &[q("\"", "\"", TWICE), q("'", "'", TWICE)];
/// `'…'` alone, the quote doubled (SQL, Pascal).
const SQ_TWICE: &[Q] = &[q("'", "'", TWICE)];
/// JavaScript's three: the template string runs over lines.
const STR_JS: &[Q] = &[q("\"", "\"", ESC), q("'", "'", ESC), q("`", "`", ESC | MULTI)];
/// Python's: triple quotes first.
const STR_PY: &[Q] =
    &[q("\"\"\"", "\"\"\"", ESC | MULTI), q("'''", "'''", ESC | MULTI), q("\"", "\"", ESC), q("'", "'", ESC)];
/// A shell's: `"…"` and `'…'` run over lines, `'…'` has no escapes.
const STR_SH: &[Q] = &[q("\"", "\"", ESC | MULTI), q("'", "'", MULTI), q("`", "`", ESC)];
/// Strings in prose-like config: `'` only where no word ends.
const STR_CONF: &[Q] = &[q("\"", "\"", ESC), Q { open: "'", close: "'", kind: K::String, how: LEFT }];

/// `#include`, `#define`: a preprocessor's directive.
const PREPROC: &[Rule] = &[rule("#", K::Meta, WORD)];

/// The C family: `//` and `/* */`, strings and characters, calls, capitals.
const C: Grammar = Grammar { line: SLASHES, block: C_BLOCK, quotes: STR_CHAR, flags: FUNC | CAPS, ..CODE };
/// The same with `'…'` strings (JavaScript's kin).
const JS: Grammar = Grammar { quotes: STR_JS, start: "$", flags: FUNC | CAPS | REGEX, ..C };
/// Lisps: `;`, `"…"` over lines, names of any signs, the head of a list.
const LISP: Grammar = Grammar {
    line: SEMI,
    block: &[("#|", "|#")],
    quotes: &[q("\"", "\"", ESC | MULTI)],
    sigils: &[(b':', K::Const)],
    start: "*+-/<=>!?&%",
    cont: "*+-/<=>!?&%.:",
    flags: HEAD | NEST,
    ..CODE
};
/// Settings a line each: `key = value` or `key: value`, `#` and `;` comments.
const CONF: Grammar = Grammar {
    line: &["#", ";"],
    quotes: STR_CONF,
    co: "true false yes no on off null none",
    cont: ".-",
    flags: KEY_EQ | KEY_COLON | COMMENT_BOL | ICASE,
    ..CODE
};
/// Directives a line each: the first word names the setting.
#[allow(dead_code)]
const DIRECTIVES: Grammar = Grammar {
    line: HASH,
    quotes: STR_CONF,
    sigils: &[(b'$', K::Var)],
    cont: ".-",
    flags: KEY_FIRST | COMMENT_WS,
    ..CODE
};
/// Tags and attributes.
const XML: Grammar = Grammar { flags: MARKUP, ..PLAIN };
/// HTML: its scripts and styles too.
const HTML: Grammar = Grammar { flags: MARKUP | SCRIPTS, ..PLAIN };
/// Prose with marks: only what the rules and quotes name is coloured.
const PROSE_G: Grammar = PLAIN;

const JS_KW: &str = "async await break case catch class const continue debugger default delete do else export extends \
                     finally for from function get if import in instanceof let new of return set static super switch \
                     this throw try typeof var void while with yield as";
const JS_BI: &str = "Array Boolean Date Error JSON Map Math Number Object Promise Proxy Reflect RegExp Set String Symbol \
                     WeakMap WeakSet console document globalThis window process module require exports parseInt \
                     parseFloat isNaN isFinite";
const JS_CO: &str = "true false null undefined NaN Infinity";
const TS_KW: &str = "abstract any as asserts async await break case catch class const continue debugger declare default \
                     delete do else enum export extends finally for from function get if implements import in infer \
                     instanceof interface is keyof let module namespace new of override private protected public \
                     readonly return satisfies set static super switch this throw try type typeof var void while with \
                     yield";
const TS_TY: &str = "string number boolean bigint symbol object unknown never void any";
const C_KW: &str = "auto break case const continue default do else enum extern for goto if inline register restrict \
                    return sizeof static struct switch typedef union volatile while _Alignas _Alignof _Atomic _Generic \
                    _Noreturn _Static_assert _Thread_local";
const C_TY: &str = "void char short int long float double signed unsigned bool _Bool _Complex size_t ssize_t ptrdiff_t \
                    intptr_t uintptr_t int8_t int16_t int32_t int64_t uint8_t uint16_t uint32_t uint64_t wchar_t FILE \
                    va_list";
const CPP_KW: &str = "alignas alignof and and_eq asm auto bitand bitor break case catch class compl concept const \
                      consteval constexpr constinit const_cast continue co_await co_return co_yield decltype default \
                      delete do dynamic_cast else enum explicit export extern final for friend goto if import inline \
                      module mutable namespace new noexcept not not_eq operator or or_eq override private protected \
                      public register reinterpret_cast requires return sizeof static static_assert static_cast struct \
                      switch template this thread_local throw try typedef typeid typename union using virtual volatile \
                      while xor xor_eq";
const SQL_KW: &str = "add all alter analyze and any as asc begin between by case cast check column commit constraint \
                      create cross current_date current_time current_timestamp database default delete desc distinct \
                      drop else end except exists explain foreign from full function grant group having if in index \
                      inner insert intersect into is join key left like limit not null offset on or order outer \
                      primary procedure references returning revoke right rollback select set table then to trigger \
                      truncate union unique update using values view when where with declare returns language replace \
                      temporary temp schema sequence cascade restrict loop while for return do elsif exception raise \
                      over partition window rows range preceding following unbounded recursive materialized ilike \
                      similar natural lateral fetch first next only merge matched call execute exec go use top pragma \
                      vacuum attach detach autoincrement auto_increment engine charset collate";
const SQL_TY: &str = "int integer smallint bigint tinyint mediumint serial bigserial real float double precision \
                      numeric decimal money char varchar nvarchar nchar text blob clob bytea boolean bool date time \
                      timestamp timestamptz datetime interval uuid json jsonb xml array bit varbinary binary";
const SQL_BI: &str = "count sum avg min max coalesce nullif greatest least lower upper length substr substring trim \
                      concat now row_number rank dense_rank lag lead first_value last_value abs round floor ceil \
                      extract date_trunc to_char to_date ifnull isnull nvl";
const SH_KW: &str = "if then else elif fi for while until do done case esac in function select time return exit break \
                     continue local export readonly declare typeset unset shift source alias eval exec set trap";
const SH_BI: &str = "echo printf read cd pwd test pushd popd wait kill getopts command builtin type ulimit umask let \
                     true false";
const PY_KW: &str = "and as assert async await break class continue def del elif else except finally for from global \
                     if import in is lambda match case nonlocal not or pass raise return try while with yield";
const PY_BI: &str = "abs all any bool bytes callable chr dict dir divmod enumerate filter float format frozenset \
                     getattr hasattr hash hex id input int isinstance issubclass iter len list map max min next object \
                     open ord pow print property range repr reversed round set setattr slice sorted staticmethod str \
                     sum super tuple type vars zip classmethod self cls";
const JAVA_KW: &str = "abstract assert break case catch class const continue default do else enum exports extends \
                       final finally for goto if implements import instanceof interface module native new non-sealed \
                       open opens package permits private protected provides public record requires return sealed \
                       static strictfp super switch synchronized this throw throws to transient transitive try uses \
                       var volatile while with yield";
const JAVA_TY: &str = "boolean byte char short int long float double void";
/// A template's own words (Jinja, Twig, Liquid, Nunjucks, Django).
const JINJA_KW: &str = "if else elif elsif endif unless endunless for in endfor block endblock extends include import \
                        from macro endmacro set endset with endwith filter endfilter raw endraw call endcall \
                        autoescape endautoescape and or not is as trans endtrans pluralize do break continue ignore \
                        missing only without context scoped recursive assign capture endcapture case when endcase \
                        comment endcomment cycle increment decrement tablerow endtablerow render section endsection \
                        schema endschema paginate endpaginate embed endembed use verbatim endverbatim apply endapply \
                        load url csrf_token static empty contains";
