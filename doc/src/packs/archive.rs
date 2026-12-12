//! The `archive` pack's formats: one registry line each, like the core
//! table's (`registry.rs`). An extension has one owner in the whole
//! registry; a format with none is named by its content alone.

use crate::registry::{Family, Format, f};

const A: Family = Family::Archive;

/// The names a raw image goes by: its content says which filesystem it is.
const RAW: &[&str] = &["img", "raw", "dd", "bin"];

/// The same for a whole disk, which a fixed VHD and a flat VMDK also are.
const DISK: &[&str] = &["img", "raw", "dd", "bin", "vhd", "vmdk"];

pub const FORMATS: &[Format] = &[
    f("lzip", A, "application/x-lzip", "lzip archive", &["lz", "tlz"]),
    f("zlib", A, "application/zlib", "zlib stream", &["zz", "zlib"]),
    f("snappy", A, "application/x-snappy-framed", "Snappy stream", &["sz"]),
    f("lzop", A, "application/x-lzop", "lzop archive", &["lzo", "tzo"]),
    f("bzip3", A, "application/x-bzip3", "bzip3 archive", &["bz3", "tbz3"]),
    f("lrzip", A, "application/x-lrzip", "lrzip archive", &["lrz"]),
    f("rzip", A, "application/x-rzip", "rzip archive", &["rz"]),
    f("zpaq", A, "application/x-zpaq", "ZPAQ archive", &["zpaq"]),
    f("szdd", A, "application/x-ms-compress-szdd", "MS-DOS compressed file", &["ex_", "dl_", "sy_"]),
    f("dictzip", A, "application/x-dictzip", "dictzip data", &["dz"]),
    f("egg", A, "application/x-python-egg", "Python egg", &["egg"]).kind_of("zip"),
    f("wacz", A, "application/wacz", "Web archive collection", &["wacz"]).kind_of("zip"),
    f("conda", A, "application/x-conda", "Conda package", &["conda"]).kind_of("zip"),
    f("ipk", A, "application/x-ipk", "Opkg package", &["ipk", "opk"]).kind_of("gzip"),
    f("jmod", A, "application/x-jmod", "Java module", &["jmod"]),
    f("appx", A, "application/vnd.ms-appx", "Windows app package", &["appx", "msix", "appxbundle", "msixbundle"])
        .kind_of("zip"),
    f("xapk", A, "application/x-xapk", "Android split-APK bundle", &["xapk", "apks", "apkm"]).kind_of("zip"),
    // ---- filesystem images: named by their superblock, whatever the file is called ----
    f("fat", A, "application/x-fat-image", "FAT filesystem image", &["ima", "vfd", "fat"]).sharing(RAW),
    f("exfat", A, "application/x-exfat-image", "exFAT filesystem image", &["exfat"]).sharing(RAW),
    f("ext", A, "application/x-ext-image", "ext2/3/4 filesystem image", &["ext2", "ext3", "ext4"]).sharing(RAW),
    f("ntfs", A, "application/x-ntfs-image", "NTFS filesystem image", &["ntfs"]).sharing(RAW),
    f("xfs", A, "application/x-xfs-image", "XFS filesystem image", &["xfs"]).sharing(RAW),
    f("btrfs", A, "application/x-btrfs-image", "Btrfs filesystem image", &["btrfs"]).sharing(RAW),
    f("f2fs", A, "application/x-f2fs-image", "F2FS filesystem image", &["f2fs"]).sharing(RAW),
    f("cramfs", A, "application/x-cramfs", "cramfs image", &["cramfs"]).sharing(RAW),
    // ---- disks ----
    f("mbr", A, "application/x-mbr-image", "Partitioned disk image (MBR)", &["mbr"]).sharing(DISK),
    f("gpt", A, "application/x-gpt-image", "Partitioned disk image (GPT)", &["gpt"]).sharing(DISK),
    // ---- wrapped files, and the lists that travel with files ----
    f("uue", A, "text/x-uuencode", "uuencoded file", &["uu", "uue"]).text(),
    f("b64", A, "application/base64", "Base64-encoded file", &["b64", "base64"]).text(),
    f("yenc", A, "application/x-yenc", "yEnc-encoded file", &["ync", "yenc"]),
    f("hqx", A, "application/mac-binhex40", "BinHex-encoded file", &["hqx"]).text(),
    f(
        "sums",
        A,
        "text/x-checksums",
        "Checksum list",
        &[
            "md5",
            "sha1",
            "sha224",
            "sha256",
            "sha384",
            "sha512",
            "md5sum",
            "sha1sum",
            "sha256sum",
            "sha512sum",
            "b2sum",
        ],
    )
    .text(),
    f("sfv", A, "text/x-sfv", "SFV checksum list", &["sfv"]).text(),
    f("par2", A, "application/x-par2", "PAR2 recovery set", &["par2"]),
    f("nzb", A, "application/x-nzb", "NZB Usenet index", &["nzb"]).text().kind_of("xml"),
    f("warc", A, "application/warc", "Web archive (WARC)", &["warc"]),
    // ---- bundles with a directory of their own ----
    f("asar", A, "application/x-asar", "asar archive", &["asar"]),
    f("abackup", A, "application/x-android-backup", "Android backup", &["ab"]),
    f("nar", A, "application/x-nix-archive", "Nix archive", &["nar"]),
];

/// Whole file names that are a format of this pack: lowercase,
/// `(name, format id)`.
pub const NAMES: &[(&str, &str)] = &[
    ("md5sums", "sums"),
    ("sha1sums", "sums"),
    ("sha256sums", "sums"),
    ("sha512sums", "sums"),
    ("b2sums", "sums"),
    ("checksums", "sums"),
    ("checksums.txt", "sums"),
    ("sha256sums.txt", "sums"),
];
