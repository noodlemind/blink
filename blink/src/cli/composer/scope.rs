use std::collections::HashSet;
use std::path::PathBuf;

use crate::adapters::graph::{extract_urls, SavedLink};
use crate::engine::CheckboxItem;

use super::{
    ComposerCallbacks, ComposerMode, ComposerOutcome, ComposerState, KeyEvent, SearchItemKind,
    SearchPopupItem,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeKind {
    Tasks,
    Links,
    Notes,
    Notebooks,
}

impl ScopeKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Tasks => "tasks",
            Self::Links => "links",
            Self::Notes => "notes",
            Self::Notebooks => "notebooks",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScopeTaskItem {
    pub item: CheckboxItem,
    pub date_label: String,
    pub rollover_badge: Option<String>,
    searchable: String,
}

impl ScopeTaskItem {
    pub(crate) fn new(
        item: CheckboxItem,
        date_label: String,
        rollover_badge: Option<String>,
    ) -> Self {
        let searchable = item.text.to_lowercase();
        Self {
            item,
            date_label,
            rollover_badge,
            searchable,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScopeLinkItem {
    pub link: SavedLink,
    searchable: String,
}

impl From<SavedLink> for ScopeLinkItem {
    fn from(link: SavedLink) -> Self {
        let searchable = format!(
            "{} {} {} {}",
            link.url,
            link.label.as_deref().unwrap_or(""),
            link.context,
            link.source_label
        )
        .to_lowercase();
        Self { link, searchable }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeNotebookItem {
    pub name: String,
    pub path: PathBuf,
    pub active: bool,
    pub registered: bool,
    pub md_count: usize,
    searchable: String,
}

impl ScopeNotebookItem {
    pub(crate) fn new(
        name: String,
        path: PathBuf,
        active: bool,
        registered: bool,
        md_count: usize,
    ) -> Self {
        let searchable = format!("{name} {}", path.display()).to_lowercase();
        Self {
            name,
            path,
            active,
            registered,
            md_count,
            searchable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookDashboardInfo {
    pub home_path: PathBuf,
    pub home_source: String,
    pub active_notebook: String,
    pub cache_dir: PathBuf,
    pub total_notebooks: usize,
    pub indexed_docs: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeItemId {
    Task(String),
    Link {
        path: PathBuf,
        line: u32,
        url: String,
    },
    Note {
        kind: SearchItemKind,
        key: String,
    },
    Notebook(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeEditTarget {
    Task {
        path: PathBuf,
        line: u32,
        text: String,
        done: bool,
        ref_id: String,
    },
    Block(String),
}

#[derive(Debug, Clone)]
pub(crate) enum ScopeRows {
    Tasks(Vec<ScopeTaskItem>),
    Links(Vec<ScopeLinkItem>),
    Notes(Vec<SearchPopupItem>),
    Notebooks(Vec<ScopeNotebookItem>),
}

impl ScopeRows {
    fn kind(&self) -> ScopeKind {
        match self {
            Self::Tasks(_) => ScopeKind::Tasks,
            Self::Links(_) => ScopeKind::Links,
            Self::Notes(_) => ScopeKind::Notes,
            Self::Notebooks(_) => ScopeKind::Notebooks,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Tasks(rows) => rows.len(),
            Self::Links(rows) => rows.len(),
            Self::Notes(rows) => rows.len(),
            Self::Notebooks(rows) => rows.len(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScopePanelState {
    pub(crate) rows: ScopeRows,
    pub(crate) task_order: Vec<String>,
    pub(crate) session_tasks: HashSet<String>,
    pub(crate) note_matches: Option<Vec<SearchPopupItem>>,
    pub(crate) dashboard_info: Option<NotebookDashboardInfo>,
    pub filtered_indices: Vec<usize>,
    pub selected: Option<usize>,
    pub scroll_offset: usize,
    pub show_completed: bool,
    page_size: usize,
}

impl ScopePanelState {
    pub(crate) fn new(rows: ScopeRows) -> Self {
        Self {
            rows,
            task_order: Vec::new(),
            session_tasks: HashSet::new(),
            note_matches: None,
            dashboard_info: None,
            filtered_indices: Vec::new(),
            selected: None,
            scroll_offset: 0,
            show_completed: false,
            page_size: scope_page_size(24, false),
        }
    }

    pub(crate) fn kind(&self) -> ScopeKind {
        self.rows.kind()
    }

    pub(crate) fn task_at(&self, visible_index: usize) -> Option<&ScopeTaskItem> {
        let ScopeRows::Tasks(tasks) = &self.rows else {
            return None;
        };
        tasks.get(*self.filtered_indices.get(visible_index)?)
    }

    fn note_at(&self, index: usize) -> &SearchPopupItem {
        if let Some(rows) = &self.note_matches {
            return &rows[index];
        }
        let ScopeRows::Notes(rows) = &self.rows else {
            unreachable!()
        };
        &rows[index]
    }

    pub(crate) fn selected_id(&self) -> Option<ScopeItemId> {
        self.selected
            .map(|index| self.id_at(self.filtered_indices[index]))
    }

    fn id_at(&self, index: usize) -> ScopeItemId {
        match &self.rows {
            ScopeRows::Tasks(rows) => ScopeItemId::Task(rows[index].item.ref_id.clone()),
            ScopeRows::Links(rows) => {
                let link = &rows[index].link;
                ScopeItemId::Link {
                    path: link.path.clone(),
                    line: link.line,
                    url: link.url.clone(),
                }
            }
            ScopeRows::Notes(_) => {
                let item = self.note_at(index);
                let key = match item.kind {
                    SearchItemKind::Node => item.title.clone(),
                    SearchItemKind::Block => item.docid.clone(),
                };
                ScopeItemId::Note {
                    kind: item.kind.clone(),
                    key,
                }
            }
            ScopeRows::Notebooks(rows) => ScopeItemId::Notebook(rows[index].name.clone()),
        }
    }

    pub(crate) fn select_id(&mut self, id: &ScopeItemId) -> bool {
        let index = self.filtered_indices.iter().position(|index| {
            if let (ScopeRows::Tasks(rows), ScopeItemId::Task(ref_id)) = (&self.rows, id) {
                rows[*index].item.ref_id == *ref_id
            } else {
                self.id_at(*index) == *id
            }
        });
        match index {
            Some(index) => {
                self.select(Some(index));
                true
            }
            None => false,
        }
    }

    pub(crate) fn select(&mut self, selected: Option<usize>) {
        self.selected = selected.filter(|index| *index < self.filtered_indices.len());
        self.scroll_offset = self.window_start(self.page_size);
    }

    pub(super) fn window_start(&self, size: usize) -> usize {
        let offset = self
            .scroll_offset
            .min(self.filtered_indices.len().saturating_sub(size));
        match self.selected {
            Some(index) if size > 0 => offset.clamp((index + 1).saturating_sub(size), index),
            _ => offset,
        }
    }

    fn navigate(&mut self, delta: isize, has_query: bool) {
        let len = self.filtered_indices.len();
        if len == 0 {
            return;
        }
        let next = match self.selected {
            None if delta > 0 || !has_query => Some(0),
            None => None,
            Some(0) if delta < 0 && has_query => None,
            Some(index) => Some(index.saturating_add_signed(delta).min(len - 1)),
        };
        self.select(next);
    }

    fn edit_target(&self, index: usize) -> Option<ScopeEditTarget> {
        match &self.rows {
            ScopeRows::Tasks(rows) => {
                let item = &rows[index].item;
                Some(ScopeEditTarget::Task {
                    path: item.path.clone(),
                    line: item.line,
                    text: item.text.clone(),
                    done: item.done,
                    ref_id: item.ref_id.clone(),
                })
            }
            ScopeRows::Links(rows) => Some(ScopeEditTarget::Block(rows[index].link.docid.clone())),
            ScopeRows::Notes(_) => {
                let item = self.note_at(index);
                (item.kind == SearchItemKind::Block)
                    .then(|| ScopeEditTarget::Block(item.docid.clone()))
            }
            ScopeRows::Notebooks(_) => None,
        }
    }

    pub(super) fn row(&self, index: usize) -> (String, Option<u8>, bool) {
        match &self.rows {
            ScopeRows::Tasks(rows) => {
                let task = &rows[index];
                let check = if task.item.done { "[x]" } else { "[ ]" };
                let badge = task.rollover_badge.as_deref().unwrap_or(&task.date_label);
                let text = if task.item.priority.is_some() {
                    crate::adapters::checkbox::without_checkbox_priority(&task.item.text)
                } else {
                    task.item.text.clone()
                };
                let text = if badge.is_empty() {
                    format!("{check} {text}")
                } else {
                    format!("{check} {text}  · {badge}")
                };
                (text, task.item.priority, task.item.done)
            }
            ScopeRows::Links(rows) => {
                let link = &rows[index].link;
                let label = link
                    .label
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&link.context);
                let text = if label.is_empty() {
                    format!("{}  · {}", link.url, link.source_label)
                } else {
                    format!("{label}  · {}  · {}", link.url, link.source_label)
                };
                (text, None, false)
            }
            ScopeRows::Notes(_) => {
                let item = self.note_at(index);
                let text = match item.kind {
                    SearchItemKind::Node => format!("[[{}]]  · {}", item.title, item.label),
                    SearchItemKind::Block => format!("{}  · {}", item.preview, item.label),
                };
                (text, None, false)
            }
            ScopeRows::Notebooks(rows) => {
                let nb = &rows[index];
                let marker = if nb.active { "●" } else { " " };
                let reg = if nb.registered { " [reg]" } else { "" };
                let files = if nb.md_count == 1 {
                    "1 md".to_string()
                } else {
                    format!("{} md", nb.md_count)
                };
                let text = format!(
                    "{marker} {}{reg}  · {files}  · {}",
                    nb.name,
                    nb.path.display()
                );
                (text, None, false)
            }
        }
    }

    pub(super) fn submit_hint(&self, buffer: &str) -> &'static str {
        match self.kind() {
            ScopeKind::Tasks => "↵ add task",
            ScopeKind::Links if has_url(buffer) => "↵ save link",
            ScopeKind::Links => "↵ open link",
            ScopeKind::Notes => "↵ capture",
            ScopeKind::Notebooks if blink_core::NotebookName::parse(buffer.trim()).is_ok() => {
                "↵ create & switch"
            }
            ScopeKind::Notebooks => "type to filter or create",
        }
    }

    pub(super) fn status(&self, buffer: &str) -> (String, String) {
        let len = self.filtered_indices.len();
        let hint = if self.selected.is_some() {
            match self.kind() {
                ScopeKind::Tasks => "space/↵ done · tab prio · ^r defer · shift+↑↓ move · ^e edit",
                ScopeKind::Links | ScopeKind::Notes => "↵ open · ↑↓ select · ^e edit",
                ScopeKind::Notebooks => "↵ switch notebook · ↑↓ select · type to filter/create",
            }
            .to_string()
        } else if len > 0 {
            format!("{} · ↓ pick match ({len})", self.submit_hint(buffer))
        } else if self.kind() == ScopeKind::Links && !has_url(buffer) {
            "paste a URL to save it".to_string()
        } else {
            self.submit_hint(buffer).to_string()
        };
        (
            hint,
            if buffer.is_empty() {
                "esc exit"
            } else {
                "esc clear"
            }
            .into(),
        )
    }
}

/// Inline panels stay short; full screen, the list has the whole window.
pub(super) fn scope_page_size(rows: usize, full_screen: bool) -> usize {
    let available = rows.saturating_sub(6);
    if full_screen {
        available
    } else {
        available.min(12)
    }
}

fn has_url(text: &str) -> bool {
    (text.contains("https://") || text.contains("http://")) && !extract_urls(text).is_empty()
}

impl ComposerState {
    pub(crate) fn enter_scope<C: ComposerCallbacks>(
        &mut self,
        scope: ScopePanelState,
        query: String,
        cb: &mut C,
    ) {
        self.clear_buffer();
        self.scope = Some(scope);
        self.set_draft(query);
        self.refresh_scope_filter(cb, self.buffer.is_empty());
        self.refresh_popups(cb);
    }

    pub fn set_terminal_height(&mut self, rows: usize) {
        if let Some(scope) = self.scope.as_mut() {
            let extra =
                usize::from(scope.kind() == ScopeKind::Notebooks && scope.dashboard_info.is_some())
                    * 2;
            let frame_rows = 3 + extra + self.buffer.split('\n').count().max(1);
            scope.page_size = scope_page_size(rows, self.full_screen)
                .min(rows.saturating_sub(frame_rows))
                .max(1);
            scope.scroll_offset = scope.window_start(scope.page_size);
        }
    }

    pub(crate) fn clear_scope_query<C: ComposerCallbacks>(&mut self, cb: &mut C) {
        self.clear_buffer();
        self.refresh_scope_filter(cb, true);
    }

    pub(super) fn clear_scope_query_keep_undo<C: ComposerCallbacks>(&mut self, cb: &mut C) {
        self.clear_buffer_keep_undo();
        self.refresh_scope_filter(cb, true);
    }

    pub(crate) fn refresh_scope_filter<C: ComposerCallbacks>(
        &mut self,
        cb: &mut C,
        select_first: bool,
    ) {
        if self.is_inline_editing() || self.is_deferring() {
            return;
        }
        let Some(scope) = self.scope.as_mut() else {
            return;
        };
        let query = self.buffer.trim();
        let command = query.starts_with('/') && !query.starts_with("//") && !self.pasted_literal;
        let lower = query.to_lowercase();
        let words: Vec<_> = lower.split_whitespace().collect();
        let matches = |text: &str| command || words.iter().all(|word| text.contains(word));
        scope.filtered_indices.clear();
        match &scope.rows {
            ScopeRows::Tasks(rows) => scope.filtered_indices.extend(
                rows.iter()
                    .enumerate()
                    .filter(|(_, row)| matches(&row.searchable))
                    .map(|(index, _)| index),
            ),
            ScopeRows::Links(rows) => scope.filtered_indices.extend(
                rows.iter()
                    .enumerate()
                    .filter(|(_, row)| matches(&row.searchable))
                    .map(|(index, _)| index),
            ),
            ScopeRows::Notes(recent) => {
                scope.note_matches =
                    (!query.is_empty() && !command).then(|| cb.scope_note_search(query));
                let len = scope.note_matches.as_ref().unwrap_or(recent).len();
                scope.filtered_indices.extend(0..len);
            }
            ScopeRows::Notebooks(rows) => scope.filtered_indices.extend(
                rows.iter()
                    .enumerate()
                    .filter(|(_, row)| matches(&row.searchable))
                    .map(|(index, _)| index),
            ),
        }
        scope.scroll_offset = 0;
        scope.select(select_first.then_some(0));
        self.mode = ComposerMode::Scope {
            kind: scope.kind(),
            total_count: scope.rows.len(),
            visible_count: scope.filtered_indices.len(),
        };
    }

    pub(super) fn apply_scope_key(
        &mut self,
        key: &KeyEvent,
        popup_open: bool,
    ) -> Option<ComposerOutcome> {
        if self.is_inline_editing() || self.is_deferring() || popup_open {
            return None;
        }
        let defer_info = self.scope.as_ref().and_then(|scope| {
            let index = scope.selected?;
            let row_idx = *scope.filtered_indices.get(index)?;
            match &scope.rows {
                ScopeRows::Tasks(rows) => {
                    let item = &rows[row_idx].item;
                    let short: String =
                        crate::adapters::checkbox::without_checkbox_priority(&item.text)
                            .chars()
                            .take(24)
                            .collect();
                    Some((item.ref_id.clone(), short))
                }
                _ => None,
            }
        });
        if matches!(key, KeyEvent::CtrlR) {
            if let Some((ref_id, label)) = defer_info {
                self.enter_scope_defer(ref_id, label);
                return Some(ComposerOutcome::Continue);
            }
        }
        let at_eol = self.buffer.is_empty() || self.cursor >= self.current_line_end();
        let scope = self.scope.as_mut()?;
        let has_query = !self.buffer.is_empty();
        let selected = scope
            .selected
            .and_then(|index| scope.filtered_indices.get(index).copied());
        let task = selected.and_then(|index| match &scope.rows {
            ScopeRows::Tasks(rows) => Some(&rows[index].item),
            _ => None,
        });
        let ignored = ComposerOutcome::Continue;
        match key {
            KeyEvent::CtrlS
                if !self.buffer.trim().is_empty() && scope.kind() != ScopeKind::Notebooks =>
            {
                return Some(self.submit_scope_capture())
            }
            KeyEvent::CtrlT if scope.kind() == ScopeKind::Tasks => {
                return Some(ComposerOutcome::ScopeToggleShowCompleted)
            }
            KeyEvent::CtrlX if task.is_some() => return task.map(toggle),
            KeyEvent::Esc if !has_query => return Some(ComposerOutcome::ExitScope),
            KeyEvent::Up | KeyEvent::CtrlP => scope.navigate(-1, has_query),
            KeyEvent::Down | KeyEvent::CtrlN => scope.navigate(1, has_query),
            KeyEvent::PageUp => scope.navigate(-(scope.page_size as isize), has_query),
            KeyEvent::PageDown => scope.navigate(scope.page_size as isize, has_query),
            KeyEvent::Char(' ') if !has_query && task.is_some() => return task.map(toggle),
            KeyEvent::Delete | KeyEvent::CtrlD
                if scope.kind() == ScopeKind::Tasks && !has_query && task.is_some() =>
            {
                return task.map(|t| ComposerOutcome::ScopeDeleteTask {
                    ref_id: t.ref_id.clone(),
                });
            }
            KeyEvent::Tab | KeyEvent::BackTab => {
                return Some(task.map_or(ComposerOutcome::Continue, |task| {
                    let rank = task.priority.unwrap_or(4);
                    let rank = if *key == KeyEvent::Tab {
                        rank.saturating_sub(1).max(1)
                    } else {
                        rank + 1
                    };
                    let priority = (rank <= 3).then_some(rank);
                    if priority == task.priority {
                        ignored
                    } else {
                        ComposerOutcome::ScopeSetTaskPriority {
                            ref_id: task.ref_id.clone(),
                            priority,
                        }
                    }
                }));
            }
            KeyEvent::ShiftUp | KeyEvent::ShiftDown | KeyEvent::AltUp | KeyEvent::AltDown => {
                return Some(task.map_or(ignored, |task| ComposerOutcome::ScopeMoveTask {
                    ref_id: task.ref_id.clone(),
                    delta: if matches!(key, KeyEvent::ShiftUp | KeyEvent::AltUp) {
                        -1
                    } else {
                        1
                    },
                }));
            }
            KeyEvent::CtrlE if selected.is_some() && at_eol => {
                return Some(
                    selected
                        .and_then(|index| scope.edit_target(index))
                        .map_or(ignored, ComposerOutcome::ScopeEditItem),
                );
            }
            KeyEvent::Enter => {
                let query = self.buffer.trim();
                if (query.starts_with('/') && !query.starts_with("//") && !self.pasted_literal)
                    || (self.cursor == self.buffer.len() && self.buffer.ends_with('\\'))
                {
                    return None;
                }
                match &scope.rows {
                    ScopeRows::Tasks(_) => {
                        if let Some(task) = task {
                            return Some(toggle(task));
                        }
                    }
                    ScopeRows::Links(rows) => {
                        if let Some(index) = selected {
                            return Some(ComposerOutcome::ScopeOpenLink(
                                rows[index].link.url.clone(),
                            ));
                        }
                        if !has_url(query) {
                            return Some(scope.filtered_indices.first().map_or(ignored, |index| {
                                ComposerOutcome::ScopeOpenLink(rows[*index].link.url.clone())
                            }));
                        }
                    }
                    ScopeRows::Notes(_) => {
                        if let Some(index) = selected {
                            return Some(ComposerOutcome::OpenSearchHit(
                                scope.note_at(index).clone(),
                            ));
                        }
                    }
                    ScopeRows::Notebooks(rows) => {
                        if let Some(index) = selected {
                            let name = rows[index].name.clone();
                            self.clear_buffer();
                            return Some(ComposerOutcome::SwitchNotebook(name));
                        }
                        let owned = query.to_string();
                        if blink_core::NotebookName::parse(&owned).is_ok() {
                            self.clear_buffer();
                            return Some(ComposerOutcome::SwitchNotebook(owned));
                        }
                        self.notice =
                            Some("invalid notebook name (use letters/digits/slashes)".into());
                        return Some(ignored);
                    }
                }
                if !query.is_empty() {
                    return Some(self.submit_scope_capture());
                }
            }
            _ => return None,
        }
        Some(ignored)
    }

    fn submit_scope_capture(&mut self) -> ComposerOutcome {
        let Some(kind) = self.scope.as_ref().map(ScopePanelState::kind) else {
            return ComposerOutcome::Continue;
        };
        if kind == ScopeKind::Links && !has_url(&self.buffer) {
            self.notice = Some("paste a URL to save it".into());
            return ComposerOutcome::Continue;
        }
        if kind == ScopeKind::Tasks && matches!(self.buffer.trim(), "[ ]" | "[]" | "- [ ]" | "- []")
        {
            self.notice = Some("type task text \u{00b7} esc to cancel".into());
            return ComposerOutcome::Continue;
        }
        self.apply_detected_task_date_to_buffer();
        let text = self.buffer.trim();
        let text = text.strip_prefix("++").map(str::trim).unwrap_or(text);
        let text = if let Some(literal) = text.strip_prefix("//") {
            format!("/{literal}")
        } else {
            text.to_string()
        };
        self.draft_undo.clear();
        ComposerOutcome::ScopeCapture { kind, text }
    }
}

fn toggle(task: &CheckboxItem) -> ComposerOutcome {
    ComposerOutcome::ScopeToggleTask {
        ref_id: task.ref_id.clone(),
    }
}
