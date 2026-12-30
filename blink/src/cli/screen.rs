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

    pub fn draw(&mut self, frame: &ComposedFrame, cols: usize, rows: usize) -> io::Result<()> {
        let Some(view) = &mut self.full else {
            return Ok(());
        };
        let (lines, cursor_row, cursor_col) = layout(view, frame, cols, rows);
        let mut out = String::with_capacity(4096);
        out.push_str("\x1b[?2026h\x1b[?25l");
        for (idx, line) in lines.iter().enumerate() {
            out.push_str(&format!("\x1b[{};1H\x1b[0m\x1b[K{line}", idx + 1));
        }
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
    let mut composer = wrap_rows(&frame.body, cols);
    let mut menu = composer.split_off(frame.menu_row.min(composer.len()));
    let mut cursor = frame.cursor_row.min(composer.len().saturating_sub(1));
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
    (
        body,
        cursor_row,
        frame.cursor_col.min(cols.saturating_sub(1)),
    )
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
