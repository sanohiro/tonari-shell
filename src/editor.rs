pub(crate) mod bindings;
mod editing;
mod highlight;
mod history_hint;
mod input;
pub(crate) use input::RESIZED;
pub(crate) mod correction;
mod listing;
mod picker;
pub(crate) mod preview;
pub(crate) mod probe;
mod recall;
mod search;
mod undo;
mod vi;
mod viewport;

use bindings::{Action, Binding, Keymap};
pub(crate) use input::poll_readable;
use input::{Keys, Terminal, unbound_text};
use search::ReverseSearch;
use std::io::{self, Write};
use undo::Undo;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    Session, complete,
    history::{History, View},
};

const LAZY_LIST_MIN: usize = 128;

pub enum Input {
    Line(String),
    End,
    Cancel,
    PasteCanceled(i32),
    Directory(io::Result<()>),
    Control(crate::Flow),
}

fn matching_opener(text: &str, cursor: usize) -> Option<usize> {
    let close = *text.as_bytes().get(cursor.checked_sub(1)?)?;
    let open = match close {
        b')' => b'(',
        b']' => b'[',
        b'}' => b'{',
        _ => return None,
    };
    let mut quoted = None;
    let mut escape = false;
    let mut stack = Vec::new();
    for (i, &byte) in text.as_bytes()[..cursor].iter().enumerate() {
        if escape {
            escape = false;
            continue;
        }
        if byte == b'\\' && quoted != Some(b'\'') {
            escape = true;
            continue;
        }
        if let Some(quote) = quoted {
            if byte == quote {
                quoted = None;
            }
            continue;
        }
        if matches!(byte, b'\'' | b'"') {
            quoted = Some(byte);
        } else if byte == open {
            stack.push(i);
        } else if byte == close {
            let found = stack.pop();
            if i + 1 == cursor {
                return found;
            }
        }
    }
    None
}

fn previous(s: &str, i: usize) -> usize {
    if i == 0
        || s.as_bytes()[i - 1].is_ascii()
            && s.as_bytes()[i - 1] != b'\n'
            && (i == 1 || s.as_bytes()[i - 2].is_ascii())
    {
        return i.saturating_sub(1);
    }
    s[..i]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(start, _)| start)
}
fn rubout(text: &mut String, cursor: usize, overwrite: bool, undo: Option<&mut Undo>) -> usize {
    let start = previous(text, cursor);
    let blank = if overwrite && cursor < text.len() && start < cursor {
        let c = text[start..cursor].chars().next().unwrap();
        if c.is_control() {
            "  "
        } else {
            match text[start..cursor].width() {
                0 => "",
                1 => " ",
                _ => "  ",
            }
        }
    } else {
        ""
    };
    if let Some(undo) = undo {
        undo.record(text, start..cursor, blank.len(), cursor, false);
    }
    text.replace_range(start..cursor, blank);
    start
}

fn next(s: &str, i: usize) -> usize {
    let rest = &s[i..];
    if let Some(&first) = rest.as_bytes().first()
        && first.is_ascii()
        && first != b'\r'
        && rest.as_bytes().get(1).is_none_or(u8::is_ascii)
    {
        return i + 1;
    }
    i + rest.graphemes(true).next().map_or(0, str::len)
}

#[derive(Default, Clone, Copy)]
struct Position {
    row: usize,
    col: usize,
}

// Approximate byte length at which drawing switches to a window around the cursor.
const VIEWPORT_THRESHOLD: usize = 1024;

struct Screen {
    output: String,
    row: usize,
    width: usize,
    // A visible, undecorated end-of-line can accept a suffix directly.
    tail: Option<Position>,
    height: usize,
    column: usize,
    end_row: usize,
    had_hint: bool,
    windowed: bool,
    view: viewport::Viewport,
    syntax: highlight::Highlight,
    prompt: PromptFrame,
}

#[derive(Default)]
struct PromptFrame {
    source: String,
    bytes: String,
    end: Position,
    width: usize,
    // Rows of earlier prompt lines left in place by a resize. While set, only
    // the last line is drawn.
    retained: usize,
    // A prompt mark makes bcon and kitty leave the edited rows to us.
    // Refresh it on restart or width change, never on ordinary keystrokes.
    mark: bool,
    pending_mark: bool,
}

// The colors and link set by earlier prompt lines still apply to the last one.
fn active_styles(text: &str) -> String {
    let mut styles = String::new();
    for part in text.split("\x1b[").skip(1) {
        if let Some(end) = part.find(|c: char| !matches!(c, '0'..=';'))
            && part[end..].starts_with('m')
        {
            styles.push_str("\x1b[");
            styles.push_str(&part[..=end]);
        }
    }
    // A hyperlink also continues on the next line.
    if let Some((_, link)) = text.rsplit_once("\x1b]8;")
        && let Some(end) = link.find(['\x07', '\x1b'])
    {
        styles.push_str("\x1b]8;");
        styles.push_str(&link[..end]);
        styles.push_str("\x1b\\");
    }
    styles
}

impl PromptFrame {
    fn paint(&mut self, prompt: &str, width: usize, out: &mut String) -> Position {
        if self.pending_mark {
            out.push_str("\x1b]133;A\x07");
        }
        let pos = self.draw(prompt, width, out);
        if self.pending_mark {
            out.push_str("\x1b]133;B\x07");
        }
        pos
    }

    fn draw(&mut self, prompt: &str, width: usize, out: &mut String) -> Position {
        let tail;
        let prompt = match memchr::memrchr(b'\n', prompt.as_bytes()) {
            Some(end) if self.retained > 0 => {
                tail = active_styles(&prompt[..end]) + &prompt[end + 1..];
                &tail
            }
            _ => prompt,
        };
        if prompt.len() < width && prompt.bytes().all(|b| (32..127).contains(&b)) {
            self.source.clear();
            self.width = 0;
            out.push_str(prompt);
            return Position {
                row: 0,
                col: prompt.len(),
            };
        }
        if self.width != width || self.source != prompt {
            self.source.clear();
            self.source.push_str(prompt);
            self.bytes.clear();
            self.end = Position::default();
            draw_prompt(prompt, width, &mut self.bytes, &mut self.end);
            self.width = width;
        }
        out.push_str(&self.bytes);
        self.end
    }

    // Rows occupied by the lines above the last one at the given width.
    fn rows_above(&self, width: usize) -> usize {
        let Some(end) = memchr::memrchr(b'\n', self.source.as_bytes()) else {
            return 0;
        };
        let mut pos = Position::default();
        draw_prompt(&self.source[..=end], width, &mut String::new(), &mut pos);
        pos.row
    }
}

impl Screen {
    // Like a submitted command, a callback can put another terminal into
    // raw mode. End the edited region before handing over the terminal.
    fn handoff(&self) -> io::Result<()> {
        io::stderr().write_all(if self.prompt.mark {
            b"\r\n\x1b]133;C\x07"
        } else {
            b"\r\n"
        })
    }

    fn finish_handoff(&self) -> io::Result<()> {
        if self.prompt.mark && io::IsTerminal::is_terminal(&io::stderr()) {
            io::stderr().write_all(b"\x1b]133;D\x07")?;
        }
        Ok(())
    }

    // Start the next frame on the current row with the complete prompt.
    fn restart(&mut self) {
        self.row = 0;
        self.prompt.retained = 0;
        self.prompt.pending_mark = self.prompt.mark;
        self.tail = None;
        self.view.invalidate();
    }

    // Erase the frame, including prompt lines that a resize left in place.
    fn erase(&mut self) -> io::Result<()> {
        self.row += std::mem::take(&mut self.prompt.retained);
        self.tail = None;
        self.view.invalidate();
        self.draw("", "", 0, "")?;
        self.prompt.pending_mark = self.prompt.mark;
        Ok(())
    }

    fn list_choices(
        &mut self,
        prompt: &str,
        text: &str,
        result: &complete::Completion,
        session: &Session,
        kinds: &mut Vec<complete::Kind>,
        keys: &mut Keys,
    ) -> io::Result<()> {
        self.frame(prompt, text, text.len(), "");
        self.output.push_str("\r\n");
        let (query, paginate) = session.bindings.listing_limits();
        let n = result.choices.len();
        self.restart();
        if query > 0 && n >= query {
            self.output
                .push_str(&format!("Display all {n} possibilities? (y or n) "));
            io::stderr().write_all(self.output.as_bytes())?;
            self.output.clear();
            let answer = keys.get()?;
            io::stderr().write_all(b"\r\n")?;
            if !matches!(answer, Some(b'y' | b'Y' | b' ')) {
                if let Some(b) = answer
                    && !matches!(b, b'n' | b'N' | 7 | 3 | b'\r' | b'\n')
                {
                    keys.unread(&[b]);
                }
                return Ok(());
            }
        }
        let styles = listing::Styles::new(session);
        let lazy = paginate && n >= LAZY_LIST_MIN && styles.decorated() && kinds.len() != n;
        if !lazy && styles.decorated() && kinds.len() != n {
            *kinds = result.kinds(session);
        }
        let skip = result.label_start();
        let row = |i: usize| {
            styles
                .row(result, i, || {
                    if lazy {
                        result.kind(i, session)
                    } else {
                        kinds[i]
                    }
                })
                .trim_parent(skip)
        };
        // Reserve one mark per cell before looking up visible files.
        let widths: Vec<_> = (0..n)
            .map(|i| {
                if lazy {
                    styles
                        .row(result, i, || complete::Kind::Command)
                        .trim_parent(skip)
                        .width()
                } else {
                    row(i).width()
                }
            })
            .collect();
        let cell = widths.iter().max().copied().unwrap_or(0) + 2;
        let cols = ((self.width + 2) / cell).max(1);
        let height = self.height.saturating_sub(1).max(1);
        let mut used = 0;
        for (i, width) in widths.into_iter().enumerate() {
            let item = row(i);
            let width = if lazy { item.width() } else { width };
            if i % cols == 0 {
                if i > 0 {
                    self.output.push_str("\r\n");
                }
                let lines = width.div_ceil(self.width + 1).max(1);
                if paginate && used > 0 && used + lines > height {
                    self.output.push_str("--More--");
                    io::stderr().write_all(self.output.as_bytes())?;
                    self.output.clear();
                    let answer = keys.get()?;
                    io::stderr().write_all(b"\r\x1b[K")?;
                    if !matches!(answer, Some(b' ' | b'\r' | b'\n' | b'y' | b'Y')) {
                        // Keep paste openers, UTF-8 and arrow sequences intact.
                        if let Some(b) = answer
                            && !matches!(b, b'q' | b'Q' | b'n' | b'N' | 7 | 3)
                        {
                            keys.unread(&[b]);
                        }
                        break;
                    }
                    used = 0;
                }
                used += lines;
            }
            item.draw(&mut self.output, usize::MAX, false);
            if i + 1 < n && (i + 1) % cols != 0 {
                self.output.extend(std::iter::repeat_n(
                    ' ',
                    if n <= cols { 2 } else { cell - width },
                ));
            }
        }
        self.output.push_str("\r\n");
        io::stderr().write_all(self.output.as_bytes())?;

        Ok(())
    }

    fn new(size: Option<(u16, u16)>) -> Self {
        let (rows, columns) = size
            .or_else(|| crate::interactive::terminal_size(libc::STDERR_FILENO))
            .unwrap_or_default();
        Self {
            output: String::new(),
            row: 0,
            tail: None,
            height: if rows == 0 { 24 } else { usize::from(rows) },
            view: Default::default(),
            syntax: Default::default(),
            prompt: Default::default(),
            column: 0,
            end_row: 0,
            had_hint: false,
            windowed: false,
            width: usable_columns(columns),
        }
    }

    fn preview(&self) -> Self {
        let mut screen = Self::new(Some((self.height as u16, (self.width + 1) as u16)));
        screen.syntax = self.syntax.clone();
        screen.row = self.row;
        screen.column = self.column;
        screen.tail = self.tail;
        screen.windowed = self.windowed;
        screen.prompt.retained = self.prompt.retained;
        screen
    }

    fn resize(&mut self) {
        let Some((rows, cols)) = crate::interactive::terminal_size(libc::STDERR_FILENO) else {
            return;
        };
        if rows > 0 && cols > 0 {
            let width = usable_columns(cols);
            // A marked editor owns even the upper prompt rows. They may
            // have been clipped, so restore them on each width change.
            if width != self.width && self.prompt.mark {
                self.prompt.pending_mark = true;
            } else if width != self.width && !self.windowed {
                // A terminal may rewrap the earlier prompt lines, or clip them.
                // Leave those lines in place and redraw from the last one, so
                // that narrowing a window does not stack copies of the prompt.
                let above = self.prompt.rows_above(self.prompt.width);
                if above > 0 && self.row >= above {
                    self.row -= above;
                    // Every row ends in its own line break, so a terminal can
                    // split these rows but never join them.
                    self.prompt.retained = above;
                }
            }
            self.width = width;
            self.height = usize::from(rows);
            self.view.invalidate();
            self.tail = None;
        }
    }

    fn cancel(&mut self, prompt: &str, text: &str) -> io::Result<()> {
        self.frame(prompt, text, text.len(), "");
        self.output.push_str("^C\r\n");
        io::stderr().write_all(self.output.as_bytes())
    }
    fn can_append(&self, suffix: &str) -> bool {
        suffix.len() <= self.width
            && (suffix == "\n" || !suffix.chars().any(char::is_control))
            && self.row + 2 < self.height
    }

    fn move_short(&mut self, prompt: &str, text: &str, cursor: usize) -> io::Result<()> {
        use std::fmt::Write as _;
        self.output.clear();
        let prefix = &text[..cursor];
        let col = prompt.len() + prefix.len();
        let pos = if col < self.width
            && prompt
                .bytes()
                .chain(prefix.bytes())
                .all(|b| (32..127).contains(&b))
        {
            Position { row: 0, col }
        } else {
            let mut pos = self.prompt.draw(prompt, self.width, &mut self.output);
            draw_text(prefix, self.width, &mut self.output, &mut pos);
            self.output.clear();
            pos
        };
        if pos.row < self.row {
            let _ = write!(self.output, "\x1b[{}A", self.row - pos.row);
        }
        if pos.row > self.row {
            let _ = write!(self.output, "\x1b[{}B", pos.row - self.row);
        }
        self.output.push('\r');
        if pos.col > 0 {
            let _ = write!(self.output, "\x1b[{}C", pos.col);
        }
        self.row = pos.row;
        self.column = pos.col;
        self.tail = (cursor == text.len()).then_some(pos);
        io::stderr().write_all(self.output.as_bytes())
    }

    fn append(&mut self, text: &str, start: usize, mut pos: Position) -> io::Result<()> {
        self.view.invalidate();
        self.output.clear();
        self.syntax.draw(
            text,
            start..text.len(),
            self.width,
            &mut self.output,
            &mut pos,
        );
        self.end_row = pos.row;
        self.row = pos.row;
        self.column = pos.col;
        self.had_hint = false;
        self.tail = Some(pos);
        io::stderr().write_all(self.output.as_bytes())
    }

    fn draw(
        &mut self,
        prompt: &str,
        text: &str,
        cursor: usize,
        suggestion: &str,
    ) -> io::Result<()> {
        self.frame(prompt, text, cursor, suggestion);
        io::stderr().write_all(self.output.as_bytes())
    }

    fn frame(&mut self, prompt: &str, text: &str, cursor: usize, suggestion: &str) {
        self.syntax.prepare(text);
        if text.len().saturating_add(suggestion.len()) >= VIEWPORT_THRESHOLD
            || text.len() >= self.height
                && memchr::memchr_iter(b'\n', text.as_bytes())
                    .nth(self.height.saturating_sub(3))
                    .is_some()
            || suggestion.len() >= self.height
                && memchr::memchr_iter(b'\n', suggestion.as_bytes())
                    .nth(self.height.saturating_sub(3))
                    .is_some()
        {
            return self.window_frame(prompt, text, cursor, suggestion);
        }
        let out = &mut self.output;
        begin_redraw(out, self.row);
        let mut pos = self.prompt.paint(prompt, self.width, out);
        self.syntax.draw(text, 0..cursor, self.width, out, &mut pos);
        let caret = pos;
        self.syntax
            .draw(text, cursor..text.len(), self.width, out, &mut pos);
        if !suggestion.is_empty() {
            out.push_str("\x1b[2m");
            draw_text(suggestion, self.width, out, &mut pos);
            out.push_str("\x1b[0m");
        }
        if pos.row >= self.height {
            return self.window_frame(prompt, text, cursor, suggestion);
        }
        self.prompt.pending_mark = false;
        self.view.invalidate();
        self.windowed = false;
        if pos.row != caret.row || pos.col != caret.col {
            if pos.row > caret.row {
                let _ =
                    std::fmt::Write::write_fmt(out, format_args!("\x1b[{}A", pos.row - caret.row));
            }
            out.push('\r');
            if caret.col > 0 {
                let _ = std::fmt::Write::write_fmt(out, format_args!("\x1b[{}C", caret.col));
            }
        }
        self.tail = (cursor == text.len() && suggestion.is_empty()).then_some(caret);
        self.row = caret.row;
        self.column = caret.col;
        self.end_row = pos.row;
        self.had_hint = !suggestion.is_empty();
    }
}

fn control_glyph(c: char) -> [char; 2] {
    [
        '^',
        if c.is_ascii() {
            ((c as u8) ^ 64) as char
        } else {
            '?'
        },
    ]
}

fn push_visible(out: &mut String, text: &str) {
    if text.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        out.push_str(text);
        return;
    }
    for c in text.chars() {
        if c.is_control() {
            out.extend(control_glyph(c));
        } else {
            out.push(c);
        }
    }
}

fn begin_redraw(out: &mut String, row: usize) {
    use std::fmt::Write;
    out.clear();
    out.push('\r');
    if row != 0 {
        let _ = write!(out, "\x1b[{row}A");
    }
    out.push_str("\x1b[J");
}

fn draw_prompt(prompt: &str, width: usize, out: &mut String, pos: &mut Position) {
    // Plain prompts fit in the current row in the common case.
    if prompt.len() <= width.saturating_sub(pos.col)
        && prompt.bytes().all(|b| (b' '..=b'~').contains(&b))
    {
        out.push_str(prompt);
        pos.col += prompt.len();
        return;
    }
    // A line that ends in the prompt may fill the last column: the carriage
    // return cancels the delayed wrap. Rulers and right-aligned themes do this.
    let last = prompt.len() - memchr::memrchr2(b'\n', b'\r', prompt.as_bytes()).unwrap_or(0);
    let mut escape = 0;
    let mut hidden = false;
    let mut remaining = prompt;
    while let Some(c) = remaining.chars().next() {
        let width = width + usize::from(width > 1 && remaining.len() > last);
        if !hidden && escape == 0 && !c.is_control() {
            let end = remaining.find(char::is_control).unwrap_or(remaining.len());
            draw_text(&remaining[..end], width, out, pos);
            remaining = &remaining[end..];
            continue;
        }
        remaining = &remaining[c.len_utf8()..];
        match c {
            '\x01' => {
                hidden = true;
                continue;
            }
            '\x02' => {
                hidden = false;
                continue;
            }
            _ if hidden => {
                out.push(c);
                continue;
            }
            _ => {}
        }
        if escape != 0 || c == '\x1b' {
            out.push(c);
            escape = match (escape, c) {
                (0, _) => 1,
                (1, '[') => 2,
                (1, ']' | 'P' | 'X' | '^' | '_') => 3,
                (1 | 5, ' '..='/') => 5,
                (2, '@'..='~') | (3, '\x07') | (4, '\\') => 0,
                (3 | 4, '\x1b') => 4,
                (2, _) => 2,
                (3 | 4, _) => 3,
                _ => 0,
            };
        } else {
            draw_char(c, width, out, pos, true);
        }
    }
}

// Reserve the last physical column for terminals with delayed wrapping.
fn usable_columns(columns: u16) -> usize {
    if columns == 0 {
        79
    } else {
        usize::from(columns.saturating_sub(1).max(1))
    }
}

// Round a proposed SGR or incremental-draw edge up to a whole grapheme.
fn paint_boundary(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    if at == 0 || at == bytes.len() {
        return at;
    }
    let left = bytes[at - 1];
    let right = bytes[at];
    if left.is_ascii() && right.is_ascii() {
        return at + usize::from(left == b'\r' && right == b'\n');
    }
    let mut cursor = GraphemeCursor::new(at, bytes.len(), true);
    if cursor.is_boundary(text, 0).unwrap() {
        at
    } else {
        cursor
            .next_boundary(text, 0)
            .unwrap()
            .unwrap_or(bytes.len())
    }
}

fn draw_text(mut text: &str, width: usize, out: &mut String, pos: &mut Position) {
    while !text.is_empty() {
        let mut n = text
            .bytes()
            .take_while(|b| (b' '..=b'~').contains(b))
            .count();
        if n != 0 && text.as_bytes().get(n).is_some_and(|b| !b.is_ascii()) {
            // A following combining mark or keycap can widen the final ASCII cell.
            n -= 1;
        }
        if n == 0 {
            let cluster = text.graphemes(true).next().unwrap();
            if cluster.starts_with(char::is_control) {
                for c in cluster.chars() {
                    draw_char(c, width, out, pos, false);
                }
            } else {
                let cells = cluster.width();
                if cells > width {
                    draw_char('?', width, out, pos, false);
                    text = &text[cluster.len()..];
                    continue;
                }
                if pos.col + cells > width {
                    out.push_str("\r\n");
                    pos.row += 1;
                    pos.col = 0;
                }
                out.push_str(cluster);
                pos.col += cells;
            }
            text = &text[cluster.len()..];
        } else {
            let (mut ascii, rest) = text.split_at(n);
            while !ascii.is_empty() {
                if pos.col == width {
                    out.push_str("\r\n");
                    pos.row += 1;
                    pos.col = 0;
                }
                let take = ascii.len().min(width - pos.col);
                out.push_str(&ascii[..take]);
                pos.col += take;
                ascii = &ascii[take..];
            }
            text = rest;
        }
    }
}

fn draw_char(c: char, width: usize, out: &mut String, pos: &mut Position, trusted: bool) {
    if c == '\n' {
        out.push_str("\r\n");
        pos.row += 1;
        pos.col = 0;
        return;
    }
    if c == '\r' && trusted {
        out.push('\r');
        pos.col = 0;
        return;
    }
    if trusted && c == '\t' {
        for _ in 0..(8 - pos.col % 8) {
            draw_char(' ', width, out, pos, true);
        }
        return;
    }
    if c.is_control() {
        if trusted && c == '\x07' {
            out.push(c);
            return;
        }
        if width == 1 {
            draw_char('?', width, out, pos, true);
            return;
        }
        for ch in control_glyph(c) {
            draw_char(ch, width, out, pos, true);
        }
        return;
    }
    let mut cells = c.width().unwrap_or(0);
    let c = if cells > width {
        cells = 1;
        '?'
    } else {
        c
    };
    if pos.col + cells > width {
        out.push_str("\r\n");
        pos.row += 1;
        pos.col = 0;
    }
    out.push(c);
    pos.col += cells;
}

// Keep the mark at a valid byte boundary after an edit. Bindings expose scalar indices.
fn mark_offset(text: &str, mark: usize) -> usize {
    let mut point = mark.min(text.len());
    while !text.is_char_boundary(point) {
        point += 1;
    }
    point
}

fn char_offset(s: &str, n: usize) -> usize {
    if n >= s.len() {
        return s.len();
    }
    if s.as_bytes()[..n].is_ascii() {
        return n;
    }
    if n > s.len() / 2 {
        let distance = s.chars().count().saturating_sub(n);
        return distance
            .checked_sub(1)
            .and_then(|back| s.char_indices().rev().nth(back))
            .map_or(s.len(), |(i, _)| i);
    }
    s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)
}
// An overwrite replaces complete displayed characters on both sides.
fn overwrite_end(text: &str, cursor: usize, inserted: &str, overwrite: bool) -> usize {
    if !overwrite || cursor == text.len() {
        return cursor;
    }
    let at = &text[cursor..];
    let count = if inserted.is_ascii() && !inserted.as_bytes().contains(&b'\r') {
        inserted.len()
    } else {
        inserted.graphemes(true).count()
    };
    if let Some(prefix) = at.as_bytes().get(..=count)
        && prefix.is_ascii()
        && !prefix.contains(&b'\r')
    {
        return cursor + count;
    }
    cursor
        + at.grapheme_indices(true)
            .nth(count)
            .map_or(at.len(), |(i, _)| i)
}

fn word_start(s: &str, mut i: usize) -> usize {
    for alnum in [false, true] {
        while i > 0 {
            let j = previous(s, i);
            if s[j..i].starts_with(char::is_alphanumeric) != alnum {
                break;
            }
            i = j;
        }
    }
    i
}
fn word_end(s: &str, mut i: usize) -> usize {
    for alnum in [false, true] {
        while i < s.len() {
            if s[i..].starts_with(char::is_alphanumeric) != alnum {
                break;
            }
            i = next(s, i);
        }
    }
    i
}
#[derive(Clone, Default)]
pub(crate) struct KillRing {
    selected: usize,
    entries: std::collections::VecDeque<String>,
}
impl KillRing {
    fn selected(&self) -> Option<&String> {
        self.entries.get(self.selected)
    }

    fn entry(&mut self, continuing: bool) -> &mut String {
        self.selected = 0;
        if self.entries.is_empty() || !continuing {
            const MAX_ENTRIES: usize = 16;
            if self.entries.len() == MAX_ENTRIES {
                self.entries.pop_back();
            }
            self.entries.push_front(String::new());
        }
        self.entries.front_mut().unwrap()
    }

    fn finish_kill(&mut self) {
        let newest = self.entries.front_mut().unwrap();
        if newest.capacity() > 64 * 1024 && newest.len() < newest.capacity() / 4 {
            newest.shrink_to_fit();
        }
        let mut bytes: usize = self.entries.iter().map(String::capacity).sum();
        // Even a single large kill must be available in full for the next yank.
        while bytes > 4 * 1024 * 1024 && self.entries.len() > 1 {
            bytes -= self.entries.pop_back().unwrap().capacity();
        }
    }
}

pub enum Start<'a> {
    // When marked, tell the caller if an external editor already opened
    // the command region before returning a line for execution.
    Command(String, Option<correction::Watch>, Option<&'a mut bool>),
    Read { initial: &'a str, files_only: bool },
}

#[derive(Clone, Copy)]
struct LineView<'a> {
    prompt: &'a str,
    text: &'a str,
    cursor: usize,
}

#[derive(Default)]
struct EditorState {
    undo: Undo,
    history_check: history_hint::HistoryCheck,
    scratch: String,
    overwrite: bool,
    killing: bool,
    yank: Option<usize>,
    motion: bool,
    // First affected byte and the previous caret. A single deletion ends
    // at the new caret, an insertion advances it beyond the affected byte.
    middle: Option<(usize, usize)>,
    appended: Option<usize>,
    erased: Option<usize>,
    last_argument: Option<(usize, bool)>,
}

impl EditorState {
    fn insert(
        &mut self,
        keys: &mut Keys,
        first: u8,
        session: &Session,
        text: &mut String,
        cursor: &mut usize,
    ) -> io::Result<Option<usize>> {
        if *cursor == text.len() {
            let start = *cursor;
            keys.append_burst(first, session, text)?;
            self.undo
                .record(text, start..start, text.len() - start, start, true);
            *cursor = text.len();
            return Ok(Some(start));
        }
        self.scratch.clear();
        keys.append_burst(first, session, &mut self.scratch)?;
        let inserted = &self.scratch;
        let end = overwrite_end(text, *cursor, inserted, self.overwrite);
        self.undo
            .record(text, *cursor..end, inserted.len(), *cursor, true);
        text.replace_range(*cursor..end, inserted);
        *cursor += inserted.len();
        Ok(None)
    }

    fn render_frame(
        &mut self,
        screen: &mut Screen,
        line: LineView<'_>,
        hint: &str,
        searching: bool,
        replaying: bool,
        session: &Session,
    ) -> io::Result<()> {
        let LineView {
            prompt,
            text,
            cursor,
        } = line;
        let moving = std::mem::take(&mut self.motion);
        let middle = self.middle.take();
        if replaying {
            self.appended = None;
            self.erased = None;
        } else if moving
            && !screen.windowed
            && !screen.had_hint
            && hint.is_empty()
            && !searching
            && text.len() < VIEWPORT_THRESHOLD
            && !text.contains('\n')
        {
            screen.move_short(prompt, text, cursor)?;
        } else if let Some((start, old_cursor)) = middle
            && !searching
            && hint.is_empty()
            && !screen.had_hint
            && !screen.windowed
            && screen.row == 0
            && screen.end_row == 0
            && cursor < text.len()
            && text.len() < VIEWPORT_THRESHOLD
            && prompt.len() + text.len() + usize::from(start == cursor) < screen.width
            && screen.column == prompt.len() + old_cursor
            && prompt
                .bytes()
                .chain(text.bytes())
                .all(|b| (32..127).contains(&b))
            && screen.syntax.can_edit(text, start, cursor)
        {
            use std::fmt::Write as _;
            screen.output.clear();
            if old_cursor != start {
                screen.output.push('\x08');
            }
            if cursor - start <= 1 && screen.syntax.can_shift(start) {
                if cursor == start {
                    screen.output.push_str("\x1b[P");
                } else {
                    screen.output.push_str("\x1b[@");
                    screen.output.push_str(&text[start..cursor]);
                }
            } else {
                screen.output.push_str("\x1b[J");
                let mut pos = Position {
                    row: 0,
                    col: prompt.len() + start,
                };
                screen.syntax.draw(
                    text,
                    start..text.len(),
                    screen.width,
                    &mut screen.output,
                    &mut pos,
                );
                let _ = write!(screen.output, "\x1b[{}D", text.len() - cursor);
            }
            screen.column = prompt.len() + cursor;
            screen.view.invalidate();
            screen.tail = None;
            io::stderr().write_all(screen.output.as_bytes())?;
        } else if let Some(start) = self.appended.take()
            && cursor == text.len()
            && !searching
            && screen.can_append(&text[start..])
            && paint_boundary(text, start) == start
            && (!screen.had_hint && hint.is_empty()
                || !screen.windowed && text.len().saturating_add(hint.len()) < VIEWPORT_THRESHOLD)
            && (screen.had_hint || screen.tail.is_some())
            && screen.syntax.can_append(text, start)
        {
            if screen.had_hint || !hint.is_empty() {
                screen.output.clear();
                if screen.had_hint {
                    screen.output.push_str("\x1b[J");
                }
                let mut caret = Position {
                    row: screen.row,
                    col: screen.column,
                };
                screen.syntax.draw(
                    text,
                    start..text.len(),
                    screen.width,
                    &mut screen.output,
                    &mut caret,
                );
                if !hint.is_empty() {
                    screen.output.push_str("\x1b[2m");
                    let mut end = caret;
                    draw_text(hint, screen.width, &mut screen.output, &mut end);
                    if end.row >= screen.height {
                        return screen.draw(prompt, text, cursor, hint);
                    }
                    screen.output.push_str("\x1b[0m");
                    viewport::move_to(&mut screen.output, end, caret);
                }
                screen.tail = hint.is_empty().then_some(caret);
                screen.had_hint = !hint.is_empty();
                screen.row = caret.row;
                screen.column = caret.col;
                screen.view.invalidate();
                io::stderr().write_all(screen.output.as_bytes())?;
            } else if let Some(pos) = screen.tail {
                screen.append(text, start, pos)?;
            }
        } else if let Some(cells) = self.erased.take()
            && !screen.windowed
            && let Some(mut pos) = screen.tail
            && cells < pos.col
            && cursor == text.len()
            && hint.is_empty()
            && !searching
            && screen.syntax.can_erase(text)
        {
            pos.col -= cells;
            screen.tail = Some(pos);
            screen.column = pos.col;
            screen.view.invalidate();
            screen.output.clear();
            let _ =
                std::fmt::Write::write_fmt(&mut screen.output, format_args!("\x1b[{cells}D\x1b[K"));
            io::stderr().write_all(screen.output.as_bytes())?;
        } else {
            if !searching {
                screen.syntax.prime_command(text, session);
            }
            screen.draw(prompt, text, cursor, hint)?;
        }
        Ok(())
    }
}

#[cold]
fn read_trap(
    term: &mut Option<Terminal>,
    session: &mut Session,
    status: u8,
    screen: &mut Screen,
    recall: &mut recall::Recall,
) -> io::Result<Option<Input>> {
    // A handler may run another terminal program, including a nested read.
    drop(term.take());
    screen.handoff()?;
    let flow = {
        let _deadline = crate::input_deadline(None);
        crate::traps::dispatch(session, status)
    };
    screen.finish_handoff()?;
    if !matches!(flow, crate::Flow::Continue(_)) {
        return Ok(Some(Input::Control(flow)));
    }
    screen.syntax.refresh(session);
    // A handler may clear or replace the history table while editing.
    *recall = recall::Recall::new(session.history_lines().len());
    *term = Some(Terminal::enter(session)?);
    screen.restart();
    screen.resize();
    Ok(None)
}

// A key sequence or a paste can be interrupted after consuming some bytes.
// Return None to retry that same operation, retaining its decoder state.
#[cold]
fn read_interrupted(
    term: &mut Option<Terminal>,
    session: &mut Session,
    status: u8,
    recall: &mut recall::Recall,
    keys: &mut Keys,
    screen: &mut Screen,
    prompts: (&str, LineView<'_>),
) -> io::Result<Option<Input>> {
    let (prompt, line) = prompts;
    if let Some(signal) = keys.canceled_paste
        && keys.discard_end.is_none()
    {
        if session.traps.terminal_pending()
            && let Some(outcome) = read_trap(term, session, status, screen, recall)?
        {
            return Ok(Some(outcome));
        }
        screen.cancel(prompt, line.text)?;
        return Ok(Some(Input::PasteCanceled(signal)));
    }
    if RESIZED.swap(false, std::sync::atomic::Ordering::Relaxed) {
        screen.resize();
    } else if session.traps.terminal_pending() {
        if let Some(outcome) = read_trap(term, session, status, screen, recall)? {
            return Ok(Some(outcome));
        }
    } else {
        // A second Ctrl-C stops waiting for an abandoned paste.
        keys.discard_end = None;
        screen.cancel(prompt, line.text)?;
        return Ok(Some(Input::Cancel));
    }
    screen.draw(line.prompt, line.text, line.cursor, "")?;
    Ok(None)
}

pub fn line(
    prompt: &str,
    history: &mut History,
    session: &mut Session,
    status: u8,
    start: Start<'_>,
    primary_prompt: bool,
    terminal_size: Option<(u16, u16)>,
) -> io::Result<Input> {
    history.begin_edit();
    bindings::initialize(session);
    session.bindings.map = if session.vi {
        Keymap::Insert
    } else {
        Keymap::Emacs
    };
    let mut term = Some(Terminal::enter(session)?);
    let mut keys = Keys::new(std::mem::take(&mut session.editor_queue));
    let mut edit = EditorState::default();
    let mut mark = 0usize;
    let mut screen = Screen::new(terminal_size);
    let (mut text, read, mut watch, command_started) = match start {
        Start::Command(initial, watch, started) => {
            screen.prompt.mark = started.is_some();
            screen.prompt.pending_mark = screen.prompt.mark;
            (initial, None, watch, started)
        }
        Start::Read {
            initial,
            files_only,
        } => (initial.to_owned(), Some(files_only), None, None),
    };
    screen.syntax.command_prompt = read.is_none() && primary_prompt;
    screen.syntax.refresh(session);
    let mut cursor = text.len();
    let mut vi = vi::State::default();
    let mut recall = recall::Recall::new(session.history_lines().len());
    let mut token_recall = None;
    let mut search: Option<ReverseSearch> = None;
    let mut search_prompt = String::new();
    let mut pending_match: Option<Box<(ReverseSearch, String, u64)>> = None;
    let mut last_tab = false;
    let mut tab_preview = None;
    let mut menu: Option<(complete::Completion, String, usize, usize)> = None;
    let mut suppress_hint = false;
    let mut ambiguous_tab = false;
    let mut correction = None::<String>;
    let mut remaining_inline = None;
    let mut blink = false;
    let mut replaying = false;
    let mut view = View::Unread;
    if read.is_none() && keys.queued.is_empty() {
        history.prepare_search(session, &|| poll_readable(0, 0));
    }
    'editing: loop {
        if session.traps.terminal_pending() {
            view = View::Unread;
            correction = None;
            edit.history_check = Default::default();
            token_recall = None;
            remaining_inline = None;
            tab_preview = None;
            menu = None;
            last_tab = false;
            watch = None;
            edit.middle = None;
            if let Some(outcome) = read_trap(&mut term, session, status, &mut screen, &mut recall)?
            {
                session.editor_queue = std::mem::take(&mut keys.queued);
                return Ok(outcome);
            }
        }
        if RESIZED.swap(false, std::sync::atomic::Ordering::Relaxed) {
            // A queued edit can still describe the previous geometry.
            edit.middle = None;
            edit.motion = false;
            edit.appended = None;
            edit.erased = None;
            screen.resize();
        }
        if let Some(state) = &mut search {
            state.refresh_history(session, &mut view, &mut text, &mut cursor);
        }
        // Preserve the raw anchor across packets; round only when accessing text.
        mark = mark.min(text.len());
        if session.bindings.map == Keymap::Command && !text.is_empty() {
            cursor = cursor.min(previous(&text, text.len()));
        }
        // Apply already visible typeahead to the completion before repainting.
        // A custom binding or control key must see the settled line first.
        // An unambiguous queued Enter can paint the draft and newline
        // together in submit. Keep normal dispatch for user bindings.
        replaying = replaying && keys.can_replay(session)
            || read.is_none()
                && search.is_none()
                && edit.appended.is_some()
                && session.bindings.map == Keymap::Emacs
                && keys.queued.front().is_some_and(|&b| {
                    matches!(b, b'\r' | b'\n') && !session.bindings.custom_start(b)
                });
        let show_hint = !suppress_hint
            && menu.is_none()
            && !replaying
            && !last_tab
            && !recall.on_match(session.history_lines().len())
            && read.is_none()
            && search.is_none()
            && cursor == text.len()
            && !text.is_empty();
        let missing = history.last_missing.clone();
        let hint = if let Some(ref line) = correction {
            line.as_str()
        } else if show_hint {
            history
                .suggestion(
                    session.history.as_deref(),
                    &text,
                    view != View::Unread,
                    || false,
                )
                .filter(|suffix| {
                    edit.history_check.cached(&text, suffix, missing.as_deref()) == Some(true)
                })
                .unwrap_or_default()
        } else {
            ""
        };
        let visible_prompt = if let Some(search) = &search {
            search.prompt(screen.width, &mut search_prompt);
            &search_prompt
        } else {
            if !search_prompt.is_empty() && !replaying {
                // The terminal still shows the search prompt, even when
                // the key that ended the search only moved the cursor.
                search_prompt.clear();
                edit.motion = false;
                edit.middle = None;
                edit.appended = None;
                edit.erased = None;
            }
            prompt
        };
        // A signal can interrupt any part of one input operation. Retry that
        // operation with its consumed bytes intact after running a read handler.
        macro_rules! read_key {
            ($operation:expr) => {
                read_key!($operation, continue)
            };
            ($operation:expr, $retry:expr) => {
                loop {
                    match $operation {
                        Ok(value) => break value,
                        Err(error) => {
                            let result = if error.kind() == io::ErrorKind::Interrupted {
                                let line = LineView {
                                    prompt: visible_prompt,
                                    text: &text,
                                    cursor,
                                };
                                if session.traps.terminal_pending() {
                                    view = View::Unread;
                                    correction = None;
                                    edit.history_check = Default::default();
                                    token_recall = None;
                                    watch = None;
                                }
                                match read_interrupted(
                                    &mut term,
                                    session,
                                    status,
                                    &mut recall,
                                    &mut keys,
                                    &mut screen,
                                    (prompt, line),
                                ) {
                                    Ok(None) => $retry,
                                    Ok(Some(input)) => Ok(input),
                                    Err(error) => Err(error),
                                }
                            } else {
                                Err(error)
                            };
                            return keys.finish_failed_read(session, result);
                        }
                    }
                }
            };
        }
        let needs_hint = hint.is_empty();
        let vi_searching = search.as_ref().is_some_and(|s| s.vi_direction.is_some());
        edit.render_frame(
            &mut screen,
            LineView {
                prompt: visible_prompt,
                text: if vi_searching { "" } else { &text },
                cursor: if vi_searching { 0 } else { cursor },
            },
            hint,
            search.is_some(),
            replaying,
            session,
        )?;
        if std::mem::take(&mut blink)
            && keys.queued.is_empty()
            && !poll_readable(0, 0)
            && let Some(open) = matching_opener(&text, cursor)
        {
            screen.draw(visible_prompt, &text, open, hint)?;
            poll_readable(0, 500);
            screen.draw(visible_prompt, &text, cursor, hint)?;
        }
        if let Some(search) = &mut search {
            let failed = search.failed;
            let found = search.update(&text, history, session, &mut view, &|| keys.input_pending());
            if found.is_some() || failed != search.failed {
                if let Some(found) = found {
                    if !search.query.is_empty() {
                        crate::session::copy_text(&mut history.last_search, &search.query);
                    }
                    text = found;
                    cursor = text.len();
                }
                if failed != search.failed {
                    continue;
                }
                screen.draw(visible_prompt, &text, cursor, "")?;
            }
        }
        if let Some(probe) = watch.take()
            && text.is_empty()
            && !keys.input_pending()
            && session
                .scalar_setting("TONARI_COMMAND_CORRECTION")
                .as_deref()
                != Some("0")
        {
            correction = probe.suggestion(session, || keys.input_pending());
            if correction.is_some() {
                continue;
            }
        }
        if show_hint {
            // Give the terminal a chance to deliver the next packet before
            // starting a history or completion search for this prefix.
            #[cfg(target_os = "linux")]
            if needs_hint && keys.queued.is_empty() {
                std::thread::yield_now();
            }
            let input_ready = || keys.input_pending();
            if needs_hint
                && history.ensure(session, &mut view, &input_ready)
                && let Some(hint) =
                    edit.history_check
                        .select(history, session, &mut view, &text, &input_ready)
            {
                screen.draw(visible_prompt, &text, cursor, hint)?;
            }
        }
        let mut continuation: Option<complete::inline::Hint> = remaining_inline.take();
        let mut deferred = None;
        let mut inline_hint = if show_hint
            && primary_prompt
            && !screen.had_hint
            && !last_tab
            && !session.bindings.disable_completion
        {
            let waiting = || {
                keys.input_pending()
                    || crate::traps::input_interrupted()
                    || RESIZED.load(std::sync::atomic::Ordering::Relaxed)
            };
            if let Some(hint) = &mut continuation
                && hint.recheck(&waiting)
            {
                continuation
            } else {
                deferred = continuation;
                session
                    .passive_lookup(|| complete::inline::suffix(&text, session, &waiting))
                    .flatten()
            }
        } else {
            None
        };
        let recolor = search.is_none()
            && !replaying
            && !text.is_empty()
            && screen.syntax.verify(&text, session, screen.had_hint, &|| {
                keys.input_pending() || crate::traps::input_interrupted()
            });
        if let Some(suffix) = &inline_hint {
            screen.draw(visible_prompt, &text, cursor, suffix.visible())?;
        } else if recolor {
            let suffix = if screen.had_hint {
                correction
                    .as_deref()
                    .or_else(|| {
                        history
                            .displayed(session.history_lines())
                            .and_then(|line| line.strip_prefix(&text))
                    })
                    .unwrap_or("")
            } else {
                ""
            };
            screen.draw(visible_prompt, &text, cursor, suffix)?;
        }
        if crate::interrupted() {
            screen.cancel(prompt, &text)?;
            return Ok(Input::Cancel);
        }
        if session.editor_discard_paste.is_some() {
            io::stderr().write_all(
                b"\r\nPaste canceled. Press Ctrl-C again if the paste has stopped.\r\n",
            )?;
            keys.discard_end = session.editor_discard_paste.take();
            read_key!(keys.discard_paste());
            screen.draw(visible_prompt, &text, cursor, "")?;
        }
        let page = tab_preview.as_ref().filter(|_| !keys.input_pending());
        let draw_page = |screen: &mut Screen, session: &Session| match page {
            Some(result) => picker::draw_choices(
                result,
                LineView {
                    prompt: visible_prompt,
                    text: &text,
                    cursor,
                },
                session,
                screen,
            ),
            None => Ok(false),
        };
        let mut page_drawn = draw_page(&mut screen, session)?;
        if keys.queued.is_empty()
            && (session.has_pending_children()
                || session.jobs.notify && session.jobs.awaiting_notification())
        {
            let visible = correction
                .as_deref()
                .or_else(|| inline_hint.as_ref().map(complete::inline::Hint::visible))
                .or_else(|| {
                    screen
                        .had_hint
                        .then(|| history.displayed(session.history_lines()))
                        .flatten()?
                        .strip_prefix(&text)
                })
                .unwrap_or("")
                .to_owned();
            crate::wait_for_job_notice(session, |session| {
                screen.erase()?;
                session.jobs.report_changes(session.posix);
                screen.draw(visible_prompt, &text, cursor, &visible)?;
                page_drawn = draw_page(&mut screen, session)?;
                Ok(())
            })?;
        }
        let next_key = keys.get();
        if page_drawn {
            picker::clear_choices(&mut screen)?;
        }
        // At a key boundary the loop repaints the complete frame, including
        // hints. Mid-sequence reads still need read_interrupted's immediate
        // repaint before they resume waiting for the remaining bytes.
        if next_key
            .as_ref()
            .is_err_and(|e| e.kind() == io::ErrorKind::Interrupted)
            && RESIZED.load(std::sync::atomic::Ordering::Relaxed)
            && !session.traps.terminal_pending()
        {
            continue 'editing;
        }
        if next_key.is_err() && session.traps.terminal_pending() {
            tab_preview = None;
            menu = None;
            last_tab = false;
        }
        let Some(first) = read_key!(next_key, continue 'editing) else {
            session.editor_queue = std::mem::take(&mut keys.queued);
            return Ok(Input::End);
        };
        suppress_hint = false;
        let prior_menu = menu.take();
        let page = tab_preview.take();
        let after_ambiguous_tab = std::mem::take(&mut ambiguous_tab);
        // Ordinary committed text can bypass key-sequence and editing-action dispatch.
        if search.is_none() && unbound_text(first, session) {
            token_recall = None;
            correction = None;
            edit.killing = false;
            edit.yank = None;
            edit.last_argument = None;
            recall.edited(session.history_lines().len());
            let start = cursor;
            edit.appended =
                read_key!(edit.insert(&mut keys, first, session, &mut text, &mut cursor));
            // Replay can change the prefix without painting it, even when
            // the last edit happens at the previous screen column.
            if !replaying && !edit.overwrite && cursor > start && cursor < text.len() {
                edit.middle = Some((start, start));
            }
            if let Some(suffix) = inline_hint
                && screen.had_hint
                && edit.appended == Some(start)
            {
                // Defer any filesystem check until after echoing the key.
                remaining_inline = suffix.after_typing(&text[start..]);
            }
            blink = session.bindings.blink_matching_paren
                && matches!(&text.as_bytes()[start..cursor], b")" | b"]" | b"}");
            last_tab = false;
            continue;
        }
        let binding = if search.is_some()
            && session.bindings.map == Keymap::Command
            && first >= b' '
            && first != 127
        {
            Binding::Edit(Action::Insert)
        } else if search.is_some()
            && session.bindings.map == Keymap::Command
            && matches!(first, 8 | 127)
        {
            Binding::Edit(Action::Rubout)
        } else {
            read_key!(
                {
                    let decoded = keys.binding(first, session);
                    if decoded.is_err() && session.traps.terminal_pending() {
                        last_tab = false;
                    }
                    decoded
                },
                {
                    // A trap may have run in the middle of a multibyte binding.
                    if let Some(state) = &mut search {
                        state.refresh_history(session, &mut view, &mut text, &mut cursor);
                    }
                    continue;
                }
            )
        };
        // A motion queued with the edit can cancel the passive check.
        // Validate only on explicit acceptance, ignoring later typeahead.
        // Never substitute a different candidate the user hasn't seen.
        if !screen.had_hint
            && matches!(
                binding,
                // NextDirectory becomes ForwardWord on a nonempty line.
                Binding::Edit(
                    Action::Forward | Action::End | Action::ForwardWord | Action::NextDirectory
                )
            )
            && let Some(previous) = deferred
            && let Some(verified) = session
                .passive_lookup(|| {
                    complete::inline::suffix(&text, session, &|| {
                        crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
                            || crate::traps::input_interrupted()
                            || RESIZED.load(std::sync::atomic::Ordering::Relaxed)
                    })
                })
                .flatten()
            && verified.visible() == previous.visible()
        {
            screen.draw(visible_prompt, &text, cursor, verified.visible())?;
            inline_hint = Some(verified);
        }
        let accepting = search.is_none()
            && read.is_none()
            && session.bindings.map != Keymap::Command
            && cursor == text.len()
            && screen.had_hint;
        if !matches!(
            binding,
            Binding::Edit(Action::PreviousToken | Action::NextToken)
        ) {
            token_recall = None;
        }
        if let Some(line) = correction.take()
            && accepting
            && matches!(binding, Binding::Edit(Action::Forward | Action::End))
        {
            edit.undo.insert(&mut text, &mut cursor, &line);
            continue;
        }
        let action = match binding {
            Binding::Removed if first == 27 && search.is_some() => {
                if search.as_ref().is_some_and(|s| s.vi_direction.is_some()) {
                    Action::Abort
                } else {
                    Action::End
                }
            }
            Binding::Removed => {
                suppress_hint = first == 27;
                last_tab = false;
                vi = vi::State::default();
                continue;
            }
            Binding::Macro(seq) => {
                if seq.is_empty() {
                    last_tab = false;
                }
                keys.expand_macro(&seq)?;
                continue;
            }
            Binding::Shell(command) => {
                last_tab = false;
                if let Some(mut state) = search.take() {
                    state.accept(
                        &mut text,
                        &mut cursor,
                        &mut edit.undo,
                        history,
                        session,
                        &mut view,
                    );
                }
                drop(term);
                screen.handoff()?;
                let flow = edit.execute_binding(
                    session,
                    &command,
                    status,
                    &mut text,
                    &mut cursor,
                    &mut mark,
                );
                screen.finish_handoff()?;
                screen.syntax.refresh(session);
                edit.last_argument = None;
                edit.killing = false;
                edit.yank = None;
                recall = recall::Recall::new(session.history_lines().len());
                view = View::Unread;
                edit.history_check = Default::default();
                if let crate::Flow::Exit(_) = flow {
                    session.editor_queue = std::mem::take(&mut keys.queued);
                    return Ok(Input::Control(flow));
                }
                term = Some(Terminal::enter(session)?);
                screen.restart();
                // A nested editor may have consumed the resize signal.
                screen.resize();
                continue;
            }
            Binding::Edit(a) => a,
        };
        let was_tab = std::mem::take(&mut last_tab);
        let reverse = matches!(
            action,
            Action::PrefixUp | Action::Up | Action::ReverseComplete
        );
        let filtering = matches!(action, Action::ForwardSearch | Action::Filter);
        let menu_key = matches!(action, Action::Menu | Action::MenuBack);
        let menu_back = action == Action::MenuBack;
        let select_page = was_tab
            && after_ambiguous_tab
            && (reverse
                || filtering
                || matches!(action, Action::Down | Action::PrefixDown | Action::Complete));
        if matches!(action, Action::ReverseComplete | Action::Filter) && !select_page {
            continue;
        }
        let action = if select_page || menu_key {
            Action::Complete
        } else {
            action
        };
        if !matches!(action, Action::Yank | Action::YankPop) {
            edit.yank = None;
        }
        if action != Action::LastArg {
            edit.last_argument = None;
        }
        let continuing_kill = edit.killing;
        if !matches!(
            action,
            Action::Kill
                | Action::WholeLine
                | Action::KillBack
                | Action::KillWord
                | Action::RubWord
                | Action::KillBackWord
                | Action::RubFilename
                | Action::Cut
                | Action::Copy
                | Action::Discard
        ) {
            edit.killing = false;
        }
        if action != Action::Insert {
            edit.undo.boundary();
        }
        let mut history_position = recall.position();
        let history_navigation = matches!(
            action,
            Action::Up
                | Action::Down
                | Action::ViFetch
                | Action::FirstHistory
                | Action::LastHistory
                | Action::PrefixUp
                | Action::PrefixDown
        ) || session.bindings.map == Keymap::Command
            && vi.is_count_key(action, first);
        let action = match action {
            Action::PrefixUp | Action::PrefixDown
                if read.is_none()
                    && search.is_none()
                    && !recall.on_match(session.history_lines().len())
                    && text.contains('\n')
                    && !keys.anchor_history =>
            {
                if let Some(point) =
                    editing::vertical_cursor(&text, cursor, action == Action::PrefixUp)
                {
                    cursor = point;
                    continue;
                }
                action
            }
            Action::PreviousDirectory | Action::NextDirectory
                if primary_prompt && text.is_empty() && search.is_none() =>
            {
                let result = session.revisit_directory(action == Action::NextDirectory);
                if !matches!(result, Ok(false)) {
                    screen.erase()?;
                    session.editor_queue = std::mem::take(&mut keys.queued);
                    return Ok(Input::Directory(result.map(|_| ())));
                }
                continue;
            }
            Action::PreviousDirectory => Action::BackWord,
            Action::NextDirectory => Action::ForwardWord,
            action => action,
        };
        // Keep editing a search hit cheap even with a large on-disk journal.
        if search.is_none()
            && (history_navigation
                || matches!(
                    action,
                    Action::Search
                        | Action::ForwardSearch
                        | Action::LastArg
                        | Action::ViSearch
                        | Action::ViRepeatSearch
                ))
            && let Some(hit) = pending_match.take()
        {
            let (state, line, revision) = *hit;
            if revision == session.history_revision() {
                session.load_initial_history();
                state.resume_recall(session, &line, &mut recall);
                history_position = recall.position();
            }
        }
        if (history_navigation && (session.vi || !recall.local_step(action, cursor))
            || recall.position() < session.history_lines().len()
                && matches!(
                    action,
                    Action::Search
                        | Action::ForwardSearch
                        | Action::HistoryExpand
                        | Action::MagicSpace
                )
            || matches!(
                action,
                Action::LastArg
                    | Action::ViSearch
                    | Action::ViRepeatSearch
                    | Action::PreviousToken
                    | Action::NextToken
            ))
            && read.is_none()
            && search.is_none()
            && session.initial_history.is_some()
        {
            session.load_initial_history();
            recall.prepend_history(session.history_lines().len());
            history_position = recall.position();
        }
        // LastArg uses the selected row even when editing ends a prefix search.
        if !history_navigation
            && search.is_none()
            && !matches!(action, Action::Search | Action::ForwardSearch)
        {
            recall.edited(session.history_lines().len());
        }
        if action == Action::ViRepeatSearch {
            if recall.search(
                session.history_lines(),
                &history.last_search,
                first != b'N',
                &mut text,
                &mut cursor,
            ) {
                edit.undo = Undo::default();
            }
            continue;
        }
        if matches!(
            action,
            Action::Search | Action::ForwardSearch | Action::ViSearch
        ) && search.is_none()
        {
            let mut state = ReverseSearch::new(&text, cursor, session);
            if action == Action::ViSearch {
                state.vi_direction = Some(first == b'/');
            } else if action == Action::ForwardSearch {
                state.set_origin(recall.position().saturating_add(1), true);
            } else if recall.position() < session.history_lines().len() {
                state.set_origin(recall.position().saturating_add(1), false);
            }
            search = Some(state);
            // Readline keeps the current draft until a nonempty query matches.
            continue;
        }
        if let Some(state) = search.as_mut() {
            if let Some(reverse) = state.vi_direction {
                match action {
                    Action::Accept => {
                        let query = if state.query.is_empty() {
                            &history.last_search
                        } else {
                            &state.query
                        };
                        if recall.search(
                            session.history_lines(),
                            query,
                            reverse,
                            &mut text,
                            &mut cursor,
                        ) {
                            edit.undo = Undo::default();
                        }
                        if !state.query.is_empty() {
                            crate::session::copy_text(&mut history.last_search, &state.query);
                        }
                        search = None;
                    }
                    Action::Abort => {
                        text = std::mem::take(&mut state.original);
                        cursor = state.original_cursor;
                        search = None;
                    }
                    Action::Insert | Action::Rubout | Action::Paste => {
                        read_key!(state.edit_query(
                            action,
                            first,
                            &mut keys,
                            session,
                            &mut |bytes| screen.paste_frame(visible_prompt, "", 0, bytes)
                        ));
                    }
                    _ => {}
                }
                continue;
            }
            match action {
                Action::Abort => {
                    text = std::mem::take(&mut state.original);
                    cursor = state.original_cursor;
                    search = None;
                    continue;
                }
                Action::Search
                | Action::ForwardSearch
                | Action::Rubout
                | Action::Insert
                | Action::Paste
                | Action::Complete => {
                    if matches!(action, Action::Search | Action::ForwardSearch)
                        && state.forward() != (action == Action::ForwardSearch)
                    {
                        if let Some(found) =
                            state.update(&text, history, session, &mut view, &|| false)
                        {
                            text = found;
                            cursor = text.len();
                        }
                        state.change_direction(action == Action::ForwardSearch, session, &text);
                        state.queue(None);
                        continue;
                    }
                    if matches!(action, Action::Search | Action::ForwardSearch)
                        && state.query.is_empty()
                        && !history.last_search.is_empty()
                    {
                        state.append_atomic(&history.last_search);
                        state.queue(None);
                        continue;
                    }
                    let shortest = read_key!(state.edit_query(
                        action,
                        first,
                        &mut keys,
                        session,
                        &mut |bytes| screen.paste_frame(visible_prompt, "", 0, bytes)
                    ));
                    if action == Action::Complete {
                        let mut selected_row = 0;
                        let mut filter = picker::Filter::new(true, state.query.len());
                        let selected = read_key!(picker::history(
                            &mut filter,
                            &mut state.query,
                            history,
                            session,
                            &mut keys,
                            &mut screen,
                            &mut selected_row,
                        ));
                        match selected {
                            Some(command) => {
                                edit.undo = Undo::default();
                                text = command;
                                cursor = text.len();
                            }
                            None => {
                                text = std::mem::take(&mut state.original);
                                cursor = state.original_cursor;
                            }
                        }
                        search = None;
                        last_tab = false;
                        continue;
                    }
                    state.queue(shortest);
                    cursor = text.len();
                    continue;
                }
                _ => {
                    let mut state = search.take().unwrap();
                    let matched = state.accept(
                        &mut text,
                        &mut cursor,
                        &mut edit.undo,
                        history,
                        session,
                        &mut view,
                    );
                    if history_navigation && read.is_none() {
                        session.load_initial_history();
                        if matched {
                            state.resume_recall(session, &text, &mut recall);
                        }
                    } else if matched
                        && !state.query.is_empty()
                        && action != Action::Accept
                        && read.is_none()
                    {
                        pending_match = Some(Box::new((
                            state.into_position(),
                            text.clone(),
                            session.history_revision(),
                        )));
                    }
                    if action == Action::Accept && !matched {
                        continue;
                    }
                }
            }
        }
        let mut vi_argument = None;
        if session.bindings.map == Keymap::Command
            && (action == Action::ViReplaceChar
                || action == Action::ViFind && !matches!(first, b';' | b','))
            && let Some(key) = read_key!(keys.get())
            && !matches!(key, 3 | 7 | 27)
        {
            vi_argument = read_key!(keys.character(key));
        }
        if session.bindings.map == Keymap::Command {
            let normal_kill = std::mem::replace(&mut edit.killing, continuing_kill);
            if let Some(moved) = vi.apply(
                (action, first),
                vi_argument,
                &mut text,
                &mut cursor,
                session,
                &mut edit,
            ) {
                edit.motion = moved;
                last_tab = false;
                continue;
            }
            edit.killing = normal_kill;
        }
        edit.motion = matches!(
            action,
            Action::Back
                | Action::BackWord
                | Action::ForwardWord
                | Action::Home
                | Action::End
                | Action::SwapMark
        ) || action == Action::Forward && (cursor < text.len() || !accepting);
        last_tab = false;
        let action = if action == Action::End && accepting {
            Action::Forward
        } else {
            action
        };
        match action {
            Action::Redraw => {
                screen.view.invalidate();
            }
            Action::Overwrite => edit.overwrite = !edit.overwrite,
            Action::Vi
            | Action::ViInsert
            | Action::ViAppend
            | Action::ViAppendEnd
            | Action::ViFirst => {
                session.vi = true;
                session.emacs = false;
                session.bindings.map = Keymap::Insert;
                cursor = match action {
                    Action::ViAppend => next(&text, cursor),
                    Action::ViAppendEnd => text.len(),
                    Action::ViFirst => text.len() - text.trim_start().len(),
                    _ => cursor,
                };
            }
            Action::EditAndExecute | Action::ViEditAndExecute => {
                drop(term);
                screen.handoff()?;
                let result = editing::edit_and_execute(
                    session,
                    text,
                    action == Action::ViEditAndExecute,
                    status,
                    keys.queued,
                );
                if let Some(started) = command_started {
                    if matches!(result, Input::Line(_)) {
                        *started = true;
                    } else {
                        screen.finish_handoff()?;
                    }
                }
                return Ok(result);
            }
            Action::ViCommand => {
                session.bindings.map = Keymap::Command;
                cursor = previous(&text, cursor);
            }
            Action::Emacs => {
                session.vi = false;
                session.emacs = true;
                session.bindings.map = Keymap::Emacs;
            }
            Action::Abort => {
                suppress_hint = true;
                io::stderr().write_all(b"\x07")?;
            }
            Action::Delete if text.is_empty() && first == 4 => {
                io::stderr().write_all(b"\r\n")?;
                session.editor_queue = std::mem::take(&mut keys.queued);
                return Ok(Input::End);
            }
            Action::Accept | Action::Comment => {
                if action == Action::Comment {
                    let prefix = session.bindings.comment_begin.as_deref().unwrap_or("#");
                    if text.contains('\n') {
                        let mut commented = String::with_capacity(text.len() + prefix.len());
                        for line in text.split_inclusive('\n') {
                            commented.push_str(prefix);
                            commented.push_str(line);
                        }
                        text = commented;
                    } else {
                        text.insert_str(0, prefix);
                    }
                }
                if action == Action::Comment
                    || visible_prompt != prompt
                    || replaying
                    || screen.tail.is_none()
                {
                    if replaying {
                        screen.syntax.prime_command(&text, session);
                    }
                    screen.frame(prompt, &text, text.len(), "");
                } else {
                    screen.output.clear();
                }
                term.as_mut().unwrap().submit(&mut screen.output)?;
                text.push('\n');
                session.editor_queue = std::mem::take(&mut keys.queued);
                return Ok(Input::Line(text));
            }
            Action::Home => cursor = 0,
            Action::End => cursor = text.len(),
            Action::ReverseComplete | Action::Filter | Action::Menu | Action::MenuBack => {
                unreachable!()
            }
            Action::Back => cursor = previous(&text, cursor),
            Action::Forward if !accepting => cursor = next(&text, cursor),
            Action::Delete => {
                let end = next(&text, cursor);
                if !replaying
                    && visible_prompt == prompt
                    && end == cursor + 1
                    && end < text.len()
                    && (32..127).contains(&text.as_bytes()[cursor])
                {
                    edit.middle = Some((cursor, cursor));
                }
                edit.undo.record(&text, cursor..end, 0, cursor, false);
                text.replace_range(cursor..end, "");
            }
            Action::Rubout => {
                let start = previous(&text, cursor);
                if cursor == text.len()
                    && cursor - start == 1
                    && text.as_bytes()[start].is_ascii_graphic()
                {
                    edit.erased = Some(1usize);
                } else if !replaying
                    && visible_prompt == prompt
                    && !edit.overwrite
                    && cursor < text.len()
                    && cursor == start + 1
                    && (32..127).contains(&text.as_bytes()[start])
                {
                    edit.middle = Some((start, cursor));
                }
                cursor = rubout(&mut text, cursor, edit.overwrite, Some(&mut edit.undo));
            }
            Action::Kill
            | Action::Discard
            | Action::KillBack
            | Action::RubWord
            | Action::KillBackWord
            | Action::WholeLine
            | Action::RubFilename
            | Action::KillWord
            | Action::Cut
            | Action::Copy => {
                cursor = edit.kill(action, &mut text, cursor, &mut mark, session);
                if read.is_none()
                    && text.is_empty()
                    && action != Action::Copy
                    && search.is_none()
                    && keys.pending_text(session)
                {
                    // Paint the replacement once. No part of the old draft
                    // is a valid prefix for the next incremental write.
                    screen.tail = None;
                    screen.had_hint = false;
                    replaying = true;
                }
            }
            Action::Undo | Action::ViUndo => {
                let count = if action == Action::ViUndo {
                    vi.take_count().max(1)
                } else {
                    1
                };
                for _ in 0..count {
                    if !edit.undo.apply(&mut text, &mut cursor) {
                        break;
                    }
                    mark = mark.min(text.len());
                }
                screen.view.invalidate();
            }
            Action::PreviousToken | Action::NextToken => {
                if read.is_none() && search.is_none() {
                    if token_recall.is_none() && action == Action::PreviousToken {
                        token_recall =
                            recall::Tokens::at(&text, cursor, session.history_lines().len());
                    }
                    if let Some(tokens) = &mut token_recall {
                        tokens.navigate(
                            action == Action::PreviousToken,
                            session,
                            &mut text,
                            &mut cursor,
                            &mut edit.undo,
                        );
                    }
                }
            }
            Action::LastArg => edit.insert_last_argument(
                session.history_lines(),
                history_position,
                &mut text,
                &mut cursor,
                &mut mark,
            ),
            Action::ViEof => {
                if text.is_empty() {
                    io::stderr().write_all(b"\r\n")?;
                    session.editor_queue = std::mem::take(&mut keys.queued);
                    return Ok(Input::End);
                }
                if visible_prompt != prompt || replaying || screen.tail.is_none() {
                    screen.frame(prompt, &text, text.len(), "");
                } else {
                    screen.output.clear();
                }
                term.as_mut().unwrap().submit(&mut screen.output)?;
                text.push('\n');
                session.editor_queue = std::mem::take(&mut keys.queued);
                return Ok(Input::Line(text));
            }
            Action::ViPut => {
                let count = vi.take_count().max(1);
                if let Some(value) = session.editor_kill.selected() {
                    let start = cursor;
                    if first == b'p' {
                        cursor = next(&text, cursor);
                    }
                    if edit.undo.vi_put(&mut text, &mut cursor, value, count) {
                        mark = cursor - value.len();
                        cursor = previous(&text, cursor);
                    } else {
                        cursor = start;
                    }
                }
            }
            Action::Yank => {
                if let Some(value) = session.editor_kill.selected() {
                    edit.yank = Some(cursor);
                    mark = cursor;
                    edit.undo.insert(&mut text, &mut cursor, value);
                }
            }
            Action::YankPop => {
                if let Some(start) = edit.yank
                    && !session.editor_kill.entries.is_empty()
                {
                    let next =
                        (session.editor_kill.selected + 1) % session.editor_kill.entries.len();
                    session.editor_kill.selected = next;
                    let value = &session.editor_kill.entries[next];
                    edit.undo.replace(&mut text, start..cursor, value, cursor);
                    cursor = start + value.len();
                }
            }
            Action::Mark => mark = cursor,
            Action::SwapMark => {
                let p = mark_offset(&text, mark);
                mark = cursor;
                cursor = p;
            }
            Action::BackWord => cursor = word_start(&text, cursor),
            Action::ForwardWord if !text.is_empty() && cursor == text.len() && screen.had_hint => {
                if let Some(suffix) = inline_hint {
                    edit.undo.insert(&mut text, &mut cursor, &suffix.accept());
                } else if let Some(line) = history.displayed(session.history_lines())
                    && line.starts_with(&text)
                {
                    let end = crate::parser::suggestion_end(line, cursor);
                    let word = &line[cursor..end];
                    edit.undo.insert(&mut text, &mut cursor, word);
                }
            }
            Action::ForwardWord => cursor = word_end(&text, cursor),
            Action::Reload => bindings::reload(session),
            Action::Newline if read.is_none() => {
                edit.appended = (cursor == text.len()).then_some(cursor);
                edit.undo.insert(&mut text, &mut cursor, "\n");
            }
            Action::TabInsert => {
                edit.undo.insert(&mut text, &mut cursor, "\t");
            }
            Action::HistoryExpand | Action::MagicSpace => {
                edit.expand_history(
                    session,
                    &mut text,
                    &mut cursor,
                    action == Action::MagicSpace,
                );
            }
            Action::UpperWord | Action::LowerWord | Action::CapitalWord => {
                cursor =
                    edit.change_word_case(action, &mut text, cursor, session.character_locale());
            }
            Action::TransposeWords | Action::Transpose => {
                cursor = edit.transpose(action, &mut text, cursor);
            }
            Action::Quote => {
                if let Some(key) = read_key!(keys.get())
                    && let Some(c) = read_key!(keys.character(key))
                {
                    edit.undo
                        .insert(&mut text, &mut cursor, c.encode_utf8(&mut [0; 4]));
                }
            }
            Action::Clear => {
                io::stderr().write_all(b"\x1b[2J\x1b[H")?;
                screen.restart();
            }
            Action::Complete | Action::List if !session.bindings.disable_completion => {
                let was_tab = was_tab || action == Action::List || menu_key;
                let mut cycle = prior_menu.filter(|_| menu_key);
                let tab = if was_tab && action == Action::Complete {
                    complete::Tab::Picker
                } else if was_tab {
                    complete::Tab::List
                } else if keys.input_pending() {
                    complete::Tab::Insert
                } else {
                    complete::Tab::Preview
                };
                let completion_key = if select_page { b'\t' } else { keys.binding_key };
                // A large listing checks every file; keep typeahead visible meanwhile.
                let listing = action == Action::List && !menu_key;
                let mut kinds = Vec::new();
                let result = if cycle.is_some() {
                    None
                } else if let Some(result) = page.filter(|_| select_page) {
                    Some(result)
                } else {
                    preview::during(
                        LineView {
                            prompt,
                            text: &text,
                            cursor,
                        },
                        &mut screen,
                        &mut keys,
                        session.bindings.clone(),
                        edit.overwrite,
                        || {
                            let result = complete::at(
                                Some(history),
                                &text,
                                cursor,
                                session,
                                (tab, completion_key),
                                read.unwrap_or(false),
                                status,
                            );
                            if listing
                                && let Some(result) = &result
                                && {
                                    let (q, paging) = session.bindings.listing_limits();
                                    (!paging || result.choices.len() < LAZY_LIST_MIN)
                                        && (q == 0 || result.choices.len() < q)
                                }
                                && listing::Styles::new(session).decorated()
                            {
                                kinds = result.kinds(session);
                            }
                            result
                        },
                    )
                };
                view = View::Unread;
                screen.syntax.refresh(session);
                edit.history_check = Default::default();
                replaying = !keys.queued.is_empty();
                screen.had_hint = false;
                screen.tail = None;
                screen.view.invalidate();
                let result = if menu_key && result.as_ref().is_some_and(|r| r.choices.len() > 1) {
                    let mut options = result.unwrap();
                    options.expand_preview(session, &mut None);
                    let original = options.choices.len();
                    cycle = Some((options, text.clone(), cursor, original));
                    None
                } else {
                    result
                };
                if let Some((mut choices, original, point, index)) = cycle {
                    let n = choices.choices.len() + 1;
                    let index = (index + if menu_back { n - 1 } else { 1 }) % n;
                    let mut next = original.clone();
                    let mut pos = point;
                    if index != n - 1 {
                        choices.resolve_filename(index, session);
                        let (word, end) = choices.select(index, &original, point, session);
                        next.replace_range(choices.start..end, &word);
                        pos = choices.start + word.len();
                    }
                    let len = text.len();
                    edit.undo.replace(&mut text, 0..len, &next, cursor);
                    cursor = pos;
                    menu = Some((choices, original, point, index));
                } else if let Some(mut result) = result {
                    if was_tab
                        && (result.choices.len() > 1 || select_page && !result.choices.is_empty())
                        && action == Action::Complete
                    {
                        last_tab = false;
                        let mut filter = picker::Filter::new(filtering, 0);
                        let mut selected_row = if reverse { usize::MAX } else { 0 };
                        let mut first =
                            picker::exact_choice(&result, &text[result.start..cursor], session);
                        let selected = read_key!(picker::choose(
                            (&mut result, &mut first),
                            LineView {
                                prompt,
                                text: &text,
                                cursor
                            },
                            &mut keys,
                            &mut screen,
                            session,
                            &mut filter,
                            &mut selected_row,
                        ));
                        screen.tail = None;
                        screen.view.invalidate();
                        replaying = false;
                        suppress_hint = selected.is_none() || !keys.queued.is_empty();
                        if let Some(index) = selected {
                            let (word, end) = result.select(index, &text, cursor, session);
                            edit.undo
                                .replace(&mut text, result.start..end, &word, cursor);
                            cursor = result.start + word.len();
                        }
                    } else if action == Action::List {
                        if !result.choices.is_empty() {
                            read_key!(screen.list_choices(
                                prompt, &text, &result, session, &mut kinds, &mut keys
                            ));
                        }
                    } else {
                        edit.undo.replace(
                            &mut text,
                            result.start..result.end,
                            &result.replacement,
                            cursor,
                        );
                        cursor = result.start + result.replacement.len();
                        ambiguous_tab = result.ambiguous;
                        last_tab = ambiguous_tab;
                        // Typeahead skips drawing the page, but a queued Down
                        // must not run a stateful completion script a second time.
                        if !was_tab && result.choices.len() > 1 {
                            tab_preview = Some(result);
                        }
                    }
                } else if !menu_key && !keys.input_pending() {
                    io::stderr().write_all(b"\x07")?;
                }
            }
            Action::PrefixUp
            | Action::PrefixDown
            | Action::Up
            | Action::Down
            | Action::ViFetch
            | Action::FirstHistory
            | Action::LastHistory => {
                let count = vi.take_count();
                let (action, steps) = if action == Action::ViFetch {
                    if count == 0 {
                        (Action::FirstHistory, 1)
                    } else {
                        let end = session.history_lines().len();
                        let base = session.history_command_number().saturating_sub(end) + 1;
                        if count >= base + recall.position() {
                            continue;
                        }
                        (Action::Up, recall.position() - count.saturating_sub(base))
                    }
                } else {
                    (action, count.max(1))
                };
                let previous_row = recall.position();
                recall.navigate(
                    action,
                    steps,
                    session.history_lines(),
                    &mut text,
                    &mut cursor,
                    keys.anchor_history,
                );
                if recall.position() != previous_row {
                    edit.undo = Undo::default();
                    if session.bindings.map == Keymap::Command
                        && matches!(first, b'j' | b'k' | b'G')
                    {
                        cursor = 0;
                    }
                }
            }
            Action::PreviousDirectory | Action::NextDirectory => unreachable!(),
            Action::Forward if cursor == text.len() => {
                if let Some(suffix) = inline_hint {
                    if screen.had_hint {
                        edit.undo.insert(&mut text, &mut cursor, &suffix.accept());
                    }
                } else if screen.had_hint
                    && read.is_none()
                    && search.is_none()
                    && let Some(suffix) = history
                        .displayed(session.history_lines())
                        .and_then(|line| line.strip_prefix(&text))
                {
                    edit.undo.insert(&mut text, &mut cursor, suffix);
                }
            }
            Action::Forward => cursor = next(&text, cursor),
            Action::Paste => {
                if cursor == text.len() {
                    edit.appended = Some(cursor);
                }
                let pasted = read_key!(keys.resume_paste(&mut |bytes| {
                    screen.paste_frame(prompt, &text, cursor, bytes)
                }));
                edit.undo
                    .record(&text, cursor..cursor, pasted.len(), cursor, false);
                mark = cursor;
                let end = cursor + pasted.len();
                if text.is_empty() {
                    text = pasted;
                } else {
                    text.insert_str(cursor, &pasted);
                }
                cursor = end;
            }
            Action::Insert => {
                edit.appended =
                    read_key!(edit.insert(&mut keys, first, session, &mut text, &mut cursor));
            }
            _ => {}
        }
        if edit.motion && matches!(action, Action::Back | Action::Forward) && search.is_none() {
            cursor = keys.motion_burst(&text, cursor, session);
        }
    }
}
