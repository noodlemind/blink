use std::io::{self, BufRead, Write};

use blink_core::{Mutation, ReadPort, ReadRequest};

use crate::adapters::checkbox::{create_checkbox_ref, normalize_checkbox_capture};
use crate::adapters::session::{self, SessionContext};
use crate::engine::{apply_session_line, Blink, CheckboxListOptions, RecallOptions, SessionAction};

use super::ext;

const PROMPT_STR: &str = "\u{203a} ";
const MEET_PROMPT_STR: &str = "\u{1f4dd} \u{203a} ";

#[derive(Debug, PartialEq, Eq)]
pub enum ReplCommand {
    Noop,
    Quit,
    Help,
    Capture(String),
    Search(String),
    Get { target: String, context: u32 },
    Recent { days: u32 },
    Edit { docid: String, body: String },
    Delete { docid: String },
    TodoList,
    TodoAdd(String),
    TodoDone(String),
    Meet { title: String },
    Reindex,
    Recover,
    Ext { name: String, args: Vec<String> },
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

        if !trimmed.starts_with('/') {
            return Self::Capture(trimmed.to_string());
        }

        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();

        match cmd {
            "/quit" | "/q" | "/exit" => Self::Quit,
            "/help" | "/?" => Self::Help,
            "/capture" | "/c" => {
                if rest.is_empty() {
                    Self::Unknown(format!("{cmd} requires text"))
                } else {
                    Self::Capture(rest.to_string())
                }
            }
            "/search" | "/find" | "/s" => {
                if rest.is_empty() {
                    Self::Unknown(format!("{cmd} requires a query"))
                } else {
                    Self::Search(rest.to_string())
                }
            }
            "/get" => parse_get(rest),
            "/today" => Self::Recent { days: 1 },
            "/recent" => {
                let days = if rest.is_empty() {
                    7
                } else {
                    match rest.parse::<u32>() {
                        Ok(d) => d,
                        Err(_) => return Self::Unknown(format!("invalid days: {rest}")),
                    }
                };
                Self::Recent { days }
            }
            "/edit" => {
                let mut ep = rest.splitn(2, char::is_whitespace);
                let docid = ep.next().unwrap_or("").trim();
                let body = ep.next().unwrap_or("").trim();
                if docid.is_empty() || body.is_empty() {
                    Self::Unknown("usage: /edit #docid <new text>".into())
                } else {
                    Self::Edit {
                        docid: docid.to_string(),
                        body: body.to_string(),
                    }
                }
            }
            "/delete" | "/rm" => {
                if rest.is_empty() {
                    Self::Unknown("usage: /delete #docid".into())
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
                        Self::Unknown("usage: /todo done <text|#ref>".into())
                    } else {
                        Self::TodoDone(t.to_string())
                    }
                } else {
                    Self::TodoAdd(rest.to_string())
                }
            }
            "/done" => {
                if rest.is_empty() {
                    Self::Unknown("usage: /done <text|#ref>".into())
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
            "/ext" => {
                let mut ep = rest.split_whitespace();
                let Some(name) = ep.next() else {
                    return Self::Unknown("usage: /ext <name> [args...]".into());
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

fn parse_get(rest: &str) -> ReplCommand {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    let Some(target) = tokens.first() else {
        return ReplCommand::Unknown("usage: /get <#docid|index> [--context N]".into());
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

struct ReplState {
    last_docids: Vec<String>,
    meeting: Option<SessionContext>,
}

impl ReplState {
    fn new() -> Self {
        Self {
            last_docids: Vec::new(),
            meeting: None,
        }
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
}

/// Interactive REPL entrypoint that delays engine/config initialization until the first
/// engine-requiring command, so the prompt appears immediately on process start.
pub fn run_prompt_lazy<F>(init_engine: F) -> Result<(), Box<dyn std::error::Error>>
where
    F: FnOnce() -> Blink,
{
    let stdin = io::stdin();
    let stdout = io::stdout();
    run_repl_with_io(stdin.lock(), stdout.lock(), init_engine)
}

/// Testable REPL loop parameterized over reader, writer, and lazy engine initializer.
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
    let mut state = ReplState::new();

    for line in reader.lines() {
        let line = line?;

        if let Some(ctx) = state.meeting.as_mut() {
            match apply_session_line(ctx, &line) {
                SessionAction::Continue => {
                    if let Err(err) = ctx.persist_recovery() {
                        writeln!(writer, "error: {err}")?;
                    }
                }
                SessionAction::End => {
                    let finished = state.meeting.take().unwrap();
                    if !finished.cancelled && !finished.buffer.is_empty() {
                        let eng = get_or_init(&mut engine, &mut init_opt);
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
                SessionAction::Message(msg) | SessionAction::Unknown(msg) => {
                    writeln!(writer, "{msg}")?;
                }
            }
            let prompt = if state.meeting.is_some() {
                MEET_PROMPT_STR
            } else {
                PROMPT_STR
            };
            write!(writer, "{prompt}")?;
            writer.flush()?;
            continue;
        }

        match ReplCommand::parse(&line) {
            ReplCommand::Noop => {}
            ReplCommand::Quit => break,
            ReplCommand::Help => {
                writeln!(
                    writer,
                    "capture text | //escape | /search <q> | /get <#id|n> | /recent [days] | /today | /edit <#id> <text> | /delete <#id> | /todo [text] | /done <target> | /meet [title] | /reindex | /recover | /ext <name> | /quit"
                )?;
            }
            ReplCommand::Capture(text) => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                let res = if let Some(normalized) = normalize_checkbox_capture(&text) {
                    eng.capture_raw(&create_checkbox_ref(&normalized))
                } else {
                    eng.capture(&text)
                };
                match res {
                    Ok(note) => writeln!(writer, "\u{2713} #{}", note.docid)?,
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            }
            ReplCommand::Search(query) => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                match eng.recall(
                    &query,
                    RecallOptions {
                        limit: 10,
                        ..Default::default()
                    },
                ) {
                    Ok(results) => print_repl_matches(&mut writer, &mut state, &results)?,
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            }
            ReplCommand::Recent { days } => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                match eng.recent(20, days) {
                    Ok(results) => print_repl_matches(&mut writer, &mut state, &results)?,
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            }
            ReplCommand::Get { target, context } => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                let docid = state.resolve_target(&target);
                match eng.get(&docid, context) {
                    Ok(res) => writeln!(writer, "#{}:\n{}", res.docid, res.body)?,
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            }
            ReplCommand::Edit { docid, body } => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                let resolved = state.resolve_target(&docid);
                match eng.substrate().read(&ReadRequest::docid(&resolved, 0)) {
                    Ok(current) => {
                        match eng.mutate(&Mutation::ReplaceEntry {
                            docid: current.docid.unwrap_or(resolved),
                            expected_body: current.body,
                            new_body: body,
                        }) {
                            Ok(receipt) => {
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
                let eng = get_or_init(&mut engine, &mut init_opt);
                let resolved = state.resolve_target(&docid);
                match eng.substrate().read(&ReadRequest::docid(&resolved, 0)) {
                    Ok(current) => {
                        match eng.mutate(&Mutation::DeleteEntry {
                            docid: current.docid.unwrap_or(resolved),
                            expected_body: current.body,
                        }) {
                            Ok(_) => writeln!(writer, "\u{2713} deleted")?,
                            Err(err) => writeln!(writer, "error: {err}")?,
                        }
                    }
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            }
            ReplCommand::TodoList => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                match eng.list_open_checkboxes(CheckboxListOptions::default()) {
                    Ok(items) if items.is_empty() => writeln!(writer, "no open items")?,
                    Ok(items) => {
                        for item in items {
                            writeln!(writer, "#{} {}", item.ref_id, item.text)?;
                        }
                    }
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            }
            ReplCommand::TodoAdd(text) => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                let checkbox = normalize_checkbox_capture(&text)
                    .unwrap_or_else(|| format!("- [ ] {text}"));
                let checkbox = create_checkbox_ref(&checkbox);
                match eng.capture_raw(&checkbox) {
                    Ok(note) => writeln!(writer, "\u{2713} #{}", note.docid)?,
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            }
            ReplCommand::TodoDone(target) => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                match eng.complete_checkbox(&target) {
                    Ok(()) => writeln!(writer, "\u{2713}")?,
                    Err(err) => {
                        if let crate::engine::CompleteError::Ambiguous(items) = &err {
                            for item in items {
                                writeln!(writer, "#{} {}", item.ref_id, item.text)?;
                            }
                        }
                        writeln!(writer, "error: {err}")?;
                    }
                }
            }
            ReplCommand::Meet { title } => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                match eng.begin_session(title.clone()) {
                    Ok(ctx) => {
                        state.meeting = Some(ctx);
                        writeln!(writer, "session: {title} · /end to save · /cancel to discard")?;
                    }
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            }
            ReplCommand::Reindex => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                match eng.reindex() {
                    Ok(n) => writeln!(writer, "\u{2713} reindexed {n} entries")?,
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            }
            ReplCommand::Recover => {
                let eng = get_or_init(&mut engine, &mut init_opt);
                match session::recover_all(eng.paths(), eng.substrate()) {
                    Ok(n) => writeln!(writer, "\u{2713} recovered {n} sessions")?,
                    Err(err) => writeln!(writer, "error: {err}")?,
                }
            }
            ReplCommand::Ext { name, args } => {
                if let Err(err) = ext::run_external(&name, &args) {
                    writeln!(writer, "error: {err}")?;
                }
            }
            ReplCommand::Unknown(cmd) => {
                writeln!(writer, "unknown command \u{00b7} {cmd} (try /help)")?;
            }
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

fn get_or_init<'a, F>(engine: &'a mut Option<Blink>, init_opt: &mut Option<F>) -> &'a Blink
where
    F: FnOnce() -> Blink,
{
    engine.get_or_insert_with(|| {
        let init = init_opt.take().expect("engine initializer consumed once");
        init()
    })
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
    }
    Ok(())
}
