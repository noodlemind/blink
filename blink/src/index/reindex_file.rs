use std::fs;
use std::path::Path;

use crate::index::reindex::{file_date_iso, parse_markdown_entries};
use crate::index::store::{IndexNote, Store};
use crate::storage::paths::Paths;

/// Re-index all entries from a single markdown file (delete old rows first).
pub fn reindex_file(paths: &Paths, file: &Path) -> Result<u32, Box<dyn std::error::Error>> {
    let store = Store::open(&paths.index_db())?;
    let path_str = file.to_string_lossy().to_string();
    store.delete_by_path(&path_str)?;

    if !file.exists() {
        return Ok(0);
    }

    let content = fs::read_to_string(file)?;
    let file_entries = parse_markdown_entries(&content);
    let created_at = file_date_iso(file);

    let mut total = 0u32;
    for entry in file_entries {
        store.index_note(IndexNote {
            path: path_str.clone(),
            title: entry.title,
            body: entry.body,
            line_start: entry.line_start,
            line_end: entry.line_end,
            created_at: created_at.clone(),
        })?;
        total += 1;
    }
    Ok(total)
}
