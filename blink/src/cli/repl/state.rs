use std::fs;
#[cfg(any(unix, windows))]
use std::fs::OpenOptions;
use std::io;
#[cfg(any(unix, windows))]
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{Local, NaiveDate};

#[cfg(any(unix, windows))]
use super::super::composer::TodoSuggestion;
use super::super::composer::{ComposerMode, ScopeKind};
use super::MAX_HISTORY_LINES;
use crate::adapters::graph::UnlinkedHit;
use crate::adapters::meeting::{MeetingSection, MeetingSuggestion};

#[derive(Debug, Clone)]
pub(super) struct MeetingZoomContext {
    pub(super) title: String,
    pub(super) path: PathBuf,
    pub(super) date: NaiveDate,
    pub(super) meeting_line: u32,
    pub(super) section: MeetingSection,
    pub(super) date_label: String,
    pub(super) time_label: Option<String>,
    pub(super) nested_depth: usize,
    pub(super) created_in_session: bool,
}

#[derive(Debug, Clone)]
pub(super) enum ReplFocus {
    Today,
    Scope(ScopeKind),
    Day {
        date: NaiveDate,
        label: String,
    },
    Zoom {
        date_label: String,
        path: PathBuf,
        parent_line: u32,
        parent_preview: String,
        meeting: Option<MeetingZoomContext>,
    },
    Node {
        title: String,
        path: Option<PathBuf>,
        backlinks: usize,
        unlinked: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NavLocation {
    Today,
    Scope(ScopeKind),
    Day(NaiveDate),
    Zoom { path: PathBuf, parent_line: u32 },
    Node(String),
}

#[derive(Debug, Clone)]
pub(super) struct LastCaptureTarget {
    pub(super) docid: String,
    pub(super) path: PathBuf,
    pub(super) line_start: u32,
    pub(super) line_end: u32,
    pub(super) is_daily_entry: bool,
    pub(super) raw_text: String,
}

#[derive(Debug, Clone)]
pub(super) enum PendingInlineEdit {
    DailyEntry {
        docid: String,
        original_body: String,
        existing_ref: Option<String>,
        timestamp_prefix: Option<String>,
    },
    FileLineRange {
        path: PathBuf,
        line_start: u32,
        line_end: u32,
        original_raw: String,
        base_indent: String,
        had_bullet: bool,
        existing_ref: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub(super) enum UndoEntry {
    Capture {
        docid: String,
        body: String,
        target_date: Option<NaiveDate>,
    },
    ReplaceLine {
        label: String,
        path: PathBuf,
        line: u32,
        before_line: String,
        after_line: String,
        spawned_docid: Option<String>,
        spawned_body: Option<String>,
    },
    ReplaceLineRange {
        label: String,
        path: PathBuf,
        line_start: u32,
        before_line_end: u32,
        after_line_end: u32,
        before_text: String,
        after_text: String,
    },
    ReplaceBlock {
        new_docid: String,
        before_body: String,
    },
    DeleteBlock {
        docid: String,
        body: String,
        target_date: Option<NaiveDate>,
    },
}

pub(super) struct ReplState {
    pub(super) today_date: String,
    pub(super) focus: ReplFocus,
    pub(super) home_override: Option<PathBuf>,
    pub(super) notebook_override: Option<String>,
    pub(super) last_docids: Vec<String>,
    pub(super) last_todos: Vec<String>,
    pub(super) last_unlinked: Vec<UnlinkedHit>,
    pub(super) last_urls: Vec<String>,
    pub(super) current_node_title: Option<String>,
    pub(super) last_captured: Option<(String, String)>,
    pub(super) last_capture: Option<LastCaptureTarget>,
    pub(super) recent_captures: Vec<LastCaptureTarget>,
    pub(super) edit_cursor: Option<usize>,
    pub(super) pending_edit: Option<PendingInlineEdit>,
    pub(super) zoom_stack: Vec<ReplFocus>,
    pub(super) undo_stack: Vec<UndoEntry>,
    pub(super) redo_stack: Vec<UndoEntry>,
    pub(super) nav_back: Vec<NavLocation>,
    pub(super) nav_forward: Vec<NavLocation>,
    /// Counts recorded changes, so callers can tell whether a command made one.
    pub(super) mutations: u64,
}

impl ReplState {
    pub(super) fn new(today_date: String) -> Self {
        ReplState {
            today_date,
            focus: ReplFocus::Today,
            home_override: None,
            notebook_override: None,
            last_docids: Vec::new(),
            last_todos: Vec::new(),
            last_unlinked: Vec::new(),
            last_urls: Vec::new(),
            current_node_title: None,
            last_captured: None,
            last_capture: None,
            recent_captures: Vec::new(),
            edit_cursor: None,
            pending_edit: None,
            zoom_stack: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            nav_back: Vec::new(),
            nav_forward: Vec::new(),
            mutations: 0,
        }
    }

    pub(super) fn is_in_meeting(&self) -> bool {
        matches!(
            self.focus,
            ReplFocus::Zoom {
                meeting: Some(_),
                ..
            }
        )
    }

    pub(super) fn meeting_indent(&self) -> Option<usize> {
        match &self.focus {
            ReplFocus::Zoom {
                meeting: Some(m), ..
            } => Some(m.nested_depth),
            _ => None,
        }
    }

    pub(super) fn refresh_today_label(&mut self) {
        self.today_date = Local::now().format("%b %-d").to_string();
    }

    /// Where a new note goes, in words.
    pub(super) fn focus_label(&self) -> String {
        match &self.focus {
            ReplFocus::Today | ReplFocus::Scope(_) => "today".into(),
            ReplFocus::Day { label, .. } => label.clone(),
            ReplFocus::Zoom { .. } => "this block".into(),
            ReplFocus::Node { title, .. } => format!("[[{title}]]"),
        }
    }

    pub(super) fn current_nav(&self) -> NavLocation {
        match &self.focus {
            ReplFocus::Today => NavLocation::Today,
            ReplFocus::Scope(kind) => NavLocation::Scope(*kind),
            ReplFocus::Day { date, .. } => NavLocation::Day(*date),
            ReplFocus::Zoom {
                path, parent_line, ..
            } => NavLocation::Zoom {
                path: path.clone(),
                parent_line: *parent_line,
            },
            ReplFocus::Node { title, .. } => NavLocation::Node(title.clone()),
        }
    }

    pub(super) fn push_nav_before(&mut self, next: &NavLocation) {
        let cur = self.current_nav();
        if &cur == next {
            return;
        }
        if self.nav_back.len() >= 32 {
            self.nav_back.remove(0);
        }
        self.nav_back.push(cur);
        self.nav_forward.clear();
    }

    pub(super) fn record_undo(&mut self, entry: UndoEntry) {
        self.mutations += 1;
        if self.undo_stack.len() >= 50 {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(entry);
        self.redo_stack.clear();
    }

    pub(super) fn known_edit_ids(&self) -> Vec<String> {
        let mut ids = Vec::with_capacity(self.last_docids.len() + self.last_todos.len());
        ids.extend(self.last_docids.iter().cloned());
        ids.extend(self.last_todos.iter().cloned());
        ids
    }

    pub(super) fn resolve_target(&self, raw: &str) -> String {
        if let Some(stripped) = raw.strip_prefix('#') {
            return stripped.to_string();
        }
        if let Ok(idx) = raw.parse::<usize>() {
            if idx >= 1 {
                if let Some(docid) = self.last_docids.get(idx - 1) {
                    return docid.clone();
                }
                if let Some(target) = self
                    .recent_captures
                    .len()
                    .checked_sub(idx)
                    .and_then(|pos| self.recent_captures.get(pos))
                {
                    return target.docid.clone();
                }
            }
        }
        raw.to_string()
    }

    pub(super) fn resolve_unlinked(&self, raw: &str) -> Option<&UnlinkedHit> {
        let trimmed = raw.trim();
        let num_str = trimmed
            .strip_prefix('u')
            .or_else(|| trimmed.strip_prefix('U'))
            .unwrap_or(trimmed);
        let idx = num_str.parse::<usize>().ok()?;
        if idx == 0 {
            return None;
        }
        self.last_unlinked.get(idx - 1)
    }

    pub(super) fn to_composer_mode(&self) -> ComposerMode {
        match &self.focus {
            ReplFocus::Today => ComposerMode::Today {
                date: self.today_date.clone(),
            },
            ReplFocus::Scope(kind) => ComposerMode::Scope {
                kind: *kind,
                total_count: 0,
                visible_count: 0,
            },
            ReplFocus::Day { date, label } => ComposerMode::Day {
                iso_date: date.format("%Y-%m-%d").to_string(),
                label: label.clone(),
            },
            ReplFocus::Zoom {
                meeting: Some(m), ..
            } => ComposerMode::Meeting {
                title: m.title.clone(),
                section: m.section,
                date_label: m.date_label.clone(),
                time_label: m.time_label.clone(),
                indent_level: m.nested_depth,
            },
            ReplFocus::Zoom {
                date_label,
                path,
                parent_line,
                parent_preview,
                meeting: None,
            } => ComposerMode::Zoom {
                date_label: date_label.clone(),
                path: path.clone(),
                parent_line: *parent_line,
                parent_preview: parent_preview.clone(),
            },
            ReplFocus::Node {
                title,
                path,
                backlinks,
                unlinked,
            } => ComposerMode::Node {
                title: title.clone(),
                path: path.clone(),
                backlinks: *backlinks,
                unlinked: *unlinked,
            },
        }
    }
}

#[cfg(any(unix, windows))]
pub(super) struct SuggestionCache {
    pub(super) todo_cache: Option<Vec<TodoSuggestion>>,
    pub(super) meet_cache: Option<Vec<MeetingSuggestion>>,
    pub(super) cache_epoch: u64,
    pub(super) todo_epoch: u64,
    pub(super) meet_epoch: u64,
}

#[cfg(any(unix, windows))]
impl SuggestionCache {
    pub(super) fn new() -> Self {
        Self {
            todo_cache: None,
            meet_cache: None,
            cache_epoch: 0,
            todo_epoch: 0,
            meet_epoch: 0,
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.cache_epoch = self.cache_epoch.wrapping_add(1);
        self.todo_cache = None;
        self.meet_cache = None;
    }
}

#[cfg(any(unix, windows))]
pub(super) struct HistoryLog {
    last_encoded: Option<String>,
    primed: bool,
}

#[cfg(any(unix, windows))]
impl HistoryLog {
    pub(super) fn new() -> Self {
        Self {
            last_encoded: None,
            primed: false,
        }
    }

    pub(super) fn note_loaded(&mut self, entries: &[String]) {
        self.last_encoded = entries.last().map(|entry| escape_history_line(entry));
        self.primed = true;
    }

    pub(super) fn load(&mut self, path: &Path) -> Vec<String> {
        let entries = load_history_file(path);
        self.note_loaded(&entries);
        entries
    }

    pub(super) fn append_if_new(&mut self, path: &Path, entry: &str) -> io::Result<()> {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let encoded = escape_history_line(trimmed);
        if !self.primed {
            let existing = load_history_file(path);
            self.note_loaded(&existing);
        }
        if self.last_encoded.as_deref() == Some(encoded.as_str()) {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(file, "{encoded}")?;
        self.last_encoded = Some(encoded);
        Ok(())
    }
}

#[cfg(any(unix, windows))]
pub(super) fn load_history_file(path: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut entries: Vec<String> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(unescape_history_line)
        .collect();
    if entries.len() > MAX_HISTORY_LINES {
        entries.drain(..entries.len() - MAX_HISTORY_LINES);
        let _ = rewrite_history_file(path, &entries);
    }
    entries
}

#[cfg(any(unix, windows))]
pub(super) fn rewrite_history_file(path: &Path, entries: &[String]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut body = String::new();
    for entry in entries {
        body.push_str(&escape_history_line(entry));
        body.push('\n');
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".blink-history-")
        .tempfile_in(parent)?;
    tmp.write_all(body.as_bytes())?;
    tmp.as_file_mut().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(any(unix, windows))]
fn escape_history_line(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}

#[cfg(any(unix, windows))]
fn unescape_history_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}
