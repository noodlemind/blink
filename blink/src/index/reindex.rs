use std::fs;
use std::path::{Path, PathBuf};

use crate::ENTRY_DELIMITER;
use crate::index::store::{IndexNote, Store};
use crate::storage::paths::Paths;

#[derive(Debug, Clone)]
pub struct ParsedEntry {
    pub title: String,
    pub body: String,
    pub line_start: u32,
    pub line_end: u32,
}

pub fn parse_markdown_entries(content: &str) -> Vec<ParsedEntry> {
    let lines: Vec<&str> = content.lines().collect();
    let mut entries = Vec::new();
    let mut current_body: Vec<&str> = Vec::new();
    let mut current_start: i32 = -1;

    for (i, line) in lines.iter().enumerate() {
        if line.trim() == ENTRY_DELIMITER {
            if current_start >= 0 && !current_body.is_empty() {
                let body = current_body.join("\n").trim().to_string();
                if !body.is_empty() {
                    entries.push(make_entry(&body, current_start as u32 + 1, i as u32));
                }
            }
            current_start = i as i32;
            current_body.clear();
        } else if current_start >= 0 {
            current_body.push(line);
        }
    }

    if current_start >= 0 && !current_body.is_empty() {
        let body = current_body.join("\n").trim().to_string();
        if !body.is_empty() {
            entries.push(make_entry(
                &body,
                current_start as u32 + 1,
                lines.len() as u32,
            ));
        }
    }

    entries
}

fn make_entry(body: &str, line_start: u32, line_end: u32) -> ParsedEntry {
    let first = body.lines().next().unwrap_or("");
    let title = first
        .trim()
        .trim_start_matches('#')
        .trim()
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == ':')
        .trim()
        .chars()
        .take(200)
        .collect();
    ParsedEntry {
        title,
        body: body.to_string(),
        line_start,
        line_end,
    }
}

pub fn reindex_notebook(paths: &Paths) -> Result<u32, Box<dyn std::error::Error>> {
    let notebook = &paths.active_notebook;
    let mut files: Vec<PathBuf> = fs::read_dir(notebook)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .collect();
    files.sort();

    let store = Store::open(&paths.index_db())?;
    store.delete_all()?;
    store.disable_triggers()?;

    let mut total = 0u32;
    for file in files {
        let content = fs::read_to_string(&file)?;
        let file_entries = parse_markdown_entries(&content);
        let created_at = file_date_iso(&file);

        for entry in file_entries {
            store.index_note(IndexNote {
                path: file.to_string_lossy().to_string(),
                title: entry.title,
                body: entry.body,
                line_start: entry.line_start,
                line_end: entry.line_end,
                created_at: created_at.clone(),
            })?;
            total += 1;
        }
    }

    store.enable_triggers()?;
    store.rebuild_fts()?;
    Ok(total)
}

pub fn file_date_iso(path: &Path) -> String {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        if let Some(date) = name.strip_suffix(".md") {
            if date.len() == 10 {
                return format!("{date}T00:00:00.000Z");
            }
        }
    }
    chrono::Local::now().to_rfc3339()
}

pub fn flush_queue_to_store(paths: &Paths) -> Result<u32, Box<dyn std::error::Error>> {
    let entries = super::queue::drain_queue(paths)?;
    if entries.is_empty() {
        return Ok(0);
    }
    let store = Store::open(&paths.index_db())?;
    let mut count = 0u32;
    for entry in entries {
        store.index_note(IndexNote {
            path: entry.path.to_string_lossy().to_string(),
            title: entry.title,
            body: entry.body,
            line_start: entry.line_start,
            line_end: entry.line_end,
            created_at: entry.created_at,
        })?;
        count += 1;
    }
    Ok(count)
}
