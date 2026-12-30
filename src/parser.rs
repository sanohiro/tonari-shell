mod ast;
use ast::SourceUnit;
pub use ast::*;
mod history;
pub(crate) use history::{
    history_command, history_designator_spans, last_history_argument, recall_tokens, suggestion_end,
};
mod aliases;
pub(crate) use aliases::{SubstitutionBody, clear_alias_caches, forget_alias_table};
mod array;
pub(crate) mod pretty;
mod test_expr;
use crate::pattern::Matcher;
use crate::test_expression::Expr;
pub(crate) use array::quoted_initializer;
pub use array::{ArrayItems, Assignment, Subscript};
pub(crate) use test_expr::unary_test_operator;
mod ansi;
pub(crate) use ansi::decode as ansi_string;
pub(crate) mod completion_words;
mod here_doc;
pub(crate) use lexer::{
    arithmetic_segments, arithmetic_word, associative_pair_word, initializer_index_word,
    subscript_word,
};
mod lexer;
mod modifier;
mod wrapper;
pub use crate::word::{Word, is_identifier};
pub(crate) use wrapper::{FunctionBody, opens_function};

pub(crate) fn is_function_name(name: &str) -> bool {
    !name.is_empty()
        && !name.bytes().any(|b| {
            matches!(
                b,
                0 | b' '
                    | b'\t'
                    | b'\n'
                    | b'$'
                    | b'\''
                    | b'"'
                    | b'\\'
                    | b'\x60'
                    | b'('
                    | b')'
                    | b'<'
                    | b'>'
                    | b';'
                    | b'|'
                    | b'&'
            )
        })
}
pub(crate) use aliases::BackquoteAliases;
pub(crate) use here_doc::{
    CONFIRMED_COMPACT, DraftHereDoc, HereDocHint, ReadWarnings, SHARED_INPUT, expansion_string,
};
pub(crate) use lexer::tilde_prefix;
use lexer::{LexWord, Token, lex};
pub(crate) use modifier::index_end;
use std::rc::Rc;

// Nested prompt readers receive decoded escapes as literal word segments.
// Record their byte positions so an alias or another source read cannot inherit them.
thread_local! {
    static PROMPT_READING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PROMPT_ESCAPES: std::cell::RefCell<Vec<PromptEscape>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn prompt_literal(chars: &mut std::str::Chars, word: &mut crate::word::WordBuilder) -> bool {
    PROMPT_ESCAPES.with_borrow(|entries| {
        let rest = chars.as_str();
        let Some(entry) = PromptEscape::at(entries, rest.as_ptr().addr()) else {
            return false;
        };
        let Some(tail) = rest.get(entry.length..) else {
            return false;
        };
        word.literal(&entry.value);
        *chars = tail.chars();
        true
    })
}

#[derive(Debug, Clone)]
struct PromptEscape {
    position: usize,
    length: usize,
    value: String,
}

impl PromptEscape {
    fn at(entries: &[Self], address: usize) -> Option<&Self> {
        let i = entries
            .binary_search_by_key(&address, |entry| entry.position)
            .ok()?;
        Some(&entries[i])
    }
}

pub(crate) struct PromptScope(Vec<PromptEscape>);
impl PromptScope {
    fn enter(source: &str, mut entries: Vec<PromptEscape>) -> Self {
        // Both readers append offsets in source order. Adding the same base
        // preserves their ordering once the prepared input has its final address.
        let base = source.as_ptr().addr();
        for entry in &mut entries {
            entry.position += base;
        }
        Self(PROMPT_ESCAPES.replace(entries))
    }
}
impl Drop for PromptScope {
    fn drop(&mut self) {
        PROMPT_ESCAPES.replace(std::mem::take(&mut self.0));
    }
}

// Keep text supplied by prompt escapes (including the working directory) in
// literal word segments. It must never be parsed as shell code.
pub(crate) fn prompt_word(
    source: &str,
    expand: bool,
    posix: bool,
    mut escape: impl FnMut(char, &mut std::str::Chars, &mut String),
) -> Result<Word, Error> {
    let _prompt = crate::ScopedCell::enter(&PROMPT_READING, true);
    let mut entries = Vec::new();
    let mut raw_backslashes = Vec::new();
    let mut prepared = String::new();
    let preprocess = expand
        && source.contains('\\')
        && (source.contains("$(") || source.contains("${") || source.contains('`'));
    let source = if preprocess {
        // Prompt escapes precede shell expansion. A doubled slash becomes
        // syntax for the nested shell reader; directory/time strings remain
        // literal segments tied to their positions in this prepared input.
        let mut rest = source;
        while let Some((ordinary, escape_source)) = rest.split_once('\\') {
            prepared.push_str(ordinary);
            prepared.push('\\');
            let mut tail = escape_source.chars();
            let Some(code) = tail.next() else {
                rest = "";
                break;
            };
            if code == '\\' {
                raw_backslashes.push(prepared.len() - 1);
            } else {
                let mut value = String::new();
                escape(code, &mut tail, &mut value);
                let size = escape_source.len() - tail.as_str().len();
                if value.strip_prefix('\\') != Some(&escape_source[..size]) {
                    entries.push(PromptEscape {
                        position: prepared.len(),
                        length: size,
                        value,
                    });
                }
                prepared.push_str(&escape_source[..size]);
            }
            rest = tail.as_str();
        }
        prepared.push_str(rest);
        prepared.as_str()
    } else {
        source
    };
    let _escapes = preprocess.then(|| PromptScope::enter(source, entries));
    let mut builder = crate::word::WordBuilder::default();
    let mut chars = source.chars();
    let mut escaped = String::new();
    let mut backslash = false;
    while let Some(c) = chars.next() {
        if backslash && c != '\\' {
            backslash = false;
            if matches!(c, '$' | '\x60' | '"') {
                builder.push(c);
                continue;
            }
            builder.push('\\');
        }
        match c {
            '!' if posix => {
                if chars.as_str().starts_with('!') {
                    chars.next();
                    builder.push('!');
                } else {
                    escaped.clear();
                    escape('!', &mut chars, &mut escaped);
                    builder.literal(&escaped);
                }
            }
            '$' if expand => lexer::dollar(&mut chars, &mut builder, true)?,
            '\x60' if expand => lexer::backquote(&mut chars, &mut builder, true)?,
            '\\' if preprocess
                && raw_backslashes
                    .binary_search(&(source.len() - chars.as_str().len() - 1))
                    .is_ok() =>
            {
                if backslash {
                    builder.push('\\');
                }
                backslash = !backslash;
            }
            '\\' => {
                if preprocess {
                    if backslash {
                        builder.push('\\');
                        backslash = false;
                    }
                    if prompt_literal(&mut chars, &mut builder) {
                        continue;
                    }
                }
                let Some(code) = chars.next() else {
                    builder.push('\\');
                    break;
                };
                if expand && code == '\\' {
                    if backslash {
                        builder.push('\\');
                    }
                    backslash = !backslash;
                } else {
                    if backslash {
                        builder.push('\\');
                        backslash = false;
                    }
                    escaped.clear();
                    escape(code, &mut chars, &mut escaped);
                    builder.literal(&escaped);
                }
            }
            c => builder.push(c),
        }
    }
    if backslash {
        builder.push('\\');
    }
    Ok(builder.finish())
}

#[derive(Copy, Clone, Debug)]
pub enum Incomplete {
    Message(&'static str),
    SingleQuote,
    DoubleQuote,
    AnsiQuote,
    CasePattern,
    // Terminator and remaining syntax depth available to a body fragment.
    CompoundEnd(&'static str, usize),
    Subshell,
}

#[derive(Debug)]
pub enum Error {
    Incomplete(Incomplete),
    NulByte,
    ArithmeticClose,
    HereDoc(HereDocHint),
    Invalid(&'static str),
    Syntax {
        message: &'static str,
        line: usize,
        near: Option<String>,
    },
    ArrayToken(u8),
}

impl Error {
    fn incomplete_message(message: &'static str) -> Self {
        Self::Incomplete(Incomplete::Message(message))
    }

    pub(crate) fn unfinished_function() -> Self {
        Self::Incomplete(Incomplete::Message("unfinished function definition"))
    }

    pub(crate) fn pending_quote(&self) -> Option<char> {
        match self {
            Self::Incomplete(Incomplete::SingleQuote) => Some('\''),
            Self::Incomplete(Incomplete::AnsiQuote) => Some('$'),
            Self::Incomplete(Incomplete::DoubleQuote) => Some('"'),
            _ => None,
        }
    }

    pub fn incomplete(&self) -> bool {
        matches!(self, Self::Incomplete(_) | Self::HereDoc(_))
    }

    pub fn message(&self) -> &'static str {
        match self {
            Self::Incomplete(Incomplete::Message(s))
            | Self::Invalid(s)
            | Self::Syntax { message: s, .. } => s,
            Self::Incomplete(Incomplete::SingleQuote) => "unterminated single quote",
            Self::Incomplete(Incomplete::DoubleQuote) => "unterminated double quote",
            Self::Incomplete(Incomplete::AnsiQuote) => "unterminated dollar-single-quoted string",
            Self::Incomplete(Incomplete::CasePattern) => "expected ')' after case pattern",
            Self::Incomplete(Incomplete::CompoundEnd(..)) => "unfinished compound command",
            Self::Incomplete(Incomplete::Subshell) => "unfinished subshell",
            Self::NulByte => "NUL in command text",
            Self::ArithmeticClose => "invalid closing parenthesis in arithmetic expression",
            Self::HereDoc(_) => "unterminated here-document",
            Self::ArrayToken(_) => "unexpected token in array assignment",
        }
    }
}

// Lexing nested syntax and resolving a stored word share the current native
// stack, including in a forked substitution child.
pub(crate) fn check_expansion_stack() -> Result<(), Error> {
    if crate::stack_budget_exceeded() {
        Err(Error::Invalid("shell expansion nesting limit exceeded"))
    } else {
        Ok(())
    }
}

pub(crate) fn reserved(word: &str) -> bool {
    reserved_spelling(word).is_some()
}

fn reserved_spelling(word: &str) -> Option<&'static str> {
    macro_rules! keywords {
        ($($key:literal),+) => { match word { $($key => Some($key),)+ _ => None } };
    }
    keywords!(
        "if", "then", "else", "elif", "fi", "case", "esac", "while", "until", "for", "do", "done",
        "in", "select", "function", "coproc", "time", "!", "{", "[[", "}"
    )
}

pub fn parse(source: &str) -> Result<Vec<Statement>, Error> {
    parse_source(source, false, false)
}

pub fn parse_final(source: &str) -> Result<Vec<Statement>, Error> {
    parse_source(source, true, false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReadOptions {
    interactive: bool,
    comments: bool,
    posix: bool,
    time_options_external: bool,
    extquote: bool,
    extglob: bool,
}
impl ReadOptions {
    pub(super) fn to_bits(self) -> u8 {
        u8::from(self.interactive)
            | (u8::from(self.comments) << 1)
            | (u8::from(self.posix) << 2)
            | (u8::from(self.time_options_external) << 3)
            | (u8::from(self.extquote) << 4)
            | (u8::from(self.extglob) << 5)
    }
}

impl From<&crate::Session> for ReadOptions {
    fn from(session: &crate::Session) -> Self {
        ReadOptions {
            interactive: session.interactive,
            comments: session.read_comments(),
            posix: session.posix,
            time_options_external: session.posix && session.shopt.compat > 41,
            extquote: session.shopt.extquote,
            extglob: session.shopt.glob.extglob,
        }
    }
}

thread_local! {
    // Lexers invoked recursively by a substitution inherit the outer read's options.
    static LOCATE_ERRORS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SUBSCRIPT_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FIRST_LINE: std::cell::Cell<usize> = const { std::cell::Cell::new(1) };
    static READ_OPTIONS: std::cell::Cell<ReadOptions> = const { std::cell::Cell::new(ReadOptions{ interactive:false, comments:true, posix:false,time_options_external:false,extquote:true,extglob:false }) };

}

pub fn session_source(
    source: &str,
    eof: bool,
    session: &crate::Session,
) -> Result<Vec<Statement>, Error> {
    let _shared = crate::ScopedCell::enter(&SHARED_INPUT, session.interactive);
    session_source_at(source, eof, session, 1)
}

pub fn session_source_at(
    source: &str,
    eof: bool,
    session: &crate::Session,
    line: usize,
) -> Result<Vec<Statement>, Error> {
    if source.len() <= 4096
        && !session.reads_aliases()
        && let Some(statement) = literal_assignment(source, line)
    {
        return Ok(vec![statement]);
    }
    let _locations = crate::ScopedCell::enter(&LOCATE_ERRORS, true);
    with_read_options(session, line, || {
        if eof {
            parse_final(source)
        } else {
            parse(source)
        }
    })
}

// A speculative read must finish on the last physical line of its input.
// Check the token offsets before discarding the reader's alias edit map.
pub(crate) fn compound_source(
    source: &str,
    session: &crate::Session,
    line: usize,
) -> Result<Vec<Statement>, Error> {
    with_read_options(session, line, || parse_source(source, false, true))
}

// Report only a complete list or a confirmed top-level newline. The file
// reader retains any unfinished command and replays diagnostics normally.
pub(crate) fn check_prefix(source: &str, session: &crate::Session, line: usize) -> usize {
    if source.contains('\0') {
        return 0;
    }
    with_read_options(session, line, || {
        let mut r = Reader::new(Vec::new(), Vec::new(), source);
        r.check_offset = Some(0);
        let valid = r.read_list(&[], true).is_ok();
        if r.invalid_array_end.is_some() {
            0
        } else if valid && r.check_offset == Some(source.len()) {
            source.len()
        } else {
            r.checked
        }
    })
}

pub(crate) fn validate_tail(
    source: &str,
    session: &crate::Session,
    line: usize,
    report: bool,
) -> bool {
    let warnings = ReadWarnings::begin();
    let valid = with_read_options(session, line, || {
        if source.contains('\0') {
            return false;
        }
        let Ok((tokens, spans, _)) = lex(source, false, false) else {
            return false;
        };
        let mut reader = Reader::new(tokens, spans, source);
        reader.read_list(&[], true).is_ok() && reader.invalid_array_end.is_none()
    });
    if valid && report {
        warnings.accept();
    }
    valid
}

// A line made only of complete shell words cannot close an open subshell.
pub(crate) fn word_line(source: &str, session: &crate::Session) -> bool {
    let _warnings = ReadWarnings::begin();
    with_read_options(session, 1, || {
        lex(source, false, false).is_ok_and(|(tokens, _, _)| {
            tokens
                .iter()
                .all(|token| matches!(token, Token::Word(_) | Token::Newline))
        })
    })
}

// A complete arithmetic expansion or a simple nested parameter cannot
// supply the closing brace of its parent. Reject context-sensitive quoting,
// escapes and unmatched braces. Let the operand lexer decide each boundary.
pub(crate) fn parameter_line(source: &str, session: &crate::Session) -> bool {
    if !source.contains('$')
        || source.contains(['\\', '\'', '"', '`', '\0'])
        || source.contains("<<")
    {
        return false;
    }
    let _warnings = ReadWarnings::begin();
    with_read_options(session, 1, || {
        let mut chars = source.chars();
        while let Some(c) = chars.next() {
            if c == '}' {
                return false;
            }
            if c == '$'
                && (!(chars.as_str().starts_with("((") || chars.as_str().starts_with('{'))
                    || lexer::dollar(&mut chars, &mut crate::word::WordBuilder::default(), false)
                        .is_err())
            {
                return false;
            }
        }
        true
    })
}

// A closing quote appended after the physical line must be the one consumed
// by this call. A real closing quote leaves the sentinel unread; an unfinished
// nested expansion fails. Keep aliases, here-doc diagnostics, and escapes
// whose meaning depends on the enclosing operand in the full source reader.
pub(crate) fn double_quote_line(source: &str, session: &crate::Session) -> bool {
    if session.reads_aliases() || source.contains('\0') || source.contains("<<") {
        return false;
    }
    with_read_options(session, 1, || {
        let mut text = String::with_capacity(source.len() + 1);
        text.push_str(source);
        text.push('"');
        let mut chars = text.chars();
        lexer::quoted(&mut chars, '"', &mut crate::word::WordBuilder::default()).is_ok()
            && chars.as_str().is_empty()
    })
}

pub(crate) fn here_word(session: &crate::Session, source: &str) -> Result<Word, Error> {
    with_read_options(session, session.line(), || expansion_string(source))
}

// A subscript written in the script can contain its own command substitution.
// POSIX reads aliases with the surrounding command. Bash mode consults the
// live aliases when it expands the subscript.
pub(crate) fn with_subscript_aliases<T>(
    session: &crate::Session,
    source: &str,
    parse: impl FnOnce() -> T,
) -> T {
    // A deferred source subscript already resolves its frozen and live aliases
    // here. Its nested captures must use exactly that selected table.
    let _scope = crate::ScopedCell::enter(&SUBSCRIPT_READ, true);
    let _aliases = subscript_aliases(session, source).map(aliases::enter);
    parse()
}

fn subscript_aliases(session: &crate::Session, source: &str) -> Option<crate::alias::Aliases> {
    // BASH_COMMAND continues to identify the interrupted command during a
    // trap. Deferred syntax belongs to the statement actually being executed.
    let action;
    let frozen = if session.traps.in_action() {
        action = aliases::trap_statement();
        action.0.as_ref()
    } else {
        session
            .current_command
            .as_ref()
            .and_then(|s| s.subscript_aliases().0.as_ref())
    };
    let live = if !session.posix && session.shopt.expand_aliases {
        session.aliases.0.as_ref()
    } else {
        None
    };
    let table = frozen.or(live)?;
    let bytes = source.as_bytes();
    if !memchr::memchr2_iter(b'$', b'\x60', bytes).any(|i| {
        bytes[i] == b'\x60'
            || bytes.get(i + 1) == Some(&b'(')
            || (bytes.get(i + 1) == Some(&b'{') && lexer::starts_braced_command(&source[i + 2..]))
    }) {
        return None;
    }
    // A function may be read in POSIX mode and called after switching back.
    // Names resolved by the earlier read take precedence over later aliases.
    let table = match (frozen, live) {
        (Some(first), Some(second)) if !Rc::ptr_eq(first, second) => aliases::merged(first, second),
        _ => Rc::clone(table),
    };
    Some(crate::alias::Aliases(Some(table)))
}

fn with_read_options<T>(session: &crate::Session, line: usize, parse: impl FnOnce() -> T) -> T {
    let read = || {
        let _first_line = crate::ScopedCell::enter(&FIRST_LINE, line);
        let _options = crate::ScopedCell::enter(&READ_OPTIONS, ReadOptions::from(session));
        parse()
    };
    if session.reads_aliases() {
        aliases::with(session.aliases.clone(), read)
    } else {
        read()
    }
}

pub(crate) fn plain_assignment(command: &str) -> Option<(&str, &str)> {
    let (name, value) = command.split_once('=')?;
    (crate::word::is_identifier(name) && value.bytes().all(lexer::plain_byte))
        .then_some((name, value))
}

// Generated eval assignments often change just the value. Construct the same
// literal assignment as the full parser. Attributes, traps and status stay live.
pub(crate) use lexer::plain_byte;
pub(crate) fn literal_assignment(source: &str, line: usize) -> Option<Statement> {
    let command = source.strip_suffix('\n').unwrap_or(source);
    let (name, raw) = command.split_once('=')?;
    if !is_identifier(name) {
        return None;
    }
    let spelling = if raw.bytes().all(lexer::plain_byte) {
        command.to_owned()
    } else if !raw.contains(['\n', '\0']) {
        let value = if let Some(rest) = raw.strip_prefix("$'") {
            let mut chars = rest.chars();
            let decoded = ansi::quoted(&mut chars).ok()?;
            if !chars.as_str().is_empty() {
                return None;
            }
            decoded
        } else {
            let quoted = raw.strip_prefix('\'')?.strip_suffix('\'')?;
            if quoted.contains('\'') {
                return None;
            }
            quoted.to_owned()
        };
        [name, "=", &value].concat()
    } else {
        return None;
    };
    let location = Location::from_source(source.into(), Default::default(), 0, command.len(), line);
    Some(Statement {
        location,
        condition: Condition::Always,
        negated: false,
        command: Command::LiteralAssignment(
            spelling.into_boxed_str(),
            std::num::NonZeroU32::new(u32::try_from(name.len()).ok()?)?,
        ),
    })
}

thread_local! {
    static LARGE_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn parse_source(
    source: &str,
    final_input: bool,
    single_read: bool,
) -> Result<Vec<Statement>, Error> {
    if source.contains('\0') {
        return Err(Error::NulByte);
    }
    let _large = (source.len() >= 4096).then(|| crate::ScopedCell::enter(&LARGE_READ, true));
    if let Some(function) = wrapper::parse(source) {
        return Ok(vec![function]);
    }
    let warnings = ReadWarnings::begin();
    let result = match lex(source, false, final_input) {
        Ok((tokens, spans, _)) => {
            let mut reader = Reader::new(tokens, spans, source);
            reader.single_read = single_read;
            reader.final_input = final_input;
            reader.source_list()
        }
        Err(error @ Error::Incomplete(_)) if !single_read => {
            retry_alias_quote(source, final_input, error, &warnings)
        }
        Err(error) => Err(error),
    };
    if result.is_ok()
        || !single_read && (final_input || result.as_ref().is_err_and(|e| !e.incomplete()))
    {
        warnings.accept();
    }
    result
}

// Most shell reads are a few lines. Reuse their token and span allocations;
// nested parses take another pair while the outer reader owns its buffers.
const MAX_CACHED_TOKENS: usize = 4096;
const IDLE_TOKEN_BYTES: usize = 64 * 1024;
type TokenBuffers = (Vec<Token>, Vec<(usize, usize)>);
thread_local! {
    static USED_LARGE_TOKEN_BUFFER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static TOKEN_BUFFERS: std::cell::Cell<TokenBuffers> = const {
        std::cell::Cell::new((Vec::new(), Vec::new()))
    };
}

// During recursive lexing, a nested AST can start after the first line of
// the outer input. Store byte offsets only. No reference outlives the lex.
fn retry_alias_quote(
    source: &str,
    final_input: bool,
    error: Error,
    warnings: &ReadWarnings,
) -> Result<Vec<Statement>, Error> {
    // An alias opening a quote can supply the missing left delimiter
    // for the following source. Only retry a literal command name.
    let aliases = aliases::current();
    let trimmed = source.trim_start_matches([' ', '\t']);
    let name = &trimmed[..lexer::plain_prefix(trimmed)];
    let Some(value) = aliases
        .get(name)
        .filter(|_| !name.is_empty() && trimmed[name.len()..].starts_with(lexer::separator))
    else {
        return Err(error);
    };
    let mut nested = aliases.clone();
    Rc::make_mut(nested.0.as_mut().unwrap()).remove(name);
    {
        let _probe = ReadWarnings::begin();
        let replacement = aliases::with(nested.clone(), || lex(value, false, final_input));
        if !matches!(replacement, Err(Error::Incomplete(_))) {
            return Err(error);
        }
    }
    warnings.reset();
    let end = source.len() - trimmed.len() + name.len();
    let (tokens, spans, _) = lex(&source[..end], false, true)?;
    let mut reader = Reader::new(tokens, spans, source);
    reader.final_input = final_input;
    reader.joined_alias(name.into(), value, nested)?;
    reader.source_list()
}

struct SourceLines {
    start: usize,
    end: usize,
    first: usize,
    newlines: Vec<usize>,
}

thread_local! {
    static READER_NEWLINES: std::cell::Cell<Vec<usize>> = const { std::cell::Cell::new(Vec::new()) };
    static SOURCE_LINES: std::cell::RefCell<Option<SourceLines>> = const { std::cell::RefCell::new(None) };
    static SINGLE_LINE: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    static SOURCE_ALIAS: std::cell::Cell<Option<(usize, usize, usize)>> = const { std::cell::Cell::new(None) };
}

fn with_source_alias<T>(temp: &str, real: &str, f: impl FnOnce() -> T) -> T {
    let real_ptr = real.as_ptr() as usize;
    let prev = SOURCE_ALIAS.get();
    let mapped_real = match prev {
        Some((ts, te, rs)) if ts <= real_ptr && real_ptr + real.len() <= te => rs + (real_ptr - ts),
        _ => real_ptr,
    };
    let ts = temp.as_ptr() as usize;
    SOURCE_ALIAS.set(Some((ts, ts + temp.len(), mapped_real)));
    struct Reset(Option<(usize, usize, usize)>);
    impl Drop for Reset {
        fn drop(&mut self) {
            SOURCE_ALIAS.set(self.0);
        }
    }
    let _reset = Reset(prev);
    f()
}

impl SourceLines {
    fn contains(&self, source: &str) -> bool {
        let start = source.as_ptr() as usize;
        self.start <= start && start + source.len() <= self.end
    }
}

fn source_line(source: &str) -> usize {
    let mut ptr = source.as_ptr() as usize;
    let len = source.len();
    if let Some((ts, te, rs)) = SOURCE_ALIAS.get()
        && ts <= ptr
        && ptr + len <= te
    {
        ptr = rs + (ptr - ts);
    }
    SOURCE_LINES.with_borrow(|map| {
        map.as_ref()
            .filter(|m| m.start <= ptr && ptr + len <= m.end)
            .map_or_else(
                || FIRST_LINE.get(),
                |m| {
                    let offset = ptr - m.start;
                    m.first + m.newlines.partition_point(|&n| n < offset)
                },
            )
    })
}

fn with_source_lines<T>(source: &str, lex: impl FnOnce() -> T) -> T {
    // Nested lexers receive the entire unread suffix. Check both known
    // ranges before looking for newlines again, even on a single long line.
    let start = source.as_ptr() as usize;
    let end = start + source.len();
    let (lo, hi) = SINGLE_LINE.get();
    if (lo <= start && end <= hi)
        || SOURCE_LINES.with_borrow(|m| m.as_ref().is_some_and(|m| m.contains(source)))
    {
        return lex();
    }
    // Trailing newlines cannot move a nested command to another line.
    let text = source.trim_end_matches('\n');
    if !text.contains('\n') {
        let _range = crate::ScopedCell::enter(&SINGLE_LINE, (start, end));
        return lex();
    }
    if !memchr::memchr3_iter(b'(', b'{', b'`', text.as_bytes()).any(|i| {
        // Nested lexing starts at a substitution. A physical newline can
        // also separate its introducer from the opener via a continuation.
        let prev = i.checked_sub(1).map(|p| text.as_bytes()[p]);
        match text.as_bytes()[i] {
            b'(' => matches!(prev, Some(b'$' | b'<' | b'>' | b'\n')),
            b'{' => matches!(prev, Some(b'$' | b'\n')),
            _ => true,
        }
    }) {
        return lex();
    }
    let previous = SOURCE_LINES.replace(Some(SourceLines {
        start,
        end,
        first: FIRST_LINE.get(),
        newlines: memchr::memchr_iter(b'\n', source.as_bytes()).collect(),
    }));
    let result = lex();
    SOURCE_LINES.replace(previous);
    result
}

const MAX_SYNTAX_DEPTH: usize = 512;

struct Reader {
    // Syntax-only file reads can refill after a complete lexical newline.
    // All spans remain relative to this reader's source.
    check_offset: Option<usize>,
    checked: usize,
    original_lex: usize,
    relexed: bool,
    here_extents: Vec<lexer::HereExtent>,
    invalid_array_end: Option<usize>,
    depth: usize,
    first_line: usize,
    source: Rc<str>,
    unit: Rc<SourceUnit>,
    compact_unit: Option<Rc<SourceUnit>>,
    compact_source: Option<Rc<str>>,
    alias_source: Option<Box<aliases::Expanded>>,
    spans: Vec<(usize, usize)>,
    newlines: Vec<usize>,
    line_index: std::cell::Cell<usize>,
    aliases: crate::alias::Aliases,
    alias_frames: Vec<aliases::Frame>,
    active_aliases: Option<foldhash::HashSet<String>>,
    final_input: bool,
    single_read: bool,
    tokens: std::collections::VecDeque<Token>,
}

// The lexer borrows these two empty buffers together. After a large startup
// file or sourced script, keep short-command scratch and release oversized
// pairs before returning to the prompt.
pub(crate) fn release_idle_buffers(previous_large_read: &mut bool) {
    let large_read = USED_LARGE_TOKEN_BUFFER.replace(false);
    let buffers = TOKEN_BUFFERS.take();
    let bytes = buffers.0.capacity() * size_of::<Token>()
        + buffers.1.capacity() * size_of::<(usize, usize)>();
    // A large prompt hook uses the same scratch every turn. Keep it across
    // consecutive busy turns, then release it on the first small one.
    if bytes <= IDLE_TOKEN_BYTES || large_read && *previous_large_read {
        TOKEN_BUFFERS.set(buffers);
    }
    *previous_large_read = large_read;
    let newlines = READER_NEWLINES.take();
    if newlines.capacity() * size_of::<usize>() <= 16 * 1024 {
        READER_NEWLINES.set(newlines);
    }
}

fn cache_token_buffers(mut tokens: Vec<Token>, mut spans: Vec<(usize, usize)>) {
    if tokens.capacity().max(spans.capacity()) <= MAX_CACHED_TOKENS {
        if spans.len() > IDLE_TOKEN_BYTES / (size_of::<Token>() + size_of::<(usize, usize)>()) {
            USED_LARGE_TOKEN_BUFFER.set(true);
        }
        tokens.clear();
        spans.clear();
        TOKEN_BUFFERS.set((tokens, spans));
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if self.relexed {
            // The enclosing shell word still belongs to its original input.
            let start = self.source.as_ptr().addr();
            here_doc::rewrite_warnings(start..start + self.source.len(), &|_| {
                Some(self.original_lex)
            });
        }
        if self.newlines.capacity() <= MAX_CACHED_TOKENS && self.newlines.capacity() != 0 {
            self.newlines.clear();
            READER_NEWLINES.set(std::mem::take(&mut self.newlines));
        }
        cache_token_buffers(
            std::mem::take(&mut self.tokens).into(),
            std::mem::take(&mut self.spans),
        );
    }
}

fn scalar_assignment(name: String, mut word: Word) -> Result<(String, Assignment<Word>), Error> {
    word.remove_assignment_prefix(name.len() + 1)
        .ok_or(Error::Invalid("invalid assignment prefix"))?;
    Ok((name, Assignment::Scalar(word)))
}

fn duplicate_stdout(line: usize) -> Redirect<Word> {
    Redirect {
        line,
        variable: None,
        spelling: None,
        fd: 2,
        target: Target::Duplicate,
        word: Word::Literal("1".into()),
    }
}

fn is_assignment_word(word: &LexWord) -> bool {
    word.assignment.is_some_and(|len| {
        word.word
            .assignment_name(len)
            .is_some_and(|n| !n.starts_with('['))
    })
}

fn exact_box<T>(v: Vec<T>) -> Box<[T]> {
    exact_vec(v).into_boxed_slice()
}

fn exact_vec<T>(mut v: Vec<T>) -> Vec<T> {
    if v.capacity() - v.len() > v.capacity() / 4 {
        let mut exact = Vec::with_capacity(v.len());
        exact.append(&mut v);
        return exact;
    }
    v.shrink_to_fit();
    v
}

// Keep a separate prefix only when a long-lived location can release at least
// three quarters of a substantial parse unit, including skipped comments.
fn compact_source(source: &str, end: impl FnOnce() -> usize) -> Option<Rc<str>> {
    if source.len() < 16 * 1024 {
        return None;
    }
    let end = end();
    (end <= source.len() / 4).then(|| Rc::from(&source[..end]))
}

impl Reader {
    fn new(tokens: Vec<Token>, spans: Vec<(usize, usize)>, source: &str) -> Self {
        let mut newlines = READER_NEWLINES.take();
        SOURCE_LINES.with_borrow(|map| {
            if let Some(map) = map.as_ref().filter(|map| map.contains(source)) {
                let shift = source.as_ptr() as usize - map.start;
                let start = map.newlines.partition_point(|&n| n < shift);
                let end = map.newlines.partition_point(|&n| n < shift + source.len());
                newlines.extend(map.newlines[start..end].iter().map(|n| n - shift));
            } else {
                newlines.extend(memchr::memchr_iter(b'\n', source.as_bytes()));
            }
        });
        let compact_source = compact_source(source, || {
            tokens
                .iter()
                .rposition(|t| !matches!(t, Token::Newline))
                .map_or(source.len(), |i| spans[i].1)
        });
        let original_lex = source.as_ptr().addr();
        let first_line = source_line(source);
        let source: Rc<str> = source.into();
        let unit = Rc::new(SourceUnit {
            text: source.clone(),
            subscript_aliases: Default::default(),
        });
        let compact_unit = compact_source.as_ref().map(|text| {
            Rc::new(SourceUnit {
                text: text.clone(),
                subscript_aliases: Default::default(),
            })
        });
        Self {
            compact_source,
            compact_unit,
            original_lex,
            relexed: false,
            check_offset: None,
            checked: 0,
            first_line,
            line_index: std::cell::Cell::new(0),
            here_extents: Vec::new(),
            invalid_array_end: None,
            depth: 0,
            spans,
            alias_source: None,
            newlines,
            source,
            unit,
            tokens: tokens.into(),
            aliases: aliases::current(),
            alias_frames: Vec::new(),
            active_aliases: None,
            final_input: false,
            single_read: false,
        }
    }

    fn nested<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T, Error>) -> Result<T, Error> {
        // Generated configure and eval scripts can legitimately nest hundreds of lists.
        if self.depth >= MAX_SYNTAX_DEPTH
            || self.depth >= 8 && self.depth.is_multiple_of(8) && crate::stack_budget_exceeded()
        {
            return Err(Error::Invalid("shell syntax nesting limit exceeded"));
        }
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

    fn position(&self) -> usize {
        let count = self
            .alias_source
            .as_ref()
            .map_or(self.spans.len(), |s| s.token_count(self.spans.len()));
        count - self.tokens.len()
    }
    // Only a location installed as the executing command can supply the alias
    // context for a deferred subscript. Display and export need its text alone.
    fn execution_location(&self, from: usize, redirects: &[Redirect<Word>]) -> Location {
        let mut location = self.location(from);
        if READ_OPTIONS.get().posix && self.aliases.0.is_some() {
            // A stage's here-document body can lie beyond the location's text.
            if aliases::may_read_nested_command(location.text())
                || redirects.iter().any(|r| {
                    matches!(r.target, Target::HereDoc { expand: true })
                        && r.word
                            .as_literal()
                            .is_some_and(aliases::may_read_nested_command)
                })
            {
                location.set_subscript_aliases(self.aliases.clone());
            }
        }
        location
    }

    fn stage_location(&self, from: usize, stage: &SimpleCommand<Word>) -> Location {
        if READ_OPTIONS.get().posix && self.aliases.0.is_some() && Self::plain_output(stage) {
            self.location(from)
        } else {
            self.execution_location(from, &stage.redirects)
        }
    }

    fn plain_output(stage: &SimpleCommand<Word>) -> bool {
        if stage.compound.is_some() || !stage.assignments.is_empty() || !stage.redirects.is_empty()
        {
            return false;
        }
        Self::plain_words_output(&stage.words)
    }

    fn plain_words_output(words: &[Word]) -> bool {
        use crate::word::Part;
        let operands = match words.first().and_then(Word::as_literal) {
            Some(":" | "echo") => &words[1..],
            Some("printf")
                if words.get(1).and_then(Word::as_literal).is_some_and(|fmt| {
                    !fmt.starts_with('-') && fmt.split('%').skip(1).all(|s| s.starts_with('s'))
                }) =>
            {
                &words[2..]
            }
            _ => return false,
        };
        operands.iter().all(|word| match word {
            Word::Literal(_) => true,
            Word::Expanded(parts) => parts.iter().all(|p| match p {
                Part::Text(_) => true,
                Part::Substitution { body, .. } => body.parsed.iter().all(|stmt| {
                    stmt.plain_words().is_some_and(|words| {
                        !words.is_empty() && words.iter().all(|w| w.as_literal().is_some())
                    })
                }),
                _ => false,
            }),
            _ => false,
        })
    }

    fn location(&self, from: usize) -> Location {
        if let Some(expanded) = &self.alias_source {
            return expanded.location(self, from, self.position());
        }
        let start = self.spans.get(from).map_or(self.source.len(), |s| s.0);
        let position = self.spans.len() - self.tokens.len();
        let end = if position > from {
            self.spans[position - 1].1
        } else {
            start
        };
        let mut line = self.line_index.get();
        if line > 0 && self.newlines[line - 1] >= start {
            line = self.newlines[..line].partition_point(|&n| n < start);
        } else if self.newlines.get(line).is_some_and(|&n| n < start) {
            line += 1;
            if self.newlines.get(line).is_some_and(|&n| n < start) {
                line += self.newlines[line..].partition_point(|&n| n < start);
            }
        }
        self.line_index.set(line);
        let unit = self
            .compact_unit
            .as_ref()
            .filter(|u| end <= u.text.len())
            .unwrap_or(&self.unit)
            .clone();
        Location::new(unit, start, end, self.first_line + line)
    }

    fn previous_line(&self) -> usize {
        let i = self.position().saturating_sub(1);
        if self.alias_source.is_some() {
            return self.location(i).line();
        }
        let start = self.spans.get(i).map_or(self.source.len(), |span| span.0);
        self.first_line + self.newlines.partition_point(|&n| n < start)
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.front()
    }

    fn keyword(&self) -> Option<&str> {
        self.peek()?.keyword()
    }

    fn operand(&mut self) -> Option<Token> {
        Some(match self.tokens.pop_front()? {
            Token::HereBody(body, extent) => {
                self.here_extents.push(extent);
                Token::Word(LexWord {
                    word: Word::Literal(body),
                    protected: true,
                    assignment: None,
                })
            }
            token => token.into_operand(),
        })
    }

    fn source_list(&mut self) -> Result<Vec<Statement>, Error> {
        self.list(&[]).map_err(|error| {
            if let Error::Invalid(message) = error
                && LOCATE_ERRORS.get()
            {
                let position = self.position();
                let line = if let Some(expanded) = &self.alias_source {
                    expanded.location(self, position, position).line()
                } else {
                    let start = self.spans.get(position).map_or(self.source.len(), |s| s.0);
                    self.first_line + self.newlines.partition_point(|&n| n < start)
                };
                let near = self
                    .peek()
                    .and_then(|token| match token {
                        Token::Newline => Some("newline"),
                        Token::End => Some(";"),
                        Token::And => Some("&&"),
                        Token::Or => Some("||"),
                        Token::Pipe => Some("|"),
                        Token::LeftParen => Some("("),
                        Token::RightParen => Some(")"),
                        other => other.keyword(),
                    })
                    .map(|s| s.chars().take(48).collect());
                Error::Syntax {
                    message,
                    line,
                    near,
                }
            } else {
                error
            }
        })
    }

    fn unfinished_body(&self, end: &'static str) -> Error {
        Error::Incomplete(Incomplete::CompoundEnd(end, MAX_SYNTAX_DEPTH - self.depth))
    }

    fn expect(&mut self, keyword: &'static str) -> Result<(), Error> {
        if self.keyword() == Some(keyword) {
            self.tokens.pop_front();
            Ok(())
        } else if self.peek().is_none() {
            if matches!(keyword, "}" | "fi" | "done" | "esac") {
                Err(self.unfinished_body(keyword))
            } else {
                Err(Error::incomplete_message("unfinished compound command"))
            }
        } else {
            Err(Error::Invalid("unexpected token in compound command"))
        }
    }

    fn newlines(&mut self) {
        while matches!(self.peek(), Some(Token::Newline)) {
            self.tokens.pop_front();
        }
    }

    fn at_stop(&self, stops: &[&str]) -> bool {
        match self.peek() {
            Some(Token::RightParen) => stops.contains(&")"),
            Some(Token::EndArm(_)) => stops.contains(&";;"),
            _ => self.keyword().is_some_and(|s| stops.contains(&s)),
        }
    }

    fn list(&mut self, stops: &[&str]) -> Result<Vec<Statement>, Error> {
        let mut statements = self.nested(|r| r.read_list(stops, false))?;
        if self.depth == 0
            && let Some(end) = self.invalid_array_end
        {
            // A closing fi, brace or parenthesis on a later physical line
            // gives a compound syntax error. Same-line recovery returns 1.
            let multiline = statements
                .iter()
                .find(|s| s.location.range().start < end && end <= s.location.range().end)
                .and_then(|s| s.location.full_source().get(end..s.location.range().end))
                .is_some_and(|rest| rest.as_bytes().contains(&b'\n'));
            Err(Error::ArrayToken(if multiline { 2 } else { 1 }))
        } else {
            if self.depth != 0 {
                statements = exact_vec(statements);
            }
            Ok(statements)
        }
    }

    fn check_newlines(&mut self, top: bool) -> Result<(), Error> {
        self.newlines();
        while let Some(offset) = self.check_offset
            && self.tokens.is_empty()
            && offset < self.source.len()
        {
            if top {
                self.checked = offset;
                self.spans.clear();
            }
            self.refill_check(offset)?;
            self.newlines();
        }
        Ok(())
    }

    fn refill_check(&mut self, offset: usize) -> Result<(), Error> {
        cache_token_buffers(std::mem::take(&mut self.tokens).into(), Vec::new());
        // Nested substitutions need the same physical lines as the reader.
        // Lend the lexer our index instead of scanning and storing it twice.
        let start = self.source.as_ptr() as usize;
        let previous = SOURCE_LINES.replace(Some(SourceLines {
            start,
            end: start + self.source.len(),
            first: self.first_line,
            newlines: std::mem::take(&mut self.newlines),
        }));
        let batch = lexer::check_batch(&self.source[offset..]);
        self.newlines = SOURCE_LINES.replace(previous).unwrap().newlines;
        let (mut tokens, spans, rest) = batch?;
        self.check_offset = Some(self.source.len() - rest.len());
        for token in &mut tokens {
            if let Token::HereBody(_, extent) = token {
                extent.start += offset;
                extent.end += offset;
            }
        }
        self.spans
            .extend(spans.into_iter().map(|(a, b)| (offset + a, offset + b)));
        self.tokens = tokens.into();
        Ok(())
    }

    fn read_list(
        &mut self,
        stops: &[&str],
        discard_complete: bool,
    ) -> Result<Vec<Statement>, Error> {
        let mut statements = Vec::new();
        let mut condition = Condition::Always;
        let mut and_or_start = 0;
        loop {
            // Keep a pending and/or chain for a possible trailing ampersand.
            // Nested syntax checks also need a witness for nonempty bodies.
            if (discard_complete || self.check_offset.is_some()) && condition == Condition::Always {
                statements.truncate(usize::from(!discard_complete));
                and_or_start = statements.len();
            }
            self.check_newlines(discard_complete && condition == Condition::Always)?;
            if self.peek().is_none() {
                if condition != Condition::Always {
                    return Err(Error::incomplete_message(
                        "expected a command after operator",
                    ));
                }
                return Ok(statements);
            }
            self.expand_alias(true)?;
            if self.at_stop(stops) {
                if (statements.is_empty() && !stops.contains(&";;"))
                    || condition != Condition::Always
                {
                    return Err(Error::Invalid("expected a command"));
                }
                return Ok(statements);
            }
            if self.peek().is_none() && condition == Condition::Always {
                return Ok(statements);
            }
            if matches!(self.peek(), Some(Token::Newline)) {
                continue;
            }
            let mut inverted = None;
            let mut timing = None;
            while matches!(self.keyword(), Some("!" | "time")) {
                if self.keyword() == Some("time") {
                    self.tokens.pop_front();
                    let posix = matches!(self.keyword(), Some("-p" | "--"));
                    if self.keyword() == Some("-p") {
                        self.tokens.pop_front();
                    }
                    if self.keyword() == Some("--") {
                        self.tokens.pop_front();
                    }
                    timing = Some(posix);
                } else {
                    self.tokens.pop_front();
                    inverted = Some(!inverted.unwrap_or(false));
                }
                self.expand_alias(true)?;
            }
            let start = self.position();
            let mut command = if (inverted.is_some() || timing.is_some())
                && matches!(
                    self.peek(),
                    None | Some(Token::End | Token::Newline | Token::Background)
                ) {
                Command::Pipeline(Box::new([SimpleCommand::default()]))
            } else {
                self.command()?
            };
            let command = if let Some(posix) = timing {
                // A timed single command needs a process to collect its usage.
                let timed = match &mut command {
                    Command::Pipeline(stages) => match stages.as_mut() {
                        [stage] => stage.compound.as_mut().and_then(std::rc::Rc::get_mut),
                        _ => None,
                    },
                    other => Some(other),
                };
                if let Some(command) = timed {
                    Self::mark_direct_exec(command, false);
                }
                Command::Timed {
                    posix,
                    command: Box::new(command),
                }
            } else {
                command
            };
            if statements.is_empty() {
                // Size a multi-command body once. Do not allocate several large
                // statements for the usual one-command condition or case arm.
                let mut rest = self.tokens.iter();
                let mut token = rest.next();
                while matches!(token, Some(Token::End | Token::Newline)) {
                    token = rest.next();
                }
                let more = token.is_some_and(|t| {
                    !matches!(t, Token::RightParen | Token::EndArm(_))
                        && !t.keyword().is_some_and(|s| stops.contains(&s))
                });
                statements.reserve_exact(if more { 2 } else { 1 });
            }
            let mut location = self.location(start);
            if READ_OPTIONS.get().posix && self.aliases.0.is_some() {
                // Group bodies install the location of the executing child.
                // A plain scalar capture already owns its parsed substitution.
                let deferred = match &command {
                    Command::Group(_)
                    | Command::If(_)
                    | Command::While(_)
                    | Command::Background(_)
                    | Command::Subshell(_)
                    | Command::Function(_) => false,
                    Command::Simple(words) if Self::plain_words_output(words) => false,
                    Command::Pipeline(stages) if stages.iter().all(Self::plain_output) => false,
                    Command::Scalar(pair)
                        if crate::word::is_identifier(&pair.0)
                            && matches!(&pair.1, Word::Expanded(parts) if matches!(parts.as_slice(), [crate::word::Part::Substitution { .. }]))
                            && !location.text().contains('[') =>
                    {
                        false
                    }
                    _ => aliases::may_read_nested_command(location.text()),
                };
                if deferred {
                    location.set_subscript_aliases(self.aliases.clone());
                }
            }
            if self.depth == 1 && self.compact_source.is_some() && self.alias_source.is_none() {
                // The outer statement also identifies the complete input for eval and editing.
                if location.subscript_aliases().0.is_none() {
                    location.unit = self.unit.clone();
                } else {
                    location.unit = Rc::new(SourceUnit {
                        text: self.source.clone(),
                        subscript_aliases: location.subscript_aliases().clone(),
                    });
                }
            }
            if self.single_read && self.depth == 1 && statements.is_empty() {
                let end = self
                    .alias_source
                    .as_ref()
                    .map_or(location.range().end, |expanded| {
                        expanded.physical_end(self.position() - 1, self)
                    });
                // The next physical line must see changes made by this command,
                // even when its old aliases expand to no statements.
                let suffix = &self.source.as_bytes()[end..];
                if memchr::memchr(b'\n', suffix).is_some_and(|i| i + 1 < suffix.len()) {
                    return Err(Error::Invalid(
                        "speculative input spans multiple read units",
                    ));
                }
            }
            statements.push(Statement {
                location,
                condition,
                negated: inverted.unwrap_or(false),
                command,
            });
            condition = match self.peek() {
                None => return Ok(statements),
                Some(Token::EndArm(_) | Token::RightParen) if self.at_stop(stops) => {
                    return Ok(statements);
                }
                Some(Token::End | Token::Newline) => {
                    if discard_complete
                        && self.check_offset.is_some()
                        && matches!(self.peek(), Some(Token::Newline))
                    {
                        self.checked = self.spans[self.position()].1;
                    }
                    and_or_start = statements.len();
                    Condition::Always
                }
                Some(Token::Background) => {
                    let group = statements.split_off(and_or_start);
                    let mut location = group[0].location.clone();
                    let last = &group.last().unwrap().location;
                    if group.len() > 1
                        && std::rc::Rc::ptr_eq(&location.unit.text, &last.unit.text)
                        && last.range().end > location.range().end
                    {
                        location.set_range(location.range().start..last.range().end);
                    }
                    statements.push(Statement {
                        location,
                        condition: Condition::Always,
                        negated: false,
                        command: Command::Background(exact_box(group)),
                    });
                    and_or_start = statements.len();
                    Condition::Always
                }
                Some(Token::And) => Condition::Success,
                Some(Token::Or) => Condition::Failure,
                _ if self.at_stop(stops) => return Ok(statements),
                _ => return Err(Error::Invalid("expected a command separator")),
            };
            self.tokens.pop_front();
        }
    }

    fn command(&mut self) -> Result<Command, Error> {
        // The lexer already identified the assignment. A following separator
        // rules out a command, redirection or compound array initializer.
        if matches!(self.peek(), Some(Token::Word(w)) if w.assignment.is_some_and(|len| w.word.assignment_name(len).is_some_and(|n| !n.starts_with('['))))
            && matches!(
                self.tokens.get(1),
                None | Some(Token::Newline | Token::End | Token::EndArm(_))
            )
        {
            let Some(Token::Word(LexWord {
                assignment: Some(name),
                word,
                ..
            })) = self.tokens.pop_front()
            else {
                unreachable!()
            };
            if matches!(word, Word::Literal(_))
                && let Ok(name32) = u32::try_from(name.get())
                && let Some(name32) = std::num::NonZeroU32::new(name32)
            {
                let Word::Literal(text) = word else {
                    unreachable!()
                };
                return Ok(Command::LiteralAssignment(text.into_boxed_str(), name32));
            }
            let mut word = word;
            let key = word
                .take_assignment_name(name)
                .ok_or(Error::Invalid("invalid assignment prefix"))?;
            return Ok(Command::Scalar(Box::new((key, word))));
        }
        let start = self.position();
        let mut first = match self.compound()? {
            Some(compound) if !self.has_redirect() && !self.has_pipe() => return Ok(compound),
            Some(compound) => self.compound_stage(compound)?,
            None => self.simple()?,
        };
        if !self.has_pipe() {
            if first.location.is_none()
                && !first.direct_exec
                && !first.pipe_stderr
                && first.compound.is_none()
                && first.redirects.is_empty()
                && first.keyword_args.is_empty()
            {
                if first.assignments.is_empty() {
                    return Ok(Command::Simple(exact_box(first.words)));
                }
                if first.words.is_empty()
                    && first.assignments.len() == 1
                    && let (name, Assignment::Array(None, init)) = &first.assignments[0]
                    && init
                        .1
                        .text()
                        .strip_prefix(name.as_str())
                        .is_some_and(|s| s.starts_with('='))
                {
                    let (name, Assignment::Array(None, array)) = first.assignments.pop().unwrap()
                    else {
                        unreachable!()
                    };
                    return Ok(Command::ArrayAssignment(name.len(), array));
                }
            }
            return Ok(Command::Pipeline(Box::new([first])));
        }
        first.location = Some(Box::new(self.stage_location(start, &first)));
        let mut pipeline = Vec::with_capacity(2);
        pipeline.push(first);
        while self.has_pipe() {
            if matches!(self.tokens.pop_front(), Some(Token::PipeBoth)) {
                let stage = pipeline.last_mut().unwrap();
                stage.pipe_stderr = true;
                stage.redirects.push(duplicate_stdout(self.previous_line()));
            }
            loop {
                self.check_newlines(false)?;
                self.expand_alias(true)?;
                if !matches!(self.peek(), Some(Token::Newline)) {
                    break;
                }
            }
            if self.peek().is_none() {
                return Err(Error::incomplete_message("expected a command after pipe"));
            }
            // Only the start of a pipeline can be timed. After a pipe Bash
            // reads the word as the name of an ordinary command.
            if matches!(self.peek(), Some(Token::Reserved("time"))) {
                self.tokens[0] = Token::TimeUtility;
            }
            let start = self.position();
            let mut stage = match self.compound()? {
                Some(compound) => self.compound_stage(compound)?,
                None => self.simple()?,
            };
            stage.location = Some(Box::new(self.stage_location(start, &stage)));
            pipeline.push(stage);
        }
        Ok(Command::Pipeline(exact_box(pipeline)))
    }

    fn has_redirect(&self) -> bool {
        matches!(
            self.peek(),
            Some(Token::DescriptorName(_) | Token::Redirect(..) | Token::BothRedirect(_))
        )
    }

    fn has_pipe(&self) -> bool {
        matches!(self.peek(), Some(Token::Pipe | Token::PipeBoth))
    }

    fn compound_stage(&mut self, compound: Command) -> Result<SimpleCommand<Word>, Error> {
        let mut stage = SimpleCommand {
            compound: Some(std::rc::Rc::new(compound)),
            ..Default::default()
        };
        while self.has_redirect() {
            let token = self.tokens.pop_front().unwrap();
            self.redirection(token, &mut stage.redirects)?;
        }
        Ok(stage)
    }

    fn mark_direct_exec(command: &mut Command, direct: bool) {
        let inner = match command {
            Command::Subshell(body) => match body.as_mut() {
                [statement] if !statement.negated => &mut statement.command,
                _ => return,
            },
            Command::Coprocess(pair) => &mut pair.1,
            _ => return,
        };
        match inner {
            Command::Pipeline(stages) => {
                if let [stage] = stages.as_mut()
                    && stage.compound.is_none()
                {
                    stage.direct_exec = direct;
                }
            }
            Command::Simple(words) if direct => {
                let words = std::mem::take(words).into_vec();
                *inner = Command::Pipeline(Box::new([SimpleCommand {
                    words,
                    direct_exec: true,
                    ..Default::default()
                }]));
            }
            _ => {}
        }
    }

    fn compound(&mut self) -> Result<Option<Command>, Error> {
        if matches!(self.peek(), Some(Token::Arithmetic(_))) {
            let Some(Token::Arithmetic(expr)) = self.tokens.pop_front() else {
                unreachable!()
            };
            return Ok(Some(Command::Arithmetic(Box::new(expr.into()))));
        }
        if matches!(self.peek(), Some(Token::LeftParen)) {
            self.tokens.pop_front();
            let body = self.list(&[")"])?;
            if self.tokens.pop_front().is_none() {
                return Err(Error::Incomplete(Incomplete::Subshell));
            }
            let mut command = Command::Subshell(exact_box(body));
            Self::mark_direct_exec(&mut command, true);
            return Ok(Some(command));
        }
        self.alias_after_name()?;
        match self.keyword() {
            Some("{") => {
                self.tokens.pop_front();
                let body = self.list(&["}"])?;
                self.expect("}")?;
                Ok(Command::Group(exact_box(body)))
            }
            Some("[[") => {
                self.tokens.pop_front();
                let expr = self.test_or()?;
                self.check_newlines(false)?;
                self.expect("]]")?;
                Ok(Command::Test(Box::new(expr)))
            }
            Some("coproc") => self.coproc(),
            Some("case") => self.case_clause(),
            Some("if") => self.if_clause(),
            Some("while" | "until") => self.while_clause(),
            Some("for" | "select") => self.for_clause(),
            Some("function") => self.function(true),
            _ if matches!(self.peek(), Some(Token::Word(w)) if !is_assignment_word(w))
                && matches!(self.tokens.get(1), Some(Token::LeftParen)) =>
            {
                // Without `function`, the name is in command position.
                if self.keyword() == Some("]]") {
                    return Err(Error::Invalid("unexpected reserved word"));
                }
                self.function(false)
            }
            _ => return Ok(None),
        }
        .map(Some)
    }

    fn coproc(&mut self) -> Result<Command, Error> {
        self.tokens.pop_front();
        let compound_next = match self.tokens.get(1) {
            Some(Token::LeftParen | Token::Arithmetic(_)) => true,
            Some(w) => matches!(
                w.keyword(),
                Some("{" | "[[" | "if" | "case" | "while" | "until" | "for" | "select")
            ),
            _ => false,
        };
        let name = if compound_next {
            match self.peek() {
                Some(Token::TimeUtility | Token::Reserved("time")) => {
                    self.tokens.pop_front();
                    Some(Word::Literal("time".into()))
                }
                Some(Token::Word(w))
                    if !is_assignment_word(w)
                        && (w.protected
                            || !matches!(
                                w.word.as_literal(),
                                Some(
                                    "[[" | "]]"
                                        | "{"
                                        | "}"
                                        | "!"
                                        | "if"
                                        | "then"
                                        | "elif"
                                        | "else"
                                        | "fi"
                                        | "case"
                                        | "esac"
                                        | "for"
                                        | "select"
                                        | "while"
                                        | "until"
                                        | "do"
                                        | "done"
                                        | "in"
                                        | "function"
                                        | "coproc"
                                )
                            )) =>
                {
                    match self.tokens.pop_front() {
                        Some(Token::Word(word)) => Some(word.word),
                        _ => unreachable!(),
                    }
                }
                _ => None,
            }
        } else {
            None
        };
        if self.peek().is_none() {
            return Err(Error::incomplete_message("expected a coprocess command"));
        }
        let command = if let Some(compound) = self.nested(Self::compound)? {
            if matches!(compound, Command::Function(_) | Command::Coprocess(_)) {
                return Err(Error::Invalid("unexpected reserved word"));
            }
            if self.has_redirect() {
                Command::Pipeline(Box::new([self.compound_stage(compound)?]))
            } else {
                compound
            }
        } else {
            Command::Pipeline(Box::new([self.simple()?]))
        };
        let mut command = Command::Coprocess(Box::new((name, command)));
        Self::mark_direct_exec(&mut command, true);
        Ok(command)
    }

    fn case_pattern(&mut self) -> Result<CasePattern, Error> {
        self.alias_at(false, Some(&[]))?;
        let pattern = match self.operand() {
            Some(Token::Word(word)) => CasePattern::new(word.word),
            None => return Err(self.unfinished_body("esac")),
            _ => return Err(Error::Invalid("expected a case pattern")),
        };
        self.alias_at(false, Some(&[]))?;
        Ok(pattern)
    }

    fn case_clause(&mut self) -> Result<Command, Error> {
        let start = self.position();
        self.tokens.pop_front();
        self.alias_at(false, Some(&[]))?;
        let word = match self.operand() {
            Some(Token::Word(word)) => word.word,
            None => {
                return Err(Error::incomplete_message("expected a case word"));
            }
            _ => return Err(Error::Invalid("expected a case word")),
        };
        self.alias_newlines(false, &["in"])?;
        self.expect("in")?;
        let header = self.location(start);
        self.check_newlines(false)?;
        let mut arms = Vec::with_capacity(2);
        loop {
            self.alias_newlines(false, &["esac"])?;
            if self.keyword() == Some("esac") {
                break;
            }
            if matches!(self.peek(), Some(Token::LeftParen)) {
                self.tokens.pop_front();
            }
            let mut first = Some(self.case_pattern()?);
            let mut rest = Vec::new();
            while matches!(self.peek(), Some(Token::Pipe)) {
                self.tokens.pop_front();
                if let Some(pattern) = first.take() {
                    rest.reserve_exact(2);
                    rest.push(pattern);
                }
                rest.push(self.case_pattern()?);
            }
            match self.tokens.pop_front() {
                Some(Token::RightParen) => {}
                None => return Err(Error::Incomplete(Incomplete::CasePattern)),
                _ => return Err(Error::Invalid("expected ')' after case pattern")),
            }
            let body = self.list(&[";;", "esac"])?;
            let end = if let Some(Token::EndArm(end)) = self.peek() {
                let end = *end;
                self.tokens.pop_front();
                end
            } else {
                CaseEnd::Stop
            };
            let head = if let Some(pattern) = first {
                CaseArmHead::from_single(pattern, end)
            } else {
                CaseArmHead::from_many(exact_box(rest), end)
            };
            arms.push(CaseArm {
                head,
                body: exact_box(body),
            });
            self.check_newlines(false)?;
        }
        self.expect("esac")?;
        Ok(Command::Case(Rc::new(CaseClause {
            header,
            word,
            arms: exact_box(arms),
        })))
    }

    fn if_clause(&mut self) -> Result<Command, Error> {
        self.tokens.pop_front();
        let mut branches = Vec::with_capacity(1);
        loop {
            let condition = self.list(&["then"])?;
            self.expect("then")?;
            let body = self.list(&["else", "elif", "fi"])?;
            // Only a nonempty branch can legally accept another elif.
            // Distinguish this boundary from an else body or an empty then.
            if self.tokens.is_empty() {
                let boundary = if body.is_empty() { "then" } else { "elif" };
                return Err(self.unfinished_body(boundary));
            }
            branches.push((exact_box(condition), exact_box(body)));
            if self.keyword() != Some("elif") {
                break;
            }
            self.tokens.pop_front();
        }
        let otherwise = if self.keyword() == Some("else") {
            self.tokens.pop_front();
            exact_box(self.list(&["fi"])?)
        } else {
            Box::default()
        };
        self.expect("fi")?;
        Ok(Command::If(Box::new(IfClause {
            branches: exact_box(branches),
            otherwise,
        })))
    }

    fn while_clause(&mut self) -> Result<Command, Error> {
        let until = self.keyword() == Some("until");
        self.tokens.pop_front();
        let condition = self.list(&["do"])?;
        self.expect("do")?;
        let body = self.list(&["done"])?;
        self.expect("done")?;
        Ok(Command::While(Box::new(WhileClause {
            until,
            condition: exact_box(condition),
            body: exact_box(body),
        })))
    }

    fn for_clause(&mut self) -> Result<Command, Error> {
        let select = self.keyword() == Some("select");
        let start = self.position();
        self.tokens.pop_front();
        if !select && matches!(self.peek(), Some(Token::Arithmetic(_))) {
            let Some(Token::Arithmetic(header)) = self.tokens.pop_front() else {
                unreachable!()
            };
            let [init, condition, step] = lexer::arithmetic_clauses(&header)?;
            if matches!(self.peek(), Some(Token::End)) {
                self.tokens.pop_front();
            }
            self.alias_newlines(true, &["do", "{"])?;
            let (open, close) = if self.keyword() == Some("{") {
                ("{", "}")
            } else {
                ("do", "done")
            };
            self.expect(open)?;
            let body = self.list(&[close])?;
            self.expect(close)?;
            return Ok(Command::ForArithmetic(Box::new(ArithmeticForClause {
                init: init.into(),
                condition: condition.into(),
                step: step.into(),
                body,
            })));
        }
        self.alias_at(false, Some(&[]))?;
        let name = self.declaration_name(
            self.position(),
            "expected a loop variable",
            "expected a loop variable",
        )?;
        let header_newline = matches!(self.peek(), Some(Token::Newline));
        self.alias_newlines(false, &["in", "do", "{"])?;
        if header_newline && matches!(self.peek(), Some(Token::End)) {
            return Err(Error::Invalid("unexpected semicolon in loop header"));
        }
        let words = if self.keyword() == Some("in") {
            self.tokens.pop_front();
            let mut words = Vec::new();
            loop {
                self.expand_alias(false)?;
                if !matches!(
                    self.peek(),
                    Some(Token::Word(_) | Token::Reserved(_) | Token::TimeUtility)
                ) {
                    break;
                }
                if let Some(Token::Word(word)) = self.operand() {
                    words.push(word.word);
                }
            }
            Some(words)
        } else {
            None
        };
        let header = self.execution_location(start, &[]);
        if matches!(self.peek(), Some(Token::End)) {
            self.tokens.pop_front();
        }
        self.alias_newlines(true, &["do", "{"])?;
        let close = if self.keyword() == Some("{") {
            self.tokens.pop_front();
            "}"
        } else {
            self.expect("do")?;
            "done"
        };
        let body = self.list(&[close])?;
        self.expect(close)?;
        Ok(Command::For(Box::new(ForClause {
            select,
            header,
            name,
            words,
            body,
        })))
    }

    // Quotes in a declaration name retain their source spelling. A plain word
    // already owns the exact string the AST needs.
    fn declaration_name(
        &mut self,
        start: usize,
        missing: &'static str,
        invalid: &'static str,
    ) -> Result<String, Error> {
        match self.operand() {
            Some(Token::Word(LexWord {
                word: Word::Literal(name),
                protected: false,
                ..
            })) => Ok(name),
            Some(Token::Word(_)) => Ok(self.location(start).text().into()),
            None => Err(Error::Incomplete(Incomplete::Message(missing))),
            _ => Err(Error::Invalid(invalid)),
        }
    }

    fn function(&mut self, keyword: bool) -> Result<Command, Error> {
        let first_here = self.here_extents.len();
        if keyword {
            self.tokens.pop_front();
        }
        let start_name = self.position();
        let name = self.declaration_name(
            start_name,
            "expected a function name",
            "invalid function name",
        )?;
        // After the keyword a parenthesis can also open a subshell body.
        if matches!(self.peek(), Some(Token::LeftParen))
            && (!keyword || matches!(self.tokens.get(1), None | Some(Token::RightParen)))
        {
            self.tokens.pop_front();
            self.alias_at(false, Some(&[]))?;
            match self.tokens.pop_front() {
                Some(Token::RightParen) => {}
                None => {
                    return Err(Error::unfinished_function());
                }
                _ => return Err(Error::Invalid("expected empty function parentheses")),
            }
        }
        self.alias_newlines(
            true,
            &["{", "if", "while", "until", "for", "select", "case", "[["],
        )?;
        if self.keyword() == Some("coproc") {
            return Err(Error::Invalid("expected a compound function body"));
        }
        let start = self.position();
        // Locations read before the first alias expansion still refer to this
        // physical source, even when the displayed function is later rewritten.
        let original_prefix = self.compact_source.clone();
        let physical_start = if self.alias_source.is_none() {
            self.spans.get(start).map(|s| s.0)
        } else {
            None
        };
        let compound = self.nested(Self::compound)?.ok_or_else(|| {
            if self.peek().is_none() {
                Error::incomplete_message("expected a function body")
            } else {
                Error::Invalid("expected a compound function body")
            }
        })?;
        if matches!(compound, Command::Function(_)) {
            return Err(Error::Invalid("expected a compound function body"));
        }
        let mut body = if self.has_redirect() {
            // Function redirections are applied when the function is invoked.
            let stage = self.compound_stage(compound)?;
            vec![Statement {
                location: self.stage_location(start, &stage),
                condition: Condition::Always,
                negated: false,
                command: Command::Pipeline(Box::new([stage])),
            }]
        } else if let Command::Group(body) = compound {
            body.into_vec()
        } else {
            vec![Statement {
                location: self.execution_location(start, &[]),
                condition: Condition::Always,
                negated: false,
                command: compound,
            }]
        };
        let mut location = self.location(start);
        let declaration_line = if self.alias_source.is_none() {
            let header = &self.source.as_bytes()[self.spans[start_name].0..location.range().start];
            location.line() - memchr::memchr_iter(b'\n', header).count()
        } else {
            self.location(start_name).line()
        };
        let physical_end = self
            .alias_source
            .as_ref()
            .map_or(location.range().end, |expanded| {
                expanded.physical_end(self.position() - 1, self)
            });
        let mut rendered = None;
        for extent in &self.here_extents[first_here..] {
            if extent.start >= physical_end
                && let Some(raw) = self.source.get(extent.start..extent.end)
            {
                let text = rendered.get_or_insert_with(|| {
                    let mut text = location.text().to_owned();
                    text.push('\n');
                    text
                });
                text.push_str(raw);
                // Like Bash, close a body that reached end of input so the
                // printed definition can be read back without swallowing input.
                if let Some(closing) = &extent.closing {
                    // An empty body follows whatever the previous one left.
                    if raw.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    text.push_str(closing);
                }
            }
        }
        // Persistent function locations need only their body, even when a
        // sibling statement or a leading comment made the parse unit large.
        let owner = if self.alias_source.is_none() {
            Some((
                location.full_source().clone(),
                location.range().start,
                location.range().end,
            ))
        } else {
            physical_start.map(|start| (self.source.clone(), start, physical_end))
        };
        if let Some((original, start, end)) = owner
            && original.len() >= 16 * 1024
            && end.saturating_sub(start) <= original.len() / 4
            && let Some(text) = original.get(start..end)
        {
            let compact: Rc<str> = text.into();
            let compact_unit = Rc::new(SourceUnit {
                text: compact.clone(),
                subscript_aliases: Default::default(),
            });
            let relocate = |loc: &mut Location| {
                let loc_start = loc.range().start;
                let loc_end = loc.range().end;
                if (Rc::ptr_eq(loc.full_source(), &original)
                    || original_prefix
                        .as_ref()
                        .is_some_and(|p| Rc::ptr_eq(loc.full_source(), p)))
                    && loc_start >= start
                    && loc_end <= start + compact.len()
                {
                    if loc.subscript_aliases().0.is_none() {
                        loc.unit = compact_unit.clone();
                    } else {
                        loc.unit = Rc::new(SourceUnit {
                            text: compact.clone(),
                            subscript_aliases: loc.subscript_aliases().clone(),
                        });
                    }
                    loc.set_range(loc_start - start..loc_end - start);
                }
            };
            relocate(&mut location);
            ast::visit_locations(&mut body, &relocate);
        }
        if let Some(text) = rendered {
            // Only the final newline: an empty delimiter's line must remain.
            let trimmed = text.strip_suffix('\n').unwrap_or(&text).len();
            location.set_range(0..trimmed);
            location.unit = Rc::new(SourceUnit {
                text: text.into(),
                subscript_aliases: location.subscript_aliases().clone(),
            });
        }
        Ok(Command::Function(Box::new((
            name,
            Rc::new(FunctionDefinition {
                rendered_body: Default::default(),
                declaration_line,
                body: wrapper::FunctionBody::Parsed(body),
                location,
            }),
        ))))
    }

    fn redirect_spelling(&self, start: usize, word: &Word) -> Option<Rc<str>> {
        let location = self.location(start);
        let text = location.text();
        (word.as_literal() != Some(text)).then(|| Rc::from(text))
    }

    fn redirection(
        &mut self,
        token: Token,
        redirects: &mut Vec<Redirect<Word>>,
    ) -> Result<(), Error> {
        let line = self.previous_line();
        if redirects.is_empty() {
            redirects.reserve_exact(1);
        }
        if matches!(token, Token::Redirect(..) | Token::BothRedirect(_)) {
            self.alias_at(false, Some(&[]))?;
        }
        match token {
            Token::DescriptorName(name) => {
                let first = redirects.len();
                let token = self
                    .tokens
                    .pop_front()
                    .ok_or(Error::Invalid("expected a redirection"))?;
                self.redirection(token, redirects)?;
                if redirects[first].target == Target::OutputWord {
                    redirects[first].target = Target::Duplicate;
                }
                redirects[first].variable = Some(name.into());
            }
            Token::BothRedirect(target) => {
                let start = self.position();
                let Some(Token::Word(LexWord { word, .. })) = self.operand() else {
                    return Err(Error::Invalid("expected a redirection target"));
                };
                redirects.push(Redirect {
                    line,
                    variable: None,
                    spelling: self.redirect_spelling(start, &word),
                    fd: 1,
                    target,
                    word,
                });
                redirects.push(duplicate_stdout(line));
            }
            Token::Redirect(fd, target) => {
                let start = self.position();
                let Some(Token::Word(LexWord { mut word, .. })) = self.operand() else {
                    return Err(Error::Invalid("expected a redirection target"));
                };
                let spelling = self.redirect_spelling(start, &word);
                let target = if matches!(target, Target::Duplicate | Target::OutputWord)
                    && word
                        .as_literal()
                        .is_none_or(|value| value.ends_with('-') && value != "-")
                    && self
                        .location(start)
                        .text()
                        .trim_end_matches("\\\n")
                        .ends_with('-')
                {
                    // Bash recognizes the move operator in the shell spelling,
                    // before expanding the operand or removing its quotes.
                    use crate::word::Part;
                    match &mut word {
                        Word::Literal(text) => {
                            text.pop();
                        }
                        Word::Expanded(parts) | Word::Declaration(parts) => {
                            match parts.last_mut() {
                                Some(
                                    Part::Text(text) | Part::Pattern(text) | Part::Tilde(text),
                                ) => {
                                    text.pop();
                                }
                                Some(part @ Part::BraceTilde("~-")) => {
                                    *part = Part::Text("~".into())
                                }
                                Some(part @ Part::Parameter { .. }) => {
                                    *part = Part::Text("$".into())
                                }
                                _ => return Err(Error::Invalid("invalid descriptor move")),
                            }
                        }
                    }
                    Target::MoveWord
                } else if target == Target::OutputWord
                    && word
                        .as_literal()
                        .is_some_and(|v| v == "-" || lexer::descriptor(v).is_ok())
                {
                    Target::Duplicate
                } else {
                    target
                };
                redirects.push(Redirect {
                    line,
                    variable: None,
                    spelling,
                    fd,
                    target,
                    word,
                });
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn array_word_suffix(&mut self) -> bool {
        if !matches!(
            self.peek(),
            Some(Token::Word(_) | Token::Reserved(_) | Token::TimeUtility)
        ) {
            return false;
        }
        let end = self.position();
        let adjacent = if let Some(expanded) = &self.alias_source {
            expanded.span(end - 1, self).1 == expanded.span(end, self).0
        } else {
            self.spans[end - 1].1 == self.spans[end].0
        };
        if adjacent {
            self.tokens.pop_front();
        }
        adjacent
    }

    fn simple(&mut self) -> Result<SimpleCommand<Word>, Error> {
        let mut cmd = SimpleCommand::default();
        let mut declaration_options: Option<std::rc::Rc<Vec<String>>> = None;
        let mut leading_options = 0;
        let mut unquoted_command = false;
        loop {
            self.expand_alias(cmd.words.is_empty())?;
            if !matches!(
                self.peek(),
                Some(
                    Token::Word(_)
                        | Token::Reserved(_)
                        | Token::TimeUtility
                        | Token::DescriptorName(_)
                        | Token::Redirect(_, _)
                        | Token::BothRedirect(_)
                )
            ) {
                break;
            }
            match self.operand().unwrap() {
                Token::Word(LexWord {
                    mut word,
                    protected,
                    assignment,
                }) => {
                    let assignment = assignment
                        .map(|len| {
                            word.assignment_name(len)
                                .ok_or(Error::Invalid("invalid assignment prefix"))
                        })
                        .transpose()?;
                    let declaration = assignment.is_some()
                        && matches!(
                            cmd.words
                                .iter()
                                .map(Word::as_literal)
                                .find(|w| *w != Some("command"))
                                .flatten(),
                            Some("export" | "local" | "declare" | "typeset" | "readonly")
                        );
                    if matches!(self.peek(), Some(Token::ArrayStart)) {
                        let name = assignment
                            .ok_or(Error::Invalid("invalid array assignment"))?
                            .to_owned();
                        let base = name.trim_end_matches('+');
                        if unquoted_command
                            && let Some(builtin @ ("let" | "eval")) =
                                cmd.words.first().and_then(Word::as_literal)
                        {
                            let start = self.position() - 1;
                            self.array_items::<false>()?;
                            self.array_word_suffix();
                            let expr = self.location(start);
                            cmd.words.push(
                                lexer::subscript_word(expr.text(), builtin == "eval")?
                                    .declaration(),
                            );
                            continue;
                        }
                        if !(is_identifier(base)
                            || crate::session::array::subscript(base).is_some())
                            || !(cmd.words.is_empty() || declaration && unquoted_command)
                            || cmd.words.first().and_then(Word::as_literal) == Some("command")
                        {
                            return Err(Error::Invalid("invalid array assignment"));
                        }
                        let source_start = self.position() - 1;
                        let mut items = self.array_items::<true>()?;
                        if self.array_word_suffix() {
                            let expr = self.location(source_start);
                            if declaration {
                                cmd.words
                                    .push(lexer::subscript_word(expr.text(), true)?.declaration());
                            } else {
                                // The assignment name is logical text and may have crossed
                                // a physical line continuation before the equals sign.
                                let mut raw = expr.text();
                                let mut logical = name.len() + 1;
                                while logical > 0 {
                                    if let Some(rest) = raw.strip_prefix("\\\n") {
                                        raw = rest;
                                    } else {
                                        let c = raw
                                            .chars()
                                            .next()
                                            .ok_or(Error::Invalid("invalid array initializer"))?;
                                        raw = &raw[c.len_utf8()..];
                                        logical = logical
                                            .checked_sub(c.len_utf8())
                                            .ok_or(Error::Invalid("invalid array initializer"))?;
                                    }
                                }
                                let value = raw;
                                cmd.assignments.push((
                                    name,
                                    Assignment::Scalar(lexer::subscript_word(value, true)?),
                                ));
                            }
                            continue;
                        }
                        let operand = declaration.then_some(cmd.words.len());
                        if declaration {
                            items.set_declaration_options(&declaration_options);
                            cmd.words
                                .push(Word::Literal(name.trim_end_matches('+').into()));
                        }
                        if cmd.assignments.is_empty() {
                            cmd.assignments.reserve_exact(1);
                        }
                        cmd.assignments.push((
                            name,
                            Assignment::Array(
                                operand,
                                Box::new((items, self.location(source_start))),
                            ),
                        ));
                        continue;
                    }
                    if cmd.words.is_empty() {
                        if let Some(name) = assignment.filter(|name| !name.starts_with('[')) {
                            if cmd.assignments.is_empty() {
                                let pair = matches!(self.peek(), Some(Token::Word(next))
                                    if next.assignment.is_some());
                                cmd.assignments.reserve_exact(if pair { 2 } else { 1 });
                            }
                            cmd.assignments
                                .push(scalar_assignment(name.to_owned(), word)?);
                            continue;
                        }
                        // After a leading redirection Bash runs the word as a command.
                        if cmd.assignments.is_empty()
                            && cmd.redirects.is_empty()
                            && !protected
                            // GNU also reserves `]]` in command position.
                            && word
                                .as_literal()
                                .is_some_and(|w| reserved(w) || w == "]]")
                        {
                            return Err(Error::Invalid("unexpected reserved word"));
                        }
                        let prefix = match &word {
                            Word::Literal(text) => Some(text.as_str()),
                            Word::Expanded(parts) => match parts.first() {
                                Some(crate::word::Part::Text(text)) => Some(text.as_str()),
                                _ => None,
                            },
                            _ => None,
                        };
                        // A lone asynchronous command resumes a job only if
                        // its unexpanded first word begins with a bare percent.
                        if cmd.assignments.is_empty()
                            && prefix.is_some_and(|text| text.starts_with('%'))
                        {
                            let location = self.location(self.position() - 1);
                            if location.text().starts_with('%') {
                                cmd.location = Some(Box::new(location));
                            }
                        }
                        // A bounded lookahead sizes the argument vector for short commands.
                        let args = self
                            .tokens
                            .iter()
                            .take(8)
                            .take_while(|t| matches!(t, Token::Word(_)))
                            .count();
                        cmd.words.reserve_exact(1 + args);
                    } else if let Some(name) = assignment {
                        cmd.keyword_args.record(cmd.words.len(), name);
                        if declaration {
                            word = word.declaration();
                        }
                    } else if let Word::Expanded(parts) = &word
                        && matches!(parts.first(), Some(crate::word::Part::Text(name)) if crate::word::is_identifier(name))
                        && matches!(parts.get(1), Some(crate::word::Part::Pattern(p)) if p.starts_with('['))
                        && let Some(name) =
                            array::indexed_prefix(self.location(self.position() - 1).text())
                    {
                        cmd.keyword_args.record(cmd.words.len(), name);
                    }
                    // Initializer flags are recognized from source words. A later
                    // expansion can produce an option for the builtin itself.
                    if matches!(
                        cmd.words.first().and_then(Word::as_literal),
                        Some("declare" | "local" | "typeset" | "export" | "readonly")
                    ) {
                        let location = self.location(self.position() - 1);
                        // An unquoted literal already excludes physical line continuations.
                        // Quoted and expanded options retain their source spelling here.
                        let source = word
                            .as_literal()
                            .filter(|_| !protected)
                            .unwrap_or_else(|| location.text());
                        if cmd.words.len() == 1 + leading_options
                            && source.len() > 1
                            && source != "--"
                            && source.starts_with(['-', '+'])
                        {
                            leading_options += 1;
                            let options = declaration_options.get_or_insert_with(Default::default);
                            std::rc::Rc::make_mut(options).push(source.to_owned());
                        } else if source.starts_with('-') {
                            // Bash also marks a following compound word with -A/-a/-g
                            // when such a flag appears after the leading option list.
                            for (present, option) in [
                                (source.contains('A'), "-A"),
                                (!source.contains('A') && source.contains('a'), "-a"),
                                (source.contains('g'), "-g"),
                            ] {
                                if present {
                                    let options =
                                        declaration_options.get_or_insert_with(Default::default);
                                    if !options.iter().any(|seen| seen == option) {
                                        std::rc::Rc::make_mut(options).push(option.into());
                                    }
                                }
                            }
                        }
                    }
                    // The unset builtin receives the result of expanding a source
                    // array reference. A quoted name or a variable containing an
                    // entire reference is instead a stored operand.
                    if let Word::Expanded(parts) = &mut word
                        && matches!(parts.as_slice(), [crate::word::Part::Text(name), crate::word::Part::Pattern(open), ..]
                            if is_identifier(name) && open.starts_with('['))
                        && cmd
                            .words
                            .iter()
                            .filter_map(Word::as_literal)
                            .find(|s| *s != "command")
                            == Some("unset")
                    {
                        let location = self.location(self.position() - 1);
                        if crate::Session::valid_reference_target(location.text()) {
                            parts.push(crate::word::Part::ArrayReferenceArgument);
                        }
                    }
                    if cmd.words.is_empty() {
                        unquoted_command = !protected;
                    }
                    cmd.words.push(word);
                }
                token => self.redirection(token, &mut cmd.redirects)?,
            }
        }
        if cmd.empty() {
            Err(Error::Invalid("expected a command"))
        } else {
            Ok(cmd)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Statement {
        fn pipeline(self) -> Vec<SimpleCommand<Word>> {
            match self.command {
                Command::Pipeline(stages) => stages.into_vec(),
                Command::Simple(words) => vec![SimpleCommand {
                    words: words.into_vec(),
                    ..Default::default()
                }],
                _ => panic!("expected pipeline"),
            }
        }
    }

    fn literals(command: &SimpleCommand<Word>) -> Vec<&str> {
        command
            .words
            .iter()
            .map(|w| w.as_literal().unwrap())
            .collect()
    }

    #[test]
    fn interactive_here_document_checks_the_header_before_asking_for_data() {
        let mut session = crate::Session::default();
        session.interactive = true;
        assert!(
            !session_source(": <<END; if then\n", false, &session)
                .unwrap_err()
                .incomplete()
        );
        assert!(
            session_source(": <<END\n", false, &session)
                .unwrap_err()
                .incomplete()
        );
    }

    #[test]
    fn stored_function_keeps_its_spelling_and_only_needed_aliases() {
        let mut session = crate::Session::default();
        session.posix = true;
        session.shopt.expand_aliases = true;
        session.aliases.insert("pick", "echo 2").unwrap();
        let table = session.aliases.0.as_ref().unwrap();
        let source = format!(
            "f() {{ a=(x); case x in x) :;; esac; }} #{}\n",
            "雪".repeat(8192)
        );
        let program = session_source(&source, true, &session).unwrap();
        let Command::Function(pair) = &program[0].command else {
            panic!()
        };
        let definition = &pair.1;
        assert_eq!(program[0].location.full_source().as_ref(), source);
        assert_eq!(
            definition.location.text(),
            "{ a=(x); case x in x) :;; esac; }"
        );
        assert!(definition.location.full_source().len() < 100);
        for statement in definition.body.statements() {
            assert!(Rc::ptr_eq(
                statement.location.full_source(),
                definition.location.full_source()
            ));
        }
        assert_eq!(Rc::strong_count(table), 1);
        for source in [
            "f() { : | :; }",
            "f() { : '$(unused)'; }",
            r#"f() { printf '%s\n' "$(printf read)"; }"#,
            "f() { for x in one; do :; done; }",
            "f() (:)",
            "f() { : < /dev/null | :; }",
            "f() { for x in '<'; do :; done; }",
            "f() { cat <<'END' | cat\n$(pick)\nEND\n}",
        ] {
            let mut program = session_source(source, true, &session).unwrap();
            let Command::Function(pair) = program.pop().unwrap().command else {
                panic!()
            };
            let definition = pair.1;
            assert_eq!(Rc::strong_count(table), 1, "{source}");
            drop(definition);
        }

        let program = session_source("f() { a[$(pick)]=x; }", true, &session).unwrap();
        let Command::Function(pair) = &program[0].command else {
            panic!()
        };
        let definition = &pair.1;
        assert!(Rc::ptr_eq(
            definition.body.statements()[0]
                .location
                .subscript_aliases()
                .0
                .as_ref()
                .unwrap(),
            table
        ));
    }

    #[test]
    fn displaying_a_literal_function_preserves_its_lazy_body() {
        let mut session = crate::Session::default();
        let mut program = parse("f() { :  first last; }").unwrap();
        let Command::Function(pair) = program.pop().unwrap().command else {
            panic!()
        };
        let (name, definition) = *pair;
        session.define_function(name, definition.clone());
        let mut out = Vec::new();
        session.print_function(&mut out, "f", true).unwrap();
        assert_eq!(out, b"f () \n{ \n    :  first last\n}\n");
        let FunctionBody::Literals { parsed, .. } = &definition.body else {
            panic!()
        };
        assert!(parsed.get().is_none());
        assert!(definition.rendered_body.get().is_none());
        assert_eq!(
            definition.body.statements()[0]
                .plain_words()
                .unwrap()
                .iter()
                .map(|w| w.as_literal().unwrap())
                .collect::<Vec<_>>(),
            [":", "first", "last"]
        );
    }

    #[test]
    fn live_substitution_reuses_only_its_current_alias_context() {
        let mut session = crate::Session::default();
        session.shopt.expand_aliases = true;
        let body = SubstitutionBody::new(parse("q").unwrap(), "q", 1, false);
        session.aliases.insert("q", "echo old").unwrap();
        let old = body.resolve(&session).unwrap();
        assert!(Rc::ptr_eq(&old, &body.resolve(&session).unwrap()));
        session.aliases.insert("q", "echo new").unwrap();
        let new = body.resolve(&session).unwrap();
        assert!(!Rc::ptr_eq(&old, &new));
        assert_eq!(literals(&new[0].clone().pipeline()[0]), ["echo", "new"]);
    }

    #[test]
    fn reparsed_substitutions_belong_to_each_live_site() {
        let sites: Vec<_> = (0..16)
            .map(|i| {
                let text = format!("echo {i}");
                SubstitutionBody::new(parse(&text).unwrap(), &text, i + 1, false)
            })
            .collect();
        let mut session = crate::Session::default();
        session.shopt.glob.extglob = true;
        let replacements: Vec<_> = sites
            .iter()
            .map(|s| Rc::downgrade(&s.resolve(&session).unwrap()))
            .collect();
        for (site, weak) in sites.iter().zip(&replacements) {
            let next = site.clone().resolve(&session).unwrap();
            assert!(weak.ptr_eq(&Rc::downgrade(&next)));
        }
        drop(sites);
        assert!(replacements.iter().all(|weak| weak.strong_count() == 0));
    }

    #[test]
    fn syntax_refills_restore_line_indexes_on_error() {
        let outer = "echo one\necho $(echo two)";
        let source = format!("{}echo \"unfinished", ":\n".repeat(1500));
        with_source_lines(outer, || {
            let mut reader = Reader::new(Vec::new(), Vec::new(), &source);
            reader.check_offset = Some(0);
            let checked = reader.read_list(&[], true);
            assert!(matches!(checked, Err(Error::Incomplete(_))));
            assert!(reader.checked > 0);
            assert_eq!(reader.newlines.len(), 1500);
            assert_eq!(source_line(&outer[9..]), source_line(outer) + 1);
        });
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn stored_statement_keeps_full_physical_line() {
        let first = u32::MAX as usize + 2;
        let body = session_source_at(
            "echo one\necho two",
            true,
            &crate::Session::default(),
            first,
        )
        .unwrap();
        assert_eq!(
            (body[0].location.line(), body[1].location.line()),
            (first, first + 1)
        );
        assert_eq!(body[1].location.text(), "echo two");
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn substitution_reparse_keeps_full_physical_line() {
        let first = u32::MAX as usize + 7;
        let text = "echo line";
        let mut session = crate::Session::default();
        let original = session_source_at(text, true, &session, first).unwrap();
        let site = SubstitutionBody::new(original, text, first, false);
        session.shopt.glob.extglob = true;
        for body in [site, SubstitutionBody::backquote(text, first, Vec::new())] {
            let parsed = body.resolve(&session).unwrap();
            assert_eq!(parsed[0].location.line(), first);
            assert!(Rc::ptr_eq(&parsed, &body.resolve(&session).unwrap()));
        }
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn large_spans_and_lines_round_trip_independently() {
        let high = u32::MAX as usize + 9;
        let mut loc = Location::label("short".into(), 1);
        loc.set_range(high..high + 10);
        loc.set_line(high + 2);
        assert_eq!(loc.range(), high..high + 10);
        let copy = loc.clone();
        loc.set_range(0..5);
        assert_eq!(loc.line(), high + 2);
        assert_eq!(loc.text(), "short");
        loc.set_line(2);
        assert_eq!(loc.line(), 2);
        assert_eq!(copy.range(), high..high + 10);
        assert_eq!(copy.line(), high + 2);
    }

    #[test]
    fn unset_distinguishes_source_array_words_from_stored_references() {
        let ast = parse(r#"command unset -v map[blue] "map[blue]" "$target""#).unwrap();
        let pipeline = ast[0].clone().pipeline();
        let words = &pipeline[0].words;
        assert!(words[3].array_reference_argument());
        assert!(!words[4].array_reference_argument());
        assert!(!words[5].array_reference_argument());
    }

    #[test]
    fn joined_alias_keeps_preceding_document_in_its_redirect() {
        let mut session = crate::Session::default();
        session.shopt.expand_aliases = true;
        session.aliases.insert("comment", ": # line ends").unwrap();
        let source = "{ : <<'TEXT'; comment\nordinary document data\nTEXT\n}\n";
        let tree = session_source(source, true, &session).unwrap();
        let Command::Group(body) = &tree[0].command else {
            panic!("expected group")
        };
        assert_eq!(body.len(), 2);
        let first = body[0].clone().pipeline();
        assert_eq!(literals(&first[0]), [":"]);
        let redirect = &first[0].redirects[0];
        assert_eq!(redirect.target, Target::HereDoc { expand: false });
        assert_eq!(redirect.word.as_literal(), Some("ordinary document data\n"));
        assert_eq!(literals(&body[1].clone().pipeline()[0]), [":"]);
    }

    #[test]
    fn carries_quotes_empty_arguments_and_utf8_through_lexing() {
        let parsed = parse(r#"printf '' "こ"'ん'\ にちは "#).unwrap();
        assert_eq!(
            literals(&parsed[0].clone().pipeline()[0]),
            ["printf", "", "こん にちは"]
        );
    }

    #[test]
    fn single_quoted_spans_keep_metacharacters_and_newlines_literal() {
        let source = "run pre'世界\n# $HOME \\` *'post # ignored\nnext";
        let parsed = parse(source).unwrap();
        assert_eq!(
            literals(&parsed[0].clone().pipeline()[0]),
            ["run", "pre世界\n# $HOME \\` *post"]
        );
        assert_eq!(literals(&parsed[1].clone().pipeline()[0]), ["next"]);
    }

    #[test]
    fn recognizes_only_unquoted_adjacent_io_numbers() {
        let parsed = parse(r#"cmd 2>log 2 >out '2'>last 1>&2 9>&21"#).unwrap();
        let cmd = &parsed[0].clone().pipeline()[0];
        assert_eq!(literals(cmd), ["cmd", "2", "2"]);
        let fds: Vec<_> = cmd.redirects.iter().map(|r| r.fd).collect();
        assert_eq!(fds, [2, 1, 1, 1, 9]);
        assert_eq!(cmd.redirects[3].target, Target::Duplicate);
        let parsed = parse("cmd 2147483648>&2").unwrap();
        let cmd = &parsed[0].clone().pipeline()[0];
        assert_eq!(literals(cmd), ["cmd", "2147483648"]);
        assert_eq!(cmd.redirects[0].fd, 1);
        assert_eq!(cmd.redirects[0].target, Target::Duplicate);
    }

    #[test]
    fn distinguishes_continuation_from_invalid_input() {
        for source in ["cmd |\n", "cmd '", "cmd \\\n"] {
            assert!(matches!(parse(source), Err(Error::Incomplete(_))));
        }
        for source in ["| cmd", "cmd || ; cmd", "cmd > "] {
            assert!(matches!(parse(source), Err(Error::Invalid(_))));
        }
        let parsed = parse("cmd |\n# comment\ncat; next\n").unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].clone().pipeline().len(), 2);
    }

    #[test]
    fn keeps_equal_precedence_for_conditional_lists_and_accepts_continuations() {
        let program = parse("false &&\n echo skip || echo yes; echo done").unwrap();
        let guards: Vec<_> = program.into_iter().map(|s| s.condition).collect();
        assert_eq!(
            guards,
            [
                Condition::Always,
                Condition::Success,
                Condition::Failure,
                Condition::Always
            ]
        );
        assert!(matches!(parse("true ||\n"), Err(Error::Incomplete(_))));
        assert!(matches!(parse("true && || false"), Err(Error::Invalid(_))));
    }

    #[test]
    fn assignment_markers_require_unquoted_names_and_equal_signs() {
        let stmt = parse(r#"x="$val" 'x'=other x=tail"#).unwrap().remove(0);
        let cmd = stmt.pipeline().remove(0);
        let (name, value) = cmd.assignments.into_iter().next().unwrap();
        assert_eq!(name, "x");
        let Assignment::Scalar(value) = value else {
            panic!("expected scalar")
        };
        assert_eq!(value.scalar(&|_| Some("a b".into()), &[]), "a b");
        assert_eq!(cmd.words[0].as_literal(), Some("x=other"));
        assert_eq!(cmd.words[1].as_literal(), Some("x=tail"));
    }

    #[test]
    fn preserves_field_boundaries_only_for_unquoted_expansion_delimiters() {
        let cmd = parse(r#"emit lhs${x}rhs "$x" '$x' $missing ""$missing $x"" "#)
            .unwrap()
            .pop()
            .unwrap()
            .pipeline()
            .pop()
            .unwrap();
        let lookup = |key: &str| match key {
            "x" => Some(" a  b ".into()),
            _ => None,
        };
        let fields: Vec<_> = cmd
            .words
            .into_iter()
            .flat_map(|w| w.fields(&lookup, &[]))
            .collect();
        assert_eq!(
            fields,
            [
                "emit", "lhs", "a", "b", "rhs", " a  b ", "$x", "", "a", "b", ""
            ]
        );
    }

    #[test]
    fn nonwhitespace_ifs_and_quoted_positional_arguments() {
        let cmd = parse(r#"emit $x "pre$@post" "$*" "$#" "${10}""#)
            .unwrap()
            .pop()
            .unwrap()
            .pipeline()
            .pop()
            .unwrap();
        let lookup = |key: &str| match key {
            "x" => Some(" :a :: b: ".into()),
            "IFS" => Some(": ".into()),
            _ => None,
        };
        let args = ["a".into(), "".into(), "b c".into()];
        let fields: Vec<_> = cmd
            .words
            .into_iter()
            .flat_map(|w| w.fields(&lookup, &args))
            .collect();
        assert_eq!(
            fields,
            [
                "emit", "", "a", "", "b", "prea", "", "b cpost", "a::b c", "3", ""
            ]
        );
        let command = parse(r#"emit "$@" "q$@""#)
            .unwrap()
            .pop()
            .unwrap()
            .pipeline()
            .pop()
            .unwrap();
        let empty: Vec<_> = command
            .words
            .into_iter()
            .flat_map(|w| w.fields(&lookup, &[]))
            .collect();
        assert_eq!(empty, ["emit", "q"]);
    }

    #[test]
    fn alternatives_distinguish_unset_empty_and_quoted_default_words() {
        let source = r#"emit "${missing:-${x:+used}}" "${empty-default}" "${empty:-default}" ${missing:-a b} ${missing:-"a b"} ${x:+} "${missing:+word}""#;
        let words = parse(source)
            .unwrap()
            .pop()
            .unwrap()
            .pipeline()
            .pop()
            .unwrap()
            .words;
        let lookup = |name: &str| match name {
            "x" => Some("y".into()),
            "empty" => Some(String::new()),
            _ => None,
        };
        let values: Vec<_> = words
            .into_iter()
            .flat_map(|w| w.fields(&lookup, &[]))
            .collect();
        assert_eq!(values, ["emit", "used", "", "default", "a", "b", "a b", ""]);
    }

    #[test]
    fn compounds_nest_and_preserve_commands_that_look_like_keywords() {
        let source = "f() { for x in a 'do'; do if false; then echo else; elif true; then echo \"$x\"; else :; fi; done; }; function g { while true; do :; done; }";
        let program = parse(source).unwrap();
        let Command::Function(pair) = &program[0].command else {
            panic!()
        };
        let (name, definition) = pair.as_ref();
        assert_eq!(name, "f");
        let Command::For(clause) = &definition.body.statements()[0].command else {
            panic!()
        };
        let Some(words) = &clause.words else { panic!() };
        let body = &clause.body;
        assert_eq!(words[1].as_literal(), Some("do"));
        let Command::If(clause) = &body[0].command else {
            panic!()
        };
        assert_eq!((clause.branches.len(), clause.otherwise.len()), (2, 1));
        let Command::Function(pair) = &program[1].command else {
            panic!()
        };
        let (name, definition) = pair.as_ref();
        assert_eq!(name, "g");
        assert!(matches!(
            &definition.body.statements()[0].command,
            Command::While(c) if !c.until
        ));
        for incomplete in ["if true; then echo ok\n", "for i in a; do\n", "fn() {\n"] {
            assert!(matches!(parse(incomplete), Err(Error::Incomplete(_))));
        }
    }

    #[test]
    fn differentiates_substitutions_from_literal_parentheses_and_skips_inactive_branches() {
        let source = r#"cmd "$(printf ')')" `printf x` "${set:-$(unused)}" '$(literal)' "#;
        let command = parse(source).unwrap().remove(0).pipeline().remove(0);
        let mut session = crate::Session::default();
        session.assign("set", "ok");
        let captured = std::cell::Cell::new(None);
        let mut env = crate::expansion::Expansion::new(&mut session, 0, &captured);
        let args: Vec<_> = command
            .words
            .into_iter()
            .flat_map(|word| env.fields(word).unwrap())
            .collect();
        assert_eq!(args, ["cmd", ")", "x", "ok", "$(literal)"]);
        assert!(matches!(parse("cmd $(echo x\n"), Err(Error::Incomplete(_))));
        assert!(parse("cmd $(echo x | | cat)").is_err());
    }

    #[test]
    fn case_arms_grouping_negation_and_nested_substitutions() {
        let script = r#"! (false || { :; }); case "$x" in (a|b) echo one;; 'esac') ;; *) :; esac"#;
        let program = parse(script).unwrap();
        assert!(program[0].negated);
        assert!(matches!(program[0].command, Command::Subshell(_)));
        let Command::Case(clause) = &program[1].command else {
            panic!()
        };
        assert_eq!(clause.arms[0].head.patterns().len(), 2);
        assert!(clause.arms[1].body.is_empty());
        assert!(parse(r#"echo "$(case a in a) echo ok;; esac)" "#).is_ok());
        assert!(matches!(parse("case x in name"), Err(Error::Incomplete(_))));
        assert!(parse("{ :; } (echo invalid)").is_err());
    }

    #[test]
    fn background_groups_an_entire_and_or_list() {
        let program = parse("echo start; false && echo skip || echo ok & echo foreground").unwrap();
        assert_eq!(program.len(), 3);
        let Command::Background(body) = &program[1].command else {
            panic!()
        };
        assert_eq!(body.len(), 3);
        assert_eq!(body[2].condition, Condition::Failure);
        let stages = parse("emit 2> prior |& cat &>>both")
            .unwrap()
            .remove(0)
            .pipeline();
        assert_eq!(stages[0].redirects[0].target, Target::Write);
        assert_eq!(stages[0].redirects[1].target, Target::Duplicate);
        assert_eq!(stages[1].redirects[0].target, Target::Append);
    }

    #[test]
    fn process_substitutions_are_words_and_preserve_adjacent_text() {
        use crate::word::Part;
        let cmd = parse(r#"emit pre<(printf data)post ">(literal)" > >(read x)"#)
            .unwrap()
            .remove(0)
            .pipeline()
            .remove(0);
        let Word::Expanded(parts) = &cmd.words[1] else {
            panic!()
        };
        assert!(
            matches!(parts.as_slice(),[Part::Text(a),Part::Process{input:true,..},Part::Text(b)] if a=="pre" && b=="post")
        );
        assert_eq!(cmd.words[2].as_literal(), Some(">(literal)"));
        let Word::Expanded(parts) = &cmd.redirects[0].word else {
            panic!()
        };
        assert!(matches!(
            parts.as_slice(),
            [Part::Process { input: false, .. }]
        ));
        assert!(matches!(
            parse("emit <(unfinished"),
            Err(Error::Incomplete(_))
        ));
    }

    #[test]
    fn conditional_syntax_and_arithmetic_commands() {
        let program=parse(r#"[[ -n "$x" && ( "$x" == a* || "$x" =~ ^(a|b)[0-9]+$ ) ]]; for ((i=0;i<3;i++)); do ((sum+=i)); done"#).unwrap();
        assert!(
            matches!(&program[0].command, Command::Test(expr) if matches!(**expr, Expr::And(..)))
        );
        assert!(matches!(program[1].command, Command::ForArithmetic(_)));
        assert!(parse("[[ x && ]]").is_err());
        assert!(matches!(parse("[[ x =="), Err(Error::Incomplete(_))));
    }
}
