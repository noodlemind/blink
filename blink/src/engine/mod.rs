//! Core Blink facade — delegates kernel operations to `blink-core` and composes adapters.

pub mod types;

use std::io;
use std::path::PathBuf;

#[cfg(not(feature = "sqlite-index"))]
use blink_core::{FindPort, FindQuery};
use blink_core::{
    CapturePort, CaptureRecord, CaptureRequest, CoreError, FindHit, MarkdownSubstrate, MutatePort,
    Mutation, MutationReceipt, ReadPort, ReadRequest,
};

use crate::adapters::checkbox::{self, hide_checkbox_ref};
use crate::adapters::fallback::{enqueue_fallback, enqueue_fallback_raw, flush_fallback};
use crate::adapters::maintenance;
use crate::adapters::paths::AppPaths;
use crate::adapters::ripgrep;
use crate::adapters::session::{self, SessionContext};

pub use crate::adapters::checkbox::CompleteError;
pub use crate::adapters::session::{apply_session_line, SessionAction};
pub use types::*;

/// Blink application facade coordinating the core Markdown substrate,
/// adapters (fallback, checkboxes, sessions, ripgrep), and optional derived SQLite index.
#[derive(Debug, Clone)]
pub struct Blink {
    paths: AppPaths,
    substrate: MarkdownSubstrate,
    #[cfg(feature = "sqlite-index")]
    index: blink_index_sqlite::SqliteIndex,
}

impl Blink {
    pub fn new() -> Self {
        Self::from_paths(AppPaths::new())
    }

    pub fn with_home(root: PathBuf) -> Self {
        Self::from_paths(AppPaths::from_home(root))
    }

    fn from_paths(paths: AppPaths) -> Self {
        let substrate = MarkdownSubstrate::new(paths.notebook_paths().clone());
        #[cfg(feature = "sqlite-index")]
        let index = blink_index_sqlite::SqliteIndex::new(paths.index_db());
        Self {
            paths,
            substrate,
            #[cfg(feature = "sqlite-index")]
            index,
        }
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn substrate(&self) -> &MarkdownSubstrate {
        &self.substrate
    }

    pub fn capture(&self, text: &str) -> io::Result<NoteRef> {
        let rec = self
            .substrate
            .capture(&CaptureRequest::timestamped(text))
            .map_err(core_to_io_error)?;
        Ok(map_capture_record(rec))
    }

    pub fn capture_raw(&self, text: &str) -> io::Result<NoteRef> {
        let rec = self
            .substrate
            .capture(&CaptureRequest::raw(text))
            .map_err(core_to_io_error)?;
        Ok(map_capture_record(rec))
    }

    pub fn capture_body(&self, body: &str) -> io::Result<Option<NoteRef>> {
        let normalized = body.replace("\r\n", "\n").trim().to_string();
        if normalized.is_empty() {
            return Ok(None);
        }
        self.capture(&normalized).map(Some)
    }

    pub fn capture_with_fallback(&self, text: &str) -> CaptureOutcome {
        match self.capture(text) {
            Ok(note) => CaptureOutcome::Saved(note),
            Err(error) => {
                let _ = enqueue_fallback(&self.paths, text);
                CaptureOutcome::Spooled { error }
            }
        }
    }

    /// Like [`Blink::capture_with_fallback`] but writes the text verbatim (no timestamp
    /// prefix) and spools verbatim on failure, so markdown checkboxes keep the same
    /// never-lose-a-capture guarantee as plain notes.
    pub fn capture_raw_with_fallback(&self, text: &str) -> CaptureOutcome {
        match self.capture_raw(text) {
            Ok(note) => CaptureOutcome::Saved(note),
            Err(error) => {
                let _ = enqueue_fallback_raw(&self.paths, text);
                CaptureOutcome::Spooled { error }
            }
        }
    }

    pub fn recall(
        &self,
        query: &str,
        opts: RecallOptions,
    ) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
        if opts.no_index {
            return ripgrep::search(&self.paths.active_notebook, &self.substrate, query, opts.limit);
        }

        #[cfg(feature = "sqlite-index")]
        {
            let hits = self.index.search(&self.substrate, query, opts.limit)?;
            Ok(hits
                .into_iter()
                .map(|h| hit_to_result(h, opts.explain))
                .collect())
        }

        #[cfg(not(feature = "sqlite-index"))]
        {
            let hits = self
                .substrate
                .find(&FindQuery::text(query, opts.limit))?;
            Ok(hits
                .into_iter()
                .map(|h| hit_to_result(h, opts.explain))
                .collect())
        }
    }

    pub fn recent(
        &self,
        limit: u32,
        days: u32,
    ) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            let hits = self.index.recent(&self.substrate, limit, days)?;
            Ok(hits.into_iter().map(|h| hit_to_result(h, false)).collect())
        }

        #[cfg(not(feature = "sqlite-index"))]
        {
            let hits = self
                .substrate
                .find(&FindQuery::recent(days, limit))?;
            Ok(hits.into_iter().map(|h| hit_to_result(h, false)).collect())
        }
    }

    pub fn get(
        &self,
        docid: &str,
        context: u32,
    ) -> Result<GetResult, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        if context == 0 {
            if let Ok(Some(hit)) = self.index.get_by_docid(&self.substrate, docid) {
                return Ok(GetResult {
                    docid: hit.docid,
                    body: hit.body,
                });
            }
        }

        let res = self.substrate.read(&ReadRequest::docid(docid, context))?;
        Ok(GetResult {
            docid: res.docid.unwrap_or_else(|| docid.trim_start_matches('#').to_string()),
            body: res.body,
        })
    }

    pub fn mutate(&self, mutation: &Mutation) -> Result<MutationReceipt, CoreError> {
        let receipt = self.substrate.mutate(mutation)?;
        #[cfg(feature = "sqlite-index")]
        if blink_core::DerivedIndex::is_available(&self.index) {
            let _ = blink_core::DerivedIndex::refresh_file(
                &self.index,
                &self.substrate,
                &receipt.path,
            );
        }
        Ok(receipt)
    }

    pub fn doctor(&self) -> Result<DoctorReport, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            maintenance::doctor(&self.paths, &self.substrate, &self.index)
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            maintenance::doctor(&self.paths, &self.substrate)
        }
    }

    pub fn reindex(&self) -> Result<u32, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            maintenance::reindex(&self.substrate, &self.index)
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            maintenance::reindex(&self.substrate)
        }
    }

    pub fn flush_fallback(&self) -> io::Result<u32> {
        flush_fallback(&self.paths, &self.substrate)
    }

    pub fn begin_session(&self, title: String) -> io::Result<SessionContext> {
        SessionContext::new(&self.paths, title)
    }

    pub fn save_session(&self, ctx: &SessionContext) -> io::Result<()> {
        session::save_session(&self.substrate, ctx)
    }

    pub fn recover_sessions(&self) -> io::Result<u32> {
        session::recover_all(&self.paths, &self.substrate)
    }

    pub fn list_open_checkboxes(
        &self,
        opts: CheckboxListOptions,
    ) -> io::Result<Vec<CheckboxItem>> {
        let (items, migrated) =
            checkbox::list_open(&self.substrate, &self.substrate, opts).map_err(core_to_io_error)?;
        self.refresh_paths(&migrated);
        Ok(items)
    }

    pub fn complete_checkbox(&self, ref_or_text: &str) -> Result<(), CompleteError> {
        let (path, migrated) =
            checkbox::complete(&self.substrate, &self.substrate, ref_or_text)?;
        self.refresh_paths(&migrated);
        self.refresh_paths(&[path]);
        Ok(())
    }

    fn refresh_paths(&self, paths: &[PathBuf]) {
        #[cfg(feature = "sqlite-index")]
        if blink_core::DerivedIndex::is_available(&self.index) {
            for path in paths {
                let _ = blink_core::DerivedIndex::refresh_file(&self.index, &self.substrate, path);
            }
        }
        #[cfg(not(feature = "sqlite-index"))]
        let _ = paths;
    }
}

impl Default for Blink {
    fn default() -> Self {
        Self::new()
    }
}

fn map_capture_record(rec: CaptureRecord) -> NoteRef {
    NoteRef {
        id: rec.id,
        docid: rec.docid,
        timestamp: rec.timestamp,
        filepath: rec.filepath,
        line_start: rec.line_start,
        line_end: rec.line_end,
        note_text: rec.note_text,
    }
}

fn hit_to_result(hit: FindHit, explain: bool) -> SearchResult {
    let first_line = hide_checkbox_ref(hit.body.lines().next().unwrap_or(&hit.title));
    let display = if explain {
        format!("#{} {:.2} {}", hit.docid, hit.score.abs(), first_line)
    } else {
        first_line
    };
    SearchResult {
        display,
        docid: hit.docid,
        path: hit.path.to_string_lossy().to_string(),
        line_start: hit.line_start,
        line_end: hit.line_end,
        score: hit.score,
        body: hit.body,
    }
}

fn core_to_io_error(err: CoreError) -> io::Error {
    match err {
        CoreError::InvalidInput(msg) => io::Error::new(io::ErrorKind::InvalidInput, msg),
        CoreError::NotFound(msg) => io::Error::new(io::ErrorKind::NotFound, msg),
        CoreError::Conflict(msg) => io::Error::new(io::ErrorKind::InvalidData, msg),
        CoreError::Io(e) => e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_and_recalls_via_facade() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Blink::with_home(dir.path().to_path_buf());
        engine.capture("facade note").unwrap();
        let hits = engine
            .recall("facade", RecallOptions::default())
            .unwrap();
        assert!(!hits.is_empty());
    }
}
