//! The `game` pack's formats: one registry line each, like the core
//! table's (`registry.rs`). An extension has one owner in the whole
//! registry; a format with none is named by its content alone.
//!
//! One block per reader module (`readers/src/game/<module>.rs`), in the
//! order the legend reads them.

#[allow(unused_imports)]
use crate::registry::{Family, Format, f};

/// One line of this pack: `Family::Game`, typed as plain bytes.
const fn g(id: &'static str, label: &'static str, exts: &'static [&'static str]) -> Format {
    f(id, Family::Game, "application/octet-stream", label, exts)
}

pub const FORMATS: &[Format] = &[
    // ==== rom: cartridge ROMs ====
    // A ROM whose system only its content can say (an MSX `AB` header…).
    g("rom", "ROM image", &["rom"]),
    g("nes", "NES ROM", &["nes"]),
    g("unif", "NES ROM (UNIF)", &["unf", "unif"]),
    g("fds", "Famicom Disk System disk", &["fds"]),
    g("snes", "SNES ROM", &["sfc", "smc", "swc", "fig"]),
    g("gb", "Game Boy ROM", &["gb", "gbc", "sgb"]),
    g("gba", "Game Boy Advance ROM", &["gba", "agb"]),
    g("nds", "Nintendo DS ROM", &["nds", "dsi", "srl"]),
    g("n3ds", "Nintendo 3DS cartridge image", &["cci"]).sharing(&["3ds"]),
    g("ncch", "Nintendo 3DS content (NCCH)", &["cxi", "cfa"]),
    g("cia", "Nintendo 3DS title (CIA)", &["cia"]),
    g("n64", "Nintendo 64 ROM", &["n64", "z64", "v64"]),
    g("vboy", "Virtual Boy ROM", &["vboy"]).sharing(&["vb"]),
    g("pokemini", "Pokémon Mini ROM", &["min"]),
    g("sms", "Sega Master System ROM", &["sms", "sg"]),
    g("gg", "Sega Game Gear ROM", &["gg"]),
    g("genesis", "Sega Mega Drive / Genesis ROM", &["gen", "smd"]).sharing(&["md", "bin"]),
    g("32x", "Sega 32X ROM", &["32x"]),
    g("pce", "PC Engine / TurboGrafx-16 ROM", &["pce", "sgx"]),
    g("neogeo", "Neo Geo ROM (NEO)", &[]).sharing(&["neo"]),
    g("ngp", "Neo Geo Pocket ROM", &["ngp", "npc"]).sharing(&["ngc"]),
    g("wonderswan", "WonderSwan ROM", &["ws", "wsc"]),
    g("a26", "Atari 2600 ROM", &["a26"]),
    g("a52", "Atari 5200 ROM", &["a52"]),
    g("a78", "Atari 7800 ROM", &["a78"]),
    g("lynx", "Atari Lynx ROM", &["lnx"]),
    g("jaguar", "Atari Jaguar ROM", &["j64", "jag"]),
    g("coleco", "ColecoVision ROM", &["col"]),
    g("intv", "Intellivision ROM", &["int", "itv"]),
    g("vectrex", "Vectrex ROM", &["vec"]),
    g("o2", "Odyssey² ROM", &["o2"]),
    g("chf", "Fairchild Channel F ROM", &["chf"]),
    g("msx-rom", "MSX ROM", &["mx1", "mx2"]).sharing(&["rom"]),
    g("arduboy", "Arduboy game package", &["arduboy"]).kind_of("zip"),
    g("chip8", "CHIP-8 program", &["ch8"]),
    // ==== rom: end ====
    //
    //
    //
    // ==== console: discs, console packages and saves, fantasy consoles ====
    g("gamecube", "GameCube disc", &["gcm"]).sharing(&["iso"]),
    g("wii", "Wii disc", &[]).sharing(&["iso"]),
    g("wbfs", "Wii WBFS disc", &["wbfs"]),
    g("rvz", "GameCube / Wii disc (RVZ, WIA)", &["rvz", "wia"]),
    g("gc-ciso", "GameCube / Wii disc (CISO)", &["ciso"]),
    g("gcz", "Dolphin GCZ disc", &["gcz"]),
    g("wii-wad", "Wii WAD package", &[]).sharing(&["wad"]),
    g("dol", "GameCube / Wii executable (DOL)", &["dol"]),
    g("rel", "GameCube / Wii module", &["rel"]),
    g("gci", "GameCube save", &["gci"]),
    g("nro", "Switch homebrew (NRO)", &["nro"]),
    g("nso", "Switch executable (NSO)", &["nso"]),
    g("nsp", "Switch package (NSP)", &["nsp"]),
    g("xci", "Switch game card", &["xci"]),
    g("nca", "Switch content archive", &["nca"]),
    g("segacd", "Sega CD disc", &[]).sharing(&["iso", "bin"]),
    g("saturn", "Sega Saturn disc", &[]).sharing(&["iso", "bin"]),
    g("dreamcast", "Dreamcast disc", &[]).sharing(&["iso", "bin"]),
    g("gdi", "Dreamcast GD-ROM index", &["gdi"]).text(),
    g("cdi", "DiscJuggler image", &["cdi"]),
    g("chd", "MAME compressed disc", &["chd"]),
    g("psx-exe", "PlayStation executable", &["psx"]).sharing(&["exe"]),
    g("ps1-memcard", "PlayStation memory card", &["mcd", "gme", "vmp"]).sharing(&["mcr", "mem"]),
    g("ps2-save", "PlayStation 2 save", &["psu", "cbs"]).sharing(&["max"]),
    g("pbp", "PSP package (PBP)", &["pbp"]),
    g("sfo", "PlayStation parameters (SFO)", &["sfo"]),
    g("cso", "Compressed PSP disc (CSO)", &["cso"]),
    g("ps-pkg", "PlayStation package", &[]).sharing(&["pkg"]),
    g("self", "PlayStation signed executable", &["self", "sprx"]),
    g("xbe", "Xbox executable", &["xbe"]),
    g("stfs", "Xbox 360 package", &[]).sharing(&["bin"]),
    g("pico8", "PICO-8 cartridge", &["p8"]).text(),
    g("pico8-png", "PICO-8 cartridge (PNG)", &[]).sharing(&["png"]),
    // ==== console: end ====
    //
    //
    //
    // ==== retro: home computer tapes, disks and snapshots ====
    // One name, several systems: the content says ZX Spectrum, C64,
    // Oric or Jupiter Ace.
    g("tap", "Tape image", &[]).sharing(&["tap"]),
    g("tzx", "TZX tape", &["tzx", "cdt"]),
    // ZX Spectrum's, or an Amstrad CPC's by its header.
    g("sna", "Snapshot", &["sna"]),
    g("z80", "Z80 snapshot", &["z80"]),
    g("szx", "SZX snapshot", &["szx"]),
    g("zx-scr", "ZX Spectrum screen", &[]).sharing(&["scr"]),
    g("zx81", "ZX81 program", &["81"]).sharing(&["p"]),
    // A C64's, or an Atari ST's by its GEMDOS header.
    g("prg", "Commodore program", &["prg"]),
    g("cbm-disk", "Commodore disk", &["d64", "d71", "d81"]),
    g("t64", "C64 tape archive", &["t64"]),
    g("c64-crt", "C64 cartridge", &[]).sharing(&["crt"]),
    g("g64", "C64 GCR disk", &["g64"]),
    g("koala", "Koala picture (C64)", &["koa", "kla"]),
    g("doodle", "Doodle picture (C64)", &["dd"]).sharing(&["ddl"]),
    g("adf", "Amiga disk image", &["adf"]),
    g("amiga-hunk", "Amiga executable", &[]).sharing(&["exe"]),
    // Amstrad CPC's, or a FAT12 floppy (MSX), by its content.
    g("dsk", "Disk image", &["dsk"]),
    // ==== retro: end ====
    //
    //
    //
    // ==== gamedata: game archives and engine data ====
    g("doom-wad", "Doom WAD", &["wad"]),
    // Quake's `PACK`; an Unreal pak or a Chromium resource pack under
    // the same name is told by its content.
    g("pak", "PAK archive", &["pak"]),
    g("unreal-pak", "Unreal Engine pak", &[]).sharing(&["pak"]),
    g("pk4", "Doom 3 PK4 archive", &["pk4"]).kind_of("zip"),
    g("love", "LÖVE game", &["love"]).kind_of("zip"),
    g("grp", "Build engine GRP", &["grp"]),
    g("rff", "Blood RFF archive", &["rff"]),
    g("vpk", "Valve VPK archive", &["vpk"]),
    g("gcf", "Steam GCF cache", &["gcf"]),
    g("bsp", "BSP map", &["bsp"]),
    g("dem", "Game demo", &["dem"]),
    g("game-model", "Quake / Half-Life / Source model", &[]).sharing(&["mdl"]),
    g("md2", "Quake II model", &["md2"]),
    g("md3", "Quake III model", &["md3"]),
    g("mpq", "Blizzard MPQ archive", &["mpq", "scx", "sc2map", "sc2replay"]),
    g("w3x", "Warcraft III map", &["w3x", "w3m"]),
    g("w3g", "Warcraft III replay", &["w3g"]),
    g("esp", "Bethesda plugin", &["esp", "esm", "esl"]),
    g("bsa", "Bethesda BSA archive", &["bsa"]),
    g("ba2", "Bethesda BA2 archive", &["ba2"]),
    g("bethesda-save", "Bethesda save game", &["ess", "fos"]),
    g("gta-img", "GTA IMG archive", &[]).sharing(&["img"]),
    g("rpf", "RAGE RPF archive", &["rpf"]),
    g("unreal-package", "Unreal package", &["uasset", "umap", "upk"]),
    g("unity-bundle", "Unity asset bundle", &["unity3d"]),
    g("unity-assets", "Unity serialized assets", &["assets"]),
    g("unitypackage", "Unity package", &[]).sharing(&["unitypackage"]).kind_of("gzip"),
    g("godot-pck", "Godot PCK", &["pck"]),
    g("rgssad", "RPG Maker archive", &["rgssad", "rgss2a", "rgss3a"]),
    g("rpa", "Ren'Py archive", &["rpa"]),
    g("gamemaker", "GameMaker data", &["win"]),
    // ==== gamedata: end ====
    //
    //
    //
    // ==== saves: saves, worlds and patches ====
    g("nbt", "Minecraft NBT data", &["nbt", "mcstructure"]),
    g("mc-level", "Minecraft world data", &[]).sharing(&["dat"]),
    g("mc-servers", "Minecraft server list", &[]).sharing(&["dat"]),
    g("mc-player", "Minecraft player data", &[]).sharing(&["dat"]),
    g("mc-schematic", "Minecraft schematic", &["schematic", "schem"]).kind_of("gzip"),
    g("mc-litematic", "Litematica schematic", &["litematic"]).kind_of("gzip"),
    g("mc-region", "Minecraft region", &["mca"]),
    g("mc-world", "Minecraft Bedrock world", &["mcworld", "mctemplate"]).kind_of("zip"),
    g("mc-pack", "Minecraft Bedrock pack", &["mcpack", "mcaddon"]).kind_of("zip"),
    g("nbs", "Note Block Studio song", &["nbs"]),
    g("d2s", "Diablo II character", &["d2s"]),
    g("dbpf", "Maxis package (DBPF)", &["package"]),
    g("openttd-save", "OpenTTD savegame", &[]).sharing(&["sav", "scn"]),
    g("terraria-world", "Terraria world", &["wld"]),
    g("pokemon-gen3-save", "Pokémon save (generation 3)", &[]).sharing(&["sav"]),
    g("ips", "IPS patch", &["ips"]),
    g("bps", "BPS patch", &["bps"]),
    g("ups", "UPS patch", &["ups"]),
    g("ppf", "PPF disc patch", &["ppf"]),
    g("aps", "APS patch", &["aps"]),
    g("vcdiff", "VCDIFF / xdelta patch", &["vcdiff", "xdelta", "xdelta3"]),
    g("cht", "Cheat list", &["cht"]).text(),
    // ==== saves: end ====
    //
    //
    //
    // ==== board: board games, interactive fiction, tile maps ====
    g("pgn", "Chess games (PGN)", &["pgn"]).text(),
    g("fen", "Chess position", &["fen", "epd"]).text(),
    g("sgf", "Game record (SGF)", &["sgf"]).text(),
    g("pbn", "Bridge deals (PBN)", &["pbn"]).text(),
    g("zcode", "Z-machine story", &["z1", "z2", "z3", "z4", "z5", "z6", "z7", "z8"]),
    g("blorb", "Blorb package", &["blorb", "blb", "zblorb", "zlb", "gblorb"]).sharing(&["glb"]),
    g("glulx", "Glulx story", &["ulx"]),
    g("tads", "TADS game", &["gam", "t3"]),
    g("tiled-map", "Tiled map", &["tmj"]).sharing(&["tmx", "json"]).kind_of("json").text(),
    g("tiled-tileset", "Tiled tileset", &["tsj"]).sharing(&["tsx", "json"]).kind_of("json").text(),
    g("ldtk", "LDtk project", &["ldtk"]).kind_of("json").text(),
    // ==== board: end ====
];

/// Whole file names that are a format of this pack: lowercase,
/// `(name, format id)`.
pub const NAMES: &[(&str, &str)] = &[
    // ==== rom ====
    //
    //
    //
    // ==== console ====
    //
    //
    //
    // ==== retro ====
    //
    //
    //
    // ==== gamedata ====
    ("game.unx", "gamemaker"),
    ("game.ios", "gamemaker"),
    ("game.droid", "gamemaker"),
    ("globalgamemanagers", "unity-assets"),
    //
    //
    //
    // ==== saves ====
    ("level.dat", "mc-level"),
    ("level.dat_old", "mc-level"),
    ("servers.dat", "mc-servers"),
    //
    //
    //
    // ==== board ====
];
