use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use blink_core::lock::FileLock;
use blink_core::{CapturePort, CaptureRequest, CaptureTarget};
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

fn lock_path_for(queue_path: &Path) -> PathBuf {
    let name = queue_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("inbox.db");
    queue_path.with_file_name(format!("{name}.lock"))
}

fn draining_path_for(queue_path: &Path) -> PathBuf {
    let name = queue_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("inbox.db");
    queue_path.with_file_name(format!("{name}.draining"))
}

fn move_legacy_dir_aside(queue_path: &Path) -> io::Result<()> {
    if !queue_path.is_dir() {
        return Ok(());
    }
    let name = queue_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("inbox.db");
    let mut dest = queue_path.with_file_name(format!("{name}.legacy"));
    if dest.exists() {
        dest = queue_path.with_file_name(format!("{name}.legacy-{}", rand_suffix()));
    }
    fs::rename(queue_path, dest)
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
    let queue_path = paths.fallback_queue();
    if let Some(parent) = queue_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let _lock = FileLock::acquire(&lock_path_for(&queue_path))?;
    move_legacy_dir_aside(&queue_path)?;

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
        .open(&queue_path)?;
    writeln!(file, "{line}")?;
    file.sync_all()?;
    Ok(())
}

pub fn flush_fallback(paths: &AppPaths, capturer: &dyn CapturePort) -> io::Result<u32> {
    let queue_path = paths.fallback_queue();
    if let Some(parent) = queue_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let _lock = FileLock::acquire(&lock_path_for(&queue_path))?;
    move_legacy_dir_aside(&queue_path)?;

    let draining_path = draining_path_for(&queue_path);
    let mut count = 0u32;

    if draining_path.is_file() {
        count += drain_file(&draining_path, capturer)?;
    }

    if queue_path.is_file() && !draining_path.exists() {
        fs::rename(&queue_path, &draining_path)?;
        count += drain_file(&draining_path, capturer)?;
    }

    Ok(count)
}

fn persist_draining_lines(draining_path: &Path, lines: &[String]) -> io::Result<()> {
    if lines.is_empty() {
        match fs::remove_file(draining_path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
    }
    let parent = draining_path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "draining path has no parent")
    })?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    for line in lines {
        writeln!(tmp, "{line}")?;
    }
    tmp.as_file().sync_all()?;
    tmp.persist(draining_path).map_err(|e| e.error)?;
    Ok(())
}

fn drain_file(draining_path: &Path, capturer: &dyn CapturePort) -> io::Result<u32> {
    let content = fs::read_to_string(draining_path)?;
    let lines: Vec<String> = content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    if lines.is_empty() {
        let _ = fs::remove_file(draining_path);
        return Ok(0);
    }

    let mut count = 0u32;
    let mut failed: Vec<String> = Vec::new();
    let mut last_err: Option<io::Error> = None;

    for (idx, line) in lines.iter().enumerate() {
        match serde_json::from_str::<FallbackEntry>(line) {
            Ok(entry) => {
                let orig_date = chrono::DateTime::parse_from_rfc3339(&entry.ts)
                    .ok()
                    .map(|dt| dt.with_timezone(&chrono::Local).date_naive());
                let mut req = if entry.raw {
                    CaptureRequest::raw(entry.text)
                } else {
                    CaptureRequest::timestamped(entry.text)
                };
                if let Some(date) = orig_date {
                    req = req.with_target(CaptureTarget::Date(date));
                }
                match capturer.capture(&req) {
                    Ok(_) => {
                        count += 1;
                        let mut next_state = failed.clone();
                        next_state.extend(lines[idx + 1..].iter().cloned());
                        persist_draining_lines(draining_path, &next_state)?;
                    }
                    Err(err) => {
                        failed.push(line.clone());
                        last_err = Some(io::Error::other(err.to_string()));
                    }
                }
            }
            Err(_) => {
                failed.push(line.clone());
            }
        }
    }

    if let Some(err) = last_err {
        return Err(err);
    }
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
    let mut entries = Vec::new();
    let draining = draining_path_for(path);
    for candidate in [&draining, path] {
        if !candidate.is_file() {
            continue;
        }
        let file = fs::File::open(candidate)?;
        let reader = BufReader::new(file);
        for line in reader.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(entry) = serde_json::from_str(&line) {
                entries.push(entry);
            }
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

    #[test]
    fn fallback_replays_to_original_date_preserves_failures_and_handles_legacy_dir() {
        let (paths, sub, _guard) = temp_substrate();
        // Legacy directory inbox.db/ does not break read, enqueue, or flush.
        fs::create_dir_all(paths.fallback_queue()).unwrap();
        assert!(read_fallback_lines(&paths.fallback_queue())
            .unwrap()
            .is_empty());

        let old_entry = FallbackEntry {
            id: "old-1".into(),
            ts: "2026-11-15T09:30:00+00:00".into(),
            text: "spooled yesterday".into(),
            raw: false,
        };
        {
            let mut f = OpenOptions::new()
                .create(true)
                .append(true)
                .open({
                    move_legacy_dir_aside(&paths.fallback_queue()).unwrap();
                    paths.fallback_queue()
                })
                .unwrap();
            writeln!(f, "{}", serde_json::to_string(&old_entry).unwrap()).unwrap();
        }
        enqueue_fallback_raw(&paths, "- [ ] urgent follow up").unwrap();

        // Failing capturer preserves both entries in inbox.db.draining instead of wiping.
        struct FailingCapturer;
        impl CapturePort for FailingCapturer {
            fn capture(
                &self,
                _req: &CaptureRequest,
            ) -> Result<blink_core::CaptureRecord, blink_core::CoreError> {
                Err(blink_core::CoreError::Io(io::Error::other("disk full")))
            }
        }
        assert!(flush_fallback(&paths, &FailingCapturer).is_err());
        assert!(draining_path_for(&paths.fallback_queue()).is_file());
        assert_eq!(
            read_fallback_lines(&paths.fallback_queue()).unwrap().len(),
            2
        );

        // Next flush succeeds and routes old_entry to 2026-11-15.md.
        let flushed = flush_fallback(&paths, &sub).unwrap();
        assert_eq!(flushed, 2);
        assert!(read_fallback_lines(&paths.fallback_queue())
            .unwrap()
            .is_empty());
        let old_file = paths.active_notebook.join("2026-11-15.md");
        assert!(old_file.exists());
        assert!(fs::read_to_string(old_file)
            .unwrap()
            .contains("spooled yesterday"));
    }
}
