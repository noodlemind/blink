use std::fs;
use std::path::Path;

use chrono::{Duration, Local, NaiveDate};
use sha2::{Digest, Sha256};

use crate::paths::sidecar_path;
use crate::types::Entry;
use crate::ENTRY_DELIMITER;

/// Compute the deterministic 6-character lowercase hex docid for an entry.
pub fn compute_docid(path: &Path, line_start: u32, body: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    hasher.update(line_start.to_string().as_bytes());
    hasher.update(body.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    hex.chars().take(6).collect()
}

/// Extract a concise single-line title from an entry body.
pub fn extract_title(body: &str) -> String {
    let first = body.lines().next().unwrap_or("");
    let stripped = first
        .trim()
        .trim_start_matches('#')
        .trim()
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == ':')
        .trim();
    stripped.chars().take(200).collect()
}

/// Parse all `<!-- blink:entry -->` delimited entries from Markdown text.
///
/// `line_start` is 1-based and points to the `ENTRY_DELIMITER` line itself;
/// `line_end` is 1-based inclusive of the last line in the entry.
pub fn parse_entries(content: &str, path: &Path) -> Vec<Entry> {
    let lines: Vec<&str> = content.lines().collect();
    let created_at = file_date_iso(path);
    let mut entries = Vec::new();
    let mut current_body: Vec<&str> = Vec::new();
    let mut current_start: i32 = -1;

    for (i, line) in lines.iter().enumerate() {
        if line.trim() == ENTRY_DELIMITER {
            if current_start >= 0 && !current_body.is_empty() {
                let body = current_body.join("\n").trim().to_string();
                if !body.is_empty() {
                    let line_start = current_start as u32 + 1;
                    let line_end = i as u32;
                    entries.push(make_entry(path, &body, line_start, line_end, &created_at));
                }
            }
            current_start = i as i32;
            current_body.clear();
        } else if current_start >= 0 {
            current_body.push(line);
        }
    }

    if current_start >= 0 && !current_body.is_empty() {
        let body = current_body.join("\n").trim().to_string();
        if !body.is_empty() {
            let line_start = current_start as u32 + 1;
            let line_end = lines.len() as u32;
            entries.push(make_entry(path, &body, line_start, line_end, &created_at));
        }
    }

    entries
}

fn make_entry(
    path: &Path,
    body: &str,
    line_start: u32,
    line_end: u32,
    created_at: &str,
) -> Entry {
    Entry {
        docid: compute_docid(path, line_start, body),
        title: extract_title(body),
        body: body.to_string(),
        path: path.to_path_buf(),
        line_start,
        line_end,
        created_at: created_at.to_string(),
    }
}

/// Extract `YYYY-MM-DD` date from a daily Markdown filename.
pub fn file_date(path: &Path) -> Option<NaiveDate> {
    let name = path.file_name()?.to_str()?;
    let date_str = name.strip_suffix(".md")?;
    NaiveDate::parse_from_str(date_str, "%Y-%m-%d").ok()
}

/// Return ISO-8601 timestamp string for a daily Markdown file (or current local time for non-dated files).
pub fn file_date_iso(path: &Path) -> String {
    if let Some(date) = file_date(path) {
        return format!("{}T00:00:00.000Z", date.format("%Y-%m-%d"));
    }
    Local::now().to_rfc3339()
}

/// Return true if `path` is a `YYYY-MM-DD.md` file dated within the last `days` days (inclusive of today).
pub fn file_within_days(path: &Path, days: u32) -> bool {
    let Some(date) = file_date(path) else {
        return false;
    };
    let today = Local::now().date_naive();
    if date > today {
        return false;
    }
    match today.checked_sub_signed(Duration::days(days as i64)) {
        Some(cutoff) => date >= cutoff,
        None => true,
    }
}

/// Read line count and current byte length for `filepath`, validating the `.offset` sidecar
/// against the actual file byte length so manual edits in external editors self-heal.
///
/// The boolean return value indicates whether the `.offset` sidecar matched `byte_len`.
pub fn read_line_count_and_len(filepath: &Path) -> std::io::Result<(u32, u64, bool)> {
    let meta = fs::metadata(filepath)?;
    let byte_len = meta.len();
    let sidecar = sidecar_path(filepath);

    if let Ok(raw) = fs::read_to_string(&sidecar) {
        if let Some((len_str, count_str)) = raw.trim().split_once(':') {
            if let (Ok(saved_len), Ok(saved_lines)) =
                (len_str.parse::<u64>(), count_str.parse::<u32>())
            {
                if saved_len == byte_len {
                    return Ok((saved_lines, byte_len, true));
                }
            }
        }
    }

    let content = fs::read_to_string(filepath)?;
    let lines = content.lines().count() as u32;
    Ok((lines, byte_len, false))
}

/// Persist the `(byte_len, line_count)` sidecar next to `filepath`.
pub fn write_line_count_and_len(
    filepath: &Path,
    byte_len: u64,
    line_count: u32,
) -> std::io::Result<()> {
    let sidecar = sidecar_path(filepath);
    fs::write(sidecar, format!("{byte_len}:{line_count}"))
}
