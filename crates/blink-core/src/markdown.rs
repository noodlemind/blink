use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Component, Path};

use chrono::{Duration, Local, NaiveDate};
use sha2::{Digest, Sha256};

use crate::fs_safe::{open_readonly_nofollow, MAX_NOTE_BYTES};
use crate::paths::sidecar_path;
pub use crate::types::LinkKind;
use crate::types::{BlockNode, Entry, ExtractedLink, NoteFrontmatter};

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
            if !trimmed.is_empty()
                && !trimmed.contains("[[")
                && !trimmed.contains("]]")
                && !trimmed.contains('\n')
            {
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
        if !trimmed.is_empty()
            && !trimmed.contains("[[")
            && !trimmed.contains("]]")
            && !trimmed.contains('\n')
        {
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

/// Strip leading bullet marker, ATX heading markers, and `HH:MM ` prefix to produce a concise title.
pub fn extract_title(body: &str) -> String {
    let first = body.lines().next().unwrap_or("");
    let no_bullet = strip_bullet_prefix(first.trim()).unwrap_or(first.trim());
    let no_heading = if is_atx_heading(no_bullet) {
        no_bullet.trim_start_matches('#').trim()
    } else {
        no_bullet
    };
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

/// Return `true` if `trimmed` is a Markdown ATX heading (`#`..`######` followed by whitespace or EOL).
pub fn is_atx_heading(trimmed: &str) -> bool {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return false;
    }
    matches!(trimmed.as_bytes().get(hashes), None | Some(b' ' | b'\t'))
}

pub(crate) fn is_markdown_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

pub fn leading_spaces(line: &str) -> usize {
    line.bytes().take_while(|b| *b == b' ').count()
}

/// Count leading indentation width (spaces count as 1, tabs count as 4).
pub fn leading_indent(line: &str) -> usize {
    line.bytes()
        .take_while(|b| matches!(*b, b' ' | b'\t'))
        .map(|b| if b == b'\t' { 4 } else { 1 })
        .sum()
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

fn is_notes_component(name: &std::ffi::OsStr) -> bool {
    let s = name.to_string_lossy();
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        s.eq_ignore_ascii_case("notes")
    } else {
        s == "notes"
    }
}

/// Detect whether a Markdown file should be parsed as a permanent Zettel note rather than a daily outliner.
pub fn is_zettel_content(content: &str, path: &Path) -> bool {
    if crate::frontmatter::split_frontmatter_span(content).is_some() {
        return true;
    }
    let is_unrooted_relative = !path
        .components()
        .any(|comp| matches!(comp, Component::Prefix(_) | Component::RootDir));
    let in_notes_dir = if is_unrooted_relative {
        let mut comps = path.components().filter_map(|comp| match comp {
            Component::Normal(name) => Some(name),
            _ => None,
        });
        let first = comps.next();
        let has_leaf = comps.next().is_some();
        first.is_some_and(is_notes_component) && has_leaf
    } else {
        let comps: Vec<&std::ffi::OsStr> = path
            .components()
            .filter_map(|comp| match comp {
                Component::Normal(name) => Some(name),
                _ => None,
            })
            .collect();
        if let Some(nb_idx) = comps.iter().rposition(|name| {
            let s = name.to_string_lossy();
            if cfg!(any(target_os = "macos", target_os = "windows")) {
                s.eq_ignore_ascii_case("notebooks")
            } else {
                s == "notebooks"
            }
        }) {
            // Expect `<...>/notebooks/<notebook...>/notes/.../<file>` (not daily YYYY-MM-DD.md files)
            comps.len() >= nb_idx + 4
                && file_date(path).is_none()
                && comps[nb_idx + 2..comps.len() - 1]
                    .iter()
                    .any(|comp| is_notes_component(comp))
        } else {
            file_date(path).is_none()
                && comps[..comps.len().saturating_sub(1)]
                    .iter()
                    .any(|comp| is_notes_component(comp))
        }
    };
    in_notes_dir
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
            || (leading_indent(line) == 0 && is_atx_heading(trimmed))
        {
            i += 1;
            continue;
        }

        let start_idx = i;
        if leading_indent(line) == 0 && is_bullet_line(line) {
            let mut end_idx = i;
            i += 1;
            while i < lines.len() {
                let next = lines[i];
                if next.trim().is_empty() {
                    break;
                }
                if leading_indent(next) > 0 {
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
                    || (leading_indent(next) == 0
                        && (is_bullet_line(next) || is_atx_heading(next_trimmed)))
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
    let mut indent_stack: Vec<(usize, u32)> = Vec::new(); // (indent_width, 1-based line)
    let mut entry_idx = 0usize;

    for (idx, line) in lines.iter().enumerate().skip(start_idx) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            indent_stack.clear();
            continue;
        }
        let line_no = (idx + 1) as u32;
        if is_html_comment_line(trimmed) || (leading_indent(line) == 0 && is_atx_heading(trimmed)) {
            continue;
        }

        while entry_idx < entries.len() && entries[entry_idx].line_end < line_no {
            entry_idx += 1;
        }
        let parent_docid = entries
            .get(entry_idx)
            .filter(|e| line_no >= e.line_start && line_no <= e.line_end)
            .map(|e| e.docid.clone())
            .unwrap_or_else(|| compute_docid(path, line_no, trimmed));

        let indent = leading_indent(line);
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

/// Extract `[[wikilinks]]`, `#tags`, and `@mentions` while skipping code spans and fenced blocks.
pub fn extract_links(text: &str) -> Vec<ExtractedLink> {
    let mut links = Vec::new();
    let mut fence: Option<(u8, usize)> = None;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim_start();
        if let Some((fence_ch, open_len)) = fence {
            let count = trimmed.bytes().take_while(|&b| b == fence_ch).count();
            if count >= open_len && trimmed[count..].trim().is_empty() {
                fence = None;
            }
            continue;
        }

        if let Some(first) = trimmed.bytes().next() {
            if first == b'`' || first == b'~' {
                let count = trimmed.bytes().take_while(|&b| b == first).count();
                if count >= 3 && (first == b'~' || !trimmed[count..].contains('`')) {
                    fence = Some((first, count));
                    continue;
                }
            }
        }

        let stripped = strip_inline_code(raw_line);
        extract_wikilinks_from_line(&stripped, &mut links);
        extract_tags_from_line(&stripped, &mut links);
        extract_mentions_from_line(&stripped, &mut links);
    }

    links
}

/// Replace inline backtick code spans with spaces while preserving unmatched backtick runs.
pub fn strip_inline_code(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run_len = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            let mut search = i + run_len;
            let mut close_end = None;
            while search < bytes.len() {
                if bytes[search] == b'`' {
                    let close_len = bytes[search..].iter().take_while(|&&b| b == b'`').count();
                    if close_len == run_len {
                        close_end = Some(search + close_len);
                        break;
                    }
                    search += close_len;
                } else {
                    search += 1;
                }
            }
            if let Some(end) = close_end {
                for _ in line[i..end].chars() {
                    out.push(' ');
                }
                i = end;
            } else {
                for _ in 0..run_len {
                    out.push('`');
                }
                i += run_len;
            }
        } else {
            let ch = line[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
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
        if let Some(inner_open) = after_open[..close].find("[[") {
            pos = open + 2 + inner_open;
            continue;
        }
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
        if inner.is_empty() || inner.contains('\n') || inner.contains("[[") {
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

/// Extract a human-readable title fallback from a note filename stem (e.g. `notes/YYYYMMDDHHMM-slug.md`).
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
    if name.len() != 13 || !name[10..].eq_ignore_ascii_case(".md") {
        return None;
    }
    NaiveDate::parse_from_str(&name[..10], "%Y-%m-%d").ok()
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

/// Parse a `.offset` sidecar payload (`<byte_len>:<line_count>` or `<byte_len>:<line_count>:<0|1>`).
pub(crate) fn parse_sidecar_payload(raw: &str) -> Option<(u64, u32, Option<bool>)> {
    let mut parts = raw.trim().split(':');
    let len = parts.next()?.parse::<u64>().ok()?;
    let lines = parts.next()?.parse::<u32>().ok()?;
    let ends_with_nl = match parts.next() {
        None => None,
        Some("0") => Some(false),
        Some("1") => Some(true),
        Some(_) => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((len, lines, ends_with_nl))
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
        if let Some((saved_len, saved_lines, _)) = parse_sidecar_payload(&raw) {
            if saved_len == byte_len {
                return Ok((saved_lines, byte_len, true));
            }
        }
    }

    let file = open_readonly_nofollow(filepath).map_err(|err| match err {
        crate::error::CoreError::Io(io_err) => io_err,
        other => std::io::Error::new(std::io::ErrorKind::InvalidInput, other.to_string()),
    })?;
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
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let info = crate::fs_safe::win_fs::file_info(&file)?;
        if meta.file_attributes() & crate::fs_safe::win_fs::FILE_ATTRIBUTE_REPARSE_POINT != 0
            || info.dw_file_attributes & crate::fs_safe::win_fs::FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing to read symlink or reparse point: {}",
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

fn write_sidecar_payload(sidecar: &Path, payload: &str) -> std::io::Result<()> {
    let parent = sidecar
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".blink-offset-")
        .tempfile_in(parent)?;
    tmp.write_all(payload.as_bytes())?;
    tmp.persist(sidecar).map_err(|e| e.error)?;
    Ok(())
}

/// Persist the `(byte_len, line_count)` sidecar to an explicit `sidecar` path,
/// creating parent directories if needed.
pub fn write_line_count_and_len_to_sidecar(
    sidecar: &Path,
    byte_len: u64,
    line_count: u32,
) -> std::io::Result<()> {
    write_sidecar_payload(sidecar, &format!("{byte_len}:{line_count}"))
}

pub(crate) fn write_line_count_and_len_and_nl_to_sidecar(
    sidecar: &Path,
    byte_len: u64,
    line_count: u32,
    ends_with_newline: bool,
) -> std::io::Result<()> {
    write_sidecar_payload(
        sidecar,
        &format!("{byte_len}:{line_count}:{}", u8::from(ends_with_newline)),
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_zettel_content_scopes_notes_dir_to_notebook_tree() {
        let daily_under_notes_home = Path::new("/tmp/notes/blink/notebooks/active/2026-12-19.md");
        assert!(!is_zettel_content(
            "# 2026-12-19\n\n- 10:00 hello\n",
            daily_under_notes_home
        ));

        let zettel_active = Path::new("/tmp/notes/blink/notebooks/active/notes/sub/spec.md");
        assert!(is_zettel_content("Plain body", zettel_active));

        let zettel_hier = Path::new("/tmp/notes/blink/notebooks/project/sub/notes/spec.md");
        assert!(is_zettel_content("Plain body", zettel_hier));

        assert!(is_zettel_content("Plain body", Path::new("notes/spec.md")));

        #[cfg(windows)]
        {
            let win_daily = Path::new(r"C:\tmp\notes\blink\notebooks\active\2026-12-19.md");
            assert!(!is_zettel_content(
                "# 2026-12-19\n\n- 10:00 hello\n",
                win_daily
            ));
            let win_zettel = Path::new(r"C:\tmp\notes\blink\notebooks\active\notes\sub\spec.md");
            assert!(is_zettel_content("Plain body", win_zettel));
        }
    }
}
