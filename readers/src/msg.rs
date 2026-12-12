//! Outlook's own message files: `.msg` and `.oft` (a compound file of
//! MAPI properties) and TNEF (`winmail.dat`, the same properties in a
//! stream). Each opens as the message it is: who, to whom, when, its
//! body (plain, HTML, or the text of its compressed RTF) and its
//! attachments. Every offset and length comes from the file and is
//! checked.

use crate::charset;
use crate::letter::{self, Attachment, Block, Budget, Letter};
use crate::mime;
use crate::registry::Format;
use crate::schema::{Body, Doc, TEXT_CAP};
use crate::util;
use std::path::Path;

/// The most one property's bytes are read (a body, a picture).
const PROP_CAP: usize = 32 << 20;
/// How deep messages attached to messages are opened.
const NEST_CAP: usize = 4;
/// The most recipients and attachments listed.
const LIST_CAP: usize = 2000;

/// Read an Outlook message, template or TNEF file.
pub fn read(path: &Path, fmt: &Format) -> Result<Doc, String> {
    let bytes = crate::read_file(path)?;
    let mut doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    let (letter, facts) = if fmt.id == "tnef" {
        let t = tnef(&bytes).ok_or("not a TNEF stream: its signature or its first attribute is wrong")?;
        let mut l = Letter { subject: t.subject, blocks: t.blocks, attachments: t.attachments, ..Letter::default() };
        let mut facts = vec![("message class".to_string(), t.class)];
        if let Some(s) = t.sent {
            l.fields.push((
                "Date".into(),
                format!("{} (local time, zone unknown)", crate::schema::utc(s).trim_end_matches(" UTC")),
            ));
        }
        if !t.from.is_empty() {
            l.fields.insert(0, ("From".into(), t.from));
        }
        if l.blocks.is_empty() {
            l.blocks.push(Block::Note("this TNEF stream carries no text".into()));
        }
        facts.retain(|(_, v)| !v.is_empty());
        (l, facts)
    } else {
        let cfb = Cfb::open(&bytes).ok_or("not an Outlook message: no compound file is here")?;
        let mut budget = Budget::default();
        let m = message(&cfb, 0, 0, &mut budget)
            .ok_or("not an Outlook message: the compound file holds no MAPI properties")?;
        for n in m.notes {
            doc = doc.note(n);
        }
        (m.letter, m.facts)
    };
    for (k, v) in facts {
        doc = doc.meta(k, v);
    }
    if !letter.attachments.is_empty() {
        let total: u64 = letter.attachments.iter().map(|a| a.size).sum();
        doc = doc.meta(
            "attachments",
            format!("{} · {}", util::counted(letter.attachments.len(), "file", "files"), util::size(total)),
        );
    }
    let attached = letter.attachments.iter().filter(|a| !a.inline).count();
    let mut summary = crate::mail::summary_line(&letter);
    if attached > 0 {
        summary.push_str(&format!(" · {}", util::counted(attached, "attachment", "attachments")));
    }
    Ok(doc.summary(summary).body(Body::Html { html: letter::page(&letter) }))
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// A Windows FILETIME as seconds since 1970.
fn filetime(ft: u64) -> Option<i64> {
    (ft > 0).then(|| (ft / 10_000_000) as i64 - 11_644_473_600)
}

/// One directory entry of a compound file.
struct Entry {
    name: String,
    /// 1 a storage, 2 a stream, 5 the root.
    kind: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
}

/// A compound file (MS-CFB) with its directory as the tree it is: a
/// message keeps the same property names in every recipient's and
/// attachment's storage, so a flat list of streams cannot tell them apart.
struct Cfb<'a> {
    bytes: &'a [u8],
    sector: usize,
    mini_sector: usize,
    cutoff: u64,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    mini: Vec<u8>,
    entries: Vec<Entry>,
}

const END: u32 = 0xFFFF_FFFE;
const NONE: u32 = 0xFFFF_FFFF;

impl<'a> Cfb<'a> {
    fn open(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() < 512 || !bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
            return None;
        }
        let sector = 1usize.checked_shl(u32::from(u16_at(bytes, 30)?))?;
        let mini_sector = 1usize.checked_shl(u32::from(u16_at(bytes, 32)?))?;
        if !(512..=4096).contains(&sector) || !(16..=sector).contains(&mini_sector) {
            return None;
        }
        let at = |s: u32| (s as usize + 1).checked_mul(sector);
        // The DIFAT: 109 entries in the header, then sectors of its own.
        let mut fat_ids: Vec<u32> = (0..109).filter_map(|i| u32_at(bytes, 76 + i * 4)).filter(|s| *s < END).collect();
        let mut difat = u32_at(bytes, 68)?;
        for _ in 0..4096 {
            if difat >= END {
                break;
            }
            let base = at(difat)?;
            let n = sector / 4 - 1;
            fat_ids.extend((0..n).filter_map(|i| u32_at(bytes, base + i * 4)).filter(|s| *s < END));
            difat = u32_at(bytes, base + n * 4)?;
        }
        let mut fat = Vec::new();
        for id in fat_ids {
            let base = at(id)?;
            if base >= bytes.len() {
                break;
            }
            fat.extend((0..sector / 4).map(|i| u32_at(bytes, base + i * 4).unwrap_or(NONE)));
        }
        let mut cfb = Cfb {
            bytes,
            sector,
            mini_sector,
            cutoff: u64::from(u32_at(bytes, 56)?),
            fat,
            mini_fat: Vec::new(),
            mini: Vec::new(),
            entries: Vec::new(),
        };
        let dir = cfb.chain(u32_at(bytes, 48)?, 16 << 20);
        for c in dir.as_chunks::<128>().0 {
            let len = usize::from(u16::from_le_bytes([c[64], c[65]])).clamp(2, 64);
            let units: Vec<u16> =
                c[..len - 2].as_chunks::<2>().0.iter().map(|u| u16::from_le_bytes([u[0], u[1]])).collect();
            cfb.entries.push(Entry {
                name: String::from_utf16_lossy(&units),
                kind: c[66],
                left: u32_at(c, 68)?,
                right: u32_at(c, 72)?,
                child: u32_at(c, 76)?,
                start: u32_at(c, 116)?,
                size: u64_at(c, 120)?,
            });
        }
        let root = cfb.entries.first().filter(|e| e.kind == 5)?;
        let (start, size) = (root.start, root.size);
        cfb.mini = cfb.chain(start, (size as usize).min(bytes.len()));
        let mini_fat = cfb.chain(u32_at(bytes, 60)?, bytes.len());
        cfb.mini_fat = mini_fat.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        Some(cfb)
    }

    /// A chain of sectors' bytes, at most `limit`: a loop in the table
    /// ends at the file's own size.
    fn chain(&self, first: u32, limit: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut at = first;
        let mut guard = self.bytes.len() / self.sector + 2;
        while at < END && out.len() < limit && guard > 0 {
            guard -= 1;
            let Some(start) = (at as usize + 1).checked_mul(self.sector).filter(|s| *s < self.bytes.len()) else {
                break;
            };
            out.extend_from_slice(&self.bytes[start..(start + self.sector).min(self.bytes.len())]);
            at = self.fat.get(at as usize).copied().unwrap_or(END);
        }
        out.truncate(limit);
        out
    }

    /// The entries directly under the storage `dir`.
    fn children(&self, dir: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = vec![self.entries.get(dir).map_or(NONE, |e| e.child)];
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = stack.pop() {
            let Some(e) = self.entries.get(id as usize).filter(|_| seen.insert(id)) else { continue };
            out.push(id as usize);
            stack.push(e.left);
            stack.push(e.right);
        }
        out
    }

    /// A stream's bytes, at most `cap`.
    fn data(&self, id: usize, cap: usize) -> Vec<u8> {
        let Some(e) = self.entries.get(id).filter(|e| e.kind == 2) else { return Vec::new() };
        let want = usize::try_from(e.size).unwrap_or(usize::MAX).min(cap).min(self.bytes.len());
        if e.size >= self.cutoff {
            return self.chain(e.start, want);
        }
        let mut out = Vec::with_capacity(want);
        let mut at = e.start;
        let mut guard = self.mini.len() / self.mini_sector + 2;
        while at < END && out.len() < want && guard > 0 {
            guard -= 1;
            let Some(start) = (at as usize).checked_mul(self.mini_sector).filter(|s| *s < self.mini.len()) else {
                break;
            };
            out.extend_from_slice(&self.mini[start..(start + self.mini_sector).min(self.mini.len())]);
            at = self.mini_fat.get(at as usize).copied().unwrap_or(END);
        }
        out.truncate(want);
        out
    }
}

/// One storage's MAPI properties: the variable ones as streams
/// (`__substg1.0_<id><type>`), the fixed ones from its property stream.
struct Props<'c, 'a> {
    cfb: &'c Cfb<'a>,
    /// (property id, type, directory entry)
    streams: Vec<(u16, u16, usize)>,
    /// (property id, type, the value's eight bytes)
    fixed: Vec<(u16, u16, u64)>,
    kids: Vec<usize>,
}

impl<'c, 'a> Props<'c, 'a> {
    /// The properties of the storage `dir`; `header` is how many bytes
    /// its property stream spends before its entries.
    fn of(cfb: &'c Cfb<'a>, dir: usize, header: usize) -> Self {
        let kids = cfb.children(dir);
        let mut streams = Vec::new();
        let mut fixed = Vec::new();
        for id in &kids {
            let e = &cfb.entries[*id];
            if let Some(tag) = e.name.strip_prefix("__substg1.0_").filter(|t| t.len() == 8 && t.is_ascii()) {
                if let (Ok(p), Ok(t)) = (u16::from_str_radix(&tag[..4], 16), u16::from_str_radix(&tag[4..], 16)) {
                    streams.push((p, t, *id));
                }
            } else if e.name == "__properties_version1.0" {
                let b = cfb.data(*id, 1 << 20);
                for c in b.get(header..).unwrap_or_default().as_chunks::<16>().0 {
                    fixed.push((
                        u16::from_le_bytes([c[2], c[3]]),
                        u16::from_le_bytes([c[0], c[1]]),
                        u64_at(c, 8).unwrap_or(0),
                    ));
                }
            }
        }
        Self { cfb, streams, fixed, kids }
    }

    fn fixed(&self, id: u16) -> Option<u64> {
        self.fixed.iter().find(|(p, ..)| *p == id).map(|(.., v)| *v)
    }

    /// A property's bytes.
    fn bytes(&self, id: u16) -> Option<Vec<u8>> {
        self.streams.iter().find(|(p, ..)| *p == id).map(|(.., e)| self.cfb.data(*e, PROP_CAP))
    }

    /// The size of a property's stream.
    fn size(&self, id: u16) -> u64 {
        self.streams.iter().find(|(p, ..)| *p == id).map_or(0, |(.., e)| self.cfb.entries[*e].size)
    }

    /// A text property: UTF-16, or 8-bit in the message's code page.
    fn text(&self, id: u16, page: &str) -> String {
        let Some((_, t, e)) = self.streams.iter().find(|(p, t, _)| *p == id && matches!(t, 0x1f | 0x1e)) else {
            return String::new();
        };
        let b = self.cfb.data(*e, PROP_CAP);
        let s = if *t == 0x1f { charset::utf16(&b, false) } else { charset::decode(&b, page).0 };
        s.trim_end_matches('\0').to_string()
    }

    /// The storages under this one whose names start with `prefix`, in
    /// their numbered order.
    fn storages(&self, prefix: &str) -> Vec<usize> {
        let mut out: Vec<usize> = self
            .kids
            .iter()
            .copied()
            .filter(|id| self.cfb.entries[*id].kind == 1 && self.cfb.entries[*id].name.starts_with(prefix))
            .collect();
        out.sort_by(|a, b| self.cfb.entries[*a].name.cmp(&self.cfb.entries[*b].name));
        out
    }
}

/// A message read from a storage.
struct Message {
    letter: Letter,
    facts: Vec<(String, String)>,
    notes: Vec<String>,
}

/// The message in the storage `dir` (0 is the file's own).
fn message(cfb: &Cfb, dir: usize, depth: usize, budget: &mut Budget) -> Option<Message> {
    let p = Props::of(cfb, dir, if depth == 0 { 32 } else { 24 });
    if p.streams.is_empty() && p.fixed.is_empty() {
        return None;
    }
    // 8-bit text is in the message's code page.
    let page = p.fixed(0x3fde).or(p.fixed(0x3ffd)).map_or("cp1252".to_string(), |cp| charset::code_page(cp as u32));
    let s = |id: u16| p.text(id, &page);
    let mut notes = Vec::new();
    let mut l = Letter { subject: s(0x0037), ..Letter::default() };
    let person =
        |name: String, addr: String| mime::Addr { name: if name == addr { String::new() } else { name }, addr }.shown();
    // An SMTP address when the file has one; an Exchange name is no address.
    let smtp = |ids: &[u16]| ids.iter().map(|i| s(*i)).find(|a| a.contains('@')).unwrap_or_default();
    let from = person(s(0x0c1a), smtp(&[0x5d01, 0x0c1f, 0x5d02, 0x0065]));
    if !from.is_empty() {
        l.fields.push(("From".into(), from));
    }
    let mut lists: [Vec<String>; 3] = Default::default();
    let recipients = p.storages("__recip_version1.0_");
    for dir in recipients.iter().take(LIST_CAP) {
        let r = Props::of(cfb, *dir, 8);
        let t = |id: u16| r.text(id, &page);
        let addr = [0x39fe, 0x3003, 0x5ff6].iter().map(|i| t(*i)).find(|a| a.contains('@')).unwrap_or_default();
        let who = person(t(0x3001), addr);
        let kind = r.fixed(0x0c15).unwrap_or(1) as usize;
        if !who.is_empty() {
            lists[kind.clamp(1, 3) - 1].push(who);
        }
    }
    if recipients.len() > LIST_CAP {
        notes.push(format!("{} recipients: the first {LIST_CAP} are listed", recipients.len()));
    }
    for (label, list, shown) in [("To", &lists[0], 0x0e04u16), ("Cc", &lists[1], 0x0e03), ("Bcc", &lists[2], 0x0e02)] {
        // A template or a draft may keep only the line Outlook displays.
        let v = if list.is_empty() { s(shown) } else { list.join(", ") };
        if !v.is_empty() {
            l.fields.push((label.into(), v));
        }
    }
    let sent = p.fixed(0x0039).and_then(filetime);
    let delivered = p.fixed(0x0e06).and_then(filetime);
    if let Some(t) = sent.or(delivered) {
        l.fields.push(("Date".into(), crate::schema::utc(t)));
    }
    // The body: HTML, else plain text, else the text of the RTF.
    let attachments = p.storages("__attach_version1.0_");
    let cids: Vec<(String, usize)> = attachments
        .iter()
        .take(LIST_CAP)
        .filter_map(|dir| {
            let a = Props::of(cfb, *dir, 8);
            Some((a.text(0x3712, &page), *dir)).filter(|(cid, _)| !cid.is_empty())
        })
        .collect();
    let mut drawn = Vec::new();
    let mut html = match p.streams.iter().find(|(id, ..)| *id == 0x1013).map(|(_, t, _)| *t) {
        Some(0x1f | 0x1e) => Some(s(0x1013)),
        Some(_) => p.bytes(0x1013).map(|b| charset::decode(&b, &page).0),
        None => None,
    };
    let mut text = s(0x1000);
    if html.is_none()
        && let Some(raw) = p.bytes(0x1009).and_then(|b| lzfu(&b))
    {
        let (out, is_html) = rtf(&raw);
        match is_html {
            true => html = Some(out),
            false if text.trim().is_empty() => text = out,
            false => {}
        }
    }
    match html.filter(|h| !h.trim().is_empty()) {
        Some(h) => {
            let h = if h.len() > TEXT_CAP * 2 { h.chars().take(TEXT_CAP).collect() } else { h };
            let clean = letter::sanitize(&h, budget, &mut |cid| {
                let (_, dir) = cids.iter().find(|(c, _)| c == cid)?;
                drawn.push(cid.to_string());
                let a = Props::of(cfb, *dir, 8);
                (a.size(0x3701) <= Budget::default().images as u64)
                    .then(|| (a.text(0x370e, &page).to_ascii_lowercase(), a.bytes(0x3701).unwrap_or_default()))
            });
            if clean.remote > 0 {
                notes.push(format!(
                    "{} not loaded: opening them would tell the sender",
                    util::counted(clean.remote, "remote image", "remote images")
                ));
            }
            if clean.missing + clean.over_budget > 0 {
                notes.push(format!(
                    "{} not shown",
                    util::counted(clean.missing + clean.over_budget, "embedded picture", "embedded pictures")
                ));
            }
            l.blocks.push(Block::Html(clean.html));
        }
        None if !text.trim().is_empty() => {
            let (cut, was_cut) = util::cap_text(&util::lf(&text));
            if was_cut {
                notes.push(format!("the text is long: its first {} are shown", util::size(TEXT_CAP as u64)));
            }
            l.blocks.push(Block::Text(cut));
        }
        None => l.blocks.push(Block::Note("this message has no text".into())),
    }
    for dir in attachments.iter().take(LIST_CAP) {
        let a = Props::of(cfb, *dir, 8);
        let t = |id: u16| a.text(id, &page);
        let name = [0x3707, 0x3704, 0x3001].iter().map(|i| t(*i)).find(|n| !n.is_empty()).unwrap_or_default();
        let cid = t(0x3712);
        // A message attached to the message is a storage of its own.
        let embedded = a
            .kids
            .iter()
            .copied()
            .find(|id| cfb.entries[*id].kind == 1 && cfb.entries[*id].name == "__substg1.0_3701000D");
        if let Some(inner) = embedded.filter(|_| depth < NEST_CAP).and_then(|dir| message(cfb, dir, depth + 1, budget))
        {
            l.blocks.push(Block::Letter("Attached message".into(), Box::new(inner.letter)));
            continue;
        }
        let mime = t(0x370e);
        l.attachments.push(Attachment {
            name: name.rsplit(['/', '\\']).next().unwrap_or("").to_string(),
            mime: if embedded.is_some() {
                "Outlook message".into()
            } else if mime.is_empty() {
                "file".into()
            } else {
                mime
            },
            size: a.size(0x3701),
            inline: drawn.contains(&cid) || a.fixed(0x7ffe).is_some_and(|v| v & 1 == 1),
            cid,
            note: String::new(),
        });
    }
    if attachments.len() > LIST_CAP {
        notes.push(format!("{} attachments: the first {LIST_CAP} are listed", attachments.len()));
    }
    // The facts: the internet headers when the message travelled, the
    // MAPI properties' own otherwise.
    let headers = s(0x007d);
    let mut facts = Vec::new();
    if !headers.trim().is_empty() {
        let (h, _) = mime::split(headers.as_bytes());
        facts = crate::mail::facts(&h);
        // Outlook's properties are the message; the headers add the route.
        facts.retain(|(k, _)| !matches!(k.as_str(), "subject" | "from" | "to" | "cc" | "bcc"));
    }
    let mut own = vec![("subject".to_string(), l.subject.clone())];
    own.extend(l.fields.iter().filter(|(k, _)| k != "Date").map(|(k, v)| (k.to_ascii_lowercase(), v.clone())));
    if !facts.iter().any(|(k, _)| k == "date") {
        own.extend(sent.map(|t| ("sent".to_string(), crate::schema::utc(t))));
    }
    own.extend(delivered.map(|t| ("delivered".to_string(), crate::schema::utc(t))));
    own.push(("message class".into(), s(0x001a)));
    if !facts.iter().any(|(k, _)| k == "message id") {
        own.push(("message id".into(), s(0x1035)));
    }
    if !facts.iter().any(|(k, _)| k == "priority") {
        own.push((
            "priority".into(),
            match p.fixed(0x0017).map(|v| v as u32) {
                Some(2) => "high".into(),
                Some(0) => "low".into(),
                _ => String::new(),
            },
        ));
    }
    own.retain(|(_, v)| !v.trim().is_empty());
    own.extend(facts);
    Some(Message { letter: l, facts: own, notes })
}

/// What a TNEF stream holds.
pub struct Tnef {
    pub subject: String,
    pub class: String,
    pub from: String,
    /// The sender's clock when it was sent: local time, zone unsaid.
    pub sent: Option<i64>,
    pub blocks: Vec<Block>,
    pub attachments: Vec<Attachment>,
}

/// A TNEF stream (`winmail.dat`): its subject, class, body and the files
/// it wraps. `None` when the bytes are not one.
pub fn tnef(b: &[u8]) -> Option<Tnef> {
    if u32_at(b, 0)? != 0x223e_9f78 {
        return None;
    }
    let mut t = Tnef {
        subject: String::new(),
        class: String::new(),
        from: String::new(),
        sent: None,
        blocks: Vec::new(),
        attachments: Vec::new(),
    };
    let (mut html, mut text, mut page) = (None::<String>, String::new(), "cp1252".to_string());
    let cstr = |d: &[u8], page: &str| charset::decode(d.split(|c| *c == 0).next().unwrap_or(d), page).0;
    let mut at = 6;
    // level, id, length, data, checksum
    while let (Some(level), Some(id), Some(len)) = (b.get(at), u32_at(b, at + 1), u32_at(b, at + 5)) {
        let start = at + 9;
        let Some(d) = b.get(start..start.checked_add(len as usize)?) else { break };
        at = start + len as usize + 2;
        match (*level, id) {
            (1, 0x0001_8004) => t.subject = cstr(d, &page),
            (1, 0x0007_8008) => t.class = cstr(d, &page),
            (1, 0x0002_800c) => text = cstr(d, &page),
            (1, 0x0000_8000) => {
                // A name and an address, each length-prefixed in the tail.
                t.from = cstr(d.get(8..).unwrap_or_default(), &page);
            }
            (1, 0x0003_8005) => {
                let w = |i: usize| u16_at(d, i * 2).map(i64::from);
                if let (Some(y), Some(mo), Some(day), Some(h), Some(mi), Some(s)) = (w(0), w(1), w(2), w(3), w(4), w(5))
                {
                    t.sent = (1..=12).contains(&mo).then(|| mime::days(y, mo, day) * 86_400 + h * 3600 + mi * 60 + s);
                }
            }
            (1, 0x0006_9007) => {
                // The code page of the 8-bit text that follows.
                page = u32_at(d, 0).map_or(page, charset::code_page);
            }
            (1, 0x0006_9003) => {
                for (id, v) in mapi_props(d) {
                    match (id, v) {
                        (0x1013, Value::Bytes(v)) => html = Some(charset::decode(v, &page).0),
                        (0x1013, Value::Text(v)) => html = Some(v),
                        (0x1000, Value::Text(v)) if text.is_empty() => text = v,
                        (0x1009, Value::Bytes(v)) if html.is_none() => {
                            if let Some((out, is_html)) = lzfu(v).map(|raw| rtf(&raw)) {
                                if is_html {
                                    html = Some(out)
                                } else if text.is_empty() {
                                    text = out
                                }
                            }
                        }
                        (0x0037, Value::Text(v)) if t.subject.is_empty() => t.subject = v,
                        (0x0c1a, Value::Text(v)) if t.from.is_empty() => t.from = v,
                        _ => {}
                    }
                }
            }
            // A new attachment begins with its rendering data.
            (2, 0x0006_9002) if t.attachments.len() < LIST_CAP => {
                t.attachments.push(Attachment { mime: "file".into(), ..Attachment::default() })
            }
            (2, id) => {
                let Some(a) = t.attachments.last_mut() else { continue };
                match id {
                    0x0001_8010 if a.name.is_empty() => a.name = cstr(d, &page),
                    0x0006_800f => a.size = u64::from(len),
                    0x0006_9005 => {
                        for (id, v) in mapi_props(d) {
                            match (id, v) {
                                (0x3707, Value::Text(v)) => a.name = v,
                                (0x370e, Value::Text(v)) => a.mime = v,
                                (0x3712, Value::Text(v)) => a.cid = v,
                                (0x3701, Value::Bytes(v)) if a.size == 0 => a.size = v.len() as u64,
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    match html.filter(|h| !h.trim().is_empty()) {
        Some(h) => t.blocks.push(Block::Html(letter::sanitize(&h, &mut Budget::default(), &mut |_| None).html)),
        None if !text.trim().is_empty() => t.blocks.push(Block::Text(util::cap_text(&util::lf(&text)).0)),
        None => {}
    }
    Some(t)
}

/// A MAPI property's value, as far as a message's view needs it.
enum Value<'a> {
    Text(String),
    Bytes(&'a [u8]),
}

/// The text and binary properties of a TNEF MAPI block: `(id, value)`.
/// The walk reads every property's size to step over it, and stops at
/// the first it cannot size.
fn mapi_props(d: &[u8]) -> Vec<(u16, Value<'_>)> {
    let mut out = Vec::new();
    let Some(count) = u32_at(d, 0) else { return out };
    let mut at = 4usize;
    for _ in 0..count.min(4096) {
        let (Some(kind), Some(id)) = (u16_at(d, at), u16_at(d, at + 2)) else { break };
        at += 4;
        if id >= 0x8000 {
            // A named property: its set, then a number or names.
            let Some(named) = u32_at(d, at + 16) else { break };
            at += 20;
            if named == 0 {
                at += 4;
            } else {
                for _ in 0..named.min(64) {
                    let Some(len) = u32_at(d, at) else { return out };
                    at = at.saturating_add(4 + (len as usize).div_ceil(4) * 4);
                }
            }
        }
        let multi = kind & 0x1000 != 0;
        let base = kind & 0x0fff;
        let fixed = match base {
            0x02 | 0x0b => Some(4),
            0x03 | 0x04 | 0x0a => Some(4),
            0x05 | 0x06 | 0x07 | 0x14 | 0x40 => Some(8),
            0x48 => Some(16),
            0x1e | 0x1f | 0x102 | 0x0d => None,
            _ => break,
        };
        let values = match (multi, fixed) {
            (false, Some(_)) => 1,
            _ => {
                let Some(n) = u32_at(d, at) else { break };
                at += 4;
                n.min(4096)
            }
        };
        for _ in 0..values {
            match fixed {
                Some(n) => at += n,
                None => {
                    let Some(len) = u32_at(d, at).map(|l| l as usize) else { return out };
                    let Some(v) = d.get(at + 4..(at + 4).saturating_add(len)) else { return out };
                    at += 4 + len.div_ceil(4) * 4;
                    match base {
                        0x1f => {
                            out.push((id, Value::Text(charset::utf16(v, false).trim_end_matches('\0').to_string())))
                        }
                        0x1e => {
                            out.push((id, Value::Text(charset::decode(v.split(|c| *c == 0).next().unwrap_or(v), "").0)))
                        }
                        0x102 => out.push((id, Value::Bytes(v))),
                        _ => {}
                    }
                }
            }
        }
    }
    out
}

/// The text every compressed RTF's dictionary starts with (MS-OXRTFCP).
const LZFU_DICT: &[u8] = b"{\\rtf1\\ansi\\mac\\deff0\\deftab720{\\fonttbl;}{\\f0\\fnil \\froman \\fswiss \\fmodern \\fscript \\fdecor MS Sans SerifSymbolArialTimes New RomanCourier{\\colortbl\\red0\\green0\\blue0\r\n\\par \\pard\\plain\\f0\\fs20\\b\\i\\u\\tab\\tx";

/// A compressed RTF body (`PR_RTF_COMPRESSED`) as its RTF: LZFu, or
/// stored. The output never passes the size the header promises.
fn lzfu(b: &[u8]) -> Option<Vec<u8>> {
    let raw_size = (u32_at(b, 4)? as usize).min(PROP_CAP);
    let data = b.get(16..)?;
    match u32_at(b, 8)? {
        0x414c_454d => return Some(data[..data.len().min(raw_size)].to_vec()),
        0x7546_5a4c => {}
        _ => return None,
    }
    let mut dict = [0u8; 4096];
    dict[..LZFU_DICT.len()].copy_from_slice(LZFU_DICT);
    let mut w = LZFU_DICT.len();
    let mut out = Vec::with_capacity(raw_size.min(1 << 20));
    let mut at = 0;
    'run: while at < data.len() {
        let flags = data[at];
        at += 1;
        for bit in 0..8 {
            if out.len() >= raw_size {
                break 'run;
            }
            if flags >> bit & 1 == 1 {
                let (Some(hi), Some(lo)) = (data.get(at), data.get(at + 1)) else { break 'run };
                at += 2;
                let offset = usize::from(*hi) << 4 | usize::from(*lo) >> 4;
                // A reference to where the next byte goes ends the stream.
                if offset == w {
                    break 'run;
                }
                for i in 0..usize::from(*lo & 15) + 2 {
                    let c = dict[(offset + i) % 4096];
                    out.push(c);
                    dict[w] = c;
                    w = (w + 1) % 4096;
                }
            } else {
                let Some(c) = data.get(at) else { break 'run };
                at += 1;
                out.push(*c);
                dict[w] = *c;
                w = (w + 1) % 4096;
            }
        }
    }
    out.truncate(raw_size);
    Some(out)
}

/// RTF as what it says: its plain text — or, when it wraps HTML (Outlook
/// keeps an HTML message this way), that HTML — and which of the two.
/// Font, colour and style tables, pictures and objects are not text.
pub fn rtf(b: &[u8]) -> (String, bool) {
    // One group's state: whether it is skipped, and whether it is HTML markup.
    #[derive(Clone, Copy)]
    struct G {
        skip: bool,
        tag: bool,
    }
    let mut stack = vec![G { skip: false, tag: false }];
    let mut out = String::new();
    // Bytes in the document's code page, waiting to be read together.
    let mut pending: Vec<u8> = Vec::new();
    let (mut page, mut html, mut hidden, mut uc, mut star) = ("cp1252".to_string(), false, false, 1usize, false);
    let mut skip_chars = 0usize;
    let mut i = 0;
    macro_rules! flush {
        () => {
            if !pending.is_empty() {
                out.push_str(&charset::decode(&pending, &page).0);
                pending.clear();
            }
        };
    }
    while i < b.len() && out.len() < TEXT_CAP * 2 {
        let g = *stack.last().unwrap_or(&G { skip: false, tag: false });
        let shown = !g.skip && (!hidden || g.tag);
        match b[i] {
            b'{' => {
                if stack.len() < 512 {
                    stack.push(g);
                }
                i += 1;
            }
            b'}' => {
                if stack.len() > 1 {
                    stack.pop();
                }
                star = false;
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(c) = b.get(i).copied() else { break };
                if c.is_ascii_alphabetic() {
                    let start = i;
                    while i < b.len() && b[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word = std::str::from_utf8(&b[start..i]).unwrap_or("");
                    let num_start = i;
                    if b.get(i) == Some(&b'-') {
                        i += 1;
                    }
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                    let num: Option<i64> = std::str::from_utf8(&b[num_start..i]).ok().and_then(|n| n.parse().ok());
                    if b.get(i) == Some(&b' ') {
                        i += 1;
                    }
                    let top = stack.last_mut().unwrap();
                    match word {
                        "htmltag" => *top = G { skip: false, tag: true },
                        "fromhtml" => html = true,
                        "htmlrtf" => hidden = num != Some(0),
                        "ansicpg" => page = charset::code_page(num.unwrap_or(1252).max(0) as u32),
                        "uc" => uc = num.unwrap_or(1).clamp(0, 16) as usize,
                        "bin" => i = i.saturating_add(num.unwrap_or(0).max(0) as usize),
                        "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" | "object" | "header" | "footer"
                        | "headerl" | "headerr" | "footerl" | "footerr" | "themedata" | "datastore" | "listtable"
                        | "listoverridetable" | "generator" | "mhtmltag" | "xmlnstbl" | "rsidtbl" | "latentstyles"
                        | "fldinst" => top.skip = true,
                        _ if star => top.skip = true,
                        "par" | "line" | "sect" | "page" | "row" if shown => {
                            flush!();
                            out.push('\n');
                        }
                        "tab" | "cell" if shown => {
                            flush!();
                            out.push('\t');
                        }
                        "u" if shown => {
                            flush!();
                            let n = num.unwrap_or(0);
                            out.extend(char::from_u32(if n < 0 { n + 65_536 } else { n } as u32));
                            skip_chars = uc;
                        }
                        _ => {}
                    }
                    star = false;
                } else {
                    i += 1;
                    match c {
                        b'\'' => {
                            let v =
                                b.get(i..i + 2).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
                            i += 2;
                            if skip_chars > 0 {
                                skip_chars -= 1;
                            } else if let (true, Some(v)) = (shown, v) {
                                pending.push(v);
                            }
                        }
                        b'*' => star = true,
                        b'\\' | b'{' | b'}' if shown => pending.push(c),
                        b'~' if shown => {
                            flush!();
                            out.push('\u{a0}');
                        }
                        b'\n' | b'\r' if shown => {
                            flush!();
                            out.push('\n');
                        }
                        _ => {}
                    }
                }
            }
            b'\r' | b'\n' => i += 1,
            c => {
                i += 1;
                if skip_chars > 0 {
                    skip_chars -= 1;
                } else if shown {
                    pending.push(c);
                }
            }
        }
    }
    flush!();
    (out, html)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A compound file of `entries`: `(name, kind, parent, bytes)`, entry
    /// 0 the root. Every stream is in the mini stream; each storage's
    /// children hang as a chain on their right links.
    pub(crate) fn cfb(entries: &[(&str, u8, usize, Vec<u8>)]) -> Vec<u8> {
        let mut mini = Vec::new();
        let mut mini_fat: Vec<u32> = Vec::new();
        let mut dir = Vec::new();
        let mut starts = Vec::new();
        for (_, kind, _, data) in entries {
            starts.push(mini_fat.len() as u32);
            if *kind == 2 {
                let n = data.len().div_ceil(64).max(1);
                for k in 0..n {
                    mini_fat.push(if k + 1 == n { END } else { mini_fat.len() as u32 + 1 });
                }
                mini.extend_from_slice(data);
                mini.resize(mini_fat.len() * 64, 0);
            }
        }
        // Sectors: 0 the FAT, then the directory, the mini FAT, the mini stream.
        let dir_sectors = (entries.len() * 128).div_ceil(512);
        let mfat_sectors = (mini_fat.len() * 4).div_ceil(512).max(1);
        let mini_sectors = mini.len().div_ceil(512).max(1);
        let (dir_at, mfat_at, mini_at) = (1, 1 + dir_sectors, 1 + dir_sectors + mfat_sectors);
        for (i, (name, kind, _, data)) in entries.iter().enumerate() {
            let mut e = [0u8; 128];
            let units: Vec<u16> = name.encode_utf16().collect();
            for (k, u) in units.iter().enumerate() {
                e[k * 2..k * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            e[64..66].copy_from_slice(&((units.len() as u16 + 1) * 2).to_le_bytes());
            e[66] = *kind;
            let kids: Vec<usize> = (0..entries.len()).filter(|k| *k != 0 && entries[*k].2 == i && *kind != 2).collect();
            let sibling = (i + 1..entries.len()).find(|k| i != 0 && entries[*k].2 == entries[i].2);
            e[68..72].copy_from_slice(&NONE.to_le_bytes());
            e[72..76].copy_from_slice(&sibling.map_or(NONE, |s| s as u32).to_le_bytes());
            e[76..80].copy_from_slice(&kids.first().map_or(NONE, |s| *s as u32).to_le_bytes());
            let (start, size) =
                if i == 0 { (mini_at as u32, mini.len() as u64) } else { (starts[i], data.len() as u64) };
            e[116..120].copy_from_slice(&start.to_le_bytes());
            e[120..128].copy_from_slice(&size.to_le_bytes());
            dir.extend_from_slice(&e);
        }
        dir.resize(dir_sectors * 512, 0);
        let total = mini_at + mini_sectors;
        assert!(total < 128, "the test file fits one FAT sector");
        let mut fat = vec![NONE; 128];
        fat[0] = 0xFFFF_FFFD;
        for (first, n) in [(dir_at, dir_sectors), (mfat_at, mfat_sectors), (mini_at, mini_sectors)] {
            for k in 0..n {
                fat[first + k] = if k + 1 == n { END } else { (first + k + 1) as u32 };
            }
        }
        let mut out = vec![0u8; 512];
        out[..8].copy_from_slice(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
        // Version 3, little-endian, 512-byte sectors and 64-byte mini sectors.
        out[24..30].copy_from_slice(&[0x3e, 0, 3, 0, 0xfe, 0xff]);
        out[30..32].copy_from_slice(&9u16.to_le_bytes());
        out[32..34].copy_from_slice(&6u16.to_le_bytes());
        out[44..48].copy_from_slice(&1u32.to_le_bytes());
        out[48..52].copy_from_slice(&(dir_at as u32).to_le_bytes());
        out[56..60].copy_from_slice(&4096u32.to_le_bytes());
        out[60..64].copy_from_slice(&(mfat_at as u32).to_le_bytes());
        out[64..68].copy_from_slice(&(mfat_sectors as u32).to_le_bytes());
        out[68..72].copy_from_slice(&END.to_le_bytes());
        out[76..512].fill(0xff);
        out[76..80].copy_from_slice(&0u32.to_le_bytes());
        out.extend(fat.iter().flat_map(|v| v.to_le_bytes()));
        out.extend(dir);
        let mut m: Vec<u8> = mini_fat.iter().flat_map(|v| v.to_le_bytes()).collect();
        m.resize(mfat_sectors * 512, 0xff);
        out.extend(m);
        let mut m = mini;
        m.resize(mini_sectors * 512, 0);
        out.extend(m);
        out
    }

    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
    }

    /// A property stream: `header` bytes, then `(tag, value)` entries.
    fn props(header: usize, entries: &[(u32, u64)]) -> Vec<u8> {
        let mut out = vec![0u8; header];
        for (tag, v) in entries {
            out.extend(tag.to_le_bytes());
            out.extend(6u32.to_le_bytes());
            out.extend(v.to_le_bytes());
        }
        out
    }

    pub(crate) fn sample_msg() -> Vec<u8> {
        // 2026-12-04 09:30:00 UTC as a FILETIME.
        let sent = (1_796_376_600u64 + 11_644_473_600) * 10_000_000;
        cfb(&[
            ("Root Entry", 5, 0, vec![]),
            ("__properties_version1.0", 2, 0, props(32, &[(0x0039_0040, sent), (0x0017_0003, 2)])),
            ("__substg1.0_0037001F", 2, 0, wide("Budget résumé")),
            ("__substg1.0_0C1A001F", 2, 0, wide("Ada Lovelace")),
            ("__substg1.0_5D01001F", 2, 0, wide("ada@example.org")),
            ("__substg1.0_001A001F", 2, 0, wide("IPM.Note")),
            ("__substg1.0_10130102", 2, 0, b"<p>Hello <b>Bob</b></p><script>x()</script><img src=\"cid:pic1\"><img src=\"http://t.example.net/p.gif\">".to_vec()),
            ("__substg1.0_007D001F", 2, 0, wide("Received: from a.example.org by b.example.com; Fri, 4 Dec 2026 09:30:02 +0000\r\nAuthentication-Results: b.example.com; spf=pass\r\nMessage-ID: <m9@example.org>\r\n")),
            ("__recip_version1.0_#00000000", 1, 0, vec![]),
            ("__properties_version1.0", 2, 8, props(8, &[(0x0c15_0003, 1)])),
            ("__substg1.0_3001001F", 2, 8, wide("Bob")),
            ("__substg1.0_39FE001F", 2, 8, wide("bob@example.com")),
            ("__recip_version1.0_#00000001", 1, 0, vec![]),
            ("__properties_version1.0", 2, 12, props(8, &[(0x0c15_0003, 2)])),
            ("__substg1.0_3001001F", 2, 12, wide("carol@example.net")),
            ("__substg1.0_3003001F", 2, 12, wide("carol@example.net")),
            ("__attach_version1.0_#00000000", 1, 0, vec![]),
            ("__substg1.0_3707001F", 2, 16, wide("report.pdf")),
            ("__substg1.0_370E001F", 2, 16, wide("application/pdf")),
            ("__substg1.0_37010102", 2, 16, b"%PDF-1.4".to_vec()),
            ("__attach_version1.0_#00000001", 1, 0, vec![]),
            ("__substg1.0_3707001F", 2, 20, wide("pic.png")),
            ("__substg1.0_370E001F", 2, 20, wide("image/png")),
            ("__substg1.0_3712001F", 2, 20, wide("pic1")),
            ("__substg1.0_37010102", 2, 20, b"\x89PNG".to_vec()),
        ])
    }

    #[test]
    fn an_outlook_message_opens_as_a_message() {
        let p = crate::scratch::file("a.msg", sample_msg());
        let doc = crate::mail::read(&p, Some("msg")).unwrap();
        assert_eq!(doc.summary, "Budget résumé — Ada Lovelace → Bob · 2026-12-04 09:30:00 UTC · 1 attachment");
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map_or("", |m| m.v.as_str());
        assert_eq!(meta("from"), "Ada Lovelace <ada@example.org>");
        assert_eq!((meta("to"), meta("cc")), ("Bob <bob@example.com>", "carol@example.net"));
        assert_eq!(
            (meta("priority"), meta("message class"), meta("message id")),
            ("high", "IPM.Note", "<m9@example.org>")
        );
        assert_eq!(meta("authentication"), "SPF pass (as the receiving server wrote)");
        assert_eq!(meta("attachments"), "2 files · 12 B");
        let Body::Html { html } = &doc.body else { panic!("no page") };
        assert!(
            html.contains("Hello <b>Bob</b>") && !html.contains("x()") && !html.contains("t.example.net"),
            "{html}"
        );
        assert!(html.contains("data:image/png;base64,iVBORw=="), "{html}");
        assert!(html.contains("<b>report.pdf</b> <i>application/pdf · 8 B</i>"), "{html}");
        assert!(html.contains("<b>pic.png</b> <i>image/png · 4 B · inline</i>"), "{html}");
        assert!(doc.notes.iter().any(|n| n.starts_with("1 remote image not loaded")), "{:?}", doc.notes);
    }

    #[test]
    fn compressed_rtf_is_read_as_its_text_or_its_html() {
        assert_eq!(LZFU_DICT.len(), 207);
        // MS-OXRTFCP's own example: `{\rtf1\ansi\ansicpg1252\pard hello world}\r\n`.
        let example: &[u8] = &[
            0x2d, 0, 0, 0, 0x2b, 0, 0, 0, 0x4c, 0x5a, 0x46, 0x75, 0xf1, 0xc5, 0xc7, 0xa7, 0x03, 0x00, 0x0a, 0x00, 0x72,
            0x63, 0x70, 0x67, 0x31, 0x32, 0x35, 0x42, 0x32, 0x0a, 0xf3, 0x20, 0x68, 0x65, 0x6c, 0x09, 0x00, 0x20, 0x62,
            0x77, 0x05, 0xb0, 0x6c, 0x64, 0x7d, 0x0a, 0x80, 0x0f, 0xa0,
        ];
        let raw = lzfu(example).unwrap();
        assert_eq!(raw, b"{\\rtf1\\ansi\\ansicpg1252\\pard hello world}\r\n");
        assert_eq!(rtf(&raw), ("hello world".to_string(), false));
        let doc = b"{\\rtf1\\ansi\\ansicpg1251{\\fonttbl{\\f0 Arial;}}{\\*\\generator x;}caf\\'e9 \\u8364? \\{ok\\}\\par next{\\pict 0102}}";
        assert_eq!(rtf(doc).0, "cafй € {ok}\nnext");
        let wrapped = b"{\\rtf1\\ansi\\fromhtml1 {\\*\\htmltag64 <p>}\\htmlrtf {\\b \\htmlrtf0 Hi {\\*\\htmltag84 <b>}there{\\*\\htmltag92 </b>}\\htmlrtf }\\htmlrtf0 {\\*\\htmltag72 </p>}}";
        assert_eq!(rtf(wrapped), ("<p>Hi <b>there</b></p>".to_string(), true));
        assert!(lzfu(b"short").is_none());
    }

    /// One TNEF attribute.
    fn attr(level: u8, id: u32, data: &[u8]) -> Vec<u8> {
        let mut out = vec![level];
        out.extend(id.to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out.extend([0, 0]);
        out
    }

    pub(crate) fn sample_tnef() -> Vec<u8> {
        let mut b = 0x223e_9f78u32.to_le_bytes().to_vec();
        b.extend([1, 0]);
        b.extend(attr(1, 0x0007_8008, b"IPM.Microsoft Mail.Note\0"));
        b.extend(attr(1, 0x0001_8004, b"Minutes\0"));
        b.extend(attr(
            1,
            0x0003_8005,
            &[2026u16, 12, 4, 9, 30, 0, 5].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>(),
        ));
        b.extend(attr(1, 0x0002_800c, b"See the notes.\0"));
        b.extend(attr(2, 0x0006_9002, &[0; 14]));
        b.extend(attr(2, 0x0001_8010, b"NOTES~1.DOC\0"));
        b.extend(attr(2, 0x0006_800f, &[7; 300]));
        // One MAPI property: the long file name, as Unicode.
        let name = wide("notes for the board.docx\0");
        let mut mapi = 1u32.to_le_bytes().to_vec();
        mapi.extend(0x001fu16.to_le_bytes());
        mapi.extend(0x3707u16.to_le_bytes());
        mapi.extend(1u32.to_le_bytes());
        mapi.extend((name.len() as u32).to_le_bytes());
        mapi.extend(&name);
        mapi.resize(mapi.len().div_ceil(4) * 4, 0);
        b.extend(attr(2, 0x0006_9005, &mapi));
        b
    }

    #[test]
    fn a_tnef_stream_lists_what_it_wraps() {
        let p = crate::scratch::file("winmail.dat", sample_tnef());
        let doc = crate::mail::read(&p, Some("tnef")).unwrap();
        assert!(doc.summary.starts_with("Minutes"), "{}", doc.summary);
        let Body::Html { html } = &doc.body else { panic!("no page") };
        assert!(html.contains("See the notes."), "{html}");
        assert!(html.contains("<b>notes for the board.docx</b> <i>file · 300 B</i>"), "{html}");
        assert!(html.contains("2026-12-04 09:30:00 (local time, zone unknown)"), "{html}");
        assert_eq!(doc.meta.iter().find(|m| m.k == "message class").unwrap().v, "IPM.Microsoft Mail.Note");
    }

    /// Cut, looped and lying files: refused or read, never a panic.
    #[test]
    fn hostile_outlook_files_are_refused_not_run_into() {
        let good = sample_msg();
        for cut in [0, 100, 511, 512, 600, 1024, 1500, good.len() / 2] {
            let p = crate::scratch::file("cut.msg", &good[..cut]);
            _ = crate::mail::read(&p, Some("msg"));
        }
        // Every table entry pointing at itself: a loop in each chain.
        let mut looped = good.clone();
        for s in 0..40u32 {
            let at = 512 + s as usize * 4;
            looped[at..at + 4].copy_from_slice(&s.to_le_bytes());
        }
        _ = crate::mail::read(&crate::scratch::file("loop.msg", looped), Some("msg"));
        let t = sample_tnef();
        for cut in 0..t.len() {
            _ = tnef(&t[..cut]);
        }
        let mut lying = t.clone();
        lying[11..15].copy_from_slice(&u32::MAX.to_le_bytes());
        _ = tnef(&lying);
        _ = mapi_props(&[0xff; 64]);
        _ = rtf(&b"{".repeat(100_000));
        _ = rtf(b"\\bin99999999999 x\\u-1 \\'zz\\");
    }

    /// Noise: thousands of damaged copies of a good message and a good
    /// TNEF stream, bytes flipped and runs cut out. None may panic.
    #[test]
    fn damaged_copies_never_panic() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        for (good, is_msg) in [(sample_msg(), true), (sample_tnef(), false)] {
            for _ in 0..1500 {
                let mut b = good.clone();
                for _ in 0..1 + next(6) {
                    let at = next(b.len());
                    match next(3) {
                        0 => b[at] = next(256) as u8,
                        1 => b[at] = [0x00, 0xff, 0x7f, 0x80][next(4)],
                        _ => {
                            let end = (at + next(64)).min(b.len());
                            b.drain(at..end);
                        }
                    }
                    if b.is_empty() {
                        break;
                    }
                }
                if is_msg {
                    if let Some(cfb) = Cfb::open(&b) {
                        _ = message(&cfb, 0, 0, &mut Budget::default());
                    }
                } else {
                    _ = tnef(&b);
                }
            }
        }
    }
}
