use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;

use blink_core::{CapturePort, CaptureRequest};
use serde::{Deserialize, Serialize};

use super::paths::AppPaths;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FallbackEntry {
    pub id: String,
    pub ts: String,
    pub text: String,
    /// When true, replay verbatim via `CaptureRequest::raw` (preserves checkbox lines)
    /// instead of prefixing a timestamp. Defaults to false for legacy entries.
    #[serde(default)]
    pub raw: bool,
}

/// Spool a note for later replay as a normal timestamped entry.
pub fn enqueue_fallback(paths: &AppPaths, text: &str) -> io::Result<()> {
    enqueue_fallback_inner(paths, text, false)
}

/// Spool a note for later replay verbatim (no timestamp prefix), so markdown
/// checkboxes survive a failed write and a subsequent `flush`.
pub fn enqueue_fallback_raw(paths: &AppPaths, text: &str) -> io::Result<()> {
    enqueue_fallback_inner(paths, text, true)
}

fn enqueue_fallback_inner(paths: &AppPaths, text: &str, raw: bool) -> io::Result<()> {
    if let Some(parent) = paths.fallback_queue().parent() {
        fs::create_dir_all(parent)?;
    }
    let now = chrono::Local::now();
    let entry = FallbackEntry {
        id: format!("{}-{}", now.timestamp_millis(), rand_suffix()),
        ts: now.to_rfc3339(),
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

pub fn flush_fallback(paths: &AppPaths, capturer: &dyn CapturePort) -> io::Result<u32> {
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
            let req = if entry.raw {
                CaptureRequest::raw(entry.text)
            } else {
                CaptureRequest::timestamped(entry.text)
            };
            capturer
                .capture(&req)
                .map_err(|err| io::Error::other(err.to_string()))?;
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

pub fn read_fallback_lines(path: &Path) -> io::Result<Vec<FallbackEntry>> {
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
    use crate::adapters::checkbox::parse_checkbox_line;
    use blink_core::MarkdownSubstrate;

    fn temp_substrate() -> (AppPaths, MarkdownSubstrate, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(dir.path().to_path_buf());
        paths.ensure_dirs().unwrap();
        let substrate = MarkdownSubstrate::new(paths.notebook_paths().clone());
        (paths, substrate, dir)
    }

    fn notebook_contains_open(paths: &AppPaths, label: &str) -> bool {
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
        let (paths, sub, _guard) = temp_substrate();
        enqueue_fallback_raw(&paths, "- [ ] buy milk").unwrap();

        let n = flush_fallback(&paths, &sub).unwrap();
        assert_eq!(n, 1);

        // A spooled checkbox must replay as a real open checkbox, not "HH:MM - [ ] ...".
        assert!(notebook_contains_open(&paths, "buy milk"));
    }

    #[test]
    fn plain_fallback_replays_as_timestamped_note() {
        let (paths, sub, _guard) = temp_substrate();
        enqueue_fallback(&paths, "- [ ] buy milk").unwrap();

        flush_fallback(&paths, &sub).unwrap();

        // Plain entries keep their "HH:MM " prefix, so they are not open checkboxes.
        assert!(!notebook_contains_open(&paths, "buy milk"));
    }
}
