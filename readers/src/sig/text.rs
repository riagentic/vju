//! How the `text` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length.

use super::Hit;
use crate::registry::{self, Family};

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB). A `#!` line the core knew no interpreter of names one
/// here.
pub fn magic(head: &[u8]) -> Option<Hit> {
    interpreter(head).map(|id| (id, "interpreter line"))
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows. The core takes any interpreter whose name
/// holds `sh` for a shell (`fish`, `tclsh`) and `node` for JavaScript
/// (`ts-node`): the line's own word says which.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    let known = matches!(id, "shell" | "javascript").then(|| interpreter(head)).flatten()?;
    (known != id).then_some((known, "interpreter line"))
}

/// A ZIP the core could not name: its members' names, and its
/// `mimetype` member's first bytes (empty when it has none).
pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    lead(text).or_else(|| modeline(text).map(|id| ((id, "its modeline"), true)))
}

/// The interpreters a `#!` line names, by the program's own name, and
/// the format each runs.
const INTERPRETERS: &[(&str, &str)] = &[
    ("fish", "fish"),
    ("csh", "csh"),
    ("tcsh", "csh"),
    ("zsh", "shell"),
    ("ksh", "shell"),
    ("dash", "shell"),
    ("ash", "shell"),
    ("nu", "nushell"),
    ("elvish", "elvish"),
    ("xonsh", "xonsh"),
    ("tclsh", "tcl"),
    ("wish", "tcl"),
    ("expect", "tcl"),
    ("awk", "awk"),
    ("gawk", "awk"),
    ("mawk", "awk"),
    ("nawk", "awk"),
    ("sed", "sed"),
    ("make", "make"),
    ("gmake", "make"),
    ("rscript", "r"),
    ("php", "php"),
    ("elixir", "elixir"),
    ("escript", "erlang"),
    ("groovy", "groovy"),
    ("scala", "scala"),
    ("kotlin", "kotlin"),
    ("julia", "julia"),
    ("racket", "racket"),
    ("guile", "scheme"),
    ("sbcl", "lisp"),
    ("clisp", "lisp"),
    ("emacs", "elisp"),
    ("bb", "clojure"),
    ("fennel", "fennel"),
    ("janet", "janet"),
    ("hy", "hy"),
    ("osascript", "applescript"),
    ("dart", "dart"),
    ("swift", "swift"),
    ("crystal", "crystal"),
    ("nim", "nim"),
    ("deno", "typescript"),
    ("ts-node", "typescript"),
    ("tsx", "typescript"),
    ("bun", "javascript"),
    ("raku", "raku"),
    ("ocaml", "ocaml"),
    ("runghc", "haskell"),
    ("runhaskell", "haskell"),
    ("gnuplot", "gnuplot"),
    ("jq", "jq"),
    ("io", "io"),
    ("wolframscript", "wolfram"),
    ("octave", "matlab"),
    ("rexx", "rexx"),
    ("regina", "rexx"),
    ("pike", "pike"),
    ("gst", "smalltalk"),
];

/// The format of the interpreter a `#!` line runs: the program's name,
/// its folder and `env` (with its flags and assignments) passed by.
fn interpreter(head: &[u8]) -> Option<&'static str> {
    let head = head.get(..head.len().min(512))?;
    let line = String::from_utf8_lossy(head.split(|b| *b == b'\n').next()?).to_ascii_lowercase();
    let mut words = line.trim_start().strip_prefix("#!")?.split_whitespace();
    let base = |word: &'_ str| word.rsplit('/').next().map(str::to_string);
    let mut program = base(words.next()?)?;
    if program == "env" {
        program = base(words.find(|w| !w.starts_with('-') && !w.contains('='))?)?;
    }
    INTERPRETERS.iter().find(|(name, _)| *name == program).map(|(_, id)| *id)
}

/// What a text says it is by how it begins.
fn lead(text: &str) -> Option<(Hit, bool)> {
    let first = text.lines().next()?.trim_end();
    let low = first.to_ascii_lowercase();
    let strong = |id| Some(((id, "its first line says so"), false));
    let weak = |id| Some(((id, "its first line"), true));
    let tex = ["\\documentclass", "\\begin{document}", "\\needstexformat", "\\providesclass", "\\providespackage"];
    if tex.iter().any(|l| low.starts_with(l)) {
        return strong("tex");
    }
    if low.starts_with("\\input texinfo") {
        return strong("texinfo");
    }
    if [".\\\"", "'\\\"", ".TH ", ".Dd "].iter().any(|l| first.starts_with(l)) {
        return strong("roff");
    }
    if first.starts_with("@startuml") || first.starts_with("@startmindmap") {
        return strong("plantuml");
    }
    let entries = ["@article{", "@book{", "@inproceedings{", "@incollection{", "@misc{", "@phdthesis{", "@techreport{"];
    if entries.iter().any(|l| low.starts_with(l)) {
        return strong("bibtex");
    }
    if first.starts_with("TY  - ") {
        return strong("ris");
    }
    if first.starts_with("\\version \"") {
        return strong("lilypond");
    }
    if ["=pod", "=head1 ", "=encoding "].iter().any(|l| first.starts_with(l)) {
        return strong("pod");
    }
    if ["<!ELEMENT ", "<!ENTITY ", "<!ATTLIST "].iter().any(|l| first.starts_with(l)) {
        return strong("dtd");
    }
    if ["<virtualhost", "<ifmodule", "<directory"].iter().any(|l| low.starts_with(l)) {
        return strong("apache");
    }
    // A page directive opens both; ASP.NET's names its language or its class.
    if low.starts_with("<%@ control") || low.starts_with("<%@ master") {
        return strong("aspx");
    }
    if low.starts_with("<%@ page") || low.starts_with("<%@ taglib") {
        let net = ["language=\"c#\"", "language=\"vb\"", "codebehind=", "inherits="].iter().any(|k| low.contains(k));
        return strong(if net { "aspx" } else { "jsp" });
    }
    if (low.starts_with("digraph ") || low.starts_with("strict digraph ") || low.starts_with("graph "))
        && first.ends_with('{')
    {
        return weak("dot");
    }
    let diagrams =
        ["sequenceDiagram", "classDiagram", "erDiagram", "stateDiagram", "flowchart ", "graph TD", "graph LR"];
    if diagrams.iter().any(|l| first.starts_with(l)) {
        return weak("mermaid");
    }
    if first.starts_with("Feature: ") {
        return weak("gherkin");
    }
    if first.starts_with("X:") && text.contains("\nK:") {
        return weak("abc");
    }
    if first.starts_with("#lang ") {
        return strong("racket");
    }
    if low.starts_with("syntax = \"proto") {
        return strong("protobuf");
    }
    if first.starts_with("/dts-v1/") {
        return strong("devicetree");
    }
    if first.starts_with("; ModuleID = ") || first.starts_with("source_filename = \"") {
        return strong("llvm");
    }
    if first.starts_with("pragma solidity") {
        return strong("solidity");
    }
    if first.starts_with("<?hh") {
        return strong("hack");
    }
    if low == "@echo off" {
        return strong("batch");
    }
    if low.contains("identification division.") {
        return strong("cobol");
    }
    if first.starts_with("#+") && low.contains(':') {
        return weak("org");
    }
    // KiCad's old footprints open with `(module` too, and say their layer.
    if first.starts_with("(module") && !first.contains("(layer ") {
        return weak("wat");
    }
    None
}

/// Names an editor's modeline uses for a format that is not its id or
/// one of its extensions.
const MODES: &[(&str, &str)] = &[
    ("sh", "shell"),
    ("bash", "shell"),
    ("zsh", "shell"),
    ("shell-script", "shell"),
    ("js", "javascript"),
    ("py", "python"),
    ("c++", "cpp"),
    ("cs", "csharp"),
    ("emacs-lisp", "elisp"),
    ("lisp-interaction", "elisp"),
    ("makefile", "make"),
    ("makefile-gmake", "make"),
    ("dockerfile", "docker"),
    ("nroff", "roff"),
    ("latex", "tex"),
    ("plaintex", "tex"),
    ("viml", "vim"),
    ("perl6", "raku"),
];

/// The format an editor's modeline names, in the text's first or last
/// lines: Emacs' `-*- mode: ruby -*-` (or `-*- ruby -*-`), Vim's
/// `vim: set ft=ruby:`. Only a text format: its reader is this one.
fn modeline(text: &str) -> Option<&'static str> {
    let named = |name: &str| {
        let name = name.trim().to_ascii_lowercase();
        let id = MODES.iter().find(|(mode, _)| *mode == name).map_or(name.as_str(), |(_, id)| id);
        let format = registry::by_id(id).or_else(|| registry::by_ext(id))?;
        (format.family == Family::Text && format.id != "txt").then_some(format.id)
    };
    let emacs = |line: &str| {
        let (_, rest) = line.split_once("-*-")?;
        let (inner, _) = rest.split_once("-*-")?;
        let mode = match inner.to_ascii_lowercase().find("mode:") {
            Some(at) => inner.get(at + 5..)?.split(';').next()?,
            None if !inner.contains(':') => inner,
            None => return None,
        };
        named(mode)
    };
    let vim = |line: &str| {
        let at = ["vim:", "vi:", "ex:"].iter().find_map(|lead| line.find(lead))?;
        let rest = line.get(at..)?;
        let set = ["filetype=", "ft="].iter().find_map(|key| rest.find(key).map(|p| p + key.len()))?;
        named(rest.get(set..)?.split([' ', ':', '\t']).next()?)
    };
    let head = text.lines().take(5);
    let tail = text.lines().rev().take(5);
    head.chain(tail).filter(|l| l.len() < 512).find_map(|l| emacs(l).or_else(|| vim(l)))
}

#[cfg(test)]
mod tests {
    use crate::detect::detect_name;

    fn id(name: &str, text: &str) -> &'static str {
        detect_name(text.as_bytes(), name).format.id
    }

    #[test]
    fn a_script_is_named_by_its_interpreter() {
        for (line, want) in [
            ("#!/usr/bin/fish", "fish"),
            ("#!/usr/bin/env fish", "fish"),
            ("#!/bin/tcsh -f", "csh"),
            ("#!/usr/bin/env -S deno run --allow-net", "typescript"),
            ("#!/usr/bin/env ts-node", "typescript"),
            ("#!/usr/bin/tclsh", "tcl"),
            ("#!/usr/bin/awk -f", "awk"),
            ("#!/usr/bin/env Rscript", "r"),
            ("#!/usr/bin/env elixir", "elixir"),
            ("#!/usr/bin/env escript", "erlang"),
            ("#!/usr/bin/env racket", "racket"),
            ("#!/usr/bin/env nu", "nushell"),
            ("#!/usr/bin/env PATH=/x julia", "julia"),
            ("#!/bin/zsh", "shell"),
            ("#!/bin/sh", "shell"),
            ("#!/usr/bin/env python3", "python"),
            ("#!/usr/bin/env node", "javascript"),
        ] {
            assert_eq!(id("script", &format!("{line}\necho hi\n")), want, "{line}");
        }
        // A name that is a text format still names the file.
        assert_eq!(id("run.rb", "#!/usr/bin/fish\n"), "ruby");
        // No interpreter this knows: a script still, the core's word for it.
        assert_eq!(id("script", "#!/opt/odd/thing\nwords\n"), "shell");
    }

    #[test]
    fn a_text_is_named_by_its_first_line() {
        for (text, want) in [
            ("\\documentclass{article}\n\\begin{document}\n", "tex"),
            ("#lang racket\n(define x 1)\n", "racket"),
            ("syntax = \"proto3\";\nmessage A {}\n", "protobuf"),
            ("/dts-v1/;\n/ { };\n", "devicetree"),
            ("; ModuleID = 'a.c'\n", "llvm"),
            ("pragma solidity ^0.8.0;\n", "solidity"),
            ("<?hh\nfunction f(): void {}\n", "hack"),
            ("@echo off\necho hi\n", "batch"),
            ("       IDENTIFICATION DIVISION.\n       PROGRAM-ID. X.\n", "cobol"),
            ("#+TITLE: Notes\n* One\n", "org"),
            ("\\input texinfo\n@settitle X\n", "texinfo"),
            (".TH LS 1\n.SH NAME\n", "roff"),
            (".\\\" a man page\n.TH X 1\n", "roff"),
            ("@startuml\nA -> B\n@enduml\n", "plantuml"),
            ("@article{key,\n  title = {A}\n}\n", "bibtex"),
            ("TY  - JOUR\nER  - \n", "ris"),
            ("\\version \"2.24\"\n", "lilypond"),
            ("=head1 NAME\n\ntext\n", "pod"),
            ("<!ELEMENT note (to)>\n", "dtd"),
            ("<VirtualHost *:80>\n</VirtualHost>\n", "apache"),
            ("<%@ page import=\"java.util.*\" %>\n", "jsp"),
            ("<%@ Page Language=\"C#\" %>\n", "aspx"),
            ("digraph G {\n a -> b\n}\n", "dot"),
            ("sequenceDiagram\n A->>B: hi\n", "mermaid"),
            ("Feature: Login\n  Scenario: ok\n", "gherkin"),
            ("X:1\nT:Tune\nK:G\nABc|\n", "abc"),
        ] {
            assert_eq!(id("noext", text), want, "{text}");
        }
    }

    #[test]
    fn a_modeline_names_a_file_with_no_name_of_its_own() {
        assert_eq!(id("thing", "# -*- mode: ruby -*-\nputs 1\n"), "ruby");
        assert_eq!(id("script", "# -*- Python -*-\nx = 1\n"), "python");
        assert_eq!(id("conf", "set x 1\n# vim: set ft=tcl ts=4:\n"), "tcl");
        assert_eq!(id("rules", "all:\n\techo\n# vi: ft=make\n"), "make");
        assert_eq!(id("x", "; -*- mode: emacs-lisp; lexical-binding: t -*-\n"), "elisp");
        // A name outranks a modeline; a format that is no text is not taken.
        assert_eq!(id("a.py", "# vim: ft=ruby\n"), "python");
        assert_eq!(id("x", "# vim: ft=png\nwords\n"), "txt");
        assert_eq!(id("x", "-*- a: b -*- words\n"), "txt");
    }

    /// Every extension and whole name of the pack finds its format from
    /// a text file so named.
    #[test]
    fn every_name_of_the_pack_finds_its_format() {
        for f in view_doc::packs::text::FORMATS {
            for ext in f.exts {
                // A man page named by its section number shows a request.
                let numbered = f.id == "roff" && ext.bytes().all(|c| c.is_ascii_digit());
                let words = if numbered { ".B plain words\n" } else { "plain words\n" };
                assert_eq!(id(&format!("a.{ext}"), words), f.id, ".{ext}");
            }
        }
        for (name, want) in view_doc::packs::text::NAMES {
            assert_eq!(id(name, "plain words\n"), *want, "{name}");
        }
    }
}
