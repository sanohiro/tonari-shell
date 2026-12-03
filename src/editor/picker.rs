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

fn preview(out: &mut String, [before, word, after]: [&str; 3], cells: usize) {
    let (end, word_width) = fitting_prefix(word, cells);
    if end < word.len() {
        compact_label(out, word, cells);
        return;
    }
    let left = end_label(out, before, cells - word_width);
    super::push_visible(out, word);
    label(out, after, cells - left - word_width);
}

enum Heading<'a> {
    History,
    Completion {
        position: usize,
        total: usize,
        line: [&'a str; 3],
    },
}

fn draw<'a>(
    screen: &mut Screen,
    heading: Heading,
    page: &mut dyn Iterator<Item = Row<'a>>,
    selected_row: usize,
    query: &str,
    empty: &str,
) {
    let out = &mut screen.output;
    super::begin_redraw(out, screen.row);
    let context = matches!(heading, Heading::Completion { .. }) && screen.height >= 3;
    let is_completion = matches!(heading, Heading::Completion { .. });
    if let Heading::Completion {
        position,
        total,
        line,
    } = heading
        && context
    {
        let counter = format!("[{position}/{total}] ");
        let available = screen.width - label(out, &counter, screen.width);
        preview(out, line, available);
        out.push_str("\r\n");
    }
    let prefix = label(
        out,
        if is_completion {
            "filter> "
        } else {
            "history> "
        },
        screen.width,
    );
    let available = screen.width - prefix;
    let mut remaining = available;
    let mut start = query.len();
    for (i, cluster) in query.grapheme_indices(true).rev() {
        let w = label_width(cluster);
        if w > remaining {
            break;
        }
        remaining -= w;
        start = i;
    }
    super::push_visible(out, &query[start..]);
    let caret = screen.width - remaining;
    let mut shown = 0;
    for (row, choice) in page.enumerate() {
        out.push_str("\r\n");
        let prefix = label(
            out,
            if row == selected_row { "> " } else { "  " },
            screen.width,
        );
        choice.draw(out, screen.width - prefix, is_completion);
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
    screen.row = usize::from(context);
    screen.tail = None;
    screen.view.invalidate();
}

enum Key {
    Changed,
    Up,
    Down,
    Accept,
    Cancel,
    Ignore,
}

fn append_paste(keys: &mut Keys, query: &mut String) -> io::Result<Key> {
    query.push_str(&keys.resume_paste(&mut |_| Ok(()))?);
    Ok(Key::Changed)
}

fn read_escape(keys: &mut Keys, session: &Session, query: &mut String) -> io::Result<Key> {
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
            Ok(true) => keys.get(),
            Err(error) => Err(error),
        };
        let b = match next {
            Ok(Some(b)) => b,
            Ok(None) => return Ok(Key::Cancel),
            Err(error) => {
                if error.kind() == io::ErrorKind::Interrupted {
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
                    (b'A' | b'Z', [_, _]) => Ok(Key::Up),
                    (b'B', [_, _]) => Ok(Key::Down),
                    (b'~', b"\x1b[200") => append_paste(keys, query),
                    _ => Ok(Key::Ignore),
                };
            }
            _ => {
                keys.queued.push_front(b);
                return Ok(if len == 1 { Key::Cancel } else { Key::Ignore });
            }
        }
    }
}

fn read_key(
    keys: &mut Keys,
    session: &Session,
    query: &mut String,
    history: bool,
) -> io::Result<Key> {
    if keys.pasting() {
        return append_paste(keys, query);
    }
    let Some(first) = keys.get()? else {
        return Ok(Key::Cancel);
    };
    Ok(match first {
        b'\r' | b'\n' => Key::Accept,
        b'\t' | 14 => Key::Down,
        18 if history => Key::Down,
        16 => Key::Up,
        7 => Key::Cancel,
        8 | 127 => {
            query.truncate(super::previous(query, query.len()));
            Key::Changed
        }
        27 => return read_escape(keys, session, query),
        32.. => {
            keys.append_burst(first, session, query)?;
            Key::Changed
        }
        _ => {
            keys.queued.push_front(first);
            Key::Cancel
        }
    })
}

pub(super) fn query_matcher(
    needle: &str,
    ignore_case: bool,
    locale: crate::session::CharacterLocale,
) -> impl Fn(&str) -> bool + '_ {
    let exact = (!ignore_case).then(|| memchr::memmem::Finder::new(needle.as_bytes()));
    let anchor = (ignore_case
        && locale != crate::session::CharacterLocale::Turkic
        && !needle.is_empty()
        && needle.is_ascii())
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
    let unicode = (ignore_case && !needle.is_ascii()).then(|| {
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
        if let Some(finder) = &exact {
            return finder.find(value.as_bytes()).is_some();
        }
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
    let count = completion
        .choices
        .len()
        .min(available.saturating_sub(1).max(1))
        .min(crate::complete::PREVIEW_ROWS);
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
        out.push_str("\r\n");
        styles
            .row(completion, i, || completion.kind(i, session))
            .draw(out, screen.width, true);
    }
    let mut bottom = screen.end_row + count;
    if available > count {
        out.push_str("\r\n");
        label(out, "Tab to filter, ↓ to select", screen.width);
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
    (completion, exact): (&mut crate::complete::Completion, Option<usize>),
    line: super::LineView,
    keys: &mut Keys,
    screen: &mut Screen,
    session: &Session,
    query: &mut String,
    selected: &mut usize,
) -> io::Result<Option<usize>> {
    let total = completion.choices.len();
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
    // Store the last completed search in generator order. An appended query
    // can only drop matches. Widening or interrupting a scan starts it afresh.
    let mut previous_query = String::new();
    let mut matched = Vec::new();
    let mut dirty = true;
    let mut pending_move = None;
    let locale = session.character_locale();
    let shared_leaf = completion.shared_leaf_prefix().map(str::to_owned);
    let mut all = true;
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
        if dirty {
            // If every basename begins with a longer, verified prefix, no exact
            // or lower-ranked match exists. Page the generator's order directly.
            all = query.is_empty()
                || shared_leaf
                    .as_deref()
                    .is_some_and(|leaf| matches!(prefix_rank(leaf), Some(2 | 3)));
        }
        if dirty && !all {
            for group in &mut hits {
                group.clear();
            }
            let contains = query_matcher(query, session.bindings.ignore_case, locale);
            let rank_leaf = !query.contains('/');
            dirty = false;
            let refine = !previous_query.is_empty() && query.starts_with(&previous_query);
            let limit = if refine {
                matched.len()
            } else {
                matched.clear();
                total
            };
            let mut kept = 0;
            for pos in 0..limit {
                if pos.is_multiple_of(128) {
                    if crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
                        || crate::traps::input_interrupted()
                        || super::RESIZED.load(std::sync::atomic::Ordering::Relaxed)
                    {
                        return Err(io::ErrorKind::Interrupted.into());
                    }
                    if pending_move.is_none() && keys.input_pending() {
                        dirty = true;
                        break;
                    }
                }
                let i = if refine { matched[pos] } else { pos };
                // A synthesized directory mark can introduce a match only at the
                // end of a slash-terminated query. Other filters rank the raw basename.
                let raw = &completion.choices[i];
                if completion.filename_pending(i)
                    && (raw.ends_with('/') && contains(raw)
                        || query.strip_suffix('/').is_some_and(|prefix| {
                            raw.ends_with(prefix)
                                || session.bindings.ignore_case
                                    && crate::pattern::strip_folded_suffix(raw, prefix, locale)
                                        .is_some()
                        }))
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
                    let mut best = prefix_rank(name).unwrap_or(4);
                    if name_part.len() != name.len() {
                        best = best.min(prefix_rank(name_part).unwrap_or(4));
                    }
                    if rank_leaf
                        && let Some((_, leaf)) = name_part.rsplit_once('/')
                        && completion.origin(i) != crate::complete::Origin::Word
                    {
                        best = best.min(prefix_rank(leaf).unwrap_or(4));
                    }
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
                hits[rank].push(i);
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
            let count = if all {
                total
            } else {
                hits.iter().map(Vec::len).sum()
            };
            *selected = (*selected).min(count.saturating_sub(1));
            let index = |mut row: usize| {
                if all {
                    return ordered_index(row, exact.filter(|_| query.is_empty()));
                }
                for group in &hits {
                    if row < group.len() {
                        return group[row];
                    }
                    row -= group.len();
                }
                unreachable!("row outside filtered candidates")
            };
            let mut empty = "(no matches)";
            match pending_move.take() {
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
                Some(Key::Down) if selected.saturating_add(1) < count => *selected += 1,
                Some(Key::Up) => *selected = selected.saturating_sub(1),
                _ => {}
            }
            let offset = *selected / rows * rows;
            let visible = offset..(offset + rows).min(count);
            for row in visible.clone() {
                completion.resolve_filename(index(row), session);
            }
            let mut page = visible.map(|row| {
                let i = index(row);
                styles.row(completion, i, || {
                    *kinds[i].get_or_insert_with(|| completion.kind(i, session))
                })
            });
            let insertion = (*selected < count && screen.height >= 3)
                .then(|| completion.select(index(*selected), line.cursor, session));
            let preview = match &insertion {
                Some((word, end)) => [&line.text[..completion.start], word, &line.text[*end..]],
                None => [&line.text[..line.cursor], "", &line.text[line.cursor..]],
            };
            draw(
                screen,
                Heading::Completion {
                    position: if count == 0 { 0 } else { *selected + 1 },
                    total: count,
                    line: preview,
                },
                &mut page,
                *selected - offset,
                query,
                empty,
            );
            io::stderr().write_all(screen.output.as_bytes())?;
        }
        match read_key(keys, session, query, false)? {
            Key::Changed => {
                *selected = 0;
                dirty = true;
            }
            Key::Cancel => return Ok(None),
            key @ (Key::Accept | Key::Up | Key::Down) => pending_move = Some(key),
            Key::Ignore => {}
        }
    }
}

pub(super) fn history(
    query: &mut String,
    history: &crate::history::History,
    session: &Session,
    keys: &mut Keys,
    screen: &mut Screen,
    selected: &mut usize,
) -> io::Result<Option<String>> {
    let rows = page_rows(screen, 1);
    let mut snapshot = None;
    let mut refresh = true;
    loop {
        let offset = *selected / rows * rows;
        let wanted = offset + rows;
        if refresh {
            draw(
                screen,
                Heading::History,
                &mut std::iter::empty(),
                0,
                query,
                "(searching)",
            );
            io::stderr().write_all(screen.output.as_bytes())?;
        }
        let filter = snapshot.get_or_insert_with(|| crate::history::Filter::new(session, history));
        let waiting = &|| keys.input_pending();
        if refresh {
            filter.rewind(session);
            filter.fill(session, query, 1, waiting);
            if let Some(first) = filter.hits.first() {
                draw(
                    screen,
                    Heading::History,
                    &mut std::iter::once(Row::plain(first.as_ref())),
                    0,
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
        let mut page = filter
            .hits
            .iter()
            .skip(offset)
            .take(rows)
            .map(|s| Row::plain(s.as_ref()));
        draw(
            screen,
            Heading::History,
            &mut page,
            *selected - offset,
            query,
            if filter.exhausted() {
                "(no matches)"
            } else {
                "(searching)"
            },
        );
        io::stderr().write_all(screen.output.as_bytes())?;
        refresh = false;
        match read_key(keys, session, query, true)? {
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
            Key::Up => {
                *selected = selected.saturating_sub(1);
                continue;
            }
            Key::Down => {
                if !filter.exhausted() || *selected + 1 < filter.hits.len() {
                    *selected += 1;
                }
                continue;
            }
            Key::Ignore => continue,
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
    fn picker_matches_overlapping_and_folded_queries() {
        for (query, choice, fold, locale, expected) in [
            ("z0", "v0Z0", true, Utf8, true),
            ("z0", "000000000000", true, Utf8, false),
            ("a1a", "A1A1a", true, Utf8, true),
            ("item12", "12", true, Utf8, false),
            ("z0", "v0Z0", false, Utf8, false),
            ("k0", "K0", true, Utf8, true),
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
