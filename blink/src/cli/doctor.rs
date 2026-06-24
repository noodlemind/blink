use std::fs;

use crate::capture::fallback::read_fallback_lines;
use crate::index::reindex::{flush_queue_to_store, reindex_notebook};
use crate::index::store::Store;
use crate::storage::archive::rotate_daily_files;
use crate::storage::paths::Paths;

pub fn run(paths: &Paths) -> Result<(), Box<dyn std::error::Error>> {
    paths.ensure_dirs()?;

    let queue_len = if paths.index_queue().exists() {
        fs::read_to_string(paths.index_queue())?
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count()
    } else {
        0
    };

    let index_exists = paths.index_db().exists();
    let doc_count = if index_exists {
        Store::open(&paths.index_db())?.count().unwrap_or(0)
    } else {
        0
    };

    let fallback = read_fallback_lines(&paths.fallback_queue())?;

    println!("blink doctor");
    println!("  home: {}", paths.root.display());
    println!("  notebook: {}", paths.active_notebook.display());
    println!("  index: {} ({doc_count} entries)", paths.index_db().display());
    println!("  index queue: {queue_len} pending");
    println!("  fallback queue: {} pending", fallback.len());

    if !index_exists || doc_count == 0 {
        println!("  suggestion: run `blink reindex`");
    }

    if queue_len > 0 {
        let flushed = flush_queue_to_store(paths)?;
        println!("  flushed {flushed} queued index entries");
    }

    if !fallback.is_empty() {
        println!("  suggestion: run `blink flush`");
    }

    let archived = rotate_daily_files(paths, paths.config().archive_after_days)?;
    if archived > 0 {
        println!("  archived {archived} daily files older than {} days", paths.config().archive_after_days);
    }

    Ok(())
}

pub fn run_reindex(paths: &Paths) -> Result<(), Box<dyn std::error::Error>> {
    let total = reindex_notebook(paths)?;
    println!("\u{2713} reindexed {total} entries");
    Ok(())
}
