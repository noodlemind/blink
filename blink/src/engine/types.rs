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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorSeverity {
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DoctorIssue {
    pub code: String,
    pub severity: DoctorSeverity,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DoctorVerification {
    pub ok: bool,
    pub checked_files: usize,
    pub duplicate_ids: usize,
    pub pending_wal_entries: usize,
    pub index_mismatches: usize,
    pub issues: Vec<DoctorIssue>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification: Option<DoctorVerification>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GraphDirection {
    Out,
    In,
    #[default]
    Both,
}

impl GraphDirection {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "out" | "outgoing" => Some(Self::Out),
            "in" | "incoming" => Some(Self::In),
            "both" | "all" => Some(Self::Both),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Out => "out",
            Self::In => "in",
            Self::Both => "both",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GraphFormat {
    #[default]
    Text,
    Json,
    Mermaid,
    Dot,
}

impl GraphFormat {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "text" | "txt" => Some(Self::Text),
            "json" => Some(Self::Json),
            "mermaid" | "mmd" => Some(Self::Mermaid),
            "dot" | "graphviz" => Some(Self::Dot),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Json => "json",
            Self::Mermaid => "mermaid",
            Self::Dot => "dot",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphNode {
    pub id: String,
    pub rel_path: Option<String>,
    pub stable_id: Option<String>,
    pub title: String,
    pub kind: Option<String>,
    pub status: Option<String>,
    pub resolved: bool,
    pub in_degree: u32,
    pub out_degree: u32,
}

#[derive(Debug, Clone)]
pub struct GraphQueryOptions {
    pub target: Option<String>,
    pub depth: u32,
    pub direction: GraphDirection,
    pub kinds: Vec<String>,
    pub prefix: Option<String>,
    pub where_filters: Vec<(String, String)>,
    pub orphans: bool,
    pub dangling: bool,
    pub cycles: bool,
    pub limit: u32,
}

impl Default for GraphQueryOptions {
    fn default() -> Self {
        Self {
            target: None,
            depth: 1,
            direction: GraphDirection::Both,
            kinds: Vec::new(),
            prefix: None,
            where_filters: Vec::new(),
            orphans: false,
            dangling: false,
            cycles: false,
            limit: 200,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DocGraphResult {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<DocEdge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orphans: Option<Vec<GraphNode>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dangling: Option<Vec<DocEdge>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycles: Option<Vec<Vec<String>>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocPathResult {
    pub found: bool,
    pub from: String,
    pub to: String,
    pub hops: u32,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<DocEdge>,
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
