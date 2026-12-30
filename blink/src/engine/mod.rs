//! Core Blink facade — delegates kernel operations to `blink-core` and composes adapters.

pub(crate) mod doc;
pub mod types;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fs, io};

#[cfg(feature = "sqlite-index")]
use blink_core::markdown::compute_docid;
use blink_core::markdown::{
    file_date, normalize_node_key, parse_entries, parse_frontmatter, strip_bullet_prefix,
    unwrap_node_target,
};
use blink_core::{
    CaptureMode, CapturePort, CaptureRecord, CaptureRequest, CaptureTarget, CoreError, FindHit,
    FindPort, FindQuery, MarkdownSubstrate, MutatePort, Mutation, MutationReceipt, ReadPort,
    ReadRequest,
};

use crate::adapters::checkbox::{self, create_checkbox_ref, hide_checkbox_ref};
use crate::adapters::dates;
use crate::adapters::fallback::{enqueue_fallback, enqueue_fallback_raw, flush_fallback};
use crate::adapters::graph::{
    self, BacklinkHit, DayView, NodeKind, NodeSummary, NodeView, PromoteReceipt, SavedLink,
    UnlinkedHit,
};
use crate::adapters::maintenance;
use crate::adapters::meeting::{self, MeetingSection, MeetingSuggestion};
use crate::adapters::paths::AppPaths;
use crate::adapters::ripgrep;
use crate::adapters::session::{self, SessionContext};
use crate::adapters::templates::{self, TemplateSummary};

pub use crate::adapters::checkbox::CompleteError;
pub use crate::adapters::session::{apply_session_line, SessionAction};
pub use types::*;

#[derive(Debug, Clone)]
pub struct CheckboxMutationReceipt {
    pub item: CheckboxItem,
    pub old_line: String,
    pub new_line: String,
    pub spawned_next: Option<(NoteRef, chrono::NaiveDate)>,
    pub(crate) migrated_refs: bool,
}

/// Blink application facade coordinating the core Markdown substrate,
/// adapters (checkboxes, fallback, graph/Zettels, sessions, ripgrep), and optional derived SQLite index.
#[derive(Debug, Clone)]
pub struct Blink {
    paths: AppPaths,
    substrate: MarkdownSubstrate,
    #[cfg(feature = "sqlite-index")]
    index: blink_index_sqlite::SqliteIndex,
    ref_hints: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, (PathBuf, u32)>>>,
}

impl Blink {
    pub fn new() -> Self {
        Self::from_paths(AppPaths::new())
    }

    pub fn with_home(root: PathBuf) -> Self {
        Self::from_paths(AppPaths::from_home(root))
    }

    pub fn with_home_and_notebook(root: PathBuf, notebook: Option<&str>) -> io::Result<Self> {
        Ok(Self::from_paths(AppPaths::from_home_and_notebook(
            root, notebook,
        )?))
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
            ref_hints: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn substrate(&self) -> &MarkdownSubstrate {
        &self.substrate
    }

    pub fn set_sync_ttl(&self, ttl: Duration) {
        #[cfg(feature = "sqlite-index")]
        self.index.set_sync_ttl(ttl);
        #[cfg(not(feature = "sqlite-index"))]
        let _ = ttl;
    }

    pub fn invalidate_sync(&self) {
        #[cfg(feature = "sqlite-index")]
        self.index.invalidate_sync();
    }

    pub(crate) fn clear_ref_hints_for_path(&self, path: &Path) {
        if let Ok(mut hints) = self.ref_hints.lock() {
            hints.retain(|_, (p, _)| p != path);
        }
    }

    pub fn capture(&self, text: &str) -> io::Result<NoteRef> {
        let expanded = dates::expand_natural_date_links(text, chrono::Local::now().date_naive());
        let rec = self
            .substrate
            .capture(&CaptureRequest::timestamped(expanded))
            .map_err(core_to_io_error)?;
        self.invalidate_sync();
        Ok(map_capture_record(rec))
    }

    pub fn capture_raw(&self, text: &str) -> io::Result<NoteRef> {
        let expanded = dates::expand_natural_date_links(text, chrono::Local::now().date_naive());
        let rec = self
            .substrate
            .capture(&CaptureRequest::raw(expanded))
            .map_err(core_to_io_error)?;
        self.invalidate_sync();
        Ok(map_capture_record(rec))
    }

    pub fn capture_for_date(&self, date: chrono::NaiveDate, text: &str) -> io::Result<NoteRef> {
        let today = chrono::Local::now().date_naive();
        let expanded = dates::expand_natural_date_links(text, today);
        self.capture_for_date_inner(date, expanded, false)
    }

    pub fn capture_literal_for_date(
        &self,
        date: chrono::NaiveDate,
        text: &str,
    ) -> io::Result<NoteRef> {
        self.capture_for_date_inner(date, text.to_string(), false)
    }

    pub fn capture_raw_for_date(&self, date: chrono::NaiveDate, text: &str) -> io::Result<NoteRef> {
        let expanded = dates::expand_natural_date_links(text, chrono::Local::now().date_naive());
        self.capture_for_date_inner(date, expanded, true)
    }

    pub fn capture_raw_literal_for_date(
        &self,
        date: chrono::NaiveDate,
        text: &str,
    ) -> io::Result<NoteRef> {
        self.capture_for_date_inner(date, text.to_string(), true)
    }

    pub fn capture_with_pre_snapshot(
        &self,
        target: CaptureTarget,
        raw_mode: bool,
        text: &str,
        literal_dates: bool,
    ) -> io::Result<(Option<String>, NoteRef)> {
        let body = if literal_dates {
            text.to_string()
        } else {
            dates::expand_natural_date_links(text, chrono::Local::now().date_naive())
        };
        let req = CaptureRequest {
            text: body,
            target,
            mode: if raw_mode {
                CaptureMode::Raw
            } else {
                CaptureMode::Timestamped
            },
        };
        let (pre_snapshot, rec) = self
            .substrate
            .capture_with_pre_snapshot(&req)
            .map_err(core_to_io_error)?;
        self.invalidate_sync();
        Ok((pre_snapshot, map_capture_record(rec)))
    }

    fn capture_for_date_inner(
        &self,
        date: chrono::NaiveDate,
        text: String,
        force_raw: bool,
    ) -> io::Result<NoteRef> {
        let today = chrono::Local::now().date_naive();
        let req = if !force_raw && date == today {
            CaptureRequest::timestamped(text)
        } else {
            CaptureRequest::raw(text)
        }
        .with_target(CaptureTarget::Date(date));
        let rec = self.substrate.capture(&req).map_err(core_to_io_error)?;
        self.invalidate_sync();
        Ok(map_capture_record(rec))
    }

    pub fn capture_under(&self, path: &Path, parent_line: u32, text: &str) -> io::Result<NoteRef> {
        let expanded = dates::expand_natural_date_links(text, chrono::Local::now().date_naive());
        self.capture_under_inner(path, parent_line, expanded)
    }

    pub fn capture_under_literal(
        &self,
        path: &Path,
        parent_line: u32,
        text: &str,
    ) -> io::Result<NoteRef> {
        self.capture_under_inner(path, parent_line, text.to_string())
    }

    fn capture_under_inner(
        &self,
        path: &Path,
        parent_line: u32,
        text: String,
    ) -> io::Result<NoteRef> {
        let rec = self
            .substrate
            .capture(
                &CaptureRequest::raw(text).with_target(CaptureTarget::UnderBlock {
                    path: path.to_path_buf(),
                    parent_line,
                }),
            )
            .map_err(core_to_io_error)?;
        self.invalidate_sync();
        Ok(map_capture_record(rec))
    }

    pub fn capture_to_note(&self, path: &Path, text: &str) -> io::Result<NoteRef> {
        let expanded = dates::expand_natural_date_links(text, chrono::Local::now().date_naive());
        let rec = self
            .substrate
            .capture(
                &CaptureRequest::raw(expanded).with_target(CaptureTarget::Note(path.to_path_buf())),
            )
            .map_err(core_to_io_error)?;
        self.refresh_paths(std::slice::from_ref(&rec.filepath));
        Ok(map_capture_record(rec))
    }

    pub fn create_note(
        &self,
        title: &str,
        body: &str,
        tags: Vec<String>,
        aliases: Vec<String>,
    ) -> Result<NoteRef, CoreError> {
        let receipt = self.mutate(&Mutation::CreateNote {
            title: title.to_string(),
            body: body.to_string(),
            tags,
            aliases,
        })?;
        Ok(NoteRef {
            id: receipt.new_docid.clone().unwrap_or_default(),
            docid: receipt.new_docid.unwrap_or_default(),
            timestamp: chrono::Local::now().to_rfc3339(),
            filepath: receipt.path,
            line_start: receipt.line_start,
            line_end: receipt.line_end,
            note_text: title.to_string(),
            rev: receipt.new_rev.unwrap_or_default(),
        })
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
                blink_core::trace::emit("capture.fallback", None, &error.to_string());
                match enqueue_fallback(&self.paths, text) {
                    Ok(()) => CaptureOutcome::Spooled { error },
                    Err(spool_err) => {
                        blink_core::trace::emit(
                            "capture.fallback_failed",
                            None,
                            &spool_err.to_string(),
                        );
                        CaptureOutcome::Spooled {
                            error: io::Error::new(
                                spool_err.kind(),
                                format!("{error}; fallback spool failed: {spool_err}"),
                            ),
                        }
                    }
                }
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
                blink_core::trace::emit("capture.fallback_raw", None, &error.to_string());
                match enqueue_fallback_raw(&self.paths, text) {
                    Ok(()) => CaptureOutcome::Spooled { error },
                    Err(spool_err) => {
                        blink_core::trace::emit(
                            "capture.fallback_raw_failed",
                            None,
                            &spool_err.to_string(),
                        );
                        CaptureOutcome::Spooled {
                            error: io::Error::new(
                                spool_err.kind(),
                                format!("{error}; fallback spool failed: {spool_err}"),
                            ),
                        }
                    }
                }
            }
        }
    }

    pub fn recall(
        &self,
        query: &str,
        opts: RecallOptions,
    ) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
        if opts.no_index {
            blink_core::trace::emit("index.fallback", None, "recall no_index=true");
            return ripgrep::search(
                &self.paths.active_notebook,
                &self.substrate,
                query,
                opts.limit,
            );
        }

        if let Some(node_key) =
            is_single_tag_query(query).or_else(|| is_single_mention_query(query))
        {
            #[cfg(feature = "sqlite-index")]
            {
                let linked =
                    self.index
                        .recall_linked_for_query(&self.substrate, node_key, opts.limit)?;
                return Ok(linked
                    .into_iter()
                    .map(|hit| backlink_to_search_result(hit.into(), opts.explain))
                    .collect());
            }
            #[cfg(not(feature = "sqlite-index"))]
            {
                let linked = if let Some(node) = self.resolve_node(node_key)? {
                    self.linked_references_for(&node.title, &node.aliases)?
                } else {
                    let matching = self.list_nodes(node_key, 10)?;
                    if matching.is_empty() {
                        self.linked_references_for(node_key, &[])?
                    } else {
                        let mut collected = Vec::new();
                        let mut seen = HashSet::new();
                        for node in matching {
                            for hit in self.linked_references_for(&node.title, &node.aliases)? {
                                if seen.insert((hit.source_path.clone(), hit.source_line)) {
                                    collected.push(hit);
                                }
                            }
                        }
                        collected
                    }
                };
                return Ok(linked
                    .into_iter()
                    .take(opts.limit as usize)
                    .map(|hit| backlink_to_search_result(hit, opts.explain))
                    .collect());
            }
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
            let hits = self.substrate.find(&FindQuery::text(query, opts.limit))?;
            Ok(hits
                .into_iter()
                .map(|h| hit_to_result(h, opts.explain))
                .collect())
        }
    }

    /// Spelling fix for a query that found nothing, returned only if it finds something.
    pub fn suggest_query(&self, query: &str) -> Option<String> {
        let vocabulary = self.vocabulary().ok()?;
        let corrected = blink_core::fuzzy::correct_query(query, &vocabulary)?;
        let options = RecallOptions {
            limit: 1,
            ..Default::default()
        };
        let found = self.recall(&corrected, options).ok()?;
        (!found.is_empty()).then_some(corrected)
    }

    #[cfg(feature = "sqlite-index")]
    fn vocabulary(&self) -> Result<Vec<(String, u64)>, Box<dyn std::error::Error>> {
        Ok(self.index.vocabulary(&self.substrate)?)
    }

    #[cfg(not(feature = "sqlite-index"))]
    fn vocabulary(&self) -> Result<Vec<(String, u64)>, Box<dyn std::error::Error>> {
        let mut counts: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
        for file in self.substrate.list_files(None)? {
            let body = self.substrate.read(&ReadRequest::file(&file))?.body;
            let words: HashSet<String> = body
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_lowercase)
                .collect();
            for word in words {
                *counts.entry(word).or_insert(0) += 1;
            }
        }
        Ok(counts.into_iter().collect())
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
            self.recent_no_index(limit, days)
        }
    }

    pub fn recent_no_index(
        &self,
        limit: u32,
        days: u32,
    ) -> Result<Vec<SearchResult>, Box<dyn std::error::Error>> {
        let hits = self.substrate.find(&FindQuery::recent(days, limit))?;
        Ok(hits.into_iter().map(|h| hit_to_result(h, false)).collect())
    }

    pub fn get(&self, docid: &str, context: u32) -> Result<GetResult, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        if context == 0 {
            if let Ok(Some((hit, rel_path, stable_id, rev))) =
                self.index.get_by_docid_with_meta(&self.substrate, docid)
            {
                return Ok(GetResult {
                    docid: hit.docid,
                    body: hit.body,
                    path: Some(hit.path),
                    rel_path: Some(rel_path),
                    stable_id,
                    rev: Some(rev),
                });
            }
        }

        match self.substrate.read(&ReadRequest::docid(docid, context)) {
            Ok(res) => Ok(GetResult {
                docid: res
                    .docid
                    .unwrap_or_else(|| docid.trim_start_matches('#').to_string()),
                body: res.body,
                path: Some(res.path),
                rel_path: Some(res.rel_path),
                stable_id: res.stable_id,
                rev: Some(res.rev),
            }),
            Err(read_err) => {
                if let Ok(Some(task)) = self.find_checkbox_by_ref(docid) {
                    let res = self.substrate.read(&ReadRequest::line_range(
                        &task.path, task.line, task.line, context,
                    ))?;
                    return Ok(GetResult {
                        docid: task.ref_id.chars().take(6).collect(),
                        body: res.body,
                        path: Some(res.path),
                        rel_path: Some(res.rel_path),
                        stable_id: res.stable_id,
                        rev: Some(res.rev),
                    });
                }
                Err(read_err.into())
            }
        }
    }

    pub fn list_nodes(
        &self,
        query: &str,
        limit: u32,
    ) -> Result<Vec<NodeSummary>, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            let nodes = self.index.list_nodes(&self.substrate, query, limit)?;
            Ok(nodes.into_iter().map(Into::into).collect())
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            Ok(graph::list_nodes_markdown(&self.substrate, query, limit)?)
        }
    }

    pub fn resolve_node(
        &self,
        target: &str,
    ) -> Result<Option<NodeSummary>, Box<dyn std::error::Error>> {
        let clean = unwrap_node_target(target);
        if clean.is_empty() {
            return Ok(None);
        }
        #[cfg(feature = "sqlite-index")]
        {
            Ok(self
                .index
                .resolve_node(&self.substrate, clean)?
                .map(Into::into))
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            Ok(graph::resolve_node_markdown(&self.substrate, clean)?)
        }
    }

    fn linked_references_for(
        &self,
        title: &str,
        aliases: &[String],
    ) -> Result<Vec<BacklinkHit>, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            Ok(self
                .index
                .linked_references(&self.substrate, title, aliases)?
                .into_iter()
                .map(Into::into)
                .collect())
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            Ok(graph::linked_references_markdown(
                &self.substrate,
                title,
                aliases,
            )?)
        }
    }

    pub fn open_node(&self, target: &str) -> Result<NodeView, Box<dyn std::error::Error>> {
        let clean = unwrap_node_target(target);
        if clean.is_empty() {
            return Err("node name cannot be empty".into());
        }

        #[cfg(feature = "sqlite-index")]
        let (resolved, mut linked, unlinked) = {
            let (res_opt, linked_raw, unlinked_raw) =
                self.index.open_node_bundle(&self.substrate, clean, 5)?;
            (
                res_opt.map(Into::into),
                linked_raw
                    .into_iter()
                    .map(Into::into)
                    .collect::<Vec<BacklinkHit>>(),
                unlinked_raw
                    .into_iter()
                    .map(Into::into)
                    .collect::<Vec<UnlinkedHit>>(),
            )
        };

        #[cfg(not(feature = "sqlite-index"))]
        let resolved = self.resolve_node(clean)?;

        let node = resolved.unwrap_or_else(|| NodeSummary {
            norm_key: normalize_node_key(clean),
            zettel_id: None,
            title: clean.to_string(),
            kind: NodeKind::Virtual,
            path: None,
            aliases: Vec::new(),
            backlink_count: 0,
        });

        let body = if let Some(path) = &node.path {
            let raw = self.substrate.read(&ReadRequest::file(path))?.body;
            let (_, body_start) = parse_frontmatter(&raw);
            let lines: Vec<&str> = raw.lines().collect();
            Some(lines[body_start..].join("\n").trim().to_string())
        } else {
            None
        };

        #[cfg(not(feature = "sqlite-index"))]
        let mut linked = self.linked_references_for(&node.title, &node.aliases)?;

        let mut meeting_cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
        for hit in &mut linked {
            meeting::enrich_meeting_backlink_children_cached(
                &self.substrate,
                hit,
                &mut meeting_cache,
            );
        }

        #[cfg(not(feature = "sqlite-index"))]
        let unlinked: Vec<UnlinkedHit> = graph::unlinked_references_markdown(
            &self.substrate,
            &node.title,
            &node.aliases,
            node.path.as_deref(),
            5,
        )?;

        Ok(NodeView {
            node,
            body,
            linked,
            unlinked,
        })
    }

    pub fn open_day(&self, date: chrono::NaiveDate) -> Result<DayView, Box<dyn std::error::Error>> {
        let date_str = date.format("%Y-%m-%d").to_string();
        let path = self.substrate.paths().daily_file_for(date);
        let entries = if path.exists() {
            let raw = self.substrate.read(&ReadRequest::file(&path))?.body;
            parse_entries(&raw, &path)
                .into_iter()
                .map(|e| {
                    let first = e.body.lines().next().unwrap_or(&e.title);
                    SearchResult {
                        display: clean_display_line(first),
                        docid: e.docid,
                        path: e.path.to_string_lossy().to_string(),
                        line_start: e.line_start,
                        line_end: e.line_end,
                        score: 0.0,
                        body: e.body,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        let scheduled = self
            .linked_references_for(&date_str, &[])?
            .into_iter()
            .filter(|hit| hit.source_path != path)
            .collect();

        Ok(DayView {
            date,
            date_str,
            path,
            entries,
            scheduled,
        })
    }

    pub fn list_links(
        &self,
        query: &str,
        limit: u32,
    ) -> Result<Vec<SavedLink>, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            let urls = self.index.list_urls(&self.substrate, query, limit)?;
            Ok(urls
                .into_iter()
                .map(|u| SavedLink {
                    source_label: blink_index_sqlite::file_display_label(&u.path),
                    docid: u.docid,
                    path: u.path,
                    line: u.line,
                    url: u.url,
                    label: u.label,
                    context: u.context,
                })
                .collect())
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            Ok(graph::list_saved_links(&self.substrate, query, limit)?)
        }
    }

    pub fn link_unlinked(
        &self,
        hit: &UnlinkedHit,
        canonical_title: &str,
    ) -> Result<PathBuf, CoreError> {
        let path =
            graph::link_unlinked_reference(&self.substrate, &self.substrate, hit, canonical_title)?;
        self.refresh_paths(std::slice::from_ref(&path));
        Ok(path)
    }

    pub fn promote_block(
        &self,
        docid: &str,
        title_override: Option<&str>,
    ) -> Result<PromoteReceipt, CoreError> {
        let receipt =
            graph::promote_block(&self.substrate, &self.substrate, docid, title_override)?;
        self.refresh_paths(&[receipt.note_path.clone(), receipt.source_path.clone()]);
        Ok(receipt)
    }

    pub fn mutate(&self, mutation: &Mutation) -> Result<MutationReceipt, CoreError> {
        let receipt = self.substrate.mutate(mutation)?;
        self.clear_ref_hints_for_path(&receipt.path);
        self.refresh_paths(std::slice::from_ref(&receipt.path));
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

    pub fn doctor_verify(&self) -> Result<DoctorReport, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            maintenance::doctor_with_options(&self.paths, &self.substrate, &self.index, true)
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            maintenance::doctor_with_options(&self.paths, &self.substrate, true)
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
        let count = flush_fallback(&self.paths, &self.substrate)?;
        if count > 0 {
            self.invalidate_sync();
        }
        Ok(count)
    }

    pub fn begin_session(&self, title: String) -> io::Result<SessionContext> {
        SessionContext::new(&self.paths, title)
    }

    pub fn save_session(&self, ctx: &SessionContext) -> io::Result<()> {
        session::save_session(&self.substrate, ctx)?;
        self.invalidate_sync();
        Ok(())
    }

    pub fn recover_sessions(&self) -> io::Result<u32> {
        let count = session::recover_all(&self.paths, &self.substrate)?;
        if count > 0 {
            self.invalidate_sync();
        }
        Ok(count)
    }

    pub fn list_meeting_suggestions(
        &self,
        query: &str,
        today: chrono::NaiveDate,
    ) -> Vec<MeetingSuggestion> {
        #[cfg(feature = "sqlite-index")]
        if let Ok(indexed) = self.index.list_meetings(&self.substrate) {
            return suggestions_from_indexed_meetings(indexed, query, today);
        }
        meeting::list_meeting_suggestions(&self.substrate, query, today)
    }

    pub fn ensure_meeting_section(
        &self,
        path: &Path,
        meeting_line: u32,
        section: MeetingSection,
    ) -> io::Result<u32> {
        if let Some(rec) = meeting::inspect_meeting_at(&self.substrate, path, meeting_line)? {
            let existing = match section {
                MeetingSection::Prep => rec.prep_line,
                MeetingSection::Notes => rec.notes_line,
            };
            if let Some(line) = existing {
                return Ok(line);
            }
        }
        let note = self.capture_under(path, meeting_line, section.as_heading())?;
        Ok(note.line_start)
    }

    pub fn list_open_checkboxes(&self, opts: CheckboxListOptions) -> io::Result<Vec<CheckboxItem>> {
        #[cfg(feature = "sqlite-index")]
        if let Ok(tasks) = self
            .index
            .list_tasks(&self.substrate, false, Some(opts.days))
        {
            let mut items = indexed_tasks_to_checkbox_items(tasks);
            checkbox::sort_chronologically(&mut items);
            items.truncate(opts.limit as usize);
            return Ok(items);
        }
        let (items, migrated) = checkbox::list_open(&self.substrate, &self.substrate, opts)
            .map_err(core_to_io_error)?;
        self.refresh_paths(&migrated);
        Ok(items)
    }

    pub fn load_task_order(&self) -> Vec<String> {
        fs::read(self.paths.state().join("task_order.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save_task_order(&self, ordered_refs: &[String]) -> io::Result<()> {
        let state = self.paths.state();
        fs::create_dir_all(&state)?;
        let mut temp = tempfile::NamedTempFile::new_in(&state)?;
        serde_json::to_writer(&mut temp, ordered_refs)?;
        temp.as_file().sync_all()?;
        temp.persist(state.join("task_order.json"))?;
        Ok(())
    }

    pub fn list_all_open_checkboxes(&self) -> io::Result<Vec<CheckboxItem>> {
        self.list_scope_checkboxes(false, &self.load_task_order())
    }

    pub fn find_checkbox_by_ref(&self, raw_ref: &str) -> io::Result<Option<CheckboxItem>> {
        let needle = raw_ref
            .trim()
            .trim_start_matches('#')
            .trim_start_matches('^')
            .to_ascii_lowercase();
        if !(4..=16).contains(&needle.len()) || !needle.chars().all(|c| c.is_ascii_hexdigit()) {
            return Ok(None);
        }
        let items = self.list_scope_checkboxes(true, &[])?;
        let mut exact = items
            .iter()
            .filter(|item| item.ref_id.eq_ignore_ascii_case(&needle))
            .cloned()
            .collect::<Vec<_>>();
        if exact.len() == 1 {
            return Ok(exact.pop());
        }
        if exact.len() > 1 {
            return Ok(None);
        }
        let mut prefix = items
            .into_iter()
            .filter(|item| item.ref_id.to_ascii_lowercase().starts_with(&needle))
            .collect::<Vec<_>>();
        if prefix.len() == 1 {
            Ok(prefix.pop())
        } else {
            Ok(None)
        }
    }

    fn record_unique_ref_hints(&self, items: &[CheckboxItem]) {
        let mut counts: std::collections::HashMap<String, usize> =
            std::collections::HashMap::with_capacity(items.len());
        for item in items {
            *counts.entry(item.ref_id.to_ascii_lowercase()).or_insert(0) += 1;
        }
        if let Ok(mut hints) = self.ref_hints.lock() {
            for item in items {
                let key = item.ref_id.to_ascii_lowercase();
                if counts.get(&key).copied() == Some(1) {
                    hints.insert(key, (item.path.clone(), item.line));
                } else {
                    hints.remove(&key);
                }
            }
        }
    }

    pub(crate) fn list_scope_checkboxes(
        &self,
        include_done: bool,
        order: &[String],
    ) -> io::Result<Vec<CheckboxItem>> {
        #[cfg(feature = "sqlite-index")]
        if let Ok(tasks) = self.index.list_tasks(&self.substrate, include_done, None) {
            let mut items = indexed_tasks_to_checkbox_items(tasks);
            checkbox::sort_tasks(&mut items, order, |item| item);
            self.record_unique_ref_hints(&items);
            return Ok(items);
        }
        let opts = CheckboxListOptions {
            days: u32::MAX,
            limit: u32::MAX,
        };
        let mut items = if include_done {
            checkbox::list_tasks_fast(&self.substrate, opts, true)
        } else {
            checkbox::list_open_fast(&self.substrate, opts)
        }
        .map_err(core_to_io_error)?;
        checkbox::sort_tasks(&mut items, order, |item| item);
        self.record_unique_ref_hints(&items);
        Ok(items)
    }

    pub fn toggle_checkbox_by_ref(
        &self,
        ref_id: &str,
    ) -> Result<(bool, CheckboxMutationReceipt), CompleteError> {
        let receipt = self.change_checkbox_by_ref(ref_id, |line| {
            checkbox::toggle_checkbox_line(line).map(|(_, line)| line)
        })?;
        let done = !receipt.item.done;
        let spawned_next = done
            .then(|| self.spawn_next_checkbox(&receipt.item))
            .flatten();
        if let Some((note, _)) = &spawned_next {
            self.refresh_paths(std::slice::from_ref(&note.filepath));
        }
        Ok((
            done,
            CheckboxMutationReceipt {
                spawned_next,
                ..receipt
            },
        ))
    }

    pub fn set_checkbox_priority_by_ref(
        &self,
        ref_id: &str,
        priority: Option<u8>,
    ) -> Result<CheckboxMutationReceipt, CompleteError> {
        if priority.is_some_and(|p| !(1..=3).contains(&p)) {
            return Err(
                io::Error::new(io::ErrorKind::InvalidInput, "priority must be 1, 2, or 3").into(),
            );
        }
        self.change_checkbox_by_ref(ref_id, |line| {
            checkbox::set_checkbox_priority_line(line, priority)
        })
    }

    fn change_checkbox_by_ref(
        &self,
        ref_id: &str,
        transform: impl Fn(&str) -> Option<String>,
    ) -> Result<CheckboxMutationReceipt, CompleteError> {
        const MAX_CONFLICT_RETRIES: usize = 16;
        let exact_key = ref_id
            .trim()
            .trim_start_matches('#')
            .trim_start_matches('^')
            .to_ascii_lowercase();
        let mut attempt = 0usize;
        loop {
            match self.try_change_checkbox_once(ref_id, &exact_key, &transform) {
                Err(CompleteError::Io(ref e))
                    if e.kind() == io::ErrorKind::InvalidData
                        && attempt + 1 < MAX_CONFLICT_RETRIES =>
                {
                    attempt += 1;
                    std::thread::yield_now();
                }
                other => return other,
            }
        }
    }

    fn try_change_checkbox_once(
        &self,
        ref_id: &str,
        exact_key: &str,
        transform: &impl Fn(&str) -> Option<String>,
    ) -> Result<CheckboxMutationReceipt, CompleteError> {
        let hint = self
            .ref_hints
            .lock()
            .ok()
            .and_then(|hints| hints.get(exact_key).cloned());
        let hint_attempt = match hint {
            Some((hint_path, hint_line)) => match checkbox::mutate_checkbox_at_hint(
                &self.substrate,
                &self.substrate,
                &hint_path,
                hint_line,
                exact_key,
                transform,
            ) {
                Ok(res) => Some(res),
                Err(CompleteError::Io(e)) if e.kind() == io::ErrorKind::InvalidData => {
                    return Err(CompleteError::Io(e));
                }
                Err(_) => {
                    if let Ok(mut hints) = self.ref_hints.lock() {
                        hints.remove(exact_key);
                    }
                    None
                }
            },
            None => None,
        };

        let fast_attempt = hint_attempt.or_else(|| {
            self.find_checkbox_by_ref(ref_id)
                .ok()
                .flatten()
                .filter(|item| item.ref_id.eq_ignore_ascii_case(exact_key))
                .and_then(|item| {
                    checkbox::replace_checkbox_direct(
                        &self.substrate,
                        &self.substrate,
                        item,
                        transform,
                    )
                    .ok()
                })
        });

        let (item, old_line, new_line, migrated) = match fast_attempt {
            Some(res) => res,
            None => checkbox::mutate_checkbox_by_ref(
                &self.substrate,
                &self.substrate,
                ref_id,
                transform,
            )?,
        };
        if let Ok(mut hints) = self.ref_hints.lock() {
            hints.insert(
                item.ref_id.to_ascii_lowercase(),
                (item.path.clone(), item.line),
            );
        }
        if !migrated.is_empty() {
            self.refresh_paths(&migrated);
        }
        self.invalidate_sync();
        Ok(CheckboxMutationReceipt {
            item,
            old_line,
            new_line,
            spawned_next: None,
            migrated_refs: !migrated.is_empty(),
        })
    }

    pub fn complete_checkbox_receipt(
        &self,
        ref_or_text: &str,
    ) -> Result<CheckboxMutationReceipt, CompleteError> {
        let (item, old_line, new_line, migrated) =
            checkbox::complete(&self.substrate, &self.substrate, ref_or_text)?;
        self.refresh_paths(&migrated);
        self.refresh_paths(std::slice::from_ref(&item.path));

        let spawned_next = self.spawn_next_checkbox(&item);
        Ok(CheckboxMutationReceipt {
            item,
            old_line,
            new_line,
            spawned_next,
            migrated_refs: !migrated.is_empty(),
        })
    }

    fn spawn_next_checkbox(&self, item: &CheckboxItem) -> Option<(NoteRef, chrono::NaiveDate)> {
        let today = chrono::Local::now().date_naive();
        let rec = dates::detect_recurrence(&item.text, today)?;
        let base = dates::extract_first_iso_date(&item.text)
            .or_else(|| file_date(&item.path))
            .unwrap_or(today);
        let next_date = dates::next_recurrence_date(&rec.rule, base, today);
        let next_text = dates::replace_or_append_iso_date(&item.text, next_date);
        let next_cb = create_checkbox_ref(&format!("- [ ] {next_text}"));
        self.capture_raw_for_date(next_date, &next_cb)
            .ok()
            .map(|note| (note, next_date))
    }

    pub fn complete_checkbox_item(&self, ref_or_text: &str) -> Result<CheckboxItem, CompleteError> {
        self.complete_checkbox_receipt(ref_or_text).map(|r| r.item)
    }

    pub fn complete_checkbox(&self, ref_or_text: &str) -> Result<(), CompleteError> {
        self.complete_checkbox_item(ref_or_text).map(|_| ())
    }

    pub fn defer_checkbox(
        &self,
        ref_or_text: &str,
        date: chrono::NaiveDate,
    ) -> Result<CheckboxMutationReceipt, CompleteError> {
        let (item, old_line, new_line, migrated) =
            checkbox::defer(&self.substrate, &self.substrate, ref_or_text, date)?;
        self.refresh_paths(&migrated);
        self.refresh_paths(std::slice::from_ref(&item.path));
        Ok(CheckboxMutationReceipt {
            item,
            old_line,
            new_line,
            spawned_next: None,
            migrated_refs: !migrated.is_empty(),
        })
    }

    pub fn list_rollover_checkboxes(
        &self,
        today: chrono::NaiveDate,
    ) -> io::Result<Vec<CheckboxItem>> {
        let open = self.list_open_checkboxes(CheckboxListOptions::default())?;
        Ok(open
            .into_iter()
            .filter(|item| {
                dates::extract_first_iso_date(&item.text)
                    .or_else(|| file_date(&item.path))
                    .is_some_and(|d| d < today)
            })
            .collect())
    }

    pub fn add_alias(
        &self,
        target: &str,
        alias: &str,
    ) -> Result<(String, Vec<String>), Box<dyn std::error::Error>> {
        let clean_alias = alias.trim();
        if clean_alias.is_empty() {
            return Err("alias cannot be empty".into());
        }
        let view = self.open_node(target)?;
        if chrono::NaiveDate::parse_from_str(&view.node.title, "%Y-%m-%d").is_ok() {
            return Err("cannot attach aliases to a daily date page".into());
        }
        let note_path = match view.node.path.filter(|p| p.exists()) {
            Some(p) => p,
            None => {
                self.create_note(&view.node.title, "", Vec::new(), Vec::new())?
                    .filepath
            }
        };
        let aliases =
            graph::add_alias_to_note_file(self.substrate.paths(), &note_path, clean_alias)?;
        self.refresh_paths(std::slice::from_ref(&note_path));
        Ok((view.node.title, aliases))
    }

    pub fn list_templates(&self) -> io::Result<Vec<TemplateSummary>> {
        templates::list_templates(&self.paths.templates())
    }

    pub fn load_template(&self, name: &str) -> io::Result<Option<(TemplateSummary, String)>> {
        templates::load_template(&self.paths.templates(), name)
    }

    pub fn create_template(&self, name: &str) -> io::Result<PathBuf> {
        templates::create_template(&self.paths.templates(), name)
    }

    pub fn refresh_paths(&self, paths: &[PathBuf]) {
        #[cfg(feature = "sqlite-index")]
        {
            self.index.invalidate_sync();
            if blink_core::DerivedIndex::is_available(&self.index) {
                for path in paths {
                    let _ =
                        blink_core::DerivedIndex::refresh_file(&self.index, &self.substrate, path);
                }
            }
        }
        #[cfg(not(feature = "sqlite-index"))]
        let _ = paths;
    }
}

#[cfg(feature = "sqlite-index")]
fn indexed_tasks_to_checkbox_items(
    mut tasks: Vec<blink_index_sqlite::IndexedTask>,
) -> Vec<CheckboxItem> {
    tasks.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.line.cmp(&b.line)));
    let mut seen = HashSet::with_capacity(tasks.len());
    tasks
        .into_iter()
        .map(|t| {
            let ref_id = if seen.insert(t.ref_id.clone()) {
                t.ref_id
            } else {
                compute_docid(&t.path, t.line, "")
            };
            CheckboxItem {
                done: t.done,
                priority: t.priority,
                text: t.text,
                path: t.path,
                line: t.line,
                ref_id,
            }
        })
        .collect()
}

#[cfg(feature = "sqlite-index")]
fn suggestions_from_indexed_meetings(
    indexed: Vec<blink_index_sqlite::IndexedMeeting>,
    query: &str,
    today: chrono::NaiveDate,
) -> Vec<MeetingSuggestion> {
    use crate::adapters::meeting::MeetingSuggestionKind;
    use std::cmp::Reverse;

    let words: Vec<String> = meeting::normalize_meeting_key(query)
        .split_whitespace()
        .map(str::to_string)
        .collect();

    struct Row {
        m: blink_index_sqlite::IndexedMeeting,
        date: chrono::NaiveDate,
        match_key: String,
    }

    let mut bucket1: Vec<Row> = Vec::new();
    let mut bucket2: Vec<Row> = Vec::new();
    let mut active_keys: HashSet<String> = HashSet::new();
    let mut past_by_key: HashMap<String, Row> = HashMap::new();

    for m in indexed {
        let Ok(date) = chrono::NaiveDate::parse_from_str(&m.date, "%Y-%m-%d") else {
            continue;
        };
        let match_key = meeting::normalize_meeting_key(&m.raw_title);
        if !words.iter().all(|w| match_key.contains(w)) {
            continue;
        }
        let row = Row { m, date, match_key };
        if row.date > today {
            active_keys.insert(row.match_key.clone());
            bucket1.push(row);
        } else if row.date == today {
            active_keys.insert(row.match_key.clone());
            if row.m.notes_count == 0 {
                bucket1.push(row);
            } else {
                bucket2.push(row);
            }
        } else {
            let replace = past_by_key
                .get(&row.match_key)
                .is_none_or(|prev| (row.date, row.m.line_start) > (prev.date, prev.m.line_start));
            if replace {
                past_by_key.insert(row.match_key.clone(), row);
            }
        }
    }

    bucket1.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then_with(|| a.m.time_label.cmp(&b.m.time_label))
            .then_with(|| a.m.line_start.cmp(&b.m.line_start))
    });
    bucket2.sort_by(|a, b| {
        a.m.time_label
            .cmp(&b.m.time_label)
            .then_with(|| a.m.line_start.cmp(&b.m.line_start))
    });

    let mut bucket3: Vec<Row> = past_by_key
        .into_values()
        .filter(|r| !active_keys.contains(&r.match_key))
        .collect();
    bucket3.sort_by_key(|r| (Reverse(r.date), Reverse(r.m.line_start)));

    let format_meta = |m: &blink_index_sqlite::IndexedMeeting, section: MeetingSection| -> String {
        match (m.prep_count, m.notes_count) {
            (0, 0) => section.label().to_string(),
            (p, 0) => format!("{p} prep"),
            (0, n) => format!("{n} notes"),
            (p, n) => format!("{p} prep, {n} notes"),
        }
    };

    let mut suggestions = Vec::new();
    for r in bucket1 {
        let section = if r.date > today {
            MeetingSection::Prep
        } else {
            MeetingSection::Notes
        };
        let date_label =
            meeting::format_relative_date_time(r.date, today, r.m.time_label.as_deref());
        let meta = format_meta(&r.m, section);
        suggestions.push(MeetingSuggestion {
            kind: MeetingSuggestionKind::Existing {
                path: r.m.path,
                date: r.date,
                meeting_line: r.m.line_start,
                section,
            },
            raw_title: r.m.raw_title,
            display_title: r.m.title,
            date_label,
            meta,
        });
    }
    for r in bucket2 {
        let section = MeetingSection::Notes;
        let date_label =
            meeting::format_relative_date_time(r.date, today, r.m.time_label.as_deref());
        let meta = format_meta(&r.m, section);
        suggestions.push(MeetingSuggestion {
            kind: MeetingSuggestionKind::Existing {
                path: r.m.path,
                date: r.date,
                meeting_line: r.m.line_start,
                section,
            },
            raw_title: r.m.raw_title,
            display_title: r.m.title,
            date_label,
            meta,
        });
    }
    for r in bucket3 {
        suggestions.push(MeetingSuggestion {
            kind: MeetingSuggestionKind::RecurringTitle { last_date: r.date },
            raw_title: r.m.raw_title,
            display_title: r.m.title,
            date_label: "\u{21bb}".to_string(),
            meta: format!("last: {}", r.date.format("%b %-d")),
        });
    }

    suggestions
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
        rev: rec.rev,
    }
}

/// Return `Some(tag)` if `query` is a standalone `#tag`, `#[Multi Word]`, or `#[[Multi Word]]` query.
pub fn is_single_tag_query(query: &str) -> Option<&str> {
    is_single_sigil_query(
        query,
        '#',
        |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/'),
        '/',
    )
}

/// Return `Some(name)` if `query` is a standalone `@mention`, `@[First Last]`, or `@[[First Last]]` query.
pub fn is_single_mention_query(query: &str) -> Option<&str> {
    is_single_sigil_query(
        query,
        '@',
        |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'),
        '.',
    )
}

fn is_single_sigil_query(
    query: &str,
    sigil: char,
    allowed_byte: fn(u8) -> bool,
    trim_trailing: char,
) -> Option<&str> {
    let trimmed = query.trim();
    let rest = trimmed.strip_prefix(sigil)?;
    if let Some(inner) = rest.strip_prefix("[[").and_then(|s| s.strip_suffix("]]")) {
        let clean = inner.trim();
        if clean.is_empty() || clean.contains("]]") || clean.contains('\n') {
            return None;
        }
        return Some(clean);
    }
    if let Some(inner) = rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let clean = inner.trim();
        if clean.is_empty() || clean.contains('[') || clean.contains(']') || clean.contains('\n') {
            return None;
        }
        return Some(clean);
    }
    let name = rest.trim_end_matches(trim_trailing);
    let first = name.as_bytes().first().copied()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    if !name.bytes().all(allowed_byte) {
        return None;
    }
    Some(name)
}

fn clean_display_line(line: &str) -> String {
    let hidden = hide_checkbox_ref(line);
    let trimmed = hidden.trim_start();
    if trimmed.starts_with("- [ ] ")
        || trimmed.starts_with("- [x] ")
        || trimmed.starts_with("- [X] ")
    {
        trimmed.to_string()
    } else {
        strip_bullet_prefix(trimmed).unwrap_or(trimmed).to_string()
    }
}

fn hit_to_result(hit: FindHit, explain: bool) -> SearchResult {
    let raw_first = hit.body.lines().next().unwrap_or(&hit.title);
    let first_line = clean_display_line(raw_first);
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

fn backlink_to_search_result(hit: BacklinkHit, explain: bool) -> SearchResult {
    let first_line = clean_display_line(&hit.line_text);
    let display = if explain {
        format!("#{} 1.00 {}", hit.source_docid, first_line)
    } else {
        first_line
    };
    SearchResult {
        display,
        docid: hit.source_docid,
        path: hit.source_path.to_string_lossy().to_string(),
        line_start: hit.source_line,
        line_end: hit.source_line,
        score: -1.0,
        body: hit.line_text,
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
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;

    #[test]
    fn captures_and_recalls_via_facade() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Blink::with_home(dir.path().to_path_buf());
        engine.capture("facade note").unwrap();
        let hits = engine.recall("facade", RecallOptions::default()).unwrap();
        assert!(!hits.is_empty());
    }

    #[test]
    fn scoped_toggle_round_trips_exact_refs_and_spawns_only_on_completion() {
        let dir = tempfile::tempdir().unwrap();
        let eng = Blink::with_home(dir.path().to_path_buf());
        let note = eng
            .capture_raw("- [ ] water herbs every week ^ab12345678901234")
            .unwrap();
        assert!(matches!(
            eng.toggle_checkbox_by_ref("ab1234"),
            Err(CompleteError::NotFound)
        ));
        let (done, completed) = eng.toggle_checkbox_by_ref("#AB12345678901234").unwrap();
        assert!(done);
        assert!(completed.new_line.contains("[x] water herbs"));
        let (next, _) = completed.spawned_next.unwrap();
        let next_before = fs::read_to_string(&next.filepath).unwrap();
        let (done, reopened) = eng.toggle_checkbox_by_ref("ab12345678901234").unwrap();
        assert!(!done);
        assert!(reopened.item.done);
        assert!(reopened.spawned_next.is_none());
        assert!(fs::read_to_string(note.filepath)
            .unwrap()
            .contains("- [ ] water herbs"));
        assert_eq!(fs::read_to_string(next.filepath).unwrap(), next_before);
    }

    #[test]
    fn scoped_priority_and_order_round_trip_including_old_tasks() {
        let dir = tempfile::tempdir().unwrap();
        let eng = Blink::with_home(dir.path().to_path_buf());
        let old = chrono::NaiveDate::from_ymd_opt(2001, 2, 3).unwrap();
        let note = eng
            .capture_raw_for_date(old, "- [ ] old task ^aaaaaaaaaaaaaaaa")
            .unwrap();
        eng.capture_raw("- [ ] new task ^bbbbbbbbbbbbbbbb").unwrap();
        let ids = |eng: &Blink| {
            eng.list_all_open_checkboxes()
                .unwrap()
                .into_iter()
                .map(|item| item.ref_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&eng), ["bbbbbbbbbbbbbbbb", "aaaaaaaaaaaaaaaa"]);
        eng.save_task_order(&["aaaaaaaaaaaaaaaa".into(), "bbbbbbbbbbbbbbbb".into()])
            .unwrap();
        assert_eq!(ids(&eng), ["aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb"]);
        let receipt = eng
            .set_checkbox_priority_by_ref("#BBBBBBBBBBBBBBBB", Some(1))
            .unwrap();
        assert_eq!(receipt.old_line, "- [ ] new task ^bbbbbbbbbbbbbbbb");
        assert_eq!(receipt.new_line, "- [ ] new task #p1 ^bbbbbbbbbbbbbbbb");
        assert_eq!(ids(&eng), ["bbbbbbbbbbbbbbbb", "aaaaaaaaaaaaaaaa"]);
        eng.toggle_checkbox_by_ref("aaaaaaaaaaaaaaaa").unwrap();
        eng.set_checkbox_priority_by_ref("aaaaaaaaaaaaaaaa", Some(2))
            .unwrap();
        assert!(fs::read_to_string(note.filepath)
            .unwrap()
            .contains("[x] old task #p2"));
    }

    #[test]
    fn scoped_listing_keeps_copied_refs_read_only_until_a_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let eng = Blink::with_home(dir.path().to_path_buf());
        let note = eng.capture_raw("- [ ] first ^aaaaaaaaaaaaaaaa").unwrap();
        eng.capture_raw("- [ ] copied ^aaaaaaaaaaaaaaaa").unwrap();
        let before = fs::read_to_string(&note.filepath).unwrap();

        let listed = eng.list_all_open_checkboxes().unwrap();
        assert_eq!(fs::read_to_string(&note.filepath).unwrap(), before);
        assert_ne!(listed[0].ref_id, listed[1].ref_id);
        let (done, changed) = eng.toggle_checkbox_by_ref(&listed[1].ref_id).unwrap();
        assert!(done);
        assert!(changed.migrated_refs);
        let content = fs::read_to_string(note.filepath).unwrap();
        assert!(content.contains("- [ ] first ^aaaaaaaaaaaaaaaa"));
        assert!(content.contains(&format!("- [x] copied ^{}", changed.item.ref_id)));
    }

    #[test]
    fn task_order_is_replaceable_and_disposable() {
        let dir = tempfile::tempdir().unwrap();
        let eng = Blink::with_home(dir.path().to_path_buf());
        assert!(eng.load_task_order().is_empty());
        eng.save_task_order(&["first".into(), "second".into()])
            .unwrap();
        assert_eq!(eng.load_task_order(), ["first", "second"]);
        eng.save_task_order(&["second".into()]).unwrap();
        let path = eng.paths().state().join("task_order.json");
        assert_eq!(fs::read_to_string(&path).unwrap(), r#"["second"]"#);
        assert_eq!(
            fs::read_dir(eng.paths().state())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().unwrap().is_file())
                .count(),
            1
        );
        fs::write(&path, "[broken").unwrap();
        assert!(eng.load_task_order().is_empty());
        eng.save_task_order(&["recovered".into()]).unwrap();
        assert_eq!(eng.load_task_order(), ["recovered"]);
    }
}
