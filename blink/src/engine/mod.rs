//! Core Blink facade — delegates kernel operations to `blink-core` and composes adapters.

pub mod types;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fs, io};

use blink_core::frontmatter::{
    parse_yaml_frontmatter, parse_yaml_frontmatter_strict, patch_frontmatter, ParsedFrontmatter,
    YamlValue,
};
use blink_core::fs_safe::{compute_rev, read_file_contained};
#[cfg(feature = "sqlite-index")]
use blink_core::markdown::compute_docid;
#[cfg(not(feature = "sqlite-index"))]
use blink_core::markdown::{extract_links, parse_blocks};
use blink_core::markdown::{
    file_date, normalize_node_key, note_stem_title, parse_entries, parse_frontmatter,
    strip_bullet_prefix, unwrap_node_target,
};
#[cfg(not(feature = "sqlite-index"))]
use blink_core::LinkKind;
use blink_core::{
    CapturePort, CaptureRecord, CaptureRequest, CaptureTarget, CoreError, FileLock, FindHit,
    FindPort, FindQuery, MarkdownSubstrate, MutatePort, Mutation, MutationReceipt, PropOp,
    ReadPort, ReadRequest, ReadResult,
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
use crate::adapters::trail::{self, TrailEvent, TrailEventInput};
use crate::adapters::wal::{self, WalEntry, WalState};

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
        let req = if date == today {
            CaptureRequest::timestamped(expanded)
        } else {
            CaptureRequest::raw(expanded)
        }
        .with_target(CaptureTarget::Date(date));
        let rec = self.substrate.capture(&req).map_err(core_to_io_error)?;
        self.refresh_paths(std::slice::from_ref(&rec.filepath));
        Ok(map_capture_record(rec))
    }

    pub fn capture_raw_for_date(&self, date: chrono::NaiveDate, text: &str) -> io::Result<NoteRef> {
        let expanded = dates::expand_natural_date_links(text, chrono::Local::now().date_naive());
        let rec = self
            .substrate
            .capture(&CaptureRequest::raw(expanded).with_target(CaptureTarget::Date(date)))
            .map_err(core_to_io_error)?;
        self.refresh_paths(std::slice::from_ref(&rec.filepath));
        Ok(map_capture_record(rec))
    }

    pub fn capture_under(&self, path: &Path, parent_line: u32, text: &str) -> io::Result<NoteRef> {
        let expanded = dates::expand_natural_date_links(text, chrono::Local::now().date_naive());
        let rec = self
            .substrate
            .capture(
                &CaptureRequest::raw(expanded).with_target(CaptureTarget::UnderBlock {
                    path: path.to_path_buf(),
                    parent_line,
                }),
            )
            .map_err(core_to_io_error)?;
        self.refresh_paths(std::slice::from_ref(&rec.filepath));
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
            if let Ok(Some(hit)) = self.index.get_by_docid(&self.substrate, docid) {
                return Ok(GetResult {
                    docid: hit.docid,
                    body: hit.body,
                    path: Some(hit.path),
                    rel_path: None,
                    stable_id: None,
                    rev: None,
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
                        &task.path,
                        task.line,
                        task.line,
                        context,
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
        self.refresh_paths(std::slice::from_ref(&receipt.path));
        Ok(receipt)
    }

    pub fn put_file(
        &self,
        rel_path: &Path,
        content: &str,
        expect_rev: Option<&str>,
        create_only: bool,
    ) -> Result<MutationReceipt, CoreError> {
        let validated = self.substrate.paths().validate_notebook_path(rel_path)?;
        let display_rel = self.substrate.paths().rel_path(&validated)?;
        reject_trail_mutation_path(&display_rel)?;
        let lock = FileLock::acquire(&self.substrate.paths().lock_file())?;
        if let Ok(meta) = fs::symlink_metadata(&validated) {
            if !meta.file_type().is_symlink() && meta.file_type().is_file() && !create_only {
                let existing_bytes =
                    read_file_contained(&self.substrate.paths().notebook_dir, &validated)?;
                if let Some(exp) = expect_rev {
                    let actual = compute_rev(&existing_bytes);
                    if actual != exp {
                        return Err(CoreError::Conflict(format!(
                            "rev mismatch on {display_rel}: expected {exp}, actual {actual}"
                        )));
                    }
                }
                let existing_text = std::str::from_utf8(&existing_bytes).map_err(|err| {
                    CoreError::InvalidInput(format!(
                        "existing document {display_rel} is not valid UTF-8: {err}"
                    ))
                })?;
                let fm = parse_yaml_frontmatter(existing_text);
                if is_sealed_frontmatter(&fm) {
                    return Err(CoreError::Conflict(format!(
                        "document {display_rel} is sealed and cannot be modified in place"
                    )));
                }
            }
        }
        let receipt = self.substrate.put_file_with_lock(
            &lock,
            &validated,
            content,
            expect_rev,
            create_only,
        )?;
        drop(lock);
        self.refresh_paths(std::slice::from_ref(&receipt.path));
        Ok(receipt)
    }

    pub fn amend_file(
        &self,
        target: &str,
        expect_rev: &str,
        prop_ops: Vec<PropOp>,
        replace_body: Option<String>,
    ) -> Result<MutationReceipt, CoreError> {
        let path = self.resolve_doc_path(target)?;
        let display_rel = self.substrate.paths().rel_path(&path)?;
        reject_trail_mutation_path(&display_rel)?;
        let lock = FileLock::acquire(&self.substrate.paths().lock_file())?;
        let existing_bytes = read_file_contained(&self.substrate.paths().notebook_dir, &path)?;
        let actual = compute_rev(&existing_bytes);
        if actual != expect_rev {
            return Err(CoreError::Conflict(format!(
                "rev mismatch on {display_rel}: expected {expect_rev}, actual {actual}"
            )));
        }
        let existing_text = std::str::from_utf8(&existing_bytes).map_err(|err| {
            CoreError::InvalidInput(format!(
                "existing document {display_rel} is not valid UTF-8: {err}"
            ))
        })?;
        let fm = parse_yaml_frontmatter(existing_text);
        if is_sealed_frontmatter(&fm) {
            return Err(CoreError::Conflict(format!(
                "document {display_rel} is sealed and cannot be modified in place"
            )));
        }
        let receipt = self.substrate.amend_file_with_lock(
            &lock,
            &path,
            expect_rev,
            &prop_ops,
            replace_body.as_deref(),
        )?;
        drop(lock);
        self.refresh_paths(std::slice::from_ref(&receipt.path));
        Ok(receipt)
    }

    fn resolve_doc_path(&self, target: &str) -> Result<PathBuf, CoreError> {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput("target cannot be empty".into()));
        }
        if let Ok(validated) = self.substrate.paths().validate_notebook_path(Path::new(trimmed)) {
            if validated.exists() {
                return Ok(validated);
            }
        }
        #[cfg(feature = "sqlite-index")]
        if let Ok(Some(p)) = self.index.resolve_stable_id(&self.substrate, trimmed) {
            return Ok(p);
        }
        if let Ok(res) = self.substrate.read(&ReadRequest::stable_id(trimmed)) {
            return Ok(res.path);
        }
        Err(CoreError::NotFound(format!(
            "document not found: {trimmed}"
        )))
    }

    fn read_doc_result(&self, target: &str) -> Result<ReadResult, CoreError> {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput("target cannot be empty".into()));
        }
        if let Ok(validated) = self.substrate.paths().validate_notebook_path(Path::new(trimmed)) {
            if validated.exists() {
                return self.substrate.read(&ReadRequest::file(validated));
            }
        }
        #[cfg(feature = "sqlite-index")]
        if let Ok(Some(p)) = self.index.resolve_stable_id(&self.substrate, trimmed) {
            return self.substrate.read(&ReadRequest::file(p));
        }
        if let Ok(res) = self.substrate.read(&ReadRequest::stable_id(trimmed)) {
            return Ok(res);
        }
        if trimmed.starts_with('#')
            || (trimmed.len() == 6 && trimmed.chars().all(|c| c.is_ascii_hexdigit()))
        {
            return self.substrate.read(&ReadRequest::docid(trimmed, 0));
        }
        Err(CoreError::NotFound(format!(
            "document not found: {trimmed}"
        )))
    }

    pub fn get_doc(
        &self,
        target: &str,
        include_backlinks: bool,
    ) -> Result<DocView, Box<dyn std::error::Error>> {
        let res = self.read_doc_result(target)?;
        let fm = parse_yaml_frontmatter(&res.body);
        let title = fm.title().unwrap_or_else(|| {
            if let Some(d) = file_date(&res.path) {
                d.format("%Y-%m-%d").to_string()
            } else {
                res.body
                    .lines()
                    .skip(fm.body_start_line)
                    .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
                    .unwrap_or_else(|| note_stem_title(&res.path))
            }
        });
        let frontmatter: serde_json::Value =
            serde_json::from_str(&fm.to_json_string()).unwrap_or_else(|_| serde_json::json!({}));

        let superseded_by = self.superseded_by_for(&res.rel_path, fm.id().as_deref(), &title)?;
        let backlinks = if include_backlinks {
            let mut node_keys = vec![title.clone()];
            if let Some(id) = res.stable_id.as_ref() {
                if !node_keys.contains(id) {
                    node_keys.push(id.clone());
                }
            }
            let mut hits = Vec::new();
            let mut seen = HashSet::new();
            for key in node_keys {
                if let Ok(view) = self.open_node(&key) {
                    for b in view.linked {
                        if seen.insert((b.source_path.clone(), b.source_line, b.line_text.clone()))
                        {
                            hits.push(DocBacklink {
                                source_docid: b.source_docid,
                                source_path: b.source_path,
                                source_label: b.source_label,
                                source_line: b.source_line,
                                parent_text: b.parent_text,
                                line_text: b.line_text,
                                child_lines: b.child_lines,
                            });
                        }
                    }
                }
            }
            hits
        } else {
            Vec::new()
        };

        Ok(DocView {
            path: res.path,
            rel_path: res.rel_path,
            stable_id: res.stable_id,
            docid: res.docid,
            rev: res.rev,
            title,
            frontmatter,
            body: res.body,
            backlinks,
            superseded_by,
        })
    }

    fn superseded_by_for(
        &self,
        rel_path: &str,
        _stable_id: Option<&str>,
        _title: &str,
    ) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            Ok(self.index.superseded_by(&self.substrate, rel_path)?)
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            let mut candidates = vec![rel_path.to_string()];
            if let Some(sid) = _stable_id {
                candidates.push(sid.to_string());
            }
            let norm_title = normalize_node_key(_title);
            if !norm_title.is_empty() {
                candidates.push(norm_title);
            }
            let mut out = Vec::new();
            for file in self.substrate.list_files(None)? {
                let r = self.substrate.read(&ReadRequest::file(&file))?;
                let fm = parse_yaml_frontmatter(&r.body);
                if let Some((_, val)) = fm
                    .entries
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("supersedes"))
                {
                    for (s, _) in val.scalar_strings() {
                        let clean = unwrap_node_target(&s);
                        if candidates
                            .iter()
                            .any(|c| c == s.trim() || normalize_node_key(c) == normalize_node_key(clean))
                        {
                            out.push(r.rel_path.clone());
                            break;
                        }
                    }
                }
            }
            Ok(out)
        }
    }

    pub fn query_docs(
        &self,
        query: Option<&str>,
        filters: &[(String, String)],
        prefix: Option<&str>,
        limit: u32,
    ) -> Result<Vec<DocSummary>, Box<dyn std::error::Error>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        #[cfg(feature = "sqlite-index")]
        {
            let hits = self
                .index
                .query_files(&self.substrate, query, filters, prefix, limit)?;
            Ok(hits
                .into_iter()
                .map(|h| DocSummary {
                    path: h.path,
                    rel_path: h.rel_path,
                    stable_id: h.stable_id,
                    rev: h.rev,
                    title: h.title,
                    frontmatter: serde_json::from_str(&h.fm_json)
                        .unwrap_or_else(|_| serde_json::json!({})),
                    score: h.score,
                })
                .collect())
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            if limit == 0 {
                return Ok(Vec::new());
            }
            let clean_prefix = prefix
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(|p| p.replace('\\', "/"));
            let clean_query = query.map(str::trim).filter(|q| !q.is_empty());
            let mut matched: Vec<(f64, std::time::SystemTime, DocSummary)> = Vec::new();
            for file in self.substrate.list_files(None)? {
                let res = self.substrate.read(&ReadRequest::file(&file))?;
                if let Some(ref raw_pfx) = clean_prefix {
                    let had_trailing = raw_pfx.ends_with('/');
                    let pfx = raw_pfx.trim_matches('/');
                    if !pfx.is_empty() {
                        let ok = if had_trailing {
                            res.rel_path.starts_with(&format!("{pfx}/"))
                        } else {
                            res.rel_path == pfx || res.rel_path.starts_with(&format!("{pfx}/"))
                        };
                        if !ok {
                            continue;
                        }
                    }
                }
                let fm = parse_yaml_frontmatter(&res.body);
                let matched_filters = filters.iter().all(|(k, v)| {
                    fm.entries.iter().any(|(ek, ev)| {
                        ek.eq_ignore_ascii_case(k.trim())
                            && ev.scalar_strings().iter().any(|(sv, vt)| {
                                sv == v.trim()
                                    || ((*vt == "text" || *vt == "bool")
                                        && sv.eq_ignore_ascii_case(v.trim()))
                            })
                    })
                });
                if !matched_filters {
                    continue;
                }
                let title = fm.title().unwrap_or_else(|| note_stem_title(&res.path));
                let score = if let Some(q) = clean_query {
                    let fm_text = fm.to_fts_text();
                    let Some(s) = score_fts_parity(&title, &res.body, &fm_text, q) else {
                        continue;
                    };
                    s
                } else {
                    0.0
                };
                let mtime = fs::metadata(&res.path)
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                matched.push((
                    score,
                    mtime,
                    DocSummary {
                        path: res.path,
                        rel_path: res.rel_path,
                        stable_id: res.stable_id,
                        rev: res.rev,
                        title,
                        frontmatter: serde_json::from_str(&fm.to_json_string())
                            .unwrap_or_else(|_| serde_json::json!({})),
                        score,
                    },
                ));
            }
            matched.sort_by(|a, b| {
                b.0.partial_cmp(&a.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| a.2.rel_path.cmp(&b.2.rel_path))
            });
            matched.truncate(limit as usize);
            Ok(matched.into_iter().map(|(_, _, d)| d).collect())
        }
    }

    pub fn doc_links(
        &self,
        target: &str,
        depth: u32,
    ) -> Result<Vec<DocEdge>, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            let edges = self.index.file_edges(&self.substrate, target, depth)?;
            Ok(edges
                .into_iter()
                .map(|e| DocEdge {
                    src_path: e.src_path,
                    src_line: e.src_line,
                    kind: e.kind,
                    dst: e.dst,
                    dst_path: e.dst_path,
                })
                .collect())
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            let trimmed = target.trim();
            if trimmed.is_empty() {
                return Ok(Vec::new());
            }
            let max_depth = depth.clamp(1, 5);
            let files = self.substrate.list_files(None)?;
            let mut docs = Vec::with_capacity(files.len());
            let mut resolver: HashMap<String, String> = HashMap::new();

            for file in files {
                let res = self.substrate.read(&ReadRequest::file(&file))?;
                let fm = parse_yaml_frontmatter(&res.body);
                let title = fm.title().unwrap_or_else(|| {
                    if let Some(d) = file_date(&res.path) {
                        d.format("%Y-%m-%d").to_string()
                    } else {
                        res.body
                            .lines()
                            .skip(fm.body_start_line)
                            .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
                            .unwrap_or_else(|| note_stem_title(&res.path))
                    }
                });
                resolver.insert(res.rel_path.clone(), res.rel_path.clone());
                if let Some(ref sid) = res.stable_id {
                    resolver.insert(sid.clone(), res.rel_path.clone());
                }
                let norm_title = normalize_node_key(&title);
                if !norm_title.is_empty() {
                    resolver
                        .entry(norm_title)
                        .or_insert_with(|| res.rel_path.clone());
                }
                if let Some(aliases_val) = fm.get("aliases") {
                    for (alias, _) in aliases_val.scalar_strings() {
                        let norm_alias = normalize_node_key(&alias);
                        if !norm_alias.is_empty() {
                            resolver
                                .entry(norm_alias)
                                .or_insert_with(|| res.rel_path.clone());
                        }
                    }
                }
                docs.push((res, fm));
            }

            let resolve_dst_path = |dst: &str| -> Option<String> {
                if let Some(rel) = resolver.get(dst) {
                    return Some(rel.clone());
                }
                let norm = normalize_node_key(unwrap_node_target(dst));
                if !norm.is_empty() {
                    if let Some(rel) = resolver.get(&norm) {
                        return Some(rel.clone());
                    }
                }
                None
            };

            let mut all_edges: Vec<DocEdge> = Vec::new();
            let mut seen_all: HashSet<(String, u32, String, String)> = HashSet::new();
            for (res, fm) in &docs {
                for (k, v) in &fm.entries {
                    for (scalar_val, _) in v.scalar_strings() {
                        let trimmed_val = scalar_val.trim();
                        let mut emitted_wikilink = false;
                        for link in extract_links(trimmed_val) {
                            let target_norm = normalize_node_key(&link.target);
                            if target_norm.is_empty() {
                                continue;
                            }
                            emitted_wikilink = true;
                            let kind = format!("fm:{k}");
                            let key = (res.rel_path.clone(), 0, kind.clone(), target_norm.clone());
                            if seen_all.insert(key) {
                                let dst_path = resolve_dst_path(&target_norm);
                                all_edges.push(DocEdge {
                                    src_path: res.rel_path.clone(),
                                    src_line: 0,
                                    kind,
                                    dst: target_norm,
                                    dst_path,
                                });
                            }
                        }
                        if k.eq_ignore_ascii_case("tags") {
                            let tag_norm = normalize_node_key(trimmed_val.trim_start_matches('#'));
                            if !tag_norm.is_empty() {
                                let key = (
                                    res.rel_path.clone(),
                                    0,
                                    "tag".to_string(),
                                    tag_norm.clone(),
                                );
                                if seen_all.insert(key) {
                                    let dst_path = resolve_dst_path(&tag_norm);
                                    all_edges.push(DocEdge {
                                        src_path: res.rel_path.clone(),
                                        src_line: 0,
                                        kind: "tag".to_string(),
                                        dst: tag_norm,
                                        dst_path,
                                    });
                                }
                            }
                        } else if !emitted_wikilink
                            && !trimmed_val.is_empty()
                            && ((trimmed_val.ends_with(".md")
                                && !trimmed_val.contains(char::is_whitespace))
                                || matches!(
                                    k.to_ascii_lowercase().as_str(),
                                    "supersedes" | "superseded_by" | "parent" | "related"
                                ))
                        {
                            let kind = format!("fm:{k}");
                            let dst = trimmed_val.to_string();
                            let key = (res.rel_path.clone(), 0, kind.clone(), dst.clone());
                            if seen_all.insert(key) {
                                let dst_path = resolve_dst_path(&dst);
                                all_edges.push(DocEdge {
                                    src_path: res.rel_path.clone(),
                                    src_line: 0,
                                    kind,
                                    dst,
                                    dst_path,
                                });
                            }
                        }
                    }
                }

                for block in parse_blocks(&res.body, &res.path) {
                    for link in extract_links(&block.text) {
                        let dst = normalize_node_key(&link.target);
                        if dst.is_empty() {
                            continue;
                        }
                        let kind = match link.kind {
                            LinkKind::Wikilink => "wikilink",
                            LinkKind::Tag => "tag",
                            LinkKind::Mention => "mention",
                        }
                        .to_string();
                        let key = (res.rel_path.clone(), block.line, kind.clone(), dst.clone());
                        if seen_all.insert(key) {
                            let dst_path = resolve_dst_path(&dst);
                            all_edges.push(DocEdge {
                                src_path: res.rel_path.clone(),
                                src_line: block.line,
                                kind,
                                dst,
                                dst_path,
                            });
                        }
                    }
                }
            }

            let mut frontier: Vec<String> = Vec::new();
            let mut seen_nodes: HashSet<String> = HashSet::new();
            if let Ok(doc) = self.read_doc_result(trimmed) {
                if seen_nodes.insert(doc.rel_path.clone()) {
                    frontier.push(doc.rel_path.clone());
                }
                if let Some(ref sid) = doc.stable_id {
                    if seen_nodes.insert(sid.clone()) {
                        frontier.push(sid.clone());
                    }
                }
                let fm = parse_yaml_frontmatter(&doc.body);
                if let Some(t) = fm.title() {
                    let norm_t = normalize_node_key(&t);
                    if !norm_t.is_empty() && seen_nodes.insert(norm_t.clone()) {
                        frontier.push(norm_t);
                    }
                }
            }
            if seen_nodes.insert(trimmed.to_string()) {
                frontier.push(trimmed.to_string());
            }
            let norm = normalize_node_key(unwrap_node_target(trimmed));
            if !norm.is_empty() && seen_nodes.insert(norm.clone()) {
                frontier.push(norm);
            }

            let mut seen_edges: HashSet<(String, u32, String, String)> = HashSet::new();
            let mut out = Vec::new();

            for _ in 0..max_depth {
                if frontier.is_empty() {
                    break;
                }
                let mut next_frontier = Vec::new();
                for node in &frontier {
                    for edge in &all_edges {
                        let matches_node = edge.src_path == *node
                            || edge.dst == *node
                            || edge.dst_path.as_deref() == Some(node.as_str());
                        if !matches_node {
                            continue;
                        }
                        let key = (
                            edge.src_path.clone(),
                            edge.src_line,
                            edge.kind.clone(),
                            edge.dst.clone(),
                        );
                        if seen_edges.insert(key) {
                            if seen_nodes.insert(edge.src_path.clone()) {
                                next_frontier.push(edge.src_path.clone());
                            }
                            if let Some(ref dp) = edge.dst_path {
                                if seen_nodes.insert(dp.clone()) {
                                    next_frontier.push(dp.clone());
                                }
                            } else if seen_nodes.insert(edge.dst.clone()) {
                                next_frontier.push(edge.dst.clone());
                            }
                            out.push(edge.clone());
                        }
                    }
                }
                frontier = next_frontier;
            }

            out.sort_by(|a, b| {
                a.src_path
                    .cmp(&b.src_path)
                    .then_with(|| a.src_line.cmp(&b.src_line))
                    .then_with(|| a.kind.cmp(&b.kind))
                    .then_with(|| a.dst.cmp(&b.dst))
            });
            Ok(out)
        }
    }

    pub fn list_notebooks(&self) -> io::Result<Vec<NotebookEntry>> {
        let mut by_name: std::collections::BTreeMap<String, NotebookEntry> =
            std::collections::BTreeMap::new();

        let nb_root = self.paths.notebooks_root();
        if nb_root.exists() {
            collect_notebooks_under(&nb_root, &nb_root, &self.paths.notebook_name, &mut by_name)?;
        }

        let registry = crate::adapters::config::load_registry(&self.paths.registry_path())?;
        for (name, raw_path) in registry {
            let path = crate::adapters::paths::resolve_registry_target(&self.paths.root, &raw_path)?;
            by_name.insert(
                name.clone(),
                NotebookEntry {
                    active: name == self.paths.notebook_name,
                    name,
                    path,
                    registered: true,
                },
            );
        }

        by_name
            .entry(self.paths.notebook_name.clone())
            .or_insert_with(|| NotebookEntry {
                name: self.paths.notebook_name.clone(),
                path: self.paths.active_notebook.clone(),
                active: true,
                registered: false,
            });

        Ok(by_name.into_values().collect())
    }

    pub fn append_trail(&self, mut input: TrailEventInput) -> Result<TrailEvent, CoreError> {
        let trimmed = input.target.trim().to_string();
        if let Ok(doc) = self.read_doc_result(&trimmed) {
            input.target = doc.stable_id.unwrap_or(doc.rel_path);
        } else {
            input.target = trimmed;
        }
        trail::append_event(self.substrate.paths(), input)
    }

    pub fn show_trail(&self, target: Option<&str>) -> Result<Vec<TrailEvent>, CoreError> {
        let Some(t) = target.map(str::trim).filter(|s| !s.is_empty()) else {
            return trail::list_events_for_targets(self.substrate.paths(), &[]);
        };
        let mut keys = Vec::new();
        if let Ok(doc) = self.read_doc_result(t) {
            if let Some(sid) = doc.stable_id {
                if !keys.contains(&sid) {
                    keys.push(sid);
                }
            }
            if !keys.contains(&doc.rel_path) {
                keys.push(doc.rel_path);
            }
        }
        let raw = t.to_string();
        if !keys.contains(&raw) {
            keys.push(raw);
        }
        trail::list_events_for_targets(self.substrate.paths(), &keys)
    }

    pub fn retire_doc(
        &self,
        target: &str,
        expect_rev: &str,
        reason: Option<&str>,
        actor: Option<&str>,
    ) -> Result<LifecycleReceipt, CoreError> {
        let lock = FileLock::acquire(&self.substrate.paths().lock_file())?;
        let doc = self.read_doc_result(target)?;
        reject_trail_mutation_path(&doc.rel_path)?;
        if doc.rev != expect_rev {
            return Err(CoreError::Conflict(format!(
                "rev mismatch on {}: expected {expect_rev}, actual {}",
                doc.rel_path, doc.rev
            )));
        }
        let fm = parse_yaml_frontmatter(&doc.body);
        if is_sealed_frontmatter(&fm) {
            return Err(CoreError::Conflict(format!(
                "document {} is sealed and cannot be modified in place",
                doc.rel_path
            )));
        }

        let receipt = self.substrate.amend_file_with_lock(
            &lock,
            &doc.path,
            expect_rev,
            &[PropOp::Set {
                key: "status".into(),
                value: YamlValue::String("retired".into()),
            }],
            None,
        )?;
        let new_rev = receipt.new_rev.clone().unwrap_or_default();
        let trail_target = doc.stable_id.clone().unwrap_or_else(|| doc.rel_path.clone());
        let trail_ev = trail::append_event_with_lock(
            self.substrate.paths(),
            &lock,
            TrailEventInput {
                target: trail_target,
                op: "retire".into(),
                actor: actor.map(str::to_string),
                prev_rev: Some(doc.rev.clone()),
                new_rev: Some(new_rev.clone()),
                op_id: None,
                note: reason.map(str::to_string),
            },
        )?;
        drop(lock);
        self.refresh_paths(std::slice::from_ref(&receipt.path));

        Ok(LifecycleReceipt {
            path: receipt.path,
            rel_path: doc.rel_path,
            stable_id: receipt.stable_id,
            prev_rev: doc.rev,
            new_rev,
            trail_path: trail_ev.rel_path,
        })
    }

    pub fn supersede_doc(&self, req: SupersedeRequest) -> Result<SupersedeReceipt, CoreError> {
        let cache_dir = self.paths.cache_dir();
        let mut paths_to_refresh: Vec<PathBuf> = Vec::new();
        let mut early_receipt: Option<SupersedeReceipt> = None;
        let receipt = {
            let lock = FileLock::acquire(&self.substrate.paths().lock_file())?;
            let old_doc = self.read_doc_result(&req.old_target)?;
            let validated_new = self.substrate.paths().validate_notebook_path(&req.new_path)?;
            let new_rel = self.substrate.paths().rel_path(&validated_new)?;
            reject_trail_mutation_path(&new_rel)?;
            if req.update_old {
                reject_trail_mutation_path(&old_doc.rel_path)?;
            }
            let old_ref = old_doc
                .stable_id
                .clone()
                .unwrap_or_else(|| old_doc.rel_path.clone());

            let parsed_new = parse_yaml_frontmatter_strict(&req.new_content)?;
            let final_new_content = if parsed_new.get("supersedes").is_some() {
                req.new_content.clone()
            } else {
                patch_frontmatter(
                    &req.new_content,
                    &[PropOp::Set {
                        key: "supersedes".into(),
                        value: YamlValue::String(old_ref.clone()),
                    }],
                )?
            };
            let expected_new_rev = compute_rev(final_new_content.as_bytes());
            let op_id = req.op_id.clone().unwrap_or_else(|| {
                default_supersede_op_id(
                    &old_doc.rel_path,
                    &req.expect_rev,
                    &new_rel,
                    &final_new_content,
                )
            });

            let wal_entries = wal::load_wal(cache_dir).map_err(CoreError::Io)?;
            if let Some(existing) = wal::find_wal_entry(&wal_entries, &op_id) {
                if existing.old_rel != old_doc.rel_path
                    || existing.new_rel != new_rel
                    || existing.old_expect_rev != req.expect_rev
                    || existing
                        .new_content_rev
                        .as_deref()
                        .is_some_and(|r| r != expected_new_rev)
                {
                    return Err(CoreError::Conflict(format!(
                        "op_id `{op_id}` does not match original supersede parameters"
                    )));
                }
                match existing.state {
                    WalState::Committed => {
                        early_receipt = Some(SupersedeReceipt {
                            old_rel_path: existing.old_rel.clone(),
                            old_prev_rev: existing.old_expect_rev.clone(),
                            old_new_rev: existing.old_new_rev.clone(),
                            new_rel_path: existing.new_rel.clone(),
                            new_rev: existing.new_rev.clone().unwrap_or_default(),
                            new_stable_id: existing.new_stable_id.clone(),
                            trail_path: existing.trail_path.clone().unwrap_or_default(),
                        });
                    }
                    WalState::Aborted => {
                        return Err(CoreError::Conflict(format!(
                            "supersede op_id `{op_id}` previously aborted"
                        )));
                    }
                    WalState::NewWritten => {
                        early_receipt = Some(self.recover_supersede_from_wal_locked(
                            &lock,
                            existing,
                            &mut paths_to_refresh,
                        )?);
                    }
                    WalState::Prepared => {
                        if let Ok(existing_new_bytes) =
                            read_file_contained(&self.substrate.paths().notebook_dir, &validated_new)
                        {
                            let actual_new_rev = compute_rev(&existing_new_bytes);
                            if actual_new_rev == expected_new_rev {
                                let mut upgraded = existing.clone();
                                upgraded.state = WalState::NewWritten;
                                upgraded.new_rev = Some(actual_new_rev);
                                wal::upsert_wal_entry(cache_dir, upgraded.clone())
                                    .map_err(CoreError::Io)?;
                                early_receipt = Some(self.recover_supersede_from_wal_locked(
                                    &lock,
                                    &upgraded,
                                    &mut paths_to_refresh,
                                )?);
                            } else {
                                return Err(CoreError::Conflict(format!(
                                    "target {new_rel} exists with unexpected content during WAL recovery"
                                )));
                            }
                        }
                    }
                }
            }

            if let Some(rec) = early_receipt {
                rec
            } else {
                if old_doc.rev != req.expect_rev {
                    return Err(CoreError::Conflict(format!(
                        "rev mismatch on {}: expected {}, actual {}",
                        old_doc.rel_path, req.expect_rev, old_doc.rev
                    )));
                }
                let old_fm = parse_yaml_frontmatter(&old_doc.body);
                if req.update_old && is_sealed_frontmatter(&old_fm) {
                    return Err(CoreError::Conflict(format!(
                        "document {} is sealed; pass --no-update-old for unidirectional supersede",
                        old_doc.rel_path
                    )));
                }

                let mut wal_entry = WalEntry {
                    op_id: op_id.clone(),
                    state: WalState::Prepared,
                    old_rel: old_doc.rel_path.clone(),
                    new_rel: new_rel.clone(),
                    old_expect_rev: req.expect_rev.clone(),
                    new_content_rev: Some(expected_new_rev),
                    new_rev: None,
                    old_prev_rev: Some(old_doc.rev.clone()),
                    old_new_rev: None,
                    new_stable_id: parsed_new.id(),
                    trail_path: None,
                    update_old: req.update_old,
                    reason: req.reason.clone(),
                    actor: req.actor.clone(),
                };
                wal::upsert_wal_entry(cache_dir, wal_entry.clone()).map_err(CoreError::Io)?;

                let put_receipt = self.substrate.put_file_with_lock(
                    &lock,
                    &validated_new,
                    &final_new_content,
                    None,
                    true,
                )?;
                paths_to_refresh.push(put_receipt.path.clone());
                let new_rev = put_receipt.new_rev.clone().unwrap_or_default();
                wal_entry.state = WalState::NewWritten;
                wal_entry.new_rev = Some(new_rev.clone());
                wal_entry.new_stable_id = put_receipt.stable_id.clone();
                wal::upsert_wal_entry(cache_dir, wal_entry.clone()).map_err(CoreError::Io)?;

                let old_new_rev = if req.update_old {
                    let new_ref = put_receipt
                        .stable_id
                        .clone()
                        .unwrap_or_else(|| new_rel.clone());
                    let amend = self.substrate.amend_file_with_lock(
                        &lock,
                        &old_doc.path,
                        &req.expect_rev,
                        &[
                            PropOp::Set {
                                key: "status".into(),
                                value: YamlValue::String("superseded".into()),
                            },
                            PropOp::Set {
                                key: "superseded_by".into(),
                                value: YamlValue::String(new_ref),
                            },
                        ],
                        None,
                    )?;
                    paths_to_refresh.push(amend.path.clone());
                    amend.new_rev
                } else {
                    None
                };

                let trail_ev = trail::append_event_with_lock(
                    self.substrate.paths(),
                    &lock,
                    TrailEventInput {
                        target: old_ref,
                        op: "supersede".into(),
                        actor: req.actor,
                        prev_rev: Some(old_doc.rev.clone()),
                        new_rev: Some(new_rev.clone()),
                        op_id: Some(op_id),
                        note: req
                            .reason
                            .or_else(|| Some(format!("superseded by {new_rel}"))),
                    },
                )?;

                wal_entry.state = WalState::Committed;
                wal_entry.old_new_rev = old_new_rev.clone();
                wal_entry.trail_path = Some(trail_ev.rel_path.clone());
                wal::upsert_wal_entry(cache_dir, wal_entry).map_err(CoreError::Io)?;

                SupersedeReceipt {
                    old_rel_path: old_doc.rel_path,
                    old_prev_rev: old_doc.rev,
                    old_new_rev,
                    new_rel_path: new_rel,
                    new_rev,
                    new_stable_id: put_receipt.stable_id,
                    trail_path: trail_ev.rel_path,
                }
            }
        };

        self.refresh_paths(&paths_to_refresh);
        Ok(receipt)
    }

    fn recover_supersede_from_wal_locked(
        &self,
        lock: &FileLock,
        entry: &WalEntry,
        paths_to_refresh: &mut Vec<PathBuf>,
    ) -> Result<SupersedeReceipt, CoreError> {
        let mut updated = entry.clone();
        let new_path = match self
            .substrate
            .paths()
            .validate_notebook_path(Path::new(&entry.new_rel))
        {
            Ok(p) => p,
            Err(err) => {
                updated.state = WalState::Aborted;
                let _ = wal::upsert_wal_entry(self.paths.cache_dir(), updated);
                return Err(err);
            }
        };
        let new_bytes = match read_file_contained(&self.substrate.paths().notebook_dir, &new_path) {
            Ok(bytes) => bytes,
            Err(err) => {
                updated.state = WalState::Aborted;
                let _ = wal::upsert_wal_entry(self.paths.cache_dir(), updated);
                return Err(CoreError::Conflict(format!(
                    "WAL recovery aborted: superseded target {} unavailable on disk ({err})",
                    entry.new_rel
                )));
            }
        };
        let disk_new_rev = compute_rev(&new_bytes);
        let rev_matches = entry
            .new_rev
            .as_deref()
            .is_none_or(|exp| exp == disk_new_rev)
            && entry
                .new_content_rev
                .as_deref()
                .is_none_or(|exp| exp == disk_new_rev);
        if !rev_matches {
            updated.state = WalState::Aborted;
            let _ = wal::upsert_wal_entry(self.paths.cache_dir(), updated);
            return Err(CoreError::Conflict(format!(
                "WAL recovery conflict on {}: disk content digest does not match recorded new_rev",
                entry.new_rel
            )));
        }

        let old_doc = self.read_doc_result(&entry.old_rel)?;
        let old_ref = old_doc
            .stable_id
            .clone()
            .unwrap_or_else(|| old_doc.rel_path.clone());
        let new_ref = entry
            .new_stable_id
            .clone()
            .unwrap_or_else(|| entry.new_rel.clone());
        paths_to_refresh.push(new_path);

        let old_new_rev = if entry.update_old {
            let old_fm = parse_yaml_frontmatter(&old_doc.body);
            if is_sealed_frontmatter(&old_fm) {
                updated.state = WalState::Aborted;
                let _ = wal::upsert_wal_entry(self.paths.cache_dir(), updated);
                return Err(CoreError::Conflict(format!(
                    "document {} is sealed and cannot be updated during WAL recovery",
                    entry.old_rel
                )));
            }
            if old_doc.rev == entry.old_expect_rev {
                let amend = self.substrate.amend_file_with_lock(
                    lock,
                    &old_doc.path,
                    &entry.old_expect_rev,
                    &[
                        PropOp::Set {
                            key: "status".into(),
                            value: YamlValue::String("superseded".into()),
                        },
                        PropOp::Set {
                            key: "superseded_by".into(),
                            value: YamlValue::String(new_ref),
                        },
                    ],
                    None,
                )?;
                paths_to_refresh.push(amend.path.clone());
                amend.new_rev
            } else {
                let already_done = old_fm
                    .get("status")
                    .and_then(|v| v.as_scalar_string())
                    .as_deref()
                    == Some("superseded")
                    && old_fm
                        .get("superseded_by")
                        .and_then(|v| v.as_scalar_string())
                        .as_deref()
                        == Some(new_ref.as_str());
                if already_done {
                    Some(old_doc.rev.clone())
                } else {
                    updated.state = WalState::Aborted;
                    let _ = wal::upsert_wal_entry(self.paths.cache_dir(), updated);
                    return Err(CoreError::Conflict(format!(
                        "WAL recovery conflict on {}: expected {}, actual {}",
                        entry.old_rel, entry.old_expect_rev, old_doc.rev
                    )));
                }
            }
        } else {
            None
        };

        let trail_path = if let Some(ref existing_trail) = entry.trail_path {
            existing_trail.clone()
        } else {
            let ev = trail::append_event_with_lock(
                self.substrate.paths(),
                lock,
                TrailEventInput {
                    target: old_ref,
                    op: "supersede".into(),
                    actor: entry.actor.clone(),
                    prev_rev: Some(entry.old_expect_rev.clone()),
                    new_rev: entry.new_rev.clone(),
                    op_id: Some(entry.op_id.clone()),
                    note: entry
                        .reason
                        .clone()
                        .or_else(|| Some(format!("superseded by {}", entry.new_rel))),
                },
            )?;
            ev.rel_path
        };

        updated.state = WalState::Committed;
        updated.old_new_rev = old_new_rev.clone();
        updated.trail_path = Some(trail_path.clone());
        wal::upsert_wal_entry(self.paths.cache_dir(), updated).map_err(CoreError::Io)?;

        Ok(SupersedeReceipt {
            old_rel_path: entry.old_rel.clone(),
            old_prev_rev: entry.old_expect_rev.clone(),
            old_new_rev,
            new_rel_path: entry.new_rel.clone(),
            new_rev: entry.new_rev.clone().unwrap_or_default(),
            new_stable_id: entry.new_stable_id.clone(),
            trail_path,
        })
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

    pub(crate) fn list_scope_checkboxes(
        &self,
        include_done: bool,
        order: &[String],
    ) -> io::Result<Vec<CheckboxItem>> {
        #[cfg(feature = "sqlite-index")]
        if let Ok(tasks) = self.index.list_tasks(&self.substrate, include_done, None) {
            let mut items = indexed_tasks_to_checkbox_items(tasks);
            checkbox::sort_tasks(&mut items, order, |item| item);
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
        transform: impl FnOnce(&str) -> Option<String>,
    ) -> Result<CheckboxMutationReceipt, CompleteError> {
        let (item, old_line, new_line, migrated) =
            checkbox::mutate_checkbox_by_ref(&self.substrate, &self.substrate, ref_id, transform)?;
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
        let aliases = graph::add_alias_to_note_file(&note_path, clean_alias)?;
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
            if row.m.notes_count == 0 && !row.m.ended {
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

fn is_sealed_frontmatter(fm: &ParsedFrontmatter) -> bool {
    let sealed_truthy = match fm.get("sealed") {
        Some(YamlValue::Bool(b)) => *b,
        Some(YamlValue::Int(n)) => *n == 1,
        Some(YamlValue::String(s)) => {
            matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "1")
        }
        _ => false,
    };
    if sealed_truthy {
        return true;
    }
    if fm
        .get("plan_lock")
        .is_some_and(|v| !matches!(v, YamlValue::Null | YamlValue::Bool(false)))
    {
        return true;
    }
    if fm
        .get("plan_digest")
        .is_some_and(|v| !matches!(v, YamlValue::Null))
    {
        return true;
    }
    false
}

fn reject_trail_mutation_path(rel_path: &str) -> Result<(), CoreError> {
    let first = rel_path.replace('\\', "/");
    let first_seg = first.split('/').next().unwrap_or("");
    if first_seg.eq_ignore_ascii_case("trails") {
        return Err(CoreError::InvalidInput(format!(
            "trail files under trails/ are append-only and cannot be modified via doc put/amend/retire/supersede: {rel_path}"
        )));
    }
    Ok(())
}

#[cfg(not(feature = "sqlite-index"))]
fn score_fts_parity(title: &str, body: &str, fm_text: &str, raw_query: &str) -> Option<f64> {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() {
        return Some(0.0);
    }
    let title_toks = unicode61_tokens(title);
    let fm_toks = unicode61_tokens(fm_text);
    let body_toks = unicode61_tokens(body);

    let term_score = |term: &str, allow_prefix: bool| -> f64 {
        let q_toks = unicode61_tokens(term);
        if q_toks.is_empty() {
            return 0.0;
        }
        let mut s = 0.0;
        if phrase_matches_tokens(&title_toks, &q_toks, allow_prefix) {
            s += 10.0;
        }
        if phrase_matches_tokens(&fm_toks, &q_toks, allow_prefix) {
            s += 4.0;
        }
        if phrase_matches_tokens(&body_toks, &q_toks, allow_prefix) {
            s += 1.0;
        }
        s
    };

    if trimmed.to_uppercase().contains(" OR ") {
        let mut best = 0.0f64;
        for part in trimmed
            .split_whitespace()
            .filter(|p| !p.eq_ignore_ascii_case("OR"))
        {
            let allow_prefix = part.chars().last().is_some_and(|c| c.is_alphanumeric());
            best = best.max(term_score(part, allow_prefix));
        }
        return if best > 0.0 { Some(best) } else { None };
    }

    if trimmed.contains(" -") {
        let mut total = 0.0f64;
        let mut has_pos = false;
        for tok in trimmed.split_whitespace() {
            if let Some(neg) = tok.strip_prefix('-').filter(|s| !s.is_empty()) {
                if term_score(neg, false) > 0.0 {
                    return None;
                }
            } else {
                has_pos = true;
                let allow_prefix = tok.chars().last().is_some_and(|c| c.is_alphanumeric());
                let s = term_score(tok, allow_prefix);
                if s <= 0.0 {
                    return None;
                }
                total += s;
            }
        }
        return if has_pos && total > 0.0 {
            Some(total)
        } else if !has_pos {
            Some(0.0)
        } else {
            None
        };
    }

    let allow_prefix = trimmed.chars().last().is_some_and(|c| c.is_alphanumeric());
    let s = term_score(trimmed, allow_prefix);
    if s > 0.0 {
        Some(s)
    } else {
        None
    }
}

#[cfg(not(feature = "sqlite-index"))]
fn unicode61_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                cur.push(lc);
            }
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(not(feature = "sqlite-index"))]
fn phrase_matches_tokens(col: &[String], query: &[String], allow_prefix_on_last: bool) -> bool {
    let k = query.len();
    if k == 0 || col.len() < k {
        return false;
    }
    col.windows(k).any(|w| {
        if k > 1 && w[..k - 1] != query[..k - 1] {
            return false;
        }
        if allow_prefix_on_last {
            w[k - 1].starts_with(&query[k - 1])
        } else {
            w[k - 1] == query[k - 1]
        }
    })
}

fn default_supersede_op_id(
    old_rel: &str,
    expect_rev: &str,
    new_rel: &str,
    new_content: &str,
) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(old_rel.as_bytes());
    hasher.update(b"|");
    hasher.update(expect_rev.as_bytes());
    hasher.update(b"|");
    hasher.update(new_rel.as_bytes());
    hasher.update(b"|");
    hasher.update(new_content.as_bytes());
    format!("sup-{:x}", hasher.finalize())
}

fn collect_notebooks_under(
    root: &Path,
    dir: &Path,
    active_name: &str,
    out: &mut std::collections::BTreeMap<String, NotebookEntry>,
) -> io::Result<()> {
    let entries = fs::read_dir(dir)?;
    let mut has_notebook_content = false;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_s = name.to_string_lossy();
        if name_s.starts_with('.') {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_file() && path.extension().is_some_and(|e| e == "md") {
            has_notebook_content = true;
        } else if ft.is_dir() {
            if matches!(name_s.as_ref(), "notes" | "archive" | "trails") {
                has_notebook_content = true;
            } else {
                subdirs.push(path);
            }
        }
    }

    if dir != root && has_notebook_content {
        if let Ok(rel) = dir.strip_prefix(root) {
            let label = rel
                .components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(p) => Some(p.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");
            if !label.is_empty() {
                out.insert(
                    label.clone(),
                    NotebookEntry {
                        active: label == active_name,
                        name: label,
                        path: dir.to_path_buf(),
                        registered: false,
                    },
                );
            }
        }
    }

    for sub in subdirs {
        collect_notebooks_under(root, &sub, active_name, out)?;
    }
    Ok(())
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
