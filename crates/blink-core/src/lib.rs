//! Blink core substrate and ports.
//!
//! `blink-core` owns only the four kernel primitives over plain-text Markdown files:
//! - [`CapturePort`] — append outliner blocks (`Today`, `UnderBlock`) or note prose (`Note`)
//! - [`ReadPort`] — read entries by `docid`, `stable_id`, line range, or full file, and list files
//! - [`FindPort`] — literal/boolean text search and chronological listing directly over Markdown
//! - [`MutatePort`] — atomic CAS edits (`ReplaceLine`, `ReplaceLineRange`, `ReplaceEntry`, `DeleteEntry`, `PutFile`, `AmendFile`) & `CreateNote`
//!
//! All optional subsystems (SQLite FTS5 + backlink graph, checkboxes, fallback spool, sessions, CLI, MCP)
//! live outside `blink-core`.

pub mod domain;
pub mod error;
pub mod frontmatter;
pub mod fs_safe;
pub mod fuzzy;
pub mod lock;
pub mod markdown;
pub mod paths;
pub mod ports;
pub mod substrate;
pub mod trace;
pub mod types;

pub use domain::{edge_kind_matches, ContentRev, DocId, NotebookName, NotebookRelPath, StableId};
pub use error::CoreError;
pub use frontmatter::{ParsedFrontmatter, PropOp, YamlValue};
pub use lock::FileLock;
pub use paths::NotebookPaths;
pub use ports::{CapturePort, DerivedIndex, FindPort, MutatePort, ReadPort};
pub use substrate::MarkdownSubstrate;
pub use types::{
    BlockNode, CaptureMode, CaptureRecord, CaptureRequest, CaptureTarget, Entry, ExtractedLink,
    FindHit, FindQuery, FindScope, LinkKind, Mutation, MutationReceipt, NoteFrontmatter,
    ReadRequest, ReadResult, ReadTarget,
};
