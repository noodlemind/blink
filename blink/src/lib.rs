//! Blink — fast local-first capture, outliner, and Zettelkasten CLI.
//!
//! - [`core`] — thin kernel substrate and four ports (`blink-core`)
//! - [`adapters`] — optional feature adapters (graph/Zettels, checkboxes, fallback spool, sessions, maintenance)
//! - [`engine`] — application facade composing core ports and adapters
//! - [`cli`] — terminal interaction layer (interactive TUI/REPL + subcommands)
//! - [`bench`] — optional performance harness (`--features bench`)

pub use blink_core as core;

pub mod adapters;
#[cfg(feature = "bench")]
pub mod bench;
pub mod cli;
pub mod engine;
#[cfg(feature = "web")]
pub mod web;
