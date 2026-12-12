//! Two containers that carry their directory as XML: a xar archive —
//! the macOS installer package — listed from its table of contents,
//! with what the package says of itself; and a Windows image (WIM),
//! whose images are named with their system, counts and sizes.

use crate::found::{self, Found, Item, READ_CAP, Shape, Src, be, le};
use crate::schema::{Listing, MEMBER_CAP, Peek};
use crate::util;
use crate::wrap::{attr, unescape};

/// The most of a package's own description read.
const SMALL: u64 = 1 << 20;

/// Read `id` from `src`; `None` when `id` is not this module's.
pub fn read(id: &str, src: &Src) -> Option<Result<Found, String>> {
    Some(match id {
        "pkg" => xar(src),
        "wim" => wim(src),
        _ => return None,
    })
}

// ---- xar ----

/// One `<file>` of a xar's table of contents, as it is being read.
#[derive(Default)]
struct Node {
    parent: Option<usize>,
    name: String,
    kind: String,
    size: u64,
    packed: u64,
    offset: u64,
    method: String,
    mode: String,
    owner: [String; 2],
    time: String,
    link: String,
}

/// The data of `node` in the heap that starts at `heap`, unpacked: a
/// small file, such as a package's description.
fn xar_file(src: &Src, heap: u64, node: &Node) -> Option<Vec<u8>> {
    let raw =
        src.exact(heap.checked_add(node.offset)?, node.packed.min(SMALL) as usize).filter(|_| node.packed <= SMALL)?;
    match node.method.as_str() {
        "zlib" => crate::streams::decode("zlib", &raw).ok().map(|(b, _)| b),
        "bzip2" => crate::archive::bunzip2(&raw).ok(),
        "stored" | "" => Some(raw),
        _ => None,
    }
}

fn xar(src: &Src) -> Result<Found, String> {
    let h = src.exact(0, 28).filter(|h| h.starts_with(b"xar!")).ok_or("no xar header")?;
    let n = |at: usize, len: usize| be(&h, at, len).unwrap_or(0);
    let (header, packed, size) = (n(4, 2), n(8, 8), n(16, 8));
    if packed > READ_CAP as u64 || size > READ_CAP as u64 {
        return Err("its table of contents is larger than this reader takes".into());
    }
    let raw = src.exact(header, packed as usize).ok_or("its table of contents is cut")?;
    let toc = crate::streams::decode("zlib", &raw).map_err(|_| "its table of contents does not unpack")?.0;
    let toc = String::from_utf8_lossy(&toc);
    let heap = header + packed;

    let mut found = Found::default();
    let (mut nodes, mut open, mut stack): (Vec<Node>, Vec<Option<usize>>, Vec<&str>) =
        (Vec::new(), Vec::new(), Vec::new());
    let (mut over, mut signed) = ((0usize, 0u64, 0u64), false);
    // The XML, tag by tag: a stack of open tags, and of open files.
    let mut rest = toc.as_ref();
    while let Some(at) = rest.find('<') {
        let text = &rest[..at];
        let Some(end) = rest[at..].find('>') else { break };
        let tag = &rest[at + 1..at + end];
        rest = &rest[at + end + 1..];
        if tag.starts_with(['?', '!']) {
            continue;
        }
        let name = tag.trim_start_matches('/').split([' ', '\t', '\n', '/']).next().unwrap_or("");
        let (closes, opens) = (tag.starts_with('/') || tag.ends_with('/'), !tag.starts_with('/'));
        if opens {
            // The tags between the innermost file and this one.
            let inside = stack.iter().rposition(|t| *t == "file").map_or(&stack[..], |i| &stack[i + 1..]);
            match (name, inside, open.last().copied().flatten()) {
                ("file", ..) => {
                    let parent = open.last().copied().flatten();
                    open.push((nodes.len() < MEMBER_CAP).then(|| {
                        nodes.push(Node { parent, ..Node::default() });
                        nodes.len() - 1
                    }));
                }
                ("encoding", ["data"], Some(i)) => {
                    nodes[i].method = match attr(tag, "style") {
                        "application/octet-stream" => "stored".into(),
                        "application/x-gzip" | "application/zlib" => "zlib".into(),
                        "application/x-bzip2" => "bzip2".into(),
                        "application/x-lzma" => "lzma".into(),
                        "application/x-xz" => "xz".into(),
                        other => other.trim_start_matches("application/").to_string(),
                    }
                }
                ("signature" | "x-signature", ..) => signed = true,
                ("checksum", ["xar", "toc"], None) => {
                    found.kv_some("checksum", attr(tag, "style").to_ascii_uppercase())
                }
                _ => {}
            }
            stack.push(name);
        }
        if closes {
            let inside = stack.iter().rposition(|t| *t == "file").map_or(&stack[..], |i| &stack[i + 1..]);
            let value = unescape(text.trim());
            match (inside, open.last().copied()) {
                ([], Some(slot)) if name == "file" => {
                    // A file past the cap is counted, not kept.
                    if slot.is_none() {
                        over.0 += 1;
                    }
                    open.pop();
                }
                (["data", "size"], Some(None)) => over.1 += value.parse().unwrap_or(0),
                (["data", "length"], Some(None)) => over.2 += value.parse().unwrap_or(0),
                (path, Some(Some(i))) => {
                    let node = &mut nodes[i];
                    match path {
                        ["name"] => node.name = value,
                        ["type"] => node.kind = value,
                        ["mode"] => node.mode = value,
                        ["user"] => node.owner[0] = value,
                        ["group"] => node.owner[1] = value,
                        ["uid"] if node.owner[0].is_empty() => node.owner[0] = value,
                        ["gid"] if node.owner[1].is_empty() => node.owner[1] = value,
                        ["mtime"] => node.time = value.replace('T', " ").replace('Z', " UTC"),
                        ["link"] => node.link = value,
                        ["data", "size"] => node.size = value.parse().unwrap_or(0),
                        ["data", "length"] => node.packed = value.parse().unwrap_or(0),
                        ["data", "offset"] => node.offset = value.parse().unwrap_or(0),
                        _ => {}
                    }
                }
                (["xar", "toc", "creation-time"], None) => {
                    found.kv_some("created", value.replace('T', " ").replace('Z', " UTC"))
                }
                _ => {}
            }
            // Close the innermost tag of this name: a slip in the XML
            // does not unbalance the rest.
            if let Some(i) = stack.iter().rposition(|t| *t == name) {
                stack.truncate(i);
            }
        }
    }

    // Each file's path is its ancestors' names and its own.
    let path = |mut i: usize| {
        let mut parts = vec![nodes[i].name.as_str()];
        while let Some(p) = nodes[i].parent.filter(|_| parts.len() < 256) {
            parts.push(nodes[p].name.as_str());
            i = p;
        }
        parts.reverse();
        parts.join("/")
    };
    let mut listing = Listing::default();
    for (i, node) in nodes.iter().enumerate() {
        let owner = node.owner.iter().filter(|o| !o.is_empty()).cloned().collect::<Vec<_>>().join("/");
        let bits = u32::from_str_radix(&node.mode, 8).unwrap_or(0) & 0o7777;
        let type_bits = match node.kind.as_str() {
            "directory" => 0o040000,
            "symlink" => 0o120000,
            _ => 0o100000,
        };
        found::add(
            &mut listing,
            Item {
                name: path(i),
                size: node.size,
                packed: node.packed,
                method: if node.method.is_empty() { "stored".into() } else { node.method.clone() },
                dir: node.kind == "directory",
                link: if node.kind == "symlink" { node.link.clone() } else { String::new() },
                time: node.time.clone(),
                mode: if node.mode.is_empty() { String::new() } else { found::mode(bits | type_bits) },
                owner,
                ..Item::default()
            },
        );
    }
    for _ in 0..over.0 {
        found::tally(&mut listing, 0, 0);
    }
    (listing.size, listing.packed) = (listing.size.saturating_add(over.1), listing.packed.saturating_add(over.2));

    // An installer package says what it installs in a file of its own.
    let top = |name: &str| nodes.iter().find(|n| n.parent.is_none() && n.name == name);
    let said = [top("Distribution"), top("PackageInfo")].into_iter().flatten().next();
    let text = said.and_then(|node| xar_file(src, heap, node)).and_then(|b| found::text_of(&b, 256 << 10));
    found.label = match (said, src.ext().as_str()) {
        (Some(_), _) => "macOS installer package".into(),
        (None, "safariextz") => "Safari extension".into(),
        _ => "xar archive".into(),
    };
    if let (Some(node), Some(text)) = (said, &text) {
        let title = text.split("<title>").nth(1).and_then(|t| t.split('<').next()).unwrap_or("");
        found.kv_some("title", unescape(title.trim()));
        // The packages a distribution installs, or this one's identity.
        let refs: Vec<String> = text
            .split("<pkg-ref ")
            .chain(text.split("<pkg-info ").skip(1))
            .skip(1)
            .map(|t| t.split('>').next().unwrap_or(""))
            .filter(|t| !attr(t, "version").is_empty())
            .map(|t| format!("{} {}", [attr(t, "id"), attr(t, "identifier")].concat(), attr(t, "version")))
            .take(20)
            .collect();
        if let Some(first) = refs.first() {
            found.lead(first.clone());
        }
        found.kv_some("installs", refs.join(", "));
        let info = text.split("<pkg-info ").nth(1).and_then(|t| t.split('>').next()).unwrap_or("");
        found.kv_some("install location", attr(info, "install-location"));
        found.kv(
            "kind",
            if node.name == "Distribution" {
                "product archive (a distribution of packages)"
            } else {
                "component package"
            },
        );
    }
    found.kv("signed", if signed { "yes" } else { "no" });
    found.kv("xar version", n(6, 2).to_string());
    found.shape = Shape::List(listing, said.zip(text).map(|(node, text)| Peek { name: node.name.clone(), text }));
    Ok(found)
}

// ---- WIM ----

/// The text between `<TAG>` and `</TAG>`, the first in `xml`.
fn tag<'a>(xml: &'a str, name: &str) -> &'a str {
    let open = format!("<{name}>");
    xml.find(&open).map(|i| &xml[i + open.len()..]).and_then(|rest| rest.split("</").next()).unwrap_or("").trim()
}

fn wim(src: &Src) -> Result<Found, String> {
    let h = src.exact(0, 148).filter(|h| h.starts_with(b"MSWIM\0\0\0")).ok_or("no WIM header")?;
    let n = |at: usize, len: usize| le(&h, at, len).unwrap_or(0);
    let (version, flags, images) = (n(12, 4), n(16, 4), n(44, 4));
    let mut found = Found::default();
    found.lead(util::counted(images as usize, "image", "images"));
    found.kv("format version", format!("{}.{}", version >> 16, version >> 8 & 0xff));
    let method =
        match [(0x2_0000, "XPRESS"), (0x4_0000, "LZX"), (0x8_0000, "LZMS")].iter().find(|(bit, _)| flags & bit != 0) {
            Some((_, name)) => name,
            None if flags & 2 == 0 => "none",
            None => "unknown",
        };
    found.both("compression", method);
    if flags & 2 != 0 {
        found.kv("chunk size", util::size(n(20, 4)));
    }
    found.kv("id", found::guid(&h[24..40]));
    if n(42, 2) > 1 {
        found.both("part", format!("part {} of {}", n(40, 2), n(42, 2)));
    }
    if n(120, 4) != 0 {
        found.kv("boots", format!("image {}", n(120, 4)));
    }
    let said: Vec<&str> =
        [(0x4, "read-only"), (0x10, "resources only"), (0x20, "metadata only"), (0x40, "a write was in progress")]
            .iter()
            .filter(|(bit, _)| flags & bit != 0)
            .map(|(_, s)| *s)
            .collect();
    found.kv_some("flags", said.join(", "));
    found.kv("integrity table", if n(124, 7) != 0 { "yes" } else { "no" });

    // The XML that describes the images: UTF-16, by a size and an offset.
    let (xml_size, xml_flags, xml_at) = (n(72, 7), n(79, 1), n(80, 8));
    let xml = match src.exact(xml_at, xml_size as usize) {
        _ if xml_flags & 4 != 0 || xml_size > 16 << 20 => None,
        raw => raw.map(|raw| found::utf16le(raw.strip_prefix(&[0xff, 0xfe][..]).unwrap_or(&raw))),
    };
    let Some(xml) = xml else {
        found.note("its description of the images could not be read: the header's facts are shown");
        return Ok(found);
    };
    let before = xml.split("<IMAGE").next().unwrap_or("");
    if let Ok(total) = tag(before, "TOTALBYTES").parse::<u64>() {
        found.kv("file size when written", util::size(total));
    }
    let (mut rows, mut total) = (Vec::new(), 0usize);
    for image in xml.split("<IMAGE ").skip(1) {
        total += 1;
        let (head, body) = image.split_once('>').unwrap_or((image, ""));
        let body = body.split("</IMAGE>").next().unwrap_or("");
        // Windows' own facts, when the image is a Windows system.
        let windows = body.split("<WINDOWS>").nth(1).and_then(|w| w.split("</WINDOWS>").next()).unwrap_or("");
        let arch = match tag(windows, "ARCH") {
            "0" => "x86",
            "5" => "ARM",
            "6" => "IA-64",
            "9" => "x64",
            "12" => "ARM64",
            _ => "",
        };
        let build = [tag(windows, "MAJOR"), tag(windows, "MINOR"), tag(windows, "BUILD")]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>();
        let system =
            [tag(windows, "PRODUCTNAME"), tag(windows, "EDITIONID"), &build.join("."), arch, tag(windows, "DEFAULT")];
        let system = system.into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" · ");
        let stamp = body.split("<CREATIONTIME>").nth(1).unwrap_or("");
        let half = |name: &str| u64::from_str_radix(tag(stamp, name).trim_start_matches("0x"), 16).unwrap_or(0);
        let made = match half("HIGHPART") << 32 | half("LOWPART") {
            0 => String::new(),
            t => found::filetime(t),
        };
        let size = tag(body, "TOTALBYTES").parse::<u64>().map(util::size).unwrap_or_default();
        let name = [tag(body, "NAME"), tag(body, "DISPLAYNAME")].into_iter().find(|v| !v.is_empty()).unwrap_or("");
        if rows.len() < MEMBER_CAP {
            rows.push(vec![
                attr(head, "INDEX").to_string(),
                unescape(name),
                unescape(
                    [tag(body, "DESCRIPTION"), tag(body, "DISPLAYDESCRIPTION")]
                        .into_iter()
                        .find(|v| !v.is_empty())
                        .unwrap_or(""),
                ),
                unescape(&system),
                tag(body, "FILECOUNT").to_string(),
                tag(body, "DIRCOUNT").to_string(),
                size,
                made,
            ]);
        }
    }
    if let Some(first) = rows.first().filter(|r| !r[1].is_empty()) {
        found.lead(first[1].clone());
    }
    found.note("the images are named with their counts and sizes; the files in them are not listed here");
    let columns =
        ["image", "name", "description", "system", "files", "folders", "size", "made"].map(String::from).to_vec();
    found.shape = Shape::Table { columns, rows, total };
    Ok(found)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::found::Back;
    use std::io::Write;

    fn zlib(b: &[u8]) -> Vec<u8> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(b).unwrap();
        z.finish().unwrap()
    }

    /// A flat package: a Distribution (packed), a folder with a payload
    /// and a link, and a signature.
    pub(crate) fn xar_sample() -> Vec<u8> {
        let dist = br#"<installer-gui-script><title>My &amp; App</title><pkg-ref id="org.example.app" spec-version="9" version="1.2.3"/></installer-gui-script>"#;
        let packed = zlib(dist);
        let toc = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><xar><toc><creation-time>2024-01-02T03:04:05Z</creation-time>
<checksum style="sha1"><offset>0</offset><size>20</size></checksum><signature style="RSA"><offset>20</offset></signature>
<file id="1"><data><length>{}</length><offset>0</offset><size>{}</size><encoding style="application/x-gzip"/></data>
<mode>0644</mode><uid>0</uid><gid>80</gid><user>root</user><group>admin</group><mtime>2024-01-02T03:04:05Z</mtime><type>file</type><name>Distribution</name></file>
<file id="2"><type>directory</type><name>app.pkg</name><mode>0755</mode>
<file id="3"><name>Payload</name><type>file</type><data><length>7</length><offset>{}</offset><size>7</size><encoding style="application/octet-stream"/></data></file>
<file id="4"><name>a &lt;link&gt;</name><type>symlink</type><link type="symbolic">Payload</link></file></file></toc></xar>"#,
            packed.len(),
            dist.len(),
            packed.len()
        );
        let toc_packed = zlib(toc.as_bytes());
        let mut x = b"xar!".to_vec();
        x.extend_from_slice(&28u16.to_be_bytes());
        x.extend_from_slice(&1u16.to_be_bytes());
        x.extend_from_slice(&(toc_packed.len() as u64).to_be_bytes());
        x.extend_from_slice(&(toc.len() as u64).to_be_bytes());
        x.extend_from_slice(&1u32.to_be_bytes());
        [x, toc_packed, packed, b"payload".to_vec()].concat()
    }

    fn meta<'a>(f: &'a Found, k: &str) -> &'a str {
        f.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    #[test]
    fn a_package_lists_its_members_and_says_what_it_installs() {
        let back = Back::Mem(xar_sample());
        let f = read("pkg", &Src::of(&back, "app.pkg")).unwrap().unwrap();
        let Shape::List(l, peek) = &f.shape else { panic!("not a listing") };
        let e = &l.entries;
        assert_eq!((e[0].name.as_str(), e[0].size, e[0].method.as_str()), ("Distribution", 136, "zlib"));
        assert_eq!(e[0].note, "2024-01-02 03:04:05 UTC · -rw-r--r-- · root/admin");
        assert_eq!((e[1].name.as_str(), e[1].method.as_str(), e[1].note.as_str()), ("app.pkg", "folder", "drwxr-xr-x"));
        assert_eq!((e[2].name.as_str(), e[2].size, e[2].method.as_str()), ("app.pkg/Payload", 7, "stored"));
        assert_eq!((e[3].name.as_str(), e[3].method.as_str(), l.members), ("app.pkg/a <link>", "link → Payload", 4));
        assert_eq!(
            (f.label.as_str(), meta(&f, "title"), meta(&f, "installs")),
            ("macOS installer package", "My & App", "org.example.app 1.2.3")
        );
        assert_eq!(
            (meta(&f, "signed"), meta(&f, "checksum"), meta(&f, "created")),
            ("yes", "SHA1", "2024-01-02 03:04:05 UTC")
        );
        assert!(peek.as_ref().unwrap().text.contains("installer-gui-script"));
    }

    /// A WIM header and the XML that names its two images.
    pub(crate) fn wim_sample() -> Vec<u8> {
        let xml = "<WIM><TOTALBYTES>4096</TOTALBYTES><IMAGE INDEX=\"1\"><DIRCOUNT>12</DIRCOUNT><FILECOUNT>345</FILECOUNT>\
<TOTALBYTES>1048576</TOTALBYTES><CREATIONTIME><HIGHPART>0x01DA3D1F</HIGHPART><LOWPART>0x00000000</LOWPART></CREATIONTIME>\
<WINDOWS><ARCH>9</ARCH><PRODUCTNAME>Microsoft Windows</PRODUCTNAME><EDITIONID>Professional</EDITIONID>\
<LANGUAGES><DEFAULT>en-US</DEFAULT></LANGUAGES><VERSION><MAJOR>10</MAJOR><MINOR>0</MINOR><BUILD>19041</BUILD></VERSION></WINDOWS>\
<NAME>Windows 10 Pro</NAME><DESCRIPTION>The &amp; edition</DESCRIPTION></IMAGE>\
<IMAGE INDEX=\"2\"><DIRCOUNT>1</DIRCOUNT><FILECOUNT>2</FILECOUNT><TOTALBYTES>10</TOTALBYTES><NAME>data</NAME></IMAGE></WIM>";
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(xml.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let mut h = vec![0u8; 208];
        h[..8].copy_from_slice(b"MSWIM\0\0\0");
        h[8..12].copy_from_slice(&208u32.to_le_bytes());
        h[12..16].copy_from_slice(&0x10d00u32.to_le_bytes());
        h[16..20].copy_from_slice(&0x4_0002u32.to_le_bytes());
        h[20..24].copy_from_slice(&32768u32.to_le_bytes());
        h[40..44].copy_from_slice(&[1, 0, 1, 0]);
        h[44..48].copy_from_slice(&2u32.to_le_bytes());
        h[72..80].copy_from_slice(&(wide.len() as u64 | 2 << 56).to_le_bytes());
        h[80..88].copy_from_slice(&208u64.to_le_bytes());
        h[120..124].copy_from_slice(&1u32.to_le_bytes());
        [h, wide].concat()
    }

    #[test]
    fn a_wim_names_its_images() {
        let back = Back::Mem(wim_sample());
        let f = read("wim", &Src::of(&back, "install.wim")).unwrap().unwrap();
        let Shape::Table { rows, total, .. } = &f.shape else { panic!("not a table") };
        assert_eq!(*total, 2);
        assert_eq!(
            rows[0][..6].join("|"),
            "1|Windows 10 Pro|The & edition|Microsoft Windows · Professional · 10.0.19041 · x64 · en-US|345|12"
        );
        assert_eq!((rows[0][6].as_str(), &rows[0][7][..10]), ("1.0 MB", "2024-01-02"));
        assert_eq!(rows[1][..7].join("|"), "2|data|||2|1|10 B");
        assert_eq!(
            (meta(&f, "compression"), meta(&f, "format version"), meta(&f, "boots")),
            ("LZX", "1.13", "image 1")
        );
        assert_eq!(f.lead, ["2 images", "LZX", "Windows 10 Pro"]);
    }

    #[test]
    fn a_hostile_container_is_never_a_panic() {
        for (id, sample) in [("pkg", xar_sample()), ("wim", wim_sample())] {
            for cut in (0..sample.len()).step_by(3) {
                let back = Back::Mem(sample[..cut].to_vec());
                _ = read(id, &Src::of(&back, "a")).unwrap();
            }
            for i in 0..sample.len().min(200) {
                for x in [0u8, 0x7f, 0xff] {
                    let mut lying = sample.clone();
                    lying[i] = x;
                    let back = Back::Mem(lying);
                    _ = read(id, &Src::of(&back, "a")).unwrap();
                }
            }
        }
        // XML that closes what it never opened, and never closes what it did.
        let toc = zlib(b"</file></data><file><file><name>a</name><data><size>1</size></toc><file><name>b");
        let mut x = b"xar!\x00\x1c\x00\x01".to_vec();
        x.extend_from_slice(&(toc.len() as u64).to_be_bytes());
        x.extend_from_slice(&[0; 12]);
        let back = Back::Mem([x, toc].concat());
        assert!(read("pkg", &Src::of(&back, "a.xar")).unwrap().is_ok());
    }
}
