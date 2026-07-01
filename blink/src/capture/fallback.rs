use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::capture::append::{append_entry, append_raw};
use crate::storage::paths::Paths;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FallbackEntry {
    pub id: String,
    pub ts: String,
    pub text: String,
    /// When true, replay verbatim via `append_raw` (preserves checkbox lines)
    /// instead of prefixing a timestamp. Defaults to false for legacy entries.
    #[serde(default)]
    pub raw: bool,
}

/// Spool a note for later replay as a normal timestamped entry.
pub fn enqueue_fallback(paths: &Paths, text: &str) -> std::io::Result<()> {
    enqueue_fallback_inner(paths, text, false)
}

/// Spool a note for later replay verbatim (no timestamp prefix), so markdown
/// checkboxes survive a failed write and a subsequent `flush`.
pub fn enqueue_fallback_raw(paths: &Paths, text: &str) -> std::io::Result<()> {
    enqueue_fallback_inner(paths, text, true)
}

fn enqueue_fallback_inner(paths: &Paths, text: &str, raw: bool) -> std::io::Result<()> {
    let entry = FallbackEntry {
        id: format!("{}-{}", chrono::Local::now().timestamp_millis(), rand_suffix()),
        ts: chrono::Local::now().to_rfc3339(),
        text: text.to_string(),
        raw,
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
            if entry.raw {
                append_raw(paths, &entry.text)?;
            } else {
                append_entry(paths, &entry.text)?;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retrieval::checkbox::parse_checkbox_line;
    use crate::storage::paths::Paths;

    fn temp_paths() -> (Paths, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path().to_path_buf());
        paths.ensure_dirs().unwrap();
        (paths, dir)
    }

    fn notebook_contains_open(paths: &Paths, label: &str) -> bool {
        fs::read_dir(&paths.active_notebook)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
            .any(|e| {
                let content = fs::read_to_string(e.path()).unwrap_or_default();
                content
                    .lines()
                    .any(|l| parse_checkbox_line(l) == Some((false, label.to_string())))
            })
    }

    #[test]
    fn raw_fallback_replays_without_time_prefix() {
        let (paths, _guard) = temp_paths();
        enqueue_fallback_raw(&paths, "- [ ] buy milk").unwrap();

        let n = flush_fallback(&paths).unwrap();
        assert_eq!(n, 1);

        // A spooled checkbox must replay as a real open checkbox, not "HH:MM - [ ] ...".
        assert!(notebook_contains_open(&paths, "buy milk"));
    }

    #[test]
    fn plain_fallback_replays_as_timestamped_note() {
        let (paths, _guard) = temp_paths();
        enqueue_fallback(&paths, "- [ ] buy milk").unwrap();

        flush_fallback(&paths).unwrap();

        // Plain entries keep their "HH:MM " prefix, so they are not open checkboxes.
        assert!(!notebook_contains_open(&paths, "buy milk"));
    }
}
