use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Duration, Local, NaiveDate};
use sha2::{Digest, Sha256};

use crate::engine::types::CheckboxItem;
use crate::storage::paths::Paths;

const PERSISTED_REF_PREFIX: &str = "^";
const PERSISTED_REF_LEN: usize = 16;
static REF_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) struct CheckboxRefEdit {
    pub path: PathBuf,
    pub line: u32,
    pub expected: String,
    pub replacement: String,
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
    format!(
        "{} {}{}",
        without_ref.trim_end(),
        PERSISTED_REF_PREFIX,
        new_ref_id(line)
    )
}

/// Remove Blink's embedded task identity from human-facing search output.
/// The marker remains in the Markdown file and indexed body.
pub fn hide_checkbox_ref(line: &str) -> String {
    let trimmed = line.trim_end();
    let Some((_, _, Some(ref_id))) = parse_checkbox_line_with_ref(trimmed) else {
        return line.to_string();
    };
    let suffix = format!(" {PERSISTED_REF_PREFIX}{ref_id}");
    trimmed.strip_suffix(&suffix).unwrap_or(trimmed).to_string()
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

/// Plan compare-and-swap edits for copied task lines that share an identity.
/// The first occurrence retains the original ID; later occurrences get new IDs.
pub(crate) fn duplicate_checkbox_ref_edits(
    paths: &Paths,
) -> std::io::Result<Vec<CheckboxRefEdit>> {
    paths.ensure_dirs()?;
    let mut files: Vec<PathBuf> = fs::read_dir(&paths.active_notebook)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .collect();
    files.sort();

    let mut seen = HashSet::new();
    let mut edits = Vec::new();
    for path in files {
        let content = fs::read_to_string(&path)?;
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
    Ok(edits)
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

/// Normalize ambient capture text (`[ ] label` or `- [ ] label`) to `- [ ] label`.
pub fn normalize_checkbox_capture(text: &str) -> Option<String> {
    let t = text.trim();
    if let Some(label) = t.strip_prefix("[ ]") {
        let label = label.trim();
        if !label.is_empty() {
            return Some(format!("- [ ] {label}"));
        }
        return None;
    }
    let rest = t.strip_prefix('-')?;
    let rest = rest.trim_start();
    let label = rest.strip_prefix("[ ]")?.trim();
    if label.is_empty() {
        return None;
    }
    Some(format!("- [ ] {label}"))
}

pub fn scan_open_checkboxes(
    paths: &Paths,
    days: u32,
    limit: u32,
) -> std::io::Result<Vec<CheckboxItem>> {
    paths.ensure_dirs()?;
    let notebook = &paths.active_notebook;
    let mut files: Vec<PathBuf> = fs::read_dir(notebook)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .filter(|p| file_within_days(p, days))
        .collect();

    files.sort_by_key(|p| std::cmp::Reverse(file_date(p)));

    let mut items = Vec::new();
    for file in files {
        let content = fs::read_to_string(&file)?;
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

fn file_within_days(path: &Path, days: u32) -> bool {
    match file_date(path) {
        Some(date) => {
            let today = Local::now().date_naive();
            if date > today {
                return false;
            }
            // `checked_sub_signed` returns None when the window is so large it
            // underflows the representable date range — treat that as unbounded.
            match today.checked_sub_signed(Duration::days(days as i64)) {
                Some(cutoff) => date >= cutoff,
                None => true,
            }
        }
        None => false,
    }
}

fn file_date(path: &Path) -> Option<NaiveDate> {
    let name = path.file_name()?.to_str()?;
    let date_str = name.strip_suffix(".md")?;
    NaiveDate::parse_from_str(date_str, "%Y-%m-%d").ok()
}

/// Flip an open checkbox line to done, preserving indentation and bullet style.
pub fn flip_checkbox_line(line: &str) -> Option<String> {
    let idx = line.find("[ ]")?;
    let mut flipped = line.to_string();
    flipped.replace_range(idx..idx + 3, "[x]");
    Some(flipped)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            normalize_checkbox_capture("[ ] buy milk"),
            Some("- [ ] buy milk".into())
        );
        assert_eq!(
            normalize_checkbox_capture("- [ ] buy milk"),
            Some("- [ ] buy milk".into())
        );
        assert!(normalize_checkbox_capture("buy milk").is_none());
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
}
