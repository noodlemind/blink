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
    let editor = std::env::var("EDITOR").unwrap_or_else(|_| {
        if cfg!(windows) {
            "notepad".into()
        } else {
            "vi".into()
        }
    });

    let path = Path::new(path);
    if !path.exists() {
        return Err(format!("file not found: {}", path.display()).into());
    }

    if editor.contains("vi") || editor == "vim" || editor == "nvim" {
        let status = Command::new(&editor)
            .arg(format!("+{line}"))
            .arg(path)
            .status()?;
        if !status.success() {
            return Err("editor exited with error".into());
        }
    } else {
        let content = fs::read_to_string(path)?;
        let lines: Vec<&str> = content.lines().collect();
        let start = (line as usize).saturating_sub(1);
        let snippet: String = lines
            .get(start..)
            .unwrap_or(&[])
            .iter()
            .take(20)
            .copied()
            .collect::<Vec<_>>()
            .join("\n");
        println!("{snippet}");
        eprintln!("(set EDITOR=vim for line jump)");
    }
    Ok(())
}
