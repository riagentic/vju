//! The `bin` pack's formats: one registry line each, like the core
//! table's (`registry.rs`). An extension has one owner in the whole
//! registry; a format with none is named by its content alone — most of
//! these are: a firmware image or a crash dump is called `.bin`, `.img`
//! or `.dmp` like a thousand other things, and says what it is itself.

use crate::registry::{Family, Format, f};

const B: Family = Family::Bin;

pub const FORMATS: &[Format] = &[
    // ---- object files and libraries (readers/src/objfile.rs) ----
    f("staticlib", B, "application/x-archive", "Static library", &[]).sharing(&["a", "lib"]),
    f("coff", B, "application/x-coff", "COFF object", &[]).sharing(&["obj", "o"]),
    //
    // ---- what Git keeps under .git (readers/src/gitfmt.rs) ----
    // A loose object's name is its hash: it has no extension at all.
    f("gitobject", B, "application/x-git-object", "Git object", &[]).sharing(&["bin"]),
    f("gitpack", B, "application/x-git-pack", "Git pack", &["pack"]),
    f("gitidx", B, "application/x-git-pack-index", "Git pack index", &[]).sharing(&["idx"]),
    f("gitindex", B, "application/x-git-index", "Git index", &[]).sharing(&["bin"]),
    //
    // ---- what a desktop system keeps beside its programs ----
    f("terminfo", B, "application/x-terminfo", "terminfo entry", &[]).sharing(&["bin"]),
    f("gresource", B, "application/x-gresource", "GResource bundle", &["gresource"]),
    f("gvdb", B, "application/x-gvdb", "GVDB database", &[]).sharing(&["compiled"]),
    f("icc", B, "application/vnd.iccprofile", "ICC colour profile", &["icc", "icm"]),
    //
    // ---- firmware and boot images (readers/src/firmware.rs, fwimg.rs) ----
    f("ihex", B, "text/x-ihex", "Intel HEX firmware", &["hex", "ihex", "ihx"]).text(),
    f("srec", B, "text/x-srec", "Motorola S-record", &["srec", "s19", "s28", "s37", "mot"]).text(),
    f("titxt", B, "text/x-ti-txt", "TI-TXT firmware", &[]).sharing(&["txt"]).text(),
    f("uf2", B, "application/x-uf2", "UF2 firmware", &["uf2"]),
    f("uimage", B, "application/x-uboot-image", "U-Boot image", &["uimage"]),
    f("dtb", B, "application/x-dtb", "Device tree blob", &["dtb", "dtbo"]),
    f("fitimage", B, "application/x-fit-image", "FIT image", &["itb"]),
    f("bootimg", B, "application/x-android-bootimg", "Android boot image", &[]).sharing(&["img"]),
    //
    // ---- crash, debug and trace artifacts (readers/src/crash.rs) ----
    f("minidump", B, "application/x-minidump", "Windows minidump", &["mdmp"]),
    f("pagedump", B, "application/x-windows-dump", "Windows crash dump", &[]).sharing(&["dmp"]),
    f("mspdb", B, "application/x-ms-pdb", "Program database (PDB)", &[]).sharing(&["pdb"]),
    f("hprof", B, "application/x-hprof", "Java heap dump", &["hprof"]),
    f("evtx", B, "application/x-ms-evtx", "Windows event log", &["evtx"]),
    f("evt", B, "application/x-ms-evt", "Windows event log (legacy)", &["evt"]),
    f("prefetch", B, "application/x-ms-prefetch", "Windows Prefetch", &[]).sharing(&["pf"]),
    f("applecrash", B, "text/x-apple-crash-report", "Apple crash report", &["crash"]).sharing(&["ips"]).text(),
    f("journal", B, "application/x-systemd-journal", "systemd journal", &["journal"]),
    f("utmp", B, "application/x-utmp", "Login records", &[]),
    f("perfdata", B, "application/x-perf-data", "perf profile", &[]),
    f("gcov", B, "application/x-gcov", "gcov coverage data", &["gcda", "gcno"]),
    f("llvmprof", B, "application/x-llvm-profile", "LLVM profile data", &["profdata", "profraw"]),
    //
    // ---- what an operating system leaves behind (readers/src/osart.rs) ----
    f("thumbsdb", B, "application/x-thumbs-db", "Windows thumbnail cache", &[]).kind_of("doc"),
    f("recyclebin", B, "application/x-ms-recycle-index", "Recycle Bin record", &[]).sharing(&["dat"]),
    f("winhlp", B, "application/winhlp", "Windows Help", &["hlp"]),
    f("winres", B, "application/x-ms-res", "Windows resources", &[]).sharing(&["res"]),
];

/// Whole file names that are a format of this pack: lowercase,
/// `(name, format id)`.
pub const NAMES: &[(&str, &str)] = &[
    // crash, debug and trace
    ("utmp", "utmp"),
    ("wtmp", "utmp"),
    ("btmp", "utmp"),
    ("perf.data", "perfdata"),
    // OS artifacts
    ("gschemas.compiled", "gvdb"),
    ("thumbs.db", "thumbsdb"),
    ("ehthumbs.db", "thumbsdb"),
];
