//! The grammars of the registry's core formats, and of the data formats
//! whose source the window shows.

use super::*;

pub(super) static LANGS: &[(&str, Grammar)] = &[
    // Plain text: nothing to colour. Formats that are words or records
    // with no syntax of their own read as it.
    ("txt rtf step iges eml cue", PLAIN),
    // ---- prose ----
    (
        "markdown",
        Grammar {
            block: &[("<!--", "-->")],
            quotes: &[q("`", "`", 0)],
            rules: &[
                Rule { at: "```", to: "\n```", kind: K::String, how: BLOCK },
                Rule { at: "~~~", to: "\n~~~", kind: K::String, how: BLOCK },
                rule("#", K::Head, LINE),
                rule(">", K::Comment, LINE),
                rule("---", K::Meta, LINE | COL0),
            ],
            ..PROSE_G
        },
    ),
    (
        "rst",
        Grammar {
            quotes: &[q("``", "``", 0), q("`", "`", 0)],
            rules: &[
                rule("..", K::Meta, LINE),
                rule("===", K::Head, LINE),
                rule("---", K::Head, LINE),
                rule("~~~", K::Head, LINE),
                rule("^^^", K::Head, LINE),
                rule("***", K::Head, LINE),
                rule(":", K::Key, WORD),
            ],
            ..PROSE_G
        },
    ),
    (
        "asciidoc",
        Grammar {
            line: SLASHES,
            quotes: &[q("`", "`", 0)],
            rules: &[
                Rule { at: "////", to: "\n////", kind: K::Comment, how: BLOCK | COL0 },
                Rule { at: "----", to: "\n----", kind: K::String, how: BLOCK | COL0 },
                Rule { at: "....", to: "\n....", kind: K::String, how: BLOCK | COL0 },
                rule("=", K::Head, LINE | COL0),
                rule(":", K::Key, WORD | COL0),
                rule("[", K::Meta, LINE | COL0),
            ],
            flags: PROSE | COMMENT_BOL,
            ..PROSE_G
        },
    ),
    (
        "org",
        Grammar {
            quotes: &[q("~", "~", LEFT), q("=", "=", LEFT)],
            rules: &[
                Rule { at: "#+begin_src", to: "#+end_src", kind: K::String, how: BLOCK },
                Rule { at: "#+begin_example", to: "#+end_example", kind: K::String, how: BLOCK },
                rule("#+", K::Meta, WORD),
                rule("# ", K::Comment, LINE),
                rule("*", K::Head, LINE | COL0),
                rule(":", K::Key, WORD),
            ],
            flags: PROSE | ICASE,
            ..PROSE_G
        },
    ),
    (
        "tex",
        Grammar {
            line: PERCENT,
            quotes: &[q("$$", "$$", MULTI), q("$", "$", 0)],
            sigils: &[(b'\\', K::Keyword)],
            ..PROSE_G
        },
    ),
    (
        "ps",
        Grammar {
            line: PERCENT,
            quotes: &[q("(", ")", ESC | MULTI | PAIRS), q("<~", "~>", MULTI)],
            sigils: &[(b'/', K::Var)],
            kw: "def bind exch dup pop copy roll index begin end dict load store if ifelse for forall repeat loop \
                 exit gsave grestore newpath moveto lineto rlineto curveto arc closepath stroke fill show setfont \
                 findfont scalefont setlinewidth setrgbcolor setgray translate rotate scale showpage array get put \
                 add sub mul div neg eq ne gt ge lt le and or not exec currentpoint stringwidth save restore \
                 setcmykcolor clip image",
            co: "true false null",
            ..CODE
        },
    ),
    ("m3u", Grammar { rules: &[rule("#EXT", K::Meta, WORD), rule("#", K::Comment, LINE)], ..PROSE_G }),
    ("html", HTML),
    (
        "css",
        Grammar {
            block: C_BLOCK,
            quotes: STR,
            sigils: &[(b'@', K::Keyword)],
            co: "inherit initial unset revert none auto important",
            cont: "-",
            flags: KEY_COLON | FUNC | HEX_HASH,
            ..CODE
        },
    ),
    (
        "scss less",
        Grammar {
            line: SLASHES,
            block: C_BLOCK,
            quotes: STR,
            sigils: &[(b'@', K::Keyword), (b'$', K::Var)],
            co: "inherit initial unset revert none auto important true false null",
            cont: "-",
            flags: KEY_COLON | FUNC | HEX_HASH,
            ..CODE
        },
    ),
    ("javascript jsx", Grammar { kw: JS_KW, bi: JS_BI, co: JS_CO, defs: "function class", ..JS }),
    ("typescript tsx", Grammar { kw: TS_KW, ty: TS_TY, bi: JS_BI, co: JS_CO, defs: "function class interface", ..JS }),
    ("c", Grammar { rules: PREPROC, kw: C_KW, ty: C_TY, co: "NULL true false", ..C }),
    (
        "cpp c++",
        Grammar {
            rules: PREPROC,
            kw: CPP_KW,
            ty: "void char short int long float double signed unsigned bool wchar_t char8_t char16_t char32_t size_t \
                 int8_t int16_t int32_t int64_t uint8_t uint16_t uint32_t uint64_t string vector map set",
            co: "NULL nullptr true false",
            prefix: "LuUR8",
            flags: FUNC | CAPS | CPPRAW | NUM_TICK,
            ..C
        },
    ),
    (
        "rust",
        Grammar {
            rules: &[rule("#![", K::Meta, WORD), rule("#[", K::Meta, WORD)],
            kw: "as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod \
                 move mut pub ref return self Self static struct super trait type unsafe use where while union \
                 macro_rules",
            ty: "bool char str u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f32 f64 String Vec Option Result \
                 Box",
            co: "true false None Some Ok Err",
            defs: "fn",
            prefix: "rbc",
            flags: FUNC | CAPS | NEST | RUSTRAW,
            ..C
        },
    ),
    (
        "go golang",
        Grammar {
            quotes: &[q("\"", "\"", ESC), q("`", "`", MULTI), q("'", "'", CHAR)],
            kw: "break case chan const continue default defer else fallthrough for func go goto if import interface \
                 map package range return select struct switch type var",
            ty: "bool byte complex64 complex128 error float32 float64 int int8 int16 int32 int64 rune string uint \
                 uint8 uint16 uint32 uint64 uintptr any comparable",
            bi: "append cap clear close complex copy delete imag len make max min new panic print println real \
                 recover",
            co: "true false nil iota",
            defs: "func",
            flags: FUNC,
            ..C
        },
    ),
    (
        "python starlark",
        Grammar {
            line: HASH,
            quotes: STR_PY,
            sigils: &[(b'@', K::Meta)],
            kw: PY_KW,
            bi: PY_BI,
            co: "True False None NotImplemented Ellipsis __name__ __file__",
            defs: "def class",
            prefix: "rbfuRBFU",
            flags: FUNC | CAPS,
            ..CODE
        },
    ),
    (
        "ruby crystal",
        Grammar {
            line: HASH,
            quotes: &[q("\"", "\"", ESC | MULTI), q("'", "'", ESC | MULTI), q("`", "`", ESC)],
            rules: &[Rule { at: "=begin", to: "\n=end", kind: K::Comment, how: BLOCK | COL0 }],
            sigils: &[(b'$', K::Var), (b'@', K::Var), (b':', K::Const)],
            kw: "alias and begin BEGIN break case class def defined do else elsif end END ensure for if in module next \
                 not or redo rescue retry return self super then undef unless until when while yield require \
                 require_relative include extend attr_accessor attr_reader attr_writer private public protected raise \
                 lambda proc loop puts print abstract struct enum lib fun macro of as",
            co: "true false nil __FILE__ __LINE__",
            defs: "def",
            flags: FUNC | CAPS | REGEX | HEREDOC | COMMENT_WS,
            ..CODE
        },
    ),
    ("php", Grammar { embeds: &[embed("<?php", "?>", "php-code"), embed("<?=", "?>", "php-code")], ..HTML }),
    (
        "php-code",
        Grammar {
            line: &["//", "#"],
            quotes: &[q("\"", "\"", ESC | MULTI), q("'", "'", ESC | MULTI)],
            rules: &[rule("#[", K::Meta, WORD)],
            sigils: &[(b'$', K::Var)],
            kw: "abstract and array as break callable case catch class clone const continue declare default do echo \
                 else elseif empty enddeclare endfor endforeach endif endswitch endwhile enum extends final finally \
                 fn for foreach function global goto if implements include include_once instanceof insteadof \
                 interface isset list match namespace new or print private protected public readonly require \
                 require_once return static switch throw trait try unset use var while xor yield",
            ty: "int float bool string iterable object mixed void never self parent",
            co: "true false null",
            defs: "function class",
            flags: FUNC | CAPS | ICASE | HEREDOC_ANY,
            ..C
        },
    ),
    (
        "java processing",
        Grammar {
            quotes: &[q("\"\"\"", "\"\"\"", ESC | MULTI), q("\"", "\"", ESC), q("'", "'", CHAR)],
            sigils: &[(b'@', K::Meta)],
            kw: JAVA_KW,
            ty: JAVA_TY,
            co: "true false null",
            ..C
        },
    ),
    (
        "kotlin",
        Grammar {
            quotes: &[q("\"\"\"", "\"\"\"", MULTI), q("\"", "\"", ESC), q("'", "'", CHAR)],
            sigils: &[(b'@', K::Meta)],
            kw: "abstract actual annotation as break by catch class companion const constructor continue crossinline \
                 data do dynamic else enum expect external final finally for fun get if import in infix init inline \
                 inner interface internal is lateinit noinline object open operator out override package private \
                 protected public reified return sealed set super suspend tailrec this throw try typealias typeof val \
                 value var vararg when where while",
            co: "true false null",
            defs: "fun",
            flags: FUNC | CAPS | NEST,
            ..C
        },
    ),
    (
        "swift",
        Grammar {
            quotes: &[q("\"\"\"", "\"\"\"", ESC | MULTI), q("\"", "\"", ESC)],
            rules: PREPROC,
            sigils: &[(b'@', K::Meta)],
            kw: "actor any as associatedtype async await break case catch class continue convenience default defer \
                 deinit didSet do dynamic else enum extension fallthrough fileprivate final for func get guard if \
                 import in indirect infix init inout internal is lazy let mutating nonisolated nonmutating open \
                 operator optional override postfix precedencegroup prefix private protocol public repeat required \
                 rethrows return set some static struct subscript super switch throw throws try typealias unowned var \
                 weak where while willSet self Self",
            co: "true false nil",
            defs: "func",
            flags: FUNC | CAPS | NEST,
            ..C
        },
    ),
    (
        "csharp c#",
        Grammar {
            quotes: &[
                q("\"\"\"", "\"\"\"", MULTI),
                q("@\"", "\"", TWICE | MULTI),
                q("$@\"", "\"", TWICE | MULTI),
                q("$\"", "\"", ESC),
                q("\"", "\"", ESC),
                q("'", "'", CHAR),
            ],
            rules: PREPROC,
            kw: "abstract as async await base break case catch checked class const continue default delegate do else \
                 enum event explicit extern finally fixed for foreach get global goto if implicit in init interface \
                 internal is lock namespace new operator out override params partial private protected public \
                 readonly record ref required return sealed set sizeof stackalloc static struct switch this throw try \
                 typeof unchecked unsafe using value var virtual volatile when where while with yield",
            ty: "bool byte sbyte char decimal double float int uint long ulong short ushort object string void \
                 dynamic nint nuint",
            co: "true false null",
            ..C
        },
    ),
    (
        "fsharp f#",
        Grammar {
            block: ML_BLOCK,
            quotes: &[
                q("\"\"\"", "\"\"\"", MULTI),
                q("@\"", "\"", TWICE | MULTI),
                q("\"", "\"", ESC | MULTI),
                q("'", "'", CHAR),
            ],
            rules: PREPROC,
            kw: "abstract and as assert base begin class default delegate do done downcast downto elif else end \
                 exception extern finally for fun function global if in inherit inline interface internal lazy let \
                 match member module mutable namespace new not of open or override private public rec return select \
                 sig static struct then to try type upcast use val void when while with yield",
            ty: "bool byte sbyte int16 uint16 int uint32 int64 uint64 nativeint float float32 double single decimal \
                 char string unit obj list option seq array",
            co: "true false null",
            cont: "'",
            flags: CAPS | NEST,
            ..C
        },
    ),
    (
        "sql",
        Grammar {
            line: DASHES,
            block: C_BLOCK,
            quotes: &[
                q("'", "'", TWICE | MULTI),
                Q { open: "\"", close: "\"", kind: K::Var, how: TWICE },
                Q { open: "`", close: "`", kind: K::Var, how: 0 },
            ],
            sigils: &[(b'@', K::Var), (b':', K::Var)],
            kw: SQL_KW,
            ty: SQL_TY,
            bi: SQL_BI,
            co: "true false null unknown",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    (
        "shell",
        Grammar {
            line: HASH,
            quotes: STR_SH,
            sigils: &[(b'$', K::Var)],
            kw: SH_KW,
            bi: SH_BI,
            flags: FUNC | HEREDOC_ANY | COMMENT_WS | KEY_EQ,
            ..CODE
        },
    ),
    (
        "powershell",
        Grammar {
            line: HASH,
            block: &[("<#", "#>")],
            quotes: &[q("@\"", "\"@", MULTI), q("@'", "'@", MULTI), q("\"", "\"", MULTI), q("'", "'", MULTI | TWICE)],
            sigils: &[(b'$', K::Var)],
            kw: "begin break catch class continue data define do dynamicparam else elseif end enum exit filter finally \
                 for foreach from function if in param process return switch throw trap try until using var while \
                 workflow",
            flags: ICASE | FUNC | CAPS,
            ..CODE
        },
    ),
    (
        "batch",
        Grammar {
            quotes: DQ,
            rules: &[
                rule("rem", K::Comment, LINE),
                rule("@rem", K::Comment, LINE),
                rule("::", K::Comment, LINE),
                rule(":", K::Func, WORD),
            ],
            kw: "if else for in do goto call exit set setlocal endlocal echo pause shift not exist defined errorlevel \
                 equ neq lss leq gtr geq cd chdir copy del dir md mkdir move rd ren rmdir start title type cls choice \
                 off on enabledelayedexpansion enableextensions",
            co: "nul con prn aux",
            flags: ICASE | PCT_VAR,
            ..CODE
        },
    ),
    (
        "lua",
        Grammar {
            line: DASHES,
            quotes: STR,
            kw: "and break do else elseif end for function goto if in local not or repeat return then until while",
            bi: "assert collectgarbage dofile error getmetatable ipairs load loadfile next pairs pcall print rawequal \
                 rawget rawlen rawset require select setmetatable tonumber tostring type xpcall string table math io \
                 os coroutine debug utf8 self",
            co: "true false nil",
            defs: "function",
            flags: FUNC | LUA,
            ..CODE
        },
    ),
    (
        "perl raku",
        Grammar {
            line: HASH,
            quotes: &[q("\"", "\"", ESC | MULTI), q("'", "'", ESC | MULTI | LEFT), q("`", "`", ESC)],
            rules: &[Rule { at: "=", to: "\n=cut", kind: K::Comment, how: BLOCK | COL0 }],
            sigils: &[(b'$', K::Var), (b'@', K::Var), (b'%', K::Var)],
            kw: "and cmp continue do else elsif eq for foreach ge gt if last le local lt my ne next no not or our \
                 package redo require return sub unless until use while xor given when default say state has method \
                 class role multi is does constant",
            bi: "print printf push pop shift unshift splice keys values each exists delete defined undef scalar \
                 length substr index join split map grep sort reverse open close die warn chomp chop lc uc sprintf \
                 bless ref wantarray local eval",
            defs: "sub method",
            flags: FUNC | REGEX | HEREDOC | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "vim",
        Grammar {
            quotes: &[q("'", "'", TWICE | LEFT), q("\"", "\"", ESC)],
            rules: &[rule("\"", K::Comment, LINE)],
            sigils: &[(b'&', K::Var), (b'$', K::Var)],
            kw: "if else elseif endif for in endfor while endwhile function endfunction return call let unlet set \
                 setlocal setglobal execute echo echom echoerr autocmd augroup command map nmap vmap imap noremap \
                 nnoremap vnoremap inoremap xnoremap tnoremap cnoremap syntax highlight source runtime finish try \
                 catch finally endtry throw silent normal filetype colorscheme break continue def enddef var const \
                 final export import abort au fu endfu hi syn",
            co: "v:true v:false v:null",
            cont: "#:",
            defs: "function def",
            flags: FUNC,
            ..CODE
        },
    ),
    (
        "asm",
        Grammar {
            line: &[";", "//", "# ", "@ "],
            block: C_BLOCK,
            quotes: STR_CHAR,
            rules: &[
                rule("# ", K::Comment, LINE),
                rule("#", K::Meta, WORD),
                rule(".", K::Meta, WORD),
                rule("%", K::Meta, WORD),
            ],
            sigils: &[(b'%', K::Var)],
            kw: "mov movl movq movb movw movzx movsx add sub mul div imul idiv inc dec and or xor not neg shl shr sal \
                 sar rol ror cmp test jmp je jne jz jnz jg jge jl jle ja jae jb jbe jc jnc js jns call ret push pop \
                 lea nop int syscall sysenter leave enter loop rep repe repne movs movsb movsw movsd stos stosb lods \
                 cmps scas hlt cli sti cld std in out xchg adc sbb cdq cqo cmov cmove cmovne db dw dd dq dt resb resw \
                 resd resq equ times section segment global extern bits org align default macro endmacro struc \
                 endstruc proc endp ends end offset ptr byte word dword qword ldr str b bl bx blx adr adrp stp ldp \
                 svc cbz cbnz tst mvn orr eor lsl lsr asr beq bne bgt blt bge ble addi subi li la lw sw lb sb jal \
                 jalr jr beqz bnez ecall mflr mtlr lda sta ldx ldy stx sty jsr rts",
            bi: "eax ebx ecx edx esi edi esp ebp rax rbx rcx rdx rsi rdi rsp rbp r8 r9 r10 r11 r12 r13 r14 r15 ax bx \
                 cx dx al ah bl bh cl ch dl dh sp bp si di cs ds es fs gs ss eip rip xmm0 xmm1 xmm2 xmm3 xmm4 xmm5 \
                 xmm6 xmm7 ymm0 ymm1 r0 r1 r2 r3 r4 r5 r6 r7 lr pc fp ip x0 x1 x2 x3 x4 x5 x6 x7 x8 x9 x29 x30 w0 w1 \
                 w2 w3 w4 a0 a1 a2 a3 a4 a5 a6 a7 t0 t1 t2 t3 s0 s1 ra zero",
            flags: ICASE | KEY_COLON | HEX_DOLLAR,
            ..CODE
        },
    ),
    (
        "make",
        Grammar {
            line: HASH,
            quotes: STR_CONF,
            sigils: &[(b'$', K::Var)],
            kw: "include ifeq ifneq ifdef ifndef else endif define endef export unexport override vpath sinclude \
                 undefine private",
            bi: "subst patsubst strip findstring filter filter-out sort word wordlist words firstword lastword dir \
                 notdir suffix basename addsuffix addprefix join wildcard realpath abspath foreach if or and call \
                 eval origin flavor shell error warning info",
            cont: ".-",
            flags: KEY_EQ | KEY_COLON | PAREN_VAR | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "cmake",
        Grammar {
            line: HASH,
            block: &[("#[[", "]]")],
            quotes: &[q("\"", "\"", ESC | MULTI)],
            sigils: &[(b'$', K::Var)],
            kw: "if elseif else endif foreach endforeach while endwhile function endfunction macro endmacro return \
                 break continue block endblock set unset option include project add_executable add_library \
                 add_subdirectory target_link_libraries target_include_directories target_compile_definitions \
                 target_compile_options target_sources find_package find_library find_path cmake_minimum_required \
                 message install configure_file add_custom_command add_custom_target add_test enable_testing list \
                 string file math get_filename_component set_target_properties add_definitions include_directories \
                 link_libraries add_compile_options add_dependencies",
            co: "on off true false yes no and or not strequal equal less greater matches defined exists public \
                 private interface required version",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    (
        "gradle groovy",
        Grammar {
            quotes: &[
                q("\"\"\"", "\"\"\"", ESC | MULTI),
                q("'''", "'''", ESC | MULTI),
                q("\"", "\"", ESC),
                q("'", "'", ESC),
            ],
            sigils: &[(b'@', K::Meta)],
            kw: "abstract as assert break case catch class const continue def default do else enum extends final \
                 finally for goto if implements import in instanceof interface native new package private protected \
                 public return static super switch synchronized this throw throws trait try var while",
            ty: JAVA_TY,
            co: "true false null",
            defs: "def",
            ..C
        },
    ),
    (
        "protobuf",
        Grammar {
            quotes: STR,
            kw: "syntax import package option message enum service rpc returns stream repeated optional required \
                 oneof map reserved extend extensions to public weak group edition",
            ty: "double float int32 int64 uint32 uint64 sint32 sint64 fixed32 fixed64 sfixed32 sfixed64 bool string \
                 bytes",
            co: "true false",
            defs: "message enum service rpc",
            ..C
        },
    ),
    (
        "graphql",
        Grammar {
            line: HASH,
            quotes: &[q("\"\"\"", "\"\"\"", MULTI), q("\"", "\"", ESC)],
            sigils: &[(b'$', K::Var), (b'@', K::Meta)],
            kw: "query mutation subscription fragment on type interface union enum input scalar schema extend \
                 directive implements repeatable",
            ty: "Int Float String Boolean ID",
            co: "true false null",
            defs: "query mutation subscription fragment type interface enum input",
            flags: CAPS | KEY_COLON,
            ..CODE
        },
    ),
    (
        "r",
        Grammar {
            line: HASH,
            quotes: &[
                q("\"", "\"", ESC | MULTI),
                q("'", "'", ESC | MULTI),
                Q { open: "`", close: "`", kind: K::Var, how: 0 },
            ],
            kw: "if else repeat while function for in next break return library require source",
            bi: "c list vector matrix data.frame length names paste paste0 print cat seq rep sum mean median sd var \
                 min max apply lapply sapply vapply tapply mapply nrow ncol dim head tail str summary is.na is.null \
                 as.numeric as.character as.integer as.factor factor levels which grepl gsub sub sprintf stop warning \
                 tryCatch setwd getwd read.csv write.csv",
            co: "TRUE FALSE NULL NA NaN Inf T F NA_integer_ NA_real_ NA_character_",
            cont: ".",
            flags: FUNC,
            ..CODE
        },
    ),
    (
        "objc objective-c",
        Grammar {
            quotes: &[q("@\"", "\"", ESC), q("\"", "\"", ESC), q("'", "'", CHAR)],
            rules: PREPROC,
            sigils: &[(b'@', K::Keyword)],
            kw: "auto break case const continue default do else enum extern for goto if inline register return \
                 sizeof static struct switch typedef union volatile while in out inout bycopy byref oneway self super \
                 class namespace template public private protected virtual new delete this using try catch throw",
            ty: "void char short int long float double signed unsigned bool BOOL id SEL IMP Class instancetype \
                 NSInteger NSUInteger CGFloat NSString NSArray NSDictionary NSObject NSNumber",
            co: "NULL nil Nil YES NO true false nullptr",
            ..C
        },
    ),
    (
        "vb",
        Grammar {
            line: &["'", "rem"],
            quotes: &[q("\"", "\"", TWICE)],
            rules: &[rule("#", K::Meta, WORD)],
            kw: "addhandler addressof alias and andalso as byref byval call case catch class const continue declare \
                 default delegate dim directcast do each else elseif end endif enum erase error event exit finally \
                 for friend function get gettype global gosub goto handles if implements imports in inherits \
                 interface is isnot let lib like loop me mod module mustinherit mustoverride mybase myclass namespace \
                 new next not notinheritable notoverridable of on option optional or orelse overloads overridable \
                 overrides paramarray partial private property protected public raiseevent readonly redim \
                 removehandler resume return select set shadows shared static step stop structure sub synclock then \
                 throw to try trycast typeof until using wend when while with withevents writeonly xor attribute \
                 explicit",
            ty: "boolean byte char date decimal double integer long object sbyte short single string uinteger ulong \
                 ushort variant currency",
            co: "true false nothing null empty",
            defs: "sub function property class module",
            flags: ICASE | FUNC | HEX_AMP,
            ..CODE
        },
    ),
    (
        "pascal",
        Grammar {
            line: SLASHES,
            block: &[("{", "}"), ("(*", "*)")],
            quotes: SQ_TWICE,
            kw: "and array as asm begin case class const constructor destructor div do downto else end except \
                 exports file finalization finally for function goto if implementation in inherited initialization \
                 inline interface is label library mod nil not object of on or out packed procedure program property \
                 raise record repeat resourcestring set shl shr then threadvar to try type unit until uses var while \
                 with xor private protected public published virtual override overload abstract forward",
            ty: "integer cardinal shortint smallint longint int64 byte word longword real single double extended \
                 currency boolean char widechar string ansistring widestring pointer variant tobject",
            co: "true false",
            defs: "procedure function program unit",
            flags: ICASE | FUNC | HEX_DOLLAR,
            ..CODE
        },
    ),
    (
        "erlang",
        Grammar {
            line: PERCENT,
            quotes: &[q("\"", "\"", ESC | MULTI), Q { open: "'", close: "'", kind: K::Const, how: ESC }],
            rules: &[rule("-", K::Meta, WORD | COL0)],
            kw: "after and andalso band begin bnot bor bsl bsr bxor case catch cond div end fun if let maybe not of \
                 or orelse receive rem try when xor else",
            bi: "self spawn spawn_link send is_atom is_binary is_list is_integer is_float is_tuple is_map is_pid \
                 is_function length hd tl element setelement tuple_size map_size list_to_binary binary_to_list \
                 atom_to_list list_to_atom integer_to_list throw exit error",
            co: "true false ok undefined",
            flags: FUNC | CAPS_VAR | NUM_HASH,
            ..CODE
        },
    ),
    (
        "elixir",
        Grammar {
            line: HASH,
            quotes: &[
                q("\"\"\"", "\"\"\"", ESC | MULTI),
                q("'''", "'''", ESC | MULTI),
                q("\"", "\"", ESC | MULTI),
                q("'", "'", ESC),
            ],
            sigils: &[(b'@', K::Meta), (b':', K::Const)],
            kw: "after alias and case catch cond def defdelegate defexception defguard defguardp defimpl defmacro \
                 defmacrop defmodule defoverridable defp defprotocol defstruct do else end fn for if import in not or \
                 quote raise receive require rescue try unless unquote use when with",
            co: "true false nil",
            defs: "def defp defmacro defmacrop defguard defdelegate",
            flags: FUNC | CAPS | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "haskell purescript elm",
        Grammar {
            line: DASHES,
            block: &[("{-", "-}")],
            quotes: STR_CHAR,
            kw: "as case class data default deriving do else family forall foreign hiding if import in infix infixl \
                 infixr instance let module newtype of qualified then type where exposing port alias effect derive \
                 ado",
            co: "True False Nothing Just Left Right",
            cont: "'",
            flags: CAPS | NEST,
            ..CODE
        },
    ),
    (
        "ocaml",
        Grammar {
            block: ML_BLOCK,
            quotes: &[q("\"", "\"", ESC | MULTI), q("'", "'", CHAR)],
            kw: "and as assert begin class constraint do done downto else end exception external for fun function \
                 functor if in include inherit initializer lazy let match method module mutable new nonrec object of \
                 open or private rec sig struct then to try type val virtual when while with mod land lor lxor lsl \
                 lsr asr",
            ty: "int float bool char string unit list array option ref bytes exn",
            co: "true false None Some",
            cont: "'",
            flags: CAPS | NEST,
            ..CODE
        },
    ),
    (
        "clojure",
        Grammar {
            block: &[],
            kw: "def defn defn- defmacro defmulti defmethod defprotocol defrecord deftype defonce defstruct ns fn if \
                 if-not if-let when when-not when-let when-first cond condp case do let letfn loop recur for doseq \
                 dotimes while try catch finally throw quote var binding require use import in-ns refer and or not \
                 new set! -> ->> as-> some-> cond->",
            co: "true false nil",
            defs: "defn defn- defmacro def defmulti defmethod defonce",
            ..LISP
        },
    ),
    (
        "scala",
        Grammar {
            quotes: &[q("\"\"\"", "\"\"\"", MULTI), q("\"", "\"", ESC), q("'", "'", CHAR)],
            sigils: &[(b'@', K::Meta)],
            kw: "abstract case catch class def do else enum export extends extension final finally for forSome given \
                 if implicit import inline lazy match new object opaque override package private protected return \
                 sealed super then this throw trait transparent try type using val var while with yield",
            co: "true false null",
            defs: "def",
            flags: FUNC | CAPS | NEST,
            ..C
        },
    ),
    (
        "terraform",
        Grammar {
            line: &["#", "//"],
            block: C_BLOCK,
            quotes: DQ,
            kw: "resource data variable output locals module provider terraform backend required_providers for in if \
                 else endif endfor dynamic content moved import check removed",
            ty: "string number bool list map set object tuple any",
            co: "true false null",
            cont: "-",
            flags: FUNC | KEY_EQ | HEREDOC_ANY,
            ..CODE
        },
    ),
    (
        "nix",
        Grammar {
            line: HASH,
            block: C_BLOCK,
            quotes: &[q("''", "''", MULTI), q("\"", "\"", ESC | MULTI)],
            kw: "assert else if in inherit let or rec then with",
            bi: "import builtins map filter toString throw abort derivation fetchurl fetchTarball fetchGit baseNameOf \
                 dirOf isNull removeAttrs",
            co: "true false null",
            cont: "-'",
            flags: KEY_EQ,
            ..CODE
        },
    ),
    (
        "zig",
        Grammar {
            block: &[],
            quotes: STR_CHAR,
            rules: &[rule("\\\\", K::String, LINE)],
            sigils: &[(b'@', K::Builtin)],
            kw: "addrspace align allowzero and anyframe anytype asm async await break callconv catch comptime const \
                 continue defer else enum errdefer error export extern fn for if inline linksection noalias \
                 noinline nosuspend opaque or orelse packed pub resume return struct suspend switch test \
                 threadlocal try union unreachable usingnamespace var volatile while",
            ty: "bool void noreturn type anyerror anyopaque comptime_int comptime_float isize usize f16 f32 f64 f80 \
                 f128 u8 u16 u32 u64 u128 i8 i16 i32 i64 i128 c_int c_uint c_long c_char",
            co: "true false null undefined",
            defs: "fn",
            ..C
        },
    ),
    (
        "dart",
        Grammar {
            quotes: &[
                q("\"\"\"", "\"\"\"", ESC | MULTI),
                q("'''", "'''", ESC | MULTI),
                q("\"", "\"", ESC),
                q("'", "'", ESC),
            ],
            sigils: &[(b'@', K::Meta)],
            kw: "abstract as assert async await base break case catch class const continue covariant default deferred \
                 do dynamic else enum export extends extension external factory final finally for get hide if \
                 implements import in interface is late library mixin new of on operator part required rethrow return \
                 sealed set show static super switch sync this throw try typedef var when while with yield",
            ty: "int double num bool String void dynamic Object List Map Set Future Stream",
            co: "true false null",
            prefix: "r",
            ..C
        },
    ),
    (
        "dlang",
        Grammar {
            block: &[("/*", "*/"), ("/+", "+/")],
            quotes: &[q("\"", "\"", ESC | MULTI), q("`", "`", MULTI), q("'", "'", CHAR)],
            sigils: &[(b'@', K::Meta)],
            kw: "abstract alias align asm assert auto body break case cast catch class const continue debug default \
                 delegate delete deprecated do else enum export extern final finally for foreach foreach_reverse \
                 function goto if immutable import in inout interface invariant is lazy mixin module new nothrow out \
                 override package pragma private protected public pure ref return scope shared static struct super \
                 switch synchronized template this throw try typeid typeof union unittest version while with",
            ty: "void bool byte ubyte short ushort int uint long ulong float double real char wchar dchar string \
                 wstring dstring size_t ptrdiff_t",
            co: "true false null",
            prefix: "rxq",
            flags: FUNC | CAPS | NEST,
            ..C
        },
    ),
    (
        "awk",
        Grammar {
            line: HASH,
            quotes: DQ,
            sigils: &[(b'$', K::Var)],
            kw: "BEGIN END BEGINFILE ENDFILE if else while for do break continue next nextfile exit return function \
                 delete in getline print printf",
            bi: "length substr index split sub gsub match sprintf tolower toupper system close int sqrt exp log sin \
                 cos atan2 rand srand strftime systime gensub NR NF FS OFS RS ORS FILENAME FNR ARGC ARGV ENVIRON \
                 RSTART RLENGTH SUBSEP",
            defs: "function",
            flags: FUNC | REGEX | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "tcl",
        Grammar {
            line: HASH,
            quotes: DQ,
            sigils: &[(b'$', K::Var)],
            kw: "after append apply array break catch continue dict else elseif error eval expr for foreach format \
                 global if incr info interp join lappend lassign lindex linsert list llength lrange lreplace lsearch \
                 lset lsort namespace package proc puts regexp regsub rename return set source split string subst \
                 switch then try unset uplevel upvar variable while oo::class method constructor destructor",
            defs: "proc method",
            cont: ":",
            flags: COMMENT_WS,
            ..CODE
        },
    ),
    (
        "cobol",
        Grammar {
            line: &["*>"],
            quotes: STR_TWICE,
            rules: &[rule("*", K::Comment, LINE), rule("/", K::Comment, LINE)],
            kw: "accept add alter call cancel close compute continue copy delete display divide else end-call \
                 end-compute end-evaluate end-if end-perform end-read end-search end-string end-write evaluate exit \
                 go goback if initialize inspect merge move multiply open perform read release replace return \
                 rewrite search set sort start stop string subtract unstring write when until varying thru through \
                 giving using by to from into not and or of in is are division section identification environment \
                 data procedure program-id working-storage linkage file-control fd pic picture value values occurs \
                 times redefines comp comp-3 binary packed-decimal usage select assign organization access mode \
                 record input output extend run also other than",
            co: "zero zeros zeroes space spaces high-value high-values low-value low-values true false null nulls",
            cont: "-",
            flags: ICASE,
            ..CODE
        },
    ),
    (
        "ada",
        Grammar {
            line: DASHES,
            quotes: &[q("\"", "\"", TWICE), q("'", "'", CHAR)],
            kw: "abort abs abstract accept access aliased all and array at begin body case constant declare delay \
                 delta digits do else elsif end entry exception exit for function generic goto if in interface is \
                 limited loop mod new not null of or others out overriding package pragma private procedure \
                 protected raise range record rem renames requeue return reverse select separate some subtype \
                 synchronized tagged task terminate then type until use when while with xor",
            ty: "integer natural positive float boolean character string duration wide_character wide_string \
                 long_integer long_float",
            co: "true false",
            defs: "procedure function package",
            flags: ICASE | FUNC | NUM_HASH,
            ..CODE
        },
    ),
    (
        "vala",
        Grammar {
            quotes: &[q("\"\"\"", "\"\"\"", MULTI), q("@\"", "\"", ESC), q("\"", "\"", ESC), q("'", "'", CHAR)],
            rules: PREPROC,
            kw: "abstract as async base break case catch class const construct continue default delegate delete do \
                 dynamic else ensures enum errordomain extern finally for foreach get if in inline interface internal \
                 is lock namespace new out override owned private protected public ref requires return set signal \
                 sizeof static struct switch this throw throws try typeof unowned using var virtual volatile weak \
                 while yield",
            ty: "bool char uchar int uint long ulong short ushort int8 int16 int32 int64 uint8 uint16 uint32 uint64 \
                 float double size_t ssize_t string void unichar",
            co: "true false null",
            ..C
        },
    ),
    (
        "prolog",
        Grammar {
            line: PERCENT,
            block: C_BLOCK,
            quotes: &[q("\"", "\"", ESC), Q { open: "'", close: "'", kind: K::Const, how: ESC | TWICE }],
            kw: "is mod rem dynamic discontiguous module use_module initialization multifile table",
            bi: "write writeln nl read assert asserta assertz retract findall bagof setof member append length atom \
                 number var nonvar format halt consult call not fail true false",
            flags: FUNC | CAPS_VAR,
            ..CODE
        },
    ),
    (
        "glsl hlsl",
        Grammar {
            rules: PREPROC,
            kw: "attribute break case const continue default discard do else flat for if in inout invariant layout \
                 lowp mediump highp noperspective out precision return smooth struct subroutine switch uniform \
                 varying while centroid patch sample buffer shared coherent volatile restrict readonly writeonly \
                 cbuffer tbuffer register packoffset technique pass typedef static extern inline namespace class \
                 interface linear nointerpolation row_major column_major",
            ty: "void bool int uint float double half vec2 vec3 vec4 ivec2 ivec3 ivec4 uvec2 uvec3 uvec4 bvec2 bvec3 \
                 bvec4 dvec2 dvec3 dvec4 mat2 mat3 mat4 mat2x2 mat2x3 mat2x4 mat3x2 mat3x3 mat3x4 mat4x2 mat4x3 \
                 mat4x4 sampler1D sampler2D sampler3D samplerCube sampler2DShadow sampler2DArray image2D float2 \
                 float3 float4 float2x2 float3x3 float4x4 int2 int3 int4 uint2 uint3 uint4 half2 half3 half4 \
                 Texture2D Texture3D TextureCube SamplerState matrix",
            co: "true false",
            ..C
        },
    ),
    (
        "wgsl",
        Grammar {
            block: C_BLOCK,
            quotes: &[],
            sigils: &[(b'@', K::Meta)],
            kw: "alias break case const const_assert continue continuing default diagnostic discard else enable fn \
                 for if let loop override requires return struct switch var while",
            ty: "bool i32 u32 f32 f16 vec2 vec3 vec4 vec2f vec3f vec4f vec2i vec3i vec4i vec2u vec3u vec4u mat2x2 \
                 mat2x3 mat2x4 mat3x2 mat3x3 mat3x4 mat4x2 mat4x3 mat4x4 mat2x2f mat3x3f mat4x4f array atomic ptr \
                 sampler sampler_comparison texture_1d texture_2d texture_2d_array texture_3d texture_cube \
                 texture_multisampled_2d texture_depth_2d texture_storage_2d",
            co: "true false",
            defs: "fn",
            flags: FUNC | CAPS | NEST,
            ..C
        },
    ),
    (
        "solidity",
        Grammar {
            quotes: STR,
            kw: "abstract anonymous as assembly break calldata catch constant constructor continue contract delete do \
                 else emit enum error event external fallback for function if immutable import indexed interface \
                 internal is library mapping memory modifier new override payable pragma private public pure receive \
                 return returns revert storage struct try type unchecked using view virtual while",
            ty: "address bool string bytes byte int int8 int16 int32 int64 int128 int256 uint uint8 uint16 uint32 \
                 uint64 uint128 uint256 bytes1 bytes4 bytes8 bytes16 bytes20 bytes32 fixed ufixed",
            bi: "msg block tx require assert keccak256 sha256 ecrecover selfdestruct this super now abi",
            co: "true false wei gwei ether seconds minutes hours days weeks",
            defs: "function contract modifier event",
            ..C
        },
    ),
    (
        "nim",
        Grammar {
            line: HASH,
            block: &[("#[", "]#")],
            quotes: &[q("\"\"\"", "\"\"\"", MULTI), q("\"", "\"", ESC), q("'", "'", CHAR)],
            kw: "addr and as asm bind block break case cast concept const continue converter defer discard distinct \
                 div do elif else end enum except export finally for from func if import in include interface is \
                 isnot iterator let macro method mixin mod nil not notin object of or out proc ptr raise ref return \
                 shl shr static template try tuple type using var when while xor yield",
            ty: "int int8 int16 int32 int64 uint uint8 uint16 uint32 uint64 float float32 float64 bool char string \
                 cstring seq array openArray void auto pointer",
            bi: "echo len new newSeq add inc dec high low ord chr repr assert",
            co: "true false nil",
            defs: "proc func method iterator template macro converter",
            prefix: "r",
            flags: FUNC | CAPS | NEST,
            ..CODE
        },
    ),
    (
        "haxe",
        Grammar {
            quotes: STR,
            rules: PREPROC,
            sigils: &[(b'@', K::Meta)],
            kw: "abstract break case cast catch class continue default do dynamic else enum extends extern final for \
                 function if implements import in inline interface macro new operator overload override package \
                 private public return static super switch this throw try typedef untyped using var while",
            co: "true false null",
            defs: "function",
            flags: FUNC | CAPS | REGEX,
            ..C
        },
    ),
    (
        "qml",
        Grammar {
            kw: "import as property alias signal readonly default required component on pragma enum function var let \
                 const if else for while do switch case break continue return new this typeof instanceof in of \
                 delete void try catch finally throw",
            ty: "int real double bool string url color date variant var list point size rect font",
            co: JS_CO,
            defs: "function",
            flags: FUNC | CAPS | REGEX | KEY_COLON,
            ..JS
        },
    ),
    (
        "wat",
        Grammar {
            line: &[";;"],
            block: &[("(;", ";)")],
            quotes: &[q("\"", "\"", ESC)],
            sigils: &[(b'$', K::Var)],
            kw: "module func param result local global table memory elem data start import export type mut offset \
                 block loop if then else end br br_if br_table return call call_indirect drop select unreachable nop \
                 item declare",
            ty: "i32 i64 f32 f64 v128 funcref externref anyfunc",
            cont: ".",
            flags: NEST,
            ..CODE
        },
    ),
    (
        "http",
        Grammar {
            line: &["###", "#", "//"],
            quotes: DQ,
            kw: "GET POST PUT DELETE PATCH HEAD OPTIONS TRACE CONNECT",
            cont: "-",
            flags: KEY_COLON | COMMENT_BOL,
            ..CODE
        },
    ),
    (
        "todo",
        Grammar {
            rules: &[
                rule("x ", K::Comment, LINE | COL0),
                rule("(A)", K::Keyword, WORD | COL0),
                rule("(B)", K::Number, WORD | COL0),
                rule("(C)", K::String, WORD | COL0),
            ],
            sigils: &[(b'+', K::Tag), (b'@', K::Attr)],
            ..PROSE_G
        },
    ),
    (
        "docker",
        Grammar {
            line: HASH,
            quotes: STR_CONF,
            sigils: &[(b'$', K::Var)],
            kw: "from run cmd label maintainer expose env add copy entrypoint volume user workdir arg onbuild \
                 stopsignal healthcheck shell as",
            flags: ICASE | COMMENT_BOL | HEREDOC_ANY | KW_LED,
            ..CODE
        },
    ),
    (
        "julia",
        Grammar {
            line: HASH,
            block: &[("#=", "=#")],
            quotes: &[q("\"\"\"", "\"\"\"", ESC | MULTI), q("\"", "\"", ESC), q("'", "'", CHAR)],
            sigils: &[(b'@', K::Meta), (b':', K::Const)],
            kw: "abstract baremodule begin break catch const continue do else elseif end export finally for function \
                 global if import in isa let local macro module mutable primitive quote return struct try type using \
                 where while",
            ty: "Int Int8 Int16 Int32 Int64 UInt UInt8 UInt16 UInt32 UInt64 Float16 Float32 Float64 Bool Char String \
                 Any Nothing Vector Matrix Array Dict Tuple Symbol",
            co: "true false nothing missing NaN Inf pi",
            defs: "function macro",
            cont: "!",
            prefix: "rb",
            flags: FUNC | CAPS | NEST,
            ..CODE
        },
    ),
    (
        "lisp",
        Grammar {
            kw: "defun defmacro defvar defparameter defconstant defclass defmethod defgeneric defstruct defpackage \
                 in-package lambda let let* flet labels if when unless cond case do dolist dotimes loop progn prog1 \
                 setf setq quote function return return-from block and or not declare handler-case unwind-protect \
                 multiple-value-bind destructuring-bind eval-when require provide defcustom defgroup defalias \
                 defsubst setq-default save-excursion interactive use-package with-current-buffer",
            co: "t nil",
            defs: "defun defmacro defmethod defgeneric defsubst defalias",
            ..LISP
        },
    ),
    (
        "scheme",
        Grammar {
            block: &[("#|", "|#")],
            kw: "define define-syntax define-record-type define-values define-library lambda let let* letrec letrec* \
                 let-values if cond case when unless do begin set! quote quasiquote unquote and or not else \
                 syntax-rules import export include call/cc call-with-current-continuation delay force \
                 dynamic-wind parameterize guard module require provide struct match define-struct for for/list",
            co: "#t #f #true #false",
            start: "*+-/<=>!?&%#",
            defs: "define",
            ..LISP
        },
    ),
    (
        "fortran",
        Grammar {
            line: &["!"],
            quotes: STR_TWICE,
            rules: &[rule("*", K::Comment, LINE | COL0), rule("#", K::Meta, WORD)],
            kw: "allocatable allocate assign associate backspace block call case class close common contains \
                 continue cycle data deallocate default dimension do else elseif elsewhere end enddo endif entry \
                 equivalence exit external forall format function go goto if implicit import include inquire intent \
                 interface intrinsic kind module namelist none nullify only open operator optional out parameter \
                 pointer print private procedure program public pure read recursive result return rewind save select \
                 sequence stop subroutine target then to type use where while write elemental abstract extends \
                 concurrent in inout",
            ty: "integer real complex logical character double precision",
            co: ".true. .false.",
            defs: "subroutine function program module",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    (
        "verilog",
        Grammar {
            quotes: DQ,
            rules: &[rule("`", K::Meta, WORD)],
            sigils: &[(b'$', K::Builtin), (b'`', K::Meta)],
            kw: "always always_comb always_ff always_latch and assert assign automatic begin case casex casez class \
                 default defparam disable else end endcase endclass endfunction endgenerate endinterface endmodule \
                 endpackage endtask enum extends final for forever fork function generate genvar if iff import \
                 initial inout input interface join localparam modport module negedge new not or output package \
                 parameter posedge property repeat return static struct task typedef union unique virtual wait while \
                 xor xnor nand nor buf",
            ty: "wire reg logic bit byte int integer shortint longint real time tri signed unsigned string void \
                 supply0 supply1",
            defs: "module function task class",
            flags: FUNC | NUM_TICK,
            ..C
        },
    ),
    (
        "vhdl",
        Grammar {
            line: DASHES,
            block: C_BLOCK,
            quotes: &[q("\"", "\"", TWICE), q("'", "'", CHAR)],
            kw: "abs access after alias all and architecture array assert attribute begin block body buffer bus case \
                 component configuration constant disconnect downto else elsif end entity exit file for function \
                 generate generic group guarded if impure in inertial inout is label library linkage literal loop \
                 map mod nand new next nor not null of on open or others out package port postponed procedure \
                 process pure range record register reject rem report return rol ror select severity shared signal \
                 sla sll sra srl subtype then to transport type unaffected units until use variable wait when while \
                 with xnor xor",
            ty: "bit bit_vector boolean character integer natural positive real string time std_logic \
                 std_logic_vector std_ulogic signed unsigned",
            co: "true false",
            defs: "entity architecture function procedure package component",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    ("svelte", Grammar { embeds: &[embed("{", "}", "javascript")], ..HTML }),
    ("vue", Grammar { embeds: &[embed("{{", "}}", "javascript")], ..HTML }),
    ("astro", Grammar { embeds: &[embed("---\n", "\n---", "typescript"), embed("{", "}", "typescript")], ..HTML }),
    (
        "template",
        Grammar {
            embeds: &[
                Embed { open: "{#", close: "#}", lang: "", kind: K::Comment },
                Embed { open: "{{/*", close: "*/}}", lang: "", kind: K::Comment },
                Embed { open: "{{!", close: "}}", lang: "", kind: K::Comment },
                embed("{{", "}}", "template-code"),
                embed("{%", "%}", "template-code"),
                embed("<%", "%>", "template-code"),
            ],
            ..HTML
        },
    ),
    (
        "template-code",
        Grammar {
            quotes: STR,
            sigils: &[(b'$', K::Var), (b'.', K::Var)],
            kw: JINJA_KW,
            bi: "range end define template with len index printf print println html js urlquery eq ne lt le gt ge \
                 nil",
            co: "true false none null True False None",
            flags: FUNC,
            ..CODE
        },
    ),
    (
        "just",
        Grammar {
            line: HASH,
            quotes: &[
                q("\"\"\"", "\"\"\"", ESC | MULTI),
                q("'''", "'''", MULTI),
                q("\"", "\"", ESC),
                q("'", "'", 0),
                q("`", "`", 0),
            ],
            sigils: &[(b'$', K::Var), (b'@', K::Meta)],
            kw: "set export alias import mod if else",
            co: "true false",
            cont: "-",
            flags: KEY_COLON | FUNC | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "ninja",
        Grammar {
            line: HASH,
            sigils: &[(b'$', K::Var)],
            kw: "rule build default subninja include pool",
            cont: ".-",
            flags: KEY_EQ | COMMENT_BOL,
            ..CODE
        },
    ),
    (
        "gdscript",
        Grammar {
            line: HASH,
            quotes: STR_PY,
            sigils: &[(b'@', K::Meta), (b'$', K::Var)],
            kw: "and as assert await break breakpoint class class_name const continue elif else enum extends for \
                 func if in is match not or pass preload return self signal static super var void while yield \
                 export onready tool",
            ty: "bool int float String Vector2 Vector3 Color Array Dictionary Node Object Variant",
            co: "true false null PI TAU INF NAN",
            defs: "func class",
            flags: FUNC | CAPS,
            ..CODE
        },
    ),
    (
        "lean",
        Grammar {
            line: DASHES,
            block: &[("/-", "-/")],
            quotes: STR_CHAR,
            kw: "abbrev axiom by calc class constant def deriving do else end example export extends fun have if \
                 import in inductive infix infixl infixr instance lemma let macro match mutual namespace noncomputable \
                 notation open opaque partial prefix private protected section show structure syntax theorem then \
                 universe variable where with at from simp rw exact intro apply cases induction rfl sorry",
            co: "true false",
            cont: "'",
            defs: "def theorem lemma structure inductive class instance abbrev",
            flags: CAPS | NEST,
            ..CODE
        },
    ),
    (
        "thrift",
        Grammar {
            line: &["//", "#"],
            quotes: STR,
            kw: "namespace include cpp_include const typedef enum struct union exception service extends required \
                 optional oneway throws void senum",
            ty: "bool byte i8 i16 i32 i64 double string binary map list set uuid",
            co: "true false",
            defs: "struct enum service exception union",
            ..C
        },
    ),
    (
        "gcode",
        Grammar {
            line: SEMI,
            block: &[("(", ")")],
            rules: &[
                rule("%", K::Meta, LINE),
                rule("G", K::Keyword, WORD),
                rule("M", K::Builtin, WORD),
                rule("T", K::Builtin, WORD),
                rule("N", K::Comment, WORD),
            ],
            flags: ICASE,
            ..CODE
        },
    ),
    (
        "openscad",
        Grammar {
            quotes: DQ,
            sigils: &[(b'$', K::Var)],
            kw: "module function if else for let each include use intersection_for assert echo",
            bi: "cube sphere cylinder polyhedron square circle polygon text translate rotate scale mirror resize \
                 color union difference intersection hull minkowski linear_extrude rotate_extrude offset projection \
                 import surface render children abs sin cos tan sqrt pow min max len concat str",
            co: "true false undef PI",
            defs: "module function",
            flags: FUNC,
            ..C
        },
    ),
    (
        "gettext",
        Grammar { line: HASH, quotes: DQ, kw: "msgid msgstr msgctxt msgid_plural domain", flags: COMMENT_BOL, ..CODE },
    ),
    (
        "autohotkey",
        Grammar {
            line: SEMI,
            block: C_BLOCK,
            quotes: STR,
            rules: &[rule("#", K::Meta, WORD)],
            kw: "if else loop while for in return break continue goto gosub global local static class extends new \
                 try catch finally throw until switch case default not and or",
            bi: "send sendinput msgbox sleep run winactivate winwait click mousemove setworkingdir settimer inputbox \
                 tooltip hotkey exitapp reload fileappend fileread",
            co: "true false",
            flags: ICASE | FUNC | PCT_VAR | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "applescript",
        Grammar {
            line: &["--", "#"],
            block: ML_BLOCK,
            quotes: DQ,
            kw: "about above after against and apart around as aside at back before beginning behind below beneath \
                 beside between but by considering contain contains continue copy div does eighth else end equal \
                 equals error every exit false fifth first for fourth from front get given global if ignoring in \
                 instead into is it its last local me middle mod my ninth not of on onto or out over prop property \
                 put ref reference repeat return returning script second set seventh since sixth some tell tenth \
                 that the then third through thru timeout times to transaction try until where while whose with \
                 without",
            co: "true false missing",
            flags: ICASE | NEST,
            ..CODE
        },
    ),
    (
        "nsis",
        Grammar {
            line: &[";", "#"],
            block: C_BLOCK,
            quotes: &[q("\"", "\"", 0), q("'", "'", LEFT), q("`", "`", 0)],
            rules: &[rule("!", K::Meta, WORD), rule("[", K::Head, LINE)],
            sigils: &[(b'$', K::Var)],
            kw: "section sectionend function functionend page uninstpage name outfile installdir installdirregkey \
                 requestexecutionlevel setoutpath file writeregstr writeuninstaller delete rmdir createshortcut \
                 createdirectory messagebox goto call exec execwait strcpy strcmp intop pop push var setcompressor \
                 showinstdetails sectiongroup sectiongroupend abort quit return ifsilent iffileexists detailprint \
                 unicode icon brandingtext source destdir flags",
            flags: ICASE | COMMENT_WS | KEY_EQ,
            ..CODE
        },
    ),
    // ---- data, as its source is shown ----
    (
        "json jsonl geojson ipynb json5 hjson",
        Grammar {
            line: &["//", "#"],
            block: C_BLOCK,
            quotes: STR,
            co: "true false null",
            flags: KEY_STR | KEY_COLON,
            ..CODE
        },
    ),
    (
        "yaml",
        Grammar {
            line: HASH,
            quotes: STR_CONF,
            rules: &[
                rule("---", K::Meta, LINE | COL0),
                rule("...", K::Meta, LINE | COL0),
                rule("%", K::Meta, LINE | COL0),
            ],
            sigils: &[(b'&', K::Var), (b'*', K::Var), (b'!', K::Type)],
            co: "true false null yes no on off",
            cont: ".-/",
            flags: KEY_COLON | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "toml",
        Grammar {
            line: HASH,
            quotes: &[q("\"\"\"", "\"\"\"", ESC | MULTI), q("'''", "'''", MULTI), q("\"", "\"", ESC), q("'", "'", 0)],
            rules: &[rule("[", K::Head, LINE)],
            co: "true false inf nan",
            cont: ".-",
            flags: KEY_EQ | COMMENT_WS,
            ..CODE
        },
    ),
    ("ini env", Grammar { rules: &[rule("[", K::Head, LINE)], ..CONF }),
    ("xml svg", XML),
    (
        "diff",
        Grammar {
            rules: &[
                rule("@@", K::Meta, LINE | COL0),
                rule("+++", K::Head, LINE | COL0),
                rule("---", K::Head, LINE | COL0),
                rule("diff ", K::Head, LINE | COL0),
                rule("index ", K::Meta, LINE | COL0),
                rule("+", K::String, LINE | COL0),
                rule("-", K::Keyword, LINE | COL0),
            ],
            ..PROSE_G
        },
    ),
];
