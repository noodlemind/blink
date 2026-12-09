use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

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

pub fn validate_notebook_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "~"
        || trimmed.starts_with("~/")
        || trimmed.starts_with('/')
        || trimmed.ends_with('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.contains('\0')
        || trimmed.chars().any(char::is_control)
    {
        return Err(format!("invalid notebook name: {raw:?}"));
    }

    let segments: Vec<&str> = trimmed.split('/').collect();
    if segments.len() > 4 {
        return Err(format!(
            "notebook name exceeds max depth (4 segments): {raw:?}"
        ));
    }
    for seg in &segments {
        if seg.is_empty()
            || *seg == "."
            || *seg == ".."
            || seg.starts_with('.')
            || seg.starts_with('-')
            || seg.ends_with([' ', '.'])
        {
            return Err(format!("unsafe notebook segment in {raw:?}"));
        }
    }
    Ok(segments.join("/"))
}

pub fn sanitize_notebook_name(raw: &str) -> String {
    match validate_notebook_name(raw) {
        Ok(valid) => valid,
        Err(_) => default_notebook(),
    }
}

pub type NotebookRegistry = BTreeMap<String, PathBuf>;

pub fn load_registry(path: &Path) -> std::io::Result<NotebookRegistry> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(err) => return Err(err),
    };
    if raw.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let parsed: NotebookRegistry = serde_json::from_str(&raw).map_err(|err| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid notebooks registry at {}: {err}", path.display()),
        )
    })?;
    for (name, target) in &parsed {
        validate_notebook_name(name)
            .map_err(|msg| std::io::Error::new(std::io::ErrorKind::InvalidInput, msg))?;
        if target.as_os_str().is_empty()
            || target.to_string_lossy().contains('\0')
            || target
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("unsafe path in notebooks.json for `{name}`"),
            ));
        }
    }
    Ok(parsed)
}

#[allow(dead_code)]
pub fn save_registry(path: &Path, registry: &NotebookRegistry) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(registry)?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".blink-tmp-")
        .tempfile_in(parent)?;
    use std::io::Write as _;
    tmp.write_all(json.as_bytes())?;
    tmp.as_file_mut().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn load_config(config_path: &Path) -> UserConfig {
    let mut cfg = match fs::read_to_string(config_path) {
        Ok(raw) => serde_json::from_str::<UserConfig>(&raw).unwrap_or_default(),
        Err(_) => UserConfig::default(),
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
        assert_eq!(sanitize_notebook_name("foo/../bar"), "active");
        assert_eq!(sanitize_notebook_name("foo/bar"), "foo/bar");
        assert_eq!(sanitize_notebook_name("project/repo-1"), "project/repo-1");
        assert_eq!(sanitize_notebook_name("/abs"), "active");
        assert_eq!(sanitize_notebook_name("foo//bar"), "active");
        assert_eq!(sanitize_notebook_name("foo\\bar"), "active");
        assert_eq!(sanitize_notebook_name(".hidden"), "active");
        assert_eq!(sanitize_notebook_name("a/b/c/d/e"), "active");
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
