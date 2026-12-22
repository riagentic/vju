//! Compiled terminfo entries (what `tic` writes under `/usr/share/terminfo`):
//! the terminal's names, then every capability it sets — flags, numbers
//! and strings, the strings escaped as `infocmp` prints them — and the
//! extended ones a newer ncurses adds by name.

use crate::binkit::{Out, Src, group, le, text};
use crate::schema::Node;
use crate::sig::Hit;
use crate::util;

/// The capability names, in the order a compiled entry keeps them.
const BOOLS: [&str; 44] = [
    "bw", "am", "xsb", "xhp", "xenl", "eo", "gn", "hc", "km", "hs", "in", "da", "db", "mir", "msgr", "os", "eslok",
    "xt", "hz", "ul", "xon", "nxon", "mc5i", "chts", "nrrmc", "npc", "ndscr", "ccc", "bce", "hls", "xhpa", "crxm",
    "daisy", "xvpa", "sam", "cpix", "lpix", "OTbs", "OTns", "OTnc", "OTMT", "OTNL", "OTpt", "OTxr",
];
const NUMS: [&str; 39] = [
    "cols", "it", "lines", "lm", "xmc", "pb", "vt", "wsl", "nlab", "lh", "lw", "ma", "wnum", "colors", "pairs", "ncv",
    "bufsz", "spinv", "spinh", "maddr", "mjump", "mcs", "mls", "npins", "orc", "orl", "orhi", "orvi", "cps", "widcs",
    "btns", "bitwin", "bitype", "OTug", "OTdC", "OTdN", "OTdB", "OTdT", "OTkn",
];
const STRS: [&str; 414] = [
    "cbt", "bel", "cr", "csr", "tbc", "clear", "el", "ed", "hpa", "cmdch", "cup", "cud1", "home", "civis", "cub1",
    "mrcup", "cnorm", "cuf1", "ll", "cuu1", "cvvis", "dch1", "dl1", "dsl", "hd", "smacs", "blink", "bold", "smcup",
    "smdc", "dim", "smir", "invis", "prot", "rev", "smso", "smul", "ech", "rmacs", "sgr0", "rmcup", "rmdc", "rmir",
    "rmso", "rmul", "flash", "ff", "fsl", "is1", "is2", "is3", "if", "ich1", "il1", "ip", "kbs", "ktbc", "kclr",
    "kctab", "kdch1", "kdl1", "kcud1", "krmir", "kel", "ked", "kf0", "kf1", "kf10", "kf2", "kf3", "kf4", "kf5", "kf6",
    "kf7", "kf8", "kf9", "khome", "kich1", "kil1", "kcub1", "kll", "knp", "kpp", "kcuf1", "kind", "kri", "khts",
    "kcuu1", "rmkx", "smkx", "lf0", "lf1", "lf10", "lf2", "lf3", "lf4", "lf5", "lf6", "lf7", "lf8", "lf9", "rmm",
    "smm", "nel", "pad", "dch", "dl", "cud", "ich", "indn", "il", "cub", "cuf", "rin", "cuu", "pfkey", "pfloc", "pfx",
    "mc0", "mc4", "mc5", "rep", "rs1", "rs2", "rs3", "rf", "rc", "vpa", "sc", "ind", "ri", "sgr", "hts", "wind", "ht",
    "tsl", "uc", "hu", "iprog", "ka1", "ka3", "kb2", "kc1", "kc3", "mc5p", "rmp", "acsc", "pln", "kcbt", "smxon",
    "rmxon", "smam", "rmam", "xonc", "xoffc", "enacs", "smln", "rmln", "kbeg", "kcan", "kclo", "kcmd", "kcpy", "kcrt",
    "kend", "kent", "kext", "kfnd", "khlp", "kmrk", "kmsg", "kmov", "knxt", "kopn", "kopt", "kprv", "kprt", "krdo",
    "kref", "krfr", "krpl", "krst", "kres", "ksav", "kspd", "kund", "kBEG", "kCAN", "kCMD", "kCPY", "kCRT", "kDC",
    "kDL", "kslt", "kEND", "kEOL", "kEXT", "kFND", "kHLP", "kHOM", "kIC", "kLFT", "kMSG", "kMOV", "kNXT", "kOPT",
    "kPRV", "kPRT", "kRDO", "kRPL", "kRIT", "kRES", "kSAV", "kSPD", "kUND", "rfi", "kf11", "kf12", "kf13", "kf14",
    "kf15", "kf16", "kf17", "kf18", "kf19", "kf20", "kf21", "kf22", "kf23", "kf24", "kf25", "kf26", "kf27", "kf28",
    "kf29", "kf30", "kf31", "kf32", "kf33", "kf34", "kf35", "kf36", "kf37", "kf38", "kf39", "kf40", "kf41", "kf42",
    "kf43", "kf44", "kf45", "kf46", "kf47", "kf48", "kf49", "kf50", "kf51", "kf52", "kf53", "kf54", "kf55", "kf56",
    "kf57", "kf58", "kf59", "kf60", "kf61", "kf62", "kf63", "el1", "mgc", "smgl", "smgr", "fln", "sclk", "dclk",
    "rmclk", "cwin", "wingo", "hup", "dial", "qdial", "tone", "pulse", "hook", "pause", "wait", "u0", "u1", "u2", "u3",
    "u4", "u5", "u6", "u7", "u8", "u9", "op", "oc", "initc", "initp", "scp", "setf", "setb", "cpi", "lpi", "chr",
    "cvr", "defc", "swidm", "sdrfq", "sitm", "slm", "smicm", "snlq", "snrmq", "sshm", "ssubm", "ssupm", "sum", "rwidm",
    "ritm", "rlm", "rmicm", "rshm", "rsubm", "rsupm", "rum", "mhpa", "mcud1", "mcub1", "mcuf1", "mvpa", "mcuu1",
    "porder", "mcud", "mcub", "mcuf", "mcuu", "scs", "smgb", "smgbp", "smglp", "smgrp", "smgt", "smgtp", "sbim",
    "scsd", "rbim", "rcsd", "subcs", "supcs", "docr", "zerom", "csnm", "kmous", "minfo", "reqmp", "getm", "setaf",
    "setab", "pfxl", "devt", "csin", "s0ds", "s1ds", "s2ds", "s3ds", "smglr", "smgtb", "birep", "binel", "bicr",
    "colornm", "defbi", "endbi", "setcolor", "slines", "dispc", "smpch", "rmpch", "smsc", "rmsc", "pctrm", "scesc",
    "scesa", "ehhlm", "elhlm", "elohlm", "erhlm", "ethlm", "evhlm", "sgr1", "slength", "OTi2", "OTrs", "OTnl", "OTbc",
    "OTko", "OTma", "OTG2", "OTG3", "OTG1", "OTG4", "OTGR", "OTGL", "OTGU", "OTGD", "OTGH", "OTGV", "OTGC", "meml",
    "memu", "box1",
];

/// The header's six numbers, when they describe a file of this length.
fn header(b: &[u8]) -> Option<([usize; 5], usize)> {
    let wide = match le(b, 0, 2)? {
        0o432 => 2,
        0o1036 => 4,
        _ => return None,
    };
    let n = |i: usize| le(b, 2 + 2 * i, 2).map(|v| v as usize);
    let h = [n(0)?, n(1)?, n(2)?, n(3)?, n(4)?];
    // A name of printable words, and counts no terminal exceeds.
    let names = b.get(12..12 + h[0])?;
    let ok = (2..=4096).contains(&h[0])
        && h[1] <= 256
        && h[2] <= 256
        && h[3] <= 2048
        && names.last() == Some(&0)
        && names[..names.len() - 1].iter().all(|c| (0x20..0x7f).contains(c));
    ok.then_some((h, wide))
}

/// By signature: the magic number and a header that fits.
pub fn magic(head: &[u8]) -> Option<Hit> {
    header(head).map(|_| ("terminfo", "terminfo magic and a header that fits"))
}

/// A capability string as `infocmp` writes it.
fn escaped(b: &[u8]) -> String {
    let mut s = String::new();
    for (i, &c) in b.iter().enumerate() {
        match c {
            0x1b => s.push_str("\\E"),
            b'\n' => s.push_str("\\n"),
            b'\r' => s.push_str("\\r"),
            b' ' if i == 0 || i + 1 == b.len() => s.push_str("\\s"),
            b',' => s.push_str("\\,"),
            b'^' => s.push_str("\\^"),
            b'\\' => s.push_str("\\\\"),
            0x7f => s.push_str("^?"),
            0x80 => s.push_str("\\0"),
            1..=0x1f => {
                s.push('^');
                s.push(char::from(c + 0x40));
            }
            0x20..=0x7e => s.push(char::from(c)),
            _ => s.push_str(&format!("\\{c:03o}")),
        }
    }
    s
}

/// A number of `wide` bytes, signed: -1 is absent, -2 cancelled.
fn number(b: &[u8], at: usize, wide: usize) -> Option<i64> {
    let v = le(b, at, wide)?;
    Some(if wide == 2 { i64::from(v as u16 as i16) } else { i64::from(v as u32 as i32) })
}

/// The string at `off` of `table`, up to its NUL.
fn string(table: &[u8], off: i64) -> Option<&[u8]> {
    let rest = table.get(usize::try_from(off).ok()?..)?;
    Some(&rest[..rest.iter().position(|c| *c == 0)?])
}

/// The view of a compiled entry.
pub fn read(src: &Src) -> Option<Out> {
    let b = src.upto(0, 1 << 20);
    let (h, wide) = header(&b)?;
    let mut o = Out::default();
    let names = text(&b[12..12 + h[0]]);
    let mut parts: Vec<&str> = names.split('|').collect();
    let about = if parts.len() > 1 { parts.pop() } else { None };
    o.both("terminal", parts.first().copied().unwrap_or_default());
    if let Some(about) = about {
        o.both("description", about);
    }
    if parts.len() > 1 {
        o.kv("also called", parts[1..].join(", "));
    }
    o.kv("numbers", if wide == 4 { "32-bit (the newer format)" } else { "16-bit" });

    let mut at = 12 + h[0];
    let bools: Vec<(String, String)> = (0..h[1])
        .filter(|i| matches!(b.get(at + i), Some(1 | 0xfe)))
        .map(|i| (i, if b[at + i] == 1 { String::new() } else { "cancelled".to_string() }))
        .map(|(i, v)| (BOOLS.get(i).map_or_else(|| format!("flag {i}"), |n| n.to_string()), v))
        .collect();
    at += h[1];
    at += at % 2;
    let nums: Vec<(String, String)> = (0..h[2])
        .filter_map(|i| Some((i, number(&b, at + i * wide, wide)?)))
        .filter(|(_, v)| *v >= 0 || *v == -2)
        .map(|(i, v)| (i, if v == -2 { "cancelled".to_string() } else { v.to_string() }))
        .map(|(i, v)| (NUMS.get(i).map_or_else(|| format!("number {i}"), |n| n.to_string()), v))
        .collect();
    at += h[2] * wide;
    let table = b.get(at + h[3] * 2..).map(|t| &t[..h[4].min(t.len())]).unwrap_or_default();
    let strs: Vec<(String, String)> = (0..h[3])
        .filter_map(|i| {
            let off = number(&b, at + i * 2, 2)?;
            // -2: the entry takes away what one it builds on sets.
            Some((i, if off == -2 { "cancelled".to_string() } else { escaped(string(table, off)?) }))
        })
        .map(|(i, v)| (STRS.get(i).map_or_else(|| format!("string {i}"), |n| n.to_string()), v))
        .collect();
    at += h[3] * 2 + h[4];
    at += at % 2;

    // The extended part: counts, values, then the names of all three kinds.
    let mut extended: Vec<(String, String)> = Vec::new();
    if let (Some(nb), Some(nn), Some(ns), Some(size)) =
        (le(&b, at, 2), le(&b, at + 2, 2), le(&b, at + 4, 2), le(&b, at + 8, 2))
    {
        let (nb, nn, ns) = (nb as usize, nn as usize, ns as usize);
        if nb + nn + ns <= 4096 {
            let flags = at + 10;
            let numbers = flags + nb + (flags + nb) % 2;
            let offsets = numbers + nn * wide;
            let table = b
                .get(offsets + (ns + nb + nn + ns) * 2..)
                .map(|t| &t[..(size as usize).min(t.len())])
                .unwrap_or_default();
            // The names follow the last string value in the same table.
            let values: Vec<Option<&[u8]>> = (0..ns).map(|i| string(table, number(&b, offsets + i * 2, 2)?)).collect();
            let names_at = values
                .iter()
                .flatten()
                .map(|v| v.as_ptr() as usize - table.as_ptr() as usize + v.len() + 1)
                .max()
                .unwrap_or(0);
            let names = table.get(names_at..).unwrap_or_default();
            let name = |i: usize| -> String {
                number(&b, offsets + (ns + i) * 2, 2)
                    .and_then(|off| string(names, off))
                    .map(text)
                    .unwrap_or_else(|| format!("extended {i}"))
            };
            for i in (0..nb).filter(|i| b.get(flags + i) == Some(&1)) {
                extended.push((name(i), String::new()));
            }
            for i in 0..nn {
                if let Some(v) = number(&b, numbers + i * wide, wide).filter(|v| *v >= 0) {
                    extended.push((name(nb + i), v.to_string()));
                }
            }
            for (i, v) in values.iter().enumerate() {
                match v {
                    Some(v) => extended.push((name(nb + nn + i), escaped(v))),
                    None if number(&b, offsets + i * 2, 2) == Some(-2) => {
                        extended.push((name(nb + nn + i), "cancelled".into()))
                    }
                    None => {}
                }
            }
        }
    }
    let total = bools.len() + nums.len() + strs.len() + extended.len();
    o.both("capabilities", util::counted(total, "capability", "capabilities"));
    for (key, list) in [("colours", "colors"), ("columns", "cols"), ("lines", "lines")] {
        if let Some((_, v)) = nums.iter().find(|(k, _)| k == list) {
            o.kv(key, v.clone());
        }
    }
    let mut nodes: Vec<Node> = Vec::new();
    group(&mut nodes, "flags", bools.len(), bools);
    group(&mut nodes, "numbers", nums.len(), nums);
    // Every string is shown: a terminal's whole point.
    let count = strs.len();
    nodes.push(Node { depth: 0, label: "strings".into(), value: count.to_string() });
    nodes.extend(strs.into_iter().map(|(label, value)| Node { depth: 1, label, value }));
    if !extended.is_empty() {
        nodes.push(Node { depth: 0, label: "extended (named in the file)".into(), value: extended.len().to_string() });
        nodes.extend(extended.into_iter().map(|(label, value)| Node { depth: 1, label, value }));
    }
    o.tree(nodes);
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Body;

    /// An entry with two flags, three numbers, two strings and one
    /// extended flag, number and string.
    fn sample() -> Vec<u8> {
        let words = |v: &[i16]| -> Vec<u8> { v.iter().flat_map(|w| w.to_le_bytes()).collect() };
        let names = b"vt-test|vt|a test terminal\0";
        let table = b"\x07\0\x1b[H\x1b[2J\0";
        let mut b = words(&[0o432, names.len() as i16, 2, 3, 6, table.len() as i16]);
        b.extend(names);
        b.extend([0, 1]);
        b.extend([0u8; 1].iter().take(b.len() % 2));
        b.extend(words(&[80, -1, 24]));
        b.extend(words(&[-1, 0, -1, -1, -1, 2]));
        b.extend(table);
        b.extend([0u8; 1].iter().take(b.len() % 2));
        // Extended: one of each; values "x\0", names "AX\0E3\0Cs\0".
        b.extend(words(&[1, 1, 1, 4, 14]));
        b.extend([1, 0]);
        b.extend(words(&[7]));
        b.extend(words(&[0, 0, 3, 6]));
        b.extend(b"\x1bx\0AX\0U8\0Cs\0");
        b
    }

    #[test]
    fn a_terminfo_entry_lists_its_capabilities() {
        let b = sample();
        assert_eq!(crate::detect::detect_name(&b, "vt-test").format.id, "terminfo");
        let o = read(&Src::mem(&b)).unwrap();
        assert_eq!(o.lead, ["vt-test", "a test terminal", "8 capabilities"]);
        assert_eq!((o.get("also called"), o.get("columns")), (Some("vt"), Some("80")));
        let Some(Body::Tree { nodes }) = &o.body else { panic!("no tree") };
        let said: Vec<String> = nodes.iter().map(|n| format!("{}={}", n.label, n.value)).collect();
        for want in ["am=", "cols=80", "lines=24", "bel=^G", "clear=\\E[H\\E[2J", "AX=", "U8=7", "Cs=\\Ex"] {
            assert!(said.iter().any(|s| s == want), "{want}: {said:?}");
        }
        for cut in 0..b.len() {
            read(&Src::mem(&b[..cut]));
        }
        for at in 0..b.len() {
            let mut bad = b.clone();
            bad[at] ^= 0xff;
            read(&Src::mem(&bad));
        }
    }
}
