use blink_core::markdown::parse_entries;
use blink_core::{ReadPort, ReadRequest};

use crate::engine::types::DoctorReport;

use super::archive::rotate_daily_files;
use super::fallback::read_fallback_lines;
use super::paths::AppPaths;
use super::session::list_recovery_files;

#[cfg(feature = "sqlite-index")]
pub fn doctor(
    paths: &AppPaths,
    reader: &dyn ReadPort,
    index: &blink_index_sqlite::SqliteIndex,
) -> Result<DoctorReport, Box<dyn std::error::Error>> {
    use blink_core::DerivedIndex;

    paths.ensure_dirs()?;
    let index_exists = index.is_available();
    let doc_count = if index_exists {
        index.entry_count().unwrap_or(0)
    } else {
        0
    };
    let fallback = read_fallback_lines(&paths.fallback_queue())?;
    let recovery = list_recovery_files(paths)?;
    let archived_files = rotate_daily_files(paths, paths.config().archive_after_days)?;
    if archived_files > 0 && index_exists {
        let _ = index.sync(reader);
    }
    let doc_count = if index_exists {
        index.entry_count().unwrap_or(doc_count)
    } else {
        doc_count
    };
    let has_markdown_entries = !reader.list_files(None)?.is_empty();

    Ok(DoctorReport {
        home: paths.root.clone(),
        notebook: paths.active_notebook.clone(),
        index_path: paths.index_db(),
        doc_count,
        index_exists,
        queue_pending: 0,
        fallback_pending: fallback.len(),
        recovery_pending: recovery.len(),
        flushed_queue: 0,
        archived_files,
        suggest_reindex: has_markdown_entries && (!index_exists || doc_count == 0),
        suggest_flush: !fallback.is_empty(),
    })
}

#[cfg(not(feature = "sqlite-index"))]
pub fn doctor(
    paths: &AppPaths,
    reader: &dyn ReadPort,
) -> Result<DoctorReport, Box<dyn std::error::Error>> {
    paths.ensure_dirs()?;
    let doc_count = count_markdown_entries(reader)?;
    let fallback = read_fallback_lines(&paths.fallback_queue())?;
    let recovery = list_recovery_files(paths)?;
    let archived_files = rotate_daily_files(paths, paths.config().archive_after_days)?;

    Ok(DoctorReport {
        home: paths.root.clone(),
        notebook: paths.active_notebook.clone(),
        index_path: paths.index_db(),
        doc_count,
        index_exists: false,
        queue_pending: 0,
        fallback_pending: fallback.len(),
        recovery_pending: recovery.len(),
        flushed_queue: 0,
        archived_files,
        suggest_reindex: false,
        suggest_flush: !fallback.is_empty(),
    })
}

#[cfg(feature = "sqlite-index")]
pub fn reindex(
    reader: &dyn ReadPort,
    index: &blink_index_sqlite::SqliteIndex,
) -> Result<u32, Box<dyn std::error::Error>> {
    use blink_core::DerivedIndex;
    Ok(index.rebuild(reader)?)
}

#[cfg(not(feature = "sqlite-index"))]
pub fn reindex(reader: &dyn ReadPort) -> Result<u32, Box<dyn std::error::Error>> {
    count_markdown_entries(reader)
}

#[cfg_attr(feature = "sqlite-index", allow(dead_code))]
fn count_markdown_entries(reader: &dyn ReadPort) -> Result<u32, Box<dyn std::error::Error>> {
    let mut total = 0u32;
    for file in reader.list_files(None)? {
        let content = reader.read(&ReadRequest::file(&file))?.body;
        total += parse_entries(&content, &file).len() as u32;
    }
    Ok(total)
}
