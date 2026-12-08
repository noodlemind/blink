use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use blink_core::{CapturePort, CaptureRequest};
use chrono::Local;

use crate::adapters::checkbox::{
    append_token_before_ref, convert_trailing_todo, create_checkbox_ref, ensure_checkbox_ref,
    extract_checkbox_ref, hide_checkbox_ref, normalize_checkbox_capture, reattach_checkbox_ref,
};
use crate::adapters::dates;

use super::paths::AppPaths;

#[derive(Debug, Clone)]
struct SessionSnapshot {
    buffer: Vec<String>,
    indent_level: usize,
}

#[derive(Debug)]
pub struct SessionContext {
    pub title: String,
    pub start: chrono::DateTime<Local>,
    pub buffer: Vec<String>,
    pub cancelled: bool,
    pub recovery_path: PathBuf,
    pub indent_level: usize,
    undo_stack: Vec<SessionSnapshot>,
    redo_stack: Vec<SessionSnapshot>,
}

impl SessionContext {
    pub fn new(paths: &AppPaths, title: String) -> io::Result<Self> {
        paths.ensure_dirs()?;
        let recovery_path = paths
            .recovery_dir()
            .join(format!("{}.buf", Local::now().timestamp_millis()));
        fs::write(&recovery_path, "")?;
        Ok(Self {
            title,
            start: Local::now(),
            buffer: Vec::new(),
            cancelled: false,
            recovery_path,
            indent_level: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        })
    }

    pub fn persist_recovery(&self) -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.recovery_path)?;
        for line in &self.buffer {
            writeln!(file, "{line}")?;
        }
        Ok(())
    }

    pub fn clear_recovery(&self) -> io::Result<()> {
        if self.recovery_path.exists() {
            fs::remove_file(&self.recovery_path)?;
        }
        Ok(())
    }

    fn push_undo_snapshot(&mut self) {
        if self.undo_stack.len() >= 50 {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(SessionSnapshot {
            buffer: self.buffer.clone(),
            indent_level: self.indent_level,
        });
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> Option<String> {
        let snap = self.undo_stack.pop()?;
        self.redo_stack.push(SessionSnapshot {
            buffer: self.buffer.clone(),
            indent_level: self.indent_level,
        });
        self.buffer = snap.buffer;
        self.indent_level = snap.indent_level;
        Some(match self.buffer.last() {
            Some(last) => format!("undone · {}", hide_checkbox_ref(last.trim_start())),
            None => "undone · buffer empty".into(),
        })
    }

    pub fn redo(&mut self) -> Option<String> {
        let snap = self.redo_stack.pop()?;
        self.undo_stack.push(SessionSnapshot {
            buffer: self.buffer.clone(),
            indent_level: self.indent_level,
        });
        self.buffer = snap.buffer;
        self.indent_level = snap.indent_level;
        Some(match self.buffer.last() {
            Some(last) => format!("redone · {}", hide_checkbox_ref(last.trim_start())),
            None => "redone · buffer empty".into(),
        })
    }

    pub fn last_line_indent_level(&self) -> usize {
        let Some(last) = self.buffer.last() else {
            return 0;
        };
        let first = last.split('\n').next().unwrap_or("");
        first.bytes().take_while(|b| *b == b' ').count() / 2
    }

    pub fn indent(&mut self) -> Option<usize> {
        if self.buffer.is_empty() {
            return None;
        }
        let max_indent = (self.last_line_indent_level() + 1).min(6);
        self.indent_level = (self.indent_level + 1).min(max_indent);
        Some(self.indent_level)
    }

    pub fn outdent(&mut self) -> bool {
        if self.indent_level > 0 {
            self.indent_level -= 1;
            true
        } else {
            false
        }
    }

    /// Return `(index, indent_level, clean_editable_text, existing_checkbox_ref)` for the last line.
    pub fn last_editable_line(&self) -> Option<(usize, usize, String, Option<String>)> {
        let idx = self.buffer.len().checked_sub(1)?;
        let raw = &self.buffer[idx];
        let first = raw.split('\n').next().unwrap_or("");
        let base_spaces = first.bytes().take_while(|b| *b == b' ').count();
        let indent_level = base_spaces / 2;
        let strip_cols = indent_level * 2;
        let existing_ref = extract_checkbox_ref(raw);
        let without_ref = hide_checkbox_ref(raw);

        let mut cleaned_lines = Vec::new();
        for (line_idx, line) in without_ref.split('\n').enumerate() {
            let lead = line.bytes().take_while(|b| *b == b' ').count();
            let stripped = &line[lead.min(strip_cols)..];
            if line_idx == 0 {
                let no_bullet = stripped
                    .strip_prefix("- ")
                    .or_else(|| stripped.strip_prefix("* "))
                    .unwrap_or(stripped);
                cleaned_lines.push(no_bullet.to_string());
            } else {
                cleaned_lines.push(stripped.to_string());
            }
        }
        Some((idx, indent_level, cleaned_lines.join("\n"), existing_ref))
    }

    pub fn replace_line(
        &mut self,
        idx: usize,
        indent_level: usize,
        new_text: &str,
        existing_ref: Option<&str>,
        today: chrono::NaiveDate,
    ) -> Option<String> {
        if idx >= self.buffer.len() || new_text.trim().is_empty() {
            return None;
        }
        self.push_undo_snapshot();
        let converted = convert_trailing_todo(new_text);
        let effective = converted.as_deref().unwrap_or(new_text);
        let formatted = format_meeting_entry(effective, indent_level, existing_ref, true, today);
        self.buffer[idx] = formatted;
        Some(hide_checkbox_ref(self.buffer[idx].trim_start()))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SessionAction {
    Continue,
    End,
    Cancel,
    Updated(String),
    Message(String),
    Unknown(String),
}

fn indent_block(text: &str, indent_level: usize) -> String {
    if indent_level == 0 {
        return text.to_string();
    }
    let pad = " ".repeat(indent_level * 2);
    text.split('\n')
        .map(|line| {
            if line.trim().is_empty() {
                String::new()
            } else {
                format!("{pad}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_meeting_entry(
    raw: &str,
    indent_level: usize,
    existing_ref: Option<&str>,
    apply_task_dates: bool,
    today: chrono::NaiveDate,
) -> String {
    let body = if let Some(normalized) = normalize_checkbox_capture(raw) {
        let scheduled = if apply_task_dates {
            dates::apply_task_scheduling(&normalized, today)
        } else {
            normalized
        };
        let expanded = dates::expand_natural_date_links(&scheduled, today);
        reattach_checkbox_ref(&expanded, existing_ref)
    } else {
        let trimmed_start = raw.trim_start();
        if trimmed_start.starts_with("[x] ") || trimmed_start.starts_with("[X] ") {
            let expanded = dates::expand_natural_date_links(&format!("- {trimmed_start}"), today);
            reattach_checkbox_ref(&expanded, existing_ref)
        } else {
            dates::expand_natural_date_links(raw, today)
        }
    };
    indent_block(&body, indent_level)
}

pub fn format_tag_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('#').trim();
    let unwrapped = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed)
        .trim();
    if unwrapped.is_empty() {
        return None;
    }
    let valid = unwrapped
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '/' || c == ' ');
    if !valid {
        return None;
    }
    if unwrapped.chars().any(char::is_whitespace) {
        Some(format!("#[{unwrapped}]"))
    } else {
        Some(format!("#{unwrapped}"))
    }
}

pub fn format_connect_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('#') {
        return format_tag_token(trimmed);
    }
    let page = trimmed
        .strip_prefix("[[")
        .and_then(|s| s.strip_suffix("]]"))
        .unwrap_or(trimmed)
        .trim();
    if page.is_empty() {
        None
    } else {
        Some(format!("[[{page}]]"))
    }
}

pub fn apply_session_line(ctx: &mut SessionContext, line: &str) -> SessionAction {
    let today = Local::now().date_naive();
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return SessionAction::Continue;
    }
    if line.starts_with("//") {
        ctx.push_undo_snapshot();
        let expanded = dates::expand_natural_date_links(&line[1..], today);
        ctx.buffer.push(indent_block(&expanded, ctx.indent_level));
        return SessionAction::Continue;
    }

    if !trimmed.starts_with('/') {
        ctx.push_undo_snapshot();
        let entry = if let Some(converted) = convert_trailing_todo(line) {
            format_meeting_entry(&converted, ctx.indent_level, None, true, today)
        } else {
            format_meeting_entry(line, ctx.indent_level, None, false, today)
        };
        ctx.buffer.push(entry);
        return SessionAction::Continue;
    }

    let mut parts = trimmed.splitn(2, ' ');
    let cmd = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("");

    match cmd {
        "/end" => SessionAction::End,
        "/cancel" => {
            ctx.cancelled = true;
            ctx.buffer.clear();
            ctx.undo_stack.clear();
            ctx.redo_stack.clear();
            SessionAction::Cancel
        }
        "/undo" => match ctx.undo() {
            Some(msg) => SessionAction::Updated(format!("  \u{21b3} {msg}")),
            None => SessionAction::Message("nothing to undo".into()),
        },
        "/redo" => match ctx.redo() {
            Some(msg) => SessionAction::Updated(format!("  \u{21b3} {msg}")),
            None => SessionAction::Message("nothing to redo".into()),
        },
        "/todo" => {
            let trimmed_rest = rest.trim();
            if !trimmed_rest.is_empty() {
                ctx.push_undo_snapshot();
                let scheduled =
                    dates::apply_task_scheduling(&format!("- [ ] {trimmed_rest}"), today);
                let expanded = dates::expand_natural_date_links(&scheduled, today);
                let entry = indent_block(&create_checkbox_ref(&expanded), ctx.indent_level);
                ctx.buffer.push(entry);
                SessionAction::Continue
            } else if !ctx.buffer.is_empty() {
                let is_already_cb = {
                    let last = ctx.buffer.last().unwrap();
                    let lead = last.bytes().take_while(|b| *b == b' ').count();
                    normalize_checkbox_capture(&last[lead..]).is_some()
                };
                if !is_already_cb {
                    ctx.push_undo_snapshot();
                }
                let last = ctx.buffer.last_mut().unwrap();
                let lead = last.bytes().take_while(|b| *b == b' ').count();
                let pad = &last[..lead];
                let inner = &last[lead..];
                if is_already_cb {
                    let updated = ensure_checkbox_ref(inner);
                    *last = format!("{pad}{updated}");
                } else {
                    let updated = create_checkbox_ref(&format!("- [ ] {inner}"));
                    *last = format!("{pad}{updated}");
                }
                SessionAction::Updated(format!(
                    "  \u{21b3} {}",
                    hide_checkbox_ref(last.trim_start())
                ))
            } else {
                SessionAction::Message("usage: /todo <task> (or add a line first)".into())
            }
        }
        "/tag" => {
            let Some(token) = format_tag_token(rest) else {
                return SessionAction::Message("usage: /tag <name>".into());
            };
            if ctx.buffer.is_empty() {
                return SessionAction::Message("no previous line to tag yet".into());
            }
            ctx.push_undo_snapshot();
            let last = ctx.buffer.last_mut().unwrap();
            *last = append_token_before_ref(last, &token);
            SessionAction::Updated(format!(
                "  \u{21b3} {}",
                hide_checkbox_ref(last.trim_start())
            ))
        }
        "/link" => {
            let target = rest
                .trim()
                .strip_prefix("[[")
                .and_then(|s| s.strip_suffix("]]"))
                .unwrap_or(rest)
                .trim();
            if target.is_empty() {
                return SessionAction::Message("usage: /link <page> (or [[page]])".into());
            }
            if ctx.buffer.is_empty() {
                return SessionAction::Message("no previous line to link yet".into());
            }
            ctx.push_undo_snapshot();
            let last = ctx.buffer.last_mut().unwrap();
            *last = append_token_before_ref(last, &format!("[[{target}]]"));
            SessionAction::Updated(format!(
                "  \u{21b3} {}",
                hide_checkbox_ref(last.trim_start())
            ))
        }
        "/connect" => {
            let Some(token) = format_connect_token(rest) else {
                return SessionAction::Message("usage: /connect <page|#tag>".into());
            };
            if ctx.buffer.is_empty() {
                return SessionAction::Message("no previous line to connect yet".into());
            }
            ctx.push_undo_snapshot();
            let last = ctx.buffer.last_mut().unwrap();
            *last = append_token_before_ref(last, &token);
            SessionAction::Updated(format!(
                "  \u{21b3} {}",
                hide_checkbox_ref(last.trim_start())
            ))
        }
        "/help" => SessionAction::Message(
            "commands: /end /cancel /todo /connect <page|#tag> /undo /redo /help \u{00b7} \u{2191} edit \u{00b7} tab nest".into(),
        ),
        other => SessionAction::Unknown(format!("unknown command · {other}")),
    }
}

pub fn save_session(capturer: &dyn CapturePort, ctx: &SessionContext) -> io::Result<()> {
    let start_str = ctx.start.format("%H:%M").to_string();
    let end_str = Local::now().format("%H:%M").to_string();
    let header = format!("- \u{1f4dd} {} ({start_str}-{end_str})", ctx.title);
    let mut lines = vec![header];
    for item in &ctx.buffer {
        for sub in item.split('\n') {
            let lead = sub.bytes().take_while(|b| *b == b' ').count();
            let rest = &sub[lead..];
            if rest.trim().is_empty() {
                continue;
            }
            let pad = " ".repeat(2 + lead);
            if rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("+ ") {
                lines.push(format!("{pad}{rest}"));
            } else {
                lines.push(format!("{pad}- {rest}"));
            }
        }
    }
    capturer
        .capture(&CaptureRequest::raw(lines.join("\n")))
        .map_err(|err| io::Error::other(err.to_string()))?;
    Ok(())
}

pub fn list_recovery_files(paths: &AppPaths) -> io::Result<Vec<PathBuf>> {
    let dir = paths.recovery_dir();
    if !dir.exists() {
        return Ok(vec![]);
    }
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "buf"))
        .collect();
    files.sort();
    Ok(files)
}

pub fn recover_session(
    capturer: &dyn CapturePort,
    buf_path: &Path,
    title: &str,
) -> io::Result<()> {
    let content = fs::read_to_string(buf_path)?;
    let ctx = SessionContext {
        title: title.to_string(),
        start: Local::now(),
        buffer: content.lines().map(String::from).collect(),
        cancelled: false,
        recovery_path: buf_path.to_path_buf(),
        indent_level: 0,
        undo_stack: Vec::new(),
        redo_stack: Vec::new(),
    };
    save_session(capturer, &ctx)?;
    ctx.clear_recovery()?;
    Ok(())
}

pub fn recover_all(paths: &AppPaths, capturer: &dyn CapturePort) -> io::Result<u32> {
    let files = list_recovery_files(paths)?;
    let count = files.len() as u32;
    for file in files {
        recover_session(capturer, &file, "Recovered session")?;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::checkbox::parse_checkbox_line;

    #[test]
    fn session_todos_receive_permanent_refs() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(dir.path().to_path_buf());
        let mut ctx = SessionContext::new(&paths, "test".into()).unwrap();

        assert_eq!(
            apply_session_line(&mut ctx, "/todo review PR"),
            SessionAction::Continue
        );
        assert_eq!(
            parse_checkbox_line(&ctx.buffer[0]),
            Some((false, "review PR".into()))
        );
        let marker = ctx.buffer[0].split_whitespace().last().unwrap();
        assert_eq!(marker.len(), 17);
        assert!(marker.starts_with('^'));
        assert!(marker[1..].bytes().all(|byte| byte.is_ascii_hexdigit()));

        let checkbox = ctx.buffer[0].clone();
        assert_eq!(
            apply_session_line(&mut ctx, "/todo"),
            SessionAction::Updated("  \u{21b3} - [ ] review PR".into())
        );
        assert_eq!(ctx.buffer[0], checkbox);
    }

    #[test]
    fn session_link_and_tag_accept_bare_or_decorated_inputs_and_give_feedback() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(dir.path().to_path_buf());
        let mut ctx = SessionContext::new(&paths, "sync".into()).unwrap();

        assert_eq!(
            apply_session_line(&mut ctx, "/link"),
            SessionAction::Message("usage: /link <page> (or [[page]])".into())
        );
        assert_eq!(
            apply_session_line(&mut ctx, "/tag"),
            SessionAction::Message("usage: /tag <name>".into())
        );

        assert_eq!(
            apply_session_line(&mut ctx, "Discussed architecture"),
            SessionAction::Continue
        );
        assert_eq!(
            apply_session_line(&mut ctx, "/link Hello World"),
            SessionAction::Updated("  \u{21b3} Discussed architecture [[Hello World]]".into())
        );
        assert_eq!(
            apply_session_line(&mut ctx, "/link [[Second Node]]"),
            SessionAction::Updated(
                "  \u{21b3} Discussed architecture [[Hello World]] [[Second Node]]".into()
            )
        );
        assert_eq!(
            apply_session_line(&mut ctx, "/tag #sync"),
            SessionAction::Updated(
                "  \u{21b3} Discussed architecture [[Hello World]] [[Second Node]] #sync".into()
            )
        );
    }

    #[test]
    fn session_nesting_undo_redo_connect_and_replace_line_work_cleanly() {
        use blink_core::{ReadPort, ReadRequest};

        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(dir.path().to_path_buf());
        let mut ctx = SessionContext::new(&paths, "Architecture".into()).unwrap();

        assert_eq!(
            apply_session_line(&mut ctx, "Top bullet"),
            SessionAction::Continue
        );
        assert_eq!(ctx.indent(), Some(1));
        assert_eq!(
            apply_session_line(&mut ctx, "Child bullet"),
            SessionAction::Continue
        );
        assert_eq!(ctx.indent(), Some(2));
        assert_eq!(
            apply_session_line(&mut ctx, "/todo Send follow up"),
            SessionAction::Continue
        );
        assert!(ctx.outdent());
        assert_eq!(ctx.indent_level, 1);

        // /connect multi-word tag preserves embedded ^ref at end of line
        let updated = apply_session_line(&mut ctx, "/connect #[Engineering Team]");
        assert!(matches!(updated, SessionAction::Updated(ref s) if s.contains("#[Engineering Team]")));
        let task_line = &ctx.buffer[2];
        assert!(task_line.starts_with("    - [ ] Send follow up #[Engineering Team] ^"));

        // Edit last line preserving indent level, ^ref, and natural date scheduling
        let (idx, lvl, clean, ref_id) = ctx.last_editable_line().unwrap();
        assert_eq!((idx, lvl), (2, 2));
        assert!(ref_id.is_some());
        let friday = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let preview = ctx
            .replace_line(
                idx,
                lvl,
                &format!("{clean} next week"),
                ref_id.as_deref(),
                friday,
            )
            .unwrap();
        assert!(preview.contains("[[2026-12-07]]"));
        assert_eq!(extract_checkbox_ref(&ctx.buffer[2]), ref_id);

        // /undo reverts replace_line, then /redo restores it
        assert!(matches!(
            apply_session_line(&mut ctx, "/undo"),
            SessionAction::Updated(_)
        ));
        assert!(!ctx.buffer[2].contains("[[2026-12-07]]"));
        assert!(matches!(
            apply_session_line(&mut ctx, "/redo"),
            SessionAction::Updated(_)
        ));
        assert!(ctx.buffer[2].contains("[[2026-12-07]]"));

        // Persist and recover / save_session preserves nested indentation
        ctx.persist_recovery().unwrap();
        let sub = blink_core::MarkdownSubstrate::new(blink_core::paths::NotebookPaths::new(
            paths.active_notebook.clone(),
        ));
        save_session(&sub, &ctx).unwrap();
        let today_path = paths
            .active_notebook
            .join(format!("{}.md", Local::now().format("%Y-%m-%d")));
        let saved = sub.read(&ReadRequest::file(&today_path)).unwrap().body;
        assert!(saved.contains("  - Top bullet\n    - Child bullet\n      - [ ] Send follow up #[Engineering Team] [[2026-12-07]] ^"));
    }

    #[test]
    fn trailing_todo_converts_session_line_and_replace_line() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(dir.path().to_path_buf());
        let mut ctx = SessionContext::new(&paths, "Sync".into()).unwrap();

        assert_eq!(
            apply_session_line(&mut ctx, "Plain note"),
            SessionAction::Continue
        );
        assert_eq!(ctx.indent(), Some(1));
        assert_eq!(
            apply_session_line(&mut ctx, "Send contract tomorrow /todo"),
            SessionAction::Continue
        );
        let tomorrow = (Local::now().date_naive() + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        assert!(ctx.buffer[1].starts_with("  - [ ] Send contract "));
        assert!(ctx.buffer[1].contains(&format!("[[{tomorrow}]]")));
        assert!(extract_checkbox_ref(&ctx.buffer[1]).is_some());

        // Converting a previously plain meeting line (e.g. recalled via Up arrow) preserves indent + adds ^ref.
        assert_eq!(
            apply_session_line(&mut ctx, "Plain subline"),
            SessionAction::Continue
        );
        let (idx, lvl, clean, existing_ref) = ctx.last_editable_line().unwrap();
        assert_eq!((idx, lvl, existing_ref), (2, 1, None));
        let friday = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let preview = ctx
            .replace_line(idx, lvl, &format!("{clean} next week /todo"), None, friday)
            .unwrap();
        assert!(preview.starts_with("- [ ] Plain subline [[2026-12-07]]"));
        assert!(ctx.buffer[2].starts_with("  - [ ] Plain subline [[2026-12-07]] ^"));
        assert!(extract_checkbox_ref(&ctx.buffer[2]).is_some());
    }
}
