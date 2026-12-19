use std::env;
use std::io;
use std::path::{Component, Path, PathBuf};

use blink_core::paths::{expand_tilde, resolve_blink_home, NotebookPaths};
use blink_core::NotebookName;

use super::config::{load_config, load_registry, UserConfig};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub root: PathBuf,
    pub notebook_name: String,
    pub active_notebook: PathBuf,
    notebook_paths: NotebookPaths,
    config: UserConfig,
}

impl AppPaths {
    pub fn new() -> Self {
        Self::from_home(resolve_blink_home())
    }

    pub fn from_home(root: PathBuf) -> Self {
        Self::from_home_and_notebook(root.clone(), None).unwrap_or_else(|_| {
            let config = UserConfig::default();
            let active_notebook = root.join("notebooks").join(&config.active_notebook);
            let notebook_paths = NotebookPaths::new(active_notebook.clone());
            Self {
                root,
                notebook_name: config.active_notebook.clone(),
                active_notebook,
                notebook_paths,
                config,
            }
        })
    }

    pub fn from_home_and_notebook(
        root: PathBuf,
        notebook_override: Option<&str>,
    ) -> io::Result<Self> {
        let config_path = root.join("config.json");
        let config = load_config(&config_path);

        let env_nb = env::var("BLINK_NOTEBOOK")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let selected = notebook_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or(env_nb)
            .unwrap_or_else(|| config.active_notebook.clone());

        let (notebook_name, active_notebook) = if looks_like_filesystem_path(&selected) {
            let expanded = expand_tilde(&selected);
            let abs = if expanded.is_absolute() {
                expanded
            } else {
                env::current_dir()?.join(expanded)
            };
            let normalized = normalize_path_lexical(&abs);
            (selected, normalized)
        } else {
            let valid = NotebookName::parse(&selected)
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err.to_string()))?;
            let valid_str = valid.as_str().to_string();
            let registry = load_registry(&root.join("notebooks.json"))?;
            if let Some(mapped) = registry.get(&valid_str) {
                let resolved = resolve_registry_target(&root, mapped)?;
                (valid_str, resolved)
            } else {
                let mut nb_dir = root.join("notebooks");
                for seg in valid.segments() {
                    nb_dir.push(seg);
                }
                (valid_str, nb_dir)
            }
        };

        let notebook_paths = NotebookPaths::new(active_notebook.clone());
        Ok(Self {
            root,
            notebook_name,
            active_notebook,
            notebook_paths,
            config,
        })
    }

    pub fn registry_path(&self) -> PathBuf {
        self.root.join("notebooks.json")
    }

    pub fn notebook_paths(&self) -> &NotebookPaths {
        &self.notebook_paths
    }

    pub fn cache_dir(&self) -> &Path {
        self.notebook_paths.cache_dir()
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
        self.notebook_paths.cache_dir().join("index.sqlite")
    }

    pub fn fallback_queue(&self) -> PathBuf {
        self.root.join("inbox.db")
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        let cache_dir = self.cache_dir();
        for dir in [
            self.active_notebook.as_path(),
            cache_dir,
            &self.state(),
            &self.recovery_dir(),
            &self.templates(),
        ] {
            let creating = dir == cache_dir && !dir.exists();
            std::fs::create_dir_all(dir)?;
            if creating {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
                }
            }
        }
        Ok(())
    }
}

impl Default for AppPaths {
    fn default() -> Self {
        Self::new()
    }
}

pub fn resolve_registry_target(home: &Path, raw: &Path) -> io::Result<PathBuf> {
    if raw.as_os_str().is_empty()
        || raw.to_string_lossy().contains('\0')
        || raw.components().any(|c| matches!(c, Component::ParentDir))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("unsafe registry notebook path: {}", raw.display()),
        ));
    }
    let expanded = expand_tilde(&raw.to_string_lossy());
    let abs = if expanded.is_absolute() {
        expanded
    } else {
        home.join(expanded)
    };
    Ok(normalize_path_lexical(&abs))
}

pub fn looks_like_filesystem_path(raw: &str) -> bool {
    if raw == "~"
        || raw.starts_with("~/")
        || raw.starts_with("~\\")
        || raw.starts_with('/')
        || raw.starts_with("./")
        || raw.starts_with(".\\")
    {
        return true;
    }
    let bytes = raw.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn normalize_path_lexical(path: &Path) -> PathBuf {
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
