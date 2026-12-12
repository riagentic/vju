//! The small decompressors no crate here carries: an LZ4 frame, a Unix
//! `compress` (`.Z`, LZW) stream and a legacy `.lzma` one. Each is bounded
//! by [`util::EXPAND_CAP`]: a bomb is refused, never loaded.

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
fn lz4_block(b: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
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

    #[test]
    fn a_legacy_lzma_stream_decodes() {
        let mut packed = Vec::new();
        lzma_rs::lzma_compress(&mut std::io::Cursor::new(b"hello lzma"), &mut packed).unwrap();
        assert_eq!(unlzma(&packed).unwrap(), b"hello lzma");
        assert!(unlzma(b"not lzma at all").is_err());
    }
}
