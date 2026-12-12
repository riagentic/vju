//! Blizzard's files: MPQ archives (and the maps that are one),
//! Warcraft III replays.

use super::{clock, cstr, facts_only, lead, u32at};
use crate::game::{Members, Src, get, le, valid};
use crate::schema::Doc;
use crate::util;

/// The table MPQ's hash and cipher are made of.
fn crypt_table() -> Vec<u32> {
    let (mut table, mut seed) = (vec![0u32; 0x500], 0x0010_0001u32);
    for i in 0..0x100 {
        for j in 0..5 {
            seed = (seed * 125 + 3) % 0x2a_aaab;
            let hi = (seed & 0xffff) << 16;
            seed = (seed * 125 + 3) % 0x2a_aaab;
            table[i + j * 0x100] = hi | (seed & 0xffff);
        }
    }
    table
}

/// MPQ's hash of a name (upper-cased), of kind `kind`: 0 the table
/// slot, 1 and 2 the name's two checks, 3 a cipher key.
fn hash(table: &[u32], name: &str, kind: u32) -> u32 {
    let (mut a, mut b) = (0x7fed_7fedu32, 0xeeee_eeeeu32);
    for c in name.bytes().map(|c| u32::from(c.to_ascii_uppercase())) {
        a = table[(kind << 8) as usize + c as usize] ^ a.wrapping_add(b);
        b = c.wrapping_add(a).wrapping_add(b).wrapping_add(b << 5).wrapping_add(3);
    }
    a
}

/// A table of 32-bit words deciphered with `key`.
fn decrypt(table: &[u32], raw: &[u8], mut key: u32) -> Vec<u32> {
    let mut seed = 0xeeee_eeeeu32;
    raw.as_chunks::<4>()
        .0
        .iter()
        .map(|c| {
            seed = seed.wrapping_add(table[0x400 + (key & 0xff) as usize]);
            let v = u32::from_le_bytes([c[0], c[1], c[2], c[3]]) ^ key.wrapping_add(seed);
            key = ((!key) << 21).wrapping_add(0x1111_1111) | (key >> 11);
            seed = v.wrapping_add(seed).wrapping_add(seed << 5).wrapping_add(3);
            v
        })
        .collect()
}

/// The most table entries read (a hash or block table of 16-byte ones).
const TABLE_CAP: u32 = 1 << 20;
/// The most of a `(listfile)` read.
const LIST_CAP: u32 = 8 << 20;

/// An MPQ archive's tables, deciphered.
struct Mpq<'a> {
    src: &'a Src<'a>,
    /// Where the archive starts in the file.
    base: u64,
    shift: u32,
    crypt: Vec<u32>,
    hashes: Vec<u32>,
    blocks: Vec<u32>,
}

impl Mpq<'_> {
    /// The block (offset, packed, size, flags) of the file `name`.
    fn find(&self, name: &str) -> Option<(u32, u32, u32, u32)> {
        let n = self.hashes.len() / 4;
        let (slot, a, b) = (hash(&self.crypt, name, 0), hash(&self.crypt, name, 1), hash(&self.crypt, name, 2));
        for step in 0..n {
            let e = &self.hashes[(slot as usize + step) % n * 4..][..4];
            match e[3] {
                0xffff_ffff => return None,
                block if e[0] == a && e[1] == b => {
                    let k = self.blocks.get(block as usize * 4..block as usize * 4 + 4)?;
                    return (k[3] & 0x8000_0000 != 0).then_some((k[0], k[1], k[2], k[3]));
                }
                _ => {}
            }
        }
        None
    }

    /// A file's bytes when it is stored plain or deflated: not
    /// enciphered, not imploded, at most [`LIST_CAP`].
    fn file(&self, name: &str) -> Option<Vec<u8>> {
        let (at, packed, size, flags) = self.find(name)?;
        if flags & 0x0001_0100 != 0 || size > LIST_CAP || packed > LIST_CAP {
            return None;
        }
        let raw = self.src.at(self.base + u64::from(at), packed as usize)?;
        let compressed = flags & 0x200 != 0;
        // One piece of at most `want` bytes: as it is, or a method byte and its stream.
        let piece = |raw: &[u8], want: usize| -> Option<Vec<u8>> {
            if !compressed || raw.len() >= want {
                return Some(raw.to_vec());
            }
            use std::io::Read as _;
            let mut out = Vec::new();
            let body = raw.strip_prefix(&[2])?; // zlib alone
            flate2::read::ZlibDecoder::new(body).take(want as u64).read_to_end(&mut out).ok()?;
            Some(out)
        };
        if flags & 0x0100_0000 != 0 || !compressed {
            return piece(&raw, size as usize);
        }
        let sector = 512usize.checked_shl(self.shift).filter(|s| *s <= 1 << 24)?;
        let n = (size as usize).div_ceil(sector);
        let mut out = Vec::new();
        for i in 0..n {
            let (from, to) = (u32at(&raw, i * 4)? as usize, u32at(&raw, i * 4 + 4)? as usize);
            out.extend(piece(raw.get(from..to)?, sector.min(size as usize - i * sector))?);
        }
        Some(out)
    }
}

/// The MPQ whose header (`MPQ\x1a`, or the `MPQ\x1b` user data before
/// it) is at `at`: its facts on `doc`, and its files listed when its
/// `(listfile)` can be read.
fn archive(src: &Src, at: u64, mut doc: Doc) -> Option<(Doc, Option<Members>)> {
    let mut base = at;
    let mut h = src.at(base, 16)?;
    if h.starts_with(b"MPQ\x1b") {
        doc = doc.meta("user data", format!("{} before the archive", util::size(le(&h, 4, 4)?)));
        base += le(&h, 8, 4)?;
        h = src.at(base, 16)?;
    }
    if !h.starts_with(b"MPQ\x1a") {
        return None;
    }
    let header_len = le(&h, 4, 4)?.clamp(32, 208);
    let h = src.at(base, header_len.min(src.size - base) as usize)?;
    let v = |at| u32at(&h, at);
    let (version, shift) = (le(&h, 12, 2)?, le(&h, 14, 2)? as u32);
    let (hash_at, block_at, hash_n, block_n) = (v(16)?, v(20)?, v(24)?, v(28)?);
    let size = if version >= 2 { le(&h, 44, 8).filter(|s| *s != 0) } else { None }.unwrap_or(v(8)?.into());
    doc = doc
        .meta(
            "format version",
            format!(
                "{} ({})",
                version + 1,
                ["original", "Burning Crusade", "Cataclysm beta", "Cataclysm"]
                    .get(version as usize)
                    .unwrap_or(&"unknown")
            ),
        )
        .meta("archive size", util::size(size))
        .meta("sector size", util::size(512u64.checked_shl(shift).unwrap_or(0)))
        .meta("hash table", format!("{hash_n} slots"))
        .meta("block table", format!("{block_n} files at most"));
    if version >= 2 && (le(&h, 52, 8).unwrap_or(0) != 0 || le(&h, 60, 8).unwrap_or(0) != 0) {
        doc = doc.meta("extended tables", "HET and BET");
    }
    // The classic tables, when they are in 32-bit reach and whole.
    let mpq = (|| {
        if hash_n == 0 || hash_n > TABLE_CAP || block_n > TABLE_CAP || !hash_n.is_power_of_two() {
            return None;
        }
        let hi = |at| if version >= 1 { le(&h, at, 2).unwrap_or(0) << 32 } else { 0 };
        let crypt = crypt_table();
        let raw = src.at(base + (hi(40) | u64::from(hash_at)), hash_n as usize * 16)?;
        let hashes = decrypt(&crypt, &raw, hash(&crypt, "(hash table)", 3));
        let raw = src.at(base + (hi(42) | u64::from(block_at)), block_n as usize * 16)?;
        let blocks = decrypt(&crypt, &raw, hash(&crypt, "(block table)", 3));
        Some(Mpq { src, base, shift, crypt, hashes, blocks })
    })();
    let Some(mpq) = mpq else {
        return Some((doc.note("its hash and block tables are compressed or out of reach: no file is named"), None));
    };
    let files = mpq.blocks.as_chunks::<4>().0.iter().filter(|b| b[3] & 0x8000_0000 != 0).count();
    doc = doc.meta("files", files.to_string());
    let Some(list) = mpq.file("(listfile)") else {
        let why = if mpq.find("(listfile)").is_some() {
            "its (listfile) is enciphered or packed in a way this reader does not open: the files are counted, not named"
        } else {
            "it carries no (listfile): an MPQ keeps only hashes of names, so the files are counted, not named"
        };
        return Some((doc.note(why), None));
    };
    let mut m = Members::default();
    for name in String::from_utf8_lossy(&list).split(['\r', '\n', ';']).filter(|n| !n.is_empty()) {
        match mpq.find(name) {
            Some((_, packed, size, flags)) => m.push(name, size.into(), packed.into(), method(flags)),
            None => m.push(name, 0, 0, "named, not in the archive"),
        }
    }
    Some((doc, Some(m)))
}

/// How a block's flags say it is stored.
fn method(flags: u32) -> &'static str {
    match (flags & 0x1_0000 != 0, flags & 0x300) {
        (true, 0) => "enciphered",
        (true, _) => "packed, enciphered",
        (false, 0) => "stored",
        (false, 0x100) => "imploded",
        _ => "packed",
    }
}

/// `doc` with the archive's listing, or its facts alone.
fn shown(doc: Doc, files: Option<Members>, facts: &[&str]) -> Doc {
    match files {
        Some(m) => {
            let n = util::counted(m.count, "file", "files");
            let mut all = facts.to_vec();
            all.push(&n);
            let doc = lead(doc, &all);
            // The table's own count is said above; the listing says the names'.
            let mut doc = m.listed(doc, ("named file", "named files"));
            doc.meta.retain(|m| m.k != "named files");
            doc
        }
        None => facts_only(lead(doc, facts)),
    }
}

/// A Blizzard MPQ archive.
pub fn mpq(src: &Src) -> Option<Doc> {
    let (doc, files) = archive(src, 0, src.doc("mpq"))?;
    let version = doc.meta.iter().find(|m| m.k == "format version").map(|m| format!("version {}", &m.v[..1]))?;
    Some(shown(doc, files, &[&version]))
}

/// A Warcraft III map: its own header, then the MPQ that holds it.
pub fn w3x(src: &Src) -> Option<Doc> {
    let h = src.head.strip_prefix(b"HM3W")?;
    let name_end = 4 + h.get(4..)?.iter().position(|c| *c == 0)?;
    let name = cstr(&h[4..name_end]);
    let (flags, players) = (u32at(h, name_end + 1)?, u32at(h, name_end + 5)?);
    const FLAGS: &[(u32, &str)] = &[
        (0x1, "minimap hidden in preview"),
        (0x4, "melee map"),
        (0x20, "fixed player settings"),
        (0x40, "custom forces"),
        (0x80, "custom tech tree"),
        (0x100, "custom abilities"),
        (0x200, "custom upgrades"),
    ];
    let said: Vec<&str> = FLAGS.iter().filter(|(bit, _)| flags & bit != 0).map(|(_, s)| *s).collect();
    let mut doc = src.doc("w3x").meta("name", name.clone()).meta("players", players.to_string());
    doc = doc.meta("flags", format!("0x{flags:04x}{}{}", if said.is_empty() { "" } else { ": " }, said.join(", ")));
    if name.starts_with("TRIGSTR_") {
        doc = doc.note("the name is a key into the map's own string table");
    }
    let facts = [name.as_str(), &util::counted(players as usize, "player", "players")];
    match archive(src, 512, doc.clone()) {
        Some((doc, files)) => Some(shown(doc, files, &facts)),
        None => Some(facts_only(lead(doc.note("no MPQ archive follows the 512-byte map header"), &facts))),
    }
}

/// A Warcraft III replay: its header, checksum verified.
pub fn w3g(src: &Src) -> Option<Doc> {
    let h = &src.head;
    if !h.starts_with(b"Warcraft III recorded game\x1a\0") {
        return None;
    }
    let v = |at| u32at(h, at);
    let (first, packed, kind, size, blocks) = (v(0x1c)?, v(0x20)?, v(0x24)?, v(0x28)?, v(0x2c)?);
    let (game, version, build, flags, ms, crc_at) = match kind {
        0 => ("Warcraft III (to 1.06)".to_string(), le(h, 0x32, 2)?, le(h, 0x34, 2)?, le(h, 0x36, 2)?, v(0x38)?, 0x3c),
        1 => {
            let mut tag = get(h, 0x30, 4)?.to_vec();
            tag.reverse();
            let game = match &tag[..] {
                b"WAR3" => "Reign of Chaos".to_string(),
                b"W3XP" => "The Frozen Throne".to_string(),
                other => crate::game::ascii(other),
            };
            (game, v(0x34)?.into(), le(h, 0x38, 2)?, le(h, 0x3a, 2)?, v(0x3c)?, 0x40)
        }
        _ => return None,
    };
    // The header's CRC-32 is taken with its own field zeroed.
    let mut head = get(h, 0, crc_at + 4)?.to_vec();
    head[crc_at..].fill(0);
    let mut crc = flate2::Crc::new();
    crc.update(&head);
    let said = v(crc_at)?;
    let time = clock(u64::from(ms) / 1000);
    let version = if kind == 1 { format!("1.{version}") } else { version.to_string() };
    let doc = src
        .doc("w3g")
        .meta("game", game.clone())
        .meta("version", format!("{version} (build {build})"))
        .meta("players", if flags & 0x8000 != 0 { "multiplayer" } else { "single player" })
        .meta("length", time.clone())
        .meta("data", format!("{blocks} blocks, {} packed to {}", util::size(size.into()), util::size(packed.into())))
        .meta("first block", format!("at offset {first}"))
        .meta("header checksum", format!("{said:08x} ({})", valid(crc.sum() == said)));
    Some(facts_only(lead(doc, &[&game, &format!("version {version}"), &time])))
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::testkit::*;
    use super::*;

    /// `words` enciphered with `key`: the cipher is its own check here.
    fn encrypt(table: &[u32], words: &[u32], mut key: u32) -> Vec<u8> {
        let mut seed = 0xeeee_eeeeu32;
        words
            .iter()
            .flat_map(|v| {
                seed = seed.wrapping_add(table[0x400 + (key & 0xff) as usize]);
                let c = v ^ key.wrapping_add(seed);
                key = ((!key) << 21).wrapping_add(0x1111_1111) | (key >> 11);
                seed = v.wrapping_add(seed).wrapping_add(seed << 5).wrapping_add(3);
                c.to_le_bytes()
            })
            .collect()
    }

    /// An MPQ of `files` (name, bytes, deflated?), with its `(listfile)`.
    pub fn sample(files: &[(&str, &[u8], bool)], listfile: bool) -> Vec<u8> {
        use std::io::Write as _;
        let t = crypt_table();
        let list: Vec<u8> = files.iter().flat_map(|f| format!("{}\r\n", f.0).into_bytes()).collect();
        let mut all: Vec<(&str, &[u8], bool)> = files.to_vec();
        if listfile {
            all.push(("(listfile)", &list, true));
        }
        let (mut b, mut blocks, mut hashes) = (vec![0u8; 32], Vec::new(), vec![0xffff_ffffu32; 8 * 4]);
        for (i, (name, body, packed)) in all.iter().enumerate() {
            let at = b.len() as u32;
            let flags = if *packed {
                let mut z = flate2::write::ZlibEncoder::new(vec![2u8], flate2::Compression::default());
                z.write_all(body).unwrap();
                // As the game's own tools do: a stream that saves nothing
                // is dropped, the bytes kept as they are.
                let z = z.finish().unwrap();
                b.extend(if z.len() < body.len() { &z[..] } else { body });
                0x8100_0200u32 // exists, one unit, compressed
            } else {
                b.extend_from_slice(body);
                0x8100_0000
            };
            blocks.extend([at, b.len() as u32 - at, body.len() as u32, flags]);
            let mut slot = hash(&t, name, 0) as usize % 8;
            while hashes[slot * 4 + 3] != 0xffff_ffff {
                slot = (slot + 1) % 8;
            }
            hashes[slot * 4..slot * 4 + 4].copy_from_slice(&[hash(&t, name, 1), hash(&t, name, 2), 0, i as u32]);
        }
        let (hash_at, n) = (b.len() as u32, all.len() as u32);
        b.extend(encrypt(&t, &hashes, hash(&t, "(hash table)", 3)));
        let block_at = b.len() as u32;
        b.extend(encrypt(&t, &blocks, hash(&t, "(block table)", 3)));
        let size = b.len() as u32;
        let mut h = b"MPQ\x1a".to_vec();
        h.extend(u32s(&[32, size]));
        h.extend([0, 0, 3, 0]);
        h.extend(u32s(&[hash_at, block_at, 8, n]));
        b[..32].copy_from_slice(&h);
        b
    }

    /// The published keys of the two tables: the hash is MPQ's own.
    #[test]
    fn the_mpq_hash_gives_the_known_table_keys() {
        let t = crypt_table();
        assert_eq!(hash(&t, "(hash table)", 3), 0xc3af_3770);
        assert_eq!(hash(&t, "(block table)", 3), 0xec83_b3a3);
        assert_eq!(hash(&t, "arr\\units.dat", 0), hash(&t, "ARR\\UNITS.DAT", 0));
        let words = [1, 2, 0xdead_beef];
        assert_eq!(decrypt(&t, &encrypt(&t, &words, 99), 99), words);
    }

    #[test]
    fn an_mpq_lists_its_files_from_its_listfile() {
        let b = sample(&[("war3map.j", b"function main", false), ("units\\a.mdx", &[5; 400], true)], true);
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "mpq");
        assert_eq!(doc.summary, "Blizzard MPQ archive · version 1 · 2 files");
        assert_eq!(meta(&doc, "files"), "3");
        assert_eq!(meta(&doc, "sector size"), "4.0 KB");
        let crate::schema::Body::Archive { entries, .. } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(
            (entries[0].name.as_str(), entries[0].size, entries[0].method.as_str()),
            ("war3map.j", 13, "stored")
        );
        assert_eq!((entries[1].size, entries[1].method.as_str()), (400, "packed"));
        assert!(entries[1].packed < 400);
        // Without a listfile the files are counted and the reason said.
        let (_, doc) = view("b.mpq", &sample(&[("a", b"x", false)], false));
        assert_eq!(meta(&doc, "files"), "1");
        assert!(doc.notes[0].contains("no (listfile)"), "{:?}", doc.notes);
        cuts("a.mpq", &b);
    }

    #[test]
    fn a_warcraft_map_says_its_name_and_lists_its_archive() {
        let mut b = b"HM3W\0\0\0\0Lost Temple\0".to_vec();
        b.extend(u32s(&[0x44, 4]));
        b.resize(512, 0);
        b.extend(sample(&[("war3map.w3i", b"info", false)], true));
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "w3x");
        assert_eq!(doc.summary, "Warcraft III map · Lost Temple · 4 players · 1 file");
        assert_eq!(meta(&doc, "flags"), "0x0044: melee map, custom forces");
        assert_eq!(names(&doc), ["war3map.w3i"]);
        cuts("a.w3x", &b);
    }

    #[test]
    fn a_replay_says_its_version_and_length_and_checks_its_header() {
        let mut b = b"Warcraft III recorded game\x1a\0".to_vec();
        b.extend(u32s(&[0x44, 9000, 1, 20000, 3]));
        b.extend(b"PX3W");
        b.extend(u32s(&[26]));
        b.extend([0x5b, 0x17, 0x00, 0x80]);
        b.extend(u32s(&[754_000, 0]));
        let mut crc = flate2::Crc::new();
        crc.update(&b);
        let at = b.len() - 4;
        b[at..].copy_from_slice(&crc.sum().to_le_bytes());
        let (id, doc) = view("a.bin", &b);
        assert_eq!(id, "w3g");
        assert_eq!(doc.summary, "Warcraft III replay · The Frozen Throne · version 1.26 · 12:34");
        assert_eq!(meta(&doc, "version"), "1.26 (build 5979)");
        assert_eq!(meta(&doc, "players"), "multiplayer");
        assert!(meta(&doc, "header checksum").ends_with("(valid)"));
        b[0x3c] ^= 1;
        assert!(meta(&view("a.w3g", &b).1, "header checksum").ends_with("(invalid)"));
        cuts("a.w3g", &b);
    }
}
