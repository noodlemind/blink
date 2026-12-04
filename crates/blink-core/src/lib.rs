//! Blink core substrate and ports.
//!
//! `blink-core` owns only the four kernel primitives over plain-text Markdown files:
//! - [`CapturePort`] — append timestamped or raw entries to today's daily file
//! - [`ReadPort`] — read entries by `docid`, line range, or full file, and list notebook files
//! - [`FindPort`] — literal/boolean text search and chronological listing directly over Markdown
//! - [`MutatePort`] — atomic compare-and-swap line, entry-replace, and entry-delete operations
//!
//! All optional subsystems (SQLite FTS5 indexing, fallback spooling, GFM checkbox semantics,
//! meeting sessions, CLI formatting) live outside `blink-core` as adapters.

pub mod error;
pub mod lock;
pub mod markdown;
pub mod paths;
pub mod ports;
pub mod substrate;
pub mod types;

pub const ENTRY_DELIMITER: &str = "<!-- blink:entry -->";

pub use error::CoreError;
pub use paths::NotebookPaths;
pub use ports::{CapturePort, DerivedIndex, FindPort, MutatePort, ReadPort};
pub use substrate::MarkdownSubstrate;
pub use types::{
    CaptureMode, CaptureRecord, CaptureRequest, Entry, FindHit, FindQuery, FindScope, Mutation,
    MutationReceipt, ReadRequest, ReadResult, ReadTarget,
};
