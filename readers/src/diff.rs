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
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let (text, encoding) = util::decode(&bytes);
    let text = util::lf(&text);
    let mut hunks = Vec::new();
    let mut file = String::new();
    let mut files: Vec<String> = Vec::new();
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut cur: Option<Hunk> = None;
    for line in text.lines() {
        if line.starts_with("diff --git ") {
            if let Some(h) = cur.take() {
                hunks.push(h);
            }
            let rest = line.trim_start_matches("diff --git ");
            files.push(rest.split(" b/").next().unwrap_or(rest).trim_start_matches("a/").to_string());
            continue;
        }
        if line.starts_with("+++ ") || line.starts_with("--- ") {
            let name = line[4..].split('\t').next().unwrap_or("").trim();
            if !name.is_empty() && name != "/dev/null" && file.is_empty() {
                file = name.trim_start_matches("b/").trim_start_matches("a/").to_string();
            }
            continue;
        }
        if line.starts_with("@@") {
            if let Some(h) = cur.take() {
                hunks.push(h);
            }
            cur = Some(Hunk { header: line.to_string(), lines: Vec::new() });
            continue;
        }
        if let Some(h) = cur.as_mut() {
            if let Some(sign) = line.chars().next() {
                match sign {
                    '+' => added += 1,
                    '-' => removed += 1,
                    ' ' | '\\' => {}
                    _ => continue,
                }
                h.lines.push(DiffLine { sign: sign.to_string(), text: line[1..].to_string() });
            }
        }
    }
    if let Some(h) = cur {
        hunks.push(h);
    }
    let summary = if files.is_empty() {
        format!("{} · {} hunks · +{} −{}", fmt.label(), hunks.len(), added, removed)
    } else {
        format!("{} · {} files · +{} −{}", fmt.label(), files.len(), added, removed)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_git_diff_counts_and_keeps_its_hunks() {
        let d = std::env::temp_dir().join(format!("view-diff-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.patch");
        std::fs::write(&p, "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,2 +1,3 @@\n one\n+two\n three\n")
            .unwrap();
        let doc = read(&p, Some("diff")).unwrap();
        assert!(doc.summary.contains("+1 −0"), "{}", doc.summary);
        let Body::Diff { hunks } = doc.body else { panic!("no diff") };
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].lines.len(), 3);
        assert_eq!(hunks[0].lines[1].sign, "+");
    }
}
