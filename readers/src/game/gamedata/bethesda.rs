//! Bethesda's files: plugins (TES3 and TES4 families), BSA and BA2
//! archives, save games with their screenshot.

use super::{clock, cstr, f32at, facts_only, lead, u32at};
use crate::game::{Members, Src, ascii, get, le, picture};
use crate::schema::{Body, Doc, Section, utc};
use crate::util;

/// A plugin or master file: its header record, then what it holds.
pub fn plugin(src: &Src) -> Option<Doc> {
    match get(&src.head, 0, 4)? {
        b"TES3" => tes3(src),
        b"TES4" => tes4(src),
        _ => None,
    }
}

/// The sub-records of a record's data: `(type, bytes)`, sizes of
/// `width` bytes.
fn subrecords(data: &[u8], width: usize) -> Vec<(&[u8], &[u8])> {
    let (mut out, mut at) = (Vec::new(), 0);
    while let (Some(kind), Some(len)) = (get(data, at, 4), le(data, at + 4, width)) {
        let Some(body) = get(data, at + 4 + width, len as usize) else { break };
        out.push((kind, body));
        at += 4 + width + body.len();
    }
    out
}

/// Oblivion and later: the `TES4` record's `HEDR`, author, description
/// and masters; the top groups as the body.
fn tes4(src: &Src) -> Option<Doc> {
    let h = &src.head;
    let (len, flags) = (u32at(h, 4)? as usize, u32at(h, 8)?);
    let head_len = if get(h, 20, 4)? == b"HEDR" { 20 } else { 24 };
    let subs = subrecords(get(h, head_len, len)?, 2);
    let hedr = subs.iter().find(|(k, _)| k == b"HEDR")?.1;
    let (version, records) = (f32at(hedr, 0)?, u32at(hedr, 4)?);
    let text = |kind: &[u8]| subs.iter().find(|(k, _)| *k == kind).map(|(_, v)| cstr(v)).filter(|s| !s.is_empty());
    let masters: Vec<String> = subs.iter().filter(|(k, _)| k == b"MAST").map(|(_, v)| cstr(v)).collect();
    let kinds: Vec<&str> = [(0x1, "master file (ESM)"), (0x80, "localized strings"), (0x200, "light (ESL)")]
        .iter()
        .filter(|(bit, _)| flags & bit != 0)
        .map(|(_, s)| *s)
        .collect();
    let mut doc = src
        .doc("esp")
        .meta("family", if head_len == 20 { "TES4 (Oblivion)" } else { "TES4 (Fallout 3, Skyrim and later)" });
    doc = doc.meta("header version", format!("{version}"));
    if head_len == 24 {
        doc = doc.meta("form version", le(h, 20, 2)?.to_string());
    }
    doc = doc.meta("flags", if kinds.is_empty() { "plugin".to_string() } else { kinds.join(", ") });
    for (k, label) in [(&b"CNAM"[..], "author"), (b"SNAM", "description")] {
        if let Some(v) = text(k) {
            doc = doc.meta(label, v);
        }
    }
    doc = doc
        .meta("records", records.to_string())
        .meta("masters", if masters.is_empty() { "none".into() } else { masters.join(", ") });
    // The top groups, each a record type's own.
    let (mut sections, mut at) = (Vec::new(), (head_len + len) as u64);
    while sections.len() < 4096 {
        let Some(g) = src.at(at, head_len).filter(|g| g.starts_with(b"GRUP")) else { break };
        let size = u64::from(u32at(&g, 4)?);
        let name = if u32at(&g, 12)? == 0 { ascii(&g[8..12]) } else { format!("group type {}", u32at(&g, 12)?) };
        sections.push(Section { name, offset: at, size, note: String::new() });
        if size < head_len as u64 {
            break;
        }
        at += size;
    }
    if at < src.size {
        doc = doc.note(format!("the groups end at offset {at}, the file at {}", src.size));
    }
    let kind = if flags & 1 != 0 { "master" } else { "plugin" };
    let doc = lead(
        doc,
        &[
            kind,
            &util::counted(records as usize, "record", "records"),
            &util::counted(masters.len(), "master", "masters"),
        ],
    );
    Some(if sections.is_empty() { facts_only(doc) } else { doc.body(Body::Sections { sections }) })
}

/// Morrowind: the `TES3` record's `HEDR` and masters; the records
/// counted by type when the file is in memory.
fn tes3(src: &Src) -> Option<Doc> {
    let h = &src.head;
    let len = u32at(h, 4)? as usize;
    let subs = subrecords(get(h, 16, len)?, 4);
    let hedr = subs.iter().find(|(k, _)| k == b"HEDR")?.1;
    let (version, kind, records) = (f32at(hedr, 0)?, u32at(hedr, 4)?, u32at(hedr, 296)?);
    let kind = match kind {
        0 => "plugin",
        1 => "master",
        32 => "save game",
        _ => "unknown kind",
    };
    let masters: Vec<String> = subs.iter().filter(|(k, _)| k == b"MAST").map(|(_, v)| cstr(v)).collect();
    let mut doc = src
        .doc("esp")
        .meta("family", "TES3 (Morrowind)")
        .meta("header version", format!("{version}"))
        .meta("flags", kind);
    for (label, v) in [("author", cstr(get(hedr, 8, 32)?)), ("description", cstr(get(hedr, 40, 256)?))] {
        if !v.is_empty() {
            doc = doc.meta(label, v);
        }
    }
    doc = doc
        .meta("records", records.to_string())
        .meta("masters", if masters.is_empty() { "none".into() } else { masters.join(", ") });
    let doc = lead(
        doc,
        &[
            kind,
            &util::counted(records as usize, "record", "records"),
            &util::counted(masters.len(), "master", "masters"),
        ],
    );
    if !src.whole() {
        return Some(facts_only(doc));
    }
    // Every record: a type, its size, sixteen bytes of header.
    let (mut counts, mut at) = (Vec::<(String, usize, u64)>::new(), 16 + len);
    while let (Some(kind), Some(size)) = (get(h, at, 4), u32at(h, at + 4)) {
        let kind = ascii(kind);
        match counts.iter_mut().find(|c| c.0 == kind) {
            Some(c) => (c.1, c.2) = (c.1 + 1, c.2 + u64::from(size)),
            None => counts.push((kind, 1, size.into())),
        }
        at = at.saturating_add(16 + size as usize);
    }
    let rows = counts.into_iter().map(|(k, n, size)| vec![k, n.to_string(), util::size(size)]).collect();
    Some(doc.body(crate::game::table(&["record type", "count", "data"], rows)))
}

/// A BSA archive: Morrowind's flat table, or the folders and files of
/// versions 103 to 105.
pub fn bsa(src: &Src) -> Option<Doc> {
    let h = &src.head;
    let v = |at| u32at(h, at);
    let mut m = Members::default();
    if v(0)? == 0x100 {
        // Morrowind: sizes and offsets, name offsets, names, hashes.
        let n = u64::from(v(8)?).min(src.size / 12);
        let table = src.at(12, n as usize * 12)?;
        let names_at = 12 + n * 12;
        let names = src.at(names_at, (u64::from(v(4)?).saturating_sub(n * 12).min(src.size - names_at)) as usize)?;
        for i in 0..n as usize {
            let name = names.get(u32at(&table, n as usize * 8 + i * 4)? as usize..).map(cstr).unwrap_or_default();
            let size = le(&table, i * 8, 4)?;
            m.push(name, size, size, "stored");
        }
        let doc = src.doc("bsa").meta("version", "Morrowind");
        let doc = lead(doc, &["Morrowind", &util::counted(m.count, "file", "files"), &util::size(m.size)]);
        return Some(m.listed(doc, ("file", "files")));
    }
    if get(h, 0, 4)? != b"BSA\0" {
        return None;
    }
    let (version, flags, folders, files, folder_names, file_names) = (v(4)?, v(12)?, v(16)?, v(20)?, v(24)?, v(28)?);
    let rec = if version >= 105 { 24u64 } else { 16 };
    let game = match version {
        103 => "Oblivion",
        104 => "Fallout 3, New Vegas or Skyrim",
        105 => "Skyrim Special Edition",
        _ => return None,
    };
    let packed_default = flags & 4 != 0;
    let mut doc = src
        .doc("bsa")
        .meta("version", format!("{version} ({game})"))
        .meta("folders", folders.to_string())
        .meta("compressed by default", if packed_default { "yes" } else { "no" });
    let dir_len =
        u64::from(folders) * (rec + 1) + u64::from(folder_names) + u64::from(files) * 16 + u64::from(file_names);
    let dir = src.at(u64::from(v(8)?), dir_len.min(src.size.saturating_sub(v(8)?.into())) as usize)?;
    if (dir.len() as u64) < dir_len {
        doc = doc.note("the directory runs past the file's end: what is there is listed");
    }
    // The file names, in record order, after every folder's block.
    let names_at = (dir_len - u64::from(file_names)) as usize;
    let mut names =
        dir.get(names_at..).unwrap_or_default().split(|c| *c == 0).map(|n| String::from_utf8_lossy(n).into_owned());
    let mut at = (u64::from(folders) * rec) as usize;
    let walked = (|| {
        for f in 0..folders as usize {
            let count = u32at(&dir, f * rec as usize + 8)?;
            let mut folder = String::new();
            if flags & 1 != 0 {
                let len = usize::from(*dir.get(at)?);
                folder = cstr(get(&dir, at + 1, len)?);
                at += 1 + len;
            }
            for _ in 0..count {
                let size = u32at(&dir, at + 8)?;
                at += 16;
                let file = if flags & 2 != 0 { names.next().unwrap_or_default() } else { String::new() };
                let name = if file.is_empty() { format!("{folder}\\(unnamed)") } else { format!("{folder}\\{file}") };
                let packed = packed_default != (size & 0x4000_0000 != 0);
                let size = u64::from(size & 0x3fff_ffff);
                m.push(name, size, size, if packed { "compressed" } else { "stored" });
            }
        }
        Some(())
    })();
    if walked.is_none() && doc.notes.is_empty() {
        doc = doc.note("the directory is cut: the files before the cut are listed");
    }
    let doc = lead(doc, &[game, &util::counted(m.count, "file", "files"), &util::size(m.size)]);
    Some(m.listed(doc.note("a size is the file's size in the archive"), ("file", "files")))
}

/// A BA2 archive: its kind, and its files by the name table.
pub fn ba2(src: &Src) -> Option<Doc> {
    let h = &src.head;
    if get(h, 0, 4)? != b"BTDX" {
        return None;
    }
    let (version, kind, n, names_at) = (u32at(h, 4)?, ascii(get(h, 8, 4)?), u32at(h, 12)?, le(h, 16, 8)?);
    let what = match kind.as_str() {
        "GNRL" => "general files",
        "DX10" => "textures",
        _ => "unknown kind",
    };
    let mut doc = src.doc("ba2").meta("version", version.to_string()).meta("type", format!("{kind} ({what})"));
    // General records are 36 bytes after a 24-byte header (versions 1, 7, 8).
    let sizes =
        (kind == "GNRL" && matches!(version, 1 | 7 | 8)).then(|| src.at(24, (n as usize).checked_mul(36)?)).flatten();
    let mut m = Members::default();
    match src.at(names_at, src.size.checked_sub(names_at).filter(|n| *n <= crate::game::WHOLE)? as usize) {
        Some(table) if names_at != 0 => {
            let mut at = 0;
            for i in 0..n as usize {
                let Some(len) = le(&table, at, 2) else { break };
                let Some(name) = get(&table, at + 2, len as usize) else { break };
                at += 2 + name.len();
                let rec = sizes.as_ref().and_then(|s| get(s, i * 36, 36));
                let (packed, size) =
                    rec.map(|r| (le(r, 24, 4).unwrap_or(0), le(r, 28, 4).unwrap_or(0))).unwrap_or((0, 0));
                let stored = packed == 0;
                m.push(
                    String::from_utf8_lossy(name),
                    size,
                    if stored { size } else { packed },
                    if rec.is_none() {
                        ""
                    } else if stored {
                        "stored"
                    } else {
                        "zlib"
                    },
                );
            }
            if m.count < n as usize {
                doc = doc.note(format!("the name table names {} of {n} files", m.count));
            }
        }
        _ => doc = doc.note("it has no name table: the files are counted, not named"),
    }
    if sizes.is_none() {
        doc = doc.note("sizes are not read for this kind or version: the names are");
    }
    let doc = lead(doc, &[what, &util::counted(n as usize, "file", "files")]);
    Some(if m.count == 0 { facts_only(doc.meta("files", n.to_string())) } else { m.listed(doc, ("file", "files")) })
}

/// A `u16`-counted string at `*at`, the cursor moved past it.
fn wstring(b: &[u8], at: &mut usize) -> Option<String> {
    let len = le(b, *at, 2)? as usize;
    let s = String::from_utf8_lossy(get(b, *at + 2, len)?).into_owned();
    *at += 2 + len;
    Some(s)
}

/// A `u8`-counted, NUL-ended string at `*at`.
fn bzstring(b: &[u8], at: &mut usize) -> Option<String> {
    let len = usize::from(*b.get(*at)?);
    let s = cstr(get(b, *at + 1, len)?);
    *at += 1 + len;
    Some(s)
}

/// The screenshot of `w`×`h` pixels at `at`, 3 or 4 bytes each.
fn screenshot(src: &Src, at: u64, w: u32, h: u32, bytes: usize) -> Option<Body> {
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    let raw = src.at(at, w as usize * h as usize * bytes)?;
    let rgba: Vec<u8> =
        if bytes == 4 { raw } else { raw.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect() };
    // The game's own alpha is not the picture's: every pixel is opaque.
    let rgba: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    picture(w, h, &rgba, if w <= 640 { 2 } else { 1 })
}

/// A save game of Oblivion, Skyrim or Fallout: who, where, when, and
/// the screenshot it carries.
pub fn save(src: &Src) -> Option<Doc> {
    let h = &src.head;
    let doc = src.doc("bethesda-save");
    let (game, magic) = [
        ("Skyrim", &b"TESV_SAVEGAME"[..]),
        ("Fallout 4", b"FO4_SAVEGAME"),
        ("Oblivion", b"TES4SAVEGAME"),
        ("Fallout 3 / New Vegas", b"FO3SAVEGAME"),
    ]
    .into_iter()
    .find(|(_, m)| h.starts_with(m))?;
    let mut at = magic.len();
    let doc = doc.meta("game", game);
    if game == "Fallout 3 / New Vegas" {
        let doc = doc.meta("header size", u32at(h, at)?.to_string());
        return Some(facts_only(
            lead(doc, &[game]).note("this save's header fields are not read here: only its kind is said"),
        ));
    }
    if game == "Oblivion" {
        let version = format!("{}.{}", h.get(12)?, h.get(13)?);
        at = 38;
        let number = u32at(h, at)?;
        at += 4;
        let name = bzstring(h, &mut at)?;
        let level = le(h, at, 2)?;
        at += 2;
        let place = bzstring(h, &mut at)?;
        let (days, t) = (f32at(h, at)?, get(h, at + 8, 16)?);
        let w = |i: usize| le(t, i * 2, 2).unwrap_or(0);
        let saved = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", w(0), w(1), w(3), w(4), w(5), w(6));
        at += 24;
        let (width, height) = (u32at(h, at + 4)?, u32at(h, at + 8)?);
        let doc = doc
            .meta("save version", version)
            .meta("save number", number.to_string())
            .meta("player", name.clone())
            .meta("level", level.to_string())
            .meta("location", place.clone())
            .meta("days in game", format!("{days:.1}"))
            .meta("saved", saved)
            .meta("screenshot", format!("{width}×{height}"));
        let doc = lead(doc, &[game, &name, &format!("level {level}"), &place]);
        return Some(shot(doc, screenshot(src, at as u64 + 12, width, height, 3)));
    }
    let header = u32at(h, at)? as usize;
    let body_at = at + 4 + header;
    at += 4;
    let (version, number) = (u32at(h, at)?, u32at(h, at + 4)?);
    at += 8;
    let name = wstring(h, &mut at)?;
    let level = u32at(h, at)?;
    at += 4;
    let (place, date, race) = (wstring(h, &mut at)?, wstring(h, &mut at)?, wstring(h, &mut at)?);
    let sex = le(h, at, 2)?;
    let filetime = le(h, at + 10, 8)?;
    let (width, height) = (u32at(h, at + 18)?, u32at(h, at + 22)?);
    let rgba = game == "Fallout 4" || version >= 12;
    let mut doc = doc
        .meta(
            "save version",
            format!(
                "{version}{}",
                if game == "Skyrim" { if rgba { " (Special Edition)" } else { " (original)" } } else { "" }
            ),
        )
        .meta("save number", number.to_string())
        .meta("player", name.clone())
        .meta("level", level.to_string())
        .meta("race", format!("{race}, {}", if sex == 0 { "male" } else { "female" }))
        .meta("location", place.clone())
        .meta("game date", date.clone());
    // Skyrim's date is `days.hours.minutes` of play; Fallout 4's `1d.2h.3m.…`.
    if let [d, hh, mm] = date.split('.').map(|p| p.parse::<u64>().ok()).collect::<Vec<_>>()[..]
        && let (Some(d), Some(hh), Some(mm)) = (d, hh, mm)
    {
        doc = doc.meta("play time", clock(d * 86_400 + hh * 3600 + mm * 60));
    }
    if let Some(secs) = (filetime / 10_000_000).checked_sub(11_644_473_600) {
        doc = doc.meta("saved", utc(secs as i64));
    }
    doc = doc.meta("screenshot", format!("{width}×{height}"));
    let doc = lead(doc, &[game, &name, &format!("level {level}"), &place]);
    Some(shot(doc, screenshot(src, body_at as u64, width, height, if rgba { 4 } else { 3 })))
}

/// `doc` with its screenshot, or the reason there is none.
fn shot(doc: Doc, picture: Option<Body>) -> Doc {
    match picture {
        Some(body) => doc.body(body),
        None => facts_only(doc.note("the screenshot is cut or its size is not a picture's")),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::*;

    fn sub(kind: &str, body: &[u8], width: usize) -> Vec<u8> {
        let mut b = kind.as_bytes().to_vec();
        b.extend(&(body.len() as u32).to_le_bytes()[..width]);
        b.extend_from_slice(body);
        b
    }

    #[test]
    fn a_skyrim_plugin_says_its_header_and_its_groups() {
        let mut hedr = 1.7f32.to_le_bytes().to_vec();
        hedr.extend(u32s(&[1234, 0x800]));
        let mut data = sub("HEDR", &hedr, 2);
        data.extend(sub("CNAM", b"A. Modder\0", 2));
        data.extend(sub("SNAM", b"Adds a test sword.\0", 2));
        for master in ["Skyrim.esm\0", "Update.esm\0"] {
            data.extend(sub("MAST", master.as_bytes(), 2));
            data.extend(sub("DATA", &[0; 8], 2));
        }
        let mut b = b"TES4".to_vec();
        b.extend(u32s(&[data.len() as u32, 0x201, 0, 0]));
        b.extend([44, 0, 0, 0]);
        b.extend(data);
        for (label, extra) in [("WEAP", 40usize), ("NPC_", 8)] {
            b.extend(b"GRUP");
            b.extend(u32s(&[24 + extra as u32]));
            b.extend(label.as_bytes());
            b.extend([0u8; 12]);
            b.extend(vec![1u8; extra]);
        }
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "esp");
        assert_eq!(doc.summary, "Bethesda plugin · master · 1234 records · 2 masters");
        assert_eq!(meta(&doc, "flags"), "master file (ESM), light (ESL)");
        assert_eq!(meta(&doc, "author"), "A. Modder");
        assert_eq!(meta(&doc, "description"), "Adds a test sword.");
        assert_eq!(meta(&doc, "masters"), "Skyrim.esm, Update.esm");
        assert_eq!((meta(&doc, "header version"), meta(&doc, "form version")), ("1.7".into(), "44".into()));
        assert_eq!(names(&doc), ["WEAP", "NPC_"]);
        assert!(doc.notes.is_empty(), "{:?}", doc.notes);
        cuts("a.esp", &b);
    }

    #[test]
    fn a_morrowind_plugin_counts_its_records() {
        let mut hedr = 1.3f32.to_le_bytes().to_vec();
        hedr.extend(u32s(&[1]));
        hedr.extend(field("Someone", 32));
        hedr.extend(field("A test master.", 256));
        hedr.extend(u32s(&[3]));
        let mut data = sub("HEDR", &hedr, 4);
        data.extend(sub("MAST", b"Morrowind.esm\0", 4));
        data.extend(sub("DATA", &[0; 8], 4));
        let mut b = b"TES3".to_vec();
        b.extend(u32s(&[data.len() as u32, 0, 0]));
        b.extend(data);
        for (kind, len) in [("GMST", 6u32), ("NPC_", 10), ("GMST", 2)] {
            b.extend(kind.as_bytes());
            b.extend(u32s(&[len, 0, 0]));
            b.extend(vec![0u8; len as usize]);
        }
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "esp");
        assert_eq!(doc.summary, "Bethesda plugin · master · 3 records · 1 master");
        assert_eq!((meta(&doc, "author"), meta(&doc, "family")), ("Someone".into(), "TES3 (Morrowind)".into()));
        let Body::Table { rows, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(rows, &[vec!["GMST", "2", "8 B"], vec!["NPC_", "1", "10 B"]]);
        cuts("a.esm", &b);
    }

    #[test]
    fn a_bsa_lists_folders_and_files() {
        let folders: [(&str, &[(&str, u32)]); 2] =
            [("meshes\\a", &[("one.nif", 100), ("two.nif", 0x4000_0000 | 50)]), ("textures", &[("t.dds", 7)])];
        let (mut recs, mut blocks, mut names) = (Vec::new(), Vec::new(), Vec::new());
        for (folder, files) in folders {
            recs.extend([0u8; 8]);
            recs.extend(u32s(&[files.len() as u32, 0, 0, 0]));
            blocks.push(folder.len() as u8 + 1);
            blocks.extend(folder.as_bytes());
            blocks.push(0);
            for (file, size) in files {
                blocks.extend([0u8; 8]);
                blocks.extend(u32s(&[*size, 0]));
                names.extend(file.as_bytes());
                names.push(0);
            }
        }
        let mut b = b"BSA\0".to_vec();
        b.extend(u32s(&[105, 36, 3, 2, 3, 18, names.len() as u32, 0]));
        b.extend(recs);
        b.extend(blocks);
        b.extend(names);
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "bsa");
        assert_eq!(doc.summary, "Bethesda BSA archive · Skyrim Special Edition · 3 files · 157 B");
        assert_eq!(names_of(&doc), ["meshes\\a\\one.nif", "meshes\\a\\two.nif", "textures\\t.dds"]);
        let Body::Archive { entries, .. } = &doc.body else { panic!() };
        assert_eq!(
            (entries[0].method.as_str(), entries[1].method.as_str(), entries[1].size),
            ("stored", "compressed", 50)
        );
        cuts("a.bsa", &b);

        // Morrowind: sizes and offsets, name offsets, names.
        let mut m = u32s(&[0x100, 2 * 12 + 8, 2, 5, 0, 9, 5, 0, 4]);
        m.extend(b"a.x\0b.yy\0");
        m.extend([0u8; 16 + 14]);
        let (id, doc) = view("m.bsa", &m);
        assert_eq!((id, doc.summary.as_str()), ("bsa", "Bethesda BSA archive · Morrowind · 2 files · 14 B"));
        assert_eq!(names_of(&doc), ["a.x", "b.yy"]);
        cuts("m.bsa", &m);
    }

    fn names_of(doc: &Doc) -> Vec<String> {
        names(doc)
    }

    #[test]
    fn a_ba2_lists_its_names_with_their_sizes() {
        let mut b = b"BTDX".to_vec();
        b.extend(u32s(&[1]));
        b.extend(b"GNRL");
        b.extend(u32s(&[2]));
        b.extend((24u64 + 72).to_le_bytes());
        for (packed, size) in [(0u32, 10u32), (30, 90)] {
            b.extend([0u8; 24]);
            b.extend(u32s(&[packed, size, 0xbaad_f00d]));
        }
        for name in ["Sound\\a.wav", "Meshes\\b.nif"] {
            b.extend((name.len() as u16).to_le_bytes());
            b.extend(name.as_bytes());
        }
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "ba2");
        assert_eq!(doc.summary, "Bethesda BA2 archive · general files · 2 files");
        let Body::Archive { entries, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(
            (entries[0].name.as_str(), entries[0].size, entries[0].method.as_str()),
            ("Sound\\a.wav", 10, "stored")
        );
        assert_eq!((entries[1].size, entries[1].packed, entries[1].method.as_str()), (90, 30, "zlib"));
        cuts("a.ba2", &b);
    }

    fn w(s: &str) -> Vec<u8> {
        let mut b = (s.len() as u16).to_le_bytes().to_vec();
        b.extend(s.as_bytes());
        b
    }

    #[test]
    fn a_skyrim_save_says_who_and_where_and_draws_its_screenshot() {
        let mut head = u32s(&[12, 7]);
        head.extend(w("Dova"));
        head.extend(u32s(&[31]));
        head.extend(w("Whiterun"));
        head.extend(w("002.03.15"));
        head.extend(w("NordRace"));
        head.extend(1u16.to_le_bytes());
        head.extend([0u8; 8]);
        head.extend(((1_600_000_000u64 + 11_644_473_600) * 10_000_000).to_le_bytes());
        head.extend(u32s(&[3, 2]));
        head.extend(0u16.to_le_bytes());
        let mut b = b"TESV_SAVEGAME".to_vec();
        b.extend(u32s(&[head.len() as u32]));
        b.extend(head);
        let px: Vec<u8> = (0..6u8).flat_map(|i| [i * 40, 255 - i * 40, 7, 0]).collect();
        b.extend(&px);
        b.extend([9u8; 20]);
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "bethesda-save");
        assert_eq!(doc.summary, "Bethesda save game · Skyrim · Dova · level 31 · Whiterun");
        assert_eq!(meta(&doc, "race"), "NordRace, female");
        assert_eq!(meta(&doc, "play time"), "51:15:00");
        assert_eq!(meta(&doc, "saved"), "2020-09-13 12:26:40 UTC");
        assert_eq!(meta(&doc, "save version"), "12 (Special Edition)");
        let (pw, ph, out) = pixels(&doc);
        assert_eq!((pw, ph), (6, 4));
        assert_eq!(&out[..4], [0, 255, 7, 255]);
        assert_eq!(&out[out.len() - 4..], [200, 55, 7, 255]);
        // A cut screenshot leaves the facts and says so.
        let (_, cut) = view("a.ess", &b[..b.len() - 30]);
        assert!(matches!(cut.body, Body::None) && cut.notes[0].contains("screenshot"), "{:?}", cut.notes);
        cuts("a.ess", &b);
    }

    #[test]
    fn an_oblivion_save_reads_its_header_and_rgb_screenshot() {
        let mut b = b"TES4SAVEGAME".to_vec();
        b.extend([0, 125]);
        b.extend([0u8; 16]);
        b.extend(u32s(&[0, 0, 5]));
        b.extend(b"\x05Hero\0");
        b.extend(9u16.to_le_bytes());
        b.extend(b"\x0cChorrol Inn\0");
        b.extend(12.5f32.to_le_bytes());
        b.extend(u32s(&[0]));
        for v in [2006u16, 3, 1, 20, 18, 30, 5, 0] {
            b.extend(v.to_le_bytes());
        }
        b.extend(u32s(&[8 + 12, 2, 2]));
        b.extend([255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9]);
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "bethesda-save");
        assert_eq!(doc.summary, "Bethesda save game · Oblivion · Hero · level 9 · Chorrol Inn");
        assert_eq!(meta(&doc, "saved"), "2006-03-20 18:30:05");
        let (pw, _, out) = pixels(&doc);
        assert_eq!((pw, &out[..4], &out[out.len() - 4..]), (4, &[255, 0, 0, 255][..], &[9, 9, 9, 255][..]));
        cuts("a.ess", &b);
        let (id, doc) = view("f.fos", b"FO3SAVEGAME\x30\0\0\0|rest");
        assert_eq!((id, meta(&doc, "game").as_str()), ("bethesda-save", "Fallout 3 / New Vegas"));
    }
}
