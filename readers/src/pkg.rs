//! What a package says of itself: the manifest inside a ZIP or a TAR
//! that is one — a JAR, an APK, an iOS app, a wheel, a crate, a
//! container image — read as facts and shown as the member that
//! explains the archive. Binary manifests (Android's compiled XML, a
//! binary property list) are decoded here.

use crate::found::{self, be, le};
use crate::schema::{Entry, Peek};
use crate::zip::{self, Directory, Member};
use serde_json::Value;

/// What a package's own manifest says.
#[derive(Default)]
pub struct Says {
    /// What the archive turned out to be, when that says more than its
    /// format's label (`Docker image`, `Alpine package`); empty otherwise.
    pub label: String,
    /// The few facts that lead the summary (name, version).
    pub lead: Vec<String>,
    /// The manifest's facts, in reading order.
    pub meta: Vec<(String, String)>,
    pub notes: Vec<String>,
    /// The member that explains the archive, as text.
    pub peek: Option<Peek>,
}

/// The most of a manifest shown as a peek.
const PEEK: usize = 8000;

/// The most of a manifest read.
const MANIFEST: u64 = 4 << 20;

impl Says {
    /// A fact kept when it says something; the first two lead the summary.
    fn kv(&mut self, k: &str, v: impl AsRef<str>) {
        let v = v.as_ref().trim();
        // Python's old metadata writes UNKNOWN for what it does not know.
        if !v.is_empty() && v != "UNKNOWN" {
            let v: String = v.chars().take(600).collect();
            if matches!(k, "name" | "package" | "version" | "identifier") {
                self.lead.push(v.clone());
            }
            self.meta.push((k.into(), v));
        }
    }

    fn peek(&mut self, name: &str, raw: &[u8]) {
        if self.peek.is_none() {
            self.peek = found::text_of(raw, PEEK).map(|text| Peek { name: name.into(), text: text.trim().to_string() });
        }
    }
}

/// A `Key: value` header's value (a JAR manifest, a wheel's METADATA).
fn header<'a>(text: &'a str, key: &str) -> &'a str {
    text.lines()
        .take_while(|l| !l.trim().is_empty())
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
        .map(str::trim)
        .unwrap_or("")
}

/// Every value of a repeated `Key: value` header.
fn headers<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    text.lines()
        .take_while(|l| !l.trim().is_empty())
        .filter_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
        .map(str::trim)
        .collect()
}

/// A JSON value at a dotted path, as text: a string as it is, a list of
/// strings joined, a number or a boolean written out.
fn json(v: &Value, path: &str) -> String {
    let at = path.split('.').try_fold(v, |v, key| v.get(key));
    match at {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "),
        Some(Value::Object(o)) => o.keys().cloned().collect::<Vec<_>>().join(", "),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// An XML tag's attribute, by plain search: `<tag … name="value"`.
fn xml_attr(xml: &str, tag: &str, name: &str) -> String {
    let Some(at) = xml.find(&format!("<{tag}")) else { return String::new() };
    let rest = &xml[at..];
    let rest = &rest[..rest.find('>').unwrap_or(rest.len())];
    [format!(" {name}=\""), format!("\n{name}=\""), format!("\t{name}=\"")]
        .iter()
        .find_map(|needle| rest.find(needle.as_str()).map(|i| &rest[i + needle.len()..]))
        .and_then(|v| v.split('"').next())
        .unwrap_or("")
        .to_string()
}

/// An XML element's text: `<tag>text</tag>`.
fn xml_text(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    xml.find(&open)
        .map(|i| &xml[i + open.len()..])
        .and_then(|rest| rest.split('<').next())
        .map(|t| t.trim().to_string())
        .unwrap_or_default()
}

/// What the ZIP-shaped package `id` says: `bytes` are the whole file,
/// `dir` its directory.
pub fn zip(id: &str, bytes: &[u8], dir: &Directory) -> Says {
    let mut says = Says::default();
    // A member by its exact name, or the shallowest one that ends so (a
    // wheel's `METADATA` sits in a folder named by its version; an app's
    // own `Info.plist` is above its frameworks').
    let find = |name: &str| -> Option<&Member> {
        dir.members.iter().find(|m| m.name == name).or_else(|| {
            let ends = dir.members.iter().filter(|m| m.name.ends_with(name) && !m.is_dir());
            ends.min_by_key(|m| m.name.matches('/').count())
        })
    };
    let get = |name: &str| -> Option<(String, Vec<u8>)> {
        let m = find(name).filter(|m| m.size <= MANIFEST)?;
        Some((m.name.clone(), zip::member_bytes(bytes, m).ok()?))
    };
    let text = |raw: &[u8]| crate::util::decode(raw).0;
    match id {
        "jar" => {
            if let Some((name, raw)) = get("META-INF/MANIFEST.MF") {
                let t = text(&raw);
                says.kv(
                    "name",
                    [
                        header(&t, "Implementation-Title"),
                        header(&t, "Bundle-Name"),
                        header(&t, "Automatic-Module-Name"),
                    ]
                    .iter()
                    .find(|v| !v.is_empty())
                    .copied()
                    .unwrap_or(""),
                );
                says.kv(
                    "version",
                    [header(&t, "Implementation-Version"), header(&t, "Bundle-Version")]
                        .iter()
                        .find(|v| !v.is_empty())
                        .copied()
                        .unwrap_or(""),
                );
                for (key, k) in [
                    ("Main-Class", "main class"),
                    ("Implementation-Vendor", "vendor"),
                    ("Created-By", "created by"),
                    ("Build-Jdk", "built with JDK"),
                    ("Multi-Release", "multi-release"),
                ] {
                    says.kv(k, header(&t, key));
                }
                says.peek(&name, &raw);
            }
            if find("WEB-INF/web.xml").is_some() || dir.members.iter().any(|m| m.name.starts_with("WEB-INF/")) {
                says.label = "Java web application (WAR)".into();
            } else if find("META-INF/application.xml").is_some() {
                says.label = "Java enterprise application (EAR)".into();
            }
        }
        "jmod" => {
            let sections: Vec<&str> = ["classes", "bin", "lib", "conf", "include", "legal", "man"]
                .into_iter()
                .filter(|s| dir.members.iter().any(|m| m.name.starts_with(s) && m.name[s.len()..].starts_with('/')))
                .collect();
            says.kv("sections", sections.join(", "));
            if find("classes/module-info.class").is_some() {
                says.notes.push("its module descriptor is `classes/module-info.class`".into());
            }
        }
        "apk" => android(&mut says, bytes, dir),
        "xapk" => {
            if let Some((name, raw)) = get("manifest.json").or_else(|| get("info.json")) {
                if let Ok(v) = serde_json::from_slice::<Value>(&raw) {
                    says.kv("name", [json(&v, "name"), json(&v, "app_name")].concat());
                    says.kv("package", [json(&v, "package_name"), json(&v, "pname")].concat());
                    says.kv("version", [json(&v, "version_name"), json(&v, "release_version")].concat());
                    says.kv("version code", [json(&v, "version_code"), json(&v, "versioncode")].concat());
                    says.kv("minimum SDK", json(&v, "min_sdk_version"));
                    says.kv("target SDK", json(&v, "target_sdk_version"));
                    says.kv("permissions", json(&v, "permissions"));
                }
                says.peek(&name, &raw);
            }
            let apks = dir.members.iter().filter(|m| m.name.ends_with(".apk")).count();
            says.kv("APKs", apks.to_string());
        }
        "ipa" => {
            if let Some((name, raw)) = get("Info.plist") {
                let p = plist(&raw);
                let v = |k: &str| p.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("");
                says.kv(
                    "name",
                    [v("CFBundleDisplayName"), v("CFBundleName")].iter().find(|v| !v.is_empty()).copied().unwrap_or(""),
                );
                says.kv("identifier", v("CFBundleIdentifier"));
                says.kv("version", v("CFBundleShortVersionString"));
                says.kv("build", v("CFBundleVersion"));
                says.kv("minimum OS", v("MinimumOSVersion"));
                says.kv("executable", v("CFBundleExecutable"));
                says.kv("platform", v("DTPlatformName"));
                says.kv("built with SDK", v("DTSDKName"));
                says.kv(
                    "devices",
                    v("UIDeviceFamily")
                        .replace('1', "iPhone")
                        .replace('2', "iPad")
                        .replace('3', "Apple TV")
                        .replace('4', "Watch"),
                );
                match raw.starts_with(b"bplist") {
                    // A binary property list is no text: its top-level
                    // values are shown instead.
                    true => {
                        says.peek = Some(Peek {
                            name,
                            text: p
                                .iter()
                                .map(|(k, v)| format!("{k}: {v}\n"))
                                .collect::<String>()
                                .chars()
                                .take(PEEK)
                                .collect(),
                        })
                    }
                    false => says.peek(&name, &raw),
                }
            }
        }
        "whl" | "egg" => {
            let meta = if id == "whl" { get("METADATA") } else { get("EGG-INFO/PKG-INFO") };
            if let Some((name, raw)) = meta {
                python(&mut says, &text(&raw));
                says.peek(&name, &raw);
            }
            if id == "egg" {
                says.label = "Python egg".into();
            }
            if let Some((_, raw)) = get("WHEEL") {
                says.kv("tags", headers(&text(&raw), "Tag").join(", "));
            }
        }
        "crx" => {
            crx(&mut says, bytes);
            if let Some((name, raw)) = get("manifest.json") {
                if let Ok(v) = serde_json::from_slice::<Value>(&raw) {
                    says.kv("name", json(&v, "name"));
                    says.kv("version", json(&v, "version"));
                    says.kv("manifest version", json(&v, "manifest_version"));
                    says.kv("description", json(&v, "description"));
                    says.kv("permissions", json(&v, "permissions"));
                    says.kv("host permissions", json(&v, "host_permissions"));
                    says.kv(
                        "Firefox id",
                        [json(&v, "browser_specific_settings.gecko.id"), json(&v, "applications.gecko.id")].concat(),
                    );
                }
                says.peek(&name, &raw);
            } else if let Some((name, raw)) = get("install.rdf") {
                says.label = "Firefox extension (legacy)".into();
                says.peek(&name, &raw);
            }
        }
        "nupkg" => {
            if let Some((name, raw)) = get(".nuspec") {
                let t = text(&raw);
                says.kv("name", xml_text(&t, "id"));
                says.kv("version", xml_text(&t, "version"));
                for tag in ["authors", "description", "projectUrl", "tags"] {
                    says.kv(tag, xml_text(&t, tag));
                }
                says.kv(
                    "license",
                    [xml_text(&t, "license"), xml_text(&t, "licenseUrl")]
                        .iter()
                        .find(|v| !v.is_empty())
                        .cloned()
                        .unwrap_or_default(),
                );
                says.peek(&name, &raw);
            }
        }
        "vsix" => {
            if let Some((name, raw)) = get("extension/package.json") {
                if let Ok(v) = serde_json::from_slice::<Value>(&raw) {
                    says.kv(
                        "name",
                        [json(&v, "displayName"), json(&v, "name")]
                            .iter()
                            .find(|v| !v.is_empty())
                            .cloned()
                            .unwrap_or_default(),
                    );
                    says.kv("version", json(&v, "version"));
                    says.kv("publisher", json(&v, "publisher"));
                    says.kv("description", json(&v, "description"));
                    says.kv("needs VS Code", json(&v, "engines.vscode"));
                }
                says.peek(&name, &raw);
            } else if let Some((name, raw)) = get("extension.vsixmanifest") {
                let t = text(&raw);
                says.kv("name", xml_text(&t, "DisplayName"));
                says.kv("version", xml_attr(&t, "Identity", "Version"));
                says.kv("publisher", xml_attr(&t, "Identity", "Publisher"));
                says.peek(&name, &raw);
            }
        }
        "appx" => {
            if let Some((name, raw)) = get("AppxManifest.xml").or_else(|| get("AppxMetadata/AppxBundleManifest.xml")) {
                let t = text(&raw);
                says.kv("name", xml_attr(&t, "Identity", "Name"));
                says.kv("version", xml_attr(&t, "Identity", "Version"));
                says.kv("publisher", xml_attr(&t, "Identity", "Publisher"));
                says.kv("architecture", xml_attr(&t, "Identity", "ProcessorArchitecture"));
                says.kv("display name", xml_text(&t, "DisplayName"));
                says.kv("minimum Windows", xml_attr(&t, "TargetDeviceFamily", "MinVersion"));
                if name.ends_with("AppxBundleManifest.xml") {
                    says.label = "Windows app bundle".into();
                }
                says.peek(&name, &raw);
            }
        }
        "conda" => {
            // The package's facts are in `info/index.json`, inside the
            // `info-….tar.zst` member.
            let info = dir
                .members
                .iter()
                .find(|m| m.name.starts_with("info-") && m.name.ends_with(".tar.zst") && m.size <= 64 << 20);
            let tar = info.and_then(|m| zip::member_bytes(bytes, m).ok()).and_then(|z| crate::archive::unzstd(&z).ok());
            if let Some((name, raw)) = tar.as_deref().and_then(|t| crate::tar::member(t, |n| n == "info/index.json")) {
                conda(&mut says, raw);
                says.peek(&name, raw);
            }
        }
        "wacz" => {
            if let Some((name, raw)) = get("datapackage.json") {
                if let Ok(v) = serde_json::from_slice::<Value>(&raw) {
                    says.kv("title", json(&v, "title"));
                    says.kv("description", json(&v, "description"));
                    says.kv("created", json(&v, "created"));
                    says.kv("software", json(&v, "software"));
                    says.kv("WACZ version", json(&v, "wacz_version"));
                    says.kv("main page", json(&v, "mainPageUrl"));
                }
                says.peek(&name, &raw);
            }
            if let Some((_, raw)) = get("pages/pages.jsonl") {
                says.kv(
                    "pages",
                    raw.split(|c| *c == b'\n').filter(|l| l.windows(5).any(|w| w == b"\"url\"")).count().to_string(),
                );
            }
            let warcs = dir.members.iter().filter(|m| m.name.starts_with("archive/") && !m.is_dir()).count();
            says.kv("WARC files", warcs.to_string());
        }
        "epub" => _ = get("META-INF/container.xml").or_else(|| get("content.opf")).map(|(n, raw)| says.peek(&n, &raw)),
        "docx" | "xlsx" | "pptx" => _ = get("docProps/core.xml").map(|(n, raw)| says.peek(&n, &raw)),
        "3mf" => _ = get("3D/3dmodel.model").map(|(n, raw)| says.peek(&n, &raw)),
        _ => {}
    }
    says
}

/// A wheel's, an egg's or a source distribution's metadata headers.
fn python(says: &mut Says, t: &str) {
    says.kv("name", header(t, "Name"));
    says.kv("version", header(t, "Version"));
    for (key, k) in [
        ("Summary", "summary"),
        ("Requires-Python", "needs Python"),
        ("License", "license"),
        ("Author", "author"),
        ("Home-page", "home page"),
    ] {
        says.kv(k, header(t, key).lines().next().unwrap_or(""));
    }
    says.kv("requires", headers(t, "Requires-Dist").join(", "));
}

/// A conda package's `info/index.json`.
fn conda(says: &mut Says, raw: &[u8]) {
    if let Ok(v) = serde_json::from_slice::<Value>(raw) {
        says.kv("name", json(&v, "name"));
        says.kv("version", json(&v, "version"));
        for (key, k) in [("build", "build"), ("subdir", "platform"), ("license", "license"), ("depends", "depends")] {
            says.kv(k, json(&v, key));
        }
        if let Some(ms) = v.get("timestamp").and_then(Value::as_i64) {
            says.kv("built", found::unix(ms / 1000));
        }
    }
}

/// A Chrome extension's own header, before its ZIP: the format version
/// and, for CRX3, the extension's id (from the signed header's first
/// sixteen key-hash bytes, written in the letters a–p).
fn crx(says: &mut Says, b: &[u8]) -> Option<()> {
    b.strip_prefix(b"Cr24")?;
    let version = le(b, 4, 4)?;
    says.kv("CRX version", version.to_string());
    if version == 3 {
        let header = found::span(b, 12, le(b, 8, 4)? as usize)?;
        says.kv("signed header", crate::util::size(header.len() as u64));
        // Field 10000 holds the signed data, whose field 1 is the id.
        let signed = proto(header).into_iter().find(|(f, _)| *f == 10_000)?.1;
        let id = proto(signed).into_iter().find(|(f, v)| *f == 1 && v.len() == 16)?.1;
        says.kv(
            "extension id",
            id.iter().flat_map(|x| [x >> 4, x & 15]).map(|n| (b'a' + n) as char).collect::<String>(),
        );
        let (rsa, ecdsa) = (
            proto(header).iter().filter(|(f, _)| *f == 2).count(),
            proto(header).iter().filter(|(f, _)| *f == 3).count(),
        );
        says.kv("signatures", format!("{rsa} RSA, {ecdsa} ECDSA"));
    }
    Some(())
}

/// A protobuf message's length-delimited fields (strings, bytes, nested
/// messages), in order; other fields are passed over.
fn proto(mut b: &[u8]) -> Vec<(u64, &[u8])> {
    fn varint(b: &mut &[u8]) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..10 {
            let (x, rest) = b.split_first()?;
            *b = rest;
            v |= u64::from(x & 0x7f) << (7 * i);
            if x & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
    let mut out = Vec::new();
    while let Some(key) = varint(&mut b) {
        let skip = match key & 7 {
            0 => {
                if varint(&mut b).is_none() {
                    break;
                }
                continue;
            }
            1 => 8,
            5 => 4,
            2 => {
                let Some(len) = varint(&mut b).and_then(|n| usize::try_from(n).ok()).filter(|n| *n <= b.len()) else {
                    break;
                };
                out.push((key >> 3, &b[..len]));
                len
            }
            _ => break,
        };
        let Some(rest) = b.get(skip..) else { break };
        b = rest;
        if out.len() >= 100_000 {
            break;
        }
    }
    out
}

/// An Android package: its manifest, compiled XML in an APK and a
/// protobuf in an app bundle, decoded to what a person asks of an app.
fn android(says: &mut Says, bytes: &[u8], dir: &Directory) {
    let bundle = dir.members.iter().any(|m| m.name == "BundleConfig.pb");
    let manifest = dir
        .members
        .iter()
        .find(|m| m.name == if bundle { "base/manifest/AndroidManifest.xml" } else { "AndroidManifest.xml" });
    let raw = manifest.filter(|m| m.size <= 16 << 20).and_then(|m| zip::member_bytes(bytes, m).ok());
    let elements = match &raw {
        // A library keeps its manifest as the text it was written as.
        Some(raw) if raw.trim_ascii_start().starts_with(b"<") => {
            let t = crate::util::decode(raw).0;
            says.peek("AndroidManifest.xml", raw);
            let uses = [
                ("minSdkVersion", xml_attr(&t, "uses-sdk", "android:minSdkVersion")),
                ("targetSdkVersion", xml_attr(&t, "uses-sdk", "android:targetSdkVersion")),
            ];
            vec![
                ("manifest".to_string(), vec![("package".to_string(), xml_attr(&t, "manifest", "package"))]),
                ("uses-sdk".to_string(), uses.into_iter().map(|(k, v)| (k.to_string(), v)).collect()),
            ]
        }
        Some(raw) if bundle => proto_xml(raw),
        Some(raw) => axml(raw),
        None => Vec::new(),
    };
    if bundle {
        says.label = "Android app bundle".into();
        let modules: Vec<&str> =
            dir.members.iter().filter_map(|m| m.name.strip_suffix("/manifest/AndroidManifest.xml")).collect();
        says.kv("modules", modules.join(", "));
    } else if dir.members.iter().any(|m| m.name == "classes.jar") {
        says.label = "Android library (AAR)".into();
    }
    let attr = |tag: &str, name: &str| -> String {
        elements
            .iter()
            .find(|(t, _)| t == tag)
            .and_then(|(_, a)| a.iter().find(|(n, _)| n == name))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    says.kv("package", attr("manifest", "package"));
    says.kv("version", attr("manifest", "versionName"));
    says.kv("version code", attr("manifest", "versionCode"));
    says.kv("minimum SDK", attr("uses-sdk", "minSdkVersion"));
    says.kv("target SDK", attr("uses-sdk", "targetSdkVersion"));
    let named = |tag: &str| -> Vec<String> {
        elements
            .iter()
            .filter(|(t, _)| t == tag)
            .filter_map(|(_, a)| a.iter().find(|(n, _)| n == "name").map(|(_, v)| v.clone()))
            .collect()
    };
    let permissions = named("uses-permission");
    says.kv(
        "permissions",
        permissions.iter().map(|p| p.strip_prefix("android.permission.").unwrap_or(p)).collect::<Vec<_>>().join(", "),
    );
    says.kv("features", named("uses-feature").join(", "));
    for (tag, k) in
        [("activity", "activities"), ("service", "services"), ("receiver", "receivers"), ("provider", "providers")]
    {
        let n = elements.iter().filter(|(t, _)| t == tag).count();
        if n > 0 {
            says.kv(k, n.to_string());
        }
    }
    if attr("application", "debuggable") == "true" {
        says.kv("debuggable", "yes");
    }
    // The decoded manifest, as the elements and attributes it holds.
    if says.peek.is_none() && !elements.is_empty() {
        let text: String = elements
            .iter()
            .map(|(tag, attrs)| {
                format!("<{tag}{}>\n", attrs.iter().map(|(k, v)| format!(" {k}=\"{v}\"")).collect::<String>())
            })
            .collect();
        says.peek =
            Some(Peek { name: "AndroidManifest.xml (decoded)".into(), text: text.chars().take(PEEK).collect() });
    } else if says.peek.is_none() && raw.is_some() {
        says.notes.push("its AndroidManifest.xml could not be decoded".into());
    }
    let native: std::collections::BTreeSet<&str> = dir
        .members
        .iter()
        .filter_map(|m| m.name.split("lib/").nth(1)?.split('/').next().filter(|_| m.name.ends_with(".so")))
        .collect();
    says.kv("native code", native.into_iter().collect::<Vec<_>>().join(", "));
    if dir.members.iter().any(|m| {
        m.name.starts_with("META-INF/")
            && (m.name.ends_with(".RSA") || m.name.ends_with(".DSA") || m.name.ends_with(".EC"))
    }) {
        says.kv("signed", "yes (JAR signature in META-INF)");
    }
}

/// One element of a decoded manifest: its tag and its attributes.
type Element = (String, Vec<(String, String)>);

/// The most elements kept of one manifest.
const ELEMENTS: usize = 20_000;

/// Android's compiled XML (`AXML`): a string pool, a table of attribute
/// resource ids, then start-element chunks whose attributes point into
/// the pool or carry a typed value.
fn axml(b: &[u8]) -> Vec<Element> {
    let mut out = Vec::new();
    let (mut pool, mut ids): (Vec<String>, Vec<u32>) = (Vec::new(), Vec::new());
    let string = |pool: &[String], i: u64| pool.get(i as usize).cloned().unwrap_or_default();
    let mut at = 8usize;
    while let (Some(kind), Some(head), Some(size)) = (le(b, at, 2), le(b, at + 2, 2), le(b, at + 4, 4)) {
        let Some(chunk) = found::span(b, at, size as usize).filter(|_| size >= 8) else { break };
        match kind {
            0x0001 => pool = string_pool(chunk).unwrap_or_default(),
            0x0180 => {
                ids = chunk[(head as usize).min(chunk.len())..]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .take(1 << 16)
                    .map(|c| u32::from_le_bytes(*c))
                    .collect()
            }
            0x0102 => {
                let body = head as usize;
                let (Some(name), Some(start), Some(count)) =
                    (le(chunk, body + 4, 4), le(chunk, body + 8, 2), le(chunk, body + 12, 2))
                else {
                    break;
                };
                let size = le(chunk, body + 10, 2).unwrap_or(20).max(20) as usize;
                let mut attrs = Vec::new();
                for i in 0..count as usize {
                    let a = body + start as usize + i * size;
                    let (Some(name), Some(raw), Some(kind), Some(data)) =
                        (le(chunk, a + 4, 4), le(chunk, a + 8, 4), le(chunk, a + 15, 1), le(chunk, a + 16, 4))
                    else {
                        break;
                    };
                    // A stripped manifest keeps no attribute names: the
                    // resource id still says which attribute it is.
                    let mut key = string(&pool, name);
                    if key.is_empty() {
                        key = match ids.get(name as usize) {
                            Some(0x0101_0003) => "name".into(),
                            Some(0x0101_021b) => "versionCode".into(),
                            Some(0x0101_021c) => "versionName".into(),
                            Some(0x0101_020c) => "minSdkVersion".into(),
                            Some(0x0101_0270) => "targetSdkVersion".into(),
                            Some(0x0101_000f) => "debuggable".into(),
                            Some(0x0101_0001) => "label".into(),
                            Some(id) => format!("@{id:#010x}"),
                            None => String::new(),
                        };
                    }
                    let value = match kind {
                        3 => string(&pool, if raw != 0xffff_ffff { raw } else { data }),
                        0x10 => (data as u32 as i32).to_string(),
                        0x11 => format!("{data:#x}"),
                        0x12 => (data != 0).to_string(),
                        1 | 2 => format!("@{data:#010x}"),
                        _ if raw != 0xffff_ffff => string(&pool, raw),
                        _ => data.to_string(),
                    };
                    attrs.push((key, value));
                }
                out.push((string(&pool, name), attrs));
                if out.len() >= ELEMENTS {
                    break;
                }
            }
            _ => {}
        }
        at += size as usize;
    }
    out
}

/// An AXML string pool's strings: UTF-8 or UTF-16, each behind its length.
fn string_pool(chunk: &[u8]) -> Option<Vec<String>> {
    let (count, flags, start) = (le(chunk, 8, 4)? as usize, le(chunk, 16, 4)?, le(chunk, 20, 4)? as usize);
    let utf8 = flags & 0x100 != 0;
    let mut out = Vec::with_capacity(count.min(1 << 16));
    for i in 0..count.min(1 << 20) {
        let mut at = start.checked_add(le(chunk, 28 + i * 4, 4)? as usize)?;
        out.push(if utf8 {
            // Two lengths, in characters then bytes: one byte each, two
            // when the high bit is set.
            for _ in 0..2 {
                at += if *chunk.get(at)? & 0x80 != 0 { 2 } else { 1 };
            }
            let len = match (*chunk.get(at - 1)?, at >= 2 && chunk[at - 2] & 0x80 != 0) {
                (low, true) => usize::from(chunk[at - 2] & 0x7f) << 8 | usize::from(low),
                (low, false) => usize::from(low),
            };
            String::from_utf8_lossy(chunk.get(at..at + len).unwrap_or_default()).into_owned()
        } else {
            let mut len = le(chunk, at, 2)? as usize;
            at += 2;
            if len & 0x8000 != 0 {
                len = (len & 0x7fff) << 16 | le(chunk, at, 2)? as usize;
                at += 2;
            }
            found::utf16le(chunk.get(at..at.checked_add(len.checked_mul(2)?)?).unwrap_or_default())
        });
    }
    Some(out)
}

/// An app bundle's manifest: the same XML as a protobuf tree (aapt2's
/// `XmlNode`), walked for its elements and their attributes' text.
fn proto_xml(b: &[u8]) -> Vec<Element> {
    fn node(b: &[u8], depth: usize, out: &mut Vec<Element>) {
        // XmlNode.element = 1; XmlElement: name = 3, attribute = 4, child = 5.
        for (_, element) in proto(b).into_iter().filter(|(f, _)| *f == 1) {
            let fields = proto(element);
            let text = |f: u64, of: &[(u64, &[u8])]| {
                of.iter()
                    .find(|(n, _)| *n == f)
                    .map(|(_, v)| String::from_utf8_lossy(v).into_owned())
                    .unwrap_or_default()
            };
            // XmlAttribute: name = 2, value = 3.
            let attrs =
                fields.iter().filter(|(f, _)| *f == 4).map(|(_, a)| (text(2, &proto(a)), text(3, &proto(a)))).collect();
            if out.len() >= ELEMENTS || depth > 64 {
                return;
            }
            out.push((text(3, &fields), attrs));
            for (_, child) in fields.iter().filter(|(f, _)| *f == 5) {
                node(child, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    node(b, 0, &mut out);
    out
}

/// A property list's top-level keys and their values as text — binary
/// (`bplist00`) or XML; nested values are named by their kind.
pub fn plist(b: &[u8]) -> Vec<(String, String)> {
    if !b.starts_with(b"bplist0") {
        // XML: `<key>K</key>` then the value element.
        let (t, _) = crate::util::decode(&b[..b.len().min(MANIFEST as usize)]);
        let mut out = Vec::new();
        let mut rest = t.as_str();
        while let Some(i) = rest.find("<key>") {
            rest = &rest[i + 5..];
            let Some(end) = rest.find("</key>") else { break };
            let (key, after) = (rest[..end].trim().to_string(), rest[end + 6..].trim_start());
            let value = match after.strip_prefix('<').and_then(|a| a.split_once('>')) {
                Some((tag @ ("string" | "integer" | "real" | "date"), body)) => {
                    body.split(&format!("</{tag}")).next().unwrap_or("").trim().to_string()
                }
                Some(("true/", _)) => "true".into(),
                Some(("false/", _)) => "false".into(),
                Some(("array", body)) => {
                    let body = body.split("</array>").next().unwrap_or("");
                    body.split('<')
                        .filter_map(|p| p.split_once('>'))
                        .filter(|(tag, v)| !tag.starts_with('/') && !v.trim().is_empty())
                        .map(|(_, v)| v.trim())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
                _ => String::new(),
            };
            if !value.is_empty() && out.len() < 2000 {
                out.push((key, value));
            }
        }
        return out;
    }
    bplist(b).unwrap_or_default()
}

fn bplist(b: &[u8]) -> Option<Vec<(String, String)>> {
    let t = b.get(b.len().checked_sub(32)?..)?;
    let (off_size, ref_size) = (usize::from(t[6]), usize::from(t[7]));
    let (count, top, table) = (be(t, 8, 8)?, be(t, 16, 8)?, usize::try_from(be(t, 24, 8)?).ok()?);
    if !(1..=8).contains(&off_size) || !(1..=8).contains(&ref_size) {
        return None;
    }
    let offset = |i: u64| -> Option<usize> {
        let at = table.checked_add(usize::try_from(i.checked_mul(off_size as u64)?).ok()?)?;
        (i < count).then(|| be(b, at, off_size)).flatten().and_then(|o| usize::try_from(o).ok())
    };
    // An object's marker, its count (a long one follows as an integer)
    // and where its payload starts.
    let object = |i: u64| -> Option<(u8, usize, usize)> {
        let at = offset(i)?;
        let marker = *b.get(at)?;
        match (marker >> 4, marker & 15) {
            (4..=6 | 0xa | 0xd, 15) => {
                let width = 1usize << (b.get(at + 1)? & 15);
                Some((marker >> 4, usize::try_from(be(b, at + 2, width.min(8))?).ok()?, at + 2 + width))
            }
            (kind, n) => Some((kind, usize::from(n), at + 1)),
        }
    };
    let scalar = |i: u64, nested: bool| -> Option<String> {
        let (kind, n, at) = object(i)?;
        Some(match kind {
            0 => match n {
                8 => "false".into(),
                9 => "true".into(),
                _ => String::new(),
            },
            1 => (be(b, at, (1usize << n).min(8))? as i64).to_string(),
            2 if n == 3 => f64::from_bits(be(b, at, 8)?).to_string(),
            2 => f32::from_bits(be(b, at, 4)? as u32).to_string(),
            3 => found::unix(f64::from_bits(be(b, at, 8)?) as i64 + 978_307_200),
            4 => format!("({} of data)", crate::util::size(n as u64)),
            5 => String::from_utf8_lossy(found::span(b, at, n)?).into_owned(),
            6 => found::utf16be(found::span(b, at, n.checked_mul(2)?)?),
            0xa if !nested => format!("({n} items)"),
            0xd if !nested => format!("({n} keys)"),
            _ => String::new(),
        })
    };
    let (kind, n, at) = object(top)?;
    if kind != 0xd {
        return None;
    }
    let mut out = Vec::new();
    for i in 0..n.min(2000) {
        let key = be(b, at + i * ref_size, ref_size)?;
        let value = be(b, at + (n + i) * ref_size, ref_size)?;
        // A short list of plain values is written out.
        let text = match object(value)? {
            (0xa, len, items) if len <= 16 => (0..len)
                .filter_map(|j| scalar(be(b, items + j * ref_size, ref_size)?, true))
                .collect::<Vec<_>>()
                .join(", "),
            _ => scalar(value, false)?,
        };
        out.push((scalar(key, true)?, text));
    }
    Some(out)
}

/// What the TAR `bytes` say when they are a package (an npm tarball, a
/// crate, a gem, a container image…): `entries` are its kept members.
pub fn tar(bytes: &[u8], entries: &[Entry]) -> Says {
    let mut says = Says::default();
    let has = |name: &str| entries.iter().any(|e| e.name.trim_start_matches("./") == name);
    let get =
        |want: &dyn Fn(&str) -> bool| crate::tar::member(bytes, want).filter(|(_, raw)| raw.len() as u64 <= MANIFEST);
    let parse = |raw: &[u8]| serde_json::from_slice::<Value>(raw).ok();
    // A name one folder deep: `package/package.json`, `foo-1.0/PKG-INFO`.
    let one_deep = |n: &str, file: &str| n.split_once('/').is_some_and(|(_, rest)| rest == file);
    if has("manifest.json") && entries.iter().any(|e| e.name.ends_with("/layer.tar") || e.name.starts_with("blobs/"))
        || has("oci-layout")
    {
        docker(&mut says, bytes, has("oci-layout") && !has("manifest.json"));
    } else if has(".PKGINFO") {
        let (name, raw) = get(&|n| n == ".PKGINFO").unwrap_or_default();
        let t = crate::util::decode(raw).0;
        let field = |k: &str| {
            t.lines()
                .find_map(|l| l.strip_prefix(k)?.trim_start().strip_prefix('='))
                .map(str::trim)
                .unwrap_or("")
                .to_string()
        };
        // Alpine and Arch both keep a `.PKGINFO`; only Arch's is made
        // by makepkg and keeps `pkgbase`.
        let alpine = !t.contains("makepkg")
            && (has(".SIGN.RSA")
                || entries.iter().any(|e| e.name.starts_with(".SIGN."))
                || t.contains("apk-tools")
                || t.contains("abuild"));
        says.label = if alpine { "Alpine package".into() } else { "Arch Linux package".into() };
        says.kv("name", field("pkgname"));
        says.kv("version", field("pkgver"));
        for (k, name) in [
            ("arch", "architecture"),
            ("pkgdesc", "description"),
            ("url", "url"),
            ("license", "license"),
            ("packager", "packager"),
            ("size", "installed size"),
        ] {
            let v = field(k);
            says.kv(name, if k == "size" { v.parse::<u64>().map_or(v.clone(), crate::util::size) } else { v });
        }
        let depends: Vec<&str> =
            t.lines().filter_map(|l| l.strip_prefix("depend")?.trim_start().strip_prefix('=')).map(str::trim).collect();
        says.kv("depends", depends.join(", "));
        says.peek(&name, raw);
    } else if let Some((name, raw)) =
        get(&|n| n == "package/package.json").or_else(|| get(&|n| one_deep(n, "package.json")))
    {
        if let Some(v) = parse(raw) {
            says.label = "npm package".into();
            says.kv("name", json(&v, "name"));
            says.kv("version", json(&v, "version"));
            for (key, k) in [
                ("description", "description"),
                ("license", "license"),
                ("main", "main"),
                ("dependencies", "dependencies"),
                ("engines.node", "needs Node"),
            ] {
                says.kv(k, json(&v, key));
            }
        }
        says.peek(&name, raw);
    } else if let Some((name, raw)) = get(&|n| one_deep(n, "Cargo.toml")).filter(|_| {
        entries.iter().any(|e| e.name.ends_with("/.cargo_vcs_info.json") || e.name.ends_with("/Cargo.toml.orig"))
    }) {
        let t = crate::util::decode(raw).0;
        let field = |k: &str| {
            t.lines()
                .find_map(|l| l.strip_prefix(k)?.trim_start().strip_prefix('='))
                .map(|v| v.trim().trim_matches('"').to_string())
                .unwrap_or_default()
        };
        says.label = "Rust crate".into();
        says.kv("name", field("name"));
        says.kv("version", field("version"));
        for k in ["edition", "rust-version", "description", "license", "repository"] {
            says.kv(k, field(k));
        }
        says.peek(&name, raw);
    } else if has("metadata.gz") && has("data.tar.gz") {
        says.label = "Ruby gem".into();
        if let Some(yaml) = get(&|n| n == "metadata.gz").and_then(|(_, raw)| zip::gunzip(raw).ok()) {
            let t = crate::util::decode(&yaml).0;
            let field = |k: &str| {
                t.lines()
                    .find_map(|l| l.strip_prefix(k)?.strip_prefix(':'))
                    .map(|v| v.trim().trim_matches('"').to_string())
                    .unwrap_or_default()
            };
            says.kv("name", field("name"));
            // The version is nested: `version:` then `  version: 1.2.3`.
            says.kv(
                "version",
                t.lines()
                    .find_map(|l| l.strip_prefix("  version:"))
                    .map(|v| v.trim().trim_matches(['"', '\'']))
                    .unwrap_or(""),
            );
            for k in ["summary", "homepage", "platform"] {
                says.kv(k, field(k));
            }
            says.peek("metadata.gz (unpacked)", &yaml);
        }
        says.notes.push("its files are in `data.tar.gz`".into());
    } else if let Some((name, raw)) = get(&|n| n == "info/index.json") {
        says.label = "Conda package".into();
        conda(&mut says, raw);
        says.peek(&name, raw);
    } else if let Some((name, raw)) = get(&|n| one_deep(n, "PKG-INFO")) {
        says.label = "Python source distribution".into();
        python(&mut says, &crate::util::decode(raw).0);
        says.peek(&name, raw);
    } else if has("install/slack-desc") {
        says.label = "Slackware package".into();
        if let Some((name, raw)) = get(&|n| n == "install/slack-desc") {
            let t = crate::util::decode(raw).0;
            let first = t.lines().find(|l| !l.starts_with('#') && l.contains(": ")).and_then(|l| l.split_once(": "));
            if let Some((pkg, summary)) = first {
                says.kv("name", pkg.trim());
                says.kv("summary", summary);
            }
            says.peek(&name, raw);
        }
    } else if let Some((name, raw)) = get(&|n| !n.contains('/') && n.ends_with(".ovf")) {
        says.label = "Virtual appliance (OVA)".into();
        let t = crate::util::decode(raw).0;
        says.kv(
            "name",
            [xml_text(&t, "Name"), xml_text(&t, "vssd:VirtualSystemIdentifier")]
                .iter()
                .find(|v| !v.is_empty())
                .cloned()
                .unwrap_or_default(),
        );
        says.kv("system type", xml_text(&t, "vssd:VirtualSystemType"));
        says.peek(&name, raw);
    }
    says
}

/// A container image saved as a TAR: Docker's `manifest.json` or OCI's
/// `index.json` name the layers and the config, which says what runs.
fn docker(says: &mut Says, bytes: &[u8], oci_only: bool) {
    let get = |name: &str| crate::tar::member(bytes, |n| n == name).filter(|(_, raw)| raw.len() as u64 <= MANIFEST);
    let parse = |raw: &[u8]| serde_json::from_slice::<Value>(raw).ok();
    let blob = |digest: &str| get(&format!("blobs/{}", digest.replace(':', "/")));
    let (mut config, mut layers, mut tags) = (None, 0usize, String::new());
    if oci_only {
        says.label = "OCI container image".into();
        let index = get("index.json").and_then(|(_, raw)| parse(raw));
        let first = index.as_ref().and_then(|v| v.get("manifests")?.get(0).cloned());
        // The annotation's key has dots of its own: asked for directly.
        let name =
            |m: &Value| m.get("annotations")?.get("org.opencontainers.image.ref.name")?.as_str().map(str::to_string);
        tags = first.as_ref().and_then(name).unwrap_or_default();
        let manifest = first.as_ref().and_then(|m| blob(m.get("digest")?.as_str()?)).and_then(|(_, raw)| parse(raw));
        if let Some(m) = &manifest {
            layers = m.get("layers").and_then(Value::as_array).map_or(0, Vec::len);
            config = m.get("config").and_then(|c| blob(c.get("digest")?.as_str()?)).map(|(n, raw)| (n, raw.to_vec()));
        }
    } else {
        says.label = "Docker image".into();
        let manifest = get("manifest.json").and_then(|(_, raw)| parse(raw));
        if let Some(first) = manifest.as_ref().and_then(|v| v.get(0)) {
            tags = json(first, "RepoTags");
            layers = first.get("Layers").and_then(Value::as_array).map_or(0, Vec::len);
            config = first.get("Config").and_then(Value::as_str).and_then(get).map(|(n, raw)| (n, raw.to_vec()));
        }
    }
    says.kv("name", &tags);
    says.kv("layers", layers.to_string());
    if let Some((name, raw)) = config {
        if let Some(v) = parse(&raw) {
            says.kv("platform", format!("{}/{}", json(&v, "os"), json(&v, "architecture")).trim_matches('/'));
            says.kv("created", json(&v, "created"));
            for (key, k) in [
                ("config.Entrypoint", "entrypoint"),
                ("config.Cmd", "command"),
                ("config.WorkingDir", "working directory"),
                ("config.User", "user"),
                ("config.ExposedPorts", "ports"),
            ] {
                says.kv(k, json(&v, key));
            }
            let env = v.get("config").and_then(|c| c.get("Env")).and_then(Value::as_array).map_or(0, Vec::len);
            if env > 0 {
                says.kv("environment", format!("{env} variables"));
            }
        }
        says.peek(&name, &raw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(id: &str, members: &[(&str, &[u8])]) -> Says {
        let bytes = zip::tests::stored_members(members);
        zip(id, &bytes, &zip::zip_members(&bytes).unwrap())
    }

    fn fact<'a>(s: &'a Says, k: &str) -> &'a str {
        s.meta.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    /// A compiled manifest made as aapt makes it: a UTF-16 string pool,
    /// the resource ids, and three start-element chunks.
    pub(crate) fn axml_sample() -> Vec<u8> {
        let strings = [
            "versionCode",
            "versionName",
            "minSdkVersion",
            "name",
            "package",
            "manifest",
            "uses-sdk",
            "uses-permission",
            "org.example.app",
            "1.2.3",
            "android.permission.INTERNET",
        ];
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for s in strings {
            offsets.extend_from_slice(&(data.len() as u32).to_le_bytes());
            data.extend_from_slice(&(s.encode_utf16().count() as u16).to_le_bytes());
            data.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
            data.extend_from_slice(&[0, 0]);
        }
        let mut pool = vec![1, 0, 28, 0];
        pool.extend_from_slice(&((28 + offsets.len() + data.len()) as u32).to_le_bytes());
        pool.extend_from_slice(&(strings.len() as u32).to_le_bytes());
        pool.extend_from_slice(&[0; 8]);
        pool.extend_from_slice(&((28 + offsets.len()) as u32).to_le_bytes());
        pool.extend_from_slice(&[0; 4]);
        pool.extend_from_slice(&offsets);
        pool.extend_from_slice(&data);
        let mut ids = vec![0x80, 1, 8, 0, 24, 0, 0, 0];
        for id in [0x0101_021bu32, 0x0101_021c, 0x0101_020c, 0x0101_0003] {
            ids.extend_from_slice(&id.to_le_bytes());
        }
        // (name, raw string or none, type, data)
        let element = |name: u32, attrs: &[(u32, u32, u8, u32)]| {
            let mut e = vec![2, 1, 16, 0];
            e.extend_from_slice(&((36 + attrs.len() * 20) as u32).to_le_bytes());
            e.extend_from_slice(&[0; 8]);
            e.extend_from_slice(&u32::MAX.to_le_bytes());
            e.extend_from_slice(&name.to_le_bytes());
            e.extend_from_slice(&[20, 0, 20, 0]);
            e.extend_from_slice(&(attrs.len() as u16).to_le_bytes());
            e.extend_from_slice(&[0; 6]);
            for (name, raw, kind, data) in attrs {
                e.extend_from_slice(&u32::MAX.to_le_bytes());
                e.extend_from_slice(&name.to_le_bytes());
                e.extend_from_slice(&raw.to_le_bytes());
                e.extend_from_slice(&[8, 0, 0, *kind]);
                e.extend_from_slice(&data.to_le_bytes());
            }
            e
        };
        let body = [
            pool,
            ids,
            element(5, &[(0, u32::MAX, 0x10, 42), (1, 9, 3, 9), (4, 8, 3, 8)]),
            element(6, &[(2, u32::MAX, 0x10, 21)]),
            element(7, &[(3, 10, 3, 10)]),
        ]
        .concat();
        let mut out = vec![3, 0, 8, 0];
        out.extend_from_slice(&((8 + body.len()) as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn an_apk_s_compiled_manifest_is_decoded() {
        let s = said(
            "apk",
            &[
                ("AndroidManifest.xml", &axml_sample()),
                ("lib/arm64-v8a/libx.so", b"\x7fELF"),
                ("META-INF/CERT.RSA", b"0"),
            ],
        );
        assert_eq!(s.lead, ["org.example.app", "1.2.3"]);
        assert_eq!(
            (fact(&s, "version code"), fact(&s, "minimum SDK"), fact(&s, "permissions")),
            ("42", "21", "INTERNET")
        );
        assert_eq!((fact(&s, "native code"), fact(&s, "signed")), ("arm64-v8a", "yes (JAR signature in META-INF)"));
        assert!(
            s.peek
                .unwrap()
                .text
                .starts_with("<manifest versionCode=\"42\" versionName=\"1.2.3\" package=\"org.example.app\">")
        );
        // Cut anywhere, a lie anywhere: fewer facts, never a panic.
        let whole = axml_sample();
        for cut in 0..whole.len() {
            _ = axml(&whole[..cut]);
        }
        for i in 0..whole.len() {
            let mut lying = whole.clone();
            lying[i] = 0xff;
            _ = axml(&lying);
        }
    }

    /// An app bundle keeps the same manifest as a protobuf.
    #[test]
    fn an_app_bundle_s_protobuf_manifest_is_decoded() {
        fn field(n: u8, body: &[u8]) -> Vec<u8> {
            [vec![n << 3 | 2, body.len() as u8], body.to_vec()].concat()
        }
        let attr =
            |name: &str, value: &str| field(4, &[field(2, name.as_bytes()), field(3, value.as_bytes())].concat());
        let child = field(5, &field(1, &[field(3, b"uses-sdk"), attr("minSdkVersion", "24")].concat()));
        let root = field(
            1,
            &[field(3, b"manifest"), attr("package", "org.example.bundle"), attr("versionName", "2.0"), child].concat(),
        );
        let s = said("apk", &[("BundleConfig.pb", b""), ("base/manifest/AndroidManifest.xml", &root)]);
        assert_eq!((s.label.as_str(), s.lead.join(" ")), ("Android app bundle", "org.example.bundle 2.0".to_string()));
        assert_eq!((fact(&s, "minimum SDK"), fact(&s, "modules")), ("24", "base"));
    }

    /// A binary property list, as Xcode writes an app's `Info.plist`.
    pub(crate) fn bplist_sample() -> Vec<u8> {
        let objects: [&[u8]; 8] = [
            b"\xd3\x01\x02\x03\x04\x05\x06",
            b"\x5f\x10\x12CFBundleIdentifier",
            b"\x5aCFBundleVe",
            b"\x5eUIDeviceFamily",
            b"\x5f\x10\x0fcom.example.app",
            b"\x10\x2a",
            b"\xa2\x07\x07",
            b"\x10\x01",
        ];
        let mut b = b"bplist00".to_vec();
        let mut table = Vec::new();
        for o in objects {
            table.push(b.len() as u8);
            b.extend_from_slice(o);
        }
        let table_at = b.len() as u64;
        b.extend_from_slice(&table);
        b.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 1]);
        b.extend_from_slice(&(objects.len() as u64).to_be_bytes());
        b.extend_from_slice(&0u64.to_be_bytes());
        b.extend_from_slice(&table_at.to_be_bytes());
        b
    }

    #[test]
    fn an_ios_app_s_property_list_is_read_binary_or_xml() {
        let p = plist(&bplist_sample());
        assert_eq!(
            p,
            [
                ("CFBundleIdentifier".to_string(), "com.example.app".to_string()),
                ("CFBundleVe".into(), "42".into()),
                ("UIDeviceFamily".into(), "1, 1".into())
            ]
        );
        let s = said(
            "ipa",
            &[
                ("Payload/A.app/Frameworks/X.framework/Info.plist", b"<plist/>"),
                ("Payload/A.app/Info.plist", &bplist_sample()),
            ],
        );
        assert_eq!((fact(&s, "identifier"), fact(&s, "devices")), ("com.example.app", "iPhone, iPhone"));
        assert!(s.peek.unwrap().text.contains("CFBundleIdentifier: com.example.app"));
        let xml = b"<?xml version=\"1.0\"?><plist><dict><key>CFBundleName</key>\n<string>App</string><key>LSRequiresIPhoneOS</key><true/>\
                    <key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array></dict></plist>";
        assert_eq!(
            plist(xml),
            [
                ("CFBundleName".to_string(), "App".to_string()),
                ("LSRequiresIPhoneOS".into(), "true".into()),
                ("UIDeviceFamily".into(), "1, 2".into())
            ]
        );
        let whole = bplist_sample();
        for cut in 0..whole.len() {
            _ = plist(&whole[..cut]);
        }
        for i in 8..whole.len() {
            let mut lying = whole.clone();
            lying[i] = 0xff;
            _ = plist(&lying);
        }
    }

    #[test]
    fn the_zip_packages_say_their_name_and_version() {
        let s = said("jar", &[("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\r\nMain-Class: org.example.Main\r\nImplementation-Title: demo\r\nImplementation-Version: 3.1\r\n\r\nName: x\r\n")]);
        assert_eq!((s.lead.join(" "), fact(&s, "main class")), ("demo 3.1".to_string(), "org.example.Main"));
        let s = said("whl", &[("a-1.0.dist-info/METADATA", b"Metadata-Version: 2.1\nName: a\nVersion: 1.0\nRequires-Dist: b>=2\nRequires-Dist: c\n\nlong text\nName: not this\n"), ("a-1.0.dist-info/WHEEL", b"Tag: py3-none-any\n")]);
        assert_eq!(
            (s.lead.join(" "), fact(&s, "requires"), fact(&s, "tags")),
            ("a 1.0".to_string(), "b>=2, c", "py3-none-any")
        );
        assert_eq!(s.peek.unwrap().name, "a-1.0.dist-info/METADATA");
        let s = said(
            "crx",
            &[(
                "manifest.json",
                br#"{"name":"Ext","version":"1.5","manifest_version":3,"permissions":["tabs","storage"]}"#,
            )],
        );
        assert_eq!((s.lead.join(" "), fact(&s, "permissions")), ("Ext 1.5".to_string(), "tabs, storage"));
        let s = said(
            "nupkg",
            &[(
                "Demo.nuspec",
                b"<package><metadata><id>Demo</id><version>2.0.0</version><authors>Ada</authors></metadata></package>",
            )],
        );
        assert_eq!((s.lead.join(" "), fact(&s, "authors")), ("Demo 2.0.0".to_string(), "Ada"));
        let s = said("appx", &[("AppxManifest.xml", b"<Package><Identity Name=\"Demo.App\" Publisher=\"CN=Ada\" Version=\"1.0.0.0\" ProcessorArchitecture=\"x64\"/></Package>")]);
        assert_eq!((s.lead.join(" "), fact(&s, "architecture")), ("Demo.App 1.0.0.0".to_string(), "x64"));
        let s = said(
            "wacz",
            &[
                ("datapackage.json", br#"{"title":"Crawl","wacz_version":"1.1.1","software":"crawler 1"}"#),
                ("archive/data.warc.gz", b""),
                ("pages/pages.jsonl", b"{\"format\":\"json-pages-1.0\"}\n{\"url\":\"https://example.org/\"}\n"),
            ],
        );
        assert_eq!((fact(&s, "title"), fact(&s, "pages"), fact(&s, "WARC files")), ("Crawl", "1", "1"));
        let s = said("jmod", &[("classes/module-info.class", b""), ("bin/tool", b""), ("legal/LICENSE", b"")]);
        assert_eq!(fact(&s, "sections"), "classes, bin, legal");
    }

    /// A Chrome extension's signed header names its id.
    #[test]
    fn a_crx3_header_says_the_extension_id() {
        let signed = [vec![0x0a, 16], (0..16).collect::<Vec<u8>>()].concat();
        let header = [vec![0x12, 2, 1, 2], vec![0x82, 0xf1, 0x04, signed.len() as u8], signed].concat();
        let mut b = b"Cr24\x03\0\0\0".to_vec();
        b.extend_from_slice(&(header.len() as u32).to_le_bytes());
        b.extend_from_slice(&header);
        let mut s = Says::default();
        crx(&mut s, &b);
        assert_eq!(fact(&s, "extension id"), "aaabacadaeafagahaiajakalamanaoap");
        assert_eq!(fact(&s, "signatures"), "1 RSA, 0 ECDSA");
        for cut in 0..b.len() {
            crx(&mut Says::default(), &b[..cut]);
        }
    }

    #[test]
    fn the_tar_packages_say_what_they_are() {
        let said = |members: &[(&str, &[u8])]| {
            let t = crate::tar::tests::tar(members);
            tar(&t, &crate::tar::list(&t).unwrap().listing.entries)
        };
        let s = said(&[
            ("package/package.json", br#"{"name":"left-pad","version":"1.3.0","license":"WTFPL"}"#),
            ("package/index.js", b""),
        ]);
        assert_eq!((s.label.as_str(), s.lead.join(" ")), ("npm package", "left-pad 1.3.0".to_string()));
        let s = said(&[
            ("demo-0.1.0/Cargo.toml", b"[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
            ("demo-0.1.0/Cargo.toml.orig", b""),
        ]);
        assert_eq!(
            (s.label.as_str(), s.lead.join(" "), fact(&s, "edition")),
            ("Rust crate", "demo 0.1.0".to_string(), "2021")
        );
        let s = said(&[(".PKGINFO", b"# Generated by makepkg 6.0\npkgname = demo\npkgver = 1.0-1\narch = x86_64\ndepend = glibc\ndepend = zlib\n"), ("usr/bin/demo", b"")]);
        assert_eq!(
            (s.label.as_str(), s.lead.join(" "), fact(&s, "depends")),
            ("Arch Linux package", "demo 1.0-1".to_string(), "glibc, zlib")
        );
        let s = said(&[
            (".SIGN.RSA.key.pub", b""),
            (".PKGINFO", b"# Generated by abuild 3.9\npkgname = busybox\npkgver = 1.36-r0\n"),
        ]);
        assert_eq!(s.label, "Alpine package");
        let s = said(&[
            ("demo-1.0/PKG-INFO", b"Metadata-Version: 2.1\nName: demo\nVersion: 1.0\n"),
            ("demo-1.0/setup.py", b""),
        ]);
        assert_eq!((s.label.as_str(), s.lead.join(" ")), ("Python source distribution", "demo 1.0".to_string()));
        let config = br#"{"architecture":"arm64","os":"linux","config":{"Entrypoint":["/bin/app"],"Cmd":["serve"],"Env":["A=1","B=2"]}}"#;
        let s = said(&[
            (
                "manifest.json",
                br#"[{"Config":"abc.json","RepoTags":["demo:latest"],"Layers":["l1/layer.tar","l2/layer.tar"]}]"#,
            ),
            ("abc.json", config),
            ("l1/layer.tar", b""),
        ]);
        assert_eq!(
            (s.label.as_str(), s.lead.join(" "), fact(&s, "layers")),
            ("Docker image", "demo:latest".to_string(), "2")
        );
        assert_eq!(
            (fact(&s, "platform"), fact(&s, "entrypoint"), fact(&s, "command"), fact(&s, "environment")),
            ("linux/arm64", "/bin/app", "serve", "2 variables")
        );
        let s = said(&[("oci-layout", b"{}"), ("index.json", br#"{"manifests":[{"digest":"sha256:m1","annotations":{"org.opencontainers.image.ref.name":"demo:1"}}]}"#), ("blobs/sha256/m1", br#"{"config":{"digest":"sha256:c1"},"layers":[{},{},{}]}"#), ("blobs/sha256/c1", config)]);
        assert_eq!(
            (s.label.as_str(), s.lead.join(" "), fact(&s, "layers"), fact(&s, "platform")),
            ("OCI container image", "demo:1".to_string(), "3", "linux/arm64")
        );
        assert!(said(&[("a.txt", b"hello")]).label.is_empty());
    }
}
