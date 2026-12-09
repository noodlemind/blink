use std::env;
use std::path::PathBuf;
use std::process::Command;

use blink_core::paths::resolve_blink_home;

use crate::adapters::config::load_config;

/// Execute an external `blink-<name>` binary if installed alongside `blink` or on `PATH`.
pub fn run_external(name: &str, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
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

    let home = resolve_blink_home();
    let config = load_config(&home.join("config.json"));
    let notebook = env::var("BLINK_NOTEBOOK")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| {
            home.join("notebooks")
                .join(&config.active_notebook)
                .to_string_lossy()
                .into_owned()
        });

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

fn find_external_binary(bin_name: &str) -> Option<PathBuf> {
    if let Ok(current) = env::current_exe() {
        if let Some(dir) = current.parent() {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(bin_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}
