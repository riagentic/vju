//! id Software's, the Build engine's and Valve's files: WAD, PAK, GRP,
//! RFF, VPK, GCF, BSP maps, demos and models.

use super::{clock, cstr, f32at, facts_only, lead, u32at};
use crate::game::{Members, Src, ascii, get, le};
use crate::schema::{Body, Doc, Section};
use crate::util;

/// The most directory records one walk reads (16 MB of 16-byte ones).
const DIR_CAP: u64 = 1 << 20;

/// A Doom map's marker lump: `E1M1`, `MAP01`.
fn map_marker(name: &str) -> bool {
    let b = name.as_bytes();
    let d = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    (b.len() == 4 && b[0] == b'E' && d(1) && b[2] == b'M' && d(3))
        || (b.len() == 5 && name.starts_with("MAP") && d(3) && d(4))
}

/// A Doom WAD: its kind, its lumps listed, its maps named.
pub fn wad(src: &Src) -> Option<Doc> {
    let h = &src.head;
    let kind = match get(h, 0, 4)? {
        b"IWAD" => "IWAD (a game's own data)",
        b"PWAD" => "PWAD (a patch: levels or a mod)",
        _ => return None,
    };
    let (n, at) = (le(h, 4, 4)?, le(h, 8, 4)?);
    let fit = n.min(src.size.saturating_sub(at) / 16).min(DIR_CAP);
    let dir = src.at(at, fit as usize * 16)?;
    let mut m = Members::default();
    let names: Vec<String> = dir.as_chunks::<16>().0.iter().map(|e| ascii(&e[8..16])).collect();
    let (mut maps, mut kinds) = (Vec::new(), Vec::new());
    for (i, e) in dir.as_chunks::<16>().0.iter().enumerate() {
        m.push(names[i].clone(), le(e, 4, 4)?, le(e, 4, 4)?, "");
        let next = names.get(i + 1).map(String::as_str);
        if map_marker(&names[i]) && matches!(next, Some("THINGS" | "TEXTMAP")) {
            maps.push(names[i].clone());
        }
        match names[i].as_str() {
            "BEHAVIOR" if !kinds.contains(&"Hexen format") => kinds.push("Hexen format"),
            "TEXTMAP" if !kinds.contains(&"UDMF") => kinds.push("UDMF"),
            _ => {}
        }
    }
    let mut doc = src.doc("doom-wad").meta("type", kind);
    if !maps.is_empty() {
        let shown = maps.iter().take(64).cloned().collect::<Vec<_>>().join(" ");
        let more = if maps.len() > 64 { " …" } else { "" };
        doc = doc.meta("maps", format!("{}: {shown}{more}", maps.len()));
    }
    if !kinds.is_empty() {
        doc = doc.meta("map format", kinds.join(", "));
    }
    if fit < n {
        doc = doc.note(format!("the directory says {n} lumps; {fit} fit in the file"));
    }
    let maps = if maps.is_empty() { String::new() } else { util::counted(maps.len(), "map", "maps") };
    let doc = lead(doc, &[&kind[..4], &util::counted(fit as usize, "lump", "lumps"), &maps]);
    Some(m.listed(doc, ("lump", "lumps")))
}

/// Whether a `PACK` head is Quake's: a directory of whole 64-byte
/// records after the header. A git pack opens with the same four
/// letters, then its version 2 or 3 as a big-endian number: read as a
/// directory's place that is 32 or 48 MB to the byte, and no Quake pak.
pub fn quake_pak(h: &[u8]) -> bool {
    let (Some(at), Some(len)) = (le(h, 4, 4), le(h, 8, 4)) else { return false };
    let whole = h.len() < 1 << 20;
    let git = matches!(h.get(4..8), Some([0, 0, 0, 2 | 3]));
    !git && at >= 12 && len % 64 == 0 && (!whole || at + len <= h.len() as u64)
}

/// A `.pak`: Quake's `PACK` listed, or an Unreal pak told by its footer.
pub fn pak(src: &Src) -> Option<Doc> {
    if !src.head.starts_with(b"PACK") {
        return unreal_pak(src).or_else(|| super::engine::chromium_pak(src)).or_else(|| {
            let doc = src.doc("pak").note(
                "neither a Quake PACK header, an Unreal pak footer nor a Chromium resource pack: another program's pak",
            );
            Some(src.bytes_view(lead(doc, &["unknown kind"])))
        });
    }
    let (at, len) = (le(&src.head, 4, 4)?, le(&src.head, 8, 4)?);
    let n = (len / 64).min(src.size.saturating_sub(at) / 64).min(DIR_CAP / 4);
    let dir = src.at(at, n as usize * 64)?;
    let mut m = Members::default();
    for e in dir.as_chunks::<64>().0.iter() {
        let size = le(e, 60, 4)?;
        m.push(cstr(&e[..56]), size, size, "stored");
    }
    let doc = lead(src.doc("pak"), &["Quake PACK", &util::counted(m.count, "file", "files"), &util::size(m.size)]);
    Some(m.listed(doc.meta("type", "Quake PACK"), ("file", "files")))
}

/// An Unreal Engine pak: the footer's versions and index, and the mount
/// point when the index is not encrypted.
fn unreal_pak(src: &Src) -> Option<Doc> {
    let tail = src.tail(221);
    // The magic's distance from the end, by footer layout (versions 1–7, 8, 8+, 9).
    let at = [44usize, 172, 204, 205]
        .iter()
        .filter_map(|back| tail.len().checked_sub(*back))
        .find(|at| u32at(&tail, *at) == Some(0x5a6f_12e1))?;
    let version = u32at(&tail, at + 4)?;
    let (index, len) = (le(&tail, at + 8, 8)?, le(&tail, at + 16, 8)?);
    let encrypted = version >= 4 && at >= 1 && tail[at - 1] == 1;
    let mut doc = src
        .doc("unreal-pak")
        .meta("pak version", version.to_string())
        .meta("index", format!("{} at offset {index}", util::size(len)))
        .meta("index SHA-1", crate::game::hex(get(&tail, at + 24, 20)?))
        .meta("index encrypted", if encrypted { "yes" } else { "no" });
    let methods: Vec<String> =
        tail[at + 44..].as_chunks::<32>().0.iter().map(|c| ascii(c)).filter(|s| !s.is_empty() && s.len() > 2).collect();
    if version >= 8 && !methods.is_empty() {
        doc = doc.meta("compression", methods.join(", "));
    }
    let mut files = String::new();
    if !encrypted
        && let Some(ix) = src.at(index, len.min(4096) as usize)
        && let Some((mount, used)) = fstring(&ix, 0)
    {
        {
            doc = doc.meta("mount point", mount);
            if let Some(n) = u32at(&ix, used) {
                doc = doc.meta("files", n.to_string());
                files = util::counted(n as usize, "file", "files");
            }
        }
    }
    Some(facts_only(lead(doc, &[&format!("version {version}"), &files])))
}

/// An Unreal `FString` at `at`: its text and where the next field
/// starts. A negative length counts UTF-16 units.
pub fn fstring(b: &[u8], at: usize) -> Option<(String, usize)> {
    let n = u32at(b, at)? as i32;
    if n >= 0 {
        let raw = get(b, at + 4, usize::try_from(n).ok().filter(|n| *n <= 1024)?)?;
        Some((cstr(raw), at + 4 + raw.len()))
    } else {
        let raw = get(b, at + 4, usize::try_from(n.checked_neg()?).ok().filter(|n| *n <= 1024)? * 2)?;
        Some((crate::game::utf16(raw, true), at + 4 + raw.len()))
    }
}

/// A Build engine GRP: its files, one after another.
pub fn grp(src: &Src) -> Option<Doc> {
    let n = le(src.head.strip_prefix(b"KenSilverman")?, 0, 4)?;
    let n = n.min(src.size.saturating_sub(16) / 16).min(DIR_CAP);
    let dir = src.at(16, n as usize * 16)?;
    let mut m = Members::default();
    for e in dir.as_chunks::<16>().0.iter() {
        let size = le(e, 12, 4)?;
        m.push(ascii(&e[..12]), size, size, "stored");
    }
    let doc = lead(src.doc("grp"), &[&util::counted(m.count, "file", "files"), &util::size(m.size)]);
    Some(m.listed(doc, ("file", "files")))
}

/// A Blood RFF: the header's facts (its directory is enciphered).
pub fn rff(src: &Src) -> Option<Doc> {
    let h = src.head.strip_prefix(b"RFF\x1a")?;
    let (version, at, n) = (le(h, 0, 2)?, le(h, 4, 4)?, le(h, 8, 4)?);
    let version = format!("{}.{}", version >> 8, version & 0xff);
    let doc = src
        .doc("rff")
        .meta("version", version.clone())
        .meta("files", n.to_string())
        .meta("directory", format!("at offset {at}"));
    let doc = lead(doc, &[&format!("version {version}"), &util::counted(n as usize, "file", "files")]);
    Some(facts_only(doc.note("the directory is enciphered: its names are not listed")))
}

/// A Valve VPK directory: its tree walked extension by extension, path
/// by path.
pub fn vpk(src: &Src) -> Option<Doc> {
    let h = &src.head;
    if u32at(h, 0)? != 0x55aa_1234 {
        return None;
    }
    let (version, tree_len) = (u32at(h, 4)?, le(h, 8, 4)?);
    let start = match version {
        1 => 12,
        2 => 28,
        _ => return None,
    };
    let fit = tree_len.min(src.size.saturating_sub(start));
    let tree = src.at(start, fit as usize)?;
    let mut doc = src.doc("vpk").meta("version", version.to_string()).meta("directory tree", util::size(tree_len));
    if version == 2 {
        doc = doc.meta("embedded file data", util::size(le(h, 12, 4)?));
    }
    // A string up to its NUL, and the offset after it.
    let word = |at: usize| -> Option<(&str, usize)> {
        let end = at + tree.get(at..)?.iter().position(|c| *c == 0)?;
        Some((std::str::from_utf8(&tree[at..end]).unwrap_or("?"), end + 1))
    };
    let (mut m, mut at, mut archives) = (Members::default(), 0, std::collections::BTreeSet::new());
    let whole = (|| {
        loop {
            let (ext, next) = word(at)?;
            at = next;
            if ext.is_empty() {
                return Some(());
            }
            loop {
                let (dir, next) = word(at)?;
                at = next;
                if dir.is_empty() {
                    break;
                }
                loop {
                    let (file, next) = word(at)?;
                    at = next;
                    if file.is_empty() {
                        break;
                    }
                    let e = get(&tree, at, 18)?;
                    let (preload, archive, len) = (le(e, 4, 2)?, le(e, 6, 2)?, le(e, 12, 4)?);
                    at += 18 + preload as usize;
                    let mut name = if dir == " " { String::new() } else { format!("{dir}/") };
                    name.push_str(file);
                    if ext != " " {
                        name.push('.');
                        name.push_str(ext);
                    }
                    let place = if archive == 0x7fff {
                        "in this file".to_string()
                    } else {
                        archives.insert(archive);
                        format!("archive {archive:03}")
                    };
                    m.push(name, preload + len, preload + len, &place);
                }
            }
        }
    })();
    if whole.is_none() {
        doc = doc.note("the directory tree is cut: the files before the cut are listed");
    }
    if !archives.is_empty() {
        doc = doc.meta("data archives", format!("{} (_000.vpk …)", archives.len()));
    }
    let doc =
        lead(doc, &[&format!("version {version}"), &util::counted(m.count, "file", "files"), &util::size(m.size)]);
    Some(m.listed(doc, ("file", "files")))
}

/// A Steam GCF cache: its header's facts.
pub fn gcf(src: &Src) -> Option<Doc> {
    let h = &src.head;
    let v = |at| u32at(h, at);
    if v(0)? != 1 || v(4)? != 1 || get(h, 0, 44).is_none() {
        return None;
    }
    let (said, block, blocks) = (v(28)?, v(32)?, v(36)?);
    let doc = src
        .doc("gcf")
        .meta("format version", format!("1.{}", v(8)?))
        .meta("cache id", v(12)?.to_string())
        .meta("content version", v(16)?.to_string())
        .meta(
            "size in header",
            format!(
                "{} ({})",
                util::size(said.into()),
                if u64::from(said) == src.size { "the file's" } else { "not the file's" }
            ),
        )
        .meta("blocks", format!("{blocks} of {}", util::size(block.into())));
    Some(facts_only(lead(doc, &[&format!("cache {}", v(12)?), &format!("version {}", v(16)?)])))
}

const Q1_LUMPS: &[&str] = &[
    "entities",
    "planes",
    "textures",
    "vertexes",
    "visibility",
    "nodes",
    "texinfo",
    "faces",
    "lighting",
    "clipnodes",
    "leafs",
    "marksurfaces",
    "edges",
    "surfedges",
    "models",
];
const Q2_LUMPS: &[&str] = &[
    "entities",
    "planes",
    "vertexes",
    "visibility",
    "nodes",
    "texinfo",
    "faces",
    "lighting",
    "leafs",
    "leaffaces",
    "leafbrushes",
    "edges",
    "surfedges",
    "models",
    "brushes",
    "brushsides",
    "pop",
    "areas",
    "areaportals",
];
const Q3_LUMPS: &[&str] = &[
    "entities",
    "textures",
    "planes",
    "nodes",
    "leafs",
    "leaffaces",
    "leafbrushes",
    "models",
    "brushes",
    "brushsides",
    "vertexes",
    "meshverts",
    "effects",
    "faces",
    "lightmaps",
    "lightvols",
    "visdata",
];
const SOURCE_LUMPS: &[&str] = &[
    "entities",
    "planes",
    "texdata",
    "vertexes",
    "visibility",
    "nodes",
    "texinfo",
    "faces",
    "lighting",
    "occlusion",
    "leafs",
    "faceids",
    "edges",
    "surfedges",
    "models",
    "worldlights",
    "leaffaces",
    "leafbrushes",
    "brushes",
    "brushsides",
    "areas",
    "areaportals",
];

/// The most of an entity lump parsed.
const ENTITY_CAP: u64 = 16 << 20;

/// A BSP map: its engine and version, its lumps, and what its entity
/// text says of the map.
pub fn bsp(src: &Src) -> Option<Doc> {
    let h = &src.head;
    let v = |at| u32at(h, at);
    // (engine, version, lump table offset, lump count, record size, names)
    let (engine, version, table, count, rec, names) = match get(h, 0, 4)? {
        b"IBSP" => match v(4)? {
            38 => ("Quake II", 38, 8, 19, 8, Q2_LUMPS),
            n @ (46 | 47) => ("Quake III", n, 8, 17, 8, Q3_LUMPS),
            _ => return None,
        },
        b"VBSP" => ("Source", v(4)?, 8, 64, 16, SOURCE_LUMPS),
        b"BSP2" => ("Quake (BSP2)", 2, 4, 15, 8, Q1_LUMPS),
        _ => match v(0)? {
            29 => ("Quake", 29, 4, 15, 8, Q1_LUMPS),
            30 => ("Half-Life", 30, 4, 15, 8, Q1_LUMPS),
            _ => return None,
        },
    };
    let mut sections = Vec::new();
    for i in 0..count {
        let (offset, size) = (u64::from(v(table + i * rec)?), u64::from(v(table + i * rec + 4)?));
        if size == 0 && rec == 16 {
            continue; // most of a Source map's 64 lumps are unused
        }
        let name = names.get(i).map(|n| n.to_string()).unwrap_or(format!("lump {i}"));
        let note = if offset + size > src.size { "past the file's end" } else { "" };
        sections.push(Section { name, offset, size, note: note.into() });
    }
    let mut doc = src.doc("bsp").meta("engine", engine).meta("version", (version & 0xffff).to_string());
    if rec == 16 {
        doc = doc.meta("map revision", v(table + count * rec)?.to_string());
    }
    doc = doc.meta("lumps", sections.len().to_string());
    // The entity text: lump 0, or Half-Life's swapped lump 1.
    let text = sections.iter().take(2).filter(|s| s.name == "entities" || s.name == "planes").find_map(|s| {
        let raw = src.at(s.offset, s.size.min(ENTITY_CAP) as usize)?;
        raw.starts_with(b"{").then(|| String::from_utf8_lossy(&raw).into_owned())
    });
    let mut title = String::new();
    if let Some(text) = text {
        let (n, classes, world) = entities(&text);
        for (k, label) in [("message", "title"), ("skyname", "sky"), ("wad", "textures from"), ("music", "music")] {
            if let Some((_, value)) = world.iter().find(|(key, v)| key == k && !v.is_empty()) {
                if k == "message" {
                    title = value.clone();
                }
                doc = doc.meta(label, value.clone());
            }
        }
        let top: Vec<String> = classes.iter().take(10).map(|(c, n)| format!("{n} {c}")).collect();
        let more = if classes.len() > 10 { ", …" } else { "" };
        doc = doc.meta("entities", format!("{n}: {}{more}", top.join(", ")));
    }
    let doc = lead(doc, &[engine, &format!("version {}", version & 0xffff), &title]);
    Some(doc.body(Body::Sections { sections }))
}

/// An entity lump's text: how many entities, their class names counted
/// (most first), and the first entity's keys (the world's).
#[allow(clippy::type_complexity)]
fn entities(text: &str) -> (usize, Vec<(String, usize)>, Vec<(String, String)>) {
    let (mut n, mut classes, mut world) = (0, std::collections::HashMap::<String, usize>::new(), Vec::new());
    let (mut key, mut open) = (None::<String>, false);
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}', '"']) {
        let c = rest.as_bytes()[at];
        rest = &rest[at + 1..];
        match c {
            b'{' => (open, key) = (true, None),
            b'}' if open => (open, n) = (false, n + 1),
            b'"' if open => {
                let Some(end) = rest.find('"') else { break };
                let word = rest[..end].to_string();
                rest = &rest[end + 1..];
                match key.take() {
                    None => key = Some(word),
                    Some(k) => {
                        if k == "classname" {
                            *classes.entry(word.clone()).or_default() += 1;
                        }
                        if n == 0 && world.len() < 64 {
                            world.push((k, word));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut classes: Vec<_> = classes.into_iter().collect();
    classes.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    (n, classes, world)
}

/// A demo: Source's and Half-Life's headers; Quake's opens with its CD
/// track, in text.
pub fn dem(src: &Src) -> Option<Doc> {
    let h = &src.head;
    let doc = src.doc("dem");
    if h.starts_with(b"HL2DEMO\0") {
        let name = |at| get(h, at, 260).map(cstr);
        let (secs, ticks, frames) = (f32at(h, 1056)?, u32at(h, 1060)?, u32at(h, 1064)?);
        let (map, time) = (name(536)?, clock(secs.max(0.0) as u64));
        let doc = doc
            .meta("engine", "Source")
            .meta("demo protocol", u32at(h, 8)?.to_string())
            .meta("network protocol", u32at(h, 12)?.to_string())
            .meta("server", name(16)?)
            .meta("client", name(276)?)
            .meta("map", map.clone())
            .meta("game directory", name(796)?)
            .meta("playback time", format!("{time} ({secs:.1} s)"))
            .meta("ticks", ticks.to_string())
            .meta("frames", frames.to_string())
            .meta("sign-on data", util::size(u32at(h, 1068)?.into()));
        return Some(facts_only(lead(doc, &["Source", &map, &time])));
    }
    if h.starts_with(b"HLDEMO\0\0") {
        let name = |at| get(h, at, 260).map(cstr);
        let (map, dir_at) = (name(16)?, u32at(h, 540)?);
        let mut doc = doc
            .meta("engine", "Half-Life (GoldSrc)")
            .meta("demo protocol", u32at(h, 8)?.to_string())
            .meta("network protocol", u32at(h, 12)?.to_string())
            .meta("map", map.clone())
            .meta("game directory", name(276)?)
            .meta("map checksum", format!("{:08x}", u32at(h, 536)?));
        // The segment directory: a count, then 92-byte entries.
        let segments = (|| {
            let n = u32at(&src.at(dir_at.into(), 4)?, 0)?;
            let raw = src.at(u64::from(dir_at) + 4, (1..=1024).contains(&n).then_some(n as usize * 92)?)?;
            Some(
                raw.as_chunks::<92>()
                    .0
                    .iter()
                    .map(|e| (cstr(&e[4..68]), f32at(e, 76).unwrap_or(0.0), u32at(e, 80).unwrap_or(0)))
                    .collect::<Vec<_>>(),
            )
        })();
        let mut time = String::new();
        let body = match segments {
            Some(segs) => {
                let secs: f32 = segs.iter().map(|s| s.1).filter(|t| t.is_finite() && *t > 0.0).sum();
                time = clock(secs as u64);
                doc =
                    doc.meta("playback time", format!("{time} ({secs:.1} s)")).meta("segments", segs.len().to_string());
                let rows = segs.iter().map(|(d, t, f)| vec![d.clone(), format!("{t:.1} s"), f.to_string()]).collect();
                crate::game::table(&["segment", "time", "frames"], rows)
            }
            None => {
                doc = doc.note("the segment directory is past the file's end: the recording was cut");
                Body::None
            }
        };
        return Some(lead(doc, &["Half-Life", &map, &time]).body(body));
    }
    // Quake: the CD track as a text line, then the messages.
    let line = &h[..h.iter().position(|c| *c == b'\n').filter(|n| *n <= 4)?];
    let track: i32 = std::str::from_utf8(line).ok()?.parse().ok()?;
    let doc = doc.meta("engine", "Quake").meta("CD track", if track < 0 { "none".into() } else { track.to_string() });
    Some(facts_only(lead(doc, &["Quake"]).note("a Quake demo has no header beyond its CD track")))
}

/// A Quake, Half-Life or Source model: its header's counts.
pub fn mdl(src: &Src) -> Option<Doc> {
    let h = &src.head;
    let v = |at| u32at(h, at);
    let doc = src.doc("game-model");
    let (kind, doc) = match (get(h, 0, 4)?, v(4)?) {
        (b"IDPO", 6) => (
            "Quake",
            doc.meta("skins", format!("{} of {}×{}", v(48)?, v(52)?, v(56)?))
                .meta("vertices", v(60)?.to_string())
                .meta("triangles", v(64)?.to_string())
                .meta("frames", v(68)?.to_string()),
        ),
        (b"IDST", 10) => (
            "Half-Life",
            doc.meta("name", cstr(get(h, 8, 64)?))
                .meta("size in header", util::size(v(72)?.into()))
                .meta("bones", v(140)?.to_string())
                .meta("sequences", v(164)?.to_string())
                .meta("textures", v(180)?.to_string())
                .meta("body parts", v(204)?.to_string()),
        ),
        (b"IDST", 44..=53) => (
            "Source",
            doc.meta("name", cstr(get(h, 12, 64)?))
                .meta("checksum", format!("{:08x}", v(8)?))
                .meta("size in header", util::size(v(76)?.into()))
                .meta("bones", v(156)?.to_string())
                .meta("animations", v(180)?.to_string())
                .meta("sequences", v(188)?.to_string())
                .meta("textures", v(204)?.to_string()),
        ),
        _ => return None,
    };
    let version = format!("version {}", v(4)?);
    let name = doc.meta.iter().find(|m| m.k == "name").map(|m| m.v.clone()).unwrap_or_default();
    let mut doc = doc;
    doc.meta.insert(1, crate::schema::Meta::new("engine", format!("{kind}, {version}")));
    Some(facts_only(lead(doc, &[kind, &version, &name])))
}

/// A Quake II model: its header's counts and its skins' names.
pub fn md2(src: &Src) -> Option<Doc> {
    let h = &src.head;
    let v = |at| u32at(h, at);
    if get(h, 0, 4)? != b"IDP2" || v(4)? != 8 {
        return None;
    }
    let (skins, frames, tris) = (v(20)?, v(40)?, v(32)?);
    let mut doc = src
        .doc("md2")
        .meta("skin size", format!("{}×{}", v(8)?, v(12)?))
        .meta("vertices", v(24)?.to_string())
        .meta("triangles", tris.to_string())
        .meta("frames", frames.to_string())
        .meta("skins", skins.to_string());
    if let Some(raw) = src.at(v(44)?.into(), skins.min(32) as usize * 64) {
        let names: Vec<String> = raw.as_chunks::<64>().0.iter().map(|c| cstr(c)).collect();
        if !names.is_empty() {
            doc = doc.meta("skin files", names.join(", "));
        }
    }
    let doc = lead(doc, &[&format!("{tris} triangles"), &util::counted(frames as usize, "frame", "frames")]);
    Some(facts_only(doc))
}

/// A Quake III model: its header, and its surfaces as a table.
pub fn md3(src: &Src) -> Option<Doc> {
    let h = &src.head;
    let v = |at| u32at(h, at);
    if get(h, 0, 4)? != b"IDP3" || v(4)? != 15 {
        return None;
    }
    let (frames, tags, surfaces) = (v(76)?, v(80)?, v(84)?);
    let mut doc = src
        .doc("md3")
        .meta("name", cstr(get(h, 8, 64)?))
        .meta("frames", frames.to_string())
        .meta("tags", tags.to_string())
        .meta("surfaces", surfaces.to_string());
    let (mut rows, mut at, mut tris) = (Vec::new(), u64::from(v(100)?), 0u64);
    for _ in 0..surfaces.min(256) {
        let Some(s) = src.at(at, 108).filter(|s| s.starts_with(b"IDP3")) else { break };
        let (verts, t, end) = (u32at(&s, 80)?, u32at(&s, 84)?, u32at(&s, 104)?);
        tris += u64::from(t);
        rows.push(vec![cstr(&s[4..68]), verts.to_string(), t.to_string(), u32at(&s, 76)?.to_string()]);
        if end < 108 {
            break;
        }
        at += u64::from(end);
    }
    if rows.len() < surfaces as usize {
        doc = doc.note(format!("{} of {surfaces} surfaces could be read", rows.len()));
    }
    let doc = lead(doc, &[&format!("{tris} triangles"), &util::counted(frames as usize, "frame", "frames")]);
    Some(doc.body(crate::game::table(&["surface", "vertices", "triangles", "shaders"], rows)))
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::*;

    fn wad_sample() -> Vec<u8> {
        let lumps: [(&str, &[u8]); 5] =
            [("PLAYPAL", &[1; 6]), ("E1M1", b""), ("THINGS", &[2; 10]), ("MAP01", b""), ("TEXTMAP", b"x")];
        let (mut data, mut dir) = (Vec::new(), Vec::new());
        for (name, body) in lumps {
            dir.extend(u32s(&[12 + data.len() as u32, body.len() as u32]));
            dir.extend(field(name, 8));
            data.extend_from_slice(body);
        }
        let mut b = b"PWAD".to_vec();
        b.extend(u32s(&[5, 12 + data.len() as u32]));
        b.extend(data);
        b.extend(dir);
        b
    }

    #[test]
    fn a_wad_lists_its_lumps_and_names_its_maps() {
        let b = wad_sample();
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "doom-wad");
        assert_eq!(doc.summary, "Doom WAD · PWAD · 5 lumps · 2 maps");
        assert_eq!(meta(&doc, "maps"), "2: E1M1 MAP01");
        assert_eq!(meta(&doc, "map format"), "UDMF");
        assert_eq!(names(&doc), ["PLAYPAL", "E1M1", "THINGS", "MAP01", "TEXTMAP"]);
        // A directory that claims more than the file holds says so.
        let mut big = b.clone();
        big[4..8].copy_from_slice(&900u32.to_le_bytes());
        let (_, doc) = view("a.wad", &big);
        assert!(doc.notes.iter().any(|n| n.contains("900 lumps; 5 fit")), "{:?}", doc.notes);
        cuts("a.wad", &b);
    }

    #[test]
    fn a_quake_pak_lists_its_files_and_a_git_pack_is_not_one() {
        let mut b = b"PACK".to_vec();
        b.extend(u32s(&[15, 128]));
        b.extend(b"abc");
        for (name, at, len) in [("maps/e1m1.bsp", 12, 2), ("sound/hit.wav", 14, 1)] {
            b.extend(field(name, 56));
            b.extend(u32s(&[at, len]));
        }
        let (id, doc) = view("x.dat", &b);
        assert_eq!(id, "pak");
        assert_eq!(doc.summary, "PAK archive · Quake PACK · 2 files · 3 B");
        assert_eq!(names(&doc), ["maps/e1m1.bsp", "sound/hit.wav"]);
        assert!(!quake_pak(b"PACK\0\0\0\x02\0\0\0\x09rest"));
        // A git pack longer than the head read, its count a multiple of 64.
        let mut git = b"PACK\0\0\0\x02\0\0\x04\0".to_vec();
        git.resize(1 << 20, 0x9a);
        assert!(!quake_pak(&git));
        cuts("a.pak", &b);
        // No header and no footer: said, not guessed.
        let (_, doc) = view("b.pak", &[0x90u8; 300]);
        assert!(doc.summary.ends_with("unknown kind"), "{}", doc.summary);
    }

    #[test]
    fn an_unreal_pak_is_told_by_its_footer() {
        let mut b = vec![7u8; 100];
        let index = b.len() as u64;
        b.extend(u32s(&[10]));
        b.extend(b"../../../\0");
        b.extend(u32s(&[42]));
        let len = b.len() as u64 - index;
        b.extend([0u8; 16]); // key guid
        b.push(0); // index not encrypted
        b.extend(u32s(&[0x5a6f_12e1, 8]));
        b.extend(index.to_le_bytes());
        b.extend(len.to_le_bytes());
        b.extend([0xabu8; 20]);
        for name in ["Zlib", "Oodle", "", "", ""] {
            b.extend(field(name, 32));
        }
        let (id, doc) = view("game.pak", &b);
        assert_eq!((id, doc.format.as_str()), ("pak", "unreal-pak"));
        assert_eq!(doc.summary, "Unreal Engine pak · version 8 · 42 files");
        assert_eq!(meta(&doc, "mount point"), "../../../");
        assert_eq!(meta(&doc, "compression"), "Zlib, Oodle");
        assert_eq!(meta(&doc, "index encrypted"), "no");
        cuts("game.pak", &b);
    }

    #[test]
    fn a_grp_and_an_rff_say_their_files() {
        let mut b = b"KenSilverman".to_vec();
        b.extend(u32s(&[2]));
        b.extend(field("TILES000.ART", 12));
        b.extend(u32s(&[5]));
        b.extend(field("GAME.CON", 12));
        b.extend(u32s(&[3]));
        b.extend([0u8; 8]);
        let (id, doc) = view("a.bin", &b);
        assert_eq!((id, doc.summary.as_str()), ("grp", "Build engine GRP · 2 files · 8 B"));
        assert_eq!(names(&doc), ["TILES000.ART", "GAME.CON"]);
        cuts("a.grp", &b);
        let mut r = b"RFF\x1a\x01\x03\0\0".to_vec();
        r.extend(u32s(&[32, 7]));
        r.resize(64, 0);
        let (id, doc) = view("a.bin", &r);
        assert_eq!((id, doc.summary.as_str()), ("rff", "Blood RFF archive · version 3.1 · 7 files"));
        cuts("a.rff", &r);
    }

    #[test]
    fn a_vpk_walks_its_tree() {
        let mut tree = Vec::new();
        let entry = |tree: &mut Vec<u8>, archive: u16, len: u32, preload: &[u8]| {
            tree.extend(0u32.to_le_bytes());
            tree.extend((preload.len() as u16).to_le_bytes());
            tree.extend(archive.to_le_bytes());
            tree.extend(u32s(&[0, len]));
            tree.extend(0xffffu16.to_le_bytes());
            tree.extend_from_slice(preload);
        };
        tree.extend(b"vmt\0materials/wall\0brick\0");
        entry(&mut tree, 3, 100, b"ab");
        tree.extend(b"stone\0");
        entry(&mut tree, 0x7fff, 7, b"");
        tree.extend(b"\0\0txt\0 \0readme\0");
        entry(&mut tree, 0, 1, b"");
        tree.extend(b"\0\0\0");
        let mut b = u32s(&[0x55aa_1234, 2, tree.len() as u32, 0, 0, 0, 0]);
        b.extend(&tree);
        let (id, doc) = view("pak01_dir.bin", &b);
        assert_eq!(id, "vpk");
        assert_eq!(doc.summary, "Valve VPK archive · version 2 · 3 files · 110 B");
        assert_eq!(names(&doc), ["materials/wall/brick.vmt", "materials/wall/stone.vmt", "readme.txt"]);
        let Body::Archive { entries, .. } = &doc.body else { panic!() };
        assert_eq!(
            (entries[0].size, entries[0].method.as_str(), entries[1].method.as_str()),
            (102, "archive 003", "in this file")
        );
        assert_eq!(meta(&doc, "data archives"), "2 (_000.vpk …)");
        let (_, cut) = view("a.vpk", &b[..b.len() - 9]);
        assert!(cut.notes.iter().any(|n| n.contains("cut")), "{:?}", cut.notes);
        cuts("a.vpk", &b);
    }

    #[test]
    fn a_gcf_says_its_cache_and_whether_its_size_is_the_files() {
        let b = u32s(&[1, 1, 6, 220, 4, 0, 0, 48, 8192, 3, 0, 0]);
        let (id, doc) = view("a.gcf", &b);
        assert_eq!((id, doc.summary.as_str()), ("gcf", "Steam GCF cache · cache 220 · version 4"));
        assert_eq!(meta(&doc, "size in header"), "48 B (the file's)");
        cuts("a.gcf", &b);
    }

    fn bsp_sample(magic: &[u8], version: u32, count: usize, rec: usize) -> Vec<u8> {
        let ents = b"{\n\"classname\" \"worldspawn\"\n\"message\" \"The Test Yard\"\n}\n{\n\"classname\" \"light\"\n}\n{ \"classname\" \"light\" }\n\0";
        let mut b = magic.to_vec();
        b.extend(version.to_le_bytes());
        let at = b.len() + count * rec + 4;
        for i in 0..count {
            b.extend(u32s(if i == 0 { [at as u32, ents.len() as u32] } else { [0, 0] }.as_slice()));
            b.extend(vec![0u8; rec - 8]);
        }
        b.extend(u32s(&[77])); // Source's map revision
        b.extend_from_slice(ents);
        b
    }

    #[test]
    fn a_bsp_names_its_engine_and_reads_its_entities() {
        let b = bsp_sample(b"VBSP", 20, 64, 16);
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "bsp");
        assert_eq!(doc.summary, "BSP map · Source · version 20 · The Test Yard");
        assert_eq!(meta(&doc, "entities"), "3: 2 light, 1 worldspawn");
        assert_eq!(meta(&doc, "map revision"), "77");
        assert_eq!(names(&doc), ["entities"]);
        let q3 = bsp_sample(b"IBSP", 46, 17, 8);
        let (id, doc) = view("a.bin", &q3);
        assert_eq!((id, meta(&doc, "engine").as_str(), names(&doc).len()), ("bsp", "Quake III", 17));
        assert_eq!(meta(&doc, "title"), "The Test Yard");
        // Quake's has no magic: its name says it, its version confirms.
        let q1 = bsp_sample(b"", 29, 15, 8);
        let (id, doc) = view("a.bsp", &q1);
        assert_eq!((id, meta(&doc, "engine").as_str()), ("bsp", "Quake"));
        assert_eq!(names(&doc)[14], "models");
        cuts("a.bsp", &b);
        cuts("b.bsp", &q1);
    }

    #[test]
    fn demos_say_who_played_what_and_how_long() {
        let mut b = b"HL2DEMO\0".to_vec();
        b.extend(u32s(&[3, 24]));
        for s in ["test server", "player one", "de_yard", "game"] {
            b.extend(field(s, 260));
        }
        b.extend(125.5f32.to_le_bytes());
        b.extend(u32s(&[8032, 4000, 512]));
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "dem");
        assert_eq!(doc.summary, "Game demo · Source · de_yard · 2:05");
        assert_eq!((meta(&doc, "server"), meta(&doc, "client")), ("test server".into(), "player one".into()));
        assert_eq!(meta(&doc, "ticks"), "8032");
        cuts("a.dem", &b);

        let mut g = b"HLDEMO\0\0".to_vec();
        g.extend(u32s(&[5, 48]));
        g.extend(field("crossfire", 260));
        g.extend(field("valve", 260));
        g.extend(u32s(&[0xdead_beef, 544 + 4]));
        g.extend([0u8; 4]);
        g.extend(u32s(&[2]));
        for (name, secs, frames) in [("LOADING", 1.5f32, 10u32), ("Playback", 60.0, 3000)] {
            g.extend(u32s(&[0]));
            g.extend(field(name, 64));
            g.extend(u32s(&[0, 0]));
            g.extend(secs.to_le_bytes());
            g.extend(u32s(&[frames, 0, 0]));
        }
        let (id, doc) = view("b.bin", &g);
        assert_eq!((id, doc.summary.as_str()), ("dem", "Game demo · Half-Life · crossfire · 1:01"));
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows[1], ["Playback", "60.0 s", "3000"]);
        cuts("b.dem", &g);

        let (id, doc) = view("q.dem", b"-1\n\x10\0\0\0binary\xff\xfe\0\x01");
        assert_eq!((id, meta(&doc, "CD track").as_str()), ("dem", "none"));
    }

    #[test]
    fn models_say_their_counts() {
        let mut q = b"IDPO".to_vec();
        q.extend(u32s(&[6]));
        q.extend([0u8; 40]);
        q.extend(u32s(&[1, 64, 32, 120, 200, 9, 0, 0, 0]));
        let (id, doc) = view("a.bin", &q);
        assert_eq!((id, doc.summary.as_str()), ("game-model", "Quake / Half-Life / Source model · Quake · version 6"));
        assert_eq!((meta(&doc, "skins"), meta(&doc, "triangles")), ("1 of 64×32".into(), "200".into()));
        cuts("a.mdl", &q);

        let mut s = b"IDST".to_vec();
        s.extend(u32s(&[48, 0xabcd]));
        s.extend(field("props/crate.mdl", 64));
        s.extend(u32s(&[4096]));
        s.resize(152, 0);
        s.extend(u32s(&[0, 5, 0, 0, 0, 0, 0, 3, 0, 4, 0, 0, 0, 2]));
        let (id, doc) = view("b.bin", &s);
        assert_eq!(id, "game-model");
        assert_eq!(meta(&doc, "name"), "props/crate.mdl");
        assert_eq!(
            (meta(&doc, "bones"), meta(&doc, "animations"), meta(&doc, "sequences"), meta(&doc, "textures")),
            ("5".into(), "3".into(), "4".into(), "2".into())
        );
        cuts("b.mdl", &s);

        let mut m2 = b"IDP2".to_vec();
        m2.extend(u32s(&[8, 256, 128, 40, 1, 90, 0, 150, 0, 20, 68, 0, 0, 0, 0, 132]));
        m2.extend(field("players/skin.pcx", 64));
        let (id, doc) = view("c.bin", &m2);
        assert_eq!((id, doc.summary.as_str()), ("md2", "Quake II model · 150 triangles · 20 frames"));
        assert_eq!(meta(&doc, "skin files"), "players/skin.pcx");
        cuts("c.md2", &m2);

        let mut m3 = b"IDP3".to_vec();
        m3.extend(u32s(&[15]));
        m3.extend(field("head", 64));
        m3.extend(u32s(&[0, 4, 1, 2, 0, 0, 0, 108, 0]));
        for (name, verts, tris) in [("h_face", 30u32, 40u32), ("h_helmet", 12, 16)] {
            m3.extend(b"IDP3");
            m3.extend(field(name, 64));
            m3.extend(u32s(&[0, 4, 1, verts, tris, 0, 0, 0, 0, 108]));
        }
        let (id, doc) = view("d.bin", &m3);
        assert_eq!((id, doc.summary.as_str()), ("md3", "Quake III model · 56 triangles · 4 frames"));
        let Body::Table { rows, .. } = &doc.body else { panic!() };
        assert_eq!(rows[1], ["h_helmet", "12", "16", "1"]);
        cuts("d.md3", &m3);
    }
}
