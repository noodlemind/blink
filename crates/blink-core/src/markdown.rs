use std::fs::{self, OpenOptions};
use std::io::Read as _;
use std::path::Path;

use chrono::{Duration, Local, NaiveDate};
use sha2::{Digest, Sha256};

use crate::fs_safe::MAX_NOTE_BYTES;
use crate::paths::sidecar_path;
use crate::types::{BlockNode, Entry, ExtractedLink, LinkKind, NoteFrontmatter};

/// Compute the deterministic 6-character lowercase hex docid for an entry or block.
pub fn compute_docid(path: &Path, line_start: u32, body: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    hasher.update(line_start.to_string().as_bytes());
    hasher.update(body.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    hex.chars().take(6).collect()
}

/// Normalize a node title or alias for case-insensitive graph matching.
pub fn normalize_node_key(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Strip outer `[[...]]`, `@[...]`, `@[[...]]`, `#[...]`, `#[[...]]`, `@`, or `#` from a node query.
pub fn unwrap_node_target(raw: &str) -> &str {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix('@').or_else(|| s.strip_prefix('#')) {
        if let Some(inner) = rest.strip_prefix("[[").and_then(|r| r.strip_suffix("]]")) {
            let trimmed = inner.trim();
            if !trimmed.is_empty() && !trimmed.contains("]]") && !trimmed.contains('\n') {
                return trimmed;
            }
        }
        if let Some(inner) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            let trimmed = inner.trim();
            if !trimmed.is_empty()
                && !trimmed.contains('[')
                && !trimmed.contains(']')
                && !trimmed.contains('\n')
            {
                return trimmed;
            }
        }
        return rest.trim();
    }
    if let Some(inner) = s.strip_prefix("[[").and_then(|r| r.strip_suffix("]]")) {
        let trimmed = inner.trim();
        if !trimmed.is_empty() && !trimmed.contains("]]") && !trimmed.contains('\n') {
            return trimmed;
        }
    }
    s
}

/// Convert a note title into a filesystem-safe lowercase ASCII slug (max 64 chars).
pub fn slugify(title: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_end_matches('-').to_string();
    if trimmed.is_empty() {
        "note".into()
    } else {
        trimmed
    }
}

/// Strip leading bullet marker, `#` heading markers, and `HH:MM ` prefix to produce a concise title.
pub fn extract_title(body: &str) -> String {
    let first = body.lines().next().unwrap_or("");
    let no_bullet = strip_bullet_prefix(first.trim()).unwrap_or(first.trim());
    let no_heading = no_bullet.trim_start_matches('#').trim();
    let stripped = strip_hhmm_prefix(no_heading).trim();
    stripped.chars().take(200).collect()
}

fn strip_hhmm_prefix(s: &str) -> &str {
    let bytes = s.as_bytes();
    if bytes.len() >= 6
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2] == b':'
        && bytes[3].is_ascii_digit()
        && bytes[4].is_ascii_digit()
        && bytes[5] == b' '
    {
        return &s[6..];
    }
    s
}

/// Return `Some(rest)` if `line` (without leading spaces) begins with `- `, `* `, or `+ `.
pub fn strip_bullet_prefix(trimmed_start: &str) -> Option<&str> {
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed_start.strip_prefix(bullet) {
            return Some(rest);
        }
    }
    None
}

pub fn is_bullet_line(line: &str) -> bool {
    strip_bullet_prefix(line.trim_start()).is_some()
}

fn is_html_comment_line(trimmed: &str) -> bool {
    trimmed.starts_with("<!--") && trimmed.ends_with("-->")
}

pub fn leading_spaces(line: &str) -> usize {
    line.bytes().take_while(|b| *b == b' ').count()
}

/// Parse leading YAML frontmatter (`---` ... `---`). Returns `(frontmatter, body_start_line_idx)`.
pub fn parse_frontmatter(content: &str) -> (NoteFrontmatter, usize) {
    let parsed = crate::frontmatter::parse_yaml_frontmatter(content);
    let fm = NoteFrontmatter {
        id: parsed.id(),
        title: parsed.title(),
        created: parsed.created(),
        aliases: parsed.aliases(),
        tags: parsed.tags(),
    };
    (fm, parsed.body_start_line)
}

/// Detect whether a Markdown file should be parsed as a permanent Zettel note rather than a daily outliner.
pub fn is_zettel_content(content: &str, path: &Path) -> bool {
    let in_notes_dir = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        == Some("notes");
    in_notes_dir || content.lines().next().map(|l| l.trim()) == Some("---")
}

/// Parse entries from a daily outliner `.md` file or a permanent Zettel note `.md` file.
pub fn parse_entries(content: &str, path: &Path) -> Vec<Entry> {
    if is_zettel_content(content, path) {
        return parse_zettel_entry(content, path);
    }
    parse_daily_outliner_entries(content, path)
}

fn parse_zettel_entry(content: &str, path: &Path) -> Vec<Entry> {
    let lines: Vec<&str> = content.lines().collect();
    let (fm, body_start_idx) = parse_frontmatter(content);

    let mut first_non_blank = None;
    let mut last_non_blank = None;
    for (idx, line) in lines.iter().enumerate().skip(body_start_idx) {
        if !line.trim().is_empty() {
            if first_non_blank.is_none() {
                first_non_blank = Some(idx);
            }
            last_non_blank = Some(idx);
        }
    }

    let (Some(start_idx), Some(end_idx)) = (first_non_blank, last_non_blank) else {
        return Vec::new();
    };

    let body = lines[start_idx..=end_idx].join("\n");
    let line_start = (start_idx + 1) as u32;
    let line_end = (end_idx + 1) as u32;
    let created_at = fm.created.unwrap_or_else(|| file_date_iso(path));
    let title = fm.title.unwrap_or_else(|| {
        lines[start_idx..=end_idx]
            .iter()
            .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
            .unwrap_or_else(|| note_stem_title(path))
    });

    vec![Entry {
        docid: compute_docid(path, line_start, &body),
        title,
        body,
        path: path.to_path_buf(),
        line_start,
        line_end,
        created_at,
    }]
}

fn parse_daily_outliner_entries(content: &str, path: &Path) -> Vec<Entry> {
    let lines: Vec<&str> = content.lines().collect();
    let created_at = file_date_iso(path);
    let mut entries = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty()
            || is_html_comment_line(trimmed)
            || (leading_spaces(line) == 0 && trimmed.starts_with('#'))
        {
            i += 1;
            continue;
        }

        let start_idx = i;
        if leading_spaces(line) == 0 && is_bullet_line(line) {
            let mut end_idx = i;
            i += 1;
            while i < lines.len() {
                let next = lines[i];
                if next.trim().is_empty() {
                    break;
                }
                if leading_spaces(next) > 0 {
                    end_idx = i;
                    i += 1;
                } else {
                    break;
                }
            }
            let body = lines[start_idx..=end_idx].join("\n");
            let line_start = (start_idx + 1) as u32;
            let line_end = (end_idx + 1) as u32;
            entries.push(Entry {
                docid: compute_docid(path, line_start, &body),
                title: extract_title(&body),
                body,
                path: path.to_path_buf(),
                line_start,
                line_end,
                created_at: created_at.clone(),
            });
        } else {
            // Standalone unindented paragraph in a manually edited file.
            let mut end_idx = i;
            i += 1;
            while i < lines.len() {
                let next = lines[i];
                let next_trimmed = next.trim();
                if next_trimmed.is_empty()
                    || is_html_comment_line(next_trimmed)
                    || (leading_spaces(next) == 0
                        && (is_bullet_line(next) || next_trimmed.starts_with('#')))
                {
                    break;
                }
                end_idx = i;
                i += 1;
            }
            let body = lines[start_idx..=end_idx].join("\n");
            let line_start = (start_idx + 1) as u32;
            let line_end = (end_idx + 1) as u32;
            entries.push(Entry {
                docid: compute_docid(path, line_start, &body),
                title: extract_title(&body),
                body,
                path: path.to_path_buf(),
                line_start,
                line_end,
                created_at: created_at.clone(),
            });
        }
    }

    entries
}

/// Parse every bullet/block line in `content`, preserving parent-child indentation tree.
pub fn parse_blocks(content: &str, path: &Path) -> Vec<BlockNode> {
    let lines: Vec<&str> = content.lines().collect();
    let (_, start_idx) = if is_zettel_content(content, path) {
        parse_frontmatter(content)
    } else {
        (NoteFrontmatter::default(), 0)
    };

    let entries = parse_entries(content, path);
    let mut blocks = Vec::new();
    let mut indent_stack: Vec<(usize, u32)> = Vec::new(); // (indent_spaces, 1-based line)

    for (idx, line) in lines.iter().enumerate().skip(start_idx) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            indent_stack.clear();
            continue;
        }
        let line_no = (idx + 1) as u32;
        if is_html_comment_line(trimmed) || (leading_spaces(line) == 0 && trimmed.starts_with('#'))
        {
            continue;
        }

        let parent_docid = entries
            .iter()
            .find(|e| line_no >= e.line_start && line_no <= e.line_end)
            .map(|e| e.docid.clone())
            .unwrap_or_else(|| compute_docid(path, line_no, trimmed));

        let indent = leading_spaces(line);
        if is_bullet_line(line) {
            while let Some(&(top_indent, _)) = indent_stack.last() {
                if top_indent >= indent {
                    indent_stack.pop();
                } else {
                    break;
                }
            }
            let parent_line = indent_stack.last().map(|&(_, pl)| pl);
            let depth = indent_stack.len() as u32;
            let text = strip_bullet_prefix(line.trim_start())
                .unwrap_or(trimmed)
                .to_string();
            blocks.push(BlockNode {
                line: line_no,
                parent_line,
                depth,
                text,
                docid: parent_docid,
            });
            indent_stack.push((indent, line_no));
        } else {
            let parent_line = indent_stack.last().map(|&(_, pl)| pl);
            let depth = indent_stack.len() as u32;
            blocks.push(BlockNode {
                line: line_no,
                parent_line,
                depth,
                text: trimmed.to_string(),
                docid: parent_docid,
            });
        }
    }

    blocks
}

/// Extract `[[wikilinks]]` (`[[Target]]` / `[[Target|Display]]`) and `#tags` while skipping code spans.
pub fn extract_links(text: &str) -> Vec<ExtractedLink> {
    let mut links = Vec::new();
    let mut in_fence = false;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }

        let stripped = strip_inline_code(raw_line);
        extract_wikilinks_from_line(&stripped, &mut links);
        extract_tags_from_line(&stripped, &mut links);
        extract_mentions_from_line(&stripped, &mut links);
    }

    links
}

/// Replace inline backtick code spans with spaces to preserve byte/word boundaries.
pub fn strip_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for ch in line.chars() {
        if ch == '`' {
            in_code = !in_code;
            out.push(' ');
        } else if in_code {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

fn extract_wikilinks_from_line(line: &str, out: &mut Vec<ExtractedLink>) {
    let bytes = line.as_bytes();
    let mut pos = 0usize;
    while let Some(rel_open) = line[pos..].find("[[") {
        let open = pos + rel_open;
        let after_open = &line[open + 2..];
        let Some(close) = after_open.find("]]") else {
            break;
        };
        let preceded_by_sigil = open > 0 && matches!(bytes[open - 1], b'@' | b'#');
        if !preceded_by_sigil {
            let inside = after_open[..close].trim();
            if !inside.is_empty() && !inside.contains('\n') {
                let (target, display) = match inside.split_once('|') {
                    Some((t, d)) => (t.trim(), Some(d.trim().to_string())),
                    None => (inside, None),
                };
                if !target.is_empty() {
                    out.push(ExtractedLink {
                        target: target.to_string(),
                        display: display.filter(|d| !d.is_empty()),
                        kind: LinkKind::Wikilink,
                    });
                }
            }
        }
        pos = open + 2 + close + 2;
    }
}

fn extract_tags_from_line(line: &str, out: &mut Vec<ExtractedLink>) {
    extract_sigil_links_from_line(
        line,
        b'#',
        LinkKind::Tag,
        |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/'),
        '/',
        out,
    );
}

fn extract_mentions_from_line(line: &str, out: &mut Vec<ExtractedLink>) {
    extract_sigil_links_from_line(
        line,
        b'@',
        LinkKind::Mention,
        |b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'),
        '.',
        out,
    );
}

fn extract_sigil_links_from_line(
    line: &str,
    sigil: u8,
    kind: LinkKind,
    allowed_byte: fn(u8) -> bool,
    trim_trailing: char,
    out: &mut Vec<ExtractedLink>,
) {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == sigil {
            let boundary_ok = i == 0
                || bytes[i - 1].is_ascii_whitespace()
                || matches!(bytes[i - 1], b'(' | b'[' | b',' | b':');
            if boundary_ok && i + 1 < bytes.len() {
                if let Some((target, consumed)) = parse_bracketed_sigil(&line[i + 1..]) {
                    out.push(ExtractedLink {
                        target: target.to_string(),
                        display: None,
                        kind,
                    });
                    i = i + 1 + consumed;
                    continue;
                }
                if bytes[i + 1].is_ascii_alphabetic() {
                    let start = i + 1;
                    let mut end = start;
                    while end < bytes.len() && allowed_byte(bytes[end]) {
                        end += 1;
                    }
                    let target = line[start..end].trim_end_matches(trim_trailing);
                    if !target.is_empty() {
                        out.push(ExtractedLink {
                            target: target.to_string(),
                            display: None,
                            kind,
                        });
                    }
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
}

fn parse_bracketed_sigil(after_sigil: &str) -> Option<(&str, usize)> {
    if let Some(rest) = after_sigil.strip_prefix("[[") {
        let close = rest.find("]]")?;
        let inner = rest[..close].trim();
        if inner.is_empty() || inner.contains('\n') {
            return None;
        }
        return Some((inner, 2 + close + 2));
    }
    if let Some(rest) = after_sigil.strip_prefix('[') {
        let close = rest.find(']')?;
        if rest[close + 1..].starts_with('(') {
            return None;
        }
        let inner = rest[..close].trim();
        if inner.is_empty() || inner.contains('\n') || inner.contains('[') {
            return None;
        }
        return Some((inner, 1 + close + 1));
    }
    None
}

/// Extract a human-readable title fallback from a `notes/YYYYMMDDHHMM-slug.md` stem.
pub fn note_stem_title(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("note");
    let without_id = if let Some((prefix, rest)) = stem.split_once('-') {
        if prefix.len() >= 12 && prefix.bytes().all(|b| b.is_ascii_digit()) {
            rest
        } else {
            stem
        }
    } else {
        stem
    };
    without_id.replace('-', " ")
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

/// Read line count and current byte length for `filepath`, validating an explicit `.offset` sidecar
/// against the actual file byte length so manual edits in external editors self-heal.
///
/// The boolean return value indicates whether the `.offset` sidecar matched `byte_len`.
pub fn read_line_count_and_len_with_sidecar(
    filepath: &Path,
    sidecar: &Path,
) -> std::io::Result<(u32, u64, bool)> {
    let meta = fs::symlink_metadata(filepath)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to read symlink or non-regular file: {}",
                filepath.display()
            ),
        ));
    }
    let byte_len = meta.len();
    if byte_len > MAX_NOTE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "file exceeds maximum size ({byte_len} bytes > {MAX_NOTE_BYTES}): {}",
                filepath.display()
            ),
        ));
    }

    if let Ok(raw) = fs::read_to_string(sidecar) {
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

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts.open(filepath)?;
    let fmeta = file.metadata()?;
    if !fmeta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("target is not a regular file: {}", filepath.display()),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fmeta.dev() != meta.dev() || fmeta.ino() != meta.ino() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "file changed during open (possible symlink race): {}",
                    filepath.display()
                ),
            ));
        }
    }
    let cap = (byte_len as usize).min(MAX_NOTE_BYTES as usize);
    let mut bytes = Vec::with_capacity(cap);
    file.take(MAX_NOTE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_NOTE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "file exceeds maximum size ({} bytes > {MAX_NOTE_BYTES}): {}",
                bytes.len(),
                filepath.display()
            ),
        ));
    }
    let content = String::from_utf8(bytes).map_err(|err| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("file is not valid UTF-8: {err}"),
        )
    })?;
    let lines = content.lines().count() as u32;
    Ok((lines, content.len() as u64, false))
}

/// Persist the `(byte_len, line_count)` sidecar to an explicit `sidecar` path,
/// creating parent directories if needed.
#[allow(clippy::disallowed_methods)] // Fast-path cache sidecar (.offset) outside the Markdown notebook.
pub fn write_line_count_and_len_to_sidecar(
    sidecar: &Path,
    byte_len: u64,
    line_count: u32,
) -> std::io::Result<()> {
    let payload = format!("{byte_len}:{line_count}");
    match fs::write(sidecar, &payload) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = sidecar.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(sidecar, &payload)
        }
        Err(err) => Err(err),
    }
}

/// Read line count and current byte length for `filepath`, validating the `.offset` sidecar
/// against the actual file byte length so manual edits in external editors self-heal.
///
/// The boolean return value indicates whether the `.offset` sidecar matched `byte_len`.
pub fn read_line_count_and_len(filepath: &Path) -> std::io::Result<(u32, u64, bool)> {
    let sidecar = sidecar_path(filepath);
    read_line_count_and_len_with_sidecar(filepath, &sidecar)
}

/// Persist the `(byte_len, line_count)` sidecar for `filepath`.
pub fn write_line_count_and_len(
    filepath: &Path,
    byte_len: u64,
    line_count: u32,
) -> std::io::Result<()> {
    let sidecar = sidecar_path(filepath);
    write_line_count_and_len_to_sidecar(&sidecar, byte_len, line_count)
}
