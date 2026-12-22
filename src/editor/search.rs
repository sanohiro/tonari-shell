use crate::{
    Session,
    history::{History, SearchQuery, View},
};

#[derive(Default)]
pub(super) struct ReverseSearch {
    pub(super) query: String,
    pub(super) vi_direction: Option<bool>,
    index: usize,
    local: Option<LocalSearch>,
    journal_rows: Option<Vec<String>>,
    journal_cursor: Option<crate::history::direction::Cursor>,
    journal_start: u64,
    refresh_journal: bool,
    outside: Option<(String, usize)>,
    forward_anchor: Option<(String, usize, String)>,
    from_prompt: bool,
    pub(super) original: String,
    pub(super) original_cursor: usize,
    pub(super) pending: Vec<SearchQuery>,
    // The rank is present when the user explicitly selected an occurrence.
    pub(super) failed: bool,
    matched: Option<(String, Option<usize>)>,
    appended: usize,
    // Only a live history change needs to look up a manually chosen command again.
    reselect: Option<(String, usize)>,
    // A trap can clear or replace history while this search is awaiting input.
    history_revision: u64,
    atomic: Vec<(usize, usize)>,
}

struct LocalSearch {
    forward: bool,
    start: usize,
    selected: Option<usize>,
    last_query: String,
    last_skip: usize,
}

impl LocalSearch {
    fn reselect(
        &mut self,
        lines: &[String],
        selected: &str,
        waiting: &dyn Fn() -> bool,
    ) -> Result<bool, ()> {
        // A directional search can resume from the row itself. The old position
        // often still holds it, including when a trap only appended commands.
        self.last_skip = 0;
        if self
            .selected
            .is_some_and(|i| lines.get(i).is_some_and(|line| line == selected))
        {
            return Ok(true);
        }
        self.selected = None;
        for (page, rows) in lines.chunks(256).enumerate() {
            if waiting() {
                return Err(());
            }
            if let Some(offset) = rows.iter().position(|line| line == selected) {
                self.selected = Some(page * 256 + offset);
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn find(
        &mut self,
        lines: &[String],
        needle: &str,
        skip: usize,
        waiting: &dyn Fn() -> bool,
    ) -> Result<Option<usize>, ()> {
        let (start, mut remaining) = if let Some(i) = self.selected
            && i < lines.len()
            && self.last_query == needle
            && skip >= self.last_skip
        {
            if skip == self.last_skip {
                return Ok(Some(i));
            }
            (i + usize::from(self.forward), skip - self.last_skip - 1)
        } else {
            (self.start.min(lines.len()), skip)
        };
        // Build the substring finder once for the whole history query.
        // Poll between chunks, outside the per-record match.
        let finder = memchr::memmem::Finder::new(needle.as_bytes());
        let mut offset = start;
        let mut matches = |row: &String| {
            if finder.find(row.as_bytes()).is_none() {
                return false;
            }
            if remaining == 0 {
                return true;
            }
            remaining -= 1;
            false
        };
        while if self.forward {
            offset < lines.len()
        } else {
            offset > 0
        } {
            if waiting() {
                return Err(());
            }
            let index = if self.forward {
                let end = offset.saturating_add(256).min(lines.len());
                let found = lines[offset..end]
                    .iter()
                    .position(&mut matches)
                    .map(|i| offset + i);
                offset = end;
                found
            } else {
                let end = offset;
                offset = end.saturating_sub(256);
                lines[offset..end]
                    .iter()
                    .rposition(&mut matches)
                    .map(|i| offset + i)
            };
            if let Some(index) = index {
                needle.clone_into(&mut self.last_query);
                self.last_skip = skip;
                self.selected = Some(index);
                return Ok(Some(index));
            }
        }
        Ok(None)
    }
}

impl ReverseSearch {
    pub(super) fn set_origin(&mut self, start: usize, forward: bool) {
        self.local = Some(LocalSearch {
            forward,
            start,
            selected: None,
            last_query: String::new(),
            last_skip: 0,
        });
    }

    pub(super) fn forward(&self) -> bool {
        self.local.as_ref().is_some_and(|search| search.forward)
    }

    // A change of direction first visits the current match. Subsequent
    // searches in that direction visit later or earlier history entries.
    pub(super) fn change_direction(&mut self, forward: bool, session: &Session, displayed: &str) {
        let was_prompt = self.from_prompt;
        self.from_prompt = false;
        self.forward_anchor = None;
        if let Some(cursor) = &mut self.journal_cursor {
            cursor.turn();
            self.set_origin(0, forward);
        } else if forward && (self.local.is_none() || self.outside.is_some()) {
            let (needle, rank) = self
                .outside
                .take()
                .unwrap_or_else(|| (self.query.clone(), self.index));
            self.from_prompt = needle.is_empty()
                || displayed.is_empty()
                || self.matched.is_none() && displayed == self.original;
            if !self.from_prompt {
                self.forward_anchor = Some((needle, rank, displayed.to_owned()));
            }
            self.journal_rows = None;
            self.journal_start = 0;
            self.set_origin(session.history_lines().len(), true);
        } else if was_prompt && !forward {
            self.local = None;
        } else {
            let position = self.direction_position(session, &self.query, self.index, displayed);
            self.set_origin(position.saturating_add(usize::from(!forward)), forward);
        }
        self.appended = 0;
        self.index = 0;
        self.matched = None;
        self.reselect = None;
        self.pending.clear();
    }

    fn direction_position(
        &self,
        session: &Session,
        needle: &str,
        rank: usize,
        displayed: &str,
    ) -> usize {
        let lines = self
            .journal_rows
            .as_deref()
            .unwrap_or_else(|| session.history_lines());
        let lines = &lines[..lines.len().saturating_sub(self.appended)];
        self.local
            .as_ref()
            .and_then(|search| search.selected)
            .or_else(|| {
                if displayed.is_empty() || needle.is_empty() {
                    return None;
                }
                // Identical command text may occupy several history positions.
                let (i, line) = lines
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, line)| line.contains(needle))
                    .nth(rank)?;
                (line == displayed).then_some(i)
            })
            .or_else(|| {
                (!displayed.is_empty())
                    .then(|| lines.iter().rposition(|line| line == displayed))
                    .flatten()
            })
            .unwrap_or(lines.len())
    }

    fn expand_journal(&mut self, session: &Session, waiting: &dyn Fn() -> bool) -> Result<(), ()> {
        let disk = self.journal_cursor.as_ref();
        let start = disk.as_ref().map_or(self.journal_start, |c| c.origin.start);
        let selected = disk.as_ref().map_or(0, |c| c.selected.start);
        let snapshot = History::directional_rows(session, None, start, selected, waiting);
        if waiting() {
            return Err(());
        }
        if disk.is_some()
            && let (Some(full), Some(local)) = (&snapshot, &mut self.local)
        {
            local.start = full.preceding + usize::from(!local.forward);
            local.selected = Some(full.selected);
        }
        // An in-memory deletion can remove the journal view altogether. The
        // selected text will be relocated in the remaining local rows.
        if let (Some((query, skip)), Some(local)) =
            (disk.and_then(|c| c.previous.as_ref()), &mut self.local)
        {
            query.clone_into(&mut local.last_query);
            local.last_skip = *skip;
        }
        if self.journal_start != 0
            && let (Some(old), Some(full), Some(search)) =
                (&self.journal_rows, &snapshot, &mut self.local)
        {
            // The same selected occurrence is now indexed from the beginning.
            // Locate the old tail using its byte length/order when newer rows
            // may have arrived during the search.
            let prefix = full.preceding;
            if full
                .rows
                .get(prefix..)
                .is_some_and(|rows| rows.starts_with(old))
            {
                search.start += prefix;
                search.selected = search.selected.map(|i| i + prefix);
            } else {
                search.selected = None;
            }
        }
        self.journal_start = 0;
        self.journal_cursor = None;
        self.journal_rows = snapshot.map(|s| s.rows);
        Ok(())
    }

    fn find(
        &mut self,
        history: &mut History,
        session: &Session,
        view: &mut View,
        waiting: &dyn Fn() -> bool,
    ) -> Result<Option<String>, ()> {
        if self.refresh_journal {
            self.expand_journal(session, waiting)?;
            self.refresh_journal = false;
        }
        if let Some((needle, rank, displayed)) = &self.forward_anchor {
            if waiting() {
                return Err(());
            }
            let cursor =
                crate::history::direction::Cursor::open(session, needle, *rank, displayed, waiting);
            if waiting() {
                return Err(());
            }
            let snapshot = if cursor.is_some() {
                None
            } else {
                History::directional_rows(session, Some((needle, *rank, displayed)), 0, 0, waiting)
            };
            if waiting() {
                return Err(());
            }
            if let Some(snapshot) = snapshot {
                self.journal_start = snapshot.start;
                self.journal_rows = Some(snapshot.rows);
            }
            let position = self.direction_position(session, needle, *rank, displayed);
            self.journal_cursor = cursor;
            self.set_origin(position, true);
            self.forward_anchor = None;
        }
        if self.appended != 0 {
            // The displayed occurrence survived. Account for newer matching rows
            // only when navigation asks for its rank in the combined history.
            let lines = session.history_lines();
            let mut newer = 0;
            for rows in lines[lines.len() - self.appended..].chunks(256) {
                if waiting() {
                    return Err(());
                }
                newer += rows.iter().filter(|row| row.contains(&self.query)).count();
            }
            self.index += newer;
            for query in &mut self.pending {
                query.skip += newer;
            }
            self.appended = 0;
        }
        if let Some((selected, preferred)) = &self.reselect {
            let rank = if let Some(search) = &mut self.local {
                search
                    .reselect(
                        self.journal_rows
                            .as_deref()
                            .unwrap_or_else(|| session.history_lines()),
                        selected,
                        waiting,
                    )?
                    .then_some(0)
            } else {
                let mut rank = 0;
                history
                    .find_command(
                        session,
                        view,
                        &self.pending,
                        Some((selected, *preferred, &mut rank)),
                        waiting,
                    )?
                    .map(|_| rank)
            };
            if let Some(rank) = rank {
                self.index += rank;
                for request in &mut self.pending {
                    request.skip += rank;
                }
                // A repeat key may already be waiting to move past the relocated command.
                if self.index == rank {
                    return Ok(Some(selected.clone()));
                }
            }
            self.reselect = None;
        }
        let Some(search) = &mut self.local else {
            return history.find_command(session, view, &self.pending, None, waiting);
        };
        if let Some(cursor) = &mut self.journal_cursor {
            return History::best_match(&self.pending, &mut |needle, skip| {
                cursor.find(needle, skip, search.forward, waiting)
            });
        }
        let lines = self
            .journal_rows
            .as_deref()
            .unwrap_or_else(|| session.history_lines());
        History::best_match(&self.pending, &mut |needle, skip| {
            if let Some(i) = search.find(lines, needle, skip, waiting)? {
                self.outside = None;
                return Ok(Some(lines[i].clone()));
            }
            if search.forward || self.journal_start == 0 {
                return Ok(None);
            }
            // This window contains every newer row. When the requested match
            // lies before it, translate the anchor to the journal's reverse
            // rank and let the indexed/cancellable search visit older blocks.
            let mut rank = skip;
            for page in lines[search.start.min(lines.len())..].chunks(256) {
                if waiting() {
                    return Err(());
                }
                rank += page.iter().filter(|line| line.contains(needle)).count();
            }
            let request = SearchQuery {
                text: needle.to_owned(),
                shortest: needle.len(),
                skip: rank,
                atomic: Vec::new(),
            };
            let found = history.find_command(session, view, &[request], None, waiting)?;
            if found.is_some() {
                self.outside = Some((needle.to_owned(), rank));
                search.selected = None;
            }
            Ok(found)
        })
    }

    pub(super) fn new(original: &str, original_cursor: usize, session: &Session) -> Self {
        Self {
            original: original.to_owned(),
            original_cursor,
            history_revision: session.history_revision(),
            ..Self::default()
        }
    }

    pub(super) fn refresh_history(
        &mut self,
        session: &Session,
        view: &mut View,
        text: &mut String,
        cursor: &mut usize,
    ) {
        let revision = session.history_revision();
        if revision == self.history_revision {
            return;
        }
        let previous = std::mem::replace(&mut self.history_revision, revision);
        if self.vi_direction.is_some() {
            return;
        }
        *view = View::Unread;
        self.outside = None;
        if self.journal_rows.is_some() || self.journal_cursor.is_some() {
            self.refresh_journal = true;
        }
        if self.reselect.is_none()
            && let Some((needle, Some(rank))) = &self.matched
            && needle == &self.query
        {
            if let Some(added) = session.history_appends_since(previous) {
                if self.local.is_none() {
                    self.appended += added;
                }
                return;
            }
            self.reselect = Some((std::mem::take(text), *rank));
        }
        self.appended = 0;
        if self.reselect.is_none()
            && let Some(local) = &mut self.local
        {
            local.selected = None;
        }
        self.index = 0;
        self.matched = None;
        self.pending.clear();
        text.clone_from(&self.original);
        *cursor = self.original_cursor;
        if let Some(first) = self.query.chars().next() {
            self.pending.push(SearchQuery {
                text: self.query.clone(),
                skip: 0,
                shortest: first.len_utf8(),
                atomic: self.atomic.clone(),
            });
        }
    }

    pub(super) fn append_atomic(&mut self, value: &str) {
        let start = self.query.len();
        self.query.push_str(value);
        if value.chars().nth(1).is_some() {
            self.atomic.push((start, self.query.len()));
        }
    }

    // Drop journal pages and query caches while the user edits the hit.
    pub(super) fn into_position(self) -> Self {
        Self {
            query: self.query,
            index: self.index,
            local: self.local,
            appended: self.appended,
            original: self.original,
            original_cursor: self.original_cursor,
            ..Self::default()
        }
    }

    // Resolve the occurrence only when navigating history.
    pub(super) fn resume_recall(
        self,
        session: &Session,
        text: &str,
        recall: &mut super::recall::Recall,
    ) {
        if self.query.is_empty() {
            return;
        }
        let lines = session.history_lines();
        // The newest exact occurrence is also the newest matching occurrence.
        // A repeated or directional search must instead retain its rank.
        let ranked = self.index != 0 || self.local.is_some() || self.appended != 0;
        let index = ranked
            .then(|| self.direction_position(session, &self.query, self.index, text))
            .filter(|&pos| lines.get(pos).is_some_and(|line| line == text))
            .or_else(|| lines.iter().rposition(|line| line == text));
        let Some(index) = index else {
            return;
        };
        recall.resume_search(lines, index, self.original, self.original_cursor);
    }

    pub(super) fn accept(
        &mut self,
        text: &mut String,
        cursor: &mut usize,
        undo: &mut super::Undo,
        history: &mut History,
        session: &Session,
        view: &mut View,
    ) -> bool {
        if !self.pending.is_empty()
            && let Ok(Some(found)) = self.find(history, session, view, &|| false)
        {
            if !self.query.is_empty() {
                crate::session::copy_text(&mut history.last_search, &self.query);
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
            return true;
        } else if *text == self.original {
            *cursor = self.original_cursor;
        }
        self.query.is_empty()
    }

    pub(super) fn edit_query(
        &mut self,
        action: super::Action,
        first: u8,
        keys: &mut super::Keys,
        session: &Session,
        frame: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
    ) -> std::io::Result<Option<usize>> {
        use super::Action;
        let mut shortest = None;
        match action {
            Action::Search | Action::ForwardSearch => self.index += 1,
            Action::Rubout => {
                self.query
                    .truncate(super::previous(&self.query, self.query.len()));
                let end = self.query.len();
                self.atomic
                    .truncate(self.atomic.partition_point(|&(start, _)| start < end));
                if let Some((_, last)) = self.atomic.last_mut() {
                    *last = (*last).min(end);
                }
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
                self.append_atomic(&keys.resume_paste(frame)?);
                self.index = 0;
            }
            _ => {}
        }
        Ok(shortest)
    }

    pub(super) fn queue(&mut self, shortest: Option<usize>) {
        if self.index == 0 {
            self.appended = 0;
            self.reselect = None;
        }
        self.pending.push(SearchQuery {
            text: self.query.clone(),
            skip: self.index,
            shortest: shortest.unwrap_or(self.query.len()),
            atomic: Vec::new(),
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
            && self.matched.as_ref().is_some_and(|(prior, explicit)| {
                explicit.is_none() && last.text.starts_with(prior) && text.contains(&last.text)
            })
        {
            self.failed = false;
            self.matched = self.pending.pop().map(|q| (q.text, None));
            self.pending.clear();
            return None;
        }

        // A failed or interrupted lookup leaves its requests available to retry.
        let result = self.find(history, session, view, input_ready).ok()?;
        let relocated = self.reselect.take().is_some();
        let last = self.pending.pop()?;
        self.failed =
            !last.text.is_empty() && !result.as_deref().unwrap_or(text).contains(&last.text);
        if let Some(hit) = &result {
            self.matched = hit.contains(&last.text).then_some((
                last.text,
                (last.skip != 0 || relocated).then_some(last.skip),
            ));
        }
        self.pending.clear();
        result.filter(|found| found != text)
    }

    pub(super) fn prompt(&self, width: usize, display: &mut String) {
        let query = &self.query;
        display.clear();
        if self.failed {
            display.push_str("failed ");
        }
        if let Some(reverse) = self.vi_direction {
            display.push(if reverse { '/' } else { '?' });
        } else if self.local.as_ref().is_some_and(|search| search.forward) {
            display.push_str("(i-search) `");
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
    fn forward_search_discards_positions_when_a_handler_replaces_history() {
        let mut session = Session::default();
        session.history_enabled = true;
        assert!(session.begin_history_line("needle A"));
        let mut state = ReverseSearch::new("", 0, &session);
        state.set_origin(0, true);
        state.query = "needle".to_owned();
        state.queue(None);
        let mut history = History::default();
        let mut view = View::Unread;
        let first = state
            .find(&mut history, &session, &mut view, &|| false)
            .unwrap();
        assert_eq!(first.as_deref(), Some("needle A"));

        session.history = None;
        assert!(session.begin_history_line("other row"));
        assert!(session.begin_history_line("needle B"));
        let mut display = first.unwrap();
        let mut cursor = display.len();
        state.refresh_history(&session, &mut view, &mut display, &mut cursor);
        assert_eq!((display.as_str(), cursor), ("", 0));
        let second = state
            .find(&mut history, &session, &mut view, &|| false)
            .unwrap();
        assert_eq!(second.as_deref(), Some("needle B"));
    }

    #[test]
    fn committing_a_selection_records_the_previous_draft_and_cursor() {
        let session = Session::default();
        let mut state = ReverseSearch::new("draft", 2, &session);
        state.query = "green".to_owned();
        let mut text = "choose green".to_owned();
        let mut cursor = text.len();
        let mut undo = super::super::Undo::default();
        state.accept(
            &mut text,
            &mut cursor,
            &mut undo,
            &mut History::default(),
            &session,
            &mut View::Unread,
        );
        assert_eq!(cursor, 7);
        undo.apply(&mut text, &mut cursor);
        assert_eq!((text.as_str(), cursor), ("draft", 2));
    }
}
