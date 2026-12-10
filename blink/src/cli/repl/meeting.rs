use std::io::{self, Write};
use std::path::Path;

use blink_core::{ReadPort, ReadRequest};
use chrono::Local;

use crate::adapters::graph::{NodeKind, NodeView};
use crate::adapters::meeting::{self, MeetingSection};
use crate::engine::Blink;

use super::super::composer::MEET_SLASH_COMMANDS;
use super::state::{MeetingZoomContext, NavLocation, ReplFocus, ReplState};

pub(super) fn pop_meeting_focus(state: &mut ReplState) {
    if let ReplFocus::Zoom {
        meeting: Some(m), ..
    } = &state.focus
    {
        let pops = m.nested_depth + 1;
        let mut prev = ReplFocus::Today;
        for _ in 0..pops {
            prev = state.zoom_stack.pop().unwrap_or(ReplFocus::Today);
        }
        state.focus = prev;
    }
}

pub(super) fn print_meeting_banner<W: Write>(
    writer: &mut W,
    title: &str,
    section: MeetingSection,
    date_label: &str,
    time_label: Option<&str>,
    prep_items: &[String],
    use_color: bool,
) -> io::Result<()> {
    let when = match time_label {
        Some(t) => format!("{date_label} \u{00b7} {t}"),
        None => date_label.to_string(),
    };
    writeln!(
        writer,
        "session: {title} \u{00b7} {} ({when}) \u{00b7} esc or /end to exit",
        section.label()
    )?;
    if !prep_items.is_empty() {
        let (dim, reset) = if use_color {
            ("\x1b[2m", "\x1b[0m")
        } else {
            ("", "")
        };
        writeln!(writer, "  {dim}Prep:{reset}")?;
        for item in prep_items {
            writeln!(writer, "    {dim}{item}{reset}")?;
        }
    }
    Ok(())
}

pub(super) fn open_existing_meeting_at<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    path: &Path,
    meeting_line: u32,
    section: MeetingSection,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(rec) = meeting::inspect_meeting_at(eng.substrate(), path, meeting_line)? else {
        writeln!(writer, "meeting no longer exists")?;
        return Ok(());
    };
    let section_line = eng.ensure_meeting_section(path, meeting_line, section)?;
    pop_meeting_focus(state);
    state.push_nav_before(&NavLocation::Zoom {
        path: path.to_path_buf(),
        parent_line: section_line,
    });

    let today = Local::now().date_naive();
    let date_label = meeting::format_relative_date_time(rec.date, today, None);
    state.zoom_stack.push(state.focus.clone());
    state.focus = ReplFocus::Zoom {
        date_label: rec.date.format("%Y-%m-%d").to_string(),
        path: rec.path.clone(),
        parent_line: section_line,
        parent_preview: format!("{} \u{00b7} {}", rec.display_title, section.label()),
        meeting: Some(MeetingZoomContext {
            title: rec.display_title.clone(),
            path: rec.path.clone(),
            date: rec.date,
            meeting_line: rec.meeting_line,
            section,
            date_label: date_label.clone(),
            time_label: rec.scheduled_time.clone(),
            nested_depth: 0,
            created_in_session: false,
        }),
    };
    print_meeting_banner(
        writer,
        &rec.display_title,
        section,
        &date_label,
        rec.scheduled_time.as_deref(),
        &rec.prep_items,
        use_color,
    )?;
    Ok(())
}

pub(super) fn open_or_create_meeting<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    arg_opt: Option<&str>,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let today = Local::now().date_naive();
    let raw = arg_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Session");

    if raw.chars().all(|c| c.is_ascii_digit()) {
        let docid = state.resolve_target(raw);
        if let Ok(read) = eng.substrate().read(&ReadRequest::docid(&docid, 0)) {
            if let Some(rec) =
                meeting::inspect_meeting_at(eng.substrate(), &read.path, read.line_start)?
            {
                let sec = if rec.date > today {
                    MeetingSection::Prep
                } else {
                    MeetingSection::Notes
                };
                return open_existing_meeting_at(
                    writer,
                    state,
                    eng,
                    &rec.path,
                    rec.meeting_line,
                    sec,
                    use_color,
                );
            }
        }
    }

    let spec = meeting::parse_meeting_spec(raw, today);
    let target_date = spec.date.unwrap_or(match &state.focus {
        ReplFocus::Day { date, .. } => *date,
        _ => today,
    });
    let desired_section = if spec.force_prep || target_date > today {
        MeetingSection::Prep
    } else {
        MeetingSection::Notes
    };

    if let Some(rec) = meeting::find_meeting_on_date(eng.substrate(), target_date, &spec.title)? {
        return open_existing_meeting_at(
            writer,
            state,
            eng,
            &rec.path,
            rec.meeting_line,
            desired_section,
            use_color,
        );
    }

    if spec.date.is_none() && target_date == today {
        if let Some(rec) = meeting::find_next_upcoming_meeting(eng.substrate(), today, &spec.title)?
        {
            let sec = if spec.force_prep || rec.date > today {
                MeetingSection::Prep
            } else {
                MeetingSection::Notes
            };
            return open_existing_meeting_at(
                writer,
                state,
                eng,
                &rec.path,
                rec.meeting_line,
                sec,
                use_color,
            );
        }
    }

    let time_opt = spec.time.clone().or_else(|| {
        if desired_section == MeetingSection::Notes && target_date == today {
            Some(Local::now().format("%H:%M").to_string())
        } else {
            None
        }
    });
    let header = meeting::format_meeting_header(&spec.formatted_title, time_opt.as_deref());
    let payload = format!("{header}\n  - {}", desired_section.as_heading());
    let note = eng.capture_raw_for_date(target_date, &payload)?;
    let meeting_line = note.line_start;
    let section_line = note.line_start + 1;

    pop_meeting_focus(state);
    state.push_nav_before(&NavLocation::Zoom {
        path: note.filepath.clone(),
        parent_line: section_line,
    });
    let date_label = meeting::format_relative_date_time(target_date, today, None);
    state.zoom_stack.push(state.focus.clone());
    state.focus = ReplFocus::Zoom {
        date_label: target_date.format("%Y-%m-%d").to_string(),
        path: note.filepath.clone(),
        parent_line: section_line,
        parent_preview: format!(
            "{} \u{00b7} {}",
            spec.display_title,
            desired_section.label()
        ),
        meeting: Some(MeetingZoomContext {
            title: spec.display_title.clone(),
            path: note.filepath,
            date: target_date,
            meeting_line,
            section: desired_section,
            date_label: date_label.clone(),
            time_label: time_opt.clone(),
            nested_depth: 0,
            created_in_session: true,
        }),
    };
    print_meeting_banner(
        writer,
        &spec.display_title,
        desired_section,
        &date_label,
        time_opt.as_deref(),
        &[],
        use_color,
    )?;
    Ok(())
}

pub(super) fn switch_meeting_section<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    target_section: MeetingSection,
    use_color: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let ReplFocus::Zoom {
        meeting: Some(ctx), ..
    } = state.focus.clone()
    else {
        writeln!(writer, "not inside a meeting")?;
        return Ok(());
    };
    if ctx.section == target_section && ctx.nested_depth == 0 {
        writeln!(writer, "already in {} section", target_section.label())?;
        return Ok(());
    }
    let section_line = eng.ensure_meeting_section(&ctx.path, ctx.meeting_line, target_section)?;
    let prep_items = meeting::inspect_meeting_at(eng.substrate(), &ctx.path, ctx.meeting_line)?
        .map(|r| r.prep_items)
        .unwrap_or_default();

    for _ in 0..ctx.nested_depth {
        state.zoom_stack.pop();
    }
    let mut updated_ctx = ctx.clone();
    updated_ctx.section = target_section;
    updated_ctx.nested_depth = 0;
    state.focus = ReplFocus::Zoom {
        date_label: ctx.date.format("%Y-%m-%d").to_string(),
        path: ctx.path,
        parent_line: section_line,
        parent_preview: format!("{} \u{00b7} {}", ctx.title, target_section.label()),
        meeting: Some(updated_ctx),
    };
    let show_prep = if target_section == MeetingSection::Notes {
        prep_items.as_slice()
    } else {
        &[]
    };
    print_meeting_banner(
        writer,
        &ctx.title,
        target_section,
        &ctx.date_label,
        ctx.time_label.as_deref(),
        show_prep,
        use_color,
    )?;
    Ok(())
}

pub(super) fn render_node_view<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    view: &NodeView,
    use_color: bool,
) -> io::Result<()> {
    let (dim, bold, cyan, reset) = if use_color {
        ("\x1b[2m", "\x1b[1m", "\x1b[36m", "\x1b[0m")
    } else {
        ("", "", "", "")
    };

    let badge = match view.node.kind {
        NodeKind::Zettel => "\u{25c6}",
        _ => "\u{25cb}",
    };
    let path_hint = view
        .node
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("page");

    writeln!(
        writer,
        "  {cyan}{badge}{reset} {bold}{}{reset}  {dim}{path_hint}{reset}",
        view.node.title
    )?;
    if !view.node.aliases.is_empty() {
        writeln!(
            writer,
            "  {dim}aka: {}{reset}",
            view.node.aliases.join(", ")
        )?;
    }
    if let Some(body) = &view.body {
        let lines: Vec<&str> = body.lines().collect();
        for line in lines.iter().take(12) {
            writeln!(writer, "  {line}")?;
        }
        if lines.len() > 12 {
            writeln!(
                writer,
                "  \u{2026} (+{} more lines \u{00b7} /edit to open)",
                lines.len() - 12
            )?;
        }
    }

    state.last_docids = view
        .linked
        .iter()
        .map(|hit| hit.source_docid.clone())
        .collect();
    writeln!(
        writer,
        "  {bold}Linked References ({}){reset}",
        view.linked.len()
    )?;
    if view.linked.is_empty() {
        writeln!(writer, "  {dim}(none){reset}")?;
    } else {
        for (idx, hit) in view.linked.iter().enumerate() {
            writeln!(
                writer,
                "  [{}] {dim}{}{reset}  {}  {dim}#{}{reset}",
                idx + 1,
                hit.source_label,
                hit.line_text,
                hit.source_docid
            )?;
            if !hit.parent_text.is_empty() {
                writeln!(
                    writer,
                    "    {dim}\u{21b3} under: {}{reset}",
                    hit.parent_text
                )?;
            }
            for child in &hit.child_lines {
                writeln!(writer, "      {dim}{child}{reset}")?;
            }
        }
    }

    state.current_node_title = Some(view.node.title.clone());
    state.last_unlinked = view.unlinked.clone();

    if !view.unlinked.is_empty() {
        writeln!(
            writer,
            "  {bold}Unlinked References ({}){reset}",
            view.unlinked.len()
        )?;
        for (idx, u) in view.unlinked.iter().enumerate() {
            writeln!(
                writer,
                "  [u{}] {dim}{}{reset}  {}",
                idx + 1,
                u.source_label,
                u.line_text
            )?;
        }
        writeln!(
            writer,
            "  {dim}/connect u1 to link [[{}]]{reset}",
            view.node.title
        )?;
    }

    Ok(())
}

pub(super) fn write_meeting_help<W: Write>(writer: &mut W, use_color: bool) -> io::Result<()> {
    let (dim, bold, reset) = if use_color {
        ("\x1b[2m", "\x1b[1m", "\x1b[0m")
    } else {
        ("", "", "")
    };
    writeln!(writer, "{bold}meeting{reset}")?;
    for spec in MEET_SLASH_COMMANDS {
        let left = if spec.usage.is_empty() {
            spec.name.to_string()
        } else {
            format!("{} {}", spec.name, spec.usage)
        };
        writeln!(writer, "  {left}  {dim}{}{reset}", spec.description)?;
    }
    Ok(())
}
