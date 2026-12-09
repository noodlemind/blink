use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserConfig {
    #[serde(default = "default_notebook", alias = "activeNotebook")]
    pub active_notebook: String,
    #[serde(default = "default_archive_days")]
    pub archive_after_days: u32,
}

fn default_notebook() -> String {
    "active".into()
}

fn default_archive_days() -> u32 {
    365
}

impl Default for UserConfig {
    fn default() -> Self {
        Self {
            active_notebook: default_notebook(),
            archive_after_days: default_archive_days(),
        }
    }
}

pub fn sanitize_notebook_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.starts_with('.')
    {
        if !trimmed.is_empty() {
            eprintln!(
                "blink: warning: unsafe active_notebook {trimmed:?}; falling back to \"active\""
            );
        }
        return default_notebook();
    }
    trimmed.to_string()
}

pub fn load_config(config_path: &Path) -> UserConfig {
    let mut cfg = match fs::read_to_string(config_path) {
        Ok(raw) => match serde_json::from_str::<UserConfig>(&raw) {
            Ok(parsed) => parsed,
            Err(err) => {
                eprintln!(
                    "blink: warning: invalid config at {}: {err}; using defaults",
                    config_path.display()
                );
                UserConfig::default()
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => UserConfig::default(),
        Err(err) => {
            eprintln!(
                "blink: warning: could not read config at {}: {err}; using defaults",
                config_path.display()
            );
            UserConfig::default()
        }
    };
    cfg.active_notebook = sanitize_notebook_name(&cfg.active_notebook);
    cfg
}

/// Write-side counterpart to [`load_config`], retained as public API for
/// callers that persist configuration changes.
#[allow(dead_code)]
pub fn save_config(config_path: &Path, config: &UserConfig) -> std::io::Result<()> {
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut sanitized = config.clone();
    sanitized.active_notebook = sanitize_notebook_name(&config.active_notebook);
    let json = serde_json::to_string_pretty(&sanitized)?;
    fs::write(config_path, json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_legacy_active_notebook_key() {
        let raw = r#"{"activeNotebook":"work"}"#;
        let config: UserConfig = serde_json::from_str(raw).unwrap();
        assert_eq!(config.active_notebook, "work");
    }

    #[test]
    fn loads_snake_case_active_notebook_key() {
        let raw = r#"{"active_notebook":"personal"}"#;
        let config: UserConfig = serde_json::from_str(raw).unwrap();
        assert_eq!(config.active_notebook, "personal");
    }

    #[test]
    fn sanitizes_traversal_and_invalid_json_falls_back_to_default() {
        assert_eq!(sanitize_notebook_name("../escape"), "active");
        assert_eq!(sanitize_notebook_name("foo/bar"), "active");
        assert_eq!(sanitize_notebook_name("foo\\bar"), "active");
        assert_eq!(sanitize_notebook_name(".hidden"), "active");
        assert_eq!(sanitize_notebook_name("  "), "active");
        assert_eq!(sanitize_notebook_name("work"), "work");

        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("config.json");
        fs::write(&cfg_path, r#"{"active_notebook":"../../etc"}"#).unwrap();
        assert_eq!(load_config(&cfg_path).active_notebook, "active");

        fs::write(&cfg_path, "{broken json").unwrap();
        let fallback = load_config(&cfg_path);
        assert_eq!(fallback.active_notebook, "active");
        assert_eq!(fallback.archive_after_days, 365);
    }
}
