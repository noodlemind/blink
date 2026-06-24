use std::env;
use std::path::{Path, PathBuf};

use super::config::{load_config, UserConfig};

#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
    pub active_notebook: PathBuf,
    config: UserConfig,
}

impl Paths {
    pub fn new() -> Self {
        Self::from_home(resolve_blink_home())
    }

    pub fn from_home(root: PathBuf) -> Self {
        let config_path = root.join("config.json");
        let config = load_config(&config_path);
        let active_notebook = root
            .join("notebooks")
            .join(&config.active_notebook);
        Self {
            root,
            active_notebook,
            config,
        }
    }

    pub fn config(&self) -> &UserConfig {
        &self.config
    }

    pub fn config_path(&self) -> PathBuf {
        self.root.join("config.json")
    }

    pub fn notebooks_root(&self) -> PathBuf {
        self.root.join("notebooks")
    }

    pub fn state(&self) -> PathBuf {
        self.root.join("state")
    }

    pub fn recovery_dir(&self) -> PathBuf {
        self.state().join("recovery")
    }

    pub fn templates(&self) -> PathBuf {
        self.root.join("templates")
    }

    pub fn index_db(&self) -> PathBuf {
        self.active_notebook.join("index.sqlite")
    }

    pub fn index_queue(&self) -> PathBuf {
        self.active_notebook.join("index.queue")
    }

    pub fn fallback_queue(&self) -> PathBuf {
        self.root.join("inbox.db")
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        for dir in [
            &self.active_notebook,
            &self.state(),
            &self.recovery_dir(),
            &self.templates(),
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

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

pub fn sidecar_path(daily_file: &Path) -> PathBuf {
    let name = daily_file.file_name().unwrap_or_default();
    let mut sidecar = daily_file.to_path_buf();
    sidecar.set_file_name(format!("{}.offset", name.to_string_lossy()));
    sidecar
}
