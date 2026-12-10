//! What a reader hands the view: one document, already parsed.
//!
//! The view never opens the file: it shows exactly this. Every reader
//! emits one `Doc` as JSON on stdout and exits 0; a refusal is
//! `{"error": "why"}` and exit 1. Text is capped by [`TEXT_CAP`], so a
//! 2 GB log costs the view no more than a small one.

use serde::{Deserialize, Serialize};

/// The most text one reader sends (a page of it is shown; the rest is
/// noted as cut). Bytes, after decoding.
pub const TEXT_CAP: usize = 2 * 1024 * 1024;

/// The most rows one reader sends (CSV, archive listings, hexdump).
pub const ROW_CAP: usize = 20_000;

/// One key/value line of metadata, in the order the reader wants it read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub k: String,
    pub v: String,
}

impl Meta {
    pub fn new(k: impl Into<String>, v: impl Into<String>) -> Self {
        Self { k: k.into(), v: v.into() }
    }
}

/// A document as the view shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Doc {
    /// The absolute path read.
    pub path: String,
    /// The file's name.
    pub name: String,
    /// The format the reader confirmed (`png`, `markdown`, `xlsx`…).
    pub format: String,
    /// The reader family (`img`, `text`, `office`…): which util produced this.
    pub family: String,
    pub mime: String,
    /// One line under the title.
    pub summary: String,
    pub size: u64,
    pub meta: Vec<Meta>,
    pub body: Body,
    /// What the reader noticed: a wrong extension, a cut file, a limit hit.
    pub notes: Vec<String>,
}

impl Doc {
    /// A document of `family`/`format` for `path`, its size read.
    pub fn new(path: &std::path::Path, format: &str, family: &str, mime: &str) -> Self {
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        Self {
            path: path.to_string_lossy().into_owned(),
            name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            format: format.into(),
            family: family.into(),
            mime: mime.into(),
            size,
            ..Self::default()
        }
    }

    pub fn meta(mut self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.meta.push(Meta::new(k, v));
        self
    }

    pub fn note(mut self, why: impl Into<String>) -> Self {
        self.notes.push(why.into());
        self
    }

    pub fn body(mut self, body: Body) -> Self {
        self.body = body;
        self
    }

    pub fn summary(mut self, s: impl Into<String>) -> Self {
        self.summary = s.into();
        self
    }
}

/// The kind of content, and what showing it needs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Body {
    /// Plain text: source code, logs, config.
    Text {
        text: String,
        #[serde(default)]
        lang: Option<String>,
        #[serde(default)]
        mono: bool,
        /// Lines in the whole file (the text may be cut).
        #[serde(default)]
        lines: usize,
    },
    /// Markdown source: the view renders it with `kit::Markdown`.
    Markdown {
        source: String,
    },
    /// A whole HTML document, shown in a sandboxed frame.
    Html {
        html: String,
    },
    /// A picture: an absolute path the window serves, or a `data:` URL.
    Image {
        src: String,
        width: u32,
        height: u32,
        #[serde(default)]
        frames: u32,
    },
    Audio {
        src: String,
        #[serde(default)]
        duration_ms: u64,
        #[serde(default)]
        codec: String,
    },
    Video {
        src: String,
        #[serde(default)]
        width: u32,
        #[serde(default)]
        height: u32,
        #[serde(default)]
        duration_ms: u64,
        #[serde(default)]
        codec: String,
    },
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
        /// Rows in the whole file (the rows may be cut).
        #[serde(default)]
        total: usize,
        #[serde(default)]
        mono: bool,
    },
    /// Nested structure: JSON, XML, TOML, YAML, an archive's tree.
    Tree {
        nodes: Vec<Node>,
    },
    Archive {
        entries: Vec<Entry>,
        /// A small member that explains the archive: a package's manifest.
        #[serde(default)]
        peek: Option<Peek>,
    },
    Hex {
        lines: Vec<String>,
        #[serde(default)]
        start: u64,
        #[serde(default)]
        total: u64,
    },
    /// A PDF's pages, as text.
    Pages {
        pages: Vec<Page>,
    },
    /// Subtitles: SRT, VTT, ASS.
    Cues {
        cues: Vec<Cue>,
    },
    /// iCalendar and vCard: one card each.
    Cards {
        cards: Vec<Card>,
    },
    Diff {
        hunks: Vec<Hunk>,
    },
    /// WASM sections, or another binary format's parts.
    Sections {
        sections: Vec<Section>,
    },
    Font {
        families: Vec<String>,
        #[serde(default)]
        style: String,
        #[serde(default)]
        glyphs: u32,
        #[serde(default)]
        upem: u16,
    },
    /// Nothing to show beyond the metadata.
    #[default]
    None,
    /// Read, but the window has no way to show it: the reason, and
    /// whatever of the file's own bytes can still be shown.
    Unsupported {
        why: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preview: Option<Box<Body>>,
    },
}

impl Body {
    /// A refusal with no preview yet (the window fills in the bytes).
    pub fn unsupported(why: impl Into<String>) -> Self {
        Self::Unsupported { why: why.into(), preview: None }
    }
}

/// One row of a tree, at `depth` (0 is a root).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub depth: usize,
    pub label: String,
    #[serde(default)]
    pub value: String,
}

impl Node {
    pub fn new(depth: usize, label: impl Into<String>, value: impl Into<String>) -> Self {
        Self { depth, label: label.into(), value: value.into() }
    }
}

/// One member of an archive.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub packed: u64,
    #[serde(default)]
    pub method: String,
    /// For a nested reader: the member's text, if it was read.
    #[serde(default)]
    pub note: String,
}

/// Text of one member, read to explain an archive or package.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Peek {
    pub name: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub index: usize,
    pub text: String,
    /// A picture of the page the window serves (a PDF or PostScript page).
    #[serde(default)]
    pub image: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub at: String,
    pub to: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub kind: String,
    pub title: String,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hunk {
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DiffLine {
    /// `+`, `-`, ` ` or `\`.
    pub sign: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub name: String,
    pub offset: u64,
    pub size: u64,
    #[serde(default)]
    pub note: String,
}

/// `512 B`, `3.4 KB`, `1.2 MB`: what a person reads, not raw bytes.
pub fn human_size(n: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", UNITS[u])
}

/// Seconds since 1970 as `2026-12-04 09:30:00 UTC`.
pub fn utc(secs: i64) -> String {
    // Days to a civil date (H. Hinnant's `civil_from_days`).
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC", rem / 3600, rem / 60 % 60, rem % 60)
}

/// Milliseconds as `1:02` (or `3.250 s` under a minute).
pub fn duration(ms: u64) -> String {
    if ms < 60_000 {
        return format!("{:.3} s", ms as f64 / 1000.0);
    }
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_utc_dates() {
        assert_eq!(utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc(1_796_376_600), "2026-12-04 09:30:00 UTC");
        assert_eq!(utc(951_782_400), "2000-02-29 00:00:00 UTC");
    }
}
