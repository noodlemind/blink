use std::fmt;
use std::fs;

use crate::index::reindex_file::reindex_file;
use crate::retrieval::checkbox::{flip_checkbox_line, scan_open_checkboxes};
use crate::storage::edit::replace_line;
use crate::storage::paths::Paths;

use super::types::{CheckboxItem, CheckboxListOptions};

#[derive(Debug)]
pub enum CompleteError {
    NotFound,
    Ambiguous(Vec<CheckboxItem>),
    Io(std::io::Error),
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

impl From<std::io::Error> for CompleteError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

pub fn list_open(paths: &Paths, opts: CheckboxListOptions) -> std::io::Result<Vec<CheckboxItem>> {
    scan_open_checkboxes(paths, opts.days, opts.limit)
}

pub fn complete(paths: &Paths, ref_or_text: &str) -> Result<(), CompleteError> {
    // Completion scans every file regardless of age, so an item that is too old
    // to show in the default `todo` list can still be completed.
    let open = scan_open_checkboxes(paths, u32::MAX, u32::MAX)?;
    let item = resolve_item(&open, ref_or_text)?;

    let content = fs::read_to_string(&item.path)?;
    let line_content = content
        .lines()
        .nth(item.line.saturating_sub(1) as usize)
        .ok_or(CompleteError::NotFound)?;

    let flipped = flip_checkbox_line(line_content).ok_or(CompleteError::NotFound)?;
    replace_line(paths, &item.path, item.line, line_content, &flipped)?;
    if let Err(err) = reindex_file(paths, &item.path) {
        eprintln!("blink: warning: index update failed (run `blink reindex`): {err}");
    }
    Ok(())
}

pub fn ambiguous_matches(paths: &Paths, ref_or_text: &str) -> Vec<CheckboxItem> {
    let open = scan_open_checkboxes(paths, u32::MAX, u32::MAX).unwrap_or_default();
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

    // A leading `#` is the only way to address an item by ref id; everything
    // else is matched as label text (so all-hex labels like "cafe" still work).
    if let Some(ref_key) = trimmed.strip_prefix('#') {
        let ref_key = ref_key.trim().to_ascii_lowercase();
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

#[cfg(test)]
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

    #[test]
    fn complete_by_hex_like_label() {
        let (paths, _guard) = temp_paths();
        capture_raw(&paths, "- [ ] cafe").unwrap();
        capture_raw(&paths, "- [ ] dead").unwrap();

        // "cafe" is all hex but is a plain label, not a #ref — complete it by text.
        complete(&paths, "cafe").unwrap();

        let after = list_open(&paths, CheckboxListOptions::default()).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].text, "dead");
    }

    #[test]
    fn complete_uppercase_ref() {
        let (paths, _guard) = temp_paths();
        capture_raw(&paths, "- [ ] ship it").unwrap();
        let open = list_open(&paths, CheckboxListOptions::default()).unwrap();
        let ref_id = open[0].ref_id.clone();

        // A #ref typed in uppercase must still resolve (ref ids are lowercase hex).
        complete(&paths, &format!("#{}", ref_id.to_ascii_uppercase())).unwrap();

        assert!(list_open(&paths, CheckboxListOptions::default())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn complete_item_older_than_default_window() {
        let (paths, _guard) = temp_paths();
        paths.ensure_dirs().unwrap();
        // A daily file dated 45 days ago — older than the 30-day default list window.
        let old = (chrono::Local::now().date_naive() - chrono::Duration::days(45))
            .format("%Y-%m-%d")
            .to_string();
        let file = paths.active_notebook.join(format!("{old}.md"));
        fs::write(&file, "- [ ] ancient task\n").unwrap();

        complete(&paths, "ancient task").unwrap();

        let content = fs::read_to_string(&file).unwrap();
        assert!(content.contains("- [x] ancient task"));
    }
}
