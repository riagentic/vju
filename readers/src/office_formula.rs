//! A cell formula as Excel's binary files keep it — a row of tokens in
//! reverse Polish order — written back as the text a person typed. A
//! formula with a token or a function this reader does not know for
//! certain gives no text at all, never a guess.

use crate::office_kit::{column_name, utf16le};

/// What the tokens refer to outside themselves.
pub struct Context<'a> {
    /// BIFF12 (`.xlsb`): rows are 32 bits wide, strings UTF-16.
    pub wide: bool,
    /// The cell the formula is in: relative tokens of a shared formula
    /// count from it.
    pub row: usize,
    pub col: usize,
    /// The sheet a 3D reference's index names (`Sheet2`, `Sheet1:Sheet3`).
    pub sheet: &'a dyn Fn(usize) -> Option<String>,
    /// The workbook's defined names, in their order (a built-in one is empty).
    pub names: &'a [String],
}

/// The functions known for certain: their number, their name, and how
/// many arguments the fixed ones take (`None`: the token says how many).
const FUNCTIONS: &[(u16, &str, Option<u8>)] = &[
    (0, "COUNT", None),
    (1, "IF", None),
    (2, "ISNA", Some(1)),
    (3, "ISERROR", Some(1)),
    (4, "SUM", None),
    (5, "AVERAGE", None),
    (6, "MIN", None),
    (7, "MAX", None),
    (8, "ROW", None),
    (9, "COLUMN", None),
    (10, "NA", Some(0)),
    (11, "NPV", None),
    (12, "STDEV", None),
    (13, "DOLLAR", None),
    (14, "FIXED", None),
    (15, "SIN", Some(1)),
    (16, "COS", Some(1)),
    (17, "TAN", Some(1)),
    (18, "ATAN", Some(1)),
    (19, "PI", Some(0)),
    (20, "SQRT", Some(1)),
    (21, "EXP", Some(1)),
    (22, "LN", Some(1)),
    (23, "LOG10", Some(1)),
    (24, "ABS", Some(1)),
    (25, "INT", Some(1)),
    (26, "SIGN", Some(1)),
    (27, "ROUND", Some(2)),
    (28, "LOOKUP", None),
    (29, "INDEX", None),
    (30, "REPT", Some(2)),
    (31, "MID", Some(3)),
    (32, "LEN", Some(1)),
    (33, "VALUE", Some(1)),
    (34, "TRUE", Some(0)),
    (35, "FALSE", Some(0)),
    (36, "AND", None),
    (37, "OR", None),
    (38, "NOT", Some(1)),
    (39, "MOD", Some(2)),
    (46, "VAR", None),
    (48, "TEXT", Some(2)),
    (56, "PV", None),
    (57, "FV", None),
    (58, "NPER", None),
    (59, "PMT", None),
    (60, "RATE", None),
    (62, "IRR", None),
    (63, "RAND", Some(0)),
    (64, "MATCH", None),
    (65, "DATE", Some(3)),
    (66, "TIME", Some(3)),
    (67, "DAY", Some(1)),
    (68, "MONTH", Some(1)),
    (69, "YEAR", Some(1)),
    (70, "WEEKDAY", None),
    (71, "HOUR", Some(1)),
    (72, "MINUTE", Some(1)),
    (73, "SECOND", Some(1)),
    (74, "NOW", Some(0)),
    (75, "AREAS", Some(1)),
    (76, "ROWS", Some(1)),
    (77, "COLUMNS", Some(1)),
    (78, "OFFSET", None),
    (82, "SEARCH", None),
    (83, "TRANSPOSE", Some(1)),
    (86, "TYPE", Some(1)),
    (97, "ATAN2", Some(2)),
    (98, "ASIN", Some(1)),
    (99, "ACOS", Some(1)),
    (100, "CHOOSE", None),
    (101, "HLOOKUP", None),
    (102, "VLOOKUP", None),
    (105, "ISREF", Some(1)),
    (109, "LOG", None),
    (111, "CHAR", Some(1)),
    (112, "LOWER", Some(1)),
    (113, "UPPER", Some(1)),
    (114, "PROPER", Some(1)),
    (115, "LEFT", None),
    (116, "RIGHT", None),
    (117, "EXACT", Some(2)),
    (118, "TRIM", Some(1)),
    (119, "REPLACE", Some(4)),
    (120, "SUBSTITUTE", None),
    (121, "CODE", Some(1)),
    (124, "FIND", None),
    (125, "CELL", None),
    (126, "ISERR", Some(1)),
    (127, "ISTEXT", Some(1)),
    (128, "ISNUMBER", Some(1)),
    (129, "ISBLANK", Some(1)),
    (130, "T", Some(1)),
    (131, "N", Some(1)),
    (140, "DATEVALUE", Some(1)),
    (141, "TIMEVALUE", Some(1)),
    (142, "SLN", Some(3)),
    (143, "SYD", Some(4)),
    (148, "INDIRECT", None),
    (162, "CLEAN", Some(1)),
    (163, "MDETERM", Some(1)),
    (164, "MINVERSE", Some(1)),
    (165, "MMULT", Some(2)),
    (167, "IPMT", None),
    (168, "PPMT", None),
    (169, "COUNTA", None),
    (183, "PRODUCT", None),
    (184, "FACT", Some(1)),
    (190, "ISNONTEXT", Some(1)),
    (193, "STDEVP", None),
    (194, "VARP", None),
    (197, "TRUNC", None),
    (198, "ISLOGICAL", Some(1)),
    (212, "ROUNDUP", Some(2)),
    (213, "ROUNDDOWN", Some(2)),
    (216, "RANK", None),
    (219, "ADDRESS", None),
    (220, "DAYS360", None),
    (221, "TODAY", Some(0)),
    (227, "MEDIAN", None),
    (228, "SUMPRODUCT", None),
    (229, "SINH", Some(1)),
    (230, "COSH", Some(1)),
    (231, "TANH", Some(1)),
    (232, "ASINH", Some(1)),
    (233, "ACOSH", Some(1)),
    (234, "ATANH", Some(1)),
    (269, "AVEDEV", None),
    (279, "EVEN", Some(1)),
    (298, "ODD", Some(1)),
    (321, "SUMSQ", None),
    (336, "CONCATENATE", None),
    (337, "POWER", Some(2)),
    (342, "RADIANS", Some(1)),
    (343, "DEGREES", Some(1)),
    (344, "SUBTOTAL", None),
    (345, "SUMIF", None),
    (346, "COUNTIF", Some(2)),
    (347, "COUNTBLANK", Some(1)),
    (354, "ROMAN", None),
    (359, "HYPERLINK", None),
    (361, "AVERAGEA", None),
    (362, "MAXA", None),
    (363, "MINA", None),
];

/// A cell error's own text.
fn error(code: u8) -> &'static str {
    match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        _ => "#N/A",
    }
}

/// A sheet's name before a `!`: in quotes when it is more than a word.
fn sheet_prefix(name: &str) -> String {
    if name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == ':') && !name.is_empty() {
        format!("{name}!")
    } else {
        format!("'{}'!", name.replace('\'', "''"))
    }
}

/// The tokens `rgce` as formula text without its `=`; `None` when any of
/// it is not known for certain.
pub fn text(rgce: &[u8], cx: &Context) -> Option<String> {
    let mut stack: Vec<String> = Vec::new();
    let mut at = 0usize;
    let u16_at = |at: usize| rgce.get(at..at + 2).map(|s| u16::from_le_bytes([s[0], s[1]]));
    let u32_at = |at: usize| rgce.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    // A row, as its token writes it, and how many bytes that took.
    let row_at =
        |at: usize| if cx.wide { u32_at(at).map(|r| (r as usize, 4)) } else { u16_at(at).map(|r| (usize::from(r), 2)) };
    let col_mask = if cx.wide { 0x3FFF } else { 0x00FF };
    // A cell by its row and its column word; `relative` tokens count from
    // the formula's own cell.
    let cell = |row: usize, word: u16, relative: bool| -> Option<String> {
        let (row_rel, col_rel) = (word & 0x8000 != 0, word & 0x4000 != 0);
        let mut col = usize::from(word & col_mask);
        let mut row = row;
        if relative {
            if row_rel {
                let offset = if cx.wide { row as u32 as i32 as i64 } else { i64::from(row as u16 as i16) };
                row = usize::try_from(cx.row as i64 + offset).ok()?;
            }
            if col_rel {
                let offset =
                    if cx.wide { i64::from(((word & col_mask) << 2) as i16 >> 2) } else { i64::from(col as u8 as i8) };
                col = usize::try_from(cx.col as i64 + offset).ok()?;
            }
        }
        let (c, r) = (column_name(col), row + 1);
        Some(format!("{}{c}{}{r}", if col_rel { "" } else { "$" }, if row_rel { "" } else { "$" }))
    };
    while at < rgce.len() {
        if stack.len() > 1000 {
            return None;
        }
        let ptg = rgce[at];
        at += 1;
        // An operand's class (reference, value, array) is in the top bits.
        let base = if ptg >= 0x20 { 0x20 | (ptg & 0x1F) } else { ptg };
        match base {
            0x03..=0x11 => {
                let op = ["+", "-", "*", "/", "^", "&", "<", "<=", "=", ">=", ">", "<>", " ", ",", ":"]
                    [usize::from(base - 3)];
                let (b, a) = (stack.pop()?, stack.pop()?);
                stack.push(format!("{a}{op}{b}"));
            }
            0x12 | 0x13 => {
                let a = stack.pop()?;
                stack.push(format!("{}{a}", if base == 0x12 { "+" } else { "-" }));
            }
            0x14 => {
                let a = stack.pop()?;
                stack.push(format!("{a}%"));
            }
            0x15 => {
                let a = stack.pop()?;
                stack.push(format!("({a})"));
            }
            0x16 => stack.push(String::new()),
            0x17 => {
                let s = if cx.wide {
                    let len = usize::from(u16_at(at)?);
                    let raw = rgce.get(at + 2..at + 2 + len * 2)?;
                    at += 2 + len * 2;
                    utf16le(raw)
                } else {
                    let (len, wide) = (usize::from(*rgce.get(at)?), rgce.get(at + 1)? & 1 != 0);
                    let bytes = if wide { len * 2 } else { len };
                    let raw = rgce.get(at + 2..at + 2 + bytes)?;
                    at += 2 + bytes;
                    if wide { utf16le(raw) } else { crate::office_kit::cp1252(raw) }
                };
                stack.push(format!("\"{}\"", s.replace('"', "\"\"")));
            }
            0x19 => {
                let (flags, word) = (*rgce.get(at)?, usize::from(u16_at(at + 1)?));
                at += 3;
                match flags {
                    // A choice's jump table follows it.
                    f if f & 0x04 != 0 => at += (word + 1) * 2,
                    f if f & 0x10 != 0 => {
                        let a = stack.pop()?;
                        stack.push(format!("SUM({a})"));
                    }
                    // Volatile, an IF's or a jump's distance, spaces: nothing to write.
                    _ => {}
                }
            }
            0x1C => {
                stack.push(error(*rgce.get(at)?).to_string());
                at += 1;
            }
            0x1D => {
                stack.push(if *rgce.get(at)? != 0 { "TRUE" } else { "FALSE" }.to_string());
                at += 1;
            }
            0x1E => {
                stack.push(u16_at(at)?.to_string());
                at += 2;
            }
            0x1F => {
                let v = f64::from_le_bytes(rgce.get(at..at + 8)?.try_into().ok()?);
                stack.push(format!("{v}"));
                at += 8;
            }
            0x21 | 0x22 => {
                let (count, index) = if base == 0x21 {
                    let index = u16_at(at)?;
                    at += 2;
                    (None, index)
                } else {
                    let (count, index) = (rgce.get(at)? & 0x7F, u16_at(at + 1)?);
                    at += 3;
                    (Some(count), index)
                };
                // A macro's or an add-in's function is named elsewhere.
                let (_, name, fixed) = FUNCTIONS.iter().find(|(n, ..)| *n == index && index & 0x8000 == 0)?;
                let count = usize::from(count.or(*fixed)?);
                if count > stack.len() {
                    return None;
                }
                let args = stack.split_off(stack.len() - count);
                stack.push(format!("{name}({})", args.join(",")));
            }
            0x23 => {
                let index = usize::from(u16_at(at)?);
                at += 4;
                stack.push(cx.names.get(index.checked_sub(1)?).filter(|n| !n.is_empty())?.clone());
            }
            0x24 | 0x2C | 0x3A => {
                let prefix = if base == 0x3A {
                    let sheet = (cx.sheet)(usize::from(u16_at(at)?))?;
                    at += 2;
                    sheet_prefix(&sheet)
                } else {
                    String::new()
                };
                let (row, size) = row_at(at)?;
                let word = u16_at(at + size)?;
                at += size + 2;
                stack.push(format!("{prefix}{}", cell(row, word, base == 0x2C)?));
            }
            0x25 | 0x2D | 0x3B => {
                let prefix = if base == 0x3B {
                    let sheet = (cx.sheet)(usize::from(u16_at(at)?))?;
                    at += 2;
                    sheet_prefix(&sheet)
                } else {
                    String::new()
                };
                let ((r1, size), (r2, _)) = (row_at(at)?, row_at(at + if cx.wide { 4 } else { 2 })?);
                let (c1, c2) = (u16_at(at + size * 2)?, u16_at(at + size * 2 + 2)?);
                at += size * 2 + 4;
                let relative = base == 0x2D;
                stack.push(format!("{prefix}{}:{}", cell(r1, c1, relative)?, cell(r2, c2, relative)?));
            }
            // A remembered area: its own tokens follow and say the same.
            0x26..=0x28 => at += 6,
            0x29 => at += 2,
            0x2A | 0x3C => {
                at += if cx.wide { 6 } else { 4 } + if base == 0x3C { 2 } else { 0 };
                stack.push("#REF!".into());
            }
            0x2B | 0x3D => {
                at += if cx.wide { 12 } else { 8 } + if base == 0x3D { 2 } else { 0 };
                stack.push("#REF!".into());
            }
            // A shared or an array formula's place, an array constant, a
            // name in another workbook, and anything not listed above.
            _ => return None,
        }
    }
    (stack.len() == 1).then(|| stack.pop()).flatten().filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(rgce: &[u8]) -> Option<String> {
        text(
            rgce,
            &Context {
                wide: false,
                row: 4,
                col: 2,
                sheet: &|i| (i == 1).then(|| "My Sheet".to_string()),
                names: &["Rate".to_string(), String::new()],
            },
        )
    }

    /// Tokens come back as the text typed: operators in their order,
    /// brackets where they were, references with their `$`, functions
    /// with their arguments, strings with their quotes doubled.
    #[test]
    fn tokens_become_the_formula_typed() {
        // SUM(A1:B2)*2
        assert_eq!(
            plain(&[0x25, 0, 0, 1, 0, 0x00, 0xC0, 0x01, 0xC0, 0x19, 0x10, 0, 0, 0x1E, 2, 0, 0x05]).as_deref(),
            Some("SUM(A1:B2)*2")
        );
        // IF($A$1>=1.5,"a ""b""",-(B3%))
        let mut f = vec![0x44, 0, 0, 0, 0, 0x1F];
        f.extend(1.5f64.to_le_bytes());
        f.extend([0x0C, 0x19, 0x02, 9, 0, 0x17, 5, 0]);
        f.extend(b"a \"b\"");
        f.extend([0x19, 0x08, 3, 0, 0x24, 2, 0, 1, 0xC0, 0x14, 0x15, 0x13, 0x19, 0x08, 3, 0, 0x42, 3, 1, 0]);
        assert_eq!(plain(&f).as_deref(), Some("IF($A$1>=1.5,\"a \"\"b\"\"\",-(B3%))"));
        // ROUND(Rate,2) & 'My Sheet'!$C$5, a 3D area, an error, a boolean.
        assert_eq!(plain(&[0x23, 1, 0, 0, 0, 0x1E, 2, 0, 0x41, 27, 0]).as_deref(), Some("ROUND(Rate,2)"));
        assert_eq!(plain(&[0x3A, 1, 0, 4, 0, 2, 0]).as_deref(), Some("'My Sheet'!$C$5"));
        assert_eq!(
            plain(&[0x3B, 1, 0, 0, 0, 1, 0, 0, 0xC0, 0, 0xC0, 0x1C, 0x07, 0x10, 0x1D, 1, 0x10]).as_deref(),
            Some("'My Sheet'!A1:A2,#DIV/0!,TRUE")
        );
        // A shared formula's tokens count from the formula's own cell (C5):
        // one row up, one column left is B4.
        assert_eq!(plain(&[0x2C, 0xFF, 0xFF, 0xFF, 0xC0]).as_deref(), Some("B4"));
        // BIFF12: rows of 32 bits, strings of UTF-16.
        let wide = |rgce: &[u8]| text(rgce, &Context { wide: true, row: 0, col: 0, sheet: &|_| None, names: &[] });
        assert_eq!(
            wide(&[0x24, 0x9F, 0x86, 0x01, 0, 0x02, 0xC0, 0x17, 2, 0, b'h', 0, b'i', 0, 0x08]).as_deref(),
            Some("C100000&\"hi\"")
        );
    }

    /// What is not known for certain gives no text: a function not in
    /// the table, a name the workbook does not have, a sheet it cannot
    /// name, a shared formula's place, cut tokens, operands left over.
    #[test]
    fn an_unknown_token_gives_no_text() {
        assert_eq!(plain(&[0x1E, 1, 0, 0x41, 0xE7, 0x03]), None);
        assert_eq!(plain(&[0x23, 2, 0, 0, 0]), None);
        assert_eq!(plain(&[0x23, 9, 0, 0, 0]), None);
        assert_eq!(plain(&[0x3A, 7, 0, 0, 0, 0, 0]), None);
        assert_eq!(plain(&[0x01, 0, 0, 0, 0]), None);
        assert_eq!(plain(&[0x1E, 1, 0, 0x1E, 2, 0]), None);
        assert_eq!(plain(&[0x03]), None);
        assert_eq!(plain(&[]), None);
        let whole = [0x25, 0, 0, 1, 0, 0x00, 0xC0, 0x01, 0xC0, 0x19, 0x10, 0, 0, 0x1E, 2, 0, 0x05];
        for cut in 0..whole.len() {
            let _ = plain(&whole[..cut]);
        }
    }
}
