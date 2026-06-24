//! Blink — fast local-first capture and retrieval.
//!
//! - [`engine`] — core capture/recall/maintenance logic (no user I/O)
//! - [`cli`] — terminal interaction layer built on the engine
//! - [`bench`] — performance harness

pub mod bench;
pub mod cli;
pub mod engine;

mod capture;
mod embed;
mod index;
mod retrieval;
mod storage;

pub const ENTRY_DELIMITER: &str = "<!-- blink:entry -->";
