use std::fmt;
use std::path::PathBuf;

use blink_core::CoreError;

pub use blink_core::domain::edge_kind_matches;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Zettel,
    Daily,
    Virtual,
}

impl NodeKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Zettel => "zettel",
            Self::Daily => "daily",
            Self::Virtual => "virtual",
        }
    }

    pub(crate) fn from_str(s: &str) -> Self {
        match s {
            "zettel" => Self::Zettel,
            "daily" => Self::Daily,
            _ => Self::Virtual,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeSummary {
    pub norm_key: String,
    pub zettel_id: Option<String>,
    pub title: String,
    pub kind: NodeKind,
    pub path: Option<PathBuf>,
    pub aliases: Vec<String>,
    pub backlink_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BacklinkHit {
    pub source_docid: String,
    pub source_path: PathBuf,
    pub source_label: String,
    pub source_line: u32,
    pub parent_text: String,
    pub line_text: String,
    pub child_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlinkedHit {
    pub docid: String,
    pub path: PathBuf,
    pub source_label: String,
    pub line: u32,
    pub line_text: String,
    pub matched_term: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedTask {
    pub path: PathBuf,
    pub line: u32,
    pub done: bool,
    pub priority: Option<u8>,
    pub text: String,
    pub ref_id: String,
    pub file_date: Option<String>,
    pub due_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedMeeting {
    pub path: PathBuf,
    pub line_start: u32,
    pub line_end: u32,
    pub docid: String,
    pub title: String,
    pub raw_title: String,
    pub norm_title: String,
    pub date: String,
    pub time_label: Option<String>,
    pub prep_line: Option<u32>,
    pub notes_line: Option<u32>,
    pub prep_count: u32,
    pub notes_count: u32,
    pub ended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedUrl {
    pub docid: String,
    pub path: PathBuf,
    pub line: u32,
    pub url: String,
    pub label: Option<String>,
    pub context: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IndexedFileHit {
    pub path: PathBuf,
    pub rel_path: String,
    pub stable_id: Option<String>,
    pub rev: String,
    pub title: String,
    pub fm_json: String,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedEdge {
    pub src_path: String,
    pub src_line: u32,
    pub kind: String,
    pub dst: String,
    pub dst_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeDirection {
    Out,
    In,
    Both,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedGraphNode {
    pub rel_path: String,
    pub stable_id: Option<String>,
    pub title: String,
    pub fm_json: String,
}

#[derive(Debug, Clone)]
pub struct IndexedGraphSnapshot {
    pub nodes: Vec<IndexedGraphNode>,
    pub edges: Vec<IndexedEdge>,
    pub aliases: Vec<(String, String)>,
}

pub type NodeBundle = (Option<NodeSummary>, Vec<BacklinkHit>, Vec<UnlinkedHit>);

#[derive(Debug)]
pub enum IndexError {
    Sqlite(rusqlite::Error),
    Core(CoreError),
    Io(std::io::Error),
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(err) => write!(f, "sqlite index error: {err}"),
            Self::Core(err) => write!(f, "{err}"),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for IndexError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(err) => Some(err),
            Self::Core(err) => Some(err),
            Self::Io(err) => Some(err),
        }
    }
}

impl From<rusqlite::Error> for IndexError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err)
    }
}

impl From<CoreError> for IndexError {
    fn from(err: CoreError) -> Self {
        Self::Core(err)
    }
}

impl From<std::io::Error> for IndexError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub files_reindexed: u32,
    pub files_removed: u32,
    pub rebuilt: bool,
}
