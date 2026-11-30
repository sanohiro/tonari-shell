use super::Action;

pub(super) struct Recall {
    index: usize,
    end: usize,
    draft: String,
    cursor: usize,
    filter: Option<Matches>,
}

#[derive(Default)]
struct Matches {
    // Source indices, newest first. Inspect each skipped history row at most once.
    rows: Vec<usize>,
    seen: foldhash::HashSet<String>,
    position: usize,
    exhausted: bool,
}

impl Recall {
    pub(super) fn new(end: usize) -> Self {
        Self {
            index: end,
            end,
            draft: String::new(),
            cursor: 0,
            filter: None,
        }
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

    pub(super) fn search(
        &mut self,
        lines: &[String],
        query: &str,
        reverse: bool,
        text: &mut String,
        cursor: &mut usize,
    ) {
        if query.is_empty() {
            return;
        }
        let pos = self.index.min(lines.len());
        let prefix = query.strip_prefix('^');
        let matches = |s: &String| prefix.map_or_else(|| s.contains(query), |p| s.starts_with(p));
        let found = if reverse {
            lines[..pos].iter().rposition(matches)
        } else {
            let start = pos.saturating_add(1).min(lines.len());
            lines[start..].iter().position(matches).map(|i| start + i)
        };
        if let Some(i) = found {
            if pos == lines.len() {
                self.draft.clone_from(text);
                self.cursor = *cursor;
            }
            self.index = i;
            self.filter = None;
            text.clone_from(&lines[i]);
            *cursor = 0;
        }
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
            self.filter = None;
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
                        for (i, line) in lines[..start].iter().enumerate().rev() {
                            if line.starts_with(prefix)
                                && if anchor {
                                    matches.rows.last().is_none_or(|&last| lines[last] != *line)
                                } else {
                                    !matches.seen.contains(line)
                                        && matches.seen.insert(line.clone())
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
            self.index = next;
            if let Some(line) = lines.get(next) {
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
