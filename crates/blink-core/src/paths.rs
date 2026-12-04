use std::env;
use std::path::{Component, Path, PathBuf};

use chrono::NaiveDate;

use crate::error::CoreError;

/// Core notebook location and path helpers.
#[derive(Debug, Clone)]
pub struct NotebookPaths {
    pub notebook_dir: PathBuf,
}

impl NotebookPaths {
    pub fn new(notebook_dir: PathBuf) -> Self {
        Self { notebook_dir }
    }

    pub fn lock_file(&self) -> PathBuf {
        self.notebook_dir.join(".blink.lock")
    }

    pub fn notes_dir(&self) -> PathBuf {
        self.notebook_dir.join("notes")
    }

    pub fn daily_file_for(&self, date: NaiveDate) -> PathBuf {
        self.notebook_dir.join(format!("{}.md", date.format("%Y-%m-%d")))
    }

    pub fn is_note_file(&self, path: &Path) -> bool {
        let norm_path = normalize_lexical(path);
        let norm_notes = normalize_lexical(&self.notes_dir());
        norm_path.starts_with(&norm_notes) && norm_path != norm_notes
    }

    /// Validate that `path` resides strictly inside `self.notebook_dir` (lexical + existing canonical check).
    pub fn validate_notebook_path(&self, path: &Path) -> Result<PathBuf, CoreError> {
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.notebook_dir.join(path)
        };

        let normalized = normalize_lexical(&candidate);
        let base_normalized = normalize_lexical(&self.notebook_dir);
        if !normalized.starts_with(&base_normalized) || normalized == base_normalized {
            return Err(CoreError::InvalidInput(format!(
                "path escapes notebook directory: {}",
                path.display()
            )));
        }

        if self.notebook_dir.exists() && normalized.exists() {
            let canon_base = std::fs::canonicalize(&self.notebook_dir)?;
            let canon_path = std::fs::canonicalize(&normalized)?;
            if !canon_path.starts_with(&canon_base) {
                return Err(CoreError::InvalidInput(format!(
                    "path escapes notebook directory via symlink: {}",
                    path.display()
                )));
            }
        }

        Ok(normalized)
    }
}

pub fn sidecar_path(daily_file: &Path) -> PathBuf {
    let name = daily_file.file_name().unwrap_or_default();
    let mut sidecar = daily_file.to_path_buf();
    sidecar.set_file_name(format!("{}.offset", name.to_string_lossy()));
    sidecar
}

/// Resolve `BLINK_HOME` or `~/blink`.
pub fn resolve_blink_home() -> PathBuf {
    if let Ok(home) = env::var("BLINK_HOME") {
        if !home.is_empty() {
            return PathBuf::from(home);
        }
    }
    if let Some(home) = dirs_home() {
        return home.join("blink");
    }
    PathBuf::from("blink")
}

fn dirs_home() -> Option<PathBuf> {
    if let Ok(home) = env::var("HOME") {
        return Some(PathBuf::from(home));
    }
    if let Ok(profile) = env::var("USERPROFILE") {
        return Some(PathBuf::from(profile));
    }
    None
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}
