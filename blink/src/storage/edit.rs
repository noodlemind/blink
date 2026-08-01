use std::fs;
use std::io::{self, Write};
use std::path::Path;

use crate::storage::lock::with_notebook_lock;
use crate::storage::paths::Paths;

/// Replace a single 1-based line in a notebook file (line count unchanged).
///
/// `expected` is the line content the caller last observed; the write is a
/// compare-and-swap and is refused (`InvalidData`) if the line on disk no longer
/// matches, so a concurrent edit between read and write can never be clobbered.
/// The file's existing newline style (LF or CRLF) and trailing newline are kept.
pub fn replace_line(
    paths: &Paths,
    filepath: &Path,
    line: u32,
    expected: &str,
    new_content: &str,
) -> io::Result<()> {
    if line == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "line numbers are 1-based",
        ));
    }
    if new_content.contains(['\n', '\r']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "new_content must be a single line",
        ));
    }
    let lock_path = paths.active_notebook.join(".blink.lock");
    with_notebook_lock(&lock_path, || {
        let content = fs::read_to_string(filepath)?;
        let newline = if content.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let had_trailing_newline = content.ends_with('\n');
        let mut lines: Vec<&str> = content.lines().collect();
        let idx = line.saturating_sub(1) as usize;
        if idx >= lines.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("line {line} out of range (file has {} lines)", lines.len()),
            ));
        }
        if lines[idx] != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("line {line} changed since it was read"),
            ));
        }
        lines[idx] = new_content;
        let mut out = lines.join(newline);
        if had_trailing_newline {
            out.push_str(newline);
        }
        let parent = filepath
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent directory"))?;
        let permissions = fs::metadata(filepath)?.permissions();
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(out.as_bytes())?;
        tmp.as_file().set_permissions(permissions)?;
        tmp.as_file_mut().sync_all()?;
        tmp.persist(filepath).map_err(|error| error.error)?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::paths::Paths;

    #[test]
    fn replace_line_updates_target() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path().to_path_buf());
        paths.ensure_dirs().unwrap();
        let file = paths.active_notebook.join("2026-06-30.md");
        fs::write(&file, "# 2026-06-30\n- [ ] buy milk\n").unwrap();

        replace_line(&paths, &file, 2, "- [ ] buy milk", "- [x] buy milk").unwrap();

        let content = fs::read_to_string(&file).unwrap();
        assert!(content.contains("- [x] buy milk"));
        assert!(!content.contains("- [ ] buy milk"));
    }

    #[test]
    fn replace_line_rejects_out_of_range() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path().to_path_buf());
        paths.ensure_dirs().unwrap();
        let file = paths.active_notebook.join("2026-06-30.md");
        fs::write(&file, "one line\n").unwrap();

        let err = replace_line(&paths, &file, 5, "one line", "nope").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn replace_line_rejects_changed_line() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path().to_path_buf());
        paths.ensure_dirs().unwrap();
        let file = paths.active_notebook.join("2026-06-30.md");
        fs::write(&file, "alpha\nbravo\ncharlie\n").unwrap();

        // The caller expected "WRONG" but the file actually holds "bravo".
        let err = replace_line(&paths, &file, 2, "WRONG", "x").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        // The file must be left untouched on a compare-and-swap mismatch.
        let content = fs::read_to_string(&file).unwrap();
        assert_eq!(content, "alpha\nbravo\ncharlie\n");
    }

    #[test]
    fn replace_line_rejects_zero_line() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path().to_path_buf());
        paths.ensure_dirs().unwrap();
        let file = paths.active_notebook.join("2026-06-30.md");
        fs::write(&file, "alpha\nbravo\n").unwrap();

        // Line 0 is invalid (lines are 1-based) — it must not silently hit line 1,
        // even when `expected` happens to match line 1's content.
        let err = replace_line(&paths, &file, 0, "alpha", "x").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read_to_string(&file).unwrap(), "alpha\nbravo\n");
    }

    #[test]
    fn replace_line_rejects_multiline_new_content() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path().to_path_buf());
        paths.ensure_dirs().unwrap();
        let file = paths.active_notebook.join("2026-06-30.md");
        fs::write(&file, "alpha\nbravo\n").unwrap();

        // Multi-line replacement would change the line count and desync the sidecar.
        let err = replace_line(&paths, &file, 1, "alpha", "x\ny").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read_to_string(&file).unwrap(), "alpha\nbravo\n");
    }

    #[test]
    fn replace_line_preserves_crlf() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path().to_path_buf());
        paths.ensure_dirs().unwrap();
        let file = paths.active_notebook.join("2026-06-30.md");
        fs::write(&file, "alpha\r\nbravo\r\ncharlie\r\n").unwrap();

        replace_line(&paths, &file, 2, "bravo", "bravo done").unwrap();

        let content = fs::read_to_string(&file).unwrap();
        assert_eq!(content, "alpha\r\nbravo done\r\ncharlie\r\n");
    }
}
