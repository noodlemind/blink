use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use blink_core::{CapturePort, CaptureRequest};
use chrono::Local;

use crate::adapters::checkbox::{
    create_checkbox_ref, ensure_checkbox_ref, hide_checkbox_ref, normalize_checkbox_capture,
};

use super::paths::AppPaths;

#[derive(Debug)]
pub struct SessionContext {
    pub title: String,
    pub start: chrono::DateTime<Local>,
    pub buffer: Vec<String>,
    pub cancelled: bool,
    pub recovery_path: PathBuf,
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

pub fn apply_session_line(ctx: &mut SessionContext, line: &str) -> SessionAction {
    if line.starts_with("//") {
        ctx.buffer.push(line[1..].to_string());
        return SessionAction::Continue;
    }

    let trimmed = line.trim();
    if !trimmed.starts_with('/') {
        if let Some(normalized) = normalize_checkbox_capture(line) {
            ctx.buffer.push(create_checkbox_ref(&normalized));
        } else {
            ctx.buffer.push(line.to_string());
        }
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
            SessionAction::Cancel
        }
        "/todo" => {
            let trimmed_rest = rest.trim();
            if !trimmed_rest.is_empty() {
                ctx.buffer
                    .push(create_checkbox_ref(&format!("- [ ] {trimmed_rest}")));
                SessionAction::Continue
            } else if let Some(last) = ctx.buffer.last_mut() {
                *last = if normalize_checkbox_capture(last).is_some() {
                    ensure_checkbox_ref(last)
                } else {
                    create_checkbox_ref(&format!("- [ ] {last}"))
                };
                SessionAction::Updated(format!("  \u{21b3} {}", hide_checkbox_ref(last)))
            } else {
                SessionAction::Message("usage: /todo <task> (or add a line first)".into())
            }
        }
        "/tag" => {
            let tag = rest.trim().trim_start_matches('#');
            let valid = !tag.is_empty()
                && tag
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '/');
            if !valid {
                return SessionAction::Message("usage: /tag <name>".into());
            }
            if let Some(last) = ctx.buffer.last_mut() {
                last.push_str(&format!(" #{tag}"));
                SessionAction::Updated(format!("  \u{21b3} {}", hide_checkbox_ref(last)))
            } else {
                SessionAction::Message("no previous line to tag yet".into())
            }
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
            if let Some(last) = ctx.buffer.last_mut() {
                last.push_str(&format!(" [[{target}]]"));
                SessionAction::Updated(format!("  \u{21b3} {}", hide_checkbox_ref(last)))
            } else {
                SessionAction::Message("no previous line to link yet".into())
            }
        }
        "/help" => SessionAction::Message(
            "commands: /end /cancel /todo [text] /tag <name> /link <page> /help".into(),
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
        let trimmed = item.trim_start();
        if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
            lines.push(format!("  {trimmed}"));
        } else {
            lines.push(format!("  - {trimmed}"));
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
}
