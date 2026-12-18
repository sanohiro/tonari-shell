use super::{Error, Reader, Token, lex, reserved};
use crate::alias::Aliases;
use std::cell::RefCell;

thread_local! {
    // Substitutions and backquotes start nested parsers while their outer
    // command is being read. They inherit that read's alias definitions.
    static REPLACEMENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CONTEXT: RefCell<Aliases> = const { RefCell::new(Aliases(None)) };
    static TRAP_STATEMENT: RefCell<Aliases> = const { RefCell::new(Aliases(None)) };
}

pub(super) fn resume(aliases: Aliases) {
    REPLACEMENT.set(false);
    CONTEXT.replace(aliases);
}

pub(super) fn current() -> Aliases {
    CONTEXT.with_borrow(Clone::clone)
}

pub(crate) struct Scope {
    slot: &'static std::thread::LocalKey<RefCell<Aliases>>,
    previous: Aliases,
}
impl Scope {
    fn replace(slot: &'static std::thread::LocalKey<RefCell<Aliases>>, aliases: Aliases) -> Self {
        Self {
            slot,
            previous: slot.replace(aliases),
        }
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        self.slot.replace(std::mem::take(&mut self.previous));
    }
}

pub(super) fn enter(aliases: Aliases) -> Scope {
    Scope::replace(&CONTEXT, aliases)
}

impl super::Location {
    pub(crate) fn enter_trap_statement(&self) -> Scope {
        Scope::replace(&TRAP_STATEMENT, self.subscript_aliases().clone())
    }

    pub(crate) fn inherit_trap_aliases(&mut self) {
        self.set_subscript_aliases(trap_statement());
    }
}

pub(super) fn trap_statement() -> Aliases {
    TRAP_STATEMENT.with_borrow(Clone::clone)
}

pub(super) fn with<T>(aliases: Aliases, work: impl FnOnce() -> T) -> T {
    let _scope = enter(aliases);
    work()
}

fn replacement<T>(aliases: Aliases, work: impl FnOnce() -> T) -> T {
    let _scope = crate::ScopedCell::enter(&REPLACEMENT, true);
    with(aliases, work)
}

// Keep the source of a normal command substitution so aliases defined after a
// function was read can take effect. POSIX parses with the surrounding unit.
// A replacement's masked alias context and an outer-collected here-document
// belong to that physical read and must stay with their parsed tree.
#[derive(Debug, Clone)]
pub struct SubstitutionBody {
    pub(crate) parsed: std::rc::Rc<[super::Statement]>,
    live: Option<std::rc::Rc<LiveSource>>,
}
mod template;
pub(super) use template::{Probe, probe_command, remember_command};

type ParsedReplacement = (AliasRead, std::rc::Rc<[super::Statement]>);
type WeakTable = std::rc::Weak<crate::alias::Table>;
struct LiveSource {
    line: u32,
    options_bits: u8,
    shared_line: bool,
    has_original: bool,
    extra: std::cell::OnceCell<Box<LiveExtra>>,
}

#[cfg(all(test, target_pointer_width = "64"))]
const _: () = assert!(std::mem::size_of::<LiveSource>() == 16);

impl std::fmt::Debug for LiveSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveSource")
            .field("line", &self.line)
            .field("options_bits", &self.options_bits)
            .field("shared_line", &self.shared_line)
            .field("has_original", &self.has_original)
            .finish()
    }
}

#[derive(Debug, Default)]
struct LiveExtra {
    original: Option<OriginalRead>,
    replacement: RefCell<Option<ParsedReplacement>>,
}

#[derive(Debug)]
struct OriginalRead {
    source: std::rc::Rc<str>,
    line: usize,
    context: Option<AliasRead>,
    prompt: Box<[super::PromptEscape]>,
}

impl LiveSource {
    fn parsed(
        line: usize,
        shared_line: bool,
        options: super::ReadOptions,
        fallback_source: impl FnOnce() -> std::rc::Rc<str>,
    ) -> Self {
        if let Ok(line32) = u32::try_from(line) {
            Self {
                line: line32,
                options_bits: options.to_bits(),
                shared_line,
                has_original: false,
                extra: Default::default(),
            }
        } else {
            Self::original(
                shared_line,
                OriginalRead {
                    source: fallback_source(),
                    line,
                    context: Some(AliasRead {
                        table: None,
                        options,
                    }),
                    prompt: Default::default(),
                },
            )
        }
    }

    fn original(shared_line: bool, read: OriginalRead) -> Self {
        Self {
            line: 0, // OriginalRead owns the full physical line.
            options_bits: 0,
            shared_line,
            has_original: true,
            extra: std::cell::OnceCell::from(Box::new(LiveExtra {
                original: Some(read),
                replacement: Default::default(),
            })),
        }
    }

    fn original_read(&self) -> Option<&OriginalRead> {
        self.extra.get()?.original.as_ref()
    }

    fn physical_line(&self) -> usize {
        self.original_read()
            .map_or(self.line as usize, |read| read.line)
    }
}

#[derive(Debug)]
struct AliasRead {
    table: Option<WeakTable>,
    options: super::ReadOptions,
}
impl AliasRead {
    fn matches(&self, session: &crate::Session) -> bool {
        if self.options != super::ReadOptions::from(session) {
            return false;
        }
        let aliases = session
            .reads_aliases()
            .then_some(session.aliases.0.as_ref())
            .flatten();
        match (&self.table, aliases) {
            (None, None) => true,
            (Some(old), Some(now)) => old.as_ptr() == std::rc::Rc::as_ptr(now),
            _ => false,
        }
    }
}

pub(super) fn dynamic_substitution(outer_document: bool) -> bool {
    !super::READ_OPTIONS.get().posix
        && !super::SUBSCRIPT_READ.get()
        && !super::PROMPT_READING.get()
        && !REPLACEMENT.get()
        && !outer_document
}

pub(crate) fn multiline_alias(session: &crate::Session, source: &str) -> bool {
    session.reads_aliases()
        && session
            .aliases
            .0
            .as_ref()
            .is_some_and(|t| t.has_multiline())
        && session.aliases.may_occur(source)
}

// Read a multiline replacement as shell input. A replacement's own name
// is disabled only while the parser is reading the bytes it introduced.
#[derive(Default)]
pub(crate) struct BackquoteAliases {
    prompt: Option<super::PromptScope>,
    masked: Vec<(std::ops::Range<usize>, String)>,
    next_words: Vec<usize>,
    pub(crate) next: Option<(String, usize)>,
}

struct AliasInput {
    origin: usize,
    masked: Vec<(std::ops::Range<usize>, String)>,
    next_words: Vec<usize>,
    edit: Option<(std::ops::Range<usize>, String, String)>,
}

thread_local! { static ALIAS_INPUT: RefCell<Option<AliasInput>> = const { RefCell::new(None) }; }

impl BackquoteAliases {
    pub(crate) fn read<T>(
        &mut self,
        text: &str,
        tail: &str,
        line: usize,
        parse: impl FnOnce() -> T,
    ) -> T {
        let origin = text.as_ptr().addr();
        let previous = ALIAS_INPUT.replace(Some(AliasInput {
            origin,
            masked: std::mem::take(&mut self.masked),
            next_words: std::mem::take(&mut self.next_words),
            edit: None,
        }));
        let result = parse();
        let input = ALIAS_INPUT.replace(previous).unwrap();
        self.masked = input.masked;
        self.next_words = input.next_words;
        if let Some((at, name, value)) = input.edit {
            let mut next = String::with_capacity(tail.len() + value.len());
            next.push_str(&tail[..at.start]);
            next.push_str(&value);
            next.push_str(&tail[at.end..]);
            let new_origin = next.as_ptr().addr();
            let rebase = |p: usize| {
                let pos = p.saturating_sub(origin);
                new_origin
                    + if pos >= at.end {
                        pos - at.len() + value.len()
                    } else {
                        pos
                    }
            };
            self.masked.retain_mut(|(span, _)| {
                if span.end <= origin {
                    return false;
                }
                *span = rebase(span.start)..rebase(span.end);
                true
            });
            self.next_words.retain_mut(|word| {
                if *word < origin {
                    return false;
                }
                *word = rebase(*word);
                true
            });
            if value.ends_with([' ', '\t']) {
                let suffix = tail[at.end..].trim_start_matches([' ', '\t']);
                self.next_words.push(new_origin + next.len() - suffix.len());
            }
            self.masked.push((
                new_origin + at.start..new_origin + at.start + value.len(),
                name,
            ));
            let prompt = super::PROMPT_ESCAPES.with_borrow(|entries| {
                entries
                    .iter()
                    .filter(|entry| {
                        (origin..origin + tail.len()).contains(&entry.position)
                            && !at.contains(&(entry.position - origin))
                    })
                    .cloned()
                    .map(|mut entry| {
                        entry.position = rebase(entry.position) - new_origin;
                        entry
                    })
                    .collect::<Vec<_>>()
            });
            self.prompt.take();
            if !prompt.is_empty() {
                self.prompt = Some(super::PromptScope::enter(&next, prompt));
            }
            self.next = Some((next, line));
        }
        result
    }
}

impl SubstitutionBody {
    pub(super) fn new(
        parsed: Vec<super::Statement>,
        source: &str,
        line: usize,
        outer_document: bool,
    ) -> Self {
        let live = dynamic_substitution(outer_document).then(|| {
            let options = super::READ_OPTIONS.get();
            let table = current().0.as_ref().map(std::rc::Rc::downgrade);
            let text = parsed
                .first()
                .map(|s| s.location.full_source())
                .filter(|s| s.as_ref() == source);
            let live = if table.is_none()
                && let Some(text) = text
            {
                LiveSource::parsed(line, false, options, || text.clone())
            } else {
                LiveSource::original(
                    false,
                    OriginalRead {
                        source: text.cloned().unwrap_or_else(|| source.into()),
                        line,
                        context: Some(AliasRead { table, options }),
                        prompt: Default::default(),
                    },
                )
            };
            std::rc::Rc::new(live)
        });
        Self {
            parsed: parsed.into(),
            live,
        }
    }

    // Backquotes delimit raw shell input. Its grammar and aliases belong to
    // the execution that selects the word, including in POSIX mode.
    pub(super) fn backquote(source: &str, line: usize, prompt: Vec<super::PromptEscape>) -> Self {
        Self {
            parsed: Default::default(),
            live: Some(std::rc::Rc::new(LiveSource::original(
                false,
                OriginalRead {
                    source: source.into(),
                    line,
                    context: None,
                    prompt: prompt.into_boxed_slice(),
                },
            ))),
        }
    }

    pub(crate) fn prompt_scope(&self) -> Option<super::PromptScope> {
        let read = self.live.as_ref()?.original_read()?;
        (!read.prompt.is_empty())
            .then(|| super::PromptScope::enter(&read.source, read.prompt.to_vec()))
    }

    pub(crate) fn backquote_script(&self, session: &crate::Session) -> Option<(&str, usize)> {
        let read = self.live.as_ref()?.original_read()?;
        (read.context.is_none()
            && (read.source.trim_end_matches('\n').contains('\n')
                || multiline_alias(session, &read.source)))
        .then_some((&*read.source, read.line))
    }

    pub(crate) fn current(&self, session: &crate::Session) -> bool {
        self.live.as_ref().is_none_or(|live| {
            if live.has_original {
                live.original_read()
                    .and_then(|r| r.context.as_ref())
                    .is_some_and(|context| context.matches(session))
            } else {
                live.options_bits == super::ReadOptions::from(session).to_bits()
                    && !(session.reads_aliases() && session.aliases.0.is_some())
            }
        })
    }

    pub(crate) fn capture_line(&self, program: &std::rc::Rc<[super::Statement]>) -> Option<usize> {
        let read = self.live.as_ref()?;
        (read.shared_line && std::rc::Rc::ptr_eq(program, &self.parsed))
            .then(|| read.physical_line())
    }

    pub(crate) fn resolve(
        &self,
        session: &crate::Session,
    ) -> Result<std::rc::Rc<[super::Statement]>, crate::expansion::Error> {
        if self.current(session) {
            return Ok(self.parsed.clone());
        }
        let read = self.live.as_ref().unwrap();
        if let Some(extra) = read.extra.get()
            && let Some((context, body)) = extra.replacement.borrow().as_ref()
            && context.matches(session)
        {
            return Ok(body.clone());
        }
        let (source, line, backquote) = if let Some(original) = read.original_read() {
            (
                original.source.as_ref(),
                original.line,
                original.context.is_none(),
            )
        } else {
            (
                self.parsed[0].location.full_source().as_ref(),
                read.line as usize,
                false,
            )
        };
        let body: std::rc::Rc<[super::Statement]> =
            super::session_source_at(source, true, session, line)
                .map(Into::into)
                .map_err(|e| crate::expansion::Error::discard(e.message()))?;
        let context = AliasRead {
            table: session
                .reads_aliases()
                .then(|| session.aliases.0.as_ref().map(std::rc::Rc::downgrade))
                .flatten(),
            options: super::ReadOptions::from(session),
        };
        let may_warn = source.contains("<<")
            || backquote && session.reads_aliases() && session.aliases.may_occur(source);
        if !may_warn {
            read.extra
                .get_or_init(Default::default)
                .replacement
                .replace(Some((context, body.clone())));
        }
        Ok(body)
    }
}

pub(super) struct Frame {
    name: String,
    remaining: usize,
    next_word: bool,
}

// Alias substitutions proceed left-to-right. Keep the rewritten prefix and
// its token spans; untouched suffix bytes and offsets stay in the lexer input.
#[derive(Default)]
pub(super) struct Expanded {
    text: String,
    spans: Vec<(usize, usize)>,
    // End offsets of replaced physical tokens and their rewritten ends.
    edits: Vec<(usize, usize)>,
    original_byte: usize,
    original_token: usize,
}

impl Expanded {
    pub(super) fn token_count(&self, original_count: usize) -> usize {
        self.spans.len() + (original_count - self.original_token)
    }

    fn replace(
        &mut self,
        index: usize,
        value: &str,
        replacement: Vec<(usize, usize)>,
        original: &str,
        tokens: &[(usize, usize)],
    ) {
        if index >= self.spans.len() {
            let token = self.original_token + (index - self.spans.len());
            let (start, end) = tokens[token];
            let prefix = self.text.len();

            self.spans
                .extend(tokens[self.original_token..token].iter().map(|&(a, b)| {
                    (
                        prefix + (a - self.original_byte),
                        prefix + (b - self.original_byte),
                    )
                }));
            self.text.push_str(&original[self.original_byte..start]);
            let at = self.text.len();
            self.text.push_str(value);
            self.spans
                .extend(replacement.into_iter().map(|(a, b)| (at + a, at + b)));
            self.edits.push((end, self.text.len()));
            self.original_byte = end;
            self.original_token = token + 1;
        } else {
            // A nested alias rewrites a token in the replacement just inserted.
            let (start, end) = self.spans[index];
            self.text.replace_range(start..end, value);
            self.edits.last_mut().unwrap().1 = self.text.len();
            if value.len() != end - start {
                for (a, b) in &mut self.spans[index + 1..] {
                    *a = *a - (end - start) + value.len();
                    *b = *b - (end - start) + value.len();
                }
            }
            self.spans.splice(
                index..=index,
                replacement.into_iter().map(|(a, b)| (start + a, start + b)),
            );
        }
    }

    // Bytes outside replacement words retain their distance from the preceding
    // edit. Here-document bodies always occupy such physical source ranges.
    fn rewritten_offset(&self, physical: usize) -> usize {
        let i = self.edits.partition_point(|&(end, _)| end <= physical);
        if i == 0 {
            physical
        } else {
            let (from, to) = self.edits[i - 1];
            to + (physical - from)
        }
    }

    fn physical_offset(&self, rewritten: usize) -> usize {
        let i = self.edits.partition_point(|&(_, end)| end <= rewritten);
        let (from, to) = if i == 0 { (0, 0) } else { self.edits[i - 1] };
        let offset = from + (rewritten - to);
        self.edits
            .get(i)
            .map_or(offset, |&(next, _)| offset.min(next))
    }

    pub(super) fn physical_end(&self, index: usize, reader: &Reader) -> usize {
        self.physical_offset(self.span(index, reader).1)
    }

    pub(super) fn span(&self, index: usize, reader: &Reader) -> (usize, usize) {
        if let Some(span) = self.spans.get(index) {
            return *span;
        }
        let original = self.original_token + (index - self.spans.len());
        let (a, b) = reader
            .spans
            .get(original)
            .copied()
            .unwrap_or((reader.source.len(), reader.source.len()));
        (
            self.text.len() + (a - self.original_byte),
            self.text.len() + (b - self.original_byte),
        )
    }

    pub(super) fn location(
        &self,
        reader: &Reader,
        from: usize,
        position: usize,
    ) -> super::Location {
        let start = self.span(from, reader).0;
        let end = if position > from {
            self.span(position - 1, reader).1
        } else {
            start
        };
        let boundary = self.text.len();
        let original_at = |at: usize| self.original_byte + (at - boundary);
        let text: std::rc::Rc<str> = if end <= boundary {
            self.text[start..end].into()
        } else if start >= boundary {
            reader.source[original_at(start)..original_at(end)].into()
        } else {
            let mut command = String::with_capacity(end - start);
            command.push_str(&self.text[start..]);
            command.push_str(&reader.source[self.original_byte..original_at(end)]);
            command.into()
        };
        let physical_start = self.physical_offset(start);
        let lines = reader.newlines.partition_point(|&n| n < physical_start);
        let len = text.len();
        super::Location::from_source(text, Default::default(), 0, len, reader.first_line + lines)
    }
}

// A replacement must be joined with the following input when it ends inside
// a redirection or continuation, or when an unquoted comment or here-document
// operator can consume text after it. Quoted `#` and `<<` stay in the alias.
fn alias_needs_join(value: &str) -> bool {
    if value.ends_with(['<', '>', '\\']) || value.ends_with("\\\n") {
        return true;
    }
    // Embedded hashes (abc#def, $#) cannot begin a comment.
    if !value.contains("<<")
        && !value.match_indices('#').any(|(i, _)| {
            value[..i]
                .chars()
                .next_back()
                .is_none_or(super::lexer::separator)
        })
    {
        return false;
    }
    // Only skip the full lexer for simple quoting. Escapes, ANSI-C
    // quotes and nested substitutions can change where a quote ends.
    if value.contains(['$', '`', '\\']) {
        return true;
    }
    let mut quote = None;
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() {
            match c {
                '\'' | '"' => quote = Some(c),
                '#' => return true,
                '<' if chars.peek() == Some(&'<') => return true,
                _ => {}
            }
        }
    }
    quote.is_some()
}

// Ordinary parameter expansions do not invoke another parser. A command
// substitution must keep the outer alias disabled while its body is read.
pub(super) fn may_read_nested_command(value: &str) -> bool {
    if value.contains('`') {
        return true;
    }
    value.contains('$')
        && (value.contains('(')
            || memchr::memchr_iter(b'{', value.as_bytes()).any(|i| {
                super::lexer::starts_braced_command(super::lexer::joined(&value[i + 1..]))
            }))
}

struct Mask {
    table: WeakTable,
    name: String,
    active: Vec<String>,
    aliases: Aliases,
}

thread_local! { static MASKS: RefCell<Vec<Mask>> = const { RefCell::new(Vec::new()) }; }

struct MergedAliases {
    frozen: WeakTable,
    live: WeakTable,
    table: std::rc::Rc<crate::alias::Table>,
}

thread_local! {
    static MERGED: RefCell<Option<MergedAliases>> = const { RefCell::new(None) };
}

pub(super) fn merged(
    frozen: &std::rc::Rc<crate::alias::Table>,
    live: &std::rc::Rc<crate::alias::Table>,
) -> std::rc::Rc<crate::alias::Table> {
    use std::rc::Rc;
    MERGED.with_borrow_mut(|slot| {
        if let Some(entry) = slot
            && entry.frozen.as_ptr() == Rc::as_ptr(frozen)
            && entry.live.as_ptr() == Rc::as_ptr(live)
        {
            return entry.table.clone();
        }
        let live_larger = live.len() > frozen.len();
        let (base, extra) = if live_larger {
            (live, frozen)
        } else {
            (frozen, live)
        };
        let mut table = base.as_ref().clone();
        for (name, value) in extra.iter() {
            if live_larger || !table.contains_key(name) {
                table.insert(name.clone(), value.clone());
            }
        }
        let table = Rc::new(table);
        *slot = Some(MergedAliases {
            frozen: Rc::downgrade(frozen),
            live: Rc::downgrade(live),
            table: table.clone(),
        });
        table
    })
}

// A merged table can outlive both the function and the current shell aliases.
// Dropping the previous cached result while replacing it can reenter this hook.
pub(crate) fn forget_alias_table(table: &crate::alias::Table) {
    let _ = MASKS.try_with(|slot| {
        if let Ok(mut entries) = slot.try_borrow_mut()
            && entries
                .first()
                .is_some_and(|m| std::ptr::eq(m.table.as_ptr(), table))
        {
            // All masks in this batch belong to the same original table.
            entries.clear();
        }
    });
    let _ = MERGED.try_with(|slot| {
        if let Ok(mut entry) = slot.try_borrow_mut()
            && entry.as_ref().is_some_and(|e| {
                std::ptr::eq(e.frozen.as_ptr(), table) || std::ptr::eq(e.live.as_ptr(), table)
            })
        {
            entry.take();
        }
    });
}

pub(crate) fn clear_alias_caches() {
    MASKS.with_borrow_mut(Vec::clear);
    MERGED.take();
}

#[test]
fn merged_cache_needs_both_alias_tables() {
    use crate::alias::Table;
    use std::rc::Rc;

    for drop_frozen in [true, false] {
        let frozen = Rc::new(Table::default());
        let live = Rc::new(Table::default());
        let result = merged(&frozen, &live);
        assert!(Rc::ptr_eq(&result, &merged(&frozen, &live)));
        let cached = Rc::downgrade(&result);
        drop(result);
        assert_eq!(cached.strong_count(), 1);
        let (first, remaining) = if drop_frozen {
            (frozen, live)
        } else {
            (live, frozen)
        };
        drop(first);
        assert_eq!(cached.strong_count(), 0);
        drop(remaining);
    }
}

impl Reader {
    fn push_alias(&mut self, frame: Frame) {
        if self.active_aliases.is_none() && self.alias_frames.len() == 16 {
            self.active_aliases = Some(self.alias_frames.iter().map(|f| f.name.clone()).collect());
        }
        if let Some(active) = &mut self.active_aliases {
            active.insert(frame.name.clone());
        }
        self.alias_frames.push(frame);
    }

    pub(super) fn alias_newlines(
        &mut self,
        command_word: bool,
        protected: &[&str],
    ) -> Result<(), Error> {
        loop {
            self.check_newlines(false)?;
            self.alias_at(command_word, Some(protected))?;
            if !matches!(self.peek(), Some(Token::Newline)) {
                return Ok(());
            }
        }
    }

    fn replacement_aliases(&self, name: &str, mask_active: bool) -> Aliases {
        if !mask_active {
            return self.aliases.clone();
        }
        let original = self.aliases.0.as_ref().expect("an alias was found");
        let masked = || {
            let mut table = original.as_ref().clone();
            table.remove(name);
            for frame in &self.alias_frames {
                table.remove(&frame.name);
            }
            Aliases(Some(std::rc::Rc::new(table)))
        };
        MASKS.with_borrow_mut(|cache| {
            cache.retain(|m| m.table.as_ptr() == std::rc::Rc::as_ptr(original));
            if let Some(previous) = cache.iter().find(|m| {
                m.name == name
                    && m.active
                        .iter()
                        .eq(self.alias_frames.iter().map(|f| &f.name))
            }) {
                return previous.aliases.clone();
            }
            let replacement = masked();
            if cache.len() == 4 {
                cache.remove(0);
            }
            cache.push(Mask {
                table: std::rc::Rc::downgrade(original),
                name: name.into(),
                active: self.alias_frames.iter().map(|f| f.name.clone()).collect(),
                aliases: replacement.clone(),
            });
            replacement
        })
    }

    // A replacement ending in shell syntax can take bytes from the following
    // input. Re-lex this uncommon suffix, keeping offsets for outer frames.
    pub(super) fn joined_alias(
        &mut self,
        name: String,
        value: &str,
        nested: Aliases,
    ) -> Result<(), Error> {
        // Joining an unfinished alias lexes a replacement source. Its offsets
        // are no longer physical positions in a speculative buffered read.
        if self.single_read {
            return Err(Error::Invalid("joined alias needs an ordinary read"));
        }
        let index = self.position();
        let count = index + self.tokens.len();
        let span = |i| {
            self.alias_source.as_ref().map_or_else(
                || {
                    self.spans
                        .get(i)
                        .copied()
                        .unwrap_or((self.source.len(), self.source.len()))
                },
                |s| s.span(i, self),
            )
        };
        let physical;
        if let Some(expanded) = &self.alias_source {
            let mut joined = expanded.text.clone();
            joined.push_str(&self.source[expanded.original_byte..]);
            physical = std::borrow::Cow::Owned(joined);
        } else {
            physical = std::borrow::Cow::Borrowed(self.source.as_ref());
        }
        let (start, end) = span(index);
        let mut suffix = &physical[end..];
        let mut source = String::from(&physical[..start]);
        source.push_str(value);
        // A trailing blank permits alias substitution on the delimiter word
        // before the lexer starts collecting its here-document.
        let trimmed = value.trim_end_matches([' ', '\t']);
        if trimmed.len() < value.len() && (trimmed.ends_with("<<") || trimmed.ends_with("<<-")) {
            let rest = suffix.trim_start_matches([' ', '\t']);
            let n = rest.find(super::lexer::separator).unwrap_or(rest.len());
            if n != 0
                && let Some(alias) = nested.get(&rest[..n])
            {
                source.push_str(&suffix[..suffix.len() - rest.len()]);
                source.push_str(alias);
                suffix = &rest[n..];
            }
        }
        let boundary = source.len();
        let old_boundary = physical.len() - suffix.len();
        source.push_str(suffix);
        // Delimiters already consumed by this Reader precede the replacement.
        // Their bodies can still follow it on a later physical line. Preserve
        // those ranges for the lexer and for subsequent function rendering.
        let map = |p| {
            let p = self
                .alias_source
                .as_ref()
                .map_or(p, |s| s.rewritten_offset(p));
            if p >= old_boundary {
                boundary + (p - old_boundary)
            } else {
                p
            }
        };
        // The aliases may insert or remove newlines. Keep one marker per
        // physical source newline so subsequent location queries see LINENO.
        let newlines = self.newlines.iter().map(|&p| map(p)).collect();
        let extents: Vec<_> = self
            .here_extents
            .iter()
            .map(|e| super::lexer::HereExtent {
                start: map(e.start),
                end: map(e.end),
                closing: e.closing.clone(),
            })
            .collect();
        let source: std::rc::Rc<str> = source.into();
        let old_start = if self.relexed {
            self.source.as_ptr().addr()
        } else {
            self.original_lex
        };
        super::here_doc::rewrite_warnings(old_start..old_start + self.source.len(), &|old| {
            let pos = self
                .alias_source
                .as_ref()
                .map_or(old, |s| s.rewritten_offset(old));
            (pos < start).then(|| source.as_ptr().addr() + pos)
        });
        let _here_scan = super::here_doc::Scan::enter(&source[start..], self.final_input);
        for e in &extents {
            if e.start >= start && e.start < e.end {
                super::here_doc::preserve(&source[e.start..e.end], 0, 0);
            }
        }
        let parsed = replacement(nested, || {
            super::lexer::lex_joined(
                &source[start..],
                self.final_input,
                boundary - start,
                self.aliases.clone(),
            )
        });
        if parsed.is_err() {
            let origin = source.as_ptr().addr();
            super::here_doc::rewrite_warnings(origin..origin + source.len(), &|_| {
                Some(self.original_lex)
            });
        }
        let (mut tokens, offsets, _) = parsed?;
        let mut spans: Vec<_> = (0..index).map(span).collect();
        let boundaries: Vec<_> = self
            .alias_frames
            .iter()
            .map(|f| span(count - f.remaining).0)
            .collect();
        spans.extend(offsets.iter().map(|(a, b)| (start + a, start + b)));
        let remaining = |byte| tokens.len() - offsets.partition_point(|(a, _)| start + a < byte);
        for (f, old) in self.alias_frames.iter_mut().zip(boundaries) {
            f.remaining = remaining(boundary + old.saturating_sub(old_boundary));
        }
        self.push_alias(Frame {
            name,
            remaining: remaining(boundary),
            next_word: value.ends_with([' ', '\t']),
        });
        self.here_extents = extents;
        self.spans = spans;
        for token in &mut tokens {
            if let Token::HereBody(_, extent) = token {
                extent.start += start;
                extent.end += start;
            }
        }
        self.tokens = tokens.into();
        self.alias_source = None;
        self.newlines = newlines;
        self.relexed = true;
        self.compact_source = None;
        self.compact_unit = None;
        self.unit = std::rc::Rc::new(super::SourceUnit {
            text: source.clone(),
            subscript_aliases: Default::default(),
        });
        self.source = source;
        Ok(())
    }

    pub(super) fn alias_after_name(&mut self) -> Result<(), Error> {
        if self
            .alias_frames
            .last()
            .is_some_and(|f| f.next_word && f.remaining + 1 == self.tokens.len())
            && self.keyword().is_some_and(crate::word::is_identifier)
        {
            let name = self.tokens.pop_front().unwrap();
            self.alias_at(false, Some(&[]))?;
            self.tokens.push_front(name);
        }
        Ok(())
    }

    pub(super) fn expand_alias(&mut self, command_word: bool) -> Result<(), Error> {
        self.alias_at(command_word, if command_word { None } else { Some(&[]) })
    }

    // A trailing blank also enables substitution outside command position.
    // Only words reserved at the current grammar position are protected there.
    pub(super) fn alias_at(
        &mut self,
        command_word: bool,
        protected: Option<&[&str]>,
    ) -> Result<(), Error> {
        if self.aliases.0.is_none() {
            return Ok(());
        }
        self.expand_at(command_word, protected)
    }

    // Keep the empty-table check at grammar call sites. Tokenizing replacements
    // and maintaining alias frames is shared by every grammar position.
    #[inline(never)]
    fn expand_at(&mut self, command_word: bool, protected: Option<&[&str]>) -> Result<(), Error> {
        let mut enabled = command_word;
        loop {
            let remaining = self.tokens.len();
            let mut after_blank = false;
            while self
                .alias_frames
                .last()
                .is_some_and(|f| remaining <= f.remaining)
            {
                let frame = self.alias_frames.pop().unwrap();
                if let Some(active) = &mut self.active_aliases {
                    active.remove(&frame.name);
                }
                after_blank |= frame.next_word && frame.remaining == remaining;
                enabled |= after_blank;
            }
            let position = self.position();
            let physical = match &self.alias_source {
                Some(source) => position
                    .checked_sub(source.spans.len())
                    .map(|index| source.original_token + index),
                None => Some(position),
            };
            let physical = physical.and_then(|index| self.spans.get(index)).copied();
            if let Some((start, _)) = physical {
                after_blank |= ALIAS_INPUT.with_borrow(|slot| {
                    slot.as_ref().is_some_and(|input| {
                        input.origin == self.original_lex
                            && input.next_words.contains(&(input.origin + start))
                    })
                });
            }
            if !enabled && !after_blank {
                return Ok(());
            }
            let name = match self.peek() {
                Some(Token::TimeUtility) => "time",
                Some(Token::Reserved(name)) => *name,
                Some(Token::Word(word)) if !word.protected && word.assignment.is_none() => {
                    let Some(name) = word.word.as_literal() else {
                        return Ok(());
                    };
                    name
                }
                _ => return Ok(()),
            };
            let Some(value) = self.aliases.get(name) else {
                return Ok(());
            };
            if ((!after_blank || super::READ_OPTIONS.get().posix)
                && !matches!(self.peek(), Some(Token::TimeUtility))
                && protected.map_or_else(|| reserved(name), |words| words.contains(&name)))
                || self.active_aliases.as_ref().map_or_else(
                    || self.alias_frames.iter().any(|f| f.name == name),
                    |active| active.contains(name),
                )
            {
                return Ok(());
            }
            let name = name.to_string();
            if let Some((start, end)) = physical {
                let decision = ALIAS_INPUT.with_borrow_mut(|slot| {
                    let input = slot.as_mut().filter(|i| i.origin == self.original_lex)?;
                    if input.masked.iter().any(|(span, alias)| {
                        alias == &name && span.contains(&(input.origin + start))
                    }) {
                        return Some(false);
                    }
                    if value.contains('\n') || self.aliases.may_occur(value) {
                        input.edit = Some((start..end, name.to_owned(), value.to_owned()));
                        return Some(true);
                    }
                    None
                });
                match decision {
                    Some(true) => {
                        return Err(Error::Invalid("multiline alias continues shell input"));
                    }
                    Some(false) => return Ok(()),
                    None => {}
                }
            }
            let next_word = value.ends_with([' ', '\t']);
            if alias_needs_join(value) {
                let nested = self.replacement_aliases(&name, value.contains(['$', '`']));
                let value = value.to_owned();
                self.joined_alias(name, &value, nested)?;
                continue;
            }
            let nested = self.replacement_aliases(&name, may_read_nested_command(value));
            let replacement = replacement(nested, || lex(value, false, true));
            let (replacement, spans, _) = match replacement {
                Err(Error::Incomplete(_)) => {
                    let nested = self.replacement_aliases(&name, value.contains(['$', '`']));
                    let value = value.to_owned();
                    self.joined_alias(name, &value, nested)?;
                    continue;
                }
                result => result?,
            };
            let index = self.position();
            self.alias_source
                .get_or_insert_with(Default::default)
                .replace(index, value, spans, &self.source, &self.spans);
            self.tokens.pop_front();
            self.push_alias(Frame {
                name,
                remaining: self.tokens.len(),
                next_word,
            });
            for token in replacement.into_iter().rev() {
                self.tokens.push_front(token);
            }
        }
    }
}
