//! Maps and geodata: the `geo` family's reader. The file is loaded as
//! every `sci` file is ([`crate::sci::Src`]); `geo_vec` reads the
//! formats written as text, `geo_bin` the binary ones, the grids and
//! the small files that place a picture on the earth. Each draws its
//! geometry through [`crate::geo_map::Map`].

use crate::schema::Doc;
use std::path::Path;

/// Read a file of the `geo` family.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::sci::open(path, format, "geojson", |id, doc, src| {
        Some(match id {
            id if crate::geo_vec::IDS.contains(&id) => crate::geo_vec::view(id, doc, src),
            id if crate::geo_bin::IDS.contains(&id) => crate::geo_bin::view(id, doc, src),
            _ => return None,
        })
    })
}
