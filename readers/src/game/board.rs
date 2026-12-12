//! Board-game records, interactive fiction and tile maps.

mod bridge;
mod chess;
mod draw;
mod fiction;
mod go;
mod maps;

use super::Src;
use crate::schema::Doc;
use crate::sig::Hit;
use crate::util;

/// The most of a text record that is read.
const TEXT_READ: usize = 4 * 1024 * 1024;

/// The file's text (its first 4 MB), and whether more follows.
fn text_of(src: &Src) -> (String, bool) {
    let cut = src.head.len() > TEXT_READ || !src.whole();
    (util::decode(&src.head[..src.head.len().min(TEXT_READ)]).0, cut)
}

/// By signature: the file's first bytes (up to 1 MB).
pub(super) fn magic(head: &[u8]) -> Option<Hit> {
    fiction::magic(head)
}

/// A closer look at what the core named `id`.
pub(super) fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "aiff" => fiction::refine(head),
        "xml" | "json" => maps::refine(id, head),
        // A record whose first line another text format's lead matched
        // (`[Event …]` reads like a section, `(;` like a list).
        "ini" | "toml" | "lisp" | "scheme" | "txt" | "conf" => std::str::from_utf8(&head[..head.len().min(4096)])
            .ok()
            .and_then(|t| text(t.trim_start()))
            .map(|(hit, _)| hit),
        _ => None,
    }
}

/// A ZIP the core could not name, by its members' names.
pub(super) fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead; `true` marks a weak one.
pub(super) fn text(text: &str) -> Option<(Hit, bool)> {
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().find(|l| !l.trim().is_empty() && !l.starts_with('%') && !l.starts_with('#'))?.trim();
    if let Some((name, _)) = chess::tag_pair(first) {
        // Both are tag pairs: a deal's tags tell bridge from chess.
        let lead = &text[..text.len().min(4096)];
        if lead.contains("[Deal \"") || lead.contains("[Dealer \"") {
            return Some((("pbn", "tag pairs with a deal"), false));
        }
        let chess = ["Event", "Site", "Date", "Round", "White", "Black", "Result", "FEN", "Variant"];
        return (chess.contains(&name.as_str()) && (lead.contains("[White \"") || lead.contains("[Result \"")))
            .then_some((("pgn", "PGN tag pairs"), false));
    }
    if first.starts_with("(;")
        && ["GM[", "FF[", "SZ[", "B[", "W[", "AB[", "CA["].iter().any(|p| text[..text.len().min(4096)].contains(p))
    {
        return Some((("sgf", "an SGF game tree"), false));
    }
    chess::is_fen(first).then_some((("fen", "a chess position: eight ranks and a side to move"), false))
}

/// The view of a file of format `id`; `None` when the id is not this
/// module's.
pub(super) fn read(id: &str, src: &Src) -> Option<Result<Doc, String>> {
    Some(match id {
        "pgn" => chess::read_pgn(src),
        "fen" => chess::read_fen(src),
        "sgf" => go::read(src),
        "pbn" => bridge::read(src),
        "tiled-map" | "tiled-tileset" | "ldtk" => maps::read(id, src),
        "zcode" | "blorb" | "glulx" | "tads" => fiction::read(id, src),
        _ => return None,
    })
}
