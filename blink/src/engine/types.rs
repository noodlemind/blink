use std::path::PathBuf;

use serde::Serialize;

/// A captured note reference returned by the engine.
#[derive(Debug, Clone, Serialize)]
pub struct NoteRef {
    pub id: String,
    pub docid: String,
    pub timestamp: String,
    pub filepath: PathBuf,
    pub line_start: u32,
    pub line_end: u32,
    pub note_text: String,
}

/// A ranked search hit from recall.
#[derive(Debug, Clone)]
pub struct SearchResult {
    pub display: String,
    pub docid: String,
    pub path: String,
    pub line_start: u32,
    pub line_end: u32,
    pub score: f64,
    pub body: String,
}

/// Options for BM25 / ripgrep recall.
#[derive(Debug, Clone, Copy)]
pub struct RecallOptions {
    pub limit: u32,
    pub explain: bool,
    pub no_index: bool,
}

impl Default for RecallOptions {
    fn default() -> Self {
        Self {
            limit: 10,
            explain: false,
            no_index: false,
        }
    }
}

/// Result of fetching an entry by docid.
#[derive(Debug, Clone)]
pub struct GetResult {
    pub docid: String,
    pub body: String,
}

/// Outcome of a capture attempt (includes fallback spool on write failure).
#[derive(Debug)]
pub enum CaptureOutcome {
    Saved(NoteRef),
    Spooled { error: std::io::Error },
}

/// A Markdown checkbox in the active notebook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckboxItem {
    pub done: bool,
    pub priority: Option<u8>,
    pub text: String,
    pub path: PathBuf,
    pub line: u32,
    pub ref_id: String,
}

/// Options for listing open checkbox items.
#[derive(Debug, Clone, Copy)]
pub struct CheckboxListOptions {
    pub limit: u32,
    pub days: u32,
}

impl Default for CheckboxListOptions {
    fn default() -> Self {
        Self {
            limit: 50,
            days: 30,
        }
    }
}

/// Diagnostics snapshot from the engine.
#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub home: PathBuf,
    pub notebook: PathBuf,
    pub index_path: PathBuf,
    pub doc_count: u32,
    pub index_exists: bool,
    pub queue_pending: usize,
    pub fallback_pending: usize,
    pub recovery_pending: usize,
    pub flushed_queue: u32,
    pub archived_files: u32,
    pub suggest_reindex: bool,
    pub suggest_flush: bool,
}
