use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use blink_core::markdown::{file_date, parse_entries};
use blink_core::{Entry as ParsedEntry, ReadPort, ReadRequest};
use chrono::NaiveDate;

use crate::adapters::checkbox::hide_checkbox_ref;
use crate::adapters::dates;
use crate::adapters::graph::BacklinkHit;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingSection {
    Prep,
    Notes,
}

impl MeetingSection {
    pub fn as_heading(self) -> &'static str {
        match self {
            Self::Prep => "Prep",
            Self::Notes => "Notes",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Prep => "prep",
            Self::Notes => "notes",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMeetingSpec {
    pub title: String,
    pub formatted_title: String,
    pub display_title: String,
    pub match_key: String,
    pub date: Option<NaiveDate>,
    pub time: Option<String>,
    pub force_prep: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHeader {
    pub raw_title: String,
    pub display_title: String,
    pub match_key: String,
    pub scheduled_time: Option<String>,
    pub has_end_time: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingRecord {
    pub path: PathBuf,
    pub date: NaiveDate,
    pub meeting_line: u32,
    pub docid: String,
    pub raw_title: String,
    pub display_title: String,
    pub match_key: String,
    pub scheduled_time: Option<String>,
    pub has_end_time: bool,
    pub prep_line: Option<u32>,
    pub notes_line: Option<u32>,
    pub prep_items: Vec<String>,
    pub notes_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeetingSuggestionKind {
    Existing {
        path: PathBuf,
        date: NaiveDate,
        meeting_line: u32,
        section: MeetingSection,
    },
    RecurringTitle {
        last_date: NaiveDate,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingSuggestion {
    pub kind: MeetingSuggestionKind,
    pub raw_title: String,
    pub display_title: String,
    pub date_label: String,
    pub meta: String,
}

pub fn normalize_meeting_key(raw: &str) -> String {
    raw.replace("[[", "")
        .replace("]]", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub fn unwrap_display_title(raw_title: &str) -> String {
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

fn has_existing_reference(title: &str) -> bool {
    if let (Some(open), Some(close)) = (title.find("[["), title.rfind("]]")) {
        if close > open + 2 {
            return true;
        }
    }
    let bytes = title.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'#' && b != b'@' {
            continue;
        }
        let prev_ok = i == 0 || matches!(bytes[i - 1], b' ' | b'\t' | b'(' | b'[');
        let next_ok = bytes
            .get(i + 1)
            .is_some_and(|n| n.is_ascii_alphabetic() || *n == b'[');
        if prev_ok && next_ok {
            return true;
        }
    }
    false
}

/// Keep titles that already contain `[[links]]`, `#tags`, or `@mentions` verbatim;
/// otherwise wrap the plain title in `[[...]]` so every recurring meeting shares one Roam node.
pub fn format_meeting_title(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if has_existing_reference(trimmed) {
        trimmed.to_string()
    } else {
        format!("[[{trimmed}]]")
    }
}

pub fn format_meeting_header(formatted_title: &str, time: Option<&str>) -> String {
    match time.filter(|t| !t.trim().is_empty()) {
        Some(t) => format!("- \u{1f4dd} {formatted_title} ({t})"),
        None => format!("- \u{1f4dd} {formatted_title}"),
    }
}

/// Strip a trailing `/meet` marker (e.g. `Product Requirement tomorrow 10:00 - 13:00 /meet`),
/// ignoring slash-prefixed lines (`//...` escapes or leading `/meet`) and URLs/paths (`https://.../meet`).
pub fn strip_trailing_meet(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed.contains('\n')
        || trimmed.starts_with('/')
        || trimmed.starts_with("++")
        || trimmed.len() <= 5
    {
        return None;
    }
    let split_at = trimmed.len() - 5;
    if !trimmed.is_char_boundary(split_at) {
        return None;
    }
    let (before, suffix) = trimmed.split_at(split_at);
    if !suffix.eq_ignore_ascii_case("/meet") {
        return None;
    }
    if !before.chars().last().is_some_and(char::is_whitespace) {
        return None;
    }
    let args = before.trim();
    if args.is_empty() {
        None
    } else {
        Some(args.to_string())
    }
}

fn parse_time_token(token: &str) -> Option<String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split_whitespace();
    let first = parts.next()?;
    let second = parts.next();
    if parts.next().is_some() {
        return None;
    }
    dates::parse_time_token(first, second)
}

fn strip_single_time(tokens: &[&str]) -> Option<(usize, String)> {
    let last = *tokens.last()?;
    if tokens.len() >= 2 {
        if let Some(parsed) = dates::parse_time_token(tokens[tokens.len() - 2], Some(last)) {
            return Some((2, parsed));
        }
    }
    dates::parse_time_token(last, None).map(|parsed| (1, parsed))
}

fn parse_compact_time_range(token: &str) -> Option<String> {
    for sep in ['-', '\u{2013}', '\u{2014}'] {
        if let Some((start, end)) = token.trim().split_once(sep) {
            if let (Some(s), Some(e)) =
                (parse_time_token(start.trim()), parse_time_token(end.trim()))
            {
                return Some(format!("{s}-{e}"));
            }
        }
    }
    None
}

fn is_time_range_separator(tok: &str) -> bool {
    matches!(tok, "-" | "\u{2013}" | "\u{2014}") || tok.eq_ignore_ascii_case("to")
}

fn optional_time_prefix(tokens: &[&str], idx: usize, include_from: bool) -> usize {
    if idx < 2 {
        return 0;
    }
    let prefix = tokens[idx - 1];
    if prefix.eq_ignore_ascii_case("at") || (include_from && prefix.eq_ignore_ascii_case("from")) {
        1
    } else {
        0
    }
}

fn strip_trailing_time(tokens: &[&str]) -> (usize, Option<String>) {
    if tokens.len() < 2 {
        return (0, None);
    }
    if let Some(range) = parse_compact_time_range(tokens[tokens.len() - 1]) {
        let prefix = optional_time_prefix(tokens, tokens.len() - 1, true);
        return (1 + prefix, Some(range));
    }
    let Some((end_used, end_time)) = strip_single_time(tokens) else {
        return (0, None);
    };
    let sep_area = tokens.len() - end_used;
    if sep_area >= 2 && is_time_range_separator(tokens[sep_area - 1]) {
        if let Some((start_used, start_time)) = strip_single_time(&tokens[..sep_area - 1]) {
            let total_used = start_used + 1 + end_used;
            if total_used < tokens.len() {
                let prefix = optional_time_prefix(tokens, tokens.len() - total_used, true);
                return (
                    total_used + prefix,
                    Some(format!("{start_time}-{end_time}")),
                );
            }
            return (0, None);
        }
    }
    if end_used < tokens.len() {
        let prefix = optional_time_prefix(tokens, tokens.len() - end_used, false);
        (end_used + prefix, Some(end_time))
    } else {
        (0, None)
    }
}

fn strip_trailing_date(tokens: &[&str], today: NaiveDate) -> (usize, Option<NaiveDate>) {
    for n in [4usize, 3, 2, 1] {
        if n >= tokens.len() {
            continue;
        }
        let start = tokens.len() - n;
        let candidate = tokens[start..].join(" ");
        let (clean, _) = dates::split_trailing_punct(&candidate);
        if let Some(date) = dates::parse_date_expr(clean, today) {
            if start >= 2 && tokens[start - 1].eq_ignore_ascii_case("on") {
                return (n + 1, Some(date));
            }
            return (n, Some(date));
        }
    }
    (0, None)
}

pub fn parse_meeting_spec(raw: &str, today: NaiveDate) -> ParsedMeetingSpec {
    let trimmed = raw.trim();
    let (force_prep, after_prep) = if let Some(rest) = trimmed
        .get(..5)
        .filter(|p| p.eq_ignore_ascii_case("prep "))
        .map(|_| trimmed[5..].trim())
        .filter(|r| !r.is_empty())
    {
        (true, rest)
    } else {
        (false, trimmed)
    };

    let tokens: Vec<&str> = after_prep.split_whitespace().collect();
    let mut end = tokens.len();

    let (t1_used, mut time) = strip_trailing_time(&tokens[..end]);
    end -= t1_used;

    let (d_used, date) = strip_trailing_date(&tokens[..end], today);
    end -= d_used;

    if date.is_some() && time.is_none() {
        let (t2_used, t2) = strip_trailing_time(&tokens[..end]);
        end -= t2_used;
        time = t2;
    }

    let raw_title = if end == tokens.len() {
        after_prep.to_string()
    } else {
        tokens[..end].join(" ")
    };

    let (title, final_date, final_time) = if raw_title.trim().is_empty() {
        (after_prep.to_string(), None, None)
    } else {
        (raw_title, date, time)
    };

    let formatted_title = format_meeting_title(&title);
    let display_title = unwrap_display_title(&formatted_title);
    let match_key = normalize_meeting_key(&formatted_title);

    ParsedMeetingSpec {
        title,
        formatted_title,
        display_title,
        match_key,
        date: final_date,
        time: final_time,
        force_prep,
    }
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

pub fn parse_meeting_header(first_line: &str) -> Option<ParsedHeader> {
    let trimmed = first_line.trim();
    let after_bullet = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
        .unwrap_or(trimmed)
        .trim_start();
    let after_icon = after_bullet.strip_prefix('\u{1f4dd}')?.trim_start();
    if after_icon.is_empty() {
        return None;
    }

    let mut raw_title = after_icon;
    let mut scheduled_time = None;
    let mut has_end_time = false;

    if let Some(without_close) = after_icon.strip_suffix(')') {
        if let Some(open_idx) = without_close.rfind(" (") {
            let paren_inner = &without_close[open_idx + 2..];
            if let Some((time_opt, ended)) = parse_header_time_paren(paren_inner) {
                raw_title = without_close[..open_idx].trim();
                scheduled_time = time_opt;
                has_end_time = ended;
            }
        }
    }

    if raw_title.is_empty() {
        return None;
    }

    let display_title = unwrap_display_title(raw_title);
    let match_key = normalize_meeting_key(raw_title);

    Some(ParsedHeader {
        raw_title: raw_title.to_string(),
        display_title,
        match_key,
        scheduled_time,
        has_end_time,
    })
}

fn leading_spaces(line: &str) -> usize {
    line.bytes().take_while(|b| *b == b' ').count()
}

fn match_section_heading(line: &str) -> Option<MeetingSection> {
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

pub fn inspect_meeting_entry(
    _content: &str,
    path: &Path,
    entry: &ParsedEntry,
) -> Option<MeetingRecord> {
    let mut lines = entry.body.lines();
    let first_line = lines.next()?;
    if !first_line.contains('\u{1f4dd}') {
        return None;
    }
    let date = file_date(path)?;
    let header = parse_meeting_header(first_line)?;

    let root_indent = leading_spaces(first_line);
    let mut prep_line = None;
    let mut notes_line = None;
    let mut prep_items = Vec::new();
    let mut notes_count = 0usize;
    let mut current_section: Option<MeetingSection> = None;

    for (rel_idx, line) in lines.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let indent = leading_spaces(line);
        if indent <= root_indent {
            break;
        }
        let abs_line = entry.line_start + 1 + rel_idx as u32;
        if indent == root_indent + 2 {
            current_section = match_section_heading(line);
            match current_section {
                Some(MeetingSection::Prep) if prep_line.is_none() => {
                    prep_line = Some(abs_line);
                }
                Some(MeetingSection::Notes) if notes_line.is_none() => {
                    notes_line = Some(abs_line);
                }
                _ => {}
            }
            continue;
        }

        match current_section {
            Some(MeetingSection::Prep) => {
                let rel_indent = " ".repeat(indent.saturating_sub(root_indent + 4));
                let clean = hide_checkbox_ref(line.trim_start());
                prep_items.push(format!("{rel_indent}{clean}"));
            }
            Some(MeetingSection::Notes) => {
                notes_count += 1;
            }
            None => {}
        }
    }

    Some(MeetingRecord {
        path: path.to_path_buf(),
        date,
        meeting_line: entry.line_start,
        docid: entry.docid.clone(),
        raw_title: header.raw_title,
        display_title: header.display_title,
        match_key: header.match_key,
        scheduled_time: header.scheduled_time,
        has_end_time: header.has_end_time,
        prep_line,
        notes_line,
        prep_items,
        notes_count,
    })
}

pub fn list_meeting_records(reader: &dyn ReadPort) -> io::Result<Vec<MeetingRecord>> {
    let files = reader
        .list_files(None)
        .map_err(|e| io::Error::other(e.to_string()))?;
    let mut out = Vec::new();
    for path in files {
        if file_date(&path).is_none() {
            continue;
        }
        let content = reader
            .read(&ReadRequest::file(&path))
            .map_err(|e| io::Error::other(e.to_string()))?
            .body;
        for entry in parse_entries(&content, &path) {
            if let Some(rec) = inspect_meeting_entry(&content, &path, &entry) {
                out.push(rec);
            }
        }
    }
    Ok(out)
}

pub fn inspect_meeting_at(
    reader: &dyn ReadPort,
    path: &Path,
    meeting_line: u32,
) -> io::Result<Option<MeetingRecord>> {
    let content = reader
        .read(&ReadRequest::file(path))
        .map_err(|e| io::Error::other(e.to_string()))?
        .body;
    for entry in parse_entries(&content, path) {
        if entry.line_start == meeting_line {
            return Ok(inspect_meeting_entry(&content, path, &entry));
        }
    }
    Ok(None)
}

pub fn find_meeting_on_date(
    reader: &dyn ReadPort,
    date: NaiveDate,
    title_or_key: &str,
) -> io::Result<Option<MeetingRecord>> {
    let needle = normalize_meeting_key(title_or_key);
    let files = reader
        .list_files(None)
        .map_err(|e| io::Error::other(e.to_string()))?;
    let Some(path) = files.into_iter().find(|p| file_date(p) == Some(date)) else {
        return Ok(None);
    };
    let content = reader
        .read(&ReadRequest::file(&path))
        .map_err(|e| io::Error::other(e.to_string()))?
        .body;
    let mut matches: Vec<MeetingRecord> = parse_entries(&content, &path)
        .into_iter()
        .filter_map(|entry| inspect_meeting_entry(&content, &path, &entry))
        .filter(|m| m.match_key == needle)
        .collect();
    matches.sort_by_key(|m| m.meeting_line);
    Ok(matches.pop())
}

pub fn find_next_upcoming_meeting(
    reader: &dyn ReadPort,
    today: NaiveDate,
    title_or_key: &str,
) -> io::Result<Option<MeetingRecord>> {
    let needle = normalize_meeting_key(title_or_key);
    let files = reader
        .list_files(None)
        .map_err(|e| io::Error::other(e.to_string()))?;
    let mut dated: Vec<(NaiveDate, PathBuf)> = files
        .into_iter()
        .filter_map(|p| file_date(&p).filter(|&d| d > today).map(|d| (d, p)))
        .collect();
    dated.sort_by_key(|(d, _)| *d);

    for (_date, path) in dated {
        let content = reader
            .read(&ReadRequest::file(&path))
            .map_err(|e| io::Error::other(e.to_string()))?
            .body;
        let mut matches: Vec<MeetingRecord> = parse_entries(&content, &path)
            .into_iter()
            .filter_map(|entry| inspect_meeting_entry(&content, &path, &entry))
            .filter(|m| m.match_key == needle)
            .collect();
        if !matches.is_empty() {
            matches.sort_by(|a, b| {
                a.scheduled_time
                    .cmp(&b.scheduled_time)
                    .then_with(|| a.meeting_line.cmp(&b.meeting_line))
            });
            return Ok(matches.into_iter().next());
        }
    }
    Ok(None)
}

pub fn format_relative_date_time(date: NaiveDate, today: NaiveDate, time: Option<&str>) -> String {
    let day = if date == today {
        "Today".to_string()
    } else if today.succ_opt() == Some(date) {
        "Tomorrow".to_string()
    } else {
        date.format("%a, %b %-d").to_string()
    };
    match time {
        Some(t) => format!("{day} \u{00b7} {t}"),
        None => day,
    }
}

fn format_existing_meta(rec: &MeetingRecord, section: MeetingSection) -> String {
    let prep_n = rec.prep_items.len();
    match (prep_n, rec.notes_count) {
        (0, 0) => section.label().to_string(),
        (p, 0) => format!("{p} prep"),
        (0, n) => format!("{n} notes"),
        (p, n) => format!("{p} prep, {n} notes"),
    }
}

pub fn list_meeting_suggestions(
    reader: &dyn ReadPort,
    query: &str,
    today: NaiveDate,
) -> Vec<MeetingSuggestion> {
    let Ok(records) = list_meeting_records(reader) else {
        return Vec::new();
    };
    let words: Vec<String> = normalize_meeting_key(query)
        .split_whitespace()
        .map(str::to_string)
        .collect();

    let matches_query =
        |rec: &MeetingRecord| -> bool { words.iter().all(|w| rec.match_key.contains(w)) };

    let mut bucket1: Vec<MeetingRecord> = Vec::new();
    let mut bucket2: Vec<MeetingRecord> = Vec::new();
    let mut active_keys: HashSet<String> = HashSet::new();
    let mut past_by_key: HashMap<String, MeetingRecord> = HashMap::new();

    for rec in records {
        if !matches_query(&rec) {
            continue;
        }
        if rec.date > today {
            active_keys.insert(rec.match_key.clone());
            bucket1.push(rec);
        } else if rec.date == today {
            active_keys.insert(rec.match_key.clone());
            if rec.notes_count == 0 {
                bucket1.push(rec);
            } else {
                bucket2.push(rec);
            }
        } else {
            let replace = past_by_key
                .get(&rec.match_key)
                .is_none_or(|prev| (rec.date, rec.meeting_line) > (prev.date, prev.meeting_line));
            if replace {
                past_by_key.insert(rec.match_key.clone(), rec);
            }
        }
    }

    bucket1.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then_with(|| a.scheduled_time.cmp(&b.scheduled_time))
            .then_with(|| a.meeting_line.cmp(&b.meeting_line))
    });
    bucket2.sort_by(|a, b| {
        a.scheduled_time
            .cmp(&b.scheduled_time)
            .then_with(|| a.meeting_line.cmp(&b.meeting_line))
    });

    let mut bucket3: Vec<MeetingRecord> = past_by_key
        .into_values()
        .filter(|rec| !active_keys.contains(&rec.match_key))
        .collect();
    bucket3.sort_by_key(|rec| (Reverse(rec.date), Reverse(rec.meeting_line)));

    let mut suggestions = Vec::new();
    for rec in bucket1 {
        let section = if rec.date > today {
            MeetingSection::Prep
        } else {
            MeetingSection::Notes
        };
        let date_label = format_relative_date_time(rec.date, today, rec.scheduled_time.as_deref());
        let meta = format_existing_meta(&rec, section);
        suggestions.push(MeetingSuggestion {
            kind: MeetingSuggestionKind::Existing {
                path: rec.path,
                date: rec.date,
                meeting_line: rec.meeting_line,
                section,
            },
            raw_title: rec.raw_title,
            display_title: rec.display_title,
            date_label,
            meta,
        });
    }
    for rec in bucket2 {
        let section = MeetingSection::Notes;
        let date_label = format_relative_date_time(rec.date, today, rec.scheduled_time.as_deref());
        let meta = format_existing_meta(&rec, section);
        suggestions.push(MeetingSuggestion {
            kind: MeetingSuggestionKind::Existing {
                path: rec.path,
                date: rec.date,
                meeting_line: rec.meeting_line,
                section,
            },
            raw_title: rec.raw_title,
            display_title: rec.display_title,
            date_label,
            meta,
        });
    }
    for rec in bucket3 {
        suggestions.push(MeetingSuggestion {
            kind: MeetingSuggestionKind::RecurringTitle {
                last_date: rec.date,
            },
            raw_title: rec.raw_title,
            display_title: rec.display_title,
            date_label: "\u{21bb}".to_string(),
            meta: format!("last: {}", rec.date.format("%b %-d")),
        });
    }

    suggestions
}

/// Replace shallow immediate-only children on `📝` meeting backlink hits with the nested
/// `Prep` / `Notes` tree (up to 12 lines) so `/page <Topic>` shows the full Roam rollup.
pub fn enrich_meeting_backlink_children(reader: &dyn ReadPort, hit: &mut BacklinkHit) {
    let mut cache = HashMap::new();
    enrich_meeting_backlink_children_cached(reader, hit, &mut cache);
}

/// Cached variant of [`enrich_meeting_backlink_children`] that reads each source file at most once
/// across all backlinks on a page.
pub fn enrich_meeting_backlink_children_cached(
    reader: &dyn ReadPort,
    hit: &mut BacklinkHit,
    cache: &mut HashMap<PathBuf, Vec<String>>,
) {
    if !hit.line_text.trim_start().starts_with('\u{1f4dd}') {
        return;
    }
    if !cache.contains_key(&hit.source_path) {
        let Ok(res) = reader.read(&ReadRequest::file(&hit.source_path)) else {
            return;
        };
        cache.insert(
            hit.source_path.clone(),
            res.body.lines().map(str::to_string).collect(),
        );
    }
    let Some(lines) = cache.get(&hit.source_path) else {
        return;
    };
    let idx = hit.source_line.saturating_sub(1) as usize;
    let Some(header_line) = lines.get(idx) else {
        return;
    };
    let base_indent = leading_spaces(header_line);
    let mut children = Vec::new();
    for line in lines.iter().skip(idx + 1) {
        if line.trim().is_empty() {
            continue;
        }
        let indent = leading_spaces(line);
        if indent <= base_indent {
            break;
        }
        let rel_indent = " ".repeat(indent.saturating_sub(base_indent + 2));
        let clean = hide_checkbox_ref(line.trim_start());
        children.push(format!("{rel_indent}{clean}"));
        if children.len() >= 12 {
            break;
        }
    }
    if !children.is_empty() {
        hit.child_lines = children;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blink_core::paths::NotebookPaths;
    use blink_core::{CapturePort, CaptureRequest, CaptureTarget, MarkdownSubstrate};

    #[test]
    fn parses_meeting_spec_with_dates_times_and_avoids_double_wrapping_links() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();

        let plain = parse_meeting_spec("Product Requirements tomorrow 10:00", today);
        assert_eq!(plain.title, "Product Requirements");
        assert_eq!(plain.formatted_title, "[[Product Requirements]]");
        assert_eq!(plain.display_title, "Product Requirements");
        assert_eq!(plain.date, NaiveDate::from_ymd_opt(2026, 12, 9));
        assert_eq!(plain.time.as_deref(), Some("10:00"));
        assert!(!plain.force_prep);

        let linked = parse_meeting_spec(
            "[[Handler Component]] Product Requirements Discussion next wed 2pm",
            today,
        );
        assert_eq!(
            linked.formatted_title,
            "[[Handler Component]] Product Requirements Discussion"
        );
        assert_eq!(
            linked.display_title,
            "[[Handler Component]] Product Requirements Discussion"
        );
        assert_eq!(linked.date, NaiveDate::from_ymd_opt(2026, 12, 16));
        assert_eq!(linked.time.as_deref(), Some("14:00"));

        let time_first = parse_meeting_spec("prep Architecture Sync at 9:30am on friday", today);
        assert!(time_first.force_prep);
        assert_eq!(time_first.title, "Architecture Sync");
        assert_eq!(time_first.time.as_deref(), Some("09:30"));
        assert_eq!(time_first.date, NaiveDate::from_ymd_opt(2026, 12, 11));

        let mention = parse_meeting_spec("1:1 with @Sarah", today);
        assert_eq!(mention.formatted_title, "1:1 with @Sarah");
        assert_eq!(mention.date, None);
        assert_eq!(mention.time, None);

        // Plain word-only title ending with a non-time token does not get misparsed.
        let numbered = parse_meeting_spec("Phase 2", today);
        assert_eq!(numbered.title, "Phase 2");
        assert_eq!(numbered.time, None);
        assert_eq!(numbered.date, None);
    }

    #[test]
    fn parses_headers_and_inspects_prep_notes_suggestions_and_backlinks() {
        let dir = tempfile::tempdir().unwrap();
        let sub = MarkdownSubstrate::new(NotebookPaths::new(dir.path().to_path_buf()));
        let today = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let past = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let tomorrow = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();

        sub.capture(
            &CaptureRequest::raw(
                "- 📝 [[Product Requirements]] (10:00-10:30)\n  - Prep\n    - Old agenda\n  - Notes\n    - Old outcome",
            )
            .with_target(CaptureTarget::Date(past)),
        )
        .unwrap();

        sub.capture(
            &CaptureRequest::raw(
                "- 📝 [[Handler Component]] Product Requirements Discussion (10:00-10:30)\n  - Notes\n    - Past discussion",
            )
            .with_target(CaptureTarget::Date(past)),
        )
        .unwrap();

        sub.capture(
            &CaptureRequest::raw(
                "- 📝 [[Handler Component]] Product Requirements Discussion (10:00)\n  - Prep\n    - Ask @X about Y\n    - [ ] Confirm SLA ^a1b2c3d4e5f60718",
            )
            .with_target(CaptureTarget::Date(tomorrow)),
        )
        .unwrap();

        let suggestions = list_meeting_suggestions(&sub, "", today);
        assert_eq!(suggestions.len(), 2);
        assert!(matches!(
            suggestions[0].kind,
            MeetingSuggestionKind::Existing {
                date,
                section: MeetingSection::Prep,
                ..
            } if date == tomorrow
        ));
        assert_eq!(
            suggestions[0].display_title,
            "[[Handler Component]] Product Requirements Discussion"
        );
        assert_eq!(suggestions[0].meta, "2 prep");

        // Past Product Requirements appears as recurring template (while Handler Component was active tomorrow).
        assert!(matches!(
            suggestions[1].kind,
            MeetingSuggestionKind::RecurringTitle { last_date } if last_date == past
        ));
        assert_eq!(suggestions[1].display_title, "Product Requirements");
        assert_eq!(suggestions[1].date_label, "\u{21bb}");

        // Backlink enrichment surfaces nested Prep items without exposing ^ref.
        let tomorrow_rec = find_meeting_on_date(
            &sub,
            tomorrow,
            "Handler Component Product Requirements Discussion",
        )
        .unwrap()
        .unwrap();
        let mut hit = BacklinkHit {
            source_docid: tomorrow_rec.docid.clone(),
            source_path: tomorrow_rec.path.clone(),
            source_label: "2026-12-09".into(),
            source_line: tomorrow_rec.meeting_line,
            parent_text: String::new(),
            line_text: "📝 [[Handler Component]] Product Requirements Discussion (10:00)".into(),
            child_lines: vec!["- Prep".into()],
        };
        enrich_meeting_backlink_children(&sub, &mut hit);
        assert_eq!(
            hit.child_lines,
            vec!["- Prep", "  - Ask @X about Y", "  - [ ] Confirm SLA",]
        );
    }

    #[test]
    fn parses_spaced_ampm_four_word_dates_and_cached_backlinks() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap(); // Tue
        let spec = parse_meeting_spec("Release Review end of work week at 2 pm", today);
        assert_eq!(spec.title, "Release Review");
        assert_eq!(spec.date, NaiveDate::from_ymd_opt(2026, 12, 11));
        assert_eq!(spec.time.as_deref(), Some("14:00"));

        let spaced = parse_meeting_spec("Sync tomorrow 9:30 am", today);
        assert_eq!(spaced.title, "Sync");
        assert_eq!(spaced.date, NaiveDate::from_ymd_opt(2026, 12, 9));
        assert_eq!(spaced.time.as_deref(), Some("09:30"));

        let dir = tempfile::tempdir().unwrap();
        let sub = MarkdownSubstrate::new(NotebookPaths::new(dir.path().to_path_buf()));
        let future1 = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let future2 = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
        sub.capture(
            &CaptureRequest::raw("- 📝 [[Board Sync]] (15:00)\n  - Prep\n    - Item 1")
                .with_target(CaptureTarget::Date(future2)),
        )
        .unwrap();
        let rec = sub
            .capture(
                &CaptureRequest::raw("- 📝 [[Board Sync]] (09:00)\n  - Prep\n    - Item 0")
                    .with_target(CaptureTarget::Date(future1)),
            )
            .unwrap();

        let next = find_next_upcoming_meeting(&sub, today, "Board Sync")
            .unwrap()
            .unwrap();
        assert_eq!(next.date, future1);

        let mut cache = HashMap::new();
        let mut hit = BacklinkHit {
            source_docid: rec.docid,
            source_path: rec.filepath.clone(),
            source_label: "2026-12-10".into(),
            source_line: rec.line_start,
            parent_text: String::new(),
            line_text: "📝 [[Board Sync]] (09:00)".into(),
            child_lines: vec![],
        };
        enrich_meeting_backlink_children_cached(&sub, &mut hit, &mut cache);
        assert!(cache.contains_key(&rec.filepath));
        assert_eq!(hit.child_lines, vec!["- Prep", "  - Item 0"]);
    }

    #[test]
    fn strip_trailing_meet_and_time_ranges_work_cleanly() {
        assert_eq!(
            strip_trailing_meet(
                "Product Requirement Discussion tomorrow 10:00 \u{2013} 13:00 /meet"
            ),
            Some("Product Requirement Discussion tomorrow 10:00 \u{2013} 13:00".into())
        );
        assert_eq!(
            strip_trailing_meet("  Standup tomorrow 10:00 /MEET  "),
            Some("Standup tomorrow 10:00".into())
        );
        assert_eq!(strip_trailing_meet("/meet foo"), None);
        assert_eq!(strip_trailing_meet("//foo /meet"), None);
        assert_eq!(strip_trailing_meet("++ foo /meet"), None);
        assert_eq!(strip_trailing_meet("https://example.com/meet"), None);
        assert_eq!(strip_trailing_meet("docs/meet"), None);
        assert_eq!(strip_trailing_meet("line1\nline2 /meet"), None);
        assert_eq!(strip_trailing_meet("/meet"), None);

        let today = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let tomorrow = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();

        let en_dash = parse_meeting_spec(
            "Product Requirement Discussion tomorrow 10:00 \u{2013} 13:00",
            today,
        );
        assert_eq!(en_dash.title, "Product Requirement Discussion");
        assert_eq!(en_dash.date, Some(tomorrow));
        assert_eq!(en_dash.time.as_deref(), Some("10:00-13:00"));

        let hyphen = parse_meeting_spec(
            "Product Requirement Discussion tomorrow 10:00 - 13:00",
            today,
        );
        assert_eq!(hyphen.title, "Product Requirement Discussion");
        assert_eq!(hyphen.date, Some(tomorrow));
        assert_eq!(hyphen.time.as_deref(), Some("10:00-13:00"));

        let compact = parse_meeting_spec("Sync tomorrow 10:00-13:00", today);
        assert_eq!(compact.title, "Sync");
        assert_eq!(compact.date, Some(tomorrow));
        assert_eq!(compact.time.as_deref(), Some("10:00-13:00"));

        let compact_ampm = parse_meeting_spec("Sync tomorrow 10am-1pm", today);
        assert_eq!(compact_ampm.title, "Sync");
        assert_eq!(compact_ampm.date, Some(tomorrow));
        assert_eq!(compact_ampm.time.as_deref(), Some("10:00-13:00"));

        let to_kw = parse_meeting_spec("Sync tomorrow from 10am to 1pm", today);
        assert_eq!(to_kw.title, "Sync");
        assert_eq!(to_kw.date, Some(tomorrow));
        assert_eq!(to_kw.time.as_deref(), Some("10:00-13:00"));

        let split_ampm = parse_meeting_spec("Sync tomorrow 10:00 am - 1:30 pm", today);
        assert_eq!(split_ampm.title, "Sync");
        assert_eq!(split_ampm.date, Some(tomorrow));
        assert_eq!(split_ampm.time.as_deref(), Some("10:00-13:30"));

        let spaced_ampm_before_date =
            parse_meeting_spec("Review 10:00 am - 1:30 pm tomorrow", today);
        assert_eq!(spaced_ampm_before_date.title, "Review");
        assert_eq!(spaced_ampm_before_date.date, Some(tomorrow));
        assert_eq!(spaced_ampm_before_date.time.as_deref(), Some("10:00-13:30"));

        let single_ampm = parse_meeting_spec("Sync tomorrow at 2:30 pm", today);
        assert_eq!(single_ampm.title, "Sync");
        assert_eq!(single_ampm.date, Some(tomorrow));
        assert_eq!(single_ampm.time.as_deref(), Some("14:30"));

        let hdr =
            parse_meeting_header("- 📝 [[Product Requirement Discussion]] (10:00-13:00)").unwrap();
        assert_eq!(hdr.scheduled_time.as_deref(), Some("10:00-13:00"));
        assert!(hdr.has_end_time);

        let dir = tempfile::tempdir().unwrap();
        let sub = MarkdownSubstrate::new(NotebookPaths::new(dir.path().to_path_buf()));
        let past = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        sub.capture(
            &CaptureRequest::raw("- 📝 [[Old Topic]] (09:00)\n  - Notes\n    - done")
                .with_target(CaptureTarget::Date(past)),
        )
        .unwrap();
        sub.capture(
            &CaptureRequest::raw(
                "- 📝 [[Product Requirement Discussion]] (10:00-13:00)\n  - Prep\n    - Agenda",
            )
            .with_target(CaptureTarget::Date(today)),
        )
        .unwrap();

        let suggestions = list_meeting_suggestions(&sub, "", today);
        assert_eq!(suggestions.len(), 2);
        assert!(matches!(
            suggestions[0].kind,
            MeetingSuggestionKind::Existing {
                date,
                section: MeetingSection::Notes,
                ..
            } if date == today
        ));
        assert_eq!(suggestions[0].date_label, "Today · 10:00-13:00");
        assert_eq!(suggestions[0].meta, "1 prep");
        assert!(matches!(
            suggestions[1].kind,
            MeetingSuggestionKind::RecurringTitle { last_date } if last_date == past
        ));
    }
}
