use super::{
    Action, EditorState, Input, Session, char_count, char_offset, next, previous, word_end,
    word_start,
};

// Arrows move between logical lines of a pasted draft before recalling history.
pub(super) fn vertical_cursor(text: &str, cursor: usize, up: bool) -> Option<usize> {
    use unicode_width::UnicodeWidthStr;
    let line = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let width = |s: &str| {
        if s.starts_with(char::is_control) {
            2
        } else {
            s.width()
        }
    };
    let (start, end) = if up {
        let end = line.checked_sub(1)?;
        (text[..end].rfind('\n').map_or(0, |i| i + 1), end)
    } else {
        let start = cursor + text[cursor..].find('\n')? + 1;
        (
            start,
            text[start..].find('\n').map_or(text.len(), |i| start + i),
        )
    };
    // In a printable ASCII row, byte offsets are display columns. Inspect the
    // next byte too: a combining character can attach to the last ASCII byte.
    let printable = |bytes: &[u8]| bytes.iter().all(|b| (b' '..=b'~').contains(b));
    let prefix = &text[line..cursor];
    let col = if printable(prefix.as_bytes()) {
        prefix.len()
    } else {
        prefix.graphemes(true).map(width).sum()
    };
    let target = &text.as_bytes()[start..end];
    let offset = col.min(target.len());
    if target.get(offset).is_none_or(u8::is_ascii) && printable(&target[..offset]) {
        return Some(start + offset);
    }
    let mut point = start;
    let mut cells = 0;
    use unicode_segmentation::UnicodeSegmentation;
    for grapheme in text[start..end].graphemes(true) {
        cells += width(grapheme);
        if cells > col {
            break;
        }
        point += grapheme.len();
    }
    Some(point)
}

pub(super) fn edit_and_execute(
    session: &mut Session,
    mut text: String,
    vi: bool,
    status: u8,
    queued: std::collections::VecDeque<u8>,
) -> Input {
    let configured = if vi && session.posix {
        None
    } else {
        session
            .get("VISUAL")
            .filter(|s| !s.is_empty())
            .or_else(|| session.get("EDITOR").filter(|s| !s.is_empty()))
    };
    let editor = configured
        .as_deref()
        .unwrap_or(if vi { "vi" } else { "emacs" });
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let result = crate::history::commands::edit_text(session, editor, &text, status);
    session.editor_queue = queued;
    match result {
        Ok(Ok(mut edited)) => {
            if !edited.ends_with('\n') {
                edited.push('\n');
            }
            Input::Line(edited)
        }
        Ok(Err(flow @ crate::Flow::Exit(_))) => Input::Control(flow),
        Ok(Err(_)) => Input::Cancel,
        Err(e) => {
            diagnostic!("{editor}: {e}");
            Input::Cancel
        }
    }
}

impl EditorState {
    pub(super) fn insert_last_argument(
        &mut self,
        history: &[String],
        position: usize,
        text: &mut String,
        cursor: &mut usize,
        mark: &mut usize,
    ) {
        let (end, replace) = self.last_argument.unwrap_or((position, false));
        if replace {
            self.undo.apply(text, cursor);
        }
        let next = end.checked_sub(1);
        let argument = next
            .and_then(|i| history.get(i))
            .and_then(|line| crate::parser::last_history_argument(line));
        if let Some(argument) = argument {
            *mark = char_count(&text[..*cursor]);
            self.appended = (!replace && *cursor == text.len()).then_some(*cursor);
            self.undo.insert(text, cursor, argument);
        }
        self.last_argument = Some((next.unwrap_or(0), argument.is_some()));
    }

    pub(super) fn expand_history(
        &mut self,
        session: &mut Session,
        text: &mut String,
        cursor: &mut usize,
        magic_space: bool,
    ) {
        let Ok(result) = crate::history::expand::expand(session, text) else {
            if magic_space {
                self.undo.insert(text, cursor, " ");
            }
            return;
        };
        let at_start = *cursor == 0;
        let suffix = text.len() - *cursor;
        if let std::borrow::Cow::Owned(expanded) = result.text {
            self.undo.replace(text, 0..text.len(), &expanded, *cursor);
            *cursor = text.len();
        }
        if magic_space {
            *cursor = if at_start {
                0
            } else {
                text.len().saturating_sub(suffix)
            };
            while !text.is_char_boundary(*cursor) {
                *cursor -= 1;
            }
            self.undo.insert(text, cursor, " ");
        }
    }

    pub(super) fn accept_suggestion(
        &mut self,
        history: &mut super::History,
        session: &Session,
        view: &mut super::View,
        text: &mut String,
        cursor: &mut usize,
    ) {
        if text.is_empty() {
            return;
        }
        history.ensure(session, view, false, &|| false);
        if let Some(suffix) = self
            .history_check
            .select(history, session, view, text, &|| false)
        {
            self.undo.insert(text, cursor, suffix);
        }
    }

    pub(super) fn kill(
        &mut self,
        action: Action,
        text: &mut String,
        mut cursor: usize,
        mark: &mut usize,
        session: &mut Session,
    ) -> usize {
        let (lo, hi) = match action {
            Action::Kill => (cursor, text.len()),
            Action::WholeLine => (0, text.len()),
            Action::RubFilename => {
                let sep = |c: char| c == '/' || c.is_whitespace();
                let head = text[..cursor].trim_end_matches(sep);
                (head.trim_end_matches(|c| !sep(c)).len(), cursor)
            }
            Action::KillWord => (cursor, word_end(text, cursor)),
            Action::RubWord => (
                text[..cursor]
                    .trim_end_matches([' ', '\t'])
                    .trim_end_matches(|c| !matches!(c, ' ' | '\t'))
                    .len(),
                cursor,
            ),
            Action::KillBackWord => (word_start(text, cursor), cursor),
            Action::Cut | Action::Copy => {
                let point = char_offset(text, *mark);
                (point.min(cursor), point.max(cursor))
            }
            _ => (0, cursor),
        };
        let sets_mark = match action {
            Action::WholeLine => true,
            Action::Cut | Action::Copy => {
                let removed = if action == Action::Cut { hi - lo } else { 0 };
                // Four UTF-8 bytes still guarantee at least one scalar.
                if *mark > (text.len() - removed) / 4 {
                    let count = char_count(text) - char_count(&text[lo..lo + removed]);
                    *mark = (*mark).min(count);
                }
                false
            }
            Action::Kill | Action::KillWord | Action::KillBackWord => !session.vi,
            _ => !session.vi && cursor != 0,
        };
        if sets_mark {
            *mark = char_count(&text[..lo]);
        }
        if lo == hi {
            self.killing = matches!(action, Action::Copy | Action::Cut | Action::WholeLine);
            return cursor;
        }
        let killed = session.editor_kill.entry(self.killing);
        if action != Action::Copy {
            self.undo.record(text, lo..hi, 0, cursor, false);
        }
        if !self.killing && lo == 0 && hi == text.len() && hi > 0 && action != Action::Copy {
            std::mem::swap(killed, text);
            text.clear();
            cursor = 0;
        } else {
            if !self.killing || session.vi {
                killed.clear();
            }
            if self.killing && lo < cursor && action != Action::WholeLine {
                killed.insert_str(0, &text[lo..hi]);
            } else {
                killed.push_str(&text[lo..hi]);
            }
            if action != Action::Copy {
                text.replace_range(lo..hi, "");
                cursor = lo;
            }
        }
        self.killing = true;
        cursor
    }

    pub(super) fn change_word_case(
        &mut self,
        action: Action,
        text: &mut String,
        cursor: usize,
        locale: crate::session::CharacterLocale,
    ) -> usize {
        let end = word_end(text, cursor);
        let start = end
            - text[cursor..end]
                .trim_start_matches(|c: char| !c.is_alphanumeric())
                .len();
        if text[start..end].is_ascii() && !matches!(locale, crate::session::CharacterLocale::Turkic)
        {
            self.undo
                .record(text, start..end, end - start, cursor, false);
            let word = &mut text[start..end];
            if action == Action::UpperWord {
                word.make_ascii_uppercase();
            } else {
                word.make_ascii_lowercase();
                if action == Action::CapitalWord
                    && let Some(first) = word.get_mut(..1)
                {
                    first.make_ascii_uppercase();
                }
            }
            end
        } else {
            let word = text[start..end].to_owned();
            let replacement = if action == Action::CapitalWord {
                crate::pattern::capitalize(word, locale)
            } else {
                crate::pattern::case_chars(word, action == Action::UpperWord, true, None, locale)
            };
            self.undo.replace(text, start..end, &replacement, cursor);
            start + replacement.len()
        }
    }

    pub(super) fn transpose(&mut self, action: Action, text: &mut String, cursor: usize) -> usize {
        let (start, split, right, end) = if action == Action::TransposeWords {
            let end = word_end(text, cursor);
            let right = word_start(text, end);
            let left = word_start(text, right);
            let split = word_end(text, left);
            if left >= split || split > right || right >= end {
                return cursor;
            }
            (left, split, right, end)
        } else {
            if cursor == 0 {
                return cursor;
            }
            let end = if cursor == text.len() {
                cursor
            } else {
                next(text, cursor)
            };
            let right = previous(text, end);
            if right == 0 {
                return cursor;
            }
            (previous(text, right), right, right, end)
        };
        self.scratch.clear();
        self.scratch.push_str(&text[right..end]);
        self.scratch.push_str(&text[split..right]);
        self.scratch.push_str(&text[start..split]);
        if action == Action::TransposeWords {
            self.undo.replace(text, start..end, &self.scratch, cursor);
        } else {
            self.undo
                .record(text, start..end, end - start, cursor, false);
            text.replace_range(start..end, &self.scratch);
        }
        end
    }

    pub(super) fn execute_binding(
        &mut self,
        session: &mut Session,
        command: &str,
        status: u8,
        text: &mut String,
        cursor: &mut usize,
        mark: &mut usize,
    ) -> crate::Flow {
        let vars = session.bind(&[
            ("READLINE_LINE".into(), text.clone()),
            (
                "READLINE_POINT".into(),
                text[..*cursor].chars().count().to_string(),
            ),
            ("READLINE_MARK".into(), mark.to_string()),
        ]);
        let flow = crate::eval_text(session, command, status);
        self.undo.boundary();
        if let Some(updated) = session.get("READLINE_LINE")
            && updated != text.as_str()
        {
            let len = text.len();
            self.undo.replace(text, 0..len, &updated, *cursor);
            *cursor = text.len();
            *mark = 0;
        }
        // Readline keeps the position left by the edit for a non-decimal value.
        let offset = |name| {
            session
                .get(name)?
                .trim()
                .parse::<i64>()
                .ok()
                .map(|n| n.max(0) as usize)
        };
        if let Some(n) = offset("READLINE_POINT") {
            *cursor = char_offset(text, n);
        }
        if let Some(n) = offset("READLINE_MARK") {
            *mark = n.min(text.chars().count());
        }
        session.restore(vars);
        flow
    }
}

#[cfg(test)]
mod tests {
    use super::vertical_cursor;

    #[test]
    fn arrows_preserve_display_columns_at_grapheme_boundaries() {
        for (target, source, expected) in [
            ("abc", "0123", 3),
            ("a\u{301}b", "x", "a\u{301}".len()),
            ("a\u{301}b", "xx", "a\u{301}b".len()),
            ("a日本", "xx", 1),
            ("東京ab", "東京a", "東京a".len()),
            ("12345", "a\tb", 4),
            ("\tABC", "x", 0),
            ("", "longer", 0),
        ] {
            let text = format!("{target}\n{source}");
            assert_eq!(vertical_cursor(&text, text.len(), true), Some(expected));
            let text = format!("{source}\n{target}");
            assert_eq!(
                vertical_cursor(&text, source.len(), false),
                Some(source.len() + 1 + expected)
            );
        }
        assert_eq!(vertical_cursor("only", 3, false), None);
        assert_eq!(vertical_cursor("only", 3, true), None);
    }
}
