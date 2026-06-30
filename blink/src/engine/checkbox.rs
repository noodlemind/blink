use std::fmt;
use std::fs;

use crate::index::reindex_file::reindex_file;
use crate::retrieval::checkbox::{
    flip_checkbox_line, normalize_checkbox_capture, scan_open_checkboxes,
};
use crate::storage::edit::replace_line;
use crate::storage::paths::Paths;

use super::types::{CheckboxItem, CheckboxListOptions};

#[derive(Debug)]
pub enum CompleteError {
    NotFound,
    Ambiguous(Vec<CheckboxItem>),
}

impl fmt::Display for CompleteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => write!(f, "no match"),
            Self::Ambiguous(_) => write!(f, "ambiguous · use #ref"),
        }
    }
}

impl std::error::Error for CompleteError {}

pub fn list_open(paths: &Paths, opts: CheckboxListOptions) -> std::io::Result<Vec<CheckboxItem>> {
    scan_open_checkboxes(paths, opts.days, opts.limit)
}

pub fn complete(paths: &Paths, ref_or_text: &str) -> Result<(), CompleteError> {
    let open = scan_open_checkboxes(paths, CheckboxListOptions::default().days, u32::MAX)
        .map_err(|_| CompleteError::NotFound)?;
    let item = resolve_item(&open, ref_or_text)?;

    let content = fs::read_to_string(&item.path).map_err(|_| CompleteError::NotFound)?;
    let line_content = content
        .lines()
        .nth(item.line.saturating_sub(1) as usize)
        .ok_or(CompleteError::NotFound)?;

    let flipped = flip_checkbox_line(line_content).ok_or(CompleteError::NotFound)?;
    replace_line(paths, &item.path, item.line, &flipped).map_err(|_| CompleteError::NotFound)?;
    let _ = reindex_file(paths, &item.path);
    Ok(())
}

pub fn ambiguous_matches(paths: &Paths, ref_or_text: &str) -> Vec<CheckboxItem> {
    let open = scan_open_checkboxes(paths, CheckboxListOptions::default().days, u32::MAX)
        .unwrap_or_default();
    let needle = ref_or_text.trim().to_ascii_lowercase();
    open.into_iter()
        .filter(|item| item.text.to_ascii_lowercase() == needle)
        .collect()
}

fn resolve_item<'a>(
    open: &'a [CheckboxItem],
    ref_or_text: &str,
) -> Result<&'a CheckboxItem, CompleteError> {
    let trimmed = ref_or_text.trim();
    let ref_key = trimmed.trim_start_matches('#');

    if looks_like_ref(ref_key) {
        return open
            .iter()
            .find(|item| item.ref_id == ref_key)
            .ok_or(CompleteError::NotFound);
    }

    let needle = trimmed.to_ascii_lowercase();
    let matches: Vec<&CheckboxItem> = open
        .iter()
        .filter(|item| item.text.to_ascii_lowercase() == needle)
        .collect();

    match matches.len() {
        0 => Err(CompleteError::NotFound),
        1 => Ok(matches[0]),
        _ => Err(CompleteError::Ambiguous(
            matches.into_iter().cloned().collect(),
        )),
    }
}

fn looks_like_ref(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit())
}

mod tests {
    use super::*;
    use crate::engine::capture::{capture, capture_raw};

    fn temp_paths() -> (Paths, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (Paths::from_home(dir.path().to_path_buf()), dir)
    }

    #[test]
    fn list_and_complete_by_label() {
        let (paths, _guard) = temp_paths();
        capture_raw(&paths, "- [ ] buy milk").unwrap();
        capture_raw(&paths, "- [ ] review PR").unwrap();

        let items = list_open(&paths, CheckboxListOptions::default()).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().any(|i| i.text == "buy milk"));

        complete(&paths, "buy milk").unwrap();

        let after = list_open(&paths, CheckboxListOptions::default()).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].text, "review PR");

        let content = fs::read_to_string(&items[0].path).unwrap();
        assert!(content.contains("- [x] buy milk"));
    }

    #[test]
    fn complete_ambiguous_requires_ref() {
        let (paths, _guard) = temp_paths();
        capture(&paths, "context one").unwrap();
        capture_raw(&paths, "- [ ] task").unwrap();
        capture_raw(&paths, "- [ ] task").unwrap();

        let err = complete(&paths, "task").unwrap_err();
        assert!(matches!(err, CompleteError::Ambiguous(_)));
    }
}
