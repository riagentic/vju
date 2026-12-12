//! Game archives and engine data: what a game ships.
//!
//! id Software's and Valve's files in [`id`], Blizzard's in
//! [`blizzard`], Bethesda's in [`bethesda`], the engines' packages
//! (Unreal, Unity, Godot, RPG Maker, Ren'Py, GameMaker, RAGE) in
//! [`engine`]. Every directory is read where its header points, each
//! offset checked against the file; nothing a file carries is run.

mod bethesda;
mod blizzard;
mod engine;
mod id;

use super::{Src, get, le};
use crate::schema::{Body, Doc};
use crate::sig::Hit;

/// By signature: the file's first bytes (up to 1 MB).
pub(super) fn magic(h: &[u8]) -> Option<Hit> {
    let v = |at| le(h, at, 4);
    let m = get(h, 0, 4)?;
    Some(match m {
        b"IWAD" | b"PWAD" if v(4)? < 1 << 24 && v(8)? >= 12 => ("doom-wad", "Doom WAD header"),
        b"PACK" if id::quake_pak(h) => ("pak", "Quake PACK header"),
        b"KenS" if h.starts_with(b"KenSilverman") => ("grp", "Build engine GRP header"),
        b"RFF\x1a" => ("rff", "RFF header"),
        [0x34, 0x12, 0xaa, 0x55] if matches!(v(4)?, 1 | 2) => ("vpk", "VPK header"),
        b"IBSP" if matches!(v(4)?, 38 | 46 | 47) => ("bsp", "Quake II/III BSP header"),
        b"VBSP" if (17..=29).contains(&(v(4)? & 0xffff)) => ("bsp", "Source BSP header"),
        b"BSP2" => ("bsp", "Quake BSP2 header"),
        b"HL2D" if h.starts_with(b"HL2DEMO\0") => ("dem", "Source demo header"),
        b"HLDE" if h.starts_with(b"HLDEMO\0\0") => ("dem", "Half-Life demo header"),
        b"IDPO" if v(4)? == 6 => ("game-model", "Quake model header"),
        b"IDST" if matches!(v(4)?, 10 | 44..=53) => ("game-model", "Half-Life/Source model header"),
        b"IDP2" if v(4)? == 8 => ("md2", "Quake II model header"),
        b"IDP3" if v(4)? == 15 => ("md3", "Quake III model header"),
        b"MPQ\x1a" | b"MPQ\x1b" => ("mpq", "MPQ header"),
        b"HM3W" => ("w3x", "Warcraft III map header"),
        b"Warc" if h.starts_with(b"Warcraft III recorded game\x1a\0") => ("w3g", "Warcraft III replay header"),
        b"TES4" if get(h, 20, 4) == Some(b"HEDR") || get(h, 24, 4) == Some(b"HEDR") => ("esp", "TES4 plugin header"),
        b"TES3" if get(h, 16, 4) == Some(b"HEDR") => ("esp", "TES3 plugin header"),
        b"BSA\0" if (103..=105).contains(&v(4)?) => ("bsa", "BSA header"),
        b"BTDX" if matches!(get(h, 8, 4)?, b"GNRL" | b"DX10") => ("ba2", "BA2 header"),
        b"TESV" if h.starts_with(b"TESV_SAVEGAME") => ("bethesda-save", "Skyrim save header"),
        b"FO4_" if h.starts_with(b"FO4_SAVEGAME") => ("bethesda-save", "Fallout 4 save header"),
        b"FO3S" if h.starts_with(b"FO3SAVEGAME") => ("bethesda-save", "Fallout 3 save header"),
        b"TES4" if h.starts_with(b"TES4SAVEGAME") => ("bethesda-save", "Oblivion save header"),
        b"VER2" if engine::gta_img(h) => ("gta-img", "GTA IMG version 2 header"),
        [b'R', b'P', b'F', b'0'..=b'8'] | [b'0'..=b'8', b'F', b'P', b'R'] => ("rpf", "RPF header"),
        [0xc1, 0x83, 0x2a, 0x9e] | [0x9e, 0x2a, 0x83, 0xc1] => ("unreal-package", "Unreal package tag"),
        b"Unit" if [&b"UnityFS\0"[..], b"UnityWeb\0", b"UnityRaw\0"].iter().any(|s| h.starts_with(s)) => {
            ("unity-bundle", "Unity bundle signature")
        }
        b"GDPC" if v(4)? <= 3 => ("godot-pck", "Godot PCK header"),
        b"RGSS" if h.starts_with(b"RGSSAD\0") && matches!(h.get(7)?, 1 | 3) => ("rgssad", "RGSSAD header"),
        b"RPA-" if h.starts_with(b"RPA-3.0 ") || h.starts_with(b"RPA-2.0 ") => ("rpa", "Ren'Py archive header"),
        _ => return None,
    })
}

/// A closer look at what the core named `id`: a gzip whose tar opens
/// with a Unity asset's folder, a `FORM` that is GameMaker's.
pub(super) fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "gzip" if engine::unitypackage_head(head) => Some(("unitypackage", "gzipped tar of Unity asset folders")),
        // GameMaker's form is no IFF: its first chunk says so.
        "aiff" if get(head, 8, 4) == Some(b"GEN8") => Some(("gamemaker", "GameMaker FORM, GEN8 chunk")),
        _ => None,
    }
}

/// A ZIP the core could not name, by its members' names.
pub(super) fn zip(_names: &[&str], _mimetype: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead; `true` marks a weak one.
pub(super) fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

/// The view of a file of format `id`; `None` when the id is not this
/// module's. A file whose header does not hold shows its bytes, said so.
pub(super) fn read(id: &str, src: &Src) -> Option<Result<Doc, String>> {
    let view: fn(&Src) -> Option<Doc> = match id {
        "doom-wad" => id::wad,
        "pak" | "unreal-pak" => id::pak,
        "pk4" | "love" => return Some(engine::zip_kind(id, src)),
        "grp" => id::grp,
        "rff" => id::rff,
        "vpk" => id::vpk,
        "gcf" => id::gcf,
        "bsp" => id::bsp,
        "dem" => id::dem,
        "game-model" => id::mdl,
        "md2" => id::md2,
        "md3" => id::md3,
        "mpq" => blizzard::mpq,
        "w3x" => blizzard::w3x,
        "w3g" => blizzard::w3g,
        "esp" => bethesda::plugin,
        "bsa" => bethesda::bsa,
        "ba2" => bethesda::ba2,
        "bethesda-save" => bethesda::save,
        "gta-img" => engine::img,
        "rpf" => engine::rpf,
        "unreal-package" => engine::uasset,
        "unity-bundle" => engine::unity_bundle,
        "unity-assets" => engine::unity_assets,
        "unitypackage" => return Some(engine::unitypackage(src)),
        "godot-pck" => engine::pck,
        "rgssad" => engine::rgssad,
        "rpa" => engine::rpa,
        "gamemaker" => engine::gamemaker,
        _ => return None,
    };
    Some(Ok(view(src).unwrap_or_else(|| {
        let doc = src.doc(id);
        let why = format!("its header is cut or is not a {}'s", doc.summary);
        src.bytes_view(doc.note(why))
    })))
}

/// A 32-bit little-endian field.
fn u32at(b: &[u8], at: usize) -> Option<u32> {
    le(b, at, 4).map(|v| v as u32)
}

/// A 32-bit little-endian float.
fn f32at(b: &[u8], at: usize) -> Option<f32> {
    u32at(b, at).map(f32::from_bits)
}

/// A NUL-ended (or field-long) string, read as UTF-8.
fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

/// `doc` whose summary leads with its label, then `facts`.
fn lead(doc: Doc, facts: &[&str]) -> Doc {
    let mut parts = vec![doc.summary.clone()];
    parts.extend(facts.iter().filter(|f| !f.is_empty()).map(|f| f.to_string()));
    doc.summary(parts.join(" · "))
}

/// `doc` with nothing to show beyond its facts.
fn facts_only(doc: Doc) -> Doc {
    doc.body(Body::None)
}

/// Seconds as `1:02:03` or `2:03`.
fn clock(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// What this module's tests share.
#[cfg(test)]
mod testkit {
    pub use crate::game::probe::{meta, pixels, view};
    use crate::schema::{Body, Doc};

    /// The names of a listing body.
    pub fn names(doc: &Doc) -> Vec<String> {
        match &doc.body {
            Body::Archive { entries, .. } => entries.iter().map(|e| e.name.clone()).collect(),
            Body::Sections { sections } => sections.iter().map(|s| s.name.clone()).collect(),
            other => panic!("no listing: {other:?}"),
        }
    }

    /// Every prefix of `bytes` read as `name`: no cut makes a reader panic.
    pub fn cuts(name: &str, bytes: &[u8]) {
        let step = (bytes.len() / 97).max(1);
        for cut in (0..bytes.len()).step_by(step) {
            let p = crate::scratch::file(name, &bytes[..cut]);
            let id = crate::detect::detect(&p).unwrap().format.id;
            _ = crate::game::read(&p, Some(id));
            // The named format's reader too, whatever the cut bytes say.
            let named = crate::registry::by_ext(name.rsplit('.').next().unwrap()).map(|f| f.id);
            if let Some(id) = named {
                _ = crate::game::read(&p, Some(id));
            }
        }
    }

    pub fn u32s(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|n| n.to_le_bytes()).collect()
    }

    /// `s` in a NUL-padded field of `n` bytes.
    pub fn field(s: &str, n: usize) -> Vec<u8> {
        let mut b = s.as_bytes().to_vec();
        b.resize(n, 0);
        b
    }
}
