use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use blink_core::markdown::{file_date, is_zettel_content, parse_frontmatter};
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

pub(crate) fn parse_checkbox_line_with_ref(line: &str) -> Option<(bool, String, Option<String>)> {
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

fn strip_persisted_ref_suffix<'a>(line: &'a str, ref_id: &str) -> Option<&'a str> {
    let token = format!("{PERSISTED_REF_PREFIX}{ref_id}");
    let before = line.strip_suffix(&token)?;
    if !before.chars().last().is_some_and(char::is_whitespace) {
        return None;
    }
    Some(before.trim_end())
}

/// Remove Blink's embedded task identity from human-facing search output.
/// The marker remains in the Markdown file and indexed body.
pub fn hide_checkbox_ref(line: &str) -> String {
    let mut parts = line.splitn(2, '\n');
    let first = parts.next().unwrap_or("");
    let rest = parts.next();
    let trimmed_first = first.trim_end();
    let parsed = parse_checkbox_line_with_ref(trimmed_first).or_else(|| {
        let stripped = trimmed_first.trim_start();
        (stripped.starts_with("[ ]") || stripped.starts_with("[x]") || stripped.starts_with("[X]"))
            .then(|| parse_checkbox_line_with_ref(&format!("- {stripped}")))
            .flatten()
    });
    let cleaned_first = if let Some((_, _, Some(ref_id))) = parsed {
        strip_persisted_ref_suffix(trimmed_first, &ref_id)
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
            let base = strip_persisted_ref_suffix(trimmed_first, &ref_id).unwrap_or(trimmed_first);
            format!("{base} {clean_token} {PERSISTED_REF_PREFIX}{ref_id}")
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
    let start = checkbox_marker_offset(line)?;
    if &line[start..start + 3] != "[ ]" {
        return None;
    }
    let mut flipped = line.to_string();
    flipped.replace_range(start..start + 3, "[x]");
    Some(flipped)
}

/// Strip a trailing `/todo` marker (e.g. `Follow up with Sarah /todo`) and format the line as `[ ] ...`.
pub fn convert_trailing_todo(text: &str) -> Option<String> {
    let normalized = text.replace("\r\n", "\n");
    if normalized.trim_start().starts_with("//") {
        return None;
    }
    let trimmed_end = normalized.trim_end();
    let suffix_start = trimmed_end.len().checked_sub(5)?;
    let suffix = trimmed_end.get(suffix_start..)?;
    if suffix_start == 0 || !suffix.eq_ignore_ascii_case("/todo") {
        return None;
    }
    let before = &trimmed_end[..suffix_start];
    if !before.chars().last().is_some_and(char::is_whitespace) {
        return None;
    }
    let body = before.trim_end();
    if body.trim().is_empty() {
        return None;
    }
    let (first, rest) = match body.split_once('\n') {
        Some((head, tail)) => (head, Some(tail)),
        None => (body, None),
    };
    let trimmed_first = first.trim_start();
    let after_bullet = strip_bullet(trimmed_first).map_or(trimmed_first, str::trim_start);
    let already_checkbox = ["[ ]", "[]", "[x]", "[X]"].iter().any(|prefix| {
        after_bullet
            .strip_prefix(prefix)
            .is_some_and(|tail| tail.is_empty() || tail.starts_with(char::is_whitespace))
    });
    if already_checkbox {
        return Some(body.to_string());
    }
    if after_bullet.is_empty() && rest.is_none() {
        return None;
    }
    Some(match rest {
        Some(tail) => format!("[ ] {after_bullet}\n{tail}"),
        None => format!("[ ] {after_bullet}"),
    })
}

pub fn has_trailing_todo(text: &str) -> bool {
    convert_trailing_todo(text).is_some()
}

/// The first standalone priority tag wins.
pub fn parse_checkbox_priority(text: &str) -> Option<u8> {
    priority_tags(text).next().map(|(_, priority)| priority)
}

pub(crate) fn without_checkbox_priority(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut start = 0;
    for (index, _) in priority_tags(text) {
        let before = &text[start..index];
        let after = &text[index + 3..];
        let tail = after.trim_start();
        clean.push_str(before.trim_end());
        if !clean.is_empty()
            && !clean.ends_with(char::is_whitespace)
            && !tail.is_empty()
            && !tail.starts_with(['.', ',', ':', ';', '!', '?', ')', ']'])
            && (before.ends_with(char::is_whitespace) || after.len() != tail.len())
        {
            clean.push(' ');
        }
        start = text.len() - tail.len();
    }
    clean.push_str(&text[start..]);
    clean.truncate(clean.trim_end().len());
    clean
}

fn priority_tags(text: &str) -> impl Iterator<Item = (usize, u8)> + '_ {
    text.match_indices('#').filter_map(|(index, _)| {
        let [b'#', b'p' | b'P', digit @ b'1'..=b'3'] = text.as_bytes().get(index..index + 3)?
        else {
            return None;
        };
        let left = text[..index].chars().next_back();
        let right = text[index + 3..].chars().next();
        let begins_tag = left.is_none_or(|ch| ch.is_whitespace() || "(,;:".contains(ch));
        let ends_tag = right.is_none_or(|ch| ch.is_whitespace() || ").,;:!?".contains(ch));
        (begins_tag && ends_tag).then_some((index, digit - b'0'))
    })
}

fn checkbox_marker_offset(line: &str) -> Option<usize> {
    let after_bullet = strip_bullet(line.trim_start())?.trim_start();
    ["[ ]", "[x]", "[X]"]
        .into_iter()
        .any(|marker| after_bullet.starts_with(marker))
        .then_some(line.len() - after_bullet.len())
}

pub fn set_checkbox_priority_line(line: &str, priority: Option<u8>) -> Option<String> {
    if priority.is_some_and(|p| !(1..=3).contains(&p)) {
        return None;
    }
    let (first, tail) = line.split_once('\n').unwrap_or((line, ""));
    let (_, text, ref_id) = parse_checkbox_line_with_ref(first)?;
    let prefix_len = checkbox_marker_offset(first)? + 3;
    let mut updated = first[..prefix_len].to_string();
    let text = without_checkbox_priority(&text);
    if text.is_empty() && priority.is_none() {
        return None;
    }
    if !text.is_empty() {
        updated.push(' ');
        updated.push_str(&text);
    }
    if let Some(p) = priority {
        updated.push_str(&format!(" #p{p}"));
    }
    if let Some(ref_id) = ref_id {
        updated.push_str(" ^");
        updated.push_str(&ref_id);
    }
    if line.contains('\n') {
        updated.push('\n');
        updated.push_str(tail);
    }
    Some(updated)
}

pub fn unflip_checkbox_line(line: &str) -> Option<String> {
    let start = checkbox_marker_offset(line)?;
    if &line[start..start + 3] == "[ ]" {
        return None;
    }
    let mut updated = line.to_string();
    updated.replace_range(start..start + 3, "[ ]");
    Some(updated)
}

pub fn toggle_checkbox_line(line: &str) -> Option<(bool, String)> {
    let (done, _, _) = parse_checkbox_line_with_ref(line.lines().next()?)?;
    if done {
        unflip_checkbox_line(line).map(|line| (false, line))
    } else {
        flip_checkbox_line(line).map(|line| (true, line))
    }
}

pub(crate) fn sort_tasks<T>(tasks: &mut [T], order: &[String], item: impl Fn(&T) -> &CheckboxItem) {
    let positions: HashMap<_, _> = order
        .iter()
        .enumerate()
        .rev()
        .map(|(index, id)| (id.as_str(), index))
        .collect();
    tasks.sort_by_cached_key(|task| {
        let task = item(task);
        (
            task.priority.unwrap_or(4),
            positions
                .get(task.ref_id.as_str())
                .copied()
                .unwrap_or(usize::MAX),
            Reverse(file_date(&task.path)),
            task.line,
        )
    });
}

pub fn list_open_fast(
    reader: &dyn ReadPort,
    opts: CheckboxListOptions,
) -> Result<Vec<CheckboxItem>, CoreError> {
    list_tasks_fast(reader, opts, false)
}

pub(crate) fn list_tasks_fast(
    reader: &dyn ReadPort,
    opts: CheckboxListOptions,
    include_done: bool,
) -> Result<Vec<CheckboxItem>, CoreError> {
    let (mut items, _) = scan_checkboxes(reader, opts.days, include_done, true)?;
    if opts.limit != u32::MAX {
        sort_chronologically(&mut items);
        items.truncate(opts.limit as usize);
    }
    Ok(items)
}

/// List open checkboxes purely from [`ReadPort`] without mutating files on disk.
///
/// Returns `(items, empty_migrated_paths)` for signature compatibility with callers that
/// refresh derived indices; duplicate `^ref` migration runs on mutation paths and via [`migrate_duplicates`].
pub fn list_open(
    reader: &dyn ReadPort,
    _mutator: &dyn MutatePort,
    opts: CheckboxListOptions,
) -> Result<(Vec<CheckboxItem>, Vec<PathBuf>), CoreError> {
    let (mut items, _) = scan_checkboxes(reader, opts.days, false, true)?;
    sort_chronologically(&mut items);
    items.truncate(opts.limit as usize);
    Ok((items, Vec::new()))
}

/// Rewrite duplicate embedded `^ref` identifiers across the notebook so each task has a unique id.
pub fn migrate_duplicates(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
) -> Result<Vec<PathBuf>, CoreError> {
    migrate_duplicate_refs(reader, mutator)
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
    let item = match resolve_item(&open, ref_or_text) {
        Ok(item) => item.clone(),
        Err(CompleteError::NotFound) => resolve_by_entry_docid(reader, &open, ref_or_text)?,
        Err(err) => return Err(err),
    };

    replace_checkbox(reader, mutator, item, migrated, transform)
}

fn resolve_by_entry_docid(
    reader: &dyn ReadPort,
    open: &[CheckboxItem],
    ref_or_text: &str,
) -> Result<CheckboxItem, CompleteError> {
    let Some(hex) = ref_or_text
        .trim()
        .strip_prefix('#')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Err(CompleteError::NotFound);
    };
    let entry = reader
        .read(&ReadRequest::docid(hex, 0))
        .map_err(|_| CompleteError::NotFound)?;
    let matches: Vec<&CheckboxItem> = open
        .iter()
        .filter(|item| {
            item.path == entry.path && item.line >= entry.line_start && item.line <= entry.line_end
        })
        .collect();
    pick_single_match(matches).cloned()
}

pub(crate) fn mutate_checkbox_by_ref(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    ref_id: &str,
    transform: impl FnOnce(&str) -> Option<String>,
) -> Result<(CheckboxItem, String, String, Vec<PathBuf>), CompleteError> {
    let key = ref_id
        .trim()
        .trim_start_matches('#')
        .trim_start_matches('^')
        .to_ascii_lowercase();
    let (items, has_duplicates) = scan_checkboxes(reader, u32::MAX, true, true)?;
    let item = pick_single_match(items.iter().filter(|item| item.ref_id == key).collect())?.clone();
    let (migrated, new_ref) = if has_duplicates {
        migrate_refs(reader, mutator, Some(&item))?
    } else {
        (Vec::new(), None)
    };
    let item = CheckboxItem {
        ref_id: new_ref.unwrap_or(item.ref_id),
        ..item
    };
    replace_checkbox(reader, mutator, item, migrated, transform)
}

pub(crate) fn replace_checkbox_direct(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    item: CheckboxItem,
    transform: impl FnOnce(&str) -> Option<String>,
) -> Result<(CheckboxItem, String, String, Vec<PathBuf>), CompleteError> {
    replace_checkbox(reader, mutator, item, Vec::new(), transform)
}

pub(crate) fn mutate_checkbox_at_hint(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    path: &std::path::Path,
    line: u32,
    exact_key: &str,
    transform: impl FnOnce(&str) -> Option<String>,
) -> Result<(CheckboxItem, String, String, Vec<PathBuf>), CompleteError> {
    let line_res = reader.read(&ReadRequest::line_range(path, line, line, 0))?;
    let old_line = line_res.body;
    let (done, text, persisted_ref) =
        parse_checkbox_line_with_ref(&old_line).ok_or(CompleteError::NotFound)?;
    let actual_ref = persisted_ref
        .map(|id| id.to_ascii_lowercase())
        .unwrap_or_else(|| compute_ref_id(path, line));
    if actual_ref != exact_key {
        return Err(CompleteError::NotFound);
    }
    let new_line = transform(&old_line).ok_or(CompleteError::NotFound)?;
    if old_line != new_line {
        mutator.mutate(&Mutation::ReplaceLine {
            path: path.to_path_buf(),
            line,
            expected: old_line.clone(),
            replacement: new_line.clone(),
        })?;
    }
    let item = CheckboxItem {
        done,
        priority: parse_checkbox_priority(&text),
        text,
        path: path.to_path_buf(),
        line,
        ref_id: actual_ref,
    };
    Ok((item, old_line, new_line, Vec::new()))
}

fn replace_checkbox(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    mut item: CheckboxItem,
    migrated: Vec<PathBuf>,
    transform: impl FnOnce(&str) -> Option<String>,
) -> Result<(CheckboxItem, String, String, Vec<PathBuf>), CompleteError> {
    let line_res = reader.read(&ReadRequest::line_range(
        &item.path, item.line, item.line, 0,
    ))?;
    let old_line = line_res.body;
    let (done, text, persisted_ref) =
        parse_checkbox_line_with_ref(&old_line).ok_or(CompleteError::NotFound)?;
    let actual_ref = persisted_ref
        .map(|id| id.to_ascii_lowercase())
        .unwrap_or_else(|| compute_ref_id(&item.path, item.line));
    if done != item.done || text != item.text || actual_ref != item.ref_id {
        return Err(CoreError::Conflict("task changed since it was listed".into()).into());
    }
    item.ref_id = actual_ref;
    let new_line = transform(&old_line).ok_or(CompleteError::NotFound)?;

    if old_line != new_line {
        mutator.mutate(&Mutation::ReplaceLine {
            path: item.path.clone(),
            line: item.line,
            expected: old_line.clone(),
            replacement: new_line.clone(),
        })?;
    }

    Ok((item, old_line, new_line, migrated))
}

/// Update or append `[[YYYY-MM-DD]]` on an open checkbox line while preserving any trailing `^ref`.
pub fn reschedule_checkbox_line(line: &str, target_date: chrono::NaiveDate) -> Option<String> {
    let trimmed_end = line.trim_end();
    let (_, _, ref_opt) = parse_checkbox_line_with_ref(trimmed_end)?;
    let (head, ref_suffix) = if let Some(ref_id) = ref_opt {
        if let Some(prefix) = strip_persisted_ref_suffix(trimmed_end, &ref_id) {
            (prefix, Some(format!(" {PERSISTED_REF_PREFIX}{ref_id}")))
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
    let (mut items, _) = scan_checkboxes(reader, days, false, false)?;
    sort_chronologically(&mut items);
    items.truncate(limit as usize);
    Ok(items)
}

fn scan_checkboxes(
    reader: &dyn ReadPort,
    days: u32,
    include_done: bool,
    readonly_refs: bool,
) -> Result<(Vec<CheckboxItem>, bool), CoreError> {
    let today = chrono::Local::now().date_naive();
    let cutoff = if days == u32::MAX {
        None
    } else {
        today.checked_sub_signed(chrono::Duration::days(days as i64))
    };
    let mut files: Vec<PathBuf> = reader
        .list_files(None)?
        .into_iter()
        .filter(|path| match file_date(path) {
            Some(date) => cutoff.is_none_or(|c| date >= c),
            None => true,
        })
        .collect();
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut has_duplicates = false;
    if readonly_refs {
        // Match the canonical location chosen by duplicate-ref migration.
        files.sort();
    }

    for file in files {
        let content = reader.read(&ReadRequest::file(&file))?.body;
        let body_start = if is_zettel_content(&content, &file) {
            parse_frontmatter(&content).1
        } else {
            0
        };
        let mut in_fence = false;
        for (i, line) in content.lines().enumerate().skip(body_start) {
            let trimmed = line.trim_start();
            let after_bullet = strip_bullet(trimmed).map_or(trimmed, str::trim_start);
            if after_bullet.starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            if in_fence {
                continue;
            }
            if let Some((done, text, persisted_ref)) = parse_checkbox_line_with_ref(line) {
                let persisted_ref = persisted_ref
                    .map(|id| id.to_ascii_lowercase())
                    .filter(|id| {
                        let unique = !readonly_refs || seen.insert(id.clone());
                        has_duplicates |= !unique;
                        unique
                    });
                if done && !include_done {
                    continue;
                }
                let line_num = (i + 1) as u32;
                items.push(CheckboxItem {
                    done,
                    priority: parse_checkbox_priority(&text),
                    text,
                    path: file.clone(),
                    line: line_num,
                    ref_id: persisted_ref.unwrap_or_else(|| compute_ref_id(&file, line_num)),
                });
            }
        }
    }

    Ok((items, has_duplicates))
}

pub fn sort_chronologically(items: &mut [CheckboxItem]) {
    items.sort_by(|a, b| {
        file_date(&b.path)
            .cmp(&file_date(&a.path))
            .then(a.line.cmp(&b.line))
    });
}

fn migrate_duplicate_refs(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
) -> Result<Vec<PathBuf>, CoreError> {
    migrate_refs(reader, mutator, None).map(|(paths, _)| paths)
}

fn migrate_refs(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    selected: Option<&CheckboxItem>,
) -> Result<(Vec<PathBuf>, Option<String>), CoreError> {
    let mut files = reader.list_files(None)?;
    files.sort();

    let mut seen = HashSet::new();
    let mut edits = Vec::new();
    let mut selected_ref = None;

    for path in files {
        let content = reader.read(&ReadRequest::file(&path))?.body;
        let body_start = if is_zettel_content(&content, &path) {
            parse_frontmatter(&content).1
        } else {
            0
        };
        let mut in_fence = false;
        for (index, line) in content.lines().enumerate().skip(body_start) {
            let trimmed = line.trim_start();
            let after_bullet = strip_bullet(trimmed).map_or(trimmed, str::trim_start);
            if after_bullet.starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            if in_fence {
                continue;
            }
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
            let line_num = (index + 1) as u32;
            if selected.is_some_and(|item| {
                item.ref_id.len() == 6 && item.path == path && item.line == line_num
            }) {
                selected_ref = extract_checkbox_ref(&replacement);
            }
            edits.push(CheckboxRefEdit {
                path: path.clone(),
                line: line_num,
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

    Ok((changed_files, selected_ref))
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
#[allow(clippy::disallowed_methods)]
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
        sub.capture(&CaptureRequest::raw("- [ ] review PR"))
            .unwrap();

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
    fn duplicate_embedded_refs_stay_readonly_during_listing_and_migrate_on_demand() {
        let (sub, _guard) = temp_substrate();
        let checkbox = create_checkbox_ref("- [ ] copied task");
        sub.capture(&CaptureRequest::raw(checkbox.clone())).unwrap();
        sub.capture(&CaptureRequest::raw(checkbox)).unwrap();
        let before_path = sub.list_files(None).unwrap().into_iter().next().unwrap();
        let before_content = fs::read_to_string(&before_path).unwrap();

        let (items, migrated_on_list) =
            list_open(&sub, &sub, CheckboxListOptions::default()).unwrap();

        assert!(migrated_on_list.is_empty());
        assert_eq!(fs::read_to_string(&before_path).unwrap(), before_content);
        assert_eq!(items.len(), 2);
        assert_ne!(items[0].ref_id, items[1].ref_id);

        let migrated = migrate_duplicates(&sub, &sub).unwrap();
        assert_eq!(migrated.len(), 1);
        let (after, _) = list_open(&sub, &sub, CheckboxListOptions::default()).unwrap();
        assert_eq!(after.len(), 2);
        assert_ne!(after[0].ref_id, after[1].ref_id);
        let content = fs::read_to_string(&after[0].path).unwrap();
        assert!(content.contains(&format!("^{}", after[0].ref_id)));
        assert!(content.contains(&format!("^{}", after[1].ref_id)));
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
        assert_eq!(flip_checkbox_line("not a task [ ]"), None);
        assert_eq!(flip_checkbox_line("- [x] already done [ ]"), None);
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
        sub.capture(&CaptureRequest::raw(
            "- [ ] Testing to add a new task /tomorrow ^7f63ddf820bf0744",
        ))
        .unwrap();
        sub.capture(&CaptureRequest::raw(
            "- [ ] Review the SER Data Conversion Plan",
        ))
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
        sub.capture(&CaptureRequest::raw(
            "- [ ] Deploy new analytics pipeline tomorrow",
        ))
        .unwrap();
        let (done_words, _, _, _) = complete(&sub, &sub, "analytics deploy").unwrap();
        assert!(done_words.text.contains("analytics pipeline"));

        // Ambiguous substring returns CompleteError::Ambiguous.
        sub.capture(&CaptureRequest::raw("- [ ] another milk item"))
            .unwrap();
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

    #[test]
    fn complete_resolves_scheduled_task_by_entry_docid() {
        let (sub, _guard) = temp_substrate();
        let rec = sub
            .capture(&CaptureRequest::raw(
                "- [ ] scheduled follow up [[2026-12-08]] ^a1b2c3d4e5f60718",
            ))
            .unwrap();
        // Completing by entry #docid works even when docid != checkbox ^ref.
        assert_ne!(rec.docid, "a1b2c3");
        let (done_item, _, _, _) = complete(&sub, &sub, &format!("#{}", rec.docid)).unwrap();
        assert_eq!(done_item.ref_id, "a1b2c3d4e5f60718");
        assert!(list_open(&sub, &sub, CheckboxListOptions::default())
            .unwrap()
            .0
            .is_empty());
    }

    #[test]
    fn convert_trailing_todo_handles_single_multiline_and_edge_cases() {
        assert_eq!(
            convert_trailing_todo("Follow up with Sarah /todo").as_deref(),
            Some("[ ] Follow up with Sarah")
        );
        assert_eq!(
            convert_trailing_todo("- Follow up with Sarah /TODO  ").as_deref(),
            Some("[ ] Follow up with Sarah")
        );
        assert_eq!(
            convert_trailing_todo("[ ] Already /todo").as_deref(),
            Some("[ ] Already")
        );
        assert_eq!(
            convert_trailing_todo("[x] Done /todo").as_deref(),
            Some("[x] Done")
        );
        assert_eq!(
            convert_trailing_todo("Line 1\nLine 2 /todo").as_deref(),
            Some("[ ] Line 1\nLine 2")
        );
        assert_eq!(
            convert_trailing_todo("Line 1\n/todo").as_deref(),
            Some("[ ] Line 1")
        );
        assert_eq!(convert_trailing_todo("https://example.com/todo"), None);
        assert_eq!(convert_trailing_todo("src/todo"), None);
        assert_eq!(convert_trailing_todo("/todo"), None);
        assert_eq!(convert_trailing_todo("//note /todo"), None);
        assert!(has_trailing_todo("Follow up /todo"));
        assert!(!has_trailing_todo("https://example.com/todo"));
    }

    #[test]
    fn priority_uses_the_first_standalone_tag() {
        assert_eq!(parse_checkbox_priority("ship #p1"), Some(1));
        assert_eq!(parse_checkbox_priority("ship #P2 #p1"), Some(2));
        assert_eq!(parse_checkbox_priority("ship\t#p3"), Some(3));
        assert_eq!(parse_checkbox_priority("ship #p1, then deploy"), Some(1));
        assert_eq!(
            without_checkbox_priority("ship #p1, then deploy"),
            "ship, then deploy"
        );
        assert_eq!(
            without_checkbox_priority("review [[Project  Name]] #p2"),
            "review [[Project  Name]]"
        );
        assert_eq!(parse_checkbox_priority("#p10 #p1-foo foo#p1 #p0 #p4"), None);
    }

    #[test]
    fn checkbox_priority_and_toggle_preserve_markdown_details() {
        let open = "  * [ ] ship [[2026-12-07]] #P3  #p2 ^ABCDEF0123456789";
        let raised = "  * [ ] ship [[2026-12-07]] #p1 ^ABCDEF0123456789";
        assert_eq!(
            set_checkbox_priority_line(open, Some(1)).as_deref(),
            Some(raised)
        );
        assert_eq!(
            set_checkbox_priority_line(raised, None).as_deref(),
            Some("  * [ ] ship [[2026-12-07]] ^ABCDEF0123456789")
        );
        assert_eq!(
            set_checkbox_priority_line("- [x] ship\n  - child", Some(2)).as_deref(),
            Some("- [x] ship #p2\n  - child")
        );
        assert_eq!(set_checkbox_priority_line(open, Some(4)), None);
        assert_eq!(set_checkbox_priority_line("- ordinary", Some(1)), None);
        let checked = "  * [x] ship [[2026-12-07]] #p1 ^ABCDEF0123456789";
        let checked_upper = "  * [X] ship [[2026-12-07]] #p1 ^ABCDEF0123456789";
        assert_eq!(toggle_checkbox_line(raised), Some((true, checked.into())));
        assert_eq!(toggle_checkbox_line(checked), Some((false, raised.into())));
        assert_eq!(unflip_checkbox_line(checked_upper).as_deref(), Some(raised));
        assert_eq!(unflip_checkbox_line(raised), None);
        assert_eq!(toggle_checkbox_line("not a task [ ]"), None);
    }

    #[test]
    fn priority_precedes_manual_order_then_date_and_line() {
        let task = |ref_id: &str, priority, date, line| CheckboxItem {
            ref_id: ref_id.into(),
            text: ref_id.into(),
            done: false,
            priority,
            path: PathBuf::from(date),
            line,
        };
        let mut tasks = [
            task("unprioritized", None, "2026-12-07.md", 1),
            task("late line", Some(1), "2026-12-07.md", 14),
            task("older", Some(1), "2026-11-03.md", 4),
            task("first line", Some(1), "2026-12-07.md", 5),
            task("manual", Some(1), "2025-02-01.md", 1),
            task("second tier", Some(2), "2026-12-07.md", 2),
        ];
        sort_tasks(
            &mut tasks,
            &["unprioritized".into(), "manual".into()],
            |task| task,
        );
        assert_eq!(
            tasks.each_ref().map(|task| task.ref_id.as_str()),
            [
                "manual",
                "first line",
                "late line",
                "older",
                "second tier",
                "unprioritized"
            ]
        );
    }
}
