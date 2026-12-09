use std::env;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use chrono::NaiveDate;
use tempfile::NamedTempFile;

use crate::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeSource {
    CliFlag,
    EnvVar,
    SavedConfig,
    Default,
}

impl HomeSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CliFlag => "flag",
            Self::EnvVar => "env",
            Self::SavedConfig => "config",
            Self::Default => "default",
        }
    }
}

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
        self.notebook_dir
            .join(format!("{}.md", date.format("%Y-%m-%d")))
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

/// Expand leading `~` or `~/` (and `~\`) using the user's home directory.
pub fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        if let Some(home) = dirs_home() {
            return home;
        }
    } else if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        if let Some(home) = dirs_home() {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

/// Persistent pointer file storing a user-configured Blink home directory.
pub fn home_pointer_file() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Some(expand_tilde(trimmed).join("blink").join("home"));
        }
    }
    #[cfg(windows)]
    if let Ok(appdata) = env::var("APPDATA") {
        let trimmed = appdata.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("blink").join("home"));
        }
    }
    dirs_home().map(|h| h.join(".config").join("blink").join("home"))
}

pub fn read_configured_home() -> Option<PathBuf> {
    let pointer = home_pointer_file()?;
    let raw = std::fs::read_to_string(pointer).ok()?;
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(expand_tilde(line))
}

pub fn write_configured_home(raw: &str) -> io::Result<PathBuf> {
    let expanded = expand_tilde(raw);
    if expanded.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "home path cannot be empty",
        ));
    }
    let abs = if expanded.is_absolute() {
        expanded
    } else {
        env::current_dir()?.join(expanded)
    };
    let target = normalize_lexical(&abs);

    // Create and probe writability before persisting the pointer file.
    std::fs::create_dir_all(&target)?;
    let _probe = NamedTempFile::new_in(&target)?;

    let pointer = home_pointer_file().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "could not determine user config directory",
        )
    })?;
    let parent = pointer
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid home pointer path"))?;
    std::fs::create_dir_all(parent)?;

    let mut tmp = NamedTempFile::new_in(parent)?;
    writeln!(tmp, "{}", target.display())?;
    tmp.as_file().sync_all()?;
    tmp.persist(&pointer).map_err(|e| e.error)?;
    Ok(target)
}

pub fn clear_configured_home() -> io::Result<()> {
    let Some(pointer) = home_pointer_file() else {
        return Ok(());
    };
    match std::fs::remove_file(pointer) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Resolve the active Blink store path and where it came from:
/// `--home` flag -> `BLINK_HOME` env -> saved config pointer -> `~/blink`.
pub fn resolve_blink_home_info(cli_override: Option<&Path>) -> (PathBuf, HomeSource) {
    if let Some(override_path) = cli_override {
        let raw = override_path.to_string_lossy();
        if !raw.trim().is_empty() {
            return (expand_tilde(&raw), HomeSource::CliFlag);
        }
    }
    if let Ok(home) = env::var("BLINK_HOME") {
        if !home.trim().is_empty() {
            return (expand_tilde(&home), HomeSource::EnvVar);
        }
    }
    if let Some(configured) = read_configured_home() {
        return (configured, HomeSource::SavedConfig);
    }
    if let Some(home) = dirs_home() {
        return (home.join("blink"), HomeSource::Default);
    }
    (PathBuf::from("blink"), HomeSource::Default)
}

/// Resolve `--home` / `BLINK_HOME` / configured home / `~/blink`.
pub fn resolve_blink_home() -> PathBuf {
    resolve_blink_home_info(None).0
}

fn dirs_home() -> Option<PathBuf> {
    if let Ok(home) = env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    if let Ok(profile) = env::var("USERPROFILE") {
        let trimmed = profile.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn expand_tilde_and_home_precedence_work() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_blink_home = env::var_os("BLINK_HOME");
        let prev_xdg = env::var_os("XDG_CONFIG_HOME");

        let config_dir = tempfile::tempdir().unwrap();
        let saved_store = tempfile::tempdir().unwrap();
        let env_store = tempfile::tempdir().unwrap();
        let cli_store = tempfile::tempdir().unwrap();

        env::set_var("XDG_CONFIG_HOME", config_dir.path());
        env::remove_var("BLINK_HOME");

        // Expand ~ cleanly using HOME/USERPROFILE
        if let Some(home) = dirs_home() {
            assert_eq!(expand_tilde("~"), home);
            assert_eq!(expand_tilde("~/notes/blink"), home.join("notes/blink"));
        }

        // Write and read persistent configured home
        let written = write_configured_home(&saved_store.path().to_string_lossy()).unwrap();
        assert_eq!(written, normalize_lexical(saved_store.path()));
        assert_eq!(read_configured_home(), Some(written.clone()));

        let (resolved, source) = resolve_blink_home_info(None);
        assert_eq!(resolved, written);
        assert_eq!(source, HomeSource::SavedConfig);

        // BLINK_HOME overrides saved config and expands ~
        env::set_var("BLINK_HOME", env_store.path());
        let (resolved_env, source_env) = resolve_blink_home_info(None);
        assert_eq!(resolved_env, env_store.path());
        assert_eq!(source_env, HomeSource::EnvVar);

        // CLI flag overrides both BLINK_HOME and saved config
        let (resolved_cli, source_cli) = resolve_blink_home_info(Some(cli_store.path()));
        assert_eq!(resolved_cli, cli_store.path());
        assert_eq!(source_cli, HomeSource::CliFlag);

        // Clear restores fallback resolution
        clear_configured_home().unwrap();
        assert_eq!(read_configured_home(), None);

        match prev_blink_home {
            Some(v) => env::set_var("BLINK_HOME", v),
            None => env::remove_var("BLINK_HOME"),
        }
        match prev_xdg {
            Some(v) => env::set_var("XDG_CONFIG_HOME", v),
            None => env::remove_var("XDG_CONFIG_HOME"),
        }
    }
}
