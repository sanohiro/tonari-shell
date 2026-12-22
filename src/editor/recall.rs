use super::Action;

pub(super) struct Recall {
    index: usize,
    end: usize,
    draft: String,
    cursor: usize,
    filter: Option<Matches>,
    // Recalled rows with changes, until the line is accepted.
    preview: bool,
    changed: foldhash::HashMap<usize, String>,
}

#[derive(Default)]
struct Matches {
    // Source indices, newest first. Inspect each skipped history row at most once.
    rows: Vec<usize>,
    // History stays stable until the prefix search ends. Keep row
    // numbers instead of a second copy of every matching command.
    seen: foldhash::HashMap<u64, usize>,
    position: usize,
    exhausted: bool,
}

// The text of a row with its changes.
fn shown<'a>(
    changed: &'a foldhash::HashMap<usize, String>,
    lines: &'a [String],
    index: usize,
) -> Option<&'a String> {
    changed.get(&index).or_else(|| lines.get(index))
}

impl Recall {
    pub(super) fn new(end: usize) -> Self {
        Self {
            index: end,
            end,
            draft: String::new(),
            cursor: 0,
            filter: None,
            preview: false,
            changed: Default::default(),
        }
    }

    // Keep the changes to a row before its text is replaced.
    fn leave(&mut self, lines: &[String], text: &str) {
        // Search displays the saved line. Leaving that preview unchanged
        // must not undo an earlier edit made through ordinary recall.
        let preview = std::mem::take(&mut self.preview);
        let Some(line) = lines.get(self.index) else {
            return;
        };
        if text != line {
            text.clone_into(self.changed.entry(self.index).or_default());
        } else if !preview && !self.changed.is_empty() {
            self.changed.remove(&self.index);
        }
    }

    fn row<'a>(&'a self, lines: &'a [String], index: usize) -> Option<&'a String> {
        shown(&self.changed, lines, index)
    }

    // Until a nonempty prefix or an older row is requested we can
    // navigate the session suffix alone, without decoding the journal.
    pub(super) fn local_step(&self, action: Action, cursor: usize) -> bool {
        match action {
            Action::Up => self.index > 0,
            Action::Down => true,
            Action::PrefixUp | Action::PrefixDown => {
                let prefix = if self.filter.is_some() {
                    self.cursor
                } else {
                    cursor
                };
                prefix == 0 && (action == Action::PrefixDown || self.index > 0)
            }
            _ => false,
        }
    }

    pub(super) fn prepend_history(&mut self, end: usize) {
        // Only an unfiltered cursor can precede the initial import.
        self.index = end.saturating_sub(self.end - self.index);
        if !self.changed.is_empty() {
            self.changed = self
                .changed
                .drain()
                .map(|(row, line)| (end.saturating_sub(self.end - row), line))
                .collect();
        }
        self.end = end;
    }

    pub(super) fn position(&self) -> usize {
        self.index
    }

    pub(super) fn on_match(&self, end: usize) -> bool {
        self.filter.is_some() && self.index < end
    }

    pub(super) fn edited(&mut self, end: usize) {
        if self.filter.take().is_some() {
            self.index = end;
        }
    }

    pub(super) fn resume_search(
        &mut self,
        lines: &[String],
        index: usize,
        draft: String,
        cursor: usize,
    ) {
        let end = lines.len();
        if self.end == end {
            self.leave(lines, &draft);
        } else {
            self.changed.clear();
        }
        if self.index == self.end || self.end != end {
            self.draft = draft;
            self.cursor = cursor;
        }
        self.end = end;
        self.index = index;
        self.preview = true;
        self.filter = None;
    }

    pub(super) fn search(
        &mut self,
        lines: &[String],
        query: &str,
        reverse: bool,
        text: &mut String,
        cursor: &mut usize,
    ) -> bool {
        if query.is_empty() {
            return false;
        }
        let pos = self.index.min(lines.len());
        let prefix = query.strip_prefix('^');
        let matches = |s: &String| prefix.map_or_else(|| s.contains(query), |p| s.starts_with(p));
        // A changed row is found by the text that it shows.
        let shown = |i: usize| self.row(lines, i).is_some_and(matches);
        let found = if reverse {
            if self.changed.is_empty() {
                lines[..pos].iter().rposition(matches)
            } else {
                (0..pos).rposition(shown)
            }
        } else {
            let start = pos.saturating_add(1).min(lines.len());
            if self.changed.is_empty() {
                lines[start..].iter().position(matches).map(|i| start + i)
            } else {
                (start..lines.len()).find(|&i| shown(i))
            }
        };
        if let Some(i) = found {
            if pos == lines.len() {
                self.draft.clone_from(text);
                self.cursor = *cursor;
            }
            self.leave(lines, text);
            self.index = i;
            self.filter = None;
            text.clone_from(self.row(lines, i).unwrap_or(&lines[i]));
            *cursor = 0;
            return true;
        }
        false
    }

    pub(super) fn navigate(
        &mut self,
        action: Action,
        steps: usize,
        lines: &[String],
        text: &mut String,
        cursor: &mut usize,
        anchor: bool,
    ) {
        use Action::*;
        if !matches!(action, PrefixUp | PrefixDown) {
            self.filter = None;
        }
        let end = lines.len();
        if self.end != end {
            self.end = end;
            self.index = end;
            self.preview = false;
            self.filter = None;
            self.changed.clear();
        }
        if self.index == end && self.filter.is_none() {
            if matches!(action, Down | LastHistory | PrefixDown) {
                return;
            }
            self.draft.clone_from(text);
            self.cursor = *cursor;
            if action == PrefixUp {
                self.filter = Some(Matches::default());
            }
        }
        let older = matches!(action, Up | PrefixUp | FirstHistory);
        let next = match self.filter.as_mut() {
            Some(matches) if self.cursor != 0 => {
                if older {
                    let target = matches.position.saturating_add(steps);
                    if target > matches.rows.len() && !matches.exhausted {
                        let prefix = &self.draft[..self.cursor];
                        let start = matches.rows.last().copied().unwrap_or(end);
                        let changed = &self.changed;
                        for (i, line) in lines[..start].iter().enumerate().rev() {
                            let line = if changed.is_empty() {
                                line
                            } else {
                                shown(changed, lines, i).unwrap_or(line)
                            };
                            if line.starts_with(prefix)
                                && if anchor {
                                    matches.rows.last().is_none_or(|&last| {
                                        shown(changed, lines, last) != Some(line)
                                    })
                                } else {
                                    use std::hash::BuildHasher;
                                    let hash = matches.seen.hasher().hash_one(line);
                                    match matches.seen.entry(hash) {
                                        std::collections::hash_map::Entry::Vacant(entry) => {
                                            entry.insert(i);
                                            true
                                        }
                                        std::collections::hash_map::Entry::Occupied(entry) => {
                                            // A hash collision must not hide a distinct row.
                                            shown(changed, lines, *entry.get()) != Some(line)
                                                && !matches.rows.iter().any(|&row| {
                                                    shown(changed, lines, row) == Some(line)
                                                })
                                        }
                                    }
                                }
                            {
                                matches.rows.push(i);
                                if matches.rows.len() == target {
                                    break;
                                }
                            }
                        }
                        matches.exhausted = matches.rows.len() < target;
                    }
                    matches.position = target.min(matches.rows.len());
                } else {
                    matches.position = matches.position.saturating_sub(steps);
                }
                matches
                    .position
                    .checked_sub(1)
                    .map_or(end, |i| matches.rows[i])
            }
            _ if action == FirstHistory => 0,
            _ if action == LastHistory => end,
            _ if older => self.index.saturating_sub(steps),
            _ => self.index.saturating_add(steps).min(end),
        };
        if self.index != next {
            self.leave(lines, text);
            self.index = next;
            if let Some(line) = self.row(lines, next) {
                text.clone_from(line);
                *cursor = if anchor && self.filter.is_some() {
                    self.cursor
                } else {
                    text.len()
                };
            } else {
                text.clone_from(&self.draft);
                *cursor = self.cursor;
            }
        }
    }
}

pub(super) struct Tokens {
    start: usize,
    original_point: usize,
    position: usize,
    older_rows: usize,
    pending: Vec<(usize, usize)>,
    words: Vec<std::rc::Rc<str>>,
    seen: foldhash::HashSet<std::rc::Rc<str>>,
}

impl Tokens {
    pub(super) fn at(text: &str, cursor: usize, rows: usize) -> Option<Self> {
        let range = crate::complete::token_at_cursor(text, cursor)?;
        let start = range.start;
        let word = std::rc::Rc::<str>::from(&text[range]);
        let mut seen = foldhash::HashSet::default();
        seen.insert(word.clone());
        Some(Self {
            start,
            original_point: cursor,
            position: 0,
            older_rows: rows,
            pending: Vec::new(),
            words: vec![word],
            seen,
        })
    }

    pub(super) fn navigate(
        &mut self,
        older: bool,
        session: &crate::Session,
        text: &mut String,
        cursor: &mut usize,
        undo: &mut super::Undo,
    ) {
        let next = if older {
            self.position + 1
        } else {
            self.position.saturating_sub(1)
        };
        if next == self.position {
            return;
        }
        if next == self.words.len() {
            let query = self.words[0].clone();
            let matches = super::picker::query_matcher(
                &query,
                !query.chars().any(char::is_uppercase),
                session.character_locale(),
            );
            loop {
                if let Some((start, end)) = self.pending.pop() {
                    let word = &session.history_lines()[self.older_rows][start..end];
                    if matches(word) && !self.seen.contains(word) {
                        let word = std::rc::Rc::<str>::from(word);
                        self.seen.insert(word.clone());
                        self.words.push(word);
                        break;
                    }
                } else if self.older_rows > 0 {
                    self.older_rows -= 1;
                    let line = &session.history_lines()[self.older_rows];
                    if (query.is_empty() || matches(line))
                        && let Some(spans) = crate::parser::recall_tokens(line)
                    {
                        self.pending = spans;
                    }
                } else {
                    break;
                }
            }
        }
        if let Some(word) = self.words.get(next) {
            let end = self.start + self.words[self.position].len();
            undo.replace(text, self.start..end, word, *cursor);
            self.position = next;
            *cursor = if next == 0 {
                self.original_point
            } else {
                self.start + word.len()
            };
        }
    }
}
