//! PICO-8 cartridges: the text cart with its label drawn, and the PNG
//! cart, whose picture hides the cartridge in its pixels' low bits.

use super::lead;
use crate::game::{Src, embedded, get, picture};
use crate::schema::Doc;
use crate::sig::Hit;
use crate::util;

/// PICO-8's 16 colours, then the 16 of its second palette.
const PALETTE: [u32; 32] = [
    0x000000, 0x1d2b53, 0x7e2553, 0x008751, 0xab5236, 0x5f574f, 0xc2c3c7, 0xfff1e8, 0xff004d, 0xffa300, 0xffec27,
    0x00e436, 0x29adff, 0x83769c, 0xff77a8, 0xffccaa, 0x291814, 0x111d35, 0x422136, 0x125359, 0x742f29, 0x49333b,
    0xa28879, 0xf3ef7d, 0xbe1250, 0xff6c24, 0xa8e72e, 0x00b543, 0x065ab5, 0x754665, 0xff6e59, 0xff9d81,
];

pub(super) fn magic(_h: &[u8]) -> Option<Hit> {
    None
}

/// A PNG of a cartridge's size and kind: 160×205, 8-bit RGBA.
pub(super) fn refine(id: &str, h: &[u8]) -> Option<Hit> {
    (id == "png" && get(h, 12, 14) == Some(b"IHDR\0\0\0\xa0\0\0\0\xcd\x08\x06"))
        .then_some(("pico8-png", "a PNG of a PICO-8 cartridge's size"))
}

pub(super) fn text(text: &str) -> Option<(Hit, bool)> {
    text.starts_with("pico-8 cartridge").then_some((("pico8", "PICO-8 cartridge header line"), false))
}

pub(super) fn read(id: &str, src: &Src) -> Option<Doc> {
    Some(match id {
        "pico8" => p8(src),
        "pico8-png" => p8_png(src),
        _ => return None,
    })
}

/// The comment lines a cart's code opens with: by convention its title
/// and its author.
fn credits(code: &str) -> Vec<String> {
    code.lines()
        .take_while(|l| l.starts_with("--"))
        .take(2)
        .map(|l| l.trim_start_matches('-').trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn credited(mut doc: Doc, code: &str, lead_with: &mut Vec<String>) -> Doc {
    for (line, key) in credits(code).into_iter().zip(["first comment", "second comment"]) {
        if key == "first comment" {
            lead_with.push(line.clone());
        }
        doc = doc.meta(key, line);
    }
    doc
}

/// 128×128 pixels of a section's hex rows (`0`–`f`, and `g`–`v` for
/// the second palette), when the section holds that many.
fn pixels(rows: &[&str]) -> Option<Vec<u8>> {
    if rows.len() < 128 {
        return None;
    }
    let mut rgba = Vec::with_capacity(128 * 128 * 4);
    for row in &rows[..128] {
        let row = row.as_bytes();
        for x in 0..128 {
            let c = char::from(*row.get(x)?).to_digit(32)? as usize;
            let v = PALETTE[c];
            rgba.extend([(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]);
        }
    }
    Some(rgba)
}

fn p8(src: &Src) -> Doc {
    let text = util::decode(&src.head).0;
    let mut doc = src.doc("pico8");
    let mut sections: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut version = "";
    for line in text.lines() {
        let name = line
            .strip_prefix("__")
            .and_then(|l| l.strip_suffix("__"))
            .filter(|n| n.bytes().all(|c| c.is_ascii_lowercase()));
        match (name, sections.last_mut()) {
            (Some(n), _) => sections.push((n, Vec::new())),
            (None, Some((_, rows))) => rows.push(line),
            (None, None) => version = line.strip_prefix("version ").unwrap_or(version),
        }
    }
    let mut facts = Vec::new();
    if !version.is_empty() {
        doc = doc.meta("cartridge version", version);
    }
    let rows = |name: &str| sections.iter().find(|s| s.0 == name).map(|s| &s.1[..]);
    if let Some(code) = rows("lua") {
        let code = code.join("\n");
        doc = credited(doc, &code, &mut facts);
        doc = doc.meta(
            "code",
            format!("{}, {} chars", util::counted(code.lines().count(), "line", "lines"), code.chars().count()),
        );
    }
    let said: Vec<String> =
        sections.iter().map(|(n, rows)| format!("{n} ({})", util::counted(rows.len(), "line", "lines"))).collect();
    doc = doc.meta("sections", said.join(", "));
    // The label is the cart's own picture; without one, its sprite sheet.
    let drawn = rows("label").and_then(pixels).map(|p| (p, "label")).or_else(|| {
        let sheet = rows("gfx")?;
        // A short sheet's missing rows are colour 0.
        let blank = "0".repeat(128);
        let mut all: Vec<&str> = sheet.to_vec();
        all.resize(128.max(all.len()), &blank);
        pixels(&all).map(|p| (p, "sprite sheet"))
    });
    let doc = lead(doc, &facts.iter().map(String::as_str).collect::<Vec<_>>());
    match drawn.and_then(|(p, what)| Some((picture(128, 128, &p, 3)?, what))) {
        Some((body, what)) => doc.body(body).note(format!("the picture is the cartridge's {what}")),
        None => doc.body(crate::schema::Body::Text { lines: text.lines().count(), text, lang: None, mono: true }),
    }
}

/// The 32 KB cartridge (and its version byte) a PNG cart's pixels hide:
/// two bits in each of alpha, red, green and blue.
fn hidden(png: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.to_rgba8();
    if (img.width(), img.height()) != (160, 205) {
        return None;
    }
    Some(img.pixels().map(|p| (p[3] & 3) << 6 | (p[0] & 3) << 4 | (p[1] & 3) << 2 | (p[2] & 3)).collect())
}

fn p8_png(src: &Src) -> Doc {
    let doc = src.doc("pico8-png");
    let Some(cart) = hidden(&src.head).filter(|c| c.len() > 0x8000) else {
        return src.bytes_view(doc.note("the picture does not decode as a 160×205 cartridge"));
    };
    let mut doc = doc.meta("cartridge version", cart[0x8000].to_string());
    let code = &cart[0x4300..0x8000];
    let mut facts = Vec::new();
    doc = if code.starts_with(b"\0pxa") {
        let (raw, packed) = (u16::from_be_bytes([code[4], code[5]]), u16::from_be_bytes([code[6], code[7]]));
        doc.meta("code", format!("{raw} chars, packed to {packed} bytes (PXA)"))
    } else if code.starts_with(b":c:\0") {
        doc.meta("code", format!("{} chars, packed (the first compression)", u16::from_be_bytes([code[4], code[5]])))
    } else {
        let end = code.iter().position(|c| *c == 0).unwrap_or(code.len());
        let text = String::from_utf8_lossy(&code[..end]).into_owned();
        let doc = credited(doc, &text, &mut facts);
        doc.meta("code", format!("{}, {end} chars, stored plain", util::counted(text.lines().count(), "line", "lines")))
    };
    let used = |from: usize, to: usize| cart[from..to].iter().filter(|c| **c != 0).count();
    doc = doc.meta("sprite sheet", format!("{} of 16384 pixels' bytes used", used(0, 0x2000)));
    doc = doc.meta("map", if used(0x2000, 0x3000) > 0 { "used" } else { "empty" });
    let doc = lead(doc, &facts.iter().map(String::as_str).collect::<Vec<_>>());
    match embedded(&src.head) {
        Some(body) => doc.body(body).note("the picture is the cartridge: its data hides in the pixels' low bits"),
        None => doc,
    }
}

#[cfg(test)]
mod tests {
    use crate::game::probe::{cuts, keep_png, pixels, said, view};

    #[test]
    fn a_text_cartridge_draws_its_label() {
        // A label of colour 8 (red) with one row of the second palette's `g`.
        let mut cart = String::from(
            "pico-8 cartridge // http://www.pico-8.com\nversion 41\n__lua__\n-- hop\n-- by nobody\nfunction _draw() cls() end\n__gfx__\n",
        );
        cart.push_str(&format!("{}\n", "c".repeat(128)));
        cart.push_str("__label__\n");
        for y in 0..128 {
            cart.push_str(&format!("{}\n", if y == 127 { "g" } else { "8" }.repeat(128)));
        }
        let out = said("hop.p8", cart.as_bytes());
        for l in [
            "[pico8 -> pico8] PICO-8 cartridge · hop",
            "cartridge version: 41",
            "second comment: by nobody",
            "code: 3 lines",
            "image 384x384",
            "cartridge's label",
        ] {
            assert!(out.contains(l), "no {l:?} in\n{out}");
        }
        let (_, doc) = view("hop.p8", cart.as_bytes());
        keep_png(&doc, "pico8-label");
        let (w, _, px) = pixels(&doc);
        let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize..][..3].to_vec();
        assert_eq!((at(5, 5), at(5, 383)), (vec![0xff, 0x00, 0x4d], vec![0x29, 0x18, 0x14]));
        // Without a label, the sprite sheet: its one row, the rest colour 0.
        let sheet = cart.split("__label__").next().unwrap();
        let (_, doc) = view("hop.p8", sheet.as_bytes());
        let (w, _, px) = pixels(&doc);
        let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize..][..3].to_vec();
        assert_eq!((at(5, 1), at(5, 9)), (vec![0x29, 0xad, 0xff], vec![0, 0, 0]));
        assert!(doc.notes.iter().any(|n| n.contains("sprite sheet")));
        assert_eq!(view("notes.txt", cart.as_bytes()).0, "pico8");
        cuts("hop.p8", cart.as_bytes());
    }

    #[test]
    fn a_png_cartridge_gives_up_what_its_pixels_hide() {
        let mut cart = vec![0u8; 0x8001];
        cart[0x8000] = 8;
        cart[0x10] = 0x77;
        let code = b"-- hidden hop\nprint(1)\n";
        cart[0x4300..0x4300 + code.len()].copy_from_slice(code);
        let img = image::RgbaImage::from_fn(160, 205, |x, y| {
            let c = cart.get((y * 160 + x) as usize).copied().unwrap_or(0);
            image::Rgba([0x40 | c >> 4 & 3, 0x80 | c >> 2 & 3, 0xc0 | c & 3, 0xfc | c >> 6])
        });
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let out = said("hop.p8.png", &png);
        for l in [
            "[pico8-png -> pico8-png] PICO-8 cartridge (PNG) · hidden hop",
            "cartridge version: 8",
            "code: 2 lines, 23 chars, stored plain",
            "sprite sheet: 1 of 16384",
            "map: empty",
            "image 160x205",
        ] {
            assert!(out.contains(l), "no {l:?} in\n{out}");
        }
        // Another PNG stays a picture.
        let other = image::RgbaImage::new(160, 200);
        let mut plain = Vec::new();
        other.write_to(&mut std::io::Cursor::new(&mut plain), image::ImageFormat::Png).unwrap();
        assert_eq!(view("a.png", &plain).0, "png");
        cuts("hop.p8.png", &png);
    }
}
