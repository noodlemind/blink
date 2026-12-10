use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use blink_core::frontmatter::{
    encode_yaml_scalar, parse_yaml_frontmatter, split_frontmatter_span, YamlValue,
};
use blink_core::fs_safe::{read_to_string_contained, write_file_atomic_contained};
use blink_core::lock::FileLock;
use blink_core::{CoreError, NotebookPaths};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

static EVENT_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrailEventInput {
    pub target: String,
    pub op: String,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub prev_rev: Option<String>,
    #[serde(default)]
    pub new_rev: Option<String>,
    #[serde(default)]
    pub op_id: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrailEvent {
    pub path: PathBuf,
    pub rel_path: String,
    pub target: String,
    pub op: String,
    pub at: String,
    pub actor: Option<String>,
    pub prev_rev: Option<String>,
    pub new_rev: Option<String>,
    pub op_id: Option<String>,
    pub note: Option<String>,
}

/// Sanitize a target identifier/path into a collision-free subdirectory name under `trails/`.
pub fn sanitize_trail_key(raw: &str) -> Result<String, CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidInput(
            "trail target cannot be empty".into(),
        ));
    }
    let mut slug: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    while slug.contains("--") {
        slug = slug.replace("--", "-");
    }
    let clean = slug.trim_matches(['-', '_']);
    let prefix: String = clean.chars().take(48).collect();
    let prefix = prefix.trim_matches(['-', '_']);

    let mut hasher = Sha256::new();
    hasher.update(trimmed.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    let short_hash: String = hex.chars().take(8).collect();

    if prefix.is_empty() {
        Ok(short_hash)
    } else {
        Ok(format!("{prefix}-{short_hash}"))
    }
}

/// Append an immutable one-file-per-event trail note under `trails/<key>/<ts>-<rand>.md`.
pub fn append_event(
    paths: &NotebookPaths,
    input: TrailEventInput,
) -> Result<TrailEvent, CoreError> {
    let lock_path = paths.lock_file();
    let guard = FileLock::acquire(&lock_path)?;
    append_event_with_lock(paths, &guard, input)
}

pub fn append_event_with_lock(
    paths: &NotebookPaths,
    _lock: &FileLock,
    input: TrailEventInput,
) -> Result<TrailEvent, CoreError> {
    let target = input.target.trim().to_string();
    let op = input.op.trim().to_string();
    if target.is_empty() {
        return Err(CoreError::InvalidInput(
            "trail target cannot be empty".into(),
        ));
    }
    if op.is_empty() {
        return Err(CoreError::InvalidInput("trail op cannot be empty".into()));
    }

    if let Some(op_id) = input
        .op_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(existing) = find_event_by_op_id(paths, &target, op_id)? {
            return Ok(existing);
        }
    }

    let key = sanitize_trail_key(&target)?;
    let now = Utc::now();
    let at = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let unix_ms = now.timestamp_millis().max(0);

    let mut fm = String::new();
    fm.push_str("---\n");
    fm.push_str(&format!(
        "target: {}\n",
        encode_yaml_scalar(&YamlValue::String(target.clone()))
    ));
    fm.push_str(&format!(
        "op: {}\n",
        encode_yaml_scalar(&YamlValue::String(op.clone()))
    ));
    fm.push_str(&format!(
        "at: {}\n",
        encode_yaml_scalar(&YamlValue::String(at.clone()))
    ));
    if let Some(actor) = input
        .actor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        fm.push_str(&format!(
            "actor: {}\n",
            encode_yaml_scalar(&YamlValue::String(actor.to_string()))
        ));
    }
    if let Some(prev) = input
        .prev_rev
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        fm.push_str(&format!(
            "prev_rev: {}\n",
            encode_yaml_scalar(&YamlValue::String(prev.to_string()))
        ));
    }
    if let Some(new_r) = input
        .new_rev
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        fm.push_str(&format!(
            "new_rev: {}\n",
            encode_yaml_scalar(&YamlValue::String(new_r.to_string()))
        ));
    }
    if let Some(op_id) = input
        .op_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        fm.push_str(&format!(
            "op_id: {}\n",
            encode_yaml_scalar(&YamlValue::String(op_id.to_string()))
        ));
    }
    fm.push_str("---\n");

    let clean_note = input
        .note
        .as_deref()
        .map(|s| s.replace("\r\n", "\n").trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref body) = clean_note {
        fm.push('\n');
        fm.push_str(body);
        fm.push('\n');
    }

    for attempt in 0..8u32 {
        let suffix = rand_hex_8(attempt);
        let rel = format!("trails/{key}/{unix_ms:013}-{suffix}.md");
        let rel_path_buf = PathBuf::from(&rel);
        match write_file_atomic_contained(&paths.notebook_dir, &rel_path_buf, fm.as_bytes(), true) {
            Ok(()) => {
                let full = paths.validate_notebook_path(&rel_path_buf)?;
                return Ok(TrailEvent {
                    path: full,
                    rel_path: rel,
                    target,
                    op,
                    at,
                    actor: input.actor.filter(|s| !s.trim().is_empty()),
                    prev_rev: input.prev_rev.filter(|s| !s.trim().is_empty()),
                    new_rev: input.new_rev.filter(|s| !s.trim().is_empty()),
                    op_id: input.op_id.filter(|s| !s.trim().is_empty()),
                    note: clean_note,
                });
            }
            Err(CoreError::Conflict(_)) if attempt + 1 < 8 => continue,
            Err(err) => return Err(err),
        }
    }
    Err(CoreError::Conflict(
        "could not allocate unique trail event filename".into(),
    ))
}

pub fn find_event_by_op_id(
    paths: &NotebookPaths,
    target: &str,
    op_id: &str,
) -> Result<Option<TrailEvent>, CoreError> {
    let needle = op_id.trim();
    if needle.is_empty() {
        return Ok(None);
    }
    let events = list_events(paths, Some(target))?;
    Ok(events
        .into_iter()
        .find(|ev| ev.op_id.as_deref() == Some(needle)))
}

/// List trail events chronologically (for one target, or all events under `trails/`).
pub fn list_events(
    paths: &NotebookPaths,
    target: Option<&str>,
) -> Result<Vec<TrailEvent>, CoreError> {
    match target.map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => list_events_for_targets(paths, &[t.to_string()]),
        None => list_events_for_targets(paths, &[]),
    }
}

pub fn list_events_for_targets(
    paths: &NotebookPaths,
    targets: &[String],
) -> Result<Vec<TrailEvent>, CoreError> {
    let trails_root = paths.notebook_dir.join("trails");
    if !trails_root.exists() {
        return Ok(Vec::new());
    }
    if fs::symlink_metadata(&trails_root)
        .map(|m| m.file_type().is_symlink() || !m.file_type().is_dir())
        .unwrap_or(true)
    {
        return Err(CoreError::InvalidInput(
            "trails directory is a symlink or not a directory".into(),
        ));
    }

    let clean_targets: Vec<String> = targets
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let mut files = Vec::new();
    let mut seen_files = HashSet::new();
    if !clean_targets.is_empty() {
        for t in &clean_targets {
            let key = sanitize_trail_key(t)?;
            let dir = trails_root.join(key);
            if dir.exists() {
                let mut dir_files = Vec::new();
                collect_trail_files(&dir, &mut dir_files)?;
                for f in dir_files {
                    if seen_files.insert(f.clone()) {
                        files.push(f);
                    }
                }
            }
        }
    } else {
        for entry in fs::read_dir(&trails_root)? {
            let Ok(entry) = entry else { continue };
            let name = entry.file_name();
            if NotebookPaths::is_ignored_entry_name(&name.to_string_lossy()) {
                continue;
            }
            let p = entry.path();
            if fs::symlink_metadata(&p)
                .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_dir())
            {
                collect_trail_files(&p, &mut files)?;
            }
        }
    }

    let mut events = Vec::new();
    for file in files {
        let content = read_to_string_contained(&paths.notebook_dir, &file)?;
        let rel_path = paths.rel_path(&file)?;
        let fm = parse_yaml_frontmatter(&content);
        let note = split_frontmatter_span(&content)
            .map(|(_, offset, _)| content[offset..].trim().to_string())
            .filter(|s| !s.is_empty());

        let ev_target = fm
            .get("target")
            .and_then(|v| v.as_scalar_string())
            .unwrap_or_default();
        if !clean_targets.is_empty() && !clean_targets.iter().any(|t| t == &ev_target) {
            continue;
        }
        events.push(TrailEvent {
            path: file,
            rel_path,
            target: ev_target,
            op: fm
                .get("op")
                .and_then(|v| v.as_scalar_string())
                .unwrap_or_default(),
            at: fm
                .get("at")
                .and_then(|v| v.as_scalar_string())
                .unwrap_or_default(),
            actor: fm.get("actor").and_then(|v| v.as_scalar_string()),
            prev_rev: fm.get("prev_rev").and_then(|v| v.as_scalar_string()),
            new_rev: fm.get("new_rev").and_then(|v| v.as_scalar_string()),
            op_id: fm.get("op_id").and_then(|v| v.as_scalar_string()),
            note,
        });
    }

    events.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.rel_path.cmp(&b.rel_path)));
    Ok(events)
}

fn collect_trail_files(dir: &PathBuf, out: &mut Vec<PathBuf>) -> Result<(), CoreError> {
    if fs::symlink_metadata(dir)
        .map(|m| m.file_type().is_symlink() || !m.file_type().is_dir())
        .unwrap_or(true)
    {
        return Err(CoreError::InvalidInput(format!(
            "unsafe trail directory inside notebook: {}",
            dir.display()
        )));
    }
    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        if NotebookPaths::is_ignored_entry_name(&name.to_string_lossy()) {
            continue;
        }
        let path = entry.path();
        if fs::symlink_metadata(&path)
            .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
            && path.extension().is_some_and(|e| e == "md")
        {
            out.push(path);
        }
    }
    Ok(())
}

fn rand_hex_8(salt: u32) -> String {
    let seq = EVENT_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut hasher = Sha256::new();
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(salt.to_le_bytes());
    if let Ok(dur) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        hasher.update(dur.as_nanos().to_le_bytes());
    }
    let hex = format!("{:x}", hasher.finalize());
    hex.chars().take(8).collect()
}
