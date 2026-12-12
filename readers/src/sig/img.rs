//! How the `img` pack's formats are told from their content. Each
//! answer is a format id and why; `None` is "not mine". Every offset is
//! checked: the head may be any bytes, of any length.

use super::Hit;

fn be16(b: &[u8], i: usize) -> Option<usize> {
    b.get(i..i + 2).map(|s| u16::from_be_bytes([s[0], s[1]]) as usize)
}

fn be32(b: &[u8], i: usize) -> Option<usize> {
    b.get(i..i + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize)
}

fn le32(b: &[u8], i: usize) -> Option<usize> {
    b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
}

/// By signature, when no core signature matched: the file's first bytes
/// (up to 1 MB).
pub fn magic(head: &[u8]) -> Option<Hit> {
    const SIGS: &[(usize, &[u8], &str, &str)] = &[
        (0, b"\0\0\0\x0cjP  \r\n\x87\n", "jp2", "JPEG 2000 signature box"),
        (0, b"\xff\x4f\xff\x51", "jp2", "JPEG 2000 codestream"),
        (0, b"II+\0\x08\0\0\0", "tiff", "BigTIFF little-endian header"),
        (0, b"MM\0+\0\x08\0\0", "tiff", "BigTIFF big-endian header"),
        (0, b"\x8aMNG\r\n\x1a\n", "mng", "MNG signature"),
        (0, b"\x8bJNG\r\n\x1a\n", "jng", "JNG signature"),
        (0, b"ASEF\0\x01", "asef", "Adobe swatch exchange header"),
        (20, b"GIMP", "gbr", "GIMP brush header"),
        (20, b"GPAT", "gpat", "GIMP pattern header"),
        (0, b"IIRO", "orf", "Olympus RAW header"),
        (0, b"IIRS", "orf", "Olympus RAW header"),
        (0, b"MMOR", "orf", "Olympus RAW header"),
        (0, b"IIU\0", "rw2", "Panasonic RAW header"),
        (0, b"FUJIFILMCCD-RAW", "raf", "Fujifilm RAW header"),
        (0, b"\0MRM", "mrw", "Minolta RAW header"),
        (0, b"FOVb", "x3f", "Sigma RAW header"),
        (4, b"ftypcrx ", "cr3", "Canon RAW 3 brand"),
        (0, b"\xb1\x68\xde\x3a", "dcx", "DCX header"),
        (0, b"\x59\xa6\x6a\x95", "sunras", "Sun raster header"),
        (0, b"farbfeld", "farbfeld", "farbfeld header"),
        (0, b"DanM", "msp", "Microsoft Paint header"),
        (0, b"LinS", "msp", "Microsoft Paint 2 header"),
        (0, b"SDPX", "dpx", "DPX header"),
        (0, b"XPDS", "dpx", "DPX little-endian header"),
        (0, b"\x80\x2a\x5f\xd7", "cineon", "Cineon header"),
        (0, b"\xd7\x5f\x2a\x80", "cineon", "Cineon little-endian header"),
        (0, b"PG ML ", "pgx", "PGX header"),
        (0, b"PG LM ", "pgx", "PGX header"),
        (2048, b"PCD_IPI", "pcd", "Photo CD image pack"),
        (65, b"PNTG", "macpaint", "MacPaint type in a MacBinary header"),
        (522, b"\x00\x11\x02\xff\x0c\x00", "pict", "QuickDraw version 2 opcode"),
    ];
    for (at, sig, id, why) in SIGS {
        if head.get(*at..*at + sig.len()) == Some(sig) {
            return Some((id, why));
        }
    }
    let h = |i: usize| head.get(i).copied().unwrap_or(0xff);
    // Aseprite: its mark after the file size, and the first frame's own.
    if head.get(4..6) == Some(&[0xe0, 0xa5]) && head.get(132..134) == Some(&[0xfa, 0xf1]) {
        return Some(("aseprite", "Aseprite header and frame marks"));
    }
    // A GIMP brush pipe: a name line, a line that starts with a count,
    // then the first brush.
    let mut lines = head[..head.len().min(512)].splitn(3, |c| *c == b'\n');
    if let (Some(name), Some(rules), Some(_)) = (lines.next(), lines.next(), lines.next())
        && rules.first().is_some_and(u8::is_ascii_digit)
        && head.get(name.len() + rules.len() + 22..name.len() + rules.len() + 26) == Some(b"GIMP")
    {
        return Some(("gih", "GIMP brush pipe header"));
    }
    // Netpbm: `P` and a digit, white space, then a size in digits (or a
    // comment, or P7's `WIDTH`).
    if h(0) == b'P' && matches!(h(1), b'1'..=b'7') && h(2).is_ascii_whitespace() {
        let next = head[2..].iter().take(64).find(|c| !c.is_ascii_whitespace()).copied().unwrap_or(0);
        if next.is_ascii_digit() || next == b'#' || (h(1) == b'7' && next == b'W') {
            return Some(("pnm", "Netpbm header"));
        }
    }
    // An IFF picture: `FORM`, a length, then its kind.
    if head.starts_with(b"FORM") && matches!(head.get(8..12), Some(b"ILBM" | b"PBM ")) {
        return Some(("ilbm", "IFF ILBM header"));
    }
    // PCX: its mark, a version that existed, a depth that exists.
    if h(0) == 0x0a
        && matches!(h(1), 0 | 2..=5)
        && h(2) <= 1
        && matches!(h(3), 1 | 2 | 4 | 8)
        && h(64) == 0
        && head.len() >= 128
        && matches!(h(65), 1..=4)
    {
        return Some(("pcx", "PCX header"));
    }
    // SGI: its mark, then a storage, a sample size and a dimension count.
    if head.starts_with(&[1, 0xda]) && h(2) <= 1 && matches!(h(3), 1 | 2) && matches!(be16(head, 4), Some(1..=3)) {
        return Some(("sgi", "SGI header"));
    }
    // An X window dump: a header size, then version 7 and a pixmap format.
    if be32(head, 4) == Some(7) && matches!(be32(head, 0), Some(100..=4096)) && matches!(be32(head, 8), Some(0..=2)) {
        return Some(("xwd", "X window dump header"));
    }
    // A float map: its two letters, a new line, then a width in digits.
    if matches!(head.get(..3), Some(b"PF\n" | b"Pf\n" | b"PH\n" | b"Ph\n")) && h(3).is_ascii_digit() {
        return Some(("pfm", "float map header"));
    }
    // Sixel: a device control string that ends in `q`.
    if (head.starts_with(b"\x1bP") || h(0) == 0x90)
        && head[1..].iter().take(16).position(|c| *c == b'q').is_some_and(|q| {
            head[1..1 + q].iter().skip(usize::from(h(0) == 0x1b)).all(|c| c.is_ascii_digit() || *c == b';')
        })
    {
        return Some(("sixel", "sixel control string"));
    }
    // Khoros: its mark, a file type, a release.
    if head.starts_with(&[0xab, 1, 1]) && head.len() >= 1024 {
        return Some(("viff", "VIFF header"));
    }
    // A PlayStation texture: its id, flags that exist, a block that fits.
    if head.starts_with(&[0x10, 0, 0, 0])
        && matches!(le32(head, 4), Some(0..=3 | 8 | 9))
        && matches!(le32(head, 8), Some(13..=0x0100_0000))
    {
        return Some(("tim", "TIM header"));
    }
    sized(head)
}

/// Formats with no signature whose header says exactly how long the
/// file is: a head that is the whole file (under 1 MB) of that length.
fn sized(head: &[u8]) -> Option<Hit> {
    let len = head.len();
    if len >= 1 << 20 {
        return None;
    }
    let h = |i: usize| head.get(i).copied().unwrap_or(0xff) as usize;
    // An Atari ST screen: 32000 bytes behind a resolution and 16 colours.
    if len == 32128 && head[..3] == [0, 0, 0] && h(3) <= 2 {
        return Some(("neo", "a NEOchrome screen, by its size and resolution"));
    }
    if matches!(len, 32034 | 32066) && h(0) == 0 && h(1) <= 2 {
        return Some(("degas", "a Degas screen, by its size and resolution"));
    }
    // The MTV ray tracer: a width and a height in text, then that many RGB.
    if let Some(end) = head.iter().take(16).position(|c| *c == b'\n') {
        let line = std::str::from_utf8(&head[..end]).unwrap_or("");
        if let Some((w, h)) = line.split_once(' ')
            && let (Ok(w), Ok(h)) = (w.parse::<usize>(), h.parse::<usize>())
            && w > 0
            && w.checked_mul(h).and_then(|n| n.checked_mul(3)) == Some(len - end - 1)
        {
            return Some(("mtv", "MTV header and a body of that size"));
        }
    }
    // A wireless bitmap: type 0, a size, then exactly its rows of bits.
    if head.starts_with(&[0, 0]) {
        let mut i = 2;
        let mut int = || {
            let mut v = 0usize;
            while let Some(b) = head.get(i) {
                i += 1;
                v = v << 7 | (*b as usize & 0x7f);
                if b & 0x80 == 0 || v > 1 << 20 {
                    break;
                }
            }
            v
        };
        let (w, h) = (int(), int());
        if w > 0 && h > 0 && w < 1 << 16 && h < 1 << 16 && i + w.div_ceil(8) * h == len {
            return Some(("wbmp", "wireless bitmap header and a body of that size"));
        }
    }
    // A Nokia bitmap: a small size, one bit a pixel, exactly its rows.
    if h(0) == 0 && h(3) == 1 && h(1) > 0 && h(2) > 0 && 4 + h(1).div_ceil(8) * h(2) == len {
        return Some(("otb", "over-the-air bitmap header and a body of that size"));
    }
    alias_pix(head)
}

/// Alias PIX has no mark: a size, a depth of 8 or 24, then runs that
/// fill each row exactly (a run never crosses a row) to the file's end.
fn alias_pix(head: &[u8]) -> Option<Hit> {
    let (w, h, bits) = (be16(head, 0)?, be16(head, 2)?, be16(head, 8)?);
    if w == 0 || h == 0 || !matches!(bits, 8 | 24) {
        return None;
    }
    let step = 1 + bits / 8;
    let (mut i, mut rows) = (10, 0);
    while rows < h {
        let mut x = 0;
        while x < w {
            let n = *head.get(i)? as usize;
            if n == 0 {
                return None;
            }
            x += n;
            i += step;
        }
        if x != w {
            return None;
        }
        rows += 1;
    }
    (i == head.len()).then_some(("pix", "Alias PIX header and runs that fill its rows"))
}

/// A closer look at what the core named `id` (`zip`, `xml`, `json`,
/// `doc` for OLE2, `gzip`, `tiff`, `wav` for RIFF, `elf`, `txt`…): the
/// kind of it this pack knows.
pub fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    match id {
        "tiff" => tiff_kind(head),
        // A JPEG with a multi-picture index is several pictures.
        "jpeg" if jpeg_has(head, 0xffe2, b"MPF\0") => Some(("mpo", "multi-picture index in a JPEG")),
        // RIFF holds an animated cursor too.
        "wav" if head.get(8..12) == Some(b"ACON") => Some(("ani", "RIFF animated cursor header")),
        // A JPEG whose frame is JPEG-LS: the window's decoder has none.
        "jpeg" => jpeg_frame(head).filter(|m| *m == 0xf7).map(|_| ("jls", "JPEG-LS frame header")),
        // A medium-resolution Degas screen whose first colour is black
        // opens with a TrueType font's five bytes: its length tells.
        "ttf" if matches!(head.len(), 32034 | 32066) => Some(("degas", "a Degas screen, by its size and resolution")),
        _ => None,
    }
}

/// Whether a JPEG has, before its picture data, a segment `mark` whose
/// body starts with `tag`.
fn jpeg_has(head: &[u8], mark: usize, tag: &[u8]) -> bool {
    let mut i = 2;
    for _ in 0..64 {
        let (Some(m), Some(len)) = (be16(head, i), be16(head, i + 2)) else { break };
        if m == mark && head.get(i + 4..i + 4 + tag.len()) == Some(tag) {
            return true;
        }
        if m == 0xffda || m < 0xff00 {
            break;
        }
        i += 2 + len;
    }
    false
}

/// The marker of a JPEG's frame header (0xc0 baseline, 0xc2
/// progressive, 0xf7 JPEG-LS…): the first one its segments reach.
fn jpeg_frame(head: &[u8]) -> Option<u8> {
    let mut i = 2;
    for _ in 0..64 {
        let (mark, len) = (be16(head, i)?, be16(head, i + 2)?);
        match mark {
            0xffc0..=0xffc3 | 0xffc5..=0xffc7 | 0xffc9..=0xffcb | 0xffcd..=0xffcf | 0xfff7 => return Some(mark as u8),
            0xffda | 0..=0xfeff => return None,
            _ => i += 2 + len,
        }
    }
    None
}

/// A TIFF that is a camera's RAW file by its own word: Canon's mark
/// after the header, or a DNG version tag in the first directory. The
/// other makers' files say nothing a plain TIFF does not: their names do.
fn tiff_kind(head: &[u8]) -> Option<Hit> {
    if head.get(8..11) == Some(b"CR\x02") {
        return Some(("cr2", "Canon RAW mark"));
    }
    let little = head.starts_with(b"II");
    let u16at = |i: usize| {
        head.get(i..i + 2)
            .map(|s| if little { u16::from_le_bytes([s[0], s[1]]) } else { u16::from_be_bytes([s[0], s[1]]) })
    };
    let dir = if little { le32(head, 4)? } else { be32(head, 4)? };
    let n = u16at(dir)?.min(512) as usize;
    (0..n).any(|i| u16at(dir + 2 + i * 12) == Some(0xc612)).then_some(("dng", "DNG version tag"))
}

/// A ZIP the core could not name: its members' names, and its
/// `mimetype` member's first bytes (empty when it has none).
pub fn zip(names: &[&str], mimetype: &[u8]) -> Option<Hit> {
    let has = |name: &str| names.contains(&name);
    if mimetype.starts_with(b"image/openraster")
        || (has("stack.xml") && (has("mergedimage.png") || has("Thumbnails/thumbnail.png")))
    {
        return Some(("ora", "OpenRaster members"));
    }
    if mimetype.starts_with(b"application/x-krita")
        || (has("maindoc.xml") && (has("mergedimage.png") || has("preview.png")))
    {
        return Some(("kra", "Krita members"));
    }
    None
}

/// A text file with no core lead: its text (the first 64 KB, leading
/// white space trimmed). `true` marks a weak lead, one a named text
/// format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    if text.starts_with("GIMP Palette") {
        return Some((("gpl", "GIMP palette mark"), false));
    }
    if text.starts_with("/* XPM */") {
        return Some((("xpm", "XPM comment"), false));
    }
    // An X bitmap is C source: two sizes and an array of bits.
    if text.starts_with("#define ") && text.contains("_width ") && text.contains("_height ") && text.contains("_bits[]")
    {
        return Some((("xbm", "X bitmap source"), false));
    }
    // A plain Netpbm picture is all text: its mark, then numbers.
    let mut words = text.split_whitespace();
    if let (Some("P1" | "P2" | "P3"), Some(w), Some(h)) = (words.next(), words.next(), words.next())
        && (w.starts_with('#') || (w.parse::<u32>().is_ok() && h.parse::<u32>().is_ok()))
    {
        return Some((("pnm", "Netpbm header"), false));
    }
    if text.starts_with("PG ML ") || text.starts_with("PG LM ") {
        return Some((("pgx", "PGX header"), false));
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::detect::{detect_bytes, detect_name};

    fn id(head: &[u8], ext: Option<&str>) -> &'static str {
        detect_bytes(head, ext).format.id
    }

    /// `sig` then zeros to `len` bytes.
    fn padded(sig: &[u8], len: usize) -> Vec<u8> {
        let mut b = sig.to_vec();
        b.resize(len.max(sig.len()), 0);
        b
    }

    #[test]
    fn old_rasters_are_named_by_their_signatures() {
        for (sig, want) in [
            (&b"\xb1\x68\xde\x3a"[..], "dcx"),
            (b"\x59\xa6\x6a\x95", "sunras"),
            (b"farbfeld", "farbfeld"),
            (b"DanM", "msp"),
            (b"LinS", "msp"),
            (b"SDPX", "dpx"),
            (b"XPDS", "dpx"),
            (b"\x80\x2a\x5f\xd7", "cineon"),
            (b"FORM\0\0\0\x10ILBMBMHD", "ilbm"),
            (b"FORM\0\0\0\x10PBM BMHD", "ilbm"),
            (b"\x01\xda\x01\x01\x00\x03", "sgi"),
            (b"\0\0\0\x68\0\0\0\x07\0\0\0\x02", "xwd"),
            (b"PF\n2 2\n-1.0\n", "pfm"),
            (b"\x1bPq\"1;1;2;2#0~", "sixel"),
            (b"\x1bP0;0;0q#0~", "sixel"),
            (b"\x10\0\0\0\x08\0\0\0\x2c\0\0\0", "tim"),
        ] {
            assert_eq!(id(&padded(sig, 200), None), want, "{sig:?}");
            // The name is asked last: a wrong one changes nothing.
            assert_eq!(id(&padded(sig, 200), Some("txt")), want, "{sig:?}");
        }
        let mut pcx = padded(b"\x0a\x05\x01\x08", 200);
        pcx[65] = 3;
        assert_eq!(id(&pcx, None), "pcx");
        assert_eq!(id(&padded(b"\xab\x01\x01", 1024), None), "viff");
        let mut pcd = vec![0xffu8; 4096];
        pcd[2048..2055].copy_from_slice(b"PCD_IPI");
        assert_eq!(id(&pcd, None), "pcd");
        let mut pict = vec![0u8; 600];
        pict[522..528].copy_from_slice(b"\x00\x11\x02\xff\x0c\x00");
        assert_eq!(id(&pict, None), "pict");
        assert_eq!(id(b"/* XPM */\nstatic char *a[] = {\"1 1 1 1\"};\n", None), "xpm");
        let xbm = b"#define a_width 8\n#define a_height 1\nstatic char a_bits[] = { 0x01 };\n";
        assert_eq!(id(xbm, Some("h")), "xbm");
        assert_eq!(id(b"PG ML + 8 2 1\nab", None), "pgx");
    }

    /// Formats with no mark are named when their header and their length
    /// agree to the byte — and not when they do not.
    #[test]
    fn unmarked_rasters_are_named_by_a_size_that_fits() {
        assert_eq!(id(b"2 1\n\xff\0\0\0\0\xff", None), "mtv");
        assert_ne!(id(b"2 1\n\xff\0\0\0\0", None), "mtv");
        assert_eq!(id(&[0, 0, 9, 2, 0xff, 0x80, 0xff, 0x80], None), "wbmp");
        assert_ne!(id(&[0, 0, 9, 2, 0xff, 0x80, 0xff], None), "wbmp");
        assert_eq!(id(&[0, 9, 2, 1, 0xff, 0x80, 0xff, 0x80], None), "otb");
        // Alias PIX, 3 × 1: runs of two and one.
        let pix = [0, 3, 0, 1, 0, 0, 0, 0, 0, 24, 2, 0, 0, 255, 1, 255, 0, 0];
        assert_eq!(id(&pix, None), "pix");
        assert_ne!(id(&pix[..14], None), "pix");
        let mut screen = vec![0u8; 32034];
        screen[1] = 1;
        assert_eq!(id(&screen, None), "degas");
        screen.resize(32128, 0);
        screen[1] = 0;
        screen[3] = 2;
        assert_eq!(id(&screen, None), "neo");
        // Any bytes at all: no panic, and nothing named from nothing.
        for len in 0..64 {
            _ = id(&vec![0u8; len], None);
            _ = id(&vec![0xffu8; len], None);
        }
    }

    #[test]
    fn tool_decoded_pictures_are_named_by_their_signatures() {
        assert_eq!(id(b"\0\0\0\x0cjP  \r\n\x87\n\0\0\0\x14ftypjp2 ", Some("png")), "jp2");
        assert_eq!(id(&padded(b"\xff\x4f\xff\x51\0\x2f", 64), None), "jp2");
        // A JPEG-LS file opens as a JPEG does; its frame header tells.
        let jls = b"\xff\xd8\xff\xe0\0\x04ab\xff\xf7\0\x0b\x08\0\x01\0\x01\x01\x01\x11\0";
        assert_eq!(id(jls, Some("jpg")), "jls");
        let jpeg = b"\xff\xd8\xff\xe0\0\x04ab\xff\xc0\0\x0b\x08\0\x01\0\x01\x01\x01\x11\0";
        assert_eq!(id(jpeg, Some("jls")), "jpeg");
        for end in 0..jls.len() {
            _ = id(&jls[..end], None);
        }
    }

    #[test]
    fn common_formats_kinds_are_told() {
        assert_eq!(id(b"II+\0\x08\0\0\0\x10\0\0\0\0\0\0\0", None), "tiff");
        assert_eq!(id(b"RIFF\x10\0\0\0ACONanih", Some("wav")), "ani");
        assert_eq!(id(b"P6\n2 1\n255\n\xff\0\0\0\0\xff", Some("dat")), "pnm");
        assert_eq!(id(b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nENDHDR\n\xff\0\0\x80", None), "pnm");
        assert_eq!(id(b"P2\n# a comment\n2 1\n255\n0 255\n", Some("txt")), "pnm");
        assert_eq!(id(b"P3 is a fine postcode\n", Some("txt")), "txt");
        assert_eq!(id(b"P6 and more words", None), "txt");
    }

    #[test]
    fn drawing_programs_files_are_named_by_content() {
        assert_eq!(id(&padded(b"\x8aMNG\r\n\x1a\n", 32), None), "mng");
        assert_eq!(id(&padded(b"\x8bJNG\r\n\x1a\n", 32), None), "jng");
        let mut brush = padded(b"\0\0\0\x20\0\0\0\x02\0\0\0\x01\0\0\0\x01\0\0\0\x01GIMP", 40);
        assert_eq!(id(&brush, None), "gbr");
        assert_eq!(id(&[&b"pipe\n2 ncells:2\n"[..], &brush].concat(), None), "gih");
        brush[20..24].copy_from_slice(b"GPAT");
        // A pattern's `.pat` is another format's name too: no lie is told.
        let guess = detect_bytes(&brush, Some("pat"));
        assert_eq!((guess.format.id, guess.mismatch()), ("gpat", None));
        // Adobe's swatch exchange shares `.ase` with the sprite: no lie is told.
        let guess = detect_bytes(&padded(b"ASEF\0\x01\0\0\0\0\0\x01", 32), Some("ase"));
        assert_eq!((guess.format.id, guess.mismatch()), ("asef", None));
        assert_eq!(id(b"GIMP Palette\nName: x\n0 0 0\n", Some("txt")), "gpl");
        assert_eq!(id(&[0, 1, 0, 1, 0, 0, 255, 255, 0, 0, 0, 0, 0, 0], Some("aco")), "aco");
        assert_eq!(id(&[7u8; 768], Some("act")), "act");
        let mut sprite = vec![0u8; 140];
        sprite[4..6].copy_from_slice(&[0xe0, 0xa5]);
        sprite[132..134].copy_from_slice(&[0xfa, 0xf1]);
        assert_eq!(id(&sprite, None), "aseprite");
        let mpo = b"\xff\xd8\xff\xe1\0\x04ab\xff\xe2\0\x08MPF\0II\xff\xc0\0\x0b\x08\0\x01\0\x01\x01\x01\x11\0";
        assert_eq!(id(mpo, Some("jpg")), "mpo");
        // A ZIP is named by its members or its `mimetype`.
        let zip = |names: &[&str]| {
            let mut b = Vec::new();
            for name in names {
                b.extend(b"PK\x03\x04");
                b.extend([0u8; 22]);
                b.extend((name.len() as u16).to_le_bytes());
                b.extend([0u8; 2]);
                b.extend(name.as_bytes());
                b.extend(b"image/openraster");
            }
            b
        };
        assert_eq!(id(&zip(&["mimetype", "stack.xml"]), None), "ora");
        assert_eq!(id(&zip(&["maindoc.xml", "mergedimage.png"]), Some("zip")), "kra");
        assert_eq!(id(&zip(&["other.txt"]), Some("kra")), "kra");
    }

    #[test]
    fn camera_raw_is_named_by_its_mark_or_its_name() {
        for (sig, want) in [
            (&b"IIRO\x08\0\0\0"[..], "orf"),
            (b"MMOR\0\0\0\x08", "orf"),
            (b"IIU\0\x18\0\0\0", "rw2"),
            (b"FUJIFILMCCD-RAW 0201", "raf"),
            (b"\0MRM\0\0\0\x10", "mrw"),
            (b"FOVb\0\0\x02\0", "x3f"),
            (b"\0\0\0\x18ftypcrx \0\0\0\x01", "cr3"),
            (b"II*\0\x10\0\0\0CR\x02\0", "cr2"),
        ] {
            assert_eq!(id(&padded(sig, 64), None), want, "{sig:?}");
        }
        // A DNG says so in its first directory; a Nikon file is a TIFF
        // its name alone tells apart.
        let dng = b"II*\0\x08\0\0\0\x01\0\x12\xc6\x01\0\x04\0\0\0\x01\x04\0\0\0\0\0\0";
        assert_eq!(id(dng, Some("tif")), "dng");
        let tiff = b"II*\0\x08\0\0\0\x01\0\x00\x01\x03\0\x01\0\0\0\x01\0\0\0\0\0\0\0";
        assert_eq!(id(tiff, Some("nef")), "nef");
        assert_eq!(id(tiff, Some("tif")), "tiff");
        assert_eq!(detect_name(tiff, "shot.ARW").format.id, "arw");
    }
}
