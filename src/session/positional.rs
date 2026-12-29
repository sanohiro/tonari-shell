use std::cell::Cell;
use std::rc::Rc;
use std::vec::IntoIter;

// Function calls and set -- normally transfer an owned argv without copying.
// A for/select traversal pins the current slice while the body can shift it
// or replace the live argv. Nested traversals share the same backing storage.
#[derive(Clone)]
pub(crate) enum Positional {
    Owned(Arguments),
    Shared(Rc<Arguments>, usize),
}

impl Default for Positional {
    fn default() -> Self {
        Self::Owned(Arguments::default())
    }
}

#[derive(Default, Clone)]
pub(crate) struct Arguments {
    values: IntoIter<String>,
    // Size when installed or compacted. Consuming a single leading operand
    // must stay O(1), even when the original count is near a power of two.
    original: usize,
    // Physical index and character count, each plus one. Pinned traversals
    // can refer to different offsets in the same immutable argument list.
    char_count: Cell<(u32, u32)>,
}

impl Arguments {
    fn new(values: IntoIter<String>) -> Self {
        Self {
            original: values.len(),
            values,
            char_count: Cell::default(),
        }
    }

    fn shift(&mut self, count: usize) {
        self.char_count.set((0, 0));
        self.values.nth(count - 1);
        if self.original > 2048 && self.values.len() < self.original / 4 {
            let rest: Vec<_> = std::mem::take(&mut self.values).collect();
            *self = Self::new(rest.into_boxed_slice().into_vec().into_iter());
        }
    }
}

impl Positional {
    pub(crate) fn owned(values: IntoIter<String>) -> Self {
        Self::Owned(Arguments::new(values))
    }

    pub(crate) fn as_slice(&self) -> &[String] {
        match self {
            Self::Owned(args) => args.values.as_slice(),
            Self::Shared(args, offset) => &args.values.as_slice()[*offset..],
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.as_slice().len()
    }

    pub(crate) fn char_count(&self, index: usize, for_slice: bool) -> Option<usize> {
        let (args, index) = match self {
            Self::Owned(args) => (args, index),
            Self::Shared(args, offset) => (args.as_ref(), offset.checked_add(index)?),
        };
        let key = index.checked_add(1)?;
        let (cached, count) = args.char_count.get();
        if cached as usize == key {
            if count != 0 {
                return Some((count - 1) as usize);
            }
        } else if for_slice {
            // A slice can proceed without a count. Wait for a second request
            // and never evict a computed length for a speculative scan.
            if count == 0 {
                args.char_count.set((u32::try_from(key).ok()?, 0));
            }
            return None;
        }
        let value = args.values.as_slice().get(index)?;
        let n = crate::word::character_count(value);
        if let (Ok(key), Ok(count)) = (u32::try_from(key), u32::try_from(n + 1)) {
            args.char_count.set((key, count));
        }
        Some(n)
    }

    pub(crate) fn snapshot(&mut self) -> Self {
        if let Self::Owned(args) = self {
            if args.values.as_slice().is_empty() {
                return Self::default();
            }
            *self = Self::Shared(Rc::new(std::mem::take(args)), 0);
        }
        self.clone()
    }

    pub(crate) fn advance(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        if count == self.len() {
            *self = Self::default();
            return;
        }
        match self {
            Self::Owned(args) => {
                args.shift(count);
            }
            Self::Shared(_, offset) => {
                *offset += count;
                self.release_shifted();
            }
        }
    }

    pub(crate) fn release_shifted(&mut self) {
        if let Self::Shared(args, offset) = self
            && *offset != 0
            && let Some(args) = Rc::get_mut(args)
        {
            args.shift(*offset);
            *offset = 0;
        }
    }

    pub(crate) fn replace_literals(&mut self, values: &[String]) {
        self.release_shifted();
        let args = match self {
            Self::Owned(args) => Some(args),
            Self::Shared(args, _) => Rc::get_mut(args),
        };
        if let Some(args) = args {
            args.char_count.set((0, 0));
            let overlap = args.values.len().min(values.len());
            for (slot, value) in args.values.as_mut_slice().iter_mut().zip(values) {
                super::copy_text(slot, value);
            }
            if args.values.len() != values.len() {
                let mut storage: Vec<_> = std::mem::take(&mut args.values).collect();
                storage.truncate(overlap);
                storage.extend_from_slice(&values[overlap..]);
                super::trim_vec(&mut storage);
                *args = Arguments::new(storage.into_iter());
            }
        } else if self.as_slice() != values {
            // A live traversal already owns these strings. An identical set --
            // can keep both views of the same arguments.
            let replacement = values.to_vec();
            *self = Self::owned(replacement.into_iter());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_literal_count_releases_large_arguments_and_preserves_snapshots() {
        let mut args = Positional::owned(vec!["x".repeat(512 * 1024)].into_iter());
        args.replace_literals(&["one".into(), "two".into()]);
        assert_eq!(args.as_slice(), ["one", "two"]);
        assert!(args.as_slice()[0].capacity() < 1024);
        let snapshot = args.snapshot();
        args.advance(1);
        args.replace_literals(&["new".into()]);
        assert_eq!(snapshot.as_slice(), ["one", "two"]);
        assert_eq!(args.as_slice(), ["new"]);
    }
}
