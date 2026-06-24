use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserConfig {
    #[serde(default = "default_notebook")]
    pub active_notebook: String,
    #[serde(default)]
    pub embed_provider: EmbedProvider,
    #[serde(default = "default_archive_days")]
    pub archive_after_days: u32,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EmbedProvider {
    #[default]
    None,
    Local,
    Cloud,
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
            embed_provider: EmbedProvider::None,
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

pub fn save_config(config_path: &Path, config: &UserConfig) -> std::io::Result<()> {
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(config)?;
    fs::write(config_path, json)
}
