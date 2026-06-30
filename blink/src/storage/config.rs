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

pub fn load_config(config_path: &Path) -> UserConfig {
    match fs::read_to_string(config_path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => UserConfig::default(),
    }
}

/// Write-side counterpart to [`load_config`], retained as public API for
/// callers that persist configuration changes.
#[allow(dead_code)]
pub fn save_config(config_path: &Path, config: &UserConfig) -> std::io::Result<()> {
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(config)?;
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
}
