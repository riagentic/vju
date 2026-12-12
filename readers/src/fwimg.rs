//! Firmware containers with a binary header: UF2 (the blocks a board's
//! USB loader takes), U-Boot's legacy image and Android's boot image.
//! Each says what a person flashing it asks: for which chip or system,
//! where it loads, what it carries, and whether it is whole.

use crate::binkit::{Out, Src, be, le, pick, text, unix_time};
use crate::schema::Section;
use crate::sig::Hit;
use crate::util;

/// By signature: the file's first bytes.
pub fn magic(head: &[u8]) -> Option<Hit> {
    if uf2_block(head).is_some() {
        return Some(("uf2", "UF2 block magic"));
    }
    if be(head, 0, 4) == Some(0x2705_1956) && head.len() >= 64 && head[28] < 40 && head[30] < 40 {
        return Some(("uimage", "U-Boot image header"));
    }
    if head.starts_with(b"ANDROID!") && matches!(le(head, 40, 4), Some(0..=4)) {
        return Some(("bootimg", "Android boot image header"));
    }
    None
}

/// The view of a file of format `id`.
pub fn read(id: &str, src: &Src) -> Option<Out> {
    match id {
        "uf2" => uf2(src),
        "uimage" => uimage(src),
        "bootimg" => bootimg(src),
        _ => None,
    }
}

// ---- UF2 ----

/// The chip families a UF2 names (the registry Microsoft keeps).
const FAMILIES: [(u64, &str); 23] = [
    (0xe48b_ff56, "Raspberry Pi RP2040"),
    (0xe48b_ff57, "Raspberry Pi, absolute addresses"),
    (0xe48b_ff58, "Raspberry Pi, data"),
    (0xe48b_ff59, "Raspberry Pi RP2350 (Arm, secure)"),
    (0xe48b_ff5a, "Raspberry Pi RP2350 (RISC-V)"),
    (0xe48b_ff5b, "Raspberry Pi RP2350 (Arm, non-secure)"),
    (0x68ed_2b88, "Microchip SAMD21"),
    (0x5511_4460, "Microchip SAMD51"),
    (0x1851_780a, "Microchip SAML21"),
    (0x16573617, "Microchip ATmega32"),
    (0x1b57_745f, "Nordic nRF52"),
    (0xada5_2840, "Nordic nRF52840"),
    (0x621e_937a, "Nordic nRF52833"),
    (0x1c5f_21b0, "Espressif ESP32"),
    (0xbfdd_4eee, "Espressif ESP32-S2"),
    (0xc47e_5767, "Espressif ESP32-S3"),
    (0xd42b_a06c, "Espressif ESP32-C3"),
    (0x7eab_61ed, "Espressif ESP8266"),
    (0x5ee2_1072, "ST STM32F1"),
    (0x5775_5a57, "ST STM32F4"),
    (0x647824b6, "ST STM32F0"),
    (0x4fb2_d5bd, "NXP i.MX RT10xx"),
    (0x2abc_77ec, "NXP LPC55"),
];

/// One 512-byte block: (flags, address, payload bytes, number, blocks, family or size).
fn uf2_block(b: &[u8]) -> Option<[u64; 6]> {
    let ok = le(b, 0, 4)? == 0x0a32_4655 && le(b, 4, 4)? == 0x9e5d_5157 && le(b, 508, 4)? == 0x0ab1_6f30;
    let n = |i: usize| le(b, 8 + 4 * i, 4);
    (ok && n(2)? <= 476).then_some([n(0)?, n(1)?, n(2)?, n(3)?, n(4)?, n(5)?])
}

/// A UF2: the families it is for (one file may carry an image for each
/// of several chips), the address ranges each fills, and whether every
/// block an image promises is there.
fn uf2(src: &Src) -> Option<Out> {
    let first = uf2_block(&src.at(0, 512)?)?;
    let mut o = Out::default();
    let blocks = src.size() / 512;
    // Per family: the blocks promised and seen. Address runs: a block
    // that starts where the last one ended joins it.
    let (mut images, mut runs) = (Vec::<[u64; 3]>::new(), Vec::<[u64; 3]>::new());
    let (mut payload, mut bad, mut skipped, mut at) = (0u64, 0u64, 0u64, 0u64);
    while at < blocks {
        let piece = src.upto(at * 512, 512 * 2048);
        if piece.len() < 512 {
            break;
        }
        for block in piece.as_chunks::<512>().0 {
            at += 1;
            let Some([flags, addr, len, _, promised, family]) = uf2_block(block) else {
                bad += 1;
                continue;
            };
            // Not for the main flash: a loader skips the block.
            if flags & 1 != 0 {
                skipped += 1;
                continue;
            }
            let family = if flags & 0x2000 != 0 { family } else { 0 };
            match images.iter().position(|i| i[0] == family) {
                Some(i) => images[i][2] += 1,
                None if images.len() < 16 => images.push([family, promised, 1]),
                None => {}
            }
            payload += len;
            let full = runs.len() >= 4096;
            match runs.last_mut() {
                Some(run) if run[0] == family && run[2] == addr => run[2] += len,
                _ if !full => runs.push([family, addr, addr + len]),
                _ => {}
            }
        }
    }
    let name = |family: u64| if family == 0 { "any chip".to_string() } else { pick(&FAMILIES, family, "family") };
    let family: Vec<String> = images.iter().filter(|i| i[0] != 0).map(|i| name(i[0])).collect();
    if !family.is_empty() {
        o.both("for", family.join(", "));
    }
    o.both("payload", format!("{} in {}", util::size(payload), util::counted(blocks as usize, "block", "blocks")));
    if let (Some(low), Some(high)) = (runs.iter().map(|r| r[1]).min(), runs.iter().map(|r| r[2]).max()) {
        o.kv("addresses", format!("0x{low:08x} – 0x{:08x}", high.saturating_sub(1)));
    }
    if first[0] & 0x1000 != 0 {
        o.kv("content", "a file container (each block names its file)");
    }
    if skipped > 0 {
        o.kv("not for main flash", util::counted(skipped as usize, "block", "blocks"));
    }
    for [family, promised, seen] in images.iter().filter(|i| i[1] != i[2]) {
        o.note(format!("the image for {} promises {promised} blocks; the file holds {seen} of them", name(*family)));
    }
    if bad > 0 || !src.size().is_multiple_of(512) {
        o.note(format!("{bad} of its 512-byte blocks are not UF2 blocks, or the last one is cut"));
    }
    let total = runs.len();
    let rows = runs
        .iter()
        .take(crate::schema::ROW_CAP)
        .map(|[family, a, b]| vec![name(*family), format!("0x{a:08x}"), format!("0x{:08x}", b - 1), util::size(b - a)]);
    o.table(&["for", "from", "to", "bytes"], rows.collect(), total);
    Some(o)
}

// ---- U-Boot legacy image ----

const UBOOT_OS: [(u64, &str); 12] = [
    (1, "OpenBSD"),
    (2, "NetBSD"),
    (3, "FreeBSD"),
    (5, "Linux"),
    (8, "Solaris"),
    (14, "VxWorks"),
    (16, "QNX"),
    (17, "U-Boot firmware"),
    (18, "RTEMS"),
    (21, "INTEGRITY"),
    (25, "ARM Trusted Firmware"),
    (26, "Trusted Execution Environment"),
];
const UBOOT_ARCH: [(u64, &str); 16] = [
    (1, "Alpha"),
    (2, "ARM"),
    (3, "x86"),
    (4, "IA-64"),
    (5, "MIPS"),
    (6, "MIPS 64-bit"),
    (7, "PowerPC"),
    (8, "S/390"),
    (9, "SuperH"),
    (10, "SPARC"),
    (12, "m68k"),
    (14, "MicroBlaze"),
    (22, "AArch64"),
    (24, "x86-64"),
    (26, "RISC-V"),
    (23, "ARC"),
];
const UBOOT_TYPE: [(u64, &str); 10] = [
    (1, "standalone program"),
    (2, "kernel"),
    (3, "RAM disk"),
    (4, "multi-file image"),
    (5, "firmware"),
    (6, "script"),
    (7, "file system"),
    (8, "device tree blob"),
    (9, "Marvell boot image"),
    (14, "kernel (no load address)"),
];
const UBOOT_COMP: [(u64, &str); 7] =
    [(0, "not compressed"), (1, "gzip"), (2, "bzip2"), (3, "LZMA"), (4, "LZO"), (5, "LZ4"), (6, "Zstandard")];

fn crc32(b: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(b);
    c.sum()
}

/// A U-Boot legacy image: what it is, for which system, where it loads
/// and starts, and whether its two checksums hold.
fn uimage(src: &Src) -> Option<Out> {
    let h = src.at(0, 64)?;
    (be(&h, 0, 4)? == 0x2705_1956).then_some(())?;
    let n = |at: usize| be(&h, at, 4).unwrap_or(0);
    let mut o = Out::default();
    let name = text(&h[32..64]);
    if !name.is_empty() {
        o.both("name", name);
    }
    o.both(
        "kind",
        format!("{} {}", pick(&UBOOT_OS, u64::from(h[28]), "OS"), pick(&UBOOT_TYPE, u64::from(h[30]), "type")),
    );
    o.both("architecture", pick(&UBOOT_ARCH, u64::from(h[29]), "architecture"));
    o.kv("compression", pick(&UBOOT_COMP, u64::from(h[31]), "compression"));
    o.kv("data", util::size(n(12)));
    o.kv("load address", format!("0x{:08x}", n(16)));
    o.kv("entry point", format!("0x{:08x}", n(20)));
    if let Some(t) = unix_time(n(8)) {
        o.kv("made", t);
    }
    // The header's sum is taken with its own field zeroed.
    let mut zeroed = h.to_vec();
    zeroed[4..8].fill(0);
    let header_ok = u64::from(crc32(&zeroed)) == n(4);
    let data = (n(12) <= crate::binkit::READ_CAP as u64).then(|| src.at(64, n(12) as usize)).flatten();
    let said = match (&data, header_ok) {
        (_, false) => "the header's checksum does not match".to_string(),
        (Some(d), true) if u64::from(crc32(d)) == n(24) => "header and data checksums match".to_string(),
        (Some(_), true) => "the header's checksum matches, the data's does not".to_string(),
        (None, true) if 64 + n(12) > src.size() => {
            format!(
                "the header's checksum matches; the file is cut ({} of data are missing)",
                util::size(64 + n(12) - src.size())
            )
        }
        (None, true) => "the header's checksum matches; the data is too long to sum here".to_string(),
    };
    o.kv("integrity", said);
    let mut sections = vec![
        Section { name: "header".into(), offset: 0, size: 64, note: String::new() },
        Section {
            name: "data".into(),
            offset: 64,
            size: n(12),
            note: pick(&UBOOT_COMP, u64::from(h[31]), "compression"),
        },
    ];
    // A multi-file image opens with its parts' sizes, ended by a zero.
    if h[30] == 4 {
        let sizes = src.upto(64, 4 * 17);
        let parts: Vec<u64> = (0..16).map_while(|i| be(&sizes, i * 4, 4).filter(|s| *s != 0)).collect();
        let mut at = 64 + 4 * (parts.len() as u64 + 1);
        for (i, size) in parts.iter().enumerate() {
            sections.push(Section { name: format!("part {}", i + 1), offset: at, size: *size, note: String::new() });
            at += size.next_multiple_of(4);
        }
    }
    o.sections(sections);
    Some(o)
}

// ---- Android boot image ----

/// An Android boot image: its header version, the Android release and
/// patch level it was built for, the kernel command line, and where the
/// kernel, RAM disk and device tree lie.
fn bootimg(src: &Src) -> Option<Out> {
    let h = src.upto(0, 4096);
    h.strip_prefix(b"ANDROID!")?;
    let n = |at: usize| le(&h, at, 4).unwrap_or(0);
    let version = n(40);
    let mut o = Out::default();
    o.both("header", format!("header version {version}"));
    // A.B.C in seven bits each, then the patch level's year and month.
    let os = n(if version >= 3 { 16 } else { 44 });
    if os != 0 {
        o.both("android", format!("Android {}.{}.{}", os >> 25 & 127, os >> 18 & 127, os >> 11 & 127));
        o.kv("security patch", format!("{}-{:02}", 2000 + (os >> 4 & 127), os & 15));
    }
    let (page, parts, cmdline): (u64, Vec<(&str, u64)>, String) = if version >= 3 {
        let mut parts = vec![("kernel", n(8)), ("RAM disk", n(12))];
        if version == 4 {
            parts.push(("signature", n(1580)));
        }
        (4096, parts, text(h.get(44..44 + 1536)?))
    } else {
        let name = text(h.get(48..64)?);
        if !name.is_empty() {
            o.kv("product", name);
        }
        o.kv("kernel loads at", format!("0x{:08x}", n(12)));
        o.kv("RAM disk loads at", format!("0x{:08x}", n(20)));
        let mut parts = vec![("kernel", n(8)), ("RAM disk", n(16)), ("second stage", n(24))];
        if version >= 1 {
            parts.push(("recovery DTBO", n(1632)));
        }
        if version == 2 {
            parts.push(("device tree", n(1648)));
        }
        let more = text(h.get(608..608 + 1024).unwrap_or_default());
        (n(36), parts, format!("{}{more}", text(h.get(64..576)?)))
    };
    if !cmdline.trim().is_empty() {
        o.kv("command line", cmdline.trim().to_string());
    }
    if !(2048..=65536).contains(&page) || !page.is_power_of_two() {
        o.note(format!("a page size of {page} bytes is not one a boot loader takes: the parts are not placed"));
        return Some(o);
    }
    o.kv("page size", util::size(page));
    // Each part starts on a page, the first after the header's page.
    let (mut at, mut sections) =
        (page, vec![Section { name: "header".into(), offset: 0, size: page, note: String::new() }]);
    for (name, size) in parts.into_iter().filter(|p| p.1 > 0) {
        let lead = src.upto(at, 8);
        let what = match &lead[..] {
            [0x1f, 0x8b, ..] => "gzip",
            [0x02, 0x21, 0x4c, 0x18, ..] => "LZ4 (legacy frame)",
            [0x04, 0x22, 0x4d, 0x18, ..] => "LZ4",
            [0xfd, b'7', b'z', b'X', b'Z', ..] => "xz",
            [b'B', b'Z', b'h', ..] => "bzip2",
            [0x28, 0xb5, 0x2f, 0xfd, ..] => "Zstandard",
            [0xd0, 0x0d, 0xfe, 0xed, ..] => "device tree",
            [b'M', b'Z', ..] => "an EFI-stub kernel",
            [b'0', b'7', b'0', b'7', ..] => "cpio archive",
            _ => "",
        };
        if at.saturating_add(size) > src.size() {
            o.note(format!("the {name} runs past the file's end: the image is cut"));
        }
        o.kv(
            name,
            [util::size(size).as_str(), what].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(", "),
        );
        sections.push(Section { name: name.into(), offset: at, size, note: what.into() });
        at = at.saturating_add(size.next_multiple_of(page));
    }
    o.sections(sections);
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(id: &str, name: &str, b: &[u8]) -> Out {
        assert_eq!(crate::detect::detect_name(b, name).format.id, id, "{name} is detected");
        for cut in (0..b.len()).step_by(b.len() / 500 + 1) {
            read(id, &Src::mem(&b[..cut]));
        }
        for at in (0..b.len()).step_by(b.len() / 500 + 1) {
            let mut bad = b.to_vec();
            bad[at] ^= 0xff;
            read(id, &Src::mem(&bad));
        }
        read(id, &Src::mem(b)).unwrap()
    }

    #[test]
    fn a_uf2_says_its_chip_and_the_addresses_it_fills() {
        let block = |addr: u32, number: u32| {
            let mut b = vec![0u8; 512];
            for (i, v) in
                [0x0a32_4655u32, 0x9e5d_5157, 0x2000, addr, 256, number, 3, 0xe48b_ff56].into_iter().enumerate()
            {
                b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            b[508..].copy_from_slice(&0x0ab1_6f30u32.to_le_bytes());
            b
        };
        let b = [block(0x1000_0000, 0), block(0x1000_0100, 1), block(0x1000_1000, 2)].concat();
        let o = check("uf2", "blink.uf2", &b);
        assert_eq!(o.lead, ["Raspberry Pi RP2040", "768 B in 3 blocks"]);
        assert_eq!(o.get("addresses"), Some("0x10000000 – 0x100010ff"));
        let Some(crate::schema::Body::Table { rows, .. }) = &o.body else { panic!("no table") };
        assert_eq!(rows[0], ["Raspberry Pi RP2040", "0x10000000", "0x100001ff", "512 B"]);
        assert!(o.notes.is_empty());
        assert!(
            read("uf2", &Src::mem(&b[..1024])).unwrap().notes[0]
                .starts_with("the image for Raspberry Pi RP2040 promises 3 blocks; the file holds 2")
        );
    }

    #[test]
    fn a_u_boot_image_says_what_it_boots_and_checks_its_sums() {
        let data = b"kernel bytes";
        let mut h = vec![0u8; 64];
        for (at, v) in [
            (0, 0x2705_1956u32),
            (8, 1_796_376_600),
            (12, data.len() as u32),
            (16, 0x8000),
            (20, 0x8040),
            (24, crc32(data)),
        ] {
            h[at..at + 4].copy_from_slice(&v.to_be_bytes());
        }
        h[28..32].copy_from_slice(&[5, 2, 2, 1]);
        h[32..43].copy_from_slice(b"Linux-6.1.0");
        let sum = crc32(&h);
        h[4..8].copy_from_slice(&sum.to_be_bytes());
        let b = [&h[..], data].concat();
        let o = check("uimage", "uImage", &b);
        assert_eq!(o.lead, ["Linux-6.1.0", "Linux kernel", "ARM"]);
        assert_eq!((o.get("compression"), o.get("load address")), (Some("gzip"), Some("0x00008000")));
        assert_eq!(o.get("integrity"), Some("header and data checksums match"));
        let mut bad = b.clone();
        bad[70] ^= 1;
        assert_eq!(
            read("uimage", &Src::mem(&bad)).unwrap().get("integrity"),
            Some("the header's checksum matches, the data's does not")
        );
    }

    #[test]
    fn an_android_boot_image_places_its_kernel_and_ram_disk() {
        let mut b = vec![0u8; 2048 * 3 + 100];
        b[..8].copy_from_slice(b"ANDROID!");
        let os = (13u32 << 25) | (23 << 4) | 6;
        for (at, v) in [(8, 2048u32), (12, 0x1000_8000), (16, 100), (20, 0x1100_0000), (36, 2048), (40, 0), (44, os)] {
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        b[64..79].copy_from_slice(b"console=ttyS0 r");
        b[4096..4098].copy_from_slice(&[0x1f, 0x8b]);
        let o = check("bootimg", "boot.img", &b);
        assert_eq!(o.lead, ["header version 0", "Android 13.0.0"]);
        assert_eq!((o.get("security patch"), o.get("command line")), (Some("2023-06"), Some("console=ttyS0 r")));
        assert_eq!((o.get("kernel"), o.get("RAM disk")), (Some("2.0 KB"), Some("100 B, gzip")));
        let Some(crate::schema::Body::Sections { sections }) = &o.body else { panic!("no sections") };
        assert_eq!(sections.iter().map(|s| s.offset).collect::<Vec<_>>(), [0, 2048, 4096]);
    }
}
