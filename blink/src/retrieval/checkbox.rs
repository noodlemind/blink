use std::fs;
use std::path::{Path, PathBuf};

use chrono::{Duration, Local, NaiveDate};
use sha2::{Digest, Sha256};

use crate::engine::types::CheckboxItem;
use crate::storage::paths::Paths;

/// Parse a markdown line for a GFM checkbox. Returns `(done, label)`.
///
/// Returns `None` for non-checkbox lines and for checkboxes with an empty label.
pub fn parse_checkbox_line(line: &str) -> Option<(bool, String)> {
    let after_bullet = strip_bullet(line.trim())?.trim_start();

    if let Some(label) = after_bullet.strip_prefix("[ ]") {
        let label = label.trim();
        if label.is_empty() {
            return None;
        }
        return Some((false, label.to_string()));
    }

    if let Some(label) = after_bullet
        .strip_prefix("[x]")
        .or_else(|| after_bullet.strip_prefix("[X]"))
    {
        let label = label.trim();
        if label.is_empty() {
            return None;
        }
        return Some((true, label.to_string()));
    }

    None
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
            if let Some((false, text)) = parse_checkbox_line(line) {
                let line_num = (i + 1) as u32;
                items.push(CheckboxItem {
                    text,
                    path: file.clone(),
                    line: line_num,
                    ref_id: compute_ref_id(&file, line_num),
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
