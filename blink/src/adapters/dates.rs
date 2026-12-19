use chrono::{Datelike, Duration, NaiveDate, Weekday};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecurrenceRule {
    Daily,
    Weekdays,
    Weekly(Option<Weekday>),
    Monthly,
    EveryNDays(u32),
    EveryNWeeks(u32, Option<Weekday>),
    Yearly,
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
/// - `YYYY-MM-DD` (years `1900..=2199`)
/// - `today`, `tomorrow`, `tmr`, `yesterday`, `eod`/`end of day`/`tonight`/`this evening`
/// - `eow`/`end of week`/`end of work week`, `this weekend`, `next weekend`, `next week`
/// - `eom`/`end of month`, `next month`, `eoy`/`end of year`, `next year`
/// - `+Nd`, `-Nd`, `+Nw`, `-Nw`, `+Nm`, `-Nm`, `in N days`, `in N weeks`, `in N months`
/// - weekdays (`mon`..`sun`, `monday`..`sunday`, optional `next ` / `this `)
/// - `Mon D`, `Month D`, optional `YYYY`, or `M/D`, `M/D/YY`, `M/D/YYYY`
pub fn parse_date_expr(input: &str, today: NaiveDate) -> Option<NaiveDate> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() == 10 && trimmed.as_bytes()[4] == b'-' && trimmed.as_bytes()[7] == b'-' {
        if let Ok(exact) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
            if is_valid_explicit_year(exact.year()) {
                return Some(exact);
            }
        }
        return None;
    }

    if trimmed.eq_ignore_ascii_case("today")
        || trimmed.eq_ignore_ascii_case("eod")
        || trimmed.eq_ignore_ascii_case("end of day")
        || trimmed.eq_ignore_ascii_case("tonight")
        || trimmed.eq_ignore_ascii_case("this evening")
    {
        return Some(today);
    }
    if trimmed.eq_ignore_ascii_case("tomorrow") || trimmed.eq_ignore_ascii_case("tmr") {
        return today.checked_add_signed(Duration::days(1));
    }
    if trimmed.eq_ignore_ascii_case("yesterday") {
        return today.checked_sub_signed(Duration::days(1));
    }
    if trimmed.eq_ignore_ascii_case("next week") {
        return next_calendar_week_monday(today);
    }
    if trimmed.eq_ignore_ascii_case("end of week")
        || trimmed.eq_ignore_ascii_case("eow")
        || trimmed.eq_ignore_ascii_case("end of work week")
    {
        let wd = today.weekday().num_days_from_monday() as i64;
        let add = if wd <= 4 { 4 - wd } else { 11 - wd };
        return today.checked_add_signed(Duration::days(add));
    }
    if trimmed.eq_ignore_ascii_case("this weekend") {
        let wd = today.weekday().num_days_from_monday() as i64;
        let add = if wd >= 5 { 0 } else { 5 - wd };
        return today.checked_add_signed(Duration::days(add));
    }
    if trimmed.eq_ignore_ascii_case("next weekend") {
        return next_calendar_week_monday(today)?.checked_add_signed(Duration::days(5));
    }
    if trimmed.eq_ignore_ascii_case("next month") {
        let (y, m) = if today.month() == 12 {
            (today.year() + 1, 1)
        } else {
            (today.year(), today.month() + 1)
        };
        return NaiveDate::from_ymd_opt(y, m, 1);
    }
    if trimmed.eq_ignore_ascii_case("eom") || trimmed.eq_ignore_ascii_case("end of month") {
        let last_day = days_in_month(today.year(), today.month());
        return NaiveDate::from_ymd_opt(today.year(), today.month(), last_day);
    }
    if trimmed.eq_ignore_ascii_case("eoy") || trimmed.eq_ignore_ascii_case("end of year") {
        return NaiveDate::from_ymd_opt(today.year(), 12, 31);
    }
    if trimmed.eq_ignore_ascii_case("next year") {
        return NaiveDate::from_ymd_opt(today.year() + 1, 1, 1);
    }

    if let Some(rel) = parse_relative_offset(trimmed, today) {
        return Some(rel);
    }

    if let Some(in_dur) = parse_in_duration_expr(trimmed, today) {
        return Some(in_dur);
    }

    if let Some(wd) = parse_weekday_expr(trimmed, today) {
        return Some(wd);
    }

    if let Some(md) = parse_month_day_expr(trimmed, today) {
        return Some(md);
    }

    None
}

fn is_valid_explicit_year(year: i32) -> bool {
    (1900..=2199).contains(&year)
}

fn strip_prefix_ascii_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn next_calendar_week_monday(today: NaiveDate) -> Option<NaiveDate> {
    let wd = today.weekday().num_days_from_monday() as i64;
    today.checked_add_signed(Duration::days(7 - wd))
}

fn add_calendar_months(today: NaiveDate, months: i64) -> Option<NaiveDate> {
    let total_months = i64::from(today.year())
        .checked_mul(12)?
        .checked_add(i64::from(today.month0()))?
        .checked_add(months)?;
    if total_months < 0 {
        return None;
    }
    let y = i32::try_from(total_months / 12).ok()?;
    let m = u32::try_from((total_months % 12) + 1).ok()?;
    let day = today.day().min(days_in_month(y, m));
    NaiveDate::from_ymd_opt(y, m, day)
}

fn parse_small_number_word(raw: &str) -> Option<i64> {
    if raw.eq_ignore_ascii_case("a")
        || raw.eq_ignore_ascii_case("an")
        || raw.eq_ignore_ascii_case("one")
    {
        return Some(1);
    }
    if raw.eq_ignore_ascii_case("two") {
        return Some(2);
    }
    if raw.eq_ignore_ascii_case("three") {
        return Some(3);
    }
    if raw.eq_ignore_ascii_case("four") {
        return Some(4);
    }
    if raw.eq_ignore_ascii_case("five") {
        return Some(5);
    }
    if raw.eq_ignore_ascii_case("six") {
        return Some(6);
    }
    if raw.eq_ignore_ascii_case("seven") {
        return Some(7);
    }
    if raw.eq_ignore_ascii_case("eight") {
        return Some(8);
    }
    if raw.eq_ignore_ascii_case("nine") {
        return Some(9);
    }
    if raw.eq_ignore_ascii_case("ten") {
        return Some(10);
    }
    if raw.eq_ignore_ascii_case("eleven") {
        return Some(11);
    }
    if raw.eq_ignore_ascii_case("twelve") {
        return Some(12);
    }
    if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) {
        return raw.parse().ok();
    }
    None
}

fn parse_in_duration_expr(trimmed: &str, today: NaiveDate) -> Option<NaiveDate> {
    let rest = strip_prefix_ascii_ci(trimmed, "in ")?.trim();
    let mut parts = rest.split_whitespace();
    let num_str = parts.next()?;
    let unit = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let count = parse_small_number_word(num_str)?;
    if count < 0 {
        return None;
    }
    if unit.eq_ignore_ascii_case("day") || unit.eq_ignore_ascii_case("days") {
        today.checked_add_signed(chrono::TimeDelta::try_days(count)?)
    } else if unit.eq_ignore_ascii_case("week") || unit.eq_ignore_ascii_case("weeks") {
        today.checked_add_signed(chrono::TimeDelta::try_days(count.checked_mul(7)?)?)
    } else if unit.eq_ignore_ascii_case("month") || unit.eq_ignore_ascii_case("months") {
        add_calendar_months(today, count)
    } else if unit.eq_ignore_ascii_case("year") || unit.eq_ignore_ascii_case("years") {
        add_calendar_months(today, count.checked_mul(12)?)
    } else {
        None
    }
}

fn parse_relative_offset(trimmed: &str, today: NaiveDate) -> Option<NaiveDate> {
    let bytes = trimmed.as_bytes();
    let first = *bytes.first()?;
    if first != b'+' && first != b'-' {
        return None;
    }
    let unit = bytes.last()?.to_ascii_lowercase();
    if unit != b'd' && unit != b'w' && unit != b'm' {
        return None;
    }
    let num_part = trimmed[1..trimmed.len() - 1].trim();
    if num_part.is_empty() || !num_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let count: i64 = num_part.parse().ok()?;
    if unit == b'm' {
        let months = if first == b'+' {
            count
        } else {
            count.checked_neg()?
        };
        return add_calendar_months(today, months);
    }
    let days = if unit == b'w' {
        count.checked_mul(7)?
    } else {
        count
    };
    let delta = chrono::TimeDelta::try_days(days)?;
    if first == b'+' {
        today.checked_add_signed(delta)
    } else {
        today.checked_sub_signed(delta)
    }
}

fn parse_weekday_expr(trimmed: &str, today: NaiveDate) -> Option<NaiveDate> {
    let (is_next_week, allow_today, rest) = if let Some(r) = strip_prefix_ascii_ci(trimmed, "this ")
    {
        (false, true, r.trim())
    } else if let Some(r) = strip_prefix_ascii_ci(trimmed, "next ") {
        (true, false, r.trim())
    } else {
        (false, false, trimmed)
    };

    let target_wd = parse_weekday_name(rest)?;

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

fn parse_slash_date(trimmed: &str, today: NaiveDate) -> Option<(NaiveDate, bool)> {
    let mut parts = trimmed.split('/');
    let m_str = parts.next()?.trim();
    let d_str = parts.next()?.trim();
    let y_opt = parts.next().map(str::trim);
    if parts.next().is_some() {
        return None;
    }
    if m_str.is_empty()
        || d_str.is_empty()
        || !m_str.bytes().all(|b| b.is_ascii_digit())
        || !d_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let month: u32 = m_str.parse().ok()?;
    let day: u32 = d_str.parse().ok()?;
    match y_opt {
        None => resolve_month_day(month, day, None, today).map(|d| (d, false)),
        Some(y_str) => {
            if !y_str.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let year = match y_str.len() {
                4 => {
                    let y: i32 = y_str.parse().ok()?;
                    if !is_valid_explicit_year(y) {
                        return None;
                    }
                    y
                }
                2 => {
                    let yy: i32 = y_str.parse().ok()?;
                    if yy >= 70 {
                        1900 + yy
                    } else {
                        2000 + yy
                    }
                }
                _ => return None,
            };
            resolve_month_day(month, day, Some(year), today).map(|d| (d, true))
        }
    }
}

fn parse_month_day_expr(trimmed: &str, today: NaiveDate) -> Option<NaiveDate> {
    if trimmed.contains('/') {
        return parse_slash_date(trimmed, today).map(|(d, _)| d);
    }

    let mut iter = trimmed.split_whitespace();
    let t0 = iter.next()?;
    let t1 = iter.next()?;
    let t2 = iter.next();
    if iter.next().is_some() {
        return None;
    }

    let year: Option<i32> = if let Some(y_raw) = t2 {
        let y_clean = y_raw.trim_matches(',');
        if y_clean.len() != 4 || !y_clean.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let y: i32 = y_clean.parse().ok()?;
        if !is_valid_explicit_year(y) {
            return None;
        }
        Some(y)
    } else {
        None
    };

    if let Some(month) = parse_month_name(t0) {
        let day = parse_day_number(t1.trim_matches(','))?;
        return resolve_month_day(month, day, year, today);
    }
    if let Some(month) = parse_month_name(t1.trim_matches(',')) {
        let day = parse_day_number(t0)?;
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
        if !is_valid_explicit_year(y) {
            return None;
        }
        return NaiveDate::from_ymd_opt(y, month, day);
    }
    let candidate = NaiveDate::from_ymd_opt(today.year(), month, day);
    match candidate {
        Some(d) if d >= today => Some(d),
        _ => NaiveDate::from_ymd_opt(today.year() + 1, month, day),
    }
}

fn parse_day_number(raw: &str) -> Option<u32> {
    let stripped = ["st", "nd", "rd", "th"]
        .into_iter()
        .find_map(|sfx| {
            let pos = raw.len().checked_sub(sfx.len())?;
            let tail = raw.get(pos..)?;
            tail.eq_ignore_ascii_case(sfx)
                .then(|| raw.get(..pos))
                .flatten()
        })
        .unwrap_or(raw);
    if stripped.is_empty() || !stripped.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let day: u32 = stripped.parse().ok()?;
    if (1..=31).contains(&day) {
        Some(day)
    } else {
        None
    }
}

fn parse_month_name(raw: &str) -> Option<u32> {
    if raw.eq_ignore_ascii_case("jan") || raw.eq_ignore_ascii_case("january") {
        Some(1)
    } else if raw.eq_ignore_ascii_case("feb") || raw.eq_ignore_ascii_case("february") {
        Some(2)
    } else if raw.eq_ignore_ascii_case("mar") || raw.eq_ignore_ascii_case("march") {
        Some(3)
    } else if raw.eq_ignore_ascii_case("apr") || raw.eq_ignore_ascii_case("april") {
        Some(4)
    } else if raw.eq_ignore_ascii_case("may") {
        Some(5)
    } else if raw.eq_ignore_ascii_case("jun") || raw.eq_ignore_ascii_case("june") {
        Some(6)
    } else if raw.eq_ignore_ascii_case("jul") || raw.eq_ignore_ascii_case("july") {
        Some(7)
    } else if raw.eq_ignore_ascii_case("aug") || raw.eq_ignore_ascii_case("august") {
        Some(8)
    } else if raw.eq_ignore_ascii_case("sep")
        || raw.eq_ignore_ascii_case("sept")
        || raw.eq_ignore_ascii_case("september")
    {
        Some(9)
    } else if raw.eq_ignore_ascii_case("oct") || raw.eq_ignore_ascii_case("october") {
        Some(10)
    } else if raw.eq_ignore_ascii_case("nov") || raw.eq_ignore_ascii_case("november") {
        Some(11)
    } else if raw.eq_ignore_ascii_case("dec") || raw.eq_ignore_ascii_case("december") {
        Some(12)
    } else {
        None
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
        if seg[i..].starts_with("[[") {
            if let Some(rel_close) = seg[i + 2..].find("]]") {
                let end = i + 2 + rel_close + 2;
                out.push_str(&seg[i..end]);
                i = end;
                continue;
            }
        }
        let b = bytes[i];
        if (b == b'/' || b == b'@') && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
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
        let Some(ch) = seg[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn try_expand_slash_date(after_slash: &str, today: NaiveDate) -> Option<(String, usize)> {
    // Form 1: `/day <1-to-4-word date expression>`
    if let Some(after_day_raw) = strip_prefix_ascii_ci(after_slash, "day") {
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
            let ends = next_n_word_ends::<4>(rest);
            for end in ends.into_iter().rev().flatten() {
                let (clean, punct) = split_trailing_punct(&rest[..end]);
                if let Some(date) = parse_date_expr(clean, today) {
                    let consumed = 3 + ws_after_day + end;
                    return Some((format!("[[{}]]{punct}", date.format("%Y-%m-%d")), consumed));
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
    let ends = next_n_word_ends::<2>(after_at);
    for end in ends.into_iter().rev().flatten() {
        let (clean, punct) = split_trailing_punct(&after_at[..end]);
        if clean.is_empty() {
            continue;
        }
        if let Some(date) = parse_date_expr(clean, today) {
            return Some((format!("[[{}]]{punct}", date.format("%Y-%m-%d")), end));
        }
    }
    None
}

fn next_n_word_ends<const N: usize>(s: &str) -> [Option<usize>; N] {
    let mut ends = [None; N];
    let mut pos = 0usize;
    for slot in &mut ends {
        if pos >= s.len() {
            break;
        }
        let Some(ws_rel) = s[pos..].find(|c: char| !c.is_ascii_whitespace()) else {
            break;
        };
        let word_start = pos + ws_rel;
        if pos > 0 && ws_rel == 0 {
            break;
        }
        let rel_end = s[word_start..]
            .find(char::is_whitespace)
            .unwrap_or(s.len() - word_start);
        if rel_end == 0 {
            break;
        }
        let word_end = word_start + rel_end;
        *slot = Some(word_end);
        pos = word_end;
    }
    ends
}

pub(crate) fn split_trailing_punct(token: &str) -> (&str, &str) {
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
    if "tonight".starts_with(&q) && q.len() >= 3 {
        return Some((
            today.format("%Y-%m-%d").to_string(),
            format!("tonight \u{00b7} {}", today.format("%a, %b %-d")),
        ));
    }
    if "next week".starts_with(&q) && q.len() >= 6 {
        let d = parse_date_expr("next week", today)?;
        return Some((
            d.format("%Y-%m-%d").to_string(),
            format!("next week \u{00b7} {}", d.format("%a, %b %-d")),
        ));
    }
    if let Some(rest) = q.strip_prefix("next ") {
        if rest.len() >= 2 {
            for (name, _) in [
                ("monday", Weekday::Mon),
                ("tuesday", Weekday::Tue),
                ("wednesday", Weekday::Wed),
                ("thursday", Weekday::Thu),
                ("friday", Weekday::Fri),
                ("saturday", Weekday::Sat),
                ("sunday", Weekday::Sun),
            ] {
                if name.starts_with(rest) {
                    let expr = format!("next {name}");
                    let d = parse_date_expr(&expr, today)?;
                    return Some((
                        d.format("%Y-%m-%d").to_string(),
                        format!("{expr} \u{00b7} {}", d.format("%a, %b %-d")),
                    ));
                }
            }
        }
    }
    for (phrase, label) in [
        ("end of day", "eod"),
        ("end of week", "eow"),
        ("end of month", "eom"),
        ("end of year", "eoy"),
    ] {
        if q == label || (phrase.starts_with(&q) && q.len() >= 7) {
            let d = parse_date_expr(phrase, today)?;
            return Some((
                d.format("%Y-%m-%d").to_string(),
                format!("{label} \u{00b7} {}", d.format("%a, %b %-d")),
            ));
        }
    }
    if q.len() >= 2 {
        for name in [
            "monday",
            "tuesday",
            "wednesday",
            "thursday",
            "friday",
            "saturday",
            "sunday",
        ] {
            if name.starts_with(&q) {
                let d = parse_date_expr(name, today)?;
                return Some((
                    d.format("%Y-%m-%d").to_string(),
                    format!("{name} \u{00b7} {}", d.format("%a, %b %-d")),
                ));
            }
        }
    }

    parse_date_expr(&q, today).map(|d| {
        (
            d.format("%Y-%m-%d").to_string(),
            d.format("%a, %b %-d").to_string(),
        )
    })
}

fn is_scheduling_preposition(word: &str) -> bool {
    word.eq_ignore_ascii_case("on")
        || word.eq_ignore_ascii_case("by")
        || word.eq_ignore_ascii_case("due")
        || word.eq_ignore_ascii_case("for")
        || word.eq_ignore_ascii_case("until")
        || word.eq_ignore_ascii_case("before")
}

fn is_weekday_context_prefix(word: &str) -> bool {
    is_scheduling_preposition(word)
        || word.eq_ignore_ascii_case("this")
        || word.eq_ignore_ascii_case("next")
        || word.eq_ignore_ascii_case("every")
}

fn is_bare_slash_md(clean: &str) -> bool {
    clean.contains('/') && clean.bytes().filter(|&b| b == b'/').count() == 1
}

fn is_short_ambiguous_weekday(clean: &str) -> bool {
    clean.eq_ignore_ascii_case("sat")
        || clean.eq_ignore_ascii_case("sun")
        || clean.eq_ignore_ascii_case("wed")
}

fn is_trailing_metadata_only(line: &str, trailing: &[(usize, usize)]) -> bool {
    trailing
        .iter()
        .all(|&(s, e)| line[s..e].starts_with('#') || line[s..e].starts_with('^'))
}

fn match_date_span_ending_at(
    line: &str,
    tokens: &[(usize, usize)],
    right: usize,
    today: NaiveDate,
) -> Option<(usize, usize, NaiveDate)> {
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
            || clean.starts_with(['/', '@', '#', '[', '^'])
            || clean.contains('\'')
            || clean.contains('\u{2019}')
        {
            continue;
        }
        if span_len == 1 && is_bare_slash_md(clean) {
            let has_prep = left > 0
                && contiguous_whitespace_only(line, &tokens[left - 1..=left])
                && is_scheduling_preposition(
                    split_trailing_punct(&line[tokens[left - 1].0..tokens[left - 1].1]).0,
                );
            if !has_prep {
                continue;
            }
        }
        if span_len == 1 && is_short_ambiguous_weekday(clean) {
            let capitalized = clean.bytes().next().is_some_and(|b| b.is_ascii_uppercase());
            let at_end = is_trailing_metadata_only(line, &tokens[right + 1..]);
            let has_prefix = left > 0
                && contiguous_whitespace_only(line, &tokens[left - 1..=left])
                && is_weekday_context_prefix(
                    split_trailing_punct(&line[tokens[left - 1].0..tokens[left - 1].1]).0,
                );
            if !capitalized && !at_end && !has_prefix {
                continue;
            }
        }
        if let Some(date) = parse_date_expr(clean, today) {
            let end = raw_start + clean.len();
            return Some((raw_start, end, date));
        }
    }
    None
}

fn match_at_time_ending_at(
    line: &str,
    tokens: &[(usize, usize)],
    right: usize,
) -> Option<(usize, usize, usize, String)> {
    // Check 3-token `at <num> <am/pm>` and 2-token `at <time>`
    for span_len in [3usize, 2] {
        if right + 1 < span_len {
            continue;
        }
        let left = right + 1 - span_len;
        if !contiguous_whitespace_only(line, &tokens[left..=right]) {
            continue;
        }
        let w0 = &line[tokens[left].0..tokens[left].1];
        if !w0.eq_ignore_ascii_case("at") {
            continue;
        }
        let raw1 = split_trailing_punct(&line[tokens[left + 1].0..tokens[left + 1].1]).0;
        let parsed = if span_len == 2 {
            parse_time_token(raw1, None)
        } else {
            let raw2 = split_trailing_punct(&line[tokens[left + 2].0..tokens[left + 2].1]).0;
            parse_time_token(raw1, Some(raw2))
        };
        if let Some(hhmm) = parsed {
            let raw_start = tokens[left].0;
            let raw_end = tokens[right].1;
            let (clean, _) = split_trailing_punct(&line[raw_start..raw_end]);
            return Some((left, raw_start, raw_start + clean.len(), hhmm));
        }
    }
    None
}

fn is_at_time_phrase(slice: &str) -> bool {
    let mut parts = slice.split_whitespace();
    let Some(w0) = parts.next() else {
        return false;
    };
    if !w0.eq_ignore_ascii_case("at") {
        return false;
    }
    let Some(t1) = parts.next() else {
        return false;
    };
    let t2 = parts.next();
    if parts.next().is_some() {
        return false;
    }
    parse_time_token(t1, t2).is_some()
}

/// Detect the rightmost Todoist-style natural-language date phrase on line 1 of a task.
/// When an ISO date link (`[[YYYY-MM-DD]]`) is already present, only tokens after the last
/// ISO date link are scanned so typing a new trailing date (e.g. `tomorrow`) reschedules it.
pub fn detect_task_date(line: &str, today: NaiveDate) -> Option<DetectedDate> {
    if line.is_empty() {
        return None;
    }

    let iso_end = last_iso_date_link_end(line);
    let prefix_end = iso_end
        .map(|end| end.max(task_body_start(line)))
        .unwrap_or_else(|| task_body_start(line));
    let tokens = collect_visible_tokens(line, prefix_end);
    if tokens.is_empty() {
        return None;
    }

    let mut fallback_time_only: Option<(usize, usize, String)> = None;

    for right in (0..tokens.len()).rev() {
        if let Some((time_left, t_start, t_end, hhmm)) =
            match_at_time_ending_at(line, &tokens, right)
        {
            if time_left > 0 && contiguous_whitespace_only(line, &tokens[time_left - 1..=time_left])
            {
                if let Some((d_start, d_end, date)) =
                    match_date_span_ending_at(line, &tokens, time_left - 1, today)
                {
                    return Some(DetectedDate {
                        start: d_start,
                        end: d_end,
                        date,
                        iso: date.format("%Y-%m-%d").to_string(),
                        short_label: format!("{} \u{00b7} {hhmm}", date.format("%b %-d")),
                        full_label: format!("{} \u{00b7} {hhmm}", date.format("%a, %b %-d")),
                    });
                }
            }
            if fallback_time_only.is_none() {
                fallback_time_only = Some((t_start, t_end, hhmm));
            }
        }

        if let Some((d_start, d_end, date)) = match_date_span_ending_at(line, &tokens, right, today)
        {
            return Some(DetectedDate {
                start: d_start,
                end: d_end,
                date,
                iso: date.format("%Y-%m-%d").to_string(),
                short_label: date.format("%b %-d").to_string(),
                full_label: date.format("%a, %b %-d").to_string(),
            });
        }
    }

    if iso_end.is_none() {
        if let Some((t_start, t_end, hhmm)) = fallback_time_only {
            return Some(DetectedDate {
                start: t_start,
                end: t_end,
                date: today,
                iso: today.format("%Y-%m-%d").to_string(),
                short_label: format!("{} \u{00b7} {hhmm}", today.format("%b %-d")),
                full_label: format!("{} \u{00b7} {hhmm}", today.format("%a, %b %-d")),
            });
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
    } else if is_at_time_phrase(&line[d.start..d.end]) {
        let mut out = String::with_capacity(line.len() + 14);
        out.push_str(&line[..d.end]);
        out.push_str(&format!(" [[{}]]", d.iso));
        out.push_str(&line[d.end..]);
        out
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
/// `every 2 weeks`, `every N days`, `every other <weekday>`, `biweekly`, `yearly`, `annually`,
/// `every year`, `daily`, `weekly`, `monthly`), ignoring code spans, URLs, and text inside `[[...]]`.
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
        let (rule, base_tokens, base_phrase, is_bare) =
            if let Some(parsed) = parse_recurrence_prefix(line, &tokens[left..]) {
                parsed
            } else {
                continue;
            };
        let mut end_tok_idx = left + base_tokens - 1;
        let (time_label, time_tokens) =
            parse_optional_time_suffix(line, &tokens[end_tok_idx + 1..]);
        end_tok_idx += time_tokens;

        if !contiguous_whitespace_only(line, &tokens[left..=end_tok_idx]) {
            continue;
        }
        if is_bare && !is_trailing_metadata_only(line, &tokens[end_tok_idx + 1..]) {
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
            RecurrenceRule::EveryNDays(n) => format!("\u{21bb} every {n}d"),
            RecurrenceRule::EveryNWeeks(n, Some(wd)) => {
                format!(
                    "\u{21bb} {n}w {wd} \u{00b7} {}",
                    first_date.format("%b %-d")
                )
            }
            RecurrenceRule::EveryNWeeks(n, None) => format!("\u{21bb} every {n}w"),
            RecurrenceRule::Yearly => "\u{21bb} yearly".to_string(),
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
        RecurrenceRule::EveryNDays(n) => anchor + Duration::days((*n).max(1) as i64),
        RecurrenceRule::EveryNWeeks(n, Some(wd)) => {
            let weeks = (*n).max(1) as i64;
            let a = anchor.weekday().num_days_from_monday() as i64;
            let t = wd.num_days_from_monday() as i64;
            let mut diff = (t - a + 7) % 7;
            if diff == 0 {
                diff = 7 * weeks;
            } else {
                diff += 7 * (weeks - 1);
            }
            anchor + Duration::days(diff)
        }
        RecurrenceRule::EveryNWeeks(n, None) => anchor + Duration::days(7 * (*n).max(1) as i64),
        RecurrenceRule::Yearly => {
            let y = anchor.year() + 1;
            let m = anchor.month();
            let day = anchor.day().min(days_in_month(y, m));
            NaiveDate::from_ymd_opt(y, m, day).unwrap_or(anchor + Duration::days(365))
        }
    }
}

/// Append ` [[YYYY-MM-DD]]` on line 1 when a recurring phrase is detected and no ISO date link exists yet.
/// If an explicit one-off date appears alongside the recurrence (e.g. `every week tomorrow`),
/// the explicit date is used for the first occurrence instead of clobbering it with `today`.
pub fn apply_detected_task_recurrence(text: &str, today: NaiveDate) -> String {
    let mut parts = text.splitn(2, '\n');
    let first = parts.next().unwrap_or("");
    let rest = parts.next();
    let updated_first = if last_iso_date_link_end(first).is_none() {
        if let Some(rec) = detect_recurrence(first, today) {
            let explicit_after = detect_task_date(&first[rec.end..], today).map(|mut d| {
                d.start += rec.end;
                d.end += rec.end;
                d
            });
            let explicit_before = if explicit_after.is_none() {
                detect_task_date(&first[..rec.start], today).filter(|d| {
                    d.end == first[..rec.start].trim_end().len()
                        && !is_at_time_phrase(&first[d.start..d.end])
                })
            } else {
                None
            };
            if let Some(d) = explicit_after.or(explicit_before) {
                apply_reschedule_span(first, &d)
            } else {
                format!(
                    "{} [[{}]]",
                    first.trim_end(),
                    rec.first_date.format("%Y-%m-%d")
                )
            }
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
        RecurrenceRule::Daily
        | RecurrenceRule::Weekly(None)
        | RecurrenceRule::Monthly
        | RecurrenceRule::EveryNDays(_)
        | RecurrenceRule::EveryNWeeks(_, None)
        | RecurrenceRule::Yearly => today,
        RecurrenceRule::Weekdays => {
            let mut d = today;
            while d.weekday().num_days_from_monday() >= 5 {
                d += Duration::days(1);
            }
            d
        }
        RecurrenceRule::Weekly(Some(wd)) | RecurrenceRule::EveryNWeeks(_, Some(wd)) => {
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
    let Some(first_of_next) = NaiveDate::from_ymd_opt(next_y, next_m, 1) else {
        return 30;
    };
    (first_of_next - Duration::days(1)).day()
}

fn parse_recurrence_prefix(
    line: &str,
    tokens: &[(usize, usize)],
) -> Option<(RecurrenceRule, usize, String, bool)> {
    let t0 = split_trailing_punct(&line[tokens[0].0..tokens[0].1]).0;
    if t0.starts_with(['/', '@', '#', '[', '^']) {
        return None;
    }

    if t0.eq_ignore_ascii_case("every") {
        if tokens.len() >= 3 && contiguous_whitespace_only(line, &tokens[..3]) {
            let t1 = split_trailing_punct(&line[tokens[1].0..tokens[1].1]).0;
            let t2 = split_trailing_punct(&line[tokens[2].0..tokens[2].1]).0;
            if t1.eq_ignore_ascii_case("other") {
                if t2.eq_ignore_ascii_case("day") {
                    return Some((
                        RecurrenceRule::EveryNDays(2),
                        3,
                        "every 2 days".into(),
                        false,
                    ));
                }
                if t2.eq_ignore_ascii_case("week") {
                    return Some((
                        RecurrenceRule::EveryNWeeks(2, None),
                        3,
                        "every 2 weeks".into(),
                        false,
                    ));
                }
                if let Some(wd) = parse_weekday_name(t2) {
                    return Some((
                        RecurrenceRule::EveryNWeeks(2, Some(wd)),
                        3,
                        format!("every other {}", full_weekday_name(wd)),
                        false,
                    ));
                }
            }
            if let Some(n) = parse_small_number_word(t1).filter(|&n| (1..=3650).contains(&n)) {
                let n = n as u32;
                if t2.eq_ignore_ascii_case("day") || t2.eq_ignore_ascii_case("days") {
                    if n == 1 {
                        return Some((RecurrenceRule::Daily, 3, "every day".into(), false));
                    }
                    return Some((
                        RecurrenceRule::EveryNDays(n),
                        3,
                        format!("every {n} days"),
                        false,
                    ));
                }
                if t2.eq_ignore_ascii_case("week") || t2.eq_ignore_ascii_case("weeks") {
                    if n == 1 {
                        return Some((RecurrenceRule::Weekly(None), 3, "every week".into(), false));
                    }
                    return Some((
                        RecurrenceRule::EveryNWeeks(n, None),
                        3,
                        format!("every {n} weeks"),
                        false,
                    ));
                }
                if (t2.eq_ignore_ascii_case("month") || t2.eq_ignore_ascii_case("months")) && n == 1
                {
                    return Some((RecurrenceRule::Monthly, 3, "every month".into(), false));
                }
                if (t2.eq_ignore_ascii_case("year") || t2.eq_ignore_ascii_case("years")) && n == 1 {
                    return Some((RecurrenceRule::Yearly, 3, "every year".into(), false));
                }
            }
        }

        if tokens.len() >= 2 && contiguous_whitespace_only(line, &tokens[..2]) {
            let t1 = split_trailing_punct(&line[tokens[1].0..tokens[1].1]).0;
            if t1.eq_ignore_ascii_case("day") || t1.eq_ignore_ascii_case("daily") {
                return Some((RecurrenceRule::Daily, 2, "every day".into(), false));
            }
            if t1.eq_ignore_ascii_case("weekday") || t1.eq_ignore_ascii_case("weekdays") {
                return Some((RecurrenceRule::Weekdays, 2, "every weekday".into(), false));
            }
            if t1.eq_ignore_ascii_case("week") {
                return Some((RecurrenceRule::Weekly(None), 2, "every week".into(), false));
            }
            if t1.eq_ignore_ascii_case("month") {
                return Some((RecurrenceRule::Monthly, 2, "every month".into(), false));
            }
            if t1.eq_ignore_ascii_case("year") {
                return Some((RecurrenceRule::Yearly, 2, "every year".into(), false));
            }
            if let Some(wd) = parse_weekday_name(t1) {
                return Some((
                    RecurrenceRule::Weekly(Some(wd)),
                    2,
                    format!("every {}", full_weekday_name(wd)),
                    false,
                ));
            }
        }
        return None;
    }

    if t0.eq_ignore_ascii_case("daily") {
        Some((RecurrenceRule::Daily, 1, "every day".into(), true))
    } else if t0.eq_ignore_ascii_case("weekdays") {
        Some((RecurrenceRule::Weekdays, 1, "every weekday".into(), true))
    } else if t0.eq_ignore_ascii_case("weekly") {
        Some((RecurrenceRule::Weekly(None), 1, "every week".into(), true))
    } else if t0.eq_ignore_ascii_case("biweekly") {
        Some((
            RecurrenceRule::EveryNWeeks(2, None),
            1,
            "every 2 weeks".into(),
            true,
        ))
    } else if t0.eq_ignore_ascii_case("monthly") {
        Some((RecurrenceRule::Monthly, 1, "every month".into(), true))
    } else if t0.eq_ignore_ascii_case("yearly") || t0.eq_ignore_ascii_case("annually") {
        Some((RecurrenceRule::Yearly, 1, "every year".into(), true))
    } else {
        None
    }
}

fn parse_optional_time_suffix(line: &str, rest: &[(usize, usize)]) -> (Option<String>, usize) {
    if rest.len() < 2 || !contiguous_whitespace_only(line, &rest[..2]) {
        return (None, 0);
    }
    let w0 = &line[rest[0].0..rest[0].1];
    if !w0.eq_ignore_ascii_case("at") {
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

pub(crate) fn parse_time_token(tok: &str, ampm_tok: Option<&str>) -> Option<String> {
    let trimmed = split_trailing_punct(tok.trim()).0;
    let bytes = trimmed.as_bytes();
    let (core, inline_ampm) =
        if bytes.len() >= 2 && bytes[bytes.len() - 2..].eq_ignore_ascii_case(b"am") {
            (&trimmed[..trimmed.len() - 2], Some(false))
        } else if bytes.len() >= 2 && bytes[bytes.len() - 2..].eq_ignore_ascii_case(b"pm") {
            (&trimmed[..trimmed.len() - 2], Some(true))
        } else {
            (trimmed, None)
        };
    let sep_ampm = ampm_tok.and_then(|a| {
        let clean = split_trailing_punct(a.trim()).0;
        if clean.eq_ignore_ascii_case("am") {
            Some(false)
        } else if clean.eq_ignore_ascii_case("pm") {
            Some(true)
        } else {
            None
        }
    });
    if ampm_tok.is_some() && (inline_ampm.is_some() || sep_ampm.is_none()) {
        return None;
    }
    let ampm = inline_ampm.or(sep_ampm);
    let (h_str, m_str) = match core.split_once(':') {
        Some((h, m)) => (h, m),
        None => {
            // Bare numbers without `am`/`pm` (like `at 9`) require an explicit `HH:MM` colon.
            ampm?;
            (core, "00")
        }
    };
    if h_str.is_empty()
        || !h_str.bytes().all(|b| b.is_ascii_digit())
        || m_str.len() != 2
        || !m_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mut hour: u32 = h_str.parse().ok()?;
    let min: u32 = m_str.parse().ok()?;
    if min >= 60 {
        return None;
    }
    match ampm {
        Some(false) => {
            if hour == 0 || hour > 12 {
                return None;
            }
            if hour == 12 {
                hour = 0;
            }
        }
        Some(true) => {
            if hour == 0 || hour > 12 {
                return None;
            }
            if hour < 12 {
                hour += 12;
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

fn parse_weekday_name(w: &str) -> Option<Weekday> {
    if w.eq_ignore_ascii_case("mon") || w.eq_ignore_ascii_case("monday") {
        Some(Weekday::Mon)
    } else if w.eq_ignore_ascii_case("tue")
        || w.eq_ignore_ascii_case("tues")
        || w.eq_ignore_ascii_case("tuesday")
    {
        Some(Weekday::Tue)
    } else if w.eq_ignore_ascii_case("wed") || w.eq_ignore_ascii_case("wednesday") {
        Some(Weekday::Wed)
    } else if w.eq_ignore_ascii_case("thu")
        || w.eq_ignore_ascii_case("thur")
        || w.eq_ignore_ascii_case("thurs")
        || w.eq_ignore_ascii_case("thursday")
    {
        Some(Weekday::Thu)
    } else if w.eq_ignore_ascii_case("fri") || w.eq_ignore_ascii_case("friday") {
        Some(Weekday::Fri)
    } else if w.eq_ignore_ascii_case("sat") || w.eq_ignore_ascii_case("saturday") {
        Some(Weekday::Sat)
    } else if w.eq_ignore_ascii_case("sun") || w.eq_ignore_ascii_case("sunday") {
        Some(Weekday::Sun)
    } else {
        None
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
        let text =
            "Follow up [[tomorrow]] and `[[tomorrow]]` plus [[+2d|Sunday]]\n```\n[[tomorrow]]\n```";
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
        assert_eq!(
            rec.first_date,
            NaiveDate::from_ymd_opt(2026, 12, 7).unwrap()
        );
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

    #[test]
    fn eliminates_false_positives_for_bare_recurrence_slash_dates_weekdays_ordinals_and_years() {
        let today = anchor(); // 2026-12-04 (Fri)

        // Bare daily/weekly/monthly mid-noun-phrase must NOT trigger recurrence
        assert!(detect_recurrence("[] Prepare weekly report", today).is_none());
        assert!(detect_recurrence("[] Read daily standup notes", today).is_none());
        assert!(detect_recurrence("[] Review monthly invoice", today).is_none());
        assert!(detect_recurrence("[] File yearly tax summary", today).is_none());

        // Bare recurrence at end or followed only by time / #tag / [[date]] / ^ref DOES match
        assert_eq!(
            detect_recurrence("[] Standup daily at 9am #ops ^a1b2c3d4e5f60718", today)
                .map(|r| r.rule),
            Some(RecurrenceRule::Daily)
        );
        assert_eq!(
            detect_recurrence("[] Sync weekly [[2026-12-10]]", today).map(|r| r.rule),
            Some(RecurrenceRule::Weekly(None))
        );

        // Bare M/D requires scheduling preposition unless year is provided
        assert!(detect_task_date("[] Fix 3/4 of the bugs", today).is_none());
        assert!(detect_task_date("[] Read section 10/12", today).is_none());
        assert!(detect_task_date("[] Check 1/1 ratio", today).is_none());
        assert_eq!(
            detect_task_date("[] Ship on 3/4", today).map(|d| d.iso),
            Some("2027-03-04".into())
        );
        assert_eq!(
            detect_task_date("[] Report due 10/12", today).map(|d| d.iso),
            Some("2027-10-12".into())
        );
        assert_eq!(
            detect_task_date("[] Release 3/4/2027", today).map(|d| d.iso),
            Some("2027-03-04".into())
        );
        assert_eq!(
            detect_task_date("[] Release 12/10/26", today).map(|d| d.iso),
            Some("2026-12-10".into())
        );

        // Lowercase sat/sun/wed mid-prose stay literal
        assert!(detect_task_date("[] why job sat in queue", today).is_none());
        assert!(detect_task_date("[] fix sun glare on monitor", today).is_none());
        assert!(detect_task_date("[] we wed the two designs", today).is_none());
        // Capitalized, at end, or preceded by scheduling preposition DO match
        assert_eq!(
            detect_task_date("[] Meet Sat for brunch", today).map(|d| d.iso),
            Some("2026-12-05".into())
        );
        assert_eq!(
            detect_task_date("[] Meet on sun for coffee", today).map(|d| d.iso),
            Some("2026-12-06".into())
        );
        assert_eq!(
            detect_task_date("[] Review wed", today).map(|d| d.iso),
            Some("2026-12-09".into())
        );

        // Ordinal suffix strips at most once and years must be 1900..=2199
        assert_eq!(
            parse_date_expr("Dec 10th", today),
            NaiveDate::from_ymd_opt(2026, 12, 10)
        );
        assert!(parse_date_expr("Dec 10thndst", today).is_none());
        assert!(parse_date_expr("Dec 10 42", today).is_none());
        assert!(parse_date_expr("Dec 10 2250", today).is_none());
        assert!(parse_date_expr("3/4/1800", today).is_none());
    }

    #[test]
    fn supports_natural_phrases_times_richer_recurrence_and_no_date_clobbering() {
        let friday = anchor(); // 2026-12-04

        // One-off time support
        assert_eq!(
            apply_task_scheduling("[] Call Bob tomorrow at 3pm", friday),
            "[] Call Bob [[2026-12-05]] at 3pm"
        );
        assert_eq!(
            apply_task_scheduling("[] Standup Friday at 9:30am", friday),
            "[] Standup [[2026-12-11]] at 9:30am"
        );
        assert_eq!(
            apply_task_scheduling("[] Call Bob at 3pm", friday),
            "[] Call Bob at 3pm [[2026-12-04]]"
        );
        assert!(detect_task_date("[] Call Bob [[2026-12-05]] at 3pm", friday).is_none());

        // Boundaries, offsets, and spelled-out numbers
        assert_eq!(parse_date_expr("eod", friday), Some(friday));
        assert_eq!(parse_date_expr("end of day", friday), Some(friday));
        assert_eq!(parse_date_expr("tonight", friday), Some(friday));
        assert_eq!(parse_date_expr("this evening", friday), Some(friday));
        assert_eq!(
            parse_date_expr("eom", friday),
            NaiveDate::from_ymd_opt(2026, 12, 31)
        );
        assert_eq!(
            parse_date_expr("end of month", NaiveDate::from_ymd_opt(2026, 2, 3).unwrap()),
            NaiveDate::from_ymd_opt(2026, 2, 28)
        );
        assert_eq!(
            parse_date_expr("eoy", friday),
            NaiveDate::from_ymd_opt(2026, 12, 31)
        );
        assert_eq!(
            parse_date_expr("next year", friday),
            NaiveDate::from_ymd_opt(2027, 1, 1)
        );
        assert_eq!(
            parse_date_expr("+2m", friday),
            NaiveDate::from_ymd_opt(2027, 2, 4)
        );
        assert_eq!(
            parse_date_expr("-1m", friday),
            NaiveDate::from_ymd_opt(2026, 11, 4)
        );
        assert_eq!(
            parse_date_expr("in two days", friday),
            NaiveDate::from_ymd_opt(2026, 12, 6)
        );
        assert_eq!(
            parse_date_expr("in three weeks", friday),
            NaiveDate::from_ymd_opt(2026, 12, 25)
        );

        // Multi-unit and interval recurrence
        let bi = detect_recurrence("[] Payroll biweekly", friday).unwrap();
        assert_eq!(bi.rule, RecurrenceRule::EveryNWeeks(2, None));
        assert_eq!(
            next_recurrence_date(&bi.rule, friday, friday),
            NaiveDate::from_ymd_opt(2026, 12, 18).unwrap()
        );

        let e3d = detect_recurrence("[] Water plants every 3 days", friday).unwrap();
        assert_eq!(e3d.rule, RecurrenceRule::EveryNDays(3));
        assert_eq!(
            next_recurrence_date(&e3d.rule, friday, friday),
            NaiveDate::from_ymd_opt(2026, 12, 7).unwrap()
        );

        let alt_mon = detect_recurrence("[] 1:1 every other Monday", friday).unwrap();
        assert_eq!(
            alt_mon.rule,
            RecurrenceRule::EveryNWeeks(2, Some(Weekday::Mon))
        );
        assert_eq!(
            alt_mon.first_date,
            NaiveDate::from_ymd_opt(2026, 12, 7).unwrap()
        );
        assert_eq!(
            next_recurrence_date(&alt_mon.rule, alt_mon.first_date, friday),
            NaiveDate::from_ymd_opt(2026, 12, 21).unwrap()
        );

        let yr = detect_recurrence("[] Renew domain annually", friday).unwrap();
        assert_eq!(yr.rule, RecurrenceRule::Yearly);
        let leap = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        assert_eq!(
            next_recurrence_date(&yr.rule, leap, leap),
            NaiveDate::from_ymd_opt(2025, 2, 28).unwrap()
        );

        // Explicit date alongside recurrence overrides first occurrence
        assert_eq!(
            apply_task_scheduling("[] Weekly sync tomorrow", friday),
            "[] Weekly sync [[2026-12-05]]"
        );
        assert_eq!(
            apply_task_scheduling("[] Sync every week tomorrow", friday),
            "[] Sync every week [[2026-12-05]]"
        );

        // Column 0 + multi-word inline expansion + suggestions
        assert_eq!(
            expand_natural_date_links(
                "@tomorrow call\n/tomorrow check\n/day end of work week ship\n@next monday sync",
                friday
            ),
            "[[2026-12-05]] call\n[[2026-12-05]] check\n[[2026-12-04]] ship\n[[2026-12-07]] sync"
        );
        assert_eq!(
            suggest_date_for_query("mon", friday).map(|(iso, _)| iso),
            Some("2026-12-07".into())
        );
        assert_eq!(
            suggest_date_for_query("next week", friday).map(|(iso, _)| iso),
            Some("2026-12-07".into())
        );
        assert_eq!(
            suggest_date_for_query("eod", friday).map(|(iso, _)| iso),
            Some("2026-12-04".into())
        );
        assert_eq!(
            suggest_date_for_query("eow", friday).map(|(iso, _)| iso),
            Some("2026-12-04".into())
        );
        assert_eq!(
            suggest_date_for_query("eom", friday).map(|(iso, _)| iso),
            Some("2026-12-31".into())
        );
    }
}
