//! HDF5: a file's groups, datasets and attributes as a tree, each
//! dataset with its type, its shape, how it is stored and its first
//! values. Both generations of the format are read: symbol-table groups
//! and version 1 headers, and link messages, fractal heaps and version 2
//! headers. Every address comes from the file and is checked; a walk is
//! bounded in steps, depth and nodes, and an object met twice is named,
//! not walked again.

use crate::dkit::{Answer, DEPTH, Input, NODE_CAP, Rd, View, blob, float, float32, text};
use crate::schema::{Body, Node};
use crate::sig::Hit;
use crate::util;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;

/// The formats this module reads.
pub const IDS: &[&str] = &["hdf5"];

/// The signature every HDF5 file's superblock opens with.
pub const SIG: &[u8] = b"\x89HDF\r\n\x1a\n";

/// The first values shown of a dataset or an attribute.
const PEEK: usize = 8;

/// The blocks, headers and heaps one view may read.
const WORK: usize = 400_000;

/// The most bytes one chunk may be to have its values shown.
const CHUNK_CAP: u64 = 64 * 1024 * 1024;

/// The longest text shown as one value.
const TEXT_CAP: usize = 2000;

/// The address the format writes for "none".
const UNDEF: u64 = u64::MAX;

/// The view of `id`'s file: `None` when the id is not this module's.
pub fn view(id: &str, input: &Input) -> Answer {
    (id == "hdf5").then(|| if input.head.starts_with(b"CDF") { crate::netcdf::tree(input) } else { tree(input) })
}

/// By signature, when no core signature matched: a superblock behind a
/// user block (at 512, 1024, 2048… bytes).
pub fn magic(head: &[u8]) -> Option<Hit> {
    if crate::netcdf::magic(head).is_some() {
        return Some(("hdf5", "NetCDF classic header"));
    }
    let mut at = 512;
    while at + 8 <= head.len() {
        if &head[at..at + 8] == SIG {
            return Some(("hdf5", "HDF5 superblock behind a user block"));
        }
        at *= 2;
    }
    None
}

/// An open file: where its superblock is and how wide its addresses are.
pub struct File<'a> {
    input: &'a Input<'a>,
    /// Where address 0 is in the file.
    base: u64,
    /// Bytes per address, and per length.
    o: usize,
    l: usize,
    /// The superblock's version, and the root group's header.
    pub version: u8,
    pub root: u64,
    /// The user block's size.
    pub user: u64,
    work: Cell<usize>,
    /// Why some values were not shown, each reason once.
    untold: RefCell<Vec<String>>,
}

/// One header message.
#[derive(Clone)]
pub struct Msg<'a> {
    kind: u16,
    flags: u8,
    data: &'a [u8],
}

/// What a link leads to.
pub enum Link {
    Hard(u64),
    Soft(String),
    External(String),
}

/// An element type.
#[derive(Clone, Debug)]
pub struct Type {
    pub size: usize,
    big: bool,
    kind: Kind,
}

#[derive(Clone, Debug)]
enum Kind {
    Int(bool),
    Float,
    Time,
    /// Fixed text: padded with spaces (else NUL), UTF-8 said.
    Str(bool),
    Bits,
    Opaque(String),
    Compound(Vec<(String, usize, Type)>),
    Ref,
    Enum(Box<Type>, Vec<(String, Vec<u8>)>),
    VlenStr,
    Vlen(Box<Type>),
    Array(Vec<u32>, Box<Type>),
    /// A complex number: its real part, then its imaginary one.
    Complex(Box<Type>),
}

/// How a dataset is laid out in the file.
enum Layout<'a> {
    Compact(&'a [u8]),
    Contiguous(u64),
    Chunked(Index, Vec<u64>),
    Virtual,
}

/// How a chunked dataset's chunks are found.
enum Index {
    BtreeV1(u64),
    Single(u64, Option<u64>),
    Implicit(u64),
    Fixed(u64),
    Extensible(u64),
    BtreeV2(u64),
}

/// A chunk's stored bytes and the filters it skipped; `None` when it was
/// never written.
type Chunk<'a> = Option<(&'a [u8], u32)>;

/// An attribute: its name, type, shape and bytes.
pub struct Attr<'a> {
    pub name: String,
    pub ty: Type,
    pub dims: Option<Vec<u64>>,
    pub data: &'a [u8],
}

fn cut() -> String {
    "the file is cut or its addresses point outside it".to_string()
}

/// The bytes a count of `n` needs.
fn bytes_for(n: u64) -> usize {
    ((64 - n.leading_zeros() as usize).max(1)).div_ceil(8)
}

fn log2(n: u64) -> u32 {
    63u32.saturating_sub(n.leading_zeros())
}

impl<'a> File<'a> {
    /// The file `input` is, by its superblock.
    pub fn open(input: &'a Input<'a>) -> Result<Self, String> {
        let mut base = 0u64;
        loop {
            match input.at(base, 8) {
                Some(s) if s == SIG => break,
                Some(_) if base < 1 << 30 => base = if base == 0 { 512 } else { base * 2 },
                _ => return Err("no HDF5 superblock".to_string()),
            }
        }
        let b = input.at(base, 9).ok_or_else(cut)?;
        let version = b[8];
        let mut f = Self {
            input,
            base,
            o: 8,
            l: 8,
            version,
            root: UNDEF,
            user: base,
            work: Cell::new(WORK),
            untold: RefCell::default(),
        };
        let head = input.at(base, 128.min((input.size - base) as usize)).ok_or_else(cut)?;
        let mut r = Rd::at(head, 9);
        let sizes = |o: u8, l: u8| {
            if matches!(o, 2 | 4 | 8) && matches!(l, 2 | 4 | 8) {
                Ok((o as usize, l as usize))
            } else {
                Err(format!("addresses of {o} bytes and lengths of {l}: not HDF5"))
            }
        };
        match version {
            0 | 1 => {
                r.skip(4).ok_or_else(cut)?;
                (f.o, f.l) = sizes(r.u8().ok_or_else(cut)?, r.u8().ok_or_else(cut)?)?;
                r.skip(1 + 4 + 4 + if version == 1 { 4 } else { 0 }).ok_or_else(cut)?;
                r.skip(4 * f.o + f.o).ok_or_else(cut)?;
                f.root = f.addr(&mut r).ok_or_else(cut)?;
            }
            2 | 3 => {
                (f.o, f.l) = sizes(r.u8().ok_or_else(cut)?, r.u8().ok_or_else(cut)?)?;
                r.skip(1).ok_or_else(cut)?;
                r.skip(3 * f.o).ok_or_else(cut)?;
                f.root = f.addr(&mut r).ok_or_else(cut)?;
            }
            v => return Err(format!("superblock version {v}: not one this reads")),
        }
        Ok(f)
    }

    /// `n` bytes at the file's address `addr`.
    fn bytes(&self, addr: u64, n: usize) -> Option<&'a [u8]> {
        self.input.at(self.base.checked_add(addr)?, n)
    }

    /// As many bytes as are in hand at `addr`, at most `n`.
    fn upto(&self, addr: u64, n: usize) -> Option<&'a [u8]> {
        let start = self.base.checked_add(addr)?;
        let left = self.input.size.checked_sub(start)?;
        let n = (n as u64).min(left) as usize;
        self.input.at(start, n).or_else(|| {
            // A file read by its two ends: what the head still holds.
            let have = (self.input.head.len() as u64).checked_sub(start)? as usize;
            self.input.at(start, have.min(n))
        })
    }

    /// One step of work; an error when the file asks for too many.
    fn step(&self) -> Result<(), String> {
        let left = self.work.get();
        if left == 0 {
            return Err("the file's structures are too many to walk".to_string());
        }
        self.work.set(left - 1);
        Ok(())
    }

    /// An address of the file's width; all ones is "none".
    fn addr(&self, r: &mut Rd) -> Option<u64> {
        let v = r.uint(self.o, false)?;
        let none = if self.o == 8 { u64::MAX } else { (1u64 << (8 * self.o)) - 1 };
        Some(if v == none { UNDEF } else { v })
    }

    fn len(&self, r: &mut Rd) -> Option<u64> {
        r.uint(self.l, false)
    }

    /// A reason values are missing, kept once.
    fn untold(&self, why: String) {
        let mut u = self.untold.borrow_mut();
        if !u.contains(&why) && u.len() < 8 {
            u.push(why);
        }
    }

    /// The messages of the object header at `addr`, its continuation
    /// blocks followed.
    pub fn messages(&self, addr: u64) -> Result<Vec<Msg<'a>>, String> {
        self.step()?;
        let head = self.upto(addr, 64).filter(|h| h.len() >= 16).ok_or_else(cut)?;
        let mut out = Vec::new();
        // Blocks still to read: where, how long, and whether version 2.
        let mut blocks: Vec<(u64, usize)> = Vec::new();
        let v2 = head.starts_with(b"OHDR");
        let mut order = false;
        if v2 {
            let mut r = Rd::at(head, 4);
            let (_version, flags) = (r.u8().ok_or_else(cut)?, r.u8().ok_or_else(cut)?);
            order = flags & 4 != 0;
            r.skip(if flags & 0x20 != 0 { 16 } else { 0 } + if flags & 0x10 != 0 { 4 } else { 0 }).ok_or_else(cut)?;
            let size = r.uint(1 << (flags & 3), false).ok_or_else(cut)?;
            blocks.push((addr + r.i as u64, usize::try_from(size).map_err(|_| cut())?));
        } else {
            if head[0] != 1 {
                return Err(format!("object header version {}: not one this reads", head[0]));
            }
            let size = u32::from_le_bytes([head[8], head[9], head[10], head[11]]) as usize;
            blocks.push((addr + 16, size));
        }
        let mut seen = 0;
        while let Some((at, size)) = blocks.pop() {
            seen += 1;
            if seen > 4096 || out.len() > 100_000 {
                return Err("an object header of too many blocks".to_string());
            }
            self.step()?;
            let block = self.bytes(at, size).ok_or_else(cut)?;
            let mut r = Rd::new(block);
            let prefix = if v2 { 4 + if order { 2 } else { 0 } } else { 8 };
            while r.left() >= prefix {
                let (kind, size, flags) = if v2 {
                    let k = u16::from(r.u8().ok_or_else(cut)?);
                    let s = r.le16().ok_or_else(cut)?;
                    let f = r.u8().ok_or_else(cut)?;
                    r.skip(if order { 2 } else { 0 }).ok_or_else(cut)?;
                    (k, s, f)
                } else {
                    let k = r.le16().ok_or_else(cut)?;
                    let s = r.le16().ok_or_else(cut)?;
                    let f = r.u8().ok_or_else(cut)?;
                    r.skip(3).ok_or_else(cut)?;
                    (k, s, f)
                };
                let Some(data) = r.take(size as usize) else { break };
                if kind == 0x10 {
                    let mut c = Rd::new(data);
                    let (to, n) = (self.addr(&mut c).ok_or_else(cut)?, self.len(&mut c).ok_or_else(cut)?);
                    let n = usize::try_from(n).map_err(|_| cut())?;
                    if v2 {
                        if self.bytes(to, 4) != Some(b"OCHK") || n < 8 {
                            return Err("a continuation block without its signature".to_string());
                        }
                        blocks.push((to + 4, n - 8));
                    } else {
                        blocks.push((to, n));
                    }
                } else if kind != 0 {
                    out.push(Msg { kind, flags, data });
                }
            }
        }
        Ok(out)
    }

    /// The datatype a message carries, a shared one followed to the
    /// object that holds it.
    fn datatype(&self, data: &'a [u8], shared: bool) -> Result<Type, String> {
        if !shared {
            return parse_type(data, 0).map(|t| t.0).ok_or_else(|| "a datatype this cannot read".to_string());
        }
        let mut r = Rd::new(data);
        let version = r.u8().ok_or_else(cut)?;
        r.skip(if version == 1 { 7 } else { 1 }).ok_or_else(cut)?;
        let at = self.addr(&mut r).ok_or_else(cut)?;
        let msgs = self.messages(at)?;
        let m = msgs.iter().find(|m| m.kind == 3 && m.flags & 2 == 0).ok_or("a shared datatype that is not there")?;
        self.datatype(m.data, false)
    }

    /// The links of the group whose header holds `msgs`, in the file's
    /// order.
    pub fn links(&self, msgs: &[Msg<'a>]) -> Result<Vec<(String, Link)>, String> {
        let mut out = Vec::new();
        for m in msgs {
            match m.kind {
                0x11 => {
                    let mut r = Rd::new(m.data);
                    let (tree, heap) = (self.addr(&mut r).ok_or_else(cut)?, self.addr(&mut r).ok_or_else(cut)?);
                    self.symbols(tree, heap, 0, &mut out)?;
                }
                0x06 => {
                    if let Some((link, _)) = self.link(m.data) {
                        out.push(link);
                    }
                }
                0x02 => {
                    let mut r = Rd::new(m.data);
                    let (_v, flags) = (r.u8().ok_or_else(cut)?, r.u8().ok_or_else(cut)?);
                    r.skip(if flags & 1 != 0 { 8 } else { 0 }).ok_or_else(cut)?;
                    let heap = self.addr(&mut r).ok_or_else(cut)?;
                    if heap != UNDEF {
                        for block in self.heap_blocks(heap)? {
                            let mut at = 0;
                            while let Some((link, n)) = block.get(at..).and_then(|b| self.link(b)) {
                                out.push(link);
                                at += n;
                                if out.len() > 4 * NODE_CAP {
                                    break;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            if out.len() > 4 * NODE_CAP {
                break;
            }
        }
        Ok(out)
    }

    /// One link message: the link, and the bytes it took.
    fn link(&self, b: &[u8]) -> Option<((String, Link), usize)> {
        let mut r = Rd::new(b);
        if r.u8()? != 1 {
            return None;
        }
        let flags = r.u8()?;
        let kind = if flags & 8 != 0 { r.u8()? } else { 0 };
        r.skip(if flags & 4 != 0 { 8 } else { 0 } + if flags & 0x10 != 0 { 1 } else { 0 })?;
        let n = r.uint(1 << (flags & 3), false)?;
        let name = String::from_utf8_lossy(r.take(usize::try_from(n).ok()?)?).into_owned();
        let link = match kind {
            0 => Link::Hard(self.addr(&mut r)?),
            1 => {
                let n = r.le16()? as usize;
                Link::Soft(String::from_utf8_lossy(r.take(n)?).into_owned())
            }
            _ => {
                let n = r.le16()? as usize;
                let parts: Vec<String> = r
                    .take(n)?
                    .get(1..)?
                    .split(|c| *c == 0)
                    .filter(|p| !p.is_empty())
                    .map(|p| String::from_utf8_lossy(p).into_owned())
                    .collect();
                Link::External(parts.join(" : "))
            }
        };
        Some(((name, link), r.i))
    }

    /// The entries of an old group: its B-tree's leaves, names in its
    /// local heap.
    fn symbols(&self, tree: u64, heap: u64, depth: usize, out: &mut Vec<(String, Link)>) -> Result<(), String> {
        if tree == UNDEF || depth > 32 {
            return Ok(());
        }
        self.step()?;
        let names = {
            let h = self
                .bytes(heap, 8 + 2 * self.l + self.o)
                .filter(|h| h.starts_with(b"HEAP"))
                .ok_or("a group without its name heap")?;
            let mut r = Rd::at(h, 8);
            let size = self.len(&mut r).ok_or_else(cut)?;
            r.skip(self.l).ok_or_else(cut)?;
            let at = self.addr(&mut r).ok_or_else(cut)?;
            self.upto(at, usize::try_from(size).map_err(|_| cut())?).ok_or_else(cut)?
        };
        let name = |at: u64| names.get(at as usize..).map(text).unwrap_or_default();
        let node = self.bytes(tree, 8 + 2 * self.o).ok_or_else(cut)?;
        if node.starts_with(b"TREE") {
            let (level, n) = (node[5], u16::from_le_bytes([node[6], node[7]]) as usize);
            let all = self.bytes(tree, 8 + 2 * self.o + n * (self.l + self.o) + self.l).ok_or_else(cut)?;
            for i in 0..n {
                let mut r = Rd::at(all, 8 + 2 * self.o + self.l + i * (self.l + self.o));
                let child = self.addr(&mut r).ok_or_else(cut)?;
                if level > 0 {
                    self.symbols(child, heap, depth + 1, out)?;
                } else {
                    self.step()?;
                    let head = self
                        .bytes(child, 8)
                        .filter(|h| h.starts_with(b"SNOD"))
                        .ok_or("a group node without its signature")?;
                    let count = u16::from_le_bytes([head[6], head[7]]) as usize;
                    let entry = 2 * self.o + 24;
                    let all = self.bytes(child, 8 + count * entry).ok_or_else(cut)?;
                    for e in 0..count {
                        let mut r = Rd::at(all, 8 + e * entry);
                        let (at, header) = (self.addr(&mut r).ok_or_else(cut)?, self.addr(&mut r).ok_or_else(cut)?);
                        let cache = r.le32().ok_or_else(cut)?;
                        r.skip(4).ok_or_else(cut)?;
                        let link = if cache == 2 {
                            Link::Soft(name(u64::from(r.le32().ok_or_else(cut)?)))
                        } else {
                            Link::Hard(header)
                        };
                        out.push((name(at), link));
                    }
                }
                if out.len() > 4 * NODE_CAP {
                    break;
                }
            }
        }
        Ok(())
    }

    /// The data of a fractal heap's direct blocks, in the heap's order:
    /// the objects kept there lie one after another.
    fn heap_blocks(&self, addr: u64) -> Result<Vec<&'a [u8]>, String> {
        self.step()?;
        let fixed = 4 + 1 + 2 + 2 + 1 + 4 + 12 * self.l + 3 * self.o + 2 + 2 + 2 + 2;
        let h = self.bytes(addr, fixed).filter(|h| h.starts_with(b"FRHP")).ok_or("a heap without its signature")?;
        let mut r = Rd::at(h, 7);
        let filters = r.le16().ok_or_else(cut)?;
        let flags = r.u8().ok_or_else(cut)?;
        r.skip(4 + self.l + self.o + self.l + self.o + 8 * self.l).ok_or_else(cut)?;
        let width = u64::from(r.le16().ok_or_else(cut)?);
        let (start, max_direct) = (self.len(&mut r).ok_or_else(cut)?, self.len(&mut r).ok_or_else(cut)?);
        let bits = r.le16().ok_or_else(cut)?;
        r.skip(2).ok_or_else(cut)?;
        let root = self.addr(&mut r).ok_or_else(cut)?;
        let rows = r.le16().ok_or_else(cut)?;
        if filters != 0 {
            return Err("a compressed heap of links: not read".to_string());
        }
        if width == 0 || start == 0 || !start.is_power_of_two() || !max_direct.is_power_of_two() || max_direct < start {
            return Err("a heap whose sizes make no sense".to_string());
        }
        let shape = Heap {
            width,
            start,
            max_rows: log2(max_direct) - log2(start) + 2,
            head: 5 + self.o + usize::from(bits).div_ceil(8) + if flags & 2 != 0 { 4 } else { 0 },
            ihead: 5 + self.o + usize::from(bits).div_ceil(8),
        };
        let mut out = Vec::new();
        if root == UNDEF {
            return Ok(out);
        }
        if rows == 0 {
            self.direct(&shape, root, start, &mut out)?;
        } else {
            self.indirect(&shape, root, u32::from(rows), 0, &mut out)?;
        }
        Ok(out)
    }

    fn direct(&self, h: &Heap, at: u64, size: u64, out: &mut Vec<&'a [u8]>) -> Result<(), String> {
        self.step()?;
        let size = usize::try_from(size).map_err(|_| cut())?;
        let b = self.upto(at, size).filter(|b| b.starts_with(b"FHDB")).ok_or("a heap block without its signature")?;
        out.push(b.get(h.head..).unwrap_or(&[]));
        Ok(())
    }

    fn indirect(&self, h: &Heap, at: u64, rows: u32, depth: usize, out: &mut Vec<&'a [u8]>) -> Result<(), String> {
        self.step()?;
        if depth > 16 || rows > 64 {
            return Err("a heap nested too deep".to_string());
        }
        let n = rows as usize * h.width as usize;
        let b = self
            .bytes(at, h.ihead + n * self.o)
            .filter(|b| b.starts_with(b"FHIB"))
            .ok_or("a heap block without its signature")?;
        let mut r = Rd::at(b, h.ihead);
        for row in 0..rows {
            let size = h.start.checked_shl(row.saturating_sub(1)).ok_or_else(cut)?;
            for _ in 0..h.width {
                let child = self.addr(&mut r).ok_or_else(cut)?;
                if child == UNDEF {
                    continue;
                }
                if row < h.max_rows {
                    self.direct(h, child, size, out)?;
                } else {
                    let rows = (log2(size) + 1).saturating_sub(log2(h.start * h.width));
                    self.indirect(h, child, rows, depth + 1, out)?;
                }
            }
        }
        Ok(())
    }

    /// The attributes among `msgs`, those kept in a heap too.
    pub fn attrs(&self, msgs: &[Msg<'a>]) -> Vec<Attr<'a>> {
        let mut out = Vec::new();
        for m in msgs {
            match m.kind {
                0x0c => out.extend(self.attr(m.data).map(|a| a.0)),
                0x15 => {
                    let mut r = Rd::new(m.data);
                    let heap = (|| {
                        let (_v, flags) = (r.u8()?, r.u8()?);
                        r.skip(if flags & 1 != 0 { 2 } else { 0 })?;
                        self.addr(&mut r)
                    })();
                    let Some(heap) = heap.filter(|h| *h != UNDEF) else { continue };
                    match self.heap_blocks(heap) {
                        Ok(blocks) => {
                            for block in blocks {
                                let mut at = 0;
                                while let Some((a, n)) = block.get(at..).and_then(|b| self.attr(b)) {
                                    out.push(a);
                                    at += n;
                                    if out.len() > NODE_CAP {
                                        return out;
                                    }
                                }
                            }
                        }
                        Err(why) => self.untold(format!("some attributes are not shown: {why}")),
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// One attribute message, and the bytes it took.
    fn attr(&self, b: &'a [u8]) -> Option<(Attr<'a>, usize)> {
        let mut r = Rd::new(b);
        let version = r.u8()?;
        if !(1..=3).contains(&version) {
            return None;
        }
        let flags = r.u8()?;
        let (name, ty, space) = (r.le16()? as usize, r.le16()? as usize, r.le16()? as usize);
        r.skip(if version == 3 { 1 } else { 0 })?;
        let pad = |n: usize| if version == 1 { n.div_ceil(8) * 8 } else { n };
        let name = text(r.take(pad(name))?.get(..name)?);
        let ty = self.datatype(r.take(pad(ty))?, version > 1 && flags & 1 != 0).ok()?;
        let dims = dataspace(r.take(pad(space))?, self.l)?;
        let count = dims.as_ref().map_or(0, |d| d.iter().try_fold(1u64, |a, d| a.checked_mul(*d)).unwrap_or(u64::MAX));
        let size = usize::try_from(count.checked_mul(ty.size as u64)?).ok()?;
        let data = r.take(size)?;
        Some((Attr { name, ty, dims, data }, r.i))
    }

    /// The object a global heap reference names.
    fn global(&self, addr: u64, index: u32) -> Option<&'a [u8]> {
        self.step().ok()?;
        let h = self.bytes(addr, 8 + self.l).filter(|h| h.starts_with(b"GCOL"))?;
        let size = usize::try_from(self.len(&mut Rd::at(h, 8))?).ok()?;
        let all = self.upto(addr, size.min(CHUNK_CAP as usize))?;
        let mut r = Rd::at(all, 8 + self.l);
        loop {
            let i = r.le16()?;
            r.skip(6)?;
            let n = usize::try_from(self.len(&mut r)?).ok()?;
            if i == 0 {
                return None;
            }
            if u32::from(i) == index {
                return r.take(n);
            }
            r.skip(n.div_ceil(8) * 8)?;
        }
    }

    /// One element as a person reads it.
    pub fn show(&self, t: &Type, b: &[u8], depth: usize) -> String {
        let mut r = Rd::new(b);
        let big = t.big;
        match &t.kind {
            Kind::Int(signed) => match r.uint(t.size, big) {
                Some(v) if (1..=8).contains(&t.size) => {
                    if *signed {
                        let shift = 64 - 8 * t.size as u32;
                        (((v << shift) as i64) >> shift).to_string()
                    } else {
                        v.to_string()
                    }
                }
                _ => blob(b),
            },
            Kind::Float => match t.size {
                2 => r.uint(2, big).map(|v| float(crate::serial::half(v as u16))),
                4 => r.uint(4, big).map(|v| float32(f32::from_bits(v as u32))),
                8 => r.uint(8, big).map(|v| float(f64::from_bits(v))),
                _ => None,
            }
            .unwrap_or_else(|| blob(b)),
            Kind::Str(spaces) => {
                let s = text(b);
                clip(if *spaces { s.trim_end_matches(' ') } else { &s })
            }
            Kind::VlenStr | Kind::Vlen(_) => {
                let got = (|| {
                    let n = r.le32()?;
                    let at = self.addr(&mut r)?;
                    let index = r.le32()?;
                    Some((n, self.global(at, index)))
                })();
                match (&t.kind, got) {
                    (_, None) => "?".to_string(),
                    (Kind::VlenStr, Some((n, data))) => {
                        let data = data.unwrap_or(&[]);
                        clip(&String::from_utf8_lossy(&data[..data.len().min(n as usize)]))
                    }
                    (Kind::Vlen(base), Some((n, data))) if depth < 8 => {
                        self.list(base, data.unwrap_or(&[]), u64::from(n), depth + 1)
                    }
                    _ => "…".to_string(),
                }
            }
            Kind::Enum(base, names) => match names.iter().find(|(_, v)| v.as_slice() == b) {
                Some((name, _)) => name.clone(),
                None => self.show(base, b, depth + 1),
            },
            Kind::Compound(members) if depth < 8 => {
                let parts: Vec<String> = members
                    .iter()
                    .take(32)
                    .map(|(name, at, ty)| {
                        let v = b.get(*at..at + ty.size).map_or("?".to_string(), |b| self.show(ty, b, depth + 1));
                        format!("{name}: {v}")
                    })
                    .collect();
                format!("{{{}{}}}", parts.join(", "), if members.len() > 32 { ", …" } else { "" })
            }
            Kind::Array(dims, base) if depth < 8 => {
                let n = dims.iter().fold(1u64, |a, d| a.saturating_mul(u64::from(*d)));
                self.list(base, b, n, depth + 1)
            }
            Kind::Complex(base) => match (b.get(..base.size), b.get(base.size..2 * base.size)) {
                (Some(re), Some(im)) => {
                    format!("{} + {}i", self.show(base, re, depth + 1), self.show(base, im, depth + 1))
                }
                _ => "?".to_string(),
            },
            Kind::Ref => match self.addr(&mut r) {
                Some(UNDEF) | Some(0) | None => "null reference".to_string(),
                Some(at) => format!("→ <{at:x}>"),
            },
            Kind::Time | Kind::Bits | Kind::Opaque(_) | Kind::Compound(_) | Kind::Array(..) => {
                let hex: Vec<String> = b.iter().take(16).map(|c| format!("{c:02x}")).collect();
                format!("{}{}", hex.join(" "), if b.len() > 16 { " …" } else { "" })
            }
        }
    }

    /// The first of `count` elements packed in `b`, as a list.
    fn list(&self, t: &Type, b: &[u8], count: u64, depth: usize) -> String {
        if t.size == 0 {
            return "[]".to_string();
        }
        // An array of single characters reads as its text.
        let shown: Vec<String> =
            b.chunks_exact(t.size).take(PEEK.min(count as usize)).map(|e| self.show(t, e, depth)).collect();
        format!("[{}{}]", shown.join(", "), if count > shown.len() as u64 { ", …" } else { "" })
    }

    /// An attribute's value: the one element, or the first of many.
    pub fn attr_value(&self, a: &Attr) -> String {
        match &a.dims {
            None => "null".to_string(),
            Some(d) if d.is_empty() => self.show(&a.ty, a.data, 0),
            Some(d) => {
                let n = d.iter().product::<u64>();
                if n == 1 { self.show(&a.ty, a.data, 0) } else { self.list(&a.ty, a.data, n, 0) }
            }
        }
    }

    /// The first chunk of a chunked dataset (the one at the origin), its
    /// stored bytes and the filters it skipped; `None` when it was never
    /// written.
    fn first_chunk(&self, index: &Index, chunk: &[u64], elem: usize) -> Result<Chunk<'a>, String> {
        let plain = chunk.iter().try_fold(elem as u64, |a, d| a.checked_mul(*d)).ok_or_else(cut)?;
        let rank = chunk.len();
        let get = |at: u64, n: u64| -> Result<Chunk<'a>, String> {
            if at == UNDEF {
                return Ok(None);
            }
            if n > CHUNK_CAP {
                return Err(format!("chunks of {} are too large to show values of", util::size(n)));
            }
            Ok(Some((self.bytes(at, n as usize).ok_or_else(cut)?, 0)))
        };
        // The bytes a stored chunk size takes in the newer indexes.
        let size_len = (1 + (log2(plain.max(1)) as usize + 8) / 8).min(8);
        if let Index::BtreeV1(UNDEF) | Index::Fixed(UNDEF) | Index::Extensible(UNDEF) | Index::BtreeV2(UNDEF) = *index {
            return Ok(None);
        }
        match *index {
            Index::Single(at, size) => get(at, size.unwrap_or(plain)),
            Index::Implicit(at) => get(at, plain),
            Index::BtreeV1(mut at) => {
                for _ in 0..32 {
                    if at == UNDEF {
                        return Ok(None);
                    }
                    self.step()?;
                    let key = 8 + 8 * (rank + 1);
                    let b =
                        self.bytes(at, 8 + 2 * self.o + key + self.o).filter(|b| b.starts_with(b"TREE") && b[4] == 1);
                    let b = b.ok_or("a chunk index without its signature")?;
                    let (level, n) = (b[5], u16::from_le_bytes([b[6], b[7]]));
                    if n == 0 {
                        return Ok(None);
                    }
                    let mut r = Rd::at(b, 8 + 2 * self.o);
                    let (size, mask) = (r.le32().ok_or_else(cut)?, r.le32().ok_or_else(cut)?);
                    let origin = (0..rank).all(|_| r.le64() == Some(0));
                    let child = self.addr(&mut Rd::at(b, 8 + 2 * self.o + key)).ok_or_else(cut)?;
                    if level == 0 {
                        return if origin { Ok(get(child, u64::from(size))?.map(|c| (c.0, mask))) } else { Ok(None) };
                    }
                    at = child;
                }
                Err("a chunk index nested too deep".to_string())
            }
            Index::Fixed(at) => {
                self.step()?;
                let h = self
                    .bytes(at, 8 + self.l + self.o)
                    .filter(|h| h.starts_with(b"FAHD"))
                    .ok_or("a chunk index without its signature")?;
                let (client, entry, bits) = (h[5], h[6] as usize, u32::from(h[7]));
                let mut r = Rd::at(h, 8);
                let (max, data) = (self.len(&mut r).ok_or_else(cut)?, self.addr(&mut r).ok_or_else(cut)?);
                if data == UNDEF {
                    return Ok(None);
                }
                let page = 1u64.checked_shl(bits).unwrap_or(u64::MAX);
                let skip = if max > page { (max.div_ceil(page) as usize).div_ceil(8) + 4 } else { 0 };
                let b =
                    self.bytes(data, 6 + self.o + skip + entry).filter(|b| b.starts_with(b"FADB")).ok_or_else(cut)?;
                self.element(&b[6 + self.o + skip..], client == 1, entry, &get, plain)
            }
            Index::Extensible(at) => {
                self.step()?;
                let h = self
                    .bytes(at, 12 + 6 * self.l + self.o)
                    .filter(|h| h.starts_with(b"EAHD"))
                    .ok_or("a chunk index without its signature")?;
                let (client, entry, inline) = (h[5], h[6] as usize, h[8]);
                let block = self.addr(&mut Rd::at(h, 12 + 6 * self.l)).ok_or_else(cut)?;
                if block == UNDEF {
                    return Ok(None);
                }
                if inline == 0 {
                    return Err("an extensible chunk index with no first elements: values not shown".to_string());
                }
                let b = self.bytes(block, 6 + self.o + entry).filter(|b| b.starts_with(b"EAIB")).ok_or_else(cut)?;
                self.element(&b[6 + self.o..], client == 1, entry, &get, plain)
            }
            Index::BtreeV2(at) => {
                self.step()?;
                let h = self
                    .bytes(at, 16 + self.o + 2)
                    .filter(|h| h.starts_with(b"BTHD"))
                    .ok_or("a chunk index without its signature")?;
                let mut r = Rd::at(h, 5);
                let kind = r.u8().ok_or_else(cut)?;
                let (node, rec, depth) = (
                    u64::from(r.le32().ok_or_else(cut)?),
                    u64::from(r.le16().ok_or_else(cut)?),
                    r.le16().ok_or_else(cut)?,
                );
                r.skip(2).ok_or_else(cut)?;
                let mut at = self.addr(&mut r).ok_or_else(cut)?;
                let mut count = u64::from(r.le16().ok_or_else(cut)?);
                if at == UNDEF || count == 0 {
                    return Ok(None);
                }
                if rec == 0 || node < 16 || depth > 16 {
                    return Err("a chunk index whose sizes make no sense".to_string());
                }
                // The most records a node of each depth holds, which
                // says how wide the counts in its parent are.
                let mut max = vec![(node - 10) / rec];
                let mut total = vec![max[0]];
                for d in 1..=depth as usize {
                    let ptr = self.o as u64
                        + bytes_for(max[d - 1]) as u64
                        + if d > 1 { bytes_for(total[d - 1]) as u64 } else { 0 };
                    let m = (node.saturating_sub(10 + ptr)) / (rec + ptr);
                    max.push(m);
                    total.push((m + 1).saturating_mul(total[d - 1]).saturating_add(m));
                }
                for d in (1..=depth as usize).rev() {
                    self.step()?;
                    let skip = 6 + usize::try_from(count.checked_mul(rec).ok_or_else(cut)?).map_err(|_| cut())?;
                    let width = bytes_for(max[d - 1]);
                    let b = self.bytes(at, skip + self.o + width).filter(|b| b.starts_with(b"BTIN")).ok_or_else(cut)?;
                    let mut r = Rd::at(b, skip);
                    at = self.addr(&mut r).ok_or_else(cut)?;
                    count = r.uint(width, false).ok_or_else(cut)?;
                }
                let b = self.bytes(at, 6 + rec as usize).filter(|b| b.starts_with(b"BTLF")).ok_or_else(cut)?;
                let mut r = Rd::at(b, 6);
                let chunk_at = self.addr(&mut r).ok_or_else(cut)?;
                let (size, mask) = if kind == 11 {
                    (r.uint(size_len, false).ok_or_else(cut)?, r.le32().ok_or_else(cut)?)
                } else {
                    (plain, 0)
                };
                let origin = (0..rank).all(|_| r.le64() == Some(0));
                if origin { Ok(get(chunk_at, size)?.map(|c| (c.0, mask))) } else { Ok(None) }
            }
        }
    }

    /// The chunk an index's first element names.
    fn element(
        &self,
        b: &[u8],
        filtered: bool,
        entry: usize,
        get: &dyn Fn(u64, u64) -> Result<Chunk<'a>, String>,
        plain: u64,
    ) -> Result<Chunk<'a>, String> {
        let mut r = Rd::new(b);
        let at = self.addr(&mut r).ok_or_else(cut)?;
        if !filtered {
            return get(at, plain);
        }
        let size = r.uint(entry.saturating_sub(self.o + 4), false).ok_or_else(cut)?;
        let mask = r.le32().ok_or_else(cut)?;
        Ok(get(at, size)?.map(|c| (c.0, mask)))
    }

    /// The first values of a dataset: at most [`PEEK`], in the dataset's
    /// own order.
    fn peek(
        &self,
        t: &Type,
        dims: &[u64],
        layout: &Layout<'a>,
        filters: &[(u16, Vec<u32>)],
    ) -> Result<Vec<String>, String> {
        let total = dims.iter().try_fold(1u64, |a, d| a.checked_mul(*d)).unwrap_or(u64::MAX);
        let want = (PEEK as u64).min(total) as usize;
        if want == 0 || t.size == 0 {
            return Ok(Vec::new());
        }
        let shown = |b: &[u8]| b.chunks_exact(t.size).take(want).map(|e| self.show(t, e, 0)).collect::<Vec<_>>();
        match layout {
            Layout::Compact(data) => Ok(shown(data)),
            Layout::Contiguous(UNDEF) => Ok(Vec::new()),
            Layout::Contiguous(at) => Ok(shown(self.bytes(*at, want * t.size).ok_or_else(cut)?)),
            Layout::Virtual => Err("a virtual dataset: its values live in other files".to_string()),
            Layout::Chunked(index, chunk) => {
                if chunk.len() != dims.len() || chunk.contains(&0) {
                    return Err("chunks that do not fit the dataset's shape".to_string());
                }
                let Some((stored, mask)) = self.first_chunk(index, chunk, t.size)? else { return Ok(Vec::new()) };
                let plain = chunk.iter().try_fold(t.size as u64, |a, d| a.checked_mul(*d)).ok_or_else(cut)?;
                let data = unfilter(stored, filters, mask, plain)?;
                // The dataset's first elements, where the first chunk holds them.
                let mut out = Vec::new();
                let mut at = vec![0u64; dims.len()];
                'each: for _ in 0..want {
                    let mut off = 0u64;
                    for (i, c) in chunk.iter().enumerate() {
                        if at[i] >= *c {
                            break 'each;
                        }
                        off = off * c + at[i];
                    }
                    let Some(e) = usize::try_from(off).ok().and_then(|o| data.get(o * t.size..(o + 1) * t.size)) else {
                        break;
                    };
                    out.push(self.show(t, e, 0));
                    for i in (0..dims.len()).rev() {
                        at[i] += 1;
                        if at[i] < dims[i] {
                            break;
                        }
                        at[i] = 0;
                    }
                }
                Ok(out)
            }
        }
    }
}

/// A fractal heap's shape.
struct Heap {
    width: u64,
    start: u64,
    /// The rows that hold direct blocks.
    max_rows: u32,
    /// A direct block's header, and an indirect block's.
    head: usize,
    ihead: usize,
}

/// A text value, cut when it is very long.
fn clip(s: &str) -> String {
    if s.chars().count() > TEXT_CAP {
        format!("{}…", s.chars().take(TEXT_CAP).collect::<String>())
    } else {
        s.to_string()
    }
}

/// A chunk's bytes with its filters undone, last applied first.
fn unfilter(stored: &[u8], filters: &[(u16, Vec<u32>)], mask: u32, plain: u64) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut data = stored.to_vec();
    for (i, (id, params)) in filters.iter().enumerate().rev() {
        if i < 32 && mask & (1 << i) != 0 {
            continue;
        }
        data = match id {
            1 => {
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(&data[..])
                    .take(plain.saturating_add(4).min(CHUNK_CAP))
                    .read_to_end(&mut out)
                    .map_err(|e| format!("a chunk's gzip data: {e}"))?;
                out
            }
            2 => {
                let n = params.first().map_or(0, |n| *n as usize);
                if n > 1 && data.len() >= n {
                    let count = data.len() / n;
                    let mut out = data.clone();
                    for e in 0..count {
                        for b in 0..n {
                            out[e * n + b] = data[b * count + e];
                        }
                    }
                    out
                } else {
                    data
                }
            }
            3 => {
                data.truncate(data.len().saturating_sub(4));
                data
            }
            32015 => {
                let out = crate::archive::unzstd(&data)?;
                if out.len() as u64 > CHUNK_CAP {
                    return Err("a chunk too large to show values of".to_string());
                }
                out
            }
            other => return Err(format!("packed with {}: values not shown", filter_name(*other))),
        };
    }
    Ok(data)
}

/// A filter's name by its registered number.
fn filter_name(id: u16) -> String {
    match id {
        1 => "gzip".to_string(),
        2 => "shuffle".to_string(),
        3 => "fletcher32".to_string(),
        4 => "szip".to_string(),
        5 => "nbit".to_string(),
        6 => "scale-offset".to_string(),
        307 => "bzip2".to_string(),
        32000 => "lzf".to_string(),
        32001 => "blosc".to_string(),
        32004 => "lz4".to_string(),
        32008 => "bitshuffle".to_string(),
        32013 => "zfp".to_string(),
        32015 => "zstd".to_string(),
        32026 => "blosc2".to_string(),
        other => format!("filter {other}"),
    }
}

/// A dataspace message's dimensions: empty for a scalar, `None` for the
/// null space.
fn dataspace(b: &[u8], l: usize) -> Option<Option<Vec<u64>>> {
    let mut r = Rd::new(b);
    let (version, rank, _flags) = (r.u8()?, r.u8()? as usize, r.u8()?);
    match version {
        1 => r.skip(5)?,
        2 => {
            if r.u8()? == 2 {
                return Some(None);
            }
        }
        _ => return None,
    }
    if rank > 32 {
        return None;
    }
    let mut dims = Vec::with_capacity(rank);
    for _ in 0..rank {
        dims.push(r.uint(l, false)?);
    }
    Some(Some(dims))
}

/// A datatype message: the type, and the bytes it took.
fn parse_type(b: &[u8], depth: usize) -> Option<(Type, usize)> {
    if depth > 16 {
        return None;
    }
    let mut r = Rd::new(b);
    let head = r.u8()?;
    let (class, version) = (head & 15, head >> 4);
    let bits = [r.u8()?, r.u8()?, r.u8()?];
    let size = r.le32()? as usize;
    let big = bits[0] & 1 != 0;
    let pad8 = |n: usize| n.div_ceil(8) * 8;
    // A NUL-ended name: padded to eight bytes before version 3.
    let name = |r: &mut Rd| -> Option<String> {
        let start = r.i;
        let s = r.until(0)?;
        let s = String::from_utf8_lossy(s).into_owned();
        if version < 3 {
            let used = r.i - start;
            r.skip(pad8(used) - used)?;
        }
        Some(s)
    };
    let kind = match class {
        0 => {
            r.skip(4)?;
            Kind::Int(bits[0] & 8 != 0)
        }
        1 => {
            r.skip(12)?;
            Kind::Float
        }
        2 => {
            r.skip(2)?;
            Kind::Time
        }
        3 => Kind::Str(bits[0] & 15 == 2),
        4 => {
            r.skip(4)?;
            Kind::Bits
        }
        5 => {
            let n = bits[0] as usize;
            Kind::Opaque(text(r.take(n)?))
        }
        6 => {
            let count = u16::from_le_bytes([bits[0], bits[1]]) as usize;
            let mut members = Vec::new();
            for _ in 0..count {
                let label = name(&mut r)?;
                let at =
                    if version >= 3 { r.uint(bytes_for(size as u64), false)? as usize } else { r.le32()? as usize };
                if version == 1 {
                    r.skip(1 + 3 + 4 + 4 + 16)?;
                }
                let (ty, used) = parse_type(r.b.get(r.i..)?, depth + 1)?;
                r.skip(used)?;
                if at.checked_add(ty.size)? > size {
                    return None;
                }
                members.push((label, at, ty));
            }
            Kind::Compound(members)
        }
        7 => Kind::Ref,
        8 => {
            let count = u16::from_le_bytes([bits[0], bits[1]]) as usize;
            let (base, used) = parse_type(r.b.get(r.i..)?, depth + 1)?;
            r.skip(used)?;
            let names: Vec<String> = (0..count).map(|_| name(&mut r)).collect::<Option<_>>()?;
            let mut members = Vec::new();
            for n in names {
                members.push((n, r.take(base.size)?.to_vec()));
            }
            Kind::Enum(Box::new(base), members)
        }
        9 => {
            let (base, used) = parse_type(r.b.get(r.i..)?, depth + 1)?;
            r.skip(used)?;
            if bits[0] & 15 == 1 { Kind::VlenStr } else { Kind::Vlen(Box::new(base)) }
        }
        10 => {
            let rank = r.u8()? as usize;
            if version < 3 {
                r.skip(3)?;
            }
            let dims: Vec<u32> = (0..rank).map(|_| r.le32()).collect::<Option<_>>()?;
            if version < 3 {
                r.skip(4 * rank)?;
            }
            let (base, used) = parse_type(r.b.get(r.i..)?, depth + 1)?;
            r.skip(used)?;
            Kind::Array(dims, Box::new(base))
        }
        11 => {
            let (base, used) = parse_type(r.b.get(r.i..)?, depth + 1)?;
            r.skip(used)?;
            Kind::Complex(Box::new(base))
        }
        _ => return None,
    };
    Some((Type { size, big, kind }, r.i))
}

impl Type {
    /// The type as a person names it: `int32`, `float64`, `string`.
    pub fn name(&self) -> String {
        let order = if self.big && self.size > 1 { " (big-endian)" } else { "" };
        match &self.kind {
            Kind::Int(signed) => format!("{}int{}{order}", if *signed { "" } else { "u" }, self.size * 8),
            Kind::Float => format!("float{}{order}", self.size * 8),
            Kind::Time => "time".to_string(),
            Kind::Str(_) => format!("string({})", self.size),
            Kind::Bits => format!("bitfield{}", self.size * 8),
            Kind::Opaque(tag) if tag.is_empty() => format!("opaque({})", self.size),
            Kind::Opaque(tag) => format!("opaque({}, {tag})", self.size),
            Kind::Compound(m) => {
                let parts: Vec<String> = m.iter().take(12).map(|(n, _, t)| format!("{n}: {}", t.name())).collect();
                format!("compound {{{}{}}}", parts.join(", "), if m.len() > 12 { ", …" } else { "" })
            }
            Kind::Ref => "reference".to_string(),
            Kind::Enum(base, m) => {
                let names: Vec<&str> = m.iter().take(8).map(|(n, _)| n.as_str()).collect();
                format!("enum {} ({}{})", base.name(), names.join(", "), if m.len() > 8 { ", …" } else { "" })
            }
            Kind::VlenStr => "string".to_string(),
            Kind::Vlen(base) => format!("list of {}", base.name()),
            Kind::Complex(base) => format!("complex{}", base.size * 16),
            Kind::Array(dims, base) => {
                format!("{}[{}]", base.name(), dims.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(" × "))
            }
        }
    }

    /// A compound type's members: name and type.
    pub fn members(&self) -> Option<Vec<(&str, &Type)>> {
        match &self.kind {
            Kind::Compound(m) => Some(m.iter().map(|(n, _, t)| (n.as_str(), t)).collect()),
            _ => None,
        }
    }
}

/// A shape as a person writes it: `100 × 3`, `scalar`.
pub fn shape(dims: &Option<Vec<u64>>) -> String {
    match dims {
        None => "empty".to_string(),
        Some(d) if d.is_empty() => "scalar".to_string(),
        Some(d) => d.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(" × "),
    }
}

/// A data layout message.
fn layout<'a>(f: &File<'a>, b: &'a [u8]) -> Option<Layout<'a>> {
    let mut r = Rd::new(b);
    let version = r.u8()?;
    if version < 3 {
        let (rank, class) = (r.u8()? as usize, r.u8()?);
        r.skip(5)?;
        let at = if class != 0 { f.addr(&mut r)? } else { UNDEF };
        let dims: Vec<u64> = (0..rank).map(|_| r.le32().map(u64::from)).collect::<Option<_>>()?;
        return Some(match class {
            0 => {
                let n = r.le32()? as usize;
                Layout::Compact(r.take(n)?)
            }
            1 => Layout::Contiguous(at),
            _ => Layout::Chunked(Index::BtreeV1(at), dims[..rank.checked_sub(1)?].to_vec()),
        });
    }
    let class = r.u8()?;
    Some(match (class, version) {
        (0, _) => {
            let n = r.le16()? as usize;
            Layout::Compact(r.take(n)?)
        }
        (1, _) => Layout::Contiguous(f.addr(&mut r)?),
        (2, 3) => {
            let rank = r.u8()? as usize;
            let at = f.addr(&mut r)?;
            let dims: Vec<u64> = (0..rank).map(|_| r.le32().map(u64::from)).collect::<Option<_>>()?;
            Layout::Chunked(Index::BtreeV1(at), dims[..rank.checked_sub(1)?].to_vec())
        }
        (2, _) => {
            let (flags, rank, enc) = (r.u8()?, r.u8()? as usize, r.u8()? as usize);
            let dims: Vec<u64> = (0..rank).map(|_| r.uint(enc, false)).collect::<Option<_>>()?;
            let dims = dims[..rank.checked_sub(1)?].to_vec();
            let index = match r.u8()? {
                1 => {
                    let size = if flags & 2 != 0 {
                        let n = f.len(&mut r)?;
                        r.skip(4)?;
                        Some(n)
                    } else {
                        None
                    };
                    Index::Single(f.addr(&mut r)?, size)
                }
                2 => Index::Implicit(f.addr(&mut r)?),
                3 => {
                    r.skip(1)?;
                    Index::Fixed(f.addr(&mut r)?)
                }
                4 => {
                    r.skip(5)?;
                    Index::Extensible(f.addr(&mut r)?)
                }
                5 => {
                    r.skip(6)?;
                    Index::BtreeV2(f.addr(&mut r)?)
                }
                _ => return None,
            };
            Layout::Chunked(index, dims)
        }
        _ => Layout::Virtual,
    })
}

/// A filter pipeline message: each filter's number and its settings.
fn filters(b: &[u8]) -> Option<Vec<(u16, Vec<u32>)>> {
    let mut r = Rd::new(b);
    let (version, count) = (r.u8()?, r.u8()?);
    if version == 1 {
        r.skip(6)?;
    }
    let mut out = Vec::new();
    for _ in 0..count {
        let id = r.le16()?;
        let name = if version == 1 || id >= 256 { r.le16()? as usize } else { 0 };
        let _flags = r.le16()?;
        let n = r.le16()? as usize;
        r.skip(if version == 1 { name.div_ceil(8) * 8 } else { name })?;
        let params: Vec<u32> = (0..n).map(|_| r.le32()).collect::<Option<_>>()?;
        if version == 1 && n % 2 == 1 {
            r.skip(4)?;
        }
        out.push((id, params));
    }
    Some(out)
}

/// What a walk has counted.
#[derive(Default)]
struct Tally {
    groups: usize,
    datasets: usize,
    total: usize,
    /// The groups the walk is inside, and each object's address and path.
    here: Vec<String>,
    paths: std::collections::HashMap<u64, String>,
}

/// The tree of everything under the group at `addr`.
fn walk(f: &File, addr: u64, depth: usize, seen: &mut HashSet<u64>, out: &mut Vec<Node>, tally: &mut Tally) {
    let msgs = match f.messages(addr) {
        Ok(m) => m,
        Err(why) => {
            push(out, tally, Node::new(depth, "?", format!("not read: {why}")));
            return;
        }
    };
    attributes(f, &msgs, depth, out, tally);
    let links = match f.links(&msgs) {
        Ok(l) => l,
        Err(why) => {
            push(out, tally, Node::new(depth, "?", format!("links not read: {why}")));
            return;
        }
    };
    for (name, link) in links {
        match link {
            Link::Soft(to) => push(out, tally, Node::new(depth, name, format!("link to {to}"))),
            Link::External(to) => push(out, tally, Node::new(depth, name, format!("link to another file: {to}"))),
            Link::Hard(at) => object(f, &name, at, depth, seen, out, tally),
        }
    }
}

fn push(out: &mut Vec<Node>, tally: &mut Tally, node: Node) {
    tally.total += 1;
    if out.len() < NODE_CAP {
        out.push(node);
    }
}

/// An object's attributes, each a node.
fn attributes(f: &File, msgs: &[Msg], depth: usize, out: &mut Vec<Node>, tally: &mut Tally) {
    for a in f.attrs(msgs) {
        let kind = if a.dims.as_ref().is_some_and(|d| d.is_empty()) {
            String::new()
        } else {
            format!("  ({} · {})", a.ty.name(), shape(&a.dims))
        };
        push(out, tally, Node::new(depth, format!("@{}", a.name), format!("{}{kind}", f.attr_value(&a))));
    }
}

/// One linked object: a group and what is under it, a dataset, or a
/// named type.
fn object(
    f: &File,
    name: &str,
    at: u64,
    depth: usize,
    seen: &mut HashSet<u64>,
    out: &mut Vec<Node>,
    tally: &mut Tally,
) {
    tally.paths.entry(at).or_insert_with(|| {
        format!("/{}", tally.here.iter().map(String::as_str).chain([name]).collect::<Vec<_>>().join("/"))
    });
    if !seen.insert(at) {
        push(out, tally, Node::new(depth, name, "the same object as one above"));
        return;
    }
    let msgs = match f.messages(at) {
        Ok(m) => m,
        Err(why) => return push(out, tally, Node::new(depth, name, format!("not read: {why}"))),
    };
    let find = |kind: u16| msgs.iter().find(|m| m.kind == kind);
    let ty = find(3).map(|m| f.datatype(m.data, m.flags & 2 != 0));
    match (ty, find(8)) {
        (Some(ty), Some(lay)) => {
            tally.datasets += 1;
            let dims = find(1).and_then(|m| dataspace(m.data, f.l)).unwrap_or(None);
            let pipeline = find(0x0b).and_then(|m| filters(m.data)).unwrap_or_default();
            let lay = layout(f, lay.data);
            let stored = match &lay {
                Some(Layout::Compact(_)) => "compact".to_string(),
                Some(Layout::Contiguous(_)) => String::new(),
                Some(Layout::Chunked(_, c)) => {
                    let by: Vec<String> = pipeline.iter().map(|p| filter_name(p.0)).collect();
                    let chunks = c.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(" × ");
                    format!("chunks of {chunks}{}{}", if by.is_empty() { "" } else { ", " }, by.join(" + "))
                }
                Some(Layout::Virtual) => "virtual".to_string(),
                None => "layout not read".to_string(),
            };
            let (type_name, peek) = match &ty {
                Ok(t) => {
                    let peek = match (&lay, &dims) {
                        (Some(lay), Some(d)) => f.peek(t, d, lay, &pipeline),
                        _ => Ok(Vec::new()),
                    };
                    (t.name(), peek)
                }
                Err(why) => (
                    format!("type not read: {why}"),
                    Err("a dataset whose type is not read shows no values".to_string()),
                ),
            };
            let mut value = format!("{type_name} · {}", shape(&dims));
            if !stored.is_empty() {
                value.push_str(&format!(" · {stored}"));
            }
            push(out, tally, Node::new(depth, name, value));
            attributes(f, &msgs, depth + 1, out, tally);
            let count = dims.as_ref().map_or(0, |d| d.iter().fold(1u64, |a, n| a.saturating_mul(*n)));
            match peek {
                Ok(v) if v.is_empty() && count > 0 => {
                    push(out, tally, Node::new(depth + 1, "values", "none written: every one is the fill value"))
                }
                Ok(v) if v.is_empty() => {}
                Ok(v) => {
                    let more = if count > v.len() as u64 { ", …" } else { "" };
                    let label = if count == 1 { "value" } else { "values" };
                    push(out, tally, Node::new(depth + 1, label, format!("{}{more}", v.join(", "))));
                }
                Err(why) => f.untold(why),
            }
        }
        (Some(ty), None) => {
            let name_of = ty.map_or_else(|why| format!("not read: {why}"), |t| t.name());
            push(out, tally, Node::new(depth, name, format!("named type · {name_of}")));
            attributes(f, &msgs, depth + 1, out, tally);
        }
        _ => {
            tally.groups += 1;
            push(out, tally, Node::new(depth, name, "group"));
            if depth + 1 >= DEPTH {
                push(out, tally, Node::new(depth + 1, "…", "nested deeper than is shown"));
            } else if out.len() < NODE_CAP {
                tally.here.push(name.to_string());
                walk(f, at, depth + 1, seen, out, tally);
                tally.here.pop();
            }
        }
    }
}

/// A value with each reference's address replaced by the path of the
/// object it names.
fn named(value: &str, paths: &std::collections::HashMap<u64, String>) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(at) = rest.find("→ <") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + "→ <".len()..];
        let end = tail.find('>').unwrap_or(tail.len());
        let addr = u64::from_str_radix(&tail[..end], 16).ok();
        match addr.and_then(|a| paths.get(&a)) {
            Some(path) => out.push_str(&format!("→ {path}")),
            None => out.push_str(&format!("→ the object at {:#x}", addr.unwrap_or(0))),
        }
        rest = tail.get(end + 1..).unwrap_or("");
    }
    out.push_str(rest);
    out
}

/// Every root attribute's name and value: what tells a NetCDF-4, a
/// Keras or a MATLAB file from any other.
pub fn root_attrs(input: &Input) -> Vec<(String, String)> {
    let Ok(f) = File::open(input) else { return Vec::new() };
    let Ok(msgs) = f.messages(f.root) else { return Vec::new() };
    f.attrs(&msgs).iter().map(|a| (a.name.clone(), f.attr_value(a))).collect()
}

/// The file as its tree.
pub fn tree(input: &Input) -> Result<View, String> {
    let f = File::open(input)?;
    let (mut out, mut tally, mut seen) = (Vec::new(), Tally::default(), HashSet::new());
    seen.insert(f.root);
    tally.paths.insert(f.root, "/".to_string());
    f.messages(f.root)?;
    walk(&f, f.root, 0, &mut seen, &mut out, &mut tally);
    for node in out.iter_mut().filter(|n| n.value.contains("→ <")) {
        node.value = named(&node.value, &tally.paths);
    }
    let mut view = View::new(Body::Tree { nodes: out })
        .summary(format!(
            "{}, {}",
            util::counted(tally.datasets, "dataset", "datasets"),
            util::counted(tally.groups, "group", "groups")
        ))
        .meta("superblock", format!("version {}", f.version));
    if f.user > 0 {
        let head = input.at(0, 116.min(f.user as usize)).map(text).unwrap_or_default();
        if head.starts_with("MATLAB") {
            view = view.meta("written by", head.trim().to_string()).note(
                "a MATLAB 7.3 file: each variable is a dataset, its MATLAB class in an attribute; a matrix is stored \
                 column by column, so its shape reads reversed",
            );
        } else {
            view = view.meta("user block", util::size(f.user));
        }
    }
    if let Body::Tree { nodes } = &view.body
        && nodes.iter().any(|n| n.depth == 0 && n.label == "@_NCProperties")
    {
        view = view.note("a NetCDF-4 file: its variables are datasets, its dimensions the datasets they point at");
    }
    if tally.total > NODE_CAP {
        view = view.note(format!("{} entries: the first {NODE_CAP} are shown", tally.total));
    }
    for why in f.untold.borrow().iter() {
        view = view.note(why.clone());
    }
    if let Some(note) = input.cut_note() {
        view = view.note(note);
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A version 2 object header of `msgs` (each a type and its bytes).
    fn header(msgs: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (kind, data) in msgs {
            body.push(*kind);
            body.extend((data.len() as u16).to_le_bytes());
            body.push(0);
            body.extend(data);
        }
        let mut out = b"OHDR\x02\x01".to_vec();
        out.extend((body.len() as u16).to_le_bytes());
        out.extend(body);
        out.extend([0; 4]);
        out
    }

    fn link(name: &str, at: u64) -> (u8, Vec<u8>) {
        let mut m = vec![1, 0, name.len() as u8];
        m.extend(name.as_bytes());
        m.extend(at.to_le_bytes());
        (6, m)
    }

    const INT32: [u8; 12] = [0x10, 8, 0, 0, 4, 0, 0, 0, 0, 0, 32, 0];

    /// A file whose root holds `/numbers` (three int32, compact, with an
    /// attribute) and, when `cycle`, a link back to the root.
    fn sample(cycle: bool) -> Vec<u8> {
        let mut attr = vec![3, 0, 5, 0, 12, 0, 4, 0, 0];
        attr.extend(b"unit\0");
        attr.extend(INT32);
        attr.extend([2, 0, 0, 0]);
        attr.extend(7i32.to_le_bytes());
        let mut space = vec![2, 1, 0, 1];
        space.extend(3u64.to_le_bytes());
        let mut lay = vec![3, 0, 12, 0];
        for v in [10i32, -20, 30] {
            lay.extend(v.to_le_bytes());
        }
        let data = header(&[(1, space), (3, INT32.to_vec()), (8, lay), (12, attr)]);
        let root = |at: u64| {
            let mut links = vec![link("numbers", at)];
            if cycle {
                links.push(link("self", 48));
            }
            header(&links)
        };
        let at = 48 + root(0).len() as u64;
        let mut out = SIG.to_vec();
        out.extend([2, 8, 8, 0]);
        out.extend(0u64.to_le_bytes());
        out.extend(u64::MAX.to_le_bytes());
        out.extend((at + data.len() as u64).to_le_bytes());
        out.extend(48u64.to_le_bytes());
        out.extend([0; 4]);
        out.extend(root(at));
        out.extend(data);
        out
    }

    fn nodes(bytes: &[u8]) -> Vec<(usize, String, String)> {
        match tree(&Input::of("x.h5", bytes)).unwrap().body {
            Body::Tree { nodes } => nodes.into_iter().map(|n| (n.depth, n.label, n.value)).collect(),
            _ => panic!("not a tree"),
        }
    }

    #[test]
    fn a_dataset_shows_its_type_shape_attributes_and_values() {
        let bytes = sample(false);
        assert_eq!(crate::detect::detect_name(&bytes, "x.h5").format.id, "hdf5");
        let n = nodes(&bytes);
        assert_eq!(n[0], (0, "numbers".to_string(), "int32 · 3 · compact".to_string()));
        assert_eq!(n[1], (1, "@unit".to_string(), "7".to_string()));
        assert_eq!(n[2], (1, "values".to_string(), "10, -20, 30".to_string()));
        let v = tree(&Input::of("x.h5", &bytes)).unwrap();
        assert_eq!(v.summary, "1 dataset, 0 groups");
    }

    #[test]
    fn a_superblock_behind_a_user_block_is_found() {
        let mut bytes = vec![b' '; 512];
        bytes[..6].copy_from_slice(b"MATLAB");
        bytes.extend(sample(false));
        assert_eq!(magic(&bytes).map(|h| h.0), Some("hdf5"));
        assert_eq!(crate::detect::detect_name(&bytes, "x.dat").format.id, "hdf5");
        let v = tree(&Input::of("x.mat", &bytes)).unwrap();
        assert!(v.notes.iter().any(|n| n.contains("MATLAB")), "{:?}", v.notes);
    }

    #[test]
    fn a_group_that_links_to_itself_is_walked_once() {
        let n = nodes(&sample(true));
        assert!(n.iter().any(|n| n.1 == "self" && n.2 == "the same object as one above"), "{n:?}");
    }

    #[test]
    fn a_cut_or_lying_file_never_panics() {
        let bytes = sample(true);
        for end in 0..bytes.len() {
            let _ = tree(&Input::of("x.h5", &bytes[..end]));
        }
        for at in 8..bytes.len() {
            let mut b = bytes.clone();
            b[at] = 0xff;
            let _ = tree(&Input::of("x.h5", &b));
            b[at] = 0;
            let _ = tree(&Input::of("x.h5", &b));
        }
    }
}
