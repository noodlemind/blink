use std::path::{Path, PathBuf};

use crate::error::CoreError;
use crate::types::{
    CaptureRecord, CaptureRequest, FindHit, FindQuery, Mutation, MutationReceipt, ReadRequest,
    ReadResult,
};

/// Kernel Primitive 1: Capture / Append.
///
/// Contract:
/// - **Inputs**: `CaptureRequest { text, mode, target }`.
///   - Normalizes `\r\n` to `\n` and trims outer whitespace.
///   - `Timestamped` prepends `HH:MM ` to the root line (as `- HH:MM ...` in daily outliner files).
///   - `Raw` preserves formatting verbatim while ensuring a bullet prefix in daily outliner files.
///   - `target`:
///     - `CaptureTarget::Today`: appends top-level bullet block to today's `YYYY-MM-DD.md`.
///     - `CaptureTarget::UnderBlock { path, parent_line }`: inserts a nested child bullet
///       (`parent_indent + 2` spaces) at the end of `parent_line`'s subtree.
///     - `CaptureTarget::Note(path)`: appends to a specific notebook Markdown file (e.g. a Zettel).
/// - **Outputs**: `CaptureRecord` containing `id`, deterministic 6-hex `docid`, RFC3339 `timestamp`,
///   `filepath`, 1-based inclusive `[line_start, line_end]`, and `note_text`.
/// - **Invariants**:
///   - Never opens or depends on SQLite or any derived index.
///   - `CaptureRecord.docid` matches `parse_entries` for top-level entries.
/// - **Errors**:
///   - `CoreError::InvalidInput`: empty text, path escaping notebook, or invalid `parent_line`.
///   - `CoreError::NotFound`: target file for `UnderBlock` / missing parent.
///   - `CoreError::Io`: directory creation, lock acquisition, or file write fails.
pub trait CapturePort {
    fn capture(&self, req: &CaptureRequest) -> Result<CaptureRecord, CoreError>;
}

/// Kernel Primitive 2: Read / Get.
///
/// Contract:
/// - **Inputs**:
///   - `read(&ReadRequest { target, context })`:
///     - `ReadTarget::DocId(id)`: trims optional leading `#` and scans daily + `notes/*.md` files
///       for the matching entry. `context > 0` expands lines `[line_start - context ..= line_end + context]`.
///     - `ReadTarget::LineRange { path, line_start, line_end }`: validates `path` is inside the
///       notebook and `1 <= line_start <= line_end <= file_lines`, returning those lines plus `context`.
///     - `ReadTarget::File(path)`: validates `path` is inside the notebook and returns full file text.
///   - `list_files(days)`:
///     - When `days` is `Some(d)`: lists daily `YYYY-MM-DD.md` files within the last `d` days, newest first.
///     - When `days` is `None`: lists all `.md` files at notebook root (newest first) followed by
///       permanent notes in `notes/*.md` (newest Zettel ID first).
/// - **Outputs**: `ReadResult` with `docid`, validated `path`, 1-based `[line_start, line_end]`, and `body`.
/// - **Errors**: `InvalidInput`, `NotFound`, `Io`.
pub trait ReadPort {
    fn read(&self, req: &ReadRequest) -> Result<ReadResult, CoreError>;
    fn list_files(&self, days: Option<u32>) -> Result<Vec<PathBuf>, CoreError>;
}

/// Kernel Primitive 3: Find / Search.
///
/// Contract:
/// - **Inputs**: `FindQuery { scope, limit }`.
///   - `FindScope::Text(query)`: case-insensitive literal/boolean search (`OR` and `-negation`) over
///     entries parsed from daily + `notes/*.md` files. Empty queries or `limit == 0` return `Ok(vec![])`.
///   - `FindScope::Recent { days }`: chronological entries from daily files within `days`, newest first.
/// - **Outputs**: `Vec<FindHit>` of at most `limit` items.
/// - **Errors**: `CoreError::Io`.
pub trait FindPort {
    fn find(&self, query: &FindQuery) -> Result<Vec<FindHit>, CoreError>;
}

/// Kernel Primitive 4: Basic Mutation.
///
/// Scope of "basic mutation":
/// - Includes ONLY atomic, compare-and-swap (CAS), notebook-scoped edits/creations on Markdown files:
///   - `Mutation::ReplaceLine`: replace a single 1-based line (CRLF/LF & trailing newline preserved)
///     when current disk line == `expected`.
///   - `Mutation::ReplaceLineRange`: replace inclusive 1-based lines `[line_start..=line_end]`
///     when current disk lines == `expected`.
///   - `Mutation::ReplaceEntry`: replace an entry's lines `[line_start..=line_end]` by `docid` when
///     current body == `expected_body`.
///   - `Mutation::DeleteEntry`: delete an entry's lines `[line_start..=line_end]` by `docid` when
///     current body == `expected_body`.
///   - `Mutation::CreateNote`: create a new Zettel Markdown file in `notes/YYYYMMDDHHMM-<slug>.md`
///     with YAML frontmatter and atomic write.
/// - Explicitly EXCLUDES graph/backlink indexing, unlinked reference detection, checkbox `^ref`
///   migration, and session formatting. Those live outside `blink-core` in adapters.
/// - **Errors**: `InvalidInput`, `NotFound`, `Conflict` (CAS mismatch), `Io`.
pub trait MutatePort {
    fn mutate(&self, mutation: &Mutation) -> Result<MutationReceipt, CoreError>;
}

/// Optional derived-index port implemented outside `blink-core`.
///
/// Markdown files are always the single source of truth; a `DerivedIndex` can be
/// deleted or corrupted at any time and fully rebuilt using `ReadPort`.
pub trait DerivedIndex {
    type Error: std::error::Error + Send + Sync + 'static;

    /// Drop and rebuild the entire derived index from Markdown files read via `reader`.
    fn rebuild(&self, reader: &dyn ReadPort) -> Result<u32, Self::Error>;

    /// Refresh derived index rows for a single Markdown file read via `reader`.
    fn refresh_file(&self, reader: &dyn ReadPort, path: &Path) -> Result<u32, Self::Error>;

    /// Return whether the derived index artifact currently exists on disk.
    fn is_available(&self) -> bool;

    /// Return the number of active entries currently recorded in the derived index.
    fn entry_count(&self) -> Result<u32, Self::Error>;
}
