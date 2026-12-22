//! Diffs and patches: unified hunks with their lines, and the file names
//! they change. A plain unified diff without git headers reads too.

use crate::registry;
use crate::schema::{Body, DiffLine, Doc, Hunk, Meta, ROW_CAP, TEXT_CAP};
use crate::util;
use std::path::Path;

/// Read a diff or patch. What is kept is bounded: at most [`ROW_CAP`]
/// hunks, lines and file names, [`TEXT_CAP`] of their text, and one
/// line's head — the walk past the caps still knows the true counts.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("diff").unwrap());
    let bytes = crate::read_file(path)?;
    let (text, encoding) = util::decode(&bytes);
    let text = util::lf(&text);
    let mut hunks = Vec::new();
    let mut old = String::new();
    let mut git = false;
    let mut files: Vec<String> = Vec::new();
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut cur: Option<Hunk> = None;
    // What is kept, and the true totals the walk past the caps knows.
    let mut kept_lines = 0usize;
    let mut kept_text = 0usize;
    let mut seen_lines = 0usize;
    let mut seen_hunks = 0usize;
    let mut seen_files = 0usize;
    let mut long = false;
    // The old and new lines the open hunk still owes, when its header
    // counts them. They alone tell a removed `-- note`, which reads
    // `--- note`, from the next file's header, and a patch's last line
    // from the mail signature (`-- `) under it. A hand-made patch often
    // miscounts: what follows its count is kept too.
    let mut owed: Option<(usize, usize)> = None;
    let keep = |hunks: &mut Vec<Hunk>, h: Option<Hunk>| hunks.extend(h.filter(|_| hunks.len() < ROW_CAP));
    for line in text.lines() {
        let inside =
            owed.is_some_and(|o| o != (0, 0)) && matches!(line.as_bytes().first(), None | Some(b' ' | b'+' | b'-'));
        if !inside && let Some(rest) = line.strip_prefix("diff --git ") {
            keep(&mut hunks, cur.take());
            git = true;
            seen_files += 1;
            if files.len() < ROW_CAP {
                files.push(git_name(rest));
            }
            continue;
        }
        if !inside && (line.starts_with("+++ ") || line.starts_with("--- ")) {
            keep(&mut hunks, cur.take());
            let name = line[4..].split('\t').next().unwrap_or("").trim();
            if line.starts_with('-') {
                old = name.to_string();
                continue;
            }
            // A deleted file's new name is `/dev/null`.
            let name = plain(if name == "/dev/null" { &old } else { name });
            if !git {
                seen_files += 1;
                if files.len() < ROW_CAP {
                    files.push(name);
                }
            } else if seen_files == files.len() {
                // Clearer than git's own line, which holds both names.
                files.last_mut().expect("git's line named one").clone_from(&name);
            }
            continue;
        }
        // A file renamed or copied and not changed has no `+++`.
        if cur.is_none()
            && seen_files == files.len()
            && let Some(name) = line.strip_prefix("rename to ").or_else(|| line.strip_prefix("copy to "))
            && let Some(last) = files.last_mut()
        {
            *last = unquoted(name);
            continue;
        }
        if !inside && line.starts_with("@@") {
            keep(&mut hunks, cur.take());
            owed = lengths(line);
            seen_hunks += 1;
            cur = Some(Hunk { header: line.to_string(), lines: Vec::new() });
            continue;
        }
        if !inside && owed.is_some() && line == "-- " {
            keep(&mut hunks, cur.take());
        }
        let Some(h) = cur.as_mut() else { continue };
        // An empty line inside a hunk is an empty line both files hold,
        // its one space lost on the way.
        let (sign, text) = match line.chars().next() {
            None if inside => (' ', ""),
            Some('\\') => ('\\', &line[1..]),
            Some(c @ ('+' | '-' | ' ')) => (c, &line[1..]),
            _ => continue,
        };
        added += usize::from(sign == '+');
        removed += usize::from(sign == '-');
        if let Some((o, n)) = owed.as_mut() {
            *o = o.saturating_sub(usize::from(matches!(sign, '-' | ' ')));
            *n = n.saturating_sub(usize::from(matches!(sign, '+' | ' ')));
        }
        seen_lines += 1;
        if hunks.len() < ROW_CAP && kept_lines < ROW_CAP && kept_text < TEXT_CAP {
            // One line of a huge patch is no wall: its head is shown.
            let (text, cut) = util::cap_text(text);
            long |= cut;
            kept_lines += 1;
            kept_text += text.len();
            h.lines.push(DiffLine { sign: sign.to_string(), text });
        }
    }
    keep(&mut hunks, cur);
    let summary = if seen_files == 0 {
        format!("{} · {} · +{} −{}", fmt.label(), util::counted(seen_hunks, "hunk", "hunks"), added, removed)
    } else {
        format!("{} · {} · +{} −{}", fmt.label(), util::counted(seen_files, "file", "files"), added, removed)
    };
    let mut doc = fmt
        .doc(path)
        .meta("size", util::size(bytes.len() as u64))
        .meta("encoding", encoding)
        .meta("hunks", seen_hunks.to_string())
        .meta("added", added.to_string())
        .meta("removed", removed.to_string());
    if seen_files > 0 {
        for f in &files {
            doc.meta.push(Meta::new("file", f.clone()));
        }
    }
    if seen_hunks > hunks.len() {
        doc = doc.note(format!("more than {ROW_CAP} hunks: only the first are shown"));
    }
    if seen_lines > kept_lines {
        let most = if kept_text < TEXT_CAP { format!("{ROW_CAP} lines") } else { "2 MB of text".into() };
        doc = doc.note(format!("more than {most}: only the first lines are shown"));
    }
    if seen_files > files.len() {
        doc = doc.note(format!("more than {ROW_CAP} files: only the first are listed"));
    }
    if long {
        doc = doc.note("a line longer than 2 MB shows only its head");
    }
    Ok(doc.summary(summary).body(Body::Diff { hunks }))
}

/// A path without the one `a/` or `b/` git puts before it.
fn unprefixed(name: &str) -> &str {
    name.strip_prefix("a/").or_else(|| name.strip_prefix("b/")).unwrap_or(name)
}

/// A path as a person reads it: git's quotes and its prefix taken off.
fn plain(name: &str) -> String {
    let name = unquoted(name);
    unprefixed(&name).to_string()
}

/// The file `diff --git` names twice (`a/x b/x`): any of its halves may
/// hold spaces, so they are told apart by being the same.
fn git_name(names: &str) -> String {
    let halves =
        names.split_at_checked(names.len() / 2).and_then(|(a, b)| Some((plain(a), plain(b.strip_prefix(' ')?))));
    match halves {
        Some((a, b)) if a == b => a,
        _ => plain(names.split(" b/").next().unwrap_or(names)),
    }
}

/// A path git put in quotes, as C writes a string: it does for any name
/// with a quote or a letter outside ASCII, a byte as `\303`.
fn unquoted(name: &str) -> String {
    let Some(inner) = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')) else { return name.to_string() };
    let (mut out, mut rest) = (Vec::with_capacity(inner.len()), inner.as_bytes());
    while let Some((&c, after)) = rest.split_first() {
        rest = after;
        if c != b'\\' {
            out.push(c);
            continue;
        }
        let octal = rest.get(..3).filter(|d| d.iter().all(|c| matches!(c, b'0'..=b'7')));
        if let Some(d) = octal {
            out.push(d.iter().fold(0u8, |n, c| n.wrapping_mul(8).wrapping_add(c - b'0')));
            rest = &rest[3..];
        } else if let Some((&c, after)) = rest.split_first() {
            out.push(match c {
                b'n' => b'\n',
                b't' => b'\t',
                b'r' => b'\r',
                c => c,
            });
            rest = after;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The old and new line counts of a hunk's header (`@@ -1,2 +1,3 @@`; a
/// count left out is 1). `None`: it counts nothing, or merges parents.
fn lengths(header: &str) -> Option<(usize, usize)> {
    let mut ranges = header.strip_prefix("@@ -")?.split(' ');
    let count = |range: &str| range.split_once(',').map_or(Some(1), |(_, n)| n.parse().ok());
    Some((count(ranges.next()?)?, count(ranges.next()?.strip_prefix('+')?)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A removed `-- note` (SQL, Lua, Haskell) reads `--- note`, as a
    /// file's header does; an added `++ x` reads `+++ x`.
    #[test]
    fn a_changed_line_that_looks_like_a_header_is_kept() {
        let p = crate::scratch::file(
            "q.patch",
            "--- a/q.sql\n+++ b/q.sql\n@@ -1,4 +1,4 @@\n select 1;\n--- old note\n+++ new\n\n-x\n+y\n\
             --- a/two.sql\n+++ /dev/null\n@@ -1 +0,0 @@\n-z\n\\ No newline at end of file\n",
        );
        let doc = read(&p, Some("diff")).unwrap();
        assert_eq!(doc.summary, "Diff / patch · 2 files · +2 −3");
        let named: Vec<&str> = doc.meta.iter().filter(|m| m.k == "file").map(|m| m.v.as_str()).collect();
        assert_eq!(named, ["q.sql", "two.sql"], "a plain diff names its files too");
        let Body::Diff { hunks } = doc.body else { panic!("no diff") };
        let lines: Vec<(&str, &str)> = hunks[0].lines.iter().map(|l| (l.sign.as_str(), l.text.as_str())).collect();
        assert_eq!(
            lines,
            [(" ", "select 1;"), ("-", "-- old note"), ("+", "++ new"), (" ", ""), ("-", "x"), ("+", "y")]
        );
        assert_eq!(hunks[1].lines.len(), 2);
    }

    /// `git format-patch` ends a patch with a mail signature: no removed
    /// line. Only git's own `a/` is taken off a path.
    #[test]
    fn a_mailed_patch_ends_before_its_signature() {
        let p = crate::scratch::file(
            "0001.patch",
            "diff --git a/a/x.c b/a/x.c\n--- a/a/x.c\n+++ b/a/x.c\n@@ -1 +1 @@\n-x\n+y\n-- \n2.51.0\n",
        );
        let doc = read(&p, Some("diff")).unwrap();
        assert_eq!(doc.summary, "Diff / patch · 1 file · +1 −1");
        assert!(doc.meta.iter().any(|m| m.k == "file" && m.v == "a/x.c"), "{:?}", doc.meta);
    }

    /// Git quotes a name outside ASCII, and names a file twice; a renamed
    /// one goes by its new name, a deleted one by its old.
    #[test]
    fn git_names_are_read_as_a_person_writes_them() {
        let p = crate::scratch::file(
            "n.patch",
            "diff --git \"a/caf\\303\\251 1.txt\" \"b/caf\\303\\251 1.txt\"\nBinary files differ\n\
             diff --git \"a/\\303\\251\" \"b/\\303\\251\"\n--- \"a/\\303\\251\"\n+++ \"b/\\303\\251\"\n@@ -1 +1 @@\n-a\n+b\n\
             diff --git a/old.txt b/new.txt\nsimilarity index 100%\nrename from old.txt\nrename to new.txt\n\
             diff --git my file my file\nold mode 100644\nnew mode 100755\n\
             diff --git a/gone b/gone\n--- a/gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-a\n",
        );
        let doc = read(&p, Some("diff")).unwrap();
        let named: Vec<&str> = doc.meta.iter().filter(|m| m.k == "file").map(|m| m.v.as_str()).collect();
        assert_eq!(named, ["café 1.txt", "é", "new.txt", "my file", "gone"]);
        assert_eq!(unquoted("\"a\\\"b\\\\c\\\""), "a\"b\\c");
    }

    /// The note says which cap was met: three huge lines are not 20,000.
    #[test]
    fn a_patch_past_the_text_cap_says_so() {
        let line = format!("+{}\n", "x".repeat(TEXT_CAP / 2 + 1));
        let p = crate::scratch::file("wide.patch", format!("@@ -0,0 +1,3 @@\n{}", line.repeat(3)));
        let doc = read(&p, Some("diff")).unwrap();
        assert_eq!(doc.notes, ["more than 2 MB of text: only the first lines are shown"]);
    }

    /// A header that counts nothing, or more or less than follows, loses
    /// no line.
    #[test]
    fn a_header_that_lies_ends_its_hunk_at_the_next() {
        let p = crate::scratch::file("l.patch", "@@\n-a\n+b\n@@ -1,9 +1,9 @@\n-c\n@@ -1 +1 @@\n-d\n+e\n+f\n");
        let doc = read(&p, Some("diff")).unwrap();
        assert_eq!(doc.summary, "Diff / patch · 3 hunks · +3 −3");
    }

    #[test]
    fn a_git_diff_counts_and_keeps_its_hunks() {
        let p = crate::scratch::file(
            "a.patch",
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,2 +1,3 @@\n one\n+two\n three\n",
        );
        let doc = read(&p, Some("diff")).unwrap();
        assert!(doc.summary.contains("+1 −0"), "{}", doc.summary);
        let Body::Diff { hunks } = doc.body else { panic!("no diff") };
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].lines.len(), 3);
        assert_eq!(hunks[0].lines[1].sign, "+");
    }

    /// A patch past the row cap: the lines kept stop there, the true
    /// count stands, and the note says there was more.
    #[test]
    fn a_huge_patch_keeps_to_the_row_cap() {
        let n = ROW_CAP + 7;
        let mut patch = "@@ -1 +1 @@\n".to_string();
        for i in 0..n {
            patch.push_str(&format!("+line {i}\n"));
        }
        let p = crate::scratch::file("huge.patch", &patch);
        let doc = read(&p, Some("diff")).unwrap();
        let Body::Diff { hunks } = doc.body else { panic!("no diff") };
        assert_eq!(hunks[0].lines.len(), ROW_CAP, "only the first lines are kept");
        assert_eq!(doc.meta.iter().find(|m| m.k == "added").unwrap().v, n.to_string(), "the true count");
        assert!(doc.notes.iter().any(|m| m.contains("only the first lines are shown")), "{:?}", doc.notes);
    }

    /// A patch of hunk headers alone: the hunks kept stop at the cap,
    /// the true count stands beside them.
    #[test]
    fn a_huge_hunk_count_keeps_to_the_row_cap() {
        let n = ROW_CAP + 5;
        let p = crate::scratch::file("heads.patch", "@@\n".repeat(n));
        let doc = read(&p, Some("diff")).unwrap();
        let Body::Diff { hunks } = doc.body else { panic!("no diff") };
        assert_eq!(hunks.len(), ROW_CAP, "only the first hunks are kept");
        assert_eq!(doc.meta.iter().find(|m| m.k == "hunks").unwrap().v, n.to_string(), "the true count");
    }

    /// One line longer than the text cap: its head is shown, never the
    /// whole wall.
    #[test]
    fn a_line_longer_than_the_text_cap_shows_its_head() {
        let patch = format!("@@ -1 +1 @@\n+{}\n", "x".repeat(TEXT_CAP + 1000));
        let p = crate::scratch::file("long.patch", &patch);
        let doc = read(&p, Some("diff")).unwrap();
        let Body::Diff { hunks } = doc.body else { panic!("no diff") };
        assert!(hunks[0].lines[0].text.len() <= TEXT_CAP, "the head only: {}", hunks[0].lines[0].text.len());
        assert!(doc.notes.iter().any(|m| m.contains("only its head")), "{:?}", doc.notes);
    }
}
