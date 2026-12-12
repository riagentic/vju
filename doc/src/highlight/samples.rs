//! A sample of every language of the text pack: what it must make of
//! its own comment, its own string and its own words.

use super::Kind::{self, *};

/// One language (or several that share a sample), a text in it, and
/// tokens that text must have.
pub type Sample = (&'static str, &'static str, &'static [(&'static str, Kind)]);

pub const CODE: &[Sample] = &[
    (
        "fish",
        "# c\nfunction hi\n  set -l x \"a $USER\"\nend",
        &[("# c", Comment), ("function", Keyword), ("hi", Func), ("\"a $USER\"", String), ("end", Keyword)],
    ),
    (
        "csh",
        "# c\nsetenv A 'b'\nforeach f ($x)\nend",
        &[("# c", Comment), ("setenv", Keyword), ("'b'", String), ("$x", Var)],
    ),
    (
        "nushell",
        "# c\ndef greet [name: string] { $\"hi ($name)\" }\nlet x = 'a'",
        &[("# c", Comment), ("def", Keyword), ("greet", Func), ("'a'", String)],
    ),
    (
        "elvish",
        "# c\nfn f {|a| put \"x\" }\nvar v = 1",
        &[("# c", Comment), ("fn", Keyword), ("f", Func), ("\"x\"", String)],
    ),
    (
        "xonsh",
        "# c\nimport os\n$PATH.append('x')",
        &[("# c", Comment), ("import", Keyword), ("$PATH", Var), ("'x'", String)],
    ),
    (
        "cython mojo",
        "# c\ncdef int f(x):\n    return \"s\"",
        &[("# c", Comment), ("cdef", Keyword), ("int", Type), ("\"s\"", String)],
    ),
    (
        "vyper",
        "# c\n@external\ndef f(a: uint256) -> bool:\n    return True",
        &[("# c", Comment), ("@external", Meta), ("def", Keyword), ("uint256", Type), ("True", Const)],
    ),
    (
        "hy fennel",
        "; c\n(defn f [x] \"doc\" (+ x 1))",
        &[("; c", Comment), ("defn", Keyword), ("f", Func), ("\"doc\"", String)],
    ),
    ("janet", "# c\n(defn f [x] \"doc\" (+ x 1))", &[("# c", Comment), ("defn", Keyword), ("\"doc\"", String)]),
    (
        "coffeescript livescript",
        "# c\n###\nblock\n###\nclass A extends B\n  f: -> \"s\"",
        &[("# c", Comment), ("###\nblock\n###", Comment), ("class", Keyword), ("A", Type), ("\"s\"", String)],
    ),
    (
        "actionscript",
        "// c\npackage { public class A { var s:String = \"x\"; } }",
        &[("// c", Comment), ("package", Keyword), ("String", Type), ("\"x\"", String)],
    ),
    (
        "rescript reason",
        "// c\nlet f = (x: int) => \"s\"\n@module external a: string = \"b\"",
        &[("// c", Comment), ("let", Keyword), ("int", Type), ("\"s\"", String), ("@module", Meta)],
    ),
    (
        "jsonnet",
        "// c\nlocal a = 'x';\n{ name: a, \"k\": |||\n  text\n||| }",
        &[("// c", Comment), ("local", Keyword), ("'x'", String), ("name", Key), ("|||\n  text\n|||", String)],
    ),
    (
        "imba",
        "# c\ntag app-root\n\tdef render\n\t\t\"s\"",
        &[("# c", Comment), ("tag", Keyword), ("def", Keyword), ("render", Func), ("\"s\"", String)],
    ),
    (
        "opencl metal",
        "// c\n__kernel void f(__global float4* a) { a[0] = 1.0f; }",
        &[("// c", Comment), ("__kernel", Keyword), ("void", Type), ("float4", Type), ("1.0f", Number)],
    ),
    (
        "systemverilog",
        "// c\nmodule m(input logic clk);\n  always_ff @(posedge clk) x <= 8'hFF;\n  initial $display(\"s\");\nendmodule",
        &[
            ("// c", Comment),
            ("module", Keyword),
            ("m", Func),
            ("logic", Type),
            ("always_ff", Keyword),
            ("8'hFF", Number),
            ("$display", Builtin),
            ("\"s\"", String),
        ],
    ),
    (
        "c3",
        "// c\nfn int main() { String s = \"x\"; return 0; }",
        &[("// c", Comment), ("fn", Keyword), ("int", Type), ("\"x\"", String)],
    ),
    (
        "carbon",
        "// c\nfn Main() -> i32 { var s: String = \"x\"; return 0; }",
        &[("// c", Comment), ("fn", Keyword), ("i32", Type), ("\"x\"", String)],
    ),
    (
        "chapel",
        "// c\nproc main() { var s: string = \"x\"; writeln(s); }",
        &[("// c", Comment), ("proc", Keyword), ("main", Func), ("string", Type), ("\"x\"", String)],
    ),
    (
        "odin",
        "// c\npackage main\nmain :: proc() { s := `raw`; x: int = 1 }",
        &[("// c", Comment), ("package", Keyword), ("proc", Keyword), ("`raw`", String), ("int", Type)],
    ),
    (
        "hare",
        "// c\nexport fn main() void = { let s: str = \"x\"; };",
        &[("// c", Comment), ("fn", Keyword), ("main", Func), ("str", Type), ("\"x\"", String)],
    ),
    (
        "vlang",
        "// c\nfn main() { s := 'x' mut n := 1 }",
        &[("// c", Comment), ("fn", Keyword), ("main", Func), ("'x'", String), ("mut", Keyword)],
    ),
    (
        "gleam",
        "// c\npub fn main() { let s = \"x\" Ok(s) }",
        &[("// c", Comment), ("pub", Keyword), ("main", Func), ("\"x\"", String), ("Ok", Const)],
    ),
    (
        "pony",
        "// c\nactor Main\n  new create(env: Env) => env.out.print(\"x\")",
        &[("// c", Comment), ("actor", Keyword), ("Main", Type), ("\"x\"", String)],
    ),
    (
        "hack",
        "<?hh // c\nfunction f(int $x): string { return \"s\"; }",
        &[("<?hh", Meta), ("// c", Comment), ("function", Keyword), ("f", Func), ("$x", Var), ("\"s\"", String)],
    ),
    (
        "apex",
        "// c\npublic class A { String s = 'x'; }",
        &[("// c", Comment), ("public", Keyword), ("String", Type), ("'x'", String)],
    ),
    (
        "ballerina",
        "// c\npublic function main() { string s = \"x\"; }",
        &[("// c", Comment), ("function", Keyword), ("main", Func), ("string", Type), ("\"x\"", String)],
    ),
    (
        "squirrel wren",
        "// c\nclass A { static f() { return \"s\" } }",
        &[("// c", Comment), ("class", Keyword), ("A", Type), ("\"s\"", String)],
    ),
    (
        "pike",
        "// c\nint main() { string s = \"x\"; return 0; }",
        &[("// c", Comment), ("int", Type), ("main", Func), ("\"x\"", String), ("return", Keyword)],
    ),
    (
        "sourcepawn",
        "// c\n#include <sourcemod>\npublic void OnPluginStart() { char s[] = \"x\"; }",
        &[("// c", Comment), ("#include", Meta), ("public", Keyword), ("\"x\"", String)],
    ),
    (
        "lsl",
        "// c\ndefault { state_entry() { string s = \"x\"; integer n = TRUE; } }",
        &[("// c", Comment), ("default", Keyword), ("string", Type), ("\"x\"", String), ("TRUE", Const)],
    ),
    (
        "unrealscript",
        "// c\nclass A extends Actor;\nfunction F() { local string S; S = \"x\"; }",
        &[("// c", Comment), ("class", Keyword), ("function", Keyword), ("F", Func), ("\"x\"", String)],
    ),
    (
        "mel",
        "// c\nglobal proc f() { string $s = \"x\"; }",
        &[("// c", Comment), ("proc", Keyword), ("f", Func), ("$s", Var), ("\"x\"", String)],
    ),
    (
        "povray",
        "// c\n#include \"colors.inc\"\nsphere { <0,1,2>, 2 pigment { color rgb 1 } }",
        &[("// c", Comment), ("#include", Meta), ("\"colors.inc\"", String), ("sphere", Keyword)],
    ),
    (
        "shaderlab",
        "// c\nShader \"X/Y\" { SubShader { Pass { } } }",
        &[("// c", Comment), ("Shader", Keyword), ("\"X/Y\"", String), ("Pass", Keyword)],
    ),
    (
        "gdshader",
        "// c\nshader_type spatial;\nuniform vec4 tint;\nvoid fragment() { ALBEDO = tint.rgb; }",
        &[("// c", Comment), ("shader_type", Keyword), ("vec4", Type), ("fragment", Func)],
    ),
    (
        "qsharp",
        "// c\noperation Hello() : Unit { Message(\"x\"); }",
        &[("// c", Comment), ("operation", Keyword), ("Hello", Func), ("Unit", Type), ("\"x\"", String)],
    ),
    (
        "dafny",
        "// c\nmethod M(x: int) returns (y: int) ensures y > 0 { y := 1; }",
        &[("// c", Comment), ("method", Keyword), ("M", Func), ("int", Type), ("ensures", Keyword)],
    ),
    (
        "linkerscript",
        "/* c */\nENTRY(_start)\nSECTIONS { .text : { *(.text) } }",
        &[("/* c */", Comment), ("ENTRY", Keyword), ("SECTIONS", Keyword)],
    ),
    (
        "rc",
        "// c\n#include \"res.h\"\nIDI_APP ICON \"app.ico\"\nSTRINGTABLE BEGIN END",
        &[("// c", Comment), ("#include", Meta), ("ICON", Keyword), ("\"app.ico\"", String)],
    ),
    (
        "tablegen",
        "// c\nclass A<int x> { string s = \"x\"; }\ndef B : A<1>;",
        &[("// c", Comment), ("class", Keyword), ("string", Type), ("\"x\"", String), ("def", Keyword)],
    ),
    (
        "sml",
        "(* c (* n *) *)\nfun f x = \"s\" ^ #\"c\"",
        &[("(* c (* n *) *)", Comment), ("fun", Keyword), ("f", Func), ("\"s\"", String)],
    ),
    (
        "coq",
        "(* c *)\nTheorem t : forall n : nat, n = n.\nProof. reflexivity. Qed.",
        &[("(* c *)", Comment), ("Theorem", Keyword), ("forall", Keyword), ("nat", Type), ("reflexivity", Builtin)],
    ),
    (
        "idris agda",
        "-- c\n{- b -}\nmodule Main where\nmain : IO ()\nmain = putStrLn \"x\"",
        &[("-- c", Comment), ("{- b -}", Comment), ("module", Keyword), ("\"x\"", String)],
    ),
    (
        "fstar",
        "(* c *)\nmodule M\nlet f (x:int) : string = \"s\" // d",
        &[("(* c *)", Comment), ("module", Keyword), ("int", Type), ("\"s\"", String), ("// d", Comment)],
    ),
    (
        "isabelle",
        "(* c *)\ntheory T imports Main begin\nlemma l: \"x = x\" by simp\nend",
        &[("(* c *)", Comment), ("theory", Keyword), ("lemma", Keyword), ("\"x = x\"", String)],
    ),
    (
        "dhall",
        "-- c\nlet x = \"s\" in { a = x, b = True }",
        &[("-- c", Comment), ("let", Keyword), ("\"s\"", String), ("True", Const)],
    ),
    (
        "koka",
        "// c\nfun main() { println(\"x\") }",
        &[("// c", Comment), ("fun", Keyword), ("main", Func), ("\"x\"", String)],
    ),
    ("roc", "# c\nmain = if x then \"s\" else \"t\"", &[("# c", Comment), ("if", Keyword), ("\"s\"", String)]),
    ("unison", "-- c\nf x = if x then \"s\" else \"t\"", &[("-- c", Comment), ("if", Keyword), ("\"s\"", String)]),
    (
        "futhark",
        "-- c\ndef f (x: i32): i32 = x + 1",
        &[("-- c", Comment), ("def", Keyword), ("f", Func), ("i32", Type)],
    ),
    (
        "tla",
        "---- MODULE M ----\n\\* c\n(* b *)\nVARIABLE x\nInit == x = \"s\"\n====",
        &[
            ("---- MODULE M ----", Head),
            ("\\* c", Comment),
            ("(* b *)", Comment),
            ("VARIABLE", Keyword),
            ("\"s\"", String),
        ],
    ),
    (
        "elisp",
        "; c\n(defun f (x) \"doc\" (interactive) (setq y 1))",
        &[("; c", Comment), ("defun", Keyword), ("f", Func), ("\"doc\"", String), ("setq", Keyword)],
    ),
    (
        "racket",
        "#lang racket\n; c\n(define (f x) \"s\")",
        &[("#lang racket", Meta), ("; c", Comment), ("define", Keyword), ("\"s\"", String)],
    ),
    (
        "smt2 pddl",
        "; c\n(define (domain d))\n(assert (= x \"s\"))",
        &[("; c", Comment), ("define", Keyword), ("assert", Keyword), ("\"s\"", String)],
    ),
    ("apl", "⍝ c\nx←'it''s'\n:If x", &[("⍝ c", Comment), ("'it''s'", String), (":If", Keyword)]),
    ("j", "NB. c\nx =: 'it''s'\nif. x do. end.", &[("NB. c", Comment), ("'it''s'", String), ("if.", Keyword)]),
    ("bqn uiua", "# c\nx ← \"s\"", &[("# c", Comment), ("\"s\"", String)]),
    (
        "eiffel",
        "-- c\nclass A feature f do print (\"s\") end end",
        &[("-- c", Comment), ("class", Keyword), ("feature", Keyword), ("\"s\"", String)],
    ),
    (
        "smalltalk",
        "\"c\"\nx := 'it''s'. y := #sym. ^self",
        &[("\"c\"", Comment), ("'it''s'", String), ("#sym", Const), ("self", Keyword)],
    ),
    (
        "forth",
        "\\ c\n( b ) : sq dup * ;\n.\" hi\"",
        &[("\\ c", Comment), ("( b )", Comment), (":", Keyword), ("sq", Func), ("dup", Builtin), (".\" hi\"", String)],
    ),
    (
        "factor",
        "! c\nUSING: io ;\n: hi ( -- ) \"s\" print ;",
        &[("! c", Comment), ("USING:", Keyword), ("\"s\"", String)],
    ),
    (
        "logo",
        "; c\nto square :n\n  repeat 4 [fd :n rt 90]\nend",
        &[("; c", Comment), ("to", Keyword), ("square", Func), (":n", Var), ("repeat", Keyword), ("90", Number)],
    ),
    ("rexx", "/* c */\nsay 'it''s'\nif x then exit", &[("/* c */", Comment), ("say", Keyword), ("'it''s'", String)]),
    (
        "io",
        "// c\nA := Object clone do( f := method(\"s\") )",
        &[("// c", Comment), ("Object", Builtin), ("method", Keyword), ("\"s\"", String)],
    ),
    (
        "moonscript",
        "-- c\nclass A extends B\n  f: => \"s\"",
        &[("-- c", Comment), ("class", Keyword), ("A", Type), ("\"s\"", String)],
    ),
    (
        "luau teal",
        "-- c\n--[[ b ]]\nlocal function f(x: number): string return \"s\" end",
        &[
            ("-- c", Comment),
            ("--[[ b ]]", Comment),
            ("local", Keyword),
            ("f", Func),
            ("number", Type),
            ("\"s\"", String),
        ],
    ),
    (
        "matlab",
        "% c\n%{\nb\n%}\nfunction y = f(x)\n  y = x' + 'it''s';\nend",
        &[("% c", Comment), ("%{\nb\n%}", Comment), ("function", Keyword), ("'it''s'", String), ("end", Keyword)],
    ),
    (
        "scilab",
        "// c\nfunction y = f(x)\n  y = \"s\"; z = %t\nendfunction",
        &[("// c", Comment), ("function", Keyword), ("\"s\"", String), ("%t", Const)],
    ),
    (
        "stata",
        "* c\n// d\nforeach v in a b { display \"s\" }",
        &[("* c", Comment), ("// d", Comment), ("foreach", Keyword), ("\"s\"", String)],
    ),
    (
        "sas",
        "* c;\n/* b */\ndata a; set b; x = 'it''s'; run;\n%macro m; %mend;",
        &[("* c;", Comment), ("/* b */", Comment), ("data", Keyword), ("'it''s'", String), ("%macro", Meta)],
    ),
    (
        "wolfram",
        "(* c *)\nf[x_] := Module[{y}, Print[\"s\"]; True]",
        &[("(* c *)", Comment), ("Module", Keyword), ("Print", Builtin), ("\"s\"", String), ("True", Const)],
    ),
    (
        "gnuplot",
        "# c\nset title \"s\"\nplot sin(x) with lines",
        &[("# c", Comment), ("set", Keyword), ("\"s\"", String), ("plot", Keyword), ("sin", Builtin)],
    ),
    (
        "minizinc",
        "% c\nvar int: x;\nconstraint x > 1;\nsolve satisfy;",
        &[("% c", Comment), ("var", Keyword), ("int", Type), ("constraint", Keyword)],
    ),
    (
        "gams",
        "* c\n$ontext\nb\n$offtext\nSet i / a, b /;\nDisplay \"s\";",
        &[("* c", Comment), ("$ontext\nb\n$offtext", Comment), ("Set", Keyword), ("\"s\"", String)],
    ),
    (
        "llvm mlir",
        "; c\ndefine i32 @main() {\n  %1 = add i32 0, 1\n  ret i32 %1\n}\n@.s = constant [2 x i8] c\"x\\00\"",
        &[
            ("; c", Comment),
            ("define", Keyword),
            ("i32", Type),
            ("@main", Func),
            ("%1", Var),
            ("ret", Keyword),
            ("@.s", Func),
        ],
    ),
    (
        "smali",
        "# c\n.class public LA;\n.method public f()V\n  const-string v0, \"s\"\n.end method",
        &[("# c", Comment), (".class", Meta), ("public", Keyword), ("\"s\"", String)],
    ),
    (
        "cil",
        "// c\n.method public static void Main() cil managed { ldstr \"s\" ret }",
        &[("// c", Comment), (".method", Meta), ("public", Keyword), ("void", Type), ("\"s\"", String)],
    ),
    (
        "devicetree",
        "/dts-v1/;\n// c\n/ { compatible = \"a,b\"; uart@1000 { status = \"okay\"; }; };",
        &[("/dts-v1/", Meta), ("// c", Comment), ("compatible", Key), ("\"a,b\"", String)],
    ),
    ("spice", "* c\nR1 in out 10k\n.tran 1n 10n\n.end", &[("* c", Comment), ("10k", Number), (".tran", Keyword)]),
    (
        "abap",
        "* c\nREPORT z. \" d\nDATA x TYPE string VALUE 'it''s'.",
        &[("* c", Comment), ("REPORT", Keyword), ("\" d", Comment), ("DATA", Keyword), ("'it''s'", String)],
    ),
    (
        "xbase",
        "* c\n// d\nFUNCTION Main()\n   LOCAL s := \"x\"\nRETURN NIL",
        &[("* c", Comment), ("// d", Comment), ("FUNCTION", Keyword), ("Main", Func), ("\"x\"", String)],
    ),
    (
        "pli",
        "/* c */\nHELLO: PROC OPTIONS(MAIN);\n  PUT LIST('it''s');\nEND HELLO;",
        &[("/* c */", Comment), ("PROC", Keyword), ("'it''s'", String), ("END", Keyword)],
    ),
    (
        "jcl",
        "//JOB1 JOB (A),'N',CLASS=A\n//* c\n//S1 EXEC PGM=IEFBR14",
        &[("//JOB1", Key), ("JOB", Keyword), ("'N'", String), ("//* c", Comment), ("EXEC", Keyword), ("PGM", Builtin)],
    ),
    (
        "autoit",
        "; c\n#cs\nb\n#ce\n#include <a.au3>\nFunc F($x)\n  Return \"s\"\nEndFunc",
        &[
            ("; c", Comment),
            ("#cs\nb\n#ce", Comment),
            ("#include", Meta),
            ("Func", Keyword),
            ("F", Func),
            ("$x", Var),
            ("\"s\"", String),
        ],
    ),
    (
        "maxscript",
        "-- c\nfn f x = ( local s = \"x\"; s )",
        &[("-- c", Comment), ("fn", Keyword), ("f", Func), ("\"x\"", String)],
    ),
    (
        "supercollider chuck faust",
        "// c\n/* b */\nvar x = \"s\";",
        &[("// c", Comment), ("/* b */", Comment), ("var", Keyword), ("\"s\"", String)],
    ),
    (
        "renpy",
        "# c\nlabel start:\n    \"Hello.\"\n    jump end",
        &[("# c", Comment), ("label", Keyword), ("start", Func), ("\"Hello.\"", String), ("jump", Keyword)],
    ),
    (
        "inform7",
        "[ c [ n ] ]\nThe Lab is a room. \"A bare lab.\"",
        &[("[ c [ n ] ]", Comment), ("is", Keyword), ("\"A bare lab.\"", String)],
    ),
];

pub const CONF: &[Sample] = &[
    (
        "nginx",
        "# c\nserver {\n  listen 80;\n  root \"/var/www\";\n  set $x 1;\n}",
        &[
            ("# c", Comment),
            ("server", Keyword),
            ("listen", Key),
            ("80", Number),
            ("\"/var/www\"", String),
            ("$x", Var),
        ],
    ),
    (
        "apache",
        "# c\n<VirtualHost *:80>\n  ServerName \"x\"\n</VirtualHost>",
        &[("# c", Comment), ("<VirtualHost", Tag), ("ServerName", Key), ("\"x\"", String)],
    ),
    (
        "caddy",
        "# c\nexample.com {\n  reverse_proxy localhost:8080\n  respond \"hi\"\n}",
        &[("# c", Comment), ("example.com", Key), ("reverse_proxy", Key), ("\"hi\"", String)],
    ),
    (
        "crontab",
        "# c\nMAILTO=\"a\"\n@daily /bin/x\n0 5 * * 1 /bin/y",
        &[("# c", Comment), ("MAILTO", Key), ("\"a\"", String), ("@daily", Keyword), ("5", Number)],
    ),
    ("ignore", "# c\n*.log\n!keep.log", &[("# c", Comment), ("!keep.log", Keyword)]),
    (
        "gitattributes",
        "# c\n*.png binary\n*.sh text eol=lf",
        &[("# c", Comment), ("*.png", Key), ("binary", Const), ("lf", Const)],
    ),
    ("hosts", "# c\n127.0.0.1 localhost # d", &[("# c", Comment), ("127.0", Number), ("# d", Comment)]),
    (
        "tmux",
        "# c\nset -g mouse on\nbind r source-file \"~/.tmux.conf\"",
        &[("# c", Comment), ("set", Keyword), ("on", Const), ("bind", Keyword), ("\"~/.tmux.conf\"", String)],
    ),
    (
        "xresources",
        "! c\nXTerm*background: black\n#include \"x\"",
        &[("! c", Comment), ("XTerm*background", Key), ("#include", Meta)],
    ),
    (
        "inputrc",
        "# c\nset editing-mode vi\n\"\\C-x\": kill-line\n$if Bash",
        &[("# c", Comment), ("set", Keyword), ("\"\\C-x\"", Key), ("$if", Meta)],
    ),
    (
        "zone",
        "; c\n$TTL 3600\n@ IN SOA ns.example.com. a.example.com. 1 2 3 4 5\nwww IN A 192.0.2.1",
        &[("; c", Comment), ("$TTL", Meta), ("3600", Number), ("IN", Keyword), ("SOA", Keyword)],
    ),
    (
        "vcl",
        "# c\nvcl 4.1;\nsub vcl_recv { if (req.url ~ \"x\") { return (pass); } }",
        &[("# c", Comment), ("vcl", Keyword), ("sub", Keyword), ("\"x\"", String), ("return", Keyword)],
    ),
    (
        "rpmspec",
        "# c\nName: foo\nVersion: 1.0\n%prep\n%setup -q\necho %{name}",
        &[("# c", Comment), ("Name", Key), ("%prep", Meta), ("%{name}", Var)],
    ),
    (
        "ebuild",
        "# c\nEAPI=8\ninherit cmake\nsrc_install() {\n  dodoc \"README\"\n}",
        &[("# c", Comment), ("EAPI", Key), ("inherit", Builtin), ("src_install", Func), ("\"README\"", String)],
    ),
    (
        "bitbake",
        "# c\nSUMMARY = \"x\"\ninherit autotools\ndo_install() {\n  echo ${D}\n}",
        &[
            ("# c", Comment),
            ("SUMMARY", Key),
            ("\"x\"", String),
            ("inherit", Keyword),
            ("do_install", Func),
            ("${D}", Var),
        ],
    ),
    (
        "earthfile",
        "# c\nVERSION 0.8\ndeps:\n  FROM alpine\n  RUN echo \"x\"\n  SAVE ARTIFACT out",
        &[("# c", Comment), ("VERSION", Keyword), ("deps", Key), ("FROM", Keyword), ("\"x\"", String)],
    ),
    (
        "kconfig",
        "# c\nconfig FOO\n\tbool \"Enable foo\"\n\tdefault y",
        &[("# c", Comment), ("config", Keyword), ("bool", Keyword), ("\"Enable foo\"", String), ("y", Const)],
    ),
    (
        "gn",
        "# c\nexecutable(\"app\") {\n  sources = [ \"a.cc\" ]\n  if (is_debug) {}\n}",
        &[("# c", Comment), ("executable", Builtin), ("\"app\"", String), ("sources", Key), ("if", Keyword)],
    ),
    (
        "cabal",
        "-- c\nname: foo\nlibrary\n  build-depends: base",
        &[("-- c", Comment), ("name", Key), ("library", Keyword), ("build-depends", Key)],
    ),
    (
        "opam",
        "# c\nopam-version: \"2.0\"\ndepends: [ \"ocaml\" ]",
        &[("# c", Comment), ("opam-version", Key), ("\"2.0\"", String)],
    ),
    (
        "puppet",
        "# c\nclass app($port = 80) {\n  file { '/x': ensure => present }\n}",
        &[
            ("# c", Comment),
            ("class", Keyword),
            ("$port", Var),
            ("file", Builtin),
            ("'/x'", String),
            ("present", Const),
        ],
    ),
    (
        "bicep",
        "// c\nparam name string = 'x'\nresource sa 'Microsoft.Storage/storageAccounts@2023-01-01' = {\n  name: name\n}",
        &[("// c", Comment), ("param", Keyword), ("string", Type), ("'x'", String), ("resource", Keyword)],
    ),
    (
        "pkl",
        "// c\nmodule app\nname = \"x\"\nclass A { n: Int }",
        &[("// c", Comment), ("module", Keyword), ("name", Key), ("\"x\"", String), ("Int", Type)],
    ),
    (
        "moddef",
        "; c\nLIBRARY \"app\"\nEXPORTS\n  f @1 NONAME",
        &[
            ("; c", Comment),
            ("LIBRARY", Keyword),
            ("\"app\"", String),
            ("EXPORTS", Keyword),
            ("@1", Number),
            ("NONAME", Const),
        ],
    ),
    (
        "sed",
        "# c\ns/a\\/b/c/g\n/^x/d\n2,5p",
        &[("# c", Comment), ("s/a\\/b/", String), ("/^x/d", String), ("2", Number)],
    ),
    (
        "jq",
        "# c\ndef f: .a | select(.b == \"x\");\n.items[] | f",
        &[("# c", Comment), ("def", Keyword), ("f", Func), (".a", Var), ("select", Builtin), ("\"x\"", String)],
    ),
    (
        "rego",
        "# c\npackage app\ndefault allow := false\nallow if input.user == \"x\"",
        &[("# c", Comment), ("package", Keyword), ("default", Keyword), ("false", Const), ("\"x\"", String)],
    ),
    (
        "gherkin",
        "# c\n@smoke\nFeature: Login\n  Scenario: ok\n    Given a user \"x\"\n    Then 1 thing",
        &[
            ("# c", Comment),
            ("@smoke", Meta),
            ("Feature", Keyword),
            ("Given", Keyword),
            ("\"x\"", String),
            ("1", Number),
        ],
    ),
    (
        "robot",
        "*** Test Cases ***\n# c\nLogin\n    [Tags]    smoke\n    Log    ${USER}",
        &[("*** Test Cases ***", Head), ("# c", Comment), ("[Tags]", Meta), ("${USER}", Var)],
    ),
    (
        "prisma",
        "// c\nmodel User {\n  id Int @id @default(autoincrement())\n  name String\n}\ndatasource db { provider = \"x\" }",
        &[
            ("// c", Comment),
            ("model", Keyword),
            ("User", Func),
            ("Int", Type),
            ("@id", Meta),
            ("provider", Key),
            ("\"x\"", String),
        ],
    ),
    (
        "cypher",
        "// c\nMATCH (n:Person {name: 'x'}) WHERE n.age > $a RETURN count(n)",
        &[("// c", Comment), ("MATCH", Keyword), ("'x'", String), ("$a", Var), ("RETURN", Keyword), ("count", Builtin)],
    ),
    (
        "sparql",
        "# c\nPREFIX f: <http://x/>\nSELECT ?n WHERE { ?p f:name ?n . FILTER(?n = \"x\") }",
        &[
            ("# c", Comment),
            ("PREFIX", Keyword),
            ("<http://x/>", Const),
            ("SELECT", Keyword),
            ("?n", Var),
            ("\"x\"", String),
        ],
    ),
    (
        "promql",
        "# c\nsum by (job) (rate(http_requests_total{code=\"500\"}[5m]))",
        &[("# c", Comment), ("sum", Builtin), ("by", Keyword), ("rate", Builtin), ("\"500\"", String), ("5m", Number)],
    ),
    (
        "kusto",
        "// c\nT | where a == \"x\" | summarize count() by bin(t, 1h)",
        &[("// c", Comment), ("where", Keyword), ("\"x\"", String), ("summarize", Keyword), ("bin", Builtin)],
    ),
    (
        "edgeql",
        "# c\nselect User { name } filter .name = 'x' limit 1;",
        &[("# c", Comment), ("select", Keyword), ("filter", Keyword), ("'x'", String), ("1", Number)],
    ),
    (
        "xquery",
        "(: c (: n :) :)\nfor $x in doc(\"a.xml\")//b where $x/c = 'it''s' return $x",
        &[
            ("(: c (: n :) :)", Comment),
            ("for", Keyword),
            ("$x", Var),
            ("\"a.xml\"", String),
            ("'it''s'", String),
            ("return", Keyword),
        ],
    ),
    (
        "capnp",
        "# c\n@0xdbb9ad1f14bf0b36;\nstruct P { name @0 :Text; }",
        &[("# c", Comment), ("struct", Keyword), ("P", Type), ("@0", Meta), ("Text", Type)],
    ),
    (
        "flatbuffers",
        "// c\nnamespace A;\ntable T { name: string; hp: int = 100; }\nroot_type T;",
        &[("// c", Comment), ("namespace", Keyword), ("table", Keyword), ("string", Type), ("100", Number)],
    ),
    (
        "avroidl",
        "// c\n@namespace(\"x\")\nprotocol P { record R { string name; } }",
        &[("// c", Comment), ("@namespace", Meta), ("\"x\"", String), ("protocol", Keyword), ("string", Type)],
    ),
    (
        "smithy",
        "// c\nnamespace a.b\n@http(method: \"GET\")\nstructure S { name: String }",
        &[("// c", Comment), ("namespace", Keyword), ("@http", Meta), ("\"GET\"", String), ("structure", Keyword)],
    ),
    (
        "asn1",
        "-- c\nM DEFINITIONS ::= BEGIN\n  A ::= SEQUENCE { n INTEGER, s UTF8String OPTIONAL }\nEND",
        &[("-- c", Comment), ("DEFINITIONS", Keyword), ("SEQUENCE", Keyword), ("INTEGER", Type), ("OPTIONAL", Keyword)],
    ),
    (
        "wit",
        "// c\npackage a:b;\ninterface api { greet: func(name: string) -> string; }",
        &[
            ("// c", Comment),
            ("package", Keyword),
            ("interface", Keyword),
            ("greet", Key),
            ("func", Keyword),
            ("string", Type),
        ],
    ),
    (
        "idl",
        "// c\ninterface A { readonly attribute DOMString name; void f(long x); };",
        &[("// c", Comment), ("interface", Keyword), ("attribute", Keyword), ("DOMString", Type), ("f", Func)],
    ),
    (
        "ebnf",
        "(* c *)\ndigit = \"0\" | '1' ;\n<expr> ::= <term>",
        &[("(* c *)", Comment), ("digit", Key), ("\"0\"", String), ("'1'", String), ("<expr>", Type)],
    ),
    ("peg", "// c\nstart = \"a\" [0-9]+", &[("// c", Comment), ("start", Key), ("\"a\"", String), ("[0-9]", String)]),
    (
        "lex yacc",
        "/* c */\n%token NUM\n%%\nexpr: expr '+' NUM { return 0; }",
        &[("/* c */", Comment), ("%token", Meta), ("expr", Key), ("'+'", String), ("return", Keyword)],
    ),
    (
        "antlr",
        "// c\ngrammar G;\nexpr : ID '+' ID ;\nID : [a-z]+ ;",
        &[("// c", Comment), ("grammar", Keyword), ("'+'", String), ("ID", Type)],
    ),
    (
        "rnc",
        "# c\nstart = element a { attribute b { text }, \"x\" }",
        &[("# c", Comment), ("start", Keyword), ("element", Keyword), ("attribute", Keyword), ("\"x\"", String)],
    ),
];

pub const PROSE: &[Sample] = &[
    (
        "roff",
        ".\\\" c\n.TH LS 1\n.SH NAME\nls \\- list\n.B bold",
        &[(".\\\" c", Comment), (".TH", Keyword), (".SH", Keyword), (".B", Keyword)],
    ),
    (
        "texinfo",
        "@c note\n@node Top\n@section Intro\nText @code{x}.",
        &[("@c note", Comment), ("@node", Keyword), ("@section", Keyword), ("@code", Keyword)],
    ),
    (
        "bibtex",
        "% c\n@article{key,\n  title = \"A {B}\",\n  year = 2020\n}",
        &[("% c", Comment), ("@article", Keyword), ("title", Key), ("\"A {B}\"", String), ("2020", Number)],
    ),
    (
        "textile",
        "h1. Title\n\nText @code@ here.\n\nbq. quote",
        &[("h1. Title", Head), ("@code@", String), ("bq. quote", Comment)],
    ),
    (
        "mediawiki",
        "== Title ==\n<!-- c -->\nSee [[Page|x]] and {{tpl|a}}.",
        &[("== Title ==", Head), ("<!-- c -->", Comment), ("[[Page|x]]", Tag), ("{{tpl|a}}", Meta)],
    ),
    (
        "creole",
        "= Title\nSee [[link]] and {{{code}}}.",
        &[("= Title", Head), ("[[link]]", Tag), ("{{{code}}}", String)],
    ),
    (
        "pod",
        "=head1 NAME\n\nUse C<code> and L<perlpod>.\n\n=cut",
        &[("=head1", Keyword), ("C<code>", String), ("L<perlpod>", Tag), ("=cut", Keyword)],
    ),
    ("rdoc", "= Title\n\nUse +code+ here.\n:call-seq:", &[("= Title", Head), ("+code+", String), (":call-seq", Meta)]),
    (
        "djot",
        "# Title\n{% c %}\ntext `code`\n```\nx\n```",
        &[("# Title", Head), ("{% c %}", Comment), ("`code`", String), ("```\nx\n```", String)],
    ),
    (
        "gemini",
        "# Title\n=> gemini://x link\n> quote\n```\ncode\n```",
        &[("# Title", Head), ("=> gemini://x link", Tag), ("> quote", Comment), ("```\ncode\n```", String)],
    ),
    (
        "fountain",
        "INT. HOUSE - DAY\n\n[[a note]]\n/* c */\n> CUT TO:",
        &[("INT. HOUSE - DAY", Head), ("[[a note]]", Comment), ("/* c */", Comment), ("> CUT TO:", Keyword)],
    ),
    ("bbcode", "[b]bold[/b] and [url=http://x]link[/url]", &[("[b]", Tag), ("[/b]", Tag), ("[url=http://x]", Tag)]),
    (
        "sgml dtd",
        "<!-- c -->\n<!ELEMENT note (to, body)>\n<doc id=\"x\">t</doc>",
        &[("<!-- c -->", Comment), ("<!ELEMENT", Meta), ("<doc", Tag), ("id", Attr), ("\"x\"", String)],
    ),
    (
        "typst",
        "// c\n= Title\n#let x = \"s\"\nMath $a + b$ and `raw`.",
        &[
            ("// c", Comment),
            ("= Title", Head),
            ("#let", Keyword),
            ("\"s\"", String),
            ("$a + b$", String),
            ("`raw`", String),
        ],
    ),
    (
        "dot",
        "// c\ndigraph G {\n  rankdir=LR;\n  a -> b [label=\"x\"];\n}",
        &[("// c", Comment), ("digraph", Keyword), ("rankdir", Key), ("label", Key), ("\"x\"", String)],
    ),
    (
        "plantuml",
        "@startuml\n' c\nparticipant A\nA -> B : \"hi\"\n@enduml",
        &[("@startuml", Meta), ("' c", Comment), ("participant", Keyword), ("\"hi\"", String)],
    ),
    (
        "mermaid",
        "%% c\nflowchart TD\n  A[\"x\"] --> B\nsequenceDiagram",
        &[("%% c", Comment), ("flowchart", Keyword), ("TD", Const), ("\"x\"", String), ("sequenceDiagram", Keyword)],
    ),
    (
        "abc",
        "X:1\nT:Tune\nK:G\n% c\n\"Am\"ABc d2|",
        &[("X:1", Head), ("T:Tune", Head), ("K:G", Meta), ("% c", Comment), ("\"Am\"", String)],
    ),
    (
        "lilypond",
        "% c\n%{ b %}\n\\version \"2.24\"\n\\relative c' { c4 d }",
        &[
            ("% c", Comment),
            ("%{ b %}", Comment),
            ("\\version", Keyword),
            ("\"2.24\"", String),
            ("\\relative", Keyword),
        ],
    ),
    ("ris", "TY  - JOUR\nAU  - Doe, J\nPY  - 2020\nER  - ", &[("TY", Key), ("AU", Key), ("2020", Number)]),
    (
        "ledger",
        "; c\n2024-01-05 * \"Shop\"\n  Expenses:Food  10.00 EUR ; d\naccount Assets:Cash",
        &[
            ("; c", Comment),
            ("2024", Number),
            ("\"Shop\"", String),
            ("10.00", Number),
            ("; d", Comment),
            ("account", Keyword),
        ],
    ),
    (
        "beancount",
        "; c\n2024-01-01 open Assets:Cash USD\n2024-01-05 * \"Shop\" #tag\n  Expenses:Food 10.00 USD",
        &[
            ("; c", Comment),
            ("open", Keyword),
            ("Assets:Cash", Type),
            ("USD", Const),
            ("\"Shop\"", String),
            ("#tag", Tag),
        ],
    ),
    (
        "twee",
        ":: Start\n/* c */\nGo [[Next]] <<set $x to 1>>",
        &[(":: Start", Head), ("/* c */", Comment), ("[[Next]]", Tag), ("<<set $x to 1>>", Meta)],
    ),
    (
        "ink",
        "// c\n=== start ===\nHello {name}.\n~ x = 1\n-> END",
        &[("// c", Comment), ("=== start ===", Head), ("{name}", Var), ("~ x = 1", Meta), ("-> END", Tag)],
    ),
    (
        "jinja nunjucks twig liquid",
        "{# c #}<p class=\"{{ cls }}\">{% if user %}{{ user.name|upper }}{% endif %}</p>",
        &[("{# c #}", Comment), ("<p", Tag), ("{{", Meta), ("if", Keyword), ("endif", Keyword)],
    ),
    (
        "handlebars mustache",
        "{{! c }}<p>{{#if user}}{{user.name}}{{/if}} {{> part}}</p>",
        &[("{{! c }}", Comment), ("<p", Tag), ("{{", Meta), ("#if", Keyword), ("/if", Keyword)],
    ),
    (
        "ejs",
        "<%# c %><p><%= user.name %> <% if (x) { %>y<% } %></p>",
        &[("<%# c %>", Comment), ("<p", Tag), ("<%", Meta), ("if", Keyword)],
    ),
    (
        "erb",
        "<%# c %><p><%= @user.name %> <% if x %>y<% end %></p>",
        &[("<%# c %>", Comment), ("<p", Tag), ("@user", Var), ("if", Keyword), ("end", Keyword)],
    ),
    (
        "eex",
        "<%# c %><p><%= @name %> <%= if x do %>y<% end %></p>",
        &[("<%# c %>", Comment), ("<p", Tag), ("@name", Meta), ("if", Keyword), ("do", Keyword)],
    ),
    (
        "jsp",
        "<%-- c --%><%@ page import=\"java.util.*\" %><p><%= new Date() %> ${user.name}</p>",
        &[("<%-- c --%>", Comment), ("\"java.util.*\"", String), ("new", Keyword), ("<p", Tag), ("${", Meta)],
    ),
    (
        "asp",
        "<p><% Dim x ' c\nx = \"s\" %></p>",
        &[("<p", Tag), ("<%", Meta), ("Dim", Keyword), ("' c", Comment), ("\"s\"", String)],
    ),
    (
        "aspx",
        "<%-- c --%><%@ Page Language=\"C#\" %><p><%= DateTime.Now %></p><% if (x) { } %>",
        &[("<%-- c --%>", Comment), ("\"C#\"", String), ("<p", Tag), ("if", Keyword)],
    ),
    (
        "freemarker",
        "<#-- c --><p><#if user??>${user.name}<#else>x</#if></p>",
        &[("<#-- c -->", Comment), ("<p", Tag), ("<#", Meta), ("if", Keyword), ("${", Meta)],
    ),
    (
        "pug",
        "//- c\ndoctype html\ndiv.box\n  p(class=\"x\") Hello\n  if user",
        &[("//- c", Comment), ("doctype", Keyword), ("p", Key), ("\"x\"", String), ("if", Keyword)],
    ),
    (
        "haml slim",
        "-# c\n%p.box{ class: \"x\" }\n  - if user\n  = render \"y\"\n.note",
        &[("-# c", Comment), ("%p", Tag), ("\"x\"", String), ("if", Keyword), (".note", Attr)],
    ),
];
