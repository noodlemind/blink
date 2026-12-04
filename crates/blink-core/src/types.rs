use std::path::PathBuf;

/// Parsed entry from a Markdown daily file.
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

/// How captured text is formatted before appending to today's Markdown file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureMode {
    /// Prefix the note with `HH:MM `.
    Timestamped,
    /// Write the normalized text verbatim (used for checkboxes, sessions, and pre-formatted blocks).
    Raw,
}

/// Input to [`crate::ports::CapturePort::capture`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureRequest {
    pub text: String,
    pub mode: CaptureMode,
}

impl CaptureRequest {
    pub fn timestamped(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            mode: CaptureMode::Timestamped,
        }
    }

    pub fn raw(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            mode: CaptureMode::Raw,
        }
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
}

/// Target selector for [`crate::ports::ReadPort::read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadTarget {
    /// Locate an entry by its 6-hex `docid` (with or without leading `#`).
    DocId(String),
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

    pub fn line_range(path: impl Into<PathBuf>, line_start: u32, line_end: u32, context: u32) -> Self {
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
    /// Replace the body of an entry addressed by `docid` if its body still equals `expected_body`.
    ReplaceEntry {
        docid: String,
        expected_body: String,
        new_body: String,
    },
    /// Delete an entry addressed by `docid` (including its delimiter) if its body still equals `expected_body`.
    DeleteEntry {
        docid: String,
        expected_body: String,
    },
}

/// Receipt returned after a successful mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationReceipt {
    pub path: PathBuf,
    pub line_start: u32,
    pub line_end: u32,
    pub new_docid: Option<String>,
}
