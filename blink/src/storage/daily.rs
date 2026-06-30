use std::fs;
use std::path::{Path, PathBuf};

use chrono::Local;

use super::paths::{sidecar_path, Paths};

const DAILY_HEADER: &str = "# ";

pub fn today_file(paths: &Paths) -> std::io::Result<PathBuf> {
    paths.ensure_dirs()?;
    let date = Local::now().format("%Y-%m-%d").to_string();
    let filepath = paths.active_notebook.join(format!("{date}.md"));
    if !filepath.exists() {
        fs::write(&filepath, format!("{DAILY_HEADER}{date}\n"))?;
    }
    Ok(filepath)
}

pub fn read_line_count(filepath: &PathBuf) -> std::io::Result<u32> {
    let sidecar = sidecar_path(filepath);
    if sidecar.exists() {
        let content = fs::read_to_string(&sidecar)?;
        if let Ok(n) = content.trim().parse::<u32>() {
            return Ok(n.max(1));
        }
    }
    if filepath.exists() {
        let content = fs::read_to_string(filepath)?;
        let lines = content.lines().count() as u32;
        return Ok(lines.max(1));
    }
    Ok(1)
}

pub fn write_line_count(filepath: &Path, line_count: u32) -> std::io::Result<()> {
    let sidecar = sidecar_path(filepath);
    fs::write(sidecar, line_count.to_string())
}
