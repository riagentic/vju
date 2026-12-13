//! The readers' shared core: the format registry, detection, and the
//! helpers each family's binary uses.
//!
//! One binary per family (`view-read-text`, `view-read-img`, …): the view
//! starts only the one a file needs, so a 2 MB reader never pays for a PDF
//! parser, and a file no reader knows costs one small process. Every
//! reader writes one [`Doc`] as JSON and exits; the view only draws it.

pub use view_doc::{registry, schema};

pub mod appimage;
pub mod archive;
pub mod astro;
pub mod astro_tile;
pub mod avro;
pub mod bin;
pub mod bio;
pub mod bio_align;
pub mod bio_struct;
pub mod bio_tree;
pub mod binfmt;
pub mod bundle;
pub mod cab;
pub mod binkit;
pub mod bytecode;
pub mod cad;
pub mod cert;
pub mod chem;
pub mod chem_data;
pub mod chem_draw;
pub mod chiptune;
pub mod charset;
pub mod cloud;
pub mod cnc;
pub mod codec;
pub mod columnar;
pub mod comic;
pub mod conf;
pub mod crash;
pub mod data;
pub mod detect;
pub mod diff;
pub mod disk;
pub mod film;
pub mod dkit;
pub mod dmg;
pub mod ebook;
pub mod ebook_mobi;
pub mod draw2d;
pub mod drawing;
pub mod eda;
pub mod elf;
pub mod firmware;
pub mod font;
pub mod found;
pub mod fwimg;
pub mod fsimg;
pub mod game;
pub mod geo;
pub mod geo_bin;
pub mod geo_map;
pub mod geo_grid;
pub mod geo_vec;
pub mod geo_vec_json;
pub mod geo_vec_text;
pub mod gitfmt;
pub mod hdf5;
pub mod ical;
pub mod img;
pub mod img_app;
pub mod img_old;
pub mod img_pal;
pub mod img_pic;
pub mod img_raw;
pub mod img_std;
pub mod img_tex;
pub mod img_tool;
pub mod img_xcf;
pub mod inline;
pub mod kinds;
pub mod letter;
pub mod macho;
pub mod mail;
pub mod media;
pub mod metafile;
pub mod mxml;
pub mod mlmodel;
pub mod money;
pub mod msg;
pub mod msi;
pub mod mime;
pub mod lake;
pub mod mesh;
pub mod native;
pub mod objfile;
pub mod netcdf;
pub mod office;
pub mod office_biff;
pub mod office_chart;
pub mod office_doc97;
pub mod office_flow;
pub mod office_formula;
pub mod office_kit;
pub mod office_legacy;
pub mod office_more;
pub mod office_numfmt;
pub mod office_odf;
pub mod office_ooxml;
pub mod office_ppt97;
pub mod office_pptx;
pub mod office_rtf;
pub mod office_xlsb;
pub mod office_xps;
pub mod office_xlsx;
pub mod office_xml;
pub mod ole;
pub mod oldarc;
pub mod optical;
pub mod orc;
pub mod osart;
pub mod parquet;
pub mod pdf;
pub mod pe;
pub mod pkg;
pub mod pimxml;
pub mod playlist;
pub mod medical;
pub mod medical_dicom;
pub mod medical_edf;
pub mod medical_vol;
pub mod plot;
pub mod probe;
pub mod rar;
pub mod records;
pub mod render3d;
pub mod sci;
pub mod score;
pub mod serial;
pub mod sevenz;
pub mod scixml;
pub mod sig;
pub mod sound;
pub mod sqfs;
pub mod sqlite;
pub mod stats;
pub mod streams;
pub mod sub;
pub mod table;
pub mod tar;
pub mod text;
pub mod text_roff;
pub mod torrent;
pub mod tracker;
pub mod util;
pub mod vcard;
pub mod wasm;
pub mod wrap;
pub mod xar;
pub mod zip;

// The `sec` pack's modules. Fonts: outlines and sfnt.
pub mod cff;
pub mod font_draw;
pub mod type1;

// Fonts: bitmap fonts and files that describe a font.
pub mod bitmapfont;
pub mod font_misc;

// Certificates and what is built of ASN.1; key stores.
pub mod cms;
pub mod keystore;

// OpenPGP, SSH and the other keys.
pub mod pgp;
pub mod sec_keys;
pub mod sshkey;

// Tokens and encrypted containers.
pub mod cryptfs;
pub mod sec_vault;
pub mod token;

// What those readers share.
pub(crate) mod seckit;

/// Test files: each in a folder of its own, deleted with it.
#[cfg(test)]
pub(crate) mod scratch {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn every_file_says_where_it_is_and_who_may_read_it() {
        let f = file("a.txt", "hi");
        let meta = super::fs_meta(&f);
        let get = |k: &str| meta.iter().find(|m| m.k == k).map(|m| m.v.clone());
        assert_eq!(get("path").as_deref(), Some(&*f.to_string_lossy()));
        assert!(get("modified").unwrap().ends_with(" UTC"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&*f, std::fs::Permissions::from_mode(0o640)).unwrap();
            let p = super::fs_meta(&f).into_iter().find(|m| m.k == "permissions").unwrap().v;
            assert_eq!(p, "rw-r----- (640)");
        }
    }

    /// A file holding `bytes`, named `name`; gone when this drops.
    pub struct File(PathBuf);

    pub fn file(name: &str, bytes: impl AsRef<[u8]>) -> File {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("view-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        File(p)
    }

    impl std::ops::Deref for File {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }
}

use std::path::Path;

/// The detector util's `main`: `<path>` → one JSON guess on stdout (its
/// format, family, MIME, certainty and whether the name lied).
pub fn detect_main() -> std::process::ExitCode {
    let Some(arg) = std::env::args_os().nth(1) else {
        return refuse("usage: view-detect <file>");
    };
    let path = std::path::PathBuf::from(arg);
    match detect::detect(&path) {
        Ok(g) => {
            let out = serde_json::json!({
                "path": path.to_string_lossy(),
                "format": g.format.id,
                "label": g.format.label(),
                "family": g.format.family.as_str(),
                "bin": g.format.family.bin(),
                "mime": g.mime,
                "sure": g.sure.as_str(),
                "why": g.why,
                "ext": g.ext,
                "mismatch": g.mismatch(),
            });
            println!("{out}");
            std::process::ExitCode::SUCCESS
        }
        Err(why) => refuse(&why),
    }
}

/// Run one family's reader from a binary's `main`: `<path> [format]`,
/// one JSON document on stdout; a refusal is `{"error": …}`, exit 1.
pub fn run(reader: fn(&Path, Option<&str>) -> Result<schema::Doc, String>) -> std::process::ExitCode {
    let mut args = std::env::args_os().skip(1).map(std::path::PathBuf::from);
    let Some(path) = args.next() else {
        return refuse("usage: <reader> <file> [format]");
    };
    let format = args.next().map(|f| f.to_string_lossy().into_owned());
    match reader(&path, format.as_deref()) {
        Ok(mut doc) => {
            doc.meta.extend(fs_meta(&path));
            // The net: whatever the file made the reader hold, no field
            // of the document the window draws is a wall.
            let doc = doc.bounded();
            match serde_json::to_string(&doc) {
                Ok(json) => println!("{json}"),
                Err(e) => return refuse(&format!("cannot serialize the document: {e}")),
            }
            std::process::ExitCode::SUCCESS
        }
        Err(why) => refuse(&why),
    }
}

fn refuse(why: &str) -> std::process::ExitCode {
    // A reason is a field too: bounded, however long the file's own words
    // it carries were.
    println!("{}", serde_json::json!({ "error": schema::clip(why, schema::FIELD_CAP) }));
    std::process::ExitCode::FAILURE
}

/// What the file system says of `path`, for every format alike: where it
/// is, when it changed, who may read it.
pub fn fs_meta(path: &Path) -> Vec<schema::Meta> {
    use schema::Meta;
    let Ok(md) = std::fs::metadata(path) else { return Vec::new() };
    let when = |t: std::io::Result<std::time::SystemTime>| {
        let t = t.ok()?;
        let s = match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        };
        Some(view_doc::utc(s))
    };
    let mut out = vec![Meta::new("path", std::path::absolute(path).unwrap_or(path.into()).to_string_lossy())];
    out.extend(when(md.modified()).map(|t| Meta::new("modified", t)));
    out.extend(when(md.created()).map(|t| Meta::new("created", t)));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = md.mode();
        let rwx: String = (0..9).rev().map(|i| if m >> i & 1 == 1 { b"xwr"[i % 3] as char } else { '-' }).collect();
        out.push(Meta::new("permissions", format!("{rwx} ({:o})", m & 0o7777)));
        out.push(Meta::new("owner", format!("uid {} · gid {}", md.uid(), md.gid())));
    }
    #[cfg(not(unix))]
    out.push(Meta::new("permissions", if md.permissions().readonly() { "read-only" } else { "read-write" }));
    out
}

/// `path` must be a file this process may read: the refusal names why.
pub fn file(path: &Path) -> Result<(), String> {
    let md = std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if md.is_dir() {
        return Err(format!("{} is a folder, not a file", path.display()));
    }
    if !md.is_file() {
        // A pipe would wait for a writer that may never come; a device
        // would read forever. Neither holds bytes a reader can show.
        return Err(format!("{} is not a regular file: a pipe, device or socket holds no bytes", path.display()));
    }
    Ok(())
}

/// The most bytes one reader parses whole. Past it a read is refused by
/// its size alone, before a byte is loaded: the view shows the refusal's
/// reason and the file's first bytes, and a parse no view can show (text
/// stops at `TEXT_CAP`, tables at `ROW_CAP`) never spends gigabytes on it.
pub const PARSE_CAP: u64 = 2 * 1024 * 1024 * 1024;

/// A whole file's bytes for parsing: the one door every whole read goes
/// through, so no reader can be made to load more than [`PARSE_CAP`].
pub fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    let md = std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if md.len() > PARSE_CAP {
        return Err(format!(
            "{} is {} — too big to parse; its first bytes are shown instead",
            path.display(),
            util::size(md.len())
        ));
    }
    std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// The format asked for, else detection's.
pub fn format_of(path: &Path, asked: Option<&str>) -> String {
    asked
        .map(str::to_string)
        .unwrap_or_else(|| detect::detect(path).map(|g| g.format.id.to_string()).unwrap_or_else(|_| "bin".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder, a pipe, a device, a socket: none is a file to read, and
    /// each names why instead of waiting or reading forever.
    #[test]
    fn only_regular_files_are_files() {
        let dir = std::env::temp_dir().join(format!("view-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let err = file(&dir).unwrap_err();
        assert!(err.contains("folder"), "{err}");
        let f = dir.join("a.txt");
        std::fs::write(&f, b"x").unwrap();
        file(&f).expect("a regular file is a file");
        #[cfg(unix)]
        {
            let err = file(Path::new("/dev/null")).unwrap_err();
            assert!(err.contains("not a regular file"), "{err}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file past the parse cap is refused by its size alone: a sparse
    /// giant costs one stat, never a gigabyte of memory.
    #[test]
    fn a_huge_file_is_refused_by_its_size() {
        let dir = std::env::temp_dir().join(format!("view-huge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("big.bin");
        std::fs::File::create(&p).unwrap().set_len(PARSE_CAP + 1).unwrap();
        let err = read_file(&p).unwrap_err();
        assert!(err.contains("too big"), "{err}");
        let small = dir.join("small.bin");
        std::fs::write(&small, b"x").unwrap();
        assert_eq!(read_file(&small).unwrap(), b"x");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
