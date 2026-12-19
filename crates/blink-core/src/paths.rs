use std::env;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use chrono::NaiveDate;
use sha2::{Digest, Sha256};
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
    cache_dir: PathBuf,
}

impl NotebookPaths {
    pub fn new(notebook_dir: PathBuf) -> Self {
        let cache_dir = notebook_cache_dir(&notebook_dir);
        Self {
            notebook_dir,
            cache_dir,
        }
    }

    pub fn with_cache_dir(notebook_dir: PathBuf, cache_dir: PathBuf) -> Self {
        Self {
            notebook_dir,
            cache_dir,
        }
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn lock_file(&self) -> PathBuf {
        self.cache_dir.join(".blink.lock")
    }

    pub fn offsets_dir(&self) -> PathBuf {
        self.cache_dir.join("offsets")
    }

    pub fn sidecar_path(&self, filepath: &Path) -> PathBuf {
        let candidate = if filepath.is_absolute() {
            filepath.to_path_buf()
        } else {
            self.notebook_dir.join(filepath)
        };

        let norm_candidate = normalize_lexical(&candidate);
        let norm_base = normalize_lexical(&self.notebook_dir);
        let rel = norm_candidate
            .strip_prefix(&norm_base)
            .ok()
            .filter(|r| !r.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| {
                let canon_candidate = canonicalize_best_effort(&candidate);
                let canon_base = canonicalize_best_effort(&self.notebook_dir);
                canon_candidate
                    .strip_prefix(&canon_base)
                    .ok()
                    .filter(|r| !r.as_os_str().is_empty())
                    .map(Path::to_path_buf)
            });

        if let Some(rel_path) = rel {
            if let Some(name) = rel_path.file_name() {
                let mut out = self.offsets_dir().join(&rel_path);
                out.set_file_name(format!("{}.offset", name.to_string_lossy()));
                return out;
            }
        }

        let canon = canonicalize_best_effort(&candidate);
        let name = canon
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("file");
        let hash = short_path_hash(&canon);
        self.offsets_dir().join(format!("{name}-{hash}.offset"))
    }

    pub fn notes_dir(&self) -> PathBuf {
        self.notebook_dir.join("notes")
    }

    pub fn daily_file_for(&self, date: NaiveDate) -> PathBuf {
        self.notebook_dir
            .join(format!("{}.md", date.format("%Y-%m-%d")))
    }

    pub fn is_note_file(&self, path: &Path) -> bool {
        let candidate = if path.is_relative() {
            let norm_rel = normalize_lexical(path);
            if norm_rel
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                return false;
            }
            self.notebook_dir.join(norm_rel)
        } else {
            path.to_path_buf()
        };
        let norm_path = normalize_lexical(&candidate);
        let norm_base = normalize_lexical(&self.notebook_dir);
        let Ok(rel) = norm_path.strip_prefix(&norm_base) else {
            return false;
        };
        let mut comps = rel.components();
        let Some(Component::Normal(first)) = comps.next() else {
            return false;
        };
        if comps.next().is_none() {
            return false;
        }
        let first_s = first.to_string_lossy();
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            first_s.eq_ignore_ascii_case("notes")
        } else {
            first_s == "notes"
        }
    }

    /// Validate that `path` resides strictly inside `self.notebook_dir` with no internal symlinks.
    pub fn validate_notebook_path(&self, path: &Path) -> Result<PathBuf, CoreError> {
        crate::fs_safe::validate_and_resolve_contained(&self.notebook_dir, path)
    }

    pub fn rel_path(&self, path: &Path) -> Result<String, CoreError> {
        crate::fs_safe::rel_path_for(&self.notebook_dir, path)
    }

    pub fn is_ignored_entry_name(name: &str) -> bool {
        if name.starts_with('.') {
            return true;
        }
        let lower = name.to_ascii_lowercase();
        lower.contains("conflicted copy") || lower.contains("selective sync conflict")
    }
}

pub fn legacy_sidecar_path(filepath: &Path) -> PathBuf {
    let name = filepath.file_name().unwrap_or_default();
    let mut sidecar = filepath.to_path_buf();
    sidecar.set_file_name(format!("{}.offset", name.to_string_lossy()));
    sidecar
}

pub fn sidecar_path(filepath: &Path) -> PathBuf {
    let parent = filepath.parent().filter(|p| !p.as_os_str().is_empty());
    let notebook_dir = match parent {
        Some(p) => {
            let mut cursor = Some(p);
            let mut found_root: Option<PathBuf> = None;
            while let Some(dir) = cursor {
                if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
                    let is_known_subdir = if cfg!(any(target_os = "macos", target_os = "windows")) {
                        name.eq_ignore_ascii_case("notes")
                            || name.eq_ignore_ascii_case("archive")
                            || name.eq_ignore_ascii_case("trails")
                    } else {
                        matches!(name, "notes" | "archive" | "trails")
                    };
                    if is_known_subdir {
                        found_root = Some(
                            dir.parent()
                                .filter(|gp| !gp.as_os_str().is_empty())
                                .map(Path::to_path_buf)
                                .unwrap_or_else(|| PathBuf::from(".")),
                        );
                        break;
                    }
                }
                cursor = dir.parent().filter(|gp| !gp.as_os_str().is_empty());
            }
            found_root.unwrap_or_else(|| p.to_path_buf())
        }
        None => PathBuf::from("."),
    };
    NotebookPaths::new(notebook_dir).sidecar_path(filepath)
}

fn explicit_cache_root() -> Option<PathBuf> {
    if let Ok(custom) = env::var("BLINK_CACHE_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(expand_tilde(trimmed));
        }
    }
    if let Ok(xdg) = env::var("XDG_CACHE_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Some(expand_tilde(trimmed).join("blink"));
        }
    }
    None
}

fn platform_cache_root() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        dirs_home().map(|h| h.join("Library").join("Caches").join("blink"))
    }
    #[cfg(windows)]
    {
        if let Ok(local) = env::var("LOCALAPPDATA") {
            let trimmed = local.trim();
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed).join("blink").join("cache"));
            }
        }
        dirs_home().map(|h| h.join("AppData").join("Local").join("blink").join("cache"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        dirs_home().map(|h| h.join(".cache").join("blink"))
    }
}

/// Resolve the machine-local cache root:
/// `BLINK_CACHE_DIR` -> `XDG_CACHE_HOME/blink` -> OS cache dir -> private per-user temp cache.
pub fn resolve_cache_root() -> PathBuf {
    explicit_cache_root()
        .or_else(platform_cache_root)
        .unwrap_or_else(temp_cache_root)
}

/// Resolve the machine-local cache directory for a given notebook directory.
pub fn notebook_cache_dir(notebook_dir: &Path) -> PathBuf {
    let canonical = canonicalize_best_effort(notebook_dir);
    let base = if let Some(explicit) = explicit_cache_root() {
        explicit
    } else if is_under_temp_dir(&canonical) {
        temp_cache_root()
    } else {
        platform_cache_root().unwrap_or_else(temp_cache_root)
    };
    base.join("notebooks").join(notebook_cache_key(&canonical))
}

fn temp_cache_root() -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        // SAFETY: `geteuid` is always safe to call and has no preconditions.
        let uid = unsafe { libc::geteuid() };
        let check_owned_dir = |p: &Path| -> Option<PathBuf> {
            let meta = std::fs::symlink_metadata(p).ok()?;
            if !meta.file_type().is_symlink() && meta.is_dir() && meta.uid() == uid {
                if meta.mode() & 0o077 != 0 {
                    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
                }
                Some(p.to_path_buf())
            } else {
                None
            }
        };

        let candidate = env::temp_dir().join(format!("blink-cache-{uid}"));
        if let Some(dir) = check_owned_dir(&candidate) {
            return dir;
        }
        match std::fs::DirBuilder::new().mode(0o700).create(&candidate) {
            Ok(()) => {
                let _ =
                    std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o700));
                return candidate;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                if let Some(dir) = check_owned_dir(&candidate) {
                    return dir;
                }
            }
            Err(_) => {}
        }
        platform_cache_root().unwrap_or_else(|| {
            let pid_dir = env::temp_dir().join(format!("blink-cache-{uid}-{}", std::process::id()));
            match std::fs::DirBuilder::new().mode(0o700).create(&pid_dir) {
                Ok(()) => pid_dir,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    if let Some(dir) = check_owned_dir(&pid_dir) {
                        dir
                    } else {
                        tempfile::Builder::new()
                            .prefix(&format!("blink-cache-{uid}-"))
                            .tempdir()
                            .map(tempfile::TempDir::into_path)
                            .unwrap_or(pid_dir)
                    }
                }
                Err(_) => tempfile::Builder::new()
                    .prefix(&format!("blink-cache-{uid}-"))
                    .tempdir()
                    .map(tempfile::TempDir::into_path)
                    .unwrap_or(pid_dir),
            }
        })
    }
    #[cfg(not(unix))]
    {
        env::temp_dir().join("blink-cache")
    }
}

fn is_under_temp_dir(canonical: &Path) -> bool {
    let temp = canonicalize_best_effort(&env::temp_dir());
    if canonical.starts_with(&temp) {
        return true;
    }
    #[cfg(unix)]
    {
        let tmp = canonicalize_best_effort(Path::new("/tmp"));
        if canonical.starts_with(&tmp) {
            return true;
        }
    }
    false
}

fn notebook_cache_key(canonical: &Path) -> String {
    let hash = short_path_hash(canonical);
    let base = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .map(sanitize_cache_label)
        .unwrap_or_default();
    if base.is_empty() {
        hash
    } else {
        format!("{base}-{hash}")
    }
}

fn sanitize_cache_label(raw: &str) -> String {
    let mapped: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = mapped.trim_matches(['-', '_']);
    let truncated: String = trimmed.chars().take(32).collect();
    truncated.trim_matches(['-', '_']).to_string()
}

fn short_path_hash(path: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    hex.chars().take(16).collect()
}

pub(crate) fn canonicalize_best_effort(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };
    let normalized = normalize_lexical(&abs);

    let mut cur = normalized.as_path();
    let mut missing_tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(canon) = std::fs::canonicalize(cur) {
            let mut out = canon;
            for part in missing_tail.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        let Some(name) = cur.file_name() else {
            return normalized;
        };
        missing_tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            return normalized;
        };
        cur = parent;
    }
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
    if raw.contains(['\n', '\r', '\0']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "home path cannot contain newline or NUL characters",
        ));
    }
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
    if target.to_string_lossy().contains(['\n', '\r', '\0']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "home path cannot contain newline or NUL characters",
        ));
    }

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
    crate::fs_safe::sync_dir(parent)?;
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

fn pop_or_push_parent(out: &mut PathBuf) {
    match out.components().next_back() {
        Some(Component::Normal(_)) => {
            out.pop();
        }
        None | Some(Component::ParentDir) => {
            out.push("..");
        }
        Some(Component::RootDir | Component::Prefix(_) | Component::CurDir) => {}
    }
}

pub(crate) fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => pop_or_push_parent(&mut out),
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s == ".." {
                    pop_or_push_parent(&mut out);
                } else if s == "." {
                    // Skip cur-dir alias.
                } else if s.bytes().all(|b| b == b'.' || b == b' ') {
                    // Win32 treats dot/space-only components starting with `..` (e.g. `.. `, `...`, `.. .`) as parent aliases.
                    if s.trim_start_matches(' ').starts_with("..") {
                        pop_or_push_parent(&mut out);
                    }
                } else {
                    out.push(part);
                }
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

    #[test]
    fn cache_root_precedence_and_isolation_work() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_blink_cache = env::var_os("BLINK_CACHE_DIR");
        let prev_xdg_cache = env::var_os("XDG_CACHE_HOME");

        let custom_cache = tempfile::tempdir().unwrap();
        let xdg_cache = tempfile::tempdir().unwrap();
        let nb = tempfile::tempdir().unwrap();

        env::remove_var("BLINK_CACHE_DIR");
        env::set_var("XDG_CACHE_HOME", xdg_cache.path());
        assert_eq!(resolve_cache_root(), xdg_cache.path().join("blink"));
        assert!(notebook_cache_dir(nb.path()).starts_with(xdg_cache.path().join("blink")));

        env::set_var("BLINK_CACHE_DIR", custom_cache.path());
        assert_eq!(resolve_cache_root(), custom_cache.path());
        assert!(notebook_cache_dir(nb.path()).starts_with(custom_cache.path()));

        env::remove_var("BLINK_CACHE_DIR");
        env::remove_var("XDG_CACHE_HOME");
        assert_eq!(
            resolve_cache_root(),
            platform_cache_root().unwrap_or_else(temp_cache_root)
        );

        match prev_blink_cache {
            Some(v) => env::set_var("BLINK_CACHE_DIR", v),
            None => env::remove_var("BLINK_CACHE_DIR"),
        }
        match prev_xdg_cache {
            Some(v) => env::set_var("XDG_CACHE_HOME", v),
            None => env::remove_var("XDG_CACHE_HOME"),
        }
    }

    #[test]
    fn cache_dir_is_stable_across_creation_symlinks_and_distinct_for_same_basename() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_blink_cache = env::var_os("BLINK_CACHE_DIR");
        let prev_xdg_cache = env::var_os("XDG_CACHE_HOME");
        env::remove_var("BLINK_CACHE_DIR");
        env::remove_var("XDG_CACHE_HOME");

        let root = tempfile::tempdir().unwrap();
        let nb_uncreated = root.path().join("one").join("active");
        let before = notebook_cache_dir(&nb_uncreated);
        std::fs::create_dir_all(&nb_uncreated).unwrap();
        let after = notebook_cache_dir(&nb_uncreated);
        assert_eq!(before, after);

        let nb_other = root.path().join("two").join("active");
        std::fs::create_dir_all(&nb_other).unwrap();
        assert_ne!(after, notebook_cache_dir(&nb_other));

        #[cfg(unix)]
        {
            let link = root.path().join("active-link");
            std::os::unix::fs::symlink(&nb_uncreated, &link).unwrap();
            assert_eq!(after, notebook_cache_dir(&link));
        }

        let paths = NotebookPaths::new(nb_uncreated.clone());
        let lock = paths.lock_file();
        assert!(lock.starts_with(paths.cache_dir()));
        assert!(!lock.starts_with(&nb_uncreated));

        let daily = nb_uncreated.join("2026-12-08.md");
        let daily_sidecar = paths.sidecar_path(&daily);
        assert!(daily_sidecar.starts_with(paths.cache_dir()));
        assert!(!daily_sidecar.starts_with(&nb_uncreated));
        assert_eq!(
            daily_sidecar,
            paths.offsets_dir().join("2026-12-08.md.offset")
        );

        let note = nb_uncreated.join("notes").join("202612081000-test.md");
        let note_sidecar = paths.sidecar_path(&note);
        assert!(note_sidecar.starts_with(paths.cache_dir()));
        assert!(!note_sidecar.starts_with(&nb_uncreated));
        assert_eq!(
            note_sidecar,
            paths
                .offsets_dir()
                .join("notes")
                .join("202612081000-test.md.offset")
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let base_cache = temp_cache_root();
            assert!(paths.cache_dir().starts_with(&base_cache));
            let mode = std::fs::metadata(&base_cache).unwrap().permissions().mode();
            assert_eq!(
                mode & 0o077,
                0,
                "temp cache root must not be group/world accessible"
            );
        }

        match prev_blink_cache {
            Some(v) => env::set_var("BLINK_CACHE_DIR", v),
            None => env::remove_var("BLINK_CACHE_DIR"),
        }
        match prev_xdg_cache {
            Some(v) => env::set_var("XDG_CACHE_HOME", v),
            None => env::remove_var("XDG_CACHE_HOME"),
        }
    }

    #[test]
    fn normalize_lexical_handles_win32_parent_aliases_and_preserves_leading_parent_dir() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(normalize_lexical(Path::new("a/.. /b")), PathBuf::from("b"));
        assert_eq!(normalize_lexical(Path::new("a/.../b")), PathBuf::from("b"));
        assert_eq!(normalize_lexical(Path::new("a/.. ./b")), PathBuf::from("b"));
        assert_eq!(normalize_lexical(Path::new("a/. /b")), PathBuf::from("a/b"));
        assert_eq!(
            normalize_lexical(Path::new("../notes/foo.md")),
            PathBuf::from("../notes/foo.md")
        );
        assert_eq!(
            normalize_lexical(Path::new("a/../../notes/foo.md")),
            PathBuf::from("../notes/foo.md")
        );

        let dot_nb = NotebookPaths::new(PathBuf::from("."));
        assert!(!dot_nb.is_note_file(Path::new("../notes/foo.md")));
        assert!(dot_nb.is_note_file(Path::new("notes/foo.md")));
        assert!(dot_nb.is_note_file(Path::new("notes/sub/foo.md")));

        let abs_nb = NotebookPaths::new(PathBuf::from("/tmp/nb"));
        assert!(!abs_nb.is_note_file(Path::new("../notes/foo.md")));
        assert!(abs_nb.is_note_file(Path::new("notes/sub/foo.md")));
        assert!(!abs_nb.is_note_file(Path::new("/tmp/nb/notes")));

        // Nested subdir sidecar_path aligns with NotebookPaths::sidecar_path.
        let nested_note = PathBuf::from("/tmp/nb/notes/sub/spec.md");
        assert_eq!(
            sidecar_path(&nested_note),
            abs_nb.sidecar_path(&nested_note)
        );
    }

    #[test]
    fn write_configured_home_rejects_control_newlines_and_nul() {
        for bad in ["foo\nbar", "foo\rbar", "foo\0bar"] {
            let err = write_configured_home(bad).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        }
    }
}
