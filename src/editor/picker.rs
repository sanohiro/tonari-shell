// The picker owns only its query. The draft and its cursor stay in the editor
// until the user accepts a single, normally quoted completion.
use super::listing::{Row, Styles};
use super::{Keys, Screen};
use crate::Session;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn page_rows(screen: &Screen) -> usize {
    const MAX_ROWS: usize = 8;
    screen.height.saturating_sub(1).clamp(1, MAX_ROWS)
}

pub(super) fn label(out: &mut String, text: &str, mut cells: usize) -> usize {
    let start = cells;
    for cluster in text.graphemes(true) {
        let w = label_width(cluster);
        if w > cells {
            break;
        }
        cells -= w;
        super::push_visible(out, cluster);
    }
    start - cells
}

fn label_width(cluster: &str) -> usize {
    if cluster.starts_with(char::is_control) {
        cluster.chars().count() * 2
    } else {
        cluster.width()
    }
}

fn draw<'a>(
    screen: &mut Screen,
    heading: &str,
    page: &mut dyn Iterator<Item = Row<'a>>,
    selected_row: usize,
    query: &str,
    empty: &str,
) {
    let out = &mut screen.output;
    super::begin_redraw(out, screen.row);
    let prefix = label(out, heading, screen.width);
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
        choice.draw(out, screen.width - prefix);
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

fn query_matcher(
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
        value
            .char_indices()
            .any(|(at, _)| crate::pattern::folded_prefix(&value[at..], needle, locale).is_some())
    }
}

pub(super) fn choose(
    completion: &crate::complete::Completion,
    keys: &mut Keys,
    screen: &mut Screen,
    session: &Session,
    query: &mut String,
    selected: &mut usize,
) -> io::Result<Option<usize>> {
    let choices = &completion.choices;
    let styles = Styles::new(session);
    // The first page has at most eight rows, even in a directory with thousands
    // of files. Query execute permission only when a row first becomes visible.
    let mut kinds = if styles.decorated() {
        vec![None; choices.len()]
    } else {
        Vec::new()
    };
    let mut hits = Vec::new();
    let mut scanned = 0;
    let mut refine = false;
    let mut accepting = false;
    let locale = session.character_locale();
    let rows = page_rows(screen);
    loop {
        // Preserve source order, and resume scanning only when the user
        // navigates past the matches already found for this query.
        let wanted = (*selected / rows + 1) * rows;
        if refine || hits.len() < wanted && scanned < choices.len() {
            if query.is_empty() {
                let end = wanted.min(choices.len());
                hits.extend(scanned..end);
                scanned = end;
            } else {
                let matches = query_matcher(query, session.bindings.ignore_case, locale);
                if std::mem::take(&mut refine) {
                    hits.retain(|&i| matches(&choices[i]));
                }
                while scanned < choices.len() && hits.len() < wanted {
                    if scanned.is_multiple_of(128) {
                        if crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
                            || crate::traps::input_interrupted()
                            || super::RESIZED.load(std::sync::atomic::Ordering::Relaxed)
                        {
                            return Err(io::ErrorKind::Interrupted.into());
                        }
                        if !accepting && keys.input_pending() {
                            break;
                        }
                    }
                    let index = scanned;
                    scanned += 1;
                    if matches(&choices[index]) {
                        hits.push(index);
                    }
                }
            }
        }
        if scanned == choices.len() {
            *selected = (*selected).min(hits.len().saturating_sub(1));
        }
        if std::mem::take(&mut accepting)
            && let Some(&index) = hits.get(*selected)
        {
            return Ok(Some(index));
        }
        let offset = *selected / rows * rows;
        let mut page = hits.iter().skip(offset).take(rows).map(|&i| {
            styles.row(completion, i, || {
                *kinds[i].get_or_insert_with(|| completion.kind(i, session))
            })
        });
        draw(
            screen,
            "filter> ",
            &mut page,
            *selected - offset,
            query,
            if scanned == choices.len() {
                "(no matches)"
            } else {
                "(searching)"
            },
        );
        io::stderr().write_all(screen.output.as_bytes())?;
        let old_len = query.len();
        match read_key(keys, session, query, false)? {
            Key::Changed => {}
            Key::Cancel => return Ok(None),
            Key::Accept => {
                if let Some(&index) = hits.get(*selected) {
                    return Ok(Some(index));
                }
                accepting = scanned < choices.len();
                continue;
            }
            Key::Down => {
                if *selected + 1 < hits.len() || scanned < choices.len() {
                    *selected += 1;
                }
                continue;
            }
            Key::Up => {
                *selected = selected.saturating_sub(1);
                continue;
            }
            Key::Ignore => continue,
        }
        *selected = 0;
        refine = query.len() > old_len;
        if !refine {
            scanned = 0;
            hits.clear();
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
    let rows = page_rows(screen);
    let mut snapshot = None;
    let mut refresh = true;
    loop {
        let offset = *selected / rows * rows;
        let wanted = offset + rows;
        if refresh {
            draw(
                screen,
                "history> ",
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
                    "history> ",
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
            "history> ",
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
