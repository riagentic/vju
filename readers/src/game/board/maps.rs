//! Tile maps: Tiled's maps and tilesets (XML and JSON) and LDtk
//! projects, as their layers, tilesets and sizes. Nothing is drawn: the
//! tiles are pictures in other files.

use crate::game::{Src, table};
use crate::schema::Doc;
use crate::sig::Hit;
use crate::util;
use serde_json::Value;

fn has(head: &[u8], needle: &[u8]) -> bool {
    head.windows(needle.len()).any(|w| w == needle)
}

/// A Tiled or LDtk document among XML or JSON, by its root.
pub(super) fn refine(id: &str, head: &[u8]) -> Option<Hit> {
    let lead = &head[..head.len().min(4096)];
    if id == "xml" {
        let root = tags(std::str::from_utf8(lead).unwrap_or("")).into_iter().next()?;
        return match root.name {
            "map" if root.get("orientation").is_some() && root.get("tilewidth").is_some() => {
                Some(("tiled-map", "an XML map with an orientation and a tile size"))
            }
            "tileset" if root.get("tilewidth").is_some() => Some(("tiled-tileset", "an XML tileset with a tile size")),
            _ => None,
        };
    }
    if has(lead, b"\"__header__\"") && has(lead, b"LDtk") {
        Some(("ldtk", "an LDtk project's header"))
    } else if has(lead, b"\"tiledversion\"") || (has(lead, b"\"orientation\"") && has(lead, b"\"tilewidth\"")) {
        let tileset = has(lead, b"\"type\":\"tileset\"") || has(lead, b"\"type\": \"tileset\"");
        Some(if tileset {
            ("tiled-tileset", "a JSON tileset")
        } else {
            ("tiled-map", "a JSON map with an orientation and a tile size")
        })
    } else {
        None
    }
}

/// One XML start tag: its name and attributes.
struct Tag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, String)>,
    /// How many elements enclose it.
    depth: usize,
}

impl Tag<'_> {
    fn get(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str())
    }
    fn num(&self, k: &str) -> u64 {
        self.get(k).and_then(|v| v.parse().ok()).unwrap_or(0)
    }
}

/// The start tags of an XML text in order (comments, declarations and
/// character data skipped): all a map's facts are attributes.
fn tags(text: &str) -> Vec<Tag<'_>> {
    let (mut out, mut depth, mut rest) = (Vec::new(), 0usize, text);
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        if let Some(r) = rest.strip_prefix("!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        if let Some(r) = rest.strip_prefix("![CDATA[") {
            rest = r.find("]]>").map_or("", |e| &r[e + 3..]);
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let (tag, after) = (&rest[..end], &rest[end + 1..]);
        rest = after;
        if tag.starts_with(['?', '!']) {
            continue;
        }
        if tag.starts_with('/') {
            depth = depth.saturating_sub(1);
            continue;
        }
        let closed = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let name_end = tag.find(char::is_whitespace).unwrap_or(tag.len());
        let (name, mut a) = (&tag[..name_end], &tag[name_end..]);
        let mut attrs = Vec::new();
        while let Some(eq) = a.find('=') {
            let key = a[..eq].trim();
            let v = a[eq + 1..].trim_start();
            let Some(quote) = v.chars().next().filter(|q| *q == '"' || *q == '\'') else { break };
            let Some(close) = v[1..].find(quote) else { break };
            attrs.push((key, unescape(&v[1..1 + close])));
            a = &v[close + 2..];
        }
        if out.len() < 200_000 {
            out.push(Tag { name, attrs, depth });
        }
        depth += usize::from(!closed);
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// What a map says of itself, whichever syntax wrote it.
#[derive(Default)]
struct Map {
    facts: Vec<(&'static str, String)>,
    lead: Vec<String>,
    /// name, kind, size, objects.
    layers: Vec<Vec<String>>,
    tilesets: Vec<String>,
}

fn xml_map(text: &str) -> Option<Map> {
    let all = tags(text);
    let root = all.first().filter(|t| matches!(t.name, "map" | "tileset"))?;
    let mut m = Map::default();
    if root.name == "tileset" {
        tileset_facts(
            &mut m,
            root.get("name"),
            root.num("tilewidth"),
            root.num("tileheight"),
            root.num("tilecount"),
            root.num("columns"),
        );
        if let Some(src) = all.iter().find(|t| t.name == "image" && t.depth == 1).and_then(|t| t.get("source")) {
            m.facts.push(("image", src.to_string()));
        }
        version_facts(&mut m, root.get("tiledversion"), root.get("version"));
        return Some(m);
    }
    map_facts(
        &mut m,
        root.get("orientation").unwrap_or("unknown"),
        (root.num("width"), root.num("height")),
        (root.num("tilewidth"), root.num("tileheight")),
        root.get("infinite") == Some("1"),
        root.get("renderorder"),
    );
    version_facts(&mut m, root.get("tiledversion"), root.get("version"));
    for (i, t) in all.iter().enumerate() {
        let inner = || all[i + 1..].iter().take_while(|n| n.depth > t.depth);
        let name = t.get("name").unwrap_or("").to_string();
        match t.name {
            "tileset" => m.tilesets.push(match (t.get("source"), t.get("name")) {
                (Some(s), _) => format!("{s} (from gid {})", t.num("firstgid")),
                (None, n) => format!("{} (embedded, from gid {})", n.unwrap_or("unnamed"), t.num("firstgid")),
            }),
            "layer" => m.layers.push(vec![
                name,
                "tiles".into(),
                format!("{} × {}", t.num("width"), t.num("height")),
                String::new(),
            ]),
            "objectgroup" if all[..i].iter().rev().find(|p| p.depth < t.depth).is_none_or(|p| p.name != "tile") => {
                let n = inner().filter(|n| n.name == "object" && n.depth == t.depth + 1).count();
                m.layers.push(vec![name, "objects".into(), String::new(), n.to_string()]);
            }
            "imagelayer" => m.layers.push(vec![name, "image".into(), String::new(), String::new()]),
            "group" => m.layers.push(vec![name, "group".into(), String::new(), String::new()]),
            "property" if t.depth == 2 => {
                m.facts.push(("property", format!("{} = {}", name, t.get("value").unwrap_or(""))));
            }
            _ => {}
        }
    }
    Some(m)
}

fn map_facts(m: &mut Map, orientation: &str, size: (u64, u64), tile: (u64, u64), infinite: bool, order: Option<&str>) {
    m.facts.push(("orientation", orientation.to_string()));
    let size = if infinite { "infinite".to_string() } else { format!("{} × {} tiles", size.0, size.1) };
    m.facts.push(("map size", size.clone()));
    m.facts.push(("tile size", format!("{} × {} px", tile.0, tile.1)));
    if let Some(o) = order {
        m.facts.push(("render order", o.to_string()));
    }
    m.lead = vec![orientation.to_string(), size];
}

fn tileset_facts(m: &mut Map, name: Option<&str>, tw: u64, th: u64, count: u64, columns: u64) {
    if let Some(n) = name.filter(|n| !n.is_empty()) {
        m.facts.push(("name", n.to_string()));
        m.lead.push(n.to_string());
    }
    m.facts.push(("tile size", format!("{tw} × {th} px")));
    m.facts.push(("tiles", count.to_string()));
    if columns > 0 {
        m.facts.push(("columns", columns.to_string()));
    }
    m.lead.push(util::counted(count as usize, "tile", "tiles"));
}

fn version_facts(m: &mut Map, tiled: Option<&str>, format: Option<&str>) {
    if let Some(v) = tiled {
        m.facts.push(("written by", format!("Tiled {v}")));
    }
    if let Some(v) = format {
        m.facts.push(("format version", v.to_string()));
    }
}

fn json_layers(m: &mut Map, layers: &Value, depth: usize) {
    for l in layers.as_array().into_iter().flatten() {
        let name = format!("{}{}", "  ".repeat(depth), l["name"].as_str().unwrap_or(""));
        match l["type"].as_str().unwrap_or("") {
            "tilelayer" => {
                let size = format!("{} × {}", l["width"].as_u64().unwrap_or(0), l["height"].as_u64().unwrap_or(0));
                m.layers.push(vec![name, "tiles".into(), size, String::new()]);
            }
            "objectgroup" => {
                let n = l["objects"].as_array().map_or(0, Vec::len);
                m.layers.push(vec![name, "objects".into(), String::new(), n.to_string()]);
            }
            "group" => {
                m.layers.push(vec![name, "group".into(), String::new(), String::new()]);
                if depth < 16 {
                    json_layers(m, &l["layers"], depth + 1);
                }
            }
            kind => m.layers.push(vec![name, kind.trim_end_matches("layer").to_string(), String::new(), String::new()]),
        }
    }
}

fn json_map(j: &Value) -> Option<Map> {
    let mut m = Map::default();
    let num = |k: &str| j[k].as_u64().unwrap_or(0);
    let text = |v: &Value| v.as_str().map(str::to_string).or_else(|| v.as_f64().map(|f| f.to_string()));
    if j["type"] == "tileset" || (j.get("tilecount").is_some() && j.get("layers").is_none()) {
        tileset_facts(
            &mut m,
            j["name"].as_str(),
            num("tilewidth"),
            num("tileheight"),
            num("tilecount"),
            num("columns"),
        );
        if let Some(src) = j["image"].as_str() {
            m.facts.push(("image", src.to_string()));
        }
    } else {
        j.get("orientation")?;
        map_facts(
            &mut m,
            j["orientation"].as_str().unwrap_or("unknown"),
            (num("width"), num("height")),
            (num("tilewidth"), num("tileheight")),
            j["infinite"] == true,
            j["renderorder"].as_str(),
        );
        json_layers(&mut m, &j["layers"], 0);
        for t in j["tilesets"].as_array().into_iter().flatten() {
            let gid = t["firstgid"].as_u64().unwrap_or(0);
            m.tilesets.push(match t["source"].as_str() {
                Some(s) => format!("{s} (from gid {gid})"),
                None => format!("{} (embedded, from gid {gid})", t["name"].as_str().unwrap_or("unnamed")),
            });
        }
        for p in j["properties"].as_array().into_iter().flatten() {
            let v = text(&p["value"]).unwrap_or_else(|| p["value"].to_string());
            m.facts.push(("property", format!("{} = {v}", p["name"].as_str().unwrap_or(""))));
        }
    }
    version_facts(&mut m, j["tiledversion"].as_str(), text(&j["version"]).as_deref());
    Some(m)
}

/// An LDtk project: its levels, each with its size and layers.
fn ldtk(j: &Value, doc: Doc) -> Option<Doc> {
    let header = j.get("__header__")?;
    let mut doc = doc;
    if let Some(v) = header["appVersion"].as_str() {
        doc = doc.meta("written by", format!("LDtk {v}"));
    }
    if let Some(v) = j["jsonVersion"].as_str() {
        doc = doc.meta("format version", v);
    }
    if let Some(v) = j["worldLayout"].as_str() {
        doc = doc.meta("world layout", v);
    }
    // A multi-world project keeps its levels in each world; a level
    // kept in a file of its own (.ldtkl) is that one level.
    let worlds = j["worlds"].as_array().filter(|w| !w.is_empty());
    let alone = j.get("levels").is_none() && j.get("layerInstances").is_some();
    let levels: Vec<&Value> = match worlds {
        Some(w) => w.iter().flat_map(|w| w["levels"].as_array().into_iter().flatten()).collect(),
        None if alone => vec![j],
        None => j["levels"].as_array().into_iter().flatten().collect(),
    };
    if alone {
        doc = doc.meta("kind", "one level of a project, kept in a file of its own");
    }
    if let Some(w) = worlds {
        doc = doc.meta("worlds", w.len().to_string());
    }
    let defs = &j["defs"];
    for (k, key) in [
        ("layer definitions", "layers"),
        ("entity definitions", "entities"),
        ("tilesets", "tilesets"),
        ("enums", "enums"),
    ] {
        if let Some(a) = defs[key].as_array() {
            doc = doc.meta(k, a.len().to_string());
        }
    }
    let sets: Vec<&str> =
        defs["tilesets"].as_array().into_iter().flatten().filter_map(|t| t["relPath"].as_str()).collect();
    if !sets.is_empty() {
        doc = doc.meta("tileset images", sets.join(", "));
    }
    if j["externalLevels"] == true {
        doc = doc.note("the levels are kept in files of their own (.ldtkl): their layers are not in this file");
    }
    let rows: Vec<Vec<String>> = levels
        .iter()
        .map(|l| {
            let layers = l["layerInstances"].as_array();
            let entities: usize =
                layers.into_iter().flatten().map(|i| i["entityInstances"].as_array().map_or(0, Vec::len)).sum();
            vec![
                l["identifier"].as_str().unwrap_or("").to_string(),
                format!("{} × {} px", l["pxWid"].as_i64().unwrap_or(0), l["pxHei"].as_i64().unwrap_or(0)),
                layers.map_or(String::new(), |a| a.len().to_string()),
                layers.map_or(String::new(), |_| entities.to_string()),
            ]
        })
        .collect();
    let lead = format!("{} · {}", doc.summary, util::counted(rows.len(), "level", "levels"));
    Some(
        doc.meta("levels", rows.len().to_string())
            .summary(lead)
            .body(table(&["level", "size", "layers", "entities"], rows)),
    )
}

pub(super) fn read(id: &str, src: &Src) -> Result<Doc, String> {
    let mut doc = src.doc(id);
    // A map is one document: all of it or none (a project of large
    // levels runs to many megabytes).
    if !src.whole() {
        return Ok(src.bytes_view(doc.note("the map is longer than the 64 MB that are read as one document")));
    }
    let text = util::decode(&src.head).0;
    let start = text.trim_start();
    let m = if start.starts_with('<') {
        xml_map(start).ok_or("no map or tileset element opens the document")?
    } else {
        let j: Value = serde_json::from_str(start).map_err(|e| format!("the JSON does not parse: {e}"))?;
        if id == "ldtk" || j.get("__header__").is_some() {
            return ldtk(&j, src.doc("ldtk")).ok_or_else(|| "no LDtk header is in the document".into());
        }
        json_map(&j).ok_or("the document holds no map's orientation and no tileset")?
    };
    doc = doc.meta("syntax", if start.starts_with('<') { "XML" } else { "JSON" });
    for (k, v) in &m.facts {
        doc = doc.meta(*k, v);
    }
    if !m.tilesets.is_empty() {
        doc = doc.meta("tilesets", m.tilesets.join(", "));
    }
    let mut lead = vec![doc.summary.clone()];
    lead.extend(m.lead);
    if !m.layers.is_empty() {
        lead.push(util::counted(m.layers.len(), "layer", "layers"));
        doc =
            doc.meta("layers", m.layers.len().to_string()).body(table(&["layer", "kind", "size", "objects"], m.layers));
    }
    Ok(doc.summary(lead.join(" · ")).note("the tiles are pictures in other files: the map is described, not drawn"))
}

#[cfg(test)]
mod tests {
    use crate::game::probe::{cuts, said, view};

    const TMX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<map version="1.10" tiledversion="1.10.2" orientation="orthogonal" renderorder="right-down" width="30" height="20" tilewidth="16" tileheight="16" infinite="0">
 <properties><property name="music" value="cave &amp; rain"/></properties>
 <tileset firstgid="1" source="terrain.tsx"/>
 <tileset firstgid="257" name="props" tilewidth="16" tileheight="16" tilecount="4" columns="2">
  <image source="props.png" width="32" height="32"/>
  <tile id="0"><objectgroup><object id="1" x="0" y="0"/></objectgroup></tile>
 </tileset>
 <!-- <layer name="ghost"/> -->
 <layer id="1" name="Ground" width="30" height="20"><data encoding="csv">1,2,3</data></layer>
 <objectgroup id="2" name="Spawns"><object id="1" x="1" y="2"/><object id="2" x="3" y="4"/></objectgroup>
 <group id="3" name="Sky"><imagelayer id="4" name="Clouds"/></group>
</map>"#;

    const TMJ: &str = r#"{"height":4,"width":6,"infinite":false,"orientation":"isometric","tilewidth":64,"tileheight":32,
 "tiledversion":"1.9.0","version":"1.9","type":"map",
 "layers":[{"name":"Floor","type":"tilelayer","width":6,"height":4,"data":[0]},
           {"name":"Things","type":"objectgroup","objects":[{"id":1}]}],
 "tilesets":[{"firstgid":1,"source":"iso.tsj"}]}"#;

    const LDTK: &str = r#"{"__header__":{"fileType":"LDtk Project JSON","app":"LDtk","appVersion":"1.5.3"},
 "jsonVersion":"1.5.3","worldLayout":"GridVania","externalLevels":false,
 "defs":{"layers":[{},{}],"entities":[{}],"tilesets":[{"relPath":"atlas/tiles.png"}],"enums":[]},
 "levels":[{"identifier":"Entrance","pxWid":256,"pxHei":128,
   "layerInstances":[{"__identifier":"Entities","entityInstances":[{},{}]},{"__identifier":"Tiles","entityInstances":[]}]},
  {"identifier":"Cave","pxWid":512,"pxHei":256,"layerInstances":null}],"worlds":[]}"#;

    fn says(name: &str, text: &str, lines: &[&str]) {
        let out = said(name, text.as_bytes());
        for l in lines {
            assert!(out.contains(l), "{name}: no {l:?} in\n{out}");
        }
        cuts(name, text.as_bytes());
    }

    #[test]
    fn a_tiled_map_lists_its_layers_and_tilesets() {
        says(
            "cave.tmx",
            TMX,
            &[
                "[tiled-map -> tiled-map] Tiled map · orthogonal · 30 × 20 tiles · 4 layers",
                "syntax: XML",
                "tile size: 16 × 16 px",
                "written by: Tiled 1.10.2",
                "property: music = cave & rain",
                "tilesets: terrain.tsx (from gid 1), props (embedded, from gid 257)",
                "    Ground | tiles | 30 × 20 | ",
                "    Spawns | objects |  | 2",
                "    Sky | group |  | ",
                "    Clouds | image |  | ",
            ],
        );
        // A translation memory keeps the extension: only a map is a map.
        assert_ne!(
            view("a.tmx", b"<?xml version=\"1.0\"?>\n<tmx version=\"1.4\"><header/><body/></tmx>").0,
            "tiled-map"
        );
        says(
            "iso.tmj",
            TMJ,
            &[
                "[tiled-map -> tiled-map] Tiled map · isometric · 6 × 4 tiles · 2 layers",
                "syntax: JSON",
                "tilesets: iso.tsj (from gid 1)",
                "    Things | objects |  | 1",
            ],
        );
        assert_eq!(view("iso.json", TMJ.as_bytes()).0, "tiled-map");
    }

    #[test]
    fn a_tileset_and_an_ldtk_project_say_what_they_hold() {
        let tsx = r#"<?xml version="1.0"?><tileset version="1.10" tiledversion="1.10.2" name="terrain" tilewidth="16" tileheight="16" tilecount="256" columns="16"><image source="terrain.png" width="256" height="256"/></tileset>"#;
        says(
            "terrain.tsx",
            tsx,
            &[
                "[tiled-tileset -> tiled-tileset] Tiled tileset · terrain · 256 tiles",
                "columns: 16",
                "image: terrain.png",
            ],
        );
        // A TSX source file stays code.
        assert_eq!(view("App.tsx", b"export const App = () => <div>hi</div>;\n").0, "tsx");
        says(
            "world.ldtk",
            LDTK,
            &[
                "[ldtk -> ldtk] LDtk project · 2 levels",
                "written by: LDtk 1.5.3",
                "world layout: GridVania",
                "tileset images: atlas/tiles.png",
                "    Entrance | 256 × 128 px | 2 | 2",
                "    Cave | 512 × 256 px |  | ",
            ],
        );
    }
}
