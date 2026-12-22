//! The folder around a file: the files beside it, in the order a person
//! reads them, so an arrow key walks a folder.

use std::cmp::Ordering;
use std::path::Path;

/// Every file beside `path`, in natural name order (`a2` before `a10`),
/// named as `path` names it (a bare name stays bare).
pub fn siblings(path: &str) -> Vec<String> {
    let here = Path::new(path);
    let parent = here.parent().filter(|d| !d.as_os_str().is_empty());
    let dir = parent.unwrap_or_else(|| Path::new("."));
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        // The entry's own type, from the directory read itself: a file
        // stands, a folder does not, and a huge folder is not stat-trodden
        // on every arrow key. A link's own type says nothing of its target
        // — that one is followed, not guessed: a link to a file is a file
        // beside it; a link to a folder, or one that leads nowhere, is not.
        .filter(|e| match e.file_type() {
            Ok(t) if t.is_file() => true,
            Ok(t) if t.is_symlink() => std::fs::metadata(e.path()).map(|m| m.is_file()).unwrap_or(false),
            _ => false,
        })
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .collect();
    names.sort_by(|a, b| natural(a, b).then_with(|| a.cmp(b)));
    names
        .into_iter()
        .map(|n| match parent {
            Some(dir) => dir.join(&n).to_string_lossy().into_owned(),
            None => n,
        })
        .collect()
}

/// The file `delta` places from `path` in its folder (`1`: the next, `-1`:
/// the previous), wrapping at the ends. `None` when it is alone.
pub fn step(path: &str, delta: i32) -> Option<String> {
    if delta == 0 {
        return None;
    }
    let names = siblings(path);
    if names.is_empty() {
        return None;
    }
    let here = Path::new(path).file_name()?;
    let at = names.iter().position(|n| Path::new(n).file_name() == Some(here));
    let len = names.len() as i64;
    // Not found (deleted meanwhile): the next one is the first, the
    // previous one the last.
    let from = at.map_or(if delta > 0 { -1 } else { 0 }, |i| i as i64);
    let next = names[(from + i64::from(delta)).rem_euclid(len) as usize].clone();
    (next != path).then_some(next)
}

/// Names in the order a person says them: runs of digits compare as
/// numbers (`2` before `10`), the rest ignores case.
fn natural(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (start_a, start_b) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let (na, nb) = (trim_zeros(&a[start_a..i]), trim_zeros(&b[start_b..j]));
            let order = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if order != Ordering::Equal {
                return order;
            }
            // `01` and `1` are the same number: the shorter run first.
            let order = (i - start_a).cmp(&(j - start_b));
            if order != Ordering::Equal {
                return order;
            }
            continue;
        }
        let (ca, cb) = (a[i].to_ascii_lowercase(), b[j].to_ascii_lowercase());
        if ca != cb {
            return ca.cmp(&cb);
        }
        i += 1;
        j += 1;
    }
    (a.len() - i).cmp(&(b.len() - j))
}

fn trim_zeros(mut digits: &[u8]) -> &[u8] {
    while digits.len() > 1 && digits[0] == b'0' {
        digits = &digits[1..];
    }
    digits
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A folder of files, gone when the test ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new(it: &[&str]) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "vju-folder-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            for name in it {
                std::fs::write(dir.join(name), b"x").unwrap();
            }
            Self(dir)
        }

        fn path(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().into_owned()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn names_sort_the_way_a_person_reads_them() {
        let mut names = vec!["a10.md", "a2.md", "B.md", "a1.md", "a02.md", "z.txt"];
        names.sort_by(|a, b| natural(a, b).then_with(|| a.cmp(b)));
        assert_eq!(names, ["a1.md", "a2.md", "a02.md", "a10.md", "B.md", "z.txt"]);
    }

    #[test]
    fn an_arrow_wraps_at_the_folder_ends() {
        let f = Folder::new(&["a.md", "b.md", "c.md"]);
        let (a, b, c) = (f.path("a.md"), f.path("b.md"), f.path("c.md"));
        assert_eq!(step(&a, 1).as_deref(), Some(&*b));
        assert_eq!(step(&b, 1).as_deref(), Some(&*c));
        assert_eq!(step(&c, 1).as_deref(), Some(&*a), "the last wraps to the first");
        assert_eq!(step(&a, -1).as_deref(), Some(&*c));
        assert_eq!(step(&b, -1).as_deref(), Some(&*a));
    }

    #[test]
    fn one_file_has_no_neighbour() {
        let f = Folder::new(&["only.txt"]);
        assert_eq!(step(&f.path("only.txt"), 1), None);
    }

    #[test]
    fn a_bare_name_stays_bare_and_folders_are_skipped() {
        let f = Folder::new(&["one.txt", "two.txt"]);
        std::fs::create_dir(f.0.join("nested")).unwrap();
        let names = siblings(&f.path("one.txt"));
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.iter().all(|n| Path::new(n).is_absolute()));
        let bare = siblings("Cargo.toml");
        assert!(bare.iter().any(|n| n == "Cargo.toml"), "{bare:?}");
        assert_eq!(step("/no/such/folder/a.md", 1), None);
    }

    /// A link to a file stands among the files beside it; a link to a
    /// folder, or one that leads nowhere, does not.
    #[cfg(unix)]
    #[test]
    fn links_follow_the_file_they_name() {
        let f = Folder::new(&["one.txt", "two.txt"]);
        std::fs::create_dir(f.0.join("nest")).unwrap();
        std::os::unix::fs::symlink(f.0.join("one.txt"), f.0.join("link.txt")).unwrap();
        std::os::unix::fs::symlink(f.0.join("nest"), f.0.join("nestlink")).unwrap();
        std::os::unix::fs::symlink("/nowhere", f.0.join("gone.txt")).unwrap();
        let names = siblings(&f.path("one.txt"));
        let bases: Vec<&str> = names.iter().map(|n| Path::new(n).file_name().unwrap().to_str().unwrap()).collect();
        assert!(bases.contains(&"link.txt"), "{names:?}");
        assert!(!bases.contains(&"nestlink"), "{names:?}");
        assert!(!bases.contains(&"gone.txt"), "{names:?}");
        // The link stands where its name sorts: beside `one.txt`.
        assert_eq!(step(&f.path("link.txt"), 1).as_deref(), Some(f.path("one.txt").as_str()));
        assert_eq!(step(&f.path("link.txt"), -1).as_deref(), Some(f.path("two.txt").as_str()), "it wraps");
    }

    /// What the directory read itself says — a file, a folder, a socket —
    /// decides the walk without a stat each; what needs a follow (a link)
    /// is followed as before. A socket in the folder is no file beside it.
    #[cfg(unix)]
    #[test]
    fn a_folder_of_every_kind_walks_only_its_files() {
        let f = Folder::new(&["a.md", "b.md"]);
        std::fs::create_dir(f.0.join("nest")).unwrap();
        std::os::unix::fs::symlink(f.0.join("a.md"), f.0.join("link.md")).unwrap();
        drop(std::os::unix::net::UnixListener::bind(f.0.join("sock")).unwrap());
        let names = siblings(&f.path("a.md"));
        let bases: Vec<&str> = names.iter().map(|n| Path::new(n).file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(bases, ["a.md", "b.md", "link.md"], "{names:?}");
    }

    /// A file deleted while it is open — by another program, or by the
    /// person themselves: the walk still walks, to the folder's ends.
    #[test]
    fn a_file_deleted_meanwhile_does_not_stop_the_walk() {
        let f = Folder::new(&["a.md", "b.md", "c.md"]);
        std::fs::remove_file(f.0.join("b.md")).unwrap();
        let gone = f.path("b.md");
        assert_eq!(step(&gone, 1).as_deref(), Some(f.path("a.md").as_str()), "the next is the first");
        assert_eq!(step(&gone, -1).as_deref(), Some(f.path("c.md").as_str()), "the previous is the last");
    }

    /// A name no UTF-8 can hold is not in the walk: it neither opens as
    /// a step nor breaks the order of the names beside it. (A Mac's file
    /// system takes no such name.)
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn a_name_that_is_not_utf8_is_not_walked() {
        let f = Folder::new(&["a.md", "b.md"]);
        use std::os::unix::ffi::OsStringExt;
        std::fs::write(f.0.join(std::ffi::OsString::from_vec(b"odd\xff.md".to_vec())), b"x").unwrap();
        assert_eq!(siblings(&f.path("a.md")).len(), 2, "the odd name is skipped");
        assert_eq!(step(&f.path("a.md"), 1).as_deref(), Some(f.path("b.md").as_str()));
        assert_eq!(step(&f.path("b.md"), -1).as_deref(), Some(f.path("a.md").as_str()));
    }
}
