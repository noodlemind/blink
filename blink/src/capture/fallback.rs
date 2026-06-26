use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::capture::append::append_entry;
use crate::storage::paths::Paths;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FallbackEntry {
    pub id: String,
    pub ts: String,
    pub text: String,
}

pub fn enqueue_fallback(paths: &Paths, text: &str) -> std::io::Result<()> {
    let entry = FallbackEntry {
        id: format!("{}-{}", chrono::Local::now().timestamp_millis(), rand_suffix()),
        ts: chrono::Local::now().to_rfc3339(),
        text: text.to_string(),
    };
    let line = serde_json::to_string(&entry)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths.fallback_queue())?;
    writeln!(file, "{line}")?;
    Ok(())
}

pub fn flush_fallback(paths: &Paths) -> std::io::Result<u32> {
    let queue_path = paths.fallback_queue();
    if !queue_path.exists() {
        return Ok(0);
    }

    let content = fs::read_to_string(&queue_path)?;
    let mut count = 0u32;
    for line in content.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str::<FallbackEntry>(line) {
            append_entry(paths, &entry.text)?;
            count += 1;
        }
    }
    fs::write(&queue_path, "")?;
    Ok(count)
}

fn rand_suffix() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}")
}

pub fn read_fallback_lines(path: &PathBuf) -> std::io::Result<Vec<FallbackEntry>> {
    if !path.exists() {
        return Ok(vec![]);
    }
    let file = fs::File::open(path)?;
    let reader = BufReader::new(file);
    let mut entries = Vec::new();
    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str(&line) {
            entries.push(entry);
        }
    }
    Ok(entries)
}
