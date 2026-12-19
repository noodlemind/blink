use std::collections::{HashMap, HashSet};
use std::path::Path;

use blink_core::markdown::{
    compute_docid, extract_links, extract_title, file_date, file_date_iso, leading_spaces,
    normalize_node_key, strip_inline_code,
};
use blink_core::Entry;
use rusqlite::{params, Connection};

pub(crate) fn collect_fenced_lines(lines: &[&str], start_idx: usize) -> HashSet<u32> {
    let mut fenced = HashSet::new();
    let mut in_fence = false;
    for (idx, line) in lines.iter().enumerate().skip(start_idx) {
        let trimmed = line.trim_start();
        let after_bullet = strip_bullet(trimmed).map_or(trimmed, str::trim_start);
        if after_bullet.starts_with("```") {
            fenced.insert((idx + 1) as u32);
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            fenced.insert((idx + 1) as u32);
        }
    }
    fenced
}

pub(crate) fn index_file_tasks_conn(
    conn: &Connection,
    path: &Path,
    path_str: &str,
    lines: &[&str],
    start_idx: usize,
    fenced_lines: &HashSet<u32>,
) -> rusqlite::Result<()> {
    let file_date_str = file_date(path).map(|d| d.format("%Y-%m-%d").to_string());
    let mut stmt = conn.prepare_cached(
        "INSERT INTO tasks (path, line, done, priority, text, ref_id, file_date, due_date)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;

    for (idx, line) in lines.iter().enumerate().skip(start_idx) {
        let line_no = (idx + 1) as u32;
        if fenced_lines.contains(&line_no) {
            continue;
        }
        let Some((done, text, persisted_ref)) = parse_checkbox_line_with_ref(line) else {
            continue;
        };
        let priority = parse_checkbox_priority(&text).map(i64::from);
        let ref_id = persisted_ref
            .map(|id| id.to_ascii_lowercase())
            .unwrap_or_else(|| compute_docid(path, line_no, ""));
        let due_date = extract_first_due_date(&text);
        stmt.execute(params![
            path_str,
            line_no,
            i64::from(done),
            priority,
            text,
            ref_id,
            file_date_str,
            due_date,
        ])?;
    }

    Ok(())
}

fn strip_bullet(line: &str) -> Option<&str> {
    for bullet in ["-", "*", "+"] {
        if let Some(rest) = line.strip_prefix(bullet) {
            if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
                return Some(rest);
            }
        }
    }
    None
}

fn split_persisted_ref(label: &str) -> (&str, Option<&str>) {
    let Some(separator) = label.rfind(char::is_whitespace) else {
        return (label, None);
    };
    let candidate = label[separator..].trim();
    let Some(ref_id) = candidate.strip_prefix('^') else {
        return (label, None);
    };
    if ref_id.len() != 16 || !ref_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return (label, None);
    }
    (label[..separator].trim_end(), Some(ref_id))
}

fn parse_checkbox_line_with_ref(line: &str) -> Option<(bool, String, Option<String>)> {
    let after_bullet = strip_bullet(line.trim())?.trim_start();

    if let Some(label) = after_bullet.strip_prefix("[ ]") {
        let (text, ref_id) = split_persisted_ref(label.trim());
        if text.is_empty() {
            return None;
        }
        return Some((false, text.to_string(), ref_id.map(str::to_string)));
    }

    if let Some(label) = after_bullet
        .strip_prefix("[x]")
        .or_else(|| after_bullet.strip_prefix("[X]"))
    {
        let (text, ref_id) = split_persisted_ref(label.trim());
        if text.is_empty() {
            return None;
        }
        return Some((true, text.to_string(), ref_id.map(str::to_string)));
    }

    None
}

fn parse_checkbox_priority(text: &str) -> Option<u8> {
    text.match_indices('#')
        .filter_map(|(index, _)| {
            let [b'#', b'p' | b'P', digit @ b'1'..=b'3'] = text.as_bytes().get(index..index + 3)?
            else {
                return None;
            };
            let left = text[..index].chars().next_back();
            let right = text[index + 3..].chars().next();
            let begins_tag = left.is_none_or(|ch| ch.is_whitespace() || "(,;:".contains(ch));
            let ends_tag = right.is_none_or(|ch| ch.is_whitespace() || ").,;:!?".contains(ch));
            (begins_tag && ends_tag).then_some(digit - b'0')
        })
        .next()
}

fn extract_first_due_date(text: &str) -> Option<String> {
    let mut pos = 0usize;
    while let Some(rel) = text[pos..].find("[[") {
        let start = pos + rel + 2;
        let Some(close_rel) = text[start..].find("]]") else {
            break;
        };
        let close = start + close_rel;
        let inner = &text[start..close];
        let target = inner.split('|').next().unwrap_or("").trim();
        if target.len() == 10 && chrono::NaiveDate::parse_from_str(target, "%Y-%m-%d").is_ok() {
            return Some(target.to_string());
        }
        pos = close + 2;
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MeetingSection {
    Prep,
    Notes,
}

pub(crate) fn index_file_meetings_conn(
    conn: &Connection,
    path: &Path,
    path_str: &str,
    lines: &[&str],
    entries: &[Entry],
) -> rusqlite::Result<()> {
    let Some(date) = file_date(path) else {
        return Ok(());
    };
    let date_str = date.format("%Y-%m-%d").to_string();
    let mut stmt = conn.prepare_cached(
        "INSERT INTO meetings (
            path, line_start, line_end, docid, title, raw_title, norm_title,
            date, time_label, prep_line, notes_line, prep_count, notes_count, ended
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
    )?;

    for entry in entries {
        let first_idx = entry.line_start.saturating_sub(1) as usize;
        let end_idx = (entry.line_end as usize).min(lines.len());
        let Some(&first_line) = lines.get(first_idx) else {
            continue;
        };
        let Some((raw_title, title, time_label, ended)) = parse_meeting_header_parts(first_line)
        else {
            continue;
        };
        let norm_title = normalize_node_key(&title);

        let root_indent = leading_spaces(first_line);
        let mut prep_line: Option<u32> = None;
        let mut notes_line: Option<u32> = None;
        let mut prep_count: u32 = 0;
        let mut notes_count: u32 = 0;
        let mut current_section: Option<MeetingSection> = None;

        for (idx, line) in lines.iter().enumerate().take(end_idx).skip(first_idx + 1) {
            if line.trim().is_empty() {
                continue;
            }
            let indent = leading_spaces(line);
            if indent <= root_indent {
                break;
            }
            if indent == root_indent + 2 {
                current_section = match_meeting_section(line);
                match current_section {
                    Some(MeetingSection::Prep) if prep_line.is_none() => {
                        prep_line = Some((idx + 1) as u32);
                    }
                    Some(MeetingSection::Notes) if notes_line.is_none() => {
                        notes_line = Some((idx + 1) as u32);
                    }
                    _ => {}
                }
                continue;
            }
            match current_section {
                Some(MeetingSection::Prep) => prep_count += 1,
                Some(MeetingSection::Notes) => notes_count += 1,
                None => {}
            }
        }

        stmt.execute(params![
            path_str,
            entry.line_start,
            entry.line_end,
            entry.docid,
            title,
            raw_title,
            norm_title,
            date_str,
            time_label,
            prep_line,
            notes_line,
            prep_count,
            notes_count,
            i64::from(ended),
        ])?;
    }

    Ok(())
}

fn parse_meeting_header_parts(first_line: &str) -> Option<(String, String, Option<String>, bool)> {
    let trimmed = first_line.trim();
    let mut s = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
        .unwrap_or(trimmed)
        .trim_start();

    let b = s.as_bytes();
    if b.len() >= 6
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[2] == b':'
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
        && b[5] == b' '
    {
        s = s[6..].trim_start();
    }

    if let Some(rest) = s
        .strip_prefix("[ ]")
        .or_else(|| s.strip_prefix("[x]"))
        .or_else(|| s.strip_prefix("[X]"))
    {
        if rest.is_empty() || rest.starts_with(char::is_whitespace) {
            s = rest.trim_start();
        }
    }

    let after_icon = s.strip_prefix('\u{1f4dd}')?.trim_start();
    if after_icon.is_empty() {
        return None;
    }

    let mut raw_title = after_icon;
    let mut time_label = None;
    let mut ended = false;

    if let Some(without_close) = raw_title.strip_suffix(')') {
        if let Some(open_idx) = without_close.rfind(" (") {
            let paren_inner = without_close[open_idx + 2..].trim();
            if paren_inner.eq_ignore_ascii_case("ended") {
                raw_title = without_close[..open_idx].trim();
                ended = true;
            }
        }
    }

    if let Some(without_close) = raw_title.strip_suffix(')') {
        if let Some(open_idx) = without_close.rfind(" (") {
            let paren_inner = &without_close[open_idx + 2..];
            if let Some((time_opt, has_end)) = parse_header_time_paren(paren_inner) {
                raw_title = without_close[..open_idx].trim();
                time_label = time_opt;
                ended |= has_end;
            }
        }
    }

    if raw_title.is_empty() {
        return None;
    }

    let title = unwrap_meeting_display_title(raw_title);
    Some((raw_title.to_string(), title, time_label, ended))
}

fn unwrap_meeting_display_title(raw_title: &str) -> String {
    let trimmed = raw_title.trim();
    if let Some(inner) = trimmed
        .strip_prefix("[[")
        .and_then(|s| s.strip_suffix("]]"))
    {
        if !inner.contains("[[") && !inner.contains("]]") && !inner.trim().is_empty() {
            return inner.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn parse_time_token(token: &str) -> Option<String> {
    let lower = token.trim().to_ascii_lowercase();
    let (core, am_pm) = if let Some(s) = lower.strip_suffix("am") {
        (s.trim_end(), Some(false))
    } else if let Some(s) = lower.strip_suffix("pm") {
        (s.trim_end(), Some(true))
    } else {
        if !lower.contains(':') {
            return None;
        }
        (lower.as_str(), None)
    };

    if core.is_empty() {
        return None;
    }

    let (hour_str, min_str) = match core.split_once(':') {
        Some((h, m)) => (h, m),
        None => (core, "00"),
    };
    if hour_str.is_empty()
        || !hour_str.bytes().all(|b| b.is_ascii_digit())
        || min_str.len() != 2
        || !min_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }

    let mut hour: u32 = hour_str.parse().ok()?;
    let min: u32 = min_str.parse().ok()?;
    if min >= 60 {
        return None;
    }

    match am_pm {
        Some(is_pm) => {
            if hour == 0 || hour > 12 {
                return None;
            }
            if is_pm && hour < 12 {
                hour += 12;
            } else if !is_pm && hour == 12 {
                hour = 0;
            }
        }
        None => {
            if hour >= 24 {
                return None;
            }
        }
    }

    Some(format!("{hour:02}:{min:02}"))
}

fn parse_header_time_paren(inner: &str) -> Option<(Option<String>, bool)> {
    let trimmed = inner.trim();
    for sep in ['-', '\u{2013}', '\u{2014}'] {
        if let Some((start, end)) = trimmed.split_once(sep) {
            if let (Some(s), Some(e)) =
                (parse_time_token(start.trim()), parse_time_token(end.trim()))
            {
                return Some((Some(format!("{s}-{e}")), true));
            }
        }
    }
    let s = parse_time_token(trimmed)?;
    Some((Some(s), false))
}

fn match_meeting_section(line: &str) -> Option<MeetingSection> {
    let trimmed = line.trim();
    let after_bullet = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
        .unwrap_or(trimmed)
        .trim();
    let clean = after_bullet.trim_end_matches(':').trim();
    if clean.eq_ignore_ascii_case("prep") {
        Some(MeetingSection::Prep)
    } else if clean.eq_ignore_ascii_case("notes") {
        Some(MeetingSection::Notes)
    } else {
        None
    }
}

pub(crate) fn index_file_urls_conn(
    conn: &Connection,
    path: &Path,
    path_str: &str,
    entries: &[Entry],
    blocks: &[blink_core::BlockNode],
    line_map: &HashMap<u32, &str>,
    fenced_lines: &HashSet<u32>,
) -> rusqlite::Result<()> {
    let fallback_created = entries
        .first()
        .map(|e| e.created_at.clone())
        .unwrap_or_else(|| file_date_iso(path));
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut stmt = conn.prepare_cached(
        "INSERT INTO urls (docid, path, line, url, label, context, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;

    for block in blocks {
        if fenced_lines.contains(&block.line) {
            continue;
        }
        let cleaned_inline = strip_inline_code(&block.text);
        let urls = extract_urls(&cleaned_inline);
        if urls.is_empty() {
            continue;
        }

        let parent_text = block
            .parent_line
            .and_then(|pl| line_map.get(&pl).copied())
            .map(strip_urls_for_context)
            .unwrap_or_default();
        let entry_meta = entries.iter().find(|e| e.docid == block.docid);
        let entry_title = entry_meta
            .map(|e| strip_persisted_ref_suffix(&e.title).to_string())
            .unwrap_or_default();
        let created_at = entry_meta
            .map(|e| e.created_at.clone())
            .unwrap_or_else(|| fallback_created.clone());
        let block_clean = strip_urls_for_context(&block.text);
        let context = if !block_clean.is_empty() {
            block_clean
        } else if !parent_text.is_empty() {
            parent_text
        } else {
            entry_title
        };

        for (url, label) in urls {
            if !seen.insert((block.docid.clone(), url.clone())) {
                continue;
            }
            stmt.execute(params![
                block.docid,
                path_str,
                block.line,
                url,
                label,
                context,
                created_at,
            ])?;
        }
    }

    Ok(())
}

fn extract_urls(text: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut masked = text.to_string();

    let mut search_from = 0usize;
    while let Some(rel_open) = masked[search_from..].find('[') {
        let open = search_from + rel_open;
        let Some(rel_mid) = masked[open + 1..].find("](") else {
            break;
        };
        let mid = open + 1 + rel_mid;
        let raw_label = &masked[open + 1..mid];
        if raw_label.contains('[') || raw_label.contains(']') || raw_label.contains('\n') {
            search_from = open + 1;
            continue;
        }
        let url_start = mid + 2;
        if !(masked[url_start..].starts_with("http://")
            || masked[url_start..].starts_with("https://"))
        {
            search_from = open + 1;
            continue;
        }
        let Some(close) = find_balanced_paren_close(&masked, url_start) else {
            search_from = open + 1;
            continue;
        };
        let label = masked[open + 1..mid].trim();
        let url = masked[url_start..close].trim();
        if !url.is_empty() && !url.chars().any(char::is_whitespace) {
            out.push((
                url.to_string(),
                if label.is_empty() {
                    None
                } else {
                    Some(label.to_string())
                },
            ));
            let spaces = " ".repeat(close + 1 - open);
            masked.replace_range(open..=close, &spaces);
            search_from = close + 1;
        } else {
            search_from = open + 1;
        }
    }

    let mut idx = 0usize;
    while idx < masked.len() {
        let rest = &masked[idx..];
        let next_https = rest.find("https://");
        let next_http = rest.find("http://");
        let rel = match (next_https, next_http) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };
        let abs_start = idx + rel;
        let mut abs_end = masked.len();
        for (off, ch) in masked[abs_start..].char_indices() {
            if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '`') {
                abs_end = abs_start + off;
                break;
            }
        }
        let raw = &masked[abs_start..abs_end];
        let trimmed = trim_bare_url_trailing(raw);
        if !trimmed.is_empty() && !out.iter().any(|(u, _)| u == trimmed) {
            out.push((trimmed.to_string(), None));
        }
        idx = abs_end;
    }

    out
}

fn find_balanced_paren_close(s: &str, start: usize) -> Option<usize> {
    let mut depth = 1usize;
    for (off, ch) in s[start..].char_indices() {
        if ch.is_whitespace() {
            return None;
        }
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + off);
                }
            }
            _ => {}
        }
    }
    None
}

fn trim_bare_url_trailing(raw: &str) -> &str {
    let mut s = raw;
    loop {
        let next = s.trim_end_matches(['.', ',', ';', ']', '!', '?']);
        if next.len() != s.len() {
            s = next;
            continue;
        }
        if let Some(stripped) = s.strip_suffix(')') {
            let opens = stripped.bytes().filter(|&b| b == b'(').count();
            let closes = stripped.bytes().filter(|&b| b == b')').count();
            if closes >= opens {
                s = stripped;
                continue;
            }
        }
        break;
    }
    s
}

fn strip_persisted_ref_suffix(line: &str) -> &str {
    split_persisted_ref(line.trim_end()).0
}

fn strip_urls_for_context(text: &str) -> String {
    let no_ref = strip_persisted_ref_suffix(text);
    let mut cleaned = extract_title(no_ref);
    for (url, label) in extract_urls(&cleaned) {
        if let Some(lbl) = label {
            let md = format!("[{lbl}]({url})");
            cleaned = cleaned.replace(&md, &lbl);
        } else {
            let empty_md = format!("[]({url})");
            cleaned = cleaned.replace(&empty_md, "");
        }
        cleaned = cleaned.replace(&url, "");
    }
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn collect_immediate_children_str(lines: &[&str], source_line: u32) -> Vec<String> {
    let idx = source_line.saturating_sub(1) as usize;
    if idx >= lines.len() {
        return Vec::new();
    }
    let base_indent = leading_spaces(lines[idx]);
    let mut children = Vec::new();
    for line in lines.iter().skip(idx + 1) {
        if line.trim().is_empty() {
            break;
        }
        let indent = leading_spaces(line);
        if indent <= base_indent {
            break;
        }
        if indent <= base_indent + 2 {
            children.push(line.trim().to_string());
            if children.len() >= 3 {
                break;
            }
        }
    }
    children
}

pub fn is_markdown_heading(line: &str) -> bool {
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 {
        return false;
    }
    matches!(trimmed.as_bytes().get(hashes), None | Some(b' ' | b'\t'))
}

pub fn line_contains_unlinked_term(
    line: &str,
    term: &str,
    canonical_title: &str,
    aliases: &[String],
) -> bool {
    let cleaned = strip_inline_code(line);
    // Exclude lines that already link to this node or alias.
    let mut linked_targets = HashSet::new();
    for link in extract_links(&cleaned) {
        linked_targets.insert(normalize_node_key(&link.target));
    }
    if linked_targets.contains(&normalize_node_key(canonical_title)) {
        return false;
    }
    for alias in aliases {
        if linked_targets.contains(&normalize_node_key(alias)) {
            return false;
        }
    }

    if is_markdown_heading(&cleaned) {
        return false;
    }

    let trimmed = term.trim();
    if trimmed.chars().count() == 2 && trimmed.chars().all(|c| c.is_ascii_uppercase()) {
        return find_whole_word_exact(&cleaned, trimmed).is_some();
    }

    find_whole_word_case_insensitive(&cleaned, trimmed).is_some()
}

pub fn find_whole_word_case_insensitive(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    let trimmed = needle.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !haystack.is_ascii() || !trimmed.is_ascii() {
        return find_whole_word_unicode(haystack, trimmed);
    }

    let h_lower = haystack.to_ascii_lowercase();
    let n_lower = trimmed.to_ascii_lowercase();
    let bytes = h_lower.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = h_lower[start..].find(&n_lower) {
        let abs = start + rel;
        let end = abs + n_lower.len();
        let left_ok = abs == 0 || !is_word_byte(bytes[abs - 1]);
        let right_ok = end == bytes.len() || !is_word_byte(bytes[end]);
        if left_ok && right_ok {
            return Some((abs, end));
        }
        let step = h_lower[abs..].chars().next().map_or(1, char::len_utf8);
        start = abs + step;
    }
    None
}

fn find_whole_word_exact(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    let mut start = 0usize;
    while let Some(rel) = haystack[start..].find(needle) {
        let abs = start + rel;
        let end = abs + needle.len();
        if is_unicode_word_boundary(haystack, abs, end) {
            return Some((abs, end));
        }
        let step = haystack[abs..].chars().next().map_or(1, char::len_utf8);
        start = abs + step;
    }
    None
}

fn find_whole_word_unicode(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    let n_lower = needle.to_lowercase();
    for (idx, _) in haystack.char_indices() {
        let mut matched_lower = String::new();
        let mut end_rel = None;
        for (rel, ch) in haystack[idx..].char_indices() {
            for lc in ch.to_lowercase() {
                matched_lower.push(lc);
            }
            if matched_lower.len() >= n_lower.len() {
                if matched_lower == n_lower {
                    end_rel = Some(rel + ch.len_utf8());
                }
                break;
            }
            if !n_lower.starts_with(&matched_lower) {
                break;
            }
        }
        if let Some(rel_end) = end_rel {
            let end = idx + rel_end;
            if is_unicode_word_boundary(haystack, idx, end) {
                return Some((idx, end));
            }
        }
    }
    None
}

fn is_unicode_word_boundary(haystack: &str, start: usize, end: usize) -> bool {
    let left_ok = haystack[..start]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_alphanumeric() && c != '_');
    let right_ok = haystack[end..]
        .chars()
        .next()
        .is_none_or(|c| !c.is_alphanumeric() && c != '_');
    left_ok && right_ok
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn file_display_label(path: &Path) -> String {
    if let Some(date) = file_date(path) {
        return date.format("%Y-%m-%d").to_string();
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("note")
        .to_string()
}
