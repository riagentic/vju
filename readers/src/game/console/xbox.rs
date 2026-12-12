//! Xbox: an executable's certificate and sections, and an Xbox 360
//! content package's names and thumbnail.

use super::{b32, kv, l32, lead};
use crate::game::{Src, ascii, embedded, get, utf16};
use crate::schema::{Body, Doc, Section, utc};
use crate::sig::Hit;
use crate::util;

pub(super) fn magic(h: &[u8]) -> Option<Hit> {
    if h.starts_with(b"XBEH") && l32(h, 0x104).is_some() {
        Some(("xbe", "Xbox executable header"))
    } else if matches!(get(h, 0, 4), Some(b"CON " | b"LIVE" | b"PIRS"))
        && h.len() >= 0x971a
        && content_kind(b32(h, 0x344).unwrap_or(0)).is_some()
    {
        Some(("stfs", "Xbox 360 package header and content type"))
    } else {
        None
    }
}

pub(super) fn read(id: &str, src: &Src) -> Option<Doc> {
    let view = match id {
        "xbe" => xbe(src),
        "stfs" => stfs(src),
        _ => return None,
    };
    Some(view.unwrap_or_else(|| src.bytes_view(src.doc(id).note("its header is cut or does not read as this format"))))
}

/// A title id as the console shows it: two letters of the publisher
/// and a number (`MS-004`), beside its hex.
fn title_id(id: u32) -> String {
    let b = id.to_be_bytes();
    if b[0].is_ascii_alphanumeric() && b[1].is_ascii_alphanumeric() {
        format!("{}{}-{:03} ({id:08X})", char::from(b[0]), char::from(b[1]), id & 0xffff)
    } else {
        format!("{id:08X}")
    }
}

fn xbe(src: &Src) -> Option<Doc> {
    let b = &src.head[..];
    if !b.starts_with(b"XBEH") {
        return None;
    }
    let base = l32(b, 0x104)?;
    // Every address in the header counts from where the image loads.
    let at = |addr: u32| addr.checked_sub(base).map(|a| a as usize);
    let cert = at(l32(b, 0x118)?)?;
    let c = get(b, cert, 0xb0)?;
    let title = utf16(&c[0xc..0x5c], true);
    let mut doc = src.doc("xbe");
    doc = kv(doc, "title", &title);
    doc = doc.meta("title id", title_id(l32(c, 8)?));
    doc = doc.meta("built", utc(i64::from(l32(b, 0x114)?)));
    let region = l32(c, 0xa0)?;
    let regions: Vec<&str> =
        [(1, "North America"), (2, "Japan"), (4, "rest of the world"), (0x8000_0000, "manufacturing")]
            .iter()
            .filter(|(bit, _)| region & bit != 0)
            .map(|(_, n)| *n)
            .collect();
    doc = kv(doc, "regions", regions.join(", "));
    doc = doc.meta("disc number", l32(c, 0xa8)?.to_string()).meta("version", l32(c, 0xac)?.to_string());
    let media = l32(c, 0x9c)?;
    let kinds: Vec<&str> = [
        (1, "hard disk"),
        (2, "DVD X2"),
        (4, "DVD / CD"),
        (8, "CD"),
        (0x10, "DVD-5 RO"),
        (0x20, "DVD-9 RO"),
        (0x40, "DVD-5 RW"),
        (0x80, "DVD-9 RW"),
    ]
    .iter()
    .filter(|(bit, _)| media & bit != 0)
    .map(|(_, n)| *n)
    .collect();
    doc = kv(doc, "allowed media", kinds.join(", "));
    doc = doc.meta("image size", util::size(l32(b, 0x10c)?.into()));
    let (n, table) = (l32(b, 0x11c)?.min(256) as usize, at(l32(b, 0x120)?)?);
    let mut sections = Vec::new();
    for i in 0..n {
        let Some(s) = get(b, table + i * 56, 56) else { break };
        let name =
            at(l32(s, 20)?).and_then(|a| get(b, a, 16.min(b.len().saturating_sub(a)))).map(ascii).unwrap_or_default();
        let flags = l32(s, 0)?;
        let said: Vec<&str> = [(1, "writable"), (2, "preload"), (4, "executable")]
            .iter()
            .filter(|(bit, _)| flags & bit != 0)
            .map(|(_, n)| *n)
            .collect();
        sections.push(Section { name, offset: l32(s, 12)?.into(), size: l32(s, 16)?.into(), note: said.join(", ") });
    }
    let doc = lead(doc.meta("sections", sections.len().to_string()), &[&title, &regions.join(", ")]);
    Some(doc.body(Body::Sections { sections }))
}

/// What an Xbox 360 package holds, by its content type.
fn content_kind(kind: u32) -> Option<&'static str> {
    Some(match kind {
        0x1 => "saved game",
        0x2 => "marketplace content",
        0x3 => "publisher content",
        0x1000 => "Xbox 360 title",
        0x2000 => "IPTV pause buffer",
        0x4000 => "installed game",
        0x5000 => "original Xbox game",
        0x7000 => "game on demand",
        0x9000 => "avatar item",
        0x1_0000 => "profile",
        0x2_0000 => "gamer picture",
        0x3_0000 => "theme",
        0x4_0000 => "cache file",
        0x5_0000 => "storage download",
        0x6_0000 => "original Xbox saved game",
        0x7_0000 => "original Xbox download",
        0x8_0000 => "game demo",
        0x9_0000 => "video",
        0xa_0000 => "game title",
        0xb_0000 => "installer",
        0xc_0000 => "game trailer",
        0xd_0000 => "arcade title",
        0xe_0000 => "XNA game",
        0xf_0000 => "license store",
        0x10_0000 => "movie",
        0x20_0000 => "TV episode",
        0x30_0000 => "music video",
        0x40_0000 => "game video",
        0x50_0000 => "podcast video",
        0x60_0000 => "viral video",
        0x200_0000 => "community game",
        _ => return None,
    })
}

fn stfs(src: &Src) -> Option<Doc> {
    let b = &src.head[..];
    let signed = match get(b, 0, 4)? {
        b"CON " => "CON (signed by a console)",
        b"LIVE" => "LIVE (signed by Xbox Live)",
        b"PIRS" => "PIRS (signed by Microsoft)",
        _ => return None,
    };
    let h = get(b, 0, 0x971a)?;
    let kind = b32(h, 0x344)?;
    let what = content_kind(kind).map_or(format!("unknown ({kind:#x})"), str::to_string);
    let name = utf16(&h[0x411..0x491], false);
    let game = utf16(&h[0x1691..0x1711], false);
    let mut doc = src.doc("stfs").meta("package", signed).meta("content", &what);
    doc = kv(doc, "name", &name);
    doc = kv(doc, "description", utf16(&h[0xd11..0xd91], false));
    doc = kv(doc, "game", &game);
    doc = kv(doc, "publisher", utf16(&h[0x1611..0x1691], false));
    doc = doc
        .meta("title id", title_id(b32(h, 0x360)?))
        .meta("content size", util::size(crate::game::be(h, 0x34c, 8)?))
        .meta("disc", format!("{} of {}", h[0x366], h[0x367]));
    let doc = lead(doc, &[&name, &game, &what]);
    // Two PNGs ride in the header: the content's own, then its game's.
    let picture = [(0x1712, 0x171a), (0x1716, 0x571a)].iter().find_map(|(len, at)| {
        let n = usize::try_from(b32(h, *len)?).ok().filter(|n| (8..=0x4000).contains(n))?;
        embedded(&h[*at..*at + n])
    });
    let doc = doc.note("the package's own files lie behind hash tables: they are not listed");
    Some(match picture {
        Some(body) => doc.body(body),
        None => doc.body(Body::None),
    })
}

#[cfg(test)]
mod tests {
    use crate::game::probe::{cuts, keep_png, said, view};

    fn says(name: &str, bytes: &[u8], lines: &[&str]) {
        let out = said(name, bytes);
        for l in lines {
            assert!(out.contains(l), "{name}: no {l:?} in\n{out}");
        }
        cuts(name, bytes);
    }

    fn put(b: &mut [u8], at: usize, v: &[u8]) {
        b[at..at + v.len()].copy_from_slice(v);
    }

    fn wide(s: &str, big: bool) -> Vec<u8> {
        s.encode_utf16().flat_map(|u| if big { u.to_be_bytes() } else { u.to_le_bytes() }).collect()
    }

    #[test]
    fn an_xbox_executable_says_its_title_and_regions() {
        let base = 0x1_0000u32;
        let mut b = vec![0u8; 0x400];
        put(&mut b, 0, b"XBEH");
        for (at, v) in [
            (0x104, base),
            (0x10c, 0x8000),
            (0x114, 1_000_000_000),
            (0x118, base + 0x180),
            (0x11c, 1),
            (0x120, base + 0x300),
        ] {
            put(&mut b, at, &v.to_le_bytes());
        }
        let c = 0x180;
        put(&mut b, c + 8, &0x4d53_0004u32.to_le_bytes());
        put(&mut b, c + 0xc, &wide("Test Racer", false));
        put(&mut b, c + 0x9c, &4u32.to_le_bytes());
        put(&mut b, c + 0xa0, &5u32.to_le_bytes());
        put(&mut b, c + 0xac, &3u32.to_le_bytes());
        for (at, v) in [(0u32, 4u32), (12, 0x1000), (16, 0x2000), (20, base + 0x3f0)] {
            put(&mut b, 0x300 + at as usize, &v.to_le_bytes());
        }
        put(&mut b, 0x3f0, b".text\0");
        says(
            "default.xbe",
            &b,
            &[
                "[xbe -> xbe] Xbox executable · Test Racer · North America, rest of the world",
                "title id: MS-004 (4D530004)",
                "built: 2001-09-09 01:46:40 UTC",
                "allowed media: DVD / CD",
                "version: 3",
                "    .text @4096 +8192 executable",
            ],
        );
        assert_eq!(view("x.bin", &b).0, "xbe");
    }

    #[test]
    fn an_xbox_360_package_shows_its_thumbnail() {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([20, 160, 60, 255]));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut b = vec![0u8; 0xa000];
        put(&mut b, 0, b"CON ");
        put(&mut b, 0x344, &1u32.to_be_bytes());
        put(&mut b, 0x34c, &0x4000u64.to_be_bytes());
        put(&mut b, 0x360, &0x4d53_07d1u32.to_be_bytes());
        (b[0x366], b[0x367]) = (1, 1);
        put(&mut b, 0x411, &wide("Slot 3 – Level 9", true));
        put(&mut b, 0x1691, &wide("Test Racer 2", true));
        put(&mut b, 0x1712, &(png.len() as u32).to_be_bytes());
        put(&mut b, 0x171a, &png);
        says(
            "save.bin",
            &b,
            &[
                "[stfs -> stfs] Xbox 360 package · Slot 3 – Level 9 · Test Racer 2 · saved game",
                "package: CON (signed by a console)",
                "title id: MS-2001 (4D5307D1)",
                "content size: 16.0 KB",
                "image 8x8",
            ],
        );
        keep_png(&view("save.bin", &b).1, "stfs-thumb");
        // No picture: the facts stand alone.
        put(&mut b, 0x1712, &[0; 4]);
        assert!(said("save.bin", &b).contains("  none"));
    }
}
