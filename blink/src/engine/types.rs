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
    pub rev: String,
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
    pub path: Option<PathBuf>,
    pub rel_path: Option<String>,
    pub stable_id: Option<String>,
    pub rev: Option<String>,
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

#[derive(Debug, Clone, Serialize)]
pub struct DocBacklink {
    pub source_docid: String,
    pub source_path: PathBuf,
    pub source_label: String,
    pub source_line: u32,
    pub parent_text: String,
    pub line_text: String,
    pub child_lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocView {
    pub path: PathBuf,
    pub rel_path: String,
    pub stable_id: Option<String>,
    pub docid: Option<String>,
    pub rev: String,
    pub title: String,
    pub frontmatter: serde_json::Value,
    pub body: String,
    pub backlinks: Vec<DocBacklink>,
    pub superseded_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocSummary {
    pub path: PathBuf,
    pub rel_path: String,
    pub stable_id: Option<String>,
    pub rev: String,
    pub title: String,
    pub frontmatter: serde_json::Value,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocEdge {
    pub src_path: String,
    pub src_line: u32,
    pub kind: String,
    pub dst: String,
    pub dst_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NotebookEntry {
    pub name: String,
    pub path: PathBuf,
    pub active: bool,
    pub registered: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LifecycleReceipt {
    pub path: PathBuf,
    pub rel_path: String,
    pub stable_id: Option<String>,
    pub prev_rev: String,
    pub new_rev: String,
    pub trail_path: String,
}

#[derive(Debug, Clone)]
pub struct SupersedeRequest {
    pub old_target: String,
    pub expect_rev: String,
    pub new_path: PathBuf,
    pub new_content: String,
    pub update_old: bool,
    pub op_id: Option<String>,
    pub actor: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SupersedeReceipt {
    pub old_rel_path: String,
    pub old_prev_rev: String,
    pub old_new_rev: Option<String>,
    pub new_rel_path: String,
    pub new_rev: String,
    pub new_stable_id: Option<String>,
    pub trail_path: String,
}
