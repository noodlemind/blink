use std::fs::{OpenOptions, create_dir_all};
use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::storage::paths::Paths;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueEntry {
    pub path: PathBuf,
    pub title: String,
    pub body: String,
    pub line_start: u32,
    pub line_end: u32,
    pub created_at: String,
}

pub fn enqueue(paths: &Paths, entry: QueueEntry) -> std::io::Result<()> {
    if let Some(parent) = paths.index_queue().parent() {
        create_dir_all(parent)?;
    }
    let line = serde_json::to_string(&entry)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths.index_queue())?;
    writeln!(file, "{line}")?;
    Ok(())
}

pub fn drain_queue(paths: &Paths) -> std::io::Result<Vec<QueueEntry>> {
    let queue_path = paths.index_queue();
    if !queue_path.exists() {
        return Ok(vec![]);
    }
    let content = std::fs::read_to_string(&queue_path)?;
    let mut entries = Vec::new();
    for line in content.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str(line) {
            entries.push(entry);
        }
    }
    std::fs::write(&queue_path, "")?;
    Ok(entries)
}
