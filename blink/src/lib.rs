//! Blink — fast local-first capture and retrieval.
//!
//! - [`core`] — thin kernel substrate and four ports (`blink-core`)
//! - [`adapters`] — optional feature adapters (checkboxes, fallback spool, sessions, maintenance)
//! - [`engine`] — application facade composing core ports and adapters
//! - [`cli`] — terminal interaction layer (REPL + subcommands)
//! - [`bench`] — optional performance harness (`--features bench`)

pub use blink_core as core;
pub use blink_core::ENTRY_DELIMITER;

pub mod adapters;
#[cfg(feature = "bench")]
pub mod bench;
pub mod cli;
pub mod engine;
