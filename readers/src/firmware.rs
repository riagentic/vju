//! Firmware and boot images: what a flasher, a bootloader or a kernel
//! reads of them. Every reader is a pure function over a bounded source;
//! no offset, count or length a file claims is trusted.

use crate::binkit::{Out, Src, be, hex_block, strz, text as cstr};
use crate::schema::{Body, Node};
use crate::sig::Hit;
use crate::util;
use std::borrow::Cow;

/// By signature: the file's first bytes (up to 1 MB), when no core
/// signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if fdt_header(head).is_some() {
        // A FIT image is a device tree that carries images.
        let fit = fdt_walk(&Src::mem(head)).is_some_and(|t| t.node(0, "images").is_some());
        return Some(if fit { ("fitimage", "a device tree with /images") } else { ("dtb", "device tree header") });
    }
    crate::fwimg::magic(head)
}

/// A closer look at what the core named `id`.
pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead: its first 64 KB, leading white space
/// trimmed. `true` marks a weak lead, one a named text format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    // The first lines, each whole: a tiny file's last line is whole too,
    // and a long file has far more than eight.
    let lines: Vec<&[u8]> = text.lines().map(|l| l.trim().as_bytes()).filter(|l| !l.is_empty()).take(8).collect();
    let first = *lines.first()?;
    let all = |ok: &dyn Fn(&[u8]) -> bool| lines.iter().all(|l| ok(l));
    let hit = match first[0] {
        b':' if all(&|l| ihex_rec(l).is_some_and(|r| r.3)) && (lines.len() > 1 || first == b":00000001FF") => {
            ("ihex", "Intel HEX records with valid checksums")
        }
        b'S' if lines.len() > 1 && all(&|l| srec_rec(l).is_some_and(|r| r.3)) => {
            ("srec", "S-records with valid checksums")
        }
        b'@' if lines.len() > 1 && titxt_addr(first).is_some() && titxt_bytes(lines[1]).is_some() => {
            let rest = |l: &[u8]| titxt_addr(l).is_some() || titxt_bytes(l).is_some() || l == b"q";
            if !all(&rest) {
                return None;
            }
            ("titxt", "TI-TXT address and byte lines")
        }
        _ => return None,
    };
    Some((hit, false))
}

/// The view of a file of format `id` named `name` (lowercase): nothing
/// when the id is not this module's, or the bytes are not what it says.
pub fn read(id: &str, src: &Src, _name: &str) -> Option<Out> {
    match id {
        "ihex" => ihex(src),
        "srec" => srec(src),
        "titxt" => titxt(src),
        "dtb" => dtb(src),
        "fitimage" => fit(src),
        _ => crate::fwimg::read(id, src),
    }
}

// ---- memory images written as text: Intel HEX, S-record, TI-TXT ---------

/// The most of a text image read: its counts past this are of what was read.
const TEXT_LIMIT: u64 = 64 << 20;
/// The most decoded bytes kept for the hexdump.
const KEEP: u64 = 4 << 20;
/// The most segments shown, and the hexdump rows of each.
const SEGS: usize = 64;
const SEG_ROWS: usize = 32;

/// Each line of a text file, trimmed, read in bounded pieces: `true`
/// when the file went on past [`TEXT_LIMIT`]. A line no record has
/// (longer than 4 KB) is handed over cut, and fails as a record.
fn each_line(src: &Src, mut each: impl FnMut(&[u8])) -> bool {
    let (mut off, mut carry) = (0u64, Vec::new());
    while off < src.size().min(TEXT_LIMIT) {
        let piece = src.upto(off, 1 << 20);
        if piece.is_empty() {
            break;
        }
        off += piece.len() as u64;
        for part in piece.split_inclusive(|c| *c == b'\n') {
            if carry.len() < 4096 {
                carry.extend_from_slice(&part[..part.len().min(4096)]);
            }
            if part.ends_with(b"\n") {
                each(carry.trim_ascii());
                carry.clear();
            }
        }
    }
    if !carry.is_empty() {
        each(carry.trim_ascii());
    }
    off < src.size()
}

/// Hex digit pairs as bytes.
fn unhex(s: &[u8]) -> Option<Vec<u8>> {
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    if !s.len().is_multiple_of(2) {
        return None;
    }
    s.chunks(2).map(|p| Some(digit(p[0])? << 4 | digit(p[1])?)).collect()
}

/// One Intel HEX record: its type, 16-bit address, data, and whether its
/// checksum holds.
fn ihex_rec(line: &[u8]) -> Option<(u8, u16, Vec<u8>, bool)> {
    let b = unhex(line.strip_prefix(b":")?)?;
    let n = usize::from(*b.first()?);
    if b.len() != n + 5 {
        return None;
    }
    let ok = b.iter().fold(0u8, |s, c| s.wrapping_add(*c)) == 0;
    Some((b[3], u16::from_be_bytes([b[1], b[2]]), b[4..4 + n].to_vec(), ok))
}

/// One S-record: its type digit, address, data, and whether its checksum
/// holds.
fn srec_rec(line: &[u8]) -> Option<(u8, u64, Vec<u8>, bool)> {
    let l = line.strip_prefix(b"S")?;
    let kind = l.first()?.checked_sub(b'0')?;
    let width = match kind {
        0 | 1 | 5 | 9 => 2,
        2 | 6 | 8 => 3,
        3 | 7 => 4,
        _ => return None,
    };
    let b = unhex(&l[1..])?;
    let n = usize::from(*b.first()?);
    if b.len() != n + 1 || n < width + 1 {
        return None;
    }
    let ok = b.iter().fold(0u8, |s, c| s.wrapping_add(*c)) == 0xff;
    Some((kind, be(&b, 1, width)?, b[1 + width..n].to_vec(), ok))
}

/// A TI-TXT section line: `@` and its address in hex.
fn titxt_addr(line: &[u8]) -> Option<u64> {
    let digits = std::str::from_utf8(line.strip_prefix(b"@")?).ok()?;
    (1..=8).contains(&digits.len()).then(|| u64::from_str_radix(digits, 16).ok())?
}

/// A TI-TXT data line: two-digit hex bytes with spaces between.
fn titxt_bytes(line: &[u8]) -> Option<Vec<u8>> {
    let bytes: Option<Vec<u8>> = line
        .split(|c| *c == b' ')
        .filter(|t| !t.is_empty())
        .map(|t| unhex(t).filter(|b| b.len() == 1).map(|b| b[0]))
        .collect();
    bytes.filter(|b| !b.is_empty() && b.len() <= 64)
}

/// The memory a firmware file fills: its contiguous runs in file order,
/// their bytes kept up to [`KEEP`], and the true counts past it.
#[derive(Default)]
struct Image {
    segs: Vec<(u64, Vec<u8>)>,
    /// Contiguous runs, bytes of data, and bytes kept of them.
    runs: usize,
    bytes: u64,
    kept: u64,
    /// The lowest address and the end of the highest.
    lo: u64,
    hi: u64,
    /// Where the next byte must land to continue the last run.
    next: Option<u64>,
}

impl Image {
    fn put(&mut self, addr: u64, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let end = addr.saturating_add(data.len() as u64);
        (self.lo, self.hi) = if self.bytes == 0 { (addr, end) } else { (self.lo.min(addr), self.hi.max(end)) };
        self.bytes += data.len() as u64;
        let joined = self.next == Some(addr);
        self.runs += usize::from(!joined);
        self.next = Some(end);
        if self.kept >= KEEP {
            return;
        }
        let take = &data[..(data.len() as u64).min(KEEP - self.kept) as usize];
        let full = self.segs.len() >= 4096;
        match self.segs.last_mut() {
            Some((_, seg)) if joined => seg.extend_from_slice(take),
            // A file of thousands of scattered bytes: no more is kept.
            _ if full => return self.kept = KEEP,
            _ => self.segs.push((addr, take.to_vec())),
        }
        self.kept += take.len() as u64;
    }

    /// The image as the view's facts and its body: one hexdump block per
    /// segment, at the addresses the bytes are loaded to.
    fn show(self, o: &mut Out) {
        if self.bytes == 0 {
            o.kv("data", "none");
            return;
        }
        let range = format!("0x{:08x}–0x{:08x}", self.lo, self.hi - 1);
        o.kv("data", util::size(self.bytes));
        o.kv("address range", range.clone());
        o.kv("segments", self.runs.to_string());
        o.lead(format!("{} at {range}", util::size(self.bytes)));
        if self.runs > 1 {
            o.lead(format!("{} segments", self.runs));
        }
        let mut lines = Vec::new();
        for (addr, seg) in self.segs.iter().take(SEGS) {
            let title =
                format!("0x{addr:08x}–0x{:08x} · {}", addr + seg.len() as u64 - 1, util::size(seg.len() as u64));
            hex_block(&mut lines, &title, seg, *addr, SEG_ROWS);
        }
        if self.runs > SEGS {
            o.note(format!("the first {SEGS} of {} segments are shown", self.runs));
        }
        if self.kept < self.bytes {
            o.note(format!("the first {} of the data were decoded for the dump", util::size(self.kept)));
        }
        o.body = Some(Body::Hex { lines, start: self.lo, total: self.bytes });
    }
}

/// What every text image says after its walk: the records read, the bad
/// ones, and whether the walk stopped before the file did.
fn tally(o: &mut Out, records: usize, kinds: &[(&str, usize)], bad: usize, stray: usize, cut: bool) {
    o.kv("records", records.to_string());
    let kinds: Vec<String> = kinds.iter().filter(|(_, n)| *n > 0).map(|(k, n)| format!("{k} {n}")).collect();
    o.kv("record types", kinds.join(", "));
    o.kv("checksum errors", bad.to_string());
    if stray > 0 {
        o.kv("lines that are no record", stray.to_string());
    }
    if cut {
        o.note(format!("only the first {} were read: the counts are of those", util::size(TEXT_LIMIT)));
    }
}

/// Records whose checksum does not hold are one of the first facts.
fn bad_sums(o: &mut Out, bad: usize) {
    if bad > 0 {
        o.lead(util::counted(bad, "checksum error", "checksum errors"));
    }
}

/// Intel HEX: every record checked, the address records followed, the
/// data laid out where it loads.
fn ihex(src: &Src) -> Option<Out> {
    const KINDS: [&str; 6] = [
        "data",
        "end of file",
        "extended segment address",
        "start segment address",
        "extended linear address",
        "start linear address",
    ];
    let (mut img, mut o) = (Image::default(), Out::default());
    let (mut base, mut records, mut bad, mut stray, mut first) = (0u64, 0usize, 0usize, 0usize, None);
    let (mut kinds, mut start, mut ended) = ([0usize; 6], None, false);
    let cut = each_line(src, |line| {
        if line.is_empty() {
            return;
        }
        let rec = ihex_rec(line);
        first.get_or_insert(rec.is_some());
        let Some((kind, addr, data, ok)) = rec else { return stray += 1 };
        records += 1;
        bad += usize::from(!ok);
        if let Some(n) = kinds.get_mut(usize::from(kind)) {
            *n += 1;
        }
        let word = be(&data, 0, data.len().min(4)).unwrap_or(0);
        match kind {
            0 => img.put(base + u64::from(addr), &data),
            1 => ended = true,
            2 => base = word << 4,
            4 => base = word << 16,
            3 => start = Some(format!("{:04x}:{:04x} (CS:IP)", word >> 16, word & 0xffff)),
            5 => start = Some(format!("0x{word:08x}")),
            _ => {}
        }
    });
    // A file whose first line is no record is not Intel HEX at all.
    if first != Some(true) {
        return None;
    }
    let named: Vec<(&str, usize)> = KINDS.iter().copied().zip(kinds).collect();
    tally(&mut o, records, &named, bad, stray, cut);
    if let Some(start) = start {
        o.kv("start address", start);
    }
    if !ended && !cut {
        o.note("it has no end-of-file record: it may be cut");
    }
    img.show(&mut o);
    bad_sums(&mut o, bad);
    Some(o)
}

/// Motorola S-records: the header's text, the data in its 16, 24 or
/// 32-bit addresses, the start address of the terminating record.
fn srec(src: &Src) -> Option<Out> {
    let (mut img, mut o) = (Image::default(), Out::default());
    let (mut records, mut bad, mut stray, mut first) = (0usize, 0usize, 0usize, None);
    let (mut kinds, mut header, mut start) = ([0usize; 10], None, None);
    let cut = each_line(src, |line| {
        if line.is_empty() {
            return;
        }
        let rec = srec_rec(line);
        first.get_or_insert(rec.is_some());
        let Some((kind, addr, data, ok)) = rec else { return stray += 1 };
        records += 1;
        bad += usize::from(!ok);
        kinds[usize::from(kind)] += 1;
        match kind {
            0 => header = Some(cstr(&data)),
            1..=3 => img.put(addr, &data),
            7..=9 => start = Some(addr),
            _ => {}
        }
    });
    if first != Some(true) {
        return None;
    }
    let width = match kinds {
        k if k[3] > 0 => "32-bit addresses (S3)",
        k if k[2] > 0 => "24-bit addresses (S2)",
        _ => "16-bit addresses (S1)",
    };
    o.kv("addressing", width);
    if let Some(h) = header.filter(|h| !h.is_empty()) {
        o.kv("header", h);
    }
    let named = [
        ("header", kinds[0]),
        ("data", kinds[1] + kinds[2] + kinds[3]),
        ("count", kinds[5] + kinds[6]),
        ("start address", kinds[7] + kinds[8] + kinds[9]),
    ];
    tally(&mut o, records, &named, bad, stray, cut);
    if let Some(start) = start {
        o.kv("start address", format!("0x{start:08x}"));
    }
    img.show(&mut o);
    bad_sums(&mut o, bad);
    Some(o)
}

/// TI-TXT: `@address` sections of hex bytes, ended by `q`.
fn titxt(src: &Src) -> Option<Out> {
    let (mut img, mut o) = (Image::default(), Out::default());
    let (mut at, mut sections, mut stray, mut first, mut ended) = (None, 0usize, 0usize, None, false);
    let cut = each_line(src, |line| {
        if line.is_empty() || ended {
            return;
        }
        let addr = titxt_addr(line);
        first.get_or_insert(addr.is_some());
        match (addr, at, titxt_bytes(line)) {
            (Some(a), ..) => {
                at = Some(a);
                sections += 1;
            }
            (_, Some(a), Some(data)) => {
                img.put(a, &data);
                at = Some(a + data.len() as u64);
            }
            _ if line == b"q" => ended = true,
            _ => stray += 1,
        }
    });
    if first != Some(true) || img.bytes == 0 {
        return None;
    }
    o.kv("sections", sections.to_string());
    if stray > 0 {
        o.kv("lines that are no record", stray.to_string());
    }
    if cut {
        o.note(format!("only the first {} were read: the counts are of those", util::size(TEXT_LIMIT)));
    } else if !ended {
        o.note("it has no closing q line: it may be cut");
    }
    img.show(&mut o);
    Some(o)
}

// ---- shared -------------------------------------------------------------

/// A window over a source: small reads at rising offsets cost one read of
/// the file per 64 KB, not one each.
struct Win<'s, 'a> {
    src: &'s Src<'a>,
    base: u64,
    buf: Cow<'a, [u8]>,
}

impl<'s, 'a> Win<'s, 'a> {
    fn new(src: &'s Src<'a>) -> Self {
        Self { src, base: 0, buf: Cow::Borrowed(src.head()) }
    }

    /// Exactly the `n` bytes at `off`, or nothing.
    fn get(&mut self, off: u64, n: usize) -> Option<&[u8]> {
        let end = off.checked_add(n as u64)?;
        if off < self.base || end > self.base + self.buf.len() as u64 {
            self.buf = self.src.upto(off, n.max(64 << 10));
            self.base = off;
        }
        let at = usize::try_from(off.checked_sub(self.base)?).ok()?;
        self.buf.get(at..at.checked_add(n)?)
    }

    fn be(&mut self, off: u64, n: usize) -> Option<u64> {
        be(self.get(off, n)?, 0, n)
    }
}

// ---- device trees: DTB, overlays and FIT images -------------------------

/// The most rows of a device tree kept, and tokens walked for them.
const FDT_ROWS: usize = 5000;
const FDT_TOKENS: usize = 1 << 20;

/// A flattened device tree's header, when it is one: total size, the
/// structure, strings and reservation offsets, version, boot CPU, and the
/// sizes of the strings and the structure.
fn fdt_header(b: &[u8]) -> Option<[u64; 8]> {
    let n = |i: usize| be(b, 4 * i, 4);
    let (total, st, strings, version, last) = (n(1)?, n(2)?, n(3)?, n(5)?, n(6)?);
    let sane = n(0)? == 0xd00d_feed && (1..=17).contains(&version) && last <= version && total >= 40;
    (sane && st < total && strings <= total).then_some(())?;
    Some([total, st, strings, n(4)?, version, n(7)?, n(8)?, n(9)?])
}

/// A device tree as rows: each node and property at its depth, with the
/// property's length (`u64::MAX` marks a node), and the true counts.
#[derive(Default)]
struct Fdt {
    rows: Vec<(Node, u64)>,
    nodes: usize,
    props: usize,
    /// The walk reached the tree's end token.
    whole: bool,
}

impl Fdt {
    /// The value of property `name` of the node at row `at`, unquoted.
    fn prop(&self, at: usize, name: &str) -> Option<&str> {
        self.children(at)
            .find(|(_, (n, len))| *len != u64::MAX && n.label == name)
            .map(|(_, (n, _))| n.value.trim_matches('"'))
    }

    /// The rows one level under the node at row `at`.
    fn children(&self, at: usize) -> impl Iterator<Item = (usize, &(Node, u64))> {
        let depth = self.rows[at].0.depth;
        let under = self.rows.iter().enumerate().skip(at + 1).take_while(move |(_, (n, _))| n.depth > depth);
        under.filter(move |(_, (n, _))| n.depth == depth + 1)
    }

    /// The row of the child node `name` of the node at row `at`.
    fn node(&self, at: usize, name: &str) -> Option<usize> {
        self.children(at).find(|(_, (n, len))| *len == u64::MAX && n.label == name).map(|(i, _)| i)
    }
}

/// A property's value as a device tree source writes it: strings as
/// strings, whole cells as `<0x…>`, anything else as bytes; a long value
/// is its first bytes and its size.
fn fdt_value(name: &str, head: &[u8], len: u64) -> String {
    let bytes = |b: &[u8]| b.iter().map(|c| format!("{c:02x}")).collect::<Vec<_>>().join(" ");
    if len > head.len() as u64 {
        return format!("[{} …] · {}", bytes(&head[..head.len().min(16)]), util::size(len));
    }
    let texty = head.last() == Some(&0)
        && head[0] != 0
        && head.iter().all(|c| *c == 0 || (0x20..0x7f).contains(c))
        && !head.windows(2).any(|w| w == [0, 0]);
    if texty {
        let parts = head[..head.len() - 1].split(|c| *c == 0);
        return parts.map(|s| format!("\"{}\"", String::from_utf8_lossy(s))).collect::<Vec<_>>().join(", ");
    }
    if head.is_empty() {
        return String::new();
    }
    if !head.len().is_multiple_of(4) {
        let more = if head.len() > 32 { " …" } else { "" };
        return format!("[{}{more}]", bytes(&head[..head.len().min(32)]));
    }
    let cells: Vec<u64> = head.chunks(4).map(|c| be(c, 0, 4).unwrap_or(0)).collect();
    let shown: Vec<String> = cells.iter().take(16).map(|c| format!("0x{c:x}")).collect();
    let more = if cells.len() > 16 { format!(" … ({} cells)", cells.len()) } else { String::new() };
    // A FIT's timestamp is a date.
    let date = (name == "timestamp" && cells.len() == 1).then(|| crate::binkit::unix_time(cells[0])).flatten();
    format!("<{}{more}>{}", shown.join(" "), date.map(|d| format!(" ({d})")).unwrap_or_default())
}

/// Walk a device tree's structure block token by token: no recursion, a
/// bounded count of tokens, and of a long value only its first bytes —
/// a FIT's megabytes of kernel are skipped, never loaded.
fn fdt_walk(src: &Src) -> Option<Fdt> {
    let [total, st, strings, _, version, _, strings_len, st_len] = fdt_header(src.head())?;
    let strings_len = if version >= 3 { strings_len } else { total - strings };
    let table = src.upto(strings, strings_len.min(1 << 20) as usize);
    let end = if version >= 17 { st.checked_add(st_len)? } else { total }.min(src.size());
    let (mut w, mut at, mut depth, mut t) = (Win::new(src), st, 0usize, Fdt::default());
    let pad = |n: u64| n.checked_add(3).map(|n| n & !3);
    for _ in 0..FDT_TOKENS {
        if at.checked_add(4)? > end {
            break;
        }
        let Some(token) = w.be(at, 4) else { break };
        at += 4;
        match token {
            1 => {
                let room = (end - at).min(256) as usize;
                let Some(name) = w.get(at, room).and_then(|b| b.iter().position(|c| *c == 0).map(|n| cstr(&b[..n])))
                else {
                    break;
                };
                at += pad(name.len() as u64 + 1)?;
                t.nodes += 1;
                if t.rows.len() < FDT_ROWS {
                    t.rows.push((
                        Node::new(depth.min(64), if depth == 0 && name.is_empty() { "/".into() } else { name }, ""),
                        u64::MAX,
                    ));
                }
                depth += 1;
            }
            2 => match depth.checked_sub(1) {
                Some(d) => depth = d,
                None => break,
            },
            3 => {
                let (Some(len), Some(name_at)) = (w.be(at, 4), w.be(at + 4, 4)) else { break };
                at += 8;
                let Some(head) = w.get(at, len.min(256).min(end.saturating_sub(at)) as usize).map(<[u8]>::to_vec)
                else {
                    break;
                };
                let Some(next) = pad(len).and_then(|n| at.checked_add(n)) else { break };
                at = next;
                t.props += 1;
                if t.rows.len() < FDT_ROWS {
                    let name = strz(&table, name_at as usize);
                    let value = fdt_value(&name, &head, len);
                    t.rows.push((Node::new(depth.min(64), name, value), len));
                }
            }
            4 => {}
            9 => {
                t.whole = true;
                break;
            }
            _ => break,
        }
    }
    (t.nodes > 0).then_some(t)
}

/// A device tree blob: its header, the board it describes, and the whole
/// tree of nodes and properties.
fn dtb(src: &Src) -> Option<Out> {
    let (t, mut o) = (fdt_walk(src)?, Out::default());
    let [total, _, _, rsv, version, cpu, strings_len, st_len] = fdt_header(src.head())?;
    if t.children(0).any(|(_, (n, len))| *len == u64::MAX && n.label.starts_with("fragment@")) {
        o.label = Some("Device tree overlay".into());
    }
    if let Some(model) = t.prop(0, "model") {
        o.both("model", model);
    }
    if let Some(compatible) = t.prop(0, "compatible") {
        let compatible = compatible.replace("\", \"", ", ");
        if t.prop(0, "model").is_none() {
            o.lead(compatible.clone());
        }
        o.kv("compatible", compatible);
    }
    fdt_facts(&mut o, src, &t, [total, rsv, version, cpu, strings_len, st_len]);
    o.lead(util::counted(t.nodes, "node", "nodes"));
    o.tree(t.rows.into_iter().map(|(n, _)| n).collect());
    Some(o)
}

/// What every device tree's header says, and how much of the tree was walked.
fn fdt_facts(o: &mut Out, src: &Src, t: &Fdt, [total, rsv, version, cpu, strings_len, st_len]: [u64; 6]) {
    o.kv("format version", version.to_string());
    o.kv("boot CPU", cpu.to_string());
    o.kv("total size", util::size(total));
    if version >= 17 {
        o.kv("structure", util::size(st_len));
        o.kv("strings", util::size(strings_len));
    }
    o.kv("nodes", t.nodes.to_string());
    o.kv("properties", t.props.to_string());
    // The reservation map: address and size pairs up to a pair of zeros.
    let map = src.upto(rsv, 16 * 33);
    let pairs = map.as_chunks::<16>().0.iter().map(|p| (be(p, 0, 8).unwrap_or(0), be(p, 8, 8).unwrap_or(0)));
    let reserved: Vec<String> =
        pairs.take_while(|p| *p != (0, 0)).take(32).map(|(a, n)| format!("0x{a:x} + {}", util::size(n))).collect();
    if !reserved.is_empty() {
        o.kv("memory reservations", reserved.join(", "));
    }
    if total > src.size() {
        o.note(format!("its header says {}: the file is cut", util::size(total)));
    } else if !t.whole {
        o.note("the tree's end was not reached: it is damaged, or too long to walk whole");
    }
    if t.nodes + t.props > t.rows.len() {
        o.note(format!("the first {} of {} nodes and properties are shown", t.rows.len(), t.nodes + t.props));
    }
}

/// A FIT image: a device tree whose `/images` carry kernels, device trees
/// and ramdisks as data, and whose `/configurations` pick among them.
fn fit(src: &Src) -> Option<Out> {
    let (t, mut o) = (fdt_walk(src)?, Out::default());
    let [total, _, _, rsv, version, cpu, strings_len, st_len] = fdt_header(src.head())?;
    let images = t.node(0, "images")?;
    if let Some(d) = t.prop(0, "description") {
        o.both("description", d);
    }
    if let Some(stamp) = t.prop(0, "timestamp").and_then(|v| v.split_once('(')).map(|(_, d)| d.trim_end_matches(')')) {
        o.kv("created", stamp);
    }
    let subnodes = |at: usize| t.children(at).filter(|(_, (_, len))| *len == u64::MAX);
    let count = subnodes(images).count();
    o.lead(util::counted(count, "image", "images"));
    for (at, (node, _)) in subnodes(images).take(32) {
        let size = t.children(at).find(|(_, (n, len))| *len != u64::MAX && n.label == "data").map(|(_, (_, len))| *len);
        // Data kept outside the tree says its size in a cell.
        let outside = || {
            t.prop(at, "data-size")
                .and_then(|v| u64::from_str_radix(v.trim_matches(['<', '>']).trim_start_matches("0x"), 16).ok())
        };
        let hash = subnodes(at).filter_map(|(h, _)| t.prop(h, "algo")).collect::<Vec<_>>().join("+");
        let cell = |k: &str| t.prop(at, k).map(|v| format!("{k} {}", v.trim_matches(['<', '>'])));
        let facts = [
            t.prop(at, "description").map(str::to_string),
            t.prop(at, "type").map(str::to_string),
            t.prop(at, "arch").map(str::to_string),
            t.prop(at, "os").map(str::to_string),
            t.prop(at, "compression").map(|c| if c == "none" { "uncompressed".into() } else { c.to_string() }),
            size.or_else(outside).map(util::size),
            cell("load"),
            cell("entry"),
            (!hash.is_empty()).then_some(hash),
        ];
        o.kv(&format!("image {}", node.label), facts.into_iter().flatten().collect::<Vec<_>>().join(" · "));
    }
    if let Some(configs) = t.node(0, "configurations") {
        let default = t.prop(configs, "default").unwrap_or_default();
        for (at, (node, _)) in subnodes(configs).take(32) {
            let part = |k: &str| t.prop(at, k).map(|v| format!("{k} {}", v.replace("\", \"", ", ")));
            let parts = ["description", "kernel", "fdt", "ramdisk", "firmware", "loadables"];
            let mut facts: Vec<String> = parts.into_iter().filter_map(part).collect();
            if node.label == default {
                facts.insert(0, "the default".into());
            }
            o.kv(&format!("configuration {}", node.label), facts.join(" · "));
        }
        o.lead(util::counted(subnodes(configs).count(), "configuration", "configurations"));
    }
    fdt_facts(&mut o, src, &t, [total, rsv, version, cpu, strings_len, st_len]);
    o.tree(t.rows.into_iter().map(|(n, _)| n).collect());
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_name;

    fn view(id: &str, bytes: &[u8]) -> Out {
        read(id, &Src::mem(bytes), "x").unwrap_or_else(|| panic!("no {id} view"))
    }

    fn hex_lines(o: &Out) -> &[String] {
        match &o.body {
            Some(Body::Hex { lines, .. }) => lines,
            other => panic!("no hexdump: {other:?}"),
        }
    }

    /// Every cut of a sample is read without a panic.
    fn cuts(id: &str, bytes: &[u8]) {
        for cut in 0..bytes.len() {
            read(id, &Src::mem(&bytes[..cut]), "x");
        }
    }

    /// An Intel HEX record of `kind` at `addr`, its checksum made.
    fn ihex_line(kind: u8, addr: u16, data: &[u8]) -> String {
        let mut b = vec![data.len() as u8, (addr >> 8) as u8, addr as u8, kind];
        b.extend_from_slice(data);
        b.push(b.iter().fold(0u8, |s, c| s.wrapping_sub(*c)));
        format!(":{}\n", crate::binkit::hex(&b).to_uppercase())
    }

    #[test]
    fn an_intel_hex_file_is_its_memory_map() {
        let mut s = ihex_line(4, 0, &[0x08, 0x00]);
        s += &ihex_line(0, 0x0000, b"firmware bytes!!");
        s += &ihex_line(0, 0x0010, b"more");
        s += &ihex_line(0, 0x2000, &[1, 2, 3]);
        s += &ihex_line(5, 0, &[0x08, 0x00, 0x01, 0x01]);
        s += ":00000001FF\n";
        assert_eq!(detect_name(s.as_bytes(), "blink.hex").format.id, "ihex");
        assert_eq!(detect_name(s.as_bytes(), "blink.txt").format.id, "ihex");
        let o = view("ihex", s.as_bytes());
        assert_eq!(o.lead, ["23 B at 0x08000000–0x08002002", "2 segments"]);
        assert_eq!((o.get("records"), o.get("checksum errors")), (Some("6"), Some("0")));
        assert_eq!(o.get("start address"), Some("0x08000101"));
        assert_eq!(
            o.get("record types"),
            Some("data 3, end of file 1, extended linear address 1, start linear address 1")
        );
        let lines = hex_lines(&o);
        assert_eq!(lines[0], "── 0x08000000–0x08000013 · 20 B ──");
        assert!(
            lines[1].starts_with("08000000  66 69 72 6d") && lines[1].ends_with("|firmware bytes!!|"),
            "{}",
            lines[1]
        );
        assert!(lines[5].starts_with("08002000  01 02 03"), "{lines:?}");
        // A flipped byte is counted, not fatal; other text is refused.
        let bad = s.replace("FF\n", "FE\n");
        assert_eq!(view("ihex", bad.as_bytes()).lead[2], "1 checksum error");
        assert!(read("ihex", &Src::mem(b"just words\n"), "x").is_none());
        assert_eq!(detect_name(b":not hex\n:either\n", "a.txt").format.id, "txt");
        cuts("ihex", s.as_bytes());
    }

    /// An S-record of type `kind` with `width` address bytes.
    fn srec_line(kind: u8, width: usize, addr: u32, data: &[u8]) -> String {
        let mut b = vec![(width + data.len() + 1) as u8];
        b.extend_from_slice(&addr.to_be_bytes()[4 - width..]);
        b.extend_from_slice(data);
        b.push(!b.iter().fold(0u8, |s, c| s.wrapping_add(*c)));
        format!("S{kind}{}\r\n", crate::binkit::hex(&b).to_uppercase())
    }

    #[test]
    fn an_s_record_file_is_its_memory_map() {
        let mut s = srec_line(0, 2, 0, b"boot.elf");
        s += &srec_line(3, 4, 0x8000_0000, b"0123456789abcdef");
        s += &srec_line(3, 4, 0x8000_0010, b"tail");
        s += &srec_line(5, 2, 2, b"");
        s += &srec_line(7, 4, 0x8000_0000, b"");
        assert_eq!(detect_name(s.as_bytes(), "boot.s19").format.id, "srec");
        assert_eq!(detect_name(s.as_bytes(), "boot").format.id, "srec");
        let o = view("srec", s.as_bytes());
        assert_eq!(o.lead, ["20 B at 0x80000000–0x80000013"]);
        assert_eq!((o.get("header"), o.get("addressing")), (Some("boot.elf"), Some("32-bit addresses (S3)")));
        assert_eq!((o.get("start address"), o.get("segments")), (Some("0x80000000"), Some("1")));
        assert_eq!(o.get("record types"), Some("header 1, data 2, count 1, start address 1"));
        assert!(hex_lines(&o)[1].ends_with("|0123456789abcdef|"));
        assert!(read("srec", &Src::mem(b"Some words\n"), "x").is_none());
        cuts("srec", s.as_bytes());
    }

    #[test]
    fn a_ti_txt_file_is_its_memory_map() {
        let s = "@F000\n31 40 00 03 B2 40 80 5A\n20 01\n@FFFE\n00 F0\nq\n";
        assert_eq!(detect_name(s.as_bytes(), "msp430.txt").format.id, "titxt");
        let o = view("titxt", s.as_bytes());
        assert_eq!(o.lead, ["12 B at 0x0000f000–0x0000ffff", "2 segments"]);
        assert_eq!(o.get("sections"), Some("2"));
        assert!(o.notes.is_empty(), "{:?}", o.notes);
        let lines = hex_lines(&o);
        assert!(lines[1].starts_with("0000f000  31 40 00 03 b2 40 80 5a  20 01"), "{}", lines[1]);
        assert!(lines[4].starts_with("0000fffe  00 f0"), "{lines:?}");
        assert_eq!(detect_name(b"@home\nsee you there\n", "a.txt").format.id, "txt");
        cuts("titxt", s.as_bytes());
    }

    /// A scattered or huge image keeps a bounded dump and says its true size.
    #[test]
    fn a_huge_image_keeps_a_bounded_dump_and_its_true_counts() {
        let mut img = Image::default();
        for i in 0..10_000u64 {
            img.put(i * 16, &[0xaa]);
        }
        img.put(1 << 30, &vec![0u8; (KEEP + 100) as usize]);
        assert_eq!((img.runs, img.bytes), (10_001, 10_000 + KEEP + 100));
        assert!(img.segs.len() <= 4096 && img.kept <= KEEP);
        let mut o = Out::default();
        img.show(&mut o);
        assert_eq!(o.notes.len(), 2, "{:?}", o.notes);
        assert!(hex_lines(&o).len() <= SEGS * (SEG_ROWS + 3));
    }

    /// One token of a device tree under construction.
    enum T<'a> {
        Begin(&'a str),
        End,
        Prop(&'a str, &'a [u8]),
    }

    /// A version 17 device tree of those tokens, with one memory reservation.
    fn fdt(tokens: &[T]) -> Vec<u8> {
        let (mut st, mut strings) = (Vec::new(), Vec::new());
        let pad = |v: &mut Vec<u8>| v.resize(v.len().next_multiple_of(4), 0);
        for t in tokens {
            match t {
                T::Begin(name) => {
                    st.extend(1u32.to_be_bytes());
                    st.extend(name.as_bytes());
                    st.push(0);
                }
                T::End => st.extend(2u32.to_be_bytes()),
                T::Prop(name, value) => {
                    st.extend(3u32.to_be_bytes());
                    st.extend((value.len() as u32).to_be_bytes());
                    st.extend((strings.len() as u32).to_be_bytes());
                    strings.extend(name.as_bytes());
                    strings.push(0);
                    st.extend(*value);
                }
            }
            pad(&mut st);
        }
        st.extend(9u32.to_be_bytes());
        let total = 72 + st.len() + strings.len();
        let header = [0xd00d_feed, total, 72, 72 + st.len(), 40, 17, 16, 0, strings.len(), st.len()];
        let mut b: Vec<u8> = header.iter().flat_map(|v| (*v as u32).to_be_bytes()).collect();
        b.extend(0x8000_0000u64.to_be_bytes());
        b.extend(0x1000u64.to_be_bytes());
        b.extend([0u8; 16]);
        b.extend(st);
        b.extend(strings);
        b
    }

    fn tree(o: &Out) -> Vec<(usize, &str, &str)> {
        match &o.body {
            Some(Body::Tree { nodes }) => nodes.iter().map(|n| (n.depth, n.label.as_str(), n.value.as_str())).collect(),
            other => panic!("no tree: {other:?}"),
        }
    }

    #[test]
    fn a_device_tree_blob_is_its_tree() {
        let b = fdt(&[
            T::Begin(""),
            T::Prop("model", b"Acme Board rev B\0"),
            T::Prop("compatible", b"acme,board\0acme,soc\0"),
            T::Prop("#address-cells", &[0, 0, 0, 2]),
            T::Begin("memory@80000000"),
            T::Prop("reg", &[0, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0x40, 0, 0, 0]),
            T::Prop("mac", &[1, 2, 3, 4, 5, 6]),
            T::Prop("okay", b""),
            T::End,
            T::End,
        ]);
        assert_eq!(detect_name(&b, "board.bin").format.id, "dtb");
        let o = view("dtb", &b);
        assert_eq!(o.lead, ["Acme Board rev B", "2 nodes"]);
        assert_eq!((o.get("compatible"), o.get("format version")), (Some("acme,board, acme,soc"), Some("17")));
        assert_eq!((o.get("properties"), o.get("memory reservations")), (Some("6"), Some("0x80000000 + 4.0 KB")));
        assert!(o.notes.is_empty(), "{:?}", o.notes);
        let rows = tree(&o);
        assert_eq!(rows[0], (0, "/", ""));
        assert_eq!(rows[2], (1, "compatible", "\"acme,board\", \"acme,soc\""));
        assert_eq!(rows[3], (1, "#address-cells", "<0x2>"));
        assert_eq!(rows[4], (1, "memory@80000000", ""));
        assert_eq!(rows[5], (2, "reg", "<0x0 0x80000000 0x0 0x40000000>"));
        assert_eq!(rows[6], (2, "mac", "[01 02 03 04 05 06]"));
        assert_eq!(rows[7], (2, "okay", ""));
        // An overlay says so; a cut tree says so and never panics.
        let overlay = fdt(&[T::Begin(""), T::Begin("fragment@0"), T::End, T::End]);
        assert_eq!(view("dtb", &overlay).label.as_deref(), Some("Device tree overlay"));
        assert!(view("dtb", &b[..b.len() - 40]).notes[0].contains("cut"));
        cuts("dtb", &b);
    }

    #[test]
    fn a_fit_image_says_what_it_carries_without_its_data() {
        let kernel = vec![0x5a; 3000];
        let b = fdt(&[
            T::Begin(""),
            T::Prop("timestamp", &1_796_376_600u32.to_be_bytes()),
            T::Prop("description", b"Acme firmware 1.2\0"),
            T::Begin("images"),
            T::Begin("kernel-1"),
            T::Prop("description", b"Linux\0"),
            T::Prop("data", &kernel),
            T::Prop("type", b"kernel\0"),
            T::Prop("arch", b"arm64\0"),
            T::Prop("os", b"linux\0"),
            T::Prop("compression", b"gzip\0"),
            T::Prop("load", &0x8_0000u32.to_be_bytes()),
            T::Begin("hash-1"),
            T::Prop("algo", b"sha256\0"),
            T::End,
            T::End,
            T::End,
            T::Begin("configurations"),
            T::Prop("default", b"conf-1\0"),
            T::Begin("conf-1"),
            T::Prop("kernel", b"kernel-1\0"),
            T::End,
            T::End,
            T::End,
        ]);
        assert_eq!(detect_name(&b, "firmware.bin").format.id, "fitimage");
        let o = view("fitimage", &b);
        assert_eq!(o.lead, ["Acme firmware 1.2", "1 image", "1 configuration"]);
        assert_eq!(o.get("created"), Some("2026-12-04 09:30:00 UTC"));
        assert_eq!(
            o.get("image kernel-1"),
            Some("Linux · kernel · arm64 · linux · gzip · 2.9 KB · load 0x80000 · sha256")
        );
        assert_eq!(o.get("configuration conf-1"), Some("the default · kernel kernel-1"));
        let rows = tree(&o);
        let data = rows.iter().find(|r| r.1 == "data").unwrap();
        assert_eq!(data.2, "[5a 5a 5a 5a 5a 5a 5a 5a 5a 5a 5a 5a 5a 5a 5a 5a …] · 2.9 KB");
        assert!(read("fitimage", &Src::mem(&fdt(&[T::Begin(""), T::End])), "x").is_none(), "a plain tree is no FIT");
        cuts("fitimage", &b);
    }

    /// A tree of a million tokens or a lying header: bounded rows, no panic.
    #[test]
    fn a_hostile_device_tree_is_walked_within_bounds() {
        let mut tokens = vec![T::Begin("")];
        tokens.extend((0..FDT_ROWS + 10).map(|_| T::Prop("p", b"")));
        tokens.push(T::End);
        let o = view("dtb", &fdt(&tokens));
        assert_eq!(tree(&o).len(), FDT_ROWS);
        assert!(o.notes[0].starts_with("the first 5000 of 5011"), "{:?}", o.notes);
        // Every length field set to its largest.
        let b = fdt(&[T::Begin(""), T::Prop("a", b"x\0"), T::End]);
        for at in (0..b.len() - 4).step_by(4) {
            let mut bad = b.clone();
            bad[at..at + 4].copy_from_slice(&[0xff; 4]);
            read("dtb", &Src::mem(&bad), "x");
        }
    }
}
