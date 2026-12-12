//! The `archive` pack's formats: one registry line each, like the core
//! table's (`registry.rs`). An extension has one owner in the whole
//! registry; a format with none is named by its content alone.

#[allow(unused_imports)]
use crate::registry::{Family, Format, f};

pub const FORMATS: &[Format] = &[];

/// Whole file names that are a format of this pack: lowercase,
/// `(name, format id)`.
pub const NAMES: &[(&str, &str)] = &[];
