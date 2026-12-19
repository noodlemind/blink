use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::domain::ContentRev;
use crate::error::CoreError;
use crate::paths::{canonicalize_best_effort, normalize_lexical};

/// Maximum note size Blink will read into memory (16 MiB).
pub const MAX_NOTE_BYTES: u64 = 16 * 1024 * 1024;

/// Typed SHA-256 content revision digest of exact on-disk bytes.
pub fn compute_content_rev(bytes: &[u8]) -> ContentRev {
    ContentRev::from_bytes(bytes)
}

/// Full 64-character lowercase hex SHA-256 digest of exact on-disk bytes.
pub fn compute_rev(bytes: &[u8]) -> String {
    compute_content_rev(bytes).into_string()
}

/// Extract normalized relative components inside `notebook_dir`, rejecting empty paths,
/// NUL bytes, and any `..` escape. Returns `(rel_components, logical_path_under_notebook_dir)`.
fn extract_relative_components(
    notebook_dir: &Path,
    target: &Path,
) -> Result<(Vec<OsString>, PathBuf), CoreError> {
    if target.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput("path cannot be empty".into()));
    }
    if target.to_string_lossy().contains('\0') {
        return Err(CoreError::InvalidInput("path contains NUL byte".into()));
    }

    let mut rel_parts: Vec<OsString> = Vec::new();
    if target.is_absolute() {
        let norm_target = normalize_lexical(target);
        let norm_base = normalize_lexical(notebook_dir);
        let stripped = if let Ok(r) = norm_target.strip_prefix(&norm_base) {
            r.to_path_buf()
        } else {
            let canon_base = canonicalize_best_effort(notebook_dir);
            norm_target
                .strip_prefix(&canon_base)
                .map(Path::to_path_buf)
                .map_err(|_| {
                    CoreError::InvalidInput(format!(
                        "path escapes notebook directory: {}",
                        target.display()
                    ))
                })?
        };
        for comp in stripped.components() {
            match comp {
                Component::Normal(part) => {
                    if rel_parts.is_empty() && part.to_string_lossy().starts_with('~') {
                        return Err(CoreError::InvalidInput(format!(
                            "tilde path is not allowed inside notebook: {}",
                            target.display()
                        )));
                    }
                    reject_unsafe_path_component(part, target)?;
                    rel_parts.push(part.to_os_string());
                }
                Component::CurDir => {}
                _ => {
                    return Err(CoreError::InvalidInput(format!(
                        "path escapes notebook directory: {}",
                        target.display()
                    )));
                }
            }
        }
    } else {
        for comp in target.components() {
            match comp {
                Component::Normal(part) => {
                    if rel_parts.is_empty() && part.to_string_lossy().starts_with('~') {
                        return Err(CoreError::InvalidInput(format!(
                            "tilde path is not allowed inside notebook: {}",
                            target.display()
                        )));
                    }
                    reject_unsafe_path_component(part, target)?;
                    rel_parts.push(part.to_os_string());
                }
                Component::CurDir => {}
                Component::ParentDir => {
                    if rel_parts.pop().is_none() {
                        return Err(CoreError::InvalidInput(format!(
                            "path escapes notebook directory: {}",
                            target.display()
                        )));
                    }
                }
                Component::RootDir | Component::Prefix(_) => {
                    return Err(CoreError::InvalidInput(format!(
                        "invalid relative path: {}",
                        target.display()
                    )));
                }
            }
        }
    }

    if rel_parts.is_empty() {
        return Err(CoreError::InvalidInput(format!(
            "path must refer to an entry inside notebook directory: {}",
            target.display()
        )));
    }

    let mut logical = notebook_dir.to_path_buf();
    for part in &rel_parts {
        logical.push(part);
    }
    Ok((rel_parts, logical))
}

/// Resolve and validate that `target` stays strictly inside `notebook_dir`, walking every
/// existing component inside `notebook_dir` with `lstat` (`symlink_metadata`) so symlinks
/// inside the notebook are always rejected — even when the final file does not exist yet.
///
/// The returned `PathBuf` preserves `notebook_dir` as its prefix so callers keep lexical
/// parity with `daily_file_for` and `list_files`.
pub fn validate_and_resolve_contained(
    notebook_dir: &Path,
    target: &Path,
) -> Result<PathBuf, CoreError> {
    let (rel_parts, logical) = extract_relative_components(notebook_dir, target)?;
    let canon_root = canonicalize_best_effort(notebook_dir);

    // Check symlink_metadata along every existing relative component inside notebook_dir.
    let mut cur = canon_root;
    for (idx, part) in rel_parts.iter().enumerate() {
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(CoreError::InvalidInput(format!(
                        "symlink inside notebook is not allowed: {}",
                        cur.display()
                    )));
                }
                if idx + 1 < rel_parts.len() && !meta.file_type().is_dir() {
                    return Err(CoreError::InvalidInput(format!(
                        "non-directory ancestor inside notebook: {}",
                        cur.display()
                    )));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                // Remaining components do not exist yet, so they cannot be symlinks.
                break;
            }
            Err(err) => return Err(CoreError::Io(err)),
        }
    }

    Ok(logical)
}

/// Open an existing regular file inside `notebook_dir` safely (`lstat` + `O_NOFOLLOW` +
/// `fstat` regular/size check + `(dev, ino)` verification) and read its exact bytes.
pub fn read_file_contained(notebook_dir: &Path, path: &Path) -> Result<Vec<u8>, CoreError> {
    let resolved = validate_and_resolve_contained(notebook_dir, path)?;
    let lstat_meta = match fs::symlink_metadata(&resolved) {
        Ok(m) => m,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(CoreError::NotFound(format!(
                "file not found: {}",
                resolved.display()
            )));
        }
        Err(err) => return Err(CoreError::Io(err)),
    };
    if lstat_meta.file_type().is_symlink() || !lstat_meta.file_type().is_file() {
        return Err(CoreError::InvalidInput(format!(
            "target is not a regular file: {}",
            resolved.display()
        )));
    }

    let file = open_readonly_nofollow(&resolved)?;
    let fstat_meta = file.metadata()?;
    if !fstat_meta.file_type().is_file() {
        return Err(CoreError::InvalidInput(format!(
            "target is not a regular file: {}",
            resolved.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fstat_meta.dev() != lstat_meta.dev() || fstat_meta.ino() != lstat_meta.ino() {
            return Err(CoreError::InvalidInput(format!(
                "file changed during open (possible symlink race): {}",
                resolved.display()
            )));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if lstat_meta.file_attributes() & win_fs::FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(CoreError::InvalidInput(format!(
                "symlink/reparse point inside notebook is not allowed: {}",
                resolved.display()
            )));
        }
        let info = win_fs::file_info(&file)?;
        if info.dw_file_attributes & win_fs::FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(CoreError::InvalidInput(format!(
                "file changed to reparse point during open: {}",
                resolved.display()
            )));
        }
    }
    if fstat_meta.len() > MAX_NOTE_BYTES {
        return Err(CoreError::InvalidInput(format!(
            "file exceeds maximum size ({} bytes): {}",
            fstat_meta.len(),
            resolved.display()
        )));
    }

    let cap = (fstat_meta.len() as usize).min(MAX_NOTE_BYTES as usize);
    let mut buf = Vec::with_capacity(cap);
    file.take(MAX_NOTE_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_NOTE_BYTES {
        return Err(CoreError::InvalidInput(format!(
            "file exceeds maximum size ({} bytes > {}): {}",
            buf.len(),
            MAX_NOTE_BYTES,
            resolved.display()
        )));
    }
    Ok(buf)
}

/// Read an existing contained file as UTF-8 text.
pub fn read_to_string_contained(notebook_dir: &Path, path: &Path) -> Result<String, CoreError> {
    let bytes = read_file_contained(notebook_dir, path)?;
    String::from_utf8(bytes)
        .map_err(|err| CoreError::InvalidInput(format!("file is not valid UTF-8: {err}")))
}

/// Open an existing contained file for append (`O_NOFOLLOW` on Unix) after validating all
/// ancestors, link count, and `(dev, ino)` parity.
pub fn open_append_contained(notebook_dir: &Path, path: &Path) -> Result<File, CoreError> {
    open_append_contained_capped(notebook_dir, path, 0)
}

/// Open an existing contained file for append, checking that `current_len + append_bytes` does
/// not exceed `MAX_NOTE_BYTES` and refusing symlinks or hard-linked files.
pub fn open_append_contained_capped(
    notebook_dir: &Path,
    path: &Path,
    append_bytes: u64,
) -> Result<File, CoreError> {
    let resolved = validate_and_resolve_contained(notebook_dir, path)?;
    let lstat_meta = fs::symlink_metadata(&resolved)?;
    if lstat_meta.file_type().is_symlink() || !lstat_meta.file_type().is_file() {
        return Err(CoreError::InvalidInput(format!(
            "target is not a regular file: {}",
            resolved.display()
        )));
    }

    let mut opts = OpenOptions::new();
    opts.append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(win_fs::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(&resolved)?;
    let fstat_meta = file.metadata()?;
    if !fstat_meta.file_type().is_file() {
        return Err(CoreError::InvalidInput(format!(
            "target is not a regular file: {}",
            resolved.display()
        )));
    }
    if fstat_meta.len().saturating_add(append_bytes) > MAX_NOTE_BYTES {
        return Err(CoreError::InvalidInput(format!(
            "append would exceed maximum file size ({} bytes > {}): {}",
            fstat_meta.len().saturating_add(append_bytes),
            MAX_NOTE_BYTES,
            resolved.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fstat_meta.dev() != lstat_meta.dev() || fstat_meta.ino() != lstat_meta.ino() {
            return Err(CoreError::InvalidInput(format!(
                "file changed during open (possible symlink race): {}",
                resolved.display()
            )));
        }
        if fstat_meta.nlink() > 1 {
            return Err(CoreError::InvalidInput(format!(
                "refusing to append to hard-linked file: {}",
                resolved.display()
            )));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if lstat_meta.file_attributes() & win_fs::FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(CoreError::InvalidInput(format!(
                "symlink/reparse point inside notebook is not allowed: {}",
                resolved.display()
            )));
        }
        let info = win_fs::file_info(&file)?;
        if info.dw_file_attributes & win_fs::FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(CoreError::InvalidInput(format!(
                "file changed to reparse point during open: {}",
                resolved.display()
            )));
        }
        if info.n_number_of_links > 1 {
            return Err(CoreError::InvalidInput(format!(
                "refusing to append to hard-linked file: {}",
                resolved.display()
            )));
        }
    }
    Ok(file)
}

/// Atomically write `bytes` to `path` inside `notebook_dir`, verifying no symlinks along any
/// ancestor or at the target, creating `.blink-tmp-*` in the parent, syncing file + parent dir.
pub fn write_file_atomic_contained(
    notebook_dir: &Path,
    path: &Path,
    bytes: &[u8],
    create_only: bool,
) -> Result<(), CoreError> {
    if bytes.len() as u64 > MAX_NOTE_BYTES {
        return Err(CoreError::InvalidInput(format!(
            "content exceeds maximum size ({} bytes > {}): {}",
            bytes.len(),
            MAX_NOTE_BYTES,
            path.display()
        )));
    }
    let (rel_parts, resolved) = extract_relative_components(notebook_dir, path)?;
    validate_and_resolve_contained(notebook_dir, &resolved)?;

    // Ensure notebook root exists, then step-by-step create parent dirs while checking no symlinks.
    fs::create_dir_all(notebook_dir)?;
    let mut cur = canonicalize_best_effort(notebook_dir);
    if rel_parts.len() > 1 {
        for dir_part in &rel_parts[..rel_parts.len() - 1] {
            cur.push(dir_part);
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                        return Err(CoreError::InvalidInput(format!(
                            "unsafe parent directory inside notebook: {}",
                            cur.display()
                        )));
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => match fs::create_dir(&cur) {
                    Ok(()) => {
                        if let Some(gp) = cur.parent() {
                            sync_dir(gp)?;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        let meta = fs::symlink_metadata(&cur)?;
                        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                            return Err(CoreError::InvalidInput(format!(
                                "unsafe parent directory inside notebook: {}",
                                cur.display()
                            )));
                        }
                    }
                    Err(e) => return Err(CoreError::Io(e)),
                },
                Err(err) => return Err(CoreError::Io(err)),
            }
        }
    }

    let parent = resolved
        .parent()
        .ok_or_else(|| CoreError::InvalidInput("file has no parent directory".into()))?;

    let existing_perms = match fs::symlink_metadata(&resolved) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(CoreError::InvalidInput(format!(
                    "refusing to overwrite symlink or non-regular file: {}",
                    resolved.display()
                )));
            }
            if create_only {
                return Err(CoreError::Conflict(format!(
                    "file already exists: {}",
                    resolved.display()
                )));
            }
            Some(meta.permissions())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(CoreError::Io(err)),
    };

    let mut tmp = tempfile::Builder::new()
        .prefix(".blink-tmp-")
        .tempfile_in(parent)?;
    tmp.write_all(bytes)?;
    if let Some(perms) = existing_perms {
        tmp.as_file().set_permissions(perms)?;
    }
    tmp.as_file_mut().sync_all()?;
    validate_and_resolve_contained(notebook_dir, &resolved)?;

    if create_only {
        tmp.persist_noclobber(&resolved).map_err(|e| {
            if e.error.kind() == io::ErrorKind::AlreadyExists {
                CoreError::Conflict(format!("file already exists: {}", resolved.display()))
            } else {
                CoreError::Io(e.error)
            }
        })?;
    } else {
        tmp.persist(&resolved).map_err(|e| CoreError::Io(e.error))?;
    }

    sync_dir(parent)?;
    Ok(())
}

/// Convert an absolute or relative path inside `notebook_dir` into a normalized POSIX `/`
/// relative path (no leading `/`, no `.`/`..`).
pub fn rel_path_for(notebook_dir: &Path, path: &Path) -> Result<String, CoreError> {
    let (rel_parts, _) = extract_relative_components(notebook_dir, path)?;
    let joined: Vec<String> = rel_parts
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    Ok(joined.join("/"))
}

pub(crate) fn open_readonly_nofollow(path: &Path) -> Result<File, CoreError> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(win_fs::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    match opts.open(path) {
        Ok(f) => Ok(f),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Err(CoreError::NotFound(format!(
            "file not found: {}",
            path.display()
        ))),
        Err(err) => Err(CoreError::Io(err)),
    }
}

fn reject_unsafe_path_component(part: &std::ffi::OsStr, target: &Path) -> Result<(), CoreError> {
    let s = part.to_string_lossy();
    if s.is_empty()
        || s == "."
        || s == ".."
        || s.contains(':')
        || s.ends_with([' ', '.'])
        || s.chars().any(char::is_control)
    {
        return Err(CoreError::InvalidInput(format!(
            "unsafe path component in notebook path: {}",
            target.display()
        )));
    }
    if has_windows_reserved_device_name(&s) {
        return Err(CoreError::InvalidInput(format!(
            "reserved device name in notebook path: {}",
            target.display()
        )));
    }
    Ok(())
}

pub(crate) fn has_windows_reserved_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches([' ', '.'])
        .to_ascii_uppercase();
    is_windows_reserved_device_name(&stem)
}

pub(crate) fn is_windows_reserved_device_name(upper_stem: &str) -> bool {
    matches!(
        upper_stem,
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "CONIN$"
            | "CONOUT$"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

#[cfg(windows)]
pub(crate) mod win_fs {
    use std::fs::File;
    use std::io;
    use std::os::windows::io::AsRawHandle;

    pub(crate) const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    pub(crate) const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FileTime {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(crate) struct ByHandleFileInformation {
        pub dw_file_attributes: u32,
        ft_creation_time: FileTime,
        ft_last_access_time: FileTime,
        ft_last_write_time: FileTime,
        pub dw_volume_serial_number: u32,
        pub n_file_size_high: u32,
        pub n_file_size_low: u32,
        pub n_number_of_links: u32,
        pub n_file_index_high: u32,
        pub n_file_index_low: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(
            h_file: *mut core::ffi::c_void,
            lp_file_information: *mut ByHandleFileInformation,
        ) -> i32;
        fn FlushFileBuffers(h_file: *mut core::ffi::c_void) -> i32;
    }

    pub(crate) fn file_info(file: &File) -> io::Result<ByHandleFileInformation> {
        let mut info = std::mem::MaybeUninit::<ByHandleFileInformation>::zeroed();
        // SAFETY: `file` owns a valid Windows HANDLE for this call and `info` is properly aligned.
        let ok = unsafe {
            GetFileInformationByHandle(file.as_raw_handle() as *mut _, info.as_mut_ptr())
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            // SAFETY: `GetFileInformationByHandle` succeeded and initialized the entire struct.
            Ok(unsafe { info.assume_init() })
        }
    }

    pub(crate) fn flush_handle(file: &File) -> io::Result<()> {
        // SAFETY: `file` owns a valid Windows HANDLE for this call.
        let ok = unsafe { FlushFileBuffers(file.as_raw_handle() as *mut _) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        match File::open(dir) {
            Ok(d) => match d.sync_all() {
                Ok(()) => Ok(()),
                Err(err) => {
                    let raw = err.raw_os_error();
                    if raw == Some(libc::EINVAL) || raw == Some(libc::EBADF) {
                        Ok(())
                    } else {
                        Err(err)
                    }
                }
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let dir_handle = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(dir);
        match dir_handle {
            Ok(d) => match win_fs::flush_handle(&d) {
                Ok(()) => Ok(()),
                Err(err) => {
                    let raw = err.raw_os_error();
                    if matches!(
                        err.kind(),
                        io::ErrorKind::PermissionDenied
                            | io::ErrorKind::InvalidInput
                            | io::ErrorKind::Unsupported
                    ) || matches!(raw, Some(1 | 5 | 6 | 50 | 87))
                    {
                        Ok(())
                    } else {
                        Err(err)
                    }
                }
            },
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound
                        | io::ErrorKind::PermissionDenied
                        | io::ErrorKind::Unsupported
                ) =>
            {
                Ok(())
            }
            Err(err) => Err(err),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = dir;
        Ok(())
    }
}
