use std::fs;
use std::path::Path;
use std::process::Command;

use crate::engine::{Blink, RecallOptions};

pub fn open_top_result(engine: &Blink, query: &str) -> Result<(), Box<dyn std::error::Error>> {
    let results = engine.recall(
        query,
        RecallOptions {
            limit: 1,
            ..Default::default()
        },
    )?;
    let Some(top) = results.first() else {
        eprintln!("no matches");
        std::process::exit(1);
    };
    open_at_line(&top.path, top.line_start)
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
    let mut chars = command.chars().peekable();
    let mut quote: Option<char> = None;
    let mut started = false;

    while let Some(ch) = chars.next() {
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
                if let Some(next) = chars.next() {
                    current.push(next);
                    started = true;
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
}
