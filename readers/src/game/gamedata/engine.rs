//! The engines' packages: Unreal, Unity, Godot, RPG Maker, Ren'Py,
//! GameMaker, RAGE and GTA archives, and the ZIPs games ship as.

use super::id::fstring;
use super::{cstr, facts_only, lead, u32at};
use crate::game::{Members, Src, ascii, be, get, le, table};
use crate::schema::{Body, Doc, Peek, Section};
use crate::util;
use std::io::Read;

/// The most directory entries one walk reads.
const ENTRY_CAP: usize = 1 << 20;

/// Whether a `VER2` head is a GTA archive: its first entry is a name.
pub fn gta_img(h: &[u8]) -> bool {
    let Some(n) = le(h, 4, 4) else { return false };
    n == 0 || get(h, 16, 24).is_some_and(|name| name[0].is_ascii_graphic() && name.contains(&0))
}

/// A GTA IMG (version 2): its directory of 2 KB sectors.
pub fn img(src: &Src) -> Option<Doc> {
    let h = &src.head;
    if get(h, 0, 4)? != b"VER2" {
        return None;
    }
    let n = le(h, 4, 4)?;
    let fit = (n.min(src.size.saturating_sub(8) / 32) as usize).min(ENTRY_CAP);
    let dir = src.at(8, fit * 32)?;
    let mut m = Members::default();
    for e in dir.as_chunks::<32>().0 {
        let sectors = le(e, 4, 2)?.max(le(e, 6, 2)?);
        m.push(cstr(&e[8..]), sectors * 2048, sectors * 2048, "stored");
    }
    let mut doc = src.doc("gta-img");
    if (fit as u64) < n {
        doc = doc.note(format!("the header says {n} files; {fit} fit in the file"));
    }
    let doc = lead(doc, &[&util::counted(m.count, "file", "files"), &util::size(m.size)]);
    Some(m.listed(doc, ("file", "files")))
}

/// A RAGE package: its version and, for the open layout of version 7,
/// its counts and how it is locked.
pub fn rpf(src: &Src) -> Option<Doc> {
    let h = get(&src.head, 0, 16)?;
    // Version 7 writes its tag little-endian, the older ones as text.
    let (version, little) = match h {
        [b'R', b'P', b'F', v @ b'0'..=b'8', ..] => (*v - b'0', false),
        [v @ b'0'..=b'8', b'F', b'P', b'R', ..] => (*v - b'0', true),
        _ => return None,
    };
    let game = match version {
        0 => "Table Tennis",
        2 => "Grand Theft Auto IV",
        3 => "Grand Theft Auto IV (audio), Midnight Club",
        4 => "Max Payne 3",
        6 => "Red Dead Redemption",
        7 => "Grand Theft Auto V",
        8 => "Red Dead Redemption 2",
        _ => "",
    };
    let mut doc = src.doc("rpf").meta("version", version.to_string());
    if !game.is_empty() {
        doc = doc.meta("used by", game);
    }
    let mut entries = String::new();
    if version == 7 && little {
        let n = le(h, 4, 4)?;
        let lock = match get(h, 12, 4)? {
            b"NEPO" | b"OPEN" => "none (open)".to_string(),
            [0, 0, 0, 0] => "none".to_string(),
            [0xf9, 0xff, 0xff, 0x0f] => "AES".to_string(),
            [0xff, 0xff, 0xef, 0x0f] => "NG (per-file keys)".to_string(),
            other => format!("unknown ({})", crate::game::hex(other)),
        };
        doc = doc.meta("entries", n.to_string()).meta("names", util::size(le(h, 8, 4)?)).meta("encryption", lock);
        entries = util::counted(n as usize, "entry", "entries");
    } else if version == 2 || version == 3 {
        let n = le(h, 8, 4)?;
        doc = doc
            .meta("entries", n.to_string())
            .meta("table of contents", util::size(le(h, 4, 4)?))
            .meta("encryption", if le(h, 12, 4)? == 0 { "none" } else { "AES" });
        entries = util::counted(n as usize, "entry", "entries");
    }
    Some(facts_only(lead(doc, &[&format!("version {version}"), &entries])))
}

/// An Unreal package (`.uasset`, `.umap`, `.upk`): its versions and,
/// where the summary's layout is known, its tables and first names.
pub fn uasset(src: &Src) -> Option<Doc> {
    let h = &src.head[..];
    let swapped = match get(h, 0, 4)? {
        [0xc1, 0x83, 0x2a, 0x9e] => false,
        [0x9e, 0x2a, 0x83, 0xc1] => true,
        _ => return None,
    };
    let doc = src.doc("unreal-package");
    if swapped {
        let doc = doc.meta("byte order", "big-endian (a console's package)");
        return Some(facts_only(lead(doc.note("a big-endian package: its summary is not read"), &["big-endian"])));
    }
    let i32at = |at: usize| u32at(h, at).map(|v| v as i32);
    let legacy = i32at(4)?;
    if legacy >= 0 {
        return ue3(src, doc);
    }
    let mut at = 8;
    if legacy != -4 {
        at += 4;
    }
    let ue4 = i32at(at)?;
    at += 4;
    let ue5 = if legacy <= -8 {
        at += 4;
        i32at(at - 4)?
    } else {
        0
    };
    let licensee = i32at(at)?;
    at += 4;
    let engine = if legacy <= -8 { "Unreal Engine 5" } else { "Unreal Engine 4" };
    let mut doc = doc.meta("engine", engine).meta("package format", legacy.to_string());
    let unversioned = ue4 == 0 && ue5 == 0 && licensee == 0;
    doc = if unversioned {
        doc.meta("object version", "unversioned (cooked for a game's own build)")
    } else if ue5 != 0 {
        doc.meta("object version", format!("UE4 {ue4}, UE5 {ue5}")).meta("licensee version", licensee.to_string())
    } else {
        doc.meta("object version", ue4.to_string()).meta("licensee version", licensee.to_string())
    };
    // The summary's next fields came and went with the versions: they
    // are read only where the layout is the long-lived one, and kept
    // only when every count and offset lies inside the header.
    let tables = (|| {
        if legacy > -6 || (ue5 >= 1016) {
            return None;
        }
        let customs = usize::try_from(i32at(at)?).ok().filter(|n| *n <= 4096)?;
        let mut at = at + 4 + customs * 20;
        let header = u32at(h, at)? as u64;
        at += 4;
        let (folder, next) = fstring(h, at)?;
        at = next;
        let flags = u32at(h, at)?;
        let (names, names_at) = (u32at(h, at + 4)? as u64, u32at(h, at + 8)? as u64);
        at += 12;
        if ue5 >= 1008 {
            at += 8;
        }
        if flags & 0x8000_0000 == 0 && (ue4 >= 516 || unversioned) {
            at = fstring(h, at)?.1;
        }
        if ue4 >= 459 || unversioned {
            at += 8;
        }
        let (exports, exports_at) = (u32at(h, at)? as u64, u32at(h, at + 4)? as u64);
        let (imports, imports_at) = (u32at(h, at + 8)? as u64, u32at(h, at + 12)? as u64);
        let inside = |n: u64, off: u64| n <= 1 << 24 && off <= header && (n == 0 || off >= at as u64);
        (header >= at as u64
            && header <= src.size
            && inside(names, names_at)
            && inside(exports, exports_at)
            && inside(imports, imports_at))
        .then_some((header, folder, flags, (names, names_at), exports, imports))
    })();
    let mut facts = vec![engine.to_string()];
    if let Some((header, folder, flags, (names, names_at), exports, imports)) = tables {
        doc = doc.meta("header", util::size(header));
        if !folder.is_empty() && folder != "None" {
            doc = doc.meta("folder", folder);
        }
        let said: Vec<&str> =
            [(0x8000_0000u32, "cooked without editor data"), (0x200, "holds a map"), (0x2, "client optional")]
                .iter()
                .filter(|(bit, _)| flags & bit != 0)
                .map(|(_, n)| *n)
                .collect();
        if !said.is_empty() {
            doc = doc.meta("flags", said.join(", "));
        }
        doc = doc
            .meta("names", names.to_string())
            .meta("imports", imports.to_string())
            .meta("exports", exports.to_string());
        facts.push(format!("{names} names, {imports} imports, {exports} exports"));
        // The name table: strings, each with two 16-bit hashes.
        let hashed = ue4 >= 504 || unversioned;
        let mut rows = Vec::new();
        let mut at = names_at as usize;
        for i in 0..names.min(crate::schema::ROW_CAP as u64) {
            let Some((name, next)) = fstring(h, at) else { break };
            at = next + if hashed { 4 } else { 0 };
            rows.push(vec![i.to_string(), name]);
        }
        if !rows.is_empty() {
            let doc = lead(doc, &facts.iter().skip(1).map(String::as_str).collect::<Vec<_>>());
            let total = names as usize;
            let cut = rows.len() < total;
            let body = Body::Table { columns: vec!["#".into(), "name".into()], rows, total, mono: false };
            let doc = doc.body(body);
            return Some(if cut {
                doc.note("the name table runs past what was read: its first names are shown")
            } else {
                doc
            });
        }
    } else if !unversioned {
        doc = doc.note("this version's summary is laid out in a way that is not read: only its versions are said");
    }
    Some(facts_only(lead(doc, &facts.iter().skip(1).map(String::as_str).collect::<Vec<_>>())))
}

/// An Unreal Engine 1–3 package: the classic summary.
fn ue3(src: &Src, doc: Doc) -> Option<Doc> {
    let h = &src.head[..];
    let (version, licensee) = (le(h, 4, 2)?, le(h, 6, 2)?);
    let engine = match version {
        0..=99 => "Unreal Engine 1",
        100..=199 => "Unreal Engine 2",
        _ => "Unreal Engine 3",
    };
    let mut doc = doc
        .meta("engine", engine)
        .meta("object version", version.to_string())
        .meta("licensee version", licensee.to_string());
    // Version 3 put the header's size and a folder before the flags.
    let mut at = 8;
    if version >= 249 {
        at = fstring(h, 12)?.1;
    }
    let field = |i: usize| u32at(h, at + 4 + i * 4).map(u64::from);
    let (names, names_at, exports, exports_at, imports, imports_at) =
        (field(0)?, field(1)?, field(2)?, field(3)?, field(4)?, field(5)?);
    let inside = |n: u64, off: u64| n <= 1 << 22 && off <= src.size;
    if inside(names, names_at) && inside(exports, exports_at) && inside(imports, imports_at) {
        doc = doc
            .meta("names", names.to_string())
            .meta("imports", imports.to_string())
            .meta("exports", exports.to_string());
        return Some(facts_only(lead(doc, &[engine, &format!("{names} names, {imports} imports, {exports} exports")])));
    }
    Some(facts_only(lead(doc.note("its tables are compressed or laid out in a way that is not read"), &[engine])))
}

/// A Unity asset bundle: its signature's versions and how it is packed.
pub fn unity_bundle(src: &Src) -> Option<Doc> {
    let h = &src.head[..];
    let end = h.iter().take(16).position(|c| *c == 0)?;
    let kind = std::str::from_utf8(&h[..end]).ok().filter(|k| matches!(*k, "UnityFS" | "UnityWeb" | "UnityRaw"))?;
    let mut at = end + 1;
    let version = be(h, at, 4)?;
    at += 4;
    let mut string = || {
        let s = get(h, at, 64.min(h.len() - at))?;
        let end = s.iter().position(|c| *c == 0)?;
        at += end + 1;
        Some(ascii(&s[..end]))
    };
    let (player, engine) = (string()?, string()?);
    let mut doc = src
        .doc("unity-bundle")
        .meta("signature", kind)
        .meta("bundle format", version.to_string())
        .meta("engine version", &engine)
        .meta("player version", &player);
    let packed;
    if kind == "UnityFS" {
        let (size, info, info_raw, flags) = (be(h, at, 8)?, be(h, at + 8, 4)?, be(h, at + 12, 4)?, be(h, at + 16, 4)?);
        let method = match flags & 0x3f {
            0 => "none",
            1 => "LZMA",
            2 => "LZ4",
            3 => "LZ4HC",
            4 => "LZHAM",
            _ => "unknown",
        };
        packed = if method == "none" { "not compressed".to_string() } else { format!("{method} compressed") };
        doc = doc
            .meta(
                "size in header",
                format!("{} ({})", util::size(size), if size == src.size { "the file's" } else { "not the file's" }),
            )
            .meta("directory", format!("{} ({} unpacked), {method}", util::size(info), util::size(info_raw)))
            .meta("directory lies", if flags & 0x80 != 0 { "at the end of the file" } else { "after the header" });
    } else {
        packed = if kind == "UnityWeb" { "LZMA compressed".into() } else { "not compressed".into() };
    }
    Some(facts_only(lead(doc, &[&format!("Unity {engine}"), &packed])))
}

/// A Unity serialized file (`.assets`, `globalgamemanagers`): its
/// header, checked against the file's own size.
pub fn unity_assets(src: &Src) -> Option<Doc> {
    let h = &src.head[..];
    let version = be(h, 8, 4)?;
    if !(5..=40).contains(&version) {
        return None;
    }
    // Version 22 widened the sizes and moved them behind the old header.
    let (meta, size, data, at) = if version >= 22 {
        (be(h, 20, 4)?, be(h, 24, 8)?, be(h, 32, 8)?, 48)
    } else {
        (be(h, 0, 4)?, be(h, 4, 4)?, be(h, 12, 4)?, 20)
    };
    if size != src.size || data > size || meta > size {
        return None;
    }
    let little = h.get(16).is_some_and(|e| *e == 0);
    let mut doc = src
        .doc("unity-assets")
        .meta("serialized format", version.to_string())
        .meta("byte order", if version < 9 || !little { "big-endian" } else { "little-endian" })
        .meta("metadata", util::size(meta))
        .meta("objects' data", format!("{} from offset {data}", util::size(size - data)));
    let mut facts = Vec::new();
    // The engine's version opens the metadata since format 7.
    let engine = get(h, at, 32.min(h.len().saturating_sub(at))).and_then(|s| {
        let end = s.iter().position(|c| *c == 0)?;
        (end >= 3 && s[0].is_ascii_digit() && s[..end].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'.'))
            .then(|| ascii(&s[..end]))
    });
    if let Some(v) = engine.filter(|_| version >= 9) {
        facts.push(format!("Unity {v}"));
        doc = doc.meta("engine version", v);
    }
    Some(facts_only(lead(doc, &facts.iter().map(String::as_str).collect::<Vec<_>>())))
}

/// A tar header's name when it opens a Unity asset's folder: 32 hex
/// digits, then a slash.
fn asset_dir(name: &str) -> Option<&str> {
    let name = name.trim_start_matches("./");
    let (guid, _) = name.split_at_checked(32)?;
    let folder = name.len() == 32 || name[32..].starts_with('/');
    (folder && guid.bytes().all(|c| c.is_ascii_hexdigit())).then_some(guid)
}

/// Whether a gzip's first bytes inflate to a tar of Unity asset folders.
pub fn unitypackage_head(head: &[u8]) -> bool {
    let mut first = [0u8; 512];
    let mut z = flate2::read::GzDecoder::new(head);
    z.read_exact(&mut first).is_ok() && &first[257..262] == b"ustar" && asset_dir(&cstr(&first[..100])).is_some()
}

/// A Unity package: a gzipped tar of one folder per asset, each naming
/// the asset's place in the project. Listed by those places.
pub fn unitypackage(src: &Src) -> Result<Doc, String> {
    let file = std::fs::File::open(src.path).map_err(|e| format!("cannot read {}: {e}", src.path.display()))?;
    let mut z = flate2::read::GzDecoder::new(std::io::BufReader::new(file)).take(util::EXPAND_CAP);
    // guid → (path, asset size), in the order the folders appear.
    let mut assets: Vec<(String, String, Option<u64>)> = Vec::new();
    let (mut header, mut cut) = ([0u8; 512], false);
    loop {
        if z.read_exact(&mut header).is_err() {
            cut = !assets.is_empty() || z.limit() == 0;
            break;
        }
        if header.iter().all(|c| *c == 0) {
            break;
        }
        let name = cstr(&header[..100]);
        let size = u64::from_str_radix(cstr(&header[124..136]).trim(), 8).unwrap_or(0);
        let padded = size.div_ceil(512) * 512;
        let guid = asset_dir(&name).map(str::to_string);
        let leaf = name.rsplit('/').next().unwrap_or("");
        let slot = guid.and_then(|g| {
            let at = assets.iter().rposition(|a| a.0 == g).or_else(|| {
                (assets.len() < ENTRY_CAP).then(|| {
                    assets.push((g, String::new(), None));
                    assets.len() - 1
                })
            })?;
            Some(at)
        });
        let mut left = padded;
        if let (Some(at), "pathname") = (slot, leaf) {
            let mut text = vec![0u8; size.min(4096) as usize];
            if z.read_exact(&mut text).is_err() {
                cut = true;
                break;
            }
            left -= text.len() as u64;
            assets[at].1 = String::from_utf8_lossy(&text).lines().next().unwrap_or("").trim().to_string();
        } else if let (Some(at), "asset") = (slot, leaf) {
            assets[at].2 = Some(size);
        }
        if std::io::copy(&mut (&mut z).take(left), &mut std::io::sink()).map_or(true, |n| n < left) {
            cut = true;
            break;
        }
    }
    if assets.is_empty() {
        return Err("no asset folder is in the archive: not a Unity package, or cut before its first one".into());
    }
    assets.sort_by(|a, b| a.1.cmp(&b.1));
    let mut m = Members::default();
    let mut folders = 0;
    for (guid, path, size) in &assets {
        folders += usize::from(size.is_none());
        let name = if path.is_empty() { format!("{guid} (no path said)") } else { path.clone() };
        m.push(name, size.unwrap_or(0), size.unwrap_or(0), if size.is_some() { "" } else { "folder" });
    }
    let files = m.count - folders;
    let mut doc = src.doc("unitypackage").meta("folders", folders.to_string());
    if cut {
        doc = doc.note("the archive is cut, or longer than is unpacked: what was read is listed");
    }
    let doc = lead(doc, &[&util::counted(files, "asset", "assets"), &util::size(m.size)]);
    Ok(m.listed(doc, ("entry", "entries")))
}

/// A Godot pack: its versions and its files.
pub fn pck(src: &Src) -> Option<Doc> {
    let h = &src.head[..];
    if get(h, 0, 4)? != b"GDPC" {
        return None;
    }
    let format = le(h, 4, 4)?;
    let engine = format!("{}.{}.{}", le(h, 8, 4)?, le(h, 12, 4)?, le(h, 16, 4)?);
    let mut doc =
        src.doc("godot-pck").meta("pack format", format.to_string()).meta("engine version", format!("Godot {engine}"));
    let (flags, base, dir) = match format {
        0 | 1 => (0, 0, 20 + 64),
        2 => (le(h, 20, 4)?, le(h, 24, 8)?, 32 + 64),
        _ => (le(h, 20, 4)?, le(h, 24, 8)?, le(h, 32, 8)?),
    };
    let facts = [format!("Godot {engine}")];
    if flags & 1 != 0 {
        let doc = doc.meta("directory", "encrypted").note("the file list is encrypted: only the header is read");
        return Some(facts_only(lead(doc, &[&facts[0], "encrypted directory"])));
    }
    if format >= 2 {
        doc = doc.meta("files' data from", format!("offset {base}"));
    }
    let listed = (|| {
        let n = usize::try_from(le(&src.at(dir, 4)?, 0, 4)?).ok()?;
        let mut m = Members::default();
        let mut at = dir + 4;
        let entry_tail = if format >= 2 { 36 } else { 32 };
        for _ in 0..n.min(ENTRY_CAP) {
            let len = le(&src.at(at, 4)?, 0, 4)?;
            let e = src.at(at + 4, usize::try_from(len).ok().filter(|l| *l <= 4096)? + entry_tail)?;
            let (path, rest) = e.split_at(len as usize);
            let path = std::str::from_utf8(&path[..path.iter().position(|c| *c == 0).unwrap_or(path.len())]).ok()?;
            let size = le(rest, 8, 8)?;
            let locked = format >= 2 && le(rest, 32, 4)? & 1 != 0;
            m.push(path, size, size, if locked { "encrypted" } else { "stored" });
            at += 4 + e.len() as u64;
        }
        (m.count == n.min(ENTRY_CAP)).then_some((m, n))
    })();
    Some(match listed {
        Some((m, n)) => {
            let doc = if n > ENTRY_CAP {
                doc.note(format!("the pack says {n} files: the first {ENTRY_CAP} are read"))
            } else {
                doc
            };
            let doc = lead(doc, &[&facts[0], &util::counted(m.count, "file", "files"), &util::size(m.size)]);
            m.listed(doc, ("file", "files"))
        }
        None => facts_only(lead(
            doc.note("the file list does not read: the pack is cut, or of a layout not known"),
            &[&facts[0]],
        )),
    })
}

/// An RPG Maker archive: its files, their names and sizes unmasked
/// with the archive's own running key.
pub fn rgssad(src: &Src) -> Option<Doc> {
    let h = get(&src.head, 0, 8).filter(|h| h.starts_with(b"RGSSAD\0"))?;
    let version = h[7];
    let mut m = Members::default();
    let mut cut = false;
    let word = |at: u64| src.at(at, 4).and_then(|w| u32at(&w, 0));
    if version == 1 {
        // XP and VX: name length, name, size, then the data; the key
        // steps with every word and every name byte.
        let (mut key, mut at) = (0xdead_cafeu32, 8u64);
        let step = |key: &mut u32| {
            let was = *key;
            *key = key.wrapping_mul(7).wrapping_add(3);
            was
        };
        while at < src.size && m.count < ENTRY_CAP {
            let Some(len) = word(at).map(|w| w ^ step(&mut key)).filter(|l| *l <= 1024) else {
                cut = true;
                break;
            };
            let Some(raw) = src.at(at + 4, len as usize) else {
                cut = true;
                break;
            };
            let name: Vec<u8> = raw.iter().map(|c| c ^ step(&mut key) as u8).collect();
            let Some(size) = word(at + 4 + u64::from(len)).map(|w| w ^ step(&mut key)) else {
                cut = true;
                break;
            };
            m.push(String::from_utf8_lossy(&name).replace('\\', "/"), size.into(), size.into(), "encrypted");
            at += 8 + u64::from(len) + u64::from(size);
        }
        cut |= at > src.size;
    } else if version == 3 {
        // VX Ace: one key for the whole table; an offset of zero ends it.
        let key = word(8)?.wrapping_mul(9).wrapping_add(3);
        let mut at = 12u64;
        while m.count < ENTRY_CAP {
            let Some(e) = src.at(at, 16) else {
                cut = true;
                break;
            };
            let field = |i: usize| u32at(&e, i * 4).map(|w| w ^ key);
            let (offset, size, len) = (field(0)?, field(1)?, field(3)?);
            if offset == 0 {
                break;
            }
            let Some(raw) = src.at(at + 16, len as usize).filter(|_| len <= 1024) else {
                cut = true;
                break;
            };
            let name: Vec<u8> = raw.iter().zip(key.to_le_bytes().iter().cycle()).map(|(c, k)| c ^ k).collect();
            m.push(String::from_utf8_lossy(&name).replace('\\', "/"), size.into(), size.into(), "encrypted");
            at += 16 + u64::from(len);
        }
    } else {
        return None;
    }
    let made = if version == 1 { "RPG Maker XP or VX" } else { "RPG Maker VX Ace" };
    let mut doc = src.doc("rgssad").meta("archive version", version.to_string()).meta("written by", made);
    if cut {
        doc = doc.note("the table of files stops short: the archive is cut or damaged");
    }
    let doc = lead(doc, &[made, &util::counted(m.count, "file", "files"), &util::size(m.size)]);
    Some(m.listed(doc, ("file", "files")))
}

/// A pickled value, as far as an archive's index needs it.
#[derive(Clone, Debug, PartialEq)]
enum Pickled {
    None,
    Int(i128),
    Text(String),
    List(Vec<Pickled>),
    Dict(Vec<(Pickled, Pickled)>),
    /// One of the two constructors Python 3 names to write `bytes` in an
    /// old protocol: known by name, never looked up or called.
    Bytes(bool),
    Mark,
}

/// The value a pickle builds, walking its opcodes as data: strings,
/// numbers, lists, tuples and dicts only. Anything that would import or
/// call (`GLOBAL`, `REDUCE`, …) stops the walk — nothing is ever run,
/// and nothing is looked up.
fn unpickle(b: &[u8]) -> Option<Pickled> {
    use Pickled::*;
    const NODE_CAP: usize = 4_000_000;
    let (mut stack, mut memo, mut at, mut nodes) =
        (Vec::<Pickled>::new(), std::collections::HashMap::<u64, Pickled>::new(), 0usize, 0usize);
    let weight = |v: &Pickled| match v {
        List(l) => l.len() + 1,
        Dict(d) => d.len() * 2 + 1,
        _ => 1,
    };
    // Everything above the last mark, the mark dropped.
    fn since_mark(stack: &mut Vec<Pickled>) -> Option<Vec<Pickled>> {
        let at = stack.iter().rposition(|v| *v == Pickled::Mark)?;
        let items = stack.split_off(at + 1);
        stack.pop();
        Some(items)
    }
    macro_rules! take {
        ($n:expr) => {{
            let n: usize = $n;
            let s = get(b, at, n)?;
            at += n;
            s
        }};
    }
    loop {
        let op = *b.get(at)?;
        at += 1;
        nodes += 1;
        if nodes > NODE_CAP || stack.len() > NODE_CAP {
            return Option::None;
        }
        match op {
            0x80 => _ = take!(1),
            0x95 => _ = take!(8),
            b'.' => return stack.pop(),
            b'N' => stack.push(None),
            0x88 => stack.push(Int(1)),
            0x89 => stack.push(Int(0)),
            b'K' => stack.push(Int(i128::from(take!(1)[0]))),
            b'M' => stack.push(Int(le(take!(2), 0, 2)?.into())),
            b'J' => stack.push(Int(i128::from(le(take!(4), 0, 4)? as u32 as i32))),
            0x8a | 0x8b => {
                let n = if op == 0x8a { usize::from(take!(1)[0]) } else { le(take!(4), 0, 4)? as usize };
                let raw = take!(n);
                if n > 16 {
                    return Option::None;
                }
                // Little-endian two's complement of any length.
                let mut v = raw.iter().rev().fold(0i128, |v, c| v << 8 | i128::from(*c));
                if n > 0 && n < 16 && raw[n - 1] & 0x80 != 0 {
                    v -= 1i128 << (8 * n);
                }
                stack.push(Int(v));
            }
            b'I' | b'L' => {
                let end = b[at..].iter().position(|c| *c == b'\n')?;
                let text = std::str::from_utf8(take!(end + 1)).ok()?.trim().trim_end_matches('L').to_string();
                stack.push(Int(text.parse().ok()?));
            }
            b'X' | b'T' | b'B' | 0x8c | b'U' | b'C' | 0x8d | 0x8e => {
                let n = match op {
                    0x8c | b'U' | b'C' => usize::from(take!(1)[0]),
                    0x8d | 0x8e => usize::try_from(le(take!(8), 0, 8)?).ok()?,
                    _ => le(take!(4), 0, 4)? as usize,
                };
                let raw = take!(n);
                nodes += n / 16;
                stack.push(Text(String::from_utf8_lossy(raw).into_owned()));
            }
            b'}' => stack.push(Dict(Vec::new())),
            b']' | b')' => stack.push(List(Vec::new())),
            b'(' => stack.push(Mark),
            0x85..=0x87 => {
                let n = usize::from(op - 0x84);
                let items = stack.split_off(stack.len().checked_sub(n)?);
                stack.push(List(items));
            }
            b't' | b'l' => {
                let items = since_mark(&mut stack)?;
                stack.push(List(items));
            }
            b'd' => {
                let items = since_mark(&mut stack)?;
                let mut pairs = Vec::new();
                let mut it = items.into_iter();
                while let (Some(k), Some(v)) = (it.next(), it.next()) {
                    pairs.push((k, v));
                }
                stack.push(Dict(pairs));
            }
            b'a' => {
                let v = stack.pop()?;
                match stack.last_mut()? {
                    List(l) => l.push(v),
                    _ => return Option::None,
                }
            }
            b'e' => {
                let items = since_mark(&mut stack)?;
                match stack.last_mut()? {
                    List(l) => l.extend(items),
                    _ => return Option::None,
                }
            }
            b's' => {
                let (v, k) = (stack.pop()?, stack.pop()?);
                match stack.last_mut()? {
                    Dict(d) => d.push((k, v)),
                    _ => return Option::None,
                }
            }
            b'u' => {
                let items = since_mark(&mut stack)?;
                let Dict(d) = stack.last_mut()? else { return Option::None };
                let mut it = items.into_iter();
                while let (Some(k), Some(v)) = (it.next(), it.next()) {
                    d.push((k, v));
                }
            }
            b'q' | b'r' | 0x94 => {
                let key = match op {
                    b'q' => u64::from(take!(1)[0]),
                    b'r' => le(take!(4), 0, 4)?,
                    _ => memo.len() as u64,
                };
                // What is remembered is a copy: its weight counts.
                let v = stack.last()?.clone();
                nodes += weight(&v);
                memo.insert(key, v);
            }
            b'h' | b'j' => {
                let key = if op == b'h' { u64::from(take!(1)[0]) } else { le(take!(4), 0, 4)? };
                let v = memo.get(&key)?.clone();
                nodes += weight(&v);
                stack.push(v);
            }
            // Python 3 writes `bytes` in protocol 2 as `bytes()` or as
            // `_codecs.encode(text, "latin1")`: those two names alone are
            // read, as the bytes they stand for; any other name ends the walk.
            b'c' => {
                let end = b[at..].iter().position(|c| *c == b'\n')?;
                let module = take!(end + 1);
                let end = b[at..].iter().position(|c| *c == b'\n')?;
                let name = take!(end + 1);
                stack.push(match (module, name) {
                    (b"__builtin__\n" | b"builtins\n", b"bytes\n") => Bytes(false),
                    (b"_codecs\n", b"encode\n") => Bytes(true),
                    _ => return Option::None,
                });
            }
            b'R' => {
                let (args, f) = (stack.pop()?, stack.pop()?);
                stack.push(match (f, args) {
                    (Bytes(false), List(a)) if a.is_empty() => Text(String::new()),
                    (Bytes(true), List(a)) => match a.as_slice() {
                        [Text(t), Text(_)] => Text(t.clone()),
                        _ => return Option::None,
                    },
                    _ => return Option::None,
                });
            }
            b'0' => _ = stack.pop()?,
            b'2' => {
                let v = stack.last()?.clone();
                stack.push(v);
            }
            _ => return Option::None,
        }
    }
}

/// A Ren'Py archive: its header, and its index — a zlib-packed pickle,
/// walked as data — as the list of its files.
pub fn rpa(src: &Src) -> Option<Doc> {
    let h = &src.head[..];
    let line = std::str::from_utf8(get(h, 0, h.iter().take(64).position(|c| *c == b'\n')?)?).ok()?;
    let mut parts = line.split(' ');
    let version = match parts.next()? {
        "RPA-3.0" => 3,
        "RPA-2.0" => 2,
        _ => return None,
    };
    let offset = u64::from_str_radix(parts.next()?, 16).ok()?;
    let key = if version == 3 { u64::from_str_radix(parts.next()?, 16).ok()? } else { 0 };
    let mut doc =
        src.doc("rpa").meta("archive version", format!("{version}.0")).meta("index", format!("at offset {offset}"));
    if version == 3 {
        doc = doc.meta("key", format!("{key:08x}"));
    }
    let index = (|| {
        let n = usize::try_from(src.size.checked_sub(offset)?).ok().filter(|n| *n as u64 <= crate::game::WHOLE)?;
        let packed = src.at(offset, n)?;
        let raw = util::expand(flate2::read::ZlibDecoder::new(&packed[..]), "the archive's index").ok()?;
        let Pickled::Dict(files) = unpickle(&raw)? else { return None };
        let mut m = Members::default();
        for (name, parts) in files {
            let (Pickled::Text(name), Pickled::List(parts)) = (name, parts) else { return None };
            // A file is one or more spans: (offset, length[, prefix]).
            let mut size = 0u64;
            for p in parts {
                let Pickled::List(span) = p else { return None };
                let Some(Pickled::Int(len)) = span.get(1) else { return None };
                size = size.saturating_add(*len as u64 ^ key);
                if let Some(Pickled::Text(prefix)) = span.get(2) {
                    size += prefix.len() as u64;
                }
            }
            m.push(name, size, size, "stored");
        }
        Some(m)
    })();
    Some(match index {
        Some(m) => {
            let doc = lead(
                doc,
                &[&format!("version {version}.0"), &util::counted(m.count, "file", "files"), &util::size(m.size)],
            );
            m.listed(doc, ("file", "files"))
        }
        None => {
            let doc =
                doc.note("the index does not unpack, or holds more than names and spans: only the header is read");
            facts_only(lead(doc, &[&format!("version {version}.0")]))
        }
    })
}

/// A GameMaker data file: its chunks, and the game's name and version
/// from the first one.
pub fn gamemaker(src: &Src) -> Option<Doc> {
    let h = &src.head[..];
    if get(h, 0, 4)? != b"FORM" {
        return None;
    }
    let said = le(h, 4, 4)? + 8;
    let (mut sections, mut at) = (Vec::new(), 8u64);
    let mut gen8 = None;
    while let Some(c) = src.at(at, 8) {
        let (name, len) = (ascii(&c[..4]), le(&c, 4, 4)?);
        if name == "GEN8" {
            gen8 = src.at(at + 8, len.min(256) as usize);
        }
        let what = match name.as_str() {
            "GEN8" => "general information",
            "STRG" => "strings",
            "SPRT" => "sprites",
            "SOND" => "sounds",
            "AUDO" => "audio data",
            "TXTR" => "texture pages",
            "ROOM" => "rooms",
            "OBJT" => "objects",
            "CODE" => "bytecode",
            "SCPT" => "scripts",
            "FONT" => "fonts",
            "BGND" => "backgrounds and tilesets",
            "PATH" => "paths",
            "SHDR" => "shaders",
            "TPAG" => "texture page items",
            "VARI" => "variables",
            "FUNC" => "functions",
            "OPTN" => "options",
            "LANG" => "languages",
            "EXTN" => "extensions",
            "AGRP" => "audio groups",
            "TMLN" => "timelines",
            _ => "",
        };
        if sections.len() < 512 {
            sections.push(Section { name, offset: at, size: len, note: what.to_string() });
        }
        match (at + 8).checked_add(len) {
            Some(next) if next <= src.size && next > at => at = next,
            _ => break,
        }
    }
    let mut doc = src.doc("gamemaker");
    let mut facts = Vec::new();
    // A string is pointed at by its characters' place in the file.
    let string = |at: u64| {
        let s = src.at(at, 256.min(src.size.checked_sub(at)? as usize))?;
        let end = s.iter().position(|c| *c == 0)?;
        (end > 0).then(|| String::from_utf8_lossy(&s[..end]).into_owned())
    };
    if let Some(g) = gen8 {
        if let Some(name) = le(&g, 40, 4).and_then(string) {
            doc = doc.meta("game", &name);
            facts.push(name);
        }
        if let Some(file) = le(&g, 4, 4).and_then(string) {
            doc = doc.meta("file name", file);
        }
        if let (Some(a), Some(b), Some(c), Some(d)) = (le(&g, 44, 4), le(&g, 48, 4), le(&g, 52, 4), le(&g, 56, 4)) {
            doc = doc.meta("runner version", format!("{a}.{b}.{c}.{d}"));
        }
        doc = doc.meta("bytecode version", g.get(1)?.to_string());
        if let (Some(w), Some(h)) = (le(&g, 60, 4), le(&g, 64, 4)) {
            doc = doc.meta("window", format!("{w} × {h}"));
        }
    }
    if said != src.size {
        doc = doc.note("the form's size is not the file's: it is cut, or more follows it");
    }
    facts.push(util::counted(sections.len(), "chunk", "chunks"));
    let doc =
        lead(doc.meta("chunks", sections.len().to_string()), &facts.iter().map(String::as_str).collect::<Vec<_>>());
    Some(doc.body(Body::Sections { sections }))
}

/// A Chromium resource pack (what `.pak` is on most desktops): its
/// resources by id.
pub fn chromium_pak(src: &Src) -> Option<Doc> {
    let h = &src.head[..];
    let version = le(h, 0, 4)?;
    let (encoding, count, aliases, table) = match version {
        4 => (*h.get(8)?, le(h, 4, 4)?, 0, 9u64),
        5 => (*h.get(4)?, le(h, 8, 2)?, le(h, 10, 2)?, 12),
        _ => return None,
    };
    // One more entry than resources: the last one's offset ends the data.
    let n = usize::try_from(count).ok().filter(|n| *n < ENTRY_CAP)? + 1;
    let entries = src.at(table, n * 6)?;
    let offsets: Vec<(u64, u64)> =
        entries.as_chunks::<6>().0.iter().map(|e| (le(e, 0, 2).unwrap_or(0), le(e, 2, 4).unwrap_or(0))).collect();
    let ordered = offsets.windows(2).all(|w| w[0].1 <= w[1].1);
    if encoding > 2 || !ordered || offsets.last()?.1 > src.size || offsets[0].1 < table + n as u64 * 6 + aliases * 4 {
        return None;
    }
    let rows: Vec<Vec<String>> =
        offsets.windows(2).map(|w| vec![w[0].0.to_string(), (w[1].1 - w[0].1).to_string()]).collect();
    let doc = src
        .doc("pak")
        .meta("type", "Chromium resource pack (an application's strings and pictures, not a game's)")
        .meta("pack version", version.to_string())
        .meta("text encoding", ["binary", "UTF-8", "UTF-16"][usize::from(encoding)])
        .meta("resources", count.to_string())
        .meta("aliases", aliases.to_string());
    let doc = lead(doc, &["Chromium resource pack", &util::counted(count as usize, "resource", "resources")]);
    Some(doc.body(table_of(rows)))
}

fn table_of(rows: Vec<Vec<String>>) -> Body {
    table(&["resource id", "bytes"], rows)
}

/// A game shipped as a ZIP (`.pk4`, `.love`): listed, with the file
/// that configures it.
pub fn zip_kind(id: &str, src: &Src) -> Result<Doc, String> {
    let bytes =
        if src.whole() { std::borrow::Cow::Borrowed(&src.head[..]) } else { crate::read_file(src.path)?.into() };
    let listing = crate::zip::zip_entries(&bytes)?;
    let doc = src.doc(id).meta("members", listing.members.to_string()).meta("unpacked", util::size(listing.size));
    let doc = lead(doc, &[&util::counted(listing.members, "member", "members"), &util::size(listing.size)]);
    let peek = (id == "love")
        .then(|| crate::zip::zip_read(&bytes, "conf.lua").ok())
        .flatten()
        .filter(|t| t.len() <= 1 << 16)
        .map(|t| Peek { name: "conf.lua".into(), text: String::from_utf8_lossy(&t).into_owned() });
    let doc = if listing.members > listing.entries.len() {
        doc.note(format!("{} of {} members are listed", listing.entries.len(), listing.members))
    } else {
        doc
    };
    Ok(doc.body(Body::Archive { entries: listing.entries, peek }))
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::*;
    use crate::game::probe::said;
    use std::io::Write as _;

    fn says(name: &str, bytes: &[u8], lines: &[&str]) {
        let out = said(name, bytes);
        for l in lines {
            assert!(out.contains(l), "{name}: no {l:?} in\n{out}");
        }
        crate::game::probe::cuts(name, bytes);
    }

    fn fstr(s: &str) -> Vec<u8> {
        [&(s.len() as u32 + 1).to_le_bytes()[..], s.as_bytes(), &[0]].concat()
    }

    #[test]
    fn a_godot_pack_lists_its_files() {
        let entry = |path: &str, size: u64, flags: Option<u32>| {
            let padded = path.len().div_ceil(4) * 4;
            let mut e = (padded as u32).to_le_bytes().to_vec();
            e.extend(field(path, padded));
            e.extend(0u64.to_le_bytes());
            e.extend(size.to_le_bytes());
            e.extend([0u8; 16]);
            e.extend(flags.into_iter().flat_map(u32::to_le_bytes));
            e
        };
        // Godot 4: flags and the files' base after the versions.
        let mut b = b"GDPC".to_vec();
        b.extend(u32s(&[2, 4, 2, 1, 0]));
        b.extend(0x200u64.to_le_bytes());
        b.extend([0u8; 64]);
        b.extend(u32s(&[2]));
        b.extend(entry("res://project.binary", 700, Some(0)));
        b.extend(entry("res://icon.svg", 55, Some(1)));
        says(
            "game.pck",
            &b,
            &[
                "[godot-pck -> godot-pck] Godot PCK · Godot 4.2.1 · 2 files · 755 B",
                "pack format: 2",
                "    res://project.binary 700 700 stored",
                "    res://icon.svg 55 55 encrypted",
            ],
        );
        // Godot 3: the reserved words follow the versions at once.
        let mut b = b"GDPC".to_vec();
        b.extend(u32s(&[1, 3, 5, 0]));
        b.extend([0u8; 64]);
        b.extend(u32s(&[1]));
        b.extend(entry("res://main.tscn", 9, None));
        says("old.pck", &b, &["Godot PCK · Godot 3.5.0 · 1 file · 9 B", "    res://main.tscn 9 9 stored"]);
        // An encrypted directory is said, not walked.
        let mut b = b"GDPC".to_vec();
        b.extend(u32s(&[2, 4, 0, 0, 1]));
        b.extend([0u8; 200]);
        says("locked.pck", &b, &["Godot 4.0.0 · encrypted directory"]);
    }

    #[test]
    fn rpg_maker_archives_unmask_their_names() {
        // Version 1: the key steps through lengths, names and sizes.
        let mut key = 0xdead_cafeu32;
        let mut step = || {
            let was = key;
            key = key.wrapping_mul(7).wrapping_add(3);
            was
        };
        let mut b = b"RGSSAD\0\x01".to_vec();
        for (name, data) in [("Data\\Map001.rxdata", &b"12345"[..]), ("Graphics\\Titles\\t.png", b"xyz")] {
            b.extend((name.len() as u32 ^ step()).to_le_bytes());
            b.extend(name.bytes().map(|c| c ^ step() as u8));
            b.extend((data.len() as u32 ^ step()).to_le_bytes());
            b.extend(data);
        }
        says(
            "Game.rgssad",
            &b,
            &[
                "[rgssad -> rgssad] RPG Maker archive · RPG Maker XP or VX · 2 files · 8 B",
                "    Data/Map001.rxdata 5 5 encrypted",
                "    Graphics/Titles/t.png 3 3 encrypted",
            ],
        );
        // Version 3: one key, made from the seed in the header.
        let seed = 0x1234_5678u32;
        let key = seed.wrapping_mul(9).wrapping_add(3);
        let mut b = b"RGSSAD\0\x03".to_vec();
        b.extend(seed.to_le_bytes());
        for (name, at, size) in [("Data/Actors.rvdata2", 100u32, 40u32), ("Audio/BGM/a.ogg", 140, 9)] {
            b.extend(u32s(&[at ^ key, size ^ key, 77 ^ key, name.len() as u32 ^ key]));
            b.extend(name.bytes().zip(key.to_le_bytes().iter().cycle()).map(|(c, k)| c ^ k));
        }
        b.extend(u32s(&[key, 0, 0, 0]));
        says(
            "Game.rgss3a",
            &b,
            &[
                "RPG Maker archive · RPG Maker VX Ace · 2 files · 49 B",
                "    Data/Actors.rvdata2 40 40 encrypted",
                "    Audio/BGM/a.ogg 9 9 encrypted",
            ],
        );
    }

    /// A protocol 2 pickle of `{name: [(offset, length, "")]}`, written
    /// by hand as the archiver's pickler writes it.
    fn index(files: &[(&str, u64, u64)], key: u64) -> Vec<u8> {
        let mut p = vec![0x80, 2, b'}', b'q', 0, b'('];
        for (i, (name, at, len)) in files.iter().enumerate() {
            p.push(b'X');
            p.extend((name.len() as u32).to_le_bytes());
            p.extend(name.bytes());
            p.extend([b'q', i as u8 + 1, b']', b'q', 50]);
            for v in [at ^ key, len ^ key] {
                p.extend([0x8a, 8]);
                p.extend(v.to_le_bytes());
            }
            p.extend([b'U', 0, 0x87, b'a']);
        }
        p.extend(*b"u.");
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&p).unwrap();
        z.finish().unwrap()
    }

    #[test]
    fn a_renpy_archive_lists_its_index_without_running_it() {
        let key = 0x42424242u64;
        let data = vec![7u8; 50];
        let ix = index(&[("script.rpyc", 51, 30), ("images/bg room.png", 81, 20)], key);
        let mut b = format!("RPA-3.0 {:016x} {key:08x}\n", 34 + data.len()).into_bytes();
        assert_eq!(b.len(), 34);
        b.extend(&data);
        b.extend(&ix);
        says(
            "archive.rpa",
            &b,
            &[
                "[rpa -> rpa] Ren'Py archive · version 3.0 · 2 files · 50 B",
                "key: 42424242",
                "    script.rpyc 30 30 stored",
                "    images/bg room.png 20 20 stored",
            ],
        );
        // A pickle that would import and call is never walked past that.
        let mut evil = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        evil.write_all(b"\x80\x02cos\nsystem\nq\x00X\x02\x00\x00\x00idq\x01\x85q\x02Rq\x03.").unwrap();
        let mut b = format!("RPA-3.0 {:016x} {key:08x}\n", 34).into_bytes();
        b.extend(evil.finish().unwrap());
        says("evil.rpa", &b, &["Ren'Py archive · version 3.0", "only the header is read", "  none"]);
        assert_eq!(
            unpickle(b"\x80\x02]q\x00(K\x01K\x02e."),
            Some(Pickled::List(vec![Pickled::Int(1), Pickled::Int(2)]))
        );
        assert_eq!(unpickle(b"\x8a\x01\xff."), Some(Pickled::Int(-1)));
        // Python 3's two ways to write bytes in protocol 2 read as their bytes.
        assert_eq!(unpickle(b"\x80\x02c__builtin__\nbytes\n)R."), Some(Pickled::Text(String::new())));
        let encoded = b"\x80\x02c_codecs\nencode\nX\x03\x00\x00\x00preX\x06\x00\x00\x00latin1\x86R.";
        assert_eq!(unpickle(encoded), Some(Pickled::Text("pre".into())));
        assert_eq!(unpickle(b"\x80\x02c__builtin__\neval\nX\x01\x00\x00\x001\x85R."), None);
        // A memo fetched over and over cannot grow past the cap.
        let mut bomb = b"\x80\x02]q\x00".to_vec();
        (0..5_000_000).for_each(|_| bomb.extend(b"h\x00"));
        assert_eq!(unpickle(&bomb), None);
    }

    #[test]
    fn a_gamemaker_file_names_its_game_and_chunks() {
        let mut gen8 = vec![0u8; 132];
        gen8[1] = 17;
        let strg_at = 8 + 8 + gen8.len() + 8;
        // Strings: a length, the characters, a NUL; pointers aim at the characters.
        let (name_at, file_at) = (strg_at + 4, strg_at + 4 + 10 + 4);
        gen8[4..8].copy_from_slice(&(file_at as u32).to_le_bytes());
        gen8[40..44].copy_from_slice(&(name_at as u32).to_le_bytes());
        gen8[44..60].copy_from_slice(&u32s(&[2, 3, 7, 606]));
        gen8[60..68].copy_from_slice(&u32s(&[640, 480]));
        let mut strg = u32s(&[9]);
        strg.extend(b"Moon Cave\0");
        strg.extend(u32s(&[4]));
        strg.extend(b"moon\0");
        let mut body = [
            &b"GEN8"[..],
            &(gen8.len() as u32).to_le_bytes(),
            &gen8,
            b"STRG",
            &(strg.len() as u32).to_le_bytes(),
            &strg,
        ]
        .concat();
        body.extend(b"SPRT\0\0\0\0");
        let b = [&b"FORM"[..], &(body.len() as u32).to_le_bytes(), &body].concat();
        says(
            "data.win",
            &b,
            &[
                "[gamemaker -> gamemaker] GameMaker data · Moon Cave · 3 chunks",
                "file name: moon",
                "runner version: 2.3.7.606",
                "bytecode version: 17",
                "window: 640 × 480",
                "    GEN8 @8 +132 general information",
                "    SPRT @",
            ],
        );
        assert_eq!(view("game.unx", &b).0, "gamemaker");
    }

    #[test]
    fn unity_files_say_their_engine_version() {
        let mut b = b"UnityFS\0".to_vec();
        b.extend(7u32.to_be_bytes());
        b.extend(b"5.x.x\x002021.3.16f1\0");
        let size_at = b.len();
        b.extend(0u64.to_be_bytes());
        b.extend(120u32.to_be_bytes());
        b.extend(300u32.to_be_bytes());
        b.extend(0x43u32.to_be_bytes());
        b.extend([0u8; 60]);
        let n = b.len() as u64;
        b[size_at..size_at + 8].copy_from_slice(&n.to_be_bytes());
        says(
            "level.unity3d",
            &b,
            &[
                "[unity-bundle -> unity-bundle] Unity asset bundle · Unity 2021.3.16f1 · LZ4HC compressed",
                "bundle format: 7",
                "(the file's)",
                "directory: 120 B (300 B unpacked), LZ4HC",
                "directory lies: after the header",
            ],
        );
        assert_eq!(view("level.bin", &b).0, "unity-bundle");
        // A serialized file, format 21: sizes checked against the file.
        let mut a = vec![0u8; 200];
        a[..4].copy_from_slice(&64u32.to_be_bytes());
        a[4..8].copy_from_slice(&200u32.to_be_bytes());
        a[8..12].copy_from_slice(&21u32.to_be_bytes());
        a[12..16].copy_from_slice(&128u32.to_be_bytes());
        a[20..32].copy_from_slice(b"2019.4.40f1\0");
        says(
            "sharedassets0.assets",
            &a,
            &[
                "[unity-assets -> unity-assets] Unity serialized assets · Unity 2019.4.40f1",
                "serialized format: 21",
                "byte order: little-endian",
                "objects' data: 72 B from offset 128",
            ],
        );
        a[4..8].copy_from_slice(&999u32.to_be_bytes());
        assert!(said("sharedassets0.assets", &a).contains("its bytes carry no such header"));
    }

    #[test]
    fn a_unity_package_lists_its_assets_by_their_paths() {
        let entry = |name: &str, body: &[u8]| {
            let mut h = field(name, 512);
            h[124..135].copy_from_slice(format!("{:011o}", body.len()).as_bytes());
            h[257..262].copy_from_slice(b"ustar");
            h.extend(field(std::str::from_utf8(body).unwrap(), body.len().div_ceil(512) * 512));
            h
        };
        let (a, b) = ("0123456789abcdef0123456789abcdef", "ffffffffffffffffffffffffffffffff");
        let mut tar = Vec::new();
        tar.extend(entry(&format!("{a}/asset"), b"sixteen bytes!!!"));
        tar.extend(entry(&format!("{a}/asset.meta"), b"guid: x"));
        tar.extend(entry(&format!("{a}/pathname"), b"Assets/Scripts/Player.cs\n00"));
        tar.extend(entry(&format!("{b}/pathname"), b"Assets/Scripts"));
        tar.extend([0u8; 1024]);
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&tar).unwrap();
        let gz = z.finish().unwrap();
        says(
            "kit.unitypackage",
            &gz,
            &[
                "[unitypackage -> unitypackage] Unity package · 1 asset · 16 B",
                "folders: 1",
                "    Assets/Scripts 0 0 folder",
                "    Assets/Scripts/Player.cs 16 16 ",
            ],
        );
        assert_eq!(view("kit.gz", &gz).0, "unitypackage");
    }

    /// A Rust crate whose first member's name is 32 letters long.
    #[test]
    fn a_unity_folder_is_hex_however_long_the_name() {
        assert_eq!(asset_dir("dtoa-1.0.11/.cargo_vcs_info.json"), None);
        assert!(asset_dir("./0123456789abcdef0123456789abcdef").is_some());
        assert!(asset_dir("0123456789abcdef0123456789abcdef/asset").is_some());
        assert_eq!(asset_dir("0123456789abcdef0123456789abcdef0"), None);
    }

    #[test]
    fn an_unreal_package_says_its_versions_and_names() {
        // A UE4 summary: versions, no custom versions, the header's
        // size, a folder, flags, the name table, then the other tables.
        let names = ["/Game/Maps/Start", "World", "None"];
        let mut table = Vec::new();
        for n in names {
            table.extend(fstr(n));
            table.extend([0u8; 4]);
        }
        let mut h = u32s(&[0x9e2a_83c1, (-7i32) as u32, 864, 522, 0, 0]);
        let header_at = h.len();
        h.extend(u32s(&[0]));
        h.extend(fstr("None"));
        h.extend(u32s(&[0x8000_0200, 3]));
        let names_at = h.len();
        h.extend(u32s(&[0, 0, 0]));
        let tables_at = h.len();
        h.extend(u32s(&[2, 0, 5, 0]));
        let start = h.len() as u32;
        h[names_at..names_at + 4].copy_from_slice(&start.to_le_bytes());
        h.extend(&table);
        let end = h.len() as u32;
        h[header_at..header_at + 4].copy_from_slice(&end.to_le_bytes());
        h[tables_at + 4..tables_at + 8].copy_from_slice(&end.to_le_bytes());
        h[tables_at + 12..tables_at + 16].copy_from_slice(&end.to_le_bytes());
        says(
            "Start.umap",
            &h,
            &[
                "[unreal-package -> unreal-package] Unreal package · 3 names, 5 imports, 2 exports",
                "engine: Unreal Engine 4",
                "object version: 522",
                "flags: cooked without editor data, holds a map",
                "    0 | /Game/Maps/Start",
                "    1 | World",
            ],
        );
        // A cooked game's package says no version: nothing is guessed past that.
        let b = [u32s(&[0x9e2a_83c1, (-7i32) as u32, 0, 0, 0, 0]), vec![0xee; 80]].concat();
        says("a.uasset", &b, &["object version: unversioned"]);
        // Unreal Engine 3's own summary.
        let mut b = u32s(&[0x9e2a_83c1, 868 | 32 << 16, 400]);
        b.extend(fstr("None"));
        b.extend(u32s(&[1, 10, 100, 4, 200, 6, 150]));
        b.resize(400, 0);
        says(
            "a.upk",
            &b,
            &["Unreal package · Unreal Engine 3 · 10 names, 6 imports, 4 exports", "licensee version: 32"],
        );
    }

    #[test]
    fn gta_rage_and_zip_games_are_listed() {
        let mut b = b"VER2".to_vec();
        b.extend(u32s(&[2]));
        for (name, at, sectors) in [("player.dff", 1u32, 3u16), ("player.txd", 4, 1)] {
            b.extend(at.to_le_bytes());
            b.extend(sectors.to_le_bytes());
            b.extend([0, 0]);
            b.extend(field(name, 24));
        }
        says(
            "gta3.img",
            &b,
            &["[gta-img -> gta-img] GTA IMG archive · 2 files · 8.0 KB", "    player.dff 6144 6144 stored"],
        );
        let mut r = b"7FPR".to_vec();
        r.extend(u32s(&[12, 300]));
        r.extend(b"NEPO");
        r.extend([0u8; 64]);
        says(
            "x64a.rpf",
            &r,
            &["RAGE RPF archive · version 7 · 12 entries", "used by: Grand Theft Auto V", "encryption: none (open)"],
        );
        let z = crate::zip::tests::stored_members(&[
            ("conf.lua", b"function love.conf(t) t.title = 'Hop' end"),
            ("main.lua", b"-- hop"),
        ]);
        says(
            "hop.love",
            &z,
            &[
                "[love -> love] LÖVE game · 2 members",
                "    main.lua 6",
                "peek conf.lua: function love.conf(t) t.title = 'Hop' end",
            ],
        );
        says("base.pk4", &z, &["[pk4 -> pk4] Doom 3 PK4 archive · 2 members"]);
    }

    #[test]
    fn a_chromium_pack_is_said_to_be_no_games() {
        let mut b = u32s(&[5]);
        b.extend([1, 0, 0, 0]);
        b.extend([2, 0, 1, 0]);
        let data = 12 + 3 * 6 + 4;
        for (id, at) in [(100u16, data), (101, data + 5), (0, data + 12)] {
            b.extend(id.to_le_bytes());
            b.extend((at as u32).to_le_bytes());
        }
        b.extend([102, 0, 0, 0]);
        b.extend(b"helloworld!!");
        says(
            "resources.pak",
            &b,
            &[
                "[pak -> pak] PAK archive · Chromium resource pack · 2 resources",
                "text encoding: UTF-8",
                "aliases: 1",
                "    100 | 5",
                "    101 | 7",
            ],
        );
    }
}
