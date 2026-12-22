//! Diffs and patches: unified hunks with their lines, and the file names
//! they change. A plain unified diff without git headers reads too.

use crate::registry;
use crate::schema::{Body, DiffLine, Doc, Hunk, Meta};
use crate::util;
use std::path::Path;

/// Read a diff or patch.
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
    // The old and new lines the open hunk still owes, when its header
    // counts them. They alone tell a removed `-- note`, which reads
    // `--- note`, from the next file's header, and a patch's last line
    // from the mail signature (`-- `) under it. A hand-made patch often
    // miscounts: what follows its count is kept too.
    let mut owed: Option<(usize, usize)> = None;
    for line in text.lines() {
        let inside =
            owed.is_some_and(|o| o != (0, 0)) && matches!(line.as_bytes().first(), None | Some(b' ' | b'+' | b'-'));
        if !inside && let Some(rest) = line.strip_prefix("diff --git ") {
            hunks.extend(cur.take());
            git = true;
            files.push(unprefixed(rest.split(" b/").next().unwrap_or(rest)).to_string());
            continue;
        }
        if !inside && (line.starts_with("+++ ") || line.starts_with("--- ")) {
            hunks.extend(cur.take());
            let name = line[4..].split('\t').next().unwrap_or("").trim();
            if line.starts_with('-') {
                old = name.to_string();
            } else if !git {
                // A deleted file's new name is `/dev/null`.
                files.push(unprefixed(if name == "/dev/null" { &old } else { name }).to_string());
            }
            continue;
        }
        if !inside && line.starts_with("@@") {
            hunks.extend(cur.take());
            owed = lengths(line);
            cur = Some(Hunk { header: line.to_string(), lines: Vec::new() });
            continue;
        }
        if !inside && owed.is_some() && line == "-- " {
            hunks.extend(cur.take());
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
        h.lines.push(DiffLine { sign: sign.to_string(), text: text.to_string() });
    }
    if let Some(h) = cur {
        hunks.push(h);
    }
    let summary = if files.is_empty() {
        format!("{} · {} · +{} −{}", fmt.label(), util::counted(hunks.len(), "hunk", "hunks"), added, removed)
    } else {
        format!("{} · {} · +{} −{}", fmt.label(), util::counted(files.len(), "file", "files"), added, removed)
    };
    let mut doc = fmt
        .doc(path)
        .meta("size", util::size(bytes.len() as u64))
        .meta("encoding", encoding)
        .meta("hunks", hunks.len().to_string())
        .meta("added", added.to_string())
        .meta("removed", removed.to_string());
    if !files.is_empty() {
        for f in &files {
            doc.meta.push(Meta::new("file", f.clone()));
        }
    }
    Ok(doc.summary(summary).body(Body::Diff { hunks }))
}

/// A path without the one `a/` or `b/` git puts before it.
fn unprefixed(name: &str) -> &str {
    name.strip_prefix("a/").or_else(|| name.strip_prefix("b/")).unwrap_or(name)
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
}
