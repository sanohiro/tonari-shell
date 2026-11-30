use super::{
    Action, EditorState, Input, Session, char_offset, next, previous, word_end, word_start,
};

// Arrows move between logical lines of a pasted draft before recalling history.
pub(super) fn vertical_cursor(text: &str, cursor: usize, up: bool) -> Option<usize> {
    use unicode_width::UnicodeWidthStr;
    let line = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let col = text[line..cursor].width();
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
    let mut point = start;
    let mut cells = 0;
    use unicode_segmentation::UnicodeSegmentation;
    for grapheme in text[start..end].graphemes(true) {
        cells += grapheme.width();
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

#[derive(Default)]
pub(super) struct HistoryCheck {
    last: Option<(String, bool)>,
}

impl HistoryCheck {
    // Most history rows are free text. Only a known failed lookup or a simple
    // file-consuming command needs verification before it is painted.
    pub(super) fn cached(&self, text: &str, suffix: &str, missing: Option<&str>) -> Option<bool> {
        if suffix.is_empty() {
            return Some(true);
        }
        let split = text.find([' ', '\t']);
        let possible = |cmd: &str| {
            split.map_or_else(
                || {
                    cmd.strip_prefix(text).is_some_and(|end| {
                        suffix
                            .strip_prefix(end)
                            .is_some_and(|tail| tail.is_empty() || tail.starts_with([' ', '\t']))
                    })
                },
                |i| &text[..i] == cmd,
            )
        };
        if !["cd", "pushd", "cat", "ls", "less"]
            .into_iter()
            .any(possible)
            && !missing.is_some_and(possible)
        {
            return Some(true);
        }
        self.last
            .as_ref()
            .and_then(|(line, ok)| (line.strip_prefix(text) == Some(suffix)).then_some(*ok))
    }

    pub(super) fn allows(
        &mut self,
        text: &str,
        suffix: &str,
        session: &Session,
        missing: Option<&str>,
        waiting: &impl Fn() -> bool,
    ) -> bool {
        if let Some(ok) = self.cached(text, suffix, missing) {
            return ok;
        }
        if text.len().saturating_add(suffix.len()) > 4096 {
            return true;
        }
        let line = format!("{text}{suffix}");
        let command = line.split([' ', '\t']).next().unwrap_or("");
        let retry = Some(command) == missing
            && !(session.functions.contains_key(command)
                || session.reads_aliases() && session.aliases.get(command).is_some()
                || crate::execute::builtin_names().contains(&command)
                    && !session.disabled_builtins.contains(command));
        let Some((operand, search)) = session.passive_lookup(|| {
            (
                crate::complete::inline::required_path(&line, session),
                retry.then(|| session.search_path(&[]).into_owned()),
            )
        }) else {
            return false;
        };
        let checked = if operand.is_none() && search.is_none() {
            Some(true)
        } else {
            let command = command.to_owned();
            thread_local! { static WORKER: super::probe::Worker = Default::default(); }
            WORKER.with(|worker| {
                worker.run(
                    std::time::Instant::now() + std::time::Duration::from_millis(20),
                    waiting,
                    move |stop| {
                        if let Some(path) = search {
                            for dir in crate::execute::search_directories(&path) {
                                if stop() {
                                    return None;
                                }
                                if crate::execute::executable(&dir.join(&command)) {
                                    return Some(true);
                                }
                            }
                            return Some(false);
                        }
                        let (path, directory) = operand?;
                        Some(match path.metadata() {
                            Ok(meta) => !directory || meta.is_dir(),
                            Err(error) => !matches!(
                                error.kind(),
                                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                            ),
                        })
                    },
                )
            })
        };
        if let Some(ok) = checked {
            self.last = Some((line, ok));
        }
        checked.unwrap_or(false)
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
            *mark = if text[..*cursor].is_ascii() {
                *cursor
            } else {
                text[..*cursor].chars().count()
            };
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
        let missing = history.last_missing.clone();
        history.ensure(session, view, false, &|| false);
        let suffix = match history.suggestion(session.history.as_deref(), text, true, || true) {
            Some(s) => Some(s),
            None => history.older_suggestion(session, view, text, &|| false),
        };
        if let Some(suffix) = suffix
            && self
                .history_check
                .allows(text, suffix, session, missing.as_deref(), &|| false)
        {
            self.undo.insert(text, cursor, suffix);
        }
    }

    pub(super) fn kill(
        &mut self,
        action: Action,
        text: &mut String,
        mut cursor: usize,
        mark: usize,
        ring: &mut super::KillRing,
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
                let point = char_offset(text, mark);
                (point.min(cursor), point.max(cursor))
            }
            _ => (0, cursor),
        };
        if lo == hi {
            return cursor;
        }
        let killed = ring.entry(self.killing);
        if action != Action::Copy {
            self.undo.record(text, lo..hi, 0, cursor, false);
        }
        if !self.killing && lo == 0 && hi == text.len() && hi > 0 && action != Action::Copy {
            std::mem::swap(killed, text);
            text.clear();
            cursor = 0;
        } else if lo != hi {
            if !self.killing {
                killed.clear();
            }
            if self.killing && lo < cursor {
                killed.insert_str(0, &text[lo..hi]);
            } else {
                killed.push_str(&text[lo..hi]);
            }
            if action != Action::Copy {
                text.replace_range(lo..hi, "");
                cursor = lo;
            }
        }
        self.killing = action != Action::Copy;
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
