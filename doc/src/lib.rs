//! What the view and its readers share: the document a reader hands the
//! view ([`schema`]) and every format the readers know ([`registry`]).
//! Pure data and pure functions: no I/O, no heavy dependency.

pub mod highlight;
pub mod markdown;
pub mod packs;
pub mod registry;
pub mod schema;
pub mod source;

pub use registry::Family;
pub use schema::{
    Body, Card, Cue, DiffLine, Doc, Entry, Hunk, Meta, Node, Page, Peek, Section, clip, duration, human_size, utc,
};
