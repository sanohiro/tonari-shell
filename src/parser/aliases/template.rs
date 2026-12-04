//! Repeated short command substitutions in generated shell functions.
use super::{AliasRead, LiveSource, SubstitutionBody};
use crate::parser::{self, ReadOptions, Statement};
use std::cell::{Cell, RefCell};
use std::hash::BuildHasher;
use std::rc::{Rc, Weak};

const SLOTS: usize = 32;
const MAX_BYTES: usize = 192;

struct Entry {
    hash: u64,
    quoted: bool,
    options: ReadOptions,
    // The ordinary occurrence owns the original statement.
    program: Option<Weak<[Statement]>>,
}

thread_local! {
    // After eight misses, inspect every eighth site until a spelling repeats.
    // Large generated functions with distinct arguments need only the ordinary parser.
    static MISSES: Cell<u8> = const { Cell::new(0) };
    static ENTRIES: RefCell<[Option<Entry>; SLOTS]> =
        const { RefCell::new([const { None }; SLOTS]) };
}

pub(in crate::parser) enum Probe<'a> {
    Miss,
    Repeated(u64),
    Hit(SubstitutionBody, &'a str),
}

pub(in crate::parser) fn probe_command(input: &str, quoted: bool) -> Probe<'_> {
    let misses = MISSES.get();
    if (8..15).contains(&misses) {
        MISSES.set(misses + 1);
        return Probe::Miss;
    }
    let Some(end) = memchr::memchr(b')', &input.as_bytes()[..input.len().min(MAX_BYTES + 1)])
    else {
        MISSES.set((misses + 1).min(8));
        return Probe::Miss;
    };
    let source = &input[..end];
    let hash = foldhash::fast::FixedState::default().hash_one(source);
    let options = parser::READ_OPTIONS.get();
    ENTRIES.with_borrow_mut(|slots| {
        let entry = &mut slots[hash as usize % SLOTS];
        if let Some(old) = entry
            && old.hash == hash
            && old.quoted == quoted
            && old.options == options
        {
            MISSES.set(0);
            if let Some(program) = old.program.as_ref().and_then(Weak::upgrade)
                && program[0].location.source.as_ref() == source
            {
                let location = &program[0].location;
                let line = parser::source_line(source);
                let live = LiveSource {
                    shared_line: line != location.line,
                    source: location.source.clone(),
                    line,
                    context: Some(AliasRead {
                        table: None,
                        options,
                    }),
                    prompt: Default::default(),
                    replacement: RefCell::default(),
                };
                return Probe::Hit(
                    SubstitutionBody {
                        parsed: program,
                        live: Some(Rc::new(live)),
                    },
                    &input[end + 1..],
                );
            }
            return Probe::Repeated(hash);
        }
        MISSES.set((misses + 1).min(8));
        *entry = Some(Entry {
            hash,
            options,
            quoted,
            program: None,
        });
        Probe::Miss
    })
}

// A second spelling gets the ordinary parse as well. Install its read tree
// only if it carries no position or read-time effects beyond the outer line.
// The hash selects a slot; reuse always checks the full physical spelling.
pub(in crate::parser) fn remember_command(hash: u64, source: &str, body: &SubstitutionBody) {
    if source.len() > MAX_BYTES
        || !source
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" \t_-/.$\"'{}%+:,=@".contains(&b))
    {
        return;
    }
    let program = &body.parsed;
    let [statement] = &program[..] else { return };
    let loc = &statement.location;
    if statement.condition != parser::Condition::Always
        || statement.negated
        || loc.start != 0
        || loc.end != source.len()
        || loc.source.as_ref() != source
        || loc.line != parser::source_line(source)
        || loc.subscript_aliases.0.is_some()
    {
        return;
    }
    let Some(stage) = statement.single_stage() else {
        return;
    };
    if stage.location.is_some()
        || stage.direct_exec
        || stage.pipe_stderr
        || stage.compound.is_some()
        || !stage.redirects.is_empty()
        || !stage.assignments.is_empty()
        || !stage.keyword_args.is_empty()
        || stage.words.is_empty()
        || !stage
            .words
            .iter()
            .all(|w| w.as_literal().is_some() || w.single_parameter().is_some())
    {
        return;
    }
    ENTRIES.with_borrow_mut(|slots| {
        if let Some(entry) = &mut slots[hash as usize % SLOTS]
            && entry.hash == hash
        {
            entry.program = Some(Rc::downgrade(program));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_sites_share_the_tree_until_the_last_owner_is_removed() {
        let text = "echo template_operand";
        let input = format!("{text})next");
        assert!(matches!(probe_command(&input, false), Probe::Miss));
        let Probe::Repeated(hash) = probe_command(&input, false) else {
            panic!("second occurrence should be parsed before reuse");
        };
        let body = SubstitutionBody::new(parser::parse(text).unwrap(), text, 1, false);
        remember_command(hash, text, &body);
        let Probe::Hit(site, after) = probe_command(&input, false) else {
            panic!("expected matching physical spelling");
        };
        assert_eq!(after, "next");
        let original = Rc::downgrade(&body.parsed);
        drop(body);
        assert!(original.upgrade().is_some());
        assert_eq!(site.parsed[0].location.text(), text);
        drop(site);
        assert!(original.upgrade().is_none());
    }
}
