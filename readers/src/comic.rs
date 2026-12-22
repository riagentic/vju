//! Comic book archives: pictures in an archive, read in the order of
//! their names. A ZIP (`.cbz`) and a TAR (`.cbt`) are opened here; a RAR
//! (`.cbr`) and a 7z (`.cb7`) through the 7-Zip tool when it is
//! installed. Every page is a picture the window serves from a cache.

use crate::office_kit::{Ev, Pack, events, image_mime, natural};
use crate::schema::{Body, Doc, Page};
use crate::sig::Hit;
use crate::util;
use std::path::{Path, PathBuf};

/// The most pages one comic shows, and the most bytes they take.
const PAGE_CAP: usize = 2000;
const BYTE_CAP: u64 = 1024 * 1024 * 1024;

/// Keep the cached pages under 2 GB: the oldest comic's go first.
const CACHE_MAX: u64 = 2 * 1024 * 1024 * 1024;

/// Whether a member's name is a picture's.
fn pictured(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    // A Mac's archive keeps a shadow of every file: not a page.
    !file.starts_with("._")
        && !lower.starts_with("__macosx/")
        && ["png", "jpg", "jpeg", "gif", "webp", "bmp"]
            .iter()
            .any(|ext| file.rsplit_once('.').is_some_and(|(_, e)| e == *ext))
}

/// A TAR's regular files: `(name, bytes)`.
fn tar_members(b: &[u8]) -> Vec<(String, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0usize;
    let mut long: Option<String> = None;
    while let Some(head) = b.get(at..at + 512) {
        if head.iter().all(|c| *c == 0) || out.len() > 100_000 {
            break;
        }
        let field = |from: usize, len: usize| {
            let raw = &head[from..from + len];
            String::from_utf8_lossy(raw.split(|c| *c == 0).next().unwrap_or_default()).into_owned()
        };
        let size = usize::from_str_radix(field(124, 12).trim(), 8).unwrap_or(0);
        let Some(data) = b.get(at + 512..(at + 512).saturating_add(size)) else { break };
        at = (at + 512).saturating_add(size.div_ceil(512) * 512);
        match head[156] {
            // GNU's long name: the next member's name is this one's data.
            b'L' => long = Some(String::from_utf8_lossy(data).trim_end_matches('\0').to_string()),
            b'0' | 0 => {
                let prefix = field(345, 155);
                let name = field(0, 100);
                let name = long.take().unwrap_or(if prefix.is_empty() { name } else { format!("{prefix}/{name}") });
                out.push((name, data));
            }
            _ => long = None,
        }
    }
    out
}

/// What `ComicInfo.xml` says of the book, each under a plain name.
fn info(doc: Doc, xml: &str) -> Doc {
    const KNOWN: [(&str, &str); 10] = [
        ("Title", "title"),
        ("Series", "series"),
        ("Number", "issue"),
        ("Volume", "volume"),
        ("Year", "year"),
        ("Writer", "writer"),
        ("Penciller", "artist"),
        ("Publisher", "publisher"),
        ("Genre", "genre"),
        ("LanguageISO", "language"),
    ];
    let mut doc = doc;
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        let Ev::Open(t) = e else { continue };
        if let Some((_, key)) = KNOWN.iter().find(|(tag, _)| *tag == t.name).filter(|_| !t.empty) {
            let value = ev.text_until_close(t.name);
            if !value.trim().is_empty() && !doc.meta.iter().any(|m| m.k == *key) {
                doc = doc.meta(*key, value.trim().chars().take(300).collect::<String>());
            }
        }
    }
    doc
}

/// The folder a comic's pages are kept in: by the file's path, size and
/// time, so opening it again writes nothing.
fn cache_dir(path: &Path) -> Option<(PathBuf, PathBuf)> {
    use std::hash::{Hash, Hasher};
    let md = std::fs::metadata(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (std::path::absolute(path).ok()?, md.len(), md.modified().ok()).hash(&mut h);
    let root = util::cache_dir("comic");
    Some((root.join(format!("{:016x}", h.finish())), root))
}

/// The pages already in `dir`: regular files only, in their order.
fn cached(dir: &Path) -> Vec<PathBuf> {
    let mut pages: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten().map(|e| e.path()).filter(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file())).collect()
        })
        .unwrap_or_default();
    pages.retain(|p| p.file_name().is_some_and(|n| n != "done"));
    pages.sort();
    pages
}

/// A fresh, private folder for a comic's pages.
fn fresh(dir: &Path) -> Option<()> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).ok()?;
    util::private(dir, true);
    Some(())
}

/// `pages` (name, bytes), in their order, written into the cache: the
/// files the window serves.
fn keep(path: &Path, pages: &[(String, Vec<u8>)]) -> Option<Vec<PathBuf>> {
    use std::io::Write as _;
    let (dir, root) = cache_dir(path)?;
    if dir.join("done").is_file() {
        return Some(cached(&dir));
    }
    fresh(&dir)?;
    for (i, (name, bytes)) in pages.iter().enumerate() {
        let ext = name.rsplit_once('.').map_or("png", |(_, e)| e).to_ascii_lowercase();
        let ext = if ext.chars().all(|c| c.is_ascii_alphanumeric()) && ext.len() <= 5 { ext } else { "png".into() };
        // A new file only: nothing planted in the folder is written through.
        let file = dir.join(format!("{:05}.{ext}", i + 1));
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&file).ok()?;
        out.write_all(bytes).ok()?;
        util::private(&file, false);
    }
    std::fs::write(dir.join("done"), b"").ok()?;
    util::prune_dir(&root, CACHE_MAX, Some(&dir));
    Some(cached(&dir))
}

/// The pages of a RAR or a 7z comic, unpacked by the 7-Zip tool into the
/// cache: `(pages, members that are no page)`.
#[cfg(all(not(test), not(target_arch = "wasm32"), not(target_os = "android")))]
fn unpacked(path: &Path) -> Option<(Vec<PathBuf>, usize)> {
    use std::time::{Duration, Instant};
    let (dir, root) = cache_dir(path)?;
    if !dir.join("done").is_file() {
        fresh(&dir)?;
        let raw = dir.join("raw");
        let mut cmd = util::tool(&["7z", "7zz"]);
        cmd.arg("x").arg("-y").arg("-bd").arg(format!("-o{}", raw.display())).arg("--").arg(path);
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        let budget = Duration::from_secs(60);
        let ok = util::run_with_timeout(cmd, Instant::now() + budget, budget, "7z").is_ok_and(|s| s.success());
        if !ok {
            let _ = std::fs::remove_dir_all(&dir);
            return None;
        }
        // The pictures among what came out, in the order of their names:
        // regular files only, moved beside each other under a number.
        let mut found: Vec<(String, PathBuf)> = Vec::new();
        let mut folders = vec![raw.clone()];
        let mut others = 0usize;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).ok()?.flatten() {
                let p = entry.path();
                let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
                let name = p.strip_prefix(&raw).ok()?.to_string_lossy().replace('\\', "/");
                if md.is_dir() {
                    folders.push(p);
                } else if md.is_file() && pictured(&name) && found.len() < PAGE_CAP {
                    found.push((name, p));
                } else {
                    others += 1;
                }
            }
        }
        found.sort_by_key(|(name, _)| natural(name));
        for (i, (name, from)) in found.iter().enumerate() {
            let ext = name.rsplit_once('.').map_or("png", |(_, e)| e).to_ascii_lowercase();
            let to = dir.join(format!("{:05}.{ext}", i + 1));
            std::fs::rename(from, &to).ok()?;
            util::private(&to, false);
        }
        let _ = std::fs::remove_dir_all(&raw);
        std::fs::write(dir.join("done"), others.to_string()).ok()?;
        util::prune_dir(&root, CACHE_MAX, Some(&dir));
    }
    let others = std::fs::read_to_string(dir.join("done")).ok().and_then(|n| n.trim().parse().ok()).unwrap_or(0);
    Some((cached(&dir), others))
}

#[cfg(any(test, target_arch = "wasm32", target_os = "android"))]
fn unpacked(_path: &Path) -> Option<(Vec<PathBuf>, usize)> {
    None
}

/// Read a comic book archive.
pub fn read(doc: Doc, id: &str, bytes: &[u8], path: &Path) -> Result<Doc, String> {
    let label = doc.summary.clone();
    let mut doc = doc;
    let (files, others) = match id {
        "cbz" | "cbt" => {
            // The members, each with its bytes when it is a page.
            let mut pages: Vec<(String, Vec<u8>)> = Vec::new();
            let (mut others, mut total, mut left_out) = (0usize, 0u64, 0usize);
            let mut take = |name: &str, data: &mut dyn FnMut() -> Option<Vec<u8>>, doc: &mut Doc| {
                if name.ends_with('/') {
                    return;
                }
                if name.rsplit('/').next().is_some_and(|f| f.eq_ignore_ascii_case("ComicInfo.xml")) {
                    if let Some(xml) = data() {
                        *doc = info(std::mem::take(doc), &String::from_utf8_lossy(&xml));
                    }
                } else if !pictured(name) {
                    others += 1;
                } else if pages.len() >= PAGE_CAP || total >= BYTE_CAP {
                    left_out += 1;
                } else if let Some(bytes) = data().filter(|b| image_mime(b).is_some_and(|m| m != "image/svg+xml")) {
                    total += bytes.len() as u64;
                    pages.push((name.to_string(), bytes));
                } else {
                    others += 1;
                }
            };
            if id == "cbz" {
                let pack = Pack::open(bytes)?;
                for name in &pack.names {
                    take(name, &mut || pack.read(name), &mut doc);
                }
            } else {
                for (name, data) in tar_members(bytes) {
                    take(&name, &mut || Some(data.to_vec()), &mut doc);
                }
            }
            if left_out > 0 {
                doc = doc.note(format!(
                    "{} past the first {} are not shown",
                    util::counted(left_out, "page", "pages"),
                    pages.len()
                ));
            }
            if pages.is_empty() {
                return Ok(doc
                    .summary(format!("{label} · no pages"))
                    .body(Body::unsupported(format!("{label}: none of its members is a picture"))));
            }
            pages.sort_by_key(|(name, _)| natural(name));
            let Some(files) = keep(path, &pages) else {
                // No folder to keep pages in (a browser tab): the pages that
                // fit are carried in the page itself.
                let mut rich = crate::office_kit::Rich::default();
                for (_, bytes) in &pages {
                    rich.img(bytes, "");
                }
                let doc = doc.summary(format!("{label} · {}", util::counted(pages.len(), "page", "pages")));
                return Ok(rich.into_doc(doc, "comic"));
            };
            (files, others)
        }
        _ => match unpacked(path) {
            Some(found) => found,
            None => {
                return Ok(doc
                    .note("its pages are packed in a way read through the 7-Zip tool (7z), which is not installed or could not open it")
                    .body(Body::unsupported(format!("{label}: its pages could not be unpacked"))));
            }
        },
    };
    if files.is_empty() {
        return Ok(doc
            .summary(format!("{label} · no pages"))
            .body(Body::unsupported(format!("{label}: none of its members is a picture"))));
    }
    if others > 0 {
        doc = doc.note(format!(
            "{} in the archive {} no page",
            util::counted(others, "member", "members"),
            if others == 1 { "is" } else { "are" }
        ));
    }
    let pages: Vec<Page> = files
        .iter()
        .enumerate()
        .map(|(i, file)| Page { index: i + 1, text: String::new(), image: util::file_url(&file.to_string_lossy()) })
        .collect();
    Ok(doc
        .meta("pages", pages.len().to_string())
        .summary(format!("{label} · {}", util::counted(pages.len(), "page", "pages")))
        .body(Body::Pages { pages }))
}

pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

pub fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

pub fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip::tests::stored_members;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\npixels";

    fn tar(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, data) in members {
            let mut head = [0u8; 512];
            head[..name.len()].copy_from_slice(name.as_bytes());
            head[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
            head[156] = b'0';
            out.extend(head);
            out.extend(*data);
            out.resize(out.len().div_ceil(512) * 512, 0);
        }
        out.extend([0u8; 1024]);
        out
    }

    /// The file a page's URL names.
    fn file_of(page: &Page) -> PathBuf {
        let path = page.image.split_once("/file").map_or(page.image.as_str(), |(_, p)| p);
        let path = vju_doc::source::percent_decode(path);
        // `/C:/a` in the URL is Windows' `C:/a`.
        PathBuf::from(if cfg!(windows) { path.trim_start_matches('/') } else { &path })
    }

    /// Pages are the archive's pictures in the natural order of their
    /// names (10 after 9), whatever the archive's own order; what is no
    /// picture is counted; `ComicInfo.xml` gives the book's facts.
    #[test]
    fn a_comic_shows_its_pictures_in_the_order_of_their_names() {
        let nine = [PNG, b"9"].concat();
        let ten = [PNG, b"10"].concat();
        let members: [(&str, &[u8]); 7] = [
            ("book/page10.png", &ten),
            ("book/page9.png", &nine),
            ("book/", b""),
            (
                "ComicInfo.xml",
                b"<ComicInfo><Title>Night &amp; Day</Title><Series>Days</Series><Number>3</Number></ComicInfo>",
            ),
            ("notes.txt", b"hello"),
            ("__MACOSX/book/._page9.png", PNG),
            ("book/fake.png", b"not a picture"),
        ];
        for (name, id, bytes) in [("a.cbz", "cbz", stored_members(&members)), ("a.cbt", "cbt", tar(&members))] {
            let p = crate::scratch::file(name, &bytes);
            assert_eq!(crate::detect::detect(&p).unwrap().format.id, id);
            let doc = crate::office::read(&p, Some(id)).unwrap();
            let Body::Pages { pages } = &doc.body else { panic!("{:?}", doc.body) };
            assert_eq!(pages.len(), 2, "{:?}", doc.notes);
            assert_eq!(std::fs::read(file_of(&pages[0])).unwrap(), nine, "page 9 comes before page 10");
            assert_eq!(std::fs::read(file_of(&pages[1])).unwrap(), ten);
            assert!(doc.notes.iter().any(|n| n == "3 members in the archive are no page"), "{:?}", doc.notes);
            let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map(|m| m.v.as_str());
            assert_eq!(
                (meta("title"), meta("series"), meta("issue"), meta("pages")),
                (Some("Night & Day"), Some("Days"), Some("3"), Some("2"))
            );
            assert!(doc.summary.ends_with(" · 2 pages"), "{}", doc.summary);
            // Opened again, the same pages are served; then the test's own are removed.
            let again = crate::office::read(&p, Some(id)).unwrap();
            assert_eq!(again.body, doc.body);
            let _ = std::fs::remove_dir_all(file_of(&pages[0]).parent().unwrap());
        }
        // An archive with no picture says so; a cut one never panics.
        let p = crate::scratch::file("none.cbz", stored_members(&[("a.txt", b"x")]));
        assert!(matches!(crate::office::read(&p, Some("cbz")).unwrap().body, Body::Unsupported { .. }));
        let whole = tar(&members);
        for cut in (0..whole.len()).step_by(97) {
            let _ = tar_members(&whole[..cut]);
        }
    }
}
