//! The saves, worlds and patches a test builds, and what is said of them.

use crate::game::probe::{cuts, keep_png, pixels, said, view};
use std::io::Write;

fn crc32(b: &[u8]) -> u32 {
    !b.iter()
        .fold(!0u32, |c, x| (0..8).fold(c ^ u32::from(*x), |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())))
}

/// One named NBT tag (big-endian unless `le`).
struct N(bool);

impl N {
    fn n16(&self, v: u16) -> Vec<u8> {
        if self.0 { v.to_le_bytes().to_vec() } else { v.to_be_bytes().to_vec() }
    }
    fn n32(&self, v: i32) -> Vec<u8> {
        if self.0 { v.to_le_bytes().to_vec() } else { v.to_be_bytes().to_vec() }
    }
    fn n64(&self, v: i64) -> Vec<u8> {
        if self.0 { v.to_le_bytes().to_vec() } else { v.to_be_bytes().to_vec() }
    }
    fn tag(&self, kind: u8, name: &str, payload: &[u8]) -> Vec<u8> {
        [&[kind][..], &self.n16(name.len() as u16), name.as_bytes(), payload].concat()
    }
    fn str(&self, name: &str, v: &str) -> Vec<u8> {
        self.tag(8, name, &[&self.n16(v.len() as u16)[..], v.as_bytes()].concat())
    }
    fn short(&self, name: &str, v: u16) -> Vec<u8> {
        self.tag(2, name, &self.n16(v))
    }
    fn int(&self, name: &str, v: i32) -> Vec<u8> {
        self.tag(3, name, &self.n32(v))
    }
    fn long(&self, name: &str, v: i64) -> Vec<u8> {
        self.tag(4, name, &self.n64(v))
    }
    fn bytes(&self, name: &str, v: &[u8]) -> Vec<u8> {
        self.tag(7, name, &[&self.n32(v.len() as i32)[..], v].concat())
    }
    fn compound(&self, name: &str, items: &[Vec<u8>]) -> Vec<u8> {
        self.tag(10, name, &[items.concat(), vec![0]].concat())
    }
}

fn gz(b: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(b).unwrap();
    z.finish().unwrap()
}

fn zlib(b: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(b).unwrap();
    z.finish().unwrap()
}

fn java_level() -> Vec<u8> {
    let n = N(false);
    gz(&n.compound(
        "",
        &[n.compound(
            "Data",
            &[
                n.str("LevelName", "Test World"),
                n.compound("Version", &[n.str("Name", "1.20.4")]),
                n.int("DataVersion", 3700),
                n.int("GameType", 1),
                n.long("RandomSeed", 42),
                n.long("LastPlayed", 1_700_000_000_000),
                n.int("SpawnX", 8),
                n.int("SpawnY", 64),
                n.int("SpawnZ", -8),
            ],
        )],
    ))
}

fn bedrock_level() -> Vec<u8> {
    let n = N(true);
    let body =
        n.compound("", &[n.str("LevelName", "Pocket"), n.int("GameType", 0), n.long("LastPlayed", 1_700_000_000)]);
    [&10u32.to_le_bytes()[..], &(body.len() as u32).to_le_bytes(), &body].concat()
}

fn schem() -> Vec<u8> {
    let n = N(false);
    gz(&n.compound(
        "Schematic",
        &[
            n.int("Version", 2),
            n.short("Width", 2),
            n.short("Height", 1),
            n.short("Length", 2),
            n.compound("Palette", &[n.int("minecraft:stone", 0), n.int("minecraft:air", 1)]),
            n.bytes("BlockData", &[0, 0, 1, 0]),
        ],
    ))
}

fn region() -> Vec<u8> {
    let n = N(false);
    let chunk = zlib(&n.compound("", &[n.int("DataVersion", 3700)]));
    let mut b = vec![0u8; 8192 + 4096];
    // Chunk (1, 0): sector 2, one sector long; saved in 2023.
    b[4..8].copy_from_slice(&[0, 0, 2, 1]);
    b[4096 + 4..4096 + 8].copy_from_slice(&1_700_000_000u32.to_be_bytes());
    // Chunk (0, 1) points past the file.
    b[32 * 4..32 * 4 + 4].copy_from_slice(&[0, 0, 9, 1]);
    b[8192..8196].copy_from_slice(&(chunk.len() as u32 + 1).to_be_bytes());
    b[8196] = 2;
    b[8197..8197 + chunk.len()].copy_from_slice(&chunk);
    b
}

fn nbs() -> Vec<u8> {
    let text = |s: &str| [&(s.len() as u32).to_le_bytes()[..], s.as_bytes()].concat();
    let mut b = [&0u16.to_le_bytes()[..], &[5, 16], &200u16.to_le_bytes(), &3u16.to_le_bytes()].concat();
    b.extend([text("My Song"), text("Me"), text(""), text("a test")].concat());
    b.extend(1000u16.to_le_bytes());
    b.extend([0, 0, 4]);
    b.extend(7u32.to_le_bytes());
    b.extend([0u8; 8]);
    b.extend(12u32.to_le_bytes());
    b.extend(3u32.to_le_bytes());
    b.extend([0u8; 16]);
    b
}

/// A beat number: seven bits a byte, the last one marked.
fn beat(mut v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let x = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(0x80 | x);
            return out;
        }
        out.push(x);
        v -= 1;
    }
}

fn ips() -> Vec<u8> {
    let mut b = b"PATCH".to_vec();
    b.extend([0, 0x12, 0x34, 0, 3, 1, 2, 3]);
    b.extend([0x01, 0, 0, 0, 0, 0x01, 0x00, 0xff]);
    b.extend(b"EOF");
    b
}

fn bps() -> Vec<u8> {
    let mut b = b"BPS1".to_vec();
    b.extend([beat(1000), beat(300), beat(4), b"meta".to_vec()].concat());
    // SourceRead of 300 bytes: (length - 1) << 2 | 0.
    b.extend(beat((300 - 1) << 2));
    b.extend(0x1111_1111u32.to_le_bytes());
    b.extend(0x2222_2222u32.to_le_bytes());
    let own = crc32(&b);
    b.extend(own.to_le_bytes());
    b
}

fn ups() -> Vec<u8> {
    let mut b = b"UPS1".to_vec();
    b.extend([beat(16), beat(16), beat(4), vec![0x55, 0xaa, 0]].concat());
    b.extend(0x1111_1111u32.to_le_bytes());
    b.extend(0x2222_2222u32.to_le_bytes());
    let own = crc32(&b);
    b.extend(own.to_le_bytes());
    b
}

fn ppf() -> Vec<u8> {
    let mut b = b"PPF30\x02".to_vec();
    b.extend(format!("{:<50}", "A test patch").bytes());
    b.extend([0, 0, 0, 0]);
    b.extend(0x9320u64.to_le_bytes());
    b.extend([2, 0xde, 0xad]);
    b
}

fn vcdiff() -> Vec<u8> {
    // No secondary compressor, an application header, one window of 5
    // target bytes with no source.
    let app = b"new.bin//old.bin//";
    let mut b = vec![0xd6, 0xc3, 0xc4, 0, 4, app.len() as u8];
    b.extend(app);
    b.extend([0, 9, 5, 0, 5, 1, 0, 1, 2, 3, 4, 5, 6]);
    b
}

fn d2s() -> Vec<u8> {
    let mut b = vec![0u8; 400];
    b[..4].copy_from_slice(&0xaa55_aa55u32.to_le_bytes());
    b[4..8].copy_from_slice(&96u32.to_le_bytes());
    b[8..12].copy_from_slice(&400u32.to_le_bytes());
    b[20..24].copy_from_slice(b"Vera");
    (b[36], b[40], b[43]) = (0x24, 1, 37);
    b[48..52].copy_from_slice(&1_700_000_000u32.to_le_bytes());
    b[169] = 0x82;
    let sum = b.iter().fold(0u32, |s, c| s.rotate_left(1).wrapping_add(u32::from(*c)));
    b[12..16].copy_from_slice(&sum.to_le_bytes());
    b
}

fn dbpf() -> Vec<u8> {
    let mut b = vec![0u8; 96];
    b[..4].copy_from_slice(b"DBPF");
    b[4..8].copy_from_slice(&1u32.to_le_bytes());
    b[8..12].copy_from_slice(&1u32.to_le_bytes());
    b[36..40].copy_from_slice(&3u32.to_le_bytes());
    b[40..44].copy_from_slice(&96u32.to_le_bytes());
    b[44..48].copy_from_slice(&60u32.to_le_bytes());
    for kind in [0x1c4a_276cu32, 0x1c4a_276c, 0xe86b_1eef] {
        b.extend(kind.to_le_bytes());
        b.extend([0u8; 16]);
    }
    b
}

fn terraria() -> Vec<u8> {
    let mut b = 279u32.to_le_bytes().to_vec();
    b.extend(b"relogic\x02");
    b.extend(1u32.to_le_bytes());
    b.extend(0u64.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(30u32.to_le_bytes());
    b.extend(b"\x05Terra\x02s7");
    b.extend([0u8; 8 + 16 + 4 + 16]);
    b.extend(1200u32.to_le_bytes());
    b.extend(4200u32.to_le_bytes());
    b
}

fn gen3() -> Vec<u8> {
    let mut b = vec![0xffu8; 0x2_0000];
    for s in 0..14usize {
        let sec = &mut b[s * 0x1000..(s + 1) * 0x1000];
        sec.fill(0);
        // Sections rotate: this slot starts at id 3.
        let id = (s + 3) % 14;
        if id == 0 {
            // "RED": the game's own letter set.
            sec[..4].copy_from_slice(&[0xcc, 0xbf, 0xbe, 0xff]);
            sec[0xa..0xc].copy_from_slice(&12345u16.to_le_bytes());
            sec[0xe..0x10].copy_from_slice(&12u16.to_le_bytes());
            (sec[0x10], sec[0x11]) = (34, 56);
            sec[0xac..0xb0].copy_from_slice(&1u32.to_le_bytes());
        }
        let covered = super::GEN3_SIZES[id];
        let sum = sec[..covered].as_chunks::<4>().0.iter().fold(0u32, |s, w| s.wrapping_add(u32::from_le_bytes(*w)));
        sec[0xff4..0xff6].copy_from_slice(&(id as u16).to_le_bytes());
        sec[0xff6..0xff8].copy_from_slice(&((sum >> 16).wrapping_add(sum) as u16).to_le_bytes());
        sec[0xff8..0xffc].copy_from_slice(&0x0801_2025u32.to_le_bytes());
        sec[0xffc..].copy_from_slice(&7u32.to_le_bytes());
    }
    b
}

fn world_zip() -> Vec<u8> {
    let manifest = br#"{"format_version": 2, "header": {"name": "Sky Pack", "version": [1, 2, 0], "uuid": "x"}}"#;
    crate::zip::tests::stored_members(&[
        ("levelname.txt", b"Sky Isles"),
        ("level.dat", &bedrock_level()),
        ("manifest.json", manifest),
    ])
}

const CHT: &[u8] = b"cheats = 2\n\ncheat0_desc = \"Infinite lives\"\ncheat0_code = \"7E0DBE:09\"\ncheat0_enable = true\ncheat1_desc = \"Moon jump\"\ncheat1_code = \"ABCD-1234\"\ncheat1_enable = false\n";

/// Every line of `lines` is in what is said of the file.
fn says(name: &str, bytes: &[u8], lines: &[&str]) {
    let out = said(name, bytes);
    for l in lines {
        assert!(out.contains(l), "{name}: no {l:?} in\n{out}");
    }
    cuts(name, bytes);
}

#[test]
fn a_world_says_its_name_version_and_mode() {
    says(
        "level.dat",
        &java_level(),
        &[
            "[mc-level -> mc-level] Minecraft world data · Test World · 1.20.4 · creative",
            "compression: gzip",
            "edition: Java",
            "seed: 42",
            "last played: 2023-11-14 22:13:20 UTC",
            "spawn: 8, 64, -8",
            "        RandomSeed = 42L",
        ],
    );
    // Under any name: the gzip's first bytes are an NBT compound.
    assert!(said("backup.gz", &java_level()).starts_with("[mc-level -> mc-level]"));
    says(
        "level.dat",
        &bedrock_level(),
        &[
            "Minecraft world data · Pocket · survival",
            "byte order: little-endian",
            "storage version: 10",
            "edition: Bedrock",
        ],
    );
    // A gzip of something else stays a gzip.
    assert_eq!(view("notes.gz", &gz(b"\x0a\x00\x03abc and more plain words")).0, "gzip");
}

#[test]
fn nbt_reads_as_a_tree_and_a_schematic_counts_its_blocks() {
    says(
        "house.schem",
        &schem(),
        &[
            "[mc-schematic -> mc-schematic] Minecraft schematic · 2 × 1 × 2",
            "kind: Sponge schematic version 2",
            "blocks: minecraft:stone × 3, minecraft:air × 1",
            "      BlockData = [4 bytes] 0, 0, 1, 0",
        ],
    );
    let n = N(false);
    let raw = n.compound("root", &[n.str("id", "minecraft:chest"), n.long("big", -5)]);
    says(
        "thing.nbt",
        &raw,
        &["[nbt -> nbt] Minecraft NBT data", "compression: none", "      id = minecraft:chest", "      big = -5L"],
    );
    // A tag that says a length past the file stops the tree, never the reader.
    let hostile = [&raw[..raw.len() - 1], &[9u8, 0, 1, b'x', 10, 0x7f, 0xff, 0xff, 0xff][..]].concat();
    assert!(said("thing.nbt", &hostile).contains("id = minecraft:chest"));
    let deep: Vec<u8> = (0..100_000).flat_map(|_| [10u8, 0, 0]).collect();
    _ = view("deep.nbt", &deep);
}

#[test]
fn a_region_draws_which_chunks_it_holds() {
    let b = region();
    says(
        "r.0.-1.mca",
        &b,
        &[
            "Minecraft region · 1 of 1024 chunks",
            "covers: blocks x 0 to 511, z -512 to -1",
            "broken chunks: 1",
            "compression: zlib × 1",
            "newest chunk: 2023-11-14 22:13:20 UTC",
            "data version: 3700",
            "image 384x384",
        ],
    );
    let (_, doc) = view("r.0.-1.mca", &b);
    keep_png(&doc, "region");
    let (w, _, px) = pixels(&doc);
    let at = |x: u32, z: u32| {
        let i = ((z * 12 + 6) * w + x * 12 + 6) as usize * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    // Chunk (1, 0) is saved, (0, 1) broken, the rest not generated.
    assert_eq!((at(1, 0), at(0, 1), at(0, 0), at(31, 31)), ([88, 172, 92], [214, 69, 65], [38, 38, 44], [38, 38, 44]));
}

#[test]
fn a_bedrock_world_archive_and_a_song_say_their_names() {
    says(
        "sky.mcworld",
        &world_zip(),
        &["[mc-world -> mc-world]", "Sky Isles", "edition: Bedrock", "pack name: Sky Pack", "    levelname.txt 9"],
    );
    // By its members, whatever its name.
    assert_eq!(view("sky.zip", &world_zip()).0, "mc-world");
    says(
        "song.nbs",
        &nbs(),
        &[
            "Note Block Studio song · My Song · 20.000 s",
            "format: OpenNBS version 5",
            "author: Me",
            "tempo: 10 ticks a second",
            "layers: 3",
            "blocks added: 12",
        ],
    );
}

#[test]
fn patches_list_their_records_and_verify_their_own_crc() {
    says(
        "a.ips",
        &ips(),
        &[
            "[ips -> ips] IPS patch · 2 records · 259 B",
            "fill records: 1",
            "patched file is at least: 64.2 KB",
            "    001234 | 3 | data",
            "    010000 | 256 | fill with FF",
        ],
    );
    assert_eq!(view("x.bin", &ips()).0, "ips");
    let mut cut = ips();
    cut.truncate(cut.len() - 3);
    assert!(said("a.ips", &cut).contains("no EOF mark"));
    let mut trunc = ips();
    trunc.extend([0, 0x80, 0]);
    assert!(said("a.ips", &trunc).contains("truncates to: 32.0 KB"));
    says(
        "a.bps",
        &bps(),
        &[
            "BPS patch · 1000 B → 300 B",
            "metadata: meta",
            "actions write: 300 B (the target size)",
            "source crc32: 11111111",
            "target crc32: 22222222",
            "(valid)",
            "    read source | 300 | ",
        ],
    );
    let mut bad = bps();
    bad[6] ^= 1;
    assert!(said("a.bps", &bad).contains("(invalid)"));
    says(
        "a.ups",
        &ups(),
        &["UPS patch · 16 B → 16 B", "hunks: 1", "bytes changed: 2 B", "(valid)", "    00000004 | 2"],
    );
    let mut bad = ups();
    bad[7] ^= 1;
    assert!(said("a.ups", &bad).contains("(invalid)"));
    says(
        "a.ppf",
        &ppf(),
        &[
            "PPF disc patch · version 3 · A test patch",
            "image type: BIN",
            "block check: none",
            "records: 1",
            "    00009320 | 2",
        ],
    );
    says(
        "a.xdelta",
        &vcdiff(),
        &[
            "[vcdiff -> vcdiff]",
            "version: 0 (RFC 3284)",
            "secondary compression: none",
            "target name: new.bin",
            "source name: old.bin",
            "1 window",
        ],
    );
}

#[test]
fn a_cheat_list_is_a_table() {
    says(
        "a.cht",
        CHT,
        &[
            "[cht -> cht] Cheat list · 2 cheats · 1 enabled",
            "written by: RetroArch",
            "    0 | Infinite lives | 7E0DBE:09 | yes",
            "    1 | Moon jump | ABCD-1234 | ",
        ],
    );
    assert_eq!(view("a.txt", CHT).0, "cht");
}

#[test]
fn saves_say_who_is_in_them_and_verify_their_checks() {
    says(
        "vera.d2s",
        &d2s(),
        &[
            "[d2s -> d2s] Diablo II character · Vera · level 37 Sorceress",
            "version: 96 (1.10 to 1.14)",
            "character: hardcore, expansion",
            "playing: nightmare, act 3",
            "size in header: 400 B (the file's)",
            "(valid)",
        ],
    );
    let mut bad = d2s();
    bad[300] = 1;
    assert!(said("vera.d2s", &bad).contains("(invalid)"));
    says(
        "a.package",
        &dbpf(),
        &[
            "[dbpf -> dbpf] Maxis package (DBPF) · version 1.1 · 3 resources",
            "resource types: 2",
            "    1C4A276C | 2",
            "    E86B1EEF | 1",
        ],
    );
    says(
        "a.sav",
        b"OTTX\x01\x2c\0\0rest of it, packed \xff\xfe",
        &["[openttd-save -> openttd-save]", "savegame version 300 · LZMA compression"],
    );
    says(
        "a.wld",
        &terraria(),
        &[
            "[terraria-world -> terraria-world] Terraria world · Terra · 4200 × 1200 tiles",
            "seed: s7",
            "world size: 4200 × 1200 tiles (small)",
        ],
    );
    says(
        "pkmn.sav",
        &gen3(),
        &[
            "[pokemon-gen3-save -> pokemon-gen3-save]",
            "FireRed or LeafGreen · RED · played 12:34:56",
            "trainer id: 12345",
            "save slot: A (save number 7)",
            "section checksums: 14 of 14 valid",
        ],
    );
    let mut bad = gen3();
    bad[0x20] ^= 1;
    assert!(said("pkmn.sav", &bad).contains("13 of 14 valid"));
}

/// Bedrock's network form: lengths and integers of variable length
/// (zigzag for the signed), strings behind a one-byte length.
#[test]
fn network_nbt_and_runs_of_documents_are_trees() {
    let state = |name: &str, facing: u8| {
        let mut d = vec![10, 0, 8, 4];
        d.extend(b"name");
        d.push(name.len() as u8);
        d.extend(name.as_bytes());
        // An int -3 (zigzag 5), a long 300 (zigzag 600: d8 04), three ints.
        d.extend([3, 6]);
        d.extend(b"facing");
        d.push(facing);
        d.extend([4, 4]);
        d.extend(b"tick");
        d.extend([0xd8, 0x04, 11, 3]);
        d.extend(b"pos");
        d.extend([6, 2, 4, 1, 0]);
        d
    };
    let one = state("minecraft:stone", 5);
    let out = said("state.nbt", &one);
    for want in [
        "[nbt -> nbt] Minecraft NBT data",
        "byte order: little-endian, lengths and integers of variable length (Bedrock's network form)",
        "name = minecraft:stone",
        "facing = -3",
        "tick = 300L",
        "pos = 3 × int",
        "[2] = -1",
    ] {
        assert!(out.contains(want), "no {want:?} in\n{out}");
    }
    cuts("state.nbt", &one);
    // Documents one after another: a list of them.
    let run = [one.clone(), state("minecraft:dirt", 2), state("minecraft:sand", 0)].concat();
    let out = said("states.nbt", &run);
    for want in ["documents: 3", "(root) = 3 × compound", "name = minecraft:sand", "facing = 1"] {
        assert!(out.contains(want), "no {want:?} in\n{out}");
    }
    cuts("states.nbt", &run);
    // An empty compound is a document; bytes that are none are shown as
    // bytes, not refused.
    assert!(said("empty.nbt", &[10, 0, 0]).contains("(root) = 0 entries"));
    let out = said("junk.nbt", &[0x90u8; 64]);
    assert!(out.contains("! no NBT document is in it: the bytes are shown"), "{out}");
    assert!(!out.contains("error"), "{out}");
}
