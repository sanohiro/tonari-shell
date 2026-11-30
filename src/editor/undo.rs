use std::{collections::VecDeque, ops::Range};

const MAX_UNDO_ENTRIES: usize = 128;
const MAX_UNDO_BYTES: usize = 4 * 1024 * 1024;

struct Change {
    vi_put: bool,
    inserted: Range<usize>,
    removed: String,
    cursor: usize,
}

// Only this readline invocation owns its edits. Keep one oversized removal undoable.
#[derive(Default)]
pub(super) struct Undo {
    entries: VecDeque<Change>,
    bytes: usize,
    typing: bool,
}

impl Undo {
    pub(super) fn boundary(&mut self) {
        self.typing = false;
    }

    pub(super) fn record(
        &mut self,
        line: &str,
        range: Range<usize>,
        added: usize,
        cursor: usize,
        typing: bool,
    ) {
        if range.is_empty() && added == 0 {
            return;
        }
        let append = typing && range.is_empty();
        if append
            && self.typing
            && let Some(last) = self.entries.back_mut()
            && last.inserted.end == range.start
        {
            last.inserted.end += added;
            return;
        }
        // A vi change removes the old span and groups the following typed
        // replacement into the same undo record.
        self.typing = append || (typing && added == 0 && !range.is_empty());
        let removed = &line[range.clone()];
        while !self.entries.is_empty()
            && (self.entries.len() >= MAX_UNDO_ENTRIES
                || self.bytes.saturating_add(removed.len()) > MAX_UNDO_BYTES)
        {
            self.bytes -= self.entries.pop_front().unwrap().removed.len();
        }
        self.bytes += removed.len();
        self.entries.push_back(Change {
            vi_put: false,
            inserted: range.start..range.start + added,
            removed: removed.to_owned(),
            cursor,
        });
    }

    pub(super) fn vi_put(
        &mut self,
        line: &mut String,
        cursor: &mut usize,
        value: &str,
        count: usize,
    ) -> bool {
        if value.is_empty() {
            return true;
        }
        let Some(bytes) = value.len().checked_mul(count) else {
            return false;
        };
        if count == 1 {
            line.insert_str(*cursor, value);
        } else {
            if line.try_reserve(bytes).is_err() {
                return false;
            }
            let tail = line.split_off(*cursor);
            for _ in 0..count {
                line.push_str(value);
            }
            line.push_str(&tail);
        }
        // Readline can extend the last adjacent insertion to 20 bytes, even
        // when it came from a previous put. Typed vi insertions form a group.
        let mut joined = 0;
        let group = if value.len() == 1 { 20 } else { 1 };
        if group == 20
            && let Some(last) = self.entries.back_mut()
            && last.vi_put
            && last.inserted.end == *cursor
        {
            joined = count.min(20usize.saturating_sub(last.inserted.len()));
            last.inserted.end += joined;
        }
        let groups = (count - joined).div_ceil(group);
        let first = joined + groups.saturating_sub(MAX_UNDO_ENTRIES) * group;
        for i in (first..count).step_by(group) {
            let start = *cursor + i * value.len();
            self.record(
                line,
                start..start,
                (count - i).min(group) * value.len(),
                start,
                false,
            );
            self.entries.back_mut().unwrap().vi_put = true;
        }
        *cursor += bytes;
        true
    }

    pub(super) fn insert(&mut self, line: &mut String, cursor: &mut usize, value: &str) {
        self.record(line, *cursor..*cursor, value.len(), *cursor, false);
        line.insert_str(*cursor, value);
        *cursor += value.len();
    }

    /// Completion and bind -x can return an entire word or line for a small edit.
    pub(super) fn replace(
        &mut self,
        line: &mut String,
        range: Range<usize>,
        new: &str,
        cursor: usize,
    ) {
        let old = &line[range.clone()];
        let mut prefix = old
            .bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(prefix) {
            prefix -= 1;
        }
        let mut suffix = old[prefix..]
            .bytes()
            .rev()
            .zip(new[prefix..].bytes().rev())
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(old.len() - suffix) {
            suffix -= 1;
        }
        let changed = range.start + prefix..range.end - suffix;
        let replacement = &new[prefix..new.len() - suffix];
        self.record(line, changed.clone(), replacement.len(), cursor, false);
        line.replace_range(changed, replacement);
    }

    pub(super) fn apply(&mut self, line: &mut String, cursor: &mut usize) -> bool {
        self.boundary();
        if let Some(change) = self.entries.pop_back() {
            if line.get(change.inserted.clone()).is_none() {
                // Older deltas depend on this change too.
                *self = Self::default();
                return false;
            }
            self.bytes -= change.removed.len();
            line.replace_range(change.inserted, &change.removed);
            if line.is_char_boundary(change.cursor) {
                *cursor = change.cursor;
            } else {
                *cursor = line.len();
                *self = Self::default();
            }
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appending_keeps_only_offsets_and_coalesces_adjacent_typing() {
        let mut line = "a".repeat(1024 * 1024);
        let mut undo = Undo::default();
        let start = line.len();
        for c in ['猫', '🌱'] {
            let at = line.len();
            undo.record(&line, at..at, c.len_utf8(), at, true);
            line.push(c);
        }
        assert_eq!((undo.entries.len(), undo.bytes), (1, 0));
        let mut cursor = line.len();
        undo.apply(&mut line, &mut cursor);
        assert_eq!((cursor, line.len()), (start, start));
    }

    #[test]
    fn diff_preserves_utf8_boundaries_and_both_unchanged_ends() {
        let mut line = "path/早🌱-end".to_owned();
        let len = line.len();
        let mut undo = Undo::default();
        undo.replace(&mut line, 0..len, "path/日🌱-end", 5);
        assert_eq!(undo.bytes, "早".len());
        let mut cursor = line.len();
        undo.apply(&mut line, &mut cursor);
        assert_eq!((line.as_str(), cursor), ("path/早🌱-end", 5));
    }
}
