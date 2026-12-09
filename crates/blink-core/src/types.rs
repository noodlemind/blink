use std::path::PathBuf;

use crate::frontmatter::PropOp;

/// Parsed entry from a Markdown daily outliner file or permanent Zettel note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub docid: String,
    pub title: String,
    pub body: String,
    pub path: PathBuf,
    pub line_start: u32,
    pub line_end: u32,
    pub created_at: String,
}

/// A single bullet/block node in a Markdown file, preserving parent-child indentation hierarchy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockNode {
    pub line: u32,
    pub parent_line: Option<u32>,
    pub depth: u32,
    pub text: String,
    pub docid: String,
}

/// Kind of link extracted from Markdown text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    Wikilink,
    Tag,
    Mention,
}

/// A `[[wikilink]]` or `#tag` reference extracted from Markdown text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedLink {
    pub target: String,
    pub display: Option<String>,
    pub kind: LinkKind,
}

/// Parsed YAML frontmatter metadata from a permanent Zettel note (`notes/*.md`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteFrontmatter {
    pub id: Option<String>,
    pub title: Option<String>,
    pub created: Option<String>,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
}

/// How captured text is formatted before appending to Markdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureMode {
    /// Prefix the root line with `HH:MM ` (local clock).
    Timestamped,
    /// Write normalized text verbatim (still ensures bullet formatting in daily outliner files).
    Raw,
}

/// Where [`crate::ports::CapturePort::capture`] writes the captured text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CaptureTarget {
    /// Append a top-level bullet block to today's `YYYY-MM-DD.md`.
    #[default]
    Today,
    /// Append a top-level bullet block to a specific daily note (`YYYY-MM-DD.md`).
    Date(chrono::NaiveDate),
    /// Append a nested child bullet underneath `parent_line` in `path`.
    UnderBlock { path: PathBuf, parent_line: u32 },
    /// Append to a specific Markdown file (such as a permanent Zettel in `notes/`).
    Note(PathBuf),
}

/// Input to [`crate::ports::CapturePort::capture`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureRequest {
    pub text: String,
    pub mode: CaptureMode,
    pub target: CaptureTarget,
}

impl CaptureRequest {
    pub fn timestamped(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            mode: CaptureMode::Timestamped,
            target: CaptureTarget::Today,
        }
    }

    pub fn raw(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            mode: CaptureMode::Raw,
            target: CaptureTarget::Today,
        }
    }

    pub fn with_target(mut self, target: CaptureTarget) -> Self {
        self.target = target;
        self
    }
}

/// Receipt returned after appending an entry to Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureRecord {
    pub id: String,
    pub docid: String,
    pub timestamp: String,
    pub filepath: PathBuf,
    pub line_start: u32,
    pub line_end: u32,
    pub note_text: String,
    pub rev: String,
}

/// Target selector for [`crate::ports::ReadPort::read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadTarget {
    /// Locate an entry by its 6-hex `docid` (with or without leading `#`).
    DocId(String),
    /// Locate a structured note by its frontmatter `id`.
    StableId(String),
    /// Read a 1-based inclusive line range `[line_start, line_end]` from a notebook file.
    LineRange {
        path: PathBuf,
        line_start: u32,
        line_end: u32,
    },
    /// Read an entire notebook Markdown file.
    File(PathBuf),
}

/// Input to [`crate::ports::ReadPort::read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRequest {
    pub target: ReadTarget,
    /// Number of surrounding lines to include before and after the target (ignored for `File`).
    pub context: u32,
}

impl ReadRequest {
    pub fn docid(id: impl Into<String>, context: u32) -> Self {
        Self {
            target: ReadTarget::DocId(id.into()),
            context,
        }
    }

    pub fn stable_id(id: impl Into<String>) -> Self {
        Self {
            target: ReadTarget::StableId(id.into()),
            context: 0,
        }
    }

    pub fn line_range(
        path: impl Into<PathBuf>,
        line_start: u32,
        line_end: u32,
        context: u32,
    ) -> Self {
        Self {
            target: ReadTarget::LineRange {
                path: path.into(),
                line_start,
                line_end,
            },
            context,
        }
    }

    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self {
            target: ReadTarget::File(path.into()),
            context: 0,
        }
    }
}

/// Output from [`crate::ports::ReadPort::read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadResult {
    pub docid: Option<String>,
    pub path: PathBuf,
    pub rel_path: String,
    pub stable_id: Option<String>,
    pub rev: String,
    pub line_start: u32,
    pub line_end: u32,
    pub body: String,
}

/// Scope for [`crate::ports::FindPort::find`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindScope {
    /// Literal/boolean text search (`OR` and `-negation` supported).
    Text(String),
    /// Chronological listing within the past `days` days.
    Recent { days: u32 },
}

/// Input to [`crate::ports::FindPort::find`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindQuery {
    pub scope: FindScope,
    pub limit: u32,
}

impl FindQuery {
    pub fn text(query: impl Into<String>, limit: u32) -> Self {
        Self {
            scope: FindScope::Text(query.into()),
            limit,
        }
    }

    pub fn recent(days: u32, limit: u32) -> Self {
        Self {
            scope: FindScope::Recent { days },
            limit,
        }
    }
}

/// Ranked or chronological match returned by [`crate::ports::FindPort::find`] or a derived index.
#[derive(Debug, Clone, PartialEq)]
pub struct FindHit {
    pub docid: String,
    pub title: String,
    pub body: String,
    pub path: PathBuf,
    pub line_start: u32,
    pub line_end: u32,
    pub created_at: String,
    pub score: f64,
}

/// Compare-and-swap mutation operations owned by the kernel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mutation {
    /// Replace a single 1-based line in a notebook file if it still equals `expected`.
    ReplaceLine {
        path: PathBuf,
        line: u32,
        expected: String,
        replacement: String,
    },
    /// Replace an inclusive 1-based line range in a notebook file if those lines still equal `expected`.
    ReplaceLineRange {
        path: PathBuf,
        line_start: u32,
        line_end: u32,
        expected: String,
        replacement: String,
    },
    /// Replace the body of an entry addressed by `docid` if its body still equals `expected_body`.
    ReplaceEntry {
        docid: String,
        expected_body: String,
        new_body: String,
    },
    /// Delete an entry addressed by `docid` if its body still equals `expected_body`.
    DeleteEntry {
        docid: String,
        expected_body: String,
    },
    /// Create a permanent Zettel note in `notes/YYYYMMDDHHMM-<slug>.md` with YAML frontmatter.
    CreateNote {
        title: String,
        body: String,
        tags: Vec<String>,
        aliases: Vec<String>,
    },
    /// Write exact verbatim bytes to a notebook-relative path with optional CAS revision check.
    PutFile {
        path: PathBuf,
        content: String,
        expect_rev: Option<String>,
        create_only: bool,
    },
    /// Byte-preserving property/body amend with mandatory CAS revision check.
    AmendFile {
        path: PathBuf,
        expect_rev: String,
        prop_ops: Vec<PropOp>,
        replace_body: Option<String>,
    },
}

/// Receipt returned after a successful mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationReceipt {
    pub path: PathBuf,
    pub line_start: u32,
    pub line_end: u32,
    pub new_docid: Option<String>,
    pub prev_rev: Option<String>,
    pub new_rev: Option<String>,
    pub stable_id: Option<String>,
}
