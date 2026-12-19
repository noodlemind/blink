use std::path::{Path, PathBuf};

use crate::error::CoreError;
use crate::types::{
    CaptureRecord, CaptureRequest, FindHit, FindQuery, Mutation, MutationReceipt, ReadRequest,
    ReadResult,
};

/// Kernel Primitive 1: Append entries to today's note, a date file, a nested parent, or a page.
/// Implementations write Markdown directly and never open SQLite.
pub trait CapturePort {
    fn capture(&self, req: &CaptureRequest) -> Result<CaptureRecord, CoreError>;
}

/// Kernel Primitive 2: Symlink-safe Markdown reads by docid, stable id, line range, or path, plus file listing.
pub trait ReadPort {
    fn read(&self, req: &ReadRequest) -> Result<ReadResult, CoreError>;
    fn list_files(&self, days: Option<u32>) -> Result<Vec<PathBuf>, CoreError>;
}

/// Kernel Primitive 3: Literal/boolean phrase search or chronological recent-entry scan over Markdown.
pub trait FindPort {
    fn find(&self, query: &FindQuery) -> Result<Vec<FindHit>, CoreError>;
}

/// Kernel Primitive 4: Atomic compare-and-swap (CAS) Markdown edits, note creation, and structured
/// `PutFile` / `AmendFile` document operations (checking `expect_rev` SHA-256 and unique `StableId`s).
pub trait MutatePort {
    fn mutate(&self, mutation: &Mutation) -> Result<MutationReceipt, CoreError>;
}

/// Optional derived-index port implemented outside `blink-core`.
///
/// Markdown files remain the single source of truth; a `DerivedIndex` can be deleted or rebuilt
/// cleanly at any time from `ReadPort`.
pub trait DerivedIndex {
    type Error: std::error::Error + Send + Sync + 'static;

    /// Drop and rebuild the derived index from Markdown files read via `reader`.
    fn rebuild(&self, reader: &dyn ReadPort) -> Result<u32, Self::Error>;

    /// Refresh derived index rows for a single Markdown file read via `reader`.
    fn refresh_file(&self, reader: &dyn ReadPort, path: &Path) -> Result<u32, Self::Error>;

    /// Return whether the derived index artifact exists on disk.
    fn is_available(&self) -> bool;

    /// Return the number of active entries currently recorded in the derived index.
    fn entry_count(&self) -> Result<u32, Self::Error>;
}
