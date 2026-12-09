use std::fs;
use std::path::{Path, PathBuf};

use blink_core::lock::FileLock;
use blink_core::markdown::file_date;
use blink_core::paths::sidecar_path;
use chrono::Local;

use super::paths::AppPaths;

fn unique_archive_dest(archive_dir: &Path, filename: &str) -> (PathBuf, String) {
    let candidate = archive_dir.join(filename);
    if !candidate.exists() {
        return (candidate, filename.to_string());
    }
    let stem = filename.strip_suffix(".md").unwrap_or(filename);
    for idx in 1u32.. {
        let alt_name = format!("{stem}-{idx}.md");
        let alt_path = archive_dir.join(&alt_name);
        if !alt_path.exists() {
            return (alt_path, alt_name);
        }
    }
    unreachable!()
}

/// Move daily markdown files older than `days` into `notebooks/<name>/archive/`.
pub fn rotate_daily_files(paths: &AppPaths, days: u32) -> std::io::Result<u32> {
    let notebook = &paths.active_notebook;
    if !notebook.exists() {
        return Ok(0);
    }
    let _lock = FileLock::acquire(&paths.notebook_paths().lock_file())?;
    let archive_dir = notebook.join("archive");
    fs::create_dir_all(&archive_dir)?;

    let cutoff = Local::now().date_naive() - chrono::Duration::days(days as i64);
    let mut moved = 0u32;

    for entry in fs::read_dir(notebook)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.ends_with(".md") {
            continue;
        }
        let Some(date) = file_date(&path) else {
            continue;
        };
        if date >= cutoff {
            continue;
        }
        let (dest, dest_name) = unique_archive_dest(&archive_dir, name);
        fs::rename(&path, &dest)?;
        let sidecar = sidecar_path(&path);
        if sidecar.exists() {
            let sidecar_name = format!("{dest_name}.offset");
            fs::rename(&sidecar, archive_dir.join(sidecar_name))?;
        }
        moved += 1;
    }

    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotate_daily_files_uses_local_date_and_avoids_overwriting_existing_archive() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(dir.path().to_path_buf());
        paths.ensure_dirs().unwrap();
        let archive_dir = paths.active_notebook.join("archive");
        fs::create_dir_all(&archive_dir).unwrap();

        let old_date = (Local::now().date_naive() - chrono::Duration::days(40))
            .format("%Y-%m-%d")
            .to_string();
        let recent_date = (Local::now().date_naive() - chrono::Duration::days(2))
            .format("%Y-%m-%d")
            .to_string();

        let existing_archive = archive_dir.join(format!("{old_date}.md"));
        fs::write(&existing_archive, "original archive").unwrap();
        let active_old = paths.active_notebook.join(format!("{old_date}.md"));
        fs::write(&active_old, "new duplicate old").unwrap();
        let active_recent = paths.active_notebook.join(format!("{recent_date}.md"));
        fs::write(&active_recent, "recent").unwrap();

        let moved = rotate_daily_files(&paths, 30).unwrap();
        assert_eq!(moved, 1);
        assert_eq!(
            fs::read_to_string(&existing_archive).unwrap(),
            "original archive"
        );
        let alt_archive = archive_dir.join(format!("{old_date}-1.md"));
        assert_eq!(
            fs::read_to_string(&alt_archive).unwrap(),
            "new duplicate old"
        );
        assert!(active_recent.exists());
    }
}
