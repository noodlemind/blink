use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use blink_core::paths::resolve_blink_home_info;

use crate::adapters::config::load_config;

/// Execute an external `blink-<name>` binary if installed alongside `blink` or on `PATH`.
pub fn run_external(name: &str, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    run_external_with_context(name, args, None, None)
}

/// Execute an external `blink-<name>` binary, forwarding resolved `BLINK_HOME` and
/// `BLINK_NOTEBOOK` (honoring `--home` and `--notebook` overrides and `notebooks.json` names).
pub fn run_external_with_context(
    name: &str,
    args: &[String],
    home_override: Option<&Path>,
    notebook_override: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!("invalid extension name: `{name}`").into());
    }

    let bin_name = if cfg!(windows) {
        format!("blink-{trimmed}.exe")
    } else {
        format!("blink-{trimmed}")
    };

    let exe_path = find_external_binary(&bin_name)
        .ok_or_else(|| format!("extension `{bin_name}` not found alongside blink or in PATH"))?;

    let (home, _) = resolve_blink_home_info(home_override);
    let config = load_config(&home.join("config.json"));
    let notebook = notebook_override
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .or_else(|| {
            env::var("BLINK_NOTEBOOK")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        })
        .unwrap_or_else(|| config.active_notebook.clone());

    let status = Command::new(&exe_path)
        .args(args)
        .env("BLINK_HOME", &home)
        .env("BLINK_NOTEBOOK", &notebook)
        .status()?;

    if !status.success() {
        return Err(format!(
            "extension `{bin_name}` exited with status {}",
            status.code().unwrap_or(1)
        )
        .into());
    }
    Ok(())
}

fn is_executable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| (m.permissions().mode() & 0o111) != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_external_binary(bin_name: &str) -> Option<PathBuf> {
    if let Ok(current) = env::current_exe() {
        if let Some(dir) = current.parent() {
            let sibling = dir.join(bin_name);
            if is_executable_file(&sibling) {
                return Some(sibling);
            }
        }
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(bin_name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}
