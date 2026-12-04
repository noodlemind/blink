use std::path::PathBuf;

use blink_core::paths::{resolve_blink_home, NotebookPaths};

use super::config::{load_config, UserConfig};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub root: PathBuf,
    pub active_notebook: PathBuf,
    notebook_paths: NotebookPaths,
    config: UserConfig,
}

impl AppPaths {
    pub fn new() -> Self {
        Self::from_home(resolve_blink_home())
    }

    pub fn from_home(root: PathBuf) -> Self {
        let config_path = root.join("config.json");
        let config = load_config(&config_path);
        let active_notebook = root.join("notebooks").join(&config.active_notebook);
        let notebook_paths = NotebookPaths::new(active_notebook.clone());
        Self {
            root,
            active_notebook,
            notebook_paths,
            config,
        }
    }

    pub fn notebook_paths(&self) -> &NotebookPaths {
        &self.notebook_paths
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

impl Default for AppPaths {
    fn default() -> Self {
        Self::new()
    }
}
