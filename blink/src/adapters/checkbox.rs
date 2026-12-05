use std::collections::HashSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use blink_core::markdown::file_date;
use blink_core::{CoreError, MutatePort, Mutation, ReadPort, ReadRequest};
use sha2::{Digest, Sha256};

use crate::engine::types::{CheckboxItem, CheckboxListOptions};

const PERSISTED_REF_PREFIX: &str = "^";
const PERSISTED_REF_LEN: usize = 16;
static REF_COUNTER: AtomicU64 = AtomicU64::new(0);

struct CheckboxRefEdit {
    path: PathBuf,
    line: u32,
    expected: String,
    replacement: String,
}

#[derive(Debug)]
pub enum CompleteError {
    NotFound,
    Ambiguous(Vec<CheckboxItem>),
    Io(io::Error),
}

impl fmt::Display for CompleteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => write!(f, "no match"),
            Self::Ambiguous(_) => write!(f, "ambiguous · use #ref"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for CompleteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for CompleteError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<CoreError> for CompleteError {
    fn from(e: CoreError) -> Self {
        match e {
            CoreError::NotFound(_) => Self::NotFound,
            CoreError::Conflict(msg) => Self::Io(io::Error::new(io::ErrorKind::InvalidData, msg)),
            CoreError::InvalidInput(msg) => {
                Self::Io(io::Error::new(io::ErrorKind::InvalidInput, msg))
            }
            CoreError::Io(err) => Self::Io(err),
        }
    }
}

/// Parse a markdown line for a GFM checkbox. Returns `(done, label)`.
///
/// Returns `None` for non-checkbox lines and for checkboxes with an empty label.
#[cfg(test)]
pub fn parse_checkbox_line(line: &str) -> Option<(bool, String)> {
    parse_checkbox_line_with_ref(line).map(|(done, text, _)| (done, text))
}

fn parse_checkbox_line_with_ref(line: &str) -> Option<(bool, String, Option<String>)> {
    let after_bullet = strip_bullet(line.trim())?.trim_start();

    if let Some(label) = after_bullet.strip_prefix("[ ]") {
        let (text, ref_id) = split_persisted_ref(label.trim());
        if text.is_empty() {
            return None;
        }
        return Some((false, text.to_string(), ref_id.map(str::to_string)));
    }

    if let Some(label) = after_bullet
        .strip_prefix("[x]")
        .or_else(|| after_bullet.strip_prefix("[X]"))
    {
        let (text, ref_id) = split_persisted_ref(label.trim());
        if text.is_empty() {
            return None;
        }
        return Some((true, text.to_string(), ref_id.map(str::to_string)));
    }

    None
}

fn split_persisted_ref(label: &str) -> (&str, Option<&str>) {
    let Some(separator) = label.rfind(char::is_whitespace) else {
        return (label, None);
    };
    let candidate = label[separator..].trim();
    let Some(ref_id) = candidate.strip_prefix(PERSISTED_REF_PREFIX) else {
        return (label, None);
    };
    if ref_id.len() != PERSISTED_REF_LEN || !ref_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return (label, None);
    }
    (label[..separator].trim_end(), Some(ref_id))
}

/// Add a permanent, embedded identity to a normalized Markdown checkbox.
/// Existing Blink IDs are retained so retries and fallback capture stay stable.
pub fn ensure_checkbox_ref(line: &str) -> String {
    if parse_checkbox_line_with_ref(line)
        .and_then(|(_, _, ref_id)| ref_id)
        .is_some()
    {
        return line.to_string();
    }

    create_checkbox_ref(line)
}

/// Assign a fresh identity to a newly captured task, discarding a copied ID.
pub fn create_checkbox_ref(line: &str) -> String {
    let without_ref = hide_checkbox_ref(line);
    let mut parts = without_ref.splitn(2, '\n');
    let first = parts.next().unwrap_or("");
    let rest = parts.next();
    let first_with_ref = format!(
        "{} {}{}",
        first.trim_end(),
        PERSISTED_REF_PREFIX,
        new_ref_id(line)
    );
    match rest {
        Some(tail) if !tail.is_empty() => format!("{first_with_ref}\n{tail}"),
        _ => first_with_ref,
    }
}

/// Remove Blink's embedded task identity from human-facing search output.
/// The marker remains in the Markdown file and indexed body.
pub fn hide_checkbox_ref(line: &str) -> String {
    let mut parts = line.splitn(2, '\n');
    let first = parts.next().unwrap_or("");
    let rest = parts.next();
    let trimmed_first = first.trim_end();
    let cleaned_first = if let Some((_, _, Some(ref_id))) = parse_checkbox_line_with_ref(trimmed_first) {
        let suffix = format!(" {PERSISTED_REF_PREFIX}{ref_id}");
        trimmed_first
            .strip_suffix(&suffix)
            .unwrap_or(trimmed_first)
            .to_string()
    } else {
        first.to_string()
    };
    match rest {
        Some(tail) => format!("{cleaned_first}\n{tail}"),
        None => cleaned_first,
    }
}

/// Extract the embedded 16-hex task identity from line 1, if present.
pub fn extract_checkbox_ref(line: &str) -> Option<String> {
    let first = line.split('\n').next().unwrap_or("");
    parse_checkbox_line_with_ref(first.trim_end()).and_then(|(_, _, ref_id)| ref_id)
}

/// Ensure a Markdown checkbox keeps `existing_ref` (or mints a fresh one) on line 1.
/// Non-checkbox text is returned unchanged.
pub fn reattach_checkbox_ref(line: &str, existing_ref: Option<&str>) -> String {
    let mut parts = line.splitn(2, '\n');
    let first = parts.next().unwrap_or("");
    let rest = parts.next();
    let trimmed_first = first.trim_end();

    let Some((_, _, current_ref)) = parse_checkbox_line_with_ref(trimmed_first) else {
        return line.to_string();
    };
    if current_ref.is_some() {
        return line.to_string();
    }
    let Some(ref_id) = existing_ref.filter(|r| !r.is_empty()) else {
        return create_checkbox_ref(line);
    };
    let first_with_ref = format!("{trimmed_first} {PERSISTED_REF_PREFIX}{ref_id}");
    match rest {
        Some(tail) if !tail.is_empty() => format!("{first_with_ref}\n{tail}"),
        _ => first_with_ref,
    }
}

/// Append a token (e.g. `[[Page]]` or `#tag`) to line 1 while keeping any embedded `^ref` at the end.
pub fn append_token_before_ref(line: &str, token: &str) -> String {
    let clean_token = token.trim();
    if clean_token.is_empty() {
        return line.to_string();
    }
    let mut parts = line.splitn(2, '\n');
    let first = parts.next().unwrap_or("");
    let rest = parts.next();
    let trimmed_first = first.trim_end();

    let updated_first =
        if let Some((_, _, Some(ref_id))) = parse_checkbox_line_with_ref(trimmed_first) {
            let suffix = format!(" {PERSISTED_REF_PREFIX}{ref_id}");
            let base = trimmed_first
                .strip_suffix(&suffix)
                .unwrap_or(trimmed_first)
                .trim_end();
            format!("{base} {clean_token}{suffix}")
        } else if trimmed_first.is_empty() {
            clean_token.to_string()
        } else {
            format!("{trimmed_first} {clean_token}")
        };

    match rest {
        Some(tail) if !tail.is_empty() => format!("{updated_first}\n{tail}"),
        _ => updated_first,
    }
}

fn new_ref_id(seed: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let counter = REF_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut hasher = Sha256::new();
    hasher.update(now.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(counter.to_le_bytes());
    hasher.update(seed.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    hex.chars().take(PERSISTED_REF_LEN).collect()
}

/// Strip a `-`, `*`, or `+` list bullet, returning the text after it.
fn strip_bullet(line: &str) -> Option<&str> {
    for bullet in ["-", "*", "+"] {
        if let Some(rest) = line.strip_prefix(bullet) {
            if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
                return Some(rest);
            }
        }
    }
    None
}

pub fn compute_ref_id(path: &Path, line: u32) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    hasher.update(line.to_string().as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    hex.chars().take(6).collect()
}

/// Normalize ambient capture text (`[] label`, `[ ] label`, `- [] label`, `- [ ] label`, `* [] label`, `* [ ] label`),
/// preserving any nested child lines (e.g. a pasted URL on line 2).
pub fn normalize_checkbox_capture(text: &str) -> Option<String> {
    let normalized = text.replace("\r\n", "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut lines = trimmed.lines();
    let first = lines.next()?.trim();
    let after_bullet = strip_bullet(first).map_or(first, str::trim_start);
    let label = after_bullet
        .strip_prefix("[ ]")
        .or_else(|| after_bullet.strip_prefix("[]"))?
        .trim();
    if label.is_empty() {
        return None;
    }

    let mut out = format!("- [ ] {label}");
    for child in lines {
        if child.trim().is_empty() {
            continue;
        }
        out.push('\n');
        let spaces = child.bytes().take_while(|b| *b == b' ').count();
        if spaces >= 2 {
            out.push_str(child);
        } else if strip_bullet(child.trim_start()).is_some() {
            out.push_str("  ");
            out.push_str(child.trim_start());
        } else {
            out.push_str("  - ");
            out.push_str(child.trim_start());
        }
    }
    Some(out)
}

/// Flip an open checkbox line to done, preserving indentation and bullet style.
pub fn flip_checkbox_line(line: &str) -> Option<String> {
    let idx = line.find("[ ]")?;
    let mut flipped = line.to_string();
    flipped.replace_range(idx..idx + 3, "[x]");
    Some(flipped)
}

/// List open checkboxes composed purely from [`ReadPort`] and [`MutatePort`].
///
/// Returns `(items, migrated_paths)` so callers can optionally refresh derived indices.
pub fn list_open(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    opts: CheckboxListOptions,
) -> Result<(Vec<CheckboxItem>, Vec<PathBuf>), CoreError> {
    let changed = migrate_duplicate_refs(reader, mutator)?;
    let items = scan_open_checkboxes(reader, opts.days, opts.limit)?;
    Ok((items, changed))
}

/// Complete a checkbox item by `#ref` (exact or unique prefix) or label (exact, substring,
/// or all-words) via [`ReadPort`] + [`MutatePort`].
///
/// Returns `(completed_item, old_line, new_line, migrated_paths)`.
pub fn complete(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    ref_or_text: &str,
) -> Result<(CheckboxItem, String, String, Vec<PathBuf>), CompleteError> {
    mutate_resolved_checkbox(reader, mutator, ref_or_text, flip_checkbox_line)
}

/// Reschedule an open checkbox item to `target_date` in place via [`ReadPort`] + [`MutatePort`].
///
/// Replaces any existing `[[YYYY-MM-DD]]` token or appends ` [[YYYY-MM-DD]]` before ` ^<ref>`.
pub fn defer(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    ref_or_text: &str,
    target_date: chrono::NaiveDate,
) -> Result<(CheckboxItem, String, String, Vec<PathBuf>), CompleteError> {
    mutate_resolved_checkbox(reader, mutator, ref_or_text, |line| {
        reschedule_checkbox_line(line, target_date)
    })
}

fn mutate_resolved_checkbox<F>(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    ref_or_text: &str,
    transform: F,
) -> Result<(CheckboxItem, String, String, Vec<PathBuf>), CompleteError>
where
    F: FnOnce(&str) -> Option<String>,
{
    let migrated = migrate_duplicate_refs(reader, mutator)?;
    // Completion/reschedule scans every file regardless of age, so an item that is too old
    // to show in the default `todo` list can still be acted upon.
    let open = scan_open_checkboxes(reader, u32::MAX, u32::MAX)?;
    let item = resolve_item(&open, ref_or_text)?.clone();

    let line_res = reader.read(&ReadRequest::line_range(&item.path, item.line, item.line, 0))?;
    let old_line = line_res.body;
    let new_line = transform(&old_line).ok_or(CompleteError::NotFound)?;

    mutator.mutate(&Mutation::ReplaceLine {
        path: item.path.clone(),
        line: item.line,
        expected: old_line.clone(),
        replacement: new_line.clone(),
    })?;

    Ok((item, old_line, new_line, migrated))
}

/// Update or append `[[YYYY-MM-DD]]` on an open checkbox line while preserving any trailing `^ref`.
pub fn reschedule_checkbox_line(line: &str, target_date: chrono::NaiveDate) -> Option<String> {
    let trimmed_end = line.trim_end();
    let (_, _, ref_opt) = parse_checkbox_line_with_ref(trimmed_end)?;
    let (head, ref_suffix) = if let Some(ref_id) = ref_opt {
        let suffix = format!(" {PERSISTED_REF_PREFIX}{ref_id}");
        if let Some(prefix) = trimmed_end.strip_suffix(&suffix) {
            (prefix, Some(suffix))
        } else {
            (trimmed_end, None)
        }
    } else {
        (trimmed_end, None)
    };
    let updated_head = crate::adapters::dates::replace_or_append_iso_date(head, target_date);
    Some(match ref_suffix {
        Some(suf) => format!("{updated_head}{suf}"),
        None => updated_head,
    })
}

fn scan_open_checkboxes(
    reader: &dyn ReadPort,
    days: u32,
    limit: u32,
) -> Result<Vec<CheckboxItem>, CoreError> {
    let today = chrono::Local::now().date_naive();
    let cutoff = if days == u32::MAX {
        None
    } else {
        today.checked_sub_signed(chrono::Duration::days(days as i64))
    };
    let files: Vec<PathBuf> = reader
        .list_files(None)?
        .into_iter()
        .filter(|path| match file_date(path) {
            Some(date) => cutoff.is_none_or(|c| date >= c),
            None => true,
        })
        .collect();
    let mut items = Vec::new();

    for file in files {
        let content = reader.read(&ReadRequest::file(&file))?.body;
        for (i, line) in content.lines().enumerate() {
            if let Some((false, text, persisted_ref)) = parse_checkbox_line_with_ref(line) {
                let line_num = (i + 1) as u32;
                items.push(CheckboxItem {
                    text,
                    path: file.clone(),
                    line: line_num,
                    ref_id: persisted_ref
                        .map(|ref_id| ref_id.to_ascii_lowercase())
                        .unwrap_or_else(|| compute_ref_id(&file, line_num)),
                });
            }
        }
    }

    items.sort_by(|a, b| {
        file_date(&b.path)
            .cmp(&file_date(&a.path))
            .then(a.line.cmp(&b.line))
    });

    items.truncate(limit as usize);
    Ok(items)
}

fn migrate_duplicate_refs(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
) -> Result<Vec<PathBuf>, CoreError> {
    let mut files = reader.list_files(None)?;
    files.sort();

    let mut seen = HashSet::new();
    let mut edits = Vec::new();

    for path in files {
        let content = reader.read(&ReadRequest::file(&path))?.body;
        for (index, line) in content.lines().enumerate() {
            let Some((_, _, Some(ref_id))) = parse_checkbox_line_with_ref(line) else {
                continue;
            };
            let normalized = ref_id.to_ascii_lowercase();
            if seen.insert(normalized) {
                continue;
            }

            let replacement = loop {
                let candidate = create_checkbox_ref(line);
                let candidate_ref = parse_checkbox_line_with_ref(&candidate)
                    .and_then(|(_, _, ref_id)| ref_id)
                    .expect("new checkbox refs are always parseable")
                    .to_ascii_lowercase();
                if seen.insert(candidate_ref) {
                    break candidate;
                }
            };
            edits.push(CheckboxRefEdit {
                path: path.clone(),
                line: (index + 1) as u32,
                expected: line.to_string(),
                replacement,
            });
        }
    }

    let mut changed_files = Vec::new();
    let mut seen_paths = HashSet::new();
    for edit in edits {
        mutator.mutate(&Mutation::ReplaceLine {
            path: edit.path.clone(),
            line: edit.line,
            expected: edit.expected,
            replacement: edit.replacement,
        })?;
        if seen_paths.insert(edit.path.clone()) {
            changed_files.push(edit.path);
        }
    }

    Ok(changed_files)
}

fn pick_single_match(matches: Vec<&CheckboxItem>) -> Result<&CheckboxItem, CompleteError> {
    match matches.len() {
        0 => Err(CompleteError::NotFound),
        1 => Ok(matches[0]),
        _ => Err(CompleteError::Ambiguous(
            matches.into_iter().cloned().collect(),
        )),
    }
}

fn resolve_item<'a>(
    open: &'a [CheckboxItem],
    ref_or_text: &str,
) -> Result<&'a CheckboxItem, CompleteError> {
    let trimmed = ref_or_text.trim();

    // A leading `#` addresses an item by ref id (exact or unique prefix); everything
    // else matches label text (so all-hex labels like "cafe" still work).
    if let Some(ref_key) = trimmed.strip_prefix('#') {
        let ref_key = ref_key.trim().to_ascii_lowercase();
        if ref_key.is_empty() {
            return Err(CompleteError::NotFound);
        }
        if let Some(exact) = open.iter().find(|item| item.ref_id == ref_key) {
            return Ok(exact);
        }
        let prefix_matches: Vec<&CheckboxItem> = open
            .iter()
            .filter(|item| item.ref_id.starts_with(&ref_key))
            .collect();
        return pick_single_match(prefix_matches);
    }

    let needle = trimmed.to_ascii_lowercase();
    if needle.is_empty() {
        return Err(CompleteError::NotFound);
    }

    // Tier 1: exact case-insensitive label match.
    let exact_matches: Vec<&CheckboxItem> = open
        .iter()
        .filter(|item| item.text.to_ascii_lowercase() == needle)
        .collect();
    if !exact_matches.is_empty() {
        return pick_single_match(exact_matches);
    }

    // Tier 2: contiguous substring match.
    let substr_matches: Vec<&CheckboxItem> = open
        .iter()
        .filter(|item| item.text.to_ascii_lowercase().contains(&needle))
        .collect();
    if !substr_matches.is_empty() {
        return pick_single_match(substr_matches);
    }

    // Tier 3: all whitespace-separated query words match in any order.
    let words: Vec<&str> = needle.split_whitespace().collect();
    if words.is_empty() {
        return Err(CompleteError::NotFound);
    }
    let word_matches: Vec<&CheckboxItem> = open
        .iter()
        .filter(|item| {
            let lower = item.text.to_ascii_lowercase();
            words.iter().all(|w| lower.contains(w))
        })
        .collect();
    pick_single_match(word_matches)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use blink_core::{CapturePort, CaptureRequest, MarkdownSubstrate};

    use super::*;

    fn temp_substrate() -> (MarkdownSubstrate, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let sub = MarkdownSubstrate::from_notebook_dir(dir.path().to_path_buf());
        (sub, dir)
    }

    #[test]
    fn list_and_complete_by_label() {
        let (sub, _guard) = temp_substrate();
        sub.capture(&CaptureRequest::raw("- [ ] buy milk")).unwrap();
        sub.capture(&CaptureRequest::raw("- [ ] review PR")).unwrap();

        let (items, _) = list_open(&sub, &sub, CheckboxListOptions::default()).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().any(|i| i.text == "buy milk"));

        complete(&sub, &sub, "buy milk").unwrap();

        let (after, _) = list_open(&sub, &sub, CheckboxListOptions::default()).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].text, "review PR");

        let content = fs::read_to_string(&items[0].path).unwrap();
        assert!(content.contains("- [x] buy milk"));
    }

    #[test]
    fn complete_ambiguous_requires_ref() {
        let (sub, _guard) = temp_substrate();
        sub.capture(&CaptureRequest::timestamped("context one"))
            .unwrap();
        sub.capture(&CaptureRequest::raw("- [ ] task")).unwrap();
        sub.capture(&CaptureRequest::raw("- [ ] task")).unwrap();

        let err = complete(&sub, &sub, "task").unwrap_err();
        assert!(matches!(err, CompleteError::Ambiguous(_)));
    }

    #[test]
    fn complete_by_hex_like_label() {
        let (sub, _guard) = temp_substrate();
        sub.capture(&CaptureRequest::raw("- [ ] cafe")).unwrap();
        sub.capture(&CaptureRequest::raw("- [ ] dead")).unwrap();

        // "cafe" is all hex but is a plain label, not a #ref — complete it by text.
        complete(&sub, &sub, "cafe").unwrap();

        let (after, _) = list_open(&sub, &sub, CheckboxListOptions::default()).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].text, "dead");
    }

    #[test]
    fn complete_uppercase_ref() {
        let (sub, _guard) = temp_substrate();
        sub.capture(&CaptureRequest::raw("- [ ] ship it")).unwrap();
        let (open, _) = list_open(&sub, &sub, CheckboxListOptions::default()).unwrap();
        let ref_id = open[0].ref_id.clone();

        // A #ref typed in uppercase must still resolve (ref ids are lowercase hex).
        complete(&sub, &sub, &format!("#{}", ref_id.to_ascii_uppercase())).unwrap();

        assert!(list_open(&sub, &sub, CheckboxListOptions::default())
            .unwrap()
            .0
            .is_empty());
    }

    #[test]
    fn embedded_ref_survives_line_movement() {
        let (sub, _guard) = temp_substrate();
        let checkbox = create_checkbox_ref("- [ ] permanent task");
        sub.capture(&CaptureRequest::raw(checkbox)).unwrap();
        let (mut items, _) = list_open(&sub, &sub, CheckboxListOptions::default()).unwrap();
        let item = items.remove(0);

        let content = fs::read_to_string(&item.path).unwrap();
        fs::write(&item.path, format!("context inserted later\n{content}")).unwrap();

        complete(&sub, &sub, &format!("#{}", item.ref_id)).unwrap();

        let content = fs::read_to_string(&item.path).unwrap();
        assert!(content.contains("- [x] permanent task"));
        assert!(content.contains(&format!("^{}", item.ref_id)));
    }

    #[test]
    fn duplicate_embedded_refs_are_migrated_before_listing() {
        let (sub, _guard) = temp_substrate();
        let checkbox = create_checkbox_ref("- [ ] copied task");
        sub.capture(&CaptureRequest::raw(checkbox.clone())).unwrap();
        sub.capture(&CaptureRequest::raw(checkbox)).unwrap();

        let (items, _) = list_open(&sub, &sub, CheckboxListOptions::default()).unwrap();

        assert_eq!(items.len(), 2);
        assert_ne!(items[0].ref_id, items[1].ref_id);
        let content = fs::read_to_string(&items[0].path).unwrap();
        assert!(content.contains(&format!("^{}", items[0].ref_id)));
        assert!(content.contains(&format!("^{}", items[1].ref_id)));
    }

    #[test]
    fn complete_item_older_than_default_window() {
        let (sub, _guard) = temp_substrate();
        fs::create_dir_all(&sub.paths().notebook_dir).unwrap();
        let old = (chrono::Local::now().date_naive() - chrono::Duration::days(45))
            .format("%Y-%m-%d")
            .to_string();
        let file = sub.paths().notebook_dir.join(format!("{old}.md"));
        fs::write(&file, "- [ ] ancient task\n").unwrap();

        complete(&sub, &sub, "ancient task").unwrap();

        let content = fs::read_to_string(&file).unwrap();
        assert!(content.contains("- [x] ancient task"));
    }

    #[test]
    fn parse_open_checkbox() {
        assert_eq!(
            parse_checkbox_line("- [ ] buy milk"),
            Some((false, "buy milk".into()))
        );
        assert_eq!(
            parse_checkbox_line("  * [ ] review PR"),
            Some((false, "review PR".into()))
        );
        assert_eq!(
            parse_checkbox_line("+ [ ] ship it"),
            Some((false, "ship it".into()))
        );
    }

    #[test]
    fn parse_done_checkbox() {
        assert_eq!(
            parse_checkbox_line("- [x] done item"),
            Some((true, "done item".into()))
        );
        assert_eq!(
            parse_checkbox_line("- [X] also done"),
            Some((true, "also done".into()))
        );
    }

    #[test]
    fn parse_non_checkbox() {
        assert!(parse_checkbox_line("regular note").is_none());
        assert!(parse_checkbox_line("- plain bullet").is_none());
        assert!(parse_checkbox_line("[ ] no bullet").is_none());
    }

    #[test]
    fn parse_rejects_empty_label() {
        assert!(parse_checkbox_line("- [ ]").is_none());
        assert!(parse_checkbox_line("- [ ]   ").is_none());
        assert!(parse_checkbox_line("  * [ ]").is_none());
        assert!(parse_checkbox_line("- [x]").is_none());
    }

    #[test]
    fn normalize_capture_shorthand() {
        assert_eq!(
            normalize_checkbox_capture("[] buy milk"),
            Some("- [ ] buy milk".into())
        );
        assert_eq!(
            normalize_checkbox_capture("[ ] buy milk"),
            Some("- [ ] buy milk".into())
        );
        assert_eq!(
            normalize_checkbox_capture("- [] buy milk"),
            Some("- [ ] buy milk".into())
        );
        assert_eq!(
            normalize_checkbox_capture("- [ ] buy milk"),
            Some("- [ ] buy milk".into())
        );
        assert_eq!(
            normalize_checkbox_capture("* [] buy milk"),
            Some("- [ ] buy milk".into())
        );
        assert_eq!(
            normalize_checkbox_capture("[] Review SER Plan\nhttps://confluence/page"),
            Some("- [ ] Review SER Plan\n  - https://confluence/page".into())
        );
        assert!(normalize_checkbox_capture("[]").is_none());
        assert!(normalize_checkbox_capture("buy milk").is_none());
    }

    #[test]
    fn multiline_checkbox_keeps_ref_on_line_one_and_preserves_future_tasks() {
        let (sub, _guard) = temp_substrate();
        let normalized =
            normalize_checkbox_capture("[] Review SER Plan\nhttps://confluence/domain/page")
                .unwrap();
        let payload = create_checkbox_ref(&normalized);
        assert!(payload.lines().next().unwrap().contains('^'));
        assert_eq!(
            payload.lines().nth(1),
            Some("  - https://confluence/domain/page")
        );

        let rec = sub.capture(&CaptureRequest::raw(payload)).unwrap();
        assert!(rec.note_text.contains("https://confluence/domain/page"));

        let future = chrono::Local::now().date_naive() + chrono::Duration::days(5);
        sub.capture(
            &CaptureRequest::raw("- [ ] Future scheduled review")
                .with_target(blink_core::CaptureTarget::Date(future)),
        )
        .unwrap();

        let (open, _) = list_open(&sub, &sub, CheckboxListOptions::default()).unwrap();
        assert_eq!(open.len(), 2);
        assert!(open.iter().any(|i| i.text == "Review SER Plan"));
        assert!(open.iter().any(|i| i.text == "Future scheduled review"));

        complete(&sub, &sub, "Review SER Plan").unwrap();
        let (after, _) = list_open(&sub, &sub, CheckboxListOptions::default()).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].text, "Future scheduled review");
    }

    #[test]
    fn permanent_ref_is_embedded_but_hidden_from_the_label() {
        let line = ensure_checkbox_ref("- [ ] buy milk");
        let (done, text, ref_id) = parse_checkbox_line_with_ref(&line).unwrap();

        assert!(!done);
        assert_eq!(text, "buy milk");
        assert_eq!(ref_id.as_deref().map(str::len), Some(PERSISTED_REF_LEN));
        assert_eq!(ensure_checkbox_ref(&line), line);
    }

    #[test]
    fn new_capture_replaces_a_copied_ref() {
        let original = create_checkbox_ref("- [ ] buy milk");
        let copied = create_checkbox_ref(&original);
        let original_ref = parse_checkbox_line_with_ref(&original).unwrap().2.unwrap();
        let copied_ref = parse_checkbox_line_with_ref(&copied).unwrap().2.unwrap();

        assert_ne!(original_ref, copied_ref);
        assert_eq!(parse_checkbox_line(&copied).unwrap().1, "buy milk");
    }

    #[test]
    fn user_authored_caret_suffix_is_not_treated_as_a_blink_ref() {
        assert_eq!(
            parse_checkbox_line("- [ ] explain pointer syntax ^draft"),
            Some((false, "explain pointer syntax ^draft".into()))
        );
    }

    #[test]
    fn permanent_ref_is_hidden_from_human_facing_output() {
        assert_eq!(
            hide_checkbox_ref("- [ ] buy milk ^a1b2c3d4e5f60718"),
            "- [ ] buy milk"
        );
        assert_eq!(hide_checkbox_ref("regular note"), "regular note");
    }

    #[test]
    fn flip_open_to_done() {
        assert_eq!(
            flip_checkbox_line("- [ ] buy milk"),
            Some("- [x] buy milk".into())
        );
        assert_eq!(
            flip_checkbox_line("  * [ ] task"),
            Some("  * [x] task".into())
        );
    }

    #[test]
    fn ref_id_stable() {
        let path = Path::new("/tmp/2026-06-30.md");
        assert_eq!(compute_ref_id(path, 5), compute_ref_id(path, 5));
        assert_ne!(compute_ref_id(path, 5), compute_ref_id(path, 6));
    }

    #[test]
    fn forgiving_substring_word_prefix_and_exact_priority_completion() {
        let (sub, _guard) = temp_substrate();
        sub.capture(&CaptureRequest::raw("- [ ] Testing to add a new task /tomorrow ^7f63ddf820bf0744"))
            .unwrap();
        sub.capture(&CaptureRequest::raw("- [ ] Review the SER Data Conversion Plan"))
            .unwrap();
        sub.capture(&CaptureRequest::raw("- [ ] buy milk")).unwrap();
        sub.capture(&CaptureRequest::raw("- [ ] buy milk and eggs"))
            .unwrap();

        // Exact match wins over substring ("buy milk" is also a substring of "buy milk and eggs").
        let (done_exact, _, _, _) = complete(&sub, &sub, "buy milk").unwrap();
        assert_eq!(done_exact.text, "buy milk");

        // Substring match completes unique match.
        let (done_substr, _, _, _) = complete(&sub, &sub, "Review the SER").unwrap();
        assert_eq!(done_substr.text, "Review the SER Data Conversion Plan");

        // Unique 4-char #ref prefix works.
        let (done_prefix, _, _, _) = complete(&sub, &sub, "#7f63").unwrap();
        assert!(done_prefix.text.starts_with("Testing to add"));

        // Multi-word unordered match works on remaining open item.
        sub.capture(&CaptureRequest::raw("- [ ] Deploy new analytics pipeline tomorrow"))
            .unwrap();
        let (done_words, _, _, _) = complete(&sub, &sub, "analytics deploy").unwrap();
        assert!(done_words.text.contains("analytics pipeline"));

        // Ambiguous substring returns CompleteError::Ambiguous.
        sub.capture(&CaptureRequest::raw("- [ ] another milk item")).unwrap();
        let err = complete(&sub, &sub, "milk").unwrap_err();
        assert!(matches!(err, CompleteError::Ambiguous(items) if items.len() == 2));
    }

    #[test]
    fn defer_replaces_existing_date_or_inserts_before_permanent_ref() {
        let (sub, _guard) = temp_substrate();
        sub.capture(&CaptureRequest::raw(
            "- [ ] Review SER plan ^7f63ddf820bf0744",
        ))
        .unwrap();
        let target = chrono::NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let (_, old_line, new_line, _) = defer(&sub, &sub, "#7f63", target).unwrap();
        assert!(old_line.ends_with("^7f63ddf820bf0744"));
        assert_eq!(
            new_line,
            "- [ ] Review SER plan [[2026-12-10]] ^7f63ddf820bf0744"
        );

        let target2 = chrono::NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        let (_, _, replaced_line, _) = defer(&sub, &sub, "Review SER", target2).unwrap();
        assert_eq!(
            replaced_line,
            "- [ ] Review SER plan [[2026-12-12]] ^7f63ddf820bf0744"
        );
    }

    #[test]
    fn extract_reattach_and_append_before_ref_preserve_identity() {
        let task = "- [ ] Call Alice ^a1b2c3d4e5f60718\n  - notes";
        assert_eq!(
            extract_checkbox_ref(task).as_deref(),
            Some("a1b2c3d4e5f60718")
        );
        assert_eq!(extract_checkbox_ref("- plain bullet"), None);

        assert_eq!(
            reattach_checkbox_ref("- [ ] Call Bob\n  - notes", Some("a1b2c3d4e5f60718")),
            "- [ ] Call Bob ^a1b2c3d4e5f60718\n  - notes"
        );
        let fresh = reattach_checkbox_ref("- [ ] Converted note", None);
        assert!(extract_checkbox_ref(&fresh).is_some());
        assert_eq!(
            reattach_checkbox_ref("- plain text", Some("a1b2c3d4e5f60718")),
            "- plain text"
        );

        assert_eq!(
            append_token_before_ref(task, "[[CRM]]"),
            "- [ ] Call Alice [[CRM]] ^a1b2c3d4e5f60718\n  - notes"
        );
        assert_eq!(
            append_token_before_ref("https://example.com", "#[Reading List]"),
            "https://example.com #[Reading List]"
        );
    }
}
