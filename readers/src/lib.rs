//! The readers' shared core: the format registry, detection, and the
//! helpers each family's binary uses.
//!
//! One binary per family (`view-read-text`, `view-read-img`, …): the view
//! starts only the one a file needs, so a 2 MB reader never pays for a PDF
//! parser, and a file no reader knows costs one small process. Every
//! reader writes one [`Doc`] as JSON and exits; the view only draws it.

pub use view_doc::{registry, schema};

pub mod archive;
pub mod bin;
pub mod cert;
pub mod data;
pub mod detect;
pub mod diff;
pub mod font;
pub mod ical;
pub mod img;
pub mod inline;
pub mod media;
pub mod office;
pub mod pdf;
pub mod sqlite;
pub mod sub;
pub mod table;
pub mod text;
pub mod torrent;
pub mod util;
pub mod vcard;
pub mod wasm;
pub mod zip;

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
        Ok(doc) => {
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
    println!("{}", serde_json::json!({ "error": why }));
    std::process::ExitCode::FAILURE
}

/// `path` must be a file this process may read: the refusal names why.
pub fn file(path: &Path) -> Result<(), String> {
    let md = std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if md.is_dir() {
        return Err(format!("{} is a folder, not a file", path.display()));
    }
    Ok(())
}

/// The format asked for, else detection's.
pub fn format_of(path: &Path, asked: Option<&str>) -> String {
    asked
        .map(str::to_string)
        .unwrap_or_else(|| detect::detect(path).map(|g| g.format.id.to_string()).unwrap_or_else(|_| "bin".into()))
}
