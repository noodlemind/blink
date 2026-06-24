use std::env;

use blink::capture::append::append_entry;
use blink::index::reindex::{flush_queue_to_store, reindex_notebook};
use blink::retrieval::engine::search;
use blink::storage::paths::Paths;

fn temp_paths() -> (Paths, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    env::set_var("BLINK_HOME", dir.path());
    let paths = Paths::new();
    (paths, dir)
}

#[test]
fn capture_and_recall() {
    let (paths, _guard) = temp_paths();
    append_entry(&paths, "kubernetes deployment").unwrap();
    append_entry(&paths, "lunch at cafe").unwrap();
    flush_queue_to_store(&paths).unwrap();

    let results = search(&paths, "kubernetes", 5, false, false).unwrap();
    assert!(!results.is_empty());
    assert!(results[0].display.to_lowercase().contains("kubernetes"));
}

#[test]
fn reindex_from_markdown() {
    let (paths, _guard) = temp_paths();
    append_entry(&paths, "standup notes").unwrap();
    let total = reindex_notebook(&paths).unwrap();
    assert!(total >= 1);

    let results = search(&paths, "standup", 5, false, false).unwrap();
    assert!(!results.is_empty());
}
