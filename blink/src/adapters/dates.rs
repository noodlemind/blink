use chrono::{Datelike, Duration, NaiveDate, Weekday};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecurrenceRule {
    Daily,
    Weekdays,
    Weekly(Option<Weekday>),
    Monthly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedRecurrence {
    pub start: usize,
    pub end: usize,
    pub rule: RecurrenceRule,
    pub time_label: Option<String>,
    pub first_date: NaiveDate,
    pub canonical_phrase: String,
    pub short_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedDate {
    pub start: usize,
    pub end: usize,
    pub date: NaiveDate,
    pub iso: String,
    pub short_label: String,
    pub full_label: String,
}

/// Parse natural date expressions relative to `today`:
/// - `YYYY-MM-DD`
/// - `today`, `tomorrow`, `tmr`, `yesterday`
/// - `+Nd`, `-Nd`, `+Nw`, `-Nw`, `in N days`, `in N weeks`
/// - weekdays (`mon`..`sun`, `monday`..`sunday`, optional `next ` / `this `)
/// - `Mon D`, `Month D`, optional `YYYY`, or `M/D`
pub fn parse_date_expr(input: &str, today: NaiveDate) -> Option<NaiveDate> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(exact) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        return Some(exact);
    }

    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "today" => return Some(today),
        "tomorrow" | "tmr" => return today.checked_add_signed(Duration::days(1)),
        "yesterday" => return today.checked_sub_signed(Duration::days(1)),
        "next week" => return next_calendar_week_monday(today),
        "end of week" | "eow" | "end of work week" => {
            let wd = today.weekday().num_days_from_monday() as i64;
            let add = if wd <= 4 { 4 - wd } else { 11 - wd };
            return today.checked_add_signed(Duration::days(add));
        }
        "this weekend" => {
            let wd = today.weekday().num_days_from_monday() as i64;
            let add = if wd >= 5 { 0 } else { 5 - wd };
            return today.checked_add_signed(Duration::days(add));
        }
        "next weekend" => {
            return next_calendar_week_monday(today)?.checked_add_signed(Duration::days(5));
        }
        "next month" => {
            let (y, m) = if today.month() == 12 {
                (today.year() + 1, 1)
            } else {
                (today.year(), today.month() + 1)
            };
            return NaiveDate::from_ymd_opt(y, m, 1);
        }
        _ => {}
    }

    if let Some(rel) = parse_relative_offset(&lower, today) {
        return Some(rel);
    }

    if let Some(in_dur) = parse_in_duration_expr(&lower, today) {
        return Some(in_dur);
    }

    if let Some(wd) = parse_weekday_expr(&lower, today) {
        return Some(wd);
    }

    if let Some(md) = parse_month_day_expr(&lower, today) {
        return Some(md);
    }

    None
}

fn next_calendar_week_monday(today: NaiveDate) -> Option<NaiveDate> {
    let wd = today.weekday().num_days_from_monday() as i64;
    today.checked_add_signed(Duration::days(7 - wd))
}

fn add_calendar_months(today: NaiveDate, months: i64) -> Option<NaiveDate> {
    let total_months = (today.year() as i64) * 12 + (today.month0() as i64) + months;
    if total_months < 0 {
        return None;
    }
    let y = (total_months / 12) as i32;
    let m = ((total_months % 12) + 1) as u32;
    let day = today.day().min(days_in_month(y, m));
    NaiveDate::from_ymd_opt(y, m, day)
}

fn parse_in_duration_expr(lower: &str, today: NaiveDate) -> Option<NaiveDate> {
    let rest = lower.strip_prefix("in ")?.trim();
    let mut parts = rest.split_whitespace();
    let num_str = parts.next()?;
    let unit = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let count: i64 = if num_str == "a" || num_str == "an" {
        1
    } else {
        num_str.parse().ok()?
    };
    if count < 0 {
        return None;
    }
    match unit {
        "day" | "days" => today.checked_add_signed(Duration::days(count)),
        "week" | "weeks" => today.checked_add_signed(Duration::days(count.checked_mul(7)?)),
        "month" | "months" => add_calendar_months(today, count),
        _ => None,
    }
}

fn parse_relative_offset(lower: &str, today: NaiveDate) -> Option<NaiveDate> {
    let first = lower.as_bytes().first().copied()?;
    if first != b'+' && first != b'-' {
        return None;
    }
    let unit = *lower.as_bytes().last()?;
    if unit != b'd' && unit != b'w' {
        return None;
    }
    let count: i64 = lower[1..lower.len() - 1].trim().parse().ok()?;
    let days = if unit == b'w' {
        count.checked_mul(7)?
    } else {
        count
    };
    if first == b'+' {
        today.checked_add_signed(Duration::days(days))
    } else {
        today.checked_sub_signed(Duration::days(days))
    }
}

fn parse_weekday_expr(lower: &str, today: NaiveDate) -> Option<NaiveDate> {
    let (is_next_week, allow_today, rest) = if let Some(r) = lower.strip_prefix("this ") {
        (false, true, r.trim())
    } else if let Some(r) = lower.strip_prefix("next ") {
        (true, false, r.trim())
    } else {
        (false, false, lower)
    };

    let target_wd = match rest {
        "mon" | "monday" => Weekday::Mon,
        "tue" | "tues" | "tuesday" => Weekday::Tue,
        "wed" | "wednesday" => Weekday::Wed,
        "thu" | "thur" | "thurs" | "thursday" => Weekday::Thu,
        "fri" | "friday" => Weekday::Fri,
        "sat" | "saturday" => Weekday::Sat,
        "sun" | "sunday" => Weekday::Sun,
        _ => return None,
    };

    if is_next_week {
        let next_mon = next_calendar_week_monday(today)?;
        let offset = target_wd.num_days_from_monday() as i64;
        return next_mon.checked_add_signed(Duration::days(offset));
    }

    let today_num = today.weekday().num_days_from_monday() as i64;
    let target_num = target_wd.num_days_from_monday() as i64;
    let mut diff = (target_num - today_num + 7) % 7;
    if diff == 0 && !allow_today {
        diff = 7;
    }
    today.checked_add_signed(Duration::days(diff))
}

fn parse_month_day_expr(lower: &str, today: NaiveDate) -> Option<NaiveDate> {
    if let Some((m_str, d_str)) = lower.split_once('/') {
        let month: u32 = m_str.trim().parse().ok()?;
        let day: u32 = d_str.trim().parse().ok()?;
        return resolve_month_day(month, day, None, today);
    }

    let tokens: Vec<&str> = lower.split_whitespace().collect();
    if tokens.len() < 2 || tokens.len() > 3 {
        return None;
    }
    let year: Option<i32> = if tokens.len() == 3 {
        Some(tokens[2].trim_matches(',').parse().ok()?)
    } else {
        None
    };

    if let Some(month) = parse_month_name(tokens[0]) {
        let day = parse_day_number(tokens[1].trim_matches(','))?;
        return resolve_month_day(month, day, year, today);
    }
    if let Some(month) = parse_month_name(tokens[1].trim_matches(',')) {
        let day = parse_day_number(tokens[0])?;
        return resolve_month_day(month, day, year, today);
    }
    None
}

fn resolve_month_day(
    month: u32,
    day: u32,
    explicit_year: Option<i32>,
    today: NaiveDate,
) -> Option<NaiveDate> {
    if let Some(y) = explicit_year {
        return NaiveDate::from_ymd_opt(y, month, day);
    }
    let candidate = NaiveDate::from_ymd_opt(today.year(), month, day);
    match candidate {
        Some(d) if d >= today => Some(d),
        _ => NaiveDate::from_ymd_opt(today.year() + 1, month, day),
    }
}

fn parse_day_number(raw: &str) -> Option<u32> {
    let stripped = raw
        .trim_end_matches("st")
        .trim_end_matches("nd")
        .trim_end_matches("rd")
        .trim_end_matches("th");
    let day: u32 = stripped.parse().ok()?;
    if (1..=31).contains(&day) {
        Some(day)
    } else {
        None
    }
}

fn parse_month_name(raw: &str) -> Option<u32> {
    match raw {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
}

/// Expand natural-date wikilinks (`[[tomorrow]]`, `[[Dec 10]]`, `[[+3d|in 3 days]]`)
/// into canonical `[[YYYY-MM-DD]]` links while skipping code spans and fenced code blocks.
pub fn expand_natural_date_links(text: &str, today: NaiveDate) -> String {
    let mut out_lines = Vec::new();
    let mut in_fence = false;

    for raw_line in text.split('\n') {
        if raw_line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            out_lines.push(raw_line.to_string());
            continue;
        }
        if in_fence {
            out_lines.push(raw_line.to_string());
            continue;
        }
        out_lines.push(expand_line_outside_backticks(raw_line, today));
    }

    out_lines.join("\n")
}

fn expand_line_outside_backticks(line: &str, today: NaiveDate) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;

    while let Some(bt) = rest.find('`') {
        let segment = expand_wikilinks_segment(&rest[..bt], today);
        out.push_str(&expand_inline_date_tokens(&segment, today));
        let after_bt = &rest[bt + 1..];
        if let Some(close_bt) = after_bt.find('`') {
            out.push('`');
            out.push_str(&after_bt[..close_bt + 1]);
            rest = &after_bt[close_bt + 1..];
        } else {
            out.push('`');
            out.push_str(after_bt);
            return out;
        }
    }

    let segment = expand_wikilinks_segment(rest, today);
    out.push_str(&expand_inline_date_tokens(&segment, today));
    out
}

fn expand_inline_date_tokens(seg: &str, today: NaiveDate) -> String {
    let bytes = seg.as_bytes();
    let mut out = String::with_capacity(seg.len());
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if (b == b'/' || b == b'@') && i > 0 && bytes[i - 1].is_ascii_whitespace() {
            if b == b'/' {
                if let Some((replacement, consumed)) = try_expand_slash_date(&seg[i + 1..], today) {
                    out.push_str(&replacement);
                    i += 1 + consumed;
                    continue;
                }
            } else if let Some((replacement, consumed)) = try_expand_at_date(&seg[i + 1..], today) {
                out.push_str(&replacement);
                i += 1 + consumed;
                continue;
            }
        }
        let ch = seg[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn try_expand_slash_date(after_slash: &str, today: NaiveDate) -> Option<(String, usize)> {
    // Form 1: `/day <1-word or 2-word date expression>`
    if let Some(after_day_raw) = after_slash.strip_prefix("day") {
        if after_day_raw
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace())
        {
            let ws_after_day = after_day_raw
                .char_indices()
                .find(|(_, c)| !c.is_ascii_whitespace())
                .map(|(idx, _)| idx)?;
            let rest = &after_day_raw[ws_after_day..];
            let (w1_end, w2_end) = next_two_word_ends(rest);
            if let Some(end2) = w2_end {
                let (clean2, punct2) = split_trailing_punct(&rest[..end2]);
                if let Some(date) = parse_date_expr(clean2, today) {
                    let consumed = 3 + ws_after_day + end2;
                    return Some((format!("[[{}]]{punct2}", date.format("%Y-%m-%d")), consumed));
                }
            }
            if let Some(end1) = w1_end {
                let (clean1, punct1) = split_trailing_punct(&rest[..end1]);
                if let Some(date) = parse_date_expr(clean1, today) {
                    let consumed = 3 + ws_after_day + end1;
                    return Some((format!("[[{}]]{punct1}", date.format("%Y-%m-%d")), consumed));
                }
            }
            return None;
        }
    }

    // Form 2: `/<single_token>` (excluding `/today` so prose like "Run /today" stays literal)
    let tok_end = after_slash
        .find(char::is_whitespace)
        .unwrap_or(after_slash.len());
    if tok_end == 0 {
        return None;
    }
    let (clean, punct) = split_trailing_punct(&after_slash[..tok_end]);
    if clean.is_empty() || clean.eq_ignore_ascii_case("today") {
        return None;
    }
    let date = parse_date_expr(clean, today)?;
    Some((format!("[[{}]]{punct}", date.format("%Y-%m-%d")), tok_end))
}

fn try_expand_at_date(after_at: &str, today: NaiveDate) -> Option<(String, usize)> {
    if after_at.starts_with('[') {
        return None;
    }
    let tok_end = after_at
        .find(char::is_whitespace)
        .unwrap_or(after_at.len());
    if tok_end == 0 {
        return None;
    }
    let (clean, punct) = split_trailing_punct(&after_at[..tok_end]);
    if clean.is_empty() {
        return None;
    }
    let date = parse_date_expr(clean, today)?;
    Some((format!("[[{}]]{punct}", date.format("%Y-%m-%d")), tok_end))
}

fn next_two_word_ends(s: &str) -> (Option<usize>, Option<usize>) {
    let end1 = s.find(char::is_whitespace).unwrap_or(s.len());
    if end1 == 0 {
        return (None, None);
    }
    let Some(ws2) = s[end1..].find(|c: char| !c.is_ascii_whitespace()) else {
        return (Some(end1), None);
    };
    let start2 = end1 + ws2;
    let rel_end2 = s[start2..]
        .find(char::is_whitespace)
        .unwrap_or(s.len() - start2);
    if rel_end2 == 0 {
        (Some(end1), None)
    } else {
        (Some(end1), Some(start2 + rel_end2))
    }
}

fn split_trailing_punct(token: &str) -> (&str, &str) {
    let clean = token.trim_end_matches(['.', ',', ';', '!', '?']);
    (clean, &token[clean.len()..])
}

fn expand_wikilinks_segment(seg: &str, today: NaiveDate) -> String {
    let mut out = String::with_capacity(seg.len());
    let mut rest = seg;

    while let Some(open) = rest.find("[[") {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 2..];
        let Some(close) = after_open.find("]]") else {
            out.push_str(&rest[open..]);
            return out;
        };
        let inside = &after_open[..close];
        let (target_raw, alias_opt) = match inside.split_once('|') {
            Some((t, a)) => (t.trim(), Some(a.trim())),
            None => (inside.trim(), None),
        };
        let replaced = if NaiveDate::parse_from_str(target_raw, "%Y-%m-%d").is_ok() {
            None
        } else {
            parse_date_expr(target_raw, today).map(|d| {
                let iso = d.format("%Y-%m-%d").to_string();
                match alias_opt.filter(|a| !a.is_empty()) {
                    Some(alias) => format!("[[{iso}|{alias}]]"),
                    None => format!("[[{iso}]]"),
                }
            })
        };
        if let Some(link) = replaced {
            out.push_str(&link);
        } else {
            out.push_str("[[");
            out.push_str(inside);
            out.push_str("]]");
        }
        rest = &after_open[close + 2..];
    }

    out.push_str(rest);
    out
}

/// Suggest a `(YYYY-MM-DD, human_hint)` daily node candidate for `[[query` autocomplete.
pub fn suggest_date_for_query(query: &str, today: NaiveDate) -> Option<(String, String)> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return None;
    }

    if "today".starts_with(&q) && q.len() >= 2 {
        return Some((
            today.format("%Y-%m-%d").to_string(),
            format!("today \u{00b7} {}", today.format("%a, %b %-d")),
        ));
    }
    if ("tomorrow".starts_with(&q) && q.len() >= 2) || q == "tmr" {
        let d = today.checked_add_signed(Duration::days(1))?;
        return Some((
            d.format("%Y-%m-%d").to_string(),
            format!("tomorrow \u{00b7} {}", d.format("%a, %b %-d")),
        ));
    }
    if "yesterday".starts_with(&q) && q.len() >= 2 {
        let d = today.checked_sub_signed(Duration::days(1))?;
        return Some((
            d.format("%Y-%m-%d").to_string(),
            format!("yesterday \u{00b7} {}", d.format("%a, %b %-d")),
        ));
    }

    parse_date_expr(&q, today).map(|d| {
        (
            d.format("%Y-%m-%d").to_string(),
            d.format("%a, %b %-d").to_string(),
        )
    })
}

/// Detect the rightmost Todoist-style natural-language date phrase on line 1 of a task.
/// When an ISO date link (`[[YYYY-MM-DD]]`) is already present, only tokens after the last
/// ISO date link are scanned so typing a new trailing date (e.g. `tomorrow`) reschedules it.
pub fn detect_task_date(line: &str, today: NaiveDate) -> Option<DetectedDate> {
    if line.is_empty() {
        return None;
    }

    let prefix_end = last_iso_date_link_end(line)
        .map(|end| end.max(task_body_start(line)))
        .unwrap_or_else(|| task_body_start(line));
    let tokens = collect_visible_tokens(line, prefix_end);
    if tokens.is_empty() {
        return None;
    }

    for right in (0..tokens.len()).rev() {
        for span_len in [4usize, 3, 2, 1] {
            if right + 1 < span_len {
                continue;
            }
            let left = right + 1 - span_len;
            if !contiguous_whitespace_only(line, &tokens[left..=right]) {
                continue;
            }
            let raw_start = tokens[left].0;
            let raw_end = tokens[right].1;
            let raw_slice = &line[raw_start..raw_end];
            let (clean, _) = split_trailing_punct(raw_slice);
            if clean.is_empty()
                || clean.starts_with(['/', '@', '#', '['])
                || clean.contains('\'')
                || clean.contains('\u{2019}')
            {
                continue;
            }
            if let Some(date) = parse_date_expr(clean, today) {
                let end = raw_start + clean.len();
                return Some(DetectedDate {
                    start: raw_start,
                    end,
                    date,
                    iso: date.format("%Y-%m-%d").to_string(),
                    short_label: date.format("%b %-d").to_string(),
                    full_label: date.format("%a, %b %-d").to_string(),
                });
            }
        }
    }

    None
}

/// Replace the detected Todoist-style date phrase on line 1 with `[[YYYY-MM-DD]]`
/// (or reschedule an existing `[[YYYY-MM-DD]]` link when a trailing phrase is present),
/// while preserving any subsequent lines intact.
pub fn apply_detected_task_date(text: &str, today: NaiveDate) -> String {
    let mut parts = text.splitn(2, '\n');
    let first = parts.next().unwrap_or("");
    let rest = parts.next();
    let updated_first = if let Some(d) = detect_task_date(first, today) {
        apply_reschedule_span(first, &d)
    } else {
        first.to_string()
    };
    match rest {
        Some(tail) => format!("{updated_first}\n{tail}"),
        None => updated_first,
    }
}

/// Apply a previously detected task date span onto line 1, updating an existing `[[YYYY-MM-DD]]`
/// link in place if `d` appeared after it.
pub fn apply_reschedule_span(line: &str, d: &DetectedDate) -> String {
    if d.end > line.len() {
        return line.to_string();
    }
    if last_iso_date_link_end(line).is_some_and(|end| end <= d.start) {
        let before = line[..d.start].trim_end();
        let after = line[d.end..].trim_start();
        let without_phrase = if after.is_empty() {
            before.to_string()
        } else if before.is_empty() {
            after.to_string()
        } else if after.starts_with(['.', ',', ':', ';', '!', '?', ')', ']']) {
            format!("{before}{after}")
        } else {
            format!("{before} {after}")
        };
        replace_or_append_iso_date(&without_phrase, d.date)
    } else {
        let mut out = String::with_capacity(line.len() + 12);
        out.push_str(&line[..d.start]);
        out.push_str(&format!("[[{}]]", d.iso));
        out.push_str(&line[d.end..]);
        out
    }
}

fn last_iso_date_link_end(line: &str) -> Option<usize> {
    let mut offset = 0usize;
    let mut last_end = None;
    while let Some(rel_open) = line[offset..].find("[[") {
        let after_start = offset + rel_open + 2;
        let Some(rel_close) = line[after_start..].find("]]") else {
            break;
        };
        let close = after_start + rel_close;
        let inside = &line[after_start..close];
        let target = inside.split('|').next().unwrap_or("").trim();
        if NaiveDate::parse_from_str(target, "%Y-%m-%d").is_ok() {
            last_end = Some(close + 2);
        }
        offset = close + 2;
    }
    last_end
}

fn task_body_start(line: &str) -> usize {
    let ws = line.len() - line.trim_start().len();
    let trimmed = &line[ws..];
    if let Some(after_todo) = trimmed.strip_prefix("/todo") {
        if after_todo.starts_with(char::is_whitespace) {
            return ws + 5;
        }
    }
    let after_bullet = trimmed
        .strip_prefix('-')
        .or_else(|| trimmed.strip_prefix('*'))
        .or_else(|| trimmed.strip_prefix('+'))
        .map(|s| s.trim_start())
        .unwrap_or(trimmed);
    let bullet_offset = trimmed.len() - after_bullet.len();
    if let Some(after_cb) = after_bullet
        .strip_prefix("[ ]")
        .or_else(|| after_bullet.strip_prefix("[]"))
    {
        let cb_len = after_bullet.len() - after_cb.len();
        return ws + bullet_offset + cb_len;
    }
    ws
}

fn collect_visible_tokens(line: &str, start_pos: usize) -> Vec<(usize, usize)> {
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let mut i = start_pos;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'`' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'`' {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        if line[i..].starts_with("[[") {
            if let Some(rel_close) = line[i + 2..].find("]]") {
                i = i + 2 + rel_close + 2;
                continue;
            }
        }
        if (b == b'@' || b == b'#') && line[i + 1..].starts_with('[') {
            if let Some(rel_close) = line[i + 2..].find(']') {
                i = i + 2 + rel_close + 1;
                continue;
            }
        }
        if line[i..].starts_with("https://") || line[i..].starts_with("http://") {
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            continue;
        }
        let tok_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        tokens.push((tok_start, i));
    }

    tokens
}

/// Find the first `[[YYYY-MM-DD]]` (or `[[YYYY-MM-DD|...]]`) link inside `text`.
pub fn extract_first_iso_date(text: &str) -> Option<NaiveDate> {
    let mut rest = text;
    while let Some(open) = rest.find("[[") {
        let after = &rest[open + 2..];
        let close = after.find("]]")?;
        let inside = &after[..close];
        let target = inside.split('|').next().unwrap_or("").trim();
        if let Ok(d) = NaiveDate::parse_from_str(target, "%Y-%m-%d") {
            return Some(d);
        }
        rest = &after[close + 2..];
    }
    None
}

/// Replace the first `[[YYYY-MM-DD...]]` link date with `new_date`, or append ` [[YYYY-MM-DD]]`.
pub fn replace_or_append_iso_date(text: &str, new_date: NaiveDate) -> String {
    let new_iso = new_date.format("%Y-%m-%d").to_string();
    let mut offset = 0usize;
    while let Some(rel_open) = text[offset..].find("[[") {
        let open = offset + rel_open;
        let after_start = open + 2;
        let Some(rel_close) = text[after_start..].find("]]") else {
            break;
        };
        let close = after_start + rel_close;
        let inside = &text[after_start..close];
        let target = inside.split('|').next().unwrap_or("").trim();
        if NaiveDate::parse_from_str(target, "%Y-%m-%d").is_ok() {
            let mut out = String::with_capacity(text.len() + 4);
            out.push_str(&text[..after_start]);
            if let Some((_, alias)) = inside.split_once('|') {
                out.push_str(&new_iso);
                out.push('|');
                out.push_str(alias);
            } else {
                out.push_str(&new_iso);
            }
            out.push_str(&text[close..]);
            return out;
        }
        offset = close + 2;
    }
    let trimmed = text.trim_end();
    if trimmed.is_empty() {
        format!("[[{new_iso}]]")
    } else {
        format!("{trimmed} [[{new_iso}]]")
    }
}

/// Detect simple recurring task phrases (`every Monday`, `every Monday at 9am`, `every weekday`,
/// `daily`, `weekly`, `monthly`), ignoring code spans, URLs, and text inside `[[...]]`.
pub fn detect_recurrence(line: &str, today: NaiveDate) -> Option<DetectedRecurrence> {
    if line.is_empty() {
        return None;
    }
    let prefix_end = task_body_start(line);
    let tokens = collect_visible_tokens(line, prefix_end);
    if tokens.is_empty() {
        return None;
    }

    for left in (0..tokens.len()).rev() {
        let (rule, base_tokens, base_phrase) = if let Some(parsed) = parse_recurrence_prefix(line, &tokens[left..]) {
            parsed
        } else {
            continue;
        };
        let mut end_tok_idx = left + base_tokens - 1;
        let (time_label, time_tokens) = parse_optional_time_suffix(line, &tokens[end_tok_idx + 1..]);
        end_tok_idx += time_tokens;

        if !contiguous_whitespace_only(line, &tokens[left..=end_tok_idx]) {
            continue;
        }

        let start = tokens[left].0;
        let raw_end = tokens[end_tok_idx].1;
        let (clean, _) = split_trailing_punct(&line[start..raw_end]);
        let end = start + clean.len();
        let first_date = first_recurrence_date(&rule, today);
        let canonical_phrase = match &time_label {
            Some(t) => format!("{base_phrase} at {t}"),
            None => base_phrase,
        };
        let short_label = match rule {
            RecurrenceRule::Daily => "\u{21bb} daily".to_string(),
            RecurrenceRule::Weekdays => "\u{21bb} weekdays".to_string(),
            RecurrenceRule::Weekly(Some(wd)) => {
                format!("\u{21bb} {wd} \u{00b7} {}", first_date.format("%b %-d"))
            }
            RecurrenceRule::Weekly(None) => "\u{21bb} weekly".to_string(),
            RecurrenceRule::Monthly => "\u{21bb} monthly".to_string(),
        };
        return Some(DetectedRecurrence {
            start,
            end,
            rule,
            time_label,
            first_date,
            canonical_phrase,
            short_label,
        });
    }

    None
}

/// Compute the next occurrence strictly after `base.max(today)`.
pub fn next_recurrence_date(rule: &RecurrenceRule, base: NaiveDate, today: NaiveDate) -> NaiveDate {
    let anchor = base.max(today);
    match rule {
        RecurrenceRule::Daily => anchor + Duration::days(1),
        RecurrenceRule::Weekdays => {
            let mut d = anchor + Duration::days(1);
            while d.weekday().num_days_from_monday() >= 5 {
                d += Duration::days(1);
            }
            d
        }
        RecurrenceRule::Weekly(Some(wd)) => {
            let a = anchor.weekday().num_days_from_monday() as i64;
            let t = wd.num_days_from_monday() as i64;
            let mut diff = (t - a + 7) % 7;
            if diff == 0 {
                diff = 7;
            }
            anchor + Duration::days(diff)
        }
        RecurrenceRule::Weekly(None) => anchor + Duration::days(7),
        RecurrenceRule::Monthly => {
            let (y, m) = if anchor.month() == 12 {
                (anchor.year() + 1, 1)
            } else {
                (anchor.year(), anchor.month() + 1)
            };
            let day = anchor.day().min(days_in_month(y, m));
            NaiveDate::from_ymd_opt(y, m, day).unwrap_or(anchor + Duration::days(30))
        }
    }
}

/// Append ` [[YYYY-MM-DD]]` on line 1 when a recurring phrase is detected and no ISO date link exists yet.
pub fn apply_detected_task_recurrence(text: &str, today: NaiveDate) -> String {
    let mut parts = text.splitn(2, '\n');
    let first = parts.next().unwrap_or("");
    let rest = parts.next();
    let updated_first = if last_iso_date_link_end(first).is_none() {
        if let Some(rec) = detect_recurrence(first, today) {
            format!(
                "{} [[{}]]",
                first.trim_end(),
                rec.first_date.format("%Y-%m-%d")
            )
        } else {
            first.to_string()
        }
    } else {
        first.to_string()
    };
    match rest {
        Some(tail) => format!("{updated_first}\n{tail}"),
        None => updated_first,
    }
}

/// Apply task recurrence scheduling first (preserving phrases like `every Monday`) and fall back
/// to one-off Todoist natural-language date rewriting when no recurrence pattern is present.
pub fn apply_task_scheduling(text: &str, today: NaiveDate) -> String {
    let with_recurrence = apply_detected_task_recurrence(text, today);
    apply_detected_task_date(&with_recurrence, today)
}

fn first_recurrence_date(rule: &RecurrenceRule, today: NaiveDate) -> NaiveDate {
    match rule {
        RecurrenceRule::Daily | RecurrenceRule::Weekly(None) | RecurrenceRule::Monthly => today,
        RecurrenceRule::Weekdays => {
            let mut d = today;
            while d.weekday().num_days_from_monday() >= 5 {
                d += Duration::days(1);
            }
            d
        }
        RecurrenceRule::Weekly(Some(wd)) => {
            let a = today.weekday().num_days_from_monday() as i64;
            let t = wd.num_days_from_monday() as i64;
            let diff = (t - a + 7) % 7;
            today + Duration::days(diff)
        }
    }
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (next_y, next_m) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let first_of_next = NaiveDate::from_ymd_opt(next_y, next_m, 1).unwrap();
    (first_of_next - Duration::days(1)).day()
}

fn parse_recurrence_prefix(
    line: &str,
    tokens: &[(usize, usize)],
) -> Option<(RecurrenceRule, usize, String)> {
    let t0 = split_trailing_punct(&line[tokens[0].0..tokens[0].1]).0;
    if t0.starts_with(['/', '@', '#', '[']) {
        return None;
    }
    let w0 = t0.to_ascii_lowercase();

    if w0 == "every" && tokens.len() >= 2 && contiguous_whitespace_only(line, &tokens[..2]) {
        let t1 = split_trailing_punct(&line[tokens[1].0..tokens[1].1]).0;
        let w1 = t1.to_ascii_lowercase();
        return match w1.as_str() {
            "day" | "daily" => Some((RecurrenceRule::Daily, 2, "every day".into())),
            "weekday" | "weekdays" => Some((RecurrenceRule::Weekdays, 2, "every weekday".into())),
            "week" => Some((RecurrenceRule::Weekly(None), 2, "every week".into())),
            "month" => Some((RecurrenceRule::Monthly, 2, "every month".into())),
            _ => parse_weekday_name(&w1).map(|wd| {
                (
                    RecurrenceRule::Weekly(Some(wd)),
                    2,
                    format!("every {}", full_weekday_name(wd)),
                )
            }),
        };
    }

    // Only treat single-word `daily`/`weekly`/`monthly`/`weekdays` if not followed by something mid-noun;
    // any token boundaries from collect_visible_tokens are already whole words.
    match w0.as_str() {
        "daily" => Some((RecurrenceRule::Daily, 1, "every day".into())),
        "weekdays" => Some((RecurrenceRule::Weekdays, 1, "every weekday".into())),
        "weekly" => Some((RecurrenceRule::Weekly(None), 1, "every week".into())),
        "monthly" => Some((RecurrenceRule::Monthly, 1, "every month".into())),
        _ => None,
    }
}

fn parse_optional_time_suffix(line: &str, rest: &[(usize, usize)]) -> (Option<String>, usize) {
    if rest.len() < 2 || !contiguous_whitespace_only(line, &rest[..2]) {
        return (None, 0);
    }
    let w0 = line[rest[0].0..rest[0].1].to_ascii_lowercase();
    if w0 != "at" {
        return (None, 0);
    }
    let raw1 = split_trailing_punct(&line[rest[1].0..rest[1].1]).0;
    if let Some(hhmm) = parse_time_token(raw1, None) {
        return (Some(hhmm), 2);
    }
    if rest.len() >= 3 && contiguous_whitespace_only(line, &rest[..3]) {
        let raw2 = split_trailing_punct(&line[rest[2].0..rest[2].1]).0;
        if let Some(hhmm) = parse_time_token(raw1, Some(raw2)) {
            return (Some(hhmm), 3);
        }
    }
    (None, 0)
}

fn parse_time_token(tok: &str, ampm_tok: Option<&str>) -> Option<String> {
    let lower = tok.to_ascii_lowercase();
    let (core, inline_ampm) = if let Some(s) = lower.strip_suffix("am") {
        (s, Some("am"))
    } else if let Some(s) = lower.strip_suffix("pm") {
        (s, Some("pm"))
    } else {
        (lower.as_str(), None)
    };
    let sep_ampm = ampm_tok.map(str::to_ascii_lowercase);
    let ampm = inline_ampm.or(match sep_ampm.as_deref() {
        Some("am") => Some("am"),
        Some("pm") => Some("pm"),
        _ => None,
    });
    if ampm_tok.is_some() && ampm.is_none() {
        return None;
    }
    let (h_str, m_str) = match core.split_once(':') {
        Some((h, m)) => (h, m),
        None => {
            // Bare numbers without `am`/`pm` (like `at 9`) shouldn't greedily parse unless unambiguous or am/pm present.
            ampm?;
            (core, "00")
        }
    };
    if m_str.len() != 2 {
        return None;
    }
    let mut hour: u32 = h_str.parse().ok()?;
    let min: u32 = m_str.parse().ok()?;
    if min >= 60 {
        return None;
    }
    match ampm {
        Some("am") => {
            if hour == 0 || hour > 12 {
                return None;
            }
            if hour == 12 {
                hour = 0;
            }
        }
        Some("pm") => {
            if hour == 0 || hour > 12 {
                return None;
            }
            if hour < 12 {
                hour += 12;
            }
        }
        _ => {
            if hour >= 24 {
                return None;
            }
        }
    }
    Some(format!("{hour:02}:{min:02}"))
}

fn parse_weekday_name(w: &str) -> Option<Weekday> {
    match w {
        "mon" | "monday" => Some(Weekday::Mon),
        "tue" | "tues" | "tuesday" => Some(Weekday::Tue),
        "wed" | "wednesday" => Some(Weekday::Wed),
        "thu" | "thur" | "thurs" | "thursday" => Some(Weekday::Thu),
        "fri" | "friday" => Some(Weekday::Fri),
        "sat" | "saturday" => Some(Weekday::Sat),
        "sun" | "sunday" => Some(Weekday::Sun),
        _ => None,
    }
}

fn full_weekday_name(wd: Weekday) -> &'static str {
    match wd {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

fn contiguous_whitespace_only(line: &str, span: &[(usize, usize)]) -> bool {
    for pair in span.windows(2) {
        let gap = &line[pair[0].1..pair[1].0];
        if gap.is_empty() || !gap.bytes().all(|b| b.is_ascii_whitespace()) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 4).unwrap() // Friday
    }

    #[test]
    fn parses_relative_weekday_and_month_day_expressions() {
        let today = anchor();
        assert_eq!(parse_date_expr("today", today), Some(today));
        assert_eq!(
            parse_date_expr("tomorrow", today),
            NaiveDate::from_ymd_opt(2026, 12, 5)
        );
        assert_eq!(
            parse_date_expr("yesterday", today),
            NaiveDate::from_ymd_opt(2026, 12, 3)
        );
        assert_eq!(
            parse_date_expr("+3d", today),
            NaiveDate::from_ymd_opt(2026, 12, 7)
        );
        assert_eq!(
            parse_date_expr("+1w", today),
            NaiveDate::from_ymd_opt(2026, 12, 11)
        );
        assert_eq!(
            parse_date_expr("monday", today),
            NaiveDate::from_ymd_opt(2026, 12, 7)
        );
        assert_eq!(
            parse_date_expr("next friday", today),
            NaiveDate::from_ymd_opt(2026, 12, 11)
        );
        assert_eq!(
            parse_date_expr("Dec 10", today),
            NaiveDate::from_ymd_opt(2026, 12, 10)
        );
        assert_eq!(
            parse_date_expr("Jan 5", today),
            NaiveDate::from_ymd_opt(2027, 1, 5)
        );
        assert_eq!(
            parse_date_expr("2026-12-20", today),
            NaiveDate::from_ymd_opt(2026, 12, 20)
        );
    }

    #[test]
    fn expands_natural_date_links_outside_code() {
        let today = anchor();
        let text = "Follow up [[tomorrow]] and `[[tomorrow]]` plus [[+2d|Sunday]]\n```\n[[tomorrow]]\n```";
        let expanded = expand_natural_date_links(text, today);
        assert_eq!(
            expanded,
            "Follow up [[2026-12-05]] and `[[tomorrow]]` plus [[2026-12-06|Sunday]]\n```\n[[tomorrow]]\n```"
        );
    }

    #[test]
    fn expands_inline_slash_and_at_date_tags_safely() {
        let today = anchor();
        assert_eq!(
            expand_natural_date_links("[ ] Testing to add a new task /tomorrow", today),
            "[ ] Testing to add a new task [[2026-12-05]]"
        );
        assert_eq!(
            expand_natural_date_links("[ ] Another item to future date /day tomorrow", today),
            "[ ] Another item to future date [[2026-12-05]]"
        );
        assert_eq!(
            expand_natural_date_links("[ ] Plan review /day Dec 10.", today),
            "[ ] Plan review [[2026-12-10]]."
        );
        assert_eq!(
            expand_natural_date_links("[ ] Call @[Michael Simpson] @tomorrow", today),
            "[ ] Call @[Michael Simpson] [[2026-12-05]]"
        );
        assert_eq!(
            expand_natural_date_links(
                "Check https://confluence/domain/tomorrow and run /today and `[ ] test /tomorrow`",
                today
            ),
            "Check https://confluence/domain/tomorrow and run /today and `[ ] test /tomorrow`"
        );
    }

    #[test]
    fn suggests_dates_from_prefixes() {
        let today = anchor();
        assert_eq!(
            suggest_date_for_query("tom", today).map(|(iso, _)| iso),
            Some("2026-12-05".into())
        );
        assert_eq!(
            suggest_date_for_query("Dec 10", today).map(|(iso, _)| iso),
            Some("2026-12-10".into())
        );
    }

    #[test]
    fn detects_todoist_style_dates_on_tasks_cleanly() {
        let today = anchor();

        assert_eq!(
            apply_detected_task_date("[] Review SER plan tomorrow", today),
            "[] Review SER plan [[2026-12-05]]"
        );
        assert_eq!(
            apply_detected_task_date("[] Review SER plan by Dec 10.", today),
            "[] Review SER plan by [[2026-12-10]]."
        );
        assert_eq!(
            apply_detected_task_date("[] Sync with @[Michael Simpson] next monday", today),
            "[] Sync with @[Michael Simpson] [[2026-12-07]]"
        );
        assert_eq!(
            apply_detected_task_date("/todo Check metrics in 3 days", today),
            "/todo Check metrics [[2026-12-07]]"
        );
        assert_eq!(
            apply_detected_task_date("[] Prepare Monday standup tomorrow", today),
            "[] Prepare Monday standup [[2026-12-05]]"
        );

        assert!(detect_task_date("[] Check tomorrow's roadmap", today).is_none());
        assert!(detect_task_date("[] Review `tomorrow` literal", today).is_none());
        assert!(detect_task_date("[] Already scheduled [[2026-12-10]]", today).is_none());
        assert!(detect_task_date("[] Prepare Monday standup [[2026-12-10]]", today).is_none());

        assert_eq!(
            apply_detected_task_date("[] What happens with [[2026-12-03]] #p2 tomorrow", today),
            "[] What happens with [[2026-12-05]] #p2"
        );
        assert_eq!(
            apply_detected_task_date("[] Task [[2026-12-03]] next monday #p1", today),
            "[] Task [[2026-12-07]] #p1"
        );
    }

    #[test]
    fn detects_and_advances_recurrence_rules_cleanly() {
        let friday = anchor(); // 2026-12-04 (Fri)
        let rec = detect_recurrence("[] Send agenda every Monday at 9am", friday).unwrap();
        assert_eq!(rec.rule, RecurrenceRule::Weekly(Some(Weekday::Mon)));
        assert_eq!(rec.time_label.as_deref(), Some("09:00"));
        assert_eq!(rec.first_date, NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        assert_eq!(rec.canonical_phrase, "every Monday at 09:00");
        assert_eq!(
            next_recurrence_date(&rec.rule, rec.first_date, friday),
            NaiveDate::from_ymd_opt(2026, 12, 14).unwrap()
        );

        let wd = detect_recurrence("[] Sync standup every weekday", friday).unwrap();
        assert_eq!(wd.first_date, friday);
        assert_eq!(
            next_recurrence_date(&wd.rule, friday, friday),
            NaiveDate::from_ymd_opt(2026, 12, 7).unwrap()
        );

        let jan31 = NaiveDate::from_ymd_opt(2027, 1, 31).unwrap();
        assert_eq!(
            next_recurrence_date(&RecurrenceRule::Monthly, jan31, jan31),
            NaiveDate::from_ymd_opt(2027, 2, 28).unwrap()
        );

        assert!(detect_recurrence("[] Keep `every Monday` literal", friday).is_none());
        assert_eq!(
            apply_detected_task_recurrence("[] Standup every Monday at 9am", friday),
            "[] Standup every Monday at 9am [[2026-12-07]]"
        );
        assert_eq!(
            replace_or_append_iso_date(
                "[] Standup every Monday at 9am [[2026-12-07]]",
                NaiveDate::from_ymd_opt(2026, 12, 14).unwrap()
            ),
            "[] Standup every Monday at 9am [[2026-12-14]]"
        );
    }

    #[test]
    fn parses_calendar_boundaries_and_natural_in_phrases() {
        let friday = anchor(); // 2026-12-04 (Fri)
        let monday = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();

        assert_eq!(
            parse_date_expr("next week", friday),
            NaiveDate::from_ymd_opt(2026, 12, 7)
        );
        assert_eq!(
            parse_date_expr("next week", monday),
            NaiveDate::from_ymd_opt(2026, 12, 14)
        );
        assert_eq!(
            parse_date_expr("in a week", friday),
            NaiveDate::from_ymd_opt(2026, 12, 11)
        );
        assert_eq!(
            parse_date_expr("end of week", monday),
            NaiveDate::from_ymd_opt(2026, 12, 11)
        );
        assert_eq!(parse_date_expr("eow", friday), Some(friday));
        assert_eq!(
            parse_date_expr("end of work week", monday),
            NaiveDate::from_ymd_opt(2026, 12, 11)
        );
        assert_eq!(
            parse_date_expr("this weekend", friday),
            NaiveDate::from_ymd_opt(2026, 12, 5)
        );
        assert_eq!(
            parse_date_expr("next weekend", friday),
            NaiveDate::from_ymd_opt(2026, 12, 12)
        );
        assert_eq!(
            parse_date_expr("next month", friday),
            NaiveDate::from_ymd_opt(2027, 1, 1)
        );
        assert_eq!(
            parse_date_expr("in a month", friday),
            NaiveDate::from_ymd_opt(2027, 1, 4)
        );
        assert_eq!(
            parse_date_expr("in a month", NaiveDate::from_ymd_opt(2027, 1, 31).unwrap()),
            NaiveDate::from_ymd_opt(2027, 2, 28)
        );
        assert_eq!(
            parse_date_expr("next friday", monday),
            NaiveDate::from_ymd_opt(2026, 12, 18)
        );

        assert_eq!(
            apply_task_scheduling("[] Budget review next week", friday),
            "[] Budget review [[2026-12-07]]"
        );
        assert_eq!(
            apply_task_scheduling("[] Ship release end of work week", monday),
            "[] Ship release [[2026-12-11]]"
        );
        assert_eq!(
            apply_task_scheduling("[] Weekly sync every week", friday),
            "[] Weekly sync every week [[2026-12-04]]"
        );
    }
}
