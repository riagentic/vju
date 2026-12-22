//! The `data` pack's formats: one registry line each, like the core
//! table's (`registry.rs`). An extension has one owner in the whole
//! registry; a format with none is named by its content alone.

use crate::registry::{Family, Format, f};

const DATA: Family = Family::Data;
const TABLE: Family = Family::Table;

pub const FORMATS: &[Format] = &[
    // ---- serializations, each decoded into the tree of its values ----
    f("msgpack", DATA, "application/msgpack", "MessagePack", &["msgpack", "mpk"]),
    f("cbor", DATA, "application/cbor", "CBOR", &["cbor"]),
    f("bson", DATA, "application/bson", "BSON", &["bson"]),
    f("ubjson", DATA, "application/ubjson", "UBJSON", &["ubj", "ubjson", "bjd"]),
    f("plist", DATA, "application/x-plist", "Property list", &["plist", "stringsdict"]).kind_of("xml"),
    f("pbwire", DATA, "application/protobuf", "Protocol Buffers message", &["binpb", "pb", "protobin"]),
    f("bencode", DATA, "application/x-bencode", "Bencode", &["bencode"]),
    f("pickle", DATA, "application/x-pickle", "Python pickle", &["pickle"]).sharing(&["pkl"]),
    f("mozlz4", DATA, "application/x-mozlz4", "Mozilla LZ4 JSON", &["mozlz4", "jsonlz4", "baklz4"]),
    // ---- configuration languages and system records ----
    f("ron", DATA, "text/x-ron", "RON", &["ron"]),
    f("kdl", DATA, "text/x-kdl", "KDL", &["kdl"]),
    f("hocon", DATA, "application/hocon", "HOCON", &["hocon"]),
    f("cson", DATA, "text/x-cson", "CSON", &["cson"]),
    f("properties", DATA, "text/x-java-properties", "Java properties", &["properties"]),
    f("reg", DATA, "text/x-ms-regedit", "Registry export", &["reg"]),
    f("regf", DATA, "application/x-ms-registry-hive", "Registry hive", &["hiv", "hive"]),
    f("regpol", DATA, "application/x-ms-registry-policy", "Registry policy", &["pol"]),
    f("accesslog", TABLE, "text/x-access-log", "Web server access log", &[]).sharing(&["log"]),
    f("syslog", TABLE, "text/x-syslog", "System log", &[]).sharing(&["log"]),
    f("rec", TABLE, "text/x-rec", "GNU recfile", &["rec"]),
    // ---- kinds of XML and JSON with a view of their own ----
    f("rss", DATA, "application/rss+xml", "RSS feed", &["rss"]).kind_of("xml"),
    f("atom", DATA, "application/atom+xml", "Atom feed", &["atom"]).kind_of("xml"),
    f("jsonfeed", DATA, "application/feed+json", "JSON Feed", &[]).kind_of("json"),
    f("opml", DATA, "text/x-opml", "OPML outline", &["opml"]).kind_of("xml"),
    f("sitemap", TABLE, "application/xml", "Sitemap", &[]).kind_of("xml"),
    f("har", TABLE, "application/json", "HTTP archive", &["har"]).kind_of("json"),
    // ---- translation catalogs: source and translation side by side ----
    f("xliff", TABLE, "application/xliff+xml", "XLIFF translation", &["xlf", "xliff"]).kind_of("xml"),
    f("tmx", TABLE, "application/x-tmx+xml", "TMX translation memory", &["tmx"]).kind_of("xml"),
    f("qtts", TABLE, "application/x-linguist", "Qt translation source", &[]).kind_of("xml").sharing(&["ts"]),
    f("resx", TABLE, "application/x-resx", ".NET resources", &["resx", "resw"]).kind_of("xml"),
    f("androidstrings", TABLE, "application/xml", "Android string resources", &[]).kind_of("xml"),
    f("applestrings", TABLE, "text/plain", "Apple strings", &["strings"]),
    f("arb", TABLE, "application/json", "Flutter ARB", &["arb"]).kind_of("json"),
    f("dbf", TABLE, "application/x-dbf", "dBase table", &["dbf"]),
    f("arff", TABLE, "text/x-arff", "ARFF dataset", &["arff"]),
    f("npz", TABLE, "application/x-npz", "NumPy archive", &[]).kind_of("zip").sharing(&["npz"]),
    f("mo", TABLE, "application/x-gettext-translation", "gettext catalog (compiled)", &["mo", "gmo"]),
    // ---- scientific and statistical data: variables, shapes and first values ----
    f("netcdf", DATA, "application/x-netcdf", "NetCDF data", &["nc"]),
    f("arrow", TABLE, "application/vnd.apache.arrow.file", "Arrow table", &["arrow", "feather", "arrows", "ipc"]),
    f("mat", DATA, "application/x-matlab-data", "MATLAB data", &["mat"]),
    f("sav", TABLE, "application/x-spss-sav", "SPSS data", &["sav", "zsav"]),
    f("dta", TABLE, "application/x-stata-dta", "Stata data", &["dta"]),
    f("xpt", TABLE, "application/x-sas-xport", "SAS transport file", &["xpt", "xport"]),
    f("rds", DATA, "application/x-r-rds", "R object", &["rds"]),
    f("rda", DATA, "application/x-r-data", "R workspace", &["rda", "rdata"]),
    f("onnx", DATA, "application/onnx", "ONNX model", &["onnx"]),
    f("pytorch", DATA, "application/x-pytorch", "PyTorch model", &["pt", "pth", "ckpt"])
        .kind_of("zip")
        .sharing(&["bin"]),
];

/// Whole file names that are a format of this pack: lowercase,
/// `(name, format id)`.
pub const NAMES: &[(&str, &str)] = &[
    ("ntuser.dat", "regf"),
    ("usrclass.dat", "regf"),
    ("access.log", "accesslog"),
    ("access_log", "accesslog"),
    ("syslog", "syslog"),
    ("feed.json", "jsonfeed"),
    ("sitemap.xml", "sitemap"),
    ("strings.xml", "androidstrings"),
];
