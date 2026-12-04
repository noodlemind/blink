use std::fs;

use blink_core::markdown::file_date;
use blink_core::paths::sidecar_path;
use chrono::Utc;

use super::paths::AppPaths;

/// Move daily markdown files older than `days` into `notebooks/<name>/archive/`.
pub fn rotate_daily_files(paths: &AppPaths, days: u32) -> std::io::Result<u32> {
    let notebook = &paths.active_notebook;
    if !notebook.exists() {
        return Ok(0);
    }
    let archive_dir = notebook.join("archive");
    fs::create_dir_all(&archive_dir)?;

    let cutoff = Utc::now().date_naive() - chrono::Duration::days(days as i64);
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
        let dest = archive_dir.join(name);
        fs::rename(&path, &dest)?;
        let sidecar = sidecar_path(&path);
        if sidecar.exists() {
            let sidecar_name = format!("{}.offset", name);
            fs::rename(&sidecar, archive_dir.join(sidecar_name))?;
        }
        moved += 1;
    }

    Ok(moved)
}
