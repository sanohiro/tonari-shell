mod command_cache;
mod display;
pub(crate) mod inline;
pub(crate) use display::{Kind, Origin, Origins};

use crate::pattern::directory::scan;
use std::fs;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use crate::Session;

pub struct Completion {
    pub start: usize,
    pub replacement: String,
    pub end: usize,
    pub choices: Vec<String>,
    pub(crate) ambiguous: bool,
    remaining: Option<(Source, String, Option<usize>)>,
    deferred_files: Vec<bool>,
    pub(crate) nosort: bool,
    origins: Origins,
    display_parent: Option<(usize, PathBuf)>,
    quoting: ChoiceQuoting,
    append_space: bool,
    unmarked: MarkedRows,
    literal_slashes: LiteralSlashes,
}

// The picker can resolve filenames in reverse or filtered order. Store
// one bit per row so discovering a mark never shifts earlier entries.
#[derive(Default)]
pub(crate) struct MarkedRows(Vec<u64>);

impl MarkedRows {
    pub(crate) fn insert(&mut self, index: usize) {
        let slot = index / 64;
        if slot >= self.0.len() {
            self.0.resize(slot + 1, 0);
        }
        self.0[slot] |= 1 << (index % 64);
    }

    fn contains(&self, index: usize) -> bool {
        self.0
            .get(index / 64)
            .is_some_and(|bits| bits & (1 << (index % 64)) != 0)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

// Registered words may contain their own trailing slash as argument data.
pub(crate) enum LiteralSlashes {
    All,
    Indices(MarkedRows),
}

impl LiteralSlashes {
    fn contains(&self, index: usize) -> bool {
        match self {
            Self::All => true,
            Self::Indices(rows) => rows.contains(index),
        }
    }
}

pub(crate) fn default_word_breaks(hostname: bool) -> &'static str {
    if hostname {
        " \t\n\"'@><=;|&(:"
    } else {
        " \t\n\"'><=;|&(:"
    }
}

pub struct Context<'a> {
    pub line: &'a str,
    pub cursor: usize,
    pub words: Vec<String>,
    pub current: usize,
    pub start: usize,
    pub command_start: usize,
    pub command_end: usize,
    quoted_command: bool,
    event: Option<char>,
    duplicate_suffix: bool,
    pub key: u8,
    pub tab: Tab,
}

#[derive(Default)]
enum Quoting {
    #[default]
    Unquoted,
    Single,
    Double,
    Escape,
    DoubleEscape,
}

#[derive(PartialEq, Eq)]
enum WordChar {
    Unquoted,
    Quoted,
    Delimiter,
    DoubleBackslash,
}

impl WordChar {
    fn append(self, word: &mut String, c: char, rest: &str) {
        // In double quotes a backslash before an ordinary character is data.
        // This includes an unfinished filename ending with a backslash at Tab.
        if self != Self::Delimiter
            && !(self == Self::DoubleBackslash
                && matches!(
                    rest.as_bytes().first(),
                    Some(b'$' | b'`' | b'"' | b'\\' | b'\n')
                ))
        {
            word.push(c);
        }
    }
}

pub(crate) fn callback_word(raw: &str) -> &str {
    if !raw.starts_with(['\'', '"']) {
        return raw;
    }
    let mut q = Quoting::default();
    for c in raw.chars() {
        q.consume(c);
    }
    if matches!(q, Quoting::Single | Quoting::Double | Quoting::DoubleEscape) {
        &raw[1..]
    } else {
        raw
    }
}

impl Quoting {
    fn consume(&mut self, ch: char) -> WordChar {
        use Quoting::*;
        let (next, kind) = match (&*self, ch) {
            (Escape, '\n') => (Unquoted, WordChar::Delimiter),
            (DoubleEscape, '\n') => (Double, WordChar::Delimiter),
            (Escape, _) => (Unquoted, WordChar::Quoted),
            (DoubleEscape, _) => (Double, WordChar::Quoted),
            (Single, '\'') | (Double, '"') => (Unquoted, WordChar::Delimiter),
            (Double, '\\') => (DoubleEscape, WordChar::DoubleBackslash),
            (Single | Double, _) => return WordChar::Quoted,
            (Unquoted, '\'') => (Single, WordChar::Delimiter),
            (Unquoted, '"') => (Double, WordChar::Delimiter),
            (Unquoted, '\\') => (Escape, WordChar::Delimiter),
            (Unquoted, _) => return WordChar::Unquoted,
        };
        *self = next;
        kind
    }
}

// Completion needs lexical word boundaries even when an expansion is retained
// as source text. Never execute substitutions to discover those boundaries.
#[derive(Default)]
struct WordSyntax {
    quote: Quoting,
    groups: Vec<(char, Quoting)>,
    dollar: bool,
    redirect: Option<char>,
}

impl WordSyntax {
    fn consume(&mut self, c: char, group_process_substitutions: bool) -> WordChar {
        let unquoted = matches!(self.quote, Quoting::Unquoted);
        let expandable = unquoted || matches!(self.quote, Quoting::Double);
        let in_group = !self.groups.is_empty();
        let kind = if self.groups.last().is_some_and(|(close, _)| c == *close)
            && (unquoted || c == '`' && expandable)
        {
            self.quote = self.groups.pop().unwrap().1;
            WordChar::Quoted
        } else if c == '`' && expandable
            || self.dollar && matches!(c, '(' | '{')
            || group_process_substitutions && self.redirect.is_some() && c == '('
            || in_group && unquoted && c == '('
        {
            let close = match c {
                '(' => ')',
                '{' => '}',
                _ => '`',
            };
            self.groups.push((close, std::mem::take(&mut self.quote)));
            WordChar::Quoted
        } else {
            let kind = self.quote.consume(c);
            if in_group || self.redirect == Some('>') && c == '|' {
                WordChar::Quoted
            } else {
                kind
            }
        };
        self.dollar = c == '$' && expandable;
        self.redirect = (matches!(c, '<' | '>') && kind == WordChar::Unquoted).then_some(c);
        kind
    }
}

// The pattern-closing ')' in a nested case needs the shell grammar. Recognize
// its header without evaluating the subject or treating quoted blanks as separators.
#[derive(Default)]
pub(crate) struct CaseSubjects {
    // Absolute byte after a balanced group, or text.len() + 1 for an open one.
    ends: Vec<usize>,
}

impl CaseSubjects {
    pub(crate) fn header(&mut self, text: &str, start: usize) -> bool {
        let Some(rest) = text[start..].strip_prefix("case") else {
            return false;
        };
        let subject = rest.trim_start_matches([' ', '\t', '\n']);
        if subject.len() == rest.len() {
            return false;
        }
        let mut syntax = WordSyntax::default();
        let mut open = Vec::new();
        let mut i = text.len() - subject.len();
        while i < text.len() {
            let pos = i;
            let c = text[i..].chars().next().unwrap();
            i += c.len_utf8();
            let depth = syntax.groups.len();
            let kind = syntax.consume(c, true);
            if syntax.groups.len() > depth {
                self.ends.resize(text.len(), 0);
                let end = self.ends[pos];
                if end > text.len() {
                    break;
                }
                if end != 0 {
                    syntax.quote = syntax.groups.pop().unwrap().1;
                    i = end;
                } else {
                    open.push(pos);
                }
            } else if syntax.groups.len() < depth {
                self.ends[open.pop().unwrap()] = i;
            } else if kind == WordChar::Unquoted {
                if " \t\n".contains(c) {
                    let rest = text[pos..].trim_start_matches([' ', '\t', '\n']);
                    return rest.strip_prefix("in").is_some_and(|tail| {
                        tail.is_empty() || tail.starts_with([' ', '\t', '\n', '('])
                    });
                }
                if ";|&<>()".contains(c) {
                    return false;
                }
            }
        }
        for pos in open {
            self.ends[pos] = text.len() + 1;
        }
        false
    }
}

// A Tab inside a group or command substitution completes its own command.
// Keep closed substitutions outside the caret in their surrounding command.
fn command_span(line: &str, cursor: usize) -> (std::ops::Range<usize>, bool) {
    let mut span = 0..line.len();
    let mut quoted = false;
    visit_command_groups(line, |start, end, in_quote| {
        if start <= cursor && cursor <= end && start > span.start {
            span = start..end;
            quoted = in_quote;
        }
    });
    (span, quoted)
}

fn visit_command_groups(line: &str, mut visit: impl FnMut(usize, usize, bool)) {
    if memchr::memchr2(b'(', b'`', line.as_bytes()).is_none() {
        return;
    }
    struct Group {
        start: usize,
        close: char,
        command: bool,
        quoted: bool,
        outer: Quoting,
    }

    let mut groups: Vec<Group> = Vec::new();
    let mut quoting = Quoting::default();
    let mut dollar = false;
    let mut redirect = false;
    for (i, c) in line.char_indices() {
        let unquoted = matches!(quoting, Quoting::Unquoted);
        let expandable = unquoted || matches!(quoting, Quoting::Double);
        let close = groups.last().is_some_and(|g| g.close == c);
        if close && (unquoted || c == '`' && expandable) {
            let group = groups.pop().unwrap();
            if group.command {
                visit(group.start, i, group.quoted);
            }
            quoting = group.outer;
        } else if c == '`' && expandable || c == '(' && (unquoted || dollar) {
            let previous = i.checked_sub(1).map(|p| line.as_bytes()[p]);
            let at_boundary = previous.is_none_or(|b| b" \t\n;|&".contains(&b));
            let command = c == '`'
                || redirect
                || line.as_bytes().get(i + 1) != Some(&b'(') && (dollar || at_boundary);
            groups.push(Group {
                start: i + 1,
                close: if c == '`' { '`' } else { ')' },
                command,
                quoted: !unquoted,
                outer: std::mem::take(&mut quoting),
            });
        } else {
            quoting.consume(c);
        }
        dollar = c == '$' && expandable;
        redirect = matches!(c, '<' | '>') && unquoted;
    }
    for group in groups {
        if group.command {
            visit(group.start, line.len(), group.quoted);
        }
    }
}

// History recall needs the entire shell word, including text to the right of
// point. Unfinished syntax in a later argument must not hide this word.
pub(crate) fn token_at_cursor(line: &str, cursor: usize) -> Option<std::ops::Range<usize>> {
    let (command, _) = command_span(line, cursor);
    let source = &line[command.clone()];
    let local = cursor - command.start;
    let spans = crate::parser::recall_tokens(source)
        .or_else(|| {
            // Close a single unfinished construct without altering the text in the editor.
            let mut closed = source.to_owned();
            ['\'', '"', ')', '}'].into_iter().find_map(|delimiter| {
                closed.truncate(source.len());
                closed.push(delimiter);
                crate::parser::recall_tokens(&closed)
            })
        })
        .or_else(|| {
            // If later syntax is still unfinished, accept a shorter prefix only
            // when the shell lexer confirms a complete word at this boundary.
            let mut syntax = WordSyntax::default();
            let end = source.char_indices().find_map(|(i, c)| {
                let plain = syntax.consume(c, true) == WordChar::Unquoted;
                (i >= local && plain && matches!(c, ' ' | '\t' | '\n' | ';' | '|' | '&'))
                    .then_some(i)
            })?;
            crate::parser::recall_tokens(&source[..end])
        })?;
    Some(
        spans
            .into_iter()
            .find(|&(a, b)| a <= local && local <= b)
            .map_or(cursor..cursor, |(a, b)| {
                command.start + a..command.start + b.min(source.len())
            }),
    )
}

impl<'a> Context<'a> {
    // The callback receives source spelling, including quotes and backslashes.
    // Readline keeps a run of punctuation as one COMP_WORDS entry, while the
    // replacement starts after that punctuation.
    pub(crate) fn programmable(&self, breaks: &str, hostname: bool) -> Self {
        let mut words = Vec::new();
        let mut token = self.command_start;
        let mut punctuation = false;
        let mut quoting = WordSyntax::default();
        let end = self.command_end;
        let mut current = None;
        let mut start = self.cursor;
        let mut emit = |a: usize, b: usize, punct: bool| {
            if current.is_none() && self.cursor < a {
                current = Some(words.len());
                words.push(String::new());
            }
            if current.is_none() && self.cursor >= a && self.cursor <= b {
                current = Some(words.len());
                start = if punct { self.cursor } else { a };
                if !punct
                    && hostname
                    && a > self.command_start
                    && self.line.as_bytes()[a - 1] == b'@'
                    && a == self.start + 1
                {
                    start = a - 1;
                }
            }
            words.push(self.line[a..b].to_owned());
        };
        for (off, c) in self.line[self.command_start..self.command_end].char_indices() {
            let i = self.command_start + off;
            // The command span is already bounded. Readline applies word breaks
            // inside closed process substitutions when constructing COMP_WORDS.
            let protected = quoting.consume(c, false) != WordChar::Unquoted;
            let split = !protected && breaks.contains(c);
            let white = !protected && matches!(c, ' ' | '\t');
            if white || punctuation != split {
                if token < i {
                    emit(token, i, punctuation);
                }
                token = i + if white { c.len_utf8() } else { 0 };
            }
            punctuation = split && !white;
        }
        if token < end {
            emit(token, end, punctuation);
        }
        let current = current.unwrap_or_else(|| {
            words.push(String::new());
            words.len() - 1
        });
        Self {
            line: self.line,
            cursor: self.cursor,
            words,
            current,
            start,
            command_start: self.command_start,
            command_end: end,
            quoted_command: self.quoted_command,
            event: self.event,
            duplicate_suffix: self.duplicate_suffix,
            key: self.key,
            tab: self.tab,
        }
    }

    fn command_operand(&self, session: &Session) -> Option<CommandSearch> {
        if self.current == 0
            || self.words.first()?.as_str() != "command"
            || session.functions.contains_key("command")
            || session.disabled_builtins.contains("command")
            || session.reads_aliases() && session.aliases.get("command").is_some()
        {
            return None;
        }
        let mut search = CommandSearch {
            operand: true,
            standard: false,
        };
        let options = &self.words[1..self.current];
        for (i, option) in options.iter().enumerate() {
            if option == "--" {
                return (!search.operand || i + 1 == options.len()).then_some(search);
            }
            let Some(flags) = option.strip_prefix('-') else {
                return (!search.operand).then_some(search);
            };
            if flags.is_empty() {
                return (!search.operand).then_some(search);
            }
            for c in flags.chars() {
                match c {
                    'p' => search.standard = true,
                    'v' | 'V' => search.operand = false,
                    _ => return None,
                }
            }
        }
        Some(search)
    }

    // A redirect owns its filename whether the shell word touches the operator
    // or follows it after blanks. An escaped or quoted operator is ordinary data.
    fn redirect_filename(&self) -> Option<usize> {
        let before = &self.line[..self.start];
        let raw = &self.line[self.start..self.cursor];
        if !raw.contains(['<', '>'])
            && !before
                .trim_end_matches([' ', '\t'])
                .ends_with(['<', '>', '|', '&'])
        {
            return None;
        }
        let mut syntax = WordSyntax::default();
        let mut target = None;
        let mut op_start = 0;
        let mut op_end = 0;
        let span = command_span(self.line, self.cursor).0;
        for (off, c) in self.line[span.start..self.cursor].char_indices() {
            let i = span.start + off;
            let plain = syntax.consume(c, true) == WordChar::Unquoted;
            if plain && matches!(c, '<' | '>')
                || i == op_end && target.is_some() && matches!(c, '|' | '&')
            {
                if i != op_end {
                    op_start = i;
                }
                op_end = i + 1;
                target = matches!(
                    &self.line[op_start..op_end],
                    ">" | "<" | ">>" | "<>" | ">|" | ">&"
                )
                .then_some(op_end);
            } else if let Some(start) = target {
                if plain && matches!(c, ' ' | '\t') {
                    target = (i == start).then_some(i + 1);
                } else if (i == op_end && c == '(') || plain && ";|&".contains(c) {
                    target = None;
                }
            }
        }
        target
    }

    /// Tokenize the current simple command for completion without evaluating it.
    pub(crate) fn scan(line: &'a str, cursor: usize) -> Option<Self> {
        line.get(..cursor)?;
        let mut words = Vec::new();
        let mut word = String::new();
        let mut quoting = WordSyntax::default();
        let mut in_word = false;
        let (span, quoted_command) = command_span(line, cursor);
        let mut start = span.start;
        let mut command_start = start;
        let mut command_end = span.end;
        let mut current = None;
        for (offset, c) in line[span.clone()].char_indices() {
            let i = span.start + offset;
            let kind = quoting.consume(c, true);
            let separator = kind == WordChar::Unquoted && (" \t\n|;&".contains(c));
            // A redirection can immediately follow the command name. Keep
            // its spelling in COMP_LINE, but exclude it from the lookup key.
            if i < cursor
                && in_word
                && words.is_empty()
                && kind == WordChar::Unquoted
                && matches!(c, '<' | '>')
                && !line[i + 1..].starts_with('(')
                && !word.bytes().all(|b| b.is_ascii_digit())
                && assignment_prefix(&line[start..i]).is_none()
            {
                words.push(std::mem::take(&mut word));
                start = i;
                in_word = false;
            }
            if i == cursor {
                current = Some(words.len());
                if !in_word && separator {
                    words.push(String::new());
                }
            }
            if separator {
                if in_word {
                    if i < cursor
                        && words.is_empty()
                        && (assignment_prefix(&line[start..i]).is_some()
                            || matches!(
                                &line[start..i],
                                "{" | "!"
                                    | "time"
                                    | "then"
                                    | "do"
                                    | "else"
                                    | "elif"
                                    | "if"
                                    | "while"
                                    | "until"
                                    | "coproc"
                            ))
                    {
                        word.clear();
                    } else {
                        words.push(std::mem::take(&mut word));
                    }
                }
                if c == '\n' || "|;&".contains(c) {
                    if i >= cursor {
                        command_end = i;
                        in_word = false;
                        break;
                    }
                    words.clear();
                    command_start = i + c.len_utf8();
                }
                if i < cursor {
                    start = i + c.len_utf8();
                    if words.is_empty() {
                        command_start = start;
                    }
                }
                in_word = false;
            } else {
                if !in_word && words.is_empty() && i < cursor {
                    command_start = i;
                }
                in_word = true;
                kind.append(&mut word, c, &line[i + c.len_utf8()..]);
            }
        }
        if current.is_none() {
            current = Some(words.len());
            words.push(word);
        } else if in_word {
            words.push(word);
        }
        Some(Self {
            line,
            cursor,
            words,
            current: current?,
            start,
            command_start,
            command_end,
            quoted_command,
            event: None,
            duplicate_suffix: false,
            key: 9,
            tab: Tab::Insert,
        })
    }
}

// Inspect the source spelling so a quoted name or escaped equals remains a command.
fn assignment_prefix(word: &str) -> Option<usize> {
    let name = crate::word::name_chars_len(word);
    if !crate::parser::is_identifier(&word[..name]) {
        return None;
    }
    let mut rest = &word[name..];
    if let Some(subscript) = rest.strip_prefix('[') {
        let mut quote = Quoting::default();
        let mut depth = 1;
        let end = subscript
            .char_indices()
            .find(|&(_, c)| {
                if quote.consume(c) == WordChar::Unquoted {
                    match c {
                        '[' => depth += 1,
                        ']' => depth -= 1,
                        _ => {}
                    }
                }
                depth == 0
            })?
            .0;
        rest = &subscript[end + 1..];
    }
    let value = rest.strip_prefix('+').unwrap_or(rest).strip_prefix('=')?;
    Some(word.len() - value.len())
}

pub(crate) fn dequote(raw: &str) -> std::borrow::Cow<'_, str> {
    if memchr::memchr3(b'\\', b'\'', b'"', raw.as_bytes()).is_none() {
        return raw.into();
    }
    let mut quote = Quoting::default();
    let mut word = String::with_capacity(raw.len());
    for (i, c) in raw.char_indices() {
        quote
            .consume(c)
            .append(&mut word, c, &raw[i + c.len_utf8()..]);
    }
    word.into()
}

pub(crate) fn shared_prefix<'a>(first: &'a str, other: &str) -> &'a str {
    let mut end = first
        .bytes()
        .zip(other.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !first.is_char_boundary(end) {
        end -= 1;
    }
    &first[..end]
}

struct Common {
    remaining: Option<(Source, String, Option<usize>)>,
    origins: Origins,
    text: String,
    unique: bool,
    unmark_dirs: bool,
    local_names: bool,
    literal_slash: bool,
}

impl Common {
    fn new(text: String) -> Self {
        Self {
            text,
            origins: Origins::Words,
            remaining: None,
            unique: true,
            unmark_dirs: false,
            local_names: false,
            literal_slash: false,
        }
    }

    fn could_change(&self, name: &str) -> bool {
        if self.unique {
            name != self.text
        } else {
            !name.starts_with(&self.text)
        }
    }

    // Called for a distinct, validated candidate. Stop as soon as further
    // candidates cannot change the common prefix or make it unique again.
    fn narrow(&mut self, name: &str, lower_bound: &str) -> ControlFlow<()> {
        self.unique = false;
        let end = shared_prefix(&self.text, name).len();
        self.text.truncate(end);
        if self.text == lower_bound {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }

    // Match the spelling that the sorted list would choose: prefer an exact
    // typed prefix, then byte order. Different folded scalars may have different widths.
    fn narrow_folded(
        &mut self,
        name: &str,
        prefix: &str,
        locale: crate::session::CharacterLocale,
        map_case: bool,
        defer_fallback: Option<&mut bool>,
    ) -> ControlFlow<()> {
        let mut old_len = 0;
        let mut new_len = 0;
        for (a, b) in self.text.chars().zip(name.chars()) {
            if a != b {
                if !(crate::pattern::same_letter(a, b, locale)
                    || map_case && matches!((a, b), ('-', '_') | ('_', '-')))
                {
                    break;
                }
                // Choosing a spelling among folded alternatives can require
                // comparing every ignored name, even when a preferred one wins.
                if let Some(defer) = defer_fallback {
                    *defer = true;
                    return ControlFlow::Break(());
                }
            }
            old_len += a.len_utf8();
            new_len += b.len_utf8();
        }
        let old = &self.text[..old_len];
        let new = &name[..new_len];
        let new_exact = new.starts_with(prefix);
        let old_exact = old.starts_with(prefix);
        if new_exact && !old_exact || new_exact == old_exact && new < old {
            self.text.clear();
            self.text.push_str(new);
        } else {
            self.text.truncate(old_len);
        }
        self.unique = false;
        if self.text == prefix {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }

    fn endpoints(first: &str, last: &str, multiple: bool, lower_bound: &str) -> Self {
        let mut common = Self::new(first.to_owned());
        if multiple {
            let _ = common.narrow(last, lower_bound);
        }
        common
    }

    fn from_names<'a>(mut names: impl Iterator<Item = &'a str>, lower_bound: &str) -> Option<Self> {
        let mut common = Self::new(names.next()?.to_owned());
        for name in names {
            if common.could_change(name) && common.narrow(name, lower_bound).is_break() {
                break;
            }
        }
        Some(common)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct CommandSearch {
    operand: bool,
    standard: bool,
}

impl CommandSearch {
    fn path<'a>(self, session: &'a Session) -> std::borrow::Cow<'a, std::ffi::OsStr> {
        if self.standard {
            crate::execute::default_system_path().into()
        } else {
            session.search_path(&[])
        }
    }
}

pub enum Source {
    Words(Vec<String>),
    LiteralWords {
        source: std::rc::Rc<crate::completion_spec::WordList>,
        keep_order: bool,
    },
    Files,
    Directories,
    Commands,
    CommandOperand(CommandSearch),
}

impl Source {
    fn matches(self, prefix: &str, session: &Session, tab: Tab) -> Option<(Common, Vec<String>)> {
        let list = tab != Tab::Insert;
        let command_search = if let Self::CommandOperand(search) = self {
            search
        } else {
            CommandSearch::default()
        };
        let origin = match &self {
            Self::Directories => Origin::Directory,
            Self::Files => Origin::Path,
            Self::Commands | Self::CommandOperand(_) => Origin::Command,
            _ => Origin::Word,
        };
        let mut bare_directory = false;
        let words = match self {
            Self::Words(words) => {
                return Some((
                    Common::from_names(words.iter().map(String::as_str), "")?,
                    words,
                ));
            }
            Self::LiteralWords { source, keep_order } => {
                let ifs = session.ifs();
                if keep_order {
                    let names = source.ordered_matches(prefix, &ifs);
                    if !list {
                        return Some((Common::from_names(names, prefix)?, Vec::new()));
                    }
                    if tab == Tab::Preview {
                        let mut first = Vec::new();
                        let mut common = None;
                        let mut more = false;
                        for name in names {
                            let entry = common.get_or_insert_with(|| Common::new(name.to_owned()));
                            if entry.could_change(name) {
                                let _ = entry.narrow(name, prefix);
                            }
                            if !more && !first.contains(&name) {
                                if first.len() < PREVIEW_ITEMS {
                                    first.push(name);
                                } else {
                                    more = true;
                                }
                            }
                            if more && entry.text == prefix {
                                break;
                            }
                        }
                        let mut common = common?;
                        if more {
                            common.remaining = Some((
                                Source::LiteralWords {
                                    source: source.clone(),
                                    keep_order,
                                },
                                prefix.to_owned(),
                                None,
                            ));
                        }
                        return Some((common, first.into_iter().map(str::to_owned).collect()));
                    }
                    let mut seen = foldhash::HashSet::default();
                    let words: Vec<_> = names
                        .filter(|name| seen.insert(*name))
                        .map(str::to_owned)
                        .collect();
                    return Some((
                        Common::from_names(words.iter().map(String::as_str), prefix)?,
                        words,
                    ));
                }
                if let Some(matches) = source.indexed(prefix, &ifs) {
                    let mut common = Common::endpoints(
                        source.word(*matches.first()?),
                        source.word(*matches.last()?),
                        matches.len() > 1,
                        prefix,
                    );
                    let choices = if list {
                        let visible = if tab == Tab::Preview {
                            &matches[..matches.len().min(PREVIEW_ITEMS)]
                        } else {
                            matches
                        };
                        if visible.len() < matches.len() {
                            common.remaining = Some((
                                Source::LiteralWords {
                                    source: source.clone(),
                                    keep_order,
                                },
                                prefix.to_owned(),
                                Some(matches.len()),
                            ));
                        }
                        visible.iter().map(|&r| source.word(r).to_owned()).collect()
                    } else {
                        Vec::new()
                    };
                    return Some((common, choices));
                }
                if !list {
                    let names = source.first_tab_matches(prefix, &ifs);
                    return Some((Common::from_names(names, prefix)?, Vec::new()));
                }
                source
                    .sorted_matches(prefix, &ifs)
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            }
            Self::Commands | Self::CommandOperand(_) if !prefix.contains('/') => {
                if !list {
                    return Some((common_command(prefix, session, command_search)?, Vec::new()));
                }
                let (names, directory) = command_names(prefix, session, false, command_search);
                bare_directory = directory;
                crate::pattern::sorted_unique(names)
            }
            Self::Files | Self::Directories | Self::Commands | Self::CommandOperand(_) => {
                let filter = match self {
                    Self::Directories => FileFilter::Directories,
                    Self::Commands | Self::CommandOperand(_) => {
                        FileFilter::Commands(crate::execute::IgnoredExecutables::new(session))
                    }
                    _ => FileFilter::Any,
                };
                let directory = Directory::open(prefix, session)?;
                let ignored = matches!(filter, FileFilter::Any)
                    .then(|| session.get("FIGNORE"))
                    .flatten()
                    .filter(|s| !s.is_empty());
                let locale = (cfg!(target_os = "macos") && list)
                    .then(|| crate::pattern::completion_locale(session))
                    .flatten();
                let (mut common, choices) = if tab == Tab::Preview
                    && directory.fold.is_none()
                    && ignored.is_none()
                {
                    directory.first_page(&filter, self, prefix, locale.as_deref())?
                } else if list {
                    let mut choices = Vec::new();
                    directory.collect(&filter, true, true, &mut choices);
                    filter_ignored(
                        &mut choices,
                        ignored.as_deref(),
                        session.shopt.force_fignore,
                    );
                    let common = if locale.is_some() && directory.fold.is_none() {
                        Common::from_names(choices.iter().map(String::as_str), prefix)?
                    } else {
                        choices = crate::pattern::sorted_names(choices);
                        if let Some(locale) = directory.fold {
                            let mut common = Common::new(choices.first()?.clone());
                            for name in &choices[1..] {
                                if common
                                    .narrow_folded(name, prefix, locale, directory.map_case, None)
                                    .is_break()
                                {
                                    break;
                                }
                            }
                            common
                        } else {
                            let first = choices.first()?;
                            let last = choices.last()?;
                            Common::endpoints(first, last, first != last, prefix)
                        }
                    };
                    if let Some(locale) = locale {
                        crate::pattern::sort_completion(&mut choices, &locale);
                    }
                    (common, choices)
                } else {
                    let suffixes: Vec<_> = ignored
                        .as_deref()
                        .into_iter()
                        .flat_map(|patterns| patterns.split(':'))
                        .filter(|s| !s.is_empty())
                        .collect();
                    let common =
                        common_file(&directory, &filter, &suffixes, session.shopt.force_fignore);
                    (common?, Vec::new())
                };
                common.unmark_dirs = session.bindings.unmarked_dirs
                    || (common.unique
                        && !session.bindings.mark_symlinked_dirs
                        && common.text.strip_suffix('/').is_some_and(|parent| {
                            parent != prefix
                                && parent
                                    .strip_prefix(directory.dir.as_ref())
                                    .is_some_and(|name| directory.path.join(name).is_symlink())
                        }));
                if common.unmark_dirs
                    && !common.unique
                    && common.text.len() > directory.dir.len()
                    && common.text.ends_with('/')
                {
                    common.text.pop();
                }
                // A directory entry named "~" is literal. A filenames callback
                // may instead deliberately supply a shell home reference.
                common.local_names = directory.dir.is_empty();
                common.origins = if list
                    && !directory.base.is_empty()
                    && (directory.fold.is_none()
                        || choices
                            .iter()
                            .all(|name| name[directory.dir.len()..].starts_with(directory.base)))
                {
                    Origins::SiblingPaths(origin, directory.base.len())
                } else {
                    Origins::Uniform(origin)
                };
                return Some((common, choices));
            }
        };
        // These generators return sorted choices. The first and last determine
        // the common prefix of the whole list, including multibyte boundaries.
        let mut common = if origin == Origin::Command && session.bindings.ignore_case {
            let mut common = Common::new(words.first()?.clone());
            for name in &words[1..] {
                if common
                    .narrow_folded(name, prefix, session.character_locale(), false, None)
                    .is_break()
                {
                    break;
                }
            }
            common
        } else {
            Common::endpoints(words.first()?, words.last()?, words.len() > 1, prefix)
        };
        if bare_directory && common.unique {
            common.text.push('/');
        }
        common.origins = if bare_directory {
            Origins::CommandsWithDirectory(prefix.to_owned())
        } else {
            Origins::Uniform(origin)
        };
        Some((common, words))
    }
}

pub(crate) const PREVIEW_ITEMS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Insert,
    Preview,
    Picker,
    List,
}

pub fn at(
    history: Option<&crate::history::History>,
    line: &str,
    cursor: usize,
    session: &mut Session,
    request: (Tab, u8),
    files_only: bool,
    last_status: u8,
) -> Option<Completion> {
    let (mut tab, key) = request;
    let mut context = Context::scan(line, cursor)?;
    context.key = key;
    context.duplicate_suffix = session.bindings.duplicate_suffix;
    if session.histexpand {
        context.event = session
            .scalar_setting("histchars")
            .as_deref()
            .unwrap_or("!^#")
            .chars()
            .next();
    }
    context.tab = tab;
    let redirect = !files_only
        && context.redirect_filename().is_some_and(|start| {
            context.start = start;
            true
        });
    let files_only = files_only || redirect;
    let first = context.current == 0;
    let start = context.start;
    // COMP_WORDS includes the untouched suffix, but Tab replaces only up to point.
    let partial;
    let prefix = if cursor == line.len() && !redirect {
        context.words.get(context.current)?.as_str()
    } else {
        partial = dequote(&line[start..cursor]);
        partial.as_ref()
    };
    let command = (!first).then(|| context.words[0].as_str());
    // Registered definitions own the candidate list, including an explicitly
    // empty result. Only the shell's default completion offers learned arguments.
    let configured = !files_only
        && session.shopt.progcomp
        && session.completions.configured(command, prefix, session);
    let adjusted = if configured {
        let breaks = session.completion_breaks();
        let plain = breaks == default_word_breaks(session.shopt.hostcomplete)
            && line[context.command_start..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" _-./\t".contains(&b));
        (!plain).then(|| context.programmable(&breaks, session.shopt.hostcomplete))
    } else {
        None
    };
    let callback = adjusted.as_ref().unwrap_or(&context);
    let callback_prefix = &line[callback.start..cursor];
    let generated = if configured && (callback.current != 0 || command.is_none()) {
        crate::completion_spec::for_tab(
            session,
            command,
            callback_prefix,
            Some(callback),
            &mut tab,
            last_status,
        )
    } else {
        None
    };
    let list = tab != Tab::Insert;
    if let Some(mut generated) = generated {
        let match_prefix = dequote(callback_prefix);
        // Resolve home syntax only for a filesystem lookup. A word list
        // must see the original prefix even when it permits -o default.
        let mut display_parent = None;
        let mut lookup = |source: Source, abbreviate: bool| {
            if !matches!(source, Source::Directories | Source::Files) {
                return source.matches(&match_prefix, session, tab);
            }
            let dirs = matches!(source, Source::Directories);
            display_parent = path_parent(callback_prefix, &match_prefix, session);
            let expanded = display_parent
                .as_ref()
                .map(|(display, parent)| format!("{}{}", parent, &match_prefix[display.len()..]));
            let prefix = expanded.as_deref().unwrap_or(&match_prefix);
            source.matches(prefix, session, tab).or_else(|| {
                abbreviate
                    .then(|| abbreviated(prefix, dirs, false, session))
                    .flatten()
            })
        };
        let files = matches!(generated.source, Source::Files);
        let matches = lookup(generated.source, true).or_else(|| {
            if !generated.filenames_fallback || files {
                return None;
            }
            generated.literal_slashes = LiteralSlashes::Indices(MarkedRows::default());
            lookup(Source::Files, false)
        });
        if matches.is_some() || !generated.fallback || generated.filenames_fallback {
            let (mut common, mut choices) = matches?;
            if let Some((display, parent)) = &display_parent {
                for word in std::iter::once(&mut common.text).chain(&mut choices) {
                    if !word.starts_with(parent) {
                        return None;
                    }
                    word.replace_range(..parent.len(), display);
                }
            }
            if common.unique && generated.unmarked.contains(0) {
                common.text.push('/');
                common.unmark_dirs = true;
            } else if common.unique && common.text.ends_with('/') {
                common.literal_slash = generated.literal_slashes.contains(0);
            }
            if let Some(origins) = generated.origins.take() {
                common.origins = origins;
            }
            let source_prefix =
                home_source_prefix(session, callback_prefix, Some(&common.text), &choices);
            let mut completion = context.completion(
                callback.start,
                common,
                choices,
                generated.noquote,
                !generated.nospace && cursor == line.len(),
                (
                    source_prefix,
                    quotes_home(session, callback_prefix, source_prefix, generated.noquote),
                ),
            );
            if !generated.unmarked.is_empty() {
                completion.unmarked = generated.unmarked;
            }
            completion.display_parent =
                display_parent.map(|(display, path)| (display.len(), path.into()));
            completion.deferred_files = generated.deferred_files;
            completion.nosort = generated.nosort;
            completion.literal_slashes = generated.literal_slashes;
            return Some(completion);
        }
    }
    if !files_only && first && &line[start..cursor] == "." {
        return Some(context.completion(
            start,
            Common::new("./".into()),
            vec![],
            false,
            false,
            (0, false),
        ));
    }
    // Readline leaves inner shell quotes alone in a double-quoted substitution.
    // A backslash-escaped quote is filename data and can be completed.
    if context.quoted_command {
        let mut quoting = Quoting::default();
        if line[start..cursor].chars().any(|c| {
            let kind = quoting.consume(c);
            matches!(c, '\'' | '"') && kind == WordChar::Delimiter
        }) {
            return None;
        }
    }
    if !files_only {
        let raw = &line[start..cursor];
        let mut quoting = Quoting::default();
        let mut file_start = assignment_prefix(raw);
        let breaks = raw
            .contains(['=', ':'])
            .then(|| session.completion_breaks());
        for (offset, c) in raw.char_indices() {
            if quoting.consume(c) != WordChar::Unquoted {
                continue;
            }
            if matches!(c, '>' | '<') {
                let clobber = c == '>' && raw.as_bytes().get(offset + 1) == Some(&b'|');
                file_start = Some(offset + 1 + usize::from(clobber));
            } else if matches!(c, '=' | ':') && breaks.as_ref().is_some_and(|b| b.contains(c)) {
                file_start = Some(offset + 1);
            }
        }
        if let Some(skip) = file_start {
            let prefix = dequote(&raw[skip..]);
            let suffix_context = Context {
                start: start + skip,
                ..context
            };
            if let Some(result) = expanded_path(&suffix_context, &prefix, session, None, tab, true)
                .or_else(|| variable_completion(&suffix_context, session, list))
                .or_else(|| user_completion(&suffix_context, &raw[skip..], start + skip))
            {
                return Some(result);
            }
            let (common, choices) = Source::Files.matches(&prefix, session, tab)?;
            return Some(suffix_context.completion(
                start + skip,
                common,
                choices,
                false,
                cursor == line.len(),
                (0, false),
            ));
        }
        if let Some(result) = user_completion(&context, raw, start) {
            return Some(result);
        }
    }
    if line[start..cursor].starts_with("\\~") && prefix.contains('/') {
        let relative = format!("./{prefix}");
        let source = if matches!(command, Some("cd" | "pushd")) && !files_only {
            Source::Directories
        } else {
            Source::Files
        };
        let (mut common, mut choices) = source.matches(
            &relative,
            session,
            if tab == Tab::Preview { Tab::List } else { tab },
        )?;
        for word in std::iter::once(&mut common.text).chain(&mut choices) {
            if word.starts_with("./~") {
                word.drain(..2);
            }
        }
        return Some(context.completion(
            start,
            common,
            choices,
            false,
            cursor == line.len(),
            (0, false),
        ));
    }
    if let Some(result) = expanded_path(&context, prefix, session, command, tab, files_only) {
        return Some(result);
    }
    if (!files_only || redirect)
        && let Some(variable) = variable_completion(&context, session, list)
    {
        return Some(variable);
    }
    let (common, choices) = ordinary(&context, prefix, session, command, tab, files_only, history)?;
    Some(context.completion(
        start,
        common,
        choices,
        false,
        cursor == line.len(),
        (0, false),
    ))
}

fn user_completion(context: &Context<'_>, raw: &str, start: usize) -> Option<Completion> {
    if let Some(user) = raw.strip_prefix('~')
        && !user.contains('/')
    {
        let mut choices: Vec<_> = user_names(user)
            .into_iter()
            .map(|s| format!("~{s}/"))
            .collect();
        choices.sort_unstable();
        choices.dedup();
        if user.is_empty() {
            choices.insert(0, "~/".into());
        }
        let mut common = Common::from_names(choices.iter().map(String::as_str), raw)?;
        common.origins = Origins::Uniform(Origin::Directory);
        return Some(context.completion(start, common, choices, false, false, (1, false)));
    }
    None
}

fn ordinary(
    context: &Context<'_>,
    prefix: &str,
    session: &Session,
    command: Option<&str>,
    tab: Tab,
    files_only: bool,
    journal: Option<&crate::history::History>,
) -> Option<(Common, Vec<String>)> {
    let list = tab != Tab::Insert;
    let first = context.current == 0;
    if first && prefix.is_empty() && !files_only && session.shopt.no_empty_cmd_completion {
        return None;
    }
    let dirs = matches!(command, Some("cd" | "pushd")) && !files_only;
    let history = || {
        let mut kinds = Vec::new();
        let names = crate::history::arguments::candidates(
            journal,
            session,
            &context.words,
            context.current,
            dirs,
            list.then_some(&mut kinds),
        );
        let (mut common, names) = alternatives(names, prefix)?;
        if list {
            common.origins = Origins::Ranked(kinds);
        }
        Some((common, names))
    };
    if prefix.is_empty()
        && !files_only
        && context.current > 1
        && context.words[context.current - 1].starts_with('-')
        && let Some(result) = history()
    {
        return Some(result);
    }
    let default_source = if files_only {
        Source::Files
    } else if session.shopt.hostcomplete
        && {
            let raw = &context.line[context.start..context.cursor];
            let mut quoting = Quoting::default();
            raw.char_indices().any(|(i, c)| {
                let kind = quoting.consume(c);
                c == '@' && (kind == WordChar::Unquoted || i == 1 && raw.starts_with(['\'', '"']))
            })
        }
        && let Some((user, host)) = prefix.rsplit_once('@')
    {
        let names = host_names(host, session)
            .into_iter()
            .map(|s| format!("{user}@{s}"))
            .collect();
        let names = crate::pattern::sorted_unique(names);
        if names.is_empty() {
            Source::Files
        } else {
            Source::Words(names)
        }
    } else if let Some(search) = context.command_operand(session) {
        Source::CommandOperand(search)
    } else if first {
        Source::Commands
    } else {
        Source::Files
    };
    let files = matches!(default_source, Source::Files | Source::Directories);
    let source = if dirs && files {
        Source::Directories
    } else {
        default_source
    };
    let command_path =
        matches!(source, Source::Commands | Source::CommandOperand(_)) && prefix.contains('/');
    source
        .matches(prefix, session, tab)
        .or_else(|| {
            (first && !files_only)
                .then(|| Source::Directories.matches(prefix, session, tab))
                .flatten()
        })
        .or_else(|| {
            (files || command_path)
                .then(|| abbreviated(prefix, dirs, command_path, session))
                .flatten()
        })
        .or_else(|| {
            if files_only || first || prefix.is_empty() {
                return None;
            }
            history()
        })
}

fn variable_name(head: &str) -> Option<&str> {
    let head = head.strip_prefix('$')?;
    let name = head
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(head);
    crate::parser::is_identifier(name).then_some(name)
}

// Completion must not advance RANDOM or another variable that changes on a read.
fn variable_value(head: &str, session: &Session) -> Option<String> {
    let name = variable_name(head)?;
    session.passive_lookup(|| session.get(name)).flatten()
}

// A leading "$name" of a typed path without its quotes, and its value.
fn typed_variable<'a>(raw: &'a str, session: &Session) -> Option<(&'a str, String)> {
    let (head, _) = raw.split_once('/')?;
    let head = head
        .strip_prefix('"')
        .map_or(head, |h| h.strip_suffix('"').unwrap_or(h));
    Some((head, variable_value(head, session)?))
}

pub(crate) fn starts_with_variable(word: &str) -> bool {
    word.split_once('/')
        .is_some_and(|(head, _)| variable_name(head).is_some())
}

// The path a word names once the shell expands its leading "$name/". Join as
// the shell does: "$HOME//x" is not the absolute path "/x".
pub(crate) fn variable_path(word: &str, session: &Session) -> Option<PathBuf> {
    let (head, tail) = word.split_once('/')?;
    let value = variable_value(head, session)?;
    Some(format!("{value}/{tail}").into())
}

fn path_parent<'a>(raw: &str, prefix: &'a str, session: &Session) -> Option<(&'a str, String)> {
    if crate::completion_spec::literal_home_prefix(raw) {
        let end = prefix.find('/')? + 1;
        let display = &prefix[..end];
        return Some((display, format!("./{display}")));
    }
    let (head, value) = typed_variable(raw, session)?;
    let display = prefix.get(..=head.len())?;
    (display.starts_with(head) && display.ends_with('/'))
        .then(|| (display, format!("{}/", value.trim_end_matches('/'))))
}

// Directories for a typed word, spelled with the variable it starts with.
pub(crate) fn typed_directories(raw: &str, session: &Session) -> Vec<String> {
    let prefix = dequote(raw);
    let slash = !session.bindings.unmarked_dirs;
    let Some((display, parent)) = path_parent(raw, &prefix, session) else {
        return file_names(&prefix, true, slash, session);
    };
    let path = format!("{parent}{}", &prefix[display.len()..]);
    let mut names = file_names(&path, true, slash, session);
    for name in &mut names {
        if name.starts_with(&parent) {
            name.replace_range(..parent.len(), display);
        }
    }
    names
}

fn needs_quotes(session: &Session, value: &str) -> bool {
    let ifs = session.ifs();
    value.contains(['*', '?', '[']) || value.chars().any(|c| ifs.contains(c))
}

fn expanded_path(
    context: &Context<'_>,
    prefix: &str,
    session: &Session,
    command: Option<&str>,
    tab: Tab,
    files_only: bool,
) -> Option<Completion> {
    let Context {
        line,
        start,
        cursor,
        ..
    } = *context;
    let raw = &line[start..cursor];
    let (outer, raw) = if let Some(q @ ('"' | '\'')) = raw.chars().next() {
        (Some(q), &raw[1..])
    } else {
        (None, raw)
    };
    if let Some((head, rest)) = raw.split_once('/')
        && (head.starts_with('$') && outer != Some('\'')
            || head.starts_with('~') && (session.shopt.direxpand || outer.is_some()))
    {
        // Variable completion closes the double quote before appending slash.
        let head = if outer == Some('"') && head.starts_with('$') {
            head.strip_suffix('"').unwrap_or(head)
        } else {
            head
        };
        let value = if head == "~" {
            session.tilde_home().map(|home| {
                if home.is_empty() {
                    "/".into()
                } else {
                    home.into_owned()
                }
            })
        } else if let Some(user) = head.strip_prefix('~') {
            crate::word::named_home(user)
        } else {
            let name = &head[1..];
            let name = name
                .strip_prefix('{')
                .and_then(|s| s.strip_suffix('}'))
                .unwrap_or(name);
            crate::parser::is_identifier(name)
                .then(|| session.get(name))
                .flatten()
        };
        if let Some(value) = value.filter(|s| !s.is_empty()) {
            let path = if session.shopt.direxpand {
                std::path::absolute(value)
                    .ok()?
                    .into_os_string()
                    .into_string()
                    .ok()?
            } else {
                value
            };
            let parent = format!("{}/", path.trim_end_matches('/'));
            // The scanner has already removed quoting from the current word.
            let rest = prefix.split_once('/').map_or(rest, |(_, tail)| tail);
            let expanded = format!("{parent}{rest}");
            let source = if command.is_none() && !files_only {
                Source::Commands
            } else if matches!(command, Some("cd" | "pushd")) && !files_only {
                Source::Directories
            } else {
                Source::Files
            };
            if let Some((mut common, mut choices)) = source.matches(&expanded, session, tab) {
                let mut offset = 0;
                if head.starts_with('$')
                    && !session.shopt.direxpand
                    && common.text.starts_with(&parent)
                {
                    // A corrected parent is a literal path, with no source prefix.
                    // Preserve only syntax typed by the user. Names read from
                    // the directory remain literal even if they contain '$'.
                    let display = format!("{head}/");
                    for name in std::iter::once(&mut common.text).chain(&mut choices) {
                        name.replace_range(..parent.len(), &display);
                    }
                    offset = display.len();
                    if !session.shopt.complete_fullquote {
                        // An already typed variable reference in the leaf is
                        // also eligible for expansion when full quoting is off.
                        if let Some(n) = rest.strip_prefix('$')
                            && crate::parser::is_identifier(n)
                            && std::iter::once(&common.text).chain(&choices).all(|name| {
                                name.get(offset..)
                                    .is_some_and(|tail| tail.starts_with(rest))
                            })
                        {
                            offset += rest.len();
                        }
                    }
                }
                let mut result = context.completion(
                    start,
                    common,
                    choices,
                    false,
                    cursor == line.len(),
                    (offset, offset > 0 && needs_quotes(session, &path)),
                );
                if offset > 0 && tab != Tab::Insert {
                    result.display_parent = Some((head.len() + 1, parent.into()));
                }
                return Some(result);
            }
        }
    }
    None
}

fn variable_completion(context: &Context<'_>, session: &Session, list: bool) -> Option<Completion> {
    let cursor = context.cursor;
    let end = context.line.len();
    let raw = &context.line[context.start..cursor];
    let (quote, raw) = match raw.as_bytes().first() {
        Some(&q @ (b'\'' | b'"')) => (Some(char::from(q)), &raw[1..]),
        _ => (None, raw),
    };
    let tail = raw.strip_prefix('$')?;
    let (braced, prefix) = tail.strip_prefix('{').map_or((false, tail), |p| (true, p));
    if !prefix.is_empty() && !crate::parser::is_identifier(prefix) {
        return None;
    }
    let names = session.variable_names(prefix);
    let mut common = Common::endpoints(names.first()?, names.last()?, names.len() > 1, prefix);
    let directory = common.unique && cursor == end && session.variable_is_directory(&common.text);
    let close = |name: &mut String| {
        if braced && !context.line[cursor..].starts_with('}') {
            name.push('}');
        }
        if cursor == end
            && let Some(q) = quote
        {
            name.push(q);
        }
        if directory {
            name.push('/');
        }
    };
    if common.unique {
        close(&mut common.text);
    }
    if list && !common.unique {
        common.origins = Origins::VariableNames {
            at_end: cursor == end,
        };
    }
    let choices = if list {
        names
            .into_iter()
            .map(|mut n| {
                close(&mut n);
                n
            })
            .collect()
    } else {
        Vec::new()
    };
    Some(context.completion(
        cursor - prefix.len(),
        common,
        choices,
        true,
        cursor == end,
        (0, false),
    ))
}

// Callback choices keep a typed "$name/" or leading "~" unescaped when every
// choice and the inserted common text share it; ChoiceQuoting::spell copies
// this many bytes as typed. Before the common text exists, pass None. An
// inserted unique result may carry no choices; its common text decides.
fn home_source_prefix(
    session: &Session,
    typed: &str,
    common: Option<&str>,
    choices: &[String],
) -> usize {
    let all = |prefix: &str| {
        common.is_none_or(|c| c.starts_with(prefix))
            && choices.iter().all(|w| w.starts_with(prefix))
    };
    if let Some((head, _)) = typed_variable(typed, session)
        && all(&format!("{head}/"))
    {
        head.len() + 1
    } else {
        usize::from(typed.starts_with('~') && all("~"))
    }
}

// A kept "$name/" whose value needs quoting goes inside an added double quote.
fn quotes_home(session: &Session, typed: &str, source_prefix: usize, noquote: bool) -> bool {
    source_prefix > 1
        && !noquote
        && typed_variable(typed, session).is_some_and(|(_, v)| needs_quotes(session, &v))
}

// A quote in the leaf must leave the entire typed tilde prefix live.
fn tilde_prefix(typed: &str, choices: &[String]) -> Option<usize> {
    let (head, _) = typed.strip_prefix('~')?.split_once('/')?;
    if !head
        .chars()
        .all(|c| c.is_alphanumeric() || "_-+.".contains(c))
    {
        return None;
    }
    let len = head.len() + 2;
    choices
        .iter()
        .all(|w| w.starts_with(&typed[..len]))
        .then_some(len)
}

// How callback choices typed as `typed` will spell a home prefix once
// inserted, for directory marks made before the completion is assembled.
pub(crate) fn home_spelling(
    session: &Session,
    typed: &str,
    choices: &[String],
    noquote: bool,
) -> crate::completion_spec::HomeSpelling {
    let source_prefix = home_source_prefix(session, typed, None, choices);
    let quote_variable = quotes_home(session, typed, source_prefix, noquote);
    let open = open_quote(typed).0;
    crate::completion_spec::HomeSpelling::from_insertion(
        open.or((quote_variable && open.is_none()).then_some('"')),
        open.is_some() && tilde_prefix(typed, choices).is_some(),
        source_prefix,
        noquote,
        crate::completion_spec::literal_home_prefix(typed),
    )
}

// The quote a typed word leaves open. Insertion keeps it around the choice.
fn open_quote(typed: &str) -> (Option<char>, Quoting) {
    let mut quoting = Quoting::default();
    if !typed.contains(['\'', '"']) {
        return (None, quoting);
    }
    for c in typed.chars() {
        quoting.consume(c);
    }
    let open = match quoting {
        Quoting::Single => Some('\''),
        Quoting::Double | Quoting::DoubleEscape => Some('"'),
        _ => None,
    };
    (open, quoting)
}

impl Context<'_> {
    fn space_allowed(&self, start: usize) -> bool {
        !(self.quoted_command || self.current == 0 && self.line[..start].ends_with('`'))
    }

    fn completion(
        &self,
        start: usize,
        common: Common,
        mut choices: Vec<String>,
        noquote: bool,
        append_space: bool,
        (source_prefix, quote_variable): (usize, bool),
    ) -> Completion {
        let append_space = append_space && self.space_allowed(start);
        let typed = &self.line[start..self.cursor];
        let (continued, mut quoting) = open_quote(typed);
        // Only user-entered quotes may remain open across a completion.
        let auto_quote = quote_variable && continued.is_none();
        let suffix = &self.line[self.cursor..];
        let existing_quote = continued
            .filter(|&q| suffix.starts_with(q))
            .map_or(0, char::len_utf8);
        // Readline closes an unfinished directory before a following argument.
        // A later unescaped closing quote keeps that blank inside the path.
        let separate_argument = continued.is_some()
            && suffix.starts_with([' ', '\t'])
            && !suffix.chars().any(|c| {
                quoting.consume(c);
                matches!(quoting, Quoting::Unquoted)
            });
        let literal_tilde = crate::completion_spec::literal_home_prefix(typed)
            || (common.local_names && !typed.starts_with('~'));
        let tilde = continued
            .and_then(|_| tilde_prefix(typed, &choices))
            .filter(|&n| common.text.starts_with(&typed[..n]));
        let continued = continued.or(auto_quote.then_some('"'));
        let quote_first = quote_variable || typed.starts_with(['\'', '"']);
        let quoting = ChoiceQuoting {
            event: self.event,
            literal_tilde,
            home: crate::completion_spec::HomeSpelling::from_insertion(
                continued,
                tilde.is_some(),
                source_prefix,
                noquote,
                literal_tilde,
            ),
            noquote,
            source_prefix: tilde.unwrap_or(source_prefix),
            auto_quote,
            continued,
            quote_first,
            close_quote: self.cursor == self.line.len(),
            separate_argument,
            existing_quote,
            existing_slash: suffix[existing_quote..].starts_with('/'),
        };
        let mut unmarked = MarkedRows::default();
        // A callback may offer alternatives unrelated to the current word.
        // With no common bytes, Readline preserves the user's original spelling.
        let (replacement, consumed) = if !common.unique && common.text.is_empty() {
            (typed.to_owned(), 0)
        } else {
            quoting.spell(
                &common.text,
                common.unique,
                append_space && common.unique,
                common.unique && common.unmark_dirs && common.text.ends_with('/'),
                common.literal_slash,
            )
        };
        if common.unmark_dirs {
            // Keep the directory bit for picker insertion after removing its display mark.
            for (i, name) in choices.iter_mut().enumerate() {
                if name.ends_with('/') {
                    name.pop();
                    unmarked.insert(i);
                }
            }
        }
        Completion {
            start,
            end: self.cursor
                + if !self.duplicate_suffix {
                    quoting.overlap(
                        typed,
                        suffix,
                        &replacement,
                        consumed,
                        common.unique
                            && matches!(
                                common.origins,
                                Origins::Uniform(Origin::Path)
                                    | Origins::SiblingPaths(Origin::Path, _)
                            ),
                    )
                } else {
                    consumed
                },
            replacement,
            ambiguous: !common.unique,
            remaining: common.remaining,
            deferred_files: Vec::new(),
            choices,
            origins: common.origins,
            nosort: false,
            display_parent: None,
            quoting,
            append_space,
            unmarked,
            literal_slashes: LiteralSlashes::Indices(MarkedRows::default()),
        }
    }
}

impl Completion {
    pub(crate) fn total(&self) -> Option<usize> {
        self.remaining
            .as_ref()
            .map_or(Some(self.choices.len()), |r| r.2)
    }

    pub(crate) fn expand_preview(&mut self, session: &Session, exact: &mut Option<usize>) {
        if let Some((source, prefix, count)) = self.remaining.take()
            && let Some((common, mut choices)) = {
                // Return temporary name and sort buffers to the OS on large scans.
                let _pages = crate::TransientPages::enter(count.is_some_and(|n| n >= 2048));
                source.matches(&prefix, session, Tab::List)
            }
        {
            // The full list usually starts with exactly the visible rows.
            // Keep its allocation and skip hashing every name in that case.
            if self.display_parent.is_none()
                && !common.unmark_dirs
                && choices.starts_with(&self.choices)
            {
                self.choices = choices;
            } else {
                // Preserve the displayed rows even if the directory changes while the
                // user reads them. The generator returns filesystem paths; restore a
                // typed variable prefix before comparing or passing them to the editor.
                // first_page can carry one extra exact basename outside the
                // sorted page. Promote it only for the unfiltered picker.
                let mut extra = None;
                if self.choices.len() == PREVIEW_ITEMS + 1 {
                    let word = self.choices.pop().unwrap();
                    let unmarked = self.unmarked.contains(PREVIEW_ITEMS);
                    if unmarked {
                        self.unmarked.0[PREVIEW_ITEMS / 64] &= !(1 << (PREVIEW_ITEMS % 64));
                    }
                    extra = Some((word, unmarked));
                }
                let mut relocated = PREVIEW_ITEMS;
                let displayed: foldhash::HashSet<_> =
                    self.choices.iter().map(String::as_str).collect();
                let parent = self.display_parent.as_ref().and_then(|(len, path)| {
                    path.to_str()
                        .map(|expanded| (&self.choices[0][..*len], expanded))
                });
                let mut next = self.choices.len();
                choices.retain_mut(|word| {
                    if let Some((display, expanded)) = parent {
                        if !word.starts_with(expanded) {
                            return false;
                        }
                        word.replace_range(..expanded.len(), display);
                    }
                    let unmarked = common.unmark_dirs && word.ends_with('/');
                    if unmarked {
                        word.pop();
                    }
                    if extra.as_ref().is_some_and(|(name, _)| name == word) {
                        relocated = next;
                        extra = None;
                    }
                    if displayed.contains(word.as_str()) {
                        return false;
                    }
                    if unmarked {
                        self.unmarked.insert(next);
                    }
                    next += 1;
                    true
                });
                self.choices.append(&mut choices);
                // Keep a vanished preview entry selectable like the other rows.
                if let Some((name, unmarked)) = extra {
                    relocated = self.choices.len();
                    if unmarked {
                        self.unmarked.insert(relocated);
                    }
                    self.choices.push(name);
                }
                if *exact == Some(PREVIEW_ITEMS) {
                    *exact = Some(relocated);
                }
            }
        }
        // Mixed callbacks can give a directory a word origin. Its appended slash
        // participates in suffix ranking. Settle those spellings before filtering.
        if !matches!(self.origins, Origins::Uniform(Origin::Path)) {
            for i in 0..self.deferred_files.len() {
                self.resolve_filename(i, session);
            }
        }
    }

    pub(crate) fn filename_pending(&self, index: usize) -> bool {
        self.deferred_files.get(index) == Some(&true)
    }

    pub(crate) fn resolve_filename(&mut self, index: usize, session: &Session) {
        if self
            .deferred_files
            .get_mut(index)
            .is_some_and(std::mem::take)
            && let LiteralSlashes::Indices(literal) = &mut self.literal_slashes
        {
            crate::completion_spec::mark_filename(
                session,
                &mut self.choices[index],
                self.quoting.home,
                index,
                &mut self.unmarked,
                literal,
            );
        }
    }

    pub fn select(
        &self,
        index: usize,
        line: &str,
        cursor: usize,
        session: &Session,
    ) -> (String, usize) {
        let unmarked = self.unmarked.contains(index);
        let word = &self.choices[index];
        let marked;
        let word = if self.variable_directory(word, session) {
            marked = format!("{word}/");
            &marked
        } else {
            word
        };
        let literal_slash = word.ends_with('/') && self.literal_slashes.contains(index);
        let (word, consumed) =
            self.quoting
                .spell(word, true, self.append_space, unmarked, literal_slash);
        let n = if session.bindings.duplicate_suffix {
            consumed
        } else {
            self.quoting.overlap(
                &line[self.start..cursor],
                &line[cursor..],
                &word,
                consumed,
                self.origin(index) == Origin::Path,
            )
        };
        (word, cursor + n)
    }
}

struct ChoiceQuoting {
    literal_tilde: bool,
    // How an accepted choice spells the home directory, for classification.
    pub(crate) home: crate::completion_spec::HomeSpelling,
    event: Option<char>,
    noquote: bool,
    source_prefix: usize,
    continued: Option<char>,
    auto_quote: bool,
    quote_first: bool,
    close_quote: bool,
    separate_argument: bool,
    existing_quote: usize,
    existing_slash: bool,
}

fn literal_completion_char(c: char) -> bool {
    c.is_alphanumeric() || "/._-+,%^]}@".contains(c) || !c.is_ascii() && !c.is_control()
}

impl ChoiceQuoting {
    fn overlap(
        &self,
        typed: &str,
        suffix: &str,
        word: &str,
        consumed: usize,
        filename: bool,
    ) -> usize {
        if consumed != 0 || suffix.is_empty() {
            return consumed;
        }
        // The common prefix may already have acquired our double quotes.
        // Compare the text they enclose, still requiring an exact suffix.
        let (typed, word) = if self.auto_quote {
            (dequote(typed), dequote(word))
        } else {
            (typed.into(), word.into())
        };
        // A partially typed stem can leave a complete extension at point.
        // Consume only that literal extension, never the next argument.
        if filename
            && let Some(added) = word.strip_prefix(typed.as_ref())
            && suffix.starts_with('.')
            && self.continued.is_none()
            && !self.noquote
        {
            let ext = suffix.split([' ', '\t', '\n']).next().unwrap_or_default();
            if ext.len() > 1
                && ext
                    .chars()
                    .all(|c| c.is_alphanumeric() || "._-".contains(c))
                && added.ends_with(ext)
                && self.event.is_none_or(|c| !ext.contains(c))
            {
                return ext.len();
            }
        }
        word.strip_prefix(typed.as_ref())
            // Outside the inserted quotes, blanks separate arguments and
            // shell operators or expansions belong to the remaining input.
            .filter(|added| {
                suffix.starts_with(*added)
                    && (!self.auto_quote
                        || added
                            .chars()
                            .all(|c| literal_completion_char(c) && self.event != Some(c)))
            })
            .map_or(0, str::len)
    }

    fn spell(
        &self,
        common: &str,
        unique: bool,
        append_space: bool,
        unmarked: bool,
        literal_slash: bool,
    ) -> (String, usize) {
        let directory = unmarked || unique && !literal_slash && common.ends_with('/');
        // Keep the suffix in its original quote context when inserting at point.
        if let Some(q) = self.continued {
            let prefix = self.source_prefix.min(common.len());
            let prefix = if common.is_char_boundary(prefix) {
                prefix
            } else {
                0
            };
            let (source, literal) = common.split_at(prefix);
            let mut replacement = String::new();
            if q == '\'' && source.starts_with('$') {
                // A single quote opened in the leaf must not quote the variable.
                replacement.push('"');
                replacement.push_str(source);
                replacement.push('"');
                replacement.push(q);
            } else if self.quote_first {
                replacement.push(q);
                replacement.push_str(source);
            } else {
                replacement.push_str(source);
                replacement.push(q);
            }
            let literal = if directory {
                literal.strip_suffix('/').unwrap_or(literal)
            } else {
                literal
            };
            for c in literal.chars() {
                if !self.noquote && q == '"' && self.event == Some(c) {
                    replacement.push_str("\"\\");
                    replacement.push(c);
                    replacement.push('"');
                } else if !self.noquote && q == '\'' && c == '\'' {
                    replacement.push_str("'\\''");
                } else {
                    if !self.noquote && q == '"' && matches!(c, '"' | '$' | '`' | '\\') {
                        replacement.push('\\');
                    }
                    replacement.push(c);
                }
            }
            // Readline closes a directory's quote only when it had to quote the name.
            let close = self.auto_quote
                || unique
                    && if directory {
                        !self.noquote
                            && (self.close_quote
                                || self.existing_quote != 0
                                || self.separate_argument)
                            && (self.quote_first
                                && (common.starts_with("/")
                                    || source.starts_with('$') && self.close_quote)
                                || literal
                                    .bytes()
                                    .any(|b| b" \t\n\\\"'@<>=;|&()#$`?*[!:{~".contains(&b)))
                    } else {
                        self.close_quote
                    };
            if close {
                replacement.push(q);
            }
            let consumed = if directory && close {
                self.existing_quote
            } else {
                0
            };
            if directory {
                if !unmarked && !self.existing_slash {
                    replacement.push('/');
                }
            } else if append_space {
                replacement.push(' ');
            }
            return (replacement, consumed);
        }
        // Re-quote the complete word. A unique file followed by Enter must remain
        // a single literal argument even when it contains shell metacharacters.
        let mut replacement = String::new();
        for (i, c) in common.char_indices() {
            if self.noquote || i < self.source_prefix {
                replacement.push(c);
                continue;
            }
            if c == '\n' {
                replacement.push_str("'\n'");
                continue;
            }
            let leading_tilde = i == 0 && c == '~' && common.contains('/') && !self.literal_tilde;
            let ordinary = literal_completion_char(c) && self.event != Some(c);
            if !leading_tilde && !ordinary {
                replacement.push('\\');
            }
            replacement.push(c);
        }
        if directory && (unmarked || self.existing_slash) && common.ends_with('/') {
            replacement.pop();
        } else if append_space && !directory {
            replacement.push(' ');
        }
        (replacement, 0)
    }
}

type CommandVisitor<'a> = dyn FnMut(&str, Option<(&Path, u8)>, bool) -> ControlFlow<()> + 'a;

fn visit_commands(
    prefix: &str,
    session: &Session,
    common_only: bool,
    preserve_duplicates: bool,
    scope: CommandSearch,
    visit: &mut CommandVisitor<'_>,
) -> ControlFlow<()> {
    let fold = session
        .bindings
        .ignore_case
        .then(|| session.character_locale());
    let scan_prefix = if fold.is_some() { "" } else { prefix };
    let matches = |name: &str| {
        name.starts_with(prefix)
            || fold
                .is_some_and(|locale| crate::pattern::folded_prefix(name, prefix, locale).is_some())
    };
    if !scope.operand {
        for name in session
            .aliases
            .names()
            .map(String::as_str)
            .filter(|n| matches(n))
            .chain(
                crate::completion_spec::KEYWORDS
                    .iter()
                    .copied()
                    .filter(|n| n.starts_with(prefix)),
            )
            .chain(
                session
                    .functions
                    .names(scan_prefix)
                    .map(String::as_str)
                    .filter(|n| matches(n)),
            )
        {
            visit(name, None, false)?;
        }
    }
    for &name in crate::execute::builtin_names()
        .iter()
        .filter(|n| matches(n) && !session.disabled_builtins.contains(**n))
    {
        visit(name, None, false)?;
    }
    if !scope.operand && !prefix.is_empty() && Path::new(prefix).is_dir() {
        visit(prefix, None, true)?;
    }
    let editing = crate::editor::preview::active();
    let mut entries = 0usize;
    let mut checked_fd = false;
    let ignored = crate::execute::IgnoredExecutables::new(session);
    let search = scope.path(session);
    if search.is_empty() && session.get("PATH").is_none() {
        return ControlFlow::Continue(());
    }
    use std::os::unix::ffi::OsStrExt;
    let mut seen = foldhash::HashSet::default();
    for (position, component) in search.as_bytes().split(|&b| b == b':').enumerate() {
        let path = Path::new(std::ffi::OsStr::from_bytes(if component.is_empty() {
            b"."
        } else {
            component
        }));
        if !preserve_duplicates && !seen.insert(path.as_os_str().as_bytes()) {
            continue;
        }
        let mut candidate = |raw: Option<&std::ffi::CStr>, kind| {
            if editing && entries.is_multiple_of(256) {
                crate::editor::preview::scan_input();
            }
            entries += 1;
            if let Some(raw) = raw
                && !matches!(raw.to_bytes(), b"." | b"..")
                && let Ok(name) = raw.to_str()
                && (fold.is_none() || matches(name))
                && (!ignored.active() || !ignored.contains(&path.join(name)))
            {
                return visit(name, Some((path, kind)), false);
            }
            ControlFlow::Continue(())
        };
        if position < command_cache::MAX_DIRECTORIES {
            command_cache::scan(
                path,
                scan_prefix.as_bytes(),
                &mut checked_fd,
                common_only,
                editing,
                &mut candidate,
            )?;
        } else {
            scan(path, scan_prefix.as_bytes(), &mut candidate)?;
        }
    }
    ControlFlow::Continue(())
}

fn executable(
    candidate: &mut crate::execute::Candidate,
    name: &str,
    entry: Option<(&Path, u8)>,
) -> bool {
    entry.is_none_or(|(path, kind)| {
        matches!(kind, libc::DT_REG | libc::DT_LNK | libc::DT_UNKNOWN)
            && candidate.join(path, name).is_some_and(|path| {
                #[cfg(target_os = "linux")]
                if kind == libc::DT_REG {
                    return unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 };
                }
                crate::execute::check_candidate(path).unwrap_or(false)
            })
    })
}

fn common_command(prefix: &str, session: &Session, scope: CommandSearch) -> Option<Common> {
    let mut common: Option<Common> = None;
    let mut candidate = crate::execute::Candidate::new();
    let mut directory_only = false;
    let _ = visit_commands(
        prefix,
        session,
        true,
        false,
        scope,
        &mut |name, entry, directory| {
            if let Some(known) = &mut common {
                if known.could_change(name) {
                    if executable(&mut candidate, name, entry) {
                        return if session.bindings.ignore_case {
                            known.narrow_folded(
                                name,
                                prefix,
                                session.character_locale(),
                                false,
                                None,
                            )
                        } else {
                            known.narrow(name, prefix)
                        };
                    }
                } else if directory_only
                    && !directory
                    && name == prefix
                    && executable(&mut candidate, name, entry)
                {
                    directory_only = false;
                }
            } else if executable(&mut candidate, name, entry) {
                directory_only = directory;
                common = Some(Common::new(name.to_owned()));
            }
            ControlFlow::Continue(())
        },
    );
    if let Some(value) = &mut common
        && value.unique
        && directory_only
    {
        value.text.push('/');
    }
    common
}

fn collect_name(raw: &std::ffi::CStr, prefix: &str, names: &mut Vec<String>) {
    if raw.to_bytes().starts_with(prefix.as_bytes())
        && let Ok(name) = raw.to_str()
    {
        names.push(name.to_owned());
    }
}

pub(crate) fn user_names(prefix: &str) -> Vec<String> {
    let mut names = Vec::new();
    // Consume each libc-owned entry before requesting the next one.
    unsafe {
        libc::setpwent();
        loop {
            let entry = libc::getpwent();
            if entry.is_null() {
                break;
            }
            collect_name(
                std::ffi::CStr::from_ptr((*entry).pw_name),
                prefix,
                &mut names,
            );
        }
        libc::endpwent();
    }
    names
}

pub(crate) fn group_names(prefix: &str) -> Vec<String> {
    let mut names = Vec::new();
    unsafe {
        libc::setgrent();
        while let Some(group) = libc::getgrent().as_ref() {
            collect_name(std::ffi::CStr::from_ptr(group.gr_name), prefix, &mut names);
        }
        libc::endgrent();
    }
    names
}

pub(crate) fn service_names(prefix: &str) -> Vec<String> {
    use std::os::unix::fs::MetadataExt;
    struct Previous {
        file: (u64, u64, i64, i64, u64),
        // Each service starts with a newline, including the first. Whitespace
        // cannot occur in a name in /etc/services.
        names: String,
        longest: usize,
    }
    impl Previous {
        fn matching(&self, prefix: &str) -> Vec<String> {
            if prefix.is_empty() {
                return self.names.lines().skip(1).map(str::to_owned).collect();
            }
            if prefix.len() > self.longest || prefix.contains('\n') {
                return Vec::new();
            }
            let needle = format!("\n{prefix}");
            memchr::memmem::find_iter(self.names.as_bytes(), needle.as_bytes())
                .map(|at| {
                    let name = &self.names[at + 1..];
                    name.split_once('\n')
                        .map_or(name, |(first, _)| first)
                        .to_owned()
                })
                .collect()
        }
    }
    thread_local! { static PREVIOUS: std::cell::RefCell<Option<Previous>> = const { std::cell::RefCell::new(None) }; }
    let path = "/etc/services";
    let Ok(metadata) = std::fs::metadata(path) else {
        return Vec::new();
    };
    let key = (
        metadata.dev(),
        metadata.ino(),
        metadata.ctime(),
        metadata.ctime_nsec(),
        metadata.len(),
    );
    PREVIOUS.with_borrow_mut(|last| {
        if let Some(entry) = last
            && entry.file == key
        {
            return entry.matching(prefix);
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return Vec::new();
        };
        let mut names = String::new();
        let mut longest = 0;
        for line in text.lines() {
            let mut fields = line
                .split('#')
                .next()
                .unwrap_or_default()
                .split_ascii_whitespace();
            if let (Some(primary), Some(_port)) = (fields.next(), fields.next()) {
                for name in std::iter::once(primary).chain(fields) {
                    longest = longest.max(name.len());
                    names.push('\n');
                    names.push_str(name);
                }
            }
        }
        let entry = last.insert(Previous {
            file: key,
            names,
            longest,
        });
        entry.matching(prefix)
    })
}

pub(crate) fn signal_names(prefix: &str) -> Vec<String> {
    static ALL: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let names = ALL.get_or_init(|| {
        let mut names: Vec<_> = crate::traps::signals()
            .map(|(name, n)| {
                if n == 0 {
                    name.into()
                } else {
                    format!("SIG{name}")
                }
            })
            .collect();
        names.extend(crate::traps::PSEUDO_SIGNALS.map(str::to_owned));
        names
    });
    names
        .iter()
        .filter(|n| n.starts_with(prefix))
        .cloned()
        .collect()
}

pub(crate) fn host_names(prefix: &str, session: &Session) -> Vec<String> {
    let path = session
        .get("HOSTFILE")
        .unwrap_or_else(|| "/etc/hosts".into());
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .flat_map(|line| {
            line.split('#')
                .next()
                .unwrap_or("")
                .split_whitespace()
                .skip(1)
        })
        .filter(|s| s.starts_with(prefix))
        .map(str::to_owned)
        .collect()
}

pub(crate) fn command_names(
    prefix: &str,
    session: &Session,
    preserve_duplicates: bool,
    scope: CommandSearch,
) -> (Vec<String>, bool) {
    let mut names = Vec::new();
    if prefix.contains('/') {
        if let Some(dir) = Directory::open(prefix, session) {
            let filter = FileFilter::Commands(crate::execute::IgnoredExecutables::new(session));
            dir.collect(&filter, false, true, &mut names);
        }
        return (names, false);
    }
    let mut candidate = crate::execute::Candidate::new();
    let mut exact_directory = false;
    let mut exact_command = false;
    let _ = visit_commands(
        prefix,
        session,
        false,
        preserve_duplicates,
        scope,
        &mut |name, entry, directory| {
            if executable(&mut candidate, name, entry) {
                exact_directory |= directory;
                exact_command |= !directory && name == prefix;
                names.push(name.to_owned());
            }
            ControlFlow::Continue(())
        },
    );
    (names, exact_directory && !exact_command)
}

// Prefer a transposition over a single inserted, deleted or substituted scalar.
fn spelling_distance(a: &str, b: &str) -> Option<u8> {
    let mut a = a.chars();
    let mut b = b.chars();
    loop {
        let x = a.next();
        let y = b.next();
        if x == y {
            if x.is_none() {
                return Some(0);
            }
            continue;
        }
        let ar = a.as_str();
        let br = b.as_str();
        if x.is_some() && y.is_some() && a.next() == y && b.next() == x && a.as_str() == b.as_str()
        {
            return Some(1);
        }
        let initial = |ch: Option<char>, tail: &str, text: &str| {
            ch.and_then(|c| text.strip_prefix(c))
                .is_some_and(|s| s == tail)
        };
        return (ar == br || initial(x, ar, br) || initial(y, br, ar)).then_some(2);
    }
}

pub(crate) fn corrected_directory(input: &Path) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    let mut changed = false;
    for part in input.components() {
        let std::path::Component::Normal(word) = part else {
            path.push(part);
            continue;
        };
        if path.join(word).is_dir() {
            path.push(word);
            continue;
        }
        let word = word.to_str()?;
        let parent = if path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &path
        };
        let mut best = None;
        let mut visited = 0usize;
        let editing = crate::editor::preview::active();
        let _ = scan(parent, &[], &mut |raw, kind| {
            if editing && visited.is_multiple_of(256) {
                crate::editor::preview::scan_input();
            }
            visited += 1;
            if !matches!(kind, libc::DT_DIR | libc::DT_LNK | libc::DT_UNKNOWN) {
                return ControlFlow::Continue(());
            }
            let Some(bytes) = raw.map(|n| n.to_bytes()) else {
                return ControlFlow::Continue(());
            };
            if bytes.len().abs_diff(word.len()) <= 4
                && let Ok(name) = std::str::from_utf8(bytes)
                && !matches!(name, "." | "..")
                && let Some(rank) = spelling_distance(name, word)
                && best
                    .as_ref()
                    .is_none_or(|(old, s): &(u8, String)| (rank, name) < (*old, s.as_str()))
                && (kind == libc::DT_DIR || parent.join(name).is_dir())
            {
                best = Some((rank, name.to_owned()));
            }
            ControlFlow::Continue(())
        });
        path.push(best?.1);
        changed = true;
    }
    changed.then_some(path)
}

struct Directory<'a> {
    dir: std::borrow::Cow<'a, str>,
    base: &'a str,
    path: PathBuf,
    fold: Option<crate::session::CharacterLocale>,
    map_case: bool,
    show_hidden: bool,
}

enum FileFilter {
    Any,
    Directories,
    Commands(crate::execute::IgnoredExecutables),
}

impl FileFilter {
    fn files(directories_only: bool) -> Self {
        if directories_only {
            Self::Directories
        } else {
            Self::Any
        }
    }

    fn accepts(
        &self,
        dir: &Directory<'_>,
        name: &str,
        kind: u8,
        is_dir: bool,
        candidate: &mut crate::execute::Candidate,
    ) -> bool {
        match self {
            Self::Any => true,
            Self::Directories => is_dir,
            Self::Commands(ignore) => {
                is_dir
                    || ((!ignore.active() || !ignore.contains(&dir.path.join(name)))
                        && executable(candidate, name, Some((&dir.path, kind))))
            }
        }
    }
}

impl<'a> Directory<'a> {
    fn open(prefix: &'a str, session: &Session) -> Option<Self> {
        let (dir, base) = prefix
            .rfind('/')
            .map_or(("", prefix), |i| prefix.split_at(i + 1));
        let path = match dir.strip_prefix("~/") {
            _ if session.completions.literal_home() && !dir.is_empty() => Path::new(dir).to_owned(),
            Some(rest) => session.tilde_path(rest)?,
            None if session.completions.in_callback()
                && let Some(path) = variable_path(dir, session) =>
            {
                path
            }
            None if dir.starts_with('~') => crate::completion_spec::tilde_word_path(session, dir)?,
            None => Path::new(if dir.is_empty() { "." } else { dir }).to_owned(),
        };
        let (dir, path) = if session.shopt.dirspell
            && !dir.is_empty()
            && !path.is_dir()
            && let Some(corrected) = corrected_directory(&path)
        {
            let corrected = if session.shopt.direxpand {
                std::path::absolute(corrected).ok()?
            } else {
                corrected
            };
            (
                format!("{}/", corrected.to_str()?.trim_end_matches('/')).into(),
                corrected,
            )
        } else {
            (dir.into(), path)
        };
        Some(Self {
            dir,
            base,
            path,
            fold: session
                .bindings
                .ignore_case
                .then(|| session.character_locale()),
            map_case: session.bindings.map_case,
            show_hidden: !session.bindings.hide_dotfiles,
        })
    }

    fn visit(&self, dot_entries: bool, mut visitor: impl FnMut(&str, u8) -> ControlFlow<()>) {
        let mut entries = 0usize;
        let editing = crate::editor::preview::active();
        let prefix = if self.fold.is_some() {
            &[][..]
        } else {
            self.base.as_bytes()
        };
        let ascii_map = self.map_case
            && self.base.is_ascii()
            && self
                .fold
                .is_some_and(|locale| !matches!(locale, crate::session::CharacterLocale::Turkic));
        let base = self.base.as_bytes();
        let _ = scan(&self.path, prefix, &mut |raw, kind| {
            if editing && entries.is_multiple_of(256) {
                crate::editor::preview::scan_input();
            }
            entries += 1;
            let Some(raw) = raw else {
                return ControlFlow::Continue(());
            };
            let bytes = raw.to_bytes();
            // A folded scan cannot use the bytewise directory prefix filter.
            // Reject ASCII mismatches before decoding the rest of the filename.
            let mut matched = false;
            if ascii_map {
                let head = &bytes[..bytes.len().min(base.len())];
                if head.is_ascii() {
                    if head.len() != base.len()
                        || !base.iter().zip(head).all(|(&a, &b)| {
                            a.eq_ignore_ascii_case(&b)
                                || matches!((a, b), (b'-', b'_') | (b'_', b'-'))
                        })
                    {
                        return ControlFlow::Continue(());
                    }
                    matched = true;
                }
            }
            if (dot_entries && self.base.starts_with('.') || !matches!(bytes, b"." | b".."))
                && (!bytes.starts_with(b".")
                    || self.base.starts_with('.')
                    || self.show_hidden && self.base.is_empty())
                && let Ok(name) = raw.to_str()
                && (matched
                    || self.fold.is_none_or(|locale| {
                        if !self.map_case {
                            return crate::pattern::folded_prefix(name, self.base, locale)
                                .is_some();
                        }
                        let mut chars = name.chars();
                        self.base.chars().all(|c| {
                            chars.next().is_some_and(|d| {
                                crate::pattern::same_letter(c, d, locale)
                                    || matches!((c, d), ('-', '_') | ('_', '-'))
                            })
                        })
                    }))
            {
                return visitor(name, kind);
            }
            ControlFlow::Continue(())
        });
    }

    fn visit_filtered(
        &self,
        filter: &FileFilter,
        mark_directories: bool,
        dot_entries: bool,
        mut visit: impl FnMut(&str, u8, bool),
    ) {
        let mut candidate = crate::execute::Candidate::new();
        self.visit(dot_entries, |name, kind| {
            let is_dir = (mark_directories || !matches!(filter, FileFilter::Any))
                && self.is_directory(name, kind);
            if filter.accepts(self, name, kind, is_dir, &mut candidate) {
                visit(name, kind, is_dir);
            }
            ControlFlow::Continue(())
        });
    }

    fn collect(
        &self,
        filter: &FileFilter,
        mark_directories: bool,
        dot_entries: bool,
        choices: &mut Vec<String>,
    ) {
        self.visit_filtered(filter, mark_directories, dot_entries, |name, _, is_dir| {
            let mut path = String::with_capacity(self.dir.len() + name.len() + 1);
            path.push_str(&self.dir);
            path.push_str(name);
            if mark_directories && is_dir {
                path.push('/');
            }
            choices.push(path);
        });
    }

    // Keep the first rows in display order without sorting the directory.
    // With a collating locale the rows are whole paths in that order.
    fn first_page(
        &self,
        filter: &FileFilter,
        source: Source,
        prefix: &str,
        locale: Option<&crate::pattern::PatternLocale>,
    ) -> Option<(Common, Vec<String>)> {
        let guard = locale.and_then(|locale| locale.enter());
        let fast = guard
            .is_some()
            .then(crate::pattern::thread_collation)
            .flatten();
        let collate = guard.is_some();
        let include_parent = collate && fast.is_none();
        let mut page = Vec::<String>::with_capacity(PREVIEW_ITEMS + 1);
        let mut common = None::<Common>;
        let mut shortest = usize::MAX;
        let mut shortest_dir = false;
        let mut total = 0;
        let mut word = String::new();
        self.visit_filtered(filter, false, true, |name, kind, is_dir| {
            total += 1;
            if name.len() < shortest {
                shortest = name.len();
                shortest_dir =
                    is_dir || matches!(filter, FileFilter::Any) && self.is_directory(name, kind);
            }
            if let Some(prefix) = &mut common {
                if prefix.unique || !name.starts_with(&prefix.text) {
                    let _ = prefix.narrow(name, self.base);
                }
            } else {
                common = Some(Common::new(name.to_owned()));
            }
            if collate {
                // Collation compares the spelling Tab lists, parent and slash included.
                if matches!(filter, FileFilter::Any)
                    && matches!(kind, libc::DT_LNK | libc::DT_UNKNOWN)
                    && page.len() == PREVIEW_ITEMS
                    && outside_page(&page[PREVIEW_ITEMS - 1], name, fast.as_deref())
                {
                    return;
                }
                word.clear();
                if include_parent {
                    word.push_str(&self.dir);
                }
                word.push_str(name);
                if is_dir || matches!(filter, FileFilter::Any) && self.is_directory(name, kind) {
                    word.push('/');
                }
                let collated = |page: &mut [String], word: &mut String, i: usize| {
                    crate::pattern::collated_order(&mut page[i], word, fast.as_deref())
                };
                // Like the byte-order page, a name after the last row is not kept.
                if page.len() == PREVIEW_ITEMS
                    && !collated(&mut page, &mut word, PREVIEW_ITEMS - 1).is_gt()
                {
                    return;
                }
                let (mut low, mut high) = (0, page.len());
                while low < high {
                    let mid = (low + high) / 2;
                    if collated(&mut page, &mut word, mid).is_lt() {
                        low = mid + 1;
                    } else {
                        high = mid;
                    }
                }
                if page.len() == PREVIEW_ITEMS {
                    // Reuse the dropped row's buffer for the next name.
                    let mut last = page.pop().unwrap_or_default();
                    std::mem::swap(&mut last, &mut word);
                    page.insert(low, last);
                } else {
                    page.insert(low, std::mem::take(&mut word));
                }
                return;
            }
            if page.len() == PREVIEW_ITEMS && name >= page[PREVIEW_ITEMS - 1].as_str() {
                return;
            }
            let mut word = name.to_owned();
            if is_dir || matches!(filter, FileFilter::Any) && self.is_directory(name, kind) {
                word.push('/');
            }
            let at = page.partition_point(|other| other < &word);
            page.insert(at, word);
            page.truncate(PREVIEW_ITEMS);
        });
        drop(guard);
        let mut common = common?;
        if total > PREVIEW_ITEMS {
            common.remaining = Some((source, prefix.to_owned(), Some(total)));
        }
        let parent = if include_parent { &self.dir[..] } else { "" };
        if common.unique {
            common.text.clone_from(&page[0]);
            common.text.drain(..parent.len());
        } else if shortest == common.text.len()
            && !page
                .iter()
                .any(|word| word[parent.len()..].trim_end_matches('/') == common.text)
        {
            // The exact basename must exist. In byte order only a directory's
            // slash can place it after multiple longer names ("a!" before "a/");
            // a collating locale can also move a file there (Hungarian "dz").
            let slash = if shortest_dir { "/" } else { "" };
            page.push(format!("{parent}{}{slash}", common.text));
        }
        common.text.insert_str(0, &self.dir);
        if !include_parent {
            for name in &mut page {
                name.insert_str(0, &self.dir);
            }
        }
        Some((common, page))
    }

    fn is_directory(&self, name: &str, kind: u8) -> bool {
        kind == libc::DT_DIR
            || matches!(kind, libc::DT_LNK | libc::DT_UNKNOWN) && self.path.join(name).is_dir()
    }
}

// A primary weight difference before either end survives appending '/'.
// Prefixes, ties and contractions must still follow the link.
fn outside_page(limit: &str, name: &str, fast: Option<&crate::pattern::FastCollation>) -> bool {
    fast.and_then(|table| table.primary_difference(limit.as_bytes(), name.as_bytes()))
        .is_some_and(|o| o.is_lt())
}

fn alternatives(names: Vec<String>, prefix: &str) -> Option<(Common, Vec<String>)> {
    let mut common = Common::from_names(names.iter().map(String::as_str), "")?;
    if !common.unique && !common.text.starts_with(prefix) {
        common.text = prefix.to_owned();
    }
    Some((common, names))
}

fn ignored_suffix(dir: &str, name: &str, suffix: &str) -> bool {
    !suffix.is_empty()
        && (name.ends_with(suffix)
            || suffix
                .strip_suffix(name)
                .is_some_and(|rest| dir.ends_with(rest)))
}

fn filter_ignored(choices: &mut Vec<String>, suffixes: Option<&str>, force: bool) {
    if let Some(suffixes) = suffixes {
        let acceptable = |path: &String| {
            !suffixes
                .split(':')
                .any(|suffix| ignored_suffix("", path.trim_end_matches('/'), suffix))
        };
        if force || choices.iter().any(acceptable) {
            choices.retain(acceptable);
        }
    }
}

fn abbreviated(
    prefix: &str,
    dirs: bool,
    command_path: bool,
    session: &Session,
) -> Option<(Common, Vec<String>)> {
    let (base, rest) = if let Some(rest) = prefix.strip_prefix("~/") {
        ("~/", rest)
    } else if let Some(rest) = prefix.strip_prefix('/') {
        ("/", rest)
    } else {
        ("", prefix)
    };
    let (parents, leaf) = rest.rsplit_once('/')?;
    let mut paths = vec![base.to_owned()];
    let mut expanded = false;
    for part in parents.split('/').filter(|s| !s.is_empty()) {
        let mut next = Vec::new();
        for mut path in paths {
            path.push_str(part);
            let directory = Directory::open(&path, session)?;
            if directory.path.join(part).is_dir() {
                path.push('/');
                next.push(path);
            } else if !matches!(part, "." | "..") {
                expanded = true;
                directory.visit(false, |name, kind| {
                    if directory.is_directory(name, kind) {
                        next.push(format!("{}{name}/", directory.dir));
                    }
                    if next.len() > 128 {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    }
                });
            }
            if next.len() > 128 {
                return None;
            }
        }
        if next.is_empty() {
            return None;
        }
        paths = next;
    }
    if !expanded {
        return None;
    }
    for path in &mut paths {
        path.push_str(leaf);
    }
    let branches: Vec<_> = paths
        .iter()
        .filter_map(|p| Directory::open(p, session))
        .collect();
    let mut matches = if command_path {
        let filter = FileFilter::Commands(crate::execute::IgnoredExecutables::new(session));
        let mut choices = Vec::new();
        for branch in &branches {
            branch.collect(&filter, true, false, &mut choices);
        }
        choices
    } else {
        branch_matches(&branches, dirs)
    };
    if !dirs && !command_path {
        filter_ignored(
            &mut matches,
            session.get("FIGNORE").as_deref(),
            session.shopt.force_fignore,
        );
    }
    let matches = crate::pattern::sorted_unique(matches);
    let (mut common, matches) = alternatives(matches, prefix)?;
    common.origins = Origins::Uniform(if dirs {
        Origin::Directory
    } else if command_path {
        Origin::Command
    } else {
        Origin::Path
    });
    common.unmark_dirs = session.bindings.unmarked_dirs;
    Some((common, matches))
}

// Only independent, sufficiently large directories share workers. The editor
// retains the interpreter and the tty; workers finish before Tab can run code.
fn branch_matches(branches: &[Directory<'_>], dirs: bool) -> Vec<String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::{thread, time::Duration};
    let large = branches.len() >= 4
        && branches
            .iter()
            .map(|d| fs::metadata(&d.path).map_or(0, |m| m.len()))
            .sum::<u64>()
            >= 128 * 1024;
    let workers = if large {
        thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(4)
            .min(branches.len())
    } else {
        1
    };
    if workers == 1 {
        let mut choices = Vec::new();
        for d in branches {
            d.collect(&FileFilter::files(dirs), true, false, &mut choices);
        }
        return choices;
    }
    let next = AtomicUsize::new(0);
    let scan = || {
        let mut choices = Vec::new();
        while let Some(d) = branches.get(next.fetch_add(1, Ordering::Relaxed)) {
            d.collect(&FileFilter::files(dirs), true, false, &mut choices);
        }
        choices
    };
    let done = crate::thread_completion::Completion::default();
    thread::scope(|scope| {
        let mut threads = Vec::with_capacity(workers - 1);
        for _ in 1..workers {
            let Ok(worker) = thread::Builder::new().spawn_scoped(scope, || {
                let _finished = done.on_drop();
                scan()
            }) else {
                break;
            };
            threads.push(worker);
        }
        let mut matches = scan();
        while !done.wait(threads.len(), Duration::from_millis(1)) {
            crate::editor::preview::poll_typeahead();
        }
        for worker in threads {
            matches.extend(worker.join().unwrap());
        }
        matches
    })
}

// Common-prefix comparisons only help when every match is ignored. Bound
// speculative work on long names until the directory has answered that question.
const SPECULATIVE_PREFIX_BYTES: usize = 32;

fn common_file(
    directory: &Directory<'_>,
    filter: &FileFilter,
    ignored: &[&str],
    force: bool,
) -> Option<Common> {
    let mut preferred = None;
    let mut fallback = None;
    let mut fallback_complete = false;
    let mut deferred_fallback = false;
    let mut candidate = crate::execute::Candidate::new();
    let mut marked = String::new();
    directory.visit(true, |name, kind| {
        // Accumulate ignored matches while the prefix is cheap to compare.
        // Once a preferred match appears it alone determines the result.
        let skip = ignored
            .iter()
            .any(|suffix| ignored_suffix(&directory.dir, name, suffix));
        let slot: &mut Option<(Common, u8)> = if skip {
            if force || preferred.is_some() || fallback_complete {
                return ControlFlow::Continue(());
            }
            &mut fallback
        } else {
            &mut preferred
        };
        // A byte-identical prefix of a nonunique match cannot shorten it or
        // change its preferred spelling, even with case folding or map-case.
        if let Some((known, _)) = slot.as_ref()
            && (directory.fold.is_none() || !known.unique)
            && !known.could_change(name)
        {
            return ControlFlow::Continue(());
        }
        let is_dir = (directory.fold.is_some() || !matches!(filter, FileFilter::Any))
            && directory.is_directory(name, kind);
        if !filter.accepts(directory, name, kind, is_dir, &mut candidate) {
            return ControlFlow::Continue(());
        }
        // A folded common prefix can span distinct names, including their final slash.
        let name = if directory.fold.is_some() && is_dir {
            marked.clear();
            marked.push_str(name);
            marked.push('/');
            marked.as_str()
        } else {
            name
        };
        if let Some((known, _)) = slot {
            let narrowed = if let Some(locale) = directory.fold {
                known.narrow_folded(
                    name,
                    directory.base,
                    locale,
                    directory.map_case,
                    skip.then_some(&mut deferred_fallback),
                )
            } else {
                known.narrow(name, directory.base)
            };
            if !skip {
                return narrowed;
            }
            fallback_complete = narrowed.is_break();
            if !fallback_complete
                && known.text.len().saturating_sub(directory.base.len()) > SPECULATIVE_PREFIX_BYTES
            {
                fallback_complete = true;
                deferred_fallback = true;
            }
        } else {
            *slot = Some((Common::new(name.to_owned()), kind));
        }
        ControlFlow::Continue(())
    });
    if preferred.is_none() && deferred_fallback {
        return common_file(directory, filter, &[], true);
    }
    let (mut common, first_kind) = preferred.or(fallback)?;
    if common.unique && directory.fold.is_none() && directory.is_directory(&common.text, first_kind)
    {
        common.text.push('/');
    }
    common.text.insert_str(0, &directory.dir);
    Some(common)
}

pub fn file_names(
    prefix: &str,
    directories_only: bool,
    mark_directories: bool,
    session: &Session,
) -> Vec<String> {
    let mut choices = generated_files(prefix, directories_only, mark_directories, false, session);
    choices = crate::pattern::sorted_names(choices);
    choices.dedup();
    choices
}

pub(crate) fn generated_files(
    prefix: &str,
    directories_only: bool,
    mark_directories: bool,
    dot_entries: bool,
    session: &Session,
) -> Vec<String> {
    let Some(directory) = Directory::open(prefix, session) else {
        return Vec::new();
    };
    let mut choices = Vec::new();
    directory.collect(
        &FileFilter::files(directories_only),
        mark_directories,
        dot_entries,
        &mut choices,
    );
    choices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_survive_reverse_and_sparse_selection() {
        let mut rows = MarkedRows::default();
        assert!(rows.is_empty());
        for i in [127, 64, 63, 0, 127, 4096] {
            rows.insert(i);
        }
        for i in 0..4200 {
            assert_eq!(rows.contains(i), matches!(i, 0 | 63 | 64 | 127 | 4096));
        }
    }

    #[test]
    fn pathname_prefix_removes_only_active_line_continuations() {
        for (raw, expected) in [
            ("one\\\ntwo", "onetwo"),
            ("\"one\\\ntwo", "onetwo"),
            ("'one\\\ntwo", "one\\\ntwo"),
            ("\"one\\\\\ntwo", "one\\\ntwo"),
            ("\"one\\\\\\\ntwo", "one\\two"),
        ] {
            // At end of line the full scanner supplies the prefix. In the
            // middle of a word the editor dequotes the prefix up to point.
            let line = format!("cmd {raw}");
            let context = Context::scan(&line, line.len()).unwrap();
            assert_eq!(context.words[context.current], expected);
            assert_eq!(dequote(raw), expected);
            let callback = context.programmable(default_word_breaks(true), true);
            assert_eq!(callback.words[callback.current], raw);
        }
    }

    #[test]
    fn completion_scanners_share_quoted_word_boundaries() {
        let line = r#"ignore; cmd '' 'x|y' "a\" b" one\ two p\:q end"#;
        let context = Context::scan(line, line.len()).unwrap();
        assert_eq!(
            context.words,
            ["cmd", "", "x|y", "a\" b", "one two", "p:q", "end"]
        );
        let callback = context.programmable(default_word_breaks(true), true);
        assert_eq!(
            callback.words,
            [
                "cmd",
                "''",
                "'x|y'",
                r#""a\" b""#,
                r"one\ two",
                r"p\:q",
                "end"
            ]
        );
        assert_eq!(
            (context.current, context.start),
            (callback.current, callback.start)
        );
        assert_eq!(&line[callback.start..], "end");
    }

    #[test]
    fn common_prefix_respects_utf8_and_duplicate_names() {
        let same = Common::from_names(["雪", "雪"].into_iter(), "").unwrap();
        assert!(same.unique);
        let split = Common::from_names(["x雪", "x雲"].into_iter(), "").unwrap();
        assert!(!split.unique);
        assert_eq!(split.text, "x");
    }
}
