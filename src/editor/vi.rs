use super::{Action, EditorState, Keymap, Session, Undo, next, previous};

#[derive(Default)]
pub(super) struct State {
    count: usize,
    operator: Option<(Action, usize)>,
    last_find: Option<(u8, char)>,
}

fn class(cluster: &str, big: bool) -> u8 {
    let c = cluster.chars().next().unwrap();
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

use unicode_segmentation::UnicodeSegmentation;

fn word(text: &str, at: usize, action: Action, big: bool) -> usize {
    if action == Action::ViPrevWord {
        let mut iter = text[..at]
            .grapheme_indices(true)
            .rev()
            .skip_while(|(_, c)| c.starts_with(char::is_whitespace));
        let Some((mut start, c)) = iter.next() else {
            return 0;
        };
        let kind = class(c, big);
        for (i, _) in iter.take_while(|(_, c)| class(c, big) == kind) {
            start = i;
        }
        return start;
    }
    if action == Action::ViEndWord {
        let after = next(text, at);
        let mut iter = text[after..]
            .grapheme_indices(true)
            .skip_while(|(_, c)| c.starts_with(char::is_whitespace));
        let Some((mut last, c)) = iter.next() else {
            return previous(text, text.len());
        };
        let kind = class(c, big);
        for (i, _) in iter.take_while(|(_, c)| class(c, big) == kind) {
            last = i;
        }
        return after + last;
    }
    let mut iter = text[at..].graphemes(true).peekable();
    let Some(&first) = iter.peek() else { return at };
    let kind = class(first, big);
    let mut end = at;
    while iter.peek().is_some_and(|&c| class(c, big) == kind) {
        end += iter.next().unwrap().len();
    }
    while iter
        .peek()
        .is_some_and(|c| c.starts_with(char::is_whitespace))
    {
        end += iter.next().unwrap().len();
    }
    end
}

fn replace_chars(
    text: &mut String,
    cursor: &mut usize,
    repeat: usize,
    action: Action,
    argument: Option<char>,
    session: &Session,
    undo: &mut Undo,
) {
    // A scalar find motion may stop on a combining character inside a cluster.
    let mut point = unicode_segmentation::GraphemeCursor::new(*cursor, text.len(), true);
    let start = if point.is_boundary(text, 0).expect("complete edit buffer") {
        *cursor
    } else {
        point
            .prev_boundary(text, 0)
            .expect("complete edit buffer")
            .unwrap_or(0)
    };
    let mut end = start;
    let mut count = 0;
    for cluster in text[start..].graphemes(true).take(repeat) {
        end += cluster.len();
        count += 1;
    }
    if end == start {
        return;
    }
    let replacement = if action == Action::ViToggleCase {
        crate::pattern::convert_chars(
            text[start..end].into(),
            crate::pattern::CaseDirection::Toggle,
            true,
            None,
            session.character_locale(),
        )
    } else {
        let Some(c) = argument else {
            return;
        };
        c.encode_utf8(&mut [0; 4]).repeat(count)
    };
    // Readline groups a counted r into one undo. Restoring the first
    // replaced character is the final step and leaves point just after it.
    let restored_cursor = if action == Action::ViReplaceChar {
        next(text, start)
    } else {
        end
    };
    undo.replace(text, start..end, &replacement, restored_cursor);
    let after = start + replacement.len();
    *cursor = if action == Action::ViReplaceChar || after == text.len() {
        previous(text, after)
    } else {
        after
    };
}

impl State {
    pub(super) fn is_count_key(&self, action: Action, key: u8) -> bool {
        action == Action::ViDigit || (action == Action::Home && key == b'0' && self.count != 0)
    }

    pub(super) fn take_count(&mut self) -> usize {
        std::mem::take(&mut self.count)
    }

    fn find_motion(
        &mut self,
        key: u8,
        argument: Option<char>,
        text: &str,
        start: usize,
        count: usize,
    ) -> Option<(usize, bool)> {
        if !matches!(key, b';' | b',') {
            self.last_find = Some((key, argument?));
        }
        let (original, c) = self.last_find?;
        let forward = original.is_ascii_lowercase() != (key == b',');
        let found = if forward {
            let from = start + text[start..].chars().next()?.len_utf8();
            text[from..].match_indices(c).nth(count - 1)?.0 + from
        } else {
            text[..start].rmatch_indices(c).nth(count - 1)?.0
        };
        let target = if original.eq_ignore_ascii_case(&b't') {
            if forward {
                previous(text, found)
            } else {
                next(text, found)
            }
        } else {
            found
        };
        Some((target, forward))
    }

    pub(super) fn apply(
        &mut self,
        (action, first): (Action, u8),
        argument: Option<char>,
        text: &mut String,
        cursor: &mut usize,
        session: &mut Session,
        editor: &mut EditorState,
    ) -> Option<bool> {
        use Action::*;
        let continuing_kill = std::mem::take(&mut editor.killing);
        if self.is_count_key(action, first) {
            if first.is_ascii_digit() {
                self.count = self.count * 10 + (first - b'0') as usize;
                if self.count > 1_000_000 {
                    self.count = 0;
                    // An invalid inner count cancels the pending operator.
                    self.operator = None;
                    return Some(false);
                }
            }
            editor.killing = continuing_kill;
            return Some(false);
        }
        if self.operator.is_none()
            && matches!(
                action,
                Up | Down | PrefixUp | PrefixDown | ViFetch | ViPut | ViUndo
            )
        {
            return None;
        }
        let count = self.take_count().max(1);
        let pending = self.operator.take();
        let operator_key = matches!(action, ViChange | ViDelete | ViYank);
        if operator_key && pending.is_none() && !first.is_ascii_uppercase() {
            self.operator = Some((action, count));
            editor.killing = continuing_kill;
            return Some(false);
        }
        let mut operator = pending
            .map(|p| p.0)
            .or_else(|| operator_key.then_some(action));
        let repeat = pending.map_or(count, |p| count.saturating_mul(p.1));
        let mut start = *cursor;
        let mut end = start;
        if pending.is_some()
            && (matches!(action, Delete | Rubout) || operator_key && first.is_ascii_uppercase())
        {
            return Some(false);
        }
        if matches!(action, ViReplaceChar | ViToggleCase) && pending.is_none() {
            replace_chars(
                text,
                cursor,
                repeat,
                action,
                argument,
                session,
                &mut editor.undo,
            );
            return Some(false);
        }
        if action == ViFind {
            let Some((found, forward)) = self.find_motion(first, argument, text, start, repeat)
            else {
                return Some(false);
            };
            if operator.is_none() {
                *cursor = found;
                return Some(true);
            }
            end = if forward { next(text, found) } else { found };
        } else if action == ViSubstitute {
            operator = Some(ViChange);
            if first == b'S' {
                start = 0;
                end = text.len();
            } else {
                for _ in 0..repeat {
                    if end == text.len() {
                        break;
                    }
                    end = next(text, end);
                }
            }
        } else if operator_key {
            if let Some((op, _)) = pending {
                if op != action {
                    return Some(false);
                }
                start = 0;
            }
            end = text.len();
        } else {
            for _ in 0..repeat {
                let pos = match action {
                    Back | Rubout => previous(text, end),
                    Forward | Delete => next(text, end),
                    Home => 0,
                    ViFirstPrint => text.len() - text.trim_start().len(),
                    End => text.len(),
                    ViNextWord | ViPrevWord | ViEndWord => {
                        word(text, end, action, first.is_ascii_uppercase())
                    }
                    _ => return pending.map(|_| false),
                };
                if pos == end {
                    break;
                }
                end = pos;
            }
            if operator.is_none() && !matches!(action, Delete | Rubout) {
                *cursor = end;
                return Some(true);
            }
            if action == ViEndWord {
                end = next(text, end);
            }
            if operator == Some(ViChange)
                && action == ViNextWord
                && start < end
                && !text[start..].starts_with(char::is_whitespace)
            {
                end = start + text[start..end].trim_end().len();
            }
        }
        let range = start.min(end)..end.max(start);
        if !range.is_empty() {
            let register = session.editor_kill.entry(continuing_kill);
            register.clear();
            register.push_str(&text[range.clone()]);
            session.editor_kill.finish_kill();
            editor.killing = true;
            if operator != Some(ViYank) {
                editor.undo.record(
                    text,
                    range.clone(),
                    0,
                    range.end,
                    operator == Some(ViChange),
                );
                *cursor = range.start;
                text.replace_range(range, "");
            }
        }
        if operator == Some(ViChange) {
            session.bindings.map = Keymap::Insert;
        }
        Some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counted_replace_and_undo_use_grapheme_positions() {
        let mut text = String::from("e\u{301}b\u{301}c");
        let mut cursor = 0;
        let mut undo = Undo::default();
        replace_chars(
            &mut text,
            &mut cursor,
            2,
            Action::ViReplaceChar,
            Some('X'),
            &Session::default(),
            &mut undo,
        );
        assert_eq!((text.as_str(), cursor), ("XXc", 1));
        undo.apply(&mut text, &mut cursor);
        assert_eq!(
            (text.as_str(), cursor),
            ("e\u{301}b\u{301}c", "e\u{301}".len())
        );
    }
}
