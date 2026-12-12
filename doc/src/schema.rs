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

/// The most members one archive enumeration keeps. The listing wall is
/// the row cap, so an archive walk stops keeping members there too —
/// and keeps walking to count them and sum their sizes, so the true
/// totals stand: a 2 GB ZIP of tens of millions of directory records
/// costs memory like a 20 000-member one, never like its file.
pub const MEMBER_CAP: usize = ROW_CAP;

/// The most chars one *field* of a document holds: a name, a cell, a
/// label, a note, a reason. Content — text, pages, cues — keeps its own,
/// larger cap; a field past this one says its head and its tail, never
/// its whole length, so no single string is a wall in the window.
pub const FIELD_CAP: usize = 400;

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

    /// The document with every field a window draws bounded: no name,
    /// cell, label or note is a wall — each is at most [`FIELD_CAP`]
    /// chars, head and tail when it was longer. Content (text, pages,
    /// cues, a picture's source) keeps its own cap and stands. Every
    /// reader's answer goes through this before it is shown, whatever
    /// the file made it hold.
    pub fn bounded(mut self) -> Self {
        self.path = clip(&self.path, FIELD_CAP);
        self.name = clip(&self.name, FIELD_CAP);
        self.format = clip(&self.format, FIELD_CAP);
        self.family = clip(&self.family, FIELD_CAP);
        self.mime = clip(&self.mime, FIELD_CAP);
        self.summary = clip(&self.summary, FIELD_CAP);
        for m in &mut self.meta {
            m.k = clip(&m.k, FIELD_CAP);
            m.v = clip(&m.v, FIELD_CAP);
        }
        for n in &mut self.notes {
            *n = clip(n, FIELD_CAP);
        }
        bounded_body(&mut self.body);
        self
    }
}

/// Every field of a body bounded, by kind. A body that is content (text,
/// a markdown source, a page, a cue, a diff line, hexdump lines) stands
/// as it is — its own cap is its bound; a picture's or a page's source
/// path stands too, for the window to serve. The match is exhaustive:
/// a body kind added without a decision here does not compile.
fn bounded_body(body: &mut Body) {
    match body {
        Body::Text { lang, .. } => {
            if let Some(l) = lang {
                *l = clip(l, FIELD_CAP);
            }
        }
        Body::Markdown { .. } | Body::Html { .. } | Body::Image { .. } | Body::Hex { .. } | Body::Pages { .. } => {}
        Body::Audio { codec, .. } | Body::Video { codec, .. } => *codec = clip(codec, FIELD_CAP),
        Body::Table { columns, rows, .. } => {
            for c in columns.iter_mut() {
                *c = clip(c, FIELD_CAP);
            }
            for row in rows.iter_mut() {
                for cell in row.iter_mut() {
                    *cell = clip(cell, FIELD_CAP);
                }
            }
        }
        Body::Tree { nodes } => {
            for n in nodes.iter_mut() {
                n.label = clip(&n.label, FIELD_CAP);
                n.value = clip(&n.value, FIELD_CAP);
            }
        }
        Body::Archive { entries, peek } => {
            for e in entries.iter_mut() {
                e.name = clip(&e.name, FIELD_CAP);
                e.method = clip(&e.method, FIELD_CAP);
                e.note = clip(&e.note, FIELD_CAP);
            }
            if let Some(p) = peek {
                p.name = clip(&p.name, FIELD_CAP);
            }
        }
        Body::Sheets { sheets } => {
            for s in sheets.iter_mut() {
                s.name = clip(&s.name, FIELD_CAP);
                s.note = clip(&s.note, FIELD_CAP);
                for c in s.columns.iter_mut() {
                    *c = clip(c, FIELD_CAP);
                }
                for cell in s.rows.iter_mut().flatten() {
                    *cell = clip(cell, FIELD_CAP);
                }
                for f in s.formulas.iter_mut() {
                    f.text = clip(&f.text, FIELD_CAP);
                }
            }
        }
        Body::Cues { cues } => {
            for c in cues.iter_mut() {
                c.at = clip(&c.at, FIELD_CAP);
                c.to = clip(&c.to, FIELD_CAP);
            }
        }
        Body::Cards { cards } => {
            for c in cards.iter_mut() {
                c.kind = clip(&c.kind, FIELD_CAP);
                c.title = clip(&c.title, FIELD_CAP);
                for l in c.lines.iter_mut() {
                    *l = clip(l, FIELD_CAP);
                }
            }
        }
        Body::Diff { hunks } => {
            for h in hunks.iter_mut() {
                h.header = clip(&h.header, FIELD_CAP);
                for l in h.lines.iter_mut() {
                    l.sign = clip(&l.sign, FIELD_CAP);
                }
            }
        }
        Body::Sections { sections } => {
            for s in sections.iter_mut() {
                s.name = clip(&s.name, FIELD_CAP);
                s.note = clip(&s.note, FIELD_CAP);
            }
        }
        Body::Font { families, style, .. } => {
            for f in families.iter_mut() {
                *f = clip(f, FIELD_CAP);
            }
            *style = clip(style, FIELD_CAP);
        }
        Body::None => {}
        Body::Unsupported { why, preview } => {
            *why = clip(why, FIELD_CAP);
            if let Some(p) = preview {
                let mut inner = std::mem::replace(p, Box::new(Body::None));
                bounded_body(&mut inner);
                **p = *inner;
            }
        }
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
    /// A workbook: every sheet, one tab each.
    Sheets {
        sheets: Vec<Sheet>,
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
    /// A font: its names, and `src` — the font as the window loads it to
    /// draw the sample in the font itself, a `data:` URL (empty: the engine
    /// cannot draw this kind, so only its names are shown).
    Font {
        families: Vec<String>,
        #[serde(default)]
        style: String,
        #[serde(default)]
        glyphs: u32,
        #[serde(default)]
        upem: u16,
        #[serde(default)]
        src: String,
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

/// One sheet of a workbook: its cells where the sheet has them (row 1 is
/// `rows[0]`, column `A` is a row's first cell).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    pub name: String,
    /// The columns' letters.
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Rows in the whole sheet (the rows may be cut).
    #[serde(default)]
    pub total: usize,
    /// Hidden in its workbook.
    #[serde(default)]
    pub hidden: bool,
    /// Merged cells: `[row, column, rows, columns]`, counted from 0.
    #[serde(default)]
    pub merges: Vec<[u32; 4]>,
    /// The formulas behind computed cells.
    #[serde(default)]
    pub formulas: Vec<Formula>,
    /// What the reader noticed of this sheet: rows cut, formulas counted.
    #[serde(default)]
    pub note: String,
}

/// The formula behind one cell (`row` and `col` counted from 0).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Formula {
    pub row: u32,
    pub col: u32,
    pub text: String,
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

/// One archive enumeration's finding: the members kept for the listing
/// (at most [`MEMBER_CAP`]) and the archive's true count and sums. The
/// walk past the cap knows every member's size without keeping it, so a
/// huge listing costs memory like a small one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    /// The kept members, in file order, at most [`MEMBER_CAP`].
    pub entries: Vec<Entry>,
    /// How many members the archive holds, true past the cap.
    pub members: usize,
    /// The true sum of the members' sizes.
    pub size: u64,
    /// The true sum of the members' packed sizes.
    pub packed: u64,
}

impl Listing {
    /// A finding of a listing that is already whole: a lone compressed
    /// stream's one member, or an ISO's walk (bounded by its own row and
    /// depth limits).
    pub fn of(entries: Vec<Entry>) -> Self {
        let size = entries.iter().map(|e| e.size).sum();
        let packed = entries.iter().map(|e| e.packed).sum();
        let members = entries.len();
        Self { entries, members, size, packed }
    }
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

/// `s` as a field: whole when it fits `max` chars, else its head and its
/// tail around an ellipsis, cut on character boundaries. A wall of text
/// is no field's content — the two ends stay visible, the wall itself
/// never reaches the window. Even a budget of one is an ellipsis, never
/// a panic.
pub fn clip(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let keep = max.saturating_sub(1); // the ellipsis is one char
    let head = keep / 2;
    let tail = keep - head;
    let chars: Vec<char> = s.chars().collect();
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(chars[n - tail..].iter());
    out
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

    /// A field as the window shows it: whole when it fits, else its head
    /// and its tail around an ellipsis — never its whole length.
    #[test]
    fn a_clipped_field_keeps_its_head_and_its_tail() {
        assert_eq!(clip("/a/b.md", 200), "/a/b.md", "a field that fits stands whole");
        let long = format!("/{}é", "a".repeat(500));
        let s = clip(&long, 100);
        assert_eq!(s.chars().count(), 100, "the shown field is bounded: {s}");
        assert!(s.starts_with('/'), "{s}");
        assert!(s.contains('…'), "{s}");
        assert!(s.ends_with('é'), "the tail is the field's own end: {s}");
        assert_eq!(clip(&long, 1), "…", "even a budget of one is an ellipsis, never a panic");
        assert_eq!(clip("", 10), "", "nothing to clip");
    }

    /// The net: every field of a document is bounded — name, cells,
    /// labels, values, meta, notes — while content (a page of text)
    /// stands whole. A wall in any one of them never reaches the window.
    #[test]
    fn bounded_bounds_every_field_and_leaves_content_alone() {
        let wall = "w".repeat(5_000);
        let page = "t".repeat(5_000);
        let doc = Doc {
            name: wall.clone(),
            summary: wall.clone(),
            meta: vec![Meta::new(wall.clone(), wall.clone())],
            notes: vec![wall.clone()],
            body: Body::Table { columns: vec![wall.clone()], rows: vec![vec![wall.clone()]], total: 1, mono: false },
            ..Default::default()
        };
        let d = doc.bounded();
        let fields = [
            d.name,
            d.summary,
            d.meta[0].k.clone(),
            d.meta[0].v.clone(),
            d.notes[0].clone(),
            match &d.body {
                Body::Table { columns, rows, .. } => {
                    assert_eq!(columns[0].chars().count(), FIELD_CAP);
                    assert!(rows[0][0].chars().count() <= FIELD_CAP, "a cell is a field");
                    assert!(rows[0][0].starts_with('w') && rows[0][0].ends_with('w'), "head and tail");
                    rows[0][0].clone()
                }
                other => panic!("{other:?}"),
            },
        ];
        for f in fields {
            assert!(f.chars().count() <= FIELD_CAP, "bounded: {f}");
            assert!(f.contains('…'), "says where it was cut: {f}");
        }
        // Content stands: a 5 KB page of text is no field, and its cap is
        // TEXT_CAP's, not FIELD_CAP's.
        let doc =
            Doc { body: Body::Text { text: page.clone(), lang: None, mono: false, lines: 0 }, ..Default::default() };
        let d = doc.bounded();
        match d.body {
            Body::Text { text, .. } => assert_eq!(text, page, "content is not a field"),
            other => panic!("{other:?}"),
        }
    }

    /// A tree's keys and values, a refusal's reason, an archive's member
    /// names: every field kind the net knows is bounded.
    #[test]
    fn bounded_reaches_every_body_kind() {
        let wall = "k".repeat(5_000);
        let doc = Doc {
            body: Body::Tree { nodes: vec![Node::new(0, wall.clone(), wall.clone()), Node::new(1, "small", "value")] },
            ..Default::default()
        };
        let d = doc.bounded();
        match d.body {
            Body::Tree { nodes } => {
                assert!(nodes[0].label.chars().count() <= FIELD_CAP);
                assert!(nodes[0].value.chars().count() <= FIELD_CAP);
                assert_eq!((nodes[1].label.as_str(), nodes[1].value.as_str()), ("small", "value"));
            }
            other => panic!("{other:?}"),
        }
        let doc = Doc {
            body: Body::Unsupported {
                why: wall.clone(),
                preview: Some(Box::new(Body::Table {
                    columns: vec![wall.clone()],
                    rows: vec![vec![wall.clone()]],
                    total: 1,
                    mono: false,
                })),
            },
            ..Default::default()
        };
        let d = doc.bounded();
        match d.body {
            Body::Unsupported { why, preview } => {
                assert!(why.chars().count() <= FIELD_CAP, "a reason is a field");
                let preview = *preview.expect("the preview stands");
                match preview {
                    Body::Table { rows, .. } => assert!(rows[0][0].chars().count() <= FIELD_CAP),
                    other => panic!("{other:?}"),
                }
            }
            other => panic!("{other:?}"),
        }
    }
}
