use std::collections::HashMap;

use blink_core::frontmatter::parse_yaml_frontmatter;
#[cfg(not(feature = "sqlite-index"))]
use blink_core::markdown::parse_entries;
use blink_core::{ReadPort, ReadRequest};

use crate::engine::types::{DoctorIssue, DoctorReport, DoctorSeverity, DoctorVerification};

use super::archive::rotate_daily_files;
use super::fallback::read_fallback_lines;
use super::paths::AppPaths;
use super::session::list_recovery_files;
use super::wal;

#[cfg(feature = "sqlite-index")]
pub fn doctor(
    paths: &AppPaths,
    reader: &dyn ReadPort,
    index: &blink_index_sqlite::SqliteIndex,
) -> Result<DoctorReport, Box<dyn std::error::Error>> {
    doctor_with_options(paths, reader, index, false)
}

#[cfg(feature = "sqlite-index")]
pub fn doctor_with_options(
    paths: &AppPaths,
    reader: &dyn ReadPort,
    index: &blink_index_sqlite::SqliteIndex,
    verify: bool,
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
    let verification = if verify {
        Some(run_verification(paths, reader, Some(index))?)
    } else {
        None
    };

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
        verification,
    })
}

#[cfg(not(feature = "sqlite-index"))]
pub fn doctor(
    paths: &AppPaths,
    reader: &dyn ReadPort,
) -> Result<DoctorReport, Box<dyn std::error::Error>> {
    doctor_with_options(paths, reader, false)
}

#[cfg(not(feature = "sqlite-index"))]
pub fn doctor_with_options(
    paths: &AppPaths,
    reader: &dyn ReadPort,
    verify: bool,
) -> Result<DoctorReport, Box<dyn std::error::Error>> {
    paths.ensure_dirs()?;
    let fallback = read_fallback_lines(&paths.fallback_queue())?;
    let recovery = list_recovery_files(paths)?;
    let archived_files = rotate_daily_files(paths, paths.config().archive_after_days)?;
    let doc_count = count_markdown_entries(reader)?;
    let verification = if verify {
        Some(run_verification(paths, reader)?)
    } else {
        None
    };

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
        verification,
    })
}

#[cfg(feature = "sqlite-index")]
fn run_verification(
    paths: &AppPaths,
    reader: &dyn ReadPort,
    index: Option<&blink_index_sqlite::SqliteIndex>,
) -> Result<DoctorVerification, Box<dyn std::error::Error>> {
    run_verification_common(paths, reader, |r| match index {
        Some(idx) => match idx.verify_against(r) {
            Ok(mismatches) => Ok(mismatches),
            Err(err) => Ok(vec![(
                paths.index_db().display().to_string(),
                format!("index verification failed: {err}"),
            )]),
        },
        None => Ok(Vec::new()),
    })
}

#[cfg(not(feature = "sqlite-index"))]
fn run_verification(
    paths: &AppPaths,
    reader: &dyn ReadPort,
) -> Result<DoctorVerification, Box<dyn std::error::Error>> {
    run_verification_common(paths, reader, |_| Ok(Vec::new()))
}

fn run_verification_common<F>(
    paths: &AppPaths,
    reader: &dyn ReadPort,
    check_index: F,
) -> Result<DoctorVerification, Box<dyn std::error::Error>>
where
    F: FnOnce(&dyn ReadPort) -> Result<Vec<(String, String)>, Box<dyn std::error::Error>>,
{
    let mut issues: Vec<DoctorIssue> = Vec::new();
    let files = reader.list_files(None)?;
    let checked_files = files.len();

    let mut seen_ids: HashMap<String, String> = HashMap::new();
    let mut duplicate_ids = 0usize;

    for file in &files {
        let rel = paths
            .notebook_paths()
            .rel_path(file)
            .unwrap_or_else(|_| file.display().to_string());
        match reader.read(&ReadRequest::file(file)) {
            Ok(read_res) => {
                let fm = parse_yaml_frontmatter(&read_res.body);
                if let Some(id) = fm.id() {
                    if let Some(prev_rel) = seen_ids.get(&id) {
                        duplicate_ids += 1;
                        issues.push(DoctorIssue {
                            code: "E_DUPLICATE_ID".into(),
                            severity: DoctorSeverity::Error,
                            message: format!(
                                "duplicate frontmatter id `{id}` (also in {prev_rel})"
                            ),
                            path: Some(rel),
                        });
                    } else {
                        seen_ids.insert(id, rel);
                    }
                }
            }
            Err(err) => {
                issues.push(DoctorIssue {
                    code: "E_UNREADABLE_FILE".into(),
                    severity: DoctorSeverity::Error,
                    message: format!("failed to read Markdown file: {err}"),
                    path: Some(rel),
                });
            }
        }
    }

    let mut pending_wal_entries = 0usize;
    match wal::load_wal(paths.cache_dir()) {
        Ok(entries) => {
            for entry in entries {
                if !entry.is_terminal() {
                    pending_wal_entries += 1;
                    issues.push(DoctorIssue {
                        code: "E_WAL_PENDING".into(),
                        severity: DoctorSeverity::Error,
                        message: format!(
                            "non-terminal WAL entry `{}` in state `{}` ({} -> {})",
                            entry.op_id(),
                            entry.state_name(),
                            entry.meta.old_rel,
                            entry.meta.new_rel
                        ),
                        path: Some(wal::wal_path(paths.cache_dir()).display().to_string()),
                    });
                }
            }
        }
        Err(err) => {
            issues.push(DoctorIssue {
                code: "E_WAL_CORRUPT".into(),
                severity: DoctorSeverity::Error,
                message: format!("corrupt ops_wal.json: {err}"),
                path: Some(wal::wal_path(paths.cache_dir()).display().to_string()),
            });
        }
    }

    let mismatches = check_index(reader)?;
    let index_mismatches = mismatches.len();
    for (p, reason) in mismatches {
        issues.push(DoctorIssue {
            code: "E_INDEX_DRIFT".into(),
            severity: DoctorSeverity::Error,
            message: reason,
            path: Some(p),
        });
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(paths.cache_dir()) {
            let mode = meta.permissions().mode() & 0o777;
            if mode & 0o022 != 0 {
                issues.push(DoctorIssue {
                    code: "E_CACHE_PERMS".into(),
                    severity: DoctorSeverity::Error,
                    message: format!(
                        "cache directory permissions {:o} are group/world writable",
                        mode
                    ),
                    path: Some(paths.cache_dir().display().to_string()),
                });
            }
        }
    }

    let ok = issues.iter().all(|i| i.severity != DoctorSeverity::Error);
    Ok(DoctorVerification {
        ok,
        checked_files,
        duplicate_ids,
        pending_wal_entries,
        index_mismatches,
        issues,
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

#[cfg(not(feature = "sqlite-index"))]
fn count_markdown_entries(reader: &dyn ReadPort) -> Result<u32, Box<dyn std::error::Error>> {
    let mut total = 0u32;
    for file in reader.list_files(None)? {
        let content = reader.read(&ReadRequest::file(&file))?.body;
        total += parse_entries(&content, &file).len() as u32;
    }
    Ok(total)
}
