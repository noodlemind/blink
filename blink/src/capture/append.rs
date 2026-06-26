use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

use chrono::Local;

use crate::index::queue::{enqueue, QueueEntry};
use crate::storage::daily::{read_line_count, today_file, write_line_count};
use crate::storage::lock::with_notebook_lock;
use crate::storage::paths::Paths;
use crate::ENTRY_DELIMITER;

#[derive(Debug, Clone)]
pub struct NoteRef {
    pub id: String,
    pub timestamp: String,
    pub filepath: PathBuf,
    pub line_start: u32,
    pub line_end: u32,
    pub note_text: String,
}

pub fn append_entry(paths: &Paths, text: &str) -> std::io::Result<NoteRef> {
    let display_time = Local::now().format("%H:%M").to_string();
    let note_text = format!("{display_time} {text}");
    append_internal(paths, &note_text, false)
}

pub fn append_raw(paths: &Paths, text: &str) -> std::io::Result<NoteRef> {
    append_internal(paths, text, true)
}

fn append_internal(paths: &Paths, note_text: &str, _raw: bool) -> std::io::Result<NoteRef> {
    paths.ensure_dirs()?;
    let lock_path = paths.active_notebook.join(".blink.lock");
    with_notebook_lock(&lock_path, || {
        let filepath = today_file(paths)?;
        let line_start = read_line_count(&filepath)?;
        let timestamp = Local::now().to_rfc3339();
        let id = format!(
            "{}-{}",
            timestamp.replace([':', '.'], ""),
            line_start
        );

        let entry_body = format!("{ENTRY_DELIMITER}\n{note_text}\n");
        let line_count_in_entry = entry_body.matches('\n').count() as u32;
        let line_end = line_start + line_count_in_entry.saturating_sub(1);

        let mut file = OpenOptions::new().create(true).append(true).open(&filepath)?;
        file.write_all(entry_body.as_bytes())?;

        let new_line_count = line_start + line_count_in_entry;
        write_line_count(&filepath, new_line_count)?;

        let title = extract_title(note_text);
        let _ = enqueue(
            paths,
            QueueEntry {
                path: filepath.clone(),
                title,
                body: note_text.to_string(),
                line_start,
                line_end,
                created_at: timestamp.clone(),
            },
        );

        Ok(NoteRef {
            id,
            timestamp,
            filepath,
            line_start,
            line_end,
            note_text: note_text.to_string(),
        })
    })
}

fn extract_title(text: &str) -> String {
    let first = text.lines().next().unwrap_or("");
    let stripped = first
        .trim_start_matches('#')
        .trim()
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == ':')
        .trim();
    stripped.chars().take(200).collect()
}
