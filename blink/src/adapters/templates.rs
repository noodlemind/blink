use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use blink_core::fs_safe::MAX_NOTE_BYTES;
use chrono::{DateTime, Duration, Local};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateSummary {
    pub name: String,
    pub path: PathBuf,
    pub preview: String,
}

fn template_preview(raw: &str) -> String {
    raw.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .chars()
        .take(48)
        .collect()
}

fn read_regular_template(path: &Path) -> io::Result<Option<String>> {
    let lstat_meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if lstat_meta.file_type().is_symlink() || !lstat_meta.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("template must be a regular file: {}", path.display()),
        ));
    }
    if lstat_meta.len() > MAX_NOTE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("template exceeds maximum size: {}", path.display()),
        ));
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts.open(path)?;
    let fstat_meta = file.metadata()?;
    if !fstat_meta.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("template must be a regular file: {}", path.display()),
        ));
    }
    if fstat_meta.len() > MAX_NOTE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("template exceeds maximum size: {}", path.display()),
        ));
    }
    let mut buf = Vec::with_capacity((fstat_meta.len() as usize).min(MAX_NOTE_BYTES as usize));
    file.take(MAX_NOTE_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_NOTE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("template exceeds maximum size: {}", path.display()),
        ));
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn list_templates(dir: &Path) -> io::Result<Vec<TemplateSummary>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink()
            || !meta.file_type().is_file()
            || meta.len() > MAX_NOTE_BYTES
            || path.extension().and_then(|s| s.to_str()) != Some("md")
        {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if stem.starts_with('.') {
            continue;
        }
        let Ok(Some(raw)) = read_regular_template(&path) else {
            continue;
        };
        let preview = template_preview(&raw);
        items.push(TemplateSummary {
            name: stem.to_string(),
            path,
            preview,
        });
    }
    items.sort_by_key(|a| a.name.to_ascii_lowercase());
    Ok(items)
}

pub fn load_template(dir: &Path, name: &str) -> io::Result<Option<(TemplateSummary, String)>> {
    let clean = sanitize_template_name(name)?;
    let slug = slugify_template_name(name)?;
    let slug_path = dir.join(format!("{slug}.md"));
    if let Some(content) = read_regular_template(&slug_path)? {
        let preview = template_preview(&content);
        return Ok(Some((
            TemplateSummary {
                name: slug,
                path: slug_path,
                preview,
            },
            content,
        )));
    }
    if clean != slug {
        let exact_path = dir.join(format!("{clean}.md"));
        if let Some(content) = read_regular_template(&exact_path)? {
            let preview = template_preview(&content);
            return Ok(Some((
                TemplateSummary {
                    name: clean,
                    path: exact_path,
                    preview,
                },
                content,
            )));
        }
    }
    Ok(None)
}

pub fn create_template(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let slug = slugify_template_name(name)?;
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("{slug}.md"));
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("template path is not a regular file: {}", path.display()),
                ));
            }
            return Ok(path);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let display_name = name.trim();
    let starter = format!("{display_name} ({{{{date}}}})\n  - {{{{cursor}}}}\n");
    match OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(mut file) => {
            file.write_all(starter.as_bytes())?;
            file.sync_all()?;
            Ok(path)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("template path is not a regular file: {}", path.display()),
                ));
            }
            Ok(path)
        }
        Err(e) => Err(e),
    }
}

/// Expand static placeholders (`{{date}}`, `{{tomorrow}}`, `{{time}}`, `{{day}}`) and return
/// `(expanded_text, cursor_byte_offset)` after removing the first `{{cursor}}` marker.
pub fn render_template(raw: &str, now: DateTime<Local>) -> (String, Option<usize>) {
    let normalized = raw.replace("\r\n", "\n");
    let date_iso = now.format("%Y-%m-%d").to_string();
    let tomorrow_iso = (now.date_naive() + Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    let time_hhmm = now.format("%H:%M").to_string();
    let day_label = now.format("%a, %b %-d").to_string();

    let expanded = normalized
        .replace("{{date}}", &date_iso)
        .replace("{{tomorrow}}", &tomorrow_iso)
        .replace("{{time}}", &time_hhmm)
        .replace("{{day}}", &day_label);

    if let Some(pos) = expanded.find("{{cursor}}") {
        let mut without_cursor = String::with_capacity(expanded.len());
        without_cursor.push_str(&expanded[..pos]);
        without_cursor.push_str(&expanded[pos + "{{cursor}}".len()..]);
        let trimmed = without_cursor.trim_end_matches('\n').to_string();
        let bounded = pos.min(trimmed.len());
        (trimmed, Some(bounded))
    } else {
        (expanded.trim_end_matches('\n').to_string(), None)
    }
}

fn sanitize_template_name(raw: &str) -> io::Result<String> {
    let trimmed_raw = raw.trim();
    let trimmed = trimmed_raw
        .strip_suffix(".md")
        .unwrap_or(trimmed_raw)
        .trim();
    if trimmed.is_empty()
        || trimmed.starts_with('.')
        || trimmed.contains('\0')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid template name",
        ));
    }
    Ok(trimmed.to_string())
}

fn slugify_template_name(raw: &str) -> io::Result<String> {
    let clean = sanitize_template_name(raw)?;
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in clean.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid template name",
        ));
    }
    Ok(slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_create_load_render_and_reject_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let path = create_template(dir.path(), "Daily Standup").unwrap();
        assert!(path.ends_with("daily-standup.md"));

        let list = list_templates(dir.path()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "daily-standup");

        let (summary, raw) = load_template(dir.path(), "daily-standup").unwrap().unwrap();
        assert_eq!(summary.name, "daily-standup");
        let (by_title, _) = load_template(dir.path(), "Daily Standup").unwrap().unwrap();
        assert_eq!(by_title.name, "daily-standup");
        assert!(load_template(dir.path(), "nonexistent").unwrap().is_none());
        let (rendered, cursor) = render_template(&format!("{raw}{{{{unknown}}}}"), Local::now());
        assert!(rendered.contains(&Local::now().format("%Y-%m-%d").to_string()));
        assert!(rendered.contains("{{unknown}}"));
        assert!(!rendered.contains("{{cursor}}"));
        assert!(cursor.is_some());

        assert!(load_template(dir.path(), "../secret").is_err());
        assert!(create_template(dir.path(), "foo/bar").is_err());
        assert!(load_template(dir.path(), ".hidden").is_err());
        assert!(create_template(dir.path(), ".hidden").is_err());
        assert!(load_template(dir.path(), "foo\0bar").is_err());
        let double_ext = create_template(dir.path(), "foo.md.md").unwrap();
        assert_eq!(double_ext.file_name().unwrap(), "foo-md.md");
        assert!(load_template(dir.path(), "foo").unwrap().is_none());
        #[cfg(unix)]
        {
            let outside_dir = tempfile::tempdir().unwrap();
            let target = outside_dir.path().join("outside.md");
            let mut f = fs::File::create(&target).unwrap();
            f.write_all(b"outside").unwrap();
            let link = dir.path().join("sym.md");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(load_template(dir.path(), "sym").is_err());
        }
    }
}
