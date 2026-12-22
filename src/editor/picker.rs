// The picker owns only its query. The draft and its cursor stay in the editor
// until the user accepts a single, normally quoted completion.
use super::listing::{Row, Styles};
use super::{Keys, Position, Screen, viewport::move_to};
use crate::Session;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn page_rows(screen: &Screen, headings: usize) -> usize {
    const MAX_ROWS: usize = 8;
    screen.height.saturating_sub(headings).clamp(1, MAX_ROWS)
}

fn fitting_prefix(text: &str, mut cells: usize) -> (usize, usize) {
    let bytes = text.as_bytes();
    let count = cells.min(bytes.len());
    // A following non-ASCII scalar can join the last printable ASCII cell.
    if bytes.get(count).is_none_or(u8::is_ascii)
        && bytes[..count].iter().all(|b| (b' '..=b'~').contains(b))
    {
        return (count, count);
    }
    let available = cells;
    let mut end = 0;
    for cluster in text.graphemes(true) {
        let w = label_width(cluster);
        if w > cells {
            break;
        }
        cells -= w;
        end += cluster.len();
    }
    (end, available - cells)
}

pub(super) fn label(out: &mut String, text: &str, cells: usize) -> usize {
    let (end, used) = fitting_prefix(text, cells);
    super::push_visible(out, &text[..end]);
    used
}

fn label_width(cluster: &str) -> usize {
    if cluster.starts_with(char::is_control) {
        cluster.chars().count() * 2
    } else {
        cluster.width()
    }
}

// None if the text has or may have control characters. One pass without an
// early exit is cheaper than separate searches.
fn plain_width(text: &str) -> Option<usize> {
    let (all, special) = text.bytes().fold((0, false), |(all, special), b| {
        // C1 controls are encoded as C2 80 to C2 9F.
        (all | b, special | (b < b' ') | (b == 0x7f) | (b == 0xc2))
    });
    (!special).then(|| if all < 0x80 { text.len() } else { text.width() })
}

// The sum of label_width over the clusters. `width` counts one cell for a
// control character, or for CR and LF together, where a label has two each.
fn control_width(text: &str) -> usize {
    let bytes = text.as_bytes();
    let c0 = bytes.iter().filter(|b| b.is_ascii_control()).count();
    let pairs = bytes
        .iter()
        .zip(bytes.iter().skip(1))
        .filter(|&(&a, &b)| (a == 0xc2) & (b < 0xa0) | (a == b'\r') & (b == b'\n'))
        .count();
    text.width() + c0 + pairs
}

pub(super) fn text_width(text: &str) -> usize {
    plain_width(text).unwrap_or_else(|| control_width(text))
}

fn fitting_suffix(text: &str, mut cells: usize) -> usize {
    let bytes = text.as_bytes();
    let start = bytes.len().saturating_sub(cells);
    if (start == 0 || bytes[start - 1].is_ascii())
        && bytes[start..].iter().all(|b| (b' '..=b'~').contains(b))
    {
        return start;
    }
    let mut start = text.len();
    for (i, cluster) in text.grapheme_indices(true).rev() {
        let w = label_width(cluster);
        if w > cells {
            break;
        }
        cells -= w;
        start = i;
    }
    start
}

// When a completion would run offscreen, keep its distinguishing end visible.
fn end_label(out: &mut String, text: &str, cells: usize) -> usize {
    let (end, used) = fitting_prefix(text, cells);
    if end == text.len() || cells == 0 {
        super::push_visible(out, &text[..end]);
        return used;
    }
    out.push('…');
    let start = fitting_suffix(text, cells - 1);
    1 + label(out, &text[start..], cells - 1)
}

// Show both ends of a long name. When the basename fits, reserve enough
// cells for the entire final component, including a directory or quote mark.
pub(super) fn compact_label(out: &mut String, text: &str, cells: usize) {
    let (end, _) = fitting_prefix(text, cells);
    if end == text.len() || cells == 0 {
        super::push_visible(out, &text[..end]);
        return;
    }
    let budget = cells - 1;
    let mut tail = budget.div_ceil(2);
    let pathname = text.trim_end_matches(['/', ' ']);
    if let Some(slash) = pathname.rfind('/') {
        let (end, width) = fitting_prefix(&text[slash..], budget);
        if end == text.len() - slash {
            tail = tail.max(width);
        }
    }
    let (head, used) = fitting_prefix(text, budget - tail);
    super::push_visible(out, &text[..head]);
    out.push('…');
    super::push_visible(out, &text[fitting_suffix(text, budget - used)..]);
}

// Keep candidate text aligned when selection moves. The ASCII fallback
// retains its separator to distinguish the marker from a literal '>'.
fn selection_mark(session: &Session) -> (&'static str, &'static str) {
    if session.scalar_setting("TONARI_ASCII_MARKER").as_deref() == Some("1") {
        return ("> ", "  ");
    }
    let utf8 = ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .find_map(|key| session.scalar_setting(key).filter(|v| !v.is_empty()))
        .is_some_and(|locale| {
            let name = locale.split('@').next().unwrap_or_default();
            let encoding = name.rsplit('.').next().unwrap_or_default();
            encoding.eq_ignore_ascii_case("UTF-8") || encoding.eq_ignore_ascii_case("UTF8")
        });
    if utf8 && session.scalar_setting("TERM").as_deref() != Some("dumb") {
        ("»", " ")
    } else {
        ("> ", "  ")
    }
}

fn draw<'a>(
    screen: &mut Screen,
    point: usize,
    page: &mut dyn Iterator<Item = Row<'a>>,
    selected_row: usize,
    mark: (&str, &str),
    query: &str,
    empty: &str,
) {
    let out = &mut screen.output;
    super::begin_redraw(out, screen.row);
    let prefix = label(out, "history> ", screen.width);
    let available = screen.width - prefix;
    let mut remaining = available;
    let mut start = point;
    for (i, cluster) in query[..point].grapheme_indices(true).rev() {
        let w = label_width(cluster);
        if w > remaining {
            break;
        }
        remaining -= w;
        start = i;
    }
    super::push_visible(out, &query[start..point]);
    label(out, &query[point..], remaining);
    let caret = screen.width - remaining;
    let mut shown = 0;
    for (row, choice) in page.enumerate() {
        out.push_str("\r\n");
        let prefix = label(
            out,
            if row == selected_row { mark.0 } else { mark.1 },
            screen.width,
        );
        choice.draw(out, screen.width - prefix, false);
        shown += 1;
    }
    if shown == 0 {
        out.push_str("\r\n");
        label(out, empty, screen.width);
        shown = 1;
    }
    let _ = write!(out, "\x1b[{shown}A\r");
    if caret != 0 {
        let _ = write!(out, "\x1b[{caret}C");
    }
    screen.row = 0;
    screen.column = caret;
    screen.tail = None;
    screen.view.invalidate();
}

enum Key {
    Replay(u8),
    Paste,
    Changed,
    Up,
    Down,
    PageUp,
    PageDown,
    Above,
    Below,
    Accept,
    Cancel,
    Ignore,
    Toggle,
    Left,
    Right,
    Delete,
}

fn append_paste(keys: &mut Keys, query: &mut String) -> io::Result<Key> {
    query.push_str(&keys.resume_paste(&mut |_| Ok(()))?);
    Ok(Key::Paste)
}

fn read_escape(
    filtering: bool,
    single: bool,
    keys: &mut Keys,
    session: &Session,
    query: &mut String,
) -> io::Result<Key> {
    // Four parameter bytes rule out every recognized sequence. Keeping that
    // fourth byte lets a retry consume any longer sequence through its final.
    let mut prefix = [27, 0, 0, 0, 0, 0];
    let mut len = 1;
    let timeout = session.bindings.timeout();
    let mut delay = if timeout > 0 { timeout.min(50) } else { 50 };
    loop {
        let ready = if keys.queued.is_empty() {
            super::input::wait_for_key(session, delay)
        } else {
            Ok(true)
        };
        let next = match ready {
            Ok(false) => return Ok(if len == 1 { Key::Cancel } else { Key::Ignore }),
            Ok(true) => keys.escape_byte(&prefix[..len]),
            Err(error) => Err(error),
        };
        let b = match next {
            Ok(Some(b)) => b,
            Ok(None) => return Ok(Key::Cancel),
            Err(error) => {
                if error.kind() == io::ErrorKind::Interrupted && keys.canceled_paste.is_none() {
                    keys.unread(&prefix[..len]);
                }
                return Err(error);
            }
        };
        match (len, b) {
            (1, b'[' | b'O') | (2.., 0x20..=0x3f) => {
                if let Some(slot) = prefix.get_mut(len) {
                    *slot = b;
                    len += 1;
                }
                delay = timeout;
            }
            (2.., 0x40..=0x7e) => {
                return match (b, &prefix[..len]) {
                    (b'Z', [_, _]) => Ok(Key::Up),
                    (b'A', [_, _]) => Ok(Key::Above),
                    (b'B', [_, _]) => Ok(Key::Below),
                    (b'C' | b'D', [_, leader]) if single && !filtering => {
                        keys.unread(&[27, *leader, b]);
                        Ok(Key::Accept)
                    }
                    (b'C', [_, _]) => Ok(Key::Right),
                    (b'D', [_, _]) => Ok(Key::Left),
                    (b'~', b"\x1b[5") => Ok(Key::PageUp),
                    (b'~', b"\x1b[6") => Ok(Key::PageDown),
                    (b'~', b"\x1b[3") => Ok(Key::Delete),
                    (b'~', b"\x1b[200") if !filtering => {
                        keys.unread(b"\x1b[200~");
                        Ok(Key::Accept)
                    }
                    (b'~', b"\x1b[200") => append_paste(keys, query),
                    _ => Ok(Key::Ignore),
                };
            }
            _ => {
                // A Meta chord belongs to the current focus, including its CR.
                if len == 1 && !filtering {
                    keys.unread(&[27, b]);
                    return Ok(Key::Accept);
                }
                if len == 1 && b >= 128 {
                    keys.character(b)?;
                }
                return Ok(Key::Ignore);
            }
        }
    }
}

pub(super) struct Filter {
    active: bool,
    pinned: bool,
    point: usize,
    query: String,
    undo: super::Undo,
}
impl Filter {
    pub(super) fn new(active: bool, point: usize) -> Self {
        Self {
            active,
            pinned: !active,
            point,
            query: String::new(),
            undo: Default::default(),
        }
    }
}

fn read_key(
    keys: &mut Keys,
    session: &Session,
    query: &mut String,
    history: bool,
    single: bool,
    filtering: bool,
    (point, undo): (&mut usize, &mut super::Undo),
) -> io::Result<Key> {
    let mut chunk = String::new();
    let key = read_raw(keys, session, &mut chunk, history, single, filtering)?;
    if !filtering {
        return Ok(key);
    }
    if chunk == "\x1f" && matches!(key, Key::Changed) {
        return Ok(if undo.apply(query, point) {
            Key::Changed
        } else {
            Key::Ignore
        });
    }
    if matches!(key, Key::Changed) && matches!(chunk.as_str(), "\x01" | "\x05") {
        *point = if chunk == "\x01" { 0 } else { query.len() };
        return Ok(Key::Ignore);
    }
    let at = *point;
    let (range, value) = match key {
        Key::Paste => (at..at, chunk.as_str()),
        Key::Left => {
            *point = super::previous(query, at);
            return Ok(Key::Ignore);
        }
        Key::Right => {
            *point = super::next(query, at);
            return Ok(Key::Ignore);
        }
        Key::Delete => (at..super::next(query, at), ""),
        Key::Changed => match chunk.as_str() {
            "\x0b" => (at..query.len(), ""),
            "\x15" => (0..at, ""),
            "\x17" => {
                let before = query[..at].trim_end();
                let n = before
                    .rfind(char::is_whitespace)
                    .map_or(0, |i| super::next(before, i));
                (n..at, "")
            }
            "\x7f" => (super::previous(query, at)..at, ""),
            _ => (at..at, chunk.as_str()),
        },
        other => return Ok(other),
    };
    if range.is_empty() && value.is_empty() {
        return Ok(Key::Ignore);
    }
    undo.record(query, range.clone(), value.len(), at, false);
    *point = range.start + value.len();
    query.replace_range(range, value);
    Ok(Key::Changed)
}

fn read_raw(
    keys: &mut Keys,
    session: &Session,
    query: &mut String,
    history: bool,
    single: bool,
    filtering: bool,
) -> io::Result<Key> {
    if keys.pasting() {
        return append_paste(keys, query);
    }
    let Some(first) = keys.get()? else {
        return Ok(Key::Cancel);
    };
    if !history && (first == 19 || session.bindings.custom_start(first)) {
        if keys.filter_key(first, session)? {
            return Ok(Key::Toggle);
        }
        if first == 19 {
            return Ok(if filtering {
                Key::Ignore
            } else {
                Key::Replay(first)
            });
        }
    }
    if !filtering && single && matches!(first, 2 | 6) {
        return Ok(Key::Replay(first));
    }
    if !filtering && !matches!(first, 7 | 9 | 10 | 13 | 14 | 16 | 19 | 27 | 2 | 6) {
        return Ok(Key::Replay(first));
    }
    Ok(match first {
        2 => Key::Left,
        6 => Key::Right,
        1 | 5 | 11 | 21 | 23 | 31 => {
            query.push(first as char);
            Key::Changed
        }
        b'\r' | b'\n' => Key::Accept,
        b'\t' | 14 => Key::Down,
        18 if history => Key::Down,
        16 => Key::Up,
        7 => Key::Cancel,
        8 | 127 => {
            query.push('\x7f');
            Key::Changed
        }
        27 => return read_escape(filtering, single, keys, session, query),
        32.. => {
            keys.append_burst(first, session, query)?;
            Key::Changed
        }
        _ => Key::Ignore,
    })
}

pub(super) fn query_matcher(
    needle: &str,
    ignore_case: bool,
    locale: crate::session::CharacterLocale,
) -> impl Fn(&str) -> bool + '_ {
    // A decimal run survives case folding unchanged. Reject impossible
    // Unicode candidates before converting their characters one by one.
    let literal = if ignore_case {
        needle
            .as_bytes()
            .split(|b| !b.is_ascii_digit())
            .filter(|run| run.len() >= 2)
            .max_by_key(|run| run.len())
    } else {
        Some(needle.as_bytes())
    };
    let finder = literal.map(memchr::memmem::Finder::new);
    // Checking every possible start is cheap only for a bounded needle.
    // Repeated prefixes in long history words otherwise give quadratic work.
    let short_ascii = needle.len() <= 32 && needle.is_ascii();
    let anchor = (ignore_case
        && locale != crate::session::CharacterLocale::Turkic
        && !needle.is_empty()
        && short_ascii)
        .then(|| {
            // Numbered choices often share their first letters. A digit can
            // locate the same substring without checking every shared prefix.
            let bytes = needle.as_bytes();
            let at = bytes.iter().rposition(u8::is_ascii_digit).unwrap_or(0);
            (
                at,
                bytes[at].to_ascii_lowercase(),
                bytes[at].to_ascii_uppercase(),
            )
        });
    // Fold each scalar once. A long repeated Unicode prefix otherwise gets
    // compared from every possible start in the same candidate.
    let unicode = (ignore_case && !short_ascii).then(|| {
        let folded: String = needle
            .chars()
            .map(|c| crate::pattern::lower_char(c, locale))
            .collect();
        (
            memchr::memmem::Finder::new(folded.as_bytes()).into_owned(),
            std::cell::RefCell::new(String::new()),
        )
    });
    move |value| {
        if let Some((at, lower, upper)) = anchor
            && value.is_ascii()
        {
            let value = value.as_bytes();
            let Some(last) = value.len().checked_sub(needle.len()) else {
                return false;
            };
            // Positions in this slice are the possible substring starts.
            let mut starts = memchr::memchr2_iter(lower, upper, &value[at..=at + last]);
            let needle = needle.as_bytes();
            let matches_tail =
                |i: usize| value[i + 1..i + needle.len()].eq_ignore_ascii_case(&needle[1..]);
            if at == 0 {
                return starts.any(matches_tail);
            }
            let Some(start) = starts.next() else {
                return false;
            };
            let first = needle[0];
            if value[start].eq_ignore_ascii_case(&first) && matches_tail(start) {
                return true;
            }
            // A repeated digit can be a poor anchor in padded numbers. Switch
            // to the leading byte once another digit could start a match.
            let Some(next) = starts.next() else {
                return false;
            };
            return memchr::memchr2_iter(
                first.to_ascii_lowercase(),
                first.to_ascii_uppercase(),
                &value[next..=last],
            )
            .any(|offset| {
                let i = next + offset;
                value[i + at] == lower && matches_tail(i)
            });
        }
        if let Some(finder) = &finder {
            let found = finder.find(value.as_bytes()).is_some();
            if !ignore_case || !found {
                return found;
            }
        }
        if let Some((finder, buffer)) = &unicode {
            let mut buf = buffer.borrow_mut();
            buf.clear();
            for (i, c) in value.char_indices() {
                let lower = crate::pattern::lower_char(c, locale);
                if buf.is_empty() {
                    if lower == c {
                        continue;
                    }
                    buf.push_str(&value[..i]);
                }
                buf.push(lower);
            }
            return finder
                .find(if buf.is_empty() {
                    value.as_bytes()
                } else {
                    buf.as_bytes()
                })
                .is_some();
        }
        value
            .char_indices()
            .any(|(at, _)| crate::pattern::folded_prefix(&value[at..], needle, locale).is_some())
    }
}

pub(super) fn exact_choice(
    completion: &crate::complete::Completion,
    typed: &str,
    session: &Session,
) -> Option<usize> {
    if completion.nosort || typed.is_empty() {
        return None;
    }
    let choices = &completion.choices;
    let typed = crate::complete::dequote(typed);
    let locale = session.character_locale();
    let mut folded_exact = None;
    (0..choices.len())
        .find(|&i| {
            let name = completion.match_name(i);
            if choices[i] == typed.as_ref() {
                return true;
            }
            let exact = name == typed.as_ref();
            let folded = folded_exact.is_none()
                && session.bindings.ignore_case
                && crate::pattern::folded_prefix(name, &typed, locale) == Some(name.len());
            if folded {
                folded_exact = Some(i);
            }
            exact
        })
        .or(folded_exact)
}

fn ordered_index(row: usize, exact: Option<usize>) -> usize {
    match exact {
        Some(first) if row == 0 => first,
        Some(first) if row <= first => row - 1,
        _ => row,
    }
}

// Use a stable cell width for the preview and for subsequent navigation.
// Only sample the first page. A long name on a later page is clipped in its cell.
fn columns(completion: &crate::complete::Completion, width: usize, skip: usize) -> (usize, usize) {
    let sample = &completion.choices[..completion.choices.len().min(8)];
    let max = sample
        .iter()
        .map(|word| {
            let name = &word[skip..];
            plain_width(name).unwrap_or_else(|| {
                if memchr::memchr2(b'\t', b'\n', name.as_bytes()).is_some() {
                    width
                } else {
                    control_width(name)
                }
            })
        })
        .max()
        .unwrap_or(0);
    let cells = max + 5;
    let cols = (width / cells).min(4).min(sample.len()).max(1);
    (cols, if cols == 1 { width } else { cells })
}

fn cell(out: &mut String, cells: usize, cols: usize, index: usize) -> usize {
    let column = index % cols;
    if column == 0 {
        out.push_str("\r\n");
    } else {
        let _ = write!(out, "\r\x1b[{}C", column * cells);
    }
    cells
}

// The ordinary editor owns the next key. Reserve only the space below the
// rendered draft, including its wrapped suffix and any visible history hint.
pub(super) fn draw_choices(
    completion: &crate::complete::Completion,
    line: super::LineView,
    session: &Session,
    screen: &mut Screen,
) -> io::Result<bool> {
    if screen.height > 1 && screen.end_row + 1 >= screen.height {
        // Make room for a candidate even when the draft fills a small terminal.
        screen.height -= 1;
        screen.window_frame(line.prompt, line.text, line.cursor, "");
        screen.height += 1;
        screen.tail = None;
        io::stderr().write_all(screen.output.as_bytes())?;
    }
    let available = screen.height.saturating_sub(screen.end_row + 1);
    if available == 0 {
        return Ok(false);
    }
    let skip = completion.label_start();
    let (cols, cells) = columns(completion, screen.width, skip);
    let count = completion
        .choices
        .len()
        .min(available.saturating_sub(1).max(1) * cols)
        .min(8 * cols);
    let exact = exact_choice(
        completion,
        &line.text[completion.start..line.cursor],
        session,
    );
    let styles = Styles::new(session);
    let caret = Position {
        row: screen.row,
        col: screen.column,
    };
    let end = Position {
        row: screen.end_row,
        col: 0,
    };
    let out = &mut screen.output;
    out.clear();
    move_to(out, caret, end);
    for row in 0..count {
        let i = ordered_index(row, exact);
        let width = cell(out, cells, cols, row);
        styles
            .row(completion, i, || completion.kind(i, session))
            .trim_parent(skip)
            // Keep a gap after a name longer than the sampled ones.
            .draw(out, width - usize::from(cols > 1), true);
    }
    let mut bottom = screen.end_row + count.div_ceil(cols);
    if available > count.div_ceil(cols) {
        out.push_str("\r\n");
        label(
            out,
            if screen.width >= 58 && session.bindings.toggles_filter(&[19]) {
                "Tab select, ^S filter, Down first, Up last"
            } else if session.bindings.toggles_filter(&[19]) {
                "Tab select, ^S filter"
            } else {
                "Tab select"
            },
            screen.width,
        );
        if screen.width >= 35 {
            if let Some(n) = completion.total() {
                let _ = write!(out, "  {n}");
            } else {
                out.push_str("  …");
            }
        }

        bottom += 1;
    }
    move_to(
        out,
        Position {
            row: bottom,
            col: 0,
        },
        caret,
    );
    io::stderr().write_all(out.as_bytes())?;
    Ok(true)
}

pub(super) fn clear_choices(screen: &mut Screen) -> io::Result<()> {
    let caret = Position {
        row: screen.row,
        col: screen.column,
    };
    let out = &mut screen.output;
    out.clear();
    let first = Position {
        row: screen.end_row + 1,
        col: 0,
    };
    move_to(out, caret, first);
    out.push_str("\x1b[J");
    move_to(out, first, caret);
    io::stderr().write_all(out.as_bytes())
}

pub(super) fn choose(
    (completion, exact): (&mut crate::complete::Completion, &mut Option<usize>),
    line: super::LineView,
    keys: &mut Keys,
    screen: &mut Screen,
    session: &Session,
    filter: &mut Filter,
    selected: &mut usize,
) -> io::Result<Option<usize>> {
    let Filter {
        active: filtering,
        pinned,
        query,
        point,
        undo,
    } = filter;
    let mark = selection_mark(session);
    // The generator keeps preview rows in place when it appends the rest.
    let mut deferred = completion.total().filter(|&n| {
        n > completion.choices.len()
            && !*filtering
            && *selected == 0
            && query.is_empty()
            && completion.shared_leaf_prefix().is_some()
            && !session.bindings.ignore_case
    });
    if deferred.is_none() {
        completion.expand_preview(session, exact);
    }
    let mut total = completion.choices.len();
    let styles = Styles::new(session);
    // The first page has at most eight rows, even in a directory with thousands
    // of files. Query execute permission only when a row first becomes visible.
    let mut kinds = if styles.decorated() {
        vec![None; total]
    } else {
        Vec::new()
    };
    // Exact spelling, folded exact, prefix, folded prefix, suffix, then interior substring.
    let mut hits: [Vec<usize>; 6] = Default::default();
    // Keep one small earlier result for corrections after a miss. Store
    // generator order only, since a different query changes ranking.
    let mut saved_query = String::new();
    let mut saved_rows = Vec::new();
    let mut previous_query = String::new();
    let mut matched = Vec::<usize>::new();
    let mut mixed = false;
    let mut dirty = true;
    let mut pending_move = None;
    let mut draft = String::with_capacity(line.text.len());
    let mut last_suffix = None;
    let mut anchor = None;
    let mut changed = false;
    let skip = completion.label_start();
    let (cols, cells) = columns(completion, screen.width, skip);
    let mut single = false;
    let locale = session.character_locale();
    let shared_leaf = completion.shared_leaf_prefix().map(str::to_owned);
    let mut all = true;
    // Arbitrary prompt escapes may clear the rows we intend to keep.
    let safe_prompt = line.prompt.split('\x1b').skip(1).all(|escape| {
        escape.strip_prefix('[').is_some_and(|params| {
            params
                .trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, ';' | ':'))
                .starts_with('m')
        })
    });
    let mut painted = None;
    let rows = page_rows(screen, if screen.height >= 3 { 2 } else { 1 });
    loop {
        let prefix_rank = |name: &str| {
            if let Some(rest) = name.strip_prefix(query.as_str()) {
                return Some(if rest.is_empty() { 0 } else { 2 });
            }
            if !session.bindings.ignore_case {
                return None;
            }
            let end = crate::pattern::folded_prefix(name, query, locale)?;
            Some(if end == name.len() { 1 } else { 3 })
        };
        // Entering filter mode needs the full set for the next key.
        if deferred.is_some()
            && match pending_move {
                None | Some(Key::Accept | Key::PageUp) => false,
                Some(Key::Down) => *selected + 1 >= rows * cols,
                Some(Key::Up) => *selected == 0,
                _ => true,
            }
        {
            painted = None;
            deferred = None;
            completion.expand_preview(session, exact);
            total = completion.choices.len();
            if styles.decorated() {
                // Only the sorted page keeps its indices. The extra exact
                // basename may have moved to its natural position.
                kinds.truncate(crate::complete::PREVIEW_ITEMS);
                kinds.resize(total, None);
            }
        }
        if dirty {
            // If every basename begins with a longer, verified prefix, no exact
            // or lower-ranked match exists. Page the generator's order directly.
            all = query.is_empty()
                || shared_leaf
                    .as_deref()
                    .is_some_and(|leaf| matches!(prefix_rank(leaf), Some(2 | 3)));
        }
        // Skip building the substring matcher for intermediate edits in a
        // queued burst. Navigation and acceptance still need the current hits.
        if dirty && !all && (pending_move.is_some() || !keys.input_pending()) {
            for group in &mut hits {
                group.clear();
            }
            let contains = query_matcher(query, session.bindings.ignore_case, locale);
            let rank_leaf = !query.contains('/');
            // A slash-free match cannot straddle the parent boundary. If the
            // shared parent misses, rank hits by basename alone. Keep the
            // full haystack for the vectorized substring search.
            let leaf_only = rank_leaf
                && skip != 0
                && shared_leaf.is_some()
                && !contains(&completion.choices[0][..skip]);
            dirty = false;
            let narrows =
                |old: &str| !old.is_empty() && (query.starts_with(old) || query.ends_with(old));
            let refine = narrows(&previous_query);
            let restore = !refine && narrows(&saved_query);
            if refine && !matched.is_empty() && matched.len() <= 1024 && previous_query.len() <= 256
            {
                saved_query.clone_from(&previous_query);
                saved_rows.clone_from(&matched);
            }
            let limit = if refine {
                matched.len()
            } else {
                matched.clear();
                if restore { saved_rows.len() } else { total }
            };
            let mut kept = 0;
            let mut first_rank = 0;
            mixed = false;
            for pos in 0..limit {
                if pos.is_multiple_of(128) {
                    if crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
                        || crate::traps::input_interrupted()
                        || super::RESIZED.load(std::sync::atomic::Ordering::Relaxed)
                    {
                        return Err(io::ErrorKind::Interrupted.into());
                    }
                    if pending_move.is_none()
                        && super::input::may_have_input()
                        && keys.input_pending()
                    {
                        dirty = true;
                        break;
                    }
                }
                let i = if refine {
                    matched[pos]
                } else if restore {
                    saved_rows[pos]
                } else {
                    pos
                };
                // A synthesized directory mark can introduce a match only at the
                // end of a slash-terminated query. Other filters rank the raw basename.
                let raw = &completion.choices[i];
                if completion.filename_pending(i)
                    && if raw.ends_with('/') {
                        // A literal slash affects ranking, but never membership.
                        !completion.nosort && contains(raw)
                    } else {
                        !session.bindings.unmarked_dirs
                            && query.strip_suffix('/').is_some_and(|prefix| {
                                raw.ends_with(prefix)
                                    || session.bindings.ignore_case
                                        && crate::pattern::strip_folded_suffix(raw, prefix, locale)
                                            .is_some()
                            })
                    }
                {
                    completion.resolve_filename(i, session);
                }
                let name = &completion.choices[i];
                if !contains(name) {
                    continue;
                }
                let rank = if completion.nosort {
                    0
                } else {
                    let name_part = completion.match_name(i);
                    let mut best = if leaf_only {
                        prefix_rank(&name_part[skip..]).unwrap_or(4)
                    } else {
                        let mut rank = prefix_rank(name).unwrap_or(4);
                        if name_part.len() != name.len() {
                            rank = rank.min(prefix_rank(name_part).unwrap_or(4));
                        }
                        if rank_leaf
                            && let Some((_, leaf)) = name_part.rsplit_once('/')
                            && completion.origin(i) != crate::complete::Origin::Word
                        {
                            rank = rank.min(prefix_rank(leaf).unwrap_or(4));
                        }
                        rank
                    };
                    if best == 4
                        && !name_part.ends_with(query.as_str())
                        && !(session.bindings.ignore_case
                            && crate::pattern::strip_folded_suffix(name_part, query, locale)
                                .is_some())
                    {
                        best = 5;
                    }
                    best
                };
                // One rank is already in display order. Materialize the
                // buckets only if another rank actually appears.
                if kept == 0 {
                    first_rank = rank;
                } else if !mixed && first_rank != rank {
                    hits[first_rank].extend_from_slice(&matched[..kept]);
                    mixed = true;
                }
                if mixed {
                    hits[rank].push(i);
                }
                if refine {
                    matched[kept] = i;
                } else {
                    matched.push(i);
                }
                kept += 1;
            }
            previous_query.clear();
            if !dirty {
                matched.truncate(kept);
                previous_query.push_str(query);
            }
        }
        if all || !dirty {
            dirty = false;
            let count = if all { total } else { matched.len() };
            single = count == 1;
            *selected = (*selected).min(count.saturating_sub(1));
            let index = |mut row: usize| {
                if all {
                    return ordered_index(row, exact.filter(|_| query.is_empty()));
                }
                if !mixed {
                    return matched[row];
                }
                for group in &hits {
                    if row < group.len() {
                        return group[row];
                    }
                    row -= group.len();
                }
                unreachable!("row outside filtered candidates")
            };
            if std::mem::take(&mut changed)
                && let Some(old) = anchor.take()
            {
                *selected = (0..count).find(|&row| index(row) == old).unwrap_or(0);
            }
            let moving = pending_move.is_some();
            let mut empty = "(no matches)";
            if matches!(
                pending_move,
                Some(
                    Key::PageUp
                        | Key::PageDown
                        | Key::Up
                        | Key::Down
                        | Key::Above
                        | Key::Below
                        | Key::Left
                        | Key::Right
                )
            ) {
                *pinned = true
            }
            match pending_move.take() {
                Some(Key::Toggle) if count > 0 => *filtering = !*filtering,
                Some(Key::Accept) if *selected < count => {
                    let i = index(*selected);
                    completion.resolve_filename(i, session);
                    return Ok(Some(i));
                }
                Some(Key::Accept) => {
                    empty = if screen.width >= 45 {
                        "(no matches) Backspace to edit, Esc to return"
                    } else if screen.width >= 13 {
                        "Esc to return"
                    } else {
                        "Esc"
                    };
                }
                Some(Key::PageDown) if count > 0 => {
                    *selected = (*selected + rows * cols).min(count - 1)
                }
                Some(Key::PageUp) => *selected = selected.saturating_sub(rows * cols),
                Some(key @ (Key::Above | Key::Below)) if count > cols + *selected % cols => {
                    let column = *selected % cols;
                    let n = (count - column).div_ceil(cols);
                    let step = if matches!(key, Key::Above) { n - 1 } else { 1 };
                    *selected = column + ((*selected / cols + step) % n) * cols;
                }
                Some(key @ (Key::Left | Key::Right))
                    if cols > 1 && *selected / cols * cols + 1 < count =>
                {
                    let row = *selected / cols * cols;
                    let n = cols.min(count - row);
                    let step = if matches!(key, Key::Left) { n - 1 } else { 1 };
                    *selected = row + (*selected - row + step) % n;
                }
                Some(Key::Down | Key::Below | Key::Right) if count > 0 => {
                    *selected = (*selected + 1) % count
                }
                Some(Key::Up | Key::Above | Key::Left) if count > 0 => {
                    *selected = (*selected + count - 1) % count
                }
                _ => {}
            }
            anchor = (*pinned && *selected < count).then(|| index(*selected));
            let capacity = rows * cols;
            let offset = *selected / capacity * capacity;
            let visible = offset..(offset + capacity).min(count);
            // A move within a painted page cannot introduce unresolved names.
            if !moving || !painted.is_some_and(|old| visible.contains(&old)) {
                for row in visible.clone() {
                    completion.resolve_filename(index(row), session);
                }
            }
            draft.clear();
            draft.push_str(line.text);
            last_suffix = None;
            let mut cursor = line.cursor;
            if *selected < count {
                let (word, end) = completion.select(index(*selected), line.text, cursor, session);
                last_suffix = word
                    .as_bytes()
                    .last()
                    .copied()
                    .filter(|_| !word.ends_with("\\ "));
                draft.replace_range(completion.start..end, &word);
                cursor = completion.start + word.len();
            }
            let height = screen.height;
            screen.height = height
                .saturating_sub(1 + count.div_ceil(cols).clamp(1, rows))
                .max(1);
            if *selected < count {
                screen.syntax.preview(&draft, completion.start..cursor);
            }
            // The rows below the command are not part of the viewport cache.
            screen.view.invalidate();
            screen.frame(line.prompt, &draft, cursor, "");
            screen.syntax.clear_preview();
            screen.height = height;
            let caret = Position {
                row: screen.row,
                col: screen.column,
            };
            // Selection changes only the old and new cells on a stable page.
            // Keep the other cells on the terminal. Wrapped drafts, filter edits
            // and a new picker after resize must establish a fresh frame.
            let stable = safe_prompt
                && screen.height >= 3
                && !*filtering
                && count > 0
                && screen.end_row == 0
                && !screen.windowed;
            const CLEAR: &str = "\r\x1b[J";
            let old = painted.take().filter(|&i| {
                stable && moving && visible.contains(&i) && screen.output.starts_with(CLEAR)
            });
            if stable {
                painted = Some(*selected);
            }
            let out = &mut screen.output;
            if old.is_some() {
                out.replace_range(..CLEAR.len(), "\r\x1b[K");
            }
            move_to(
                out,
                caret,
                Position {
                    row: screen.end_row,
                    col: 0,
                },
            );
            let mut bottom = screen.end_row;
            let shown = visible
                .len()
                .min(screen.height.saturating_sub(bottom + 2) * cols);
            let damage = old.map(|prev| [prev - offset, *selected - offset]);
            let steps = damage.map_or(shown, |[a, b]| 1 + usize::from(a != b));
            for step in 0..steps {
                let i = damage.map_or(step, |pair| pair[step]);
                if i >= shown {
                    continue;
                }
                let j = index(offset + i);
                let item = styles
                    .row(completion, j, || {
                        *kinds[j].get_or_insert_with(|| completion.kind(j, session))
                    })
                    .trim_parent(skip);
                let width = if old.is_some() {
                    // The page already exists. Jump directly to each changed cell.
                    let target = screen.end_row + 1 + i / cols;
                    let col = i % cols * cells;
                    if target == bottom + 1 && col == 0 {
                        out.push_str("\r\n");
                    } else {
                        if bottom == target {
                            out.push('\r');
                        }
                        move_to(
                            out,
                            Position {
                                row: bottom,
                                col: 0,
                            },
                            Position { row: target, col },
                        );
                    }
                    bottom = target;
                    cells
                } else {
                    if i % cols == 0 {
                        bottom += 1;
                    }
                    cell(out, cells, cols, i)
                };
                let used = label(
                    out,
                    if i == *selected - offset {
                        mark.0
                    } else {
                        mark.1
                    },
                    width,
                );
                let emphasize = screen.syntax.enabled && i == *selected - offset;
                if emphasize {
                    out.push_str("\x1b[4m");
                }
                item.draw(out, width - used, true);
                if emphasize {
                    out.push_str("\x1b[24m");
                }
            }
            if old.is_some() {
                let footer = screen.end_row + shown.div_ceil(cols) + 1;
                move_to(
                    out,
                    Position {
                        row: bottom,
                        col: 0,
                    },
                    Position {
                        row: footer,
                        col: 0,
                    },
                );
                bottom = footer;
                out.push_str("\x1b[K");
            } else {
                if bottom == screen.end_row && count == 0 && screen.height > bottom + 2 {
                    out.push_str("\r\n");
                    label(out, empty, screen.width);
                    bottom += 1;
                }
                out.push_str("\r\n");
                bottom += 1;
            }
            let info = format!(
                "[{}/{}] ",
                if count == 0 { 0 } else { *selected + 1 },
                deferred.unwrap_or(count)
            );
            let width = screen.width;
            let used = if width >= 32 {
                label(out, &info, width)
            } else {
                0
            };
            if *filtering {
                let used = used + label(out, "filter> ", width - used);
                let left = end_label(out, &query[..*point], width - used);
                label(out, &query[*point..], width - used - left);
                let _ = write!(out, "\r\x1b[{}C", used + left);
                screen.row = bottom;
            } else {
                label(
                    out,
                    if query.is_empty() {
                        if session.bindings.toggles_filter(&[19]) {
                            "Enter insert, ^S filter, Esc cancel"
                        } else {
                            "Enter insert, Esc cancel"
                        }
                    } else {
                        query
                    },
                    width - used,
                );
                out.push('\r');
                move_to(
                    out,
                    Position {
                        row: bottom,
                        col: 0,
                    },
                    caret,
                );
            }
            io::stderr().write_all(out.as_bytes())?;
        }
        match read_key(
            keys,
            session,
            query,
            false,
            single,
            *filtering,
            (point, undo),
        )? {
            Key::Cancel => return Ok(None),
            Key::Changed => {
                painted = None;
                dirty = true;
                changed = true;
                *selected = 0;
            }
            Key::Replay(byte) => {
                if !matches!(byte, b'/' | b' ') || last_suffix != Some(byte) {
                    keys.queued.push_front(byte);
                }
                pending_move = Some(Key::Accept);
            }
            Key::Paste => unreachable!(),
            Key::Toggle => pending_move = Some(Key::Toggle),
            Key::Delete => {
                keys.unread(b"\x1b[3~");
                pending_move = Some(Key::Accept);
            }
            key @ (Key::Accept
            | Key::Up
            | Key::Down
            | Key::PageUp
            | Key::PageDown
            | Key::Above
            | Key::Below
            | Key::Left
            | Key::Right) => pending_move = Some(key),
            Key::Ignore => {}
        }
    }
}

pub(super) fn history(
    filter: &mut Filter,
    query: &mut String,
    history: &crate::history::History,
    session: &Session,
    keys: &mut Keys,
    screen: &mut Screen,
    selected: &mut usize,
) -> io::Result<Option<String>> {
    let mark = selection_mark(session);
    let point = &mut filter.point;
    let undo = &mut filter.undo;
    let rows = page_rows(screen, 1);
    let mut snapshot = None;
    let mut refresh = true;
    let mut previous_query = String::new();
    let mut painted = None;
    loop {
        let offset = *selected / rows * rows;
        let wanted = offset + rows;
        let opening = snapshot.is_none();
        if opening {
            // Opening the journal can block on an external filesystem.
            draw(
                screen,
                *point,
                &mut std::iter::empty(),
                0,
                mark,
                query,
                "(searching)",
            );
            io::stderr().write_all(screen.output.as_bytes())?;
        }
        let filter = snapshot.get_or_insert_with(|| crate::history::Filter::new(session, history));
        let waiting = &|| keys.input_pending();
        if refresh {
            painted = None;
            filter.refine(session, &previous_query, query);
            previous_query.clear();
            if query.len() <= 1024 {
                previous_query.push_str(query);
            }
            // Echo before I/O. A complete retained page needs only one frame.
            if filter.hits.is_empty() {
                if !opening {
                    draw(
                        screen,
                        *point,
                        &mut std::iter::empty(),
                        0,
                        mark,
                        query,
                        "(searching)",
                    );
                    io::stderr().write_all(screen.output.as_bytes())?;
                }
                filter.fill(session, query, 1, waiting);
            }
            if !filter.hits.is_empty() && filter.hits.len() < wanted && !filter.exhausted() {
                draw(
                    screen,
                    *point,
                    &mut std::iter::once(Row::plain(&filter.hits[0])),
                    0,
                    mark,
                    query,
                    "",
                );
                io::stderr().write_all(screen.output.as_bytes())?;
            }
        }
        filter.fill(session, query, wanted, waiting);
        if filter.exhausted() {
            *selected = (*selected).min(filter.hits.len().saturating_sub(1));
        }
        let offset = *selected / rows * rows;
        let end = (offset + rows).min(filter.hits.len());
        let stable = screen.height > rows && screen.width >= mark.0.len() && *selected < end;
        if let Some((old, old_end)) = painted
            && stable
            && old_end == end
            && (offset..end).contains(&old)
            && old != *selected
        {
            let out = &mut screen.output;
            out.clear();
            let from = old - offset + 1;
            let to = *selected - offset + 1;
            let _ = write!(
                out,
                "\r\x1b[{from}B{}\r\x1b[{}{}{}",
                mark.1,
                from.abs_diff(to),
                if to > from { 'B' } else { 'A' },
                mark.0
            );
            Row::plain(&filter.hits[*selected]).draw(out, screen.width - mark.1.len(), false);
            let _ = write!(out, "\x1b[{to}A\r\x1b[{}C", screen.column);
        } else {
            draw(
                screen,
                *point,
                &mut filter
                    .hits
                    .iter()
                    .skip(offset)
                    .take(rows)
                    .map(|s| Row::plain(s)),
                *selected - offset,
                mark,
                query,
                if filter.exhausted() {
                    "(no matches)"
                } else {
                    "(searching)"
                },
            );
        }
        painted = stable.then_some((*selected, end));
        io::stderr().write_all(screen.output.as_bytes())?;
        refresh = false;
        match read_key(keys, session, query, true, false, true, (point, undo))? {
            Key::Cancel => return Ok(None),
            Key::Accept => {
                filter.fill(session, query, *selected + 1, &|| {
                    crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
                });
                *selected = (*selected).min(filter.hits.len().saturating_sub(1));
                if *selected < filter.hits.len() {
                    return Ok(Some(filter.hits[*selected].to_string()));
                }
                continue;
            }
            Key::Up | Key::Above => {
                *selected = selected.saturating_sub(1);
                continue;
            }
            Key::Down | Key::Below => {
                if !filter.exhausted() || *selected + 1 < filter.hits.len() {
                    *selected += 1;
                }
                continue;
            }
            Key::PageUp
            | Key::PageDown
            | Key::Replay(_)
            | Key::Paste
            | Key::Ignore
            | Key::Left
            | Key::Right
            | Key::Toggle
            | Key::Delete => continue,
            Key::Changed => {}
        }
        refresh = true;
        *selected = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::query_matcher;
    use crate::session::CharacterLocale::{Turkic, Utf8};

    #[test]
    fn text_width_is_the_sum_of_its_labels() {
        use unicode_segmentation::UnicodeSegmentation;
        let parts = [
            "a",
            " ",
            "あ",
            "é",
            "e\u{301}",
            "\u{a0}",
            "©",
            "\u{81}",
            "\u{9f}",
            "\x01",
            "\x7f",
            "\r",
            "\n",
            "👩\u{200d}💻",
            "\u{200d}",
            "❤\u{fe0f}",
            "\u{fe0f}",
            "🇯",
            "한",
        ];
        for i in 0..parts.len().pow(4) {
            let mut n = i;
            let text: String = std::iter::repeat_with(|| {
                let part = parts[n % parts.len()];
                n /= parts.len();
                part
            })
            .take(4)
            .collect();
            // Joined emoji of separate clusters are the terminal's business.
            let expected: usize = text.graphemes(true).map(super::label_width).sum();
            if text.chars().any(char::is_control) || text.is_ascii() {
                assert_eq!(super::text_width(&text), expected, "{text:?}");
            }
        }
    }

    #[test]
    fn picker_matches_overlapping_and_folded_queries() {
        for (query, choice, fold, locale, expected) in [
            (
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaak",
                "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAK",
                true,
                Utf8,
                true,
            ),
            (
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaai",
                "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAI",
                true,
                Turkic,
                false,
            ),
            ("z0", "v0Z0", true, Utf8, true),
            ("z0", "000000000000", true, Utf8, false),
            ("a1a", "A1A1a", true, Utf8, true),
            ("item12", "12", true, Utf8, false),
            ("z0", "v0Z0", false, Utf8, false),
            ("k0", "K0", true, Utf8, true),
            ("k123", "K123", true, Utf8, true),
            ("k123", "K123", false, Utf8, false),
            ("İ12報告345", "i12報告345", true, Turkic, true),
            ("İ12報告345", "i12報告346", true, Turkic, false),
            ("Ab12", "Ab12", false, Utf8, true),
            ("Ab12", "ab12", false, Utf8, false),
            ("i1", "İ1", true, Turkic, true),
            ("i1", "I1", true, Turkic, false),
        ] {
            assert_eq!(
                query_matcher(query, fold, locale)(choice),
                expected,
                "{choice}/{query}"
            );
        }
    }
}
