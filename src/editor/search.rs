use crate::{
    Session,
    history::{History, SearchQuery, View},
};

#[derive(Default)]
pub(super) struct ReverseSearch {
    pub(super) query: String,
    pub(super) vi_direction: Option<bool>,
    index: usize,
    pub(super) original: String,
    pub(super) original_cursor: usize,
    pub(super) pending: Vec<SearchQuery>,
    matched: Option<String>,
}

impl ReverseSearch {
    pub(super) fn new(original: &str, original_cursor: usize) -> Self {
        Self {
            original: original.to_owned(),
            original_cursor,
            ..Self::default()
        }
    }

    pub(super) fn accept(
        self,
        text: &mut String,
        cursor: &mut usize,
        undo: &mut super::Undo,
        history: &mut History,
        session: &Session,
        view: &mut View,
    ) {
        if !self.pending.is_empty()
            && let Ok(Some(found)) = history.find_command(session, view, &self.pending, &|| false)
        {
            if !self.query.is_empty() {
                history.last_search.clone_from(&self.query);
            }
            *text = found;
            *cursor = text.len();
        }
        if *text != self.original {
            undo.record(
                &self.original,
                0..self.original.len(),
                text.len(),
                self.original_cursor,
                false,
            );
        }
        if !self.query.is_empty()
            && let Some(at) = text.rfind(&self.query)
        {
            *cursor = at;
        } else if *text == self.original {
            *cursor = self.original_cursor;
        }
    }

    pub(super) fn edit_query(
        &mut self,
        action: super::Action,
        first: u8,
        keys: &mut super::Keys,
        session: &Session,
        partial: &mut Vec<u8>,
        frame: impl FnMut(&[u8]) -> std::io::Result<()>,
    ) -> std::io::Result<Option<usize>> {
        use super::Action;
        let mut shortest = None;
        match action {
            Action::Search => self.index += 1,
            Action::Rubout => {
                self.query
                    .truncate(super::previous(&self.query, self.query.len()));
                self.index = 0;
            }
            Action::Insert => {
                let start = self.query.len();
                keys.append_burst(first, session, &mut self.query)?;
                if let Some(c) = self.query[start..].chars().next() {
                    shortest = Some(start + c.len_utf8());
                    self.index = 0;
                }
            }
            Action::Paste => {
                self.query.push_str(&keys.resume_paste(partial, frame)?);
                self.index = 0;
            }
            _ => {}
        }
        Ok(shortest)
    }

    pub(super) fn wants_picker(&self, action: super::Action) -> bool {
        use super::Action;
        matches!(
            action,
            Action::Complete | Action::Up | Action::Down | Action::PrefixUp | Action::PrefixDown
        ) || (!self.query.chars().any(char::is_control)
            && crate::history::fragments(&self.query).nth(1).is_some())
    }

    pub(super) fn queue(&mut self, shortest: Option<usize>) {
        self.pending.push(SearchQuery {
            text: self.query.clone(),
            skip: self.index,
            shortest: shortest.unwrap_or(self.query.len()),
        });
    }

    pub(super) fn update(
        &mut self,
        text: &str,
        history: &mut History,
        session: &Session,
        view: &mut View,
        input_ready: &dyn Fn() -> bool,
    ) -> Option<String> {
        let last = self.pending.last()?;
        // If the newest hit still matches a longer query, it is still the newest.
        if last.skip == 0
            && self
                .matched
                .as_ref()
                .is_some_and(|prior| last.text.starts_with(prior) && text.contains(&last.text))
        {
            self.matched = self.pending.pop().map(|q| q.text);
            self.pending.clear();
            return None;
        }

        // A failed or interrupted lookup leaves its requests available to retry.
        let result = history
            .find_command(session, view, &self.pending, input_ready)
            .ok()?;
        let last = self.pending.pop()?;
        self.matched = result
            .as_ref()
            .filter(|hit| last.skip == 0 && hit.contains(&last.text))
            .map(|_| last.text);
        self.pending.clear();
        result.filter(|found| found != text)
    }

    pub(super) fn prompt(&self, width: usize, display: &mut String) {
        let query = &self.query;
        display.clear();
        if let Some(reverse) = self.vi_direction {
            display.push(if reverse { '/' } else { '?' });
        } else {
            display.push_str("(reverse-i-search) `");
        }
        let visible = if query.len() > super::VIEWPORT_THRESHOLD {
            display.push('…');
            let mut start = query.len().saturating_sub(width * 2);
            while !query.is_char_boundary(start) {
                start += 1;
            }
            &query[start..]
        } else {
            query
        };
        super::push_visible(display, visible);
        if self.vi_direction.is_none() {
            display.push_str("': ");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn committing_a_selection_records_the_previous_draft_and_cursor() {
        let mut state = ReverseSearch::new("draft", 2);
        state.query = "green".to_owned();
        let mut text = "choose green".to_owned();
        let mut cursor = text.len();
        let mut undo = super::super::Undo::default();
        state.accept(
            &mut text,
            &mut cursor,
            &mut undo,
            &mut History::default(),
            &Session::default(),
            &mut View::Unread,
        );
        assert_eq!(cursor, 7);
        undo.apply(&mut text, &mut cursor);
        assert_eq!((text.as_str(), cursor), ("draft", 2));
    }
}
