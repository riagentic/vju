//! Excel 97's workbook stream (BIFF8, and BIFF5's `Book`): every sheet,
//! its cells where the sheet has them, numbers as their formats show
//! them, merged cells.

use crate::office_kit::{Grid, cp1252, utf16le};
use crate::office_numfmt;

fn u16le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(at)?, *b.get(at.checked_add(1)?)?]))
}

fn u32le(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// The records from `at`: `(kind, data, where the next one starts)`.
fn record(w: &[u8], at: usize) -> Option<(u16, &[u8], usize)> {
    let (kind, len) = (u16le(w, at)?, usize::from(u16le(w, at + 2)?));
    let data = w.get(at + 4..at + 4 + len)?;
    Some((kind, data, at + 4 + len))
}

/// A cell error's own text.
fn error_text(code: u8) -> &'static str {
    match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        0x2A => "#N/A",
        _ => "#ERROR",
    }
}

/// An RK value: a float or a small integer, optionally divided by 100.
fn rk(v: u32) -> f64 {
    let n = if v & 2 != 0 { f64::from((v as i32) >> 2) } else { f64::from_bits(u64::from(v & 0xFFFF_FFFC) << 32) };
    if v & 1 != 0 { n / 100.0 } else { n }
}

/// A string as BIFF8 writes it outside the shared table: its length (in
/// `len_bytes` bytes), a flag byte, its characters. BIFF5 has no flag
/// byte and one byte a character.
fn string(d: &[u8], at: usize, len_bytes: usize, biff8: bool) -> Option<String> {
    let cch = if len_bytes == 1 { usize::from(*d.get(at)?) } else { usize::from(u16le(d, at)?) };
    let at = at + len_bytes;
    if !biff8 {
        return Some(cp1252(d.get(at..at + cch).or_else(|| d.get(at..))?));
    }
    let flags = *d.get(at)?;
    let mut from = at + 1;
    from += if flags & 0x08 != 0 { 2 } else { 0 };
    from += if flags & 0x04 != 0 { 4 } else { 0 };
    Some(if flags & 1 != 0 {
        utf16le(d.get(from..from + cch * 2).or_else(|| d.get(from..))?)
    } else {
        cp1252(d.get(from..from + cch).or_else(|| d.get(from..))?)
    })
}

/// The shared strings: the SST record and the CONTINUE records after it.
/// A string that crosses into the next record starts there with a new
/// flag byte (its characters may change width).
fn shared_strings(chunks: &[&[u8]]) -> Vec<String> {
    struct Cursor<'a> {
        chunks: &'a [&'a [u8]],
        chunk: usize,
        at: usize,
    }
    impl Cursor<'_> {
        fn left(&self) -> usize {
            self.chunks.get(self.chunk).map_or(0, |c| c.len().saturating_sub(self.at))
        }
        /// The next record, when this one is spent: whether there is one.
        fn turn(&mut self) -> bool {
            while self.left() == 0 {
                if self.chunk + 1 >= self.chunks.len() {
                    return false;
                }
                self.chunk += 1;
                self.at = 0;
            }
            true
        }
        fn byte(&mut self) -> Option<u8> {
            if !self.turn() {
                return None;
            }
            let b = self.chunks[self.chunk][self.at];
            self.at += 1;
            Some(b)
        }
        fn number(&mut self, bytes: usize) -> Option<usize> {
            let mut n = 0usize;
            for i in 0..bytes {
                n |= usize::from(self.byte()?) << (8 * i);
            }
            Some(n)
        }
        fn skip(&mut self, mut n: usize) {
            while n > 0 && self.turn() {
                let step = n.min(self.left());
                self.at += step;
                n -= step;
            }
        }
    }
    let mut c = Cursor { chunks, chunk: 0, at: 8 };
    let unique = chunks.first().and_then(|d| u32le(d, 4)).unwrap_or(0) as usize;
    let mut out = Vec::new();
    for _ in 0..unique.min(2_000_000) {
        let (Some(cch), Some(flags)) = (c.number(2), c.byte()) else { break };
        let runs = if flags & 0x08 != 0 { c.number(2).unwrap_or(0) } else { 0 };
        let ext = if flags & 0x04 != 0 { c.number(4).unwrap_or(0) } else { 0 };
        let mut wide = flags & 1 != 0;
        let mut text = String::new();
        let mut left = cch;
        while left > 0 {
            if c.left() == 0 {
                // Into the next record: its first byte says the width anew.
                match c.byte() {
                    Some(f) => wide = f & 1 != 0,
                    None => break,
                }
            }
            let chunk = c.chunks[c.chunk];
            let take = left.min(c.left() / if wide { 2 } else { 1 });
            if take == 0 {
                c.skip(c.left());
                continue;
            }
            let bytes = take * if wide { 2 } else { 1 };
            let raw = &chunk[c.at..c.at + bytes];
            text.push_str(&if wide { utf16le(raw) } else { cp1252(raw) });
            c.at += bytes;
            left -= take;
        }
        c.skip(runs * 4 + ext);
        out.push(text);
    }
    out
}

/// What a workbook stream holds.
pub struct Book {
    pub grids: Vec<Grid>,
    /// Sheets that are no grid of cells (charts, macro sheets), by name.
    pub other: Vec<String>,
    /// Formulas whose text could not be read for certain (their results show).
    pub formulas: usize,
    /// Charts drawn on the sheets (their records are not read).
    pub charts: usize,
    pub date1904: bool,
}

/// A workbook stream's sheets.
pub fn read(w: &[u8]) -> Book {
    let (mut grids, mut other, mut formulas, mut date1904) = (Vec::new(), Vec::new(), 0usize, false);
    let mut charts = 0usize;
    let biff8 = record(w, 0).is_some_and(|(kind, d, _)| kind == 0x0809 && u16le(d, 0) == Some(0x0600));
    // The globals: sheets, formats, strings.
    let mut sheets: Vec<(usize, u8, u8, String)> = Vec::new();
    let mut custom: Vec<(u16, String)> = Vec::new();
    let mut xfs: Vec<u16> = Vec::new();
    let mut sst: Vec<&[u8]> = Vec::new();
    // What a formula's tokens name: defined names, and the sheets a 3D
    // reference's index stands for (through the workbook's own links).
    let mut names: Vec<String> = Vec::new();
    let mut own_links: Vec<bool> = Vec::new();
    let mut links: Vec<(usize, i16, i16)> = Vec::new();
    let (mut at, mut in_sst, mut guard) = (0usize, false, 0usize);
    while let Some((kind, d, next)) = record(w, at) {
        guard += 1;
        if kind == 0x000A || guard > 4_000_000 {
            break;
        }
        match kind {
            0x0085 => {
                if let (Some(offset), Some(name)) = (u32le(d, 0), string(d, 6, 1, biff8)) {
                    sheets.push((
                        offset as usize,
                        d.get(4).copied().unwrap_or(0) & 3,
                        d.get(5).copied().unwrap_or(0),
                        name,
                    ));
                }
            }
            0x0022 => date1904 = u16le(d, 0) == Some(1),
            0x041E => {
                if let (Some(id), Some(code)) = (u16le(d, 0), string(d, 2, if biff8 { 2 } else { 1 }, biff8)) {
                    custom.push((id, code));
                }
            }
            0x00E0 => xfs.push(u16le(d, 2).unwrap_or(0)),
            0x00FC => sst.push(d),
            // A built-in name (a print area) is a code, not a word.
            0x0018 if biff8 => names.push(match u16le(d, 0) {
                Some(flags) if flags & 0x20 == 0 => {
                    let len = usize::from(d.get(3).copied().unwrap_or(0));
                    let wide = d.get(14).is_some_and(|f| f & 1 != 0);
                    let raw = d.get(15..15 + if wide { len * 2 } else { len }).unwrap_or_default();
                    if wide { utf16le(raw) } else { cp1252(raw) }
                }
                _ => String::new(),
            }),
            0x01AE => own_links.push(d.get(2..4) == Some(&[0x01, 0x04])),
            0x0017 if biff8 => {
                for link in d.get(2..).unwrap_or_default().as_chunks::<6>().0.iter().take(4096) {
                    let n = |i: usize| i16::from_le_bytes([link[i], link[i + 1]]);
                    links.push((n(0) as u16 as usize, n(2), n(4)));
                }
            }
            0x003C if in_sst => sst.push(d),
            _ => {}
        }
        in_sst = matches!(kind, 0x00FC) || (in_sst && kind == 0x003C);
        at = next;
    }
    let shared = shared_strings(&sst);
    let sheet_names: Vec<String> = sheets.iter().map(|s| s.3.clone()).collect();
    let sheet_of = |link: usize| -> Option<String> {
        let (book, first, last) = *links.get(link)?;
        let name = |i: i16| sheet_names.get(usize::try_from(i).ok()?);
        let first_name = name(first).filter(|_| own_links.get(book) == Some(&true))?;
        Some(if last == first { first_name.clone() } else { format!("{first_name}:{}", name(last)?) })
    };
    let code_of = |xf: u16| -> String {
        let id = xfs.get(usize::from(xf)).copied().unwrap_or(0);
        custom
            .iter()
            .find(|(n, _)| *n == id)
            .map_or_else(|| office_numfmt::builtin(u32::from(id)).to_string(), |(_, c)| c.clone())
    };
    let shown = |n: f64, xf: u16| office_numfmt::format(n, &code_of(xf), date1904);
    // A workbook with no sheet list (cut, or very old): the sheets as
    // they come in the stream.
    if sheets.is_empty() {
        let mut at = 0usize;
        let mut n = 0;
        while let Some((kind, d, next)) = record(w, at) {
            if kind == 0x0809 && u16le(d, 2) == Some(0x0010) {
                n += 1;
                sheets.push((at, 0, 0, format!("Sheet{n}")));
            }
            at = next;
        }
    }
    for (offset, hidden, kind, name) in sheets.into_iter().take(1000) {
        if kind != 0 {
            other.push(format!("{name} ({})", if kind == 2 { "chart" } else { "macro sheet" }));
            continue;
        }
        let mut grid = Grid::new(name);
        grid.hidden = hidden != 0;
        // A formula whose result is a string: the STRING record after it.
        let mut pending: Option<(usize, usize)> = None;
        // Formulas that share their tokens: each cell and the cell that
        // holds them, and the tokens by that cell.
        let mut sharing: Vec<(usize, usize, (usize, usize))> = Vec::new();
        let mut shared_tokens: std::collections::HashMap<(usize, usize), &[u8]> = std::collections::HashMap::new();
        let context = |row: usize, col: usize| crate::office_formula::Context {
            wide: false,
            row,
            col,
            sheet: &sheet_of,
            names: &names,
        };
        let mut at = offset;
        let mut depth = 0usize;
        let mut guard = 0usize;
        while let Some((kind, d, next)) = record(w, at) {
            at = next;
            guard += 1;
            if guard > 8_000_000 {
                break;
            }
            let cell = || Some((usize::from(u16le(d, 0)?), usize::from(u16le(d, 2)?), u16le(d, 4)?));
            match kind {
                0x0809 => {
                    depth += 1;
                    charts += usize::from(depth > 1 && u16le(d, 2) == Some(0x0020));
                }
                // An embedded chart's substream ends before the sheet does.
                0x000A => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ if depth > 1 => {}
                0x00FD => {
                    if let (Some((r, c, _)), Some(i)) = (cell(), u32le(d, 6)) {
                        grid.set(r, c, shared.get(i as usize).cloned().unwrap_or_default());
                    }
                }
                0x0204 | 0x00D6 => {
                    if let (Some((r, c, _)), Some(text)) = (cell(), string(d, 6, 2, biff8)) {
                        grid.set(r, c, text);
                    }
                }
                0x0203 => {
                    if let (Some((r, c, xf)), Some(raw)) = (cell(), d.get(6..14)) {
                        grid.set(r, c, shown(f64::from_le_bytes(raw.try_into().unwrap_or_default()), xf));
                    }
                }
                0x027E => {
                    if let (Some((r, c, xf)), Some(v)) = (cell(), u32le(d, 6)) {
                        grid.set(r, c, shown(rk(v), xf));
                    }
                }
                0x00BD => {
                    // A row's run of RK cells: the last word is the last column.
                    let (Some(r), Some(first)) = (u16le(d, 0), u16le(d, 2)) else { continue };
                    for (i, pair) in
                        d.get(4..d.len().saturating_sub(2)).unwrap_or_default().as_chunks::<6>().0.iter().enumerate()
                    {
                        let (xf, v) = (
                            u16::from_le_bytes([pair[0], pair[1]]),
                            u32::from_le_bytes([pair[2], pair[3], pair[4], pair[5]]),
                        );
                        grid.set(usize::from(r), usize::from(first) + i, shown(rk(v), xf));
                    }
                }
                0x0205 => {
                    if let (Some((r, c, _)), Some(v), Some(is_error)) = (cell(), d.get(6), d.get(7)) {
                        let text = if *is_error != 0 {
                            error_text(*v)
                        } else if *v != 0 {
                            "TRUE"
                        } else {
                            "FALSE"
                        };
                        grid.set(r, c, text.to_string());
                    }
                }
                0x0006 | 0x0206 | 0x0406 => {
                    let (Some((r, c, xf)), Some(raw)) = (cell(), d.get(6..14)) else { continue };
                    // The formula's own text, when every token of it is known.
                    let tokens = u16le(d, 20).and_then(|len| d.get(22..22 + usize::from(len))).filter(|_| biff8);
                    match tokens {
                        Some([0x01, r0, r1, c0, c1, ..]) => {
                            sharing.push((
                                r,
                                c,
                                (
                                    usize::from(u16::from_le_bytes([*r0, *r1])),
                                    usize::from(u16::from_le_bytes([*c0, *c1])),
                                ),
                            ));
                        }
                        Some(tokens) => match crate::office_formula::text(tokens, &context(r, c)) {
                            Some(text) => grid.formula(r, c, format!("={text}")),
                            None => formulas += 1,
                        },
                        None => formulas += 1,
                    }
                    if raw[6] == 0xFF && raw[7] == 0xFF {
                        match raw[0] {
                            0 => pending = Some((r, c)),
                            1 => grid.set(r, c, if raw[2] != 0 { "TRUE" } else { "FALSE" }.to_string()),
                            2 => grid.set(r, c, error_text(raw[2]).to_string()),
                            _ => {}
                        }
                    } else {
                        grid.set(r, c, shown(f64::from_le_bytes(raw.try_into().unwrap_or_default()), xf));
                    }
                }
                0x04BC => {
                    let tokens = u16le(d, 8).and_then(|len| d.get(10..10 + usize::from(len)));
                    if let (Some(row), Some(col), Some(tokens)) = (u16le(d, 0), d.get(4), tokens) {
                        shared_tokens.insert((usize::from(row), usize::from(*col)), tokens);
                    }
                }
                0x0207 => {
                    if let (Some((r, c)), Some(text)) = (pending.take(), string(d, 0, 2, biff8)) {
                        grid.set(r, c, text);
                    }
                }
                0x00E5 => {
                    let count = usize::from(u16le(d, 0).unwrap_or(0));
                    for range in d.get(2..).unwrap_or_default().as_chunks::<8>().0.iter().take(count) {
                        let n = |i: usize| usize::from(u16::from_le_bytes([range[i], range[i + 1]]));
                        grid.merge(n(0), n(4), (n(2) + 1).saturating_sub(n(0)), (n(6) + 1).saturating_sub(n(4)));
                    }
                }
                _ => {}
            }
        }
        for (r, c, holder) in sharing {
            let text =
                shared_tokens.get(&holder).and_then(|tokens| crate::office_formula::text(tokens, &context(r, c)));
            match text {
                Some(text) => grid.formula(r, c, format!("={text}")),
                None => formulas += 1,
            }
        }
        grids.push(grid);
    }
    Book { grids, other, formulas, charts, date1904 }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn rec(kind: u16, data: &[u8]) -> Vec<u8> {
        [&kind.to_le_bytes()[..], &(data.len() as u16).to_le_bytes(), data].concat()
    }

    fn cell(row: u16, col: u16, xf: u16, rest: &[u8]) -> Vec<u8> {
        [&row.to_le_bytes()[..], &col.to_le_bytes(), &xf.to_le_bytes(), rest].concat()
    }

    /// Every sheet is read from where the workbook says it starts: its
    /// strings (one split across two records), its numbers by their
    /// formats, a date, an error, a formula's string, a merged range, a
    /// hidden sheet, a chart sheet named and not shown.
    #[test]
    fn a_workbook_stream_gives_every_sheet() {
        let bof = |kind: u16| rec(0x0809, &[&0x0600u16.to_le_bytes()[..], &kind.to_le_bytes(), &[0; 12]].concat());
        let sheet = |name: &str, hidden: u8, kind: u8| {
            [&[0u8; 4][..], &[hidden, kind, name.len() as u8, 0], name.as_bytes()].concat()
        };
        // Two shared strings: "Hi", and "Wörld" split after "Wö" (the
        // rest continues as one byte a character).
        let mut sst = [&2u32.to_le_bytes()[..], &2u32.to_le_bytes(), &[2, 0, 0], b"Hi", &[5, 0, 1]].concat();
        sst.extend("Wö".encode_utf16().flat_map(|u| u.to_le_bytes()));
        let cont = [&[0u8][..], b"rld"].concat();
        let format = [&164u16.to_le_bytes()[..], &[10, 0, 0], b"yyyy-mm-dd"].concat();
        let xf = |fmt: u16| [&[0u8; 2][..], &fmt.to_le_bytes(), &[0; 16]].concat();
        let mut one = bof(0x0010);
        one.extend(rec(0x00FD, &cell(0, 0, 0, &0u32.to_le_bytes())));
        one.extend(rec(0x00FD, &cell(0, 1, 0, &1u32.to_le_bytes())));
        one.extend(rec(0x0203, &cell(1, 0, 1, &0.125f64.to_le_bytes())));
        one.extend(rec(0x027E, &cell(1, 1, 2, &((45292u32 << 2) | 2).to_le_bytes())));
        one.extend(rec(
            0x00BD,
            &[
                &2u16.to_le_bytes()[..],
                &0u16.to_le_bytes(),
                &[0, 0],
                &((7u32 << 2) | 2).to_le_bytes(),
                &[0, 0],
                &((150u32 << 2) | 3).to_le_bytes(),
                &1u16.to_le_bytes(),
            ]
            .concat(),
        ));
        one.extend(rec(0x0205, &cell(3, 0, 0, &[0x07, 1])));
        one.extend(rec(0x0205, &cell(3, 1, 0, &[1, 0])));
        one.extend(rec(0x0006, &cell(4, 0, 0, &[0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0])));
        one.extend(rec(0x0207, &[&[4, 0, 0][..], b"text"].concat()));
        one.extend(rec(0x0006, &cell(4, 1, 0, &[&2.5f64.to_le_bytes()[..], &[0; 6]].concat())));
        one.extend(rec(0x00E5, &[1, 0, 5, 0, 6, 0, 0, 0, 1, 0]));
        one.extend(rec(0x000A, &[]));
        let mut two = bof(0x0010);
        two.extend(rec(0x0204, &cell(0, 0, 0, &[&[3, 0, 0][..], b"two"].concat())));
        two.extend(rec(0x000A, &[]));
        // The globals are built twice: once to learn where the sheets start.
        let globals = |at: [u32; 3]| {
            let mut g = bof(0x0005);
            g.extend(rec(0x0022, &[0, 0]));
            g.extend(rec(0x041E, &format));
            for fmt in [0, 10, 164] {
                g.extend(rec(0x00E0, &xf(fmt)));
            }
            for (i, (name, hidden, kind)) in [("One", 0, 0), ("Secret", 1, 0), ("Chart", 0, 2)].into_iter().enumerate()
            {
                let mut s = sheet(name, hidden, kind);
                s[0..4].copy_from_slice(&at[i].to_le_bytes());
                g.extend(rec(0x0085, &s));
            }
            g.extend(rec(0x00FC, &sst));
            g.extend(rec(0x003C, &cont));
            g.extend(rec(0x000A, &[]));
            g
        };
        let start = globals([0; 3]).len() as u32;
        let mut w = globals([start, start + one.len() as u32, 0]);
        w.extend(&one);
        w.extend(&two);
        let book = read(&w);
        assert_eq!(
            (book.grids.len(), book.formulas, book.other.as_slice()),
            (2, 2, &["Chart (chart)".to_string()][..])
        );
        let mut budget = usize::MAX;
        let sheets: Vec<_> = book.grids.into_iter().map(|g| g.sheet(&mut budget)).collect();
        assert_eq!(sheets[0].rows[0], ["Hi", "Wörld"]);
        assert_eq!(sheets[0].rows[1], ["12.50%", "2024-01-01"]);
        assert_eq!(sheets[0].rows[2], ["7", "1.5"]);
        assert_eq!(sheets[0].rows[3], ["#DIV/0!", "TRUE"]);
        assert_eq!(sheets[0].rows[4], ["text", "2.5"]);
        assert_eq!(sheets[0].merges, Vec::<[u32; 4]>::new(), "a merge past the kept rows is not kept");
        assert_eq!((sheets[1].name.as_str(), sheets[1].hidden, sheets[1].rows[0][0].as_str()), ("Secret", true, "two"));
        // Cut anywhere, it reads what is whole and never panics.
        for cut in (0..w.len()).step_by(7) {
            let _ = read(&w[..cut]);
        }
    }
}
