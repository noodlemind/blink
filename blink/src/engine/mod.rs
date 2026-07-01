//! Core Blink engine — capture, recall, and maintenance without user I/O.

mod capture;
pub mod checkbox;
mod maintenance;
mod recall;
pub mod session;
pub mod types;

use std::path::PathBuf;

use crate::storage::paths::Paths;

pub use checkbox::CompleteError;
pub use session::{apply_session_line, SessionAction, SessionContext};
pub use types::*;

/// Core Blink engine. All capture and retrieval logic lives here.
#[derive(Debug, Clone)]
pub struct Blink {
    paths: Paths,
}

impl Blink {
    pub fn new() -> Self {
        Self {
            paths: Paths::new(),
        }
    }

    pub fn with_home(root: PathBuf) -> Self {
        Self {
            paths: Paths::from_home(root),
        }
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn capture(&self, text: &str) -> std::io::Result<NoteRef> {
        capture::capture(&self.paths, text)
    }

    pub fn capture_raw(&self, text: &str) -> std::io::Result<NoteRef> {
        capture::capture_raw(&self.paths, text)
    }

    pub fn capture_body(&self, body: &str) -> std::io::Result<Option<NoteRef>> {
        capture::capture_body(&self.paths, body)
    }

    pub fn capture_raw_with_fallback(&self, text: &str) -> CaptureOutcome {
        capture::capture_raw_with_fallback(&self.paths, text)
    }

    pub fn capture_with_fallback(&self, text: &str) -> CaptureOutcome {
        capture::capture_with_fallback(&self.paths, text)
    }

    pub fn recall(
        &self,
        query: &str,
        opts: RecallOptions,
    ) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
        recall::recall(&self.paths, query, opts)
    }

    pub fn recent(
        &self,
        limit: u32,
        days: u32,
    ) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
        recall::recent(&self.paths, limit, days)
    }

    pub fn get(
        &self,
        docid: &str,
        context: u32,
    ) -> Result<GetResult, Box<dyn std::error::Error>> {
        recall::get(&self.paths, docid, context)
    }

    pub fn doctor(&self) -> Result<DoctorReport, Box<dyn std::error::Error>> {
        maintenance::doctor(&self.paths)
    }

    pub fn reindex(&self) -> Result<u32, Box<dyn std::error::Error>> {
        maintenance::reindex(&self.paths)
    }

    pub fn flush_fallback(&self) -> std::io::Result<u32> {
        capture::flush_fallback(&self.paths)
    }

    pub fn begin_session(&self, title: String) -> std::io::Result<SessionContext> {
        SessionContext::new(&self.paths, title)
    }

    pub fn save_session(&self, ctx: &SessionContext) -> std::io::Result<()> {
        session::save_session(&self.paths, ctx)
    }

    pub fn recover_sessions(&self) -> std::io::Result<u32> {
        session::recover_all(&self.paths)
    }

    pub fn list_open_checkboxes(
        &self,
        opts: CheckboxListOptions,
    ) -> std::io::Result<Vec<CheckboxItem>> {
        checkbox::list_open(&self.paths, opts)
    }

    pub fn complete_checkbox(&self, ref_or_text: &str) -> Result<(), checkbox::CompleteError> {
        checkbox::complete(&self.paths, ref_or_text)
    }

    pub fn ambiguous_matches(&self, ref_or_text: &str) -> Vec<CheckboxItem> {
        checkbox::ambiguous_matches(&self.paths, ref_or_text)
    }
}

impl Default for Blink {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_and_recalls_via_facade() {
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("BLINK_HOME", dir.path());
        let engine = Blink::new();
        engine.capture("facade note").unwrap();
        let hits = engine
            .recall("facade", RecallOptions::default())
            .unwrap();
        assert!(!hits.is_empty());
    }
}
