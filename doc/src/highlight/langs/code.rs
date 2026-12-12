//! The grammars of the text pack's programming languages.

use super::*;

/// Python's kin: `#`, triple quotes, decorators.
const PY: Grammar = Grammar {
    line: HASH,
    quotes: STR_PY,
    sigils: &[(b'@', K::Meta)],
    co: "True False None",
    defs: "def class",
    prefix: "rbfuRBFU",
    flags: FUNC | CAPS,
    ..CODE
};
/// The ML family: `(* *)` nested, `'a'` characters, primes in names.
const ML: Grammar = Grammar { block: ML_BLOCK, quotes: STR_CHAR, cont: "'", flags: CAPS | NEST, ..CODE };
/// Shells: `#` where a word starts, `$name`, here-documents.
const SH: Grammar = Grammar { line: HASH, quotes: STR_SH, sigils: &[(b'$', K::Var)], flags: FUNC | COMMENT_WS, ..CODE };

const VERILOG_KW: &str = "always always_comb always_ff always_latch and assert assign automatic begin case casex casez \
                          class default defparam disable else end endcase endclass endfunction endgenerate \
                          endinterface endmodule endpackage endtask enum extends final for forever fork function \
                          generate genvar if iff import initial inout input interface join localparam modport module \
                          negedge new not or output package parameter posedge property repeat return static struct \
                          task typedef union unique virtual wait while xor xnor nand nor buf";

pub(super) static LANGS: &[(&str, Grammar)] = &[
    // ---- shells ----
    (
        "fish",
        Grammar {
            kw: "and begin break case continue else end for function if in not or return set switch while builtin \
                 command exec source",
            bi: "echo printf read cd pwd test string math status abbr alias bind commandline complete contains count \
                 emit eval fish_config funced funcsave functions history isatty random set_color type ulimit true \
                 false",
            defs: "function",
            ..SH
        },
    ),
    (
        "csh",
        Grammar {
            kw: "alias breaksw case default else end endif endsw exit foreach goto if onintr repeat set setenv shift \
                 source switch then unalias unset unsetenv while",
            bi: "echo cd pwd pushd popd rehash limit umask",
            ..SH
        },
    ),
    (
        "nushell",
        Grammar {
            kw: "alias break catch const continue def else export extern for hide if in let loop match module mut \
                 overlay return source try use where while",
            bi: "echo print ls cd open save get select each filter sort-by str length lines split from to into",
            co: "true false null",
            cont: "-",
            defs: "def",
            ..SH
        },
    ),
    (
        "elvish",
        Grammar {
            kw: "and break catch continue coalesce del elif else except finally fn for if or pragma return set tmp \
                 try use var while",
            bi: "echo put print each all range keys has-key",
            cont: "-",
            defs: "fn",
            ..SH
        },
    ),
    ("xonsh", Grammar { sigils: &[(b'@', K::Meta), (b'$', K::Var)], kw: PY_KW, bi: PY_BI, ..PY }),
    // ---- Python's kin ----
    (
        "cython mojo",
        Grammar {
            kw: "and as assert async await break class continue def del elif else except finally for from global if \
                 import in is lambda nonlocal not or pass raise return try while with yield cdef cpdef cimport \
                 ctypedef struct union enum extern public readonly inline nogil gil fn let var alias trait inout \
                 owned borrowed raises",
            ty: "int long float double char short unsigned signed void bint object size_t Py_ssize_t Int Float Bool \
                 String",
            bi: PY_BI,
            defs: "def cdef cpdef class fn struct trait",
            ..PY
        },
    ),
    (
        "vyper",
        Grammar {
            kw: "and as assert break continue def elif else event for from if implements import in interface not or \
                 pass raise return struct while log flag enum",
            ty: "address bool bytes32 bytes4 int128 int256 uint8 uint256 decimal String Bytes DynArray HashMap",
            bi: "self msg block tx constant immutable public private external internal view pure payable \
                 nonreentrant send raw_call keccak256 sha256 empty len convert",
            defs: "def event struct interface",
            ..PY
        },
    ),
    (
        "janet",
        Grammar {
            line: HASH,
            kw: "def defn defn- defmacro defglobal var varfn set fn let if when unless cond case match do for while \
                 each loop break try import quote and or not",
            co: "true false nil",
            defs: "defn defn- defmacro varfn",
            ..LISP
        },
    ),
    (
        "hy fennel",
        Grammar {
            kw: "defn defn- defmacro def defclass defmain setv fn lambda let local global var set if when unless cond \
                 case match do for while each import require include try catch except finally raise with quote \
                 return and or not macro macros values tset doto collect icollect accumulate varfn defglobal \
                 varglobal loop break",
            co: "true false nil True False None",
            defs: "defn defn- defmacro defclass fn macro varfn",
            ..LISP
        },
    ),
    // ---- JavaScript's kin ----
    (
        "coffeescript livescript",
        Grammar {
            line: HASH,
            block: &[("###", "###")],
            quotes: &[
                q("\"\"\"", "\"\"\"", ESC | MULTI),
                q("'''", "'''", ESC | MULTI),
                q("\"", "\"", ESC | MULTI),
                q("'", "'", ESC | MULTI),
            ],
            sigils: &[(b'@', K::Var)],
            kw: "and await break by case catch class continue debugger default delete do else export extends finally \
                 for from function if import in instanceof is isnt loop new no not of off on or own return super \
                 switch then this throw try typeof unless until when while yes yield let const var it that",
            bi: JS_BI,
            co: "true false null undefined NaN Infinity",
            defs: "class",
            flags: FUNC | CAPS | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "actionscript",
        Grammar {
            kw: "as break case catch class const continue default delete do dynamic each else extends final finally \
                 for function get if implements import in include instanceof interface internal is namespace native \
                 new override package private protected public return set static super switch this throw try typeof \
                 use var void while with",
            ty: "int uint Number String Boolean Object Array void",
            co: JS_CO,
            defs: "function class",
            ..JS
        },
    ),
    (
        "rescript reason",
        Grammar {
            quotes: &[q("\"", "\"", ESC), q("`", "`", MULTI), q("'", "'", CHAR)],
            sigils: &[(b'@', K::Meta), (b'%', K::Meta)],
            kw: "and as assert async await catch constraint else exception external for fun if in include lazy let \
                 module mutable of open private rec switch try type when while with downto to",
            ty: "int float bool string unit char array list option promise",
            co: "true false None Some Ok Error",
            cont: "'",
            flags: FUNC | CAPS | NEST,
            ..C
        },
    ),
    (
        "jsonnet",
        Grammar {
            line: &["//", "#"],
            quotes: &[q("|||", "|||", MULTI), q("\"", "\"", ESC), q("'", "'", ESC), q("@\"", "\"", TWICE)],
            kw: "assert else error for function if import importstr importbin in local tailstrict then self super",
            bi: "std",
            co: "true false null",
            flags: FUNC | KEY_COLON | KEY_STR,
            ..C
        },
    ),
    (
        "imba",
        Grammar {
            line: HASH,
            block: &[("###", "###")],
            quotes: STR_JS,
            sigils: &[(b'@', K::Meta)],
            kw: "and await begin break by case catch class const continue css def do elif else export extend \
                 finally for from get global if import in is isa isnt let loop module new not of or prop return \
                 self set static super switch tag then throw try typeof unless until var when while yield",
            co: JS_CO,
            cont: "-",
            defs: "def tag class",
            flags: FUNC | CAPS | COMMENT_WS,
            ..CODE
        },
    ),
    // ---- the C family ----
    (
        "opencl metal",
        Grammar {
            rules: PREPROC,
            kw: "__kernel kernel __global global __local local __constant constant __private private __read_only \
                 read_only __write_only write_only auto break case const continue default do else enum extern for \
                 goto if inline register restrict return sizeof static struct switch typedef union volatile while \
                 using namespace template class public vertex fragment",
            ty: "void bool char uchar short ushort int uint long ulong float double half size_t float2 float3 float4 \
                 float8 float16 int2 int3 int4 uint2 uint3 uint4 double2 double4 image2d_t image3d_t sampler_t \
                 event_t cl_mem float4x4 float3x3 texture2d sampler",
            co: "NULL true false",
            ..C
        },
    ),
    (
        "systemverilog",
        Grammar {
            quotes: DQ,
            rules: &[rule("`", K::Meta, WORD)],
            sigils: &[(b'$', K::Builtin), (b'`', K::Meta)],
            kw: VERILOG_KW,
            ty: "wire reg logic bit byte int integer shortint longint real time tri signed unsigned string void \
                 supply0 supply1",
            defs: "module function task class",
            flags: FUNC | NUM_TICK,
            ..C
        },
    ),
    (
        "c3",
        Grammar {
            sigils: &[(b'@', K::Meta), (b'$', K::Meta)],
            kw: "alias assert asm bitstruct break case catch const continue def default defer distinct do else enum \
                 extern fault fn for foreach foreach_r if import inline interface macro module nextcase return \
                 static struct switch tlocal try typedef union var while",
            ty: "void bool char ichar short ushort int uint long ulong int128 uint128 isz usz float double float128 \
                 any anyfault typeid iptr uptr String",
            co: "true false null",
            defs: "fn macro",
            flags: FUNC | CAPS | NEST,
            ..C
        },
    ),
    (
        "carbon",
        Grammar {
            kw: "abstract adapt addr alias and api as auto base break case choice class constraint continue default \
                 destructor else extend final fn for forall friend if impl impls import in interface let library \
                 like match namespace not observe or override package partial private protected return returned \
                 Self template then var virtual where while",
            ty: "bool i8 i16 i32 i64 u8 u16 u32 u64 f32 f64 String type",
            co: "true false",
            defs: "fn",
            ..C
        },
    ),
    (
        "chapel",
        Grammar {
            kw: "align as atomic begin borrowed break by catch class cobegin coforall config const continue defer \
                 delete dmapped do else enum except export extern for forall forwarding if import in index inline \
                 inout iter label lambda let local module new nil noinit on only otherwise out override owned param \
                 private proc prototype public record reduce ref require return scan select serial shared sparse \
                 subdomain sync then this throw throws try type union unmanaged use var when where while with yield \
                 zip",
            ty: "bool int uint real imag complex string bytes range domain void locale",
            co: "true false",
            defs: "proc iter",
            ..C
        },
    ),
    (
        "odin",
        Grammar {
            quotes: &[q("\"", "\"", ESC), q("`", "`", MULTI), q("'", "'", CHAR)],
            sigils: &[(b'@', K::Meta), (b'#', K::Meta)],
            kw: "align_of auto_cast bit_set break case cast context continue defer distinct do dynamic else enum \
                 fallthrough for foreign if import in map matrix not_in offset_of or_else or_return package proc \
                 return size_of struct switch transmute typeid union using when where",
            ty: "bool b8 int i8 i16 i32 i64 uint u8 u16 u32 u64 uintptr f16 f32 f64 complex64 complex128 rune \
                 string cstring rawptr any",
            co: "true false nil",
            flags: FUNC | CAPS | NEST,
            ..C
        },
    ),
    (
        "hare",
        Grammar {
            sigils: &[(b'@', K::Meta)],
            kw: "abort align alloc append as assert break case const continue def defer delete done else enum \
                 export fn for free if insert is len let match never nullable offset opaque return static struct \
                 switch type union use vaarg vaend valist vastart yield",
            ty: "bool i8 i16 i32 i64 u8 u16 u32 u64 int uint size uintptr f32 f64 rune str void",
            co: "true false null",
            defs: "fn",
            flags: FUNC,
            ..C
        },
    ),
    (
        "vlang",
        Grammar {
            quotes: &[q("\"", "\"", ESC), q("'", "'", ESC), q("`", "`", 0)],
            rules: PREPROC,
            sigils: &[(b'$', K::Meta), (b'@', K::Meta)],
            kw: "as asm assert atomic break const continue defer else enum false fn for go goto if import in \
                 interface is isreftype lock match module mut none or pub return rlock select shared sizeof spawn \
                 static struct true type typeof union unsafe volatile",
            ty: "bool string i8 i16 int i64 i128 u8 u16 u32 u64 u128 rune f32 f64 isize usize voidptr any byte",
            co: "true false none",
            defs: "fn",
            prefix: "rc",
            ..C
        },
    ),
    (
        "gleam",
        Grammar {
            block: &[],
            quotes: &[q("\"", "\"", ESC | MULTI)],
            sigils: &[(b'@', K::Meta)],
            kw: "as assert auto case const delegate derive echo else fn if implement import let macro opaque panic \
                 pub test todo type use",
            co: "True False Nil Ok Error",
            defs: "fn",
            ..C
        },
    ),
    (
        "pony",
        Grammar {
            quotes: &[q("\"\"\"", "\"\"\"", MULTI), q("\"", "\"", ESC), q("'", "'", CHAR)],
            kw: "actor addressof and as be box break class compile_error compile_intrinsic consume continue do \
                 digestof else elseif embed end error for fun if ifdef iftype in interface is isnt iso lambda let \
                 match new not object or primitive recover ref repeat return struct tag then this trait trn try \
                 type until use val var where while with xor",
            co: "true false None",
            cont: "'",
            defs: "fun be new",
            flags: FUNC | CAPS | NEST,
            ..C
        },
    ),
    (
        "hack",
        Grammar {
            line: &["//", "#"],
            quotes: &[q("\"", "\"", ESC | MULTI), q("'", "'", ESC | MULTI)],
            rules: &[rule("<?hh", K::Meta, WORD)],
            sigils: &[(b'$', K::Var)],
            kw: "abstract as async await break case catch class concurrent const continue default do echo else \
                 elseif enum extends final finally for foreach function if implements include inout instanceof \
                 insteadof interface is namespace new newtype nullable private protected public readonly require \
                 return shape static super switch throw trait try type use using where while yield",
            ty: "int float bool string void mixed arraykey num noreturn dict vec keyset nothing dynamic",
            co: "true false null",
            defs: "function class",
            flags: FUNC | CAPS | HEREDOC_ANY,
            ..C
        },
    ),
    (
        "apex",
        Grammar {
            quotes: &[q("'", "'", ESC)],
            sigils: &[(b'@', K::Meta)],
            kw: "abstract break catch class continue do else enum extends final finally for global if implements \
                 insert instanceof interface new override private protected public return static super switch this \
                 throw transient trigger try update upsert delete undelete merge virtual webservice when while with \
                 without sharing on select from where limit order by",
            ty: "blob boolean date datetime decimal double id integer long object string time void list map set \
                 sobject",
            co: "true false null",
            flags: FUNC | CAPS | ICASE,
            ..C
        },
    ),
    (
        "ballerina",
        Grammar {
            quotes: &[q("\"", "\"", ESC), q("`", "`", MULTI)],
            sigils: &[(b'@', K::Meta)],
            kw: "abstract annotation as break check checkpanic class client commit const continue default distinct \
                 do else enum error external fail final foreach fork from function if import in is isolated join \
                 let limit listener lock match new object on order panic private public readonly record remote \
                 resource retry return returns rollback select service source start transaction transactional trap \
                 type typeof var wait where while worker xmlns",
            ty: "int float decimal boolean string byte json xml map table any anydata never stream future",
            co: "true false null",
            defs: "function",
            ..C
        },
    ),
    (
        "squirrel wren",
        Grammar {
            quotes: &[q("@\"", "\"", TWICE | MULTI), q("\"", "\"", ESC), q("'", "'", CHAR)],
            kw: "as base break case catch class clone const constructor construct continue default delete do else \
                 enum extends for foreach foreign function if import in instanceof is local resume return static \
                 super switch this throw try typeof var while yield",
            co: "true false null",
            defs: "function class",
            flags: FUNC | CAPS | NEST,
            ..C
        },
    ),
    (
        "pike",
        Grammar {
            rules: PREPROC,
            kw: "break case catch class constant continue default do else enum extern final for foreach gauge \
                 global if import inherit inline lambda local nomask optional predef private protected public \
                 return sscanf static switch typedef typeof variant while",
            ty: "array float function int mapping mixed multiset object program string void",
            ..C
        },
    ),
    (
        "sourcepawn",
        Grammar {
            rules: PREPROC,
            kw: "break case const continue decl default do else enum for forward funcenum functag function if \
                 methodmap native new null operator public return sizeof static stock struct switch this typedef \
                 typeset union using view_as void while",
            ty: "int float bool char any Handle Action",
            co: "true false INVALID_HANDLE",
            ..C
        },
    ),
    (
        "lsl",
        Grammar {
            kw: "default do else for if jump return state while",
            ty: "integer float string key vector rotation list quaternion",
            co: "TRUE FALSE NULL_KEY ZERO_VECTOR ZERO_ROTATION PI",
            ..C
        },
    ),
    (
        "unrealscript",
        Grammar {
            rules: PREPROC,
            kw: "abstract array auto break case class coerce config const continue default defaultproperties \
                 delegate do else enum event exec expands extends final for foreach function if ignores import \
                 local native new operator optional out private protected public replication return simulated \
                 singular state static struct switch transient until var while within",
            ty: "bool byte float int name string vector rotator object",
            co: "true false none self super",
            defs: "function event state",
            flags: FUNC | CAPS | ICASE,
            ..C
        },
    ),
    (
        "mel",
        Grammar {
            quotes: DQ,
            sigils: &[(b'$', K::Var)],
            kw: "break case catch continue default do else for global if in proc return source switch while",
            ty: "int float string vector matrix",
            co: "true false on off yes no",
            defs: "proc",
            ..C
        },
    ),
    (
        "povray",
        Grammar {
            quotes: DQ,
            rules: PREPROC,
            kw: "camera light_source sphere box cylinder cone plane torus union difference intersection merge \
                 object texture pigment finish normal color rgb rgbf rgbt translate rotate scale location look_at \
                 angle background global_settings mesh mesh2 triangle smooth_triangle prism lathe sor blob \
                 isosurface height_field text material interior media fog sky_sphere",
            bi: "sin cos tan sqrt pow abs min max rand seed vlength vnormalize vcross vdot clock",
            co: "on off true false yes no x y z pi",
            flags: FUNC,
            ..C
        },
    ),
    (
        "shaderlab",
        Grammar {
            rules: PREPROC,
            kw: "Shader Properties SubShader Pass Tags LOD Cull ZWrite ZTest Blend Fallback CGPROGRAM ENDCG \
                 HLSLPROGRAM ENDHLSL CGINCLUDE HLSLINCLUDE Category Stencil ColorMask Offset Name UsePass GrabPass \
                 struct return if else for while void uniform const in out inout",
            ty: "float float2 float3 float4 half half2 half3 half4 fixed fixed2 fixed3 fixed4 int bool sampler2D \
                 samplerCUBE float4x4 float3x3 Color Vector Range Float Int",
            co: "true false On Off Back Front",
            ..C
        },
    ),
    (
        "gdshader",
        Grammar {
            kw: "shader_type render_mode uniform varying const in out inout struct if else for while do switch \
                 case default break continue return discard instance global group_uniforms",
            ty: "void bool int uint float vec2 vec3 vec4 ivec2 ivec3 ivec4 uvec2 uvec3 bvec2 bvec3 bvec4 mat2 mat3 \
                 mat4 sampler2D sampler3D samplerCube sampler2DArray",
            co: "true false",
            ..C
        },
    ),
    (
        "qsharp",
        Grammar {
            block: &[],
            quotes: DQ,
            kw: "adjoint and apply as auto body borrow controlled distribute elif else fail fixup for function if \
                 import in internal intrinsic invert is let mutable namespace new newtype not open operation or \
                 repeat return self set struct until use using while within",
            ty: "Int BigInt Double Bool String Qubit Result Pauli Range Unit",
            co: "true false Zero One PauliI PauliX PauliY PauliZ",
            defs: "operation function",
            ..C
        },
    ),
    (
        "dafny",
        Grammar {
            kw: "abstract allocated as assert assume break by calc case class codatatype const constructor \
                 datatype decreases else ensures exists export extends forall fresh function ghost if import in \
                 include invariant iterator label lemma match method modifies modify module nameonly new newtype \
                 old opened predicate print provides reads refines requires return returns reveal reveals static \
                 then this trait twostate type unchanged var while witness yield yields",
            ty: "bool char int nat real string object array seq set multiset map imap iset",
            co: "true false null",
            defs: "method function lemma predicate",
            ..C
        },
    ),
    (
        "linkerscript",
        Grammar {
            block: C_BLOCK,
            line: &[],
            quotes: DQ,
            kw: "ENTRY SECTIONS MEMORY OUTPUT_FORMAT OUTPUT_ARCH OUTPUT INPUT GROUP INCLUDE SEARCH_DIR STARTUP \
                 PROVIDE PROVIDE_HIDDEN KEEP ALIGN AT ADDR LOADADDR SIZEOF ORIGIN LENGTH ASSERT DEFINED EXTERN \
                 PHDRS VERSION NOLOAD COMMON DISCARD FILL BYTE SHORT LONG QUAD SORT ABSOLUTE BLOCK MAX MIN \
                 CONSTANT REGION_ALIAS TARGET",
            cont: ".",
            flags: FUNC,
            ..CODE
        },
    ),
    (
        "rc",
        Grammar {
            rules: PREPROC,
            kw: "ACCELERATORS BITMAP CURSOR DIALOG DIALOGEX FONT ICON MENU MENUEX MESSAGETABLE RCDATA STRINGTABLE \
                 VERSIONINFO BEGIN END BLOCK VALUE POPUP MENUITEM SEPARATOR CONTROL LTEXT RTEXT CTEXT PUSHBUTTON \
                 DEFPUSHBUTTON EDITTEXT COMBOBOX LISTBOX GROUPBOX CHECKBOX RADIOBUTTON SCROLLBAR CAPTION STYLE \
                 EXSTYLE LANGUAGE FILEVERSION PRODUCTVERSION FILEFLAGSMASK FILEFLAGS FILEOS FILETYPE FILESUBTYPE \
                 DISCARDABLE PRELOAD LOADONCALL MOVEABLE FIXED PURE IMPURE TEXTINCLUDE DESIGNINFO",
            ..C
        },
    ),
    (
        "tablegen",
        Grammar {
            quotes: &[q("[{", "}]", MULTI), q("\"", "\"", ESC)],
            rules: PREPROC,
            kw: "assert class def defm defset defvar field foreach if in include let multiclass then else dump",
            ty: "bit bits code dag int list string",
            co: "true false",
            defs: "def class multiclass defm",
            ..C
        },
    ),
    // ---- functional and proof languages ----
    (
        "sml",
        Grammar {
            quotes: &[q("#\"", "\"", ESC), q("\"", "\"", ESC)],
            kw: "abstype and andalso as case datatype do else end eqtype exception fn fun functor handle if in \
                 include infix infixr let local nonfix of op open orelse raise rec sharing sig signature struct \
                 structure then type val where while with withtype",
            ty: "int real bool char string unit list option",
            co: "true false nil NONE SOME",
            defs: "fun",
            ..ML
        },
    ),
    (
        "coq",
        Grammar {
            quotes: &[q("\"", "\"", TWICE | MULTI)],
            kw: "Axiom Check CoFixpoint CoInductive Compute Corollary Defined Definition End Eval Example Export \
                 Fact Fixpoint From Goal Hypothesis Import Inductive Instance Lemma Let Ltac Module Notation \
                 Opaque Open Parameter Print Proof Proposition Qed Admitted Record Remark Require Scope Search \
                 Section Structure Theorem Transparent Variable Variables as at cofix else end exists fix forall \
                 fun if in let match return then using where with",
            bi: "apply assumption auto case clear constructor destruct discriminate eauto exact induction \
                 injection intro intros inversion left omega lia reflexivity rewrite right simpl split subst \
                 symmetry trivial unfold",
            ty: "Prop Set Type nat bool list option unit",
            co: "true false O S None Some",
            defs: "Definition Fixpoint Lemma Theorem Inductive Record Example Corollary",
            ..ML
        },
    ),
    (
        "idris agda",
        Grammar {
            line: DASHES,
            block: &[("{-", "-}")],
            quotes: STR_CHAR,
            kw: "abstract case class codata constructor covering data default do dsl else export field forall \
                 hiding if implementation implicit import in infix infixl infixr instance interface let module \
                 mutual namespace of open parameters partial postulate primitive private proof public record \
                 renaming rewrite syntax then total using variable where with",
            co: "True False Nothing Just Refl",
            cont: "'",
            flags: CAPS | NEST,
            ..CODE
        },
    ),
    (
        "fstar",
        Grammar {
            line: SLASHES,
            kw: "abstract and assert assume attributes begin by class decreases effect else end ensures exception \
                 exists false forall friend fun function if in include inline instance irreducible layered_effect \
                 let match module new_effect noeq of open opaque private rec reifiable requires sub_effect then \
                 total true try type unfold val when with",
            ty: "int nat bool string unit list option prop Type",
            ..ML
        },
    ),
    (
        "isabelle",
        Grammar {
            quotes: &[q("\\<open>", "\\<close>", MULTI), q("\"", "\"", MULTI)],
            kw: "theory imports begin end lemma theorem corollary proposition definition fun function primrec \
                 datatype codatatype record typedef type_synonym abbreviation notation inductive coinductive \
                 locale class instance instantiation interpretation sublocale proof qed by apply done oops sorry \
                 assume show have hence thus obtain fix from with using unfolding then next where and is if case \
                 of let in fixes assumes shows defines text section subsection chapter declare lemmas",
            defs: "lemma theorem definition fun primrec",
            ..ML
        },
    ),
    (
        "dhall",
        Grammar {
            line: DASHES,
            block: &[("{-", "-}")],
            quotes: &[q("''", "''", MULTI), q("\"", "\"", ESC)],
            kw: "let in if then else merge with as using forall assert toMap missing showConstructor",
            ty: "Bool Natural Integer Double Text List Optional Type Kind Sort Date Time",
            co: "True False None Some",
            flags: CAPS | NEST | KEY_EQ,
            ..CODE
        },
    ),
    (
        "koka",
        Grammar {
            quotes: &[q("\"", "\"", ESC), q("'", "'", CHAR)],
            kw: "abstract alias as co con ctl effect else elif exists extern final fn forall fun handle handler if \
                 import in infix infixl infixr inline linear match module named noinline open override pub rec \
                 return struct then type val value var with",
            co: "True False",
            cont: "'-",
            defs: "fun fn",
            ..C
        },
    ),
    (
        "roc",
        Grammar {
            line: HASH,
            quotes: &[q("\"\"\"", "\"\"\"", MULTI), q("\"", "\"", ESC), q("'", "'", CHAR)],
            kw: "app as crash dbg else expect exposes if import imports interface is module package packages \
                 platform provides requires return then to when where with",
            flags: CAPS | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "unison",
        Grammar {
            line: DASHES,
            block: &[("{-", "-}")],
            quotes: STR_CHAR,
            kw: "ability alias cases do else forall handle if in infix infixl infixr let match namespace structural \
                 then type unique use where with",
            co: "true false",
            cont: "'",
            flags: CAPS | NEST,
            ..CODE
        },
    ),
    (
        "futhark",
        Grammar {
            line: DASHES,
            quotes: STR_CHAR,
            kw: "assert case def do else entry for if import in include let local loop match module open then \
                 type val while with",
            ty: "i8 i16 i32 i64 u8 u16 u32 u64 f16 f32 f64 bool",
            co: "true false",
            cont: "'",
            defs: "def entry let",
            flags: CAPS,
            ..CODE
        },
    ),
    (
        "tla",
        Grammar {
            line: &["\\*"],
            block: ML_BLOCK,
            quotes: DQ,
            rules: &[rule("----", K::Head, LINE), rule("====", K::Head, LINE)],
            kw: "ASSUME ASSUMPTION AXIOM CASE CHOOSE CONSTANT CONSTANTS DOMAIN ELSE ENABLED EXCEPT EXTENDS IF IN \
                 INSTANCE LET LOCAL MODULE OTHER SUBSET THEN THEOREM UNCHANGED UNION VARIABLE VARIABLES WITH \
                 LAMBDA RECURSIVE PROOF BY DEF DEFS OBVIOUS OMITTED QED",
            co: "TRUE FALSE BOOLEAN STRING Nat Int",
            flags: FUNC | NEST,
            ..CODE
        },
    ),
    // ---- Lisps ----
    (
        "elisp",
        Grammar {
            kw: "defun defmacro defvar defconst defcustom defgroup defalias defsubst defface define-minor-mode \
                 define-derived-mode lambda let let* if when unless cond progn prog1 setq setq-default setf while \
                 dolist dotimes and or not quote function save-excursion save-restriction interactive require \
                 provide use-package with-current-buffer condition-case unwind-protect pcase add-hook \
                 global-set-key define-key declare",
            co: "t nil",
            defs: "defun defmacro defsubst defalias define-minor-mode define-derived-mode",
            ..LISP
        },
    ),
    (
        "racket",
        Grammar {
            rules: &[rule("#lang", K::Meta, LINE)],
            kw: "define define-syntax define-syntax-rule define-values define-struct struct lambda λ let let* \
                 letrec let-values if cond case when unless do begin set! quote quasiquote unquote and or not \
                 else syntax-rules require provide module module+ match for for/list for/fold for/hash \
                 parameterize with-handlers class send new define/contract",
            co: "#t #f #true #false null",
            start: "*+-/<=>!?&%#",
            defs: "define define-syntax-rule",
            ..LISP
        },
    ),
    (
        "smt2 pddl",
        Grammar {
            block: &[],
            kw: "assert check-sat check-sat-assuming declare-const declare-fun declare-sort declare-datatypes \
                 define-fun define-fun-rec define-sort exit get-model get-value get-unsat-core pop push set-info \
                 set-logic set-option forall exists let ite and or not define domain problem",
            co: "true false sat unsat",
            ..LISP
        },
    ),
    // ---- array languages ----
    ("apl", Grammar { line: &["⍝"], quotes: SQ_TWICE, sigils: &[(b':', K::Keyword)], flags: 0, ..CODE }),
    (
        "j",
        Grammar {
            line: &["NB."],
            quotes: SQ_TWICE,
            kw: "if. do. else. elseif. end. for. while. whilst. try. catch. select. case. fcase. return. assert. break. continue. throw.",
            cont: ".",
            ..CODE
        },
    ),
    (
        "bqn uiua",
        Grammar {
            line: HASH,
            quotes: &[q("\"", "\"", TWICE | MULTI), q("'", "'", CHAR)],
            sigils: &[(b'@', K::Const)],
            ..CODE
        },
    ),
    // ---- classics ----
    (
        "eiffel",
        Grammar {
            line: DASHES,
            quotes: &[q("\"", "\"", 0), q("'", "'", CHAR)],
            kw: "across agent alias all and as assign attached attribute check class convert create debug \
                 deferred detachable do else elseif end ensure expanded export external feature from frozen if \
                 implies inherit inspect invariant like local loop not note obsolete old once only or prefix \
                 redefine rename require rescue retry select separate then undefine until variant when xor",
            co: "true false void current result precursor",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    (
        "smalltalk",
        Grammar {
            block: &[("\"", "\"")],
            quotes: &[q("'", "'", TWICE | MULTI)],
            sigils: &[(b'#', K::Const)],
            kw: "self super thisContext",
            co: "true false nil",
            cont: ":",
            flags: CAPS,
            ..CODE
        },
    ),
    (
        "forth",
        Grammar {
            line: &["\\ "],
            block: &[("( ", ")")],
            quotes: &[q(".\" ", "\"", 0), q("s\" ", "\"", 0), q("S\" ", "\"", 0), q("abort\" ", "\"", 0)],
            defs: ":",
            kw: ": ; if else then do loop +loop begin until while repeat again case of endof endcase exit \
                 recurse variable constant create does> value to immediate postpone",
            bi: "dup drop swap over rot nip tuck pick roll emit cr type key and or xor invert negate abs min max \
                 mod allot cells here",
            start: ":;+-*/<>=!@.,?#'",
            cont: ":;+-*/<>=!@.,?#'\"",
            flags: ICASE,
            ..CODE
        },
    ),
    (
        "factor",
        Grammar {
            line: &["! ", "#! "],
            quotes: &[q("\"", "\"", ESC)],
            kw: "USING: USE: IN: : ; :: M: M:: MACRO: GENERIC: TUPLE: SYMBOL: SYMBOLS: CONSTANT: DEFER: MIXIN: \
                 INSTANCE: PRIVATE> <PRIVATE SINGLETON: UNION: PREDICATE: MAIN: if when unless each map filter \
                 reduce dup drop swap over rot dip keep bi tri call curry compose",
            co: "t f",
            start: ":;<>+-*/=!?.#",
            cont: ":;<>+-*/=!?.#",
            ..CODE
        },
    ),
    (
        "logo",
        Grammar {
            line: SEMI,
            quotes: &[],
            sigils: &[(b':', K::Var), (b'"', K::String)],
            kw: "to end repeat forever if ifelse while until for foreach make local localmake output op stop \
                 forward fd back bk left lt right rt penup pu pendown pd home clearscreen cs setxy setheading \
                 seth setpencolor setpc hideturtle ht showturtle st print pr show type",
            defs: "to",
            flags: ICASE,
            ..CODE
        },
    ),
    (
        "rexx",
        Grammar {
            line: DASHES,
            block: C_BLOCK,
            quotes: STR_TWICE,
            kw: "address arg call do drop else end exit expose forever if interpret iterate leave nop numeric \
                 options otherwise parse procedure pull push queue return say select signal then to trace until \
                 upper use when while with by for",
            flags: ICASE | FUNC | NEST,
            ..CODE
        },
    ),
    (
        "io",
        Grammar {
            line: &["//", "#"],
            block: C_BLOCK,
            quotes: &[q("\"\"\"", "\"\"\"", MULTI), q("\"", "\"", ESC)],
            kw: "if ifTrue ifFalse ifNil ifNonNil else elseif then for foreach while loop break continue return \
                 method block clone do setSlot newSlot getSlot try catch raise super self proto",
            bi: "Object List Map Number String Sequence File Lobby System",
            co: "true false nil",
            flags: FUNC | CAPS,
            ..CODE
        },
    ),
    (
        "moonscript",
        Grammar {
            line: DASHES,
            quotes: STR,
            sigils: &[(b'@', K::Var)],
            kw: "and break class continue do else elseif export extends for from if import in local not or \
                 return switch then unless using when while with",
            bi: "print pairs ipairs require setmetatable getmetatable tostring tonumber type table string math \
                 self super",
            co: "true false nil",
            defs: "class",
            flags: FUNC | CAPS | LUA,
            ..CODE
        },
    ),
    (
        "luau teal",
        Grammar {
            line: DASHES,
            quotes: STR_JS,
            kw: "and break continue do else elseif end export for function global if in local not or record \
                 enum repeat return then type typeof until while interface where is",
            ty: "any boolean number string thread table nil never unknown integer",
            bi: "assert error getmetatable ipairs next pairs pcall print rawequal rawget rawset require select \
                 setmetatable tonumber tostring xpcall math os coroutine debug utf8 self game script workspace",
            co: "true false",
            defs: "function",
            flags: FUNC | LUA | CAPS,
            ..CODE
        },
    ),
    // ---- science, statistics, numerics ----
    (
        "matlab",
        Grammar {
            line: &["%", "#"],
            block: &[("%{", "%}")],
            quotes: &[q("\"", "\"", TWICE), Q { open: "'", close: "'", kind: K::String, how: TWICE | LEFT }],
            kw: "break case catch classdef continue else elseif end endfunction endif endwhile endfor enumeration \
                 events for function global if methods otherwise parfor persistent properties return spmd switch \
                 try until unwind_protect while do",
            bi: "zeros ones eye rand randn size length numel disp fprintf sprintf plot figure hold xlabel ylabel \
                 title legend linspace abs sqrt sum mean max min find isempty strcmp num2str cell struct \
                 cellfun arrayfun reshape repmat",
            co: "true false pi inf nan eps",
            defs: "function",
            flags: FUNC,
            ..CODE
        },
    ),
    (
        "scilab",
        Grammar {
            line: SLASHES,
            quotes: STR_TWICE,
            kw: "break case catch continue do else elseif end endfunction for function if pause resume return \
                 select then try while",
            bi: "disp printf mprintf zeros ones eye rand size length plot plot2d sum mean max min sqrt abs",
            co: "%t %f %T %F %pi %e %inf %nan %i",
            start: "%",
            defs: "function",
            flags: FUNC,
            ..CODE
        },
    ),
    (
        "stata",
        Grammar {
            line: &["//"],
            block: C_BLOCK,
            quotes: &[q("`\"", "\"'", MULTI), q("\"", "\"", 0)],
            rules: &[rule("*", K::Comment, LINE)],
            sigils: &[(b'$', K::Var)],
            kw: "by bysort capture cap clear collapse compress count describe destring display di do drop egen \
                 else end eststo esttab foreach forvalues generate gen global if in keep label list local merge \
                 mata order preserve program quietly qui recode regress reg rename replace reshape restore \
                 return save set sort summarize sum tabulate tab tempfile tempvar use version while xtreg \
                 append encode decode duplicates assert noisily",
            defs: "program",
            flags: FUNC,
            ..CODE
        },
    ),
    (
        "sas",
        Grammar {
            block: C_BLOCK,
            quotes: STR_TWICE,
            rules: &[rule("*", K::Comment, LINE)],
            sigils: &[(b'%', K::Meta), (b'&', K::Var)],
            kw: "data proc run quit set merge by if then else do end output keep drop where retain length \
                 format informat label input infile datalines cards array libname filename options title \
                 footnote class var model tables select from as create table order group having join on \
                 left right inner outer to until while not and or in",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    (
        "wolfram",
        Grammar {
            block: ML_BLOCK,
            quotes: &[q("\"", "\"", ESC | MULTI)],
            kw: "Module Block With If Which Switch While For Do Table Map Apply Function Return Break Continue \
                 Throw Catch Begin End BeginPackage EndPackage Needs Get Set SetDelayed Rule RuleDelayed \
                 Condition Pattern Blank",
            bi: "Plot Plot3D Solve NSolve DSolve Integrate D Sum Product Limit Series Simplify FullSimplify \
                 Expand Factor Print Length Range List Sin Cos Exp Log Sqrt",
            co: "True False Null Pi E I Infinity None All Automatic",
            cont: "`$",
            flags: NEST | CAPS,
            ..CODE
        },
    ),
    (
        "gnuplot",
        Grammar {
            line: HASH,
            quotes: STR,
            kw: "plot splot replot set unset show reset load save call pause print fit using with title \
                 notitle lines points linespoints boxes impulses dots steps errorbars axes smooth index every \
                 if else do for while in exit quit bind cd pwd",
            bi: "sin cos tan exp log log10 sqrt abs rand column stringcolumn strcol sprintf",
            co: "pi NaN",
            flags: FUNC | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "minizinc",
        Grammar {
            line: PERCENT,
            block: C_BLOCK,
            quotes: DQ,
            kw: "ann annotation any array constraint diff div else elseif endif enum function if in include \
                 intersect let list maximize minimize mod not of op opt output par predicate record satisfy \
                 set solve subset superset symdiff test then tuple type union var where xor",
            ty: "bool int float string",
            co: "true false",
            flags: FUNC,
            ..CODE
        },
    ),
    (
        "gams",
        Grammar {
            quotes: STR,
            rules: &[
                Rule { at: "$ontext", to: "$offtext", kind: K::Comment, how: BLOCK | COL0 },
                rule("*", K::Comment, LINE | COL0),
                rule("$", K::Meta, WORD | COL0),
            ],
            kw: "set sets alias parameter parameters scalar scalars table variable variables positive negative \
                 binary integer free equation equations model solve using minimizing maximizing display option \
                 options loop if else elseif while for repeat until sum prod smin smax abort file put putclose \
                 lp nlp mip minlp all",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    // ---- low level ----
    (
        "llvm mlir",
        Grammar {
            line: SEMI,
            block: &[],
            quotes: DQ,
            sigils: &[(b'%', K::Var), (b'@', K::Func), (b'!', K::Meta), (b'#', K::Meta), (b'^', K::Const)],
            kw: "define declare global constant private internal external linkonce weak common appending \
                 unnamed_addr local_unnamed_addr dso_local align to target datalayout triple source_filename \
                 attributes module asm section gc prefix personality ret br switch indirectbr invoke resume \
                 unreachable add fadd sub fsub mul fmul udiv sdiv fdiv urem srem frem shl lshr ashr and or xor \
                 extractelement insertelement shufflevector extractvalue insertvalue alloca load store fence \
                 cmpxchg atomicrmw getelementptr trunc zext sext fptrunc fpext fptoui fptosi uitofp sitofp \
                 ptrtoint inttoptr bitcast addrspacecast icmp fcmp phi select call tail musttail va_arg \
                 landingpad nsw nuw exact inbounds volatile eq ne ugt uge ult ule sgt sge slt sle noundef \
                 nonnull nocapture readonly writeonly func return",
            ty: "void i1 i8 i16 i32 i64 i128 half float double fp128 ptr label metadata token x86_fp80 f32 f64 \
                 index tensor memref",
            co: "true false null undef poison zeroinitializer",
            start: ".",
            cont: ".",
            ..CODE
        },
    ),
    (
        "smali",
        Grammar {
            line: HASH,
            quotes: STR_CHAR,
            rules: &[rule(".", K::Meta, WORD), rule(":", K::Key, WORD)],
            kw: "public private protected static final synthetic abstract constructor native interface bridge \
                 varargs volatile transient synchronized enum annotation",
            co: "true false null",
            cont: "-/",
            flags: COMMENT_WS,
            ..CODE
        },
    ),
    (
        "cil",
        Grammar {
            line: SLASHES,
            block: C_BLOCK,
            quotes: STR,
            rules: &[rule(".", K::Meta, WORD)],
            kw: "public private family assembly static instance virtual abstract sealed extern auto ansi \
                 beforefieldinit cil managed hidebysig specialname rtspecialname extends implements class \
                 valuetype nop ret call callvirt newobj ldstr ldarg ldloc stloc ldc br brtrue brfalse beq bne \
                 pop dup add sub mul div box unbox throw ldfld stfld ldsfld stsfld",
            ty: "void bool char int8 int16 int32 int64 uint8 uint16 uint32 uint64 float32 float64 string object \
                 native",
            cont: ".",
            flags: KEY_COLON,
            ..CODE
        },
    ),
    (
        "devicetree",
        Grammar {
            quotes: DQ,
            rules: &[
                rule("#include", K::Meta, WORD),
                rule("/dts-v1/", K::Meta, WORD),
                rule("/include/", K::Meta, WORD),
            ],
            sigils: &[(b'&', K::Var)],
            co: "okay disabled",
            cont: ",-#@",
            flags: KEY_EQ,
            ..C
        },
    ),
    (
        "spice",
        Grammar {
            line: &[";", "$ "],
            quotes: STR,
            rules: &[rule("*", K::Comment, LINE | COL0), rule(".", K::Keyword, WORD), rule("+", K::Op, WORD | COL0)],
            co: "dc ac tran pulse sin pwl exp",
            flags: ICASE,
            ..CODE
        },
    ),
    // ---- business and mainframe ----
    (
        "abap",
        Grammar {
            line: &["\""],
            quotes: &[q("'", "'", TWICE), q("`", "`", TWICE), q("|", "|", ESC)],
            rules: &[rule("*", K::Comment, LINE | COL0)],
            kw: "and append as assign at authority-check begin by call case catch check class clear close commit \
                 concatenate condense constants continue create data define delete describe do else elseif end \
                 endat endcase endclass enddo endform endfunction endif endinterface endloop endmethod \
                 endmodule endselect endtry endwhile exit export exporting field-symbols for form from function \
                 get if import importing in include insert interface into is loop message method methods modify \
                 module move new not of or perform public private protected raise read receiving refresh report \
                 return returning select set sort split start-of-selection table tables then to try type types \
                 update using value when where while with write changing implementation definition ref inheriting \
                 final abstract raising",
            co: "abap_true abap_false space initial sy-subrc",
            cont: "-",
            defs: "method form function class",
            flags: ICASE | COMMENT_WS,
            ..CODE
        },
    ),
    (
        "xbase",
        Grammar {
            line: &["//", "&&"],
            block: C_BLOCK,
            quotes: &[q("\"", "\"", 0), q("'", "'", 0), q("[", "]", LEFT)],
            rules: &[rule("*", K::Comment, LINE), rule("#", K::Meta, WORD), rule("note", K::Comment, LINE)],
            kw: "function procedure return local private public static memvar field if else elseif endif do \
                 while enddo for to step next exit loop case otherwise endcase begin sequence recover end use \
                 select go goto skip seek locate continue replace with append blank delete recall pack zap \
                 index on set store clear close say get read class endclass method data var inherit from \
                 parameters request announce init external",
            co: ".t. .f. nil",
            defs: "function procedure method",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    (
        "pli",
        Grammar {
            block: C_BLOCK,
            quotes: STR_TWICE,
            kw: "allocate begin by call close declare dcl display do else end entry exit free get go goto if \
                 leave on open proc procedure put read return returns revert rewrite select signal stop then to \
                 until when while write otherwise options main static automatic based controlled file",
            ty: "fixed float binary bin decimal dec char character bit pointer ptr varying",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    (
        "jcl",
        Grammar {
            rules: &[
                rule("//*", K::Comment, LINE | COL0),
                rule("/*", K::Meta, LINE | COL0),
                rule("//", K::Key, WORD | COL0),
            ],
            quotes: SQ_TWICE,
            kw: "JOB EXEC DD PROC PEND SET IF THEN ELSE ENDIF INCLUDE JCLLIB OUTPUT",
            bi: "DSN DISP SPACE UNIT VOL DCB SYSOUT PGM PARM CLASS MSGCLASS MSGLEVEL REGION TIME COND NOTIFY \
                 RECFM LRECL BLKSIZE DSORG",
            co: "SHR OLD NEW MOD KEEP DELETE CATLG PASS",
            ..CODE
        },
    ),
    (
        "autoit",
        Grammar {
            line: SEMI,
            quotes: STR_TWICE,
            rules: &[
                Rule { at: "#cs", to: "#ce", kind: K::Comment, how: BLOCK },
                Rule { at: "#comments-start", to: "#comments-end", kind: K::Comment, how: BLOCK },
                rule("#", K::Meta, WORD),
            ],
            sigils: &[(b'$', K::Var), (b'@', K::Const)],
            kw: "and byref case const continuecase continueloop default dim do else elseif endfunc endif \
                 endselect endswitch endwith enum exit exitloop for func global if in local next not null or \
                 redim return select static step switch then to until volatile wend while with",
            co: "true false",
            defs: "func",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    (
        "maxscript",
        Grammar {
            line: DASHES,
            block: C_BLOCK,
            quotes: &[q("@\"", "\"", 0), q("\"", "\"", ESC | MULTI)],
            sigils: &[(b'$', K::Var), (b'#', K::Const)],
            kw: "about and animate as at by case catch collect continue coordsys do else exit fn for from \
                 function global if in local macroscript mapped max not of off on or parameters persistent \
                 plugin rcmenu return rollout set struct then throw to tool try undo utility when where while \
                 with",
            co: "true false undefined unsupplied ok",
            defs: "fn function",
            flags: ICASE | FUNC,
            ..CODE
        },
    ),
    // ---- sound and stories ----
    (
        "supercollider chuck faust",
        Grammar {
            quotes: &[q("\"", "\"", ESC | MULTI), q("'", "'", ESC)],
            sigils: &[(b'\\', K::Const), (b'~', K::Var)],
            kw: "arg var classvar const this super thisProcess thisThread if while for forBy do loop collect \
                 select reject fun function return spork new class extends public private static pure repeat \
                 until else break continue import declare process with letrec where case component library \
                 environment",
            ty: "int float dur time void string complex polar Object SinOsc Out Pan2 EnvGen Env SynthDef Synth \
                 Pbind Routine Task",
            co: "true false nil inf pi now dac adc me",
            flags: FUNC | CAPS,
            ..C
        },
    ),
    (
        "renpy",
        Grammar {
            kw: "def class import from label jump call return menu scene show hide with play stop queue pause define default image \
                 transform screen init python if elif else while for in pass and or not at as behind onlayer \
                 zorder expression nvl window voice style translate text textbutton imagebutton vbox hbox frame \
                 use add key timer action",
            bi: "Character Dissolve Fade Jump Return Show Hide SetVariable renpy persistent config gui",
            defs: "label screen def class transform",
            ..PY
        },
    ),
    (
        "inform7",
        Grammar {
            block: &[("[", "]")],
            quotes: &[q("\"", "\"", MULTI)],
            kw: "is are a an the if then otherwise unless while repeat with running through let be now say \
                 instead after before carry out check report understand as to decide rule rules when every \
                 turn end try stop continue",
            co: "true false nothing",
            flags: NEST | ICASE,
            ..CODE
        },
    ),
];
