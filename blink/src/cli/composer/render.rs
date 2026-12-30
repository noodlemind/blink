use std::env;
use std::io::{self, Write};

use crate::adapters::dates;
use crate::adapters::graph::NodeKind;
use crate::adapters::meeting::MeetingSection;

use super::scope;
use super::{
    is_task_prefix, menu_window, ComposerMode, ComposerState, LinkPickerKind, SearchItemKind,
    MAX_MENU_ITEMS,
};

#[derive(Clone, Copy)]
struct AnsiPalette {
    dim: &'static str,
    bold: &'static str,
    cyan: &'static str,
    green: &'static str,
    yellow: &'static str,
    rev: &'static str,
    reset: &'static str,
}

impl AnsiPalette {
    fn for_color(use_color: bool) -> Self {
        if use_color {
            Self {
                dim: "\x1b[2m",
                bold: "\x1b[1m",
                cyan: "\x1b[36m",
                green: "\x1b[32m",
                yellow: "\x1b[33m",
                rev: "\x1b[7m",
                reset: "\x1b[0m",
            }
        } else {
            Self {
                dim: "",
                bold: "",
                cyan: "",
                green: "",
                yellow: "",
                rev: "",
                reset: "",
            }
        }
    }
}

pub struct FrameRenderer {
    use_color: bool,
    emit_osc133: bool,
    first_render: bool,
    pub(super) rendered_rows: usize,
    pub(super) cursor_row_from_top: usize,
}

/// The composer drawn as text, before it is placed on a terminal.
pub struct ComposedFrame {
    pub body: String,
    pub total_rows: usize,
    /// First row below the status line, where menus and panels start.
    pub menu_row: usize,
    pub cursor_row: usize,
    pub cursor_col: usize,
    /// Columns it was composed for. Row numbers count lines wrapped at this width.
    pub width: usize,
    /// True for panels such as `/tasks`, which take the place of the current view.
    pub menu_fills_view: bool,
}

impl Default for FrameRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameRenderer {
    pub fn new() -> Self {
        Self {
            use_color: env::var_os("NO_COLOR").is_none(),
            emit_osc133: true,
            first_render: true,
            rendered_rows: 0,
            cursor_row_from_top: 0,
        }
    }

    pub fn with_color(use_color: bool) -> Self {
        Self {
            use_color,
            emit_osc133: false,
            first_render: false,
            rendered_rows: 0,
            cursor_row_from_top: 0,
        }
    }

    pub fn clear<W: Write>(&mut self, writer: &mut W) -> io::Result<()> {
        if self.rendered_rows == 0 {
            return Ok(());
        }
        if self.cursor_row_from_top > 0 {
            write!(writer, "\x1b[{}A", self.cursor_row_from_top)?;
        }
        write!(writer, "\r\x1b[J")?;
        writer.flush()?;
        self.rendered_rows = 0;
        self.cursor_row_from_top = 0;
        Ok(())
    }

    pub fn render<W: Write>(
        &mut self,
        writer: &mut W,
        state: &ComposerState,
        cols: usize,
    ) -> io::Result<()> {
        self.render_with_height(writer, state, cols, 24)
    }

    pub fn render_with_height<W: Write>(
        &mut self,
        writer: &mut W,
        state: &ComposerState,
        cols: usize,
        term_rows: usize,
    ) -> io::Result<()> {
        let composed = self.compose(state, cols, term_rows);
        let mut frame = String::with_capacity(composed.body.len() + 64);
        frame.push_str("\x1b[?2026h");

        if self.rendered_rows > 0 {
            if self.cursor_row_from_top > 0 {
                frame.push_str(&format!("\x1b[{}A", self.cursor_row_from_top));
            }
            frame.push('\r');
        } else {
            if self.first_render {
                frame.push('\n');
                self.first_render = false;
            }
            if self.emit_osc133 {
                frame.push_str("\x1b]133;A\x07");
            }
        }
        frame.push_str(&composed.body);

        let bottom_row = if self.rendered_rows > composed.total_rows {
            frame.push_str("\n\x1b[J");
            composed.total_rows
        } else {
            composed.total_rows - 1
        };
        let rows_up = bottom_row.saturating_sub(composed.cursor_row);
        if rows_up > 0 {
            frame.push_str(&format!("\x1b[{rows_up}A"));
        }
        frame.push('\r');
        if composed.cursor_col > 0 {
            frame.push_str(&format!("\x1b[{}C", composed.cursor_col));
        }
        frame.push_str("\x1b[?2026l");

        writer.write_all(frame.as_bytes())?;
        writer.flush()?;

        self.rendered_rows = composed.total_rows;
        self.cursor_row_from_top = composed.cursor_row;
        Ok(())
    }

    pub fn compose(&self, state: &ComposerState, cols: usize, term_rows: usize) -> ComposedFrame {
        let width = if state.scope.is_some() || state.full_screen {
            cols.max(12)
        } else {
            cols.max(32)
        };
        let mut frame = String::with_capacity(768);
        let palette = AnsiPalette::for_color(self.use_color);
        let AnsiPalette {
            dim,
            bold,
            cyan,
            green,
            yellow,
            rev,
            reset,
        } = palette;

        let explicit_search = state.is_explicit_search();
        let trimmed = state.buffer.trim_start();
        let is_task = !explicit_search && is_task_prefix(trimmed);
        let is_force_capture = !explicit_search && trimmed.starts_with("++");
        let is_cmd = !explicit_search && trimmed.starts_with('/') && !trimmed.starts_with("//");
        let done_open = !explicit_search && !state.menu_dismissed && !state.done_items.is_empty();
        let meet_open =
            !explicit_search && !done_open && !state.menu_dismissed && !state.meet_items.is_empty();
        let picker_open = !explicit_search
            && !done_open
            && !meet_open
            && !state.menu_dismissed
            && state.picker_kind.is_some()
            && !state.wiki_items.is_empty();
        let slash_commands = if !explicit_search && !done_open && !meet_open && !picker_open {
            state.filtered_commands()
        } else {
            Vec::new()
        };
        let slash_open = !slash_commands.is_empty();
        let defer_date = if state.is_deferring() {
            let today = chrono::Local::now().date_naive();
            dates::parse_date_expr(&state.buffer, today)
        } else {
            None
        };
        let matches_visible = !done_open
            && !meet_open
            && !picker_open
            && !slash_open
            && !state.live_matches.is_empty()
            && !state.menu_dismissed;
        let scope = state.scope.as_ref().filter(|_| !state.is_inline_editing());

        let glyph_color = if state.is_inline_editing() || state.is_deferring() {
            yellow
        } else if is_task || is_force_capture {
            green
        } else if matches!(
            state.mode,
            ComposerMode::Zoom { .. } | ComposerMode::Meeting { .. }
        ) {
            yellow
        } else {
            cyan
        };

        let rule: String = "\u{2500}".repeat(width);
        // Row 0: top hairline
        frame.push_str(dim);
        frame.push_str(&rule);
        frame.push_str(reset);
        frame.push('\n');

        let prompt_glyph = if state.is_inline_editing() {
            "  editing \u{203a} ".to_string()
        } else if state.is_deferring() {
            "  defer \u{203a} ".to_string()
        } else if explicit_search {
            "  ? ".to_string()
        } else if let ComposerMode::Meeting { indent_level, .. } = &state.mode {
            let indent = "  ".repeat(*indent_level);
            format!("  {indent}\u{1f4dd} \u{203a} ")
        } else if let Some(scope) = scope {
            let name = scope.kind().label();
            format!("  {name} › ")
        } else {
            "  \u{203a} ".to_string()
        };
        let prompt_cols = display_width(&prompt_glyph);
        let cont_spaces = " ".repeat(prompt_cols);

        let right_tag = if state.is_inline_editing() {
            if let Some(r) = &state.task_recurrence {
                format!("edit \u{00b7} {}", r.short_label)
            } else if let Some(d) = &state.task_date {
                format!("edit \u{00b7} {}", d.short_label)
            } else {
                "edit".to_string()
            }
        } else if state.is_deferring() {
            defer_date
                .map(|d| d.format("%b %-d").to_string())
                .unwrap_or_else(|| "defer".to_string())
        } else if let Some(r) = &state.task_recurrence {
            format!("task \u{00b7} {}", r.short_label)
        } else if let Some(d) = &state.task_date {
            if state.is_task_date_context() {
                format!("task \u{00b7} {}", d.short_label)
            } else {
                format!("date \u{00b7} {}", d.short_label)
            }
        } else if done_open {
            "done".to_string()
        } else if meet_open {
            "meet".to_string()
        } else if picker_open && state.picker_kind == Some(LinkPickerKind::Page) {
            "page".to_string()
        } else if is_task {
            "task".to_string()
        } else if is_force_capture {
            "capture".to_string()
        } else if is_cmd {
            "cmd".to_string()
        } else if let Some(scope) = scope {
            if let Some(index) = scope.selected {
                format!("{}/{}", index + 1, scope.filtered_indices.len())
            } else {
                scope.submit_hint(&state.buffer).to_string()
            }
        } else if matches_visible {
            let n = state.live_matches.len();
            if n == 1 {
                "1 match".to_string()
            } else {
                format!("{n} matches")
            }
        } else {
            match &state.mode {
                ComposerMode::Zoom { .. } => "zoom".to_string(),
                ComposerMode::Node { .. } => "node".to_string(),
                ComposerMode::Meeting { section, .. } => section.label().to_string(),
                ComposerMode::Day { .. } => "day".to_string(),
                ComposerMode::Today { .. } => String::new(),
                ComposerMode::Scope { .. } => String::new(),
            }
        };

        let lines: Vec<&str> = if state.buffer.is_empty() {
            vec![""]
        } else {
            state.buffer.split('\n').collect()
        };
        let (start_line, end_line) = if state.scope.is_some() {
            let caret_line = state.buffer[..state.cursor]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count();
            let draft_rows = term_rows.saturating_sub(4).max(1);
            let start = (caret_line + 1).saturating_sub(draft_rows);
            (start, (start + draft_rows).min(lines.len()))
        } else {
            (0, lines.len())
        };

        let mut total_rows = 1usize; // top hairline
        let mut target_cursor_row = 1usize;
        let mut target_cursor_col = prompt_cols;
        let mut offset = lines[..start_line]
            .iter()
            .map(|line| line.len() + 1)
            .sum::<usize>();

        for (idx, line) in lines[start_line..end_line].iter().enumerate() {
            if idx == 0 {
                frame.push_str(bold);
                frame.push_str(glyph_color);
                frame.push_str(&prompt_glyph);
                frame.push_str(reset);
            } else {
                frame.push_str(&cont_spaces);
            }

            let line_start_offset = offset;
            let line_end_offset = offset + line.len();
            let cursor_in_line = (line_start_offset..=line_end_offset).contains(&state.cursor);
            let (visible_text, hidden_bytes) = if state.scope.is_some() {
                let capacity = width.saturating_sub(prompt_cols + 1);
                let before_cursor = state
                    .cursor
                    .saturating_sub(line_start_offset)
                    .min(line.len());
                let start_byte = if cursor_in_line {
                    let before = &line[..before_cursor];
                    let mut w = display_width(before);
                    let mut sb = before_cursor;
                    for (idx, ch) in before.char_indices() {
                        if w <= capacity && (idx == 0 || char_display_width(ch) > 0) {
                            sb = idx;
                            break;
                        }
                        w = w.saturating_sub(char_display_width(ch));
                        sb = idx + ch.len_utf8();
                    }
                    sb
                } else {
                    0
                };
                let (clipped, _) = clip_to_display_width(&line[start_byte..], capacity);
                (clipped, start_byte)
            } else if idx == 0 && explicit_search {
                (line.strip_prefix('?').unwrap_or(line), 0)
            } else {
                (*line, 0)
            };
            if idx == 0 && start_line == 0 && hidden_bytes == 0 && !explicit_search {
                let highlight_span = state
                    .task_recurrence
                    .as_ref()
                    .map(|r| (r.start, r.end))
                    .or_else(|| state.task_date.as_ref().map(|d| (d.start, d.end)));
                if let Some((h_start, h_end)) = highlight_span {
                    if self.use_color
                        && h_start <= h_end
                        && h_end <= visible_text.len()
                        && visible_text.is_char_boundary(h_start)
                        && visible_text.is_char_boundary(h_end)
                    {
                        frame.push_str(&visible_text[..h_start]);
                        frame.push_str(cyan);
                        frame.push_str("\x1b[4m");
                        frame.push_str(&visible_text[h_start..h_end]);
                        frame.push_str(reset);
                        frame.push_str(&visible_text[h_end..]);
                    } else {
                        frame.push_str(visible_text);
                    }
                } else {
                    frame.push_str(visible_text);
                }
            } else {
                frame.push_str(visible_text);
            }

            let visible_end_col = advance_wrapped_cols(prompt_cols, visible_text, width);
            let mut used_cols = visible_end_col;
            if idx == 0 && !explicit_search && visible_text.len() == line.len() {
                let ghost_suffix = if state.cursor == state.buffer.len() && state.buffer.len() >= 2
                {
                    slash_commands
                        .first()
                        .and_then(|first| first.name.strip_prefix(&state.buffer))
                } else {
                    None
                };
                if let Some(ghost) = ghost_suffix {
                    let ghost_cols = display_width(ghost);
                    if state.scope.is_none() || visible_end_col + ghost_cols < width {
                        used_cols = advance_wrapped_cols(visible_end_col, ghost, width);
                        frame.push_str(dim);
                        frame.push_str(ghost);
                        frame.push_str(reset);
                    }
                }
            }

            if cursor_in_line {
                let raw_rel = &state.buffer[line_start_offset + hidden_bytes..state.cursor];
                let rel_str = if idx == 0 && explicit_search {
                    raw_rel.strip_prefix('?').unwrap_or(raw_rel)
                } else {
                    raw_rel
                };
                let abs_col = advance_wrapped_cols(prompt_cols, rel_str, width);
                target_cursor_row = total_rows + (abs_col / width);
                target_cursor_col = abs_col % width;
            }

            let tag_cols = display_width(&right_tag);
            let mut row_filled_width = used_cols > 0 && used_cols.is_multiple_of(width);
            if idx == 0 && !right_tag.is_empty() && used_cols + tag_cols + 3 <= width {
                let pad = width - used_cols - tag_cols - 2;
                frame.push_str(&" ".repeat(pad));
                frame.push_str(dim);
                frame.push_str(&right_tag);
                frame.push_str(reset);
                row_filled_width = false;
            }

            let extra_wrap_row = used_cols > 0 && used_cols.is_multiple_of(width);
            let visual_rows = (used_cols / width) + 1;
            total_rows += visual_rows;
            if !row_filled_width {
                frame.push_str("\x1b[K");
            }
            if extra_wrap_row {
                frame.push('\n');
                frame.push_str("\x1b[K");
            }
            frame.push('\n');

            offset = line_end_offset + 1;
        }

        // Bottom hairline
        frame.push_str(dim);
        frame.push_str(&rule);
        frame.push_str(reset);
        total_rows += 1;

        // Quiet 1-line status bar beneath bottom hairline
        let (left_status, right_hint) = if let Some(notice) = &state.notice {
            (notice.clone(), String::new())
        } else if done_open {
            (
                "\u{2191}\u{2193} select \u{00b7} \u{21b5} complete \u{00b7} esc cancel".into(),
                format!("{} open", state.done_items.len()),
            )
        } else if meet_open {
            (
                "\u{21b5} open \u{00b7} tab reuse title \u{00b7} esc dismiss".into(),
                format!("{} meetings", state.meet_items.len()),
            )
        } else if picker_open {
            match state.picker_kind {
                Some(LinkPickerKind::Tag) => (
                    "\u{2191}\u{2193} select \u{00b7} \u{21b5}/tab insert \u{00b7} esc dismiss"
                        .into(),
                    "#tag".into(),
                ),
                Some(LinkPickerKind::Mention) => (
                    "\u{2191}\u{2193} select \u{00b7} \u{21b5}/tab insert \u{00b7} esc dismiss"
                        .into(),
                    "@person".into(),
                ),
                Some(LinkPickerKind::Page) => (
                    "\u{2191}\u{2193} select \u{00b7} \u{21b5} open \u{00b7} tab complete \u{00b7} esc dismiss"
                        .into(),
                    format!("{} pages", state.wiki_items.len()),
                ),
                _ => (
                    "\u{2191}\u{2193} select \u{00b7} \u{21b5}/tab insert \u{00b7} esc dismiss"
                        .into(),
                    "[[page]]".into(),
                ),
            }
        } else if matches_visible {
            if explicit_search {
                (
                    "\u{2191}\u{2193} select \u{00b7} \u{21b5} open \u{00b7} ^e edit".into(),
                    "esc back".into(),
                )
            } else {
                (
                    "\u{21b5} recall \u{00b7} \u{2191}\u{2193} open \u{00b7} ++ capture".into(),
                    "^s save".into(),
                )
            }
        } else if let Some(r) = &state.task_recurrence {
            (
                format!(
                    "\u{21bb} {} \u{00b7} next {} \u{00b7} esc keep literal",
                    r.canonical_phrase,
                    r.first_date.format("%b %-d")
                ),
                "shift+\u{21b5} nest".into(),
            )
        } else if let Some(d) = &state.task_date {
            (
                format!(
                    "scheduled {} ({}) \u{00b7} esc keep literal",
                    d.full_label, d.iso
                ),
                "shift+\u{21b5} nest".into(),
            )
        } else if let Some(label) = &state.editing_label {
            (
                format!("editing \u{00b7} {label}"),
                "enter save \u{00b7} esc cancel".into(),
            )
        } else if let Some((_, label)) = &state.deferring {
            if let Some(d) = defer_date {
                (
                    format!(
                        "defer \u{2192} {} ({})",
                        d.format("%a, %b %-d"),
                        d.format("%Y-%m-%d")
                    ),
                    "enter save \u{00b7} esc cancel".into(),
                )
            } else {
                (
                    format!("defer \u{00b7} {label} \u{00b7} tomorrow, fri, next week, +3d"),
                    "esc cancel".into(),
                )
            }
        } else if let Some(scope) = scope {
            scope.status(&state.buffer)
        } else {
            let (base_left, right) = match &state.mode {
                ComposerMode::Today { date } if state.buffer.is_empty() => (
                    format!("today \u{00b7} {date}"),
                    "/ commands \u{00b7} \u{2191} edit \u{00b7} tab nest".into(),
                ),
                ComposerMode::Today { date } => (
                    format!("today \u{00b7} {date}"),
                    "shift+\u{21b5} nest \u{00b7} ^c clear".into(),
                ),
                ComposerMode::Zoom {
                    date_label,
                    parent_preview,
                    ..
                } => {
                    let (short, _) =
                        clip_to_display_width(parent_preview, width.saturating_sub(44));
                    (
                        format!("zoom \u{00b7} {date_label} \u{203a} {short}"),
                        "esc / shift+tab exit zoom".into(),
                    )
                }
                ComposerMode::Node {
                    title,
                    backlinks,
                    unlinked,
                    ..
                } => (
                    format!(
                        "[[{title}]] \u{00b7} {backlinks} backlinks \u{00b7} {unlinked} unlinked"
                    ),
                    "\u{2191} edit \u{00b7} tab nest \u{00b7} /today".into(),
                ),
                ComposerMode::Day { iso_date, label } => (
                    format!("day \u{00b7} {label} ({iso_date})"),
                    "\u{2191} edit \u{00b7} /today".into(),
                ),
                ComposerMode::Meeting {
                    title,
                    section,
                    date_label,
                    time_label,
                    ..
                } => {
                    let when = match time_label {
                        Some(t) => format!("{date_label} {t}"),
                        None => date_label.clone(),
                    };
                    let right = match section {
                        MeetingSection::Prep => "/notes live \u{00b7} tab nest \u{00b7} esc exit",
                        MeetingSection::Notes => "/prep \u{00b7} tab nest \u{00b7} esc exit",
                    };
                    (
                        format!("{} \u{00b7} {title} \u{00b7} {when}", section.label()),
                        right.into(),
                    )
                }
                ComposerMode::Scope { .. } => (String::new(), String::new()),
            };
            let left = if state.active_notebook() != "active" && !base_left.is_empty() {
                format!("nb: {} \u{00b7} {base_left}", state.active_notebook())
            } else {
                base_left
            };
            (left, right)
        };

        frame.push('\n');
        let right_cols = display_width(&right_hint);
        let max_left = width.saturating_sub(right_cols + 6);
        let (clipped_left, left_cols) = clip_to_display_width(&left_status, max_left);
        frame.push_str("  ");
        frame.push_str(dim);
        frame.push_str(clipped_left);
        let mut status_cols = 2 + left_cols;
        if !right_hint.is_empty() && 2 + left_cols + right_cols + 4 <= width {
            let pad = width - 2 - left_cols - right_cols - 2;
            frame.push_str(&" ".repeat(pad));
            frame.push_str(&right_hint);
            status_cols = width - 2;
        }
        frame.push_str(reset);
        if status_cols < width {
            frame.push_str("\x1b[K");
        }
        total_rows += 1;

        let menu_row = total_rows;

        let available_rows = if state.scope.is_some() {
            term_rows.saturating_sub(total_rows)
        } else {
            usize::MAX
        };
        // Live match / autocomplete rows below status bar (when active)
        if done_open {
            let (selected, window_start, window_end) =
                menu_window(state.done_items.len(), state.selected_idx);
            for (i, item) in state.done_items[window_start..window_end]
                .iter()
                .enumerate()
                .take(available_rows)
            {
                let is_sel = (window_start + i) == selected;
                frame.push('\n');
                let row_text = if item.date_label.is_empty() {
                    format!("  [ ] {}", item.text)
                } else {
                    format!("  [ ] {}   {}", item.text, item.date_label)
                };
                append_menu_row(&mut frame, &row_text, width, is_sel, palette);
                total_rows += 1;
            }
        } else if meet_open {
            let (selected, window_start, window_end) =
                menu_window(state.meet_items.len(), state.selected_idx);
            for (i, item) in state.meet_items[window_start..window_end]
                .iter()
                .enumerate()
                .take(available_rows)
            {
                let is_sel = (window_start + i) == selected;
                frame.push('\n');
                let row_text = if item.meta.is_empty() {
                    format!("  {}   {}", item.date_label, item.display_title)
                } else {
                    format!(
                        "  {}   {}   ({})",
                        item.date_label, item.display_title, item.meta
                    )
                };
                append_menu_row(&mut frame, &row_text, width, is_sel, palette);
                total_rows += 1;
            }
        } else if picker_open {
            let total_matches = state.wiki_items.len();
            let selected = state.selected_idx.min(total_matches - 1);
            let window_start = if selected >= MAX_MENU_ITEMS {
                selected - MAX_MENU_ITEMS + 1
            } else {
                0
            };
            let window_end = (window_start + MAX_MENU_ITEMS).min(total_matches);
            for (i, item) in state.wiki_items[window_start..window_end]
                .iter()
                .enumerate()
                .take(available_rows)
            {
                let is_sel = (window_start + i) == selected;
                frame.push('\n');
                let meta = if let Some(custom) = &item.custom_meta {
                    custom.clone()
                } else if item.is_create {
                    match state.picker_kind {
                        Some(LinkPickerKind::Mention) => "new person".to_string(),
                        _ => "new page".to_string(),
                    }
                } else {
                    let kind_label = match item.kind {
                        Some(NodeKind::Zettel) => "zettel",
                        Some(NodeKind::Daily) => "daily",
                        _ => "page",
                    };
                    format!("{kind_label} \u{00b7} {} backlinks", item.backlink_count)
                };
                let prefix = if item.is_create { "+ " } else { "" };
                let token = match state.picker_kind {
                    Some(LinkPickerKind::Tag) => {
                        if item.title.chars().any(char::is_whitespace) {
                            format!("#[{}]", item.title)
                        } else {
                            format!("#{}", item.title)
                        }
                    }
                    Some(LinkPickerKind::Mention) => {
                        if item.kind == Some(NodeKind::Daily) {
                            format!("[[{}]]", item.title)
                        } else if item.title.chars().any(char::is_whitespace) {
                            format!("@[{}]", item.title)
                        } else {
                            format!("@{}", item.title)
                        }
                    }
                    _ => format!("[[{}]]", item.title),
                };
                let row_text = format!("  {prefix}{token}   {meta}");
                append_menu_row(&mut frame, &row_text, width, is_sel, palette);
                total_rows += 1;
            }
        } else if slash_open {
            let menu = &slash_commands;
            let total_matches = menu.len();
            let selected = state.selected_idx.min(total_matches - 1);
            let window_start = if selected >= MAX_MENU_ITEMS {
                selected - MAX_MENU_ITEMS + 1
            } else {
                0
            };
            let window_end = (window_start + MAX_MENU_ITEMS).min(total_matches);
            for (i, spec) in menu[window_start..window_end]
                .iter()
                .enumerate()
                .take(available_rows)
            {
                let is_sel = (window_start + i) == selected;
                frame.push('\n');
                let left = if spec.usage.is_empty() {
                    spec.name.to_string()
                } else {
                    format!("{} {}", spec.name, spec.usage)
                };
                let row_text = format!("  {:<22} {}", left, spec.description);
                append_menu_row(&mut frame, &row_text, width, is_sel, palette);
                total_rows += 1;
            }
        } else if matches_visible {
            for (i, item) in state.live_matches.iter().enumerate().take(available_rows) {
                let is_sel = state.selected_match == Some(i);
                frame.push('\n');
                let icon = match item.kind {
                    SearchItemKind::Node => "\u{25c6}",
                    SearchItemKind::Block => "\u{2022}",
                };
                let row_text = if item.kind == SearchItemKind::Node {
                    format!("  {icon} [[{}]]   {}", item.title, item.label)
                } else {
                    format!("  {icon} {}  {}", item.label, item.preview)
                };
                append_menu_row(&mut frame, &row_text, width, is_sel, palette);
                total_rows += 1;
            }
        } else if let Some(scope) = scope {
            let mut rows_left = available_rows;
            if scope.kind() == super::ScopeKind::Notebooks {
                if let Some(info) = &scope.dashboard_info {
                    let header_lines = [
                        format!(
                            "  home: {} ({})",
                            info.home_path.display(),
                            info.home_source
                        ),
                        format!(
                            "  active: {} \u{00b7} {} notebooks \u{00b7} {} indexed \u{00b7} cache: {}",
                            info.active_notebook,
                            info.total_notebooks,
                            info.indexed_docs,
                            info.cache_dir.display()
                        ),
                    ];
                    for line in header_lines {
                        if rows_left == 0 {
                            break;
                        }
                        frame.push('\n');
                        let (clipped, cols) = clip_to_display_width(&line, width);
                        frame.push_str(dim);
                        frame.push_str(clipped);
                        frame.push_str(reset);
                        if cols < width {
                            frame.push_str("\x1b[K");
                        }
                        total_rows += 1;
                        rows_left -= 1;
                    }
                }
            }
            let size = scope::scope_page_size(term_rows, state.full_screen).min(rows_left);
            let start = scope.window_start(size);
            if scope.kind() == super::ScopeKind::Notebooks
                && scope.filtered_indices.is_empty()
                && rows_left > 0
            {
                let trimmed = state.buffer.trim();
                if blink_core::NotebookName::parse(trimmed).is_ok() {
                    frame.push('\n');
                    let create_row = format!("  + create & switch to \"{trimmed}\"   Enter");
                    append_menu_row(&mut frame, &create_row, width, true, palette);
                    total_rows += 1;
                }
            }
            for (position, index) in scope
                .filtered_indices
                .iter()
                .enumerate()
                .skip(start)
                .take(size)
            {
                let (row, priority, done) = scope.row(*index);
                let selected = scope.selected == Some(position);
                let priority_color = if self.use_color {
                    match priority {
                        Some(1) => "\x1b[1;31m",
                        Some(2) => yellow,
                        Some(3) => cyan,
                        _ => "",
                    }
                } else {
                    ""
                };
                frame.push('\n');
                if selected {
                    frame.push_str(rev);
                    frame.push_str(cyan);
                    frame.push('▸');
                } else {
                    frame.push(' ');
                }
                frame.push_str(reset);
                if selected {
                    frame.push_str(rev);
                }
                frame.push(' ');
                let row_width = if let Some(priority) = priority {
                    frame.push_str(priority_color);
                    frame.push_str(&format!("p{priority} "));
                    frame.push_str(reset);
                    if selected {
                        frame.push_str(rev);
                    }
                    width.saturating_sub(5)
                } else {
                    width.saturating_sub(2)
                };
                if done {
                    frame.push_str(dim);
                }
                let mut used_row_cols = width - row_width;
                for ch in row.chars().filter(|ch| !ch.is_control()) {
                    let cw = char_display_width(ch);
                    if used_row_cols + cw > width {
                        break;
                    }
                    frame.push(ch);
                    used_row_cols += cw;
                }
                frame.push_str(reset);
                if used_row_cols < width {
                    frame.push_str("\x1b[K");
                }
                total_rows += 1;
            }
        }

        ComposedFrame {
            body: frame,
            total_rows,
            menu_row,
            cursor_row: target_cursor_row,
            cursor_col: target_cursor_col,
            width,
            menu_fills_view: scope.is_some()
                && !(done_open || meet_open || picker_open || slash_open || matches_visible),
        }
    }
}

fn append_menu_row(
    frame: &mut String,
    row_text: &str,
    width: usize,
    is_sel: bool,
    palette: AnsiPalette,
) {
    let (clipped, cols) = clip_to_display_width(row_text, width);
    if is_sel {
        let rest = clipped
            .chars()
            .next()
            .map_or("", |c| &clipped[c.len_utf8()..]);
        frame.push_str(&format!(
            "{}{}\u{25b8}{}{}{rest}{}",
            palette.rev, palette.cyan, palette.reset, palette.rev, palette.reset
        ));
    } else {
        frame.push_str(palette.dim);
        frame.push_str(clipped);
        frame.push_str(palette.reset);
    }
    if cols < width {
        frame.push_str("\x1b[K");
    }
}

fn advance_wrapped_cols(start_col: usize, text: &str, width: usize) -> usize {
    let mut col = start_col;
    for ch in text.chars() {
        let cw = char_display_width(ch);
        if cw == 2 && width > 1 && (col % width) == width - 1 {
            col += 1;
        }
        col += cw;
    }
    col
}

pub fn char_display_width(ch: char) -> usize {
    if ch.is_control() || ch == '\u{00AD}' || ch == '\u{FEFF}' {
        return 0;
    }
    let cp = ch as u32;
    if matches!(
        cp,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0E31
            | 0x0E34..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xE0100..=0xE01EF
    ) {
        return 0;
    }
    if matches!(
        cp,
        0x1100..=0x115F
            | 0x231A..=0x231B
            | 0x2329..=0x232A
            | 0x23E9..=0x23EC
            | 0x23F0
            | 0x23F3
            | 0x25FD..=0x25FE
            | 0x2614..=0x2615
            | 0x2648..=0x2653
            | 0x267F
            | 0x2693
            | 0x26A1
            | 0x26AA..=0x26AB
            | 0x26BD..=0x26BE
            | 0x26C4..=0x26C5
            | 0x26CE
            | 0x26D4
            | 0x26EA
            | 0x26F2..=0x26F3
            | 0x26F5
            | 0x26FA
            | 0x26FD
            | 0x2705
            | 0x270A..=0x270B
            | 0x2728
            | 0x274C
            | 0x274E
            | 0x2753..=0x2755
            | 0x2757
            | 0x2795..=0x2797
            | 0x27B0
            | 0x27BF
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x16FE0..=0x16FE4
            | 0x17000..=0x187FF
            | 0x18800..=0x18AFF
            | 0x18D00..=0x18D7F
            | 0x1B000..=0x1B2FF
            | 0x1F004
            | 0x1F0CF
            | 0x1F18E
            | 0x1F191..=0x1F19A
            | 0x1F200..=0x1F2FF
            | 0x1F300..=0x1F64F
            | 0x1F680..=0x1F6FF
            | 0x1F900..=0x1F9FF
            | 0x1FA00..=0x1FAFF
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    ) {
        return 2;
    }
    1
}

pub fn display_width(s: &str) -> usize {
    s.chars().map(char_display_width).sum()
}

fn clip_to_display_width(s: &str, max_cols: usize) -> (&str, usize) {
    let mut cols = 0usize;
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let w = char_display_width(ch);
        if cols + w > max_cols {
            break;
        }
        cols += w;
        end = idx + ch.len_utf8();
    }
    (&s[..end], cols)
}
