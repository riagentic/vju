//! ROM and disc patches (IPS, BPS, UPS, PPF, APS, VCDIFF) and cheat
//! lists: what a patch changes and whether it is whole, never applied.

use super::Cur;
use crate::game::{Src, ascii, get, le, table, valid};
use crate::schema::{Body, Doc, ROW_CAP};
use crate::sig::Hit;
use crate::util;

fn crc32(b: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(b);
    c.sum()
}

/// A row kept while the table has room; every record is still counted.
fn keep(rows: &mut Vec<Vec<String>>, row: impl FnOnce() -> Vec<String>) {
    if rows.len() < ROW_CAP {
        rows.push(row());
    }
}

/// `doc` with its records as a table, the cut noted.
fn tabled(doc: Doc, columns: &[&str], rows: Vec<Vec<String>>, total: usize, what: &str) -> Doc {
    let doc = if total > rows.len() {
        doc.note(format!("the first {} of {total} {what} are listed", rows.len()))
    } else {
        doc
    };
    doc.body(Body::Table { columns: columns.iter().map(|c| c.to_string()).collect(), rows, total, mono: true })
}

/// An IPS patch walked: its records, what they write, how it ends.
struct Ips {
    rows: Vec<Vec<String>>,
    records: usize,
    rle: usize,
    bytes: u64,
    /// The end of the furthest write: the least the patched file holds.
    reach: u64,
    /// The `EOF` mark was met.
    ended: bool,
    truncate: Option<u64>,
    /// Bytes after the end that are no truncation length.
    extra: usize,
}

fn ips_walk(b: &[u8]) -> Option<Ips> {
    let mut c = Cur::new(b.strip_prefix(b"PATCH")?);
    let mut p =
        Ips { rows: Vec::new(), records: 0, rle: 0, bytes: 0, reach: 0, ended: false, truncate: None, extra: 0 };
    while let Some(offset) = c.be(3) {
        if offset == 0x45_4f46 {
            p.ended = true;
            let rest = c.b.len() - c.at;
            p.truncate = if rest == 3 { c.be(3) } else { None };
            p.extra = if rest == 3 { 0 } else { rest };
            break;
        }
        let Some(size) = c.be(2) else { break };
        let (len, fill) = if size == 0 {
            let (Some(n), Some(v)) = (c.be(2), c.be(1)) else { break };
            (n, Some(v))
        } else {
            if c.take(size as usize).is_none() {
                break;
            }
            (size, None)
        };
        p.records += 1;
        p.rle += usize::from(fill.is_some());
        p.bytes += len;
        p.reach = p.reach.max(offset + len);
        keep(&mut p.rows, || {
            let kind = fill.map_or("data".to_string(), |v| format!("fill with {v:02X}"));
            vec![format!("{offset:06X}"), len.to_string(), kind]
        });
    }
    Some(p)
}

/// beat's variable-length number (BPS and UPS).
fn beat_num(c: &mut Cur) -> Option<u64> {
    let (mut data, mut shift) = (0u64, 1u64);
    loop {
        let x = c.le(1)?;
        data = data.checked_add((x & 0x7f).checked_mul(shift)?)?;
        if x & 0x80 != 0 {
            return Some(data);
        }
        shift = shift.checked_mul(128)?;
        data = data.checked_add(shift)?;
    }
}

/// VCDIFF's number: base 128, the high digits first.
fn vcd_num(c: &mut Cur) -> Option<u64> {
    let mut v = 0u64;
    for _ in 0..10 {
        let x = c.le(1)?;
        v = v.checked_mul(128)? | (x & 0x7f);
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// By signature. `PATCH` alone is a word: an IPS patch also walks as
/// records to its `EOF` (or through all of a long head).
pub(super) fn magic(head: &[u8]) -> Option<Hit> {
    match head {
        [b'P', b'A', b'T', b'C', b'H', ..] => {
            let p = ips_walk(head)?;
            ((p.ended && p.extra == 0) || (!p.ended && head.len() >= 1 << 20 && p.records > 0))
                .then_some(("ips", "IPS header and records"))
        }
        [b'B', b'P', b'S', b'1', ..] if head.len() >= 19 => Some(("bps", "BPS header")),
        [b'U', b'P', b'S', b'1', ..] if head.len() >= 18 => Some(("ups", "UPS header")),
        [b'P', b'P', b'F', b'1' | b'2' | b'3', b'0', 0..=2, ..] if head.len() >= 56 => Some(("ppf", "PPF header")),
        [b'A', b'P', b'S', b'1', b'0', 0..=1, 0, ..] if head.len() >= 61 => Some(("aps", "N64 APS header")),
        [b'A', b'P', b'S', b'1', ..] if head.len() > 12 && (head.len() - 12).is_multiple_of(0x1_0008) => {
            Some(("aps", "GBA APS header and whole blocks"))
        }
        [0xd6, 0xc3, 0xc4, 0 | b'S', 0..=7, ..] => Some(("vcdiff", "VCDIFF header")),
        _ => None,
    }
}

/// A cheat list by its first lines: RetroArch's `cheats = N`, or the
/// `cheat` blocks bsnes and Snes9x write.
pub(super) fn text(text: &str) -> Option<(Hit, bool)> {
    let retroarch = text
        .strip_prefix("cheats")
        .and_then(|rest| rest.trim_start_matches(' ').strip_prefix('='))
        .is_some_and(|v| v.trim_start_matches([' ', '"']).starts_with(|c: char| c.is_ascii_digit()));
    let blocks = text.strip_prefix("cheat").is_some_and(|rest| {
        let rest = rest.trim_start_matches('\r');
        rest.starts_with('\n') && ["name:", "description:", "code:"].iter().any(|k| rest.trim_start().starts_with(k))
    });
    (retroarch || blocks).then_some((("cht", "a cheat list's first lines"), false))
}

pub(super) fn read(id: &str, src: &Src) -> Option<Result<Doc, String>> {
    let f = match id {
        "ips" => ips,
        "bps" => bps,
        "ups" => ups,
        "ppf" => ppf,
        "aps" => aps,
        "vcdiff" => vcdiff,
        "cht" => cht,
        _ => return None,
    };
    // A patch is small; a huge one is read as far as it is in memory.
    let doc = src.doc(id);
    let doc = if src.whole() {
        doc
    } else {
        doc.note("only the file's first bytes were read: totals and checks cover those")
    };
    Some(Ok(f(src, doc).unwrap_or_else(|| src.bytes_view(src.doc(id).note("its header does not read as this format")))))
}

fn ips(src: &Src, doc: Doc) -> Option<Doc> {
    let p = ips_walk(&src.head)?;
    let mut doc = doc
        .meta("records", p.records.to_string())
        .meta("fill records", p.rle.to_string())
        .meta("bytes written", util::size(p.bytes))
        .meta("patched file is at least", util::size(p.reach));
    doc = match p.truncate {
        Some(n) => doc.meta("truncates to", util::size(n)),
        None => doc,
    };
    if !p.ended && src.whole() {
        doc = doc.note("the patch has no EOF mark: it is cut");
    } else if p.extra > 0 {
        doc = doc.note(format!("{} follow the EOF mark", util::counted(p.extra, "byte", "bytes")));
    }
    let lead = format!("{} · {} · {}", doc.summary, util::counted(p.records, "record", "records"), util::size(p.bytes));
    Some(tabled(doc.summary(lead), &["offset", "length", "kind"], p.rows, p.records, "records"))
}

/// The three CRC-32s a beat patch ends with: the source's, the target's
/// and its own — the last one checked against the bytes before it.
fn beat_crcs(doc: Doc, b: &[u8], whole: bool) -> Doc {
    let (Some(source), Some(target), Some(own)) =
        (le(b, b.len() - 12, 4), le(b, b.len() - 8, 4), le(b, b.len() - 4, 4))
    else {
        return doc;
    };
    let doc = doc.meta("source crc32", format!("{source:08x}")).meta("target crc32", format!("{target:08x}"));
    if whole {
        let ok = u64::from(crc32(&b[..b.len() - 4])) == own;
        let doc = doc.meta("patch crc32", format!("{own:08x} ({})", valid(ok)));
        if ok { doc } else { doc.note("the patch's own checksum does not match its bytes: it is damaged") }
    } else {
        doc.meta("patch crc32", format!("{own:08x} (not checked)"))
    }
}

fn bps(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    let end = b.len().checked_sub(12).filter(|end| *end >= 7)?;
    let mut c = Cur::new(&b[..end]);
    c.take(4)?;
    let (source, target) = (beat_num(&mut c)?, beat_num(&mut c)?);
    let meta_len = usize::try_from(beat_num(&mut c)?).ok()?;
    let meta = c.take(meta_len)?;
    let mut doc = doc.meta("source size", util::size(source)).meta("target size", util::size(target));
    if !meta.is_empty() {
        doc = doc.meta("metadata", util::decode(meta).0.trim());
    }
    const KINDS: [&str; 4] = ["read source", "new data", "copy from source", "copy from target"];
    let (mut rows, mut counts, mut written, mut fresh, mut ok) = (Vec::new(), [0usize; 4], 0u64, 0u64, true);
    while c.at < end {
        let Some(v) = beat_num(&mut c) else {
            ok = false;
            break;
        };
        let (kind, len) = ((v & 3) as usize, (v >> 2) + 1);
        let moved = match kind {
            1 => {
                fresh += len;
                usize::try_from(len).ok().and_then(|n| c.take(n)).map(|_| String::new())
            }
            2 | 3 => beat_num(&mut c).map(|o| format!("{}{}", if o & 1 == 1 { '-' } else { '+' }, o >> 1)),
            _ => Some(String::new()),
        };
        let Some(moved) = moved else {
            ok = false;
            break;
        };
        counts[kind] += 1;
        written = written.saturating_add(len);
        keep(&mut rows, || vec![KINDS[kind].to_string(), len.to_string(), moved]);
    }
    let total: usize = counts.iter().sum();
    doc = doc.meta("actions", total.to_string()).meta("new data", util::size(fresh));
    if src.whole() {
        let fits = ok && written == target;
        doc = doc.meta(
            "actions write",
            format!("{} ({})", util::size(written), if fits { "the target size" } else { "not the target size" }),
        );
        if !fits {
            doc = doc.note("the actions do not add up to the target size: the patch is cut or damaged");
        }
    }
    let doc = beat_crcs(doc, b, src.whole());
    let lead = format!("{} · {} → {}", doc.summary, util::size(source), util::size(target));
    Some(tabled(doc.summary(lead), &["action", "length", "moves by"], rows, total, "actions"))
}

fn ups(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    let end = b.len().checked_sub(12).filter(|end| *end >= 6)?;
    let mut c = Cur::new(&b[..end]);
    c.take(4)?;
    let (source, target) = (beat_num(&mut c)?, beat_num(&mut c)?);
    let (mut rows, mut hunks, mut changed, mut at) = (Vec::new(), 0usize, 0u64, 0u64);
    while c.at < end {
        let Some(skip) = beat_num(&mut c) else { break };
        // A hunk is the XOR of both files from here to a zero byte.
        let len = c.b[c.at..].iter().position(|x| *x == 0).unwrap_or(end - c.at);
        c.at = (c.at + len + 1).min(end);
        at = at.saturating_add(skip);
        hunks += 1;
        changed += len as u64;
        keep(&mut rows, || vec![format!("{at:08X}"), len.to_string()]);
        at = at.saturating_add(len as u64 + 1);
    }
    let doc = doc
        .meta("source size", util::size(source))
        .meta("target size", util::size(target))
        .meta("hunks", hunks.to_string())
        .meta("bytes changed", util::size(changed));
    let doc = beat_crcs(doc, b, src.whole());
    let lead = format!("{} · {} → {}", doc.summary, util::size(source), util::size(target));
    Some(tabled(doc.summary(lead), &["offset", "length"], rows, hunks, "hunks"))
}

fn ppf(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    let version = match get(b, 0, 5)? {
        b"PPF10" => 1,
        b"PPF20" => 2,
        b"PPF30" => 3,
        _ => return None,
    };
    let description = ascii(get(b, 6, 50)?);
    let mut doc = doc.meta("version", format!("PPF {version}.0")).meta("description", &description);
    let (mut at, mut undo) = (56, false);
    match version {
        2 => {
            doc = doc
                .meta("original image size", util::size(le(b, 56, 4)?))
                .meta("block check", "1024 bytes of the original image at 0x9320");
            at = 60 + 1024;
        }
        3 => {
            let h = get(b, 56, 4)?;
            let image =
                ["BIN (any full sector image)", "GI (PrimoDVD)"].get(usize::from(h[0])).copied().unwrap_or("unknown");
            undo = h[2] == 1;
            doc = doc
                .meta("image type", image)
                .meta("block check", if h[1] == 1 { "1024 bytes of the original image" } else { "none" })
                .meta("undo data", if undo { "kept" } else { "none" });
            at = 60 + if h[1] == 1 { 1024 } else { 0 };
        }
        _ => {}
    }
    // A FILE_ID.DIZ may trail the records, between its two marks.
    const BEGIN: &[u8] = b"@BEGIN_FILE_ID.DIZ";
    let diz = b.windows(BEGIN.len()).rposition(|w| w == BEGIN).filter(|p| *p >= at);
    let end = diz.unwrap_or(b.len());
    let mut c = Cur::new(&b[..end]);
    c.at = at.min(end);
    let (mut rows, mut records, mut bytes, mut cut) = (Vec::new(), 0usize, 0u64, false);
    while c.at < end {
        let (Some(offset), Some(len)) = (c.le(if version == 3 { 8 } else { 4 }), c.le(1)) else {
            cut = true;
            break;
        };
        if c.take(len as usize * if undo { 2 } else { 1 }).is_none() {
            cut = true;
            break;
        }
        records += 1;
        bytes += len;
        keep(&mut rows, || vec![format!("{offset:08X}"), len.to_string()]);
    }
    doc = doc.meta("records", records.to_string()).meta("bytes written", util::size(bytes));
    if let Some(p) = diz {
        let text = &b[p + BEGIN.len()..];
        let stop = text.windows(16).position(|w| w == b"@END_FILE_ID.DIZ").unwrap_or(text.len());
        doc = doc.meta("file_id.diz", util::decode(&text[..stop]).0.trim());
    }
    if cut && src.whole() {
        doc = doc.note("the last record runs past the file: the patch is cut");
    }
    let lead = if description.is_empty() {
        format!("{} · version {version}", doc.summary)
    } else {
        format!("{} · version {version} · {description}", doc.summary)
    };
    Some(tabled(doc.summary(lead), &["offset", "length"], rows, records, "records"))
}

fn aps(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    if get(b, 0, 5)? != b"APS10" {
        // The Game Boy Advance kind: two sizes, then 64 KB XOR blocks,
        // each with its offset and the CRC-16 of both sides.
        let (original, patched) = (le(b, 4, 4)?, le(b, 8, 4)?);
        let mut c = Cur::new(b);
        c.at = 12;
        let (mut rows, mut blocks) = (Vec::new(), 0usize);
        while let (Some(offset), Some(before), Some(after), Some(_)) = (c.le(4), c.le(2), c.le(2), c.take(0x1_0000)) {
            blocks += 1;
            keep(&mut rows, || vec![format!("{offset:08X}"), format!("{before:04x}"), format!("{after:04x}")]);
        }
        let doc = doc
            .meta("kind", "Game Boy Advance APS")
            .meta("original size", util::size(original))
            .meta("patched size", util::size(patched))
            .meta("blocks", format!("{blocks} of 64 KB"));
        let lead = format!("{} · Game Boy Advance · {} → {}", doc.summary, util::size(original), util::size(patched));
        return Some(tabled(doc.summary(lead), &["offset", "crc16 before", "crc16 after"], rows, blocks, "blocks"));
    }
    let (kind, description) = (*b.get(5)?, ascii(get(b, 7, 50)?));
    let mut doc = doc
        .meta("kind", if kind == 1 { "Nintendo 64 APS (checks the cartridge)" } else { "Nintendo 64 APS (plain)" })
        .meta("description", &description);
    let mut at = 57;
    if kind == 1 {
        let h = get(b, 57, 17)?;
        doc = doc
            .meta("image byte order", if h[0] == 0 { "byte-swapped (Doctor V64)" } else { "big-endian (Z64, CD64)" })
            .meta("cartridge id", ascii(&h[1..3]))
            .meta("country code", ascii(&h[3..4]))
            .meta("cartridge crc", crate::game::hex(&h[4..12]));
        at = 74;
    }
    doc = doc.meta("patched size", util::size(le(b, at, 4)?));
    let mut c = Cur::new(b);
    c.at = at + 4;
    let (mut rows, mut records, mut bytes) = (Vec::new(), 0usize, 0u64);
    while let (Some(offset), Some(len)) = (c.le(4), c.le(1)) {
        // A length of zero is a run: one byte, repeated.
        let (len, fill) = if len == 0 {
            let (Some(v), Some(n)) = (c.le(1), c.le(1)) else { break };
            (n, Some(v))
        } else {
            if c.take(len as usize).is_none() {
                break;
            }
            (len, None)
        };
        records += 1;
        bytes += len;
        keep(&mut rows, || {
            vec![
                format!("{offset:08X}"),
                len.to_string(),
                fill.map_or("data".to_string(), |v| format!("fill with {v:02X}")),
            ]
        });
    }
    doc = doc.meta("records", records.to_string()).meta("bytes written", util::size(bytes));
    let lead = format!("{} · Nintendo 64 · {}", doc.summary, util::counted(records, "record", "records"));
    Some(tabled(doc.summary(lead), &["offset", "length", "kind"], rows, records, "records"))
}

fn vcdiff(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    let mut c = Cur::new(b);
    if c.take(3)? != [0xd6, 0xc3, 0xc4] {
        return None;
    }
    let (version, flags) = (c.le(1)?, c.le(1)?);
    let mut doc = doc
        .meta("version", if version == 0 { "0 (RFC 3284)".to_string() } else { format!("{version} (before the RFC)") });
    if flags & 1 != 0 {
        let id = c.le(1)?;
        let name =
            [(1, "DJW (static Huffman)"), (2, "LZMA"), (16, "FGK (adaptive Huffman)")].iter().find(|(k, _)| *k == id);
        doc = doc.meta("secondary compression", name.map_or(format!("id {id}"), |(_, n)| n.to_string()));
    } else {
        doc = doc.meta("secondary compression", "none");
    }
    if flags & 2 != 0 {
        let n = usize::try_from(vcd_num(&mut c)?).ok()?;
        c.take(n)?;
        doc = doc.meta("code table", format!("its own, {}", util::size(n as u64)));
    }
    if flags & 4 != 0 {
        let n = usize::try_from(vcd_num(&mut c)?).ok()?;
        let app = util::decode(c.take(n)?).0;
        // xdelta3 writes `target/its unpacker/source/its unpacker/`.
        let parts: Vec<&str> = app.split('/').collect();
        if let [target, _, source, _, ""] = parts[..] {
            doc = doc.meta("target name", target).meta("source name", source);
        }
        doc = doc.meta("application header", app.trim());
    }
    let (mut rows, mut windows, mut target, mut reach, mut broken) = (Vec::new(), 0usize, 0u64, 0u64, false);
    while c.at < b.len() {
        let parsed = (|| {
            let win = c.le(1).filter(|w| *w < 8)?;
            let from = if win & 3 != 0 { Some((vcd_num(&mut c)?, vcd_num(&mut c)?)) } else { None };
            let delta = usize::try_from(vcd_num(&mut c)?).ok()?;
            let start = c.at;
            let len = vcd_num(&mut c)?;
            c.at = start.checked_add(delta)?;
            Some((win, from, len))
        })();
        let Some((win, from, len)) = parsed else {
            broken = true;
            break;
        };
        let cut = c.at > b.len();
        windows += 1;
        target = target.saturating_add(len);
        let copies = match from {
            Some((size, at)) => {
                if win & 1 != 0 {
                    reach = reach.max(at.saturating_add(size));
                }
                format!("{} of the {} at {at}", util::size(size), if win & 1 != 0 { "source" } else { "target" })
            }
            None => "nothing".to_string(),
        };
        keep(&mut rows, || {
            vec![windows.to_string(), len.to_string(), copies, if win & 4 != 0 { "yes" } else { "" }.to_string()]
        });
        if cut {
            broken = true;
            break;
        }
    }
    doc = doc.meta("windows", windows.to_string()).meta("target size", util::size(target));
    if reach > 0 {
        doc = doc.meta("source is at least", util::size(reach));
    }
    if broken && src.whole() {
        doc = doc.note("a window does not read or runs past the file: the patch is cut or damaged");
    }
    let lead =
        format!("{} · {} · target {}", doc.summary, util::counted(windows, "window", "windows"), util::size(target));
    Some(tabled(doc.summary(lead), &["window", "target bytes", "copies from", "adler32"], rows, windows, "windows"))
}

fn cht(src: &Src, doc: Doc) -> Option<Doc> {
    let text = util::decode(&src.head).0;
    self::text(text.trim_start())?;
    let unquote = |v: &str| v.trim().trim_matches('"').to_string();
    let mut cheats: Vec<[String; 3]> = Vec::new();
    let kind = if text.trim_start().starts_with("cheats") {
        // RetroArch: `cheatN_desc`, `cheatN_code`, `cheatN_enable` (or an
        // address and a value, for a cheat found by memory search).
        let mut fields = std::collections::HashMap::new();
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                fields.insert(k.trim().to_string(), unquote(v));
            }
        }
        let count = fields.get("cheats").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        for i in 0..count.min(ROW_CAP) {
            let get = |k: &str| fields.get(&format!("cheat{i}_{k}")).cloned().unwrap_or_default();
            let code = match (get("code"), get("address"), get("value")) {
                (code, _, _) if !code.is_empty() => code,
                (_, address, value) if !address.is_empty() => format!("address {address} = {value}"),
                _ => String::new(),
            };
            cheats.push([get("desc"), code, get("enable")]);
        }
        "RetroArch"
    } else {
        for line in text.lines() {
            let l = line.trim();
            if l == "cheat" {
                cheats.push([String::new(), String::new(), "false".into()]);
            } else if let Some(c) = cheats.last_mut() {
                match l.split_once(':') {
                    Some(("name" | "description", v)) => c[0] = unquote(v),
                    Some(("code", v)) => c[1] = unquote(v),
                    None if l == "enable" || l == "enabled" => c[2] = "true".into(),
                    _ => {}
                }
            }
            if cheats.len() > ROW_CAP {
                break;
            }
        }
        "bsnes / Snes9x"
    };
    let on = cheats.iter().filter(|c| c[2] == "true").count();
    let rows = cheats
        .into_iter()
        .enumerate()
        .map(|(i, [name, code, on])| vec![i.to_string(), name, code, if on == "true" { "yes" } else { "" }.to_string()])
        .collect::<Vec<_>>();
    let lead = format!("{} · {} · {on} enabled", doc.summary, util::counted(rows.len(), "cheat", "cheats"));
    let doc = doc.meta("written by", kind).meta("cheats", rows.len().to_string()).meta("enabled", on.to_string());
    Some(doc.summary(lead).body(table(&["#", "description", "code", "enabled"], rows)))
}
