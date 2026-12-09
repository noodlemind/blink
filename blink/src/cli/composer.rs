use std::env;
use std::io::{self, Write};
use std::path::PathBuf;

use crate::adapters::checkbox;
use crate::adapters::dates::{self, DetectedDate, DetectedRecurrence};
use crate::adapters::graph::{NodeKind, NodeSummary};
use crate::adapters::meeting::{self, MeetingSection, MeetingSuggestion, MeetingSuggestionKind};

mod scope;
pub use scope::{ScopeEditTarget, ScopeKind, ScopePanelState};
pub(crate) use scope::{ScopeItemId, ScopeRows, ScopeTaskItem};

const MAX_MENU_ITEMS: usize = 6;
const MAX_LIVE_MATCHES: usize = 5;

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
        description: "list pages or open page & backlinks",
        takes_args: false,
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
        name: "/clear",
        usage: "",
        description: "clear screen & scrollback",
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
        description: "clear screen & scrollback",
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
        }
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
        self.task_date = None;
        self.task_recurrence = None;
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

    pub fn is_omnibar_lookup_eligible(&self) -> bool {
        false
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
                    self.push_undo();
                    let chosen =
                        self.wiki_items[self.selected_idx.min(self.wiki_items.len() - 1)].clone();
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

                self.apply_detected_task_date_to_buffer();
                self.apply_trailing_todo_in_buffer();
                self.apply_trailing_meet_in_buffer();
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

        if self.is_deferring() {
            self.live_matches.clear();
            self.selected_match = None;
            self.done_items.clear();
            self.meet_items.clear();
            self.wiki_items.clear();
            self.picker_kind = None;
            self.task_date = None;
            self.task_recurrence = None;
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
            self.task_date = None;
            self.done_items = cb.suggest_open_todos(&query);
            return;
        }
        self.done_items.clear();

        if let Some(query) = self.active_meet_query() {
            self.live_matches.clear();
            self.selected_match = None;
            self.wiki_items.clear();
            self.picker_kind = None;
            self.task_date = None;
            self.task_recurrence = None;
            self.meet_items = cb.meet_suggestions(&query);
            return;
        }
        self.meet_items.clear();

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

        if !self.is_explicit_search()
            && self.picker_kind.is_none()
            && !self.pasted_literal
            && (is_task_buffer(&self.buffer)
                || self.editing_is_task
                || (!self.is_inline_editing()
                    && self
                        .scope
                        .as_ref()
                        .is_some_and(|s| s.kind() == ScopeKind::Tasks)
                    && !self.buffer.trim_start().starts_with('/')))
        {
            let first_line = self.buffer.split('\n').next().unwrap_or("");
            let today = chrono::Local::now().date_naive();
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
                let detected = dates::detect_task_date(first_line, today);
                if let Some(d) = detected {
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
        } else {
            self.task_date = None;
            self.task_recurrence = None;
        }

        self.live_matches.clear();
        self.selected_match = None;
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
            let ch = self.buffer[prev..idx].chars().next().unwrap();
            if ch.is_whitespace() {
                idx = prev;
            } else {
                break;
            }
        }
        while idx > 0 {
            let prev = prev_char_boundary(&self.buffer, idx);
            let ch = self.buffer[prev..idx].chars().next().unwrap();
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
            let ch = self.buffer[idx..next].chars().next().unwrap();
            if ch.is_whitespace() {
                idx = next;
            } else {
                break;
            }
        }
        while idx < self.buffer.len() {
            let next = next_char_boundary(&self.buffer, idx);
            let ch = self.buffer[idx..next].chars().next().unwrap();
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

pub struct FrameRenderer {
    use_color: bool,
    emit_osc133: bool,
    first_render: bool,
    rendered_rows: usize,
    cursor_row_from_top: usize,
}

impl Default for FrameRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameRenderer {
    pub fn new() -> Self {
        Self {
            use_color: env::var_os("NO_COLOR").is_none(),
            emit_osc133: true,
            first_render: true,
            rendered_rows: 0,
            cursor_row_from_top: 0,
        }
    }

    pub fn with_color(use_color: bool) -> Self {
        Self {
            use_color,
            emit_osc133: false,
            first_render: false,
            rendered_rows: 0,
            cursor_row_from_top: 0,
        }
    }

    pub fn clear<W: Write>(&mut self, writer: &mut W) -> io::Result<()> {
        if self.rendered_rows == 0 {
            return Ok(());
        }
        if self.cursor_row_from_top > 0 {
            write!(writer, "\x1b[{}A", self.cursor_row_from_top)?;
        }
        write!(writer, "\r\x1b[J")?;
        writer.flush()?;
        self.rendered_rows = 0;
        self.cursor_row_from_top = 0;
        Ok(())
    }

    pub fn render<W: Write>(
        &mut self,
        writer: &mut W,
        state: &ComposerState,
        cols: usize,
    ) -> io::Result<()> {
        self.render_with_height(writer, state, cols, 24)
    }

    pub fn render_with_height<W: Write>(
        &mut self,
        writer: &mut W,
        state: &ComposerState,
        cols: usize,
        term_rows: usize,
    ) -> io::Result<()> {
        let width = if state.scope.is_some() {
            cols.max(12)
        } else {
            cols.max(32)
        };
        let mut frame = String::with_capacity(768);
        frame.push_str("\x1b[?2026h");

        if self.rendered_rows > 0 {
            if self.cursor_row_from_top > 0 {
                frame.push_str(&format!("\x1b[{}A", self.cursor_row_from_top));
            }
            frame.push('\r');
        } else {
            if self.first_render {
                frame.push('\n');
                self.first_render = false;
            }
            if self.emit_osc133 {
                frame.push_str("\x1b]133;A\x07");
            }
        }

        let (dim, bold, cyan, green, yellow, rev, reset) = if self.use_color {
            (
                "\x1b[2m", "\x1b[1m", "\x1b[36m", "\x1b[32m", "\x1b[33m", "\x1b[7m", "\x1b[0m",
            )
        } else {
            ("", "", "", "", "", "", "")
        };

        let explicit_search = state.is_explicit_search();
        let trimmed = state.buffer.trim_start();
        let is_task = !explicit_search && is_task_prefix(trimmed);
        let is_force_capture = !explicit_search && trimmed.starts_with("++");
        let is_cmd = !explicit_search && trimmed.starts_with('/') && !trimmed.starts_with("//");
        let done_open = !explicit_search && !state.menu_dismissed && !state.done_items.is_empty();
        let meet_open =
            !explicit_search && !done_open && !state.menu_dismissed && !state.meet_items.is_empty();
        let picker_open = !explicit_search
            && !done_open
            && !meet_open
            && !state.menu_dismissed
            && state.picker_kind.is_some()
            && !state.wiki_items.is_empty();
        let slash_commands = if !explicit_search && !done_open && !meet_open && !picker_open {
            state.filtered_commands()
        } else {
            Vec::new()
        };
        let slash_open = !slash_commands.is_empty();
        let defer_date = if state.is_deferring() {
            let today = chrono::Local::now().date_naive();
            dates::parse_date_expr(&state.buffer, today)
        } else {
            None
        };
        let matches_visible = !done_open
            && !meet_open
            && !picker_open
            && !slash_open
            && !state.live_matches.is_empty()
            && !state.menu_dismissed;
        let scope = state.scope.as_ref().filter(|_| !state.is_inline_editing());

        let glyph_color = if state.is_inline_editing() || state.is_deferring() {
            yellow
        } else if is_task || is_force_capture {
            green
        } else if matches!(
            state.mode,
            ComposerMode::Zoom { .. } | ComposerMode::Meeting { .. }
        ) {
            yellow
        } else {
            cyan
        };

        let rule: String = "\u{2500}".repeat(width);
        // Row 0: top hairline
        frame.push_str(dim);
        frame.push_str(&rule);
        frame.push_str(reset);
        frame.push('\n');

        let prompt_glyph = if state.is_inline_editing() {
            "  editing \u{203a} ".to_string()
        } else if state.is_deferring() {
            "  defer \u{203a} ".to_string()
        } else if explicit_search {
            "  ? ".to_string()
        } else if let ComposerMode::Meeting { indent_level, .. } = &state.mode {
            let indent = "  ".repeat(*indent_level);
            format!("  {indent}\u{1f4dd} \u{203a} ")
        } else if let Some(scope) = scope {
            let name = scope.kind().label();
            format!("  {name} › ")
        } else {
            "  \u{203a} ".to_string()
        };
        let prompt_cols = display_width(&prompt_glyph);
        let cont_spaces = " ".repeat(prompt_cols);

        let right_tag = if state.is_inline_editing() {
            if let Some(r) = &state.task_recurrence {
                format!("edit \u{00b7} {}", r.short_label)
            } else if let Some(d) = &state.task_date {
                format!("edit \u{00b7} {}", d.short_label)
            } else {
                "edit".to_string()
            }
        } else if state.is_deferring() {
            defer_date
                .map(|d| d.format("%b %-d").to_string())
                .unwrap_or_else(|| "defer".to_string())
        } else if let Some(r) = &state.task_recurrence {
            format!("task \u{00b7} {}", r.short_label)
        } else if let Some(d) = &state.task_date {
            format!("task \u{00b7} {}", d.short_label)
        } else if done_open {
            "done".to_string()
        } else if meet_open {
            "meet".to_string()
        } else if is_task {
            "task".to_string()
        } else if is_force_capture {
            "capture".to_string()
        } else if is_cmd {
            "cmd".to_string()
        } else if let Some(scope) = scope {
            if let Some(index) = scope.selected {
                format!("{}/{}", index + 1, scope.filtered_indices.len())
            } else {
                scope.submit_hint(&state.buffer).to_string()
            }
        } else if matches_visible {
            let n = state.live_matches.len();
            if n == 1 {
                "1 match".to_string()
            } else {
                format!("{n} matches")
            }
        } else {
            match &state.mode {
                ComposerMode::Zoom { .. } => "zoom".to_string(),
                ComposerMode::Node { .. } => "node".to_string(),
                ComposerMode::Meeting { section, .. } => section.label().to_string(),
                ComposerMode::Day { .. } => "day".to_string(),
                ComposerMode::Today { .. } => String::new(),
                ComposerMode::Scope { .. } => String::new(),
            }
        };

        let lines: Vec<&str> = if state.buffer.is_empty() {
            vec![""]
        } else {
            state.buffer.split('\n').collect()
        };
        let (start_line, end_line) = if state.scope.is_some() {
            let caret_line = state.buffer[..state.cursor]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count();
            let draft_rows = term_rows.saturating_sub(4).max(1);
            let start = (caret_line + 1).saturating_sub(draft_rows);
            (start, (start + draft_rows).min(lines.len()))
        } else {
            (0, lines.len())
        };

        let mut total_rows = 1usize; // top hairline
        let mut target_cursor_row = 1usize;
        let mut target_cursor_col = prompt_cols;
        let mut offset = lines[..start_line]
            .iter()
            .map(|line| line.len() + 1)
            .sum::<usize>();

        for (idx, line) in lines[start_line..end_line].iter().enumerate() {
            if idx == 0 {
                frame.push_str(bold);
                frame.push_str(glyph_color);
                frame.push_str(&prompt_glyph);
                frame.push_str(reset);
            } else {
                frame.push_str(&cont_spaces);
            }

            let line_start_offset = offset;
            let line_end_offset = offset + line.len();
            let cursor_in_line = (line_start_offset..=line_end_offset).contains(&state.cursor);
            let (visible_text, hidden_bytes) = if state.scope.is_some() {
                let capacity = width.saturating_sub(prompt_cols + 1);
                let before_cursor = state
                    .cursor
                    .saturating_sub(line_start_offset)
                    .min(line.len());
                let start_byte = if cursor_in_line {
                    let before = &line[..before_cursor];
                    let mut w = display_width(before);
                    let mut sb = before_cursor;
                    for (idx, ch) in before.char_indices() {
                        if w <= capacity && (idx == 0 || char_display_width(ch) > 0) {
                            sb = idx;
                            break;
                        }
                        w = w.saturating_sub(char_display_width(ch));
                        sb = idx + ch.len_utf8();
                    }
                    sb
                } else {
                    0
                };
                let (clipped, _) = clip_to_display_width(&line[start_byte..], capacity);
                (clipped, start_byte)
            } else if idx == 0 && explicit_search {
                (line.strip_prefix('?').unwrap_or(line), 0)
            } else {
                (*line, 0)
            };
            if idx == 0 && start_line == 0 && hidden_bytes == 0 && !explicit_search {
                let highlight_span = state
                    .task_recurrence
                    .as_ref()
                    .map(|r| (r.start, r.end))
                    .or_else(|| state.task_date.as_ref().map(|d| (d.start, d.end)));
                if let Some((h_start, h_end)) = highlight_span {
                    if h_end <= visible_text.len() && self.use_color {
                        frame.push_str(&visible_text[..h_start]);
                        frame.push_str(cyan);
                        frame.push_str("\x1b[4m");
                        frame.push_str(&visible_text[h_start..h_end]);
                        frame.push_str(reset);
                        frame.push_str(&visible_text[h_end..]);
                    } else {
                        frame.push_str(visible_text);
                    }
                } else {
                    frame.push_str(visible_text);
                }
            } else {
                frame.push_str(visible_text);
            }

            let visible_cols = display_width(visible_text);
            let mut ghost_len = 0usize;
            if idx == 0 && !explicit_search && visible_text.len() == line.len() {
                let ghost_suffix = if state.cursor == state.buffer.len() && state.buffer.len() >= 2
                {
                    slash_commands
                        .first()
                        .and_then(|first| first.name.strip_prefix(&state.buffer))
                } else {
                    None
                };
                if let Some(ghost) = ghost_suffix {
                    let ghost_cols = display_width(ghost);
                    if state.scope.is_none() || prompt_cols + visible_cols + ghost_cols < width {
                        ghost_len = ghost_cols;
                        frame.push_str(dim);
                        frame.push_str(ghost);
                        frame.push_str(reset);
                    }
                }
            }

            if cursor_in_line {
                let raw_rel = &state.buffer[line_start_offset + hidden_bytes..state.cursor];
                let rel_cols = if idx == 0 && explicit_search {
                    display_width(raw_rel.strip_prefix('?').unwrap_or(raw_rel))
                } else {
                    display_width(raw_rel)
                };
                let abs_col = prompt_cols + rel_cols;
                target_cursor_row = total_rows + (abs_col / width);
                target_cursor_col = abs_col % width;
            }

            let used_cols = prompt_cols + visible_cols + ghost_len;
            let tag_cols = display_width(&right_tag);
            let mut row_filled_width = used_cols > 0 && used_cols.is_multiple_of(width);
            if idx == 0 && !right_tag.is_empty() && used_cols + tag_cols + 3 <= width {
                let pad = width - used_cols - tag_cols - 2;
                frame.push_str(&" ".repeat(pad));
                frame.push_str(dim);
                frame.push_str(&right_tag);
                frame.push_str(reset);
                row_filled_width = false;
            }

            let extra_wrap_row = used_cols > 0 && used_cols.is_multiple_of(width);
            let visual_rows = (used_cols / width) + 1;
            total_rows += visual_rows;
            if !row_filled_width {
                frame.push_str("\x1b[K");
            }
            if extra_wrap_row {
                frame.push('\n');
                frame.push_str("\x1b[K");
            }
            frame.push('\n');

            offset = line_end_offset + 1;
        }

        // Bottom hairline
        frame.push_str(dim);
        frame.push_str(&rule);
        frame.push_str(reset);
        total_rows += 1;

        // Quiet 1-line status bar beneath bottom hairline
        let (left_status, right_hint) = if let Some(notice) = &state.notice {
            (notice.clone(), String::new())
        } else if done_open {
            (
                "\u{2191}\u{2193} select \u{00b7} \u{21b5} complete \u{00b7} esc cancel".into(),
                format!("{} open", state.done_items.len()),
            )
        } else if meet_open {
            (
                "\u{21b5} open \u{00b7} tab reuse title \u{00b7} esc dismiss".into(),
                format!("{} meetings", state.meet_items.len()),
            )
        } else if picker_open {
            let hint = match state.picker_kind {
                Some(LinkPickerKind::Tag) => "#tag".into(),
                Some(LinkPickerKind::Mention) => "@person".into(),
                _ => "[[page]]".into(),
            };
            (
                "\u{2191}\u{2193} select \u{00b7} \u{21b5}/tab insert \u{00b7} esc dismiss".into(),
                hint,
            )
        } else if matches_visible {
            if explicit_search {
                (
                    "\u{2191}\u{2193} select \u{00b7} \u{21b5} open \u{00b7} ^e edit".into(),
                    "esc back".into(),
                )
            } else {
                (
                    "\u{21b5} recall \u{00b7} \u{2191}\u{2193} open \u{00b7} ++ capture".into(),
                    "^s save".into(),
                )
            }
        } else if let Some(r) = &state.task_recurrence {
            (
                format!(
                    "\u{21bb} {} \u{00b7} next {} \u{00b7} esc keep literal",
                    r.canonical_phrase,
                    r.first_date.format("%b %-d")
                ),
                "shift+\u{21b5} nest".into(),
            )
        } else if let Some(d) = &state.task_date {
            (
                format!(
                    "scheduled {} ({}) \u{00b7} esc keep literal",
                    d.full_label, d.iso
                ),
                "shift+\u{21b5} nest".into(),
            )
        } else if let Some(label) = &state.editing_label {
            (
                format!("editing \u{00b7} {label}"),
                "enter save \u{00b7} esc cancel".into(),
            )
        } else if let Some((_, label)) = &state.deferring {
            if let Some(d) = defer_date {
                (
                    format!(
                        "defer \u{2192} {} ({})",
                        d.format("%a, %b %-d"),
                        d.format("%Y-%m-%d")
                    ),
                    "enter save \u{00b7} esc cancel".into(),
                )
            } else {
                (
                    format!("defer \u{00b7} {label} \u{00b7} tomorrow, fri, next week, +3d"),
                    "esc cancel".into(),
                )
            }
        } else if let Some(scope) = scope {
            scope.status(&state.buffer)
        } else {
            match &state.mode {
                ComposerMode::Today { date } if state.buffer.is_empty() => (
                    format!("today \u{00b7} {date}"),
                    "/ commands \u{00b7} \u{2191} edit \u{00b7} tab nest".into(),
                ),
                ComposerMode::Today { date } => (
                    format!("today \u{00b7} {date}"),
                    "shift+\u{21b5} nest \u{00b7} ^c clear".into(),
                ),
                ComposerMode::Zoom {
                    date_label,
                    parent_preview,
                    ..
                } => {
                    let (short, _) =
                        clip_to_display_width(parent_preview, width.saturating_sub(44));
                    (
                        format!("zoom \u{00b7} {date_label} \u{203a} {short}"),
                        "esc / shift+tab exit zoom".into(),
                    )
                }
                ComposerMode::Node {
                    title,
                    backlinks,
                    unlinked,
                    ..
                } => (
                    format!(
                        "[[{title}]] \u{00b7} {backlinks} backlinks \u{00b7} {unlinked} unlinked"
                    ),
                    "\u{2191} edit \u{00b7} tab nest \u{00b7} /today".into(),
                ),
                ComposerMode::Day { iso_date, label } => (
                    format!("day \u{00b7} {label} ({iso_date})"),
                    "\u{2191} edit \u{00b7} /today".into(),
                ),
                ComposerMode::Meeting {
                    title,
                    section,
                    date_label,
                    time_label,
                    ..
                } => {
                    let when = match time_label {
                        Some(t) => format!("{date_label} {t}"),
                        None => date_label.clone(),
                    };
                    let right = match section {
                        MeetingSection::Prep => "/notes live \u{00b7} tab nest \u{00b7} esc exit",
                        MeetingSection::Notes => "/prep \u{00b7} tab nest \u{00b7} esc exit",
                    };
                    (
                        format!("{} \u{00b7} {title} \u{00b7} {when}", section.label()),
                        right.into(),
                    )
                }
                ComposerMode::Scope { .. } => (String::new(), String::new()),
            }
        };

        frame.push('\n');
        let right_cols = display_width(&right_hint);
        let max_left = width.saturating_sub(right_cols + 6);
        let (clipped_left, left_cols) = clip_to_display_width(&left_status, max_left);
        frame.push_str("  ");
        frame.push_str(dim);
        frame.push_str(clipped_left);
        let mut status_cols = 2 + left_cols;
        if !right_hint.is_empty() && 2 + left_cols + right_cols + 4 <= width {
            let pad = width - 2 - left_cols - right_cols - 2;
            frame.push_str(&" ".repeat(pad));
            frame.push_str(&right_hint);
            status_cols = width - 2;
        }
        frame.push_str(reset);
        if status_cols < width {
            frame.push_str("\x1b[K");
        }
        total_rows += 1;

        let available_rows = if state.scope.is_some() {
            term_rows.saturating_sub(total_rows)
        } else {
            usize::MAX
        };
        // Live match / autocomplete rows below status bar (when active)
        if done_open {
            let (selected, window_start, window_end) =
                menu_window(state.done_items.len(), state.selected_idx);
            for (i, item) in state.done_items[window_start..window_end]
                .iter()
                .enumerate()
                .take(available_rows)
            {
                let is_sel = (window_start + i) == selected;
                frame.push('\n');
                let row_text = if item.date_label.is_empty() {
                    format!("  [ ] {}", item.text)
                } else {
                    format!("  [ ] {}   {}", item.text, item.date_label)
                };
                append_menu_row(&mut frame, &row_text, width, is_sel, dim, cyan, rev, reset);
                total_rows += 1;
            }
        } else if meet_open {
            let (selected, window_start, window_end) =
                menu_window(state.meet_items.len(), state.selected_idx);
            for (i, item) in state.meet_items[window_start..window_end]
                .iter()
                .enumerate()
                .take(available_rows)
            {
                let is_sel = (window_start + i) == selected;
                frame.push('\n');
                let row_text = if item.meta.is_empty() {
                    format!("  {}   {}", item.date_label, item.display_title)
                } else {
                    format!(
                        "  {}   {}   ({})",
                        item.date_label, item.display_title, item.meta
                    )
                };
                append_menu_row(&mut frame, &row_text, width, is_sel, dim, cyan, rev, reset);
                total_rows += 1;
            }
        } else if picker_open {
            let total_matches = state.wiki_items.len();
            let selected = state.selected_idx.min(total_matches - 1);
            let window_start = if selected >= MAX_MENU_ITEMS {
                selected - MAX_MENU_ITEMS + 1
            } else {
                0
            };
            let window_end = (window_start + MAX_MENU_ITEMS).min(total_matches);
            for (i, item) in state.wiki_items[window_start..window_end]
                .iter()
                .enumerate()
                .take(available_rows)
            {
                let is_sel = (window_start + i) == selected;
                frame.push('\n');
                let meta = if let Some(custom) = &item.custom_meta {
                    custom.clone()
                } else if item.is_create {
                    match state.picker_kind {
                        Some(LinkPickerKind::Mention) => "new person".to_string(),
                        _ => "new page".to_string(),
                    }
                } else {
                    let kind_label = match item.kind {
                        Some(NodeKind::Zettel) => "zettel",
                        Some(NodeKind::Daily) => "daily",
                        _ => "page",
                    };
                    format!("{kind_label} \u{00b7} {} backlinks", item.backlink_count)
                };
                let prefix = if item.is_create { "+ " } else { "" };
                let token = match state.picker_kind {
                    Some(LinkPickerKind::Tag) => {
                        if item.title.chars().any(char::is_whitespace) {
                            format!("#[{}]", item.title)
                        } else {
                            format!("#{}", item.title)
                        }
                    }
                    Some(LinkPickerKind::Mention) => {
                        if item.kind == Some(NodeKind::Daily) {
                            format!("[[{}]]", item.title)
                        } else if item.title.chars().any(char::is_whitespace) {
                            format!("@[{}]", item.title)
                        } else {
                            format!("@{}", item.title)
                        }
                    }
                    _ => format!("[[{}]]", item.title),
                };
                let row_text = format!("  {prefix}{token}   {meta}");
                append_menu_row(&mut frame, &row_text, width, is_sel, dim, cyan, rev, reset);
                total_rows += 1;
            }
        } else if slash_open {
            let menu = &slash_commands;
            let total_matches = menu.len();
            let selected = state.selected_idx.min(total_matches - 1);
            let window_start = if selected >= MAX_MENU_ITEMS {
                selected - MAX_MENU_ITEMS + 1
            } else {
                0
            };
            let window_end = (window_start + MAX_MENU_ITEMS).min(total_matches);
            for (i, spec) in menu[window_start..window_end]
                .iter()
                .enumerate()
                .take(available_rows)
            {
                let is_sel = (window_start + i) == selected;
                frame.push('\n');
                let left = if spec.usage.is_empty() {
                    spec.name.to_string()
                } else {
                    format!("{} {}", spec.name, spec.usage)
                };
                let row_text = format!("  {:<22} {}", left, spec.description);
                append_menu_row(&mut frame, &row_text, width, is_sel, dim, cyan, rev, reset);
                total_rows += 1;
            }
        } else if matches_visible {
            for (i, item) in state.live_matches.iter().enumerate().take(available_rows) {
                let is_sel = state.selected_match == Some(i);
                frame.push('\n');
                let icon = match item.kind {
                    SearchItemKind::Node => "\u{25c6}",
                    SearchItemKind::Block => "\u{2022}",
                };
                let row_text = if item.kind == SearchItemKind::Node {
                    format!("  {icon} [[{}]]   {}", item.title, item.label)
                } else {
                    format!("  {icon} {}  {}", item.label, item.preview)
                };
                append_menu_row(&mut frame, &row_text, width, is_sel, dim, cyan, rev, reset);
                total_rows += 1;
            }
        } else if let Some(scope) = scope {
            let size = scope::scope_page_size(term_rows).min(available_rows);
            let start = scope.window_start(size);
            for (position, index) in scope
                .filtered_indices
                .iter()
                .enumerate()
                .skip(start)
                .take(size)
            {
                let (row, priority, done) = scope.row(*index);
                let selected = scope.selected == Some(position);
                let priority_color = if self.use_color {
                    match priority {
                        Some(1) => "\x1b[1;31m",
                        Some(2) => yellow,
                        Some(3) => cyan,
                        _ => "",
                    }
                } else {
                    ""
                };
                frame.push('\n');
                if selected {
                    frame.push_str(rev);
                    frame.push_str(cyan);
                    frame.push('▸');
                } else {
                    frame.push(' ');
                }
                frame.push_str(reset);
                if selected {
                    frame.push_str(rev);
                }
                frame.push(' ');
                let row_width = if let Some(priority) = priority {
                    frame.push_str(priority_color);
                    frame.push_str(&format!("p{priority} "));
                    frame.push_str(reset);
                    if selected {
                        frame.push_str(rev);
                    }
                    width.saturating_sub(5)
                } else {
                    width.saturating_sub(2)
                };
                if done {
                    frame.push_str(dim);
                }
                let mut used_row_cols = width - row_width;
                for ch in row.chars().filter(|ch| !ch.is_control()) {
                    let cw = char_display_width(ch);
                    if used_row_cols + cw > width {
                        break;
                    }
                    frame.push(ch);
                    used_row_cols += cw;
                }
                frame.push_str(reset);
                if used_row_cols < width {
                    frame.push_str("\x1b[K");
                }
                total_rows += 1;
            }
        }

        let bottom_row = if self.rendered_rows > total_rows {
            frame.push_str("\n\x1b[J");
            total_rows
        } else {
            total_rows - 1
        };
        let rows_up = bottom_row.saturating_sub(target_cursor_row);
        if rows_up > 0 {
            frame.push_str(&format!("\x1b[{rows_up}A"));
        }
        frame.push('\r');
        if target_cursor_col > 0 {
            frame.push_str(&format!("\x1b[{target_cursor_col}C"));
        }
        frame.push_str("\x1b[?2026l");

        writer.write_all(frame.as_bytes())?;
        writer.flush()?;

        self.rendered_rows = total_rows;
        self.cursor_row_from_top = target_cursor_row;
        Ok(())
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

fn menu_window(total_matches: usize, selected_idx: usize) -> (usize, usize, usize) {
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

fn is_task_prefix(trimmed: &str) -> bool {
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

#[allow(clippy::too_many_arguments)]
fn append_menu_row(
    frame: &mut String,
    row_text: &str,
    width: usize,
    is_sel: bool,
    dim: &str,
    cyan: &str,
    rev: &str,
    reset: &str,
) {
    let (clipped, cols) = clip_to_display_width(row_text, width);
    if is_sel {
        let rest = clipped
            .chars()
            .next()
            .map_or("", |c| &clipped[c.len_utf8()..]);
        frame.push_str(&format!("{rev}{cyan}\u{25b8}{reset}{rev}{rest}{reset}"));
    } else {
        frame.push_str(dim);
        frame.push_str(clipped);
        frame.push_str(reset);
    }
    if cols < width {
        frame.push_str("\x1b[K");
    }
}

pub fn char_display_width(ch: char) -> usize {
    if ch.is_control() || ch == '\u{00AD}' || ch == '\u{FEFF}' {
        return 0;
    }
    let cp = ch as u32;
    if matches!(
        cp,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0E31
            | 0x0E34..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xE0100..=0xE01EF
    ) {
        return 0;
    }
    if matches!(
        cp,
        0x1100..=0x115F
            | 0x231A..=0x231B
            | 0x2329..=0x232A
            | 0x23E9..=0x23EC
            | 0x23F0
            | 0x23F3
            | 0x25FD..=0x25FE
            | 0x2614..=0x2615
            | 0x2648..=0x2653
            | 0x267F
            | 0x2693
            | 0x26A1
            | 0x26AA..=0x26AB
            | 0x26BD..=0x26BE
            | 0x26C4..=0x26C5
            | 0x26CE
            | 0x26D4
            | 0x26EA
            | 0x26F2..=0x26F3
            | 0x26F5
            | 0x26FA
            | 0x26FD
            | 0x2705
            | 0x270A..=0x270B
            | 0x2728
            | 0x274C
            | 0x274E
            | 0x2753..=0x2755
            | 0x2757
            | 0x2795..=0x2797
            | 0x27B0
            | 0x27BF
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x16FE0..=0x16FE4
            | 0x17000..=0x187FF
            | 0x18800..=0x18AFF
            | 0x18D00..=0x18D7F
            | 0x1B000..=0x1B2FF
            | 0x1F004
            | 0x1F0CF
            | 0x1F18E
            | 0x1F191..=0x1F19A
            | 0x1F200..=0x1F2FF
            | 0x1F300..=0x1F64F
            | 0x1F680..=0x1F6FF
            | 0x1F900..=0x1F9FF
            | 0x1FA00..=0x1FAFF
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    ) {
        return 2;
    }
    1
}

pub fn display_width(s: &str) -> usize {
    s.chars().map(char_display_width).sum()
}

fn clip_to_display_width(s: &str, max_cols: usize) -> (&str, usize) {
    let mut cols = 0usize;
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let w = char_display_width(ch);
        if cols + w > max_cols {
            break;
        }
        cols += w;
        end = idx + ch.len_utf8();
    }
    (&s[..end], cols)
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

#[cfg(any(unix, windows))]
mod tty_vt {
    use std::io;
    use std::sync::Mutex;

    use super::KeyEvent;

    pub(super) enum ReadByte {
        Byte(u8),
        Eof,
        Resized,
    }

    pub(super) struct BufStdin {
        pub(super) buf: [u8; 4096],
        pub(super) pos: usize,
        pub(super) len: usize,
    }

    impl BufStdin {
        pub(super) const fn new() -> Self {
            Self {
                buf: [0u8; 4096],
                pos: 0,
                len: 0,
            }
        }

        pub(super) fn pop(&mut self) -> Option<u8> {
            if self.pos < self.len {
                let b = self.buf[self.pos];
                self.pos += 1;
                if self.pos == self.len {
                    self.pos = 0;
                    self.len = 0;
                }
                Some(b)
            } else {
                None
            }
        }
    }

    pub(super) static STDIN_BUF: Mutex<BufStdin> = Mutex::new(BufStdin::new());

    pub(super) fn read_key_event<FB, FT>(
        mut read_blocking: FB,
        mut read_timeout: FT,
    ) -> io::Result<Option<KeyEvent>>
    where
        FB: FnMut() -> io::Result<ReadByte>,
        FT: FnMut(i32) -> io::Result<Option<u8>>,
    {
        loop {
            let first = match read_blocking()? {
                ReadByte::Byte(b) => b,
                ReadByte::Eof => return Ok(None),
                ReadByte::Resized => return Ok(Some(KeyEvent::Resize)),
            };

            let ev = match first {
                b'\r' => Some(KeyEvent::Enter),
                b'\n' => Some(KeyEvent::Newline),
                0x01 => Some(KeyEvent::CtrlA),
                0x02 => Some(KeyEvent::Left),
                0x03 => Some(KeyEvent::CtrlC),
                0x04 => Some(KeyEvent::CtrlD),
                0x05 => Some(KeyEvent::CtrlE),
                0x06 => Some(KeyEvent::Right),
                0x07 => Some(KeyEvent::CtrlG),
                0x08 | 0x7f => Some(KeyEvent::Backspace),
                0x09 => Some(KeyEvent::Tab),
                0x0b => Some(KeyEvent::CtrlK),
                0x0c => Some(KeyEvent::CtrlL),
                0x0e => Some(KeyEvent::CtrlN),
                0x10 => Some(KeyEvent::CtrlP),
                0x12 => Some(KeyEvent::CtrlR),
                0x13 => Some(KeyEvent::CtrlS),
                0x14 => Some(KeyEvent::CtrlT),
                0x15 => Some(KeyEvent::CtrlU),
                0x17 => Some(KeyEvent::CtrlW),
                0x18 => Some(KeyEvent::CtrlX),
                0x1a | 0x1f => Some(KeyEvent::CtrlZ),
                0x1b => decode_escape(&mut read_timeout)?,
                b if b < 0x20 => None,
                b => Some(KeyEvent::Char(decode_utf8_char(b, &mut read_timeout)?)),
            };

            if let Some(key) = ev {
                return Ok(Some(key));
            }
        }
    }

    fn decode_escape<FT>(read_timeout: &mut FT) -> io::Result<Option<KeyEvent>>
    where
        FT: FnMut(i32) -> io::Result<Option<u8>>,
    {
        let Some(next) = read_timeout(25)? else {
            return Ok(Some(KeyEvent::Esc));
        };

        match next {
            b'\r' | b'\n' => Ok(Some(KeyEvent::Newline)),
            0x7f | 0x08 => Ok(Some(KeyEvent::CtrlW)),
            b'b' | b'B' => Ok(Some(KeyEvent::WordLeft)),
            b'f' | b'F' => Ok(Some(KeyEvent::WordRight)),
            b'd' | b'D' => Ok(Some(KeyEvent::DeleteWordRight)),
            b'O' => {
                let Some(ch) = read_timeout(25)? else {
                    return Ok(Some(KeyEvent::Esc));
                };
                Ok(match ch {
                    b'H' => Some(KeyEvent::Home),
                    b'F' => Some(KeyEvent::End),
                    b'A' => Some(KeyEvent::Up),
                    b'B' => Some(KeyEvent::Down),
                    b'C' => Some(KeyEvent::Right),
                    b'D' => Some(KeyEvent::Left),
                    _ => None,
                })
            }
            b'[' => decode_csi(read_timeout),
            _ => Ok(None),
        }
    }

    fn decode_csi<FT>(read_timeout: &mut FT) -> io::Result<Option<KeyEvent>>
    where
        FT: FnMut(i32) -> io::Result<Option<u8>>,
    {
        let mut seq = Vec::with_capacity(16);
        while seq.len() < 32 {
            let Some(b) = read_timeout(25)? else {
                break;
            };
            seq.push(b);
            if (0x40..=0x7e).contains(&b) {
                break;
            }
        }

        if seq == b"200~" {
            return read_bracketed_paste(read_timeout).map(Some);
        }

        let s = String::from_utf8_lossy(&seq);
        let ev = match s.as_ref() {
            "A" => KeyEvent::Up,
            "B" => KeyEvent::Down,
            "C" => KeyEvent::Right,
            "D" => KeyEvent::Left,
            "H" | "1~" => KeyEvent::Home,
            "F" | "4~" => KeyEvent::End,
            "3~" => KeyEvent::Delete,
            "5~" => KeyEvent::PageUp,
            "6~" => KeyEvent::PageDown,
            "Z" => KeyEvent::BackTab,
            "1;2A" => KeyEvent::ShiftUp,
            "1;2B" => KeyEvent::ShiftDown,
            "1;3A" => KeyEvent::AltUp,
            "1;3B" => KeyEvent::AltDown,
            "1;3D" => KeyEvent::AltLeft,
            "1;3C" => KeyEvent::AltRight,
            "1;5D" | "1;9D" | "98;3u" | "98;9u" => KeyEvent::WordLeft,
            "1;5C" | "1;9C" | "102;3u" | "102;9u" => KeyEvent::WordRight,
            "3;3~" | "3;5~" | "100;3u" | "100;9u" => KeyEvent::DeleteWordRight,
            "127;3u" | "127;5u" | "8;3u" | "8;5u" => KeyEvent::CtrlW,
            "97;5u" => KeyEvent::CtrlA,
            "98;5u" => KeyEvent::Left,
            "99;5u" => KeyEvent::CtrlC,
            "100;5u" => KeyEvent::CtrlD,
            "101;5u" => KeyEvent::CtrlE,
            "102;5u" => KeyEvent::Right,
            "103;5u" => KeyEvent::CtrlG,
            "107;5u" => KeyEvent::CtrlK,
            "108;5u" => KeyEvent::CtrlL,
            "110;5u" => KeyEvent::CtrlN,
            "112;5u" => KeyEvent::CtrlP,
            "114;5u" => KeyEvent::CtrlR,
            "115;5u" => KeyEvent::CtrlS,
            "116;5u" => KeyEvent::CtrlT,
            "117;5u" => KeyEvent::CtrlU,
            "119;5u" => KeyEvent::CtrlW,
            "120;5u" => KeyEvent::CtrlX,
            "122;5u" | "95;5u" | "47;5u" | "45;7u" => KeyEvent::CtrlZ,
            "13u" => KeyEvent::Enter,
            "27u" => KeyEvent::Esc,
            "9u" => KeyEvent::Tab,
            "9;2u" => KeyEvent::BackTab,
            "127u" => KeyEvent::Backspace,
            "27;2;32~" | "32;2u" => KeyEvent::Char(' '),
            "13;2u" | "13;3u" | "13;5u" | "27;2;13~" | "27;3;13~" | "27;5;13~" => KeyEvent::Newline,
            _ => return Ok(None),
        };
        Ok(Some(ev))
    }

    fn read_bracketed_paste<FT>(read_timeout: &mut FT) -> io::Result<KeyEvent>
    where
        FT: FnMut(i32) -> io::Result<Option<u8>>,
    {
        let mut bytes = Vec::new();
        let end_marker = b"\x1b[201~";
        let mut idle_retries = 0u8;
        loop {
            match read_timeout(250)? {
                Some(b) => {
                    idle_retries = 0;
                    bytes.push(b);
                    if bytes.ends_with(end_marker) {
                        bytes.truncate(bytes.len() - end_marker.len());
                        break;
                    }
                    if bytes.len() > 1024 * 1024 {
                        break;
                    }
                }
                None => {
                    idle_retries += 1;
                    if idle_retries >= 8 {
                        break;
                    }
                }
            }
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok(KeyEvent::Paste(text))
    }

    fn decode_utf8_char<FT>(first: u8, read_timeout: &mut FT) -> io::Result<char>
    where
        FT: FnMut(i32) -> io::Result<Option<u8>>,
    {
        let expected_len = if first & 0b1000_0000 == 0 {
            1
        } else if first & 0b1110_0000 == 0b1100_0000 {
            2
        } else if first & 0b1111_0000 == 0b1110_0000 {
            3
        } else if first & 0b1111_1000 == 0b1111_0000 {
            4
        } else {
            return Ok(char::REPLACEMENT_CHARACTER);
        };

        let mut buf = [first, 0, 0, 0];
        for slot in &mut buf[1..expected_len] {
            let Some(b) = read_timeout(25)? else {
                return Ok(char::REPLACEMENT_CHARACTER);
            };
            *slot = b;
        }
        Ok(std::str::from_utf8(&buf[..expected_len])
            .ok()
            .and_then(|s| s.chars().next())
            .unwrap_or(char::REPLACEMENT_CHARACTER))
    }
}

#[cfg(unix)]
pub mod unix_tty {
    use std::io::{self, Write};
    use std::mem::MaybeUninit;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::tty_vt::{self, ReadByte, STDIN_BUF};
    use super::KeyEvent;

    static RESIZED: AtomicBool = AtomicBool::new(false);
    static SIGWINCH_INSTALLED: AtomicBool = AtomicBool::new(false);

    extern "C" fn handle_sigwinch(_sig: libc::c_int) {
        RESIZED.store(true, Ordering::Release);
    }

    fn install_sigwinch_handler() {
        if SIGWINCH_INSTALLED.swap(true, Ordering::AcqRel) {
            return;
        }
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = handle_sigwinch as *const () as usize;
            sa.sa_flags = 0;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(libc::SIGWINCH, &sa, std::ptr::null_mut());
        }
    }

    pub struct RawTerminal {
        orig: libc::termios,
        active: bool,
    }

    impl RawTerminal {
        pub fn enter() -> io::Result<Self> {
            let mut orig = MaybeUninit::<libc::termios>::uninit();
            if unsafe { libc::tcgetattr(libc::STDIN_FILENO, orig.as_mut_ptr()) } != 0 {
                return Err(io::Error::last_os_error());
            }
            let orig = unsafe { orig.assume_init() };
            let mut term = Self {
                orig,
                active: false,
            };
            term.apply_raw()?;
            Ok(term)
        }

        pub fn suspend(&mut self) {
            if !self.active {
                return;
            }
            let _ = io::stdout().write_all(b"\x1b[<u\x1b[>4;0m\x1b[?2004l\x1b[?25h");
            let _ = io::stdout().flush();
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.orig);
            }
            self.active = false;
        }

        pub fn resume(&mut self) -> io::Result<()> {
            if self.active {
                return Ok(());
            }
            self.apply_raw()
        }

        fn apply_raw(&mut self) -> io::Result<()> {
            install_sigwinch_handler();
            let mut raw = self.orig;
            raw.c_iflag &= !(libc::IXON | libc::ICRNL | libc::INLCR);
            raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
            raw.c_cc[libc::VMIN] = 1;
            raw.c_cc[libc::VTIME] = 0;

            if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) } != 0 {
                return Err(io::Error::last_os_error());
            }
            let _ = io::stdout().write_all(b"\x1b[?2004h\x1b[>4;1m\x1b[>1u");
            let _ = io::stdout().flush();
            self.active = true;
            Ok(())
        }
    }

    impl Drop for RawTerminal {
        fn drop(&mut self) {
            self.suspend();
        }
    }

    pub fn term_width() -> usize {
        term_size().0
    }

    pub fn term_size() -> (usize, usize) {
        let mut ws = MaybeUninit::<libc::winsize>::zeroed();
        let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, ws.as_mut_ptr()) };
        if rc == 0 {
            let ws = unsafe { ws.assume_init() };
            if ws.ws_col > 0 && ws.ws_row > 0 {
                return (ws.ws_col as usize, ws.ws_row as usize);
            }
        }
        (80, 24)
    }

    pub fn read_key_event() -> io::Result<Option<KeyEvent>> {
        tty_vt::read_key_event(read_byte_blocking, read_byte_timeout)
    }

    fn read_byte_blocking() -> io::Result<ReadByte> {
        if RESIZED.swap(false, Ordering::AcqRel) {
            return Ok(ReadByte::Resized);
        }
        let mut guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = guard.pop() {
            return Ok(ReadByte::Byte(b));
        }
        loop {
            let n = unsafe {
                libc::read(
                    libc::STDIN_FILENO,
                    guard.buf.as_mut_ptr().cast(),
                    guard.buf.len(),
                )
            };
            if n > 0 {
                guard.len = n as usize;
                guard.pos = 1;
                let b = guard.buf[0];
                if guard.pos == guard.len {
                    guard.pos = 0;
                    guard.len = 0;
                }
                return Ok(ReadByte::Byte(b));
            }
            if n == 0 {
                return Ok(ReadByte::Eof);
            }
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                if RESIZED.swap(false, Ordering::AcqRel) {
                    return Ok(ReadByte::Resized);
                }
                continue;
            }
            return Err(err);
        }
    }

    pub fn has_pending_input() -> bool {
        {
            let guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
            if guard.pos < guard.len {
                return true;
            }
        }
        let mut pfd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
        rc > 0 && (pfd.revents & libc::POLLIN) != 0
    }

    fn read_byte_timeout(timeout_ms: i32) -> io::Result<Option<u8>> {
        let mut guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = guard.pop() {
            return Ok(Some(b));
        }
        let mut pfd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if rc < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if rc == 0 {
                return Ok(None);
            }
            let n = unsafe {
                libc::read(
                    libc::STDIN_FILENO,
                    guard.buf.as_mut_ptr().cast(),
                    guard.buf.len(),
                )
            };
            if n > 0 {
                guard.len = n as usize;
                guard.pos = 1;
                let b = guard.buf[0];
                if guard.pos == guard.len {
                    guard.pos = 0;
                    guard.len = 0;
                }
                return Ok(Some(b));
            }
            if n == 0 {
                return Ok(None);
            }
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
    }
}

#[cfg(windows)]
pub mod win_tty {
    use std::ffi::c_void;
    use std::io::{self, Write};

    use super::tty_vt::{self, ReadByte, STDIN_BUF};
    use super::KeyEvent;

    type Handle = *mut c_void;

    const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;
    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;

    const ENABLE_PROCESSED_INPUT: u32 = 0x0001;
    const ENABLE_LINE_INPUT: u32 = 0x0002;
    const ENABLE_ECHO_INPUT: u32 = 0x0004;
    const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x0200;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;

    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const KEY_EVENT: u16 = 0x0001;
    const WINDOW_BUFFER_SIZE_EVENT: u16 = 0x0004;

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Coord {
        x: i16,
        y: i16,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ConsoleScreenBufferInfo {
        dw_size: Coord,
        dw_cursor_position: Coord,
        w_attributes: u16,
        sr_window: SmallRect,
        dw_maximum_window_size: Coord,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct KeyEventRecord {
        b_key_down: i32,
        w_repeat_count: u16,
        w_virtual_key_code: u16,
        w_virtual_scan_code: u16,
        unicode_char: u16,
        dw_control_key_state: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    union InputEvent {
        key: KeyEventRecord,
        raw: [u32; 4],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct InputRecord {
        event_type: u16,
        event: InputEvent,
    }

    impl Default for InputRecord {
        fn default() -> Self {
            Self {
                event_type: 0,
                event: InputEvent { raw: [0; 4] },
            }
        }
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> Handle;
        fn GetConsoleMode(h_console_handle: Handle, lp_mode: *mut u32) -> i32;
        fn SetConsoleMode(h_console_handle: Handle, dw_mode: u32) -> i32;
        fn GetConsoleScreenBufferInfo(
            h_console_output: Handle,
            lp_console_screen_buffer_info: *mut ConsoleScreenBufferInfo,
        ) -> i32;
        fn ReadFile(
            h_file: Handle,
            lp_buffer: *mut u8,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn PeekConsoleInputW(
            h_console_input: Handle,
            lp_buffer: *mut InputRecord,
            n_length: u32,
            lp_number_of_events_read: *mut u32,
        ) -> i32;
        fn ReadConsoleInputW(
            h_console_input: Handle,
            lp_buffer: *mut InputRecord,
            n_length: u32,
            lp_number_of_events_read: *mut u32,
        ) -> i32;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
    }

    pub struct RawTerminal {
        in_handle: Handle,
        out_handle: Handle,
        orig_in_mode: u32,
        orig_out_mode: u32,
        active: bool,
    }

    unsafe impl Send for RawTerminal {}

    impl RawTerminal {
        pub fn enter() -> io::Result<Self> {
            let in_handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
            let out_handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
            if in_handle.is_null()
                || in_handle == INVALID_HANDLE_VALUE
                || out_handle.is_null()
                || out_handle == INVALID_HANDLE_VALUE
            {
                return Err(io::Error::last_os_error());
            }
            let mut orig_in_mode = 0u32;
            if unsafe { GetConsoleMode(in_handle, &mut orig_in_mode) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut orig_out_mode = 0u32;
            if unsafe { GetConsoleMode(out_handle, &mut orig_out_mode) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut term = Self {
                in_handle,
                out_handle,
                orig_in_mode,
                orig_out_mode,
                active: false,
            };
            term.apply_raw()?;
            Ok(term)
        }

        pub fn suspend(&mut self) {
            if !self.active {
                return;
            }
            let _ = io::stdout().write_all(b"\x1b[<u\x1b[>4;0m\x1b[?2004l\x1b[?25h");
            let _ = io::stdout().flush();
            unsafe {
                SetConsoleMode(self.in_handle, self.orig_in_mode);
                SetConsoleMode(self.out_handle, self.orig_out_mode);
            }
            self.active = false;
        }

        pub fn resume(&mut self) -> io::Result<()> {
            if self.active {
                return Ok(());
            }
            self.apply_raw()
        }

        fn apply_raw(&mut self) -> io::Result<()> {
            let raw_in = (self.orig_in_mode
                & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT))
                | ENABLE_VIRTUAL_TERMINAL_INPUT;
            if unsafe { SetConsoleMode(self.in_handle, raw_in) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let raw_out = self.orig_out_mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
            if unsafe { SetConsoleMode(self.out_handle, raw_out) } == 0 {
                let err = io::Error::last_os_error();
                unsafe {
                    SetConsoleMode(self.in_handle, self.orig_in_mode);
                }
                return Err(err);
            }
            let _ = io::stdout().write_all(b"\x1b[?2004h\x1b[>4;1m\x1b[>1u");
            let _ = io::stdout().flush();
            self.active = true;
            Ok(())
        }
    }

    impl Drop for RawTerminal {
        fn drop(&mut self) {
            self.suspend();
        }
    }

    pub fn term_width() -> usize {
        term_size().0
    }

    pub fn term_size() -> (usize, usize) {
        let out_handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        if !out_handle.is_null() && out_handle != INVALID_HANDLE_VALUE {
            let mut info = ConsoleScreenBufferInfo::default();
            if unsafe { GetConsoleScreenBufferInfo(out_handle, &mut info) } != 0 {
                let cols = (info.sr_window.right - info.sr_window.left + 1).max(0) as usize;
                let rows = (info.sr_window.bottom - info.sr_window.top + 1).max(0) as usize;
                if cols > 0 && rows > 0 {
                    return (cols, rows);
                }
            }
        }
        (80, 24)
    }

    pub fn read_key_event() -> io::Result<Option<KeyEvent>> {
        tty_vt::read_key_event(read_byte_blocking, read_byte_timeout)
    }

    enum ConsoleReady {
        VtBytesReady,
        Resized,
        TimedOut,
    }

    fn drain_non_vt_console_events(in_handle: Handle, allow_resize: bool) -> ConsoleReady {
        let mut rec = InputRecord::default();
        let mut read = 0u32;
        loop {
            let peek_ok = unsafe { PeekConsoleInputW(in_handle, &mut rec, 1, &mut read) };
            if peek_ok == 0 {
                // Non-console input handle (e.g. pipe/mintty): defer directly to WaitForSingleObject/ReadFile.
                return ConsoleReady::VtBytesReady;
            }
            if read == 0 {
                return ConsoleReady::TimedOut;
            }
            if rec.event_type == KEY_EVENT {
                let key = unsafe { rec.event.key };
                if key.b_key_down != 0 && key.unicode_char != 0 {
                    return ConsoleReady::VtBytesReady;
                }
            }
            let mut consumed = InputRecord::default();
            let mut consumed_n = 0u32;
            let _ = unsafe { ReadConsoleInputW(in_handle, &mut consumed, 1, &mut consumed_n) };
            if allow_resize && rec.event_type == WINDOW_BUFFER_SIZE_EVENT {
                return ConsoleReady::Resized;
            }
        }
    }

    fn wait_for_vt_ready(
        in_handle: Handle,
        timeout: Option<std::time::Duration>,
        allow_resize: bool,
    ) -> io::Result<ConsoleReady> {
        let deadline = timeout.map(|d| std::time::Instant::now() + d);
        loop {
            match drain_non_vt_console_events(in_handle, allow_resize) {
                ConsoleReady::VtBytesReady => return Ok(ConsoleReady::VtBytesReady),
                ConsoleReady::Resized => return Ok(ConsoleReady::Resized),
                ConsoleReady::TimedOut => {}
            }
            let wait_ms = match deadline {
                None => INFINITE,
                Some(dl) => {
                    let rem = dl.saturating_duration_since(std::time::Instant::now());
                    if rem.is_zero() {
                        return Ok(ConsoleReady::TimedOut);
                    }
                    rem.as_millis().min(u32::MAX as u128) as u32
                }
            };
            let wait = unsafe { WaitForSingleObject(in_handle, wait_ms) };
            if wait == WAIT_TIMEOUT {
                return Ok(ConsoleReady::TimedOut);
            }
            if wait != WAIT_OBJECT_0 {
                return Err(io::Error::last_os_error());
            }
        }
    }

    pub fn has_pending_input() -> bool {
        {
            let guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
            if guard.pos < guard.len {
                return true;
            }
        }
        let in_handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if in_handle.is_null() || in_handle == INVALID_HANDLE_VALUE {
            return false;
        }
        matches!(
            drain_non_vt_console_events(in_handle, false),
            ConsoleReady::VtBytesReady
        ) && unsafe { WaitForSingleObject(in_handle, 0) == WAIT_OBJECT_0 }
    }

    fn read_byte_blocking() -> io::Result<ReadByte> {
        let mut guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = guard.pop() {
            return Ok(ReadByte::Byte(b));
        }
        let in_handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if in_handle.is_null() || in_handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        if matches!(
            wait_for_vt_ready(in_handle, None, true)?,
            ConsoleReady::Resized
        ) {
            return Ok(ReadByte::Resized);
        }
        let mut read_bytes = 0u32;
        let ok = unsafe {
            ReadFile(
                in_handle,
                guard.buf.as_mut_ptr(),
                guard.buf.len() as u32,
                &mut read_bytes,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if read_bytes == 0 {
            return Ok(ReadByte::Eof);
        }
        guard.len = read_bytes as usize;
        guard.pos = 1;
        let b = guard.buf[0];
        if guard.pos == guard.len {
            guard.pos = 0;
            guard.len = 0;
        }
        Ok(ReadByte::Byte(b))
    }

    fn read_byte_timeout(timeout_ms: i32) -> io::Result<Option<u8>> {
        let mut guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = guard.pop() {
            return Ok(Some(b));
        }
        let in_handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if in_handle.is_null() || in_handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let timeout = std::time::Duration::from_millis(timeout_ms.max(0) as u64);
        match wait_for_vt_ready(in_handle, Some(timeout), false)? {
            ConsoleReady::TimedOut => return Ok(None),
            ConsoleReady::VtBytesReady | ConsoleReady::Resized => {}
        }
        let mut read_bytes = 0u32;
        let ok = unsafe {
            ReadFile(
                in_handle,
                guard.buf.as_mut_ptr(),
                guard.buf.len() as u32,
                &mut read_bytes,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if read_bytes == 0 {
            return Ok(None);
        }
        guard.len = read_bytes as usize;
        guard.pos = 1;
        let b = guard.buf[0];
        if guard.pos == guard.len {
            guard.pos = 0;
            guard.len = 0;
        }
        Ok(Some(b))
    }
}

#[cfg(unix)]
pub use unix_tty as tty;
#[cfg(windows)]
pub use win_tty as tty;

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
        assert!(!state.is_omnibar_lookup_eligible());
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

        // Explicit `?` search (or Ctrl+R) triggers live search and opens the selected hit.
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
        assert!(!state.is_omnibar_lookup_eligible());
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
        assert!(!state.is_omnibar_lookup_eligible());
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
                let ev = tty_vt::read_key_event(
                    || {
                        Ok(match q.borrow_mut().pop_front() {
                            Some(b) => tty_vt::ReadByte::Byte(b),
                            None => tty_vt::ReadByte::Eof,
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
}
