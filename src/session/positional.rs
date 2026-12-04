use std::rc::Rc;
use std::vec::IntoIter;

// Function calls and set -- normally transfer an owned argv without copying.
// A for/select traversal pins the current slice while the body can shift it
// or replace the live argv. Nested traversals share the same backing storage.
#[derive(Clone)]
pub(crate) enum Positional {
    Owned(IntoIter<String>),
    Shared(Rc<IntoIter<String>>, usize),
}

impl Default for Positional {
    fn default() -> Self {
        Self::Owned(IntoIter::default())
    }
}

impl Positional {
    pub(crate) fn as_slice(&self) -> &[String] {
        match self {
            Self::Owned(args) => args.as_slice(),
            Self::Shared(args, offset) => &args.as_slice()[*offset..],
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.as_slice().len()
    }

    pub(crate) fn snapshot(&mut self) -> Self {
        if let Self::Owned(args) = self {
            if args.as_slice().is_empty() {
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
                args.nth(count - 1);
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
            args.nth(*offset - 1);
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
            if args.len() == values.len() {
                for (slot, value) in args.as_mut_slice().iter_mut().zip(values) {
                    super::copy_text(slot, value);
                }
            } else {
                let mut storage = std::mem::take(args).collect();
                values.clone_into(&mut storage);
                super::trim_vec(&mut storage);
                *args = storage.into_iter();
            }
        } else if self.as_slice() != values {
            // A live traversal already owns these strings. An identical set --
            // can keep both views of the same arguments.
            let replacement = values.to_vec();
            *self = Self::Owned(replacement.into_iter());
        }
    }
}
