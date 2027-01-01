// Keep the visible part of a large edit bounded even when the cursor jumps a
// megabyte. Cursor indices and history entries always refer to the full text.
use super::{Position, Screen, draw_text};
use std::fmt::Write as _;
use std::io;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub(super) struct Viewport {
    start: usize,
    image: String,
}

impl Viewport {
    pub(super) fn invalidate(&mut self) {
        self.image.clear();
    }
}

fn extent(text: &str, budget: usize, width: usize, backwards: bool) -> (usize, usize) {
    let bytes = text.as_bytes();
    let n = budget.min(bytes.len());
    let start = if backwards { bytes.len() - n } else { 0 };
    // A non-ASCII neighbor can combine with the last ASCII cell (or prefix
    // the first). Only take this shortcut at an unambiguous cluster boundary.
    let neighbor = if backwards {
        start.checked_sub(1).and_then(|i| bytes.get(i))
    } else {
        bytes.get(n)
    };
    if neighbor.is_none_or(u8::is_ascii)
        && bytes[start..start + n]
            .iter()
            .all(|b| (b' '..=b'~').contains(b))
    {
        return (n, budget - n);
    }
    if backwards {
        cluster_extent(text.graphemes(true).rev(), budget, width)
    } else {
        cluster_extent(text.graphemes(true), budget, width)
    }
}

fn cluster_extent<'a>(
    clusters: impl Iterator<Item = &'a str>,
    mut budget: usize,
    width: usize,
) -> (usize, usize) {
    let mut bytes = 0;
    for cluster in clusters {
        let cells = if cluster.contains('\n') {
            width
        } else if cluster.starts_with(char::is_control) {
            2.min(width)
        } else {
            let cells = cluster.width().max(1);
            if cells > width { 1 } else { cells }
        };
        if cells > budget {
            break;
        }
        bytes += cluster.len();
        budget -= cells;
    }
    (bytes, budget)
}

pub(super) fn move_to(out: &mut String, from: Position, to: Position) {
    if from.row == to.row {
        if from.col > to.col {
            let _ = write!(out, "\x1b[{}D", from.col - to.col);
        }
        if from.col < to.col {
            let _ = write!(out, "\x1b[{}C", to.col - from.col);
        }
    } else {
        let (steps, direction) = if from.row > to.row {
            (from.row - to.row, 'A')
        } else {
            (to.row - from.row, 'B')
        };
        let _ = write!(out, "\x1b[{steps}{direction}\r");
        if to.col != 0 {
            let _ = write!(out, "\x1b[{}C", to.col);
        }
    }
}

impl Screen {
    // Show a partial paste without putting it into the editable line or
    // accepting any embedded newline. Copy at most a few screenfuls.
    pub(super) fn paste_frame(
        &mut self,
        prompt: &str,
        line: &str,
        cursor: usize,
        bytes: &[u8],
    ) -> io::Result<()> {
        let limit = (self.width * self.height * 4).clamp(256, 16384);
        let mut start = bytes.len().saturating_sub(limit);
        let mut view = String::new();
        if start > 0 {
            view.push('…');
            while start < bytes.len() && bytes[start] & 0xc0 == 0x80 {
                start += 1;
            }
        } else {
            let mut lo = cursor.saturating_sub(limit);
            while !line.is_char_boundary(lo) {
                lo += 1;
            }
            if lo != 0 {
                view.push('…');
            }
            view.push_str(&line[lo..cursor]);
        }
        let bytes = &bytes[start..];
        let part = match std::str::from_utf8(bytes) {
            Ok(s) => std::borrow::Cow::Borrowed(s),
            Err(e) if e.error_len().is_none() => {
                std::borrow::Cow::Borrowed(std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap())
            }
            Err(_) => String::from_utf8_lossy(bytes),
        };
        if part.contains('\r') {
            view.push_str(&part.replace("\r\n", "\n").replace('\r', "\n"));
        } else {
            view.push_str(&part);
        }
        let caret = view.len();
        let mut hi = (cursor + limit).min(line.len());
        while !line.is_char_boundary(hi) {
            hi -= 1;
        }
        view.push_str(&line[cursor..hi]);
        if hi != line.len() {
            view.push('…');
        }
        self.draw(prompt, &view, caret, "")?;
        self.tail = None;
        Ok(())
    }
    pub(super) fn window_frame(&mut self, prompt: &str, text: &str, cursor: usize, hint: &str) {
        self.windowed = true;
        // Wide graphemes can leave a cell unused at each wrap. Only
        // retry if the actual frame would scroll its first row away.
        let mut limit = usize::MAX;
        let (pos, caret) = loop {
            self.output.clear();
            let mut pos = self.prompt.paint(prompt, self.width, &mut self.output);
            let width = self.width;
            let rows = self.height.saturating_sub(pos.row + 3).clamp(1, 16);
            // Reserve one cell for each truncation mark on a single-row viewport.
            // A full prompt would leave no place for the caret or its draft.
            if pos.row >= self.height || pos.col + 2 >= width * rows {
                self.output.clear();
                pos = self.prompt.paint("", self.width, &mut self.output);
            }
            let available = width * rows - pos.col;
            let marks = available >= 4;
            let budget = (available - if marks { 2 } else { 0 }).min(limit);
            let mut start = self.view.start.min(text.len());
            while !text.is_char_boundary(start) {
                start -= 1;
            }
            let (span, mut spare) = extent(&text[start..], budget, width, false);
            let mut end = start + span;
            if (cursor <= start && start != 0) || cursor > end || cursor == end && end < text.len()
            {
                let before = if cursor == text.len() {
                    budget - budget / 4
                } else {
                    budget / 2
                };
                // Bindings expose character offsets, including positions inside a
                // grapheme. Measure both halves from the same caret used for drawing.
                let (prefix, unused) = extent(&text[..cursor], before, width, true);
                start = cursor - prefix;
                let (span, left) = extent(&text[cursor..], budget - before + unused, width, false);
                end = cursor + span;
                spare = left;
            }
            if marks && start != 0 {
                draw_text("…", width, &mut self.output, &mut pos);
            }
            self.syntax
                .draw(text, start..cursor, width, &mut self.output, &mut pos);
            let caret = pos;
            self.syntax
                .draw(text, cursor..end, width, &mut self.output, &mut pos);
            self.had_hint = false;
            if end < text.len() {
                if marks {
                    draw_text("…", width, &mut self.output, &mut pos);
                }
            } else if !hint.is_empty() {
                let n = extent(hint, spare, width, false).0;
                self.had_hint = n == hint.len();
                self.output.push_str("\x1b[2m");
                draw_text(&hint[..n], width, &mut self.output, &mut pos);
                if marks && n < hint.len() {
                    draw_text("…", width, &mut self.output, &mut pos);
                }
                self.output.push_str("\x1b[0m");
            }
            if pos.row < self.height || budget == 0 {
                self.view.start = start;
                break (pos, caret);
            }
            limit = budget.saturating_sub(rows.max(budget / 4));
        };
        self.prompt.pending_mark = false;
        if !self.view.image.is_empty() && self.output == self.view.image {
            self.output.clear();
            move_to(
                &mut self.output,
                Position {
                    row: self.row,
                    col: self.column,
                },
                caret,
            );
        } else {
            std::mem::swap(&mut self.output, &mut self.view.image);
            super::begin_redraw(&mut self.output, self.row);
            self.output.push_str(&self.view.image);
            move_to(&mut self.output, pos, caret);
        }
        self.row = caret.row;
        self.column = caret.col;
        self.end_row = pos.row;
        self.tail = (cursor == text.len() && hint.is_empty()).then_some(caret);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_ascii_geometry_agrees_with_grapheme_segmentation() {
        for line in [
            "printable only",
            "a\u{301}bc",
            "ab\u{600}c",
            "123\u{fe0f}\u{20e3}45",
            "a\t\n雪🧑‍💻z",
        ] {
            for budget in 0..=line.len() + 1 {
                assert_eq!(
                    extent(line, budget, 8, false),
                    cluster_extent(line.graphemes(true), budget, 8)
                );
                assert_eq!(
                    extent(line, budget, 8, true),
                    cluster_extent(line.graphemes(true).rev(), budget, 8)
                );
            }
        }
    }

    #[test]
    fn one_row_view_keeps_its_cursor_and_truncation_marks_inside_the_row() {
        let mut screen = Screen::new(Some((1, 13)));
        let text = "abcdefghijklmnopqrstuvwxyz";
        for prompt in ["abc> ", "a very long prompt that spans several rows> "] {
            for at in [0, 15, text.len()] {
                screen.window_frame(prompt, text, at, "");
                assert_eq!(screen.row, 0);
                assert!(screen.column <= screen.width);
                assert!(!screen.view.image.contains('\n'));
            }
        }
    }

    #[test]
    fn narrow_view_keeps_text_at_the_caret_visible() {
        for columns in 1..=4 {
            let mut screen = Screen::new(Some((2, columns)));
            for (caret, expected) in [(0, 'a'), (3, 'd'), (6, 'f')] {
                screen.window_frame("> ", "abcdef", caret, "");
                assert!(
                    screen.view.image.contains(expected),
                    "{}",
                    screen.view.image
                );
                assert!(screen.column <= screen.width);
            }
        }
    }

    #[test]
    fn single_cell_view_displays_an_oversized_grapheme_at_the_caret() {
        let mut screen = Screen::new(Some((1, 1)));
        screen.window_frame("", "x雪y", 1, "");
        assert_eq!(screen.view.image, "?");
        screen.window_frame("", "x🧑‍💻", "x🧑‍💻".len(), "");
        assert_eq!(screen.view.image, "?");
        for draft in ["xx\t", "xx\x01"] {
            screen.window_frame("", draft, draft.len(), "");
            assert_eq!(screen.view.image, "?");
        }
    }

    #[test]
    fn wide_wrapping_keeps_the_caret_on_screen() {
        for width in 3..=12 {
            for glyph in ["雪", "😀", "x雪", "🧑‍💻"] {
                let mut screen = Screen::new(Some((19, width)));
                let text = format!("始{}", glyph.repeat(150));
                for cursor in [text.len(), 0, 3, text.len() - glyph.len()] {
                    screen.window_frame("> ", &text, cursor, "");
                    assert!(screen.end_row < screen.height, "{width} {glyph} {cursor}");
                    if cursor == 0 {
                        assert!(screen.view.image.contains('始'));
                    }
                }
            }
        }
    }

    #[test]
    fn empty_window_erases_the_previous_frame() {
        let mut screen = Screen::new(Some((1, 4)));
        screen.frame("> ", ":", 1, "");
        screen.window_frame("> ", ":\n", 2, "");
        assert!(screen.output.contains("\x1b[J"));
        assert_eq!(screen.end_row, 0);
    }

    #[test]
    fn binding_carets_render_both_halves_of_a_grapheme() {
        let text = "left e\u{301} right";
        let mut screen = Screen::new(Some((3, 8)));
        screen.window_frame("", text, 6, "");
        assert!(screen.view.image.contains("e\u{301}"));
        assert!(screen.column <= screen.width);
    }
}
