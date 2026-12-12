//! What an operating system leaves behind: shortcuts, caches, folder
//! settings, compiled databases and virtual machine descriptions.

use crate::binkit::{LIST, Out, Src, filetime, flags, group, guid, le, pick, text as ctext, utf16le};
use crate::schema::Node;
use crate::sig::Hit;
use crate::util;

/// By signature: the file's first bytes (up to 1 MB), when no core
/// signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(b"?_\x03\0") {
        Some(("winhlp", "WinHelp header"))
    } else if head.starts_with(RES_HEAD) {
        Some(("winres", "the empty resource a compiled resource file opens with"))
    } else if recycled(head).is_some() {
        Some(("recyclebin", "a Recycle Bin record: its path fits the file exactly"))
    } else {
        None
    }
}

/// A closer look at what the core named `id`.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "doc" if is_thumbs(head) => Some(("thumbsdb", "an OLE2 container of thumbnail streams")),
        _ => None,
    }
}

/// A text file with no core lead: its first 64 KB, leading white space
/// trimmed. `true` marks a weak lead, one a named text format outranks.
pub fn text(_text: &str) -> Option<(Hit, bool)> {
    None
}

/// The view of a file of format `id` named `name` (lowercase): nothing
/// when the id is not this module's, or the bytes are not what it says.
pub fn read(id: &str, src: &Src, _name: &str) -> Option<Out> {
    let mut o = Out::default();
    // A reader that stops early keeps what it had read: a cut file shows
    // fewer facts, and one that is not the format at all shows none.
    let _ = match id {
        "lnk" => lnk(src.head(), &mut o),
        "thumbsdb" => thumbs(src, &mut o),
        "recyclebin" => recyclebin(src.head(), &mut o),
        "winhlp" => winhlp(src, &mut o),
        "winres" => winres(src, &mut o),
        _ => return None,
    };
    Some(o)
}

/// The ANSI or UTF-16 string at `at`, up to its NUL.
fn zstr(b: &[u8], at: usize, wide: bool) -> String {
    let s = b.get(at..).unwrap_or_default();
    if wide { utf16le(s) } else { ctext(s) }
}

const LNK_FLAGS: [(u64, &str); 16] = [
    (1 << 0, "has target id list"),
    (1 << 1, "has link info"),
    (1 << 2, "has description"),
    (1 << 3, "has relative path"),
    (1 << 4, "has working directory"),
    (1 << 5, "has arguments"),
    (1 << 6, "has icon location"),
    (1 << 7, "unicode"),
    (1 << 8, "no link info"),
    (1 << 9, "has environment path"),
    (1 << 10, "separate process"),
    (1 << 12, "has installer id"),
    (1 << 13, "run as another user"),
    (1 << 14, "has environment icon"),
    (1 << 18, "no link tracking"),
    (1 << 19, "target metadata"),
];

const FILE_ATTRS: [(u64, &str); 13] = [
    (0x1, "read-only"),
    (0x2, "hidden"),
    (0x4, "system"),
    (0x10, "directory"),
    (0x20, "archive"),
    (0x80, "normal"),
    (0x100, "temporary"),
    (0x200, "sparse"),
    (0x400, "reparse point"),
    (0x800, "compressed"),
    (0x1000, "offline"),
    (0x2000, "not indexed"),
    (0x4000, "encrypted"),
];

const DRIVES: [(u64, &str); 7] = [
    (0, "unknown drive"),
    (1, "no root directory"),
    (2, "removable drive"),
    (3, "fixed drive"),
    (4, "network drive"),
    (5, "CD-ROM"),
    (6, "RAM disk"),
];

/// The shell folders a shortcut's first id names by class id.
const SHELL_ROOTS: [(&str, &str); 7] = [
    ("20d04fe0-3aea-1069-a2d8-08002b30309d", "This PC"),
    ("208d2c60-3aea-1069-a2d7-08002b30309d", "Network"),
    ("645ff040-5081-101b-9f08-00aa002f954e", "Recycle Bin"),
    ("450d8fba-ad25-11d0-98a8-0800361b1103", "Documents"),
    ("21ec2020-3aea-1069-a2dd-08002b30309d", "Control Panel"),
    ("59031a47-3f72-44a7-89c5-5595fe6b30ee", "User folder"),
    ("871c5380-42a0-1069-a2ea-08002b30309d", "Internet Explorer"),
];

/// A shortcut's hotkey: the modifiers of its high byte, the key of its low.
fn hotkey(v: u64) -> Option<String> {
    let key = match (v & 0xff) as u8 {
        k @ (b'0'..=b'9' | b'A'..=b'Z') => (k as char).to_string(),
        k @ 0x70..=0x87 => format!("F{}", k - 0x6f),
        0x90 => "Num Lock".into(),
        0x91 => "Scroll Lock".into(),
        _ => return None,
    };
    let mods = [(0x200, "Ctrl"), (0x100, "Shift"), (0x400, "Alt")];
    let mut parts: Vec<String> = mods.iter().filter(|(m, _)| v & m != 0).map(|(_, n)| n.to_string()).collect();
    parts.push(key);
    Some(parts.join("+"))
}

/// One item of a shortcut's id list: what kind of place it is, and its
/// name where the item keeps one plainly.
fn shell_item(item: &[u8]) -> (&'static str, String) {
    let kind = item.get(2).copied().unwrap_or(0);
    match kind {
        0x1f => {
            let id = item.get(4..20).and_then(guid).unwrap_or_default();
            let name = SHELL_ROOTS.iter().find(|(g, _)| *g == id).map(|(_, n)| n.to_string());
            ("shell folder", name.unwrap_or(id))
        }
        k if k & 0x70 == 0x20 => ("drive", if k & 1 != 0 { zstr(item, 3, false) } else { String::new() }),
        k if k & 0x70 == 0x30 => {
            // The long name sits in the 0xBEEF0004 extension block, at an
            // offset that grew with each Windows version.
            let long = crate::binkit::find(item, b"\x04\x00\xef\xbe").and_then(|sig| {
                let start = sig.checked_sub(4)?;
                let at = match le(item, start + 2, 2)? {
                    0..=2 => return None,
                    3..=6 => 20,
                    7 => 38,
                    8 => 42,
                    _ => 46,
                };
                Some(zstr(item, start + at, true)).filter(|s| !s.is_empty())
            });
            let short = zstr(item, 14, k & 4 != 0);
            (if k & 1 != 0 { "folder" } else { "file" }, long.unwrap_or(short))
        }
        k if k & 0x70 == 0x40 => ("network place", zstr(item, 5, false)),
        0x61 => ("address", String::new()),
        _ => ("item", String::new()),
    }
}

/// A Windows shortcut (MS-SHLLINK): where it points — from its link
/// info, its environment block or its id list, whichever says —, how it
/// starts the target, and every part it carries.
fn lnk(b: &[u8], o: &mut Out) -> Option<()> {
    if le(b, 0, 4)? != 0x4c || b.get(4..20)? != b"\x01\x14\x02\0\0\0\0\0\xc0\0\0\0\0\0\0\x46" {
        return None;
    }
    let (fl, attrs, size, icon_index) = (le(b, 20, 4)?, le(b, 24, 4)?, le(b, 52, 4)?, le(b, 56, 4)?);
    let wide = fl & 0x80 != 0;
    let times =
        [("created", 28), ("accessed", 36), ("modified", 44)].map(|(k, at)| (k, le(b, at, 8).and_then(filetime)));
    let (show, keys) = (le(b, 60, 4)?, le(b, 64, 2)?);
    let mut at = 76usize;
    let mut nodes: Vec<Node> = Vec::new();

    // The id list: the target as the shell walks to it.
    let (mut ids, mut walked) = (Vec::new(), Vec::new());
    if fl & 1 != 0 {
        let end = at.checked_add(2)?.checked_add(le(b, at, 2)? as usize)?;
        let mut p = at + 2;
        while let Some(n) = le(b, p, 2).map(|n| n as usize).filter(|n| *n >= 2 && ids.len() < LIST) {
            let Some(item) = b.get(p..p.checked_add(n)?) else { break };
            let (kind, name) = shell_item(item);
            if matches!(kind, "drive" | "folder" | "file" | "network place") && !name.is_empty() {
                walked.push(name.trim_end_matches('\\').to_string());
            }
            ids.push((kind.to_string(), name));
            p += n;
        }
        at = end;
    }

    // The link info: the volume the target was on, and its path there.
    let (mut path, mut place) = (None, Vec::new());
    if fl & 2 != 0 {
        let info = b.get(at..)?;
        let n = le(info, 0, 4)? as usize;
        let info = &info[..n.min(info.len())];
        let (header, kinds) = (le(info, 4, 4)?, le(info, 8, 4)?);
        let off = |at: usize| le(info, at, 4).map(|v| v as usize).filter(|v| *v != 0);
        let suffix = match off(32).filter(|_| header >= 0x24) {
            Some(u) => zstr(info, u, true),
            None => off(24).map(|a| zstr(info, a, false)).unwrap_or_default(),
        };
        if kinds & 1 != 0 {
            if let Some(vol) = off(12).and_then(|v| info.get(v..)) {
                place.push(("drive type".to_string(), pick(&DRIVES, le(vol, 4, 4)?, "drive type")));
                place.push(("drive serial".to_string(), format!("{:08X}", le(vol, 8, 4)?)));
                let label = match le(vol, 12, 4)? as usize {
                    0x14 => zstr(vol, le(vol, 16, 4)? as usize, true),
                    a => zstr(vol, a, false),
                };
                if !label.is_empty() {
                    place.push(("volume label".to_string(), label));
                }
            }
            let base = match off(28).filter(|_| header >= 0x24) {
                Some(u) => zstr(info, u, true),
                None => off(16).map(|a| zstr(info, a, false)).unwrap_or_default(),
            };
            if !base.is_empty() {
                place.push(("local base path".to_string(), base.clone()));
                path = Some(format!("{base}{suffix}"));
            }
        }
        if kinds & 2 != 0
            && let Some(net) = off(20).and_then(|v| info.get(v..))
        {
            let name_at = le(net, 8, 4)? as usize;
            let share = match le(net, 20, 4).filter(|_| name_at > 0x14) {
                Some(u) => zstr(net, u as usize, true),
                None => zstr(net, name_at, false),
            };
            let device = le(net, 12, 4).filter(|d| *d != 0).map(|d| zstr(net, d as usize, false));
            if !share.is_empty() {
                place.push(("network share".to_string(), share.clone()));
                path.get_or_insert(if suffix.is_empty() { share } else { format!("{share}\\{suffix}") });
            }
            place.extend(device.filter(|d| !d.is_empty()).map(|d| ("mapped drive".to_string(), d)));
        }
        at = at.checked_add(n.max(4))?;
    }

    // The strings, each counted in characters and never terminated.
    let mut strings = Vec::new();
    for (bit, key) in
        [(4, "description"), (8, "relative path"), (16, "working directory"), (32, "arguments"), (64, "icon location")]
    {
        if fl & bit == 0 {
            continue;
        }
        let Some(count) = le(b, at, 2) else { break };
        let n = count as usize * if wide { 2 } else { 1 };
        let Some(s) = b.get(at + 2..at + 2 + n) else { break };
        let s = if wide { utf16le(s) } else { ctext(s) };
        strings.push((key.to_string(), s));
        at += 2 + n;
    }
    let string = |key: &str| strings.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());

    // The extra blocks: each its size and its signature.
    let (mut extra, mut env) = (Vec::new(), None);
    while let Some(n) = le(b, at, 4).map(|n| n as usize).filter(|n| *n >= 8 && extra.len() < 32) {
        let Some(block) = b.get(at..at.checked_add(n)?) else { break };
        // An ANSI path in 260 bytes, then the same in UTF-16.
        let both =
            |block: &[u8]| Some(zstr(block, 268, true)).filter(|s| !s.is_empty()).unwrap_or(zstr(block, 8, false));
        let (what, value) = match le(block, 4, 4)? {
            0xa000_0001 => {
                env = Some(both(block));
                ("environment path", both(block))
            }
            0xa000_0002 => ("console settings", String::new()),
            0xa000_0003 => {
                let droid = |at: usize| block.get(at..at + 16).and_then(guid).unwrap_or_default();
                extra.push(("tracker machine".to_string(), zstr(block, 16, false)));
                extra.push(("tracker volume id".to_string(), droid(32)));
                ("tracker file id", droid(48))
            }
            0xa000_0004 => ("console code page", le(block, 8, 4)?.to_string()),
            0xa000_0005 => ("special folder", format!("id {}", le(block, 8, 4)?)),
            0xa000_0006 => ("installer id", both(block)),
            0xa000_0007 => ("environment icon", both(block)),
            0xa000_0008 => ("compatibility layer", zstr(block, 8, true)),
            0xa000_0009 => ("property store", util::size(n as u64)),
            0xa000_000b => ("known folder", block.get(8..24).and_then(guid).unwrap_or_default()),
            0xa000_000c => ("id list for newer Windows", util::size(n as u64)),
            sig => ("block", format!("0x{sig:08x}, {}", util::size(n as u64))),
        };
        extra.push((what.to_string(), value));
        at += n;
    }

    // Where it points: the first of these that says.
    let target = path
        .or(env)
        .or((walked.len() > 1 || walked.first().is_some_and(|w| w.contains(':'))).then(|| walked.join("\\")))
        .or(ids.first().map(|(_, name)| name.clone()).filter(|n| !n.is_empty()))
        .or(string("relative path"));
    if let Some(t) = &target {
        o.both("target", t.clone());
    }
    for key in ["arguments", "working directory", "description"] {
        if let Some(v) = string(key).filter(|v| !v.is_empty()) {
            if key == "arguments" {
                o.lead(v.clone());
            }
            o.kv(key, v);
        }
    }
    if let Some(icon) = string("icon location").filter(|v| !v.is_empty()) {
        o.kv("icon", format!("{icon}, index {}", icon_index as u32 as i32));
    }
    o.kv("window", pick(&[(1, "normal"), (3, "maximized"), (7, "minimized")], show, "show command"));
    if let Some(k) = hotkey(keys) {
        o.kv("hotkey", k);
    }
    if size != 0 {
        o.kv("target size", util::size(size));
    }
    if attrs != 0 {
        o.kv("target attributes", flags(attrs, &FILE_ATTRS));
    }
    for (k, t) in &times {
        if let Some(t) = t {
            o.kv(&format!("target {k}"), t.clone());
        }
    }
    o.kv("flags", flags(fl, &LNK_FLAGS));

    nodes.push(Node::new(0, "target", target.unwrap_or_default()));
    for (k, t) in times {
        nodes.extend(t.map(|t| Node::new(1, k, t)));
    }
    let named_group = |nodes: &mut Vec<Node>, title: &str, rows: Vec<(String, String)>| {
        if !rows.is_empty() {
            nodes.push(Node::new(0, title, ""));
            nodes.extend(rows.into_iter().map(|(k, v)| Node::new(1, k, v)));
        }
    };
    named_group(&mut nodes, "strings", strings);
    named_group(&mut nodes, "location", place);
    group(&mut nodes, "id list", ids.len(), ids);
    named_group(&mut nodes, "extra blocks", extra);
    o.tree(nodes);
    Some(())
}

#[cfg(test)]
mod lnk_tests {
    use super::*;
    use crate::schema::Body;

    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    /// A shortcut to `C:\Program Files\App\app.exe` with an id list, link
    /// info, three strings and a tracker block.
    pub fn sample() -> Vec<u8> {
        let mut b = vec![0u8; 76];
        b[..4].copy_from_slice(&0x4cu32.to_le_bytes());
        b[4..20].copy_from_slice(b"\x01\x14\x02\0\0\0\0\0\xc0\0\0\0\0\0\0\x46");
        b[20..24].copy_from_slice(&(1u32 | 2 | 4 | 16 | 32 | 0x80).to_le_bytes());
        b[24] = 0x20;
        // 2026-12-04 09:30:00 UTC.
        b[44..52].copy_from_slice(&((1_796_376_600u64 + 11_644_473_600) * 10_000_000).to_le_bytes());
        b[52..56].copy_from_slice(&4096u32.to_le_bytes());
        b[60] = 3;
        b[64..66].copy_from_slice(&0x0646u16.to_le_bytes());
        // The id list: This PC, C:\, a folder with a long name, the file.
        let mut ids = Vec::new();
        let mut item = |body: &[u8]| {
            ids.extend_from_slice(&(body.len() as u16 + 2).to_le_bytes());
            ids.extend_from_slice(body);
        };
        let mut root = vec![0x1f, 0x50];
        root.extend_from_slice(b"\xe0\x4f\xd0\x20\xea\x3a\x69\x10\xa2\xd8\x08\x00\x2b\x30\x30\x9d");
        item(&root);
        item(b"\x2fC:\\\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0");
        let mut dir = vec![0x31, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10, 0];
        dir.extend_from_slice(b"PROGRA~1\0\0");
        // The extension block, version 9: the long name at +46.
        let mut ext = vec![0u8; 46];
        ext[2] = 9;
        ext[4..8].copy_from_slice(b"\x04\x00\xef\xbe");
        ext.extend(wide("Program Files\0"));
        dir.extend(ext);
        item(&dir);
        item(b"\x32\0\0\0\0\0\0\0\0\0\x20\0app.exe\0");
        ids.extend_from_slice(&[0, 0]);
        b.extend_from_slice(&(ids.len() as u16).to_le_bytes());
        b.extend(ids);
        // The link info: a fixed drive labelled System, the base path.
        let mut info = vec![0u8; 28];
        let vol_at = info.len();
        let mut vol = vec![0u8; 16];
        vol[4] = 3;
        vol[8..12].copy_from_slice(&0x1234_abcdu32.to_le_bytes());
        vol[12] = 16;
        vol.extend_from_slice(b"System\0");
        let n = vol.len() as u32;
        vol[..4].copy_from_slice(&n.to_le_bytes());
        info.extend(vol);
        let base_at = info.len();
        info.extend_from_slice(b"C:\\Program Files\\App\\app.exe\0");
        let suffix_at = info.len();
        info.push(0);
        for (at, v) in [(0, info.len()), (4, 28), (8, 1), (12, vol_at), (16, base_at), (24, suffix_at)] {
            info[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
        }
        b.extend(info);
        for s in ["An app", "C:\\Program Files\\App", "--fast /x"] {
            b.extend_from_slice(&(s.encode_utf16().count() as u16).to_le_bytes());
            b.extend(wide(s));
        }
        let mut tracker = vec![0u8; 96];
        tracker[..4].copy_from_slice(&96u32.to_le_bytes());
        tracker[4..8].copy_from_slice(&0xa000_0003u32.to_le_bytes());
        tracker[16..20].copy_from_slice(b"host");
        b.extend(tracker);
        b.extend_from_slice(&[0; 4]);
        b
    }

    #[test]
    fn a_shortcut_says_where_it_points_and_how_it_starts() {
        let b = sample();
        assert_eq!(crate::detect::detect_name(&b, "app.lnk").format.id, "lnk");
        let o = read("lnk", &Src::mem(&b), "app.lnk").unwrap();
        assert_eq!(o.lead, ["C:\\Program Files\\App\\app.exe", "--fast /x"]);
        assert_eq!(o.get("working directory"), Some("C:\\Program Files\\App"));
        assert_eq!((o.get("description"), o.get("window")), (Some("An app"), Some("maximized")));
        assert_eq!((o.get("hotkey"), o.get("target size")), (Some("Ctrl+Alt+F"), Some("4.0 KB")));
        assert_eq!(o.get("target modified"), Some("2026-12-04 09:30:00 UTC"));
        assert_eq!(o.get("target attributes"), Some("archive"));
        let Some(Body::Tree { nodes }) = o.body else { panic!("no tree") };
        let row = |label: &str| nodes.iter().find(|n| n.label == label).map(|n| n.value.clone());
        assert_eq!(row("volume label").as_deref(), Some("System"));
        assert_eq!(row("drive type").as_deref(), Some("fixed drive"));
        assert_eq!(row("drive serial").as_deref(), Some("1234ABCD"));
        assert_eq!(row("shell folder").as_deref(), Some("This PC"));
        assert_eq!(row("folder").as_deref(), Some("Program Files"));
        assert_eq!(row("tracker machine").as_deref(), Some("host"));
        assert_eq!(row("id list").as_deref(), Some("4"));
        // Every cut of it: fewer facts, never a panic.
        for cut in 0..b.len() {
            read("lnk", &Src::mem(&b[..cut]), "");
        }
    }

    /// With no link info the id list is the target; with neither, the
    /// environment block or the relative path is.
    #[test]
    fn a_shortcut_without_link_info_is_walked_by_its_id_list() {
        let mut b = sample();
        b[20] &= !2;
        // The link info's bytes are now read as strings: drop them.
        let ids = 78 + u16::from_le_bytes([b[76], b[77]]) as usize;
        let info = u32::from_le_bytes(b[ids..ids + 4].try_into().unwrap()) as usize;
        b.drain(ids..ids + info);
        let o = read("lnk", &Src::mem(&b), "").unwrap();
        assert_eq!(o.lead[0], "C:\\Program Files\\app.exe");
        assert!(read("lnk", &Src::mem(b"not a shortcut"), "").unwrap().meta.is_empty());
        assert_eq!(hotkey(0x0170).as_deref(), Some("Shift+F1"));
        assert_eq!(hotkey(0), None);
    }
}

/// The most rows one table of this module keeps; its true count is said.
const ROWS: usize = 2000;

/// `at` rounded up to a multiple of four.
fn align4(at: usize) -> usize {
    at.saturating_add(3) & !3
}

/// The UTF-16 string at `at` and the bytes it takes, its NUL included.
fn wstr(b: &[u8], at: usize) -> Option<(String, usize)> {
    let s = b.get(at..)?;
    let units = s.as_chunks::<2>().0.iter().take(4096).position(|c| *c == [0, 0])?;
    Some((utf16le(s), 2 * (units + 1)))
}

/// Whether the bytes hold `s` as UTF-16, the way an OLE2 directory or a
/// resource names things.
fn has_wide(b: &[u8], s: &str) -> bool {
    let w: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
    crate::binkit::find(b, &w).is_some()
}

/// An OLE2 file that is a thumbnail cache: a `Catalog` stream (Windows
/// XP) or `256_<hash>` streams (Vista and later), and no document's.
fn is_thumbs(head: &[u8]) -> bool {
    (has_wide(head, "Catalog\0") || has_wide(head, "256_"))
        && !["WordDocument", "Workbook", "PowerPoint Document", "Book\0"].iter().any(|s| has_wide(head, s))
}

/// What picture a thumbnail stream holds behind its small header.
fn picture(b: &[u8]) -> String {
    let head = &b[..b.len().min(64)];
    for (sig, what) in [(&b"\xff\xd8\xff"[..], "JPEG"), (b"\x89PNG", "PNG"), (b"BM", "bitmap")] {
        if let Some(at) = crate::binkit::find(head, sig) {
            return format!("{what} at +{at}");
        }
    }
    String::new()
}

/// A `Thumbs.db`: the catalog that names each thumbnail's file and when
/// it changed, and every thumbnail stream with what it holds. No picture
/// is decoded.
fn thumbs(src: &Src, o: &mut Out) -> Option<()> {
    let bytes = src.upto(0, crate::binkit::READ_CAP);
    let ole = crate::ole::Ole::open(&bytes)?;
    if src.size() > bytes.len() as u64 {
        o.note(format!("the first {} of the cache were read", util::size(bytes.len() as u64)));
    }
    // The catalog: id, time and original name; the stream of id 12 is
    // named `21`, its digits reversed.
    let mut names = std::collections::HashMap::new();
    if let Some(cat) = ole.streams().iter().any(|s| s.name == "Catalog").then(|| ole.stream("Catalog")).flatten() {
        o.kv("catalog version", le(&cat, 2, 2)?.to_string());
        let (w, h) = (le(&cat, 8, 4)?, le(&cat, 12, 4)?);
        if w != 0 && h != 0 {
            o.kv("thumbnail size", format!("{w} × {h}"));
        }
        let mut at = le(&cat, 0, 2)? as usize;
        while let (Some(n), Some(id)) = (le(&cat, at, 4).map(|n| n as usize).filter(|n| *n >= 20), le(&cat, at + 4, 4))
        {
            let Some(entry) = cat.get(at..at.saturating_add(n)) else { break };
            let stream: String = id.to_string().chars().rev().collect();
            names.insert(stream, (utf16le(&entry[16..]), le(entry, 8, 8).and_then(filetime).unwrap_or_default()));
            at += n;
            if names.len() >= 100_000 {
                break;
            }
        }
        o.kv("catalog entries", names.len().to_string());
    }
    let thumbs: Vec<_> = ole.streams().iter().filter(|s| s.name != "Catalog").collect();
    let rows: Vec<Vec<String>> = thumbs
        .iter()
        .take(ROWS)
        .map(|s| {
            let (file, when) = names.get(&s.name).cloned().unwrap_or_default();
            let holds = ole.stream(&s.name).map(|b| picture(&b)).unwrap_or_default();
            vec![s.name.clone(), file, when, util::size(s.size), holds]
        })
        .collect();
    o.both("thumbnails", util::counted(thumbs.len(), "thumbnail", "thumbnails"));
    o.table(&["stream", "original file", "modified", "size", "holds"], rows, thumbs.len());
    Some(())
}

/// A Recycle Bin index (`$I…`): the deleted file's size, when it went
/// and where it was. Version 1 is 544 bytes with a fixed path field;
/// version 2 counts its path — either way the path fits the file exactly.
fn recycled(b: &[u8]) -> Option<(u64, String, String)> {
    let (version, size, when) = (le(b, 0, 8)?, le(b, 8, 8)?, filetime(le(b, 16, 8)?)?);
    let path = match version {
        1 if b.len() == 544 => utf16le(&b[24..]),
        2 if b.len() as u64 == 28 + 2 * le(b, 24, 4)? => utf16le(&b[28..]),
        _ => return None,
    };
    let p = path.as_bytes();
    let rooted = p.len() >= 3 && (p[0].is_ascii_alphabetic() && &p[1..3] == b":\\" || p.starts_with(b"\\\\"));
    rooted.then_some((size, when, path))
}

fn recyclebin(b: &[u8], o: &mut Out) -> Option<()> {
    let (size, when, path) = recycled(b)?;
    o.both("original path", path);
    o.kv("original size", util::size(size));
    o.kv("deleted", when);
    o.kv(
        "format",
        if le(b, 0, 8)? == 1 { "version 1 (Windows Vista to 8.1)" } else { "version 2 (Windows 10 and later)" },
    );
    Some(())
}

/// A WinHelp file: its internal directory — a B+ tree of file names —
/// walked leaf by leaf, and what `|SYSTEM` says of the help itself.
fn winhlp(src: &Src, o: &mut Out) -> Option<()> {
    let h = src.at(0, 16)?;
    if le(&h, 0, 4)? != 0x0003_5f3f {
        return None;
    }
    let dir = le(&h, 4, 4)?;
    let tree = src.at(dir.checked_add(9)?, 38)?;
    if le(&tree, 0, 2)? != 0x293b {
        return None;
    }
    let (page, root, pages, levels) = (le(&tree, 4, 2)?, le(&tree, 26, 2)?, le(&tree, 30, 2)?, le(&tree, 32, 2)?);
    let total = le(&tree, 34, 4)? as usize;
    let page_at = |n: u64| src.at(dir + 47 + n.checked_mul(page)?, usize::try_from(page).ok().filter(|p| *p >= 8)?);
    // Down the first child of each index level, then along the leaves.
    let mut n = root;
    for _ in 1..levels.min(16) {
        n = le(&page_at(n)?, 4, 2)?;
    }
    let (mut files, mut rows) = (0usize, Vec::new());
    for _ in 0..pages.min(4096) {
        let Some(leaf) = page_at(n) else { break };
        let mut at = 8usize;
        for _ in 0..le(&leaf, 2, 2)? {
            let Some(len) = leaf.get(at..).and_then(|s| s.iter().position(|c| *c == 0)) else { break };
            let (name, Some(off)) = (ctext(&leaf[at..at + len]), le(&leaf, at + len + 1, 4)) else { break };
            at += len + 5;
            files += 1;
            let used = src.at(off, 9).and_then(|fh| le(&fh, 4, 4)).unwrap_or(0);
            match name.as_str() {
                "|SYSTEM" => _ = system(&src.upto(off + 9, used.min(1 << 16) as usize), o),
                "|TTLBTREE" => {
                    if let Some(n) = src.at(off + 9, 38).and_then(|t| le(&t, 34, 4)) {
                        o.kv("titled topics", n.to_string());
                    }
                }
                _ => {}
            }
            if rows.len() < ROWS {
                rows.push(vec![name, format!("0x{off:x}"), util::size(used)]);
            }
        }
        n = le(&leaf, 6, 2)?;
        if n == 0xffff {
            break;
        }
    }
    o.kv("internal files", files.max(total).to_string());
    o.table(&["internal file", "offset", "size"], rows, files.max(total));
    Some(())
}

/// A help file's `|SYSTEM`: which compiler made it and when, then its
/// title, copyright and the like as tagged records (one bare title,
/// before Windows 3.1).
fn system(b: &[u8], o: &mut Out) -> Option<()> {
    if le(b, 0, 2)? != 0x036c {
        return None;
    }
    let (minor, made, fl) = (le(b, 2, 2)?, le(b, 6, 4)?, le(b, 10, 2)?);
    let lead = |o: &mut Out, title: String| {
        if !title.is_empty() {
            o.both("title", title);
        }
    };
    if minor <= 16 {
        lead(o, ctext(b.get(12..)?));
    }
    let mut at = 12usize;
    while let (true, Some(kind), Some(n)) = (minor > 16, le(b, at, 2), le(b, at + 2, 2)) {
        let Some(data) = b.get(at + 4..at + 4 + n as usize) else { break };
        match kind {
            1 => lead(o, ctext(data)),
            2 => o.kv("copyright", ctext(data)),
            6 => o.kv("window", ctext(data.get(..10).unwrap_or(data))),
            8 => o.kv("citation", ctext(data)),
            9 => o.kv("language id", format!("0x{:04x}", le(data, 8, 2).or(le(data, 0, 2)).unwrap_or(0))),
            10 => o.kv("contents file", ctext(data)),
            _ => {}
        }
        at += 4 + n as usize;
    }
    let compilers = [(15, "HC30 (Windows 3.0)"), (21, "HC31 (Windows 3.1)"), (27, "HCW 4 (Windows 95)"), (33, "HCW 4")];
    o.kv("compiler", pick(&compilers, minor, "format"));
    o.kv("generated", crate::binkit::unix_time(made).unwrap_or_else(|| "not said".into()));
    let packed = [(0, "none"), (4, "LZ77, 4 KB topic blocks"), (8, "LZ77, 2 KB topic blocks")];
    o.kv("compression", pick(&packed, fl, "flags"));
    Some(())
}

const RES_TYPES: [(u64, &str); 21] = [
    (1, "CURSOR"),
    (2, "BITMAP"),
    (3, "ICON"),
    (4, "MENU"),
    (5, "DIALOG"),
    (6, "STRING"),
    (7, "FONTDIR"),
    (8, "FONT"),
    (9, "ACCELERATOR"),
    (10, "RCDATA"),
    (11, "MESSAGETABLE"),
    (12, "GROUP_CURSOR"),
    (14, "GROUP_ICON"),
    (16, "VERSION"),
    (17, "DLGINCLUDE"),
    (19, "PLUGPLAY"),
    (20, "VXD"),
    (21, "ANICURSOR"),
    (22, "ANIICON"),
    (23, "HTML"),
    (24, "MANIFEST"),
];

const LANGS: [(u64, &str); 17] = [
    (0, "neutral"),
    (0x0404, "Chinese (Traditional)"),
    (0x0407, "German"),
    (0x0409, "English (US)"),
    (0x040a, "Spanish"),
    (0x040c, "French"),
    (0x0410, "Italian"),
    (0x0411, "Japanese"),
    (0x0412, "Korean"),
    (0x0413, "Dutch"),
    (0x0415, "Polish"),
    (0x0416, "Portuguese (Brazil)"),
    (0x0419, "Russian"),
    (0x041d, "Swedish"),
    (0x0804, "Chinese (Simplified)"),
    (0x0809, "English (UK)"),
    (0x0c0a, "Spanish (modern)"),
];

/// The empty resource every 32-bit `.res` opens with.
const RES_HEAD: &[u8] = b"\0\0\0\0\x20\0\0\0\xff\xff\0\0\xff\xff\0\0";

/// A resource's type or name: a number behind `FFFF`, else a string.
fn res_id(b: &[u8], at: usize) -> Option<(Result<u64, String>, usize)> {
    if le(b, at, 2)? == 0xffff {
        return Some((Ok(le(b, at + 2, 2)?), at + 4));
    }
    let (s, used) = wstr(b, at)?;
    Some((Err(s), at + used))
}

/// What a version resource says: the fixed file and product versions,
/// then every string of its `StringFileInfo` (CompanyName, ProductName…)
/// under the file's own keys.
pub fn version_info(b: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    version_node(b, 0, 0, &mut out);
    out
}

fn version_node(b: &[u8], at: usize, depth: usize, out: &mut Vec<(String, String)>) -> Option<()> {
    let end = at.checked_add(le(b, at, 2)? as usize)?.min(b.len());
    let (key, used) = wstr(b, at + 6)?;
    let value = align4(at + 6 + used);
    let mut child = match depth {
        0 => {
            let n = le(b, at + 2, 2)? as usize;
            if n >= 24 && le(b, value, 4) == Some(0xfeef_04bd) {
                for (k, at) in [("file version", value + 8), ("product version", value + 16)] {
                    let (ms, ls) = (le(b, at, 4)?, le(b, at + 4, 4)?);
                    out.push((k.into(), format!("{}.{}.{}.{}", ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff)));
                }
            }
            align4(value + n)
        }
        1 if key != "StringFileInfo" => return None,
        1 | 2 => value,
        _ => {
            out.push((key, wstr(b, value).map(|(s, _)| s).unwrap_or_default()));
            return Some(());
        }
    };
    for _ in 0..64 {
        let Some(n) = le(b, child, 2).map(|n| n as usize).filter(|n| *n >= 6 && child + 6 <= end) else { break };
        version_node(b, child, depth + 1, out);
        child = align4(child + n);
    }
    Some(())
}

/// A compiled resource file: every resource's type, name, language and
/// size, and what its version resource and manifest say.
fn winres(src: &Src, o: &mut Out) -> Option<()> {
    let b = src.upto(0, crate::binkit::READ_CAP);
    if !b.starts_with(RES_HEAD) {
        return None;
    }
    let (mut at, mut total, mut rows, mut kinds) = (0usize, 0usize, Vec::new(), Vec::<(String, usize)>::new());
    while let (Some(size), Some(header)) = (le(&b, at, 4), le(&b, at + 4, 4).filter(|h| *h >= 16)) {
        let data = at.checked_add(header as usize)?;
        let next = align4(data.checked_add(size as usize)?);
        let ((kind, name_at), true) = (res_id(&b, at + 8)?, next <= align4(b.len())) else { break };
        let (name, fixed) = res_id(&b, name_at)?;
        let lang = le(&b, align4(fixed) + 6, 2)?;
        at = next;
        if kind == Ok(0) && size == 0 {
            continue;
        }
        let body = b.get(data..data + size as usize).unwrap_or_default();
        match kind {
            Ok(16) => {
                for (k, v) in version_info(body).into_iter().filter(|(_, v)| !v.is_empty()) {
                    if k == "ProductName" || k == "FileDescription" && o.lead.is_empty() {
                        o.lead(v.clone());
                    }
                    o.kv(&k, v);
                }
            }
            Ok(24) => {
                let xml = String::from_utf8_lossy(&body[..body.len().min(1 << 16)]).into_owned();
                let tags = tags(&xml);
                let attr = |tag: &str, a: &str| tags.iter().find(|t| t.name == tag).and_then(|t| t.attr(a));
                if let Some(name) = attr("assemblyIdentity", "name") {
                    o.kv("manifest identity", format!("{name} {}", attr("assemblyIdentity", "version").unwrap_or("")));
                }
                if let Some(level) = attr("requestedExecutionLevel", "level") {
                    o.kv("manifest execution level", level);
                }
            }
            _ => {}
        }
        let kind = kind.map_or_else(|s| s, |n| pick(&RES_TYPES, n, "type"));
        match kinds.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, n)) => *n += 1,
            None => kinds.push((kind.clone(), 1)),
        }
        total += 1;
        if rows.len() < ROWS {
            let name = name.map_or_else(|s| s, |n| format!("#{n}"));
            rows.push(vec![kind, name, pick(&LANGS, lang, "language"), util::size(size)]);
        }
    }
    o.lead(util::counted(total, "resource", "resources"));
    let said = |(k, n): &(String, usize)| if *n == 1 { k.clone() } else { format!("{k} × {n}") };
    o.kv("resources", kinds.iter().map(said).collect::<Vec<_>>().join(", "));
    if src.size() > b.len() as u64 {
        o.note(format!("the first {} of the file were walked", util::size(b.len() as u64)));
    }
    o.table(&["type", "name", "language", "size"], rows, total);
    Some(())
}

/// One XML tag as the tolerant scanner sees it: its name and attributes
/// without their namespace prefixes.
pub(crate) struct Tag {
    pub(crate) name: String,
    attrs: Vec<(String, String)>,
}

impl Tag {
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// The five XML entities, undone.
fn unescape(s: &str) -> String {
    ["&lt;", "&gt;", "&quot;", "&apos;", "&amp;"]
        .iter()
        .zip(["<", ">", "\"", "'", "&"])
        .fold(s.to_string(), |s, (e, c)| s.replace(e, c))
}

/// Every opening tag of an XML text, in order — at most 20 000. No
/// well-formedness is asked: a cut or odd document yields the tags it has.
pub(crate) fn tags(xml: &str) -> Vec<Tag> {
    let local = |s: &str| s.rsplit(':').next().unwrap_or(s).to_string();
    let (mut out, mut rest) = (Vec::new(), xml);
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        // A comment, a declaration and a processing instruction say nothing.
        if let Some(r) = rest.strip_prefix("!--") {
            rest = r.find("-->").map_or("", |end| &r[end + 3..]);
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let (inner, after) = (&rest[..end], &rest[end + 1..]);
        rest = after;
        if inner.starts_with(['?', '!']) {
            continue;
        }
        if inner.starts_with('/') {
            continue;
        }
        let inner = inner.trim_end_matches('/');
        let (name, mut tail) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
        let mut attrs = Vec::new();
        while let Some((key, value)) = tail.split_once('=') {
            let value = value.trim_start();
            let Some(quote) = value.chars().next().filter(|q| matches!(q, '"' | '\'')) else { break };
            let Some((v, more)) = value[1..].split_once(quote) else { break };
            attrs.push((local(key.trim()), unescape(v)));
            tail = more;
        }
        out.push(Tag { name: local(name), attrs });
        if out.len() >= 20_000 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod windows_tests {
    use super::*;
    use crate::detect::detect_name;
    use crate::schema::Body;

    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn table(o: &Out) -> (&[Vec<String>], usize) {
        match &o.body {
            Some(Body::Table { rows, total, .. }) => (rows, *total),
            other => panic!("no table: {other:?}"),
        }
    }

    /// A compound file of one 512-byte sector per stream: the directory
    /// in sector 1, the FAT in sector 0, each stream 4096 bytes or more
    /// (so none is a mini stream).
    fn ole(streams: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut b = vec![0u8; 512];
        b[..8].copy_from_slice(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
        for (at, v) in [(26, 3u16), (28, 0xfffe), (30, 9), (32, 6)] {
            b[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        for (at, v) in [(44, 1u32), (48, 1), (56, 4096), (60, 0xffff_fffe), (68, 0xffff_fffe), (76, 0)] {
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        b[80..512].fill(0xff);
        let mut fat = vec![0xffff_fffdu32, 0xffff_fffe];
        let mut dir = Vec::new();
        let mut entry = |name: &str, kind: u8, start: u32, size: u32, child: u32, right: u32| {
            let mut e = vec![0u8; 128];
            let w = wide(name);
            e[..w.len()].copy_from_slice(&w);
            e[64..66].copy_from_slice(&(w.len() as u16 + 2).to_le_bytes());
            e[66] = kind;
            e[67] = 1;
            for (at, v) in [(68, 0xffff_ffffu32), (72, right), (76, child), (116, start), (120, size)] {
                e[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
            dir.extend(e);
        };
        entry("Root Entry", 5, 0xffff_fffe, 0, 1, 0xffff_ffff);
        let mut data = Vec::new();
        for (i, (name, bytes)) in streams.iter().enumerate() {
            let sectors = bytes.len().div_ceil(512).max(8);
            let start = fat.len() as u32;
            for s in 0..sectors {
                fat.push(if s + 1 == sectors { 0xffff_fffe } else { start + s as u32 + 1 });
            }
            let right = if i + 1 < streams.len() { i as u32 + 2 } else { 0xffff_ffff };
            entry(name, 2, start, (sectors * 512) as u32, 0xffff_ffff, right);
            data.extend_from_slice(bytes);
            data.resize(data.len().next_multiple_of(512).max(data.len() - bytes.len() + sectors * 512), 0);
        }
        assert!(fat.len() <= 128 && dir.len() <= 512, "the sample fits one FAT and one directory sector");
        fat.resize(128, 0xffff_ffff);
        dir.resize(512, 0);
        b.extend(fat.iter().flat_map(|v| v.to_le_bytes()));
        b.extend(dir);
        b.extend(data);
        b
    }

    #[test]
    fn a_thumbnail_cache_names_each_thumbnail_s_file() {
        let mut cat = vec![16, 0, 7, 0, 1, 0, 0, 0, 96, 0, 0, 0, 96, 0, 0, 0];
        let name = wide("photo.jpg\0");
        cat.extend_from_slice(&(16 + name.len() as u32 + 4).to_le_bytes());
        cat.extend_from_slice(&12u32.to_le_bytes());
        cat.extend_from_slice(&((1_796_376_600u64 + 11_644_473_600) * 10_000_000).to_le_bytes());
        cat.extend(name);
        cat.extend_from_slice(&[0; 4]);
        let mut thumb = vec![12, 0, 0, 0, 1, 0, 0, 0, 9, 0, 0, 0];
        thumb.extend_from_slice(b"\xff\xd8\xff\xe0 jpeg");
        let b = ole(&[("21", thumb), ("Catalog", cat)]);
        assert_eq!(detect_name(&b, "Thumbs.db").format.id, "thumbsdb");
        assert_eq!(detect_name(&b, "unnamed").format.id, "thumbsdb", "by its streams");
        let o = read("thumbsdb", &Src::mem(&b), "thumbs.db").unwrap();
        assert_eq!(o.lead, ["1 thumbnail"]);
        assert_eq!((o.get("catalog version"), o.get("thumbnail size")), (Some("7"), Some("96 × 96")));
        let (rows, total) = table(&o);
        assert_eq!(total, 1);
        assert_eq!(rows[0], ["21", "photo.jpg", "2026-12-04 09:30:00 UTC", "4.0 KB", "JPEG at +12"]);
        for cut in (0..b.len()).step_by(7) {
            read("thumbsdb", &Src::mem(&b[..cut]), "");
        }
        // A Word document is no thumbnail cache, whatever else it holds.
        let doc = ole(&[("WordDocument", vec![0; 8]), ("Catalog", vec![0; 8])]);
        assert_ne!(detect_name(&doc, "unnamed").format.id, "thumbsdb");
    }

    #[test]
    fn a_recycle_bin_record_says_what_was_deleted_and_from_where() {
        let path = wide("C:\\Users\\user\\notes.txt\0");
        let mut v2 = Vec::new();
        v2.extend_from_slice(&2u64.to_le_bytes());
        v2.extend_from_slice(&4096u64.to_le_bytes());
        v2.extend_from_slice(&((1_796_376_600u64 + 11_644_473_600) * 10_000_000).to_le_bytes());
        v2.extend_from_slice(&(path.len() as u32 / 2).to_le_bytes());
        v2.extend(&path);
        assert_eq!(detect_name(&v2, "$IABC123.txt").format.id, "recyclebin");
        let o = read("recyclebin", &Src::mem(&v2), "").unwrap();
        assert_eq!(o.lead, ["C:\\Users\\user\\notes.txt"]);
        assert_eq!((o.get("original size"), o.get("deleted")), (Some("4.0 KB"), Some("2026-12-04 09:30:00 UTC")));
        let mut v1 = v2[..24].to_vec();
        v1[0] = 1;
        v1.extend(&path);
        v1.resize(544, 0);
        assert_eq!(detect_name(&v1, "$I1").format.id, "recyclebin");
        assert!(read("recyclebin", &Src::mem(&v1), "").unwrap().get("format").unwrap().starts_with("version 1"));
        // A path that does not fit the file, or no path at all, is refused.
        v2.push(0);
        assert_ne!(detect_name(&v2, "$I1").format.id, "recyclebin");
        assert!(read("recyclebin", &Src::mem(&v2), "").unwrap().meta.is_empty());
        v1[24] = b'x';
        v1[26] = b'y';
        assert!(recycled(&v1).is_none());
    }

    /// A help file of two internal files in one leaf page: `|SYSTEM`
    /// (Windows 3.1 records) and `|TTLBTREE` (three titled topics).
    fn hlp() -> Vec<u8> {
        let mut system = vec![0x6c, 0x03, 21, 0, 1, 0];
        system.extend_from_slice(&1_796_376_600u32.to_le_bytes());
        system.extend_from_slice(&4u16.to_le_bytes());
        for (kind, s) in [(1u16, &b"Sample Help\0"[..]), (2, b"(c) Example\0")] {
            system.extend_from_slice(&kind.to_le_bytes());
            system.extend_from_slice(&(s.len() as u16).to_le_bytes());
            system.extend_from_slice(s);
        }
        let mut titles = vec![0u8; 38];
        titles[34] = 3;
        let mut b = vec![0u8; 16];
        b[..4].copy_from_slice(&0x0003_5f3fu32.to_le_bytes());
        let mut offsets = Vec::new();
        for body in [&system, &titles] {
            offsets.push(b.len() as u32);
            b.extend_from_slice(&(body.len() as u32 + 9).to_le_bytes());
            b.extend_from_slice(&(body.len() as u32).to_le_bytes());
            b.push(0);
            b.extend_from_slice(body);
        }
        let dir = b.len() as u32;
        b[4..8].copy_from_slice(&dir.to_le_bytes());
        b.extend_from_slice(&[0; 9]);
        let mut tree = vec![0u8; 38];
        for (at, v) in [(0, 0x293bu16), (4, 64), (26, 0), (30, 1), (32, 1), (34, 2)] {
            tree[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        b.extend(tree);
        let mut leaf = vec![0, 0, 2, 0, 0xff, 0xff, 0xff, 0xff];
        for (name, off) in [(&b"|SYSTEM\0"[..], offsets[0]), (b"|TTLBTREE\0", offsets[1])] {
            leaf.extend_from_slice(name);
            leaf.extend_from_slice(&off.to_le_bytes());
        }
        leaf.resize(64, 0);
        b.extend(leaf);
        b
    }

    #[test]
    fn a_help_file_says_its_title_and_lists_its_internal_files() {
        let b = hlp();
        assert_eq!(detect_name(&b, "app.hlp").format.id, "winhlp");
        assert_eq!(detect_name(&b, "unnamed").format.id, "winhlp");
        let o = read("winhlp", &Src::mem(&b), "").unwrap();
        assert_eq!(o.lead, ["Sample Help"]);
        assert_eq!((o.get("copyright"), o.get("compiler")), (Some("(c) Example"), Some("HC31 (Windows 3.1)")));
        assert_eq!(o.get("generated"), Some("2026-12-04 09:30:00 UTC"));
        assert_eq!(o.get("compression"), Some("LZ77, 4 KB topic blocks"));
        assert_eq!((o.get("titled topics"), o.get("internal files")), (Some("3"), Some("2")));
        let (rows, total) = table(&o);
        assert_eq!((rows[0][0].as_str(), rows[1][0].as_str(), total), ("|SYSTEM", "|TTLBTREE", 2));
        assert_eq!(rows[1][2], "38 B");
        for cut in 0..b.len() {
            read("winhlp", &Src::mem(&b[..cut]), "");
        }
    }

    /// One node of a version resource: its key, its value, its children.
    fn node(key: &str, value: &[u8], text: bool, children: &[Vec<u8>]) -> Vec<u8> {
        let mut b = vec![0u8; 6];
        b[2..4].copy_from_slice(&(if text { value.len() / 2 } else { value.len() } as u16).to_le_bytes());
        b[4] = text as u8;
        b.extend(wide(key));
        b.extend_from_slice(&[0, 0]);
        b.resize(align4(b.len()), 0);
        b.extend_from_slice(value);
        for c in children {
            b.resize(align4(b.len()), 0);
            b.extend_from_slice(c);
        }
        let n = b.len() as u16;
        b[..2].copy_from_slice(&n.to_le_bytes());
        b
    }

    pub fn version() -> Vec<u8> {
        let mut fixed = vec![0u8; 52];
        for (at, v) in [(0, 0xfeef_04bdu32), (8, 0x0001_0002), (12, 0x0003_0004), (16, 0x0001_0002)] {
            fixed[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        let strings = [("CompanyName", "Example Corp"), ("ProductName", "Sample"), ("FileVersion", "1.2.3.4")]
            .map(|(k, v)| node(k, &wide(&format!("{v}\0")), true, &[]));
        let table = node("040904b0", &[], true, &strings);
        let info = node("StringFileInfo", &[], true, &[table]);
        let var = node("VarFileInfo", &[], true, &[node("Translation", &[9, 4, 0xb0, 4], false, &[])]);
        node("VS_VERSION_INFO", &fixed, false, &[var, info])
    }

    fn res() -> Vec<u8> {
        let mut b = RES_HEAD.to_vec();
        b.resize(32, 0);
        let mut put = |kind: u16, name: &str, lang: u16, data: &[u8]| {
            let mut h = vec![0u8; 8];
            h.extend_from_slice(&[0xff, 0xff]);
            h.extend_from_slice(&kind.to_le_bytes());
            h.extend(wide(name));
            h.extend_from_slice(&[0, 0]);
            h.resize(align4(h.len()), 0);
            h.extend_from_slice(&[0; 6]);
            h.extend_from_slice(&lang.to_le_bytes());
            h.extend_from_slice(&[0; 8]);
            let n = h.len() as u32;
            h[..4].copy_from_slice(&(data.len() as u32).to_le_bytes());
            h[4..8].copy_from_slice(&n.to_le_bytes());
            b.extend(h);
            b.extend_from_slice(data);
            b.resize(align4(b.len()), 0);
        };
        put(3, "APPICON", 0x409, &[0; 10]);
        put(16, "V", 0x409, &version());
        let manifest = br#"<?xml version="1.0"?><assembly><assemblyIdentity version="1.0.0.0" name="Example.App"/>
            <!-- asks nothing --><requestedExecutionLevel level='asInvoker'/></assembly>"#;
        put(24, "M", 0, manifest);
        b
    }

    #[test]
    fn a_resource_file_lists_its_resources_and_reads_its_version() {
        let b = res();
        assert_eq!(detect_name(&b, "app.res").format.id, "winres");
        let o = read("winres", &Src::mem(&b), "").unwrap();
        assert_eq!(o.lead, ["Sample", "3 resources"]);
        assert_eq!((o.get("CompanyName"), o.get("file version")), (Some("Example Corp"), Some("1.2.3.4")));
        assert_eq!(o.get("manifest identity"), Some("Example.App 1.0.0.0"));
        assert_eq!(o.get("manifest execution level"), Some("asInvoker"));
        assert_eq!(o.get("resources"), Some("ICON, VERSION, MANIFEST"));
        let (rows, total) = table(&o);
        assert_eq!(total, 3);
        assert_eq!(rows[0], ["ICON", "APPICON", "English (US)", "10 B"]);
        assert_eq!(rows[2][2], "neutral");
        for cut in 0..b.len() {
            read("winres", &Src::mem(&b[..cut]), "");
            version_info(&b[..cut]);
        }
    }

    #[test]
    fn the_tag_scanner_reads_what_a_cut_or_odd_document_has() {
        let t = tags("<a:Root x='1'><!-- <no> --><b k=\"v &amp; w\">text &lt;here&gt;</b><c/><d>cut");
        let seen: Vec<_> = t.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(seen, ["Root", "b", "c", "d"]);
        assert_eq!((t[0].attr("x"), t[1].attr("k"), t[1].attr("no")), (Some("1"), Some("v & w"), None));
        assert!(tags("<<<>>> </ <a b=c> <").len() <= 2);
    }
}
