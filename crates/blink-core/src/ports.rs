use std::path::{Path, PathBuf};

use crate::error::CoreError;
use crate::types::{
    CaptureRecord, CaptureRequest, FindHit, FindQuery, Mutation, MutationReceipt, ReadRequest,
    ReadResult,
};

/// Kernel Primitive 1: Capture / Append.
///
/// Contract:
/// - **Inputs**: `CaptureRequest { text, mode }`.
///   - Normalizes `\r\n` to `\n` and trims leading/trailing whitespace.
///   - `Timestamped` prepends `HH:MM ` (local clock) to the normalized text.
///   - `Raw` writes the normalized text verbatim.
/// - **Outputs**: `CaptureRecord` containing the generated `id`, deterministic 6-hex `docid`,
///   RFC3339 `timestamp`, `filepath` of today's `YYYY-MM-DD.md`, 1-based inclusive
///   `[line_start, line_end]` (where `line_start` is the `<!-- blink:entry -->` delimiter line),
///   and the stored `note_text`.
/// - **Invariants**:
///   - Appends exclusively to today's Markdown daily file under the notebook lock.
///   - Creates the notebook directory and `# YYYY-MM-DD` file header if missing.
///   - Never opens or depends on SQLite or any derived index.
///   - Guarantees `CaptureRecord.docid` matches the `docid` produced when parsing the Markdown file.
/// - **Errors**:
///   - `CoreError::InvalidInput`: `text` is empty/whitespace-only after trimming, or any line
///     matches `ENTRY_DELIMITER`.
///   - `CoreError::Io`: directory creation, lock acquisition, or file append fails.
pub trait CapturePort {
    fn capture(&self, req: &CaptureRequest) -> Result<CaptureRecord, CoreError>;
}

/// Kernel Primitive 2: Read / Get.
///
/// Contract:
/// - **Inputs**:
///   - `read(&ReadRequest { target, context })`:
///     - `ReadTarget::DocId(id)`: trims optional leading `#` and searches Markdown files for the
///       matching entry. `context == 0` returns only the entry body (without delimiter);
///       `context > 0` returns `[line_start - context ..= line_end + context]` clamped to file bounds.
///     - `ReadTarget::LineRange { path, line_start, line_end }`: validates `path` is inside the
///       notebook and `1 <= line_start <= line_end <= file_lines`, returning those lines plus `context`.
///     - `ReadTarget::File(path)`: validates `path` is inside the notebook and returns full file text.
///   - `list_files(days)`: lists `.md` files in the notebook sorted newest date first.
///     When `days` is `Some(d)`, restricts to dated `YYYY-MM-DD.md` files within the last `d` days.
///     When `days` is `None`, includes all `.md` files (dated newest first, then non-dated lexically).
/// - **Outputs**: `ReadResult` with `docid` (for `DocId` reads), canonical/validated `path`,
///   1-based `[line_start, line_end]`, and `body`.
/// - **Errors**:
///   - `CoreError::InvalidInput`: empty `DocId`, `line_start == 0`, `line_start > line_end`,
///     out-of-range line numbers, or `path` escaping the notebook directory.
///   - `CoreError::NotFound`: `DocId` or `path` does not exist.
///   - `CoreError::Io`: filesystem read error.
pub trait ReadPort {
    fn read(&self, req: &ReadRequest) -> Result<ReadResult, CoreError>;
    fn list_files(&self, days: Option<u32>) -> Result<Vec<PathBuf>, CoreError>;
}

/// Kernel Primitive 3: Find / Search.
///
/// Contract:
/// - **Inputs**: `FindQuery { scope, limit }`.
///   - `FindScope::Text(query)`: case-insensitive literal/boolean search over entries (`OR` and
///     `-negation` tokens supported). Empty/whitespace queries return `Ok(vec![])`.
///   - `FindScope::Recent { days }`: entries from dated files within the last `days` days,
///     ordered newest-first (both across days and within each file).
///   - `limit == 0` always returns `Ok(vec![])`.
/// - **Outputs**: `Vec<FindHit>` of at most `limit` items, each carrying `docid`, `title`, `body`,
///   `path`, 1-based `[line_start, line_end]`, `created_at`, and `score`.
/// - **Errors**:
///   - `CoreError::Io`: filesystem read error while scanning Markdown files (or adapter error
///     mapped through `CoreError` if backed by an index adapter).
pub trait FindPort {
    fn find(&self, query: &FindQuery) -> Result<Vec<FindHit>, CoreError>;
}

/// Kernel Primitive 4: Basic Mutation.
///
/// Scope of "basic mutation":
/// - Includes ONLY atomic, compare-and-swap (CAS), notebook-scoped edits on Markdown files:
///   - `Mutation::ReplaceLine`: replace a single 1-based line (line count unchanged, CRLF/LF &
///     trailing newline preserved) when current disk line == `expected`.
///   - `Mutation::ReplaceEntry`: replace an entry's body by `docid` when current body == `expected_body`.
///   - `Mutation::DeleteEntry`: delete an entry (and its delimiter) by `docid` when current body == `expected_body`.
/// - Explicitly EXCLUDES domain semantics (e.g., GFM checkbox parsing, permanent `^ref` migration,
///   meeting session formatting, tag extraction, or index updates). Those live in adapters.
/// - **Outputs**: `MutationReceipt` with affected `path`, new/affected `[line_start, line_end]`,
///   and `new_docid` (`Some(...)` for `ReplaceEntry`, `None` for `ReplaceLine` / `DeleteEntry`).
/// - **Errors**:
///   - `CoreError::InvalidInput`: line 0, multiline `ReplaceLine`, empty `new_body`, `ENTRY_DELIMITER`
///     inside `new_body`, out-of-range line, or path escaping the notebook directory.
///   - `CoreError::NotFound`: target file or `docid` does not exist.
///   - `CoreError::Conflict`: CAS mismatch (on-disk line or entry body changed since read).
///   - `CoreError::Io`: lock, temp-file, sync, or atomic persist failure.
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
