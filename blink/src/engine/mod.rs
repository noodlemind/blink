//! Core Blink facade — delegates kernel operations to `blink-core` and composes adapters.

pub mod types;

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use blink_core::markdown::{
    file_date, normalize_node_key, parse_entries, parse_frontmatter, strip_bullet_prefix,
    unwrap_node_target,
};
use blink_core::{
    CapturePort, CaptureRecord, CaptureRequest, CaptureTarget, CoreError, FindHit, FindPort,
    FindQuery, MarkdownSubstrate, MutatePort, Mutation, MutationReceipt, ReadPort, ReadRequest,
};

use crate::adapters::checkbox::{self, create_checkbox_ref, hide_checkbox_ref};
use crate::adapters::dates;
use crate::adapters::fallback::{enqueue_fallback, enqueue_fallback_raw, flush_fallback};
use crate::adapters::graph::{
    self, BacklinkHit, DayView, NodeKind, NodeSummary, NodeView, PromoteReceipt, SavedLink,
    UnlinkedHit,
};
use crate::adapters::maintenance;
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
        let expanded = dates::expand_natural_date_links(text, chrono::Local::now().date_naive());
        let rec = self
            .substrate
            .capture(&CaptureRequest::timestamped(expanded))
            .map_err(core_to_io_error)?;
        Ok(map_capture_record(rec))
    }

    pub fn capture_raw(&self, text: &str) -> io::Result<NoteRef> {
        let expanded = dates::expand_natural_date_links(text, chrono::Local::now().date_naive());
        let rec = self
            .substrate
            .capture(&CaptureRequest::raw(expanded))
            .map_err(core_to_io_error)?;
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

    pub fn capture_raw_for_date(
        &self,
        date: chrono::NaiveDate,
        text: &str,
    ) -> io::Result<NoteRef> {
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
            return ripgrep::search(&self.paths.active_notebook, &self.substrate, query, opts.limit);
        }

        if let Some(node_key) = is_single_tag_query(query).or_else(|| is_single_mention_query(query))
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
            docid: res
                .docid
                .unwrap_or_else(|| docid.trim_start_matches('#').to_string()),
            body: res.body,
        })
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
            Ok(self.index.resolve_node(&self.substrate, clean)?.map(Into::into))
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

        let linked = self.linked_references_for(&node.title, &node.aliases)?;

        #[cfg(feature = "sqlite-index")]
        let unlinked: Vec<UnlinkedHit> = self
            .index
            .unlinked_references(
                &self.substrate,
                &node.title,
                &node.aliases,
                node.path.as_deref(),
                5,
            )?
            .into_iter()
            .map(Into::into)
            .collect();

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
        Ok(graph::list_saved_links(&self.substrate, query, limit)?)
    }

    pub fn link_unlinked(
        &self,
        hit: &UnlinkedHit,
        canonical_title: &str,
    ) -> Result<PathBuf, CoreError> {
        let path = graph::link_unlinked_reference(&self.substrate, &self.substrate, hit, canonical_title)?;
        self.refresh_paths(std::slice::from_ref(&path));
        Ok(path)
    }

    pub fn promote_block(
        &self,
        docid: &str,
        title_override: Option<&str>,
    ) -> Result<PromoteReceipt, CoreError> {
        let receipt = graph::promote_block(&self.substrate, &self.substrate, docid, title_override)?;
        self.refresh_paths(&[receipt.note_path.clone(), receipt.source_path.clone()]);
        Ok(receipt)
    }

    pub fn mutate(&self, mutation: &Mutation) -> Result<MutationReceipt, CoreError> {
        let receipt = self.substrate.mutate(mutation)?;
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

    pub fn complete_checkbox_receipt(
        &self,
        ref_or_text: &str,
    ) -> Result<CheckboxMutationReceipt, CompleteError> {
        let (item, old_line, new_line, migrated) =
            checkbox::complete(&self.substrate, &self.substrate, ref_or_text)?;
        self.refresh_paths(&migrated);
        self.refresh_paths(std::slice::from_ref(&item.path));

        let today = chrono::Local::now().date_naive();
        let spawned_next = if let Some(rec) = dates::detect_recurrence(&item.text, today) {
            let base = dates::extract_first_iso_date(&item.text)
                .or_else(|| file_date(&item.path))
                .unwrap_or(today);
            let next_date = dates::next_recurrence_date(&rec.rule, base, today);
            let next_text = dates::replace_or_append_iso_date(&item.text, next_date);
            let next_cb = create_checkbox_ref(&format!("- [ ] {next_text}"));
            match self.capture_raw_for_date(next_date, &next_cb) {
                Ok(note) => Some((note, next_date)),
                Err(_) => None,
            }
        } else {
            None
        };

        Ok(CheckboxMutationReceipt {
            item,
            old_line,
            new_line,
            spawned_next,
        })
    }

    pub fn complete_checkbox_item(&self, ref_or_text: &str) -> Result<CheckboxItem, CompleteError> {
        self.complete_checkbox_receipt(ref_or_text)
            .map(|r| r.item)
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
        })
    }

    pub fn list_rollover_checkboxes(&self, today: chrono::NaiveDate) -> io::Result<Vec<CheckboxItem>> {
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
            None => self.create_note(&view.node.title, "", Vec::new(), Vec::new())?.filepath,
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
        if clean.is_empty()
            || clean.contains('[')
            || clean.contains(']')
            || clean.contains('\n')
        {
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
        let hits = engine
            .recall("facade", RecallOptions::default())
            .unwrap();
        assert!(!hits.is_empty());
    }
}
