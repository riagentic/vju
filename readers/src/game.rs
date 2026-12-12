//! Games and emulation: the `game` family's reader.

use crate::schema::{Body, Doc};
use crate::{registry, util};
use std::path::Path;

/// Read a file of the `game` family.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("bin").unwrap());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    Ok(fmt
        .doc(path)
        .meta("size", util::size(size))
        .body(Body::unsupported(format!("{}: this reader has no view of it yet", fmt.label()))))
}
