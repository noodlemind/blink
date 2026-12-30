use std::path::PathBuf;

use crate::adapters::checkbox;
use crate::adapters::dates::{self, DetectedDate, DetectedRecurrence};
use crate::adapters::graph::{NodeKind, NodeSummary};
use crate::adapters::meeting::{self, MeetingSection, MeetingSuggestion, MeetingSuggestionKind};

pub(super) mod render;
mod scope;
#[path = "composer/tty.rs"]
mod tty_backend;
pub use render::{char_display_width, display_width, FrameRenderer};
pub use scope::{
    NotebookDashboardInfo, ScopeEditTarget, ScopeKind, ScopeNotebookItem, ScopePanelState,
};
pub(crate) use scope::{ScopeItemId, ScopeRows, ScopeTaskItem};
#[cfg(unix)]
pub use tty_backend::unix_tty as tty;
#[cfg(unix)]
pub use tty_backend::unix_tty;
#[cfg(windows)]
pub use tty_backend::win_tty as tty;
#[cfg(windows)]
pub use tty_backend::win_tty;

pub(super) const MAX_MENU_ITEMS: usize = 6;
pub(super) const MAX_LIVE_MATCHES: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlashSpec {
    pub name: &'static str,
    pub usage: &'static str,
    pub description: &'static str,
    pub takes_args: bool,
}

pub const SLASH_COMMANDS: &[SlashSpec] = &[
    SlashSpec {
        name: "/today",
        usage: "",
        description: "show & focus today's daily note",
        takes_args: false,
    },
    SlashSpec {
        name: "/day",
        usage: "<date>",
        description: "open or create date (tomorrow, next week)",
        takes_args: true,
    },
    SlashSpec {
        name: "/page",
        usage: "[name]",
        description: "open or browse a page (live picker)",
        takes_args: true,
    },
    SlashSpec {
        name: "/search",
        usage: "[query]",
        description: "live search or find blocks & notes",
        takes_args: false,
    },
    SlashSpec {
        name: "/tasks",
        usage: "[query]",
        description: "enter tasks mode (search, add, triage)",
        takes_args: false,
    },
    SlashSpec {
        name: "/links",
        usage: "[query]",
        description: "enter links mode (search, save, open)",
        takes_args: false,
    },
    SlashSpec {
        name: "/notes",
        usage: "[query]",
        description: "enter notes mode (search, open, capture)",
        takes_args: false,
    },
    SlashSpec {
        name: "/notebooks",
        usage: "[name]",
        description: "settings & notebooks dashboard",
        takes_args: false,
    },
    SlashSpec {
        name: "/done",
        usage: "[n|text|#ref]",
        description: "complete a task (live picker)",
        takes_args: true,
    },
    SlashSpec {
        name: "/meet",
        usage: "[title] [date] [time]",
        description: "open, prep, or start a meeting",
        takes_args: false,
    },
    SlashSpec {
        name: "/edit",
        usage: "[n|page]",
        description: "edit entry inline or open $EDITOR",
        takes_args: false,
    },
    SlashSpec {
        name: "/undo",
        usage: "",
        description: "undo last capture or edit",
        takes_args: false,
    },
    SlashSpec {
        name: "/back",
        usage: "",
        description: "return to the previous view",
        takes_args: false,
    },
    SlashSpec {
        name: "/forward",
        usage: "",
        description: "return to the next view",
        takes_args: false,
    },
    SlashSpec {
        name: "/web",
        usage: "",
        description: "open this notebook in your browser",
        takes_args: false,
    },
    SlashSpec {
        name: "/clear",
        usage: "",
        description: "clear the screen",
        takes_args: false,
    },
    SlashSpec {
        name: "/help",
        usage: "",
        description: "show gestures & all commands",
        takes_args: false,
    },
    SlashSpec {
        name: "/quit",
        usage: "",
        description: "exit blink",
        takes_args: false,
    },
];

pub const MEET_SLASH_COMMANDS: &[SlashSpec] = &[
    SlashSpec {
        name: "/notes",
        usage: "",
        description: "switch to Notes section",
        takes_args: false,
    },
    SlashSpec {
        name: "/prep",
        usage: "",
        description: "switch to Prep section",
        takes_args: false,
    },
    SlashSpec {
        name: "/todo",
        usage: "[text]",
        description: "insert [ ] task (or append /todo to a line)",
        takes_args: true,
    },
    SlashSpec {
        name: "/connect",
        usage: "<page|#tag>",
        description: "attach [[page]] or #tag to last line",
        takes_args: true,
    },
    SlashSpec {
        name: "/undo",
        usage: "",
        description: "undo last meeting action",
        takes_args: false,
    },
    SlashSpec {
        name: "/redo",
        usage: "",
        description: "redo last undone action",
        takes_args: false,
    },
    SlashSpec {
        name: "/clear",
        usage: "",
        description: "clear the screen",
        takes_args: false,
    },
    SlashSpec {
        name: "/end",
        usage: "",
        description: "exit meeting",
        takes_args: false,
    },
    SlashSpec {
        name: "/cancel",
        usage: "",
        description: "discard newly created meeting",
        takes_args: false,
    },
    SlashSpec {
        name: "/help",
        usage: "",
        description: "show meeting commands",
        takes_args: false,
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerMode {
    Scope {
        kind: ScopeKind,
        total_count: usize,
        visible_count: usize,
    },
    Today {
        date: String,
    },
    Day {
        iso_date: String,
        label: String,
    },
    Zoom {
        date_label: String,
        path: PathBuf,
        parent_line: u32,
        parent_preview: String,
    },
    Node {
        title: String,
        path: Option<PathBuf>,
        backlinks: usize,
        unlinked: usize,
    },
    Meeting {
        title: String,
        section: MeetingSection,
        date_label: String,
        time_label: Option<String>,
        indent_level: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchItemKind {
    Node,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchPopupItem {
    pub kind: SearchItemKind,
    pub docid: String,
    pub title: String,
    pub label: String,
    pub preview: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkPickerKind {
    Wikilink,
    Tag,
    Mention,
    Page,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoSuggestion {
    pub ref_id: String,
    pub text: String,
    pub date_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiSuggestion {
    pub title: String,
    pub kind: Option<NodeKind>,
    pub backlink_count: u32,
    pub is_create: bool,
    pub custom_meta: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyEvent {
    Char(char),
    Enter,
    Newline,
    Backspace,
    Delete,
    DeleteWordRight,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    WordLeft,
    WordRight,
    AltLeft,
    AltRight,
    ShiftUp,
    ShiftDown,
    AltUp,
    AltDown,
    PageUp,
    PageDown,
    ScrollUp,
    ScrollDown,
    /// Left button, as zero-based screen column and row.
    MouseDown(usize, usize),
    MouseDrag(usize, usize),
    MouseUp(usize, usize),
    Tab,
    BackTab,
    Esc,
    CtrlA,
    CtrlC,
    CtrlD,
    CtrlE,
    CtrlG,
    CtrlK,
    CtrlL,
    CtrlN,
    CtrlP,
    CtrlR,
    CtrlS,
    CtrlT,
    CtrlU,
    CtrlW,
    CtrlX,
    CtrlZ,
    Resize,
    TypeBurst(String),
    Paste(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerOutcome {
    Continue,
    Submit(String),
    ForceCapture(String),
    EditLast,
    CommitEdit(String),
    CancelEdit,
    IndentLast,
    OutdentFocus,
    OpenSearchHit(SearchPopupItem),
    EditSearchHit(SearchPopupItem),
    OpenMeeting {
        path: PathBuf,
        meeting_line: u32,
        section: MeetingSection,
    },
    ExitScope,
    ScopeToggleTask {
        ref_id: String,
    },
    ScopeDeferTask {
        ref_id: String,
        date: chrono::NaiveDate,
    },
    ScopeSetTaskPriority {
        ref_id: String,
        priority: Option<u8>,
    },
    ScopeMoveTask {
        ref_id: String,
        delta: isize,
    },
    ScopeToggleShowCompleted,
    ScopeEditItem(ScopeEditTarget),
    ScopeDeleteTask {
        ref_id: String,
    },
    ScopeOpenLink(String),
    ScopeCapture {
        kind: ScopeKind,
        text: String,
    },
    SwitchNotebook(String),
    OpenEditor(String),
    UndoLast,
    NavBack,
    NavForward,
    RedrawFull,
    Exit,
}

#[derive(Debug, Clone)]
pub struct ComposerState {
    pub buffer: String,
    pub cursor: usize,
    pub mode: ComposerMode,
    pub scope: Option<ScopePanelState>,
    pub selected_idx: usize,
    pub selected_match: Option<usize>,
    pub menu_dismissed: bool,
    pub notice: Option<String>,
    pub live_matches: Vec<SearchPopupItem>,
    pub done_items: Vec<TodoSuggestion>,
    pub meet_items: Vec<MeetingSuggestion>,
    pub wiki_items: Vec<WikiSuggestion>,
    pub picker_kind: Option<LinkPickerKind>,
    pub task_date: Option<DetectedDate>,
    pub task_recurrence: Option<DetectedRecurrence>,
    pub editing_label: Option<String>,
    editing_is_task: bool,
    pub deferring: Option<(String, String)>,
    pub has_undo: bool,
    dismissed_date_phrase: Option<String>,
    pasted_literal: bool,
    history: Vec<String>,
    history_loaded: bool,
    history_pos: Option<usize>,
    draft_backup: String,
    draft_undo: Vec<(String, usize)>,
    esc_empty_armed: bool,
    scope_edit_draft: Option<(String, usize)>,
    active_notebook: String,
    pub full_screen: bool,
}

pub trait ComposerCallbacks {
    fn load_history(&mut self) -> Vec<String>;
    fn live_search(&mut self, query: &str) -> Vec<SearchPopupItem>;
    fn scope_note_search(&mut self, query: &str) -> Vec<SearchPopupItem> {
        self.live_search(query)
    }
    fn suggest_nodes(&mut self, query: &str) -> Vec<NodeSummary>;
    fn suggest_open_todos(&mut self, _query: &str) -> Vec<TodoSuggestion> {
        Vec::new()
    }
    fn meet_suggestions(&mut self, _query: &str) -> Vec<MeetingSuggestion> {
        Vec::new()
    }
}

impl ComposerState {
    pub fn new(today_label: String) -> Self {
        Self {
            buffer: String::new(),
            cursor: 0,
            mode: ComposerMode::Today { date: today_label },
            scope: None,
            selected_idx: 0,
            selected_match: None,
            menu_dismissed: false,
            notice: None,
            live_matches: Vec::new(),
            done_items: Vec::new(),
            meet_items: Vec::new(),
            wiki_items: Vec::new(),
            picker_kind: None,
            task_date: None,
            task_recurrence: None,
            editing_label: None,
            editing_is_task: false,
            deferring: None,
            has_undo: false,
            dismissed_date_phrase: None,
            pasted_literal: false,
            history: Vec::new(),
            history_loaded: false,
            history_pos: None,
            draft_backup: String::new(),
            draft_undo: Vec::new(),
            esc_empty_armed: false,
            scope_edit_draft: None,
            active_notebook: "active".to_string(),
            full_screen: false,
        }
    }

    pub fn set_active_notebook(&mut self, name: String) {
        self.active_notebook = if name.trim().is_empty() {
            "active".to_string()
        } else {
            name
        };
    }

    pub fn active_notebook(&self) -> &str {
        &self.active_notebook
    }

    pub fn refresh_after_external_draft<C: ComposerCallbacks>(&mut self, cb: &mut C) {
        self.refresh_scope_filter(cb, false);
        self.refresh_popups(cb);
    }

    pub fn set_has_undo(&mut self, has_undo: bool) {
        self.has_undo = has_undo;
        if !has_undo {
            self.esc_empty_armed = false;
        }
    }

    pub fn set_mode(&mut self, mode: ComposerMode) {
        if !matches!(mode, ComposerMode::Scope { .. }) {
            self.scope = None;
        }
        self.mode = mode;
        self.menu_dismissed = false;
        self.selected_idx = 0;
        self.selected_match = None;
        self.done_items.clear();
        self.meet_items.clear();
        self.wiki_items.clear();
        self.picker_kind = None;
        self.live_matches.clear();
        self.task_date = None;
        self.task_recurrence = None;
        self.editing_label = None;
        self.editing_is_task = false;
        self.deferring = None;
        self.scope_edit_draft = None;
        self.dismissed_date_phrase = None;
        self.pasted_literal = false;
        self.draft_undo.clear();
        self.notice = None;
        self.esc_empty_armed = false;
    }

    pub fn set_draft(&mut self, text: String) {
        self.set_draft_with_cursor(text, None);
    }

    pub fn set_draft_with_cursor(&mut self, text: String, cursor_pos: Option<usize>) {
        self.buffer = text;
        let len = self.buffer.len();
        let requested = cursor_pos.unwrap_or(len).min(len);
        self.cursor = if self.buffer.is_char_boundary(requested) {
            requested
        } else {
            len
        };
        self.menu_dismissed = false;
        self.selected_idx = 0;
        self.selected_match = None;
        self.done_items.clear();
        self.meet_items.clear();
        self.task_date = None;
        self.task_recurrence = None;
        self.dismissed_date_phrase = None;
        self.pasted_literal = false;
        self.draft_undo.clear();
        self.esc_empty_armed = false;
    }

    pub fn is_inline_editing(&self) -> bool {
        self.editing_label.is_some()
    }

    pub fn is_deferring(&self) -> bool {
        self.deferring.is_some()
    }

    pub fn enter_scope_defer(&mut self, ref_id: String, label: String) {
        if self.scope.is_some() {
            self.scope_edit_draft = Some((std::mem::take(&mut self.buffer), self.cursor));
        }
        self.deferring = Some((ref_id, label));
        self.notice = None;
        self.history_pos = None;
        self.clear_buffer();
    }

    pub fn exit_scope_defer(&mut self) {
        self.deferring = None;
        self.clear_buffer();
        if let Some((draft, cursor)) = self.scope_edit_draft.take() {
            self.set_draft_with_cursor(draft, Some(cursor));
        }
    }

    pub fn enter_inline_edit<C: ComposerCallbacks>(
        &mut self,
        label: String,
        text: String,
        is_task: bool,
        cb: &mut C,
    ) {
        if self.scope.is_some() {
            self.scope_edit_draft = Some((std::mem::take(&mut self.buffer), self.cursor));
        }
        self.editing_label = Some(label);
        self.editing_is_task = is_task;
        self.notice = None;
        self.history_pos = None;
        self.set_draft(text);
        self.refresh_popups(cb);
    }

    pub fn exit_inline_edit(&mut self) {
        self.editing_label = None;
        self.editing_is_task = false;
        self.clear_buffer();
        if let Some((draft, cursor)) = self.scope_edit_draft.take() {
            self.set_draft_with_cursor(draft, Some(cursor));
        }
    }

    pub fn open_live_search(&mut self) {
        self.scope = None;
        self.deferring = None;
        self.scope_edit_draft = None;
        self.clear_buffer();
        self.notice = None;
        self.esc_empty_armed = false;
        self.buffer.push('?');
        self.cursor = 1;
    }

    /// Populate and open the live `/done ` task completion picker. Returns `false` if no open items exist.
    pub fn open_done_picker<C: ComposerCallbacks>(&mut self, cb: &mut C) -> bool {
        let items = cb.suggest_open_todos("");
        if items.is_empty() {
            return false;
        }
        self.buffer = "/done ".to_string();
        self.cursor = self.buffer.len();
        self.menu_dismissed = false;
        self.selected_idx = 0;
        self.selected_match = None;
        self.live_matches.clear();
        self.wiki_items.clear();
        self.picker_kind = None;
        self.task_date = None;
        self.task_recurrence = None;
        self.dismissed_date_phrase = None;
        self.draft_undo.clear();
        self.notice = None;
        self.esc_empty_armed = false;
        self.meet_items.clear();
        self.done_items = items;
        true
    }

    /// Populate and open the live `/meet ` picker. Returns `false` if no meetings exist.
    pub fn open_meet_picker(&mut self, items: Vec<MeetingSuggestion>) -> bool {
        if items.is_empty() {
            return false;
        }
        self.buffer = "/meet ".to_string();
        self.cursor = self.buffer.len();
        self.menu_dismissed = false;
        self.selected_idx = 0;
        self.selected_match = None;
        self.live_matches.clear();
        self.done_items.clear();
        self.meet_items.clear();
        self.wiki_items.clear();
        self.picker_kind = None;
        self.task_date = None;
        self.task_recurrence = None;
        self.dismissed_date_phrase = None;
        self.draft_undo.clear();
        self.notice = None;
        self.esc_empty_armed = false;
        self.meet_items = items;
        true
    }

    /// Populate and open the live `/page ` picker. Returns `false` if no pages exist yet.
    pub fn open_page_picker<C: ComposerCallbacks>(&mut self, cb: &mut C) -> bool {
        let items = build_picker_suggestions(cb.suggest_nodes(""), "");
        if items.is_empty() {
            return false;
        }
        self.buffer = "/page ".to_string();
        self.cursor = self.buffer.len();
        self.menu_dismissed = false;
        self.selected_idx = 0;
        self.selected_match = None;
        self.live_matches.clear();
        self.done_items.clear();
        self.meet_items.clear();
        self.task_date = None;
        self.task_recurrence = None;
        self.dismissed_date_phrase = None;
        self.draft_undo.clear();
        self.notice = None;
        self.esc_empty_armed = false;
        self.picker_kind = Some(LinkPickerKind::Page);
        self.wiki_items = items;
        true
    }

    pub fn active_page_query(&self) -> Option<String> {
        if self.menu_dismissed
            || self.is_inline_editing()
            || self.is_deferring()
            || self.buffer.contains('\n')
        {
            return None;
        }
        let lower = self.buffer.to_ascii_lowercase();
        let arg = if lower.starts_with("/page ") {
            &self.buffer[6..]
        } else if lower.starts_with("/p ") {
            &self.buffer[3..]
        } else {
            return None;
        };
        Some(arg.trim_start().to_string())
    }

    pub fn active_meet_query(&self) -> Option<String> {
        if self.menu_dismissed
            || self.is_inline_editing()
            || self.is_deferring()
            || matches!(self.mode, ComposerMode::Meeting { .. })
            || self.buffer.contains('\n')
        {
            return None;
        }
        if self.active_wikilink_query().is_some()
            || self.active_tag_query().is_some()
            || self.active_mention_query().is_some()
        {
            return None;
        }
        let arg = self.buffer.strip_prefix("/meet ")?;
        let trimmed = arg.trim();
        if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        if !trimmed.is_empty() {
            let today = chrono::Local::now().date_naive();
            let spec = meeting::parse_meeting_spec(trimmed, today);
            if spec.date.is_some() || spec.time.is_some() || spec.force_prep {
                return None;
            }
        }
        Some(trimmed.to_string())
    }

    pub fn active_done_query(&self) -> Option<String> {
        if self.menu_dismissed
            || self.is_inline_editing()
            || matches!(self.mode, ComposerMode::Meeting { .. })
            || self.buffer.contains('\n')
        {
            return None;
        }
        let arg = self
            .buffer
            .strip_prefix("/done ")
            .or_else(|| self.buffer.strip_prefix("/todo done "))?;
        let trimmed = arg.trim();
        if trimmed.starts_with('#') {
            return None;
        }
        let tokens: Vec<&str> = trimmed
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
            .collect();
        if !tokens.is_empty()
            && tokens
                .iter()
                .all(|t| t.parse::<usize>().is_ok_and(|n| n >= 1))
        {
            return None;
        }
        Some(trimmed.to_string())
    }

    pub fn push_history(&mut self, entry: &str) {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.history.last().is_some_and(|last| last == trimmed) {
            return;
        }
        self.history.push(trimmed.to_string());
    }

    pub fn active_catalog(&self) -> &'static [SlashSpec] {
        match self.mode {
            ComposerMode::Meeting { .. } => MEET_SLASH_COMMANDS,
            _ => SLASH_COMMANDS,
        }
    }

    pub fn is_explicit_search(&self) -> bool {
        !self.is_inline_editing()
            && !self.is_deferring()
            && self.scope.is_none()
            && !matches!(self.mode, ComposerMode::Meeting { .. })
            && !self.buffer.contains('\n')
            && self.buffer.starts_with('?')
    }

    pub fn active_wikilink_query(&self) -> Option<(usize, String)> {
        if self.menu_dismissed {
            return None;
        }
        let line_start = self.current_line_start();
        let before = &self.buffer[line_start..self.cursor];
        let open_rel = before.rfind("[[")?;
        if open_rel > 0 && matches!(before.as_bytes()[open_rel - 1], b'@' | b'#') {
            return None;
        }
        let after_open = &before[open_rel + 2..];
        if after_open.contains("]]") {
            return None;
        }
        Some((line_start + open_rel, after_open.to_string()))
    }

    pub fn active_tag_query(&self) -> Option<(usize, String)> {
        if self.menu_dismissed || self.active_wikilink_query().is_some() {
            return None;
        }
        if !self.is_inline_editing()
            && self.buffer.starts_with('/')
            && !self.buffer.starts_with("//")
        {
            let allowed = self.buffer.starts_with("/capture ")
                || self.buffer.starts_with("/c ")
                || self.buffer.starts_with("/todo ")
                || self.buffer.starts_with("/tag ")
                || self.buffer.starts_with("/connect ")
                || self.buffer.starts_with("/meet ");
            if !allowed {
                return None;
            }
        }
        let tag = self.active_sigil_query('#', |b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/')
        })?;
        let is_priority = self
            .scope
            .as_ref()
            .is_some_and(|s| s.kind() == ScopeKind::Tasks)
            && matches!(tag.1.as_str(), "p1" | "p2" | "p3" | "P1" | "P2" | "P3");
        (!is_priority).then_some(tag)
    }

    pub fn active_mention_query(&self) -> Option<(usize, String)> {
        if self.menu_dismissed
            || self.active_wikilink_query().is_some()
            || self.active_tag_query().is_some()
        {
            return None;
        }
        if !self.is_inline_editing()
            && self.buffer.starts_with('/')
            && !self.buffer.starts_with("//")
        {
            let allowed = self.buffer.starts_with("/capture ")
                || self.buffer.starts_with("/c ")
                || self.buffer.starts_with("/todo ")
                || self.buffer.starts_with("/meet ");
            if !allowed {
                return None;
            }
        }
        self.active_sigil_query('@', |b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
        })
    }

    fn active_sigil_query(
        &self,
        sigil: char,
        allowed_byte: fn(u8) -> bool,
    ) -> Option<(usize, String)> {
        let line_start = self.current_line_start();
        let before = &self.buffer[line_start..self.cursor];
        let sig_rel = before.rfind(sigil)?;
        let boundary_ok = sig_rel == 0
            || matches!(
                before.as_bytes()[sig_rel - 1],
                b' ' | b'\t' | b'(' | b'[' | b',' | b':'
            );
        if !boundary_ok {
            return None;
        }
        let after = &before[sig_rel + 1..];
        if let Some(bracketed) = after.strip_prefix('[') {
            let query = bracketed.strip_prefix('[').unwrap_or(bracketed);
            if query.contains(']') {
                return None;
            }
            return Some((line_start + sig_rel, query.to_string()));
        }
        let first = after.as_bytes().first().copied()?;
        if !first.is_ascii_alphabetic() {
            return None;
        }
        if !after.bytes().all(allowed_byte) {
            return None;
        }
        Some((line_start + sig_rel, after.to_string()))
    }

    pub fn filtered_commands(&self) -> Vec<&'static SlashSpec> {
        if self.menu_dismissed
            || self.is_inline_editing()
            || self.is_deferring()
            || self.buffer.contains('\n')
            || self.buffer.starts_with("//")
            || !self.buffer.starts_with('/')
            || self.buffer.chars().any(char::is_whitespace)
        {
            return Vec::new();
        }

        let needle = self.buffer.to_ascii_lowercase();
        let needle = if matches!(self.mode, ComposerMode::Meeting { .. }) {
            needle.as_str()
        } else {
            match needle.as_str() {
                "/pages" => "/notes",
                "/urls" => "/links",
                "/todo" | "/todos" => "/tasks",
                "/nb" | "/notebook" | "/settings" | "/dashboard" => "/notebooks",
                _ => &needle,
            }
        };
        let catalog = self.active_catalog();

        let mut prefix_matches: Vec<&'static SlashSpec> = catalog
            .iter()
            .filter(|spec| spec.name.starts_with(needle))
            .collect();

        if prefix_matches.is_empty() && needle.len() > 1 {
            let query = &needle[1..];
            prefix_matches = catalog
                .iter()
                .filter(|spec| spec.name[1..].contains(query) || spec.description.contains(query))
                .collect();
        }

        prefix_matches
    }

    /// Fish-style inline ghost suffix for slash commands when cursor is at the end of the buffer.
    pub fn slash_ghost_suffix(&self) -> Option<&'static str> {
        if self.cursor != self.buffer.len() || self.buffer.len() < 2 {
            return None;
        }
        let cmds = self.filtered_commands();
        let first = cmds.first()?;
        first.name.strip_prefix(&self.buffer)
    }

    pub fn apply_key<C: ComposerCallbacks>(
        &mut self,
        key: KeyEvent,
        cb: &mut C,
    ) -> ComposerOutcome {
        if matches!(key, KeyEvent::Resize) {
            return ComposerOutcome::Continue;
        }
        self.notice = None;
        if key != KeyEvent::Esc {
            self.esc_empty_armed = false;
        }

        let explicit_search = self.is_explicit_search();
        let done_open = !explicit_search && !self.menu_dismissed && !self.done_items.is_empty();
        let meet_open =
            !explicit_search && !done_open && !self.menu_dismissed && !self.meet_items.is_empty();
        let picker_open = !explicit_search
            && !done_open
            && !meet_open
            && !self.menu_dismissed
            && self.picker_kind.is_some()
            && !self.wiki_items.is_empty();
        let slash_matches = if !explicit_search && !done_open && !meet_open && !picker_open {
            self.filtered_commands()
        } else {
            Vec::new()
        };
        let slash_open = !slash_matches.is_empty();
        let matches_visible = !done_open
            && !meet_open
            && !picker_open
            && !slash_open
            && !self.live_matches.is_empty()
            && !self.menu_dismissed;

        if let Some(outcome) =
            self.apply_scope_key(&key, done_open || meet_open || picker_open || slash_open)
        {
            return outcome;
        }

        match key {
            KeyEvent::CtrlC => {
                if self.is_deferring() {
                    self.exit_scope_defer();
                    self.notice = Some("reschedule cancelled".into());
                    return ComposerOutcome::Continue;
                }
                if self.is_inline_editing() {
                    self.exit_inline_edit();
                    self.notice = Some("edit cancelled".into());
                    return ComposerOutcome::CancelEdit;
                }
                if self.buffer.is_empty() {
                    return ComposerOutcome::Exit;
                }
                self.push_undo();
                self.clear_scope_query_keep_undo(cb);
                self.notice = Some("cleared · ctrl+c again or ctrl+d to exit".into());
                ComposerOutcome::Continue
            }
            KeyEvent::CtrlD => {
                if self.buffer.is_empty() {
                    if self.is_deferring() {
                        self.exit_scope_defer();
                        self.notice = Some("reschedule cancelled".into());
                        return ComposerOutcome::Continue;
                    }
                    if self.is_inline_editing() {
                        self.exit_inline_edit();
                        self.notice = Some("edit cancelled".into());
                        return ComposerOutcome::CancelEdit;
                    }
                    return ComposerOutcome::Exit;
                }
                if self.cursor < self.buffer.len() {
                    self.push_undo();
                    self.delete_char_at_cursor();
                    self.after_edit(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::CtrlS => {
                if self.is_deferring() {
                    return self.submit_scope_defer();
                }
                if self.buffer.trim().is_empty() {
                    return ComposerOutcome::Continue;
                }
                self.apply_detected_task_date_to_buffer();
                self.apply_trailing_todo_in_buffer();
                if self.is_inline_editing() {
                    let edited = std::mem::take(&mut self.buffer);
                    self.exit_inline_edit();
                    return ComposerOutcome::CommitEdit(edited);
                }
                let text = self
                    .buffer
                    .trim()
                    .strip_prefix("++")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|| self.buffer.clone());
                self.clear_buffer();
                if text.trim().is_empty() {
                    ComposerOutcome::Continue
                } else {
                    ComposerOutcome::ForceCapture(text)
                }
            }
            KeyEvent::CtrlG => {
                let draft = std::mem::take(&mut self.buffer);
                if self.is_inline_editing() {
                    self.exit_inline_edit();
                } else if self.is_deferring() {
                    self.exit_scope_defer();
                } else {
                    self.clear_buffer();
                }
                ComposerOutcome::OpenEditor(draft)
            }
            KeyEvent::CtrlL => ComposerOutcome::RedrawFull,
            KeyEvent::CtrlP => {
                if done_open {
                    cycle_selected_idx(&mut self.selected_idx, self.done_items.len(), true);
                } else if meet_open {
                    cycle_selected_idx(&mut self.selected_idx, self.meet_items.len(), true);
                } else if picker_open {
                    cycle_selected_idx(&mut self.selected_idx, self.wiki_items.len(), true);
                } else if slash_open {
                    cycle_selected_idx(&mut self.selected_idx, slash_matches.len(), true);
                } else if !self.is_inline_editing() && !self.is_deferring() {
                    self.history_up(cb);
                    self.refresh_popups(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::CtrlN => {
                if done_open {
                    cycle_selected_idx(&mut self.selected_idx, self.done_items.len(), false);
                } else if meet_open {
                    cycle_selected_idx(&mut self.selected_idx, self.meet_items.len(), false);
                } else if picker_open {
                    cycle_selected_idx(&mut self.selected_idx, self.wiki_items.len(), false);
                } else if slash_open {
                    cycle_selected_idx(&mut self.selected_idx, slash_matches.len(), false);
                } else if !self.is_inline_editing() && !self.is_deferring() {
                    self.history_down();
                    self.refresh_popups(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::CtrlR => {
                if self.buffer.is_empty()
                    && !self.is_inline_editing()
                    && !self.is_deferring()
                    && self.scope.is_none()
                    && !matches!(self.mode, ComposerMode::Meeting { .. })
                {
                    self.buffer.push('?');
                    self.cursor = 1;
                    self.after_edit(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::CtrlE => {
                if matches_visible {
                    if let Some(idx) = self.selected_match {
                        let chosen =
                            self.live_matches[idx.min(self.live_matches.len() - 1)].clone();
                        if chosen.kind == SearchItemKind::Block {
                            self.clear_buffer();
                            return ComposerOutcome::EditSearchHit(chosen);
                        }
                    }
                }
                let old_cursor = self.cursor;
                self.cursor = self.current_line_end();
                if self.cursor != old_cursor {
                    self.refresh_popups(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::CtrlZ => {
                if let Some((prev_buf, prev_cursor)) = self.draft_undo.pop() {
                    let cur = prev_cursor.min(prev_buf.len());
                    self.buffer = prev_buf;
                    self.cursor = if self.buffer.is_char_boundary(cur) {
                        cur
                    } else {
                        prev_char_boundary(&self.buffer, cur)
                    };
                    self.pasted_literal = false;
                    self.after_edit(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::Esc => {
                if explicit_search {
                    self.clear_buffer();
                    return ComposerOutcome::Continue;
                }
                if picker_open || slash_open || done_open || meet_open || matches_visible {
                    self.menu_dismissed = true;
                    self.selected_match = None;
                    return ComposerOutcome::Continue;
                }
                if let Some(r) = self.task_recurrence.take() {
                    let first_line = self.buffer.split('\n').next().unwrap_or("");
                    self.dismissed_date_phrase = first_line
                        .get(r.start..r.end)
                        .map(str::to_string)
                        .or(Some(r.canonical_phrase));
                    self.notice =
                        Some("kept recurrence literal \u{00b7} press enter to save".into());
                    return ComposerOutcome::Continue;
                }
                if let Some(d) = self.task_date.take() {
                    let first_line = self.buffer.split('\n').next().unwrap_or("");
                    self.dismissed_date_phrase = first_line.get(d.start..d.end).map(str::to_string);
                    self.notice = Some("kept date literal \u{00b7} press enter to save".into());
                    return ComposerOutcome::Continue;
                }
                if self.is_deferring() {
                    self.exit_scope_defer();
                    self.notice = Some("reschedule cancelled".into());
                    return ComposerOutcome::Continue;
                }
                if self.is_inline_editing() {
                    self.exit_inline_edit();
                    self.notice = Some("edit cancelled".into());
                    return ComposerOutcome::CancelEdit;
                }
                if !self.buffer.is_empty() {
                    self.push_undo();
                    self.clear_scope_query_keep_undo(cb);
                    return ComposerOutcome::Continue;
                }
                if matches!(
                    self.mode,
                    ComposerMode::Zoom { .. } | ComposerMode::Meeting { .. }
                ) {
                    return ComposerOutcome::OutdentFocus;
                }
                if !self.has_undo {
                    self.esc_empty_armed = false;
                    return ComposerOutcome::Continue;
                }
                if self.esc_empty_armed {
                    self.esc_empty_armed = false;
                    return ComposerOutcome::UndoLast;
                }
                self.esc_empty_armed = true;
                self.notice = Some("press esc again to undo last capture".into());
                ComposerOutcome::Continue
            }
            KeyEvent::Tab => {
                if done_open {
                    self.push_undo();
                    let chosen = &self.done_items[self.selected_idx.min(self.done_items.len() - 1)];
                    let short: String = chosen.ref_id.chars().take(6).collect();
                    self.buffer = format!("/done #{short}");
                    self.cursor = self.buffer.len();
                    self.done_items.clear();
                    self.menu_dismissed = true;
                    return ComposerOutcome::Continue;
                }
                if meet_open {
                    self.push_undo();
                    let chosen = &self.meet_items[self.selected_idx.min(self.meet_items.len() - 1)];
                    self.buffer = format!("/meet {} ", chosen.raw_title);
                    self.cursor = self.buffer.len();
                    self.meet_items.clear();
                    self.menu_dismissed = true;
                    return ComposerOutcome::Continue;
                }
                if picker_open {
                    self.push_undo();
                    let chosen =
                        self.wiki_items[self.selected_idx.min(self.wiki_items.len() - 1)].clone();
                    if self.picker_kind == Some(LinkPickerKind::Page) {
                        self.buffer = format!("/page {}", chosen.title);
                        self.cursor = self.buffer.len();
                        self.after_edit(cb);
                        return ComposerOutcome::Continue;
                    }
                    match self.picker_kind {
                        Some(LinkPickerKind::Tag) => self.insert_tag(&chosen.title),
                        Some(LinkPickerKind::Mention) => {
                            self.insert_mention(&chosen.title, chosen.kind == Some(NodeKind::Daily))
                        }
                        _ => self.insert_wikilink(&chosen.title),
                    }
                    self.after_edit(cb);
                    return ComposerOutcome::Continue;
                }
                if slash_open {
                    self.push_undo();
                    let chosen = slash_matches[self.selected_idx.min(slash_matches.len() - 1)];
                    self.complete_command(chosen);
                    self.after_edit(cb);
                    return ComposerOutcome::Continue;
                }
                if self.apply_trailing_todo_in_buffer() {
                    self.after_edit(cb);
                    return ComposerOutcome::Continue;
                }
                if self.apply_trailing_meet_in_buffer() {
                    self.after_edit(cb);
                    return ComposerOutcome::Continue;
                }
                if !self.is_inline_editing() && !self.is_deferring() && self.buffer.is_empty() {
                    return ComposerOutcome::IndentLast;
                }
                if self.buffer.contains('\n') || self.is_inline_editing() {
                    self.push_undo();
                    let line_start = self.current_line_start();
                    self.buffer.insert_str(line_start, "  ");
                    self.cursor += 2;
                    self.after_edit(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::BackTab => {
                if done_open {
                    cycle_selected_idx(&mut self.selected_idx, self.done_items.len(), true);
                    return ComposerOutcome::Continue;
                }
                if meet_open {
                    cycle_selected_idx(&mut self.selected_idx, self.meet_items.len(), true);
                    return ComposerOutcome::Continue;
                }
                if picker_open {
                    cycle_selected_idx(&mut self.selected_idx, self.wiki_items.len(), true);
                    return ComposerOutcome::Continue;
                }
                if slash_open {
                    cycle_selected_idx(&mut self.selected_idx, slash_matches.len(), true);
                    return ComposerOutcome::Continue;
                }
                if !self.is_inline_editing() && !self.is_deferring() && self.buffer.is_empty() {
                    return ComposerOutcome::OutdentFocus;
                }
                if self.buffer.contains('\n') || self.is_inline_editing() {
                    let line_start = self.current_line_start();
                    if self.buffer[line_start..].starts_with("  ") {
                        self.push_undo();
                        self.buffer.drain(line_start..line_start + 2);
                        self.cursor = self.cursor.saturating_sub(2).max(line_start);
                        self.after_edit(cb);
                    }
                }
                ComposerOutcome::Continue
            }
            KeyEvent::Up => {
                if done_open {
                    cycle_selected_idx(&mut self.selected_idx, self.done_items.len(), true);
                    return ComposerOutcome::Continue;
                }
                if meet_open {
                    cycle_selected_idx(&mut self.selected_idx, self.meet_items.len(), true);
                    return ComposerOutcome::Continue;
                }
                if picker_open {
                    cycle_selected_idx(&mut self.selected_idx, self.wiki_items.len(), true);
                    return ComposerOutcome::Continue;
                }
                if slash_open {
                    cycle_selected_idx(&mut self.selected_idx, slash_matches.len(), true);
                    return ComposerOutcome::Continue;
                }
                if matches_visible {
                    match self.selected_match {
                        Some(0) => {
                            self.selected_match = if explicit_search {
                                Some(self.live_matches.len() - 1)
                            } else {
                                None
                            };
                            return ComposerOutcome::Continue;
                        }
                        Some(i) => {
                            self.selected_match = Some(i - 1);
                            return ComposerOutcome::Continue;
                        }
                        None => {}
                    }
                }
                if !self.is_inline_editing() && !self.is_deferring() && self.buffer.is_empty() {
                    return ComposerOutcome::EditLast;
                }
                if self.cursor_on_first_line() {
                    if !self.is_inline_editing() && !self.is_deferring() {
                        self.history_up(cb);
                        self.refresh_popups(cb);
                    }
                } else {
                    let old_cursor = self.cursor;
                    self.move_line_vertical(-1);
                    if self.cursor != old_cursor {
                        self.refresh_popups(cb);
                    }
                }
                ComposerOutcome::Continue
            }
            KeyEvent::Down => {
                if done_open {
                    cycle_selected_idx(&mut self.selected_idx, self.done_items.len(), false);
                    return ComposerOutcome::Continue;
                }
                if meet_open {
                    cycle_selected_idx(&mut self.selected_idx, self.meet_items.len(), false);
                    return ComposerOutcome::Continue;
                }
                if picker_open {
                    cycle_selected_idx(&mut self.selected_idx, self.wiki_items.len(), false);
                    return ComposerOutcome::Continue;
                }
                if slash_open {
                    cycle_selected_idx(&mut self.selected_idx, slash_matches.len(), false);
                    return ComposerOutcome::Continue;
                }
                if matches_visible {
                    let next = match self.selected_match {
                        None => 0,
                        Some(i) => (i + 1) % self.live_matches.len(),
                    };
                    self.selected_match = Some(next);
                    return ComposerOutcome::Continue;
                }
                if self.cursor_on_last_line() {
                    if !self.is_inline_editing() && !self.is_deferring() {
                        self.history_down();
                        self.refresh_popups(cb);
                    }
                } else {
                    let old_cursor = self.cursor;
                    self.move_line_vertical(1);
                    if self.cursor != old_cursor {
                        self.refresh_popups(cb);
                    }
                }
                ComposerOutcome::Continue
            }
            KeyEvent::Enter => {
                if self.pasted_literal
                    && self.buffer.trim().starts_with('/')
                    && !self.is_inline_editing()
                    && self.deferring.is_none()
                {
                    let captured = std::mem::take(&mut self.buffer);
                    self.clear_buffer();
                    return ComposerOutcome::ForceCapture(captured);
                }

                if self.cursor == self.buffer.len() && self.buffer.ends_with('\\') {
                    self.push_undo();
                    self.buffer.pop();
                    self.cursor = self.buffer.len();
                    self.insert_newline_smart();
                    self.after_edit(cb);
                    return ComposerOutcome::Continue;
                }

                if picker_open {
                    let chosen =
                        self.wiki_items[self.selected_idx.min(self.wiki_items.len() - 1)].clone();
                    if self.picker_kind == Some(LinkPickerKind::Page) {
                        self.clear_buffer();
                        return ComposerOutcome::Submit(format!("/page {}", chosen.title));
                    }
                    self.push_undo();
                    match self.picker_kind {
                        Some(LinkPickerKind::Tag) => self.insert_tag(&chosen.title),
                        Some(LinkPickerKind::Mention) => {
                            self.insert_mention(&chosen.title, chosen.kind == Some(NodeKind::Daily))
                        }
                        _ => self.insert_wikilink(&chosen.title),
                    }
                    self.after_edit(cb);
                    return ComposerOutcome::Continue;
                }

                if self.is_deferring() {
                    return self.submit_scope_defer();
                }

                if self.is_inline_editing() {
                    self.apply_detected_task_date_to_buffer();
                    self.apply_trailing_todo_in_buffer();
                    let edited = std::mem::take(&mut self.buffer);
                    self.exit_inline_edit();
                    return ComposerOutcome::CommitEdit(edited);
                }

                if matches_visible {
                    if let Some(idx) = self.selected_match {
                        let chosen =
                            self.live_matches[idx.min(self.live_matches.len() - 1)].clone();
                        self.clear_buffer();
                        return ComposerOutcome::OpenSearchHit(chosen);
                    }
                }

                if explicit_search {
                    let q = self.buffer[1..].trim().to_string();
                    self.clear_buffer();
                    if q.is_empty() {
                        return ComposerOutcome::Continue;
                    }
                    return ComposerOutcome::Submit(format!("/search {q}"));
                }

                if done_open {
                    let chosen =
                        self.done_items[self.selected_idx.min(self.done_items.len() - 1)].clone();
                    self.clear_buffer();
                    return ComposerOutcome::Submit(format!("/done #{}", chosen.ref_id));
                }

                if meet_open {
                    let chosen =
                        self.meet_items[self.selected_idx.min(self.meet_items.len() - 1)].clone();
                    self.clear_buffer();
                    return match chosen.kind {
                        MeetingSuggestionKind::Existing {
                            path,
                            meeting_line,
                            section,
                            ..
                        } => ComposerOutcome::OpenMeeting {
                            path,
                            meeting_line,
                            section,
                        },
                        MeetingSuggestionKind::RecurringTitle { .. } => {
                            ComposerOutcome::Submit(format!("/meet {}", chosen.raw_title))
                        }
                    };
                }

                if slash_open {
                    let chosen = slash_matches[self.selected_idx.min(slash_matches.len() - 1)];
                    if matches!(self.mode, ComposerMode::Meeting { .. }) && chosen.name == "/todo" {
                        self.push_undo();
                        self.complete_command(chosen);
                        self.after_edit(cb);
                        return ComposerOutcome::Continue;
                    }
                    let exact = self.buffer.eq_ignore_ascii_case(chosen.name);
                    if !exact && chosen.takes_args {
                        self.push_undo();
                        self.complete_command(chosen);
                        self.after_edit(cb);
                        return ComposerOutcome::Continue;
                    }
                    let submitted = chosen.name.to_string();
                    self.clear_buffer();
                    return ComposerOutcome::Submit(submitted);
                }

                if matches!(self.mode, ComposerMode::Meeting { .. })
                    && self.buffer.trim().eq_ignore_ascii_case("/todo")
                {
                    self.push_undo();
                    self.buffer = "[ ] ".to_string();
                    self.cursor = self.buffer.len();
                    self.menu_dismissed = false;
                    self.selected_idx = 0;
                    self.after_edit(cb);
                    return ComposerOutcome::Continue;
                }

                if matches!(self.buffer.trim(), "[ ]" | "[]" | "- [ ]" | "- []") {
                    self.notice = Some("type task text \u{00b7} esc to cancel".into());
                    return ComposerOutcome::Continue;
                }

                if self.buffer.is_empty()
                    && (matches!(self.mode, ComposerMode::Zoom { .. })
                        || matches!(
                            self.mode,
                            ComposerMode::Meeting { indent_level, .. } if indent_level > 0
                        ))
                {
                    return ComposerOutcome::OutdentFocus;
                }

                if self.apply_trailing_meet_in_buffer() {
                    self.task_date = None;
                    self.task_recurrence = None;
                } else {
                    self.apply_detected_task_date_to_buffer();
                    self.apply_trailing_todo_in_buffer();
                }
                let submitted = std::mem::take(&mut self.buffer);
                self.clear_buffer();
                ComposerOutcome::Submit(submitted)
            }
            KeyEvent::Newline => {
                self.push_undo();
                self.insert_newline_smart();
                self.after_edit(cb);
                ComposerOutcome::Continue
            }
            KeyEvent::Paste(text) => {
                let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
                self.push_undo();
                self.pasted_literal = normalized.contains('\n')
                    || normalized.contains("```")
                    || normalized.trim_start().starts_with('/');
                self.insert_str(&normalized);
                self.after_edit(cb);
                if self.pasted_literal {
                    self.menu_dismissed = true;
                    self.selected_match = None;
                    self.task_date = None;
                    self.task_recurrence = None;
                }
                ComposerOutcome::Continue
            }
            KeyEvent::TypeBurst(text) => {
                self.push_undo();
                self.pasted_literal = false;
                self.insert_str(&text);
                self.after_edit(cb);
                ComposerOutcome::Continue
            }
            KeyEvent::Char(ch) => {
                self.push_undo();
                self.pasted_literal = false;
                let mut tmp = [0u8; 4];
                let s = ch.encode_utf8(&mut tmp);
                self.insert_str(s);
                self.after_edit(cb);
                ComposerOutcome::Continue
            }
            KeyEvent::Backspace => {
                if self.cursor > 0 {
                    self.push_undo();
                    self.backspace();
                    self.after_edit(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::Delete => {
                if self.cursor < self.buffer.len() {
                    self.push_undo();
                    self.delete_char_at_cursor();
                    self.after_edit(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::DeleteWordRight => {
                let end = self.next_word_boundary();
                if end > self.cursor {
                    self.push_undo();
                    self.buffer.drain(self.cursor..end);
                    if self.buffer.is_empty() {
                        self.pasted_literal = false;
                        self.dismissed_date_phrase = None;
                    }
                    self.after_edit(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::Left => {
                let old_cursor = self.cursor;
                if self.cursor > 0 {
                    self.cursor = prev_char_boundary(&self.buffer, self.cursor);
                }
                if self.cursor != old_cursor {
                    self.refresh_popups(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::Right => {
                if let Some(ghost) = self.slash_ghost_suffix() {
                    self.push_undo();
                    self.insert_str(ghost);
                    self.after_edit(cb);
                } else {
                    let old_cursor = self.cursor;
                    if self.cursor < self.buffer.len() {
                        self.cursor = next_char_boundary(&self.buffer, self.cursor);
                    }
                    if self.cursor != old_cursor {
                        self.refresh_popups(cb);
                    }
                }
                ComposerOutcome::Continue
            }
            KeyEvent::Home | KeyEvent::CtrlA => {
                let old_cursor = self.cursor;
                self.cursor = self.current_line_start();
                if self.cursor != old_cursor {
                    self.refresh_popups(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::End => {
                let old_cursor = self.cursor;
                self.cursor = self.current_line_end();
                if self.cursor != old_cursor {
                    self.refresh_popups(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::WordLeft => {
                let old_cursor = self.cursor;
                self.cursor = self.prev_word_boundary();
                if self.cursor != old_cursor {
                    self.refresh_popups(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::WordRight => {
                let old_cursor = self.cursor;
                self.cursor = self.next_word_boundary();
                if self.cursor != old_cursor {
                    self.refresh_popups(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::AltLeft => {
                if !self.is_inline_editing() && !self.is_deferring() && self.buffer.is_empty() {
                    return ComposerOutcome::NavBack;
                }
                let old_cursor = self.cursor;
                self.cursor = self.prev_word_boundary();
                if self.cursor != old_cursor {
                    self.refresh_popups(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::AltRight => {
                if !self.is_inline_editing() && !self.is_deferring() && self.buffer.is_empty() {
                    return ComposerOutcome::NavForward;
                }
                let old_cursor = self.cursor;
                self.cursor = self.next_word_boundary();
                if self.cursor != old_cursor {
                    self.refresh_popups(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::CtrlW => {
                let start = self.prev_word_boundary();
                if start < self.cursor {
                    self.push_undo();
                    self.buffer.drain(start..self.cursor);
                    self.cursor = start;
                    if self.buffer.is_empty() {
                        self.pasted_literal = false;
                        self.dismissed_date_phrase = None;
                    }
                    self.after_edit(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::CtrlU => {
                let start = self.current_line_start();
                if start < self.cursor {
                    self.push_undo();
                    self.buffer.drain(start..self.cursor);
                    self.cursor = start;
                    if self.buffer.is_empty() {
                        self.pasted_literal = false;
                        self.dismissed_date_phrase = None;
                    }
                    self.after_edit(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::CtrlK => {
                let end = self.current_line_end();
                if self.cursor < end {
                    self.push_undo();
                    self.buffer.drain(self.cursor..end);
                    if self.buffer.is_empty() {
                        self.pasted_literal = false;
                        self.dismissed_date_phrase = None;
                    }
                    self.after_edit(cb);
                }
                ComposerOutcome::Continue
            }
            KeyEvent::ShiftUp
            | KeyEvent::ShiftDown
            | KeyEvent::AltUp
            | KeyEvent::AltDown
            | KeyEvent::PageUp
            | KeyEvent::PageDown
            | KeyEvent::ScrollUp
            | KeyEvent::ScrollDown
            | KeyEvent::MouseDown(..)
            | KeyEvent::MouseDrag(..)
            | KeyEvent::MouseUp(..)
            | KeyEvent::CtrlT
            | KeyEvent::CtrlX
            | KeyEvent::Resize => ComposerOutcome::Continue,
        }
    }

    fn insert_newline_smart(&mut self) {
        let cur_start = self.current_line_start();
        let cur_line = &self.buffer[cur_start..self.cursor];
        let indent_spaces = cur_line.bytes().take_while(|b| *b == b' ').count();
        let open_fence = in_open_fence(&self.buffer[..self.cursor]);
        let next_line = if !cur_line.trim().is_empty()
            && cur_start == 0
            && !open_fence
            && !cur_line.trim_start().starts_with("```")
        {
            "\n  - ".to_string()
        } else if !open_fence && cur_line.trim_start().starts_with("- ") {
            format!("\n{}- ", " ".repeat(indent_spaces))
        } else {
            "\n".to_string()
        };
        self.insert_str(&next_line);
    }

    fn insert_wikilink(&mut self, title: &str) {
        if let Some((bracket_start, _)) = self.active_wikilink_query() {
            let replacement = format!("[[{title}]]");
            self.buffer
                .replace_range(bracket_start..self.cursor, &replacement);
            self.cursor = bracket_start + replacement.len();
            self.wiki_items.clear();
            self.picker_kind = None;
            self.menu_dismissed = false;
            self.selected_idx = 0;
        }
    }

    fn insert_tag(&mut self, title: &str) {
        if let Some((hash_start, _)) = self.active_tag_query() {
            let replacement = if title.chars().any(char::is_whitespace) {
                format!("#[{title}] ")
            } else {
                format!("#{title} ")
            };
            self.buffer
                .replace_range(hash_start..self.cursor, &replacement);
            self.cursor = hash_start + replacement.len();
            self.wiki_items.clear();
            self.picker_kind = None;
            self.menu_dismissed = false;
            self.selected_idx = 0;
        }
    }

    fn insert_mention(&mut self, title: &str, is_daily: bool) {
        if let Some((at_start, _)) = self.active_mention_query() {
            let replacement = if is_daily {
                format!("[[{title}]] ")
            } else if title.chars().any(char::is_whitespace) {
                format!("@[{title}] ")
            } else {
                format!("@{title} ")
            };
            self.buffer
                .replace_range(at_start..self.cursor, &replacement);
            self.cursor = at_start + replacement.len();
            self.wiki_items.clear();
            self.picker_kind = None;
            self.menu_dismissed = false;
            self.selected_idx = 0;
        }
    }

    fn after_edit<C: ComposerCallbacks>(&mut self, cb: &mut C) {
        self.history_pos = None;
        self.refresh_scope_filter(cb, false);
        self.refresh_popups(cb);
    }

    fn submit_scope_defer(&mut self) -> ComposerOutcome {
        let today = chrono::Local::now().date_naive();
        if let Some(date) = dates::parse_date_expr(&self.buffer, today) {
            let ref_id = self
                .deferring
                .as_ref()
                .map(|(id, _)| id.clone())
                .unwrap_or_default();
            self.exit_scope_defer();
            ComposerOutcome::ScopeDeferTask { ref_id, date }
        } else {
            self.notice = Some("enter a date (e.g. tomorrow, fri, next week, +3d)".into());
            ComposerOutcome::Continue
        }
    }

    fn refresh_popups<C: ComposerCallbacks>(&mut self, cb: &mut C) {
        self.menu_dismissed = false;
        self.selected_idx = 0;
        self.task_date = None;
        self.task_recurrence = None;

        if self.is_deferring() {
            self.live_matches.clear();
            self.selected_match = None;
            self.done_items.clear();
            self.meet_items.clear();
            self.wiki_items.clear();
            self.picker_kind = None;
            return;
        }

        if self.is_explicit_search() {
            let q = self.buffer[1..].trim();
            self.live_matches = if q.is_empty() {
                Vec::new()
            } else {
                cb.live_search(q)
                    .into_iter()
                    .take(MAX_LIVE_MATCHES)
                    .collect()
            };
            self.selected_match = if self.live_matches.is_empty() {
                None
            } else {
                Some(0)
            };
            self.done_items.clear();
            self.meet_items.clear();
            self.wiki_items.clear();
            self.picker_kind = None;
            return;
        }

        if let Some(query) = self.active_done_query() {
            self.live_matches.clear();
            self.selected_match = None;
            self.meet_items.clear();
            self.wiki_items.clear();
            self.picker_kind = None;
            self.done_items = cb.suggest_open_todos(&query);
            return;
        }
        self.done_items.clear();

        if let Some(query) = self.active_meet_query() {
            self.live_matches.clear();
            self.selected_match = None;
            self.wiki_items.clear();
            self.picker_kind = None;
            self.meet_items = cb.meet_suggestions(&query);
            return;
        }
        self.meet_items.clear();

        if let Some(query) = self.active_page_query() {
            self.live_matches.clear();
            self.selected_match = None;
            self.picker_kind = Some(LinkPickerKind::Page);
            self.wiki_items = build_picker_suggestions(cb.suggest_nodes(&query), &query);
            return;
        }

        if let Some((_, query)) = self.active_wikilink_query() {
            self.live_matches.clear();
            self.selected_match = None;
            self.picker_kind = Some(LinkPickerKind::Wikilink);
            let mut items = build_picker_suggestions(cb.suggest_nodes(&query), &query);
            let today = chrono::Local::now().date_naive();
            if let Some((iso, hint)) = crate::adapters::dates::suggest_date_for_query(&query, today)
            {
                if !items.iter().any(|i| i.title == iso && !i.is_create) {
                    items.insert(
                        0,
                        WikiSuggestion {
                            title: iso,
                            kind: Some(NodeKind::Daily),
                            backlink_count: 0,
                            is_create: false,
                            custom_meta: Some(hint),
                        },
                    );
                }
                items.truncate(MAX_MENU_ITEMS);
            }
            self.wiki_items = items;
            return;
        }

        if let Some((_, query)) = self.active_tag_query() {
            self.live_matches.clear();
            self.selected_match = None;
            self.picker_kind = Some(LinkPickerKind::Tag);
            self.wiki_items = build_picker_suggestions(cb.suggest_nodes(&query), &query);
            return;
        }

        if let Some((_, query)) = self.active_mention_query() {
            self.live_matches.clear();
            self.selected_match = None;
            self.picker_kind = Some(LinkPickerKind::Mention);
            let mut items = build_picker_suggestions(cb.suggest_nodes(&query), &query);
            let today = chrono::Local::now().date_naive();
            if let Some((iso, hint)) = crate::adapters::dates::suggest_date_for_query(&query, today)
            {
                if !items.iter().any(|i| i.title == iso && !i.is_create) {
                    items.insert(
                        0,
                        WikiSuggestion {
                            title: iso,
                            kind: Some(NodeKind::Daily),
                            backlink_count: 0,
                            is_create: false,
                            custom_meta: Some(hint),
                        },
                    );
                }
                items.truncate(MAX_MENU_ITEMS);
            }
            self.wiki_items = items;
            return;
        }

        self.wiki_items.clear();
        self.picker_kind = None;

        if self.buffer.is_empty() {
            self.dismissed_date_phrase = None;
        }

        if self.supports_live_date_detection() {
            let today = chrono::Local::now().date_naive();
            if self.is_task_date_context() {
                let first_line = self.buffer.split('\n').next().unwrap_or("");
                if let Some(rec) = dates::detect_recurrence(first_line, today) {
                    self.task_date = None;
                    let phrase = first_line.get(rec.start..rec.end);
                    if self.dismissed_date_phrase.is_some()
                        && self.dismissed_date_phrase.as_deref() == phrase
                    {
                        self.task_recurrence = None;
                    } else {
                        self.task_recurrence = Some(rec);
                    }
                } else {
                    self.task_recurrence = None;
                    self.detect_live_task_date(today);
                }
            } else {
                self.task_recurrence = None;
                self.detect_live_task_date(today);
            }
        } else {
            self.task_date = None;
            self.task_recurrence = None;
        }

        self.live_matches.clear();
        self.selected_match = None;
    }

    pub(super) fn is_task_date_context(&self) -> bool {
        is_task_buffer(&self.buffer)
            || self.editing_is_task
            || (!self.is_inline_editing()
                && self
                    .scope
                    .as_ref()
                    .is_some_and(|s| s.kind() == ScopeKind::Tasks))
    }

    fn supports_live_date_detection(&self) -> bool {
        if self.is_deferring()
            || self.pasted_literal
            || self.picker_kind.is_some()
            || self.is_explicit_search()
        {
            return false;
        }
        let trimmed = self.buffer.trim_start();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(scope) = &self.scope {
            if !self.is_inline_editing() && scope.kind() != ScopeKind::Tasks {
                return false;
            }
        }
        if !self.is_task_date_context() {
            if (trimmed.starts_with('/') && !trimmed.starts_with("//"))
                || trimmed.starts_with('?')
                || meeting::strip_trailing_meet(&self.buffer).is_some()
            {
                return false;
            }
            return matches!(
                self.mode,
                ComposerMode::Today { .. }
                    | ComposerMode::Day { .. }
                    | ComposerMode::Zoom { .. }
                    | ComposerMode::Node { .. }
                    | ComposerMode::Meeting { .. }
            );
        }
        !trimmed.starts_with('/')
            || trimmed.starts_with("//")
            || trimmed.starts_with("/todo ")
            || self.is_inline_editing()
    }

    fn detect_live_task_date(&mut self, today: chrono::NaiveDate) {
        let first_line = self.buffer.split('\n').next().unwrap_or("");
        if let Some(d) = dates::detect_task_date(first_line, today) {
            let phrase = first_line.get(d.start..d.end);
            if self.dismissed_date_phrase.is_some()
                && self.dismissed_date_phrase.as_deref() == phrase
            {
                self.task_date = None;
            } else {
                self.task_date = Some(d);
            }
        } else {
            self.task_date = None;
        }
    }

    fn apply_detected_task_date_to_buffer(&mut self) {
        if self.pasted_literal {
            self.task_date = None;
            self.task_recurrence = None;
            return;
        }
        if let Some(rec) = self.task_recurrence.take() {
            let first_line = self.buffer.split('\n').next().unwrap_or("");
            if self.dismissed_date_phrase.is_some()
                && self.dismissed_date_phrase.as_deref() == first_line.get(rec.start..rec.end)
            {
                return;
            }
            let today = chrono::Local::now().date_naive();
            let updated = dates::apply_detected_task_recurrence(&self.buffer, today);
            if updated != self.buffer {
                self.buffer = updated;
                self.cursor = self.buffer.len();
            }
            return;
        }
        if let Some(d) = self.task_date.take() {
            let line1_end = self.buffer.find('\n').unwrap_or(self.buffer.len());
            if self.dismissed_date_phrase.is_some()
                && self.dismissed_date_phrase.as_deref() == self.buffer.get(d.start..d.end)
            {
                return;
            }
            if d.end <= line1_end {
                let updated = dates::apply_reschedule_span(&self.buffer[..line1_end], &d);
                self.buffer.replace_range(..line1_end, &updated);
                self.cursor = self.buffer.len();
            }
        }
    }

    fn apply_trailing_todo_in_buffer(&mut self) -> bool {
        if self.pasted_literal {
            return false;
        }
        let Some(converted) = checkbox::convert_trailing_todo(&self.buffer) else {
            return false;
        };
        self.push_undo();
        self.buffer = converted;
        self.cursor = self.buffer.len();
        if self.is_inline_editing() {
            self.editing_is_task = true;
        }
        true
    }

    fn apply_trailing_meet_in_buffer(&mut self) -> bool {
        if self.pasted_literal
            || self.is_inline_editing()
            || matches!(self.mode, ComposerMode::Meeting { .. })
        {
            return false;
        }
        let Some(args) = meeting::strip_trailing_meet(&self.buffer) else {
            return false;
        };
        self.push_undo();
        self.buffer = format!("/meet {args}");
        self.cursor = self.buffer.len();
        true
    }

    fn complete_command(&mut self, spec: &SlashSpec) {
        self.buffer = if matches!(self.mode, ComposerMode::Meeting { .. }) && spec.name == "/todo" {
            "[ ] ".to_string()
        } else if spec.takes_args {
            format!("{} ", spec.name)
        } else {
            spec.name.to_string()
        };
        self.cursor = self.buffer.len();
        self.menu_dismissed = false;
        self.selected_idx = 0;
        self.history_pos = None;
    }

    fn push_undo(&mut self) {
        if self
            .draft_undo
            .last()
            .is_some_and(|(buf, cur)| *buf == self.buffer && *cur == self.cursor)
        {
            return;
        }
        if self.draft_undo.len() >= 32 {
            self.draft_undo.remove(0);
        }
        self.draft_undo.push((self.buffer.clone(), self.cursor));
    }

    fn clear_buffer(&mut self) {
        self.clear_buffer_keep_undo();
        self.draft_undo.clear();
    }

    fn clear_buffer_keep_undo(&mut self) {
        self.buffer.clear();
        self.cursor = 0;
        self.menu_dismissed = false;
        self.selected_idx = 0;
        self.selected_match = None;
        self.history_pos = None;
        self.live_matches.clear();
        self.done_items.clear();
        self.meet_items.clear();
        self.wiki_items.clear();
        self.picker_kind = None;
        self.task_date = None;
        self.task_recurrence = None;
        self.dismissed_date_phrase = None;
        self.pasted_literal = false;
    }

    fn insert_str(&mut self, s: &str) {
        self.buffer.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let prev = prev_char_boundary(&self.buffer, self.cursor);
        self.buffer.drain(prev..self.cursor);
        self.cursor = prev;
        if self.buffer.is_empty() {
            self.pasted_literal = false;
            self.dismissed_date_phrase = None;
        }
    }

    fn delete_char_at_cursor(&mut self) {
        if self.cursor >= self.buffer.len() {
            return;
        }
        let next = next_char_boundary(&self.buffer, self.cursor);
        self.buffer.drain(self.cursor..next);
        if self.buffer.is_empty() {
            self.pasted_literal = false;
            self.dismissed_date_phrase = None;
        }
    }

    fn current_line_start(&self) -> usize {
        self.buffer[..self.cursor]
            .rfind('\n')
            .map_or(0, |idx| idx + 1)
    }

    fn current_line_end(&self) -> usize {
        self.buffer[self.cursor..]
            .find('\n')
            .map_or(self.buffer.len(), |rel| self.cursor + rel)
    }

    fn cursor_on_first_line(&self) -> bool {
        !self.buffer[..self.cursor].contains('\n')
    }

    fn cursor_on_last_line(&self) -> bool {
        !self.buffer[self.cursor..].contains('\n')
    }

    fn move_line_vertical(&mut self, delta: isize) {
        let lines: Vec<&str> = self.buffer.split('\n').collect();
        let before = &self.buffer[..self.cursor];
        let cur_line_idx = before.matches('\n').count();
        let line_start = self.current_line_start();
        let col_chars = self.buffer[line_start..self.cursor].chars().count();

        let target_idx = cur_line_idx as isize + delta;
        if target_idx < 0 || (target_idx as usize) >= lines.len() {
            return;
        }
        let target_idx = target_idx as usize;

        let mut byte_offset = 0usize;
        for line in &lines[..target_idx] {
            byte_offset += line.len() + 1;
        }
        let target_line = lines[target_idx];
        let char_advance = target_line
            .char_indices()
            .nth(col_chars)
            .map_or(target_line.len(), |(idx, _)| idx);
        self.cursor = byte_offset + char_advance;
    }

    fn prev_word_boundary(&self) -> usize {
        let mut idx = self.cursor;
        while idx > 0 {
            let prev = prev_char_boundary(&self.buffer, idx);
            let Some(ch) = self.buffer[prev..idx].chars().next() else {
                break;
            };
            if ch.is_whitespace() {
                idx = prev;
            } else {
                break;
            }
        }
        while idx > 0 {
            let prev = prev_char_boundary(&self.buffer, idx);
            let Some(ch) = self.buffer[prev..idx].chars().next() else {
                break;
            };
            if ch.is_whitespace() {
                break;
            }
            idx = prev;
        }
        idx
    }

    fn next_word_boundary(&self) -> usize {
        let mut idx = self.cursor;
        while idx < self.buffer.len() {
            let next = next_char_boundary(&self.buffer, idx);
            let Some(ch) = self.buffer[idx..next].chars().next() else {
                break;
            };
            if ch.is_whitespace() {
                idx = next;
            } else {
                break;
            }
        }
        while idx < self.buffer.len() {
            let next = next_char_boundary(&self.buffer, idx);
            let Some(ch) = self.buffer[idx..next].chars().next() else {
                break;
            };
            if ch.is_whitespace() {
                break;
            }
            idx = next;
        }
        idx
    }

    fn history_up<C: ComposerCallbacks>(&mut self, cb: &mut C) {
        if !self.history_loaded {
            self.history = cb.load_history();
            self.history_loaded = true;
        }
        if self.history.is_empty() {
            return;
        }
        let next_pos = match self.history_pos {
            None => {
                self.draft_backup = self.buffer.clone();
                self.history.len() - 1
            }
            Some(0) => 0,
            Some(pos) => pos - 1,
        };
        self.history_pos = Some(next_pos);
        self.buffer = self.history[next_pos].clone();
        self.cursor = self.buffer.len();
    }

    fn history_down(&mut self) {
        let Some(pos) = self.history_pos else {
            return;
        };
        if pos + 1 < self.history.len() {
            let next_pos = pos + 1;
            self.history_pos = Some(next_pos);
            self.buffer = self.history[next_pos].clone();
        } else {
            self.history_pos = None;
            self.buffer = std::mem::take(&mut self.draft_backup);
        }
        self.cursor = self.buffer.len();
    }
}

fn cycle_selected_idx(idx: &mut usize, len: usize, up: bool) {
    if len == 0 {
        *idx = 0;
        return;
    }
    *idx = if up {
        if *idx == 0 {
            len - 1
        } else {
            *idx - 1
        }
    } else {
        (*idx + 1) % len
    };
}

pub(super) fn menu_window(total_matches: usize, selected_idx: usize) -> (usize, usize, usize) {
    let selected = selected_idx.min(total_matches.saturating_sub(1));
    let window_start = if selected >= MAX_MENU_ITEMS {
        selected - MAX_MENU_ITEMS + 1
    } else {
        0
    };
    let window_end = (window_start + MAX_MENU_ITEMS).min(total_matches);
    (selected, window_start, window_end)
}

fn is_task_buffer(buffer: &str) -> bool {
    let trimmed = buffer.trim_start();
    is_task_prefix(trimmed) || trimmed.starts_with("/todo ") || checkbox::has_trailing_todo(buffer)
}

pub(super) fn is_task_prefix(trimmed: &str) -> bool {
    let after_bullet = trimmed
        .strip_prefix('-')
        .or_else(|| trimmed.strip_prefix('*'))
        .map_or(trimmed, str::trim_start);
    let Some(rest) = after_bullet
        .strip_prefix("[ ]")
        .or_else(|| after_bullet.strip_prefix("[]"))
    else {
        return false;
    };
    rest.is_empty() || rest.starts_with(char::is_whitespace)
}

fn build_picker_suggestions(matches: Vec<NodeSummary>, query: &str) -> Vec<WikiSuggestion> {
    let q_lower = query.trim().to_ascii_lowercase();
    let exact_match_exists = !q_lower.is_empty()
        && matches.iter().any(|n| {
            n.title.to_ascii_lowercase() == q_lower
                || n.aliases.iter().any(|a| a.to_ascii_lowercase() == q_lower)
        });
    let mut items: Vec<WikiSuggestion> = matches
        .into_iter()
        .take(MAX_MENU_ITEMS)
        .map(|n| {
            let matched_alias =
                if !q_lower.is_empty() && !n.title.to_ascii_lowercase().contains(&q_lower) {
                    n.aliases
                        .iter()
                        .find(|a| a.to_ascii_lowercase().contains(&q_lower))
                        .cloned()
                } else {
                    None
                };
            let custom_meta = matched_alias
                .map(|alias| format!("aka {alias} \u{00b7} {} backlinks", n.backlink_count));
            WikiSuggestion {
                title: n.title,
                kind: Some(n.kind),
                backlink_count: n.backlink_count,
                is_create: false,
                custom_meta,
            }
        })
        .collect();
    let trimmed = query.trim();
    if !trimmed.is_empty() && !exact_match_exists {
        items.push(WikiSuggestion {
            title: trimmed.to_string(),
            kind: None,
            backlink_count: 0,
            is_create: true,
            custom_meta: None,
        });
    }
    items
}

fn in_open_fence(text: &str) -> bool {
    text.lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count()
        % 2
        == 1
}

fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.saturating_sub(1);
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx + 1;
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i.min(s.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::graph::SavedLink;
    use crate::engine::CheckboxItem;

    struct MockCb {
        history_loaded: bool,
        history: Vec<String>,
        nodes: Vec<NodeSummary>,
        search_hits: Vec<SearchPopupItem>,
        todos: Vec<TodoSuggestion>,
        meetings: Vec<MeetingSuggestion>,
    }

    impl Default for MockCb {
        fn default() -> Self {
            Self {
                history_loaded: false,
                history: vec!["old one".into(), "old two".into()],
                nodes: vec![NodeSummary {
                    norm_key: "thin core".into(),
                    zettel_id: Some("202612032318".into()),
                    title: "Thin Core".into(),
                    kind: NodeKind::Zettel,
                    path: None,
                    aliases: vec![],
                    backlink_count: 3,
                }],
                search_hits: vec![SearchPopupItem {
                    kind: SearchItemKind::Node,
                    docid: String::new(),
                    title: "Thin Core".into(),
                    label: "zettel · 3 backlinks".into(),
                    preview: String::new(),
                }],
                todos: vec![
                    TodoSuggestion {
                        ref_id: "7f63ddf820bf0744".into(),
                        text: "Testing task one".into(),
                        date_label: "2026-12-04".into(),
                    },
                    TodoSuggestion {
                        ref_id: "f8e252debf8b4301".into(),
                        text: "Another testing task".into(),
                        date_label: "2026-12-05".into(),
                    },
                ],
                meetings: Vec::new(),
            }
        }
    }

    impl ComposerCallbacks for MockCb {
        fn load_history(&mut self) -> Vec<String> {
            self.history_loaded = true;
            self.history.clone()
        }

        fn live_search(&mut self, query: &str) -> Vec<SearchPopupItem> {
            if query.contains("thin") || query == "t" {
                self.search_hits.clone()
            } else {
                Vec::new()
            }
        }

        fn suggest_nodes(&mut self, query: &str) -> Vec<NodeSummary> {
            let q = query.to_ascii_lowercase();
            self.nodes
                .iter()
                .filter(|n| n.title.to_ascii_lowercase().contains(&q))
                .cloned()
                .collect()
        }

        fn suggest_open_todos(&mut self, query: &str) -> Vec<TodoSuggestion> {
            let q = query.trim().to_ascii_lowercase();
            let words: Vec<&str> = q.split_whitespace().collect();
            self.todos
                .iter()
                .filter(|t| {
                    let lower = t.text.to_ascii_lowercase();
                    words.iter().all(|w| lower.contains(w))
                })
                .cloned()
                .collect()
        }

        fn meet_suggestions(&mut self, query: &str) -> Vec<MeetingSuggestion> {
            let words: Vec<String> = meeting::normalize_meeting_key(query)
                .split_whitespace()
                .map(str::to_string)
                .collect();
            self.meetings
                .iter()
                .filter(|m| {
                    let key = meeting::normalize_meeting_key(&m.raw_title);
                    words.iter().all(|w| key.contains(w))
                })
                .cloned()
                .collect()
        }
    }

    fn scoped_tasks(count: usize) -> ScopePanelState {
        ScopePanelState::new(ScopeRows::Tasks(
            (0..count)
                .map(|index| {
                    let text = if index == 350 {
                        "Buy oat milk".into()
                    } else {
                        format!("task {index:04}")
                    };
                    ScopeTaskItem::new(
                        CheckboxItem {
                            ref_id: index.to_string(),
                            text,
                            path: "2026-12-06.md".into(),
                            line: index as u32 + 1,
                            done: false,
                            priority: None,
                        },
                        String::new(),
                        None,
                    )
                })
                .collect(),
        ))
    }

    #[test]
    fn scoped_task_navigation_filters_and_submits_without_using_history() {
        let mut state = ComposerState::new("Dec 7".into());
        let mut cb = MockCb::default();
        state.enter_scope(scoped_tasks(1_500), String::new(), &mut cb);
        let toggle = |ref_id: &str| ComposerOutcome::ScopeToggleTask {
            ref_id: ref_id.into(),
        };
        assert_eq!(state.scope.as_ref().unwrap().selected, Some(0));
        assert_eq!(state.apply_key(KeyEvent::Char(' '), &mut cb), toggle("0"));
        for ch in "buy milk".chars() {
            assert_eq!(
                state.apply_key(KeyEvent::Char(ch), &mut cb),
                ComposerOutcome::Continue
            );
        }
        let panel = state.scope.as_ref().unwrap();
        assert_eq!(state.buffer, "buy milk");
        assert_eq!(panel.filtered_indices, [350]);
        assert_eq!(panel.selected, None);
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::ScopeCapture {
                kind: ScopeKind::Tasks,
                text: "buy milk".into()
            }
        );
        state.apply_key(KeyEvent::Down, &mut cb);
        assert_eq!(state.apply_key(KeyEvent::Enter, &mut cb), toggle("350"));
        assert_eq!(state.apply_key(KeyEvent::CtrlX, &mut cb), toggle("350"));
        assert_eq!(
            state.apply_key(KeyEvent::CtrlS, &mut cb),
            ComposerOutcome::ScopeCapture {
                kind: ScopeKind::Tasks,
                text: "buy milk".into()
            }
        );
        state.apply_key(KeyEvent::CtrlP, &mut cb);
        assert_eq!(state.scope.as_ref().unwrap().selected, None);
        assert!(!cb.history_loaded);
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::Continue
        );
        assert_eq!(state.scope.as_ref().unwrap().selected, Some(0));
        assert_eq!(state.scope.as_ref().unwrap().filtered_indices.len(), 1_500);
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::ExitScope
        );
    }

    #[test]
    fn scoped_task_keys_set_priorities_move_edit_and_page() {
        let mut state = ComposerState::new("Dec 7".into());
        let mut cb = MockCb::default();
        state.enter_scope(scoped_tasks(30), String::new(), &mut cb);
        for (before, key, after) in [
            (None, KeyEvent::Tab, Some(3)),
            (Some(3), KeyEvent::Tab, Some(2)),
            (Some(2), KeyEvent::Tab, Some(1)),
            (Some(1), KeyEvent::BackTab, Some(2)),
            (Some(2), KeyEvent::BackTab, Some(3)),
            (Some(3), KeyEvent::BackTab, None),
        ] {
            if let ScopeRows::Tasks(rows) = &mut state.scope.as_mut().unwrap().rows {
                rows[0].item.priority = before;
            }
            assert_eq!(
                state.apply_key(key, &mut cb),
                ComposerOutcome::ScopeSetTaskPriority {
                    ref_id: "0".into(),
                    priority: after,
                }
            );
        }
        for (key, delta) in [
            (KeyEvent::ShiftUp, -1),
            (KeyEvent::AltUp, -1),
            (KeyEvent::ShiftDown, 1),
            (KeyEvent::AltDown, 1),
        ] {
            assert_eq!(
                state.apply_key(key, &mut cb),
                ComposerOutcome::ScopeMoveTask {
                    ref_id: "0".into(),
                    delta,
                }
            );
        }
        assert!(matches!(
            state.apply_key(KeyEvent::CtrlE, &mut cb),
            ComposerOutcome::ScopeEditItem(_)
        ));
        assert_eq!(
            state.apply_key(KeyEvent::CtrlT, &mut cb),
            ComposerOutcome::ScopeToggleShowCompleted
        );
        state.set_terminal_height(10);
        state.apply_key(KeyEvent::PageDown, &mut cb);
        let panel = state.scope.as_ref().unwrap();
        assert_eq!((panel.selected, panel.scroll_offset), (Some(4), 1));
        let mut out = Vec::new();
        FrameRenderer::with_color(false)
            .render_with_height(&mut out, &state, 80, 10)
            .unwrap();
        let frame = String::from_utf8(out).unwrap();
        assert_eq!(frame.matches("[ ] task").count(), 4);
        assert!(frame.contains("▸ [ ] task 0004"));
        assert!(frame.contains("5/30"));
        state.apply_key(KeyEvent::PageUp, &mut cb);
        assert_eq!(state.scope.as_ref().unwrap().selected, Some(0));
    }

    #[test]
    fn scoped_drafts_keep_scheduling_and_popup_dismissal() {
        let mut state = ComposerState::new("Dec 7".into());
        let mut cb = MockCb::default();
        state.enter_scope(
            scoped_tasks(2),
            "pick up groceries tomorrow".into(),
            &mut cb,
        );
        let tomorrow = chrono::Local::now().date_naive().succ_opt().unwrap();
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::ScopeCapture {
                kind: ScopeKind::Tasks,
                text: format!("pick up groceries [[{tomorrow}]]"),
            }
        );
        state.enter_scope(scoped_tasks(1), "call home every week".into(), &mut cb);
        assert!(state.task_recurrence.is_some());
        state.enter_scope(scoped_tasks(1), "read [[thin".into(), &mut cb);
        assert!(!state.wiki_items.is_empty());
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::Continue
        );
        assert_eq!(state.buffer, "read [[thin");
        state.apply_key(KeyEvent::Esc, &mut cb);
        assert!(state.buffer.is_empty());
    }

    #[test]
    fn scoped_slash_commands_work_when_keystrokes_are_batched() {
        let mut state = ComposerState::new("Dec 7".into());
        let mut cb = MockCb::default();
        state.enter_scope(scoped_tasks(1), String::new(), &mut cb);
        state.apply_key(KeyEvent::TypeBurst("/links".into()), &mut cb);
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("/links".into())
        );
        state.apply_key(KeyEvent::Paste("/links".into()), &mut cb);
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::ScopeCapture {
                kind: ScopeKind::Tasks,
                text: "/links".into()
            }
        );
    }

    #[test]
    fn scoped_links_open_a_match_or_save_a_url() {
        let url = "https://example.com/reference";
        let panel = ScopePanelState::new(ScopeRows::Links(vec![SavedLink {
            docid: "link-doc".into(),
            source_label: "design notes".into(),
            path: "2026-12-07.md".into(),
            line: 5,
            url: url.into(),
            label: Some("Design reference".into()),
            context: "for Alice".into(),
        }
        .into()]));
        let mut state = ComposerState::new("Dec 7".into());
        let mut cb = MockCb::default();
        state.enter_scope(panel, "ALICE reference".into(), &mut cb);
        assert_eq!(state.scope.as_ref().unwrap().filtered_indices, [0]);
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::ScopeOpenLink(url.into())
        );
        state.apply_key(KeyEvent::Down, &mut cb);
        assert_eq!(
            state.apply_key(KeyEvent::CtrlE, &mut cb),
            ComposerOutcome::ScopeEditItem(ScopeEditTarget::Block("link-doc".into()))
        );
        state.clear_scope_query(&mut cb);
        state.apply_key(
            KeyEvent::Paste("read https://example.com/new".into()),
            &mut cb,
        );
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::ScopeCapture {
                kind: ScopeKind::Links,
                text: "read https://example.com/new".into(),
            }
        );
    }

    #[test]
    fn scoped_notes_open_search_hits_or_capture_the_draft() {
        let mut state = ComposerState::new("Dec 7".into());
        let mut cb = MockCb::default();
        let cached = SearchPopupItem {
            kind: SearchItemKind::Block,
            docid: "recent".into(),
            title: "recent block".into(),
            label: "today".into(),
            preview: "recent block".into(),
        };
        state.enter_scope(
            ScopePanelState::new(ScopeRows::Notes(vec![cached.clone()])),
            String::new(),
            &mut cb,
        );
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::OpenSearchHit(cached)
        );
        state.apply_key(KeyEvent::Paste("thin".into()), &mut cb);
        assert_eq!(state.scope.as_ref().unwrap().selected, None);
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::ScopeCapture {
                kind: ScopeKind::Notes,
                text: "thin".into(),
            }
        );
        state.apply_key(KeyEvent::Down, &mut cb);
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::OpenSearchHit(cb.search_hits[0].clone())
        );
    }

    #[test]
    fn typing_cursor_movement_and_editing() {
        let mut state = ComposerState::new("Dec 3".into());
        let mut cb = MockCb::default();
        for ch in "hello world".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.buffer, "hello world");

        state.apply_key(KeyEvent::WordLeft, &mut cb);
        state.apply_key(KeyEvent::Backspace, &mut cb);
        state.apply_key(KeyEvent::Char('-'), &mut cb);
        assert_eq!(state.buffer, "hello-world");

        state.apply_key(KeyEvent::CtrlA, &mut cb);
        state.apply_key(KeyEvent::CtrlK, &mut cb);
        assert_eq!(state.buffer, "");
    }

    #[test]
    fn omnibar_live_matches_submit_or_open_and_ctrl_s_forces_capture() {
        let mut state = ComposerState::new("Dec 3".into());
        let mut cb = MockCb::default();

        // Capture-first Today mode: plain typing never triggers omnibar live search.
        for ch in "thin".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.live_matches.is_empty());
        assert_eq!(state.selected_match, None);
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("thin".into())
        );

        // Ctrl+S still forces capture directly.
        for ch in "thin".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.apply_key(KeyEvent::CtrlS, &mut cb),
            ComposerOutcome::ForceCapture("thin".into())
        );

        // Explicit `?` search triggers live search and opens the selected hit.
        state.apply_key(KeyEvent::CtrlR, &mut cb);
        for ch in "thin".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.live_matches.len(), 1);
        assert_eq!(state.selected_match, Some(0));
        assert!(matches!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::OpenSearchHit(_)
        ));
    }

    #[test]
    fn multiline_smart_nesting_tab_indent_and_paste() {
        let mut state = ComposerState::new("Dec 3".into());
        let mut cb = MockCb::default();
        for ch in "parent\\".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        state.apply_key(KeyEvent::Enter, &mut cb);
        assert_eq!(state.buffer, "parent\n  - ");

        for ch in "child".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        state.apply_key(KeyEvent::Tab, &mut cb);
        assert_eq!(state.buffer, "parent\n    - child");
        state.apply_key(KeyEvent::BackTab, &mut cb);
        assert_eq!(state.buffer, "parent\n  - child");

        state.apply_key(KeyEvent::Paste("!".into()), &mut cb);
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("parent\n  - child!".into())
        );
    }

    #[test]
    fn wikilink_picker_completes_and_slash_ghost_accepts_on_right() {
        let mut state = ComposerState::new("Dec 3".into());
        let mut cb = MockCb::default();
        for ch in "See [[Thi".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(!state.wiki_items.is_empty());
        assert_eq!(state.wiki_items[0].title, "Thin Core");

        state.apply_key(KeyEvent::Tab, &mut cb);
        assert_eq!(state.buffer, "See [[Thin Core]]");
        assert!(state.wiki_items.is_empty());

        state.clear_buffer();
        for ch in "/se".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.slash_ghost_suffix(), Some("arch"));
        state.apply_key(KeyEvent::Right, &mut cb);
        assert_eq!(state.buffer, "/search");
    }

    #[test]
    fn tag_picker_completes_tags_without_omnibar_and_skips_docid_commands() {
        let mut state = ComposerState::new("Dec 3".into());
        let mut cb = MockCb::default();

        for ch in "Testing #Thi".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.picker_kind, Some(LinkPickerKind::Tag));
        assert!(state.live_matches.is_empty());
        assert_eq!(state.wiki_items[0].title, "Thin Core");

        state.apply_key(KeyEvent::Tab, &mut cb);
        assert_eq!(state.buffer, "Testing #[Thin Core] ");
        assert_eq!(state.picker_kind, None);

        state.clear_buffer();
        for ch in "Tag #Tes".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.picker_kind, Some(LinkPickerKind::Tag));
        assert!(state.live_matches.is_empty());
        assert!(state
            .wiki_items
            .iter()
            .any(|i| i.is_create && i.title == "Tes"));
        state.apply_key(KeyEvent::Enter, &mut cb);
        assert_eq!(state.buffer, "Tag #Tes ");

        state.clear_buffer();
        for ch in "/edit #abc123".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.active_tag_query(), None);
        assert_eq!(state.picker_kind, None);
    }

    #[test]
    fn empty_brackets_task_mention_picker_and_date_suggestions() {
        let mut state = ComposerState::new("Dec 4".into());
        let mut cb = MockCb::default();

        for ch in "[] Testing".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.live_matches.is_empty());

        let mut renderer = FrameRenderer::with_color(false);
        let mut frame_out = Vec::new();
        renderer.render(&mut frame_out, &state, 72).unwrap();
        let frame_str = String::from_utf8(frame_out).unwrap();
        assert!(frame_str.contains("task"));

        // Emails do not trigger mention picker, @name does.
        state.clear_buffer();
        for ch in "mail alice@example".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.active_mention_query(), None);

        state.clear_buffer();
        for ch in "Ping @Thi".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.picker_kind, Some(LinkPickerKind::Mention));
        state.apply_key(KeyEvent::Tab, &mut cb);
        assert_eq!(state.buffer, "Ping @[Thin Core] ");

        state.clear_buffer();
        for ch in "Meet @[Michael Simpson".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.picker_kind, Some(LinkPickerKind::Mention));
        assert!(state
            .wiki_items
            .iter()
            .any(|i| i.is_create && i.title == "Michael Simpson"));
        state.apply_key(KeyEvent::Enter, &mut cb);
        assert_eq!(state.buffer, "Meet @[Michael Simpson] ");

        state.clear_buffer();
        for ch in "Meet @[Michael Chen]".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.active_mention_query(), None);

        state.clear_buffer();
        for ch in "Remind @tom".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.picker_kind, Some(LinkPickerKind::Mention));
        assert_eq!(state.wiki_items[0].kind, Some(NodeKind::Daily));
        state.apply_key(KeyEvent::Tab, &mut cb);
        let tomorrow_iso_at = (chrono::Local::now().date_naive() + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        assert_eq!(state.buffer, format!("Remind [[{tomorrow_iso_at}]] "));

        state.clear_buffer();
        for ch in "Review @Sar".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        state.apply_key(KeyEvent::Enter, &mut cb);
        assert_eq!(state.buffer, "Review @Sar ");

        // [[tom suggests tomorrow ISO date
        state.clear_buffer();
        for ch in "Due [[tom".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.picker_kind, Some(LinkPickerKind::Wikilink));
        let tomorrow_iso = (chrono::Local::now().date_naive() + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        assert_eq!(state.wiki_items[0].title, tomorrow_iso);
    }

    #[test]
    fn todoist_live_task_date_highlights_and_esc_keeps_literal() {
        let mut state = ComposerState::new("Dec 4".into());
        let mut cb = MockCb::default();

        for ch in "[] Review SER plan tomorrow".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_date.is_some());

        let mut renderer = FrameRenderer::with_color(false);
        let mut out = Vec::new();
        renderer.render(&mut out, &state, 80).unwrap();
        let frame = String::from_utf8(out).unwrap();
        assert!(frame.contains("task \u{00b7}"));
        assert!(frame.contains("scheduled "));

        let tomorrow_iso = (chrono::Local::now().date_naive() + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit(format!("[] Review SER plan [[{tomorrow_iso}]]"))
        );

        // Esc keeps date literal for this task without clearing the draft.
        for ch in "[] Keep tomorrow literal".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_date.is_some());
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::Continue
        );
        assert!(state.task_date.is_none());
        assert_eq!(state.buffer, "[] Keep tomorrow literal");
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("[] Keep tomorrow literal".into())
        );
    }

    #[test]
    fn long_paste_skips_omnibar_lookup_and_preserves_full_text() {
        let mut state = ComposerState::new("Dec 4".into());
        let mut cb = MockCb::default();
        let long_line = format!("LONGTOKEN {}", "B".repeat(1800));
        state.apply_key(KeyEvent::Paste(long_line.clone()), &mut cb);
        assert!(state.live_matches.is_empty());
        assert_eq!(state.buffer.len(), long_line.len());
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit(long_line)
        );
    }

    #[test]
    fn history_is_lazy_and_double_esc_triggers_undo() {
        let mut state = ComposerState::new("Dec 3".into());
        let mut cb = MockCb::default();
        for ch in "draft".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(!cb.history_loaded);

        state.apply_key(KeyEvent::Up, &mut cb);
        assert!(cb.history_loaded);
        assert_eq!(state.buffer, "old two");
        state.apply_key(KeyEvent::Down, &mut cb);
        assert_eq!(state.buffer, "draft");

        state.apply_key(KeyEvent::Esc, &mut cb);
        // Without has_undo, empty Esc is a silent no-op.
        assert!(!state.has_undo);
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::Continue
        );
        assert!(state.notice.is_none());

        // With has_undo, double Esc arms and triggers UndoLast.
        state.set_has_undo(true);
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::Continue
        );
        assert!(state.notice.is_some());
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::UndoLast
        );
    }

    #[test]
    fn renderer_outputs_studio_hairlines_and_respects_no_color() {
        let mut state = ComposerState::new("Dec 3".into());
        let mut renderer = FrameRenderer::with_color(false);
        let mut out = Vec::new();
        renderer.render(&mut out, &state, 72).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("\u{2500}\u{2500}"));
        assert!(text.contains("  \u{203a} "));
        assert!(text.contains("today \u{00b7} Dec 3"));
        assert!(!text.contains("\x1b[2m"));

        state.set_mode(ComposerMode::Node {
            title: "Thin Core".into(),
            path: None,
            backlinks: 2,
            unlinked: 1,
        });
        let mut out2 = Vec::new();
        renderer.render(&mut out2, &state, 72).unwrap();
        let text2 = String::from_utf8(out2).unwrap();
        assert!(text2.contains("[[Thin Core]]"));
        assert!(text2.contains("2 backlinks"));
    }

    #[test]
    fn live_done_picker_opens_filters_and_submits_ref_or_allows_direct_index() {
        let mut state = ComposerState::new("Dec 4".into());
        let mut cb = MockCb::default();

        // Completing /do via Tab opens the live /done task picker immediately.
        for ch in "/do".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        state.apply_key(KeyEvent::Tab, &mut cb);
        assert_eq!(state.buffer, "/done ");
        assert_eq!(state.done_items.len(), 2);

        let mut renderer = FrameRenderer::with_color(false);
        let mut frame_buf = Vec::new();
        renderer.render(&mut frame_buf, &state, 80).unwrap();
        let frame = String::from_utf8(frame_buf).unwrap();
        assert!(frame.contains("[ ] Testing task one"));
        assert!(frame.contains("2 open"));

        // Typing filter query narrows items; Down + Enter submits selected #ref.
        for ch in "another".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.done_items.len(), 1);
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("/done #f8e252debf8b4301".into())
        );

        // Typing "/done 1" suppresses the picker and submits directly.
        for ch in "/done 1".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.done_items.is_empty());
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("/done 1".into())
        );
    }

    #[test]
    fn recurrence_preview_paste_guardrails_alt_nav_and_alias_picker_work() {
        let mut state = ComposerState::new("Dec 4".into());
        let mut cb = MockCb::default();

        // Recurrence live preview + Esc literal escape + 80-col width fit
        for ch in "[] Standup every Wednesday at 9am".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_recurrence.is_some());
        let mut renderer = FrameRenderer::with_color(false);
        let mut frame_buf = Vec::new();
        renderer.render(&mut frame_buf, &state, 80).unwrap();
        let frame = String::from_utf8(frame_buf).unwrap();
        assert!(
            frame.contains("every Wednesday at 09:00") && frame.contains("esc keep literal"),
            "expected untruncated 80-col recurrence hint:\n{frame}"
        );
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::Continue
        );
        assert!(state.task_recurrence.is_none());
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("[] Standup every Wednesday at 9am".into())
        );

        // Fresh recurrence auto-appends [[YYYY-MM-DD]] on Enter
        for ch in "[] Standup every Monday at 9am".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        let ComposerOutcome::Submit(submitted) = state.apply_key(KeyEvent::Enter, &mut cb) else {
            panic!("expected submit");
        };
        assert!(submitted.contains("[[20"), "got {submitted}");

        // Multiline slash paste stays literal via ForceCapture with no menu or date mutation
        state.apply_key(
            KeyEvent::Paste("/usr/local/bin\nrun tomorrow".into()),
            &mut cb,
        );
        assert!(state.menu_dismissed);
        assert!(state.task_date.is_none());
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::ForceCapture("/usr/local/bin\nrun tomorrow".into())
        );

        // Alt+Left/Right navigates when prompt is empty, moves by word when non-empty
        assert_eq!(
            state.apply_key(KeyEvent::AltLeft, &mut cb),
            ComposerOutcome::NavBack
        );
        assert_eq!(
            state.apply_key(KeyEvent::AltRight, &mut cb),
            ComposerOutcome::NavForward
        );
        for ch in "hello world".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.apply_key(KeyEvent::AltLeft, &mut cb),
            ComposerOutcome::Continue
        );
        assert_eq!(state.cursor, 6);

        // Alias-matched picker suppresses duplicate "+ Create" row and shows "aka ..."
        let mut alias_cb = MockCb::default();
        alias_cb.nodes.push(NodeSummary {
            norm_key: "ser data conversion plan".into(),
            zettel_id: Some("202612040100".into()),
            title: "SER Data Conversion Plan".into(),
            kind: NodeKind::Zettel,
            path: None,
            aliases: vec!["SER".into()],
            backlink_count: 2,
        });
        let suggestions = build_picker_suggestions(alias_cb.suggest_nodes("SER"), "SER");
        assert!(
            suggestions.iter().all(|s| !s.is_create),
            "should suppress create row for exact alias: {suggestions:?}"
        );
        let plan_cb_nodes = vec![alias_cb.nodes.last().unwrap().clone()];
        let alias_only = build_picker_suggestions(
            plan_cb_nodes,
            "SER", // Note: "SER Data Conversion Plan" contains "SER", test alias-only below:
        );
        assert!(!alias_only.is_empty());
        let nickname_node = vec![NodeSummary {
            norm_key: "michael simpson".into(),
            zettel_id: Some("202612040101".into()),
            title: "Michael Simpson".into(),
            kind: NodeKind::Zettel,
            path: None,
            aliases: vec!["MikeS".into()],
            backlink_count: 1,
        }];
        let nick_suggestions = build_picker_suggestions(nickname_node, "mikes");
        assert_eq!(nick_suggestions.len(), 1);
        assert_eq!(
            nick_suggestions[0].custom_meta.as_deref(),
            Some("aka MikeS \u{00b7} 1 backlinks")
        );
    }

    #[test]
    fn natural_gestures_inline_edit_and_meeting_indent_work_cleanly() {
        for name in ["/tasks", "/links", "/notes", "/done", "/clear"] {
            assert!(SLASH_COMMANDS.iter().any(|command| command.name == name));
        }
        assert!(!SLASH_COMMANDS.iter().any(|command| command.name == "/todo"));
        assert!(MEET_SLASH_COMMANDS.iter().any(|c| c.name == "/connect"));
        assert!(MEET_SLASH_COMMANDS.iter().any(|c| c.name == "/undo"));
        assert!(MEET_SLASH_COMMANDS.iter().any(|c| c.name == "/redo"));

        let mut state = ComposerState::new("Dec 5".into());
        let mut cb = MockCb::default();

        // Slack-style Up on empty buffer opens last entry for edit.
        assert_eq!(
            state.apply_key(KeyEvent::Up, &mut cb),
            ComposerOutcome::EditLast
        );

        // Ctrl+P / Ctrl+N recall command history even from empty buffer.
        state.apply_key(KeyEvent::CtrlP, &mut cb);
        assert_eq!(state.buffer, "old two");
        state.apply_key(KeyEvent::CtrlN, &mut cb);
        assert!(state.buffer.is_empty());

        // Tab / BackTab on empty prompt indent/outdent.
        assert_eq!(
            state.apply_key(KeyEvent::Tab, &mut cb),
            ComposerOutcome::IndentLast
        );
        assert_eq!(
            state.apply_key(KeyEvent::BackTab, &mut cb),
            ComposerOutcome::OutdentFocus
        );

        // Meeting mode empty Enter outdents when indented, and Esc exits meeting.
        state.set_mode(ComposerMode::Meeting {
            title: "Standup".into(),
            section: MeetingSection::Notes,
            date_label: "Dec 5".into(),
            time_label: Some("10:00".into()),
            indent_level: 1,
        });
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::OutdentFocus
        );
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::OutdentFocus
        );

        let mut renderer = FrameRenderer::with_color(false);
        let mut meet_out = Vec::new();
        renderer.render(&mut meet_out, &state, 80).unwrap();
        let meet_frame = String::from_utf8(meet_out).unwrap();
        assert!(meet_frame.contains("    \u{1f4dd} \u{203a} "));

        // Clean inline edit: `/` does not trigger slash palette, live natural date works, NO_COLOR shows "  editing › ".
        state.set_mode(ComposerMode::Today {
            date: "Dec 5".into(),
        });
        state.enter_inline_edit("#1".into(), "[ ] Review plan".into(), true, &mut cb);
        assert!(state.is_inline_editing());
        assert!(state.filtered_commands().is_empty());

        let mut edit_out = Vec::new();
        renderer.render(&mut edit_out, &state, 80).unwrap();
        let edit_frame = String::from_utf8(edit_out).unwrap();
        assert!(edit_frame.contains("  editing \u{203a} "));
        assert!(edit_frame.contains("editing \u{00b7} #1"));

        for ch in " tomorrow".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_date.is_some());
        let expected_iso = (chrono::Local::now().date_naive() + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::CommitEdit(format!("[ ] Review plan [[{expected_iso}]]"))
        );
        assert!(!state.is_inline_editing());

        // Esc cancels inline edit safely.
        state.enter_inline_edit("#1".into(), "/literal".into(), false, &mut cb);
        assert!(state.filtered_commands().is_empty());
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::CancelEdit
        );
        assert!(!state.is_inline_editing());
    }

    #[test]
    fn zoom_exits_on_esc_or_empty_enter_and_clear_and_search_work() {
        assert!(SLASH_COMMANDS.iter().any(|c| c.name == "/clear"));
        assert!(MEET_SLASH_COMMANDS.iter().any(|c| c.name == "/clear"));
        let search_spec = SLASH_COMMANDS.iter().find(|c| c.name == "/search").unwrap();
        assert!(!search_spec.takes_args);

        let mut state = ComposerState::new("Dec 8".into());
        let mut cb = MockCb::default();

        // Newline (Shift+Enter) nests a bullet on line 1.
        for ch in "Meeting notes".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        state.apply_key(KeyEvent::Newline, &mut cb);
        assert_eq!(state.buffer, "Meeting notes\n  - ");
        state.clear_buffer();

        // Zoom exits cleanly on Esc or empty Enter.
        state.set_mode(ComposerMode::Zoom {
            date_label: "2026-12-08".into(),
            path: "2026-12-08.md".into(),
            parent_line: 3,
            parent_preview: "Parent".into(),
        });
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::OutdentFocus
        );
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::OutdentFocus
        );

        let mut renderer = FrameRenderer::with_color(false);
        let mut zoom_out = Vec::new();
        renderer.render(&mut zoom_out, &state, 80).unwrap();
        assert!(String::from_utf8(zoom_out)
            .unwrap()
            .contains("esc / shift+tab exit zoom"));

        // Bare /search activates explicit `?` live search.
        state.set_mode(ComposerMode::Today {
            date: "Dec 8".into(),
        });
        state.open_live_search();
        assert!(state.is_explicit_search());
        assert_eq!(state.buffer, "?");
    }

    #[test]
    fn scope_defer_and_todo_alias_to_tasks_work() {
        let mut state = ComposerState::new("Dec 8".into());
        let mut cb = MockCb::default();

        // Typing /todo highlights /tasks in the slash menu (no duplicate /todo entry).
        for ch in "/todo".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        let cmds = state.filtered_commands();
        assert_eq!(cmds.first().map(|s| s.name), Some("/tasks"));
        state.clear_buffer();

        // Ctrl+R inside tasks mode opens defer prompt, parses date, and restores filter.
        state.enter_scope(scoped_tasks(3), "task".into(), &mut cb);
        state.apply_key(KeyEvent::Down, &mut cb);
        assert_eq!(state.scope.as_ref().unwrap().selected, Some(0));
        assert_eq!(
            state.apply_key(KeyEvent::CtrlR, &mut cb),
            ComposerOutcome::Continue
        );
        assert!(state.is_deferring());
        for ch in "tomorrow".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        let mut defer_out = Vec::new();
        FrameRenderer::with_color(false)
            .render(&mut defer_out, &state, 80)
            .unwrap();
        let defer_frame = String::from_utf8(defer_out).unwrap();
        assert!(defer_frame.contains("  defer › tomorrow"), "{defer_frame}");
        assert!(defer_frame.contains("defer → "), "{defer_frame}");

        let tomorrow = chrono::Local::now().date_naive().succ_opt().unwrap();
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::ScopeDeferTask {
                ref_id: "0".into(),
                date: tomorrow,
            }
        );
        assert!(!state.is_deferring());
        assert_eq!(state.buffer, "task");

        // Esc cancels defer cleanly.
        assert_eq!(
            state.apply_key(KeyEvent::CtrlR, &mut cb),
            ComposerOutcome::Continue
        );
        assert!(state.is_deferring());
        assert_eq!(
            state.apply_key(KeyEvent::Esc, &mut cb),
            ComposerOutcome::Continue
        );
        assert!(!state.is_deferring());
        assert_eq!(state.buffer, "task");
    }

    #[test]
    fn meeting_todo_bracket_expansion_and_trailing_todo_conversion() {
        let mut state = ComposerState::new("Dec 8".into());
        let mut cb = MockCb::default();
        let tomorrow = (chrono::Local::now().date_naive() + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();

        // Normal mode still resolves /todo -> /tasks.
        for ch in "/todo".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.filtered_commands().first().map(|s| s.name),
            Some("/tasks")
        );
        state.clear_buffer();

        // Meeting mode matches /todo and expands bare `/todo` + Tab or Enter to `[ ] `.
        state.set_mode(ComposerMode::Meeting {
            title: "Standup".into(),
            section: MeetingSection::Prep,
            date_label: "Dec 8".into(),
            time_label: None,
            indent_level: 0,
        });
        for ch in "/todo".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.filtered_commands().first().map(|s| s.name),
            Some("/todo")
        );
        assert_eq!(
            state.apply_key(KeyEvent::Tab, &mut cb),
            ComposerOutcome::Continue
        );
        assert_eq!(state.buffer, "[ ] ");
        assert_eq!(state.cursor, 4);

        // Empty `[ ] ` on Enter prompts for text rather than submitting an empty task.
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Continue
        );
        assert!(state.notice.is_some());
        state.clear_buffer();

        for ch in "/todo".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Continue
        );
        assert_eq!(state.buffer, "[ ] ");
        assert_eq!(state.cursor, 4);
        state.clear_buffer();

        // Trailing `/todo` + Enter converts text and resolves natural dates cleanly.
        for ch in "Follow up with Sarah tomorrow /todo".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_date.is_some());
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit(format!("[ ] Follow up with Sarah [[{tomorrow}]]"))
        );

        // Trailing `/todo` + Tab converts inline so the user can keep editing.
        for ch in "Follow up with Sarah /todo".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.apply_key(KeyEvent::Tab, &mut cb),
            ComposerOutcome::Continue
        );
        assert_eq!(state.buffer, "[ ] Follow up with Sarah");
        assert_eq!(state.cursor, state.buffer.len());
        state.clear_buffer();

        // Inline edit (via Up arrow on previous meeting line) + ` tomorrow /todo` + Enter converts it.
        state.enter_inline_edit(
            "meeting line 1".into(),
            "Follow up with Sarah".into(),
            false,
            &mut cb,
        );
        for ch in " tomorrow /todo".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_date.is_some());
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::CommitEdit(format!("[ ] Follow up with Sarah [[{tomorrow}]]"))
        );
    }

    #[test]
    fn meet_picker_supports_existing_recurring_tab_reuse_and_wikilinks() {
        let tomorrow = chrono::Local::now().date_naive().succ_opt().unwrap();
        let past = chrono::Local::now().date_naive() - chrono::Duration::days(7);
        let mut cb = MockCb {
            meetings: vec![
                MeetingSuggestion {
                    kind: MeetingSuggestionKind::Existing {
                        path: "2026-12-09.md".into(),
                        date: tomorrow,
                        meeting_line: 3,
                        section: MeetingSection::Prep,
                    },
                    raw_title: "[[Handler Component]] Product Requirements Discussion".into(),
                    display_title: "[[Handler Component]] Product Requirements Discussion".into(),
                    date_label: "Tomorrow · 10:00".into(),
                    meta: "2 prep".into(),
                },
                MeetingSuggestion {
                    kind: MeetingSuggestionKind::RecurringTitle { last_date: past },
                    raw_title: "[[Standup]]".into(),
                    display_title: "Standup".into(),
                    date_label: "\u{21bb}".into(),
                    meta: "last: Dec 1".into(),
                },
            ],
            ..Default::default()
        };

        let mut state = ComposerState::new("Dec 8".into());
        assert!(state.open_meet_picker(cb.meet_suggestions("")));
        assert_eq!(state.meet_items.len(), 2);

        // Down selects recurring item, Enter submits `/meet [[Standup]]`.
        state.apply_key(KeyEvent::Down, &mut cb);
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("/meet [[Standup]]".into())
        );

        // Typing `/meet hand` filters to existing and Enter returns OpenMeeting.
        for ch in "/meet hand".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.meet_items.len(), 1);
        let mut out_frame = Vec::new();
        FrameRenderer::with_color(false)
            .render(&mut out_frame, &state, 80)
            .unwrap();
        let frame_str = String::from_utf8(out_frame).unwrap();
        assert!(frame_str.contains("Tomorrow · 10:00"));
        assert!(frame_str.contains("Handler Component"));

        // Tab fills `/meet <raw_title> ` and closes the picker so user can append `next wed 10:00`.
        assert_eq!(
            state.apply_key(KeyEvent::Tab, &mut cb),
            ComposerOutcome::Continue
        );
        assert_eq!(
            state.buffer,
            "/meet [[Handler Component]] Product Requirements Discussion "
        );
        assert!(state.meet_items.is_empty());

        // Appending `tomorrow 10:00` suppresses the meet picker and submits directly.
        for ch in "tomorrow 10:00".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.active_meet_query().is_none());
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit(
                "/meet [[Handler Component]] Product Requirements Discussion tomorrow 10:00".into()
            )
        );

        // `/meet [[Thi` keeps wikilink picker priority over meet picker.
        for ch in "/meet [[Thi".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.picker_kind, Some(LinkPickerKind::Wikilink));
        assert!(state.meet_items.is_empty());
        state.clear_buffer();

        // Enter on first match opens existing meeting directly.
        for ch in "/meet hand".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::OpenMeeting {
                path: "2026-12-09.md".into(),
                meeting_line: 3,
                section: MeetingSection::Prep,
            }
        );

        // Trailing `/meet` converts into `/meet ...` on Enter and Tab.
        state.clear_buffer();
        for ch in "Product Requirement Discussion tomorrow 10:00 \u{2013} 13:00 /meet".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit(
                "/meet Product Requirement Discussion tomorrow 10:00 \u{2013} 13:00".into()
            )
        );

        state.clear_buffer();
        for ch in "Standup tomorrow 10:00 - 11:00 /meet".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.apply_key(KeyEvent::Tab, &mut cb),
            ComposerOutcome::Continue
        );
        assert_eq!(state.buffer, "/meet Standup tomorrow 10:00 - 11:00");
    }

    #[test]
    fn ctrl_g_during_inline_edit_preserves_edited_text_and_restores_scope_draft() {
        let mut state = ComposerState::new("Dec 8".into());
        let mut cb = MockCb::default();
        state.enter_scope(scoped_tasks(2), "saved query".into(), &mut cb);
        state.enter_inline_edit("#1".into(), "original".into(), false, &mut cb);
        for ch in " edited".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.apply_key(KeyEvent::CtrlG, &mut cb),
            ComposerOutcome::OpenEditor("original edited".into())
        );
        assert!(!state.is_inline_editing());
        assert_eq!(state.buffer, "saved query");
    }

    #[test]
    fn vt_escape_decoding_ignores_unknown_alt_and_maps_ctrl_bf_and_delete_word_right() {
        use std::cell::RefCell;
        use std::collections::VecDeque;

        fn decode_seq(bytes: &[u8]) -> Vec<KeyEvent> {
            let q = RefCell::new(bytes.iter().copied().collect::<VecDeque<u8>>());
            let mut out = Vec::new();
            while !q.borrow().is_empty() {
                let ev = tty_backend::tty_vt::read_key_event(
                    || {
                        Ok(match q.borrow_mut().pop_front() {
                            Some(b) => tty_backend::tty_vt::ReadByte::Byte(b),
                            None => tty_backend::tty_vt::ReadByte::Eof,
                        })
                    },
                    |_ms| Ok(q.borrow_mut().pop_front()),
                )
                .unwrap();
                if let Some(k) = ev {
                    out.push(k);
                }
            }
            out
        }

        assert_eq!(
            decode_seq(
                b"\x1b[<0;3;5M\x1b[<32;9;5M\x1b[<0;9;6m\x1b[<2;1;1M\x1b[<65;4;4M\x1b[<0;0;1M"
            ),
            vec![
                KeyEvent::MouseDown(2, 4),
                KeyEvent::MouseDrag(8, 4),
                KeyEvent::MouseUp(8, 5),
                KeyEvent::ScrollDown,
            ]
        );
        // Unknown Alt+x and unknown SS3 ESC O P are ignored instead of firing Esc.
        assert_eq!(decode_seq(b"\x1bx\x1bOPa"), vec![KeyEvent::Char('a')]);
        // ESC B, ESC F, ESC d, ESC D, CSI 3;3~, Ctrl+B, Ctrl+F, Ctrl+Z, Ctrl+_.
        assert_eq!(
            decode_seq(b"\x1bB\x1bF\x1bd\x1bD\x1b[3;3~\x02\x06\x1a\x1f"),
            vec![
                KeyEvent::WordLeft,
                KeyEvent::WordRight,
                KeyEvent::DeleteWordRight,
                KeyEvent::DeleteWordRight,
                KeyEvent::DeleteWordRight,
                KeyEvent::Left,
                KeyEvent::Right,
                KeyEvent::CtrlZ,
                KeyEvent::CtrlZ,
            ]
        );
    }

    #[test]
    fn in_buffer_draft_undo_ctrl_z_restores_edits_and_cleared_drafts() {
        let mut state = ComposerState::new("Dec 8".into());
        let mut cb = MockCb::default();

        for ch in "hello world".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        state.apply_key(KeyEvent::CtrlW, &mut cb);
        assert_eq!(state.buffer, "hello ");

        // Ctrl+Z restores before Ctrl+W.
        state.apply_key(KeyEvent::CtrlZ, &mut cb);
        assert_eq!(state.buffer, "hello world");

        // Esc clear can be undone with Ctrl+Z.
        state.apply_key(KeyEvent::Esc, &mut cb);
        assert!(state.buffer.is_empty());
        state.apply_key(KeyEvent::CtrlZ, &mut cb);
        assert_eq!(state.buffer, "hello world");

        // Ctrl+C clear can also be undone with Ctrl+Z.
        state.apply_key(KeyEvent::CtrlC, &mut cb);
        assert!(state.buffer.is_empty());
        state.apply_key(KeyEvent::CtrlZ, &mut cb);
        assert_eq!(state.buffer, "hello world");

        // DeleteWordRight from Home deletes "hello" and can be undone.
        state.apply_key(KeyEvent::Home, &mut cb);
        state.apply_key(KeyEvent::DeleteWordRight, &mut cb);
        assert_eq!(state.buffer, " world");
        state.apply_key(KeyEvent::CtrlZ, &mut cb);
        assert_eq!(state.buffer, "hello world");

        // Submit clears draft_undo.
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("hello world".into())
        );
        state.apply_key(KeyEvent::CtrlZ, &mut cb);
        assert!(state.buffer.is_empty());
    }

    #[test]
    fn exact_width_wrap_and_unicode_display_width_render_cleanly() {
        assert_eq!(char_display_width('a'), 1);
        assert_eq!(char_display_width('\u{0301}'), 0); // combining acute
        assert_eq!(char_display_width('\u{200D}'), 0); // ZWJ
        assert_eq!(char_display_width('\u{FE0F}'), 0); // variation selector
        assert_eq!(char_display_width('\u{1F4DD}'), 2); // 📝
        assert_eq!(char_display_width('中'), 2);
        assert_eq!(display_width("a\u{0301}📝中"), 5);

        let mut state = ComposerState::new("Dec 8".into());
        let mut cb = MockCb::default();
        // Width 32, prompt_cols = 4 -> 28 ASCII chars makes used_cols == 32 (exact width).
        for ch in "abcdefghijklmnopqrstuvwxyz12".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        let mut renderer = FrameRenderer::with_color(false);
        let mut out = Vec::new();
        renderer.render(&mut out, &state, 32).unwrap();
        // Top hairline (1) + 2 rows reserved for wrapped input (2) + bottom hairline (1) + status (1) = 5.
        assert_eq!(renderer.rendered_rows, 5);
        assert_eq!(renderer.cursor_row_from_top, 2);
    }

    #[test]
    fn cursor_motion_refreshes_popups_and_dismissed_date_phrase_is_granular() {
        let mut state = ComposerState::new("Dec 8".into());
        let mut cb = MockCb::default();

        for ch in "See [[Thi]] tomorrow".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.wiki_items.is_empty());
        // Moving cursor back inside `[[Thi]]` opens the wikilink picker.
        state.apply_key(KeyEvent::WordLeft, &mut cb);
        state.apply_key(KeyEvent::Left, &mut cb);
        state.apply_key(KeyEvent::Left, &mut cb);
        state.apply_key(KeyEvent::Left, &mut cb);
        assert_eq!(state.picker_kind, Some(LinkPickerKind::Wikilink));
        assert!(!state.wiki_items.is_empty());

        // Moving back to end closes the wikilink picker.
        state.apply_key(KeyEvent::End, &mut cb);
        assert_eq!(state.picker_kind, None);

        // Granular date dismissal: dismissing "tomorrow" still detects "Friday" typed later.
        state.clear_buffer();
        for ch in "[] review tomorrow".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_date.is_some());
        state.apply_key(KeyEvent::Esc, &mut cb);
        assert!(state.task_date.is_none());

        for ch in " and ship Friday".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_date.is_some());
        let ComposerOutcome::Submit(submitted) = state.apply_key(KeyEvent::Enter, &mut cb) else {
            panic!("expected submit");
        };
        assert!(submitted.starts_with("[] review tomorrow and ship [["));
    }

    #[test]
    fn scope_alt_nav_ctrl_e_and_delete_task_behave_accurately() {
        let mut state = ComposerState::new("Dec 8".into());
        let mut cb = MockCb::default();
        state.enter_scope(scoped_tasks(3), String::new(), &mut cb);

        // Empty Tasks scope: Delete and Ctrl+D emit ScopeDeleteTask for selected row.
        assert_eq!(
            state.apply_key(KeyEvent::Delete, &mut cb),
            ComposerOutcome::ScopeDeleteTask { ref_id: "0".into() }
        );
        assert_eq!(
            state.apply_key(KeyEvent::CtrlD, &mut cb),
            ComposerOutcome::ScopeDeleteTask { ref_id: "0".into() }
        );

        // Non-empty Scope buffer: Alt+Left/Right move by word, not NavBack/NavForward.
        for ch in "task 0001".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.apply_key(KeyEvent::AltLeft, &mut cb),
            ComposerOutcome::Continue
        );
        assert_eq!(state.cursor, 5);

        // Select row 0 while cursor is in middle of buffer: first Ctrl+E moves cursor to EOL, second edits.
        state.apply_key(KeyEvent::Down, &mut cb);
        assert_eq!(
            state.apply_key(KeyEvent::CtrlE, &mut cb),
            ComposerOutcome::Continue
        );
        assert_eq!(state.cursor, state.buffer.len());
        assert!(matches!(
            state.apply_key(KeyEvent::CtrlE, &mut cb),
            ComposerOutcome::ScopeEditItem(_)
        ));
    }

    #[test]
    fn insert_newline_smart_skips_empty_and_fenced_code_blocks() {
        let mut state = ComposerState::new("Dec 8".into());
        let mut cb = MockCb::default();

        // Empty line 0 -> plain newline, not "\n  - ".
        state.apply_key(KeyEvent::Newline, &mut cb);
        assert_eq!(state.buffer, "\n");
        state.clear_buffer();

        // Line 0 starting with ``` -> plain newline.
        for ch in "```rust".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        state.apply_key(KeyEvent::Newline, &mut cb);
        assert_eq!(state.buffer, "```rust\n");
        state.clear_buffer();

        // Single-line slash paste triggers ForceCapture, and typing clears pasted_literal.
        state.apply_key(KeyEvent::Paste("/usr/local/bin".into()), &mut cb);
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::ForceCapture("/usr/local/bin".into())
        );

        state.apply_key(KeyEvent::Paste("/tod".into()), &mut cb);
        state.apply_key(KeyEvent::Char('o'), &mut cb);
        assert!(!state.pasted_literal);
    }

    #[test]
    fn returning_from_node_and_picker_recognizes_natural_dates_on_notes_and_tasks() {
        let mut state = ComposerState::new("Dec 10".into());
        let mut cb = MockCb::default();

        // Simulate being on a nested node with an active wikilink picker, then returning to Today.
        state.set_mode(ComposerMode::Node {
            title: "Nested".into(),
            path: None,
            backlinks: 1,
            unlinked: 0,
        });
        for ch in "[[Thi".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.picker_kind, Some(LinkPickerKind::Wikilink));
        assert!(!state.wiki_items.is_empty());

        state.set_mode(ComposerMode::Today {
            date: "Dec 10".into(),
        });
        state.clear_buffer();
        assert_eq!(state.picker_kind, None);
        assert!(state.wiki_items.is_empty());

        // Plain note recognizes natural date (`next week`) and renders `date · ...`.
        for ch in "deploy release next week".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_date.is_some());
        let mut renderer = FrameRenderer::with_color(false);
        let mut frame_buf = Vec::new();
        renderer.render(&mut frame_buf, &state, 80).unwrap();
        let frame = String::from_utf8(frame_buf).unwrap();
        assert!(frame.contains("date \u{00b7}"), "{frame}");

        let ComposerOutcome::Submit(note_submitted) = state.apply_key(KeyEvent::Enter, &mut cb)
        else {
            panic!("expected submit");
        };
        assert!(
            note_submitted.contains("deploy release [["),
            "{note_submitted}"
        );

        // Esc keeps plain-note date literal.
        for ch in "review today".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_date.is_some());
        state.apply_key(KeyEvent::Esc, &mut cb);
        assert!(state.task_date.is_none());
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("review today".into())
        );

        // Trailing `/meet` does NOT mangle `tomorrow`.
        for ch in "standup tomorrow 10:00 /meet".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_date.is_none());
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("/meet standup tomorrow 10:00".into())
        );

        // Non-Tasks scope (Notes) does not rewrite dates in filter text.
        state.enter_scope(
            ScopePanelState::new(ScopeRows::Notes(Vec::new())),
            String::new(),
            &mut cb,
        );
        for ch in "next week".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.task_date.is_none());
    }

    #[test]
    fn page_slash_command_opens_live_picker_filters_completes_and_submits() {
        let mut state = ComposerState::new("Dec 10".into());
        let mut cb = MockCb::default();

        assert!(state.open_page_picker(&mut cb));
        assert_eq!(state.buffer, "/page ");
        assert_eq!(state.picker_kind, Some(LinkPickerKind::Page));
        assert!(!state.wiki_items.is_empty());

        for ch in "thi".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.wiki_items[0].title, "Thin Core");

        assert_eq!(
            state.apply_key(KeyEvent::Tab, &mut cb),
            ComposerOutcome::Continue
        );
        assert_eq!(state.buffer, "/page Thin Core");

        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Submit("/page Thin Core".into())
        );
    }

    #[test]
    fn notebooks_dashboard_filters_renders_and_switches_or_creates() {
        let mut state = ComposerState::new("Dec 10".into());
        let mut cb = MockCb::default();
        let mut panel = ScopePanelState::new(ScopeRows::Notebooks(vec![
            ScopeNotebookItem::new(
                "active".into(),
                "/tmp/blink/notebooks/active".into(),
                true,
                false,
                4,
            ),
            ScopeNotebookItem::new(
                "work".into(),
                "/tmp/blink/notebooks/work".into(),
                false,
                true,
                2,
            ),
        ]));
        panel.dashboard_info = Some(NotebookDashboardInfo {
            home_path: "/tmp/blink".into(),
            home_source: "env".into(),
            active_notebook: "active".into(),
            cache_dir: "/tmp/cache/active".into(),
            total_notebooks: 2,
            indexed_docs: 9,
        });

        state.enter_scope(panel, String::new(), &mut cb);
        let mut renderer = FrameRenderer::with_color(false);
        let mut buf = Vec::new();
        renderer.render(&mut buf, &state, 90).unwrap();
        let frame = String::from_utf8(buf).unwrap();
        assert!(frame.contains("home: /tmp/blink (env)"), "{frame}");
        assert!(frame.contains("2 notebooks"), "{frame}");
        assert!(frame.contains("● active"), "{frame}");
        assert!(frame.contains("work [reg]"), "{frame}");

        // Filter to `work` and press Enter to switch cleanly, clearing the filter buffer.
        for ch in "work".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::SwitchNotebook("work".into())
        );
        assert!(state.buffer.is_empty(), "buffer leaked: {:?}", state.buffer);
        assert_eq!(state.cursor, 0);

        // Non-empty non-matching valid notebook name allows creating & switching, and clears buffer.
        state.clear_scope_query(&mut cb);
        for ch in "project/demo".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert!(state.scope.as_ref().unwrap().filtered_indices.is_empty());
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::SwitchNotebook("project/demo".into())
        );
        assert!(state.buffer.is_empty(), "buffer leaked: {:?}", state.buffer);

        // Tasks scope rejects empty `[ ]` / `[]` capture cleanly, and popup_open blocks Ctrl+S/Ctrl+R scope shortcuts.
        state.enter_scope(scoped_tasks(2), String::new(), &mut cb);
        for ch in "[ ]".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(
            state.apply_key(KeyEvent::Enter, &mut cb),
            ComposerOutcome::Continue
        );
        assert!(state.notice.is_some());
        state.clear_scope_query(&mut cb);
        for ch in "/page Thi".chars() {
            state.apply_key(KeyEvent::Char(ch), &mut cb);
        }
        assert_eq!(state.picker_kind, Some(LinkPickerKind::Page));
        assert_eq!(
            state.apply_key(KeyEvent::CtrlR, &mut cb),
            ComposerOutcome::Continue
        );
        assert!(!state.is_deferring());

        // Non-default active notebook displays badge in status bar.
        state.set_mode(ComposerMode::Today {
            date: "Dec 10".into(),
        });
        state.set_active_notebook("work".into());
        let mut buf2 = Vec::new();
        renderer.render(&mut buf2, &state, 80).unwrap();
        let frame2 = String::from_utf8(buf2).unwrap();
        assert!(frame2.contains("nb: work"), "{frame2}");
    }

    #[test]
    fn scope_state_machine_fuzzer_enforces_filter_isolation_and_clean_exit() {
        struct SimpleRng(u64);
        impl SimpleRng {
            fn next(&mut self) -> usize {
                let mut x = self.0.max(1);
                x ^= x >> 12;
                x ^= x << 25;
                x ^= x >> 27;
                self.0 = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
                self.0 as usize
            }
            fn gen(&mut self, upper: usize) -> usize {
                self.next() % upper
            }
        }

        let mut rng = SimpleRng(0x5C09_2026_1210_7777);
        let words = [
            "next week",
            "tomorrow",
            "https://example.com",
            "work",
            "project/demo",
            "invalid..name",
            "/today",
            "[[Thi",
        ];
        let nav_keys = [
            KeyEvent::Up,
            KeyEvent::Down,
            KeyEvent::CtrlP,
            KeyEvent::CtrlN,
            KeyEvent::PageUp,
            KeyEvent::PageDown,
            KeyEvent::Tab,
            KeyEvent::BackTab,
            KeyEvent::CtrlS,
            KeyEvent::Esc,
            KeyEvent::Enter,
        ];

        for case_idx in 0..40 {
            let mut state = ComposerState::new("Dec 10".into());
            let mut cb = MockCb::default();
            for step in 0..25 {
                let scope_choice = rng.gen(4);
                let panel = match scope_choice {
                    0 => scoped_tasks(3),
                    1 => ScopePanelState::new(ScopeRows::Links(vec![scope::ScopeLinkItem::from(
                        crate::adapters::graph::SavedLink {
                            url: "https://example.com/a".into(),
                            label: Some("Spec".into()),
                            context: "read".into(),
                            source_label: "2026-12-10".into(),
                            path: PathBuf::from("2026-12-10.md"),
                            line: 1,
                            docid: "aa1122".into(),
                        },
                    )])),
                    2 => ScopePanelState::new(ScopeRows::Notes(cb.live_search("Thin"))),
                    _ => {
                        let mut p = ScopePanelState::new(ScopeRows::Notebooks(vec![
                            ScopeNotebookItem::new(
                                "active".into(),
                                "/tmp/nb/active".into(),
                                true,
                                false,
                                2,
                            ),
                            ScopeNotebookItem::new(
                                "work".into(),
                                "/tmp/nb/work".into(),
                                false,
                                true,
                                1,
                            ),
                        ]));
                        p.dashboard_info = Some(NotebookDashboardInfo {
                            home_path: "/tmp/nb".into(),
                            home_source: "env".into(),
                            active_notebook: "active".into(),
                            cache_dir: "/tmp/cache".into(),
                            total_notebooks: 2,
                            indexed_docs: 3,
                        });
                        p
                    }
                };
                state.enter_scope(panel, String::new(), &mut cb);

                for _ in 0..8 {
                    if rng.gen(2) == 0 {
                        let word = words[rng.gen(words.len())];
                        for ch in word.chars() {
                            let _ = state.apply_key(KeyEvent::Char(ch), &mut cb);
                        }
                    } else {
                        let k = nav_keys[rng.gen(nav_keys.len())].clone();
                        let outcome = state.apply_key(k, &mut cb);
                        if let Some(sc) = state.scope.as_ref() {
                            if sc.kind() == ScopeKind::Notebooks {
                                assert!(
                                    !matches!(outcome, ComposerOutcome::ScopeCapture { .. }),
                                    "case {case_idx} step {step}: Notebooks scope must never emit ScopeCapture"
                                );
                            }
                        }
                    }

                    if !state.is_inline_editing() {
                        if let Some(sc) = state.scope.as_ref() {
                            if sc.kind() != ScopeKind::Tasks {
                                assert!(
                                    state.task_date.is_none(),
                                    "case {case_idx} step {step}: non-Tasks scope leaked task_date in {:?}",
                                    sc.kind()
                                );
                            }
                        }
                    }
                    let mut renderer = FrameRenderer::with_color(false);
                    let mut frame = Vec::new();
                    renderer
                        .render_with_height(&mut frame, &state, 80, 20)
                        .unwrap();
                    assert!(std::str::from_utf8(&frame).is_ok());
                }

                // Clear buffer and press Esc -> non-editing/non-deferring empty scope exits cleanly.
                state.clear_scope_query(&mut cb);
                assert_eq!(
                    state.apply_key(KeyEvent::Esc, &mut cb),
                    ComposerOutcome::ExitScope,
                    "case {case_idx} step {step}: empty scope did not exit on Esc"
                );
            }
        }
    }
}
