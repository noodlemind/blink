use std::fs;

use crate::capture::fallback::read_fallback_lines;
use crate::index::reindex::{flush_queue_to_store, reindex_notebook};
use crate::index::store::Store;
use crate::storage::archive::rotate_daily_files;
use crate::storage::paths::Paths;

use super::types::DoctorReport;

pub fn doctor(paths: &Paths) -> Result<DoctorReport, Box<dyn std::error::Error>> {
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

    let mut flushed_queue = 0u32;
    if queue_len > 0 {
        flushed_queue = flush_queue_to_store(paths)?;
    }

    let archived_files = rotate_daily_files(paths, paths.config().archive_after_days)?;

    Ok(DoctorReport {
        home: paths.root.clone(),
        notebook: paths.active_notebook.clone(),
        index_path: paths.index_db(),
        doc_count,
        index_exists,
        queue_pending: queue_len,
        fallback_pending: fallback.len(),
        flushed_queue,
        archived_files,
        suggest_reindex: !index_exists || doc_count == 0,
        suggest_flush: !fallback.is_empty(),
    })
}

pub fn reindex(paths: &Paths) -> Result<u32, Box<dyn std::error::Error>> {
    let total = reindex_notebook(paths)?;
    Ok(total)
}
