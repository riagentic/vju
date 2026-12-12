//! Interactive fiction: Z-machine and Glulx story files with their
//! checksums verified, Blorb packages with their cover and metadata,
//! TADS games by their headers.

use crate::game::{Src, ascii, be, embedded, get, le, valid};
use crate::schema::{Body, Doc, Section};
use crate::sig::Hit;
use crate::util;

/// A Z-machine header's story length in bytes: the field counts words
/// of 2, 4 or 8 bytes by version.
fn z_length(b: &[u8]) -> Option<usize> {
    let scale = match b.first()? {
        1..=3 => 2,
        4 | 5 => 4,
        6..=8 => 8,
        _ => return None,
    };
    Some(be(b, 0x1a, 2)? as usize * scale)
}

/// The sum of a story's bytes from 0x40 to its said length, mod 65536.
fn z_sum(b: &[u8], len: usize) -> Option<u16> {
    Some(b.get(0x40..len)?.iter().fold(0u16, |s, c| s.wrapping_add(u16::from(*c))))
}

fn glulx_sum(b: &[u8]) -> u32 {
    let words = b.as_chunks::<4>().0.iter().enumerate().filter(|(i, _)| *i != 8);
    words.fold(0u32, |s, (_, w)| s.wrapping_add(u32::from_be_bytes(*w)))
}

/// A story file has no signature: only one whose header checksum holds
/// over the length it says is named by its content.
pub(super) fn magic(head: &[u8]) -> Option<Hit> {
    if head.starts_with(b"Glul") && head.len() >= 36 {
        return Some(("glulx", "Glulx header"));
    }
    if head.starts_with(b"TADS2 bin\n\r\x1a") || head.starts_with(b"T3-image\r\n\x1a") {
        return Some(("tads", "TADS game header"));
    }
    let len = z_length(head).filter(|n| *n >= 0x40 && *n <= head.len() && head.len() - n < 512)?;
    let serial = get(head, 0x12, 6)?;
    (serial.iter().all(u8::is_ascii_alphanumeric)
        && be(head, 0x1c, 2)? != 0
        && u64::from(z_sum(head, len)?) == be(head, 0x1c, 2)?)
    .then_some(("zcode", "a Z-machine header whose checksum holds"))
}

/// A Blorb among IFF forms.
pub(super) fn refine(head: &[u8]) -> Option<Hit> {
    (get(head, 8, 4) == Some(b"IFRS")).then_some(("blorb", "IFF form IFRS"))
}

pub(super) fn read(id: &str, src: &Src) -> Result<Doc, String> {
    let doc = src.doc(id);
    let view = match id {
        "zcode" => zcode(src, doc),
        "glulx" => glulx(src, doc),
        "tads" => tads(src, doc),
        _ => blorb(src, doc),
    };
    Ok(view.unwrap_or_else(|| src.bytes_view(src.doc(id).note("its header does not read as this format"))))
}

fn zcode(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    let h = get(b, 0, 0x40)?;
    let version = h[0];
    if !(1..=8).contains(&version) {
        return None;
    }
    let (release, serial) = (be(h, 2, 2)?, ascii(&h[0x12..0x18]));
    let mut doc = doc.meta(
        "version",
        format!(
            "{version} ({})",
            match version {
                1..=3 => "up to 128 KB",
                4 | 5 => "up to 256 KB",
                6 | 7 => "up to 576 KB",
                _ => "up to 512 KB",
            }
        ),
    );
    doc = doc.meta("release", release.to_string()).meta("serial", &serial);
    // Inform leaves its own version in the header's last four bytes.
    let inform = &h[0x3c..0x40];
    if inform.iter().all(|c| c.is_ascii_digit() || *c == b'.') && inform[0].is_ascii_digit() {
        doc = doc.meta("compiler", format!("Inform {}", ascii(inform)));
    }
    let len = z_length(h)?;
    let stored = be(h, 0x1c, 2)?;
    if len == 0 {
        // The earliest story files left both fields empty.
        doc = doc.meta("story length", "not said in the header");
    } else {
        doc = doc.meta("story length", util::size(len as u64));
        doc = match z_sum(b, len) {
            Some(sum) => doc.meta("checksum", format!("{stored:04x} ({})", valid(sum as u64 == stored))),
            None => doc
                .meta("checksum", format!("{stored:04x}"))
                .note("the header says a story longer than the file: it is cut"),
        };
    }
    for (k, at) in [
        ("high memory", 4),
        ("first instruction", 6),
        ("dictionary", 8),
        ("objects", 0xa),
        ("globals", 0xc),
        ("static memory", 0xe),
    ] {
        doc = doc.meta(k, format!("at {:#06x}", be(h, at, 2)?));
    }
    let lead = format!("{} · version {version} · release {release} · serial {serial}", doc.summary);
    Some(doc.summary(lead).body(Body::None))
}

fn glulx(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    let h = get(b, 0, 36).filter(|h| h.starts_with(b"Glul"))?;
    let v = be(h, 4, 4)?;
    let version = format!("{}.{}.{}", v >> 16, v >> 8 & 0xff, v & 0xff);
    let (ram, ext, end, stack) = (be(h, 8, 4)?, be(h, 12, 4)?, be(h, 16, 4)?, be(h, 20, 4)?);
    let mut doc = doc
        .meta("version", &version)
        .meta("rom", util::size(ram))
        .meta("file image", util::size(ext))
        .meta("memory", util::size(end))
        .meta("stack", util::size(stack))
        .meta("start function", format!("at {:#x}", be(h, 24, 4)?));
    let stored = be(h, 32, 4)?;
    doc = if src.whole() && ext == src.size {
        doc.meta("checksum", format!("{stored:08x} ({})", valid(u64::from(glulx_sum(b)) == stored)))
    } else {
        doc.meta("checksum", format!("{stored:08x}"))
            .note("the file is not the size its header says: the checksum is not verified")
    };
    // Inform 7 and 6 sign the image right after the header.
    if get(b, 36, 4) == Some(b"Info") {
        let (inform, library) = (ascii(get(b, 44, 4)?), ascii(get(b, 48, 4)?));
        doc = doc.meta("compiler", format!("Inform {inform}, library {library}")).meta("serial", ascii(get(b, 54, 6)?));
    }
    let lead = format!("{} · version {version} · {}", doc.summary, util::size(ext));
    Some(doc.summary(lead).body(Body::None))
}

fn tads(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    if b.starts_with(b"T3-image\r\n\x1a") {
        let version = le(b, 11, 2)?;
        let built = ascii(get(b, 41, 24)?);
        let doc = doc.meta("kind", "TADS 3 image").meta("image format", version.to_string()).meta("built", &built);
        return Some(doc.summary(format!("TADS 3 game · image format {version} · built {built}")).body(Body::None));
    }
    // TADS 2: the signature, then the compiler's version and the build
    // time as text.
    let rest = get(b, 13, 35)?;
    let version = ascii(&rest[..7]);
    let built = ascii(&rest[9..]);
    let mut doc = doc.meta("kind", "TADS 2 game");
    let mut lead = vec!["TADS 2 game".to_string()];
    if version.starts_with('v') {
        doc = doc.meta("compiler version", &version);
        lead.push(format!("compiler {version}"));
    }
    if built.len() >= 20 {
        doc = doc.meta("built", &built);
    }
    Some(doc.summary(lead.join(" · ")).body(Body::None))
}

/// The text between `<tag>` and `</tag>`, entities decoded.
fn element(xml: &str, tag: &str) -> Option<String> {
    let open = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    let close = xml[open..].find(&format!("</{tag}>"))?;
    let v = xml[open..open + close].trim();
    let v = v
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    (!v.is_empty()).then_some(v)
}

fn blorb(src: &Src, doc: Doc) -> Option<Doc> {
    let b = &src.head[..];
    if get(b, 0, 4)? != b"FORM" || get(b, 8, 4)? != b"IFRS" {
        return None;
    }
    let said = be(b, 4, 4)? + 8;
    let mut doc = doc;
    if said > src.size {
        doc = doc.note("the form says more bytes than the file holds: it is cut");
    }
    let (mut sections, mut at, mut total) = (Vec::new(), 12u64, 0usize);
    let (mut story, mut cover, mut index, mut ifmd) = (None, None, Vec::new(), None);
    let (mut pictures, mut sounds) = (0usize, 0usize);
    // Chunks are read where they lie: a long package is not loaded whole.
    while let Some(h) = src.at(at, 8) {
        let (id, len) = (ascii(&h[..4]), be(&h, 4, 4)?);
        let data = at + 8;
        total += 1;
        let small = |cap: u64| src.at(data, len.min(cap) as usize).filter(|_| len <= cap);
        let note = match &h[..4] {
            b"RIdx" => {
                let ix = small(1 << 20)?;
                index = ix
                    .get(4..)?
                    .as_chunks::<12>()
                    .0
                    .iter()
                    .map(|e| (e[..4].to_vec(), be(e, 4, 4).unwrap_or(0), be(e, 8, 4).unwrap_or(0)))
                    .collect();
                format!("resource index, {} resources", index.len())
            }
            b"Fspc" => {
                cover = small(4).and_then(|v| be(&v, 0, 4));
                "which picture is the cover".to_string()
            }
            b"IFmd" => {
                ifmd = small(1 << 20).map(|x| util::decode(&x).0);
                "bibliographic metadata".to_string()
            }
            b"ZCOD" | b"GLUL" | b"TAD2" | b"TAD3" | b"HUGO" | b"ALAN" | b"ADRI" | b"LEVE" | b"AGT " | b"MAGS"
            | b"ADVS" | b"EXEC" => {
                let kind = match &h[..4] {
                    b"ZCOD" => "Z-machine story",
                    b"GLUL" => "Glulx story",
                    b"TAD2" => "TADS 2 game",
                    b"TAD3" => "TADS 3 game",
                    b"HUGO" => "Hugo game",
                    b"ALAN" => "Alan game",
                    b"ADRI" => "Adrift game",
                    b"LEVE" => "Level 9 game",
                    b"AGT " => "AGT game",
                    b"MAGS" => "Magnetic Scrolls game",
                    b"ADVS" => "AdvSys game",
                    _ => "native executable",
                };
                story = Some((kind, len));
                kind.to_string()
            }
            b"PNG " | b"JPEG" | b"Rect" => {
                pictures += 1;
                "picture".to_string()
            }
            b"OGGV" | b"MOD " | b"SONG" => {
                sounds += 1;
                "sound".to_string()
            }
            b"FORM" => {
                sounds += 1;
                "sound (AIFF)".to_string()
            }
            b"AUTH" | b"(c) " | b"ANNO" | b"SNam" => {
                small(4096).map(|t| util::decode(&t).0.trim().to_string()).unwrap_or_default()
            }
            b"RelN" => small(2).and_then(|v| be(&v, 0, 2)).map(|n| format!("release {n}")).unwrap_or_default(),
            b"IFhd" => "which story this belongs to".to_string(),
            b"Reso" | b"APal" | b"Plte" | b"Loop" => "how resources are shown or played".to_string(),
            _ => String::new(),
        };
        if sections.len() < 2000 {
            sections.push(Section { name: id, offset: at, size: len, note });
        }
        match data.checked_add(len + (len & 1)) {
            Some(next) if next <= src.size => at = next,
            _ => break,
        }
    }
    let mut lead = vec![doc.summary.clone()];
    if let Some(xml) = &ifmd {
        for (k, tag) in [
            ("title", "title"),
            ("author", "author"),
            ("headline", "headline"),
            ("first published", "firstpublished"),
            ("genre", "genre"),
            ("language", "language"),
            ("ifid", "ifid"),
        ] {
            if let Some(v) = element(xml, tag) {
                if tag == "title" || tag == "author" {
                    lead.push(v.clone());
                }
                doc = doc.meta(k, v);
            }
        }
    }
    if let Some((kind, len)) = story {
        doc = doc.meta("story", format!("{kind}, {}", util::size(len)));
        lead.push(kind.to_string());
    }
    doc = doc.meta("chunks", total.to_string());
    if pictures > 0 {
        doc = doc.meta("pictures", pictures.to_string());
    }
    if sounds > 0 {
        doc = doc.meta("sounds", sounds.to_string());
    }
    // The cover: the picture resource the frontispiece chunk names.
    let shown = cover.and_then(|n| {
        let (_, _, start) = index.iter().find(|(usage, num, _)| usage == b"Pict" && *num == n)?;
        let h = src.at(*start, 8)?;
        embedded(&src.at(start + 8, usize::try_from(be(&h, 4, 4)?).ok()?)?)
    });
    let doc = doc.summary(lead.join(" · "));
    Some(match shown {
        Some(body) => doc.body(body).note("the picture is the package's cover"),
        None => doc.body(Body::Sections { sections }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::probe::{cuts, keep_png, said, view};

    fn says(name: &str, bytes: &[u8], lines: &[&str]) {
        let out = said(name, bytes);
        for l in lines {
            assert!(out.contains(l), "{name}: no {l:?} in\n{out}");
        }
        cuts(name, bytes);
    }

    fn story() -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        b[0] = 5;
        b[2..4].copy_from_slice(&12u16.to_be_bytes());
        b[0x12..0x18].copy_from_slice(b"240309");
        b[0x1a..0x1c].copy_from_slice(&0x100u16.to_be_bytes());
        b[0x3c..0x40].copy_from_slice(b"6.33");
        (0x40..0x400).for_each(|i| b[i] = (i * 7) as u8);
        let sum = b[0x40..].iter().fold(0u16, |s, c| s.wrapping_add(u16::from(*c)));
        b[0x1c..0x1e].copy_from_slice(&sum.to_be_bytes());
        b
    }

    fn glulx_story() -> Vec<u8> {
        let mut b = vec![0u8; 256];
        b[..4].copy_from_slice(b"Glul");
        b[4..8].copy_from_slice(&0x0003_0102u32.to_be_bytes());
        b[8..12].copy_from_slice(&128u32.to_be_bytes());
        b[12..16].copy_from_slice(&256u32.to_be_bytes());
        b[16..20].copy_from_slice(&512u32.to_be_bytes());
        b[20..24].copy_from_slice(&1024u32.to_be_bytes());
        b[24..28].copy_from_slice(&0x40u32.to_be_bytes());
        (60..256).for_each(|i| b[i] = i as u8);
        let sum = glulx_sum(&b);
        b[32..36].copy_from_slice(&sum.to_be_bytes());
        b
    }

    fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut c = [&id[..], &(data.len() as u32).to_be_bytes(), data].concat();
        c.extend(vec![0; data.len() & 1]);
        c
    }

    fn png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(4, 6, image::Rgba([200, 30, 30, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    fn blorb_of(cover: bool) -> Vec<u8> {
        let story = chunk(b"ZCOD", &story());
        let pict = chunk(b"PNG ", &png());
        let meta = chunk(b"IFmd", b"<ifindex><story><bibliographic><title>The Cellar &amp; Beyond</title><author>A. Writer</author></bibliographic></story></ifindex>");
        let fspc = chunk(b"Fspc", &1u32.to_be_bytes());
        // The index comes first: its own size places what follows.
        let first = 12 + 8 + 4 + 24;
        let mut ridx = 2u32.to_be_bytes().to_vec();
        ridx.extend([&b"Exec"[..], &0u32.to_be_bytes(), &(first as u32).to_be_bytes()].concat());
        ridx.extend([&b"Pict"[..], &1u32.to_be_bytes(), &((first + story.len()) as u32).to_be_bytes()].concat());
        let mut body = [&b"IFRS"[..], &chunk(b"RIdx", &ridx), &story, &pict, &meta].concat();
        if cover {
            body.extend(fspc);
        }
        [&b"FORM"[..], &(body.len() as u32).to_be_bytes(), &body].concat()
    }

    #[test]
    fn a_story_file_verifies_its_checksum() {
        let b = story();
        says(
            "cellar.z5",
            &b,
            &[
                "[zcode -> zcode] Z-machine story · version 5 · release 12 · serial 240309",
                "compiler: Inform 6.33",
                "story length: 1.0 KB",
                "(valid)",
            ],
        );
        // The checksum names it under any name; a wrong one leaves the name to say so.
        assert_eq!(view("cellar.dat", &b).0, "zcode");
        let mut bad = b.clone();
        bad[0x200] ^= 1;
        assert_ne!(view("cellar.dat", &bad).0, "zcode");
        assert!(said("cellar.z5", &bad).contains("(invalid)"));
        says(
            "cellar.ulx",
            &glulx_story(),
            &[
                "[glulx -> glulx] Glulx story · version 3.1.2 · 256 B",
                "memory: 512 B",
                "start function: at 0x40",
                "(valid)",
            ],
        );
        let mut bad = glulx_story();
        bad[100] ^= 1;
        assert!(said("cellar.ulx", &bad).contains("(invalid)"));
    }

    #[test]
    fn a_blorb_shows_its_cover_and_says_its_title() {
        let b = blorb_of(true);
        says(
            "cellar.zblorb",
            &b,
            &[
                "[blorb -> blorb] Blorb package · The Cellar & Beyond · A. Writer · Z-machine story",
                "story: Z-machine story, 1.0 KB",
                "chunks: 5",
                "pictures: 1",
                "image 4x6",
            ],
        );
        keep_png(&view("cellar.zblorb", &b).1, "blorb-cover");
        // Without a cover the chunks are the view.
        says(
            "cellar.blb",
            &blorb_of(false),
            &[
                "    RIdx @12 +28 resource index, 2 resources",
                "    ZCOD @48 +1024 Z-machine story",
                "bibliographic metadata",
            ],
        );
    }

    #[test]
    fn a_tads_game_says_when_it_was_built() {
        let mut t3 = b"T3-image\r\n\x1a\x01\x00".to_vec();
        t3.extend([0u8; 28]);
        t3.extend(b"Sat Mar 09 10:11:12 2024");
        t3.extend([0u8; 40]);
        says("game.t3", &t3, &["[tads -> tads] TADS 3 game · image format 1 · built Sat Mar 09 10:11:12 2024"]);
        let mut t2 = b"TADS2 bin\n\r\x1a\0v2.5.9\0\0\0Sat Mar  9 10:11:12 2024\n\0".to_vec();
        t2.extend([0u8; 40]);
        says("game.gam", &t2, &["TADS 2 game · compiler v2.5.9", "built: Sat Mar  9 10:11:12 2024"]);
    }
}
