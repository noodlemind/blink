use std::fs;
use std::io;
use std::path::Path;

use crate::storage::lock::with_notebook_lock;
use crate::storage::paths::Paths;

/// Replace a single 1-based line in a notebook file (line count unchanged).
pub fn replace_line(
    paths: &Paths,
    filepath: &Path,
    line: u32,
    new_content: &str,
) -> io::Result<()> {
    let lock_path = paths.active_notebook.join(".blink.lock");
    with_notebook_lock(&lock_path, || {
        let content = fs::read_to_string(filepath)?;
        let had_trailing_newline = content.ends_with('\n');
        let mut lines: Vec<&str> = content.lines().collect();
        let idx = line.saturating_sub(1) as usize;
        if idx >= lines.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("line {line} out of range (file has {} lines)", lines.len()),
            ));
        }
        lines[idx] = new_content;
        let mut out = lines.join("\n");
        if had_trailing_newline {
            out.push('\n');
        }
        let parent = filepath
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent directory"))?;
        let tmp = parent.join(format!(".blink-edit-{}.tmp", std::process::id()));
        fs::write(&tmp, out)?;
        fs::rename(&tmp, filepath)?;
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

        replace_line(&paths, &file, 2, "- [x] buy milk").unwrap();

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

        let err = replace_line(&paths, &file, 5, "nope").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }
}
