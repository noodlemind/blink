use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use blink_core::markdown::{parse_frontmatter, unwrap_node_target};
use chrono::{Local, NaiveDate};

use crate::adapters::dates;
use crate::adapters::graph::NodeKind;
use crate::engine::Blink;

use super::state::{ReplFocus, ReplState};
use super::{capture_into_focus, focus_and_render_day, get_or_init, render_node_view};

pub(super) fn resolve_editor_command() -> String {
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

pub(super) fn spawn_editor_with(
    path: &Path,
    editor_raw: &str,
) -> io::Result<std::process::ExitStatus> {
    if Path::new(editor_raw).exists() {
        return Command::new(editor_raw).arg(path).status();
    }
    let mut parts = editor_raw.split_whitespace();
    let program = parts.next().unwrap_or("vi");
    Command::new(program).args(parts).arg(path).status()
}

pub(super) fn spawn_editor(path: &Path) -> io::Result<std::process::ExitStatus> {
    let editor_raw = resolve_editor_command();
    spawn_editor_with(path, &editor_raw)
}

pub(super) fn ensure_daily_file(eng: &Blink, date: NaiveDate) -> io::Result<PathBuf> {
    let paths = eng.substrate().paths();
    let path = paths.daily_file_for(date);
    if !path.exists() {
        let initial = format!("# {}\n\n", date.format("%Y-%m-%d"));
        blink_core::fs_safe::write_file_atomic_contained(
            &paths.notebook_dir,
            &path,
            initial.as_bytes(),
            true,
        )
        .map_err(|err| io::Error::other(err.to_string()))?;
    }
    Ok(path)
}

pub(super) fn edit_day_in_editor<W: Write>(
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
    focus_and_render_day(writer, state, eng, date, today, false, use_color)
}

pub(super) fn edit_node_in_editor<W: Write>(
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

pub(super) fn edit_target_in_editor<W, F>(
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

pub(super) fn edit_target_in_editor_with<W, F>(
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
pub(super) fn open_external_editor_from_repl<W, F>(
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
    #[allow(clippy::disallowed_methods)]
    // Scratch draft file in private tempdir for external editor.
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
