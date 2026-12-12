//! Mach-O binaries, thin and universal: what `otool -l` is asked first —
//! the libraries linked, the run paths, the OS and SDK built for, the
//! UUID, whether it is encrypted or signed (and by which identifier,
//! with which entitlements), then its segments and sections. A universal
//! binary says the same of each slice. Every offset is checked.

use crate::binkit::{LIST, Out, Src, be, flags, named, num, pick, text};
use crate::schema::Node;
use crate::util;

const CPUS: [(u64, &str); 8] = [
    (7, "x86"),
    (0x0100_0007, "x86-64"),
    (12, "ARM"),
    (0x0100_000c, "ARM64"),
    (0x0200_000c, "ARM64 (32-bit pointers)"),
    (18, "PowerPC"),
    (0x0100_0012, "PowerPC64"),
    (6, "m68k"),
];

const KINDS: [(u64, &str); 12] = [
    (1, "object"),
    (2, "executable"),
    (3, "fixed VM shared library"),
    (4, "core dump"),
    (5, "preloaded executable"),
    (6, "dynamic library"),
    (7, "dynamic linker"),
    (8, "bundle"),
    (9, "dynamic library stub"),
    (10, "debug symbols (dSYM)"),
    (11, "kernel extension"),
    (12, "file set"),
];

const PLATFORMS: [(u64, &str); 12] = [
    (1, "macOS"),
    (2, "iOS"),
    (3, "tvOS"),
    (4, "watchOS"),
    (5, "bridgeOS"),
    (6, "Mac Catalyst"),
    (7, "iOS simulator"),
    (8, "tvOS simulator"),
    (9, "watchOS simulator"),
    (10, "DriverKit"),
    (11, "visionOS"),
    (12, "visionOS simulator"),
];

const HEADER_FLAGS: [(u64, &str); 8] = [
    (0x20_0000, "PIE"),
    (0x80, "two-level namespace"),
    (0x8000, "weak definitions"),
    (0x2_0000, "no heap execution"),
    (0x100_0000, "app-extension safe"),
    (0x2000, "subsections via symbols"),
    (0x80_0000, "has TLV descriptors"),
    (0x1_0000, "binds to weak"),
];

/// A packed version: `xxxx.yy.zz`.
fn version(v: u64) -> String {
    let (a, b, c) = (v >> 16, v >> 8 & 0xff, v & 0xff);
    if c == 0 { format!("{a}.{b}") } else { format!("{a}.{b}.{c}") }
}

/// Read a Mach-O file: a thin binary, or each slice of a universal one.
pub fn read(src: &Src) -> Option<Out> {
    let b = src.head();
    let mut o = Out::default();
    let mut nodes = Vec::new();
    match be(b, 0, 4)? {
        0xcafe_babe | 0xcafe_babf => {
            let (wide, count) = (be(b, 0, 4)? == 0xcafe_babf, be(b, 4, 4)?);
            if count == 0 || count >= 40 {
                return None;
            }
            o.label = Some("Mach-O universal binary".into());
            let mut names = Vec::new();
            for i in 0..count as usize {
                let at = 8 + i * if wide { 32 } else { 20 };
                let w = if wide { 8 } else { 4 };
                let (Some(cpu), Some(off), Some(size)) = (be(b, at, 4), be(b, at + 8, w), be(b, at + 8 + w, w)) else {
                    break;
                };
                let cpu = cpu_name(cpu, be(b, at + 4, 4).unwrap_or(0));
                nodes.push(Node::new(0, format!("{cpu} slice"), format!("at 0x{off:x} · {}", util::size(size))));
                let mut slice = Out::default();
                thin(src, off, &mut slice, &mut nodes, 1);
                // The first slice speaks for the file; each says its own below.
                if i == 0 {
                    o.meta = slice.meta.into_iter().filter(|(k, _)| k != "machine").collect();
                    o.lead = slice.lead.into_iter().filter(|l| *l != cpu).collect();
                }
                names.push(cpu);
            }
            o.meta.insert(0, ("architectures".into(), names.join(", ")));
            o.lead.insert(0, names.join(" + "));
        }
        _ => thin(src, 0, &mut o, &mut nodes, 0)?,
    }
    o.tree(nodes);
    Some(o)
}

fn cpu_name(cpu: u64, sub: u64) -> String {
    match (cpu, sub & 0xff_ffff) {
        (0x0100_000c, 2) => "ARM64e".into(),
        (0x0100_0007, 8) => "x86-64 (Haswell)".into(),
        (12, 9) => "ARMv7".into(),
        (12, 11) => "ARMv7s".into(),
        (12, 12) => "ARMv7k".into(),
        _ => pick(&CPUS, cpu, "cpu"),
    }
}

/// One thin Mach-O at `base`: its facts into `o`, its parts as tree rows
/// from `depth` down.
fn thin(src: &Src, base: u64, o: &mut Out, nodes: &mut Vec<Node>, depth: usize) -> Option<()> {
    let h = src.upto(base, 32);
    let (wide, big) = match be(&h, 0, 4)? {
        0xfeed_face => (false, true),
        0xcefa_edfe => (false, false),
        0xfeed_facf => (true, true),
        0xcffa_edfe => (true, false),
        _ => return None,
    };
    let n = |b: &[u8], at: usize, len: usize| num(b, at, len, big).unwrap_or(0);
    let (kind, count, size, hflags) = (n(&h, 12, 4), n(&h, 16, 4), n(&h, 20, 4), n(&h, 24, 4));
    o.both("type", pick(&KINDS, kind, "file type"));
    o.both("machine", cpu_name(n(&h, 4, 4), n(&h, 8, 4)));
    o.kv(
        "class",
        format!("{}, {}", if wide { "64-bit" } else { "32-bit" }, if big { "big-endian" } else { "little-endian" }),
    );
    let said = flags(hflags & 0x1a3_a080, &HEADER_FLAGS);
    if !said.is_empty() {
        o.kv("flags", said);
    }
    let cmds = src.upto(base + if wide { 32 } else { 28 }, (size as usize).min(4 << 20));
    let (mut at, mut libs, mut rpaths, mut segs, mut seen) =
        (0usize, Vec::new(), Vec::new(), Vec::new(), Vec::<(u64, usize)>::new());
    let mut signature = None;
    // A load command's string: an offset from the command's start.
    let lc_str = |c: &[u8], field: usize| text(c.get(n(c, field, 4) as usize..).unwrap_or_default());
    for _ in 0..count.min(4096) {
        let (cmd, len) = (n(&cmds, at, 4), n(&cmds, at + 4, 4) as usize);
        let Some(c) = cmds.get(at..at.checked_add(len)?).filter(|_| len >= 8) else { break };
        at += len;
        match seen.iter_mut().find(|(k, _)| *k == cmd) {
            Some(s) => s.1 += 1,
            None => seen.push((cmd, 1)),
        }
        match cmd & 0x7fff_ffff {
            // A segment and its sections.
            1 | 0x19 => {
                let w = if cmd == 0x19 { 8 } else { 4 };
                let (vmaddr, vmsize, off, filesize) =
                    (n(c, 24, w), n(c, 24 + w, w), n(c, 24 + 2 * w, w), n(c, 24 + 3 * w, w));
                let prot = n(c, 24 + 4 * w + 4, 4);
                let rwx: String = [(1, 'R'), (2, 'W'), (4, 'X')]
                    .iter()
                    .map(|(m, ch)| if prot & m != 0 { *ch } else { '-' })
                    .collect();
                let name = text(c.get(8..24)?);
                segs.push(Node::new(
                    depth + 1,
                    if name.is_empty() { "(unnamed)".into() } else { name },
                    format!(
                        "vm 0x{vmaddr:x} · {} in memory · {} at 0x{off:x} · {rwx}",
                        util::size(vmsize),
                        util::size(filesize)
                    ),
                ));
                let (first, step) = (24 + 4 * w + 16, if cmd == 0x19 { 80 } else { 68 });
                for i in 0..(n(c, 24 + 4 * w + 8, 4) as usize).min(LIST) {
                    let Some(s) = c.get(first + i * step..first + (i + 1) * step) else { break };
                    let (addr, size) = (n(s, 32, w), n(s, 32 + w, w));
                    segs.push(Node::new(depth + 2, text(&s[..16]), format!("0x{addr:x} · {}", util::size(size))));
                }
            }
            0xc | 0x18 | 0x1f | 0x20 | 0x23 => {
                let how = match cmd & 0x7fff_ffff {
                    0x18 => " · weak",
                    0x1f => " · re-exported",
                    0x20 => " · lazy",
                    0x23 => " · upward",
                    _ => "",
                };
                libs.push((
                    lc_str(c, 8),
                    format!("version {} · compatible with {}{how}", version(n(c, 16, 4)), version(n(c, 20, 4))),
                ));
            }
            0xd => {
                o.both("install name", lc_str(c, 8));
                o.kv("library version", format!("{} (compatible with {})", version(n(c, 16, 4)), version(n(c, 20, 4))));
            }
            0xe => o.kv("dynamic linker", lc_str(c, 8)),
            0x1c => rpaths.push((lc_str(c, 8), String::new())),
            0x1b => o.kv(
                "uuid",
                crate::binkit::guid(&{
                    // A UUID is written in plain byte order: the GUID helper's
                    // little-endian fields are turned back first.
                    let u = c.get(8..24)?;
                    [
                        u[3], u[2], u[1], u[0], u[5], u[4], u[7], u[6], u[8], u[9], u[10], u[11], u[12], u[13], u[14],
                        u[15],
                    ]
                })?,
            ),
            0x24 | 0x25 | 0x2f | 0x30 => {
                let os = ["macOS", "iOS", "tvOS", "watchOS"][match cmd {
                    0x24 => 0,
                    0x25 => 1,
                    0x2f => 2,
                    _ => 3,
                }];
                o.kv("built for", format!("{os} {} or later (SDK {})", version(n(c, 8, 4)), version(n(c, 12, 4))));
            }
            0x32 => {
                let os = pick(&PLATFORMS, n(c, 8, 4), "platform");
                o.kv("built for", format!("{os} {} or later (SDK {})", version(n(c, 12, 4)), version(n(c, 16, 4))));
            }
            0x2a => {
                let v = n(c, 8, 8);
                if v != 0 {
                    o.kv("source version", format!("{}.{}.{}", v >> 40, v >> 30 & 0x3ff, v >> 20 & 0x3ff));
                }
            }
            0x28 => o.kv("entry", format!("file offset 0x{:x}", n(c, 8, 8))),
            0x21 | 0x2c => o.kv(
                "encryption",
                if n(c, 16, 4) == 0 {
                    "not encrypted (decrypted or never was)".to_string()
                } else {
                    format!("encrypted ({} from 0x{:x}, scheme {})", util::size(n(c, 12, 4)), n(c, 8, 4), n(c, 16, 4))
                },
            ),
            2 => o.kv("symbols", n(c, 12, 4).to_string()),
            0xb => o.kv(
                "symbol kinds",
                format!("{} local, {} defined external, {} undefined", n(c, 12, 4), n(c, 20, 4), n(c, 28, 4)),
            ),
            0x1d => signature = Some((n(c, 8, 4), n(c, 12, 4))),
            _ => {}
        }
    }
    o.kv("load commands", count.to_string());
    if !libs.is_empty() {
        o.kv(
            "links",
            libs.iter().map(|l| l.0.rsplit('/').next().unwrap_or(&l.0).to_string()).collect::<Vec<_>>().join(", "),
        );
    }
    let list = |nodes: &mut Vec<Node>, title: &str, rows: Vec<(String, String)>| {
        if !rows.is_empty() {
            nodes.push(Node::new(depth, title, rows.len().to_string()));
            nodes.extend(rows.into_iter().take(LIST).map(|(k, v)| Node::new(depth + 1, k, v)));
        }
    };
    list(nodes, "linked libraries", libs);
    if !rpaths.is_empty() {
        o.kv("rpaths", rpaths.iter().map(|r| r.0.clone()).collect::<Vec<_>>().join(", "));
    }
    list(nodes, "run paths", rpaths);
    match signature {
        Some((off, len)) => signed(src, base + off, len, o, nodes, depth),
        None => o.kv("code signature", "none"),
    }
    if !segs.is_empty() {
        nodes.push(Node::new(depth, "segments", segs.iter().filter(|s| s.depth == depth + 1).count().to_string()));
        nodes.append(&mut segs);
    }
    let names =
        seen.iter().map(|(cmd, n)| (lc_name(*cmd), if *n == 1 { String::new() } else { format!("× {n}") })).collect();
    list(nodes, "load commands", names);
    Some(())
}

fn lc_name(cmd: u64) -> String {
    const NAMES: [(u64, &str); 30] = [
        (1, "LC_SEGMENT"),
        (2, "LC_SYMTAB"),
        (4, "LC_THREAD"),
        (5, "LC_UNIXTHREAD"),
        (0xb, "LC_DYSYMTAB"),
        (0xc, "LC_LOAD_DYLIB"),
        (0xd, "LC_ID_DYLIB"),
        (0xe, "LC_LOAD_DYLINKER"),
        (0x11, "LC_ROUTINES"),
        (0x18, "LC_LOAD_WEAK_DYLIB"),
        (0x19, "LC_SEGMENT_64"),
        (0x1b, "LC_UUID"),
        (0x1c, "LC_RPATH"),
        (0x1d, "LC_CODE_SIGNATURE"),
        (0x1e, "LC_SEGMENT_SPLIT_INFO"),
        (0x1f, "LC_REEXPORT_DYLIB"),
        (0x21, "LC_ENCRYPTION_INFO"),
        (0x22, "LC_DYLD_INFO"),
        (0x24, "LC_VERSION_MIN_MACOSX"),
        (0x25, "LC_VERSION_MIN_IPHONEOS"),
        (0x26, "LC_FUNCTION_STARTS"),
        (0x28, "LC_MAIN"),
        (0x29, "LC_DATA_IN_CODE"),
        (0x2a, "LC_SOURCE_VERSION"),
        (0x2b, "LC_DYLIB_CODE_SIGN_DRS"),
        (0x2c, "LC_ENCRYPTION_INFO_64"),
        (0x2d, "LC_LINKER_OPTION"),
        (0x32, "LC_BUILD_VERSION"),
        (0x33, "LC_DYLD_EXPORTS_TRIE"),
        (0x34, "LC_DYLD_CHAINED_FIXUPS"),
    ];
    named(&NAMES, cmd & 0x7fff_ffff).map_or_else(|| format!("command 0x{cmd:x}"), str::to_string)
}

/// The code signature's blobs (all big-endian): the code directory names
/// the identifier and the team, the entitlements are a property list,
/// and a CMS blob with content means a real certificate signed it.
fn signed(src: &Src, at: u64, len: u64, o: &mut Out, nodes: &mut Vec<Node>, depth: usize) {
    let b = src.upto(at, (len as usize).min(4 << 20));
    if be(&b, 0, 4) != Some(0xfade_0cc0) {
        o.kv("code signature", format!("present, {}", util::size(len)));
        return;
    }
    let (mut ident, mut team, mut how, mut keys) = (String::new(), String::new(), "ad hoc", Vec::new());
    let mut said = Vec::new();
    for i in 0..be(&b, 8, 4).unwrap_or(0).min(32) as usize {
        let Some(off) = be(&b, 16 + 8 * i, 4).map(|o| o as usize) else { break };
        let (Some(magic), Some(size)) = (be(&b, off, 4), be(&b, off + 4, 4)) else { continue };
        let Some(blob) = b.get(off..off.saturating_add(size as usize)) else { continue };
        match magic {
            0xfade_0c02 => {
                let n = |at: usize| be(blob, at, 4).unwrap_or(0);
                ident = text(blob.get(n(20) as usize..).unwrap_or_default());
                if n(8) >= 0x20200 && n(48) != 0 {
                    team = text(blob.get(n(48) as usize..).unwrap_or_default());
                }
                said.push(flags(
                    n(12) & 0x3_0002,
                    &[(2, "ad hoc"), (0x1_0000, "hardened runtime"), (0x2_0000, "linker-signed")],
                ));
                said.push(format!(
                    "{} hashes",
                    pick(
                        &[(1, "SHA-1"), (2, "SHA-256"), (3, "SHA-256 (truncated)"), (4, "SHA-384")],
                        be(blob, 37, 1).unwrap_or(0),
                        "hash"
                    )
                ));
            }
            0xfade_7171 => {
                let xml = String::from_utf8_lossy(blob.get(8..).unwrap_or_default()).into_owned();
                keys = xml
                    .split("<key>")
                    .skip(1)
                    .filter_map(|k| k.split_once("</key>"))
                    .map(|(k, _)| k.to_string())
                    .take(LIST)
                    .collect();
            }
            0xfade_0b01 if size > 8 => how = "a certificate",
            _ => {}
        }
    }
    let said: Vec<String> = said.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    let mut v = if how == "ad hoc" { "ad hoc signed".to_string() } else { format!("signed with {how}") };
    if !ident.is_empty() {
        v.push_str(&format!(" as {ident}"));
        o.kv("signing identifier", ident);
    }
    if !team.is_empty() {
        v.push_str(&format!(" (team {team})"));
        o.kv("team", team);
    }
    o.kv("code signature", format!("{v} (not verified here)"));
    o.lead(if how == "ad hoc" { "ad hoc signed" } else { "signed" });
    nodes.push(Node::new(depth, "code signature", v));
    nodes.extend(said.into_iter().map(|s| Node::new(depth + 1, s, "")));
    if !keys.is_empty() {
        o.kv("entitlements", keys.join(", "));
        nodes.push(Node::new(depth + 1, "entitlements", keys.len().to_string()));
        nodes.extend(keys.into_iter().map(|k| Node::new(depth + 2, k, "")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Body;

    fn cmd(id: u32, body: &[u8]) -> Vec<u8> {
        let mut b = id.to_le_bytes().to_vec();
        let len = (8 + body.len()).next_multiple_of(8);
        b.extend((len as u32).to_le_bytes());
        b.extend(body);
        b.resize(len, 0);
        b
    }

    fn words(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// A 64-bit ARM64 executable: a segment with a section, two libraries,
    /// a run path, a UUID, a build version, an entry and a signature.
    fn sample() -> Vec<u8> {
        let mut seg = vec![0u8; 64 + 80];
        seg[..6].copy_from_slice(b"__TEXT");
        seg[16..24].copy_from_slice(&0x1_0000_0000u64.to_le_bytes());
        seg[24..32].copy_from_slice(&0x4000u64.to_le_bytes());
        seg[40..48].copy_from_slice(&0x4000u64.to_le_bytes());
        seg[52..56].copy_from_slice(&5u32.to_le_bytes());
        seg[56..60].copy_from_slice(&1u32.to_le_bytes());
        seg[64..70].copy_from_slice(b"__text");
        seg[80..86].copy_from_slice(b"__TEXT");
        seg[96..104].copy_from_slice(&0x1_0000_1000u64.to_le_bytes());
        seg[104..112].copy_from_slice(&0x200u64.to_le_bytes());
        let dylib = |name: &str, v: u32| [words(&[24, 2, v, 0x1_0000]), name.as_bytes().to_vec()].concat();
        let mut cmds = vec![
            cmd(0x19, &seg),
            cmd(0xc, &dylib("/usr/lib/libSystem.B.dylib", 0x0541_0000)),
            cmd(0x18, &dylib("@rpath/Greet.framework/Greet", 0x1_0203)),
            cmd(0x8000_001c, &[words(&[12]), b"@executable_path/../Frameworks".to_vec()].concat()),
            cmd(
                0x1b,
                &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 0x00],
            ),
            cmd(0x32, &words(&[1, 0x000d_0000, 0x000e_0200, 0])),
            cmd(0x8000_0028, &0x3f00u64.to_le_bytes()),
            cmd(0x2c, &words(&[0x4000, 0x1000, 0])),
        ];
        // The signature sits after the commands: a superblob of a code
        // directory, entitlements and a CMS blob.
        let mut dir = vec![0u8; 52];
        for (at, v) in [(0, 0xfade_0c02u32), (8, 0x20400), (12, 0x1_0000), (20, 52), (48, 68)] {
            dir[at..at + 4].copy_from_slice(&v.to_be_bytes());
        }
        dir[37] = 2;
        dir.extend(b"com.example.app\0TEAM123456\0");
        let len = dir.len() as u32;
        dir[4..8].copy_from_slice(&len.to_be_bytes());
        let ent_xml = b"<plist><dict><key>com.apple.security.app-sandbox</key><true/><key>com.apple.security.network.client</key><true/></dict></plist>";
        let mut ent = [0xfade_7171u32.to_be_bytes(), (8 + ent_xml.len() as u32).to_be_bytes()].concat();
        ent.extend(ent_xml);
        let cms = [0xfade_0b01u32.to_be_bytes(), 12u32.to_be_bytes(), [1, 2, 3, 4]].concat();
        let mut blob = Vec::new();
        let mut at = 12 + 8 * 3;
        let mut index = Vec::new();
        for (kind, b) in [(0u32, &dir), (5, &ent), (0x1_0000, &cms)] {
            index.extend(kind.to_be_bytes());
            index.extend((at as u32).to_be_bytes());
            at += b.len();
            blob.extend(b.iter());
        }
        let sig = [
            0xfade_0cc0u32.to_be_bytes().to_vec(),
            (at as u32).to_be_bytes().to_vec(),
            3u32.to_be_bytes().to_vec(),
            index,
            blob,
        ]
        .concat();
        let size: usize = cmds.iter().map(Vec::len).sum::<usize>() + 16;
        cmds.push(cmd(0x1d, &words(&[(32 + size) as u32, sig.len() as u32])));
        let mut b = words(&[0xfeed_facf, 0x0100_000c, 0, 2, cmds.len() as u32, size as u32, 0x20_0080, 0]);
        b.extend(cmds.concat());
        b.extend(sig);
        b
    }

    fn has(o: &Out, depth: usize, label: &str, value: &str) -> bool {
        match &o.body {
            Some(Body::Tree { nodes }) => {
                nodes.iter().any(|n| n.depth == depth && n.label == label && n.value.contains(value))
            }
            _ => false,
        }
    }

    #[test]
    fn a_macho_says_what_it_links_what_it_was_built_for_and_who_signed_it() {
        let bytes = sample();
        assert_eq!(crate::detect::detect_name(&bytes, "app").format.id, "macho");
        let o = read(&Src::mem(&bytes)).unwrap();
        assert_eq!(o.lead, ["executable", "ARM64", "signed"]);
        assert_eq!((o.get("class"), o.get("flags")), (Some("64-bit, little-endian"), Some("PIE, two-level namespace")));
        assert_eq!(o.get("links"), Some("libSystem.B.dylib, Greet"));
        assert_eq!(o.get("rpaths"), Some("@executable_path/../Frameworks"));
        assert_eq!(o.get("uuid"), Some("11223344-5566-7788-99aa-bbccddeeff00"));
        assert_eq!(o.get("built for"), Some("macOS 13.0 or later (SDK 14.2)"));
        assert_eq!(
            (o.get("entry"), o.get("encryption")),
            (Some("file offset 0x3f00"), Some("not encrypted (decrypted or never was)"))
        );
        assert_eq!((o.get("signing identifier"), o.get("team")), (Some("com.example.app"), Some("TEAM123456")));
        assert_eq!(
            o.get("code signature"),
            Some("signed with a certificate as com.example.app (team TEAM123456) (not verified here)")
        );
        assert_eq!(o.get("entitlements"), Some("com.apple.security.app-sandbox, com.apple.security.network.client"));
        assert!(has(&o, 1, "/usr/lib/libSystem.B.dylib", "version 1345.0 · compatible with 1.0"), "{:?}", o.body);
        assert!(has(&o, 1, "@rpath/Greet.framework/Greet", "version 1.2.3 · compatible with 1.0 · weak"));
        assert!(has(&o, 1, "__TEXT", "vm 0x100000000 · 16.0 KB in memory · 16.0 KB at 0x0 · R-X"));
        assert!(has(&o, 2, "__text", "0x100001000 · 512 B") && has(&o, 1, "hardened runtime", ""));
        assert!(has(&o, 1, "LC_LOAD_DYLIB", "") && has(&o, 0, "load commands", "9"));
        for cut in 0..bytes.len() {
            read(&Src::mem(&bytes[..cut]));
        }
        for at in 0..bytes.len() {
            let mut b = bytes.clone();
            b[at] = 0xff;
            read(&Src::mem(&b));
        }
    }

    #[test]
    fn a_universal_binary_says_the_same_of_each_slice() {
        let thin = sample();
        let mut b = [0xcafe_babeu32, 2].iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        for (cpu, off) in [(0x0100_000cu32, 0x1000u32), (0x0100_0007, 0x2000)] {
            for v in [cpu, 0, off, thin.len() as u32, 12] {
                b.extend(v.to_be_bytes());
            }
        }
        b.resize(0x1000, 0);
        b.extend(&thin);
        b.resize(0x2000, 0);
        let mut intel = thin.clone();
        intel[4..8].copy_from_slice(&0x0100_0007u32.to_le_bytes());
        b.extend(intel);
        assert_eq!(crate::detect::detect_name(&b, "app").format.id, "macho");
        let o = read(&Src::mem(&b)).unwrap();
        assert_eq!(o.label.as_deref(), Some("Mach-O universal binary"));
        assert_eq!(o.lead, ["ARM64 + x86-64", "executable", "signed"]);
        assert_eq!(
            (o.get("architectures"), o.get("uuid")),
            (Some("ARM64, x86-64"), Some("11223344-5566-7788-99aa-bbccddeeff00"))
        );
        assert!(has(&o, 0, "x86-64 slice", "at 0x2000") && has(&o, 2, "/usr/lib/libSystem.B.dylib", "version"));
        assert!(has(&o, 3, "__text", "512 B"));
        // A 32-bit big-endian PowerPC object is still read.
        let ppc: Vec<u8> = [0xfeed_faceu32, 18, 0, 1, 0, 0, 0].iter().flat_map(|v| v.to_be_bytes()).collect();
        let o = read(&Src::mem(&ppc)).unwrap();
        assert_eq!(
            (o.lead.as_slice(), o.get("class")),
            (&["object".to_string(), "PowerPC".to_string()][..], Some("32-bit, big-endian"))
        );
        for cut in 0..0x1100 {
            read(&Src::mem(&b[..cut]));
        }
    }
}
