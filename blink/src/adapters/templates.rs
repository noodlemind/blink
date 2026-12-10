use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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

pub fn list_templates(dir: &Path) -> io::Result<Vec<TemplateSummary>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("md") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let raw = fs::read_to_string(&path).unwrap_or_default();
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
    match fs::read_to_string(&slug_path) {
        Ok(content) => {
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
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    if clean != slug {
        let exact_path = dir.join(format!("{clean}.md"));
        match fs::read_to_string(&exact_path) {
            Ok(content) => {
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
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

pub fn create_template(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let slug = slugify_template_name(name)?;
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("{slug}.md"));
    if !path.exists() {
        let display_name = name.trim();
        let starter = format!("{display_name} ({{{{date}}}})\n  - {{{{cursor}}}}\n");
        // Templates live outside the Markdown notebook directory.
        let mut tmp = tempfile::Builder::new()
            .prefix(".blink-template-")
            .tempfile_in(dir)?;
        use std::io::Write as _;
        tmp.write_all(starter.as_bytes())?;
        tmp.as_file_mut().sync_all()?;
        tmp.persist(&path).map_err(|e| e.error)?;
    }
    Ok(path)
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
    let trimmed = raw.trim().trim_end_matches(".md");
    if trimmed.is_empty()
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
    }
}
