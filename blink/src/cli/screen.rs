//! Output layer for the interactive notebook.
//!
//! Views and command output are written through [`Screen`]. Inline, bytes pass straight to
//! the terminal. Full screen, they are held as the current view and drawn above a composer
//! whose input line stays put at the bottom of the window.

use std::io::{self, Stdout, Write};

use super::composer::render::{char_display_width, ComposedFrame};

pub struct Screen {
    out: Stdout,
    full: Option<View>,
}

#[derive(Default)]
struct View {
    content: Vec<u8>,
    pending: Vec<u8>,
    position: Position,
    /// Rows a page key moves, from the last draw.
    page: usize,
    max_offset: usize,
    /// Rows on the terminal now, which is what the mouse selects from.
    drawn: Vec<String>,
    selection: Option<Selection>,
}

/// Screen cells between where the button went down and where the pointer is, inclusive.
#[derive(Clone, Copy)]
struct Selection {
    anchor: (usize, usize),
    head: (usize, usize),
}

impl Selection {
    /// Selected columns of `row`, as a half-open range.
    fn columns(&self, row: usize) -> Option<(usize, usize)> {
        let (from, to) = if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        };
        if !(from.0..=to.0).contains(&row) {
            return None;
        }
        let start = if row == from.0 { from.1 } else { 0 };
        let end = if row == to.0 { to.1 + 1 } else { usize::MAX };
        Some((start, end))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Position {
    #[default]
    Top,
    Offset(usize),
    End,
}

impl Screen {
    pub fn new(full_screen: bool) -> Self {
        Self {
            out: io::stdout(),
            full: full_screen.then(View::default),
        }
    }

    pub fn is_full(&self) -> bool {
        self.full.is_some()
    }

    /// Takes what was written since the last call. Always empty inline.
    pub fn take_pending(&mut self) -> Vec<u8> {
        self.full
            .as_mut()
            .map(|view| std::mem::take(&mut view.pending))
            .unwrap_or_default()
    }

    pub fn show(&mut self, content: Vec<u8>, at_end: bool) {
        if let Some(view) = &mut self.full {
            view.content = content;
            view.position = if at_end { Position::End } else { Position::Top };
        }
    }

    /// Replaces the content without moving the reader.
    pub fn update(&mut self, content: Vec<u8>) {
        if let Some(view) = &mut self.full {
            view.content = content;
        }
    }

    pub fn append(&mut self, content: &[u8]) {
        if let Some(view) = &mut self.full {
            view.content.extend_from_slice(content);
            view.position = Position::End;
        }
    }

    pub fn scroll_lines(&mut self, delta: isize) {
        if let Some(view) = &mut self.full {
            let current = match view.position {
                Position::Top => 0,
                Position::Offset(offset) => offset.min(view.max_offset),
                Position::End => view.max_offset,
            };
            let next = current.saturating_add_signed(delta);
            view.position = if next >= view.max_offset {
                Position::End
            } else {
                Position::Offset(next)
            };
        }
    }

    pub fn scroll_pages(&mut self, pages: isize) {
        let page = self.full.as_ref().map_or(0, |view| view.page.max(1));
        self.scroll_lines(pages * page as isize);
    }

    pub fn start_selection(&mut self, col: usize, row: usize) {
        if let Some(view) = &mut self.full {
            view.selection = Some(Selection {
                anchor: (row, col),
                head: (row, col),
            });
        }
    }

    pub fn extend_selection(&mut self, col: usize, row: usize) {
        if let Some(selection) = self.full.as_mut().and_then(|v| v.selection.as_mut()) {
            selection.head = (row, col);
        }
    }

    pub fn clear_selection(&mut self) {
        if let Some(view) = &mut self.full {
            view.selection = None;
        }
    }

    /// Text under the selection. A click without a drag selects nothing.
    pub fn selected_text(&self, cols: usize) -> Option<String> {
        let view = self.full.as_ref()?;
        let selection = view.selection.filter(|s| s.anchor != s.head)?;
        let mut text = String::new();
        let mut joined = true;
        for (row, line) in view.drawn.iter().enumerate() {
            let Some((start, end)) = selection.columns(row) else {
                continue;
            };
            let (_, part) = mark_columns(line, start, end);
            if !joined {
                text.push('\n');
            }
            // A row filled to the edge continues on the next one, as with a long link.
            let (_, whole) = mark_columns(line, 0, usize::MAX);
            joined = whole.chars().map(char_display_width).sum::<usize>() == cols
                && !whole.ends_with([' ', '\u{2500}']);
            text.push_str(if joined { &part } else { part.trim_end() });
        }
        Some(text).filter(|t| !t.trim().is_empty())
    }

    pub fn draw(&mut self, frame: &ComposedFrame, cols: usize, rows: usize) -> io::Result<()> {
        let Some(view) = &mut self.full else {
            return Ok(());
        };
        let (lines, cursor_row, cursor_col) = layout(view, frame, cols, rows);
        let mut out = String::with_capacity(4096);
        out.push_str("\x1b[?2026h\x1b[?25l");
        for (idx, line) in lines.iter().enumerate() {
            let columns = view
                .selection
                .filter(|s| s.anchor != s.head)
                .and_then(|s| s.columns(idx));
            let marked = columns.map(|(start, end)| mark_columns(line, start, end).0);
            let line = marked.as_ref().unwrap_or(line);
            out.push_str(&format!("\x1b[{};1H\x1b[0m\x1b[K{line}", idx + 1));
        }
        view.drawn = lines;
        out.push_str(&format!(
            "\x1b[0m\x1b[{};{}H\x1b[?25h\x1b[?2026l",
            cursor_row + 1,
            cursor_col + 1
        ));
        self.out.write_all(out.as_bytes())?;
        self.out.flush()
    }
}

impl Write for Screen {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match &mut self.full {
            Some(view) => {
                view.pending.extend_from_slice(buf);
                Ok(buf.len())
            }
            None => self.out.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Places the view, any open menu, and the composer into exactly `rows` lines.
/// Menus cover the bottom of the view, so opening one never moves the input line.
fn layout(
    view: &mut View,
    frame: &ComposedFrame,
    cols: usize,
    rows: usize,
) -> (Vec<String>, usize, usize) {
    let (mut composer, mut menu, mut cursor, cursor_col) = fit_frame(frame, cols);
    if composer.len() > rows {
        // A draft taller than the window: keep the cursor's part of it visible.
        let start = (cursor + 2)
            .saturating_sub(rows)
            .min(composer.len() - rows)
            .min(cursor);
        composer.drain(..start);
        composer.truncate(rows);
        cursor -= start;
    }

    let height = rows - composer.len();
    menu.truncate(height);
    let mut body: Vec<String> = Vec::with_capacity(rows);
    if frame.menu_fills_view {
        body.append(&mut menu);
        body.resize(height, String::new());
    } else {
        let content = wrap_rows(&String::from_utf8_lossy(&view.content), cols);
        view.page = height.saturating_sub(2).max(1);
        view.max_offset = content.len().saturating_sub(height);
        let offset = match view.position {
            Position::Top => 0,
            Position::Offset(offset) => offset.min(view.max_offset),
            Position::End => view.max_offset,
        };
        body.extend(content.iter().skip(offset).take(height).cloned());
        body.resize(height, String::new());
        let below = content.len().saturating_sub(offset + height);
        if below > 0 && height > 1 {
            let hint = format!("  \u{2193} {} more lines \u{00b7} PgDn", below + 1);
            body[height - 1] = hint.chars().take(cols).collect();
        }
        let start = height - menu.len();
        body.truncate(start);
        body.append(&mut menu);
    }
    let cursor_row = body.len() + cursor;
    body.append(&mut composer);
    (body, cursor_row, cursor_col)
}

/// Fits the composer to a window that may be narrower than it was composed for. The draft
/// wraps; rules, status and menu rows are cut. Returns composer rows, menu rows, and the
/// cursor's row and column.
fn fit_frame(frame: &ComposedFrame, cols: usize) -> (Vec<String>, Vec<String>, usize, usize) {
    let cols = cols.max(1);
    let mut composer = Vec::new();
    let mut menu = Vec::new();
    let mut cursor = (0, 0);
    for (idx, line) in wrap_rows(&frame.body, frame.width).iter().enumerate() {
        let mut rows = wrap_rows(line, cols);
        // The first row is a rule; the last two before the menu are a rule and the status.
        let is_draft = idx > 0 && idx + 2 < frame.menu_row;
        if !is_draft || rows.is_empty() {
            rows.resize(1, String::new());
        }
        if idx == frame.cursor_row {
            let extra = (frame.cursor_col / cols).min(rows.len() - 1);
            let col = frame.cursor_col - extra * cols;
            cursor = (composer.len() + extra, col.min(cols - 1));
        }
        if idx < frame.menu_row {
            composer.append(&mut rows);
        } else {
            menu.append(&mut rows);
        }
    }
    (composer, menu, cursor.0, cursor.1)
}

/// Splits text into rows of at most `cols` columns.
///
/// Colour sequences are kept and re-opened on every row, so any row can be drawn alone.
/// Every other escape or control character is dropped: notes are untrusted text and must
/// not be able to move the cursor or change terminal state.
fn wrap_rows(text: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(1);
    let mut rows = Vec::new();
    let mut style = String::new();
    let text = text.strip_suffix('\n').unwrap_or(text);
    if text.is_empty() {
        return rows;
    }
    for line in text.split('\n') {
        let mut row = style.clone();
        let mut width = 0usize;
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\x1b' {
                match chars.next() {
                    Some('[') => {
                        let mut seq = String::from("\x1b[");
                        for c in chars.by_ref() {
                            seq.push(c);
                            if ('\x40'..='\x7e').contains(&c) {
                                break;
                            }
                        }
                        let is_color = seq.ends_with('m')
                            && seq[2..seq.len() - 1]
                                .bytes()
                                .all(|b| b.is_ascii_digit() || b == b';');
                        if is_color {
                            if matches!(seq.as_str(), "\x1b[0m" | "\x1b[m") {
                                style.clear();
                            } else {
                                style.push_str(&seq);
                            }
                            row.push_str(&seq);
                        }
                    }
                    Some(']') => {
                        while let Some(c) = chars.next() {
                            if c == '\x07' {
                                break;
                            }
                            if c == '\x1b' && chars.peek() == Some(&'\\') {
                                chars.next();
                                break;
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let (glyph, columns) = match ch {
                '\t' => (' ', 4 - width % 4),
                c if c.is_control() => continue,
                c => (c, 1),
            };
            for _ in 0..columns {
                let glyph_width = char_display_width(glyph);
                if width + glyph_width > cols {
                    rows.push(std::mem::replace(&mut row, style.clone()));
                    width = 0;
                }
                row.push(glyph);
                width += glyph_width;
            }
        }
        rows.push(row);
    }
    rows
}

/// Returns `line` with columns `start..end` in reverse video, and the plain text in them.
fn mark_columns(line: &str, start: usize, end: usize) -> (String, String) {
    let mut marked = String::with_capacity(line.len() + 16);
    let mut text = String::new();
    let mut col = 0usize;
    let mut inside = false;
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            // Rows only carry colour sequences, which may switch reverse video off.
            marked.push(ch);
            for c in chars.by_ref() {
                marked.push(c);
                if c == 'm' {
                    break;
                }
            }
            if inside {
                marked.push_str("\x1b[7m");
            }
            continue;
        }
        let width = char_display_width(ch);
        // A combining mark belongs to the character before it.
        let selected = if width == 0 {
            inside
        } else {
            col < end && col + width > start
        };
        if selected != inside {
            marked.push_str(if selected { "\x1b[7m" } else { "\x1b[27m" });
            inside = selected;
        }
        if selected {
            text.push(ch);
        }
        marked.push(ch);
        col += width;
    }
    if inside {
        marked.push_str("\x1b[27m");
    }
    (marked, text)
}

/// Text with escape sequences and blank lines removed, one entry per line.
pub fn plain_lines(bytes: &[u8]) -> Vec<String> {
    wrap_rows(&String::from_utf8_lossy(bytes), usize::MAX)
        .into_iter()
        .map(|row| {
            let mut out = String::new();
            let mut chars = row.chars();
            while let Some(ch) = chars.next() {
                if ch == '\x1b' {
                    // Only colour sequences survive `wrap_rows`; they end at the first 'm'.
                    for c in chars.by_ref() {
                        if c == 'm' {
                            break;
                        }
                    }
                } else {
                    out.push(ch);
                }
            }
            out.trim().to_string()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(menu: &[&str], fills: bool) -> ComposedFrame {
        let mut body = "rule\n> draft\nrule\nstatus".to_string();
        for row in menu {
            body.push('\n');
            body.push_str(row);
        }
        ComposedFrame {
            body,
            total_rows: 4 + menu.len(),
            menu_row: 4,
            cursor_row: 1,
            cursor_col: 7,
            width: 40,
            menu_fills_view: fills,
        }
    }

    fn view(lines: usize, position: Position) -> View {
        let content: String = (1..=lines).map(|n| format!("line {n}\n")).collect();
        View {
            content: content.into_bytes(),
            position,
            ..View::default()
        }
    }

    #[test]
    fn input_row_is_fixed_whatever_menu_is_open() {
        let mut v = view(3, Position::Top);
        for (menu, fills) in [
            (vec![], false),
            (vec!["one"], false),
            (vec!["a", "b", "c", "d", "e", "f"], false),
            (vec!["a", "b", "c"], true),
        ] {
            let (lines, row, col) = layout(&mut v, &frame(&menu, fills), 40, 12);
            assert_eq!((lines.len(), row, col), (12, 9, 7), "{menu:?}");
            assert_eq!(lines[9], "> draft");
        }
    }

    #[test]
    fn long_views_scroll_and_say_what_is_hidden() {
        let mut v = view(20, Position::Top);
        let (lines, ..) = layout(&mut v, &frame(&[], false), 40, 12);
        assert_eq!(lines[0], "line 1");
        assert!(lines[7].contains("13 more lines"), "{}", lines[7]);
        v.position = Position::End;
        let (lines, ..) = layout(&mut v, &frame(&[], false), 40, 12);
        assert_eq!(
            (lines[0].as_str(), lines[7].as_str()),
            ("line 13", "line 20")
        );
    }

    #[test]
    fn tiny_windows_and_tall_drafts_never_overflow() {
        for rows in 1..8 {
            for cols in [1, 5, 40] {
                let mut v = view(30, Position::End);
                let (lines, row, col) = layout(&mut v, &frame(&["m1", "m2"], false), cols, rows);
                assert_eq!(lines.len(), rows, "{cols}x{rows}");
                assert!(row < rows && col < cols);
            }
        }
    }

    #[test]
    fn narrow_windows_keep_the_cursor_on_the_draft() {
        use crate::cli::composer::{ComposerState, FrameRenderer};
        let mut state = ComposerState::new("Dec 30".into());
        state.full_screen = true;
        for text in ["", "hi", "a longer thought that wraps", &"word ".repeat(20)] {
            state.buffer = text.into();
            state.cursor = text.len();
            for cols in [9, 11, 24, 31, 80] {
                let frame = FrameRenderer::new().compose(&state, cols, 30);
                let mut v = view(3, Position::Top);
                let (lines, row, col) = layout(&mut v, &frame, cols, 30);
                let at = format!("{text:?} at {cols}: {lines:#?}");
                assert_eq!(lines.len(), 30, "{at}");
                let rules: Vec<usize> =
                    (0..30).filter(|i| lines[*i].contains('\u{2500}')).collect();
                assert_eq!(rules.len(), 2, "{at}");
                assert_eq!(rules[1], 28, "{at}");
                assert!(rules[0] < row && row < rules[1], "row {row}, {at}");
                let (_, plain) = mark_columns(&lines[row], 0, usize::MAX);
                let before: usize = plain.chars().map(char_display_width).sum();
                // The cursor sits just after the last character typed.
                assert!(
                    plain.ends_with(text.trim_end().chars().last().unwrap_or(' '))
                        || col == 0
                        || text.ends_with(' '),
                    "{at}"
                );
                assert!(col <= before && col < cols, "col {col}, {at}");
            }
        }
    }

    #[test]
    fn dragging_selects_text_in_either_direction() {
        let select = |lines: &[&str], from: (usize, usize), to: (usize, usize)| {
            let mut screen = Screen::new(true);
            screen.full.as_mut().unwrap().drawn = lines.iter().map(|l| l.to_string()).collect();
            screen.start_selection(from.0, from.1);
            screen.extend_selection(to.0, to.1);
            screen.selected_text(10)
        };
        let rows = ["\x1b[2mone\x1b[0m two  ", "three", "日本 x"];
        assert_eq!(select(&rows, (4, 0), (2, 1)).unwrap(), "two\nthr");
        assert_eq!(select(&rows, (2, 1), (4, 0)).unwrap(), "two\nthr");
        assert_eq!(select(&rows, (1, 2), (2, 2)).unwrap(), "日本");
        assert_eq!(select(&rows, (4, 0), (4, 0)), None);
        assert_eq!(select(&rows, (20, 0), (30, 0)), None);
        // A wrapped link is copied whole; the rule above the input line is not joined on.
        assert_eq!(
            select(&["https://ab", "c.de"], (0, 0), (9, 1)).unwrap(),
            "https://abc.de"
        );
        assert_eq!(
            select(&["──────────", "x"], (0, 0), (0, 1)).unwrap(),
            "──────────\nx"
        );
        assert_eq!(
            mark_columns("a\x1b[2mbc\x1b[0md", 1, 3).0,
            "a\x1b[2m\x1b[7mbc\x1b[0m\x1b[7m\x1b[27md"
        );
    }

    #[test]
    fn wrapping_keeps_colour_and_drops_other_escapes() {
        assert_eq!(
            wrap_rows("\x1b[2mabcdef\x1b[0m!", 4),
            vec!["\x1b[2mabcd", "\x1b[2mef\x1b[0m!"]
        );
        assert_eq!(
            wrap_rows("a\x1b[2Jb\x1b]0;title\x07c\x1b[?1049ld", 9),
            vec!["abcd"]
        );
        assert_eq!(wrap_rows("日本語", 4), vec!["日本", "語"]);
        assert_eq!(wrap_rows("abcd\n\nx", 4), vec!["abcd", "", "x"]);
        assert_eq!(
            plain_lines(b"\x1b]133;C\x07\n  \x1b[2mhi\x1b[0m \n"),
            vec!["hi"]
        );
    }
}
