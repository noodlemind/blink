use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use blink_core::{CoreError, ReadPort, ReadRequest};

use crate::engine::{Blink, RecallOptions};

static RECOVERY_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn open_top_result(engine: &Blink, query: &str) -> Result<(), Box<dyn std::error::Error>> {
    let results = engine.recall(
        query,
        RecallOptions {
            limit: 1,
            ..Default::default()
        },
    )?;
    let Some(top) = results.first() else {
        return Err(CoreError::NotFound(format!("no matches for `{query}`")).into());
    };
    open_file_conflict_safe(engine, Path::new(&top.path), top.line_start)
}

pub fn open_file_conflict_safe(
    engine: &Blink,
    file: &Path,
    line: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let read_res = engine.substrate().read(&ReadRequest::file(file))?;
    let before_rev = read_res.rev;
    let original_text = read_res.body;

    let editor = resolve_editor_command("vi");
    let (program, args) =
        prepare_blocking_editor_command(&editor, Path::new("placeholder.md"), line)?;
    let _ = (program, args);

    let mut tmp = tempfile::Builder::new().suffix(".md").tempfile()?;
    tmp.write_all(original_text.as_bytes())?;
    tmp.as_file_mut().flush()?;

    let (program, args) = prepare_blocking_editor_command(&editor, tmp.path(), line)?;

    let status = match Command::new(&program).args(&args).status() {
        Ok(status) => status,
        Err(err) => return Err(format!("editor launch failed: {err}").into()),
    };

    let edited = fs::read_to_string(tmp.path())?;
    if !status.success() {
        if edited != original_text {
            let recovery_path =
                write_recovery_file(&engine.paths().recovery_dir(), edited.as_bytes())?;
            return Err(format!(
                "editor exited with error ({status}); saved your edits to {}",
                recovery_path.display()
            )
            .into());
        }
        return Err(format!("editor exited with error ({status})").into());
    }

    if edited == original_text {
        return Ok(());
    }

    match engine.put_file(file, &edited, Some(&before_rev), false) {
        Ok(_) => Ok(()),
        Err(CoreError::Conflict(_)) => {
            let recovery_path =
                write_recovery_file(&engine.paths().recovery_dir(), edited.as_bytes())?;
            Err(format!(
                "conflict: {} changed while editing; saved recovery copy to {}",
                file.display(),
                recovery_path.display()
            )
            .into())
        }
        Err(err) => {
            let recovery_path =
                write_recovery_file(&engine.paths().recovery_dir(), edited.as_bytes())?;
            Err(format!(
                "failed to save {}: {err}; saved recovery copy to {}",
                file.display(),
                recovery_path.display()
            )
            .into())
        }
    }
}

fn write_recovery_file(recovery_dir: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    if let Ok(meta) = fs::symlink_metadata(recovery_dir) {
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unsafe recovery directory: {}", recovery_dir.display()),
            ));
        }
    } else {
        fs::create_dir_all(recovery_dir)?;
    }
    let ts = chrono::Local::now().timestamp_millis();
    let pid = std::process::id();
    for _ in 0..32u32 {
        let seq = RECOVERY_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = recovery_dir.join(format!("{ts}-{pid}-{seq}-edit-conflict.md"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut f) => {
                f.write_all(bytes)?;
                f.sync_all()?;
                return Ok(candidate);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate unique recovery file",
    ))
}

pub fn open_at_line(path: &str, line: u32) -> Result<(), Box<dyn std::error::Error>> {
    let file = Path::new(path);
    if !file.exists() {
        return Err(format!("file not found: {}", file.display()).into());
    }

    let editor = resolve_editor_command("vi");
    let (program, args) = editor_invocation(&editor, file, line)?;
    match Command::new(&program).args(&args).status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("editor exited with error ({status})").into()),
        Err(err) => match print_line_snippet(file, line) {
            Ok(()) => {
                eprintln!("(editor launch failed: {err})");
                Ok(())
            }
            Err(read_err) => Err(format!("editor launch failed: {err}; {read_err}").into()),
        },
    }
}

/// `VISUAL`, then `EDITOR`, then `unix_default` (or `notepad` on Windows).
pub(crate) fn resolve_editor_command(unix_default: &str) -> String {
    for key in ["VISUAL", "EDITOR"] {
        if let Ok(value) = std::env::var(key) {
            if !value.trim().is_empty() {
                return value;
            }
        }
    }
    if cfg!(windows) {
        "notepad".to_string()
    } else {
        unix_default.to_string()
    }
}

/// Split an editor command into program + args.
/// Spaces inside single or double quotes stay in one token, so
/// `EDITOR="code --wait"` and `EDITOR='"My Editor" --wait'` both work.
pub(crate) fn split_editor_command(command: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    #[cfg(not(windows))]
    let mut escaped = false;

    for ch in command.chars() {
        #[cfg(not(windows))]
        if escaped {
            current.push(ch);
            started = true;
            escaped = false;
            continue;
        }

        if let Some(active) = quote {
            if ch == active {
                quote = None;
            } else {
                current.push(ch);
            }
            started = true;
            continue;
        }

        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                started = true;
            }
            '\\' => {
                #[cfg(windows)]
                {
                    current.push('\\');
                    started = true;
                }
                #[cfg(not(windows))]
                {
                    escaped = true;
                }
            }
            c if c.is_whitespace() => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            _ => {
                current.push(ch);
                started = true;
            }
        }
    }

    if started {
        args.push(current);
    }
    args
}

fn editor_invocation(
    editor: &str,
    path: &Path,
    line: u32,
) -> Result<(String, Vec<String>), String> {
    let mut parts = split_editor_command(editor);
    if parts.is_empty() || parts[0].is_empty() {
        return Err("editor command is empty".into());
    }
    let program = parts.remove(0);
    parts.extend(line_jump_args(&program, path, line));
    Ok((program, parts))
}

pub(crate) fn prepare_blocking_editor_command(
    editor: &str,
    path: &Path,
    line: u32,
) -> Result<(String, Vec<String>), String> {
    let (program, mut args) = editor_invocation(editor, path, line)?;
    ensure_blocking_editor(&program, &mut args)?;
    Ok((program, args))
}

fn ensure_blocking_editor(program: &str, args: &mut Vec<String>) -> Result<(), String> {
    let base = editor_basename(program);
    let has_any_wait_flag = args.iter().any(|a| {
        matches!(
            a.as_str(),
            "--wait" | "-w" | "-W" | "--wait-apps" | "--block" | "-b" | "-f" | "--nofork"
        )
    });
    match base.as_str() {
        "code" | "code-insiders" | "cursor" | "windsurf" | "zed" | "atom" | "pulsar" | "bbedit"
        | "gedit" | "gnome-text-editor" => {
            if !args.iter().any(|a| a == "--wait" || a == "-w") {
                args.insert(0, "--wait".into());
            }
            Ok(())
        }
        "subl" | "sublime_text" | "mate" => {
            if !args.iter().any(|a| a == "-w" || a == "--wait") {
                args.insert(0, "-w".into());
            }
            Ok(())
        }
        "kate" => {
            if !args.iter().any(|a| a == "--block" || a == "-b") {
                args.insert(0, "--block".into());
            }
            Ok(())
        }
        "gvim" | "mvim" => {
            if !args.iter().any(|a| a == "-f" || a == "--nofork") {
                args.insert(0, "-f".into());
            }
            Ok(())
        }
        "open" => {
            if !args.iter().any(|a| a == "-W" || a == "--wait-apps") {
                args.insert(0, "-W".into());
            }
            Ok(())
        }
        "vi" | "vim" | "nvim" | "nano" | "hx" | "helix" | "emacs" | "emacsclient" | "micro"
        | "joe" | "ed" | "pico" | "kak" | "mg" | "ne" | "jed" | "vis" | "amp" | "notepad"
        | "notepad++" | "edit" | "sh" | "bash" | "zsh" => Ok(()),
        _ => {
            let env_blocks = std::env::var("BLINK_EDITOR_BLOCKS")
                .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"));
            if has_any_wait_flag || env_blocks {
                Ok(())
            } else {
                Err(format!(
                    "editor `{base}` may return immediately and drop temp-file edits; add a blocking flag (e.g. `--wait` or `-w`) to $VISUAL/$EDITOR or set BLINK_EDITOR_BLOCKS=1"
                ))
            }
        }
    }
}

fn line_jump_args(program: &str, path: &Path, line: u32) -> Vec<String> {
    let path_s = path.display().to_string();
    match editor_basename(program).as_str() {
        "vi" | "vim" | "nvim" | "nano" | "hx" | "helix" | "emacs" | "emacsclient" => {
            vec![format!("+{line}"), path_s]
        }
        "code" | "code-insiders" | "cursor" | "windsurf" => {
            vec!["--goto".into(), format!("{path_s}:{line}")]
        }
        "zed" | "subl" => vec![format!("{path_s}:{line}")],
        _ => vec![path_s],
    }
}

fn editor_basename(program: &str) -> String {
    let name = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program);
    let lower = name.to_ascii_lowercase();
    for suffix in [".exe", ".cmd", ".bat"] {
        if let Some(stripped) = lower.strip_suffix(suffix) {
            return stripped.to_string();
        }
    }
    lower
}

fn print_line_snippet(path: &Path, line: u32) -> Result<(), Box<dyn std::error::Error>> {
    let content = fs::read_to_string(path)?;
    let lines: Vec<&str> = content.lines().collect();
    let start = (line as usize).saturating_sub(1);
    let snippet = lines
        .get(start..)
        .unwrap_or(&[])
        .iter()
        .take(20)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    println!("{snippet}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_editor_command_on_spaces_and_quotes() {
        assert_eq!(split_editor_command("code --wait"), vec!["code", "--wait"]);
        assert_eq!(
            split_editor_command(r#""Visual Studio Code" --wait"#),
            vec!["Visual Studio Code", "--wait"]
        );
        assert_eq!(
            split_editor_command("'hx' --config 'my config'"),
            vec!["hx", "--config", "my config"]
        );
        assert_eq!(
            split_editor_command(r#""C:\Program Files\Code.exe" --wait"#),
            vec![r"C:\Program Files\Code.exe", "--wait"]
        );
        #[cfg(not(windows))]
        assert_eq!(
            split_editor_command(r"/Applications/My\ Editor.app/bin/edit --wait"),
            vec!["/Applications/My Editor.app/bin/edit", "--wait"]
        );
        #[cfg(windows)]
        assert_eq!(
            split_editor_command(r"C:\Editors\nvim.exe --wait"),
            vec![r"C:\Editors\nvim.exe", "--wait"]
        );
        assert!(split_editor_command("   ").is_empty());
    }

    #[test]
    fn editor_args_jump_to_the_line_for_known_editors() {
        let path = Path::new("/tmp/note.md");

        let (program, args) = editor_invocation("code --wait", path, 9).unwrap();
        assert_eq!(program, "code");
        assert_eq!(args, vec!["--wait", "--goto", "/tmp/note.md:9"]);

        let (program, args) = editor_invocation("/usr/bin/nvim --clean", path, 4).unwrap();
        assert_eq!(program, "/usr/bin/nvim");
        assert_eq!(args, vec!["--clean", "+4", "/tmp/note.md"]);

        for (command, expected) in [
            ("vi", vec!["+3".to_string(), "/tmp/note.md".into()]),
            ("vim", vec!["+3".into(), "/tmp/note.md".into()]),
            ("nano", vec!["+3".into(), "/tmp/note.md".into()]),
            ("hx", vec!["+3".into(), "/tmp/note.md".into()]),
            ("helix", vec!["+3".into(), "/tmp/note.md".into()]),
            ("emacs", vec!["+3".into(), "/tmp/note.md".into()]),
            ("emacsclient", vec!["+3".into(), "/tmp/note.md".into()]),
            (
                "code-insiders",
                vec!["--goto".into(), "/tmp/note.md:3".into()],
            ),
            ("cursor", vec!["--goto".into(), "/tmp/note.md:3".into()]),
            ("windsurf", vec!["--goto".into(), "/tmp/note.md:3".into()]),
            ("Code.exe", vec!["--goto".into(), "/tmp/note.md:3".into()]),
            ("zed", vec!["/tmp/note.md:3".into()]),
            ("subl", vec!["/tmp/note.md:3".into()]),
            ("notepad", vec!["/tmp/note.md".into()]),
            ("kate", vec!["/tmp/note.md".into()]),
        ] {
            let (program, args) = editor_invocation(command, path, 3).unwrap();
            assert_eq!(program, command, "{command}");
            assert_eq!(args, expected, "{command}");
        }
    }

    #[test]
    fn blocking_editor_preparation_adds_wait_flags_and_rejects_unverified_editors() {
        let path = Path::new("/tmp/note.md");

        let (p, a) = prepare_blocking_editor_command("zed", path, 7).unwrap();
        assert_eq!(p, "zed");
        assert_eq!(a, vec!["--wait", "/tmp/note.md:7"]);

        let (p, a) = prepare_blocking_editor_command("subl", path, 7).unwrap();
        assert_eq!(p, "subl");
        assert_eq!(a, vec!["-w", "/tmp/note.md:7"]);

        let (p, a) = prepare_blocking_editor_command("kate", path, 7).unwrap();
        assert_eq!(p, "kate");
        assert_eq!(a, vec!["--block", "/tmp/note.md"]);

        let (p, a) = prepare_blocking_editor_command("gvim", path, 7).unwrap();
        assert_eq!(p, "gvim");
        assert_eq!(a, vec!["-f", "/tmp/note.md"]);

        assert!(prepare_blocking_editor_command("unknown-gui-editor", path, 1).is_err());
        let (p, a) = prepare_blocking_editor_command("unknown-gui-editor --wait", path, 1).unwrap();
        assert_eq!(p, "unknown-gui-editor");
        assert_eq!(a, vec!["--wait", "/tmp/note.md"]);
    }
}
