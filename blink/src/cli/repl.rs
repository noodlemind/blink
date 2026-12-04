use std::fs;
#[cfg(unix)]
use std::fs::OpenOptions;
use std::io::{self, BufRead, Write};
#[cfg(unix)]
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Command;

use blink_core::markdown::{
    extract_title, file_date, parse_entries, parse_frontmatter, unwrap_node_target,
};
use blink_core::paths::{
    clear_configured_home, resolve_blink_home_info, write_configured_home, HomeSource,
};
use blink_core::{Mutation, ReadPort, ReadRequest};
use chrono::{Local, NaiveDate};

use crate::adapters::checkbox::{create_checkbox_ref, hide_checkbox_ref, normalize_checkbox_capture};
use crate::adapters::dates;
use crate::adapters::graph::{DayView, NodeKind, NodeView, UnlinkedHit};
#[cfg(unix)]
use crate::adapters::graph::NodeSummary;
#[cfg(unix)]
use crate::adapters::paths::AppPaths;
use crate::adapters::session::{self, SessionContext};
use crate::adapters::templates;
use crate::engine::{
    apply_session_line, Blink, CheckboxListOptions, RecallOptions, SessionAction,
};

use super::composer::ComposerMode;
#[cfg(unix)]
use super::composer::{
    ComposerCallbacks, ComposerOutcome, ComposerState, FrameRenderer, KeyEvent, SearchItemKind,
    SearchPopupItem, TodoSuggestion, SLASH_COMMANDS,
};
use super::ext;

const PROMPT_STR: &str = "\u{203a} ";
const MEET_PROMPT_STR: &str = "\u{1f4dd} \u{203a} ";
#[cfg(unix)]
const MAX_HISTORY_LINES: usize = 500;

#[derive(Debug, PartialEq, Eq)]
pub enum ReplCommand {
    Noop,
    Quit,
    Help,
    Omnibar(String),
    Capture(String),
    Search(String),
    Links(String),
    OpenUrl(String),
    Get { target: String, context: u32 },
    Recent { days: u32 },
    Today,
    Day(String),
    OpenNode(String),
    Zoom(Option<String>),
    CreateNote(String),
    Promote { docid: String, title: Option<String> },
    LinkUnlinked(String),
    Backlinks(String),
    Nodes(String),
    EditCurrent,
    EditPage(String),
    EditPrefill(String),
    Edit { docid: String, body: String },
    Delete { docid: String },
    Defer { target: String, date_expr: String },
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
    Meet { title: String },
    Reindex,
    Recover,
    HomeShow,
    HomeSet(String),
    HomeReset,
    Ext { name: String, args: Vec<String> },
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
                    Self::Usage("usage: /connect <u1|1>".into())
                } else {
                    Self::LinkUnlinked(rest.to_string())
                }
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
                    Self::Usage(format!("usage: {cmd} <query>"))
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
                        Err(_) => return Self::Usage(format!("usage: /recent [days] (invalid: {rest})")),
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
                    if is_edit_docid_token(first) {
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
                let title = if rest.is_empty() {
                    "Session".to_string()
                } else {
                    rest.to_string()
                };
                Self::Meet { title }
            }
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

fn is_edit_docid_token(tok: &str) -> bool {
    if tok.parse::<usize>().is_ok_and(|n| n >= 1) {
        return true;
    }
    if let Some(hex) = tok.strip_prefix('#') {
        return (4..=16).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    (6..=16).contains(&tok.len()) && tok.chars().all(|c| c.is_ascii_hexdigit())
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
enum ReplFocus {
    Today,
    Day {
        date: NaiveDate,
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NavLocation {
    Today,
    Day(NaiveDate),
    Zoom { path: PathBuf, parent_line: u32 },
    Node(String),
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
    undo_stack: Vec<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
    nav_back: Vec<NavLocation>,
    nav_forward: Vec<NavLocation>,
    meeting: Option<SessionContext>,
}

impl ReplState {
    fn new(today_date: String) -> Self {
        Self {
            today_date,
            focus: ReplFocus::Today,
            last_docids: Vec::new(),
            last_todos: Vec::new(),
            last_unlinked: Vec::new(),
            last_urls: Vec::new(),
            current_node_title: None,
            last_captured: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            nav_back: Vec::new(),
            nav_forward: Vec::new(),
            meeting: None,
        }
    }

    fn current_nav(&self) -> NavLocation {
        match &self.focus {
            ReplFocus::Today => NavLocation::Today,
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

    fn resolve_target(&self, raw: &str) -> String {
        if let Some(stripped) = raw.strip_prefix('#') {
            return stripped.to_string();
        }
        if let Ok(idx) = raw.parse::<usize>() {
            if idx >= 1 {
                if let Some(docid) = self.last_docids.get(idx - 1) {
                    return docid.clone();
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
        if let Some(ctx) = self.meeting.as_ref() {
            return ComposerMode::Meeting {
                title: ctx.title.clone(),
            };
        }
        match &self.focus {
            ReplFocus::Today => ComposerMode::Today {
                date: self.today_date.clone(),
            },
            ReplFocus::Day { date, label } => ComposerMode::Day {
                iso_date: date.format("%Y-%m-%d").to_string(),
                label: label.clone(),
            },
            ReplFocus::Zoom {
                date_label,
                path,
                parent_line,
                parent_preview,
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
    #[cfg(unix)]
    if io::stdin().is_terminal() && io::stdout().is_terminal() {
        return run_interactive_repl(home_override, init_engine);
    }
    #[cfg(not(unix))]
    let _ = home_override;

    let stdin = io::stdin();
    let stdout = io::stdout();
    run_repl_with_io(stdin.lock(), stdout.lock(), init_engine)
}

#[cfg(unix)]
struct InteractiveCallbacks<'a, F> {
    engine: &'a mut Option<Blink>,
    init_opt: &'a mut Option<F>,
}

#[cfg(unix)]
impl<F> ComposerCallbacks for InteractiveCallbacks<'_, F>
where
    F: FnOnce() -> Blink,
{
    fn load_history(&mut self) -> Vec<String> {
        let eng = get_or_init(self.engine, self.init_opt);
        load_history_file(&eng.paths().state().join("history"))
    }

    fn live_search(&mut self, query: &str) -> Vec<SearchPopupItem> {
        let eng = get_or_init(self.engine, self.init_opt);
        let node_query = crate::engine::is_single_tag_query(query)
            .or_else(|| crate::engine::is_single_mention_query(query))
            .unwrap_or(query);
        let mut items = Vec::new();
        if let Ok(nodes) = eng.list_nodes(node_query, 3) {
            let nq_lower = node_query.trim().to_ascii_lowercase();
            for n in nodes {
                let kind_label = match n.kind {
                    NodeKind::Zettel => "zettel",
                    NodeKind::Daily => "daily",
                    NodeKind::Virtual => "page",
                };
                let aka_suffix = if !nq_lower.is_empty()
                    && !n.title.to_ascii_lowercase().contains(&nq_lower)
                {
                    n.aliases
                        .iter()
                        .find(|a| a.to_ascii_lowercase().contains(&nq_lower))
                        .map(|a| format!(" \u{00b7} aka {a}"))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                items.push(SearchPopupItem {
                    kind: SearchItemKind::Node,
                    docid: String::new(),
                    title: n.title,
                    label: format!("{kind_label}{aka_suffix} · {} backlinks", n.backlink_count),
                    preview: String::new(),
                });
            }
        }
        if let Ok(results) = eng.recall(
            query,
            RecallOptions {
                limit: 6,
                ..Default::default()
            },
        ) {
            for r in results {
                let label = Path::new(&r.path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let preview = r
                    .display
                    .trim_start_matches("- ")
                    .trim_start_matches("* ")
                    .to_string();
                items.push(SearchPopupItem {
                    kind: SearchItemKind::Block,
                    docid: r.docid,
                    title: r.display,
                    label,
                    preview,
                });
                if items.len() >= 6 {
                    break;
                }
            }
        }
        items.truncate(6);
        items
    }

    fn suggest_nodes(&mut self, query: &str) -> Vec<NodeSummary> {
        let eng = get_or_init(self.engine, self.init_opt);
        eng.list_nodes(query, 6).unwrap_or_default()
    }

    fn suggest_open_todos(&mut self, query: &str) -> Vec<TodoSuggestion> {
        let eng = get_or_init(self.engine, self.init_opt);
        let items = eng
            .list_open_checkboxes(CheckboxListOptions::default())
            .unwrap_or_default();
        let needle = query.trim().to_ascii_lowercase();
        let words: Vec<&str> = needle.split_whitespace().collect();
        items
            .into_iter()
            .filter(|item| {
                if words.is_empty() {
                    return true;
                }
                let lower = item.text.to_ascii_lowercase();
                words.iter().all(|w| lower.contains(w))
            })
            .take(20)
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
            .collect()
    }
}

#[cfg(unix)]
fn run_interactive_repl<F>(
    home_override: Option<PathBuf>,
    init_engine: F,
) -> Result<(), Box<dyn std::error::Error>>
where
    F: FnOnce() -> Blink,
{
    use super::composer::unix_tty::{has_pending_input, read_key_event, term_width, RawTerminal};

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
    let index_file = probe_paths.index_db();
    if today_file.exists()
        || index_file.exists()
        || has_markdown_entries(&probe_paths.active_notebook)
    {
        let eng = get_or_init(&mut engine, &mut init_opt);
        if let Ok(view) = eng.open_day(today) {
            if !view.entries.is_empty() || !view.scheduled.is_empty() {
                let _ = render_day_view(&mut stdout, &mut state, &view, use_color, Some(5));
            }
        }
        if let Ok(rollover) = eng.list_rollover_checkboxes(today) {
            if !rollover.is_empty() {
                let _ = render_rollover_summary(&mut stdout, &mut state, &rollover, today, use_color);
            }
        }
    }

    // Critical path: render the Studio Hairline immediately with zero disk I/O on clean launch.
    renderer.render(&mut stdout, &composer, term_width())?;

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
            KeyEvent::Char(first_ch) if has_pending_input() => {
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
                    KeyEvent::Paste(burst)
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
            };
            composer.apply_key(key, &mut cb)
        };

        match outcome {
            ComposerOutcome::Continue => {
                if pending_key.is_none() && !has_pending_input() {
                    renderer.render(&mut stdout, &composer, term_width())?;
                }
            }
            ComposerOutcome::RedrawFull => {
                renderer.clear(&mut stdout)?;
                write!(stdout, "\x1b[2J\x1b[H")?;
                renderer.render(&mut stdout, &composer, term_width())?;
            }
            ComposerOutcome::Exit => {
                renderer.clear(&mut stdout)?;
                break;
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
                        execute_normal_command(
                            &mut stdout,
                            &mut state,
                            &mut engine,
                            &mut init_opt,
                            ReplCommand::Get {
                                target: format!("#{}", item.docid),
                                context: 0,
                            },
                            true,
                            use_color,
                        )?;
                    }
                }
                composer.set_mode(state.to_composer_mode());
                renderer.render(&mut stdout, &composer, term_width())?;
            }
            ComposerOutcome::EditSearchHit(item) => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                if let Ok(res) = eng.get(&item.docid, 0) {
                    let single_line = res.body.lines().next().unwrap_or(&res.body);
                    let cleaned = single_line.trim_start_matches("- ").trim();
                    composer.set_draft(format!("/edit #{} {}", res.docid, cleaned));
                }
                renderer.render(&mut stdout, &composer, term_width())?;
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
                composer.set_mode(state.to_composer_mode());
                renderer.render(&mut stdout, &composer, term_width())?;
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
                renderer.render(&mut stdout, &composer, term_width())?;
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
                composer.set_mode(state.to_composer_mode());
                renderer.render(&mut stdout, &composer, term_width())?;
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
                composer.set_mode(state.to_composer_mode());
                renderer.render(&mut stdout, &composer, term_width())?;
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
                    let _ = append_history_if_new(&eng.paths().state().join("history"), &text);
                }
                write!(stdout, "\x1b]133;D\x07")?;
                if composer.done_items.is_empty() {
                    composer.set_mode(state.to_composer_mode());
                }
                renderer.render(&mut stdout, &composer, term_width())?;
            }
            ComposerOutcome::Submit(line) => {
                renderer.clear(&mut stdout)?;
                write!(stdout, "\x1b]133;C\x07")?;

                let in_meeting = state.meeting.is_some();
                let should_quit = if in_meeting {
                    if !line.trim().is_empty() {
                        echo_submitted_command(&mut stdout, &line, true, use_color)?;
                    }
                    execute_meeting_line(&mut stdout, &mut state, &mut engine, &mut init_opt, &line)?
                } else {
                    let parsed = ReplCommand::parse(&line);
                    if !matches!(parsed, ReplCommand::Noop | ReplCommand::Quit) {
                        composer.push_history(&line);
                        if let Some(eng) = engine.as_ref() {
                            let _ = append_history_file(&eng.paths().state().join("history"), &line);
                        }
                    }
                    if !matches!(
                        parsed,
                        ReplCommand::Noop
                            | ReplCommand::Capture(_)
                            | ReplCommand::Omnibar(_)
                            | ReplCommand::Quit
                    ) && !line.trim().is_empty()
                    {
                        echo_submitted_command(&mut stdout, &line, false, use_color)?;
                    }
                    match parsed {
                        ReplCommand::Help => {
                            print_interactive_help(&mut stdout, use_color, term_width())?;
                            false
                        }
                        ReplCommand::Ext { ref name, ref args } => {
                            raw_tty.suspend();
                            let res = ext::run_external(name, args);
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
                            false
                        }
                        ReplCommand::EditPrefill(ref target) => {
                            let resolved = state.resolve_target(target);
                            let eng = get_or_init(&mut engine, &mut init_opt);
                            match eng.get(&resolved, 0) {
                                Ok(res) => {
                                    let single_line =
                                        res.body.lines().next().unwrap_or(&res.body);
                                    let cleaned = single_line
                                        .trim_start_matches("- ")
                                        .trim_start_matches("* ")
                                        .trim();
                                    composer
                                        .set_draft(format!("/edit #{} {}", res.docid, cleaned));
                                }
                                Err(err) => writeln!(stdout, "error: {err}")?,
                            }
                            false
                        }
                        ReplCommand::TodoDonePicker => {
                            let mut cb = InteractiveCallbacks {
                                engine: &mut engine,
                                init_opt: &mut init_opt,
                            };
                            if !composer.open_done_picker(&mut cb) {
                                writeln!(stdout, "no open items")?;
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
                                    writeln!(
                                        stdout,
                                        "template `{name}` not found (run /template)"
                                    )?;
                                }
                                Err(err) => writeln!(stdout, "error: {err}")?,
                            }
                            false
                        }
                        other => {
                            let quit = execute_normal_command(
                                &mut stdout,
                                &mut state,
                                &mut engine,
                                &mut init_opt,
                                other,
                                true,
                                use_color,
                            )?;
                            if !quit && !line.trim().is_empty() {
                                if let Some(eng) = engine.as_ref() {
                                    let _ = append_history_if_new(
                                        &eng.paths().state().join("history"),
                                        &line,
                                    );
                                }
                            }
                            quit
                        }
                    }
                };

                if should_quit {
                    break;
                }

                write!(stdout, "\x1b]133;D\x07")?;
                if composer.done_items.is_empty() {
                    composer.set_mode(state.to_composer_mode());
                }
                renderer.render(&mut stdout, &composer, term_width())?;
            }
        }
    }

    Ok(())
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

        let should_quit = if state.meeting.is_some() {
            execute_meeting_line(&mut writer, &mut state, &mut engine, &mut init_opt, &line)?
        } else {
            let cmd = ReplCommand::parse(&line);
            execute_normal_command(
                &mut writer,
                &mut state,
                &mut engine,
                &mut init_opt,
                cmd,
                false,
                false,
            )?
        };

        if should_quit {
            break;
        }

        let prompt = if state.meeting.is_some() {
            MEET_PROMPT_STR
        } else {
            PROMPT_STR
        };
        write!(writer, "{prompt}")?;
        writer.flush()?;
    }

    Ok(())
}

fn execute_meeting_line<W, F>(
    writer: &mut W,
    state: &mut ReplState,
    engine: &mut Option<Blink>,
    init_opt: &mut Option<F>,
    line: &str,
) -> Result<bool, Box<dyn std::error::Error>>
where
    W: Write,
    F: FnOnce() -> Blink,
{
    let ctx = state.meeting.as_mut().expect("meeting context present");
    match apply_session_line(ctx, line) {
        SessionAction::Continue => {
            if let Err(err) = ctx.persist_recovery() {
                writeln!(writer, "error: {err}")?;
            }
        }
        SessionAction::End => {
            let finished = state.meeting.take().unwrap();
            if !finished.cancelled && !finished.buffer.is_empty() {
                let eng = get_or_init(engine, init_opt);
                if let Err(err) = eng.save_session(&finished) {
                    writeln!(writer, "error: {err}")?;
                } else {
                    let _ = finished.clear_recovery();
                    writeln!(writer, "\u{2713}")?;
                }
            } else {
                let _ = finished.clear_recovery();
            }
        }
        SessionAction::Cancel => {
            let cancelled = state.meeting.take().unwrap();
            let _ = cancelled.clear_recovery();
            writeln!(writer, "cancelled")?;
        }
        SessionAction::Updated(msg) => {
            if let Err(err) = ctx.persist_recovery() {
                writeln!(writer, "error: {err}")?;
            }
            writeln!(writer, "{msg}")?;
        }
        SessionAction::Message(msg) | SessionAction::Unknown(msg) => {
            writeln!(writer, "{msg}")?;
        }
    }
    Ok(false)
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
    match cmd {
        ReplCommand::Noop => {}
        ReplCommand::Quit => return Ok(true),
        ReplCommand::Help => {
            writeln!(
                writer,
                "capture text | //escape | ?search | /page [name] | /today | /day <date> | /recent | /search <q> | /links [q] | /zoom <#id|n> | /promote <#id|n> | /connect <u1> | /todo | /done | /edit | /rm | /undo | /meet | /quit"
            )?;
        }
        ReplCommand::Omnibar(text) => {
            if !matches!(state.focus, ReplFocus::Today) {
                capture_into_focus(writer, state, engine, init_opt, &text, interactive, use_color)?;
            } else if let Some(page) = extract_bare_wikilink(&text) {
                let page_owned = page.to_string();
                if interactive {
                    echo_submitted_command(writer, &text, false, use_color)?;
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
                            echo_submitted_command(writer, &text, false, use_color)?;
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
                let eng = get_or_init(engine, init_opt);
                match eng.recall(
                    &text,
                    RecallOptions {
                        limit: 5,
                        ..Default::default()
                    },
                ) {
                    Ok(results) if !results.is_empty() => {
                        if interactive {
                            echo_submitted_command(writer, &text, false, use_color)?;
                        }
                        print_repl_matches(writer, state, &results)?;
                    }
                    Ok(_) => {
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
            }
        }
        ReplCommand::Capture(text) => {
            capture_into_focus(writer, state, engine, init_opt, &text, interactive, use_color)?;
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
                    writeln!(writer, "zoom: {} (#{docid})", preview)?;
                    let (dim, reset) = if use_color {
                        ("\x1b[2m", "\x1b[0m")
                    } else {
                        ("", "")
                    };
                    for child in nested_child_lines(&res.body) {
                        writeln!(writer, "  {dim}{child}{reset}")?;
                    }
                    state.focus = ReplFocus::Zoom {
                        date_label,
                        path: res.path,
                        parent_line: res.line_start,
                        parent_preview: preview,
                    };
                }
                Err(err) => writeln!(writer, "error: {err}")?,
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
            let Some(canonical) = state.current_node_title.clone() else {
                writeln!(writer, "open a page first with /page <name>")?;
                return Ok(false);
            };
            let Some(hit) = state.resolve_unlinked(&target).cloned() else {
                writeln!(writer, "error: no unlinked reference `{target}` in view")?;
                return Ok(false);
            };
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
                            writeln!(writer, "  \u{2022} {}  {dim}{}{reset}", item.name, item.preview)?;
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
                    let new_body = if !body.contains('\n')
                        && !eng.substrate().paths().is_note_file(&current.path)
                    {
                        let children: Vec<&str> = current.body.lines().skip(1).collect();
                        if children.is_empty() {
                            body
                        } else {
                            format!("{body}\n{}", children.join("\n"))
                        }
                    } else {
                        body
                    };
                    let old_docid = current.docid.unwrap_or(resolved);
                    let expected_before = current.body.clone();
                    match eng.mutate(&Mutation::ReplaceEntry {
                        docid: old_docid.clone(),
                        expected_body: current.body,
                        new_body,
                    }) {
                        Ok(receipt) => {
                            if let Some(new_id) = receipt.new_docid.as_deref() {
                                for slot in &mut state.last_docids {
                                    if *slot == old_docid {
                                        *slot = new_id.to_string();
                                    }
                                }
                                state.record_undo(UndoEntry::ReplaceBlock {
                                    new_docid: new_id.to_string(),
                                    before_body: expected_before,
                                });
                            }
                            let id_str = receipt.new_docid.as_deref().unwrap_or("");
                            writeln!(writer, "\u{2713} updated #{id_str}")?;
                        }
                        Err(err) => writeln!(writer, "error: {err}")?,
                    }
                }
                Err(err) => writeln!(writer, "error: {err}")?,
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
                Err(err) => writeln!(writer, "error: {err}")?,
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
            let eng = get_or_init(engine, init_opt);
            let today = Local::now().date_naive();
            let effective = if interactive {
                text
            } else {
                dates::apply_task_scheduling(&text, today)
            };
            let checkbox = normalize_checkbox_capture(&effective)
                .unwrap_or_else(|| format!("- [ ] {effective}"));
            let checkbox = create_checkbox_ref(&checkbox);
            match eng.capture_raw(&checkbox) {
                Ok(note) => {
                    state.last_captured = Some((note.docid.clone(), note.note_text.clone()));
                    state.record_undo(UndoEntry::Capture {
                        docid: note.docid.clone(),
                        body: note.note_text.clone(),
                        target_date: file_date(&note.filepath),
                    });
                    let entry_idx = if matches!(state.focus, ReplFocus::Today | ReplFocus::Day { .. })
                    {
                        state.last_docids.push(note.docid.clone());
                        Some(state.last_docids.len())
                    } else {
                        None
                    };
                    if interactive {
                        echo_captured_block(
                            writer,
                            &note.docid,
                            &note.note_text,
                            entry_idx,
                            use_color,
                        )?;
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
        ReplCommand::Meet { title } => {
            let eng = get_or_init(engine, init_opt);
            match eng.begin_session(title.clone()) {
                Ok(ctx) => {
                    state.meeting = Some(ctx);
                    writeln!(writer, "session: {title} · /end to save · /cancel to discard")?;
                }
                Err(err) => writeln!(writer, "error: {err}")?,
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
            if let Err(err) = ext::run_external(&name, &args) {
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

fn reset_session_view_state(state: &mut ReplState) {
    state.focus = ReplFocus::Today;
    state.current_node_title = None;
    state.last_docids.clear();
    state.last_todos.clear();
    state.last_unlinked.clear();
    state.last_captured = None;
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

    let is_daily_top_level = matches!(state.focus, ReplFocus::Today | ReplFocus::Day { .. });

    let res = match &mut state.focus {
        ReplFocus::Today => {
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
            eng.capture_under(path, *parent_line, &payload)
        }
        ReplFocus::Node { title, path, .. } => {
            let is_checkbox = normalized_cb.is_some();
            let payload = if let Some(normalized) = normalized_cb {
                create_checkbox_ref(&normalized)
            } else {
                text.to_string()
            };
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
            state.last_captured = Some((note.docid.clone(), note.note_text.clone()));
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
                echo_captured_block(writer, &note.docid, &note.note_text, entry_idx, use_color)?;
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
        writeln!(writer, "  {dim}aka: {}{reset}", view.node.aliases.join(", "))?;
    }
    if let Some(body) = &view.body {
        for line in body.lines().take(12) {
            writeln!(writer, "  {line}")?;
        }
    }

    writeln!(writer, "  {bold}Linked References ({}){reset}", view.linked.len())?;
    if view.linked.is_empty() {
        writeln!(writer, "  {dim}(none){reset}")?;
    } else {
        for hit in &view.linked {
            writeln!(
                writer,
                "  \u{2022} {dim}{}{reset}  {}  {dim}#{}{reset}",
                hit.source_label, hit.line_text, hit.source_docid
            )?;
            if !hit.parent_text.is_empty() {
                writeln!(writer, "    {dim}\u{21b3} under: {}{reset}", hit.parent_text)?;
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
    let _ = eng.reindex();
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
    let _ = eng.reindex();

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
    edit_target_in_editor_with(writer, state, engine, init_opt, target, use_color, &editor_cmd)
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
        ReplFocus::Today => edit_day_in_editor(writer, state, eng, today, today, use_color, editor_cmd),
        ReplFocus::Day { date, .. } => {
            edit_day_in_editor(writer, state, eng, date, today, use_color, editor_cmd)
        }
        ReplFocus::Zoom { path, .. } => {
            let status = spawn_editor_with(&path, editor_cmd)?;
            if !status.success() {
                return Err("editor exited with error".into());
            }
            let _ = eng.reindex();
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

#[cfg(unix)]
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
        if eng.substrate().read(&ReadRequest::docid(last_id, 0)).is_ok() {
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
    if let Some(first) = lines.next() {
        let no_ref = hide_checkbox_ref(first);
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
                "  {green}\u{2022}{reset} {clean}  {dim}#{docid}{reset}"
            )?;
        }
    }
    for child in lines {
        writeln!(writer, "    {dim}{child}{reset}")?;
    }
    Ok(())
}

fn get_or_init<'a, F>(engine: &'a mut Option<Blink>, init_opt: &mut Option<F>) -> &'a Blink
where
    F: FnOnce() -> Blink,
{
    engine.get_or_insert_with(|| {
        let init = init_opt.take().expect("engine initializer consumed once");
        init()
    })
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

#[cfg(unix)]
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
        "  {yellow}Carryover ({}){reset}  {dim}/todo \u{00b7} /defer 1 today{reset}",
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
        writeln!(writer, "    {dim}\u{2026} (+{} more){reset}", items.len() - 3)?;
    }
    Ok(())
}

#[cfg(any(unix, test))]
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
            if state
                .last_captured
                .as_ref()
                .is_some_and(|(id, _)| id == &docid)
            {
                state.last_captured = None;
            }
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
            eng.refresh_paths(std::slice::from_ref(&path));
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
        UndoEntry::ReplaceBlock {
            new_docid,
            before_body,
        } => {
            let current = eng.substrate().read(&ReadRequest::docid(&new_docid, 0))?;
            let receipt = eng.mutate(&Mutation::ReplaceEntry {
                docid: new_docid.clone(),
                expected_body: current.body.clone(),
                new_body: before_body,
            })?;
            let restored_docid = receipt.new_docid.unwrap_or_else(|| new_docid.clone());
            for slot in &mut state.last_docids {
                if *slot == new_docid {
                    *slot = restored_docid.clone();
                }
            }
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
            eng.refresh_paths(std::slice::from_ref(&path));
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
        UndoEntry::ReplaceBlock {
            new_docid,
            before_body,
        } => {
            let current = eng.substrate().read(&ReadRequest::docid(&new_docid, 0))?;
            let receipt = eng.mutate(&Mutation::ReplaceEntry {
                docid: new_docid.clone(),
                expected_body: current.body.clone(),
                new_body: before_body,
            })?;
            let redone_id = receipt.new_docid.unwrap_or_else(|| new_docid.clone());
            for slot in &mut state.last_docids {
                if *slot == new_docid {
                    *slot = redone_id.clone();
                }
            }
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
            state.undo_stack.push(UndoEntry::DeleteBlock {
                docid,
                body,
                target_date,
            });
            Ok(Some("\u{2713} redone delete".into()))
        }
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
        NavLocation::Day(d) => focus_and_render_day(writer, state, eng, *d, today, use_color),
        NavLocation::Node(title) => open_and_focus_node(writer, state, eng, title, false, use_color),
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
        let n = tok.parse::<usize>().ok()?;
        if n == 0 || n > max_len {
            return None;
        }
        if !indices.contains(&n) {
            indices.push(n);
        }
    }
    Some(indices)
}

fn strip_capture_decoration_for_restore(body: &str) -> String {
    let mut lines = body.lines();
    let Some(first) = lines.next() else {
        return String::new();
    };
    let no_ref = hide_checkbox_ref(first);
    let mut clean = no_ref.trim_start();
    clean = clean
        .strip_prefix("- ")
        .or_else(|| clean.strip_prefix("* "))
        .unwrap_or(clean);
    let b = clean.as_bytes();
    if b.len() >= 6
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[2] == b':'
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
        && b[5] == b' '
    {
        clean = &clean[6..];
    }
    let mut out = clean.to_string();
    for rest in lines {
        out.push('\n');
        out.push_str(rest);
    }
    out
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
    in_meeting: bool,
    use_color: bool,
) -> io::Result<()> {
    let prefix = if in_meeting {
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
        writeln!(writer, "  {dim}{prefix}{first}{reset}")?;
    }
    for rest in lines {
        writeln!(writer, "    {dim}{rest}{reset}")?;
    }
    Ok(())
}

#[cfg(unix)]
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

#[cfg(unix)]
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

#[cfg(unix)]
fn print_interactive_help<W: Write>(writer: &mut W, use_color: bool, width: usize) -> io::Result<()> {
    let max_w = width.max(20);
    let (dim, bold, reset) = if use_color {
        ("\x1b[2m", "\x1b[1m", "\x1b[0m")
    } else {
        ("", "", "")
    };
    writeln!(writer, "{bold}commands{reset}")?;
    for spec in SLASH_COMMANDS {
        let left = if spec.usage.is_empty() {
            spec.name.to_string()
        } else {
            format!("{} {}", spec.name, spec.usage)
        };
        write_help_entry(writer, &left, spec.description, max_w, dim, reset)?;
    }
    for (left, desc) in [
        ("?<query>", "live incremental search (or Ctrl+R)"),
        ("[[<page>", "live [[page]] autocomplete"),
        ("#<tag>", "live #tag autocomplete"),
        ("@<person>", "live @person autocomplete"),
        ("++ <text>", "force capture without recall (or Ctrl+S)"),
        ("Ctrl+G", "edit draft or focused note in $EDITOR"),
        ("Esc Esc", "undo last capture back into editor"),
    ] {
        write_help_entry(writer, left, desc, max_w, dim, reset)?;
    }

    let more_parts = [
        "/connect", "/get", "/go <n>", "/note", "/reindex", "/recover", "/ext",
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
    state.current_node_title = None;
    state.last_unlinked.clear();
    let view = eng.open_day(date)?;
    render_day_view(writer, state, &view, use_color, None)?;
    if date == today {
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
        for hit in view.scheduled.iter().take(entry_limit) {
            writeln!(
                writer,
                "  \u{2022} {dim}{}{reset}  {}  {dim}#{}{reset}",
                hit.source_label, hit.line_text, hit.source_docid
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

#[cfg(unix)]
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
    }
    entries
}

#[cfg(unix)]
fn append_history_file(path: &Path, entry: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let encoded = escape_history_line(entry.trim());
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{encoded}")?;
    Ok(())
}

#[cfg(unix)]
fn append_history_if_new(path: &Path, entry: &str) -> io::Result<()> {
    let encoded = escape_history_line(entry.trim());
    if let Ok(raw) = fs::read_to_string(path) {
        if raw.lines().last().is_some_and(|last| last == encoded) {
            return Ok(());
        }
    }
    append_history_file(path, entry)
}

#[cfg(unix)]
fn escape_history_line(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}

#[cfg(unix)]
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
        assert!(matches!(ReplCommand::parse("/search"), ReplCommand::Usage(_)));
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
        fs::write(&script, "#!/bin/sh\necho 'Edited page notes for Michael' >> \"$1\"\n").unwrap();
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
        assert!(matches!(
            state.focus,
            ReplFocus::Node { path: Some(_), .. }
        ));
    }

    #[test]
    fn echo_captured_block_strips_indented_zoom_bullet_without_double_bullet() {
        let mut out = Vec::new();
        echo_captured_block(&mut out, "9e5e4e", "  - Adding more items", None, false).unwrap();
        let rendered = String::from_utf8(out).unwrap();
        assert_eq!(rendered, "  \u{2022} Adding more items  #9e5e4e\n");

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
        assert!(rendered.contains("[4] #docid4 Entry 4"), "output:\n{rendered}");
        assert!(rendered.contains("[8] #docid8 Entry 8"), "output:\n{rendered}");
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
            strip_capture_decoration_for_restore("- [ ] Buy milk ^7f63ddf820bf0744\n  - https://example.com"),
            "[ ] Buy milk\n  - https://example.com"
        );
        assert_eq!(
            strip_capture_decoration_for_restore("00:44 Bare timestamped line"),
            "Bare timestamped line"
        );
    }

    #[cfg(unix)]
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
}
