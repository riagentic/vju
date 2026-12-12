//! The small decompressors no crate here carries — LZ4 (frame and legacy),
//! Unix `compress` (LZW) and `pack` (Huffman), lzip, Snappy, LZO1X and
//! lzop's container, MS-DOS `COMPRESS.EXE` (SZDD) — and the doors to the
//! ones a crate does: legacy `.lzma`, Brotli. Each is bounded by
//! [`util::EXPAND_CAP`]: a bomb is refused, never loaded.

use crate::util;

/// An LZ4 frame's bytes: its blocks, stored or compressed, one after the
/// other (a later block may copy from an earlier one). Checksums are
/// skipped, not verified: a preview shows what is there.
pub fn unlz4(b: &[u8]) -> Result<Vec<u8>, String> {
    let cut = || "lz4: the stream is cut".to_string();
    if b.get(..4) != Some(b"\x04\x22\x4d\x18") {
        return Err("lz4: not an LZ4 frame".into());
    }
    let flags = *b.get(4).ok_or_else(cut)?;
    // The frame header: FLG, BD, then a content size and a dictionary id
    // when FLG says so, and one checksum byte.
    let mut at = 7 + if flags & 0x08 != 0 { 8 } else { 0 } + if flags & 0x01 != 0 { 4 } else { 0 };
    let mut out = Vec::new();
    loop {
        let head = u32::from_le_bytes(b.get(at..at + 4).ok_or_else(cut)?.try_into().unwrap_or_default());
        at += 4;
        if head == 0 {
            return Ok(out);
        }
        let len = (head & 0x7fff_ffff) as usize;
        let block = b.get(at..at.saturating_add(len)).ok_or_else(cut)?;
        at += len + if flags & 0x10 != 0 { 4 } else { 0 };
        if head & 0x8000_0000 != 0 {
            out.extend_from_slice(block);
        } else {
            lz4_block(block, &mut out)?;
        }
        if out.len() as u64 > util::EXPAND_CAP {
            return Err(util::too_big("lz4", util::EXPAND_CAP));
        }
    }
}

/// One LZ4 block onto `out`: literals, then a copy from what `out`
/// already holds, again and again; the last sequence is literals alone.
pub(crate) fn lz4_block(b: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
    let bad = || "lz4: a block is damaged".to_string();
    // A length nibble of 15 goes on in the bytes that follow, each adding
    // up to 255.
    let more = |at: &mut usize, mut n: usize| -> Result<usize, String> {
        if n == 15 {
            loop {
                let x = *b.get(*at).ok_or_else(bad)?;
                *at += 1;
                n += x as usize;
                if x != 255 {
                    break;
                }
            }
        }
        Ok(n)
    };
    let mut at = 0usize;
    while at < b.len() {
        let token = b[at];
        at += 1;
        let literals = more(&mut at, (token >> 4) as usize)?;
        out.extend_from_slice(b.get(at..at.saturating_add(literals)).ok_or_else(bad)?);
        at += literals;
        if at >= b.len() {
            break;
        }
        let offset = u16::from_le_bytes(b.get(at..at + 2).ok_or_else(bad)?.try_into().unwrap_or_default()) as usize;
        at += 2;
        let len = more(&mut at, (token & 15) as usize)? + 4;
        if offset == 0 || offset > out.len() {
            return Err(bad());
        }
        if (out.len() + len) as u64 > util::EXPAND_CAP {
            return Err(util::too_big("lz4", util::EXPAND_CAP));
        }
        // A copy may overlap what it writes (offset 1 repeats a byte).
        let from = out.len() - offset;
        for i in 0..len {
            out.push(out[from + i]);
        }
    }
    Ok(())
}

/// A Unix `compress` stream's bytes (`.Z`): LZW with codes of 9 bits
/// growing to the header's maximum, a clear code in block mode — and its
/// one quirk, that a change of code width skips to the next boundary of
/// eight codes.
pub fn unlzw(b: &[u8]) -> Result<Vec<u8>, String> {
    let bad = || "compress: the stream is damaged".to_string();
    if b.get(..2) != Some(b"\x1f\x9d") {
        return Err("compress: not a compress stream".into());
    }
    let flags = *b.get(2).ok_or_else(bad)?;
    let block = flags & 0x80 != 0;
    let max = match flags & 0x1f {
        9 => 10,
        m @ 10..=16 => m as u32,
        _ => return Err("compress: an unknown code width".into()),
    };
    if b.len() < 5 {
        // A header alone is an empty file.
        return if b.len() == 3 { Ok(Vec::new()) } else { Err(bad()) };
    }
    // The table: each code past 255 is an earlier code plus one byte.
    let mut prefix = vec![0u16; 1 << max];
    let mut suffix = vec![0u8; 1 << max];
    let (mut bits, mut mask) = (9u32, 0x1ffu32);
    let mut end: u32 = if block { 256 } else { 255 };
    let mut buf = u32::from(b[3]) | u32::from(b[4]) << 8;
    let mut prev = buf & mask;
    buf >>= bits;
    let mut left = 16 - bits;
    if prev > 255 {
        return Err(bad());
    }
    let mut last = prev as u8;
    let mut out = vec![last];
    let mut stack: Vec<u8> = Vec::new();
    let (mut mark, mut at) = (3usize, 5usize);
    // To the next boundary of eight codes of the width now ending.
    let flush = |at: usize, mark: usize, bits: u32| {
        let rem = (at - mark) % bits as usize;
        if rem == 0 { at } else { at + bits as usize - rem }
    };
    while at < b.len() {
        if end >= mask && bits < max {
            at = flush(at, mark, bits);
            (buf, left, mark) = (0, 0, at);
            bits += 1;
            mask = mask << 1 | 1;
        }
        while left < bits {
            let Some(x) = b.get(at) else { return Ok(out) };
            buf |= u32::from(*x) << left;
            at += 1;
            left += 8;
        }
        let code = buf & mask;
        buf >>= bits;
        left -= bits;
        if code == 256 && block {
            at = flush(at, mark, bits);
            (buf, left, mark) = (0, 0, at);
            (bits, mask, end) = (9, 0x1ff, 255);
            continue;
        }
        let mut walk = code;
        if code > end {
            // The one code not in the table yet: the previous string plus
            // its own first byte.
            if code != end + 1 || prev > end {
                return Err(bad());
            }
            stack.push(last);
            walk = prev;
        }
        while walk >= 256 {
            stack.push(suffix[walk as usize]);
            walk = u32::from(prefix[walk as usize]);
        }
        last = walk as u8;
        stack.push(last);
        if end < mask {
            end += 1;
            prefix[end as usize] = prev as u16;
            suffix[end as usize] = last;
        }
        prev = code;
        out.extend(stack.drain(..).rev());
        if out.len() as u64 > util::EXPAND_CAP {
            return Err(util::too_big("compress", util::EXPAND_CAP));
        }
    }
    Ok(out)
}

/// An LZ4 legacy stream's bytes (`lz4 -l`, the Linux kernel's): blocks of
/// up to 8 MB, each its packed length then its bytes, independent of one
/// another.
pub fn unlz4_legacy(b: &[u8]) -> Result<Vec<u8>, String> {
    let mut at = 4usize;
    let mut out = Vec::new();
    while let Some(len) = b.get(at..at + 4).map(|l| u32::from_le_bytes([l[0], l[1], l[2], l[3]])) {
        // Streams may be joined: another magic starts another one.
        if len == 0x184c_2102 {
            at += 4;
            continue;
        }
        let block = b.get(at + 4..(at + 4).saturating_add(len as usize)).ok_or("lz4: the stream is cut")?;
        // A block copies only from itself.
        let mut one = Vec::new();
        lz4_block(block, &mut one)?;
        out.extend_from_slice(&one);
        if out.len() as u64 > util::EXPAND_CAP {
            return Err(util::too_big("lz4", util::EXPAND_CAP));
        }
        at += 4 + len as usize;
    }
    Ok(out)
}

/// An old Unix `pack` stream's bytes (`.z`, magic `1f 1e`): a Huffman
/// code written as its leaves level by level, the bits read from the top.
pub fn unpack(b: &[u8]) -> Result<Vec<u8>, String> {
    let bad = || "pack: the stream is damaged".to_string();
    if b.get(..2) != Some(b"\x1f\x1e") {
        return Err("pack: not a pack stream".into());
    }
    let size = u32::from_be_bytes(b.get(2..6).ok_or_else(bad)?.try_into().unwrap_or_default()) as u64;
    if size > util::EXPAND_CAP {
        return Err(util::too_big("pack", util::EXPAND_CAP));
    }
    let depth = usize::from(*b.get(6).ok_or_else(bad)?);
    if depth == 0 || depth > 25 {
        return Err(bad());
    }
    // How many leaves each level has; the deepest level's count is
    // written less two, and its last leaf is the end of the stream.
    let mut leaves: Vec<usize> = b.get(7..7 + depth).ok_or_else(bad)?.iter().map(|n| usize::from(*n)).collect();
    leaves[depth - 1] += 1;
    let mut at = 7 + depth;
    let mut base = Vec::with_capacity(depth);
    let mut literals = Vec::new();
    for n in &leaves {
        base.push(literals.len());
        literals.extend_from_slice(b.get(at..at + n).ok_or_else(bad)?);
        at += n;
    }
    leaves[depth - 1] += 1;
    // At each level the inner nodes take the low codes, the leaves the rest.
    let mut parents = vec![0usize; depth];
    let mut nodes = 0usize;
    for level in (0..depth).rev() {
        nodes >>= 1;
        parents[level] = nodes;
        nodes += leaves[level];
    }
    let end = leaves[depth - 1] - 1;
    let mut out = Vec::with_capacity(size as usize);
    let (mut code, mut level) = (0usize, 0usize);
    for byte in &b[at..] {
        for bit in (0..8).rev() {
            code = code << 1 | usize::from(byte >> bit & 1);
            if code >= parents[level] {
                let leaf = code - parents[level];
                if level == depth - 1 && leaf == end {
                    return Ok(out);
                }
                out.push(*literals.get(base[level] + leaf).ok_or_else(bad)?);
                if out.len() as u64 > size {
                    return Err(bad());
                }
                (code, level) = (0, 0);
            } else {
                level += 1;
                if level >= depth {
                    return Err(bad());
                }
            }
        }
    }
    // The end code is optional in practice: the size says when to stop.
    if out.len() as u64 == size { Ok(out) } else { Err(bad()) }
}

/// An lzip file's bytes: each member is an LZMA stream of fixed
/// properties, closed by a marker and a trailer that says its sizes.
pub fn unlzip(b: &[u8]) -> Result<Vec<u8>, String> {
    // The members, found from the file's end by each trailer's own
    // length; a file that does not add up is read as one member.
    let mut spans: Vec<std::ops::Range<usize>> = Vec::new();
    let mut end = b.len();
    while end >= 26 && spans.len() < 1 << 16 {
        let member = u64::from_le_bytes(b[end - 8..end].try_into().unwrap_or_default());
        match usize::try_from(member).ok().and_then(|m| end.checked_sub(m)).filter(|s| b[*s..].starts_with(b"LZIP")) {
            Some(start) if member >= 26 => {
                spans.push(start..end);
                end = start;
            }
            _ => break,
        }
    }
    if end != 0 || spans.is_empty() {
        spans.clear();
        spans.push(0..b.len());
    }
    let mut out = Vec::new();
    for span in spans.into_iter().rev() {
        let m = &b[span];
        if m.len() < 26 || !m.starts_with(b"LZIP\x01") {
            return Err("lzip: not an lzip member".into());
        }
        let base = 1u32.checked_shl(u32::from(m[5] & 31)).ok_or("lzip: an impossible dictionary size")?;
        let dict = base - base / 16 * u32::from(m[5] >> 5);
        // The same stream a `.lzma` holds, under that format's header:
        // lc=3 lp=0 pb=2, the dictionary, and "the size is not said".
        let mut lzma = vec![0x5d];
        lzma.extend_from_slice(&dict.to_le_bytes());
        lzma.extend_from_slice(&[0xff; 8]);
        lzma.extend_from_slice(&m[6..m.len() - 20]);
        let left = util::EXPAND_CAP - out.len() as u64;
        let mut sink = util::Capped::new(&mut out, left);
        lzma_rs::lzma_decompress(&mut std::io::Cursor::new(lzma), &mut sink).map_err(|e| {
            if sink.exceeded() { util::too_big("lzip", util::EXPAND_CAP) } else { format!("lzip: {e}") }
        })?;
    }
    Ok(out)
}

/// A Snappy framed stream's bytes (`.sz`): chunks, each raw or one
/// Snappy block; checksums are skipped, not verified.
pub fn unsnappy(b: &[u8]) -> Result<Vec<u8>, String> {
    let cut = || "snappy: the stream is cut".to_string();
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < b.len() {
        let head = b.get(at..at + 4).ok_or_else(cut)?;
        let len = usize::from(head[1]) | usize::from(head[2]) << 8 | usize::from(head[3]) << 16;
        let chunk = b.get(at + 4..at + 4 + len).ok_or_else(cut)?;
        at += 4 + len;
        match head[0] {
            0x00 => snappy_block(chunk.get(4..).ok_or_else(cut)?, &mut out)?,
            0x01 => out.extend_from_slice(chunk.get(4..).ok_or_else(cut)?),
            // The stream identifier, padding, and chunks a reader may skip.
            0x80..=0xff => {}
            other => return Err(format!("snappy: a chunk of a kind ({other:#x}) no reader may skip")),
        }
        if out.len() as u64 > util::EXPAND_CAP {
            return Err(util::too_big("snappy", util::EXPAND_CAP));
        }
    }
    Ok(out)
}

/// One Snappy block onto `out`: its length, then literals and copies
/// from what the block already wrote.
fn snappy_block(b: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
    let bad = || "snappy: a block is damaged".to_string();
    let (mut at, mut want, mut shift) = (0usize, 0u64, 0u32);
    loop {
        let x = *b.get(at).ok_or_else(bad)?;
        at += 1;
        want |= u64::from(x & 0x7f) << shift;
        shift += 7;
        if x & 0x80 == 0 {
            break;
        }
        if shift > 35 {
            return Err(bad());
        }
    }
    if out.len() as u64 + want > util::EXPAND_CAP {
        return Err(util::too_big("snappy", util::EXPAND_CAP));
    }
    let start = out.len();
    let num = |at: usize, n: usize| -> Result<usize, String> {
        let s = b.get(at..at + n).ok_or_else(bad)?;
        Ok(s.iter().rev().fold(0usize, |acc, x| acc << 8 | usize::from(*x)))
    };
    while at < b.len() {
        let tag = b[at];
        at += 1;
        let (len, offset) = match tag & 3 {
            0 => {
                let mut len = usize::from(tag >> 2);
                if len >= 60 {
                    let n = len - 59;
                    len = num(at, n)?;
                    at += n;
                }
                out.extend_from_slice(b.get(at..at.saturating_add(len + 1)).ok_or_else(bad)?);
                at += len + 1;
                continue;
            }
            1 => {
                at += 1;
                (4 + usize::from(tag >> 2 & 7), usize::from(tag >> 5) << 8 | num(at - 1, 1)?)
            }
            2 => {
                at += 2;
                (1 + usize::from(tag >> 2), num(at - 2, 2)?)
            }
            _ => {
                at += 4;
                (1 + usize::from(tag >> 2), num(at - 4, 4)?)
            }
        };
        if offset == 0 || offset > out.len() - start || (out.len() - start + len) as u64 > want {
            return Err(bad());
        }
        let from = out.len() - offset;
        for i in 0..len {
            out.push(out[from + i]);
        }
    }
    if (out.len() - start) as u64 == want { Ok(()) } else { Err(bad()) }
}

/// One LZO1X block's bytes, never more than `cap`: the compression of
/// lzop, squashfs, the Linux kernel and many firmware images. Literal
/// runs and four kinds of copy, each instruction saying how many literals
/// follow it.
pub fn unlzo1x(b: &[u8], cap: usize) -> Result<Vec<u8>, String> {
    let bad = || "lzo: a block is damaged".to_string();
    let mut out: Vec<u8> = Vec::new();
    let mut ip = 0usize;
    let next = |ip: &mut usize| -> Result<usize, String> {
        let x = *b.get(*ip).ok_or_else(bad)?;
        *ip += 1;
        Ok(usize::from(x))
    };
    // A length of zero goes on: each zero byte adds 255, the byte after
    // them the rest.
    let long = |ip: &mut usize, base: usize| -> Result<usize, String> {
        let mut n = base;
        loop {
            let x = next(ip)?;
            if x != 0 {
                return Ok(n + x);
            }
            n = n.checked_add(255).filter(|n| *n <= cap + 255).ok_or_else(bad)?;
        }
    };
    let literals = |ip: &mut usize, out: &mut Vec<u8>, n: usize| -> Result<(), String> {
        let run = b.get(*ip..ip.checked_add(n).ok_or_else(bad)?).ok_or_else(bad)?;
        if out.len() + n > cap {
            return Err(format!("lzo: a block would unpack past {}", util::size(cap as u64)));
        }
        out.extend_from_slice(run);
        *ip += n;
        Ok(())
    };
    // What came before: 0 a copy with no literals after it, 1–3 a copy
    // with that many, 4 a literal run. It decides what a small
    // instruction byte means.
    let mut state = 0usize;
    if let Some(first) = b.first().filter(|f| **f > 17) {
        let n = usize::from(*first) - 17;
        ip = 1;
        literals(&mut ip, &mut out, n)?;
        state = if n < 4 { n } else { 4 };
    }
    loop {
        let t = next(&mut ip)?;
        let (len, distance, after) = if t < 16 {
            match state {
                0 => {
                    let n = if t == 0 { long(&mut ip, 15)? } else { t };
                    literals(&mut ip, &mut out, n + 3)?;
                    state = 4;
                    continue;
                }
                4 => (3, (t >> 2) + (next(&mut ip)? << 2) + 0x801, t & 3),
                _ => (2, (t >> 2) + (next(&mut ip)? << 2) + 1, t & 3),
            }
        } else if t >= 64 {
            ((t >> 5) + 1, (t >> 2 & 7) + (next(&mut ip)? << 3) + 1, t & 3)
        } else {
            let len = match (t >= 32, t & if t >= 32 { 31 } else { 7 }) {
                (true, 0) => long(&mut ip, 31)?,
                (false, 0) => long(&mut ip, 7)?,
                (_, n) => n,
            } + 2;
            let word = next(&mut ip)? | next(&mut ip)? << 8;
            if t >= 32 {
                (len, (word >> 2) + 1, word & 3)
            } else {
                let far = ((t & 8) << 11) + (word >> 2);
                // A far copy of distance zero is the end of the block.
                if far == 0 {
                    return Ok(out);
                }
                (len, far + 0x4000, word & 3)
            }
        };
        if distance > out.len() {
            return Err(bad());
        }
        if out.len() + len > cap {
            return Err(format!("lzo: a block would unpack past {}", util::size(cap as u64)));
        }
        let from = out.len() - distance;
        for i in 0..len {
            out.push(out[from + i]);
        }
        literals(&mut ip, &mut out, after)?;
        state = after;
    }
}

/// What an lzop file's header says.
pub struct LzopHeader {
    pub version: u32,
    pub method: u8,
    pub level: u8,
    pub flags: u32,
    pub mode: u32,
    pub mtime: u32,
    /// The original file's name; empty when it was read from a pipe.
    pub name: String,
    /// Where the first block starts.
    pub blocks: usize,
}

/// An lzop file's header (all numbers big-endian); `None` when the bytes
/// are not one.
pub fn lzop_header(b: &[u8]) -> Option<LzopHeader> {
    let be = |at: usize, n: usize| -> Option<u32> {
        Some(b.get(at..at.checked_add(n)?)?.iter().fold(0u32, |acc, x| acc << 8 | u32::from(*x)))
    };
    b.strip_prefix(b"\x89LZO\x00\x0d\x0a\x1a\x0a")?;
    let version = be(9, 2)?;
    // Since 0.940 the header also says the version needed and the level.
    let new = version >= 0x0940;
    let mut at = 13 + if new { 2 } else { 0 };
    let method = be(at, 1)? as u8;
    let level = if new { be(at + 1, 1)? as u8 } else { 0 };
    at += if new { 2 } else { 1 };
    let flags = be(at, 4)?;
    at += 4 + if flags & 0x800 != 0 { 4 } else { 0 };
    let (mode, mtime) = (be(at, 4)?, be(at + 4, 4)?);
    at += 8 + if new { 4 } else { 0 };
    let name_len = be(at, 1)? as usize;
    let name = String::from_utf8_lossy(b.get(at + 1..at + 1 + name_len)?).into_owned();
    at += 1 + name_len + 4;
    if flags & 0x40 != 0 {
        at = at.checked_add(be(at, 4)? as usize + 8)?;
    }
    Some(LzopHeader { version, method, level, flags, mode, mtime, name, blocks: at })
}

/// An lzop file's bytes: blocks, each stored or LZO1X; checksums are
/// skipped, not verified.
pub fn unlzop(b: &[u8]) -> Result<Vec<u8>, String> {
    let cut = || "lzop: the stream is cut".to_string();
    let h = lzop_header(b).ok_or("lzop: not an lzop file")?;
    let word = |at: usize| -> Result<usize, String> {
        Ok(u32::from_be_bytes(b.get(at..at + 4).ok_or_else(cut)?.try_into().unwrap_or_default()) as usize)
    };
    // Which checksums follow each block's sizes: of the plain bytes
    // always, of the packed ones only when the block is packed.
    let plain = 4 * ((h.flags & 1 != 0) as usize + (h.flags & 0x100 != 0) as usize);
    let packed = 4 * ((h.flags & 2 != 0) as usize + (h.flags & 0x200 != 0) as usize);
    let mut at = h.blocks;
    let mut out = Vec::new();
    loop {
        let size = word(at)?;
        if size == 0 {
            return Ok(out);
        }
        let len = word(at + 4)?;
        if len > size || (out.len() + size) as u64 > util::EXPAND_CAP {
            return Err(if len > size {
                "lzop: a block is damaged".into()
            } else {
                util::too_big("lzop", util::EXPAND_CAP)
            });
        }
        at += 8 + plain + if len < size { packed } else { 0 };
        let block = b.get(at..at + len).ok_or_else(cut)?;
        at += len;
        if len == size {
            out.extend_from_slice(block);
        } else {
            let plain = unlzo1x(block, size)?;
            if plain.len() != size {
                return Err("lzop: a block is damaged".into());
            }
            out.extend_from_slice(&plain);
        }
    }
}

/// An MS-DOS `COMPRESS.EXE` file's bytes (`SZDD`, the `EX_` and `DL_` of
/// old installers): LZSS over a window of 4096 spaces.
pub fn unszdd(b: &[u8]) -> Result<Vec<u8>, String> {
    if b.get(..8) != Some(b"SZDD\x88\xf0\x27\x33") || b.len() < 14 {
        return Err("szdd: not an SZDD file".into());
    }
    let size = u32::from_le_bytes([b[10], b[11], b[12], b[13]]) as usize;
    if size as u64 > util::EXPAND_CAP {
        return Err(util::too_big("szdd", util::EXPAND_CAP));
    }
    let mut window = [b' '; 4096];
    let mut pos = 4096 - 16;
    let mut out = Vec::with_capacity(size.min(1 << 20));
    let mut at = 14usize;
    'all: while at < b.len() {
        let control = b[at];
        at += 1;
        for bit in 0..8 {
            if out.len() >= size {
                break 'all;
            }
            if control >> bit & 1 != 0 {
                let Some(x) = b.get(at) else { break 'all };
                at += 1;
                out.push(*x);
                window[pos] = *x;
                pos = (pos + 1) & 4095;
            } else {
                let Some(pair) = b.get(at..at + 2) else { break 'all };
                at += 2;
                let from = usize::from(pair[0]) | usize::from(pair[1] & 0xf0) << 4;
                for i in 0..usize::from(pair[1] & 15) + 3 {
                    let x = window[(from + i) & 4095];
                    out.push(x);
                    window[pos] = x;
                    pos = (pos + 1) & 4095;
                }
            }
        }
    }
    out.truncate(size);
    if out.len() == size { Ok(out) } else { Err("szdd: the stream is cut".into()) }
}

/// A Brotli stream's bytes (RFC 7932): a `.br` file, a WOFF2 font's
/// tables. Bounded by [`util::EXPAND_CAP`].
pub fn unbrotli(b: &[u8]) -> Result<Vec<u8>, String> {
    util::expand(brotli_decompressor::Decompressor::new(b, 4096), "brotli")
}

/// A legacy `.lzma` stream's bytes (LZMA alone, before xz wrapped it).
pub fn unlzma(b: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut sink = util::Capped::new(&mut out, util::EXPAND_CAP);
    lzma_rs::lzma_decompress(&mut std::io::Cursor::new(b), &mut sink)
        .map_err(|e| if sink.exceeded() { util::too_big("lzma", util::EXPAND_CAP) } else { format!("lzma: {e}") })?;
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A `compress` stream of `data` (checked against `gzip -d`, which
    /// reads `.Z`): the encoder the decoder is tested with. `clear_at`
    /// puts a clear code after that many codes — the quirk's path: the
    /// stream then skips to the next boundary of eight codes.
    pub(crate) fn lzw(data: &[u8], mut clear_at: Option<u32>) -> Vec<u8> {
        let mut out = vec![0x1f, 0x9d, 0x90];
        let mut table = std::collections::HashMap::<(u32, u8), u32>::new();
        // `since`: the codes written since the last clear, which set the width.
        let (mut acc, mut n, mut since, mut total) = (0u128, 0u32, 0u32, 0u32);
        let mut emit = |code: u32, out: &mut Vec<u8>| {
            let bits = (32 - (since + 256).leading_zeros()).min(16);
            acc |= u128::from(code) << n;
            n += bits;
            since += 1;
            total += 1;
            if code == 256 {
                let began = if bits == 9 { 0 } else { (1 << (bits - 1)) - 256 };
                n += (8 - (since - began) % 8) % 8 * bits;
                since = 0;
            }
            while n >= 8 {
                out.push(acc as u8);
                acc >>= 8;
                n -= 8;
            }
            (total, n, acc as u8)
        };
        let Some((first, rest)) = data.split_first() else { return out };
        let mut cur = u32::from(*first);
        for byte in rest {
            if let Some(code) = table.get(&(cur, *byte)) {
                cur = *code;
                continue;
            }
            let (total, ..) = emit(cur, &mut out);
            if table.len() < 65_536 - 257 {
                table.insert((cur, *byte), 257 + table.len() as u32);
            }
            cur = u32::from(*byte);
            if clear_at == Some(total) {
                emit(256, &mut out);
                table.clear();
                clear_at = None;
            }
        }
        let (_, left, tail) = emit(cur, &mut out);
        if left > 0 {
            out.push(tail);
        }
        out
    }

    #[test]
    fn a_compress_stream_decodes_across_its_code_widths() {
        // What `compress` makes of twelve bytes.
        assert_eq!(unlzw(b"\x1f\x9d\x90\x61\xc4\x04\x1c\x28\xb0\x20").unwrap(), b"abababababab");
        // Enough new strings to grow the codes from 9 bits to 11, and a
        // clear code in the 9-bit and the 10-bit run.
        let data: Vec<u8> = (0..6000u32).map(|i| (i * i % 251) as u8).collect();
        for clear_at in [None, Some(5), Some(300), Some(301), Some(1000)] {
            assert_eq!(unlzw(&lzw(&data, clear_at)).unwrap(), data, "clear at {clear_at:?}");
        }
        assert_eq!(unlzw(b"\x1f\x9d\x90").unwrap(), b"");
        assert!(unlzw(b"\x1f\x9d\x90\xff\xff").is_err(), "a first code that is no byte");
        assert!(unlzw(b"\x1f\x8b\x08").is_err());
    }

    #[test]
    fn an_lz4_frame_decodes_stored_and_compressed_blocks() {
        // A stored block.
        let mut f = b"\x04\x22\x4d\x18\x64\x40\xa7".to_vec();
        f.extend_from_slice(&0x8000_0005u32.to_le_bytes());
        f.extend_from_slice(b"hello");
        f.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(unlz4(&f).unwrap(), b"hello");
        // A compressed one: 5 literals, a 10-byte copy from 5 back
        // (overlapping), then 2 literals.
        let block = b"\x56abcde\x05\x00\x20XY";
        let mut f = b"\x04\x22\x4d\x18\x60\x40\x82".to_vec();
        f.extend_from_slice(&(block.len() as u32).to_le_bytes());
        f.extend_from_slice(block);
        f.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(unlz4(&f).unwrap(), b"abcdeabcdeabcdeXY");
        // A copy from before the output's start, and a cut stream: refused.
        let mut bad = b"\x04\x22\x4d\x18\x60\x40\x82\x04\x00\x00\x00".to_vec();
        bad.extend_from_slice(b"\x10a\x09\x00");
        bad.extend_from_slice(&0u32.to_le_bytes());
        assert!(unlz4(&bad).is_err());
        assert!(unlz4(&f[..f.len() - 6]).is_err());
    }

    /// What `lzop -9` makes of a line of text, and the same header facts
    /// `lzop -l` prints; a damaged block is refused.
    #[test]
    fn an_lzop_file_decodes_and_says_its_header() {
        let hex = "894c5a4f000d0a1a0a104020a00940030903000001000081806b1dc2110000000001743848043b000000370000001d3d7d14\
                   0f1861627261636164790020352c00042c2068656c6c6f2a15000a11000000000000";
        let b: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()).collect();
        assert_eq!(unlzop(&b).unwrap(), b"abracadabra abracadabra abracadabra, hello hello hello\n");
        let h = lzop_header(&b).unwrap();
        assert_eq!((h.version, h.method, h.level, h.name.as_str(), h.mode), (0x1040, 3, 9, "t", 0o100600));
        let mut bad = b.clone();
        bad[60] ^= 0xff;
        assert!(unlzop(&bad).is_err() || unlzop(&bad).unwrap() != unlzop(&b).unwrap());
        assert!(unlzop(&b[..b.len() - 9]).is_err());
        // A copy from before the output's start, a literal run past the
        // input, a block past its cap: each refused, none a panic.
        assert!(unlzo1x(b"\x40\x00\x11\x00\x00", 100).is_err());
        assert!(unlzo1x(b"\x05abc", 100).is_err());
        assert!(unlzo1x(b"\x15abcd\x20\xff\x00\x00\x11\x00\x00", 8).is_err());
        assert_eq!(unlzo1x(b"\x15abcd\x11\x00\x00", 8).unwrap(), b"abcd");
    }

    /// A `pack` stream (checked against `gzip -d`, which reads `.z`).
    #[test]
    fn a_pack_stream_decodes_its_huffman_code() {
        let hex =
            "1f1e00000037070001030501010061626c72206465686f630a2cddc396ee3bb872ddc7770e5bb8014391450e451439141020";
        let b: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()).collect();
        assert_eq!(unpack(&b).unwrap(), b"abracadabra abracadabra abracadabra, hello hello hello\n");
        assert!(unpack(&b[..b.len() - 8]).is_err(), "a cut stream");
        assert!(unpack(b"\x1f\x1e\x00\x00\x00\x05\x63").is_err(), "a tree too deep");
        assert!(unpack(b"\x1f\x1e\xff\xff\xff\xff\x01\x00").is_err(), "a size past the cap");
    }

    #[test]
    fn a_snappy_stream_decodes_literals_and_copies() {
        // A block: length 14, a 5-byte literal, a copy of 5 from 5 back,
        // a 2-byte-offset copy of 4 from 10 back.
        let block = b"\x0e\x10abcde\x05\x05\x0e\x0a\x00";
        let mut f = b"\xff\x06\x00\x00sNaPpY\x00".to_vec();
        f.extend_from_slice(&[(block.len() + 4) as u8, 0, 0, 1, 2, 3, 4]);
        f.extend_from_slice(block);
        f.extend_from_slice(b"\x01\x06\x00\x00\x00\x00\x00\x00XY");
        assert_eq!(unsnappy(&f).unwrap(), b"abcdeabcdeabcdXY");
        // A copy from before the block's start, and a length that lies.
        assert!(snappy_block(b"\x04\x05\x09", &mut Vec::new()).is_err());
        assert!(snappy_block(b"\x09\x10abcde", &mut Vec::new()).is_err());
        assert!(unsnappy(&f[..f.len() - 1]).is_err());
    }

    #[test]
    fn the_small_containers_decode() {
        // LZ4 legacy: one block of 5 literals.
        assert_eq!(unlz4_legacy(b"\x02\x21\x4c\x18\x06\x00\x00\x00\x50hello").unwrap(), b"hello");
        assert!(unlz4_legacy(b"\x02\x21\x4c\x18\x09\x00\x00\x00\x50hello").is_err());
        // SZDD: eight literals, then a copy of 3 from where "abc" went.
        let mut z = b"SZDD\x88\xf0\x27\x33A\x00\x0b\x00\x00\x00".to_vec();
        z.extend_from_slice(b"\xffabcdefgh\x00\xf0\xf0");
        assert_eq!(unszdd(&z).unwrap(), b"abcdefghabc");
        assert!(unszdd(&z[..z.len() - 2]).is_err());
        // lzip: lzma-rs's own stream under lzip's header and trailer.
        let mut lzma = Vec::new();
        let options =
            lzma_rs::compress::Options { unpacked_size: lzma_rs::compress::UnpackedSize::WriteToHeader(None) };
        lzma_rs::lzma_compress_with_options(&mut std::io::Cursor::new(b"hello lzip"), &mut lzma, &options).unwrap();
        let mut lz = b"LZIP\x01\x17".to_vec();
        lz.extend_from_slice(&lzma[13..]);
        lz.extend_from_slice(&[0; 4]);
        lz.extend_from_slice(&10u64.to_le_bytes());
        lz.extend_from_slice(&((lz.len() + 8) as u64).to_le_bytes());
        assert_eq!(unlzip(&lz).unwrap(), b"hello lzip");
        assert_eq!(unlzip(&[lz.clone(), lz.clone()].concat()).unwrap(), b"hello lziphello lzip");
        assert!(unlzip(b"LZIP\x01\x17 not a stream at all, but long enough").is_err());
        // Brotli: one uncompressed meta-block, then the empty last one.
        assert_eq!(unbrotli(b"\x40\x00\x10hello\x03").unwrap(), b"hello");
        assert!(unbrotli(b"\xff\xff\xff\xff").is_err());
    }

    #[test]
    fn a_legacy_lzma_stream_decodes() {
        let mut packed = Vec::new();
        lzma_rs::lzma_compress(&mut std::io::Cursor::new(b"hello lzma"), &mut packed).unwrap();
        assert_eq!(unlzma(&packed).unwrap(), b"hello lzma");
        assert!(unlzma(b"not lzma at all").is_err());
    }
}
