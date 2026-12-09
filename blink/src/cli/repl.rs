use std::cell::Cell;
use std::fs;
#[cfg(any(unix, windows))]
use std::fs::OpenOptions;
#[cfg(any(unix, windows))]
use std::io::IsTerminal;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use blink_core::markdown::{
    extract_title, file_date, parse_blocks, parse_entries, parse_frontmatter, strip_bullet_prefix,
    unwrap_node_target,
};
use blink_core::paths::{
    clear_configured_home, resolve_blink_home_info, write_configured_home, HomeSource,
};
use blink_core::{Mutation, ReadPort, ReadRequest};
use chrono::{Local, NaiveDate};

use crate::adapters::checkbox::{
    append_token_before_ref, convert_trailing_todo, create_checkbox_ref, extract_checkbox_ref,
    hide_checkbox_ref, normalize_checkbox_capture, reattach_checkbox_ref,
};
use crate::adapters::dates;
#[cfg(any(unix, windows))]
use crate::adapters::graph::NodeSummary;
use crate::adapters::graph::{DayView, NodeKind, NodeView, UnlinkedHit};
use crate::adapters::meeting::{self, MeetingSection, MeetingSuggestion};
#[cfg(any(unix, windows))]
use crate::adapters::paths::AppPaths;
use crate::adapters::session;
use crate::adapters::templates;
use crate::engine::{Blink, CheckboxListOptions, RecallOptions};

#[cfg(any(unix, windows))]
use super::composer::tty::{has_pending_input, read_key_event, term_size, term_width, RawTerminal};
#[cfg(any(unix, windows))]
use super::composer::{
    ComposerCallbacks, ComposerOutcome, ComposerState, FrameRenderer, KeyEvent, ScopeItemId,
    SearchItemKind, SearchPopupItem, TodoSuggestion, SLASH_COMMANDS,
};
use super::composer::{ComposerMode, ScopeKind, MEET_SLASH_COMMANDS};
use super::ext;

mod scope;

const PROMPT_STR: &str = "\u{203a} ";
const MEET_PROMPT_STR: &str = "\u{1f4dd} \u{203a} ";
#[cfg(any(unix, windows))]
const MAX_HISTORY_LINES: usize = 1000;
const RECENT_CAPTURE_CAP: usize = 20;

thread_local! {
    static INTERACTIVE_SYNC_TTL: Cell<bool> = const { Cell::new(false) };
}

#[cfg(any(unix, windows))]
struct InteractiveTtlGuard;

#[cfg(any(unix, windows))]
impl Drop for InteractiveTtlGuard {
    fn drop(&mut self) {
        INTERACTIVE_SYNC_TTL.with(|flag| flag.set(false));
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReplCommand {
    Noop,
    Quit,
    Help,
    Omnibar(String),
    Capture(String),
    Search(String),
    SearchInteractive,
    Clear,
    EnterScope {
        kind: ScopeKind,
        query: String,
    },
    Links(String),
    OpenUrl(String),
    Get {
        target: String,
        context: u32,
    },
    Recent {
        days: u32,
    },
    Today,
    Day(String),
    OpenNode(String),
    Zoom(Option<String>),
    Unzoom,
    CreateNote(String),
    Promote {
        docid: String,
        title: Option<String>,
    },
    LinkUnlinked(String),
    Backlinks(String),
    Nodes(String),
    EditCurrent,
    EditPage(String),
    EditPrefill(String),
    Edit {
        docid: String,
        body: String,
    },
    Delete {
        docid: String,
    },
    Defer {
        target: String,
        date_expr: String,
    },
    TemplateList,
    TemplateNew(String),
    TemplateUse(String),
    Alias(String),
    Back,
    Forward,
    Undo,
    Redo,
    TodoList,
    TodoAdd(String),
    TodoDonePicker,
    TodoDone(String),
    Meet(Option<String>),
    MeetEnd,
    MeetCancel,
    MeetPrep,
    Reindex,
    Recover,
    HomeShow,
    HomeSet(String),
    HomeReset,
    Ext {
        name: String,
        args: Vec<String>,
    },
    Usage(String),
    Unknown(String),
}

impl ReplCommand {
    pub fn parse(line: &str) -> Self {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Self::Noop;
        }

        // `//...` escapes a literal leading slash.
        if let Some(escaped) = trimmed.strip_prefix("//") {
            let text = format!("/{escaped}");
            if text.trim().is_empty() {
                return Self::Noop;
            }
            return Self::Capture(text);
        }

        // `++ <text>` forces capture (stripping `++` cleanly).
        if let Some(rest) = trimmed.strip_prefix("++") {
            let text = rest.trim();
            if text.is_empty() {
                return Self::Noop;
            }
            return Self::Capture(text.to_string());
        }

        if !trimmed.starts_with('/') {
            if let Some(converted) = convert_trailing_todo(trimmed) {
                return Self::Capture(converted);
            }
            if let Some(meet_args) = meeting::strip_trailing_meet(trimmed) {
                return Self::Meet(Some(meet_args));
            }
        }

        // Pasted multiline text stays literal capture (never parsed as a slash command).
        if trimmed.contains('\n') && !trimmed.starts_with("++") && !trimmed.starts_with("//") {
            return Self::Capture(trimmed.to_string());
        }

        if !trimmed.starts_with('/') {
            if normalize_checkbox_capture(trimmed).is_some() {
                return Self::Capture(trimmed.to_string());
            }
            return Self::Omnibar(trimmed.to_string());
        }

        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();

        match cmd {
            "/quit" | "/q" | "/exit" => Self::Quit,
            "/help" | "/?" => Self::Help,
            "/today" => Self::Today,
            "/day" | "/d" => {
                if rest.is_empty() {
                    Self::Today
                } else {
                    Self::Day(rest.to_string())
                }
            }
            "/links" | "/urls" => Self::Links(rest.to_string()),
            "/tasks" | "/task" => Self::EnterScope {
                kind: ScopeKind::Tasks,
                query: rest.to_string(),
            },
            "/notes" | "/pages" => Self::EnterScope {
                kind: ScopeKind::Notes,
                query: rest.to_string(),
            },
            "/go" => {
                if rest.is_empty() {
                    Self::Usage("usage: /go <n>".into())
                } else {
                    Self::OpenUrl(rest.to_string())
                }
            }
            "/open" | "/o" | "/node" => {
                if rest.is_empty() {
                    Self::Usage(format!("usage: {cmd} <page>"))
                } else {
                    Self::OpenNode(rest.to_string())
                }
            }
            "/page" | "/p" => {
                if rest.is_empty() {
                    Self::Nodes(String::new())
                } else {
                    Self::OpenNode(rest.to_string())
                }
            }
            "/zoom" | "/z" => {
                if rest.is_empty() {
                    Self::Zoom(None)
                } else {
                    Self::Zoom(Some(rest.to_string()))
                }
            }
            "/unzoom" => Self::Unzoom,
            "/clear" | "/cls" => Self::Clear,
            "/note" | "/new" => {
                if rest.is_empty() {
                    Self::Usage(format!("usage: {cmd} <title>"))
                } else {
                    Self::CreateNote(rest.to_string())
                }
            }
            "/promote" => {
                let mut ep = rest.splitn(2, char::is_whitespace);
                let docid = ep.next().unwrap_or("").trim();
                let title = ep.next().map(str::trim).filter(|s| !s.is_empty());
                if docid.is_empty() {
                    Self::Usage("usage: /promote <#id|n> [title]".into())
                } else {
                    Self::Promote {
                        docid: docid.to_string(),
                        title: title.map(str::to_string),
                    }
                }
            }
            "/connect" | "/link" => {
                if rest.is_empty() {
                    Self::Usage("usage: /connect [n|#id] <page|#tag|u1>".into())
                } else {
                    Self::LinkUnlinked(rest.to_string())
                }
            }
            "/tag" => {
                let Some(token) = session::format_tag_token(rest) else {
                    return Self::Usage("usage: /tag <name>".into());
                };
                Self::LinkUnlinked(token)
            }
            "/backlinks" | "/bl" => {
                if rest.is_empty() {
                    Self::Usage("usage: /backlinks <node>".into())
                } else {
                    Self::Backlinks(rest.to_string())
                }
            }
            "/nodes" => Self::Nodes(rest.to_string()),
            "/undo" => Self::Undo,
            "/redo" => Self::Redo,
            "/back" => Self::Back,
            "/forward" => Self::Forward,
            "/alias" => {
                if rest.is_empty() {
                    Self::Usage("usage: /alias <name> (or /alias <page> = <name>)".into())
                } else {
                    Self::Alias(rest.to_string())
                }
            }
            "/defer" | "/reschedule" => {
                let mut ep = rest.splitn(2, char::is_whitespace);
                let target = ep.next().unwrap_or("").trim();
                let date_expr = ep.next().unwrap_or("").trim();
                if target.is_empty() || date_expr.is_empty() {
                    Self::Usage("usage: /defer <#ref|n|text> <date>".into())
                } else {
                    Self::Defer {
                        target: target.to_string(),
                        date_expr: date_expr.to_string(),
                    }
                }
            }
            "/template" | "/templates" | "/tpl" => {
                if rest.is_empty() {
                    Self::TemplateList
                } else if let Some(after_new) = rest.strip_prefix("new") {
                    if after_new.is_empty() {
                        Self::Usage("usage: /template new <name>".into())
                    } else if after_new.starts_with(char::is_whitespace) {
                        let name = after_new.trim();
                        if name.is_empty() {
                            Self::Usage("usage: /template new <name>".into())
                        } else {
                            Self::TemplateNew(name.to_string())
                        }
                    } else {
                        Self::TemplateUse(rest.to_string())
                    }
                } else {
                    Self::TemplateUse(rest.to_string())
                }
            }
            "/capture" | "/c" => {
                if rest.is_empty() {
                    Self::Usage(format!("usage: {cmd} <text>"))
                } else {
                    Self::Capture(rest.to_string())
                }
            }
            "/search" | "/find" | "/s" => {
                if rest.is_empty() {
                    Self::SearchInteractive
                } else {
                    Self::Search(rest.to_string())
                }
            }
            "/get" => parse_get(rest),
            "/recent" => {
                let days = if rest.is_empty() {
                    7
                } else {
                    match rest.parse::<u32>() {
                        Ok(d) => d,
                        Err(_) => {
                            return Self::Usage(format!("usage: /recent [days] (invalid: {rest})"))
                        }
                    }
                };
                Self::Recent { days }
            }
            "/edit" => {
                if rest.is_empty() {
                    Self::EditCurrent
                } else {
                    let mut ep = rest.splitn(2, char::is_whitespace);
                    let first = ep.next().unwrap_or("").trim();
                    let tail = ep.next().unwrap_or("").trim();
                    if is_edit_docid_token(first, &[]) {
                        if tail.is_empty() {
                            Self::EditPrefill(first.to_string())
                        } else {
                            Self::Edit {
                                docid: first.to_string(),
                                body: tail.to_string(),
                            }
                        }
                    } else {
                        Self::EditPage(rest.to_string())
                    }
                }
            }
            "/delete" | "/rm" => {
                if rest.is_empty() {
                    Self::Usage(format!("usage: {cmd} <#id|n>"))
                } else {
                    Self::Delete {
                        docid: rest.to_string(),
                    }
                }
            }
            "/todo" | "/todos" => {
                if rest.is_empty() {
                    Self::TodoList
                } else if let Some(target) = rest.strip_prefix("done ") {
                    let t = target.trim();
                    if t.is_empty() {
                        Self::Usage("usage: /todo done <text|#ref>".into())
                    } else {
                        Self::TodoDone(t.to_string())
                    }
                } else {
                    Self::TodoAdd(rest.to_string())
                }
            }
            "/done" => {
                if rest.is_empty() {
                    Self::TodoDonePicker
                } else {
                    Self::TodoDone(rest.to_string())
                }
            }
            "/meet" => {
                if rest.is_empty() {
                    Self::Meet(None)
                } else {
                    Self::Meet(Some(rest.to_string()))
                }
            }
            "/end" => Self::MeetEnd,
            "/cancel" => Self::MeetCancel,
            "/prep" => Self::MeetPrep,
            "/reindex" => Self::Reindex,
            "/recover" => Self::Recover,
            "/home" => {
                if rest.is_empty() {
                    Self::HomeShow
                } else if matches!(rest, "reset" | "--reset") {
                    Self::HomeReset
                } else {
                    Self::HomeSet(rest.to_string())
                }
            }
            "/ext" => {
                let mut ep = rest.split_whitespace();
                let Some(name) = ep.next() else {
                    return Self::Usage("usage: /ext <name> [args...]".into());
                };
                Self::Ext {
                    name: name.to_string(),
                    args: ep.map(str::to_string).collect(),
                }
            }
            other => Self::Unknown(other.to_string()),
        }
    }
}

fn is_edit_docid_token(tok: &str, known_docids: &[String]) -> bool {
    if tok.parse::<usize>().is_ok_and(|n| n >= 1) {
        return true;
    }
    if let Some(hex) = tok.strip_prefix('#') {
        return (4..=16).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    if (4..=16).contains(&tok.len()) && tok.chars().all(|c| c.is_ascii_hexdigit()) {
        let tok_lower = tok.to_ascii_lowercase();
        return known_docids
            .iter()
            .any(|id| id.to_ascii_lowercase().starts_with(&tok_lower));
    }
    false
}

fn refine_edit_command(cmd: ReplCommand, known_docids: &[String]) -> ReplCommand {
    let ReplCommand::EditPage(rest) = cmd else {
        return cmd;
    };
    let mut parts = rest.splitn(2, char::is_whitespace);
    let first = parts.next().unwrap_or("").trim();
    let tail = parts.next().unwrap_or("").trim();
    if is_edit_docid_token(first, &[]) || !is_edit_docid_token(first, known_docids) {
        return ReplCommand::EditPage(rest);
    }
    if tail.is_empty() {
        ReplCommand::EditPrefill(first.to_string())
    } else {
        ReplCommand::Edit {
            docid: first.to_string(),
            body: tail.to_string(),
        }
    }
}

fn resolve_edit_page_if_hex_id<F: FnOnce() -> Blink>(
    cmd: ReplCommand,
    engine: &mut Option<Blink>,
    init_opt: &mut Option<F>,
) -> ReplCommand {
    let ReplCommand::EditPage(ref rest) = cmd else {
        return cmd;
    };
    let mut parts = rest.splitn(2, char::is_whitespace);
    let first = parts.next().unwrap_or("").trim();
    let tail = parts.next().unwrap_or("").trim();
    if !(4..=16).contains(&first.len()) || !first.chars().all(|c| c.is_ascii_hexdigit()) {
        return cmd;
    }
    let eng = get_or_init(engine, init_opt);
    if tail.is_empty() && eng.resolve_node(rest).ok().flatten().is_some() {
        return cmd;
    }
    if eng.substrate().read(&ReadRequest::docid(first, 0)).is_ok()
        || eng.find_checkbox_by_ref(first).ok().flatten().is_some()
    {
        if tail.is_empty() {
            ReplCommand::EditPrefill(first.to_string())
        } else {
            ReplCommand::Edit {
                docid: first.to_string(),
                body: tail.to_string(),
            }
        }
    } else {
        cmd
    }
}

fn parse_get(rest: &str) -> ReplCommand {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    let Some(target) = tokens.first() else {
        return ReplCommand::Usage("usage: /get <#docid|index> [--context N]".into());
    };
    let mut context = 0u32;
    let mut i = 1;
    while i < tokens.len() {
        if tokens[i] == "--context" {
            if let Some(val) = tokens.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                context = val;
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    ReplCommand::Get {
        target: (*target).to_string(),
        context,
    }
}

#[derive(Debug, Clone)]
struct MeetingZoomContext {
    title: String,
    path: PathBuf,
    date: NaiveDate,
    meeting_line: u32,
    section: MeetingSection,
    date_label: String,
    time_label: Option<String>,
    nested_depth: usize,
    created_in_session: bool,
}

#[derive(Debug, Clone)]
enum ReplFocus {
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
enum NavLocation {
    Today,
    Scope(ScopeKind),
    Day(NaiveDate),
    Zoom { path: PathBuf, parent_line: u32 },
    Node(String),
}

#[derive(Debug, Clone)]
struct LastCaptureTarget {
    docid: String,
    path: PathBuf,
    line_start: u32,
    line_end: u32,
    is_daily_entry: bool,
    raw_text: String,
}

#[derive(Debug, Clone)]
enum PendingInlineEdit {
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
enum UndoEntry {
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

struct ReplState {
    today_date: String,
    focus: ReplFocus,
    last_docids: Vec<String>,
    last_todos: Vec<String>,
    last_unlinked: Vec<UnlinkedHit>,
    last_urls: Vec<String>,
    current_node_title: Option<String>,
    last_captured: Option<(String, String)>,
    last_capture: Option<LastCaptureTarget>,
    recent_captures: Vec<LastCaptureTarget>,
    edit_cursor: Option<usize>,
    pending_edit: Option<PendingInlineEdit>,
    zoom_stack: Vec<ReplFocus>,
    undo_stack: Vec<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
    nav_back: Vec<NavLocation>,
    nav_forward: Vec<NavLocation>,
}

impl ReplState {
    fn new(today_date: String) -> Self {
        ReplState {
            today_date,
            focus: ReplFocus::Today,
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
        }
    }

    fn is_in_meeting(&self) -> bool {
        matches!(
            self.focus,
            ReplFocus::Zoom {
                meeting: Some(_),
                ..
            }
        )
    }

    fn meeting_indent(&self) -> Option<usize> {
        match &self.focus {
            ReplFocus::Zoom {
                meeting: Some(m), ..
            } => Some(m.nested_depth),
            _ => None,
        }
    }

    fn refresh_today_label(&mut self) {
        self.today_date = Local::now().format("%b %-d").to_string();
    }

    fn current_nav(&self) -> NavLocation {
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

    fn push_nav_before(&mut self, next: &NavLocation) {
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

    fn record_undo(&mut self, entry: UndoEntry) {
        if self.undo_stack.len() >= 50 {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(entry);
        self.redo_stack.clear();
    }

    fn known_edit_ids(&self) -> Vec<String> {
        let mut ids = Vec::with_capacity(self.last_docids.len() + self.last_todos.len());
        ids.extend(self.last_docids.iter().cloned());
        ids.extend(self.last_todos.iter().cloned());
        ids
    }

    fn resolve_target(&self, raw: &str) -> String {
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

    fn resolve_unlinked(&self, raw: &str) -> Option<&UnlinkedHit> {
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

    fn to_composer_mode(&self) -> ComposerMode {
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

/// Interactive REPL entrypoint that delays engine/config initialization until the first
/// engine-requiring command, so the Open-Right Rail composer appears immediately on start.
pub fn run_prompt_lazy<F>(init_engine: F) -> Result<(), Box<dyn std::error::Error>>
where
    F: FnOnce() -> Blink,
{
    run_prompt_lazy_with_home(None, init_engine)
}

/// Interactive REPL entrypoint with an optional CLI `--home` override, delaying engine/config
/// initialization until the first engine-requiring command.
pub fn run_prompt_lazy_with_home<F>(
    home_override: Option<PathBuf>,
    init_engine: F,
) -> Result<(), Box<dyn std::error::Error>>
where
    F: FnOnce() -> Blink,
{
    #[cfg(any(unix, windows))]
    if io::stdin().is_terminal() && io::stdout().is_terminal() {
        return run_interactive_repl(home_override, init_engine);
    }
    #[cfg(not(any(unix, windows)))]
    let _ = home_override;

    let stdin = io::stdin();
    let stdout = io::stdout();
    run_repl_with_io(stdin.lock(), stdout.lock(), init_engine)
}

#[cfg(any(unix, windows))]
struct SuggestionCache {
    todo_cache: Option<Vec<TodoSuggestion>>,
    meet_cache: Option<Vec<MeetingSuggestion>>,
    cache_epoch: u64,
    todo_epoch: u64,
    meet_epoch: u64,
}

#[cfg(any(unix, windows))]
impl SuggestionCache {
    fn new() -> Self {
        Self {
            todo_cache: None,
            meet_cache: None,
            cache_epoch: 0,
            todo_epoch: 0,
            meet_epoch: 0,
        }
    }

    fn invalidate(&mut self) {
        self.cache_epoch = self.cache_epoch.wrapping_add(1);
        self.todo_cache = None;
        self.meet_cache = None;
    }
}

#[cfg(any(unix, windows))]
struct HistoryLog {
    last_encoded: Option<String>,
    primed: bool,
}

#[cfg(any(unix, windows))]
impl HistoryLog {
    fn new() -> Self {
        Self {
            last_encoded: None,
            primed: false,
        }
    }

    fn note_loaded(&mut self, entries: &[String]) {
        self.last_encoded = entries.last().map(|entry| escape_history_line(entry));
        self.primed = true;
    }

    fn load(&mut self, path: &Path) -> Vec<String> {
        let entries = load_history_file(path);
        self.note_loaded(&entries);
        entries
    }

    fn append_if_new(&mut self, path: &Path, entry: &str) -> io::Result<()> {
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
struct InteractiveCallbacks<'a, F> {
    engine: &'a mut Option<Blink>,
    init_opt: &'a mut Option<F>,
    suggestions: &'a mut SuggestionCache,
    history: &'a mut HistoryLog,
}

#[cfg(any(unix, windows))]
impl<F> ComposerCallbacks for InteractiveCallbacks<'_, F>
where
    F: FnOnce() -> Blink,
{
    fn load_history(&mut self) -> Vec<String> {
        let eng = get_or_init(self.engine, self.init_opt);
        self.history.load(&eng.paths().state().join("history"))
    }

    fn live_search(&mut self, query: &str) -> Vec<SearchPopupItem> {
        let eng = get_or_init(self.engine, self.init_opt);
        let mut items = scope::search_notes(eng, query, 3, 6);
        items.truncate(6);
        items
    }

    fn scope_note_search(&mut self, query: &str) -> Vec<SearchPopupItem> {
        let eng = get_or_init(self.engine, self.init_opt);
        scope::search_notes(eng, query, 10, 20)
    }

    fn suggest_nodes(&mut self, query: &str) -> Vec<NodeSummary> {
        let eng = get_or_init(self.engine, self.init_opt);
        eng.list_nodes(query, 6).unwrap_or_default()
    }

    fn suggest_open_todos(&mut self, query: &str) -> Vec<TodoSuggestion> {
        let epoch = self.suggestions.cache_epoch;
        if self.suggestions.todo_cache.is_none() || self.suggestions.todo_epoch != epoch {
            let eng = get_or_init(self.engine, self.init_opt);
            let items = eng
                .list_open_checkboxes(CheckboxListOptions::default())
                .unwrap_or_default();
            self.suggestions.todo_cache = Some(
                items
                    .into_iter()
                    .map(|item| {
                        let date_label = item
                            .path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        TodoSuggestion {
                            ref_id: item.ref_id,
                            text: item.text,
                            date_label,
                        }
                    })
                    .collect(),
            );
            self.suggestions.todo_epoch = epoch;
        }
        filter_cached_todos(self.suggestions.todo_cache.as_deref().unwrap_or(&[]), query)
    }

    fn meet_suggestions(&mut self, query: &str) -> Vec<MeetingSuggestion> {
        let epoch = self.suggestions.cache_epoch;
        if self.suggestions.meet_cache.is_none() || self.suggestions.meet_epoch != epoch {
            let eng = get_or_init(self.engine, self.init_opt);
            self.suggestions.meet_cache =
                Some(eng.list_meeting_suggestions("", Local::now().date_naive()));
            self.suggestions.meet_epoch = epoch;
        }
        filter_cached_meetings(self.suggestions.meet_cache.as_deref().unwrap_or(&[]), query)
    }
}

#[cfg(any(unix, windows))]
fn filter_cached_todos(items: &[TodoSuggestion], query: &str) -> Vec<TodoSuggestion> {
    let needle = query.trim().to_ascii_lowercase();
    let words: Vec<&str> = needle.split_whitespace().collect();
    items
        .iter()
        .filter(|item| {
            if words.is_empty() {
                return true;
            }
            let lower = item.text.to_ascii_lowercase();
            words.iter().all(|word| lower.contains(word))
        })
        .take(20)
        .cloned()
        .collect()
}

#[cfg(any(unix, windows))]
fn filter_cached_meetings(items: &[MeetingSuggestion], query: &str) -> Vec<MeetingSuggestion> {
    let words: Vec<String> = meeting::normalize_meeting_key(query)
        .split_whitespace()
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    items
        .iter()
        .filter(|item| {
            if words.is_empty() {
                return true;
            }
            let hay = meeting::normalize_meeting_key(&format!(
                "{} {} {} {}",
                item.display_title, item.raw_title, item.date_label, item.meta
            ));
            words.iter().all(|word| hay.contains(word))
        })
        .cloned()
        .collect()
}

#[cfg(any(unix, windows))]
fn run_interactive_repl<F>(
    home_override: Option<PathBuf>,
    init_engine: F,
) -> Result<(), Box<dyn std::error::Error>>
where
    F: FnOnce() -> Blink,
{
    INTERACTIVE_SYNC_TTL.with(|flag| flag.set(true));
    let _ttl_guard = InteractiveTtlGuard;

    let today_label = Local::now().format("%b %-d").to_string();
    let mut raw_tty = RawTerminal::enter()?;
    let mut stdout = io::stdout();
    let mut renderer = FrameRenderer::new();
    let mut composer = ComposerState::new(today_label.clone());

    let mut init_opt = Some(init_engine);
    let mut engine: Option<Blink> = None;
    let mut state = ReplState::new(today_label);
    let use_color = std::env::var_os("NO_COLOR").is_none();

    let probe_paths = home_override
        .as_deref()
        .map(|h| AppPaths::from_home(h.to_path_buf()))
        .unwrap_or_default();
    let today = Local::now().date_naive();
    let today_file = probe_paths.notebook_paths().daily_file_for(today);
    if today_file.exists() {
        if let Ok(text) = fs::read_to_string(&today_file) {
            let _ = render_today_file_preview(
                &mut stdout,
                &mut state,
                today,
                &today_file,
                &text,
                use_color,
            );
        }
    }

    let mut suggestions = SuggestionCache::new();
    let mut history = HistoryLog::new();

    // Today's file, if present, is one read. SQLite stays closed until the first command.
    render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;

    let mut pending_key: Option<KeyEvent> = None;

    loop {
        let Some(raw_key) = (match pending_key.take() {
            Some(k) => Some(k),
            None => read_key_event()?,
        }) else {
            renderer.clear(&mut stdout)?;
            break;
        };

        let key = match raw_key {
            KeyEvent::Char(first_ch)
                if has_pending_input()
                    && !(first_ch == ' '
                        && composer.buffer.is_empty()
                        && composer.scope.is_some()) =>
            {
                let mut burst = String::with_capacity(64);
                burst.push(first_ch);
                while burst.len() < 4096 && has_pending_input() {
                    match read_key_event()? {
                        Some(KeyEvent::Char(ch)) => burst.push(ch),
                        Some(other) => {
                            pending_key = Some(other);
                            break;
                        }
                        None => break,
                    }
                }
                if burst.chars().nth(1).is_some() {
                    KeyEvent::TypeBurst(burst)
                } else {
                    KeyEvent::Char(first_ch)
                }
            }
            other => other,
        };

        let outcome = {
            let mut cb = InteractiveCallbacks {
                engine: &mut engine,
                init_opt: &mut init_opt,
                suggestions: &mut suggestions,
                history: &mut history,
            };
            composer.apply_key(key, &mut cb)
        };

        match outcome {
            ComposerOutcome::Continue => {
                if pending_key.is_none() && !has_pending_input() {
                    render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
                }
            }
            ComposerOutcome::RedrawFull => {
                renderer.clear(&mut stdout)?;
                write!(stdout, "\x1b[3J\x1b[2J\x1b[H")?;
                stdout.flush()?;
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::Exit => {
                renderer.clear(&mut stdout)?;
                break;
            }
            ComposerOutcome::ExitScope => {
                state.push_nav_before(&NavLocation::Today);
                state.focus = ReplFocus::Today;
                composer.set_mode(state.to_composer_mode());
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::ScopeToggleShowCompleted => {
                let mut cb = InteractiveCallbacks {
                    engine: &mut engine,
                    init_opt: &mut init_opt,
                    suggestions: &mut suggestions,
                    history: &mut history,
                };
                scope::toggle_completed(&mut composer, &mut cb);
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::ScopeDeleteTask { ref_id } => {
                let mut cb = InteractiveCallbacks {
                    engine: &mut engine,
                    init_opt: &mut init_opt,
                    suggestions: &mut suggestions,
                    history: &mut history,
                };
                if let Err(err) = scope::delete_task(&mut state, &mut composer, &mut cb, &ref_id) {
                    composer.notice = Some(err.to_string());
                }
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            outcome @ (ComposerOutcome::ScopeToggleTask { .. }
            | ComposerOutcome::ScopeDeferTask { .. }
            | ComposerOutcome::ScopeSetTaskPriority { .. }
            | ComposerOutcome::ScopeMoveTask { .. }
            | ComposerOutcome::ScopeEditItem(_)
            | ComposerOutcome::ScopeOpenLink(_)
            | ComposerOutcome::ScopeCapture { .. }) => {
                let mut cb = InteractiveCallbacks {
                    engine: &mut engine,
                    init_opt: &mut init_opt,
                    suggestions: &mut suggestions,
                    history: &mut history,
                };
                let result = match outcome {
                    ComposerOutcome::ScopeToggleTask { ref_id } => {
                        scope::toggle(&mut state, &mut composer, &mut cb, &ref_id)
                    }
                    ComposerOutcome::ScopeDeferTask { ref_id, date } => {
                        scope::defer_task(&mut state, &mut composer, &mut cb, &ref_id, date)
                    }
                    ComposerOutcome::ScopeSetTaskPriority { ref_id, priority } => {
                        scope::prioritize(&mut state, &mut composer, &mut cb, &ref_id, priority)
                    }
                    ComposerOutcome::ScopeMoveTask { ref_id, delta } => {
                        scope::move_task(&mut state, &mut composer, &mut cb, &ref_id, delta)
                    }
                    ComposerOutcome::ScopeEditItem(target) => {
                        scope::edit(&mut state, &mut composer, &mut cb, target)
                    }
                    ComposerOutcome::ScopeOpenLink(url) => open_url_in_browser(&url)
                        .map(|()| {
                            composer.notice = Some(format!("opened {url}"));
                        })
                        .map_err(Into::into),
                    ComposerOutcome::ScopeCapture { kind, text } => {
                        scope::capture(&mut state, &mut composer, &mut cb, kind, &text)
                    }
                    _ => unreachable!(),
                };
                if let Err(err) = result {
                    composer.notice = Some(err.to_string());
                }
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::OpenMeeting {
                path,
                meeting_line,
                section,
            } => {
                renderer.clear(&mut stdout)?;
                write!(stdout, "\x1b]133;C\x07")?;
                let eng = get_or_init(&mut engine, &mut init_opt);
                if let Err(err) = open_existing_meeting_at(
                    &mut stdout,
                    &mut state,
                    eng,
                    &path,
                    meeting_line,
                    section,
                    use_color,
                ) {
                    writeln!(stdout, "error: {err}")?;
                }
                write!(stdout, "\x1b]133;D\x07")?;
                composer.set_mode(state.to_composer_mode());
                suggestions.invalidate();
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::OpenSearchHit(item) => {
                renderer.clear(&mut stdout)?;
                match item.kind {
                    SearchItemKind::Node => {
                        execute_normal_command(
                            &mut stdout,
                            &mut state,
                            &mut engine,
                            &mut init_opt,
                            ReplCommand::OpenNode(item.title),
                            true,
                            use_color,
                        )?;
                    }
                    SearchItemKind::Block => {
                        if let Err(err) = focus_search_block(
                            &mut stdout,
                            &mut state,
                            &mut engine,
                            &mut init_opt,
                            &item,
                            use_color,
                        ) {
                            writeln!(stdout, "error: {err}")?;
                        }
                    }
                }
                scope::sync_focus(
                    &state,
                    &mut composer,
                    &mut InteractiveCallbacks {
                        engine: &mut engine,
                        init_opt: &mut init_opt,
                        suggestions: &mut suggestions,
                        history: &mut history,
                    },
                );
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::EditSearchHit(item) => {
                let read_res = {
                    let eng = get_or_init(&mut engine, &mut init_opt);
                    eng.substrate().read(&ReadRequest::docid(&item.docid, 0))
                };
                match read_res {
                    Ok(res) => {
                        let mut cb = InteractiveCallbacks {
                            engine: &mut engine,
                            init_opt: &mut init_opt,
                            suggestions: &mut suggestions,
                            history: &mut history,
                        };
                        let _ = open_inline_edit_from_read(
                            &mut state,
                            &res,
                            &item.docid,
                            &mut composer,
                            &mut cb,
                        );
                    }
                    Err(err) => composer.notice = Some(err.to_string()),
                }
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::EditLast => {
                let mut cb = InteractiveCallbacks {
                    engine: &mut engine,
                    init_opt: &mut init_opt,
                    suggestions: &mut suggestions,
                    history: &mut history,
                };
                open_inline_edit_last(&mut state, &mut composer, &mut cb);
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::CommitEdit(new_text) => {
                renderer.clear(&mut stdout)?;
                write!(stdout, "\x1b]133;C\x07")?;
                match commit_inline_edit(
                    &mut stdout,
                    &mut state,
                    &mut engine,
                    &mut init_opt,
                    &new_text,
                    use_color,
                ) {
                    Ok(notice_opt) => {
                        let mut cb = InteractiveCallbacks {
                            engine: &mut engine,
                            init_opt: &mut init_opt,
                            suggestions: &mut suggestions,
                            history: &mut history,
                        };
                        if let Some(panel) = &composer.scope {
                            let mut selected = panel.selected_id();
                            if notice_opt.is_none() && panel.kind() == ScopeKind::Notes {
                                if let Some(last) = &state.last_capture {
                                    selected = Some(ScopeItemId::Note {
                                        kind: SearchItemKind::Block,
                                        key: last.docid.clone(),
                                    });
                                }
                            }
                            scope::refresh(&mut composer, &mut cb, selected);
                        } else {
                            composer.set_mode(state.to_composer_mode());
                        }
                        if let Some(msg) = notice_opt {
                            composer.notice = Some(msg);
                        }
                    }
                    Err(err) => writeln!(stdout, "error: {err}")?,
                }
                suggestions.invalidate();
                write!(stdout, "\x1b]133;D\x07")?;
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::CancelEdit => {
                state.pending_edit = None;
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::IndentLast => {
                indent_last_target(&mut state, &mut engine, &mut init_opt, &mut composer);
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::OutdentFocus => {
                outdent_current_focus(&mut state, &mut composer);
                if matches!(state.focus, ReplFocus::Scope(_)) {
                    scope::sync_focus(
                        &state,
                        &mut composer,
                        &mut InteractiveCallbacks {
                            engine: &mut engine,
                            init_opt: &mut init_opt,
                            suggestions: &mut suggestions,
                            history: &mut history,
                        },
                    );
                }
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::OpenEditor(draft) => {
                renderer.clear(&mut stdout)?;
                raw_tty.suspend();
                let edit_res = open_external_editor_from_repl(
                    &mut stdout,
                    &mut state,
                    &mut engine,
                    &mut init_opt,
                    &draft,
                    use_color,
                );
                let _ = raw_tty.resume();
                if let Err(err) = edit_res {
                    writeln!(stdout, "error: {err}")?;
                }
                suggestions.invalidate();
                if let Some(panel) = &composer.scope {
                    let selected = panel.selected_id();
                    scope::refresh(
                        &mut composer,
                        &mut InteractiveCallbacks {
                            engine: &mut engine,
                            init_opt: &mut init_opt,
                            suggestions: &mut suggestions,
                            history: &mut history,
                        },
                        selected,
                    );
                } else {
                    composer.set_mode(state.to_composer_mode());
                }
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::UndoLast => {
                renderer.clear(&mut stdout)?;
                let eng = get_or_init(&mut engine, &mut init_opt);
                match perform_undo(&mut state, eng) {
                    Ok(Some(res)) => {
                        if let Some(draft) = res.restore_draft {
                            composer.set_draft(draft);
                            composer.notice = Some(format!("{} back into editor", res.message));
                        } else {
                            composer.notice = Some(res.message);
                        }
                    }
                    Ok(None) => {
                        composer.notice = Some("nothing to undo".into());
                    }
                    Err(err) => writeln!(stdout, "error: {err}")?,
                }
                suggestions.invalidate();
                if composer.scope.is_some() {
                    let selected = composer
                        .scope
                        .as_ref()
                        .and_then(|panel| panel.selected_id());
                    scope::refresh(
                        &mut composer,
                        &mut InteractiveCallbacks {
                            engine: &mut engine,
                            init_opt: &mut init_opt,
                            suggestions: &mut suggestions,
                            history: &mut history,
                        },
                        selected,
                    );
                }
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::NavBack => {
                renderer.clear(&mut stdout)?;
                execute_normal_command(
                    &mut stdout,
                    &mut state,
                    &mut engine,
                    &mut init_opt,
                    ReplCommand::Back,
                    true,
                    use_color,
                )?;
                scope::sync_focus(
                    &state,
                    &mut composer,
                    &mut InteractiveCallbacks {
                        engine: &mut engine,
                        init_opt: &mut init_opt,
                        suggestions: &mut suggestions,
                        history: &mut history,
                    },
                );
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::NavForward => {
                renderer.clear(&mut stdout)?;
                execute_normal_command(
                    &mut stdout,
                    &mut state,
                    &mut engine,
                    &mut init_opt,
                    ReplCommand::Forward,
                    true,
                    use_color,
                )?;
                scope::sync_focus(
                    &state,
                    &mut composer,
                    &mut InteractiveCallbacks {
                        engine: &mut engine,
                        init_opt: &mut init_opt,
                        suggestions: &mut suggestions,
                        history: &mut history,
                    },
                );
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::ForceCapture(text) => {
                renderer.clear(&mut stdout)?;
                write!(stdout, "\x1b]133;C\x07")?;
                composer.push_history(&text);
                execute_normal_command(
                    &mut stdout,
                    &mut state,
                    &mut engine,
                    &mut init_opt,
                    ReplCommand::Capture(text.clone()),
                    true,
                    use_color,
                )?;
                if let Some(eng) = engine.as_ref() {
                    let _ = history.append_if_new(&eng.paths().state().join("history"), &text);
                }
                suggestions.invalidate();
                write!(stdout, "\x1b]133;D\x07")?;
                if composer.done_items.is_empty()
                    && composer.meet_items.is_empty()
                    && !composer.is_inline_editing()
                {
                    composer.set_mode(state.to_composer_mode());
                }
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
            ComposerOutcome::Submit(line) => {
                renderer.clear(&mut stdout)?;
                write!(stdout, "\x1b]133;C\x07")?;

                let parsed = resolve_edit_page_if_hex_id(
                    refine_edit_command(
                        match ReplCommand::parse(&line) {
                            ReplCommand::TodoList => ReplCommand::EnterScope {
                                kind: ScopeKind::Tasks,
                                query: String::new(),
                            },
                            ReplCommand::Links(query) => ReplCommand::EnterScope {
                                kind: ScopeKind::Links,
                                query,
                            },
                            other => other,
                        },
                        &state.known_edit_ids(),
                    ),
                    &mut engine,
                    &mut init_opt,
                );
                if !matches!(
                    parsed,
                    ReplCommand::Noop | ReplCommand::Quit | ReplCommand::Clear
                ) {
                    composer.push_history(&line);
                    if let Some(eng) = engine.as_ref() {
                        let _ = history.append_if_new(&eng.paths().state().join("history"), &line);
                    }
                }
                if !matches!(
                    parsed,
                    ReplCommand::Noop
                        | ReplCommand::Capture(_)
                        | ReplCommand::Omnibar(_)
                        | ReplCommand::SearchInteractive
                        | ReplCommand::Clear
                        | ReplCommand::Quit
                ) && !line.trim().is_empty()
                {
                    let meet_indent = state.meeting_indent().map(|d| {
                        if line.trim_start().starts_with('/') {
                            0
                        } else {
                            d
                        }
                    });
                    echo_submitted_command(&mut stdout, &line, meet_indent, use_color)?;
                }
                let should_quit = match parsed {
                    ReplCommand::Clear => {
                        write!(stdout, "\x1b[3J\x1b[2J\x1b[H")?;
                        stdout.flush()?;
                        false
                    }
                    ReplCommand::SearchInteractive => {
                        if matches!(state.focus, ReplFocus::Scope(_)) {
                            state.push_nav_before(&NavLocation::Today);
                            state.focus = ReplFocus::Today;
                        }
                        composer.set_mode(state.to_composer_mode());
                        composer.open_live_search();
                        false
                    }
                    ReplCommand::Unzoom => {
                        outdent_current_focus(&mut state, &mut composer);
                        false
                    }
                    ReplCommand::EnterScope { kind, query }
                        if kind == ScopeKind::Notes
                            && query.trim().is_empty()
                            && state.is_in_meeting() =>
                    {
                        let eng = get_or_init(&mut engine, &mut init_opt);
                        if let Err(err) = switch_meeting_section(
                            &mut stdout,
                            &mut state,
                            eng,
                            MeetingSection::Notes,
                            use_color,
                        ) {
                            writeln!(stdout, "error: {err}")?;
                        }
                        composer.set_mode(state.to_composer_mode());
                        suggestions.invalidate();
                        false
                    }
                    ReplCommand::EnterScope { kind, query } => {
                        state.push_nav_before(&NavLocation::Scope(kind));
                        state.focus = ReplFocus::Scope(kind);
                        scope::enter(
                            &mut composer,
                            &mut InteractiveCallbacks {
                                engine: &mut engine,
                                init_opt: &mut init_opt,
                                suggestions: &mut suggestions,
                                history: &mut history,
                            },
                            kind,
                            query,
                        );
                        false
                    }
                    ReplCommand::Help => {
                        if state.is_in_meeting() {
                            write_meeting_help(&mut stdout, use_color)?;
                        } else {
                            print_interactive_help(&mut stdout, use_color, term_width())?;
                        }
                        false
                    }
                    ReplCommand::Ext { ref name, ref args } => {
                        raw_tty.suspend();
                        let res = ext::run_external_with_context(
                            name,
                            args,
                            engine.as_ref().map(|e| e.paths().root.as_path()),
                            engine.as_ref().map(|e| e.paths().notebook_name.as_str()),
                        );
                        let _ = raw_tty.resume();
                        if let Err(err) = res {
                            writeln!(stdout, "error: {err}")?;
                        }
                        false
                    }
                    ReplCommand::EditCurrent => {
                        raw_tty.suspend();
                        let res = edit_target_in_editor(
                            &mut stdout,
                            &mut state,
                            &mut engine,
                            &mut init_opt,
                            None,
                            use_color,
                        );
                        let _ = raw_tty.resume();
                        if let Err(err) = res {
                            writeln!(stdout, "error: {err}")?;
                        }
                        suggestions.invalidate();
                        false
                    }
                    ReplCommand::EditPage(ref target) => {
                        raw_tty.suspend();
                        let res = edit_target_in_editor(
                            &mut stdout,
                            &mut state,
                            &mut engine,
                            &mut init_opt,
                            Some(target),
                            use_color,
                        );
                        let _ = raw_tty.resume();
                        if let Err(err) = res {
                            writeln!(stdout, "error: {err}")?;
                        }
                        suggestions.invalidate();
                        false
                    }
                    ReplCommand::EditPrefill(ref target) => {
                        let resolved = state.resolve_target(target);
                        let mut cb = InteractiveCallbacks {
                            engine: &mut engine,
                            init_opt: &mut init_opt,
                            suggestions: &mut suggestions,
                            history: &mut history,
                        };
                        let eng = get_or_init(cb.engine, cb.init_opt);
                        let read_res = eng.substrate().read(&ReadRequest::docid(&resolved, 0));
                        match read_res {
                            Ok(res) => {
                                let _ = open_inline_edit_from_read(
                                    &mut state,
                                    &res,
                                    &resolved,
                                    &mut composer,
                                    &mut cb,
                                );
                            }
                            Err(err) => match eng.find_checkbox_by_ref(&resolved) {
                                Ok(Some(task)) => match eng.substrate().read(
                                    &ReadRequest::line_range(&task.path, task.line, task.line, 0),
                                ) {
                                    Ok(read) => {
                                        let label = format!(
                                            "#{}",
                                            task.ref_id.chars().take(6).collect::<String>()
                                        );
                                        open_inline_edit_range_body(
                                            &mut state,
                                            &task.path,
                                            task.line..=task.line,
                                            read.body,
                                            label,
                                            &mut composer,
                                            &mut cb,
                                        );
                                    }
                                    Err(read_err) => writeln!(stdout, "error: {read_err}")?,
                                },
                                _ => writeln!(stdout, "error: {err}")?,
                            },
                        }
                        false
                    }
                    ReplCommand::TodoDonePicker => {
                        let mut cb = InteractiveCallbacks {
                            engine: &mut engine,
                            init_opt: &mut init_opt,
                            suggestions: &mut suggestions,
                            history: &mut history,
                        };
                        if !composer.open_done_picker(&mut cb) {
                            writeln!(stdout, "no open items")?;
                        }
                        false
                    }
                    ReplCommand::Meet(None) => {
                        let items = {
                            let mut cb = InteractiveCallbacks {
                                engine: &mut engine,
                                init_opt: &mut init_opt,
                                suggestions: &mut suggestions,
                                history: &mut history,
                            };
                            cb.meet_suggestions("")
                        };
                        if !composer.open_meet_picker(items) {
                            execute_normal_command(
                                &mut stdout,
                                &mut state,
                                &mut engine,
                                &mut init_opt,
                                ReplCommand::Meet(Some("Session".into())),
                                true,
                                use_color,
                            )?;
                            suggestions.invalidate();
                        }
                        false
                    }
                    ReplCommand::TemplateNew(ref name) => {
                        let eng = get_or_init(&mut engine, &mut init_opt);
                        match eng.create_template(name) {
                            Ok(path) => {
                                raw_tty.suspend();
                                let status = spawn_editor(&path);
                                let _ = raw_tty.resume();
                                match status {
                                    Ok(st) if st.success() => {
                                        writeln!(stdout, "\u{2713} template {name}")?;
                                    }
                                    _ => writeln!(stdout, "error: editor exited with error")?,
                                }
                            }
                            Err(err) => writeln!(stdout, "error: {err}")?,
                        }
                        false
                    }
                    ReplCommand::TemplateUse(ref name) => {
                        let eng = get_or_init(&mut engine, &mut init_opt);
                        match eng.load_template(name) {
                            Ok(Some((_, raw))) => {
                                let (expanded, cursor_pos) =
                                    templates::render_template(&raw, Local::now());
                                composer.set_draft_with_cursor(expanded, cursor_pos);
                            }
                            Ok(None) => {
                                writeln!(stdout, "template `{name}` not found (run /template)")?;
                            }
                            Err(err) => writeln!(stdout, "error: {err}")?,
                        }
                        false
                    }
                    other => {
                        let skip_refresh = skips_scope_refresh(&other);
                        let mutates = command_mutates_vault(&other);
                        let was_scope = state.current_nav();
                        let quit = execute_normal_command(
                            &mut stdout,
                            &mut state,
                            &mut engine,
                            &mut init_opt,
                            other,
                            true,
                            use_color,
                        )?;
                        if mutates {
                            suggestions.invalidate();
                        }
                        if !quit
                            && !skip_refresh
                            && matches!(state.focus, ReplFocus::Scope(_))
                            && was_scope == state.current_nav()
                            && composer.scope.is_some()
                        {
                            let selected = composer
                                .scope
                                .as_ref()
                                .and_then(|panel| panel.selected_id());
                            scope::refresh(
                                &mut composer,
                                &mut InteractiveCallbacks {
                                    engine: &mut engine,
                                    init_opt: &mut init_opt,
                                    suggestions: &mut suggestions,
                                    history: &mut history,
                                },
                                selected,
                            );
                        }
                        if !quit && !line.trim().is_empty() {
                            if let Some(eng) = engine.as_ref() {
                                let _ = history
                                    .append_if_new(&eng.paths().state().join("history"), &line);
                            }
                        }
                        quit
                    }
                };

                if should_quit {
                    break;
                }

                write!(stdout, "\x1b]133;D\x07")?;
                if composer.done_items.is_empty()
                    && composer.meet_items.is_empty()
                    && !composer.is_inline_editing()
                    && !composer.is_explicit_search()
                {
                    if state.is_in_meeting() && composer.scope.is_some() {
                        composer.set_mode(state.to_composer_mode());
                    } else {
                        scope::sync_focus(
                            &state,
                            &mut composer,
                            &mut InteractiveCallbacks {
                                engine: &mut engine,
                                init_opt: &mut init_opt,
                                suggestions: &mut suggestions,
                                history: &mut history,
                            },
                        );
                    }
                }
                render_composer(&mut renderer, &mut stdout, &mut composer, &mut state)?;
            }
        }
    }

    Ok(())
}

#[cfg(any(unix, windows))]
fn render_composer(
    renderer: &mut FrameRenderer,
    stdout: &mut impl Write,
    composer: &mut ComposerState,
    state: &mut ReplState,
) -> io::Result<()> {
    state.refresh_today_label();
    composer.set_has_undo(!state.undo_stack.is_empty());
    if let Some(urls) = scope::current_link_urls(composer) {
        state.last_urls = urls;
    }
    if let ComposerMode::Today { ref mut date } = composer.mode {
        if *date != state.today_date {
            *date = state.today_date.clone();
        }
    }
    let (cols, rows) = term_size();
    composer.set_terminal_height(rows);
    renderer.render_with_height(stdout, composer, cols, rows)
}

/// Testable line-oriented REPL loop (used when stdin/stdout are piped or in integration tests).
pub fn run_repl_with_io<R, W, F>(
    reader: R,
    mut writer: W,
    init_engine: F,
) -> Result<(), Box<dyn std::error::Error>>
where
    R: BufRead,
    W: Write,
    F: FnOnce() -> Blink,
{
    // Critical path: emit prompt immediately before touching config, Markdown, recovery, or SQLite.
    write!(writer, "{PROMPT_STR}")?;
    writer.flush()?;

    let mut init_opt = Some(init_engine);
    let mut engine: Option<Blink> = None;
    let mut state = ReplState::new(Local::now().format("%Y-%m-%d").to_string());

    for line in reader.lines() {
        let line = line?;
        let cmd = ReplCommand::parse(&line);
        let should_quit = execute_normal_command(
            &mut writer,
            &mut state,
            &mut engine,
            &mut init_opt,
            cmd,
            false,
            false,
        )?;

        if should_quit {
            break;
        }

        let prompt = if state.is_in_meeting() {
            MEET_PROMPT_STR
        } else {
            PROMPT_STR
        };
        write!(writer, "{prompt}")?;
        writer.flush()?;
    }

    Ok(())
}

fn execute_normal_command<W, F>(
    writer: &mut W,
    state: &mut ReplState,
    engine: &mut Option<Blink>,
    init_opt: &mut Option<F>,
    cmd: ReplCommand,
    interactive: bool,
    use_color: bool,
) -> Result<bool, Box<dyn std::error::Error>>
where
    W: Write,
    F: FnOnce() -> Blink,
{
    let cmd = resolve_edit_page_if_hex_id(
        refine_edit_command(cmd, &state.known_edit_ids()),
        engine,
        init_opt,
    );
    match cmd {
        ReplCommand::Noop | ReplCommand::Clear => {}
        ReplCommand::Quit => return Ok(true),
        ReplCommand::SearchInteractive => {
            writeln!(writer, "usage: /search <query>")?;
        }
        ReplCommand::Help => {
            if state.is_in_meeting() {
                write_meeting_help(writer, use_color)?;
            } else {
                writeln!(
                    writer,
                    "capture text | //escape | ?search | /page [name] | /today | /day <date> | /recent | /search <q> | /tasks [q] | /links [q] | /notes [q] | /zoom <#id|n> | /promote <#id|n> | /connect <u1> | /todo | /done | /edit | /rm | /undo | /meet | /quit"
                )?;
            }
        }
        ReplCommand::Omnibar(text) => {
            if !matches!(state.focus, ReplFocus::Today) {
                capture_into_focus(
                    writer,
                    state,
                    engine,
                    init_opt,
                    &text,
                    interactive,
                    use_color,
                )?;
            } else if let Some(page) = extract_bare_wikilink(&text) {
                let page_owned = page.to_string();
                if interactive {
                    echo_submitted_command(writer, &text, None, use_color)?;
                }
                let today = Local::now().date_naive();
                let eng = get_or_init(engine, init_opt);
                if let Some(date) = dates::parse_date_expr(&page_owned, today) {
                    state.push_nav_before(&NavLocation::Day(date));
                    focus_and_render_day(writer, state, eng, date, today, use_color)?;
                } else {
                    open_and_focus_node(writer, state, eng, &page_owned, true, use_color)?;
                }
            } else if let Some(node_key) = crate::engine::is_single_tag_query(&text)
                .or_else(|| crate::engine::is_single_mention_query(&text))
            {
                let eng = get_or_init(engine, init_opt);
                match eng.resolve_node(node_key) {
                    Ok(Some(node)) => {
                        if interactive {
                            echo_submitted_command(writer, &text, None, use_color)?;
                        }
                        open_and_focus_node(writer, state, eng, &node.title, true, use_color)?;
                    }
                    Ok(None) => {
                        capture_into_focus(
                            writer,
                            state,
                            engine,
                            init_opt,
                            &text,
                            interactive,
                            use_color,
                        )?;
                    }
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            } else {
                capture_into_focus(
                    writer,
                    state,
                    engine,
                    init_opt,
                    &text,
                    interactive,
                    use_color,
                )?;
            }
        }
        ReplCommand::Capture(text) => {
            capture_into_focus(
                writer,
                state,
                engine,
                init_opt,
                &text,
                interactive,
                use_color,
            )?;
        }
        ReplCommand::Today => {
            let today = Local::now().date_naive();
            state.push_nav_before(&NavLocation::Today);
            let eng = get_or_init(engine, init_opt);
            focus_and_render_day(writer, state, eng, today, today, use_color)?;
        }
        ReplCommand::Day(expr) => {
            let today = Local::now().date_naive();
            let Some(date) = dates::parse_date_expr(&expr, today) else {
                writeln!(
                    writer,
                    "could not parse date `{expr}` (try tomorrow, 2026-12-10, Dec 10, +3d)"
                )?;
                return Ok(false);
            };
            let nav = if date == today {
                NavLocation::Today
            } else {
                NavLocation::Day(date)
            };
            state.push_nav_before(&nav);
            let eng = get_or_init(engine, init_opt);
            focus_and_render_day(writer, state, eng, date, today, use_color)?;
        }
        ReplCommand::Links(query) => {
            let eng = get_or_init(engine, init_opt);
            match eng.list_links(&query, 20) {
                Ok(links) => {
                    state.last_urls.clear();
                    if links.is_empty() {
                        writeln!(writer, "no saved links")?;
                    } else {
                        let (dim, cyan, reset) = if use_color {
                            ("\x1b[2m", "\x1b[36m", "\x1b[0m")
                        } else {
                            ("", "", "")
                        };
                        for (idx, item) in links.iter().enumerate() {
                            state.last_urls.push(item.url.clone());
                            let label = item
                                .label
                                .as_deref()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(item.context.as_str());
                            if label.is_empty() {
                                writeln!(
                                    writer,
                                    "  [{}] {cyan}{}{reset}  {dim}{}{reset}",
                                    idx + 1,
                                    item.url,
                                    item.source_label
                                )?;
                            } else {
                                writeln!(
                                    writer,
                                    "  [{}] {}  {cyan}{}{reset}  {dim}{}{reset}",
                                    idx + 1,
                                    label,
                                    item.url,
                                    item.source_label
                                )?;
                            }
                        }
                    }
                }
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::EnterScope { kind, query } => {
            if kind == ScopeKind::Notes && query.trim().is_empty() && state.is_in_meeting() {
                let eng = get_or_init(engine, init_opt);
                switch_meeting_section(writer, state, eng, MeetingSection::Notes, use_color)?;
            } else if interactive {
                state.push_nav_before(&NavLocation::Scope(kind));
                state.focus = ReplFocus::Scope(kind);
            } else {
                let eng = get_or_init(engine, init_opt);
                scope::print_scope(writer, state, eng, kind, &query, use_color)?;
            }
        }
        ReplCommand::OpenUrl(raw) => {
            let idx = raw.trim().parse::<usize>().ok().filter(|n| *n >= 1);
            let url = idx.and_then(|n| state.last_urls.get(n - 1)).cloned();
            let Some(url) = url else {
                writeln!(writer, "no URL #{raw} in view (run /links first)")?;
                return Ok(false);
            };
            if let Err(err) = open_url_in_browser(&url) {
                writeln!(writer, "error: {err}")?;
            } else {
                writeln!(writer, "opened {url}")?;
            }
        }
        ReplCommand::OpenNode(target) => {
            let eng = get_or_init(engine, init_opt);
            open_and_focus_node(writer, state, eng, &target, true, use_color)?;
        }
        ReplCommand::Zoom(target_opt) => {
            let eng = get_or_init(engine, init_opt);
            let Some(docid) = resolve_zoom_docid(eng, state, target_opt.as_deref()) else {
                writeln!(
                    writer,
                    "usage: /zoom [#id|n] (capture or list an item first)"
                )?;
                return Ok(false);
            };
            match eng.substrate().read(&ReadRequest::docid(&docid, 0)) {
                Ok(res) => {
                    let preview = extract_title(&res.body);
                    let date_label = res
                        .path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("note")
                        .to_string();
                    state.push_nav_before(&NavLocation::Zoom {
                        path: res.path.clone(),
                        parent_line: res.line_start,
                    });
                    state.zoom_stack.push(state.focus.clone());
                    writeln!(writer, "zoom: {} (#{docid})", preview)?;
                    let (dim, reset) = if use_color {
                        ("\x1b[2m", "\x1b[0m")
                    } else {
                        ("", "")
                    };
                    for child in nested_child_lines(&res.body) {
                        writeln!(writer, "  {dim}{child}{reset}")?;
                    }
                    state.current_node_title = None;
                    state.last_unlinked.clear();
                    state.focus = ReplFocus::Zoom {
                        date_label,
                        path: res.path,
                        parent_line: res.line_start,
                        parent_preview: preview,
                        meeting: None,
                    };
                }
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::Unzoom => {
            if matches!(state.focus, ReplFocus::Zoom { .. }) {
                state.focus = state.zoom_stack.pop().unwrap_or(ReplFocus::Today);
                writeln!(writer, "outdented")?;
            } else {
                writeln!(writer, "not inside a nested block")?;
            }
        }
        ReplCommand::CreateNote(title) => {
            let eng = get_or_init(engine, init_opt);
            match eng.create_note(&title, "", Vec::new(), Vec::new()) {
                Ok(note) => {
                    writeln!(
                        writer,
                        "\u{2713} [[{}]] ({})",
                        note.note_text,
                        note.filepath.display()
                    )?;
                    state.push_nav_before(&NavLocation::Node(note.note_text.clone()));
                    state.current_node_title = Some(note.note_text.clone());
                    state.last_unlinked.clear();
                    state.focus = ReplFocus::Node {
                        title: note.note_text,
                        path: Some(note.filepath),
                        backlinks: 0,
                        unlinked: 0,
                    };
                }
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::Promote { docid, title } => {
            let eng = get_or_init(engine, init_opt);
            let resolved = state.resolve_target(&docid);
            match eng.promote_block(&resolved, title.as_deref()) {
                Ok(receipt) => {
                    writeln!(
                        writer,
                        "\u{2713} promoted #{} \u{2192} [[{}]] ({})",
                        resolved,
                        receipt.title,
                        receipt.note_path.display()
                    )?;
                }
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::LinkUnlinked(target) => {
            if let Some((selector, rest)) = split_connect_selector(&target) {
                let eng = get_or_init(engine, init_opt);
                let resolved = state.resolve_target(selector);
                match eng.substrate().read(&ReadRequest::docid(&resolved, 0)) {
                    Ok(current) => {
                        let docid = current.docid.clone().unwrap_or(resolved);
                        let body = current.body.clone();
                        let is_daily_entry = !eng.substrate().paths().is_note_file(&current.path);
                        state.last_captured = Some((docid.clone(), body.clone()));
                        state.last_capture = Some(LastCaptureTarget {
                            docid,
                            path: current.path,
                            line_start: current.line_start,
                            line_end: current.line_end,
                            is_daily_entry,
                            raw_text: body,
                        });
                        if let Some(target) = state.last_capture.clone() {
                            remember_recent(state, target);
                        }
                        if let Err(err) = connect_last_entry(writer, state, eng, rest) {
                            writeln!(writer, "error: {err}")?;
                        }
                    }
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            } else if let (Some(canonical), Some(hit)) = (
                state.current_node_title.clone(),
                state.resolve_unlinked(&target).cloned(),
            ) {
                let eng = get_or_init(engine, init_opt);
                match eng.link_unlinked(&hit, &canonical) {
                    Ok(_) => {
                        writeln!(writer, "\u{2713} linked in {}", hit.source_label)?;
                        if let Ok(view) = eng.open_node(&canonical) {
                            state.last_unlinked = view.unlinked.clone();
                            if let ReplFocus::Node {
                                backlinks,
                                unlinked,
                                ..
                            } = &mut state.focus
                            {
                                *backlinks = view.linked.len();
                                *unlinked = view.unlinked.len();
                            }
                        }
                    }
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            } else {
                let eng = get_or_init(engine, init_opt);
                if let Err(err) = connect_last_entry(writer, state, eng, &target) {
                    writeln!(writer, "error: {err}")?;
                }
            }
        }
        ReplCommand::Backlinks(target) => {
            let eng = get_or_init(engine, init_opt);
            match eng.open_node(&target) {
                Ok(view) => render_node_view(writer, state, &view, use_color)?,
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::Nodes(query) => {
            let eng = get_or_init(engine, init_opt);
            match eng.list_nodes(&query, 30) {
                Ok(nodes) if nodes.is_empty() => writeln!(writer, "no nodes")?,
                Ok(nodes) => {
                    for n in nodes {
                        let badge = match n.kind {
                            NodeKind::Zettel => "\u{25c6}",
                            _ => "\u{25cb}",
                        };
                        writeln!(
                            writer,
                            "  {badge} [[{}]]  ({} backlinks)",
                            n.title, n.backlink_count
                        )?;
                    }
                }
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::Undo => {
            let eng = get_or_init(engine, init_opt);
            match perform_undo(state, eng) {
                Ok(Some(res)) => writeln!(writer, "{}", res.message)?,
                Ok(None) => writeln!(writer, "nothing to undo")?,
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::Redo => {
            let eng = get_or_init(engine, init_opt);
            match perform_redo(state, eng) {
                Ok(Some(msg)) => writeln!(writer, "{msg}")?,
                Ok(None) => writeln!(writer, "nothing to redo")?,
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::Back => {
            let Some(target) = state.nav_back.pop() else {
                writeln!(writer, "at oldest view")?;
                return Ok(false);
            };
            let current = state.current_nav();
            state.nav_forward.push(current);
            let eng = get_or_init(engine, init_opt);
            navigate_to_location(writer, state, eng, &target, use_color)?;
        }
        ReplCommand::Forward => {
            let Some(target) = state.nav_forward.pop() else {
                writeln!(writer, "at newest view")?;
                return Ok(false);
            };
            let current = state.current_nav();
            state.nav_back.push(current);
            let eng = get_or_init(engine, init_opt);
            navigate_to_location(writer, state, eng, &target, use_color)?;
        }
        ReplCommand::Alias(spec) => {
            let eng = get_or_init(engine, init_opt);
            let (page_target, alias_val) = if let Some((page, alias)) = spec.split_once('=') {
                (page.trim().to_string(), alias.trim().to_string())
            } else if let ReplFocus::Node { title, .. } = &state.focus {
                (title.clone(), spec.trim().to_string())
            } else {
                writeln!(
                    writer,
                    "open a page first with /page <name>, then run /alias <alias>"
                )?;
                return Ok(false);
            };
            match eng.add_alias(&page_target, &alias_val) {
                Ok((canonical, aliases)) => {
                    let (green, reset) = if use_color {
                        ("\x1b[32m", "\x1b[0m")
                    } else {
                        ("", "")
                    };
                    writeln!(
                        writer,
                        "  {green}\u{2713}{reset} alias \"{alias_val}\" \u{2192} [[{canonical}]]"
                    )?;
                    if let ReplFocus::Node { title, path, .. } = &mut state.focus {
                        if title.eq_ignore_ascii_case(&canonical) {
                            if let Ok(view) = eng.open_node(&canonical) {
                                *title = view.node.title.clone();
                                *path = view.node.path.clone();
                            }
                        }
                    }
                    let _ = aliases;
                }
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::TemplateList => {
            let eng = get_or_init(engine, init_opt);
            match eng.list_templates() {
                Ok(items) if items.is_empty() => {
                    writeln!(writer, "no templates (run /template new <name>)")?;
                }
                Ok(items) => {
                    let (dim, reset) = if use_color {
                        ("\x1b[2m", "\x1b[0m")
                    } else {
                        ("", "")
                    };
                    for item in items {
                        if item.preview.is_empty() {
                            writeln!(writer, "  \u{2022} {}", item.name)?;
                        } else {
                            writeln!(
                                writer,
                                "  \u{2022} {}  {dim}{}{reset}",
                                item.name, item.preview
                            )?;
                        }
                    }
                }
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::TemplateNew(name) => {
            let eng = get_or_init(engine, init_opt);
            match eng.create_template(&name) {
                Ok(path) => writeln!(writer, "\u{2713} created template {}", path.display())?,
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::TemplateUse(name) => {
            let eng = get_or_init(engine, init_opt);
            match eng.load_template(&name) {
                Ok(Some((_, raw))) => {
                    let (expanded, _) = templates::render_template(&raw, Local::now());
                    capture_into_focus(
                        writer,
                        state,
                        engine,
                        init_opt,
                        &expanded,
                        interactive,
                        use_color,
                    )?;
                }
                Ok(None) => writeln!(writer, "template `{name}` not found (run /template)")?,
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::Search(query) => {
            let eng = get_or_init(engine, init_opt);
            match eng.recall(
                &query,
                RecallOptions {
                    limit: 10,
                    ..Default::default()
                },
            ) {
                Ok(results) => print_repl_matches(writer, state, &results)?,
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::Recent { days } => {
            let eng = get_or_init(engine, init_opt);
            match eng.recent(20, days) {
                Ok(results) => print_repl_matches(writer, state, &results)?,
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::Get { target, context } => {
            let eng = get_or_init(engine, init_opt);
            let docid = state.resolve_target(&target);
            match eng.get(&docid, context) {
                Ok(res) => writeln!(writer, "#{}:\n{}", res.docid, res.body)?,
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::EditCurrent | ReplCommand::EditPage(_) => {
            writeln!(
                writer,
                "interactive editor requires a terminal (use /edit <#id|n> <new text> for inline edits)"
            )?;
        }
        ReplCommand::EditPrefill(_) => {
            writeln!(writer, "usage: /edit <#id|n> <new text>")?;
        }
        ReplCommand::Edit { docid, body } => {
            let eng = get_or_init(engine, init_opt);
            let resolved = state.resolve_target(&docid);
            match eng.substrate().read(&ReadRequest::docid(&resolved, 0)) {
                Ok(current) => {
                    let existing_ref = extract_checkbox_ref(&current.body);
                    let today = Local::now().date_naive();
                    let formatted_input =
                        prepare_edit_replacement(&body, existing_ref.as_deref(), None, today);
                    let new_body = if !formatted_input.contains('\n')
                        && !eng.substrate().paths().is_note_file(&current.path)
                    {
                        let children: Vec<&str> = current.body.lines().skip(1).collect();
                        if children.is_empty() {
                            formatted_input
                        } else {
                            format!("{formatted_input}\n{}", children.join("\n"))
                        }
                    } else {
                        formatted_input
                    };
                    let old_docid = current.docid.unwrap_or(resolved);
                    let expected_before = current.body.clone();
                    let stored_body = new_body.clone();
                    match eng.mutate(&Mutation::ReplaceEntry {
                        docid: old_docid.clone(),
                        expected_body: current.body,
                        new_body,
                    }) {
                        Ok(receipt) => {
                            let new_id = receipt
                                .new_docid
                                .clone()
                                .unwrap_or_else(|| old_docid.clone());
                            for slot in &mut state.last_docids {
                                if *slot == old_docid {
                                    *slot = new_id.clone();
                                }
                            }
                            if new_id != old_docid {
                                state.recent_captures.retain(|cap| cap.docid != old_docid);
                            }
                            let is_daily_entry =
                                !eng.substrate().paths().is_note_file(&receipt.path);
                            state.last_captured = Some((new_id.clone(), stored_body.clone()));
                            remember_recent(
                                state,
                                LastCaptureTarget {
                                    docid: new_id.clone(),
                                    path: receipt.path,
                                    line_start: receipt.line_start,
                                    line_end: receipt.line_end,
                                    is_daily_entry,
                                    raw_text: stored_body,
                                },
                            );
                            state.record_undo(UndoEntry::ReplaceBlock {
                                new_docid: new_id.clone(),
                                before_body: expected_before,
                            });
                            writeln!(writer, "\u{2713} updated #{new_id}")?;
                        }
                        Err(err) => writeln!(writer, "error: {err}")?,
                    }
                }
                Err(docid_err) => {
                    if let Ok(Some(task)) = eng.find_checkbox_by_ref(&resolved) {
                        match eng.substrate().read(&ReadRequest::line_range(
                            &task.path,
                            task.line,
                            task.line,
                            0,
                        )) {
                            Ok(read) => {
                                let (base_indent, had_bullet) = line_indent_and_bullet(&read.body);
                                let existing_ref = extract_checkbox_ref(&read.body);
                                let today = Local::now().date_naive();
                                let trimmed_first =
                                    body.split('\n').next().unwrap_or("").trim_start();
                                let effective_body = if existing_ref.is_none()
                                    && normalize_checkbox_capture(&body).is_none()
                                    && !(trimmed_first.starts_with("[x] ")
                                        || trimmed_first.starts_with("[X] ")
                                        || trimmed_first.starts_with("- [x] ")
                                        || trimmed_first.starts_with("- [X] "))
                                {
                                    let prefix = if task.done { "[x] " } else { "[ ] " };
                                    format!("{prefix}{}", body.trim_start())
                                } else {
                                    body.clone()
                                };
                                let formatted = prepare_edit_replacement(
                                    &effective_body,
                                    existing_ref.as_deref(),
                                    None,
                                    today,
                                );
                                let replacement = rebuild_line_range_replacement(
                                    &formatted,
                                    &base_indent,
                                    had_bullet,
                                );
                                match eng.mutate(&Mutation::ReplaceLineRange {
                                    path: task.path.clone(),
                                    line_start: task.line,
                                    line_end: task.line,
                                    expected: read.body.clone(),
                                    replacement: replacement.clone(),
                                }) {
                                    Ok(receipt) => {
                                        let short_ref: String =
                                            task.ref_id.chars().take(6).collect();
                                        state.record_undo(UndoEntry::ReplaceLineRange {
                                            label: format!("edit #{short_ref}"),
                                            path: task.path,
                                            line_start: task.line,
                                            before_line_end: task.line,
                                            after_line_end: receipt.line_end,
                                            before_text: read.body,
                                            after_text: replacement,
                                        });
                                        writeln!(writer, "\u{2713} updated #{short_ref}")?;
                                    }
                                    Err(err) => writeln!(writer, "error: {err}")?,
                                }
                            }
                            Err(err) => writeln!(writer, "error: {err}")?,
                        }
                    } else {
                        writeln!(writer, "error: {docid_err}")?;
                    }
                }
            }
        }
        ReplCommand::Delete { docid } => {
            let eng = get_or_init(engine, init_opt);
            let resolved = state.resolve_target(&docid);
            match eng.substrate().read(&ReadRequest::docid(&resolved, 0)) {
                Ok(current) => {
                    let target_date = file_date(&current.path);
                    let deleted_docid = current.docid.unwrap_or(resolved);
                    let deleted_body = current.body.clone();
                    match eng.mutate(&Mutation::DeleteEntry {
                        docid: deleted_docid.clone(),
                        expected_body: current.body,
                    }) {
                        Ok(_) => {
                            state.record_undo(UndoEntry::DeleteBlock {
                                docid: deleted_docid,
                                body: deleted_body,
                                target_date,
                            });
                            writeln!(writer, "\u{2713} deleted")?;
                        }
                        Err(err) => writeln!(writer, "error: {err}")?,
                    }
                }
                Err(docid_err) => {
                    if let Ok(Some(task)) = eng.find_checkbox_by_ref(&resolved) {
                        match delete_checkbox_item(eng, state, &task) {
                            Ok(()) => writeln!(writer, "\u{2713} deleted")?,
                            Err(err) => writeln!(writer, "error: {err}")?,
                        }
                    } else {
                        writeln!(writer, "error: {docid_err}")?;
                    }
                }
            }
        }
        ReplCommand::Defer { target, date_expr } => {
            let eng = get_or_init(engine, init_opt);
            let today = Local::now().date_naive();
            let Some(target_date) = dates::parse_date_expr(&date_expr, today) else {
                writeln!(
                    writer,
                    "could not parse date `{date_expr}` (try today, tomorrow, next monday, +3d)"
                )?;
                return Ok(false);
            };
            let (green, dim, reset) = if use_color {
                ("\x1b[32m", "\x1b[2m", "\x1b[0m")
            } else {
                ("", "", "")
            };
            let target_iso = target_date.format("%Y-%m-%d").to_string();
            let resolved_refs: Vec<String> =
                if let Some(indices) = parse_todo_indices(&target, state.last_todos.len()) {
                    indices
                        .into_iter()
                        .map(|idx| format!("#{}", state.last_todos[idx - 1]))
                        .collect()
                } else {
                    vec![target]
                };
            for ref_or_text in resolved_refs {
                match eng.defer_checkbox(&ref_or_text, target_date) {
                    Ok(receipt) => {
                        state.record_undo(UndoEntry::ReplaceLine {
                            label: format!("defer {}", receipt.item.text),
                            path: receipt.item.path.clone(),
                            line: receipt.item.line,
                            before_line: receipt.old_line,
                            after_line: receipt.new_line,
                            spawned_docid: None,
                            spawned_body: None,
                        });
                        writeln!(
                            writer,
                            "  {green}\u{2713}{reset} deferred \"{}\" {dim}\u{2192} {target_iso}{reset}",
                            receipt.item.text
                        )?;
                    }
                    Err(err) => {
                        if let crate::engine::CompleteError::Ambiguous(items) = &err {
                            render_todo_list(writer, state, items, today, use_color)?;
                            writeln!(
                                writer,
                                "ambiguous \u{00b7} run /defer 1 {date_expr} (or /defer #<ref> {date_expr})"
                            )?;
                        } else {
                            writeln!(writer, "error: {err}")?;
                        }
                    }
                }
            }
        }
        ReplCommand::TodoList => {
            let eng = get_or_init(engine, init_opt);
            let today = Local::now().date_naive();
            match eng.list_open_checkboxes(CheckboxListOptions::default()) {
                Ok(items) => render_todo_list(writer, state, &items, today, use_color)?,
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::TodoAdd(text) => {
            let raw_cb =
                normalize_checkbox_capture(&text).unwrap_or_else(|| format!("- [ ] {text}"));
            capture_into_focus(
                writer,
                state,
                engine,
                init_opt,
                &raw_cb,
                interactive,
                use_color,
            )?;
        }
        ReplCommand::TodoDonePicker => {
            let eng = get_or_init(engine, init_opt);
            let today = Local::now().date_naive();
            match eng.list_open_checkboxes(CheckboxListOptions::default()) {
                Ok(items) if items.is_empty() => writeln!(writer, "no open items")?,
                Ok(items) => {
                    render_todo_list(writer, state, &items, today, use_color)?;
                    writeln!(writer, "run /done 1 or /done <text>")?;
                }
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::TodoDone(target) => {
            let eng = get_or_init(engine, init_opt);
            let (green, dim, reset) = if use_color {
                ("\x1b[32m", "\x1b[2m", "\x1b[0m")
            } else {
                ("", "", "")
            };
            let resolved_refs: Vec<String> =
                if let Some(indices) = parse_todo_indices(&target, state.last_todos.len()) {
                    indices
                        .into_iter()
                        .map(|idx| format!("#{}", state.last_todos[idx - 1]))
                        .collect()
                } else {
                    vec![target]
                };
            for ref_or_text in resolved_refs {
                match eng.complete_checkbox_receipt(&ref_or_text) {
                    Ok(receipt) => {
                        let (spawned_docid, spawned_body, spawned_date) =
                            match &receipt.spawned_next {
                                Some((note, d)) => (
                                    Some(note.docid.clone()),
                                    Some(note.note_text.clone()),
                                    Some(*d),
                                ),
                                None => (None, None, None),
                            };
                        state.record_undo(UndoEntry::ReplaceLine {
                            label: receipt.item.text.clone(),
                            path: receipt.item.path.clone(),
                            line: receipt.item.line,
                            before_line: receipt.old_line,
                            after_line: receipt.new_line,
                            spawned_docid,
                            spawned_body,
                        });
                        if let Some(next_d) = spawned_date {
                            writeln!(
                                writer,
                                "  {green}\u{2713}{reset} {}  {dim}\u{21bb} next: {}{reset}",
                                receipt.item.text,
                                next_d.format("%Y-%m-%d")
                            )?;
                        } else {
                            writeln!(writer, "  {green}\u{2713}{reset} {}", receipt.item.text)?;
                        }
                    }
                    Err(err) => {
                        if let crate::engine::CompleteError::Ambiguous(items) = &err {
                            render_todo_list(
                                writer,
                                state,
                                items,
                                Local::now().date_naive(),
                                use_color,
                            )?;
                            writeln!(writer, "ambiguous \u{00b7} run /done 1 (or /done #<ref>)")?;
                        } else {
                            writeln!(writer, "error: {err}")?;
                        }
                    }
                }
            }
        }
        ReplCommand::Meet(arg_opt) => {
            let eng = get_or_init(engine, init_opt);
            open_or_create_meeting(writer, state, eng, arg_opt.as_deref(), use_color)?;
        }
        ReplCommand::MeetPrep => {
            if state.is_in_meeting() {
                let eng = get_or_init(engine, init_opt);
                switch_meeting_section(writer, state, eng, MeetingSection::Prep, use_color)?;
            } else {
                writeln!(
                    writer,
                    "start or open a meeting first (e.g. /meet <title> tomorrow)"
                )?;
            }
        }
        ReplCommand::MeetEnd => {
            if state.is_in_meeting() {
                pop_meeting_focus(state);
                writeln!(writer, "\u{2713}")?;
            } else {
                writeln!(writer, "not inside a meeting (use /quit to exit blink)")?;
            }
        }
        ReplCommand::MeetCancel => {
            if let ReplFocus::Zoom {
                meeting: Some(m), ..
            } = state.focus.clone()
            {
                if m.created_in_session {
                    let eng = get_or_init(engine, init_opt);
                    if let Ok(res) = eng.substrate().read(&ReadRequest::file(&m.path)) {
                        if let Some(entry) = parse_entries(&res.body, &m.path)
                            .into_iter()
                            .find(|e| e.line_start == m.meeting_line)
                        {
                            let _ = eng.mutate(&Mutation::DeleteEntry {
                                docid: entry.docid,
                                expected_body: entry.body,
                            });
                        }
                    }
                    pop_meeting_focus(state);
                    writeln!(writer, "cancelled")?;
                } else {
                    pop_meeting_focus(state);
                    writeln!(
                        writer,
                        "meeting kept \u{00b7} use /undo to revert individual lines"
                    )?;
                }
            } else {
                writeln!(writer, "not inside a meeting")?;
            }
        }
        ReplCommand::Reindex => {
            let eng = get_or_init(engine, init_opt);
            match eng.reindex() {
                Ok(n) => writeln!(writer, "\u{2713} reindexed {n} entries")?,
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::Recover => {
            let eng = get_or_init(engine, init_opt);
            match session::recover_all(eng.paths(), eng.substrate()) {
                Ok(n) => writeln!(writer, "\u{2713} recovered {n} sessions")?,
                Err(err) => writeln!(writer, "error: {err}")?,
            }
        }
        ReplCommand::HomeShow => {
            let eng = get_or_init(engine, init_opt);
            let (resolved, source) = resolve_blink_home_info(None);
            if eng.paths().root == resolved {
                writeln!(
                    writer,
                    "home: {} ({})",
                    eng.paths().root.display(),
                    source.as_str()
                )?;
            } else {
                writeln!(writer, "home: {} (override)", eng.paths().root.display())?;
            }
        }
        ReplCommand::HomeSet(raw) => match write_configured_home(&raw) {
            Ok(new_path) => {
                let (effective, source) = resolve_blink_home_info(None);
                *engine = Some(Blink::with_home(new_path.clone()));
                reset_session_view_state(state);
                writeln!(writer, "\u{2713} blink home set to {}", new_path.display())?;
                if source == HomeSource::EnvVar && effective != new_path {
                    writeln!(
                        writer,
                        "  note: BLINK_HOME ({}) is set and will take precedence in future runs",
                        effective.display()
                    )?;
                }
            }
            Err(err) => writeln!(writer, "error: {err}")?,
        },
        ReplCommand::HomeReset => match clear_configured_home() {
            Ok(()) => {
                let (path, source) = resolve_blink_home_info(None);
                *engine = Some(Blink::with_home(path.clone()));
                reset_session_view_state(state);
                writeln!(
                    writer,
                    "\u{2713} reset blink home; now using {} ({})",
                    path.display(),
                    source.as_str()
                )?;
            }
            Err(err) => writeln!(writer, "error: {err}")?,
        },
        ReplCommand::Ext { name, args } => {
            if let Err(err) = ext::run_external_with_context(&name, &args, None, None) {
                writeln!(writer, "error: {err}")?;
            }
        }
        ReplCommand::Usage(msg) => {
            writeln!(writer, "{msg}")?;
        }
        ReplCommand::Unknown(cmd) => {
            writeln!(writer, "unknown command \u{00b7} {cmd} (try /help)")?;
        }
    }
    Ok(false)
}

fn record_daily_capture(state: &mut ReplState, note: &crate::engine::NoteRef) {
    adopt_capture(
        state,
        LastCaptureTarget {
            docid: note.docid.clone(),
            path: note.filepath.clone(),
            line_start: note.line_start,
            line_end: note.line_end,
            is_daily_entry: true,
            raw_text: note.note_text.clone(),
        },
        note.note_text.clone(),
    );
    state.record_undo(UndoEntry::Capture {
        docid: note.docid.clone(),
        body: note.note_text.clone(),
        target_date: file_date(&note.filepath),
    });
}

fn remember_recent(state: &mut ReplState, target: LastCaptureTarget) {
    if let Some(pos) = state
        .recent_captures
        .iter()
        .position(|cap| cap.docid == target.docid)
    {
        state.recent_captures.remove(pos);
    }
    state.recent_captures.push(target.clone());
    if state.recent_captures.len() > RECENT_CAPTURE_CAP {
        let extra = state.recent_captures.len() - RECENT_CAPTURE_CAP;
        state.recent_captures.drain(..extra);
    }
    state.last_capture = Some(target);
}

fn adopt_capture(state: &mut ReplState, target: LastCaptureTarget, body: String) {
    state.current_node_title = None;
    state.last_unlinked.clear();
    state.edit_cursor = None;
    state.last_captured = Some((target.docid.clone(), body));
    remember_recent(state, target);
}

fn forget_capture_docid(state: &mut ReplState, docid: &str) {
    if state
        .last_captured
        .as_ref()
        .is_some_and(|(id, _)| id == docid)
    {
        state.last_captured = None;
    }
    state.recent_captures.retain(|cap| cap.docid != docid);
    if state
        .last_capture
        .as_ref()
        .is_some_and(|cap| cap.docid == docid)
    {
        state.last_capture = state.recent_captures.last().cloned();
    }
    if state.last_captured.is_none() {
        if let Some(last) = state.recent_captures.last() {
            state.last_captured = Some((last.docid.clone(), last.raw_text.clone()));
        }
    }
    state.edit_cursor = state.edit_cursor.and_then(|idx| {
        if state.recent_captures.is_empty() {
            None
        } else {
            Some(idx.min(state.recent_captures.len() - 1))
        }
    });
}

fn retarget_capture(
    state: &mut ReplState,
    old_docid: &str,
    new_docid: &str,
    body: &str,
    receipt: &blink_core::MutationReceipt,
) {
    if let Some((id, stored)) = state.last_captured.as_mut() {
        if id == old_docid {
            *id = new_docid.to_string();
            *stored = body.to_string();
        }
    }
    let apply = |cap: &mut LastCaptureTarget| {
        if cap.docid == old_docid {
            cap.docid = new_docid.to_string();
            cap.raw_text = body.to_string();
            cap.path = receipt.path.clone();
            cap.line_start = receipt.line_start;
            cap.line_end = receipt.line_end;
        }
    };
    if let Some(cap) = state.last_capture.as_mut() {
        apply(cap);
    }
    for cap in &mut state.recent_captures {
        apply(cap);
    }
}

fn reset_session_view_state(state: &mut ReplState) {
    state.focus = ReplFocus::Today;
    state.current_node_title = None;
    state.last_docids.clear();
    state.last_todos.clear();
    state.last_unlinked.clear();
    state.last_captured = None;
    state.last_capture = None;
    state.recent_captures.clear();
    state.edit_cursor = None;
    state.pending_edit = None;
    state.zoom_stack.clear();
    state.undo_stack.clear();
    state.redo_stack.clear();
    state.nav_back.clear();
    state.nav_forward.clear();
}

fn capture_into_focus<W, F>(
    writer: &mut W,
    state: &mut ReplState,
    engine: &mut Option<Blink>,
    init_opt: &mut Option<F>,
    text: &str,
    interactive: bool,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>>
where
    W: Write,
    F: FnOnce() -> Blink,
{
    let eng = get_or_init(engine, init_opt);
    let normalized_cb = normalize_checkbox_capture(text).map(|normalized| {
        if interactive {
            normalized
        } else {
            let today = Local::now().date_naive();
            dates::apply_task_scheduling(&normalized, today)
        }
    });

    let is_daily_top_level = matches!(
        state.focus,
        ReplFocus::Today | ReplFocus::Day { .. } | ReplFocus::Scope(_)
    );
    let mut node_written_payload: Option<String> = None;

    let res = match &mut state.focus {
        ReplFocus::Today | ReplFocus::Scope(_) => {
            if let Some(normalized) = normalized_cb {
                eng.capture_raw(&create_checkbox_ref(&normalized))
            } else {
                eng.capture(text)
            }
        }
        ReplFocus::Day { date, .. } => {
            if let Some(normalized) = normalized_cb {
                eng.capture_raw_for_date(*date, &create_checkbox_ref(&normalized))
            } else {
                eng.capture_for_date(*date, text)
            }
        }
        ReplFocus::Zoom {
            path, parent_line, ..
        } => {
            let payload = if let Some(normalized) = normalized_cb {
                create_checkbox_ref(&normalized)
            } else {
                text.to_string()
            };
            if file_date(path).is_some() {
                let (note, undo_replace) =
                    capture_under_with_block_undo(eng, path, *parent_line, &payload)?;
                record_zoom_capture(writer, state, &note, undo_replace, interactive, use_color)?;
                return Ok(());
            }
            eng.capture_under(path, *parent_line, &payload)
        }
        ReplFocus::Node { title, path, .. } => {
            let is_checkbox = normalized_cb.is_some();
            let payload = if let Some(normalized) = normalized_cb {
                create_checkbox_ref(&normalized)
            } else {
                text.to_string()
            };
            node_written_payload = Some(payload.clone());
            if let Some(note_path) = path {
                eng.capture_to_note(note_path, &payload)
            } else if let Ok(date) = NaiveDate::parse_from_str(title, "%Y-%m-%d") {
                let res = if is_checkbox {
                    eng.capture_raw_for_date(date, &payload)
                } else {
                    eng.capture_for_date(date, &payload)
                };
                if let Ok(note) = &res {
                    *path = Some(note.filepath.clone());
                }
                res
            } else {
                match eng.create_note(title, &payload, Vec::new(), Vec::new()) {
                    Ok(note) => {
                        *path = Some(note.filepath.clone());
                        Ok(note)
                    }
                    Err(err) => Err(io::Error::other(err.to_string())),
                }
            }
        }
    };

    match res {
        Ok(note) => {
            let is_note_file = eng.substrate().paths().is_note_file(&note.filepath);
            let is_zoom = matches!(state.focus, ReplFocus::Zoom { .. });
            let is_daily_entry = !is_zoom && !is_note_file;

            let (cap_line_start, cap_line_end, cap_raw_text) = if is_note_file {
                let written = node_written_payload.as_deref().unwrap_or(&note.note_text);
                let line_count = written.trim_end().lines().count().max(1);
                if let Ok(content) = fs::read_to_string(&note.filepath) {
                    let all_lines: Vec<&str> = content.lines().collect();
                    let total = all_lines.len();
                    if total >= line_count {
                        let start_idx = total - line_count;
                        (
                            (start_idx + 1) as u32,
                            total as u32,
                            all_lines[start_idx..total].join("\n"),
                        )
                    } else {
                        (note.line_start, note.line_end, written.to_string())
                    }
                } else {
                    (note.line_start, note.line_end, written.to_string())
                }
            } else {
                (note.line_start, note.line_end, note.note_text.clone())
            };

            adopt_capture(
                state,
                LastCaptureTarget {
                    docid: note.docid.clone(),
                    path: note.filepath.clone(),
                    line_start: cap_line_start,
                    line_end: cap_line_end,
                    is_daily_entry,
                    raw_text: cap_raw_text.clone(),
                },
                cap_raw_text.clone(),
            );
            state.record_undo(UndoEntry::Capture {
                docid: note.docid.clone(),
                body: note.note_text.clone(),
                target_date: file_date(&note.filepath),
            });
            let entry_idx = if is_daily_top_level {
                state.last_docids.push(note.docid.clone());
                Some(state.last_docids.len())
            } else {
                None
            };
            if interactive {
                echo_captured_block(writer, &note.docid, &cap_raw_text, entry_idx, use_color)?;
            } else {
                writeln!(writer, "\u{2713} #{}", note.docid)?;
            }
        }
        Err(err) => writeln!(
            writer,
            "error: {}",
            super::app::format_store_write_error(&err, &eng.paths().root)
        )?,
    }
    Ok(())
}

struct ZoomBlockUndo {
    new_docid: String,
    before_body: String,
}

fn capture_under_with_block_undo(
    eng: &Blink,
    path: &Path,
    parent_line: u32,
    payload: &str,
) -> Result<(crate::engine::NoteRef, Option<ZoomBlockUndo>), Box<dyn std::error::Error>> {
    let before = eng
        .substrate()
        .read(&ReadRequest::file(path))
        .ok()
        .and_then(|res| {
            parse_entries(&res.body, path)
                .into_iter()
                .find(|e| e.line_start <= parent_line && parent_line <= e.line_end)
                .map(|e| (e.line_start, e.body))
        });

    let note = eng.capture_under(path, parent_line, payload)?;

    let undo_replace = before.and_then(|(entry_line_start, before_body)| {
        let after_res = eng.substrate().read(&ReadRequest::file(path)).ok()?;
        let after_entry = parse_entries(&after_res.body, path)
            .into_iter()
            .find(|e| e.line_start == entry_line_start)?;
        Some(ZoomBlockUndo {
            new_docid: after_entry.docid,
            before_body,
        })
    });

    Ok((note, undo_replace))
}

fn record_zoom_capture<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    note: &crate::engine::NoteRef,
    undo_replace: Option<ZoomBlockUndo>,
    interactive: bool,
    use_color: bool,
) -> io::Result<()> {
    adopt_capture(
        state,
        LastCaptureTarget {
            docid: note.docid.clone(),
            path: note.filepath.clone(),
            line_start: note.line_start,
            line_end: note.line_end,
            is_daily_entry: false,
            raw_text: note.note_text.clone(),
        },
        note.note_text.clone(),
    );
    if let Some(undo) = undo_replace {
        state.record_undo(UndoEntry::ReplaceBlock {
            new_docid: undo.new_docid,
            before_body: undo.before_body,
        });
    } else {
        state.record_undo(UndoEntry::Capture {
            docid: note.docid.clone(),
            body: note.note_text.clone(),
            target_date: file_date(&note.filepath),
        });
    }
    if interactive {
        echo_captured_block(writer, &note.docid, &note.note_text, None, use_color)?;
    } else {
        writeln!(writer, "\u{2713} #{}", note.docid)?;
    }
    Ok(())
}

fn pop_meeting_focus(state: &mut ReplState) {
    if let ReplFocus::Zoom {
        meeting: Some(m), ..
    } = &state.focus
    {
        let pops = m.nested_depth + 1;
        let mut prev = ReplFocus::Today;
        for _ in 0..pops {
            prev = state.zoom_stack.pop().unwrap_or(ReplFocus::Today);
        }
        state.focus = prev;
    }
}

fn print_meeting_banner<W: Write>(
    writer: &mut W,
    title: &str,
    section: MeetingSection,
    date_label: &str,
    time_label: Option<&str>,
    prep_items: &[String],
    use_color: bool,
) -> io::Result<()> {
    let when = match time_label {
        Some(t) => format!("{date_label} \u{00b7} {t}"),
        None => date_label.to_string(),
    };
    writeln!(
        writer,
        "session: {title} \u{00b7} {} ({when}) \u{00b7} esc or /end to exit",
        section.label()
    )?;
    if !prep_items.is_empty() {
        let (dim, reset) = if use_color {
            ("\x1b[2m", "\x1b[0m")
        } else {
            ("", "")
        };
        writeln!(writer, "  {dim}Prep:{reset}")?;
        for item in prep_items {
            writeln!(writer, "    {dim}{item}{reset}")?;
        }
    }
    Ok(())
}

fn open_existing_meeting_at<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    path: &Path,
    meeting_line: u32,
    section: MeetingSection,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(rec) = meeting::inspect_meeting_at(eng.substrate(), path, meeting_line)? else {
        writeln!(writer, "meeting no longer exists")?;
        return Ok(());
    };
    let section_line = eng.ensure_meeting_section(path, meeting_line, section)?;
    pop_meeting_focus(state);
    state.push_nav_before(&NavLocation::Zoom {
        path: path.to_path_buf(),
        parent_line: section_line,
    });

    let today = Local::now().date_naive();
    let date_label = meeting::format_relative_date_time(rec.date, today, None);
    state.zoom_stack.push(state.focus.clone());
    state.focus = ReplFocus::Zoom {
        date_label: rec.date.format("%Y-%m-%d").to_string(),
        path: rec.path.clone(),
        parent_line: section_line,
        parent_preview: format!("{} \u{00b7} {}", rec.display_title, section.label()),
        meeting: Some(MeetingZoomContext {
            title: rec.display_title.clone(),
            path: rec.path.clone(),
            date: rec.date,
            meeting_line: rec.meeting_line,
            section,
            date_label: date_label.clone(),
            time_label: rec.scheduled_time.clone(),
            nested_depth: 0,
            created_in_session: false,
        }),
    };
    print_meeting_banner(
        writer,
        &rec.display_title,
        section,
        &date_label,
        rec.scheduled_time.as_deref(),
        &rec.prep_items,
        use_color,
    )?;
    Ok(())
}

fn open_or_create_meeting<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    arg_opt: Option<&str>,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let today = Local::now().date_naive();
    let raw = arg_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Session");

    if raw.chars().all(|c| c.is_ascii_digit()) {
        let docid = state.resolve_target(raw);
        if let Ok(read) = eng.substrate().read(&ReadRequest::docid(&docid, 0)) {
            if let Some(rec) =
                meeting::inspect_meeting_at(eng.substrate(), &read.path, read.line_start)?
            {
                let sec = if rec.date > today {
                    MeetingSection::Prep
                } else {
                    MeetingSection::Notes
                };
                return open_existing_meeting_at(
                    writer,
                    state,
                    eng,
                    &rec.path,
                    rec.meeting_line,
                    sec,
                    use_color,
                );
            }
        }
    }

    let spec = meeting::parse_meeting_spec(raw, today);
    let target_date = spec.date.unwrap_or(match &state.focus {
        ReplFocus::Day { date, .. } => *date,
        _ => today,
    });
    let desired_section = if spec.force_prep || target_date > today {
        MeetingSection::Prep
    } else {
        MeetingSection::Notes
    };

    if let Some(rec) = meeting::find_meeting_on_date(eng.substrate(), target_date, &spec.title)? {
        return open_existing_meeting_at(
            writer,
            state,
            eng,
            &rec.path,
            rec.meeting_line,
            desired_section,
            use_color,
        );
    }

    if spec.date.is_none() && target_date == today {
        if let Some(rec) = meeting::find_next_upcoming_meeting(eng.substrate(), today, &spec.title)?
        {
            let sec = if spec.force_prep || rec.date > today {
                MeetingSection::Prep
            } else {
                MeetingSection::Notes
            };
            return open_existing_meeting_at(
                writer,
                state,
                eng,
                &rec.path,
                rec.meeting_line,
                sec,
                use_color,
            );
        }
    }

    let time_opt = spec.time.clone().or_else(|| {
        if desired_section == MeetingSection::Notes && target_date == today {
            Some(Local::now().format("%H:%M").to_string())
        } else {
            None
        }
    });
    let header = meeting::format_meeting_header(&spec.formatted_title, time_opt.as_deref());
    let payload = format!("{header}\n  - {}", desired_section.as_heading());
    let note = eng.capture_raw_for_date(target_date, &payload)?;
    let meeting_line = note.line_start;
    let section_line = note.line_start + 1;

    pop_meeting_focus(state);
    state.push_nav_before(&NavLocation::Zoom {
        path: note.filepath.clone(),
        parent_line: section_line,
    });
    let date_label = meeting::format_relative_date_time(target_date, today, None);
    state.zoom_stack.push(state.focus.clone());
    state.focus = ReplFocus::Zoom {
        date_label: target_date.format("%Y-%m-%d").to_string(),
        path: note.filepath.clone(),
        parent_line: section_line,
        parent_preview: format!(
            "{} \u{00b7} {}",
            spec.display_title,
            desired_section.label()
        ),
        meeting: Some(MeetingZoomContext {
            title: spec.display_title.clone(),
            path: note.filepath,
            date: target_date,
            meeting_line,
            section: desired_section,
            date_label: date_label.clone(),
            time_label: time_opt.clone(),
            nested_depth: 0,
            created_in_session: true,
        }),
    };
    print_meeting_banner(
        writer,
        &spec.display_title,
        desired_section,
        &date_label,
        time_opt.as_deref(),
        &[],
        use_color,
    )?;
    Ok(())
}

fn switch_meeting_section<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    target_section: MeetingSection,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let ReplFocus::Zoom {
        meeting: Some(ctx), ..
    } = state.focus.clone()
    else {
        writeln!(writer, "not inside a meeting")?;
        return Ok(());
    };
    if ctx.section == target_section && ctx.nested_depth == 0 {
        writeln!(writer, "already in {} section", target_section.label())?;
        return Ok(());
    }
    let section_line = eng.ensure_meeting_section(&ctx.path, ctx.meeting_line, target_section)?;
    let prep_items = meeting::inspect_meeting_at(eng.substrate(), &ctx.path, ctx.meeting_line)?
        .map(|r| r.prep_items)
        .unwrap_or_default();

    for _ in 0..ctx.nested_depth {
        state.zoom_stack.pop();
    }
    let mut updated_ctx = ctx.clone();
    updated_ctx.section = target_section;
    updated_ctx.nested_depth = 0;
    state.focus = ReplFocus::Zoom {
        date_label: ctx.date.format("%Y-%m-%d").to_string(),
        path: ctx.path,
        parent_line: section_line,
        parent_preview: format!("{} \u{00b7} {}", ctx.title, target_section.label()),
        meeting: Some(updated_ctx),
    };
    let show_prep = if target_section == MeetingSection::Notes {
        prep_items.as_slice()
    } else {
        &[]
    };
    print_meeting_banner(
        writer,
        &ctx.title,
        target_section,
        &ctx.date_label,
        ctx.time_label.as_deref(),
        show_prep,
        use_color,
    )?;
    Ok(())
}

fn render_node_view<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    view: &NodeView,
    use_color: bool,
) -> io::Result<()> {
    let (dim, bold, cyan, reset) = if use_color {
        ("\x1b[2m", "\x1b[1m", "\x1b[36m", "\x1b[0m")
    } else {
        ("", "", "", "")
    };

    let badge = match view.node.kind {
        NodeKind::Zettel => "\u{25c6}",
        _ => "\u{25cb}",
    };
    let path_hint = view
        .node
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("page");

    writeln!(
        writer,
        "  {cyan}{badge}{reset} {bold}{}{reset}  {dim}{path_hint}{reset}",
        view.node.title
    )?;
    if !view.node.aliases.is_empty() {
        writeln!(
            writer,
            "  {dim}aka: {}{reset}",
            view.node.aliases.join(", ")
        )?;
    }
    if let Some(body) = &view.body {
        let lines: Vec<&str> = body.lines().collect();
        for line in lines.iter().take(12) {
            writeln!(writer, "  {line}")?;
        }
        if lines.len() > 12 {
            writeln!(
                writer,
                "  \u{2026} (+{} more lines \u{00b7} /edit to open)",
                lines.len() - 12
            )?;
        }
    }

    state.last_docids = view
        .linked
        .iter()
        .map(|hit| hit.source_docid.clone())
        .collect();
    writeln!(
        writer,
        "  {bold}Linked References ({}){reset}",
        view.linked.len()
    )?;
    if view.linked.is_empty() {
        writeln!(writer, "  {dim}(none){reset}")?;
    } else {
        for (idx, hit) in view.linked.iter().enumerate() {
            writeln!(
                writer,
                "  [{}] {dim}{}{reset}  {}  {dim}#{}{reset}",
                idx + 1,
                hit.source_label,
                hit.line_text,
                hit.source_docid
            )?;
            if !hit.parent_text.is_empty() {
                writeln!(
                    writer,
                    "    {dim}\u{21b3} under: {}{reset}",
                    hit.parent_text
                )?;
            }
            for child in &hit.child_lines {
                writeln!(writer, "      {dim}{child}{reset}")?;
            }
        }
    }

    state.current_node_title = Some(view.node.title.clone());
    state.last_unlinked = view.unlinked.clone();

    if !view.unlinked.is_empty() {
        writeln!(
            writer,
            "  {bold}Unlinked References ({}){reset}",
            view.unlinked.len()
        )?;
        for (idx, u) in view.unlinked.iter().enumerate() {
            writeln!(
                writer,
                "  [u{}] {dim}{}{reset}  {}",
                idx + 1,
                u.source_label,
                u.line_text
            )?;
        }
        writeln!(
            writer,
            "  {dim}/connect u1 to link [[{}]]{reset}",
            view.node.title
        )?;
    }

    Ok(())
}

fn resolve_editor_command() -> String {
    for key in ["EDITOR", "VISUAL"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    if cfg!(windows) {
        "notepad".into()
    } else {
        "vi".into()
    }
}

fn spawn_editor_with(path: &Path, editor_raw: &str) -> io::Result<std::process::ExitStatus> {
    if Path::new(editor_raw).exists() {
        return Command::new(editor_raw).arg(path).status();
    }
    let mut parts = editor_raw.split_whitespace();
    let program = parts.next().unwrap_or("vi");
    Command::new(program).args(parts).arg(path).status()
}

fn spawn_editor(path: &Path) -> io::Result<std::process::ExitStatus> {
    let editor_raw = resolve_editor_command();
    spawn_editor_with(path, &editor_raw)
}

fn ensure_daily_file(eng: &Blink, date: NaiveDate) -> io::Result<PathBuf> {
    let path = eng.substrate().paths().daily_file_for(date);
    if !path.exists() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, format!("# {}\n\n", date.format("%Y-%m-%d")))?;
    }
    Ok(path)
}

fn edit_day_in_editor<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    date: NaiveDate,
    today: NaiveDate,
    use_color: bool,
    editor_cmd: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let path = ensure_daily_file(eng, date)?;
    let status = spawn_editor_with(&path, editor_cmd)?;
    if !status.success() {
        return Err("editor exited with error".into());
    }
    eng.refresh_paths(std::slice::from_ref(&path));
    focus_and_render_day(writer, state, eng, date, today, use_color)
}

fn edit_node_in_editor<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    title: &str,
    existing_path: Option<PathBuf>,
    use_color: bool,
    editor_cmd: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let note_path = match existing_path.filter(|p| p.exists()) {
        Some(p) => p,
        None => eng.create_note(title, "", Vec::new(), Vec::new())?.filepath,
    };
    let status = spawn_editor_with(&note_path, editor_cmd)?;
    if !status.success() {
        return Err("editor exited with error".into());
    }
    eng.refresh_paths(std::slice::from_ref(&note_path));

    let refreshed_title = if note_path.exists() {
        fs::read_to_string(&note_path)
            .ok()
            .and_then(|raw| parse_frontmatter(&raw).0.title)
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| title.to_string())
    } else {
        title.to_string()
    };

    if let Ok(view) = eng.open_node(&refreshed_title) {
        render_node_view(writer, state, &view, use_color)?;
        state.focus = ReplFocus::Node {
            title: view.node.title.clone(),
            path: view.node.path.clone(),
            backlinks: view.linked.len(),
            unlinked: view.unlinked.len(),
        };
    }
    Ok(())
}

fn edit_target_in_editor<W, F>(
    writer: &mut W,
    state: &mut ReplState,
    engine: &mut Option<Blink>,
    init_opt: &mut Option<F>,
    target: Option<&str>,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>>
where
    W: Write,
    F: FnOnce() -> Blink,
{
    let editor_cmd = resolve_editor_command();
    edit_target_in_editor_with(
        writer,
        state,
        engine,
        init_opt,
        target,
        use_color,
        &editor_cmd,
    )
}

fn edit_target_in_editor_with<W, F>(
    writer: &mut W,
    state: &mut ReplState,
    engine: &mut Option<Blink>,
    init_opt: &mut Option<F>,
    target: Option<&str>,
    use_color: bool,
    editor_cmd: &str,
) -> Result<(), Box<dyn std::error::Error>>
where
    W: Write,
    F: FnOnce() -> Blink,
{
    let today = Local::now().date_naive();
    let eng = get_or_init(engine, init_opt);

    if let Some(raw) = target {
        let clean = unwrap_node_target(raw);
        if clean.is_empty() {
            return Err("page name cannot be empty".into());
        }
        if let Some(date) = dates::parse_date_expr(clean, today) {
            let is_zettel = eng
                .resolve_node(clean)?
                .is_some_and(|n| n.kind == NodeKind::Zettel);
            if !is_zettel {
                return edit_day_in_editor(writer, state, eng, date, today, use_color, editor_cmd);
            }
        }
        let view = eng.open_node(clean)?;
        if let Ok(date) = NaiveDate::parse_from_str(&view.node.title, "%Y-%m-%d") {
            return edit_day_in_editor(writer, state, eng, date, today, use_color, editor_cmd);
        }
        return edit_node_in_editor(
            writer,
            state,
            eng,
            &view.node.title,
            view.node.path,
            use_color,
            editor_cmd,
        );
    }

    let focus = state.focus.clone();
    match focus {
        ReplFocus::Today | ReplFocus::Scope(_) => {
            edit_day_in_editor(writer, state, eng, today, today, use_color, editor_cmd)
        }
        ReplFocus::Day { date, .. } => {
            edit_day_in_editor(writer, state, eng, date, today, use_color, editor_cmd)
        }
        ReplFocus::Zoom { path, .. } => {
            let status = spawn_editor_with(&path, editor_cmd)?;
            if !status.success() {
                return Err("editor exited with error".into());
            }
            eng.refresh_paths(std::slice::from_ref(&path));
            writeln!(writer, "\u{2713} updated {}", path.display())?;
            Ok(())
        }
        ReplFocus::Node { title, path, .. } => {
            if let Ok(date) = NaiveDate::parse_from_str(&title, "%Y-%m-%d") {
                edit_day_in_editor(writer, state, eng, date, today, use_color, editor_cmd)
            } else {
                edit_node_in_editor(writer, state, eng, &title, path, use_color, editor_cmd)
            }
        }
    }
}

#[cfg(any(unix, windows))]
fn open_external_editor_from_repl<W, F>(
    writer: &mut W,
    state: &mut ReplState,
    engine: &mut Option<Blink>,
    init_opt: &mut Option<F>,
    draft: &str,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>>
where
    W: Write,
    F: FnOnce() -> Blink,
{
    if draft.trim().is_empty() && matches!(state.focus, ReplFocus::Node { .. }) {
        return edit_target_in_editor(writer, state, engine, init_opt, None, use_color);
    }

    let dir = tempfile::tempdir()?;
    let tmp = dir.path().join("blink-note.md");
    fs::write(&tmp, draft)?;

    let status = spawn_editor(&tmp)?;
    if !status.success() {
        return Err("editor exited with error".into());
    }

    let edited = fs::read_to_string(&tmp)?;
    let trimmed = edited.trim();
    if !trimmed.is_empty() {
        capture_into_focus(writer, state, engine, init_opt, trimmed, true, use_color)?;
    }
    Ok(())
}

fn resolve_zoom_docid(eng: &Blink, state: &ReplState, target_opt: Option<&str>) -> Option<String> {
    if let Some(raw) = target_opt {
        return Some(state.resolve_target(raw));
    }
    if let ReplFocus::Zoom {
        path, parent_line, ..
    } = &state.focus
    {
        if let Ok(res) = eng.substrate().read(&ReadRequest::file(path)) {
            if let Some(entry) = parse_entries(&res.body, path)
                .into_iter()
                .find(|e| e.line_start == *parent_line)
            {
                return Some(entry.docid);
            }
        }
    }
    if let Some((last_id, _)) = &state.last_captured {
        if eng
            .substrate()
            .read(&ReadRequest::docid(last_id, 0))
            .is_ok()
        {
            return Some(last_id.clone());
        }
    }
    state.last_docids.last().cloned()
}

fn echo_captured_block<W: Write>(
    writer: &mut W,
    docid: &str,
    note_text: &str,
    entry_idx: Option<usize>,
    use_color: bool,
) -> io::Result<()> {
    let (dim, green, reset) = if use_color {
        ("\x1b[2m", "\x1b[32m", "\x1b[0m")
    } else {
        ("", "", "")
    };
    let mut lines = note_text.lines();
    let indent = if let Some(first) = lines.next() {
        let no_ref = hide_checkbox_ref(first);
        let lead_spaces = no_ref.bytes().take_while(|b| *b == b' ').count();
        let indent = if entry_idx.is_none() {
            " ".repeat(lead_spaces)
        } else {
            String::new()
        };
        let trimmed = no_ref.trim_start();
        let clean = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .unwrap_or(trimmed);
        if let Some(idx) = entry_idx {
            writeln!(
                writer,
                "  {green}[{idx}]{reset} {clean}  {dim}#{docid}{reset}"
            )?;
        } else {
            writeln!(
                writer,
                "  {indent}{green}\u{2022}{reset} {clean}  {dim}#{docid}{reset}"
            )?;
        }
        indent
    } else {
        String::new()
    };
    for child in lines {
        writeln!(writer, "    {indent}{dim}{child}{reset}")?;
    }
    Ok(())
}

fn get_or_init<'a, F>(engine: &'a mut Option<Blink>, init_opt: &mut Option<F>) -> &'a Blink
where
    F: FnOnce() -> Blink,
{
    engine.get_or_insert_with(|| {
        let init = init_opt.take().expect("engine initializer consumed once");
        let eng = init();
        if INTERACTIVE_SYNC_TTL.with(|flag| flag.get()) {
            eng.set_sync_ttl(std::time::Duration::from_millis(1500));
        }
        eng
    })
}

fn skips_scope_refresh(cmd: &ReplCommand) -> bool {
    matches!(
        cmd,
        ReplCommand::Help
            | ReplCommand::Recent { .. }
            | ReplCommand::Get { .. }
            | ReplCommand::HomeShow
            | ReplCommand::Nodes(_)
            | ReplCommand::Backlinks(_)
            | ReplCommand::Links(_)
            | ReplCommand::Unknown(_)
            | ReplCommand::Usage(_)
            | ReplCommand::Clear
    )
}

fn command_mutates_vault(cmd: &ReplCommand) -> bool {
    matches!(
        cmd,
        ReplCommand::Omnibar(_)
            | ReplCommand::Capture(_)
            | ReplCommand::CreateNote(_)
            | ReplCommand::Promote { .. }
            | ReplCommand::LinkUnlinked(_)
            | ReplCommand::Edit { .. }
            | ReplCommand::Delete { .. }
            | ReplCommand::Defer { .. }
            | ReplCommand::Alias(_)
            | ReplCommand::Undo
            | ReplCommand::Redo
            | ReplCommand::TodoAdd(_)
            | ReplCommand::TodoDone(_)
            | ReplCommand::Meet(_)
            | ReplCommand::MeetCancel
            | ReplCommand::MeetPrep
            | ReplCommand::Reindex
            | ReplCommand::Recover
            | ReplCommand::HomeSet(_)
            | ReplCommand::HomeReset
            | ReplCommand::TemplateNew(_)
            | ReplCommand::TemplateUse(_)
    )
}

fn split_connect_selector(raw: &str) -> Option<(&str, &str)> {
    let mut parts = raw.splitn(2, char::is_whitespace);
    let first = parts.next()?.trim();
    let rest = parts.next()?.trim();
    if rest.is_empty() || first.starts_with("#[") {
        return None;
    }
    let is_selector = first.parse::<usize>().is_ok_and(|n| n >= 1)
        || first.strip_prefix('#').is_some_and(|hex| {
            (4..=16).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit())
        });
    if is_selector {
        Some((first, rest))
    } else {
        None
    }
}

fn clean_preview_line(line: &str) -> String {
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

fn write_meeting_help<W: Write>(writer: &mut W, use_color: bool) -> io::Result<()> {
    let (dim, bold, reset) = if use_color {
        ("\x1b[2m", "\x1b[1m", "\x1b[0m")
    } else {
        ("", "", "")
    };
    writeln!(writer, "{bold}meeting{reset}")?;
    for spec in MEET_SLASH_COMMANDS {
        let left = if spec.usage.is_empty() {
            spec.name.to_string()
        } else {
            format!("{} {}", spec.name, spec.usage)
        };
        writeln!(writer, "  {left}  {dim}{}{reset}", spec.description)?;
    }
    Ok(())
}

#[cfg(any(unix, windows))]
fn render_today_file_preview<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    today: NaiveDate,
    path: &Path,
    text: &str,
    use_color: bool,
) -> io::Result<()> {
    let parsed = parse_entries(text, path);
    if parsed.is_empty() {
        return Ok(());
    }
    let entries = parsed
        .into_iter()
        .map(|entry| {
            let display = entry
                .body
                .lines()
                .next()
                .map(clean_preview_line)
                .unwrap_or_default();
            crate::engine::SearchResult {
                display,
                docid: entry.docid,
                path: path.display().to_string(),
                line_start: entry.line_start,
                line_end: entry.line_end,
                score: 0.0,
                body: entry.body,
            }
        })
        .collect();
    let view = DayView {
        date: today,
        date_str: today.format("%Y-%m-%d").to_string(),
        path: path.to_path_buf(),
        entries,
        scheduled: Vec::new(),
    };
    render_day_view(writer, state, &view, use_color, Some(5))
}

#[cfg(any(unix, windows))]
fn focus_search_block<W, F>(
    writer: &mut W,
    state: &mut ReplState,
    engine: &mut Option<Blink>,
    init_opt: &mut Option<F>,
    item: &SearchPopupItem,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>>
where
    W: Write,
    F: FnOnce() -> Blink,
{
    let eng = get_or_init(engine, init_opt);
    let res = eng.substrate().read(&ReadRequest::docid(&item.docid, 0))?;
    let content = fs::read_to_string(&res.path).unwrap_or_default();
    let blocks = parse_blocks(&content, &res.path);
    let parent_text = blocks
        .iter()
        .find(|block| block.docid == item.docid)
        .and_then(|block| {
            block.parent_line.and_then(|line| {
                blocks
                    .iter()
                    .find(|parent| parent.line == line)
                    .map(|parent| parent.text.clone())
            })
        });
    let (dim, reset) = if use_color {
        ("\x1b[2m", "\x1b[0m")
    } else {
        ("", "")
    };
    if let Some(parent) = parent_text {
        writeln!(
            writer,
            "  {dim}under: {}{reset}",
            clean_preview_line(&parent)
        )?;
    }
    let docid = res.docid.clone().unwrap_or_else(|| item.docid.clone());
    let body = res.body.clone();
    echo_captured_block(writer, &docid, &body, Some(1), use_color)?;
    let is_daily_entry = file_date(&res.path).is_some();
    state.last_docids = vec![docid.clone()];
    adopt_capture(
        state,
        LastCaptureTarget {
            docid,
            path: res.path,
            line_start: res.line_start,
            line_end: res.line_end,
            is_daily_entry,
            raw_text: body.clone(),
        },
        body,
    );
    Ok(())
}

fn extract_bare_wikilink(text: &str) -> Option<&str> {
    let inner = text.trim().strip_prefix("[[")?.strip_suffix("]]")?.trim();
    if inner.is_empty() || inner.contains("]]") || inner.contains('\n') {
        return None;
    }
    Some(inner)
}

fn format_rollover_origin(d: NaiveDate, today: NaiveDate) -> String {
    let diff = (today - d).num_days();
    if diff == 1 {
        "yesterday".to_string()
    } else if diff <= 7 {
        format!("{diff}d ago")
    } else {
        format!("overdue \u{00b7} {}", d.format("%b %-d"))
    }
}

fn render_rollover_summary<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    items: &[crate::engine::CheckboxItem],
    today: NaiveDate,
    use_color: bool,
) -> io::Result<()> {
    let (dim, yellow, reset) = if use_color {
        ("\x1b[2m", "\x1b[33m", "\x1b[0m")
    } else {
        ("", "", "")
    };
    writeln!(
        writer,
        "  {yellow}Carryover ({}){reset}  {dim}/tasks \u{00b7} /defer 1 today{reset}",
        items.len()
    )?;
    if state.last_todos.is_empty() {
        state.last_todos = items.iter().map(|i| i.ref_id.clone()).collect();
    }
    for (idx, item) in items.iter().take(3).enumerate() {
        let short_ref: String = item.ref_id.chars().take(6).collect();
        let eff_date = dates::extract_first_iso_date(&item.text)
            .or_else(|| file_date(&item.path))
            .unwrap_or(today);
        let badge = format_rollover_origin(eff_date, today);
        writeln!(
            writer,
            "  [{}] [ ] {}  {yellow}({badge}){reset}  {dim}#{short_ref}{reset}",
            idx + 1,
            item.text
        )?;
    }
    if items.len() > 3 {
        writeln!(
            writer,
            "    {dim}\u{2026} (+{} more){reset}",
            items.len() - 3
        )?;
    }
    Ok(())
}

#[cfg(test)]
fn has_markdown_entries(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.extension().and_then(|e| e.to_str()) == Some("md")
    })
}

fn render_todo_list<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    items: &[crate::engine::CheckboxItem],
    today: NaiveDate,
    use_color: bool,
) -> io::Result<()> {
    state.last_todos = items.iter().map(|i| i.ref_id.clone()).collect();
    if items.is_empty() {
        writeln!(writer, "no open items")?;
        return Ok(());
    }
    let (dim, yellow, reset) = if use_color {
        ("\x1b[2m", "\x1b[33m", "\x1b[0m")
    } else {
        ("", "", "")
    };
    for (idx, item) in items.iter().enumerate() {
        let short_ref: String = item.ref_id.chars().take(6).collect();
        let eff_date = dates::extract_first_iso_date(&item.text).or_else(|| file_date(&item.path));
        if let Some(d) = eff_date.filter(|d| *d < today) {
            let badge = format_rollover_origin(d, today);
            writeln!(
                writer,
                "  [{}] [ ] {}  {yellow}({badge}){reset}  {dim}#{short_ref}{reset}",
                idx + 1,
                item.text
            )?;
        } else if let Some(d) = eff_date.filter(|d| *d > today) {
            writeln!(
                writer,
                "  [{}] [ ] {}  {dim}({})  #{short_ref}{reset}",
                idx + 1,
                item.text,
                d.format("%Y-%m-%d")
            )?;
        } else {
            writeln!(
                writer,
                "  [{}] [ ] {}  {dim}#{short_ref}{reset}",
                idx + 1,
                item.text
            )?;
        }
    }
    Ok(())
}

struct UndoResult {
    message: String,
    restore_draft: Option<String>,
}

fn capture_exact_entry(
    eng: &Blink,
    body: &str,
    target_date: Option<NaiveDate>,
) -> io::Result<crate::engine::NoteRef> {
    match target_date {
        Some(d) => eng.capture_raw_for_date(d, body),
        None => eng.capture_raw(body),
    }
}

fn perform_undo(
    state: &mut ReplState,
    eng: &Blink,
) -> Result<Option<UndoResult>, Box<dyn std::error::Error>> {
    let Some(entry) = state.undo_stack.pop() else {
        return Ok(None);
    };
    match entry {
        UndoEntry::Capture {
            docid,
            body,
            target_date,
        } => {
            eng.mutate(&Mutation::DeleteEntry {
                docid: docid.clone(),
                expected_body: body.clone(),
            })?;
            if state.last_docids.last().is_some_and(|id| id == &docid) {
                state.last_docids.pop();
            }
            forget_capture_docid(state, &docid);
            let restore_draft = Some(strip_capture_decoration_for_restore(&body));
            state.redo_stack.push(UndoEntry::Capture {
                docid: docid.clone(),
                body,
                target_date,
            });
            Ok(Some(UndoResult {
                message: format!("\u{2713} undone #{docid}"),
                restore_draft,
            }))
        }
        UndoEntry::ReplaceLine {
            label,
            path,
            line,
            before_line,
            after_line,
            spawned_docid,
            spawned_body,
        } => {
            if let (Some(sid), Some(sbody)) = (&spawned_docid, &spawned_body) {
                let _ = eng.mutate(&Mutation::DeleteEntry {
                    docid: sid.clone(),
                    expected_body: sbody.clone(),
                });
            }
            eng.mutate(&Mutation::ReplaceLine {
                path: path.clone(),
                line,
                expected: after_line.clone(),
                replacement: before_line.clone(),
            })?;
            state.redo_stack.push(UndoEntry::ReplaceLine {
                label: label.clone(),
                path,
                line,
                before_line,
                after_line,
                spawned_docid,
                spawned_body,
            });
            Ok(Some(UndoResult {
                message: format!("\u{2713} undone {label}"),
                restore_draft: None,
            }))
        }
        UndoEntry::ReplaceLineRange {
            label,
            path,
            line_start,
            before_line_end,
            after_line_end,
            before_text,
            after_text,
        } => {
            eng.mutate(&Mutation::ReplaceLineRange {
                path: path.clone(),
                line_start,
                line_end: after_line_end,
                expected: after_text.clone(),
                replacement: before_text.clone(),
            })?;
            if let Some(lc) = state.last_capture.as_mut() {
                if lc.path == path && lc.line_start == line_start && !lc.is_daily_entry {
                    lc.line_end = before_line_end;
                    lc.raw_text = before_text.clone();
                }
            }
            state.redo_stack.push(UndoEntry::ReplaceLineRange {
                label: label.clone(),
                path,
                line_start,
                before_line_end,
                after_line_end,
                before_text,
                after_text,
            });
            Ok(Some(UndoResult {
                message: format!("\u{2713} undone {label}"),
                restore_draft: None,
            }))
        }
        UndoEntry::ReplaceBlock {
            new_docid,
            before_body,
        } => {
            let current = eng.substrate().read(&ReadRequest::docid(&new_docid, 0))?;
            let restored_body = before_body.clone();
            let receipt = eng.mutate(&Mutation::ReplaceEntry {
                docid: new_docid.clone(),
                expected_body: current.body.clone(),
                new_body: before_body,
            })?;
            let restored_docid = receipt
                .new_docid
                .clone()
                .unwrap_or_else(|| new_docid.clone());
            for slot in &mut state.last_docids {
                if *slot == new_docid {
                    *slot = restored_docid.clone();
                }
            }
            retarget_capture(state, &new_docid, &restored_docid, &restored_body, &receipt);
            state.redo_stack.push(UndoEntry::ReplaceBlock {
                new_docid: restored_docid.clone(),
                before_body: current.body,
            });
            Ok(Some(UndoResult {
                message: format!("\u{2713} undone edit \u{2192} #{restored_docid}"),
                restore_draft: None,
            }))
        }
        UndoEntry::DeleteBlock {
            docid: _,
            body,
            target_date,
        } => {
            let restored = capture_exact_entry(eng, &body, target_date)?;
            let new_docid = restored.docid.clone();
            let is_daily_entry = !eng.substrate().paths().is_note_file(&restored.filepath);
            remember_recent(
                state,
                LastCaptureTarget {
                    docid: new_docid.clone(),
                    path: restored.filepath.clone(),
                    line_start: restored.line_start,
                    line_end: restored.line_end,
                    is_daily_entry,
                    raw_text: restored.note_text.clone(),
                },
            );
            state.last_captured = Some((new_docid.clone(), restored.note_text.clone()));
            state.redo_stack.push(UndoEntry::DeleteBlock {
                docid: new_docid.clone(),
                body,
                target_date,
            });
            Ok(Some(UndoResult {
                message: format!("\u{2713} restored #{new_docid}"),
                restore_draft: None,
            }))
        }
    }
}

fn perform_redo(
    state: &mut ReplState,
    eng: &Blink,
) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let Some(entry) = state.redo_stack.pop() else {
        return Ok(None);
    };
    match entry {
        UndoEntry::Capture {
            docid: _,
            body,
            target_date,
        } => {
            let note = capture_exact_entry(eng, &body, target_date)?;
            let new_id = note.docid.clone();
            let is_daily_entry = !eng.substrate().paths().is_note_file(&note.filepath);
            remember_recent(
                state,
                LastCaptureTarget {
                    docid: new_id.clone(),
                    path: note.filepath.clone(),
                    line_start: note.line_start,
                    line_end: note.line_end,
                    is_daily_entry,
                    raw_text: note.note_text.clone(),
                },
            );
            state.last_captured = Some((new_id.clone(), note.note_text.clone()));
            if matches!(state.focus, ReplFocus::Today | ReplFocus::Day { .. }) {
                state.last_docids.push(new_id.clone());
            }
            state.undo_stack.push(UndoEntry::Capture {
                docid: new_id.clone(),
                body: note.note_text,
                target_date,
            });
            Ok(Some(format!("\u{2713} redone capture #{new_id}")))
        }
        UndoEntry::ReplaceLine {
            label,
            path,
            line,
            before_line,
            after_line,
            spawned_docid: _,
            spawned_body,
        } => {
            eng.mutate(&Mutation::ReplaceLine {
                path: path.clone(),
                line,
                expected: before_line.clone(),
                replacement: after_line.clone(),
            })?;
            let (new_sid, new_sbody) = if let Some(sbody) = spawned_body {
                let target_d = dates::extract_first_iso_date(&sbody)
                    .unwrap_or_else(|| Local::now().date_naive());
                let note = eng.capture_raw_for_date(target_d, &sbody)?;
                (Some(note.docid), Some(note.note_text))
            } else {
                (None, None)
            };
            state.undo_stack.push(UndoEntry::ReplaceLine {
                label: label.clone(),
                path,
                line,
                before_line,
                after_line,
                spawned_docid: new_sid,
                spawned_body: new_sbody,
            });
            Ok(Some(format!("\u{2713} redone {label}")))
        }
        UndoEntry::ReplaceLineRange {
            label,
            path,
            line_start,
            before_line_end,
            after_line_end,
            before_text,
            after_text,
        } => {
            eng.mutate(&Mutation::ReplaceLineRange {
                path: path.clone(),
                line_start,
                line_end: before_line_end,
                expected: before_text.clone(),
                replacement: after_text.clone(),
            })?;
            if let Some(lc) = state.last_capture.as_mut() {
                if lc.path == path && lc.line_start == line_start && !lc.is_daily_entry {
                    lc.line_end = after_line_end;
                    lc.raw_text = after_text.clone();
                }
            }
            state.undo_stack.push(UndoEntry::ReplaceLineRange {
                label: label.clone(),
                path,
                line_start,
                before_line_end,
                after_line_end,
                before_text,
                after_text,
            });
            Ok(Some(format!("\u{2713} redone {label}")))
        }
        UndoEntry::ReplaceBlock {
            new_docid,
            before_body,
        } => {
            let current = eng.substrate().read(&ReadRequest::docid(&new_docid, 0))?;
            let redone_body = before_body.clone();
            let receipt = eng.mutate(&Mutation::ReplaceEntry {
                docid: new_docid.clone(),
                expected_body: current.body.clone(),
                new_body: before_body,
            })?;
            let redone_id = receipt
                .new_docid
                .clone()
                .unwrap_or_else(|| new_docid.clone());
            for slot in &mut state.last_docids {
                if *slot == new_docid {
                    *slot = redone_id.clone();
                }
            }
            retarget_capture(state, &new_docid, &redone_id, &redone_body, &receipt);
            state.undo_stack.push(UndoEntry::ReplaceBlock {
                new_docid: redone_id.clone(),
                before_body: current.body,
            });
            Ok(Some(format!("\u{2713} redone edit \u{2192} #{redone_id}")))
        }
        UndoEntry::DeleteBlock {
            docid,
            body,
            target_date,
        } => {
            eng.mutate(&Mutation::DeleteEntry {
                docid: docid.clone(),
                expected_body: body.clone(),
            })?;
            forget_capture_docid(state, &docid);
            state.undo_stack.push(UndoEntry::DeleteBlock {
                docid,
                body,
                target_date,
            });
            Ok(Some("\u{2713} redone delete".into()))
        }
    }
}

fn prepare_edit_replacement(
    body: &str,
    existing_ref: Option<&str>,
    preserve_prefix: Option<&str>,
    today: NaiveDate,
) -> String {
    let effective = convert_trailing_todo(body);
    let body = effective.as_deref().unwrap_or(body);
    if let Some(normalized) = normalize_checkbox_capture(body) {
        let scheduled = dates::apply_task_scheduling(&normalized, today);
        let expanded = dates::expand_natural_date_links(&scheduled, today);
        return reattach_checkbox_ref(&expanded, existing_ref);
    }

    let trimmed_first = body.split('\n').next().unwrap_or("").trim_start();
    if trimmed_first.starts_with("[x] ")
        || trimmed_first.starts_with("[X] ")
        || trimmed_first.starts_with("- [x] ")
        || trimmed_first.starts_with("- [X] ")
    {
        let normalized = if trimmed_first.starts_with("- ") {
            body.to_string()
        } else {
            let mut parts = body.splitn(2, '\n');
            let first = parts.next().unwrap_or("").trim_start();
            match parts.next() {
                Some(tail) => format!("- {first}\n{tail}"),
                None => format!("- {first}"),
            }
        };
        let expanded = dates::expand_natural_date_links(&normalized, today);
        return reattach_checkbox_ref(&expanded, existing_ref);
    }

    if let Some(ref_id) = existing_ref {
        let as_task = {
            let mut parts = body.splitn(2, '\n');
            let first = parts.next().unwrap_or("").trim_start();
            let first_clean = first
                .strip_prefix("- ")
                .or_else(|| first.strip_prefix("* "))
                .unwrap_or(first);
            match parts.next() {
                Some(tail) => format!("- [ ] {first_clean}\n{tail}"),
                None => format!("- [ ] {first_clean}"),
            }
        };
        let scheduled = dates::apply_task_scheduling(&as_task, today);
        let expanded = dates::expand_natural_date_links(&scheduled, today);
        return reattach_checkbox_ref(&expanded, Some(ref_id));
    }

    let expanded = dates::expand_natural_date_links(body, today);
    let Some(prefix) = preserve_prefix else {
        return expanded;
    };
    let mut parts = expanded.splitn(2, '\n');
    let first = parts.next().unwrap_or("");
    let b = first.trim_start().as_bytes();
    let already_has_ts = b.len() >= 6
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[2] == b':'
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
        && b[5] == b' ';
    let new_first = if already_has_ts {
        first.to_string()
    } else {
        format!("{prefix}{}", first.trim_start())
    };
    match parts.next() {
        Some(tail) => format!("{new_first}\n{tail}"),
        None => new_first,
    }
}

fn connect_last_entry<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    raw_target: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(token) = session::format_connect_token(raw_target) else {
        writeln!(writer, "usage: /connect <page|#tag>")?;
        return Ok(());
    };

    if let Some(last) = state.last_capture.clone() {
        if !last.is_daily_entry {
            let content = fs::read_to_string(&last.path)?;
            let all_lines: Vec<&str> = content.lines().collect();
            let start_idx = (last.line_start as usize).saturating_sub(1);
            let end_idx = last.line_end as usize;
            if start_idx >= all_lines.len() || end_idx > all_lines.len() || start_idx >= end_idx {
                writeln!(writer, "error: last captured line moved on disk")?;
                return Ok(());
            }
            let current_raw = all_lines[start_idx..end_idx].join("\n");
            let updated_raw = append_token_before_ref(&current_raw, &token);
            let receipt = eng.mutate(&Mutation::ReplaceLineRange {
                path: last.path.clone(),
                line_start: last.line_start,
                line_end: last.line_end,
                expected: current_raw.clone(),
                replacement: updated_raw.clone(),
            })?;
            if let Some(lc) = state.last_capture.as_mut() {
                lc.line_end = receipt.line_end;
                lc.raw_text = updated_raw.clone();
            }
            state.record_undo(UndoEntry::ReplaceLineRange {
                label: format!("connect {token}"),
                path: last.path,
                line_start: last.line_start,
                before_line_end: last.line_end,
                after_line_end: receipt.line_end,
                before_text: current_raw,
                after_text: updated_raw.clone(),
            });
            let preview = hide_checkbox_ref(
                updated_raw
                    .lines()
                    .next()
                    .unwrap_or(&updated_raw)
                    .trim_start(),
            );
            writeln!(writer, "  \u{21b3} {preview}")?;
            return Ok(());
        }
    }

    let docid = state
        .last_capture
        .as_ref()
        .map(|lc| lc.docid.clone())
        .or_else(|| state.last_docids.last().cloned());
    let Some(old_docid) = docid else {
        writeln!(
            writer,
            "nothing to connect yet (capture a note or URL first, or open a /page with unlinked mentions)"
        )?;
        return Ok(());
    };

    let current = eng.substrate().read(&ReadRequest::docid(&old_docid, 0))?;
    let new_body = append_token_before_ref(&current.body, &token);
    let receipt = eng.mutate(&Mutation::ReplaceEntry {
        docid: old_docid.clone(),
        expected_body: current.body.clone(),
        new_body: new_body.clone(),
    })?;
    let new_id = receipt.new_docid.unwrap_or_else(|| old_docid.clone());
    for slot in &mut state.last_docids {
        if *slot == old_docid {
            *slot = new_id.clone();
        }
    }
    if state
        .last_capture
        .as_ref()
        .is_some_and(|lc| lc.docid == old_docid)
    {
        if let Ok(updated) = eng.substrate().read(&ReadRequest::docid(&new_id, 0)) {
            state.last_capture = Some(LastCaptureTarget {
                docid: new_id.clone(),
                path: updated.path,
                line_start: updated.line_start,
                line_end: updated.line_end,
                is_daily_entry: true,
                raw_text: updated.body,
            });
        }
    }
    state.last_captured = Some((new_id.clone(), new_body.clone()));
    state.record_undo(UndoEntry::ReplaceBlock {
        new_docid: new_id,
        before_body: current.body,
    });
    let clean_first = hide_checkbox_ref(new_body.lines().next().unwrap_or(&new_body).trim_start());
    writeln!(writer, "  \u{21b3} {clean_first}")?;
    Ok(())
}

#[cfg(any(unix, windows))]
fn is_task_text(text: &str) -> bool {
    let first = text.split('\n').next().unwrap_or("").trim_start();
    first.starts_with("[ ] ")
        || first.starts_with("[] ")
        || first.starts_with("[x] ")
        || first.starts_with("[X] ")
        || first == "[ ]"
        || first == "[]"
}

#[cfg(any(unix, windows))]
fn open_inline_edit_from_read<C: ComposerCallbacks>(
    state: &mut ReplState,
    res: &blink_core::ReadResult,
    docid: &str,
    composer: &mut ComposerState,
    cb: &mut C,
) -> Result<(), String> {
    if let Some((idx, _)) = state
        .last_docids
        .iter()
        .enumerate()
        .find(|(_, id)| id.as_str() == docid)
    {
        let label = format!("#{}", idx + 1);
        return open_inline_edit_daily_body(state, docid, &res.body, label, composer, cb);
    }
    let short: String = docid.chars().take(6).collect();
    open_inline_edit_daily_body(state, docid, &res.body, format!("#{short}"), composer, cb)
}

#[cfg(any(unix, windows))]
fn open_inline_edit_daily_body<C: ComposerCallbacks>(
    state: &mut ReplState,
    docid: &str,
    body: &str,
    label: String,
    composer: &mut ComposerState,
    cb: &mut C,
) -> Result<(), String> {
    let (clean, existing_ref, timestamp_prefix) = extract_daily_edit_parts(body);
    let is_task = existing_ref.is_some() || is_task_text(&clean);
    state.pending_edit = Some(PendingInlineEdit::DailyEntry {
        docid: docid.to_string(),
        original_body: body.to_string(),
        existing_ref,
        timestamp_prefix,
    });
    composer.enter_inline_edit(label, clean, is_task, cb);
    Ok(())
}

#[cfg(any(unix, windows))]
fn open_inline_edit_file_range<C: ComposerCallbacks>(
    state: &mut ReplState,
    path: &Path,
    line_start: u32,
    line_end: u32,
    label: String,
    composer: &mut ComposerState,
    cb: &mut C,
) -> Result<(), String> {
    let content = fs::read_to_string(path).map_err(|e| format!("read error: {e}"))?;
    let all_lines: Vec<&str> = content.lines().collect();
    let start_idx = (line_start as usize).saturating_sub(1);
    let end_idx = line_end as usize;
    if start_idx >= all_lines.len() || end_idx > all_lines.len() || start_idx >= end_idx {
        return Err("target lines moved on disk".into());
    }
    let original_raw = all_lines[start_idx..end_idx].join("\n");
    open_inline_edit_range_body(
        state,
        path,
        line_start..=line_end,
        original_raw,
        label,
        composer,
        cb,
    );
    Ok(())
}

fn line_indent_and_bullet(raw: &str) -> (String, bool) {
    let first = raw.lines().next().unwrap_or_default();
    let indent_len = first
        .bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    let base_indent = first[..indent_len].to_string();
    let after_indent = &first[indent_len..];
    let had_bullet = after_indent.starts_with("- ")
        || after_indent.starts_with("* ")
        || after_indent.starts_with("+ ");
    (base_indent, had_bullet)
}

fn rebuild_line_range_replacement(formatted: &str, base_indent: &str, had_bullet: bool) -> String {
    let mut rebuilt = Vec::new();
    for (idx, line) in formatted.split('\n').enumerate() {
        if idx == 0 && had_bullet {
            let t = line.trim_start();
            if t.starts_with("- ")
                || t.starts_with("* ")
                || t.starts_with("+ ")
                || t.starts_with('#')
            {
                rebuilt.push(format!("{base_indent}{t}"));
            } else {
                rebuilt.push(format!("{base_indent}- {t}"));
            }
        } else if line.trim().is_empty() {
            rebuilt.push(String::new());
        } else {
            rebuilt.push(format!("{base_indent}{line}"));
        }
    }
    rebuilt.join("\n")
}

fn delete_checkbox_item(
    eng: &Blink,
    state: &mut ReplState,
    task: &crate::engine::CheckboxItem,
) -> Result<(), Box<dyn std::error::Error>> {
    let content = fs::read_to_string(&task.path)?;
    let entry = parse_entries(&content, &task.path)
        .into_iter()
        .find(|entry| entry.line_start <= task.line && task.line <= entry.line_end)
        .ok_or_else(|| io::Error::other("task moved on disk"))?;
    let single_line = entry.line_start == entry.line_end;
    let removed_line = (task.line - entry.line_start) as usize;
    let mut kept: Vec<&str> = entry.body.lines().collect();
    let emptied = if removed_line < kept.len() {
        kept.remove(removed_line);
        kept.iter().all(|line| line.trim().is_empty())
    } else {
        false
    };
    if single_line || emptied {
        eng.mutate(&Mutation::DeleteEntry {
            docid: entry.docid.clone(),
            expected_body: entry.body.clone(),
        })?;
        state.record_undo(UndoEntry::DeleteBlock {
            docid: entry.docid,
            body: entry.body,
            target_date: file_date(&task.path),
        });
    } else {
        let new_body = kept.join("\n");
        let receipt = eng.mutate(&Mutation::ReplaceEntry {
            docid: entry.docid.clone(),
            expected_body: entry.body.clone(),
            new_body,
        })?;
        let new_docid = receipt.new_docid.unwrap_or(entry.docid);
        state.record_undo(UndoEntry::ReplaceBlock {
            new_docid,
            before_body: entry.body,
        });
    }
    Ok(())
}

#[cfg(any(unix, windows))]
fn open_inline_edit_range_body<C: ComposerCallbacks>(
    state: &mut ReplState,
    path: &Path,
    lines: std::ops::RangeInclusive<u32>,
    original_raw: String,
    label: String,
    composer: &mut ComposerState,
    cb: &mut C,
) {
    let (base_indent, _) = line_indent_and_bullet(&original_raw);
    let existing_ref = extract_checkbox_ref(&original_raw);
    let without_ref = hide_checkbox_ref(&original_raw);

    let mut had_bullet = false;
    let mut cleaned_lines = Vec::new();
    for (idx, line) in without_ref.split('\n').enumerate() {
        let stripped = line.strip_prefix(&base_indent).unwrap_or(line.trim_start());
        if idx == 0 {
            if let Some(after) = stripped
                .strip_prefix("- ")
                .or_else(|| stripped.strip_prefix("* "))
                .or_else(|| stripped.strip_prefix("+ "))
            {
                had_bullet = true;
                cleaned_lines.push(after.to_string());
            } else {
                cleaned_lines.push(stripped.to_string());
            }
        } else {
            cleaned_lines.push(stripped.to_string());
        }
    }
    let clean_text = cleaned_lines.join("\n");
    let is_task = existing_ref.is_some() || is_task_text(&clean_text);
    state.pending_edit = Some(PendingInlineEdit::FileLineRange {
        path: path.to_path_buf(),
        line_start: *lines.start(),
        line_end: *lines.end(),
        original_raw,
        base_indent,
        had_bullet,
        existing_ref,
    });
    composer.enter_inline_edit(label, clean_text, is_task, cb);
}

#[cfg(any(unix, windows))]
fn open_capture_for_edit<F>(
    state: &mut ReplState,
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
    target: &LastCaptureTarget,
) -> bool
where
    F: FnOnce() -> Blink,
{
    state.last_capture = Some(target.clone());
    state.last_captured = Some((target.docid.clone(), target.raw_text.clone()));
    if target.is_daily_entry {
        let read_res = {
            let eng = get_or_init(cb.engine, cb.init_opt);
            eng.substrate().read(&ReadRequest::docid(&target.docid, 0))
        };
        if let Ok(res) = read_res {
            return open_inline_edit_from_read(state, &res, &target.docid, composer, cb).is_ok();
        }
        return false;
    }
    let label = target
        .path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("note")
        .to_string();
    match open_inline_edit_file_range(
        state,
        &target.path,
        target.line_start,
        target.line_end,
        label,
        composer,
        cb,
    ) {
        Ok(()) => true,
        Err(err) => {
            composer.notice = Some(err);
            true
        }
    }
}

#[cfg(any(unix, windows))]
fn open_inline_edit_last<F>(
    state: &mut ReplState,
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
) where
    F: FnOnce() -> Blink,
{
    if state.pending_edit.is_some() && !state.recent_captures.is_empty() {
        let current = state.edit_cursor.unwrap_or(state.recent_captures.len() - 1);
        let next = current.saturating_sub(1);
        state.edit_cursor = Some(next);
        state.pending_edit = None;
        let target = state.recent_captures[next].clone();
        if open_capture_for_edit(state, composer, cb, &target) {
            return;
        }
    } else if !state.recent_captures.is_empty() {
        state.edit_cursor = Some(state.recent_captures.len() - 1);
    }

    if let Some(last) = state.last_capture.clone() {
        if last.is_daily_entry {
            let read_res = {
                let eng = get_or_init(cb.engine, cb.init_opt);
                eng.substrate().read(&ReadRequest::docid(&last.docid, 0))
            };
            if let Ok(res) = read_res {
                let _ = open_inline_edit_from_read(state, &res, &last.docid, composer, cb);
                return;
            }
        } else {
            let label = last
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("note")
                .to_string();
            match open_inline_edit_file_range(
                state,
                &last.path,
                last.line_start,
                last.line_end,
                label,
                composer,
                cb,
            ) {
                Ok(()) => return,
                Err(err) => {
                    composer.notice = Some(err);
                    return;
                }
            }
        }
    }

    if let Some(last_id) = state.last_docids.last().cloned() {
        let read_res = {
            let eng = get_or_init(cb.engine, cb.init_opt);
            eng.substrate().read(&ReadRequest::docid(&last_id, 0))
        };
        match read_res {
            Ok(res) => {
                let _ = open_inline_edit_from_read(state, &res, &last_id, composer, cb);
            }
            Err(err) => composer.notice = Some(err.to_string()),
        }
        return;
    }

    composer.notice = Some("nothing captured to edit yet".into());
}

#[cfg(any(unix, windows))]
fn commit_inline_edit<W, F>(
    writer: &mut W,
    state: &mut ReplState,
    engine: &mut Option<Blink>,
    init_opt: &mut Option<F>,
    new_text: &str,
    use_color: bool,
) -> Result<Option<String>, Box<dyn std::error::Error>>
where
    W: Write,
    F: FnOnce() -> Blink,
{
    let Some(pending) = state.pending_edit.take() else {
        return Ok(None);
    };
    let trimmed = new_text.trim();
    if trimmed.is_empty() {
        return Ok(Some("edit ignored (empty text)".into()));
    }
    let today = Local::now().date_naive();
    let (green, dim, reset) = if use_color {
        ("\x1b[32m", "\x1b[2m", "\x1b[0m")
    } else {
        ("", "", "")
    };

    match pending {
        PendingInlineEdit::DailyEntry {
            docid,
            original_body,
            existing_ref,
            timestamp_prefix,
        } => {
            let eng = get_or_init(engine, init_opt);
            let new_body = prepare_edit_replacement(
                trimmed,
                existing_ref.as_deref(),
                timestamp_prefix.as_deref(),
                today,
            );
            let receipt = eng.mutate(&Mutation::ReplaceEntry {
                docid: docid.clone(),
                expected_body: original_body.clone(),
                new_body: new_body.clone(),
            })?;
            let new_id = receipt.new_docid.clone().unwrap_or_else(|| docid.clone());
            for slot in &mut state.last_docids {
                if *slot == docid {
                    *slot = new_id.clone();
                }
            }
            if new_id != docid {
                state.recent_captures.retain(|cap| cap.docid != docid);
            }
            let is_daily_entry = !eng.substrate().paths().is_note_file(&receipt.path);
            state.last_captured = Some((new_id.clone(), new_body.clone()));
            remember_recent(
                state,
                LastCaptureTarget {
                    docid: new_id.clone(),
                    path: receipt.path,
                    line_start: receipt.line_start,
                    line_end: receipt.line_end,
                    is_daily_entry,
                    raw_text: new_body.clone(),
                },
            );
            state.record_undo(UndoEntry::ReplaceBlock {
                new_docid: new_id.clone(),
                before_body: original_body,
            });
            let preview = hide_checkbox_ref(new_body.lines().next().unwrap_or(&new_body));
            writeln!(
                writer,
                "  {green}\u{2713}{reset} updated {dim}#{new_id}{reset}  {preview}"
            )?;
            Ok(None)
        }
        PendingInlineEdit::FileLineRange {
            path,
            line_start,
            line_end,
            original_raw,
            base_indent,
            had_bullet,
            existing_ref,
        } => {
            let eng = get_or_init(engine, init_opt);
            let formatted = prepare_edit_replacement(trimmed, existing_ref.as_deref(), None, today);
            let replacement = rebuild_line_range_replacement(&formatted, &base_indent, had_bullet);
            let receipt = eng.mutate(&Mutation::ReplaceLineRange {
                path: path.clone(),
                line_start,
                line_end,
                expected: original_raw.clone(),
                replacement: replacement.clone(),
            })?;
            if let Some(lc) = state.last_capture.as_mut() {
                if lc.path == path && lc.line_start == line_start && !lc.is_daily_entry {
                    lc.line_end = receipt.line_end;
                    lc.raw_text = replacement.clone();
                }
            }
            state.record_undo(UndoEntry::ReplaceLineRange {
                label: format!("edit line {line_start}"),
                path,
                line_start,
                before_line_end: line_end,
                after_line_end: receipt.line_end,
                before_text: original_raw,
                after_text: replacement.clone(),
            });
            let preview = hide_checkbox_ref(replacement.lines().next().unwrap_or("").trim_start());
            writeln!(writer, "  {green}\u{2713}{reset} updated  {preview}")?;
            Ok(None)
        }
    }
}

#[cfg(any(unix, windows))]
fn indent_last_target<F>(
    state: &mut ReplState,
    engine: &mut Option<Blink>,
    init_opt: &mut Option<F>,
    composer: &mut ComposerState,
) where
    F: FnOnce() -> Blink,
{
    if let ReplFocus::Zoom {
        meeting: Some(m), ..
    } = state.focus.clone()
    {
        let Some(last) = state
            .last_capture
            .clone()
            .filter(|lc| lc.path == m.path && lc.line_start > m.meeting_line && !lc.is_daily_entry)
        else {
            composer.notice = Some("capture a meeting line first before nesting".into());
            return;
        };
        let preview = extract_title(&hide_checkbox_ref(&last.raw_text));
        let mut next_m = m.clone();
        next_m.nested_depth = (next_m.nested_depth + 1).min(6);
        let lvl = next_m.nested_depth;
        state.current_node_title = None;
        state.last_unlinked.clear();
        state.push_nav_before(&NavLocation::Zoom {
            path: last.path.clone(),
            parent_line: last.line_start,
        });
        state.zoom_stack.push(state.focus.clone());
        state.focus = ReplFocus::Zoom {
            date_label: m.date.format("%Y-%m-%d").to_string(),
            path: last.path,
            parent_line: last.line_start,
            parent_preview: preview,
            meeting: Some(next_m),
        };
        composer.set_mode(state.to_composer_mode());
        composer.notice = Some(format!(
            "nesting at level {lvl} \u{00b7} shift+tab or esc to outdent"
        ));
        return;
    }

    let (target_path, target_line, preview) = if let Some(last) = state.last_capture.clone() {
        let preview = extract_title(&hide_checkbox_ref(&last.raw_text));
        (last.path, last.line_start, preview)
    } else {
        let eng = get_or_init(engine, init_opt);
        let Some(docid) = resolve_zoom_docid(eng, state, None) else {
            composer.notice = Some("capture a line first before nesting".into());
            return;
        };
        let Ok(res) = eng.substrate().read(&ReadRequest::docid(&docid, 0)) else {
            composer.notice = Some("capture a line first before nesting".into());
            return;
        };
        let preview = extract_title(&hide_checkbox_ref(&res.body));
        (res.path, res.line_start, preview)
    };

    if matches!(
        &state.focus,
        ReplFocus::Zoom { path, parent_line, .. }
            if path == &target_path && *parent_line == target_line
    ) {
        composer.notice = Some("already nesting under this line".into());
        return;
    }

    let date_label = target_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("note")
        .to_string();
    state.current_node_title = None;
    state.last_unlinked.clear();
    state.push_nav_before(&NavLocation::Zoom {
        path: target_path.clone(),
        parent_line: target_line,
    });
    state.zoom_stack.push(state.focus.clone());
    state.focus = ReplFocus::Zoom {
        date_label,
        path: target_path,
        parent_line: target_line,
        parent_preview: preview.clone(),
        meeting: None,
    };
    composer.set_mode(state.to_composer_mode());
    composer.notice = Some(format!(
        "nesting under: {preview} \u{00b7} shift+tab outdent"
    ));
}

#[cfg(any(unix, windows))]
fn outdent_current_focus(state: &mut ReplState, composer: &mut ComposerState) {
    if matches!(state.focus, ReplFocus::Zoom { .. }) {
        state.focus = state.zoom_stack.pop().unwrap_or(ReplFocus::Today);
        composer.set_mode(state.to_composer_mode());
        composer.notice = Some(match &state.focus {
            ReplFocus::Zoom {
                meeting: Some(m), ..
            } if m.nested_depth > 0 => format!("outdented to level {}", m.nested_depth),
            ReplFocus::Zoom {
                meeting: Some(_), ..
            } => "back to meeting top level".into(),
            _ => "outdented".into(),
        });
    } else {
        composer.notice = Some("not inside a nested block".into());
    }
}

fn open_and_focus_node<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    target: &str,
    record_nav: bool,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    match eng.open_node(target) {
        Ok(view) => {
            if record_nav {
                state.push_nav_before(&NavLocation::Node(view.node.title.clone()));
            }
            render_node_view(writer, state, &view, use_color)?;
            state.focus = ReplFocus::Node {
                title: view.node.title.clone(),
                path: view.node.path.clone(),
                backlinks: view.linked.len(),
                unlinked: view.unlinked.len(),
            };
        }
        Err(err) => writeln!(writer, "error: {err}")?,
    }
    Ok(())
}

fn navigate_to_location<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    loc: &NavLocation,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let today = Local::now().date_naive();
    match loc {
        NavLocation::Today => focus_and_render_day(writer, state, eng, today, today, use_color),
        NavLocation::Scope(kind) => {
            state.focus = ReplFocus::Scope(*kind);
            Ok(())
        }
        NavLocation::Day(d) => focus_and_render_day(writer, state, eng, *d, today, use_color),
        NavLocation::Node(title) => {
            open_and_focus_node(writer, state, eng, title, false, use_color)
        }
        NavLocation::Zoom { path, parent_line } => {
            if let Ok(res) = eng.substrate().read(&ReadRequest::file(path)) {
                if let Some(entry) = parse_entries(&res.body, path)
                    .into_iter()
                    .find(|e| e.line_start == *parent_line)
                {
                    let preview = extract_title(&entry.body);
                    let date_label = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("note")
                        .to_string();
                    writeln!(writer, "zoom: {} (#{})", preview, entry.docid)?;
                    let (dim, reset) = if use_color {
                        ("\x1b[2m", "\x1b[0m")
                    } else {
                        ("", "")
                    };
                    for child in nested_child_lines(&entry.body) {
                        writeln!(writer, "  {dim}{child}{reset}")?;
                    }
                    state.focus = ReplFocus::Zoom {
                        date_label,
                        path: path.clone(),
                        parent_line: entry.line_start,
                        parent_preview: preview,
                        meeting: None,
                    };
                    return Ok(());
                }
            }
            writeln!(writer, "zoom target no longer exists")?;
            Ok(())
        }
    }
}

fn parse_todo_indices(raw: &str, max_len: usize) -> Option<Vec<usize>> {
    if max_len == 0 || raw.trim().is_empty() {
        return None;
    }
    let tokens: Vec<&str> = raw
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let mut indices = Vec::with_capacity(tokens.len());
    for tok in tokens {
        let stripped = tok.strip_prefix('#').filter(|d| (1..=3).contains(&d.len()));
        let n = stripped.unwrap_or(tok).parse::<usize>().ok()?;
        if n == 0 || n > max_len {
            return None;
        }
        if !indices.contains(&n) {
            indices.push(n);
        }
    }
    Some(indices)
}

fn extract_daily_edit_parts(body: &str) -> (String, Option<String>, Option<String>) {
    let existing_ref = extract_checkbox_ref(body);
    let mut lines = body.lines();
    let Some(first) = lines.next() else {
        return (String::new(), None, None);
    };
    let no_ref = hide_checkbox_ref(first);
    let mut clean = no_ref.trim_start();
    clean = clean
        .strip_prefix("- ")
        .or_else(|| clean.strip_prefix("* "))
        .unwrap_or(clean);
    let mut timestamp_prefix = None;
    let b = clean.as_bytes();
    if b.len() >= 6
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[2] == b':'
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
        && b[5] == b' '
    {
        timestamp_prefix = Some(clean[..6].to_string());
        clean = &clean[6..];
    }
    let mut out = clean.to_string();
    for rest in lines {
        out.push('\n');
        out.push_str(rest);
    }
    (out, existing_ref, timestamp_prefix)
}

fn strip_capture_decoration_for_restore(body: &str) -> String {
    extract_daily_edit_parts(body).0
}

fn nested_child_lines(body: &str) -> Vec<String> {
    body.lines()
        .skip(1)
        .map(hide_checkbox_ref)
        .filter(|l| !l.trim().is_empty())
        .collect()
}

fn print_repl_matches<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    results: &[crate::engine::SearchResult],
) -> io::Result<()> {
    state.last_docids.clear();
    if results.is_empty() {
        writeln!(writer, "no matches")?;
        return Ok(());
    }
    for (idx, r) in results.iter().enumerate() {
        state.last_docids.push(r.docid.clone());
        remember_recent(
            state,
            LastCaptureTarget {
                docid: r.docid.clone(),
                path: PathBuf::from(&r.path),
                line_start: r.line_start,
                line_end: r.line_end,
                is_daily_entry: file_date(Path::new(&r.path)).is_some(),
                raw_text: r.body.clone(),
            },
        );
        writeln!(writer, "[{}] #{} {}", idx + 1, r.docid, r.display)?;
        let children = nested_child_lines(&r.body);
        for child in children.iter().take(3) {
            writeln!(writer, "    {child}")?;
        }
        if children.len() > 3 {
            writeln!(writer, "    \u{2026} (+{} more)", children.len() - 3)?;
        }
    }
    Ok(())
}

fn echo_submitted_command<W: Write>(
    writer: &mut W,
    line: &str,
    meeting_indent: Option<usize>,
    use_color: bool,
) -> io::Result<()> {
    let indent = meeting_indent
        .map(|lvl| "  ".repeat(lvl))
        .unwrap_or_default();
    let prefix = if meeting_indent.is_some() {
        MEET_PROMPT_STR
    } else {
        PROMPT_STR
    };
    let (dim, reset) = if use_color {
        ("\x1b[2m", "\x1b[0m")
    } else {
        ("", "")
    };
    let mut lines = line.split('\n');
    if let Some(first) = lines.next() {
        writeln!(writer, "  {indent}{dim}{prefix}{first}{reset}")?;
    }
    for rest in lines {
        writeln!(writer, "    {indent}{dim}{rest}{reset}")?;
    }
    Ok(())
}

#[cfg(any(unix, windows))]
fn clip_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    if max_chars <= 1 {
        return s.chars().take(max_chars).collect();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('\u{2026}');
    out
}

#[cfg(any(unix, windows))]
fn write_help_entry<W: Write>(
    writer: &mut W,
    left: &str,
    desc: &str,
    max_w: usize,
    dim: &str,
    reset: &str,
) -> io::Result<()> {
    if max_w >= 64 {
        let left_clipped = clip_chars(left, 24);
        let clipped_desc = clip_chars(desc, max_w.saturating_sub(27));
        writeln!(writer, "  {left_clipped:<24} {dim}{clipped_desc}{reset}")
    } else {
        let left_clipped = clip_chars(left, max_w.saturating_sub(2));
        let desc_clipped = clip_chars(desc, max_w.saturating_sub(4));
        writeln!(writer, "  {left_clipped}")?;
        writeln!(writer, "    {dim}{desc_clipped}{reset}")
    }
}

#[cfg(any(unix, windows))]
fn print_interactive_help<W: Write>(
    writer: &mut W,
    use_color: bool,
    width: usize,
) -> io::Result<()> {
    let max_w = width.max(20);
    let (dim, bold, reset) = if use_color {
        ("\x1b[2m", "\x1b[1m", "\x1b[0m")
    } else {
        ("", "", "")
    };
    writeln!(writer, "{bold}natural gestures{reset}")?;
    for (left, desc) in [
        (
            "\u{2191} (empty)",
            "Slack-style inline edit of last note/task",
        ),
        ("tab / shift+tab", "nest or outdent bullets (incl. /meet)"),
        ("shift+\u{21b5} (or \\)", "multiline nested block"),
        ("esc esc", "undo last capture or edit"),
        ("ctrl+p / ctrl+n", "recall command history"),
        (
            "[[page]] / #[tag]",
            "wikilink or multi-word tag autocomplete",
        ),
        ("#p1..#p3 / next week", "task priorities & natural dates"),
        ("space / ↵ in tasks", "complete or reopen the selected task"),
        ("tab / shift+tab in tasks", "raise or lower priority"),
        ("shift+↑↓ in tasks", "move the selected task"),
        (
            "^r / ^e / ^t in tasks",
            "reschedule, edit, or show completed",
        ),
        ("?<query>", "live incremental search (or Ctrl+R)"),
        ("ctrl+g", "edit draft or focused page in $EDITOR"),
    ] {
        write_help_entry(writer, left, desc, max_w, dim, reset)?;
    }
    writeln!(writer, "{bold}commands{reset}")?;
    for spec in SLASH_COMMANDS {
        let left = if spec.usage.is_empty() {
            spec.name.to_string()
        } else {
            format!("{} {}", spec.name, spec.usage)
        };
        write_help_entry(writer, &left, spec.description, max_w, dim, reset)?;
    }

    let more_parts = [
        "/connect",
        "/zoom",
        "/promote",
        "/defer",
        "/template",
        "/alias",
        "/recent",
        "/rm",
        "/redo",
        "/home",
        "/get",
        "/go <n>",
        "/note",
        "/reindex",
        "/recover",
    ];
    let mut line_buf = String::from("  more: ");
    for (idx, part) in more_parts.iter().enumerate() {
        let sep = if idx == 0 { "" } else { " \u{00b7} " };
        let candidate_len = line_buf.chars().count() + sep.chars().count() + part.chars().count();
        if candidate_len <= max_w {
            line_buf.push_str(sep);
            line_buf.push_str(part);
        } else {
            writeln!(writer, "{dim}{line_buf}{reset}")?;
            line_buf = format!("    {part}");
        }
    }
    if !line_buf.trim().is_empty() {
        let clipped = clip_chars(&line_buf, max_w);
        writeln!(writer, "{dim}{clipped}{reset}")?;
    }
    Ok(())
}

fn focus_and_render_day<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    date: NaiveDate,
    today: NaiveDate,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    state.refresh_today_label();
    state.current_node_title = None;
    state.last_unlinked.clear();
    let view = eng.open_day(date)?;
    render_day_view(writer, state, &view, use_color, None)?;
    if date == today {
        if let Ok(rollover) = eng.list_rollover_checkboxes(today) {
            if !rollover.is_empty() {
                render_rollover_summary(writer, state, &rollover, today, use_color)?;
            }
        }
        state.focus = ReplFocus::Today;
    } else {
        state.focus = ReplFocus::Day {
            date,
            label: date.format("%a, %b %-d").to_string(),
        };
    }
    Ok(())
}

fn render_day_view<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    view: &DayView,
    use_color: bool,
    max_items: Option<usize>,
) -> io::Result<()> {
    let (dim, bold, cyan, reset) = if use_color {
        ("\x1b[2m", "\x1b[1m", "\x1b[36m", "\x1b[0m")
    } else {
        ("", "", "", "")
    };
    let day_label = view.date.format("%a, %b %-d").to_string();
    writeln!(
        writer,
        "  {cyan}\u{25c7}{reset} {bold}{}{reset}  {dim}{day_label}{reset}",
        view.date_str
    )?;
    state.last_docids = view.entries.iter().map(|r| r.docid.clone()).collect();
    for hit in &view.scheduled {
        state.last_docids.push(hit.source_docid.clone());
    }
    for entry in &view.entries {
        remember_recent(
            state,
            LastCaptureTarget {
                docid: entry.docid.clone(),
                path: PathBuf::from(&entry.path),
                line_start: entry.line_start,
                line_end: entry.line_end,
                is_daily_entry: true,
                raw_text: entry.body.clone(),
            },
        );
    }
    let entry_limit = max_items.unwrap_or(usize::MAX);
    if view.entries.is_empty() && view.scheduled.is_empty() {
        writeln!(writer, "  {dim}(empty day){reset}")?;
        return Ok(());
    }
    let start_idx = match max_items {
        Some(limit) if view.entries.len() > limit => view.entries.len() - limit,
        _ => 0,
    };
    if start_idx > 0 {
        writeln!(
            writer,
            "  {dim}  \u{2191} {start_idx} earlier today \u{00b7} /today to show all{reset}"
        )?;
    }
    for (idx, r) in view.entries.iter().enumerate().skip(start_idx) {
        writeln!(
            writer,
            "  [{}] {dim}#{}{reset} {}",
            idx + 1,
            r.docid,
            r.display
        )?;
        let children = nested_child_lines(&r.body);
        let child_limit = if max_items.is_some() { 3 } else { usize::MAX };
        for child in children.iter().take(child_limit) {
            writeln!(writer, "      {dim}{child}{reset}")?;
        }
        if max_items.is_some() && children.len() > 3 {
            writeln!(
                writer,
                "      {dim}  \u{2026} (+{} more){reset}",
                children.len() - 3
            )?;
        }
    }
    if !view.scheduled.is_empty() {
        writeln!(
            writer,
            "  {bold}Scheduled ({}){reset}",
            view.scheduled.len()
        )?;
        for (idx, hit) in view.scheduled.iter().take(entry_limit).enumerate() {
            let clean_line = hide_checkbox_ref(&hit.line_text);
            writeln!(
                writer,
                "  [{}] {dim}{}{reset}  {}  {dim}#{}{reset}",
                view.entries.len() + idx + 1,
                hit.source_label,
                clean_line,
                hit.source_docid
            )?;
        }
        if max_items.is_some_and(|lim| view.scheduled.len() > lim) {
            writeln!(
                writer,
                "  {dim}  \u{2026} (+{} more scheduled \u{00b7} /today){reset}",
                view.scheduled.len() - entry_limit
            )?;
        }
    }
    Ok(())
}

fn open_url_in_browser(url: &str) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd").args(["/C", "start", "", url]).spawn()?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(url).spawn()?;
        Ok(())
    }
}

#[cfg(any(unix, windows))]
fn load_history_file(path: &Path) -> Vec<String> {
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
fn rewrite_history_file(path: &Path, entries: &[String]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut body = String::new();
    for entry in entries {
        body.push_str(&escape_history_line(entry));
        body.push('\n');
    }
    fs::write(path, body)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_edit_supports_current_page_prefill_and_inline_replace() {
        assert_eq!(ReplCommand::parse("/edit"), ReplCommand::EditCurrent);
        assert_eq!(
            ReplCommand::parse("/edit michael"),
            ReplCommand::EditPage("michael".into())
        );
        assert_eq!(
            ReplCommand::parse("/edit Michael Simpson"),
            ReplCommand::EditPage("Michael Simpson".into())
        );
        assert_eq!(
            ReplCommand::parse("/edit @Michael"),
            ReplCommand::EditPage("@Michael".into())
        );
        assert_eq!(
            ReplCommand::parse("/edit #project"),
            ReplCommand::EditPage("#project".into())
        );
        assert_eq!(
            ReplCommand::parse("/edit #b2dbb1"),
            ReplCommand::EditPrefill("#b2dbb1".into())
        );
        assert_eq!(
            ReplCommand::parse("/edit 1"),
            ReplCommand::EditPrefill("1".into())
        );
        assert_eq!(
            ReplCommand::parse("/edit #b2dbb1 updated"),
            ReplCommand::Edit {
                docid: "#b2dbb1".into(),
                body: "updated".into()
            }
        );
        assert_eq!(
            ReplCommand::parse("/edit 1 updated"),
            ReplCommand::Edit {
                docid: "1".into(),
                body: "updated".into()
            }
        );
        assert_eq!(
            ReplCommand::parse("/edit facade"),
            ReplCommand::EditPage("facade".into())
        );
        assert_eq!(
            ReplCommand::parse("/edit decade"),
            ReplCommand::EditPage("decade".into())
        );
        assert_eq!(
            ReplCommand::parse("/edit #facade"),
            ReplCommand::EditPrefill("#facade".into())
        );
        assert_eq!(
            refine_edit_command(ReplCommand::parse("/edit facade"), &["facade".to_string()]),
            ReplCommand::EditPrefill("facade".into())
        );
        assert_eq!(
            refine_edit_command(ReplCommand::parse("/edit decade"), &[]),
            ReplCommand::EditPage("decade".into())
        );
        assert_eq!(
            ReplCommand::parse("/search"),
            ReplCommand::SearchInteractive
        );
        assert_eq!(ReplCommand::parse("/clear"), ReplCommand::Clear);
        assert_eq!(ReplCommand::parse("/unzoom"), ReplCommand::Unzoom);
        assert_eq!(
            ReplCommand::parse("/bogus"),
            ReplCommand::Unknown("/bogus".into())
        );
    }

    #[cfg(unix)]
    #[test]
    fn editing_virtual_page_materializes_opens_editor_and_reindexes() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("home");
        let script = dir.path().join("fake-editor.sh");
        fs::write(
            &script,
            "#!/bin/sh\necho 'Edited page notes for Michael' >> \"$1\"\n",
        )
        .unwrap();
        let mut perms = fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script, perms).unwrap();

        let eng = Blink::with_home(root.clone());
        eng.capture("Follow up on approval @Michael").unwrap();
        let view = eng.open_node("michael").unwrap();
        assert!(view.node.path.is_none());

        let mut state = ReplState::new("2026-12-04".into());
        state.focus = ReplFocus::Node {
            title: view.node.title.clone(),
            path: view.node.path.clone(),
            backlinks: view.linked.len(),
            unlinked: view.unlinked.len(),
        };

        let mut out = Vec::new();
        let mut engine_opt = Some(eng);
        let mut init_opt: Option<fn() -> Blink> = None;

        edit_target_in_editor_with(
            &mut out,
            &mut state,
            &mut engine_opt,
            &mut init_opt,
            None,
            false,
            script.to_str().unwrap(),
        )
        .unwrap();

        let rendered = String::from_utf8(out).unwrap();
        assert!(rendered.contains("Michael"), "output:\n{rendered}");
        assert!(
            rendered.contains("Edited page notes for Michael"),
            "output:\n{rendered}"
        );
        assert!(matches!(state.focus, ReplFocus::Node { path: Some(_), .. }));
    }

    #[test]
    fn echo_captured_block_strips_indented_zoom_bullet_without_double_bullet() {
        let mut out = Vec::new();
        echo_captured_block(&mut out, "9e5e4e", "  - Adding more items", None, false).unwrap();
        let rendered = String::from_utf8(out).unwrap();
        assert_eq!(rendered, "    \u{2022} Adding more items  #9e5e4e\n");

        let mut meet_out = Vec::new();
        echo_submitted_command(&mut meet_out, "Nested meeting point", Some(1), false).unwrap();
        assert_eq!(
            String::from_utf8(meet_out).unwrap(),
            "    \u{1f4dd} \u{203a} Nested meeting point\n"
        );

        let mut out_indexed = Vec::new();
        echo_captured_block(
            &mut out_indexed,
            "d35b41",
            "- 01:10 Looks like I found a bug",
            Some(8),
            false,
        )
        .unwrap();
        let rendered_indexed = String::from_utf8(out_indexed).unwrap();
        assert_eq!(
            rendered_indexed,
            "  [8] 01:10 Looks like I found a bug  #d35b41\n"
        );

        let mut out_task = Vec::new();
        echo_captured_block(
            &mut out_task,
            "abc123",
            "- [ ] Nested task ^7f63ddf820bf0744",
            None,
            false,
        )
        .unwrap();
        let rendered_task = String::from_utf8(out_task).unwrap();
        assert_eq!(rendered_task, "  \u{2022} [ ] Nested task  #abc123\n");
    }

    #[test]
    fn launch_brief_shows_newest_entries_with_true_indices_and_earlier_count() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let entries: Vec<crate::engine::SearchResult> = (1..=8)
            .map(|n| crate::engine::SearchResult {
                display: format!("Entry {n}"),
                docid: format!("docid{n}"),
                path: "2026-12-04.md".into(),
                line_start: n as u32,
                line_end: n as u32,
                score: 0.0,
                body: format!("- Entry {n}"),
            })
            .collect();
        let view = DayView {
            date,
            date_str: "2026-12-04".into(),
            path: PathBuf::from("2026-12-04.md"),
            entries,
            scheduled: Vec::new(),
        };

        let mut state = ReplState::new("Dec 4".into());
        let mut out = Vec::new();
        render_day_view(&mut out, &mut state, &view, false, Some(5)).unwrap();
        let rendered = String::from_utf8(out).unwrap();

        assert!(
            rendered.contains("\u{2191} 3 earlier today \u{00b7} /today to show all"),
            "output:\n{rendered}"
        );
        assert!(
            rendered.contains("[4] #docid4 Entry 4"),
            "output:\n{rendered}"
        );
        assert!(
            rendered.contains("[8] #docid8 Entry 8"),
            "output:\n{rendered}"
        );
        assert!(!rendered.contains("[1] #docid1"), "output:\n{rendered}");
        assert_eq!(state.last_docids.len(), 8);
        assert_eq!(state.resolve_target("8"), "docid8");
    }

    #[test]
    fn strip_capture_decoration_removes_timestamp_and_ref_cleanly() {
        assert_eq!(
            strip_capture_decoration_for_restore("- 00:44 Gamma undo source"),
            "Gamma undo source"
        );
        assert_eq!(
            strip_capture_decoration_for_restore(
                "- [ ] Buy milk ^7f63ddf820bf0744\n  - https://example.com"
            ),
            "[ ] Buy milk\n  - https://example.com"
        );
        assert_eq!(
            strip_capture_decoration_for_restore("00:44 Bare timestamped line"),
            "Bare timestamped line"
        );
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn interactive_help_fits_within_narrow_terminal_width() {
        let mut out = Vec::new();
        print_interactive_help(&mut out, false, 45).unwrap();
        let rendered = String::from_utf8(out).unwrap();
        assert!(rendered.contains("commands"));
        for line in rendered.lines() {
            assert!(
                line.chars().count() <= 45,
                "help line exceeded 45 cols ({} chars): {line}",
                line.chars().count()
            );
        }
    }

    #[test]
    fn parse_qol_commands_and_multiline_paste_guardrail() {
        assert_eq!(
            ReplCommand::parse("/usr/local/bin\nrun tomorrow"),
            ReplCommand::Capture("/usr/local/bin\nrun tomorrow".to_string())
        );
        assert_eq!(
            ReplCommand::parse("```\n/not-a-command\n```"),
            ReplCommand::Capture("```\n/not-a-command\n```".to_string())
        );
        assert_eq!(
            ReplCommand::parse("/defer 1 tomorrow"),
            ReplCommand::Defer {
                target: "1".into(),
                date_expr: "tomorrow".into(),
            }
        );
        assert_eq!(ReplCommand::parse("/template"), ReplCommand::TemplateList);
        assert_eq!(
            ReplCommand::parse("/template new standup"),
            ReplCommand::TemplateNew("standup".into())
        );
        assert_eq!(
            ReplCommand::parse("/template standup"),
            ReplCommand::TemplateUse("standup".into())
        );
        assert_eq!(
            ReplCommand::parse("/alias SER"),
            ReplCommand::Alias("SER".into())
        );
        assert_eq!(ReplCommand::parse("/back"), ReplCommand::Back);
        assert_eq!(ReplCommand::parse("/forward"), ReplCommand::Forward);
        assert_eq!(ReplCommand::parse("/redo"), ReplCommand::Redo);
        assert_eq!(ReplCommand::parse("/home"), ReplCommand::HomeShow);
        assert_eq!(
            ReplCommand::parse("/home /tmp/blink-notes"),
            ReplCommand::HomeSet("/tmp/blink-notes".into())
        );
        assert_eq!(ReplCommand::parse("/home reset"), ReplCommand::HomeReset);
        assert_eq!(ReplCommand::parse("/home --reset"), ReplCommand::HomeReset);
    }

    #[test]
    fn has_markdown_entries_detects_cold_start_daily_files() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        assert!(!has_markdown_entries(&missing));
        assert!(!has_markdown_entries(dir.path()));

        std::fs::write(dir.path().join("notes.txt"), "not markdown").unwrap();
        assert!(!has_markdown_entries(dir.path()));

        std::fs::write(dir.path().join("2026-12-03.md"), "# 2026-12-03\n").unwrap();
        assert!(has_markdown_entries(dir.path()));
    }

    #[test]
    fn repl_edit_preserves_ref_schedules_next_week_and_connects_urls_and_tasks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let input = concat!(
            "[] Review budget\n",
            "/connect #[Finance Ops]\n",
            "/edit 1 [ ] Review budget next week #[Finance Ops]\n",
            "https://example.com/spec\n",
            "/connect [[Architecture]]\n",
            "/connect #[Reading List]\n",
            "/meet Design Sync\n",
            "Kickoff notes\n",
            "/connect #arch\n",
            "/undo\n",
            "/redo\n",
            "/todo Follow up with legal next week\n",
            "/connect [[Legal]]\n",
            "/end\n",
            "/quit\n"
        );
        let mut out = Vec::new();
        run_repl_with_io(std::io::Cursor::new(input.as_bytes()), &mut out, || {
            Blink::with_home(root.clone())
        })
        .unwrap();
        let out_str = String::from_utf8(out).unwrap();
        assert!(!out_str.contains("error:"));

        let today = Local::now().date_naive();
        let next_week_iso = dates::parse_date_expr("next week", today)
            .unwrap()
            .format("%Y-%m-%d")
            .to_string();

        let eng = Blink::with_home(root);
        let day = eng.open_day(today).unwrap();
        let joined = day
            .entries
            .iter()
            .map(|e| e.body.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        // Task kept its single embedded ^ref at the very end, scheduled next week, and kept #[Finance Ops].
        let budget_line = joined
            .lines()
            .find(|l| l.contains("Review budget"))
            .expect("budget task present");
        assert!(budget_line.contains(&format!("[[{next_week_iso}]]")));
        assert!(budget_line.contains("#[Finance Ops]"));
        assert!(extract_checkbox_ref(budget_line).is_some());
        assert_eq!(budget_line.matches('^').count(), 1);

        // URL captured cleanly and connected to page + multi-word tag.
        let url_line = joined
            .lines()
            .find(|l| l.contains("https://example.com/spec"))
            .expect("url line present");
        assert!(url_line.contains("[[Architecture]] #[Reading List]"));

        // Meeting notes kept /connect, /undo+/redo, and scheduled /todo with ^ref at end.
        assert!(joined.contains("Kickoff notes #arch"));
        let meet_todo = joined
            .lines()
            .find(|l| l.contains("Follow up with legal"))
            .expect("meeting todo present");
        assert!(meet_todo.contains(&format!("[[{next_week_iso}]]")));
        assert!(meet_todo.contains("[[Legal]]"));
        assert!(extract_checkbox_ref(meet_todo).is_some());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn interactive_inline_edit_and_page_nesting_roundtrip_with_undo_redo() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let today_label = Local::now().format("%b %-d").to_string();
        let mut state = ReplState::new(today_label.clone());
        let mut composer = ComposerState::new(today_label);
        let mut engine: Option<Blink> = Some(Blink::with_home(root.clone()));
        let mut init_opt: Option<fn() -> Blink> = None;
        let mut suggestions = SuggestionCache::new();
        let mut history = HistoryLog::new();
        let mut out = Vec::new();

        // 1. Capture a task on Today, then Up-arrow edits cleanly without exposing ^ref.
        capture_into_focus(
            &mut out,
            &mut state,
            &mut engine,
            &mut init_opt,
            "[] Call Alice",
            true,
            false,
        )
        .unwrap();
        let orig_ref = state
            .last_capture
            .as_ref()
            .and_then(|lc| extract_checkbox_ref(&lc.raw_text))
            .expect("task has embedded ^ref");

        {
            let mut cb = InteractiveCallbacks {
                engine: &mut engine,
                init_opt: &mut init_opt,
                suggestions: &mut suggestions,
                history: &mut history,
            };
            open_inline_edit_last(&mut state, &mut composer, &mut cb);
        }
        assert!(composer.is_inline_editing());
        assert_eq!(composer.buffer, "[ ] Call Alice");
        assert!(!composer.buffer.contains('^'));

        // Live date detection works during inline edit; Enter saves & keeps ^ref invisibly.
        {
            let mut cb = InteractiveCallbacks {
                engine: &mut engine,
                init_opt: &mut init_opt,
                suggestions: &mut suggestions,
                history: &mut history,
            };
            for ch in " next week".chars() {
                composer.apply_key(KeyEvent::Char(ch), &mut cb);
            }
            assert!(composer.task_date.is_some());
            let ComposerOutcome::CommitEdit(edited) = composer.apply_key(KeyEvent::Enter, &mut cb)
            else {
                panic!("expected CommitEdit");
            };
            commit_inline_edit(
                &mut out,
                &mut state,
                &mut engine,
                &mut init_opt,
                &edited,
                false,
            )
            .unwrap();
        }
        let next_week_iso = dates::parse_date_expr("next week", Local::now().date_naive())
            .unwrap()
            .format("%Y-%m-%d")
            .to_string();
        assert_eq!(
            extract_checkbox_ref(&state.last_capture.as_ref().unwrap().raw_text).as_deref(),
            Some(orig_ref.as_str())
        );
        assert!(state
            .last_capture
            .as_ref()
            .unwrap()
            .raw_text
            .contains(&format!("[[{next_week_iso}]]")));

        // 2. Open/capture on [[New Page]], Tab-nest child bullet, Shift+Tab outdent, edit child + undo/redo.
        let eng = engine.take().unwrap();
        open_and_focus_node(&mut out, &mut state, &eng, "New Page", true, false).unwrap();
        engine = Some(eng);

        capture_into_focus(
            &mut out,
            &mut state,
            &mut engine,
            &mut init_opt,
            "Parent topic on page",
            true,
            false,
        )
        .unwrap();
        indent_last_target(&mut state, &mut engine, &mut init_opt, &mut composer);
        assert!(matches!(state.focus, ReplFocus::Zoom { .. }));

        capture_into_focus(
            &mut out,
            &mut state,
            &mut engine,
            &mut init_opt,
            "Child bullet",
            true,
            false,
        )
        .unwrap();
        let nested_path = state.last_capture.as_ref().unwrap().path.clone();

        // Inline edit the nested child on the page, verify file content, undo, redo.
        {
            let mut cb = InteractiveCallbacks {
                engine: &mut engine,
                init_opt: &mut init_opt,
                suggestions: &mut suggestions,
                history: &mut history,
            };
            open_inline_edit_last(&mut state, &mut composer, &mut cb);
        }
        assert_eq!(composer.buffer, "Child bullet");
        commit_inline_edit(
            &mut out,
            &mut state,
            &mut engine,
            &mut init_opt,
            "Updated child bullet",
            false,
        )
        .unwrap();

        let disk_after_edit = fs::read_to_string(&nested_path).unwrap();
        assert!(disk_after_edit.contains("Parent topic on page\n  - Updated child bullet"));

        outdent_current_focus(&mut state, &mut composer);
        assert!(matches!(state.focus, ReplFocus::Node { .. }));

        let eng_ref = engine.as_ref().unwrap();
        perform_undo(&mut state, eng_ref).unwrap();
        assert!(fs::read_to_string(&nested_path)
            .unwrap()
            .contains("Parent topic on page\n  - Child bullet"));
        perform_redo(&mut state, eng_ref).unwrap();
        assert!(fs::read_to_string(&nested_path)
            .unwrap()
            .contains("Parent topic on page\n  - Updated child bullet"));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn find_checkbox_by_ref_get_and_inline_edit_work_on_carryover_and_nested_meeting_tasks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("home");
        let eng = Blink::with_home(root);
        let today = Local::now().date_naive();
        let four_days_ago = today - chrono::Duration::days(4);

        let carryover_raw = create_checkbox_ref("- [ ] Carryover task");
        let carryover_ref = extract_checkbox_ref(&carryover_raw).unwrap();
        let carryover_short: String = carryover_ref.chars().take(6).collect();
        let carryover_prefix: String = carryover_ref.chars().take(4).collect();
        eng.capture_raw_for_date(four_days_ago, &carryover_raw)
            .unwrap();

        let nested_raw = create_checkbox_ref("- [ ] Follow up with design");
        let nested_ref = extract_checkbox_ref(&nested_raw).unwrap();
        let nested_short: String = nested_ref.chars().take(6).collect();
        let meeting_raw = format!("- \u{1f4dd} [[Design Sync]] (10:00)\n  - Notes\n    {nested_raw}");
        let meeting_rec = eng.capture_raw_for_date(today, &meeting_raw).unwrap();

        assert_eq!(
            eng.find_checkbox_by_ref(&format!("#{carryover_short}"))
                .unwrap()
                .map(|t| t.ref_id),
            Some(carryover_ref.clone())
        );
        assert_eq!(
            eng.find_checkbox_by_ref(&carryover_short)
                .unwrap()
                .map(|t| t.ref_id),
            Some(carryover_ref.clone())
        );
        assert_eq!(
            eng.find_checkbox_by_ref(&carryover_prefix)
                .unwrap()
                .map(|t| t.ref_id),
            Some(carryover_ref.clone())
        );
        assert_eq!(eng.find_checkbox_by_ref("zzzz").unwrap(), None);

        let get_bare = eng.get(&carryover_short, 0).unwrap();
        assert!(get_bare.body.contains("Carryover task"));
        let get_hash = eng.get(&format!("#{nested_short}"), 0).unwrap();
        assert!(get_hash.body.contains("Follow up with design"));

        let today_label = Local::now().format("%b %-d").to_string();
        let mut engine = Some(eng);
        let mut init_opt: Option<fn() -> Blink> = None;
        let mut state = ReplState::new(today_label.clone());
        let mut composer = ComposerState::new(today_label);
        let mut suggestions = SuggestionCache::new();
        let mut history = HistoryLog::new();
        let mut out = Vec::new();

        let cmd = resolve_edit_page_if_hex_id(
            ReplCommand::parse(&format!("/edit {carryover_short}")),
            &mut engine,
            &mut init_opt,
        );
        let ReplCommand::EditPrefill(target) = cmd else {
            panic!("expected EditPrefill, got {cmd:?}");
        };
        assert_eq!(target, carryover_short);

        {
            let eng_ref = engine.as_ref().unwrap();
            let task = eng_ref.find_checkbox_by_ref(&target).unwrap().unwrap();
            let read = eng_ref
                .substrate()
                .read(&ReadRequest::line_range(&task.path, task.line, task.line, 0))
                .unwrap();
            let mut cb = InteractiveCallbacks {
                engine: &mut engine,
                init_opt: &mut init_opt,
                suggestions: &mut suggestions,
                history: &mut history,
            };
            open_inline_edit_range_body(
                &mut state,
                &task.path,
                task.line..=task.line,
                read.body,
                format!("#{carryover_short}"),
                &mut composer,
                &mut cb,
            );
        }
        assert!(composer.is_inline_editing());
        assert_eq!(composer.buffer, "[ ] Carryover task");
        commit_inline_edit(
            &mut out,
            &mut state,
            &mut engine,
            &mut init_opt,
            "[ ] Updated carryover tomorrow",
            false,
        )
        .unwrap();

        let eng_ref = engine.as_ref().unwrap();
        let tomorrow_iso = (today + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let updated_task = eng_ref
            .find_checkbox_by_ref(&carryover_short)
            .unwrap()
            .unwrap();
        let updated_disk = fs::read_to_string(&updated_task.path).unwrap();
        assert!(updated_disk.contains(&format!(
            "Updated carryover [[{tomorrow_iso}]] ^{carryover_ref}"
        )));

        perform_undo(&mut state, eng_ref).unwrap();
        let undone_disk = fs::read_to_string(&updated_task.path).unwrap();
        assert!(undone_disk.contains(&format!("Carryover task ^{carryover_ref}")));

        {
            let task = eng_ref
                .find_checkbox_by_ref(&nested_short)
                .unwrap()
                .unwrap();
            let read = eng_ref
                .substrate()
                .read(&ReadRequest::line_range(&task.path, task.line, task.line, 0))
                .unwrap();
            let mut cb = InteractiveCallbacks {
                engine: &mut engine,
                init_opt: &mut init_opt,
                suggestions: &mut suggestions,
                history: &mut history,
            };
            open_inline_edit_range_body(
                &mut state,
                &task.path,
                task.line..=task.line,
                read.body,
                format!("#{nested_short}"),
                &mut composer,
                &mut cb,
            );
        }
        commit_inline_edit(
            &mut out,
            &mut state,
            &mut engine,
            &mut init_opt,
            "[ ] Synced design review",
            false,
        )
        .unwrap();

        let today_disk = fs::read_to_string(&meeting_rec.filepath).unwrap();
        assert!(today_disk.contains("- \u{1f4dd} [[Design Sync]] (10:00)\n  - Notes\n"));
        assert!(today_disk.contains(&format!("    - [ ] Synced design review ^{nested_ref}")));
    }
}
